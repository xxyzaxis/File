use std::path::Path;

use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
use windows::Win32::UI::Shell::{PickIconDlg, SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify};
use windows::core::PCWSTR;

use crate::localized::decode_with_codepage;
use crate::wide::{from_wide, wide};

fn decode(B: &[u8]) -> String {
	decode_with_codepage(B, crate::encoding::legacy_ansi_codepage())
}

fn encode(Text: &str) -> Vec<u8> {

	let mut Out = vec![0xff, 0xfe];
	for U in Text.encode_utf16() {
		Out.extend_from_slice(&U.to_le_bytes());
	}
	Out

}

fn section_name(Line: &str) -> Option<&str> {

	let T = Line.trim();
	T.strip_prefix('[')?.strip_suffix(']')

}

fn key_value(Line: &str) -> Option<(&str, &str)> {

	let (K, V) = Line.split_once('=')?;
	Some((K.trim(), V.trim()))

}

fn get_key(Lines: &[String], Section: &str, Key: &str) -> Option<String> {

	let mut Inside = false;
	for L in Lines {
		if let Some(S) = section_name(L) {
			Inside = S.eq_ignore_ascii_case(Section);
		} else if Inside && let Some((K, V)) = key_value(L) && K.eq_ignore_ascii_case(Key) {
			return Some(V.to_string());
		}
	}
	None

}

fn remove_key(Lines: &mut Vec<String>, Section: &str, Key: &str) {

	let mut Inside = false;
	Lines.retain(|L| {
		if let Some(S) = section_name(L) {
			Inside = S.eq_ignore_ascii_case(Section);
			true
		} else {
			!(Inside && key_value(L).is_some_and(|(K, _)| K.eq_ignore_ascii_case(Key)))
		}
	});

}

fn set_key(Lines: &mut Vec<String>, Section: &str, Key: &str, Value: &str) {

	remove_key(Lines, Section, Key);
	let Entry = format!("{Key}={Value}");
	match Lines.iter().position(|L| section_name(L).is_some_and(|S| S.eq_ignore_ascii_case(Section))) {
		Some(I) => Lines.insert(I + 1, Entry),
		None => {
			Lines.insert(0, Entry);
			Lines.insert(0, format!("[{Section}]"));
		}
	}

}

fn tidy(Lines: &mut Vec<String>) -> bool {

	let mut Out: Vec<String> = Vec::new();
	let mut I = 0;
	while I < Lines.len() {
		if section_name(&Lines[I]).is_some() {
			let mut J = I + 1;
			while J < Lines.len() && section_name(&Lines[J]).is_none() {
				J += 1;
			}
			if Lines[I + 1..J].iter().any(|L| !L.trim().is_empty()) {
				Out.push(Lines[I].clone());
				Out.extend(Lines[I + 1..J].iter().filter(|L| !L.trim().is_empty()).cloned());
			}
			I = J;
		} else {
			if !Lines[I].trim().is_empty() {
				Out.push(Lines[I].clone());
			}
			I += 1;
		}
	}
	*Lines = Out;
	Lines.is_empty()

}

fn read_lines(Ini: &Path) -> Vec<String> {
	std::fs::read(Ini).map(|B| decode(&B).lines().map(str::to_string).collect()).unwrap_or_default()
}

fn set_raw_attrs(path: &Path, Attrs: u32) -> std::io::Result<()> {

	let W = wide(path);
	unsafe { SetFileAttributesW(PCWSTR(W.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(Attrs)) }.map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))

}

fn attrs_of(path: &Path) -> Option<u32> {

	use std::os::windows::fs::MetadataExt;
	std::fs::symlink_metadata(path).ok().map(|M| M.file_attributes())

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderIcon {
	pub file: String,
	pub index: i32,
}

pub fn folder_icon_info(Dir: &Path) -> Option<FolderIcon> {

	let Lines = read_lines(&Dir.join("desktop.ini"));
	if let Some(Res) = get_key(&Lines, ".ShellClassInfo", "IconResource").filter(|S| !S.is_empty()) {
		let (File, Index) = match Res.rsplit_once(',') {
			Some((F, I)) if I.trim().parse::<i32>().is_ok() => (F.trim().trim_matches('"').to_string(), I.trim().parse().unwrap_or(0)),
			_ => (Res.trim_matches('"').to_string(), 0),
		};
		return Some(FolderIcon { file: File, index: Index });
	}
	let File = get_key(&Lines, ".ShellClassInfo", "IconFile").filter(|S| !S.is_empty())?;
	let Index = get_key(&Lines, ".ShellClassInfo", "IconIndex").and_then(|S| S.parse().ok()).unwrap_or(0);
	Some(FolderIcon { file: File.trim_matches('"').to_string(), index: Index })

}

pub fn folder_icon(Dir: &Path) -> Option<(String, i32)> {
	folder_icon_info(Dir).map(|I| (I.file, I.index))
}

pub fn set_folder_icon(Dir: &Path, Icon: Option<(&str, i32)>) -> anyhow::Result<()> {

	let Ini = Dir.join("desktop.ini");
	let mut Lines = read_lines(&Ini);
	let Existed = Ini.exists();
	match Icon {
		Some((File, Index)) => {
			remove_key(&mut Lines, ".ShellClassInfo", "IconFile");
			remove_key(&mut Lines, ".ShellClassInfo", "IconIndex");
			set_key(&mut Lines, ".ShellClassInfo", "IconResource", &format!("{File},{Index}"));
			tidy(&mut Lines);
			if Existed {
				set_raw_attrs(&Ini, 0x80u32)?;
			}
			let mut Text = Lines.join("\r\n");
			Text.push_str("\r\n");
			std::fs::write(&Ini, encode(&Text))?;
			set_raw_attrs(&Ini, 0x2u32 | 0x4u32)?;
			let Cur = attrs_of(Dir).unwrap_or(0);
			if Cur & 0x1u32 == 0 {
				set_raw_attrs(Dir, Cur | 0x1u32)?;
			}
		}
		None => {
			if !Existed {
				return Ok(());
			}
			remove_key(&mut Lines, ".ShellClassInfo", "IconResource");
			remove_key(&mut Lines, ".ShellClassInfo", "IconFile");
			remove_key(&mut Lines, ".ShellClassInfo", "IconIndex");
			let Empty = tidy(&mut Lines);
			set_raw_attrs(&Ini, 0x80u32)?;
			if Empty {
				std::fs::remove_file(&Ini)?;
				let Cur = attrs_of(Dir).unwrap_or(0);
				if Cur & 0x1u32 != 0 {
					let a = Cur & !0x1u32;
					set_raw_attrs(Dir, if a == 0 { 0x80u32 } else { a })?;
				}
			} else {
				let mut Text = Lines.join("\r\n");
				Text.push_str("\r\n");
				std::fs::write(&Ini, encode(&Text))?;
				set_raw_attrs(&Ini, 0x2u32 | 0x4u32)?;
			}
		}
	}
	let W = wide(Dir);
	unsafe { SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(W.as_ptr() as *const _), None) };
	Ok(())

}

fn write_ini_atomic(Ini: &Path, Bytes: &[u8]) -> std::io::Result<()> {

	let Tmp = Ini.with_file_name("desktop.ini.fw-tmp");
	let Existed = Ini.exists();
	let OldAttrs = if Existed { attrs_of(Ini) } else { None };
	let WriteRes = (|| -> std::io::Result<()> {
		let _ = std::fs::remove_file(&Tmp);
		let mut F = std::fs::File::create_new(&Tmp)?;
		use std::io::Write;
		F.write_all(Bytes)?;
		F.sync_all()?;
		Ok(())
	})();
	if let Err(e) = WriteRes {
		let _ = std::fs::remove_file(&Tmp);
		return Err(e);
	}
	if Existed {
		if let Err(e) = set_raw_attrs(Ini, 0x80u32) {
			let _ = std::fs::remove_file(&Tmp);
			return Err(e);
		}
	}
	if let Err(e) = std::fs::rename(&Tmp, Ini) {
		let _ = std::fs::remove_file(&Tmp);
		if let Some(a) = OldAttrs {
			let _ = set_raw_attrs(Ini, a);
		}
		return Err(e);
	}
	Ok(())

}

pub fn normalize_folder_tags(Tags: &[String]) -> Vec<String> {

	let mut Out: Vec<String> = Vec::new();
	for T in Tags.iter().map(|S| S.trim()).filter(|S| !S.is_empty()) {
		if !Out.iter().any(|O| O.eq_ignore_ascii_case(T)) {
			Out.push(T.to_string());
		}
	}
	Out

}

pub fn folder_tags(Dir: &Path) -> Vec<String> {

	let Text = match std::fs::read(Dir.join("desktop.ini")) {
		Ok(B) => decode(&B),
		Err(_) => return Vec::new(),
	};
	fw_core::wintags::folder_tags(&Text)

}

pub fn set_folder_tags(Dir: &Path, Tags: &[String]) -> anyhow::Result<()> {

	let Ini = Dir.join("desktop.ini");
	let (mut Lines, Existed) = match std::fs::read(&Ini) {
		Ok(B) => (decode(&B).lines().map(str::to_string).collect::<Vec<_>>(), true),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), false),
		Err(e) => return Err(e.into()),
	};
	let Clean = normalize_folder_tags(Tags);
	if !Clean.is_empty() {
		set_key(&mut Lines, "{F29F85E0-4FF9-1068-AB91-08002B27B3D9}", "Prop5", &format!("31,{}", Clean.join(";")));
		tidy(&mut Lines);
		let mut Text = Lines.join("\r\n");
		Text.push_str("\r\n");
		write_ini_atomic(&Ini, &encode(&Text))?;
		set_raw_attrs(&Ini, 0x2u32 | 0x4u32)?;
		let Cur = attrs_of(Dir).unwrap_or(0);
		if Cur & 0x1u32 == 0 {
			set_raw_attrs(Dir, Cur | 0x1u32)?;
		}
	} else if Existed {
		remove_key(&mut Lines, "{F29F85E0-4FF9-1068-AB91-08002B27B3D9}", "Prop5");
		let Empty = tidy(&mut Lines);
		if Empty {
			set_raw_attrs(&Ini, 0x80u32)?;
			std::fs::remove_file(&Ini)?;
			let Cur = attrs_of(Dir).unwrap_or(0);
			if Cur & 0x1u32 != 0 {
				let a = Cur & !0x1u32;
				set_raw_attrs(Dir, if a == 0 { 0x80u32 } else { a })?;
			}
		} else {
			let mut Text = Lines.join("\r\n");
			Text.push_str("\r\n");
			write_ini_atomic(&Ini, &encode(&Text))?;
			set_raw_attrs(&Ini, 0x2u32 | 0x4u32)?;
		}
	} else {
		return Ok(());
	}
	let W = wide(Dir);
	unsafe { SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(W.as_ptr() as *const _), None) };
	Ok(())

}

const ICON_PATH_VARS: [&str; 21] = [
	"SystemRoot",
	"windir",
	"SystemDrive",
	"ProgramFiles",
	"ProgramFiles(x86)",
	"ProgramW6432",
	"CommonProgramFiles",
	"ProgramData",
	"ALLUSERSPROFILE",
	"PUBLIC",
	"USERPROFILE",
	"APPDATA",
	"LOCALAPPDATA",
	"HOMEDRIVE",
	"HOMEPATH",
	"TEMP",
	"TMP",
	"CommonProgramFiles(x86)",
	"OneDrive",
	"OneDriveConsumer",
	"OneDriveCommercial",
];

fn remote_root(P: &Path) -> Option<String> {

	use std::path::{Component, Prefix};
	match P.components().next() {
		Some(Component::Prefix(Pre)) => match Pre.kind() {
			Prefix::UNC(Server, Share) | Prefix::VerbatimUNC(Server, Share) => {
				Some(format!(r"\\{}\{}", Server.to_string_lossy(), Share.to_string_lossy()).to_lowercase())
			}
			Prefix::Disk(_) | Prefix::VerbatimDisk(_) => None,
			_ => Some(String::new()),
		},
		_ => {
			let S = P.to_string_lossy();
			(S.starts_with(r"\\") || S.starts_with("//")).then(String::new)
		}
	}

}

pub fn icon_on_another_computer(Icon: &Path, From: Option<&Path>) -> bool {
	match remote_root(Icon) {
		None => false,
		Some(Root) => Root.is_empty() || From.and_then(remote_root).is_none_or(|Own| Own != Root),
	}
}

pub fn expand_env(S: &str) -> String {

	let mut Out = String::new();
	let mut Rest = S;
	while let Some(a) = Rest.find('%') {
		Out.push_str(&Rest[..a]);
		let After = &Rest[a + 1..];
		match After.find('%') {
			Some(B) if B > 0 && ICON_PATH_VARS.iter().any(|V| V.eq_ignore_ascii_case(&After[..B])) && std::env::var(&After[..B]).is_ok() => {
				Out.push_str(&std::env::var(&After[..B]).unwrap_or_default());
				Rest = &After[B + 1..];
			}
			_ => {
				Out.push('%');
				Rest = After;
			}
		}
	}
	Out.push_str(Rest);
	Out

}

pub fn pick_icon(Owner: HWND, File: &str, Index: i32) -> Option<(String, i32)> {

	crate::shell::ensure_com();
	let Start = if File.is_empty() { r"%SystemRoot%\System32\shell32.dll".to_string() } else { File.to_string() };
	let Start = expand_env(&Start);
	let mut Buf = [0u16; 520];
	let W = wide(&Start);
	let N = W.len().min(Buf.len() - 1);
	Buf[..N].copy_from_slice(&W[..N]);
	let mut Idx = if File.is_empty() { 3 } else { Index };
	let IsOk = unsafe { PickIconDlg(Some(Owner), &mut Buf, Some(&mut Idx)) };
	if IsOk == 0 {
		return None;
	}
	let Chosen = expand_env(&from_wide(&Buf));
	if Chosen.is_empty() { None } else { Some((Chosen, Idx)) }

}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp(Name: &str) -> std::path::PathBuf {

		let d = std::env::temp_dir().join(format!("fw-folder-custom-{}-{Name}", std::process::id()));
		std::fs::create_dir_all(&d).unwrap();
		d

	}

	#[test]
	fn set_read_remove_icon() {

		let d = temp("a");
		assert_eq!(folder_icon(&d), None);
		set_folder_icon(&d, Some((r"C:\Windows\System32\shell32.dll", 4))).unwrap();
		assert_eq!(folder_icon(&d), Some((r"C:\Windows\System32\shell32.dll".to_string(), 4)));
		let Ini = d.join("desktop.ini");
		let Bytes = std::fs::read(&Ini).unwrap();
		assert_eq!(&Bytes[..2], &[0xff, 0xfe]);
		let a = attrs_of(&Ini).unwrap();
		assert!(a & 0x2u32 != 0 && a & 0x4u32 != 0);
		assert!(attrs_of(&d).unwrap() & 0x1u32 != 0);
		set_folder_icon(&d, Some((r"C:\x\y.ico", 0))).unwrap();
		assert_eq!(folder_icon(&d), Some((r"C:\x\y.ico".to_string(), 0)));
		set_folder_icon(&d, None).unwrap();
		assert_eq!(folder_icon(&d), None);
		assert!(!Ini.exists());
		assert!(attrs_of(&d).unwrap() & 0x1u32 == 0);
		set_folder_icon(&d, None).unwrap();
		std::fs::remove_dir_all(&d).unwrap();

	}

	#[test]
	fn unrelated_keys_survive_and_legacy_form_is_read() {

		let d = temp("b");
		let Ini = d.join("desktop.ini");
		std::fs::write(&Ini, "[.ShellClassInfo]\r\nIconFile=C:\\a.dll\r\nIconIndex=-7\r\nInfoTip=Merhaba\r\n\r\n[ViewState]\r\nMode=\r\nVid=\r\n").unwrap();
		assert_eq!(folder_icon(&d), Some((r"C:\a.dll".to_string(), -7)));
		set_folder_icon(&d, Some((r"C:\b.ico", 0))).unwrap();
		assert_eq!(folder_icon(&d), Some((r"C:\b.ico".to_string(), 0)));
		let Text = decode(&std::fs::read(&Ini).unwrap());
		assert!(Text.contains("InfoTip=Merhaba") && Text.contains("[ViewState]") && !Text.contains("IconIndex"), "{Text}");
		set_folder_icon(&d, None).unwrap();
		assert_eq!(folder_icon(&d), None);
		let Text = decode(&std::fs::read(&Ini).unwrap());
		assert!(Text.contains("InfoTip=Merhaba") && !Text.contains("IconResource"), "{Text}");
		assert!(attrs_of(&d).unwrap() & 0x1u32 != 0);
		set_raw_attrs(&Ini, 0x80u32).unwrap();
		set_raw_attrs(&d, 0x10).unwrap();
		std::fs::remove_dir_all(&d).unwrap();

	}

	#[test]
	fn an_ansi_file_is_read_in_the_code_page_of_the_pc() {

		let mut Raw = b"[.ShellClassInfo]\r\nIconResource=E:\\awa\\".to_vec();
		Raw.extend_from_slice(&[0xCE, 0xC4, 0xBC, 0xFE, 0xBC, 0xD0]);
		Raw.extend_from_slice(b"\\imageres.icl,3\r\n");
		let Lines: Vec<String> = decode_with_codepage(&Raw, 936).lines().map(str::to_string).collect();
		assert_eq!(get_key(&Lines, ".ShellClassInfo", "IconResource").as_deref(), Some(r"E:\awa\文件夹\imageres.icl,3"));
		let Text = "[.ShellClassInfo]\r\nInfoTip=文件夹\r\n";
		assert_eq!(decode(Text.as_bytes()), Text);
		assert_eq!(decode(&[&[0xEF, 0xBB, 0xBF], Text.as_bytes()].concat()), Text);
		assert_eq!(decode(&encode(Text)), Text);
		let Be: Vec<u8> = [0xFE, 0xFF].into_iter().chain(Text.encode_utf16().flat_map(u16::to_be_bytes)).collect();
		assert_eq!(decode(&Be), Text);

	}

	#[test]
	fn env_expansion() {

		assert_eq!(expand_env("100%"), "100%");
		assert_eq!(expand_env("%NO_SUCH_VAR_X%\\a"), "%NO_SUCH_VAR_X%\\a");
		if let Ok(R) = std::env::var("SystemRoot") {
			assert_eq!(expand_env(r"%SystemRoot%\x"), format!(r"{R}\x"));
			assert_eq!(expand_env(r"%systemroot%\x"), format!(r"{R}\x"), "any letter case, as Windows reads them");
		}
		assert!(std::env::var("PATH").is_ok());
		assert_eq!(expand_env(r"\\host\%PATH%\a.ico"), r"\\host\%PATH%\a.ico");

	}

	#[test]
	fn an_icon_on_another_computer_is_told_from_one_at_home() {

		let P = Path::new;
		assert!(!icon_on_another_computer(P(r"C:\Windows\System32\shell32.dll"), Some(P(r"D:\Music"))));
		assert!(!icon_on_another_computer(P(r"\\?\C:\Icons\a.ico"), None));
		assert!(!icon_on_another_computer(P("folder.ico"), Some(P(r"\\nas\media\Films"))));
		assert!(icon_on_another_computer(P(r"\\evil\x\a.ico"), Some(P(r"D:\Music"))));
		assert!(icon_on_another_computer(P(r"\\evil\x\a.ico"), None));
		assert!(icon_on_another_computer(P(r"\\evil\x\a.ico"), Some(P(r"\\nas\media\Films"))));
		assert!(icon_on_another_computer(P(r"\\nas\other\a.ico"), Some(P(r"\\nas\media\Films"))));
		assert!(icon_on_another_computer(P(r"\\?\UNC\evil\x\a.ico"), Some(P(r"D:\Music"))));
		assert!(icon_on_another_computer(P("//evil/x/a.ico"), Some(P(r"D:\Music"))));
		assert!(!icon_on_another_computer(P(r"\\NAS\Media\icons\a.ico"), Some(P(r"\\nas\media\Films"))));
		assert!(!icon_on_another_computer(P(r"\\?\UNC\nas\media\a.ico"), Some(P(r"\\nas\media\Films"))));
		assert!(icon_on_another_computer(P(r"\\.\pipe\x"), Some(P(r"D:\Music"))));

	}

	#[test]
	fn folder_tags_round_trip_preserves_other_keys_and_cleans_up() {

		let d = std::env::temp_dir().join(format!("fw-wintags-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(&d).unwrap();
		let Ini = d.join("desktop.ini");
		std::fs::write(&Ini, "[.ShellClassInfo]\r\nIconResource=x.ico,0\r\nInfoTip=KeepMe\r\n").unwrap();

		set_folder_tags(&d, &["Games".into(), " Work ".into(), "games".into()]).unwrap();
		assert_eq!(folder_tags(&d), ["Games", "Work"]);
		assert!(attrs_of(&d).unwrap() & 0x1u32 != 0);
		let Text = decode(&std::fs::read(&Ini).unwrap());
		assert!(Text.contains("IconResource=x.ico,0") && Text.contains("InfoTip=KeepMe"), "{Text}");

		std::fs::write(d.join("desktop.ini.fw-tmp"), "old").unwrap();
		set_folder_tags(&d, &["Work".into()]).unwrap();
		assert_eq!(folder_tags(&d), ["Work"]);
		assert!(!d.join("desktop.ini.fw-tmp").exists());

		set_folder_tags(&d, &[]).unwrap();
		assert!(folder_tags(&d).is_empty());
		let Text = decode(&std::fs::read(&Ini).unwrap());
		assert!(Text.contains("IconResource=x.ico,0") && Text.contains("InfoTip=KeepMe") && !Text.contains("Prop5"), "{Text}");

		set_raw_attrs(&Ini, 0x80u32).unwrap();
		set_raw_attrs(&d, 0x10).unwrap();
		std::fs::remove_dir_all(&d).unwrap();

	}
}
