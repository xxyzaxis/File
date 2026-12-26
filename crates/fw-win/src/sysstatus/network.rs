use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::OnceLock;
use std::time::Duration;

use windows::Networking::Connectivity::{ConnectionProfile, NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Networking::HostNameType;
use windows::Win32::NetworkManagement::IpHelper::{GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS};

use super::{Hub, Subscription, init_mta};

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Link {
	#[default]
	Disconnected,
	Ethernet,
	WiFi { name: String, bars: u8 },
	Cellular,
	Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Reach {
	#[default]
	None,
	Local,
	SignIn,
	Internet,
}

pub const SIGN_IN_PAGE: &str = "http://www.msftconnecttest.com/redirect";

pub fn reach_of(Level: NetworkConnectivityLevel) -> Reach {
	match Level {
		NetworkConnectivityLevel::LocalAccess => Reach::Local,
		NetworkConnectivityLevel::ConstrainedInternetAccess => Reach::SignIn,
		NetworkConnectivityLevel::InternetAccess => Reach::Internet,
		_ => Reach::None,
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct NetworkSnapshot {
	pub available: bool,
	pub link: Link,
	pub reach: Reach,
	pub address: Option<String>,
	pub gateway: Option<String>,
	pub dns: Vec<String>,
	pub speed_mbps: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsOwner {
	Router,
	Known(&'static str),
	Local,
	Other,
}

pub fn known_resolver(Ip: &std::net::IpAddr) -> Option<&'static str> {

	use std::net::IpAddr;
	match Ip {
		IpAddr::V4(v4) => match v4.octets() {
			[1, 1, 1, 1..=3] | [1, 0, 0, 1..=3] => Some("Cloudflare"),
			[8, 8, 8, 8] | [8, 8, 4, 4] => Some("Google"),
			[9, 9, 9, 9..=11] | [149, 112, 112, 9..=11] | [149, 112, 112, 112] => Some("Quad9"),
			[208, 67, 222, 222 | 123] | [208, 67, 220, 220 | 123] => Some("OpenDNS"),
			[94, 140, 14, 14 | 15 | 140 | 141] | [94, 140, 15, 15 | 16] => Some("AdGuard"),
			[77, 88, 8, 1 | 8 | 2 | 88 | 3 | 7] => Some("Yandex"),
			[45, 90, 28 | 30, _] => Some("NextDNS"),
			[76, 76, 2 | 10, _] => Some("Control D"),
			[185, 228, 168, 168 | 10 | 9] | [185, 228, 169, 168 | 11 | 9] => Some("CleanBrowsing"),
			[185, 222, 222, 222] | [45, 11, 45, 11] => Some("DNS.SB"),
			[86, 54, 11, 1 | 201 | 12 | 212 | 13 | 213 | 11 | 211 | 100 | 200] => Some("DNS4EU"),
			[101, 101, 101, 101] | [101, 102, 103, 104] => Some("Quad101"),
			[223, 5, 5, 5] | [223, 6, 6, 6] => Some("AliDNS"),
			[119, 29, 29, 29] => Some("DNSPod"),
			[8, 26, 56, 26] | [8, 20, 247, 20] => Some("Comodo"),
			[149, 112, 121 | 122, 10 | 20 | 30] => Some("CIRA Canadian Shield"),
			[195, 175, 39, 39 | 40 | 49 | 50] => Some("Türk Telekom"),
			_ => None,
		},
		IpAddr::V6(V6) => match V6.segments() {
			[0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111 | 0x1001 | 0x1112 | 0x1002 | 0x1113 | 0x1003] => Some("Cloudflare"),
			[0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888 | 0x8844] => Some("Google"),
			[0x2620, 0xfe, 0, 0, 0, 0, 0, 0xfe | 0x9 | 0x10 | 0x11] | [0x2620, 0xfe, 0, 0, 0, 0, 0xfe, 0x10 | 0x11] => Some("Quad9"),
			[0x2620, 0x119, 0x35 | 0x53, 0, 0, 0, 0, 0x35 | 0x53] => Some("OpenDNS"),
			[0x2a10, 0x50c0, 0, 0, 0, 0, 0xad1 | 0xad2 | 0x1 | 0x2 | 0xbad1 | 0xbad2, 0xff] => Some("AdGuard"),
			[0x2a02, 0x6b8, 0, 0 | 1, 0, 0, 0xfeed, 0xff | 0xbad | 0xa11] => Some("Yandex"),
			[0x2606, 0x1a40, 0 | 1, 0, 0, 0, 0, 0..=5] => Some("Control D"),
			[0x2a0d, 0x2a00, 1 | 2, 0, 0, 0, 0, 0..=2] => Some("CleanBrowsing"),
			[0x2a09 | 0x2a11, 0, 0, 0, 0, 0, 0, 0] => Some("DNS.SB"),
			[0x2a13, 0x1001, 0, 0, 0x86, 0x54, 0x11, 0x1 | 0x201 | 0x12 | 0x212 | 0x13 | 0x213 | 0x11 | 0x211 | 0x100 | 0x200] => Some("DNS4EU"),
			[0x2001, 0xde4, 0, 0, 0, 0, 0, 0x101 | 0x102] => Some("Quad101"),
			[0x2400, 0x3200, 0 | 0xbaba, 0, 0, 0, 0, 1] => Some("AliDNS"),
			[0x2620, 0x10a, 0x80bb | 0x80bc, 0, 0, 0, 0, 0x10 | 0x20 | 0x30] => Some("CIRA Canadian Shield"),
			_ => None,
		},
	}

}

pub fn dns_owner(Server: &str, Gateway: Option<&str>) -> DnsOwner {

	use std::net::IpAddr;
	let Ok(Ip) = Server.trim().parse::<IpAddr>() else { return DnsOwner::Other };
	if Gateway.and_then(|G| G.trim().parse::<IpAddr>().ok()) == Some(Ip) {
		return DnsOwner::Router;
	}
	if let Some(Name) = known_resolver(&Ip) {
		return DnsOwner::Known(Name);
	}
	match Ip {
		IpAddr::V6(V6) if (V6.segments()[0] & 0xffc0) == 0xfe80 => DnsOwner::Router,
		IpAddr::V6(V6) if (V6.segments()[0] & 0xfe00) == 0xfc00 => DnsOwner::Local,
		IpAddr::V4(v4) if v4.is_private() || v4.is_link_local() => DnsOwner::Local,
		_ => DnsOwner::Other,
	}

}

pub fn router_page(Gateway: &str) -> Option<String> {
	Gateway.trim().parse::<std::net::Ipv4Addr>().ok().map(|Ip| format!("http://{Ip}"))
}

pub fn adapter_name(Id: &windows::core::GUID) -> String {
	format!("{{{Id:?}}}").to_ascii_uppercase()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkGlyph {
	Off,
	Ethernet,
	WiFi(u8),
	Other,
	NoInternet,
}

pub fn glyph(S: &NetworkSnapshot) -> NetworkGlyph {

	if !S.available {
		return NetworkGlyph::Off;
	}
	match &S.link {
		Link::Disconnected => NetworkGlyph::Off,
		_ if matches!(S.reach, Reach::Local | Reach::SignIn) => NetworkGlyph::NoInternet,
		Link::Ethernet => NetworkGlyph::Ethernet,
		Link::WiFi { bars: Bars, .. } => NetworkGlyph::WiFi(wifi_steps(*Bars)),
		Link::Cellular | Link::Other => NetworkGlyph::Other,
	}

}

pub fn wifi_steps(Bars: u8) -> u8 {
	match Bars {
		0 => 0,
		1 | 2 => 1,
		3 | 4 => 2,
		_ => 3,
	}
}

pub fn link_of_iana(Iana: u32) -> &'static str {
	match Iana {
		6 => "ethernet",
		71 => "wifi",
		243 | 244 => "cellular",
		_ => "other",
	}
}

pub fn physical_at(Links: &[(Link, bool)]) -> Option<usize> {

	let Real = |L: &Link| matches!(L, Link::Ethernet | Link::WiFi { .. });
	Links.iter().position(|(L, Internet)| *Internet && Real(L)).or_else(|| Links.iter().position(|(L, _)| Real(L)))

}

enum Msg {
	Read,
}

struct Engine {
	hub: Hub<NetworkSnapshot>,
	tx: Sender<Msg>,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

fn engine() -> &'static Engine {
	ENGINE.get_or_init(|| {
		let hub = Hub::new();
		let (Tx, Rx) = channel::<Msg>();
		let (H, T) = (hub.clone(), Tx.clone());
		if let Err(E) = std::thread::Builder::new().name("fw-network".into()).spawn(move || run(Rx, T, H)) {
			log::warn!("network: the thread did not start: {E}");
			hub.publish(NetworkSnapshot::default());
		}
		Engine { hub, tx: Tx }
	})
}

pub fn subscribe(Callback: impl Fn(&NetworkSnapshot) + Send + Sync + 'static) -> Subscription {
	engine().hub.subscribe(Callback)
}

pub fn snapshot() -> Option<NetworkSnapshot> {
	ENGINE.get().and_then(|E| E.hub.latest())
}

pub fn refresh() {
	if let Some(E) = ENGINE.get() {
		let _ = E.tx.send(Msg::Read);
	}
}

pub fn read_once() -> NetworkSnapshot {

	init_mta();
	read()

}

const BURST: Duration = Duration::from_millis(200);

fn run(Rx: Receiver<Msg>, Tx: Sender<Msg>, hub: Hub<NetworkSnapshot>) {

	init_mta();
	let Token = {
		let Tx = Tx.clone();
		let Handler = NetworkStatusChangedEventHandler::new(move |_| {
			let _ = Tx.send(Msg::Read);
			Ok(())
		});
		NetworkInformation::NetworkStatusChanged(&Handler).ok()
	};
	if Token.is_none() {
		log::debug!("network: no change events; the state is read when the panel asks");
	}
	hub.publish(read());
	while Rx.recv().is_ok() {
		while Rx.recv_timeout(BURST).is_ok() {}
		hub.publish(read());
	}
	if let Some(T) = Token {
		let _ = NetworkInformation::RemoveNetworkStatusChanged(T);
	}

}

fn read() -> NetworkSnapshot {

	let Internet = NetworkInformation::GetInternetConnectionProfile().ok();
	let Known = NetworkInformation::GetConnectionProfiles().map(|V| V.Size().unwrap_or(0)).ok();
	if Internet.is_none() && Known.is_none() {
		return NetworkSnapshot { available: false, ..Default::default() };
	}
	let Profile = Internet.or_else(|| {
		NetworkInformation::GetConnectionProfiles().ok().and_then(|V| V.into_iter().find(|P| level_of(P) != NetworkConnectivityLevel::None))
	});
	let Some(Profile) = Profile else { return NetworkSnapshot { available: true, ..Default::default() } };
	let Level = level_of(&Profile);
	if Level == NetworkConnectivityLevel::None {
		return NetworkSnapshot { available: true, ..Default::default() };
	}
	let Reach = reach_of(Level);
	let Route = Profile.NetworkAdapter().and_then(|a| a.NetworkAdapterId()).map(|Id| route_of(&adapter_name(&Id))).unwrap_or_default();
	let mut Link = link_of(&Profile);
	let mut SpeedMbps = Route.2;
	if Link == Link::Other {
		if let Ok(Profiles) = NetworkInformation::GetConnectionProfiles() {
			let Profiles: Vec<ConnectionProfile> = Profiles.into_iter().collect();
			let Links: Vec<(Link, bool)> = Profiles
				.iter()
				.map(|P| {
					let Level = level_of(P);
					let Link = if Level == NetworkConnectivityLevel::None { Link::Disconnected } else { link_of(P) };
					(Link, Level != NetworkConnectivityLevel::None && Level != NetworkConnectivityLevel::LocalAccess)
				})
				.collect();
			if let Some(At) = physical_at(&Links) {
				Link = Links[At].0.clone();
				SpeedMbps = Profiles[At].NetworkAdapter().and_then(|a| a.NetworkAdapterId()).map(|Id| route_of(&adapter_name(&Id)).2).unwrap_or_default();
			}
		}
	}
	NetworkSnapshot { available: true, link: Link, reach: Reach, address: address_of(&Profile), gateway: Route.0, dns: Route.1, speed_mbps: SpeedMbps }

}

pub(crate) unsafe fn ip_of(a: &SOCKET_ADDRESS) -> Option<std::net::IpAddr> {
	unsafe {
		let Sa = a.lpSockaddr.as_ref()?;
		if Sa.sa_family == AF_INET && a.iSockaddrLength as usize >= size_of::<SOCKADDR_IN>() {
			let v4 = &*(a.lpSockaddr as *const SOCKADDR_IN);
			return Some(std::net::IpAddr::V4(std::net::Ipv4Addr::from(u32::from_be(v4.sin_addr.S_un.S_addr))));
		}
		if Sa.sa_family == AF_INET6 && a.iSockaddrLength as usize >= size_of::<SOCKADDR_IN6>() {
			let V6 = &*(a.lpSockaddr as *const SOCKADDR_IN6);
			return Some(std::net::IpAddr::V6(std::net::Ipv6Addr::from(V6.sin6_addr.u.Byte)));
		}
		None
	}
}

fn route_of(Adapter: &str) -> (Option<String>, Vec<String>, Option<u64>) {

	let Flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
	let mut Size = 16 * 1024u32;
	let mut Table: Vec<u64> = Vec::new();
	for _ in 0..4 {
		Table = vec![0u64; (Size as usize).div_ceil(8)];
		let Code = unsafe { GetAdaptersAddresses(0, Flags, None, Some(Table.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH), &mut Size) };
		match Code {
			0 => break,
			111 => continue,
			_ => return (None, Vec::new(), None),
		}
	}
	let mut Out = (None, Vec::new(), None);
	unsafe {
		let mut At = Table.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
		while let Some(a) = At.as_ref() {
			At = a.Next;
			if !a.AdapterName.to_string().is_ok_and(|N| N.eq_ignore_ascii_case(Adapter)) {
				continue;
			}
			let mut Gateways = Vec::new();
			let mut G = a.FirstGatewayAddress;
			while let Some(Gw) = G.as_ref() {
				Gateways.extend(ip_of(&Gw.Address));
				G = Gw.Next;
			}
			Out.0 = Gateways.iter().find(|Ip| Ip.is_ipv4()).or(Gateways.first()).map(|Ip| Ip.to_string());
			let mut d = a.FirstDnsServerAddress;
			while let Some(Dns) = d.as_ref() {
				if let Some(Ip) = ip_of(&Dns.Address).map(|Ip| Ip.to_string())
					&& !Out.1.contains(&Ip)
				{
					Out.1.push(Ip);
				}
				d = Dns.Next;
			}
			Out.2 = (a.TransmitLinkSpeed != u64::MAX && a.TransmitLinkSpeed >= 1_000_000).then(|| a.TransmitLinkSpeed / 1_000_000);
			break;
		}
	}
	Out

}

fn address_of(P: &ConnectionProfile) -> Option<String> {

	let Adapter = P.NetworkAdapter().ok()?.NetworkAdapterId().ok()?;
	NetworkInformation::GetHostNames().ok()?.into_iter().find_map(|H| {
		if H.Type().ok()? != HostNameType::Ipv4 {
			return None;
		}
		let On = H.IPInformation().ok()?.NetworkAdapter().ok()?.NetworkAdapterId().ok()?;
		if On != Adapter {
			return None;
		}
		H.CanonicalName().ok().map(|S| S.to_string())
	})

}

fn level_of(P: &ConnectionProfile) -> NetworkConnectivityLevel {
	P.GetNetworkConnectivityLevel().unwrap_or(NetworkConnectivityLevel::None)
}

fn link_of(P: &ConnectionProfile) -> Link {

	if P.IsWlanConnectionProfile().unwrap_or(false) {
		let Name = P
			.WlanConnectionProfileDetails()
			.and_then(|d| d.GetConnectedSsid())
			.map(|S| S.to_string())
			.ok()
			.filter(|S| !S.trim().is_empty())
			.or_else(|| P.ProfileName().ok().map(|S| S.to_string()))
			.unwrap_or_default();
		let Bars = P.GetSignalBars().ok().and_then(|R| R.Value().ok()).unwrap_or(0).min(5);
		return Link::WiFi { name: Name, bars: Bars };
	}
	if P.IsWwanConnectionProfile().unwrap_or(false) {
		return Link::Cellular;
	}
	let Iana = P.NetworkAdapter().and_then(|a| a.IanaInterfaceType()).unwrap_or(0);
	match link_of_iana(Iana) {
		"ethernet" => Link::Ethernet,
		"wifi" => Link::WiFi { name: P.ProfileName().map(|S| S.to_string()).unwrap_or_default(), bars: 0 },
		"cellular" => Link::Cellular,
		_ => Link::Other,
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn known_resolvers_by_their_published_addresses() {

		let Name = |S: &str| known_resolver(&S.parse().unwrap());
		assert_eq!(Name("94.140.14.140"), Some("AdGuard"));
		assert_eq!(Name("2a10:50c0::bad1:ff"), Some("AdGuard"));
		assert_eq!(Name("2a02:6b8:0:1::feed:a11"), Some("Yandex"));
		assert_eq!(Name("2620:fe::fe:11"), Some("Quad9"));
		assert_eq!(Name("2606:1a40:1::2"), Some("Control D"));
		assert_eq!(Name("185.228.169.11"), Some("CleanBrowsing"));
		assert_eq!(Name("2a0d:2a00:2::1"), Some("CleanBrowsing"));
		assert_eq!(Name("45.11.45.11"), Some("DNS.SB"));
		assert_eq!(Name("2a11::"), Some("DNS.SB"));
		assert_eq!(Name("86.54.11.213"), Some("DNS4EU"));
		assert_eq!(Name("2a13:1001::86:54:11:201"), Some("DNS4EU"));
		assert_eq!(Name("101.102.103.104"), Some("Quad101"));
		assert_eq!(Name("2001:de4::102"), Some("Quad101"));
		assert_eq!(Name("223.6.6.6"), Some("AliDNS"));
		assert_eq!(Name("2400:3200:baba::1"), Some("AliDNS"));
		assert_eq!(Name("119.29.29.29"), Some("DNSPod"));
		assert_eq!(Name("8.20.247.20"), Some("Comodo"));
		assert_eq!(Name("149.112.122.30"), Some("CIRA Canadian Shield"));
		assert_eq!(Name("2620:10a:80bc::20"), Some("CIRA Canadian Shield"));
		assert_eq!(Name("192.168.1.1"), None);
		assert_eq!(Name("2a10:50c0::ad3:ff"), None);

	}

	fn snap(Link: Link) -> NetworkSnapshot {
		NetworkSnapshot { available: true, link: Link, reach: Reach::Internet, ..Default::default() }
	}

	#[test]
	fn a_name_server_is_the_modems_a_known_one_a_home_one_or_unknown() {

		let Gw = Some("192.168.1.1");
		assert_eq!(dns_owner("192.168.1.1", Gw), DnsOwner::Router);
		assert_eq!(dns_owner(" 192.168.1.1 ", Gw), DnsOwner::Router);
		assert_eq!(dns_owner("1.1.1.1", Gw), DnsOwner::Known("Cloudflare"));
		assert_eq!(dns_owner("1.0.0.1", Gw), DnsOwner::Known("Cloudflare"));
		assert_eq!(dns_owner("8.8.8.8", Gw), DnsOwner::Known("Google"));
		assert_eq!(dns_owner("8.8.4.4", None), DnsOwner::Known("Google"));
		assert_eq!(dns_owner("9.9.9.9", Gw), DnsOwner::Known("Quad9"));
		assert_eq!(dns_owner("149.112.112.112", Gw), DnsOwner::Known("Quad9"));
		assert_eq!(dns_owner("208.67.222.222", Gw), DnsOwner::Known("OpenDNS"));
		assert_eq!(dns_owner("94.140.14.14", Gw), DnsOwner::Known("AdGuard"));
		assert_eq!(dns_owner("45.90.28.77", Gw), DnsOwner::Known("NextDNS"));
		assert_eq!(dns_owner("195.175.39.39", Gw), DnsOwner::Known("Türk Telekom"));
		assert_eq!(dns_owner("2606:4700:4700::1111", Gw), DnsOwner::Known("Cloudflare"));
		assert_eq!(dns_owner("2001:4860:4860::8844", Gw), DnsOwner::Known("Google"));
		assert_eq!(dns_owner("2620:fe::fe", Gw), DnsOwner::Known("Quad9"));
		assert_eq!(dns_owner("192.168.1.53", Gw), DnsOwner::Local);
		assert_eq!(dns_owner("10.0.0.2", Gw), DnsOwner::Local);
		assert_eq!(dns_owner("fe80::1", Gw), DnsOwner::Router);
		assert_eq!(dns_owner("fd00::53", Gw), DnsOwner::Local);
		assert_eq!(dns_owner("212.156.4.4", Gw), DnsOwner::Other);
		assert_eq!(dns_owner("1.1.1.9", Gw), DnsOwner::Other, "next to a known one is not the known one");
		assert_eq!(dns_owner("modem", Gw), DnsOwner::Other);
		assert_eq!(dns_owner("", None), DnsOwner::Other);
		assert_eq!(dns_owner("8.8.8.8", Some("8.8.8.8")), DnsOwner::Router);

	}

	#[test]
	fn the_modems_pages_are_at_its_ipv4_address() {

		assert_eq!(router_page("192.168.1.1").as_deref(), Some("http://192.168.1.1"));
		assert_eq!(router_page(" 10.0.0.138 ").as_deref(), Some("http://10.0.0.138"));
		for none in ["fe80::1", "", "192.168.1", "192.168.1.1/admin", "modem.local", "192.168.1.1:8080"] {
			assert_eq!(router_page(none), None, "{none:?}");
		}
		assert_eq!(adapter_name(&windows::core::GUID::from_u128(0x4d36e972_e325_11ce_bfc1_08002be10318)), "{4D36E972-E325-11CE-BFC1-08002BE10318}");

	}

	#[test]
	#[ignore = "reads the network adapters of the PC it runs on; run by hand"]
	fn what_this_pcs_route_says() {

		let S = read_once();
		let Owners: Vec<DnsOwner> = S.dns.iter().map(|d| dns_owner(d, S.gateway.as_deref())).collect();
		println!("gateway told {} pages {} name servers {:?} speed {:?}", S.gateway.is_some(), S.gateway.as_deref().and_then(router_page).is_some(), Owners, S.speed_mbps);

	}

	#[test]
	fn the_symbol_follows_the_link() {

		assert_eq!(glyph(&NetworkSnapshot::default()), NetworkGlyph::Off, "no source");
		assert_eq!(glyph(&snap(Link::Disconnected)), NetworkGlyph::Off);
		assert_eq!(glyph(&snap(Link::Ethernet)), NetworkGlyph::Ethernet);
		assert_eq!(glyph(&snap(Link::WiFi { name: "x".into(), bars: 5 })), NetworkGlyph::WiFi(3));
		assert_eq!(glyph(&snap(Link::WiFi { name: "x".into(), bars: 0 })), NetworkGlyph::WiFi(0));
		assert_eq!(glyph(&snap(Link::Cellular)), NetworkGlyph::Other);
		assert_eq!(glyph(&snap(Link::Other)), NetworkGlyph::Other);
		let Local = |Link| NetworkSnapshot { reach: Reach::Local, ..snap(Link) };
		assert_eq!(glyph(&Local(Link::WiFi { name: "x".into(), bars: 5 })), NetworkGlyph::NoInternet);
		assert_eq!(glyph(&Local(Link::Ethernet)), NetworkGlyph::NoInternet);
		assert_eq!(glyph(&Local(Link::Disconnected)), NetworkGlyph::Off);
		let SignIn = NetworkSnapshot { reach: Reach::SignIn, ..snap(Link::WiFi { name: "Train".into(), bars: 4 }) };
		assert_eq!(glyph(&SignIn), NetworkGlyph::NoInternet);

	}

	#[test]
	fn windows_levels_become_how_far_the_connection_reaches() {

		assert_eq!(reach_of(NetworkConnectivityLevel::None), Reach::None);
		assert_eq!(reach_of(NetworkConnectivityLevel::LocalAccess), Reach::Local);
		assert_eq!(reach_of(NetworkConnectivityLevel::ConstrainedInternetAccess), Reach::SignIn);
		assert_eq!(reach_of(NetworkConnectivityLevel::InternetAccess), Reach::Internet);
		assert!(SIGN_IN_PAGE.starts_with("http://"), "a portal can only answer a plain address");

	}

	#[test]
	fn windows_five_bars_become_the_symbols_steps() {

		let Steps: Vec<u8> = (0..=5).map(wifi_steps).collect();
		assert_eq!(Steps, vec![0, 1, 1, 2, 2, 3]);
		assert_eq!(wifi_steps(200), 3, "a value out of range is full, not a panic");

	}

	#[test]
	fn adapter_types_are_told_apart() {

		assert_eq!(link_of_iana(6), "ethernet");
		assert_eq!(link_of_iana(71), "wifi");
		assert_eq!(link_of_iana(243), "cellular");
		assert_eq!(link_of_iana(131), "other");
		assert_eq!(link_of_iana(53), "other");
		assert_eq!(link_of_iana(0), "other");

	}

	#[test]
	fn a_tunnel_stands_on_the_first_real_link() {

		assert_eq!(physical_at(&[(Link::Other, true), (Link::Ethernet, true)]), Some(1));
		assert_eq!(physical_at(&[(Link::Other, true), (Link::WiFi { name: "x".into(), bars: 4 }, true)]), Some(1));
		assert_eq!(physical_at(&[(Link::Disconnected, false), (Link::Ethernet, false)]), Some(1));
		assert_eq!(physical_at(&[(Link::Ethernet, false), (Link::WiFi { name: "x".into(), bars: 4 }, true)]), Some(1));
		assert_eq!(physical_at(&[(Link::Other, true)]), None);
		assert_eq!(physical_at(&[(Link::Other, true), (Link::Cellular, true)]), None);
		assert_eq!(physical_at(&[]), None);

	}
}
