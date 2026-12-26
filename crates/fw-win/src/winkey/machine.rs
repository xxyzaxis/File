use crate::shellhost::input_panel::View;

pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combo {
	Explorer,
	Desktop,
	Run,
	Snip,
	InputPanel(View),
	App(u8),
	NextLayout,
	Settings,
	SystemMenu,
	Search,
	ControlCentre,
	Notifications,
	TaskView,
}

pub const VK_E: u32 = 0x45;
pub const VK_D: u32 = 0x44;
pub const VK_R: u32 = 0x52;
pub const VK_I: u32 = 0x49;
pub const VK_X: u32 = 0x58;
pub const VK_S: u32 = 0x53;
pub const VK_V: u32 = 0x56;
pub const VK_OEM_PERIOD: u32 = 0xBE;
pub const VK_SPACE: u32 = 0x20;
pub const VK_Q: u32 = 0x51;
pub const VK_A: u32 = 0x41;
pub const VK_N: u32 = 0x4E;
pub const VK_TAB: u32 = 0x09;
pub const VK_SHIFT: u32 = 0x10;
pub const VK_LSHIFT: u32 = 0xA0;
pub const VK_RSHIFT: u32 = 0xA1;

pub const fn is_shift(Vk: u32) -> bool {
	Vk == VK_SHIFT || Vk == VK_LSHIFT || Vk == VK_RSHIFT
}

const fn combo_of(Vk: u32, InputPanels: bool) -> Option<Combo> {
	match Vk {
		VK_E => Some(Combo::Explorer),
		VK_D => Some(Combo::Desktop),
		VK_R => Some(Combo::Run),
		VK_I => Some(Combo::Settings),
		VK_X => Some(Combo::SystemMenu),
		VK_OEM_PERIOD if InputPanels => Some(Combo::InputPanel(View::Emoji)),
		VK_V if InputPanels => Some(Combo::InputPanel(View::Clipboard)),
		VK_SPACE if InputPanels => Some(Combo::NextLayout),
		VK_TAB if InputPanels => Some(Combo::TaskView),
		VK_S | VK_Q => Some(Combo::Search),
		VK_A => Some(Combo::ControlCentre),
		VK_N => Some(Combo::Notifications),
		0x31..=0x39 => Some(Combo::App((Vk - 0x31) as u8)),
		0x30 => Some(Combo::App(9)),
		_ => None,
	}
}

pub const fn is_win(Vk: u32) -> bool {
	Vk == VK_LWIN || Vk == VK_RWIN
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinOutcome {
	Nothing,
	Tap,
	Combo(Combo),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WinMachine {
	left: bool,
	right: bool,
	armed: bool,
	clean: bool,
	combo_ok: bool,
	last_combo: Option<u32>,
	snip_ok: bool,
}

impl WinMachine {
	pub const fn new() -> WinMachine {
		WinMachine { left: false, right: false, armed: false, clean: false, combo_ok: false, last_combo: None, snip_ok: false }
	}

	pub const fn seeded(LeftDown: bool, RightDown: bool) -> WinMachine {
		WinMachine { left: LeftDown, right: RightDown, armed: false, clean: false, combo_ok: false, last_combo: None, snip_ok: false }
	}

	pub fn observe_unseen(&mut self, Vk: u32, Down: bool, Injected: bool) {

		if Injected || !is_win(Vk) {
			return;
		}
		if Vk == VK_LWIN {
			self.left = Down;
		} else {
			self.right = Down;
		}
		self.armed = false;
		self.clean = false;
		self.combo_ok = false;
		self.last_combo = None;
		self.snip_ok = false;

	}

	pub fn forget_held(&mut self) {
		*self = WinMachine::new();
	}

	pub const fn any_down(&self) -> bool {
		self.left || self.right
	}

	pub fn feed(&mut self, Vk: u32, Down: bool, Injected: bool, ModifierHeld: bool) -> WinOutcome {
		self.feed_ex(Vk, Down, Injected, ModifierHeld, false, false)
	}

	pub fn feed_ex(&mut self, Vk: u32, Down: bool, Injected: bool, ModifierHeld: bool, ShiftOnly: bool, InputPanels: bool) -> WinOutcome {

		if Injected {
			if !is_win(Vk) && self.any_down() {
				self.clean = false;
			}
			return WinOutcome::Nothing;
		}
		if !is_win(Vk) {
			if !Down {
				if self.any_down() {
					self.clean = false;
				}
				if self.last_combo == Some(Vk) {
					self.last_combo = None;
				}
				return WinOutcome::Nothing;
			}
			if self.any_down() {
				self.clean = false;
				if self.last_combo == Some(Vk) {
					return WinOutcome::Nothing;
				}
				if self.combo_ok && !ModifierHeld && self.left != self.right && let Some(C) = combo_of(Vk, InputPanels) {
					self.last_combo = Some(Vk);
					return WinOutcome::Combo(C);
				}
				if self.snip_ok && self.left != self.right {
					if is_shift(Vk) {
						self.combo_ok = false;
						return WinOutcome::Nothing;
					}
					if Vk == VK_S && ShiftOnly {
						self.last_combo = Some(Vk);
						return WinOutcome::Combo(Combo::Snip);
					}
				}
				self.combo_ok = false;
				self.snip_ok = false;
			}
			return WinOutcome::Nothing;
		}
		let Slot = if Vk == VK_LWIN { &mut self.left } else { &mut self.right };
		if Down {
			if *Slot {
				return WinOutcome::Nothing;
			}
			let First = !(self.left || self.right);
			if Vk == VK_LWIN {
				self.left = true;
			} else {
				self.right = true;
			}
			if First {
				self.armed = true;
				self.clean = !ModifierHeld;
				self.combo_ok = !ModifierHeld;
				self.snip_ok = !ModifierHeld || ShiftOnly;
				self.last_combo = None;
			} else {
				self.clean = false;
				self.combo_ok = false;
				self.snip_ok = false;
			}
			return WinOutcome::Nothing;
		}
		if !*Slot {
			return WinOutcome::Nothing;
		}
		*Slot = false;
		if self.left || self.right {
			return WinOutcome::Nothing;
		}
		let Tap = self.armed && self.clean;
		self.armed = false;
		self.clean = false;
		self.combo_ok = false;
		self.snip_ok = false;
		self.last_combo = None;
		if Tap { WinOutcome::Tap } else { WinOutcome::Nothing }

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn run(M: &mut WinMachine, Events: &[(u32, bool)]) -> Vec<WinOutcome> {
		Events.iter().map(|(Vk, Down)| M.feed(*Vk, *Down, false, false)).collect()
	}

	#[test]
	fn a_press_and_release_of_the_left_windows_key_alone_is_a_tap() {

		let mut M = WinMachine::new();
		assert_eq!(run(&mut M, &[(VK_LWIN, true), (VK_LWIN, false)]), vec![WinOutcome::Nothing, WinOutcome::Tap]);
		assert!(!M.any_down());

	}

	#[test]
	fn the_right_windows_key_taps_too() {

		let mut M = WinMachine::new();
		assert_eq!(run(&mut M, &[(VK_RWIN, true), (VK_RWIN, false)]), vec![WinOutcome::Nothing, WinOutcome::Tap]);

	}

	#[test]
	fn a_letter_between_press_and_release_makes_it_a_chord_and_not_a_tap() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (0x42u32, true), (0x42u32, false), (VK_LWIN, false)]);
		assert!(R.iter().all(|o| *o == WinOutcome::Nothing));
		assert_eq!(run(&mut M, &[(VK_LWIN, true), (VK_LWIN, false)])[1], WinOutcome::Tap);

	}

	#[test]
	fn a_modifier_pressed_between_also_makes_it_a_chord() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (0xA0, true), (0xA0, false), (VK_LWIN, false)]);
		assert!(R.iter().all(|o| *o == WinOutcome::Nothing));

	}

	#[test]
	fn a_modifier_held_when_the_key_goes_down_is_not_a_clean_tap() {

		let mut M = WinMachine::new();
		assert_eq!(M.feed(VK_LWIN, true, false, true), WinOutcome::Nothing);
		assert_eq!(M.feed(VK_LWIN, false, false, false), WinOutcome::Nothing);

	}

	#[test]
	fn auto_repeat_of_the_held_key_is_not_another_key_and_the_hold_is_one_tap() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (VK_LWIN, true), (VK_LWIN, true), (VK_LWIN, false)]);
		assert_eq!(R.iter().filter(|o| **o == WinOutcome::Tap).count(), 1);
		assert_eq!(R[3], WinOutcome::Tap);

	}

	#[test]
	fn both_windows_keys_together_are_not_a_tap() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (VK_RWIN, true), (VK_LWIN, false), (VK_RWIN, false)]);
		assert!(R.iter().all(|o| *o == WinOutcome::Nothing));
		assert!(!M.any_down());

	}

	#[test]
	fn a_key_that_was_already_down_when_the_hook_came_up_is_not_a_tap() {

		let mut M = WinMachine::seeded(true, false);
		assert_eq!(M.feed(VK_LWIN, false, false, false), WinOutcome::Nothing, "its press was not seen");
		assert_eq!(run(&mut M, &[(VK_LWIN, true), (VK_LWIN, false)])[1], WinOutcome::Tap);
		let mut s = WinMachine::seeded(true, false);
		assert_eq!(s.feed(VK_LWIN, true, false, false), WinOutcome::Nothing);
		assert_eq!(s.feed(VK_LWIN, false, false, false), WinOutcome::Nothing);

	}

	#[test]
	fn a_release_with_no_press_is_nothing() {

		let mut M = WinMachine::new();
		assert_eq!(M.feed(VK_RWIN, false, false, false), WinOutcome::Nothing);

	}

	#[test]
	fn events_a_program_sent_are_ignored_whatever_they_are() {

		let mut M = WinMachine::new();
		assert_eq!(M.feed(VK_LWIN, true, true, false), WinOutcome::Nothing);
		assert_eq!(M.feed(VK_LWIN, false, true, false), WinOutcome::Nothing);
		assert!(!M.any_down());
		let mut t = WinMachine::new();
		t.feed(VK_LWIN, true, false, false);
		assert_eq!(t.feed(VK_LWIN, false, false, false), WinOutcome::Tap);
		assert_eq!(t.feed(0xE8u32, true, true, false), WinOutcome::Nothing);
		assert_eq!(t.feed(0xE8u32, false, true, false), WinOutcome::Nothing);
		t.feed(VK_LWIN, true, false, false);
		assert_eq!(t.feed(VK_LWIN, false, false, false), WinOutcome::Tap);

	}

	#[test]
	fn keys_pressed_when_no_windows_key_is_down_change_nothing() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(0x42u32, true), (0x42u32, false), (VK_LWIN, true), (VK_LWIN, false)]);
		assert_eq!(R[3], WinOutcome::Tap);

	}

	#[test]
	fn a_hold_seen_only_while_the_layer_stood_down_is_never_a_tap_and_its_auto_repeat_does_not_arm_the_machine() {

		let mut M = WinMachine::new();
		M.feed(VK_LWIN, true, false, false);
		M.observe_unseen(VK_LWIN, true, false);
		M.observe_unseen(0x42u32, true, false);
		assert!(M.any_down());
		assert_eq!(M.feed(VK_LWIN, true, false, false), WinOutcome::Nothing);
		assert_eq!(M.feed(VK_LWIN, false, false, false), WinOutcome::Nothing);
		assert!(!M.any_down());
		assert_eq!(run(&mut M, &[(VK_LWIN, true), (VK_LWIN, false)])[1], WinOutcome::Tap);
		let mut U = WinMachine::new();
		U.observe_unseen(VK_RWIN, true, false);
		U.observe_unseen(VK_RWIN, false, false);
		assert!(!U.any_down());
		U.observe_unseen(VK_RWIN, true, true);
		assert!(!U.any_down());

	}

	#[test]
	fn a_key_another_program_sends_during_the_hold_makes_it_a_chord() {

		let mut M = WinMachine::new();
		assert_eq!(M.feed(VK_LWIN, true, false, false), WinOutcome::Nothing);
		assert_eq!(M.feed(0xE8, true, true, false), WinOutcome::Nothing);
		assert_eq!(M.feed(0xE8, false, true, false), WinOutcome::Nothing);
		assert_eq!(M.feed(VK_LWIN, false, false, false), WinOutcome::Nothing);
		assert_eq!(M.feed(0xE8, true, true, false), WinOutcome::Nothing);
		assert_eq!(run(&mut M, &[(VK_LWIN, true), (VK_LWIN, false)])[1], WinOutcome::Tap);

	}

	#[test]
	fn the_machine_is_plain_copy_data() {

		fn is_copy<T: Copy>() {}
		is_copy::<WinMachine>();

	}

	const KEY_E: u32 = VK_E;
	const KEY_D: u32 = VK_D;

	#[test]
	fn win_and_e_is_a_chord_of_ours_and_the_release_is_no_tap() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (KEY_E, true), (KEY_E, false), (VK_LWIN, false)]);
		assert_eq!(R, vec![WinOutcome::Nothing, WinOutcome::Combo(Combo::Explorer), WinOutcome::Nothing, WinOutcome::Nothing], "no Start after a chord");
		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_RWIN, true), (KEY_D, true), (KEY_D, false), (VK_RWIN, false)]);
		assert_eq!(R[1], WinOutcome::Combo(Combo::Desktop));
		assert_eq!(R[3], WinOutcome::Nothing);

	}

	#[test]
	fn the_auto_repeat_of_the_chords_key_is_not_a_second_chord_but_pressing_it_again_is() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (KEY_E, true), (KEY_E, true), (KEY_E, true), (KEY_E, false), (KEY_E, true), (KEY_E, false), (VK_LWIN, false)]);
		let Chords = R.iter().filter(|O| matches!(O, WinOutcome::Combo(_))).count();
		assert_eq!(Chords, 2, "{R:?}");
		assert_eq!(R[2], WinOutcome::Nothing);
		assert_eq!(R[3], WinOutcome::Nothing);

	}

	#[test]
	fn a_second_chord_of_ours_with_the_windows_key_still_held_is_taken_too() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (KEY_E, true), (KEY_E, false), (KEY_D, true), (KEY_D, false), (VK_LWIN, false)]);
		assert_eq!(R[1], WinOutcome::Combo(Combo::Explorer));
		assert_eq!(R[3], WinOutcome::Combo(Combo::Desktop));
		assert_eq!(R[5], WinOutcome::Nothing);

	}

	#[test]
	fn any_other_key_first_spoils_the_chord_and_it_stays_spoiled_until_the_windows_key_is_up() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (0x42u32, true), (0x42u32, false), (KEY_E, true), (KEY_E, false), (VK_LWIN, false)]);
		assert!(R.iter().all(|o| *o == WinOutcome::Nothing), "Win+A+E is Windows' business: {R:?}");
		assert_eq!(run(&mut M, &[(VK_LWIN, true), (KEY_E, true)])[1], WinOutcome::Combo(Combo::Explorer));

	}

	#[test]
	fn modifiers_and_both_windows_keys_and_programs_keys_are_never_our_chord() {

		let mut M = WinMachine::new();
		M.feed(VK_LWIN, true, false, true);
		assert_eq!(M.feed(KEY_E, true, false, true), WinOutcome::Nothing);
		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (0xA0, true), (KEY_E, true)]);
		assert_eq!(R[2], WinOutcome::Nothing, "Win+Shift+E");
		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (VK_RWIN, true), (KEY_E, true)]);
		assert_eq!(R[2], WinOutcome::Nothing);
		let mut M = WinMachine::new();
		M.feed(VK_LWIN, true, false, false);
		assert_eq!(M.feed(KEY_E, true, true, false), WinOutcome::Nothing);
		assert_eq!(WinMachine::new().feed(KEY_E, true, false, false), WinOutcome::Nothing);

	}

	#[test]
	fn a_hold_seen_only_while_the_layer_stood_down_has_no_chord() {

		let mut M = WinMachine::new();
		M.feed(VK_LWIN, true, false, false);
		M.observe_unseen(VK_LWIN, true, false);
		assert_eq!(M.feed(KEY_E, true, false, false), WinOutcome::Nothing);
		let mut s = WinMachine::seeded(true, false);
		assert_eq!(s.feed(KEY_E, true, false, false), WinOutcome::Nothing, "a key already down when the hook came up");

	}

	const KEY_S: u32 = VK_S;

	fn feed_snip(M: &mut WinMachine, Events: &[(u32, bool)]) -> Vec<WinOutcome> {

		let mut Shift = false;
		Events
			.iter()
			.map(|(Vk, Down)| {
				let Before = Shift;
				if is_shift(*Vk) {
					Shift = *Down;
				}
				let Held = if is_shift(*Vk) { Before } else { Shift };
				M.feed_ex(*Vk, *Down, false, Held, Held, false)
			})
			.collect()

	}

	#[test]
	fn win_then_shift_then_s_is_the_snip_and_the_release_is_no_tap() {

		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LWIN, true), (VK_LSHIFT, true), (KEY_S, true), (KEY_S, false), (VK_LSHIFT, false), (VK_LWIN, false)]);
		assert_eq!(R[2], WinOutcome::Combo(Combo::Snip), "{R:?}");
		assert_eq!(R.iter().filter(|o| **o != WinOutcome::Nothing).count(), 1, "nothing else is said, and no Start after the chord");
		assert!(!M.any_down());

	}

	#[test]
	fn shift_first_then_win_then_s_is_the_snip_too() {

		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LSHIFT, true), (VK_RWIN, true), (KEY_S, true), (KEY_S, false)]);
		assert_eq!(R[2], WinOutcome::Combo(Combo::Snip), "{R:?}");

	}

	#[test]
	fn either_shift_and_either_windows_key_will_do() {
		for (Win, Shift) in [(VK_LWIN, VK_LSHIFT), (VK_LWIN, VK_RSHIFT), (VK_RWIN, VK_LSHIFT), (VK_RWIN, VK_RSHIFT), (VK_LWIN, VK_SHIFT)] {
			let mut M = WinMachine::new();
			let R = feed_snip(&mut M, &[(Win, true), (Shift, true), (KEY_S, true)]);
			assert_eq!(R[2], WinOutcome::Combo(Combo::Snip), "{Win:#x} {Shift:#x}");
		}
	}

	#[test]
	fn win_and_a_or_n_are_the_dock_panels_chords() {
		for (Key, Combo) in [(VK_A, Combo::ControlCentre), (VK_N, Combo::Notifications)] {
			let mut M = WinMachine::new();
			let R = M.feed(VK_LWIN, true, false, false);
			assert_eq!(R, WinOutcome::Nothing);
			assert_eq!(M.feed(Key, true, false, false), WinOutcome::Combo(Combo), "{Key:#x}");
		}
	}

	#[test]
	fn win_and_s_or_q_without_shift_is_the_search_not_the_snip() {
		for Key in [KEY_S, VK_Q] {
			let mut M = WinMachine::new();
			let R = feed_snip(&mut M, &[(VK_LWIN, true), (Key, true), (Key, false), (VK_LWIN, false)]);
			assert_eq!(R, vec![WinOutcome::Nothing, WinOutcome::Combo(Combo::Search), WinOutcome::Nothing, WinOutcome::Nothing], "{Key:#x}");
		}
	}

	#[test]
	fn a_shift_let_go_before_s_makes_it_windows_business() {

		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LWIN, true), (VK_LSHIFT, true), (VK_LSHIFT, false), (KEY_S, true)]);
		assert_eq!(R[3], WinOutcome::Nothing);

	}

	#[test]
	fn another_key_or_a_ctrl_or_an_alt_anywhere_spoils_the_chord() {

		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LWIN, true), (VK_LSHIFT, true), (0x42u32, true), (0x42u32, false), (KEY_S, true)]);
		assert_eq!(R[4], WinOutcome::Nothing);
		let mut M = WinMachine::new();
		M.feed_ex(VK_LWIN, true, false, true, false, false);
		assert_eq!(M.feed_ex(VK_LSHIFT, true, false, true, false, false), WinOutcome::Nothing);
		assert_eq!(M.feed_ex(KEY_S, true, false, true, false, false), WinOutcome::Nothing);
		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LWIN, true), (0xA2, true), (VK_LSHIFT, true), (KEY_S, true)]);
		assert_eq!(R[3], WinOutcome::Nothing);
		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LWIN, true), (VK_RWIN, true), (VK_LSHIFT, true), (KEY_S, true)]);
		assert_eq!(R[3], WinOutcome::Nothing);
		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LSHIFT, true), (KEY_S, true)]);
		assert!(R.iter().all(|o| *o == WinOutcome::Nothing));

	}

	#[test]
	fn the_auto_repeat_of_s_is_not_a_second_snip_but_pressing_it_again_is() {

		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LWIN, true), (VK_LSHIFT, true), (KEY_S, true), (KEY_S, true), (KEY_S, true), (KEY_S, false), (KEY_S, true), (KEY_S, false)]);
		assert_eq!(R.iter().filter(|o| matches!(o, WinOutcome::Combo(Combo::Snip))).count(), 2, "{R:?}");
		assert_eq!(R[3], WinOutcome::Nothing);

	}

	#[test]
	fn win_shift_e_is_still_windows_business_and_win_e_is_still_ours() {

		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LWIN, true), (VK_LSHIFT, true), (KEY_E, true)]);
		assert_eq!(R[2], WinOutcome::Nothing, "Win+Shift+E");
		let mut M = WinMachine::new();
		feed_snip(&mut M, &[(VK_LWIN, true), (VK_LSHIFT, true), (KEY_S, true), (KEY_S, false), (VK_LSHIFT, false), (VK_LWIN, false)]);
		let R = feed_snip(&mut M, &[(VK_LWIN, true), (KEY_E, true)]);
		assert_eq!(R[1], WinOutcome::Combo(Combo::Explorer));

	}

	#[test]
	fn a_hold_seen_only_while_the_layer_stood_down_has_no_snip() {

		let mut M = WinMachine::new();
		M.feed_ex(VK_LWIN, true, false, false, false, false);
		M.observe_unseen(VK_LWIN, true, false);
		assert_eq!(M.feed_ex(KEY_S, true, false, true, true, false), WinOutcome::Nothing);
		let mut s = WinMachine::seeded(true, false);
		assert_eq!(s.feed_ex(KEY_S, true, false, true, true, false), WinOutcome::Nothing, "a key already down when the hook came up");

	}

	#[test]
	fn an_event_a_program_sent_is_never_the_snip() {

		let mut M = WinMachine::new();
		M.feed_ex(VK_LWIN, true, false, false, false, false);
		M.feed_ex(VK_LSHIFT, true, false, false, false, false);
		assert_eq!(M.feed_ex(KEY_S, true, true, true, true, false), WinOutcome::Nothing);

	}

	#[test]
	fn win_and_r_is_a_chord_of_ours_and_the_release_is_no_tap() {

		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_LWIN, true), (VK_R, true), (VK_R, true), (VK_R, false), (VK_LWIN, false)]);
		assert_eq!(R, vec![WinOutcome::Nothing, WinOutcome::Combo(Combo::Run), WinOutcome::Nothing, WinOutcome::Nothing, WinOutcome::Nothing]);
		let mut M = WinMachine::new();
		let R = run(&mut M, &[(VK_RWIN, true), (VK_R, true), (VK_R, false), (VK_RWIN, false)]);
		assert_eq!(R[1], WinOutcome::Combo(Combo::Run));
		assert_eq!(R[3], WinOutcome::Nothing);
		let mut M = WinMachine::new();
		let R = feed_snip(&mut M, &[(VK_LWIN, true), (VK_LSHIFT, true), (VK_R, true)]);
		assert_eq!(R[2], WinOutcome::Nothing);

	}

	#[test]
	fn win_space_is_a_chord_only_while_the_shell_keys_are_ours() {

		let mut M = WinMachine::new();
		assert_eq!(M.feed_ex(VK_LWIN, true, false, false, false, true), WinOutcome::Nothing);
		assert_eq!(M.feed_ex(VK_SPACE, true, false, false, false, true), WinOutcome::Combo(Combo::NextLayout));
		assert_eq!(M.feed_ex(VK_SPACE, true, false, false, false, true), WinOutcome::Nothing, "an auto-repeat");
		assert_eq!(M.feed_ex(VK_SPACE, false, false, false, false, true), WinOutcome::Nothing);
		assert_eq!(M.feed_ex(VK_SPACE, true, false, false, false, true), WinOutcome::Combo(Combo::NextLayout));
		let mut e = WinMachine::new();
		e.feed_ex(VK_LWIN, true, false, false, false, false);
		assert_eq!(e.feed_ex(VK_SPACE, true, false, false, false, false), WinOutcome::Nothing);

	}

	#[test]
	fn a_non_win_key_release_while_win_is_held_spoils_tap_when_press_was_swallowed() {

		let mut M = WinMachine::new();
		assert_eq!(M.feed(VK_LWIN, true, false, false), WinOutcome::Nothing);
		assert_eq!(M.feed(VK_SPACE, false, false, false), WinOutcome::Nothing);
		assert_eq!(M.feed(VK_LWIN, false, false, false), WinOutcome::Nothing);
		assert_eq!(run(&mut M, &[(VK_LWIN, true), (VK_LWIN, false)]), vec![WinOutcome::Nothing, WinOutcome::Tap]);

	}

	#[test]
	fn an_injected_dummy_key_up_or_down_while_win_is_held_spoils_tap() {

		let mut M = WinMachine::new();
		assert_eq!(M.feed(VK_LWIN, true, false, false), WinOutcome::Nothing);
		assert_eq!(M.feed(0xFF, false, true, false), WinOutcome::Nothing);
		assert_eq!(M.feed(VK_LWIN, false, false, false), WinOutcome::Nothing);

		let mut M2 = WinMachine::new();
		assert_eq!(M2.feed(VK_LWIN, true, false, false), WinOutcome::Nothing);
		assert_eq!(M2.feed(0x11, true, true, false), WinOutcome::Nothing);
		assert_eq!(M2.feed(0x11, false, true, false), WinOutcome::Nothing);
		assert_eq!(M2.feed(VK_LWIN, false, false, false), WinOutcome::Nothing);

		assert_eq!(run(&mut M, &[(VK_LWIN, true), (VK_LWIN, false)]), vec![WinOutcome::Nothing, WinOutcome::Tap]);

	}
}
