use std::time::Duration;

pub const SETTINGS_FAMILY: &str = "windows.immersivecontrolpanel_cw5n1h2txyewy";

const NUDGES: [Duration; 3] = [Duration::from_millis(400), Duration::from_millis(1200), Duration::from_millis(3000)];

pub fn family_of_aumid(Aumid: &str) -> Option<&str> {

	let (Family, App) = Aumid.split_once('!')?;
	(!Family.is_empty() && !App.is_empty() && Family.contains('_')).then_some(Family)

}

pub fn family_of_link(Link: &str) -> Option<&'static str> {

	let Scheme = Link.split_once(':')?.0;
	Scheme.eq_ignore_ascii_case("ms-settings").then_some(SETTINGS_FAMILY)

}

pub fn after_launch(Family: &str) {

	if crate::shell_switch::explorer_is_shell() {
		return;
	}
	let Family = Family.to_string();
	let _ = std::thread::Builder::new().name("resume package".into()).spawn(move || {
		crate::shell::ensure_com();
		let mut Waited = Duration::ZERO;
		for At in NUDGES {
			std::thread::sleep(At.saturating_sub(Waited));
			Waited = At;
			let N = resume_family(&Family);
			log::debug!("plm: {Family} resumed ({N} package(s)) {} ms after its launch", At.as_millis());
		}
	});

}

pub fn resume_family(Family: &str) -> usize {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
	use windows::Win32::UI::Shell::{IPackageDebugSettings, PackageDebugSettings};
	let Ok(Settings) = (unsafe { CoCreateInstance::<_, IPackageDebugSettings>(&PackageDebugSettings, None, CLSCTX_INPROC_SERVER) }) else {
		return 0;
	};
	crate::dock::iconload::package_full_names(Family)
		.iter()
		.filter(|Full| {
			let W = crate::wide::wide(Full);
			unsafe { Settings.Resume(windows::core::PCWSTR(W.as_ptr())) }.is_ok()
		})
		.count()

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_store_apps_id_names_its_family_and_a_plain_programs_does_not() {

		assert_eq!(family_of_aumid("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"), Some(SETTINGS_FAMILY));
		assert_eq!(family_of_aumid("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe"));
		assert_eq!(family_of_aumid("Chrome"), None);
		assert_eq!(family_of_aumid(r"{6D809377-6AF0-444B-8957-A3773F02200E}\app.exe"), None);
		assert_eq!(family_of_aumid("!App"), None);

	}

	#[test]
	fn only_settings_links_are_known_to_start_suspended() {

		assert_eq!(family_of_link("ms-settings:"), Some(SETTINGS_FAMILY));
		assert_eq!(family_of_link("MS-Settings:dateandtime"), Some(SETTINGS_FAMILY));
		assert_eq!(family_of_link("ms-photos:viewer"), None);
		assert_eq!(family_of_link(r"C:\Windows\notepad.exe"), None);
		assert_eq!(family_of_link("https://example.com"), None);

	}
}
