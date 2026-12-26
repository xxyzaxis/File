use windows::Win32::Devices::DeviceAndDriverInstallation::{
	CM_DEVNODE_STATUS_FLAGS, CM_Get_DevNode_Status, CM_PROB, CM_PROB_DISABLED, CR_SUCCESS, DICS_FLAG_GLOBAL, DIGCF_PRESENT, DIREG_DRV, GUID_DEVCLASS_NET,
	HDEVINFO, SP_DEVINFO_DATA, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiOpenDevRegKey,
};
use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegGetValueW};
use windows::core::{PCWSTR, w};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
	pub name: String,
	pub enabled: bool,
}

pub fn is_wired_card(IfType: Option<u32>, Characteristics: Option<u32>) -> bool {
	IfType == Some(6u32) && Characteristics.is_some_and(|C| C & 0x4u32 != 0)
}

struct DevInfo(HDEVINFO);
impl Drop for DevInfo {
	fn drop(&mut self) {
		unsafe {
			let _ = SetupDiDestroyDeviceInfoList(self.0);
		}
	}
}

fn wide(S: &str) -> Vec<u16> {
	S.encode_utf16().chain(std::iter::once(0)).collect()
}

fn reg_dword(Key: HKEY, Sub: PCWSTR, Name: &str) -> Option<u32> {

	let Name = wide(Name);
	let mut v = 0u32;
	let mut Len = size_of::<u32>() as u32;
	unsafe { RegGetValueW(Key, Sub, PCWSTR(Name.as_ptr()), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut Len)) }.is_ok().then_some(v)

}

fn reg_string(Key: HKEY, Sub: PCWSTR, Name: &str) -> Option<String> {

	let Name = wide(Name);
	let mut Buf = [0u16; 512];
	let mut Len = (Buf.len() * 2) as u32;
	unsafe { RegGetValueW(Key, Sub, PCWSTR(Name.as_ptr()), RRF_RT_REG_SZ, None, Some(Buf.as_mut_ptr().cast()), Some(&mut Len)) }.ok().ok()?;
	let N = (Len as usize / 2).saturating_sub(1).min(Buf.len());
	let S = String::from_utf16_lossy(&Buf[..N]);
	(!S.is_empty()).then_some(S)

}

pub fn adapters() -> Vec<Adapter> {

	let mut Out = Vec::new();
	unsafe {
		let Ok(Set) = SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_NET), PCWSTR::null(), None, DIGCF_PRESENT) else { return Out };
		let Set = DevInfo(Set);
		for Index in 0.. {
			let mut Dev = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
			if SetupDiEnumDeviceInfo(Set.0, Index, &mut Dev).is_err() {
				break;
			}
			let Ok(Key) = SetupDiOpenDevRegKey(Set.0, &Dev, DICS_FLAG_GLOBAL.0, 0, DIREG_DRV, KEY_READ.0) else { continue };
			let IfType = reg_dword(Key, PCWSTR::null(), "*IfType");
			let Chars = reg_dword(Key, PCWSTR::null(), "Characteristics");
			let Id = reg_string(Key, PCWSTR::null(), "NetCfgInstanceId");
			let _ = RegCloseKey(Key);
			let Some(Id) = Id.filter(|_| is_wired_card(IfType, Chars)) else { continue };
			let Conn = wide(&format!(r"SYSTEM\CurrentControlSet\Control\Network\{{4D36E972-E325-11CE-BFC1-08002BE10318}}\{Id}\Connection"));
			let Some(Name) = reg_string(HKEY_LOCAL_MACHINE, PCWSTR(Conn.as_ptr()), "Name") else { continue };
			let (mut Status, mut Problem) = (CM_DEVNODE_STATUS_FLAGS::default(), CM_PROB::default());
			let Disabled = CM_Get_DevNode_Status(&mut Status, &mut Problem, Dev.DevInst, 0) == CR_SUCCESS && Problem == CM_PROB_DISABLED;
			Out.push(Adapter { name: Name, enabled: !Disabled });
		}
	}
	Out.sort_by(|a, B| a.name.cmp(&B.name));
	Out

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
	Done,
	Declined,
	Failed,
}

pub fn netsh_args(Name: &str, On: bool) -> String {

	let Name: String = Name.chars().filter(|C| *C != '"').collect();
	format!("interface set interface name=\"{Name}\" admin={}", if On { "enabled" } else { "disabled" })

}

pub fn set_enabled(Name: &str, On: bool) -> Outcome {

	use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
	use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
	use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
	use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
	let Args = wide(&netsh_args(Name, On));
	let mut Dir = [0u16; 260];
	let N = unsafe { windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut Dir)) } as usize;
	if N == 0 || N > Dir.len() {
		return Outcome::Failed;
	}
	let Netsh = wide(&format!(r"{}\netsh.exe", String::from_utf16_lossy(&Dir[..N])));
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: SEE_MASK_NOCLOSEPROCESS,
		lpVerb: w!("runas"),
		lpFile: PCWSTR(Netsh.as_ptr()),
		lpParameters: PCWSTR(Args.as_ptr()),
		nShow: SW_HIDE.0,
		..Default::default()
	};
	unsafe {
		if let Err(E) = ShellExecuteExW(&mut Info) {
			return if E.code() == ERROR_CANCELLED.to_hresult() { Outcome::Declined } else { Outcome::Failed };
		}
		if Info.hProcess.is_invalid() {
			return Outcome::Failed;
		}
		let Waited = WaitForSingleObject(Info.hProcess, 30_000);
		let mut Code = 1u32;
		let IsOk = Waited == WAIT_OBJECT_0 && GetExitCodeProcess(Info.hProcess, &mut Code).is_ok() && Code == 0;
		let _ = CloseHandle(Info.hProcess);
		if IsOk { Outcome::Done } else { Outcome::Failed }
	}

}

#[cfg(test)]
mod tests {
	use super::{is_wired_card, netsh_args};

	#[test]
	fn only_physical_ethernet_cards_are_wired_cards() {

		assert!(is_wired_card(Some(6), Some(0x84)), "an Ethernet card in the machine");
		assert!(!is_wired_card(Some(6), Some(0x1)), "a virtual one (Hyper-V, VPN)");
		assert!(!is_wired_card(Some(71), Some(0x84)), "a Wi-Fi card");
		assert!(!is_wired_card(None, Some(0x84)));
		assert!(!is_wired_card(Some(6), None));

	}

	#[test]
	fn netsh_gets_the_name_quoted_and_the_state() {

		assert_eq!(netsh_args("Ethernet 2", false), "interface set interface name=\"Ethernet 2\" admin=disabled");
		assert_eq!(netsh_args("Ethernet", true), "interface set interface name=\"Ethernet\" admin=enabled");
		assert_eq!(netsh_args("Et\"h", true), "interface set interface name=\"Eth\" admin=enabled");

	}

	#[test]
	#[ignore]
	fn read_this_pcs_cards() {
		println!("{:?}", super::adapters());
	}
}
