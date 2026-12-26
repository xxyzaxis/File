use std::sync::Arc;

use super::machine::{VK_D, VK_E, VK_I, VK_LWIN, VK_X, VK_OEM_PERIOD, VK_R, VK_RWIN, VK_S, VK_SPACE, VK_V, WinMachine, WinOutcome};
use super::mask::MaskSender;
use super::shared::PanelMode;
use super::queue::{ClipKey, EmojiEdit, EmojiKey, Posted};
use super::service::KeyProbe;
use super::shared::{Shared, Tracked};
use crate::switcher::chord::{Chord, Effect, Key};
use crate::switcher::hook::{LLKHF_ALTDOWN, RawKey, VK_LMENU, VK_MENU, VK_RMENU, translate};

#[derive(Clone, Copy, Debug, Default)]
struct Held {
	lwin: bool,
	rwin: bool,
	lalt: bool,
	ralt: bool,
}

impl Held {
	fn tracked(&self) -> Tracked {
		Tracked { win: self.lwin || self.rwin, alt: self.lalt || self.ralt }
	}
}

pub struct KeyLayer {
	shared: Arc<Shared>,
	mask: Arc<dyn MaskSender>,
	win: WinMachine,
	chord: Chord,
	seq: u16,
	given_up: bool,
	held: Held,
	remote_win: [bool; 2],
	remote_keys: [Option<bool>; 5],
	combo_down: [bool; 23],
	combo_masked: bool,
	clip_down: [Option<u16>; ClipKey::ALL.len()],
	clip_once: [bool; ClipKey::ALL.len()],
	text_down: [u16; 256],
	text_once: [bool; 256],
	locks: [bool; 2],
	lock_down: [bool; 2],
	task_manager_down: bool,
	probe: Option<Arc<dyn KeyProbe>>,
}

impl KeyLayer {
	pub fn new(shared: Arc<Shared>, Mask: Arc<dyn MaskSender>, WinLeft: bool, WinRight: bool) -> KeyLayer {
		KeyLayer {
			shared,
			mask: Mask,
			win: WinMachine::seeded(WinLeft, WinRight),
			chord: Chord::new(),
			seq: 0,
			given_up: false,
			held: Held { lwin: WinLeft, rwin: WinRight, ..Held::default() },
			remote_win: [false; 2],
			remote_keys: [None; 5],
			combo_down: [false; 23],
			combo_masked: false,
			clip_down: [None; ClipKey::ALL.len()],
			clip_once: [false; ClipKey::ALL.len()],
			text_down: [0; 256],
			text_once: [false; 256],
			locks: [false; 2],
			lock_down: [false; 2],
			task_manager_down: false,
			probe: None,
		}
	}

	pub fn with_alt_held(mut self, AltLeft: bool, AltRight: bool) -> KeyLayer {

		self.held.lalt = AltLeft;
		self.held.ralt = AltRight;
		self

	}

	pub fn with_probe(mut self, Probe: Arc<dyn KeyProbe>) -> KeyLayer {

		self.probe = Some(Probe);
		self

	}

	pub(super) fn seed_locks(&mut self, Caps: bool, Num: bool) {
		self.locks = [Caps, Num];
	}

	pub fn on_event(&mut self, K: &RawKey) -> bool {

		if matches!(K.vk, 0x14 | 0x90) {
			let I = usize::from(K.vk == 0x90);
			if K.down && !self.lock_down[I] {
				self.locks[I] = !self.locks[I];
			}
			self.lock_down[I] = K.down;
		}
		if self.shared.take_forget_alt() {
			self.held.lalt = false;
			self.held.ralt = false;
		}
		if let Some(R) = self.shared.take_reset()
			&& R.seq == self.seq
		{
			self.chord.closed_elsewhere();
			if R.give_up {
				self.given_up = true;
			}
		}
		let StandDown = self.shared.standing_down();
		let Stale = self.shared.stale();
		let LogOnly = self.shared.log_only();

		if !K.injected() {
			match K.vk {
				VK_LWIN => self.remote_win[0] = false,
				VK_RWIN => self.remote_win[1] = false,
				_ => {}
			}
		} else if K.flags & 0x02u32 == 0 {
			match K.vk {
				VK_LWIN => self.remote_win[0] = K.down,
				VK_RWIN => self.remote_win[1] = K.down,
				VK_E | VK_SPACE | super::machine::VK_TAB => {
					self.win.feed(K.vk, K.down, true, false);
					let (Slot, combo) = match K.vk {
						VK_E => (0, super::machine::Combo::Explorer),
						VK_SPACE => (1, super::machine::Combo::NextLayout),
						_ => (2, super::machine::Combo::TaskView),
					};
					if !K.down {
						return self.remote_keys[Slot].take().unwrap_or(false);
					}
					if let Some(Taken) = self.remote_keys[Slot] {
						return Taken;
					}
					self.remote_keys[Slot] = Some(false);
					if Stale || !self.remote_win.contains(&true)
						|| K.mods.shift() || K.mods.ctrl() || K.flags & LLKHF_ALTDOWN != 0 {
						return false;
					}
					let OwnsCombo = (self.shared.win_on() && self.shared.combos_on())
						|| (K.vk == VK_E && self.shared.win_e_on());
					if !OwnsCombo {
						return false;
					}
					if let Some(Probe) = &self.probe {
						self.remote_win[0] = self.remote_win[0] && Probe.down(VK_LWIN);
						self.remote_win[1] = self.remote_win[1] && Probe.down(VK_RWIN);
					}
					if self.remote_win.contains(&true) {
						self.remote_keys[Slot] = Some(!LogOnly);
						self.send_mask(LogOnly);
						self.shared.post(Posted::WinCombo(combo));
						return !LogOnly;
					}
				}
				VK_OEM_PERIOD | VK_V if self.remote_win.contains(&true) || self.remote_keys[3 + usize::from(K.vk == VK_V)].is_some() => {
					use crate::shellhost::input_panel::View;
					self.win.feed(K.vk, K.down, true, false);
					let (Slot, view, On) = match K.vk {
						VK_V => (4, View::Clipboard, self.shared.history_on()),
						_ => (3, View::Emoji, self.shared.emoji_on()),
					};
					if !K.down {
						return self.remote_keys[Slot].take().unwrap_or(false);
					}
					if let Some(Taken) = self.remote_keys[Slot] {
						return Taken;
					}
					self.remote_keys[Slot] = Some(false);
					let Ours = On && ((self.shared.win_on() && self.shared.combos_on()) || self.shared.panel_available(view));
					if !Ours || StandDown || LogOnly || self.shared.remote_in_front()
						|| K.mods.shift() || K.mods.ctrl() || K.flags & LLKHF_ALTDOWN != 0 {
						return false;
					}
					if let Some(Probe) = &self.probe {
						self.remote_win[0] = self.remote_win[0] && Probe.down(VK_LWIN);
						self.remote_win[1] = self.remote_win[1] && Probe.down(VK_RWIN);
					}
					if !self.remote_win.contains(&true) || !self.shared.try_post_with_mask(Posted::WinCombo(super::machine::Combo::InputPanel(view)), true) {
						return false;
					}
					self.remote_keys[Slot] = Some(true);
					return true;
				}
				_ => {}
			}
		}

		if let Some(Slot) = combo_slot(K.vk)
			&& self.combo_down[Slot]
		{
			if !K.injected() {
				if !K.down {
					self.combo_down[Slot] = false;
					self.win.feed(K.vk, false, false, false);
				}
				return !LogOnly;
			}
		}

		let mut Taken = false;
		let WinKey = self.shared.win_on();
		if K.late {
			self.win.observe_unseen(K.vk, K.down, K.injected());
			if !self.win.any_down() {
				self.combo_masked = false;
			}
		} else if (WinKey || self.shared.win_e_on() || self.shared.emoji_on() || self.shared.history_on()) && !Stale && !self.shared.remote_in_front() {
			let ShellCombos = WinKey && self.shared.combos_on();
			use crate::shellhost::input_panel::View;
			let OwnPanel = match K.vk {
				VK_OEM_PERIOD => self.shared.emoji_on() && (ShellCombos || self.shared.panel_available(View::Emoji)),
				VK_V => self.shared.history_on() && (ShellCombos || self.shared.panel_available(View::Clipboard)),
				_ => false,
			};
			let PanelKey = if OwnPanel { !StandDown } else { ShellCombos };
			let Left = |c: super::machine::Combo| match c {
				super::machine::Combo::Snip => self.shared.snip_left(),
				super::machine::Combo::InputPanel(View::Clipboard) => !OwnPanel && self.shared.win_v_left(),
				_ => false,
			};
			if K.down && !K.injected() && combo_slot(K.vk).is_some() && (PanelKey || !matches!(K.vk, VK_OEM_PERIOD | VK_V | VK_SPACE | super::machine::VK_TAB)) &&
				self.win.any_down() && let Some(P) = &self.probe && !P.down(VK_LWIN) && !P.down(VK_RWIN) {
				self.win.forget_held();
				self.held.lwin = false;
				self.held.rwin = false;
				self.shared.set_believed(self.held.tracked());
			}
			let Alt = K.flags & LLKHF_ALTDOWN != 0;
			let ModifierHeld = K.mods.shift() || K.mods.ctrl() || Alt;
			let ShiftOnly = K.mods.shift() && !K.mods.ctrl() && !Alt;
			match self.win.feed_ex(K.vk, K.down, K.injected(), ModifierHeld, ShiftOnly, PanelKey) {
				WinOutcome::Tap if WinKey => {
					self.send_mask(LogOnly);
					self.shared.post(Posted::StartTap);
				}
				WinOutcome::Combo(c) if Left(c) => {}
				WinOutcome::Combo(c)
					if OwnPanel
						|| (ShellCombos
							&& !matches!(c, super::machine::Combo::Search | super::machine::Combo::ControlCentre | super::machine::Combo::Notifications)
)
						|| (c == super::machine::Combo::Explorer && self.shared.win_e_on())
						|| (matches!(c, super::machine::Combo::App(_)) && WinKey && self.shared.digits_on())
						|| (c == super::machine::Combo::Search && WinKey && self.shared.search_on())
						|| (WinKey && self.shared.panel_on(c)) =>
				{
					let Panel = matches!(c, super::machine::Combo::InputPanel(_));
					if Panel && !self.shared.try_post_with_mask(Posted::WinCombo(c), !self.combo_masked) {
						self.shared.revoke_emoji(self.shared.emoji_session());
						return false;
					}
					if !self.combo_masked {
						self.combo_masked = true;
						if !Panel { self.send_mask(LogOnly); }
					}
					if let Some(Slot) = combo_slot(K.vk) {
						self.combo_down[Slot] = true;
					}
					if !Panel {
						self.shared.post(Posted::WinCombo(c));
					}
					Taken = true;
				}
				_ => {}
			}
			if !self.win.any_down() {
				self.combo_masked = false;
			}
		} else {
			self.win.observe_unseen(K.vk, K.down, K.injected());
			if !self.win.any_down() {
				self.combo_masked = false;
			}
		}
		if Taken {
			return !LogOnly;
		}

		if K.down && !K.late && !K.injected() && self.win.any_down() && matches!(K.vk, VK_OEM_PERIOD | VK_V) {
			let Session = self.shared.emoji_session();
			if Session != 0 {
				self.shared.revoke_emoji(Session);
			}
		}

		if let Some(Taken) = self.clip_step(K, Stale, LogOnly) {
			return Taken;
		}

		if let Some(Taken) = self.task_manager_step(K, StandDown, LogOnly) {
			return Taken;
		}

		let Swallow = self.chord_step(K, StandDown, LogOnly);
		let Swallow = Swallow && !LogOnly;
		self.note(K, Swallow);
		self.shared.set_chord_held(self.chord.is_open_held());
		Swallow

	}

	fn clip_step(&mut self, K: &RawKey, Stale: bool, LogOnly: bool) -> Option<bool> {

		if K.injected() {
			return None;
		}
		let key = ClipKey::from_vk(K.vk);
		let (Session, Mode) = self.shared.panel_route();
		let NoAlt = K.flags & LLKHF_ALTDOWN == 0 && !self.held.lalt && !self.held.ralt;
		let SearchEdit = if Mode == PanelMode::Search {
			search_text_edit(K.vk, K.mods.ctrl(), K.mods.shift(), NoAlt)
		} else {
			None
		};
		if matches!(K.vk, 0x08 | 0x20 | 0x30..=0x39 | 0x41..=0x5a | 0x60..=0x6f | 0xba..=0xc2 | 0xdb..=0xdf | 0xe2)
			|| (K.vk == 0x2d && (self.text_down[0x2d] != 0 || SearchEdit.is_some()))
		{
			let Slot = &mut self.text_down[K.vk as usize];
			let Once = &mut self.text_once[K.vk as usize];
			let Held = *Slot;
			if Held != 0 && !K.down {
				*Slot = 0;
				*Once = false;
				return Some(!LogOnly);
			}
			if Held != 0 && *Once {
				return Some(!LogOnly);
			}
			let Altgr = self.held.ralt && !self.held.lalt && K.mods.ctrl();
			let Plain = !K.mods.ctrl() && NoAlt;
			if Session != 0 && Mode == PanelMode::Search && !LogOnly && !Stale && !K.late && K.down && !self.shared.standing_down()
				&& !self.win.any_down() && (Held == 0 || Held == Session)
			{
				if let Some(Edit) = SearchEdit {
					if self.shared.try_post(Posted::EmojiKey { key: EmojiKey::Edit(Edit), session: Session }) {
						*Slot = Session;
						*Once = !Edit.repeats();
						return Some(true);
					}
					return Some(Held != 0);
				}
				if K.vk != 0x2d && (Plain || (Altgr && K.vk != 0x08)) {
					let key = if K.vk == 0x08 {
						EmojiKey::Backspace
					} else {
						EmojiKey::Text { vk: K.vk as u8, scan: K.scan as u16, extended: K.flags & 1 != 0,
							shift: K.mods.shift(), altgr: Altgr, caps: self.locks[0], num: self.locks[1] }
					};
					if self.shared.try_post(Posted::EmojiKey { key, session: Session }) {
						*Slot = Session;
						return Some(true);
					}
					return Some(Held != 0);
				}
			}
			if Held != 0 {
				return Some(!LogOnly);
			}
		}
		if Session != 0 && K.down && !K.late && matches!(K.vk, 0x15..=0x1a | 0x1c..=0x1f | 0xe5) {
			self.shared.revoke_emoji(Session);
			return None;
		}
		let Clean = !Stale && !K.late && NoAlt && !self.win.any_down();
		let Plain = Clean && !K.mods.ctrl();
		if let Some(key) = key && let Some(Held) = self.clip_down[key.index()] {
			if !K.down {
				self.clip_down[key.index()] = None;
				self.clip_once[key.index()] = false;
			} else if !self.clip_once[key.index()] && Held == Session && Clean {
				if Session != 0 && !self.shared.standing_down() {
					if Mode == PanelMode::Search && let Some(Edit) = search_nav_edit(key, K.mods.ctrl(), K.mods.shift()) {
						if Edit.repeats() {
							self.shared.post(Posted::EmojiKey { key: EmojiKey::Edit(Edit), session: Session });
						}
					} else if !K.mods.ctrl() && !K.mods.shift() && key.repeats() {
						self.shared.post(Posted::EmojiKey { key: EmojiKey::Nav(key), session: Session });
					}
				} else if Session == 0 && Plain && !K.mods.shift() && key.repeats() && self.shared.clip_open() {
					self.shared.post(Posted::ClipKey(key));
				}
			}
			return Some(!LogOnly);
		}
		if Session != 0 && Mode == PanelMode::Search && Clean && K.down && !self.shared.standing_down()
			&& let Some(key) = key && let Some(Edit) = search_nav_edit(key, K.mods.ctrl(), K.mods.shift())
		{
			if !self.shared.try_post(Posted::EmojiKey { key: EmojiKey::Edit(Edit), session: Session }) {
				return None;
			}
			self.clip_down[key.index()] = Some(Session);
			self.clip_once[key.index()] = !Edit.repeats();
			return Some(!LogOnly);
		}
		if !Plain || !K.down {
			return None;
		}
		let Emoji = Session != 0;
		if (Emoji && self.shared.standing_down()) || (!Emoji && !self.shared.clip_open()) {
			return None;
		}
		let Post = |key| if Emoji {
			let key = if key == ClipKey::Tab && K.mods.shift() { EmojiKey::BackTab } else { EmojiKey::Nav(key) };
			Posted::EmojiKey { key, session: Session }
		} else { Posted::ClipKey(key) };
		let Some(key) = key.filter(|key| match key {
			ClipKey::Left | ClipKey::Right | ClipKey::Tab => Emoji,
			ClipKey::Delete => !Emoji || Mode == PanelMode::Clipboard,
			_ => true,
		}) else {
			if !matches!(K.vk, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91 | 0xA0..=0xA5) {
				if Emoji {
					self.shared.revoke_emoji(Session);
				} else {
					self.shared.post(Post(ClipKey::Esc));
				}
			}
			return None;
		};
		if K.mods.shift() && key != ClipKey::Tab || !self.shared.try_post(Post(key)) {
			return None;
		}
		self.clip_down[key.index()] = Some(Session);
		Some(!LogOnly)

	}

	fn task_manager_step(&mut self, K: &RawKey, StandDown: bool, LogOnly: bool) -> Option<bool> {

		if K.vk != 0x1Bu32 {
			return None;
		}
		if !K.down {
			if self.task_manager_down && !K.injected() {
				self.task_manager_down = false;
				return Some(!LogOnly);
			}
			return None;
		}
		if K.injected() || K.late {
			return None;
		}
		if self.task_manager_down {
			return Some(!LogOnly);
		}
		let Alt = K.flags & LLKHF_ALTDOWN != 0;
		if StandDown || !self.shared.task_manager_on() || !K.mods.ctrl() || !K.mods.shift() || Alt || self.win.any_down() {
			return None;
		}
		self.task_manager_down = true;
		self.shared.post(Posted::TaskManager);
		Some(!LogOnly)

	}

	fn chord_step(&mut self, K: &RawKey, StandDown: bool, LogOnly: bool) -> bool {

		let mut Input = translate(K.vk, K.scan, K.flags, K.down, K.mods);
		if K.down && Input.key == Key::Grave && !self.chord.is_open() && self.shared.grave_left() {
			Input.key = Key::Other;
		}
		if !K.down {
			let R = self.chord.feed(Input);
			if Input.key == Key::Alt && !Input.injected {
				self.given_up = false;
			}
			if R.mask_alt {
				self.send_mask(LogOnly);
			}
			if let Some(e) = R.effect {
				self.post_effect(e);
			}
			return R.swallow;
		}
		if !self.chord.is_open()
			&& !self.held.lalt
			&& !self.held.ralt
			&& Input.key == Key::Tab
			&& K.flags & LLKHF_ALTDOWN != 0
			&& !Input.injected
		{
			self.given_up = true;
			return false;
		}
		if self.shared.alt_on() && !StandDown && !self.given_up {
			let R = self.chord.feed(Input);
			if let Some(e) = R.effect {
				if matches!(e, Effect::Open { .. }) {
					self.seq = self.shared.next_seq();
				}
				self.post_effect(e);
			}
			return R.swallow;
		}
		if StandDown && !self.shared.stale() && Input.key == Key::Tab && K.flags & LLKHF_ALTDOWN != 0 && !Input.injected {
			self.given_up = true;
		}
		if self.chord.is_open() {
			self.chord.closed_elsewhere();
			self.shared.post(Posted::Lost);
		}
		false

	}

	fn post_effect(&self, Effect: Effect) {
		self.shared.post(Posted::Chord { effect: Effect, seq: self.seq });
	}

	fn send_mask(&self, LogOnly: bool) {
		if !LogOnly && !self.mask.send() {
			self.shared.note_mask_failed();
		}
	}

	fn note(&mut self, K: &RawKey, Swallowed: bool) {

		if Swallowed {
			return;
		}
		let Slot = match K.vk {
			VK_LWIN => &mut self.held.lwin,
			VK_RWIN => &mut self.held.rwin,
			VK_LMENU | VK_MENU => &mut self.held.lalt,
			VK_RMENU => &mut self.held.ralt,
			_ => return,
		};
		if *Slot != K.down {
			*Slot = K.down;
			self.shared.set_believed(self.held.tracked());
		}

	}
}

fn combo_slot(Vk: u32) -> Option<usize> {
	match Vk {
		VK_E => Some(0),
		VK_D => Some(1),
		VK_S => Some(2),
		0x31..=0x39 => Some(3 + (Vk - 0x31) as usize),
		0x30 => Some(19),
		VK_OEM_PERIOD => Some(12),
		VK_V => Some(13),
		VK_R => Some(14),
		VK_SPACE => Some(15),
		VK_I => Some(16),
		VK_X => Some(17),
		super::machine::VK_Q => Some(18),
		super::machine::VK_TAB => Some(20),
		super::machine::VK_A => Some(21),
		super::machine::VK_N => Some(22),
		_ => None,
	}
}

fn search_text_edit(Vk: u32, Ctrl: bool, Shift: bool, NoAlt: bool) -> Option<EmojiEdit> {

	if !NoAlt {
		return None;
	}
	match (Vk, Ctrl, Shift) {
		(0x08, true, false) => Some(EmojiEdit::WordBackspace),
		(0x41, true, false) => Some(EmojiEdit::SelectAll),
		(0x43, true, false) | (0x2D, true, false) => Some(EmojiEdit::Copy),
		(0x56, true, _) | (0x2D, false, true) => Some(EmojiEdit::Paste),
		(0x58, true, false) => Some(EmojiEdit::Cut),
		_ => None,
	}

}

fn search_nav_edit(key: ClipKey, Ctrl: bool, Shift: bool) -> Option<EmojiEdit> {
	match key {
		ClipKey::Left if Ctrl || Shift => Some(EmojiEdit::MoveLeft { word: Ctrl, extend: Shift }),
		ClipKey::Right if Ctrl || Shift => Some(EmojiEdit::MoveRight { word: Ctrl, extend: Shift }),
		ClipKey::Home if Ctrl || Shift => Some(EmojiEdit::MoveHome { extend: Shift }),
		ClipKey::End if Ctrl || Shift => Some(EmojiEdit::MoveEnd { extend: Shift }),
		ClipKey::Delete => match (Ctrl, Shift) {
			(false, false) => Some(EmojiEdit::Delete),
			(true, false) => Some(EmojiEdit::WordDelete),
			(false, true) => Some(EmojiEdit::Cut),
			(true, true) => None,
		},
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::switcher::chord::Scope;
	use crate::switcher::hook::{FakeFeed, KeyFeed, LLKHF_INJECTED, VK_LCONTROL, VK_LSHIFT, VK_TAB};
	use crate::winkey::fakes::FakeMask;
	use crate::winkey::shared::{Clock, STALE_AFTER_MS};

	const ALT_DOWN: u32 = LLKHF_ALTDOWN;

	struct Rig {
		feed: FakeFeed,
		shared: Arc<Shared>,
		clock: Arc<Clock>,
		mask: Arc<FakeMask>,
	}

	fn rig_with(Win: bool, Alt: bool, LogOnly: bool) -> Rig {
		rig_probing(Win, Alt, LogOnly, None)
	}

	fn rig_probing(Win: bool, Alt: bool, LogOnly: bool, Probe: Option<Arc<crate::winkey::fakes::FakeProbe>>) -> Rig {

		let clock = Arc::new(Clock::manual());
		clock.set(10_000);
		let shared = Arc::new(Shared::new(clock.clone(), LogOnly));
		shared.set_wanted(Win, Alt);
		shared.beat(false);
		let Mask = Arc::new(FakeMask::default());
		let mut Layer = KeyLayer::new(shared.clone(), Mask.clone(), false, false);
		if let Some(P) = Probe {
			Layer = Layer.with_probe(P);
		}
		let mut Feed = FakeFeed::default();
		Feed.start_raw(Box::new(move |K| Layer.on_event(K))).unwrap();
		Rig { feed: Feed, shared, clock, mask: Mask }

	}

	fn rig() -> Rig {
		rig_with(true, true, false)
	}

	impl Rig {
		fn key(&mut self, Vk: u32, Scan: u32, Down: bool, Alt: bool) -> bool {
			self.feed.push_raw(Vk, Scan, if Alt { ALT_DOWN } else { 0 }, Down)
		}
		fn win_down(&mut self, Vk: u32) -> bool {
			self.feed.push_raw(Vk, 0x5B, 0, true)
		}
		fn win_up(&mut self, Vk: u32) -> bool {
			self.feed.push_raw(Vk, 0x5B, 0, false)
		}
		fn alt_down(&mut self) -> bool {
			self.feed.push_raw(VK_LMENU, 0x38u32, ALT_DOWN, true)
		}
		fn alt_up(&mut self) -> bool {
			self.feed.push_raw(VK_LMENU, 0x38u32, 0, false)
		}
		fn tab_down(&mut self) -> bool {
			self.key(VK_TAB, 0x0Fu32, true, true)
		}
		fn tab_up(&mut self) -> bool {
			self.key(VK_TAB, 0x0Fu32, false, true)
		}
		fn posted(&self) -> Vec<Posted> {
			std::iter::from_fn(|| self.shared.dispatch(self.mask.as_ref())).collect()
		}
	}

	#[test]
	fn a_clean_tap_of_the_windows_key_sends_the_mask_once_posts_one_start_toggle_and_lets_both_events_pass() {

		let mut R = rig();
		assert!(!R.win_down(VK_LWIN), "the press is never swallowed");
		assert_eq!(R.mask.sent(), 0, "nothing is sent on the press");
		assert!(!R.win_up(VK_LWIN), "the release passes");
		assert_eq!(R.mask.sent(), 1, "the mask went in during the release's callback, before the release was let through");
		assert_eq!(R.posted(), vec![Posted::StartTap]);

	}

	#[test]
	fn a_tap_told_late_is_not_acted_on_and_the_next_tap_still_is() {

		let mut R = rig();
		R.feed.push_raw_late(VK_LWIN, 0x5B, 0, true);
		R.feed.push_raw_late(VK_LWIN, 0x5B, 0, false);
		assert_eq!(R.mask.sent(), 0, "a mask after the release has passed would be too late");
		assert_eq!(R.posted(), vec![]);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::StartTap]);
		assert_eq!(R.mask.sent(), 1);

	}

	#[test]
	fn the_right_windows_key_taps_too() {

		let mut R = rig();
		R.win_down(VK_RWIN);
		R.win_up(VK_RWIN);
		assert_eq!(R.posted(), vec![Posted::StartTap]);
		assert_eq!(R.mask.sent(), 1);

	}

	#[test]
	fn win_plus_anything_is_never_touched_nothing_swallowed_nothing_sent_nothing_posted() {

		let mut R = rig();
		for Letter in [0x41u32, 0x45 , 0x44 , 0x4C , 0x09 , 0x31 ] {
			assert!(!R.win_down(VK_LWIN));
			assert!(!R.feed.push_raw(Letter, 0x1E, 0, true), "the chord's key passes");
			assert!(!R.feed.push_raw(Letter, 0x1E, 0, false));
			assert!(!R.win_up(VK_LWIN));
		}
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn win_with_shift_or_ctrl_held_is_not_a_tap() {

		let mut R = rig();
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, true);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, false);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, true);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn a_held_key_with_auto_repeat_released_is_one_tap_and_a_double_tap_is_two() {

		let mut R = rig();
		R.win_down(VK_LWIN);
		R.win_down(VK_LWIN);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::StartTap, Posted::StartTap]);
		assert_eq!(R.mask.sent(), 2);

	}

	#[test]
	fn a_windows_key_that_was_already_down_when_the_hook_came_up_does_not_tap_on_its_release() {

		let clock = Arc::new(Clock::manual());
		clock.set(1);
		let shared = Arc::new(Shared::new(clock, false));
		shared.set_wanted(true, true);
		shared.beat(false);
		let Mask = Arc::new(FakeMask::default());
		let mut Layer = KeyLayer::new(shared.clone(), Mask.clone(), true, false);
		let mut Feed = FakeFeed::default();
		Feed.start_raw(Box::new(move |K| Layer.on_event(K))).unwrap();
		assert!(!Feed.push_raw(VK_LWIN, 0x5B, 0, false));
		assert_eq!(Mask.sent(), 0);
		assert!(shared.pop().is_none());

	}

	#[test]
	fn injected_windows_key_events_are_ignored_the_docks_own_start_button_goes_to_windows() {

		let mut R = rig();
		assert!(!R.feed.push_raw(VK_LWIN, 0x5B, LLKHF_INJECTED, true));
		assert!(!R.feed.push_raw(VK_LWIN, 0x5B, LLKHF_INJECTED, false));
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn with_the_windows_key_setting_off_a_tap_passes_untouched() {

		let mut R = rig_with(false, true, false);
		R.win_down(VK_LWIN);
		assert!(!R.win_up(VK_LWIN));
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn the_windows_key_setting_switched_on_in_the_middle_of_a_hold_does_not_tap_on_that_release() {

		let mut R = rig_with(false, false, false);
		R.win_down(VK_LWIN);
		R.shared.set_wanted(true, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![], "its press was not seen with the setting on");

	}

	#[test]
	fn alt_tab_swallows_the_tab_and_its_release_posts_the_opening_and_masks_the_alt_release() {

		let mut R = rig();
		assert!(!R.alt_down(), "Alt itself is never swallowed");
		assert!(R.tab_down(), "the Tab is swallowed");
		assert!(R.tab_up(), "and its release is");
		assert!(!R.alt_up(), "the Alt release passes");
		assert_eq!(R.mask.sent(), 1, "a lone Alt release would light up the menu bar of the program in front");
		assert_eq!(
			R.posted(),
			vec![
				Posted::Chord { effect: Effect::Open { scope: Scope::AllWindows, backwards: false }, seq: 1 },
				Posted::Chord { effect: Effect::Choose, seq: 1 },
			]
		);

	}

	#[test]
	fn tab_shift_tab_the_key_above_tab_the_arrows_enter_and_escape_drive_the_switcher() {

		let mut R = rig();
		R.alt_down();
		assert!(R.tab_down());
		assert!(R.tab_up());
		assert!(R.tab_down(), "Tab again steps");
		R.tab_up();
		R.feed.push_raw(VK_LSHIFT, 0x2A, ALT_DOWN, true);
		assert!(R.key(VK_TAB, 0x0Fu32, true, true), "Shift+Tab steps back");
		R.key(VK_TAB, 0x0Fu32, false, true);
		R.feed.push_raw(VK_LSHIFT, 0x2A, ALT_DOWN, false);
		assert!(R.key(0xC0u32, 0x29u32, true, true), "the key above Tab steps within the app");
		R.key(0xC0u32, 0x29u32, false, true);
		assert!(R.key(0x25u32, 0x4B, true, true), "an arrow moves");
		R.key(0x25u32, 0x4B, false, true);
		assert!(R.key(0x1Bu32, 0x01, true, true), "Escape cancels");
		R.key(0x1Bu32, 0x01, false, true);
		let Effects: Vec<Effect> = R
			.posted()
			.into_iter()
			.filter_map(|P| match P {
				Posted::Chord { effect: Effect, .. } => Some(Effect),
				_ => None,
			})
			.collect();
		assert_eq!(
			Effects,
			vec![
				Effect::Open { scope: Scope::AllWindows, backwards: false },
				Effect::Step { backwards: false },
				Effect::Step { backwards: true },
				Effect::Step { backwards: false },
				Effect::Move(crate::switcher::chord::Dir::Left),
				Effect::Cancel,
			]
		);

	}

	#[test]
	fn alt_and_the_windows_keys_are_never_swallowed_in_any_state_of_the_chord() {

		let mut R = rig();
		for _ in 0..2 {
			assert!(!R.alt_down());
			assert!(R.tab_down());
			assert!(!R.alt_down(), "Alt auto-repeat");
			assert!(!R.win_down(VK_LWIN));
			assert!(!R.win_up(VK_LWIN));
			assert!(!R.feed.push_raw(VK_RMENU, 0x38u32, ALT_DOWN, true));
			assert!(!R.feed.push_raw(VK_RMENU, 0x38u32, 0, false));
			R.tab_up();
			assert!(!R.alt_up());
		}

	}

	#[test]
	fn a_key_that_passed_down_has_its_release_passed_not_swallowed() {

		let mut R = rig();
		assert!(!R.key(VK_TAB, 0x0Fu32, true, false));
		R.alt_down();
		assert!(!R.key(VK_TAB, 0x0Fu32, false, true), "the Tab went down before Alt: its release is not ours");
		assert!(!R.key(0x25u32, 0x4B, true, false));
		assert!(!R.key(0x25u32, 0x4B, false, false));
		R.alt_up();

	}

	#[test]
	fn a_key_that_was_swallowed_down_has_its_release_swallowed_even_after_the_layer_stood_down() {

		let mut R = rig();
		R.alt_down();
		assert!(R.tab_down());
		R.clock.set(10_000 + STALE_AFTER_MS + 500);
		assert!(R.tab_up(), "the press never reached the program, so its release must not either");
		assert!(!R.alt_up());

	}

	#[test]
	fn a_press_while_the_layer_stands_down_passes_and_its_release_passes_after_the_layer_comes_back() {

		let mut R = rig();
		R.alt_down();
		R.tab_down();
		R.tab_up();
		R.clock.set(10_000 + STALE_AFTER_MS + 500);
		assert!(!R.key(0x25u32, 0x4B, true, true), "the chord was open: the arrow passes now");
		R.shared.beat(false);
		assert!(!R.key(0x25u32, 0x4B, false, true), "the press passed, so the release passes");
		R.alt_up();

	}

	#[test]
	fn stale_heartbeat_fails_open_every_key_passes_and_nothing_is_swallowed_sent_or_posted() {

		let mut R = rig();
		R.clock.set(10_000 + STALE_AFTER_MS + 1);
		R.alt_down();
		assert!(!R.tab_down(), "Alt+Tab goes to Windows");
		assert!(!R.key(0xC0u32, 0x29u32, true, true));
		R.tab_up();
		R.alt_up();
		R.win_down(VK_LWIN);
		assert!(!R.win_up(VK_LWIN), "Windows' own Start opens");
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn a_heartbeat_that_was_never_stamped_passes_every_key() {

		let clock = Arc::new(Clock::manual());
		let shared = Arc::new(Shared::new(clock, false));
		shared.set_wanted(true, true);
		let Mask = Arc::new(FakeMask::default());
		let mut Layer = KeyLayer::new(shared.clone(), Mask.clone(), false, false);
		let mut Feed = FakeFeed::default();
		Feed.start_raw(Box::new(move |K| Layer.on_event(K))).unwrap();
		Feed.push_raw(VK_LMENU, 0x38u32, ALT_DOWN, true);
		assert!(!Feed.push_raw(VK_TAB, 0x0Fu32, ALT_DOWN, true));
		Feed.push_raw(VK_LWIN, 0x5B, 0, true);
		Feed.push_raw(VK_LWIN, 0x5B, 0, false);
		assert_eq!(Mask.sent(), 0);
		assert!(shared.pop().is_none());

	}

	#[test]
	fn the_layer_comes_back_when_the_heartbeat_does() {

		let mut R = rig();
		R.clock.set(10_000 + STALE_AFTER_MS + 1);
		R.alt_down();
		assert!(!R.tab_down());
		R.tab_up();
		R.shared.beat(false);
		assert!(R.tab_down(), "Alt+Tab is ours again");

	}

	#[test]
	fn a_full_screen_program_in_front_stands_the_switcher_down_but_the_windows_key_stays_ours() {

		let mut R = rig();
		R.shared.beat(true);
		R.alt_down();
		assert!(!R.tab_down());
		R.tab_up();
		R.alt_up();
		assert_eq!(R.posted(), vec![], "the switcher was not asked for");
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.mask.sent(), 1);
		assert_eq!(R.posted(), vec![Posted::StartTap]);
		R.shared.beat(false);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::StartTap]);
		R.alt_down();
		assert!(R.tab_down(), "the switcher is back when the program leaves");

	}

	#[test]
	fn a_remote_desktop_client_in_front_keeps_alt_tab_and_the_windows_key_for_the_remote_pc() {

		let mut R = rig();
		R.shared.set_remote(true);
		R.alt_down();
		assert!(!R.tab_down(), "Alt+Tab passes to the remote client");
		R.tab_up();
		R.alt_up();
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![], "neither our switcher nor our Start was asked for");
		assert_eq!(R.mask.sent(), 0, "the Windows key was not masked, the client gets a plain tap");
		R.shared.set_remote(false);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::StartTap]);
		R.alt_down();
		assert!(R.tab_down());

	}

	#[test]
	fn a_chord_that_began_while_the_switcher_stood_down_stays_windows_own_until_alt_is_released() {

		let mut R = rig();
		R.shared.beat(true);
		R.alt_down();
		assert!(!R.tab_down(), "a full-screen program in front: Windows' switcher answers");
		R.tab_up();
		R.shared.beat(false);
		assert!(!R.tab_down(), "the same hold: the second Tab is Windows' too");
		R.tab_up();
		assert!(!R.tab_down());
		R.tab_up();
		R.alt_up();
		assert_eq!(R.posted(), vec![], "our switcher was never asked for");
		R.alt_down();
		assert!(R.tab_down());

	}

	#[test]
	fn log_only_decides_and_posts_but_swallows_nothing_and_sends_nothing() {

		let mut R = rig_with(true, true, true);
		R.win_down(VK_LWIN);
		assert!(!R.win_up(VK_LWIN));
		R.alt_down();
		assert!(!R.tab_down(), "log-only: the Tab reaches Windows");
		assert!(!R.tab_up());
		assert!(!R.alt_up());
		assert_eq!(R.mask.sent(), 0, "no mask key in log-only mode");
		let P = R.posted();
		assert_eq!(P[0], Posted::StartTap, "the decision is posted, so that it can be logged");
		assert!(matches!(P[1], Posted::Chord { effect: Effect::Open { .. }, .. }));

	}

	#[test]
	fn when_the_switcher_could_not_be_opened_the_chord_is_given_up_at_once() {

		let mut R = rig();
		R.alt_down();
		assert!(R.tab_down());
		let Seq = match R.posted()[0] {
			Posted::Chord { seq: Seq, .. } => Seq,
			Other => panic!("{Other:?}"),
		};
		R.shared.give_up(Seq);
		assert!(R.tab_up(), "the press was swallowed: its release is too");
		assert!(!R.tab_down(), "and from now on the Tab goes to Windows");
		assert!(!R.key(0xC0u32, 0x29u32, true, true));
		R.tab_up();
		assert!(!R.alt_up());
		assert_eq!(R.mask.sent(), 1, "the Tab that was swallowed still needs the Alt release masked");
		assert_eq!(R.posted(), vec![], "nothing more is posted");
		R.alt_down();
		assert!(R.tab_down());

	}

	#[test]
	fn alt_tab_started_behind_uipi_gives_the_hold_to_windows_until_alt_is_released() {

		let mut R = rig();
		assert!(!R.tab_down(), "second Tab passes to Windows' switcher");
		assert!(!R.tab_up());
		assert!(!R.tab_down(), "further Tabs in the same hold also pass");
		assert!(!R.tab_up());
		assert_eq!(R.posted(), vec![], "our switcher is never opened");
		assert_eq!(R.mask.sent(), 0);
		assert!(!R.alt_up());
		R.alt_down();
		assert!(R.tab_down());
		assert!(matches!(R.posted().as_slice(), [Posted::Chord { effect: Effect::Open { .. }, .. }]));

	}

	#[test]
	fn a_switcher_that_closes_by_itself_ends_the_chord_and_the_next_tab_opens_a_new_one() {

		let mut R = rig();
		R.alt_down();
		R.tab_down();
		R.tab_up();
		let Seq = match R.posted()[0] {
			Posted::Chord { seq: Seq, .. } => Seq,
			Other => panic!("{Other:?}"),
		};
		R.shared.chord_closed(Seq);
		assert!(R.tab_down(), "still Alt+Tab, and it is a new opening");
		let P = R.posted();
		assert!(matches!(P[0], Posted::Chord { effect: Effect::Open { .. }, seq: 2 }), "{P:?}");

	}

	#[test]
	fn a_late_close_of_an_older_opening_does_not_end_the_newer_one() {

		let mut R = rig();
		R.alt_down();
		R.tab_down();
		R.tab_up();
		R.key(0x1Bu32, 0x01, true, true);
		R.key(0x1Bu32, 0x01, false, true);
		R.tab_down();
		R.tab_up();
		R.shared.chord_closed(1);
		assert!(R.key(0x25u32, 0x4B, true, true), "the second opening is still ours: the arrow moves in it");

	}

	#[test]
	fn switching_the_setting_off_in_the_middle_of_a_chord_closes_it_tells_the_interface_and_passes_new_keys() {

		let mut R = rig();
		R.alt_down();
		R.tab_down();
		R.tab_up();
		let _ = R.posted();
		R.shared.set_wanted(true, false);
		assert!(!R.key(0x25u32, 0x4B, true, true));
		assert_eq!(R.posted(), vec![Posted::Lost]);
		assert!(!R.alt_up());
		assert_eq!(R.mask.sent(), 1, "the Tab that was swallowed still needs the mask");

	}

	#[test]
	fn altgr_and_ctrl_alt_tab_are_not_the_chord() {

		let mut R = rig();
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, true);
		R.feed.push_raw(VK_RMENU, 0x38u32, ALT_DOWN, true);
		assert!(!R.key(0xC0u32, 0x29u32, true, true), "AltGr + the key above Tab types its character");
		assert!(!R.key(VK_TAB, 0x0Fu32, true, true), "Ctrl+Alt+Tab is Windows' own");
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn injected_alt_tab_is_ignored() {

		let mut R = rig();
		assert!(!R.feed.push_raw(VK_TAB, 0x0Fu32, ALT_DOWN | LLKHF_INJECTED, true));
		assert_eq!(R.posted(), vec![]);
		assert_eq!(R.mask.sent(), 0);

	}

	#[test]
	fn a_plain_alt_press_and_release_is_left_alone() {

		let mut R = rig();
		R.alt_down();
		assert!(!R.alt_up());
		assert_eq!(R.mask.sent(), 0, "no Tab was swallowed: the program's own menu-bar behaviour stays");

	}

	#[test]
	fn a_swallowed_keys_release_is_swallowed_also_when_ctrl_went_down_in_between_and_the_next_plain_press_and_release_pass() {
		for (Vk, Scan) in [(VK_TAB, 0x0Fu32), (0x25u32, 0x4B), (0x1Bu32, 0x01)] {
			let mut R = rig();
			R.alt_down();
			assert!(R.tab_down(), "Alt+Tab opens the chord");
			if Vk != VK_TAB {
				R.tab_up();
				assert!(R.key(Vk, Scan, true, true), "the open chord swallows its key");
			}
			R.feed.push_raw(VK_LCONTROL, 0x1D, ALT_DOWN, true);
			assert!(R.key(Vk, Scan, false, true), "its press never reached the program: neither may its release, Ctrl or not");
			R.feed.push_raw(VK_LCONTROL, 0x1D, ALT_DOWN, false);
			R.alt_up();
			assert!(!R.key(Vk, Scan, true, false), "a later plain press passes");
			assert!(!R.key(Vk, Scan, false, false), "and its release passes: the system must not believe the key is still held");
		}
	}

	#[test]
	fn a_windows_key_held_across_a_stand_down_is_not_a_tap_when_it_is_released_after_the_layer_is_back() {

		let mut R = rig();
		R.win_down(VK_LWIN);
		R.clock.set(10_000 + STALE_AFTER_MS + 500);
		R.win_down(VK_LWIN);
		R.key(0x25u32, 0x4B, true, false);
		R.key(0x25u32, 0x4B, false, false);
		R.shared.beat(false);
		R.win_down(VK_LWIN);
		assert!(!R.win_up(VK_LWIN));
		assert_eq!(R.mask.sent(), 0, "no mask: Windows' own Start is not ours to touch for a chord");
		assert_eq!(R.posted(), vec![]);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::StartTap]);

	}

	#[test]
	fn a_windows_key_pressed_while_the_layer_stands_down_and_released_after_it_is_back_is_not_a_tap() {

		let mut R = rig();
		R.clock.set(10_000 + STALE_AFTER_MS + 500);
		R.win_down(VK_LWIN);
		R.shared.beat(false);
		assert!(!R.win_up(VK_LWIN));
		assert_eq!(R.posted(), vec![], "its press was not ours to see");
		assert_eq!(R.mask.sent(), 0);

	}

	#[test]
	fn the_belief_follows_the_keys_that_reached_the_system_and_not_the_swallowed_ones() {

		let mut R = rig();
		R.alt_down();
		assert_eq!(R.shared.believed(), Tracked { win: false, alt: true });
		R.tab_down();
		R.tab_up();
		R.alt_up();
		assert_eq!(R.shared.believed(), Tracked::default());
		R.win_down(VK_RWIN);
		assert!(R.shared.believed().win);
		R.win_up(VK_RWIN);
		assert!(!R.shared.believed().win);

	}

	#[test]
	fn injected_keys_count_for_the_belief_because_the_keyboards_state_follows_them() {

		let mut R = rig();
		R.feed.push_raw(VK_LMENU, 0x38u32, LLKHF_INJECTED | ALT_DOWN, true);
		assert!(R.shared.believed().alt);
		R.feed.push_raw(VK_LMENU, 0x38u32, LLKHF_INJECTED, false);
		assert!(!R.shared.believed().alt);

	}

	#[test]
	fn a_mask_the_system_refuses_is_counted_and_the_layer_goes_on() {

		let mut R = rig();
		R.mask.refuse.store(true, std::sync::atomic::Ordering::Relaxed);
		R.win_down(VK_LWIN);
		assert!(!R.win_up(VK_LWIN), "the release still passes");
		assert_eq!(R.shared.mask_failures(), 1);
		assert_eq!(R.posted(), vec![Posted::StartTap]);

	}

	#[test]
	fn a_layer_is_plain_data_and_ids_and_codes_are_the_only_state_it_keeps() {

		fn is_send<T: Send>() {}
		is_send::<KeyLayer>();

	}

	fn combo_rig(LogOnly: bool) -> Rig {

		let R = rig_with(true, false, LogOnly);
		R.shared.set_combos(true);
		R

	}

	#[test]
	fn win_and_tab_opens_the_switcher_only_with_no_explorer() {

		use crate::winkey::Combo;
		for Shell in [false, true] {
			let mut R = combo_rig(false);
			R.shared.set_combos(Shell);
			assert!(!R.win_down(VK_LWIN));
			assert_eq!(R.feed.push_raw(0x09, 0x0F, 0, true), Shell, "the press of Tab is taken in shell mode only");
			assert_eq!(R.feed.push_raw(0x09, 0x0F, 0, false), Shell);
			assert!(!R.win_up(VK_LWIN));
			if Shell {
				assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::TaskView)]);
			} else {
				assert!(R.posted().is_empty(), "beside Explorer Win+Tab stays Task View");
			}
		}

	}

	#[test]
	fn emoji_alone_never_claims_start_clipboard_or_layout() {

		use crate::shellhost::input_panel::View;
		use crate::winkey::Combo;

		let mut R = rig_with(false, false, false);
		R.shared.set_emoji(true);
		for Vk in [VK_V, VK_SPACE, VK_TAB, VK_E] {
			R.win_down(VK_LWIN);
			assert!(!R.key(Vk, 0, true, false));
			assert!(!R.key(Vk, 0, false, false));
			R.win_up(VK_LWIN);
		}
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert!(R.posted().is_empty());
		R.win_down(VK_RWIN);
		assert!(R.key(VK_OEM_PERIOD, 0x34, true, false));
		assert!(R.key(VK_OEM_PERIOD, 0x34, true, false));
		R.shared.set_emoji(false);
		assert!(R.key(VK_OEM_PERIOD, 0x34, false, false));
		R.win_up(VK_RWIN);
		assert_eq!(R.mask.sent(), 0, "the hook only posts");
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::InputPanel(View::Emoji))]);
		assert_eq!(R.mask.sent(), 1);

	}

	#[test]
	fn emoji_fails_open_for_remote_stale_and_injected_input() {

		let mut R = rig_with(false, false, false);
		R.shared.set_emoji(true);
		for Case in 0..5 {
			R.shared.beat(Case == 0);
			R.shared.set_remote(Case == 1);
			if Case == 2 {
				R.clock.set(R.clock.now_ms() + STALE_AFTER_MS + 1);
			}
			if Case == 4 {
				R.shared.delivery_failed();
			}
			R.win_down(VK_LWIN);
			let Flags = if Case == 3 { LLKHF_INJECTED } else { 0 };
			assert!(!R.feed.push_raw(VK_OEM_PERIOD, 0x34, Flags, true));
			assert!(!R.feed.push_raw(VK_OEM_PERIOD, 0x34, Flags, false));
			R.win_up(VK_LWIN);
		}
		assert_eq!(R.mask.sent(), 0);
		assert!(R.posted().is_empty());

	}

	#[test]
	fn an_injected_win_period_or_v_opens_our_panel_once_per_press() {

		use crate::shellhost::input_panel::View;
		use crate::winkey::Combo;
		for (Vk, Scan, view) in [(VK_OEM_PERIOD, 0x34, View::Emoji), (VK_V, 0x2F, View::Clipboard)] {
			for On in [false, true] {
				let mut R = rig_with(false, false, false);
				R.shared.set_emoji(On && Vk == VK_OEM_PERIOD);
				R.shared.set_history(On && Vk == VK_V);
				assert!(!R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, true), "typed by a program, with no Windows key");
				assert!(!R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, false));
				assert!(!R.feed.push_raw(VK_LWIN, 0x5B, LLKHF_INJECTED, true));
				assert_eq!(R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, true), On);
				assert_eq!(R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, true), On, "a repeat follows its press");
				assert!(!R.feed.push_raw(VK_LWIN, 0x5B, LLKHF_INJECTED, false));
				assert_eq!(R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, false), On, "the release too, also after the Windows key's");
				assert!(!R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, true));
				assert_eq!(R.posted(), if On { vec![Posted::WinCombo(Combo::InputPanel(view))] } else { vec![] });
			}
		}

	}

	#[test]
	fn an_undeliverable_period_passes_without_masking() {

		let mut R = rig_with(false, false, false);
		R.shared.set_emoji(true);
		for _ in 0..super::super::queue::CAPACITY {
			assert!(R.shared.try_post(Posted::StartTap));
		}
		R.win_down(VK_LWIN);
		assert!(!R.key(VK_OEM_PERIOD, 0x34, true, false));
		assert!(!R.key(VK_OEM_PERIOD, 0x34, false, false));
		assert_eq!(R.mask.sent(), 0);

	}

	#[test]
	fn clipboard_only_can_search_after_selecting_emoji_without_claiming_win_period() {

		use super::PanelMode;
		let mut R = rig_with(false, false, false);
		R.shared.set_panel_session(1, PanelMode::Clipboard);
		assert!(!R.shared.emoji_on());
		assert!(R.key(0x2e, 0, true, false));
		assert!(R.shared.switch_panel(1, 2, PanelMode::Search));
		assert!(R.key(0x2e, 0, false, false));
		assert!(R.key(0x41u32, 0, true, false));
		assert!(R.shared.switch_panel(2, 3, PanelMode::Browse));
		assert!(R.shared.renew_emoji(3));
		assert!(R.key(0x41u32, 0, true, false));
		assert!(R.key(0x41u32, 0, false, false));
		assert!(!R.key(0x41u32, 0, true, false));
		assert_eq!(R.shared.emoji_session(), 0);
		assert!(!R.shared.switch_panel(3, 4, PanelMode::Search));
		assert!(matches!(R.posted().as_slice(), [
			Posted::EmojiKey { key: EmojiKey::Nav(ClipKey::Delete), session: 1 },
			Posted::EmojiKey { key: EmojiKey::Text { .. }, session: 2 }
		]));
		R.shared.set_panel_session(5, PanelMode::Clipboard);
		assert!(!R.key(0x08, 0, true, false));
		assert!(!R.shared.renew_emoji(5));

	}

	#[test]
	fn only_tab_accepts_shift_in_the_grid() {

		use super::PanelMode;
		let mut R = rig_with(false, false, false);
		R.shared.set_emoji(true);
		R.shared.set_panel_session(9, PanelMode::Browse);
		assert!(!R.key(VK_LSHIFT, 0x2A, true, false));
		assert!(!R.key(0x25u32, 0x4B, true, false));
		assert!(!R.key(0x25u32, 0x4B, false, false));
		assert!(R.key(VK_TAB, 0x0Fu32, true, false));
		assert!(!R.key(VK_LSHIFT, 0x2A, false, false));
		R.shared.set_emoji_session(0);
		assert!(R.key(VK_TAB, 0x0Fu32, false, false));
		assert_eq!(R.posted(), vec![Posted::EmojiKey { key: EmojiKey::BackTab, session: 9 }]);

	}

	#[test]
	fn emoji_takes_altgr_but_leaves_unrelated_shortcuts_and_ime_keys_alone() {

		let mut R = rig_with(false, false, false);
		R.shared.set_emoji(true);
		R.shared.set_emoji_session(3);
		assert!(!R.key(VK_LCONTROL, 0, true, false));
		assert!(!R.key(0x46, 0, true, false));
		assert!(!R.key(0x46, 0, false, false));
		assert!(!R.alt_down());
		assert!(!R.key(0x41u32, 0, true, true));
		assert!(!R.key(0x41u32, 0, false, true));
		assert!(!R.alt_up());
		assert!(!R.key(VK_RMENU, 0x38u32, true, true));
		assert!(R.key(0x41u32, 0x1e, true, true));
		assert!(R.key(0x41u32, 0x1e, true, true));
		let Posts = R.posted();
		assert_eq!(Posts.len(), 2);
		assert!(matches!(Posts[0], Posted::EmojiKey { key: EmojiKey::Text { altgr: true, .. }, session: 3 }));
		assert!(!R.key(0xe5, 0, true, false));
		assert!(!R.shared.renew_emoji(3));
		assert!(R.key(0x41u32, 0x1e, false, false));

	}

	#[test]
	fn emoji_search_swallows_edit_shortcuts_and_selection_keys_without_leaking() {

		use super::super::queue::EmojiEdit;
		use super::PanelMode;
		let mut R = rig_with(false, false, false);
		R.shared.set_emoji(true);
		R.shared.set_emoji_session(5);

		assert!(!R.key(VK_LCONTROL, 0x1D, true, false));
		assert!(R.key(0x41u32, 0x1E, true, false));
		assert!(R.key(0x41u32, 0x1E, true, false));
		assert!(!R.key(VK_LCONTROL, 0x1D, false, false));
		assert!(R.key(0x41u32, 0x1E, true, false), "held A after Ctrl+A must not start typing plain 'a'");
		assert!(R.key(0x41u32, 0x1E, false, false));

		assert!(!R.key(VK_LCONTROL, 0x1D, true, false));
		for (Vk, Scan) in [(0x43, 0x2E), (0x56, 0x2F), (0x58, 0x2D), (0x08, 0x0E)] {
			assert!(R.key(Vk, Scan, true, false));
			assert!(R.key(Vk, Scan, false, false));
		}
		assert!(R.key(0x25u32, 0x4B, true, false));
		assert!(R.key(0x25u32, 0x4B, false, false));
		assert!(!R.key(VK_LSHIFT, 0x2A, true, false));
		assert!(R.key(0x27, 0x4D, true, false));
		assert!(R.key(0x27, 0x4D, false, false));
		assert!(!R.key(VK_LSHIFT, 0x2A, false, false));
		assert!(R.key(0x2Eu32, 0x53, true, false));
		assert!(R.key(0x2Eu32, 0x53, false, false));
		assert!(!R.key(VK_LCONTROL, 0x1D, false, false));

		assert!(R.key(0x2Eu32, 0x53, true, false));
		assert!(R.key(0x2Eu32, 0x53, false, false));
		assert!(!R.key(VK_LSHIFT, 0x2A, true, false));
		assert!(R.key(0x25u32, 0x4B, true, false));
		assert!(R.key(0x25u32, 0x4B, true, false), "Shift+Left repeats");
		assert!(R.key(0x25u32, 0x4B, false, false));
		assert!(R.key(0x24, 0x47, true, false));
		assert!(R.key(0x24, 0x47, false, false));
		assert!(R.key(0x23, 0x4F, true, false));
		assert!(R.key(0x23, 0x4F, false, false));
		assert!(R.key(0x2D, 0x52, true, false));
		assert!(R.key(0x2D, 0x52, false, false));
		assert!(!R.key(VK_LSHIFT, 0x2A, false, false));

		assert_eq!(R.posted(), vec![
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::SelectAll), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::Copy), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::Paste), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::Cut), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::WordBackspace), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::MoveLeft { word: true, extend: false }), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::MoveRight { word: true, extend: true }), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::WordDelete), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::Delete), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::MoveLeft { word: false, extend: true }), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::MoveLeft { word: false, extend: true }), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::MoveHome { extend: true }), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::MoveEnd { extend: true }), session: 5 },
			Posted::EmojiKey { key: EmojiKey::Edit(EmojiEdit::Paste), session: 5 },
		]);

		R.shared.set_panel_session(6, PanelMode::Browse);
		assert!(!R.key(VK_LCONTROL, 0x1D, true, false));
		assert!(!R.key(0x41u32, 0x1E, true, false));
		assert!(!R.key(0x41u32, 0x1E, false, false));
		assert!(!R.key(VK_LCONTROL, 0x1D, false, false));
		assert!(R.posted().is_empty());

	}

	#[test]
	fn text_releases_follow_their_press_and_overflow_stops_capture() {

		let mut R = rig_with(false, false, false);
		R.shared.set_emoji(true);
		R.shared.set_emoji_session(3);
		assert!(!R.feed.push_raw(0x41u32, 0, LLKHF_INJECTED, true));
		assert!(!R.feed.push_raw_late(0x41u32, 0, 0, true));
		assert!(R.key(0x41u32, 0, true, false));
		R.shared.set_emoji_session(4);
		assert!(R.key(0x41u32, 0, true, false));
		assert!(R.key(0x41u32, 0, false, false));
		assert_eq!(R.posted().len(), 1);
		for _ in 0..super::super::queue::CAPACITY {
			assert!(R.key(0x08, 0, true, false));
		}
		assert!(!R.key(0x41u32, 0, true, false));
		assert_eq!(R.shared.emoji_session(), 0);
		assert!(!R.shared.renew_emoji(4));
		assert!(R.key(0x08, 0, false, false));

	}

	#[test]
	fn emoji_navigation_is_leased_and_repeats_stay_with_their_opening() {

		let mut R = rig_with(false, false, false);
		R.shared.set_emoji(true);
		R.shared.set_emoji_session(7);
		assert!(R.key(0x25u32, 0, true, false));
		R.shared.set_emoji_session(8);
		assert!(R.key(0x25u32, 0, true, false));
		assert!(R.key(0x25u32, 0, false, false));
		assert!(R.key(VK_TAB, 0x0Fu32, true, false));
		assert!(R.key(VK_TAB, 0x0Fu32, false, false));
		assert!(R.key(0x41u32, 0, true, false));
		assert_eq!(R.posted(), vec![
			Posted::EmojiKey { key: EmojiKey::Nav(ClipKey::Left), session: 7 },
			Posted::EmojiKey { key: EmojiKey::Nav(ClipKey::Tab), session: 8 },
			Posted::EmojiKey { key: EmojiKey::Text { vk: 65, scan: 0, extended: false, shift: false, altgr: false, caps: false, num: false }, session: 8 },
		]);
		R.clock.set(R.clock.now_ms() + super::super::shared::CLIP_LEASE_MS);
		R.shared.beat(false);
		assert_eq!(R.shared.emoji_session(), 0);
		assert!(!R.key(0x25u32, 0, true, false));

	}

	#[test]
	fn explorer_shortcuts_are_independent_and_a_release_follows_its_press() {

		use crate::shellhost::input_panel::View;
		use crate::winkey::Combo;
		for Emoji in [false, true] {
			for History in [false, true] {
				for (Vk, Take, view) in [(VK_OEM_PERIOD, Emoji, View::Emoji), (VK_V, History, View::Clipboard)] {
					let mut R = rig_with(false, false, false);
					R.shared.set_emoji(Emoji);
					R.shared.set_history(History);
					assert!(!R.win_down(VK_LWIN));
					assert_eq!(R.key(Vk, 0, true, false), Take);
					R.shared.set_history(false);
					R.shared.set_emoji(false);
					assert_eq!(R.key(Vk, 0, true, false), Take);
					assert_eq!(R.key(Vk, 0, false, false), Take);
					assert!(!R.win_up(VK_LWIN));
					let Expected = Take.then_some(Posted::WinCombo(Combo::InputPanel(view)));
					assert_eq!(R.posted(), Expected.into_iter().collect::<Vec<_>>());
					assert_eq!(R.mask.sent(), u32::from(Take));
				}
			}
		}

	}

	#[test]
	fn clipboard_beside_explorer_passes_when_delivery_is_unsafe() {
		for Case in 0..5 {
			let mut R = rig_with(false, false, Case == 0);
			R.shared.set_history(true);
			match Case {
				1 => R.shared.set_remote(true),
				2 => R.shared.beat(true),
				3 => R.clock.set(R.clock.now_ms() + STALE_AFTER_MS + 1),
				4 => R.shared.delivery_failed(),
				_ => {}
			}
			R.win_down(VK_LWIN);
			assert!(!R.key(VK_V, 0, true, false));
			assert!(!R.key(VK_V, 0, false, false));
			R.win_up(VK_LWIN);
			assert_eq!(R.posted().len(), usize::from(Case == 0));
			assert_eq!(R.mask.sent(), 0);
		}
	}

	#[test]
	fn a_failed_fallback_yields_only_its_own_shortcut_and_ends_capture() {

		use crate::shellhost::input_panel::View;
		let mut R = rig_with(false, false, false);
		R.shared.set_emoji(true);
		R.shared.set_history(true);
		R.shared.panel_failed(View::Emoji);
		R.shared.set_emoji_session(4);
		R.win_down(VK_LWIN);
		assert!(!R.key(VK_OEM_PERIOD, 0, true, false));
		assert!(!R.key(VK_OEM_PERIOD, 0, false, false));
		assert!(!R.shared.renew_emoji(4));
		R.win_up(VK_LWIN);
		R.win_down(VK_LWIN);
		assert!(R.key(VK_V, 0, true, false));
		assert!(R.key(VK_V, 0, false, false));

	}

	#[test]
	fn without_overrides_only_the_shell_takes_the_panel_shortcuts() {

		use crate::shellhost::input_panel::View;
		use crate::winkey::Combo;

		for (key, Scan, view) in [(VK_OEM_PERIOD, 0x34, View::Emoji), (VK_V, 0x2F, View::Clipboard)] {
			for Shell in [false, true] {
				let mut R = combo_rig(false);
				R.shared.set_combos(Shell);
				assert!(!R.win_down(VK_LWIN));
				assert_eq!(R.feed.push_raw(key, Scan, 0, true), Shell);
				assert_eq!(R.feed.push_raw(key, Scan, 0, true), Shell, "repeat follows the press");
				assert_eq!(R.feed.push_raw(key, Scan, 0, false), Shell, "release follows the press");
				if !Shell {
					R.shared.set_digits(true);
					assert!(!R.feed.push_raw(0x33, 0x04, 0, true), "the same Windows-key hold cannot start a dock chord");
					assert!(!R.feed.push_raw(0x33, 0x04, 0, false));
				}
				assert!(!R.win_up(VK_LWIN));
				if Shell {
					assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::InputPanel(view))]);
				} else {
					assert!(R.posted().is_empty());
				}
				assert_eq!(R.mask.sent(), u32::from(Shell));
			}
		}

	}

	#[test]
	fn win_and_e_takes_the_e_posts_the_chord_masks_once_and_never_opens_start() {

		let mut R = combo_rig(false);
		assert!(!R.win_down(VK_LWIN));
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true), "the press of E is swallowed");
		assert_eq!(R.mask.sent(), 1, "the mask goes in while the Windows key is down, so Windows' Start does not open on its release");
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true), "the auto-repeat is swallowed too");
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, false), "the release follows the press");
		assert!(!R.win_up(VK_LWIN), "the Windows key itself always passes");
		assert_eq!(R.posted(), vec![Posted::WinCombo(crate::winkey::machine::Combo::Explorer)], "one chord, and no StartTap");
		assert_eq!(R.mask.sent(), 1);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::StartTap]);
		assert_eq!(R.mask.sent(), 2);

	}

	#[test]
	fn with_win_e_alone_only_win_e_is_taken_and_the_tap_and_win_d_stay_windows() {

		let mut R = rig_with(false, false, false);
		R.shared.set_win_e(true);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true), "the press of E is swallowed");
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, false));
		assert!(!R.win_up(VK_LWIN), "the Windows key itself passes");
		assert_eq!(R.posted(), vec![Posted::WinCombo(crate::winkey::machine::Combo::Explorer)]);
		assert_eq!(R.mask.sent(), 1, "masked, so Windows' Start does not open on the release");
		R.win_down(VK_LWIN);
		assert!(!R.win_up(VK_LWIN));
		assert!(R.posted().is_empty(), "no StartTap");
		assert_eq!(R.mask.sent(), 1);
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(0x44u32, 0x20u32, 0, true), "the press of D passes");
		R.feed.push_raw(0x44u32, 0x20u32, 0, false);
		R.win_up(VK_LWIN);
		assert!(R.posted().is_empty());

	}

	#[test]
	fn win_and_a_digit_is_taken_only_while_the_digits_are_on() {

		use crate::winkey::machine::Combo;
		let (Key3, Scan3) = (0x33, 0x04);
		let mut R = rig_with(true, false, false);
		R.shared.set_digits(true);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(Key3, Scan3, 0, true), "the press of 3 is swallowed");
		assert!(R.feed.push_raw(Key3, Scan3, 0, false), "and its release");
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::App(2))]);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(0x30, 0x0B, 0, true), "the press of 0 is swallowed");
		assert!(R.feed.push_raw(0x30, 0x0B, 0, false));
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::App(9))]);
		R.shared.set_digits(false);
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(Key3, Scan3, 0, true), "off: the press of 3 passes");
		R.feed.push_raw(Key3, Scan3, 0, false);
		R.win_up(VK_LWIN);
		assert!(R.posted().is_empty());

	}

	#[test]
	fn win_s_and_win_q_are_taken_only_while_the_search_is_on() {

		use crate::winkey::machine::{Combo, VK_Q};

		let mut R = combo_rig(false);
		for (key, Scan) in [(0x53u32, 0x1Fu32), (VK_Q, 0x10u32)] {
			R.win_down(VK_LWIN);
			assert!(!R.feed.push_raw(key, Scan, 0, true), "off: {key:#x} passes");
			R.feed.push_raw(key, Scan, 0, false);
			R.win_up(VK_LWIN);
		}
		assert!(R.posted().is_empty());
		R.shared.set_search(true);
		for (key, Scan) in [(0x53u32, 0x1Fu32), (VK_Q, 0x10u32)] {
			R.win_down(VK_LWIN);
			assert!(R.feed.push_raw(key, Scan, 0, true), "on: the press of {key:#x} is swallowed");
			assert!(R.feed.push_raw(key, Scan, 0, false), "and its release");
			R.win_up(VK_LWIN);
		}
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Search), Posted::WinCombo(Combo::Search)]);
		R.win_down(VK_LWIN);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true);
		assert!(R.feed.push_raw(0x53u32, 0x1Fu32, 0, true));
		R.feed.push_raw(0x53u32, 0x1Fu32, 0, false);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Snip)]);

	}

	#[test]
	fn the_snip_and_win_v_can_each_be_left_to_another_program() {

		use crate::winkey::Combo;
		for (Snip, WinV) in [(false, false), (true, false), (false, true), (true, true)] {
			let mut R = combo_rig(false);
			R.shared.set_chords_left(Snip, WinV);
			R.win_down(VK_LWIN);
			R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true);
			for Down in [true, true, false] {
				assert_eq!(R.feed.push_raw(0x53u32, 0x1Fu32, 0, Down), !Snip, "S, left: {Snip}");
			}
			R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, false);
			R.win_up(VK_LWIN);
			R.win_down(VK_LWIN);
			for Down in [true, true, false] {
				assert_eq!(R.feed.push_raw(VK_V, 0x2F, 0, Down), !WinV, "V, left: {WinV}");
			}
			R.win_up(VK_LWIN);
			let mut Expected = Vec::new();
			if !Snip {
				Expected.push(Posted::WinCombo(Combo::Snip));
			}
			if !WinV {
				Expected.push(Posted::WinCombo(Combo::InputPanel(crate::shellhost::input_panel::View::Clipboard)));
			}
			assert_eq!(R.posted(), Expected);
			assert_eq!(R.mask.sent(), Expected.len() as u32, "a chord that passes is not masked");
			R.win_down(VK_LWIN);
			assert!(R.feed.push_raw(VK_E, 0x12, 0, true), "Win+E stays ours");
			R.feed.push_raw(VK_E, 0x12, 0, false);
			R.win_up(VK_LWIN);
			assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Explorer)]);
		}

	}

	#[test]
	fn our_own_clipboard_history_keeps_win_v() {

		use crate::winkey::Combo;
		let mut R = combo_rig(false);
		R.shared.set_chords_left(false, true);
		R.shared.set_history(true);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(VK_V, 0x2F, 0, true));
		assert!(R.feed.push_raw(VK_V, 0x2F, 0, false));
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::InputPanel(crate::shellhost::input_panel::View::Clipboard))]);

	}

	#[test]
	fn win_a_and_win_n_are_taken_only_while_their_panel_is_the_docks() {

		use crate::winkey::machine::{Combo, VK_A, VK_N};

		let mut R = combo_rig(false);
		for (key, Scan) in [(VK_A, 0x1Eu32), (VK_N, 0x31u32)] {
			R.win_down(VK_LWIN);
			assert!(!R.feed.push_raw(key, Scan, 0, true), "off: {key:#x} passes");
			R.feed.push_raw(key, Scan, 0, false);
			R.win_up(VK_LWIN);
		}
		assert!(R.posted().is_empty());
		R.shared.set_panels(true, false);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(VK_A, 0x1Eu32, 0, true), "the control centre is ours: Win+A is swallowed");
		assert!(R.feed.push_raw(VK_A, 0x1Eu32, 0, false), "and its release");
		R.win_up(VK_LWIN);
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(VK_N, 0x31u32, 0, true), "the notifications are not: Win+N passes");
		R.feed.push_raw(VK_N, 0x31u32, 0, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::ControlCentre)]);
		R.shared.set_panels(false, true);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(VK_N, 0x31u32, 0, true));
		assert!(R.feed.push_raw(VK_N, 0x31u32, 0, false));
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Notifications)]);

	}

	#[test]
	fn a_second_chord_in_the_same_hold_is_taken_with_no_second_mask() {

		let mut R = combo_rig(false);
		R.win_down(VK_RWIN);
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		R.feed.push_raw(0x45u32, 0x12u32, 0, false);
		assert!(R.feed.push_raw(0x44u32, 0x20u32, 0, true));
		R.feed.push_raw(0x44u32, 0x20u32, 0, false);
		R.win_up(VK_RWIN);
		use crate::winkey::machine::Combo;
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Explorer), Posted::WinCombo(Combo::Desktop)]);
		assert_eq!(R.mask.sent(), 1, "one mask for the hold");

	}

	#[test]
	fn the_release_of_a_taken_key_is_swallowed_even_after_the_layer_stood_down() {

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		R.clock.set(10_000 + STALE_AFTER_MS + 10);
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, false), "a key that was swallowed down never comes up in the program");
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, false));
		R.win_up(VK_LWIN);

	}

	#[test]
	fn with_the_chords_not_ours_every_key_passes_and_nothing_is_masked() {

		let mut R = rig_with(true, false, false);
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, false));
		R.win_up(VK_LWIN);
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![]);
		let mut R = rig_with(false, true, false);
		R.shared.set_combos(true);
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn other_chords_a_shifted_chord_and_a_programs_own_key_are_not_ours() {

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, true);
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		R.feed.push_raw(0x45u32, 0x12u32, 0, false);
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, false);
		R.win_up(VK_LWIN);
		for key in [0x4C, 0x4B] {
			R.win_down(VK_LWIN);
			assert!(!R.feed.push_raw(key, 0x1E, 0, true));
			R.feed.push_raw(key, 0x1E, 0, false);
			R.win_up(VK_LWIN);
		}
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, true));
		R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, false);
		R.win_up(VK_LWIN);
		assert!(R.posted().is_empty());
		assert_eq!(R.mask.sent(), 0);

	}

	#[test]
	fn in_log_only_mode_the_chord_is_posted_and_nothing_is_swallowed_or_sent() {

		let mut R = combo_rig(true);
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, false));
		R.win_up(VK_LWIN);
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![Posted::WinCombo(crate::winkey::machine::Combo::Explorer)]);

	}

	#[test]
	fn a_mask_the_system_refused_is_counted_and_the_chord_still_works() {

		let mut R = combo_rig(false);
		R.mask.refuse.store(true, std::sync::atomic::Ordering::Relaxed);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		R.feed.push_raw(0x45u32, 0x12u32, 0, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.shared.mask_failures(), 1);
		assert_eq!(R.posted().len(), 1);

	}

	#[test]
	fn the_same_chord_key_pressed_again_while_the_windows_key_is_still_held_is_taken_again() {

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true), "its auto-repeat is swallowed");
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, false));
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true), "the second press is taken, not passed to the focused program");
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, false));
		R.win_up(VK_LWIN);
		use crate::winkey::machine::Combo;
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Explorer), Posted::WinCombo(Combo::Explorer)]);
		assert_eq!(R.mask.sent(), 1, "still one mask for the hold");

	}

	#[test]
	fn a_key_up_a_program_sent_does_not_end_the_tracking_of_a_taken_key() {

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, false);
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true), "the real auto-repeat after the synthetic key-up is still swallowed");
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, false), "and the real release");
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, false), "a stray release now is nobody's to swallow");
		R.win_up(VK_LWIN);

	}

	#[test]
	fn a_windows_key_the_keyboard_says_is_up_does_not_make_a_typed_e_a_chord() {

		let Probe = Arc::new(crate::winkey::fakes::FakeProbe::default());
		let mut R = rig_probing(true, false, false, Some(Probe.clone()));
		R.shared.set_combos(true);
		Probe.set(VK_LWIN, true);
		R.win_down(VK_LWIN);
		Probe.set(VK_LWIN, false);
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, true), "a typed e passes");
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, false));
		assert_eq!(R.mask.sent(), 0, "no mask is sent for a chord that never was");
		assert_eq!(R.posted(), vec![], "nothing is opened");
		R.win_down(VK_LWIN);
		Probe.set(VK_LWIN, true);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::StartTap]);

	}

	#[test]
	fn a_windows_key_the_keyboard_says_is_down_still_makes_the_chord() {

		let Probe = Arc::new(crate::winkey::fakes::FakeProbe::default());
		let mut R = rig_probing(true, false, false, Some(Probe.clone()));
		R.shared.set_combos(true);
		Probe.set(VK_LWIN, true);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		R.feed.push_raw(0x45u32, 0x12u32, 0, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::WinCombo(crate::winkey::machine::Combo::Explorer)]);

	}

	#[test]
	fn win_shift_s_takes_the_s_posts_the_snip_masks_once_lets_the_shift_and_the_windows_key_pass_and_never_opens_start() {

		use crate::winkey::machine::Combo;
		let mut R = combo_rig(false);
		assert!(!R.win_down(VK_LWIN));
		assert!(!R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true), "the Shift is never swallowed");
		assert!(R.feed.push_raw(0x53u32, 0x1Fu32, 0, true), "the press of S is swallowed");
		assert_eq!(R.mask.sent(), 1, "one mask while the Windows key is down, so Windows' Start does not open on its release");
		assert!(R.feed.push_raw(0x53u32, 0x1Fu32, 0, true), "the auto-repeat is swallowed too");
		assert!(R.feed.push_raw(0x53u32, 0x1Fu32, 0, false), "the release follows the press");
		assert!(!R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, false));
		assert!(!R.win_up(VK_LWIN), "the Windows key itself always passes");
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Snip)], "one snip, and no StartTap");
		assert_eq!(R.mask.sent(), 1);
		R.win_down(VK_LWIN);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::StartTap]);

	}

	#[test]
	fn shift_held_before_the_windows_key_is_the_snip_too() {

		use crate::winkey::machine::Combo;
		let mut R = combo_rig(false);
		assert!(!R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true));
		R.win_down(VK_RWIN);
		assert!(R.feed.push_raw(0x53u32, 0x1Fu32, 0, true));
		R.feed.push_raw(0x53u32, 0x1Fu32, 0, false);
		R.win_up(VK_RWIN);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, false);
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Snip)]);
		assert_eq!(R.mask.sent(), 1);

	}

	#[test]
	fn win_s_and_win_shift_e_and_win_ctrl_shift_s_pass_untouched() {

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, 0, true));
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, 0, false));
		R.win_up(VK_LWIN);
		R.win_down(VK_LWIN);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true);
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, true));
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, 0, false));
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, false);
		R.win_up(VK_LWIN);
		R.win_down(VK_LWIN);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, true);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true);
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, 0, true));
		R.feed.push_raw(0x53u32, 0x1Fu32, 0, false);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, false);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn beside_explorer_win_shift_s_is_explorers_and_passes() {

		let mut R = rig_with(true, false, false);
		R.win_down(VK_LWIN);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true);
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, 0, true));
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, 0, false));
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![]);
		let mut Off = rig_with(false, false, false);
		Off.shared.set_combos(true);
		Off.win_down(VK_LWIN);
		Off.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true);
		assert!(!Off.feed.push_raw(0x53u32, 0x1Fu32, 0, true));
		assert_eq!(Off.posted(), vec![]);

	}

	#[test]
	fn log_only_decides_the_snip_and_posts_it_but_swallows_and_sends_nothing() {

		use crate::winkey::machine::Combo;
		let mut R = combo_rig(true);
		R.win_down(VK_LWIN);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true);
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, 0, true), "log only swallows nothing");
		R.feed.push_raw(0x53u32, 0x1Fu32, 0, false);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.mask.sent(), 0);
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Snip)]);

	}

	#[test]
	fn the_release_of_a_swallowed_s_is_swallowed_even_after_the_layer_stood_down() {

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true);
		assert!(R.feed.push_raw(0x53u32, 0x1Fu32, 0, true));
		R.clock.set(10_000 + STALE_AFTER_MS + 10);
		assert!(R.feed.push_raw(0x53u32, 0x1Fu32, 0, false), "a key that was swallowed down never comes up in the program");
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, 0, true), "while standing down the next S passes");
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, 0, false));
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, false);
		R.win_up(VK_LWIN);

	}

	#[test]
	fn an_injected_s_with_win_and_shift_down_is_not_the_users_chord() {

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		R.feed.push_raw(VK_LSHIFT, 0x2Au32, 0, true);
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, LLKHF_INJECTED, true));
		assert!(!R.feed.push_raw(0x53u32, 0x1Fu32, LLKHF_INJECTED, false));
		assert_eq!(R.posted(), vec![]);
		assert_eq!(R.mask.sent(), 0);

	}

	#[test]
	fn win_i_opens_windows_settings_only_with_no_explorer_as_the_shell() {

		use crate::winkey::machine::{Combo, VK_I};

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(VK_I, 0x17u32, 0, true), "I press is swallowed");
		assert!(R.feed.push_raw(VK_I, 0x17u32, 0, true), "I auto-repeat is swallowed");
		assert!(R.feed.push_raw(VK_I, 0x17u32, 0, false), "I release follows its press");
		assert!(!R.win_up(VK_LWIN), "the Windows key itself always passes");
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Settings)]);
		assert_eq!(R.mask.sent(), 1);

		let mut Beside = rig_with(true, false, false);
		Beside.shared.set_win_e(true);
		Beside.shared.set_digits(true);
		Beside.win_down(VK_LWIN);
		assert!(!Beside.feed.push_raw(VK_I, 0x17u32, 0, true));
		assert!(!Beside.feed.push_raw(VK_I, 0x17u32, 0, false));
		Beside.win_up(VK_LWIN);
		assert_eq!(Beside.posted(), vec![]);
		assert_eq!(Beside.mask.sent(), 0);

	}

	#[test]
	fn win_x_opens_the_system_tools_menu_only_with_no_explorer_as_the_shell() {

		use crate::winkey::machine::{Combo, VK_X};

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(VK_X, 0x2Du32, 0, true), "X press is swallowed");
		assert!(R.feed.push_raw(VK_X, 0x2Du32, 0, false), "X release follows its press");
		assert!(!R.win_up(VK_LWIN), "the Windows key itself always passes");
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::SystemMenu)]);
		assert_eq!(R.mask.sent(), 1);

		let mut Beside = rig_with(true, false, false);
		Beside.shared.set_win_e(true);
		Beside.win_down(VK_LWIN);
		assert!(!Beside.feed.push_raw(VK_X, 0x2Du32, 0, true));
		assert!(!Beside.feed.push_raw(VK_X, 0x2Du32, 0, false));
		Beside.win_up(VK_LWIN);
		assert_eq!(Beside.posted(), vec![]);

	}

	#[test]
	fn win_r_swallows_r_masks_once_and_posts_only_when_combos_are_on() {

		use crate::winkey::machine::Combo;

		let mut R = combo_rig(false);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(VK_R, 0x13u32, 0, true), "R press is swallowed");
		assert!(R.feed.push_raw(VK_R, 0x13u32, 0, true), "R auto-repeat is swallowed");
		assert!(R.feed.push_raw(VK_R, 0x13u32, 0, false), "R release follows its press");
		assert!(!R.win_up(VK_LWIN), "the Windows key itself always passes");
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Run)]);
		assert_eq!(R.mask.sent(), 1);

		let mut Beside = rig_with(true, false, false);
		Beside.shared.set_win_e(true);
		Beside.shared.set_digits(true);
		Beside.win_down(VK_LWIN);
		assert!(!Beside.feed.push_raw(VK_R, 0x13u32, 0, true));
		assert!(!Beside.feed.push_raw(VK_R, 0x13u32, 0, false));
		Beside.win_up(VK_LWIN);
		assert_eq!(Beside.posted(), vec![]);
		assert_eq!(Beside.mask.sent(), 0);

		let Probe = Arc::new(crate::winkey::fakes::FakeProbe::default());
		let mut Stale = rig_probing(true, false, false, Some(Probe));
		Stale.shared.set_combos(true);
		Stale.win_down(VK_LWIN);
		assert!(!Stale.feed.push_raw(VK_R, 0x13u32, 0, true), "probe says Win is up: R passes as typing");
		assert!(!Stale.feed.push_raw(VK_R, 0x13u32, 0, false));
		assert_eq!(Stale.posted(), vec![]);

	}

	#[test]
	fn injected_win_space_switches_once_per_press_only_as_the_shell() {

		use crate::winkey::Combo;
		for Shell in [false, true] {
			let mut R = rig();
			R.shared.set_combos(Shell);
			assert!(!R.feed.push_raw(VK_LWIN, 0x5B, LLKHF_INJECTED, true));
			for _ in 0..2 {
				assert_eq!(R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, true), Shell);
				assert_eq!(R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, true), Shell, "repeat");
				assert_eq!(R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, false), Shell);
				assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::NextLayout); usize::from(Shell)]);
			}
			assert!(!R.feed.push_raw(VK_LWIN, 0x5B, LLKHF_INJECTED, false));
			assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, true));
			assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, false));
			assert!(R.posted().is_empty());
		}

	}

	#[test]
	fn injected_space_already_down_passes_until_release_and_a_lost_win_up_does_not_take_spaces() {

		let Probe = Arc::new(crate::winkey::fakes::FakeProbe::default());
		let mut R = rig_probing(true, true, false, Some(Probe.clone()));
		R.shared.set_combos(true);
		assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, true));
		assert!(!R.feed.push_raw(VK_RWIN, 0x5C, LLKHF_INJECTED, true));
		Probe.set(VK_RWIN, true);
		for Down in [true, false] {
			assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, Down));
		}
		assert!(R.posted().is_empty());
		for Down in [true, false] {
			assert!(R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, Down));
		}
		assert_eq!(R.posted(), vec![Posted::WinCombo(crate::winkey::Combo::NextLayout)]);
		Probe.set(VK_RWIN, false);
		for Down in [true, false] {
			assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, Down));
		}
		assert!(R.posted().is_empty());

	}

	#[test]
	fn injected_win_space_leaves_modified_lower_integrity_and_stale_input_alone() {

		let mut R = rig();
		R.shared.set_combos(true);
		assert!(!R.feed.push_raw(VK_LWIN, 0x5B, LLKHF_INJECTED, true));
		for Extra in [ALT_DOWN, 0x02] {
			for Down in [true, false] {
				assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED | Extra, Down));
			}
		}
		for Modifier in [VK_LSHIFT, VK_LCONTROL] {
			assert!(!R.feed.push_raw(Modifier, 0, LLKHF_INJECTED, true));
			for Down in [true, false] {
				assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, Down));
			}
			assert!(!R.feed.push_raw(Modifier, 0, LLKHF_INJECTED, false));
		}
		R.clock.set(10_000 + STALE_AFTER_MS + 1);
		assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, true));
		assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, false));
		assert!(R.posted().is_empty());
		assert_eq!(R.mask.sent(), 0);

	}

	#[test]
	fn injected_win_r_still_passes_without_opening_run_or_start() {

		let mut R = rig();
		R.shared.set_combos(true);
		assert!(!R.feed.push_raw(VK_RWIN, 0x5C, LLKHF_INJECTED, true));
		assert!(!R.feed.push_raw(VK_R, 0x13, LLKHF_INJECTED, true));
		assert!(!R.feed.push_raw(VK_R, 0x13, LLKHF_INJECTED, false));
		assert!(!R.feed.push_raw(VK_RWIN, 0x5C, LLKHF_INJECTED, false));
		assert!(R.posted().is_empty());
		assert_eq!(R.mask.sent(), 0);

	}

	#[test]
	fn injected_e_cancels_a_physical_win_tap_without_opening_a_window() {

		let mut R = rig();
		R.shared.set_win_e(true);
		assert!(!R.win_down(VK_LWIN));
		for Down in [true, false] {
			assert!(!R.feed.push_raw(VK_E, 0x12, LLKHF_INJECTED, Down));
		}
		assert!(!R.win_up(VK_LWIN));
		assert!(R.posted().is_empty());

	}

	#[test]
	fn injected_win_e_opens_one_window_per_press_only_when_we_own_the_shortcut() {

		use crate::winkey::machine::Combo;
		for (DefaultManager, Shell, Taken) in [(false, false, false), (true, false, true), (false, true, true)] {
			let mut R = rig_with(Shell, false, false);
			R.shared.set_combos(Shell);
			R.shared.set_win_e(DefaultManager);
			assert!(!R.feed.push_raw(VK_LWIN, 0x5B, LLKHF_INJECTED, true));
			for _ in 0..2 {
				for Down in [true, true, false] {
					assert_eq!(R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, Down), Taken);
				}
				assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Explorer); usize::from(Taken)]);
			}
			assert!(!R.feed.push_raw(VK_LWIN, 0x5B, LLKHF_INJECTED, false));
			assert!(R.posted().is_empty());
		}

	}

	#[test]
	fn injected_e_held_before_win_and_injected_modified_chords_pass() {

		let mut R = rig_with(false, false, false);
		R.shared.set_win_e(true);
		assert!(!R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, true));
		assert!(!R.feed.push_raw(VK_RWIN, 0x5C, LLKHF_INJECTED, true));
		for Down in [true, false] {
			assert!(!R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, Down));
		}
		for Modifier in [VK_LSHIFT, VK_LCONTROL] {
			assert!(!R.feed.push_raw(Modifier, 0, LLKHF_INJECTED, true));
			for Down in [true, false] {
				assert!(!R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, Down));
			}
			assert!(!R.feed.push_raw(Modifier, 0, LLKHF_INJECTED, false));
		}
		for Extra in [ALT_DOWN, 0x02] {
			for Down in [true, false] {
				assert!(!R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED | Extra, Down));
			}
		}
		assert!(R.posted().is_empty());
		assert_eq!(R.mask.sent(), 0);

	}

	#[test]
	fn injected_e_passes_after_a_missed_win_release_or_a_stale_heartbeat() {

		use crate::winkey::machine::Combo;
		let Probe = Arc::new(crate::winkey::fakes::FakeProbe::default());
		let mut R = rig_probing(false, false, false, Some(Probe.clone()));
		R.shared.set_win_e(true);
		assert!(!R.feed.push_raw(VK_RWIN, 0x5C, LLKHF_INJECTED, true));
		Probe.set(VK_RWIN, true);
		for Down in [true, false] {
			assert!(R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, Down));
		}
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Explorer)]);
		Probe.set(VK_RWIN, false);
		for Down in [true, false] {
			assert!(!R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, Down));
		}
		assert!(!R.feed.push_raw(VK_RWIN, 0x5C, LLKHF_INJECTED, true));
		Probe.set(VK_RWIN, true);
		R.clock.set(10_000 + STALE_AFTER_MS + 1);
		for Down in [true, false] {
			assert!(!R.feed.push_raw(0x45u32, 0x12u32, LLKHF_INJECTED, Down));
		}
		assert!(R.posted().is_empty());
		assert_eq!(R.mask.sent(), 1);

	}

	#[test]
	fn injected_space_cancels_a_physical_win_tap_without_switching_layout() {

		let mut R = rig();
		R.shared.set_combos(true);
		assert!(!R.win_down(VK_LWIN));
		for Down in [true, false] {
			assert!(!R.feed.push_raw(VK_SPACE, 0x39, LLKHF_INJECTED, Down));
		}
		assert!(!R.win_up(VK_LWIN));
		assert!(R.posted().is_empty());

	}

	#[test]
	fn injected_e_and_space_have_independent_repeats_and_releases() {

		use crate::winkey::Combo;
		let mut R = rig();
		R.shared.set_combos(true);
		R.shared.set_win_e(true);
		assert!(!R.feed.push_raw(VK_LWIN, 0x5b, LLKHF_INJECTED, true));
		for (Vk, Scan) in [(VK_E, 0x12), (VK_SPACE, 0x39), (VK_E, 0x12), (VK_SPACE, 0x39)] {
			assert!(R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, true));
		}
		for (Vk, Scan) in [(VK_SPACE, 0x39), (VK_E, 0x12)] {
			assert!(R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, false));
		}
		assert!(!R.feed.push_raw(VK_LWIN, 0x5b, LLKHF_INJECTED, false));
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::Explorer), Posted::WinCombo(Combo::NextLayout)]);

	}

	#[test]
	fn an_injected_win_tab_opens_the_switcher_only_in_shell_mode() {

		use crate::winkey::Combo;
		for Shell in [false, true] {
			let mut R = rig();
			R.shared.set_combos(Shell);
			assert!(!R.feed.push_raw(VK_LWIN, 0x5b, LLKHF_INJECTED, true));
			assert_eq!(R.feed.push_raw(0x09, 0x0F, LLKHF_INJECTED, true), Shell, "the press is taken in shell mode only");
			assert_eq!(R.feed.push_raw(0x09, 0x0F, LLKHF_INJECTED, false), Shell, "and so is its release");
			assert!(!R.feed.push_raw(VK_LWIN, 0x5b, LLKHF_INJECTED, false));
			if Shell {
				assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::TaskView)]);
			} else {
				assert!(R.posted().is_empty(), "beside Explorer Win+Tab stays Task View");
			}
		}

	}

	#[test]
	fn physical_win_hold_cannot_confirm_a_lost_remote_win_release() {

		let Probe = Arc::new(crate::winkey::fakes::FakeProbe::default());
		let mut R = rig_probing(true, true, false, Some(Probe.clone()));
		R.shared.set_combos(true);
		R.shared.set_win_e(true);
		assert!(!R.feed.push_raw(VK_LWIN, 0x5b, LLKHF_INJECTED, true));
		assert!(!R.win_down(VK_LWIN));
		Probe.set(VK_LWIN, true);
		for (Vk, Scan) in [(VK_E, 0x12), (VK_SPACE, 0x39)] {
			assert!(!R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, true));
			assert!(!R.feed.push_raw(Vk, Scan, LLKHF_INJECTED, false));
		}
		assert!(!R.win_up(VK_LWIN));
		assert!(R.posted().is_empty());
		assert_eq!(R.mask.sent(), 0);

	}

	fn open_panel(R: &Rig) {
		R.shared.set_clip_open(true, R.clock.now_ms() + 100_000);
	}

	#[test]
	fn alt_grave_passes_and_opens_nothing_while_it_is_left_to_the_program_in_front() {

		let mut R = rig();
		R.shared.set_grave_left(true);
		R.alt_down();
		assert!(!R.key(0xC0u32, 0x29u32, true, true), "the press reaches the program in front");
		assert!(!R.key(0xC0u32, 0x29u32, false, true), "and so does its release");
		R.alt_up();
		assert_eq!(R.posted(), vec![], "no switcher opened");
		assert_eq!(R.mask.sent(), 0, "nothing was swallowed, so Alt needs no mask");

	}

	#[test]
	fn alt_grave_opens_the_switcher_for_the_front_app_while_the_setting_is_off() {

		let mut R = rig();
		R.alt_down();
		assert!(R.key(0xC0u32, 0x29u32, true, true));
		assert!(R.key(0xC0u32, 0x29u32, false, true), "its release follows its press");
		assert!(matches!(R.posted().as_slice(), [Posted::Chord { effect: Effect::Open { scope: Scope::ThisApp, .. }, .. }]));

	}

	#[test]
	fn the_key_above_tab_still_steps_a_switcher_alt_tab_opened_while_alt_grave_is_left() {

		let mut R = rig();
		R.shared.set_grave_left(true);
		R.alt_down();
		assert!(R.tab_down());
		R.tab_up();
		assert!(R.key(0xC0u32, 0x29u32, true, true), "inside the open switcher the key still steps");
		assert!(R.key(0xC0u32, 0x29u32, false, true));
		let Effects: Vec<Effect> = R.posted().into_iter().filter_map(|P| match P { Posted::Chord { effect: Effect, .. } => Some(Effect), _ => None }).collect();
		assert!(matches!(Effects.as_slice(), [Effect::Open { scope: Scope::AllWindows, .. }, Effect::Step { backwards: false }]), "{Effects:?}");

	}

	fn task_manager_rig() -> Rig {

		let R = rig();
		R.shared.set_task_manager(true);
		R

	}

	fn ctrl_shift_down(R: &mut Rig) {

		assert!(!R.feed.push_raw(VK_LCONTROL, 0x1D, 0, true), "Ctrl is never swallowed");
		assert!(!R.feed.push_raw(VK_LSHIFT, 0x2A, 0, true), "Shift is never swallowed");

	}

	fn ctrl_shift_up(R: &mut Rig) {

		assert!(!R.feed.push_raw(VK_LCONTROL, 0x1D, 0, false));
		assert!(!R.feed.push_raw(VK_LSHIFT, 0x2A, 0, false));

	}

	#[test]
	fn ctrl_shift_esc_is_swallowed_and_posted_once_with_its_release() {

		let mut R = task_manager_rig();
		ctrl_shift_down(&mut R);
		assert!(R.feed.push_raw(0x1Bu32, 0x01, 0, true), "the press is swallowed");
		assert!(R.feed.push_raw(0x1Bu32, 0x01, 0, true), "so is an auto-repeat");
		assert!(R.feed.push_raw(0x1Bu32, 0x01, 0, false), "and the release");
		ctrl_shift_up(&mut R);
		assert_eq!(R.posted(), vec![Posted::TaskManager], "posted once, not for the repeat");
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, false), "a release with no press of ours passes");

	}

	#[test]
	fn ctrl_shift_esc_passes_while_the_setting_is_off() {

		let mut R = rig();
		ctrl_shift_down(&mut R);
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, true));
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, false));
		ctrl_shift_up(&mut R);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn ctrl_shift_esc_needs_exactly_ctrl_and_shift() {

		let mut R = task_manager_rig();
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, true));
		R.feed.push_raw(0x1Bu32, 0x01, 0, false);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, true);
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, true));
		R.feed.push_raw(0x1Bu32, 0x01, 0, false);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, false);
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, true);
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, true));
		R.feed.push_raw(0x1Bu32, 0x01, 0, false);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, true);
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, ALT_DOWN, true));
		R.feed.push_raw(0x1Bu32, 0x01, ALT_DOWN, false);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, false);
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, false);
		ctrl_shift_down(&mut R);
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, true));
		R.feed.push_raw(0x1Bu32, 0x01, 0, false);
		R.win_up(VK_LWIN);
		ctrl_shift_up(&mut R);
		assert_eq!(R.posted().iter().filter(|p| **p == Posted::TaskManager).count(), 0);

	}

	#[test]
	fn ctrl_shift_esc_works_with_the_right_hand_keys_too() {

		let mut R = task_manager_rig();
		R.feed.push_raw(0xA3, 0x1D, 0, true);
		R.feed.push_raw(0xA1, 0x36, 0, true);
		assert!(R.feed.push_raw(0x1Bu32, 0x01, 0, true));
		assert!(R.feed.push_raw(0x1Bu32, 0x01, 0, false));
		R.feed.push_raw(0xA1, 0x36, 0, false);
		R.feed.push_raw(0xA3, 0x1D, 0, false);
		assert_eq!(R.posted(), vec![Posted::TaskManager]);

	}

	#[test]
	fn ctrl_shift_esc_release_follows_its_press_after_ctrl_came_up_or_the_layer_stood_down() {

		let mut R = task_manager_rig();
		ctrl_shift_down(&mut R);
		assert!(R.feed.push_raw(0x1Bu32, 0x01, 0, true));
		ctrl_shift_up(&mut R);
		R.clock.set(R.clock.now_ms() + STALE_AFTER_MS + 1);
		assert!(R.feed.push_raw(0x1Bu32, 0x01, 0, false), "the release of a taken press is swallowed though the layer stood down");
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, false), "and only once");

	}

	#[test]
	fn ctrl_shift_esc_fails_open_on_a_stale_heartbeat() {

		let mut R = task_manager_rig();
		R.clock.set(R.clock.now_ms() + STALE_AFTER_MS + 1);
		ctrl_shift_down(&mut R);
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, true), "no beat for a second: Windows gets the key");
		R.feed.push_raw(0x1Bu32, 0x01, 0, false);
		ctrl_shift_up(&mut R);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn ctrl_shift_esc_passes_while_the_switcher_stands_down_for_a_full_screen_program() {

		let mut R = task_manager_rig();
		R.shared.beat(true);
		ctrl_shift_down(&mut R);
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, true));
		R.feed.push_raw(0x1Bu32, 0x01, 0, false);
		ctrl_shift_up(&mut R);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn ctrl_shift_esc_sent_by_a_program_passes() {

		let mut R = task_manager_rig();
		ctrl_shift_down(&mut R);
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, LLKHF_INJECTED, true));
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, LLKHF_INJECTED, false));
		ctrl_shift_up(&mut R);
		assert_eq!(R.posted(), vec![]);

	}

	#[test]
	fn ctrl_shift_esc_in_log_only_mode_posts_but_swallows_nothing() {

		let mut R = rig_with(true, true, true);
		R.shared.set_task_manager(true);
		ctrl_shift_down(&mut R);
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, true));
		assert!(!R.feed.push_raw(0x1Bu32, 0x01, 0, false));
		ctrl_shift_up(&mut R);
		assert_eq!(R.posted(), vec![Posted::TaskManager]);

	}

	#[test]
	fn clip_keys_are_swallowed_only_while_open() {

		let mut R = rig();
		assert!(!R.feed.push_raw(0x28u32, 0x50, 0, true), "closed: the key passes");
		R.feed.push_raw(0x28u32, 0x50, 0, false);
		assert_eq!(R.posted(), vec![]);
		open_panel(&R);
		for (key, K) in [(0x26u32, ClipKey::Up), (0x28u32, ClipKey::Down), (0x0Du32, ClipKey::Enter), (0x1Bu32, ClipKey::Esc), (0x2Eu32, ClipKey::Delete)] {
			assert!(R.feed.push_raw(key, 0x50, 0, true), "open: the press is swallowed");
			assert!(R.feed.push_raw(key, 0x50, 0, false), "and so is the release");
			assert_eq!(R.posted(), vec![Posted::ClipKey(K)]);
		}

	}

	#[test]
	fn clip_open_never_swallows_with_ctrl_alt_shift_or_win_held() {

		let mut R = rig();
		open_panel(&R);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, true);
		assert!(!R.feed.push_raw(0x28u32, 0x50, 0, true));
		R.feed.push_raw(0x28u32, 0x50, 0, false);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, false);
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, true);
		assert!(!R.feed.push_raw(0x28u32, 0x50, 0, true));
		R.feed.push_raw(0x28u32, 0x50, 0, false);
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, false);
		assert!(!R.feed.push_raw(0x28u32, 0x50, ALT_DOWN, true), "Alt held");
		R.feed.push_raw(0x28u32, 0x50, ALT_DOWN, false);
		R.win_down(VK_LWIN);
		assert!(!R.feed.push_raw(0x28u32, 0x50, 0, true), "Windows key held");
		R.feed.push_raw(0x28u32, 0x50, 0, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted().iter().filter(|p| matches!(p, Posted::ClipKey(_))).count(), 0);

	}

	#[test]
	fn clip_key_up_follows_its_down_after_the_panel_closed() {

		let mut R = rig();
		open_panel(&R);
		assert!(R.feed.push_raw(0x0Du32, 0x1C, 0, true));
		R.shared.set_clip_open(false, 0);
		assert!(R.feed.push_raw(0x0Du32, 0x1C, 0, false), "the release of a taken press is swallowed though the panel is closed");
		assert!(!R.feed.push_raw(0x0Du32, 0x1C, 0, false), "and only once");
		assert!(!R.feed.push_raw(0x0Du32, 0x1C, 0, true), "a new press passes now");
		R.feed.push_raw(0x0Du32, 0x1C, 0, false);

	}

	#[test]
	fn clip_open_fails_open_on_a_stale_heartbeat() {

		let mut R = rig();
		open_panel(&R);
		R.clock.set(R.clock.now_ms() + STALE_AFTER_MS + 1);
		assert!(!R.feed.push_raw(0x28u32, 0x50, 0, true), "no beat for a second: every key passes");
		R.feed.push_raw(0x28u32, 0x50, 0, false);
		assert_eq!(R.posted().iter().filter(|p| matches!(p, Posted::ClipKey(_))).count(), 0);

	}

	#[test]
	fn clip_open_expires_at_its_deadline() {

		let mut R = rig();
		let Now = R.clock.now_ms();
		R.shared.set_clip_open(true, Now + 500);
		R.clock.set(Now + 499);
		assert!(R.shared.clip_open());
		assert!(R.feed.push_raw(0x28u32, 0x50, 0, true), "before the deadline the key is ours");
		R.feed.push_raw(0x28u32, 0x50, 0, false);
		R.clock.set(Now + 500);
		R.shared.beat(false);
		assert!(R.shared.clip_open(), "a beat renews the lease");
		R.shared.set_clip_open(true, Now + 600);
		R.clock.set(Now + 600);
		assert!(!R.shared.clip_open(), "at the deadline it is over");
		assert!(!R.feed.push_raw(0x26u32, 0x48, 0, true), "so the key passes again");
		R.feed.push_raw(0x26u32, 0x48, 0, false);

	}

	#[test]
	fn letters_and_digits_pass_while_the_panel_is_open() {

		let mut R = rig();
		open_panel(&R);
		for Vk in [0x41u32, 0x42, 0x31, 0x39, 0x20, 0x08, 0xC0u32, 0x25, 0x27] {
			assert!(!R.feed.push_raw(Vk, 0x1E, 0, true), "{Vk:#x} passes");
			assert!(!R.feed.push_raw(Vk, 0x1E, 0, false));
		}
		assert_eq!(R.posted(), vec![Posted::ClipKey(ClipKey::Esc); 9]);

	}

	#[test]
	fn shortcuts_and_modifier_keys_leave_the_panel_open() {

		let mut R = rig();
		open_panel(&R);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, true);
		assert!(!R.feed.push_raw(0x43, 0x2E, 0, true));
		R.feed.push_raw(0x43, 0x2E, 0, false);
		R.feed.push_raw(VK_LCONTROL, 0x1D, 0, false);
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, true);
		R.feed.push_raw(VK_LSHIFT, 0x2A, 0, false);
		assert!(!R.feed.push_raw(0x41u32, 0x1E, ALT_DOWN, true));
		R.feed.push_raw(0x41u32, 0x1E, ALT_DOWN, false);
		assert_eq!(R.posted().iter().filter(|p| matches!(p, Posted::ClipKey(_))).count(), 0);
		R.shared.set_clip_open(false, 0);
		assert!(!R.feed.push_raw(0x41u32, 0x1E, 0, true));
		R.feed.push_raw(0x41u32, 0x1E, 0, false);
		assert_eq!(R.posted().iter().filter(|p| matches!(p, Posted::ClipKey(_))).count(), 0);

	}

	#[test]
	fn an_injected_clip_key_passes_and_the_moves_repeat_but_delete_does_not() {

		let mut R = rig();
		open_panel(&R);
		assert!(!R.feed.push_raw(0x28u32, 0x50, LLKHF_INJECTED, true), "a program's key is never ours");
		R.feed.push_raw(0x28u32, 0x50, LLKHF_INJECTED, false);
		assert!(R.feed.push_raw(0x28u32, 0x50, 0, true));
		assert!(R.feed.push_raw(0x28u32, 0x50, 0, true), "the auto-repeat is swallowed too");
		assert!(R.feed.push_raw(0x2Eu32, 0x53, 0, true));
		assert!(R.feed.push_raw(0x2Eu32, 0x53, 0, true));
		assert_eq!(R.posted(), vec![Posted::ClipKey(ClipKey::Down), Posted::ClipKey(ClipKey::Down), Posted::ClipKey(ClipKey::Delete)]);

	}

	#[test]
	fn win_v_still_posts_the_combo() {

		use crate::winkey::Combo;
		use crate::shellhost::input_panel::View;
		let mut R = rig();
		R.shared.set_combos(true);
		open_panel(&R);
		R.win_down(VK_LWIN);
		assert!(R.feed.push_raw(VK_V, 0x2F, 0, true), "Win+V is swallowed as before");
		R.feed.push_raw(VK_V, 0x2F, 0, false);
		R.win_up(VK_LWIN);
		assert_eq!(R.posted(), vec![Posted::WinCombo(Combo::InputPanel(View::Clipboard))]);

	}
}
