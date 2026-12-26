use std::path::PathBuf;

use fw_core::desktop::geom::Rect;
use fw_win::snip::clip::Written;
use fw_win::snip::geom::Monitor;

pub const TOOLBAR_W: f32 = 404.0;
pub const TOOLBAR_H: f32 = 52.0;
pub const TOOLBAR_TOP: f32 = 20.0;

pub const NOTICE_W: f32 = 440.0;
pub const NOTICE_H: f32 = 60.0;
pub const NOTICE_BOTTOM: f32 = 96.0;
pub const NOTICE_MS: u64 = 6_000;

fn scale_of(M: &Monitor) -> f32 {
	if M.scale.is_finite() && M.scale > 0.0 { M.scale } else { 1.0 }
}

fn centred(Across: &Rect, Y: i32, W: f32, H: f32, Scale: f32) -> Rect {

	let (Dw, Dh) = ((W * Scale).round() as i32, (H * Scale).round() as i32);
	let Left = Across.left + (Across.width() - Dw) / 2;
	Rect::new(Left, Y, Left + Dw, Y + Dh)

}

pub fn toolbar_rect(M: &Monitor) -> Rect {

	let S = scale_of(M);
	centred(&M.rect, M.rect.top + (TOOLBAR_TOP * S).round() as i32, TOOLBAR_W, TOOLBAR_H, S)

}

pub fn notice_rect(M: &Monitor, Work: &Rect) -> Rect {

	let S = scale_of(M);
	let Area = if Work.is_empty() { M.rect } else { Work.intersect(&M.rect) };
	let Area = if Area.is_empty() { M.rect } else { Area };
	let H = (NOTICE_H * S).round() as i32;
	let Y = (Area.bottom - (NOTICE_BOTTOM * S).round() as i32 - H).max(Area.top);
	centred(&Area, Y, NOTICE_W, NOTICE_H, S)

}

pub fn toolbar_monitor(Pointer: Option<(i32, i32)>, Monitors: &[Monitor]) -> usize {
	Pointer.and_then(|P| fw_win::snip::geom::nearest_monitor(P, Monitors)).unwrap_or(0)
}

pub fn notice_monitor(Region: &Rect, Monitors: &[Monitor]) -> usize {

	let Mid = ((Region.left + Region.right) / 2, (Region.top + Region.bottom) / 2);
	fw_win::snip::geom::nearest_monitor(Mid, Monitors).unwrap_or(0)

}

pub type LRect = (f32, f32, f32, f32);

pub fn clip_to(Hole: LRect, W: f32, H: f32) -> Option<LRect> {

	let (L, T) = (Hole.0.max(0.0), Hole.1.max(0.0));
	let (R, B) = ((Hole.0 + Hole.2).min(W), (Hole.1 + Hole.3).min(H));
	(R > L && B > T).then_some((L, T, R - L, B - T))

}

pub fn dim_strips(W: f32, H: f32, Hole: Option<LRect>) -> Vec<LRect> {

	let Some((Hx, Hy, Hw, Hh)) = Hole.and_then(|R| clip_to(R, W, H)) else {
		return vec![(0.0, 0.0, W, H)];
	};
	let mut V = Vec::with_capacity(4);
	if Hy > 0.0 {
		V.push((0.0, 0.0, W, Hy));
	}
	if Hy + Hh < H {
		V.push((0.0, Hy + Hh, W, H - (Hy + Hh)));
	}
	if Hx > 0.0 {
		V.push((0.0, Hy, Hx, Hh));
	}
	if Hx + Hw < W {
		V.push((Hx + Hw, Hy, W - (Hx + Hw), Hh));
	}
	V

}

pub fn size_text(W: i32, H: i32) -> String {
	format!("{W} \u{d7} {H}")
}

pub fn label_width(Chars: usize) -> f32 {
	Chars as f32 * 7.6 + 22.0
}

pub const LABEL_H: f32 = 26.0;

#[derive(Clone, Debug)]
pub struct Outcome {
	pub size: Option<(u32, u32)>,
	pub copied: Result<Written, String>,
	pub saved: Option<Result<PathBuf, String>>,
	pub has_png: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Headline {
	Copied,
	CopiedAndSaved,
	SavedOnly,
	NotCopied,
	Failed,
}

pub fn headline(O: &Outcome) -> Headline {

	let Copied = O.copied.is_ok();
	let Saved = matches!(O.saved, Some(Ok(_)));
	match (O.size.is_some(), Copied, Saved) {
		(false, ..) => Headline::Failed,
		(true, true, true) => Headline::CopiedAndSaved,
		(true, true, false) => Headline::Copied,
		(true, false, true) => Headline::SavedOnly,
		(true, false, false) => Headline::NotCopied,
	}

}

pub fn offers_save(O: &Outcome) -> bool {
	O.has_png && !matches!(O.saved, Some(Ok(_)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextRead {
	Reading,
	Copied { first_line: String },
	Empty,
	NoLanguage,
	Failed,
}

pub fn offers_text(O: &Outcome, Text: Option<&TextRead>) -> bool {
	O.has_png && Text.is_none_or(|T| *T == TextRead::Failed)
}

pub fn notice_expired(ElapsedMs: u64, Hovered: bool, Saving: bool) -> bool {
	!Hovered && !Saving && ElapsedMs >= NOTICE_MS
}

pub const SESSION_MAX_MS: u64 = 120_000;
pub const CAPTURE_MAX_MS: u64 = 10_000;
pub const FOREGROUND_GRACE_MS: u64 = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
	ForegroundChanged,
	DisplaysChanged,
	TimedOut,
}

#[derive(Clone, Copy, Debug)]
pub struct SessionWatch {
	foreground: isize,
	baseline_ours: bool,
	screen: [i32; 5],
}

impl SessionWatch {
	#[cfg(test)]
	pub fn new(Foreground: isize, Screen: [i32; 5]) -> SessionWatch {
		Self::new_with_ours(Foreground, false, Screen)
	}

	pub fn new_with_ours(Foreground: isize, Ours: bool, Screen: [i32; 5]) -> SessionWatch {
		SessionWatch { foreground: Foreground, baseline_ours: Ours, screen: Screen }
	}

	#[cfg(test)]
	pub fn check(&mut self, ElapsedMs: u64, ForegroundNow: isize, Ours: bool, ScreenNow: [i32; 5]) -> Option<EndReason> {
		self.check_drag(ElapsedMs, ForegroundNow, Ours, false, ScreenNow)
	}

	pub fn check_drag(&mut self, ElapsedMs: u64, ForegroundNow: isize, Ours: bool, Dragging: bool, ScreenNow: [i32; 5]) -> Option<EndReason> {

		if ScreenNow != self.screen {
			return Some(EndReason::DisplaysChanged);
		}
		if ElapsedMs >= SESSION_MAX_MS {
			return Some(EndReason::TimedOut);
		}
		if ForegroundNow == 0 || Ours {
			return None;
		}
		if ElapsedMs < FOREGROUND_GRACE_MS || self.baseline_ours || Dragging {
			self.foreground = ForegroundNow;
			self.baseline_ours = false;
			return None;
		}
		(ForegroundNow != self.foreground).then_some(EndReason::ForegroundChanged)

	}
}

pub fn nothing_left(Capturing: bool, Working: usize, Session: bool, Notice: bool) -> bool {
	!Capturing && Working == 0 && !Session && !Notice
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EscWatch {
	seen_up: bool,
	was_down: bool,
}

impl EscWatch {
	pub fn feed(&mut self, Down: bool) -> bool {

		let Pressed = Down && self.seen_up && !self.was_down;
		if !Down {
			self.seen_up = true;
		}
		self.was_down = Down;
		Pressed

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn mon(L: i32, T: i32, R: i32, B: i32, Scale: f32) -> Monitor {
		Monitor { rect: Rect::new(L, T, R, B), scale: Scale }
	}

	#[test]
	fn the_toolbar_is_centred_at_the_top_in_device_pixels() {

		let R = toolbar_rect(&mon(0, 0, 1920, 1080, 1.0));
		assert_eq!((R.width(), R.height()), (404, 52));
		assert_eq!(R.left, (1920 - 404) / 2);
		assert_eq!(R.top, 20);
		let R = toolbar_rect(&mon(-2560, -400, 0, 1040, 1.5));
		assert_eq!((R.width(), R.height()), (606, 78));
		assert_eq!(R.top, -400 + 30);
		assert_eq!(R.left, -2560 + (2560 - 606) / 2);
		assert!(R.right <= 0 && R.left >= -2560, "inside its own monitor, which has a negative origin");

	}

	#[test]
	fn the_notice_sits_above_the_bottom_of_the_work_area_and_inside_the_monitor() {

		let M = mon(0, 0, 1920, 1080, 1.0);
		let Work = Rect::new(0, 0, 1920, 1040);
		let R = notice_rect(&M, &Work);
		assert_eq!((R.width(), R.height()), (440, 60));
		assert_eq!(R.bottom, 1040 - 96);
		assert_eq!(R.left, (1920 - 440) / 2);
		assert_eq!(notice_rect(&M, &Rect::default()).bottom, 1080 - 96);
		assert_eq!(notice_rect(&M, &Rect::new(5000, 0, 6000, 500)).bottom, 1080 - 96);
		let Tiny = mon(0, 0, 800, 120, 1.0);
		assert!(notice_rect(&Tiny, &Tiny.rect).top >= 0);

	}

	#[test]
	fn a_nonsense_scale_is_one() {

		let R = toolbar_rect(&mon(0, 0, 1000, 500, 0.0));
		assert_eq!(R.width(), 404);

	}

	#[test]
	fn the_toolbar_goes_to_the_monitor_under_the_pointer_and_the_notice_to_the_one_with_the_region() {

		let Ms = [mon(0, 0, 1920, 1080, 1.0), mon(-1440, -560, 0, 2000, 1.5)];
		assert_eq!(toolbar_monitor(Some((100, 100)), &Ms), 0);
		assert_eq!(toolbar_monitor(Some((-100, 100)), &Ms), 1);
		assert_eq!(toolbar_monitor(None, &Ms), 0);
		assert_eq!(toolbar_monitor(Some((500, 1500)), &Ms), 0, "a gap between monitors is the nearest one's");
		assert_eq!(notice_monitor(&Rect::new(-1000, 0, -800, 100), &Ms), 1);
		assert_eq!(notice_monitor(&Rect::new(10, 10, 110, 60), &Ms), 0);
		assert_eq!(notice_monitor(&Rect::new(-90, -110, 400, 200), &Ms), 0);

	}

	#[test]
	fn with_no_hole_everything_is_dimmed() {

		assert_eq!(dim_strips(100.0, 50.0, None), vec![(0.0, 0.0, 100.0, 50.0)]);
		assert_eq!(dim_strips(100.0, 50.0, Some((200.0, 10.0, 30.0, 30.0))), vec![(0.0, 0.0, 100.0, 50.0)]);

	}

	fn assert_partition(W: f32, H: f32, Hole: LRect) {

		let Strips = dim_strips(W, H, Some(Hole));
		let Clipped = clip_to(Hole, W, H);
		let Area = |R: &LRect| R.2 * R.3;
		let Total: f32 = Strips.iter().map(Area).sum::<f32>() + Clipped.map_or(0.0, |C| Area(&C));
		assert!((Total - W * H).abs() < 0.01, "{Strips:?} + {Clipped:?} do not make {W}x{H}");
		for (I, A) in Strips.iter().enumerate() {
			assert!(A.2 > 0.0 && A.3 > 0.0, "empty strip {A:?}");
			for B in &Strips[I + 1..] {
				let (Ox, Oy) = ((A.0 + A.2).min(B.0 + B.2) - A.0.max(B.0), (A.1 + A.3).min(B.1 + B.3) - A.1.max(B.1));
				assert!(Ox <= 0.0 || Oy <= 0.0, "{A:?} overlaps {B:?}");
			}
		}

	}

	#[test]
	fn the_four_strips_and_the_hole_make_the_window_exactly() {

		assert_partition(200.0, 100.0, (50.0, 20.0, 80.0, 40.0));
		assert_partition(200.0, 100.0, (0.0, 0.0, 80.0, 40.0));
		assert_partition(200.0, 100.0, (120.0, 60.0, 80.0, 40.0));
		assert_partition(200.0, 100.0, (0.0, 0.0, 200.0, 100.0));
		assert!(dim_strips(200.0, 100.0, Some((0.0, 0.0, 200.0, 100.0))).is_empty(), "a clear window needs no dim");
		assert_partition(200.0, 100.0, (-40.0, -10.0, 100.0, 50.0));
		assert_eq!(clip_to((-40.0, -10.0, 100.0, 50.0), 200.0, 100.0), Some((0.0, 0.0, 60.0, 40.0)));
		assert_partition(200.0, 100.0, (150.0, 80.0, 500.0, 500.0));

	}

	#[test]
	fn the_size_label_reads_width_times_height() {

		assert_eq!(size_text(1280, 720), "1280 \u{d7} 720");
		assert!(label_width(size_text(1280, 720).chars().count()) > label_width(size_text(9, 9).chars().count()));

	}

	fn outcome(Size: bool, Copied: bool, Saved: Option<bool>, Png: bool) -> Outcome {
		Outcome {
			size: Size.then_some((10, 10)),
			copied: if Copied { Ok(Written::All) } else { Err("busy".into()) },
			saved: Saved.map(|IsOk| if IsOk { Ok(PathBuf::from("x.png")) } else { Err("disk full".into()) }),
			has_png: Png,
		}
	}

	#[test]
	fn the_notice_says_what_became_of_the_snip() {

		assert_eq!(headline(&outcome(true, true, None, true)), Headline::Copied);
		assert_eq!(headline(&outcome(true, true, Some(true), true)), Headline::CopiedAndSaved);
		assert_eq!(headline(&outcome(true, true, Some(false), true)), Headline::Copied, "a file that failed to write does not make the copy worse");
		assert_eq!(headline(&outcome(true, false, Some(true), true)), Headline::SavedOnly);
		assert_eq!(headline(&outcome(true, false, None, true)), Headline::NotCopied);
		assert_eq!(headline(&outcome(false, false, None, false)), Headline::Failed);

	}

	#[test]
	fn kaydet_is_offered_only_while_there_is_a_picture_not_yet_written() {

		assert!(offers_save(&outcome(true, true, None, true)));
		assert!(offers_save(&outcome(true, false, None, true)), "the clipboard failed: the file is still a way to keep it");
		assert!(offers_save(&outcome(true, true, Some(false), true)), "an automatic save that failed can be tried by hand");
		assert!(!offers_save(&outcome(true, true, Some(true), true)), "already saved");
		assert!(!offers_save(&outcome(false, false, None, false)), "no picture");

	}

	#[test]
	fn metni_kopyala_is_offered_once_while_there_is_a_picture_and_again_after_a_failure() {

		let O = outcome(true, true, None, true);
		assert!(offers_text(&O, None));
		assert!(!offers_text(&O, Some(&TextRead::Reading)));
		assert!(!offers_text(&O, Some(&TextRead::Copied { first_line: "x".into() })));
		assert!(!offers_text(&O, Some(&TextRead::Empty)), "nothing more to find in the same picture");
		assert!(!offers_text(&O, Some(&TextRead::NoLanguage)), "the same answer would come again");
		assert!(offers_text(&O, Some(&TextRead::Failed)));
		assert!(!offers_text(&outcome(false, false, None, false), None), "no picture");

	}

	#[test]
	fn the_notice_stays_while_pointed_at_or_saving_and_goes_after_its_time() {

		assert!(!notice_expired(NOTICE_MS - 1, false, false));
		assert!(notice_expired(NOTICE_MS, false, false));
		assert!(!notice_expired(NOTICE_MS * 10, true, false));
		assert!(!notice_expired(NOTICE_MS * 10, false, true));

	}

	#[test]
	fn an_overlay_nobody_closed_goes_when_another_program_comes_to_the_front_or_the_screen_changes_or_it_is_too_old() {

		let Screen = [0, 0, 2560, 1440, 1];
		let mut W = SessionWatch::new(0x1000, Screen);
		assert_eq!(W.check(60_000, 0x1000, false, Screen), None);
		assert_eq!(W.check(60_000, 0x2000, false, Screen), Some(EndReason::ForegroundChanged));
		assert_eq!(W.check(60_000, 0, false, Screen), None);
		assert_eq!(W.check(60_000, 0x3000, true, Screen), None);
		assert_eq!(W.check(1_000, 0x1000, false, [0, 0, 4480, 1440, 2]), Some(EndReason::DisplaysChanged));
		assert_eq!(W.check(SESSION_MAX_MS - 1, 0x1000, false, Screen), None);
		assert_eq!(W.check(SESSION_MAX_MS, 0x1000, false, Screen), Some(EndReason::TimedOut));

	}

	#[test]
	fn the_foreground_is_not_judged_while_it_is_still_settling() {

		let Screen = [0, 0, 1920, 1080, 1];
		let mut W = SessionWatch::new(0x10, Screen);
		assert_eq!(W.check(50, 0x20, false, Screen), None, "inside the grace time the newer window is taken as the baseline");
		assert_eq!(W.check(FOREGROUND_GRACE_MS - 1, 0x20, false, Screen), None);
		assert_eq!(W.check(FOREGROUND_GRACE_MS, 0x20, false, Screen), None, "and it is the one to stay with");
		assert_eq!(W.check(FOREGROUND_GRACE_MS + 10, 0x10, false, Screen), Some(EndReason::ForegroundChanged));
		let mut W = SessionWatch::new(0x10, Screen);
		assert_eq!(W.check(10, 0x10, false, [0, 0, 1280, 720, 1]), Some(EndReason::DisplaysChanged));

	}

	#[test]
	fn closing_our_panel_or_dragging_does_not_cancel_on_foreground_handoff() {

		let Screen = [0, 0, 1920, 1080, 1];
		let mut W = SessionWatch::new_with_ours(0x10, true, Screen);
		assert_eq!(W.check_drag(FOREGROUND_GRACE_MS + 100, 0x20, false, false, Screen), None);
		assert_eq!(W.check_drag(FOREGROUND_GRACE_MS + 200, 0x20, false, false, Screen), None);
		assert_eq!(W.check_drag(FOREGROUND_GRACE_MS + 300, 0x30, false, false, Screen), Some(EndReason::ForegroundChanged));
		let mut D = SessionWatch::new(0x10, Screen);
		assert_eq!(D.check_drag(FOREGROUND_GRACE_MS + 50, 0x20, false, true, Screen), None);
		assert_eq!(D.check_drag(FOREGROUND_GRACE_MS + 100, 0x20, false, false, Screen), None);

	}

	#[test]
	fn a_snip_process_does_not_end_under_work_that_is_still_going() {

		assert!(nothing_left(false, 0, false, false));
		assert!(!nothing_left(true, 0, false, false), "the picture is being taken");
		assert!(!nothing_left(false, 1, false, false), "a copy or a Kaydet is writing: closing the notice must not end the process under it");
		assert!(!nothing_left(false, 0, true, false), "the overlay is up");
		assert!(!nothing_left(false, 0, false, true), "the notice is up");

	}

	#[test]
	fn escape_counts_once_per_press_and_never_for_a_key_already_down() {

		let mut E = EscWatch::default();
		assert!(!E.feed(true));
		assert!(!E.feed(true));
		assert!(!E.feed(false));
		assert!(E.feed(true), "a fresh press");
		assert!(!E.feed(true), "still down: not another press");
		assert!(!E.feed(false));
		assert!(E.feed(true));
		let mut Idle = EscWatch::default();
		assert!(!Idle.feed(false) && !Idle.feed(false));

	}
}
