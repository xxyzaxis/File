use std::sync::OnceLock;

unsafe extern "system" {
	fn GetCurrentPackageFullName(len: *mut u32, name: *mut u16) -> i32;
}

pub fn full_name() -> Option<String> {

	let mut Len = 0u32;
	if unsafe { GetCurrentPackageFullName(&mut Len, std::ptr::null_mut()) } != 122 || Len == 0 || Len > 1024 {
		return None;
	}
	let mut Buf = vec![0u16; Len as usize];
	if unsafe { GetCurrentPackageFullName(&mut Len, Buf.as_mut_ptr()) } != 0 {
		return None;
	}
	Some(String::from_utf16_lossy(&Buf[..Len.saturating_sub(1) as usize]))

}

pub fn store_update_available() -> anyhow::Result<bool> {

	let Store = windows::Services::Store::StoreContext::GetDefault()?;
	let Updates = Store.GetAppAndOptionalStorePackageUpdatesAsync()?.join()?;
	Ok(Updates.Size()? > 0)

}

pub fn launch_path(Exe: &std::path::Path) -> std::path::PathBuf {

	if is_packaged() {
		if let Some(Launcher) = store_launcher() {
			return Launcher;
		}
		if let Some(Alias) = local_app_data().map(|D| D.join("Microsoft").join("WindowsApps").join("foldwick.exe"))
			&& Alias.exists()
		{
			return Alias;
		}
	}
	Exe.to_path_buf()

}

fn local_app_data() -> Option<std::path::PathBuf> {
	std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
}

pub const STORE_LAUNCHER: &str = "foldwick-open.exe";

pub fn store_launcher() -> Option<std::path::PathBuf> {

	static COPY: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
	COPY.get_or_init(|| {
		if !is_packaged() {
			return None;
		}
		let Src = std::env::current_exe().ok()?.with_file_name(STORE_LAUNCHER);
		let Dir = local_app_data()?.join("foldwick").join("store");
		let Dst = Dir.join(STORE_LAUNCHER);
		let Fresh = std::fs::read(&Src).ok()?;
		if std::fs::read(&Dst).ok().as_deref() != Some(Fresh.as_slice()) {
			let _ = std::fs::create_dir_all(&Dir);
			if let Err(e) = std::fs::write(&Dst, &Fresh) {
				log::warn!("store launcher: not copied to {}: {e}", Dst.display());
			}
		}
		Dst.exists().then_some(Dst)
	})
	.clone()

}

pub fn sync_uninstall_check(Needed: bool) {

	if !is_packaged() {
		return;
	}
	let Ok(Run) = windows_registry::CURRENT_USER.create(r"Software\Microsoft\Windows\CurrentVersion\Run") else { return };
	match store_launcher().filter(|_| Needed) {
		Some(Launcher) => {
			let Command = format!("\"{}\" --uninstall-check", Launcher.display());
			if Run.get_string("foldwick uninstall check").ok().as_deref() != Some(Command.as_str()) {
				let _ = Run.set_string("foldwick uninstall check", &Command);
			}
		}
		None => {
			let _ = Run.remove_value("foldwick uninstall check");
		}
	}

}

pub fn is_packaged() -> bool {

	static PACKAGED: OnceLock<bool> = OnceLock::new();
	*PACKAGED.get_or_init(|| full_name().is_some())

}

#[cfg(test)]
mod tests {
	#[test]
	fn a_test_run_is_not_packaged() {

		assert_eq!(super::full_name(), None);
		assert!(!super::is_packaged());

	}
}
