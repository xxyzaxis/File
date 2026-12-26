use windows::Win32::Devices::DeviceAndDriverInstallation::{
	DIGCF_PRESENT, GUID_DEVCLASS_BLUETOOTH, GUID_DEVCLASS_SYSTEM, HDEVINFO, SP_DEVINFO_DATA, SetupDiCreateDeviceInfoList, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
	SetupDiGetClassDevsW, SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW, SetupDiOpenDeviceInfoW,
};
use windows::Win32::Devices::Properties::{DEVPROP_TYPE_BYTE, DEVPROP_TYPE_GUID, DEVPROPTYPE};
use windows::Win32::Foundation::DEVPROPKEY;
use windows::Win32::Media::Audio::{DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_UNPLUGGED, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, IMMEndpoint, MMDeviceEnumerator, eAll, eCapture};
use windows::Win32::Media::KernelStreaming::{IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0, KSPROPERTY_TYPE_GET};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::core::{GUID, Interface, PCWSTR};

use super::init_mta;

fn is_hex12(S: &[u8]) -> bool {
	S.len() == 12 && S.iter().all(u8::is_ascii_hexdigit)
}

pub fn address_of_winrt_id(Id: &str) -> Option<String> {

	let Tail = Id.rsplit('-').next()?;
	let Hex: String = Tail.chars().filter(|C| *C != ':').collect();
	(Tail.len() == 17 && is_hex12(Hex.as_bytes())).then(|| Hex.to_ascii_uppercase())

}

pub fn address_in(Id: &str) -> Option<String> {

	let b = Id.as_bytes();
	let mut Found = None;
	for I in 0..b.len().saturating_sub(11) {
		if !is_hex12(&b[I..I + 12]) || b.get(I + 12).is_some_and(u8::is_ascii_alphanumeric) {
			continue;
		}
		let Before = &b[..I];
		if Before.last() == Some(&b'&') || (Before.len() >= 4 && Before[Before.len() - 4..].eq_ignore_ascii_case(b"dev_")) {
			Found = Some(Id[I..I + 12].to_ascii_uppercase());
		}
	}
	Found

}

const BATTERY: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 2 };

struct DevInfo(HDEVINFO);

impl Drop for DevInfo {
	fn drop(&mut self) {
		unsafe {
			let _ = SetupDiDestroyDeviceInfoList(self.0);
		}
	}
}

pub fn battery_levels() -> Vec<(String, u8)> {

	let mut Out: Vec<(String, u8)> = Vec::new();
	for Class in [GUID_DEVCLASS_BLUETOOTH, GUID_DEVCLASS_SYSTEM] {
		unsafe {
			let Ok(Set) = SetupDiGetClassDevsW(Some(&Class), PCWSTR::null(), None, DIGCF_PRESENT) else { continue };
			let Set = DevInfo(Set);
			for Index in 0.. {
				let mut Dev = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
				if SetupDiEnumDeviceInfo(Set.0, Index, &mut Dev).is_err() {
					break;
				}
				let (mut Kind, mut Level) = (DEVPROPTYPE::default(), [0u8; 1]);
				if SetupDiGetDevicePropertyW(Set.0, &Dev, &BATTERY, &mut Kind, Some(&mut Level), None, 0).is_err() || Kind != DEVPROP_TYPE_BYTE {
					continue;
				}
				let mut Id = [0u16; 512];
				if SetupDiGetDeviceInstanceIdW(Set.0, &Dev, Some(&mut Id), None).is_err() {
					continue;
				}
				let Id = String::from_utf16_lossy(&Id[..Id.iter().position(|C| *C == 0).unwrap_or(Id.len())]);
				if let Some(Address) = address_in(&Id)
					&& !Out.iter().any(|(a, _)| *a == Address)
				{
					Out.push((Address, Level[0].min(100)));
				}
			}
		}
	}
	Out

}

const LMP_VERSION: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0xa92f26ca_eda7_4b1d_9db2_27b68aa5a2eb), pid: 4 };

pub fn adapter_present() -> bool {
	unsafe {
		let Ok(Set) = SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_BLUETOOTH), PCWSTR::null(), None, DIGCF_PRESENT) else { return false };
		let Set = DevInfo(Set);
		let mut Dev = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
		SetupDiEnumDeviceInfo(Set.0, 0, &mut Dev).is_ok()
	}
}

pub fn adapter_lmp_version() -> Option<u8> {

	unsafe {
		let Set = SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_BLUETOOTH), PCWSTR::null(), None, DIGCF_PRESENT).ok()?;
		let Set = DevInfo(Set);
		for Index in 0.. {
			let mut Dev = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
			if SetupDiEnumDeviceInfo(Set.0, Index, &mut Dev).is_err() {
				break;
			}
			let (mut Kind, mut V) = (DEVPROPTYPE::default(), [0u8; 1]);
			if SetupDiGetDevicePropertyW(Set.0, &Dev, &LMP_VERSION, &mut Kind, Some(&mut V), None, 0).is_ok() && Kind == DEVPROP_TYPE_BYTE {
				return Some(V[0]);
			}
		}
	}
	None

}

pub fn version_of_lmp(Lmp: u8) -> Option<&'static str> {
	Some(match Lmp {
		3 => "2.0",
		4 => "2.1",
		5 => "3.0",
		6 => "4.0",
		7 => "4.1",
		8 => "4.2",
		9 => "5.0",
		10 => "5.1",
		11 => "5.2",
		12 => "5.3",
		13 => "5.4",
		14 => "6.0",
		15 => "6.1",
		_ => return None,
	})
}

const BT_AUDIO: GUID = GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);

const CONTAINER: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 };

#[derive(Clone, Debug, Default)]
pub struct Sound {
	pub address: Option<String>,
	pub filter: String,
	pub capture: bool,
	pub active: bool,
	pub container: Option<[u8; 16]>,
}

pub fn sound_links(Ends: &[Sound]) -> Vec<(String, bool, bool)> {
	audio_of(Ends)
		.into_iter()
		.map(|Address| {
			let Mine: Vec<&Sound> = Ends.iter().filter(|E| E.address.as_ref() == Some(&Address)).collect();
			let Music = Mine.iter().any(|E| !E.capture && E.active && E.filter.contains("0000110b"));
			let Voice = Mine.iter().filter_map(|E| E.container).any(|C| Ends.iter().any(|M| M.capture && M.active && M.container == Some(C)));
			(Address, Music, Voice)
		})
		.collect()
}

pub fn audio_of(Ends: &[Sound]) -> Vec<String> {

	let mut Out: Vec<String> = Vec::new();
	for Address in Ends.iter().filter_map(|E| E.address.as_ref()) {
		if !Out.contains(Address) {
			Out.push(Address.clone());
		}
	}
	Out

}

pub fn owner<'a>(End: &'a Sound, Ends: &'a [Sound]) -> Option<&'a str> {
	End.address.as_deref().or_else(|| {
		let Container = End.container?;
		Ends.iter().filter(|O| O.container == Some(Container)).find_map(|O| O.address.as_deref())
	})
}

unsafe fn container_of(EndpointId: &str) -> Option<[u8; 16]> {
	unsafe {
		let Set = DevInfo(SetupDiCreateDeviceInfoList(None, None).ok()?);
		let Node = crate::wide::wide(&format!(r"SWD\MMDEVAPI\{EndpointId}"));
		let mut Dev = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
		SetupDiOpenDeviceInfoW(Set.0, PCWSTR(Node.as_ptr()), None, 0, Some(&mut Dev)).ok()?;
		let (mut Kind, mut Id) = (DEVPROPTYPE::default(), [0u8; 16]);
		SetupDiGetDevicePropertyW(Set.0, &Dev, &CONTAINER, &mut Kind, Some(&mut Id), None, 0).ok()?;
		(Kind == DEVPROP_TYPE_GUID).then_some(Id)
	}
}

fn walk() -> Vec<(Sound, windows::core::Result<IMMDevice>)> {

	let mut Out = Vec::new();
	init_mta();
	unsafe {
		let Ok(En) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return Out };
		let Ok(List) = En.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0)) else { return Out };
		for I in 0..List.GetCount().unwrap_or(0) {
			let Ok(Endpoint) = List.Item(I) else { continue };
			let Ok(Topology) = Endpoint.Activate::<IDeviceTopology>(CLSCTX_ALL, None) else { continue };
			let Ok(Connector) = Topology.GetConnector(0) else { continue };
			let Ok(Raw) = Connector.GetDeviceIdConnectedTo() else { continue };
			let Id = Raw.to_string().unwrap_or_default().to_ascii_lowercase();
			let Filter = En.GetDevice(PCWSTR(Raw.0));
			CoTaskMemFree(Some(Raw.0 as *const _));
			if !Id.contains("bth") {
				continue;
			}
			let Container = Endpoint.GetId().ok().and_then(|Own| {
				let Text = Own.to_string().ok();
				CoTaskMemFree(Some(Own.0 as *const _));
				container_of(&Text?)
			});
			let Sound = Sound {
				address: address_in(&Id),
				capture: Endpoint.cast::<IMMEndpoint>().and_then(|E| E.GetDataFlow()).is_ok_and(|Flow| Flow == eCapture),
				active: Endpoint.GetState().is_ok_and(|State| State == DEVICE_STATE_ACTIVE),
				filter: Id,
				container: Container,
			};
			Out.push((Sound, Filter));
		}
	}
	Out

}

pub fn sounds() -> Vec<Sound> {
	walk().into_iter().map(|(Sound, _)| Sound).collect()
}

fn endpoints() -> Vec<(String, IKsControl)> {

	let (Sounds, Filters): (Vec<Sound>, Vec<_>) = walk().into_iter().unzip();
	let mut Asked: Vec<&str> = Vec::new();
	Filters
		.into_iter()
		.enumerate()
		.filter_map(|(I, Filter)| {
			let Address = owner(&Sounds[I], &Sounds)?.to_string();
			if Asked.contains(&Sounds[I].filter.as_str()) {
				return None;
			}
			Asked.push(&Sounds[I].filter);
			let Control = Filter.and_then(|F| unsafe { F.Activate::<IKsControl>(CLSCTX_ALL, None) }).ok()?;
			Some((Address, Control))
		})
		.collect()

}

pub fn set_connected(Address: &str, Connect: bool) -> Result<usize, String> {

	let Request = KSIDENTIFIER { Anonymous: KSIDENTIFIER_0 { Anonymous: KSIDENTIFIER_0_0 { Set: BT_AUDIO, Id: if Connect { 0u32 } else { 1u32 }, Flags: KSPROPERTY_TYPE_GET } } };
	let (mut Taken, mut Failed, mut Refused) = (0usize, 0usize, None);
	for (_, Control) in endpoints().into_iter().filter(|(a, _)| a.eq_ignore_ascii_case(Address)) {
		let mut Returned = 0u32;
		match unsafe { Control.KsProperty(&Request, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut Returned) } {
			Ok(()) => Taken += 1,
			Err(E) => {
				Failed += 1;
				Refused = Some(E.to_string());
			}
		}
	}
	log::info!("bluetooth: asked to {} the sound: {Taken} took it, {Failed} refused ({})", if Connect { "connect" } else { "let go of" }, Refused.as_deref().unwrap_or("no error"));
	if Taken > 0 { Ok(Taken) } else { Err(Refused.unwrap_or_else(|| "the device has no sound endpoint here".to_string())) }

}

#[cfg(test)]
mod tests {
	use super::*;

	fn end(Address: Option<&str>, Filter: &str, Capture: bool, Active: bool, Container: Option<u8>) -> Sound {
		Sound { address: Address.map(str::to_string), filter: Filter.to_string(), capture: Capture, active: Active, container: Container.map(|C| [C; 16]) }
	}

	fn headset(Address: &str, Container: u8, Music: bool, Voice: bool) -> Vec<Sound> {
		vec![
			end(Some(Address), "bthenum#{0000110b-0000}", false, Music, Some(Container)),
			end(None, "bthhfenum#bthhfpaudio", false, Voice, Some(Container)),
			end(None, "bthhfenum#bthhfpaudio", true, Voice, Some(Container)),
		]
	}

	#[test]
	fn music_is_the_stereo_side_and_voice_the_microphone_of_the_same_container() {

		let Link = |M, V| vec![("A".to_string(), M, V)];
		assert_eq!(sound_links(&headset("A", 1, true, true)), Link(true, true));
		assert_eq!(sound_links(&headset("A", 1, true, false)), Link(true, false));
		assert_eq!(sound_links(&headset("A", 1, false, true)), Link(false, true));
		assert_eq!(sound_links(&headset("A", 1, false, false)), Link(false, false));

	}

	#[test]
	fn a_hands_free_end_without_an_address_belongs_to_the_headset_of_its_container() {

		let mut Ends = headset("A", 1, true, true);
		Ends.extend(headset("B", 2, true, true));
		let Owners: Vec<Option<&str>> = Ends.iter().map(|E| owner(E, &Ends)).collect();
		assert_eq!(Owners, [Some("A"), Some("A"), Some("A"), Some("B"), Some("B"), Some("B")]);
		let Lone = [end(Some("A"), "bthenum#{0000110b}", false, true, Some(1)), end(None, "bthhfenum", true, true, None), end(None, "bthhfenum", true, true, Some(9))];
		assert_eq!(Lone.iter().map(|E| owner(E, &Lone)).collect::<Vec<_>>(), [Some("A"), None, None]);

	}

	#[test]
	fn two_headsets_do_not_take_each_others_microphone() {

		let mut Ends = headset("A", 1, true, false);
		Ends.extend(headset("B", 2, true, true));
		assert_eq!(sound_links(&Ends), [("A".to_string(), true, false), ("B".to_string(), true, true)]);
		assert_eq!(audio_of(&Ends), ["A", "B"]);

	}

	#[test]
	fn a_container_that_was_not_read_matches_nothing() {

		let Ends = [end(Some("A"), "bthenum#{0000110b}", false, true, None), end(None, "bthhfenum", true, true, None)];
		assert_eq!(sound_links(&Ends), [("A".to_string(), true, false)]);

	}

	#[test]
	fn an_lmp_version_names_its_bluetooth_version() {

		use super::version_of_lmp;
		assert_eq!([6, 9, 12, 13, 14].map(version_of_lmp), [Some("4.0"), Some("5.0"), Some("5.3"), Some("5.4"), Some("6.0")]);
		assert_eq!([0, 2, 16, 255].map(version_of_lmp), [None; 4]);

	}

	#[test]
	fn the_address_is_found_in_every_name_windows_gives_a_device() {

		assert_eq!(address_of_winrt_id("Bluetooth#Bluetooth00:1a:7d:da:71:13-94:db:56:ab:cd:ef").as_deref(), Some("94DB56ABCDEF"));
		assert_eq!(address_of_winrt_id("BluetoothLE#BluetoothLE00:1a:7d:da:71:13-f0:0d:ca:fe:00:01").as_deref(), Some("F00DCAFE0001"));
		assert_eq!(address_of_winrt_id("Bluetooth#Bluetooth00:1a:7d:da:71:13"), None);
		assert_eq!(address_of_winrt_id(""), None);
		assert_eq!(address_of_winrt_id("x-94:db:56:ab:cd:zz"), None);
		assert_eq!(address_in(r"BTHLE\DEV_F00DCAFE0001\8&2A3B4C5D&0&F00DCAFE0001").as_deref(), Some("F00DCAFE0001"));
		assert_eq!(address_in(r"BTHLE\DEV_f00dcafe0001\8&2a3b4c5d&0").as_deref(), Some("F00DCAFE0001"));
		assert_eq!(address_in(r"BTHENUM\{0000110B-0000-1000-8000-00805F9B34FB}_VID&0002054C_PID&0D58\7&1EBF1D05&0&94DB56ABCDEF_C00000000").as_deref(), Some("94DB56ABCDEF"));
		assert_eq!(address_in(r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_VID&0001004C_PID&792D\7&3A1&0&AABBCCDDEEFF_C00000000").as_deref(), Some("AABBCCDDEEFF"));
		assert_eq!(
			address_in(r"{2}.\\?\bthenum#{0000110b-0000-1000-8000-00805f9b34fb}_vid&0002054c_pid&0d58#7&1ebf1d05&0&94db56abcdef_c00000000#{6994ad04-93ef-11d0-a3cc-00a0c9223196}\snk").as_deref(),
			Some("94DB56ABCDEF")
		);
		for none in [r"BTH\MS_BTHLE\7&1EBF1D05&0&4", r"SWD\MMDEVAPI\{0.0.0.00000000}.{6994ad04-93ef-11d0-a3cc-00a0c9223196}", r"USB\VID_046D&PID_C52B\5&1234", "", "DEV_12345"] {
			assert_eq!(address_in(none), None, "{none}");
		}
		assert_eq!(address_in(r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_VID&000102B0_PID&0000\7&A2CD643&0&AABBCCDDEEFF_C00000000").as_deref(), Some("AABBCCDDEEFF"));
		assert_eq!(address_in(r"BTHHFENUM\BTHHFPAUDIO\8&1ECA2556&0&97"), None);
		assert_eq!(address_in(r"X\DEV_F00DCAFE00012\1"), None);

	}

	#[test]
	#[ignore = "reads the Bluetooth devices of the PC it runs on; run by hand"]
	fn what_this_pcs_devices_say() {

		let Batteries = battery_levels();
		let Links = sound_links(&sounds());
		println!("with a battery level: {} (the levels: {:?}); with sound: {} (music, voice: {:?})", Batteries.len(), Batteries.iter().map(|(_, l)| *l).collect::<Vec<_>>(), Links.len(), Links.iter().map(|(_, m, v)| (*m, *v)).collect::<Vec<_>>());

	}
}
