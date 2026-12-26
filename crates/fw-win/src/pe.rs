use std::io::Read;
use std::path::Path;

use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerLanguageNameW, VerQueryValueW};
use windows::core::{HSTRING, PCWSTR};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct PeInfo {
	pub arch: &'static str,
	pub version: Option<String>,
	pub product: Option<String>,
	pub company: Option<String>,
	pub description: Option<String>,
	pub product_version: Option<String>,
	/// LegalCopyright.
	pub copyright: Option<String>,
	pub original_filename: Option<String>,
	pub language: Option<String>,
	pub trademarks: Option<String>,
	pub internal_name: Option<String>,
}

fn machine_name(M: u16) -> &'static str {
	match M {
		0x8664 => "x64",
		0x014c => "x86",
		0xaa64 => "ARM64",
		0x01c4 => "ARM",
		0xa641 => "ARM64EC",
		0x0200 => "IA-64",
		_ => "?",
	}
}

fn machine(Head: &[u8]) -> Option<u16> {

	if Head.len() < 0x40 || &Head[..2] != b"MZ" {
		return None;
	}
	let Off = u32::from_le_bytes(Head[0x3c..0x40].try_into().ok()?) as usize;
	let Sig = Head.get(Off..Off + 6)?;
	if &Sig[..4] != b"PE\0\0" {
		return None;
	}
	Some(u16::from_le_bytes([Sig[4], Sig[5]]))

}

pub fn info(path: &Path) -> Option<PeInfo> {

	let mut Head = vec![0u8; 4096];
	let N = std::fs::File::open(path).ok()?.read(&mut Head).ok()?;
	let Arch = machine_name(machine(&Head[..N])?);
	let mut Out = PeInfo { arch: Arch, ..Default::default() };
	version_strings(path, &mut Out);
	Some(Out)

}

fn version_strings(path: &Path, Out: &mut PeInfo) {

	let Name = HSTRING::from(path.as_os_str());
	unsafe {
		let Size = GetFileVersionInfoSizeW(&Name, None);
		if Size == 0 {
			return;
		}
		let mut Buf = vec![0u8; Size as usize];
		if GetFileVersionInfoW(&Name, None, Size, Buf.as_mut_ptr().cast()).is_err() {
			return;
		}
		let Query = |Sub: &str| -> Option<(*const u8, u32)> {
			let Q = HSTRING::from(Sub);
			let mut P: *mut core::ffi::c_void = std::ptr::null_mut();
			let mut Len = 0u32;
			VerQueryValueW(Buf.as_ptr().cast(), PCWSTR(Q.as_ptr()), &mut P, &mut Len).as_bool().then_some((P as *const u8, Len))
		};
		if let Some((P, Len)) = Query("\\") {
			if Len as usize >= 52 {
				let F = std::slice::from_raw_parts(P, 52);
				let Ms = u32::from_le_bytes(F[8..12].try_into().unwrap());
				let Ls = u32::from_le_bytes(F[12..16].try_into().unwrap());
				Out.version = Some(format!("{}.{}.{}.{}", Ms >> 16, Ms & 0xffff, Ls >> 16, Ls & 0xffff));
			}
		}
		let Translation = Query("\\VarFileInfo\\Translation").filter(|(_, Len)| *Len >= 4).map(|(P, _)| {
			let T = std::slice::from_raw_parts(P, 4);
			(u16::from_le_bytes([T[0], T[1]]), u16::from_le_bytes([T[2], T[3]]))
		});
		let Lang = Translation.map(|(L, Cp)| format!("{L:04x}{Cp:04x}")).unwrap_or_else(|| "040904b0".into());
		if let Some((L, _)) = Translation {
			let mut Name = [0u16; 128];
			let N = VerLanguageNameW(L as u32, &mut Name) as usize;
			if N > 0 {
				Out.language = Some(String::from_utf16_lossy(&Name[..N.min(Name.len())]).trim_end_matches('\0').to_string()).filter(|S| !S.is_empty());
			}
		}
		let Text = |Key: &str| -> Option<String> {
			let (P, Len) = Query(&format!("\\StringFileInfo\\{Lang}\\{Key}"))?;
			let W = std::slice::from_raw_parts(P as *const u16, Len as usize);
			let S = String::from_utf16_lossy(W).trim_end_matches('\0').trim().to_string();
			(!S.is_empty()).then_some(S)
		};
		Out.product = Text("ProductName");
		Out.company = Text("CompanyName");
		Out.description = Text("FileDescription");
		Out.product_version = Text("ProductVersion");
		Out.copyright = Text("LegalCopyright");
		Out.original_filename = Text("OriginalFilename");
		Out.trademarks = Text("LegalTrademarks");
		Out.internal_name = Text("InternalName");
	}

}

#[cfg(test)]
mod tests {
	#[test]
	fn reads_notepad() {

		let P = std::path::Path::new(r"C:\Windows\System32\notepad.exe");
		if !P.exists() {
			return;
		}
		let I = super::info(P).expect("notepad is a PE image");
		assert_ne!(I.arch, "?");
		assert!(I.version.is_some());
		assert!(I.company.as_deref().unwrap_or("").contains("Microsoft"), "{I:?}");

	}

	#[test]
	fn reads_extra_version_fields() {

		let P = std::path::Path::new(r"C:\Windows\System32\cmd.exe");
		if !P.exists() {
			return;
		}
		let I = super::info(P).expect("cmd is a PE image");
		assert!(!I.copyright.as_deref().unwrap_or("").is_empty(), "{I:?}");
		assert!(I.company.as_deref().unwrap_or("").contains("Microsoft"), "{I:?}");
		assert!(I.language.is_some(), "{I:?}");
		assert!(I.product_version.is_some(), "{I:?}");
		assert!(I.original_filename.is_some(), "{I:?}");

	}

	#[test]
	fn non_pe_is_none() {

		assert_eq!(super::machine(b"hello"), None);
		let mut H = vec![0u8; 0x100];
		H[..2].copy_from_slice(b"MZ");
		H[0x3c] = 0x80;
		H[0x80..0x86].copy_from_slice(b"PE\0\0\x64\x86");
		assert_eq!(super::machine(&H), Some(0x8664));

	}
}
