use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::*;

use crate::settings::Settings;
use crate::t;

pub const CAPTURE_ACTION: &str = "@usb-stop";

static HELD: Mutex<Option<(Option<String>, Option<fw_win::hotkey::HotkeyError>)>> = Mutex::new(None);

static WORKING: AtomicBool = AtomicBool::new(false);

pub fn sync(S: &Settings) {

	if !crate::quick_search::hotkey_owner() {
		return;
	}
	let Want = S.usb_stop_hotkey.then(|| S.usb_stop_hotkey_keys.clone()).filter(|K| !K.trim().is_empty());
	let mut Held = HELD.lock().unwrap();
	if Held.as_ref().is_some_and(|(K, E)| *K == Want && E.is_none()) {
		return;
	}
	let R = fw_win::hotkey::set_second(Want.as_deref());
	if let Err(E) = &R {
		log::warn!("usb stop hotkey {Want:?}: {E:?}");
	}
	*Held = Some((Want, R.err()));

}

pub fn resync(Cx: &App) {

	*HELD.lock().unwrap() = None;
	sync(Cx.global::<Settings>());

}

pub fn release_for_capture() {

	if !crate::quick_search::hotkey_owner() {
		return;
	}
	let _ = fw_win::hotkey::set_second(None);
	*HELD.lock().unwrap() = Some((None, None));

}

pub fn problem() -> Option<fw_win::hotkey::HotkeyError> {
	HELD.lock().unwrap().as_ref().and_then(|(_, E)| E.clone())
}

pub fn init(Cx: &mut App) {

	if !crate::quick_search::hotkey_owner() {
		return;
	}
	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
	fw_win::hotkey::set_second_handler(move || {
		let _ = Tx.unbounded_send(());
	});
	Cx.spawn(async move |Cx| {
		use futures::StreamExt;
		while Rx.next().await.is_some() {
			log::info!("usb stop hotkey: the hotkey was pressed");
			Cx.update(toggle);
		}
	})
	.detach();

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
	Resume(char),
	Stop(char),
}

pub fn toggle_target(Stopped: &[char], Removable: &[char], Fake: bool) -> Option<Target> {

	if let Some(&Letter) = Stopped.first() {
		return Some(Target::Resume(Letter.to_ascii_uppercase()));
	}
	if let Some(&Letter) = Removable.first() {
		return Some(Target::Stop(Letter.to_ascii_uppercase()));
	}
	if Fake {
		return Some(Target::Stop('Z'));
	}
	None

}

pub fn toggle(Cx: &mut App) {

	if WORKING.swap(true, Ordering::Relaxed) {
		return;
	}
	if crate::stopped_drives::busy(Cx).is_some() {
		WORKING.store(false, Ordering::Relaxed);
		return;
	}
	let Work = Cx.background_spawn(async move { fw_win::volume::removable_drives() });
	Cx.spawn(async move |Cx| {
		let Removable = Work.await;
		Cx.update(|Cx| act(Cx, Removable));
	})
	.detach();

}

fn act(Cx: &mut App, Removable: Vec<(char, String)>) {

	if crate::stopped_drives::busy(Cx).is_some() {
		WORKING.store(false, Ordering::Relaxed);
		return;
	}
	let Stopped = crate::stopped_drives::list(Cx);
	let StoppedLetters: Vec<char> = Stopped.iter().map(|D| D.letter).collect();
	let RemovableLetters: Vec<char> = Removable.iter().map(|(Letter, _)| *Letter).collect();
	let Some(Target) = toggle_target(&StoppedLetters, &RemovableLetters, crate::admin_helper::eject_fake()) else {
		log::info!("usb stop hotkey: no removable drive to stop and no stopped drive to reconnect");
		WORKING.store(false, Ordering::Relaxed);
		return;
	};
	match Target {
		Target::Resume(Letter) => {
			let Some(Drive) = Stopped.iter().find(|D| D.letter.eq_ignore_ascii_case(&Letter)) else {
				WORKING.store(false, Ordering::Relaxed);
				return;
			};
			let DeviceId = Drive.device_id.clone();
			crate::stopped_drives::set_busy(Some(Letter), Cx);
			let Work = Cx.background_spawn(async move { crate::admin_helper::usb_resume(&DeviceId) });
			Cx.spawn(async move |Cx| {
				let Done = Work.await;
				Cx.update(|Cx| {
					WORKING.store(false, Ordering::Relaxed);
					crate::stopped_drives::set_busy(None, Cx);
					match Done {
						Ok(()) => {
							log::info!("usb stop hotkey: {Letter}: reconnected the USB device");
							crate::stopped_drives::remove(Letter, Cx);
							crate::workspace::refresh_places_everywhere(Cx);
						}
						Err(E) => {
							log::warn!("usb stop hotkey: {Letter}: reconnect failed: {E}");
							if !E.is_empty() {
								notice(t!("Bağlantı kesildi"), E, Cx);
							}
						}
					}
				});
			})
			.detach();
		}
		Target::Stop(Letter) => {
			let Label = Removable
				.iter()
				.find(|(L, _)| L.eq_ignore_ascii_case(&Letter))
				.map(|(_, Label)| Label.trim().to_string())
				.filter(|L| !L.is_empty())
				.unwrap_or_else(|| {
					if crate::admin_helper::eject_fake() {
						"DENEME".to_string()
					} else {
						crate::i18n::t("USB Sürücü").to_string()
					}
				});
			crate::stopped_drives::set_busy(Some(Letter), Cx);
			let Work = Cx.background_spawn(async move { crate::admin_helper::usb_stop(Letter) });
			Cx.spawn(async move |Cx| {
				let Done = Work.await;
				Cx.update(|Cx| {
					WORKING.store(false, Ordering::Relaxed);
					crate::stopped_drives::set_busy(None, Cx);
					match Done {
						Ok(DeviceId) => {
							log::info!("usb stop hotkey: {Letter}: force-stopped USB device ({DeviceId})");
							crate::stopped_drives::add(crate::stopped_drives::StoppedDrive { letter: Letter, label: Label, device_id: DeviceId }, Cx);
							crate::workspace::refresh_places_everywhere(Cx);
						}
						Err(E) => {
							log::warn!("usb stop hotkey: {Letter}: force stop failed: {E}");
							if !E.is_empty() {
								notice(t!("Güvenle çıkar"), E, Cx);
							}
						}
					}
				});
			})
			.detach();
		}
	}

}

fn notice(Title: &'static str, Message: String, Cx: &mut App) {
	if let Some((Handle, _)) = crate::workspace::open_workspaces(Cx).into_iter().next() {
		let _ = Handle.update(Cx, |_, Window, Cx| crate::prompt::notice(Title, Message, Window, Cx));
	} else {
		log::warn!("usb stop hotkey: no window to show the notice in: {Message}");
	}
}

#[cfg(test)]
mod tests {
	use super::{Target, toggle_target};

	#[test]
	fn a_stopped_drive_is_reconnected_before_another_is_stopped() {

		assert_eq!(toggle_target(&['E', 'F'], &['G'], false), Some(Target::Resume('E')));
		assert_eq!(toggle_target(&['E'], &[], true), Some(Target::Resume('E')));
		assert_eq!(toggle_target(&['e'], &['g'], false), Some(Target::Resume('E')));

	}

	#[test]
	fn the_first_removable_drive_is_stopped() {

		assert_eq!(toggle_target(&[], &['G', 'H'], false), Some(Target::Stop('G')));
		assert_eq!(toggle_target(&[], &['G'], true), Some(Target::Stop('G')));

	}

	#[test]
	fn the_demo_drive_is_the_fallback() {
		assert_eq!(toggle_target(&[], &[], true), Some(Target::Stop('Z')));
	}

	#[test]
	fn nothing_to_stop_or_resume() {
		assert_eq!(toggle_target(&[], &[], false), None);
	}
}
