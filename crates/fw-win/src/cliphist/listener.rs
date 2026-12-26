use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fw_core::cliphist::Kept;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, GetClipboardOwner, RemoveClipboardFormatListener};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
	TranslateMessage, WM_CLIPBOARDUPDATE, WM_CLOSE, WM_DESTROY, WNDCLASSEXW,
};
use windows::core::w;

#[derive(Default)]
pub struct Own {
	expecting: AtomicBool,
	seq: AtomicU32,
	at_ms: AtomicU64,
}

pub fn is_own(Expecting: bool, OwnSeq: u32, OwnAgeMs: Option<u64>, Seq: u32) -> bool {

	if Expecting {
		return true;
	}
	match OwnAgeMs {
		Some(Age) if OwnSeq != 0 && Age <= 2_000u64 => (Seq.wrapping_sub(OwnSeq) as i32) <= 0,
		_ => false,
	}

}

pub struct Listener {
	hwnd: isize,
	thread: parking_lot::Mutex<Option<std::thread::JoinHandle<()>>>,
	own: Arc<Own>,
	start: Instant,
}

struct State {
	on_item: Box<dyn Fn(Kept) + Send>,
	own: Arc<Own>,
	start: Instant,
	last_seen: u32,
}

thread_local! {
	static STATE: std::cell::RefCell<Option<State>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
	match Msg {
		WM_CLIPBOARDUPDATE => {
			on_update(Hwnd);
			LRESULT(0)
		}
		WM_CLOSE => {
			unsafe {
				let _ = RemoveClipboardFormatListener(Hwnd);
				let _ = DestroyWindow(Hwnd);
			}
			LRESULT(0)
		}
		WM_DESTROY => {
			unsafe { PostQuitMessage(0) };
			LRESULT(0)
		}
		_ => unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) },
	}
}

fn on_update(Hwnd: HWND) {
	STATE.with(|S| {
		let mut S = S.borrow_mut();
		let Some(St) = S.as_mut() else { return };
		if crate::clipboard::sequence() == St.last_seen {
			return;
		}
		std::thread::sleep(Duration::from_millis(40u64));
		let Seq = crate::clipboard::sequence();
		St.last_seen = Seq;
		let Age = {
			let At = St.own.at_ms.load(Ordering::Acquire);
			(At != 0).then(|| (St.start.elapsed().as_millis() as u64).saturating_sub(At))
		};
		let Ours = is_own(St.own.expecting.load(Ordering::Acquire), St.own.seq.load(Ordering::Acquire), Age, Seq)
			|| unsafe { GetClipboardOwner() }.is_ok_and(|O| O == Hwnd);
		match super::read::snapshot(Hwnd, Ours) {
			Ok(super::read::Outcome::Item(kept)) => (St.on_item)(kept),
			Ok(super::read::Outcome::Skipped(Why)) => log::debug!("clipboard history: a change was not recorded ({Why:?})"),
			Ok(super::read::Outcome::Nothing) => {}
			Err(E) => log::info!("clipboard history: the clipboard could not be read: {E}"),
		}
	});
}

pub fn start(OnItem: impl Fn(Kept) + Send + 'static) -> anyhow::Result<Listener> {

	let Own = Arc::new(Own::default());
	let start = Instant::now();
	let (Tx, Rx) = std::sync::mpsc::channel::<anyhow::Result<isize>>();
	let St = State { on_item: Box::new(OnItem), own: Own.clone(), start, last_seen: crate::clipboard::sequence() };
	let Thread = std::thread::Builder::new().name("fw-cliplisten".into()).spawn(move || unsafe {
		let Hinst = GetModuleHandleW(None).unwrap_or_default();
		let Class = w!("FoldwickClipListener");
		let Wc = WNDCLASSEXW {
			cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
			lpfnWndProc: Some(wndproc),
			hInstance: Hinst.into(),
			lpszClassName: Class,
			..Default::default()
		};
		RegisterClassExW(&Wc);
		let Hwnd = match CreateWindowExW(Default::default(), Class, w!(""), Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(Hinst.into()), None) {
			Ok(H) => H,
			Err(E) => {
				let _ = Tx.send(Err(anyhow::anyhow!("the listener window: {E}")));
				return;
			}
		};
		if let Err(E) = AddClipboardFormatListener(Hwnd) {
			let _ = DestroyWindow(Hwnd);
			let _ = Tx.send(Err(anyhow::anyhow!("AddClipboardFormatListener: {E}")));
			return;
		}
		STATE.with(|S| *S.borrow_mut() = Some(St));
		let _ = Tx.send(Ok(Hwnd.0 as isize));
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
		STATE.with(|S| *S.borrow_mut() = None);
	})?;
	let Hwnd = Rx.recv_timeout(Duration::from_secs(5)).map_err(|_| anyhow::anyhow!("the listener thread did not start"))??;
	Ok(Listener { hwnd: Hwnd, thread: parking_lot::Mutex::new(Some(Thread)), own: Own, start })

}

impl Listener {
	pub fn owner(&self) -> HWND {
		HWND(self.hwnd as *mut _)
	}

	pub fn begin_own_write(&self) {
		self.own.expecting.store(true, Ordering::Release);
	}

	pub fn end_own_write(&self) {

		self.own.seq.store(crate::clipboard::sequence(), Ordering::Release);
		self.own.at_ms.store((self.start.elapsed().as_millis() as u64).max(1), Ordering::Release);
		self.own.expecting.store(false, Ordering::Release);

	}

	pub fn stop(&self) {

		let Some(T) = self.thread.lock().take() else { return };
		unsafe {
			let _ = PostMessageW(Some(self.owner()), WM_CLOSE, WPARAM(0), LPARAM(0));
		}
		drop(T);

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn during_our_write_everything_is_ours() {
		assert!(is_own(true, 0, None, 5));
	}

	#[test]
	fn after_our_write_old_numbers_within_two_seconds_are_ours_and_newer_ones_are_not() {

		assert!(is_own(false, 10, Some(100), 10));
		assert!(is_own(false, 10, Some(100), 9));
		assert!(!is_own(false, 10, Some(100), 11), "a copy made after ours");
		assert!(!is_own(false, 10, Some(2_001), 10), "too long ago");
		assert!(!is_own(false, 0, None, 3), "no write of ours yet");

	}

	#[test]
	fn the_sequence_number_may_wrap() {

		assert!(is_own(false, 2, Some(10), u32::MAX), "just before the wrap is older");
		assert!(!is_own(false, u32::MAX, Some(10), 1));

	}
}
