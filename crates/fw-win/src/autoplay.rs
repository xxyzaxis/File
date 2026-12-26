#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
	Nothing,
	OpenDrive,
}

pub fn decide(Disabled: Option<u32>, Choice: Option<&str>) -> Arrival {

	if Disabled == Some(1) {
		return Arrival::Nothing;
	}
	match Choice {
		Some(C) if C.eq_ignore_ascii_case("MSTakeNoAction") => Arrival::Nothing,
		_ => Arrival::OpenDrive,
	}

}

pub fn on_removable_arrival() -> Arrival {

	const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers";
	let Disabled = windows_registry::CURRENT_USER.open(KEY).ok().and_then(|K| K.get_u32("DisableAutoplay").ok());
	let Choice = windows_registry::CURRENT_USER
		.open(format!(r"{KEY}\UserChosenExecuteHandlers"))
		.ok()
		.and_then(|K| K.get_string("StorageOnArrival").ok());
	decide(Disabled, Choice.as_deref())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_users_autoplay_choice_is_followed() {

		assert_eq!(decide(Some(1), None), Arrival::Nothing, "AutoPlay off");
		assert_eq!(decide(Some(1), Some("MSOpenFolder")), Arrival::Nothing, "off wins over a choice");
		assert_eq!(decide(Some(0), Some("MSTakeNoAction")), Arrival::Nothing);
		assert_eq!(decide(Some(0), Some("mstakenoaction")), Arrival::Nothing);
		assert_eq!(decide(Some(0), Some("MSOpenFolder")), Arrival::OpenDrive);
		assert_eq!(decide(None, None), Arrival::OpenDrive, "ask every time: the drive is opened");
		assert_eq!(decide(Some(0), Some("SomeVendorImport")), Arrival::OpenDrive);

	}
}
