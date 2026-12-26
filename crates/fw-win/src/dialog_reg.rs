use windows_registry::CURRENT_USER;

pub const CLASSES: &str = r"Software\Classes";
pub const DLL_NAME: &str = "foldwick_dialog.dll";
const CLSIDS: [&str; 2] = ["{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}", "{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}"];

fn server_key(ClassesRoot: &str, Clsid: &str) -> String {
	format!(r"{ClassesRoot}\CLSID\{Clsid}\InprocServer32")
}

fn registered(ClassesRoot: &str, Clsid: &str) -> Option<String> {
	CURRENT_USER.open(server_key(ClassesRoot, Clsid)).and_then(|K| K.get_string("")).ok()
}

fn ours(Path: &str) -> bool {
	Path.to_lowercase().ends_with(DLL_NAME)
}

pub fn enable(Dll: &str, ClassesRoot: &str) -> anyhow::Result<()> {

	anyhow::ensure!(std::path::Path::new(Dll).exists(), "{Dll} not found");
	for c in CLSIDS {
		let K = CURRENT_USER.create(server_key(ClassesRoot, c))?;
		K.set_string("", Dll)?;
		K.set_string("ThreadingModel", "Apartment")?;
	}
	Ok(())

}

pub fn disable(ClassesRoot: &str) -> anyhow::Result<()> {

	for c in CLSIDS {
		if registered(ClassesRoot, c).is_some_and(|P| ours(&P)) {
			let _ = CURRENT_USER.remove_tree(format!(r"{ClassesRoot}\CLSID\{c}"));
		}
	}
	Ok(())

}

pub fn registered_paths(ClassesRoot: &str) -> Vec<String> {
	CLSIDS.iter().filter_map(|c| registered(ClassesRoot, c)).collect()
}

pub fn any_ours(ClassesRoot: &str) -> bool {
	CLSIDS.iter().any(|c| registered(ClassesRoot, c).is_some_and(|P| ours(&P)))
}

pub fn drop_dangling(ClassesRoot: &str) -> bool {

	let Dangling = CLSIDS.iter().any(|c| registered(ClassesRoot, c).is_some_and(|P| ours(&P) && !std::path::Path::new(&P).exists()));
	Dangling && disable(ClassesRoot).is_ok()

}

pub fn is_enabled(ClassesRoot: &str) -> bool {
	CLSIDS.iter().all(|c| registered(ClassesRoot, c).is_some_and(|P| ours(&P)))
}

pub fn point_to(Dll: &str, ClassesRoot: &str) -> bool {

	let Differs = CLSIDS.iter().any(|c| registered(ClassesRoot, c).is_none_or(|P| !P.eq_ignore_ascii_case(Dll)));
	is_enabled(ClassesRoot) && Differs && enable(Dll, ClassesRoot).is_ok()

}

pub fn heal(Dll: &str, ClassesRoot: &str) -> bool {

	let Stale = CLSIDS.iter().any(|c| registered(ClassesRoot, c).is_some_and(|P| ours(&P) && !P.eq_ignore_ascii_case(Dll) && !std::path::Path::new(&P).exists()));
	Stale && std::path::Path::new(Dll).exists() && enable(Dll, ClassesRoot).is_ok()

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn enable_disable_heal_in_scratch_key() {

		let Root = format!(r"Software\foldwick-dlg-test-{}\Classes", std::process::id());
		let Dir = std::env::temp_dir().join(format!("fw-dlg-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Dll = Dir.join(DLL_NAME);
		std::fs::write(&Dll, b"x").unwrap();
		let Dll = Dll.to_string_lossy().into_owned();
		assert!(!is_enabled(&Root));
		enable(&Dll, &Root).unwrap();
		assert!(is_enabled(&Root));
		assert_eq!(CURRENT_USER.open(server_key(&Root, CLSIDS[1])).unwrap().get_string("ThreadingModel").unwrap(), "Apartment");
		let Moved = Dir.join("yeni").join(DLL_NAME);
		std::fs::create_dir_all(Moved.parent().unwrap()).unwrap();
		std::fs::rename(&Dll, &Moved).unwrap();
		let Moved = Moved.to_string_lossy().into_owned();
		assert!(heal(&Moved, &Root));
		assert_eq!(registered(&Root, CLSIDS[0]).as_deref(), Some(Moved.as_str()));
		assert!(!heal(&Moved, &Root));
		assert!(!drop_dangling(&Root));
		std::fs::remove_file(&Moved).unwrap();
		assert!(drop_dangling(&Root));
		assert!(!any_ours(&Root) && registered_paths(&Root).is_empty());
		std::fs::write(&Moved, b"x").unwrap();
		enable(&Moved, &Root).unwrap();
		disable(&Root).unwrap();
		assert!(!is_enabled(&Root));
		let K = CURRENT_USER.create(server_key(&Root, CLSIDS[0])).unwrap();
		K.set_string("", r"C:\Other\dialog.dll").unwrap();
		disable(&Root).unwrap();
		assert!(registered(&Root, CLSIDS[0]).is_some());
		let _ = CURRENT_USER.remove_tree(format!(r"Software\foldwick-dlg-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
