use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use parking_lot::Mutex;

use super::mask::MaskSender;
use super::service::{Canary, KeyProbe};
use crate::switcher::hook::{KeyFeed, OnRaw};

#[derive(Default)]
pub struct FakeMask {
	sent: AtomicU32,
	pub refuse: std::sync::atomic::AtomicBool,
}

impl FakeMask {
	pub fn sent(&self) -> u32 {
		self.sent.load(Ordering::Relaxed)
	}
}

impl MaskSender for FakeMask {
	fn send(&self) -> bool {

		self.sent.fetch_add(1, Ordering::Relaxed);
		!self.refuse.load(Ordering::Relaxed)

	}
}

#[derive(Default)]
pub struct FakeProbe {
	down: Mutex<HashSet<u32>>,
	out_of_reach: std::sync::atomic::AtomicBool,
}

impl FakeProbe {
	pub fn set_out_of_reach(&self, V: bool) {
		self.out_of_reach.store(V, Ordering::Relaxed);
	}

	pub fn set(&self, Vk: u32, Down: bool) {

		let mut D = self.down.lock();
		if Down {
			D.insert(Vk);
		} else {
			D.remove(&Vk);
		}

	}
}

impl KeyProbe for FakeProbe {
	fn down(&self, Vk: u32) -> bool {
		self.down.lock().contains(&Vk)
	}

	fn front_out_of_reach(&self) -> bool {
		self.out_of_reach.load(Ordering::Relaxed)
	}
}

#[derive(Default)]
pub struct RefusingFeed {
	pub attempts: u32,
}

impl KeyFeed for RefusingFeed {
	fn start_raw(&mut self, _on_raw: OnRaw) -> anyhow::Result<()> {

		self.attempts += 1;
		anyhow::bail!("the system refused the hook")

	}
	fn stop(&mut self) {}
	fn running(&self) -> bool {
		false
	}
}

#[derive(Default)]
pub struct FakeCanary {
	events: AtomicU64,
	starts: AtomicU32,
	stops: AtomicU32,
	refused: std::sync::atomic::AtomicBool,
}

impl FakeCanary {
	pub fn advance(&self) {
		self.events.fetch_add(1, Ordering::Relaxed);
	}

	pub fn refuse(&self) {
		self.refused.store(true, Ordering::Relaxed);
	}

	pub fn started(&self) -> u32 {
		self.starts.load(Ordering::Relaxed)
	}

	pub fn stopped(&self) -> u32 {
		self.stops.load(Ordering::Relaxed)
	}
}

impl Canary for FakeCanary {
	fn start(&mut self) -> anyhow::Result<()> {

		if self.refused.load(Ordering::Relaxed) {
			anyhow::bail!("refused");
		}
		self.starts.fetch_add(1, Ordering::Relaxed);
		Ok(())

	}
	fn stop(&mut self) {
		self.stops.fetch_add(1, Ordering::Relaxed);
	}
	fn events(&self) -> u64 {
		self.events.load(Ordering::Relaxed)
	}
}
