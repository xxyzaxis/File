use std::io::{Read, Write};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
	#[default]
	Open,
	Save,
	Folder,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Filter {
	pub name: String,
	pub spec: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Request {
	pub mode: Mode,
	pub multi: bool,
	pub title: String,
	pub ok_label: String,
	pub folder: Option<String>,
	pub file_name: String,
	pub filters: Vec<Filter>,
	pub filter_index: u32,
	pub default_ext: String,
	pub overwrite_prompt: bool,
	pub owner: isize,
	pub app: String,
	#[serde(default)]
	pub folder_label: String,
	#[serde(default)]
	pub folder_from_app: Option<bool>,
}

pub fn folder_label_from(ForFolder: &str, ForFile: &str) -> String {

	let (Folder, File) = (ForFolder.trim(), ForFile.trim());
	if Folder.is_empty() || Folder == File { String::new() } else { Folder.to_string() }

}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
	pub ok: bool,
	pub paths: Vec<String>,
	pub filter_index: u32,
	#[serde(default)]
	pub windows: bool,
}

pub fn windows_apps_path() -> Option<std::path::PathBuf> {

	if let Some(Dir) = std::env::var_os("FOLDWICK_CONFIG_DIR") {
		return Some(std::path::PathBuf::from(Dir).join(WINDOWS_APPS_FILE));
	}
	std::env::var_os("LOCALAPPDATA").map(|Base| std::path::PathBuf::from(Base).join("foldwick").join(WINDOWS_APPS_FILE))

}

pub const WINDOWS_APPS_FILE: &str = "dialog-windows-apps.txt";

pub const BUILT_IN_WINDOWS_APPS: [&str; 6] = ["PickerHost.exe", "SLDWORKS.exe", "WindowsTerminal.exe", "dia.exe", "reaper.exe", "firefox.exe"];

pub fn keeps_windows_dialog(Text: &str, Exe: &str) -> bool {

	let Exe = Exe.trim();
	(BUILT_IN_WINDOWS_APPS.iter().any(|A| A.eq_ignore_ascii_case(Exe)) && !windows_app_listed(Text, &format!("!{Exe}"))) || windows_app_listed(Text, Exe)

}

pub fn windows_app_listed(Text: &str, Exe: &str) -> bool {

	let Exe = Exe.trim();
	!Exe.is_empty() && Text.lines().map(str::trim).filter(|L| !L.is_empty() && !L.starts_with('#')).any(|L| L.eq_ignore_ascii_case(Exe))

}

pub fn windows_apps_text(Apps: &[String]) -> String {

	let mut Out = String::from("# Programs whose Open / Save windows stay Windows' own. Written by foldwick from Settings > Advanced.\n");
	for A in Apps {
		Out.push_str(A.trim());
		Out.push('\n');
	}
	Out

}

pub fn write_msg<T: Serialize>(W: &mut impl Write, Msg: &T) -> std::io::Result<()> {

	let Body = serde_json::to_vec(Msg)?;
	W.write_all(&(Body.len() as u32).to_le_bytes())?;
	W.write_all(&Body)?;
	W.flush()

}

pub fn read_msg<T: for<'a> Deserialize<'a>>(R: &mut impl Read) -> std::io::Result<T> {

	let mut Len = [0u8; 4];
	R.read_exact(&mut Len)?;
	let Len = u32::from_le_bytes(Len) as usize;
	if Len > 16 << 20 {
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "message too large"));
	}
	let mut Body = vec![0u8; Len];
	R.read_exact(&mut Body)?;
	serde_json::from_slice(&Body).map_err(|E| std::io::Error::new(std::io::ErrorKind::InvalidData, E))

}

pub fn matches(Spec: &str, Name: &str) -> bool {

	let Name = Name.to_lowercase();
	Spec.split(';').map(|P| P.trim().to_lowercase()).filter(|P| !P.is_empty()).any(|P| glob(&P, &Name))

}

fn glob(P: &str, S: &str) -> bool {

	if P == "*" || P == "*.*" {
		return true;
	}
	let (P, S): (Vec<char>, Vec<char>) = (P.chars().collect(), S.chars().collect());
	let (mut Pi, mut Si, mut Star, mut Mark) = (0, 0, None, 0);
	while Si < S.len() {
		if Pi < P.len() && (P[Pi] == '?' || P[Pi] == S[Si]) {
			Pi += 1;
			Si += 1;
		} else if Pi < P.len() && P[Pi] == '*' {
			Star = Some(Pi);
			Mark = Si;
			Pi += 1;
		} else if let Some(St) = Star {
			Pi = St + 1;
			Mark += 1;
			Si = Mark;
		} else {
			return false;
		}
	}
	while Pi < P.len() && P[Pi] == '*' {
		Pi += 1;
	}
	Pi == P.len()

}

pub fn first_ext(Spec: &str) -> Option<String> {
	Spec.split(';').map(str::trim).find_map(|P| P.strip_prefix("*.").filter(|E| !E.is_empty() && !E.contains(['*', '?'])).map(str::to_string))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickEnd {
	Taken,
	Refused,
	Cancelled,
	Windows,
}

pub fn pick_end(Answer: Option<&Response>, Refused: bool) -> PickEnd {
	match Answer {
		None => PickEnd::Windows,
		Some(R) if R.windows => PickEnd::Windows,
		Some(R) if !R.ok => PickEnd::Cancelled,
		Some(R) if R.paths.is_empty() => PickEnd::Windows,
		Some(_) if Refused => PickEnd::Refused,
		Some(_) => PickEnd::Taken,
	}
}

pub fn nearest_existing_folder(Folder: &std::path::Path, IsDir: &dyn Fn(&std::path::Path) -> bool) -> Option<std::path::PathBuf> {
	Folder.ancestors().find(|A| !A.as_os_str().is_empty() && IsDir(A)).map(std::path::Path::to_path_buf)
}

#[cfg(test)]
mod tests {
	#[test]
	fn the_windows_dialog_list_names_programs_in_any_case() {

		let Text = super::windows_apps_text(&["MyApp.exe".into(), "other.exe".into()]);
		assert!(super::windows_app_listed(&Text, "myapp.exe"));
		assert!(super::windows_app_listed(&Text, "OTHER.EXE"));
		assert!(!super::windows_app_listed(&Text, "notepad.exe"));
		assert!(!super::windows_app_listed(&Text, ""), "an app that did not say its name is never listed");
		assert!(!super::windows_app_listed("# myapp.exe\n", "myapp.exe"), "a comment is not a name");

	}

	#[test]
	fn built_in_programs_need_no_file_and_can_be_switched_off() {

		for A in super::BUILT_IN_WINDOWS_APPS {
			assert!(super::keeps_windows_dialog("", &A.to_uppercase()), "{A}");
		}
		assert!(!super::keeps_windows_dialog("", "myapp.exe") && !super::keeps_windows_dialog("", ""));
		let Text = super::windows_apps_text(&["myapp.exe".into(), "!firefox.exe".into()]);
		assert!(!super::keeps_windows_dialog(&Text, "firefox.exe"));
		assert!(super::keeps_windows_dialog(&Text, "myapp.exe") && super::keeps_windows_dialog(&Text, "PickerHost.exe"));

	}

	use super::*;

	#[test]
	fn an_app_takes_folders_when_its_button_says_something_else_for_a_folder() {

		assert_eq!(folder_label_from("Select Folder", "Open"), "Select Folder");
		assert_eq!(folder_label_from(" Klasör Seç ", "Aç"), "Klasör Seç");
		assert_eq!(folder_label_from("Choose", ""), "Choose");
		assert_eq!(folder_label_from("Open", "Open"), "");
		assert_eq!(folder_label_from("", ""), "");
		assert_eq!(folder_label_from("", "Open"), "");
		assert_eq!(folder_label_from("Import", " Import "), "");

	}

	#[test]
	fn a_request_from_an_older_dll_has_no_folder_label() {

		let mut V = serde_json::to_value(Request::default()).unwrap();
		V.as_object_mut().unwrap().remove("folder_label");
		let R: Request = serde_json::from_value(V).unwrap();
		assert_eq!(R.folder_label, "");

	}

	#[test]
	fn garbage_on_the_pipe_is_an_error_not_a_panic() {

		let mut Seed = 0x2545_f491_4f6c_dd1du64;
		let mut Next = move || {
			Seed ^= Seed << 13;
			Seed ^= Seed >> 7;
			Seed ^= Seed << 17;
			Seed
		};
		for Round in 0..2000 {
			let N = (Next() % 64) as usize;
			let mut Bytes: Vec<u8> = (0..N).map(|_| Next() as u8).collect();
			if Round % 3 == 0 && Bytes.len() >= 4 {
				let Len = (Bytes.len() - 4) as u32;
				Bytes[..4].copy_from_slice(&Len.to_le_bytes());
			}
			let _ = super::read_msg::<Request>(&mut Bytes.as_slice());
			let _ = super::read_msg::<Response>(&mut Bytes.as_slice());
		}
		let mut WrongShape = Vec::new();
		super::write_msg(&mut WrongShape, &serde_json::json!({ "mode": 7, "paths": "x" })).unwrap();
		assert!(super::read_msg::<Response>(&mut WrongShape.as_slice()).is_err());
		let Huge = (u32::MAX).to_le_bytes();
		assert!(super::read_msg::<Request>(&mut Huge.as_slice()).is_err());

	}

	#[test]
	fn round_trip() {

		let R = Request { mode: Mode::Save, title: "Kaydet".into(), filters: vec![Filter { name: "Metin".into(), spec: "*.txt".into() }], filter_index: 1, ..Default::default() };
		let mut Buf = Vec::new();
		write_msg(&mut Buf, &R).unwrap();
		assert_eq!(read_msg::<Request>(&mut Buf.as_slice()).unwrap(), R);

	}

	#[test]
	fn a_cancel_is_only_the_users_dismissal() {

		let Picked = Response { ok: true, paths: vec![r"C:\Users\me\a.txt".into()], filter_index: 1, windows: false };
		assert_eq!(pick_end(Some(&Picked), false), PickEnd::Taken);
		assert_eq!(pick_end(Some(&Picked), true), PickEnd::Refused, "OnFileOk refused it: asked again, not cancelled");
		let Empty = Response { paths: Vec::new(), ..Picked.clone() };
		assert_eq!(pick_end(Some(&Empty), false), PickEnd::Windows, "a success with no path is no answer, not a cancel");
		let Cancelled = Response { ok: false, paths: Vec::new(), filter_index: 1, windows: false };
		assert_eq!(pick_end(Some(&Cancelled), false), PickEnd::Cancelled);
		assert_eq!(pick_end(None, false), PickEnd::Windows, "no answer: Windows' dialog");
		assert_eq!(pick_end(Some(&Response { windows: true, ..Default::default() }), false), PickEnd::Windows, "the user chose Windows' dialog");

	}

	#[test]
	fn patterns() {

		assert!(matches("*.txt;*.md", "Notlar.MD"));
		assert!(!matches("*.txt;*.md", "a.rs"));
		assert!(matches("*.*", "README"));
		assert!(matches("rapor-??.pdf", "rapor-01.pdf"));
		assert!(!matches("rapor-??.pdf", "rapor-1.pdf"));
		assert_eq!(first_ext("*.jpg;*.jpeg"), Some("jpg".into()));
		assert_eq!(first_ext("*.*"), None);

	}

	#[test]
	fn a_folder_that_is_gone_starts_in_the_nearest_one_that_exists() {

		use std::path::{Path, PathBuf};
		let Existing = |P: &Path| matches!(P.to_str(), Some("a") | Some("a/b"));
		assert_eq!(nearest_existing_folder(Path::new("a/b/c/d"), &Existing), Some(PathBuf::from("a/b")));
		assert_eq!(nearest_existing_folder(Path::new("a/b"), &Existing), Some(PathBuf::from("a/b")));
		assert_eq!(nearest_existing_folder(Path::new("x/y"), &Existing), None, "nothing above it exists");
		assert_eq!(nearest_existing_folder(Path::new(""), &Existing), None);

	}
}
