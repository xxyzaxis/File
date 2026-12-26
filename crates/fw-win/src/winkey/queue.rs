use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use super::machine::Combo;
use crate::shellhost::input_panel::View;
use crate::switcher::chord::{Dir, Effect, Scope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Posted {
	StartTap,
	Chord { effect: Effect, seq: u16 },
	Lost,
	WinCombo(Combo),
	ClipKey(ClipKey),
	EmojiKey { key: EmojiKey, session: u16 },
	TaskManager,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmojiEdit {
	SelectAll,
	Copy,
	Cut,
	Paste,
	WordBackspace,
	Delete,
	WordDelete,
	MoveLeft { word: bool, extend: bool },
	MoveRight { word: bool, extend: bool },
	MoveHome { extend: bool },
	MoveEnd { extend: bool },
}

impl EmojiEdit {
	pub const ALL: [EmojiEdit; 19] = [
		EmojiEdit::SelectAll,
		EmojiEdit::Copy,
		EmojiEdit::Cut,
		EmojiEdit::Paste,
		EmojiEdit::WordBackspace,
		EmojiEdit::Delete,
		EmojiEdit::WordDelete,
		EmojiEdit::MoveLeft { word: false, extend: false },
		EmojiEdit::MoveLeft { word: false, extend: true },
		EmojiEdit::MoveLeft { word: true, extend: false },
		EmojiEdit::MoveLeft { word: true, extend: true },
		EmojiEdit::MoveRight { word: false, extend: false },
		EmojiEdit::MoveRight { word: false, extend: true },
		EmojiEdit::MoveRight { word: true, extend: false },
		EmojiEdit::MoveRight { word: true, extend: true },
		EmojiEdit::MoveHome { extend: false },
		EmojiEdit::MoveHome { extend: true },
		EmojiEdit::MoveEnd { extend: false },
		EmojiEdit::MoveEnd { extend: true },
	];

	pub const fn repeats(self) -> bool {
		!matches!(
			self,
			EmojiEdit::SelectAll | EmojiEdit::Copy | EmojiEdit::Cut | EmojiEdit::Paste | EmojiEdit::MoveHome { .. } | EmojiEdit::MoveEnd { .. }
		)
	}

	const fn pack(self) -> u64 {

		let (Kind, Word, Extend) = match self {
			EmojiEdit::SelectAll => (0u64, false, false),
			EmojiEdit::Copy => (1, false, false),
			EmojiEdit::Cut => (2, false, false),
			EmojiEdit::Paste => (3, false, false),
			EmojiEdit::WordBackspace => (4, false, false),
			EmojiEdit::Delete => (5, false, false),
			EmojiEdit::WordDelete => (6, false, false),
			EmojiEdit::MoveLeft { word: Word, extend: Extend } => (7, Word, Extend),
			EmojiEdit::MoveRight { word: Word, extend: Extend } => (8, Word, Extend),
			EmojiEdit::MoveHome { extend: Extend } => (9, false, Extend),
			EmojiEdit::MoveEnd { extend: Extend } => (10, false, Extend),
		};
		0x63 | (Kind << 32) | ((Word as u64) << 40) | ((Extend as u64) << 41)

	}

	const fn unpack(Bits: u64) -> Option<EmojiEdit> {

		let Word = Bits & (1 << 40) != 0;
		let Extend = Bits & (1 << 41) != 0;
		Some(match ((Bits >> 32) & 0xFF) as u8 {
			0 => EmojiEdit::SelectAll,
			1 => EmojiEdit::Copy,
			2 => EmojiEdit::Cut,
			3 => EmojiEdit::Paste,
			4 => EmojiEdit::WordBackspace,
			5 => EmojiEdit::Delete,
			6 => EmojiEdit::WordDelete,
			7 => EmojiEdit::MoveLeft { word: Word, extend: Extend },
			8 => EmojiEdit::MoveRight { word: Word, extend: Extend },
			9 => EmojiEdit::MoveHome { extend: Extend },
			10 => EmojiEdit::MoveEnd { extend: Extend },
			_ => return None,
		})

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmojiKey {
	Nav(ClipKey),
	BackTab,
	Backspace,
	Edit(EmojiEdit),
	Text { vk: u8, scan: u16, extended: bool, shift: bool, altgr: bool, caps: bool, num: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipKey {
	Up,
	Down,
	Home,
	End,
	PageUp,
	PageDown,
	Enter,
	Esc,
	Delete,
	Left,
	Right,
	Tab,
}

impl ClipKey {
	pub const ALL: [ClipKey; 12] = [
		ClipKey::Up,
		ClipKey::Down,
		ClipKey::Home,
		ClipKey::End,
		ClipKey::PageUp,
		ClipKey::PageDown,
		ClipKey::Enter,
		ClipKey::Esc,
		ClipKey::Delete,
		ClipKey::Left,
		ClipKey::Right,
		ClipKey::Tab,
	];

	pub const fn index(self) -> usize {
		self as usize
	}

	pub const fn vk(self) -> u32 {
		match self {
			ClipKey::Up => 0x26,
			ClipKey::Down => 0x28,
			ClipKey::Home => 0x24,
			ClipKey::End => 0x23,
			ClipKey::PageUp => 0x21,
			ClipKey::PageDown => 0x22,
			ClipKey::Enter => 0x0D,
			ClipKey::Esc => 0x1B,
			ClipKey::Delete => 0x2E,
			ClipKey::Left => 0x25,
			ClipKey::Right => 0x27,
			ClipKey::Tab => 0x09,
		}
	}

	pub fn from_vk(Vk: u32) -> Option<ClipKey> {
		ClipKey::ALL.into_iter().find(|K| K.vk() == Vk)
	}

	pub const fn repeats(self) -> bool {
		!matches!(self, ClipKey::Enter | ClipKey::Esc | ClipKey::Delete | ClipKey::Tab)
	}
}

fn effect_code(e: Effect) -> u32 {
	match e {
		Effect::Open { scope: Scope, backwards: Backwards } => u32::from(Scope == Scope::ThisApp) | (u32::from(Backwards) << 1),
		Effect::Step { backwards: Backwards } => 4 + u32::from(Backwards),
		Effect::Move(Dir::Left) => 6,
		Effect::Move(Dir::Right) => 7,
		Effect::Move(Dir::Up) => 8,
		Effect::Move(Dir::Down) => 9,
		Effect::Choose => 10,
		Effect::Cancel => 11,
		Effect::Close => 12,
	}
}

fn effect_of(Code: u32) -> Option<Effect> {
	Some(match Code {
		0..=3 => Effect::Open { scope: if Code & 1 == 0 { Scope::AllWindows } else { Scope::ThisApp }, backwards: Code & 2 != 0 },
		4 => Effect::Step { backwards: false },
		5 => Effect::Step { backwards: true },
		6 => Effect::Move(Dir::Left),
		7 => Effect::Move(Dir::Right),
		8 => Effect::Move(Dir::Up),
		9 => Effect::Move(Dir::Down),
		10 => Effect::Choose,
		11 => Effect::Cancel,
		12 => Effect::Close,
		_ => return None,
	})
}

impl Posted {
	pub fn encode(self) -> u64 {

		let Code = match self {
			Posted::StartTap => 1u32,
			Posted::Lost => 2u32,
			Posted::WinCombo(Combo::Explorer) => 3u32,
			Posted::WinCombo(Combo::Desktop) => 4u32,
			Posted::WinCombo(Combo::Run) => 17u32,
			Posted::WinCombo(Combo::Snip) => 5u32,
			Posted::WinCombo(Combo::InputPanel(View::Emoji)) => 15u32,
			Posted::WinCombo(Combo::InputPanel(View::Clipboard)) => 16u32,
			Posted::WinCombo(Combo::App(n)) if n >= 9 => 22u32,
			Posted::WinCombo(Combo::App(n)) => 6u32 + u32::from(n),
			Posted::WinCombo(Combo::NextLayout) => 18u32,
			Posted::WinCombo(Combo::Settings) => 19u32,
			Posted::WinCombo(Combo::SystemMenu) => 20u32,
			Posted::WinCombo(Combo::Search) => 21u32,
			Posted::WinCombo(Combo::TaskView) => 23u32,
			Posted::WinCombo(Combo::ControlCentre) => 24u32,
			Posted::WinCombo(Combo::Notifications) => 25u32,
			Posted::ClipKey(K) => 0x40u32 + K.index() as u32,
			Posted::EmojiKey { key: Key, session: Session } => {
				let Tag = u64::from(Session) << 16;
				return Tag | match Key {
					EmojiKey::Nav(K) => u64::from(0x50u32) + K.index() as u64,
					EmojiKey::BackTab => 0x60,
					EmojiKey::Backspace => 0x61,
					EmojiKey::Edit(e) => e.pack(),
					EmojiKey::Text { vk: Vk, scan: Scan, extended: Extended, shift: Shift, altgr: Altgr, caps: Caps, num: Num } => {
						0x62 | (u64::from(Vk) << 32) | (u64::from(Scan) << 40)
							| ((Extended as u64) << 56) | ((Shift as u64) << 57) | ((Altgr as u64) << 58)
							| ((Caps as u64) << 59) | ((Num as u64) << 60)
					}
				};
			}
			Posted::TaskManager => 26u32,
			Posted::Chord { effect: Effect, seq: Seq } => (u32::from(Seq) << 16) | (0x20u32 + effect_code(Effect)),
		};
		u64::from(Code)

	}

	pub fn decode(Bits: u64) -> Option<Posted> {

		let V = Bits as u32;
		let Emoji = |Key| Some(Posted::EmojiKey { key: Key, session: (V >> 16) as u16 });
		match V & 0xFFFF {
			1u32 => Some(Posted::StartTap),
			2u32 => Some(Posted::Lost),
			3u32 => Some(Posted::WinCombo(Combo::Explorer)),
			4u32 => Some(Posted::WinCombo(Combo::Desktop)),
			17u32 => Some(Posted::WinCombo(Combo::Run)),
			18u32 => Some(Posted::WinCombo(Combo::NextLayout)),
			19u32 => Some(Posted::WinCombo(Combo::Settings)),
			20u32 => Some(Posted::WinCombo(Combo::SystemMenu)),
			5u32 => Some(Posted::WinCombo(Combo::Snip)),
			15u32 => Some(Posted::WinCombo(Combo::InputPanel(View::Emoji))),
			16u32 => Some(Posted::WinCombo(Combo::InputPanel(View::Clipboard))),
			21u32 => Some(Posted::WinCombo(Combo::Search)),
			22u32 => Some(Posted::WinCombo(Combo::App(9))),
			23u32 => Some(Posted::WinCombo(Combo::TaskView)),
			24u32 => Some(Posted::WinCombo(Combo::ControlCentre)),
			25u32 => Some(Posted::WinCombo(Combo::Notifications)),
			26u32 => Some(Posted::TaskManager),
			C @ 6u32..=14 => Some(Posted::WinCombo(Combo::App((C - 6u32) as u8))),
			C @ 0x50u32..=0x5B => Emoji(EmojiKey::Nav(ClipKey::ALL[(C - 0x50u32) as usize])),
			0x60 => Emoji(EmojiKey::BackTab),
			0x61 => Emoji(EmojiKey::Backspace),
			0x63 => EmojiEdit::unpack(Bits).and_then(|e| Emoji(EmojiKey::Edit(e))),
			0x62 => Emoji(EmojiKey::Text {
				vk: (Bits >> 32) as u8, scan: (Bits >> 40) as u16, extended: Bits & (1 << 56) != 0,
				shift: Bits & (1 << 57) != 0, altgr: Bits & (1 << 58) != 0,
				caps: Bits & (1 << 59) != 0, num: Bits & (1 << 60) != 0,
			}),
			C @ 0x40u32..=0x4B => Some(Posted::ClipKey(ClipKey::ALL[(C - 0x40u32) as usize])),
			C if C >= 0x20u32 => effect_of(C - 0x20u32).map(|Effect| Posted::Chord { effect: Effect, seq: (V >> 16) as u16 }),
			_ => None,
		}

	}
}

pub const CAPACITY: usize = 64;

const MASK_START: u64 = 1 << 63;

pub struct Queue {
	slots: [AtomicU64; CAPACITY],
	head: AtomicUsize,
	tail: AtomicUsize,
	lost: AtomicBool,
}

impl Queue {
	pub fn new() -> Queue {
		Queue { slots: std::array::from_fn(|_| AtomicU64::new(0)), head: AtomicUsize::new(0), tail: AtomicUsize::new(0), lost: AtomicBool::new(false) }
	}

	pub fn push(&self, P: Posted) -> bool {
		self.push_with_mask(P, false)
	}

	pub(super) fn push_with_mask(&self, P: Posted, Mask: bool) -> bool {

		let Head = self.head.load(Ordering::Relaxed);
		if Head.wrapping_sub(self.tail.load(Ordering::Acquire)) >= CAPACITY {
			self.lost.store(true, Ordering::Release);
			return false;
		}
		self.slots[Head % CAPACITY].store(P.encode() | if Mask { MASK_START } else { 0 }, Ordering::Relaxed);
		self.head.store(Head.wrapping_add(1), Ordering::Release);
		true

	}

	pub fn pop(&self) -> Option<Posted> {
		self.pop_with_mask().map(|(Post, _)| Post)
	}

	pub(super) fn pop_with_mask(&self) -> Option<(Posted, bool)> {

		let Tail = self.tail.load(Ordering::Relaxed);
		if Tail == self.head.load(Ordering::Acquire) {
			return None;
		}
		let V = self.slots[Tail % CAPACITY].swap(0, Ordering::Relaxed);
		self.tail.store(Tail.wrapping_add(1), Ordering::Release);
		Posted::decode(V & !MASK_START).map(|Post| (Post, V & MASK_START != 0))

	}

	pub fn take_lost(&self) -> bool {
		self.lost.swap(false, Ordering::AcqRel)
	}
}

impl Default for Queue {
	fn default() -> Self {
		Queue::new()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn text_and_navigation_share_one_ordered_ring() {

		let Queue = Queue::new();
		let Keys = [EmojiKey::Text { vk: 0xe2, scan: 0x1234, extended: true, shift: false, altgr: true, caps: true, num: false },
			EmojiKey::BackTab, EmojiKey::Backspace, EmojiKey::Edit(EmojiEdit::SelectAll),
			EmojiKey::Edit(EmojiEdit::MoveLeft { word: true, extend: true }), EmojiKey::Nav(ClipKey::Enter)];
		for Key in Keys {
			assert!(Queue.push(Posted::EmojiKey { key: Key, session: 65535 }));
		}
		for Key in Keys {
			assert_eq!(Queue.pop(), Some(Posted::EmojiKey { key: Key, session: 65535 }));
		}
		for Edit in EmojiEdit::ALL {
			let P = Posted::EmojiKey { key: EmojiKey::Edit(Edit), session: 42 };
			assert_eq!(Posted::decode(P.encode()), Some(P), "{Edit:?}");
		}

	}

	#[test]
	fn win_and_a_digit_goes_through_the_queue_as_that_digit() {

		for n in 0..10u8 {
			let P = Posted::WinCombo(Combo::App(n));
			assert_eq!(Posted::decode(P.encode()), Some(P));
		}
		assert!(Posted::WinCombo(Combo::App(8)).encode() < u64::from(0x20u32), "the digits stay below the chords' codes");

	}

	#[test]
	fn every_clip_key_survives_the_trip_and_stays_clear_of_the_chord_codes() {

		for K in ClipKey::ALL {
			let P = Posted::ClipKey(K);
			assert_eq!(Posted::decode(P.encode()), Some(P));
			assert_eq!(ClipKey::from_vk(K.vk()), Some(K));
			let Panel = Posted::EmojiKey { key: EmojiKey::Nav(K), session: 65535 };
			assert_eq!(Posted::decode(Panel.encode()), Some(Panel));
		}
		assert_eq!(ClipKey::from_vk(0x41), None);

	}

	#[test]
	fn the_task_manager_post_survives_the_trip_and_stays_clear_of_the_chord_codes() {

		assert_eq!(Posted::decode(Posted::TaskManager.encode()), Some(Posted::TaskManager));
		assert!(Posted::TaskManager.encode() < u64::from(0x20u32));

	}

	fn every_effect() -> Vec<Effect> {

		let mut V = vec![Effect::Choose, Effect::Cancel, Effect::Close];
		for Scope in [Scope::AllWindows, Scope::ThisApp] {
			for Backwards in [false, true] {
				V.push(Effect::Open { scope: Scope, backwards: Backwards });
			}
		}
		for Backwards in [false, true] {
			V.push(Effect::Step { backwards: Backwards });
		}
		for d in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
			V.push(Effect::Move(d));
		}
		V

	}

	#[test]
	fn every_post_survives_the_trip_through_one_u32() {

		assert_eq!(Posted::decode(Posted::StartTap.encode()), Some(Posted::StartTap));
		assert_eq!(Posted::decode(Posted::Lost.encode()), Some(Posted::Lost));
		assert_eq!(Posted::decode(Posted::WinCombo(Combo::Explorer).encode()), Some(Posted::WinCombo(Combo::Explorer)));
		assert_eq!(Posted::decode(Posted::WinCombo(Combo::Desktop).encode()), Some(Posted::WinCombo(Combo::Desktop)));
		assert_eq!(Posted::decode(Posted::WinCombo(Combo::Run).encode()), Some(Posted::WinCombo(Combo::Run)));
		assert!(Posted::WinCombo(Combo::Run).encode() < u64::from(0x20u32), "Run stays below the chords' codes");
		assert_eq!(Posted::decode(Posted::WinCombo(Combo::Snip).encode()), Some(Posted::WinCombo(Combo::Snip)));
		assert_eq!(Posted::decode(Posted::WinCombo(Combo::NextLayout).encode()), Some(Posted::WinCombo(Combo::NextLayout)));
		assert!(Posted::WinCombo(Combo::NextLayout).encode() < u64::from(0x20u32), "the layout key stays below the chords' codes");
		assert_eq!(Posted::decode(Posted::WinCombo(Combo::Settings).encode()), Some(Posted::WinCombo(Combo::Settings)));
		assert!(Posted::WinCombo(Combo::Settings).encode() < u64::from(0x20u32), "Win+I stays below the chords' codes");
		for view in [View::Emoji, View::Clipboard] {
			let P = Posted::WinCombo(Combo::InputPanel(view));
			assert_eq!(Posted::decode(P.encode()), Some(P));
		}
		for Effect in every_effect() {
			for Seq in [0u16, 1, 2, 40_000, u16::MAX] {
				let P = Posted::Chord { effect: Effect, seq: Seq };
				assert_eq!(Posted::decode(P.encode()), Some(P), "{P:?}");
			}
		}
		assert_eq!(Posted::decode(0), None);
		assert_eq!(Posted::decode(0x3F), None, "a code nothing posts");

	}

	#[test]
	fn posts_come_out_in_the_order_they_went_in_and_the_ring_wraps() {

		let Q = Queue::new();
		assert_eq!(Q.pop(), None);
		for Round in 0..5u16 {
			for I in 0..40u16 {
				Q.push(Posted::Chord { effect: Effect::Step { backwards: false }, seq: Round * 100 + I });
			}
			for I in 0..40u16 {
				assert_eq!(Q.pop(), Some(Posted::Chord { effect: Effect::Step { backwards: false }, seq: Round * 100 + I }));
			}
			assert_eq!(Q.pop(), None);
		}
		assert!(!Q.take_lost());

	}

	#[test]
	fn a_full_ring_drops_the_post_raises_the_flag_and_never_blocks() {

		let Q = Queue::new();
		for _ in 0..CAPACITY {
			Q.push(Posted::StartTap);
		}
		assert!(!Q.take_lost());
		Q.push(Posted::StartTap);
		assert!(Q.take_lost());
		assert!(!Q.take_lost(), "the flag is read once");
		let mut n = 0;
		while Q.pop().is_some() {
			n += 1;
		}
		assert_eq!(n, CAPACITY);
		Q.push(Posted::Lost);
		assert_eq!(Q.pop(), Some(Posted::Lost));

	}

	#[test]
	fn one_writer_thread_and_one_reader_thread_lose_nothing() {

		use std::sync::Arc;
		let Q = Arc::new(Queue::new());
		let W = Q.clone();
		let Total = 5_000u16;
		let Writer = std::thread::spawn(move || {
			let mut Sent = 0u16;
			while Sent < Total {
				W.push(Posted::Chord { effect: Effect::Choose, seq: Sent });
				if W.take_lost() {
					std::thread::yield_now();
					continue;
				}
				Sent += 1;
			}
		});
		let mut Next = 0u16;
		while Next < Total {
			match Q.pop() {
				Some(Posted::Chord { seq: Seq, .. }) => {
					assert_eq!(Seq, Next, "in order, none twice");
					Next += 1;
				}
				Some(_) => unreachable!(),
				None => std::thread::yield_now(),
			}
		}
		Writer.join().unwrap();

	}
}
