use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, HWND_MESSAGE, SMTO_BLOCK, SendMessageTimeoutW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_NULL,
};
use windows::core::w;

const EVERY: Duration = Duration::from_secs(2);
const HELD_FOR: Duration = Duration::from_secs(1);

pub fn worth_a_line(Held: Duration) -> bool {
	Held >= HELD_FOR
}

pub fn start(What: &'static str) {

	let Ok(H) = (unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("fw-ui-watch"), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) }) else {
		return;
	};
	let Raw = H.0 as isize;
	let _ = std::thread::Builder::new().name("ui-watch".into()).spawn(move || {
		let H = HWND(Raw as *mut _);
		loop {
			std::thread::sleep(EVERY);
			let Asked = Instant::now();
			if answers_within(H, HELD_FOR) {
				continue;
			}
			if !unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(H)) }.as_bool() {
				return;
			}
			log::warn!("ui held: the {What} window has not answered for {} ms", Asked.elapsed().as_millis());
			while !answers_within(H, Duration::from_secs(5)) {
				if !unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(H)) }.as_bool() {
					return;
				}
			}
			let Held = Asked.elapsed();
			if worth_a_line(Held) {
				log::warn!("ui held: the {What} window answered again after {} ms", Held.as_millis());
			}
		}
	});

}

fn answers_within(H: HWND, Limit: Duration) -> bool {

	let Ms = Limit.as_millis().min(u32::MAX as u128) as u32;
	let R = unsafe { SendMessageTimeoutW(H, WM_NULL, WPARAM(0), LPARAM(0), SMTO_BLOCK, Ms, None) };
	R.0 != 0

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_a_hold_of_a_second_or_more_is_written() {

		assert!(!worth_a_line(Duration::from_millis(200)));
		assert!(!worth_a_line(Duration::from_millis(999)));
		assert!(worth_a_line(Duration::from_millis(1000)));
		assert!(worth_a_line(Duration::from_secs(30)));

	}

	#[test]
	fn a_window_whose_thread_reads_its_messages_answers() {

		let (Tx, Rx) = std::sync::mpsc::channel();
		std::thread::spawn(move || unsafe {
			use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, TranslateMessage};
			let H = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).unwrap();
			Tx.send(H.0 as isize).unwrap();
			let mut M = MSG::default();
			while GetMessageW(&mut M, None, 0, 0).as_bool() {
				let _ = TranslateMessage(&M);
				DispatchMessageW(&M);
			}
		});
		let H = HWND(Rx.recv().unwrap() as *mut _);
		assert!(answers_within(H, Duration::from_secs(2)));

	}

	#[test]
	fn a_window_whose_thread_is_busy_does_not() {

		let (Tx, Rx) = std::sync::mpsc::channel();
		std::thread::spawn(move || unsafe {
			let H = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).unwrap();
			Tx.send(H.0 as isize).unwrap();
			std::thread::sleep(Duration::from_secs(3));
		});
		let H = HWND(Rx.recv().unwrap() as *mut _);
		let T = Instant::now();
		assert!(!answers_within(H, Duration::from_millis(300)));
		assert!(T.elapsed() >= Duration::from_millis(250));

	}
}
