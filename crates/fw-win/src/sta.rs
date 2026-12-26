use std::collections::VecDeque;
use std::sync::OnceLock;

use parking_lot::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, PostMessageW, RegisterClassW,
	TranslateMessage, WM_APP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

type Job = Box<dyn FnOnce(HWND) + Send>;

struct ShellThread {
	hwnd: std::sync::atomic::AtomicIsize,
	queue: Mutex<VecDeque<Job>>,
	busy_since: Mutex<Option<std::time::Instant>>,
}

thread_local! {
	static ON_SHELL_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

static THREAD: OnceLock<ShellThread> = OnceLock::new();
static DRAG_THREAD: OnceLock<ShellThread> = OnceLock::new();
static PREVIEW_THREAD: OnceLock<ShellThread> = OnceLock::new();
static CLIPBOARD_THREAD: OnceLock<ShellThread> = OnceLock::new();
static DESKTOPS_THREAD: OnceLock<ShellThread> = OnceLock::new();
static MENU_THREADS: Mutex<Vec<&'static ShellThread>> = Mutex::new(Vec::new());
const MENU_STUCK_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
const WM_RUN: u32 = WM_APP + 1;

thread_local! {
	pub(crate) static MENU_HOOK: std::cell::RefCell<Option<Box<dyn Fn(u32, WPARAM, LPARAM) -> Option<LRESULT>>>> =
		const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	if Msg == WM_RUN {
		drain(Hwnd);
		return LRESULT(0);
	}
	let Hooked = MENU_HOOK.with(|H| H.borrow().as_ref().and_then(|F| F(Msg, Wp, Lp)));
	if let Some(R) = Hooked {
		return R;
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

}

fn drain(Hwnd: HWND) {

	let Mine = |T: &&ShellThread| T.hwnd.load(std::sync::atomic::Ordering::SeqCst) == Hwnd.0 as isize;
	let Fixed = [THREAD.get(), DRAG_THREAD.get(), PREVIEW_THREAD.get(), CLIPBOARD_THREAD.get(), DESKTOPS_THREAD.get()].into_iter().flatten().find(Mine);
	let Some(T) = Fixed.or_else(|| MENU_THREADS.lock().iter().copied().find(Mine)) else { return };
	run_queue(T, Hwnd);

}

fn run_queue(T: &ShellThread, Hwnd: HWND) {
	loop {
		let Job = T.queue.lock().pop_front();
		match Job {
			Some(J) => {
				*T.busy_since.lock() = Some(std::time::Instant::now());
				J(Hwnd);
				*T.busy_since.lock() = None;
			}
			None => break,
		}
	}
}

unsafe fn set_up(ShellThread: bool) -> isize {
	unsafe {
		ON_SHELL_THREAD.with(|c| c.set(ShellThread));
		let _ = OleInitialize(None);
		let Hinst = GetModuleHandleW(None).unwrap_or_default();
		let Class = w!("foldwick.ShellOwner");
		let Wc = WNDCLASSW {
			lpfnWndProc: Some(wndproc),
			hInstance: Hinst.into(),
			lpszClassName: Class,
			..Default::default()
		};
		RegisterClassW(&Wc);
		let Hwnd = CreateWindowExW(
			WS_EX_TOOLWINDOW,
			Class,
			w!(""),
			WS_POPUP,
			0,
			0,
			0,
			0,
			None,
			None,
			Some(Hinst.into()),
			None,
		)
		.unwrap_or_default();
		Hwnd.0 as isize
	}
}

unsafe fn pump() {
	unsafe {
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	}
}

fn start(Name: &str, ShellThread: bool) -> ShellThread {

	let (Tx, Rx) = std::sync::mpsc::channel::<isize>();
	std::thread::Builder::new()
		.name(Name.into())
		.spawn(move || unsafe {
			let _ = Tx.send(set_up(ShellThread));
			pump();
		})
		.expect("spawn shell thread");
	let Asked = std::time::Instant::now();
	let Hwnd = Rx.recv().unwrap_or(0);
	let Took = Asked.elapsed();
	if Took >= std::time::Duration::from_millis(200) {
		log::warn!("sta: starting a shell thread took {} ms (the caller waited for it)", Took.as_millis());
	}
	ShellThread { hwnd: std::sync::atomic::AtomicIsize::new(Hwnd), queue: Mutex::new(VecDeque::new()), busy_since: Mutex::new(None) }

}

fn start_menu() -> &'static ShellThread {

	let T: &'static ShellThread = Box::leak(Box::new(ShellThread {
		hwnd: std::sync::atomic::AtomicIsize::new(0),
		queue: Mutex::new(VecDeque::new()),
		busy_since: Mutex::new(Some(std::time::Instant::now())),
	}));
	std::thread::Builder::new()
		.name("fw-menu-sta".into())
		.spawn(move || unsafe {
			let Hwnd = set_up(true);
			T.hwnd.store(Hwnd, std::sync::atomic::Ordering::SeqCst);
			*T.busy_since.lock() = None;
			run_queue(T, HWND(Hwnd as *mut _));
			pump();
		})
		.expect("spawn menu thread");
	T

}

pub fn run(F: impl FnOnce(HWND) + Send + 'static) {
	post(THREAD.get_or_init(|| start("fw-shell-sta", true)), Box::new(F));
}

pub fn run_drag(F: impl FnOnce(HWND) + Send + 'static) {
	post(DRAG_THREAD.get_or_init(|| start("fw-drag-sta", false)), Box::new(F));
}

pub fn run_preview(F: impl FnOnce(HWND) + Send + 'static) {
	post(PREVIEW_THREAD.get_or_init(|| start("fw-preview-sta", false)), Box::new(F));
}

pub fn run_clipboard(F: impl FnOnce(HWND) + Send + 'static) {
	post(CLIPBOARD_THREAD.get_or_init(|| start("fw-clipboard-sta", false)), Box::new(F));
}

pub(crate) fn is_clipboard_owner(Owner: HWND) -> bool {
	CLIPBOARD_THREAD.get().is_some_and(|Thread| Thread.hwnd.load(std::sync::atomic::Ordering::SeqCst) == Owner.0 as isize)
}

pub(crate) fn run_clipboard_if_started(F: impl FnOnce(HWND) + Send + 'static) {
	if let Some(Thread) = CLIPBOARD_THREAD.get() {
		post(Thread, Box::new(F));
	}
}

pub fn run_menu(F: impl FnOnce(HWND) + Send + 'static) {

	let T = {
		let mut Threads = MENU_THREADS.lock();
		match Threads.last().copied() {
			Some(T) if !is_stuck(*T.busy_since.lock(), std::time::Instant::now(), MENU_STUCK_AFTER) => T,
			Last => {
				if Last.is_some() {
					log::warn!("menus: the menu thread has been busy with one job for over {} s; a new one takes the menus", MENU_STUCK_AFTER.as_secs());
				}
				let Fresh = start_menu();
				Threads.push(Fresh);
				Fresh
			}
		}
	};
	post(T, Box::new(F));

}

fn is_stuck(Since: Option<std::time::Instant>, Now: std::time::Instant, Limit: std::time::Duration) -> bool {
	Since.is_some_and(|S| Now.saturating_duration_since(S) > Limit)
}

fn post(T: &ShellThread, Job: Job) {
	post_at(T, Job, false);
}

fn post_at(T: &ShellThread, Job: Job, First: bool) {

	if First {
		T.queue.lock().push_front(Job);
	} else {
		T.queue.lock().push_back(Job);
	}
	let Hwnd = T.hwnd.load(std::sync::atomic::Ordering::SeqCst);
	if Hwnd != 0 {
		unsafe {
			let _ = PostMessageW(Some(HWND(Hwnd as *mut _)), WM_RUN, WPARAM(0), LPARAM(0));
		}
	}

}

pub fn call<R: Send + 'static>(Limit: std::time::Duration, F: impl FnOnce() -> R + Send + 'static) -> Option<R> {

	if ON_SHELL_THREAD.with(|c| c.get()) {
		return Some(F());
	}
	let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
	run(move |_| {
		let _ = Tx.send(F());
	});
	Rx.recv_timeout(Limit).ok()

}

pub fn call_desktops<R: Send + 'static>(Limit: std::time::Duration, F: impl FnOnce() -> R + Send + 'static) -> Option<R> {

	let T = DESKTOPS_THREAD.get_or_init(|| start("fw-desktops-sta", false));
	if is_stuck(*T.busy_since.lock(), std::time::Instant::now(), Limit) {
		return None;
	}
	let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
	post(T, Box::new(move |_| {
		let _ = Tx.send(F());
	}));
	Rx.recv_timeout(Limit).ok()

}

pub fn call_first<R: Send + 'static>(Limit: std::time::Duration, F: impl FnOnce() -> R + Send + 'static) -> Option<R> {

	if ON_SHELL_THREAD.with(|c| c.get()) {
		return Some(F());
	}
	let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
	post_at(
		THREAD.get_or_init(|| start("fw-shell-sta", true)),
		Box::new(move |_| {
			let _ = Tx.send(F());
		}),
		true,
	);
	Rx.recv_timeout(Limit).ok()

}

pub fn call_from_start<R: Send + 'static>(Limit: std::time::Duration, WaitCap: std::time::Duration, F: impl FnOnce() -> R + Send + 'static) -> Option<R> {
	from_start(Limit, WaitCap, false, F)
}

pub fn call_first_from_start<R: Send + 'static>(Limit: std::time::Duration, WaitCap: std::time::Duration, F: impl FnOnce() -> R + Send + 'static) -> Option<R> {
	from_start(Limit, WaitCap, true, F)
}

fn from_start<R: Send + 'static>(Limit: std::time::Duration, WaitCap: std::time::Duration, First: bool, F: impl FnOnce() -> R + Send + 'static) -> Option<R> {

	if ON_SHELL_THREAD.with(|c| c.get()) {
		return Some(F());
	}
	let GivenUp = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
	let JobGivenUp = GivenUp.clone();
	let (StartedTx, StartedRx) = std::sync::mpsc::sync_channel::<()>(1);
	let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
	let Asked = std::time::Instant::now();
	let Job = move |_| {
		if JobGivenUp.load(std::sync::atomic::Ordering::Acquire) {
			return;
		}
		let _ = StartedTx.send(());
		let _ = Tx.send(F());
	};
	post_at(THREAD.get_or_init(|| start("fw-shell-sta", true)), Box::new(Job), First);
	if StartedRx.recv_timeout(WaitCap).is_err() {
		GivenUp.store(true, std::sync::atomic::Ordering::Release);
		return None;
	}
	let Left = WaitCap.saturating_sub(Asked.elapsed());
	Rx.recv_timeout(Limit.min(Left.max(std::time::Duration::from_millis(1)))).ok()

}

#[cfg(test)]
mod tests {
	use std::time::Duration;
	#[test]
	fn jobs_posted_while_a_menu_thread_starts_run_in_order() {

		let Fresh = super::start_menu();
		let (Tx, Rx) = std::sync::mpsc::channel::<u32>();
		for I in 0..3 {
			let Tx = Tx.clone();
			super::post(Fresh, Box::new(move |_| {
				let _ = Tx.send(I);
			}));
		}
		let Got: Vec<u32> = (0..3).filter_map(|_| Rx.recv_timeout(Duration::from_secs(5)).ok()).collect();
		assert_eq!(Got, [0, 1, 2]);

	}

	#[test]
	fn a_job_asked_first_runs_before_the_jobs_that_wait() {

		let (Release, Held) = std::sync::mpsc::channel::<()>();
		super::run(move |_| {
			let _ = Held.recv_timeout(Duration::from_secs(5));
		});
		let Order = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
		for I in 0..20 {
			let O = Order.clone();
			super::run(move |_| O.lock().push(I));
		}
		let O = Order.clone();
		let Urgent = std::thread::spawn(move || super::call_first(Duration::from_secs(5), move || O.lock().push(99)));
		std::thread::sleep(Duration::from_millis(100));
		let _ = Release.send(());
		assert_eq!(Urgent.join().unwrap(), Some(()));
		assert_eq!(Order.lock().first(), Some(&99), "the urgent job ran before the twenty that waited");

	}

	#[test]
	fn a_job_that_waits_behind_others_is_not_timed_out_by_the_wait() {

		let (Release, Held) = std::sync::mpsc::channel::<()>();
		super::run(move |_| {
			let _ = Held.recv_timeout(Duration::from_millis(900));
		});
		let Releaser = std::thread::spawn(move || {
			std::thread::sleep(Duration::from_millis(700));
			let _ = Release.send(());
		});
		assert_eq!(super::call_from_start(Duration::from_millis(300), Duration::from_secs(10), || 7), Some(7), "the wait in the queue is not the job's time");
		Releaser.join().unwrap();
		assert_eq!(super::call_from_start(Duration::from_millis(100), Duration::from_secs(10), || { std::thread::sleep(Duration::from_millis(400)); 1 }), None);

	}

	#[test]
	fn alt_tab_does_not_wait_for_the_work_of_the_shell_thread() {

		let (Release, Held) = std::sync::mpsc::channel::<()>();
		super::run(move |_| {
			let _ = Held.recv_timeout(Duration::from_secs(30));
		});
		let Order = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
		for I in 0..20 {
			let O = Order.clone();
			super::run(move |_| O.lock().push(I));
		}
		assert_eq!(super::call_desktops(Duration::from_secs(5), || 7), Some(7));
		let O = Order.clone();
		let Icon = std::thread::spawn(move || super::call_first_from_start(Duration::from_secs(5), Duration::from_secs(10), move || O.lock().push(99)));
		std::thread::sleep(Duration::from_millis(100));
		let _ = Release.send(());
		assert_eq!(Icon.join().unwrap(), Some(()));
		assert_eq!(Order.lock().first(), Some(&99));
		let Limit = Duration::from_millis(200);
		let (Free, Stuck) = std::sync::mpsc::channel::<()>();
		assert_eq!(super::call_desktops(Limit, move || drop(Stuck.recv_timeout(Duration::from_secs(30)))), None);
		std::thread::sleep(Duration::from_millis(50));
		let Asked = std::time::Instant::now();
		assert_eq!(super::call_desktops(Limit, || 7), None);
		assert!(Asked.elapsed() < Limit, "it did not wait again: {:?}", Asked.elapsed());
		let _ = Free.send(());

	}

	#[test]
	fn a_clipboard_job_does_not_wait_for_the_work_of_the_shell_thread() {

		let (Release, Held) = std::sync::mpsc::channel::<()>();
		super::run(move |_| {
			let _ = Held.recv_timeout(Duration::from_secs(30));
		});
		let (Tx, Rx) = std::sync::mpsc::channel();
		super::run_clipboard(move |Owner| {
			let _ = Tx.send(!Owner.0.is_null());
		});
		assert_eq!(Rx.recv_timeout(Duration::from_secs(5)), Ok(true), "the clipboard's job ran, with an owner window, while the shell thread was held");
		let _ = Release.send(());

	}

	static MENU_TESTS: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

	#[test]
	fn a_menu_job_that_never_returns_does_not_hold_the_next_menus() {

		let _menus = MENU_TESTS.lock();
		let Now = std::time::Instant::now();
		assert!(!super::is_stuck(None, Now, super::MENU_STUCK_AFTER), "idle");
		assert!(!super::is_stuck(Some(Now), Now + Duration::from_secs(1), super::MENU_STUCK_AFTER), "a slow job is not stuck yet");
		assert!(super::is_stuck(Some(Now), Now + Duration::from_secs(4), super::MENU_STUCK_AFTER));
		let (Release, Held) = std::sync::mpsc::channel::<()>();
		super::run_menu(move |_| {
			let _ = Held.recv_timeout(Duration::from_secs(30));
		});
		std::thread::sleep(super::MENU_STUCK_AFTER + Duration::from_millis(400));
		let (Tx, Rx) = std::sync::mpsc::channel();
		super::run_menu(move |_| {
			let _ = Tx.send(std::thread::current().id());
		});
		assert!(Rx.recv_timeout(Duration::from_secs(5)).is_ok(), "the next menu job ran on a new thread");
		let _ = Release.send(());

	}

	#[test]
	fn a_call_gives_its_answer_and_a_call_from_inside_a_call_does_not_wait_for_itself() {

		assert_eq!(super::call(Duration::from_secs(10), || 6 * 7), Some(42));
		let Nested = super::call(Duration::from_secs(10), || super::call(Duration::from_secs(10), || "inner"));
		assert_eq!(Nested, Some(Some("inner")));

	}

	#[test]
	fn a_menu_job_does_not_wait_for_the_work_of_the_shell_thread() {

		let _menus = MENU_TESTS.lock();
		super::run(|_| std::thread::sleep(Duration::from_millis(1500)));
		let (Tx, Rx) = std::sync::mpsc::channel();
		super::run_menu(move |_| {
			let _ = Tx.send(std::thread::current().name().map(str::to_string));
		});
		let Name = Rx.recv_timeout(Duration::from_millis(700)).expect("the menu's job ran while the shell thread was busy");
		assert_eq!(Name.as_deref(), Some("fw-menu-sta"));

	}

	#[test]
	fn a_drag_does_not_wait_for_the_work_of_the_shell_thread() {

		super::run(|_| std::thread::sleep(Duration::from_millis(1500)));
		let (Tx, Rx) = std::sync::mpsc::channel();
		super::run_drag(move |Owner| {
			let (mut Kind, mut Qualifier) = Default::default();
			let Apartment = unsafe { windows::Win32::System::Com::CoGetApartmentType(&mut Kind, &mut Qualifier) }.map(|()| Kind);
			let Name = std::thread::current().name().map(str::to_string);
			let _ = Tx.send((Owner.0 as isize, Apartment, Name));
		});
		let (Owner, Apartment, Name) = Rx.recv_timeout(Duration::from_millis(700)).expect("the drag's job ran while the shell thread was busy");
		assert_ne!(Owner, 0, "it has an owner window of its own");
		let Apartment = Apartment.ok();
		use windows::Win32::System::Com::{APTTYPE_MAINSTA, APTTYPE_STA};
		assert!(Apartment == Some(APTTYPE_STA) || Apartment == Some(APTTYPE_MAINSTA), "{Apartment:?}");
		assert_eq!(Name.as_deref(), Some("fw-drag-sta"));
		let (Tx, Rx) = std::sync::mpsc::channel();
		super::run_drag(move |_| {
			let _ = Tx.send(std::thread::current().name().map(str::to_string));
		});
		assert_eq!(Rx.recv_timeout(Duration::from_secs(5)).unwrap().as_deref(), Some("fw-drag-sta"));
		assert_eq!(super::call(Duration::from_secs(10), || std::thread::current().name().map(str::to_string)), Some(Some("fw-shell-sta".to_string())));

	}

	#[test]
	fn a_preview_job_does_not_wait_for_the_shell_thread() {

		super::run(|_| std::thread::sleep(Duration::from_millis(1200)));
		let (Tx, Rx) = std::sync::mpsc::channel();
		super::run_preview(move |Owner| {
			let (mut Kind, mut Qualifier) = Default::default();
			let Apartment = unsafe { windows::Win32::System::Com::CoGetApartmentType(&mut Kind, &mut Qualifier) }.map(|()| Kind);
			let Name = std::thread::current().name().map(str::to_string);
			let _ = Tx.send((Owner.0 as isize, Apartment.ok(), Name));
		});
		let (Owner, Apartment, Name) = Rx.recv_timeout(Duration::from_millis(700)).expect("preview job ran while shell thread was busy");
		assert_ne!(Owner, 0);
		use windows::Win32::System::Com::{APTTYPE_MAINSTA, APTTYPE_STA};
		assert!(Apartment == Some(APTTYPE_STA) || Apartment == Some(APTTYPE_MAINSTA), "{Apartment:?}");
		assert_eq!(Name.as_deref(), Some("fw-preview-sta"));

	}

	#[test]
	fn a_call_that_takes_too_long_gives_none_and_the_thread_lives_on() {

		let Slow = super::call(Duration::from_millis(30), || std::thread::sleep(Duration::from_millis(300)));
		assert_eq!(Slow, None);
		assert_eq!(super::call(Duration::from_secs(10), || 1), Some(1));

	}
}
