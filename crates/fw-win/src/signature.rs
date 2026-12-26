use std::ffi::{CStr, c_void};
use std::path::Path;

use windows::Win32::Foundation::{FILETIME, HLOCAL, HWND, LocalFree};
use windows::Win32::Security::Cryptography::{
	CERT_CONTEXT, CERT_FIND_SUBJECT_CERT, CERT_INFO, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED, CERT_QUERY_CONTENT_TYPE_FLAGS, CERT_QUERY_FORMAT_FLAG_BINARY,
	CERT_QUERY_OBJECT_BLOB, CERT_QUERY_OBJECT_FILE, CMSG_CONTENT_PARAM, CMSG_SIGNER_INFO, CMSG_SIGNER_INFO_PARAM, CRYPT_DECODE_ALLOC_FLAG, CRYPT_INTEGER_BLOB,
	CertCloseStore, CertFindCertificateInStore, CertFreeCertificateContext, CertGetNameStringW, CryptDecodeObjectEx, CryptMsgClose, CryptMsgGetParam, CryptMsgOpenToDecode,
	CryptMsgUpdate, CryptQueryObject, HCERTSTORE, PKCS7_SIGNER_INFO, CRYPT_TIMESTAMP_INFO, TIMESTAMP_INFO, szOID_RSA_signingTime,
};
use windows::Win32::Security::WinTrust::{
	WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_NONE,
	WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE, WinVerifyTrust,
};
use windows::core::{PCSTR, PCWSTR};

use crate::wide::wide;

#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
	pub signer: String,
	pub issuer: String,
	pub digest: String,
	pub timestamp_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Signatures {
	pub list: Vec<Signature>,
	pub verdict: Result<(), String>,
}

impl Default for Signatures {
	fn default() -> Self {
		Signatures { list: Vec::new(), verdict: Ok(()) }
	}
}

impl Default for Signature {
	fn default() -> Self {
		Signature { signer: String::new(), issuer: String::new(), digest: String::new(), timestamp_ms: None }
	}
}

fn filetime_ms(Ft: FILETIME) -> i64 {

	let t = ((Ft.dwHighDateTime as i64) << 32) | Ft.dwLowDateTime as i64;
	(t - 116_444_736_000_000_000) / 10_000

}

fn digest_name(Oid: &str) -> String {
	match Oid {
		"2.16.840.1.101.3.4.2.1" | "2.16.840.1.101.3.4.2.1.0" => "sha256".into(),
		"1.3.14.3.2.26" => "sha1".into(),
		"2.16.840.1.101.3.4.2.2" => "sha384".into(),
		"2.16.840.1.101.3.4.2.3" => "sha512".into(),
		"1.2.840.113549.2.5" => "md5".into(),
		Other => Other.to_string(),
	}
}

fn verdict_text(Hr: i32) -> Result<(), String> {

	let Msg = match Hr as u32 {
		0 => return Ok(()),
		0x8009_6010 => "the signature does not match the file",
		0x800B_0109 | 0x800B_0112 => "the certificate is not trusted",
		0x800B_010D => "the certificate chains to a test root that is not trusted",
		0x800B_0101 => "the certificate has expired",
		0x800B_0100 => "the file has no signature",
		0x800B_010A => "the certificate chain could not be built",
		0x800B_0111 => "the signer is explicitly distrusted",
		0x800B_010C => "the certificate has been revoked",
		0x800B_0106 => "the certificate is not valid for code signing",
		0x800B_0003 => "the file type is not supported",
		0x8009_6004 => "the certificate's signature is not valid",
		Other => return Err(format!("error 0x{Other:08X}")),
	};
	Err(Msg.to_string())

}

unsafe fn oid_text(P: *const u8) -> String {
	if P.is_null() { String::new() } else { unsafe { CStr::from_ptr(P.cast()) }.to_string_lossy().into_owned() }
}

unsafe fn blob<'a>(B: &CRYPT_INTEGER_BLOB) -> &'a [u8] {
	if B.pbData.is_null() || B.cbData == 0 { &[] } else { unsafe { std::slice::from_raw_parts(B.pbData, B.cbData as usize) } }
}

unsafe fn decode_alloc(StructType: PCSTR, Data: &[u8]) -> Option<*mut c_void> {

	let mut Out: *mut c_void = std::ptr::null_mut();
	let mut Size = 0u32;
	unsafe {
		CryptDecodeObjectEx(
			windows::Win32::Security::Cryptography::CERT_QUERY_ENCODING_TYPE(0x0001_0001u32),
			StructType,
			Data,
			CRYPT_DECODE_ALLOC_FLAG,
			None,
			Some((&mut Out as *mut *mut c_void).cast()),
			&mut Size,
		)
		.ok()?;
	}
	(!Out.is_null()).then_some(Out)

}

unsafe fn free_local(P: *mut c_void) {
	let _ = unsafe { LocalFree(Some(HLOCAL(P))) };
}

unsafe fn legacy_time(Encoded: &[u8]) -> Option<i64> {
	unsafe {
		let P = decode_alloc(PKCS7_SIGNER_INFO, Encoded)?;
		let Info = &*(P as *const CMSG_SIGNER_INFO);
		let mut Found = None;
		for I in 0..Info.AuthAttrs.cAttr as usize {
			let Attr = &*Info.AuthAttrs.rgAttr.add(I);
			if oid_text(Attr.pszObjId.0) != "1.2.840.113549.1.9.5" || Attr.cValue == 0 {
				continue;
			}
			let V = &*Attr.rgValue;
			let mut Ft = FILETIME::default();
			let mut Size = std::mem::size_of::<FILETIME>() as u32;
			let IsOk = CryptDecodeObjectEx(
				windows::Win32::Security::Cryptography::CERT_QUERY_ENCODING_TYPE(0x0001_0001u32),
				szOID_RSA_signingTime,
				blob(V),
				0,
				None,
				Some((&mut Ft as *mut FILETIME).cast()),
				&mut Size,
			)
			.is_ok();
			if IsOk {
				Found = Some(filetime_ms(Ft));
				break;
			}
		}
		free_local(P);
		Found
	}
}

unsafe fn rfc3161_time(Encoded: &[u8]) -> Option<i64> {
	unsafe {
		let Msg = CryptMsgOpenToDecode(0x0001_0001u32, 0, 0, None, None, None);
		if Msg.is_null() {
			return None;
		}
		let mut Result = None;
		if CryptMsgUpdate(Msg, Some(Encoded), true).is_ok() {
			let mut Len = 0u32;
			if CryptMsgGetParam(Msg, CMSG_CONTENT_PARAM, 0, None, &mut Len).is_ok() && Len > 0 {
				let mut Content = vec![0u8; Len as usize];
				if CryptMsgGetParam(Msg, CMSG_CONTENT_PARAM, 0, Some(Content.as_mut_ptr().cast()), &mut Len).is_ok() {
					Content.truncate(Len as usize);
					if let Some(P) = decode_alloc(TIMESTAMP_INFO, &Content) {
						Result = Some(filetime_ms((*(P as *const CRYPT_TIMESTAMP_INFO)).ftTime));
						free_local(P);
					}
				}
			}
		}
		let _ = CryptMsgClose(Some(Msg));
		Result
	}
}

unsafe fn parse_signer(Msg: *const c_void, Store: HCERTSTORE) -> Option<(Signature, Vec<Vec<u8>>)> {
	unsafe {
		let mut Len = 0u32;
		CryptMsgGetParam(Msg, CMSG_SIGNER_INFO_PARAM, 0, None, &mut Len).ok()?;
		let mut Buf = vec![0u64; (Len as usize).div_ceil(8)];
		CryptMsgGetParam(Msg, CMSG_SIGNER_INFO_PARAM, 0, Some(Buf.as_mut_ptr().cast()), &mut Len).ok()?;
		let Info = &*(Buf.as_ptr() as *const CMSG_SIGNER_INFO);

		let mut Sig = Signature { digest: digest_name(&oid_text(Info.HashAlgorithm.pszObjId.0)), ..Default::default() };

		let Key = CERT_INFO { Issuer: Info.Issuer, SerialNumber: Info.SerialNumber, ..Default::default() };
		let Ctx = CertFindCertificateInStore(
			Store,
			windows::Win32::Security::Cryptography::CERT_QUERY_ENCODING_TYPE(0x0001_0001u32),
			0,
			CERT_FIND_SUBJECT_CERT,
			Some((&Key as *const CERT_INFO).cast()),
			None,
		);
		if !Ctx.is_null() {
			let Name = |Flags: u32| -> String {
				let mut B = [0u16; 512];
				let N = CertGetNameStringW(Ctx as *const CERT_CONTEXT, 4, Flags, None, Some(&mut B));
				String::from_utf16_lossy(&B[..(N as usize).saturating_sub(1)])
			};
			Sig.signer = Name(0);
			Sig.issuer = Name(1);
			let _ = CertFreeCertificateContext(Some(Ctx));
		}

		let mut Nested = Vec::new();
		for I in 0..Info.UnauthAttrs.cAttr as usize {
			let Attr = &*Info.UnauthAttrs.rgAttr.add(I);
			let Oid = oid_text(Attr.pszObjId.0);
			for J in 0..Attr.cValue as usize {
				let V = blob(&*Attr.rgValue.add(J));
				match Oid.as_str() {
					"1.3.6.1.4.1.311.2.4.1" => Nested.push(V.to_vec()),
					"1.3.6.1.4.1.311.3.3.1" if Sig.timestamp_ms.is_none() => Sig.timestamp_ms = rfc3161_time(V),
					"1.2.840.113549.1.9.6" if Sig.timestamp_ms.is_none() => Sig.timestamp_ms = legacy_time(V),
					_ => {}
				}
			}
		}
		Some((Sig, Nested))
	}
}

unsafe fn with_message<T>(File: Option<&[u16]>, Bytes: Option<&[u8]>, F: impl FnOnce(*const c_void, HCERTSTORE) -> Option<T>) -> Option<T> {

	let mut Store = HCERTSTORE::default();
	let mut Msg: *mut c_void = std::ptr::null_mut();
	let B = Bytes.map(|B| CRYPT_INTEGER_BLOB { cbData: B.len() as u32, pbData: B.as_ptr() as *mut u8 });
	unsafe {
		let IsOk = match (File, B.as_ref()) {
			(Some(path), _) => CryptQueryObject(
				CERT_QUERY_OBJECT_FILE,
				path.as_ptr().cast(),
				CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
				CERT_QUERY_FORMAT_FLAG_BINARY,
				0,
				None,
				None,
				None,
				Some(&mut Store),
				Some(&mut Msg),
				None,
			),
			(None, Some(Blob)) => CryptQueryObject(
				CERT_QUERY_OBJECT_BLOB,
				(Blob as *const CRYPT_INTEGER_BLOB).cast(),
				CERT_QUERY_CONTENT_TYPE_FLAGS(CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED.0 | CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED.0),
				CERT_QUERY_FORMAT_FLAG_BINARY,
				0,
				None,
				None,
				None,
				Some(&mut Store),
				Some(&mut Msg),
				None,
			),
			_ => return None,
		};
		if IsOk.is_err() {
			return None;
		}
		let R = if Msg.is_null() { None } else { F(Msg, Store) };
		if !Msg.is_null() {
			let _ = CryptMsgClose(Some(Msg));
		}
		if !Store.0.is_null() {
			let _ = CertCloseStore(Some(Store), 0);
		}
		R
	}

}

fn verify(path: &[u16]) -> Result<(), String> {

	let mut File = WINTRUST_FILE_INFO { cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(path.as_ptr()), ..Default::default() };
	let mut Data = WINTRUST_DATA {
		cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
		dwUIChoice: WTD_UI_NONE,
		fdwRevocationChecks: WTD_REVOKE_NONE,
		dwUnionChoice: WTD_CHOICE_FILE,
		Anonymous: WINTRUST_DATA_0 { pFile: &mut File },
		dwStateAction: WTD_STATEACTION_VERIFY,
		dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
		..Default::default()
	};
	let mut Action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
	let Hr = unsafe {
		let NoUi = HWND(-1isize as *mut c_void);
		let Hr = WinVerifyTrust(NoUi, &mut Action, (&mut Data as *mut WINTRUST_DATA).cast());
		Data.dwStateAction = WTD_STATEACTION_CLOSE;
		let _ = WinVerifyTrust(NoUi, &mut Action, (&mut Data as *mut WINTRUST_DATA).cast());
		Hr
	};
	verdict_text(Hr)

}

pub fn read(path: &Path) -> Option<Signatures> {

	let W = wide(path);
	let (First, Nested) = unsafe { with_message(Some(&W), None, |Msg, Store| parse_signer(Msg, Store)) }?;
	let mut List = vec![First];
	for N in Nested {
		if let Some((Sig, _)) = unsafe { with_message(None, Some(&N), |Msg, Store| parse_signer(Msg, Store)) } {
			List.push(Sig);
		}
	}
	Some(Signatures { list: List, verdict: verify(&W) })

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn unsigned_file_is_none() {

		let Dir = std::env::temp_dir().join(format!("fw-sig-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("plain.exe");
		std::fs::write(&F, b"MZ not really a program").unwrap();
		let R = read(&F);
		let _ = std::fs::remove_dir_all(&Dir);
		assert_eq!(R, None);

	}

	#[test]
	fn verdicts_have_short_reasons() {

		assert_eq!(verdict_text(0), Ok(()));
		assert_eq!(verdict_text(0x80096010u32 as i32), Err("the signature does not match the file".into()));
		assert_eq!(verdict_text(0x800B0109u32 as i32), Err("the certificate is not trusted".into()));
		assert_eq!(verdict_text(0x800B0101u32 as i32), Err("the certificate has expired".into()));
		assert_eq!(verdict_text(0x12345678), Err("error 0x12345678".into()));
		assert_eq!(digest_name("2.16.840.1.101.3.4.2.1"), "sha256");
		assert_eq!(digest_name("1.3.14.3.2.26"), "sha1");
		assert_eq!(digest_name("9.9"), "9.9");

	}

	#[test]
	fn reads_an_embedded_signature() {

		let Candidates = [
			r"C:\Windows\System32\ntoskrnl.exe",
			r"C:\Program Files\Windows Defender\MsMpEng.exe",
			r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
			r"C:\Windows\explorer.exe",
			r"C:\Windows\System32\notepad.exe",
		];
		let mut Checked = false;
		for c in Candidates {
			let P = Path::new(c);
			if !P.exists() {
				continue;
			}
			let Some(S) = read(P) else { continue };
			Checked = true;
			let First = &S.list[0];
			assert!(!First.signer.is_empty(), "{c}: {S:?}");
			assert!(!First.issuer.is_empty(), "{c}: {S:?}");
			assert!(First.digest == "sha256" || First.digest == "sha1", "{c}: {S:?}");
			assert_eq!(S.verdict, Ok(()), "{c}: {S:?}");
			assert!(S.list.iter().any(|x| x.timestamp_ms.is_some()), "{c}: {S:?}");
			eprintln!("{c}: {S:?}");
			break;
		}
		if !Checked {
			eprintln!("no embedded-signed candidate on this machine, skipped");
		}

	}
}
