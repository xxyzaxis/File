use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::Receiver;

use super::handshake::Handshake;
use super::model::TrayEvent;
use super::shared::Shared;
use super::traits::OwnerSend;
use super::view::TrayView;
use super::win;
use crate::tray_wire::rect::RectPacking;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayHostConfig {
	pub log_only: bool,
	pub rect_packing: Option<RectPacking>,
	pub broadcast_on_start: bool,
	pub visible: bool,
}

impl Default for TrayHostConfig {
	fn default() -> Self {
		TrayHostConfig { log_only: false, rect_packing: None, broadcast_on_start: true, visible: false }
	}
}

const STOP_WAIT: Duration = Duration::from_secs(3);

pub struct TrayHost {
	view: TrayView,
	events: Receiver<TrayEvent>,
	handshake: Arc<Handshake>,
	done: Receiver<()>,
	thread: Option<JoinHandle<()>>,
}

impl TrayHost {
	pub fn start(Cfg: TrayHostConfig) -> Result<TrayHost, String> {

		let (shared, Events) = Shared::new();
		let shared = Arc::new(shared);
		let Handshake = Arc::new(Handshake::new());
		let (Thread, Done) = win::spawn(&Cfg, shared.clone(), Handshake.clone())?;
		let Owners: Arc<dyn OwnerSend> = Arc::new(win::Win32Owners);
		Ok(TrayHost { view: TrayView::new(shared, Owners, Cfg.log_only), events: Events, handshake: Handshake, done: Done, thread: Some(Thread) })

	}

	pub fn view(&self) -> TrayView {
		self.view.clone()
	}

	pub fn events(&self) -> &Receiver<TrayEvent> {
		&self.events
	}

	pub fn stop(&mut self) {

		let Some(Thread) = self.thread.take() else { return };
		win::request_close(self.handshake.give_up());
		match self.done.recv_timeout(STOP_WAIT) {
			Ok(()) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
				let _ = Thread.join();
			}
			Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
				log::error!("tray host: the thread did not end within {} s; its window stays until it does or the process ends", STOP_WAIT.as_secs());
			}
		}

	}
}

impl Drop for TrayHost {
	fn drop(&mut self) {
		self.stop();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_default_configuration_is_the_careful_one() {

		let C = TrayHostConfig::default();
		assert!(!C.log_only && !C.visible);
		assert_eq!(C.rect_packing, None, "rectangle queries stay Explorer's until the packing is known");
		assert!(C.broadcast_on_start);

	}
}
