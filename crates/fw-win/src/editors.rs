use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
	pub name: &'static str,
	pub exe: PathBuf,
}

struct Known {
	name: &'static str,
	folder: &'static str,
	exe: &'static str,
	entry: &'static str,
}

const KNOWN: &[Known] = &[
	Known { name: "VS Code", folder: "Microsoft VS Code", exe: "Code.exe", entry: "Visual Studio Code" },
	Known { name: "VS Code Insiders", folder: "Microsoft VS Code Insiders", exe: "Code - Insiders.exe", entry: "Visual Studio Code Insiders" },
	Known { name: "Cursor", folder: "cursor", exe: "Cursor.exe", entry: "Cursor" },
	Known { name: "Windsurf", folder: "Windsurf", exe: "Windsurf.exe", entry: "Windsurf" },
	Known { name: "Antigravity", folder: "Antigravity", exe: "Antigravity.exe", entry: "Antigravity" },
	Known { name: "Antigravity IDE", folder: "Antigravity IDE", exe: "Antigravity IDE.exe", entry: "Antigravity IDE" },
	Known { name: "Kiro", folder: "Kiro", exe: "Kiro.exe", entry: "Kiro" },
	Known { name: "VSCodium", folder: "VSCodium", exe: "VSCodium.exe", entry: "VSCodium" },
	Known { name: "Trae", folder: "Trae", exe: "Trae.exe", entry: "Trae" },
	Known { name: "Zed", folder: "Zed", exe: "Zed.exe", entry: "Zed" },
];

const FRESH: Duration = Duration::from_secs(15);

fn in_folders(Roots: &[PathBuf]) -> Vec<(usize, PathBuf)> {

	let mut Out = Vec::new();
	for (I, K) in KNOWN.iter().enumerate() {
		for Root in Roots {
			let Exe = Root.join(K.folder).join(K.exe);
			if Exe.is_file() {
				Out.push((I, Exe));
			}
		}
	}
	Out

}

fn from_entry(Display: &str, Icon: &str) -> Option<(usize, PathBuf)> {

	let Exe = PathBuf::from(Icon.split(',').next().unwrap_or("").trim().trim_matches('"'));
	let File = Exe.file_name()?.to_str()?;
	let Display = Display.to_lowercase();
	let I = KNOWN.iter().position(|K| File.eq_ignore_ascii_case(K.exe) && Display.contains(&K.entry.to_lowercase()))?;
	Some((I, Exe))

}

pub fn folder_args(Editor: &Path, Dir: &Path) -> Vec<std::ffi::OsString> {

	if let Some(Uri) = wsl_uri(Dir)
		&& has_wsl_extension(Editor)
	{
		return vec!["--folder-uri".into(), Uri.into()];
	}
	vec![Dir.into()]

}

fn has_wsl_extension(Editor: &Path) -> bool {

	let Name = Editor.file_name().map(|N| N.to_string_lossy().to_lowercase()).unwrap_or_default();
	let Data = match Name.as_str() {
		"code.exe" => ".vscode",
		"code - insiders.exe" => ".vscode-insiders",
		_ => return false,
	};
	let Some(Home) = std::env::var_os("USERPROFILE").map(PathBuf::from) else { return false };
	std::fs::read_dir(Home.join(Data).join("extensions"))
		.is_ok_and(|d| d.flatten().any(|E| E.file_name().to_string_lossy().to_lowercase().starts_with("ms-vscode-remote.remote-wsl-")))

}

fn wsl_uri(Dir: &Path) -> Option<String> {

	let (Host, Rest) = Dir.to_str()?.strip_prefix(r"\\")?.split_once('\\')?;
	if !Host.eq_ignore_ascii_case("wsl.localhost") && !Host.eq_ignore_ascii_case("wsl$") {
		return None;
	}
	let mut Parts = Rest.split('\\').filter(|p| !p.is_empty());
	let mut Uri = format!("vscode-remote://wsl+{}", uri_part(Parts.next()?));
	let Folders: Vec<String> = Parts.map(uri_part).collect();
	Uri.push('/');
	Uri.push_str(&Folders.join("/"));
	Some(Uri)

}

fn uri_part(Name: &str) -> String {

	let Linux: String = Name.chars().map(|c| if ('\u{F001}'..='\u{F07F}').contains(&c) { char::from((c as u32 - 0xF000) as u8) } else { c }).collect();
	let mut Out = String::new();
	for B in Linux.bytes() {
		if B.is_ascii_alphanumeric() || b"-._~".contains(&B) {
			Out.push(char::from(B));
		} else {
			Out.push_str(&format!("%{B:02X}"));
		}
	}
	Out

}

fn uninstall_entries() -> Vec<(String, String)> {

	let mut Out = Vec::new();
	each_uninstall_entry(|Root, Sub| {
		let Some(Icon) = crate::bench::reg_string(Root, Sub, "DisplayIcon") else { return };
		let Display = crate::bench::reg_string(Root, Sub, "DisplayName").unwrap_or_default();
		Out.push((Display, Icon));
	});
	Out

}

pub fn registered_program(Name: &str, Exe: &str) -> Option<PathBuf> {

	let Name = Name.to_lowercase();
	let mut Found = None;
	each_uninstall_entry(|Root, Sub| {
		if Found.is_some() {
			return;
		}
		let Display = crate::bench::reg_string(Root, Sub, "DisplayName").unwrap_or_default();
		if !Display.to_lowercase().contains(&Name) {
			return;
		}
		let Location = crate::bench::reg_string(Root, Sub, "InstallLocation").map(|L| PathBuf::from(L.trim().trim_matches('"')).join(Exe));
		let Icon = crate::bench::reg_string(Root, Sub, "DisplayIcon").map(|I| PathBuf::from(I.split(',').next().unwrap_or("").trim().trim_matches('"')));
		Found = program_in_entry(Location, Icon, Exe).into_iter().find(|p| p.is_file());
	});
	Found

}

fn program_in_entry(Location: Option<PathBuf>, Icon: Option<PathBuf>, Exe: &str) -> Vec<PathBuf> {

	let Location = Location.filter(|L| L.parent().is_some_and(|d| !d.as_os_str().is_empty()));
	let Icon = Icon.filter(|I| I.file_name().and_then(|F| F.to_str()).is_some_and(|F| F.eq_ignore_ascii_case(Exe)));
	Location.into_iter().chain(Icon).collect()

}

fn each_uninstall_entry(mut F: impl FnMut(windows::Win32::System::Registry::HKEY, &str)) {

	use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW};
	const KEYS: [&str; 2] = [r"Software\Microsoft\Windows\CurrentVersion\Uninstall", r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"];
	for Root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
		for Base in KEYS {
			let W = crate::wide::wide(Base);
			let mut Key = HKEY::default();
			if unsafe { RegOpenKeyExW(Root, windows::core::PCWSTR(W.as_ptr()), Some(0), KEY_READ, &mut Key) }.is_err() {
				continue;
			}
			for I in 0.. {
				let mut Name = [0u16; 256];
				let mut Len = Name.len() as u32;
				if unsafe { RegEnumKeyExW(Key, I, Some(windows::core::PWSTR(Name.as_mut_ptr())), &mut Len, None, None, None, None) }.is_err() {
					break;
				}
				let Sub = format!(r"{Base}\{}", String::from_utf16_lossy(&Name[..Len as usize]));
				F(Root, &Sub);
			}
			unsafe {
				let _ = RegCloseKey(Key);
			}
		}
	}

}

fn merged(mut Found: Vec<(usize, PathBuf)>) -> Vec<Editor> {

	Found.sort_by_key(|(I, _)| *I);
	let mut Seen = std::collections::HashSet::new();
	Found.into_iter().filter(|(_, Exe)| Seen.insert(Exe.to_string_lossy().to_lowercase())).map(|(I, Exe)| Editor { name: KNOWN[I].name, exe: Exe }).collect()

}

fn program_roots() -> Vec<PathBuf> {

	let Var = |Name: &str| std::env::var_os(Name).map(PathBuf::from);
	[Var("LOCALAPPDATA").map(|p| p.join("Programs")), Var("ProgramFiles"), Var("ProgramFiles(x86)")].into_iter().flatten().collect()

}

fn detect() -> Vec<Editor> {

	let mut Found = in_folders(&program_roots());
	Found.extend(uninstall_entries().iter().filter_map(|(Display, Icon)| from_entry(Display, Icon)).filter(|(_, Exe)| Exe.is_file()));
	merged(Found)

}

struct State {
	list: Vec<Editor>,
	at: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State { list: Vec::new(), at: None });

fn state() -> std::sync::MutexGuard<'static, State> {
	STATE.lock().unwrap_or_else(|Poisoned| Poisoned.into_inner())
}

pub fn peek() -> (Vec<Editor>, bool) {

	let S = state();
	(S.list.clone(), S.at.is_some_and(|T| T.elapsed() < FRESH))

}

pub fn refresh() -> bool {

	let List = detect();
	let mut S = state();
	let Changed = S.list != List;
	*S = State { list: List, at: Some(Instant::now()) };
	Changed

}

pub fn installed() -> Vec<Editor> {

	let (List, Fresh) = peek();
	if Fresh {
		return List;
	}
	refresh();
	peek().0

}

pub fn name_of(List: &[Editor], Exe: &Path) -> Option<&'static str> {

	let Wanted = Exe.to_string_lossy().to_lowercase();
	List.iter().find(|E| E.exe.to_string_lossy().to_lowercase() == Wanted).map(|E| E.name)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_wsl_folder_becomes_vs_codes_remote_uri() {

		let Uri = |p: &str| wsl_uri(Path::new(p));
		assert_eq!(Uri(r"\\wsl.localhost\Ubuntu-24.04\home\me").as_deref(), Some("vscode-remote://wsl+Ubuntu-24.04/home/me"));
		assert_eq!(Uri(r"\\WSL$\Debian\").as_deref(), Some("vscode-remote://wsl+Debian/"));
		assert_eq!(Uri("\\\\wsl.localhost\\Ubuntu\\a b#\u{e9}%\\x\u{F03A}y").as_deref(), Some("vscode-remote://wsl+Ubuntu/a%20b%23%C3%A9%25/x%3Ay"));
		assert_eq!(Uri(r"\\nas\share\x"), None);
		assert_eq!(Uri(r"C:\work"), None);
		for (Editor, Dir) in [(r"C:\P\Zed.exe", r"\\wsl.localhost\Ubuntu\home"), (r"C:\P\Code.exe", r"C:\work")] {
			assert_eq!(folder_args(Path::new(Editor), Path::new(Dir)), [Dir]);
		}

	}

	#[test]
	fn an_uninstall_entry_says_where_its_program_is() {

		let p = |S: &str| Some(PathBuf::from(S));
		assert_eq!(
			program_in_entry(p(r"D:\Program\QuickLook\QuickLook.exe"), p(r"D:\Program\QuickLook\QuickLook.EXE")),
			vec![PathBuf::from(r"D:\Program\QuickLook\QuickLook.exe"), PathBuf::from(r"D:\Program\QuickLook\QuickLook.EXE")]
		);
		assert_eq!(program_in_entry(None, p(r"D:\Q\Uninstall.exe")), Vec::<PathBuf>::new(), "an icon of another program");
		assert_eq!(program_in_entry(p("QuickLook.exe"), None), Vec::<PathBuf>::new(), "an empty install folder");

	}

	#[test]
	#[ignore]
	fn a_registered_program_on_this_machine() {

		let Ok(V) = std::env::var("FW_PROGRAM") else { return };
		let (Name, Exe) = V.split_once('|').unwrap();
		println!("{Name} / {Exe}: {:?}", registered_program(Name, Exe));

	}

	fn program_in_entry(Location: Option<PathBuf>, Icon: Option<PathBuf>) -> Vec<PathBuf> {
		super::program_in_entry(Location, Icon, "QuickLook.exe")
	}

	fn name(I: usize) -> &'static str {
		KNOWN[I].name
	}

	#[test]
	fn an_uninstall_entry_is_an_editor_by_its_name_and_its_program() {

		let Entry = |Display: &str, Icon: &str| from_entry(Display, Icon).map(|(I, Exe)| (name(I), Exe));
		let Ide = r"C:\Users\x\AppData\Local\Programs\Antigravity IDE\Antigravity IDE.exe";
		assert_eq!(Entry("Antigravity IDE (User)", Ide), Some(("Antigravity IDE", PathBuf::from(Ide))));
		assert_eq!(Entry("Antigravity (User)", r"C:\P\Antigravity\Antigravity.exe").map(|e| e.0), Some("Antigravity"));
		assert_eq!(Entry("Microsoft Visual Studio Code (User)", r#""D:\Tools\VS Code\Code.exe",0"#), Some(("VS Code", PathBuf::from(r"D:\Tools\VS Code\Code.exe"))));
		assert_eq!(Entry("Microsoft Visual Studio Code Insiders (User)", r"C:\P\Code - Insiders.exe").map(|e| e.0), Some("VS Code Insiders"));
		assert_eq!(Entry("Cursor (User)", r"c:\p\cursor\CURSOR.EXE").map(|e| e.0), Some("Cursor"), "letters' case does not matter");
		assert_eq!(Entry("Kiro", r"C:\P\Kiro\unins000.exe"), None);
		assert_eq!(Entry("Zed Attack Proxy", r"C:\P\ZAP\ZAP.exe"), None);
		assert_eq!(Entry("Barcode Studio", r"C:\P\Barcode\Code.exe"), None);
		assert_eq!(Entry("File Pilot", r"C:\P\FilePilot\FPilot.exe"), None);
		assert_eq!(Entry("Cursor", ""), None);

	}

	#[test]
	fn editors_are_found_in_their_folders_under_a_programs_folder() {

		let Root = std::env::temp_dir().join(format!("fw-editors-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		for (Folder, Exe) in [("cursor", "Cursor.exe"), ("Kiro", "Kiro.exe"), ("Windsurf", "notes.txt"), ("Somebody Else", "Code.exe")] {
			std::fs::create_dir_all(Root.join(Folder)).unwrap();
			std::fs::write(Root.join(Folder).join(Exe), b"").unwrap();
		}
		let Found = in_folders(&[Root.join("not there"), Root.clone()]);
		assert_eq!(Found.iter().map(|(i, _)| name(*i)).collect::<Vec<_>>(), ["Cursor", "Kiro"], "in the table's order; a folder without the program is none");
		assert_eq!(Found[0].1, Root.join("cursor").join("Cursor.exe"));
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn an_editor_found_twice_is_listed_once_in_the_tables_order() {

		let At = |N: &str| KNOWN.iter().position(|K| K.name == N).unwrap();
		let List = merged(vec![
			(At("Kiro"), PathBuf::from(r"C:\P\Kiro\Kiro.exe")),
			(At("Cursor"), PathBuf::from(r"C:\P\cursor\Cursor.exe")),
			(At("Kiro"), PathBuf::from(r"c:\p\kiro\kiro.exe")),
			(At("Cursor"), PathBuf::from(r"D:\Portable\Cursor\Cursor.exe")),
		]);
		assert_eq!(List.iter().map(|e| e.name).collect::<Vec<_>>(), ["Cursor", "Cursor", "Kiro"], "two installs of one editor are two");
		assert_eq!(name_of(&List, Path::new(r"C:\p\KIRO\Kiro.exe")), Some("Kiro"));
		assert_eq!(name_of(&List, Path::new(r"C:\Tools\mine.exe")), None);
		assert!(merged(Vec::new()).is_empty());

	}

	#[test]
	#[ignore]
	fn the_editors_on_this_machine() {
		for E in detect() {
			eprintln!("{}: {}", E.name, E.exe.display());
		}
	}
}
