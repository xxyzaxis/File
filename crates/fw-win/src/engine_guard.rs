use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetClassNameW, IsWindowVisible, PostMessageW, WM_CLOSE};
use windows::core::BOOL;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
	Rename,
	PermanentDelete,
	RecycleDelete,
	Copy,
	Move,
	RestoreFromBin,
	DeleteFromBin,
}

impl Op {
	pub fn what(self) -> &'static str {
		match self {
			Op::Rename => "Renaming",
			Op::PermanentDelete => "Deleting some of these items",
			Op::RecycleDelete => "Moving to the Recycle Bin",
			Op::Copy => "This copy",
			Op::Move => "This move",
			Op::RestoreFromBin => "Restoring from the Recycle Bin",
			Op::DeleteFromBin => "Deleting in the Recycle Bin",
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
	Shell,
	Own,
	Refuse,
}

pub fn plan(Op: Op, ShellPresent: bool) -> Plan {

	if ShellPresent {
		return Plan::Shell;
	}
	match Op {
		Op::Rename | Op::PermanentDelete => Plan::Own,
		Op::RecycleDelete | Op::Copy | Op::Move | Op::RestoreFromBin | Op::DeleteFromBin => Plan::Refuse,
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoShellEngine {
	pub op: Op,
}

impl std::fmt::Display for NoShellEngine {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(F, "{} needs the Windows shell (Explorer), and no shell is running. Nothing was changed.", self.op.what())
	}
}

impl std::error::Error for NoShellEngine {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartlyDone {
	pub op: Op,
	pub left: Option<usize>,
}

impl std::fmt::Display for PartlyDone {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {

		let Items = match self.left {
			Some(1) => "1 item".to_string(),
			Some(N) => format!("{N} items"),
			None => "Some items".to_string(),
		};
		match self.op {
			Op::Copy | Op::Move => {
				let Verb = if self.op == Op::Copy { "copied" } else { "moved" };
				write!(F, "{Items} could not be {Verb} because that needs the Windows shell (Explorer), and no shell is running. Everything else was done.")
			}
			_ => write!(F, "{Items} could not be deleted (locked, read-only or access denied); the rest was deleted. No shell is running to show details."),
		}

	}
}

impl std::error::Error for PartlyDone {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineStalled {
	pub op: Op,
	pub waited: Duration,
}

impl std::fmt::Display for EngineStalled {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(
			F,
			"The Windows file engine did not start within {} s ({}). Explorer may have closed or hung; the operation may still finish, look at the engine's own window.",
			self.waited.as_secs(),
			self.op.what()
		)
	}
}

impl std::error::Error for EngineStalled {}

thread_local! {
	static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

pub fn shell_present() -> bool {

	if let Some(V) = FORCED.with(|F| F.get()) {
		return V;
	}
	use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
	!unsafe { GetShellWindow() }.0.is_null()

}

pub fn with_forced_shell<R>(Present: bool, F: impl FnOnce() -> R) -> R {

	struct Reset(Option<bool>);
	impl Drop for Reset {
		fn drop(&mut self) {
			FORCED.with(|C| C.set(self.0));
		}
	}
	let _reset = Reset(FORCED.with(|C| C.replace(Some(Present))));
	F()

}

pub fn with_no_shell<R>(F: impl FnOnce() -> R) -> R {
	with_forced_shell(false, F)
}

pub fn not_run_without_shell(Test: &str) -> bool {

	if shell_present() {
		return false;
	}
	eprintln!("NOT RUN: {Test} needs the Windows shell (the engine of IFileOperation / the shell's window list), and no shell window exists on this machine now");
	true

}

pub const START_LIMIT: Duration = Duration::from_secs(60);

pub struct Life {
	started: AtomicBool,
	beat_ms: AtomicU64,
	born: Instant,
	working: Mutex<Option<(u32, Arc<AtomicBool>)>>,
}

impl Life {
	pub fn new() -> Arc<Life> {
		Arc::new(Life { started: AtomicBool::new(false), beat_ms: AtomicU64::new(0), born: Instant::now(), working: Mutex::new(None) })
	}

	pub fn signal(&self) {
		self.started.store(true, Ordering::Release);
	}

	pub fn alive(&self) -> bool {
		self.started.load(Ordering::Acquire)
	}

	pub fn beat(&self) {
		self.beat_ms.store(self.born.elapsed().as_millis() as u64, Ordering::Release);
	}

	fn quiet_for(&self) -> Duration {
		self.born.elapsed().saturating_sub(Duration::from_millis(self.beat_ms.load(Ordering::Acquire)))
	}

	pub fn while_working<R>(&self, Cancel: &Arc<AtomicBool>, Work: impl FnOnce() -> R) -> R {

		*self.working.lock().unwrap() = Some((unsafe { GetCurrentThreadId() }, Cancel.clone()));
		let R = Work();
		*self.working.lock().unwrap() = None;
		R

	}

	fn close_questions(&self) {

		let Working = self.working.lock().unwrap();
		let Some((Thread, _)) = Working.as_ref().filter(|(_, Cancel)| Cancel.load(Ordering::Relaxed)) else { return };
		unsafe extern "system" fn close(H: HWND, _: LPARAM) -> BOOL {

			let mut Class = [0u16; 16];
			let N = unsafe { GetClassNameW(H, &mut Class) }.max(0) as usize;
			if unsafe { IsWindowVisible(H) }.as_bool() && String::from_utf16_lossy(&Class[..N]) == "#32770" {
				let _ = unsafe { PostMessageW(Some(H), WM_CLOSE, WPARAM(0), LPARAM(0)) };
			}
			true.into()

		}
		let _ = unsafe { EnumThreadWindows(*Thread, Some(close), LPARAM(0)) };

	}
}

pub fn supervise_with<T: Send + 'static>(Op: Op, Life: Arc<Life>, Limit: Duration, Poll: Duration, Job: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> anyhow::Result<T> {

	let (Tx, Rx) = std::sync::mpsc::channel::<anyhow::Result<T>>();
	let Spawned = std::thread::Builder::new().name("fw-shell-engine".into()).spawn(move || {
		let R = std::panic::catch_unwind(std::panic::AssertUnwindSafe(Job)).unwrap_or_else(|_| Err(anyhow::anyhow!("the shell file engine's job panicked")));
		let _ = Tx.send(R);
	});
	if let Err(E) = Spawned {
		anyhow::bail!("the shell file engine's thread did not start: {E}");
	}
	let Began = Instant::now();
	loop {
		match Rx.recv_timeout(Poll) {
			Ok(R) => return R,
			Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
				Life.close_questions();
				if !Life.alive() && Began.elapsed() >= Limit && Life.quiet_for() >= Limit {
					let Waited = Began.elapsed();
					log::warn!("shell engine: {} did not start in {} s; the caller is told, the engine's thread is left", Op.what(), Waited.as_secs());
					return Err(EngineStalled { op: Op, waited: Waited }.into());
				}
			}
			Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => anyhow::bail!("the shell file engine's thread ended without an answer"),
		}
	}

}

pub fn supervise<T: Send + 'static>(Op: Op, Life: Arc<Life>, Job: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> anyhow::Result<T> {
	supervise_with(Op, Life, START_LIMIT, Duration::from_millis(100), Job)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn with_a_shell_everything_goes_to_the_engine() {
		for Op in [Op::Rename, Op::PermanentDelete, Op::RecycleDelete, Op::Copy, Op::Move, Op::RestoreFromBin, Op::DeleteFromBin] {
			assert_eq!(plan(Op, true), Plan::Shell, "{Op:?}");
		}
	}

	#[test]
	fn without_a_shell_each_kind_has_its_own_answer() {

		assert_eq!(plan(Op::Rename, false), Plan::Own, "a rename is a plain file call");
		assert_eq!(plan(Op::PermanentDelete, false), Plan::Own, "our parallel delete does it");
		for Op in [Op::RecycleDelete, Op::Copy, Op::Move, Op::RestoreFromBin, Op::DeleteFromBin] {
			assert_eq!(plan(Op, false), Plan::Refuse, "{Op:?} must be refused, never started");
		}

	}

	#[test]
	fn a_partly_done_operation_never_says_nothing_was_changed() {

		let Copy = PartlyDone { op: Op::Copy, left: Some(2) }.to_string();
		assert!(Copy.starts_with("2 items could not be copied") && Copy.contains("Everything else was done"), "{Copy}");
		assert!(!Copy.contains("Nothing was changed"));
		let Mv = PartlyDone { op: Op::Move, left: Some(1) }.to_string();
		assert!(Mv.starts_with("1 item could not be moved"), "{Mv}");
		let Del = PartlyDone { op: Op::PermanentDelete, left: None }.to_string();
		assert!(Del.starts_with("Some items could not be deleted") && !Del.contains("Nothing was changed"), "{Del}");

	}

	#[test]
	fn the_messages_say_what_is_true() {

		let M = NoShellEngine { op: Op::RecycleDelete }.to_string();
		assert!(M.contains("Recycle Bin") && M.contains("no shell is running") && M.contains("Nothing was changed"), "{M}");
		let S = EngineStalled { op: Op::Copy, waited: Duration::from_secs(60) }.to_string();
		assert!(S.contains("60 s") && S.contains("may still finish"), "{S}");

	}

	#[test]
	fn a_job_that_answers_is_not_hurried() {

		let R = supervise_with(Op::Rename, Life::new(), Duration::from_millis(50), Duration::from_millis(5), || Ok(7));
		assert_eq!(R.unwrap(), 7);
		let Life = Life::new();
		let L2 = Life.clone();
		let R = supervise_with(Op::Copy, Life, Duration::from_millis(50), Duration::from_millis(5), move || {
			L2.signal();
			std::thread::sleep(Duration::from_millis(300));
			Ok("done")
		});
		assert_eq!(R.unwrap(), "done", "no limit once the engine has started");

	}

	#[test]
	fn an_engine_that_never_starts_ends_the_wait_and_says_so() {

		let t = Instant::now();
		let R = supervise_with(Op::Rename, Life::new(), Duration::from_millis(100), Duration::from_millis(5), || {
			std::thread::sleep(Duration::from_secs(3));
			Ok(())
		});
		let E = R.expect_err("a stall");
		assert!(t.elapsed() < Duration::from_secs(2), "the caller was held for {:?}", t.elapsed());
		let Stalled = E.downcast_ref::<EngineStalled>().expect("the typed error");
		assert_eq!(Stalled.op, Op::Rename);

	}

	#[test]
	fn a_job_that_keeps_finding_items_is_not_given_up_on() {

		let Life = Life::new();
		let Beating = Life.clone();
		let R = supervise_with(Op::PermanentDelete, Life, Duration::from_millis(100), Duration::from_millis(5), move || {
			for _ in 0..10 {
				std::thread::sleep(Duration::from_millis(40));
				Beating.beat();
			}
			Ok(7)
		});
		assert_eq!(R.expect("no stall while the items keep coming"), 7);

	}

	fn a_question_during(Cancelled: bool, Patience: Duration) -> bool {

		use windows::Win32::UI::WindowsAndMessaging::{
			CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
		};
		let (Life, Cancel) = (Life::new(), Arc::new(AtomicBool::new(false)));
		let (OfJob, Flag) = (Life.clone(), Cancel.clone());
		supervise_with(Op::RecycleDelete, Life, Duration::from_secs(5), Duration::from_millis(5), move || {
			OfJob.signal();
			Ok(OfJob.while_working(&Flag.clone(), || unsafe {
				let H = CreateWindowExW(
					WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
					windows::core::w!("#32770"),
					windows::core::w!("rf test question"),
					WS_POPUP | WS_VISIBLE,
					-30000, -30000, 10, 10, None, None, None, None,
				)
				.unwrap();
				Flag.store(Cancelled, Ordering::Relaxed);
				let Shown = Instant::now();
				let mut Closed = false;
				while !Closed && Shown.elapsed() < Patience {
					let mut M = MSG::default();
					while PeekMessageW(&mut M, Some(H), 0, 0, PM_REMOVE).as_bool() {
						Closed |= M.message == WM_CLOSE;
						DispatchMessageW(&M);
					}
					std::thread::sleep(Duration::from_millis(2));
				}
				let _ = DestroyWindow(H);
				Closed
			}))
		})
		.unwrap()

	}

	#[test]
	fn a_cancel_closes_the_question_windows_asks() {
		assert!(a_question_during(true, Duration::from_secs(5)));
	}

	#[test]
	fn a_question_is_left_alone_without_a_cancel() {
		assert!(!a_question_during(false, Duration::from_millis(200)));
	}

	#[test]
	fn a_panic_and_a_job_error_come_back_as_errors() {

		let R = supervise_with::<()>(Op::Move, Life::new(), Duration::from_secs(5), Duration::from_millis(5), || panic!("boom"));
		assert!(R.unwrap_err().to_string().contains("panicked"));
		let R = supervise_with::<()>(Op::Move, Life::new(), Duration::from_secs(5), Duration::from_millis(5), || anyhow::bail!("the item is gone"));
		assert_eq!(R.unwrap_err().to_string(), "the item is gone");

	}

	#[test]
	fn the_forced_belief_is_scoped_to_the_closure_and_the_thread() {

		let Real = shell_present();
		with_no_shell(|| {
			assert!(!shell_present());
			with_forced_shell(true, || assert!(shell_present()));
			assert!(!shell_present(), "the outer belief is back");
			let Other = std::thread::spawn(shell_present).join().unwrap();
			assert_eq!(Other, Real);
		});
		assert_eq!(shell_present(), Real);

	}

	#[test]
	fn without_a_shell_a_test_that_needs_one_reports_itself_as_not_run() {

		with_no_shell(|| assert!(not_run_without_shell("a test")));
		with_forced_shell(true, || assert!(!not_run_without_shell("a test")));

	}
}
