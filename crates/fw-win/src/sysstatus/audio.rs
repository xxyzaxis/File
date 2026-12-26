#![allow(non_snake_case)]

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl};
use windows::Win32::Media::Audio::{
	AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
	MMDeviceEnumerator, eCapture, eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, PCWSTR, implement};

use super::{Hub, Shared, Subscription, init_mta};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
	pub id: String,
	pub name: String,
	pub default: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct AudioSnapshot {
	pub available: bool,
	pub volume: f32,
	pub muted: bool,
	pub steps: u32,
	pub device: String,
	pub devices: Vec<Device>,
}

pub fn volume_to_slider(Volume: f32) -> f32 {
	clamp01(Volume)
}

pub fn slider_to_volume(Fraction: f32, Steps: u32) -> f32 {

	let Parts = if Steps >= 2 { (Steps - 1).min(100) } else { 100 };
	let F = clamp01(Fraction);
	(F * Parts as f32).round() / Parts as f32

}

fn clamp01(V: f32) -> f32 {
	if V.is_nan() { 0.0 } else { V.clamp(0.0, 1.0) }
}

pub fn percent(Volume: f32) -> u8 {
	(clamp01(Volume) * 100.0).round() as u8
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeGlyph {
	Unavailable,
	Muted,
	Silent,
	Low,
	High,
}

pub fn glyph(S: &AudioSnapshot) -> VolumeGlyph {

	if !S.available {
		return VolumeGlyph::Unavailable;
	}
	if S.muted {
		return VolumeGlyph::Muted;
	}
	match percent(S.volume) {
		0 => VolumeGlyph::Silent,
		1..=50 => VolumeGlyph::Low,
		_ => VolumeGlyph::High,
	}

}

const OWN_CONTEXT: GUID = GUID::from_u128(0x5a1c_3e7b_9d24_4f68_b0a3_72d1_c4e8_96f5);

const BURST: Duration = Duration::from_millis(150);

enum Msg {
	Devices,
	Level { volume: f32, muted: bool },
	Write,
	Feedback,
	Default(String),
}

struct Engine {
	hub: Hub<AudioSnapshot>,
	tx: Sender<Msg>,
	volume: Arc<Shared<f32>>,
	mute: Arc<Shared<bool>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
	Output,
	Input,
}

impl Flow {
	fn data(self) -> EDataFlow {
		match self {
			Flow::Output => eRender,
			Flow::Input => eCapture,
		}
	}
}

static ENGINE: OnceLock<Engine> = OnceLock::new();
static INPUT: OnceLock<Engine> = OnceLock::new();

fn engine() -> &'static Engine {
	engine_of(Flow::Output)
}

fn engine_of(Flow: Flow) -> &'static Engine {

	let (Slot, Name) = match Flow {
		Flow::Output => (&ENGINE, "fw-audio"),
		Flow::Input => (&INPUT, "fw-audio-in"),
	};
	Slot.get_or_init(|| {
		let hub = Hub::new();
		let (Tx, Rx) = channel::<Msg>();
		let (Volume, Mute) = (Shared::new(), Shared::new());
		let (H, T, V, M) = (hub.clone(), Tx.clone(), Volume.clone(), Mute.clone());
		let Started = std::thread::Builder::new().name(Name.into()).spawn(move || run(Flow, Rx, T, H, V, M));
		if let Err(E) = Started {
			log::warn!("audio: the thread did not start: {E}");
			hub.publish(AudioSnapshot::default());
		}
		Engine { hub, tx: Tx, volume: Volume, mute: Mute }
	})

}

pub fn subscribe(Callback: impl Fn(&AudioSnapshot) + Send + Sync + 'static) -> Subscription {
	engine().hub.subscribe(Callback)
}

pub fn snapshot() -> Option<AudioSnapshot> {
	ENGINE.get().and_then(|E| E.hub.latest())
}

pub fn set_volume(Fraction: f32) {

	let E = engine();
	let Steps = E.hub.latest().map_or(0, |S| S.steps);
	if E.volume.push(slider_to_volume(Fraction, Steps)) {
		let _ = E.tx.send(Msg::Write);
	}

}

pub fn set_muted(Muted: bool) {

	let E = engine();
	if E.mute.push(Muted) {
		let _ = E.tx.send(Msg::Write);
	}

}

pub fn play_volume_feedback() {
	let _ = engine().tx.send(Msg::Feedback);
}

fn should_play_feedback(Flow: Flow, Snap: &AudioSnapshot) -> bool {
	Flow == Flow::Output && Snap.available && !Snap.muted && percent(Snap.volume) > 0
}

pub fn set_default_output(Id: &str) {
	let _ = engine().tx.send(Msg::Default(Id.to_string()));
}

pub fn can_switch_to(S: &AudioSnapshot, Id: &str) -> bool {
	!Id.is_empty() && S.devices.iter().any(|D| D.id == Id && !D.default)
}

pub fn subscribe_input(Callback: impl Fn(&AudioSnapshot) + Send + Sync + 'static) -> Subscription {
	engine_of(Flow::Input).hub.subscribe(Callback)
}

pub fn input_snapshot() -> Option<AudioSnapshot> {
	INPUT.get().and_then(|E| E.hub.latest())
}

pub fn set_input_volume(Fraction: f32) {

	let E = engine_of(Flow::Input);
	let Steps = E.hub.latest().map_or(0, |S| S.steps);
	if E.volume.push(slider_to_volume(Fraction, Steps)) {
		let _ = E.tx.send(Msg::Write);
	}

}

pub fn set_input_muted(Muted: bool) {

	let E = engine_of(Flow::Input);
	if E.mute.push(Muted) {
		let _ = E.tx.send(Msg::Write);
	}

}

pub fn set_default_input(Id: &str) {
	let _ = engine_of(Flow::Input).tx.send(Msg::Default(Id.to_string()));
}

pub fn read_once() -> AudioSnapshot {

	init_mta();
	let Ok(En) = (unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }) else { return AudioSnapshot::default() };
	let (Tx, _rx) = channel::<Msg>();
	let Ep = Endpoint::attach(Flow::Output, &En, &Tx);
	build(Flow::Output, &En, Ep.as_ref())

}

pub fn read_input_once() -> AudioSnapshot {

	init_mta();
	let Ok(En) = (unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }) else { return AudioSnapshot::default() };
	let (Tx, _rx) = channel::<Msg>();
	let Ep = Endpoint::attach(Flow::Input, &En, &Tx);
	build(Flow::Input, &En, Ep.as_ref())

}

struct Endpoint {
	id: String,
	name: String,
	volume: IAudioEndpointVolume,
	callback: IAudioEndpointVolumeCallback,
}

impl Endpoint {
	fn attach(Flow: Flow, En: &IMMDeviceEnumerator, Tx: &Sender<Msg>) -> Option<Endpoint> {
		unsafe {
			let Dev = En.GetDefaultAudioEndpoint(Flow.data(), eConsole).ok()?;
			let Volume: IAudioEndpointVolume = Dev.Activate(CLSCTX_ALL, None).ok()?;
			let Callback: IAudioEndpointVolumeCallback = VolumeEvents { tx: Tx.clone() }.into();
			if let Err(E) = Volume.RegisterControlChangeNotify(&Callback) {
				log::debug!("audio: no volume notifications: {E}");
			}
			Some(Endpoint { id: device_id(&Dev).unwrap_or_default(), name: friendly_name(&Dev).unwrap_or_default(), volume: Volume, callback: Callback })
		}
	}

	fn level(&self) -> (f32, bool) {
		unsafe { (self.volume.GetMasterVolumeLevelScalar().unwrap_or(0.0), self.volume.GetMute().map(|B| B.as_bool()).unwrap_or(false)) }
	}

	fn steps(&self) -> u32 {

		let (mut Step, mut Count) = (0u32, 0u32);
		unsafe {
			if self.volume.GetVolumeStepInfo(&mut Step, &mut Count).is_ok() { Count } else { 0 }
		}

	}
}

impl Drop for Endpoint {
	fn drop(&mut self) {
		unsafe {
			let _ = self.volume.UnregisterControlChangeNotify(&self.callback);
		}
	}
}

pub(crate) unsafe fn device_id(Dev: &IMMDevice) -> Option<String> {
	unsafe {
		let P = Dev.GetId().ok()?;
		let S = P.to_string().ok();
		CoTaskMemFree(Some(P.0 as *const _));
		S
	}
}

pub(crate) unsafe fn friendly_name(Dev: &IMMDevice) -> Option<String> {
	unsafe {
		let Store = Dev.OpenPropertyStore(STGM_READ).ok()?;
		let V = Store.GetValue(&PKEY_Device_FriendlyName).ok()?;
		let S = PropVariantToStringAlloc(&V).ok()?;
		let Out = S.to_string().ok();
		CoTaskMemFree(Some(S.0 as *const _));
		Out.filter(|N| !N.trim().is_empty())
	}
}

fn list_devices(Flow: Flow, En: &IMMDeviceEnumerator, DefaultId: &str) -> Vec<Device> {

	let mut Out = Vec::new();
	unsafe {
		let Ok(Coll) = En.EnumAudioEndpoints(Flow.data(), DEVICE_STATE_ACTIVE) else { return Out };
		for I in 0..Coll.GetCount().unwrap_or(0) {
			let Ok(Dev) = Coll.Item(I) else { continue };
			let Id = device_id(&Dev).unwrap_or_default();
			let Name = friendly_name(&Dev).unwrap_or_else(|| Id.clone());
			Out.push(Device { default: !DefaultId.is_empty() && Id == DefaultId, id: Id, name: Name });
		}
	}
	Out

}

fn build(Flow: Flow, En: &IMMDeviceEnumerator, Ep: Option<&Endpoint>) -> AudioSnapshot {
	match Ep {
		Some(Ep) => {
			let (Volume, Muted) = Ep.level();
			AudioSnapshot { available: true, volume: Volume, muted: Muted, steps: Ep.steps(), device: Ep.name.clone(), devices: list_devices(Flow, En, &Ep.id) }
		}
		None => AudioSnapshot { devices: list_devices(Flow, En, ""), ..AudioSnapshot::default() },
	}
}

fn run(Flow: Flow, Rx: Receiver<Msg>, Tx: Sender<Msg>, hub: Hub<AudioSnapshot>, VolumeQ: Arc<Shared<f32>>, MuteQ: Arc<Shared<bool>>) {

	init_mta();
	let Ok(En) = (unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }) else {
		log::warn!("audio: no device enumerator");
		hub.publish(AudioSnapshot::default());
		return;
	};
	let Events: IMMNotificationClient = DeviceEvents { tx: Tx.clone(), flow: Flow.data() }.into();
	if let Err(E) = unsafe { En.RegisterEndpointNotificationCallback(&Events) } {
		log::debug!("audio: no device notifications: {E}");
	}
	let mut Ep = Endpoint::attach(Flow, &En, &Tx);
	let mut Snap = build(Flow, &En, Ep.as_ref());
	hub.publish(Snap.clone());
	while let Ok(Msg) = Rx.recv() {
		let mut Feedback = false;
		match Msg {
			Msg::Devices => {
				while Rx.recv_timeout(BURST).is_ok() {}
				drop(Ep.take());
				Ep = Endpoint::attach(Flow, &En, &Tx);
				Snap = build(Flow, &En, Ep.as_ref());
				hub.publish(Snap.clone());
			}
			Msg::Level { volume: Volume, muted: Muted } => {
				if Snap.available && (Snap.volume != Volume || Snap.muted != Muted) {
					Snap.volume = Volume;
					Snap.muted = Muted;
					hub.publish(Snap.clone());
				}
			}
			Msg::Write => {}
			Msg::Feedback => Feedback = true,
			Msg::Default(Id) => {
				if can_switch_to(&Snap, &Id) {
					match make_default(&Id) {
						Ok(()) => {
							let _ = Tx.send(Msg::Devices);
						}
						Err(E) => log::warn!("audio: the default output was not changed: {E}"),
					}
				}
			}
		}
		if let (Some(Ep), true) = (Ep.as_ref(), Snap.available) {
			let mut Changed = false;
			if let Some(V) = VolumeQ.take() {
				unsafe {
					if let Err(E) = Ep.volume.SetMasterVolumeLevelScalar(V, &OWN_CONTEXT) {
						log::debug!("audio: cannot set the volume: {E}");
					}
				}
				Changed = true;
			}
			if let Some(M) = MuteQ.take() {
				unsafe {
					if let Err(E) = Ep.volume.SetMute(M, &OWN_CONTEXT) {
						log::debug!("audio: cannot set the mute: {E}");
					}
				}
				Changed = true;
			}
			if Changed {
				let (Volume, Muted) = Ep.level();
				if Snap.volume != Volume || Snap.muted != Muted {
					Snap.volume = Volume;
					Snap.muted = Muted;
					hub.publish(Snap.clone());
				}
			}
			if Feedback && should_play_feedback(Flow, &Snap) {
				crate::sound::default_beep();
			}
		} else {
			VolumeQ.take();
			MuteQ.take();
		}
	}
	unsafe {
		let _ = En.UnregisterEndpointNotificationCallback(&Events);
	}

}

#[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows::core::IUnknown {
	fn GetMixFormat(&self, Id: *const u16, Format: *mut *mut c_void) -> windows::core::HRESULT;
	fn GetDeviceFormat(&self, Id: *const u16, Default: i32, Format: *mut *mut c_void) -> windows::core::HRESULT;
	fn ResetDeviceFormat(&self, Id: *const u16) -> windows::core::HRESULT;
	fn SetDeviceFormat(&self, Id: *const u16, Endpoint: *mut c_void, Mix: *mut c_void) -> windows::core::HRESULT;
	fn GetProcessingPeriod(&self, Id: *const u16, Default: i32, Usual: *mut i64, Least: *mut i64) -> windows::core::HRESULT;
	fn SetProcessingPeriod(&self, Id: *const u16, Period: *mut i64) -> windows::core::HRESULT;
	fn GetShareMode(&self, Id: *const u16, Mode: *mut c_void) -> windows::core::HRESULT;
	fn SetShareMode(&self, Id: *const u16, Mode: *mut c_void) -> windows::core::HRESULT;
	fn GetPropertyValue(&self, Id: *const u16, Key: *const PROPERTYKEY, Value: *mut c_void) -> windows::core::HRESULT;
	fn SetPropertyValue(&self, Id: *const u16, Key: *const PROPERTYKEY, Value: *mut c_void) -> windows::core::HRESULT;
	fn SetDefaultEndpoint(&self, Id: *const u16, Role: i32) -> windows::core::HRESULT;
	fn SetEndpointVisibility(&self, Id: *const u16, Visible: i32) -> windows::core::HRESULT;
}

const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

const OUTPUT_ROLES: [ERole; 2] = [eMultimedia, eConsole];

fn make_default(Id: &str) -> windows::core::Result<()> {

	let Policy: IPolicyConfig = unsafe { CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)? };
	let W = crate::wide::wide(Id);
	for Role in OUTPUT_ROLES {
		unsafe { Policy.SetDefaultEndpoint(W.as_ptr(), Role.0).ok()? };
	}
	Ok(())

}

#[implement(IMMNotificationClient)]
struct DeviceEvents {
	tx: Sender<Msg>,
	flow: EDataFlow,
}

#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for DeviceEvents_Impl {
	fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> {

		let _ = self.tx.send(Msg::Devices);
		Ok(())

	}
	fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {

		let _ = self.tx.send(Msg::Devices);
		Ok(())

	}
	fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {

		let _ = self.tx.send(Msg::Devices);
		Ok(())

	}
	fn OnDefaultDeviceChanged(&self, Flow: EDataFlow, Role: ERole, _id: &PCWSTR) -> windows::core::Result<()> {

		if Flow == self.flow && Role == eConsole {
			let _ = self.tx.send(Msg::Devices);
		}
		Ok(())

	}
	fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> {
		Ok(())
	}
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeEvents {
	tx: Sender<Msg>,
}

#[allow(non_snake_case)]
impl IAudioEndpointVolumeCallback_Impl for VolumeEvents_Impl {
	fn OnNotify(&self, Notify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {

		if Notify.is_null() {
			return Ok(());
		}
		let D = unsafe { &*Notify };
		if D.guidEventContext != OWN_CONTEXT {
			let _ = self.tx.send(Msg::Level { volume: D.fMasterVolume, muted: D.bMuted.as_bool() });
		}
		Ok(())

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn snap(Available: bool, Volume: f32, Muted: bool) -> AudioSnapshot {
		AudioSnapshot { available: Available, volume: Volume, muted: Muted, ..Default::default() }
	}

	#[test]
	fn the_default_output_is_switched_only_to_another_device_of_the_list() {

		let Dev = |Id: &str, Default: bool| Device { id: Id.into(), name: Id.to_uppercase(), default: Default };
		let S = AudioSnapshot { available: true, devices: vec![Dev("speakers", true), Dev("headset", false), Dev("monitor", false)], ..Default::default() };
		assert!(can_switch_to(&S, "headset"));
		assert!(can_switch_to(&S, "monitor"));
		assert!(!can_switch_to(&S, "speakers"), "the default one already is");
		assert!(!can_switch_to(&S, "gone"), "a device of an older picture");
		assert!(!can_switch_to(&S, ""));
		assert!(!can_switch_to(&AudioSnapshot::default(), "headset"));
		let none = AudioSnapshot { available: false, devices: vec![Dev("headset", false)], ..Default::default() };
		assert!(can_switch_to(&none, "headset"));
		assert_eq!(OUTPUT_ROLES, [eMultimedia, eConsole]);

	}

	#[test]
	#[ignore = "reads the input devices of the PC it runs on; run by hand"]
	fn what_this_pc_says_about_its_microphone() {

		let S = read_input_once();
		println!("available {} volume {:.2} muted {} steps {} inputs {} default among them {}", S.available, S.volume, S.muted, S.steps, S.devices.len(), S.devices.iter().any(|d| d.default));

	}

	#[test]
	#[ignore = "talks to the audio service of the PC it runs on; run by hand"]
	fn the_policy_client_takes_the_default_output_it_already_has() {

		init_mta();
		let En: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.expect("a device enumerator");
		let Policy: IPolicyConfig = unsafe { CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }.expect("the policy client answers for IPolicyConfig");
		for Role in OUTPUT_ROLES {
			let Ok(Dev) = (unsafe { En.GetDefaultAudioEndpoint(eRender, Role) }) else { return };
			let Id = unsafe { device_id(&Dev) }.expect("the device has an id");
			let W = crate::wide::wide(&Id);
			let Hr = unsafe { Policy.SetDefaultEndpoint(W.as_ptr(), Role.0) };
			assert!(Hr.is_ok(), "role {}: {Hr:?}", Role.0);
			let After = unsafe { En.GetDefaultAudioEndpoint(eRender, Role).ok().and_then(|D| device_id(&D)) };
			assert_eq!(After.as_deref(), Some(Id.as_str()), "role {}", Role.0);
		}

	}

	#[test]
	fn the_slider_and_the_volume_are_the_same_scale_and_come_back_whole() {

		for Pct in 0..=100u32 {
			let V = Pct as f32 / 100.0;
			let Slider = volume_to_slider(V);
			assert_eq!(percent(slider_to_volume(Slider, 0)), Pct as u8, "{Pct} %");
		}
		assert_eq!(volume_to_slider(1.4), 1.0);
		assert_eq!(volume_to_slider(-0.2), 0.0);
		assert_eq!(volume_to_slider(f32::NAN), 0.0);

	}

	#[test]
	fn a_pointer_position_is_cut_to_the_range_and_rounded_to_a_position_the_endpoint_has() {

		assert_eq!(slider_to_volume(0.333, 0), 0.33);
		assert_eq!(slider_to_volume(7.0, 0), 1.0);
		assert_eq!(slider_to_volume(-1.0, 0), 0.0);
		assert_eq!(slider_to_volume(f32::NAN, 0), 0.0);
		let V = slider_to_volume(0.52, 21);
		assert!((V - 0.5).abs() < 1e-6, "{V}");
		assert!((slider_to_volume(0.53, 21) - 0.55).abs() < 1e-6);
		assert_eq!(slider_to_volume(0.504, 1000), 0.5);
		assert_eq!(slider_to_volume(0.504, 1), 0.5);
		assert_eq!(slider_to_volume(0.504, 2), 1.0);
		assert_eq!(slider_to_volume(0.496, 2), 0.0);

	}

	#[test]
	fn the_symbol_follows_the_state_in_steps() {

		assert_eq!(glyph(&AudioSnapshot::default()), VolumeGlyph::Unavailable);
		assert_eq!(glyph(&snap(true, 0.8, true)), VolumeGlyph::Muted, "muted wins over the level");
		assert_eq!(glyph(&snap(true, 0.0, false)), VolumeGlyph::Silent);
		assert_eq!(glyph(&snap(true, 0.004, false)), VolumeGlyph::Silent, "rounds to 0 %");
		assert_eq!(glyph(&snap(true, 0.01, false)), VolumeGlyph::Low);
		assert_eq!(glyph(&snap(true, 0.50, false)), VolumeGlyph::Low);
		assert_eq!(glyph(&snap(true, 0.51, false)), VolumeGlyph::High);
		assert_eq!(glyph(&snap(true, 1.0, false)), VolumeGlyph::High);
		assert_eq!(glyph(&snap(false, 1.0, false)), VolumeGlyph::Unavailable, "a level without a device means nothing");

	}

	#[test]
	fn the_percent_is_what_windows_shows() {

		assert_eq!(percent(0.0), 0);
		assert_eq!(percent(0.455), 46);
		assert_eq!(percent(1.0), 100);
		assert_eq!(percent(9.0), 100);

	}

	#[test]
	fn our_own_writes_are_told_from_the_system_s() {
		assert_ne!(OWN_CONTEXT, GUID::zeroed());
	}

	#[test]
	fn volume_feedback_plays_only_for_an_audible_output() {

		assert!(should_play_feedback(Flow::Output, &snap(true, 0.4, false)));
		assert!(!should_play_feedback(Flow::Output, &snap(true, 0.0, false)));
		assert!(!should_play_feedback(Flow::Output, &snap(true, 0.004, false)), "rounds to 0 %");
		assert!(!should_play_feedback(Flow::Output, &snap(true, 0.5, true)), "muted stays silent");
		assert!(!should_play_feedback(Flow::Output, &snap(false, 0.5, false)), "no device");
		assert!(!should_play_feedback(Flow::Input, &snap(true, 0.5, false)), "microphone never beeps");

	}
}
