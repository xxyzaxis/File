pub mod audio;
pub mod bluetooth;
pub mod brightness;
pub mod btaudio;
pub mod hyperwatch;
pub mod media;
pub mod netspeed;
pub mod network;
pub mod inuse;
pub mod power;
pub mod radio;
pub mod toggles;
pub mod wifi;

use std::sync::Arc;

use parking_lot::Mutex;

pub struct Hub<T>(Arc<HubShared<T>>);

struct HubShared<T> {
	inner: Mutex<HubInner<T>>,
}

type Follower<T> = Arc<dyn Fn(&T) + Send + Sync>;

struct HubInner<T> {
	latest: Option<T>,
	subs: Vec<(u64, Follower<T>)>,
	next: u64,
}

impl<T> Clone for Hub<T> {
	fn clone(&self) -> Self {
		Hub(self.0.clone())
	}
}

impl<T: Clone + PartialEq + Send + 'static> Hub<T> {
	pub fn new() -> Hub<T> {
		Hub(Arc::new(HubShared { inner: Mutex::new(HubInner { latest: None, subs: Vec::new(), next: 1 }) }))
	}

	pub fn publish(&self, Value: T) {

		let Subs: Vec<Follower<T>> = {
			let mut G = self.0.inner.lock();
			if G.latest.as_ref() == Some(&Value) {
				return;
			}
			G.latest = Some(Value.clone());
			G.subs.iter().map(|(_, F)| F.clone()).collect()
		};
		for F in Subs {
			F(&Value);
		}

	}

	pub fn latest(&self) -> Option<T> {
		self.0.inner.lock().latest.clone()
	}

	pub(crate) fn clear(&self) {
		self.0.inner.lock().latest = None;
	}

	pub fn subscribe(&self, Callback: impl Fn(&T) + Send + Sync + 'static) -> Subscription {

		let F: Follower<T> = Arc::new(Callback);
		let (Id, Now) = {
			let mut G = self.0.inner.lock();
			let Id = G.next;
			G.next += 1;
			G.subs.push((Id, F.clone()));
			(Id, G.latest.clone())
		};
		if let Some(V) = Now {
			F(&V);
		}
		let hub = self.clone();
		Subscription { end: Some(Box::new(move || hub.0.inner.lock().subs.retain(|(I, _)| *I != Id))) }

	}
}

impl<T: Clone + PartialEq + Send + 'static> Default for Hub<T> {
	fn default() -> Self {
		Hub::new()
	}
}

#[must_use = "dropping a Subscription ends it"]
pub struct Subscription {
	end: Option<Box<dyn FnOnce() + Send>>,
}

impl Subscription {
	pub(crate) fn new(End: impl FnOnce() + Send + 'static) -> Subscription {
		Subscription { end: Some(Box::new(End)) }
	}
}

impl Drop for Subscription {
	fn drop(&mut self) {
		if let Some(F) = self.end.take() {
			F();
		}
	}
}

#[derive(Debug)]
pub struct Latest<T> {
	pending: Option<T>,
	woken: bool,
}

impl<T> Default for Latest<T> {
	fn default() -> Self {
		Latest { pending: None, woken: false }
	}
}

impl<T> Latest<T> {
	pub fn push(&mut self, Value: T) -> bool {

		self.pending = Some(Value);
		!std::mem::replace(&mut self.woken, true)

	}

	pub fn take(&mut self) -> Option<T> {

		self.woken = false;
		self.pending.take()

	}
}

pub(crate) struct Shared<T>(Mutex<Latest<T>>);

impl<T> Shared<T> {
	pub fn new() -> Arc<Shared<T>> {
		Arc::new(Shared(Mutex::new(Latest::default())))
	}

	pub fn push(&self, V: T) -> bool {
		self.0.lock().push(V)
	}

	pub fn take(&self) -> Option<T> {
		self.0.lock().take()
	}
}

pub(crate) fn init_mta() {

	use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
	unsafe {
		let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::atomic::{AtomicUsize, Ordering};

	#[test]
	fn a_hub_tells_its_followers_only_what_changed() {

		let hub: Hub<u32> = Hub::new();
		let Seen = Arc::new(Mutex::new(Vec::new()));
		let S = Seen.clone();
		let _sub = hub.subscribe(move |V| S.lock().push(*V));
		assert!(Seen.lock().is_empty(), "nothing has been read yet");
		hub.publish(5);
		hub.publish(5);
		hub.publish(6);
		assert_eq!(*Seen.lock(), vec![5, 6], "the same value twice reaches nobody");
		assert_eq!(hub.latest(), Some(6));

	}

	#[test]
	fn a_follower_that_comes_late_is_told_the_latest_at_once_and_one_that_left_hears_no_more() {

		let hub: Hub<u32> = Hub::new();
		hub.publish(1);
		let Count = Arc::new(AtomicUsize::new(0));
		let C = Count.clone();
		let Sub = hub.subscribe(move |_| {
			C.fetch_add(1, Ordering::SeqCst);
		});
		assert_eq!(Count.load(Ordering::SeqCst), 1, "told the current value on joining");
		hub.publish(2);
		assert_eq!(Count.load(Ordering::SeqCst), 2);
		drop(Sub);
		hub.publish(3);
		assert_eq!(Count.load(Ordering::SeqCst), 2, "dropped: no more calls");

	}

	#[test]
	fn writes_that_pile_up_are_cut_to_the_last_and_the_worker_is_woken_once() {

		let mut Q: Latest<u32> = Latest::default();
		let Wakes = (1..=100).filter(|&V| Q.push(V)).count();
		assert_eq!(Wakes, 1, "one wake-up for the whole burst");
		assert_eq!(Q.take(), Some(100), "only the newest is applied");
		assert_eq!(Q.take(), None, "and it is applied once");
		assert!(Q.push(7));
		assert!(!Q.push(8));
		assert_eq!(Q.take(), Some(8));

	}

	#[test]
	fn the_shared_queue_is_the_same_thing_between_threads() {

		let Q = Shared::<u32>::new();
		let Q2 = Q.clone();
		let Woke = std::thread::spawn(move || (0..50).filter(|&V| Q2.push(V)).count()).join().unwrap();
		assert_eq!(Woke, 1);
		assert_eq!(Q.take(), Some(49));

	}
}
