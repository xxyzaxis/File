use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fw_core::Entry;

const KEEP: Duration = Duration::from_secs(3);

pub enum Piece {
	Batch(Vec<Entry>),
	Done(Result<usize, String>),
}

struct Ahead {
	path: PathBuf,
	started: Instant,
	rx: Receiver<Piece>,
	cancel: Arc<AtomicBool>,
}

static SLOT: Mutex<Option<Ahead>> = Mutex::new(None);

fn eligible(path: &Path) -> bool {

	let S = path.as_os_str().to_string_lossy();
	let B = S.as_bytes();
	let DriveLetter = B.len() >= 3 && B[0].is_ascii_alphabetic() && B[1] == b':' && (B[2] == b'\\' || B[2] == b'/');
	DriveLetter && !fw_win::ftp::is_ftp(path) && !fw_win::sftp::is_sftp(path) && crate::archive_view::split(path).is_none()

}

pub fn start(path: &Path) {

	if !eligible(path) {
		return;
	}
	let (Tx, Rx) = channel::<Piece>();
	let Cancel = Arc::new(AtomicBool::new(false));
	let Stop = Cancel.clone();
	let Dir = path.to_path_buf();
	let Spawned = std::thread::Builder::new().name("fw-list-ahead".into()).spawn(move || {
		let R = fw_win::list_dir(&Dir, 512, &|| Stop.load(Ordering::Relaxed), &mut |B| {
			let _ = Tx.send(Piece::Batch(B));
		})
		.map_err(|E| E.to_string());
		let _ = Tx.send(Piece::Done(R));
	});
	if Spawned.is_err() {
		return;
	}
	let Old = SLOT.lock().unwrap_or_else(|E| E.into_inner()).replace(Ahead { path: path.to_path_buf(), started: Instant::now(), rx: Rx, cancel: Cancel });
	if let Some(Old) = Old {
		Old.cancel.store(true, Ordering::Relaxed);
	}

}

pub fn take(path: &Path) -> Option<(Receiver<Piece>, Arc<AtomicBool>)> {

	let Ahead = SLOT.lock().unwrap_or_else(|E| E.into_inner()).take()?;
	let Same = fw_core::navtree::norm(&Ahead.path) == fw_core::navtree::norm(path);
	if Same && Ahead.started.elapsed() < KEEP {
		return Some((Ahead.rx, Ahead.cancel));
	}
	Ahead.cancel.store(true, Ordering::Relaxed);
	None

}

pub fn relay(Rx: Receiver<Piece>, AheadCancel: Arc<AtomicBool>, Cancelled: &dyn Fn() -> bool, OnBatch: &mut dyn FnMut(Vec<Entry>)) -> Result<usize, String> {
	loop {
		if Cancelled() {
			AheadCancel.store(true, Ordering::Relaxed);
		}
		match Rx.recv_timeout(Duration::from_millis(50)) {
			Ok(Piece::Batch(B)) => OnBatch(B),
			Ok(Piece::Done(R)) => return R,
			Err(RecvTimeoutError::Timeout) => {}
			Err(RecvTimeoutError::Disconnected) => return Err("the folder could not be read".into()),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_plain_local_folders_are_read_ahead() {

		assert!(eligible(Path::new(r"C:\Users")));
		assert!(eligible(Path::new("D:/data")));
		assert!(!eligible(Path::new(r"\\server\share\folder")));
		assert!(!eligible(Path::new("ftp://host/folder")));
		assert!(!eligible(Path::new("sftp://user@host/folder")));
		assert!(!eligible(Path::new("")));

	}

	#[test]
	fn a_reading_is_taken_once_for_its_own_folder_and_relayed_whole() {

		let Dir = std::env::temp_dir().join(format!("fw-ahead-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		for I in 0..1200 {
			std::fs::write(Dir.join(format!("f{I}.txt")), b"x").unwrap();
		}
		start(&Dir);
		assert!(take(&Dir.join("other")).is_none(), "another folder takes nothing, and the reading is let go");
		start(&Dir);
		let (Rx, Cancel) = take(&Dir).expect("its own folder takes it");
		assert!(take(&Dir).is_none(), "taken once");
		let mut N = 0;
		let R = relay(Rx, Cancel, &|| false, &mut |B| N += B.len());
		assert_eq!(R, Ok(1200));
		assert_eq!(N, 1200);
		std::fs::remove_dir_all(&Dir).unwrap();

	}
}
