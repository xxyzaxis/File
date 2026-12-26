use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use gpui::App;
use fw_win::dock::winmove::{self, Opened};
use fw_win::dock::winops::WinRef;
use fw_win::dock::{DockApp, PinnedApp};

use super::host::{self, MonId};
use super::task_feed::Groups;
use crate::settings::Settings;

const LIMIT: Duration = Duration::from_secs(20);

pub enum Who {
	Pin(PinnedApp),
	Group(String),
}

pub struct Wish {
	monitor: isize,
	who: Who,
}

fn wanted(On: bool, Docks: usize) -> bool {
	On && Docks > 1
}

pub fn wish(Mon: MonId, app: &DockApp, Cx: &App) -> Option<Wish> {
	wish_with(Mon, app, || host::middle_island_on(Mon, Cx).and_then(|M| M.read(Cx).pin_of(app)), Cx)
}

pub fn wish_with(Mon: MonId, app: &DockApp, pin: impl FnOnce() -> Option<PinnedApp>, Cx: &App) -> Option<Wish> {

	if !wanted(Cx.try_global::<Settings>().is_some_and(|S| S.dock_open_on_clicked_monitor), host::dock_count(Cx)) {
		return None;
	}
	let Monitor = host::dock_monitors(Cx).into_iter().find(|(Id, _)| *Id == Mon)?.1.handle;
	Some(Wish { monitor: Monitor, who: pin().map_or_else(|| Who::Group(app.key.clone()), Who::Pin) })

}

struct Shared {
	wake: Vec<Sender<()>>,
	taken: Vec<isize>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { wake: Vec::new(), taken: Vec::new() });
static WAITING: AtomicUsize = AtomicUsize::new(0);

fn lock(Shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
	Shared.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn task_changed() {
	if WAITING.load(Ordering::Relaxed) != 0 {
		lock(&SHARED).wake.retain(|Tx| Tx.send(()).is_ok());
	}
}

pub struct Follow {
	wish: Wish,
	known: HashSet<isize>,
	news: Receiver<()>,
}

impl Wish {
	pub fn begin(self) -> Follow {

		let Known = winmove::windows_before_start();
		let (Tx, News) = channel();
		let mut Shared = lock(&SHARED);
		WAITING.fetch_add(1, Ordering::Relaxed);
		Shared.wake.push(Tx);
		Follow { wish: self, known: Known, news: News }

	}
}

impl Drop for Follow {
	fn drop(&mut self) {

		let mut Shared = lock(&SHARED);
		if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
			Shared.taken.clear();
		}

	}
}

impl Follow {
	pub fn run(self) {

		let End = Instant::now() + LIMIT;
		while wait(&self.news, End) {
			let Groups = super::task_feed::running_groups(true);
			match next(&self.wish.who, &Groups, &self.known, &SHARED, |Hwnd| winmove::opened(Hwnd, self.wish.monitor)) {
				Step::Wait => {}
				Step::Stop => return,
				Step::Move(W, Number) => {
					if !winmove::move_to_screen(W, Number) {
						log::info!("dock: the new window was not moved to the clicked dock's monitor (it is gone, or Windows refused)");
					}
					return;
				}
			}
		}

	}
}

fn wait(News: &Receiver<()>, End: Instant) -> bool {

	if News.recv_timeout(End.saturating_duration_since(Instant::now())).is_err() {
		return false;
	}
	while News.try_recv().is_ok() {}
	true

}

#[derive(Debug, PartialEq, Eq)]
enum Step {
	Wait,
	Stop,
	Move(WinRef, u32),
}

fn next(Who: &Who, Groups: &Groups, Known: &HashSet<isize>, Shared: &Mutex<Shared>, opened: impl Fn(isize) -> Opened) -> Step {

	let Its = |Key: &str, Tasks: &[fw_win::tasklist::Task]| match Who {
		Who::Pin(Pin) => fw_win::dock::model::pin_matches(Pin, Key, Tasks),
		Who::Group(Group) => Group == Key,
	};
	for T in Groups.iter().filter(|(Key, Tasks)| Its(Key, Tasks)).flat_map(|(_, Tasks)| Tasks).filter(|T| !Known.contains(&T.hwnd)) {
		{
			let mut Shared = lock(Shared);
			if Shared.taken.contains(&T.hwnd) {
				continue;
			}
			Shared.taken.push(T.hwnd);
		}
		match opened(T.hwnd) {
			Opened::Passing => {}
			Opened::Move(Number) => return Step::Move(WinRef { hwnd: T.hwnd, pid: T.pid }, Number),
			Opened::Stay => return Step::Stop,
		}
	}
	Step::Wait

}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_win::dock::{IconSource, Launch};
	use fw_win::tasklist::Task;
	use std::path::PathBuf;

	const AWAY: Opened = Opened::Move(2);

	fn groups(Tasks: &[(isize, &str, Option<&str>)]) -> Groups {

		let task = |&(Hwnd, Exe, Id): &(isize, &str, Option<&str>)| Task { hwnd: Hwnd, title: String::new(), pid: 100, exe: Some(PathBuf::from(Exe)), app_id: Id.map(str::to_string), minimized: false, relaunch: None };
		fw_win::tasklist::grouped(Tasks.iter().map(task).collect())

	}

	fn pin(Aumid: Option<&str>, Exe: Option<&str>) -> Who {
		Who::Pin(PinnedApp { name: "x".into(), aumid: Aumid.map(str::to_string), exe: Exe.map(str::to_string), launch: Launch::Packaged("x".into()), icon: IconSource::Packaged("x".into()) })
	}

	fn shared() -> Mutex<Shared> {
		Mutex::new(Shared { wake: Vec::new(), taken: Vec::new() })
	}

	fn moved(Hwnd: isize) -> Step {
		Step::Move(WinRef { hwnd: Hwnd, pid: 100 }, 2)
	}

	#[test]
	fn off_or_with_one_dock_no_start_waits_for_a_window() {

		assert!(!Settings::default().dock_open_on_clicked_monitor, "off by default: issue 1644 asked for the opposite");
		assert!(!wanted(false, 4), "off: the start of before");
		assert!(!wanted(true, 1), "one dock: no other screen to click on");
		assert!(wanted(true, 2));
		let Old = Settings::parse_lenient("dock_all_monitors = true\ndock_places_main_only = true\n").unwrap();
		assert!(Old.dock_places_main_only && !Old.dock_open_on_clicked_monitor);

	}

	#[test]
	fn only_a_new_window_of_the_started_app_is_taken() {

		let (Who, Known, S) = (pin(None, Some(r"c:\apps\notes.exe")), HashSet::from([1, 2]), shared());
		assert_eq!(next(&Who, &groups(&[(1, r"c:\apps\notes.exe", None), (2, r"c:\apps\other.exe", None), (3, r"c:\apps\other.exe", None)]), &Known, &S, |_| AWAY), Step::Wait);
		assert_eq!(next(&Who, &groups(&[(1, r"c:\apps\notes.exe", None), (2, r"c:\apps\other.exe", None), (4, r"c:\apps\notes.exe", None)]), &Known, &S, |_| AWAY), moved(4));
		let List = groups(&[(5, r"C:\Host\host.exe", Some("vendor.app_abcdefghjkmnp!app")), (6, r"c:\apps\notes.exe", None)]);
		assert_eq!(next(&pin(Some("vendor.app_abcdefghjkmnp!app"), None), &List, &HashSet::new(), &shared(), |_| AWAY), moved(5));
		assert_eq!(next(&Who::Group(r"c:\apps\notes.exe".into()), &List, &HashSet::new(), &shared(), |_| AWAY), moved(6));

	}

	#[test]
	fn two_clicks_on_two_docks_get_a_window_each() {

		let (Who, Known, S) = (pin(None, Some(r"c:\apps\notes.exe")), HashSet::new(), shared());
		let One = groups(&[(7, r"c:\apps\notes.exe", None)]);
		assert_eq!(next(&Who, &One, &Known, &S, |_| AWAY), moved(7));
		assert_eq!(next(&Who, &One, &Known, &S, |_| AWAY), Step::Wait, "the second click does not take the first one's window");
		assert_eq!(next(&Who, &groups(&[(7, r"c:\apps\notes.exe", None), (8, r"c:\apps\notes.exe", None)]), &Known, &S, |_| AWAY), moved(8));

	}

	#[test]
	fn a_splash_screen_is_passed_over_and_a_window_that_is_not_to_move_ends_the_wait() {

		let (Who, Known, S) = (pin(None, Some(r"c:\apps\notes.exe")), HashSet::new(), shared());
		let Look = |Hwnd| if Hwnd == 9 { Opened::Passing } else { AWAY };
		assert_eq!(next(&Who, &groups(&[(9, r"c:\apps\notes.exe", None)]), &Known, &S, Look), Step::Wait, "a splash screen, or a window that is gone again, stays");
		assert_eq!(next(&Who, &groups(&[(9, r"c:\apps\notes.exe", None), (10, r"c:\apps\notes.exe", None)]), &Known, &S, Look), moved(10), "the window after it is the one");
		assert_eq!(next(&Who, &groups(&[(11, r"c:\apps\notes.exe", None)]), &Known, &shared(), |_| Opened::Stay), Step::Stop, "where it is wished, or a game");

	}

	#[test]
	fn a_start_sleeps_until_the_task_list_changes_or_its_time_is_up() {

		let (Tx, News) = channel();
		assert!(!wait(&News, Instant::now() + Duration::from_millis(20)), "no change in its time: it gives up");
		Tx.send(()).unwrap();
		Tx.send(()).unwrap();
		assert!(wait(&News, Instant::now() + LIMIT), "a change: it looks");
		assert!(News.try_recv().is_err(), "several changes are one look");

	}
}
