use std::path::Path;

#[derive(Clone)]
pub struct InternetShortcut {
	original: Vec<u8>,
	pub url: String,
	pub icon: Option<(String, i32)>,
}

#[derive(Clone, Copy)]
enum Encoding {
	Utf8(bool),
	Utf16(bool),
	Ansi(&'static encoding_rs::Encoding),
}

fn decode(Data: &[u8]) -> Result<(String, Encoding), String> {

	if Data.starts_with(&[0xff, 0xfe]) || Data.starts_with(&[0xfe, 0xff]) {
		let Le = Data[0] == 0xff;
		let Bytes = &Data[2..];
		if Bytes.len() % 2 != 0 {
			return Err("Invalid UTF-16 shortcut".into());
		}
		let Units: Vec<_> = Bytes
			.chunks_exact(2)
			.map(|B| {
				if Le {
					u16::from_le_bytes([B[0], B[1]])
				} else {
					u16::from_be_bytes([B[0], B[1]])
				}
			})
			.collect();
		return String::from_utf16(&Units)
			.map(|S| (S, Encoding::Utf16(Le)))
			.map_err(|_| "Invalid UTF-16 shortcut".into());
	}
	if let Some(Bytes) = Data.strip_prefix(&[0xef, 0xbb, 0xbf]) {
		return std::str::from_utf8(Bytes)
			.map(|S| (S.to_owned(), Encoding::Utf8(true)))
			.map_err(|_| "Invalid UTF-8 shortcut".into());
	}
	if !Data.is_ascii() {
		if let Ok(S) = std::str::from_utf8(Data) {
			return Ok((S.to_owned(), Encoding::Utf8(false)));
		}
	}
	let Cp = unsafe { windows::Win32::Globalization::GetACP() };
	let Label = match Cp {
		932 => "shift_jis".to_string(),
		936 => "gbk".into(),
		949 => "euc-kr".into(),
		950 => "big5".into(),
		65001 => "utf-8".into(),
		_ => format!("windows-{Cp}"),
	};
	let Enc = encoding_rs::Encoding::for_label(Label.as_bytes())
		.ok_or_else(|| format!("Unsupported Windows code page {Cp}"))?;
	let (S, _, Invalid) = Enc.decode(Data);
	if Invalid {
		return Err("Invalid shortcut encoding".into());
	}
	let (Roundtrip, _, Invalid) = Enc.encode(&S);
	if Invalid || Roundtrip.as_ref() != Data {
		return Err("Shortcut encoding cannot be preserved".into());
	}
	Ok((S.into_owned(), Encoding::Ansi(Enc)))

}

fn encode(S: &str, Enc: Encoding) -> Result<Vec<u8>, String> {
	match Enc {
		Encoding::Utf8(Bom) => {
			let mut V = if Bom { vec![0xef, 0xbb, 0xbf] } else { vec![] };
			V.extend_from_slice(S.as_bytes());
			Ok(V)
		}
		Encoding::Utf16(Le) => {
			let mut V = if Le {
				vec![0xff, 0xfe]
			} else {
				vec![0xfe, 0xff]
			};
			for c in S.encode_utf16() {
				V.extend_from_slice(&if Le { c.to_le_bytes() } else { c.to_be_bytes() });
			}
			Ok(V)
		}
		Encoding::Ansi(Enc) => {
			let (Bytes, _, Invalid) = Enc.encode(S);
			if Invalid {
				Err("URL cannot be represented in the shortcut's encoding".into())
			} else {
				Ok(Bytes.into_owned())
			}
		}
	}
}

fn section_entry_range(S: &str, Key: &str) -> Result<Option<(std::ops::Range<usize>, std::ops::Range<usize>)>, String> {

	let mut Section = false;
	let mut Found = None;
	let mut Offset = 0;
	for Line in S.split_inclusive('\n') {
		let Text = Line.trim_end_matches(['\r', '\n']);
		let Trimmed = Text.trim();
		if Trimmed.starts_with('[') && Trimmed.ends_with(']') {
			Section = Trimmed[1..Trimmed.len() - 1].eq_ignore_ascii_case("InternetShortcut");
		} else if Section {
			if let Some(Eq) = Text.find('=') {
				if Text[..Eq].trim().eq_ignore_ascii_case(Key) {
					if Found.is_some() {
						return Err(format!("Shortcut contains multiple {Key} entries"));
					}
					Found = Some((Offset..Offset + Line.len(), Offset + Eq + 1..Offset + Text.len()));
				}
			}
		}
		Offset += Line.len();
	}
	Ok(Found)

}

fn url_range(S: &str) -> Result<std::ops::Range<usize>, String> {
	section_entry_range(S, "URL")?
		.map(|(_, Value)| Value)
		.ok_or_else(|| "Internet shortcut has no URL entry".into())
}

fn read_icon(S: &str) -> Option<(String, i32)> {

	let (_, FileRange) = section_entry_range(S, "IconFile").ok()??;
	let File = S[FileRange].trim();
	if File.is_empty() {
		return None;
	}
	let Index = section_entry_range(S, "IconIndex")
		.ok()
		.flatten()
		.and_then(|(_, R)| S[R].trim().parse::<i32>().ok())
		.unwrap_or(0);
	Some((File.to_owned(), Index))

}

fn section_insert_point(S: &str) -> Result<(usize, &'static str), String> {

	let Eol = if S.contains("\r\n") { "\r\n" } else { "\n" };
	let mut Section = false;
	let mut End = None;
	let mut Offset = 0;
	for Line in S.split_inclusive('\n') {
		let Text = Line.trim_end_matches(['\r', '\n']);
		let Trimmed = Text.trim();
		if Trimmed.starts_with('[') && Trimmed.ends_with(']') {
			if Section {
				return Ok((End.unwrap_or(Offset), Eol));
			}
			Section = Trimmed[1..Trimmed.len() - 1].eq_ignore_ascii_case("InternetShortcut");
			End = if Section { Some(Offset + Line.len()) } else { None };
		} else if Section && !Trimmed.is_empty() {
			End = Some(Offset + Line.len());
		}
		Offset += Line.len();
	}
	if Section {
		return Ok((End.unwrap_or(S.len()), Eol));
	}
	Err("Internet shortcut has no [InternetShortcut] section".into())

}

fn set_key(S: &mut String, Key: &str, Value: Option<&str>) -> Result<(), String> {

	match (section_entry_range(S, Key)?, Value) {
		(Some((_, ValRange)), Some(V)) => {
			S.replace_range(ValRange, V);
		}
		(Some((LineRange, _)), None) => {
			S.replace_range(LineRange, "");
		}
		(None, Some(V)) => {
			let (At, Eol) = section_insert_point(S)?;
			let Prefix = if At > 0 && !S[..At].ends_with('\n') { Eol } else { "" };
			S.insert_str(At, &format!("{Prefix}{Key}={V}{Eol}"));
		}
		(None, None) => {}
	}
	Ok(())

}

fn replace_fields(
	Data: &[u8],
	NewUrl: &str,
	NewIcon: Option<(&str, i32)>,
) -> Result<Vec<u8>, String> {

	if NewUrl.contains(['\r', '\n', '\0']) {
		return Err("URL must be a single line".into());
	}
	if let Some((File, _)) = NewIcon {
		if File.contains(['\r', '\n', '\0']) {
			return Err("Icon path must be a single line".into());
		}
	}
	let (mut S, Enc) = decode(Data)?;
	let Range = url_range(&S)?;
	S.replace_range(Range, NewUrl);
	match NewIcon {
		Some((File, Index)) => {
			set_key(&mut S, "IconFile", Some(File))?;
			set_key(&mut S, "IconIndex", Some(&Index.to_string()))?;
		}
		None => {
			set_key(&mut S, "IconFile", None)?;
			set_key(&mut S, "IconIndex", None)?;
		}
	}
	encode(&S, Enc)

}

#[cfg(test)]
fn replace_url(Data: &[u8], NewUrl: &str) -> Result<Vec<u8>, String> {

	if NewUrl.contains(['\r', '\n', '\0']) {
		return Err("URL must be a single line".into());
	}
	let (mut S, Enc) = decode(Data)?;
	let Range = url_range(&S)?;
	S.replace_range(Range, NewUrl);
	encode(&S, Enc)

}

pub fn read(path: &Path) -> Result<InternetShortcut, String> {

	let Original = std::fs::read(path).map_err(|E| E.to_string())?;
	if Original.len() > 1024 * 1024 {
		return Err("Internet shortcut is too large".into());
	}
	let (S, _) = decode(&Original)?;
	let Url = S[url_range(&S)?].to_owned();
	let Icon = read_icon(&S);
	Ok(InternetShortcut { original: Original, url: Url, icon: Icon })

}

pub fn save(
	path: &Path,
	Shortcut: &InternetShortcut,
	Url: &str,
	Icon: Option<(&str, i32)>,
) -> Result<InternetShortcut, String> {

	let IconOwned = Icon.map(|(F, I)| (F.to_owned(), I));
	let Bytes = if IconOwned == Shortcut.icon {
		if Url.contains(['\r', '\n', '\0']) {
			return Err("URL must be a single line".into());
		}
		let (mut S, Enc) = decode(&Shortcut.original)?;
		let Range = url_range(&S)?;
		S.replace_range(Range, Url);
		encode(&S, Enc)?
	} else {
		replace_fields(&Shortcut.original, Url, Icon)?
	};
	if std::fs::read(path).map_err(|E| E.to_string())? != Shortcut.original {
		return Err("Internet shortcut changed on disk; reopen Properties".into());
	}
	crate::shell::ensure_com();
	unsafe {
		use windows::Win32::System::Com::{
			CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READWRITE,
		};
		use windows::Win32::UI::Shell::{CLSID_InternetShortcut, IUniformResourceLocatorW};
		use windows::core::{Interface, PCWSTR};
		let Locator: IUniformResourceLocatorW =
			CoCreateInstance(&CLSID_InternetShortcut, None, CLSCTX_INPROC_SERVER)
				.map_err(|E| E.to_string())?;
		let File: IPersistFile = Locator.cast().map_err(|E| E.to_string())?;
		let Name = crate::wide::wide(path);
		let Value = crate::wide::wide(Url);
		File.Load(PCWSTR(Name.as_ptr()), STGM_READWRITE)
			.map_err(|E| E.to_string())?;
		Locator
			.SetURL(PCWSTR(Value.as_ptr()), 0)
			.map_err(|E| E.to_string())?;
		File.Save(PCWSTR(Name.as_ptr()), true)
			.map_err(|E| E.to_string())?;
	}
	std::fs::write(path, &Bytes).map_err(|E| {
		format!("Windows may already have saved the URL, but restoring the shortcut's other data failed: {E}. Reopen Properties and check the file.")
	})?;
	crate::shell::notify_updated(path);
	Ok(InternetShortcut {
		original: Bytes,
		url: Url.to_string(),
		icon: IconOwned,
	})

}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn changes_only_the_internet_shortcut_url() {

		let Source = b"[Other]\r\nURL=leave\r\n[InternetShortcut]\r\nIconFile=abc.ico\r\nURL=https://old.test\r\nIDList=123\r\n";
		let Expected = b"[Other]\r\nURL=leave\r\n[InternetShortcut]\r\nIconFile=abc.ico\r\nURL=https://new.test\r\nIDList=123\r\n";
		assert_eq!(replace_url(Source, "https://new.test").unwrap(), Expected);

	}
	#[test]
	fn rejects_newline_injection() {
		assert!(
			replace_url(
				b"[InternetShortcut]\nURL=https://old\n",
				"https://new\nIconFile=bad"
			)
			.is_err()
		);
	}
	#[test]
	fn preserves_utf16_and_other_fields() {
		for Little in [true, false] {
			let Input = "[InternetShortcut]\r\nURL=https://old\r\nIconFile=іконка.ico\r\n";
			let Output = "[InternetShortcut]\r\nURL=https://новий\r\nIconFile=іконка.ico\r\n";
			let Source = encode(Input, Encoding::Utf16(Little)).unwrap();
			let Expected = encode(Output, Encoding::Utf16(Little)).unwrap();
			assert_eq!(replace_url(&Source, "https://новий").unwrap(), Expected);
		}
	}
	#[test]
	fn refuses_duplicate_or_missing_url() {

		assert!(replace_url(b"[InternetShortcut]\nURL=one\nURL=two\n", "new").is_err());
		assert!(replace_url(b"[Other]\nURL=one\n", "new").is_err());

	}
	#[test]
	fn edits_a_real_file_and_refuses_external_changes() {

		let Dir = std::env::temp_dir().join(format!(
			"foldwick-url-{}-{:?}",
			std::process::id(),
			std::thread::current().id()
		));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("shortcut.url");
		std::fs::write(
			&File,
			b"[InternetShortcut]\r\nURL=https://old.test\r\nIconIndex=4\r\n",
		)
		.unwrap();
		let Shortcut = read(&File).unwrap();
		let Saved = save(&File, &Shortcut, "https://new.test", None).unwrap();
		assert_eq!(read(&File).unwrap().url, "https://new.test");
		assert_eq!(
			std::fs::read(&File).unwrap(),
			b"[InternetShortcut]\r\nURL=https://new.test\r\nIconIndex=4\r\n"
		);
		std::fs::write(&File, b"changed externally").unwrap();
		assert!(save(&File, &Saved, "https://third.test", None).is_err());
		assert_eq!(std::fs::read(&File).unwrap(), b"changed externally");
		std::fs::remove_dir_all(Dir).unwrap();

	}
	fn shell_url(path: &Path) -> String {

		use windows::Win32::System::Com::{
			CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ,
		};
		use windows::Win32::UI::Shell::{CLSID_InternetShortcut, IUniformResourceLocatorW};
		use windows::core::{Interface, PCWSTR};
		crate::shell::ensure_com();
		unsafe {
			let Locator: IUniformResourceLocatorW =
				CoCreateInstance(&CLSID_InternetShortcut, None, CLSCTX_INPROC_SERVER).unwrap();
			let File: IPersistFile = Locator.cast().unwrap();
			let Name = crate::wide::wide(path);
			File.Load(PCWSTR(Name.as_ptr()), STGM_READ).unwrap();
			let Ptr = Locator.GetURL().unwrap();
			let Url = Ptr.to_string().unwrap();
			CoTaskMemFree(Some(Ptr.0.cast()));
			Url
		}

	}
	#[test]
	fn windows_reloads_new_url_after_save() {

		let Dir = std::env::temp_dir().join(format!(
			"foldwick-url-shell-{}-{:?}",
			std::process::id(),
			std::thread::current().id()
		));
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join("shortcut.url");
		let Original = b"[InternetShortcut]\r\nURL=https://example.com/before\r\nIconFile=custom.ico\r\nCustomKey=keep\r\n";
		std::fs::write(&path, Original).unwrap();
		assert_eq!(shell_url(&path), "https://example.com/before");
		let Shortcut = read(&path).unwrap();
		let Saved = save(&path, &Shortcut, "https://example.com/after", Shortcut.icon.as_ref().map(|(F, I)| (F.as_str(), *I))).unwrap();
		assert_eq!(shell_url(&path), "https://example.com/after");
		assert_eq!(std::fs::read(&path).unwrap(), b"[InternetShortcut]\r\nURL=https://example.com/after\r\nIconFile=custom.ico\r\nCustomKey=keep\r\n");
		save(&path, &Saved, "https://example.com/again", Saved.icon.as_ref().map(|(F, I)| (F.as_str(), *I))).unwrap();
		assert_eq!(shell_url(&path), "https://example.com/again");
		std::fs::remove_dir_all(Dir).unwrap();

	}

	#[test]
	fn shell_cache_reader_child() {

		let Some(Dir) = std::env::var_os("FOLDWICK_URL_TEST_READER") else {
			return;
		};
		let Dir = std::path::PathBuf::from(Dir);
		let path = Dir.join("cross-process.url");
		assert_eq!(shell_url(&path), "https://example.com/before");
		std::fs::write(Dir.join("ready"), b"ready").unwrap();
		let Deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
		while !Dir.join("go").exists() && std::time::Instant::now() < Deadline {
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		assert!(Dir.join("go").exists(), "writer did not finish");
		assert_eq!(shell_url(&path), "https://example.com/after");

	}

	#[test]
	fn saving_refreshes_windows_reader_in_another_process() {

		let Dir = std::env::temp_dir().join(format!(
			"foldwick-url-cross-{}-{:?}",
			std::process::id(),
			std::thread::current().id()
		));
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join("cross-process.url");
		let Old =
			b"[InternetShortcut]\r\nURL=https://example.com/before\r\nIconFile=custom.ico\r\n";
		std::fs::write(&path, Old).unwrap();
		let mut Child = std::process::Command::new(std::env::current_exe().unwrap())
			.args([
				"--exact",
				"internet_shortcut::tests::shell_cache_reader_child",
				"--nocapture",
			])
			.env("FOLDWICK_URL_TEST_READER", &Dir)
			.spawn()
			.unwrap();
		let Deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
		while !Dir.join("ready").exists() && std::time::Instant::now() < Deadline {
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		assert!(Dir.join("ready").exists(), "reader did not start");
		let Shortcut = read(&path).unwrap();
		save(&path, &Shortcut, "https://example.com/after", Shortcut.icon.as_ref().map(|(F, I)| (F.as_str(), *I))).unwrap();
		std::fs::write(Dir.join("go"), b"go").unwrap();
		assert!(Child.wait().unwrap().success());
		assert_eq!(
			std::fs::read(&path).unwrap(),
			b"[InternetShortcut]\r\nURL=https://example.com/after\r\nIconFile=custom.ico\r\n"
		);
		std::fs::remove_dir_all(Dir).unwrap();

	}

	#[test]
	fn saving_utf16_preserves_original_encoding_and_metadata() {

		let Dir = std::env::temp_dir().join(format!(
			"foldwick-url-utf16-{}-{:?}",
			std::process::id(),
			std::thread::current().id()
		));
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join("shortcut.url");
		let Original = encode(
			"[InternetShortcut]\r\nURL=https://example.com/before\r\nIconFile=іконка.ico\r\n",
			Encoding::Utf16(true),
		)
		.unwrap();
		let Expected = encode(
			"[InternetShortcut]\r\nURL=https://example.com/after\r\nIconFile=іконка.ico\r\n",
			Encoding::Utf16(true),
		)
		.unwrap();
		std::fs::write(&path, &Original).unwrap();
		assert_eq!(shell_url(&path), "https://example.com/before");
		let Shortcut = read(&path).unwrap();
		save(&path, &Shortcut, "https://example.com/after", Shortcut.icon.as_ref().map(|(F, I)| (F.as_str(), *I))).unwrap();
		assert_eq!(shell_url(&path), "https://example.com/after");
		assert_eq!(std::fs::read(&path).unwrap(), Expected);
		std::fs::remove_dir_all(Dir).unwrap();

	}

	#[test]
	fn reads_adds_updates_and_removes_url_icon() {

		let Bare = b"[Other]\r\nIconFile=ignored.ico\r\n[InternetShortcut]\r\nURL=https://example.com\r\n";
		let Added = replace_fields(Bare, "https://example.com", Some((r"C:\icons\site.ico", 2))).unwrap();
		assert_eq!(
			Added,
			b"[Other]\r\nIconFile=ignored.ico\r\n[InternetShortcut]\r\nURL=https://example.com\r\nIconFile=C:\\icons\\site.ico\r\nIconIndex=2\r\n"
		);
		let Parsed = std::str::from_utf8(&Added).unwrap();
		assert_eq!(read_icon(Parsed), Some((r"C:\icons\site.ico".to_string(), 2)));

		let Updated = replace_fields(&Added, "https://example.com", Some((r"C:\Windows\System32\shell32.dll", 13))).unwrap();
		assert_eq!(
			Updated,
			b"[Other]\r\nIconFile=ignored.ico\r\n[InternetShortcut]\r\nURL=https://example.com\r\nIconFile=C:\\Windows\\System32\\shell32.dll\r\nIconIndex=13\r\n"
		);

		let Cleared = replace_fields(&Updated, "https://example.com", None).unwrap();
		assert_eq!(Cleared, Bare);
		assert_eq!(read_icon(std::str::from_utf8(&Cleared).unwrap()), None);

	}

	#[test]
	fn rejects_newline_injection_in_icon_path() {
		assert!(
			replace_fields(
				b"[InternetShortcut]\nURL=https://example.com\n",
				"https://example.com",
				Some(("a.ico\nURL=https://evil.test", 0)),
			)
			.is_err()
		);
	}

	#[test]
	fn edits_icon_while_preserving_other_sections_and_utf16() {

		let Input = "[InternetShortcut]\r\nURL=https://example.com\r\nIDList=123\r\n[Other]\r\nKeep=yes\r\n";
		let Source = encode(Input, Encoding::Utf16(true)).unwrap();
		let Expected = encode(
			"[InternetShortcut]\r\nURL=https://example.com\r\nIDList=123\r\nIconFile=іконка.ico\r\nIconIndex=0\r\n[Other]\r\nKeep=yes\r\n",
			Encoding::Utf16(true),
		)
		.unwrap();
		assert_eq!(replace_fields(&Source, "https://example.com", Some(("іконка.ico", 0))).unwrap(), Expected);

	}
}
