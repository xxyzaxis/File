use std::path::PathBuf;
use std::rc::Rc;

use futures::channel::oneshot;
use fw_ui::IconName as L;
use gpui::*;
use fw_core::{Location, SortDir, SortKey};
use fw_win::ctxmenu::{MenuOutcome, ShellItem, ShellTarget};
use fw_win::fileops::Transfer;
#[cfg(windows)]
use windows::Win32::Foundation::POINT;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::fluent_menu::{self, Item, Menu, MenuIcon, Pending, Quick, Sub};
use crate::folder_view::{FolderEvent, FolderView, GroupBy, ViewMode};
use crate::t;

const HIDDEN_VERBS: &[&str] = &[
	"open",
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

type Me = WeakEntity<FolderView>;

#[cfg(windows)]
static BRIDGE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[cfg(windows)]
pub(crate) fn find_bridge() {

	use fw_win::dock::pins::{Disk, RealDisk};
	if let Some(Exe) = RealDisk.registered("Adobe Bridge.exe")
		&& Exe.is_absolute() && Exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Adobe Bridge.exe")) && Exe.is_file()
	{
		let _ = BRIDGE.set(Exe);
	}

}

#[cfg(windows)]
fn bridge_file(Items: &[PathBuf], SingleDir: bool, InArchive: bool) -> Option<&PathBuf> {

	let [File] = Items else { return None };
	(!SingleDir && !InArchive && File.is_absolute() && !fw_win::ftp::is_remote(File)).then_some(File)

}

#[cfg(windows)]
fn bridge_folder(location: &Location, Local: impl FnOnce(char) -> bool) -> Option<&PathBuf> {

	use std::path::{Component, Prefix};
	let Location::Path(Dir) = location else { return None };
	let Some(Component::Prefix(prefix)) = Dir.components().next() else { return None };
	let Prefix::Disk(Letter) = prefix.kind() else { return None };
	(Dir.is_absolute() && Local(Letter as char) && !Dir.ancestors().any(crate::archive_view::may_be_archive_name)).then_some(Dir)

}

#[cfg(windows)]
fn bridge_row(Me: &Me, Exe: &'static PathBuf, path: PathBuf) -> Item {
	Item::action(t!("Adobe Bridge'de aç"), icon(L::Images), act(Me, move |_, _, Cx| {
		let path = path.clone();
		Cx.spawn(async move |This, Cx| {
			let Result = Cx.background_spawn(async move { std::process::Command::new(Exe).arg(path).spawn() }).await;
			if let Err(E) = Result {
				let _ = This.update(Cx, |v, Cx| v.show_error(format!("Adobe Bridge: {E}"), Cx));
			}
		})
		.detach();
	}))
}

fn act(Me: &Me, F: impl Fn(&mut FolderView, &mut Window, &mut Context<FolderView>) + 'static) -> impl Fn(&mut Window, &mut App) + 'static {

	let Me = Me.clone();
	move |w, Cx| {
		let _ = Me.update(Cx, |v, Cx| F(v, w, Cx));
	}

}

fn icon(L: L) -> MenuIcon {
	MenuIcon::Lucide(L)
}

const DEFERRED_KEYS: [&str; fw_win::ctxmenu::MAX_DEFERRED] = ["shell-later-0", "shell-later-1", "shell-later-2", "shell-later-3"];

const PREPARE_AFTER: std::time::Duration = std::time::Duration::from_millis(350);
const PREPARED_FOR: std::time::Duration = std::time::Duration::from_secs(30);

const SHELL_WAIT: std::time::Duration = std::time::Duration::from_millis(120);
const SHELL_WAIT_STEP: std::time::Duration = std::time::Duration::from_millis(8);
const SHELL_WAIT_STEPS: u32 = (SHELL_WAIT.as_millis() / SHELL_WAIT_STEP.as_millis()) as u32;

fn ready_first(v: MenuFirst) -> oneshot::Receiver<MenuFirst> {

	let (Tx, Rx) = oneshot::channel();
	let _ = Tx.send(v);
	Rx

}

static MORE_SEEN: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashSet<String>>> =
	std::sync::LazyLock::new(Default::default);

fn more_kind(Background: bool, Items: &[PathBuf]) -> String {

	if Background {
		return "<background>".into();
	}
	match Items {
		[One] => One.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_else(|| "<none>".into()),
		_ => "<several>".into(),
	}

}

fn remember_more(kind: String, HasItems: bool) {

	let mut Seen = MORE_SEEN.lock();
	if HasItems {
		Seen.insert(kind);
	} else {
		Seen.remove(&kind);
	}

}

fn hold_more(Inline: bool, kind: &str) -> bool {
	Inline || !MORE_SEEN.lock().contains(kind)
}

type MenuFirst = (Result<(u64, Vec<ShellItem>), String>, Vec<Packaged>);
type MenuLater = Result<Vec<(u8, Vec<ShellItem>)>, String>;
type MenuOpenWith = Vec<fw_win::openwith::App>;

pub(crate) struct MenuJob {
	first: oneshot::Receiver<MenuFirst>,
	later: oneshot::Receiver<MenuLater>,
	open_with: oneshot::Receiver<MenuOpenWith>,
}

pub(crate) struct PreparedMenu {
	key: Vec<PathBuf>,
	at: std::time::Instant,
	job: MenuJob,
}

fn start_menu_job(Target: ShellTarget, PkgItems: Vec<PathBuf>, Background: bool) -> MenuJob {

	let (Tx, First) = oneshot::channel();
	let (TxLater, Later) = oneshot::channel();
	let PkgForMenu = PkgItems.clone();
	fw_win::sta::run_menu(move |Owner| {
		let packaged = packaged_commands(fw_win::pkgverbs::for_items(&PkgForMenu, Background));
		let Built = if Background { fw_win::ctxmenu::build(Owner, &Target, false) } else { fw_win::ctxmenu::build_deferring(Owner, &Target) };
		let Built = Built.map_err(|E| format!("{E:#}"));
		let Later = Built.as_ref().ok().filter(|(_, Items)| Items.iter().any(|I| I.deferred.is_some())).map(|(s, _)| *s);
		let _ = Tx.send((Built, packaged));
		let _ = TxLater.send(match Later {
			Some(Session) => fw_win::ctxmenu::fill_deferred(Session).map_err(|E| format!("{E:#}")),
			None => Ok(Vec::new()),
		});
	});
	let (TxOw, OpenWith) = oneshot::channel();
	let Ext = fw_win::openwith::ext_for_items(&PkgItems);
	std::thread::spawn(move || {
		let Handlers = Ext.as_deref().map(fw_win::openwith::handlers).unwrap_or_default();
		let _ = TxOw.send(Handlers);
	});
	MenuJob { first: First, later: Later, open_with: OpenWith }

}

#[cfg(windows)]
fn cursor() -> (i32, i32) {

	let mut Pt = POINT::default();
	unsafe {
		let _ = GetCursorPos(&mut Pt);
	}
	(Pt.x, Pt.y)

}

#[cfg(not(windows))]
fn cursor() -> (i32, i32) {
	(0, 0)
}

impl FolderView {
	pub fn show_context_menu(&mut self, Background: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.location().cloud_address().is_some() {
			if self.loading || self.error.is_some() { return }
			let Me = Cx.entity().downgrade();
			let mut menu = Menu::default();
			if Background {
				menu.items.extend([own_new_folder(&Me), own_new_text(&Me)]);
			} else {
				menu.items.push(Item::action(t!("Aç"), icon(L::FolderOpen), act(&Me, |v, _, Cx| v.open_from_menu(Cx))).hint(crate::keymap_editor::menu_keys("Enter", Cx)));
				menu.items.push(Item::action(t!("Kes"), icon(L::Scissors), act(&Me, |v, w, Cx| v.copy_to_clipboard(Transfer::Move, w, Cx))));
				menu.items.push(Item::action(t!("Kopyala"), icon(L::Copy), act(&Me, |v, w, Cx| v.copy_to_clipboard(Transfer::Copy, w, Cx))));
				if self.selected.len() == 1 {
					menu.items.push(Item::action(t!("Yeniden adlandır"), icon(L::TextCursorInput), act(&Me, |v, w, Cx| v.begin_rename(w, Cx))).hint("F2"));
				}
				menu.items.push(Item::action(t!("Sil"), icon(L::Trash), act(&Me, |v, w, Cx| v.delete_selected(w.modifiers().shift, w, Cx))).hint("Del"));
			}
			if Background || self.selected_is_single_dir() {
				menu.items.push(Item::action(t!("Yapıştır"), icon(L::ClipboardPaste), act(&Me, move |v, w, Cx| {
					if Background { v.paste(w, Cx); } else { v.paste_into_selected(w, Cx); }
				})).enabled(crate::ops::cloud_clipboard() || fw_win::clipboard::has_files()));
			}
			if Background {
				menu.items.push(Item::action(t!("Yenile"), icon(L::RotateCw), act(&Me, |v, _, Cx| v.refresh(Cx))));
			}
			fluent_menu::show_context(menu, Window.mouse_position(), Window, Cx);
			return;
		}
		if matches!(self.location(), fw_core::history::Location::Shell { .. }) {
			if shift_down() {
				self.show_shell_folder_menu(Background, Cx);
			} else {
				self.show_shell_fluent_menu(Background, Window, Cx);
			}
			return;
		}
		#[cfg(windows)]
		let Shift = unsafe {
			use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
			GetKeyState(VK_SHIFT.0 as i32) < 0
		};
		#[cfg(not(windows))]
		let Shift = false;
		let MenuSet = &Cx.global::<crate::settings::Settings>().menu;
		if (Shift && MenuSet.shift_classic) || MenuSet.always_classic {
			self.show_native_menu(Background, Window, Cx);
			return;
		}
		let Items = if Background { Vec::new() } else { self.selection_paths() };
		let Some(Dir) = self.menu_dir(&Items) else { return };
		let Background = Background || Items.is_empty();
		let Me = Cx.entity().downgrade();
		let menu = if Background { self.background_menu(&Me, &Dir, Cx) } else { self.items_menu(&Me, &Dir, &Items, Cx) };
		let Target = if Background { ShellTarget::Background(Dir.clone()) } else { ShellTarget::Items(Items.clone()) };
		let PkgItems = if Background { vec![Dir.clone()] } else { Items.clone() };
		let Job = match self.prepared_menu.take() {
			Some(P) if !Background && P.key == Items && P.at.elapsed() < PREPARED_FOR => P.job,
			_ => start_menu_job(Target, PkgItems, Background),
		};
		let Pos = Window.mouse_position();
		let MenuJob { first: mut First, later: Later, open_with: OpenWith } = Job;
		match First.try_recv() {
			Ok(None) => {
				Cx.spawn_in(Window, async move |This, Cx| {
					for _ in 0..SHELL_WAIT_STEPS {
						Cx.background_executor().timer(SHELL_WAIT_STEP).await;
						match First.try_recv() {
							Ok(None) => continue,
							Ok(Some(v)) => First = ready_first(v),
							Err(_) => {}
						}
						break;
					}
					let Job = MenuJob { first: First, later: Later, open_with: OpenWith };
					let _ = This.update_in(Cx, |v, Window, Cx| v.open_context_menu(menu, Pos, Background, Dir, Items, Job, Window, Cx));
				})
				.detach();
				return;
			}
			Ok(Some(v)) => First = ready_first(v),
			Err(_) => {}
		}
		self.open_context_menu(menu, Pos, Background, Dir, Items, MenuJob { first: First, later: Later, open_with: OpenWith }, Window, Cx);

	}

	#[allow(clippy::too_many_arguments)]
	fn open_context_menu(&mut self, menu: Menu, Pos: Point<Pixels>, Background: bool, Dir: PathBuf, Items: Vec<PathBuf>, Job: MenuJob, Window: &mut Window, Cx: &mut Context<Self>) {

		let Me = Cx.entity().downgrade();
		let MoreKey = more_kind(Background, &Items);
		let InlineMore = !Cx.global::<crate::settings::Settings>().menu.shell_submenu;
		let MenuView = if hold_more(InlineMore, &MoreKey) {
			fluent_menu::show_context_holding(menu, Pos, "more", Window, Cx)
		} else {
			fluent_menu::show_context(menu, Pos, Window, Cx)
		};
		let SendTo = !Background && send_to_fits(&Items, Cx);
		let Drives = if SendTo { self.send_to_drives(Cx) } else { Vec::new() };
		let SendItems = Items.clone();
		let Names = variable_names(&Items, &Dir);
		let OwnWallpaper = !Background && Items.len() == 1 && fw_win::fileactions::is_image(&Items[0]);
		let MenuJob { first: Rx, later: RxLater, open_with: RxOw } = Job;
		let MenuWeak = MenuView.downgrade();
		let OwWeak = MenuWeak.clone();
		let OwMe = Me.clone();
		let OwExt = fw_win::openwith::ext_for_items(&Items);
		let OwItems = Items.clone();
		let OwFirst = if Background { None } else { Items.first().cloned() };
		let OwOnly = OwExt.as_deref().is_some_and(|E| fw_core::openrules::only_these(&fw_win::openrules::rules(), E.trim_start_matches('.')));
		let OthersExt = OwExt.clone();
		Cx.spawn(async move |_, Cx| {
			let (Apps, Own, Others) = Cx
				.background_spawn(async move {
					let mut Apps = RxOw.await.unwrap_or_default();
					let Own: Vec<OwnProgram> = OwFirst
						.map(|F| fw_win::openrules::programs_for(&F))
						.unwrap_or_default()
						.into_iter()
						.map(|Program| {
							let Icon = fw_win::thumbs::get_image(std::path::Path::new(&Program), 32, fw_win::thumbs::Kind::Icon).ok();
							(Program, Icon)
						})
						.collect();
					if OwOnly && !Own.is_empty() {
						Apps.clear();
					}
					#[cfg(target_os = "linux")]
					let Others = OthersExt.as_deref().map(fw_win::openwith::other_apps).unwrap_or_default();
					#[cfg(not(target_os = "linux"))]
					let Others: Vec<fw_win::openwith::App> = { let _ = OthersExt; Vec::new() };
					(Apps, Own, Others)
				})
				.await;
			let _ = Cx.update(|Cx| {
				if let Some(M) = OwWeak.upgrade() {
					let pending = open_with_pending(&OwMe, Own, OwExt.clone(), Apps, Others, OwItems.clone(), Cx);
					M.update(Cx, |M, Cx| M.set_pending("openwith", pending, Cx));
				}
			});
		})
		.detach();
		let SendNames: std::sync::Arc<parking_lot::Mutex<Option<Vec<String>>>> = std::sync::Arc::new(parking_lot::Mutex::new(None));
		if SendTo {
			let StWeak = MenuWeak.clone();
			let StDrives = Drives.clone();
			let StItems = SendItems.clone();
			let StNames = SendNames.clone();
			Cx.spawn(async move |_, Cx| {
				let (Tx, Rx) = oneshot::channel::<Vec<SendTarget>>();
				std::thread::spawn(move || {
					let Targets = send_to_targets();
					*StNames.lock() = Some(Targets.iter().map(|(T, _)| T.name.clone()).collect());
					let _ = Tx.send(Targets);
				});
				let Targets = Rx.await.unwrap_or_default();
				let _ = Cx.update(|Cx| {
					if let Some(M) = StWeak.upgrade() {
						let pending = send_to_items(Targets, StDrives, StItems);
						M.update(Cx, |M, Cx| M.set_pending("sendto", pending, Cx));
					}
				});
			})
			.detach();
		}
		Cx.spawn(async move |_, Cx| {
			let (Result, packaged) = Rx.await.unwrap_or_else(|_| (Err("cancelled".into()), Vec::new()));
			if SendTo {
				for _ in 0..25 {
					if SendNames.lock().is_some() {
						break;
					}
					Cx.background_executor().timer(std::time::Duration::from_millis(8)).await;
				}
			}
			let SendNames: Vec<String> = SendNames.lock().clone().unwrap_or_default();
			let Session = Result.as_ref().ok().map(|(s, _)| *s);
			Cx.update(|Cx| {
				let (More, _open_with, New) = match Result {
					Ok((Session, mut Shell)) => {
						Shell.retain(|It| !(It.deferred.is_some() && It.verb.eq_ignore_ascii_case("openas")) && !(It.verb.eq_ignore_ascii_case("openas") && !It.children.is_empty()));
						if OwnWallpaper {
							Shell.retain(|It| !It.verb.eq_ignore_ascii_case("setdesktopwallpaper"));
						}
						split_shell_items(&Me, Session, Shell, Background, &SendNames, Cx)
					}
					Err(E) => {
						log::warn!("shell menu: {E}");
						(Pending::Failed, Pending::Failed, Pending::Failed)
					}
				};
				let _ = _open_with;
				let mut packaged = packaged;
				if fw_win::shell::is_inalterm_selected() {
					packaged.retain(|P| !fw_win::pkgverbs::is_windows_terminal_family(&P.family));
				}
				let More = with_packaged(packaged, More, &Cx.global::<crate::settings::Settings>().menu, &Names);
				if let Pending::Ready(v) = &More {
					remember_more(MoreKey, !v.is_empty());
				}
				let Inline = !Cx.global::<crate::settings::Settings>().menu.shell_submenu;
				if let Some(M) = MenuWeak.upgrade() {
					M.update(Cx, |M, Cx| {
						M.set_pending("more", More, Cx);
						M.set_pending("new", New, Cx);
						if Inline {
							M.inline_pending("more", Cx);
						}
					});
				}
			});
			let Filled = RxLater.await.unwrap_or_else(|_| Err("cancelled".into()));
			let Some(Session) = Session else { return };
			let _ = Cx.update(|Cx| {
				let Some(M) = MenuWeak.upgrade() else { return };
				match Filled {
					Ok(Subs) => {
						for (K, Children) in Subs {
							let Items = Pending::Ready(Rc::new(to_items(&Me, Session, &tidy(Children), Cx)));
							if let Some(&Key) = DEFERRED_KEYS.get(K as usize) {
								M.update(Cx, |M, Cx| M.set_pending(Key, Items, Cx));
							}
						}
					}
					Err(E) => {
						log::warn!("shell menu, submenus left for later: {E}");
						for Key in DEFERRED_KEYS {
							M.update(Cx, |M, Cx| M.set_pending(Key, Pending::Failed, Cx));
						}
					}
				}
			});
		})
		.detach();

	}

	pub(crate) fn menu_prefetch_hover(&mut self, Vi: usize, On: bool, Cx: &mut Context<Self>) {

		self.prefetch_serial += 1;
		if !On || !Cx.global::<crate::settings::Settings>().menu.prepare_on_hover {
			return;
		}
		let Serial = self.prefetch_serial;
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(PREPARE_AFTER).await;
			let _ = This.update(Cx, |v, Cx| {
				if v.prefetch_serial == Serial {
					v.prepare_menu_for(Vi, Cx);
				}
			});
		})
		.detach();

	}

	fn prepare_menu_for(&mut self, Vi: usize, Cx: &mut Context<Self>) {

		if fluent_menu::is_open(Cx) || self.native_menu || self.renaming.is_some() {
			return;
		}
		if matches!(self.location(), fw_core::history::Location::Shell { .. }) {
			return;
		}
		let Some(&Ei) = self.visible.get(Vi) else { return };
		let Items: Vec<PathBuf> = if self.selected.contains(&Ei) { self.selection_paths() } else { self.path_of(Ei).into_iter().collect() };
		if Items.is_empty() || self.menu_dir(&Items).is_none() {
			return;
		}
		if self.prepared_menu.as_ref().is_some_and(|P| P.key == Items && P.at.elapsed() < PREPARED_FOR) {
			return;
		}
		let Job = start_menu_job(ShellTarget::Items(Items.clone()), Items.clone(), false);
		self.prepared_menu = Some(PreparedMenu { key: Items, at: std::time::Instant::now(), job: Job });

	}

	fn quick_clipboard(&self, Me: &Me, WithItems: bool) -> Vec<Quick> {

		let PasteOk = crate::ops::cloud_clipboard() || fw_win::clipboard::can_paste();
		if !WithItems {
			return vec![
				Quick::new(L::ClipboardPaste, t!("Yapıştır  (Ctrl+V)"), PasteOk, act(Me, |v, w, cx| v.paste(w, cx))).key('p'),
				Quick::new(L::Wrench, t!("Özellikler  (Alt+Enter)"), true, act(Me, |v, _, cx| v.folder_properties(cx))).key('r'),
			];
		}
		let mut quick = vec![
			Quick::new(L::Scissors, t!("Kes  (Ctrl+X)"), true, act(Me, |v, w, cx| v.copy_to_clipboard(Transfer::Move, w, cx))).key('t'),
			Quick::new(L::Copy, t!("Kopyala  (Ctrl+C)"), true, act(Me, |v, w, cx| v.copy_to_clipboard(Transfer::Copy, w, cx))).key('c'),
			Quick::new(
				L::ClipboardPaste,
				t!("Yapıştır  (Ctrl+V)"),
				PasteOk,
				act(Me, |v, w, cx| if v.selected_is_single_dir() { v.paste_into_selected(w, cx) } else { v.paste(w, cx) }),
			)
			.key('p'),
			Quick::new(L::TextCursorInput, t!("Yeniden adlandır  (F2)"), true, act(Me, |v, w, cx| v.rename_selection(w, cx))).key('m'),
			Quick::new(L::Share2, t!("Paylaş"), true, act(Me, |v, w, cx| v.share(w, cx))),
			Quick::new(L::Trash, t!("Sil  (Del)"), true, act(Me, |v, w, cx| v.delete_selected(w.modifiers().shift, w, cx))).key('d'),
			Quick::new(L::Wrench, t!("Özellikler  (Alt+Enter)"), true, act(Me, |v, _, cx| v.properties(cx))).key('r'),
		];
		if cfg!(target_os = "linux") {
			quick.retain(|q| q.icon != L::Share2);
		}
		quick

	}

	fn items_menu(&self, Me: &Me, Dir: &std::path::Path, Items: &[PathBuf], Cx: &mut Context<Self>) -> Menu {

		let SingleDir = Items.len() == 1 && self.selected_is_single_dir();
		let InArchive = Items.iter().any(|P| crate::archive_view::split(P).is_some() && !P.exists());
		let SingleArchive = Items.len() == 1
			&& !SingleDir
			&& Cx.global::<crate::settings::Settings>().browse_archives
			&& ((Items[0].exists() && crate::archive_view::is_browsable(&Items[0]))
				|| (InArchive && crate::archive_view::is_browsable_by_name(&Items[0])));
		let HasFiles = !self.selected_is_single_dir() || Items.len() > 1;
		let TargetDir = if SingleDir { Items[0].clone() } else { Dir.to_path_buf() };
		let Prefs = Cx.global::<crate::settings::Settings>();
		let (Mp, ShowFlatten, ExplorerTheme) = (Prefs.menu.clone(), Prefs.show_flatten, Prefs.windows_file_explorer_theme);
		let mut v: Vec<Item> = Vec::new();

		let OpenIcon = if ExplorerTheme {
			Items
				.first()
				.and_then(|path| {
					let Parsing = path.to_string_lossy();
					self.images.update(Cx, |Images, Cx| Images.shell_icon_ui(&Parsing, 16, Cx))
				})
				.map(MenuIcon::Image)
				.or_else(|| {
					if let Some(Img) = Items.first().and_then(|P| self.row_icon_of(P, Cx)) {
						return Some(MenuIcon::Image(Img));
					}
					let FirstIsDir = SingleDir || Items.first().is_some_and(|P| P.is_dir());
					crate::settings::windows_placeholder_icons_for(FirstIsDir).then_some(MenuIcon::None)
				})
				.unwrap_or_else(|| {
					if SingleDir {
						MenuIcon::Tinted(L::Folder, crate::theme::kind_color(crate::icons::Category::Folder, true))
					} else {
						let Ext = Items.first().and_then(|path| path.extension()).map(|Ext| Ext.to_string_lossy().to_lowercase()).unwrap_or_default();
						MenuIcon::Lucide(crate::icons::icon_for(crate::icons::category_for_ext(&Ext)))
					}
				})
		} else {
			icon(L::SquareArrowOutUpRight)
		};
		let mut OpenRow = None;
		if Mp.open {
			OpenRow = Some(v.len());
			v.push(Item::action(t!("Aç"), OpenIcon, act(Me, |v, _, Cx| v.open_from_menu(Cx))).hint(crate::keymap_editor::menu_keys("Enter", Cx)));
		}
		if Items.len() == 1 && !InArchive && Items[0].extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk")) {
			let Link = Items[0].clone();
			v.push(Item::action(t!("Dosya konumunu aç"), icon(L::FolderOpen), act(Me, move |_, _, Cx| {
				let Link = Link.clone();
				Cx.spawn(async move |This, Cx| {
					let Target = Cx.background_executor().spawn(async move { fw_win::shortcut::resolve(&Link).ok().map(|I| I.target) }).await;
					let Some(Target) = Target.filter(|T| !T.as_os_str().is_empty()) else { return };
					let (Some(Parent), Some(Name)) = (Target.parent(), Target.file_name()) else { return };
					let (Parent, Name) = (Parent.to_path_buf(), Name.to_string_lossy().into_owned());
					let _ = This.update(Cx, |v, Cx| {
						v.set_reselect(Name);
						v.navigate(Location::Path(Parent), Cx);
					});
				})
				.detach();
			})));
		}
		let mut TypeAt = v.len();
		if SingleDir || SingleArchive {
			let Opened = if SingleArchive { Items[0].clone() } else { TargetDir.clone() };
			let (A, Bg, B) = (Opened.clone(), Opened.clone(), Opened);
			if Mp.open_in_new_tab {
				let Run = act(Me, move |_, _, Cx| Cx.emit(FolderEvent::OpenInNewTab(Location::Path(A.clone()))));
				match OpenRow {
					Some(Ix) if !Mp.open_in_background_tab => {
						v[Ix] = v[Ix].clone().side(L::SquarePlus, t!("Yeni sekmede aç"), false, Run)
					}
					_ => v.push(Item::action(t!("Yeni sekmede aç"), icon(L::SquarePlus), Run).hint(crate::keymap_editor::menu_keys("Shift+Enter", Cx))),
				}
			}
			if Mp.open_in_background_tab {
				let Run = act(Me, move |_, _, Cx| Cx.emit(FolderEvent::OpenInBackgroundTab(Location::Path(Bg.clone()))));
				v.push(Item::action(t!("Yeni sekmede arka planda aç"), icon(L::SquarePlus), Run));
			}
			if Mp.open_in_new_tab || Mp.open_in_background_tab {
				TypeAt = v.len();
			}
			if Mp.open_in_new_window {
				v.push(Item::action(t!("Yeni pencerede aç"), icon(L::AppWindow), act(Me, move |_, _, Cx| {
					Cx.emit(FolderEvent::OpenInNewWindow(Location::Path(B.clone())))
				})));
			}
			if self.dual {
				let c = TargetDir.clone();
				v.push(Item::action(t!("Diğer panelde aç"), icon(L::Columns2), act(Me, move |_, _, Cx| {
					Cx.emit(FolderEvent::OpenInOtherPane(Location::Path(c.clone())))
				})));
			}
		}
		if HasFiles {
			let icon = icon(L::LayoutGrid);
			v.push(Item::Sub { hint: None,
				mnemonic: None,
				label: t!("Şununla aç").into(),
				icon,
				items: Sub::Pending { key: "openwith", fallback: None },
				click: None,
			});
		}
		#[cfg(windows)]
		if Mp.open_in_bridge && let Some(Exe) = BRIDGE.get()
			&& let Some(File) = bridge_file(Items, SingleDir, InArchive)
		{
			v.push(bridge_row(Me, Exe, File.clone()));
		}
		if ExplorerTheme && (crate::ops::cloud_clipboard() || fw_win::clipboard::can_paste()) {
			v.push(
				Item::action(
					t!("Yapıştır"),
					icon(L::ClipboardPaste),
					act(Me, |v, w, Cx| if v.selected_is_single_dir() { v.paste_into_selected(w, Cx) } else { v.paste(w, Cx) }),
				)
				.hint(crate::keymap_editor::menu_keys("Ctrl+V", Cx)),
			);
		}
		if send_to_fits(Items, Cx) {
			v.push(Item::Sub { hint: None, mnemonic: None, label: t!("Gönder").into(), icon: icon(L::Send), items: Sub::Pending { key: "sendto", fallback: None }, click: None });
		}
		if (self.is_search() || matches!(self.location(), Location::Home)) && Items.len() == 1 {
			let P = Items[0].clone();
			v.push(Item::action(t!("Dosya konumunu aç"), icon(L::FolderOpen), act(Me, move |v, _, Cx| v.show_location(&P, Cx))));
		}
		v.push(Item::Separator);
		if Mp.copy_path {
			v.push(
				Item::action(t!("Öğe yolunu kopyala"), icon(L::ClipboardCopy), act(Me, |v, _, Cx| v.copy_path(Cx)))
					.hint(crate::keymap_editor::menu_keys("Ctrl+Shift+C", Cx))
					.side(L::Quote, t!("Tırnak içinde kopyala"), false, act(Me, |v, _, Cx| v.copy_path_with(true, Cx)))
					.side_keys("Ctrl+Alt+C"),
			);
			if Mp.copy_name {
				let mut Row = Item::action(t!("Adı kopyala"), icon(L::ClipboardCopy), act(Me, |v, _, Cx| v.copy_names(false, Cx)));
				if HasFiles {
					Row = Row.side(L::TextCursorInput, t!("Adı uzantısız kopyala"), false, act(Me, |v, _, Cx| v.copy_names(true, Cx)));
				}
				v.push(Row);
			}
		}
		let Full = shift_down() || Cx.global::<crate::settings::Settings>().menu_show_all;
		if Full && !InArchive {
			v.push(Item::action(t!("Çoğalt"), icon(L::CopyPlus), act(Me, |v, _, Cx| v.duplicate_selected(Cx))).hint(crate::keymap_editor::menu_keys("Ctrl+Alt+D", Cx)));
			let Held = Items.to_vec();
			v.push(Item::action(t!("Kullanan programlar"), icon(L::Lock), act(Me, move |v, w, Cx| v.show_lockers(Held.clone(), w, Cx))));
			v.push(Item::action(t!("Kalıcı olarak sil"), icon(L::TrashOff), act(Me, |v, w, Cx| v.delete_selected(true, w, Cx))).hint(crate::keymap_editor::menu_keys("Shift+Del", Cx)));
		}
		if Full && Mp.create_shortcut && !InArchive {
			let LinkItems = Items.to_vec();
			v.push(Item::action(t!("Kısayol oluştur"), icon(L::Link), move |_, _| create_shortcuts(LinkItems.clone())));
		}
		let PlainFolder = matches!(self.location(), Location::Path(_)) && !fw_win::ftp::is_ftp(Dir) && fw_win::network::server_root(Dir).is_none();
		if !self.is_search() && !InArchive && (Full || (Items.len() > 1 && PlainFolder)) {
			let Sel = Items.to_vec();
			v.push(Item::action(t!("Seçimle klasör oluştur"), icon(L::FolderInput), act(Me, move |v, _, Cx| v.folder_with_selection(Sel.clone(), Cx))));
		}
		if Mp.disk_usage && Full && SingleDir && crate::archive_view::split(&TargetDir).is_none() && !fw_win::ftp::is_remote(&TargetDir) {
			let D = TargetDir.clone();
			v.push(Item::action(t!("Disk kullanımını göster"), icon(L::ChartPie), act(Me, move |_, _, Cx| {
				Cx.emit(FolderEvent::OpenInNewTab(Location::DiskUsage(D.clone())))
			})));
		}
		match pin_kind(Items, SingleDir).filter(|_| Mp.pin) {
			Some(false) => {
				let D = TargetDir.clone();
				v.push(Item::action(t!("Kenar çubuğuna sabitle"), icon(L::Pin), act(Me, move |v, _, Cx| v.pin(D.clone(), Cx))));
			}
			Some(true) => {
				let Link = Items[0].clone();
				v.push(Item::action(t!("Kenar çubuğuna sabitle"), icon(L::Pin), act(Me, move |v, _, Cx| v.pin_shortcut(Link.clone(), Cx))));
			}
			None => {}
		}
		if Full && SingleDir && crate::archive_view::split(&TargetDir).is_none() && TargetDir.parent().is_some() {
			let D = TargetDir.clone();
			let Listed = Cx.global::<crate::settings::Settings>().drive_places.contains(&D);
			let Label = if Listed { t!("Sürücüler bölümünden kaldır") } else { t!("Sürücüler bölümüne ekle") };
			v.push(Item::action(Label, icon(L::HardDrive), move |_, Cx| crate::places::toggle_drive_place(D.clone(), Cx)));
		}
		if SingleDir && crate::archive_view::split(&TargetDir).is_none() && TargetDir.parent().is_some() {
			v.extend(crate::sidebar_groups::menu_items(&TargetDir, Cx));
		}
		if Full && SingleDir && crate::archive_view::split(&TargetDir).is_none() {
			let D = TargetDir.clone();
			let Label = match crate::aliases::name_of(&D) {
				Some(n) => format!("{} (@{n})…", t!("Takma adı düzenle")),
				None => format!("{}…", t!("Takma ad ver")),
			};
			v.push(Item::action(Label, icon(L::AtSign), move |w, Cx| crate::aliases::edit_dialog(D.clone(), w, Cx)));
		}
		if Full && SingleDir && Cx.global::<crate::settings::Settings>().name_index && crate::archive_view::split(&TargetDir).is_none() {
			let Key = TargetDir.to_string_lossy().trim_end_matches('\\').to_string();
			let Out = Cx.global::<crate::settings::Settings>().index_excluded.iter().any(|E| E.eq_ignore_ascii_case(&Key));
			v.push(
				Item::action(t!("Aramada dizine alma"), icon(L::SearchSlash), move |_, Cx| {
					let Key = Key.clone();
					crate::settings::update(Cx, |s| {
						if Out {
							s.index_excluded.retain(|E| !E.eq_ignore_ascii_case(&Key));
						} else {
							s.index_excluded.push(Key);
						}
					});
				})
				.checked(Out),
			);
		}
		if SingleDir && ShowFlatten && !InArchive {
			let D = TargetDir.clone();
			v.push(Item::action(t!("Klasörü düzleştir"), icon(L::FolderTree), act(Me, move |v, w, Cx| v.flatten_folder(D.clone(), w, Cx))));
		}
		let TypeFrom = v.len();
		if !Items.is_empty() && Items.iter().all(|P| fw_win::rotate::can_rotate(P) && crate::archive_view::split(P).is_none()) {
			let (Left, Right) = (t!("Sola döndür"), t!("Sağa döndür"));
			if pair_fits(Left, Right) {
				v.push(Item::Pair {
					left: crate::fluent_menu::Half::new(Left, L::RotateCcwSquare, act(Me, |v, w, Cx| v.rotate_selection(false, w, Cx))),
					right: crate::fluent_menu::Half::new(Right, L::RotateCwSquare, act(Me, |v, w, Cx| v.rotate_selection(true, w, Cx))),
				});
			} else {
				v.push(Item::action(Left, icon(L::RotateCcwSquare), act(Me, |v, w, Cx| v.rotate_selection(false, w, Cx))));
				v.push(Item::action(Right, icon(L::RotateCwSquare), act(Me, |v, w, Cx| v.rotate_selection(true, w, Cx))));
			}
		}
		if Items.len() == 1 {
			let P = Items[0].clone();
			if fw_win::fileactions::is_image(&P) {
				v.push(Item::action(t!("Masaüstü arka planı yap"), icon(L::Monitor), move |_, _| {
					let P = P.clone();
					std::thread::spawn(move || {
						let Some(Real) = wallpaper_file(&P) else {
							log::warn!("wallpaper: the picture could not be extracted from its archive");
							return;
						};
						if let Err(E) = fw_win::fileactions::set_wallpaper(&Real) {
							log::warn!("wallpaper: {E:#}");
						}
					});
				}));
			} else if fw_win::fileactions::is_msi(&P) && !InArchive {
				for (Label, Verb, Ic) in [(t!("Kur"), "open", L::Package), (t!("Onar"), "repair", L::Wrench), (t!("Programı kaldır"), "uninstall", L::Trash)] {
					let P = P.clone();
					v.push(Item::action(Label, icon(Ic), move |_, _| {
						let P = P.clone();
						fw_win::sta::run(move |Owner| {
							if let Err(E) = fw_win::ctxmenu::invoke_verb(Owner, &ShellTarget::One(P), Verb, cursor()) {
								log::warn!("msi {Verb}: {E:#}");
							}
						});
					}));
				}
			} else if fw_win::fileactions::is_disk_image(&P) && !InArchive && fw_win::fileactions::has_verb(&P, "mount") {
				v.push(Item::action(t!("Bağla"), icon(L::Disc3), move |_, _| {
					let P = P.clone();
					fw_win::sta::run(move |Owner| {
						if let Err(E) = fw_win::ctxmenu::invoke_verb(Owner, &ShellTarget::One(P), "mount", cursor()) {
							log::warn!("mount: {E:#}");
						}
					});
				}));
			} else if fw_win::fileactions::is_inf(&P) && !InArchive && fw_win::fileactions::has_verb(&P, "install") {
				v.push(Item::action(t!("Kur"), icon(L::Package), move |_, _| {
					let P = P.clone();
					fw_win::sta::run(move |Owner| {
						if let Err(E) = fw_win::ctxmenu::invoke_verb(Owner, &ShellTarget::One(P), "install", cursor()) {
							log::warn!("inf install: {E:#}");
						}
					});
				}));
			} else if fw_win::fileactions::is_runnable(&P) && !InArchive {
				let Run = move |_: &mut Window, _: &mut App| {
					let P = P.clone();
					fw_win::sta::run(move |Owner| {
						if let Err(E) = fw_win::ctxmenu::invoke_verb(Owner, &ShellTarget::One(P), "runas", cursor()) {
							log::warn!("runas: {E:#}");
						}
					});
				};
				match OpenRow {
					Some(Ix) => v[Ix] = v[Ix].clone().side(L::ShieldCheck, t!("Yönetici olarak çalıştır"), true, Run),
					None => v.push(Item::action(t!("Yönetici olarak çalıştır"), icon(L::ShieldCheck), Run)),
				}
			}
		}
		if !Items.is_empty() && Items.iter().all(|P| fw_win::fileactions::is_font(P)) {
			let Fonts = Items.to_vec();
			v.push(Item::action(t!("Yazı tipini yükle"), icon(L::Type), move |w, Cx| {
				let Fonts = Fonts.clone();
				let Title = format!("{} {}", t!("Yazı tipi yükleniyor:"), crate::i18n::items(Fonts.len()));
				crate::status_center::start_with(Cx, Title, move |T| {
					let Total = Fonts.len() as u32;
					let Installed = Fonts.iter().enumerate().try_for_each(|(Done, F)| {
						if T.cancel.load(std::sync::atomic::Ordering::Relaxed) {
							return Ok(());
						}
						(T.on_progress)(Total, Done as u32, F.file_name().map(|n| n.to_string_lossy().into_owned()));
						let Real = if F.exists() { Some(F.clone()) } else { crate::archive_view::real_copy(F) };
						let Real = Real.ok_or_else(|| anyhow::anyhow!("{}", t!("Arşivden çıkarılamadı")))?;
						fw_win::fileactions::install_font_for_user(&Real).map(drop)
					});
					fw_win::fileactions::fonts_changed();
					Installed.map(|()| !T.cancel.load(std::sync::atomic::Ordering::Relaxed))
				}, None);
				let _ = w;
			}));
		}
		if Mp.print && !InArchive && !Items.is_empty() && Items.len() <= 32 && Items.iter().all(|P| P.is_file() && fw_win::fileactions::can_print(P)) {
			let Files = Items.to_vec();
			v.push(Item::action(t!("Yazdır"), icon(L::Printer), move |_, _| {
				let Files = Files.clone();
				fw_win::sta::run(move |Owner| {
					if let Err(E) = fw_win::fileactions::print(Owner, Files, cursor()) {
						log::warn!("print: {E:#}");
					}
				});
			}));
		}
		raise(&mut v, TypeFrom, &mut TypeAt);
		v.push(Item::Separator);

		if Mp.compress && !InArchive {
			let CompressIcon = icon(L::Archive);
			let quick = Cx.global::<crate::settings::Settings>().quick_compress;
			let QuickItems = Items.to_vec();
			let SubItems = compress_menu(Items);
			v.push(match quick_compress_format(quick) {
				Some(F) => Item::sub_click(t!("Sıkıştır"), CompressIcon, SubItems, move |_, Cx| quick_compress(Cx, QuickItems.clone(), F)),
				None => Item::sub(t!("Sıkıştır"), CompressIcon, SubItems),
			});
		}
		if Mp.convert && !InArchive && let Some(Rows) = convert_rows(Items) {
			v.push(Item::sub(t!("Dönüştür"), icon(L::Replace), Rows));
		}
		if Items.len() == 1
			&& Items[0].extension().is_some_and(|E| E.eq_ignore_ascii_case("torrent"))
			&& Items[0].is_file()
			&& crate::addons::installed(crate::hyperdownload::ID).is_some()
		{
			let File = Items[0].clone();
			v.push(Item::action(t!("hyperdownload ile indir"), icon(L::Download), move |_, Cx| {
				let Dir = File.parent().map(|D| D.to_path_buf()).unwrap_or_default();
				crate::hyperdownload::download_torrent(File.clone(), Dir, Cx)
			}));
		}
		let ExtractFrom = v.len();
		if Mp.compress && !Items.is_empty() && Items.iter().all(|P| fw_archive::is_supported(P)) {
			v.push(extract_item(Items, Cx));
		}
		raise(&mut v, ExtractFrom, &mut TypeAt);
		if let fw_core::history::Location::Tag(Id) = self.location().clone() {
			let Paths = Items.to_vec();
			v.push(Item::action(t!("Etiketi kaldır"), icon(L::Tag), act(Me, move |This, _, Cx| {
				crate::tags::update(Cx, |T| {
					let On: Vec<PathBuf> = Paths.iter().filter(|P| T.has(P, Id)).cloned().collect();
					T.toggle(&On, Id);
				});
				This.refresh(Cx);
			})));
		}
		if Mp.tags && !InArchive {
			v.push(Item::sub(t!("Etiketler"), icon(L::Tag), tag_items(Me, Items, Cx)));
			if !matches!(self.location(), fw_core::history::Location::Tag(_))
				&& Cx.global::<crate::tags::Tags>().0.any_tagged(Items)
			{
				let Paths = Items.to_vec();
				v.push(Item::action(t!("Tüm etiketleri kaldır"), icon(L::Tag), act(Me, move |_, _, Cx| {
					crate::tags::update(Cx, |T| T.clear(&Paths));
					Cx.notify();
				})));
			}
		}
		if Mp.select {
			v.push(Item::sub(t!("Seç"), icon(L::SquareCheck), select_items(Me, true, self.is_compared(), Cx)));
		}
		if Full && Mp.shelf && !InArchive {
			let ShelfItems = Items.to_vec();
			v.push(Item::action(t!("Rafa ekle"), icon(L::Inbox), act(Me, move |_, _, Cx| Cx.emit(FolderEvent::AddToShelf(ShelfItems.clone())))).hint(crate::keymap_editor::menu_keys("Ctrl+Shift+S", Cx)));
		}
		if !InArchive && crate::ferry::running(Cx) {
			v.push(Item::sub(t!("Ferry ile gönder"), icon(L::Send), crate::ferry::menu_items(Items, Cx)));
		}
		if !self.is_search() && !InArchive && crate::bulk_rename::can_bulk_rename(Items) {
			let B = Items.to_vec();
			v.push(Item::action(t!("Toplu yeniden adlandır…"), icon(L::PencilLine), act(Me, move |_, _, Cx| Cx.emit(FolderEvent::BulkRename(B.clone())))).hint("F2"));
		}
		if Mp.move_to && !InArchive && matches!(self.location(), Location::Path(_)) && !fw_win::ftp::is_ftp(Dir) && fw_win::network::server_root(Dir).is_none() {
			v.push(Item::sub(t!("Klasöre taşı"), icon(L::FolderInput), self.move_to_items(Me, Dir, Items)));
		}
		if self.dual && !InArchive {
			let (c, M) = (Items.to_vec(), Items.to_vec());
			v.push(
				Item::action(t!("Diğer panele kopyala"), icon(L::CopyPlus), act(Me, move |_, _, Cx| Cx.emit(FolderEvent::ToOtherPane(Transfer::Copy, c.clone()))))
					.hint(crate::keymap_editor::menu_keys("Shift+F5", Cx))
					.side(L::MoveRight, t!("Diğer panele taşı"), false, act(Me, move |_, _, Cx| Cx.emit(FolderEvent::ToOtherPane(Transfer::Move, M.clone())))),
			);
		}
		if SingleDir && Mp.terminal && can_open_terminal(&TargetDir) {
			v.push(Item::Separator);
			let D = TargetDir.clone();
			v.push(with_admin_terminal(
				Item::action(terminal_labels().0, icon(L::SquareTerminal), {
					let D = D.clone();
					move |_, _| open_terminal(D.clone())
				})
				.hint(crate::keymap_editor::menu_keys("Ctrl+Shift+`", Cx)),
				&D,
			));
		}
		if SingleDir && can_open_terminal(&TargetDir) {
			if let Some(Row) = inalterm_row(&TargetDir) {
				v.push(Row);
			}
		}
		if self.home_target().is_some() {
			let Gone: Vec<PathBuf> = Items.to_vec();
			v.push(Item::action(t!("Son kullanılanlardan kaldır"), icon(L::ListX), move |_, Cx| {
				let At = crate::places::now_ms_pub();
				crate::settings::update(Cx, |s| {
					for P in &Gone {
						if let Some(E) = s.recent_removed.iter_mut().find(|(q, _)| q == P) {
							E.1 = At;
						} else {
							s.recent_removed.push((P.clone(), At));
						}
					}
				});
			}));
		}
		v.push(Item::Separator);
		v.push(Item::Sub { hint: (!Full).then(|| "Shift".into()),
			mnemonic: None,
			label: t!("Diğer seçenekleri göster").into(),
			icon: icon(L::Ellipsis),
			items: Sub::Pending { key: "more", fallback: None },
			click: None,
		});
		if ExplorerTheme && Mp.properties {
			v.push(Item::action(t!("Özellikler"), icon(L::Wrench), act(Me, |v, _, Cx| v.properties(Cx))).hint(crate::keymap_editor::menu_keys("Alt+Enter", Cx)));
		}
		let mut quick = self.quick_clipboard(Me, true);
		if ExplorerTheme {
			quick.retain(|q| !matches!(q.icon, L::ClipboardPaste | L::Wrench));
		}
		if InArchive {
			quick.retain(|q| q.icon != L::Share2);
		}
		own_access_keys(&mut v);
		Menu { quick, items: v }

	}

	fn move_to_items(&self, Me: &Me, Dir: &std::path::Path, Items: &[PathBuf]) -> Vec<Item> {

		let (Sel, Any) = (Items.to_vec(), Items.to_vec());
		let mut v = vec![
			Item::action(t!("Yeni klasör"), icon(L::FolderPlus), act(Me, move |v, _, Cx| v.folder_with_selection(Sel.clone(), Cx))),
			Item::action(t!("Klasör seç…"), icon(L::FolderSearch), move |_, Cx| crate::status_center::move_pick(Cx, Any.clone())),
		];
		let Shown = self.visible.iter().map(|&Ei| self.entry(Ei)).filter(|E| E.is_dir()).map(|E| &*E.name);
		let Targets = move_targets(Shown, Items);
		if !Targets.is_empty() {
			v.push(Item::Separator);
		}
		let folder = MenuIcon::Tinted(L::Folder, crate::theme::kind_color(crate::icons::Category::Folder, true));
		for Name in Targets {
			let (Sources, Dest) = (Items.to_vec(), Dir.join(&Name));
			v.push(Item::action(Name, folder.clone(), move |_, Cx| crate::status_center::transfer(Cx, Transfer::Move, Sources.clone(), Dest.clone())));
		}
		v

	}

	fn background_menu(&self, Me: &Me, Dir: &std::path::Path, Cx: &mut Context<Self>) -> Menu {

		let Mode = self.view_mode;
		let Sort = self.sort;
		let Group = self.group;
		let Mp = Cx.global::<crate::settings::Settings>().menu.clone();
		let mut v: Vec<Item> = Vec::new();
		v.push(Item::sub(t!("Sayfa düzeni"), icon(L::LayoutGrid), layout_items(Me, Mode, self.grid_style, Cx)));
		if Mp.sort {
			let mut SortMenu = sort_items(Me, Sort, self.sort_offers(Cx), self.property_sort_items(Me, Cx));
			if self.can_pin_folder_layout(Cx) {
				SortMenu.push(Item::Separator);
				SortMenu.push(
					Item::action(t!("Bu klasörün düzenini koru"), icon(L::Pin), act(Me, |v, _, Cx| v.toggle_pin_folder_layout(Cx)))
						.checked(self.is_folder_layout_pinned(Cx)),
				);
			}
			v.push(Item::sub(t!("Sırala"), icon(L::ArrowUpDown), SortMenu));
		}
		if Mp.group_by {
			let mut GroupMenu = group_items(Me, Group, self.items_have_paths());
			GroupMenu.extend(self.property_group_items(Me, Cx));
			if self.can_pin_folder_layout(Cx) {
				GroupMenu.push(Item::Separator);
				GroupMenu.push(
					Item::action(t!("Bu klasörün düzenini koru"), icon(L::Pin), act(Me, |v, _, Cx| v.toggle_pin_folder_layout(Cx)))
						.checked(self.is_folder_layout_pinned(Cx)),
				);
			}
			v.push(Item::sub(t!("Gruplandır"), icon(L::ListTree), GroupMenu));
		}
		if Mp.refresh {
			v.push(Item::action(t!("Yenile"), icon(L::RotateCw), act(Me, |v, _, Cx| v.refresh(Cx))).hint(crate::keymap_editor::menu_keys("Ctrl+R", Cx)));
		}
		if Cx.global::<crate::settings::Settings>().menu.select {
			v.push(Item::sub(t!("Seç"), icon(L::SquareCheck), select_items(Me, !self.selected.is_empty(), self.is_compared(), Cx)));
		}
		v.push(Item::Separator);
		let (Undo, Redo) = crate::undo::next_labels();
		if Undo.is_some() {
			v.push(Item::action(undo_text(Undo), icon(L::Undo2), |_, Cx| crate::undo::undo(Cx)).hint(crate::keymap_editor::menu_keys("Ctrl+Z", Cx)));
		}
		if Redo.is_some() {
			v.push(Item::action(redo_text(Redo), icon(L::Redo2), |_, Cx| crate::undo::redo(Cx)).hint(crate::keymap_editor::menu_keys("Ctrl+Y", Cx)));
		}
		let Fallback = Rc::new(own_new_items(Me));
		v.push(Item::Sub { hint: None, mnemonic: None, label: t!("Yeni").into(), icon: icon(L::CirclePlus), items: Sub::Pending { key: "new", fallback: Some(Fallback) }, click: None });
		let InArchive = crate::archive_view::split(Dir).is_some() && !Dir.is_dir();
		if !InArchive {
			v.push(Item::action(t!("Kısayol yapıştır"), icon(L::ClipboardPaste), act(Me, |v, w, Cx| v.paste_shortcuts(w, Cx))).enabled(fw_win::clipboard::has_files()));
		}
		if !InArchive && !fw_win::ftp::is_remote(Dir) && crate::addons::installed(crate::hyperdownload::ID).is_some() {
			v.push(Item::action(t!("Bağlantıdan indir…"), icon(L::Download), act(Me, |v, w, Cx| v.download_from_link(w, Cx))));
		}
		if self.dual {
			let Here = self.location().clone();
			v.push(Item::action(t!("Klasörü diğer panelde göster"), icon(L::Columns2), act(Me, move |_, _, Cx| Cx.emit(FolderEvent::OpenInOtherPane(Here.clone())))));
		}
		let D = Dir.to_path_buf();
		if Mp.pin {
			v.push(Item::action(t!("Kenar çubuğuna sabitle"), icon(L::Pin), act(Me, move |v, _, Cx| v.pin(D.clone(), Cx))));
		}
		if Mp.copy_path {
			v.push(Item::action(t!("Yolu kopyala"), icon(L::ClipboardCopy), act(Me, |v, _, Cx| v.copy_path(Cx))));
			if Mp.copy_name {
				let folder = Dir.to_path_buf();
				v.push(Item::action(t!("Adı kopyala"), icon(L::ClipboardCopy), move |_, Cx| crate::ops::copy_folder_name(&folder, Cx)));
			}
		}
		#[cfg(windows)]
		if Mp.open_in_bridge && let Some(Exe) = BRIDGE.get()
			&& let Some(folder) = bridge_folder(self.location(), |Letter| self.has_local_drive(Letter, Cx))
		{
			v.push(bridge_row(Me, Exe, folder.clone()));
		}
		if Mp.disk_usage && !self.is_search() && !crate::archive_view::is_browsable_path(Dir) && !fw_win::ftp::is_remote(Dir) {
			let D = Dir.to_path_buf();
			v.push(Item::action(t!("Disk kullanımını göster"), icon(L::ChartPie), act(Me, move |_, _, Cx| {
				Cx.emit(FolderEvent::OpenInNewTab(Location::DiskUsage(D.clone())))
			})));
		}
		let ShowHidden = self.filter.show_hidden;
		if Mp.show_hidden {
			v.push(Item::action(t!("Gizli öğeleri göster"), icon(L::Eye), act(Me, |v, _, Cx| v.toggle_hidden(Cx))).checked(ShowHidden).hint(crate::keymap_editor::menu_keys("Ctrl+H", Cx)));
		}
		v.push(Item::Separator);
		if Mp.terminal && can_open_terminal(Dir) {
			let D = Dir.to_path_buf();
			v.push(with_admin_terminal(
				Item::action(terminal_labels().0, icon(L::SquareTerminal), {
					let D = D.clone();
					move |_, _| open_terminal(D.clone())
				})
				.hint(crate::keymap_editor::menu_keys("Ctrl+Shift+`", Cx)),
				&D,
			));
			if let Some(Row) = inalterm_row(Dir) {
				v.push(Row);
			}
		}
		if !self.is_search() && crate::organizer::has_rules_for(Dir, Cx) {
			let D = Dir.to_path_buf();
			v.push(Item::action(t!("Klasörü düzenle"), icon(L::WandSparkles), move |w, Cx| crate::organizer::organize_folder(D.clone(), w, Cx)));
		}
		if !self.is_search() && !crate::archive_view::is_browsable_path(Dir) && Mp.git_menu {
			let mut GitItems = Vec::new();
			if self.git.is_none() {
				let (M, D) = (Me.clone(), Dir.to_path_buf());
				GitItems.push(Item::action(t!("Git deposu başlat"), icon(L::GitBranchPlus), move |_, Cx| crate::git_ui::init_repo(M.clone(), D.clone(), Cx)));
				let (M, D) = (Me.clone(), Dir.to_path_buf());
				GitItems.push(Item::action(t!("Depoyu klonla…"), icon(L::GitFork), move |w, Cx| crate::git_ui::clone_dialog(M.clone(), D.clone(), w, Cx)));
			}
			if !GitItems.is_empty() {
				v.push(Item::sub("Git", icon(L::GitBranch), GitItems));
			}
		}
		v.push(Item::Separator);
		v.push(Item::Sub { hint: None, mnemonic: None, label: t!("Diğer seçenekleri göster").into(), icon: icon(L::Ellipsis), items: Sub::Pending { key: "more", fallback: None }, click: None });
		own_access_keys(&mut v);
		Menu { quick: self.quick_clipboard(Me, false), items: v }

	}

	pub(crate) fn rename_selection(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {
		if self.selection_paths().len() > 1 || self.home_target().is_some() {
			Cx.emit(FolderEvent::BulkRename(self.selection_paths()));
		} else {
			self.begin_rename(Window, Cx);
		}
	}

	pub(crate) fn share(&self, Window: &Window, Cx: &mut App) {
		crate::share::open(crate::look::window::hwnd_of(Window), self.selection_paths(), Cx);
	}

	pub(crate) fn folder_properties(&self, Cx: &mut App) {

		let Some(Dir) = self.current_dir() else { return };
		crate::properties_view::open(vec![Dir], self.images.clone(), Cx);

	}
}

fn with_admin_terminal(Row: Item, Dir: &std::path::Path) -> Item {

	if cfg!(target_os = "linux") {
		return Row;
	}
	let D = Dir.to_path_buf();
	Row.side(L::ShieldCheck, terminal_labels().1, true, move |_, _| open_terminal_admin(D.clone()))

}

pub(crate) fn terminal_rows(Dir: &std::path::Path) -> Vec<Item> {

	let D = Dir.to_path_buf();
	let mut Rows = vec![with_admin_terminal(Item::action(terminal_labels().0, icon(L::SquareTerminal), move |_, _| open_terminal(D.clone())), Dir)];
	Rows.extend(inalterm_row(Dir));
	Rows

}

fn inalterm_row(Dir: &std::path::Path) -> Option<Item> {

	if !inalterm_row_wanted(crate::addons::installed(INALTERM).is_some(), fw_win::shell::is_inalterm_selected()) {
		return None;
	}
	let (D, A) = (Dir.to_path_buf(), Dir.to_path_buf());
	Some(
		Item::action(t!("inalterm'de aç"), icon(L::SquareTerminal), move |_, _| open_in_inalterm(D.clone()))
			.side(L::ShieldCheck, t!("inalterm'de yönetici olarak aç"), true, move |_, _| open_in_inalterm_admin(A.clone())),
	)

}

fn inalterm_row_wanted(Installed: bool, ChosenTerminal: bool) -> bool {
	Installed && !ChosenTerminal
}

pub(crate) fn terminal_labels() -> (&'static str, &'static str) {

	#[cfg(windows)]
	if fw_win::shell::is_inalterm_selected() {
		return (t!("inalterm'de aç"), t!("inalterm'de yönetici olarak aç"));
	}
	(t!("Terminalde aç"), t!("Terminalde yönetici olarak aç"))

}

fn raise(v: &mut Vec<Item>, From: usize, To: &mut usize) {

	let Moved: Vec<Item> = v.drain(From..).collect();
	let n = Moved.len();
	v.splice(*To..*To, Moved);
	*To += n;

}

fn undo_text(What: Option<&str>) -> String {
	match What {
		Some(w) => format!("{}: {w}", t!("Geri al")),
		None => t!("Geri al").to_string(),
	}
}

fn redo_text(What: Option<&str>) -> String {
	match What {
		Some(w) => format!("{}: {w}", t!("Yinele")),
		None => t!("Yinele").to_string(),
	}
}

fn layout_items(Me: &Me, Mode: ViewMode, Style: crate::folder_view::GridStyle, Cx: &App) -> Vec<Item> {

	use crate::folder_view::GridStyle;
	let Layout = |Label: &str, L: L, M: ViewMode, St: GridStyle, Hint: &'static str| {
		let On = Mode == M && (M != ViewMode::Grid || Style == St);
		Item::action(Label.to_string(), icon(L), act(Me, move |v, _, Cx| v.set_layout(M, St, Cx))).checked(On).hint(crate::keymap_editor::menu_keys(Hint, Cx))
	};
	vec![
		Layout(t!("Ayrıntılar"), L::List, ViewMode::Details, GridStyle::Tiles, "Ctrl+Shift+1"),
		Layout(t!("Liste"), L::TextAlignJustify, ViewMode::Grid, GridStyle::List, "Ctrl+Shift+5"),
		Layout(t!("Kartlar"), L::LayoutList, ViewMode::Grid, GridStyle::Cards, "Ctrl+Shift+4"),
		Layout(t!("Izgara"), L::LayoutGrid, ViewMode::Grid, GridStyle::Tiles, "Ctrl+Shift+2"),
		Layout(t!("Fotoğraflar"), L::Images, ViewMode::Grid, GridStyle::Photos, "Ctrl+Shift+6"),
		Layout(t!("Sütunlar"), L::Columns3, ViewMode::Columns, GridStyle::Tiles, "Ctrl+Shift+3"),
	]

}

fn sort_items(Me: &Me, Sort: fw_core::SortSpec, Offers: crate::folder_view::sort_ext::SortOffers, Props: (Vec<Item>, bool)) -> Vec<Item> {

	let (PropItems, ByProp) = Props;
	let By = |Label: &str, K: SortKey| {
		Item::action(Label.to_string(), MenuIcon::None, act(Me, move |v, _, Cx| {
			let s = v.sort.with_key(K);
			v.set_sort_spec(s, Cx)
		}))
		.checked(Sort.key == K && !ByProp)
	};
	let DirItem = |Label: &str, D: SortDir| {
		Item::action(Label.to_string(), MenuIcon::None, act(Me, move |v, _, Cx| {
			let mut s = v.sort;
			s.dir = D;
			v.set_sort_spec(s, Cx)
		}))
		.checked(Sort.dir == D)
	};
	let mut v = vec![
		By(t!("Ad"), SortKey::Name),
		By(t!("Değiştirme tarihi"), SortKey::Modified),
		By(t!("Oluşturma tarihi"), SortKey::Created),
		By(t!("Tür"), SortKey::Type),
		By(t!("Boyut"), SortKey::Size),
	];
	if Offers.tag {
		v.push(By(t!("Etiket"), SortKey::Tag));
	}
	if Offers.path {
		v.push(By(t!("Konum"), SortKey::Path));
	}
	if Offers.sync {
		v.push(By(t!("Eşitleme durumu"), SortKey::Sync));
	}
	v.extend(PropItems);
	v.push(Item::Separator);
	v.push(DirItem(t!("Artan"), SortDir::Asc));
	v.push(DirItem(t!("Azalan"), SortDir::Desc));
	v

}

fn order_items(Me: &Me, Sort: fw_core::SortSpec) -> Vec<Item> {

	let Order = |Label: &str, Dirs: bool, Files: bool| {
		Item::action(Label.to_string(), MenuIcon::None, act(Me, move |v, _, Cx| {
			let mut s = v.sort;
			s.dirs_first = Dirs;
			s.files_first = Files;
			v.set_sort_spec(s, Cx)
		}))
		.checked(Sort.dirs_first == Dirs && (Dirs || Sort.files_first == Files))
	};
	vec![
		Order(t!("Önce klasörleri sırala"), true, false),
		Order(t!("Önce dosyaları sırala"), false, true),
		Order(t!("Dosyaları ve klasörleri birlikte sırala"), false, false),
	]

}

fn group_keys(Group: GroupBy, HasPaths: bool) -> Vec<GroupBy> {

	let mut v = vec![
		GroupBy::None,
		GroupBy::Name,
		GroupBy::Type,
		GroupBy::Modified,
		GroupBy::Year,
		GroupBy::Month,
		GroupBy::Day,
		GroupBy::Created,
		GroupBy::Size,
	];
	if HasPaths || Group == GroupBy::Tag {
		v.push(GroupBy::Tag);
	}
	if HasPaths || Group == GroupBy::Folder {
		v.push(GroupBy::Folder);
	}
	v

}

fn group_items(Me: &Me, Group: GroupBy, HasPaths: bool) -> Vec<Item> {

	let LabelOf = |G: GroupBy| match G {
		GroupBy::None => t!("Yok"),
		GroupBy::Name => t!("Ad"),
		GroupBy::Type => t!("Tür"),
		GroupBy::Modified => t!("Değiştirme tarihi"),
		GroupBy::Year => t!("Yıl"),
		GroupBy::Month => t!("Ay"),
		GroupBy::Day => t!("Gün"),
		GroupBy::Created => t!("Oluşturma tarihi"),
		GroupBy::Size => t!("Boyut"),
		GroupBy::Tag => t!("Etiket"),
		GroupBy::Folder | GroupBy::Property => t!("Klasör"),
	};
	group_keys(Group, HasPaths)
		.into_iter()
		.map(|G| Item::action(LabelOf(G).to_string(), MenuIcon::None, act(Me, move |v, _, Cx| v.set_group(G, Cx))).checked(Group == G))
		.collect()

}

pub enum BarMenu {
	New,
	Sort,
	More,
	View { dual: bool, shelf: bool },
	Compress,
	Extract,
	Ferry,
}

impl FolderView {
	pub fn show_bar_menu(&mut self, Which: BarMenu, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		let Me = Cx.entity().downgrade();
		let ExplorerTheme = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let NewMenu = matches!(&Which, BarMenu::New);
		let SortMenu = matches!(&Which, BarMenu::Sort);
		let LayoutMenu = matches!(&Which, BarMenu::View { .. });
		let OriginalIcons = ExplorerTheme && (NewMenu || SortMenu || LayoutMenu);
		let ContextStyle = matches!(&Which, BarMenu::More) || OriginalIcons;
		let Items = match Which {
			BarMenu::New if self.location().cloud_address().is_some() => vec![own_new_folder(&Me), own_new_text(&Me)],
			BarMenu::New => {
				let Some(Dir) = self.current_dir() else { return };
				let menu = Menu { quick: Vec::new(), items: own_new_items(&Me) };
				let View = if OriginalIcons {
					fluent_menu::show_context_original_icons(menu, Pos, Window, Cx)
				} else {
					fluent_menu::show_context(menu, Pos, Window, Cx)
				};
				let (Tx, Rx) = oneshot::channel();
				fw_win::sta::run_menu(move |Owner| {
					let _ = Tx.send(fw_win::ctxmenu::build(Owner, &ShellTarget::Background(Dir), false).ok());
				});
				let Weak = View.downgrade();
				Cx.spawn(async move |_, Cx| {
					let Ok(Some((Session, Shell))) = Rx.await else { return };
					let _ = Cx.update(|Cx| {
						if let (_, _, Pending::Ready(Items)) = split_shell_items(&Me, Session, Shell, true, &[], Cx) {
							if let Some(M) = Weak.upgrade() {
								M.update(Cx, |M, Cx| M.set_root((*Items).clone(), Cx));
							}
						}
					});
				})
				.detach();
				return;
			}
			BarMenu::Compress => {
				let Sel = self.selection_paths();
				if Sel.is_empty() {
					return;
				}
				compress_menu(&Sel)
			}
			BarMenu::Extract => {
				if let Some(Archive) = self.location().path().and_then(crate::archive_view::open_archive_by_name) {
					extract_menu(&[Archive])
				} else {
					let Sel = self.selection_paths();
					if Sel.is_empty() || !Sel.iter().all(|P| fw_archive::is_supported(P)) {
						return;
					}
					extract_menu(&Sel)
				}
			}
			BarMenu::Ferry => {
				let Sel = self.selection_paths();
				if Sel.is_empty() || Sel.iter().any(|P| crate::archive_view::split(P).is_some() && !P.exists()) {
					return;
				}
				crate::ferry::menu_items(&Sel, Cx)
			}
			BarMenu::More => {
				let (Undo, Redo) = crate::undo::next_labels();
				let none = self.selected.is_empty();
				let St = Cx.global::<crate::settings::Settings>();
				let LeftOut = |Key: &str| more_left_out(St, Key);
				let Keyed: Vec<(&str, Item)> = vec![
					("undo", Item::action(
						undo_text(Undo),
						icon(L::Undo2),
						move |_, Cx| crate::undo::undo(Cx),
					)
					.hint(crate::keymap_editor::menu_keys("Ctrl+Z", Cx))
					.enabled(Undo.is_some())),
					("redo", Item::action(
						redo_text(Redo),
						icon(L::Redo2),
						move |_, Cx| crate::undo::redo(Cx),
					)
					.hint(crate::keymap_editor::menu_keys("Ctrl+Y", Cx))
					.enabled(Redo.is_some())),
					("", Item::Separator),
					("selectall", Item::action(
						t!("Tümünü seç"),
						icon(L::SquareCheck),
						act(&Me, |v, _, Cx| v.select_all_items(Cx)),
					)
					.hint(crate::keymap_editor::menu_keys("Ctrl+A", Cx))),
					("selectnone", Item::action(
						t!("Hiçbirini seçme"),
						icon(L::Square),
						act(&Me, |v, _, Cx| v.select_no_items(Cx)),
					)
					.enabled(!none)),
					("invertsel", Item::action(
						t!("Seçimi tersine çevir"),
						icon(L::ArrowLeftRight),
						act(&Me, |v, _, Cx| v.invert_selected_items(Cx)),
					)),
					("selectsame", Item::action(
						t!("Aynı türdekileri seç"),
						icon(L::Files),
						act(&Me, |v, _, Cx| v.select_same_type(Cx)),
					)
					.enabled(!none)),
					("", Item::Separator),
					("props", Item::action(
						t!("Özellikler"),
						icon(L::Wrench),
						act(&Me, |v, _, Cx| v.folder_properties(Cx)),
					)),
					("settings", Item::action(
						t!("Ayarlar"),
						icon(L::Settings),
						|w, Cx| w.dispatch_action(Box::new(crate::actions::GoSettings), Cx),
					)
					.hint(crate::keymap_editor::menu_keys("Ctrl+,", Cx))),
					(MORE_EXIT, Item::action(t!("Çıkış"), icon(L::LogOut), |_, Cx| Cx.defer(crate::background::quit_all))),
				];
				crate::fluent_menu::without_stray_separators(Keyed.into_iter().filter(|(K, _)| K.is_empty() || !LeftOut(K)).map(|(_, It)| It).collect())
			}
			BarMenu::Sort => {
				let mut v = vec![
					Item::sub(t!("Sırala"), icon(L::ArrowUpDown), sort_items(&Me, self.sort, self.sort_offers(Cx), self.property_sort_items(&Me, Cx))),
					Item::sub(t!("Gruplandır"), icon(L::ListTree), {
						let mut g = group_items(&Me, self.group, self.items_have_paths());
						g.extend(self.property_group_items(&Me, Cx));
						g
					}),
					Item::Separator,
				];
				v.extend(order_items(&Me, self.sort));
				v.push(Item::Separator);
				v.push(
					Item::action(t!("Son değişiklikler ısı haritası"), icon(L::CalendarClock), |_, Cx| crate::settings::update(Cx, |s| s.heatmap = !s.heatmap))
						.checked(Cx.global::<crate::settings::Settings>().heatmap),
				);
				if !Cx.global::<crate::settings::Settings>().sync_layout && matches!(self.location(), Location::Path(_) | Location::Shell { .. }) {
					v.push(Item::Separator);
					v.push(Item::action(t!("Tüm klasörler için varsayılan yap"), icon(L::CopyCheck), act(&Me, |v, _, Cx| v.make_layout_default(Cx))));
					v.push(Item::action(t!("Alt klasörler için varsayılan yap"), icon(L::FolderTree), act(&Me, |v, _, Cx| v.make_folder_default(Cx))));
					if let Some(P) = self.location().path() {
						if crate::layouts::own_default(P, Cx).is_some() {
							v.push(Item::action(t!("Klasör varsayılanını kaldır"), icon(L::FolderX), act(&Me, |v, _, Cx| v.remove_folder_default(Cx))));
						}
					}
				} else if self.can_pin_folder_layout(Cx) {
					v.push(Item::Separator);
					v.push(
						Item::action(t!("Bu klasörün düzenini koru"), icon(L::Pin), act(&Me, |v, _, Cx| v.toggle_pin_folder_layout(Cx)))
							.checked(self.is_folder_layout_pinned(Cx)),
					);
				}
				v
			}
			BarMenu::View { dual: Dual, shelf: Shelf } if !crate::fluent_menu::in_window_menus() => {
				Window.defer(Cx, move |Window, Cx| crate::layout_panel::open(Me, Dual, Shelf, Pos, Window, Cx));
				return;
			}
			BarMenu::View { dual: Dual, shelf: Shelf } => {
				let mut v = layout_items(&Me, self.view_mode, self.grid_style, Cx);
				v.push(Item::Separator);
				let Pinned = {
					let St = Cx.global::<crate::settings::Settings>();
					|Key: &str| crate::toolbar_layout::view_item_pinned(St.show_toolbar, &St.toolbar_extra, Key)
				};
				if !Pinned("hidden") {
					v.push(
						Item::action(t!("Gizli öğeleri göster"), icon(L::Eye), act(&Me, |v, _, Cx| v.toggle_hidden(Cx)))
							.checked(self.filter.show_hidden)
							.hint(crate::keymap_editor::menu_keys("Ctrl+H", Cx)),
					);
				}
				if !Pinned("dual") {
					v.push(
						Item::action(t!("Çift panel"), icon(L::Columns2), |w, Cx| w.dispatch_action(Box::new(crate::actions::ToggleDualPane), Cx))
							.checked(Dual)
							.hint("Ctrl+Shift+D"),
					);
				}
				if Dual {
					v.push(
						Item::action(t!("Panelleri karşılaştır"), icon(L::GitCompareArrows), |w, Cx| w.dispatch_action(Box::new(crate::actions::ComparePanes), Cx))
							.checked(self.is_compared())
							.hint("Shift+F2"),
					);
				}
				if !Pinned("shelf") {
					v.push(Item::action(t!("Raf"), icon(L::Inbox), |w, Cx| w.dispatch_action(Box::new(crate::actions::ToggleShelf), Cx)).checked(Shelf));
				}
				v
			}
		};
		if ContextStyle {
			let menu = Menu { quick: Vec::new(), items: Items };
			if OriginalIcons {
				fluent_menu::show_context_original_icons(menu, Pos, Window, Cx);
			} else {
				fluent_menu::show_context(menu, Pos, Window, Cx);
			}
		} else {
			fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Pos, Window, Cx);
		}

	}
}

fn own_new_items(Me: &Me) -> Vec<Item> {
	vec![own_new_folder(Me), own_new_many(Me), own_new_text(Me)]
}

fn own_new_many(Me: &Me) -> Item {
	Item::action(t!("Listeden klasörler…"), icon(L::FolderPlus), act(Me, |v, w, Cx| v.create_many_folders(w, Cx)))
}

fn own_new_folder(Me: &Me) -> Item {
	Item::action(t!("Klasör"), MenuIcon::Tinted(L::Folder, crate::theme::kind_color(crate::icons::Category::Folder, true)), act(Me, |v, w, Cx| v.create_new(true, w, Cx)))
		.hint("Ctrl+Shift+N")
}

fn own_new_text(Me: &Me) -> Item {
	Item::action(t!("Metin belgesi"), icon(L::FileText), act(Me, |v, w, Cx| v.create_new(false, w, Cx)))
}

fn new_menu_order(Labels: &[&str], TextLabel: &str) -> Vec<Option<usize>> {

	let mut Order: Vec<Option<usize>> = (0..Labels.len()).map(Some).chain(std::iter::once(None)).collect();
	let Name = |O: &Option<usize>| O.map_or(TextLabel, |I| Labels[I]);
	Order.sort_by(|A, B| fw_core::sort::natural_cmp(&Name(A).to_lowercase(), &Name(B).to_lowercase()));
	Order

}

const MOVE_TO_MAX: usize = 300;

fn move_targets<'a>(Shown: impl Iterator<Item = &'a str>, Selected: &[PathBuf]) -> Vec<String> {

	let Picked: std::collections::HashSet<String> = Selected.iter().filter_map(|P| P.file_name()).map(|n| n.to_string_lossy().to_lowercase()).collect();
	let mut Names: Vec<(String, &str)> = Shown.map(|n| (n.to_lowercase(), n)).filter(|(Low, _)| !Picked.contains(Low)).collect();
	Names.sort_by(|A, B| fw_core::sort::natural_cmp(&A.0, &B.0));
	Names.into_iter().take(MOVE_TO_MAX).map(|(_, n)| n.to_string()).collect()

}

fn select_items(Me: &Me, HasSelection: bool, Compared: bool, Cx: &App) -> Vec<Item> {

	let mut v = vec![
		Item::action(t!("Tümünü seç"), icon(L::SquareCheck), act(Me, |v, _, Cx| v.select_all_items(Cx))).hint(crate::keymap_editor::menu_keys("Ctrl+A", Cx)),
		Item::action(t!("Hiçbirini seçme"), icon(L::Square), act(Me, |v, _, Cx| v.select_no_items(Cx))).enabled(HasSelection),
		Item::action(t!("Seçimi tersine çevir"), icon(L::ArrowLeftRight), act(Me, |v, _, Cx| v.invert_selected_items(Cx))),
		Item::action(t!("Aynı türdekileri seç"), icon(L::Files), act(Me, |v, _, Cx| v.select_same_type(Cx))).enabled(HasSelection),
	];
	if Compared {
		v.push(Item::action(t!("Farklı olanları seç"), icon(L::ListChecks), act(Me, |v, _, Cx| v.select_compare_differences(Cx))));
	}
	v

}

fn tag_items(Me: &Me, Items: &[PathBuf], Cx: &App) -> Vec<Item> {

	let Store = &Cx.global::<crate::tags::Tags>().0;
	Store
		.defs
		.iter()
		.map(|D| {
			let All = Items.iter().all(|P| Store.has(P, D.id));
			let (Paths, Id) = (Items.to_vec(), D.id);
			let Color = crate::tags::color(D.color);
			Item::action(crate::i18n::td(&D.name), MenuIcon::Dot(Color), act(Me, move |_, _, Cx| {
				crate::tags::update(Cx, |T| T.toggle(&Paths, Id));
				Cx.notify();
			}))
			.checked(All)
		})
		.collect()

}

fn archive_stem(Items: &[PathBuf]) -> Option<(PathBuf, String)> {

	let First = Items.first()?;
	let Dir = First.parent().map(|P| P.to_path_buf()).unwrap_or_default();
	let Stem = if Items.len() == 1 {
		if First.is_dir() {
			First.file_name().map(|s| s.to_string_lossy().into_owned())
		} else {
			First.file_stem().map(|s| s.to_string_lossy().into_owned())
		}
		.unwrap_or_else(|| t!("Arşiv").into())
	} else if Dir.file_name().is_none() {
		t!("Arşiv").into()
	} else {
		fw_core::history::display_name(&Dir)
	};
	Some((Dir, Stem))

}

pub(crate) fn convert_rows(Items: &[PathBuf]) -> Option<Vec<Item>> {

	let Targets = convert_targets(Items);
	if !Targets.is_empty() {
		let mut Rows = convert_menu(Items, &Targets);
		let At = Rows.len().saturating_sub(2);
		Rows.splice(At..At, picture_pdf_rows(Items));
		return Some(Rows);
	}
	let ArchiveTargets = archive_convert_targets(Items);
	if !ArchiveTargets.is_empty() {
		return Some(archive_convert_menu(Items, &ArchiveTargets));
	}
	let TextTargets = text_convert_targets(Items);
	let DocTargets = crate::convert_documents::doc_targets(Items);
	if !TextTargets.is_empty() || !DocTargets.is_empty() {
		let mut Rows = if TextTargets.is_empty() { Vec::new() } else { text_convert_menu(Items, &TextTargets) };
		let Rest: Vec<fw_convert::DocFormat> =
			DocTargets.into_iter().filter(|F| TextTargets.is_empty() || matches!(F, fw_convert::DocFormat::Pdf | fw_convert::DocFormat::Docx)).collect();
		Rows.extend(document_menu(Items, &Rest));
		return Some(Rows);
	}
	if crate::convert_documents::all_pdf(Items) {
		return Some(pdf_pages_menu(Items));
	}
	let TableTargets = table_convert_targets(Items);
	if !TableTargets.is_empty() {
		return Some(table_convert_menu(Items, &TableTargets));
	}
	let AudioTargets = audio_convert_targets(Items);
	if !AudioTargets.is_empty() {
		return Some(audio_convert_menu(Items, &AudioTargets));
	}
	let VideoTargets = crate::convert_video::targets(Items);
	(!VideoTargets.is_empty()).then(|| crate::convert_video::menu(Items, &VideoTargets))

}

fn convert_targets(Items: &[PathBuf]) -> Vec<fw_convert::PictureFormat> {

	let Exts: Vec<String> = Items.iter().map(|P| fw_convert::ext_of(P)).collect();
	fw_convert::picture_targets(Exts.iter().map(String::as_str))

}

fn archive_convert_targets(Items: &[PathBuf]) -> Vec<fw_archive::Format> {

	use fw_archive::Format;
	if Items.is_empty() || !Items.iter().all(|P| crate::archive_view::is_browsable(P)) {
		return Vec::new();
	}
	let Is = |P: &PathBuf, F: Format| P.to_string_lossy().to_lowercase().ends_with(&format!(".{}", F.extension()));
	[Format::Zip, Format::SevenZ, Format::TarZst].into_iter().filter(|&F| !Items.iter().all(|P| Is(P, F))).collect()

}

fn text_convert_targets(Items: &[PathBuf]) -> Vec<fw_convert::TextFormat> {

	let Exts: Vec<String> = Items.iter().map(|P| fw_convert::ext_of(P)).collect();
	fw_convert::text_targets(Exts.iter().map(String::as_str))

}

fn audio_convert_targets(Items: &[PathBuf]) -> Vec<fw_convert::AudioFormat> {

	let Exts: Vec<String> = Items.iter().map(|P| fw_convert::ext_of(P)).collect();
	fw_convert::audio_targets(Exts.iter().map(String::as_str))

}

fn audio_convert_menu(Items: &[PathBuf], Targets: &[fw_convert::AudioFormat]) -> Vec<Item> {

	let mut Rows: Vec<Item> = Targets
		.iter()
		.map(|&Format| {
			let Items = Items.to_vec();
			Item::action(Format.label(), icon(L::FileMusic), move |Window, Cx| {
				if shift_down() {
					audio_options_dialog(Items.clone(), Format, Window, Cx);
				} else {
					let Options = crate::convert_defaults::rows(Cx, &format!("audio:{}", Format.label()), 5)
						.map(|v| audio_options(v[0], v[1], v[2], v[3], v[4]))
						.unwrap_or_default();
					crate::status_center::convert_audio(Cx, Items.clone(), Format, Options);
				}
			})
		})
		.collect();
	let Exts: Vec<String> = Items.iter().map(|P| fw_convert::ext_of(P)).collect();
	if let Some(Own) = fw_convert::audio_own_format(Exts.iter().map(String::as_str)) {
		let Items = Items.to_vec();
		Rows.push(Item::action(format!("{}…", Own.label()), icon(L::FileMusic), move |Window, Cx| audio_options_dialog(Items.clone(), Own, Window, Cx)));
	}
	Rows.push(Item::Separator);
	Rows.push(Item::action(t!("Shift+tık: seçenekler"), MenuIcon::None, |_, _| {}).enabled(false));
	Rows

}

const AUDIO_BITRATES: [u32; 6] = [96, 128, 160, 192, 256, 320];
const AUDIO_RATES: [u32; 4] = [48_000, 44_100, 32_000, 22_050];

fn audio_options(Bitrate: usize, Rate: usize, Channels: usize, Bits: usize, tags: usize) -> fw_convert::AudioOptions {
	fw_convert::AudioOptions {
		bitrate_kbps: AUDIO_BITRATES.get(Bitrate).copied().unwrap_or(192),
		sample_rate: Rate.checked_sub(1).and_then(|I| AUDIO_RATES.get(I)).copied(),
		channels: match Channels {
			1 => Some(2),
			2 => Some(1),
			_ => None,
		},
		bits: match Bits {
			1 => Some(16),
			2 => Some(24),
			_ => None,
		},
		keep_tags: tags != 1,
	}
}

#[cfg(test)]
mod audio_convert_tests {
	use super::{audio_convert_targets, audio_options};
	use fw_convert::AudioFormat;
	use std::path::PathBuf;

	#[test]
	fn audio_selections_are_offered_the_other_audio_formats() {

		let P = |s: &str| PathBuf::from(s);
		assert_eq!(audio_convert_targets(&[P("a.WAV"), P("b.wav")]), [AudioFormat::Mp3, AudioFormat::Flac, AudioFormat::M4a]);
		assert_eq!(audio_convert_targets(&[P("a.opus")]), AudioFormat::ALL);
		assert!(audio_convert_targets(&[P("a.mp3"), P("b.png")]).is_empty());
		assert!(audio_convert_targets(&[]).is_empty());

	}

	#[test]
	fn the_audio_options_rows_stand_for_options() {

		assert_eq!(audio_options(3, 0, 0, 0, 0), fw_convert::AudioOptions::default(), "the rows as the dialog opens: what a plain click does");
		let O = audio_options(1, 2, 2, 2, 1);
		assert_eq!((O.bitrate_kbps, O.sample_rate, O.channels, O.bits, O.keep_tags), (128, Some(44_100), Some(1), Some(24), false));
		assert_eq!(audio_options(99, 99, 99, 99, 99).bitrate_kbps, 192);

	}
}

fn audio_options_dialog(Items: Vec<PathBuf>, Format: fw_convert::AudioFormat, Window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Choice, Kind};
	let Cell = || std::rc::Rc::new(std::cell::Cell::new(0usize));
	let (Bitrate, Rate, Channels, Bits, tags) = (std::rc::Rc::new(std::cell::Cell::new(3usize)), Cell(), Cell(), Cell(), Cell());
	let Key = format!("audio:{}", Format.label());
	let (Check, Keep, Reset) = crate::convert_defaults::prepare(Cx, &Key, &[&Bitrate, &Rate, &Channels, &Bits, &tags]);
	let Same = || SharedString::from(t!("Kaynağın aynısı"));
	let mut Choices = Vec::new();
	if Format.lossy() {
		Choices.push(Choice { label: t!("Bit hızı").into(), options: AUDIO_BITRATES.iter().map(|B| SharedString::from(format!("{B} kb/s"))).collect(), selected: Bitrate.clone() });
	}
	Choices.push(Choice {
		label: t!("Örnekleme hızı").into(),
		options: std::iter::once(Same()).chain(AUDIO_RATES.iter().map(|r| SharedString::from(format!("{r} Hz")))).collect(),
		selected: Rate.clone(),
	});
	Choices.push(Choice {
		label: t!("Kanallar").into(),
		options: vec![Same(), SharedString::from(t!("Stereo")), SharedString::from(t!("Mono"))],
		selected: Channels.clone(),
	});
	if Format.has_bit_depth() {
		Choices.push(Choice { label: t!("Bit derinliği").into(), options: vec![SharedString::from(t!("Otomatik")), "16".into(), "24".into()], selected: Bits.clone() });
	}
	Choices.push(Choice {
		label: t!("Etiketler (ad, sanatçı, kapak)").into(),
		options: vec![SharedString::from(t!("Koru")), SharedString::from(t!("Atla"))],
		selected: tags.clone(),
	});
	let Title = t!("{format} biçimine dönüştür").replace("{format}", Format.label());
	let Message = format!("{}: {}", t!("Seçili"), crate::i18n::items(Items.len()));
	let Go = Button::new(t!("Dönüştür"), Kind::Primary, move |_, _, Cx| {
		if Keep.get() {
			crate::convert_defaults::save(Cx, &Key, &[&Bitrate, &Rate, &Channels, &Bits, &tags]);
		}
		crate::status_center::convert_audio(Cx, Items.clone(), Format, audio_options(Bitrate.get(), Rate.get(), Channels.get(), Bits.get(), tags.get()));
		Ok(())
	});
	let Cancel = Button::new(t!("İptal"), Kind::Normal, |_, _, _| Ok(()));
	crate::prompt::show_with_checks(Title, Some(Message), Choices, vec![Check], vec![Go, Cancel], Reset, Window, Cx);

}

fn document_menu(Items: &[PathBuf], Targets: &[fw_convert::DocFormat]) -> Vec<Item> {
	Targets
		.iter()
		.map(|&Format| {
			let Items = Items.to_vec();
			Item::action(Format.label().to_string(), icon(L::FileText), move |_, Cx| crate::convert_documents::convert_documents(Cx, Items.clone(), Format))
		})
		.collect()
}

fn picture_pdf_rows(Items: &[PathBuf]) -> Vec<Item> {

	let mut Rows = Vec::new();
	for OneFile in [true, false] {
		if !OneFile && Items.len() < 2 {
			continue;
		}
		let Label = match (Items.len() > 1, OneFile) {
			(false, _) => "PDF".to_string(),
			(true, true) => t!("PDF (tek dosya)").to_string(),
			(true, false) => t!("PDF (her resim ayrı)").to_string(),
		};
		let Items = Items.to_vec();
		Rows.push(Item::action(Label, icon(L::FileText), move |Window, Cx| {
			if shift_down() {
				crate::convert_documents::pictures_pdf_options_dialog(Items.clone(), OneFile, Window, Cx);
			} else {
				crate::convert_documents::convert_pictures_to_pdf(Cx, Items.clone(), crate::convert_documents::pictures_pdf_defaults(Cx), OneFile);
			}
		}));
	}
	Rows

}

fn pdf_pages_menu(Items: &[PathBuf]) -> Vec<Item> {

	let mut Rows: Vec<Item> = crate::convert_documents::PAGE_FORMATS
		.iter()
		.map(|&Format| {
			let Items = Items.to_vec();
			Item::action(t!("{format} (her sayfa ayrı)").replace("{format}", Format.label()), icon(L::FileImage), move |Window, Cx| {
				if shift_down() {
					crate::convert_documents::pdf_pages_options_dialog(Items.clone(), Format, Window, Cx);
				} else {
					let (Options, Dpi) = crate::convert_documents::pdf_pages_defaults(Cx, Format);
					crate::convert_documents::convert_pdf_pages(Cx, Items.clone(), Format, Options, Dpi);
				}
			})
		})
		.collect();
	Rows.push(Item::Separator);
	Rows.push(Item::action(t!("Shift+tık: seçenekler"), MenuIcon::None, |_, _| {}).enabled(false));
	Rows

}

fn table_convert_targets(Items: &[PathBuf]) -> Vec<fw_convert::TableFormat> {

	let Exts: Vec<String> = Items.iter().map(|P| fw_convert::ext_of(P)).collect();
	fw_convert::table_targets(Exts.iter().map(String::as_str))

}

fn table_convert_menu(Items: &[PathBuf], Targets: &[fw_convert::TableFormat]) -> Vec<Item> {

	use fw_convert::TableFormat as F;
	let mut Rows: Vec<Item> = Targets
		.iter()
		.map(|&Format| {
			let Items = Items.to_vec();
			Item::action(Format.label().to_string(), icon(L::FileSpreadsheet), move |Window, Cx| {
				if shift_down() && matches!(Format, F::Csv | F::Json) {
					table_options_dialog(Items.clone(), Format, Window, Cx);
				} else {
					let Options = crate::convert_defaults::rows(Cx, &format!("table:{}", Format.label()), 1).map(|v| table_options(Format, v[0])).unwrap_or_default();
					crate::status_center::convert_tables(Cx, Items.clone(), Format, Options);
				}
			})
		})
		.collect();
	Rows.push(Item::Separator);
	Rows.push(Item::action(t!("Shift+tık: seçenekler"), MenuIcon::None, |_, _| {}).enabled(false));
	Rows

}

fn table_options_dialog(Items: Vec<PathBuf>, Format: fw_convert::TableFormat, Window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Choice, Kind};
	let Pick = std::rc::Rc::new(std::cell::Cell::new(0usize));
	let (Label, Options): (SharedString, Vec<SharedString>) = if Format == fw_convert::TableFormat::Csv {
		(t!("Ayırıcı").into(), vec![t!("Virgül (,)").into(), t!("Noktalı virgül (;)").into()])
	} else {
		(t!("Düzen").into(), vec![t!("Girintili").into(), t!("Tek satır").into()])
	};
	let Key = format!("table:{}", Format.label());
	let (Check, Keep, Reset) = crate::convert_defaults::prepare(Cx, &Key, &[&Pick]);
	let Choices = vec![Choice { label: Label, options: Options, selected: Pick.clone() }];
	let Title = t!("{format} biçimine dönüştür").replace("{format}", Format.label());
	let Message = format!("{}: {}", t!("Seçili"), crate::i18n::items(Items.len()));
	let Go = Button::new(t!("Dönüştür"), Kind::Primary, move |_, _, Cx| {
		if Keep.get() {
			crate::convert_defaults::save(Cx, &Key, &[&Pick]);
		}
		crate::status_center::convert_tables(Cx, Items.clone(), Format, table_options(Format, Pick.get()));
		Ok(())
	});
	let Cancel = Button::new(t!("İptal"), Kind::Normal, |_, _, _| Ok(()));
	crate::prompt::show_with_checks(Title, Some(Message), Choices, vec![Check], vec![Go, Cancel], Reset, Window, Cx);

}

fn table_options(Format: fw_convert::TableFormat, Pick: usize) -> fw_convert::TableOptions {

	let Second = Pick == 1;
	fw_convert::TableOptions { semicolon: Second && Format == fw_convert::TableFormat::Csv, compact_json: Second && Format == fw_convert::TableFormat::Json }

}

fn text_convert_menu(Items: &[PathBuf], Targets: &[fw_convert::TextFormat]) -> Vec<Item> {
	Targets
		.iter()
		.map(|&Format| {
			let Items = Items.to_vec();
			Item::action(Format.label().to_string(), icon(L::FileText), move |_, Cx| crate::status_center::convert_texts(Cx, Items.clone(), Format))
		})
		.collect()
}

fn archive_convert_menu(Items: &[PathBuf], Targets: &[fw_archive::Format]) -> Vec<Item> {
	Targets
		.iter()
		.map(|&Format| {
			let Items = Items.to_vec();
			let Label = match Format {
				fw_archive::Format::Zip => "ZIP".to_string(),
				Other => Other.extension().to_string(),
			};
			Item::action(Label, icon(L::FileArchive), move |_, Cx| {
				crate::status_center::convert_archives(Cx, Items.clone(), Format)
			})
		})
		.collect()
}

fn convert_menu(Items: &[PathBuf], Targets: &[fw_convert::PictureFormat]) -> Vec<Item> {

	let mut Rows: Vec<Item> = Targets
		.iter()
		.map(|&Format| {
			let Items = Items.to_vec();
			Item::action(Format.label(), icon(L::FileImage), move |Window, Cx| {
				if shift_down() {
					convert_options_dialog(Items.clone(), Format, Window, Cx);
				} else {
					let Options = crate::convert_defaults::rows(Cx, &convert_key(Format), 4)
						.map(|v| convert_options(Format, v[0], v[1], v[2], v[3]))
						.unwrap_or_default();
					crate::status_center::convert_pictures(Cx, Items.clone(), Format, Options);
				}
			})
		})
		.collect();
	let Exts: Vec<String> = Items.iter().map(|P| fw_convert::ext_of(P)).collect();
	if let Some(Own) = fw_convert::picture_own_format(Exts.iter().map(String::as_str)) {
		let Items = Items.to_vec();
		Rows.push(Item::action(format!("{}…", Own.label()), icon(L::FileImage), move |Window, Cx| convert_options_dialog(Items.clone(), Own, Window, Cx)));
	}
	Rows.push(Item::Separator);
	Rows.push(Item::action(t!("Shift+tık: seçenekler"), MenuIcon::None, |_, _| {}).enabled(false));
	Rows

}

const CONVERT_QUALITIES: [u8; 6] = [60, 75, 85, 90, 95, 100];
const CONVERT_SIDES: [u32; 5] = [4000, 2560, 1920, 1280, 800];
const CONVERT_ICO_SIDES: [u32; 7] = [256, 128, 64, 48, 32, 24, 16];

fn convert_key(Format: fw_convert::PictureFormat) -> String {
	if Format == fw_convert::PictureFormat::Ico { "picture:ICO:icon".to_string() } else { format!("picture:{}", Format.label()) }
}

fn convert_sides(Format: fw_convert::PictureFormat) -> &'static [u32] {
	if Format == fw_convert::PictureFormat::Ico { &CONVERT_ICO_SIDES } else { &CONVERT_SIDES }
}

fn convert_options(Format: fw_convert::PictureFormat, Quality: usize, Side: usize, Metadata: usize, Frames: usize) -> fw_convert::PictureOptions {

	use fw_convert::Metadata;
	fw_convert::PictureOptions {
		quality: CONVERT_QUALITIES.get(Quality).copied().unwrap_or(90),
		max_side: Side.checked_sub(1).and_then(|I| convert_sides(Format).get(I)).copied(),
		metadata: match Metadata {
			1 => Metadata::KeepWithoutLocation,
			2 => Metadata::Keep,
			_ => Metadata::Remove,
		},
		first_frame_only: Frames == 1,
		..Default::default()
	}

}

#[cfg(test)]
mod convert_tests {
	use super::{archive_convert_targets, convert_options, convert_sides};

	#[test]
	fn archives_are_offered_the_other_archive_formats() {

		use fw_archive::Format;
		use std::path::PathBuf;
		let P = |s: &str| PathBuf::from(s);
		assert_eq!(archive_convert_targets(&[P("a.zip")]), [Format::SevenZ, Format::TarZst]);
		assert_eq!(archive_convert_targets(&[P("a.RAR"), P("b.tar.gz")]), [Format::Zip, Format::SevenZ, Format::TarZst]);
		assert_eq!(archive_convert_targets(&[P("a.zip"), P("b.7z")]), [Format::Zip, Format::SevenZ, Format::TarZst], "a mixed selection");
		assert!(archive_convert_targets(&[P("a.zip"), P("b.txt")]).is_empty(), "not all archives");
		assert!(archive_convert_targets(&[]).is_empty());

	}

	#[test]
	fn the_options_rows_stand_for_a_quality_and_a_longest_side() {

		use fw_convert::PictureFormat as F;
		let Plain = convert_options(F::Png, 3, 0, 0, 0);
		assert_eq!((Plain.quality, Plain.max_side), (90, None), "the rows as the dialog opens: what a plain click does");
		assert_eq!(Plain, fw_convert::PictureOptions::default());
		let Small = convert_options(F::Png, 0, 3, 0, 0);
		assert_eq!((Small.quality, Small.max_side), (60, Some(1920)));
		assert_eq!(convert_options(F::Png, 5, 5, 0, 0).max_side, Some(800));
		assert_eq!(convert_sides(F::Ico), [256, 128, 64, 48, 32, 24, 16]);
		assert_eq!(convert_options(F::Ico, 3, 1, 0, 0).max_side, Some(256));
		assert_eq!(convert_options(F::Ico, 3, 7, 0, 0).max_side, Some(16));
		let Odd = convert_options(F::Png, 99, 99, 99, 0);
		assert_eq!((Odd.quality, Odd.max_side, Odd.metadata), (90, None, fw_convert::Metadata::Remove));
		assert_eq!(convert_options(F::Png, 3, 0, 1, 0).metadata, fw_convert::Metadata::KeepWithoutLocation);
		assert_eq!(convert_options(F::Png, 3, 0, 2, 1).metadata, fw_convert::Metadata::Keep);
		assert!(convert_options(F::Png, 3, 0, 0, 1).first_frame_only && !convert_options(F::Png, 3, 0, 0, 0).first_frame_only);

	}
}

fn convert_options_dialog(Items: Vec<PathBuf>, Format: fw_convert::PictureFormat, Window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Choice, Kind};
	let Quality = std::rc::Rc::new(std::cell::Cell::new(3usize));
	let Side = std::rc::Rc::new(std::cell::Cell::new(0usize));
	let Metadata = std::rc::Rc::new(std::cell::Cell::new(0usize));
	let Frames = std::rc::Rc::new(std::cell::Cell::new(0usize));
	let Key = convert_key(Format);
	let (Check, Keep, Reset) = crate::convert_defaults::prepare(Cx, &Key, &[&Quality, &Side, &Metadata, &Frames]);
	let mut Choices = Vec::new();
	if Format.lossy() {
		let Label = if Format == fw_convert::PictureFormat::Webp { t!("Kalite (WebP'de 100: kayıpsız)") } else { t!("Kalite") };
		Choices.push(Choice { label: Label.into(), options: CONVERT_QUALITIES.iter().map(|q| SharedString::from(q.to_string())).collect(), selected: Quality.clone() });
	}
	Choices.push(Choice {
		label: t!("En uzun kenar").into(),
		options: std::iter::once(SharedString::from(t!("Asıl boyut"))).chain(convert_sides(Format).iter().map(|s| SharedString::from(format!("{s} px")))).collect(),
		selected: Side.clone(),
	});
	if matches!(Format, fw_convert::PictureFormat::Jpeg | fw_convert::PictureFormat::Png | fw_convert::PictureFormat::Webp) {
		Choices.push(Choice {
			label: t!("Üst veri (EXIF)").into(),
			options: vec![SharedString::from(t!("Kaldır")), SharedString::from(t!("Konum hariç sakla")), SharedString::from(t!("Hepsini sakla"))],
			selected: Metadata.clone(),
		});
	}
	if fw_convert::holds_animation(Format) {
		Choices.push(Choice {
			label: t!("Kareler").into(),
			options: vec![SharedString::from(t!("Tüm kareler")), SharedString::from(t!("Yalnızca ilk kare"))],
			selected: Frames.clone(),
		});
	}
	let Title = t!("{format} biçimine dönüştür").replace("{format}", Format.label());
	let Message = format!("{}: {}", t!("Seçili"), crate::i18n::items(Items.len()));
	let Go = Button::new(t!("Dönüştür"), Kind::Primary, move |_, _, Cx| {
		if Keep.get() {
			crate::convert_defaults::save(Cx, &Key, &[&Quality, &Side, &Metadata, &Frames]);
		}
		crate::status_center::convert_pictures(Cx, Items.clone(), Format, convert_options(Format, Quality.get(), Side.get(), Metadata.get(), Frames.get()));
		Ok(())
	});
	let Cancel = Button::new(t!("İptal"), Kind::Normal, |_, _, _| Ok(()));
	crate::prompt::show_with_checks(Title, Some(Message), Choices, vec![Check], vec![Go, Cancel], Reset, Window, Cx);

}

pub(crate) fn compress_menu(Items: &[PathBuf]) -> Vec<Item> {

	let ZipItems = Items.to_vec();
	let Z7Items = Items.to_vec();
	let DlgItems = Items.to_vec();
	vec![
		Item::action(t!("Arşiv oluştur…"), icon(L::Archive), move |w, Cx| create_archive_dialog(DlgItems.clone(), w, Cx)),
		Item::Separator,
		Item::action(t!("ZIP olarak sıkıştır"), icon(L::FileArchive), move |_, Cx| compress(Cx, ZipItems.clone(), fw_archive::Format::Zip)),
		Item::action(t!("7z olarak sıkıştır"), icon(L::FileArchive), move |_, Cx| compress(Cx, Z7Items.clone(), fw_archive::Format::SevenZ)),
	]
	.into_iter()
	.chain(crate::archive_view::winrar().is_some().then(|| {
		let RarItems = Items.to_vec();
		Item::action(t!("RAR olarak sıkıştır"), icon(L::FileArchive), move |_, Cx| {
			if let Some((Dir, Stem)) = archive_stem(&RarItems) {
				let Dest = fw_win::fileops::unique_name(&Dir, &Stem, ".rar");
				crate::status_center::compress_rar(Cx, RarItems.clone(), Dest, 5, None);
			}
		})
	}))
	.collect()

}

pub(crate) fn quick_extract_to(q: crate::settings::QuickExtract) -> Option<crate::status_center::ExtractTo> {

	use crate::settings::QuickExtract as X;
	use crate::status_center::ExtractTo;
	match q {
		X::Menu => None,
		X::Named => Some(ExtractTo::Named),
		X::Smart => Some(ExtractTo::Smart),
		X::Here => Some(ExtractTo::Here),
	}

}

fn extract_menu(Items: &[PathBuf]) -> Vec<Item> {

	use crate::status_center::ExtractTo;
	let List = Items.to_vec();
	let act = |Label: String, Ic: L, To: ExtractTo| {
		let List = List.clone();
		Item::action(Label, icon(Ic), move |_, Cx| crate::status_center::extract_to(Cx, List.clone(), To.clone()))
	};
	let Named = if Items.len() > 1 {
		t!("Her birini kendi klasörüne çıkar").to_string()
	} else {
		format!("{} {}{}", t!("Klasöre çıkar:"), Items.first().map(|i| crate::ops::archive_stem(i)).unwrap_or_default(), std::path::MAIN_SEPARATOR)
	};
	let Pick = List.clone();
	vec![
		act(t!("Buraya çıkar").to_string(), L::FolderDown, ExtractTo::Here),
		act(t!("Akıllı çıkar").to_string(), L::Zap, ExtractTo::Smart),
		act(Named, L::FolderInput, ExtractTo::Named),
		Item::action(t!("Şuraya çıkar…"), icon(L::FolderSearch), move |_, Cx| crate::status_center::extract_pick(Cx, Pick.clone())),
	]

}

pub(crate) fn extract_item(Items: &[PathBuf], Cx: &App) -> Item {

	use crate::settings::QuickExtract as X;
	use crate::status_center::ExtractTo;
	let SubItems = extract_menu(Items);
	let To = match Cx.global::<crate::settings::Settings>().quick_extract {
		X::Menu => return Item::sub(t!("Çıkar"), icon(L::FolderOutput), SubItems),
		X::Named => ExtractTo::Named,
		X::Smart => ExtractTo::Smart,
		X::Here => ExtractTo::Here,
	};
	let List = Items.to_vec();
	Item::sub_click(t!("Çıkar"), icon(L::FolderOutput), SubItems, move |_, Cx| crate::status_center::extract_to(Cx, List.clone(), To.clone()))

}

pub(crate) fn quick_compress_format(q: crate::settings::QuickCompress) -> Option<Option<fw_archive::Format>> {

	use crate::settings::QuickCompress as Q;
	match q {
		Q::Menu => None,
		Q::Zip => Some(Some(fw_archive::Format::Zip)),
		Q::SevenZ => Some(Some(fw_archive::Format::SevenZ)),
		Q::TarZst => Some(Some(fw_archive::Format::TarZst)),
		Q::TarGz => Some(Some(fw_archive::Format::TarGz)),
		Q::Tar => Some(Some(fw_archive::Format::Tar)),
		Q::Rar => crate::archive_view::winrar().is_some().then_some(None),
	}

}

pub(crate) fn quick_compress(Cx: &mut App, Items: Vec<PathBuf>, Format: Option<fw_archive::Format>) {
	match Format {
		Some(F) => compress(Cx, Items, F),
		None => {
			if let Some((Dir, Stem)) = archive_stem(&Items) {
				let Dest = fw_win::fileops::unique_name(&Dir, &Stem, ".rar");
				crate::status_center::compress_rar(Cx, Items, Dest, 5, None);
			}
		}
	}
}

fn compress(Cx: &mut App, Items: Vec<PathBuf>, Format: fw_archive::Format) {

	let Some((Dir, Stem)) = archive_stem(&Items) else { return };
	let Dest = Dir.join(format!("{Stem}.{}", Format.extension()));
	crate::status_center::compress(Cx, Items, Dest, Format);

}

fn create_archive_dialog(Items: Vec<PathBuf>, Window: &mut Window, Cx: &mut App) {

	let Some((Dir, Stem)) = archive_stem(&Items) else { return };
	crate::archive_dialog::show(Items, Dir, Stem, Window, Cx);

}

pub(crate) fn can_open_terminal(Dir: &std::path::Path) -> bool {
	!fw_win::ftp::is_remote(Dir) && fw_win::network::server_root(Dir).is_none() && crate::archive_view::split(Dir).is_none()
}

pub(crate) fn open_terminal(D: PathBuf) {

	if fw_win::shell::is_inalterm_selected() && crate::addons::installed(INALTERM).is_some() {
		open_in_inalterm(D);
		return;
	}
	std::thread::spawn(move || {
		if can_open_terminal(&D) {
			let _ = fw_win::shell::open_terminal(&D);
		}
	});

}

pub(crate) const INALTERM: &str = "inalterm";

fn inalterm_args(Dir: &std::path::Path, Lang: &str, Theme: crate::settings::ThemePref) -> Vec<std::ffi::OsString> {
	vec!["--cwd".into(), Dir.as_os_str().to_owned(), "--theme".into(), Theme.code().into(), "--lang".into(), Lang.into()]
}

pub(crate) fn open_in_inalterm(D: PathBuf) {

	let Args = inalterm_args(&D, crate::i18n::active().code(), crate::settings::theme_override());
	std::thread::spawn(move || {
		if !can_open_terminal(&D) {
			return;
		}
		let Some(Exe) = crate::addons::program(INALTERM) else { return };
		if let Err(E) = std::process::Command::new(&Exe).args(&Args).spawn() {
			log::warn!("inalterm: could not start {}: {E}", Exe.display());
		}
	});

}

pub(crate) fn open_in_inalterm_admin(D: PathBuf) {

	let Args: Vec<String> = inalterm_args(&D, crate::i18n::active().code(), crate::settings::theme_override()).iter().map(|A| A.to_string_lossy().into_owned()).collect();
	std::thread::spawn(move || {
		if !can_open_terminal(&D) {
			return;
		}
		let Some(Exe) = crate::addons::program(INALTERM) else { return };
		if let Err(E) = fw_win::shell::run_elevated(&Exe, &Args, &D) {
			log::warn!("inalterm (admin): could not start {}: {E:#}", Exe.display());
		}
	});

}

pub(crate) fn open_terminal_admin(D: PathBuf) {

	if fw_win::shell::is_inalterm_selected() && crate::addons::installed(INALTERM).is_some() {
		open_in_inalterm_admin(D);
		return;
	}
	std::thread::spawn(move || {
		if can_open_terminal(&D)
			&& let Err(E) = fw_win::shell::open_terminal_admin(&D)
		{
			log::warn!("terminal (admin): {E:#}");
		}
	});

}

pub(crate) fn wants_admin_terminal(M: &Modifiers) -> bool {
	!cfg!(target_os = "linux") && M.control && M.shift
}

pub(crate) fn open_terminal_on_click(D: PathBuf, M: &Modifiers) {
	if wants_admin_terminal(M) { open_terminal_admin(D) } else { open_terminal(D) }
}

fn create_shortcuts(Items: Vec<PathBuf>) {
	std::thread::spawn(move || {
		fw_win::shell::ensure_com();
		let mut Made = Vec::new();
		for Target in Items {
			let (Some(Parent), Some(Name)) = (Target.parent(), Target.file_name()) else { continue };
			let Base = crate::ops::short_shortcut_name(&Target).unwrap_or_else(|| format!("{} - {}", Name.to_string_lossy(), t!("Kısayol")));
			let mut Link = Parent.join(format!("{Base}.lnk"));
			let mut n = 2;
			while Link.exists() {
				Link = Parent.join(format!("{Base} ({n}).lnk"));
				n += 1;
			}
			match fw_win::shortcut::create(&Link, &Target) {
				Ok(()) => Made.push(Link),
				Err(E) => log::warn!("shortcut: {E:#}"),
			}
		}
		if !Made.is_empty() {
			crate::undo::push(crate::undo::UndoOp::CreatedAll { paths: Made });
		}
	});
}

type OwnProgram = (String, Option<fw_win::thumbs::Bgra>);

struct Packaged {
	id: usize,
	title: String,
	mnemonic: Option<char>,
	icon: Option<fw_win::thumbs::Bgra>,
	enabled: bool,
	sub: Vec<Packaged>,
	family: String,
}

fn packaged_commands(Shown: Vec<fw_win::pkgverbs::Shown>) -> Vec<Packaged> {
	Shown
		.into_iter()
		.map(|s| {
			let (Title, _, Mnemonic) = fw_win::ctxmenu::parse_label(&s.title);
			Packaged {
				id: s.id,
				title: Title,
				mnemonic: Mnemonic,
				icon: s.icon.as_ref().and_then(|Spec| fw_win::pkgverbs::load_icon(Spec, 32)),
				enabled: s.enabled,
				sub: packaged_commands(s.sub),
				family: s.family,
			}
		})
		.collect()
}

fn packaged_items(Cmds: Vec<Packaged>) -> Vec<Item> {
	Cmds.into_iter()
		.map(|c| {
			let Picture = c.icon.as_ref().and_then(crate::image_cache::to_render_image).map(MenuIcon::Image).unwrap_or_else(|| icon(L::Package));
			if c.sub.is_empty() {
				let Id = c.id;
				Item::action(c.title, Picture, move |_, _| {
					fw_win::sta::run_menu(move |_| {
						if let Err(E) = fw_win::pkgverbs::invoke(Id) {
							log::warn!("packaged menu command: {E:#}");
						}
					})
				})
				.enabled(c.enabled)
				.mnemonic(c.mnemonic)
			} else {
				Item::sub(c.title, Picture, packaged_items(c.sub)).mnemonic(c.mnemonic)
			}
		})
		.collect()
}

fn with_packaged(packaged: Vec<Packaged>, Rest: Pending, Prefs: &crate::settings::MenuPrefs, Names: &[String]) -> Pending {

	use crate::settings::ProgramCommands;
	let PreferClassic = Prefs.prefer_classic_commands;
	let Ready = matches!(Rest, Pending::Ready(_));
	let mut Items = packaged_items(packaged);
	let mut Classic: Vec<Item> = match &Rest {
		Pending::Ready(r) => r.to_vec(),
		_ => Vec::new(),
	};
	note_seen(&Items, CommandOrigin::NewMenu, Names);
	note_seen(&Classic, CommandOrigin::Classic, Names);
	match Prefs.program_commands {
		ProgramCommands::Both => {}
		ProgramCommands::NewMenu => Classic.clear(),
		ProgramCommands::Classic => Items.clear(),
	}
	Items.retain(|It| !is_hidden_command(It, Prefs, Names));
	Classic.retain(|It| !is_hidden_command(It, Prefs, Names));
	if Items.is_empty() {
		return if Ready { Pending::Ready(Rc::new(tidy_separators(Classic))) } else { Rest };
	}
	if PreferClassic {
		inherit_twin_mnemonics(&mut Classic, &Items);
	} else {
		inherit_twin_mnemonics(&mut Items, &Classic);
	}
	let ClassicTitles: Vec<Option<String>> = Classic.iter().map(item_title).collect();
	let (mut KeepNew, mut KeepClassic) = twins(&Items.iter().map(item_title).collect::<Vec<_>>(), &ClassicTitles, PreferClassic);
	let Children: Vec<Vec<Option<String>>> = Items
		.iter()
		.map(|It| match It {
			Item::Sub { items: crate::fluent_menu::Sub::Items(List), .. } => List.iter().map(item_title).collect(),
			_ => Vec::new(),
		})
		.collect();
	group_twins(&Children, &ClassicTitles, PreferClassic, &mut KeepNew, &mut KeepClassic);
	let mut K = KeepNew.into_iter();
	Items.retain(|_| K.next().unwrap_or(true));
	let mut K = KeepClassic.into_iter();
	Classic.retain(|_| K.next().unwrap_or(true));
	let Classic = tidy_separators(Classic);
	if !Classic.is_empty() {
		if !Items.is_empty() {
			Items.push(Item::Separator);
		}
		Items.extend(Classic);
	}
	Pending::Ready(Rc::new(Items))

}

pub(crate) fn hides(Saved: &str, Key: &str) -> bool {

	let Readable = fw_win::ctxmenu::readable_label(Saved);
	Saved == Key || (Readable != Saved && plain_title(Readable) == Key)

}

fn is_hidden_command(It: &Item, Prefs: &crate::settings::MenuPrefs, Names: &[String]) -> bool {
	item_title(It).is_some_and(|T| {
		let Key = command_key(&T, Names).0;
		Prefs.hidden_commands.iter().any(|h| hides(h, &Key))
	})
}

fn without_hidden_commands(Items: Vec<Item>, Prefs: &crate::settings::MenuPrefs, Names: &[String]) -> Vec<Item> {

	if Prefs.hidden_commands.is_empty() {
		return Items;
	}
	tidy_separators(Items.into_iter().filter(|It| !is_hidden_command(It, Prefs, Names)).collect())

}

pub(crate) fn own_access_keys(Items: &mut [Item]) {

	let Table: [(&str, char); 13] = [
		(t!("Aç"), 'o'),
		(t!("Yeni"), 'w'),
		(t!("Gönder"), 'n'),
		(t!("Kısayol oluştur"), 's'),
		(t!("Kısayol yapıştır"), 's'),
		(t!("Yenile"), 'e'),
		(t!("Sırala"), 'o'),
		(t!("Gruplandır"), 'p'),
		(t!("Sayfa düzeni"), 'v'),
		(t!("Yönetici olarak çalıştır"), 'a'),
		(t!("Tümünü seç"), 'a'),
		(t!("Özellikler"), 'r'),
		(t!("Yeni sekmede aç"), 'b'),
	];
	let Undo = t!("Geri al");
	for It in Items.iter_mut() {
		if It.mnemonic_char().is_some() {
			continue;
		}
		let Some(Title) = item_title(It) else { continue };
		let Key = Table.iter().find(|(T, _)| Title == *T).map(|&(_, K)| K).or_else(|| Title.starts_with(Undo).then_some('u'));
		if let Some(K) = Key {
			*It = It.clone().mnemonic(Some(K));
		}
	}

}

fn inherit_twin_mnemonics(Kept: &mut [Item], Dropped: &[Item]) {

	let Plain = |s: &str| s.replace('&', "").trim().trim_end_matches("...").trim_end_matches('…').trim().to_lowercase();
	for It in Kept.iter_mut() {
		if It.mnemonic_char().is_some() {
			continue;
		}
		let Some(Title) = item_title(It).map(|T| Plain(&T)).filter(|T| !T.is_empty()) else { continue };
		if let Some(Ch) = Dropped.iter().find_map(|D| {
			let Dt = item_title(D).map(|T| Plain(&T))?;
			(Dt == Title).then(|| D.mnemonic_char()).flatten()
		}) {
			*It = It.clone().mnemonic(Some(Ch));
		}
	}

}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CommandOrigin {
	NewMenu,
	Classic,
}

thread_local! {
	static SEEN: std::cell::RefCell<std::collections::BTreeMap<String, (String, CommandOrigin)>> =
		const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

fn note_seen(Items: &[Item], Origin: CommandOrigin, Names: &[String]) {
	SEEN.with(|Seen| {
		let mut Seen = Seen.borrow_mut();
		for It in Items {
			if let Some(Title) = item_title(It).filter(|T| !T.trim().is_empty()) {
				let (Key, Shown) = command_key(&Title, Names);
				Seen.entry(Key).or_insert((Shown, Origin));
			}
		}
	});
}

fn variable_names(Items: &[PathBuf], Dir: &std::path::Path) -> Vec<String> {

	let mut Names: Vec<String> = Items
		.iter()
		.flat_map(|P| [P.file_name(), P.file_stem()])
		.chain([Dir.file_name()])
		.flatten()
		.map(|n| n.to_string_lossy().into_owned())
		.filter(|n| n.chars().count() >= 2)
		.collect();
	Names.sort_by_key(|n| std::cmp::Reverse(n.len()));
	Names.dedup();
	Names

}

pub(crate) fn command_key(Title: &str, Names: &[String]) -> (String, String) {

	let mut T = Title.replace('&', "");
	for n in Names {
		if T.contains(n.as_str()) {
			T = T.replace(n.as_str(), &'\u{1}'.to_string());
			continue;
		}
		let Cuts: Vec<usize> = n.char_indices().map(|(I, _)| I).filter(|&I| n[..I].chars().count() >= 6).collect();
		for &End in Cuts.iter().rev() {
			let Start = &n[..End];
			if let Some(Found) = ["...", "…"].iter().map(|E| format!("{Start}{E}")).find(|Cut| T.contains(Cut.as_str())) {
				T = T.replace(&Found, &'\u{1}'.to_string());
				break;
			}
		}
	}
	let Shown = T.replace('\u{1}', "…");
	(plain_title(&Shown), Shown)

}

pub(crate) fn seen_commands() -> Vec<(String, String, CommandOrigin)> {
	SEEN.with(|s| s.borrow().iter().map(|(K, (Shown, O))| (K.clone(), Shown.clone(), *O)).collect())
}

fn item_title(It: &Item) -> Option<String> {
	match It {
		Item::Action { label: Label, .. } | Item::Sub { label: Label, .. } => Some(Label.to_string()),
		Item::Pair { right: Right, .. } => Some(Right.label.to_string()),
		Item::Separator => None,
	}
}

fn twins(New: &[Option<String>], Classic: &[Option<String>], PreferClassic: bool) -> (Vec<bool>, Vec<bool>) {

	let Plain = |s: &String| plain_title(s);
	let n: Vec<Option<String>> = New.iter().map(|T| T.as_ref().map(Plain).filter(|T| !T.is_empty())).collect();
	let c: Vec<Option<String>> = Classic.iter().map(|T| T.as_ref().map(Plain).filter(|T| !T.is_empty())).collect();
	let InC = |T: &Option<String>| T.is_some() && c.contains(T);
	let InN = |T: &Option<String>| T.is_some() && n.contains(T);
	(n.iter().map(|T| !(PreferClassic && InC(T))).collect(), c.iter().map(|T| PreferClassic || !InN(T)).collect())

}

fn group_twins(Children: &[Vec<Option<String>>], Classic: &[Option<String>], PreferClassic: bool, KeepNew: &mut [bool], KeepClassic: &mut [bool]) {

	let c: Vec<Option<String>> = Classic.iter().map(|T| T.as_deref().map(plain_title).filter(|T| !T.is_empty())).collect();
	for (I, Kids) in Children.iter().enumerate() {
		let Kids: Vec<String> = Kids.iter().flatten().map(|T| plain_title(T)).filter(|T| !T.is_empty()).collect();
		if Kids.is_empty() || !KeepNew.get(I).copied().unwrap_or(false) {
			continue;
		}
		let Has = |K: &String| c.iter().any(|T| T.as_ref() == Some(K));
		if PreferClassic && Kids.iter().all(Has) {
			KeepNew[I] = false;
			continue;
		}
		for (J, T) in c.iter().enumerate() {
			if T.as_ref().is_some_and(|T| Kids.contains(T)) {
				KeepClassic[J] = false;
			}
		}
	}

}

fn plain_title(s: &str) -> String {
	strip_bracket_key(&s.replace('&', "")).trim().trim_end_matches("...").trim_end_matches('…').trim().to_lowercase()
}

fn pin_kind(Items: &[PathBuf], SingleDir: bool) -> Option<bool> {
	match Items {
		[_] if SingleDir => Some(false),
		[P] if P.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk")) => Some(true),
		_ => None,
	}
}

fn strip_bracket_key(Title: &str) -> &str {

	let T = Title.trim_end();
	let Cut = |Open: char, Close: char| {
		let Inner = T.strip_suffix(Close)?;
		let At = Inner.rfind(Open)?;
		let Key = &Inner[At + Open.len_utf8()..];
		(Key.chars().count() == 1 && Key.chars().all(|c| c.is_alphanumeric())).then(|| T[..At].trim_end())
	};
	Cut('(', ')').or_else(|| Cut('（', '）')).unwrap_or(T)

}

fn tidy_separators(Items: Vec<Item>) -> Vec<Item> {

	let mut Out: Vec<Item> = Vec::with_capacity(Items.len());
	for It in Items {
		if matches!(It, Item::Separator) && Out.last().is_none_or(|L| matches!(L, Item::Separator)) {
			continue;
		}
		Out.push(It);
	}
	if matches!(Out.last(), Some(Item::Separator)) {
		Out.pop();
	}
	Out

}

#[cfg(all(test, windows))]
mod bridge_tests {
	use super::{Location, bridge_file, bridge_folder};
	use std::path::PathBuf;

	#[test]
	fn bridge_background_only_offers_the_current_local_folder() {

		let Local = |Letter: char| Letter == 'D';
		let folder = PathBuf::from(r"D:\照片 2026");
		assert_eq!(bridge_folder(&Location::Path(folder.clone()), Local), Some(&folder));
		assert!(bridge_folder(&Location::Search { root: folder.clone(), query: "jpg".into() }, Local).is_none());
		assert!(bridge_folder(&Location::Library { file: folder, name: "Photos".into() }, Local).is_none());
		assert!(bridge_folder(&Location::Home, Local).is_none());
		for path in [r"D:relative", r"Z:\mapped", r"\\host\share", "ftp://host/a", "sftp://host/b",
			r"D:\photos.ZIP", r"D:\photos.7z\inside", r"D:\photos.001\inside"] {
			assert!(bridge_folder(&Location::Path(path.into()), Local).is_none(), "{path}");
		}

	}

	#[test]
	fn bridge_only_takes_one_file_on_disk() {

		let File = PathBuf::from(r"C:\Photos\测试 选中.avif");
		let One = std::slice::from_ref(&File);
		assert_eq!(bridge_file(One, false, false), Some(&File));
		assert!(bridge_file(One, true, false).is_none());
		assert!(bridge_file(One, false, true).is_none());
		assert!(bridge_file(&[], false, false).is_none());
		assert!(bridge_file(&[File.clone(), File], false, false).is_none());
		assert!(bridge_file(&[PathBuf::from("sftp://host/a.nef")], false, false).is_none());

	}
}

#[cfg(test)]
mod terminal_tests {
	use super::can_open_terminal;
	use std::path::Path;

	#[test]
	fn a_terminal_only_where_one_can_start() {

		let Root = std::env::temp_dir().join(format!("fw-can-terminal-{}", std::process::id()));
		let NamedLikeAnArchive = Root.join("folder.zip");
		std::fs::create_dir_all(&NamedLikeAnArchive).unwrap();
		let Archive = Root.join("real.zip");
		std::fs::write(&Archive, b"PK").unwrap();
		assert!(can_open_terminal(&Root));
		assert!(can_open_terminal(&NamedLikeAnArchive));
		assert!(can_open_terminal(Path::new(r"C:\")));
		assert!(can_open_terminal(Path::new(r"\\server\share")));
		assert!(!can_open_terminal(&Archive), "an archive's top level");
		assert!(!can_open_terminal(&Archive.join("inside")), "a folder inside it");
		assert!(!can_open_terminal(Path::new("ftp://example.com/pub")));
		assert!(!can_open_terminal(Path::new(r"\\server")), "a server's list of shares");
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn inalterm_gets_the_folder_theme_and_language() {

		let Dir = Path::new(r"C:\Users\x\a folder");
		let Args = super::inalterm_args(Dir, "ru-RU", crate::settings::ThemePref::Black);
		let Want: Vec<std::ffi::OsString> = ["--cwd", r"C:\Users\x\a folder", "--theme", "black", "--lang", "ru-RU"].iter().map(Into::into).collect();
		assert_eq!(Args, Want, "the folder stays one argument, spaces and all");

	}

	#[test]
	fn only_ctrl_shift_click_opens_the_terminal_as_administrator() {

		use gpui::Modifiers;
		let Held = |Control, Shift, Alt| Modifiers { control: Control, shift: Shift, alt: Alt, ..Default::default() };
		assert_eq!(super::wants_admin_terminal(&Held(true, true, false)), !cfg!(target_os = "linux"));
		assert_eq!(super::wants_admin_terminal(&Held(true, true, true)), !cfg!(target_os = "linux"));
		assert!(!super::wants_admin_terminal(&Held(false, false, false)));
		assert!(!super::wants_admin_terminal(&Held(true, false, false)), "Ctrl alone");
		assert!(!super::wants_admin_terminal(&Held(false, true, false)), "Shift alone");
		assert!(!super::wants_admin_terminal(&Held(false, false, true)));

	}
}

#[cfg(test)]
mod program_commands_tests {
	use super::{Packaged, command_key, hides, item_title, plain_title, with_packaged, without_hidden_commands};
	use crate::fluent_menu::{Item, MenuIcon, Pending};
	use crate::settings::{MenuPrefs, ProgramCommands};
	use std::rc::Rc;

	fn titles(P: &Pending) -> Vec<String> {
		match P {
			Pending::Ready(v) => v.iter().map(|It| item_title(It).unwrap_or_else(|| "-".into())).collect(),
			_ => vec!["(not ready)".into()],
		}
	}

	#[test]
	fn a_command_hidden_under_its_damaged_name_stays_hidden() {

		let Saved = command_key("\u{FFFD}\u{FFFD} EmEditor... \u{FFFD}\u{FFFD}", &[]).0;
		let Prefs = MenuPrefs { hidden_commands: vec![Saved.clone()], ..Default::default() };
		let Rows = vec![Item::action("EmEditor...", MenuIcon::None, |_, _| {}), Item::action("Hashes", MenuIcon::None, |_, _| {})];
		assert_eq!(titles(&Pending::Ready(Rc::new(without_hidden_commands(Rows, &Prefs, &[])))), ["Hashes"]);
		assert!(hides(&Saved, "emeditor"));
		assert!(!hides(&Saved, "hashes"));
		assert!(!hides("em\u{FFFD}editor", "emeditor"));

	}

	#[test]
	fn the_menu_lists_the_programs_commands_settings_asks_for() {

		let New = || vec![Packaged { id: 0, title: "Bandizip".into(), mnemonic: None, icon: None, enabled: true, sub: Vec::new(), family: String::new() }];
		let Classic = || Pending::Ready(Rc::new(vec![Item::action("&Hashes", MenuIcon::None, |_, _| {}), Item::action("Extract here...", MenuIcon::None, |_, _| {})]));
		let mut Prefs = MenuPrefs::default();
		assert_eq!(titles(&with_packaged(New(), Classic(), &Prefs, &[])), ["Bandizip", "-", "&Hashes", "Extract here..."]);
		Prefs.program_commands = ProgramCommands::NewMenu;
		assert_eq!(titles(&with_packaged(New(), Classic(), &Prefs, &[])), ["Bandizip"]);
		Prefs.program_commands = ProgramCommands::Classic;
		assert_eq!(titles(&with_packaged(New(), Classic(), &Prefs, &[])), ["&Hashes", "Extract here..."]);
		Prefs.program_commands = ProgramCommands::Both;
		Prefs.hidden_commands = vec![plain_title("Hashes"), plain_title("bandizip")];
		assert_eq!(titles(&with_packaged(New(), Classic(), &Prefs, &[])), ["Extract here..."]);
		assert_eq!(plain_title("E&xtract here…"), "extract here");
		let Rows = vec![Item::action("&Hashes", MenuIcon::None, |_, _| {}), Item::Separator, Item::action("Extract here...", MenuIcon::None, |_, _| {})];
		assert_eq!(titles(&Pending::Ready(Rc::new(without_hidden_commands(Rows, &Prefs, &[])))), ["Extract here..."]);

	}

	#[test]
	fn a_command_is_the_same_whatever_file_it_names() {

		use super::{command_key, variable_names};
		use std::path::{Path, PathBuf};
		let Song = variable_names(&[PathBuf::from(r"E:\Music\03. Dragon Valley.flac")], Path::new(r"E:\Music"));
		let Other = variable_names(&[PathBuf::from(r"C:\x\notes.txt")], Path::new(r"C:\x"));
		assert_eq!(command_key("Comprimir a \"03. Dragon Valley.zip\"", &Song), command_key("Comprimir a \"notes.zip\"", &Other));
		assert_eq!(command_key("Comprimir a \"03. Dragon Valley.zip\"", &Song).1, "Comprimir a \"….zip\"");
		assert_ne!(command_key("Comprimir a \"notes.zip\"", &Other).0, command_key("Comprimir a \"notes.7z\"", &Other).0);
		let Long = variable_names(&[PathBuf::from(r"E:\strata-engine-0.1.58-windows-x86_64.tar.gz")], Path::new(r"E:\"));
		assert_eq!(command_key("Extraer en strata-engine-0.1.58-win...\\", &Long).1, "Extraer en …\\");
		assert_eq!(command_key("&Hashes", &Song), ("hashes".to_string(), "Hashes".to_string()));

	}
}

#[cfg(test)]
mod twin_tests {
	use super::twins;

	fn t(Names: &[&str]) -> Vec<Option<String>> {
		Names.iter().map(|n| (!n.is_empty()).then(|| n.to_string())).collect()
	}

	#[test]
	fn a_command_in_both_menus_is_listed_once() {

		let New = t(&["NanaZip", "Edit with Notepad++"]);
		let Classic = t(&["&NanaZip", "", "Git Sync...", "TortoiseGit"]);
		assert_eq!(twins(&New, &Classic, false), (vec![true, true], vec![false, true, true, true]));
		assert_eq!(twins(&New, &Classic, true), (vec![false, true], vec![true, true, true, true]));
		assert_eq!(twins(&t(&["Open"]), &t(&["Open with Code"]), false), (vec![true], vec![true]));
		assert_eq!(twins(&t(&["Share…", ""]), &t(&["share...", ""]), false), (vec![true, true], vec![false, true]));
		assert_eq!(twins(&t(&["Bandizip"]), &t(&["Bandizip(&B)"]), false), (vec![true], vec![false]));
		assert_eq!(twins(&t(&["Bandizip"]), &t(&["Bandizip (&B)"]), false), (vec![true], vec![false]));
		assert_eq!(twins(&t(&["Open"]), &t(&["Open (new)"]), false), (vec![true], vec![true]));

	}

	#[test]
	fn a_submenu_whose_commands_the_classic_menu_lists_is_shown_once() {

		use super::group_twins;
		let Classic = t(&["Extract Here(&E)", "Extract to \"a\\\"(&X)", "Open with Bandizip(&O)", "", "TortoiseGit"]);
		let Children = vec![Vec::new(), t(&["Extract Here", "Extract to \"a\\\"", "Open with Bandizip"])];
		let (mut KeepNew, mut KeepClassic) = (vec![true, true], vec![true; 5]);
		group_twins(&Children, &Classic, false, &mut KeepNew, &mut KeepClassic);
		assert_eq!((KeepNew, KeepClassic), (vec![true, true], vec![false, false, false, true, true]));
		let (mut KeepNew, mut KeepClassic) = (vec![true, true], vec![true; 5]);
		group_twins(&Children, &Classic, true, &mut KeepNew, &mut KeepClassic);
		assert_eq!((KeepNew, KeepClassic), (vec![true, false], vec![true; 5]));
		let Children = vec![t(&["Extract Here", "Compress"])];
		let (mut KeepNew, mut KeepClassic) = (vec![true], vec![true; 5]);
		group_twins(&Children, &Classic, true, &mut KeepNew, &mut KeepClassic);
		assert_eq!((KeepNew, KeepClassic), (vec![true], vec![false, true, true, true, true]));

	}
}

type SendTarget = (fw_win::sendto::Target, Option<fw_win::thumbs::Bgra>);

fn send_to_targets() -> Vec<SendTarget> {

	fw_win::shell::ensure_com();
	type Cache = Option<(std::time::SystemTime, Vec<SendTarget>)>;
	static CACHE: std::sync::Mutex<Cache> = std::sync::Mutex::new(None);
	let Stamp = fw_win::sendto::folder().and_then(|F| std::fs::metadata(F).ok()).and_then(|M| M.modified().ok());
	let mut Cache = CACHE.lock().unwrap_or_else(|E| E.into_inner());
	if let (Some(Stamp), Some((Kept, Targets))) = (Stamp, Cache.as_ref())
		&& Stamp == *Kept
	{
		return Targets.clone();
	}
	let Targets: Vec<SendTarget> = fw_win::sendto::targets()
		.into_iter()
		.map(|T| {
			let Icon = fw_win::thumbs::get_image(&T.path, 32, fw_win::thumbs::Kind::Icon).ok();
			(T, Icon)
		})
		.collect();
	*Cache = Stamp.map(|s| (s, Targets.clone()));
	Targets

}

fn send_to_fits(Items: &[PathBuf], Cx: &App) -> bool {

	let Some(Parent) = Items.first().and_then(|P| P.parent()) else { return false };
	Cx.global::<crate::settings::Settings>().menu.send_to
		&& !fw_win::ftp::is_remote(Parent)
		&& Items.iter().all(|P| P.parent() == Some(Parent) && !(crate::archive_view::split(P).is_some() && !P.exists()))

}

fn send_to_items(Targets: Vec<SendTarget>, Drives: Vec<(PathBuf, String, L)>, Items: Vec<PathBuf>) -> Pending {

	let Send = |Target: PathBuf, Items: Vec<PathBuf>| {
		move |_: &mut Window, _: &mut App| {
			let (Target, Items) = (Target.clone(), Items.clone());
			fw_win::sta::run(move |Owner| {
				if let Err(E) = fw_win::sendto::send(Owner, &Target, &Items) {
					log::warn!("send to {}: {E:#}", Target.display());
				}
			});
		}
	};
	let mut Out: Vec<Item> = Targets
		.into_iter()
		.map(|(T, Picture)| {
			let Picture = Picture.as_ref().and_then(crate::image_cache::to_render_image).map(MenuIcon::Image).unwrap_or_else(|| icon(L::Send));
			Item::action(T.name, Picture, Send(T.path, Items.clone()))
		})
		.collect();
	if !Drives.is_empty() {
		if !Out.is_empty() {
			Out.push(Item::Separator);
		}
		Out.extend(Drives.into_iter().map(|(Root, Name, L)| Item::action(Name, icon(L), Send(Root, Items.clone()))));
	}
	if Out.is_empty() {
		Out.push(Item::action(t!("Boş"), icon(L::Send), |_, _| {}).enabled(false));
	}
	Pending::Ready(Rc::new(Out))

}

fn open_with_pending(Me: &Me, Own: Vec<OwnProgram>, Ext: Option<String>, Apps: Vec<fw_win::openwith::App>, Others: Vec<fw_win::openwith::App>, Items: Vec<PathBuf>, Cx: &mut App) -> Pending {

	let mut Rows: Vec<Item> = Own
		.into_iter()
		.map(|(Program, Picture)| {
			let Picture = Picture.as_ref().and_then(crate::image_cache::to_render_image).map(MenuIcon::Image).unwrap_or_else(|| icon(L::AppWindow));
			let Label = fw_core::openrules::program_label(&Program);
			Item::action(Label, Picture, act(Me, move |v, Window, Cx| v.open_selection_in(Program.clone(), Window, Cx)))
		})
		.collect();
	match &Ext {
		Some(Ext) => {
			if !Apps.is_empty() && !Rows.is_empty() {
				Rows.push(Item::Separator);
			}
			for App in &Apps {
				Rows.push(open_with_row(App, Ext.clone(), Items.clone(), Cx));
			}
		}
		None => {}
	}
	if let (false, Some(Ext)) = (Others.is_empty(), Ext.as_ref()) {
		let RowsOfOthers: Vec<Item> = Others.iter().map(|App| open_with_row(App, Ext.clone(), Items.clone(), Cx)).collect();
		Rows.push(Item::sub(t!("Başka bir uygulama seç"), icon(L::LayoutGrid), RowsOfOthers));
	} else {
		Rows.push(Item::action(t!("Başka bir uygulama seç"), icon(L::LayoutGrid), act(Me, |v, _, Cx| v.open_with(Cx))));
	}
	Pending::Ready(Rc::new(Rows))

}

fn open_with_row(App: &fw_win::openwith::App, Ext: String, Items: Vec<PathBuf>, Cx: &mut App) -> Item {

	let Id = App.id.clone();
	let Picture = App.icon.as_ref().map(|I| fluent_menu::shell_menu_icon(I, Cx)).unwrap_or_else(|| icon(L::AppWindow));
	Item::action(App.name.clone(), Picture, move |_, Cx| {
		let (Ext, Id, Items) = (Ext.clone(), Id.clone(), Items.clone());
		crate::archive_view::with_real_items(Cx, Items, move |Real| {
			fw_win::sta::run(move |_| {
				if let Err(E) = fw_win::openwith::invoke(&Ext, &Id, &Real) {
					log::warn!("open with {Id:?}: {E:#}");
				}
			});
			Ok(())
		});
	})

}

fn is_shells_send_to(It: &ShellItem, Ours: &[String]) -> bool {

	if Ours.is_empty() || It.children.is_empty() || !It.verb.is_empty() {
		return false;
	}
	let Plain = |s: &str| s.replace('&', "").trim().to_lowercase();
	let Names: Vec<String> = Ours.iter().map(|n| Plain(n)).collect();
	let Hits = It.children.iter().filter(|c| !c.separator && Names.contains(&Plain(&c.label))).count();
	Hits >= 2.min(Names.len()) && Hits * 2 >= Names.len().min(It.children.iter().filter(|c| !c.separator).count())

}

#[cfg(test)]
mod send_to_tests {
	use super::{ShellItem, is_shells_send_to};

	fn item(Label: &str, Verb: &str, Children: Vec<ShellItem>) -> ShellItem {
		ShellItem { id: 0, label: Label.into(), hint: None, mnemonic: None, verb: Verb.into(), icon: None, enabled: true, checked: false, separator: false, children: Children, deferred: None }
	}

	#[test]
	fn the_shells_send_to_is_told_by_its_entries_whatever_its_language() {

		let Ours = vec!["Mail recipient".to_string(), "Desktop (create shortcut)".to_string(), "Documents".to_string()];
		let Kids = |Names: &[&str]| Names.iter().map(|n| item(n, "", vec![])).collect::<Vec<_>>();
		let SendTo = item("Wy&ślij do", "", Kids(&["&Mail recipient", "Desktop (create shortcut)", "Documents", "USB (E:)"]));
		assert!(is_shells_send_to(&SendTo, &Ours));
		let Other = item("Bandizip", "", Kids(&["Extract here", "Documents"]));
		assert!(!is_shells_send_to(&Other, &Ours), "one name in common is not enough");
		assert!(!is_shells_send_to(&SendTo, &[]), "no menu of our own: the shell's stays");
		let Verb = item("Something", "openas", Kids(&["Mail recipient", "Documents"]));
		assert!(!is_shells_send_to(&Verb, &Ours));

	}
}

fn split_shell_items(Me: &Me, Session: u64, Shell: Vec<ShellItem>, Background: bool, SendToNames: &[String], Cx: &mut App) -> (Pending, Pending, Pending) {

	let IsHidden = |It: &ShellItem| !It.verb.is_empty() && HIDDEN_VERBS.contains(&It.verb.to_ascii_lowercase().as_str());
	let HasChildVerb = |It: &ShellItem, Verb: &str| It.children.iter().any(|c| c.verb.eq_ignore_ascii_case(Verb));

	let mut MoreSrc = Vec::new();
	let mut New: Option<Vec<ShellItem>> = None;
	for It in Shell {
		if It.verb.eq_ignore_ascii_case("openas") || (!It.children.is_empty() && HasChildVerb(&It, "openas")) {
			continue;
		}
		if !It.children.is_empty() && HasChildVerb(&It, "NewFolder") {
			New = Some(It.children.clone());
			continue;
		}
		if IsHidden(&It) || is_shells_send_to(&It, SendToNames) {
			continue;
		}
		MoreSrc.push(It);
	}
	let More = to_items(Me, Session, &tidy(MoreSrc), Cx);

	let OpenWith = Pending::Failed;
	let New = match New.filter(|_| Background) {
		Some(v) => {
			let mut Rest: Vec<ShellItem> = v
				.into_iter()
				.filter(|c| !c.separator && !c.verb.eq_ignore_ascii_case("NewFolder") && !c.verb.eq_ignore_ascii_case(".txt"))
				.collect();
			let Link = Rest.iter().position(|c| c.verb.eq_ignore_ascii_case("NewLink")).map(|I| Rest.remove(I));
			let mut Items = vec![own_new_folder(Me), own_new_many(Me)];
			if let Some(Link) = Link {
				Items.extend(to_items(Me, Session, std::slice::from_ref(&Link), Cx));
			}
			Items.push(Item::Separator);
			let Labels: Vec<&str> = Rest.iter().map(|c| c.label.as_str()).collect();
			let Order = new_menu_order(&Labels, t!("Metin belgesi"));
			let mut Shell: Vec<Option<Item>> = to_items(Me, Session, &Rest, Cx).into_iter().map(Some).collect();
			for O in Order {
				match O {
					Some(I) => Items.extend(Shell.get_mut(I).and_then(Option::take)),
					None => Items.push(own_new_text(Me)),
				}
			}
			Pending::Ready(Rc::new(Items))
		}
		None => Pending::Failed,
	};
	(Pending::Ready(Rc::new(More)), OpenWith, New)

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

pub fn load_shell_more(menu: WeakEntity<fluent_menu::MenuView>, Target: ShellTarget, Me: Me, Cx: &mut App) {

	let Names = match &Target {
		ShellTarget::One(P) | ShellTarget::Background(P) => variable_names(std::slice::from_ref(P), P.parent().unwrap_or(P)),
		ShellTarget::Items(List) => variable_names(List, List.first().and_then(|P| P.parent()).unwrap_or(std::path::Path::new(""))),
	};
	let (Tx, Rx) = oneshot::channel();
	fw_win::sta::run_menu(move |Owner| {
		let _ = Tx.send(fw_win::ctxmenu::build(Owner, &Target, false).map_err(|E| format!("{E:#}")));
	});
	Cx.spawn(async move |Cx| {
		let r = Rx.await.unwrap_or_else(|_| Err("cancelled".into()));
		let _ = Cx.update(|Cx| {
			let pending = match r {
				Ok((Session, Shell)) => {
					let IsHidden = |It: &ShellItem| !It.verb.is_empty() && HIDDEN_VERBS.contains(&It.verb.to_ascii_lowercase().as_str());
					let Keep: Vec<ShellItem> = Shell.into_iter().filter(|It| !IsHidden(It)).collect();
					let Items = to_items(&Me, Session, &tidy(Keep), Cx);
					Pending::Ready(Rc::new(without_hidden_commands(Items, &Cx.global::<crate::settings::Settings>().menu, &Names)))
				}
				Err(E) => {
					log::warn!("shell menu: {E}");
					Pending::Failed
				}
			};
			if let Some(M) = menu.upgrade() {
				M.update(Cx, |M, Cx| M.set_pending("more", pending, Cx));
			}
		});
	})
	.detach();

}

fn to_items(Me: &Me, Session: u64, Items: &[ShellItem], Cx: &mut App) -> Vec<Item> {
	Items
		.iter()
		.map(|It| {
			if It.separator {
				return Item::Separator;
			}
			let Icon = It.icon.as_ref().map(|I| fluent_menu::shell_menu_icon(I, Cx)).unwrap_or(MenuIcon::None);
			if let Some(&Key) = It.deferred.and_then(|K| DEFERRED_KEYS.get(K as usize)) {
				return Item::Sub { hint: None, mnemonic: It.mnemonic, label: It.label.clone().into(), icon: Icon, items: Sub::Pending { key: Key, fallback: None }, click: None };
			}
			if !It.children.is_empty() {
				return Item::Sub { hint: None, mnemonic: It.mnemonic, label: It.label.clone().into(), icon: Icon, items: Sub::Items(Rc::new(to_items(Me, Session, &tidy(It.children.clone()), Cx))), click: None };
			}
			let (Id, Me) = (It.id, Me.clone());
			let mut item = Item::action(It.label.clone(), Icon, move |_, Cx| invoke_shell(&Me, Session, Id, Cx)).enabled(It.enabled).checked(It.checked).mnemonic(It.mnemonic);
			if let Some(h) = &It.hint {
				item = item.hint(h.clone());
			}
			item
		})
		.collect()
}

fn invoke_shell(Me: &Me, Session: u64, Id: u32, Cx: &mut App) {

	let (Tx, Rx) = oneshot::channel();
	let Dir = Me.upgrade().and_then(|v| v.read(Cx).current_dir());
	fw_win::sta::run_menu(move |Owner| {
		let r = fw_win::ctxmenu::invoke(Owner, Session, Id, cursor());
		if let Err(E) = &r {
			log::warn!("shell command: {E:#}");
		}
		let Touched = matches!(r, Ok(MenuOutcome::Invoked(_))).then(|| Dir.map(|D| crate::status_center::within(&[D]))).flatten();
		let _ = Tx.send((r.ok(), Touched));
	});
	let Me = Me.clone();
	Cx.spawn(async move |Cx| {
		let (Outcome, Touched) = match Rx.await {
			Ok((O, T)) => (Ok(O), T),
			Err(E) => (Err(E), None),
		};
		if let Some(T) = &Touched {
			Cx.update(|Cx| crate::workspace::reread_touched(T, Cx));
		}
		let _ = Me.update(Cx, |v, Cx| {
			let ShellFolder = matches!(v.location(), Location::Shell { .. });
			match Outcome {
				Ok(Some(MenuOutcome::Rename)) if !ShellFolder => {
					v.request_rename();
					Cx.notify();
				}
				Ok(Some(MenuOutcome::Invoked(_) | MenuOutcome::Rename)) if ShellFolder => v.refresh(Cx),
				Ok(Some(MenuOutcome::OpenLocation(Target))) => v.show_location(&Target, Cx),
				_ => {}
			}
		});
	})
	.detach();

}

#[cfg(windows)]
pub(crate) fn shift_down() -> bool {

	use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
	WITH_OPTIONS.with(|w| w.get()) || unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }

}

thread_local! {
	static WITH_OPTIONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn with_options<R>(F: impl FnOnce() -> R) -> R {

	WITH_OPTIONS.with(|w| w.set(true));
	let r = F();
	WITH_OPTIONS.with(|w| w.set(false));
	r

}

#[cfg(not(windows))]
pub(crate) fn shift_down() -> bool {
	WITH_OPTIONS.with(|w| w.get())
}

impl FolderView {
	fn show_shell_fluent_menu(&mut self, Background: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Location::Shell { parsing: Parsing, .. } = self.location().clone() else { return };
		let mut Sel: Vec<u32> = self.selected.iter().copied().collect();
		Sel.sort_unstable();
		let Items: Vec<PathBuf> = if Background { Vec::new() } else { Sel.iter().filter_map(|&I| self.shell_items.get(I as usize)).map(|c| PathBuf::from(&c.parsing)).collect() };
		let Background = Items.is_empty();
		let Me = Cx.entity().downgrade();
		let mut menu = Menu::default();
		if !Background {
			menu.quick.push(Quick::new(L::Copy, t!("Kopyala  (Ctrl+C)"), true, act(&Me, |v, w, Cx| v.copy_to_clipboard(Transfer::Copy, w, Cx))));
			menu.items.push(Item::Sub { hint: None, mnemonic: None, label: t!("Diğer seçenekleri göster").into(), icon: icon(L::Ellipsis), items: Sub::Pending { key: "more", fallback: None }, click: None });
		} else {
			let Mp = Cx.global::<crate::settings::Settings>().menu.clone();
			menu.items.push(Item::sub(t!("Sayfa düzeni"), icon(L::LayoutGrid), layout_items(&Me, self.view_mode, self.grid_style, Cx)));
			let mut SortMenu = sort_items(&Me, self.sort, self.sort_offers(Cx), self.property_sort_items(&Me, Cx));
			if self.can_pin_folder_layout(Cx) {
				SortMenu.push(Item::Separator);
				SortMenu.push(
					Item::action(t!("Bu klasörün düzenini koru"), icon(L::Pin), act(&Me, |v, _, Cx| v.toggle_pin_folder_layout(Cx)))
						.checked(self.is_folder_layout_pinned(Cx)),
				);
			}
			menu.items.push(Item::sub(t!("Sırala"), icon(L::ArrowUpDown), SortMenu));
			let mut GroupMenu = group_items(&Me, self.group, self.items_have_paths());
			GroupMenu.extend(self.property_group_items(&Me, Cx));
			if self.can_pin_folder_layout(Cx) {
				GroupMenu.push(Item::Separator);
				GroupMenu.push(
					Item::action(t!("Bu klasörün düzenini koru"), icon(L::Pin), act(&Me, |v, _, Cx| v.toggle_pin_folder_layout(Cx)))
						.checked(self.is_folder_layout_pinned(Cx)),
				);
			}
			menu.items.push(Item::sub(t!("Gruplandır"), icon(L::ListTree), GroupMenu));
			if Mp.refresh {
				menu.items.push(Item::action(t!("Yenile"), icon(L::RotateCw), act(&Me, |v, _, Cx| v.refresh(Cx))).hint(crate::keymap_editor::menu_keys("Ctrl+R", Cx)));
			}
			if Mp.select {
				menu.items.push(Item::sub(t!("Seç"), icon(L::SquareCheck), select_items(&Me, !self.selected.is_empty(), self.is_compared(), Cx)));
			}
			if Mp.show_hidden {
				menu.items.push(
					Item::action(t!("Gizli öğeleri göster"), icon(L::Eye), act(&Me, |v, _, Cx| v.toggle_hidden(Cx)))
						.checked(self.filter.show_hidden)
						.hint(crate::keymap_editor::menu_keys("Ctrl+H", Cx)),
				);
			}
			menu.items.push(Item::Separator);
			menu.items.push(Item::Sub { hint: None, mnemonic: None, label: t!("Diğer seçenekleri göster").into(), icon: icon(L::Ellipsis), items: Sub::Pending { key: "more", fallback: None }, click: None });
			own_access_keys(&mut menu.items);
		}
		let MenuView = if Background {
			fluent_menu::show_context_holding(menu, Window.mouse_position(), "more", Window, Cx)
		} else {
			fluent_menu::show_context(menu, Window.mouse_position(), Window, Cx)
		};
		let Target = match Items.as_slice() {
			[] => ShellTarget::Background(PathBuf::from(&Parsing)),
			[One] => ShellTarget::One(One.clone()),
			_ => ShellTarget::Items(Items),
		};
		let (Tx, Rx) = oneshot::channel();
		fw_win::sta::run_menu(move |Owner| {
			let _ = Tx.send(fw_win::ctxmenu::build(Owner, &Target, false).map_err(|E| format!("{E:#}")));
		});
		let MenuWeak = MenuView.downgrade();
		Cx.spawn(async move |_, Cx| {
			let Result = Rx.await.unwrap_or_else(|_| Err("cancelled".into()));
			let _ = Cx.update(|Cx| {
				let More = match Result {
					Ok((Session, Shell)) => Pending::Ready(Rc::new(to_items(&Me, Session, &tidy(Shell), Cx))),
					Err(E) => {
						log::info!("shell folder menu: {E}");
						Pending::Failed
					}
				};
				if let Some(M) = MenuWeak.upgrade() {
					M.update(Cx, |M, Cx| {
						M.set_pending("more", More, Cx);
						M.inline_pending("more", Cx);
					});
				}
			});
		})
		.detach();

	}
}

fn wallpaper_file(P: &std::path::Path) -> Option<std::path::PathBuf> {

	if P.exists() || crate::archive_view::split(P).is_none() {
		return Some(P.to_path_buf());
	}
	let Extracted = crate::archive_view::real_copy(P)?;
	let Dir = crate::settings::app_dir()?.join("wallpapers");
	std::fs::create_dir_all(&Dir).ok()?;
	let To = Dir.join(P.file_name()?);
	std::fs::copy(&Extracted, &To).ok()?;
	Some(To)

}

#[cfg(test)]
mod new_menu_tests {
	#[test]
	fn the_new_menu_lists_kinds_of_file_by_name() {

		use super::new_menu_order;
		let Shell = ["Bit eşlem resmi", "CorelDRAW 2026 Graphic", "Google Docs", "Sıkıştırılmış Klasör", "akıllı not"];
		let Order = new_menu_order(&Shell, "Metin belgesi");
		let Names: Vec<&str> = Order.iter().map(|O| O.map_or("Metin belgesi", |I| Shell[I])).collect();
		assert_eq!(Names, ["akıllı not", "Bit eşlem resmi", "CorelDRAW 2026 Graphic", "Google Docs", "Metin belgesi", "Sıkıştırılmış Klasör"]);
		assert_eq!(new_menu_order(&[], "Text document"), [None], "no templates: ours alone");

	}
}

pub const MORE_KEYS: [&str; 9] = ["undo", "redo", "selectall", "selectnone", "invertsel", "selectsame", "props", "settings", MORE_EXIT];
pub const MORE_EXIT: &str = "more-exit";
pub const MORE_HIDE_PREFIX: &str = "more:";

pub fn more_left_out(St: &crate::settings::Settings, Key: &str) -> bool {

	if St.toolbar_hidden.iter().any(|h| h.strip_prefix(MORE_HIDE_PREFIX) == Some(Key)) {
		return true;
	}
	match Key {
		MORE_EXIT => St.toolbar_hidden.iter().any(|h| h == Key),
		"props" => St.show_toolbar && !St.toolbar_hidden.iter().any(|h| h == Key),
		_ => St.show_toolbar && St.toolbar_extra.iter().any(|h| h == Key),
	}

}

pub(crate) fn pair_fits(Left: &str, Right: &str) -> bool {

	let Width = |s: &str| s.chars().map(|c| if (c as u32) >= 0x1100 && !c.is_ascii() && c.len_utf8() >= 3 { 2 } else { 1 }).sum::<usize>();
	Width(Left) <= 11 && Width(Right) <= 11

}

#[cfg(test)]
pub fn more_is_empty(St: &crate::settings::Settings) -> bool {
	MORE_KEYS.iter().all(|K| more_left_out(St, K))
}

pub fn more_all_disabled(St: &crate::settings::Settings, CanUndo: bool, CanRedo: bool, AnySelected: bool) -> bool {
	MORE_KEYS.iter().filter(|K| !more_left_out(St, K)).all(|&K| match K {
		"undo" => !CanUndo,
		"redo" => !CanRedo,
		"selectnone" | "selectsame" => !AnySelected,
		_ => false,
	})
}

#[cfg(test)]
mod more_tests {
	use super::{MORE_EXIT, more_is_empty, more_left_out};

	#[test]
	fn the_more_button_goes_when_all_it_holds_is_unavailable() {

		let mut s = crate::settings::Settings::default();
		assert!(!super::more_all_disabled(&s, false, false, false), "Settings and the rest are always there");
		for K in ["selectall", "invertsel", "settings"] {
			s.toolbar_extra.push(K.into());
		}
		s.toolbar_hidden.push(MORE_EXIT.into());
		assert!(super::more_all_disabled(&s, false, false, false), "nothing to undo or redo, nothing selected");
		assert!(!super::more_all_disabled(&s, true, false, false), "something to undo");
		assert!(!super::more_all_disabled(&s, false, false, true), "something to deselect");

	}

	#[test]
	fn the_more_menu_is_empty_only_when_everything_is_elsewhere() {

		let mut s = crate::settings::Settings::default();
		assert!(!more_is_empty(&s));
		assert!(!more_left_out(&s, MORE_EXIT), "Exit is there unless turned off");
		s.toolbar_hidden.push(MORE_EXIT.into());
		assert!(more_left_out(&s, MORE_EXIT));
		for K in ["undo", "redo", "selectall", "selectnone", "invertsel", "selectsame", "settings"] {
			s.toolbar_extra.push(K.into());
		}
		s.toolbar_hidden.retain(|h| h != "props");
		assert!(more_is_empty(&s), "every command on the bar and Exit off");
		s.show_toolbar = false;
		assert!(!more_is_empty(&s), "with the bar hidden the menu has them all");

	}

	#[test]
	fn a_command_hidden_from_more_is_left_out_even_off_the_bar() {

		let mut s = crate::settings::Settings::default();
		assert!(!more_left_out(&s, "selectnone"), "off the bar: in More, as before");
		s.toolbar_hidden.push(format!("{}selectnone", super::MORE_HIDE_PREFIX));
		assert!(more_left_out(&s, "selectnone"));
		assert!(!more_left_out(&s, "selectall"), "only the one named");
		s.show_toolbar = false;
		assert!(more_left_out(&s, "selectnone"), "with the bar hidden too");

	}

	#[test]
	fn packaged_twins_inherit_classic_mnemonic_when_missing() {

		use super::{Item, MenuIcon, inherit_twin_mnemonics};
		let mut packaged = vec![
			Item::action("Edit with Notepad++", MenuIcon::None, |_, _| {}),
			Item::sub("NanaZip", MenuIcon::None, vec![]).mnemonic(Some('n')),
		];
		let Classic = vec![
			Item::action("Edit with Notepad++", MenuIcon::None, |_, _| {}).mnemonic(Some('e')),
			Item::sub("NanaZip", MenuIcon::None, vec![]).mnemonic(Some('z')),
		];
		inherit_twin_mnemonics(&mut packaged, &Classic);
		assert_eq!(packaged[0].mnemonic_char(), Some('e'));
		assert_eq!(packaged[1].mnemonic_char(), Some('n'), "existing mnemonic is kept");

	}
}

#[cfg(test)]
mod access_key_tests {
	use super::own_access_keys;
	use crate::fluent_menu::{Item, MenuIcon};

	#[test]
	fn our_rows_get_explorers_letters_and_windows_ones_stay() {

		let mut Items = vec![
			Item::action(crate::t!("Aç"), MenuIcon::None, |_, _| {}),
			Item::sub(crate::t!("Yeni"), MenuIcon::None, vec![]),
			Item::action(format!("{}: Silme", crate::t!("Geri al")), MenuIcon::None, |_, _| {}),
			Item::action(crate::t!("Özellikler"), MenuIcon::None, |_, _| {}).mnemonic(Some('x')),
			Item::action("Edit with Notepad++", MenuIcon::None, |_, _| {}),
		];
		own_access_keys(&mut Items);
		let Keys: Vec<Option<char>> = Items.iter().map(|I| I.mnemonic_char()).collect();
		assert_eq!(Keys, [Some('o'), Some('w'), Some('u'), Some('x'), None]);

	}
}

#[cfg(test)]
mod pair_tests {
	#[test]
	fn rotate_left_and_right_share_a_row_only_when_their_names_are_short() {

		assert!(super::pair_fits("Sola döndür", "Sağa döndür"), "Turkish fits");
		assert!(super::pair_fits("向左旋转", "向右旋转"), "Chinese fits");
		assert!(!super::pair_fits("Obróć w lewo", "Obróć w prawo"), "Polish goes on two rows");
		assert!(!super::pair_fits("Rotate left", "Rotate right"), "a 12-character name too");
		assert!(!super::pair_fits("左に回転させる操作です", "右"), "wide characters count double");

	}
}

#[cfg(test)]
mod pin_tests {
	use super::pin_kind;
	use std::path::PathBuf;

	#[test]
	fn a_folder_or_a_single_shortcut_can_be_pinned() {

		let P = |s: &str| vec![PathBuf::from(s)];
		assert_eq!(pin_kind(&P(r"C:\Users\me\Music"), true), Some(false));
		assert_eq!(pin_kind(&P(r"C:\Users\me\Desktop\Projects.lnk"), false), Some(true));
		assert_eq!(pin_kind(&P(r"C:\Users\me\Desktop\Projects.LNK"), false), Some(true));
		assert_eq!(pin_kind(&P(r"C:\Users\me\Desktop\notes.txt"), false), None);
		assert_eq!(pin_kind(&[PathBuf::from("a.lnk"), PathBuf::from("b.lnk")], false), None);

	}
}

#[cfg(test)]
mod move_to_tests {
	use super::{MOVE_TO_MAX, move_targets};
	use std::path::PathBuf;

	#[test]
	fn folders_in_name_order_without_the_selected_ones() {

		let Shown = ["photos 10", "Archive", "photos 2", "Work", "beta"];
		let Selected = [PathBuf::from(r"C:\x\work"), PathBuf::from(r"C:\x\notes.txt")];
		assert_eq!(move_targets(Shown.into_iter(), &Selected), ["Archive", "beta", "photos 2", "photos 10"]);

	}

	#[test]
	fn no_folders_no_rows() {
		assert!(move_targets(std::iter::empty(), &[PathBuf::from(r"C:\x\a.txt")]).is_empty());
	}

	#[test]
	fn a_huge_folder_lists_its_first_folders_by_name() {

		let Names: Vec<String> = (0..MOVE_TO_MAX + 50).rev().map(|I| format!("dir {I}")).collect();
		let Got = move_targets(Names.iter().map(String::as_str), &[]);
		assert_eq!(Got.len(), MOVE_TO_MAX);
		assert_eq!(Got.first().map(String::as_str), Some("dir 0"));
		assert_eq!(Got.last(), Some(&format!("dir {}", MOVE_TO_MAX - 1)));

	}
}

#[cfg(test)]
mod first_wait_tests {
	use super::{ready_first, MenuFirst, SHELL_WAIT_STEP, SHELL_WAIT_STEPS};
	use futures::channel::oneshot;

	#[test]
	fn the_shell_answer_taken_out_is_handed_on() {

		let mut Rx = ready_first((Err("none".into()), Vec::new()));
		let Got = Rx.try_recv().expect("open").expect("sent");
		assert!(Got.0.is_err());
		let mut Again = ready_first(Got);
		assert!(matches!(Again.try_recv(), Ok(Some(_))));
		let (Tx, mut Waiting) = oneshot::channel::<MenuFirst>();
		assert!(matches!(Waiting.try_recv(), Ok(None)));
		drop(Tx);
		assert!(Waiting.try_recv().is_err());

	}

	#[test]
	fn the_row_shows_at_once_where_its_kind_had_items() {

		use super::{hold_more, more_kind, remember_more};
		let kind = more_kind(false, &["C:\\a\\b.Issue5948".into()]);
		assert_eq!(kind, "issue5948");
		assert!(hold_more(false, &kind), "nothing known yet");
		remember_more(kind.clone(), true);
		assert!(!hold_more(false, &kind));
		assert!(hold_more(true, &kind), "the items are listed in the menu itself: no row");
		remember_more(kind.clone(), false);
		assert!(hold_more(false, &kind), "nothing the last time");

	}

	#[test]
	fn the_wait_is_bounded() {

		assert!(SHELL_WAIT_STEPS >= 10);
		assert!(SHELL_WAIT_STEP * SHELL_WAIT_STEPS <= std::time::Duration::from_millis(150));

	}
}

#[cfg(test)]
mod shell_group_menu_tests {
	#[test]
	fn inalterm_gets_a_row_of_its_own_only_when_it_is_not_the_terminal() {

		assert!(super::inalterm_row_wanted(true, false));
		assert!(!super::inalterm_row_wanted(true, true));
		assert!(!super::inalterm_row_wanted(false, false));

	}

	#[test]
	fn several_items_at_a_root_get_a_real_archive_name() {

		let Items = [std::path::PathBuf::from("/1"), std::path::PathBuf::from("/2.txt")];
		let (Dir, Stem) = super::archive_stem(&Items).unwrap();
		assert_eq!(Dir, std::path::PathBuf::from("/"));
		assert!(!Stem.is_empty() && !Stem.contains(['\\', '/', ':']), "{Stem}");
		let Items = [std::path::PathBuf::from("/x/1"), std::path::PathBuf::from("/x/2.txt")];
		assert_eq!(super::archive_stem(&Items).unwrap().1, "x");

	}

	use super::group_keys;
	use crate::folder_view::GroupBy;

	#[test]
	fn group_menu_hides_path_only_keys_without_paths() {

		let Shell = group_keys(GroupBy::None, false);
		assert!(Shell.contains(&GroupBy::Modified));
		assert!(Shell.contains(&GroupBy::Created));
		assert!(!Shell.contains(&GroupBy::Tag));
		assert!(!Shell.contains(&GroupBy::Folder));

		let Local = group_keys(GroupBy::None, true);
		assert!(Local.contains(&GroupBy::Tag));
		assert!(Local.contains(&GroupBy::Folder));

		assert!(group_keys(GroupBy::Tag, false).contains(&GroupBy::Tag));
		assert!(!group_keys(GroupBy::Tag, false).contains(&GroupBy::Folder));
		assert!(group_keys(GroupBy::Folder, false).contains(&GroupBy::Folder));

	}
}
