use std::path::Path;

use windows::Win32::Security::Cryptography::{
	CERT_CONTEXT, CRYPT_STRING_BASE64_ANY, CertCreateCertificateContext, CertFreeCertificateContext, CertGetNameStringW,
	CryptStringToBinaryA, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
};

#[derive(Debug, Clone, PartialEq)]
pub struct CertInfo {
	pub subject: String,
	pub issuer: String,
	pub not_before: i64,
	pub not_after: i64,
}

fn filetime_ms(Low: u32, High: u32) -> i64 {

	let T = ((High as i64) << 32) | Low as i64;
	(T - 116_444_736_000_000_000) / 10_000

}

fn der(Data: &[u8]) -> Option<Vec<u8>> {

	if Data.first() == Some(&0x30) {
		return Some(Data.to_vec());
	}
	unsafe {
		let mut Len = 0u32;
		CryptStringToBinaryA(Data, CRYPT_STRING_BASE64_ANY, None, &mut Len, None, None).ok()?;
		let mut Out = vec![0u8; Len as usize];
		CryptStringToBinaryA(Data, CRYPT_STRING_BASE64_ANY, Some(Out.as_mut_ptr()), &mut Len, None, None).ok()?;
		Out.truncate(Len as usize);
		Some(Out)
	}

}

pub fn info(path: &Path) -> Option<CertInfo> {

	let Data = std::fs::read(path).ok()?;
	if Data.len() > 1 << 20 {
		return None;
	}
	let der = der(&Data)?;
	unsafe {
		let Ctx = CertCreateCertificateContext(X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, &der);
		if Ctx.is_null() {
			return None;
		}
		let Name = |Flags: u32| -> String {
			let mut Buf = [0u16; 512];
			let N = CertGetNameStringW(Ctx, 4u32, Flags, None, Some(&mut Buf));
			String::from_utf16_lossy(&Buf[..(N as usize).saturating_sub(1)])
		};
		let Ci = &*(*(Ctx as *const CERT_CONTEXT)).pCertInfo;
		let Out = CertInfo {
			subject: Name(0),
			issuer: Name(1u32),
			not_before: filetime_ms(Ci.NotBefore.dwLowDateTime, Ci.NotBefore.dwHighDateTime),
			not_after: filetime_ms(Ci.NotAfter.dwLowDateTime, Ci.NotAfter.dwHighDateTime),
		};
		let _ = CertFreeCertificateContext(Some(Ctx));
		Some(Out)
	}

}

#[cfg(test)]
mod tests {
	#[test]
	fn junk_is_none() {

		let Dir = std::env::temp_dir().join(format!("fw-cert-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("x.cer");
		std::fs::write(&F, b"not a certificate").unwrap();
		assert_eq!(super::info(&F), None);
		let _ = std::fs::remove_dir_all(&Dir);
		assert_eq!(super::filetime_ms(0xd53e8000, 0x019db1de), 0);

	}
}
