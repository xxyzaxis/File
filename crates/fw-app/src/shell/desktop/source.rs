use std::path::{Path, PathBuf};
use std::sync::Arc;

use fw_core::desktop::items::{DesktopFile, FolderOrigin, ItemChange, Visibility};
use fw_core::desktop::layout::MonitorSpec;
use fw_core::desktop::registry::{Hive, RegRead};
use fw_core::desktop::store::{LoadOutcome, Store};
use fw_core::desktop::virtuals::{KEY_ADVANCED, VirtualKind, VirtualSettings, Why};
use fw_core::desktop::wallpaper::Wallpaper;
use fw_win::desktop::items::{ChosenVirtuals, DesktopItems, Folders, PathFolders, SystemFolders, SystemVirtuals, VirtualSource};
use fw_win::desktop::monitors::{self, MonitorInfo};
use fw_win::desktop::registry::SystemRegistry;

use super::args::PreviewArgs;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
	Real,
	Scratch(PathBuf),
}

pub struct SharedItems(pub Arc<DesktopItems>);

unsafe impl Send for SharedItems {}
unsafe impl Sync for SharedItems {}

impl std::ops::Deref for SharedItems {
	type Target = DesktopItems;
	fn deref(&self) -> &DesktopItems {
		&self.0
	}
}

impl SharedItems {
	pub fn reread(&self) {

		self.set_hide_names(super::choices::hide_names());
		self.refresh_virtuals();

	}
}

pub struct Backend {
	pub mode: Mode,
	pub read_only: bool,
	pub items: SharedItems,
	pub folders: Arc<dyn Folders>,
	pub infos: Vec<MonitorInfo>,
	pub specs: Vec<MonitorSpec>,
	pub canvas: usize,
	pub layout_path: PathBuf,
	pub visibility: Visibility,
	pub label_shadow: bool,
}

impl Clone for Backend {
	fn clone(&self) -> Backend {
		Backend {
			mode: self.mode.clone(),
			read_only: self.read_only,
			items: SharedItems(self.items.0.clone()),
			folders: self.folders.clone(),
			infos: self.infos.clone(),
			specs: self.specs.clone(),
			canvas: self.canvas,
			layout_path: self.layout_path.clone(),
			visibility: self.visibility.clone(),
			label_shadow: self.label_shadow,
		}
	}
}

impl Backend {
	pub fn for_canvas(&self, Canvas: usize) -> Backend {
		Backend { canvas: if Canvas < self.specs.len() { Canvas } else { 0 }, ..self.clone() }
	}

	pub fn with_monitors(&self, Infos: Vec<MonitorInfo>, Canvas: usize) -> Backend {

		let Specs: Vec<MonitorSpec> = Infos.iter().map(|M| M.spec()).collect();
		Backend { canvas: if Canvas < Specs.len() { Canvas } else { 0 }, infos: Infos, specs: Specs, ..self.clone() }

	}

	pub fn target_dir(&self) -> Option<PathBuf> {
		self.folders.dir(FolderOrigin::User)
	}
	pub fn dir_of(&self, Origin: fw_core::desktop::items::Origin) -> Option<PathBuf> {

		use fw_core::desktop::items::Origin;
		match Origin {
			Origin::User => self.folders.dir(FolderOrigin::User),
			Origin::Public => self.folders.dir(FolderOrigin::Public),
			Origin::Virtual(_) => None,
		}

	}
	pub fn is_scratch(&self) -> bool {
		matches!(self.mode, Mode::Scratch(_))
	}
}

pub struct Loaded {
	pub backend: Backend,
	pub store: Store,
	pub outcome: LoadOutcome,
	pub note: Option<String>,
}

struct ScratchFolders {
	user: PathFolders,
}

impl Folders for ScratchFolders {
	fn dir(&self, Origin: FolderOrigin) -> Option<PathBuf> {
		match Origin {
			FolderOrigin::User => self.user.dir(Origin),
			FolderOrigin::Public => None,
		}
	}
	fn list(&self, Origin: FolderOrigin) -> Result<Vec<DesktopFile>, String> {
		match Origin {
			FolderOrigin::User => self.user.list(Origin),
			FolderOrigin::Public => Ok(Vec::new()),
		}
	}
	fn stat(&self, Origin: FolderOrigin, Name: &str) -> Option<DesktopFile> {
		match Origin {
			FolderOrigin::User => self.user.stat(Origin, Name),
			FolderOrigin::Public => None,
		}
	}
}

struct NoVirtuals;

impl VirtualSource for NoVirtuals {
	fn settings(&self) -> VirtualSettings {
		VirtualSettings { kinds: VirtualKind::ALL.into_iter().map(|K| (K, Why::Set(false))).collect(), show_icons: true, policy_no_desktop: false }
	}
	fn recycle_full(&self) -> bool {
		false
	}
}

struct ScratchVirtuals {
	bin: SystemVirtuals,
}

impl VirtualSource for ScratchVirtuals {
	fn settings(&self) -> VirtualSettings {
		NoVirtuals.settings()
	}
	fn recycle_full(&self) -> bool {
		self.bin.recycle_full()
	}
}

fn chosen(Inner: Arc<dyn VirtualSource>) -> Arc<dyn VirtualSource> {
	Arc::new(ChosenVirtuals { inner: Inner, choices: super::choices::source() })
}

pub fn layout_file_name(scratch: Option<&Path>) -> String {
	match scratch {
		None => "desktop-layout.json".to_string(),
		Some(Dir) => {
			let Key = Dir.to_string_lossy().to_lowercase().replace('/', "\\");
			let Key = Key.trim_end_matches('\\');
			let mut H: u32 = 0x811c9dc5;
			for B in Key.bytes() {
				H ^= u32::from(B);
				H = H.wrapping_mul(0x01000193);
			}
			format!("desktop-layout-scratch-{H:08x}.json")
		}
	}
}

fn same_folder(A: &Path, B: &Path) -> bool {

	let Canon = |P: &Path| std::fs::canonicalize(P).unwrap_or_else(|_| P.to_path_buf()).to_string_lossy().to_lowercase();
	let Norm = |S: String| S.trim_start_matches(r"\\?\").trim_end_matches('\\').to_string();
	Norm(Canon(A)) == Norm(Canon(B))

}

pub fn resolve_mode(Args: &PreviewArgs, RealUser: Option<&Path>, RealPublic: Option<&Path>) -> (Mode, Option<String>) {

	let Some(Dir) = &Args.folder else { return (Mode::Real, None) };
	if !Dir.is_dir() {
		return (Mode::Real, Some(format!("not a folder: {}", Dir.display())));
	}
	if [RealUser, RealPublic].into_iter().flatten().any(|R| same_folder(R, Dir)) {
		return (Mode::Real, Some("that is the real Desktop folder, so the real Desktop's protection applies".to_string()));
	}
	(Mode::Scratch(Dir.clone()), None)

}

pub fn read_only_for(Args: &PreviewArgs, Mode: &Mode) -> bool {
	match Mode {
		Mode::Scratch(_) => false,
		Mode::Real => Args.folder.is_some() || !Args.writable,
	}
}

pub fn keeps_layout(scratch: bool, Touched: bool) -> bool {
	scratch || Touched
}

pub fn hosted_keeps_layout(scratch: bool, ImportedOrArranged: bool) -> bool {
	scratch || ImportedOrArranged
}

pub fn arranged_by_user(store: &mut Store, scratch: bool) {
	if !scratch {
		store.mark_imported();
	}
}

fn pick_canvas(Infos: &[MonitorInfo], Wanted: Option<usize>) -> usize {
	Wanted.map(|N| N.saturating_sub(1)).filter(|I| *I < Infos.len()).unwrap_or(0)
}

pub fn load(Args: &PreviewArgs, visibility: Visibility, ConfigDir: Option<PathBuf>, OnChange: impl Fn(Vec<ItemChange>) + Send + Sync + 'static) -> Loaded {

	let RealUser = fw_win::desktop::items::user_desktop_dir();
	let RealPublic = fw_win::desktop::items::public_desktop_dir();
	let (Mode, Note) = resolve_mode(Args, RealUser.as_deref(), RealPublic.as_deref());
	let (folders, Virtuals, WatchRegistry): (Arc<dyn Folders>, Arc<dyn VirtualSource>, bool) = match &Mode {
		Mode::Scratch(Dir) => (Arc::new(ScratchFolders { user: PathFolders { user: Some(Dir.clone()), public: None } }), chosen(Arc::new(ScratchVirtuals { bin: SystemVirtuals::new(Arc::new(SystemRegistry)) })), false),
		Mode::Real => (Arc::new(SystemFolders::new()), chosen(Arc::new(SystemVirtuals::new(Arc::new(SystemRegistry)))), true),
	};
	#[allow(clippy::arc_with_non_send_sync)]
	let Items = SharedItems(Arc::new(DesktopItems::start(folders.clone(), Virtuals, visibility.clone(), WatchRegistry, OnChange)));
	Items.watch_recycle_bin();
	let Infos = monitors::list();
	let Specs: Vec<MonitorSpec> = Infos.iter().map(|M| M.spec()).collect();
	let Canvas = pick_canvas(&Infos, Args.monitor);
	let ScratchDir = match &Mode {
		Mode::Scratch(D) => Some(D.as_path()),
		Mode::Real => None,
	};
	let LayoutPath = ConfigDir.unwrap_or_else(|| std::env::temp_dir().join("foldwick")).join(layout_file_name(ScratchDir));
	let (mut store, Outcome) = Store::load(&LayoutPath);
	with_windows_grid(&mut store);
	if super::choices::set_menu_hidden(!store.show_icons) {
		Items.refresh_virtuals();
	}
	let ReadOnly = read_only_for(Args, &Mode);
	let LabelShadow = SystemRegistry.dword(Hive::CurrentUser, KEY_ADVANCED, "ListviewShadow").is_none_or(|V| V != 0);
	Loaded { backend: Backend { mode: Mode, read_only: ReadOnly, items: Items, folders, infos: Infos, specs: Specs, canvas: Canvas, layout_path: LayoutPath, visibility, label_shadow: LabelShadow }, store, outcome: Outcome, note: Note }

}

pub fn with_windows_grid(store: &mut Store) {
	if store.spacing.is_none() && store.layouts.is_empty() {
		store.spacing = Some(fw_core::desktop::grid::Spacing::WINDOWS_11);
	}
}

pub fn read_wallpaper(Infos: &[MonitorInfo]) -> Wallpaper {
	fw_win::desktop::wallpaper::current(Arc::new(SystemRegistry), &monitors::device_rects(Infos))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-deskprev-{Tag}-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_nanos()).unwrap_or(0)));
		std::fs::create_dir_all(&D).unwrap();
		D

	}
	fn args(Folder: Option<&Path>) -> PreviewArgs {
		PreviewArgs { folder: Folder.map(Path::to_path_buf), ..Default::default() }
	}

	#[test]
	fn the_real_layout_file_is_never_a_scratch_layout_file() {

		let Real = layout_file_name(None);
		assert_eq!(Real, "desktop-layout.json");
		let A = layout_file_name(Some(Path::new(r"C:\Temp\Fake Desktop")));
		let B = layout_file_name(Some(Path::new(r"c:/temp/fake desktop/")));
		let c = layout_file_name(Some(Path::new(r"C:\Temp\Other")));
		assert_ne!(A, Real);
		assert!(A.starts_with("desktop-layout-scratch-") && A.ends_with(".json"));
		assert_eq!(A, B, "the same folder written differently is the same file");
		assert_ne!(A, c, "another folder, another file");

	}

	#[test]
	fn a_folder_argument_makes_a_scratch_desktop_unless_it_is_not_a_folder_or_is_the_real_one() {

		let scratch = temp("mode");
		let Real = temp("real");
		let Public = temp("public");
		let (M, Note) = resolve_mode(&args(Some(&scratch)), Some(&Real), Some(&Public));
		assert_eq!((M, Note), (Mode::Scratch(scratch.clone()), None));
		assert_eq!(resolve_mode(&args(None), Some(&Real), Some(&Public)), (Mode::Real, None));
		let Sneaky = PathBuf::from(format!("{}\\", Real.display()));
		let (M, Note) = resolve_mode(&args(Some(&Sneaky)), Some(&Real), Some(&Public));
		assert_eq!(M, Mode::Real);
		assert!(Note.unwrap().contains("real Desktop"));
		let (M, _) = resolve_mode(&args(Some(&Public)), Some(&Real), Some(&Public));
		assert_eq!(M, Mode::Real, "the Public Desktop too");
		let (M, Note) = resolve_mode(&args(Some(&scratch.join("nope"))), Some(&Real), Some(&Public));
		assert_eq!(M, Mode::Real);
		assert!(Note.is_some());
		for D in [scratch, Real, Public] {
			let _ = std::fs::remove_dir_all(D);
		}

	}

	#[test]
	fn a_scratch_desktop_has_no_public_folder_and_no_virtual_items_and_stays_inside_its_folder() {

		let Dir = temp("scratch");
		std::fs::write(Dir.join("a.txt"), b"a").unwrap();
		std::fs::create_dir_all(Dir.join("Sub")).unwrap();
		let F = ScratchFolders { user: PathFolders { user: Some(Dir.clone()), public: None } };
		let mut Names: Vec<String> = F.list(FolderOrigin::User).unwrap().into_iter().map(|D| D.name).collect();
		Names.sort();
		assert_eq!(Names, ["Sub", "a.txt"]);
		assert_eq!(F.list(FolderOrigin::Public), Ok(Vec::new()), "an empty Public Desktop, not an unknown one: the listing counts as complete");
		assert_eq!(F.dir(FolderOrigin::Public), None);
		assert!(F.stat(FolderOrigin::Public, "a.txt").is_none());
		assert!(F.stat(FolderOrigin::User, "a.txt").is_some());
		let V = NoVirtuals.settings();
		assert!(V.shown().is_empty() && !V.desktop_disabled());
		let _ = std::fs::remove_dir_all(Dir);

	}

	#[test]
	fn loading_a_scratch_folder_uses_its_own_layout_file_beside_the_config_and_lists_only_its_contents() {

		let Dir = temp("load");
		let Cfg = temp("cfg");
		std::fs::write(Dir.join("one.txt"), b"1").unwrap();
		std::fs::write(Dir.join("two.txt"), b"2").unwrap();
		let L = load(&args(Some(&Dir)), Visibility::default(), Some(Cfg.clone()), |_| {});
		assert_eq!(L.backend.mode, Mode::Scratch(Dir.clone()));
		assert!(!L.backend.read_only);
		assert_eq!(L.backend.layout_path.parent(), Some(Cfg.as_path()));
		assert_ne!(L.backend.layout_path.file_name().unwrap(), "desktop-layout.json");
		assert_eq!(L.outcome, LoadOutcome::NoFile);
		let Got: Vec<String> = L.backend.items.items().into_iter().map(|I| I.id.to_string()).collect();
		assert_eq!(Got, ["u:one.txt", "u:two.txt"]);
		assert!(L.backend.items.listing().complete, "both folders count as listed");
		assert!(L.backend.specs.is_empty() || L.backend.canvas < L.backend.specs.len(), "the canvas index points at a monitor (or there is none)");
		drop(L);
		let _ = std::fs::remove_dir_all(Dir);
		let _ = std::fs::remove_dir_all(Cfg);

	}

	#[test]
	fn the_real_desktop_is_read_only_unless_writable() {

		let Cfg = temp("cfgreal");
		let L = load(&args(None), Visibility::default(), Some(Cfg.clone()), |_| {});
		assert_eq!(L.backend.mode, Mode::Real);
		assert!(L.backend.read_only);
		assert_eq!(L.backend.layout_path, Cfg.join("desktop-layout.json"));
		drop(L);
		let A = PreviewArgs { writable: true, ..Default::default() };
		let L = load(&A, Visibility::default(), Some(Cfg.clone()), |_| {});
		assert!(!L.backend.read_only);
		drop(L);
		let Missing = PreviewArgs { folder: Some(Cfg.join("not-there")), writable: true, ..Default::default() };
		let L = load(&Missing, Visibility::default(), Some(Cfg.clone()), |_| {});
		assert_eq!(L.backend.mode, Mode::Real);
		assert!(L.backend.read_only, "fail closed");
		drop(L);
		let _ = std::fs::remove_dir_all(Cfg);

	}

	#[test]
	fn a_scratch_folder_that_could_not_be_used_never_makes_the_real_desktop_writable() {

		let scratch = temp("failclosed");
		let Real = temp("failclosed-real");
		let Writable = |Folder: Option<&Path>| PreviewArgs { folder: Folder.map(Path::to_path_buf), writable: true, ..Default::default() };
		let Bad = Writable(Some(&scratch.join("deskk")));
		let (Mode, _) = resolve_mode(&Bad, Some(&Real), None);
		assert_eq!(Mode, Mode::Real);
		assert!(read_only_for(&Bad, &Mode), "asked for a scratch folder, got the real Desktop: stays protected");
		let Same = Writable(Some(&Real));
		let (Mode, _) = resolve_mode(&Same, Some(&Real), None);
		assert!(read_only_for(&Same, &Mode));
		let IsOk = Writable(Some(&scratch));
		let (Mode, _) = resolve_mode(&IsOk, Some(&Real), None);
		assert_eq!(Mode, Mode::Scratch(scratch.clone()));
		assert!(!read_only_for(&IsOk, &Mode));
		assert!(!read_only_for(&Writable(None), &Mode::Real));
		assert!(read_only_for(&args(None), &Mode::Real));
		for D in [scratch, Real] {
			let _ = std::fs::remove_dir_all(D);
		}

	}

	#[test]
	fn looking_at_the_real_desktop_writes_no_layout_file_until_something_is_arranged() {

		assert!(keeps_layout(true, false), "a scratch folder keeps its own file as it goes");
		assert!(!keeps_layout(false, false), "looking only: nothing is written");
		assert!(keeps_layout(false, true), "arranged: kept");
		assert!(keeps_layout(true, true));

	}

	#[test]
	fn a_hosted_view_keeps_the_real_layout_only_once_it_is_the_users() {

		assert!(hosted_keeps_layout(true, false), "a scratch folder keeps its own file");
		assert!(hosted_keeps_layout(false, true), "after the import, or an arrangement by the user");
		assert!(!hosted_keeps_layout(false, false), "the import failed: the sort order's placement is not written down as the user's layout");

	}

	#[test]
	fn arranging_the_real_desktop_settles_the_one_time_import_of_explorers_positions() {

		let mut Real = Store::default();
		assert!(!Real.imported_from_explorer);
		arranged_by_user(&mut Real, false);
		assert!(Real.imported_from_explorer, "the user's arrangement is not replaced by the import later");
		assert!(!Real.import_positions(&[], &[], false), "and the import now does nothing");
		let mut scratch = Store::default();
		arranged_by_user(&mut scratch, true);
		assert!(!scratch.imported_from_explorer);

	}

	#[test]
	fn the_monitor_option_picks_a_monitor_or_falls_back_to_the_first() {

		let Mk = |N: usize| (0..N).map(|I| MonitorInfo { device_key: format!("m{I}"), adapter_name: String::new(), rect: Default::default(), work: Default::default(), primary: I == 0, dpi: 96, scale_percent: 100 }).collect::<Vec<_>>();
		assert_eq!(pick_canvas(&Mk(2), None), 0);
		assert_eq!(pick_canvas(&Mk(2), Some(2)), 1);
		assert_eq!(pick_canvas(&Mk(2), Some(3)), 0, "no third monitor");
		assert_eq!(pick_canvas(&[], Some(1)), 0);

	}
}
