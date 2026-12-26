use fw_shellguard::statefile::{self, ShellStateFile};
use fw_shellguard::tbmodel::{self, MonitorGeom};
use fw_shellguard::tbwork;
use fw_shellguard::win::tbwin::list_taskbar_windows;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};

use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::core::BOOL;

unsafe extern "system" fn mon_cb(Hmon: HMONITOR, _dc: HDC, _r: *mut RECT, Lparam: LPARAM) -> BOOL {

	unsafe {
		let List = &mut *(Lparam.0 as *mut Vec<MonitorGeom>);
		let mut Mi = MONITORINFOEXW::default();
		Mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
		if GetMonitorInfoW(Hmon, &mut Mi.monitorInfo as *mut _ as *mut _).as_bool() {
			let Name = String::from_utf16_lossy(&Mi.szDevice).trim_end_matches('\0').to_string();
			let (r, W) = (Mi.monitorInfo.rcMonitor, Mi.monitorInfo.rcWork);
			List.push(MonitorGeom { id: Name, rect: [r.left, r.top, r.right, r.bottom], work: [W.left, W.top, W.right, W.bottom], primary: Mi.monitorInfo.dwFlags & 1u32 != 0 });
		}
	}
	BOOL(1)

}

fn main() {

	unsafe {
		let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
	}
	let mut Mons: Vec<MonitorGeom> = Vec::new();
	unsafe {
		let _ = EnumDisplayMonitors(None, None, Some(mon_cb), LPARAM(&mut Mons as *mut Vec<MonitorGeom> as isize));
	}
	println!("taskbar_probe (read-only)");
	println!("monitors: {}", Mons.len());
	for (I, M) in Mons.iter().enumerate() {
		println!("  monitor {I}: rect {:?} work {:?}", M.rect, M.work);
	}
	let Live = match list_taskbar_windows() {
		Ok(L) => L,
		Err(E) => {
			println!("could not list the windows: {E}");
			return;
		}
	};
	println!("taskbar-class windows: {}", Live.len());
	let On = |R: [i32; 4]| Mons.iter().position(|M| R[0] < M.rect[2] && R[2] > M.rect[0] && R[1] < M.rect[3] && R[3] > M.rect[1]);
	for W in &Live {
		println!("  class {} visible {} owner is Explorer {} rect {:?} monitor {:?}", W.class, W.visible, W.explorer, W.rect, On(W.rect));
	}
	let Would = tbmodel::windows_to_hide(&Live);
	println!("would hide: {} window(s)", Would.len());
	let Bars: Vec<[i32; 4]> = Live.iter().filter(|W| W.explorer && tbmodel::is_taskbar_class(&W.class)).map(|W| W.rect).collect();
	for (Label, Band) in [("dock_reserve on, a 78 px band", Some(78)), ("dock_reserve off", None)] {
		let Plan = tbwork::plan_edge(&Mons, &Bars, Band);
		println!("work-area rule, {Label}:");
		for (I, M) in Plan.monitors.iter().enumerate() {
			println!("  monitor {I}: {:?}; work area now {:?}, wanted {:?}, the user's own without the dock {:?}", M.verdict, M.work_now, M.target, M.user_work);
		}
		if !Plan.any_ours() {
			println!("  no change (no taskbar to hide, or another toolbar reserves room)");
		}
	}
	let Dir = fw_shellguard::paths::state_dir(None, &|K| std::env::var_os(K));
	let St = ShellStateFile::peek(&statefile::path_in(&Dir));
	println!(
		"state file: {:?}; record of hidden windows: {}; pending_restore: {}",
		St.status,
		St.hidden_taskbar().map_or_else(|| if St.has_hidden_taskbar_key() { "unreadable".to_string() } else { "none".to_string() }, |R| format!("{} window(s)", R.windows.len())),
		St.pending_restore()
	);

}
