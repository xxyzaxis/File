use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::Thread;
use std::time::Instant;

use super::queue::{Posted, Queue};

pub const HEARTBEAT_EVERY_MS: u64 = 250;
pub const STALE_AFTER_MS: u64 = 1_000;
pub const CLIP_LEASE_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelMode {
	Search,
	Browse,
	Clipboard,
}

const DEADLINE: u64 = (1 << 46) - 1;

pub struct Clock {
	epoch: Instant,
	manual: Option<AtomicU64>,
}

impl Clock {
	pub fn real() -> Clock {
		Clock { epoch: Instant::now(), manual: None }
	}

	pub fn manual() -> Clock {
		Clock { epoch: Instant::now(), manual: Some(AtomicU64::new(0)) }
	}

	pub fn now_ms(&self) -> u64 {
		match &self.manual {
			Some(M) => M.load(Ordering::Relaxed),
			None => self.epoch.elapsed().as_millis() as u64,
		}
	}

	pub fn set(&self, Ms: u64) {
		if let Some(M) = &self.manual {
			M.store(Ms, Ordering::Relaxed);
		}
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tracked {
	pub win: bool,
	pub alt: bool,
}

impl Tracked {
	pub const fn bits(self) -> u8 {
		(self.win as u8) | ((self.alt as u8) << 1)
	}

	pub const fn from_bits(B: u8) -> Tracked {
		Tracked { win: B & 1 != 0, alt: B & 2 != 0 }
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reset {
	pub seq: u16,
	pub give_up: bool,
}

pub struct Shared {
	clock: Arc<Clock>,
	win_on: AtomicBool,
	alt_on: AtomicBool,
	combos_on: AtomicBool,
	win_e_on: AtomicBool,
	emoji_on: AtomicBool,
	history_on: AtomicBool,
	panel_failures: AtomicU8,
	delivery_failed: AtomicBool,
	digits_on: AtomicBool,
	search_on: AtomicBool,
	panels_on: AtomicU8,
	clip_until: AtomicU64,
	task_manager_on: AtomicBool,
	grave_left: AtomicBool,
	snip_left: AtomicBool,
	win_v_left: AtomicBool,
	log_only: AtomicBool,
	fullscreen: AtomicBool,
	remote: AtomicBool,
	heartbeat: AtomicU64,
	chord_reset: AtomicU32,
	open_seq: AtomicU32,
	believed: AtomicU8,
	forget_alt: AtomicBool,
	chord_held: AtomicBool,
	mask_failed: AtomicU32,
	hook_events: AtomicU64,
	queue: Queue,
	waker: OnceLock<Thread>,
}

impl Shared {
	pub fn new(Clock: Arc<Clock>, LogOnly: bool) -> Shared {
		Shared {
			clock: Clock,
			win_on: AtomicBool::new(false),
			alt_on: AtomicBool::new(false),
			combos_on: AtomicBool::new(false),
			win_e_on: AtomicBool::new(false),
			emoji_on: AtomicBool::new(false),
			history_on: AtomicBool::new(false),
			panel_failures: AtomicU8::new(0),
			delivery_failed: AtomicBool::new(false),
			digits_on: AtomicBool::new(false),
			search_on: AtomicBool::new(false),
			panels_on: AtomicU8::new(0),
			task_manager_on: AtomicBool::new(false),
			grave_left: AtomicBool::new(false),
			snip_left: AtomicBool::new(false),
			win_v_left: AtomicBool::new(false),
			clip_until: AtomicU64::new(0),
			log_only: AtomicBool::new(LogOnly),
			fullscreen: AtomicBool::new(false),
			remote: AtomicBool::new(false),
			heartbeat: AtomicU64::new(0),
			chord_reset: AtomicU32::new(0),
			open_seq: AtomicU32::new(0),
			believed: AtomicU8::new(0),
			forget_alt: AtomicBool::new(false),
			chord_held: AtomicBool::new(false),
			mask_failed: AtomicU32::new(0),
			hook_events: AtomicU64::new(0),
			queue: Queue::new(),
			waker: OnceLock::new(),
		}
	}

	pub fn clock(&self) -> &Arc<Clock> {
		&self.clock
	}

	pub fn set_wanted(&self, WinKey: bool, OwnSwitcher: bool) {

		self.win_on.store(WinKey, Ordering::Relaxed);
		self.alt_on.store(OwnSwitcher, Ordering::Relaxed);

	}

	pub fn set_combos(&self, On: bool) {
		self.combos_on.store(On, Ordering::Relaxed);
	}

	pub fn set_win_e(&self, On: bool) {
		self.win_e_on.store(On, Ordering::Relaxed);
	}

	pub fn set_waker(&self, T: Thread) {
		let _ = self.waker.set(T);
	}

	pub fn beat(&self, Fullscreen: bool) {

		self.fullscreen.store(Fullscreen, Ordering::Relaxed);
		self.heartbeat.store(self.clock.now_ms().saturating_add(1), Ordering::Release);
		let Route = self.clip_until.load(Ordering::Relaxed);
		if Route != 0 && Route >> 48 == 0 {
			self.set_clip_open(true, self.clock.now_ms().saturating_add(CLIP_LEASE_MS));
		}

	}

	pub fn chord_closed(&self, Seq: u16) {
		self.chord_reset.store(u32::from(Seq) << 1, Ordering::Release);
	}

	pub fn give_up(&self, Seq: u16) {
		self.chord_reset.store((u32::from(Seq) << 1) | 1, Ordering::Release);
	}

	pub fn close_current_chord(&self) {

		let n = self.open_seq.load(Ordering::Relaxed);
		self.chord_held.store(false, Ordering::Relaxed);
		self.believed.fetch_and(!2, Ordering::Relaxed);
		self.forget_alt.store(true, Ordering::Release);
		self.chord_closed(((n & 0xFFFF) as u16).max(1));

	}

	pub fn chord_held(&self) -> bool {
		self.chord_held.load(Ordering::Relaxed)
	}

	pub fn believed(&self) -> Tracked {
		Tracked::from_bits(self.believed.load(Ordering::Relaxed))
	}

	pub fn mask_failures(&self) -> u32 {
		self.mask_failed.load(Ordering::Relaxed)
	}

	pub fn log_only(&self) -> bool {
		self.log_only.load(Ordering::Relaxed)
	}

	pub fn pop(&self) -> Option<Posted> {
		self.queue.pop()
	}

	pub(super) fn dispatch(&self, Sender: &dyn super::mask::MaskSender) -> Option<Posted> {

		let (Post, Mask) = self.queue.pop_with_mask()?;
		if Mask && !Sender.send() {
			self.note_mask_failed();
		}
		Some(Post)

	}

	pub fn take_lost(&self) -> bool {
		self.queue.take_lost()
	}

	pub fn win_on(&self) -> bool {
		self.win_on.load(Ordering::Relaxed)
	}

	pub fn alt_on(&self) -> bool {
		self.alt_on.load(Ordering::Relaxed)
	}

	pub fn combos_on(&self) -> bool {
		self.combos_on.load(Ordering::Relaxed)
	}

	pub fn win_e_on(&self) -> bool {
		self.win_e_on.load(Ordering::Relaxed)
	}

	pub fn digits_on(&self) -> bool {
		self.digits_on.load(Ordering::Relaxed)
	}

	pub fn set_digits(&self, On: bool) {
		self.digits_on.store(On, Ordering::Relaxed);
	}

	pub fn search_on(&self) -> bool {
		self.search_on.load(Ordering::Relaxed)
	}

	pub fn set_search(&self, On: bool) {
		self.search_on.store(On, Ordering::Relaxed);
	}

	pub fn panel_on(&self, C: super::machine::Combo) -> bool {

		let Bit = match C {
			super::machine::Combo::ControlCentre => 1,
			super::machine::Combo::Notifications => 2,
			_ => return false,
		};
		self.panels_on.load(Ordering::Relaxed) & Bit != 0

	}

	pub fn task_manager_on(&self) -> bool {
		self.task_manager_on.load(Ordering::Relaxed)
	}

	pub fn set_task_manager(&self, On: bool) {
		self.task_manager_on.store(On, Ordering::Relaxed);
	}

	pub fn grave_left(&self) -> bool {
		self.grave_left.load(Ordering::Relaxed)
	}

	pub fn set_grave_left(&self, On: bool) {
		self.grave_left.store(On, Ordering::Relaxed);
	}

	pub fn snip_left(&self) -> bool {
		self.snip_left.load(Ordering::Relaxed)
	}

	pub fn win_v_left(&self) -> bool {
		self.win_v_left.load(Ordering::Relaxed)
	}

	pub fn set_chords_left(&self, Snip: bool, WinV: bool) {

		self.snip_left.store(Snip, Ordering::Relaxed);
		self.win_v_left.store(WinV, Ordering::Relaxed);

	}

	pub fn set_panels(&self, ControlCentre: bool, Notifications: bool) {
		self.panels_on.store(u8::from(ControlCentre) | (u8::from(Notifications) << 1), Ordering::Relaxed);
	}

	pub fn set_clip_open(&self, On: bool, UntilMs: u64) {
		self.clip_until.store(if On { UntilMs.saturating_add(1) } else { 0 }, Ordering::Release);
	}

	pub fn clip_open(&self) -> bool {

		let Until = self.clip_until.load(Ordering::Acquire);
		Until != 0 && Until >> 48 == 0 && self.clock.now_ms().saturating_add(1) < Until

	}

	pub fn set_emoji(&self, On: bool) {
		self.emoji_on.store(On, Ordering::Release);
	}

	pub fn emoji_on(&self) -> bool {
		self.emoji_on.load(Ordering::Acquire) && !self.delivery_failed.load(Ordering::Relaxed)
	}

	pub fn set_history(&self, Ready: bool) {
		self.history_on.store(Ready, Ordering::Release);
	}

	pub fn history_on(&self) -> bool {
		self.history_on.load(Ordering::Acquire) && !self.delivery_failed.load(Ordering::Relaxed)
	}

	pub fn delivery_available(&self) -> bool {
		!self.delivery_failed.load(Ordering::Acquire)
	}

	pub fn panel_failed(&self, View: crate::shellhost::input_panel::View) {
		self.panel_failures.fetch_or(1 << View as u8, Ordering::Release);
	}

	pub fn panel_available(&self, View: crate::shellhost::input_panel::View) -> bool {
		self.panel_failures.load(Ordering::Acquire) & (1 << View as u8) == 0
	}

	pub(super) fn delivery_failed(&self) {
		self.delivery_failed.store(true, Ordering::Release);
	}

	pub fn set_emoji_session(&self, Session: u16) {
		self.set_panel_session(Session, PanelMode::Search);
	}

	pub fn set_panel_session(&self, Session: u16, Mode: PanelMode) {

		let Tag = (u64::from(Session) << 48) | ((Mode as u64) << 46);
		let Until = self.clock.now_ms().saturating_add(CLIP_LEASE_MS);
		self.clip_until.store(if Session == 0 { 0 } else { Tag | Until }, Ordering::Release);

	}

	pub fn renew_emoji(&self, Session: u16) -> bool {
		self.change_route(Session, Session, None)
	}

	pub fn switch_panel(&self, Session: u16, Next: u16, Mode: PanelMode) -> bool {
		self.change_route(Session, Next, Some(Mode))
	}

	fn change_route(&self, Session: u16, Next: u16, Mode: Option<PanelMode>) -> bool {

		let Route = self.clip_until.load(Ordering::Acquire);
		let Now = self.clock.now_ms();
		let Tag = Mode.map_or(Route & !DEADLINE, |M| (u64::from(Next) << 48) | ((M as u64) << 46));
		Session != 0 && Next != 0 && Route >> 48 == u64::from(Session) && Now < (Route & DEADLINE)
			&& self.clip_until.compare_exchange(Route, Tag | Now.saturating_add(CLIP_LEASE_MS), Ordering::AcqRel, Ordering::Acquire).is_ok()

	}

	pub(super) fn revoke_emoji(&self, Session: u16) {
		let _ = self.clip_until.fetch_update(Ordering::AcqRel, Ordering::Acquire, |Route| {
			(Session != 0 && Route >> 48 == u64::from(Session)).then_some(0)
		});
	}

	pub fn emoji_session(&self) -> u16 {
		self.panel_route().0
	}

	pub(super) fn panel_route(&self) -> (u16, PanelMode) {

		let Route = self.clip_until.load(Ordering::Acquire);
		let Session = (Route >> 48) as u16;
		if Session == 0 || self.delivery_failed.load(Ordering::Relaxed) || self.clock.now_ms() >= (Route & DEADLINE) {
			return (0, PanelMode::Browse);
		}
		let Mode = match (Route >> 46) & 3 {
			0 => PanelMode::Search,
			2 => PanelMode::Clipboard,
			_ => PanelMode::Browse,
		};
		(Session, Mode)

	}

	pub fn stale(&self) -> bool {

		let Beat = self.heartbeat.load(Ordering::Acquire);
		Beat == 0 || self.clock.now_ms().saturating_add(1).saturating_sub(Beat) > STALE_AFTER_MS

	}

	pub fn standing_down(&self) -> bool {
		self.fullscreen.load(Ordering::Relaxed) || self.remote_in_front() || self.stale()
	}

	pub fn set_remote(&self, On: bool) {
		self.remote.store(On, Ordering::Relaxed);
	}

	pub fn remote_in_front(&self) -> bool {
		self.remote.load(Ordering::Relaxed)
	}

	pub fn post(&self, P: Posted) {
		self.try_post(P);
	}

	pub fn try_post(&self, P: Posted) -> bool {
		self.try_post_with_mask(P, false)
	}

	pub(super) fn try_post_with_mask(&self, P: Posted, Mask: bool) -> bool {

		if self.delivery_failed.load(Ordering::Acquire) {
			return false;
		}
		let Queued = self.queue.push_with_mask(P, Mask && !self.log_only());
		if !Queued && let Posted::EmojiKey { session: Session, .. } = P {
			self.revoke_emoji(Session);
		}
		if let Some(T) = self.waker.get() {
			T.unpark();
		}
		Queued

	}

	pub fn next_seq(&self) -> u16 {

		let n = self.open_seq.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
		((n & 0xFFFF) as u16).max(1)

	}

	pub fn take_reset(&self) -> Option<Reset> {

		let v = self.chord_reset.swap(0, Ordering::AcqRel);
		if v == 0 {
			return None;
		}
		Some(Reset { seq: (v >> 1) as u16, give_up: v & 1 != 0 })

	}

	pub fn take_forget_alt(&self) -> bool {
		self.forget_alt.swap(false, Ordering::AcqRel)
	}

	pub fn set_chord_held(&self, Held: bool) {
		self.chord_held.store(Held, Ordering::Relaxed);
	}

	pub fn set_believed(&self, T: Tracked) {
		self.believed.store(T.bits(), Ordering::Relaxed);
	}

	pub fn note_mask_failed(&self) {
		self.mask_failed.fetch_add(1, Ordering::Relaxed);
	}

	pub fn note_hook_called(&self) {
		self.hook_events.fetch_add(1, Ordering::Relaxed);
	}

	pub fn hook_events(&self) -> u64 {
		self.hook_events.load(Ordering::Relaxed)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn shared() -> (Arc<Clock>, Shared) {

		let Clock = Arc::new(Clock::manual());
		(Clock.clone(), Shared::new(Clock, false))

	}

	#[test]
	fn a_layer_whose_interface_never_stamped_the_heartbeat_stands_down() {

		let (_, s) = shared();
		assert!(s.standing_down(), "no heartbeat yet: every key passes");

	}

	#[test]
	fn the_heartbeat_keeps_it_up_and_going_stale_stands_it_down_and_a_new_beat_brings_it_back() {

		let (Clock, s) = shared();
		Clock.set(5_000);
		s.beat(false);
		assert!(!s.standing_down());
		Clock.set(5_000 + STALE_AFTER_MS);
		assert!(!s.standing_down(), "exactly at the limit is still alive");
		Clock.set(5_000 + STALE_AFTER_MS + 1);
		assert!(s.standing_down(), "one millisecond past the limit");
		Clock.set(9_000);
		s.beat(false);
		assert!(!s.standing_down());

	}

	#[test]
	fn a_beat_at_time_zero_counts_as_a_beat() {

		let (_, s) = shared();
		s.beat(false);
		assert!(!s.standing_down());

	}

	#[test]
	fn a_full_screen_program_in_front_stands_the_switcher_down_and_leaving_it_brings_it_back() {

		let (Clock, s) = shared();
		Clock.set(100);
		s.beat(true);
		assert!(s.standing_down());
		assert!(!s.stale(), "the interface is alive: the Windows key is still ours");
		s.beat(false);
		assert!(!s.standing_down());
		Clock.set(100 + STALE_AFTER_MS + 1);
		assert!(s.stale() && s.standing_down());

	}

	#[test]
	fn a_reset_is_read_once_and_carries_its_opening_and_whether_to_give_up() {

		let (_, s) = shared();
		assert_eq!(s.take_reset(), None);
		s.chord_closed(7);
		assert_eq!(s.take_reset(), Some(Reset { seq: 7, give_up: false }));
		assert_eq!(s.take_reset(), None);
		s.give_up(65_535);
		assert_eq!(s.take_reset(), Some(Reset { seq: 65_535, give_up: true }));

	}

	#[test]
	fn a_reset_written_while_another_is_being_taken_is_never_lost() {

		use std::sync::atomic::AtomicBool;
		let (_, s) = shared();
		let s = Arc::new(s);
		let Done = Arc::new(AtomicBool::new(false));
		let LastSeen = Arc::new(AtomicU32::new(0));
		let Reader = {
			let (s, Done, LastSeen) = (s.clone(), Done.clone(), LastSeen.clone());
			std::thread::spawn(move || {
				while !Done.load(Ordering::Acquire) {
					if let Some(R) = s.take_reset() {
						LastSeen.store(u32::from(R.seq), Ordering::Release);
					}
				}
				if let Some(R) = s.take_reset() {
					LastSeen.store(u32::from(R.seq), Ordering::Release);
				}
			})
		};
		let mut Lost = 0;
		for I in 1..=200_000u32 {
			let Seq = (I % 60_000 + 1) as u16;
			s.chord_closed(Seq.wrapping_sub(1).max(1));
			s.chord_closed(Seq);
			let mut Spins = 0u32;
			while LastSeen.load(Ordering::Acquire) != u32::from(Seq) {
				Spins += 1;
				if Spins > 5_000_000 {
					Lost += 1;
					break;
				}
				std::hint::spin_loop();
			}
			if Lost > 0 {
				break;
			}
		}
		Done.store(true, Ordering::Release);
		Reader.join().unwrap();
		assert_eq!(Lost, 0, "a reset was overwritten by the take that was reading the one before");

	}

	#[test]
	fn opening_numbers_start_at_one_and_never_come_out_zero() {

		let (_, s) = shared();
		assert_eq!(s.next_seq(), 1);
		assert_eq!(s.next_seq(), 2);
		let S2 = Shared::new(Arc::new(Clock::manual()), false);
		S2.open_seq.store(65_535, Ordering::Relaxed);
		assert_eq!(S2.next_seq(), 1, "wrapped past 0");

	}

	#[test]
	fn tracked_keys_pack_into_bits_and_back() {

		for B in 0..4u8 {
			assert_eq!(Tracked::from_bits(B).bits(), B);
		}
		assert_eq!(Tracked { win: true, alt: false }.bits(), 1);

	}

	#[test]
	fn the_wanted_flags_and_the_log_only_flag_are_read_back() {

		let (_, s) = shared();
		assert!(!s.win_on() && !s.alt_on() && !s.log_only());
		s.set_wanted(true, false);
		assert!(s.win_on() && !s.alt_on());
		assert!(Shared::new(Arc::new(Clock::manual()), true).log_only());

	}

	#[test]
	fn closing_the_current_chord_clears_chord_held_at_once() {

		let (_, s) = shared();
		let Seq = s.next_seq();
		s.set_chord_held(true);
		s.close_current_chord();
		assert!(!s.chord_held());
		assert_eq!(s.take_reset(), Some(Reset { seq: Seq, give_up: false }));

	}
}
