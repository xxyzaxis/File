use std::path::{Path, PathBuf};

use super::rule::ext_of;
use crate::entry::fold_case;

pub const PARTIAL_EXTS: &[&str] = &[
	"crdownload", "part", "partial", "tmp", "temp", "download", "opdownload", "!ut", "!bt", "!qb", "bc!", "aria2", "filepart", "downloading",
	"unconfirmed", "crswap", "swp",
];

pub fn is_partial_download(Name: &str) -> bool {

	let Lower = Name.to_lowercase();
	if Lower.starts_with("~$") || Lower.starts_with(".~lock.") {
		return true;
	}
	let Ext = ext_of(&Lower);
	PARTIAL_EXTS.contains(&Ext)

}

pub fn norm(P: &Path) -> String {

	let mut S = P.to_string_lossy().replace('/', "\\");
	if let Some(R) = S.strip_prefix(r"\\?\UNC\") {
		S = format!(r"\\{R}");
	} else if let Some(R) = S.strip_prefix(r"\\?\") {
		S = R.to_string();
	}
	while S.len() > 3 && S.ends_with('\\') {
		S.pop();
	}
	fold_case(&S)

}

pub fn is_inside(Child: &str, Parent: &str) -> bool {

	if Child == Parent {
		return true;
	}
	if Parent.ends_with('\\') {
		return Child.starts_with(Parent);
	}
	Child.len() > Parent.len() && Child.starts_with(Parent) && Child.as_bytes()[Parent.len()] == b'\\'

}

fn is_root(N: &str) -> bool {

	let B = N.as_bytes();
	if (B.len() == 2 || (B.len() == 3 && B[2] == b'\\')) && B[1] == b':' && B[0].is_ascii_alphabetic() {
		return true;
	}
	if let Some(Rest) = N.strip_prefix(r"\\") {
		return Rest.split('\\').filter(|S| !S.is_empty()).count() <= 2;
	}
	false

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
	NotAbsolute,
	DriveRoot,
	WindowsFolder,
	ProgramFiles,
	UserProfile,
	AppData,
	AppOwn,
}

impl Refusal {
	pub fn text(self) -> &'static str {
		match self {
			Refusal::NotAbsolute => T!("İzlenecek klasörü seçin"),
			Refusal::DriveRoot => T!("Bir sürücünün kökü düzenlenemez: daha belirli bir klasör seçin"),
			Refusal::WindowsFolder => T!("Windows klasörü düzenlenemez"),
			Refusal::ProgramFiles => T!("Program Files klasörleri düzenlenemez"),
			Refusal::UserProfile => T!("Kullanıcı klasörünün kendisi düzenlenemez: İndirilenler gibi bir alt klasör seçin"),
			Refusal::AppData => T!("AppData klasörü düzenlenemez: uygulamaların ayarları orada durur"),
			Refusal::AppOwn => T!("foldwick'in kendi ayar ve veri klasörü düzenlenemez"),
		}
	}
}

#[derive(Debug, Clone, Default)]
pub struct ProtectedPaths {
	pub windows: Option<PathBuf>,
	pub program_files: Vec<PathBuf>,
	pub user_profile: Option<PathBuf>,
	pub app_data: Vec<PathBuf>,
	pub app_dirs: Vec<PathBuf>,
	pub app_files: Vec<PathBuf>,
}

impl ProtectedPaths {
	pub fn from_env() -> Self {

		let Var = |N: &str| std::env::var_os(N).filter(|V| !V.is_empty()).map(PathBuf::from);
		let mut ProgramFiles: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"].iter().filter_map(|N| Var(N)).collect();
		ProgramFiles.dedup();
		let mut AppData: Vec<PathBuf> = Vec::new();
		for N in ["APPDATA", "LOCALAPPDATA"] {
			if let Some(P) = Var(N).and_then(|P| P.parent().map(Path::to_path_buf))
				&& !AppData.contains(&P)
			{
				AppData.push(P);
			}
		}
		Self { windows: Var("SystemRoot").or_else(|| Var("windir")), program_files: ProgramFiles, user_profile: Var("USERPROFILE"), app_data: AppData, app_dirs: Vec::new(), app_files: Vec::new() }

	}

	pub fn refuse(&self, Folder: &Path, Subfolders: bool) -> Option<Refusal> {

		if !Folder.is_absolute() {
			return Some(Refusal::NotAbsolute);
		}
		let F = norm(Folder);
		if is_root(&F) {
			return Some(Refusal::DriveRoot);
		}
		let Hit = |Places: &[PathBuf], R: Refusal| -> Option<Refusal> {
			Places.iter().map(|P| norm(P)).any(|P| is_inside(&F, &P) || (Subfolders && is_inside(&P, &F))).then_some(R)
		};
		if let Some(W) = &self.windows
			&& let Some(R) = Hit(std::slice::from_ref(W), Refusal::WindowsFolder)
		{
			return Some(R);
		}
		if let Some(R) = Hit(&self.program_files, Refusal::ProgramFiles) {
			return Some(R);
		}
		if let Some(R) = Hit(&self.app_data, Refusal::AppData) {
			return Some(R);
		}
		if let Some(R) = Hit(&self.app_dirs, Refusal::AppOwn) {
			return Some(R);
		}
		if let Some(U) = &self.user_profile {
			let U = norm(U);
			if F == U || (Subfolders && is_inside(&U, &F)) {
				return Some(Refusal::UserProfile);
			}
		}
		None

	}

	pub fn is_app_file(&self, P: &Path) -> bool {

		if self.app_dirs.is_empty() && self.app_files.is_empty() {
			return false;
		}
		let N = norm(P);
		self.app_dirs.iter().any(|D| is_inside(&N, &norm(D))) || self.app_files.iter().any(|F| norm(F) == N)

	}

	pub fn refuse_dest(&self, Dir: &Path) -> Option<Refusal> {

		let F = norm(Dir);
		let Hit = |Places: &[PathBuf], R: Refusal| -> Option<Refusal> { Places.iter().map(|P| norm(P)).any(|P| is_inside(&F, &P)).then_some(R) };
		if let Some(W) = &self.windows
			&& let Some(R) = Hit(std::slice::from_ref(W), Refusal::WindowsFolder)
		{
			return Some(R);
		}
		Hit(&self.program_files, Refusal::ProgramFiles).or_else(|| Hit(&self.app_data, Refusal::AppData)).or_else(|| Hit(&self.app_dirs, Refusal::AppOwn))

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn prot() -> ProtectedPaths {
		ProtectedPaths {
			windows: Some(PathBuf::from(r"C:\Windows")),
			program_files: vec![PathBuf::from(r"C:\Program Files"), PathBuf::from(r"C:\Program Files (x86)"), PathBuf::from(r"C:\ProgramData")],
			user_profile: Some(PathBuf::from(r"C:\Users\Özge")),
			app_data: vec![PathBuf::from(r"C:\Users\Özge\AppData")],
			app_dirs: vec![PathBuf::from(r"C:\Users\Özge\AppData\Roaming\foldwick"), PathBuf::from(r"D:\portable\foldwick")],
			app_files: vec![PathBuf::from(r"E:\Indirilenler\foldwick.exe")],
		}
	}

	#[test]
	fn partial_downloads() {

		for N in ["a.crdownload", "A.CRDOWNLOAD", "film.mp4.part", "x.partial", "x.tmp", "x.download", "x.opdownload", "x.!ut", "x.!qb", "x.bc!", "~$rapor.docx", ".~lock.a.odt#", "indir.aria2", "a.swp"] {
			assert!(is_partial_download(N), "{N}");
		}
		for N in ["a.jpg", "tmp.jpg", "part.txt", "rapor.docx", "download", "a.tmpl", ".gitignore"] {
			assert!(!is_partial_download(N), "{N}");
		}

	}

	#[test]
	fn norm_and_inside() {

		assert_eq!(norm(Path::new(r"\\?\C:\Users\ALİ\")), norm(Path::new("c:/users/ali")));
		assert_eq!(norm(Path::new(r"\\?\UNC\srv\share\x")), norm(Path::new(r"\\srv\share\x")));
		assert_eq!(norm(Path::new(r"C:\")), r"c:\");
		assert!(is_inside(&norm(Path::new(r"C:\a\b")), &norm(Path::new(r"C:\A"))));
		assert!(is_inside(&norm(Path::new(r"C:\a")), &norm(Path::new(r"C:\a"))));
		assert!(!is_inside(&norm(Path::new(r"C:\ab")), &norm(Path::new(r"C:\a"))));
		assert!(is_inside(&norm(Path::new(r"C:\a")), &norm(Path::new(r"C:\"))));
		assert!(is_inside(&norm(Path::new(r"C:\Işık\x")), &norm(Path::new(r"C:\İŞİK"))));
		assert_eq!(norm(Path::new(r"C:\İlk")), norm(Path::new(r"C:\ilk")));
		assert_eq!(norm(Path::new(r"C:\ILIK")), norm(Path::new(r"C:\ılık")));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn folders_that_are_refused() {

		let P = prot();
		let R = |S: &str, Sub: bool| P.refuse(Path::new(S), Sub);
		assert_eq!(R(r"C:\", false), Some(Refusal::DriveRoot));
		assert_eq!(R(r"d:\", false), Some(Refusal::DriveRoot));
		assert_eq!(R("d:", false), Some(Refusal::NotAbsolute));
		assert_eq!(R(r"\\srv\share\", false), Some(Refusal::DriveRoot));
		assert_eq!(R(r"\\srv\share\Belgeler", false), None);
		assert_eq!(R("Downloads", false), Some(Refusal::NotAbsolute));
		assert_eq!(R(r"C:\Windows", false), Some(Refusal::WindowsFolder));
		assert_eq!(R(r"c:\windows\Temp", false), Some(Refusal::WindowsFolder));
		assert_eq!(R(r"C:\Program Files", false), Some(Refusal::ProgramFiles));
		assert_eq!(R(r"C:\Program Files (x86)\Foo", false), Some(Refusal::ProgramFiles));
		assert_eq!(R(r"C:\ProgramData", false), Some(Refusal::ProgramFiles));
		assert_eq!(R(r"C:\Users\Özge", false), Some(Refusal::UserProfile));
		assert_eq!(R(r"c:\users\özge\", false), Some(Refusal::UserProfile));
		assert_eq!(R(r"C:\Users\Özge\AppData", false), Some(Refusal::AppData));
		assert_eq!(R(r"C:\Users\Özge\AppData\Local\Temp", false), Some(Refusal::AppData));
		assert_eq!(R(r"C:\Users\Özge\AppData\Roaming\foldwick\jobs", false), Some(Refusal::AppData));
		assert_eq!(R(r"D:\portable\foldwick", false), Some(Refusal::AppOwn));
		assert_eq!(R(r"D:\portable\foldwick\index", false), Some(Refusal::AppOwn));
		assert_eq!(R(r"C:\Users\Özge\Downloads", false), None);
		assert_eq!(R(r"C:\Users\Özge\Desktop", true), None);
		assert_eq!(R(r"D:\Belgeler", false), None);
		assert_eq!(R(r"D:\portable", false), None);
		assert_eq!(R(r"D:\portable", true), Some(Refusal::AppOwn));
		assert_eq!(R(r"C:\Users", true), Some(Refusal::AppData));
		assert_eq!(R(r"C:\Users", false), None);
		assert_eq!(R(r"C:\Users\Özge", true), Some(Refusal::AppData));

	}

	#[test]
	fn the_apps_own_files() {

		let P = prot();
		assert!(P.is_app_file(Path::new(r"C:\Users\Özge\AppData\Roaming\foldwick\settings.toml")));
		assert!(P.is_app_file(Path::new(r"d:\PORTABLE\foldwick\x.bozuk-1")));
		assert!(!P.is_app_file(Path::new(r"C:\Users\Özge\Downloads\settings.toml")));
		assert!(!ProtectedPaths::default().is_app_file(Path::new(r"C:\x")));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_program_run_from_a_folder_does_not_make_the_folder_the_apps_own() {

		let P = prot();
		assert!(P.is_app_file(Path::new(r"e:\indirilenler\FOLDWICK.EXE")));
		assert!(!P.is_app_file(Path::new(r"E:\Indirilenler\foto.jpg")));
		assert_eq!(P.refuse(Path::new(r"E:\Indirilenler"), false), None);
		assert_eq!(P.refuse(Path::new(r"E:\Indirilenler"), true), None);

	}

	#[test]
	fn files_may_not_be_sent_into_protected_places() {

		let P = prot();
		let R = |S: &str| P.refuse_dest(Path::new(S));
		assert_eq!(R(r"C:\Windows\System32"), Some(Refusal::WindowsFolder));
		assert_eq!(R(r"C:\Program Files\Foo"), Some(Refusal::ProgramFiles));
		assert_eq!(R(r"C:\Users\Özge\AppData\Roaming\Foo"), Some(Refusal::AppData));
		assert_eq!(R(r"D:\portable\foldwick\x"), Some(Refusal::AppOwn));
		assert_eq!(R(r"C:\Users\Özge"), None);
		assert_eq!(R(r"C:\Users\Özge\Pictures\2026"), None);
		assert_eq!(R(r"D:\Arşiv"), None);
		assert_eq!(R(r"C:\"), None);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn from_env_has_the_windows_folders() {

		let P = ProtectedPaths::from_env();
		assert!(P.windows.is_some());
		assert!(!P.program_files.is_empty());

	}
}
