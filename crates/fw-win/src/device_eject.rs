use windows::Win32::Devices::DeviceAndDriverInstallation::{
	CM_Get_Device_IDW, CM_Get_Parent, CM_Request_Device_EjectW, CR_SUCCESS, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, PNP_VETO_TYPE,
	SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA, SetupDiDestroyDeviceInfoList,
	SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{GUID_DEVINTERFACE_DISK, IOCTL_STORAGE_GET_DEVICE_NUMBER};
use windows::core::PCWSTR;

fn disk_number(Device: PCWSTR) -> Option<u32> {

	let mut Out = [0u32; 3];
	unsafe {
		let H = CreateFileW(Device, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
		let mut Got = 0u32;
		let IsOk = DeviceIoControl(H, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, 0, Some(Out.as_mut_ptr() as *mut _), 12, Some(&mut Got), None);
		let _ = CloseHandle(H);
		IsOk.ok()?;
	}
	(Out[0] == 7).then_some(Out[1])

}

fn disk_node(Letter: char) -> Option<u32> {

	let Volume = crate::wide::wide(format!(r"\\.\{}:", Letter.to_ascii_uppercase()));
	let Wanted = disk_number(PCWSTR(Volume.as_ptr()))?;
	let mut Found = None;
	unsafe {
		let Set = SetupDiGetClassDevsW(Some(&GUID_DEVINTERFACE_DISK), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE).ok()?;
		for Index in 0..256u32 {
			let mut Iface = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
			if SetupDiEnumDeviceInterfaces(Set, None, &GUID_DEVINTERFACE_DISK, Index, &mut Iface).is_err() {
				break;
			}
			let mut Need = 0u32;
			let _ = SetupDiGetDeviceInterfaceDetailW(Set, &Iface, None, 0, Some(&mut Need), None);
			if Need == 0 {
				continue;
			}
			let mut Buf = vec![0u64; Need as usize / 8 + 2];
			let Detail = Buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
			(*Detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
			let mut Info = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
			if SetupDiGetDeviceInterfaceDetailW(Set, &Iface, Some(Detail), Need, None, Some(&mut Info)).is_err() {
				continue;
			}
			let Path = PCWSTR(std::ptr::addr_of!((*Detail).DevicePath) as *const u16);
			if disk_number(Path) == Some(Wanted) {
				Found = Some(Info.DevInst);
				break;
			}
		}
		let _ = SetupDiDestroyDeviceInfoList(Set);
	}
	Found

}

fn parent_of(Node: u32) -> Option<u32> {

	let mut Parent = 0u32;
	(unsafe { CM_Get_Parent(&mut Parent, Node, 0) } == CR_SUCCESS).then_some(Parent)

}

fn id_of(Node: u32) -> String {

	let mut Buf = [0u16; 512];
	if unsafe { CM_Get_Device_IDW(Node, &mut Buf, 0) } == CR_SUCCESS { crate::wide::from_wide(&Buf) } else { String::new() }

}

pub fn veto_words(Kind: i32) -> &'static str {
	match Kind {
		2 => "a program still has it open, waiting to close",
		3 => "a program refused",
		4 => "a Windows service refused",
		5 => "files or folders on it are still open",
		6 => "a device on it refused",
		7 => "a driver refused",
		8 => "the device does not take this request",
		10 => "the device cannot be turned off",
		12 => "the rights to remove it are missing",
		13 => "it is already removed",
		_ => "Windows refused",
	}
}

pub fn describe(Letter: char) -> String {
	match disk_node(Letter) {
		None => format!("{Letter}: no single disk device found for it"),
		Some(Disk) => {
			let Parent = parent_of(Disk);
			format!("{Letter}: disk {} | its parent {}", id_of(Disk), Parent.map(id_of).unwrap_or_else(|| "(none)".into()))
		}
	}
}

pub fn eject(Letter: char) -> anyhow::Result<()> {

	let Disk = disk_node(Letter).ok_or_else(|| anyhow::anyhow!("{Letter}: its disk device was not found"))?;
	let mut Refused = None;
	for Node in [parent_of(Disk), Some(Disk)].into_iter().flatten() {
		let mut Kind = PNP_VETO_TYPE(0);
		let mut Name = [0u16; 260];
		let R = unsafe { CM_Request_Device_EjectW(Node, Some(&mut Kind), Some(&mut Name), 0) };
		if R == CR_SUCCESS && Kind.0 == 0 {
			log::info!("eject: {Letter}: Windows let {} go", id_of(Node));
			return Ok(());
		}
		let Who = crate::wide::from_wide(&Name);
		log::warn!("eject: {Letter}: {} was not let go: result {:#x}, {} ({}){}", id_of(Node), R.0, veto_words(Kind.0), Kind.0, if Who.is_empty() { String::new() } else { format!(": {Who}") });
		if Refused.is_none() && Kind.0 != 0 {
			Refused = Some((Kind.0, Who));
		}
		if matches!(Kind.0, 2..=7) {
			break;
		}
	}
	match Refused {
		Some((Kind, Who)) => anyhow::bail!("{}", refusal_text(Letter, Kind, &Who)),
		None => anyhow::bail!("{Letter}: Windows did not take the request"),
	}

}

pub fn refusal_text(Letter: char, Kind: i32, Who: &str) -> String {

	let DeviceId = Who.contains('\\') && (Who.contains('{') || Who.contains('#') || Who.contains('&'));
	if DeviceId {
		let Kind = if Who.to_ascii_uppercase().starts_with("STORAGE\\VOLUME") { 5 } else { Kind };
		return format!("{Letter}: {}", veto_words(Kind));
	}
	if Who.is_empty() { format!("{Letter}: {}", veto_words(Kind)) } else { format!("{Letter}: {}: {Who}", veto_words(Kind)) }

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_system_drives_disk_is_found_without_asking_for_anything() {

		let Letter = std::env::var("SystemDrive").ok().and_then(|S| S.chars().next()).unwrap_or('C');
		let Some(Disk) = disk_node(Letter) else {
			return;
		};
		assert!(!id_of(Disk).is_empty());
		assert!(parent_of(Disk).is_some());
		assert!(describe(Letter).contains("disk "));

	}

	#[test]
	fn a_letter_with_no_drive_has_no_disk() {

		let Free = ('D'..='Z').rev().find(|L| !std::path::Path::new(&format!("{L}:\\")).exists());
		if let Some(L) = Free {
			assert!(disk_node(L).is_none());
			assert!(eject(L).is_err(), "nothing is asked of a drive that is not there");
		}

	}

	#[test]
	fn a_refusal_names_a_program_but_never_a_device_id() {

		let Raw = r"STORAGE\Volume\{fb8cf67e-b194-11f1-be71-00a750820b21}#000000000C900000";
		assert_eq!(refusal_text('I', 6, Raw), "I: files or folders on it are still open");
		assert!(!refusal_text('I', 6, Raw).contains("STORAGE"));
		assert_eq!(refusal_text('I', 6, r"USB\VID_0BC2&PID_2038\MSFT30"), "I: a device on it refused");
		assert_eq!(refusal_text('I', 3, r"C:\tools\backup.exe"), r"I: a program refused: C:\tools\backup.exe");
		assert_eq!(refusal_text('I', 4, "Windows Search"), "I: a Windows service refused: Windows Search");
		assert_eq!(refusal_text('I', 5, ""), "I: files or folders on it are still open");

	}

	#[test]
	fn a_refusal_is_said_in_words() {

		assert_eq!(veto_words(5), "files or folders on it are still open");
		assert_eq!(veto_words(3), "a program refused");
		assert_eq!(veto_words(99), "Windows refused");

	}
}
