use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, Window};

use crate::t;

pub(crate) const SECONDS: u64 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
	Waiting,
	Kept,
	Undone,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Countdown {
	pub answer: Answer,
	started: Instant,
}

impl Countdown {
	pub(crate) fn new(Now: Instant) -> Self {
		Countdown { answer: Answer::Waiting, started: Now }
	}

	pub(crate) fn keep(&mut self) {
		if self.answer == Answer::Waiting {
			self.answer = Answer::Kept;
		}
	}

	pub(crate) fn undo(&mut self) -> bool {

		let Due = self.answer == Answer::Waiting;
		if Due {
			self.answer = Answer::Undone;
		}
		Due

	}

	pub(crate) fn left(&self, Now: Instant) -> u64 {

		let Gone = Now.saturating_duration_since(self.started);
		Duration::from_secs(SECONDS).saturating_sub(Gone).as_secs_f64().ceil() as u64

	}

	pub(crate) fn tick(&mut self, Now: Instant) -> bool {
		self.answer == Answer::Waiting && self.left(Now) == 0 && self.undo()
	}
}

pub(crate) fn ask(What: &str, Undo: impl Fn(&mut App) + 'static, window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Kind};
	let State = Rc::new(RefCell::new(Countdown::new(Instant::now())));
	let Undo: Rc<dyn Fn(&mut App)> = Rc::new(Undo);
	let Message = format!("{What}\n\n{}", t!("{n} saniye içinde Tut'a basılmazsa değişiklik geri alınır.").replace("{n}", &SECONDS.to_string()));
	let (KeepState, UndoState, UndoNow) = (State.clone(), State.clone(), Undo.clone());
	crate::prompt::show(
		t!("Bu değişiklik kalsın mı?"),
		Some(Message),
		None,
		vec![
			Button::new(t!("Tut"), Kind::Primary, move |_, _, _| {
				KeepState.borrow_mut().keep();
				Ok(())
			}),
			Button::new(t!("Geri al"), Kind::Normal, move |_, window, Cx| {
				if UndoState.borrow_mut().undo() {
					UndoNow(Cx);
					window.refresh();
				}
				Ok(())
			}),
		],
		window,
		Cx,
	);
	#[cfg(windows)]
	let Ours = crate::prompt::active_id(Cx);
	window
		.spawn(Cx, async move |Cx| {
			loop {
				Cx.background_executor().timer(Duration::from_secs(1)).await;
				let (answer, Due) = {
					let mut St = State.borrow_mut();
					let Due = St.tick(Instant::now());
					(St.answer, Due)
				};
				if Due {
					let Undo = Undo.clone();
					let _ = Cx.update(move |window, Cx| {
						Undo(Cx);
						#[cfg(windows)]
						if Ours.is_some() && crate::prompt::active_id(Cx) == Ours {
							crate::prompt::close(window, Cx);
						}
						window.refresh();
					});
				}
				if answer != Answer::Waiting {
					break;
				}
			}
		})
		.detach();

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fm {
	On,
	TakeOver,
	Off,
}

pub(crate) fn default_fm(Job: Fm) -> std::sync::mpsc::Receiver<()> {

	use std::sync::mpsc::{Sender, channel};
	use std::sync::{Mutex, OnceLock};
	static QUEUE: OnceLock<Mutex<Sender<(Fm, Sender<()>)>>> = OnceLock::new();
	let Queue = QUEUE.get_or_init(|| {
		let (Tx, Rx) = channel::<(Fm, Sender<()>)>();
		std::thread::spawn(move || {
			for (Job, Done) in Rx {
				write_default_fm(Job);
				let _ = Done.send(());
			}
		});
		Mutex::new(Tx)
	});
	let (Done, Heard) = channel();
	if let Ok(Q) = Queue.lock() {
		let _ = Q.send((Job, Done));
	}
	Heard

}

fn write_default_fm(Job: Fm) {

	let Classes = fw_win::default_fm::CLASSES;
	let R = match Job {
		Fm::Off => fw_win::default_fm::disable(Classes),
		Fm::On | Fm::TakeOver => match std::env::current_exe() {
			Ok(E) => {
				let Exe = fw_win::package::launch_path(&E).display().to_string();
				fw_win::default_fm::enable(&Exe, Classes).and_then(|_| if Job == Fm::TakeOver { fw_win::default_fm::take_over_folders(&Exe, Classes) } else { Ok(()) }).map(|_| {
					fw_win::default_fm::set_app_icon(crate::settings::Settings::load_readonly().and_then(|S| S.app_icon).as_deref(), Classes);
				})
			}
			Err(E) => Err(E.into()),
		},
	};
	if let Err(E) = R {
		log::warn!("default file manager, {Job:?}: {E:#}");
	}
	crate::DEFAULT_FM.store(fw_win::default_fm::is_enabled(Classes), std::sync::atomic::Ordering::Relaxed);

}

pub(crate) fn refresh_after(Done: std::sync::mpsc::Receiver<()>, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let _ = Cx.background_executor().spawn(async move { Done.recv() }).await;
		let _ = Cx.update(|Cx| Cx.refresh_windows());
	})
	.detach();
}

pub(crate) fn ask_default_fm(WasOn: bool, window: &mut Window, Cx: &mut App) {
	window.defer(Cx, move |window, Cx| {
		let Undo = move |Cx: &mut App| {
			let mut Done = default_fm(Fm::Off);
			if WasOn {
				Done = default_fm(Fm::On);
			}
			refresh_after(Done, Cx);
		};
		ask(t!("Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın"), Undo, window, Cx);
	});
}

pub(crate) fn win_key_on(Cx: &App) -> bool {
	Cx.global::<crate::settings::Settings>().shell_win_key
}

pub(crate) fn ask_if_win_key_turned_on(WasOn: bool, window: &mut Window, Cx: &mut App) {

	if WasOn || !win_key_on(Cx) {
		return;
	}
	window.defer(Cx, |window, Cx| {
		ask(t!("Windows tuşu foldwick Başlat'ını açsın"), |Cx| crate::settings::update(Cx, |S| S.shell_win_key = false), window, Cx);
	});

}

#[cfg(test)]
mod tests {
	use super::{Answer, Countdown, SECONDS};
	use std::time::{Duration, Instant};

	#[test]
	fn the_countdown_undoes_once_unless_kept() {

		let T0 = Instant::now();
		let At = |S: u64| T0 + Duration::from_secs(S);
		let mut C = Countdown::new(T0);
		assert_eq!(C.left(T0), SECONDS);
		for S in 1..SECONDS {
			assert!(!C.tick(At(S)), "nothing at {S} s");
			assert_eq!(C.left(At(S)), SECONDS - S);
		}
		assert!(C.tick(At(SECONDS)), "the time ran out: undone");
		assert!(!C.tick(At(SECONDS + 1)), "and only once");
		assert!(!C.undo(), "a late Undo does not undo again");
		assert_eq!(C.answer, Answer::Undone);

		let mut K = Countdown::new(T0);
		K.keep();
		assert!(!K.tick(At(SECONDS + 5)));
		assert!(!K.undo(), "Undo after Keep does nothing");
		assert_eq!(K.answer, Answer::Kept);

		let mut U = Countdown::new(T0);
		assert!(U.undo());
		assert!(!U.tick(At(SECONDS)));
		U.keep();
		assert_eq!(U.answer, Answer::Undone, "an answer given stands");

	}
}
