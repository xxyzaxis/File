use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Storage::FileSystem::GetFileAttributesW;
use windows::Win32::UI::Shell::SHLoadIndirectString;
use windows::core::PCWSTR;

use crate::wide::{from_wide, long_path, wide};

type Cache<K> = Mutex<HashMap<K, Option<Arc<str>>>>;

fn by_path() -> &'static Cache<PathBuf> {

	static C: OnceLock<Cache<PathBuf>> = OnceLock::new();
	C.get_or_init(Default::default)

}

fn by_resource() -> &'static Cache<String> {

	static C: OnceLock<Cache<String>> = OnceLock::new();
	C.get_or_init(Default::default)

}

pub fn folder_label(Dir: &Path, Attrs: Option<u32>) -> Option<Arc<str>> {

	if let Some(Hit) = by_path().lock().ok()?.get(Dir) {
		return Hit.clone();
	}
	if is_network(Dir) {
		return None;
	}
	let a = Attrs.unwrap_or_else(|| unsafe { GetFileAttributesW(PCWSTR(long_path(Dir).as_ptr())) });
	let Label = if a != u32::MAX && a & 0x10u32 != 0 && a & (0x1u32 | 0x4u32) != 0 {
		std::fs::read(Dir.join("desktop.ini")).ok().and_then(|Raw| resource_name(&decode(&Raw))).and_then(|R| resolve(&R))
	} else {
		None
	};
	if let Ok(mut c) = by_path().lock() {
		if c.len() > 4096 {
			c.clear();
		}
		c.insert(Dir.to_path_buf(), Label.clone());
	}
	Label

}

pub fn label_if_known(Dir: &Path) -> Option<Arc<str>> {
	by_path().lock().ok()?.get(Dir)?.clone()
}

pub fn is_known(Dir: &Path) -> bool {
	by_path().lock().is_ok_and(|c| c.contains_key(Dir))
}

pub fn warm<I: IntoIterator<Item = PathBuf>>(Dirs: I) -> usize {
	Dirs.into_iter().filter(|D| !is_known(D)).filter(|D| folder_label(D, None).is_some()).count()
}

pub fn is_network(P: &Path) -> bool {

	let S = P.to_string_lossy();
	let B = S.as_bytes();
	if S.starts_with(r"\\?\UNC\") || (S.starts_with(r"\\") && !S.starts_with(r"\\?\")) {
		return true;
	}
	let Letter = match B {
		[L, b':', ..] => *L,
		[b'\\', b'\\', b'?', b'\\', L, b':', ..] => *L,
		_ => return false,
	};
	let Root = wide(format!("{}:\\", Letter as char));
	match unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(PCWSTR(Root.as_ptr())) } {
		4 => true,
		1 => crate::drives::waiting_mapping(Letter as char),
		_ => false,
	}

}

fn decode(Raw: &[u8]) -> String {
	decode_with_codepage(Raw, crate::encoding::legacy_ansi_codepage())
}

pub(crate) fn decode_with_codepage(Raw: &[u8], Codepage: u32) -> String {
	if Raw.starts_with(&[0xFF, 0xFE]) {
		let Units: Vec<u16> = Raw[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
		String::from_utf16_lossy(&Units)
	} else if Raw.starts_with(&[0xFE, 0xFF]) {
		let Units: Vec<u16> = Raw[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
		String::from_utf16_lossy(&Units)
	} else {
		crate::encoding::decode_ini_ansi(Raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(Raw), Codepage)
	}
}

fn resource_name(Ini: &str) -> Option<String> {

	let mut InSection = false;
	for Line in Ini.lines() {
		let Line = Line.trim();
		if Line.starts_with('[') {
			InSection = Line.eq_ignore_ascii_case("[.ShellClassInfo]");
			continue;
		}
		if !InSection {
			continue;
		}
		if let Some((K, V)) = Line.split_once('=') {
			if K.trim().eq_ignore_ascii_case("LocalizedResourceName") {
				let V = V.trim();
				return (!V.is_empty()).then(|| V.to_string());
			}
		}
	}
	None

}

fn resolve(Res: &str) -> Option<Arc<str>> {

	if !Res.starts_with('@') {
		return Some(Res.into());
	}
	if let Some(Hit) = by_resource().lock().ok()?.get(Res) {
		return Hit.clone();
	}
	let Got = unsafe {
		let Input = wide(expand_env(Res));
		let mut Out = vec![0u16; 512];
		SHLoadIndirectString(PCWSTR(Input.as_ptr()), &mut Out, None).ok().map(|_| from_wide(&Out)).filter(|S| !S.is_empty()).map(Arc::<str>::from)
	};
	if let Ok(mut c) = by_resource().lock() {
		c.insert(Res.to_string(), Got.clone());
	}
	Got

}

pub fn expand_env(S: &str) -> String {

	let mut Out = String::with_capacity(S.len() + 32);
	let mut Rest = S;
	while let Some(I) = Rest.find('%') {
		Out.push_str(&Rest[..I]);
		let After = &Rest[I + 1..];
		match After.find('%') {
			Some(J) => {
				let Name = &After[..J];
				match std::env::var(Name) {
					Ok(V) if !Name.is_empty() => Out.push_str(&V),
					_ => {
						Out.push('%');
						Out.push_str(Name);
						Out.push('%');
					}
				}
				Rest = &After[J + 1..];
			}
			None => {
				Out.push_str(&Rest[I..]);
				Rest = "";
			}
		}
	}
	Out.push_str(Rest);
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn chinese_ansi_alias_and_unicode_aliases_are_preserved() {

		let mut Gbk = b"[.ShellClassInfo]\r\nLocalizedResourceName=".to_vec();
		Gbk.extend_from_slice(&[0xD6, 0xD0, 0xCE, 0xC4]);
		assert_eq!(resource_name(&decode_with_codepage(&Gbk, 936)).as_deref(), Some("中文"));
		let Utf8 = "[.ShellClassInfo]\r\nLocalizedResourceName=中文";
		assert_eq!(resource_name(&decode_with_codepage(Utf8.as_bytes(), 936)).as_deref(), Some("中文"));
		let Utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain(Utf8.encode_utf16().flat_map(u16::to_le_bytes)).collect();
		assert_eq!(resource_name(&decode_with_codepage(&Utf16, 936)).as_deref(), Some("中文"));

	}

	#[test]
	fn parses_ini() {

		let Ini = "\r\n[.ShellClassInfo]\r\nLocalizedResourceName=@%SystemRoot%\\system32\\shell32.dll,-21813\r\n";
		assert_eq!(resource_name(Ini).as_deref(), Some("@%SystemRoot%\\system32\\shell32.dll,-21813"));
		assert_eq!(resource_name("[Other]\nLocalizedResourceName=x\n"), None);
		assert_eq!(resource_name("[.shellclassinfo]\nIconResource=a\nlocalizedresourcename = Klasörüm\n").as_deref(), Some("Klasörüm"));
		let Utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("[.ShellClassInfo]\nLocalizedResourceName=Ad\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
		assert_eq!(resource_name(&decode(&Utf16)).as_deref(), Some("Ad"));

	}

	#[test]
	fn folder_label_resolves_an_indirect_resource() {

		let Plain = std::env::temp_dir().join(format!("fw-loc-resource-{}", std::process::id()));
		std::fs::create_dir(&Plain).unwrap();
		let Labeled = Plain.join("labeled");
		std::fs::create_dir(&Labeled).unwrap();
		let Ini = "[.ShellClassInfo]\r\nLocalizedResourceName=@%SystemRoot%\\system32\\shell32.dll,-21813\r\n";
		std::fs::write(Labeled.join("desktop.ini"), Ini).unwrap();

		let Got = folder_label(&Labeled, Some(0x10u32 | 0x1u32));
		let Missing = folder_label(&Plain, None);
		std::fs::remove_dir_all(&Plain).unwrap();

		assert!(Got.as_deref().is_some_and(|s| !s.is_empty() && !s.starts_with('@')), "{Got:?}");
		assert_eq!(Missing, None);

	}

	#[test]
	fn network_paths() {

		assert!(is_network(Path::new(r"\\nas\paylaşım\klasör")));
		assert!(is_network(Path::new(r"\\?\UNC\nas\x")));
		assert!(!is_network(Path::new(r"C:\Users")));
		assert!(!is_network(Path::new(r"\\?\C:\Users")));

	}

	#[test]
	fn the_cache_only_call_never_reads_and_warm_fills_it() {

		let D = std::env::temp_dir().join(format!("fw-loc-warm-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		let Sub = D.join("salt");
		std::fs::create_dir_all(&Sub).unwrap();
		std::fs::write(Sub.join("desktop.ini"), "[.ShellClassInfo]\r\nLocalizedResourceName=Önbellek Adı\r\n").unwrap();
		let mut Perm = std::fs::metadata(&Sub).unwrap().permissions();
		Perm.set_readonly(true);
		std::fs::set_permissions(&Sub, Perm).unwrap();

		assert_eq!(label_if_known(&Sub), None);
		assert!(!is_known(&Sub), "the cache-only call must not fill the cache");
		assert_eq!(warm([Sub.clone(), D.clone()]), 1);
		assert!(is_known(&Sub) && is_known(&D));
		assert_eq!(label_if_known(&Sub).as_deref(), Some("Önbellek Adı"));
		assert_eq!(label_if_known(&D), None);
		assert_eq!(warm([Sub.clone()]), 0);

		let mut Perm = std::fs::metadata(&Sub).unwrap().permissions();
		Perm.set_readonly(false);
		let _ = std::fs::set_permissions(&Sub, Perm);
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn own_folder_with_plain_name() {

		let D = std::env::temp_dir().join(format!("fw-loc-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		std::fs::write(D.join("desktop.ini"), "[.ShellClassInfo]\r\nLocalizedResourceName=Özel Ad\r\n").unwrap();
		assert_eq!(folder_label(&D, Some(0x10u32)), None);
		let Sub = D.join("salt");
		std::fs::create_dir_all(&Sub).unwrap();
		std::fs::write(Sub.join("desktop.ini"), "[.ShellClassInfo]\r\nLocalizedResourceName=Özel Ad\r\n").unwrap();
		assert_eq!(folder_label(&Sub, Some(0x10u32 | 0x1u32)).as_deref(), Some("Özel Ad"));
		let _ = std::fs::remove_dir_all(&D);

	}
}
