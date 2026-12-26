use crate::tray_wire::WireGuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemIcon {
	Volume,
	Network,
	Power,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OwnButtons {
	pub volume: bool,
	pub network: bool,
	pub power: bool,
}

pub const SECURITY_PROGRAM: &str = "SecurityHealthSystray.exe";

pub fn is_security_program(Owner: Owner<'_>, WindowsDir: &str) -> bool {

	let Named = |S: &str| S.replace('/', "\\").rsplit('\\').next().is_some_and(|F| F.trim().eq_ignore_ascii_case(SECURITY_PROGRAM));
	match Owner {
		Owner::Path(P) => below_dir(P, WindowsDir) && Named(P),
		Owner::Name(N) => Named(N),
		Owner::Unknown => false,
	}

}

impl OwnButtons {
	pub fn shows(self, Icon: SystemIcon) -> bool {
		match Icon {
			SystemIcon::Volume => self.volume,
			SystemIcon::Network => self.network,
			SystemIcon::Power => self.power,
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner<'a> {
	Path(&'a str),
	Name(&'a str),
	Unknown,
}

pub fn system_guid(Icon: SystemIcon) -> WireGuid {

	let Last = match Icon {
		SystemIcon::Volume => 0x73u32,
		SystemIcon::Network => 0x74,
		SystemIcon::Power => 0x75,
	};
	WireGuid::from_parts(0x7820_AE00 | Last, 0x23E3, 0x4229, [0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C])

}

pub fn system_icon_of(Guid: &WireGuid) -> Option<SystemIcon> {
	[SystemIcon::Volume, SystemIcon::Network, SystemIcon::Power].into_iter().find(|&I| system_guid(I) == *Guid)
}

pub fn below_dir(Path: &str, WindowsDir: &str) -> bool {

	let Norm = |S: &str| S.trim().replace('/', "\\").to_lowercase();
	let (P, d) = (Norm(Path), Norm(WindowsDir).trim_end_matches('\\').to_string());
	if d.is_empty() || P.split('\\').any(|Part| Part == "..") {
		return false;
	}
	P.strip_prefix(&d).is_some_and(|Rest| Rest.len() > 1 && Rest.starts_with('\\'))

}

pub fn is_windows_own(Owner: Owner<'_>, WindowsDir: &str) -> bool {
	match Owner {
		Owner::Path(P) => below_dir(P, WindowsDir),
		Owner::Name(N) => N.trim().eq_ignore_ascii_case("explorer.exe"),
		Owner::Unknown => false,
	}
}

pub fn duplicate_of(Owner: Owner<'_>, Guid: Option<&WireGuid>, WindowsDir: &str, Buttons: OwnButtons) -> Option<SystemIcon> {

	let Icon = system_icon_of(Guid?)?;
	(Buttons.shows(Icon) && is_windows_own(Owner, WindowsDir)).then_some(Icon)

}

pub fn needs_owner_check(Guid: Option<&WireGuid>) -> bool {
	Guid.is_some_and(|G| system_icon_of(G).is_some())
}

#[cfg(test)]
mod tests {
	use super::*;

	const BOTH: OwnButtons = OwnButtons { volume: true, network: true, power: false };

	fn other_guid() -> WireGuid {
		WireGuid::from_parts(0xBA82_E2DC, 0xF405, 0x47AD, [0xB0, 0x32, 0xCF, 0x0F, 0xAA, 0x0E, 0x39, 0x33])
	}

	#[test]
	fn the_three_guids_are_the_family_and_tell_themselves_apart() {

		let S = |I| system_guid(I).to_string();
		assert_eq!(S(SystemIcon::Volume), "{7820AE73-23E3-4229-82C1-E41CB67D5B9C}");
		assert_eq!(S(SystemIcon::Network), "{7820AE74-23E3-4229-82C1-E41CB67D5B9C}");
		assert_eq!(S(SystemIcon::Power), "{7820AE75-23E3-4229-82C1-E41CB67D5B9C}");
		for I in [SystemIcon::Volume, SystemIcon::Network, SystemIcon::Power] {
			assert_eq!(system_icon_of(&system_guid(I)), Some(I));
		}
		assert_eq!(system_icon_of(&other_guid()), None);
		assert_eq!(system_icon_of(&WireGuid::default()), None);
		assert_eq!(system_icon_of(&WireGuid::from_parts(0x7820_AE78, 0x23E3, 0x4229, [0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C])), None);

	}

	#[test]
	fn windows_security_is_told_by_its_own_program_below_the_windows_directory() {

		assert!(is_security_program(Owner::Path("C:\\Windows\\System32\\SecurityHealthSystray.exe"), "C:\\Windows"));
		assert!(is_security_program(Owner::Path("c:/windows/system32/securityhealthsystray.exe"), "C:\\Windows"));
		assert!(is_security_program(Owner::Name("SecurityHealthSystray.exe"), "C:\\Windows"));
		assert!(!is_security_program(Owner::Path("C:\\Tools\\SecurityHealthSystray.exe"), "C:\\Windows"), "a copy elsewhere is not Windows'");
		assert!(!is_security_program(Owner::Path("C:\\Windows\\explorer.exe"), "C:\\Windows"));
		assert!(!is_security_program(Owner::Name("SecurityHealthService.exe"), "C:\\Windows"));
		assert!(!is_security_program(Owner::Unknown, "C:\\Windows"));

	}

	#[test]
	fn windows_own_volume_and_network_icons_go_while_the_dock_has_the_buttons() {

		let Explorer = Owner::Path("C:\\Windows\\explorer.exe");
		assert_eq!(duplicate_of(Explorer, Some(&system_guid(SystemIcon::Volume)), "C:\\Windows", BOTH), Some(SystemIcon::Volume));
		assert_eq!(duplicate_of(Explorer, Some(&system_guid(SystemIcon::Network)), "C:\\Windows", BOTH), Some(SystemIcon::Network));
		assert_eq!(duplicate_of(Owner::Path("c:\\windows\\system32\\sndvolsso-host.exe"), Some(&system_guid(SystemIcon::Volume)), "C:\\Windows", BOTH), Some(SystemIcon::Volume));

	}

	#[test]
	fn only_while_the_dock_shows_that_button() {

		let Explorer = Owner::Path("C:\\Windows\\explorer.exe");
		let Vol = system_guid(SystemIcon::Volume);
		let Net = system_guid(SystemIcon::Network);
		let NoVolume = OwnButtons { volume: false, network: true, power: false };
		assert_eq!(duplicate_of(Explorer, Some(&Vol), "C:\\Windows", NoVolume), None, "no volume button: Windows' volume icon is the only one");
		assert_eq!(duplicate_of(Explorer, Some(&Net), "C:\\Windows", NoVolume), Some(SystemIcon::Network));
		assert_eq!(duplicate_of(Explorer, Some(&Vol), "C:\\Windows", OwnButtons::default()), None);
		assert_eq!(duplicate_of(Explorer, Some(&system_guid(SystemIcon::Power)), "C:\\Windows", BOTH), None);
		let WithPower = OwnButtons { power: true, ..BOTH };
		assert_eq!(duplicate_of(Explorer, Some(&system_guid(SystemIcon::Power)), "C:\\Windows", WithPower), Some(SystemIcon::Power));

	}

	#[test]
	fn a_third_partys_audio_or_network_icon_stays() {

		let Vol = system_guid(SystemIcon::Volume);
		assert_eq!(duplicate_of(Owner::Path("C:\\Program Files\\Realtek\\Audio\\RtkNGUI64.exe"), Some(&Vol), "C:\\Windows", BOTH), None, "a driver that copied the GUID is still not Windows");
		assert_eq!(duplicate_of(Owner::Path("C:\\Program Files\\Realtek\\Audio\\RtkNGUI64.exe"), None, "C:\\Windows", BOTH), None);
		assert_eq!(duplicate_of(Owner::Path("C:\\Windows\\explorer.exe"), Some(&other_guid()), "C:\\Windows", BOTH), None, "an Explorer icon with another identity (hardware, security) stays");
		assert_eq!(duplicate_of(Owner::Path("C:\\Windows\\explorer.exe"), None, "C:\\Windows", BOTH), None, "no GUID, no identity to name");
		assert_eq!(duplicate_of(Owner::Path("D:\\Tools\\explorer.exe"), Some(&Vol), "C:\\Windows", BOTH), None, "a program called explorer.exe elsewhere");
		assert_eq!(duplicate_of(Owner::Name("vpn.exe"), Some(&system_guid(SystemIcon::Network)), "C:\\Windows", BOTH), None);

	}

	#[test]
	fn an_owner_that_cannot_be_told_keeps_the_icon() {

		let Vol = system_guid(SystemIcon::Volume);
		assert_eq!(duplicate_of(Owner::Unknown, Some(&Vol), "C:\\Windows", BOTH), None);
		assert_eq!(duplicate_of(Owner::Name("EXPLORER.EXE"), Some(&Vol), "C:\\Windows", BOTH), Some(SystemIcon::Volume), "the file name alone: Explorer, any case");
		assert_eq!(duplicate_of(Owner::Name(""), Some(&Vol), "C:\\Windows", BOTH), None);

	}

	#[test]
	fn below_the_windows_directory_means_below_it() {

		assert!(below_dir("C:\\Windows\\explorer.exe", "C:\\Windows"));
		assert!(below_dir("c:/windows/System32/x.exe", "C:\\WINDOWS\\"));
		assert!(!below_dir("C:\\WindowsApps\\x.exe", "C:\\Windows"));
		assert!(!below_dir("C:\\Windows.old\\x.exe", "C:\\Windows"));
		assert!(!below_dir("C:\\Windows", "C:\\Windows"), "the directory itself is not a program in it");
		assert!(!below_dir("C:\\Windows\\..\\Evil\\x.exe", "C:\\Windows"));
		assert!(!below_dir("C:\\Windows\\x.exe", ""));
		assert!(!below_dir("", "C:\\Windows"));

	}

	#[test]
	fn only_the_indicators_are_worth_a_process_lookup() {

		assert!(needs_owner_check(Some(&system_guid(SystemIcon::Volume))));
		assert!(!needs_owner_check(Some(&other_guid())));
		assert!(!needs_owner_check(None));

	}

	#[test]
	fn the_rule_never_looks_at_text_or_pictures() {

		let Src = include_str!("own_icons.rs").split("#[cfg(test)]").next().unwrap_or("").to_string();
		let Code: String = Src.lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
		for Banned in ["tip", "image", "bitmap", "pixels"] {
			assert!(!Code.to_lowercase().contains(Banned), "the rule mentions {Banned}");
		}

	}
}
