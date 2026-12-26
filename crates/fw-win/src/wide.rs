use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf, Prefix};

pub fn wide(S: impl AsRef<OsStr>) -> Vec<u16> {
	S.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

pub fn shell_name(S: impl AsRef<OsStr>) -> Vec<u16> {

	let mut W: Vec<u16> = S.as_ref().encode_wide().collect();
	let Ftp: Vec<u16> = "ftp://".encode_utf16().collect();
	let IsFtp = W.len() > Ftp.len() && W[..Ftp.len()].iter().zip(&Ftp).all(|(a, B)| char::from_u32(u32::from(*a)).is_some_and(|c| c.to_ascii_lowercase() as u32 == u32::from(*B)));
	if IsFtp {
		for c in W.iter_mut() {
			if *c == u16::from(b'\\') {
				*c = u16::from(b'/');
			}
		}
	}
	W.push(0);
	W

}

pub fn from_wide(Buf: &[u16]) -> String {

	let Len = Buf.iter().position(|&c| c == 0).unwrap_or(Buf.len());
	String::from_utf16_lossy(&Buf[..Len])

}

pub fn long_path(P: &Path) -> Vec<u16> {

	let S = P.as_os_str();
	let mut Raw: Vec<u16> = S.encode_wide().collect();
	for c in Raw.iter_mut() {
		if *c == u16::from(b'/') {
			*c = u16::from(b'\\');
		}
	}
	let HasPrefix = Raw.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16]);
	let IsUnc = Raw.starts_with(&[b'\\' as u16, b'\\' as u16]);
	let mut Out: Vec<u16> = Vec::with_capacity(Raw.len() + 9);
	if !HasPrefix {
		if IsUnc {
			Out.extend(r"\\?\UNC".encode_utf16());
			Out.extend_from_slice(&Raw[1..]);
		} else {
			Out.extend(r"\\?\".encode_utf16());
			Out.extend_from_slice(&Raw);
		}
	} else {
		Out.extend_from_slice(&Raw);
	}
	Out.push(0);
	Out

}

fn ends_with_dot_or_space(Name: &OsStr) -> bool {

	if Name == OsStr::new(".") || Name == OsStr::new("..") {
		return false;
	}
	matches!(Name.encode_wide().last(), Some(c) if c == u16::from(b'.') || c == u16::from(b' '))

}

fn component_offender<'a>(c: &Component<'a>) -> Option<&'a OsStr> {
	match c {
		Component::Normal(Name) if ends_with_dot_or_space(Name) => Some(Name),
		Component::Prefix(prefix) => match prefix.kind() {
			Prefix::UNC(_, Share) | Prefix::VerbatimUNC(_, Share) if ends_with_dot_or_space(Share) => Some(Share),
			_ => None,
		},
		_ => None,
	}
}

pub(crate) fn trailing_dot_or_space(path: &Path) -> Option<&OsStr> {

	if fw_core::addrcmd::looks_like_url(&path.to_string_lossy()) {
		return None;
	}
	path.components().find_map(|c| component_offender(&c))

}

fn offending_component(path: &Path) -> Option<(&OsStr, bool)> {

	let Comps: Vec<Component<'_>> = path.components().collect();
	for (I, c) in Comps.iter().enumerate() {
		if let Some(Name) = component_offender(c) {
			let IsFolder = matches!(c, Component::Prefix(_)) || I + 1 < Comps.len();
			return Some((Name, IsFolder));
		}
	}
	None

}

fn strip_verbatim_prefix(W: &[u16]) -> PathBuf {

	const VERBATIM: [u16; 4] = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
	if !W.starts_with(&VERBATIM) {
		return PathBuf::from(OsString::from_wide(W));
	}
	let Rest = &W[4..];
	let IsUnc = Rest.len() >= 4
		&& Rest[..3].iter().zip(b"unc").all(|(&a, &B)| char::from_u32(u32::from(a)).is_some_and(|c| c.to_ascii_lowercase() as u32 == u32::from(B)))
		&& Rest[3] == u16::from(b'\\');
	if IsUnc {
		let mut Out = Vec::with_capacity(Rest.len() - 2);
		Out.push(b'\\' as u16);
		Out.push(b'\\' as u16);
		Out.extend_from_slice(&Rest[4..]);
		PathBuf::from(OsString::from_wide(&Out))
	} else {
		PathBuf::from(OsString::from_wide(Rest))
	}

}

fn short_path_wide(Long: &[u16]) -> Option<Vec<u16>> {

	use windows::Win32::Storage::FileSystem::GetShortPathNameW;
	use windows::core::PCWSTR;
	let mut Buf = vec![0u16; Long.len().max(260)];
	loop {
		let N = unsafe { GetShortPathNameW(PCWSTR(Long.as_ptr()), Some(&mut Buf)) } as usize;
		if N == 0 {
			return None;
		}
		if N < Buf.len() {
			Buf.truncate(N);
			return Some(Buf);
		}
		Buf.resize(N, 0);
	}

}

fn alternate_short_name(path: &Path) -> Option<OsString> {

	use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
	use windows::core::PCWSTR;
	let Long = long_path(path);
	let mut Data = WIN32_FIND_DATAW::default();
	let Handle = unsafe { FindFirstFileW(PCWSTR(Long.as_ptr()), &mut Data) }.ok()?;
	let _ = unsafe { FindClose(Handle) };
	let Len = Data.cAlternateFileName.iter().position(|&c| c == 0).unwrap_or(Data.cAlternateFileName.len());
	if Len == 0 {
		return None;
	}
	let Alt = OsString::from_wide(&Data.cAlternateFileName[..Len]);
	(!ends_with_dot_or_space(&Alt)).then_some(Alt)

}

fn resolve_remaining_short_names(path: &Path) -> Result<PathBuf, anyhow::Error> {

	let Comps: Vec<Component<'_>> = path.components().collect();
	let mut Out = PathBuf::new();
	for (I, c) in Comps.iter().enumerate() {
		match c {
			Component::Normal(Name) if ends_with_dot_or_space(Name) => {
				let Probe = Out.join(Name);
				match alternate_short_name(&Probe) {
					Some(Alt) => Out.push(Alt),
					None => return Err(unopenable_error(Name, I + 1 < Comps.len())),
				}
			}
			_ => Out.push(c.as_os_str()),
		}
	}
	if let Some((Name, IsFolder)) = offending_component(&Out) {
		return Err(unopenable_error(Name, IsFolder));
	}
	Ok(Out)

}

pub fn openable_path(path: &Path) -> anyhow::Result<PathBuf> {

	if trailing_dot_or_space(path).is_none() {
		return Ok(path.to_path_buf());
	}
	let Comps: Vec<Component<'_>> = path.components().collect();
	let LastBad = Comps.iter().rposition(|c| component_offender(c).is_some()).unwrap();
	let Split = if matches!(Comps.get(LastBad + 1), Some(Component::RootDir)) { LastBad + 2 } else { LastBad + 1 };
	let BadPrefix: PathBuf = Comps[..Split].iter().collect();

	if let Some(ShortW) = short_path_wide(&long_path(&BadPrefix)) {
		let mut Resolved = strip_verbatim_prefix(&ShortW);
		for c in &Comps[Split..] {
			Resolved.push(c.as_os_str());
		}
		if trailing_dot_or_space(&Resolved).is_none() {
			return Ok(Resolved);
		}
		return resolve_remaining_short_names(&Resolved);
	}

	let (Name, IsFolder) = offending_component(path).expect("checked above");
	Err(unopenable_error(Name, IsFolder))

}

fn unopenable_error(Name: &OsStr, IsFolder: bool) -> anyhow::Error {

	let Name = Name.to_string_lossy();
	if IsFolder {
		anyhow::anyhow!("Windows programs cannot open a file in \"{Name}\" because the folder's name ends with a dot or a space; rename the folder to open it")
	} else {
		anyhow::anyhow!("Windows programs cannot open \"{Name}\" because its name ends with a dot or a space; rename it to open it")
	}

}

pub fn long_names(Paths: &[PathBuf]) -> Vec<PathBuf> {
	Paths.iter().map(|P| long_name(P).unwrap_or_else(|| P.clone())).collect()
}

fn long_name(P: &Path) -> Option<PathBuf> {

	use std::os::windows::ffi::OsStringExt;
	use windows::Win32::Storage::FileSystem::GetLongPathNameW;
	if !P.as_os_str().encode_wide().any(|c| c == u16::from(b'~')) {
		return None;
	}
	let W = long_path(P);
	let mut Buf = vec![0u16; 32768];
	let N = unsafe { GetLongPathNameW(windows::core::PCWSTR(W.as_ptr()), Some(&mut Buf)) } as usize;
	if N == 0 || N > Buf.len() {
		return None;
	}
	let Long = &Buf[..N];
	let (prefix, Unc): (Vec<u16>, Vec<u16>) = (r"\\?\".encode_utf16().collect(), r"\\?\UNC\".encode_utf16().collect());
	let Out = if P.as_os_str().encode_wide().take(4).eq(prefix.iter().copied()) {
		Long.to_vec()
	} else if let Some(Rest) = Long.strip_prefix(&Unc[..]) {
		r"\\".encode_utf16().chain(Rest.iter().copied()).collect()
	} else {
		Long.strip_prefix(&prefix[..]).unwrap_or(Long).to_vec()
	};
	Some(PathBuf::from(std::ffi::OsString::from_wide(&Out)))

}

#[cfg(test)]
mod tests {
	use super::*;

	struct TempDir(PathBuf);
	impl TempDir {
		fn new(Tag: &str) -> Self {

			let Dir = std::env::temp_dir().join(format!("fw-wide-{Tag}-{}", std::process::id()));
			let Verbatim = PathBuf::from(from_wide(&long_path(&Dir)));
			let _ = std::fs::remove_dir_all(&Verbatim);
			std::fs::create_dir_all(&Verbatim).unwrap();
			Self(Dir)

		}
	}
	impl Drop for TempDir {
		fn drop(&mut self) {

			let Verbatim = PathBuf::from(from_wide(&long_path(&self.0)));
			let _ = std::fs::remove_dir_all(&Verbatim);

		}
	}

	fn verbatim(P: &Path) -> PathBuf {
		PathBuf::from(from_wide(&long_path(P)))
	}

	#[test]
	fn a_name_that_only_looks_short_stays() {

		let D = std::env::temp_dir().join(format!("fw-long-names-{}", std::process::id()));
		std::fs::create_dir_all(&D).unwrap();
		let D = long_names(&[D])[0].clone();
		let Own = D.join("notes~1");
		std::fs::write(&Own, b"x").unwrap();
		let Verbatim = PathBuf::from(format!(r"\\?\{}", Own.display()));
		let Same = vec![Own, Verbatim, D.join("gone~1"), PathBuf::from(r"C:\Users\x"), PathBuf::from("ftp://h/a~1"), PathBuf::from("a~1")];
		assert_eq!(long_names(&Same), Same);
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn an_ftp_address_reaches_the_shell_with_slashes_and_a_path_as_it_is() {

		let Text = |W: Vec<u16>| from_wide(&W);
		assert_eq!(Text(shell_name(r"ftp://192.168.1.5:2221\DCIM\a.jpg")), "ftp://192.168.1.5:2221/DCIM/a.jpg");
		assert_eq!(Text(shell_name(r"FTP://h\x")), "FTP://h/x");
		assert_eq!(Text(shell_name(r"C:\Users\x")), r"C:\Users\x");
		assert_eq!(Text(shell_name(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\x")), r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\x");

	}

	#[test]
	fn detects_components_ending_with_dot_or_space() {

		assert_eq!(trailing_dot_or_space(Path::new(r"C:\a.\b")), Some(OsStr::new("a.")));
		assert_eq!(trailing_dot_or_space(Path::new(r"C:\a\b.")), Some(OsStr::new("b.")));
		assert_eq!(trailing_dot_or_space(Path::new(r"C:\a \b")), Some(OsStr::new("a ")));
		assert_eq!(trailing_dot_or_space(Path::new(r"C:\a\..\b")), None);
		assert_eq!(trailing_dot_or_space(Path::new(r"\\?\C:\a.\b")), Some(OsStr::new("a.")));
		assert_eq!(trailing_dot_or_space(Path::new(r"\\server\share.\x")), Some(OsStr::new("share.")));
		assert_eq!(trailing_dot_or_space(Path::new(r"\\?\UNC\server\share.\x")), Some(OsStr::new("share.")));
		assert_eq!(trailing_dot_or_space(Path::new(r"C:\a\.\b")), None);
		assert_eq!(trailing_dot_or_space(Path::new(r"\\?\C:\a\..\b")), None);
		assert_eq!(trailing_dot_or_space(Path::new(r"C:\a\.hidden\file.txt")), None);
		assert_eq!(trailing_dot_or_space(Path::new("https://en.wikipedia.org/wiki/Inc.")), None);

	}

	#[test]
	fn strips_verbatim_and_unc_prefixes() {

		let Strip = |S: &str| {
			let W: Vec<u16> = S.encode_utf16().collect();
			strip_verbatim_prefix(&W)
		};
		assert_eq!(Strip(r"\\?\C:\Temp\INC~1"), PathBuf::from(r"C:\Temp\INC~1"));
		assert_eq!(Strip(r"\\?\UNC\server\SHARE~1\a.txt"), PathBuf::from(r"\\server\SHARE~1\a.txt"));
		assert_eq!(Strip(r"\\?\unc\server\share\a.txt"), PathBuf::from(r"\\server\share\a.txt"));
		assert_eq!(Strip(r"C:\Temp\a.txt"), PathBuf::from(r"C:\Temp\a.txt"));

	}

	#[test]
	fn normal_path_comes_back_unchanged() {

		let Tmp = TempDir::new("normal");
		let File = Tmp.0.join("plain").join("a.txt");
		std::fs::create_dir_all(File.parent().unwrap()).unwrap();
		std::fs::write(&File, b"hello").unwrap();
		assert_eq!(openable_path(&File).unwrap(), File);

	}

	#[test]
	fn file_in_trailing_dot_or_space_folder_is_openable_or_explained() {

		let Tmp = TempDir::new("folder");
		for FolderName in ["Inc.", "Space "] {
			let Folder = Tmp.0.join(FolderName);
			let File = Folder.join("a.json");
			std::fs::create_dir_all(verbatim(&Folder)).unwrap();
			std::fs::write(verbatim(&File), b"payload-5076").unwrap();

			match openable_path(&File) {
				Ok(Resolved) => {
					let S = Resolved.to_string_lossy();
					assert!(!S.starts_with(r"\\?\"), "must be a plain unprefixed path: {S}");
					assert_eq!(std::fs::read(&Resolved).unwrap(), b"payload-5076", "plain path {S} must be readable");
					assert_eq!(Resolved.extension().and_then(|E| E.to_str()), Some("json"), "extension preserved: {S}");
					println!("issue 5076 [{FolderName}]: short path used -> {S}");
				}
				Err(E) => {
					let Msg = format!("{E:#}");
					assert!(Msg.contains(FolderName), "error must name the offending folder {FolderName:?}: {Msg}");
					println!("issue 5076 [{FolderName}]: short names off -> {Msg}");
				}
			}
		}

	}

	#[test]
	fn file_ending_with_dot_is_openable_or_explained() {

		let Tmp = TempDir::new("filedot");
		for FileName in ["a.txt.", "a."] {
			let File = Tmp.0.join(FileName);
			std::fs::write(verbatim(&File), b"dot-file-5076").unwrap();

			match openable_path(&File) {
				Ok(Resolved) => {
					let S = Resolved.to_string_lossy();
					assert!(!S.starts_with(r"\\?\"), "must be a plain unprefixed path: {S}");
					assert_eq!(std::fs::read(&Resolved).unwrap(), b"dot-file-5076", "plain path {S} must be readable");
					println!("issue 5076 [{FileName}]: short path used -> {S}");
				}
				Err(E) => {
					let Msg = format!("{E:#}");
					assert!(Msg.contains(FileName), "error must name the offending file {FileName:?}: {Msg}");
					println!("issue 5076 [{FileName}]: short names off -> {Msg}");
				}
			}
		}

	}

	#[test]
	fn unresolvable_trailing_dot_folder_returns_clear_error() {

		let Missing = std::env::temp_dir().join(format!("fw-wide-missing-{}", std::process::id())).join("Inc.").join("a.txt");
		let Failure = openable_path(&Missing).unwrap_err();
		let Msg = format!("{Failure:#}");
		assert!(Msg.contains("Inc."), "{Msg}");
		assert!(Msg.to_ascii_lowercase().contains("rename"), "{Msg}");

	}
}
