use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use super::{Access, HintNotice, HintTimer};
use crate::sysstatus::{Subscription, init_mta};
use crate::watch::DirWatch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DotCount {
	pub access: Access,
	pub count: usize,
}

enum Msg {
	Hint(Instant),
	Set(DotCount),
	Pause(bool),
	Quit,
}

pub fn notifications_dir() -> Option<PathBuf> {

	let Local = std::env::var_os("LOCALAPPDATA")?;
	Some(PathBuf::from(Local).join(r"Microsoft\Windows\Notifications"))

}

pub(super) fn db_stamp(Dir: &Path) -> [(Option<SystemTime>, u64); 3] {

	let One = |Name: &str| {
		std::fs::metadata(Dir.join(Name))
			.ok()
			.map(|M| (M.modified().ok(), M.len()))
			.unwrap_or((None, 0))
	};
	[One("wpndatabase.db"), One("wpndatabase.db-wal"), One("wpndatabase.db-shm")]

}

pub(super) fn log_notice(WhereFrom: &str, Notice: HintNotice) {
	match Notice {
		HintNotice::None => {}
		HintNotice::SelfWriteEchoIgnored => {
			log::info!("notifications ({WhereFrom}): reading the list modified the notification database; ignoring self-triggered folder echoes (issue 824)");
		}
		HintNotice::SlowedDown => {
			log::info!("notifications ({WhereFrom}): the folder keeps changing but the count does not; slowing hint reads down (issue 824)");
		}
		HintNotice::Stopped => {
			log::warn!("notifications ({WhereFrom}): the folder keeps changing after self-writing reads; stopping hint reads until the panel opens (issue 824)");
		}
	}
}

pub struct Dot {
	tx: Sender<Msg>,
	hinted: bool,
	_watch: Option<DirWatch>,
	_end: Subscription,
}

impl Dot {
	pub fn hinted(&self) -> bool {
		self.hinted
	}

	pub fn pause(&self, Paused: bool) {
		let _ = self.tx.send(Msg::Pause(Paused));
	}

	pub fn set(&self, C: DotCount) {
		let _ = self.tx.send(Msg::Set(C));
	}
}

pub fn start(Callback: impl Fn(DotCount) + Send + 'static) -> Dot {

	let (Tx, Rx) = channel::<Msg>();
	let HintTx = Tx.clone();
	let Dir = notifications_dir().filter(|D| D.is_dir());
	let Watch = Dir.as_ref().and_then(|Dir| {
		crate::watch::watch_dir(Dir, Duration::from_millis(300), move || {
			let _ = HintTx.send(Msg::Hint(Instant::now()));
		})
		.map_err(|E| log::debug!("notifications: the folder cannot be watched ({E}); the dot is as fresh as the last opening"))
		.ok()
	});
	let Hinted = Watch.is_some();
	let Spawned = std::thread::Builder::new().name("fw-toast-dot".into()).spawn(move || {
		init_mta();
		let mut Last: Option<DotCount> = None;
		let mut LastRead: Option<Instant> = None;
		let mut Timer = HintTimer::default();
		let Tell = |C: DotCount, Last: &mut Option<DotCount>| {
			if *Last != Some(C) {
				Callback(C);
				*Last = Some(C);
			}
		};
		let Read = |LastRead: &mut Option<Instant>| -> (Option<DotCount>, Instant, bool) {
			let Before = Dir.as_deref().map(db_stamp);
			let Got = super::listener::count_now().map(|(Access, Count)| DotCount { access: Access, count: Count });
			let After = Dir.as_deref().map(db_stamp);
			let Finished = Instant::now();
			*LastRead = Some(Finished);
			let MayRead = Got.is_some_and(|C| C.access.may_read());
			let WroteSelf = MayRead && matches!((Before, After), (Some(a), Some(b)) if a != b);
			(Got, Finished, WroteSelf)
		};
		let (Initial, Finished, WroteSelf) = Read(&mut LastRead);
		if let Some(C) = Initial {
			Tell(C, &mut Last);
		}
		log_notice("dot", Timer.read_done(Initial.is_some(), Finished, WroteSelf));
		loop {
			let Msg = match Timer.due(LastRead) {
				None => match Rx.recv() {
					Ok(M) => Some(M),
					Err(_) => break,
				},
				Some(At) => match Rx.recv_timeout(At.saturating_duration_since(Instant::now())) {
					Ok(M) => Some(M),
					Err(RecvTimeoutError::Timeout) => None,
					Err(RecvTimeoutError::Disconnected) => break,
				},
			};
			match Msg {
				Some(Msg::Quit) => break,
				Some(Msg::Set(C)) => {
					Tell(C, &mut Last);
					let Now = Instant::now();
					LastRead = Some(Now);
					Timer.panel_told(Now, C.access.may_read() && C.count > 0);
				}
				Some(Msg::Hint(At)) => Timer.hint(At),
				Some(Msg::Pause(P)) => Timer.set_paused(P, Instant::now()),
				None => {
					let Before = Last;
					let (Got, Finished, WroteSelf) = Read(&mut LastRead);
					if let Some(C) = Got {
						Tell(C, &mut Last);
					}
					log_notice("dot", Timer.read_done(Last != Before, Finished, WroteSelf));
				}
			}
		}
	});
	if let Err(E) = Spawned {
		log::warn!("notifications: the dot's thread did not start: {E}");
	}
	let Quit = Tx.clone();
	Dot {
		tx: Tx,
		hinted: Hinted,
		_watch: Watch,
		_end: Subscription::new(move || {
			let _ = Quit.send(Msg::Quit);
		}),
	}

}
