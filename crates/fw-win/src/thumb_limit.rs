use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const LIMIT: Duration = Duration::from_secs(8);

pub const STUCK_LIMIT: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoAnswer {
	TooSlow,
	RootLeft,
}

static STUCK: Mutex<Option<HashMap<PathBuf, usize>>> = Mutex::new(None);

thread_local! {
	static BACKGROUND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_background(On: bool) {
	BACKGROUND.with(|B| B.set(On));
}

fn with_stuck<R>(F: impl FnOnce(&mut HashMap<PathBuf, usize>) -> R) -> R {

	let mut Stuck = STUCK.lock().unwrap_or_else(|E| E.into_inner());
	F(Stuck.get_or_insert_with(HashMap::new))

}

fn root_of(path: &Path) -> PathBuf {

	if let Some(Device) = path.to_str().and_then(crate::shellfolder::device_of) {
		return PathBuf::from(Device);
	}
	path.ancestors().last().unwrap_or(path).to_path_buf()

}

fn key_of(path: &Path) -> PathBuf {

	let Ext = path.extension().map(|E| E.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
	root_of(path).join(Ext)

}

pub fn run<T: Send + 'static>(path: &Path, Job: impl FnOnce() -> T + Send + 'static) -> Result<T, NoAnswer> {
	run_with(LIMIT, &key_of(path), Job)
}

pub fn run_within<T: Send + 'static>(Wait: Duration, path: &Path, Job: impl FnOnce() -> T + Send + 'static) -> Result<T, NoAnswer> {
	run_with(Wait, &key_of(path), Job)
}

fn run_with<T: Send + 'static>(Wait: Duration, Root: &Path, Job: impl FnOnce() -> T + Send + 'static) -> Result<T, NoAnswer> {

	if with_stuck(|Stuck| Stuck.get(Root).is_some_and(|&Out| Out >= STUCK_LIMIT)) {
		return Err(NoAnswer::RootLeft);
	}
	let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
	let State = Arc::new(AtomicU8::new(0u8));
	let (ThreadRoot, ThreadState) = (Root.to_path_buf(), State.clone());
	let Background = BACKGROUND.with(|B| B.get());
	let Spawned = std::thread::Builder::new().name("fw-thumb-shell".into()).spawn(move || {
		if Background {
			use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_PRIORITY_BELOW_NORMAL};
			unsafe {
				let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
				let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
			}
		}
		let Answer = Job();
		with_stuck(|Stuck| {
			if ThreadState.swap(2u8, Ordering::SeqCst) == 1u8
				&& let Some(Out) = Stuck.get_mut(&ThreadRoot)
			{
				*Out = Out.saturating_sub(1);
			}
		});
		let _ = Tx.send(Answer);
	});
	if Spawned.is_err() {
		return Err(NoAnswer::TooSlow);
	}
	match Rx.recv_timeout(Wait) {
		Ok(Answer) => Ok(Answer),
		Err(RecvTimeoutError::Disconnected) => Err(NoAnswer::TooSlow),
		Err(RecvTimeoutError::Timeout) => {
			let GivenUp = with_stuck(|Stuck| {
				let GivenUp = State.compare_exchange(0u8, 1u8, Ordering::SeqCst, Ordering::SeqCst).is_ok();
				if GivenUp {
					*Stuck.entry(Root.to_path_buf()).or_insert(0) += 1;
				}
				GivenUp
			});
			if GivenUp {
				return Err(NoAnswer::TooSlow);
			}
			Rx.recv().map_err(|_| NoAnswer::TooSlow)
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::Arc;
	use std::sync::atomic::{AtomicBool, Ordering};
	use std::time::Instant;

	fn root(Name: &str) -> PathBuf {
		PathBuf::from(format!("{}-{Name}", std::process::id()))
	}

	#[test]
	fn a_stuck_type_leaves_the_other_types_of_its_drive_alone() {

		let Release = Arc::new(AtomicBool::new(false));
		for Name in [r"Q:\a.jxr", r"Q:\b.JXR"] {
			let Release = Release.clone();
			let Stuck = run_within(Duration::from_millis(20), Path::new(Name), move || {
				while !Release.load(Ordering::SeqCst) {
					std::thread::sleep(Duration::from_millis(5));
				}
			});
			assert_eq!(Stuck, Err(NoAnswer::TooSlow));
		}
		assert_eq!(run_within(Duration::from_secs(5), Path::new(r"Q:\c.jxr"), || 1), Err(NoAnswer::RootLeft));
		assert_eq!(run_within(Duration::from_secs(5), Path::new(r"Q:\c.png"), || 1), Ok(1));
		Release.store(true, Ordering::SeqCst);

	}

	#[test]
	fn a_call_that_never_answers_is_given_up_on_and_another_root_is_answered() {

		let Hung = root("never");
		let Started = Instant::now();
		let Answer = run_with(Duration::from_millis(100), &Hung, || std::thread::sleep(Duration::from_secs(3)));
		assert_eq!(Answer, Err(NoAnswer::TooSlow), "the call was given up on");
		assert!(Started.elapsed() < Duration::from_secs(2), "and not waited out: {:?}", Started.elapsed());
		assert_eq!(run_with(Duration::from_millis(100), &root("other"), || 7), Ok(7), "another root is still asked");

	}

	#[test]
	fn a_phones_items_have_the_phone_as_their_root() {

		let Phone = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8&pid_6860#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";
		let Photo = format!(r"{Phone}\SID-{{10001,,1}}\{{88C035FA-0000-0000-0000-000000000000}}");
		assert_eq!(root_of(Path::new(&Photo)), PathBuf::from(Phone));
		assert_ne!(root_of(Path::new(r"::{645FF040-5081-101B-9F08-00AA002F954E}")), PathBuf::from(Phone), "the Recycle Bin is not the phone");
		assert_eq!(root_of(Path::new(r"C:\DCIM\a.jpg")), PathBuf::from(r"C:\"));

	}

	#[test]
	fn a_root_with_two_calls_still_out_is_not_asked_again() {

		let Stuck = root("two-out");
		for _ in 0..STUCK_LIMIT {
			assert_eq!(run_with(Duration::from_millis(100), &Stuck, || std::thread::sleep(Duration::from_secs(3))), Err(NoAnswer::TooSlow));
		}
		let Asked = Arc::new(AtomicBool::new(false));
		let a = Asked.clone();
		assert_eq!(run_with(Duration::from_millis(100), &Stuck, move || a.store(true, Ordering::SeqCst)), Err(NoAnswer::RootLeft));
		assert!(!Asked.load(Ordering::SeqCst), "the root was left alone");

	}

	#[test]
	fn a_call_that_answers_frees_its_root() {

		let root = root("answers");
		for I in 0..3 {
			assert_eq!(run_with(Duration::from_secs(5), &root, move || I), Ok(I), "call {I}");
		}

	}

	#[test]
	fn calls_running_at_once_under_one_root_are_all_made() {

		let root = root("busy");
		let N = 6;
		let Barrier = Arc::new(std::sync::Barrier::new(N));
		let Calls: Vec<_> = (0..N)
			.map(|I| {
				let (root, Barrier) = (root.clone(), Barrier.clone());
				std::thread::spawn(move || {
					Barrier.wait();
					run_with(Duration::from_secs(20), &root, move || {
						std::thread::sleep(Duration::from_millis(300));
						I
					})
				})
			})
			.collect();
		let Answers: Vec<_> = Calls.into_iter().map(|c| c.join().unwrap()).collect();
		assert_eq!(Answers, (0..N).map(Ok).collect::<Vec<_>>());

	}

	#[test]
	fn a_root_is_asked_again_once_its_calls_given_up_on_come_back() {

		let root = root("back");
		for _ in 0..STUCK_LIMIT {
			assert_eq!(run_with(Duration::from_millis(50), &root, || std::thread::sleep(Duration::from_secs(2))), Err(NoAnswer::TooSlow));
		}
		assert_eq!(run_with(Duration::from_millis(50), &root, || ()), Err(NoAnswer::RootLeft));
		let Started = Instant::now();
		loop {
			match run_with(Duration::from_secs(5), &root, || 7) {
				Ok(V) => break assert_eq!(V, 7),
				Err(NoAnswer::RootLeft) if Started.elapsed() < Duration::from_secs(15) => std::thread::sleep(Duration::from_millis(20)),
				Other => panic!("the root was not asked again: {Other:?}"),
			}
		}

	}
}
