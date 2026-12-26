use std::path::PathBuf;
use std::time::Instant;

use futures::channel::oneshot;
use fw_ui::input::{InputEvent, InputState};
use gpui::*;
use fw_core::Location;
use fw_core::desktop::items::{ItemId, Origin};
use fw_core::desktop::store::{SortName, SortPref};
use fw_win::fileops::{self, Transfer};

use super::drop::Accepts;
use super::links::Style;
use super::menupoint::Via;
use super::policy::{self, Refusal};
use super::rename_check::{self, Check, Problem};
use super::view::{DesktopView, Msg, Near, Renaming};
use super::{names, source};
use crate::t;

impl DesktopView {
	pub(super) fn selection_ids(&self) -> Vec<ItemId> {
		self.sel.selected.iter().cloned().collect()
	}

	pub(super) fn path_of(&self, Id: &ItemId) -> Option<PathBuf> {

		let It = self.item(Id)?;
		Some(self.backend.as_ref()?.dir_of(It.origin)?.join(&It.name))

	}

	pub(super) fn paths_of(&self, Ids: &[ItemId]) -> Vec<PathBuf> {
		Ids.iter().filter_map(|I| self.path_of(I)).collect()
	}

	fn public_dir(&self) -> Option<PathBuf> {
		self.backend.as_ref().and_then(|B| B.dir_of(Origin::Public))
	}

	pub(super) fn under_public(&self, Paths: &[PathBuf]) -> bool {

		let Some(Public) = self.public_dir() else { return false };
		Paths.iter().any(|P| policy::is_under(P, &Public))

	}

	pub(super) fn drop_target_folder(&self, Target: &ItemId, Sources: &[PathBuf], Ctrl: bool, Shift: bool) -> Option<(PathBuf, Result<Transfer, Refusal>)> {

		let Dest = self.path_of(Target)?;
		let Default = crate::ops::drop_transfer(Sources, &Dest, Ctrl, Shift);
		let DestPublic = self.public_dir().is_some_and(|P| policy::is_under(&Dest, &P));
		let Verdict = policy::into_folder(self.read_only(), self.under_public(Sources), DestPublic, Default);
		Some((Dest, Verdict))

	}

	pub(super) fn say(&mut self, Text: &str, Cx: &mut Context<Self>) {

		self.notice = Some(Text.to_string());
		Cx.notify();

	}

	pub(super) fn refuse(&mut self, Why: Refusal, Cx: &mut Context<Self>) {

		let Text = match Why {
			Refusal::ReadOnly => t!("Bu işlem salt okunur önizlemede kapalı"),
			Refusal::NotYours => t!("Ortak masaüstü ve sistem öğeleri burada değiştirilmez"),
			Refusal::RealBin => t!("Deneme masaüstünde gerçek Geri Dönüşüm Kutusu boşaltılmaz"),
		};
		self.say(Text, Cx);

	}

	fn may_change(&mut self, Ids: &[ItemId], Cx: &mut Context<Self>) -> bool {

		let Origins: Vec<Origin> = Ids.iter().map(|I| self.item(I).map_or(Origin::Public, |It| It.origin)).collect();
		match policy::change_items(self.read_only(), &Origins) {
			Ok(()) => true,
			Err(Why) => {
				self.refuse(Why, Cx);
				false
			}
		}

	}

	pub(super) fn open_item(&mut self, Id: &ItemId, Cx: &mut Context<Self>) {

		let Some(It) = self.item(Id).cloned() else { return };
		match It.origin {
			Origin::Virtual(K) => self.open_virtual(K, Cx),
			_ => {
				let Some(Path) = self.path_of(Id) else { return };
				if It.is_dir {
					Cx.defer(move |Cx| super::open::open_location(None, Location::Path(Path), Cx));
				} else {
					crate::folder_view::open_file_or_link(Path, Cx, |Loc, Cx| super::open::open_location(None, Loc, Cx));
				}
			}
		}

	}

	pub(super) fn open_selection(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Ids = self.selection_ids();
		match (self.sel.cursor.clone(), Ids.len()) {
			(Some(C), 0 | 1) => self.open_item(&C, Cx),
			_ => {
				let Dirs = Ids.iter().filter(|I| self.item(I).is_some_and(|It| It.is_dir)).count();
				if !policy::open_plan(Ids.len() - Dirs, Dirs).confirm {
					return self.open_ids(Ids, Cx);
				}
				let Me = Cx.entity().downgrade();
				let What = format!("{} {}", crate::i18n::items(Ids.len()), t!("aynı anda açılacak."));
				crate::prompt::show(
					t!("Öğeler açılsın mı?"),
					Some(What),
					None,
					vec![
						crate::prompt::Button::new(t!("Aç"), crate::prompt::Kind::Primary, move |_, _, Cx| {
							let _ = Me.update(Cx, |v, Cx| v.open_ids(Ids.clone(), Cx));
							Ok(())
						}),
						crate::prompt::Button::cancel(),
					],
					Window,
					Cx,
				);
			}
		}

	}

	fn open_ids(&mut self, Ids: Vec<ItemId>, Cx: &mut Context<Self>) {

		let mut Windows = 0;
		for Id in &Ids {
			if self.item(Id).is_some_and(|It| It.is_dir) {
				Windows += 1;
				if Windows > policy::MAX_FOLDER_WINDOWS {
					continue;
				}
			}
			self.open_item(Id, Cx);
		}
		if Windows > policy::MAX_FOLDER_WINDOWS {
			self.say(t!("Yalnızca ilk 8 klasör açıldı"), Cx);
		}

	}

	pub(super) fn open_desktop_folder(&mut self, Cx: &mut Context<Self>) {
		if let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) {
			Cx.defer(move |Cx| super::open::open_location(None, Location::Path(Dir), Cx));
		}
	}

	pub(super) fn open_file_location(&mut self) {

		let Ids = self.selection_ids();
		let [Id] = Ids.as_slice() else { return };
		let Some(Path) = self.path_of(Id) else { return };
		std::thread::spawn(move || {
			let (Tx, Rx) = std::sync::mpsc::channel();
			fw_win::sta::run(move |_| {
				let _ = Tx.send(fw_win::ctxmenu::open_location(&Path));
			});
			if let Ok(Target) = Rx.recv() {
				crate::dock::actions::run_foldwick(crate::dock::actions::show_in_folder_args(&Target));
			}
		});

	}

	pub(super) fn properties(&mut self, Cx: &mut Context<Self>) {

		let Ids = self.selection_ids();
		if let [Only] = Ids.as_slice()
			&& let Some(Origin::Virtual(K)) = self.item(Only).map(|It| It.origin)
		{
			return self.virtual_properties(K, Cx);
		}
		let Origins: Vec<Origin> = Ids.iter().map(|I| self.item(I).map_or(Origin::Public, |It| It.origin)).collect();
		let Locked = match policy::change_items(self.read_only(), &Origins) {
			Ok(()) => crate::properties_view::Lock::Open,
			Err(policy::Refusal::NotYours) => crate::properties_view::Lock::Shared,
			Err(_) => crate::properties_view::Lock::ReadOnly,
		};
		let mut Paths = self.paths_of(&Ids);
		if Paths.is_empty() {
			Paths.extend(self.backend.as_ref().and_then(|B| B.target_dir()));
		}
		if !Paths.is_empty() {
			crate::properties_view::open_with(Paths, self.images.clone(), Locked, Cx);
		}

	}

	pub(super) fn preview_toggle(&mut self, Cx: &mut Context<Self>) {

		if !Cx.global::<crate::settings::Settings>().directlook_enabled {
			return;
		}
		let Target = self.sel.cursor.clone().and_then(|C| self.path_of(&C));
		if let Some(Path) = Target {
			crate::look::ipc::send(crate::look::ipc::Msg::Toggle(Path), true);
		}

	}

	pub(super) fn copy_selection(&mut self, Kind: Transfer, Cx: &mut Context<Self>) {

		let Ids = self.selection_ids();
		if Ids.is_empty() || (Kind == Transfer::Move && !self.may_change(&Ids, Cx)) {
			return;
		}
		let Paths = self.paths_of(&Ids);
		if Paths.is_empty() {
			return;
		}
		crate::cut_marks::cutting((Kind == Transfer::Move).then_some(Paths.as_slice()));
		Cx.notify();
		fw_win::sta::run_clipboard(move |Owner| match fw_win::clipboard::set_files(Owner, &Paths, Kind) {
			Ok(_) => crate::cut_marks::written(&Paths),
			Err(E) => {
				crate::cut_marks::cutting(None);
				log::warn!("desktop clipboard: {E:#}");
			}
		});

	}

	pub(super) fn copy_paths_as_text(&mut self, Cx: &mut Context<Self>) {

		let Paths = self.paths_of(&self.selection_ids());
		if !Paths.is_empty() {
			Cx.write_to_clipboard(ClipboardItem::new_string(Paths.iter().map(|P| P.display().to_string()).collect::<Vec<_>>().join("\r\n")));
		}

	}

	pub(super) fn paste(&mut self, Via: Via, _window: &mut Window, Cx: &mut Context<Self>) {

		if let Err(Why) = policy::add_to_desktop(self.read_only()) {
			return self.refuse(Why, Cx);
		}
		let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) else { return };
		let At = self.take_menu_point(Via);
		let (Tx, Rx) = oneshot::channel();
		fw_win::sta::run_clipboard(move |Owner| {
			let _ = Tx.send(fw_win::clipboard::get_files(Owner).map_err(|E| log::warn!("desktop paste: {E:#}")).ok().flatten());
		});
		Cx.spawn(async move |This, Cx| {
			let Clip = Rx.await.ok().flatten();
			if Clip.is_none() && !fw_win::vfiles::clipboard_has() {
				let (Ctx, Crx) = oneshot::channel();
				fw_win::sta::run_clipboard(move |Owner| {
					let _ = Ctx.send(fw_win::clipboard::get_content(Owner).map_err(|E| log::warn!("desktop paste: {E:#}")).ok().flatten());
				});
				let Ok(Some(Made)) = Crx.await else { return };
				if matches!(&Made, fw_win::clipboard::Content::Text(t) if t.trim().is_empty()) {
					return;
				}
				let Task = Cx.update(|Cx| crate::ops::write_pasted(Made, Dir, Cx));
				match Task.await {
					Ok(Path) => {
						crate::undo::push(crate::undo::UndoOp::Created { path: Path.clone() });
						let Name = Path.file_name().map(|N| N.to_string_lossy().into_owned());
						let _ = This.update(Cx, |v, Cx| {
							v.want_rename = Name.as_ref().map(|N| (ItemId::user(N), Instant::now()));
							if let (Some(N), Some(At)) = (Name, At) {
								v.near = Some(Near { ids: vec![ItemId::user(&N)], at: At, since: Instant::now() });
							}
							Cx.notify();
						});
					}
					Err(E) => log::warn!("desktop paste as a file: {E:#}"),
				}
				return;
			}
			Cx.update(|Cx| match Clip {
				Some((Paths, Kind)) => {
					let Cut = Paths.clone();
					crate::status_center::transfer_then(Cx, Kind, Paths, Dir, move |Arrived, Cx| {
						if !Arrived.is_empty() {
							crate::cut_marks::pasted(Kind, &Cut);
						}
						select_arrived(&This, Arrived, At, Cx)
					})
				}
				None => crate::status_center::paste_virtual(Cx, Dir, move |Arrived, Cx| select_arrived(&This, Arrived, At, Cx)),
			});
		})
		.detach();

	}

	pub(super) fn take_in(&mut self, Paths: Vec<PathBuf>, At: (i32, i32), _window: &mut Window, Cx: &mut Context<Self>) {

		if let Err(Why) = policy::add_to_desktop(self.read_only()) {
			return self.refuse(Why, Cx);
		}
		let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) else { return };
		let (Ctrl, Shift, Alt) = crate::ops::drop_keys();
		if !Paths.is_empty() && crate::ops::drop_makes_links(Ctrl, Shift, Alt, gpui_platform_windows::dnd_hint::allowed()) {
			return self.make_links(Paths, Dir, Style::Pasted, Some(At), Cx);
		}
		if Paths.is_empty() || fw_win::dnd::is_invalid_drop(&Paths, &Dir) {
			return;
		}
		let Kind = crate::ops::drop_transfer(&Paths, &Dir, Ctrl, Shift);
		let This = Cx.entity().downgrade();
		crate::status_center::transfer_then(Cx, Kind, Paths, Dir, move |Arrived, Cx| select_arrived(&This, Arrived, Some(At), Cx));

	}

	pub(super) fn links_on_desktop(&mut self, Paths: Vec<PathBuf>, At: (i32, i32), Cx: &mut Context<Self>) -> bool {

		let (Ctrl, Shift, Alt) = crate::ops::drop_keys();
		if Paths.is_empty() || !crate::ops::drop_makes_links(Ctrl, Shift, Alt, gpui_platform_windows::dnd_hint::allowed()) {
			return false;
		}
		if let Err(Why) = policy::add_to_desktop(self.read_only()) {
			self.refuse(Why, Cx);
			return true;
		}
		let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) else { return false };
		self.make_links(Paths, Dir, Style::Pasted, Some(At), Cx);
		true

	}

	pub(super) fn delete_selection(&mut self, Permanent: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Ids = self.selection_ids();
		if Ids.is_empty() || self.renaming.is_some() {
			return;
		}
		let Origins: Vec<Origin> = Ids.iter().map(|I| self.item(I).map_or(Origin::Virtual(fw_core::desktop::virtuals::VirtualKind::ThisPc), |It| It.origin)).collect();
		match policy::delete_items(self.read_only(), self.is_scratch(), &Origins) {
			Err(Why) => self.refuse(Why, Cx),
			Ok(false) => {
				let Paths = self.paths_of(&Ids);
				self.delete_paths(Paths, Permanent, Window, Cx);
			}
			Ok(true) => {
				let (Shared, Own): (Vec<PathBuf>, Vec<PathBuf>) = self.paths_of(&Ids).into_iter().partition(|P| self.under_public(std::slice::from_ref(P)));
				self.delete_shared(Shared, Own, Permanent, Window, Cx);
			}
		}

	}

	fn delete_shared(&mut self, Shared: Vec<PathBuf>, Own: Vec<PathBuf>, Permanent: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if !crate::admin_helper::ON.load(std::sync::atomic::Ordering::Relaxed) {
			return self.ask_shared(Shared, Own, Permanent, Window, Cx);
		}
		self.delete_paths(Own, Permanent, Window, Cx);
		Cx.spawn_in(Window, async move |This, Cx| {
			let Paths = Shared.clone();
			let Out = Cx.background_spawn(async move { crate::admin_helper::delete_shared(&Paths) }).await;
			log::info!("shared desktop: helper delete {Out:?}");
			use crate::admin_helper::SharedDelete;
			match Out {
				SharedDelete::Done | SharedDelete::Declined => {}
				SharedDelete::Failed => {
					let _ = This.update(Cx, |v, Cx| v.say(t!("Ortak masaüstündeki bazı öğeler silinemedi"), Cx));
				}
				SharedDelete::Unavailable => {
					let _ = This.update_in(Cx, |v, Window, Cx| v.ask_shared(Shared, Vec::new(), Permanent, Window, Cx));
				}
			}
		})
		.detach();

	}

	fn ask_shared(&mut self, Shared: Vec<PathBuf>, Own: Vec<PathBuf>, Permanent: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let ToBin = fw_win::engine_guard::shell_present();
		let What = if Shared.len() == 1 { format!("\"{}\"", fw_core::history::display_name(&Shared[0])) } else { crate::i18n::items(Shared.len()) };
		let How = if ToBin {
			t!("Bu bilgisayardaki bütün hesapların masaüstünde. Herkes için Geri Dönüşüm Kutusu'na taşınacak; Windows yönetici izni isteyecek.")
		} else {
			t!("Bu bilgisayardaki bütün hesapların masaüstünde. Herkes için kalıcı olarak silinecek; Windows yönetici izni isteyecek.")
		};
		let Msg = format!("{What}: {How}");
		let This = Cx.entity().downgrade();
		crate::prompt::show(
			t!("Herkes için silinsin mi?"),
			Some(Msg),
			None,
			vec![
				crate::prompt::Button::new(t!("Herkes için sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
					if !Own.is_empty() {
						let Permanent = Permanent || !Cx.global::<crate::settings::Settings>().delete_to_bin;
						crate::status_center::delete(Cx, Own.clone(), Permanent);
					}
					let (Shared, This) = (Shared.clone(), This.clone());
					Cx.spawn(async move |Cx| {
						use fw_win::desktop::shared_delete::Outcome;
						let out = Cx
							.background_spawn(async move {
								if !ToBin {
									return fw_win::desktop::shared_delete::delete_elevated(&Shared);
								}
								match fw_win::fileops::delete(&Shared, false) {
									Ok(true) => Outcome::Done,
									Ok(false) => Outcome::Declined,
									Err(e) => {
										log::warn!("shared desktop: the move to the Recycle Bin failed: {e:#}");
										Outcome::Failed
									}
								}
							})
							.await;
						log::info!("shared desktop: delete {out:?} (to the bin: {ToBin})");
						let text = match out {
							Outcome::Done => return,
							Outcome::Declined => t!("Silinmedi: Windows'un yönetici izni verilmedi"),
							Outcome::Failed => t!("Ortak masaüstündeki bazı öğeler silinemedi"),
						};
						let _ = This.update(Cx, |v, Cx| v.say(text, Cx));
					})
					.detach();
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	fn delete_paths(&mut self, Paths: Vec<PathBuf>, Permanent: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::settings::DeletePref;
		if Paths.is_empty() {
			return;
		}
		if self.under_public(&Paths) {
			self.say(t!("Ortak masaüstü ve sistem öğeleri burada değiştirilmez"), Cx);
			return;
		}
		let Permanent = Permanent || !Cx.global::<crate::settings::Settings>().delete_to_bin;
		let Ask = match Cx.global::<crate::settings::Settings>().confirm_delete {
			DeletePref::Always => true,
			DeletePref::PermanentOnly => Permanent,
			DeletePref::Never => false,
		};
		if !Ask {
			crate::status_center::delete(Cx, Paths, Permanent);
			return;
		}
		let What = if Paths.len() == 1 { format!("\"{}\"", fw_core::history::display_name(&Paths[0])) } else { crate::i18n::items(Paths.len()) };
		let (Title, Msg) = if Permanent {
			(t!("Kalıcı olarak silinsin mi?"), format!("{What} {}", t!("geri alınamayacak şekilde silinecek.")))
		} else {
			(t!("Geri dönüşüm kutusuna taşınsın mı?"), format!("{What} {}", t!("geri dönüşüm kutusuna taşınacak.")))
		};
		crate::prompt::show(
			Title,
			Some(Msg),
			None,
			vec![
				crate::prompt::Button::new(t!("Sil"), if Permanent { crate::prompt::Kind::Danger } else { crate::prompt::Kind::Primary }, move |_, _, Cx| {
					crate::status_center::delete(Cx, Paths.clone(), Permanent);
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	pub(super) fn new_item(&mut self, folder: bool, Via: Via, Cx: &mut Context<Self>) {

		if let Err(Why) = policy::add_to_desktop(self.read_only()) {
			return self.refuse(Why, Cx);
		}
		let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) else { return };
		let Name = if folder { t!("Yeni klasör") } else { t!("Yeni metin belgesi") }.to_string();
		let At = self.take_menu_point(Via);
		let Task = Cx.background_spawn(async move { if folder { fileops::new_folder(&Dir, &Name) } else { fileops::new_text_file(&Dir, &Name) } });
		Cx.spawn(async move |This, Cx| {
			match Task.await {
				Ok(Path) => {
					crate::undo::push(crate::undo::UndoOp::Created { path: Path.clone() });
					let Name = Path.file_name().map(|N| N.to_string_lossy().into_owned());
					let _ = This.update(Cx, |v, Cx| {
						v.want_rename = Name.as_ref().map(|N| (ItemId::user(N), Instant::now()));
						if let (Some(N), Some(At)) = (Name, At) {
							v.near = Some(Near { ids: vec![ItemId::user(&N)], at: At, since: Instant::now() });
						}
						Cx.notify();
					});
				}
				Err(E) => {
					log::warn!("desktop new item: {E:#}");
					let Text = format!("{}: {}", t!("Yeni öğe oluşturulamadı"), crate::shellless::op_failure_text(&E));
					let _ = This.update(Cx, |v, Cx| v.say(&Text, Cx));
				}
			}
		})
		.detach();

	}

	pub(super) fn begin_rename(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.renaming.is_some() {
			return;
		}
		let Id = self.sel.cursor.clone().filter(|C| self.sel.is_selected(C)).or_else(|| self.sel.selected.iter().next().cloned());
		if let Some(Id) = Id {
			self.begin_rename_of(&Id, Window, Cx);
		}

	}

	pub(super) fn begin_rename_of(&mut self, Id: &ItemId, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(It) = self.item(Id).cloned() else { return };
		if !self.may_change(std::slice::from_ref(Id), Cx) {
			return;
		}
		let Shown = Cx.global::<crate::settings::Settings>().show_extensions && !names::extension_never_shown(&It.name);
		let (Text, SelectTo) = rename_check::edit_text(&It.name, It.is_dir, Shown);
		let HiddenExt = rename_check::hidden_extension(&It.name, It.is_dir, Shown);
		let Input = Cx.new(|Cx| crate::text_menu::rename_area(Text, super::label::FOCUSED_LINES, Window, Cx));
		let Sub = Cx.subscribe_in(&Input, Window, |This, _, Ev: &InputEvent, Window, Cx| match Ev {
			InputEvent::PressEnter { .. } => This.commit_rename(Window, Cx),
			InputEvent::Blur if !crate::fluent_menu::is_open(Cx) => This.commit_rename(Window, Cx),
			_ => {}
		});
		Input.update(Cx, |S, Cx| {
			S.focus(Window, Cx);
			S.set_selected_range(0..SelectTo, Cx);
		});
		Cx.on_next_frame(Window, |This, Window, Cx| {
			if let Some(R) = &This.renaming {
				R.input.update(Cx, |S, Cx| S.focus(Window, Cx));
			}
		});
		self.renaming = Some(Renaming { id: Id.clone(), input: Input, old: It.name, is_dir: It.is_dir, hidden_ext: HiddenExt });
		self.rename_sub = Some(Sub);
		Cx.notify();

	}

	pub(super) fn cancel_rename(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.renaming = None;
		self.rename_sub = None;
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	pub(super) fn commit_rename(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(R) = self.renaming.take() else { return };
		self.rename_sub = None;
		Window.focus(&self.focus, Cx);
		let Typed = R.input.read(Cx).value().to_string();
		let Siblings: Vec<String> = self.items.iter().filter(|I| I.origin == Origin::User && I.id != R.id).map(|I| I.name.clone()).collect();
		let Refs: Vec<&str> = Siblings.iter().map(String::as_str).collect();
		match rename_check::check(&R.old, &Typed, R.hidden_ext.as_deref(), &Refs) {
			Check::Unchanged => {}
			Check::Refuse(problem) => {
				let Why = match problem {
					Problem::Empty => return Cx.notify(),
					Problem::Characters => t!("Dosya adı şu karakterleri içeremez: \\ / : * ? \" < > | ve nokta ile bitemez."),
					Problem::Reserved => t!("Bu ad Windows tarafından ayrılmıştır; başka bir ad deneyin."),
					Problem::TooLong => t!("Ad çok uzun (en çok 255 karakter)."),
					Problem::Taken => t!("Bu adda bir öğe zaten var. Başka bir ad deneyin."),
				};
				crate::prompt::notice(t!("Yeniden adlandır"), format!("{}\n\n{Why}", Typed.trim()), Window, Cx);
			}
			Check::Rename(NewName) => self.do_rename(R, NewName, Window, Cx),
		}
		Cx.notify();

	}

	fn do_rename(&mut self, R: Renaming, NewName: String, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Dir) = self.backend.as_ref().and_then(|B| B.dir_of(Origin::User)) else { return };
		let Warn = Cx.global::<crate::settings::Settings>().warn_extension_change && rename_check::changes_extension(&R.old, &NewName, R.is_dir);
		let Confirm = if Warn {
			let Msg = t!("Dosya adı uzantısını değiştirirseniz dosya kullanılamaz hale gelebilir. Değiştirmek istediğinizden emin misiniz?").to_string();
			Some(crate::prompt::ask(t!("Dosya adı uzantısı"), Msg, Window, Cx))
		} else {
			None
		};
		let (From, To) = (Dir.join(&R.old), Dir.join(&NewName));
		let (OldId, NewId) = (ItemId::user(&R.old), ItemId::user(&NewName));
		Cx.spawn(async move |This, Cx| {
			if let Some(Rx) = Confirm
				&& !Rx.await.unwrap_or(false)
			{
				return;
			}
			let (F2, N2) = (From.clone(), NewName.clone());
			let (Tx, Rx) = oneshot::channel::<anyhow::Result<bool>>();
			let Spawned = std::thread::Builder::new().name("fw-op-rename".into()).spawn(move || {
				let _ = Tx.send(fileops::rename(&F2, &N2));
			});
			if Spawned.is_err() {
				return;
			}
			match Rx.await.unwrap_or(Ok(false)) {
				Ok(true) => {
					crate::undo::push(crate::undo::UndoOp::Renamed { from: From.clone(), to: To.clone() });
					Cx.update(|Cx| crate::tags::update(Cx, |T| T.moved(&From, &To)));
					let _ = This.update(Cx, |v, Cx| {
						v.store.edit().rename(&OldId, &NewId);
						v.sel.renamed(&OldId, &NewId);
						Cx.notify();
					});
				}
				Ok(false) => {}
				Err(E) => {
					log::warn!("desktop rename: {E:#}");
					let Text = format!("{}: {E:#}", t!("Yeniden adlandırılamadı"));
					let _ = This.update(Cx, |v, Cx| v.say(&Text, Cx));
				}
			}
		})
		.detach();

	}

	pub(super) fn rename_from_menu(&mut self, Cx: &mut Context<Self>) {

		self.want_rename = self.sel.cursor.clone().map(|C| (C, Instant::now()));
		Cx.notify();

	}

	pub(super) fn move_icons(&mut self, Ids: &[ItemId], Delta: (i32, i32), Cx: &mut Context<Self>) {

		let Some(B) = self.backend.clone() else { return };
		let From: Vec<(ItemId, usize, fw_core::desktop::geom::Rect)> = Ids.iter().filter_map(|I| self.cell_rect_on(I).map(|(Mon, R)| (I.clone(), Mon, R))).collect();
		let CrossMonitor = From.iter().any(|(_, Mon, _)| *Mon != B.canvas);
		if From.is_empty() || (Delta == (0, 0) && !CrossMonitor) {
			return;
		}
		if self.store.get().auto_arrange {
			self.say(t!("Otomatik düzenleme açıkken simgeler taşınamaz"), Cx);
			return;
		}
		self.touch_layout();
		for (Id, _, _) in &From {
			self.resolved.placed.remove(Id);
		}
		for (Id, _, R) in &From {
			self.store.edit().drop_item(&B.specs, &mut self.resolved, Id, B.canvas, R.left + Delta.0, R.top + Delta.1);
		}
		self.rebuild_placed();
		self.schedule_save(Cx);
		if CrossMonitor {
			self.refresh_peers(Cx);
		}
		Cx.notify();

	}

	pub(super) fn hand_to(&mut self, Target: &ItemId, Accepts: Accepts, Sources: Vec<PathBuf>, Window: &mut Window, Cx: &mut Context<Self>) {

		if Sources.is_empty() {
			return;
		}
		match Accepts {
			Accepts::Folder => {
				let (Ctrl, Shift, Alt) = crate::ops::drop_keys();
				let Some((Dest, Verdict)) = self.drop_target_folder(Target, &Sources, Ctrl, Shift) else { return };
				if crate::ops::drop_makes_links(Ctrl, Shift, Alt, gpui_platform_windows::dnd_hint::allowed()) {
					if fw_win::dnd::is_invalid_drop_as(&Sources, &Dest, Transfer::Copy) {
						return;
					}
					let DestPublic = self.public_dir().is_some_and(|P| policy::is_under(&Dest, &P));
					match policy::links_into_folder(self.read_only(), DestPublic) {
						Ok(()) => {
							Cx.background_spawn(async move { crate::ops::make_shortcuts(&Sources, &Dest) }).detach();
						}
						Err(Why) => self.refuse(Why, Cx),
					}
					return;
				}
				if fw_win::dnd::is_invalid_drop(&Sources, &Dest) {
					return;
				}
				match Verdict {
					Ok(Kind) => crate::status_center::transfer(Cx, Kind, Sources, Dest),
					Err(Why) => self.refuse(Why, Cx),
				}
			}
			Accepts::RecycleBin => {
				let Public = self.public_dir();
				let Origins: Vec<Origin> = Sources.iter().map(|P| policy::origin_of_path(P, Public.as_deref())).collect();
				match policy::delete_items(self.read_only(), self.is_scratch(), &Origins) {
					Err(Why) => self.refuse(Why, Cx),
					Ok(false) => self.delete_paths(Sources, false, Window, Cx),
					Ok(true) => {
						let (Shared, Own): (Vec<PathBuf>, Vec<PathBuf>) = Sources.into_iter().partition(|P| self.under_public(std::slice::from_ref(P)));
						self.delete_shared(Shared, Own, false, Window, Cx);
					}
				}
			}
			Accepts::Program => {
				if let Some(Program) = self.path_of(Target) {
					let (Ctrl, Shift, Alt) = crate::ops::drop_keys();
					let Links = crate::ops::drop_makes_links(Ctrl, Shift, Alt, gpui_platform_windows::dnd_hint::allowed());
					let Rules = FolderRules { read_only: self.read_only(), public_dir: self.public_dir(), sources_public: self.under_public(&Sources), ctrl: Ctrl, shift: Shift, links: Links };
					give_to_program(Program, Sources, Rules, Cx);
				}
			}
			Accepts::Nothing => {}
		}

	}

	pub(super) fn step_icon_size(&mut self, Larger: bool, Cx: &mut Context<Self>) {

		let Now = self.store.get().icon_size_step();
		let Next = if Larger { Now.larger() } else { Now.smaller() };
		if Next != Now {
			self.set_icon_size(Next, Cx);
		}

	}

	pub(super) fn set_icon_size(&mut self, size: fw_core::desktop::grid::IconSize, Cx: &mut Context<Self>) {

		self.touch_layout();
		self.store.edit().set_icon_size(size);
		self.recompute(Cx);
		self.refresh_peers(Cx);

	}

	pub(super) fn set_room(&mut self, Room: fw_core::desktop::grid::Room, Cx: &mut Context<Self>) {

		self.touch_layout();
		self.store.edit().set_room(Room);
		self.recompute(Cx);
		self.refresh_peers(Cx);

	}

	pub(super) fn set_align(&mut self, On: bool, Cx: &mut Context<Self>) {

		self.touch_layout();
		self.store.edit().set_align_to_grid(On);
		self.recompute(Cx);
		self.refresh_peers(Cx);

	}

	pub(super) fn sort_by(&mut self, Key: SortName, Descending: bool, Cx: &mut Context<Self>) {

		let Some(B) = self.backend.clone() else { return };
		self.touch_layout();
		let Pref = SortPref { key: Key, descending: Descending };
		self.store.edit().set_sort(Pref);
		if self.store.get().auto_arrange {
			self.recompute(Cx);
			self.refresh_peers(Cx);
			return;
		}
		let mut Items = B.items.items();
		fw_core::desktop::items::sort_items(&mut Items, Key.key(), Pref.dir());
		let Shown: Vec<ItemId> = Items.iter().map(|I| I.id.clone()).collect();
		let Model = B.items.listing();
		self.store.edit().set_auto_arrange(true);
		let Resolved = self.store.edit().resolve(&B.specs, fw_core::desktop::layout::Listing { shown: &Shown, kept: &Model.kept, complete: Model.complete }, chrono::Utc::now().timestamp_millis());
		self.store.edit().freeze(&B.specs, &Resolved);
		self.recompute(Cx);
		self.refresh_peers(Cx);

	}

	pub(super) fn refresh(&mut self, Cx: &mut Context<Self>) {

		let Some(B) = self.backend.clone() else { return };
		let Tx = self.tx.clone();
		std::thread::spawn(move || {
			B.items.rescan();
			B.items.refresh_virtuals();
			let _ = Tx.unbounded_send(Msg::Wallpaper { wp: Box::new(source::read_wallpaper(&B.infos)), force: true });
			let _ = Tx.unbounded_send(Msg::Changed(Vec::new()));
		});
		Cx.notify();

	}
}

fn select_arrived(This: &WeakEntity<DesktopView>, Arrived: Vec<PathBuf>, At: Option<(i32, i32)>, Cx: &mut App) {

	let Ids: Vec<ItemId> = Arrived.iter().filter_map(|P| P.file_name()).map(|N| ItemId::user(&N.to_string_lossy())).collect();
	let _ = This.update(Cx, |v, Cx| v.arrive(Ids, At, Cx));

}

struct FolderRules {
	read_only: bool,
	public_dir: Option<PathBuf>,
	sources_public: bool,
	ctrl: bool,
	shift: bool,
	links: bool,
}

fn give_to_program(Program: PathBuf, Files: Vec<PathBuf>, Rules: FolderRules, Cx: &mut Context<DesktopView>) {

	enum Outcome {
		Started,
		IntoFolder(PathBuf),
		Unsafe(String),
		Failed(String),
	}
	let FilesForFolder = Files.clone();
	let (Tx, Rx) = oneshot::channel::<Outcome>();
	let Job = move || {
		use std::os::windows::process::CommandExt;
		let IsLink = Program.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk"));
		let (Exe, Extra, Cwd) = if IsLink {
			let Link = Program.clone();
			match fw_win::sta::call(std::time::Duration::from_secs(5), move || fw_win::shortcut::resolve(&Link).map_err(|E| format!("{E:#}"))) {
				Some(Ok(Info)) if Info.target.is_dir() => return Outcome::IntoFolder(Info.target),
				Some(Ok(Info)) if !Info.target.as_os_str().is_empty() => (Info.target, Info.args, Info.working_dir),
				Some(Ok(_)) => return Outcome::Failed("the shortcut does not point at a program".into()),
				Some(Err(E)) => return Outcome::Failed(E),
				None => return Outcome::Failed("the shell did not answer".into()),
			}
		} else {
			let Cwd = Program.parent().map(PathBuf::from).unwrap_or_default();
			(Program, String::new(), Cwd)
		};
		if let Err(E) = fw_win::dock::launch::only_names(&Exe, &Extra, &Files) {
			return Outcome::Unsafe(format!("{E:#}"));
		}
		let mut Cmd = std::process::Command::new(&Exe);
		if !Extra.trim().is_empty() {
			Cmd.raw_arg(Extra);
		}
		Cmd.args(&Files);
		fw_win::stdhandles::drop_null_std_handles();
		if Cwd.is_dir() {
			Cmd.current_dir(Cwd);
		}
		match Cmd.spawn() {
			Ok(_) => Outcome::Started,
			Err(E) => Outcome::Failed(E.to_string()),
		}
	};
	if std::thread::Builder::new().name("fw-op-hand-to-program".into()).spawn(move || {
		let _ = Tx.send(Job());
	})
	.is_err()
	{
		return;
	}
	Cx.spawn(async move |This, Cx| match Rx.await.unwrap_or(Outcome::Failed("cancelled".into())) {
		Outcome::Started => {}
		Outcome::IntoFolder(Dest) => {
			let DestPublic = Rules.public_dir.as_deref().is_some_and(|P| policy::is_under(&Dest, P));
			if Rules.links {
				if fw_win::dnd::is_invalid_drop_as(&FilesForFolder, &Dest, Transfer::Copy) {
					return;
				}
				match policy::links_into_folder(Rules.read_only, DestPublic) {
					Ok(()) => {
						Cx.background_spawn(async move { crate::ops::make_shortcuts(&FilesForFolder, &Dest) }).await;
					}
					Err(Why) => {
						let _ = This.update(Cx, |v, Cx| v.refuse(Why, Cx));
					}
				}
				return;
			}
			if fw_win::dnd::is_invalid_drop(&FilesForFolder, &Dest) {
				return;
			}
			let Default = crate::ops::drop_transfer(&FilesForFolder, &Dest, Rules.ctrl, Rules.shift);
			match policy::into_folder(Rules.read_only, Rules.sources_public, DestPublic, Default) {
				Ok(Kind) => {
					Cx.update(|Cx| crate::status_center::transfer(Cx, Kind, FilesForFolder, Dest));
				}
				Err(Why) => {
					let _ = This.update(Cx, |v, Cx| v.refuse(Why, Cx));
				}
			}
		}
		Outcome::Unsafe(Why) => {
			log::warn!("desktop: the files were not handed to the program: {Why}");
			let _ = This.update(Cx, |v, Cx| v.say(t!("Bu dosya adı komut satırı programına verilmedi: program onu komut olarak okurdu."), Cx));
		}
		Outcome::Failed(Why) => {
			log::warn!("desktop: could not hand the files to the program: {Why}");
			let _ = This.update(Cx, |v, Cx| v.say(t!("Program başlatılamadı. Yönetici izni gerekiyor olabilir."), Cx));
		}
	})
	.detach();

}

#[cfg(test)]
mod tests {
	use fw_core::desktop::geom::{Rect, Size};
	use fw_core::desktop::grid::Grid;
	use fw_core::desktop::items::ItemId;
	use fw_core::desktop::layout::{Listing, MonitorSpec};
	use fw_core::desktop::store::Store;

	#[test]
	fn moving_item_from_primary_to_secondary_monitor_removes_it_from_primary_view() {

		let Specs = vec![
			MonitorSpec { device: "PRIMARY".into(), size: Size::new(2560, 1440), scale_percent: 100, work: Rect::new(0, 0, 2560, 1400), primary: true, rect: Rect::new(0, 0, 2560, 1440) },
			MonitorSpec { device: "SECONDARY".into(), size: Size::new(1920, 1080), scale_percent: 100, work: Rect::new(0, 0, 1920, 1040), primary: false, rect: Rect::new(2560, 0, 4480, 1080) },
		];
		let mut store = Store::default();
		store.set_auto_arrange(false);
		let Id = ItemId::user("note.txt");
		let Shown = vec![Id.clone()];
		let Listing = Listing { shown: &Shown, kept: &[], complete: true };

		let mut PrimaryResolved = store.resolve(&Specs, Listing, 100);
		let mut SecondaryResolved = store.resolve(&Specs, Listing, 100);
		assert_eq!(PrimaryResolved.placed[&Id].monitor, 0);
		assert_eq!(SecondaryResolved.placed[&Id].monitor, 0);

		let P = SecondaryResolved.placed[&Id];
		let SrcGrid = Grid::new(Specs[P.monitor].work, store.metrics_at(Specs[P.monitor].scale_percent));
		let R = SrcGrid.cell_rect(P.cell).offset(P.dx, P.dy);
		assert_ne!(P.monitor, 1);
		SecondaryResolved.placed.remove(&Id);
		store.drop_item(&Specs, &mut SecondaryResolved, &Id, 1, R.left, R.top);
		assert_eq!(SecondaryResolved.placed[&Id].monitor, 1);

		PrimaryResolved = store.resolve(&Specs, Listing, 101);
		assert_eq!(PrimaryResolved.placed[&Id].monitor, 1);
		assert_eq!(SecondaryResolved.placed[&Id].monitor, 1);

	}
}
