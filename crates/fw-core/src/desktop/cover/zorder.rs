use super::Hwnd;

pub const HWND_TOP: Hwnd = 0;
pub const HWND_BOTTOM: Hwnd = 1;
pub const HWND_TOPMOST: Hwnd = -1;
pub const HWND_NOTOPMOST: Hwnd = -2;

pub const SWP_NOZORDER: u32 = 0x0004;
pub const SWP_HIDEWINDOW: u32 = 0x0080;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Neighbour {
	pub hwnd: Hwnd,
	pub topmost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Desktop {
	pub window: Option<Hwnd>,
	pub above: Option<Neighbour>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PosChange {
	pub me: Hwnd,
	pub me_topmost: bool,
	pub flags: u32,
	pub raised: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
	Keep,
	KeepOrder,
	InsertAfter(Hwnd),
}

pub fn target(Me: Hwnd, MeTopmost: bool, Desktop: &Desktop, Raised: bool) -> Option<Hwnd> {

	if Raised {
		return Some(HWND_TOP);
	}
	if Desktop.window.is_none() {
		return Some(HWND_BOTTOM);
	}
	match Desktop.above {
		None => Some(if MeTopmost { HWND_NOTOPMOST } else { HWND_TOP }),
		Some(N) if N.hwnd == Me && !MeTopmost => None,
		Some(N) if N.topmost => Some(if MeTopmost { HWND_NOTOPMOST } else { HWND_TOP }),
		Some(N) => Some(N.hwnd),
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Foreground {
	pub ours: bool,
	pub shell: bool,
	pub minimized: bool,
}

pub const RAISE_GRACE_MS: u64 = 1_000;

pub fn raise_ends(Fg: Option<Foreground>, MsSinceRaise: u64) -> bool {
	MsSinceRaise >= RAISE_GRACE_MS && Fg.is_some_and(|F| !F.ours && !F.shell && !F.minimized)
}

pub fn on_pos_changing(C: &PosChange, Desktop: &Desktop) -> Verdict {

	if C.flags & (SWP_NOZORDER | SWP_HIDEWINDOW) != 0 {
		return Verdict::Keep;
	}
	match target(C.me, C.me_topmost, Desktop, C.raised) {
		None => Verdict::KeepOrder,
		Some(After) => Verdict::InsertAfter(After),
	}

}

pub fn is_in_place(Order: &[Hwnd], Mine: &[Hwnd], Desktop: Option<Hwnd>) -> bool {

	let Present: Vec<Hwnd> = Mine.iter().copied().filter(|M| Order.contains(M)).collect();
	if Present.is_empty() {
		return true;
	}
	let End = match Desktop {
		Some(D) => match Order.iter().position(|W| *W == D) {
			Some(I) => I,
			None => return true,
		},
		None => Order.len(),
	};
	if Present.len() > End {
		return false;
	}
	Order[End - Present.len()..End].iter().all(|W| Present.contains(W))

}

#[cfg(test)]
mod tests {
	use super::*;

	const ME: Hwnd = 100;
	const OTHER: Hwnd = 101;
	const DESKTOP: Hwnd = 7;

	fn desk(Above: Option<(Hwnd, bool)>) -> Desktop {
		Desktop { window: Some(DESKTOP), above: Above.map(|(Hwnd, Topmost)| Neighbour { hwnd: Hwnd, topmost: Topmost }) }
	}
	fn change(Flags: u32, Topmost: bool, Raised: bool) -> PosChange {
		PosChange { me: ME, me_topmost: Topmost, flags: Flags, raised: Raised }
	}

	#[test]
	fn a_window_is_put_behind_the_window_that_is_above_the_desktop_not_behind_the_desktop() {

		assert_eq!(on_pos_changing(&change(0, false, false), &desk(Some((50, false)))), Verdict::InsertAfter(50));
		assert_eq!(on_pos_changing(&change(0, false, false), &desk(Some((OTHER, false)))), Verdict::InsertAfter(OTHER));

	}

	#[test]
	fn a_request_to_rise_is_turned_into_staying_where_we_are() {
		assert_eq!(on_pos_changing(&change(0, false, false), &desk(Some((ME, false)))), Verdict::KeepOrder);
	}

	#[test]
	fn a_request_that_does_not_touch_the_order_or_hides_the_window_passes() {

		assert_eq!(on_pos_changing(&change(SWP_NOZORDER, false, false), &desk(Some((50, false)))), Verdict::Keep);
		assert_eq!(on_pos_changing(&change(SWP_HIDEWINDOW, false, false), &desk(Some((50, false)))), Verdict::Keep);
		assert_eq!(on_pos_changing(&change(SWP_NOZORDER | 0x0010, true, false), &desk(None)), Verdict::Keep);

	}

	#[test]
	fn behind_a_topmost_neighbour_the_window_must_not_become_topmost() {
		assert_eq!(on_pos_changing(&change(0, false, false), &desk(Some((50, true)))), Verdict::InsertAfter(HWND_TOP));
	}

	#[test]
	fn a_window_that_starts_topmost_is_brought_down_even_when_it_is_the_neighbour() {

		assert_eq!(on_pos_changing(&change(0, true, false), &desk(Some((ME, true)))), Verdict::InsertAfter(HWND_NOTOPMOST));
		assert_eq!(on_pos_changing(&change(0, true, false), &desk(Some((50, false)))), Verdict::InsertAfter(50), "behind a non-topmost window the topmost style goes");

	}

	#[test]
	fn nothing_above_the_desktop_means_the_top() {
		assert_eq!(on_pos_changing(&change(0, false, false), &desk(None)), Verdict::InsertAfter(HWND_TOP));
	}

	#[test]
	fn without_a_shell_window_the_bottom() {
		assert_eq!(on_pos_changing(&change(0, false, false), &Desktop { window: None, above: None }), Verdict::InsertAfter(HWND_BOTTOM));
	}

	#[test]
	fn while_the_desktop_is_shown_the_window_goes_to_the_top() {
		assert_eq!(on_pos_changing(&change(0, false, true), &desk(Some((50, false)))), Verdict::InsertAfter(HWND_TOP));
	}

	#[test]
	fn show_desktop_ends_when_a_program_comes_to_the_front_and_not_before_or_for_anything_else() {

		let Program = Foreground { ours: false, shell: false, minimized: false };
		assert!(raise_ends(Some(Program), RAISE_GRACE_MS), "a program is in front: the user is back at work");
		assert!(!raise_ends(Some(Program), RAISE_GRACE_MS - 1), "inside the grace period the foreground is still settling");
		assert!(!raise_ends(Some(Foreground { shell: true, ..Program }), 60_000), "the desktop or the taskbar in front is Show Desktop itself");
		assert!(!raise_ends(Some(Foreground { ours: true, ..Program }), 60_000), "the dock or a panel of ours in front does not end it");
		assert!(!raise_ends(Some(Foreground { minimized: true, ..Program }), 60_000), "a window that is minimized is not in front");
		assert!(!raise_ends(None, 60_000), "nothing in front, or unreadable: stay as we are");

	}

	#[test]
	fn the_band_check() {

		let Mine = [11, 12];
		assert!(is_in_place(&[1, 50, 51, 11, 12, DESKTOP], &Mine, Some(DESKTOP)));
		assert!(is_in_place(&[1, 50, 51, 12, 11, DESKTOP], &Mine, Some(DESKTOP)), "their order among themselves does not matter");
		assert!(!is_in_place(&[1, 11, 50, 51, 12, DESKTOP], &Mine, Some(DESKTOP)));
		assert!(!is_in_place(&[1, DESKTOP, 11, 12], &Mine, Some(DESKTOP)));
		assert!(!is_in_place(&[1, 11, 12, 50, DESKTOP], &Mine, Some(DESKTOP)));
		assert!(is_in_place(&[11, 12, DESKTOP, 50], &Mine, Some(DESKTOP)));

	}

	#[test]
	fn the_band_check_leaves_out_what_is_not_there_and_has_no_opinion_without_a_desktop_window_in_the_list() {

		assert!(is_in_place(&[1, 50], &[11], Some(DESKTOP)), "none of ours is visible");
		assert!(is_in_place(&[1, 50, 11, 12], &[11, 12], Some(DESKTOP)), "the desktop window is not among the visible ones");
		assert!(is_in_place(&[1, 11, DESKTOP], &[11, 12], Some(DESKTOP)), "a window of ours that is hidden is not judged");
		assert!(is_in_place(&[1, 50, 11, 12], &[11, 12], None));
		assert!(!is_in_place(&[1, 11, 12, 50], &[11, 12], None));

	}

	#[derive(Clone, Debug)]
	struct Stack {
		w: Vec<(Hwnd, bool)>,
	}

	impl Stack {
		fn order(&self) -> Vec<Hwnd> {
			self.w.iter().map(|(H, _)| *H).collect()
		}
		fn first_non_topmost(&self) -> usize {
			self.w.iter().position(|(_, T)| !*T).unwrap_or(self.w.len())
		}
		fn desktop_view(&self) -> Desktop {

			let I = self.w.iter().position(|(H, _)| *H == DESKTOP);
			Desktop { window: I.map(|_| DESKTOP), above: I.and_then(|I| I.checked_sub(1)).map(|J| Neighbour { hwnd: self.w[J].0, topmost: self.w[J].1 }) }

		}
		fn set_pos(&mut self, H: Hwnd, After: Hwnd) {

			let I = self.w.iter().position(|(X, _)| *X == H).unwrap();
			let WasTopmost = self.w[I].1;
			if After == HWND_NOTOPMOST && !WasTopmost {
				return;
			}
			self.w.remove(I);
			match After {
				HWND_TOP => {
					let At = if WasTopmost { 0 } else { self.first_non_topmost() };
					self.w.insert(At, (H, WasTopmost));
				}
				HWND_BOTTOM => self.w.push((H, false)),
				HWND_TOPMOST => self.w.insert(0, (H, true)),
				HWND_NOTOPMOST => {
					let At = self.first_non_topmost();
					self.w.insert(At, (H, false));
				}
				X => {
					let J = self.w.iter().position(|(Y, _)| *Y == X).unwrap();
					let Topmost = self.w[J].1;
					self.w.insert(J + 1, (H, Topmost));
				}
			}

		}
		fn ask(&mut self, Me: Hwnd, Requested: Hwnd, Raised: bool) {

			let MeTopmost = self.w.iter().find(|(H, _)| *H == Me).unwrap().1;
			let C = PosChange { me: Me, me_topmost: MeTopmost, flags: 0, raised: Raised };
			match on_pos_changing(&C, &self.desktop_view()) {
				Verdict::Keep => self.set_pos(Me, Requested),
				Verdict::KeepOrder => {}
				Verdict::InsertAfter(A) => self.set_pos(Me, A),
			}

		}
	}

	fn start() -> Stack {
		Stack { w: vec![(1, true), (11, true), (12, true), (50, false), (51, false), (DESKTOP, false)] }
	}

	#[test]
	fn two_new_topmost_pop_ups_end_up_directly_above_the_desktop_and_below_the_programs() {

		let mut S = start();
		S.ask(11, HWND_TOP, false);
		S.ask(12, HWND_TOP, false);
		assert_eq!(S.order(), [1, 50, 51, 11, 12, DESKTOP]);
		let Order = S.order();
		assert!(is_in_place(&Order, &[11, 12], Some(DESKTOP)), "{Order:?}");
		assert_eq!(Order[0], 1, "the taskbar is still on top");
		assert!(S.w.iter().all(|(h, t)| !(*h == 11 || *h == 12) || !*t), "neither is topmost any more");

	}

	#[test]
	fn nothing_asked_of_the_window_can_raise_it_above_a_program() {

		let mut S = start();
		S.ask(11, HWND_TOP, false);
		S.ask(12, HWND_TOP, false);
		for Requested in [HWND_TOP, HWND_TOPMOST, HWND_NOTOPMOST, 50, 51, 1] {
			S.ask(11, Requested, false);
			S.ask(12, Requested, false);
			assert!(is_in_place(&S.order(), &[11, 12], Some(DESKTOP)), "after asking for {Requested}: {:?}", S.order());
		}

	}

	#[test]
	fn show_desktop_leaves_the_windows_under_the_desktop_and_one_look_puts_them_back() {

		let mut S = start();
		S.ask(11, HWND_TOP, false);
		S.ask(12, HWND_TOP, false);
		S.w.retain(|(H, _)| *H != 50 && *H != 51);
		S.set_pos(DESKTOP, HWND_TOP);
		assert_eq!(S.order(), [1, DESKTOP, 11, 12]);
		assert!(!is_in_place(&S.order(), &[11, 12], Some(DESKTOP)));
		S.ask(11, HWND_TOP, false);
		S.ask(12, HWND_TOP, false);
		assert_eq!(S.order(), [1, 11, 12, DESKTOP]);
		assert!(is_in_place(&S.order(), &[11, 12], Some(DESKTOP)));

	}

	#[test]
	fn a_window_that_is_not_topmost_is_never_sent_to_notopmost_because_windows_ignores_that() {

		assert_eq!(target(ME, false, &desk(Some((50, true))), false), Some(HWND_TOP));
		assert_eq!(target(ME, false, &desk(None), false), Some(HWND_TOP));
		assert_eq!(target(ME, true, &desk(Some((50, true))), false), Some(HWND_NOTOPMOST));
		assert_eq!(target(ME, true, &desk(None), false), Some(HWND_NOTOPMOST));

	}

	#[test]
	fn the_model_does_what_windows_does_with_notopmost() {

		let mut S = Stack { w: vec![(1, true), (50, false), (11, false), (DESKTOP, false)] };
		S.set_pos(11, HWND_NOTOPMOST);
		assert_eq!(S.order(), [1, 50, 11, DESKTOP], "no effect on a window that is not topmost");
		let mut T = Stack { w: vec![(1, true), (11, true), (50, false), (DESKTOP, false)] };
		T.set_pos(11, HWND_NOTOPMOST);
		assert_eq!(T.order(), [1, 11, 50, DESKTOP], "a topmost window becomes non-topmost at the top of the band");
		assert!(!T.w[1].1);

	}

	#[test]
	fn when_the_desktop_goes_back_down_the_programs_that_come_back_are_above_ours() {

		let mut S = Stack { w: vec![(1, true), (11, false), (12, false), (DESKTOP, false)] };
		S.w.insert(1, (50, false));
		S.w.insert(1, (51, false));
		assert!(is_in_place(&S.order(), &[11, 12], Some(DESKTOP)));
		let mut T = Stack { w: vec![(1, true), (11, false), (50, false), (12, false), (DESKTOP, false)] };
		assert!(!is_in_place(&T.order(), &[11, 12], Some(DESKTOP)));
		T.ask(11, HWND_TOP, false);
		assert_eq!(T.order(), [1, 50, 12, 11, DESKTOP], "behind the window that is above the desktop: 12, which is ours");
		T.ask(12, HWND_TOP, false);
		assert!(is_in_place(&T.order(), &[11, 12], Some(DESKTOP)), "{:?}", T.order());

	}

	#[test]
	fn while_the_desktop_is_shown_a_request_to_rise_is_honoured_and_afterwards_the_band_comes_back() {

		let mut S = start();
		S.ask(11, HWND_TOP, false);
		S.ask(12, HWND_TOP, false);
		S.ask(11, HWND_TOP, true);
		S.ask(12, HWND_TOP, true);
		assert_eq!(S.order()[1..3], [12, 11], "above the programs that could not be minimized");
		S.ask(11, HWND_TOP, false);
		S.ask(12, HWND_TOP, false);
		assert!(is_in_place(&S.order(), &[11, 12], Some(DESKTOP)), "{:?}", S.order());

	}
}
