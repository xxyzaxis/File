use fw_core::desktop::geom::{Rect, Size};
use fw_core::desktop::layout::MonitorSpec;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
	DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{
	DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;
use windows::core::{BOOL, PCWSTR};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
	pub device_key: String,
	pub adapter_name: String,
	pub rect: Rect,
	pub work: Rect,
	pub primary: bool,
	pub dpi: u32,
	pub scale_percent: u32,
}

impl MonitorInfo {
	pub fn spec(&self) -> MonitorSpec {
		MonitorSpec {
			device: self.device_key.clone(),
			size: Size::new(self.rect.width().max(0) as u32, self.rect.height().max(0) as u32),
			scale_percent: self.scale_percent,
			work: self.work.offset(-self.rect.left, -self.rect.top).intersect(&Rect::from_size(0, 0, self.rect.width().max(0) as u32, self.rect.height().max(0) as u32)),
			primary: self.primary,
			rect: self.rect,
		}
	}
}

pub fn make_process_per_monitor_aware() -> bool {
	unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() }
}

fn rect(R: RECT) -> Rect {
	Rect::new(R.left, R.top, R.right, R.bottom)
}

fn interface_path(Adapter: &[u16; 32]) -> Option<String> {

	let mut Dd = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
	if !unsafe { EnumDisplayDevicesW(PCWSTR(Adapter.as_ptr()), 0, &mut Dd, EDD_GET_DEVICE_INTERFACE_NAME) }.as_bool() {
		return None;
	}
	let S = crate::wide::from_wide(&Dd.DeviceID);
	(!S.is_empty()).then_some(S)

}

unsafe extern "system" fn collect(H: HMONITOR, _: HDC, _: *mut RECT, Data: LPARAM) -> BOOL {

	let Out = unsafe { &mut *(Data.0 as *mut Vec<MonitorInfo>) };
	let mut Mi = MONITORINFOEXW::default();
	Mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
	if unsafe { GetMonitorInfoW(H, &mut Mi as *mut MONITORINFOEXW as *mut MONITORINFO) }.as_bool() {
		let (mut Dx, mut Dy) = (96u32, 96u32);
		let _ = unsafe { GetDpiForMonitor(H, MDT_EFFECTIVE_DPI, &mut Dx, &mut Dy) };
		let Dpi = Dx.max(96);
		let AdapterName = crate::wide::from_wide(&Mi.szDevice);
		Out.push(MonitorInfo {
			device_key: interface_path(&Mi.szDevice).unwrap_or_else(|| AdapterName.clone()),
			adapter_name: AdapterName,
			rect: rect(Mi.monitorInfo.rcMonitor),
			work: rect(Mi.monitorInfo.rcWork),
			primary: Mi.monitorInfo.dwFlags & 1 != 0,
			dpi: Dpi,
			scale_percent: (Dpi * 100 + 48) / 96,
		});
	}
	BOOL(1)

}

pub fn ensure_unique_keys(Monitors: &mut [MonitorInfo]) {

	let mut Seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
	for M in Monitors.iter_mut() {
		let Count = Seen.entry(M.device_key.clone()).or_insert(0);
		*Count += 1;
		if *Count > 1 {
			M.device_key = format!("{}#{}", M.device_key, M.adapter_name);
			let Count2 = Seen.entry(M.device_key.clone()).or_insert(0);
			*Count2 += 1;
			if *Count2 > 1 {
				M.device_key = format!("{}#{Count2}", M.device_key);
			}
		}
	}

}

struct Aware(DPI_AWARENESS_CONTEXT);

impl Aware {
	fn enter() -> Aware {
		Aware(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
	}
}

impl Drop for Aware {
	fn drop(&mut self) {
		unsafe {
			SetThreadDpiAwarenessContext(self.0);
		}
	}
}

pub fn list() -> Vec<MonitorInfo> {

	let _aware = Aware::enter();
	let mut V: Vec<MonitorInfo> = Vec::new();
	unsafe {
		let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut V as *mut Vec<MonitorInfo> as isize));
	}
	V.sort_by_key(|M| (!M.primary, M.rect.left, M.rect.top));
	ensure_unique_keys(&mut V);
	V

}

pub fn device_rects(Ms: &[MonitorInfo]) -> Vec<(String, Rect)> {
	Ms.iter().map(|M| (M.device_key.clone(), M.rect)).collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn there_is_at_least_one_monitor_and_exactly_one_primary_first() {

		let Ms = list();
		assert!(!Ms.is_empty());
		assert!(Ms[0].primary);
		assert_eq!(Ms.iter().filter(|M| M.primary).count(), 1);
		for M in &Ms {
			assert!(!M.rect.is_empty() && !M.device_key.is_empty() && M.scale_percent >= 100);
			assert!(M.work.intersect(&M.rect) == M.work, "the work area is inside the monitor");
			let S = M.spec();
			assert_eq!(S.work, M.work.offset(-M.rect.left, -M.rect.top), "work in monitor-local coordinates");
		}

	}

	#[test]
	fn listing_monitors_restores_the_thread_dpi_context() {

		use windows::Win32::UI::HiDpi::{AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_UNAWARE, GetThreadDpiAwarenessContext};
		let Before = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE) };
		let Ms = list();
		let After = unsafe { GetThreadDpiAwarenessContext() };
		unsafe {
			SetThreadDpiAwarenessContext(Before);
		}
		assert!(!Ms.is_empty());
		assert!(unsafe { AreDpiAwarenessContextsEqual(After, DPI_AWARENESS_CONTEXT_UNAWARE) }.as_bool());

	}

	#[test]
	fn spec_translates_the_work_area_to_monitor_coordinates() {

		let M = MonitorInfo {
			device_key: "K".into(),
			adapter_name: "\\\\.\\DISPLAY2".into(),
			rect: Rect::new(-1440, -560, 0, 2000),
			work: Rect::new(-1440, -560, 0, 1900),
			primary: false,
			dpi: 120,
			scale_percent: 125,
		};
		let S = M.spec();
		assert_eq!((S.size, S.work, S.scale_percent, S.rect), (Size::new(1440, 2560), Rect::new(0, 0, 1440, 2460), 125, M.rect));

	}

	#[test]
	fn duplicate_device_keys_are_disambiguated_while_unique_keys_stay_intact() {

		let Mk = |Key: &str, Adapter: &str, Left: i32| MonitorInfo {
			device_key: Key.into(),
			adapter_name: Adapter.into(),
			rect: Rect::new(Left, 0, Left + 1920, 1080),
			work: Rect::new(Left, 0, Left + 1920, 1040),
			primary: Left == 0,
			dpi: 96,
			scale_percent: 100,
		};
		let mut Ms = vec![Mk("SAME", r"\\.\DISPLAY1", 0), Mk("SAME", r"\\.\DISPLAY2", 1920), Mk("UNIQUE", r"\\.\DISPLAY3", 3840)];
		ensure_unique_keys(&mut Ms);
		assert_eq!(Ms[0].device_key, "SAME");
		assert_ne!(Ms[1].device_key, Ms[0].device_key);
		assert_eq!(Ms[2].device_key, "UNIQUE");

	}
}
