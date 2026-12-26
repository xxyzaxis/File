use std::path::{Path, PathBuf};

pub trait Disk {
	fn is_dir(&self, P: &Path) -> bool;
	fn is_file(&self, P: &Path) -> bool;
}

pub struct RealDisk;

impl Disk for RealDisk {
	fn is_dir(&self, P: &Path) -> bool {
		P.is_dir()
	}
	fn is_file(&self, P: &Path) -> bool {
		P.is_file()
	}
}

pub fn archive_split(Disk: &dyn Disk, path: &Path) -> Option<(PathBuf, PathBuf)> {

	if !may_hold_archive(path) {
		return None;
	}
	if Disk.is_dir(path) {
		return None;
	}
	let A = archive_named(path).find(|A| Disk.is_file(A))?;
	let Inner = path.strip_prefix(A).ok()?.to_path_buf();
	Some((A.to_path_buf(), Inner))

}

fn archive_named(path: &Path) -> impl Iterator<Item = &Path> {
	path.ancestors().take_while(|A| A.as_os_str().len() > 3).filter(|A| crate::archive_view::is_browsable(A))
}

pub fn may_hold_archive(path: &Path) -> bool {
	path.ancestors().take_while(|A| A.as_os_str().len() > 3).any(crate::archive_view::may_be_archive_name)
}

pub fn label_paths(path: &Path) -> Vec<PathBuf> {

	let mut Out: Vec<PathBuf> = Vec::new();
	let mut Acc = PathBuf::new();
	for Comp in path.components() {
		Acc.push(Comp.as_os_str());
		if !matches!(Comp, std::path::Component::RootDir) {
			Out.push(Acc.clone());
		}
	}
	for A in path.ancestors() {
		if !A.as_os_str().is_empty() && !Out.iter().any(|O| O == A) {
			Out.push(A.to_path_buf());
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::collections::HashSet;
	use std::sync::atomic::{AtomicUsize, Ordering};
	use std::time::{Duration, Instant};

	struct SlowDisk {
		delay: Duration,
		asked: AtomicUsize,
		dirs: HashSet<PathBuf>,
		files: HashSet<PathBuf>,
	}

	impl SlowDisk {
		fn new(DelayMs: u64) -> Self {
			Self { delay: Duration::from_millis(DelayMs), asked: AtomicUsize::new(0), dirs: HashSet::new(), files: HashSet::new() }
		}
		fn with_file(mut self, P: &str) -> Self {

			self.files.insert(PathBuf::from(P));
			self

		}
		fn with_dir(mut self, P: &str) -> Self {

			self.dirs.insert(PathBuf::from(P));
			self

		}
		fn asked(&self) -> usize {
			self.asked.load(Ordering::SeqCst)
		}
		fn touch(&self) {

			self.asked.fetch_add(1, Ordering::SeqCst);
			std::thread::sleep(self.delay);

		}
	}

	impl Disk for SlowDisk {
		fn is_dir(&self, P: &Path) -> bool {

			self.touch();
			self.dirs.contains(P)

		}
		fn is_file(&self, P: &Path) -> bool {

			self.touch();
			self.files.contains(P)

		}
	}

	#[test]
	fn a_slow_place_is_not_touched_to_learn_it_is_no_archive() {
		for P in [
			r"\\wsl.localhost\Ubuntu",
			r"\\wsl.localhost\Ubuntu\home\me\src",
			r"\\wsl$\docker-desktop\mnt",
			r"\\nas\share\photos\2024",
			r"C:\Users\me\Documents",
			r"D:\",
		] {
			let Disk = SlowDisk::new(150);
			let Began = Instant::now();
			let Got = archive_split(&Disk, Path::new(P));
			assert_eq!(Got, None, "{P}");
			assert_eq!(Disk.asked(), 0, "{P}: the disk was asked");
			assert!(Began.elapsed() < Duration::from_millis(100), "{P}: took {:?}", Began.elapsed());
		}
	}

	#[test]
	fn a_path_into_an_archive_still_splits() {

		let Disk = SlowDisk::new(0).with_file(r"C:\data\x.zip");
		let Got = archive_split(&Disk, Path::new(r"C:\data\x.zip\in\a.txt"));
		assert_eq!(Got, Some((PathBuf::from(r"C:\data\x.zip"), PathBuf::from(r"in\a.txt"))));
		let Got = archive_split(&Disk, Path::new(r"C:\data\x.zip"));
		assert_eq!(Got, Some((PathBuf::from(r"C:\data\x.zip"), PathBuf::new())));

	}

	#[test]
	fn a_folder_that_is_named_like_an_archive_is_a_folder() {

		let Disk = SlowDisk::new(0).with_dir(r"C:\data\x.zip");
		assert_eq!(archive_split(&Disk, Path::new(r"C:\data\x.zip")), None);
		let Disk = SlowDisk::new(0);
		assert_eq!(archive_split(&Disk, Path::new(r"C:\data\y.7z\in")), None);

	}

	#[test]
	fn the_names_alone_tell_what_may_hold_an_archive() {

		assert!(!may_hold_archive(Path::new(r"\\wsl.localhost\Ubuntu\home\me")));
		assert!(!may_hold_archive(Path::new(r"C:\")));
		assert!(may_hold_archive(Path::new(r"C:\data\x.zip")));
		assert!(may_hold_archive(Path::new(r"\\wsl.localhost\Ubuntu\home\me\x.tar.gz\inner")));
		assert!(may_hold_archive(Path::new(r"C:\data\x.7z.001")));
		assert!(may_hold_archive(Path::new(r"C:\data\backup.001\sub")));

	}

	#[test]
	fn the_answers_are_those_of_the_first_version() {

		fn first_version(Disk: &dyn Disk, path: &Path) -> Option<(PathBuf, PathBuf)> {

			if Disk.is_dir(path) {
				return None;
			}
			for A in path.ancestors() {
				if A.as_os_str().len() <= 3 {
					break;
				}
				if crate::archive_view::is_browsable(A) && Disk.is_file(A) {
					let Inner = path.strip_prefix(A).ok()?.to_path_buf();
					return Some((A.to_path_buf(), Inner));
				}
			}
			None

		}
		let Disk = SlowDisk::new(0)
			.with_file(r"C:\a\one.zip")
			.with_file(r"C:\a\two.7z")
			.with_dir(r"C:\a\three.zip")
			.with_dir(r"C:\a\three.zip\deep")
			.with_file(r"C:\a\two.7z\inner.zip")
			.with_file(r"C:\a\plain.txt")
			.with_dir(r"C:\a\plain");
		for P in [
			r"C:\a\one.zip",
			r"C:\a\one.zip\x\y",
			r"C:\a\two.7z\inner.zip\z",
			r"C:\a\two.7z",
			r"C:\a\three.zip",
			r"C:\a\three.zip\deep",
			r"C:\a\three.zip\deep\file.iso",
			r"C:\a\plain.txt",
			r"C:\a\plain",
			r"C:\a\missing",
			r"C:\a\missing.rar\q",
			r"C:\",
			r"C:",
			r"\\nas\share\x.zip\a",
			r"",
		] {
			let P = Path::new(P);
			assert_eq!(archive_split(&Disk, P), first_version(&Disk, P), "{P:?}");
		}

	}

	#[cfg(windows)]
	#[test]
	fn a_split_volume_name_is_never_opened_by_the_name_checks() {

		use std::os::windows::fs::OpenOptionsExt;
		let D = std::env::temp_dir().join(format!("fw-nav-vol-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		let Bare = D.join("img.001");
		let Named = D.join("set.7z.001");
		for F in [&Bare, &Named] {
			std::fs::write(F, b"PK\x03\x04 and some more bytes").unwrap();
		}
		let _hold: Vec<std::fs::File> =
			[&Bare, &Named].iter().map(|F| std::fs::OpenOptions::new().read(true).share_mode(0).open(F).unwrap()).collect();
		assert!(std::fs::File::open(&Bare).is_err(), "the lock does not hold: the test would prove nothing");
		assert!(!crate::archive_view::is_browsable(&Bare));
		assert!(may_hold_archive(&Bare));
		assert!(may_hold_archive(&Bare.join("inside")));
		assert!(crate::archive_view::is_browsable_path_by_name(&Named));
		assert!(crate::archive_view::is_browsable_path_by_name(&Named.join("inside")));
		assert!(!crate::archive_view::is_browsable_path_by_name(&Bare));
		drop(_hold);
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn the_folders_a_breadcrumb_asks_for() {

		let Got = label_paths(Path::new(r"C:\Users\demo"));
		assert_eq!(Got, vec![PathBuf::from("C:"), PathBuf::from(r"C:\Users"), PathBuf::from(r"C:\Users\demo"), PathBuf::from(r"C:\")]);
		let Got = label_paths(Path::new(r"\\wsl.localhost\Ubuntu\home"));
		assert!(Got.contains(&PathBuf::from(r"\\wsl.localhost\Ubuntu\home")));
		assert_eq!(label_paths(Path::new("")), Vec::<PathBuf>::new());

	}

	const FORBIDDEN: [&str; 20] = [
		".is_dir()",
		".is_file()",
		".exists()",
		".metadata()",
		"fs::metadata(",
		"symlink_metadata(",
		"canonicalize(",
		"read_dir(",
		"fs::read(",
		"File::open(",
		"GetFileAttributes",
		"GetDiskFreeSpace",
		"GetVolumeInformation",
		"GetDriveType",
		"archive_view::split(",
		"archive_view::split_inside(",
		"archive_view::is_browsable(",
		"archive_view::is_browsable_path(",
		"folder_label(",
		"is_dir_bounded(",
	];

	fn offenders(Body: &str) -> Vec<&'static str> {
		FORBIDDEN.iter().copied().filter(|Bad| Body.contains(Bad)).collect()
	}

	fn body_of(Src: &str, Head: &str) -> String {

		let Src = Src.replace("\r\n", "\n");
		let I = Src.find(Head).unwrap_or_else(|| panic!("{Head:?} is gone: update this test"));
		let LineStart = Src[..I].rfind('\n').map_or(0, |n| n + 1);
		let Line = &Src[LineStart..];
		let Indent = Line.len() - Line.trim_start().len();
		let Close = format!("\n{}}}\n", "\t".repeat(Indent));
		let End = Src[I..].find(&Close).map_or(Src.len(), |E| I + E + Close.len());
		assert!(End < Src.len(), "{Head:?}: the end of the function was not found");
		Src[I..End].to_string()

	}

	#[test]
	fn the_detector_finds_the_calls_that_froze_the_window() {

		let OldStartWatch = "let patchable = crate::archive_view::split(&path).is_none();";
		let OldBreadcrumb = "let label = match fw_win::localized::folder_label(&acc, None) {";
		let OldTitle = "if let Some(l) = fw_win::localized::folder_label(p, None) {";
		let OldIcon = "Location::Path(p) if crate::archive_view::is_browsable_path(p) => L::FileArchive,";
		for Old in [OldStartWatch, OldBreadcrumb, OldTitle, OldIcon] {
			assert!(!offenders(Old).is_empty(), "{Old}");
		}
		assert!(offenders("let Patchable = !crate::nav_touch::may_hold_archive(&path);").is_empty());
		assert!(offenders("match fw_win::localized::label_if_known(&acc) {").is_empty());

	}

	#[test]
	fn the_functions_of_a_click_do_not_touch_the_disk() {

		let FolderView = include_str!("folder_view.rs");
		let Workspace = include_str!("workspace.rs");
		let Heads: [(&str, &str, &str); 14] = [
			("folder_view", FolderView, "pub fn navigate(&mut self, To: Location"),
			("folder_view", FolderView, "pub fn back(&mut self"),
			("folder_view", FolderView, "pub fn up(&mut self"),
			("folder_view", FolderView, "\tfn load(&mut self"),
			("folder_view", FolderView, "fn start_watch(&mut self"),
			("folder_view", FolderView, "fn warm_labels(&self"),
			("folder_view", FolderView, "fn apply_folder_layout(&mut self"),
			("folder_view", FolderView, "pub fn tab_icon(&self"),
			("folder_view", FolderView, "pub fn title(&self"),
			("folder_view", FolderView, "fn render_home(&mut self"),
			("workspace", Workspace, "\tfn navigate(&mut self, Loc: Location"),
			("workspace", Workspace, "fn render_breadcrumb(&mut self"),
			("workspace", Workspace, "fn breadcrumbs("),
			("workspace", Workspace, "fn update_jump_list("),
		];
		for (File, Src, Head) in Heads {
			let Body = body_of(Src, Head);
			let Bad = offenders(&Body);
			assert!(Bad.is_empty(), "{File}: `{}` asks the disk on the UI thread with {Bad:?}", Head.trim());
		}
		let Item = body_of(Workspace, "\tfn sidebar_item_with_shell_icon(\n");
		assert!(offenders(&Item).is_empty(), "workspace: sidebar_item asks the disk on the UI thread with {:?}", offenders(&Item));

	}
}

#[cfg(test)]
mod probe {
	use std::path::{Path, PathBuf};
	use std::time::Instant;

	fn ms(T: Instant) -> f64 {
		T.elapsed().as_secs_f64() * 1000.0
	}

	#[test]
	#[ignore]
	fn what_the_click_path_costs() {

		let Slow = std::env::var("FW_PROBE_SLOW").unwrap_or_else(|_| r"\\fw-nav-probe-no-such-host\share\dir\sub".into());
		let Slow = PathBuf::from(Slow);
		let Local = std::env::temp_dir();
		for (Name, P) in [("slow", Slow.as_path()), ("local", Local.as_path())] {
			for Round in ["first", "second"] {
				let T = Instant::now();
				let R = crate::archive_view::split(P);
				println!("{Name:5} {Round:6} archive_view::split           {:9.2} ms  -> {}", ms(T), R.is_some());
				let T = Instant::now();
				for Q in super::label_paths(P) {
					let _ = fw_win::localized::label_if_known(&Q);
				}
				println!("{Name:5} {Round:6} localized::label_if_known (UI)  {:9.3} ms", ms(T));
				let T = Instant::now();
				let mut Acc = PathBuf::new();
				for c in P.components() {
					Acc.push(c.as_os_str());
					let _ = fw_win::localized::folder_label(&Acc, None);
				}
				println!("{Name:5} {Round:6} localized::folder_label x{}   {:9.2} ms", P.components().count(), ms(T));
				let T = Instant::now();
				let _ = crate::archive_view::is_browsable_path(P);
				let _ = super::may_hold_archive(P);
				let _ = fw_win::network::server_root(P);
				let _ = fw_win::ftp::is_ftp(P);
				let _ = fw_core::history::Location::Path(P.to_path_buf()).cleaned();
				println!("{Name:5} {Round:6} name-only checks              {:9.2} ms", ms(T));
			}
		}

	}

	#[test]
	#[ignore]
	fn big_local_folder() {

		let n: usize = std::env::var("FW_PROBE_FILES").ok().and_then(|V| V.parse().ok()).unwrap_or(100_000);
		let Dir = std::env::temp_dir().join(format!("fw-nav-probe-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let T = Instant::now();
		std::thread::scope(|S| {
			for Part in 0..8 {
				let Dir = &Dir;
				S.spawn(move || {
					for I in (Part..n).step_by(8) {
						std::fs::write(Dir.join(format!("file-{I:06}.txt")), b"").unwrap();
					}
				});
			}
		});
		println!("made {n} files in {:.0} ms", ms(T));
		for Round in 0..3 {
			let T = Instant::now();
			let mut Count = 0usize;
			fw_win::list_dir(&Dir, 512, &|| false, &mut |B| Count += B.len()).unwrap();
			let List = ms(T);
			let T = Instant::now();
			let _ = crate::archive_view::split(&Dir);
			let Split = ms(T);
			let T = Instant::now();
			let _ = crate::archive_view::split(&Dir.join("file-000001.txt"));
			let SplitFile = ms(T);
			println!("round {Round}: listed {Count} in {List:.1} ms; split(folder) {Split:.3} ms; split(file in it) {SplitFile:.3} ms");
		}
		std::fs::remove_dir_all(&Dir).unwrap();
		let _ = Path::new("");

	}
}
