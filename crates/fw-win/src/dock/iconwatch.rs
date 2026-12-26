use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const GATHER: Duration = Duration::from_secs(1);
const ASK_AGAIN: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Seen {
	icon: Option<isize>,
	asks: u32,
	generation: u64,
}

static SEEN: Mutex<Option<HashMap<isize, Seen>>> = Mutex::new(None);
static WAKE: OnceLock<Sender<isize>> = OnceLock::new();

fn with<R>(F: impl FnOnce(&mut HashMap<isize, Seen>) -> R) -> R {
	F(SEEN.lock().unwrap_or_else(|E| E.into_inner()).get_or_insert_with(HashMap::new))
}

pub(super) fn read(Hwnd: isize, Icon: Option<isize>) {

	with(|M| M.entry(Hwnd).or_default().icon = Icon);
	if Icon.is_none() {
		wake(Hwnd);
	}

}

pub(super) fn redrawn(Hwnd: isize) {
	if with(|M| M.contains_key(&Hwnd)) {
		wake(Hwnd);
	}
}

pub(super) fn destroyed(Hwnd: isize) {
	with(|M| {
		M.remove(&Hwnd);
	});
}

pub fn generation(Hwnd: isize) -> u64 {
	with(|M| M.get(&Hwnd).map_or(0, |S| S.generation))
}

fn wake(Hwnd: isize) {
	if let Some(Tx) = WAKE.get() {
		let _ = Tx.send(Hwnd);
	}
}

pub fn start(Changed: impl Fn() + Send + 'static) {

	let (Tx, Rx) = channel();
	if WAKE.set(Tx).is_err() {
		return;
	}
	if let Err(E) = std::thread::Builder::new().name("fw-dock-iconwatch".into()).spawn(move || run(&Rx, Changed)) {
		log::warn!("dock: cannot follow the windows' icons: {E}");
	}

}

fn run(Rx: &Receiver<isize>, Changed: impl Fn()) {

	let mut Silent: HashSet<isize> = HashSet::new();
	let mut Asked = Instant::now();
	loop {
		let First = if Silent.is_empty() {
			match Rx.recv() {
				Ok(H) => Some(H),
				Err(_) => return,
			}
		} else {
			match Rx.recv_timeout(ASK_AGAIN.saturating_sub(Asked.elapsed())) {
				Ok(H) => Some(H),
				Err(RecvTimeoutError::Timeout) => None,
				Err(RecvTimeoutError::Disconnected) => return,
			}
		};
		let mut Due: HashSet<isize> = First.into_iter().collect();
		if !Due.is_empty() {
			std::thread::sleep(GATHER);
			Due.extend(Rx.try_iter());
		}
		if Asked.elapsed() >= ASK_AGAIN {
			Due.extend(Silent.drain());
			Asked = Instant::now();
		}
		let mut Any = false;
		for Hwnd in Due {
			if !with(|M| M.contains_key(&Hwnd)) {
				Silent.remove(&Hwnd);
				continue;
			}
			let Answer = super::icons::asked_icon(Hwnd);
			let Alive = Answer.is_some() || super::winops::WinRef::of(Hwnd).is_some();
			match with(|M| looked(M, Hwnd, Answer, Alive)) {
				Look::Changed => Any = true,
				Look::AskAgain => {
					Silent.insert(Hwnd);
				}
				Look::Same => {
					Silent.remove(&Hwnd);
				}
			}
		}
		if Any {
			log::debug!("dock: a window has another icon");
			Changed();
		}
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
	Same,
	Changed,
	AskAgain,
}

fn looked(M: &mut HashMap<isize, Seen>, Hwnd: isize, Answer: Option<isize>, Alive: bool) -> Look {

	let Some(S) = M.get_mut(&Hwnd) else { return Look::Same };
	if !Alive {
		M.remove(&Hwnd);
		return Look::Same;
	}
	match Answer {
		None if S.asks >= 45u32 => Look::Same,
		None => {
			S.asks += 1;
			Look::AskAgain
		}
		Some(_) if S.icon == Answer => {
			S.asks = 0;
			Look::Same
		}
		Some(_) => {
			S.icon = Answer;
			S.asks = 0;
			S.generation += 1;
			Look::Changed
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn seen(Icon: Option<isize>) -> HashMap<isize, Seen> {
		HashMap::from([(7, Seen { icon: Icon, ..Seen::default() })])
	}

	#[test]
	fn a_window_that_answers_later_is_news_once() {

		let mut M = seen(None);
		assert_eq!(looked(&mut M, 7, None, true), Look::AskAgain);
		assert_eq!(M[&7].generation, 0);
		assert_eq!(looked(&mut M, 7, Some(100), true), Look::Changed);
		assert_eq!(M[&7].generation, 1);
		assert_eq!(looked(&mut M, 7, Some(100), true), Look::Same, "a new title under the same icon");

	}

	#[test]
	fn another_icon_is_news_and_a_busy_moment_is_not() {

		let mut M = seen(Some(100));
		assert_eq!(looked(&mut M, 7, None, true), Look::AskAgain);
		assert_eq!(looked(&mut M, 7, Some(100), true), Look::Same);
		assert_eq!(looked(&mut M, 7, Some(200), true), Look::Changed);

	}

	#[test]
	fn a_window_that_never_answers_is_left_alone_in_the_end() {

		let mut M = seen(None);
		for _ in 0..45u32 {
			assert_eq!(looked(&mut M, 7, None, true), Look::AskAgain);
		}
		assert_eq!(looked(&mut M, 7, None, true), Look::Same);

	}

	#[test]
	fn a_closed_window_is_forgotten_and_an_unknown_one_is_not_looked_at() {

		let mut M = seen(Some(100));
		assert_eq!(looked(&mut M, 8, Some(1), true), Look::Same);
		assert_eq!(looked(&mut M, 7, None, false), Look::Same);
		assert!(M.is_empty());

	}

	#[test]
	fn a_destroyed_window_is_forgotten_before_its_handle_is_reused() {

		read((-0x4283_0001isize), None);
		with(|M| {
			let S = M.get_mut(&(-0x4283_0001isize)).unwrap();
			S.asks = 45u32;
			S.generation = 2;
		});
		destroyed((-0x4283_0001isize));
		assert_eq!(generation((-0x4283_0001isize)), 0);
		assert!(!with(|M| M.contains_key(&(-0x4283_0001isize))));
		read((-0x4283_0001isize), None);
		assert_eq!(generation((-0x4283_0001isize)), 0);
		assert_eq!(with(|M| looked(M, (-0x4283_0001isize), None, true)), Look::AskAgain);
		destroyed((-0x4283_0001isize));

	}
}
