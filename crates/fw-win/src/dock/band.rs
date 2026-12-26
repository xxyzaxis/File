use super::layout::{DockEdge, Rect, edge_axes};

pub const MAX_REASSERT: u8 = 3;
pub const MAX_REGISTER_TRIES: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayId {
	pub hwnd: isize,
	pub pid: u32,
	pub start: u64,
}

pub fn announcement_is_restart(Registered: bool, AtRegistration: Option<TrayId>, Now: Option<TrayId>) -> bool {
	match (Registered, AtRegistration, Now) {
		(true, Some(Then), Some(Now)) => Then != Now,
		_ => true,
	}
}

pub trait AppBarCalls {
	fn register(&mut self) -> bool;
	fn query(&mut self, Edge: Rect) -> Rect;
	fn set_pos(&mut self, Rc: Rect);
	fn remove(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
	Unchanged,
	Set(Rect),
	Released,
	RegisterFailed,
}

pub fn in_effect(Band: Rect, Work: Rect) -> bool {
	Work.bottom <= Band.top
}

#[derive(Debug, Default)]
pub struct Band {
	registered: bool,
	edge: DockEdge,
	granted: Option<Rect>,
	reasserts: u8,
	announced: bool,
}

impl Band {
	pub fn new() -> Band {
		Band::default()
	}

	pub fn registered(&self) -> bool {
		self.registered
	}

	pub fn granted(&self) -> Option<Rect> {
		self.granted
	}

	pub fn announced(&mut self) {

		self.registered = false;
		self.granted = None;
		self.reasserts = 0;
		self.announced = true;

	}

	pub fn apply(&mut self, Api: &mut dyn AppBarCalls, Want: Option<i32>, View: Option<(Rect, Rect)>) -> Applied {
		self.apply_on(Api, Want, View, DockEdge::Bottom)
	}

	pub fn apply_on(&mut self, Api: &mut dyn AppBarCalls, Want: Option<i32>, View: Option<(Rect, Rect)>, Edge: DockEdge) -> Applied {

		if self.edge != Edge && Want.is_some() {
			if self.registered {
				Api.remove();
				self.registered = false;
			}
			self.edge = Edge;
			self.reasserts = 0;
			self.granted = None;
		}
		let Some(Thickness) = Want else {
			if self.registered {
				Api.remove();
				self.registered = false;
			}
			self.reasserts = 0;
			return if self.granted.take().is_some() { Applied::Released } else { Applied::Unchanged };
		};
		let Some((Monitor, Work)) = View else { return Applied::Unchanged };
		if !self.registered {
			if !Api.register() {
				if !self.announced {
					return Applied::RegisterFailed;
				}
				Api.remove();
				if !Api.register() {
					return Applied::RegisterFailed;
				}
			}
			self.registered = true;
			self.announced = false;
			self.reasserts = 0;
		}
		let mut Logical = edge_axes(Api.query(Monitor), Edge);
		Logical.top = Logical.bottom - Thickness;
		let Rc = edge_axes(Logical, Edge);
		if self.granted != Some(Rc) {
			self.reasserts = 0;
		} else if in_effect(Logical, edge_axes(Work, Edge)) {
			self.reasserts = 0;
			return Applied::Unchanged;
		} else if self.reasserts >= MAX_REASSERT {
			return Applied::Unchanged;
		} else {
			self.reasserts += 1;
		}
		Api.set_pos(Rc);
		self.granted = Some(Rc);
		Applied::Set(Rc)

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const MON: Rect = Rect::new(0, 0, 2560, 1440);

	struct Fake {
		explorer_has_us: bool,
		accept_new: bool,
		work: Rect,
		calls: Vec<&'static str>,
		honours: bool,
	}

	impl Fake {
		fn new() -> Fake {
			Fake { explorer_has_us: false, accept_new: true, work: Rect::new(0, 0, 2560, 1440 - 48i32), calls: Vec::new(), honours: true }
		}
		fn restart(&mut self) {

			self.explorer_has_us = false;
			self.work = Rect::new(0, 0, 2560, 1440 - 48i32);

		}
		fn count(&self, What: &str) -> usize {
			self.calls.iter().filter(|C| **C == What).count()
		}
	}

	impl AppBarCalls for Fake {
		fn register(&mut self) -> bool {

			self.calls.push("new");
			if self.explorer_has_us {
				return false;
			}
			if self.accept_new {
				self.explorer_has_us = true;
			}
			self.accept_new

		}
		fn query(&mut self, Edge: Rect) -> Rect {

			self.calls.push("query");
			assert!(self.explorer_has_us, "a query without a registration");
			Rect { bottom: Edge.bottom - 48i32, ..Edge }

		}
		fn set_pos(&mut self, Rc: Rect) {

			self.calls.push("setpos");
			assert!(self.explorer_has_us, "a setpos without a registration");
			if self.honours {
				self.work.bottom = Rc.top;
			}

		}
		fn remove(&mut self) {

			self.calls.push("remove");
			self.explorer_has_us = false;
			self.work = Rect::new(0, 0, 2560, 1440 - 48i32);

		}
	}

	#[test]
	fn the_right_edge_reservation_uses_screen_coordinates_and_releases() {

		struct RightBar(Fake);

		impl AppBarCalls for RightBar {
			fn register(&mut self) -> bool { self.0.register() }
			fn query(&mut self, Rc: Rect) -> Rect {
				edge_axes(self.0.query(edge_axes(Rc, DockEdge::Right)), DockEdge::Right)
			}
			fn set_pos(&mut self, Rc: Rect) {
				self.0.set_pos(edge_axes(Rc, DockEdge::Right));
			}
			fn remove(&mut self) { self.0.remove(); }
		}

		let mut Band = Band::new();
		let mut Bar = RightBar(Fake::new());
		let Monitor = edge_axes(MON, DockEdge::Right);
		let Work = edge_axes(Bar.0.work, DockEdge::Right);
		let Expected = Rect::new(Monitor.right - 48i32 - 78i32, Monitor.top, Monitor.right - 48i32, Monitor.bottom);
		assert_eq!(Band.apply_on(&mut Bar, Some(78i32), Some((Monitor, Work)), DockEdge::Right), Applied::Set(Expected));
		let Work = edge_axes(Bar.0.work, DockEdge::Right);
		assert_eq!(Band.apply_on(&mut Bar, Some(78i32), Some((Monitor, Work)), DockEdge::Right), Applied::Unchanged);
		assert_eq!(Band.apply_on(&mut Bar, None, None, DockEdge::Bottom), Applied::Released);
		assert!(!Band.registered());

	}

	fn go(B: &mut Band, F: &mut Fake, Want: Option<i32>) -> Applied {

		let View = Some((MON, F.work));
		B.apply(F, Want, View)

	}

	#[test]
	fn the_first_apply_registers_asks_and_sets() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		let R = go(&mut B, &mut F, Some(78i32));
		assert_eq!(R, Applied::Set(Rect::new(0, 1440 - 48i32 - 78i32, 2560, 1440 - 48i32)));
		assert_eq!(F.calls, ["new", "query", "setpos"]);
		assert_eq!(F.work.bottom, 1440 - 48i32 - 78i32, "the work area is 2560x1314 as in the trial's before-picture");
		assert!(B.registered());

	}

	#[test]
	fn a_second_apply_with_the_band_in_effect_sends_nothing() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		go(&mut B, &mut F, Some(78i32));
		F.calls.clear();
		assert_eq!(go(&mut B, &mut F, Some(78i32)), Applied::Unchanged);
		assert_eq!(F.calls, ["query"], "one question, no new SETPOS (it would only cause another notification)");

	}

	#[test]
	fn a_taskbar_announcement_makes_it_register_and_set_again_once() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		go(&mut B, &mut F, Some(78i32));
		F.restart();
		F.calls.clear();
		B.announced();
		assert_eq!(B.granted(), None);
		let R = go(&mut B, &mut F, Some(78i32));
		assert!(matches!(R, Applied::Set(_)));
		assert_eq!(F.calls, ["new", "query", "setpos"], "one registration and one SETPOS per announcement");
		assert_eq!(F.work.bottom, 1440 - 48i32 - 78i32, "back to 2560x1314");

	}

	#[test]
	fn an_announcement_that_is_not_an_explorer_restart_keeps_exactly_one_registration() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		go(&mut B, &mut F, Some(78i32));
		F.calls.clear();
		B.announced();
		let R = go(&mut B, &mut F, Some(78i32));
		assert!(matches!(R, Applied::Set(_)), "{R:?}: the band is not left forgotten");
		assert_eq!(F.calls, ["new", "remove", "new", "query", "setpos"]);
		assert!(F.explorer_has_us && B.registered());
		assert_eq!(F.work.bottom, 1440 - 48i32 - 78i32, "the work area keeps the band");
		F.calls.clear();
		assert_eq!(go(&mut B, &mut F, Some(78i32)), Applied::Unchanged);
		assert_eq!(F.calls, ["query"]);

	}

	#[test]
	fn a_refusal_without_an_announcement_does_not_remove_anything() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		F.accept_new = false;
		assert_eq!(go(&mut B, &mut F, Some(78i32)), Applied::RegisterFailed);
		assert_eq!(go(&mut B, &mut F, Some(78i32)), Applied::RegisterFailed);
		assert_eq!(F.calls, ["new", "new"], "no ABM_REMOVE for a registration that was never ours");

	}

	#[test]
	fn a_work_area_that_lost_the_band_after_our_registration_is_set_again() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		go(&mut B, &mut F, Some(78i32));
		F.work = Rect::new(0, 0, 2560, 1440 - 48i32);
		F.calls.clear();
		let R = go(&mut B, &mut F, Some(78i32));
		assert!(matches!(R, Applied::Set(_)));
		assert_eq!(F.calls, ["query", "setpos"], "no new registration (we still have one), but the position is sent again");
		assert_eq!(F.work.bottom, 1440 - 48i32 - 78i32);
		assert_eq!(go(&mut B, &mut F, Some(78i32)), Applied::Unchanged, "and then it is left alone");

	}

	#[test]
	fn something_that_keeps_taking_the_band_away_is_not_fought_for_ever() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		F.honours = false;
		assert!(matches!(go(&mut B, &mut F, Some(78i32)), Applied::Set(_)));
		for _ in 0..MAX_REASSERT {
			assert!(matches!(go(&mut B, &mut F, Some(78i32)), Applied::Set(_)));
		}
		let Before = F.count("setpos");
		assert_eq!(go(&mut B, &mut F, Some(78i32)), Applied::Unchanged);
		assert_eq!(go(&mut B, &mut F, Some(78i32)), Applied::Unchanged);
		assert_eq!(F.count("setpos"), Before, "no more after the limit");
		B.announced();
		F.restart();
		F.honours = true;
		assert!(matches!(go(&mut B, &mut F, Some(78i32)), Applied::Set(_)));
		assert_eq!(F.work.bottom, 1440 - 48i32 - 78i32);

	}

	#[test]
	fn a_refused_registration_is_reported_and_tried_again_on_the_next_apply() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		F.accept_new = false;
		assert_eq!(go(&mut B, &mut F, Some(78i32)), Applied::RegisterFailed);
		assert_eq!(F.calls, ["new"], "nothing is asked of a toolbar that is not registered");
		assert!(!B.registered());
		F.accept_new = true;
		assert!(matches!(go(&mut B, &mut F, Some(78i32)), Applied::Set(_)));

	}

	#[test]
	fn a_changed_thickness_or_edge_is_set_without_a_new_registration() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		go(&mut B, &mut F, Some(78i32));
		F.calls.clear();
		assert!(matches!(go(&mut B, &mut F, Some(78i32 + 10)), Applied::Set(r) if r.height() == 78i32 + 10));
		assert_eq!(F.calls, ["query", "setpos"]);

	}

	#[test]
	fn giving_the_band_back_removes_the_registration_once() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		assert_eq!(B.apply(&mut F, None, None), Applied::Unchanged, "nothing to give back");
		assert!(F.calls.is_empty());
		go(&mut B, &mut F, Some(78i32));
		F.calls.clear();
		assert_eq!(B.apply(&mut F, None, None), Applied::Released);
		assert_eq!(F.calls, ["remove"]);
		assert_eq!(B.apply(&mut F, None, None), Applied::Unchanged);
		assert_eq!(F.calls, ["remove"]);
		assert_eq!(F.work.bottom, 1440 - 48i32);

	}

	#[test]
	fn without_a_readable_monitor_nothing_is_asked() {

		let (mut B, mut F) = (Band::new(), Fake::new());
		assert_eq!(B.apply(&mut F, Some(78i32), None), Applied::Unchanged);
		assert!(F.calls.is_empty());

	}

	#[test]
	fn a_taskbar_announcement_from_another_program_is_not_a_restart_when_explorers_taskbar_is_the_same_one() {

		let Tray = TrayId { hwnd: 0x1001, pid: 8800, start: 7 };
		assert!(!announcement_is_restart(true, Some(Tray), Some(Tray)));
		assert!(announcement_is_restart(true, Some(Tray), Some(TrayId { hwnd: 0x2002, pid: 9900, start: 99 })));
		assert!(announcement_is_restart(true, Some(Tray), Some(TrayId { start: 8, ..Tray })));
		assert!(announcement_is_restart(true, Some(Tray), Some(TrayId { pid: 8801, ..Tray })));
		assert!(announcement_is_restart(true, None, Some(Tray)));
		assert!(announcement_is_restart(true, Some(Tray), None));
		assert!(announcement_is_restart(false, Some(Tray), Some(Tray)));

	}

	#[test]
	fn the_band_counts_as_in_effect_only_when_the_work_area_ends_above_it() {

		let Band = Rect::new(0, 1300, 2560, 1392);
		assert!(in_effect(Band, Rect::new(0, 0, 2560, 1300)));
		assert!(in_effect(Band, Rect::new(0, 0, 2560, 1200)));
		assert!(!in_effect(Band, Rect::new(0, 0, 2560, 1392)));

	}
}
