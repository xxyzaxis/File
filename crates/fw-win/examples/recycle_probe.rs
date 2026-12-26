use fw_core::recycle_bin::BinSettingsStore;
use windows_registry::CURRENT_USER;

fn main() {

	fw_win::shell::ensure_com();
	match fw_win::recycle::attribute_survey() {
		Ok((Items, Folder, FolderStream, FsDir, Disagree)) => {
			println!("bin items: {Items}");
			println!("  shell says folder: {Folder}; folder and stream: {FolderStream}; file system says directory: {FsDir}; shell folder but file-system file: {Disagree}");
		}
		Err(E) => println!("bin survey failed: {E:#}"),
	}
	match fw_win::recycle::list() {
		Ok(V) => {
			let Dirs = V.iter().filter(|I| I.is_dir).count();
			println!("list(): {} items, {} drawn as folders, {} as files", V.len(), Dirs, V.len() - Dirs);
		}
		Err(E) => println!("list failed: {E:#}"),
	}
	match fw_win::recycle_settings::SystemBinSettings.read() {
		Ok(S) => {
			let Custom = S.volumes.iter().filter(|V| V.max_mb.is_some()).count();
			let Nuke = S.volumes.iter().filter(|V| V.remove_immediately).count();
			println!("settings: {} drives, {Custom} with a custom size, {Nuke} remove-immediately, confirmation {}, fixed by policy {}", S.volumes.len(), S.confirm_delete, S.confirm_locked);
		}
		Err(E) => println!("settings failed: {E:#}"),
	}
	let Raw = CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Explorer").ok().and_then(|K| K.get_value("ShellState").ok());
	match Raw {
		Some(V) => {
			let B = V.to_vec();
			println!("ShellState: {} bytes; fNoConfirmRecycle bit {}", B.len(), B.get(4).map(|x| x & 0x04 != 0).map_or("unknown".to_string(), |x| x.to_string()));
		}
		None => println!("ShellState: not present"),
	}

}
