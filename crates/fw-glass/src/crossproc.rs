use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, RECT};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GCW_ATOM, GetClassLongPtrW, GetPropW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, RemovePropW, SetPropW};
use windows::core::{BOOL, w};

use super::geom::Rc;

macro_rules! prop {
	() => {
		w!("foldwick.glass.v1")
	};
}

pub(super) const SCAN_EVERY: Duration = Duration::from_millis(100);

pub(super) const HOLD: Duration = Duration::from_millis(250);

pub(crate) fn mark(Hwnd: isize, On: bool) {
	unsafe {
		let H = HWND(Hwnd as *mut _);
		let mut Pid = 0u32;
		if Hwnd == 0 || GetWindowThreadProcessId(H, Some(&mut Pid)) == 0 || Pid != GetCurrentProcessId() {
			return;
		}
		if On {
			let _ = SetPropW(H, prop!(), Some(HANDLE(Pid as usize as *mut _)));
		} else {
			let _ = RemovePropW(H, prop!());
		}
	}
}

pub(super) fn is_marked(H: HWND) -> bool {
	unsafe { !GetPropW(H, prop!()).is_invalid() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Entry {
	pub hwnd: isize,
	pub mine: bool,
	pub rect: Rc,
}

pub(super) fn foreign_above(Order: &[Entry], Margin: i32) -> BTreeSet<isize> {

	let Grow = |R: Rc| Rc::new(R.l.saturating_sub(Margin), R.t.saturating_sub(Margin), R.r.saturating_add(Margin), R.b.saturating_add(Margin));
	let mut Out = BTreeSet::new();
	for (I, E) in Order.iter().enumerate().filter(|(_, E)| !E.mine) {
		let Near = Grow(E.rect);
		if Order[I + 1..].iter().any(|M| M.mine && Near.meets(&M.rect)) {
			Out.insert(E.hwnd);
		}
	}
	Out

}

#[derive(Default)]
pub(super) struct Foreign {
	set: BTreeSet<isize>,
	leaving: BTreeMap<isize, Instant>,
	hold: Option<Duration>,
}

impl Foreign {
	#[cfg(test)]
	fn with_hold(Hold: Duration) -> Foreign {
		Foreign { hold: Some(Hold), ..Foreign::default() }
	}

	fn hold(&self) -> Duration {
		self.hold.unwrap_or(HOLD)
	}

	pub(super) fn set(&self) -> &BTreeSet<isize> {
		&self.set
	}

	pub(super) fn update(&mut self, Wanted: &BTreeSet<isize>, Now: Instant, mut Exists: impl FnMut(isize) -> bool) -> bool {

		let mut Changed = false;
		for &H in Wanted {
			self.leaving.remove(&H);
			Changed |= self.set.insert(H);
		}
		let Unwanted: Vec<isize> = self.set.iter().copied().filter(|H| !Wanted.contains(H)).collect();
		for H in Unwanted {
			let Since = *self.leaving.entry(H).or_insert(Now);
			if Now.saturating_duration_since(Since) >= self.hold() || !Exists(H) {
				self.set.remove(&H);
				self.leaving.remove(&H);
				Changed = true;
			}
		}
		Changed

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum With {
	All,
	Glass,
	None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Refused {
	pub menus: bool,
	pub glass: bool,
}

pub(super) fn send_list<T, E>(Refused: &mut Refused, HasGlass: bool, HasMenus: bool, mut Send: impl FnMut(With) -> Result<T, E>) -> Result<T, E> {

	let Glass = HasGlass && !Refused.glass;
	if HasMenus && !Refused.menus {
		match Send(With::All) {
			Ok(V) => return Ok(V),
			Err(_) if Glass => match Send(With::Glass) {
				Ok(V) => {
					Refused.menus = true;
					log::warn!("glass: the capture service refused an exclusion list with another program's menu; menus stay in the picture for this session");
					return Ok(V);
				}
				Err(_) => {
					let V = Send(With::None)?;
					*Refused = Refused { menus: true, glass: true };
					log::warn!("glass: the capture service refused an exclusion list with windows of other processes; leaving them out is off for this session");
					return Ok(V);
				}
			},
			Err(_) => {
				let V = Send(With::None)?;
				Refused.menus = true;
				log::warn!("glass: the capture service refused an exclusion list with another program's menu; menus stay in the picture for this session");
				return Ok(V);
			}
		}
	}
	if !Glass {
		return Send(With::None);
	}
	match Send(With::Glass) {
		Ok(V) => Ok(V),
		Err(_) => {
			let V = Send(With::None)?;
			Refused.glass = true;
			log::warn!("glass: the capture service refused an exclusion list with windows of other processes; leaving them out is off for this session");
			Ok(V)
		}
	}

}

struct Walk<'a> {
	mine: &'a BTreeSet<isize>,
	pid: u32,
	out: Vec<Entry>,
	menus: BTreeSet<isize>,
}

unsafe extern "system" fn each(H: HWND, Lp: LPARAM) -> BOOL {

	let W = unsafe { &mut *(Lp.0 as *mut Walk) };
	let Key = H.0 as isize;
	let Mine = W.mine.contains(&Key);
	unsafe {
		let Menu = !Mine && GetClassLongPtrW(H, GCW_ATOM) & 0xFFFF == 0x8000usize;
		if !Mine && !Menu && !is_marked(H) {
			return BOOL(1);
		}
		if !IsWindowVisible(H).as_bool() || IsIconic(H).as_bool() {
			return BOOL(1);
		}
		if Menu {
			W.menus.insert(Key);
		} else if !Mine {
			let mut Pid = 0u32;
			if GetWindowThreadProcessId(H, Some(&mut Pid)) == 0 || Pid == W.pid {
				return BOOL(1);
			}
		}
		let mut R = RECT::default();
		if GetWindowRect(H, &mut R).is_ok() {
			W.out.push(Entry { hwnd: Key, mine: Mine, rect: Rc::new(R.left, R.top, R.right, R.bottom) });
		}
	}
	BOOL(1)

}

pub(super) fn scan(Mine: &BTreeSet<isize>) -> (Vec<Entry>, BTreeSet<isize>) {

	let mut Walk = Walk { mine: Mine, pid: unsafe { GetCurrentProcessId() }, out: Vec::new(), menus: BTreeSet::new() };
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Walk as *mut Walk as isize));
	}
	(Walk.out, Walk.menus)

}

unsafe extern "system" fn collect_marked_pid(H: HWND, Lp: LPARAM) -> BOOL {

	let Pids = unsafe { &mut *(Lp.0 as *mut BTreeSet<u32>) };
	unsafe {
		if is_marked(H) {
			let mut Pid = 0u32;
			if GetWindowThreadProcessId(H, Some(&mut Pid)) != 0 && Pid != 0 {
				Pids.insert(Pid);
			}
		}
	}
	BOOL(1)

}

pub(super) fn marked_pids() -> BTreeSet<u32> {

	let mut Pids = BTreeSet::new();
	unsafe {
		let _ = EnumWindows(Some(collect_marked_pid), LPARAM(&mut Pids as *mut BTreeSet<u32> as isize));
	}
	Pids

}

#[cfg(test)]
mod tests {
	use super::*;

	fn e(Hwnd: isize, Mine: bool, L: i32, T: i32, R: i32, B: i32) -> Entry {
		Entry { hwnd: Hwnd, mine: Mine, rect: Rc::new(L, T, R, B) }
	}

	#[test]
	fn the_window_in_front_is_left_out_by_the_one_behind_and_not_the_other_way_round() {

		let Front = 1;
		let Back = 2;
		let SeenByBack = [e(Front, false, 300, 150, 1300, 790), e(Back, true, 40, 40, 1040, 680)];
		assert_eq!(foreign_above(&SeenByBack, 0), BTreeSet::from([Front]));
		let SeenByFront = [e(Front, true, 300, 150, 1300, 790), e(Back, false, 40, 40, 1040, 680)];
		assert!(foreign_above(&SeenByFront, 0).is_empty(), "the window in front must see the one behind it");

	}

	#[test]
	fn two_processes_never_leave_out_each_other() {
		for FrontFirst in [true, false] {
			let A = |Mine| e(10, Mine, 0, 0, 500, 500);
			let B = |Mine| e(20, Mine, 100, 100, 600, 600);
			let (FromA, FromB) = if FrontFirst {
				([A(true), B(false)], [A(false), B(true)])
			} else {
				([B(false), A(true)], [B(true), A(false)])
			};
			let ALeavesOutB = foreign_above(&FromA, 0).contains(&20);
			let BLeavesOutA = foreign_above(&FromB, 0).contains(&10);
			assert!(ALeavesOutB != BLeavesOutA, "exactly one of the two leaves the other out (front_first = {FrontFirst})");
		}
	}

	#[test]
	fn a_foreign_window_that_is_not_near_is_not_listed() {

		let Order = [e(1, false, 1000, 0, 1500, 400), e(2, true, 0, 0, 500, 400)];
		assert!(foreign_above(&Order, 0).is_empty(), "side by side");
		assert!(foreign_above(&Order, 400).is_empty(), "500 px apart, beyond a 400 px margin");
		assert_eq!(foreign_above(&Order, 501), BTreeSet::from([1]), "within a 501 px margin");

	}

	#[test]
	fn the_margin_catches_a_window_whose_frost_reaches_ours() {

		let Order = [e(1, false, 520, 0, 1000, 400), e(2, true, 0, 0, 500, 400)];
		assert!(foreign_above(&Order, 0).is_empty());
		assert_eq!(foreign_above(&Order, 96), BTreeSet::from([1]));

	}

	#[test]
	fn a_foreign_window_below_ours_is_never_listed() {

		let Order = [e(2, true, 0, 0, 500, 400), e(1, false, 100, 100, 600, 500)];
		assert!(foreign_above(&Order, 96).is_empty());

	}

	#[test]
	fn a_foreign_window_between_two_of_ours_is_left_out() {

		let Order = [e(3, true, 0, 0, 800, 600), e(1, false, 100, 100, 600, 500), e(2, true, 50, 50, 700, 550)];
		assert_eq!(foreign_above(&Order, 0), BTreeSet::from([1]));

	}

	#[test]
	fn nothing_of_ours_means_nothing_listed() {

		let Order = [e(1, false, 0, 0, 100, 100), e(2, false, 0, 0, 100, 100)];
		assert!(foreign_above(&Order, 96).is_empty());
		assert!(foreign_above(&[], 96).is_empty());

	}

	#[test]
	fn a_huge_margin_does_not_overflow() {

		let Order = [e(1, false, i32::MAX - 5, 0, i32::MAX, 10), e(2, true, 0, 0, 10, 10)];
		let _ = foreign_above(&Order, i32::MAX);

	}

	#[test]
	fn no_picture_depends_on_itself_for_any_stack_of_three_processes() {

		let ProcOf = [0usize, 0, 1, 2, 2];
		let Rect = Rc::new(0, 0, 100, 100);
		let mut Orders: Vec<Vec<usize>> = Vec::new();
		fn perms(Cur: &mut Vec<usize>, Left: &mut Vec<usize>, Out: &mut Vec<Vec<usize>>) {

			if Left.is_empty() {
				Out.push(Cur.clone());
				return;
			}
			for I in 0..Left.len() {
				let X = Left.remove(I);
				Cur.push(X);
				perms(Cur, Left, Out);
				Cur.pop();
				Left.insert(I, X);
			}

		}
		perms(&mut Vec::new(), &mut (0..5).collect(), &mut Orders);
		for Order in Orders {
			let mut Sees = [[false; 3]; 3];
			for (P, Row) in Sees.iter_mut().enumerate() {
				let Es: Vec<Entry> = Order.iter().map(|&W| Entry { hwnd: W as isize, mine: ProcOf[W] == P, rect: Rect }).collect();
				let LeftOut = foreign_above(&Es, 0);
				for &W in &Order {
					if ProcOf[W] != P && !LeftOut.contains(&(W as isize)) {
						Row[ProcOf[W]] = true;
					}
				}
			}
			for A in 0..3 {
				for B in 0..3 {
					assert!(!(A != B && Sees[A][B] && Sees[B][A]), "two processes see each other in the order {Order:?}");
					for C in 0..3 {
						assert!(!(A != B && B != C && C != A && Sees[A][B] && Sees[B][C] && Sees[C][A]), "a cycle of three in the order {Order:?}");
					}
				}
			}
		}

	}

	fn hidden_window() -> HWND {

		use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WS_POPUP};
		unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("glass-test"), WS_POPUP, 0, 0, 10, 10, Some(HWND_MESSAGE), None, None, None).expect("a message-only window") }

	}

	#[test]
	fn marking_a_window_sets_and_takes_off_the_property() {

		use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
		let H = hidden_window();
		assert!(!is_marked(H));
		mark(H.0 as isize, true);
		assert!(is_marked(H), "the mark is on after mark(true)");
		mark(H.0 as isize, false);
		assert!(!is_marked(H), "and off after mark(false)");
		unsafe { DestroyWindow(H).expect("destroy") };

	}

	#[test]
	fn marking_a_handle_that_is_no_window_does_nothing() {

		mark(0, true);
		mark(0x7fff_fff0, true);
		mark(0x7fff_fff0, false);
		assert!(!is_marked(HWND(0x7fff_fff0 as *mut _)));
		assert!(scan(&BTreeSet::new()).0.iter().all(|e| !e.mine));

	}

	#[test]
	fn a_hidden_marked_window_is_not_scanned() {

		use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
		let H = hidden_window();
		mark(H.0 as isize, true);
		let Seen = scan(&BTreeSet::from([H.0 as isize]));
		assert!(Seen.0.iter().all(|e| e.hwnd != H.0 as isize), "a window that is not visible is not listed");
		unsafe { DestroyWindow(H).expect("destroy") };

	}

	fn set_of(V: &[isize]) -> BTreeSet<isize> {
		V.iter().copied().collect()
	}

	#[test]
	fn a_wanted_window_is_listed_at_once_and_an_unwanted_one_leaves_after_the_hold() {

		let T0 = Instant::now();
		let mut F = Foreign::default();
		assert!(F.update(&set_of(&[7]), T0, |_| true), "listed at once");
		assert!(!F.update(&set_of(&[7]), T0 + Duration::from_millis(10), |_| true), "nothing new, nothing to send");
		assert!(!F.update(&set_of(&[]), T0 + Duration::from_millis(20), |_| true), "no longer wanted: still listed");
		assert!(F.set().contains(&7));
		assert!(!F.update(&set_of(&[]), T0 + Duration::from_millis(20) + HOLD - Duration::from_millis(1), |_| true));
		assert!(F.update(&set_of(&[]), T0 + Duration::from_millis(20) + HOLD, |_| true), "it leaves after the hold");
		assert!(F.set().is_empty());

	}

	#[test]
	fn a_window_wanted_again_inside_the_hold_stays_and_restarts_the_hold() {

		let T0 = Instant::now();
		let mut F = Foreign::default();
		F.update(&set_of(&[7]), T0, |_| true);
		F.update(&set_of(&[]), T0 + Duration::from_millis(10), |_| true);
		F.update(&set_of(&[7]), T0 + Duration::from_millis(200), |_| true);
		assert!(!F.update(&set_of(&[]), T0 + Duration::from_millis(210) + Duration::from_millis(100), |_| true), "the clock started again at 210 ms");
		assert!(F.set().contains(&7));

	}

	#[test]
	fn a_window_that_is_gone_leaves_at_once() {

		let T0 = Instant::now();
		let mut F = Foreign::default();
		F.update(&set_of(&[7, 8]), T0, |_| true);
		assert!(F.update(&set_of(&[]), T0 + Duration::from_millis(1), |h| h != 7));
		assert_eq!(F.set(), &set_of(&[8]));

	}

	fn both_include_ms(Hold: Duration, PhaseP: u64, PhaseQ: u64, Latency: u64, PGoesBack: bool) -> u32 {

		let Base = Instant::now();
		let At = |Ms: u64| Base + Duration::from_millis(Ms);
		let Every = SCAN_EVERY.as_millis() as u64;
		let (mut Fp, mut Fq) = (Foreign::with_hold(Hold), Foreign::with_hold(Hold));
		let (mut PExcludesQ, mut QExcludesP) = (!PGoesBack, PGoesBack);
		let mut PendingP: Vec<(u64, bool)> = vec![];
		let mut PendingQ: Vec<(u64, bool)> = vec![];
		let mut Both = 0;
		for Ms in 0..3000u64 {
			let PFront = (Ms < 1000) == PGoesBack;
			let Want = |OtherAbove: bool, W: isize| if OtherAbove { set_of(&[W]) } else { set_of(&[]) };
			if Ms % Every == PhaseP % Every && Fp.update(&Want(!PFront, 2), At(Ms), |_| true) {
				PendingP.push((Ms + Latency, Fp.set().contains(&2)));
			}
			if Ms % Every == PhaseQ % Every && Fq.update(&Want(PFront, 1), At(Ms), |_| true) {
				PendingQ.push((Ms + Latency, Fq.set().contains(&1)));
			}
			PendingP.retain(|&(Due, V)| {
				if Due <= Ms {
					PExcludesQ = V;
				}
				Due > Ms
			});
			PendingQ.retain(|&(Due, V)| {
				if Due <= Ms {
					QExcludesP = V;
				}
				Due > Ms
			});
			if !PExcludesQ && !QExcludesP {
				Both += 1;
			}
		}
		Both

	}

	#[test]
	fn without_the_hold_a_change_of_the_order_makes_a_loop_in_some_phases() {

		let mut Worst = 0;
		for PhaseQ in (0..100).step_by(5) {
			for PhaseP in (0..100).step_by(5) {
				Worst = Worst.max(both_include_ms(Duration::ZERO, PhaseP, PhaseQ, 5, true));
			}
		}
		assert!(Worst > 0, "with no hold some interleaving must show both pictures holding each other");

	}

	#[test]
	fn with_the_hold_the_two_pictures_never_hold_each_other() {
		for PGoesBack in [true, false] {
			for Latency in [0, 5, 40, 100] {
				for PhaseQ in (0..100).step_by(3) {
					for PhaseP in (0..100).step_by(3) {
						assert_eq!(both_include_ms(HOLD, PhaseP, PhaseQ, Latency, PGoesBack), 0, "phases {PhaseP}/{PhaseQ}, latency {Latency} ms, p_goes_back {PGoesBack}");
					}
				}
			}
		}
	}

	#[test]
	fn a_refused_list_with_foreign_windows_is_sent_again_without_them_and_remembered() {

		let mut Refused = Refused::default();
		let mut Calls = vec![];
		let R: Result<u32, &str> = send_list(&mut Refused, true, false, |With| {
			Calls.push(With);
			if With == With::None { Ok(5) } else { Err("refused") }
		});
		assert_eq!(R, Ok(5));
		assert_eq!(Calls, vec![With::Glass, With::None]);
		assert_eq!(Refused, Refused { menus: false, glass: true });
		let mut Calls = vec![];
		let _: Result<u32, &str> = send_list(&mut Refused, true, false, |With| {
			Calls.push(With);
			Ok(1)
		});
		assert_eq!(Calls, vec![With::None]);

	}

	#[test]
	fn a_list_that_fails_without_foreign_windows_too_is_an_error_and_nothing_is_remembered() {

		let mut Refused = Refused::default();
		let R: Result<u32, &str> = send_list(&mut Refused, true, false, |_| Err("broken"));
		assert_eq!(R, Err("broken"));
		assert_eq!(Refused, Refused::default(), "a session that is broken is not a refusal of foreign windows");
		let R: Result<u32, &str> = send_list(&mut Refused, true, true, |_| Err("broken"));
		assert_eq!(R, Err("broken"));
		assert_eq!(Refused, Refused::default(), "nor with a menu in the list");
		let mut N = 0;
		let _: Result<u32, &str> = send_list(&mut Refused, false, false, |With| {
			N += 1;
			assert_eq!(With, With::None);
			Ok(0)
		});
		assert_eq!(N, 1);

	}

	#[test]
	fn a_refused_menu_does_not_take_our_glass_windows_out_with_it() {

		let mut Refused = Refused::default();
		let mut Calls = vec![];
		let R: Result<u32, &str> = send_list(&mut Refused, true, true, |With| {
			Calls.push(With);
			if With == With::All { Err("refused") } else { Ok(7) }
		});
		assert_eq!(R, Ok(7));
		assert_eq!(Calls, vec![With::All, With::Glass]);
		assert_eq!(Refused, Refused { menus: true, glass: false });
		let mut Calls = vec![];
		let _: Result<u32, &str> = send_list(&mut Refused, true, true, |With| {
			Calls.push(With);
			Ok(1)
		});
		assert_eq!(Calls, vec![With::Glass]);
		let mut Refused = Refused::default();
		let mut Calls = vec![];
		let R: Result<u32, &str> = send_list(&mut Refused, false, true, |With| {
			Calls.push(With);
			if With == With::None { Ok(2) } else { Err("refused") }
		});
		assert_eq!((R, Calls, Refused), (Ok(2), vec![With::All, With::None], Refused { menus: true, glass: false }));
		let mut Refused = Refused::default();
		let mut Calls = vec![];
		let R: Result<u32, &str> = send_list(&mut Refused, true, true, |With| {
			Calls.push(With);
			if With == With::None { Ok(3) } else { Err("refused") }
		});
		assert_eq!((R, Calls, Refused), (Ok(3), vec![With::All, With::Glass, With::None], Refused { menus: true, glass: true }));
		let mut Refused = Refused::default();
		let _: Result<u32, &str> = send_list(&mut Refused, true, true, |_| Ok(1));
		assert_eq!(Refused, Refused::default());

	}

	#[test]
	fn the_exclusion_list_carries_the_foreign_windows_and_a_change_is_a_new_version() {

		use super::super::wgc::Exclusion;
		let mut Ex = Exclusion::default();
		Ex.attach(10);
		let V = Ex.version();
		assert!(Ex.set_foreign(&set_of(&[30, 10])));
		assert!(Ex.version() > V);
		assert_eq!(Ex.list(), vec![10, 30], "attached and foreign, each once");
		assert_eq!(Ex.list_for(With::None), vec![10]);
		assert!(Ex.has_foreign());
		let V2 = Ex.version();
		assert!(Ex.set_menus(&set_of(&[77])) && Ex.has_menus());
		assert!(Ex.version() > V2);
		assert_eq!(Ex.list_for(With::All), vec![10, 30, 77]);
		assert_eq!(Ex.list_for(With::Glass), vec![10, 30], "a session that was refused a menu keeps our glass windows out");
		assert_eq!(Ex.list_for(With::None), vec![10]);
		assert!(!Ex.set_menus(&set_of(&[77])), "the same menus send nothing");
		assert!(Ex.set_menus(&BTreeSet::new()) && !Ex.has_menus());
		let V = Ex.version();
		assert!(!Ex.set_foreign(&set_of(&[30, 10])), "the same set sends nothing");
		assert_eq!(Ex.version(), V);
		assert!(Ex.set_foreign(&set_of(&[])));
		assert!(!Ex.has_foreign());

	}
}
