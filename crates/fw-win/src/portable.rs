use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub fn data_dir_for(Exe: &Path, IsFile: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {

	let Current = Exe.parent()?;
	if !Current.file_name()?.to_string_lossy().eq_ignore_ascii_case("current") {
		return None;
	}
	let Root = Current.parent()?;
	IsFile(&Root.join(".portable")).then(|| Root.join("data"))

}

const COPY_AT_MOST: u64 = 20 << 20;

fn first_fill(From: &Path, To: &Path) {

	if std::fs::create_dir_all(To).is_err() {
		return;
	}
	let Ok(Rd) = std::fs::read_dir(From) else { return };
	for e in Rd.flatten() {
		let Ok(Meta) = e.metadata() else { continue };
		if Meta.is_file() && Meta.len() <= COPY_AT_MOST && !To.join(e.file_name()).exists() {
			let _ = std::fs::copy(e.path(), To.join(e.file_name()));
		}
	}

}

fn newest_sibling_data(Root: &Path) -> Option<PathBuf> {

	let Parent = Root.parent()?;
	let Own = std::fs::canonicalize(Root.join("data")).ok();
	let mut Best: Option<(std::time::SystemTime, PathBuf)> = None;
	for e in std::fs::read_dir(Parent).ok()?.flatten() {
		let Data = e.path().join("data");
		if e.path() == Root || !e.path().join(".portable").is_file() {
			continue;
		}
		if Own.is_some() && std::fs::canonicalize(&Data).ok() == Own {
			continue;
		}
		let Ok(T) = std::fs::metadata(Data.join("settings.toml")).and_then(|M| M.modified()) else { continue };
		if Best.as_ref().is_none_or(|(B, _)| T > *B) {
			Best = Some((T, Data));
		}
	}
	Best.map(|(_, D)| D)

}

fn fill_new(Root: &Path, Dir: &Path) {
	if let Some(Prev) = newest_sibling_data(Root) {
		log::info!("portable: settings taken from {}", Prev.display());
		first_fill(&Prev, Dir);
	} else if let Some(Old) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("foldwick")) {
		first_fill(&Old, Dir);
		strip_inherited(&Dir.join("settings.toml"));
	}
}

const NOT_INHERITED: &[&str] = &["session_tabs", "session_panes", "session_active", "window", "dock_enabled"];

fn strip_inherited(Settings: &Path) {

	let Ok(Text) = std::fs::read_to_string(Settings) else { return };
	let Ok(mut Table) = Text.parse::<toml::Table>() else { return };
	let mut Any = false;
	for Key in NOT_INHERITED {
		Any |= Table.remove(*Key).is_some();
	}
	if Any && let Ok(Out) = toml::to_string(&Table) {
		let _ = std::fs::write(Settings, Out);
	}

}

pub fn data_dir() -> Option<PathBuf> {

	static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
	DIR.get_or_init(|| {
		let Exe = std::env::current_exe().ok()?;
		let Dir = data_dir_for(&Exe, &|P| P.is_file())?;
		if !Dir.join("settings.toml").exists() {
			if let Some(Root) = Dir.parent() {
				fill_new(Root, &Dir);
			}
			let _ = std::fs::create_dir_all(&Dir);
		}
		Some(Dir)
	})
	.clone()

}

pub fn launcher() -> Option<PathBuf> {

	data_dir()?;
	let Exe = std::env::current_exe().ok()?;
	let Stub = Exe.parent()?.parent()?.join(Exe.file_name()?);
	Stub.is_file().then_some(Stub)

}

pub fn mark_window(Hwnd: isize, AppId: &str) {

	let Some(Stub) = launcher() else { return };
	let Ok(Exe) = std::env::current_exe() else { return };
	use windows::Win32::Foundation::HWND;
	use windows::Win32::Storage::EnhancedStorage::{
		PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand, PKEY_AppUserModel_RelaunchDisplayNameResource,
		PKEY_AppUserModel_RelaunchIconResource,
	};
	use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
	use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
	let Command = format!("\"{}\"", Stub.display());
	let Icon = format!("{},0", Exe.display());
	let Set = || -> windows::core::Result<()> {
		let Store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(HWND(Hwnd as *mut _))? };
		unsafe {
			Store.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(AppId))?;
			Store.SetValue(&PKEY_AppUserModel_RelaunchCommand, &PROPVARIANT::from(Command.as_str()))?;
			Store.SetValue(&PKEY_AppUserModel_RelaunchDisplayNameResource, &PROPVARIANT::from("foldwick"))?;
			Store.SetValue(&PKEY_AppUserModel_RelaunchIconResource, &PROPVARIANT::from(Icon.as_str()))?;
			Store.Commit()
		}
	};
	if let Err(e) = Set() {
		log::warn!("portable: the window's relaunch command could not be set: {e}");
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_a_copy_in_a_portable_folder_has_a_data_folder_of_its_own() {

		let Marker = |Root: &'static str| move |P: &Path| P == Path::new(Root).join(".portable");
		let Exe = Path::new(r"E:\Tools\foldwick\current\foldwick.exe");
		assert_eq!(data_dir_for(Exe, &Marker(r"E:\Tools\foldwick")), Some(PathBuf::from(r"E:\Tools\foldwick\data")));
		assert_eq!(data_dir_for(Exe, &|_| false), None, "an installed copy has no .portable beside current");
		assert_eq!(data_dir_for(Path::new(r"E:\build\foldwick.exe"), &|_| true), None, "a build is not in current");

	}

	#[test]
	fn a_copy_of_the_installed_settings_leaves_its_tabs_and_window_out() {

		let Dir = std::env::temp_dir().join(format!("fw-portable-strip-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("settings.toml");
		std::fs::write(&F, "theme = \"dark\"\nsession_tabs = [\"C:\\\\work\"]\nsession_active = 0\ndock_enabled = true\nwindow = [1.0, 2.0, 3.0, 4.0, 0.0]\n\n[[session_panes]]\ntab = 0\n").unwrap();
		strip_inherited(&F);
		let T: toml::Table = std::fs::read_to_string(&F).unwrap().parse().unwrap();
		assert_eq!(T.keys().collect::<Vec<_>>(), ["theme"]);
		std::fs::write(&F, "not = = toml").unwrap();
		strip_inherited(&F);
		assert_eq!(std::fs::read_to_string(&F).unwrap(), "not = = toml");
		let _ = std::fs::remove_dir_all(Dir);

	}

	#[test]
	fn the_first_fill_copies_the_files_and_leaves_the_folders() {

		let Base = std::env::temp_dir().join(format!("fw-portable-{}", std::process::id()));
		let (From, To) = (Base.join("appdata"), Base.join("data"));
		std::fs::create_dir_all(From.join("index")).unwrap();
		std::fs::write(From.join("settings.toml"), b"theme = \"dark\"").unwrap();
		std::fs::write(From.join("index").join("c.idx"), b"big").unwrap();
		first_fill(&From, &To);
		assert_eq!(std::fs::read(To.join("settings.toml")).unwrap(), b"theme = \"dark\"");
		assert!(!To.join("index").exists());
		assert!(From.join("settings.toml").exists(), "nothing leaves AppData");
		let _ = std::fs::remove_dir_all(Base);

	}

	#[test]
	fn a_new_scoop_version_takes_the_previous_versions_settings() {

		let Apps = std::env::temp_dir().join(format!("fw-scoop-{}", std::process::id()));
		let Version = |V: &str, Settings: Option<&str>| {
			let Root = Apps.join(V);
			std::fs::create_dir_all(Root.join("current")).unwrap();
			std::fs::write(Root.join(".portable"), b"").unwrap();
			if let Some(T) = Settings {
				std::fs::create_dir_all(Root.join("data")).unwrap();
				std::fs::write(Root.join("data").join("settings.toml"), T).unwrap();
			}
			Root
		};
		Version("1.0.2", Some("theme = \"light\""));
		std::thread::sleep(std::time::Duration::from_millis(30));
		Version("1.0.3", Some("theme = \"dark\""));
		std::fs::create_dir_all(Apps.join("1.0.3").join("data").join("index")).unwrap();
		let New = Version("1.0.4", None);
		std::fs::create_dir_all(Apps.join("other").join("data")).unwrap();
		assert_eq!(newest_sibling_data(&New), Some(Apps.join("1.0.3").join("data")));
		fill_new(&New, &New.join("data"));
		assert_eq!(std::fs::read(New.join("data").join("settings.toml")).unwrap(), b"theme = \"dark\"");
		assert!(!New.join("data").join("index").exists(), "files only");
		let _ = std::fs::remove_dir_all(Apps);

	}
}
