use std::ffi::c_void;
use std::fs::File;
use std::io::BufWriter;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
	WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

struct Logger;

impl log::Log for Logger {
	fn enabled(&self, M: &log::Metadata) -> bool {
		M.target().starts_with("fw_win")
	}
	fn log(&self, R: &log::Record) {
		if self.enabled(R.metadata()) {
			println!("[log {}] {}", R.level(), R.args());
		}
	}
	fn flush(&self) {}
}

struct Cand {
	hwnd: isize,
	class: String,
	rect: RECT,
}

fn candidates() -> Vec<Cand> {

	unsafe extern "system" fn each(H: HWND, Lp: LPARAM) -> BOOL {

		let V = unsafe { &mut *(Lp.0 as *mut Vec<Cand>) };
		unsafe {
			if !IsWindowVisible(H).as_bool() || IsIconic(H).as_bool() {
				return BOOL(1);
			}
			let mut Cloaked = 0u32;
			if DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut c_void, 4).is_ok() && Cloaked != 0 {
				return BOOL(1);
			}
			let mut Aff = 0u32;
			if GetWindowDisplayAffinity(H, &mut Aff).is_err() || Aff != 0 {
				return BOOL(1);
			}
			let mut Pid = 0u32;
			GetWindowThreadProcessId(H, Some(&mut Pid));
			if Pid == GetCurrentProcessId() || GetWindowLongPtrW(H, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
				return BOOL(1);
			}
			let mut Name = [0u16; 128];
			let N = GetClassNameW(H, &mut Name).max(0) as usize;
			let Class = String::from_utf16_lossy(&Name[..N]);
			if ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow"].contains(&Class.as_str()) {
				return BOOL(1);
			}
			let mut R = RECT::default();
			if DwmGetWindowAttribute(H, DWMWA_EXTENDED_FRAME_BOUNDS, &mut R as *mut RECT as *mut c_void, size_of::<RECT>() as u32).is_err() {
				return BOOL(1);
			}
			V.push(Cand { hwnd: H.0 as isize, class: Class, rect: R });
		}
		BOOL(1)

	}
	let mut V: Vec<Cand> = Vec::new();
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut V as *mut Vec<Cand> as isize));
	}
	V

}

fn area(R: &RECT) -> i64 {
	((R.right - R.left).max(0) as i64) * ((R.bottom - R.top).max(0) as i64)
}

fn inter(a: &RECT, B: &RECT) -> RECT {
	RECT { left: a.left.max(B.left), top: a.top.max(B.top), right: a.right.min(B.right), bottom: a.bottom.min(B.bottom) }
}

fn save(Path: &str, W: u32, H: u32, Bgra: &[u8]) -> Result<(), Box<dyn std::error::Error>> {

	if let Some(Dir) = std::path::Path::new(Path).parent() {
		let _ = std::fs::create_dir_all(Dir);
	}
	let mut Rgb = Vec::with_capacity((W * H * 3) as usize);
	for P in Bgra.as_chunks::<4>().0 {
		Rgb.extend_from_slice(&[P[2], P[1], P[0]]);
	}
	let mut Enc = png::Encoder::new(BufWriter::new(File::create(Path)?), W, H);
	Enc.set_color(png::ColorType::Rgb);
	Enc.set_depth(png::BitDepth::Eight);
	Enc.write_header()?.write_image_data(&Rgb)?;
	Ok(())

}

fn ms(D: Duration) -> f64 {
	D.as_secs_f64() * 1000.0
}

fn main() {

	let Some(Out) = std::env::args().nth(1) else {
		eprintln!("usage: glass_capture_check OUT.png");
		std::process::exit(2);
	};
	let _apartment = fw_win::glass::check::enter_apartment();
	let _ = log::set_logger(&Logger).map(|()| log::set_max_level(log::LevelFilter::Debug));
	unsafe {
		let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
	}
	let MonitorAt = |X: i32, Y: i32| unsafe {
		let Hm = MonitorFromPoint(POINT { x: X, y: Y }, MONITOR_DEFAULTTOPRIMARY);
		let mut Mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
		let _ = GetMonitorInfoW(Hm, &mut Mi);
		Mi.rcMonitor
	};
	let Primary = MonitorAt(0, 0);
	let All = candidates();
	println!("{} eligible top-level windows (visible, uncloaked, not minimised, affinity 0, not ours)", All.len());
	for C in &All {
		println!("  eligible: class '{}' rect ({},{})-({},{})", C.class, C.rect.left, C.rect.top, C.rect.right, C.rect.bottom);
	}
	let OnPrimary = |C: &Cand| area(&inter(&C.rect, &Primary));
	let mut Pick = All.iter().filter(|C| OnPrimary(C) * 100 >= area(&Primary)).max_by_key(|C| OnPrimary(C));
	if Pick.is_none() {
		Pick = All.iter().max_by_key(|C| area(&C.rect));
		if Pick.is_some() {
			println!("no eligible window on the primary monitor: the largest one on another monitor is used, and that monitor is captured");
		}
	}
	let At = Pick.map_or((0, 0), |C| ((C.rect.left + C.rect.right) / 2, (C.rect.top + C.rect.bottom) / 2));
	let Mon = MonitorAt(At.0, At.1);
	let (List, Window): (Vec<isize>, Option<&Cand>) = match Pick {
		Some(C) => {
			println!(
				"excluded window: class '{}', rect ({},{})-({},{}) = {}x{} px, display affinity 0 (not changed, only read)",
				C.class,
				C.rect.left,
				C.rect.top,
				C.rect.right,
				C.rect.bottom,
				C.rect.right - C.rect.left,
				C.rect.bottom - C.rect.top
			);
			(vec![C.hwnd], Some(C))
		}
		None => {
			println!("no visible window with display affinity 0 exists: the list stays empty");
			(vec![], None)
		}
	};

	let WithList = match fw_win::glass::check::run(&List, Duration::from_secs(5), At) {
		Ok(R) => R,
		Err(E) => {
			println!("RESULT: capture session not run: {E}");
			return;
		}
	};
	println!(
		"captured monitor ({},{})-({},{}), picture {}x{}",
		WithList.monitor.0, WithList.monitor.1, WithList.monitor.2, WithList.monitor.3, WithList.width, WithList.height
	);
	println!(
		"timings: session made and started {:.1} ms; SetWindowExclusionList call {:.2} ms; first picture made with the list {:.1} ms after the start; {} frames delivered meanwhile; session reports {:?} windows in its list",
		ms(WithList.open),
		ms(WithList.list_call),
		ms(WithList.first_image),
		WithList.frames,
		WithList.reported
	);
	match save(&Out, WithList.width, WithList.height, &WithList.bgra) {
		Ok(()) => println!("saved {Out}"),
		Err(E) => {
			println!("RESULT: cannot save the picture: {E}");
			return;
		}
	}

	if let Some(C) = Window {
		match fw_win::glass::check::run(&[], Duration::from_secs(5), At) {
			Ok(Plain) if (Plain.width, Plain.height) == (WithList.width, WithList.height) => {
				let R = inter(&RECT { left: C.rect.left - Mon.left, top: C.rect.top - Mon.top, right: C.rect.right - Mon.left, bottom: C.rect.bottom - Mon.top }, &RECT { left: 0, top: 0, right: Plain.width as i32, bottom: Plain.height as i32 });
				let (mut Inside, mut Differ) = (0u64, 0u64);
				let W = Plain.width as usize;
				for Y in R.top.max(0)..R.bottom {
					for X in R.left.max(0)..R.right {
						let I = (Y as usize * W + X as usize) * 4;
						Inside += 1;
						if (0..3).any(|K| (Plain.bgra[I + K] as i32 - WithList.bgra[I + K] as i32).abs() > 8) {
							Differ += 1;
						}
					}
				}
				println!(
					"inside the window's rectangle {:.1} % of {} px differ between the capture without the window and the capture with it (about 100 % when it is left out, 0 when it is not)",
					Differ as f64 * 100.0 / Inside.max(1) as f64,
					Inside
				);
			}
			Ok(_) => println!("second capture has another size, not compared"),
			Err(E) => println!("second capture failed: {E}"),
		}
	}
	println!("RESULT: done, sessions closed");

}
