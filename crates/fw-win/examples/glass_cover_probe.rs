fn main() {

	let A: Vec<i32> = std::env::args().skip(1).filter_map(|S| S.parse().ok()).collect();
	let Rect = if A.len() == 4 { (A[0], A[1], A[2].max(1) as u32, A[3].max(1) as u32) } else { (1080, 570, 400, 300) };
	unsafe {
		let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
	}
	let (Lines, Covered) = fw_win::glass::check::cover_survey(Rect);
	println!("windows that meet the rectangle {:?}, top of the z order first:", Rect);
	for L in &Lines {
		println!("  {L}");
	}
	println!("{} windows; together they hide the rectangle completely: {}", Lines.len(), if Covered { "YES" } else { "no" });

}
