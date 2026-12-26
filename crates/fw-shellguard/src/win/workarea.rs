use std::ffi::c_void;

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{SPI_SETWORKAREA, SPIF_SENDCHANGE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
use windows::core::BOOL;

use crate::statefile::WorkAreaRec;
use crate::sys::WorkAreas;
use crate::tbmodel::MonitorGeom;
use crate::tbwork;

fn aware<R>(F: impl FnOnce() -> R) -> R {
	unsafe {
		let Previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
		let Result = F();
		if !Previous.is_invalid() {
			SetThreadDpiAwarenessContext(Previous);
		}
		Result
	}
}

pub fn set_work_area(Rect: [i32; 4]) -> Result<(), String> {

	let [Left, Top, Right, Bottom] = Rect;
	if Right <= Left || Bottom <= Top {
		return Err("an empty rectangle".into());
	}
	let mut R = RECT { left: Left, top: Top, right: Right, bottom: Bottom };
	aware(|| unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut R as *mut RECT as *mut c_void), SPIF_SENDCHANGE) }).map_err(|E| E.to_string())

}

pub fn hold_work_area(To: [i32; 4]) -> Result<(), String> {

	let [Left, Top, Right, Bottom] = To;
	if Right <= Left || Bottom <= Top {
		return Err("an empty rectangle".into());
	}
	let mut R = RECT { left: Left, top: Top, right: Right, bottom: Bottom };
	aware(|| unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut R as *mut RECT as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }).map_err(|E| E.to_string())

}

unsafe extern "system" fn monitor_cb(Hmon: HMONITOR, _dc: HDC, _r: *mut RECT, Lparam: LPARAM) -> BOOL {

	unsafe {
		let List = &mut *(Lparam.0 as *mut Vec<MonitorGeom>);
		let mut Mi = MONITORINFOEXW::default();
		Mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
		if GetMonitorInfoW(Hmon, &mut Mi.monitorInfo as *mut _ as *mut _).as_bool() {
			let Name = String::from_utf16_lossy(&Mi.szDevice).trim_end_matches('\0').to_string();
			let (r, W) = (Mi.monitorInfo.rcMonitor, Mi.monitorInfo.rcWork);
			List.push(MonitorGeom { id: Name, rect: [r.left, r.top, r.right, r.bottom], work: [W.left, W.top, W.right, W.bottom], primary: Mi.monitorInfo.dwFlags & 1 != 0 });
		}
	}
	BOOL(1)

}

fn monitors_now() -> Vec<MonitorGeom> {

	let mut V: Vec<MonitorGeom> = Vec::new();
	aware(|| unsafe {
		let _ = EnumDisplayMonitors(None, None, Some(monitor_cb), LPARAM(&mut V as *mut Vec<MonitorGeom> as isize));
	});
	V

}

fn shown_taskbars() -> Vec<[i32; 4]> {
	aware(crate::win::tbwin::list_taskbar_windows).map(|L| L.iter().filter(|W| W.explorer && W.visible).map(|W| W.rect).collect()).unwrap_or_default()
}

pub struct RealWorkAreas;

impl WorkAreas for RealWorkAreas {
	fn restore(&mut self, Saved: &[WorkAreaRec]) -> Result<(), String> {

		let Back = tbwork::work_restore(Saved, &monitors_now(), &shown_taskbars(), None);
		let Failed = Back.put.iter().filter(|Rect| set_work_area(**Rect).is_err()).count();
		if Failed == 0 { Ok(()) } else { Err(format!("{Failed} work area(s) could not be restored")) }

	}
}
