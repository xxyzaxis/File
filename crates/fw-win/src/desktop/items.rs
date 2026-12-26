use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use fw_core::desktop::items::{DesktopFile, DesktopItem, DesktopModel, FolderOrigin, ItemChange, VirtualState, Visibility};
use fw_core::desktop::registry::RegRead;
use fw_core::desktop::virtuals::{self, KEY_ADVANCED, KEY_HIDE_ICONS, KEY_POLICIES_EXPLORER, VirtualSettings};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_PublicDesktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::GUID;

use crate::watch::{Changes, DirWatch};

pub trait Folders: Send + Sync {
	fn dir(&self, Origin: FolderOrigin) -> Option<PathBuf>;
	fn list(&self, Origin: FolderOrigin) -> Result<Vec<DesktopFile>, String>;
	fn stat(&self, Origin: FolderOrigin, Name: &str) -> Option<DesktopFile>;
}

pub trait VirtualSource: Send + Sync {
	fn settings(&self) -> VirtualSettings;
	fn recycle_full(&self) -> bool;
}

pub fn profile_dir() -> Option<PathBuf> {
	crate::known::KnownFolder::Profile.path()
}

fn known_folder(Id: &GUID) -> Option<PathBuf> {

	let Id = *Id;
	crate::sta::call(super::SHELL_LIMIT, move || unsafe {
		let P = SHGetKnownFolderPath(&Id, KF_FLAG_DEFAULT, None).ok()?;
		let S = P.to_string().ok();
		CoTaskMemFree(Some(P.0 as *const _));
		S.map(PathBuf::from)
	})
	.flatten()

}

pub fn user_desktop_dir() -> Option<PathBuf> {
	known_folder(&FOLDERID_Desktop)
}

pub fn public_desktop_dir() -> Option<PathBuf> {
	known_folder(&FOLDERID_PublicDesktop)
}

pub struct SystemFolders {
	user: Mutex<Option<PathBuf>>,
	public: Mutex<Option<PathBuf>>,
}

impl SystemFolders {
	pub fn new() -> Self {
		SystemFolders { user: Mutex::new(user_desktop_dir()), public: Mutex::new(public_desktop_dir()) }
	}
	fn lookup(&self, Origin: FolderOrigin) -> Option<PathBuf> {

		let (Slot, Ask) = match Origin {
			FolderOrigin::User => (&self.user, user_desktop_dir as fn() -> Option<PathBuf>),
			FolderOrigin::Public => (&self.public, public_desktop_dir as fn() -> Option<PathBuf>),
		};
		let mut Known = Slot.lock();
		if Known.is_none() {
			*Known = Ask();
		}
		Known.clone()

	}
}

impl Default for SystemFolders {
	fn default() -> Self {
		Self::new()
	}
}

pub struct PathFolders {
	pub user: Option<PathBuf>,
	pub public: Option<PathBuf>,
}

fn list_path(Dir: &Path) -> Result<Vec<DesktopFile>, String> {

	let mut Out = Vec::new();
	crate::list_dir(Dir, 512, &|| false, &mut |Batch| Out.extend(Batch.iter().map(DesktopFile::from_entry))).map_err(|E| E.to_string())?;
	Ok(Out)

}

fn stat_path(Dir: &Path, Name: &str) -> Option<DesktopFile> {
	crate::stat_entry(Dir, Name).ok().flatten().map(|E| DesktopFile::from_entry(&E))
}

impl Folders for PathFolders {
	fn dir(&self, Origin: FolderOrigin) -> Option<PathBuf> {
		match Origin {
			FolderOrigin::User => self.user.clone(),
			FolderOrigin::Public => self.public.clone(),
		}
	}
	fn list(&self, Origin: FolderOrigin) -> Result<Vec<DesktopFile>, String> {
		list_dir_of(self.dir(Origin), Origin)
	}
	fn stat(&self, Origin: FolderOrigin, Name: &str) -> Option<DesktopFile> {
		stat_path(&self.dir(Origin)?, Name)
	}
}

impl Folders for SystemFolders {
	fn dir(&self, Origin: FolderOrigin) -> Option<PathBuf> {
		self.lookup(Origin)
	}
	fn list(&self, Origin: FolderOrigin) -> Result<Vec<DesktopFile>, String> {
		list_dir_of(self.lookup(Origin), Origin)
	}
	fn stat(&self, Origin: FolderOrigin, Name: &str) -> Option<DesktopFile> {
		stat_path(&self.lookup(Origin)?, Name)
	}
}

fn list_dir_of(Dir: Option<PathBuf>, Origin: FolderOrigin) -> Result<Vec<DesktopFile>, String> {
	match Dir {
		Some(D) => list_path(&D),
		None => Err(format!("the {Origin:?} desktop folder is not known (the system did not say where it is)")),
	}
}

#[derive(Default)]
pub struct LastKnown(AtomicBool);

impl LastKnown {
	pub fn settle(&self, Answer: Option<bool>) -> bool {
		match Answer {
			Some(Full) => {
				self.0.store(Full, Ordering::SeqCst);
				Full
			}
			None => self.0.load(Ordering::SeqCst),
		}
	}
}

fn ask_the_bin_folders() -> Option<bool> {
	crate::recycle::is_full()
}

pub struct SystemVirtuals {
	pub registry: Arc<dyn RegRead + Send + Sync>,
	last: LastKnown,
	ask: Arc<dyn Fn() -> Option<bool> + Send + Sync>,
}

impl SystemVirtuals {
	pub fn new(Registry: Arc<dyn RegRead + Send + Sync>) -> Self {
		SystemVirtuals { registry: Registry, last: LastKnown::default(), ask: Arc::new(ask_the_bin_folders) }
	}
	pub fn with_asker(Registry: Arc<dyn RegRead + Send + Sync>, Ask: Arc<dyn Fn() -> Option<bool> + Send + Sync>) -> Self {
		SystemVirtuals { registry: Registry, last: LastKnown::default(), ask: Ask }
	}
}

impl VirtualSource for SystemVirtuals {
	fn settings(&self) -> VirtualSettings {
		virtuals::read(self.registry.as_ref())
	}
	fn recycle_full(&self) -> bool {
		self.last.settle((self.ask)())
	}
}

pub struct ChosenVirtuals {
	pub inner: Arc<dyn VirtualSource>,
	pub choices: Arc<dyn Fn() -> virtuals::Choices + Send + Sync>,
}

impl VirtualSource for ChosenVirtuals {
	fn settings(&self) -> VirtualSettings {
		virtuals::apply(self.inner.settings(), &(self.choices)())
	}
	fn recycle_full(&self) -> bool {
		self.inner.recycle_full()
	}
}

struct State {
	model: DesktopModel,
}

pub struct DesktopItems {
	state: Arc<Mutex<State>>,
	folders: Arc<dyn Folders>,
	virtuals: Arc<dyn VirtualSource>,
	on_change: Arc<dyn Fn(Vec<ItemChange>) + Send + Sync>,
	dir_watches: Mutex<Vec<(FolderOrigin, DirWatch)>>,
	_reg_watch: Option<super::regnotify::RegWatch>,
	bin: Arc<BinFollow>,
}

#[derive(Default)]
struct BinWatch {
	watches: Vec<(PathBuf, DirWatch)>,
	job: Option<super::Coalescer>,
}

struct BinFollow {
	state: Arc<Mutex<State>>,
	virtuals: Arc<dyn VirtualSource>,
	on_change: Arc<dyn Fn(Vec<ItemChange>) + Send + Sync>,
	dirs: Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
	wanted: AtomicBool,
	shown: AtomicBool,
	slot: Mutex<BinWatch>,
}

impl BinFollow {
	fn new(state: Arc<Mutex<State>>, Virtuals: Arc<dyn VirtualSource>, OnChange: Arc<dyn Fn(Vec<ItemChange>) + Send + Sync>, Dirs: Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>) -> Self {
		BinFollow { state, virtuals: Virtuals, on_change: OnChange, dirs: Dirs, wanted: AtomicBool::new(false), shown: AtomicBool::new(false), slot: Mutex::new(BinWatch::default()) }
	}

	fn sync(&self, Shown: bool) {

		self.shown.store(Shown, Ordering::SeqCst);
		self.apply();

	}

	fn apply(&self) {

		if !self.wanted.load(Ordering::SeqCst) {
			return;
		}
		let mut W = self.slot.lock();
		if !self.shown.load(Ordering::SeqCst) {
			*W = BinWatch::default();
			return;
		}
		let Poke = W
			.job
			.get_or_insert_with(|| {
				let (St, Vs, Cb) = (self.state.clone(), self.virtuals.clone(), self.on_change.clone());
				super::Coalescer::start(Duration::from_millis(300), Duration::from_secs(2), move || {
					let changes = refresh(&St, Vs.as_ref(), None);
					if !changes.is_empty() {
						Cb(changes);
					}
					let (St, Vs, Cb) = (St.clone(), Vs.clone(), Cb.clone());
					let _ = std::thread::Builder::new().name("fw-bin-recheck".into()).spawn(move || {
						std::thread::sleep(BIN_RECHECK);
						let changes = refresh(&St, Vs.as_ref(), None);
						if !changes.is_empty() {
							Cb(changes);
						}
					});
				})
			})
			.sender();
		for Dir in (self.dirs)() {
			if W.watches.iter().any(|(D, _)| *D == Dir) {
				continue;
			}
			let Poke = Poke.clone();
			match crate::watch::watch_dir(&Dir, Duration::from_millis(200), move || {
				let _ = Poke.send(());
			}) {
				Ok(Watch) => W.watches.push((Dir, Watch)),
				Err(E) => log::warn!("recycle bin folder not watched: {E}"),
			}
		}

	}
}

const BIN_RECHECK: Duration = Duration::from_secs(3);

fn watch_folder(state: &Arc<Mutex<State>>, Folders: &Arc<dyn Folders>, Cb: &Arc<dyn Fn(Vec<ItemChange>) + Send + Sync>, O: FolderOrigin) -> Option<DirWatch> {

	let Dir = Folders.dir(O)?;
	let (St, Fo, Cb) = (state.clone(), Folders.clone(), Cb.clone());
	match crate::watch::watch_dir_changes(&Dir, Duration::from_millis(150), move |c: Changes| {
		let changes = apply_burst(&St, Fo.as_ref(), O, c);
		if !changes.is_empty() {
			Cb(changes);
		}
	}) {
		Ok(W) => Some(W),
		Err(E) => {
			log::warn!("desktop folder {O:?} not watched: {E}");
			None
		}
	}

}

fn virtual_state(V: &dyn VirtualSource) -> VirtualState {

	let S = V.settings();
	let Shown = S.shown();
	let RecycleFull = Shown.contains(&virtuals::VirtualKind::RecycleBin) && V.recycle_full();
	VirtualState { shown: Shown, recycle_full: RecycleFull, disabled: S.desktop_disabled() }

}

impl DesktopItems {
	pub fn start(
		Folders: Arc<dyn Folders>,
		Virtuals: Arc<dyn VirtualSource>,
		visibility: Visibility,
		WatchRegistry: bool,
		OnChange: impl Fn(Vec<ItemChange>) + Send + Sync + 'static,
	) -> DesktopItems {
		Self::start_with_bin_dirs(Folders, Virtuals, visibility, WatchRegistry, OnChange, Arc::new(super::binwatch::existing_bin_dirs))
	}

	fn start_with_bin_dirs(
		Folders: Arc<dyn Folders>,
		Virtuals: Arc<dyn VirtualSource>,
		visibility: Visibility,
		WatchRegistry: bool,
		OnChange: impl Fn(Vec<ItemChange>) + Send + Sync + 'static,
		BinDirs: Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
	) -> DesktopItems {

		let mut Model = DesktopModel::new(visibility);
		for O in [FolderOrigin::User, FolderOrigin::Public] {
			match Folders.list(O) {
				Ok(Files) => {
					Model.set_files(O, Files);
				}
				Err(E) => log::warn!("desktop folder {O:?} not listed: {E}"),
			}
		}
		let First = virtual_state(Virtuals.as_ref());
		let BinShown = First.shown.contains(&virtuals::VirtualKind::RecycleBin);
		Model.set_virtuals(First);
		let state = Arc::new(Mutex::new(State { model: Model }));
		let OnChange: Arc<dyn Fn(Vec<ItemChange>) + Send + Sync> = Arc::new(OnChange);
		let Bin = Arc::new(BinFollow::new(state.clone(), Virtuals.clone(), OnChange.clone(), BinDirs));
		Bin.shown.store(BinShown, Ordering::SeqCst);

		let Watches: Vec<(FolderOrigin, DirWatch)> =
			[FolderOrigin::User, FolderOrigin::Public].into_iter().filter_map(|O| watch_folder(&state, &Folders, &OnChange, O).map(|W| (O, W))).collect();
		let RegWatch = WatchRegistry.then(|| {
			let (St, Vs, Cb, Bin) = (state.clone(), Virtuals.clone(), OnChange.clone(), Bin.clone());
			let Settled = super::Coalescer::start(Duration::from_millis(250), Duration::from_secs(2), move || {
				let changes = refresh(&St, Vs.as_ref(), Some(&Bin));
				if !changes.is_empty() {
					Cb(changes);
				}
			});
			super::regnotify::watch_keys_with(&[KEY_HIDE_ICONS, KEY_ADVANCED, KEY_POLICIES_EXPLORER], false, Arc::new(move |_| Settled.poke()))
		});
		DesktopItems { state, folders: Folders, virtuals: Virtuals, on_change: OnChange, dir_watches: Mutex::new(Watches), _reg_watch: RegWatch, bin: Bin }

	}

	pub fn watch_recycle_bin(&self) {

		self.bin.wanted.store(true, Ordering::SeqCst);
		self.bin.apply();

	}

	pub fn listing(&self) -> fw_core::desktop::layout::OwnedListing {
		self.state.lock().model.listing()
	}

	pub fn items(&self) -> Vec<DesktopItem> {
		self.state.lock().model.items()
	}

	pub fn set_visibility(&self, V: Visibility) {

		let changes = self.state.lock().model.set_visibility(V);
		if !changes.is_empty() {
			(self.on_change)(changes);
		}

	}

	pub fn set_hide_names(&self, Names: Vec<String>) {

		let changes = self.state.lock().model.set_hide_names(Names);
		if !changes.is_empty() {
			(self.on_change)(changes);
		}

	}

	pub fn refresh_virtuals(&self) {

		let changes = refresh(&self.state, self.virtuals.as_ref(), Some(&self.bin));
		if !changes.is_empty() {
			(self.on_change)(changes);
		}

	}

	pub fn rescan(&self) {

		{
			let mut Watches = self.dir_watches.lock();
			for O in [FolderOrigin::User, FolderOrigin::Public] {
				if !Watches.iter().any(|(W, _)| *W == O)
					&& let Some(W) = watch_folder(&self.state, &self.folders, &self.on_change, O)
				{
					Watches.push((O, W));
				}
			}
		}
		let mut All = Vec::new();
		for O in [FolderOrigin::User, FolderOrigin::Public] {
			if let Ok(Files) = self.folders.list(O) {
				All.extend(self.state.lock().model.set_files(O, Files));
			}
		}
		if !All.is_empty() {
			(self.on_change)(All);
		}

	}
}

fn refresh(state: &Mutex<State>, V: &dyn VirtualSource, Follow: Option<&BinFollow>) -> Vec<ItemChange> {

	let Vs = virtual_state(V);
	if let Some(F) = Follow {
		F.sync(Vs.shown.contains(&virtuals::VirtualKind::RecycleBin));
	}
	state.lock().model.set_virtuals(Vs)

}

fn apply_burst(state: &Mutex<State>, Folders: &dyn Folders, O: FolderOrigin, c: Changes) -> Vec<ItemChange> {

	if c.rescan {
		return match Folders.list(O) {
			Ok(Files) => state.lock().model.set_files(O, Files),
			Err(E) => {
				log::warn!("desktop folder {O:?} not listed again: {E}");
				Vec::new()
			}
		};
	}
	let Stats: Vec<(String, Option<DesktopFile>)> = c
		.names
		.into_iter()
		.map(|N| {
			let Now = Folders.stat(O, &N);
			(N, Now)
		})
		.collect();
	state.lock().model.apply_stats(O, Stats)

}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::desktop::items::ItemId;
	use fw_core::desktop::registry::MemRegistry;
	use fw_core::desktop::virtuals::VirtualKind;
	use std::sync::atomic::{AtomicBool, Ordering};

	fn temp(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-items-{Tag}-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_nanos()).unwrap_or(0)));
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	struct FakeVirtuals {
		reg: Mutex<MemRegistry>,
		full: AtomicBool,
	}
	impl VirtualSource for FakeVirtuals {
		fn settings(&self) -> VirtualSettings {
			virtuals::read(&*self.reg.lock())
		}
		fn recycle_full(&self) -> bool {
			self.full.load(Ordering::SeqCst)
		}
	}

	fn wait(mut Cond: impl FnMut() -> bool) -> bool {

		let T = std::time::Instant::now();
		while T.elapsed() < Duration::from_secs(5) {
			if Cond() {
				return true;
			}
			std::thread::sleep(Duration::from_millis(30));
		}
		Cond()

	}

	#[test]
	fn two_real_folders_merge_and_follow_adds_removes_and_renames() {

		let (User, Public) = (temp("user"), temp("public"));
		std::fs::write(User.join("Notes.txt"), b"abc").unwrap();
		std::fs::create_dir_all(User.join("Projects")).unwrap();
		std::fs::write(User.join("shared.lnk"), b"1").unwrap();
		std::fs::write(Public.join("Shared.LNK"), b"22").unwrap();
		std::fs::write(Public.join("desktop.ini"), b"[x]").unwrap();
		let W = crate::wide::wide(Public.join("desktop.ini"));
		unsafe {
			use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, SetFileAttributesW};
			SetFileAttributesW(windows::core::PCWSTR(W.as_ptr()), FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM).unwrap();
		}
		let Virt = Arc::new(FakeVirtuals {
			reg: Mutex::new(MemRegistry::new().cu_dword(KEY_HIDE_ICONS, VirtualKind::ThisPc.clsid(), 0)),
			full: AtomicBool::new(true),
		});
		let Log: Arc<Mutex<Vec<ItemChange>>> = Arc::new(Mutex::new(Vec::new()));
		let L2 = Log.clone();
		let Di = DesktopItems::start(Arc::new(PathFolders { user: Some(User.clone()), public: Some(Public.clone()) }), Virt.clone(), Visibility::default(), false, move |c| L2.lock().extend(c));

		let Ids = |Di: &DesktopItems| Di.items().into_iter().map(|I| I.id.to_string()).collect::<Vec<_>>();
		let First = Ids(&Di);
		assert_eq!(
			First,
			[VirtualKind::ThisPc.parsing_name(), VirtualKind::RecycleBin.parsing_name(), "u:projects".into(), "u:notes.txt".into(), "u:shared.lnk".into(), "p:shared.lnk".into()],
			"virtual first, the shared name twice, desktop.ini hidden"
		);
		assert_eq!(Di.items()[1].recycle_full, Some(true));
		let By = |F: fn(&DesktopItem) -> bool| Di.items().iter().filter(|I| F(I)).count();
		assert_eq!((By(|I| I.is_virtual()), By(|I| matches!(I.origin, fw_core::desktop::items::Origin::User)), By(|I| matches!(I.origin, fw_core::desktop::items::Origin::Public))), (2, 3, 1));

		Di.set_visibility(Visibility { show_hidden: true, show_system: true, ..Default::default() });
		assert!(Ids(&Di).contains(&"p:desktop.ini".to_string()));
		Di.set_visibility(Visibility::default());
		Log.lock().clear();

		std::thread::sleep(Duration::from_millis(100));
		std::fs::write(User.join("new file.txt"), b"x").unwrap();
		std::fs::remove_file(User.join("Notes.txt")).unwrap();
		assert!(wait(|| Ids(&Di).contains(&"u:new file.txt".to_string()) && !Ids(&Di).contains(&"u:notes.txt".to_string())), "{:?}", Ids(&Di));
		assert!(Log.lock().contains(&ItemChange::Added(ItemId::user("new file.txt"))) || Log.lock().iter().any(|c| matches!(c, ItemChange::Renamed { .. })));

		Log.lock().clear();
		std::fs::rename(User.join("Projects"), User.join("Work")).unwrap();
		assert!(wait(|| Ids(&Di).contains(&"u:work".to_string()) && !Ids(&Di).contains(&"u:projects".to_string())), "{:?}", Ids(&Di));
		assert!(wait(|| Log.lock().contains(&ItemChange::Renamed { from: ItemId::user("projects"), to: ItemId::user("work") })), "{:?}", Log.lock());

		std::fs::write(Public.join("Zoom.lnk"), b"z").unwrap();
		assert!(wait(|| Ids(&Di).contains(&"p:zoom.lnk".to_string())));

		Virt.full.store(false, Ordering::SeqCst);
		*Virt.reg.lock() = MemRegistry::new().cu_dword(KEY_HIDE_ICONS, VirtualKind::ThisPc.clsid(), 1);
		Di.refresh_virtuals();
		assert_eq!(Di.items().iter().filter(|I| I.is_virtual()).count(), 1);
		assert_eq!(Di.items()[0].recycle_full, Some(false));

		std::fs::write(User.join("late.txt"), b"x").unwrap();
		Di.rescan();
		assert!(Ids(&Di).contains(&"u:late.txt".to_string()));

		drop(Di);
		let _ = std::fs::remove_dir_all(&User);
		let _ = std::fs::remove_dir_all(&Public);

	}

	#[test]
	fn the_apps_own_choices_decide_what_is_shown_and_a_refresh_picks_a_change_up() {

		use fw_core::desktop::virtuals::{Choices, IconChoice};
		let Windows = Arc::new(FakeVirtuals { reg: Mutex::new(MemRegistry::new()), full: AtomicBool::new(true) });
		let Choices = Arc::new(Mutex::new(Choices::default()));
		let C2 = Choices.clone();
		let Chosen = Arc::new(ChosenVirtuals { inner: Windows, choices: Arc::new(move || *C2.lock()) });
		let changes: Arc<Mutex<Vec<ItemChange>>> = Arc::new(Mutex::new(Vec::new()));
		let Ch2 = changes.clone();
		let Di = DesktopItems::start(Arc::new(PathFolders { user: None, public: None }), Chosen, Visibility::default(), false, move |c| Ch2.lock().extend(c));
		let Ids = |Di: &DesktopItems| Di.items().into_iter().map(|I| I.id.to_string()).collect::<Vec<_>>();
		assert_eq!(Ids(&Di), [VirtualKind::RecycleBin.parsing_name()]);
		assert_eq!(Di.items()[0].recycle_full, Some(true));
		{
			let mut c = Choices.lock();
			c.set(VirtualKind::ThisPc, IconChoice::Show);
			c.set(VirtualKind::UserFiles, IconChoice::Show);
			c.set(VirtualKind::RecycleBin, IconChoice::Hide);
		}
		Di.refresh_virtuals();
		assert_eq!(Ids(&Di), [VirtualKind::ThisPc.parsing_name(), VirtualKind::UserFiles.parsing_name()]);
		assert!(changes.lock().contains(&ItemChange::Added(ItemId::virtual_item(VirtualKind::ThisPc))));
		assert!(changes.lock().contains(&ItemChange::Removed(ItemId::virtual_item(VirtualKind::RecycleBin))));
		Choices.lock().show_icons = IconChoice::Hide;
		Di.refresh_virtuals();
		assert!(Di.items().is_empty());
		Choices.lock().show_icons = IconChoice::Follow;
		Di.refresh_virtuals();
		assert_eq!(Di.items().len(), 2);

	}

	fn bin_fixture(Dirs: Arc<Mutex<Vec<PathBuf>>>, Reg: MemRegistry) -> (DesktopItems, Arc<FakeVirtuals>, Arc<Mutex<Vec<ItemChange>>>) {

		let Virt = Arc::new(FakeVirtuals { reg: Mutex::new(Reg), full: AtomicBool::new(false) });
		let Log: Arc<Mutex<Vec<ItemChange>>> = Arc::new(Mutex::new(Vec::new()));
		let L2 = Log.clone();
		let Di = DesktopItems::start_with_bin_dirs(
			Arc::new(PathFolders { user: None, public: None }),
			Virt.clone(),
			Visibility::default(),
			false,
			move |c| L2.lock().extend(c),
			Arc::new(move || Dirs.lock().clone()),
		);
		(Di, Virt, Log)

	}

	fn bin_full_now(Di: &DesktopItems) -> Option<bool> {
		Di.items().iter().find(|I| matches!(I.origin, fw_core::desktop::items::Origin::Virtual(VirtualKind::RecycleBin))).and_then(|I| I.recycle_full)
	}

	#[test]
	fn the_bin_picture_follows_a_change_in_the_bin_folder_and_a_folder_that_appears_later_is_picked_up() {

		let (First, Later) = (temp("bin-a"), temp("bin-b"));
		let Dirs = Arc::new(Mutex::new(vec![First.clone()]));
		let (Di, Virt, _log) = bin_fixture(Dirs.clone(), MemRegistry::new());
		assert_eq!(bin_full_now(&Di), Some(false));
		Di.watch_recycle_bin();
		Di.watch_recycle_bin();
		assert_eq!(Di.bin.slot.lock().watches.len(), 1);
		Virt.full.store(true, Ordering::SeqCst);
		std::fs::write(First.join("$IABC.txt"), b"i").unwrap();
		assert!(wait(|| bin_full_now(&Di) == Some(true)), "the watch told the model");
		Dirs.lock().push(Later.clone());
		Di.refresh_virtuals();
		assert_eq!(Di.bin.slot.lock().watches.len(), 2);
		Virt.full.store(false, Ordering::SeqCst);
		std::fs::write(Later.join("$IDEF.txt"), b"i").unwrap();
		assert!(wait(|| bin_full_now(&Di) == Some(false)), "the late folder is watched too");
		drop(Di);
		let _ = std::fs::remove_dir_all(&First);
		let _ = std::fs::remove_dir_all(&Later);

	}

	#[test]
	fn the_bin_is_asked_again_after_a_change_when_the_first_answer_was_the_old_state() {

		let Dir = temp("bin-recheck");
		let Dirs = Arc::new(Mutex::new(vec![Dir.clone()]));
		let (Di, Virt, _log) = bin_fixture(Dirs, MemRegistry::new());
		Virt.full.store(true, Ordering::SeqCst);
		Di.refresh_virtuals();
		assert_eq!(bin_full_now(&Di), Some(true));
		Di.watch_recycle_bin();
		std::fs::write(Dir.join("$IXYZ.txt"), b"i").unwrap();
		std::thread::sleep(Duration::from_millis(900));
		assert_eq!(bin_full_now(&Di), Some(true));
		Virt.full.store(false, Ordering::SeqCst);
		let Until = std::time::Instant::now() + BIN_RECHECK + Duration::from_secs(3);
		while bin_full_now(&Di) != Some(false) && std::time::Instant::now() < Until {
			std::thread::sleep(Duration::from_millis(100));
		}
		assert_eq!(bin_full_now(&Di), Some(false), "asked again after the change");
		drop(Di);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn no_watch_runs_while_the_bin_icon_is_hidden_and_it_stops_and_starts_with_the_icon() {

		use fw_core::desktop::virtuals::{Choices, IconChoice};
		let Dir = temp("bin-hidden");
		let Dirs = Arc::new(Mutex::new(vec![Dir.clone()]));
		let Windows = Arc::new(FakeVirtuals { reg: Mutex::new(MemRegistry::new().cu_dword(KEY_HIDE_ICONS, VirtualKind::RecycleBin.clsid(), 1)), full: AtomicBool::new(false) });
		let Choices = Arc::new(Mutex::new(Choices::default()));
		let C2 = Choices.clone();
		let Chosen = Arc::new(ChosenVirtuals { inner: Windows, choices: Arc::new(move || *C2.lock()) });
		let Di = DesktopItems::start_with_bin_dirs(Arc::new(PathFolders { user: None, public: None }), Chosen, Visibility::default(), false, |_| {}, Arc::new(move || Dirs.lock().clone()));
		Di.watch_recycle_bin();
		assert!(Di.bin.slot.lock().watches.is_empty() && Di.bin.slot.lock().job.is_none(), "hidden icon: no watcher, no job thread");
		Choices.lock().set(VirtualKind::RecycleBin, IconChoice::Show);
		Di.refresh_virtuals();
		assert_eq!(Di.bin.slot.lock().watches.len(), 1);
		let Held = Arc::strong_count(&Di.state);
		Choices.lock().set(VirtualKind::RecycleBin, IconChoice::Hide);
		Di.refresh_virtuals();
		assert!(Di.bin.slot.lock().watches.is_empty() && Di.bin.slot.lock().job.is_none());
		assert!(wait(|| Arc::strong_count(&Di.state) < Held), "the job thread ended");
		drop(Di);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn dropping_the_items_ends_the_bin_job_thread() {

		let Dir = temp("bin-drop");
		let Dirs = Arc::new(Mutex::new(vec![Dir.clone()]));
		let (Di, _virt, _log) = bin_fixture(Dirs, MemRegistry::new());
		Di.watch_recycle_bin();
		let state = Di.state.clone();
		let Before = Arc::strong_count(&state);
		drop(Di);
		assert!(wait(|| Arc::strong_count(&state) == 1), "everything that held the model let go (was {Before})");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_shell_that_did_not_answer_leaves_the_bin_picture_as_it_was() {

		use std::sync::atomic::AtomicUsize;
		let Script: Arc<Mutex<Vec<Option<bool>>>> = Arc::new(Mutex::new(vec![Some(true), None, None, Some(false), None]));
		let (S2, Calls) = (Script.clone(), Arc::new(AtomicUsize::new(0)));
		let C2 = Calls.clone();
		let V = SystemVirtuals::with_asker(
			Arc::new(MemRegistry::new()),
			Arc::new(move || {
				C2.fetch_add(1, Ordering::SeqCst);
				S2.lock().remove(0)
			}),
		);
		let Seen: Vec<bool> = (0..5).map(|_| V.recycle_full()).collect();
		assert_eq!(Seen, [true, true, true, false, false], "a timeout keeps the last answer, in both directions");
		assert_eq!(Calls.load(Ordering::SeqCst), 5);
		let Fresh = SystemVirtuals::with_asker(Arc::new(MemRegistry::new()), Arc::new(|| None));
		assert!(!Fresh.recycle_full());

	}

	struct Flaky {
		up: std::sync::atomic::AtomicBool,
		user: PathBuf,
	}
	impl Folders for Flaky {
		fn dir(&self, O: FolderOrigin) -> Option<PathBuf> {
			(O == FolderOrigin::User && self.up.load(Ordering::SeqCst)).then(|| self.user.clone())
		}
		fn list(&self, O: FolderOrigin) -> Result<Vec<DesktopFile>, String> {
			match self.dir(O) {
				Some(D) => list_path(&D),
				None if O == FolderOrigin::Public => Ok(Vec::new()),
				None => Err("the known folder was not answered".into()),
			}
		}
		fn stat(&self, O: FolderOrigin, Name: &str) -> Option<DesktopFile> {
			stat_path(&self.dir(O)?, Name)
		}
	}

	#[test]
	fn a_folder_that_was_not_found_is_not_an_empty_one_and_is_picked_up_later() {

		let User = temp("flaky");
		std::fs::write(User.join("keep.txt"), b"k").unwrap();
		let Folders = Arc::new(Flaky { up: std::sync::atomic::AtomicBool::new(false), user: User.clone() });
		let Virt = Arc::new(FakeVirtuals { reg: Mutex::new(MemRegistry::new()), full: AtomicBool::new(false) });
		let Di = DesktopItems::start(Folders.clone(), Virt, Visibility::default(), false, |_| {});
		let L = Di.listing();
		assert!(!L.complete, "the Desktop was not listed");
		assert!(!L.shown.iter().any(|i| i.as_str().starts_with("u:")));
		Folders.up.store(true, Ordering::SeqCst);
		Di.rescan();
		assert!(Di.listing().complete);
		assert!(Di.items().iter().any(|i| i.id == ItemId::user("keep.txt")));
		std::fs::write(User.join("later.txt"), b"x").unwrap();
		assert!(wait(|| Di.items().iter().any(|i| i.id == ItemId::user("later.txt"))), "the late watch sees a new file");
		drop(Di);
		let _ = std::fs::remove_dir_all(&User);

	}

	#[test]
	fn the_known_folder_lookup_is_repeated_until_it_has_answered() {

		let Sf = SystemFolders { user: Mutex::new(None), public: Mutex::new(None) };
		let P = Sf.dir(FolderOrigin::User).expect("the Desktop folder, asked of the system on the first use");
		assert_eq!(Sf.user.lock().as_deref(), Some(P.as_path()));
		let none = PathFolders { user: None, public: None };
		assert!(none.list(FolderOrigin::User).is_err());

	}

	#[test]
	fn a_missing_or_unlistable_folder_is_an_empty_one_or_a_kept_one_never_a_crash() {

		let Virt = Arc::new(FakeVirtuals { reg: Mutex::new(MemRegistry::new()), full: AtomicBool::new(false) });
		let Di = DesktopItems::start(Arc::new(PathFolders { user: None, public: None }), Virt.clone(), Visibility::default(), false, |_| {});
		assert_eq!(Di.items().len(), 1, "only the Recycle Bin");
		let Gone = std::env::temp_dir().join(format!("fw-items-nope-{}", std::process::id()));
		let Di = DesktopItems::start(Arc::new(PathFolders { user: Some(Gone), public: None }), Virt, Visibility::default(), false, |_| {});
		assert_eq!(Di.items().len(), 1);

	}

	#[test]
	fn the_known_folders_are_asked_of_the_system() {

		let (U, P) = (user_desktop_dir().expect("the Desktop folder"), public_desktop_dir().expect("the Public Desktop folder"));
		assert!(U.is_dir() && P.is_dir());
		assert_ne!(U, P);
		let F = SystemFolders::new();
		assert!(F.list(FolderOrigin::User).is_ok() && F.list(FolderOrigin::Public).is_ok());
		assert!(F.stat(FolderOrigin::User, "no such file anywhere.zzz").is_none());

	}
}
