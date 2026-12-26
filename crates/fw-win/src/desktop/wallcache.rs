use std::io::Write;
use std::path::PathBuf;

use fw_core::desktop::wallpaper::CacheKey;
use sha2::{Digest, Sha256};

use crate::thumbs::Bgra;

const MAGIC: &[u8; 4] = b"FWWC";

#[derive(Debug, Clone)]
pub struct DiskCache {
	dir: PathBuf,
	max_entries: usize,
}

impl DiskCache {
	pub fn new(Dir: PathBuf, MaxEntries: usize) -> Self {
		DiskCache { dir: Dir, max_entries: MaxEntries.max(1) }
	}

	pub fn dir(&self) -> &std::path::Path {
		&self.dir
	}

	pub fn file_for(&self, Key: &CacheKey) -> PathBuf {

		let H = Sha256::digest(Key.canonical().as_bytes());
		let Name: String = H.iter().take(16).map(|B| format!("{B:02x}")).collect();
		self.dir.join(format!("{Name}.rfwall"))

	}

	pub fn get(&self, Key: &CacheKey) -> Option<Bgra> {

		let path = self.file_for(Key);
		let Bytes = std::fs::read(&path).ok()?;
		match parse(&Bytes) {
			Some(B) => {
				if let Ok(F) = std::fs::OpenOptions::new().write(true).open(&path) {
					let _ = F.set_modified(std::time::SystemTime::now());
				}
				Some(B)
			}
			None => {
				let _ = std::fs::remove_file(&path);
				None
			}
		}

	}

	pub fn put(&self, Key: &CacheKey, B: &Bgra) -> std::io::Result<()> {

		std::fs::create_dir_all(&self.dir)?;
		let path = self.file_for(Key);
		let Tmp = path.with_extension(format!("tmp{}", std::process::id()));
		let R = (|| {
			let mut F = std::fs::File::create(&Tmp)?;
			let mut Head = Vec::with_capacity(20usize);
			Head.extend_from_slice(MAGIC);
			for V in [1u32, B.width, B.height, crc32fast::hash(&B.data)] {
				Head.extend_from_slice(&V.to_le_bytes());
			}
			F.write_all(&Head)?;
			F.write_all(&B.data)?;
			F.flush()?;
			drop(F);
			std::fs::rename(&Tmp, &path)
		})();
		if R.is_err() {
			let _ = std::fs::remove_file(&Tmp);
		}
		R?;
		self.prune();
		Ok(())

	}

	pub fn prune(&self) {

		let Ok(Rd) = std::fs::read_dir(&self.dir) else { return };
		let mut Files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
		for E in Rd.flatten() {
			let P = E.path();
			match P.extension().and_then(|X| X.to_str()) {
				Some("rfwall") => Files.push((E.metadata().and_then(|M| M.modified()).unwrap_or(std::time::UNIX_EPOCH), P)),
				Some(X) if X.starts_with("tmp") => {
					let Old = E.metadata().and_then(|M| M.modified()).ok().and_then(|T| T.elapsed().ok()).is_some_and(|d| d.as_secs() > 60);
					if Old {
						let _ = std::fs::remove_file(&P);
					}
				}
				_ => {}
			}
		}
		Files.sort_by(|a, B| B.cmp(a));
		for (_, P) in Files.into_iter().skip(self.max_entries) {
			let _ = std::fs::remove_file(P);
		}

	}
}

fn parse(Bytes: &[u8]) -> Option<Bgra> {

	if Bytes.len() < 20usize || &Bytes[..4] != MAGIC {
		return None;
	}
	let U = |I: usize| u32::from_le_bytes(Bytes[I..I + 4].try_into().unwrap());
	let (Format, W, H, Crc) = (U(4), U(8), U(12), U(16));
	let Len = (W as usize).checked_mul(H as usize)?.checked_mul(4)?;
	if Format != 1u32 || W == 0 || H == 0 || Bytes.len() != 20usize + Len {
		return None;
	}
	let Data = Bytes[20usize..].to_vec();
	(crc32fast::hash(&Data) == Crc).then_some(Bgra { width: W, height: H, data: Data })

}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::desktop::geom::{Rect, Rgb};
	use fw_core::desktop::placement::{Position, TileAnchor};
	use fw_core::desktop::wallpaper::FileStamp;
	use std::path::Path;

	fn temp(Tag: &str) -> PathBuf {

		let d = std::env::temp_dir().join(format!("fw-wallcache-{Tag}-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
		std::fs::create_dir_all(&d).unwrap();
		d

	}
	fn key(path: &str, Mtime: i64, Size: u64, Mode: Position) -> CacheKey {

		let M = Rect::new(0, 0, 4, 2);
		CacheKey::new(Path::new(path), FileStamp { modified_ms: Mtime, size: Size }, M, M, Mode, Rgb(1, 2, 3), TileAnchor::Monitor)

	}
	fn bmp(Seed: u8) -> Bgra {
		Bgra { width: 4, height: 2, data: (0..32).map(|I| (I as u8).wrapping_mul(Seed)).collect() }
	}

	#[test]
	fn a_stored_bitmap_comes_back_identical() {

		let Dir = temp("rt");
		let C = DiskCache::new(Dir.clone(), 4);
		let K = key(r"D:\a.png", 1, 2, Position::Fill);
		assert!(C.get(&K).is_none());
		C.put(&K, &bmp(7)).unwrap();
		let B = C.get(&K).unwrap();
		assert_eq!((B.width, B.height, B.data), (4, 2, bmp(7).data));
		assert_eq!(C.file_for(&K).extension().unwrap(), "rfwall");
		assert_eq!(std::fs::read_dir(&Dir).unwrap().count(), 1);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn what_changes_the_key_misses() {

		let Dir = temp("inval");
		let C = DiskCache::new(Dir.clone(), 16);
		let K = key(r"D:\a.png", 1, 2, Position::Fill);
		C.put(&K, &bmp(1)).unwrap();
		for Other in [key(r"D:\b.png", 1, 2, Position::Fill), key(r"D:\a.png", 9, 2, Position::Fill), key(r"D:\a.png", 1, 3, Position::Fill), key(r"D:\a.png", 1, 2, Position::Fit)] {
			assert!(C.get(&Other).is_none());
			assert_ne!(C.file_for(&Other), C.file_for(&K));
		}
		assert_eq!(C.file_for(&key(r"d:/A.PNG", 1, 2, Position::Fill)), C.file_for(&K));
		assert!(C.get(&key(r"d:/A.PNG", 1, 2, Position::Fill)).is_some());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn damaged_files_are_misses_and_are_deleted() {

		let Dir = temp("bad");
		let C = DiskCache::new(Dir.clone(), 16);
		let K = key(r"D:\a.png", 1, 2, Position::Fill);
		C.put(&K, &bmp(3)).unwrap();
		let path = C.file_for(&K);
		let Good = std::fs::read(&path).unwrap();
		let Cases: Vec<(&str, Vec<u8>)> = vec![
			("truncated", Good[..Good.len() - 1].to_vec()),
			("too long", [Good.clone(), vec![0]].concat()),
			("one flipped pixel byte", {
				let mut v = Good.clone();
				v[20usize + 5] ^= 0xFF;
				v
			}),
			("wrong magic", {
				let mut v = Good.clone();
				v[0] = b'X';
				v
			}),
			("other format version", {
				let mut v = Good.clone();
				v[4] = 99;
				v
			}),
			("empty", vec![]),
			("zero size", {
				let mut v = Good.clone();
				v[8..12].copy_from_slice(&0u32.to_le_bytes());
				v
			}),
			("absurd size", {
				let mut v = Good.clone();
				v[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
				v
			}),
		];
		for (What, Bytes) in Cases {
			std::fs::write(&path, Bytes).unwrap();
			assert!(C.get(&K).is_none(), "{What}");
			assert!(!path.exists(), "{What}: the damaged file is removed");
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn only_the_most_recently_used_entries_are_kept() {

		let Dir = temp("prune");
		let C = DiskCache::new(Dir.clone(), 2);
		let Keys: Vec<CacheKey> = (0..4).map(|I| key(&format!(r"D:\{I}.png"), 1, 1, Position::Fill)).collect();
		let Base = std::time::SystemTime::now() - std::time::Duration::from_secs(1000);
		for (I, K) in Keys.iter().enumerate() {
			C.put(K, &bmp(I as u8 + 1)).unwrap();
			let F = std::fs::OpenOptions::new().write(true).open(C.file_for(K)).unwrap();
			F.set_modified(Base + std::time::Duration::from_secs(I as u64 * 10)).unwrap();
		}
		C.prune();
		let Left: Vec<usize> = (0..4).filter(|I| C.file_for(&Keys[*I]).exists()).collect();
		assert_eq!(Left, [2, 3], "the two newest");
		assert!(C.get(&Keys[2]).is_some());
		C.put(&Keys[0], &bmp(9)).unwrap();
		let Left: Vec<usize> = (0..4).filter(|I| C.file_for(&Keys[*I]).exists()).collect();
		assert_eq!(Left, [0, 2], "3 was the least recently used");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_leftover_temporary_file_is_swept_when_old() {

		let Dir = temp("tmp");
		let C = DiskCache::new(Dir.clone(), 2);
		let Old = Dir.join("x.tmp123");
		std::fs::write(&Old, b"half").unwrap();
		std::fs::OpenOptions::new().write(true).open(&Old).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
		let Fresh = Dir.join("y.tmp456");
		std::fs::write(&Fresh, b"being written").unwrap();
		C.prune();
		assert!(!Old.exists() && Fresh.exists());
		let Other = Dir.join("notes.txt");
		std::fs::write(&Other, b"mine").unwrap();
		C.prune();
		assert!(Other.exists());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
