use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};

use std::time::{Duration, Instant};

use gpui::{Bounds, IntoElement, Pixels, Styled, Window, canvas, div, px};
use fw_win::glass::LensSpec;

pub fn forced() -> bool {

	static ON: OnceLock<bool> = OnceLock::new();
	*ON.get_or_init(|| std::env::var("FOLDWICK_GLASS").is_ok_and(|V| !V.is_empty() && V != "0"))

}

static FAILURE: Mutex<Option<String>> = Mutex::new(None);

pub fn failure() -> Option<String> {
	FAILURE.lock().unwrap_or_else(|P| P.into_inner()).clone()
}

pub fn set_failure(Why: Option<String>) {
	*FAILURE.lock().unwrap_or_else(|P| P.into_inner()) = Why;
}

pub fn no_device(Why: &str) -> bool {
	Why.contains("cannot create the D3D11 device")
}

pub fn note_failure(Why: &str) {
	if no_device(Why) && crate::settings::glass_gpu() {
		log::warn!("glass: no graphics device for HyperGlass on this PC; Acrylic is used in its place for this run: {Why}");
		crate::settings::set_glass_no_device(true);
	}
}

static SHOWN: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static SHOWN_ANY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_shown(Hwnd: isize, On: bool) {

	let mut V = SHOWN.lock().unwrap_or_else(|P| P.into_inner());
	V.retain(|&H| H != Hwnd);
	if On && Hwnd != 0 {
		V.push(Hwnd);
	}
	SHOWN_ANY.store(!V.is_empty(), std::sync::atomic::Ordering::Relaxed);

}

pub fn shown(Hwnd: isize) -> bool {
	SHOWN_ANY.load(std::sync::atomic::Ordering::Relaxed) && SHOWN.lock().unwrap_or_else(|P| P.into_inner()).contains(&Hwnd)
}

static LIQUID_POPUPS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static LIQUID_POPUPS_ANY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_liquid_popup(Hwnd: isize, On: bool) {

	let mut V = LIQUID_POPUPS.lock().unwrap_or_else(|P| P.into_inner());
	V.retain(|&H| H != Hwnd);
	if On && Hwnd != 0 {
		V.push(Hwnd);
	}
	LIQUID_POPUPS_ANY.store(!V.is_empty(), std::sync::atomic::Ordering::Relaxed);

}

pub(crate) fn liquid_decision(WindowShowsGlass: bool, PopupOverGlass: bool) -> bool {
	WindowShowsGlass || PopupOverGlass
}

pub fn liquid(Hwnd: isize) -> bool {

	let Popup = LIQUID_POPUPS_ANY.load(std::sync::atomic::Ordering::Relaxed) && LIQUID_POPUPS.lock().unwrap_or_else(|P| P.into_inner()).contains(&Hwnd);
	liquid_decision(shown(Hwnd), Popup)

}

pub(crate) fn keep_out_of_capture(Hwnd: isize) {
	if Hwnd != 0 {
		fw_win::glass::exclude_from_capture(Hwnd, true);
	}
}

pub const SLOT_SIDEBAR: u8 = 0;
pub const SLOT_SETTINGS: u8 = 1;
pub const SLOT_TAB: u8 = 2;
pub const SLOT_NEW_TAB: u8 = 3;

pub fn key_of<T: Hash + ?Sized>(What: &T) -> u64 {

	let mut H = std::collections::hash_map::DefaultHasher::new();
	What.hash(&mut H);
	H.finish()

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LensShape {
	Row,
	Tab { radius: f32 },
	Circle,
}

#[cfg(test)]
pub(crate) fn lens_spec(Key: u64, Rect: [f32; 4], Clip: [f32; 4], Scale: f32) -> Option<LensSpec> {
	shape_spec(LensShape::Row, Key, Rect, Clip, Scale)
}

pub(crate) fn shape_spec(Shape: LensShape, Key: u64, Rect: [f32; 4], Clip: [f32; 4], Scale: f32) -> Option<LensSpec> {

	let IsOk = |A: &[f32; 4]| A.iter().all(|V| V.is_finite());
	if !IsOk(&Rect) || !IsOk(&Clip) || !Scale.is_finite() || Scale <= 0.0 || Rect[2] <= 0.0 || Rect[3] <= 0.0 {
		return None;
	}
	let (Rect, Radius) = match Shape {
		LensShape::Row => (Rect, (Rect[3] / 2.0).min(14.0f32)),
		LensShape::Tab { radius: Radius } => {
			if !Radius.is_finite() {
				return None;
			}
			let R = Radius.clamp(0.0, 12.0f32).min(Rect[2] / 2.0).min(Rect[3] / 2.0);
			(Rect, R)
		}
		LensShape::Circle => {
			let D = Rect[3];
			([Rect[0] + (Rect[2] - D) / 2.0, Rect[1], D, D], D / 2.0)
		}
	};
	let Dev = |A: [f32; 4]| [A[0] * Scale, A[1] * Scale, A[2] * Scale, A[3] * Scale];
	Some(LensSpec { key: Key, rect: Dev(Rect), clip: Dev(Clip), radius: Radius * Scale })

}

#[derive(Default)]
pub(crate) struct LensMemory {
	sent: BTreeMap<(isize, u8), LensSpec>,
}

impl LensMemory {
	pub(crate) fn changed(&mut self, Hwnd: isize, Slot: u8, Now: Option<LensSpec>) -> bool {

		if self.sent.get(&(Hwnd, Slot)).copied() == Now {
			return false;
		}
		match Now {
			Some(L) => self.sent.insert((Hwnd, Slot), L),
			None => self.sent.remove(&(Hwnd, Slot)),
		};
		true

	}

	pub(crate) fn forget(&mut self, Hwnd: isize) {
		self.sent.retain(|&(H, _), _| H != Hwnd);
	}
}

static LENSES: Mutex<LensMemory> = Mutex::new(LensMemory { sent: BTreeMap::new() });

fn lenses() -> std::sync::MutexGuard<'static, LensMemory> {
	LENSES.lock().unwrap_or_else(|P| P.into_inner())
}

fn rect_of(B: Bounds<Pixels>) -> [f32; 4] {
	[f32::from(B.origin.x), f32::from(B.origin.y), f32::from(B.size.width), f32::from(B.size.height)]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LensPhase {
	Rest,
	Moving,
	Settling,
}

const SETTLE: Duration = Duration::from_millis(140);
const OVERLAP: Duration = Duration::from_millis(70);
const GLIDE: Duration = Duration::from_millis(450);

#[derive(Clone, Copy)]
struct Track {
	key: u64,
	rect: [f32; 4],
	clip: [f32; 4],
	last_move: Option<Instant>,
	since: Instant,
}

fn phase_at(LastMove: Option<Instant>, Now: Instant) -> LensPhase {
	match LastMove.map(|t| Now.saturating_duration_since(t)) {
		None => LensPhase::Rest,
		Some(D) if D < SETTLE => LensPhase::Moving,
		Some(D) if D < SETTLE + OVERLAP => LensPhase::Settling,
		Some(_) => LensPhase::Rest,
	}
}

fn note(Track: &mut Option<Track>, Key: u64, Rect: [f32; 4], Clip: [f32; 4], Now: Instant) -> LensPhase {

	let Near = |A: &[f32; 4], B: &[f32; 4]| A.iter().zip(B).all(|(X, Y)| (X - Y).abs() < 0.05);
	let (LastMove, Since) = match Track {
		Some(t) if t.key == Key => {
			if Near(&t.rect, &Rect) && Near(&t.clip, &Clip) || Now.saturating_duration_since(t.since) < GLIDE {
				(t.last_move, t.since)
			} else {
				(Some(Now), t.since)
			}
		}
		_ => (None, Now),
	};
	*Track = Some(Track { key: Key, rect: Rect, clip: Clip, last_move: LastMove, since: Since });
	phase_at(LastMove, Now)

}

static TRACKS: Mutex<BTreeMap<(isize, u8), Track>> = Mutex::new(BTreeMap::new());

fn tracks() -> std::sync::MutexGuard<'static, BTreeMap<(isize, u8), Track>> {
	TRACKS.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn lens_phase(Hwnd: isize, Slot: u8) -> LensPhase {
	phase_at(tracks().get(&(Hwnd, Slot)).and_then(|t| t.last_move), Instant::now())
}

pub fn row_radius(Height: f32) -> Pixels {
	px((Height / 2.0).min(14.0f32))
}

pub fn lens_stand_in(Dark: bool, Height: f32) -> impl IntoElement {

	let (Fill, Edge) = if Dark { (0.085, 0.20) } else { (0.55, 0.60) };
	div()
		.absolute()
		.top_0()
		.left_0()
		.size_full()
		.rounded(px((Height / 2.0).min(14.0f32)))
		.bg(gpui::hsla(0., 0., 1., Fill))
		.border_1()
		.border_color(gpui::hsla(0., 0., 1., Edge))

}

pub fn report_lens(window: &mut Window, Slot: u8, Key: u64, Shape: LensShape, Rect: Bounds<Pixels>, Clip: Bounds<Pixels>) {

	let Hwnd = crate::look::window::hwnd_of(window);
	if Hwnd == 0 || !shown(Hwnd) {
		return;
	}
	let (R, c) = (rect_of(Rect), rect_of(Clip));
	let Spec = shape_spec(Shape, Key, R, c, window.scale_factor());
	if Spec.is_none() {
		clear_lens(Hwnd, Slot, false);
		return;
	}
	let Phase = {
		let mut t = tracks();
		let mut Cur = t.get(&(Hwnd, Slot)).copied();
		let Ph = note(&mut Cur, Key, R, c, Instant::now());
		if let Some(Cur) = Cur {
			t.insert((Hwnd, Slot), Cur);
		}
		Ph
	};
	match Phase {
		LensPhase::Moving => {
			if lenses().changed(Hwnd, Slot, None) {
				fw_win::glass::set_lens(Hwnd, Slot, None, false);
			}
			window.request_animation_frame();
		}
		LensPhase::Settling => {
			if lenses().changed(Hwnd, Slot, Spec) {
				fw_win::glass::set_lens(Hwnd, Slot, Spec, false);
			}
			window.request_animation_frame();
		}
		LensPhase::Rest => {
			if lenses().changed(Hwnd, Slot, Spec) {
				fw_win::glass::set_lens(Hwnd, Slot, Spec, crate::settings::animations());
			}
		}
	}

}

pub fn lens_probe(Slot: u8, Key: u64) -> impl IntoElement {
	lens_probe_shaped(Slot, Key, LensShape::Row)
}

pub fn lens_probe_shaped(Slot: u8, Key: u64, Shape: LensShape) -> impl IntoElement {
	canvas(
		move |Bounds, window, _| {
			let mut Clip = window.content_mask().bounds;
			if matches!(Shape, LensShape::Tab { .. }) {
				let Hwnd = crate::look::window::hwnd_of(window);
				let (UseClip, Remember) = strip_clip(rect_of(Clip), rect_of(Bounds), strips().get(&Hwnd).copied());
				if Remember {
					strips().insert(Hwnd, UseClip);
				}
				Clip = Bounds { origin: gpui::point(px(UseClip[0]), px(UseClip[1])), size: gpui::size(px(UseClip[2]), px(UseClip[3])) };
			}
			report_lens(window, Slot, Key, Shape, Bounds, Clip);
		},
		|_, _, _, _| {},
	)
	.absolute()
	.top_0()
	.left_0()
	.size_full()
}

static STRIPS: Mutex<BTreeMap<isize, [f32; 4]>> = Mutex::new(BTreeMap::new());

fn strips() -> std::sync::MutexGuard<'static, BTreeMap<isize, [f32; 4]>> {
	STRIPS.lock().unwrap_or_else(|P| P.into_inner())
}

fn strip_clip(Mask: [f32; 4], Tab: [f32; 4], Remembered: Option<[f32; 4]>) -> ([f32; 4], bool) {

	if Mask[2] > Tab[2] + 0.5 {
		return (Mask, true);
	}
	match Remembered {
		Some(S) => {
			let (X0, X1) = (S[0].min(Tab[0]), (S[0] + S[2]).max(Tab[0] + Tab[2]));
			([X0, S[1], X1 - X0, S[3]], false)
		}
		None => (Mask, false),
	}

}

pub fn clear_lens(Hwnd: isize, Slot: u8, Fade: bool) {

	if Hwnd == 0 {
		return;
	}
	tracks().remove(&(Hwnd, Slot));
	if !shown(Hwnd) {
		lenses().forget(Hwnd);
		return;
	}
	if lenses().changed(Hwnd, Slot, None) {
		fw_win::glass::set_lens(Hwnd, Slot, None, Fade && crate::settings::animations());
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct StripFrame {
	pub on_screen: bool,
	pub tab_claimed: bool,
	pub plus_claimed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LensPlan {
	pub clear_sidebar: Option<bool>,
	pub settings_owner: bool,
	pub clear_tab: Option<bool>,
	pub clear_new_tab: Option<bool>,
}

pub(crate) fn lens_plan(GlassOn: bool, SidebarOnScreen: bool, SidebarClaimed: bool, SettingsFocused: bool, Strip: StripFrame) -> LensPlan {
	LensPlan {
		clear_sidebar: (GlassOn && !SidebarClaimed).then_some(SidebarOnScreen),
		settings_owner: GlassOn && SettingsFocused,
		clear_tab: (GlassOn && !Strip.tab_claimed).then_some(Strip.on_screen),
		clear_new_tab: (GlassOn && !Strip.plus_claimed).then_some(Strip.on_screen),
	}
}

pub fn forget_window(Hwnd: isize) {

	lenses().forget(Hwnd);
	tracks().retain(|&(H, _), _| H != Hwnd);
	strips().remove(&Hwnd);

}

#[cfg(test)]
mod tests {
	use super::{LensPhase, OVERLAP, SETTLE};
	use std::time::{Duration, Instant};

	#[test]
	fn a_growing_tab_does_not_clip_the_lens_that_slides_to_it() {

		let Strip = [40.0, 0.0, 900.0, 34.0];
		assert_eq!(super::strip_clip(Strip, [200.0, 2.0, 180.0, 32.0], None), (Strip, true));
		let Own = [380.0, 2.0, 40.0, 32.0];
		assert_eq!(super::strip_clip(Own, Own, Some(Strip)), (Strip, false));
		let Beyond = [940.0, 2.0, 120.0, 32.0];
		assert_eq!(super::strip_clip(Beyond, Beyond, Some(Strip)), ([40.0, 0.0, 1020.0, 34.0], false));
		assert_eq!(super::strip_clip(Own, Own, None), (Own, false));

	}

	#[test]
	fn a_row_that_moves_has_no_lens_until_it_has_stood_still() {

		let T0 = Instant::now();
		let mut Tr = None;
		let (A, B, Clip) = ([8.0, 100.0, 200.0, 32.0], [8.0, 76.0, 200.0, 32.0], [0.0, 0.0, 240.0, 600.0]);
		assert_eq!(super::note(&mut Tr, 1, A, Clip, T0), LensPhase::Rest);
		assert_eq!(super::note(&mut Tr, 1, A, Clip, T0 + Duration::from_millis(16)), LensPhase::Rest);
		assert_eq!(super::note(&mut Tr, 1, [8.0, 100.0, 120.0, 32.0], Clip, T0 + Duration::from_millis(60)), LensPhase::Rest);
		assert_eq!(super::note(&mut Tr, 1, A, Clip, T0 + Duration::from_millis(120)), LensPhase::Rest);
		let T1 = T0 + Duration::from_secs(2);
		assert_eq!(super::note(&mut Tr, 1, B, Clip, T1), LensPhase::Moving);
		assert_eq!(super::note(&mut Tr, 1, B, Clip, T1 + SETTLE - Duration::from_millis(1)), LensPhase::Moving);
		assert_eq!(super::note(&mut Tr, 1, B, Clip, T1 + SETTLE + Duration::from_millis(1)), LensPhase::Settling);
		assert_eq!(super::note(&mut Tr, 1, B, Clip, T1 + SETTLE + OVERLAP + Duration::from_millis(1)), LensPhase::Rest);
		let T2 = T1 + Duration::from_secs(1);
		assert_eq!(super::note(&mut Tr, 1, A, Clip, T2), LensPhase::Moving);
		assert_eq!(super::note(&mut Tr, 1, B, Clip, T2 + Duration::from_millis(100)), LensPhase::Moving);
		assert_eq!(super::note(&mut Tr, 1, B, Clip, T2 + Duration::from_millis(100) + SETTLE - Duration::from_millis(1)), LensPhase::Moving);
		let T3 = T2 + Duration::from_secs(1);
		assert_eq!(super::note(&mut Tr, 1, B, [0.0, 0.0, 240.0, 500.0], T3), LensPhase::Moving);
		assert_eq!(super::note(&mut Tr, 2, A, Clip, T3 + Duration::from_millis(5)), LensPhase::Rest);
		assert_eq!(super::note(&mut Tr, 2, B, Clip, T3 + Duration::from_millis(5) + super::GLIDE - Duration::from_millis(1)), LensPhase::Rest);
		assert_eq!(super::note(&mut Tr, 2, A, Clip, T3 + Duration::from_millis(5) + super::GLIDE + Duration::from_millis(1)), LensPhase::Moving);

	}

	fn spec(Key: u64, Y: f32) -> super::LensSpec {
		super::lens_spec(Key, [8.0, Y, 200.0, 32.0], [0.0, 0.0, 240.0, 600.0], 1.0).unwrap()
	}

	#[test]
	fn logical_px_become_device_px() {

		let L = super::lens_spec(7, [10.0, 20.0, 200.0, 40.0], [0.0, 5.0, 240.0, 600.0], 1.5).unwrap();
		assert_eq!(L.key, 7);
		assert_eq!(L.rect, [15.0, 30.0, 300.0, 60.0]);
		assert_eq!(L.clip, [0.0, 7.5, 360.0, 900.0]);
		assert_eq!(L.radius, 21.0);

	}

	#[test]
	fn a_low_row_gets_a_capsule_a_tall_one_the_capped_radius() {

		let Low = super::lens_spec(1, [0.0, 0.0, 100.0, 24.0], [0.0; 4], 2.0).unwrap();
		assert_eq!(Low.radius, 24.0);
		let Tall = super::lens_spec(1, [0.0, 0.0, 100.0, 80.0], [0.0; 4], 1.0).unwrap();
		assert_eq!(Tall.radius, 14.0);

	}

	#[test]
	fn a_lens_that_cannot_be_drawn_is_none() {

		let c = [0.0, 0.0, 10.0, 10.0];
		assert!(super::lens_spec(1, [0.0, 0.0, 0.0, 10.0], c, 1.0).is_none());
		assert!(super::lens_spec(1, [0.0, 0.0, 10.0, -1.0], c, 1.0).is_none());
		assert!(super::lens_spec(1, [f32::NAN, 0.0, 10.0, 10.0], c, 1.0).is_none());
		assert!(super::lens_spec(1, [0.0, 0.0, 10.0, 10.0], [0.0, 0.0, f32::INFINITY, 1.0], 1.0).is_none());
		assert!(super::lens_spec(1, [0.0, 0.0, 10.0, 10.0], c, 0.0).is_none());

	}

	#[test]
	fn the_same_lens_again_is_not_sent() {

		let mut M = super::LensMemory::default();
		assert!(M.changed(5, 0, Some(spec(1, 10.0))), "the first one is new");
		assert!(!M.changed(5, 0, Some(spec(1, 10.0))), "the same again");
		assert!(M.changed(5, 0, Some(spec(1, 12.0))), "moved by a scroll");
		assert!(M.changed(5, 0, Some(spec(2, 12.0))), "another entry");
		assert!(M.changed(5, 0, None), "taken off");
		assert!(!M.changed(5, 0, None), "nothing there, nothing to take off");

	}

	#[test]
	fn windows_and_slots_have_their_own_memory() {

		let mut M = super::LensMemory::default();
		assert!(M.changed(5, 0, Some(spec(1, 10.0))));
		assert!(M.changed(6, 0, Some(spec(1, 10.0))), "another window");
		assert!(M.changed(5, 1, Some(spec(1, 10.0))), "another slot");
		assert!(!M.changed(5, 0, Some(spec(1, 10.0))));
		assert!(!M.changed(6, 0, Some(spec(1, 10.0))));

	}

	#[test]
	fn forgetting_a_window_sends_its_lenses_again_and_leaves_the_others() {

		let mut M = super::LensMemory::default();
		M.changed(5, 0, Some(spec(1, 10.0)));
		M.changed(5, 1, Some(spec(2, 50.0)));
		M.changed(6, 0, Some(spec(3, 10.0)));
		M.forget(5);
		assert!(M.changed(5, 0, Some(spec(1, 10.0))));
		assert!(M.changed(5, 1, Some(spec(2, 50.0))));
		assert!(!M.changed(6, 0, Some(spec(3, 10.0))), "the other window is untouched");
		M.forget(5);
		assert!(!M.changed(5, 0, None));

	}

	#[test]
	fn keys_follow_the_entry_not_the_place() {

		use fw_core::history::Location;
		let A = Location::Path("C:\\Users\\a\\Desktop".into());
		let B = Location::Path("C:\\Users\\a\\Downloads".into());
		assert_eq!(super::key_of(&A), super::key_of(&A.clone()));
		assert_ne!(super::key_of(&A), super::key_of(&B));
		assert_ne!(super::key_of(&Location::Home), super::key_of(&Location::Settings));

	}

	#[test]
	fn without_glass_nothing_is_sent_or_remembered() {

		assert!(!super::shown(901));
		super::clear_lens(901, super::SLOT_SIDEBAR, true);
		super::clear_lens(0, super::SLOT_SETTINGS, false);
		super::forget_window(901);

	}

	#[test]
	fn failure_is_kept_and_cleared() {

		super::set_failure(Some("no duplication".into()));
		assert_eq!(super::failure().as_deref(), Some("no duplication"));
		super::set_failure(None);
		assert_eq!(super::failure(), None);

	}

	#[test]
	fn shown_windows_are_remembered_one_by_one() {

		assert!(!super::shown(41));
		super::set_shown(41, true);
		super::set_shown(42, true);
		assert!(super::shown(41) && super::shown(42) && !super::shown(43));
		super::set_shown(41, false);
		assert!(!super::shown(41) && super::shown(42));
		super::set_shown(42, false);
		assert!(!super::shown(42));

	}

	#[test]
	fn a_frame_without_a_claim_clears_and_the_focused_pane_owns_the_settings_lens() {

		use super::{LensPlan, StripFrame, lens_plan};
		let none = StripFrame::default();
		let Both = StripFrame { on_screen: true, tab_claimed: true, plus_claimed: true };
		assert_eq!(
			lens_plan(true, true, true, true, Both),
			LensPlan { clear_sidebar: None, settings_owner: true, clear_tab: None, clear_new_tab: None }
		);
		assert_eq!(lens_plan(true, true, false, false, Both).clear_sidebar, Some(true));
		assert_eq!(lens_plan(true, false, false, false, Both).clear_sidebar, Some(false));
		assert!(!lens_plan(true, true, true, false, Both).settings_owner);
		assert_eq!(
			lens_plan(false, true, false, true, none),
			LensPlan { clear_sidebar: None, settings_owner: false, clear_tab: None, clear_new_tab: None }
		);

	}

	#[test]
	fn the_tab_lenses_follow_the_strip() {

		use super::{StripFrame, lens_plan};
		let Plan = |GlassOn, Strip| lens_plan(GlassOn, true, true, false, Strip);
		let Shown = StripFrame { on_screen: true, tab_claimed: true, plus_claimed: true };
		assert_eq!((Plan(true, Shown).clear_tab, Plan(true, Shown).clear_new_tab), (None, None));
		let NoTab = StripFrame { tab_claimed: false, ..Shown };
		assert_eq!((Plan(true, NoTab).clear_tab, Plan(true, NoTab).clear_new_tab), (Some(true), None));
		let Hidden = StripFrame::default();
		assert_eq!((Plan(true, Hidden).clear_tab, Plan(true, Hidden).clear_new_tab), (Some(false), Some(false)));
		assert_eq!((Plan(false, Hidden).clear_tab, Plan(false, Hidden).clear_new_tab), (None, None));
		assert_eq!((Plan(false, Shown).clear_tab, Plan(false, Shown).clear_new_tab), (None, None));
		let OnlyPlus = StripFrame { on_screen: true, tab_claimed: false, plus_claimed: true };
		assert_eq!((Plan(true, OnlyPlus).clear_tab, Plan(true, OnlyPlus).clear_new_tab), (Some(true), None));

	}

	#[test]
	fn the_slots_are_all_different_and_inside_the_engine() {

		let Slots = [super::SLOT_SIDEBAR, super::SLOT_SETTINGS, super::SLOT_TAB, super::SLOT_NEW_TAB];
		for (I, A) in Slots.iter().enumerate() {
			assert!((*A as usize) < fw_win::glass::MAX_LENSES);
			assert!(Slots[I + 1..].iter().all(|b| A != b), "slot {A} is used twice");
		}

	}

	#[test]
	fn the_plus_lens_is_a_circle_of_the_buttons_height_centred_on_it() {

		use super::{LensShape, shape_spec};
		let Strip = [0.0, 0.0, 600.0, 40.0];
		let L = shape_spec(LensShape::Circle, 9, [300.0, 8.0, 28.0, 28.0], Strip, 1.0).unwrap();
		assert_eq!((L.rect, L.radius, L.clip), ([300.0, 8.0, 28.0, 28.0], 14.0, Strip));
		let L = shape_spec(LensShape::Circle, 9, [300.0, 8.0, 40.0, 28.0], Strip, 2.0).unwrap();
		assert_eq!(L.rect, [612.0, 16.0, 56.0, 56.0]);
		assert_eq!(L.radius, 28.0, "half the (device) height: a circle");
		assert_eq!(L.rect[2], L.rect[3]);

	}

	#[test]
	fn a_tab_lens_is_the_tab_itself_with_its_corners_round() {

		use super::{LensShape, shape_spec};
		let Strip = [0.0, 0.0, 600.0, 40.0];
		let L = shape_spec(LensShape::Tab { radius: 8.0 }, 5, [50.0, 10.0, 140.0, 28.0], Strip, 1.0).unwrap();
		assert_eq!(L.rect, [50.0, 10.0, 140.0, 28.0], "the tab's own box: nothing below it is cut off");
		assert_eq!(L.clip, Strip, "the clip is the strip, not the tab");
		assert_eq!(L.radius, 8.0);
		let L = shape_spec(LensShape::Tab { radius: 8.0 }, 5, [50.0, 10.0, 140.0, 28.0], Strip, 1.5).unwrap();
		assert_eq!((L.rect, L.clip[3], L.radius), ([75.0, 15.0, 210.0, 42.0], 60.0, 12.0));
		assert_eq!(shape_spec(LensShape::Tab { radius: 20.0 }, 5, [0.0, 0.0, 100.0, 32.0], Strip, 1.0).unwrap().radius, 12.0);
		assert_eq!(shape_spec(LensShape::Tab { radius: 0.0 }, 5, [0.0, 0.0, 100.0, 32.0], Strip, 1.0).unwrap().rect[3], 32.0);
		assert_eq!(shape_spec(LensShape::Tab { radius: 12.0 }, 5, [0.0, 0.0, 100.0, 20.0], Strip, 1.0).unwrap().radius, 10.0);
		assert_eq!(shape_spec(LensShape::Tab { radius: 12.0 }, 5, [0.0, 0.0, 10.0, 32.0], Strip, 1.0).unwrap().radius, 5.0);
		assert!(shape_spec(LensShape::Tab { radius: f32::NAN }, 5, [0.0, 0.0, 100.0, 32.0], Strip, 1.0).is_none());
		assert!(shape_spec(LensShape::Tab { radius: 8.0 }, 5, [0.0, 0.0, 0.0, 32.0], Strip, 1.0).is_none());

	}

	#[test]
	fn a_row_shape_is_what_lens_spec_always_made() {

		use super::{LensShape, lens_spec, shape_spec};
		let (Rect, Clip) = ([8.0, 100.0, 200.0, 32.0], [0.0, 0.0, 240.0, 600.0]);
		assert_eq!(shape_spec(LensShape::Row, 3, Rect, Clip, 1.25), lens_spec(3, Rect, Clip, 1.25));

	}

	#[test]
	fn the_liquid_look_is_for_glass_windows_and_their_popups_only() {

		use super::liquid_decision;
		assert!(!liquid_decision(false, false), "Mica, Acrylic, Solid and every window without glass stay classic");
		assert!(liquid_decision(true, false), "a window that shows glass");
		assert!(liquid_decision(false, true), "a popup opened from one");
		assert!(liquid_decision(true, true));
		assert!(!super::liquid(7001));
		super::set_liquid_popup(7001, true);
		assert!(super::liquid(7001) && !super::liquid(7002));
		super::set_liquid_popup(7001, false);
		assert!(!super::liquid(7001));
		super::set_liquid_popup(0, true);
		assert!(!super::liquid(0));
		super::set_shown(7003, true);
		assert!(super::liquid(7003));
		super::set_shown(7003, false);
		assert!(!super::liquid(7003));

	}

	#[test]
	fn a_popup_without_glass_is_left_alone() {
		super::keep_out_of_capture(0);
	}
}
