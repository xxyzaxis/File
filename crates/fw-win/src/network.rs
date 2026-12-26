use std::path::{Path, PathBuf};

use windows::Win32::NetworkManagement::NetManagement::NetApiBufferFree;
use windows::Win32::Storage::FileSystem::{NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_PRINTQ, STYPE_SPECIAL};
use windows::core::PCWSTR;

use crate::wide::wide;

const MAX_PREFERRED_LENGTH: u32 = u32::MAX;

pub fn server_root(path: &Path) -> Option<String> {

	let S = path.to_str()?;
	let Rest = S.strip_prefix(r"\\")?;
	if Rest.starts_with('?') || Rest.starts_with('.') {
		return None;
	}
	let Rest = Rest.trim_end_matches('\\');
	(!Rest.is_empty() && !Rest.contains('\\')).then(|| Rest.to_string())

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
	pub name: String,
	pub remark: String,
	pub printer: bool,
}

pub fn shares(Server: &str) -> std::io::Result<Vec<Share>> {
	match list_shares(Server) {
		Err(E) if connect_ipc(Server) => list_shares(Server).map_err(|_| E),
		R => R,
	}
}

fn connect_ipc(Server: &str) -> bool {

	use windows::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_ANY, WNetAddConnection2W};
	let mut Remote = wide(format!(r"\\{Server}\IPC$"));
	let Res = NETRESOURCEW { dwType: RESOURCETYPE_ANY, lpRemoteName: windows::core::PWSTR(Remote.as_mut_ptr()), ..Default::default() };
	let Rc = unsafe { WNetAddConnection2W(&Res, PCWSTR::null(), PCWSTR::null(), CONNECT_TEMPORARY | CONNECT_INTERACTIVE) };
	if Rc.0 != 0 {
		log::info!("shares: connecting to {Server} failed ({})", Rc.0);
	}
	Rc.0 == 0

}

fn share_kind(Ty: u32) -> Option<bool> {

	if Ty & STYPE_SPECIAL.0 != 0 {
		return None;
	}
	match Ty & !STYPE_SPECIAL.0 {
		T if T == STYPE_DISKTREE.0 => Some(false),
		T if T == STYPE_PRINTQ.0 => Some(true),
		_ => None,
	}

}

fn list_shares(Server: &str) -> std::io::Result<Vec<Share>> {

	let W = wide(format!(r"\\{Server}"));
	let mut Out = Vec::new();
	let mut Resume: u32 = 0;
	loop {
		let mut Buf: *mut u8 = std::ptr::null_mut();
		let (mut Read, mut Total) = (0u32, 0u32);
		let Rc = unsafe {
			NetShareEnum(PCWSTR(W.as_ptr()), 1, &mut Buf, MAX_PREFERRED_LENGTH, &mut Read, &mut Total, Some(&mut Resume))
		};
		if Rc != 0 && Rc != 234u32 {
			if !Buf.is_null() {
				unsafe { NetApiBufferFree(Some(Buf as *const _)) };
			}
			return Err(std::io::Error::from_raw_os_error(Rc as i32));
		}
		if !Buf.is_null() {
			let Items = unsafe { std::slice::from_raw_parts(Buf as *const SHARE_INFO_1, Read as usize) };
			for It in Items {
				let Some(Printer) = share_kind(It.shi1_type.0) else { continue };
				let Name = unsafe { It.shi1_netname.to_string() }.unwrap_or_default();
				if Name.is_empty() || Name.ends_with('$') {
					continue;
				}
				let Remark = if It.shi1_remark.is_null() { String::new() } else { unsafe { It.shi1_remark.to_string() }.unwrap_or_default() };
				Out.push(Share { name: Name, remark: Remark, printer: Printer });
			}
			unsafe { NetApiBufferFree(Some(Buf as *const _)) };
		}
		if Rc != 234u32 {
			break;
		}
	}
	Out.sort_by(|a, B| fw_core::sort::natural_cmp(&a.name, &B.name));
	Ok(Out)

}

pub fn network_shortcuts() -> Vec<(String, PathBuf)> {

	let Some(Dir) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Network Shortcuts")) else {
		return Vec::new();
	};
	let Ok(Rd) = std::fs::read_dir(Dir) else { return Vec::new() };
	let mut Out: Vec<(String, PathBuf)> = Rd
		.filter_map(|E| E.ok())
		.filter_map(|E| {
			let P = E.path();
			let Lnk = P.join("target.lnk");
			let Target = crate::shortcut::resolve(&Lnk).ok()?.target;
			if Target.as_os_str().is_empty() {
				return None;
			}
			Some((E.file_name().to_string_lossy().into_owned(), Target))
		})
		.collect();
	Out.sort_by(|a, B| fw_core::sort::natural_cmp(&a.0, &B.0));
	Out

}

pub fn restore_remembered_drives() -> Vec<(char, u32)> {

	type Restore = unsafe extern "system" fn(*mut std::ffi::c_void, *const u16, i32) -> u32;
	let Restore: Option<Restore> = unsafe {
		crate::load_system_dll(windows::core::w!("mpr.dll"))
			.ok()
			.and_then(|M| windows::Win32::System::LibraryLoader::GetProcAddress(M, windows::core::s!("WNetRestoreSingleConnectionW")))
			.map(|F| std::mem::transmute::<unsafe extern "system" fn() -> isize, Restore>(F))
	};
	let Some(Restore) = Restore else { return Vec::new() };
	let Remembered: Vec<char> = windows_registry::CURRENT_USER
		.open("Network")
		.and_then(|K| K.keys().map(|It| It.filter_map(|N| drive_letter_key(&N)).collect()))
		.unwrap_or_default();
	let Present = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
	Remembered
		.into_iter()
		.filter(|L| Present & (1 << (*L as u32 - 'A' as u32)) == 0)
		.map(|L| {
			let Device = wide(format!("{L}:"));
			(L, unsafe { Restore(std::ptr::null_mut(), Device.as_ptr(), 0) })
		})
		.collect()

}

fn drive_letter_key(Name: &str) -> Option<char> {

	let mut Chars = Name.chars();
	let c = Chars.next()?.to_ascii_uppercase();
	(Chars.next().is_none() && c.is_ascii_uppercase()).then_some(c)

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInPlace {
	Drive(char),
	Share(String),
}

pub fn sign_in_place(path: &Path) -> Option<SignInPlace> {

	let S = path.to_str()?;
	let S = S.strip_prefix(r"\\?\UNC\").map(|R| format!(r"\\{R}")).unwrap_or_else(|| S.strip_prefix(r"\\?\").unwrap_or(S).to_string());
	if let Some(Rest) = S.strip_prefix(r"\\") {
		let mut Parts = Rest.split('\\').filter(|P| !P.is_empty());
		let (Server, Share) = (Parts.next()?, Parts.next()?);
		if Server == "?" || Server == "." {
			return None;
		}
		return Some(SignInPlace::Share(format!(r"\\{Server}\{Share}")));
	}
	let B = S.as_bytes();
	(B.len() >= 2 && B[0].is_ascii_alphabetic() && B[1] == b':').then(|| SignInPlace::Drive(B[0].to_ascii_uppercase() as char))

}

pub fn sign_in_error(Text: &str) -> bool {
	[1326u32, 86, 1244].iter().any(|c| Text == crate::listing::ListError::Os(*c).to_string())
}

pub fn sign_in_wanted(path: &Path, Text: &str) -> bool {

	if sign_in_error(Text) {
		return true;
	}
	if let Some(SignInPlace::Drive(Letter)) = sign_in_place(path) {
		if crate::drives::waiting_mapping(Letter) {
			return true;
		}
	}
	if Text != crate::listing::ListError::AccessDenied.to_string() {
		return false;
	}
	match sign_in_place(path) {
		Some(SignInPlace::Share(Share)) => Share.rsplit('\\').next().is_some_and(|Name| Name.ends_with('$')),
		_ => false,
	}

}

pub fn sign_in(Place: &SignInPlace) -> bool {

	use windows::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_PROMPT, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_DISK, WNetAddConnection2W};
	match Place {
		SignInPlace::Drive(Letter) => {
			type Restore = unsafe extern "system" fn(*mut std::ffi::c_void, *const u16, i32) -> u32;
			let Restore: Option<Restore> = unsafe {
				crate::load_system_dll(windows::core::w!("mpr.dll"))
					.ok()
					.and_then(|M| windows::Win32::System::LibraryLoader::GetProcAddress(M, windows::core::s!("WNetRestoreSingleConnectionW")))
					.map(|F| std::mem::transmute::<unsafe extern "system" fn() -> isize, Restore>(F))
			};
			let Some(Restore) = Restore else { return false };
			let Device = wide(format!("{Letter}:"));
			let Rc = unsafe { Restore(std::ptr::null_mut(), Device.as_ptr(), 1) };
			log::info!("network: signing in to {Letter}: answered {Rc}");
			Rc == 0
		}
		SignInPlace::Share(Share) => {
			let mut Remote = wide(Share);
			let Res = NETRESOURCEW { dwType: RESOURCETYPE_DISK, lpRemoteName: windows::core::PWSTR(Remote.as_mut_ptr()), ..Default::default() };
			let Rc = unsafe { WNetAddConnection2W(&Res, PCWSTR::null(), PCWSTR::null(), CONNECT_TEMPORARY | CONNECT_INTERACTIVE | CONNECT_PROMPT) };
			log::info!("network: signing in to {Share}: answered {}", Rc.0);
			Rc.0 == 0
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_refused_folder_is_signed_in_at_its_share_or_its_drive() {

		assert_eq!(sign_in_place(Path::new(r"\\nas\media\films\2026")), Some(SignInPlace::Share(r"\\nas\media".into())));
		assert_eq!(sign_in_place(Path::new(r"\\?\UNC\nas\media\x")), Some(SignInPlace::Share(r"\\nas\media".into())));
		assert_eq!(sign_in_place(Path::new(r"\\nas")), None, "a server alone is no share");
		assert_eq!(sign_in_place(Path::new(r"z:\work")), Some(SignInPlace::Drive('Z')));
		assert_eq!(sign_in_place(Path::new(r"\\?\Z:\work")), Some(SignInPlace::Drive('Z')));

	}

	#[test]
	fn only_a_sign_in_refusal_asks_for_one() {

		use crate::listing::ListError;
		assert!(sign_in_error(&ListError::Os(1326).to_string()));
		assert!(sign_in_error(&ListError::Os(86).to_string()));
		assert!(sign_in_error(&ListError::Os(1244).to_string()));
		assert!(!sign_in_error(&ListError::Os(87).to_string()));
		assert!(!sign_in_error(&ListError::AccessDenied.to_string()));
		assert!(!sign_in_error(&ListError::NetworkPath.to_string()));

	}

	#[test]
	fn access_denied_in_an_admin_share_asks_for_a_sign_in() {

		use crate::listing::ListError;
		let Denied = ListError::AccessDenied.to_string();
		assert!(sign_in_wanted(Path::new(r"\\remotePC\c$"), &Denied));
		assert!(sign_in_wanted(Path::new(r"\\remotePC\c$\Users"), &Denied));
		assert!(!sign_in_wanted(Path::new(r"\\nas\media"), &Denied));
		assert!(!sign_in_wanted(Path::new(r"C:\Users"), &Denied));
		assert!(sign_in_wanted(Path::new(r"\\nas\media"), &ListError::Os(1326).to_string()));

	}

	#[test]
	fn server_root_parsing() {

		assert_eq!(server_root(Path::new(r"\\nas")), Some("nas".into()));
		assert_eq!(server_root(Path::new(r"\\nas\")), Some("nas".into()));
		assert_eq!(server_root(Path::new(r"\\nas\share")), None);
		assert_eq!(server_root(Path::new(r"\\?\C:\x")), None);
		assert_eq!(server_root(Path::new(r"C:\x")), None);

	}

	#[test]
	fn local_shares() {

		let R = shares("localhost");
		assert!(R.is_ok(), "{R:?}");
		eprintln!("{:?}", R.unwrap());
		eprintln!("{:?}", network_shortcuts());

	}
}

pub fn map_drive_dialog(Owner: isize) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::NetworkManagement::WNet::{RESOURCETYPE_DISK, WNetConnectionDialog};
	unsafe {
		let _ = WNetConnectionDialog(HWND(Owner as *mut _), RESOURCETYPE_DISK.0);
	}

}

pub fn disconnect_drive_dialog(Owner: isize) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::NetworkManagement::WNet::{RESOURCETYPE_DISK, WNetDisconnectDialog};
	unsafe {
		let _ = WNetDisconnectDialog(Some(HWND(Owner as *mut _)), RESOURCETYPE_DISK.0);
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkType {
	Wifi,
	Ethernet,
	Other,
}

pub fn lan_link() -> Option<(LinkType, u32)> {

	use windows::Win32::NetworkManagement::IpHelper::{GetBestInterface, GetIfEntry2, MIB_IF_ROW2};
	let mut Index = 0u32;
	if unsafe { GetBestInterface(u32::from_ne_bytes([8, 8, 8, 8]), &mut Index) } != 0 {
		return None;
	}
	let mut Row = MIB_IF_ROW2 { InterfaceIndex: Index, ..Default::default() };
	unsafe { GetIfEntry2(&mut Row) }.ok().ok()?;
	let Kind = match Row.Type {
		71 => LinkType::Wifi,
		6 => LinkType::Ethernet,
		_ => LinkType::Other,
	};
	let Bps = Row.TransmitLinkSpeed;
	(Bps != u64::MAX && Bps >= 1_000_000).then(|| (Kind, (Bps / 1_000_000).min(u64::from(u32::MAX)) as u32))

}

#[cfg(test)]
mod remembered_tests {
	#[test]
	fn only_a_single_letter_key_is_a_mapped_drive() {

		assert_eq!(super::drive_letter_key("Z"), Some('Z'));
		assert_eq!(super::drive_letter_key("z"), Some('Z'));
		assert_eq!(super::drive_letter_key("ZZ"), None);
		assert_eq!(super::drive_letter_key(""), None);
		assert_eq!(super::drive_letter_key("1"), None);

	}

	#[test]
	fn restoring_with_nothing_missing_does_nothing() {

		let Present = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
		for (L, _) in super::restore_remembered_drives() {
			assert_eq!(Present & (1 << (L as u32 - 'A' as u32)), 0, "{L}: was there already and was asked again");
		}

	}
}

#[cfg(test)]
mod share_tests {
	use super::*;

	#[test]
	fn disk_and_printer_shares_are_listed_others_not() {

		assert_eq!(share_kind(0), Some(false));
		assert_eq!(share_kind(1), Some(true));
		assert_eq!(share_kind(0x8000_0000), None);
		assert_eq!(share_kind(0x8000_0001), None);
		assert_eq!(share_kind(2), None);
		assert_eq!(share_kind(3), None);

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetCmd {
	SharingCenter,
	Adapters,
	Settings,
	AdvancedSharing,
	AddLocation,
}

pub fn net_command_line(c: NetCmd) -> (&'static str, &'static [&'static str]) {
	match c {
		NetCmd::SharingCenter => ("control.exe", &["/name", "Microsoft.NetworkAndSharingCenter"]),
		NetCmd::Adapters => ("control.exe", &["ncpa.cpl"]),
		NetCmd::Settings => ("explorer.exe", &["ms-settings:network"]),
		NetCmd::AdvancedSharing => ("explorer.exe", &["ms-settings:network-advancedsharing"]),
		NetCmd::AddLocation => ("rundll32.exe", &["shwebsvc.dll,AddNetPlaceRunDll"]),
	}
}

pub fn run_net_command(c: NetCmd) {

	let (Program, Args) = net_command_line(c);
	let System = crate::dock::taskmgr::system_dir();
	let path = if Program == "explorer.exe" { System.parent().unwrap_or(&System).join(Program) } else { System.join(Program) };
	std::thread::spawn(move || match std::process::Command::new(path).args(Args).spawn() {
		Ok(mut Child) => {
			let _ = Child.wait();
		}
		Err(E) => log::warn!("network menu: {Program} {Args:?}: {E}"),
	});

}

#[cfg(test)]
mod net_command_tests {
	use super::*;

	#[test]
	fn every_network_command_has_its_own_line() {

		let All = [NetCmd::SharingCenter, NetCmd::Adapters, NetCmd::Settings, NetCmd::AdvancedSharing, NetCmd::AddLocation];
		let Lines: Vec<_> = All.iter().map(|c| net_command_line(*c)).collect();
		for (I, a) in Lines.iter().enumerate() {
			assert!(!a.0.is_empty());
			for B in &Lines[I + 1..] {
				assert_ne!(a, B);
			}
		}
		assert_eq!(net_command_line(NetCmd::SharingCenter), ("control.exe", &["/name", "Microsoft.NetworkAndSharingCenter"][..]));
		assert_eq!(net_command_line(NetCmd::AdvancedSharing).1, &["ms-settings:network-advancedsharing"]);
		assert_eq!(net_command_line(NetCmd::AddLocation).1, &["shwebsvc.dll,AddNetPlaceRunDll"]);

	}
}
