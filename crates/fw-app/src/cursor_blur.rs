use std::io::Write;
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use fw_win::cursor_blur::Params;

use crate::settings::Settings;

pub use fw_win::cursor_blur::ARG;

pub fn is_arg(First: Option<&str>) -> bool {
	First == Some(ARG)
}

pub fn run() -> i32 {
	fw_win::cursor_blur::helper_main()
}

pub static MAIN_OWNER: AtomicBool = AtomicBool::new(false);

fn owner(S: &Settings) -> bool {

	if crate::background::DOCK_PROCESS.load(Ordering::Relaxed) {
		return S.dock_enabled || std::env::var_os(fw_win::shellhost::ready::VAR).is_some();
	}
	MAIN_OWNER.load(Ordering::Relaxed) && !S.dock_enabled

}

pub fn params(S: &Settings) -> Params {
	Params::parse(
		&format!(
			"opacity={} length={} minspeed={} hide={} blur={} shake={}",
			S.cursor_blur_opacity,
			S.cursor_blur_length,
			S.cursor_blur_speed,
			u8::from(S.cursor_blur_hide),
			u8::from(S.cursor_blur),
			u8::from(S.cursor_shake)
		),
		Params::default(),
	)
}

pub fn sync(S: &Settings) {

	let Want = ((S.cursor_blur || S.cursor_shake) && owner(S)).then(|| params(S));
	static LAST: Mutex<Option<Params>> = Mutex::new(None);
	{
		let mut Last = LAST.lock().unwrap_or_else(|E| E.into_inner());
		if *Last == Want {
			return;
		}
		*Last = Want;
	}
	static TX: OnceLock<Sender<Cmd>> = OnceLock::new();
	let Tx = TX.get_or_init(|| {
		let (Tx, Rx) = std::sync::mpsc::channel();
		let Back = Tx.clone();
		let _ = std::thread::Builder::new().name("fw-cursor-blur".into()).spawn(move || supervise(Rx, Back));
		Tx
	});
	let _ = Tx.send(Cmd::Want(Want));

}

enum Cmd {
	Want(Option<Params>),
	Ended(u64),
}

#[derive(Default)]
struct Backoff {
	crashes: usize,
}

impl Backoff {
	const DELAYS: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(5), Duration::from_secs(30)];

	fn crashed(&mut self) -> Option<Duration> {

		let D = Self::DELAYS.get(self.crashes).copied();
		self.crashes += 1;
		D

	}
}

struct Running {
	id: u64,
	stdin: ChildStdin,
}

fn supervise(Rx: Receiver<Cmd>, Tx: Sender<Cmd>) {

	let mut Want: Option<Params> = None;
	let mut Running: Option<Running> = None;
	let mut NextId = 0u64;
	let mut Backoff = Backoff::default();
	let mut RetryAt: Option<Instant> = None;
	loop {
		let Cmd = match RetryAt {
			Some(At) => match Rx.recv_timeout(At.saturating_duration_since(Instant::now())) {
				Ok(C) => Some(C),
				Err(RecvTimeoutError::Timeout) => None,
				Err(RecvTimeoutError::Disconnected) => return,
			},
			None => match Rx.recv() {
				Ok(C) => Some(C),
				Err(_) => return,
			},
		};
		match Cmd {
			Some(Cmd::Want(W)) => {
				Want = W;
				match (Want, Running.as_mut()) {
					(None, _) => {
						Running = None;
						RetryAt = None;
					}
					(Some(P), Some(R)) => {
						let _ = writeln!(R.stdin, "{}", P.line()).and_then(|_| R.stdin.flush());
					}
					(Some(_), None) => {}
				}
			}
			Some(Cmd::Ended(Id)) => {
				if Running.as_ref().is_some_and(|R| R.id == Id) {
					Running = None;
					if Want.is_some() {
						match Backoff.crashed() {
							Some(D) => {
								log::warn!("cursor blur: the helper ended; starting it again in {} s", D.as_secs());
								RetryAt = Some(Instant::now() + D);
							}
							None => log::warn!("cursor blur: the helper keeps ending; it stays off until foldwick starts again"),
						}
					}
				}
				continue;
			}
			None => RetryAt = None,
		}
		if let Some(P) = Want
			&& Running.is_none()
			&& RetryAt.is_none()
			&& Backoff.crashes <= Backoff::DELAYS.len()
		{
			NextId += 1;
			match start(NextId, P, Tx.clone()) {
				Ok(R) => Running = Some(R),
				Err(E) => {
					log::warn!("cursor blur: the helper could not start: {E}");
					if let Some(D) = Backoff.crashed() {
						RetryAt = Some(Instant::now() + D);
					}
				}
			}
		}
	}

}

fn start(Id: u64, P: Params, Tx: Sender<Cmd>) -> std::io::Result<Running> {

	use std::os::windows::process::CommandExt;
	use std::process::{Command, Stdio};

	let mut Child = Command::new(std::env::current_exe()?)
		.arg(ARG)
		.stdin(Stdio::piped())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.creation_flags(0x0800_0000u32)
		.spawn()?;
	let Some(mut Stdin) = Child.stdin.take() else {
		let _ = Child.kill();
		let _ = Child.wait();
		return Err(std::io::Error::other("no pipe"));
	};
	let _ = writeln!(Stdin, "{}", P.line()).and_then(|_| Stdin.flush());
	std::thread::Builder::new().name("fw-cursor-blur-wait".into()).spawn(move || {
		let _ = Child.wait();
		fw_win::cursor_blur::restore_if_hidden();
		let _ = Tx.send(Cmd::Ended(Id));
	})?;
	Ok(Running { id: Id, stdin: Stdin })

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn backoff_tries_three_times_then_gives_up() {

		let mut B = Backoff::default();
		assert_eq!(B.crashed(), Some(Duration::from_secs(1)));
		assert_eq!(B.crashed(), Some(Duration::from_secs(5)));
		assert_eq!(B.crashed(), Some(Duration::from_secs(30)));
		assert_eq!(B.crashed(), None);
		assert_eq!(B.crashed(), None);

	}

	#[test]
	fn settings_become_the_helpers_line() {

		let mut S = Settings::default();
		assert!(!S.cursor_blur, "off by default");
		assert_eq!(params(&S), Params { blur: false, ..Params::default() }, "the switch off, the rest as the helper's own");
		S.cursor_blur_opacity = 250;
		S.cursor_blur_length = 120;
		S.cursor_blur_speed = 40;
		assert_eq!(params(&S).line(), "opacity=100 length=120 minspeed=40 hide=1 hidespeed=30 blur=0 shake=0");
		S.cursor_shake = true;
		assert!(params(&S).shake && !params(&S).blur);
		S.cursor_blur_hide = false;
		assert!(!params(&S).hide);

	}
}
