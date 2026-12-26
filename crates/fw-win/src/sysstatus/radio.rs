use std::time::Duration;
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};

use super::init_mta;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	WiFi,
	Bluetooth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Power {
	#[default]
	Off,
	On,
	Disabled,
}

pub fn toggled(Now: Power) -> Option<bool> {
	match Now {
		Power::Off => Some(true),
		Power::On => Some(false),
		Power::Disabled => None,
	}
}

const LIST_WAIT: Duration = Duration::from_millis(50);

pub(crate) fn find(Kind: Kind) -> Option<Radio> {

	let Want = match Kind {
		Kind::WiFi => RadioKind::WiFi,
		Kind::Bluetooth => RadioKind::Bluetooth,
	};
	asked_again(4u32, LIST_WAIT, || {
		let All = Radio::GetRadiosAsync().ok()?.join().ok()?;
		All.into_iter().find(|R| R.Kind().ok() == Some(Want))
	})

}

fn asked_again<T>(Tries: u32, Wait: Duration, mut Ask: impl FnMut() -> Option<T>) -> Option<T> {

	for Attempt in 0..Tries {
		if Attempt > 0 {
			std::thread::sleep(Wait);
		}
		if let Some(Found) = Ask() {
			return Some(Found);
		}
	}
	None

}

pub(crate) fn power_of(radio: &Radio) -> Power {
	match radio.State().unwrap_or(RadioState::Unknown) {
		RadioState::On => Power::On,
		RadioState::Disabled => Power::Disabled,
		_ => Power::Off,
	}
}

pub fn read_once(Kind: Kind) -> Option<Power> {

	init_mta();
	find(Kind).map(|R| power_of(&R))

}

pub fn set_blocking(Kind: Kind, On: bool) -> Result<(), String> {

	let Allowed = |S: RadioAccessStatus, What: &str| if S == RadioAccessStatus::Allowed { Ok(()) } else { Err(format!("{What}: Windows said no ({})", S.0)) };
	match Radio::RequestAccessAsync().and_then(|Op| Op.join()) {
		Ok(Access) => Allowed(Access, "access to the radios")?,
		Err(E) => log::debug!("radio: the access question was not answered ({E}); switching without it"),
	}
	let radio = find(Kind).ok_or("the machine has no such radio")?;
	let Answer = radio.SetStateAsync(if On { RadioState::On } else { RadioState::Off }).and_then(|Op| Op.join()).map_err(|E| E.to_string())?;
	Allowed(Answer, "the switch")

}

pub fn set(Kind: Kind, On: bool) {

	let Spawned = std::thread::Builder::new().name("fw-radio".into()).spawn(move || {
		init_mta();
		if let Err(E) = set_blocking(Kind, On) {
			log::warn!("radio: {Kind:?} was not switched {}: {E}", if On { "on" } else { "off" });
		}
	});
	if let Err(E) = Spawned {
		log::warn!("radio: the thread did not start: {E}");
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_press_asks_for_the_other_state_and_for_nothing_when_the_radio_cannot_be_switched() {

		assert_eq!(toggled(Power::Off), Some(true));
		assert_eq!(toggled(Power::On), Some(false));
		assert_eq!(toggled(Power::Disabled), None);

	}

	#[test]
	fn a_missed_listing_is_asked_again_before_a_machine_without_the_radio_is_believed() {

		let mut Asked = 0;
		let Found = asked_again(4u32, Duration::ZERO, || {
			Asked += 1;
			(Asked == 2).then_some("Bluetooth")
		});
		assert_eq!(Found, Some("Bluetooth"));
		assert_eq!(Asked, 2);

	}

	#[test]
	fn a_machine_without_the_radio_is_asked_the_whole_number_of_tries() {

		let mut Asked = 0;
		let Found: Option<&str> = asked_again(4u32, Duration::ZERO, || {
			Asked += 1;
			None
		});
		assert_eq!(Found, None);
		assert_eq!(Asked, 4u32);

	}

	#[test]
	#[ignore = "switches the Wi-Fi radio of the PC it runs on, and back; run by hand"]
	fn the_wifi_radio_is_switched_and_put_back() {

		let Some(Was) = read_once(Kind::WiFi) else { return };
		let Some(Other) = toggled(Was) else { return };
		set_blocking(Kind::WiFi, Other).expect("the switch");
		let Now = read_once(Kind::WiFi);
		set_blocking(Kind::WiFi, !Other).expect("the switch back");
		assert_eq!(Now, Some(if Other { Power::On } else { Power::Off }));
		assert_eq!(read_once(Kind::WiFi), Some(Was));

	}
}
