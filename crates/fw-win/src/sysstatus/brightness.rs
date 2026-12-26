use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use windows::Win32::Devices::Display::{DISPLAY_BRIGHTNESS, IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS, IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS};
use windows::Win32::Devices::Display::{DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR, PHYSICAL_MONITOR, SetMonitorBrightness};
use windows::Win32::Devices::Display::{GetVCPFeatureAndVCPFeatureReply, SetVCPFeature};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, LPARAM, POINT, RECT};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::core::BOOL;

use super::{Shared, Subscription, init_mta};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BrightnessSnapshot {
	pub available: bool,
	pub min: u32,
	pub value: u32,
	pub max: u32,
}

impl BrightnessSnapshot {
	pub fn fraction(&self) -> f32 {
		to_fraction(self.min, self.value, self.max)
	}

	pub fn value_at(&self, Fraction: f32) -> u32 {
		from_fraction(self.min, self.max, Fraction)
	}
}

pub fn to_fraction(Min: u32, Value: u32, Max: u32) -> f32 {

	if Max <= Min {
		return 0.0;
	}
	(Value.clamp(Min, Max) - Min) as f32 / (Max - Min) as f32

}

pub fn from_fraction(Min: u32, Max: u32, Fraction: f32) -> u32 {

	if Max <= Min {
		return Min;
	}
	let F = if Fraction.is_nan() { 0.0 } else { Fraction.clamp(0.0, 1.0) };
	Min + (F * (Max - Min) as f32).round() as u32

}

pub struct Brightness {
	queue: Arc<Shared<u32>>,
	wake: std::sync::mpsc::Sender<Msg>,
	_end: Subscription,
}

enum Msg {
	Write,
	Quit,
}

impl Brightness {
	pub fn set(&self, Value: u32) {
		if self.queue.push(Value) {
			let _ = self.wake.send(Msg::Write);
		}
	}
}

pub fn open(Callback: impl Fn(&BrightnessSnapshot) + Send + 'static) -> Brightness {

	let Queue = Shared::<u32>::new();
	let (Tx, Rx) = channel::<Msg>();
	let Q = Queue.clone();
	let Spawned = std::thread::Builder::new().name("fw-brightness".into()).spawn(move || work(Rx, Q, Callback));
	if let Err(E) = Spawned {
		log::warn!("brightness: the thread did not start: {E}");
	}
	let Quit = Tx.clone();
	Brightness { queue: Queue, wake: Tx, _end: Subscription::new(move || { let _ = Quit.send(Msg::Quit); }) }

}

pub fn read_once() -> BrightnessSnapshot {

	init_mta();
	first_reading().1

}

const TRIES: u32 = 3;
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_millis(250);

fn first_reading() -> (Option<Monitors>, BrightnessSnapshot) {

	let mut Monitors = Monitors::primary();
	let mut Snap = BrightnessSnapshot::default();
	for Attempt in 0..TRIES {
		if Attempt > 0 {
			std::thread::sleep(RETRY_AFTER);
			Monitors = Monitors::primary();
		}
		Snap = Monitors.as_ref().and_then(|M| M.read()).unwrap_or_default();
		if Snap.available {
			break;
		}
		log::debug!("brightness: no answer from the monitor (try {} of {TRIES})", Attempt + 1);
	}
	(Monitors, Snap)

}

fn work(Rx: Receiver<Msg>, Queue: Arc<Shared<u32>>, Callback: impl Fn(&BrightnessSnapshot)) {

	init_mta();
	let (Monitors, Snap) = first_reading();
	Callback(&Snap);
	let Some(M) = Monitors.filter(|_| Snap.available) else { return };
	while let Ok(Msg) = Rx.recv() {
		if matches!(Msg, Msg::Quit) {
			break;
		}
		if let Some(V) = Queue.take() {
			M.write(V.clamp(Snap.min, Snap.max));
		}
	}

}

pub struct Screens {
	queue: Arc<std::sync::Mutex<Vec<Option<u32>>>>,
	wake: std::sync::mpsc::Sender<Msg>,
	_end: Subscription,
}

impl Screens {
	pub fn set(&self, Index: usize, Value: u32) {

		if let Ok(mut Q) = self.queue.lock() {
			if Q.len() <= Index {
				Q.resize(Index + 1, None);
			}
			Q[Index] = Some(Value);
		}
		let _ = self.wake.send(Msg::Write);

	}
}

pub fn primary_first<T: PartialEq + Copy>(All: Vec<T>, Primary: T) -> Vec<T> {

	let mut Out: Vec<T> = All.iter().copied().filter(|M| *M == Primary).take(1).collect();
	Out.extend(All.into_iter().filter(|M| *M != Primary));
	Out

}

unsafe extern "system" fn collect_display(Monitor: HMONITOR, _: HDC, _: *mut RECT, List: LPARAM) -> BOOL {

	unsafe { (*(List.0 as *mut Vec<isize>)).push(Monitor.0 as isize) };
	BOOL(1)

}

fn displays() -> Vec<isize> {

	let mut All: Vec<isize> = Vec::new();
	let Primary = unsafe {
		let _ = EnumDisplayMonitors(None, None, Some(collect_display), LPARAM(&mut All as *mut Vec<isize> as isize));
		MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY).0 as isize
	};
	primary_first(All, Primary)

}

struct Lcd(HANDLE);

pub fn lcd_level(OnMains: u8, OnBattery: u8, MainsNow: bool) -> u32 {
	u32::from(if MainsNow { OnMains } else { OnBattery }.min(100))
}

impl Lcd {
	fn open() -> Option<Lcd> {
		unsafe { CreateFileW(windows::core::w!(r"\\.\LCD"), (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok().map(Lcd)
	}

	fn read(&self) -> Option<BrightnessSnapshot> {

		let (mut Levels, mut Got) = (DISPLAY_BRIGHTNESS::default(), 0u32);
		unsafe { DeviceIoControl(self.0, IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS, None, 0, Some(&mut Levels as *mut _ as *mut _), size_of::<DISPLAY_BRIGHTNESS>() as u32, Some(&mut Got), None) }.ok()?;
		let mut Power = SYSTEM_POWER_STATUS::default();
		let Mains = unsafe { GetSystemPowerStatus(&mut Power) }.is_ok() && Power.ACLineStatus == 1;
		Some(BrightnessSnapshot { available: true, min: 0, value: lcd_level(Levels.ucACBrightness, Levels.ucDCBrightness, Mains), max: 100 })

	}

	fn write(&self, Value: u32) {

		let Level = Value.min(100) as u8;
		let (Levels, mut Got) = (DISPLAY_BRIGHTNESS { ucDisplayPolicy: 3u8, ucACBrightness: Level, ucDCBrightness: Level }, 0u32);
		unsafe {
			let _ = DeviceIoControl(self.0, IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS, Some(&Levels as *const _ as *const _), size_of::<DISPLAY_BRIGHTNESS>() as u32, None, 0, Some(&mut Got), None);
		}

	}
}

impl Drop for Lcd {
	fn drop(&mut self) {
		unsafe {
			let _ = CloseHandle(self.0);
		}
	}
}

pub fn open_all(External: bool, Callback: impl Fn(&[BrightnessSnapshot]) + Send + 'static) -> Screens {

	let Queue = Arc::new(std::sync::Mutex::new(Vec::new()));
	let (Tx, Rx) = channel::<Msg>();
	let Q = Queue.clone();
	let Spawned = std::thread::Builder::new().name("fw-brightness".into()).spawn(move || {
		init_mta();
		let lcd = Lcd::open().and_then(|L| L.read().map(|s| (L, s)));
		let Opened: Vec<(Option<Monitors>, BrightnessSnapshot)> = External.then(displays).unwrap_or_default().into_iter().map(|D| reading_of(|| Monitors::of(HMONITOR(D as *mut _)))).collect();
		let Snaps: Vec<BrightnessSnapshot> = lcd.iter().map(|(_, s)| *s).chain(Opened.iter().map(|(_, s)| *s)).collect();
		let FirstDdc = usize::from(lcd.is_some());
		Callback(&Snaps);
		if !Snaps.iter().any(|s| s.available) {
			return;
		}
		while let Ok(Msg) = Rx.recv() {
			if matches!(Msg, Msg::Quit) {
				break;
			}
			let Asked: Vec<Option<u32>> = Q.lock().map(|mut Q| Q.iter_mut().map(Option::take).collect()).unwrap_or_default();
			for (I, V) in Asked.into_iter().enumerate() {
				let Some(V) = V else { continue };
				if I < FirstDdc {
					if let Some((Panel, Snap)) = &lcd {
						Panel.write(V.clamp(Snap.min, Snap.max));
					}
				} else if let Some((Some(M), Snap)) = Opened.get(I - FirstDdc)
					&& Snap.available
				{
					M.write(V.clamp(Snap.min, Snap.max));
				}
			}
		}
	});
	if let Err(E) = Spawned {
		log::warn!("brightness: the thread did not start: {E}");
	}
	let Quit = Tx.clone();
	Screens { queue: Queue, wake: Tx, _end: Subscription::new(move || { let _ = Quit.send(Msg::Quit); }) }

}

fn reading_of(open: impl Fn() -> Option<Monitors>) -> (Option<Monitors>, BrightnessSnapshot) {

	let mut Monitors = open();
	let mut Snap = BrightnessSnapshot::default();
	for Attempt in 0..TRIES {
		if Attempt > 0 {
			std::thread::sleep(RETRY_AFTER);
			Monitors = open();
		}
		Snap = Monitors.as_ref().and_then(|M| M.read()).unwrap_or_default();
		if Snap.available {
			break;
		}
	}
	(Monitors, Snap)

}

struct Monitors {
	all: Vec<PHYSICAL_MONITOR>,
	answered: std::cell::Cell<Option<(usize, bool)>>,
	last_write: std::cell::Cell<Option<std::time::Instant>>,
}

const WRITE_GAP: std::time::Duration = std::time::Duration::from_millis(150);

impl Monitors {
	fn primary() -> Option<Monitors> {
		Monitors::of(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
	}

	fn of(Hmon: HMONITOR) -> Option<Monitors> {
		unsafe {
			let mut N = 0u32;
			GetNumberOfPhysicalMonitorsFromHMONITOR(Hmon, &mut N).ok()?;
			if N == 0 {
				return None;
			}
			let mut All = vec![PHYSICAL_MONITOR::default(); N as usize];
			GetPhysicalMonitorsFromHMONITOR(Hmon, &mut All).ok()?;
			Some(Monitors { all: All, answered: Default::default(), last_write: Default::default() })
		}
	}

	fn read(&self) -> Option<BrightnessSnapshot> {

		for (I, M) in self.all.iter().enumerate() {
			let Handle = M.hPhysicalMonitor;
			let (mut Cur, mut Max) = (0u32, 0u32);
			if unsafe { GetVCPFeatureAndVCPFeatureReply(Handle, 0x10u8, None, &mut Cur, Some(&mut Max)) } != 0 && Max > 0 {
				self.answered.set(Some((I, true)));
				return Some(BrightnessSnapshot { available: true, min: 0, value: Cur.min(Max), max: Max });
			}
		}
		for (I, M) in self.all.iter().enumerate() {
			let Handle = M.hPhysicalMonitor;
			let (mut Min, mut Cur, mut Max) = (0u32, 0u32, 0u32);
			if unsafe { GetMonitorBrightness(Handle, &mut Min, &mut Cur, &mut Max) } != 0 && Max > Min {
				self.answered.set(Some((I, false)));
				return Some(BrightnessSnapshot { available: true, min: Min, value: Cur, max: Max });
			}
		}
		None

	}

	fn write(&self, Value: u32) {

		let Some((I, Direct)) = self.answered.get() else { return };
		let Some(M) = self.all.get(I) else { return };
		if let Some(Wait) = self.last_write.get().and_then(|t| WRITE_GAP.checked_sub(t.elapsed())) {
			std::thread::sleep(Wait);
		}
		let Handle = M.hPhysicalMonitor;
		unsafe {
			if Direct {
				let _ = SetVCPFeature(Handle, 0x10u8, Value);
			} else {
				let _ = SetMonitorBrightness(Handle, Value);
			}
		}
		self.last_write.set(Some(std::time::Instant::now()));

	}
}

impl Drop for Monitors {
	fn drop(&mut self) {
		unsafe {
			let _ = DestroyPhysicalMonitors(&self.all);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_laptops_panel_shows_the_level_of_how_it_runs_now() {

		assert_eq!(lcd_level(80, 40, true), 80);
		assert_eq!(lcd_level(80, 40, false), 40);
		assert_eq!(lcd_level(250, 0, true), 100, "a level past the top is the top");

	}

	#[test]
	fn the_primary_display_is_the_first_row_and_the_others_keep_their_order() {

		assert_eq!(primary_first(vec![7, 3, 9], 3), [3, 7, 9]);
		assert_eq!(primary_first(vec![3, 7, 9], 3), [3, 7, 9]);
		assert_eq!(primary_first(vec![7, 9], 3), [7, 9], "a primary that is not listed adds nothing");
		assert_eq!(primary_first(Vec::<i32>::new(), 3), Vec::<i32>::new());

	}

	#[test]
	#[ignore = "asks the monitors of the PC it runs on for their brightness; run by hand"]
	fn what_this_pcs_displays_say() {

		let (Tx, Rx) = channel();
		let Screens = open_all(true, move |List| {
			let _ = Tx.send(List.to_vec());
		});
		let List = Rx.recv_timeout(std::time::Duration::from_secs(8)).expect("a reading");
		drop(Screens);
		println!("displays {} answering {}", List.len(), List.iter().filter(|s| s.available).count());

	}

	#[test]
	fn the_slider_and_the_monitors_range_map_both_ways() {
		for (Min, Max) in [(0u32, 100u32), (10, 90), (0, 255), (5, 6)] {
			let s = |Value| BrightnessSnapshot { available: true, min: Min, value: Value, max: Max };
			assert_eq!(s(Min).fraction(), 0.0);
			assert_eq!(s(Max).fraction(), 1.0);
			for V in Min..=Max {
				assert_eq!(s(0).value_at(s(V).fraction()), V, "range {Min}..={Max}, value {V}");
			}
		}
	}

	#[test]
	fn a_value_out_of_range_is_cut_and_an_empty_range_does_not_divide_by_zero() {

		assert_eq!(to_fraction(0, 150, 100), 1.0);
		assert_eq!(to_fraction(10, 3, 100), 0.0);
		assert_eq!(to_fraction(50, 50, 50), 0.0);
		assert_eq!(from_fraction(0, 100, 2.0), 100);
		assert_eq!(from_fraction(0, 100, -1.0), 0);
		assert_eq!(from_fraction(0, 100, f32::NAN), 0);
		assert_eq!(from_fraction(50, 50, 0.5), 50);
		assert_eq!(from_fraction(20, 80, 0.5), 50);

	}

	#[test]
	fn a_monitor_that_does_not_answer_is_not_available() {
		assert!(!BrightnessSnapshot::default().available);
	}
}
