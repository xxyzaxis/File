use fw_win::dock::pinorder::Placed;
use fw_win::dock::{DockItem, PinnedApp};

pub const DRAG_START: f32 = 5.0;
pub const SLIDE_MS: u32 = 150;
pub const OUTSIDE: f32 = 40.0;
pub const LIFT_GROW: f32 = 0.08;
pub const LIFT_OPACITY: f32 = 0.94;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
	Click,
	Drag,
}

pub fn press_kind(Dx: f32) -> Press {
	if Dx.abs() > DRAG_START { Press::Drag } else { Press::Click }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	Pinned,
	Running { can_pin: bool },
	Fixed,
}

pub fn kinds(Items: &[DockItem]) -> Vec<Kind> {
	Items
		.iter()
		.map(|I| match I {
			DockItem::App(A) if A.pinned => Kind::Pinned,
			DockItem::App(A) => Kind::Running { can_pin: A.launch.is_some() },
			_ => Kind::Fixed,
		})
		.collect()
}

fn counts(Kinds: &[Kind]) -> (usize, usize, usize) {

	let Pinned = Kinds.iter().take_while(|K| **K == Kind::Pinned).count();
	let Gap = if Pinned > 0 { Kinds[Pinned..].iter().take_while(|K| **K == Kind::Fixed).count().min(1) } else { 0 };
	let Running = Kinds[Pinned + Gap..].iter().take_while(|K| matches!(K, Kind::Running { .. })).count();
	(Pinned, Gap, Running)

}

pub fn range(Kinds: &[Kind], Ix: usize) -> Option<(usize, usize)> {

	let (Np, Gap, Nr) = counts(Kinds);
	let First = Np + Gap;
	match Kinds.get(Ix)? {
		Kind::Pinned if Ix < Np => Some((0, Np - 1)),
		Kind::Running { can_pin: CanPin } if Ix >= First && Ix < First + Nr => Some((if *CanPin { 0 } else { First }, First + Nr - 1)),
		_ => None,
	}

}

pub fn nearest(Centers: &[f32], Lo: usize, Hi: usize, X: f32) -> usize {

	let Hi = Hi.min(Centers.len().saturating_sub(1));
	let mut Best = Lo.min(Hi);
	for p in Lo..=Hi {
		if (Centers[p] - X).abs() < (Centers[Best] - X).abs() {
			Best = p;
		}
	}
	Best

}

pub fn order_after(Len: usize, From: usize, To: usize) -> Vec<usize> {

	let mut Order: Vec<usize> = (0..Len).filter(|I| *I != From).collect();
	Order.insert(To.min(Order.len()), From);
	Order

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
	Nothing,
	MovePinned { from: usize, to: usize },
	MoveRunning { from: usize, to: usize },
	Pin { from: usize, at: usize },
}

pub fn drop_result(Kinds: &[Kind], From: usize, To: usize, Outside: bool) -> Landing {

	if Outside || From == To {
		return Landing::Nothing;
	}
	let Some((Lo, Hi)) = range(Kinds, From) else { return Landing::Nothing };
	if To < Lo || To > Hi {
		return Landing::Nothing;
	}
	let (Np, Gap, _) = counts(Kinds);
	match Kinds[From] {
		Kind::Pinned => Landing::MovePinned { from: From, to: To },
		Kind::Running { .. } if To < Np => Landing::Pin { from: From, at: To },
		Kind::Running { .. } => Landing::MoveRunning { from: From, to: To.max(Np + Gap) },
		Kind::Fixed => Landing::Nothing,
	}

}

fn pin_places(Items: &[DockItem], Pins: &[PinnedApp]) -> Vec<usize> {

	let mut Shown = Items.iter().filter_map(|I| if let DockItem::App(A) = I { A.pinned.then_some(A) } else { None }).peekable();
	let mut Places = Vec::new();
	for (Ix, Pin) in Pins.iter().enumerate() {
		if Shown.peek().is_some_and(|A| A.name == Pin.name && A.launch.as_ref() == Some(&Pin.launch)) {
			Shown.next();
			Places.push(Ix);
		}
	}
	Places

}

fn in_pin_list(Landing: Landing, Items: &[DockItem], Pins: &[PinnedApp]) -> Landing {

	let Places = pin_places(Items, Pins);
	let Place = |N: usize| Places.get(N).copied().unwrap_or(Pins.len());
	match Landing {
		Landing::MovePinned { from: From, to: To } => Landing::MovePinned { from: Place(From), to: Place(To) },
		Landing::Pin { from: From, at: At } => Landing::Pin { from: From, at: Place(At) },
		Other => Other,
	}

}

pub fn apply_landing(Landing: Landing, Items: &[DockItem], Pins: &mut Vec<PinnedApp>, Seen: &mut Vec<String>) -> bool {

	let Pinned = Items.iter().take_while(|I| matches!(I, DockItem::App(A) if A.pinned)).count();
	let FirstRunning = Pinned + usize::from(Pinned > 0 && matches!(Items.get(Pinned), Some(DockItem::Separator)));
	match in_pin_list(Landing, Items, Pins) {
		Landing::MovePinned { from: From, to: To } if From < Pins.len() && To < Pins.len() => {
			move_item(Pins, From, To);
			true
		}
		Landing::MoveRunning { from: From, to: To } if From >= FirstRunning && To >= FirstRunning => {
			let mut Keys: Vec<String> = Items.iter().skip(Pinned).filter_map(|I| if let DockItem::App(A) = I { (!A.pinned).then(|| A.key.clone()) } else { None }).collect();
			if From - FirstRunning >= Keys.len() || To - FirstRunning >= Keys.len() {
				return false;
			}
			move_item(&mut Keys, From - FirstRunning, To - FirstRunning);
			*Seen = fill_slots(Seen, &Keys);
			true
		}
		Landing::Pin { from: From, at: At } => {
			let Some(DockItem::App(App)) = Items.get(From) else { return false };
			let Some(Pin) = fw_win::dock::ownpins::pin_from_app(App) else { return false };
			Pins.insert(At.min(Pins.len()), Pin.to_pinned());
			true
		}
		_ => false,
	}

}

pub fn is_outside(Y: f32, GlassTop: f32, GlassBottom: f32) -> bool {
	Y < GlassTop - OUTSIDE || Y > GlassBottom + OUTSIDE
}

pub fn off_island(X: f32, Y: f32, Glass: [f32; 4]) -> bool {
	X < Glass[0] || X > Glass[0] + Glass[2] || Y < Glass[1] - fw_win::dock::layout::HEADROOM || Y > Glass[1] + Glass[3]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RightGuard {
	armed: bool,
}

impl RightGuard {
	pub fn press(&mut self, Carrying: bool) {
		self.armed = Carrying;
	}

	pub fn icon_up(&self) -> bool {
		self.armed
	}

	pub fn row_up(&mut self) -> bool {
		std::mem::take(&mut self.armed)
	}
}

pub fn placed(Landing: Landing, Items: &[DockItem], Pins: &[PinnedApp]) -> Option<Vec<Placed>> {

	let PinCount = Pins.len();
	match in_pin_list(Landing, Items, Pins) {
		Landing::MovePinned { from: From, to: To } if From < PinCount && To < PinCount => {
			let mut Order: Vec<usize> = (0..PinCount).collect();
			move_item(&mut Order, From, To);
			Some(Order.into_iter().map(Placed::Existing).collect())
		}
		Landing::Pin { from: From, at: At } => {
			let Some(DockItem::App(App)) = Items.get(From) else { return None };
			let mut Order: Vec<Placed> = (0..PinCount).map(Placed::Existing).collect();
			Order.insert(At.min(PinCount), Placed::New(Box::new(App.clone())));
			Some(Order)
		}
		_ => None,
	}

}

pub fn move_item<T>(V: &mut Vec<T>, From: usize, To: usize) {

	if From >= V.len() || From == To {
		return;
	}
	let X = V.remove(From);
	V.insert(To.min(V.len()), X);

}

pub fn fill_slots(All: &[String], Subset: &[String]) -> Vec<String> {

	let Held: Vec<usize> = All.iter().enumerate().filter(|(_, K)| Subset.contains(K)).map(|(I, _)| I).collect();
	let mut SortedA: Vec<&String> = Held.iter().map(|&I| &All[I]).collect();
	let mut SortedB: Vec<&String> = Subset.iter().collect();
	SortedA.sort();
	SortedB.sort();
	if SortedA != SortedB {
		return All.to_vec();
	}
	let mut Out = All.to_vec();
	for (Slot, Key) in Held.iter().zip(Subset) {
		Out[*Slot] = Key.clone();
	}
	Out

}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slide {
	pub from: f32,
	pub t0: u64,
	pub bounce: f32,
}

impl Slide {
	pub fn offset(&self, Now: u64, DurationMs: u32) -> f32 {

		let Elapsed = Now.saturating_sub(self.t0);
		if DurationMs == 0 || Elapsed >= u64::from(DurationMs) {
			return 0.0;
		}
		self.from * (1.0 - fw_win::dock::spring::curve_with(Elapsed as f32 / DurationMs as f32, self.bounce))

	}

	pub fn running(&self, Now: u64, DurationMs: u32) -> bool {
		self.from != 0.0 && Now.saturating_sub(self.t0) < u64::from(DurationMs)
	}
}

pub fn slide_from(OldX: f32, OldOffset: f32, NewX: f32) -> f32 {
	OldX + OldOffset - NewX
}

pub fn follow_x(PointerX: f32, Grab: f32, Lo: f32, Hi: f32) -> f32 {

	let (Lo, Hi) = if Lo <= Hi { (Lo, Hi) } else { (Hi, Lo) };
	(PointerX - Grab).clamp(Lo, Hi)

}

#[derive(Clone, Debug)]
pub struct Drag {
	pub ix: usize,
	kinds: Vec<Kind>,
	range: (usize, usize),
	grab: f32,
	order: Vec<usize>,
	slides: Vec<Slide>,
	lift: Slide,
	outside: bool,
	pointer_x: f32,
	pointer_y: Option<f32>,
	dur: u32,
	bounce: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
	pub drop: Landing,
	pub order: Vec<usize>,
	pub slides: Vec<Slide>,
	pub dur: u32,
}

impl Drag {
	pub fn begin(Kinds: Vec<Kind>, Ix: usize, PointerX: f32, Slots: &[(f32, f32)], Dur: u32, Bounce: f32) -> Option<Drag> {

		let range = range(&Kinds, Ix)?;
		let SlotX = Slots.get(Ix)?.0;
		let N = Kinds.len();
		Some(Drag { ix: Ix, kinds: Kinds, range, grab: PointerX - SlotX, order: (0..N).collect(), slides: vec![Slide::default(); N], lift: Slide::default(), outside: false, pointer_x: PointerX, pointer_y: None, dur: Dur, bounce: Bounce })

	}

	pub fn len(&self) -> usize {
		self.order.len()
	}

	pub fn slot_of(&self, Item: usize) -> usize {
		self.order.iter().position(|&I| I == Item).unwrap_or(Item)
	}

	pub fn target(&self) -> usize {
		self.slot_of(self.ix)
	}

	pub fn pointer(&self) -> Option<(f32, f32)> {
		self.pointer_y.map(|Y| (self.pointer_x, Y))
	}

	#[cfg(test)]
	pub fn is_outside(&self) -> bool {
		self.outside
	}

	pub fn held_x(&self, Slots: &[(f32, f32)], Now: u64) -> f32 {

		let Base = if self.outside { Slots[self.ix].0 } else { self.pointer_base(Slots) };
		Base + self.lift.offset(Now, self.dur)

	}

	fn pointer_base(&self, Slots: &[(f32, f32)]) -> f32 {
		follow_x(self.pointer_x, self.grab, Slots[self.range.0].0, Slots[self.range.1].0)
	}

	pub fn item_x(&self, Item: usize, Slots: &[(f32, f32)], Now: u64) -> f32 {
		Slots[self.slot_of(Item)].0 + self.slides[Item].offset(Now, self.dur)
	}

	pub fn sliding(&self, Now: u64) -> bool {
		self.lift.running(Now, self.dur) || self.slides.iter().any(|S| S.running(Now, self.dur))
	}

	pub fn moved(&mut self, X: f32, Y: f32, Glass: [f32; 4], Slots: &[(f32, f32)], Now: u64) -> bool {

		if Slots.len() != self.order.len() {
			return false;
		}
		let WasX = self.held_x(Slots, Now);
		let WasOutside = self.outside;
		self.pointer_x = X;
		self.pointer_y = Some(Y);
		self.outside = is_outside(Y, Glass[1], Glass[1] + Glass[3]);
		let Target = if self.outside {
			self.ix
		} else {
			let HeldCenter = self.pointer_base(Slots) + Slots[self.ix].1 / 2.0;
			let Centers: Vec<f32> = Slots.iter().map(|&(Sx, W)| Sx + W / 2.0).collect();
			nearest(&Centers, self.range.0, self.range.1, HeldCenter)
		};
		let mut Changed = false;
		if Target != self.target() {
			let Next = order_after(self.order.len(), self.ix, Target);
			for (Slot, &Item) in Next.iter().enumerate() {
				let Before = self.slot_of(Item);
				if Before != Slot && Item != self.ix {
					let Off = self.slides[Item].offset(Now, self.dur);
					self.slides[Item] = Slide { from: slide_from(Slots[Before].0, Off, Slots[Slot].0), t0: Now, bounce: self.bounce };
				}
			}
			self.order = Next;
			Changed = true;
		}
		if WasOutside != self.outside {
			self.lift = Slide { from: WasX - if self.outside { Slots[self.ix].0 } else { self.pointer_base(Slots) }, t0: Now, bounce: self.bounce };
			Changed = true;
		}
		Changed || (!self.outside && WasX != self.held_x(Slots, Now))

	}

	pub fn finish(self, Commit: bool, Slots: &[(f32, f32)], Now: u64) -> Finished {

		let N = self.order.len();
		let Held = self.held_x(Slots, Now);
		let drop = if Commit { drop_result(&self.kinds, self.ix, self.target(), self.outside) } else { Landing::Nothing };
		let Order: Vec<usize> = if drop == Landing::Nothing { (0..N).collect() } else { self.order.clone() };
		let Slides = (0..N)
			.map(|Slot| {
				let Item = Order[Slot];
				let At = if Item == self.ix { Held } else { self.item_x(Item, Slots, Now) };
				Slide { from: slide_from(At, 0.0, Slots[Slot].0), t0: Now, bounce: self.bounce }
			})
			.collect();
		Finished { drop, order: Order, slides: Slides, dur: self.dur }

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn row(CanPin: bool) -> Vec<Kind> {
		vec![Kind::Pinned, Kind::Pinned, Kind::Running { can_pin: CanPin }, Kind::Running { can_pin: CanPin }, Kind::Fixed, Kind::Fixed, Kind::Fixed]
	}

	fn slots() -> Vec<(f32, f32)> {
		vec![(12.0, 44.0), (66.0, 44.0), (120.0, 44.0), (174.0, 44.0), (228.0, 1.0), (239.0, 44.0), (293.0, 44.0)]
	}

	#[test]
	fn a_press_is_a_click_until_it_moves_more_than_a_few_pixels_sideways() {

		assert_eq!(press_kind(0.0), Press::Click);
		assert_eq!(press_kind(DRAG_START), Press::Click, "exactly the limit is still a click");
		assert_eq!(press_kind(-DRAG_START), Press::Click);
		assert_eq!(press_kind(DRAG_START + 0.1), Press::Drag);
		assert_eq!(press_kind(-30.0), Press::Drag, "either way");

	}

	#[test]
	fn a_pinned_app_goes_among_the_pinned_a_running_one_among_the_running_and_the_rest_stay() {

		let K = row(false);
		assert_eq!(range(&K, 0), Some((0, 1)));
		assert_eq!(range(&K, 1), Some((0, 1)));
		assert_eq!(range(&K, 2), Some((2, 3)), "a running app that cannot be pinned stays among the running");
		assert_eq!(range(&K, 3), Some((2, 3)));
		for Fixed in 4..7 {
			assert_eq!(range(&K, Fixed), None, "the separator and the places are not picked up");
		}
		assert_eq!(range(&K, 9), None);
		assert_eq!(range(&row(true), 2), Some((0, 3)));
		let OnlyRunning = [Kind::Running { can_pin: true }, Kind::Running { can_pin: true }, Kind::Fixed];
		assert_eq!(range(&OnlyRunning, 1), Some((0, 1)));
		assert_eq!(range(&[Kind::Fixed, Kind::Fixed], 0), None);

	}

	#[test]
	fn the_nearest_slot_is_found_within_the_allowed_ones() {

		let Centers = [34.0, 88.0, 142.0, 196.0];
		assert_eq!(nearest(&Centers, 0, 3, 40.0), 0);
		assert_eq!(nearest(&Centers, 0, 3, 100.0), 1);
		assert_eq!(nearest(&Centers, 0, 3, 1000.0), 3);
		assert_eq!(nearest(&Centers, 0, 3, -1000.0), 0);
		assert_eq!(nearest(&Centers, 0, 1, 196.0), 1, "never outside the range");
		assert_eq!(nearest(&Centers, 2, 3, 0.0), 2);
		assert_eq!(nearest(&Centers, 0, 3, 61.0), 0, "a tie goes to the left");
		assert_eq!(nearest(&Centers, 3, 9, 1000.0), 3, "a range that runs past the row is cut to it");

	}

	#[test]
	fn the_order_after_carrying_an_item_shifts_the_ones_between() {

		assert_eq!(order_after(5, 1, 3), vec![0, 2, 3, 1, 4]);
		assert_eq!(order_after(5, 3, 1), vec![0, 3, 1, 2, 4]);
		assert_eq!(order_after(5, 2, 2), vec![0, 1, 2, 3, 4]);
		assert_eq!(order_after(3, 0, 2), vec![1, 2, 0]);

	}

	#[test]
	fn a_drop_among_its_own_kind_moves_it_and_a_drop_in_the_same_slot_changes_nothing() {

		let K = row(true);
		assert_eq!(drop_result(&K, 0, 1, false), Landing::MovePinned { from: 0, to: 1 });
		assert_eq!(drop_result(&K, 1, 0, false), Landing::MovePinned { from: 1, to: 0 });
		assert_eq!(drop_result(&K, 3, 2, false), Landing::MoveRunning { from: 3, to: 2 });
		assert_eq!(drop_result(&K, 1, 1, false), Landing::Nothing);

	}

	#[test]
	fn a_running_app_dropped_among_the_pinned_is_pinned_there() {

		let K = row(true);
		assert_eq!(drop_result(&K, 2, 0, false), Landing::Pin { from: 2, at: 0 });
		assert_eq!(drop_result(&K, 3, 1, false), Landing::Pin { from: 3, at: 1 });
		assert_eq!(drop_result(&row(false), 2, 0, false), Landing::Nothing);

	}

	#[test]
	fn nothing_goes_where_it_may_not_and_the_fixed_items_do_not_move() {

		let K = row(true);
		assert_eq!(drop_result(&K, 0, 2, false), Landing::Nothing, "a pinned app is not dropped among the running ones");
		assert_eq!(drop_result(&K, 0, 5, false), Landing::Nothing, "nor behind the separator");
		assert_eq!(drop_result(&K, 2, 5, false), Landing::Nothing);
		assert_eq!(drop_result(&K, 4, 0, false), Landing::Nothing, "the separator");
		assert_eq!(drop_result(&K, 6, 1, false), Landing::Nothing, "a place");

	}

	#[test]
	fn a_drop_well_outside_the_dock_cancels_and_never_unpins() {

		let K = row(true);
		assert_eq!(drop_result(&K, 0, 1, true), Landing::Nothing);
		assert_eq!(drop_result(&K, 2, 0, true), Landing::Nothing);
		assert!(is_outside(-30.0, 12.0, 84.0));
		assert!(!is_outside(-27.0, 12.0, 84.0));
		assert!(!is_outside(50.0, 12.0, 84.0));
		assert!(is_outside(125.0, 12.0, 84.0));
		assert!(!is_outside(123.0, 12.0, 84.0));

	}

	#[test]
	fn items_move_in_a_list_and_a_subset_fills_the_places_it_held() {

		let mut V = vec![1, 2, 3, 4];
		move_item(&mut V, 0, 2);
		assert_eq!(V, vec![2, 3, 1, 4]);
		move_item(&mut V, 3, 0);
		assert_eq!(V, vec![4, 2, 3, 1]);
		move_item(&mut V, 9, 0);
		assert_eq!(V, vec![4, 2, 3, 1], "an index outside is ignored");
		let S = |A: &[&str]| A.iter().map(|X| X.to_string()).collect::<Vec<_>>();
		assert_eq!(fill_slots(&S(&["p", "a", "q", "b"]), &S(&["b", "a"])), S(&["p", "b", "q", "a"]));
		assert_eq!(fill_slots(&S(&["p", "a", "q", "b"]), &S(&["a", "b"])), S(&["p", "a", "q", "b"]));
		assert_eq!(fill_slots(&S(&["a", "b"]), &S(&["b", "zzz"])), S(&["a", "b"]));
		assert_eq!(fill_slots(&S(&["a", "b"]), &S(&["a", "a"])), S(&["a", "b"]));

	}

	#[test]
	fn a_slide_starts_away_from_its_slot_ends_in_it_and_never_overshoots() {

		let S = Slide { from: 54.0, t0: 100, bounce: 0.0 };
		assert_eq!(S.offset(100, SLIDE_MS), 54.0);
		assert_eq!(S.offset(100 + u64::from(SLIDE_MS), SLIDE_MS), 0.0);
		assert_eq!(S.offset(10_000, SLIDE_MS), 0.0);
		assert_eq!(S.offset(50, SLIDE_MS), 54.0, "a clock that is behind is the start");
		let mut Last = 54.0;
		for Ms in 0..=SLIDE_MS {
			let O = S.offset(100 + u64::from(Ms), SLIDE_MS);
			assert!((0.0..=54.0).contains(&O) && O <= Last + 1e-4, "monotonic and bounded at {Ms}: {O}");
			Last = O;
		}
		let Back = Slide { from: -54.0, t0: 0, bounce: 0.0 };
		assert!((-54.0..=0.0).contains(&Back.offset(40, SLIDE_MS)));
		assert_eq!(S.offset(100, 0), 0.0);
		assert!(S.running(120, SLIDE_MS) && !S.running(100 + u64::from(SLIDE_MS), SLIDE_MS));
		assert!(!Slide::default().running(0, SLIDE_MS));

	}

	#[test]
	fn a_slide_starts_where_the_icon_was_drawn() {

		assert_eq!(slide_from(66.0, 10.0, 120.0), -44.0);
		assert_eq!(slide_from(120.0, 0.0, 66.0), 54.0);

	}

	#[test]
	fn the_icon_in_the_hand_follows_the_pointer_between_the_ends_of_its_zone() {

		assert_eq!(follow_x(100.0, 20.0, 12.0, 66.0), 66.0, "held at the end of its zone");
		assert_eq!(follow_x(50.0, 20.0, 12.0, 66.0), 30.0);
		assert_eq!(follow_x(0.0, 20.0, 12.0, 66.0), 12.0);
		assert_eq!(follow_x(50.0, 20.0, 66.0, 12.0), 30.0, "ends the wrong way round are tolerated");

	}

	fn pin_of(Name: &str) -> fw_win::dock::PinnedApp {

		use fw_win::dock::{IconSource, Launch};
		let Exe = format!("c:/apps/{Name}.exe");
		fw_win::dock::PinnedApp { name: Name.into(), aumid: None, exe: Some(Exe.clone()), launch: Launch::Exe { path: Exe.clone().into(), args: String::new() }, icon: IconSource::File(Exe.into()) }

	}

	fn running(Name: &str, Hwnd: isize) -> (String, Vec<fw_win::tasklist::Task>) {

		let Task = fw_win::tasklist::Task { hwnd: Hwnd, title: Name.into(), pid: Hwnd as u32, exe: Some(format!("c:/apps/{Name}.exe").into()), app_id: None, minimized: false, relaunch: None };
		(Task.group(), vec![Task])

	}

	fn names(Items: &[DockItem]) -> Vec<String> {
		Items.iter().filter_map(|I| if let DockItem::App(A) = I { Some(format!("{}{}", A.name.to_lowercase(), if A.pinned { "*" } else { "" })) } else { None }).collect()
	}

	#[test]
	fn the_models_new_order_is_the_order_the_drag_showed() {

		use fw_win::dock::model;
		let mut Pins = vec![pin_of("a"), pin_of("b")];
		let Groups = || vec![running("a", 1), running("x", 2), running("y", 3)];
		let mut Seen: Vec<String> = Vec::new();
		let Build = |Pins: &[fw_win::dock::PinnedApp], Seen: &mut Vec<String>| model::merge(Pins, model::keep_order(Seen, Groups()), 0);
		let Items = Build(&Pins, &mut Seen);
		assert_eq!(names(&Items), ["a*", "b*", "x", "y"]);
		let K = kinds(&Items);
		let S = slots();
		let Shown = |End: &Finished| End.order.iter().take(4).map(|&I| names(&Items)[I].clone()).collect::<Vec<_>>();

		let mut D = Drag::begin(K.clone(), 0, 22.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(70.0, 50.0, glass(), &S, 1_000u64);
		let End = D.finish(true, &S, 1_000u64);
		let (mut P2, mut Seen2) = (Pins.clone(), Seen.clone());
		assert!(apply_landing(End.drop, &Items, &mut P2, &mut Seen2));
		assert_eq!(names(&Build(&P2, &mut Seen2)), Shown(&End), "what the drag showed");
		assert_eq!(names(&Build(&P2, &mut Seen2)), ["b*", "a*", "x", "y"]);

		let mut D = Drag::begin(K.clone(), 3, 180.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(100.0, 50.0, glass(), &S, 1_000u64);
		assert_eq!(D.target(), 2);
		let End = D.finish(true, &S, 1_000u64);
		let (mut P2, mut Seen2) = (Pins.clone(), Seen.clone());
		assert!(apply_landing(End.drop, &Items, &mut P2, &mut Seen2));
		assert_eq!(P2, Pins, "no pin is made or moved");
		assert_eq!(names(&Build(&P2, &mut Seen2)), Shown(&End));
		assert_eq!(names(&Build(&P2, &mut Seen2)), ["a*", "b*", "y", "x"]);

		let mut D = Drag::begin(K.clone(), 2, 130.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(66.0, 50.0, glass(), &S, 1_000u64);
		assert_eq!(D.target(), 1);
		let End = D.finish(true, &S, 1_000u64);
		assert_eq!(End.drop, Landing::Pin { from: 2, at: 1 });
		let (mut P2, mut Seen2) = (Pins.clone(), Seen.clone());
		assert!(apply_landing(End.drop, &Items, &mut P2, &mut Seen2));
		assert_eq!(P2.len(), 3);
		assert_eq!(names(&Build(&P2, &mut Seen2)), ["a*", "x*", "b*", "y"]);
		Pins.truncate(2);
		let (mut P2, mut Seen2) = (Pins.clone(), Seen.clone());
		assert!(!apply_landing(Landing::Nothing, &Items, &mut P2, &mut Seen2));
		assert_eq!((P2, Seen2), (Pins, Seen));

	}

	#[test]
	fn running_apps_move_with_the_divider_shown() {

		use fw_win::dock::model;
		let Pins = vec![pin_of("a"), pin_of("b")];
		let mut Seen: Vec<String> = Vec::new();
		let mut Items = model::merge(&Pins, model::keep_order(&mut Seen, vec![running("a", 1), running("x", 2), running("y", 3)]), 0);
		Items.insert(2, DockItem::Separator);
		assert_eq!(names(&Items), ["a*", "b*", "x", "y"]);
		let K = kinds(&Items);
		assert_eq!(K[..5], [Kind::Pinned, Kind::Pinned, Kind::Fixed, Kind::Running { can_pin: true }, Kind::Running { can_pin: true }]);
		assert_eq!(range(&K, 0), Some((0, 1)));
		assert_eq!(range(&K, 2), None, "the divider is not picked up");
		assert_eq!(range(&K, 3), Some((0, 4)), "a running app that can be pinned may go anywhere");
		let Cannot: Vec<Kind> = K.iter().map(|X| if let Kind::Running { .. } = X { Kind::Running { can_pin: false } } else { *X }).collect();
		assert_eq!(range(&Cannot, 4), Some((3, 4)), "one that cannot be pinned stays behind the divider");
		let (mut P2, mut Seen2) = (Pins.clone(), Seen.clone());
		assert_eq!(drop_result(&K, 4, 3, false), Landing::MoveRunning { from: 4, to: 3 });
		assert!(apply_landing(drop_result(&K, 4, 3, false), &Items, &mut P2, &mut Seen2));
		assert_eq!(P2, Pins);
		let Groups = || vec![running("a", 1), running("x", 2), running("y", 3)];
		assert_eq!(names(&model::merge(&P2, model::keep_order(&mut Seen2, Groups()), 0)), ["a*", "b*", "y", "x"]);
		assert_eq!(drop_result(&K, 4, 2, false), Landing::MoveRunning { from: 4, to: 3 });
		assert_eq!(drop_result(&K, 4, 1, false), Landing::Pin { from: 4, at: 1 });

	}

	fn glass() -> [f32; 4] {
		[0.0, 12.0, 400.0, 72.0]
	}

	#[test]
	fn carrying_an_icon_across_makes_the_others_slide_into_the_room() {

		let S = slots();
		let mut D = Drag::begin(row(true), 0, 22.0, &S, SLIDE_MS, 0.0).unwrap();
		assert_eq!(D.target(), 0);
		assert!(D.moved(70.0, 50.0, glass(), &S, 1_000u64));
		assert_eq!(D.target(), 1);
		assert_eq!(D.slot_of(1), 0);
		assert!((D.item_x(1, &S, 1_000u64) - 66.0).abs() < 1e-3);
		assert!((D.item_x(1, &S, 1_000u64 + u64::from(SLIDE_MS)) - 12.0).abs() < 1e-3);
		assert!(D.sliding(1_000u64) && !D.sliding(1_000u64 + u64::from(SLIDE_MS)));
		assert!((D.held_x(&S, 1_000u64) - 60.0).abs() < 1e-3);
		D.moved(900.0, 50.0, glass(), &S, 1_000u64 + 10);
		assert_eq!(D.target(), 1);
		assert!((D.held_x(&S, 1_000u64 + 10) - 66.0).abs() < 1e-3);

	}

	#[test]
	fn a_small_move_inside_the_slot_changes_the_look_but_not_the_order() {

		let S = slots();
		let mut D = Drag::begin(row(true), 0, 22.0, &S, SLIDE_MS, 0.0).unwrap();
		assert!(D.moved(30.0, 50.0, glass(), &S, 1_000u64), "the icon follows the pointer");
		assert_eq!(D.target(), 0);
		assert!(!D.moved(30.0, 50.0, glass(), &S, 1_000u64), "the same place again draws nothing new");

	}

	#[test]
	fn dropping_commits_the_order_and_the_slides_start_where_the_icons_were_drawn() {

		let S = slots();
		let mut D = Drag::begin(row(true), 0, 22.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(70.0, 50.0, glass(), &S, 1_000u64);
		let End = D.finish(true, &S, 1_000u64 + 10);
		assert_eq!(End.drop, Landing::MovePinned { from: 0, to: 1 });
		assert_eq!(End.order, vec![1, 0, 2, 3, 4, 5, 6]);
		assert!(End.slides[0].from > 46.0 && End.slides[0].from < 51.0, "{:?}", End.slides[0]);
		assert!((End.slides[1].from + 6.0).abs() < 1e-3, "{:?}", End.slides[1]);
		assert_eq!(End.slides[2].from, 0.0);

	}

	#[test]
	fn dropping_a_running_app_among_the_pinned_pins_it_and_dropping_it_on_the_places_does_not() {

		let S = slots();
		let mut D = Drag::begin(row(true), 2, 130.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(20.0, 50.0, glass(), &S, 1_000u64);
		assert_eq!(D.target(), 0);
		assert_eq!(D.clone().finish(true, &S, 1_000u64).drop, Landing::Pin { from: 2, at: 0 });
		let mut D = Drag::begin(row(true), 2, 130.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(900.0, 50.0, glass(), &S, 1_000u64);
		assert_eq!(D.target(), 3);
		assert_eq!(D.finish(true, &S, 1_000u64).drop, Landing::MoveRunning { from: 2, to: 3 });
		let mut D = Drag::begin(row(false), 3, 180.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(-500.0, 50.0, glass(), &S, 1_000u64);
		assert_eq!(D.target(), 2);

	}

	#[test]
	fn the_places_and_the_separator_cannot_be_picked_up() {

		let S = slots();
		for Fixed in 4..7 {
			assert!(Drag::begin(row(true), Fixed, 100.0, &S, SLIDE_MS, 0.0).is_none());
		}

	}

	#[test]
	fn leaving_the_dock_far_above_puts_everything_back_and_a_drop_there_does_nothing() {

		let S = slots();
		let mut D = Drag::begin(row(true), 0, 22.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(100.0, 50.0, glass(), &S, 1_000u64);
		assert_eq!(D.target(), 1);
		assert!(D.moved(100.0, -60.0, glass(), &S, 1_000u64 + 20));
		assert!(D.is_outside());
		assert_eq!(D.target(), 0);
		assert!((D.held_x(&S, 1_000u64 + 20 + u64::from(SLIDE_MS)) - 12.0).abs() < 1e-3);
		let End = D.clone().finish(true, &S, 1_000u64 + 30);
		assert_eq!(End.drop, Landing::Nothing);
		assert_eq!(End.order, vec![0, 1, 2, 3, 4, 5, 6]);
		D.moved(100.0, 50.0, glass(), &S, 1_000u64 + 40);
		assert!(!D.is_outside());
		assert_eq!(D.target(), 1);

	}

	#[test]
	fn cancelling_with_escape_or_the_right_button_puts_everything_back() {

		let S = slots();
		let mut D = Drag::begin(row(true), 1, 80.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(20.0, 50.0, glass(), &S, 1_000u64);
		assert_eq!(D.target(), 0);
		let End = D.finish(false, &S, 1_000u64 + 5);
		assert_eq!(End.drop, Landing::Nothing);
		assert_eq!(End.order, vec![0, 1, 2, 3, 4, 5, 6]);
		assert!(End.slides[1].from < -50.0 && End.slides[1].from > -61.0, "{:?}", End.slides[1]);

	}

	#[test]
	fn a_pointer_that_is_beside_under_or_far_above_the_glass_is_off_the_dock() {

		let G = [100.0, 12.0, 300.0, 72.0];
		assert!(!off_island(200.0, 50.0, G));
		assert!(!off_island(100.0, 12.0, G), "the glass's corners are on it");
		assert!(!off_island(400.0, 84.0, G));
		assert!(!off_island(200.0, 12.0 - fw_win::dock::layout::HEADROOM, G));
		assert!(off_island(200.0, 12.0 - fw_win::dock::layout::HEADROOM - 1.0, G));
		assert!(off_island(99.0, 50.0, G) && off_island(401.0, 50.0, G));
		assert!(off_island(200.0, 85.0, G));

	}

	#[test]
	fn the_drag_remembers_where_the_pointer_was_last() {

		let S = slots();
		let mut D = Drag::begin(row(true), 0, 22.0, &S, SLIDE_MS, 0.0).unwrap();
		assert_eq!(D.pointer(), None);
		D.moved(70.0, 130.0, glass(), &S, 1_000u64);
		assert_eq!(D.pointer(), Some((70.0, 130.0)));

	}

	#[test]
	fn the_right_press_that_puts_an_icon_back_is_swallowed_by_both_handlers_and_only_once() {

		let mut G = RightGuard::default();
		G.press(false);
		assert!(!G.icon_up() && !G.row_up());
		G.press(true);
		assert!(G.icon_up(), "the icon's handler is stopped");
		assert!(G.row_up(), "and so is the row's, which no longer sees a drag");
		assert!(!G.icon_up() && !G.row_up(), "the next release is a real one");

	}

	#[test]
	fn a_swallowed_release_that_never_came_does_not_swallow_the_next_click() {

		let mut G = RightGuard::default();
		G.press(true);
		G.press(false);
		assert!(!G.icon_up() && !G.row_up());

	}

	fn model_items() -> Vec<DockItem> {

		use fw_win::dock::model;
		let Pins = vec![pin_of("a"), pin_of("b")];
		model::merge(&Pins, vec![running("x", 2), running("y", 3)], 0)

	}

	#[test]
	fn only_a_drop_that_changes_the_pins_is_told_to_the_file_and_it_is_told_by_position() {

		let Items = model_items();
		let Pins = vec![pin_of("a"), pin_of("b")];
		let Positions = |p: Option<Vec<Placed>>| -> Vec<String> {
			p.unwrap().iter().map(|X| match X {
				Placed::Existing(I) => I.to_string(),
				Placed::New(A) => A.name.clone(),
			}).collect()
		};
		assert_eq!(Positions(placed(Landing::MovePinned { from: 0, to: 1 }, &Items, &Pins)), ["1", "0"]);
		assert_eq!(Positions(placed(Landing::MovePinned { from: 1, to: 0 }, &Items, &Pins)), ["1", "0"]);
		assert_eq!(Positions(placed(Landing::Pin { from: 2, at: 1 }, &Items, &Pins)), ["0", "X", "1"]);
		assert_eq!(Positions(placed(Landing::Pin { from: 3, at: 0 }, &Items, &Pins)), ["Y", "0", "1"]);
		assert!(placed(Landing::MoveRunning { from: 2, to: 3 }, &Items, &Pins).is_none());
		assert!(placed(Landing::Nothing, &Items, &Pins).is_none());
		assert!(placed(Landing::MovePinned { from: 0, to: 5 }, &Items, &Pins).is_none());
		assert!(placed(Landing::Pin { from: 4, at: 0 }, &Items, &Pins).is_none(), "the separator is not an app");

	}

	#[test]
	fn what_the_file_gets_is_the_order_the_model_shows() {

		use fw_win::dock::ownpins::PinFile;
		let Items = model_items();
		let K = kinds(&Items);
		let S = slots();
		let FileOf = |Pins: &[fw_win::dock::PinnedApp]| {
			let mut F = PinFile::default();
			F.seed(Pins);
			F
		};
		let names = |F: &PinFile| F.pins.iter().map(|p| p.name.to_lowercase()).collect::<Vec<_>>();
		let Pins = vec![pin_of("a"), pin_of("b")];
		let mut D = Drag::begin(K.clone(), 0, 22.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(70.0, 50.0, glass(), &S, 1_000u64);
		let End = D.finish(true, &S, 1_000u64);
		let (mut P2, mut Seen) = (Pins.clone(), Vec::new());
		let PlacedOrder = placed(End.drop, &Items, &Pins).unwrap();
		assert!(apply_landing(End.drop, &Items, &mut P2, &mut Seen));
		let mut F = FileOf(&Pins);
		assert!(F.apply_order(&PlacedOrder, &["a".to_string(), "b".to_string()], |_| true));
		assert_eq!(names(&F), P2.iter().map(|p| p.name.to_lowercase()).collect::<Vec<_>>(), "the file and the model agree");
		assert_eq!(names(&F), ["b", "a"]);
		let mut D = Drag::begin(K, 2, 130.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(66.0, 50.0, glass(), &S, 1_000u64);
		let End = D.finish(true, &S, 1_000u64);
		let (mut P3, mut Seen) = (Pins.clone(), Vec::new());
		let PlacedOrder = placed(End.drop, &Items, &Pins).unwrap();
		assert!(apply_landing(End.drop, &Items, &mut P3, &mut Seen));
		let mut F = FileOf(&Pins);
		assert!(F.apply_order(&PlacedOrder, &["a".to_string(), "b".to_string()], |_| true));
		assert_eq!(names(&F), P3.iter().map(|p| p.name.to_lowercase()).collect::<Vec<_>>());
		assert_eq!(names(&F), ["a", "x", "b"]);

	}

	fn middle_without_idle_pins(Pins: &[fw_win::dock::PinnedApp], Groups: Vec<(String, Vec<fw_win::tasklist::Task>)>) -> Vec<DockItem> {

		let mut Items = fw_win::dock::model::merge(Pins, Groups, 0);
		Items.retain(|I| !matches!(I, DockItem::App(a) if a.pinned && !a.running()));
		Items

	}

	#[test]
	fn a_pinned_app_moves_past_another_with_an_idle_pin_between_them_on_the_left_island() {

		let Pins = vec![pin_of("a"), pin_of("b"), pin_of("c")];
		let Groups = || vec![running("a", 1), running("c", 3)];
		let Items = middle_without_idle_pins(&Pins, Groups());
		assert_eq!(names(&Items), ["a*", "c*"]);
		let (mut Moved, mut Seen) = (Pins.clone(), Vec::new());
		assert!(apply_landing(Landing::MovePinned { from: 1, to: 0 }, &Items, &mut Moved, &mut Seen));
		assert_eq!(names(&middle_without_idle_pins(&Moved, Groups())), ["c*", "a*"]);
		let mut Moved = Pins.clone();
		assert!(apply_landing(Landing::MovePinned { from: 0, to: 1 }, &Items, &mut Moved, &mut Seen));
		assert_eq!(names(&middle_without_idle_pins(&Moved, Groups())), ["c*", "a*"]);
		let mut F = fw_win::dock::ownpins::PinFile::default();
		F.seed(&Pins);
		assert!(F.apply_order(&placed(Landing::MovePinned { from: 0, to: 1 }, &Items, &Pins).unwrap(), &["a".into(), "b".into(), "c".into()], |_| true));
		assert_eq!(F.pins.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), Moved.iter().map(|p| p.name.as_str()).collect::<Vec<_>>());
		let Groups = || vec![running("a", 1), running("c", 3), running("x", 4)];
		let Items = middle_without_idle_pins(&Pins, Groups());
		let mut Pinned = Pins.clone();
		assert!(apply_landing(Landing::Pin { from: 2, at: 1 }, &Items, &mut Pinned, &mut Seen));
		assert_eq!(names(&middle_without_idle_pins(&Pinned, Groups())), ["a*", "x*", "c*"]);

	}

	fn bell_slots() -> Vec<(f32, f32)> {
		vec![(12.0, 68.0), (90.0, 60.0), (160.0, 52.0), (222.0, 48.0), (280.0, 1.0), (291.0, 44.0), (345.0, 44.0)]
	}

	fn four_pinned() -> Vec<Kind> {
		vec![Kind::Pinned, Kind::Pinned, Kind::Pinned, Kind::Pinned, Kind::Fixed, Kind::Fixed, Kind::Fixed]
	}

	#[test]
	fn slots_of_different_widths_do_not_make_the_target_flip_back_and_forth_near_a_boundary() {

		let S = bell_slots();
		let mut D = Drag::begin(four_pinned(), 0, 30.0, &S, SLIDE_MS, 0.0).unwrap();
		let (mut Last, mut changes) = (D.target(), 0);
		let mut X = 30.0;
		while X < 330.0 {
			D.moved(X, 50.0, glass(), &S, 1_000u64);
			assert!(D.target() >= Last, "the target went back from {Last} to {} at x = {X}", D.target());
			if D.target() != Last {
				changes += 1;
				Last = D.target();
			}
			X += 0.25;
		}
		assert_eq!((Last, changes), (3, 3));
		while X > 30.0 {
			D.moved(X, 50.0, glass(), &S, 1_000u64);
			assert!(D.target() <= Last, "the target went forward from {Last} to {} at x = {X}", D.target());
			Last = D.target();
			X -= 0.25;
		}
		assert_eq!(Last, 0);

	}

	#[test]
	fn a_drag_that_ends_where_it_began_changes_nothing() {

		let S = slots();
		let mut D = Drag::begin(row(true), 1, 80.0, &S, SLIDE_MS, 0.0).unwrap();
		D.moved(84.0, 50.0, glass(), &S, 1_000u64);
		assert_eq!(D.finish(true, &S, 1_000u64).drop, Landing::Nothing);

	}
}
