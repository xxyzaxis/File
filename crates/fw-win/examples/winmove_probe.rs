use fw_win::dock::winmove;
use fw_win::dock::winops::WinRef;

fn rect(Hwnd: isize) -> String {

	use windows::Win32::Foundation::{HWND, RECT};
	use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
	let mut R = RECT::default();
	match unsafe { GetWindowRect(HWND(Hwnd as *mut _), &mut R) } {
		Ok(()) => format!("{},{} {}x{}", R.left, R.top, R.right - R.left, R.bottom - R.top),
		Err(E) => format!("no rectangle: {E}"),
	}

}

fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	for S in winmove::screens() {
		println!("monitor {}: work {},{} {}x{}", S.number, S.work.left, S.work.top, S.work.width(), S.work.height());
	}
	if Args.first().map(String::as_str) == Some("wait") {
		let (Some(Program), Some(n)) = (Args.get(1), Args.get(2).and_then(|n| n.parse::<u32>().ok())) else { return };
		let Known = winmove::known_windows();
		println!("waiting for a new window of {Program} ({} windows are there now)", Known.len());
		match winmove::wait_for_new_window(std::path::Path::new(Program), &Known, std::time::Duration::from_secs(20)) {
			Some(W) => {
				println!("found {}: {}", W.hwnd, rect(W.hwnd));
				let Done = winmove::move_to_screen(W, n);
				println!("after:  {}  (done: {Done})", rect(W.hwnd));
			}
			None => println!("none came"),
		}
		return;
	}
	let Some(Hwnd) = Args.first().and_then(|A| A.parse::<isize>().ok()) else { return };
	let mut Pid = 0u32;
	unsafe {
		windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(windows::Win32::Foundation::HWND(Hwnd as *mut _), Some(&mut Pid));
	}
	let W = WinRef { hwnd: Hwnd, pid: Pid };
	println!("before: {}", rect(Hwnd));
	let Done = match (Args.get(1).map(String::as_str), Args.get(2).and_then(|n| n.parse::<u32>().ok())) {
		(Some("move"), Some(n)) => winmove::move_to_screen(W, n),
		(Some("fit"), _) => winmove::fit_to_screen(W),
		_ => {
			println!("nothing asked");
			return;
		}
	};
	println!("after:  {}  (done: {Done})", rect(Hwnd));

}
