#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	Tab,
	Grave,
	Left,
	Right,
	Up,
	Down,
	Enter,
	Escape,
	Close,
	Alt,
	Other,
}

impl Key {
	const fn bit(self) -> u16 {
		1 << (self as u16)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInput {
	pub key: Key,
	pub down: bool,
	pub shift: bool,
	pub alt: bool,
	pub injected: bool,
}

impl KeyInput {
	pub const fn down(Key: Key) -> KeyInput {
		KeyInput { key: Key, down: true, shift: false, alt: false, injected: false }
	}
	pub const fn up(Key: Key) -> KeyInput {
		KeyInput { key: Key, down: false, shift: false, alt: false, injected: false }
	}
	pub const fn with_alt(mut self) -> KeyInput {

		self.alt = true;
		self

	}
	pub const fn with_shift(mut self) -> KeyInput {

		self.shift = true;
		self

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
	AllWindows,
	ThisApp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
	Left,
	Right,
	Up,
	Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
	Open { scope: Scope, backwards: bool },
	Step { backwards: bool },
	Move(Dir),
	Choose,
	Cancel,
	Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reaction {
	pub swallow: bool,
	pub effect: Option<Effect>,
	pub mask_alt: bool,
}

impl Reaction {
	const NOTHING: Reaction = Reaction { swallow: false, effect: None, mask_alt: false };
	fn swallowed(Effect: Effect) -> Reaction {
		Reaction { swallow: true, effect: Some(Effect), mask_alt: false }
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
	Closed,
	Open { held: bool },
}

#[derive(Clone, Copy, Debug)]
pub struct Chord {
	state: State,
	swallowed: u16,
	tainted: bool,
}

impl Default for Chord {
	fn default() -> Self {
		Chord::new()
	}
}

impl Chord {
	pub fn new() -> Chord {
		Chord { state: State::Closed, swallowed: 0, tainted: false }
	}

	pub fn is_open(&self) -> bool {
		matches!(self.state, State::Open { .. })
	}

	pub fn open_by_command(&mut self) {
		self.state = State::Open { held: false };
	}

	pub fn closed_elsewhere(&mut self) {
		self.state = State::Closed;
	}

	pub fn is_open_held(&self) -> bool {
		matches!(self.state, State::Open { held: true })
	}

	pub fn holds(&self, Key: Key) -> bool {
		self.swallowed & Key.bit() != 0
	}

	fn swallow_down(&mut self, Key: Key, Alt: bool) {

		self.swallowed |= Key.bit();
		if Alt {
			self.tainted = true;
		}

	}

	pub fn feed(&mut self, K: KeyInput) -> Reaction {

		if K.injected {
			return Reaction::NOTHING;
		}
		if !K.down {
			if K.key == Key::Alt {
				let Mask = std::mem::take(&mut self.tainted);
				let Choose = matches!(self.state, State::Open { held: true });
				if Choose {
					self.state = State::Closed;
				}
				return Reaction { swallow: false, effect: Choose.then_some(Effect::Choose), mask_alt: Mask };
			}
			if self.swallowed & K.key.bit() != 0 {
				self.swallowed &= !K.key.bit();
				return Reaction { swallow: true, ..Reaction::NOTHING };
			}
			return Reaction::NOTHING;
		}
		match self.state {
			State::Closed => {
				let Scope = match K.key {
					Key::Tab if K.alt => Scope::AllWindows,
					Key::Grave if K.alt => Scope::ThisApp,
					_ => return Reaction::NOTHING,
				};
				self.state = State::Open { held: true };
				self.swallow_down(K.key, true);
				Reaction::swallowed(Effect::Open { scope: Scope, backwards: K.shift })
			}
			State::Open { .. } => {
				let Effect = match K.key {
					Key::Tab | Key::Grave => Effect::Step { backwards: K.shift },
					Key::Left => Effect::Move(Dir::Left),
					Key::Right => Effect::Move(Dir::Right),
					Key::Up => Effect::Move(Dir::Up),
					Key::Down => Effect::Move(Dir::Down),
					Key::Enter => Effect::Choose,
					Key::Escape => Effect::Cancel,
					Key::Close => Effect::Close,
					Key::Alt | Key::Other => return Reaction::NOTHING,
				};
				self.swallow_down(K.key, K.alt);
				if matches!(Effect, Effect::Choose | Effect::Cancel) {
					self.state = State::Closed;
				}
				Reaction::swallowed(Effect)
			}
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn fed(C: &mut Chord, Inputs: &[KeyInput]) -> Vec<Reaction> {
		Inputs.iter().map(|I| C.feed(*I)).collect()
	}

	fn alt_tab() -> KeyInput {
		KeyInput::down(Key::Tab).with_alt()
	}

	#[test]
	fn alt_tab_opens_all_windows_and_swallows_the_tab() {

		let mut C = Chord::new();
		let R = C.feed(alt_tab());
		assert_eq!(R.effect, Some(Effect::Open { scope: Scope::AllWindows, backwards: false }));
		assert!(R.swallow);
		assert!(C.is_open());

	}

	#[test]
	fn the_close_key_is_taken_only_while_the_switcher_is_open_and_does_not_end_the_chord() {

		let mut C = Chord::new();
		assert_eq!(C.feed(KeyInput::down(Key::Close).with_alt()), Reaction::NOTHING, "closed: Alt+W is the program's");
		C.feed(alt_tab());
		let R = C.feed(KeyInput::down(Key::Close).with_alt());
		assert_eq!((R.swallow, R.effect), (true, Some(Effect::Close)));
		assert!(C.is_open_held(), "the switcher stays for the next window");
		assert!(C.feed(KeyInput::up(Key::Close).with_alt()).swallow, "the release follows its press");
		assert_eq!(C.feed(KeyInput::down(Key::Close).with_alt()).effect, Some(Effect::Close), "and again");
		assert_eq!(C.feed(KeyInput::up(Key::Alt)).effect, Some(Effect::Choose), "letting Alt go still chooses");

	}

	#[test]
	fn alt_shift_tab_opens_backwards() {

		let mut C = Chord::new();
		let R = C.feed(alt_tab().with_shift());
		assert_eq!(R.effect, Some(Effect::Open { scope: Scope::AllWindows, backwards: true }));

	}

	#[test]
	fn alt_and_the_key_above_tab_opens_the_windows_of_this_app() {

		let mut C = Chord::new();
		let R = C.feed(KeyInput::down(Key::Grave).with_alt());
		assert_eq!(R.effect, Some(Effect::Open { scope: Scope::ThisApp, backwards: false }));

	}

	#[test]
	fn tab_without_alt_does_nothing_when_closed() {

		let mut C = Chord::new();
		let R = C.feed(KeyInput::down(Key::Tab));
		assert_eq!(R, Reaction::NOTHING);
		assert!(!C.is_open());
		assert_eq!(C.feed(KeyInput::down(Key::Other).with_alt()), Reaction::NOTHING);
		assert_eq!(C.feed(KeyInput::down(Key::Enter)), Reaction::NOTHING);

	}

	#[test]
	fn tab_steps_on_while_alt_is_held_and_shift_tab_steps_back() {

		let mut C = Chord::new();
		C.feed(alt_tab());
		C.feed(KeyInput::up(Key::Tab));
		let R = fed(&mut C, &[alt_tab(), alt_tab().with_shift()]);
		assert_eq!(R[0].effect, Some(Effect::Step { backwards: false }));
		assert_eq!(R[1].effect, Some(Effect::Step { backwards: true }));
		assert!(R.iter().all(|R| R.swallow));

	}

	#[test]
	fn the_arrow_keys_move_in_the_grid() {

		let mut C = Chord::new();
		C.feed(alt_tab());
		for (Key, dir) in [(Key::Left, Dir::Left), (Key::Right, Dir::Right), (Key::Up, Dir::Up), (Key::Down, Dir::Down)] {
			let R = C.feed(KeyInput::down(Key).with_alt());
			assert_eq!(R.effect, Some(Effect::Move(dir)));
			assert!(R.swallow);
		}

	}

	#[test]
	fn releasing_alt_chooses_and_closes() {

		let mut C = Chord::new();
		C.feed(alt_tab());
		C.feed(KeyInput::up(Key::Tab));
		let R = C.feed(KeyInput::up(Key::Alt));
		assert_eq!(R.effect, Some(Effect::Choose));
		assert!(!R.swallow, "a modifier's release is never swallowed: the system would think Alt is still down");
		assert!(R.mask_alt, "a Tab was swallowed under Alt: the release needs the mask key");
		assert!(!C.is_open());

	}

	#[test]
	fn enter_chooses_and_escape_cancels_and_both_close() {

		let mut C = Chord::new();
		C.feed(alt_tab());
		let R = C.feed(KeyInput::down(Key::Enter).with_alt());
		assert_eq!(R.effect, Some(Effect::Choose));
		assert!(!C.is_open());
		C.feed(alt_tab());
		let R = C.feed(KeyInput::down(Key::Escape).with_alt());
		assert_eq!(R.effect, Some(Effect::Cancel));
		assert!(!C.is_open());

	}

	#[test]
	fn after_escape_the_alt_release_chooses_nothing_but_is_still_masked() {

		let mut C = Chord::new();
		C.feed(alt_tab());
		C.feed(KeyInput::down(Key::Escape).with_alt());
		let R = C.feed(KeyInput::up(Key::Alt));
		assert_eq!(R.effect, None);
		assert!(R.mask_alt, "the program in front saw Alt go down and will see it come up with nothing between");
		assert!(!C.feed(KeyInput::up(Key::Alt)).mask_alt);

	}

	#[test]
	fn the_release_of_a_swallowed_key_is_swallowed_and_others_are_not() {

		let mut C = Chord::new();
		C.feed(alt_tab());
		assert!(C.feed(KeyInput::up(Key::Tab)).swallow);
		assert!(!C.feed(KeyInput::up(Key::Tab)).swallow, "only once per press");
		assert!(!C.feed(KeyInput::up(Key::Other)).swallow);

	}

	#[test]
	fn a_plain_alt_press_and_release_is_left_alone() {

		let mut C = Chord::new();
		let R = C.feed(KeyInput::down(Key::Alt));
		assert_eq!(R, Reaction::NOTHING);
		let R = C.feed(KeyInput::up(Key::Alt));
		assert_eq!(R, Reaction::NOTHING, "no Tab was swallowed: the program's menu bar behaviour is its own");

	}

	#[test]
	fn injected_events_are_ignored() {

		let mut C = Chord::new();
		let mut I = alt_tab();
		I.injected = true;
		assert_eq!(C.feed(I), Reaction::NOTHING);
		assert!(!C.is_open());
		C.feed(alt_tab());
		let mut Mask = KeyInput::down(Key::Other);
		Mask.injected = true;
		assert_eq!(C.feed(Mask), Reaction::NOTHING);

	}

	#[test]
	fn other_keys_pass_through_while_open() {

		let mut C = Chord::new();
		C.feed(alt_tab());
		assert_eq!(C.feed(KeyInput::down(Key::Other).with_alt()), Reaction::NOTHING);
		assert!(C.is_open());

	}

	#[test]
	fn a_switcher_opened_by_a_command_works_without_alt_and_alt_means_nothing() {

		let mut C = Chord::new();
		C.open_by_command();
		assert!(C.is_open());
		let R = C.feed(KeyInput::down(Key::Tab));
		assert_eq!(R.effect, Some(Effect::Step { backwards: false }));
		let R = C.feed(KeyInput::down(Key::Tab).with_shift());
		assert_eq!(R.effect, Some(Effect::Step { backwards: true }));
		C.feed(KeyInput::down(Key::Alt));
		let R = C.feed(KeyInput::up(Key::Alt));
		assert_eq!(R.effect, None);
		assert!(C.is_open());
		let R = C.feed(KeyInput::down(Key::Enter));
		assert_eq!(R.effect, Some(Effect::Choose));
		assert!(!C.is_open());

	}

	#[test]
	fn closing_by_a_click_resets_the_chord() {

		let mut C = Chord::new();
		C.open_by_command();
		C.closed_elsewhere();
		assert!(!C.is_open());
		assert_eq!(C.feed(KeyInput::down(Key::Tab)), Reaction::NOTHING);

	}

	#[test]
	fn a_second_alt_tab_after_a_full_cycle_opens_again() {

		let mut C = Chord::new();
		for _ in 0..3 {
			let R = C.feed(alt_tab());
			assert!(matches!(R.effect, Some(Effect::Open { .. })));
			C.feed(KeyInput::up(Key::Tab));
			let R = C.feed(KeyInput::up(Key::Alt));
			assert_eq!(R.effect, Some(Effect::Choose));
		}

	}

	#[test]
	fn same_app_key_steps_like_tab_while_open() {

		let mut C = Chord::new();
		C.feed(KeyInput::down(Key::Grave).with_alt());
		let R = C.feed(KeyInput::down(Key::Grave).with_alt().with_shift());
		assert_eq!(R.effect, Some(Effect::Step { backwards: true }));

	}

	#[test]
	fn the_chord_owns_no_heap_block_so_feeding_it_from_a_hook_callback_cannot_allocate() {

		fn is_copy<T: Copy>() {}
		is_copy::<Chord>();
		is_copy::<Reaction>();
		let All = [Key::Tab, Key::Grave, Key::Left, Key::Right, Key::Up, Key::Down, Key::Enter, Key::Escape, Key::Alt, Key::Other];
		let mut Seen = 0u16;
		for K in All {
			assert_eq!(Seen & K.bit(), 0, "{K:?} shares a bit");
			Seen |= K.bit();
		}

	}

	#[test]
	fn a_chord_closed_elsewhere_still_swallows_the_release_of_the_key_it_swallowed() {

		let mut C = Chord::new();
		C.feed(alt_tab());
		C.closed_elsewhere();
		assert!(C.holds(Key::Tab));
		assert!(C.feed(KeyInput::up(Key::Tab)).swallow, "its press never reached the program, so its release must not either");
		assert!(!C.holds(Key::Tab));

	}
}
