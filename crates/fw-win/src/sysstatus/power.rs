use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::System::Power::{
	DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, GetSystemPowerStatus, HPOWERNOTIFY, POWERBROADCAST_SETTING, PowerSettingRegisterNotification, PowerSettingUnregisterNotification, SYSTEM_POWER_STATUS,
};
use windows::Win32::UI::WindowsAndMessaging::REGISTER_NOTIFICATION_FLAGS;
use windows::core::GUID;

use super::{Hub, Subscription};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BatterySnapshot {
	pub present: bool,
	pub percent: Option<u8>,
	pub charging: bool,
	pub on_ac: bool,
	pub saver: bool,
	pub minutes_left: Option<u32>,
}

pub fn from_status(AcLine: u8, BatteryFlag: u8, Percent: u8, SystemFlag: u8, SecondsLeft: u32) -> BatterySnapshot {

	let Present = BatteryFlag != 255 && BatteryFlag & 128 == 0;
	if !Present {
		return BatterySnapshot::default();
	}
	BatterySnapshot {
		present: true,
		percent: (Percent <= 100).then_some(Percent),
		charging: BatteryFlag & 8 != 0,
		on_ac: AcLine == 1,
		saver: SystemFlag & 1 != 0,
		minutes_left: (SecondsLeft != u32::MAX).then_some(SecondsLeft / 60),
	}

}

pub fn read() -> BatterySnapshot {

	let mut S = SYSTEM_POWER_STATUS::default();
	if unsafe { GetSystemPowerStatus(&mut S) }.is_err() {
		return BatterySnapshot::default();
	}
	let mut B = from_status(S.ACLineStatus, S.BatteryFlag, S.BatteryLifePercent, S.SystemStatusFlag, S.BatteryLifeTime);
	B.saver |= B.present && ENERGY_SAVER.load(Ordering::Relaxed);
	B

}

static ENERGY_SAVER: AtomicBool = AtomicBool::new(false);

const ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);

fn energy_saver_from(Setting: &GUID, Data: &[u8]) -> Option<bool> {
	(*Setting == ENERGY_SAVER_STATUS && Data.len() >= 4).then(|| u32::from_le_bytes([Data[0], Data[1], Data[2], Data[3]]) != 0)
}

static HUB: OnceLock<Hub<BatterySnapshot>> = OnceLock::new();

fn hub() -> &'static Hub<BatterySnapshot> {
	HUB.get_or_init(Hub::new)
}

struct Reg {
	count: usize,
	handles: Vec<isize>,
}

static REG: Mutex<Reg> = Mutex::new(Reg { count: 0, handles: Vec::new() });

unsafe extern "system" fn on_power(_context: *const c_void, _kind: u32, Setting: *const c_void) -> u32 {

	if !Setting.is_null() {
		let S = unsafe { &*(Setting as *const POWERBROADCAST_SETTING) };
		let Data = unsafe { std::slice::from_raw_parts(S.Data.as_ptr(), S.DataLength as usize) };
		if let Some(On) = energy_saver_from(&S.PowerSetting, Data) {
			ENERGY_SAVER.store(On, Ordering::Relaxed);
		}
	}
	if let Some(hub) = HUB.get() {
		hub.publish(read());
	}
	0

}

const SETTINGS: [GUID; 4] = [
	GUID::from_u128(0xa7ad8041_b45a_4cae_87a3_eecbb468a9e1),
	GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548),
	GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5),
	ENERGY_SAVER_STATUS,
];

pub fn subscribe(Callback: impl Fn(BatterySnapshot) + Send + Sync + 'static) -> Subscription {

	if !read().present {
		return Subscription::new(|| {});
	}
	let Sub = hub().subscribe(move |B| Callback(*B));
	static PARAMS: OnceLock<usize> = OnceLock::new();
	let Params = *PARAMS.get_or_init(|| Box::into_raw(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(on_power), Context: std::ptr::null_mut() })) as usize);
	{
		let mut Reg = REG.lock();
		Reg.count += 1;
		if Reg.count == 1 {
			let Recipient = HANDLE(Params as *mut c_void);
			for G in &SETTINGS {
				let mut Handle: *mut c_void = std::ptr::null_mut();
				let Failure = unsafe { PowerSettingRegisterNotification(G, REGISTER_NOTIFICATION_FLAGS(2u32), Recipient, &mut Handle) };
				if Failure == ERROR_SUCCESS {
					Reg.handles.push(Handle as isize);
				} else {
					log::debug!("power: no notification for {G:?}: {Failure:?}");
				}
			}
		}
	}
	Subscription::new(move || {
		drop(Sub);
		let mut Reg = REG.lock();
		Reg.count = Reg.count.saturating_sub(1);
		if Reg.count == 0 {
			for H in Reg.handles.drain(..) {
				unsafe {
					let _ = PowerSettingUnregisterNotification(HPOWERNOTIFY(H));
				}
			}
			if let Some(hub) = HUB.get() {
				hub.clear();
			}
		}
	})

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_desktop_has_no_battery() {

		assert_eq!(from_status(1, 128, 255, 0, u32::MAX), BatterySnapshot::default());
		assert!(!from_status(1, 128, 255, 0, u32::MAX).present);

	}

	#[test]
	fn a_laptop_on_battery_and_on_the_charger() {

		let A = from_status(0, 1, 63, 0, 7500);
		assert_eq!(A, BatterySnapshot { present: true, percent: Some(63), charging: false, on_ac: false, saver: false, minutes_left: Some(125) });
		let B = from_status(1, 9, 80, 0, u32::MAX);
		assert!(B.present && B.charging && B.on_ac);
		assert_eq!(B.minutes_left, None);
		let C = from_status(1, 1, 100, 0, u32::MAX);
		assert!(C.present && !C.charging && C.on_ac);

	}

	#[test]
	fn windows_11s_energy_saver_is_read_from_its_own_notification() {

		assert_eq!(energy_saver_from(&ENERGY_SAVER_STATUS, &1u32.to_le_bytes()), Some(true), "standard");
		assert_eq!(energy_saver_from(&ENERGY_SAVER_STATUS, &2u32.to_le_bytes()), Some(true), "high savings");
		assert_eq!(energy_saver_from(&ENERGY_SAVER_STATUS, &0u32.to_le_bytes()), Some(false));
		assert_eq!(energy_saver_from(&ENERGY_SAVER_STATUS, &[1]), None, "too short to read");
		assert_eq!(energy_saver_from(&SETTINGS[0], &1u32.to_le_bytes()), None, "the percentage, not energy saver");

	}

	#[test]
	fn multiple_followers_receive_updates_until_their_own_subscription_drops() {

		use std::sync::Arc;
		use std::sync::atomic::{AtomicUsize, Ordering};

		let hub = Hub::<BatterySnapshot>::new();
		let FirstHits = Arc::new(AtomicUsize::new(0));
		let SecondHits = Arc::new(AtomicUsize::new(0));
		let F1 = FirstHits.clone();
		let F2 = SecondHits.clone();

		let S1 = hub.subscribe(move |_| {
			F1.fetch_add(1, Ordering::SeqCst);
		});
		let S2 = hub.subscribe(move |_| {
			F2.fetch_add(1, Ordering::SeqCst);
		});
		hub.publish(from_status(1, 9, 80, 0, u32::MAX));
		assert_eq!(FirstHits.load(Ordering::SeqCst), 1);
		assert_eq!(SecondHits.load(Ordering::SeqCst), 1);

		drop(S2);
		hub.publish(from_status(0, 1, 79, 0, 7200));
		assert_eq!(FirstHits.load(Ordering::SeqCst), 2, "the remaining follower still hears changes");
		assert_eq!(SecondHits.load(Ordering::SeqCst), 1);
		drop(S1);

		hub.clear();
		assert_eq!(hub.latest(), None, "clearing drops stale cached snapshots once nobody listens");

	}

	#[test]
	fn power_setting_callback_registration_succeeds_on_windows() {

		use std::sync::atomic::{AtomicUsize, Ordering};

		static CALLS: AtomicUsize = AtomicUsize::new(0);
		unsafe extern "system" fn cb(_ctx: *const c_void, _kind: u32, _setting: *const c_void) -> u32 {

			CALLS.fetch_add(1, Ordering::SeqCst);
			0

		}

		let Params = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(cb), Context: std::ptr::null_mut() };
		let Recipient = HANDLE((&Params as *const DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS) as *mut c_void);
		let mut Handle: *mut c_void = std::ptr::null_mut();
		let Failure = unsafe { PowerSettingRegisterNotification(&SETTINGS[1], REGISTER_NOTIFICATION_FLAGS(2u32), Recipient, &mut Handle) };
		assert_eq!(Failure, ERROR_SUCCESS);
		assert!(!Handle.is_null());
		let Unreg = unsafe { PowerSettingUnregisterNotification(HPOWERNOTIFY(Handle as isize)) };
		assert_eq!(Unreg, ERROR_SUCCESS);

	}

	#[test]
	fn battery_saver_is_a_flag() {

		assert!(from_status(0, 2, 18, 1, 600).saver);
		assert!(!from_status(0, 2, 18, 0, 600).saver);

	}

	#[test]
	fn a_battery_that_does_not_know_its_level_has_no_percent() {

		assert!(!from_status(1, 255, 255, 0, u32::MAX).present);
		let S = from_status(0, 1, 255, 0, u32::MAX);
		assert!(S.present && S.percent.is_none());

	}
}
