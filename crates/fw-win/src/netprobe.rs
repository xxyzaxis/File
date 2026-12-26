use std::collections::HashMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ASK_FOR: Duration = Duration::from_secs(2);
const KEEP_SILENT: Duration = Duration::from_secs(5);
const KEEP_ANSWERED: Duration = Duration::from_secs(60);
const PORTS: [u16; 2] = [445, 139];

static SEEN: Mutex<Option<HashMap<String, (Instant, bool)>>> = Mutex::new(None);

pub fn server_of(P: &Path) -> Option<String> {

	let S = P.to_string_lossy();
	let Unc = if let Some(Rest) = S.strip_prefix(r"\\?\UNC\") {
		Rest.to_string()
	} else if S.starts_with(r"\\?\") || S.starts_with(r"\\.\") {
		drive_target(S.get(4..)?)?
	} else if let Some(Rest) = S.strip_prefix(r"\\") {
		Rest.to_string()
	} else {
		drive_target(&S)?
	};
	let Server = Unc.split(['\\', '/']).next()?.to_string();
	worth_asking(&Server).then_some(Server)

}

fn worth_asking(Server: &str) -> bool {

	let Low = Server.to_ascii_lowercase();
	!(Low.is_empty()
		|| Low.contains('@')
		|| matches!(Low.as_str(), "wsl$" | "wsl.localhost" | "tsclient" | "localhost" | "127.0.0.1" | "::1" | "." | "?"))

}

fn drive_target(S: &str) -> Option<String> {

	let B = S.as_bytes();
	if B.len() < 2 || B[1] != b':' || !B[0].is_ascii_alphabetic() {
		return None;
	}
	use windows::Win32::NetworkManagement::WNet::WNetGetConnectionW;
	use windows::core::PCWSTR;
	let Local = crate::wide::wide(format!("{}:", B[0] as char));
	let mut Buf = vec![0u16; 1024];
	let mut Len = Buf.len() as u32;
	if !smb_drive(B[0] as char) {
		return None;
	}
	let R = unsafe { WNetGetConnectionW(PCWSTR(Local.as_ptr()), Some(windows::core::PWSTR(Buf.as_mut_ptr())), &mut Len) };
	if R.0 != 0 {
		return None;
	}
	let Remote = crate::wide::from_wide(&Buf);
	Remote.strip_prefix(r"\\").map(str::to_string)

}

fn smb_drive(Letter: char) -> bool {

	use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
	use windows::core::PCWSTR;
	let Name = crate::wide::wide(format!("{Letter}:"));
	let mut Buf = vec![0u16; 1024];
	let N = unsafe { QueryDosDeviceW(PCWSTR(Name.as_ptr()), Some(&mut Buf)) } as usize;
	N == 0 || smb_device(&crate::wide::from_wide(&Buf[..N.min(Buf.len())]))

}

fn smb_device(Target: &str) -> bool {
	Target.to_ascii_lowercase().starts_with(r"\device\lanmanredirector")
}

pub fn answers(Server: &str) -> bool {
	answers_by(Server, tcp)
}

type Connect = fn(std::net::SocketAddr, Duration) -> bool;

fn tcp(Addr: std::net::SocketAddr, Limit: Duration) -> bool {
	TcpStream::connect_timeout(&Addr, Limit).is_ok()
}

fn answers_by(Server: &str, Connect: Connect) -> bool {

	let Key = Server.to_ascii_lowercase();
	if let Some((At, IsOk)) = SEEN.lock().unwrap().as_ref().and_then(|M| M.get(&Key).copied()) {
		if At.elapsed() < if IsOk { KEEP_ANSWERED } else { KEEP_SILENT } {
			return IsOk;
		}
	}
	let IsOk = ask(Server, Connect);
	SEEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(Key, (Instant::now(), IsOk));
	if !IsOk {
		log::info!("netprobe: {Server} did not answer within {ASK_FOR:?}");
	}
	IsOk

}

fn ask(Server: &str, Connect: Connect) -> bool {

	let (Tx, Rx) = std::sync::mpsc::channel();
	let Host = Server.to_string();
	let Named = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
	let NamedThere = Named.clone();
	std::thread::spawn(move || {
		let Addrs: Vec<_> = match (Host.as_str(), PORTS[0]).to_socket_addrs() {
			Ok(a) => a.collect(),
			Err(_) => {
				let _ = Tx.send(true);
				return;
			}
		};
		NamedThere.store(true, std::sync::atomic::Ordering::Relaxed);
		let Candidates: Vec<std::net::SocketAddr> = PORTS
			.iter()
			.flat_map(|&Port| Addrs.iter().map(move |a| std::net::SocketAddr::new(a.ip(), Port)))
			.collect();
		let _ = Tx.send(any_answers(Candidates, ASK_FOR, Connect));
	});
	Rx.recv_timeout(ASK_FOR * 2 + Duration::from_millis(200)).unwrap_or_else(|_| !Named.load(std::sync::atomic::Ordering::Relaxed))

}

fn any_answers(Candidates: Vec<std::net::SocketAddr>, Limit: Duration, Connect: Connect) -> bool {

	if Candidates.is_empty() || Limit.is_zero() {
		return false;
	}
	let (Tx, Rx) = std::sync::mpsc::channel();
	let N = Candidates.len();
	for a in Candidates {
		let Tx = Tx.clone();
		std::thread::spawn(move || {
			let _ = Tx.send(Connect(a, Limit));
		});
	}
	drop(Tx);
	let Until = Instant::now() + Limit;
	for _ in 0..N {
		match Rx.recv_timeout(Until.saturating_duration_since(Instant::now())) {
			Ok(true) => return true,
			Ok(false) => {}
			Err(_) => return false,
		}
	}
	false

}

const KEEP_ROUTER: Duration = Duration::from_secs(300);

static ROUTERS: Mutex<Option<HashMap<String, (Instant, bool)>>> = Mutex::new(None);

pub fn on_router_share(P: &Path) -> bool {
	crate::localized::is_network(P) && server_of(P).is_some_and(|S| is_router(&S))
}

fn is_router(Server: &str) -> bool {

	let Key = Server.to_ascii_lowercase();
	if let Some((At, Router)) = ROUTERS.lock().unwrap().as_ref().and_then(|M| M.get(&Key).copied())
		&& At.elapsed() < KEEP_ROUTER
	{
		return Router;
	}
	let Addrs: Vec<std::net::IpAddr> = match Server.parse::<std::net::IpAddr>() {
		Ok(Ip) => vec![Ip],
		Err(_) => (Server, PORTS[0]).to_socket_addrs().map(|a| a.map(|S| S.ip()).collect()).unwrap_or_default(),
	};
	let Router = !Addrs.is_empty() && on_a_gateway(&Addrs, &gateways());
	if Router {
		log::info!("netprobe: {Server} is this PC's gateway: compressed sizes are not asked of its share");
	}
	ROUTERS.lock().unwrap().get_or_insert_with(HashMap::new).insert(Key, (Instant::now(), Router));
	Router

}

fn on_a_gateway(Addrs: &[std::net::IpAddr], Gateways: &[std::net::IpAddr]) -> bool {
	Addrs
		.iter()
		.map(|a| a.to_canonical())
		.filter(|a| !a.is_unspecified() && !a.is_loopback())
		.any(|a| Gateways.iter().any(|G| G.to_canonical() == a))
}

fn gateways() -> Vec<std::net::IpAddr> {

	use windows::Win32::NetworkManagement::IpHelper::{GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH};
	let Flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
	let mut Size = 16 * 1024u32;
	let mut Table: Vec<u64> = Vec::new();
	for _ in 0..4 {
		Table = vec![0u64; (Size as usize).div_ceil(8)];
		let Code = unsafe { GetAdaptersAddresses(0, Flags, None, Some(Table.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH), &mut Size) };
		match Code {
			0 => break,
			111 => continue,
			_ => return Vec::new(),
		}
	}
	let mut Out = Vec::new();
	unsafe {
		let mut At = Table.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
		while let Some(a) = At.as_ref() {
			At = a.Next;
			let mut G = a.FirstGatewayAddress;
			while let Some(Gw) = G.as_ref() {
				Out.extend(crate::sysstatus::network::ip_of(&Gw.Address));
				G = Gw.Next;
			}
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_server_on_a_gateway_is_a_router() {

		let Ip = |S: &str| S.parse::<std::net::IpAddr>().unwrap();
		let Gws = [Ip("192.168.0.1"), Ip("fe80::1")];
		assert!(on_a_gateway(&[Ip("192.168.0.1")], &Gws));
		assert!(on_a_gateway(&[Ip("fe80::2"), Ip("192.168.0.1")], &Gws));
		assert!(on_a_gateway(&[Ip("::ffff:192.168.0.1")], &Gws));
		assert!(!on_a_gateway(&[Ip("192.168.0.20")], &Gws));
		assert!(!on_a_gateway(&[], &Gws));
		assert!(!on_a_gateway(&[Ip("192.168.0.1")], &[]));
		assert!(!on_a_gateway(&[Ip("0.0.0.0")], &[Ip("0.0.0.0")]));

	}

	#[test]
	fn a_router_share_is_never_asked_for_a_files_compressed_size() {

		ROUTERS.lock().unwrap().get_or_insert_with(HashMap::new).insert("192.0.2.80".into(), (Instant::now(), true));
		let F = Path::new(r"\\192.0.2.80\usb\music.zip");
		assert!(on_router_share(F));
		let Asked = Instant::now();
		assert_eq!(crate::fileinfo::held_bytes(F), None);
		assert!(Asked.elapsed() < Duration::from_secs(1), "the share was asked");
		assert!(!is_router("192.0.2.77"));
		assert!(!on_router_share(Path::new(r"C:\Windows\explorer.exe")));

	}

	#[test]
	fn servers_are_taken_from_unc_paths_and_redirectors_are_left_alone() {

		assert_eq!(server_of(Path::new(r"\\nas\media\films")), Some("nas".into()));
		assert_eq!(server_of(Path::new(r"\\?\UNC\192.168.1.20\share")), Some("192.168.1.20".into()));
		assert_eq!(server_of(Path::new(r"\\wsl$\Ubuntu\home")), None);
		assert_eq!(server_of(Path::new(r"\\wsl.localhost\Ubuntu")), None);
		assert_eq!(server_of(Path::new(r"\\tsclient\C")), None);
		assert_eq!(server_of(Path::new(r"\\files.example.com@SSL\DavWWWRoot")), None);
		assert_eq!(server_of(Path::new(r"\\localhost\c$")), None);
		assert_eq!(server_of(Path::new(r"\\?\C:\Windows")), None);
		assert_eq!(server_of(Path::new(r"C:\Windows")), None);

	}

	#[test]
	fn only_a_drive_of_the_smb_redirector_has_a_server_to_ask() {

		assert!(smb_device(r"\Device\LanmanRedirector\;Z:0000000000012345\nas\media"));
		assert!(!smb_device(r"\Device\WinFsp.Mup\;X:\Filen\Filen"));
		assert!(!smb_device(r"\Device\WebDavRedirector\;W:0000000000012345\files.example.com@SSL\DavWWWRoot"));
		assert!(!smb_device(r"\Device\HarddiskVolume3"));
		assert!(!smb_drive('C'));

	}

	fn silent(_: std::net::SocketAddr, Limit: Duration) -> bool {

		std::thread::sleep(Limit);
		false

	}

	fn silent_or_tcp(a: std::net::SocketAddr, Limit: Duration) -> bool {
		if a.ip() == std::net::Ipv4Addr::new(10, 255, 255, 1) { silent(a, Limit) } else { tcp(a, Limit) }
	}

	#[test]
	fn an_address_that_never_answers_does_not_hide_one_that_does() {

		let Listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let Port = Listener.local_addr().unwrap().port();
		let SilentAddr: std::net::SocketAddr = format!("10.255.255.1:{Port}").parse().unwrap();
		let Open: std::net::SocketAddr = format!("127.0.0.1:{Port}").parse().unwrap();
		let T = Instant::now();
		assert!(any_answers(vec![SilentAddr, Open], Duration::from_millis(1500), silent_or_tcp));
		assert!(T.elapsed() < Duration::from_millis(1000), "took {:?}", T.elapsed());
		drop(Listener);
		assert!(!any_answers(vec![SilentAddr], Duration::from_millis(300), silent_or_tcp));

	}

	#[test]
	fn a_name_no_machine_has_is_not_a_silent_server() {

		let T = Instant::now();
		assert!(answers("fw-no-such-machine-zq7"));
		assert!(T.elapsed() < ASK_FOR + Duration::from_millis(800), "took {:?}", T.elapsed());

	}

	#[test]
	fn a_connection_close_to_the_limit_still_answers_through_ask() {

		let T = Instant::now();
		assert!(ask("192.0.2.1", |_, limit| {
			std::thread::sleep(limit.saturating_sub(Duration::from_millis(100)));
			true
		}));
		assert!(T.elapsed() < ASK_FOR + Duration::from_millis(500), "took {:?}", T.elapsed());

	}

	#[test]
	fn a_server_nobody_answers_is_told_within_the_limit() {

		let T = Instant::now();
		assert!(!answers_by("192.0.2.1", silent));
		assert!(T.elapsed() < ASK_FOR + Duration::from_millis(500), "took {:?}", T.elapsed());
		let T = Instant::now();
		assert!(!answers_by("192.0.2.1", silent));
		assert!(T.elapsed() < Duration::from_millis(50));

	}
}
