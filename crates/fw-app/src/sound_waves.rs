use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const PEAKS: usize = 150;
const MAGIC: &[u8; 8] = b"FWWAVES1";
const RECORD: usize = 8 + 4 + PEAKS;
const LARGEST: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
	pub seconds: f32,
	pub peaks: Arc<[u8]>,
}

impl Kept {
	pub fn of(Wave: &fw_player::Wave) -> Kept {
		Kept { seconds: Wave.seconds as f32, peaks: Wave.peaks.iter().map(|V| (V * 255.0).round() as u8).collect() }
	}
}

pub type Known = HashMap<u64, Option<Kept>>;

pub fn key(path: &Path, Size: u64, ModifiedMs: i64) -> u64 {

	let Name = path.to_string_lossy().to_lowercase();
	let Parts = Name.bytes().chain(Size.to_le_bytes()).chain(ModifiedMs.to_le_bytes());
	Parts.fold(0xcbf2_9ce4_8422_2325, |H, B| (H ^ u64::from(B)).wrapping_mul(0x0100_0000_01b3))

}

pub fn file() -> Option<PathBuf> {
	fw_settings::local_data_dir().map(|D| D.join("waves.bin"))
}

pub fn load(File: &Path) -> Known {

	let mut Data = Vec::new();
	if std::fs::File::open(File).and_then(|mut F| F.read_to_end(&mut Data)).is_err() {
		return Known::new();
	}
	if !Data.starts_with(MAGIC) || Data.len() as u64 > LARGEST {
		let _ = std::fs::remove_file(File);
		return Known::new();
	}
	let Records = &Data[MAGIC.len()..];
	let Whole = Records.len() - Records.len() % RECORD;
	if Whole != Records.len() {
		let _ = std::fs::OpenOptions::new().write(true).open(File).and_then(|F| F.set_len((MAGIC.len() + Whole) as u64));
	}
	Records[..Whole].chunks_exact(RECORD).map(from_record).collect()

}

pub fn save(File: &Path, Key: u64, Wave: Option<&Kept>) -> std::io::Result<()> {

	static WRITING: Mutex<()> = Mutex::new(());
	let _one = WRITING.lock().unwrap_or_else(|E| E.into_inner());
	if let Some(Dir) = File.parent() {
		std::fs::create_dir_all(Dir)?;
	}
	let mut F = std::fs::OpenOptions::new().create(true).append(true).open(File)?;
	let mut Out = Vec::with_capacity(MAGIC.len() + RECORD);
	if F.metadata()?.len() == 0 {
		Out.extend_from_slice(MAGIC);
	}
	Out.extend_from_slice(&to_record(Key, Wave));
	F.write_all(&Out)

}

fn to_record(Key: u64, Wave: Option<&Kept>) -> [u8; RECORD] {

	let mut R = [0u8; RECORD];
	R[..8].copy_from_slice(&Key.to_le_bytes());
	R[8..12].copy_from_slice(&Wave.map_or(-1.0, |W| W.seconds).to_le_bytes());
	if let Some(W) = Wave {
		let N = W.peaks.len().min(PEAKS);
		R[12..12 + N].copy_from_slice(&W.peaks[..N]);
	}
	R

}

fn from_record(R: &[u8]) -> (u64, Option<Kept>) {

	let mut Key = [0u8; 8];
	Key.copy_from_slice(&R[..8]);
	let Seconds = f32::from_le_bytes([R[8], R[9], R[10], R[11]]);
	let Wave = (Seconds >= 0.0).then(|| Kept { seconds: Seconds, peaks: R[12..].into() });
	(u64::from_le_bytes(Key), Wave)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn wave(V: u8) -> Kept {
		Kept { seconds: 2.5, peaks: vec![V; PEAKS].into() }
	}

	#[test]
	fn a_changed_sound_has_another_key() {

		let At = Path::new(r"D:\Sounds\Pop.wav");
		assert_eq!(key(At, 10, 5), key(Path::new(r"d:\sounds\pop.wav"), 10, 5));
		assert_ne!(key(At, 10, 5), key(At, 11, 5));
		assert_ne!(key(At, 10, 5), key(At, 10, 6));
		assert_eq!(key(Path::new("a"), 0, 0), key(Path::new("a"), 0, 0));

	}

	#[test]
	fn waves_are_there_again_after_a_restart_and_a_cut_record_is_dropped() {

		let File = std::env::temp_dir().join(format!("fw-waves-{}.bin", std::process::id()));
		let _ = std::fs::remove_file(&File);
		assert!(load(&File).is_empty());
		save(&File, 1, Some(&wave(7))).unwrap();
		save(&File, 2, None).unwrap();
		std::fs::OpenOptions::new().append(true).open(&File).unwrap().write_all(&[9; 40]).unwrap();
		assert_eq!(load(&File).len(), 2);
		save(&File, 3, Some(&wave(200))).unwrap();
		let Known = load(&File);
		assert_eq!(Known[&1], Some(wave(7)));
		assert_eq!(Known[&2], None);
		assert_eq!(Known[&3], Some(wave(200)));
		std::fs::write(&File, b"something else").unwrap();
		assert!(load(&File).is_empty());
		let _ = std::fs::remove_file(&File);

	}
}
