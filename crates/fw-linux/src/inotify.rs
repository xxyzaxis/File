use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Watch {
	stop: Arc<OwnedFd>,
}

impl Drop for Watch {
	fn drop(&mut self) {

		let One: u64 = 1;
		unsafe {
			libc::write(self.stop.as_raw_fd(), &One as *const u64 as *const libc::c_void, 8);
		}

	}
}

pub struct Burst {
	pub names: Vec<String>,
	pub rescan: bool,
}

pub fn watch(Dir: &Path, Debounce: Duration, OnChange: impl Fn(Burst) + Send + 'static) -> anyhow::Result<Watch> {

	use std::os::unix::ffi::OsStrExt;
	let Fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
	anyhow::ensure!(Fd >= 0, "inotify_init1: {}", std::io::Error::last_os_error());
	let Ino = unsafe { OwnedFd::from_raw_fd(Fd) };
	let C = std::ffi::CString::new(Dir.as_os_str().as_bytes())?;
	let Mask = libc::IN_CREATE
		| libc::IN_DELETE
		| libc::IN_MOVED_FROM
		| libc::IN_MOVED_TO
		| libc::IN_CLOSE_WRITE
		| libc::IN_MODIFY
		| libc::IN_ATTRIB
		| libc::IN_DELETE_SELF
		| libc::IN_MOVE_SELF
		| libc::IN_ONLYDIR;
	let Wd = unsafe { libc::inotify_add_watch(Fd, C.as_ptr(), Mask) };
	anyhow::ensure!(Wd >= 0, "inotify_add_watch {}: {}", Dir.display(), std::io::Error::last_os_error());
	let Ev = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
	anyhow::ensure!(Ev >= 0, "eventfd: {}", std::io::Error::last_os_error());
	let Stop = Arc::new(unsafe { OwnedFd::from_raw_fd(Ev) });
	let StopThread = Stop.clone();
	std::thread::Builder::new().name("fw-inotify".into()).spawn(move || run(Ino, StopThread, Debounce, OnChange))?;
	Ok(Watch { stop: Stop })

}

fn run(Ino: OwnedFd, Stop: Arc<OwnedFd>, Debounce: Duration, OnChange: impl Fn(Burst)) {

	let mut Buf = vec![0u8; 64 * 1024];
	let mut Names: Vec<String> = Vec::new();
	let mut Rescan = false;
	let mut First: Option<Instant> = None;
	let mut Last = Instant::now();
	let Debounce = Debounce.max(Duration::from_millis(10));
	loop {
		let TimeoutMs: i32 = match First {
			None => -1,
			Some(F) => {
				let Quiet = Debounce.saturating_sub(Last.elapsed());
				let Due = (Debounce * 5).saturating_sub(F.elapsed());
				Quiet.min(Due).as_millis().min(i32::MAX as u128) as i32
			}
		};
		let mut Fds = [
			libc::pollfd { fd: Ino.as_raw_fd(), events: libc::POLLIN, revents: 0 },
			libc::pollfd { fd: Stop.as_raw_fd(), events: libc::POLLIN, revents: 0 },
		];
		let R = unsafe { libc::poll(Fds.as_mut_ptr(), 2, TimeoutMs) };
		if R < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
			return;
		}
		if Fds[1].revents != 0 {
			return;
		}
		if Fds[0].revents & libc::POLLIN != 0 {
			let N = unsafe { libc::read(Ino.as_raw_fd(), Buf.as_mut_ptr() as *mut libc::c_void, Buf.len()) };
			if N > 0 {
				let mut Off = 0usize;
				let Header = std::mem::size_of::<libc::inotify_event>();
				while Off + Header <= N as usize {
					let E: libc::inotify_event = unsafe { std::ptr::read_unaligned(Buf.as_ptr().add(Off) as *const libc::inotify_event) };
					let NameBytes = &Buf[Off + Header..Off + Header + E.len as usize];
					Off += Header + E.len as usize;
					if E.mask & (libc::IN_Q_OVERFLOW | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF | libc::IN_IGNORED) != 0 {
						Rescan = true;
						continue;
					}
					let End = NameBytes.iter().position(|&B| B == 0).unwrap_or(NameBytes.len());
					if End == 0 {
						continue;
					}
					let Name = String::from_utf8_lossy(&NameBytes[..End]).into_owned();
					if Name.ends_with(".fw-part") {
						continue;
					}
					if Names.len() < 256usize {
						if !Names.contains(&Name) {
							Names.push(Name);
						}
					} else {
						Rescan = true;
					}
				}
				Last = Instant::now();
				First.get_or_insert(Last);
			}
		}
		if let Some(F) = First {
			if Last.elapsed() >= Debounce || F.elapsed() >= Debounce * 5 {
				OnChange(Burst { names: std::mem::take(&mut Names), rescan: std::mem::take(&mut Rescan) });
				First = None;
			}
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::mpsc::{Receiver, channel};

	fn scratch(Name: &str) -> std::path::PathBuf {

		let D = std::env::temp_dir().join(format!("fw-inotify-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn gather(Rx: &Receiver<Burst>, Done: impl Fn(&[String], bool) -> bool) -> (Vec<String>, bool) {

		let (mut Names, mut Rescan) = (Vec::new(), false);
		let End = Instant::now() + Duration::from_secs(5);
		while !Done(&Names, Rescan) {
			let Ok(B) = Rx.recv_timeout(End.saturating_duration_since(Instant::now())) else { break };
			Names.extend(B.names);
			Rescan |= B.rescan;
		}
		Names.sort();
		Names.dedup();
		(Names, Rescan)

	}

	#[test]
	fn a_delete_and_a_create_are_reported_by_name() {

		let D = scratch("names");
		std::fs::write(D.join("old"), b"x").unwrap();
		let (Tx, Rx) = channel();
		let W = watch(&D, Duration::from_millis(50), move |B| {
			let _ = Tx.send(B);
		})
		.unwrap();
		std::fs::remove_file(D.join("old")).unwrap();
		std::fs::write(D.join("new"), b"y").unwrap();
		std::fs::write(D.join("a.fw-part"), b"z").unwrap();
		let (Names, _) = gather(&Rx, |N, _| N.len() >= 2);
		assert_eq!(Names, vec!["new".to_string(), "old".to_string()]);
		drop(W);
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn the_folder_itself_going_asks_for_a_rescan() {

		let D = scratch("gone");
		let (Tx, Rx) = channel();
		let _w = watch(&D, Duration::from_millis(50), move |B| {
			let _ = Tx.send(B);
		})
		.unwrap();
		std::fs::remove_dir(&D).unwrap();
		let (_, Rescan) = gather(&Rx, |_, R| R);
		assert!(Rescan);

	}

	#[test]
	fn nothing_is_reported_after_the_watch_is_dropped() {

		let D = scratch("drop");
		let (Tx, Rx) = channel();
		let W = watch(&D, Duration::from_millis(20), move |B| {
			let _ = Tx.send(B);
		})
		.unwrap();
		drop(W);
		std::thread::sleep(Duration::from_millis(100));
		std::fs::write(D.join("late"), b"x").unwrap();
		assert!(Rx.recv_timeout(Duration::from_millis(300)).is_err());
		let _ = std::fs::remove_dir_all(&D);

	}
}
