use std::path::{Path, PathBuf};
use std::time::Instant;

use futures::channel::oneshot;
use gpui::*;
use fw_core::Location;
use fw_core::desktop::items::{ItemId, Origin};
use fw_core::desktop::virtuals::VirtualKind;

use super::links::{self, Style};
use super::menupoint::Via;
use super::menu_plan::{Kind, virtual_has_properties};
use super::policy;
use super::view::{DesktopView, Near};
use crate::t;

pub(super) trait BinOps: Send + Sync {
	fn empty(&self) -> Result<(), String>;
}

pub(super) struct SystemBin;

impl BinOps for SystemBin {
	fn empty(&self) -> Result<(), String> {

		fw_win::shell::ensure_com();
		fw_win::recycle::empty(false).map_err(|E| format!("{E:#}"))

	}
}

pub(super) fn empty_bin_job(Ops: &dyn BinOps, Reread: &dyn Fn()) -> Result<(), String> {

	let R = Ops.empty();
	Reread();
	R

}

pub(super) fn reread_bin_after_ops(WasBusy: bool, Busy: bool, BinOnDesktop: bool) -> bool {
	WasBusy && !Busy && BinOnDesktop
}

impl DesktopView {
	pub(super) fn is_scratch(&self) -> bool {
		self.backend.as_ref().is_some_and(|B| B.is_scratch())
	}

	pub(super) fn shows_bin(&self) -> bool {
		self.items.iter().any(|It| matches!(It.origin, Origin::Virtual(VirtualKind::RecycleBin)))
	}

	pub(super) fn ops_busy_changed(&mut self, Busy: bool) {

		let Go = reread_bin_after_ops(self.ops_busy, Busy, self.shows_bin());
		self.ops_busy = Busy;
		if Go {
			self.reread_system_icons();
		}

	}

	pub(super) fn kinds_of(&self, Ids: &[ItemId]) -> Vec<Kind> {
		Ids.iter()
			.filter_map(|I| self.item(I))
			.map(|It| match It.origin {
				Origin::Virtual(K) => Kind::Virtual(K),
				O => Kind::File { dir: It.is_dir, origin: O },
			})
			.collect()
	}

	pub(super) fn arrive(&mut self, Ids: Vec<ItemId>, At: Option<(i32, i32)>, Cx: &mut Context<Self>) {

		if let Some(At) = At {
			self.near = Some(Near { ids: Ids.clone(), at: At, since: Instant::now() });
		}
		self.reselect = Some((Ids, Instant::now()));
		self.recompute(Cx);

	}

	pub(super) fn open_virtual(&mut self, K: VirtualKind, Cx: &mut Context<Self>) {

		let Name = K.parsing_name();
		if let Some(Loc) = Location::from_shell_name(&Name) {
			Cx.defer(move |Cx| super::open::open_location(Some(&Name), Loc, Cx));
			return;
		}
		let (Tx, Rx) = oneshot::channel();
		let Asked = Name.clone();
		let T0 = std::time::Instant::now();
		fw_win::sta::run(move |_| {
			let _ = Tx.send(fw_win::shellfolder::browsable(&Asked));
		});
		Cx.spawn(async move |_, Cx| {
			let Place = Rx.await.ok().flatten();
			if super::open::tracing() {
				log::warn!("open-trace: the shell answered \"can it be listed\" after {} ms", T0.elapsed().as_millis());
			}
			Cx.update(|Cx| match Place {
				Some(P) => {
					let Loc = match P.fs_path {
						Some(path) => Location::Path(path),
						None => Location::Shell { parsing: P.parsing, name: P.name },
					};
					super::open::open_location(Some(&Name), Loc, Cx);
				}
				None => fw_win::sta::run(move |_| {
					if let Err(E) = fw_win::shellfolder::open(&Name) {
						log::warn!("desktop: open {Name}: {E:#}");
					}
				}),
			});
		})
		.detach();

	}

	pub(super) fn virtual_properties(&mut self, K: VirtualKind, Cx: &mut Context<Self>) {

		if !virtual_has_properties(K) {
			return;
		}
		if K == VirtualKind::UserFiles {
			let (Tx, Rx) = oneshot::channel();
			fw_win::sta::run(move |_| {
				let _ = Tx.send(fw_win::desktop::items::profile_dir());
			});
			let Images = self.images.clone();
			Cx.spawn(async move |_, Cx| {
				if let Ok(Some(Dir)) = Rx.await {
					Cx.update(|Cx| crate::properties_view::open_with(vec![Dir], Images, crate::properties_view::Lock::ReadOnly, Cx));
				}
			})
			.detach();
			return;
		}
		let Name = K.parsing_name();
		fw_win::sta::run(move |_| {
			if let Err(E) = fw_win::shell::properties(Path::new(&Name)) {
				log::warn!("desktop: properties of {Name}: {E:#}");
			}
		});

	}

	pub(super) fn empty_bin(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if let Err(Why) = policy::empty_bin(self.read_only(), self.is_scratch()) {
			return self.refuse(Why, Cx);
		}
		let Some(B) = self.backend.clone() else { return };
		crate::recycle_view::confirm_empty(Window, Cx, move |_| {
			let B = B.clone();
			let Spawned = std::thread::Builder::new().name("fw-op-empty-bin".into()).spawn(move || {
				if let Err(E) = empty_bin_job(&SystemBin, &|| B.items.refresh_virtuals()) {
					log::info!("desktop: the Recycle Bin was not emptied: {E}");
				}
			});
			if let Err(E) = Spawned {
				log::warn!("desktop: could not start emptying the Recycle Bin: {E}");
			}
		});

	}

	pub(super) fn pin_selection_to_dock(&mut self, Cx: &mut Context<Self>) {

		let Some(Id) = self.selection_ids().into_iter().next() else { return };
		let Some(It) = self.item(&Id).cloned() else { return };
		let Name = self.shown_name(&It, false);
		match It.origin {
			Origin::Virtual(kind) => crate::dock::own_pins::pin_desktop_virtual(kind, Name, Cx),
			_ => {
				let Some(path) = self.path_of(&Id) else { return };
				crate::dock::own_pins::pin_desktop_path(path, It.is_dir, Name, Cx);
			}
		}

	}

	pub(super) fn create_shortcuts(&mut self, Cx: &mut Context<Self>) {

		if let Err(Why) = policy::add_to_desktop(self.read_only()) {
			return self.refuse(Why, Cx);
		}
		let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) else { return };
		let Targets = self.paths_of(&self.selection_ids());
		if !Targets.is_empty() {
			self.make_links(Targets, Dir, Style::Created, None, Cx);
		}

	}

	pub(super) fn paste_shortcuts(&mut self, Cx: &mut Context<Self>) {

		if let Err(Why) = policy::add_to_desktop(self.read_only()) {
			return self.refuse(Why, Cx);
		}
		let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) else { return };
		let At = self.take_menu_point(Via::Menu);
		let (Tx, Rx) = oneshot::channel();
		fw_win::sta::run_clipboard(move |Owner| {
			let _ = Tx.send(fw_win::clipboard::get_files(Owner).map_err(|E| log::warn!("desktop paste shortcut: {E:#}")).ok().flatten());
		});
		Cx.spawn(async move |This, Cx| {
			if let Ok(Some((Paths, _))) = Rx.await {
				let _ = This.update(Cx, |V, Cx| V.make_links(Paths, Dir, Style::Pasted, At, Cx));
			}
		})
		.detach();

	}

	pub(super) fn make_links(&mut self, Targets: Vec<PathBuf>, Dir: PathBuf, Style: Style, At: Option<(i32, i32)>, Cx: &mut Context<Self>) {

		let (Tx, Rx) = oneshot::channel::<Vec<PathBuf>>();
		let Word = t!("Kısayol").to_string();
		let Spawned = std::thread::Builder::new().name("fw-op-shortcuts".into()).spawn(move || {
			fw_win::shell::ensure_com();
			let mut Made = Vec::new();
			for Target in Targets {
				let Some(Name) = Target.file_name().map(|N| N.to_string_lossy().into_owned()) else { continue };
				let Base = crate::ops::short_shortcut_name(&Target).unwrap_or_else(|| links::base_name(&Name, Style, &Word));
				let File = links::unique(&Base, |N| Dir.join(N).exists());
				let Link = Dir.join(File);
				match fw_win::shortcut::create(&Link, &Target) {
					Ok(()) => Made.push(Link),
					Err(E) => log::warn!("desktop shortcut {Link:?}: {E:#}"),
				}
			}
			let _ = Tx.send(Made);
		});
		if Spawned.is_err() {
			return;
		}
		Cx.spawn(async move |This, Cx| {
			let Made = Rx.await.unwrap_or_default();
			if !Made.is_empty() {
				crate::undo::push(crate::undo::UndoOp::CreatedAll { paths: Made.clone() });
			}
			let Ids: Vec<ItemId> = Made.iter().filter_map(|P| P.file_name()).map(|N| ItemId::user(&N.to_string_lossy())).collect();
			if !Ids.is_empty() {
				let _ = This.update(Cx, |V, Cx| V.arrive(Ids, At, Cx));
			}
		})
		.detach();

	}

	pub(super) fn open_with_selection(&mut self, _cx: &mut Context<Self>) {

		let Ids = self.selection_ids();
		let [Id] = Ids.as_slice() else { return };
		if self.item(Id).is_none_or(|It| It.is_dir || It.is_virtual()) {
			return;
		}
		if let Some(path) = self.path_of(Id) {
			fw_win::sta::run(move |_| {
				if let Err(E) = fw_win::shell::open_with(&path) {
					log::warn!("desktop open with: {E:#}");
				}
			});
		}

	}

	pub(super) fn set_auto_arrange_mode(&mut self, On: bool, Cx: &mut Context<Self>) {

		let Some(B) = self.backend.clone() else { return };
		if self.store.get().auto_arrange == On {
			return;
		}
		self.touch_layout();
		if On {
			self.store.edit().set_auto_arrange(true);
		} else {
			let Resolved = self.resolved.clone();
			self.store.edit().freeze(&B.specs, &Resolved);
		}
		self.recompute(Cx);
		self.refresh_peers(Cx);

	}

	pub(super) fn set_show_icons(&mut self, On: bool, Cx: &mut Context<Self>) {

		self.touch_layout();
		self.store.edit().set_show_icons(On);
		super::choices::set_menu_hidden(!On);
		self.reread_system_icons();
		self.schedule_save(Cx);
		Cx.notify();

	}

	pub(super) fn open_terminal_here(&mut self) {
		if let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) {
			crate::ctx_menu::open_terminal(Dir);
		}
	}

	pub(super) fn open_terminal_admin_here(&mut self) {
		if let Some(Dir) = self.backend.as_ref().and_then(|B| B.target_dir()) {
			crate::ctx_menu::open_terminal_admin(Dir);
		}
	}

	pub(super) fn next_background(&mut self) {
		std::thread::spawn(|| {
			match crate::shell::theme::advance_slideshow() {
				Ok(true) => return,
				Ok(false) => {}
				Err(E) => {
					log::warn!("desktop: next background: {E:#}");
					return;
				}
			}
			if let Err(E) = fw_win::desktop::wallpaper::next_slideshow_picture() {
				log::warn!("desktop: next background: {E:#}");
			}
		});
	}

	pub(super) fn open_settings_page(&mut self, Uri: &'static str) {
		fw_win::sta::run(move |_| {
			if let Err(E) = fw_win::shell::open(Path::new(Uri)) {
				log::warn!("desktop: {Uri}: {E:#}");
			}
		});
	}
}

#[cfg(test)]
mod tests {
	use super::{BinOps, empty_bin_job, reread_bin_after_ops};
	use std::sync::atomic::{AtomicUsize, Ordering};

	struct FakeBin {
		answer: Result<(), String>,
		emptied: AtomicUsize,
	}
	impl BinOps for FakeBin {
		fn empty(&self) -> Result<(), String> {

			self.emptied.fetch_add(1, Ordering::SeqCst);
			self.answer.clone()

		}
	}

	#[test]
	fn the_bin_is_read_again_when_work_ends_and_only_then() {

		assert!(reread_bin_after_ops(true, false, true));
		assert!(!reread_bin_after_ops(true, true, true));
		assert!(!reread_bin_after_ops(false, true, true));
		assert!(!reread_bin_after_ops(false, false, true));
		assert!(!reread_bin_after_ops(true, false, false));

	}

	#[test]
	fn the_bin_is_looked_at_again_after_it_was_emptied() {

		let Bin = FakeBin { answer: Ok(()), emptied: AtomicUsize::new(0) };
		let Looked = AtomicUsize::new(0);
		let R = empty_bin_job(&Bin, &|| {
			assert_eq!(Bin.emptied.load(Ordering::SeqCst), 1);
			Looked.fetch_add(1, Ordering::SeqCst);
		});
		assert_eq!(R, Ok(()));
		assert_eq!((Bin.emptied.load(Ordering::SeqCst), Looked.load(Ordering::SeqCst)), (1, 1));

	}

	#[test]
	fn a_no_to_windows_question_or_a_failure_still_refreshes_the_icon_and_is_reported() {

		let Bin = FakeBin { answer: Err("cancelled".into()), emptied: AtomicUsize::new(0) };
		let Looked = AtomicUsize::new(0);
		let R = empty_bin_job(&Bin, &|| {
			Looked.fetch_add(1, Ordering::SeqCst);
		});
		assert_eq!(R, Err("cancelled".to_string()));
		assert_eq!(Looked.load(Ordering::SeqCst), 1);

	}
}
