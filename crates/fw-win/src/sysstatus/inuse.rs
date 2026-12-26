#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct InUse {
	pub microphone: Vec<String>,
	pub camera: Vec<String>,
}

impl InUse {
	pub fn any(&self) -> bool {
		!self.microphone.is_empty() || !self.camera.is_empty()
	}
}

pub fn app_name(Key: &str, Packaged: bool) -> String {

	if Packaged {
		let Family = Key.split('_').next().unwrap_or(Key);
		return Family.rsplit('.').next().unwrap_or(Family).to_string();
	}
	let File = Key.rsplit('#').next().unwrap_or(Key);
	let Stem = if File.len() > 4 && File.to_ascii_lowercase().ends_with(".exe") { &File[..File.len() - 4] } else { File };
	Stem.to_string()

}

pub fn is_in_use(Start: u64, Stop: u64) -> bool {
	Start != 0 && Stop == 0
}

fn key_file_name(Key: &str) -> String {
	Key.rsplit('#').next().unwrap_or(Key).to_lowercase()
}

fn running_file_names() -> std::collections::HashSet<String> {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	let mut Out = std::collections::HashSet::new();
	unsafe {
		let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Out };
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More {
			let N = E.szExeFile.iter().position(|&c| c == 0).unwrap_or(E.szExeFile.len());
			Out.insert(String::from_utf16_lossy(&E.szExeFile[..N]).to_lowercase());
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
	}
	Out

}

fn users_of(Capability: &str) -> Vec<String> {

	let Path = format!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{Capability}");
	let Ok(Root) = windows_registry::CURRENT_USER.open(&Path) else { return Vec::new() };
	let Using = |Key: &windows_registry::Key| is_in_use(Key.get_u64("LastUsedTimeStart").unwrap_or(0), Key.get_u64("LastUsedTimeStop").unwrap_or(1));
	let mut Out: Vec<String> = Vec::new();
	let mut Add = |Name: String| {
		if !Name.trim().is_empty() && !Out.contains(&Name) {
			Out.push(Name);
		}
	};
	let Ok(Names) = Root.keys() else { return Vec::new() };
	let mut Running: Option<std::collections::HashSet<String>> = None;
	for Name in Names {
		let Ok(Key) = Root.open(&Name) else { continue };
		if Name == "NonPackaged" {
			let Ok(Apps) = Key.keys() else { continue };
			for App in Apps {
				if Key.open(&App).is_ok_and(|K| Using(&K)) && Running.get_or_insert_with(running_file_names).contains(&key_file_name(&App)) {
					Add(app_name(&App, false));
				}
			}
		} else if Using(&Key) {
			Add(app_name(&Name, true));
		}
	}
	Out

}

pub fn read() -> InUse {
	InUse { microphone: users_of("microphone"), camera: users_of("webcam") }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_program_is_named_by_its_file_or_its_package() {

		assert_eq!(app_name(r"C:#Program Files#Google#Chrome#Application#chrome.exe", false), "chrome");
		assert_eq!(app_name("C:#Users#o#AppData#Local#Discord#app-1.0.9#Discord.EXE", false), "Discord");
		assert_eq!(app_name("tool", false), "tool");
		assert_eq!(app_name(".exe", false), ".exe");
		assert_eq!(app_name("Microsoft.WindowsCamera_8wekyb3d8bbwe", true), "WindowsCamera");
		assert_eq!(app_name("MSTeams_8wekyb3d8bbwe", true), "MSTeams");
		assert_eq!(app_name("5319275A.WhatsAppDesktop_cv1g1gvanyjgm", true), "WhatsAppDesktop");

	}

	#[test]
	fn a_classic_programs_key_gives_its_file_name() {

		assert_eq!(key_file_name(r"C:#Users#me#AppData#Local#Discord#app-1.0.9#Discord.exe"), "discord.exe");
		assert!(running_file_names().iter().any(|n| n.ends_with(".exe")), "this test's own process is listed");

	}

	#[test]
	fn in_use_is_begun_and_not_stopped() {

		assert!(is_in_use(133_000_000_000_000_000, 0));
		assert!(!is_in_use(133_000_000_000_000_000, 133_000_000_100_000_000));
		assert!(!is_in_use(0, 0), "never used");
		assert!(!InUse::default().any());
		assert!(InUse { microphone: vec!["chrome".into()], camera: Vec::new() }.any());

	}

	#[test]
	#[ignore = "reads the PC's own privacy records; run by hand"]
	fn what_this_pc_says() {

		let Now = read();
		println!("microphone {} camera {}", Now.microphone.len(), Now.camera.len());

	}
}
