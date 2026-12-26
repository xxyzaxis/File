use std::sync::Mutex;

use fw_core::desktop::cover::bare::{self, Fix, State};
use fw_core::desktop::cover::zorder;

pub trait CoverZ {
	fn shell_window(&self) -> Option<isize>;
	fn visible_order(&self) -> Vec<isize>;
	fn covers(&self) -> Vec<isize>;
	fn raised(&self) -> bool;
	fn place_all_again(&mut self);
}

#[derive(Debug)]
pub struct ZKeeper {
	state: State,
}

impl ZKeeper {
	pub fn new(state: State) -> ZKeeper {
		ZKeeper { state }
	}

	pub fn state(&self) -> State {
		self.state
	}

	pub fn sync(&mut self, Z: &mut dyn CoverZ) -> (State, bool) {

		let Shell = Z.shell_window();
		let Now = bare::state_of(Shell);
		let Covers = Z.covers();
		let InPlace = Covers.is_empty() || Z.raised() || zorder::is_in_place(&Z.visible_order(), &Covers, Shell);
		let Fix = bare::fix_after(self.state, Now, InPlace);
		let Before = std::mem::replace(&mut self.state, Now);
		if Before != Now {
			log::info!("cover: the shell's desktop window {} - the desktop windows go {}", if Now == State::Bare { "is gone" } else { "is there" }, if Now == State::Bare { "to the bottom" } else { "above it" });
		}
		let Placed = Fix == Fix::PlaceAgain && !Covers.is_empty();
		if Placed {
			Z.place_all_again();
		}
		(Now, Placed)

	}
}

pub struct SystemZ;

impl CoverZ for SystemZ {
	fn shell_window(&self) -> Option<isize> {

		use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
		let H = unsafe { GetShellWindow() };
		(!H.0.is_null()).then_some(H.0 as isize)

	}

	fn visible_order(&self) -> Vec<isize> {
		super::cover::visible_order()
	}

	fn covers(&self) -> Vec<isize> {
		super::cover::all()
	}

	fn raised(&self) -> bool {
		super::cover::is_raised()
	}

	fn place_all_again(&mut self) {
		super::cover::reinsert_all();
	}
}

static KEEPER: Mutex<Option<ZKeeper>> = Mutex::new(None);

fn keeper() -> std::sync::MutexGuard<'static, Option<ZKeeper>> {
	KEEPER.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn begin() {
	*keeper() = Some(ZKeeper::new(bare::state_of(SystemZ.shell_window())));
}

pub fn end() {
	*keeper() = None;
}

pub fn shell_changed() -> bool {

	let mut G = keeper();
	let Some(K) = G.as_mut() else { return false };
	K.sync(&mut SystemZ).1

}

pub fn state_now() -> State {
	bare::state_of(SystemZ.shell_window())
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::desktop::cover::zorder::{HWND_BOTTOM, HWND_TOP};

	struct Fake {
		order: Vec<isize>,
		covers: Vec<isize>,
		shell: Option<isize>,
		raised: bool,
		placed: u32,
	}

	impl Fake {
		fn beside() -> Fake {
			Fake { order: vec![1, 50, 51, 11, 12, 7isize], covers: vec![11, 12], shell: Some(7isize), raised: false, placed: 0 }
		}
		fn explorer_leaves(&mut self) {

			self.order.retain(|W| *W != 7isize);
			self.shell = None;

		}
		fn explorer_returns(&mut self) {

			self.order.insert(1, 7isize);
			self.shell = Some(7isize);

		}
	}

	impl CoverZ for Fake {
		fn shell_window(&self) -> Option<isize> {
			self.shell
		}
		fn visible_order(&self) -> Vec<isize> {
			self.order.clone()
		}
		fn covers(&self) -> Vec<isize> {
			self.covers.clone()
		}
		fn raised(&self) -> bool {
			self.raised
		}
		fn place_all_again(&mut self) {

			self.placed += 1;
			for C in self.covers.clone() {
				let Desktop = zorder::Desktop {
					window: self.shell,
					above: self.shell.and_then(|D| self.order.iter().position(|W| *W == D)).and_then(|I| I.checked_sub(1)).map(|J| zorder::Neighbour { hwnd: self.order[J], topmost: self.order[J] == 1 }),
				};
				let Some(After) = zorder::target(C, false, &Desktop, false) else { continue };
				self.order.retain(|W| *W != C);
				match Some(After) {
					Some(HWND_BOTTOM) => self.order.push(C),
					Some(HWND_TOP) => {
						self.order.insert(1, C);
					}
					Some(X) => {
						let At = self.order.iter().position(|W| *W == X).unwrap() + 1;
						self.order.insert(At, C);
					}
					None => unreachable!(),
				}
			}

		}
	}

	#[test]
	fn nothing_changing_moves_nothing() {

		let mut F = Fake::beside();
		let mut K = ZKeeper::new(State::Beside);
		assert_eq!(K.sync(&mut F), (State::Beside, false));
		assert_eq!(F.placed, 0);

	}

	#[test]
	fn explorer_leaving_puts_the_windows_at_the_bottom_below_every_program() {

		let mut F = Fake::beside();
		let mut K = ZKeeper::new(State::Beside);
		F.explorer_leaves();
		assert_eq!(K.sync(&mut F), (State::Bare, true));
		assert_eq!(F.order.len(), 5);
		let mut Last = F.order[3..].to_vec();
		Last.sort();
		assert_eq!(Last, [11, 12], "ours are the last: {:?}", F.order);
		assert!(F.order[..3].iter().all(|w| !F.covers.contains(w)), "no program is below ours: {:?}", F.order);
		assert_eq!(K.sync(&mut F), (State::Bare, false));
		assert_eq!(F.placed, 1);

	}

	#[test]
	fn explorers_desktop_coming_back_puts_the_windows_directly_above_it_again() {

		let mut F = Fake::beside();
		let mut K = ZKeeper::new(State::Beside);
		F.explorer_leaves();
		K.sync(&mut F);
		F.explorer_returns();
		assert!(!zorder::is_in_place(&F.order, &F.covers, F.shell));
		assert_eq!(K.sync(&mut F), (State::Beside, true));
		assert!(zorder::is_in_place(&F.order, &F.covers, F.shell), "{:?}", F.order);
		assert_eq!(K.state(), State::Beside);
		let D = F.order.iter().position(|W| *W == 7isize).unwrap();
		let Band = &F.order[D - 2..D];
		assert!(Band.contains(&11) && Band.contains(&12), "{:?}", F.order);

	}

	#[test]
	fn show_desktop_with_the_shell_still_there_is_left_alone() {

		let mut F = Fake::beside();
		F.raised = true;
		F.order = vec![1, 11, 12, 7isize];
		let mut K = ZKeeper::new(State::Beside);
		assert_eq!(K.sync(&mut F), (State::Beside, false));

	}

	#[test]
	fn without_cover_windows_nothing_is_placed_but_the_state_is_followed() {

		let mut F = Fake::beside();
		F.covers.clear();
		let mut K = ZKeeper::new(State::Beside);
		F.explorer_leaves();
		assert_eq!(K.sync(&mut F), (State::Bare, false));
		assert_eq!(K.state(), State::Bare);

	}

	#[test]
	fn the_real_state_can_be_read_and_the_real_keeper_is_idle_without_cover_mode() {

		let _ = state_now();
		end();
		assert!(!shell_changed(), "no cover mode: nothing to place");

	}
}
