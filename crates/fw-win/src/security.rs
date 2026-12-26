use std::collections::HashMap;
use std::path::Path;

use anyhow::{Result, anyhow};
use windows::Win32::Foundation::{HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::NetworkManagement::NetManagement::{NetApiBufferFree, NetUserGetInfo, USER_INFO_10};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT};
use windows::Win32::Security::{
	ACL, DACL_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorControl, LookupAccountSidW, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
	PSID, SID_NAME_USE, SidTypeUser,
};
use windows::core::{PCWSTR, PWSTR};

use crate::wide::{from_wide, wide};

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
	pub name: String,
	pub sid: String,
	pub allow: u32,
	pub deny: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Security {
	pub owner: Option<String>,
	pub entries: Vec<Entry>,
	pub null_dacl: bool,
	pub protected: bool,
}

unsafe fn sid_string(Sid: PSID) -> Option<String> {

	let mut P = PWSTR::null();
	unsafe {
		ConvertSidToStringSidW(Sid, &mut P).ok()?;
		let s = from_wide(std::slice::from_raw_parts(P.0, wcslen(P.0)));
		let _ = LocalFree(Some(HLOCAL(P.0.cast())));
		Some(s)
	}

}

unsafe fn wcslen(P: *const u16) -> usize {

	let mut N = 0;
	unsafe {
		while *P.add(N) != 0 {
			N += 1;
		}
	}
	N

}

unsafe fn display_name(Sid: PSID, SidText: &str) -> String {

	let mut Name = vec![0u16; 256];
	let mut Domain = vec![0u16; 256];
	let (mut Nl, mut Dl) = (Name.len() as u32, Domain.len() as u32);
	let mut Kind = SID_NAME_USE(0);
	let IsOk = unsafe { LookupAccountSidW(PCWSTR::null(), Sid, Some(PWSTR(Name.as_mut_ptr())), &mut Nl, Some(PWSTR(Domain.as_mut_ptr())), &mut Dl, &mut Kind) };
	if IsOk.is_err() {
		return SidText.to_string();
	}
	let Name = from_wide(&Name);
	let Domain = from_wide(&Domain);
	if Name.is_empty() {
		return SidText.to_string();
	}
	if Domain.is_empty() || Domain.eq_ignore_ascii_case("NT AUTHORITY") || Domain.eq_ignore_ascii_case("NT SERVICE") || Domain.eq_ignore_ascii_case("Window Manager") {
		return Name;
	}
	let Computer = std::env::var("COMPUTERNAME").unwrap_or_default();
	let ShownDomain = if Domain.eq_ignore_ascii_case("BUILTIN") && !Computer.is_empty() { Computer.clone() } else { Domain.clone() };
	let mut First = Name.clone();
	if Kind == SidTypeUser && Domain.eq_ignore_ascii_case(&Computer) {
		if let Some(Full) = unsafe { local_full_name(&Name) } {
			First = Full;
		}
	}
	format!("{First} ({ShownDomain}\\{Name})")

}

unsafe fn local_full_name(User: &str) -> Option<String> {

	let U = wide(User);
	let mut Buf: *mut u8 = std::ptr::null_mut();
	unsafe {
		if NetUserGetInfo(PCWSTR::null(), PCWSTR(U.as_ptr()), 10, &mut Buf) != 0 || Buf.is_null() {
			return None;
		}
		let Info = &*(Buf as *const USER_INFO_10);
		let Full = if Info.usri10_full_name.is_null() { String::new() } else { from_wide(std::slice::from_raw_parts(Info.usri10_full_name.0, wcslen(Info.usri10_full_name.0))) };
		let _ = NetApiBufferFree(Some(Buf.cast()));
		let Full = Full.trim().to_string();
		(!Full.is_empty()).then_some(Full)
	}

}

pub fn owner_sid(path: &Path) -> Option<String> {

	let Name = wide(path);
	let mut Owner = PSID::default();
	let mut Sd = PSECURITY_DESCRIPTOR::default();
	unsafe {
		let R: WIN32_ERROR = GetNamedSecurityInfoW(PCWSTR(Name.as_ptr()), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut Owner), None, None, None, &mut Sd);
		if R.0 != 0 {
			return None;
		}
		let out = if Owner.0.is_null() { None } else { sid_string(Owner) };
		let _ = LocalFree(Some(HLOCAL(Sd.0)));
		out
	}

}

pub fn read(path: &Path) -> Result<Security> {

	let Name = wide(path);
	let mut Owner = PSID::default();
	let mut Dacl: *mut ACL = std::ptr::null_mut();
	let mut Sd = PSECURITY_DESCRIPTOR::default();
	unsafe {
		let R: WIN32_ERROR = GetNamedSecurityInfoW(PCWSTR(Name.as_ptr()), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, Some(&mut Owner), None, Some(&mut Dacl), None, &mut Sd);
		if R.0 != 0 {
			return Err(anyhow!("could not read the permissions (error {})", R.0));
		}
		let out = read_descriptor(Owner, Dacl, Sd);
		let _ = LocalFree(Some(HLOCAL(Sd.0)));
		Ok(out)
	}

}

unsafe fn read_descriptor(Owner: PSID, Dacl: *mut ACL, Sd: PSECURITY_DESCRIPTOR) -> Security {

	let mut out = Security::default();
	let mut Names: HashMap<String, String> = HashMap::new();
	let mut Resolve = |Sid: PSID| -> Option<(String, String)> {
		let Text = unsafe { sid_string(Sid)? };
		let Shown = Names.entry(Text.clone()).or_insert_with(|| unsafe { display_name(Sid, &Text) }).clone();
		Some((Text, Shown))
	};
	if !Owner.0.is_null() {
		out.owner = Resolve(Owner).map(|(_, N)| N);
	}
	let mut Control = 0u16;
	let mut Rev = 0u32;
	if unsafe { GetSecurityDescriptorControl(Sd, &mut Control, &mut Rev) }.is_ok() {
		out.protected = Control & 0x1000u16 != 0;
	}
	if Dacl.is_null() {
		out.null_dacl = true;
		return out;
	}
	let Count = unsafe { (*Dacl).AceCount };
	let mut Index: HashMap<String, usize> = HashMap::new();
	for I in 0..Count as u32 {
		let mut P: *mut core::ffi::c_void = std::ptr::null_mut();
		if unsafe { GetAce(Dacl, I, &mut P) }.is_err() || P.is_null() {
			continue;
		}
		let (Ty, Flags) = unsafe { ((*(P as *const u8)), *(P as *const u8).add(1)) };
		if (Ty != 0u8 && Ty != 1u8) || Flags & 0x08u8 != 0 {
			continue;
		}
		let Mask = unsafe { *((P as *const u8).add(4) as *const u32) };
		let Sid = PSID(unsafe { (P as *mut u8).add(8) }.cast());
		let Some((Text, Shown)) = Resolve(Sid) else { continue };
		let At = *Index.entry(Text.clone()).or_insert_with(|| {
			out.entries.push(Entry { name: Shown, sid: Text, allow: 0, deny: 0 });
			out.entries.len() - 1
		});
		if Ty == 0u8 {
			out.entries[At].allow |= Mask;
		} else {
			out.entries[At].deny |= Mask;
		}
	}
	out

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Right {
	Full,
	Modify,
	ReadExecute,
	List,
	Read,
	Write,
	Special,
}

pub const RIGHTS: [Right; 7] = [Right::Full, Right::Modify, Right::ReadExecute, Right::List, Right::Read, Right::Write, Right::Special];

const MODIFY: u32 = 0x0012_0089u32 | 0x0012_0116u32 | 0x0012_00A0u32 | 0x0001_0000u32;

fn map_generic(Mask: u32) -> u32 {

	let mut M = Mask & !(0x8000_0000u32 | 0x4000_0000u32 | 0x2000_0000u32 | 0x1000_0000u32);
	if Mask & 0x8000_0000u32 != 0 {
		M |= 0x0012_0089u32;
	}
	if Mask & 0x4000_0000u32 != 0 {
		M |= 0x0012_0116u32;
	}
	if Mask & 0x2000_0000u32 != 0 {
		M |= 0x0012_00A0u32;
	}
	if Mask & 0x1000_0000u32 != 0 {
		M |= 0x001F_01FFu32;
	}
	M

}

pub fn ticks(Mask: u32, IsDir: bool) -> Vec<Right> {

	let M = map_generic(Mask);
	let Has = |Bits: u32| M & Bits == Bits;
	let mut out = Vec::new();
	let mut covered = 0u32;
	macro_rules! add {
		($r:expr, $bits:expr) => {{
			out.push($r);
			covered |= $bits;
		}};
	}
	if Has(0x001F_01FFu32) {
		add!(Right::Full, 0x001F_01FFu32);
	}
	if Has(MODIFY) {
		add!(Right::Modify, MODIFY);
	}
	if Has(0x0012_0089u32 | 0x0012_00A0u32) {
		add!(Right::ReadExecute, 0x0012_0089u32 | 0x0012_00A0u32);
		if IsDir {
			out.push(Right::List);
		}
	}
	if Has(0x0012_0089u32) {
		add!(Right::Read, 0x0012_0089u32);
	}
	if Has(0x0012_0116u32) {
		add!(Right::Write, 0x0012_0116u32);
	}
	if M & !covered != 0 {
		out.push(Right::Special);
	}
	out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn truth_table() {

		let All = vec![Right::Full, Right::Modify, Right::ReadExecute, Right::Read, Right::Write];
		assert_eq!(ticks(0x1F01FF, false), All);
		assert_eq!(ticks(0x1F01FF, true), vec![Right::Full, Right::Modify, Right::ReadExecute, Right::List, Right::Read, Right::Write]);
		assert_eq!(ticks(0x1301BF, false), vec![Right::Modify, Right::ReadExecute, Right::Read, Right::Write]);
		assert_eq!(ticks(0x1200A9, false), vec![Right::ReadExecute, Right::Read]);
		assert_eq!(ticks(0x1200A9, true), vec![Right::ReadExecute, Right::List, Right::Read]);
		assert_eq!(ticks(0x120089, false), vec![Right::Read]);
		assert_eq!(ticks(0x120116, false), vec![Right::Write]);
		assert_eq!(ticks(0, false), vec![]);

	}

	#[test]
	fn generic_bits_are_mapped() {

		assert_eq!(ticks(0x1000_0000u32, false), ticks(0x001F_01FFu32, false));
		assert_eq!(ticks(0x8000_0000u32, false), vec![Right::Read]);
		assert_eq!(ticks(0x8000_0000u32 | 0x2000_0000u32, true), vec![Right::ReadExecute, Right::List, Right::Read]);
		assert_eq!(ticks(0x4000_0000u32, false), vec![Right::Write]);

	}

	#[test]
	fn leftover_bits_are_special() {

		assert_eq!(ticks(0x40000, false), vec![Right::Special]);
		assert_eq!(ticks(0x120089 | 0x80000, false), vec![Right::Read, Right::Special]);
		assert_eq!(ticks(0x1301BF | 0x40, true), vec![Right::Modify, Right::ReadExecute, Right::List, Right::Read, Right::Write, Right::Special]);

	}

	#[test]
	fn reads_a_temp_file() {

		let Dir = std::env::temp_dir().join(format!("fw-sec-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("x.txt");
		std::fs::write(&F, b"hi").unwrap();
		let s = read(&F).expect("own temp file is readable");
		let _ = std::fs::remove_dir_all(&Dir);
		assert!(s.owner.is_some(), "{s:?}");
		assert!(!s.entries.is_empty(), "{s:?}");
		let User = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
		assert!(
			s.entries.iter().any(|e| {
				let n = e.name.to_lowercase();
				n.contains("administrators") || n.contains("system") || (!User.is_empty() && n.contains(&User))
			}),
			"{s:?}"
		);
		assert!(s.entries.iter().all(|e| e.sid.starts_with("S-1-")));

	}

	#[test]
	fn missing_file_is_an_error() {
		assert!(read(Path::new(r"C:\definitely\not\here.txt")).is_err());
	}
}
