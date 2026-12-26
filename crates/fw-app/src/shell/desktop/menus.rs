use std::path::PathBuf;
use std::rc::Rc;

use futures::channel::oneshot;
use fw_ui::IconName as L;
use gpui::*;
use fw_core::desktop::grid::{IconSize, Room};
use fw_core::desktop::items::{ItemId, Origin};
use fw_core::desktop::store::SortName;
use fw_win::ctxmenu::{ExtraItem, MenuOutcome, ShellItem, ShellTarget};
use fw_win::fileops::Transfer;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use super::menupoint::Via;
use super::menu_plan::{BgCmd, BgCtx, ItemCmd, ItemCtx, Row, SORT_ORDER, ViewCmd, background_menu, item_menu, item_quick, more_prefix, size_hint, sort_choice, sort_hint, view_menu};
use super::view::DesktopView;
use crate::fluent_menu::{self, Item, Menu, MenuIcon, MenuView, Pending, Quick, Sub};
use crate::t;

type Me = WeakEntity<DesktopView>;

const HIDDEN_VERBS: &[&str] = &[
	"open",
	"opencontaining",
	"opennewwindow",
	"opennewtab",
	"opennewprocess",
	"explore",
	"cut",
	"copy",
	"paste",
	"pastelink",
	"delete",
	"rename",
	"properties",
	"link",
	"copyaspath",
	"pintohome",
	"pintohomefile",
	"pintostartscreen",
	"unpinfromstartscreen",
	"windows.modernshare",
	"windows.share",
	"openas",
	"newfolder",
	"{9f156763-7844-4dc4-b2b1-901f640f5155}",
];

fn act(Me: &Me, F: impl Fn(&mut DesktopView, &mut Window, &mut Context<DesktopView>) + 'static) -> impl Fn(&mut Window, &mut App) + 'static {

	let Me = Me.clone();
	move |W, Cx| {
		let _ = Me.update(Cx, |v, Cx| F(v, W, Cx));
	}

}

fn icon(L: L) -> MenuIcon {
	MenuIcon::Lucide(L)
}

fn item_of(Me: &Me, Cmd: ItemCmd, Paths: &[PathBuf], Cx: &App) -> Item {
	match Cmd {
		ItemCmd::Open => Item::action(t!("Aç"), icon(L::SquareArrowOutUpRight), act(Me, |v, W, Cx| v.open_selection(W, Cx))).hint(crate::keymap_editor::menu_keys("Enter", Cx)),
		ItemCmd::OpenLocation => Item::action(t!("Dosya konumunu aç"), icon(L::FolderOpen), act(Me, |v, _, _| v.open_file_location())),
		ItemCmd::OpenWith => Item::action(t!("Birlikte aç…"), icon(L::AppWindow), act(Me, |v, _, Cx| v.open_with_selection(Cx))),
		ItemCmd::PinToDock => Item::action(t!("Dock'a sabitle"), icon(L::Pin), act(Me, |v, _, Cx| v.pin_selection_to_dock(Cx))),
		ItemCmd::CreateShortcut => Item::action(t!("Kısayol oluştur"), icon(L::Link), act(Me, |v, _, Cx| v.create_shortcuts(Cx))),
		ItemCmd::EmptyBin => Item::action(t!("Geri Dönüşüm Kutusu'nu boşalt"), icon(L::Trash), act(Me, |v, W, Cx| v.empty_bin(W, Cx))),
		ItemCmd::CopyPath => Item::action(t!("Öğe yolunu kopyala"), icon(L::ClipboardCopy), act(Me, |v, _, Cx| v.copy_paths_as_text(Cx))).hint(crate::keymap_editor::menu_keys("Ctrl+Shift+C", Cx)),
		ItemCmd::Compress => {
			let quick = Cx.global::<crate::settings::Settings>().quick_compress;
			let QuickItems = Paths.to_vec();
			let SubItems = crate::ctx_menu::compress_menu(Paths);
			match crate::ctx_menu::quick_compress_format(quick) {
				Some(F) => Item::sub_click(t!("Sıkıştır"), icon(L::Archive), SubItems, move |_, Cx| crate::ctx_menu::quick_compress(Cx, QuickItems.clone(), F)),
				None => Item::sub(t!("Sıkıştır"), icon(L::Archive), SubItems),
			}
		}
		ItemCmd::Extract => crate::ctx_menu::extract_item(Paths, Cx),
		ItemCmd::Properties => Item::action(t!("Özellikler"), icon(L::Wrench), act(Me, |v, _, Cx| v.properties(Cx))).hint(crate::keymap_editor::menu_keys("Alt+Enter", Cx)),
	}
}

fn cursor() -> (i32, i32) {

	let mut Pt = POINT::default();
	unsafe {
		let _ = GetCursorPos(&mut Pt);
	}
	(Pt.x, Pt.y)

}

fn shift_held() -> bool {
	unsafe {
		use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
		GetKeyState(VK_SHIFT.0 as i32) < 0
	}
}

fn should_use_classic(AlwaysClassic: bool, ShiftClassic: bool, ShiftHeld: bool) -> bool {
	AlwaysClassic || (ShiftHeld && ShiftClassic)
}

impl DesktopView {
	fn item_shell_target(&self, Ids: &[ItemId], UserOnly: bool, Single: bool) -> Option<ShellTarget> {

		let First = Ids.first().and_then(|I| self.item(I)).cloned();
		match First.filter(|_| !self.read_only()) {
			Some(It) if It.is_virtual() && self.is_scratch() => None,
			Some(It) if It.is_virtual() => Single.then(|| ShellTarget::One(PathBuf::from(It.id.as_str()))),
			Some(It) if UserOnly || Ids.iter().all(|I| self.item(I).is_some_and(|X| X.origin == It.origin)) => {
				let Paths = self.paths_of(Ids);
				match Paths.len() {
					0 => None,
					1 => Some(ShellTarget::One(Paths[0].clone())),
					_ => Some(ShellTarget::Items(Paths)),
				}
			}
			_ => None,
		}

	}

	pub(super) fn show_item_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Ids = self.selection_ids();
		if Ids.is_empty() {
			return;
		}
		let Me = Cx.entity().downgrade();
		let UserOnly = Ids.iter().all(|I| self.item(I).is_some_and(|It| It.origin == Origin::User));
		let Single = Ids.len() == 1;
		let Shift = shift_held();
		let MenuSet = &Cx.global::<crate::settings::Settings>().menu;
		if should_use_classic(MenuSet.always_classic, MenuSet.shift_classic, Shift) {
			if let Some(Target) = self.item_shell_target(&Ids, UserOnly, Single) {
				let Pt = cursor();
				let (Tx, Rx) = oneshot::channel();
				fw_win::sta::run_menu(move |Owner| {
					let r = match &Target {
						ShellTarget::One(P) => fw_win::ctxmenu::show_for_one(Owner, P, Pt, Shift, &[]),
						ShellTarget::Items(Paths) => fw_win::ctxmenu::show_for_items(Owner, Paths, Pt, Shift, &[]),
						ShellTarget::Background(Dir) => fw_win::ctxmenu::show_for_background(Owner, Dir, Pt, Shift, &[]),
					};
					if let Err(E) = &r {
						log::warn!("desktop native item menu: {E:#}");
					}
					let _ = Tx.send(r.ok());
				});
				Cx.spawn(async move |_, Cx| {
					let Outcome = Rx.await;
					let _ = Me.update(Cx, |v, Cx| match Outcome {
						Ok(Some(MenuOutcome::Rename)) => v.rename_from_menu(Cx),
						Ok(Some(MenuOutcome::Invoked(_))) => v.refresh(Cx),
						Ok(Some(MenuOutcome::OpenLocation(Target))) => {
							crate::dock::actions::run_foldwick(crate::dock::actions::show_in_folder_args(&Target));
						}
						_ => {}
					});
				})
				.detach();
				return;
			}
		}
		let Kinds = self.kinds_of(&Ids);
		let BinFull = Ids.iter().any(|I| self.item(I).is_some_and(|It| It.recycle_full == Some(true)));
		let DockPin = Single
			&& super::open::hands_over()
			&& self.item(&Ids[0]).is_some_and(|It| {
				It.is_virtual()
					|| It.is_dir
					|| std::path::Path::new(&It.name)
						.extension()
						.is_some_and(|E| E.eq_ignore_ascii_case("lnk") || E.eq_ignore_ascii_case("exe") || E.eq_ignore_ascii_case("url"))
			});
		let Archives = Ids.iter().all(|I| self.item(I).is_some_and(|It| fw_archive::is_supported(std::path::Path::new(&It.name))));
		let Ctx = ItemCtx { read_only: self.read_only(), bin_full: BinFull, bin_locked: self.is_scratch(), compress: Cx.global::<crate::settings::Settings>().menu.compress, archives: Archives, dock_pin: DockPin };
		let Items: Vec<Item> = item_menu(&Kinds, Ctx)
			.into_iter()
			.map(|row| match row {
				Row::Sep => Item::Separator,
				Row::More => Item::Sub { hint: None, mnemonic: None, label: t!("Diğer seçenekleri göster").into(), icon: icon(L::Ellipsis), items: Sub::Pending { key: "more", fallback: None }, click: None },
				Row::Cmd(Cmd, Enabled) => item_of(&Me, Cmd, &self.paths_of(&Ids), Cx).enabled(Enabled),
			})
			.collect();
		let Q = item_quick(&Kinds, Ctx);
		let quick = vec![
			Quick::new(L::Scissors, t!("Kes  (Ctrl+X)"), Q.cut, act(&Me, |v, _, Cx| v.copy_selection(Transfer::Move, Cx))),
			Quick::new(L::Copy, t!("Kopyala  (Ctrl+C)"), Q.copy, act(&Me, |v, _, Cx| v.copy_selection(Transfer::Copy, Cx))),
			Quick::new(L::TextCursorInput, t!("Yeniden adlandır  (F2)"), Q.rename, act(&Me, |v, w, Cx| v.begin_rename(w, Cx))),
			Quick::new(L::Trash, t!("Sil  (Del)"), Q.delete, act(&Me, |v, w, Cx| v.delete_selection(false, w, Cx))),
		];
		let View = fluent_menu::show_on_desktop(Menu { quick, items: Items }, Window.mouse_position(), Window, Cx);

		match self.item_shell_target(&Ids, UserOnly, Single) {
			Some(T) => self.load_shell(View.downgrade(), T, false, Vec::new(), Cx),
			None => {
				let none = self.shell_items_off();
				View.update(Cx, |M, Cx| M.set_pending("more", none, Cx));
			}
		}

	}

	fn shell_items_off(&self) -> Pending {

		let Why = if self.read_only() { t!("Salt okunur önizlemede kapalı") } else { t!("Bu öğeler için kullanılamıyor") };
		Pending::Ready(Rc::new(vec![Item::action(Why, MenuIcon::None, |_, _| {}).enabled(false)]))

	}

	pub(super) fn show_background_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Me = Cx.entity().downgrade();
		let ReadOnly = self.read_only();
		let Shift = shift_held();
		let MenuSet = &Cx.global::<crate::settings::Settings>().menu;
		if should_use_classic(MenuSet.always_classic, MenuSet.shift_classic, Shift) && !ReadOnly {
			if let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) {
				let Pt = cursor();
				let Extra = vec![
					ExtraItem { id: 1u32, label: t!("Yenile\tCtrl+R").into(), enabled: true },
					ExtraItem { id: 2u32, label: t!("Görüntü ayarları").into(), enabled: true },
					ExtraItem { id: 3u32, label: t!("Kişiselleştir").into(), enabled: true },
					ExtraItem { id: 4u32, label: t!("foldwick'te aç").into(), enabled: true },
				];
				let (Tx, Rx) = oneshot::channel();
				fw_win::sta::run_menu(move |Owner| {
					let r = fw_win::ctxmenu::show_for_background(Owner, &Dir, Pt, Shift, &Extra);
					if let Err(E) = &r {
						log::warn!("desktop native background menu: {E:#}");
					}
					let _ = Tx.send(r.ok());
				});
				Cx.spawn(async move |_, Cx| {
					let Outcome = Rx.await;
					let _ = Me.update(Cx, |v, Cx| match Outcome {
						Ok(Some(MenuOutcome::Custom(1u32))) => v.refresh(Cx),
						Ok(Some(MenuOutcome::Custom(2u32))) => v.open_settings_page("ms-settings:display"),
						Ok(Some(MenuOutcome::Custom(3u32))) => v.open_settings_page("ms-settings:personalization"),
						Ok(Some(MenuOutcome::Custom(4u32))) => v.open_desktop_folder(Cx),
						Ok(Some(MenuOutcome::Invoked(_))) => v.refresh(Cx),
						_ => {}
					});
				})
				.detach();
				return;
			}
		}
		let (Size, Room, Sort, Align, Auto) = {
			let St = self.store.get();
			(St.icon_size_step(), St.room, St.sort, St.align_to_grid, St.auto_arrange)
		};
		let (Undo, Redo) = crate::undo::next_labels();
		let Ctx = BgCtx {
			read_only: ReadOnly,
			clipboard_files: fw_win::clipboard::has_files() || fw_win::vfiles::clipboard_has(),
			undo: Undo.map(str::to_string),
			redo: Redo.map(str::to_string),
			has_folder: self.backend.as_ref().and_then(|B| B.target_dir()).is_some(),
			icons_forced_hidden: super::choices::hidden_by_settings(),
			slideshow: self.slideshow_running(),
			hide_refresh: !Cx.global::<crate::settings::Settings>().menu.refresh,
			hide_sort: !Cx.global::<crate::settings::Settings>().menu.sort,
			hide_terminal: !Cx.global::<crate::settings::Settings>().menu.terminal,
		};
		let P = crate::theme::Palette::for_window(Window);
		let Dot = |On: bool| if On { MenuIcon::Dot(P.text) } else { MenuIcon::None };
		let Shown = !super::choices::menu_hidden();

		let RoomItems: Vec<Item> = Room::ALL.iter().map(|&r| Item::action(room_label(r), Dot(Room == r), act(&Me, move |v, _, Cx| v.set_room(r, Cx)))).collect();
		let ViewItems: Vec<Item> = view_menu(&Ctx)
			.into_iter()
			.map(|row| match row {
				Row::Sep | Row::More => Item::Separator,
				Row::Cmd(Cmd, Enabled) => match Cmd {
					ViewCmd::Size(S) => Item::action(size_label(S), Dot(Size == S), act(&Me, move |v, _, Cx| v.set_icon_size(S, Cx))).hint(size_hint(S)),
					ViewCmd::Spacing => Item::sub(t!("Simge aralığı"), MenuIcon::None, RoomItems.clone()),
					ViewCmd::AutoArrange => Item::action(t!("Simgeleri otomatik düzenle"), MenuIcon::None, act(&Me, move |v, _, Cx| v.set_auto_arrange_mode(!Auto, Cx))).checked(Auto),
					ViewCmd::AlignToGrid => Item::action(t!("Simgeleri kılavuz çizgisine hizala"), MenuIcon::None, act(&Me, move |v, _, Cx| v.set_align(!Align, Cx))).checked(Align),
					ViewCmd::ShowIcons => Item::action(t!("Masaüstü öğelerini göster"), MenuIcon::None, act(&Me, move |v, _, Cx| v.set_show_icons(!Shown, Cx))).checked(Shown && Enabled),
				}
				.enabled(Enabled),
			})
			.collect();
		let SortItems: Vec<Item> = SORT_ORDER
			.iter()
			.map(|&K| {
				let item = Item::action(
					sort_label(K),
					Dot(Sort.key == K),
					act(&Me, move |v, _, Cx| {
						let Now = v.store.get().sort;
						let (Key, Descending) = sort_choice(Now.key, Now.descending, K);
						v.sort_by(Key, Descending, Cx)
					}),
				);
				match sort_hint(Sort.key, Sort.descending, K) {
					Some(H) => item.hint(H),
					None => item,
				}
			})
			.collect();

		let Items: Vec<Item> = background_menu(&Ctx)
			.into_iter()
			.map(|row| match row {
				Row::Sep => Item::Separator,
				Row::More => Item::Sub { hint: None, mnemonic: None, label: t!("Daha fazla seçenek göster").into(), icon: icon(L::Ellipsis), items: Sub::Pending { key: "more", fallback: None }, click: None },
				Row::Cmd(Cmd, Enabled) => match Cmd {
					BgCmd::View => Item::sub(crate::i18n::tx("Görünüm", "View"), icon(L::LayoutGrid), ViewItems.clone()),
					BgCmd::SortBy => Item::sub(t!("Sıralama ölçütü"), icon(L::ArrowUpDown), SortItems.clone()),
					BgCmd::Refresh => Item::action(t!("Yenile"), icon(L::RotateCw), act(&Me, |v, _, Cx| v.refresh(Cx))).hint(crate::keymap_editor::menu_keys("Ctrl+R", Cx)),
					BgCmd::New if ReadOnly => Item::action(t!("Yeni"), icon(L::CirclePlus), |_, _| {}).enabled(false),
					BgCmd::New => Item::Sub { hint: None, mnemonic: None, label: t!("Yeni").into(), icon: icon(L::CirclePlus), items: Sub::Pending { key: "new", fallback: Some(Rc::new(own_new_items(&Me))) }, click: None },
					BgCmd::Paste => Item::action(t!("Yapıştır"), icon(L::ClipboardPaste), act(&Me, |v, W, Cx| v.paste(Via::Menu, W, Cx))).hint(crate::keymap_editor::menu_keys("Ctrl+V", Cx)),
					BgCmd::PasteShortcut => Item::action(t!("Kısayol yapıştır"), icon(L::Link), act(&Me, |v, _, Cx| v.paste_shortcuts(Cx))),
					BgCmd::Undo(What) => Item::action(format!("{}: {What}", t!("Geri al")), icon(L::Undo2), act(&Me, |_, _, Cx| crate::undo::undo(Cx))).hint(crate::keymap_editor::menu_keys("Ctrl+Z", Cx)),
					BgCmd::Redo(What) => Item::action(format!("{}: {What}", t!("Yinele")), icon(L::Redo2), act(&Me, |_, _, Cx| crate::undo::redo(Cx))).hint(crate::keymap_editor::menu_keys("Ctrl+Y", Cx)),
					BgCmd::OpenTerminal => Item::action(crate::ctx_menu::terminal_labels().0, icon(L::SquareTerminal), act(&Me, |v, _, _| v.open_terminal_here()))
						.side(L::ShieldCheck, crate::ctx_menu::terminal_labels().1, true, act(&Me, |v, _, _| v.open_terminal_admin_here())),
					BgCmd::DisplaySettings => Item::action(t!("Görüntü ayarları"), icon(L::Monitor), act(&Me, |v, _, _| v.open_settings_page("ms-settings:display"))),
					BgCmd::NextBackground => Item::action(t!("Sonraki masaüstü arka planı"), icon(L::SkipForward), act(&Me, |v, _, _| v.next_background())),
					BgCmd::Personalize => Item::action(t!("Kişiselleştir"), icon(L::Palette), act(&Me, |v, _, _| v.open_settings_page("ms-settings:personalization"))),
					BgCmd::OpenInFoldwick => own_more_item(&Me, BgCmd::OpenInFoldwick),
				}
				.enabled(Enabled),
			})
			.collect();
		let View = fluent_menu::show_on_desktop(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);
		let Own = more_prefix(&Ctx);
		match self.backend.as_ref().and_then(|B| B.target_dir()).filter(|_| !ReadOnly) {
			Some(Dir) => self.load_shell(View.downgrade(), ShellTarget::Background(Dir), true, Own, Cx),
			None => {
				let none = with_own(Own.iter().map(|c| own_more_item(&Me, c.clone())).collect(), self.shell_items_off());
				View.update(Cx, |M, Cx| M.set_pending("more", none, Cx));
			}
		}

	}

	fn load_shell(&mut self, menu: WeakEntity<MenuView>, Target: ShellTarget, Background: bool, Own: Vec<BgCmd>, Cx: &mut Context<Self>) {

		let (Tx, Rx) = oneshot::channel();
		fw_win::sta::run_menu(move |Owner| {
			let _ = Tx.send(fw_win::ctxmenu::build(Owner, &Target, false).map_err(|E| format!("{E:#}")));
		});
		let Me = Cx.entity().downgrade();
		Cx.spawn(async move |_, Cx| {
			let Result = Rx.await.unwrap_or_else(|_| Err("cancelled".into()));
			Cx.update(|Cx| {
				let (More, New) = match Result {
					Ok((Session, Shell)) => split_shell_items(&Me, Session, Shell, Background, Cx),
					Err(E) => {
						log::warn!("desktop shell menu: {E}");
						(Pending::Failed, Pending::Failed)
					}
				};
				let More = with_own(Own.iter().map(|c| own_more_item(&Me, c.clone())).collect(), More);
				let Inline = !Cx.global::<crate::settings::Settings>().menu.shell_submenu;
				if let Some(M) = menu.upgrade() {
					M.update(Cx, |M, Cx| {
						M.set_pending("more", More, Cx);
						if Background {
							M.set_pending("new", New, Cx);
						}
						if Inline {
							M.inline_pending("more", Cx);
						}
					});
				}
			});
		})
		.detach();

	}
}

fn size_label(S: IconSize) -> &'static str {
	match S {
		IconSize::Large => t!("Büyük simgeler"),
		IconSize::Medium => t!("Orta boyutlu simgeler"),
		IconSize::Small => t!("Küçük simgeler"),
	}
}

fn room_label(r: Room) -> &'static str {
	match r {
		Room::Narrow => t!("Dar"),
		Room::Normal => t!("Normal"),
		Room::Wide => t!("Geniş"),
		Room::ExtraWide => t!("Çok geniş"),
	}
}

fn sort_label(K: SortName) -> &'static str {
	match K {
		SortName::Name => t!("Ad"),
		SortName::Size => t!("Boyut"),
		SortName::Type => t!("Öğe türü"),
		SortName::Modified => t!("Değiştirme tarihi"),
	}
}

fn own_more_item(Me: &Me, Cmd: BgCmd) -> Item {
	match Cmd {
		BgCmd::OpenInFoldwick => Item::action(t!("foldwick'te aç"), icon(L::FolderOpen), act(Me, |v, _, Cx| v.open_desktop_folder(Cx))),
		_ => Item::action("", MenuIcon::None, |_, _| {}).enabled(false),
	}
}

fn with_own(Own: Vec<Item>, Shell: Pending) -> Pending {

	if Own.is_empty() {
		return Shell;
	}
	let mut Items = Own;
	match Shell {
		Pending::Ready(List) => {
			if !List.is_empty() {
				Items.push(Item::Separator);
				Items.extend(List.iter().cloned());
			}
		}
		Pending::Failed => {
			Items.push(Item::Separator);
			Items.push(Item::action(t!("Seçenekler yüklenemedi"), MenuIcon::None, |_, _| {}).enabled(false));
		}
	}
	Pending::Ready(Rc::new(Items))

}

fn own_new_items(Me: &Me) -> Vec<Item> {
	vec![
		Item::action(t!("Klasör"), MenuIcon::Tinted(L::Folder, crate::theme::kind_color(crate::icons::Category::Folder, true)), act(Me, |v, _, cx| v.new_item(true, Via::Menu, cx))).hint("Ctrl+Shift+N"),
		Item::action(t!("Metin belgesi"), icon(L::FileText), act(Me, |v, _, cx| v.new_item(false, Via::Menu, cx))),
	]
}

fn split_shell_items(Me: &Me, Session: u64, Shell: Vec<ShellItem>, Background: bool, Cx: &mut App) -> (Pending, Pending) {

	let Hidden = |It: &ShellItem| !It.verb.is_empty() && HIDDEN_VERBS.contains(&It.verb.to_ascii_lowercase().as_str());
	let HasChildVerb = |It: &ShellItem, Verb: &str| It.children.iter().any(|c| c.verb.eq_ignore_ascii_case(Verb));
	let mut More = Vec::new();
	let mut New: Option<Vec<ShellItem>> = None;
	for It in Shell {
		if !It.children.is_empty() && HasChildVerb(&It, "NewFolder") {
			New = Some(It.children.clone());
			continue;
		}
		if Hidden(&It) {
			continue;
		}
		More.push(It);
	}
	let More = Pending::Ready(Rc::new(to_items(Me, Session, &tidy(More), Cx)));
	let New = match New.filter(|_| Background) {
		Some(v) => {
			let Rest: Vec<ShellItem> = v.into_iter().filter(|c| !c.verb.eq_ignore_ascii_case("NewFolder") && !c.verb.eq_ignore_ascii_case(".txt")).collect();
			let mut Items = own_new_items(Me);
			let Rest = to_items(Me, Session, &tidy(Rest), Cx);
			if !Rest.is_empty() {
				Items.push(Item::Separator);
				Items.extend(Rest);
			}
			Pending::Ready(Rc::new(Items))
		}
		None => Pending::Failed,
	};
	(More, New)

}

fn tidy(Items: Vec<ShellItem>) -> Vec<ShellItem> {

	let mut Out: Vec<ShellItem> = Vec::with_capacity(Items.len());
	for It in Items {
		if It.separator && Out.last().is_none_or(|L| L.separator) {
			continue;
		}
		Out.push(It);
	}
	while Out.last().is_some_and(|L| L.separator) {
		Out.pop();
	}
	Out

}

fn to_items(Me: &Me, Session: u64, Items: &[ShellItem], Cx: &mut App) -> Vec<Item> {
	Items
		.iter()
		.map(|It| {
			if It.separator {
				return Item::Separator;
			}
			let Icon = It.icon.as_ref().map(|I| fluent_menu::shell_menu_icon(I, Cx)).unwrap_or(MenuIcon::None);
			if !It.children.is_empty() {
				return Item::Sub { hint: None, mnemonic: It.mnemonic, label: It.label.clone().into(), icon: Icon, items: Sub::Items(Rc::new(to_items(Me, Session, &tidy(It.children.clone()), Cx))), click: None };
			}
			let (Id, Me) = (It.id, Me.clone());
			let mut item = Item::action(It.label.clone(), Icon, move |_, Cx| invoke_shell(&Me, Session, Id, Cx)).enabled(It.enabled).checked(It.checked).mnemonic(It.mnemonic);
			if let Some(H) = &It.hint {
				item = item.hint(H.clone());
			}
			item
		})
		.collect()
}

fn invoke_shell(Me: &Me, Session: u64, Id: u32, Cx: &mut App) {

	let (Tx, Rx) = oneshot::channel();
	fw_win::sta::run_menu(move |Owner| {
		let r = fw_win::ctxmenu::invoke(Owner, Session, Id, cursor());
		if let Err(E) = &r {
			log::warn!("desktop shell command: {E:#}");
		}
		let _ = Tx.send(r.ok());
	});
	let Me = Me.clone();
	Cx.spawn(async move |Cx| {
		let Outcome = Rx.await;
		let _ = Me.update(Cx, |v, Cx| match Outcome {
			Ok(Some(MenuOutcome::Rename)) => v.rename_from_menu(Cx),
			Ok(Some(MenuOutcome::Invoked(_))) => v.refresh(Cx),
			Ok(Some(MenuOutcome::OpenLocation(Target))) => {
				crate::dock::actions::run_foldwick(crate::dock::actions::show_in_folder_args(&Target));
			}
			_ => {}
		});
	})
	.detach();

}

#[cfg(test)]
mod tests {
	use super::should_use_classic;

	#[test]
	fn classic_menu_setting_matrix() {

		assert!(!should_use_classic(false, false, false));
		assert!(!should_use_classic(false, false, true));
		assert!(!should_use_classic(false, true, false));
		assert!(should_use_classic(false, true, true));
		assert!(should_use_classic(true, false, false));
		assert!(should_use_classic(true, false, true));
		assert!(should_use_classic(true, true, false));
		assert!(should_use_classic(true, true, true));

	}
}
