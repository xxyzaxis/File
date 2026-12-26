use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use windows::Devices::Radios::Radio;
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
	DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA3_SAE, DOT11_SSID, WLAN_PROFILE_USER, WlanDeleteProfile, WlanSetProfile, L2_NOTIFICATION_DATA, WLAN_AVAILABLE_NETWORK, WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE, WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_PARAMETERS,
	WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST, WLAN_NOTIFICATION_SOURCE_ACM, WLAN_NOTIFICATION_SOURCE_MSM, WLAN_NOTIFICATION_SOURCE_NONE, WlanCloseHandle, WlanConnect, WlanDisconnect,
	WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList, WlanOpenHandle, WlanRegisterNotification, WlanScan, dot11_BSS_type_infrastructure, wlan_connection_mode_discovery_unsecure,
	wlan_connection_mode_profile, wlan_interface_state_connected, WLAN_BSS_ENTRY, WLAN_BSS_LIST, WLAN_CONNECTION_ATTRIBUTES, WlanGetNetworkBssList, WlanQueryInterface,
	wlan_intf_opcode_current_connection, WLAN_INTERFACE_CAPABILITY, WlanGetInterfaceCapability,
};
use windows::core::{GUID, PCWSTR};

use super::init_mta;
use super::radio::{self, Kind, Power};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Auth {
	Wpa2,
	Wpa3,
	#[default]
	Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
	pub ssid: String,
	pub bars: u8,
	pub secured: bool,
	pub profile: Option<String>,
	pub connected: bool,
	pub auth: Auth,
}

impl Network {
	pub fn known(&self) -> bool {
		self.profile.is_some()
	}

	pub fn needs_password(&self) -> bool {
		self.secured && self.profile.is_none()
	}

	pub fn takes_typed_password(&self) -> bool {
		self.needs_password() && self.auth != Auth::Other
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Listing {
	#[default]
	Ok,
	Denied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standard {
	pub generation: u8,
	pub six_ghz: bool,
}

impl Standard {
	pub fn name(self) -> String {
		format!("Wi-Fi {}", self.short())
	}

	pub fn short(self) -> String {
		format!("{}{}", self.generation, if self.generation == 6 && self.six_ghz { "E" } else { "" })
	}
}

pub fn generation_of_phy(Phy: i32) -> Option<u8> {
	match Phy {
		7 => Some(4),
		8 => Some(5),
		10 => Some(6),
		11 => Some(7),
		_ => None,
	}
}

pub fn is_six_ghz(Khz: u32) -> bool {
	(5_925_000..=7_125_000).contains(&Khz)
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct WifiSnapshot {
	pub available: bool,
	pub power: Power,
	pub networks: Vec<Network>,
	pub listing: Listing,
	pub standard: Option<Standard>,
	pub card_generation: Option<u8>,
}

impl WifiSnapshot {
	pub fn connected(&self) -> Option<&Network> {
		self.networks.iter().find(|N| N.connected)
	}
}

pub fn bars_of_quality(Quality: u32) -> u8 {
	Quality.min(100).div_ceil(20) as u8
}

pub fn ssid_text(Bytes: &[u8]) -> String {
	String::from_utf8_lossy(Bytes).trim_matches('\0').to_string()
}

pub fn merged(Raw: Vec<Network>) -> Vec<Network> {

	let mut Out: Vec<Network> = Vec::new();
	for N in Raw {
		if N.ssid.trim().is_empty() {
			continue;
		}
		match Out.iter_mut().find(|O| O.ssid == N.ssid) {
			Some(O) => {
				O.bars = O.bars.max(N.bars);
				O.secured |= N.secured;
				O.connected |= N.connected;
				if O.profile.is_none() {
					O.profile = N.profile;
				}
				if O.auth == Auth::Other {
					O.auth = N.auth;
				}
			}
			None => Out.push(N),
		}
	}
	Out.sort_by(|a, b| {
		(b.connected, b.known(), b.bars).cmp(&(a.connected, a.known(), a.bars)).then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
	});
	Out

}

struct Wlan(HANDLE);

impl Drop for Wlan {
	fn drop(&mut self) {
		unsafe {
			WlanCloseHandle(self.0, None);
		}
	}
}

fn wide_text(W: &[u16]) -> String {
	String::from_utf16_lossy(&W[..W.iter().position(|C| *C == 0).unwrap_or(W.len())])
}

impl Wlan {
	fn open() -> Option<Wlan> {

		let (mut Version, mut Handle) = (0u32, HANDLE::default());
		(unsafe { WlanOpenHandle(2, None, &mut Version, &mut Handle) } == 0).then_some(Wlan(Handle))

	}

	fn interface(&self) -> Option<GUID> {

		let mut List: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
		if unsafe { WlanEnumInterfaces(self.0, None, &mut List) } != 0 || List.is_null() {
			return None;
		}
		let Found = unsafe {
			let Items: &[WLAN_INTERFACE_INFO] = std::slice::from_raw_parts((*List).InterfaceInfo.as_ptr(), (*List).dwNumberOfItems as usize);
			Items.iter().find(|I| I.isState == wlan_interface_state_connected).or(Items.first()).map(|I| I.InterfaceGuid)
		};
		unsafe { WlanFreeMemory(List as *const c_void) };
		Found

	}

	fn networks(&self, Interface: &GUID) -> Result<Vec<Network>, u32> {

		let mut List: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
		let Code = unsafe { WlanGetAvailableNetworkList(self.0, Interface, 0, None, &mut List) };
		if Code != 0 || List.is_null() {
			return Err(Code);
		}
		let Out = unsafe {
			let Items: &[WLAN_AVAILABLE_NETWORK] = std::slice::from_raw_parts((*List).Network.as_ptr(), (*List).dwNumberOfItems as usize);
			Items
				.iter()
				.map(|N| {
					let Profile = wide_text(&N.strProfileName);
					Network {
						ssid: ssid_text(&N.dot11Ssid.ucSSID[..(N.dot11Ssid.uSSIDLength as usize).min(32)]),
						bars: bars_of_quality(N.wlanSignalQuality),
						secured: N.bSecurityEnabled.as_bool(),
						profile: (N.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0 && !Profile.is_empty()).then_some(Profile),
						connected: N.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
						auth: if N.dot11DefaultAuthAlgorithm == DOT11_AUTH_ALGO_RSNA_PSK {
							Auth::Wpa2
						} else if N.dot11DefaultAuthAlgorithm == DOT11_AUTH_ALGO_WPA3_SAE {
							Auth::Wpa3
						} else {
							Auth::Other
						},
					}
				})
				.collect()
		};
		unsafe { WlanFreeMemory(List as *const c_void) };
		Ok(Out)

	}

	fn standard(&self, Interface: &GUID) -> Option<Standard> {

		let (mut Size, mut Data): (u32, *mut c_void) = (0, std::ptr::null_mut());
		if unsafe { WlanQueryInterface(self.0, Interface, wlan_intf_opcode_current_connection, None, &mut Size, &mut Data, None) } != 0 || Data.is_null() {
			return None;
		}
		let (State, Phy, Bssid, Ssid) = unsafe {
			let C = &*(Data as *const WLAN_CONNECTION_ATTRIBUTES);
			let a = &C.wlanAssociationAttributes;
			(C.isState, a.dot11PhyType.0, a.dot11Bssid, a.dot11Ssid)
		};
		unsafe { WlanFreeMemory(Data as *const c_void) };
		if State != wlan_interface_state_connected {
			return None;
		}
		let Generation = generation_of_phy(Phy)?;
		Some(Standard { generation: Generation, six_ghz: self.frequency_of(Interface, &Ssid, &Bssid).is_some_and(is_six_ghz) })

	}

	fn card_generation(&self, Interface: &GUID) -> Option<u8> {

		let mut Cap: *mut WLAN_INTERFACE_CAPABILITY = std::ptr::null_mut();
		if unsafe { WlanGetInterfaceCapability(self.0, Interface, None, &mut Cap) } != 0 || Cap.is_null() {
			return None;
		}
		let Best = unsafe {
			let C = &*Cap;
			C.dot11PhyTypes[..(C.dwNumberOfSupportedPhys as usize).min(C.dot11PhyTypes.len())].iter().filter_map(|T| generation_of_phy(T.0)).max()
		};
		unsafe { WlanFreeMemory(Cap as *const c_void) };
		Best

	}

	fn frequency_of(&self, Interface: &GUID, Ssid: &DOT11_SSID, Bssid: &[u8; 6]) -> Option<u32> {

		let mut List: *mut WLAN_BSS_LIST = std::ptr::null_mut();
		if unsafe { WlanGetNetworkBssList(self.0, Interface, Some(Ssid), dot11_BSS_type_infrastructure, false, None, &mut List) } != 0 || List.is_null() {
			return None;
		}
		let Found = unsafe {
			let Items: &[WLAN_BSS_ENTRY] = std::slice::from_raw_parts((*List).wlanBssEntries.as_ptr(), (*List).dwNumberOfItems as usize);
			Items.iter().find(|e| e.dot11Bssid == *Bssid).map(|e| e.ulChCenterFrequency)
		};
		unsafe { WlanFreeMemory(List as *const c_void) };
		Found

	}

	fn scan(&self, Interface: &GUID) {
		unsafe {
			WlanScan(self.0, Interface, None, None, None);
		}
	}
}

fn read(wlan: Option<&Wlan>) -> WifiSnapshot {

	let power = radio::find(Kind::WiFi).map(|R| radio::power_of(&R));
	let Interface = wlan.and_then(|W| W.interface().map(|G| (W, G)));
	if power.is_none() && Interface.is_none() {
		return WifiSnapshot::default();
	}
	let power = power.unwrap_or(Power::On);
	let mut Snap = WifiSnapshot { available: true, power, ..Default::default() };
	Snap.card_generation = Interface.and_then(|(wlan, Guid)| wlan.card_generation(&Guid));
	if power == Power::On
		&& let Some((wlan, Guid)) = Interface
	{
		Snap.standard = wlan.standard(&Guid);
		match wlan.networks(&Guid) {
			Ok(Raw) => Snap.networks = merged(Raw),
			Err(Code) if Code == ERROR_ACCESS_DENIED.0 => Snap.listing = Listing::Denied,
			Err(Code) => log::debug!("wifi: no list of networks ({Code})"),
		}
	}
	Snap

}

pub fn read_once() -> WifiSnapshot {

	init_mta();
	read(Wlan::open().as_ref())

}

enum Msg {
	Read,
	Scan,
	Quit,
}

const BURST: Duration = Duration::from_millis(250);

pub struct Wifi {
	tx: Sender<Msg>,
}

impl Wifi {
	pub fn scan(&self) {
		let _ = self.tx.send(Msg::Scan);
	}
}

impl Drop for Wifi {
	fn drop(&mut self) {
		let _ = self.tx.send(Msg::Quit);
	}
}

struct Wake(Mutex<Sender<Msg>>);

unsafe extern "system" fn on_wlan(_data: *mut L2_NOTIFICATION_DATA, Context: *mut c_void) {

	if Context.is_null() {
		return;
	}
	let wake = unsafe { &*(Context as *const Wake) };
	if let Ok(Tx) = wake.0.lock() {
		let _ = Tx.send(Msg::Read);
	}

}

pub fn subscribe(Callback: impl Fn(&WifiSnapshot) + Send + Sync + 'static) -> Wifi {

	let (Tx, Rx) = channel::<Msg>();
	let WakeTx = Tx.clone();
	let Spawned = std::thread::Builder::new().name("fw-wifi".into()).spawn(move || {
		init_mta();
		let wlan = Wlan::open();
		let wake = Box::new(Wake(Mutex::new(WakeTx.clone())));
		if let Some(W) = &wlan {
			unsafe {
				WlanRegisterNotification(W.0, WLAN_NOTIFICATION_SOURCE_ACM | WLAN_NOTIFICATION_SOURCE_MSM, true, Some(on_wlan), Some(&*wake as *const Wake as *const c_void), None, None);
			}
		}
		let radio: Option<(Radio, i64)> = radio::find(Kind::WiFi).and_then(|R| {
			let Tx = WakeTx.clone();
			let Token = R.StateChanged(&TypedEventHandler::new(move |_, _| {
				let _ = Tx.send(Msg::Read);
				Ok(())
			}));
			Token.ok().map(|T| (R, T))
		});
		let Scan = |wlan: &Option<Wlan>| {
			if let Some(W) = wlan
				&& let Some(G) = W.interface()
			{
				W.scan(&G);
			}
		};
		let mut Last: Option<WifiSnapshot> = None;
		let mut Tell = |S: WifiSnapshot| {
			if Last.as_ref() != Some(&S) {
				Callback(&S);
				Last = Some(S);
			}
		};
		Tell(read(wlan.as_ref()));
		Scan(&wlan);
		'follow: while let Ok(Msg) = Rx.recv() {
			let mut WantScan = matches!(Msg, Msg::Scan);
			if matches!(Msg, Msg::Quit) {
				break;
			}
			loop {
				match Rx.recv_timeout(BURST) {
					Ok(Msg::Quit) => break 'follow,
					Ok(Msg::Scan) => WantScan = true,
					Ok(Msg::Read) => continue,
					Err(_) => break,
				}
			}
			if WantScan {
				Scan(&wlan);
			}
			Tell(read(wlan.as_ref()));
		}
		if let Some((R, T)) = radio {
			let _ = R.RemoveStateChanged(T);
		}
		if let Some(W) = &wlan {
			unsafe {
				WlanRegisterNotification(W.0, WLAN_NOTIFICATION_SOURCE_NONE, true, None, None, None, None);
			}
		}
		drop(wlan);
		drop(wake);
	});
	if let Err(e) = Spawned {
		log::warn!("wifi: the thread did not start: {e}");
	}
	Wifi { tx: Tx }

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
	Profile(String),
	Open,
}

pub fn way_to(N: &Network) -> Option<Way> {
	match (&N.profile, N.secured) {
		(Some(P), _) => Some(Way::Profile(P.clone())),
		(None, false) => Some(Way::Open),
		(None, true) => None,
	}
}

fn connect_blocking(Ssid: &str) -> Result<(), String> {

	let wlan = Wlan::open().ok_or("the Wi-Fi service did not answer")?;
	let Guid = wlan.interface().ok_or("no Wi-Fi interface")?;
	let List = merged(wlan.networks(&Guid).map_err(|C| format!("no list of networks ({C})"))?);
	let Network = List.iter().find(|N| N.ssid == Ssid).ok_or("the network is not in range any more")?;
	let Code = match way_to(Network).ok_or("the network wants a password that is not saved")? {
		Way::Profile(Name) => {
			let W = crate::wide::wide(&Name);
			let P = WLAN_CONNECTION_PARAMETERS {
				wlanConnectionMode: wlan_connection_mode_profile,
				strProfile: PCWSTR(W.as_ptr()),
				pDot11Ssid: std::ptr::null_mut(),
				pDesiredBssidList: std::ptr::null_mut(),
				dot11BssType: dot11_BSS_type_infrastructure,
				dwFlags: 0,
			};
			unsafe { WlanConnect(wlan.0, &Guid, &P, None) }
		}
		Way::Open => {
			let Bytes = Ssid.as_bytes();
			let mut Name = DOT11_SSID { uSSIDLength: Bytes.len().min(32) as u32, ucSSID: [0; 32] };
			Name.ucSSID[..Bytes.len().min(32)].copy_from_slice(&Bytes[..Bytes.len().min(32)]);
			let P = WLAN_CONNECTION_PARAMETERS {
				wlanConnectionMode: wlan_connection_mode_discovery_unsecure,
				strProfile: PCWSTR::null(),
				pDot11Ssid: &mut Name,
				pDesiredBssidList: std::ptr::null_mut(),
				dot11BssType: dot11_BSS_type_infrastructure,
				dwFlags: 0,
			};
			unsafe { WlanConnect(wlan.0, &Guid, &P, None) }
		}
	};
	if Code == 0 { Ok(()) } else { Err(format!("Windows refused the connection ({Code})")) }

}

pub fn valid_password(Password: &str) -> bool {
	(8..=63).contains(&Password.chars().count())
}

fn xml_text(S: &str) -> String {
	S.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

pub fn profile_xml(Ssid: &str, Auth: Auth, Password: &str, Auto: bool) -> Option<String> {

	let Authentication = match Auth {
		Auth::Wpa2 => "WPA2PSK",
		Auth::Wpa3 => "WPA3SAE",
		Auth::Other => return None,
	};
	let Hex: String = Ssid.bytes().map(|b| format!("{b:02X}")).collect();
	let (Name, Key) = (xml_text(Ssid), xml_text(Password));
	let Mode = if Auto { "auto" } else { "manual" };
	Some(format!(
		"<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{Name}</name><SSIDConfig><SSID><hex>{Hex}</hex><name>{Name}</name></SSID></SSIDConfig>\
<connectionType>ESS</connectionType><connectionMode>{Mode}</connectionMode><MSM><security><authEncryption><authentication>{Authentication}</authentication><encryption>AES</encryption>\
<useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{Key}</keyMaterial></sharedKey></security></MSM></WLANProfile>"
	))

}

const JOIN_WAIT: Duration = Duration::from_secs(15);

fn connect_with_password_blocking(Ssid: &str, Password: &str, Auto: bool) -> Result<(), String> {

	let wlan = Wlan::open().ok_or("the Wi-Fi service did not answer")?;
	let Guid = wlan.interface().ok_or("no Wi-Fi interface")?;
	let List = merged(wlan.networks(&Guid).map_err(|C| format!("no list of networks ({C})"))?);
	let Network = List.iter().find(|N| N.ssid == Ssid).ok_or("the network is not in range any more")?;
	let Xml = profile_xml(Ssid, Network.auth, Password, Auto).ok_or("this kind of network is not connected from here")?;
	let (XmlW, NameW) = (crate::wide::wide(&Xml), crate::wide::wide(Ssid));
	let Set = |Flags: u32| {
		let mut Reason = 0u32;
		(unsafe { WlanSetProfile(wlan.0, &Guid, Flags, PCWSTR(XmlW.as_ptr()), PCWSTR::null(), true, None, &mut Reason) }, Reason)
	};
	let (mut Code, mut Reason) = Set(0);
	if Code == ERROR_ACCESS_DENIED.0 {
		(Code, Reason) = Set(WLAN_PROFILE_USER);
	}
	if Code != 0 {
		return Err(format!("Windows did not take the network's profile ({Code}, reason {Reason})"));
	}
	let Forget = || unsafe {
		WlanDeleteProfile(wlan.0, &Guid, PCWSTR(NameW.as_ptr()), None);
	};
	let P = WLAN_CONNECTION_PARAMETERS {
		wlanConnectionMode: wlan_connection_mode_profile,
		strProfile: PCWSTR(NameW.as_ptr()),
		pDot11Ssid: std::ptr::null_mut(),
		pDesiredBssidList: std::ptr::null_mut(),
		dot11BssType: dot11_BSS_type_infrastructure,
		dwFlags: 0,
	};
	let Code = unsafe { WlanConnect(wlan.0, &Guid, &P, None) };
	if Code != 0 {
		Forget();
		return Err(format!("Windows refused the connection ({Code})"));
	}
	let Until = std::time::Instant::now() + JOIN_WAIT;
	while std::time::Instant::now() < Until {
		std::thread::sleep(Duration::from_millis(700));
		if wlan.networks(&Guid).is_ok_and(|Raw| merged(Raw).iter().any(|N| N.ssid == Ssid && N.connected)) {
			return Ok(());
		}
	}
	Forget();
	Err("not connected with that password; the network was not saved".to_string())

}

pub fn connect_with_password(Ssid: &str, Password: &str, Auto: bool) {

	let (Ssid, Password) = (Ssid.to_string(), Password.to_string());
	on_a_thread("connect with a password", move || connect_with_password_blocking(&Ssid, &Password, Auto));

}

fn on_a_thread(What: &'static str, Work: impl FnOnce() -> Result<(), String> + Send + 'static) {

	let Spawned = std::thread::Builder::new().name("fw-wifi-do".into()).spawn(move || {
		if let Err(e) = Work() {
			log::warn!("wifi: {What}: {e}");
		}
	});
	if let Err(e) = Spawned {
		log::warn!("wifi: the thread did not start: {e}");
	}

}

pub fn connect(Ssid: &str) {

	let Ssid = Ssid.to_string();
	on_a_thread("connect", move || connect_blocking(&Ssid));

}

pub fn disconnect() {
	on_a_thread("disconnect", || {
		let wlan = Wlan::open().ok_or("the Wi-Fi service did not answer")?;
		let Guid = wlan.interface().ok_or("no Wi-Fi interface")?;
		let Code = unsafe { WlanDisconnect(wlan.0, &Guid, None) };
		if Code == 0 { Ok(()) } else { Err(format!("Windows refused ({Code})")) }
	});
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_link_is_named_by_its_generation_and_six_ghz_makes_6e() {

		use super::{Standard, generation_of_phy, is_six_ghz};
		assert_eq!([7, 8, 10, 11].map(generation_of_phy), [Some(4), Some(5), Some(6), Some(7)]);
		assert_eq!([4, 5, 6, 9, 0].map(generation_of_phy), [None; 5], "a, b, g and 802.11ad have no generation name");
		assert!(!is_six_ghz(2_437_000) && !is_six_ghz(5_745_000) && is_six_ghz(5_955_000) && is_six_ghz(6_415_000) && !is_six_ghz(7_200_000));
		assert_eq!(Standard { generation: 6, six_ghz: true }.name(), "Wi-Fi 6E");
		assert_eq!(Standard { generation: 6, six_ghz: false }.name(), "Wi-Fi 6");
		assert_eq!(Standard { generation: 7, six_ghz: true }.name(), "Wi-Fi 7", "only Wi-Fi 6 has an E for 6 GHz");
		assert_eq!(Standard { generation: 5, six_ghz: false }.name(), "Wi-Fi 5");
		assert_eq!(Standard { generation: 6, six_ghz: true }.short(), "6E");

	}

	fn net(Ssid: &str, Bars: u8, Secured: bool, Profile: Option<&str>, Connected: bool) -> Network {
		Network { ssid: Ssid.into(), bars: Bars, secured: Secured, profile: Profile.map(str::to_string), connected: Connected, auth: if Secured { Auth::Wpa2 } else { Auth::Other } }
	}

	#[test]
	fn a_home_networks_profile_is_written_as_windows_writes_one() {

		let Xml = profile_xml("Ev Ağı", Auth::Wpa2, "gizli-şifre-1", true).unwrap();
		let ByHand = profile_xml("Ev Ağı", Auth::Wpa2, "gizli-şifre-1", false).unwrap();
		assert_eq!(ByHand, Xml.replace("<connectionMode>auto</connectionMode>", "<connectionMode>manual</connectionMode>"));
		assert!(Xml.starts_with("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">"));
		assert!(Xml.contains("<name>Ev Ağı</name><SSIDConfig><SSID><hex>45762041C49FC4B1</hex><name>Ev Ağı</name></SSID></SSIDConfig>"), "{Xml}");
		assert!(Xml.contains("<connectionType>ESS</connectionType><connectionMode>auto</connectionMode>"));
		assert!(Xml.contains("<authentication>WPA2PSK</authentication><encryption>AES</encryption><useOneX>false</useOneX>"));
		assert!(Xml.contains("<keyType>passPhrase</keyType><protected>false</protected><keyMaterial>gizli-şifre-1</keyMaterial>"));
		assert!(Xml.ends_with("</WLANProfile>") && !Xml.contains('\n'));
		assert!(profile_xml("Ev", Auth::Wpa3, "12345678", true).unwrap().contains("<authentication>WPA3SAE</authentication>"));
		assert_eq!(profile_xml("İş", Auth::Other, "12345678", true), None);
		let Odd = profile_xml("A&B <ev>", Auth::Wpa2, "p<a>&\"s's", true).unwrap();
		assert!(Odd.contains("<name>A&amp;B &lt;ev&gt;</name>") && Odd.contains("<keyMaterial>p&lt;a&gt;&amp;&quot;s&apos;s</keyMaterial>"), "{Odd}");
		assert!(Odd.contains("<hex>41264220 3C65763E".replace(' ', "").as_str()));
		assert!(!valid_password("1234567") && valid_password("12345678") && valid_password(&"a".repeat(63)) && !valid_password(&"a".repeat(64)));
		assert!(valid_password("şifreşif"), "counted in characters, not bytes");
		let Home = Network { auth: Auth::Wpa3, ..net("Komşu", 5, true, None, false) };
		let Work = Network { auth: Auth::Other, ..net("İş", 5, true, None, false) };
		assert!(Home.takes_typed_password() && !Work.takes_typed_password());
		assert!(!net("Ev", 4, true, Some("Ev"), false).takes_typed_password(), "a saved one needs none");
		assert!(!net("Kafe", 2, false, None, false).takes_typed_password());

	}

	#[test]
	fn the_quality_is_counted_in_windows_bars() {

		assert_eq!(bars_of_quality(0), 0);
		assert_eq!(bars_of_quality(1), 1);
		assert_eq!(bars_of_quality(20), 1);
		assert_eq!(bars_of_quality(21), 2);
		assert_eq!(bars_of_quality(80), 4);
		assert_eq!(bars_of_quality(81), 5);
		assert_eq!(bars_of_quality(100), 5);
		assert_eq!(bars_of_quality(4000), 5, "a quality out of range is full, not more");

	}

	#[test]
	fn a_name_is_read_from_its_bytes() {

		assert_eq!(ssid_text(b"Ev"), "Ev");
		assert_eq!(ssid_text("Çatı Katı".as_bytes()), "Çatı Katı");
		assert_eq!(ssid_text(b""), "");
		assert_eq!(ssid_text(&[0, 0, 0]), "", "a hidden network that sends zeros has no name");
		assert_eq!(ssid_text(&[b'a', 0xFF, b'b']), "a\u{FFFD}b");

	}

	#[test]
	fn one_row_for_a_name_with_the_connected_and_the_saved_ones_first() {

		let List = merged(vec![
			net("Komşu", 5, true, None, false),
			net("Ev", 3, true, None, false),
			net("Ev", 4, true, Some("Ev"), true),
			net("", 5, true, None, false),
			net("Kafe", 2, false, None, false),
			net("İş", 1, true, Some("İş 2"), false),
			net("Ev", 2, true, Some("Ev eski"), false),
			net("avlu", 2, false, None, false),
		]);
		let Names: Vec<&str> = List.iter().map(|N| N.ssid.as_str()).collect();
		assert_eq!(Names, ["Ev", "İş", "Komşu", "avlu", "Kafe"]);
		assert_eq!(List[0], net("Ev", 4, true, Some("Ev"), true), "the best signal, the first profile, connected");
		let Kinds = merged(vec![Network { auth: Auth::Other, ..net("Ev", 3, true, None, false) }, Network { auth: Auth::Wpa3, ..net("Ev", 2, true, None, false) }]);
		assert_eq!(Kinds[0].auth, Auth::Wpa3);
		assert!(merged(Vec::new()).is_empty());
		let Snap = WifiSnapshot { available: true, power: Power::On, networks: List, listing: Listing::Ok, standard: None, card_generation: None };
		assert_eq!(Snap.connected().map(|N| N.ssid.as_str()), Some("Ev"));
		assert_eq!(WifiSnapshot::default().connected(), None);

	}

	#[test]
	fn a_network_is_connected_by_its_saved_profile_or_as_an_open_one_and_else_not_from_here() {

		let Saved = net("Ev", 4, true, Some("Ev profili"), false);
		let open = net("Kafe", 2, false, None, false);
		let Locked = net("Komşu", 5, true, None, false);
		assert_eq!(way_to(&Saved), Some(Way::Profile("Ev profili".into())));
		assert_eq!(way_to(&open), Some(Way::Open));
		assert_eq!(way_to(&Locked), None);
		assert!(Saved.known() && !Saved.needs_password());
		assert!(!open.known() && !open.needs_password());
		assert!(Locked.needs_password());
		assert_eq!(way_to(&net("Otel", 3, false, Some("Otel"), false)), Some(Way::Profile("Otel".into())));

	}

	fn say(S: &WifiSnapshot) {
		println!("available {} power {:?} listing {:?} networks {} saved {} connected {}", S.available, S.power, S.listing, S.networks.len(), S.networks.iter().filter(|n| n.known()).count(), S.connected().is_some());
	}

	#[test]
	#[ignore = "reads the Wi-Fi state of the PC it runs on; run by hand"]
	fn what_this_pc_says() {
		say(&read_once());
	}

	#[test]
	#[ignore = "switches the Wi-Fi radio of the PC it runs on for a few seconds; run by hand"]
	fn the_follower_tells_the_networks_while_the_radio_is_on_for_a_moment() {

		if radio::read_once(Kind::WiFi) != Some(Power::Off) {
			return;
		}
		radio::set_blocking(Kind::WiFi, true).expect("the radio on");
		let (Tx, Rx) = channel();
		let Wifi = subscribe(move |S| {
			let _ = Tx.send(S.clone());
		});
		let End = std::time::Instant::now() + Duration::from_secs(9);
		let mut Last = None;
		while let Ok(S) = Rx.recv_timeout(End.saturating_duration_since(std::time::Instant::now())) {
			say(&S);
			Last = Some(S);
		}
		drop(Wifi);
		radio::set_blocking(Kind::WiFi, false).expect("the radio off again");
		let S = Last.expect("the follower told something");
		assert!(S.available && S.power == Power::On);
		assert_eq!(radio::read_once(Kind::WiFi), Some(Power::Off));

	}
}
