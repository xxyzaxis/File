pub const VK_RETURN: u32 = 0x0D;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_SPACE: u32 = 0x20;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_F5: u32 = 0x74;
pub const VK_F11: u32 = 0x7A;

pub const HOLD_CLOSE_MS: u64 = 750;
pub const GUARD_MS: u64 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookKey { Space, Enter, Escape, Up, Down, Left, Right, F5, F11 }

impl LookKey {
	pub fn from_vk(Vk: u32) -> Option<LookKey> {
		Some(match Vk {
			VK_SPACE => LookKey::Space,
			VK_RETURN => LookKey::Enter,
			VK_ESCAPE => LookKey::Escape,
			VK_UP => LookKey::Up,
			VK_DOWN => LookKey::Down,
			VK_LEFT => LookKey::Left,
			VK_RIGHT => LookKey::Right,
			VK_F5 => LookKey::F5,
			VK_F11 => LookKey::F11,
			_ => return None,
		})
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookAction { Toggle, RunAndClose, Close, Reload, Fullscreen, SelectionMoved }

#[derive(Debug, Default)]
pub struct KeyGate {
	last_invalid: Option<u64>,
	space_down: Option<u64>,
	used: bool,
}

impl KeyGate {
	pub fn new() -> KeyGate { KeyGate::default() }

	pub fn foreground_changed(&mut self) { self.last_invalid = None; }

	pub fn space_held(&self) -> bool { self.space_down.is_some() }

	pub fn pointer_used(&mut self) {
		if self.space_down.is_some() {
			self.used = true;
		}
	}

	pub fn on_key(&mut self, Vk: u32, Down: bool, Modifiers: bool, NowMs: u64, TargetOk: bool) -> Option<LookAction> {

		let Some(Key) = LookKey::from_vk(Vk) else {
			if Down { self.last_invalid = Some(NowMs); }
			return None;
		};
		let ReleasedAt = if Key == LookKey::Space && !Down { self.space_down.take() } else { None };
		let Used = if Key == LookKey::Space && !Down { std::mem::take(&mut self.used) } else { false };
		if let Some(T) = self.last_invalid {
			if NowMs.saturating_sub(T) < GUARD_MS { return None; }
			self.last_invalid = None;
		}
		if Modifiers || !TargetOk {
			return None;
		}
		match (Key, Down) {
			(LookKey::Space, true) => {
				if self.space_down.is_some() { return None; }
				self.space_down = Some(NowMs);
				self.used = false;
				Some(LookAction::Toggle)
			}
			(LookKey::Space, false) => {
				let Held = ReleasedAt?;
				(!Used && NowMs.saturating_sub(Held) >= HOLD_CLOSE_MS).then_some(LookAction::Close)
			}
			(LookKey::Enter, true) => Some(LookAction::RunAndClose),
			(LookKey::Escape, false) => Some(LookAction::Close),
			(LookKey::F5, true) => Some(LookAction::Reload),
			(LookKey::F11, true) => Some(LookAction::Fullscreen),
			(LookKey::Up | LookKey::Down | LookKey::Left | LookKey::Right, false) => Some(LookAction::SelectionMoved),
			_ => None,
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test] fn space_toggles() { let mut G = KeyGate::new(); assert_eq!(G.on_key(VK_SPACE, true, false, 0, true), Some(LookAction::Toggle)); assert_eq!(G.on_key(VK_SPACE, false, false, 100, true), None); }
	#[test] fn holding_space_closes_on_release() { let mut G = KeyGate::new(); G.on_key(VK_SPACE, true, false, 0, true); assert_eq!(G.on_key(VK_SPACE, true, false, 300, true), None); assert_eq!(G.on_key(VK_SPACE, false, false, 800, true), Some(LookAction::Close)); }
	#[test] fn space_release_inside_guard_is_not_lost() {

		let mut G = KeyGate::new();
		assert_eq!(G.on_key(VK_SPACE, true, false, 0, true), Some(LookAction::Toggle));
		G.on_key(0x41, true, false, 100, true);
		assert_eq!(G.on_key(VK_SPACE, false, false, 900, true), None);
		assert_eq!(G.on_key(VK_SPACE, true, false, 3000, true), Some(LookAction::Toggle));
		assert_eq!(G.on_key(VK_SPACE, false, false, 3100, true), None);

	}
	#[test] fn using_the_preview_while_holding_space_keeps_it_open() {

		let mut G = KeyGate::new();
		assert_eq!(G.on_key(VK_SPACE, true, false, 0, true), Some(LookAction::Toggle));
		G.pointer_used();
		assert_eq!(G.on_key(VK_SPACE, true, false, 400, true), None, "auto-repeat");
		assert_eq!(G.on_key(VK_SPACE, false, false, 2000, true), None, "the preview stays");
		G.pointer_used();
		assert_eq!(G.on_key(VK_SPACE, true, false, 3000, true), Some(LookAction::Toggle));
		assert_eq!(G.on_key(VK_SPACE, false, false, 3900, true), Some(LookAction::Close));

	}
	#[test] fn typing_guard() { let mut G = KeyGate::new(); assert_eq!(G.on_key(0x41 , true, false, 0, true), None); assert_eq!(G.on_key(VK_SPACE, true, false, 500, true), None); assert_eq!(G.on_key(VK_SPACE, true, false, 1600, true), Some(LookAction::Toggle)); }
	#[test] fn foreground_change_clears_guard() { let mut G = KeyGate::new(); G.on_key(0x41, true, false, 0, true); G.foreground_changed(); assert_eq!(G.on_key(VK_SPACE, true, false, 10, true), Some(LookAction::Toggle)); }
	#[test] fn modifiers_ignored() { let mut G = KeyGate::new(); assert_eq!(G.on_key(VK_SPACE, true, true, 0, true), None); }
	#[test] fn other_keys() { let mut G = KeyGate::new(); assert_eq!(G.on_key(VK_RETURN, true, false, 0, true), Some(LookAction::RunAndClose)); assert_eq!(G.on_key(VK_ESCAPE, false, false, 10, true), Some(LookAction::Close)); assert_eq!(G.on_key(VK_DOWN, false, false, 20, true), Some(LookAction::SelectionMoved)); assert_eq!(G.on_key(VK_F11, true, false, 30, true), Some(LookAction::Fullscreen)); }
	#[test] fn wrong_target() { let mut G = KeyGate::new(); assert_eq!(G.on_key(VK_SPACE, true, false, 0, false), None); }
}
