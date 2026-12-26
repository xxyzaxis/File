use super::model::IconBitmap;
use crate::tray_wire::forward::{Method, Outcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Raw {
	pub msg: u32,
	pub wparam: usize,
	pub lparam: isize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relayed {
	NoTarget,
	Done(Outcome),
}

pub trait Relay: Send + Sync {
	fn relay(&self, Raw: Raw, Method: Method) -> Relayed;
	fn target(&self) -> Option<isize>;
	fn invalidate(&self);
	fn set_self(&self, Hwnd: isize);
}

pub trait TrayWindow {
	fn create(&mut self) -> Result<(), String>;
	fn destroy(&mut self);
	fn is_first(&mut self) -> bool;
	fn raise(&mut self);
	fn mirror(&mut self, ExplorerTray: Option<isize>);
	fn hwnd(&self) -> Option<isize>;
}

pub trait Broadcast {
	fn taskbar_created(&mut self);
}

pub trait OwnerSend: Send + Sync {
	fn is_window(&self, Hwnd: isize) -> bool;
	fn owner_pid(&self, Hwnd: isize) -> Option<u32>;
	fn owner_exe(&self, Pid: u32) -> Option<String>;
	fn allow_foreground(&self, Pid: u32);
	fn send_notify(&self, Hwnd: isize, Msg: u32, Wparam: usize, Lparam: isize) -> bool;
}

pub trait IconPixels: Send + Sync {
	fn read(&self, Hicon: isize) -> Option<IconBitmap>;
}

pub trait Clock: Send + Sync {
	fn now_ms(&self) -> u64;
}

pub struct SystemClock;

impl Clock for SystemClock {
	fn now_ms(&self) -> u64 {
		std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as u64)
	}
}
