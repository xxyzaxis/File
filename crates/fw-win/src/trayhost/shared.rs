use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use parking_lot::Mutex;

use super::model::{ApplyOutcome, IconId, Prepared, Snapshot, TrayEvent, TrayModel};
use crate::tray_wire::notify::{Nim, NotifyIconRequest};
use crate::tray_wire::{IconKey, Rect};

pub const EVENT_QUEUE: usize = 1024;

macro_rules! counters {
	($($name:ident),* $(,)?) => {
		#[derive(Default)]
		pub struct Counters { $(pub $name: AtomicU64),* }

		#[derive(Clone, Debug, Default, PartialEq, Eq)]
		pub struct Counts { $(pub $name: u64),* }

		impl Counters {
			pub fn snapshot(&self) -> Counts { Counts { $($name: self.$name.load(Ordering::Relaxed)),* } }
		}

		impl Counts {
			pub fn summary(&self) -> String {
				let mut parts: Vec<String> = Vec::new();
				$( if self.$name != 0 { parts.push(format!("{} {}", stringify!($name), self.$name)); } )*
				if parts.is_empty() { "nothing yet".to_string() } else { parts.join(", ") }
			}
		}
	};
}

counters!(
	messages,
	notify,
	appbar,
	service,
	rect_queries,
	rect_answered,
	unknown_kind,
	unparsed,
	adds,
	re_adds,
	modifies,
	modify_unknown,
	adopted,
	adopted_version_guessed,
	first_add_refused,
	deletes,
	delete_unknown,
	set_versions,
	version_refused,
	set_focus,
	icons_full,
	pixel_failures,
	balloons,
	dead_dropped,
	forwarded,
	forward_timed_out,
	forward_target_gone,
	no_target,
	other_messages_passed_on,
	handler_panics,
	clicks_sent,
	clicks_dropped,
	explorer_refused,
	local_registered,
	local_sent_by_others,
	raised,
	appbar_own,
	appbar_new_refused,
);

pub(crate) fn bump(C: &AtomicU64) {
	C.fetch_add(1, Ordering::Relaxed);
}

pub(crate) struct State {
	pub model: TrayModel,
	pub rects: HashMap<IconId, Rect>,
	pub seen_keys: HashSet<IconKey>,
	pub fallback_rect: Option<Rect>,
}

pub struct Shared {
	pub(crate) state: Mutex<State>,
	generation: AtomicU64,
	beat: AtomicU64,
	pub counters: Counters,
	events: Sender<TrayEvent>,
}

impl Shared {
	pub fn new() -> (Shared, Receiver<TrayEvent>) {

		let (Tx, Rx) = bounded(EVENT_QUEUE);
		let S = Shared {
			state: Mutex::new(State { model: TrayModel::new(), rects: HashMap::new(), seen_keys: HashSet::new(), fallback_rect: None }),
			generation: AtomicU64::new(0),
			beat: AtomicU64::new(0),
			counters: Counters::default(),
			events: Tx,
		};
		(S, Rx)

	}

	pub fn generation(&self) -> u64 {
		self.generation.load(Ordering::Acquire)
	}

	pub(crate) fn beat(&self) {
		self.beat.fetch_add(1, Ordering::Relaxed);
	}

	pub fn heartbeat(&self) -> u64 {
		self.beat.load(Ordering::Relaxed)
	}

	pub(crate) fn publish(&self, G: u64, Events: &[TrayEvent]) {

		self.generation.store(G, Ordering::Release);
		for E in Events {
			match self.events.try_send(*E) {
				Ok(()) | Err(TrySendError::Disconnected(_)) => {}
				Err(TrySendError::Full(_)) => {}
			}
		}

	}

	pub(crate) fn apply(&self, Req: &NotifyIconRequest, Prep: Prepared) -> ApplyOutcome {

		let (Out, G) = {
			let mut St = self.state.lock();
			let Out = St.model.apply(Req, Prep);
			if let Some(Id) = Out.removed {
				St.rects.remove(&Id);
			}
			(Out, St.model.generation())
		};
		self.publish(G, &Out.events);
		Out

	}

	pub(crate) fn note_key(&self, Req: &NotifyIconRequest) -> bool {

		const LIMIT: usize = super::model::MAX_ICONS * 4;
		let Key = Req.data.key();
		let mut St = self.state.lock();
		match Req.message {
			Nim::Add => {
				if St.seen_keys.contains(&Key) || St.seen_keys.len() >= LIMIT {
					false
				} else {
					St.seen_keys.insert(Key);
					true
				}
			}
			Nim::Modify | Nim::SetVersion => St.seen_keys.contains(&Key),
			Nim::Delete => St.seen_keys.remove(&Key),
			Nim::SetFocus => true,
		}

	}

	pub fn snapshot(&self) -> Snapshot {
		self.state.lock().model.snapshot()
	}

	pub(crate) fn knows(&self, Req: &NotifyIconRequest) -> bool {
		self.state.lock().model.find(&Req.data.key()).is_some()
	}

	pub fn snapshot_if_changed(&self, Last: u64) -> Option<Snapshot> {

		if self.generation() == Last {
			return None;
		}
		Some(self.snapshot())

	}

	pub fn icon_count(&self, LogOnly: bool) -> usize {

		let St = self.state.lock();
		if LogOnly { St.seen_keys.len() } else { St.model.len() }

	}

	pub fn set_icon_rects(&self, Rects: &[(IconId, Rect)]) {

		let mut St = self.state.lock();
		let Ids: HashSet<IconId> = St.model.icons().iter().map(|I| I.id).collect();
		St.rects = Rects.iter().filter(|(Id, _)| Ids.contains(Id)).cloned().collect();

	}

	pub fn set_fallback_rect(&self, rect: Option<Rect>) {
		self.state.lock().fallback_rect = rect;
	}

	pub(crate) fn drop_icon(&self, Id: IconId) -> bool {

		let (Removed, G) = {
			let mut St = self.state.lock();
			St.rects.remove(&Id);
			let R = St.model.remove(Id);
			(R, St.model.generation())
		};
		if Removed {
			self.publish(G, &[TrayEvent::Removed(Id)]);
			bump(&self.counters.dead_dropped);
		}
		Removed

	}
}

#[cfg(test)]
mod tests {
	use super::super::model::test_util::*;
	use super::*;

	#[test]
	fn apply_publishes_the_generation_and_the_events() {

		let (S, Rx) = Shared::new();
		assert_eq!(S.generation(), 0);
		S.apply(&add(1, 1), Prepared::default());
		assert_eq!(S.generation(), 1);
		assert!(matches!(Rx.try_recv(), Ok(TrayEvent::Added(_))));
		let Snap = S.snapshot_if_changed(0).unwrap();
		assert_eq!(Snap.icons.len(), 1);
		assert!(S.snapshot_if_changed(Snap.generation).is_none(), "nothing changed since");

	}

	#[test]
	fn a_full_queue_drops_events_but_the_generation_still_moves() {

		let (S, Rx) = Shared::new();
		S.apply(&add(1000, 1), Prepared::default());
		let mut D = data(1000, 1, crate::tray_wire::notify::nif::TIP);
		for N in 0..(EVENT_QUEUE * 2) {
			D.tip = format!("tip {N}");
			S.apply(&req(Nim::Modify, D.clone()), Prepared::default());
		}
		assert!(Rx.len() <= EVENT_QUEUE);
		assert_eq!(Rx.len(), EVENT_QUEUE, "the queue is full, not larger");
		let G = S.generation();
		assert!(G > EVENT_QUEUE as u64, "every change was counted");

	}

	#[test]
	fn rects_are_dropped_with_their_icon_and_unknown_ids_ignored() {

		let (S, _rx) = Shared::new();
		S.apply(&add(1, 1), Prepared::default());
		let Id = S.snapshot().icons[0].id;
		S.set_icon_rects(&[(Id, Rect { left: 1, top: 2, right: 3, bottom: 4 }), (IconId(999), Rect::default())]);
		assert_eq!(S.state.lock().rects.len(), 1);
		S.apply(&req(Nim::Delete, data(1, 1, 0)), Prepared::default());
		assert!(S.state.lock().rects.is_empty());

	}

	#[test]
	fn log_only_keeps_keys_and_nothing_else() {

		let (S, _rx) = Shared::new();
		assert!(S.note_key(&add(1, 1)));
		assert!(!S.note_key(&add(1, 1)));
		assert!(S.note_key(&add(2, 1)));
		assert_eq!(S.icon_count(true), 2);
		assert_eq!(S.icon_count(false), 0, "the model itself stays empty");
		assert!(S.note_key(&req(Nim::Modify, data(1, 1, 0))));
		assert!(!S.note_key(&req(Nim::Modify, data(9, 9, 0))));
		assert!(S.note_key(&req(Nim::Delete, data(1, 1, 0))));
		assert!(!S.note_key(&req(Nim::Delete, data(1, 1, 0))));
		assert_eq!(S.icon_count(true), 1);

	}

	#[test]
	fn counts_print_only_what_happened() {

		let C = Counters::default();
		assert_eq!(C.snapshot().summary(), "nothing yet");
		bump(&C.adds);
		bump(&C.adds);
		bump(&C.forwarded);
		assert_eq!(C.snapshot().summary(), "adds 2, forwarded 1");

	}
}
