use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};

use windows::Win32::Foundation::{HMODULE, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
use windows::core::{GUID, s, w};

pub fn theme_values(Dark: bool) -> [(&'static str, u32); 2] {

	let Light = u32::from(!Dark);
	[("AppsUseLightTheme", Light), ("SystemUsesLightTheme", Light)]

}

pub fn is_dark() -> bool {
	windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").ok().and_then(|K| K.get_u32("AppsUseLightTheme").ok()) == Some(0)
}

pub fn set_dark(Dark: bool) {

	let Spawned = std::thread::Builder::new().name("fw-theme".into()).spawn(move || {
		let Ok(Key) = windows_registry::CURRENT_USER.create(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize") else {
			log::warn!("theme: the key could not be opened");
			return;
		};
		for (Name, Value) in theme_values(Dark) {
			if let Err(E) = Key.set_u32(Name, Value) {
				log::warn!("theme: {Name} was not written: {E}");
			}
		}
		unsafe {
			let What = w!("ImmersiveColorSet");
			let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(What.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
		}
	});
	if let Err(E) = Spawned {
		log::warn!("theme: the thread did not start: {E}");
	}

}

static AWAKE: Mutex<Option<Sender<()>>> = Mutex::new(None);

pub fn is_awake() -> bool {
	AWAKE.lock().map(|H| H.is_some()).unwrap_or(false)
}

pub fn set_awake(On: bool) {

	let Ok(mut Hold) = AWAKE.lock() else { return };
	match (On, Hold.is_some()) {
		(true, false) => {
			let (Tx, Rx) = channel::<()>();
			let Spawned = std::thread::Builder::new().name("fw-awake".into()).spawn(move || unsafe {
				SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
				let _ = Rx.recv();
				SetThreadExecutionState(ES_CONTINUOUS);
			});
			match Spawned {
				Ok(_) => *Hold = Some(Tx),
				Err(E) => log::warn!("awake: the thread did not start: {E}"),
			}
		}
		(false, true) => *Hold = None,
		_ => {}
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerMode {
	Efficiency,
	Balanced,
	Performance,
}

const EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

pub fn mode_of(Overlay: &GUID) -> PowerMode {
	if *Overlay == EFFICIENCY {
		PowerMode::Efficiency
	} else if *Overlay == PERFORMANCE {
		PowerMode::Performance
	} else {
		PowerMode::Balanced
	}
}

pub fn overlay_of(Mode: PowerMode) -> GUID {
	match Mode {
		PowerMode::Efficiency => EFFICIENCY,
		PowerMode::Balanced => GUID::zeroed(),
		PowerMode::Performance => PERFORMANCE,
	}
}

pub fn next_mode(Now: PowerMode) -> PowerMode {
	match Now {
		PowerMode::Balanced => PowerMode::Performance,
		PowerMode::Performance => PowerMode::Efficiency,
		PowerMode::Efficiency => PowerMode::Balanced,
	}
}

type OverlayCall = unsafe extern "system" fn(*mut GUID) -> u32;

fn overlay_call(Name: windows::core::PCSTR) -> Option<OverlayCall> {
	unsafe {
		let Lib: HMODULE = crate::load_system_dll(w!("powrprof.dll")).ok()?;
		let F = GetProcAddress(Lib, Name)?;
		Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, OverlayCall>(F))
	}
}

pub fn mode_from(Effective: &GUID, Actual: &GUID) -> Option<PowerMode> {
	if *Effective == GUID::zeroed() && (*Actual == EFFICIENCY || *Actual == PERFORMANCE) {
		None
	} else {
		Some(mode_of(Effective))
	}
}

pub fn power_mode() -> Option<PowerMode> {

	let Read = overlay_call(s!("PowerGetEffectiveOverlayScheme"))?;
	let mut Overlay = GUID::zeroed();
	if unsafe { Read(&mut Overlay) } != 0 {
		return None;
	}
	let mut Actual = GUID::zeroed();
	if let Some(ReadActual) = overlay_call(s!("PowerGetActualOverlayScheme")) {
		if unsafe { ReadActual(&mut Actual) } != 0 {
			Actual = GUID::zeroed();
		}
	}
	mode_from(&Overlay, &Actual)

}

pub fn set_power_mode(Mode: PowerMode) -> bool {

	let Some(Write) = overlay_call(s!("PowerSetActiveOverlayScheme")) else { return false };
	let mut Overlay = overlay_of(Mode);
	let Code = unsafe { Write(&mut Overlay) };
	if Code != 0 {
		log::warn!("power mode: Windows did not take {Mode:?} ({Code})");
	}
	Code == 0

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn dark_mode_is_the_two_values_windows_writes() {

		assert_eq!(theme_values(true), [("AppsUseLightTheme", 0), ("SystemUsesLightTheme", 0)]);
		assert_eq!(theme_values(false), [("AppsUseLightTheme", 1), ("SystemUsesLightTheme", 1)]);

	}

	#[test]
	fn the_pc_is_held_awake_while_asked_and_let_go_after() {

		assert!(!is_awake());
		set_awake(true);
		assert!(is_awake());
		set_awake(true);
		assert!(is_awake());
		set_awake(false);
		assert!(!is_awake());
		set_awake(false);
		assert!(!is_awake());

	}

	#[test]
	fn the_power_modes_are_three_overlays_and_a_press_goes_round_them() {

		for M in [PowerMode::Efficiency, PowerMode::Balanced, PowerMode::Performance] {
			assert_eq!(mode_of(&overlay_of(M)), M);
		}
		assert_eq!(overlay_of(PowerMode::Balanced), GUID::zeroed());
		assert_eq!(mode_of(&GUID::from_u128(0x3af9b8d9_7c97_431d_ad78_34a8bfea439f)), PowerMode::Balanced);
		let mut M = PowerMode::Balanced;
		let mut Seen = Vec::new();
		for _ in 0..3 {
			M = next_mode(M);
			Seen.push(M);
		}
		assert_eq!(Seen, [PowerMode::Performance, PowerMode::Efficiency, PowerMode::Balanced]);

	}

	#[test]
	fn an_overlay_less_plan_is_not_read_as_balanced() {

		assert_eq!(mode_from(&GUID::zeroed(), &PERFORMANCE), None);
		assert_eq!(mode_from(&GUID::zeroed(), &EFFICIENCY), None);
		assert_eq!(mode_from(&GUID::zeroed(), &GUID::zeroed()), Some(PowerMode::Balanced));
		assert_eq!(mode_from(&PERFORMANCE, &PERFORMANCE), Some(PowerMode::Performance));
		assert_eq!(mode_from(&EFFICIENCY, &PERFORMANCE), Some(PowerMode::Efficiency));

	}

	#[test]
	#[ignore = "reads the theme and the power mode of the PC it runs on; run by hand"]
	fn what_this_pc_says() {
		println!("dark {} power mode {:?}", is_dark(), power_mode());
	}
}
