use std::path::PathBuf;

use fw_ui::IconName as L;
use gpui::*;
use fw_win::{Drive, DriveKind, KnownFolder};

pub const DRIVE_PLACE_ICONS: [(&str, L, &str); 11] = {
	[
		("folder", L::Folder, "Klasör"),
		("drive", L::HardDrive, "Disk"),
		("server", L::Server, "Sunucu"),
		("cloud", L::Cloud, "Bulut"),
		("usb", L::Usb, "USB"),
		("music", L::Music, "Müzik"),
		("image", L::Image, "Resimler"),
		("camera", L::Camera, "Kamera"),
		("code", L::Code, "Kod"),
		("home", L::House, "Ev"),
		("star", L::Star, "Yıldız"),
	]
};

pub fn drive_place_icon(path: &std::path::Path, Cx: &gpui::App) -> Option<L> {

	let Key = Cx.global::<crate::settings::Settings>().drive_place_icons.iter().find(|(p, _)| p == path).map(|(_, K)| K.clone())?;
	DRIVE_PLACE_ICONS.iter().find(|(K, _, _)| *K == Key).map(|(_, Icon, _)| *Icon)

}

pub fn set_drive_place_icon(path: std::path::PathBuf, Key: &'static str, Cx: &mut gpui::App) {
	crate::settings::update(Cx, move |S| {
		S.drive_place_icons.retain(|(p, _)| *p != path);
		if Key != "folder" {
			S.drive_place_icons.push((path, Key.to_string()));
		}
	});
}

pub fn pin_labels(Pins: &[(String, &std::path::Path)]) -> Vec<String> {
	Pins.iter()
		.map(|(Title, path)| {
			let Shared = Pins.iter().filter(|(t, _)| t == Title).count() > 1;
			match path.parent().and_then(|p| p.file_name()).filter(|_| Shared) {
				Some(Parent) => format!("{Title} ({})", Parent.to_string_lossy()),
				None => Title.clone(),
			}
		})
		.collect()
}

pub fn pin_title(Pin: &Pinned, Names: &[(PathBuf, String)]) -> String {
	if let Some((_, Name)) = Names.iter().find(|(p, _)| *p == Pin.path) {
		Name.clone()
	} else if Pin.title == fw_core::history::pin_name(&Pin.path) {
		fw_win::localized::label_if_known(&Pin.path).map_or_else(|| Pin.title.clone(), |L| L.to_string())
	} else {
		crate::i18n::td(&Pin.title)
	}
}

#[cfg(test)]
mod pin_label_tests {
	use std::path::Path;

	#[test]
	fn only_names_shared_by_two_pins_get_their_parent() {

		let Pins = [("work".to_string(), Path::new(r"C:\Clients\work")), ("work".to_string(), Path::new(r"D:\Projects\work")), ("Music".to_string(), Path::new(r"C:\Users\a\Music"))];
		assert_eq!(super::pin_labels(&Pins), ["work (Clients)", "work (Projects)", "Music"]);
		let Roots = [("D:".to_string(), Path::new(r"D:\")), ("D:".to_string(), Path::new(r"D:\"))];
		assert_eq!(super::pin_labels(&Roots), ["D:", "D:"]);

	}

	#[test]
	fn a_pin_named_after_its_folder_keeps_that_name() {

		let Pin = super::Pinned { title: "Test".to_string(), path: std::path::PathBuf::from(r"C:\work\Test"), icon: super::L::Folder, shell_icon: None };
		assert_eq!(super::pin_title(&Pin, &[]), "Test");

	}

	#[test]
	fn a_pin_shows_the_name_the_user_gave_it() {

		let At = |p: &str| std::path::PathBuf::from(p);
		let Pin = super::Pinned { title: "2026-Q4".to_string(), path: At(r"C:\work\2026-Q4"), icon: super::L::Folder, shell_icon: None };
		let Names = super::with_pin_name(&[], &Pin.path, "  Reports ");
		assert_eq!(super::pin_title(&Pin, &Names), "Reports");
		let Names = super::with_pin_name(&Names, &Pin.path, "Accounts");
		assert_eq!(Names, [(Pin.path.clone(), "Accounts".to_string())]);
		assert!(super::with_pin_name(&Names, &Pin.path, " ").is_empty());
		assert_eq!(super::pin_names_after(&Names, &At(r"C:\work"), Some(&At(r"D:\old"))).unwrap(), [(At(r"D:\old\2026-Q4"), "Accounts".to_string())]);
		assert_eq!(super::pin_names_after(&Names, &Pin.path, None).unwrap(), []);
		assert!(super::pin_names_after(&Names, &At(r"C:\other"), None).is_none(), "nothing to save");

	}

	#[test]
	fn a_localized_pin_can_be_renamed_to_its_folder_name() {

		let At = |p: &str| std::path::PathBuf::from(p);
		let path = At(r"C:\Users\u\Downloads");
		let Kept = super::typed_pin_name("Downloads", "Pobrane");
		let Names = super::with_pin_name(&[], &path, Kept);
		assert_eq!(Names, [(path.clone(), "Downloads".to_string())]);
		assert_eq!(super::typed_pin_name("  Pobrane  ", "Pobrane"), "");
		assert!(super::with_pin_name(&Names, &path, super::typed_pin_name("Pobrane", "Pobrane")).is_empty());

	}

	#[test]
	fn user_folders_are_in_the_order_of_their_names() {

		let mut Fr = ["Bureau", "Téléchargements", "Documents", "Images", "Musique", "Vidéos"];
		Fr.sort_by(|A, B| fw_win::dock::startlist::compare(A, B, false));
		assert_eq!(Fr, ["Bureau", "Documents", "Images", "Musique", "Téléchargements", "Vidéos"]);
		let mut Tr = ["Masaüstü", "İndirilenler", "Belgeler", "Resimler", "Müzik", "Videolar"];
		Tr.sort_by(|A, B| fw_win::dock::startlist::compare(A, B, true));
		assert_eq!(Tr, ["Belgeler", "İndirilenler", "Masaüstü", "Müzik", "Resimler", "Videolar"]);

	}
}

pub fn drive_name(D: &Drive) -> String {

	#[cfg(target_os = "linux")]
	if D.label.is_empty() && D.root == std::path::Path::new("/") {
		return crate::t!("Dosya sistemi").to_string();
	}
	if D.label.is_empty() {
		let Kind = match D.kind {
			DriveKind::Removable => crate::t!("USB Sürücü"),
			DriveKind::Network => crate::t!("Ağ Sürücüsü"),
			DriveKind::Optical => crate::t!("DVD Sürücü"),
			_ => crate::t!("Yerel Disk"),
		};
		format!("{Kind} ({}:)", D.letter)
	} else {
		D.display_name()
	}

}

pub fn drive_name_letter_first(D: &Drive) -> String {

	let Name = if D.label.trim().is_empty() {
		match D.kind {
			DriveKind::Removable => crate::t!("USB Sürücü"),
			DriveKind::Network => crate::t!("Ağ Sürücüsü"),
			DriveKind::Optical => crate::t!("DVD Sürücü"),
			_ => crate::t!("Yerel Disk"),
		}
		.to_string()
	} else {
		D.label.trim().to_string()
	};
	format!("{}:  {Name}", D.letter.to_ascii_uppercase())

}

pub fn sorted_by_letter(Drives: &[Drive]) -> Vec<&Drive> {

	let mut V: Vec<&Drive> = Drives.iter().collect();
	V.sort_by_key(|D| D.letter.to_ascii_uppercase());
	V

}

pub fn is_google_drive_mount(D: &Drive) -> bool {
	cfg!(windows) && matches_google_drive_mount(D.kind, D.external, &D.fs, &D.label)
}

fn matches_google_drive_mount(Kind: DriveKind, External: bool, Fs: &str, Label: &str) -> bool {
	Kind == DriveKind::Fixed && !External && Fs.eq_ignore_ascii_case("FAT32") && Label.trim().eq_ignore_ascii_case("Google Drive")
}

#[cfg(test)]
mod google_drive_mount_tests {
	use super::{DriveKind, matches_google_drive_mount};

	#[test]
	fn recognizes_the_google_mount_without_a_drive_letter() {

		assert!(matches_google_drive_mount(DriveKind::Fixed, false, "FAT32", "Google Drive"));
		assert!(matches_google_drive_mount(DriveKind::Fixed, false, "fat32", " Google Drive "));

	}

	#[test]
	fn preserves_capacity_for_ordinary_volumes() {

		assert!(!matches_google_drive_mount(DriveKind::Fixed, false, "FAT32", "DATA"));
		assert!(!matches_google_drive_mount(DriveKind::Fixed, false, "NTFS", "Google Drive"));
		assert!(!matches_google_drive_mount(DriveKind::Fixed, true, "FAT32", "Google Drive"));
		assert!(!matches_google_drive_mount(DriveKind::Removable, false, "FAT32", "Google Drive"));
		assert!(!matches_google_drive_mount(DriveKind::Network, false, "FAT32", "Google Drive"));
		assert!(!matches_google_drive_mount(DriveKind::Fixed, false, "", "Google Drive"));

	}
}

pub fn drive_icon_names(Kind: DriveKind) -> &'static [&'static str] {
	match Kind {
		DriveKind::Removable => &["drive-removable-media", "drive-harddisk-usb", "drive-harddisk"],
		DriveKind::Network => &["network-server", "folder-remote"],
		DriveKind::Optical => &["drive-optical", "drive-cdrom"],
		DriveKind::Fixed | DriveKind::RamDisk | DriveKind::Unknown => &["drive-harddisk", "drive-harddisk-system"],
	}
}

#[derive(Clone)]
pub struct Pinned {
	pub title: String,
	pub path: PathBuf,
	pub icon: L,
	pub shell_icon: Option<String>,
}

#[derive(Clone)]
pub struct Recent {
	pub name: String,
	pub target: PathBuf,
	pub used_ms: i64,
	pub is_dir: bool,
	pub size: Option<u64>,
	pub created_ms: Option<i64>,
}

pub fn toggle_drive_place(path: PathBuf, Cx: &mut gpui::App) {
	crate::settings::update(Cx, |S| {
		if let Some(I) = S.drive_places.iter().position(|p| *p == path) {
			S.drive_places.remove(I);
		} else {
			S.drive_places.push(path);
		}
	});
}

fn load_recent(Limit: usize) -> Vec<Recent> {

	let mut All = windows_recent(Limit);
	#[cfg(target_os = "linux")]
	All.extend(desktop_recent(Limit));
	if RECENT_ARRIVALS.load(std::sync::atomic::Ordering::Relaxed) {
		All.extend(recent_downloads(Limit));
		All.extend(arrivals());
	}
	merge_recent(All, Limit)

}

pub static RECENT_ARRIVALS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn merge_recent(mut All: Vec<Recent>, Limit: usize) -> Vec<Recent> {

	All.sort_by(|A, B| B.used_ms.cmp(&A.used_ms));
	let mut Out: Vec<Recent> = Vec::with_capacity(Limit);
	for R in All {
		if !Out.iter().any(|O| O.target == R.target) {
			Out.push(R);
		}
		if Out.len() >= Limit {
			break;
		}
	}
	Out

}

fn recent_without(Items: Vec<Recent>, Removed: &[(std::path::PathBuf, i64)]) -> Vec<Recent> {

	if Removed.is_empty() {
		return Items;
	}
	Items.into_iter().filter(|R| !Removed.iter().any(|(p, At)| p == &R.target && R.used_ms <= *At)).collect()

}

pub(crate) fn recent_without_pub(Items: Vec<Recent>, Removed: &[(std::path::PathBuf, i64)]) -> Vec<Recent> {
	recent_without(Items, Removed)
}

pub(crate) fn now_ms_pub() -> i64 {
	ms_of(std::time::SystemTime::now())
}

fn ms_of(t: std::time::SystemTime) -> i64 {
	t.duration_since(std::time::UNIX_EPOCH).map(|D| D.as_millis() as i64).unwrap_or(0)
}

fn recent_probe_allowed(p: &std::path::Path) -> bool {
	!fw_win::fastcopy::on_wsl(p)
}

fn recent_downloads(Limit: usize) -> Vec<Recent> {

	let Some(Dir) = fw_win::known::KnownFolder::Downloads.path() else { return Vec::new() };
	if !recent_probe_allowed(&Dir) {
		return Vec::new();
	}
	let Since = ms_of(std::time::SystemTime::now()) - 14i64 * 86_400_000;
	let mut Out = arrived_in(&Dir, Since);
	Out.sort_by(|A, B| B.used_ms.cmp(&A.used_ms));
	Out.truncate(Limit);
	Out

}

fn arrived_in(Dir: &std::path::Path, Since: i64) -> Vec<Recent> {

	let mut Out = Vec::new();
	let Ok(Rd) = std::fs::read_dir(Dir) else { return Out };
	let mut Folders = Vec::new();
	for E in Rd.flatten().take(2000usize) {
		let Ok(Meta) = E.metadata() else { continue };
		if Meta.is_dir() {
			if !Meta.file_type().is_symlink() && Meta.modified().is_ok_and(|t| ms_of(t) >= Since) {
				Folders.push(E.path());
			}
			continue;
		}
		if let Some(R) = arrived_file(&E, &Meta, Since) {
			Out.push(R);
		}
	}
	for folder in Folders {
		let Ok(Rd) = std::fs::read_dir(&folder) else { continue };
		for E in Rd.flatten().take(2000usize) {
			let Ok(Meta) = E.metadata() else { continue };
			if !Meta.is_dir()
				&& let Some(R) = arrived_file(&E, &Meta, Since)
			{
				Out.push(R);
			}
		}
	}
	Out

}

fn arrived_file(E: &std::fs::DirEntry, Meta: &std::fs::Metadata, Since: i64) -> Option<Recent> {

	let Name = E.file_name().to_string_lossy().into_owned();
	let Ext = Name.rsplit_once('.').map(|(_, X)| X.to_ascii_lowercase()).unwrap_or_default();
	if matches!(Ext.as_str(), "crdownload" | "part" | "tmp" | "partial" | "download") || Name.eq_ignore_ascii_case("desktop.ini") {
		return None;
	}
	let At = ms_of(Meta.created().or_else(|_| Meta.modified()).ok()?);
	(At >= Since).then(|| Recent {
		name: Name,
		target: E.path(),
		used_ms: At,
		is_dir: false,
		size: Some(Meta.len()),
		created_ms: Meta.created().ok().map(ms_of),
	})

}

#[cfg(test)]
mod arrived_tests {
	#[test]
	fn the_recent_list_never_probes_a_wsl_path_on_its_own() {

		use std::path::Path;
		assert!(!super::recent_probe_allowed(Path::new(r"\\wsl.localhost\Debian\home\me\a.kmz")));
		assert!(!super::recent_probe_allowed(Path::new(r"\\wsl$\Debian\home")));
		assert!(!super::recent_probe_allowed(Path::new(r"\\?\UNC\wsl.localhost\Debian\x")));
		assert!(super::recent_probe_allowed(Path::new(r"C:\Users\me\Downloads\a.pdf")));
		assert!(super::recent_probe_allowed(Path::new(r"\\nas\share\a.pdf")));

	}

	#[test]
	fn files_in_downloads_and_in_its_folders_one_level_down_count_and_deeper_ones_do_not() {

		let Root = std::env::temp_dir().join(format!("fw-arrived-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(Root.join("Nectarlink").join("deeper")).unwrap();
		std::fs::write(Root.join("a.pdf"), b"x").unwrap();
		std::fs::write(Root.join("b.crdownload"), b"x").unwrap();
		std::fs::write(Root.join("Nectarlink").join("photo.jpg"), b"x").unwrap();
		std::fs::write(Root.join("Nectarlink").join("deeper").join("far.jpg"), b"x").unwrap();
		let mut Names: Vec<String> = super::arrived_in(&Root, 0).into_iter().map(|R| R.name).collect();
		Names.sort();
		assert_eq!(Names, ["a.pdf", "photo.jpg"], "a download being written and a file two levels down are not counted");
		assert!(super::arrived_in(&Root, i64::MAX).is_empty());
		let _ = std::fs::remove_dir_all(&Root);

	}
}

static ARRIVALS: std::sync::Mutex<Option<Vec<(PathBuf, i64)>>> = std::sync::Mutex::new(None);

fn arrivals_file() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("arrivals.json"))
}

fn with_arrivals<T>(F: impl FnOnce(&mut Vec<(PathBuf, i64)>) -> T) -> T {

	let mut G = ARRIVALS.lock().unwrap_or_else(|E| E.into_inner());
	let List = G.get_or_insert_with(|| {
		arrivals_file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<Vec<(PathBuf, i64)>>(&t).ok()).unwrap_or_default()
	});
	F(List)

}

pub fn note_arrivals(Items: &[PathBuf]) {

	if Items.is_empty() {
		return;
	}
	let Now = ms_of(std::time::SystemTime::now());
	let Text = with_arrivals(|List| {
		List.retain(|(p, _)| !Items.contains(p));
		List.extend(Items.iter().map(|p| (p.clone(), Now)));
		List.sort_by(|A, B| B.1.cmp(&A.1));
		List.truncate(60usize);
		serde_json::to_string(List).ok()
	});
	if let (Some(t), Some(p)) = (Text, arrivals_file()) {
		let _ = std::fs::write(p, t);
	}

}

fn arrivals() -> Vec<Recent> {

	let Since = ms_of(std::time::SystemTime::now()) - 14i64 * 86_400_000;
	let List = with_arrivals(|L| L.clone());
	List.into_iter()
		.filter(|(_, At)| *At >= Since)
		.filter(|(p, _)| recent_probe_allowed(p))
		.filter_map(|(p, At)| {
			let Meta = std::fs::metadata(&p).ok()?;
			Some(Recent {
				name: p.file_name()?.to_string_lossy().into_owned(),
				target: p,
				used_ms: At,
				is_dir: Meta.is_dir(),
				size: (!Meta.is_dir()).then(|| Meta.len()),
				created_ms: Meta.created().ok().map(ms_of),
			})
		})
		.collect()

}

static LINK_TARGETS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, (std::time::SystemTime, Option<PathBuf>)>>> = std::sync::LazyLock::new(Default::default);

fn cached_target(
	Cache: &mut std::collections::HashMap<PathBuf, (std::time::SystemTime, Option<PathBuf>)>,
	Link: &std::path::Path,
	Written: std::time::SystemTime,
	Read: impl FnOnce(&std::path::Path) -> Option<PathBuf>,
) -> Option<PathBuf> {

	if let Some((At, Target)) = Cache.get(Link)
		&& *At == Written
	{
		return Target.clone();
	}
	let Target = Read(Link);
	Cache.insert(Link.to_path_buf(), (Written, Target.clone()));
	Target

}

#[cfg(test)]
mod link_cache_tests {
	use super::cached_target;
	use std::path::{Path, PathBuf};
	use std::time::{Duration, SystemTime};

	#[test]
	fn a_link_is_read_once_until_it_is_written_again() {

		let mut Cache = Default::default();
		let T0 = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
		let Link = Path::new(r"C:\r\a.lnk");
		let mut Reads = 0;
		let mut Ask = |Cache: &mut _, At, Answer: Option<&str>| {
			cached_target(Cache, Link, At, |_| {
				Reads += 1;
				Answer.map(PathBuf::from)
			})
		};
		assert_eq!(Ask(&mut Cache, T0, Some(r"D:\x")), Some(PathBuf::from(r"D:\x")));
		assert_eq!(Ask(&mut Cache, T0, Some(r"D:\other")), Some(PathBuf::from(r"D:\x")), "not asked again");
		assert_eq!(Ask(&mut Cache, T0 + Duration::from_secs(1), Some(r"D:\y")), Some(PathBuf::from(r"D:\y")), "written again");
		assert_eq!(Ask(&mut Cache, T0 + Duration::from_secs(2), None), None);
		assert_eq!(Ask(&mut Cache, T0 + Duration::from_secs(2), Some(r"D:\z")), None, "a link that named nothing is not asked again either");
		assert_eq!(Reads, 3);

	}
}

fn windows_recent(Limit: usize) -> Vec<Recent> {

	let Some(Dir) = dirs::data_dir().map(|D| D.join("Microsoft").join("Windows").join("Recent")) else {
		return Vec::new();
	};
	let Ok(Rd) = std::fs::read_dir(&Dir) else { return Vec::new() };
	let mut Links: Vec<(std::time::SystemTime, PathBuf)> = Rd
		.filter_map(|E| E.ok())
		.filter(|E| E.path().extension().is_some_and(|X| X.eq_ignore_ascii_case("lnk")))
		.filter_map(|E| Some((E.metadata().ok()?.modified().ok()?, E.path())))
		.collect();
	Links.sort_by(|A, B| B.0.cmp(&A.0));
	Links.truncate(Limit * 3);
	let mut Cache = LINK_TARGETS.lock().unwrap_or_else(|p| p.into_inner());
	Cache.retain(|K, _| Links.iter().any(|(_, L)| L == K));
	let mut Out: Vec<Recent> = Vec::new();
	for (t, Link) in Links {
		let Some(Target) = cached_target(&mut Cache, &Link, t, |L| fw_win::shortcut::resolve(L).ok().map(|I| I.target)) else { continue };
		if Target.as_os_str().is_empty() || !recent_probe_allowed(&Target) || Out.iter().any(|R| R.target == Target) {
			continue;
		}
		let Ok(Meta) = std::fs::metadata(&Target) else { continue };
		Out.push(Recent {
			name: Target.file_name().map_or_else(|| Target.display().to_string(), |N| N.to_string_lossy().into_owned()),
			target: Target,
			used_ms: t.duration_since(std::time::UNIX_EPOCH).map(|D| D.as_millis() as i64).unwrap_or(0),
			is_dir: Meta.is_dir(),
			size: (!Meta.is_dir()).then(|| Meta.len()),
			created_ms: Meta.created().ok().map(ms_of),
		});
		if Out.len() >= Limit {
			break;
		}
	}
	Out

}

#[cfg(target_os = "linux")]
fn desktop_recent(Limit: usize) -> Vec<Recent> {

	let mut Out = Vec::new();
	for (Target, UsedMs) in fw_win::recent::items(Limit * 3) {
		if !recent_probe_allowed(&Target) {
			continue;
		}
		let Ok(Meta) = std::fs::metadata(&Target) else { continue };
		Out.push(Recent {
			name: Target.file_name().map_or_else(|| Target.display().to_string(), |N| N.to_string_lossy().into_owned()),
			target: Target,
			used_ms: UsedMs,
			is_dir: Meta.is_dir(),
			size: (!Meta.is_dir()).then(|| Meta.len()),
			created_ms: Meta.created().ok().map(ms_of),
		});
		if Out.len() >= Limit {
			break;
		}
	}
	Out

}

fn same_recent(A: &[Recent], B: &[Recent]) -> bool {
	A.len() == B.len()
		&& A.iter()
			.zip(B)
			.all(|(X, Y)| X.target == Y.target && X.used_ms == Y.used_ms && X.is_dir == Y.is_dir && X.size == Y.size && X.created_ms == Y.created_ms)
}

fn same_folder(A: &std::path::Path, B: &std::path::Path) -> bool {

	let Plain = |p: &std::path::Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
	Plain(A) == Plain(B)

}

fn google_drive_candidates(Present: &[char], Home: Option<&std::path::Path>, Installed: bool) -> Vec<PathBuf> {

	let mut Out: Vec<PathBuf> = Present.iter().map(|L| PathBuf::from(format!("{L}:\\My Drive"))).collect();
	if Installed {
		for Name in ["My Drive", "Google Drive"] {
			Out.extend(Home.map(|h| h.join(Name)));
			Out.extend(Present.iter().map(|L| PathBuf::from(format!("{L}:\\{Name}"))));
		}
	}
	Out

}

#[cfg(test)]
mod google_drive_tests {
	use super::google_drive_candidates;
	use std::path::{Path, PathBuf};

	#[test]
	fn a_folder_on_another_drive_and_a_virtual_drive_of_any_letter_are_candidates() {

		let c = google_drive_candidates(&['C', 'D', 'P'], Some(Path::new("C:\\Users\\u")), true);
		assert!(c.contains(&PathBuf::from("D:\\Google Drive")), "{c:?}");
		assert!(c.contains(&PathBuf::from("P:\\My Drive")), "a stream drive is not always G:");
		assert!(c.contains(&PathBuf::from("C:\\Users\\u\\Google Drive")));
		assert!(!c.contains(&PathBuf::from("E:\\Google Drive")), "a drive that is not there is not tried");

	}

	#[test]
	fn without_the_app_only_the_virtual_drive_folder_is_looked_for() {

		let c = google_drive_candidates(&['C', 'D'], Some(Path::new("C:\\Users\\u")), false);
		assert_eq!(c, vec![PathBuf::from("C:\\My Drive"), PathBuf::from("D:\\My Drive")]);

	}
}

fn load_cloud_and_wsl() -> Vec<Pinned> {

	let mut Out = Vec::new();
	let mut Add = |Title: String, path: PathBuf, Icon: L, ShellIcon: Option<String>| {
		if !path.is_dir() {
			return;
		}
		match Out.iter_mut().find(|p: &&mut Pinned| same_folder(&p.path, &path)) {
			Some(Known) => {
				if Title.chars().count() > Known.title.chars().count() {
					Known.title = Title;
				}
				if Known.shell_icon.is_none() {
					Known.shell_icon = ShellIcon;
				}
			}
			None => Out.push(Pinned { title: Title, path, icon: Icon, shell_icon: ShellIcon }),
		}
	};
	for (Var, Title) in [("OneDriveConsumer", "OneDrive"), ("OneDriveCommercial", "OneDrive (İş)"), ("OneDrive", "OneDrive")] {
		if let Some(V) = std::env::var_os(Var) {
			Add(Title.into(), PathBuf::from(V), L::Cloud, None);
		}
	}
	if let Some(Home) = dirs::home_dir() {
		Add("iCloud Drive".into(), Home.join("iCloudDrive"), L::Cloud, None);
		Add("Dropbox".into(), Home.join("Dropbox"), L::Cloud, None);
	}
	if let Some(Local) = dirs::data_local_dir() {
		if let Ok(t) = std::fs::read_to_string(Local.join("Dropbox").join("info.json")) {
			if let Some(I) = t.find("\"path\": \"") {
				let Rest = &t[I + 9..];
				if let Some(J) = Rest.find('"') {
					Add("Dropbox".into(), PathBuf::from(Rest[..J].replace("\\\\", "\\")), L::Cloud, None);
				}
			}
		}
	}
	#[cfg(windows)]
	let Installed = windows_registry::CURRENT_USER.open(r"Software\Google\DriveFS").is_ok();
	#[cfg(not(windows))]
	let Installed = false;
	let Network: Vec<char> = fw_win::drives::mapped_drives().into_iter().map(|(L, _)| L).collect();
	let Present: Vec<char> = ('A'..='Z').filter(|&L| !Network.contains(&L) && fw_win::drives::letter_present(L)).collect();
	for path in google_drive_candidates(&Present, dirs::home_dir().as_deref(), Installed) {
		Add("Google Drive".into(), path, L::Cloud, None);
	}
	let Roots = fw_win::syncroots::list();
	for R in &Roots {
		Add(R.name.clone(), R.path.clone(), L::Cloud, R.shell_item());
	}
	for R in fw_win::syncroots::without_root_items(fw_win::syncroots::pinned_folders(), &Roots) {
		let ShellIcon = R.shell_item();
		Add(R.name, R.path, L::Cloud, ShellIcon);
	}
	#[cfg(windows)]
	if let Ok(Lxss) = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Lxss") {
		if let Ok(Keys) = Lxss.keys() {
			for K in Keys {
				if let Ok(D) = Lxss.open(&K) {
					if let Ok(Name) = D.get_string("DistributionName") {
						let path = PathBuf::from(format!(r"\\wsl.localhost\{Name}"));
						Out.push(Pinned { title: format!("WSL: {Name}"), path, icon: L::SquareTerminal, shell_icon: None });
					}
				}
			}
		}
	}
	Out

}

pub struct Places {
	pub drives: Vec<Drive>,
	pub cloud: Vec<Pinned>,
	pub pinned: Vec<Pinned>,
	pub user_folders: Vec<(KnownFolder, Pinned)>,
	pub recent: Vec<Recent>,
	pub recent_off: bool,
	pub libraries: Vec<fw_win::libraries::Library>,
	pub network: Vec<(String, std::path::PathBuf)>,
	pub devices: Vec<fw_win::shellfolder::ShellChild>,
	pub recycle_full: Option<bool>,
	recycle_icon_hovered: bool,
	pub loaded: bool,
	pub extras_loaded: bool,
	_task: Option<Task<()>>,
	_recycle_task: Option<Task<()>>,
	_recent_task: Option<Task<()>>,
	recent_read: Option<std::time::Instant>,
	_recent_watch: Option<fw_win::watch::DirWatch>,
	cloud_done: bool,
	_first_recent: Option<Task<()>>,
	first_recent_now: bool,
}

impl Places {
	pub fn new(Cx: &mut Context<Self>) -> Self {

		let Last = LAST_READ.lock().ok().and_then(|G| G.clone());
		let Seeded = Last.is_some();
		let (Pinned, UserFolders, Drives, Libraries, Network, Cloud) = Last.unwrap_or_default();
		let mut This =
			Self {
				drives: Drives,
				cloud: Cloud,
				pinned: Pinned,
				user_folders: UserFolders,
				recent: Vec::new(),
				recent_off: false,
				libraries: Libraries,
				network: Network,
				devices: Vec::new(),
				recycle_full: None,
				recycle_icon_hovered: false,
				loaded: Seeded,
				extras_loaded: false,
				_task: None,
				_recycle_task: None,
				_recent_task: None,
				recent_read: None,
				_recent_watch: None,
				cloud_done: false,
				_first_recent: None,
				first_recent_now: false,
			};
		This.refresh(Cx);
		This.watch_recent(Cx);
		let mut Hidden = fw_win::drives::hidden();
		let mut Pins = Cx.global::<crate::settings::Settings>().pinned.clone();
		let mut RecycleTheme = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let mut ShowLibraries = Cx.global::<crate::settings::Settings>().show_libraries;
		let mut ShowHidden = Cx.global::<crate::settings::Settings>().show_hidden;
		let mut ShowSystem = Cx.global::<crate::settings::Settings>().show_system_files;
		Cx.observe_global::<crate::settings::Settings>(move |p, Cx| {
			let Now = fw_win::drives::hidden();
			let Settings = Cx.global::<crate::settings::Settings>();
			let NowPins = Settings.pinned.clone();
			let NowLibraries = Settings.show_libraries;
			let NowRecycleTheme = Settings.windows_file_explorer_theme;
			let NowHidden = Settings.show_hidden;
			let NowSystem = Settings.show_system_files;
			if RecycleTheme && !NowRecycleTheme {
				p.set_recycle_icon_hovered(false, Cx);
			}
			RecycleTheme = NowRecycleTheme;
			if Now != Hidden || NowPins != Pins || NowLibraries != ShowLibraries || NowHidden != ShowHidden || NowSystem != ShowSystem {
				Hidden = Now;
				Pins = NowPins;
				ShowLibraries = NowLibraries;
				ShowHidden = NowHidden;
				ShowSystem = NowSystem;
				p.refresh(Cx);
			}
		})
		.detach();
		Cx.spawn(async move |This, Cx| {
			let mut Mask = fw_win::drives::drive_mask();
			loop {
				let Wait = if fw_win::window::app_in_front() { 1 } else { 3 };
				Cx.background_executor().timer(std::time::Duration::from_secs(Wait)).await;
				if This.upgrade().is_none() {
					break;
				}
				let Now = fw_win::drives::drive_mask();
				if Now != Mask {
					Mask = Now;
					if This.update(Cx, |p, Cx| p.refresh(Cx)).is_err() {
						break;
					}
				}
			}
		})
		.detach();
		let mut Misses: std::collections::HashMap<String, u8> = std::collections::HashMap::new();
		Cx.spawn(async move |This, Cx| loop {
			if !fw_win::window::app_in_front() {
				Cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
				if This.upgrade().is_none() {
					break;
				}
				continue;
			}
			let Found = Cx.background_spawn(async move { fw_win::shellfolder::devices() }).await;
			let Alive = This
				.update(Cx, |p, Cx| {
					let Found = steady_devices(&p.devices, Found, &mut Misses, 4u8);
					if p.devices != Found {
						p.devices = Found;
						Cx.notify();
					}
				})
				.is_ok();
			if !Alive {
				break;
			}
			Cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
		})
		.detach();
		Cx.spawn(async move |This, Cx| {
			let (mut WasFront, mut ReadAt) = (false, None::<std::time::Instant>);
			loop {
				Cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
				let Front = fw_win::window::app_in_front();
				let Due = space_due(Front, WasFront, ReadAt.map(|t| t.elapsed()));
				WasFront = Front;
				if !Due {
					if This.upgrade().is_none() {
						break;
					}
					continue;
				}
				ReadAt = Some(std::time::Instant::now());
				let Ok(Roots) = This.update(Cx, |p, _| {
					p.drives.iter().filter(|D| D.kind != DriveKind::Network && !D.no_media).map(|D| (D.letter, D.root.clone())).collect::<Vec<_>>()
				}) else {
					break;
				};
				let Read: Vec<DriveReading> = Cx
					.background_spawn(async move {
						Roots
							.into_iter()
							.filter_map(|(Letter, Root)| {
								let (Free, Total) = fw_win::drives::space_of(&Root)?;
								let Name = fw_win::drives::label_and_fs_of(&Root);
								Some(DriveReading { letter: Letter, free: Free, total: Total, name: Name })
							})
							.collect()
					})
					.await;
				let Alive = This
					.update(Cx, |p, Cx| {
						if put_space(&mut p.drives, &Read) {
							p.remember_read();
							Cx.notify();
						}
					})
					.is_ok();
				if !Alive {
					break;
				}
			}
		})
		.detach();
		This

	}

	pub fn set_recycle_full(&mut self, Full: bool, Cx: &mut Context<Self>) {
		if apply_recycle_full(&mut self.recycle_full, Full) {
			Cx.notify();
		}
	}

	pub fn refresh_recycle_icon(&mut self, Cx: &mut Context<Self>) {
		Cx.spawn(async move |This, Cx| {
			let Full = Cx.background_spawn(async { fw_win::recycle::is_full() }).await;
			let _ = This.update(Cx, |Places, Cx| if let Some(Full) = Full { Places.set_recycle_full(Full, Cx) });
		})
		.detach();
	}

	pub fn set_recycle_icon_hovered(&mut self, Hovered: bool, Cx: &mut Context<Self>) {

		if self.recycle_icon_hovered == Hovered {
			return;
		}
		self.recycle_icon_hovered = Hovered;
		if !Hovered {
			self._recycle_task = None;
			return;
		}

		self._recycle_task = Some(Cx.spawn(async move |This, Cx| {
			loop {
				let Full = Cx.background_spawn(async { fw_win::recycle::is_full() }).await;
				if This.update(Cx, |Places, Cx| if let Some(Full) = Full { Places.set_recycle_full(Full, Cx) }).is_err() {
					break;
				}
				Cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
			}
		}));

	}

	fn watch_recent(&mut self, Cx: &mut Context<Self>) {

		let Some(Dir) = fw_win::dock::startrecent::recent_dir() else { return };
		let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
		match fw_win::watch::watch_dir(&Dir, std::time::Duration::from_millis(1500), move || {
			let _ = Tx.unbounded_send(());
		}) {
			Ok(W) => self._recent_watch = Some(W),
			Err(E) => {
				log::warn!("recent items: the folder cannot be watched: {E:#}");
				return;
			}
		}
		self._recent_task = Some(Cx.spawn(async move |This, Cx| {
			use futures::StreamExt;
			while Rx.next().await.is_some() {
				let Began = std::time::Instant::now();
				let Removed: Vec<(std::path::PathBuf, i64)> = Cx.try_read_global::<crate::settings::Settings, _>(|S, _| S.recent_removed.clone()).unwrap_or_default();
				let Read = Cx.background_spawn(async move {
					let recent = recent_without(load_recent(30usize), &Removed);
					fw_win::localized::warm(recent.iter().filter(|R| R.is_dir).flat_map(|R| crate::nav_touch::label_paths(&R.target)));
					(recent, fw_win::dock::startrecent::recent_tracking_on())
				});
				let (recent, Tracking) = Read.await;
				while Rx.try_recv().is_ok() {}
				let Alive = This.update(Cx, |p, Cx| {
					p.recent_read = Some(Began);
					if !same_recent(&p.recent, &recent) || p.recent_off == Tracking {
						p.recent = recent;
						p.recent_off = !Tracking;
						Cx.notify();
					}
				});
				if Alive.is_err() {
					break;
				}
			}
		}));

	}

	pub fn ensure_recent(&mut self, Cx: &mut Context<Self>) {
		if self.recent_read.is_none() && !self.first_recent_now {
			self.first_recent(None, Cx);
		}
	}

	fn first_recent(&mut self, Delay: Option<std::time::Duration>, Cx: &mut Context<Self>) {

		self.first_recent_now = Delay.is_none();
		self._first_recent = Some(Cx.spawn(async move |This, Cx| {
			if let Some(D) = Delay {
				Cx.background_executor().timer(D).await;
			}
			let Began = std::time::Instant::now();
			let Removed: Vec<(std::path::PathBuf, i64)> = Cx.try_read_global::<crate::settings::Settings, _>(|S, _| S.recent_removed.clone()).unwrap_or_default();
			let (recent, Tracking) = Cx
				.background_spawn(async move {
					let recent = recent_without(load_recent(30usize), &Removed);
					fw_win::localized::warm(recent.iter().filter(|R| R.is_dir).flat_map(|R| crate::nav_touch::label_paths(&R.target)));
					(recent, fw_win::dock::startrecent::recent_tracking_on())
				})
				.await;
			let _ = This.update(Cx, |p, Cx| {
				if p.recent_read.is_none_or(|At| At <= Began) {
					p.recent = recent;
					p.recent_off = !Tracking;
					p.recent_read = Some(Began);
				}
				p.extras_loaded = p.cloud_done;
				Cx.notify();
			});
		}));

	}

	pub fn refresh(&mut self, Cx: &mut Context<Self>) {

		let UserPins = Cx.try_global::<crate::settings::Settings>().and_then(|S| S.pinned.clone());
		let WantLibraries = Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.show_libraries);
		let (ShowHidden, ShowSystem) = Cx
			.try_global::<crate::settings::Settings>()
			.map_or((false, false), |S| (S.show_hidden, S.show_system_files));
		self.extras_loaded = false;
		log::debug!("places: reading");
		let Work = Cx.background_spawn(async move {
			let t = std::time::Instant::now();
			let Known = fw_win::known_folders();
			let UserFolders: Vec<(KnownFolder, Pinned)> =
				Known.iter().map(|(K, path)| (*K, Pinned { title: K.title().to_string(), path: path.clone(), icon: known_icon(*K), shell_icon: None })).collect();
			let Pinned = match UserPins {
				None => Known
					.into_iter()
					.map(|(K, path)| Pinned { title: K.title().to_string(), path, icon: known_icon(K), shell_icon: None })
					.collect::<Vec<_>>(),
				Some(Paths) => Paths
					.into_iter()
					.map(|path| match Known.iter().find(|(_, p)| *p == path) {
						Some((K, _)) => Pinned { title: K.title().to_string(), path, icon: known_icon(*K), shell_icon: None },
						None => Pinned {
							title: fw_core::history::pin_name(&path),
							path,
							icon: L::Folder,
							shell_icon: None,
						},
					})
					.collect(),
			};
			let Pinned: Vec<Pinned> =
				Pinned.into_iter().filter(|p| p.path.parent().is_none() || pin_shown(path_attrs(&p.path), ShowHidden, ShowSystem)).collect();
			let Drives = fw_win::drives::visible_drives();
			let Libraries = if WantLibraries { fw_win::libraries::list() } else { Vec::new() };
			let Network = fw_win::network::network_shortcuts();
			log::debug!("places: pins, drives, libraries and network read in {} ms", t.elapsed().as_millis());
			(Pinned, UserFolders, Drives, Libraries, Network)
		});
		let Began = std::time::Instant::now();
		let First = self.recent_read.is_none();
		if First && self._first_recent.is_none() {
			self.first_recent(Some(std::time::Duration::from_secs(3)), Cx);
		}
		let Removed: Vec<(std::path::PathBuf, i64)> = Cx.try_global::<crate::settings::Settings>().map(|S| S.recent_removed.clone()).unwrap_or_default();
		let Extras = Cx.background_spawn(async move {
			let recent = if First {
				None
			} else {
				let recent = recent_without(load_recent(30usize), &Removed);
				fw_win::localized::warm(recent.iter().filter(|R| R.is_dir).flat_map(|R| crate::nav_touch::label_paths(&R.target)));
				Some((recent, fw_win::dock::startrecent::recent_tracking_on()))
			};
			let R = (recent, load_cloud_and_wsl());
			log::debug!("places: recent, cloud and WSL read in {} ms", Began.elapsed().as_millis());
			R
		});
		self._task = Some(Cx.spawn(async move |This, Cx| {
			let (Pinned, UserFolders, mut Drives, Libraries, Network) = Work.await;
			let PinPaths: Vec<PathBuf> = Pinned.iter().chain(UserFolders.iter().map(|(_, F)| F)).flat_map(|p| crate::nav_touch::label_paths(&p.path)).collect();
			let PinNames = Cx.background_spawn(async move { fw_win::localized::warm(PinPaths) });
			let Gone = This.update(Cx, |p, Cx| {
				if std::env::var_os("FOLDWICK_EJECT_FAKE").is_some() {
					Drives.retain(|D| D.letter != 'Z');
					if !crate::stopped_drives::is_stopped('Z', Cx) {
						Drives.push(Drive {
							root: PathBuf::from("Z:\\"),
							letter: 'Z',
							label: "DENEME".to_string(),
							kind: DriveKind::Removable,
							total: 0,
							free: 0,
							fs: String::new(),
							external: false,
							no_media: false,
						});
					}
				}
				let Gone: Vec<char> = p
					.drives
					.iter()
					.map(|D| D.letter)
					.filter(|L| !Drives.iter().any(|D| D.letter == *L) && !fw_win::drives::letter_present(*L))
					.collect();
				p.pinned = Pinned;
				p.user_folders = UserFolders;
				p.drives = Drives;
				crate::stopped_drives::retain_present(&p.drives, Cx);
				p.libraries = Libraries;
				p.network = Network;
				p.loaded = true;
				p.remember_read();
				Cx.notify();
				Gone
			});
			if let Ok(Gone) = Gone
				&& !Gone.is_empty()
			{
				let _ = Cx.update(|Cx| {
					for Letter in Gone {
						log::info!("places: {Letter}: is gone; panes on it go Home");
						crate::workspace::release_drive(Letter, Cx);
					}
				});
			}
			let (recent, Cloud) = Extras.await;
			let _ = This.update(Cx, |p, Cx| {
				if let Some((recent, Tracking)) = recent
					&& p.recent_read.is_none_or(|At| At <= Began)
				{
					p.recent = recent;
					p.recent_off = !Tracking;
					p.recent_read = Some(Began);
				}
				p.cloud = Cloud;
				p.cloud_done = true;
				p.extras_loaded = p.recent_read.is_some();
				p.remember_read();
				Cx.notify();
			});
			if PinNames.await > 0 {
				let _ = This.update(Cx, |_, Cx| Cx.notify());
			}
		}));

	}
}

type LastRead = (Vec<Pinned>, Vec<(KnownFolder, Pinned)>, Vec<Drive>, Vec<fw_win::libraries::Library>, Vec<(String, PathBuf)>, Vec<Pinned>);
static LAST_READ: std::sync::Mutex<Option<LastRead>> = std::sync::Mutex::new(None);

impl Places {
	fn remember_read(&self) {
		if let Ok(mut G) = LAST_READ.lock() {
			*G = Some((self.pinned.clone(), self.user_folders.clone(), self.drives.clone(), self.libraries.clone(), self.network.clone(), self.cloud.clone()));
		}
	}
}

pub fn known_icon(K: KnownFolder) -> L {
	match K {
		KnownFolder::Desktop => L::Monitor,
		KnownFolder::Downloads => L::Download,
		KnownFolder::Documents => L::FileText,
		KnownFolder::Pictures => L::Image,
		KnownFolder::Music => L::Music,
		KnownFolder::Videos => L::Video,
		KnownFolder::Profile => L::House,
	}
}

pub fn drive_icon(D: &Drive) -> L {
	match D.kind {
		DriveKind::Removable => L::Usb,
		DriveKind::Network => L::Network,
		DriveKind::Optical => L::Disc3,
		_ => L::HardDrive,
	}
}

pub fn pins_after(Pins: &[std::path::PathBuf], From: &std::path::Path, To: Option<&std::path::Path>) -> Option<Vec<std::path::PathBuf>> {

	let Touched = |p: &std::path::PathBuf| p.starts_with(From);
	if !Pins.iter().any(Touched) {
		return None;
	}
	Some(
		Pins.iter()
			.filter_map(|p| match (p.strip_prefix(From), To) {
				(Ok(_), None) => None,
				(Ok(Rest), Some(To)) => Some(if Rest.as_os_str().is_empty() { To.to_path_buf() } else { To.join(Rest) }),
				(Err(_), _) => Some(p.clone()),
			})
			.collect(),
	)

}

pub fn typed_pin_name<'a>(Typed: &'a str, DefaultName: &str) -> &'a str {

	let Trimmed = Typed.trim();
	if Trimmed == DefaultName { "" } else { Trimmed }

}

pub fn with_pin_name(Names: &[(PathBuf, String)], path: &std::path::Path, Name: &str) -> Vec<(PathBuf, String)> {

	let mut Next: Vec<_> = Names.iter().filter(|(p, _)| p != path).cloned().collect();
	if !Name.trim().is_empty() {
		Next.push((path.to_path_buf(), Name.trim().to_string()));
	}
	Next

}

fn pin_names_after(Names: &[(PathBuf, String)], From: &std::path::Path, To: Option<&std::path::Path>) -> Option<Vec<(PathBuf, String)>> {
	Names.iter().any(|(p, _)| p.starts_with(From)).then(|| {
		let Now = |p: &PathBuf| pins_after(std::slice::from_ref(p), From, To).map_or_else(|| Some(p.clone()), |Moved| Moved.into_iter().next());
		Names.iter().filter_map(|(p, Name)| Some((Now(p)?, Name.clone()))).collect()
	})
}

pub fn pin_names_follow(Cx: &mut App, From: &std::path::Path, To: Option<&std::path::Path>) {
	if let Some(Next) = pin_names_after(&Cx.global::<crate::settings::Settings>().pinned_names, From, To) {
		crate::settings::update(Cx, move |S| S.pinned_names = Next);
	}
}

fn pin_shown(Attrs: u32, ShowHidden: bool, ShowSystem: bool) -> bool {

	let Hidden = Attrs & fw_core::entry::attrs::HIDDEN != 0;
	if Hidden && !ShowHidden {
		return false;
	}
	!(Hidden && Attrs & fw_core::entry::attrs::SYSTEM != 0 && !ShowSystem)

}

#[cfg(windows)]
fn path_attrs(path: &std::path::Path) -> u32 {

	use std::os::windows::fs::MetadataExt;
	std::fs::symlink_metadata(path).map_or(0, |M| M.file_attributes())

}

#[cfg(not(windows))]
fn path_attrs(_path: &std::path::Path) -> u32 {
	0
}

pub fn pins_follow(Cx: &mut App, From: &std::path::Path, To: Option<&std::path::Path>) {

	crate::sidebar_groups::follow(Cx, From, To);
	pin_names_follow(Cx, From, To);
	let mut After = Cx.global::<crate::settings::Settings>().clone();
	if crate::projects::follow(&mut After, From, To) {
		crate::settings::update(Cx, move |S| *S = After);
	}
	let Some(List) = Cx.global::<crate::settings::Settings>().pinned.clone() else { return };
	if let Some(Next) = pins_after(&List, From, To) {
		crate::settings::update(Cx, move |S| S.pinned = Some(Next));
	}

}

fn space_due(Front: bool, WasFront: bool, Since: Option<std::time::Duration>) -> bool {
	Front && (!WasFront || Since.is_none_or(|D| D >= std::time::Duration::from_secs(10)))
}

struct DriveReading {
	letter: char,
	free: u64,
	total: u64,
	name: Option<(String, String)>,
}

fn shown_space(Free: u64, Total: u64) -> (String, String, String, u64) {

	let Used = Total.saturating_sub(Free);
	let Permille = if Total > 0 { Used.saturating_mul(1000) / Total } else { 0 };
	(fw_core::format::size(Free), fw_core::format::size(Used), fw_core::format::size(Total), Permille)

}

fn put_space(Drives: &mut [Drive], Read: &[DriveReading]) -> bool {

	let mut Changed = false;
	for Reading in Read {
		let Some(D) = Drives.iter_mut().find(|D| D.letter == Reading.letter) else { continue };
		if shown_space(D.free, D.total) != shown_space(Reading.free, Reading.total) {
			Changed = true;
		}
		(D.free, D.total) = (Reading.free, Reading.total);
		if let Some((Label, Fs)) = &Reading.name
			&& (&D.label, &D.fs) != (Label, Fs)
		{
			D.label.clone_from(Label);
			D.fs.clone_from(Fs);
			Changed = true;
		}
	}
	Changed

}

#[cfg(test)]
mod space_tests {
	use super::{DriveReading, put_space};
	use fw_win::{Drive, DriveKind};
	use std::path::PathBuf;

	fn drive(Letter: char, Free: u64, Total: u64) -> Drive {
		Drive { root: PathBuf::from(format!("{Letter}:\\")), letter: Letter, label: String::new(), kind: DriveKind::Fixed, total: Total, free: Free, fs: String::new(), external: false, no_media: false }
	}

	fn reading(Letter: char, Free: u64, Total: u64) -> DriveReading {
		DriveReading { letter: Letter, free: Free, total: Total, name: None }
	}

	#[test]
	fn a_drive_takes_its_new_free_space() {

		let mut Drives = vec![drive('C', 100, 500), drive('D', 7, 9)];
		assert!(put_space(&mut Drives, &[reading('C', 80, 500), reading('D', 7, 9)]));
		assert_eq!((Drives[0].free, Drives[1].free), (80, 7));
		assert!(!put_space(&mut Drives, &[reading('C', 80, 500), reading('D', 7, 9)]));
		assert!(!put_space(&mut Drives, &[reading('E', 1, 2)]));

	}

	#[test]
	fn a_small_move_of_free_bytes_redraws_nothing() {

		let Total = 500_000_000_000;
		let mut Drives = vec![drive('C', 100_000_000_000, Total)];
		assert!(!put_space(&mut Drives, &[reading('C', 100_000_000_000 - 4096, Total)]));
		assert_eq!(Drives[0].free, 100_000_000_000 - 4096);
		assert!(put_space(&mut Drives, &[reading('C', 99_000_000_000, Total)]));

	}

	#[test]
	fn a_formatted_drive_takes_its_new_name_and_file_system() {

		let mut Drives = vec![drive('E', 10, 100)];
		Drives[0].label = "OLD".into();
		Drives[0].fs = "FAT32".into();
		let Read = [DriveReading { letter: 'E', free: 90, total: 100, name: Some(("NEW".into(), "exFAT".into())) }];
		assert!(put_space(&mut Drives, &Read));
		assert_eq!((Drives[0].label.as_str(), Drives[0].fs.as_str(), Drives[0].free), ("NEW", "exFAT", 90));
		assert!(!put_space(&mut Drives, &Read));

	}

	#[test]
	fn the_space_is_read_on_coming_in_front_and_then_every_ten_seconds() {

		use super::space_due;
		use std::time::Duration;
		let S = Duration::from_secs;
		assert!(space_due(true, false, Some(S(2))), "just came in front");
		assert!(!space_due(true, true, Some(S(2))), "in front, read 2 s ago");
		assert!(space_due(true, true, Some(S(10))), "in front, read 10 s ago");
		assert!(space_due(true, true, None), "in front, never read");
		assert!(!space_due(false, true, Some(S(60))), "not in front");
		assert!(!space_due(false, false, None), "not in front");

	}
}

#[cfg(test)]
mod cloud_row_tests {
	use super::same_folder;
	use std::path::Path;

	#[test]
	fn one_folder_written_two_ways_is_one_folder() {

		assert!(same_folder(Path::new(r"C:\Users\me\NextcloudB\"), Path::new(r"c:\users\me\NextcloudB")));
		assert!(!same_folder(Path::new(r"C:\Users\me\NextcloudA"), Path::new(r"C:\Users\me\NextcloudB")));

	}
}

#[cfg(test)]
mod recent_merge_tests {
	use super::{Recent, merge_recent};
	use std::path::PathBuf;

	fn r(p: &str, At: i64) -> Recent {
		Recent { name: p.into(), target: PathBuf::from(p), used_ms: At, is_dir: false, size: None, created_ms: None }
	}

	#[test]
	fn the_sources_are_merged_newest_first_once_each() {

		let All = vec![r(r"C:\a.txt", 10), r(r"C:\dl\b.zip", 30), r(r"C:\a.txt", 50), r(r"D:\c.jpg", 20)];
		let M = merge_recent(All, 2);
		let Names: Vec<&str> = M.iter().map(|X| X.target.to_str().unwrap()).collect();
		assert_eq!(Names, [r"C:\a.txt", r"C:\dl\b.zip"]);
		assert_eq!(M[0].used_ms, 50, "a place's newest time");

	}

	#[test]
	fn a_removed_item_stays_off_until_it_is_used_again() {

		let Items = vec![r(r"C:\a.txt", 10), r(r"C:\b.txt", 20), r(r"C:\c.txt", 30)];
		let Removed = vec![(PathBuf::from(r"C:\b.txt"), 25)];
		let Kept: Vec<String> = super::recent_without(Items.clone(), &Removed).into_iter().map(|X| X.target.to_string_lossy().into_owned()).collect();
		assert_eq!(Kept, [r"C:\a.txt", r"C:\c.txt"]);
		let Reused = vec![r(r"C:\a.txt", 10), r(r"C:\b.txt", 26), r(r"C:\c.txt", 30)];
		let Kept: Vec<String> = super::recent_without(Reused, &Removed).into_iter().map(|X| X.target.to_string_lossy().into_owned()).collect();
		assert_eq!(Kept, [r"C:\a.txt", r"C:\b.txt", r"C:\c.txt"]);
		assert_eq!(super::recent_without(Items, &[]).len(), 3);

	}
}

#[cfg(test)]
mod pins_follow_tests {
	use super::pins_after;
	use std::path::{Path, PathBuf};

	#[test]
	fn a_pin_goes_with_its_folder_or_follows_it() {

		let Pins = vec![PathBuf::from(r"C:\a\Work"), PathBuf::from(r"C:\a\Work\inner"), PathBuf::from(r"D:\Photos")];
		assert_eq!(pins_after(&Pins, Path::new(r"C:\a\Work"), None), Some(vec![PathBuf::from(r"D:\Photos")]), "deleted: it and what was inside go");
		assert_eq!(
			pins_after(&Pins, Path::new(r"C:\a\Work"), Some(Path::new(r"C:\a\Job"))),
			Some(vec![PathBuf::from(r"C:\a\Job"), PathBuf::from(r"C:\a\Job\inner"), PathBuf::from(r"D:\Photos")])
		);
		assert_eq!(pins_after(&Pins, Path::new(r"C:\a\Wor"), None), None, "a name that only starts the same is another folder");
		assert_eq!(pins_after(&Pins, Path::new(r"E:\x"), None), None);

	}
}

fn steady_devices(
	Shown: &[fw_win::shellfolder::ShellChild],
	Found: Vec<fw_win::shellfolder::ShellChild>,
	Misses: &mut std::collections::HashMap<String, u8>,
	Limit: u8,
) -> Vec<fw_win::shellfolder::ShellChild> {

	let mut Out = Found;
	for D in &Out {
		Misses.remove(&D.parsing);
	}
	for D in Shown {
		if Out.iter().any(|F| F.parsing == D.parsing) {
			continue;
		}
		let N = Misses.entry(D.parsing.clone()).or_insert(0);
		*N += 1;
		if *N < Limit {
			Out.push(D.clone());
		} else {
			Misses.remove(&D.parsing);
		}
	}
	Out

}

pub(crate) fn recycle_icon_state(RecycleFull: Option<bool>) -> u8 {
	RecycleFull.map_or(0, |Full| if Full { 2 } else { 1 })
}

fn apply_recycle_full(Current: &mut Option<bool>, Full: bool) -> bool {

	if *Current == Some(Full) {
		return false;
	}
	*Current = Some(Full);
	true

}

#[cfg(test)]
mod steady_device_tests {
	use super::steady_devices;
	use fw_win::shellfolder::ShellChild;

	fn dev(Name: &str) -> ShellChild {
		ShellChild { name: Name.into(), parsing: format!("::{{x}}\\{Name}"), is_folder: true, fs_path: None, size: None, modified_ms: None, created_ms: None }
	}

	#[test]
	fn a_device_missing_from_a_look_or_two_stays_and_one_gone_for_good_leaves() {

		let mut Misses = Default::default();
		let mut Shown = steady_devices(&[], vec![dev("phone"), dev("receiver")], &mut Misses, 3);
		assert_eq!(Shown.len(), 2);
		for _ in 0..2 {
			Shown = steady_devices(&Shown, vec![dev("phone")], &mut Misses, 3);
			assert_eq!(Shown.len(), 2);
		}
		Shown = steady_devices(&Shown, vec![dev("phone"), dev("receiver")], &mut Misses, 3);
		for _ in 0..2 {
			Shown = steady_devices(&Shown, vec![dev("phone")], &mut Misses, 3);
		}
		assert_eq!(Shown.len(), 2);
		Shown = steady_devices(&Shown, vec![dev("phone")], &mut Misses, 3);
		assert_eq!(Shown.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["phone"]);

	}

	#[test]
	fn recycle_icon_state_tracks_transitions_from_full_to_empty() {

		let mut Full = None;
		assert_eq!(super::recycle_icon_state(Full), 0);
		assert!(super::apply_recycle_full(&mut Full, true));
		assert_eq!(super::recycle_icon_state(Full), 2);
		assert!(!super::apply_recycle_full(&mut Full, true));
		assert!(super::apply_recycle_full(&mut Full, false));
		assert_eq!(super::recycle_icon_state(Full), 1);

	}
}

#[cfg(test)]
mod pin_visibility_tests {
	use super::pin_shown;
	use fw_core::entry::attrs;

	#[test]
	fn a_pinned_hidden_folder_follows_show_hidden() {

		assert!(pin_shown(attrs::DIRECTORY, false, false));
		assert!(!pin_shown(attrs::DIRECTORY | attrs::HIDDEN, false, false));
		assert!(pin_shown(attrs::DIRECTORY | attrs::HIDDEN, true, false));
		assert!(!pin_shown(attrs::DIRECTORY | attrs::HIDDEN | attrs::SYSTEM, true, false));
		assert!(pin_shown(attrs::DIRECTORY | attrs::HIDDEN | attrs::SYSTEM, true, true));
		assert!(pin_shown(0, false, false));

	}
}

#[cfg(test)]
mod drive_name_tests {
	use fw_win::{Drive, DriveKind};

	fn drive(Letter: char, Label: &str, Kind: DriveKind) -> Drive {
		Drive { root: format!("{Letter}:\\").into(), letter: Letter, label: Label.into(), kind: Kind, total: 1, free: 1, fs: "NTFS".into(), external: false, no_media: false }
	}

	#[test]
	fn a_drive_is_named_letter_first_and_listed_by_letter() {

		let Drives = [drive('l', "Видео разное", DriveKind::Fixed), drive('K', " DOC PROJECTS ", DriveKind::Fixed), drive('C', "SYSTEMA", DriveKind::Fixed), drive('A', "", DriveKind::Network)];
		let Names: Vec<String> = super::sorted_by_letter(&Drives).into_iter().map(super::drive_name_letter_first).collect();
		assert_eq!(Names, ["A:  Ağ Sürücüsü", "C:  SYSTEMA", "K:  DOC PROJECTS", "L:  Видео разное"]);

	}
}
