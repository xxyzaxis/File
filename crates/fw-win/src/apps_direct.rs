use std::path::{Path, PathBuf};

pub fn is_shortcut_named(FileName: &std::ffi::OsStr, AppName: &str) -> bool {

	let F = FileName.to_string_lossy();
	match F.rsplit_once('.') {
		Some((Stem, Ext)) => Ext.eq_ignore_ascii_case("lnk") && Stem.to_lowercase() == AppName.trim().to_lowercase(),
		None => false,
	}

}

pub fn find_shortcut_in(Roots: &[PathBuf], AppName: &str, Confirm: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {

	fn walk(Dir: &Path, Depth: u32, AppName: &str, Confirm: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {

		let Rd = std::fs::read_dir(Dir).ok()?;
		let mut Subdirs = Vec::new();
		for E in Rd.flatten() {
			let P = E.path();
			match E.file_type() {
				Ok(T) if T.is_file() && is_shortcut_named(&E.file_name(), AppName) && Confirm(&P) => return Some(P),
				Ok(T) if T.is_dir() && Depth > 0 => Subdirs.push(P),
				_ => {}
			}
		}
		Subdirs.into_iter().find_map(|D| walk(&D, Depth - 1, AppName, Confirm))

	}
	Roots.iter().find_map(|R| walk(R, 3u32, AppName, Confirm))

}

pub fn start_menu_roots() -> Vec<PathBuf> {
	["ProgramData", "APPDATA"].iter().filter_map(std::env::var_os).map(|D| PathBuf::from(D).join(r"Microsoft\Windows\Start Menu\Programs")).filter(|P| P.is_dir()).collect()
}

pub fn same_target(A: &Path, B: &Path) -> bool {

	let Norm = |P: &Path| P.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
	!A.as_os_str().is_empty() && Norm(A) == Norm(B)

}

pub fn find_shortcut(AppName: &str, Target: &Path) -> Option<PathBuf> {
	find_shortcut_in(&start_menu_roots(), AppName, &|Lnk| crate::shortcut::resolve(Lnk).is_ok_and(|Info| same_target(&Info.target, Target)))
}

pub fn arguments_of(Parsing: &str) -> Option<String> {

	use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
	use windows::Win32::UI::Shell::PropertiesSystem::{GPS_DEFAULT, IPropertyStore, PSGetPropertyKeyFromName, SHGetPropertyStoreFromParsingName};
	use windows::core::{PCWSTR, w};
	crate::shell::ensure_com();
	let path = crate::wide::wide(Parsing);
	unsafe {
		let Store: IPropertyStore = SHGetPropertyStoreFromParsingName(PCWSTR(path.as_ptr()), None, GPS_DEFAULT).ok()?;
		let mut Key = Default::default();
		PSGetPropertyKeyFromName(w!("System.Link.Arguments"), &mut Key).ok()?;
		let V = Store.GetValue(&Key).ok()?;
		let S = PropVariantToStringAlloc(&V).ok()?;
		let Out = S.to_string().ok();
		windows::Win32::System::Com::CoTaskMemFree(Some(S.0 as *const _));
		Out.filter(|A| !A.trim().is_empty())
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::ffi::OsStr;

	#[test]
	fn a_shortcut_is_the_one_the_entry_names() {

		assert!(is_shortcut_named(OsStr::new("Notepad++.lnk"), "Notepad++"));
		assert!(is_shortcut_named(OsStr::new("NOTEPAD++.LNK"), "notepad++"));
		assert!(is_shortcut_named(OsStr::new("IDLE (Python 3.12 64-bit).lnk"), " IDLE (Python 3.12 64-bit) "));
		assert!(!is_shortcut_named(OsStr::new("Notepad++.url"), "Notepad++"));
		assert!(!is_shortcut_named(OsStr::new("Notepad++ Help.lnk"), "Notepad++"));
		assert!(!is_shortcut_named(OsStr::new("Notepad++"), "Notepad++"));

	}

	#[test]
	fn the_same_program_by_two_spellings_is_one_target() {

		assert!(same_target(Path::new(r"C:\Program Files\X\x.exe"), Path::new(r"c:/program files/x/X.EXE")));
		assert!(!same_target(Path::new(r"C:\a\x.exe"), Path::new(r"C:\b\x.exe")));
		assert!(!same_target(Path::new(""), Path::new("")), "an empty target confirms nothing");

	}

	fn scratch(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-appdirect-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn the_shortcut_is_found_by_name_below_a_vendor_folder_and_confirmed_by_its_target() {

		let Root = scratch("find");
		std::fs::create_dir_all(Root.join("Vendor/Tools")).unwrap();
		std::fs::write(Root.join("Vendor/Tools/Tool.lnk"), b"x").unwrap();
		std::fs::write(Root.join("Vendor/Tool.lnk"), b"y").unwrap();
		std::fs::write(Root.join("Other.lnk"), b"z").unwrap();
		let Wanted = Root.join("Vendor/Tool.lnk");
		let Confirm = |P: &Path| std::fs::read(P).map(|B| B == b"y").unwrap_or(false);
		assert_eq!(find_shortcut_in(std::slice::from_ref(&Root), "Tool", &Confirm), Some(Wanted));
		assert_eq!(find_shortcut_in(std::slice::from_ref(&Root), "Tool", &|_| false), None);
		assert_eq!(find_shortcut_in(std::slice::from_ref(&Root), "Nothing", &|_| true), None);
		assert_eq!(find_shortcut_in(&[Root.join("missing"), Root.clone()], "Other", &|_| true), Some(Root.join("Other.lnk")));
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn folders_deeper_than_the_limit_are_not_searched() {

		let Root = scratch("deep");
		std::fs::create_dir_all(Root.join("a/b/c/d")).unwrap();
		std::fs::write(Root.join("a/b/c/d/Deep.lnk"), b"x").unwrap();
		assert_eq!(find_shortcut_in(std::slice::from_ref(&Root), "Deep", &|_| true), None);
		std::fs::write(Root.join("a/b/c/Near.lnk"), b"x").unwrap();
		assert!(find_shortcut_in(std::slice::from_ref(&Root), "Near", &|_| true).is_some());
		let _ = std::fs::remove_dir_all(&Root);

	}
}
