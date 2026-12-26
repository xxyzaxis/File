pub mod console;
pub mod hotkey;
pub mod link;
pub mod procs;
pub mod registry;
pub mod session;
pub mod signals;
pub mod taskbar;
pub mod tbwin;
pub mod ui;
pub mod workarea;

use std::time::{SystemTime, UNIX_EPOCH};

use crate::machine::Millis;
use crate::sys::Clock;

pub struct SystemClock;

impl Clock for SystemClock {
	fn now_ms(&self) -> Millis {
		SystemTime::now().duration_since(UNIX_EPOCH).map(|D| D.as_millis() as Millis).unwrap_or(0)
	}
}

pub fn wide(S: &str) -> Vec<u16> {
	S.encode_utf16().chain(std::iter::once(0)).collect()
}
