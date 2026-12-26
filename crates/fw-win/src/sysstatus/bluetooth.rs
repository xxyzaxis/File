use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceWatcher};
use windows::Devices::Radios::{Radio, RadioState};
use windows::Foundation::TypedEventHandler;

use super::{Subscription, init_mta};

pub use super::radio::Power;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Device {
	pub name: String,
	pub connected: bool,
	pub address: Option<String>,
	pub battery: Option<u8>,
	pub audio: bool,
	pub music: bool,
	pub voice: bool,
}

pub fn with_details(mut Devices: Vec<Device>, Addresses: &[(String, String)], Batteries: &[(String, u8)], Audio: &[String], Sound: &[(String, bool, bool)]) -> Vec<Device> {

	for D in &mut Devices {
		D.address = Addresses.iter().find(|(Name, _)| *Name == D.name).map(|(_, a)| a.clone());
		if let Some(a) = &D.address {
			D.battery = Batteries.iter().find(|(b, _)| b == a).map(|(_, Level)| *Level);
			D.audio = Audio.contains(a);
			(D.music, D.voice) = Sound.iter().find(|(b, ..)| b == a).map_or((false, false), |&(_, Music, Voice)| (Music, Voice));
		}
	}
	let mut Out: Vec<Device> = Vec::new();
	for D in Devices {
		match Out.iter_mut().find(|O| O.address.is_some() && O.address == D.address) {
			Some(First) => {
				First.connected |= D.connected;
				First.music |= D.music;
				First.voice |= D.voice;
				First.battery = First.battery.or(D.battery);
				if D.name.chars().count() > First.name.chars().count() {
					First.name = D.name;
				}
			}
			None => Out.push(D),
		}
	}
	for D in &mut Out {
		if D.audio && !D.music && !D.voice {
			D.connected = false;
		}
	}
	Out

}

pub fn devices_of(Paired: Vec<String>, Connected: &[String]) -> Vec<Device> {

	let mut Out: Vec<Device> = Connected.iter().map(|N| Device { name: N.clone(), connected: true, ..Default::default() }).collect();
	let mut Rest: Vec<String> = Paired.into_iter().filter(|N| !Connected.contains(N)).collect();
	Rest.sort_by_key(|N| N.to_lowercase());
	Rest.dedup();
	Out.extend(Rest.into_iter().map(|Name| Device { name: Name, ..Default::default() }));
	Out

}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct BluetoothSnapshot {
	pub available: bool,
	pub power: Power,
	pub connected: Vec<String>,
	pub devices: Vec<Device>,
	pub version: Option<&'static str>,
}

fn adapter_version() -> Option<&'static str> {

	static KNOWN: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
	if let Some(V) = KNOWN.get() {
		return Some(V);
	}
	let V = super::btaudio::adapter_lmp_version().and_then(super::btaudio::version_of_lmp)?;
	Some(KNOWN.get_or_init(|| V))

}

enum Msg {
	Read,
	Quit,
}

const BURST: Duration = Duration::from_millis(200);

const REFRESH: Duration = Duration::from_secs(3);

const HOLD_WAIT: Duration = Duration::from_secs(1);

fn steady(Last: Option<&BluetoothSnapshot>, Now: BluetoothSnapshot, Transient: bool, Held: &mut u32) -> BluetoothSnapshot {

	if let Some(Last) = Last
		&& Transient
		&& Last.available
		&& *Held < 8u32
	{
		*Held += 1;
		return Last.clone();
	}
	*Held = if Transient { (*Held).max(1) } else { 0 };
	Now

}

fn doubtful(Last: Option<&BluetoothSnapshot>, Now: &BluetoothSnapshot, Transient: bool) -> bool {
	Transient || (Now.power == Power::Disabled && Last.is_some_and(|L| L.available && L.power == Power::On))
}

const SETTLE: Duration = Duration::from_secs(20);
const IDLE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
	Panel,
	Background,
}

fn wait_for(Pace: Pace, Quiet: Duration) -> Duration {
	match Pace {
		Pace::Panel => REFRESH,
		Pace::Background if Quiet < SETTLE => REFRESH,
		Pace::Background => IDLE,
	}
}

pub fn subscribe(Callback: impl Fn(&BluetoothSnapshot) + Send + Sync + 'static) -> Subscription {
	subscribe_paced(Pace::Panel, Callback)
}

pub fn subscribe_paced(Pace: Pace, Callback: impl Fn(&BluetoothSnapshot) + Send + Sync + 'static) -> Subscription {

	let (Tx, Rx) = channel::<Msg>();
	let Wake = Tx.clone();
	let Spawned = std::thread::Builder::new().name("fw-bluetooth".into()).spawn(move || {
		init_mta();
		let mut Keep = Follow::new(&Wake);
		let mut Shown: Option<BluetoothSnapshot> = None;
		let mut Good: Option<BluetoothSnapshot> = cached();
		let Tell = |Shown: &mut Option<BluetoothSnapshot>, S: BluetoothSnapshot| {
			if Shown.as_ref() != Some(&S) {
				let Count = |Has: fn(&Device) -> bool| S.devices.iter().filter(|D| Has(D)).count();
				log::info!("bluetooth: {} connected, {} with music, {} with voice, {} with a battery", S.connected.len(), Count(|D| D.music), Count(|D| D.voice), Count(|D| D.battery.is_some()));
				Callback(&S);
				*Shown = Some(S);
			}
		};
		let mut Held = 0u32;
		let mut ReadAndTell = |Shown: &mut Option<BluetoothSnapshot>, Good: &mut Option<BluetoothSnapshot>, Held: &mut u32| {
			let (Now, Transient) = read_with_doubt();
			let Transient = doubtful(Good.as_ref(), &Now, Transient);
			let S = steady(Good.as_ref(), Now, Transient, Held);
			if !Transient {
				*Good = Some(S.clone());
			}
			Tell(Shown, S);
		};
		ReadAndTell(&mut Shown, &mut Good, &mut Held);
		let mut Heard = std::time::Instant::now();
		loop {
			let Wait = if Held > 0 && Held < 8u32 { HOLD_WAIT } else { wait_for(Pace, Heard.elapsed()) };
			let Msg = match Rx.recv_timeout(Wait) {
				Ok(Msg) => Msg,
				Err(RecvTimeoutError::Timeout) => {
					ReadAndTell(&mut Shown, &mut Good, &mut Held);
					continue;
				}
				Err(RecvTimeoutError::Disconnected) => break,
			};
			if matches!(Msg, Msg::Quit) {
				break;
			}
			Heard = std::time::Instant::now();
			loop {
				match Rx.recv_timeout(BURST) {
					Ok(Msg::Quit) => {
						Keep.stop();
						return;
					}
					Ok(Msg::Read) => continue,
					Err(_) => break,
				}
			}
			Keep.refresh_radio(&Wake);
			ReadAndTell(&mut Shown, &mut Good, &mut Held);
		}
		Keep.stop();
	});
	if let Err(E) = Spawned {
		log::warn!("bluetooth: the thread did not start: {E}");
	}
	Subscription::new(move || {
		let _ = Tx.send(Msg::Quit);
	})

}

pub fn read_once() -> BluetoothSnapshot {

	init_mta();
	read()

}

fn radio() -> Option<Radio> {
	super::radio::find(super::radio::Kind::Bluetooth)
}

static LAST: std::sync::Mutex<Option<BluetoothSnapshot>> = std::sync::Mutex::new(None);

fn cached() -> Option<BluetoothSnapshot> {
	LAST.lock().ok().and_then(|Slot| Slot.clone())
}

fn remember(Snapshot: &BluetoothSnapshot) {
	if let Ok(mut Slot) = LAST.lock() {
		*Slot = Some(Snapshot.clone());
	}
}

fn without_radio(AdapterPresent: bool, Version: Option<&'static str>) -> BluetoothSnapshot {
	if AdapterPresent {
		BluetoothSnapshot { available: true, power: Power::Disabled, version: Version, ..Default::default() }
	} else {
		BluetoothSnapshot::default()
	}
}

fn read() -> BluetoothSnapshot {
	read_with_doubt().0
}

fn read_with_doubt() -> (BluetoothSnapshot, bool) {

	let Some(radio) = radio() else { return (without_radio(super::btaudio::adapter_present(), adapter_version()), true) };
	let Doubt = radio.State().map_or(true, |S| S == RadioState::Unknown);
	let Snapshot = read_radio(&radio);
	if !Doubt && Snapshot.power != Power::Disabled {
		remember(&Snapshot);
	}
	(Snapshot, Doubt)

}

fn read_radio(radio: &Radio) -> BluetoothSnapshot {

	let power = super::radio::power_of(radio);
	let Version = adapter_version();
	if power != Power::On {
		return BluetoothSnapshot { available: true, power, version: Version, ..Default::default() };
	}
	let (Connected, mut Addresses) = found(selectors());
	let (Paired, More) = found(paired_selectors());
	Addresses.extend(More);
	let Sounds = super::btaudio::sounds();
	let Devices = with_details(devices_of(Paired, &Connected), &Addresses, &super::btaudio::battery_levels(), &super::btaudio::audio_of(&Sounds), &super::btaudio::sound_links(&Sounds));
	let Connected = Devices.iter().filter(|D| D.connected).map(|D| D.name.clone()).collect();
	BluetoothSnapshot { available: true, power, connected: Connected, devices: Devices, version: Version }

}

fn paired_selectors() -> Vec<windows::core::HSTRING> {

	let mut V = Vec::new();
	if let Ok(S) = BluetoothDevice::GetDeviceSelectorFromPairingState(true) {
		V.push(S);
	}
	if let Ok(S) = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true) {
		V.push(S);
	}
	V

}

fn selectors() -> Vec<windows::core::HSTRING> {

	let mut V = Vec::new();
	if let Ok(S) = BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected) {
		V.push(S);
	}
	if let Ok(S) = BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected) {
		V.push(S);
	}
	V

}

fn found(Selectors: Vec<windows::core::HSTRING>) -> (Vec<String>, Vec<(String, String)>) {

	let (mut Names, mut Addresses): (Vec<String>, Vec<(String, String)>) = (Vec::new(), Vec::new());
	for Sel in Selectors {
		let Some(found) = DeviceInformation::FindAllAsyncAqsFilter(&Sel).ok().and_then(|Op| Op.join().ok()) else { continue };
		for D in found {
			if let Ok(N) = D.Name() {
				let N = N.to_string();
				if N.trim().is_empty() {
					continue;
				}
				if let Some(a) = D.Id().ok().and_then(|Id| super::btaudio::address_of_winrt_id(&Id.to_string())) {
					Addresses.push((N.clone(), a));
				}
				if !Names.contains(&N) {
					Names.push(N);
				}
			}
		}
	}
	(Names, Addresses)

}

struct Follow {
	radio: Option<(Radio, i64)>,
	watchers: Vec<(DeviceWatcher, i64, i64, i64)>,
}

impl Follow {
	fn new(Wake: &Sender<Msg>) -> Follow {

		let mut F = Follow { radio: None, watchers: Vec::new() };
		F.refresh_radio(Wake);
		for Sel in selectors() {
			let Ok(W) = DeviceInformation::CreateWatcherAqsFilter(&Sel) else { continue };
			let (a, U, R) = (poke(Wake), poke(Wake), poke(Wake));
			let Tokens = (
				W.Added(&TypedEventHandler::new(move |_, _| {
					a();
					Ok(())
				})),
				W.Updated(&TypedEventHandler::new(move |_, _| {
					U();
					Ok(())
				})),
				W.Removed(&TypedEventHandler::new(move |_, _| {
					R();
					Ok(())
				})),
			);
			if let (Ok(a), Ok(U), Ok(R)) = Tokens
				&& W.Start().is_ok()
			{
				F.watchers.push((W, a, U, R));
			}
		}
		F

	}

	fn refresh_radio(&mut self, Wake: &Sender<Msg>) {

		let Some(R) = radio() else {
			self.radio = None;
			return;
		};
		if self.radio.as_ref().is_some_and(|(Old, _)| *Old == R) {
			return;
		}
		if let Some((Old, T)) = self.radio.take() {
			let _ = Old.RemoveStateChanged(T);
		}
		let P = poke(Wake);
		if let Ok(T) = R.StateChanged(&TypedEventHandler::new(move |_, _| {
			P();
			Ok(())
		})) {
			self.radio = Some((R, T));
		}

	}

	fn stop(&mut self) {

		if let Some((R, T)) = self.radio.take() {
			let _ = R.RemoveStateChanged(T);
		}
		for (W, a, U, R) in self.watchers.drain(..) {
			let _ = W.Stop();
			let _ = W.RemoveAdded(a);
			let _ = W.RemoveUpdated(U);
			let _ = W.RemoveRemoved(R);
		}

	}
}

fn poke(Wake: &Sender<Msg>) -> impl Fn() + Send + 'static {

	let Tx = Wake.clone();
	move || {
		let _ = Tx.send(Msg::Read);
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_device_gets_its_battery_and_its_sound_by_its_address() {

		let Names = |V: &[&str]| V.iter().map(|S| S.to_string()).collect::<Vec<_>>();
		let List = devices_of(Names(&["Kulaklık", "Fare", "Klavye"]), &Names(&["Fare"]));
		let Addresses = vec![("Fare".to_string(), "F00DCAFE0001".to_string()), ("Kulaklık".to_string(), "94DB56ABCDEF".to_string())];
		let Out = with_details(List, &Addresses, &[("F00DCAFE0001".to_string(), 49)], &["94DB56ABCDEF".to_string()], &[]);
		let Shown: Vec<(&str, Option<u8>, bool, bool)> = Out.iter().map(|D| (D.name.as_str(), D.battery, D.audio, D.address.is_some())).collect();
		assert_eq!(Shown, [("Fare", Some(49), false, true), ("Klavye", None, false, false), ("Kulaklık", None, true, true)]);
		let Twice = devices_of(Names(&["Alex's iPhone", "Klavye"]), &Names(&["4"]));
		let Phone = vec![("4".to_string(), "AABBCCDDEEFF".to_string()), ("Alex's iPhone".to_string(), "AABBCCDDEEFF".to_string())];
		let Out = with_details(Twice, &Phone, &[("AABBCCDDEEFF".to_string(), 49)], &[], &[]);
		let Shown: Vec<(&str, bool, Option<u8>)> = Out.iter().map(|D| (D.name.as_str(), D.connected, D.battery)).collect();
		assert_eq!(Shown, [("Alex's iPhone", true, Some(49)), ("Klavye", false, None)]);
		let none = with_details(devices_of(Names(&["a", "b"]), &[]), &[], &[], &[], &[]);
		assert_eq!(none.len(), 2);

	}

	#[test]
	fn music_and_voice_go_to_the_row_of_the_address_and_survive_two_entries_becoming_one() {

		let Names = |V: &[&str]| V.iter().map(|S| S.to_string()).collect::<Vec<_>>();
		let List = devices_of(Names(&["Headset LE", "Mouse"]), &Names(&["Headset"]));
		let Addresses = vec![("Headset".to_string(), "A".to_string()), ("Headset LE".to_string(), "A".to_string()), ("Mouse".to_string(), "B".to_string())];
		let Sound = [("A".to_string(), true, true), ("C".to_string(), true, false)];
		let Out = with_details(List, &Addresses, &[("A".to_string(), 40)], &["A".to_string()], &Sound);
		let Shown: Vec<(&str, bool, bool, Option<u8>)> = Out.iter().map(|D| (D.name.as_str(), D.music, D.voice, D.battery)).collect();
		assert_eq!(Shown, [("Headset LE", true, true, Some(40)), ("Mouse", false, false, None)]);
		let Two = vec![
			Device { name: "a".into(), connected: true, ..Default::default() },
			Device { name: "bb".into(), ..Default::default() },
		];
		let OneAddress = vec![("a".to_string(), "A".to_string()), ("bb".to_string(), "A".to_string())];
		let Out = with_details(Two, &OneAddress, &[("A".to_string(), 7)], &[], &[("A".to_string(), false, true)]);
		assert_eq!((Out.len(), Out[0].music, Out[0].voice, Out[0].battery), (1, false, true, Some(7)));

	}

	#[test]
	fn earbuds_whose_sound_is_not_connected_are_not_connected() {

		let Names = |V: &[&str]| V.iter().map(|S| S.to_string()).collect::<Vec<_>>();
		let List = devices_of(Names(&["Buds Pro", "Fare"]), &Names(&["Buds Pro LE", "Fare"]));
		let Addresses = vec![("Buds Pro".to_string(), "A".to_string()), ("Buds Pro LE".to_string(), "A".to_string()), ("Fare".to_string(), "B".to_string())];
		let Out = with_details(List.clone(), &Addresses, &[("A".to_string(), 80)], &["A".to_string()], &[("A".to_string(), false, false)]);
		let Shown: Vec<(&str, bool)> = Out.iter().map(|D| (D.name.as_str(), D.connected)).collect();
		assert_eq!(Shown, [("Buds Pro LE", false), ("Fare", true)]);
		let Out = with_details(List, &Addresses, &[], &["A".to_string()], &[("A".to_string(), true, false)]);
		assert!(Out[0].connected);

	}

	#[test]
	fn the_paired_devices_are_listed_once_with_the_connected_ones_first() {

		let Names = |V: &[&str]| V.iter().map(|S| S.to_string()).collect::<Vec<_>>();
		let List = devices_of(Names(&["Klavye", "kulaklık", "Fare", "Hoparlör", "Fare"]), &Names(&["Fare", "Kumanda"]));
		let Shown: Vec<(&str, bool)> = List.iter().map(|D| (D.name.as_str(), D.connected)).collect();
		assert_eq!(Shown, [("Fare", true), ("Kumanda", true), ("Hoparlör", false), ("Klavye", false), ("kulaklık", false)]);
		assert!(devices_of(Vec::new(), &[]).is_empty());

	}

	#[test]
	fn a_missing_radio_keeps_the_tile_while_the_adapter_is_there() {

		let S = without_radio(true, Some("5.4"));
		assert!(S.available);
		assert_eq!(S.power, Power::Disabled);
		assert_eq!(S.version, Some("5.4"));
		assert!(S.connected.is_empty() && S.devices.is_empty());
		assert_eq!(without_radio(false, None), BluetoothSnapshot::default());

	}

	#[test]
	fn a_background_follower_looks_often_only_just_after_a_word_from_windows() {

		let S = Duration::from_secs;
		assert_eq!(wait_for(Pace::Panel, S(0)), REFRESH);
		assert_eq!(wait_for(Pace::Panel, S(3600)), REFRESH, "an open panel keeps its pace");
		assert_eq!(wait_for(Pace::Background, S(0)), REFRESH);
		assert_eq!(wait_for(Pace::Background, SETTLE - Duration::from_millis(1)), REFRESH);
		assert_eq!(wait_for(Pace::Background, SETTLE), IDLE);
		assert_eq!(wait_for(Pace::Background, S(3600)), IDLE);

	}

	#[test]
	fn a_reading_with_no_radio_in_it_is_not_believed_at_once_and_not_for_ever() {

		let On = BluetoothSnapshot { available: true, power: Power::On, connected: vec!["Fare".into()], ..Default::default() };
		let Gone = without_radio(true, None);
		let mut Held = 0;
		for _ in 0..8u32 {
			assert_eq!(steady(Some(&On), Gone.clone(), true, &mut Held), On);
		}
		assert_eq!(steady(Some(&On), Gone.clone(), true, &mut Held), Gone);
		assert_eq!(steady(Some(&On), Gone.clone(), true, &mut Held), Gone);
		let Off = BluetoothSnapshot { available: true, power: Power::Off, ..Default::default() };
		assert_eq!(steady(Some(&On), Off.clone(), false, &mut Held), Off);
		assert_eq!(Held, 0);
		assert_eq!(steady(Some(&Off), Gone.clone(), true, &mut Held), Off);
		let mut Fresh = 0;
		assert_eq!(steady(None, Gone.clone(), true, &mut Fresh), Gone);
		assert_eq!(Fresh, 1, "a first reading that saw no radio is asked again after a second, not after the full refresh");
		assert_eq!(steady(Some(&BluetoothSnapshot::default()), BluetoothSnapshot::default(), true, &mut Fresh), BluetoothSnapshot::default());

	}

	#[test]
	fn a_disabled_reading_does_not_take_back_a_radio_that_was_on() {

		let On = BluetoothSnapshot { available: true, power: Power::On, connected: vec!["Fare".into()], ..Default::default() };
		let Off = BluetoothSnapshot { available: true, power: Power::Off, ..Default::default() };
		let Disabled = BluetoothSnapshot { available: true, power: Power::Disabled, ..Default::default() };
		assert!(doubtful(Some(&On), &Disabled, false));
		assert!(doubtful(Some(&On), &Disabled, true));
		assert!(!doubtful(Some(&Off), &Disabled, false));
		assert!(!doubtful(None, &Disabled, false));
		assert!(!doubtful(Some(&On), &Off, false));

	}

	#[test]
	fn a_default_snapshot_is_no_radio_and_nothing_connected() {

		let S = BluetoothSnapshot::default();
		assert!(!S.available && S.connected.is_empty());
		assert_eq!(S.power, Power::Off);

	}
}
