use std::fs::File;
use std::io::Read;
use std::path::Path;

use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

const BUF: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hashes {
	pub md5: String,
	pub sha1: String,
	pub sha256: String,
	pub sha384: String,
	pub sha512: String,
	pub crc32: String,
	pub size: u64,
}

#[derive(Debug, thiserror::Error)]
#[error("İptal edildi")]
pub struct Cancelled;

fn hex(B: &[u8]) -> String {
	B.iter().map(|X| format!("{X:02x}")).collect()
}

pub fn compute(
	path: &Path,
	Progress: &mut dyn FnMut(u64, u64),
	cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<Hashes> {

	let mut F = File::open(path)?;
	let Total = F.metadata()?.len();
	compute_reader(&mut F, Total, Progress, cancelled)

}

pub fn compute_reader(
	R: &mut dyn Read,
	Total: u64,
	Progress: &mut dyn FnMut(u64, u64),
	cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<Hashes> {

	let (mut Md5, mut Sha1, mut Sha256, mut Sha384, mut Sha512) = (Md5::new(), Sha1::new(), Sha256::new(), Sha384::new(), Sha512::new());
	let mut Crc = crc32fast::Hasher::new();
	let mut Buf = vec![0u8; BUF];
	let mut Done = 0u64;
	loop {
		if cancelled() {
			return Err(Cancelled.into());
		}
		let mut N = 0;
		while N < BUF {
			let K = R.read(&mut Buf[N..])?;
			if K == 0 {
				break;
			}
			N += K;
		}
		if N == 0 {
			break;
		}
		let C = &Buf[..N];
		rayon::join(
			|| rayon::join(|| Sha512.update(C), || Sha384.update(C)),
			|| {
				rayon::join(
					|| Md5.update(C),
					|| {
						Sha1.update(C);
						Sha256.update(C);
						Crc.update(C);
					},
				)
			},
		);
		Done += N as u64;
		Progress(Done, Total.max(Done));
		if N < BUF {
			break;
		}
	}
	Ok(Hashes {
		md5: hex(&Md5.finalize()),
		sha1: hex(&Sha1.finalize()),
		sha256: hex(&Sha256.finalize()),
		sha384: hex(&Sha384.finalize()),
		sha512: hex(&Sha512.finalize()),
		crc32: format!("{:08x}", Crc.finalize()),
		size: Done,
	})

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn known_vectors() {

		let mut Data: &[u8] = b"abc";
		let H = compute_reader(&mut Data, 3, &mut |_, _| {}, &|| false).unwrap();
		assert_eq!(H.md5, "900150983cd24fb0d6963f7d28e17f72");
		assert_eq!(H.sha1, "a9993e364706816aba3e25717850c26c9cd0d89d");
		assert_eq!(H.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
		assert_eq!(H.sha384, "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7");
		assert!(H.sha512.starts_with("ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a"));
		assert_eq!(H.crc32, "352441c2");
		assert_eq!(H.size, 3);

	}

	#[test]
	fn empty_file_and_progress_and_cancel() {

		let P = std::env::temp_dir().join(format!("fw-hash-{}.bin", std::process::id()));
		std::fs::write(&P, b"").unwrap();
		let H = compute(&P, &mut |_, _| {}, &|| false).unwrap();
		assert_eq!(H.md5, "d41d8cd98f00b204e9800998ecf8427e");
		assert_eq!(H.crc32, "00000000");
		std::fs::write(&P, vec![7u8; BUF * 2 + BUF / 2]).unwrap();
		let mut Calls = Vec::new();
		compute(&P, &mut |D, T| Calls.push((D, T)), &|| false).unwrap();
		assert_eq!(Calls.len(), 3);
		assert_eq!(Calls.last().unwrap().0, (BUF * 2 + BUF / 2) as u64);
		let E = compute(&P, &mut |_, _| {}, &|| true).unwrap_err();
		assert!(E.downcast_ref::<Cancelled>().is_some());
		std::fs::remove_file(&P).unwrap();

	}
}
