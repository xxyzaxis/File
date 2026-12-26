use super::Hwnd;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Win {
	pub hwnd: Hwnd,
	pub visible: bool,
	pub cloaked: bool,
	pub tool_window: bool,
	pub minimizable: bool,
	pub minimized: bool,
	pub ours: bool,
	pub shell: bool,
	pub speck: bool,
}

pub fn is_candidate(W: &Win, Kind: Kind) -> bool {
	W.visible && !W.cloaked && !W.tool_window && (W.minimizable || Kind == Kind::ShowDesktop) && !W.minimized && !W.ours && !W.shell && !W.speck
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
	pub hwnd: Hwnd,
	pub exists: bool,
	pub minimized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	ShowDesktop,
	MinimizeAll,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
	Minimize { windows: Vec<Hwnd>, raise_desktop: bool },
	Restore { windows: Vec<Hwnd>, lower_desktop: bool },
	Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Remembered {
	kind: Kind,
	windows: Vec<Hwnd>,
}

#[derive(Clone, Debug, Default)]
pub struct State {
	current: Option<Remembered>,
}

impl State {
	pub fn showing(&self) -> bool {
		self.current.is_some()
	}

	pub fn remembered(&self) -> &[Hwnd] {
		self.current.as_ref().map_or(&[], |R| &R.windows)
	}

	pub fn minimize(&mut self, Kind: Kind, Z: &[Win]) -> Action {

		let Fresh: Vec<Hwnd> = Z.iter().filter(|W| is_candidate(W, Kind)).map(|W| W.hwnd).collect();
		let RaiseDesktop = Kind == Kind::ShowDesktop;
		match &mut self.current {
			Some(R) => {
				let mut All = Fresh.clone();
				All.extend(R.windows.iter().copied().filter(|H| !Fresh.contains(H)));
				R.windows = All;
				if RaiseDesktop {
					R.kind = Kind::ShowDesktop;
				}
			}
			None => self.current = Some(Remembered { kind: Kind, windows: Fresh.clone() }),
		}
		if Fresh.is_empty() && !RaiseDesktop {
			if self.current.as_ref().is_some_and(|R| R.windows.is_empty()) {
				self.current = None;
			}
			return Action::Nothing;
		}
		Action::Minimize { windows: Fresh, raise_desktop: RaiseDesktop }

	}

	pub fn undo(&mut self, Now: &[Now]) -> Action {

		let Some(R) = self.current.take() else { return Action::Nothing };
		let Windows: Vec<Hwnd> = R
			.windows
			.iter()
			.rev()
			.copied()
			.filter(|H| Now.iter().any(|N| N.hwnd == *H && N.exists && N.minimized))
			.collect();
		Action::Restore { windows: Windows, lower_desktop: R.kind == Kind::ShowDesktop }

	}

	pub fn toggle_show_desktop(&mut self, Z: &[Win], Now: &[Now]) -> Action {
		match &self.current {
			Some(R) if R.kind == Kind::ShowDesktop => {
				let Restored = R.windows.iter().any(|H| Now.iter().any(|N| N.hwnd == *H && N.exists && !N.minimized));
				if Restored {
					self.current = None;
					return self.minimize(Kind::ShowDesktop, Z);
				}
				let AnyMinimized = R.windows.iter().any(|H| Now.iter().any(|N| N.hwnd == *H && N.exists && N.minimized));
				if AnyMinimized || R.windows.is_empty() {
					return self.undo(Now);
				}
				self.current = None;
				self.minimize(Kind::ShowDesktop, Z)
			}
			_ => self.minimize(Kind::ShowDesktop, Z),
		}
	}

	pub fn minimize_all(&mut self, Z: &[Win]) -> Action {
		self.minimize(Kind::MinimizeAll, Z)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn win(H: Hwnd) -> Win {
		Win { hwnd: H, visible: true, cloaked: false, tool_window: false, minimizable: true, minimized: false, ours: false, shell: false, speck: false }
	}
	fn now(List: &[(Hwnd, bool, bool)]) -> Vec<Now> {
		List.iter().map(|(Hwnd, Exists, Minimized)| Now { hwnd: *Hwnd, exists: *Exists, minimized: *Minimized }).collect()
	}

	#[test]
	fn only_windows_that_can_and_should_be_minimized_are() {

		let mut Z = vec![win(1), win(2), win(3), win(4), win(5), win(6), win(7), win(8), win(9)];
		Z[1].visible = false;
		Z[2].cloaked = true;
		Z[3].tool_window = true;
		Z[4].minimizable = false;
		Z[5].minimized = true;
		Z[6].ours = true;
		Z[7].shell = true;
		let mut S = State::default();
		assert_eq!(S.minimize(Kind::MinimizeAll, &Z), Action::Minimize { windows: vec![1, 9], raise_desktop: false });
		assert_eq!(S.remembered(), [1, 9]);

	}

	#[test]
	fn a_window_too_small_to_see_is_left_alone() {

		let mut Z = vec![win(1), win(2)];
		Z[1].speck = true;
		Z[1].minimizable = false;
		let mut S = State::default();
		assert_eq!(S.minimize(Kind::ShowDesktop, &Z), Action::Minimize { windows: vec![1], raise_desktop: true });
		let mut M = State::default();
		Z[1].minimizable = true;
		assert_eq!(M.minimize(Kind::MinimizeAll, &Z), Action::Minimize { windows: vec![1], raise_desktop: false });

	}

	#[test]
	fn show_desktop_also_takes_a_window_without_a_minimize_box_and_minimize_all_does_not() {

		let mut Z = vec![win(1), win(2)];
		Z[1].minimizable = false;
		let mut S = State::default();
		assert_eq!(S.minimize(Kind::ShowDesktop, &Z), Action::Minimize { windows: vec![1, 2], raise_desktop: true });
		let mut M = State::default();
		assert_eq!(M.minimize(Kind::MinimizeAll, &Z), Action::Minimize { windows: vec![1], raise_desktop: false });

	}

	#[test]
	fn show_desktop_minimizes_and_raises_and_the_second_press_restores_bottom_first() {

		let Z = [win(10), win(20), win(30)];
		let mut S = State::default();
		assert_eq!(S.toggle_show_desktop(&Z, &[]), Action::Minimize { windows: vec![10, 20, 30], raise_desktop: true });
		assert!(S.showing());
		let N = now(&[(10, true, true), (20, true, true), (30, true, true)]);
		assert_eq!(S.toggle_show_desktop(&[], &N), Action::Restore { windows: vec![30, 20, 10], lower_desktop: true });
		assert!(!S.showing());
		assert_eq!(S.undo(&N), Action::Nothing, "nothing left to undo");

	}

	#[test]
	fn minimize_all_does_not_raise_the_desktop_and_undo_does_not_lower_it() {

		let Z = [win(10), win(20)];
		let mut S = State::default();
		assert_eq!(S.minimize_all(&Z), Action::Minimize { windows: vec![10, 20], raise_desktop: false });
		let N = now(&[(10, true, true), (20, true, true)]);
		assert_eq!(S.undo(&N), Action::Restore { windows: vec![20, 10], lower_desktop: false });

	}

	#[test]
	fn a_window_the_user_brought_back_or_closed_meanwhile_is_left_alone() {

		let Z = [win(10), win(20), win(30), win(40)];
		let mut S = State::default();
		S.minimize(Kind::MinimizeAll, &Z);
		let N = now(&[(10, true, true), (20, true, false), (30, false, false), (40, true, true)]);
		assert_eq!(S.undo(&N), Action::Restore { windows: vec![40, 10], lower_desktop: false });

	}

	#[test]
	fn windows_that_appeared_in_between_stay_where_they_are() {

		let mut S = State::default();
		S.minimize(Kind::MinimizeAll, &[win(10), win(20)]);
		let N = now(&[(10, true, true), (20, true, true), (99, true, false)]);
		match S.undo(&N) {
			Action::Restore { windows: Windows, .. } => assert!(!Windows.contains(&99)),
			Other => panic!("{Other:?}"),
		}

	}

	#[test]
	fn show_desktop_with_every_window_already_brought_back_shows_the_desktop_again() {

		let mut S = State::default();
		S.toggle_show_desktop(&[win(10), win(20)], &[]);
		let N = now(&[(10, true, false), (20, true, false)]);
		assert_eq!(S.toggle_show_desktop(&[win(10), win(20)], &N), Action::Minimize { windows: vec![10, 20], raise_desktop: true });
		assert!(S.showing());

	}

	#[test]
	fn a_taskbar_restored_window_starts_a_fresh_show_desktop_cycle() {

		let mut S = State::default();
		S.toggle_show_desktop(&[win(10), win(20)], &[]);
		let N = now(&[(10, true, true), (20, true, false)]);
		assert_eq!(S.toggle_show_desktop(&[win(20)], &N), Action::Minimize { windows: vec![20], raise_desktop: true });
		assert_eq!(S.remembered(), [20]);
		assert_eq!(S.toggle_show_desktop(&[], &now(&[(20, true, true)])), Action::Restore { windows: vec![20], lower_desktop: true });

	}

	#[test]
	fn show_desktop_with_nothing_to_minimize_still_raises_the_desktop_and_the_next_press_lowers_it() {

		let mut S = State::default();
		assert_eq!(S.toggle_show_desktop(&[], &[]), Action::Minimize { windows: vec![], raise_desktop: true });
		assert!(S.showing());
		assert_eq!(S.toggle_show_desktop(&[], &[]), Action::Restore { windows: vec![], lower_desktop: true });
		assert!(!S.showing());

	}

	#[test]
	fn minimize_all_with_nothing_to_minimize_does_nothing_and_remembers_nothing() {

		let mut S = State::default();
		assert_eq!(S.minimize_all(&[]), Action::Nothing);
		assert!(!S.showing());

	}

	#[test]
	fn show_desktop_after_minimize_all_raises_and_restores_everything_in_one_undo() {

		let mut S = State::default();
		S.minimize_all(&[win(10), win(20)]);
		assert_eq!(S.toggle_show_desktop(&[win(30)], &now(&[(10, true, true), (20, true, true)])), Action::Minimize { windows: vec![30], raise_desktop: true });
		assert_eq!(S.remembered(), [30, 10, 20]);
		let N = now(&[(10, true, true), (20, true, true), (30, true, true)]);
		assert_eq!(S.undo(&N), Action::Restore { windows: vec![20, 10, 30], lower_desktop: true });

	}
}
