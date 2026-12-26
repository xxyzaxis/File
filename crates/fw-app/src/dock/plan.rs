use std::time::Duration;

use fw_win::dock::clock::ClockLines;
use fw_win::dock::hover::Slot;
use fw_win::dock::layout::{ICON_REST, MIDDLE_HEIGHT, Rect, SEPARATOR_WIDTH};
use fw_win::dock::magnify::{self, Frame};
use fw_win::weather::Condition;

pub const SIDE_PAD: f32 = 8.0;
pub const LOGO: f32 = 32.0;
pub const LOGO_GAP: f32 = 8.0;
pub const SEARCH_W: f32 = 220.0;
pub const SEARCH_H: f32 = 32.0;
pub const FIELD_PAD_X: f32 = 12.0;
pub const FIELD_ICON: f32 = 14.0;
pub const FIELD_GAP: f32 = 8.0;
#[cfg(test)]
pub const SEARCH_TEXT_ROOM: f32 = SEARCH_W - 2.0 * FIELD_PAD_X - FIELD_ICON - FIELD_GAP;
pub const SEARCH_LEFT: f32 = SIDE_PAD + LOGO + LOGO_GAP;
pub const WEATHER_GAP: f32 = 12.0;
pub const WEATHER_ICON: f32 = 18.0;
pub const WEATHER_TEXT_GAP: f32 = 6.0;

pub const MIN_MIDDLE_ROOM: f32 = 320.0;
pub const STALE_AFTER: Duration = Duration::from_secs(2 * 60 * 60);

pub fn weather_width_lines(Temp: &str, Condition: Option<&str>) -> f32 {
	WEATHER_ICON + WEATHER_TEXT_GAP + weather_text_width(Temp, Condition)
}

pub fn weather_text_width(Temp: &str, Condition: Option<&str>) -> f32 {

	let Top = Temp.chars().count() as f32 * 8.5f32;
	let Sub = Condition.map_or(0.0, |c| {
		let Full = c.chars().filter(|&c| wide(c)).count();
		Full as f32 * 11.0f32 + (c.chars().count() - Full) as f32 * 6.4f32
	});
	Top.max(Sub)

}

pub fn left_width(WeatherText: Option<&str>) -> f32 {
	left_width_lines(WeatherText, None)
}

pub fn left_width_lines(Temp: Option<&str>, Condition: Option<&str>) -> f32 {
	left_width_with(shown_search(fw_win::dock::monitors::Search::Field), Temp, Condition)
}

pub fn left_width_with(search: Option<fw_win::dock::monitors::Search>, Temp: Option<&str>, Condition: Option<&str>) -> f32 {

	use fw_win::dock::monitors::Search;
	let SearchPart = match search {
		Some(Search::Field) => LOGO_GAP + SEARCH_W,
		Some(Search::Button) => LOGO_GAP + SEARCH_BUTTON,
		None => 0.0,
	};
	SIDE_PAD + LOGO + SearchPart + Temp.map_or(0.0, |T| WEATHER_GAP + weather_width_lines(T, Condition)) + SIDE_PAD

}

pub(super) fn left_trailing_pad(Merged: bool) -> f32 {
	if Merged { 0.0 } else { SIDE_PAD }
}

pub const MERGED_ICON: f32 = ICON_REST;
pub const MERGED_PAD: f32 = fw_win::dock::layout::DOCK_PADDING;
pub fn merged_gap() -> f32 {
	fw_win::dock::layout::icon_gap()
}

pub(super) fn left_length(Home: bool, search: fw_win::dock::monitors::Search, Vertical: bool, Merged: bool, Temp: Option<&str>, Condition: Option<&str>) -> f32 {

	if Merged {
		let Shown = shown_search(search);
		let ShowLogo = Vertical || Home || secondary_logo(Shown);
		let Button = Vertical || Shown == Some(fw_win::dock::monitors::Search::Button);
		let LogoPart = if ShowLogo { MERGED_ICON } else { 0.0 };
		let SearchPart = match Shown {
			Some(_) if Button => (if ShowLogo { merged_gap() } else { 0.0 }) + MERGED_ICON,
			Some(_) => (if ShowLogo { merged_gap() } else { 0.0 }) + SEARCH_W,
			None => 0.0,
		};
		let WeatherPart = if Vertical {
			if Temp.is_some() { WEATHER_GAP + 36.0 } else { 0.0 }
		} else if Home {
			Temp.map_or(0.0, |T| WEATHER_GAP + weather_width_lines(T, Condition))
		} else {
			0.0
		};
		return MERGED_PAD + LogoPart + SearchPart + WeatherPart;
	}
	let Full = if Vertical {
		2.0 * SIDE_PAD + LOGO
			+ if shown_search(search).is_some() { LOGO_GAP + SEARCH_BUTTON } else { 0.0 }
			+ if Temp.is_some() { WEATHER_GAP + 36.0 } else { 0.0 }
	} else if Home {
		left_width_with(shown_search(search), Temp, Condition)
	} else {
		left_width_secondary(search)
	};
	Full - SIDE_PAD + left_trailing_pad(Merged)

}

static SEARCH_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_search_mode(Mode: crate::settings::DockSearch) {

	use crate::settings::DockSearch;
	SEARCH_MODE.store(match Mode { DockSearch::Field => 0, DockSearch::Icon => 1, DockSearch::Hidden => 2 }, std::sync::atomic::Ordering::Relaxed);

}

pub fn shown_search(Room: fw_win::dock::monitors::Search) -> Option<fw_win::dock::monitors::Search> {
	search_for(
		match SEARCH_MODE.load(std::sync::atomic::Ordering::Relaxed) {
			1 => crate::settings::DockSearch::Icon,
			2 => crate::settings::DockSearch::Hidden,
			_ => crate::settings::DockSearch::Field,
		},
		Room,
	)
}

pub fn search_for(Mode: crate::settings::DockSearch, Room: fw_win::dock::monitors::Search) -> Option<fw_win::dock::monitors::Search> {

	use crate::settings::DockSearch;
	use fw_win::dock::monitors::Search;
	match Mode {
		DockSearch::Field => Some(Room),
		DockSearch::Icon => Some(Search::Button),
		DockSearch::Hidden => None,
	}

}

pub const SEARCH_BUTTON: f32 = LOGO;

pub fn left_width_secondary(search: fw_win::dock::monitors::Search) -> f32 {

	let Shown = shown_search(search);
	match Shown {
		Some(S) if !secondary_logo(Shown) => width_without_logo(S),
		_ => left_width_with(Shown, None, None),
	}

}

pub fn remembered_width(Reported: f32, Wanted: f32, Taken: bool) -> f32 {
	if Taken { Wanted } else { Reported }
}

static START_MAIN_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_start_main_only(On: bool) {
	START_MAIN_ONLY.store(On, std::sync::atomic::Ordering::Relaxed);
}

pub fn start_main_only() -> bool {
	START_MAIN_ONLY.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn secondary_logo(search: Option<fw_win::dock::monitors::Search>) -> bool {
	!start_main_only() || search.is_none()
}

fn width_without_logo(search: fw_win::dock::monitors::Search) -> f32 {

	use fw_win::dock::monitors::Search;
	SIDE_PAD + if search == Search::Field { SEARCH_W } else { SEARCH_BUTTON } + SIDE_PAD

}

pub fn condition_line_fits(DisplayUnits: f32, RightUnits: f32, MiddleUnits: f32, LeftUnitsWithLine: f32) -> bool {

	use fw_win::dock::layout::{MARGIN_SIDE, MIN_GAP};
	let Others = 2.0 * MARGIN_SIDE + 2.0 * MIN_GAP + RightUnits + LeftUnitsWithLine;
	DisplayUnits - Others >= MiddleUnits.max(MIN_MIDDLE_ROOM)

}

pub fn keeps_last_reading(Location: bool, Outcome: &fw_win::weather::Outcome, SinceGood: Option<Duration>) -> bool {
	Location && matches!(Outcome, fw_win::weather::Outcome::Failed) && SinceGood.is_some_and(|D| D < STALE_AFTER)
}

pub const BUTTON: f32 = 32.0;
pub const RIGHT_GAP: f32 = 4.0;
pub const RIGHT_SEP_GAP: f32 = 8.0;
pub const RIGHT_SEP_HEIGHT: f32 = 20.0;

pub const CLOCK_PAD: f32 = 8.0;
pub const CLOCK_H: f32 = 36.0;

pub fn clock_width(Lines: &ClockLines) -> f32 {

	let Widest = clock_chars(&Lines.time).max(clock_chars(&Lines.date)).max(10usize as f32);
	Widest * 7.0f32 + CLOCK_PAD

}

fn clock_chars(Text: &str) -> f32 {
	Text.chars().map(|c| if wide(c) { WIDE_CHAR } else { 1.0 }).sum()
}

const WIDE_CHAR: f32 = CLOCK_DATE_SIZE / 7.0f32;

fn wide(c: char) -> bool {
	matches!(c as u32,
		0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF | 0xAC00..=0xD7A3
		| 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x20000..=0x3FFFD)
}

pub const CLOCK_TIME_SIZE: f32 = 13.0;
pub const CLOCK_DATE_SIZE: f32 = 12.0;
pub const CLOCK_TIME_LINE: f32 = 16.0;
pub const CLOCK_DATE_LINE: f32 = 15.0;
const CLOCK_TIME_CHAR: f32 = 7.0f32 * CLOCK_TIME_SIZE / CLOCK_DATE_SIZE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerticalLine {
	pub text: String,
	pub time: bool,
}

fn pack(Text: &str, Seps: &[char], Time: bool, Room: f32) -> Vec<VerticalLine> {

	let CharW = if Time { CLOCK_TIME_CHAR } else { 7.0f32 };
	let mut Pieces: Vec<(String, String)> = Vec::new();
	let (mut Sep, mut Piece) = (String::new(), String::new());
	for c in Text.chars() {
		if Seps.contains(&c) && !Piece.is_empty() {
			Pieces.push((std::mem::take(&mut Sep), std::mem::take(&mut Piece)));
			Sep.push(c);
		} else {
			Piece.push(c);
		}
	}
	if !Piece.is_empty() {
		Pieces.push((Sep, Piece));
	}
	let mut Lines: Vec<VerticalLine> = Vec::new();
	let mut Cur = String::new();
	for (Sep, Piece) in Pieces {
		let Joined = if Cur.is_empty() { Piece.clone() } else { format!("{Cur}{Sep}{Piece}") };
		if Cur.is_empty() || clock_chars(&Joined) * CharW <= Room {
			Cur = Joined;
		} else {
			Lines.push(VerticalLine { text: std::mem::take(&mut Cur), time: Time });
			Cur = Piece;
		}
	}
	if !Cur.is_empty() {
		Lines.push(VerticalLine { text: Cur, time: Time });
	}
	if Lines.is_empty() {
		Lines.push(VerticalLine { text: Text.to_string(), time: Time });
	}
	Lines

}

pub fn vertical_lines(Lines: &ClockLines, Room: f32) -> Vec<VerticalLine> {

	let mut Out = recompacted(&Lines.time, &[' ', ':', '.'], true, Room);
	if !Lines.date.is_empty() {
		Out.extend(recompacted(&Lines.date, &[' ', '/', '.', '-'], false, Room));
	}
	Out

}

fn recompacted(Text: &str, Seps: &[char], Time: bool, Room: f32) -> Vec<VerticalLine> {

	let AtFull = pack(Text, Seps, Time, Room);
	if AtFull.len() <= 2 {
		return AtFull;
	}
	let AtFloor = pack(Text, Seps, Time, Room / 0.55f32);
	if AtFloor.len() < AtFull.len() { AtFloor } else { AtFull }

}

pub fn vertical_scale(Lines: &ClockLines, Room: f32) -> f32 {

	let Widest = vertical_lines(Lines, Room)
		.iter()
		.map(|L| clock_chars(&L.text) * if L.time { CLOCK_TIME_CHAR } else { 7.0f32 })
		.fold(0.0, f32::max);
	if Widest <= 0.0 || !Room.is_finite() || Room <= 0.0 {
		return 1.0f32;
	}
	(Room / Widest).clamp(0.55f32, 1.0f32)

}

pub fn vertical_height(Lines: &ClockLines, Room: f32) -> f32 {

	let Scale = vertical_scale(Lines, Room);
	vertical_lines(Lines, Room)
		.iter()
		.map(|L| (if L.time { CLOCK_TIME_LINE } else { CLOCK_DATE_LINE }) * Scale)
		.sum()

}

pub fn vertical_room(SideHeight: f32) -> f32 {
	(SideHeight - 2.0 * SIDE_PAD - CLOCK_PAD).max(CLOCK_PAD)
}

pub fn right_width(Lines: &ClockLines) -> f32 {
	right_width_for(Lines, 2)
}

pub fn right_width_for(Lines: &ClockLines, Buttons: usize) -> f32 {
	right_width_with(Lines, &vec![BUTTON; Buttons])
}

pub fn right_width_with(Lines: &ClockLines, Widths: &[f32]) -> f32 {
	SIDE_PAD + status_block_of(Widths) + clock_width(Lines) + RIGHT_GAP + BUTTON + SIDE_PAD
}

pub const BATTERY_BLOCK_BUTTON: f32 = 46.0;

pub const SPEED_SIZE: f32 = 10.0;
pub const SPEED_LINE: f32 = 12.0;
pub const SPEED_ARROW: f32 = 10.0;
pub const SPEED_GAP: f32 = 6.0;

pub fn network_speed_button(Widest: &str) -> f32 {
	BUTTON + SPEED_GAP + SPEED_ARROW + 2.0 + (clock_chars(Widest) * 7.0f32 * SPEED_SIZE / CLOCK_DATE_SIZE).ceil()
}

pub const SHOW_DESKTOP_W: f32 = 2.0;
pub const SHOW_DESKTOP_EXTRA: f32 = RIGHT_GAP + SHOW_DESKTOP_W;

pub fn status_block(Buttons: usize) -> f32 {
	status_block_of(&vec![BUTTON; Buttons])
}

pub fn status_block_of(Widths: &[f32]) -> f32 {
	if Widths.is_empty() { 0.0 } else { Widths.iter().sum::<f32>() + (Widths.len() - 1) as f32 * RIGHT_GAP + RIGHT_SEP_GAP + SEPARATOR_WIDTH + RIGHT_SEP_GAP }
}

pub fn right_width_secondary(ClockWidth: f32, Bell: bool) -> f32 {
	SIDE_PAD + ClockWidth + if Bell { RIGHT_GAP + BUTTON } else { 0.0 } + SIDE_PAD
}

pub fn secondary_lengths(Vertical: bool, search: fw_win::dock::monitors::Search, ClockWidth: f32, Bell: bool) -> (f32, f32) {

	if !Vertical {
		return (left_width_secondary(search), right_width_secondary(ClockWidth, Bell));
	}
	let Button = if shown_search(search).is_some() { LOGO_GAP + SEARCH_BUTTON } else { 0.0 };
	(2.0 * SIDE_PAD + LOGO + Button, right_width_secondary(CLOCK_H, Bell))

}

pub fn middle_width_at_rest(Icons: usize, Separators: usize) -> f32 {
	fw_win::dock::layout::middle_width(&vec![ICON_REST; Icons], Separators)
}

pub(super) fn leading_width(Wanted: f32, Apps: f32, Room: f32) -> f32 {

	let Room = Room.max(0.0);
	Wanted.max(0.0).min(Room - Apps.min(Room / 3.0))

}

pub(super) fn leading_rect(Glass: Rect, Edge: fw_win::dock::layout::DockEdge, Width: f32, Unit: f32) -> Rect {

	use fw_win::dock::layout::{edge_axes, px};
	let R = edge_axes(Glass, Edge);
	edge_axes(Rect::new(R.left, R.top, R.left + px(Width, Unit).clamp(0, R.width()), R.bottom), Edge)

}

pub(super) fn align_leading(mut frame: Frame) -> Frame {

	for (X, _) in &mut frame.spans {
		*X -= frame.left;
	}
	frame.left = 0.0;
	frame

}

pub fn rest_layout(Slots: &[Slot], Width: f32) -> Vec<(f32, f32)> {

	let Icons = Slots.iter().filter(|S| **S == Slot::Icon).count();
	magnify::fit(Slots, &vec![ICON_REST; Icons], Width)

}

pub const TASK_BTN_H: f32 = 38.0;
pub const TASK_PIN_W: f32 = 40.0;
pub const TASK_RUN_W: f32 = 168.0;
pub const TASK_TITLE_MIN_W: f32 = 88.0;
pub const TASK_ICON: f32 = 20.0;
pub const TASK_PIN_ICON: f32 = 24.0;

pub fn task_widths(Slots: &[Slot], RunningPerSlot: &[bool]) -> Vec<f32> {
	Slots
		.iter()
		.enumerate()
		.filter(|(_, S)| **S == Slot::Icon)
		.map(|(Ix, _)| if RunningPerSlot.get(Ix).copied().unwrap_or(false) { TASK_RUN_W } else { TASK_PIN_W })
		.collect()
}

pub fn task_width_at_rest(Slots: &[Slot], RunningPerSlot: &[bool]) -> f32 {
	fw_win::dock::layout::middle_width(&task_widths(Slots, RunningPerSlot), Slots.iter().filter(|S| **S == Slot::Separator).count())
}

pub fn task_rest_layout(Slots: &[Slot], RunningPerSlot: &[bool], Width: f32) -> Vec<(f32, f32)> {
	magnify::fit(Slots, &task_widths(Slots, RunningPerSlot), Width)
}

#[derive(Clone, Debug, PartialEq)]
pub struct DockPicture {
	pub glass: [f32; 4],
	pub items: Vec<(f32, f32)>,
	pub out_of_glass: Vec<[f32; 4]>,
}

pub fn picture(frame: &Frame, Slots: &[Slot], Margins: [f32; 4], Baseline: f32) -> DockPicture {

	let [Ml, Mt, ..] = Margins;
	let Glass = [Ml + frame.left, Mt, frame.width, MIDDLE_HEIGHT];
	let Items: Vec<(f32, f32)> = frame.spans.iter().map(|&(X, W)| (Ml + X, W)).collect();
	let Bottom = Mt + MIDDLE_HEIGHT - Baseline;
	let Icons = Slots.iter().zip(&Items).filter(|(S, _)| **S == Slot::Icon).map(|(_, &(X, W))| [X, Bottom - W, W, W]);
	let Between = Icons.clone().zip(Icons.clone().skip(1)).map(|(A, B)| {
		let X = A[0] + A[2];
		let H = A[3].min(B[3]);
		[X, Bottom - H, B[0] - X, H]
	});
	let OutOfGlass = Icons.chain(Between).filter(|B| B[1] < Mt).collect();
	DockPicture { glass: Glass, items: Items, out_of_glass: OutOfGlass }

}

pub fn to_device(R: [f32; 4], Scale: f32) -> [f32; 4] {
	R.map(|V| V * Scale)
}

pub fn whole_pixels(X: f32, W: f32, Unit: f32) -> (f32, f32) {

	if Unit <= 0.0 {
		return (X, W);
	}
	((X * Unit).round() / Unit, (W * Unit).round().max(1.0) / Unit)

}

pub fn logical(R: Rect, Scale: f32) -> (f32, f32, f32, f32) {

	let S = if Scale > 0.0 { Scale } else { 1.0 };
	(R.left as f32 / S, R.top as f32 / S, R.width() as f32 / S, R.height() as f32 / S)

}

pub fn hover_duration(Animations: bool, Speed: u8) -> u32 {
	if Animations { paced(magnify::FADE_MS, Speed) } else { 0 }
}

pub fn animation_speed(Settings: Option<&crate::settings::Settings>) -> u8 {
	Settings.map_or(100, |S| S.dock_animation_speed.clamp(25, 200))
}

pub fn paced(Ms: u32, Speed: u8) -> u32 {
	Ms * 100 / u32::from(Speed.max(1))
}

pub const LIVELY_BOUNCE: f32 = 0.45;

pub fn lively_bounce(Settings: Option<&crate::settings::Settings>) -> f32 {
	match Settings {
		Some(S) if S.dock_lively && crate::settings::animations() => LIVELY_BOUNCE,
		_ => 0.0,
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeatherPicture {
	Sun,
	Moon,
	CloudSun,
	CloudMoon,
	Cloud,
	Fog,
	Drizzle,
	Rain,
	Snow,
	Thunder,
	Hail,
}

pub fn weather_picture(Code: u8, IsDay: bool) -> WeatherPicture {
	match fw_win::weather::condition(Code) {
		Condition::Clear | Condition::MainlyClear => {
			if IsDay {
				WeatherPicture::Sun
			} else {
				WeatherPicture::Moon
			}
		}
		Condition::PartlyCloudy => {
			if IsDay {
				WeatherPicture::CloudSun
			} else {
				WeatherPicture::CloudMoon
			}
		}
		Condition::Overcast | Condition::Unknown => WeatherPicture::Cloud,
		Condition::Fog => WeatherPicture::Fog,
		Condition::Drizzle => WeatherPicture::Drizzle,
		Condition::Rain | Condition::FreezingRain | Condition::RainShowers => WeatherPicture::Rain,
		Condition::Snow | Condition::SnowGrains | Condition::SnowShowers => WeatherPicture::Snow,
		Condition::Thunderstorm => WeatherPicture::Thunder,
		Condition::ThunderstormHail => WeatherPicture::Hail,
	}
}

const RETRY_FIRST: Duration = Duration::from_secs(5 * 60);
const RETRY_LONGEST: Duration = Duration::from_secs(30 * 60);
const UNKNOWN_PLACE_RETRY: Duration = Duration::from_secs(60 * 60);

pub fn next_weather_refresh(Outcome: &fw_win::weather::Outcome, Failures: u32) -> Duration {

	use fw_win::weather::Outcome;
	match Outcome {
		Outcome::Weather(_) => fw_win::weather::REFRESH_EVERY,
		Outcome::UnknownPlace => UNKNOWN_PLACE_RETRY,
		Outcome::Failed => RETRY_FIRST.saturating_mul(1u32 << Failures.saturating_sub(1).min(4)).min(RETRY_LONGEST),
	}

}

pub fn icon_key(Src: &fw_win::dock::IconSource) -> String {
	format!("{Src:?}")
}

pub fn icon_sizes(Scale: f32, Peak: f32) -> Vec<u32> {
	fw_win::dock::iconpick::level_sizes(fw_win::dock::iconpick::rest_px(Scale), fw_win::dock::iconpick::peak_px(Scale, Peak))
}

pub const SMALL_ICON: f32 = 20.0;

pub fn icon_sizes_with_small(Unit: f32, Peak: f32, MonitorScale: f32) -> Vec<u32> {

	let mut Sizes = icon_sizes(Unit, Peak);
	let Small = ((SMALL_ICON * if MonitorScale.is_finite() && MonitorScale > 0.0 { MonitorScale } else { 1.0 }).round() as u32).max(fw_win::dock::iconpick::MIN_PX);
	if Sizes.first().is_some_and(|&Rest| Small < Rest) {
		Sizes.insert(0, Small);
	}
	Sizes

}

pub fn initial(Name: &str) -> String {
	Name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".to_string())
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_win::dock::hover::slot_spans;

	#[test]
	fn a_width_the_host_did_not_take_is_asked_for_again() {

		assert_eq!(remembered_width(276.0, 88.0, false), 276.0);
		assert_eq!(remembered_width(276.0, 88.0, true), 88.0);
		assert_eq!(remembered_width(88.0, 88.0, true), 88.0);

	}

	#[test]
	fn task_buttons_are_compact_for_pins_and_wide_for_running_apps() {

		let Slots = [Slot::Icon, Slot::Icon, Slot::Separator, Slot::Icon];
		let Running = [false, true, false, false];
		let Width = task_width_at_rest(&Slots, &Running);
		assert!((Width - fw_win::dock::layout::middle_width(&[TASK_PIN_W, TASK_RUN_W, TASK_PIN_W], 1)).abs() < 0.01);
		let Spans = task_rest_layout(&Slots, &Running, Width);
		assert_eq!(Spans.len(), 4);
		assert!((Spans[0].1 - TASK_PIN_W).abs() < 0.01);
		assert!((Spans[1].1 - TASK_RUN_W).abs() < 0.01);
		assert!((Spans[2].1 - SEPARATOR_WIDTH).abs() < 0.01);
		assert!((Spans[3].1 - TASK_PIN_W).abs() < 0.01);
		let Tight = task_rest_layout(&Slots, &Running, 160.0);
		let Last = Tight.last().unwrap();
		assert!(Last.0 + Last.1 <= 160.0 + 0.01);

	}

	#[test]
	fn an_icon_sliding_by_parts_of_a_pixel_keeps_its_side_and_a_growing_one_never_shrinks() {

		let Unit = 0.75 * 1.25;
		let Sides: Vec<f32> = (0..40).map(|I| whole_pixels(100.0 + I as f32 * 0.137, 38.3, Unit).1 * Unit).collect();
		assert!(Sides.iter().all(|s| *s == Sides[0]), "{Sides:?}");
		let mut Last = 0.0;
		for I in 0..60 {
			let (X, W) = whole_pixels(200.0 - I as f32 * 0.21, 36.0 + I as f32 * 0.14, Unit);
			let (Left, Side) = (X * Unit, W * Unit);
			assert!((Left - Left.round()).abs() < 1e-3 && (Side - Side.round()).abs() < 1e-3);
			assert!(Side >= Last, "frame {I}: {Side} after {Last}");
			Last = Side;
		}

	}

	#[test]
	fn a_secondary_islands_are_the_primarys_without_what_stays_on_the_primary() {

		use fw_win::dock::monitors::Search;
		assert_eq!(left_width_secondary(Search::Field), left_width(None), "no weather: the same as the primary's without a weather reading");
		assert_eq!(left_width_secondary(Search::Field) - left_width_secondary(Search::Button), SEARCH_W - SEARCH_BUTTON);
		assert_eq!(left_width_secondary(Search::Button), SIDE_PAD + LOGO + LOGO_GAP + SEARCH_BUTTON + SIDE_PAD);
		let Lines = ClockLines { time: "14:05".into(), date: "12.11.2026".into() };
		let c = clock_width(&Lines);
		assert_eq!(right_width_secondary(c, true), SIDE_PAD + c + RIGHT_GAP + BUTTON + SIDE_PAD);
		assert_eq!(right_width(&Lines) - right_width_secondary(c, true), BUTTON + RIGHT_GAP + BUTTON + RIGHT_SEP_GAP + SEPARATOR_WIDTH + RIGHT_SEP_GAP);
		assert_eq!(right_width_secondary(c, true) - right_width_secondary(c, false), RIGHT_GAP + BUTTON);

	}

	#[test]
	fn the_show_desktop_strip_is_a_thin_sliver() {

		assert_eq!(SHOW_DESKTOP_W, 2.0);
		assert_eq!(SHOW_DESKTOP_EXTRA, RIGHT_GAP + 2.0);

	}

	fn icon_request_px(Scale: f32) -> u32 {
		fw_win::dock::iconpick::peak_px(Scale, magnify::MAX_PEAK)
	}

	fn slots(NIcons: usize, SepAt: Option<usize>) -> Vec<Slot> {

		let mut V: Vec<Slot> = (0..NIcons).map(|_| Slot::Icon).collect();
		if let Some(I) = SepAt {
			V.insert(I, Slot::Separator);
		}
		V

	}

	#[test]
	fn shared_start_and_apps_have_only_the_app_inset_between_them_on_both_edges() {

		use fw_win::dock::{layout::DOCK_PADDING, monitors::Search};
		let FirstApp = rest_layout(&[Slot::Icon], middle_width_at_rest(1, 0))[0].0;
		for (Vertical, SearchWidth) in [(false, SEARCH_W), (true, MERGED_ICON)] {
			let SearchEnd = MERGED_PAD + MERGED_ICON + merged_gap() + SearchWidth;
			let Shared = left_length(true, Search::Field, Vertical, true, None, None);
			assert_eq!(Shared, SearchEnd, "no space reserved beyond the rendered controls");
			assert_eq!(Shared + FirstApp - SearchEnd, DOCK_PADDING);
		}

	}

	#[test]
	fn the_shared_vertical_row_reserves_room_for_weather_but_not_a_search_field() {

		use fw_win::dock::monitors::Search;
		let Plain = left_length(true, Search::Field, true, true, None, None);
		let WithWeather = left_length(true, Search::Field, true, true, Some("18"), Some("Clear"));
		assert_eq!(Plain, left_length(false, Search::Button, true, true, None, None));
		assert_eq!(WithWeather - Plain, WEATHER_GAP + 36.0);

	}

	#[test]
	fn a_narrow_shared_island_leaves_room_for_apps_after_the_leading_row() {

		assert_eq!(super::leading_width(280.0, 420.0, 700.0), 280.0);
		assert_eq!(super::leading_width(680.0, 110.0, 450.0), 340.0);
		assert_eq!(super::leading_width(680.0, 490.0, 450.0), 300.0);
		assert_eq!(super::leading_width(280.0, 420.0, 0.0), 0.0);

	}

	#[test]
	fn magnification_keeps_start_stationary_and_the_apps_after_it() {

		let Slots = [Slot::Icon, Slot::Icon, Slot::Separator, Slot::Icon];
		let Prefix = 170.0;
		let RestWidth = 195.0;
		let Rest = super::rest_layout(&Slots, RestWidth);
		let Grown = magnify::frame(&Slots, &Rest, RestWidth, 54.0, 1.0, magnify::Strength::Full, RestWidth + 30.0);
		assert!(Grown.left < 0.0);
		let frame = super::align_leading(Grown);
		let Pic = super::picture(&frame, &Slots, [4.0 + Prefix, 12.0, 4.0, 4.0], 12.0);
		assert_eq!(Pic.glass[0] - Prefix, 4.0);
		assert!(Pic.items.iter().all(|&(x, w)| x >= 4.0 + Prefix && x + w <= 4.0 + Prefix + frame.width));
		assert!(frame.width <= RestWidth + 30.0);

	}

	#[test]
	fn the_left_island_grows_by_the_weather() {

		assert_eq!(left_width(None), 8.0 + 32.0 + 8.0 + 220.0 + 8.0);
		let With = left_width(Some("12°"));
		assert!(With > left_width(None) + WEATHER_GAP);
		assert!(left_width(Some("-12°")) > With);
		assert_eq!(weather_width_lines("12°", None), 18.0 + 6.0 + 3.0 * 8.5);

	}

	#[test]
	fn the_weather_block_is_as_wide_as_the_longer_of_its_two_lines() {

				assert_eq!(left_width_lines(Some("12°"), None), left_width(Some("12°")));
		assert_eq!(weather_width_lines("-12°", Some("Açık")), 18.0 + 6.0 + 4.0 * 8.5);
		let W = weather_width_lines("6°", Some("Parçalı bulutlu"));
		assert_eq!(W, 18.0 + 6.0 + 15.0 * 6.4);
		assert!(W > weather_width_lines("6°", None));
		let Island = left_width_lines(Some("6°"), Some("Parçalı bulutlu"));
		assert_eq!(Island, SIDE_PAD + LOGO + LOGO_GAP + SEARCH_W + WEATHER_GAP + W + SIDE_PAD);
		assert!(Island > left_width_lines(Some("6°"), Some("Açık")));
		assert_eq!(left_width_lines(None, Some("Açık")), left_width(None));

	}

	#[test]
	fn at_every_dock_size_the_block_clears_the_search_field() {

		use fw_win::dock::layout::{self, Rect, Widths};
		use fw_win::dock::size::{self, DockSize};
		let Units = left_width_lines(Some("-12°"), Some("Dondurucu yağmur"));
		let FieldEnd = SIDE_PAD + LOGO + LOGO_GAP + SEARCH_W;
		let Block = weather_width_lines("-12°", Some("Dondurucu yağmur"));
		assert_eq!(Units, FieldEnd + WEATHER_GAP + Block + SIDE_PAD);
		for S in DockSize::ALL {
			for Scale in [1.0, 1.25, 1.5, 2.0] {
				let Unit = size::unit(Scale, S.factor());
				let Work = Rect::new(0, 0, 2560, 1400);
				let I = layout::islands(Work, Unit, Widths { left: Units, middle: 400.0, right: 215.0 });
				assert_eq!(I.left.width(), layout::px(Units, Unit), "{S:?} at {Scale}");
				let Start = layout::px(FieldEnd + WEATHER_GAP, Unit);
				let End = layout::px(Units - SIDE_PAD, Unit);
				assert!(End - Start >= layout::px(Block, Unit) - 2, "{S:?} at {Scale}: {Start}..{End} for {}", layout::px(Block, Unit));
				assert!(Start > layout::px(FieldEnd, Unit));
			}
		}

	}

	#[test]
	fn on_a_narrow_display_the_condition_line_is_the_first_thing_to_go() {

		let With = left_width_lines(Some("6°"), Some("Parçalı bulutlu"));
		let Right = 215.0;
		let Rest = middle_width_at_rest(2, 1);
		for (Display, Fits) in [(1920.0, true), (1920.0 / 1.2, true), (1366.0, true), (1366.0 / 1.2, true), (1366.0 / 1.4, false), (1024.0, true), (900.0, false), (800.0, false)] {
			assert_eq!(condition_line_fits(Display, Right, Rest, With), Fits, "{Display}");
		}
		let Without = left_width_lines(Some("6°"), None);
		let Tight = 2.0 * 12.0 + 2.0 * 8.0 + Right + Without + MIN_MIDDLE_ROOM;
		assert!(condition_line_fits(Tight + (With - Without) + 0.01, Right, Rest, With));
		assert!(!condition_line_fits(Tight + (With - Without) - 1.0, Right, Rest, With));
		assert!(condition_line_fits(Tight + (With - Without) - 1.0, Right, Rest, Without));
		assert!(!condition_line_fits(1366.0, 600.0, Rest, With));

	}

	#[test]
	fn many_icons_take_the_room_before_the_condition_line_does() {

		let With = left_width_lines(Some("6°"), Some("Parçalı bulutlu"));
		let Right = 215.0;
		let (Ten, Fourteen) = (middle_width_at_rest(10, 1), middle_width_at_rest(14, 1));
		assert!(Ten > MIN_MIDDLE_ROOM, "the case needs a middle island wider than the floor: {Ten}");
		assert!(condition_line_fits(1366.0, Right, middle_width_at_rest(2, 1), With), "few icons: room for the line");
		assert!(condition_line_fits(1366.0, Right, Ten, With), "ten icons: the middle island still fits whole beside the line");
		assert!(!condition_line_fits(1366.0, Right, Fourteen, With), "fourteen icons: no room, the line goes");
		assert!(condition_line_fits(1366.0, Right, MIN_MIDDLE_ROOM, With), "the old fixed floor would have kept the line");
		let Edge = 2.0 * 12.0 + 2.0 * 8.0 + Right + With + Fourteen;
		assert!(condition_line_fits(Edge, Right, Fourteen, With));
		assert!(!condition_line_fits(Edge - 0.5, Right, Fourteen, With));
		assert_eq!(condition_line_fits(Edge, Right, 10.0, With), condition_line_fits(Edge, Right, MIN_MIDDLE_ROOM, With));

	}

	#[test]
	fn the_text_column_is_exactly_what_the_block_is_wider_than_the_picture() {
		for (T, c) in [("6°", None), ("-12°", Some("Açık")), ("6°", Some("Parçalı bulutlu")), ("21°", Some("Gök gürültülü"))] {
			assert_eq!(WEATHER_ICON + WEATHER_TEXT_GAP + weather_text_width(T, c), weather_width_lines(T, c), "{T} {c:?}");
		}
	}

	#[test]
	fn a_full_width_condition_gets_a_full_width_column() {
		assert_eq!(weather_text_width("6°", Some("局部多云")), 4.0 * 11.0);
	}

	#[test]
	fn a_missed_refresh_keeps_the_reading_only_for_the_position_and_only_for_a_while() {

		use fw_win::weather::Outcome;
		let Fresh = Some(Duration::from_secs(40 * 60));
		let Stale = Some(STALE_AFTER);
		assert!(keeps_last_reading(true, &Outcome::Failed, Fresh));
		assert!(!keeps_last_reading(true, &Outcome::Failed, None));
		assert!(!keeps_last_reading(true, &Outcome::Failed, Stale));
		assert!(keeps_last_reading(true, &Outcome::Failed, Some(STALE_AFTER - Duration::from_secs(1))));
		assert!(!keeps_last_reading(true, &Outcome::UnknownPlace, Fresh));
		assert!(!keeps_last_reading(false, &Outcome::Failed, Fresh));

	}

	#[test]
	fn the_right_island_does_not_move_when_the_hour_gets_a_digit() {

		let Nine = ClockLines { time: "9:59".into(), date: "12.11.2026".into() };
		let Ten = ClockLines { time: "10:00".into(), date: "12.11.2026".into() };
		assert_eq!(right_width(&Nine), right_width(&Ten));
		let Long = ClockLines { time: "10:00:00 PM".into(), date: "12.11.2026".into() };
		assert!(right_width(&Long) > right_width(&Ten));

	}

	#[test]
	fn the_vertical_clock_breaks_at_separators_and_rejoins_whole() {

		let Us = ClockLines { time: "10:34:32 am".into(), date: "11/12/2026".into() };
		let Room = vertical_room(72.0);
		assert_eq!(Room, 48.0);
		let Lines = vertical_lines(&Us, Room);
		let Texts: Vec<&str> = Lines.iter().map(|L| L.text.as_str()).collect();
		assert_eq!(Texts, ["10:34", "32 am", "11/12", "2026"], "{Lines:?}");
		let Joined = |Time: bool| {
			Lines.iter().filter(|L| L.time == Time).map(|L| L.text.clone()).collect::<Vec<_>>().join("|")
		};
		assert_eq!(Joined(true).replace('|', ":"), "10:34:32 am", "the space before am is one of the breaks");
		assert_eq!(Joined(false).replace('|', "/"), "11/12/2026");
		let Wide: Vec<String> = vertical_lines(&Us, 64.0).iter().map(|L| L.text.clone()).collect();
		assert_eq!(Wide, ["10:34:32", "am", "11/12", "2026"]);
		let Tr = ClockLines { time: "14:05:07".into(), date: "12.11.2026".into() };
		let TrLines: Vec<String> = vertical_lines(&Tr, 48.0).iter().map(|L| L.text.clone()).collect();
		assert_eq!(TrLines, ["14:05", "07", "12.11", "2026"]);
		let One = ClockLines { time: "9:05 PM".into(), date: "1/2/2026".into() };
		assert_eq!(vertical_lines(&One, 48.0).iter().map(|L| L.text.as_str()).collect::<Vec<_>>(), ["9:05", "PM", "1/2", "2026"]);

	}

	#[test]
	fn a_chinese_weekday_is_measured_at_its_width() {

		let Zh = ClockLines { time: "14:08:30".into(), date: "2026/12/19 周六".into() };
		let Ascii = ClockLines { time: "14:08:30".into(), date: "2026/12/19 xx".into() };
		assert!(clock_width(&Zh) > clock_width(&Ascii));
		assert!((clock_width(&Zh) - (11.0 * 7.0f32 + 2.0 * CLOCK_DATE_SIZE + CLOCK_PAD)).abs() < 0.01);
		assert!(super::wide('周') && super::wide('한') && super::wide('ア') && !super::wide('9') && !super::wide('ş'));

	}

	#[test]
	fn a_narrow_column_packs_the_shattered_clock_compact_again() {

		let Us = ClockLines { time: "3:32 AM".into(), date: "12/18/2026".into() };
		let Room = vertical_room(48.0);
		assert_eq!(Room, 24.0);
		let Lines = vertical_lines(&Us, Room);
		assert_eq!(Lines.iter().map(|L| L.text.as_str()).collect::<Vec<_>>(), ["3:32", "AM", "12/18", "2026"], "{Lines:?}");
		let Scale = vertical_scale(&Us, Room);
		assert!(Scale >= 0.55f32 && Scale < 1.0, "{Scale}");
		for L in &Lines {
			let W = L.text.chars().count() as f32 * if L.time { CLOCK_TIME_CHAR } else { 7.0f32 };
			assert!(W * Scale <= Room + 0.01, "{L:?} at {Scale}");
		}
		let Want = (2.0 * CLOCK_TIME_LINE + 2.0 * CLOCK_DATE_LINE) * Scale;
		assert!((vertical_height(&Us, Room) - Want).abs() < 0.01);
		let Plain = ClockLines { time: "140507".into(), date: "20261112".into() };
		assert_eq!(vertical_lines(&Plain, 24.0).len(), 2);

	}

	#[test]
	fn a_clock_without_its_date_is_the_time_alone() {

		let Us = ClockLines { time: "9:51:23".into(), date: String::new() };
		let Texts: Vec<String> = vertical_lines(&Us, 64.0).iter().map(|L| L.text.clone()).collect();
		assert_eq!(Texts, ["9:51:23"]);
		assert_eq!(vertical_height(&Us, 64.0), CLOCK_TIME_LINE);
		let WithDate = ClockLines { date: "2026-12-17".into(), ..Us.clone() };
		assert_eq!(clock_width(&Us), clock_width(&WithDate));
		assert_eq!(clock_width(&Us), clock_width(&ClockLines { time: "10:00:00".into(), date: String::new() }));

	}

	#[test]
	fn the_vertical_clock_shrinks_an_unseparated_line_and_no_other() {

		let Plain = ClockLines { time: "140507".into(), date: "20261112".into() };
		let Lines = vertical_lines(&Plain, 48.0);
		assert_eq!(Lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["140507", "20261112"], "whole, unbroken");
		let Scale = vertical_scale(&Plain, 48.0);
		assert!(Scale < 1.0 && Scale >= 0.55, "shrunk to fit, not past readability: {Scale}");
		let Height = vertical_height(&Plain, 48.0);
		let Want = (CLOCK_TIME_LINE + CLOCK_DATE_LINE) * Scale;
		assert!((Height - Want).abs() < 0.01, "{Height} vs {Want}");
		let Us = ClockLines { time: "10:34:32 am".into(), date: "11/12/2026".into() };
		assert_eq!(vertical_scale(&Us, 48.0), 1.0, "the separated reporter's clock fits whole at the usual size");
		assert_eq!(vertical_height(&Us, 48.0), 2.0 * CLOCK_TIME_LINE + 2.0 * CLOCK_DATE_LINE);
		let Empty = ClockLines { time: String::new(), date: String::new() };
		assert_eq!(vertical_scale(&Empty, 48.0), 1.0);
		assert_eq!(vertical_room(30.0), CLOCK_PAD, "a thinner-than-padding island still leaves the padding");

	}

	#[test]
	fn a_vertical_secondary_dock_is_measured_along_its_edge() {

		use fw_win::dock::monitors::Search;
		let Clock = clock_width(&ClockLines { time: "8:52 am".into(), date: "13/12/2026".into() });
		assert_eq!(secondary_lengths(true, Search::Field, Clock, true), (88.0, 88.0));
		assert_eq!(secondary_lengths(true, Search::Button, Clock, true), (88.0, 88.0));
		assert_eq!(secondary_lengths(true, Search::Button, Clock, false).1, 52.0);
		assert_eq!(secondary_lengths(false, Search::Field, Clock, true).1, right_width_secondary(Clock, true));

	}

	#[test]
	fn at_rest_the_layout_is_the_one_fw_win_hit_tests() {

		let S = slots(5, Some(3));
		let Width = middle_width_at_rest(5, 1);
		let Mine = rest_layout(&S, Width);
		let Theirs = slot_spans(&S, &[ICON_REST; 5]);
		assert_eq!(Mine.len(), Theirs.len());
		for (A, B) in Mine.iter().zip(&Theirs) {
			assert!((A.0 - B.0).abs() < 0.001 && (A.1 - B.1).abs() < 0.001, "{A:?} vs {B:?}");
		}

	}

	#[test]
	fn a_nearly_empty_dock_shrinks_its_icons_rather_than_overflow() {

		let One = rest_layout(&[Slot::Icon], 40.0);
		assert!(One[0].1 <= 16.0 + 0.01, "{One:?}");
		let S = slots(2, Some(0));
		let W = middle_width_at_rest(2, 1);
		let Spans = rest_layout(&S, W);
		let (X, Ww) = *Spans.last().unwrap();
		assert!(X + Ww <= W - fw_win::dock::layout::DOCK_PADDING + 0.01);

	}

	#[test]
	fn nothing_to_lay_out() {
		assert!(rest_layout(&[], 100.0).is_empty());
	}

	#[test]
	fn in_a_squeezed_island_the_icons_lie_inside_it() {

		let S = slots(8, None);
		let Spans = rest_layout(&S, 300.0);
		let (LastX, LastW) = *Spans.last().unwrap();
		assert!(LastX + LastW <= 300.0 - fw_win::dock::layout::DOCK_PADDING + 0.01, "every icon is inside the window: {Spans:?}");

	}

	#[test]
	fn a_picture_of_the_dock_is_in_the_windows_coordinates() {

		let S = slots(7, None);
		let W = middle_width_at_rest(7, 0);
		let Rest = rest_layout(&S, W);
		let Margins = [68.0, 28.0, 68.0, 28.0];
		let Baseline = 12.0;
		let AtRest = picture(&Frame::at_rest(&Rest, W), &S, Margins, Baseline);
		assert_eq!(AtRest.glass, [68.0, 28.0, W, 72.0]);
		assert!(AtRest.out_of_glass.is_empty());
		assert_eq!(AtRest.items[0], (68.0 + Rest[0].0, 44.0));
		let Centre = Rest[3].0 + Rest[3].1 / 2.0;
		let F = magnify::frame(&S, &Rest, W, Centre, 1.0, magnify::Strength::Full, W + 80.0);
		let Pic = picture(&F, &S, Margins, Baseline);
		assert!(Pic.glass[2] > W && Pic.glass[3] == 72.0);
		assert!((Pic.glass[0] + Pic.glass[2] / 2.0 - (68.0 + W / 2.0)).abs() < 0.01, "symmetric around the rest island's centre");
		assert!(!Pic.out_of_glass.is_empty());
		for B in &Pic.out_of_glass {
			assert!(B[1] < 28.0, "only icons over the glass's top edge");
			assert_eq!(B[1] + B[3], 28.0 + 72.0 - Baseline, "standing on the baseline");
			assert!(B[1] >= 0.0, "inside the window's headroom: {B:?}");
		}
		let Big = Pic.out_of_glass.iter().map(|B| B[3]).fold(0.0, f32::max);
		assert!((Big - 44.0 * 1.55).abs() < 0.01);
		assert_eq!(to_device([10.0, 20.0, 30.0, 40.0], 1.5), [15.0, 30.0, 45.0, 60.0]);

	}

	#[test]
	fn the_pointer_stays_on_the_dock_between_two_grown_icons() {
		for S in [slots(7, None), slots(7, Some(3))] {
			let W = middle_width_at_rest(7, S.len() - 7);
			let Rest = rest_layout(&S, W);
			let Margins = [68.0, 28.0, 68.0, 28.0];
			let (First, Last) = (Rest[2].0 + Rest[2].1 / 2.0, Rest[5].0 + Rest[5].1 / 2.0);
			let Y = Margins[1] - 5.0;
			for Step in 0..=(Last - First) as i32 {
				let X = First + Step as f32;
				let F = magnify::frame(&S, &Rest, W, X, 1.0, magnify::Strength::Full, W + 80.0);
				let Pic = picture(&F, &S, Margins, 14.0);
				let At = Margins[0] + X;
				assert!(
					Pic.out_of_glass.iter().any(|B| B[0] <= At && At <= B[0] + B[2] && B[1] <= Y && Y <= B[1] + B[3]),
					"the pointer left the dock at {At}: {:?}",
					Pic.out_of_glass
				);
				let Out: Vec<(f32, f32)> = Pic.items.iter().copied().filter(|&(_, W)| W > 58.0).collect();
				let Left = Pic.out_of_glass.iter().map(|B| B[0]).fold(f32::INFINITY, f32::min);
				let Right = Pic.out_of_glass.iter().map(|B| B[0] + B[2]).fold(0.0, f32::max);
				assert!((Left - Out[0].0).abs() < 0.01, "nothing left of the first icon that stands out");
				assert!((Right - Out[Out.len() - 1].0 - Out[Out.len() - 1].1).abs() < 0.01, "nothing right of the last one");
			}
		}
	}

	#[test]
	fn device_pixels_become_logical_ones() {

		let R = Rect::from_xywh(300, 900, 150, 108);
		assert_eq!(logical(R, 1.5), (200.0, 600.0, 100.0, 72.0));
		assert_eq!(logical(R, 0.0), (300.0, 900.0, 150.0, 108.0));

	}

	#[test]
	fn the_animation_setting_turns_the_grow_into_a_jump() {

		assert_eq!(hover_duration(true, 100), 160);
		assert_eq!(hover_duration(false, 100), 0);
		assert_eq!(hover_duration(true, 50), 320);
		assert_eq!(hover_duration(true, 200), 80);
		assert_eq!(hover_duration(false, 50), 0);
		let At = |V: u8| crate::settings::Settings { dock_animation_speed: V, ..Default::default() };
		assert_eq!(animation_speed(None), 100);
		assert_eq!(animation_speed(Some(&Default::default())), 100);
		assert_eq!([0, 35, 255].map(|V| animation_speed(Some(&At(V)))), [25, 35, 200]);

	}

	#[test]
	fn weather_codes_get_pictures() {

		assert_eq!(weather_picture(0, true), WeatherPicture::Sun);
		assert_eq!(weather_picture(0, false), WeatherPicture::Moon);
		assert_eq!(weather_picture(2, true), WeatherPicture::CloudSun);
		assert_eq!(weather_picture(2, false), WeatherPicture::CloudMoon);
		assert_eq!(weather_picture(3, true), WeatherPicture::Cloud);
		assert_eq!(weather_picture(45, true), WeatherPicture::Fog);
		assert_eq!(weather_picture(53, true), WeatherPicture::Drizzle);
		assert_eq!(weather_picture(63, true), WeatherPicture::Rain);
		assert_eq!(weather_picture(82, false), WeatherPicture::Rain);
		assert_eq!(weather_picture(73, true), WeatherPicture::Snow);
		assert_eq!(weather_picture(95, true), WeatherPicture::Thunder);
		assert_eq!(weather_picture(99, true), WeatherPicture::Hail);
		assert_eq!(weather_picture(200, true), WeatherPicture::Cloud);

	}

	#[test]
	fn the_weather_is_asked_again_by_how_the_last_ask_ended() {

		use fw_win::weather::{Observation, Outcome};
		let IsOk = Outcome::Weather(Observation { temp_c: 1.0, code: 0, is_day: true });
		assert_eq!(next_weather_refresh(&IsOk, 0), Duration::from_secs(30 * 60));
		let Waits: Vec<u64> = (1..=8).map(|N| next_weather_refresh(&Outcome::Failed, N).as_secs()).collect();
		assert_eq!(Waits, vec![300, 600, 1200, 1800, 1800, 1800, 1800, 1800]);
		assert!(Waits[0] < 30 * 60);
		assert_eq!(next_weather_refresh(&Outcome::Failed, 0), Duration::from_secs(300), "no count yet: the first wait");
		assert_eq!(next_weather_refresh(&Outcome::Failed, u32::MAX), Duration::from_secs(1800), "no overflow");
		assert_eq!(next_weather_refresh(&Outcome::UnknownPlace, 0), Duration::from_secs(3600));

	}

	#[test]
	fn icons_are_asked_for_at_the_biggest_size_they_get() {

		assert_eq!(icon_request_px(1.0), 69);
		assert_eq!(icon_request_px(1.5), 103);
		assert_eq!(icon_request_px(2.0), 137);
		assert_eq!(icon_request_px(0.0), 69);
		assert_eq!(icon_request_px(100.0), 512);
		for Scale in [1.0f32, 1.25, 1.5, 1.75, 2.0, 3.0] {
			assert!(icon_request_px(Scale) as f32 >= ICON_REST * magnify::MAX_PEAK * Scale - 0.001);
		}

	}

	#[test]
	fn icons_are_asked_for_at_the_size_the_dock_unit_draws_them() {

		assert_eq!(icon_request_px(0.85), 58);
		assert_eq!(icon_request_px(1.4), 96);
		assert_eq!(icon_request_px(1.25 * 1.2), 103);
		assert_eq!(icon_sizes(1.0, magnify::MAX_PEAK), vec![44, 55, 69]);
		assert_eq!(icon_sizes(1.0, 1.0), vec![44]);
		assert_eq!(icon_sizes(1.0, magnify::Strength::Subtle.peak()), vec![44, 55]);
		assert_eq!(icon_sizes(1.5, magnify::MAX_PEAK), vec![66, 82, 103]);
		assert_eq!(*icon_sizes(2.0, magnify::MAX_PEAK).last().unwrap(), icon_request_px(2.0));

	}

	#[test]
	fn the_picture_drawn_is_one_to_one_at_rest_and_at_the_peak_and_never_reduced_much_between() {

		use fw_win::dock::iconpick::{MAX_STEP, pick_level};
		let Slots: Vec<Slot> = vec![Slot::Icon, Slot::Icon, Slot::Separator, Slot::Icon, Slot::Icon, Slot::Icon];
		let Rest = rest_layout(&Slots, 5.0 * 54.0 + 20.0);
		for Unit in [0.85f32, 1.0, 1.1, 1.2, 1.25, 1.4, 1.5, 1.7, 1.75, 2.0, 2.4, 3.0] {
			for Strength in [magnify::Strength::Subtle, magnify::Strength::Full] {
				let Sizes = icon_sizes_with_small(Unit, Strength.peak(), Unit);
				let Pick = |W: f32| Sizes[pick_level(&Sizes, W * Unit)] as f32;
				for &(_, W) in Rest.iter().zip(&Slots).filter(|(_, S)| **S == Slot::Icon).map(|(R, _)| R) {
					assert!((Pick(W) - W * Unit).abs() <= 1.0, "rest at {Unit}: drawn {} px, picture {} px, {Sizes:?}", W * Unit, Pick(W));
				}
				let RestWidth = 5.0 * 54.0 + 20.0;
				let CentreOfThird = Rest[3].0 + Rest[3].1 / 2.0;
				let Top = magnify::frame(&Slots, &Rest, RestWidth, CentreOfThird, 1.0, Strength, 10_000.0);
				let Biggest = Top.spans.iter().zip(&Slots).filter(|(_, S)| **S == Slot::Icon).map(|(S, _)| S.1).fold(0.0f32, f32::max);
				assert!((Biggest - ICON_REST * Strength.peak()).abs() < 0.01, "{Biggest}");
				assert!((Pick(Biggest) - Biggest * Unit).abs() <= 1.0, "peak at {Unit}: drawn {} px, picture {} px, {Sizes:?}", Biggest * Unit, Pick(Biggest));
				assert_eq!(*Sizes.last().unwrap() as f32, Pick(Biggest), "the peak is drawn with the largest picture");
				for Step in 0..=20 {
					let Height = Step as f32 / 20.0;
					for X in (0..=24).map(|I| I as f32 * RestWidth / 24.0) {
						let F = magnify::frame(&Slots, &Rest, RestWidth, X, Height, Strength, 10_000.0);
						for (&(_, W), _) in F.spans.iter().zip(&Slots).filter(|(_, S)| **S == Slot::Icon) {
							let (Drawn, Kept) = (W * Unit, Pick(W));
							assert!(Kept + 1.0 >= Drawn, "enlarged at {Unit}: drawn {Drawn}, picture {Kept}, {Sizes:?}");
							assert!(Kept / Drawn <= MAX_STEP + 0.05, "reduced too much at {Unit}: drawn {Drawn}, picture {Kept}, {Sizes:?}");
						}
					}
				}
			}
		}

	}

	#[test]
	fn the_small_picture_for_the_menus_is_below_the_rest_size_and_only_added_when_it_is() {

		assert_eq!(icon_sizes_with_small(1.0, magnify::MAX_PEAK, 1.0), vec![20, 44, 55, 69]);
		assert_eq!(icon_sizes_with_small(2.0, magnify::MAX_PEAK, 2.0), vec![40, 88, 110, 137]);
		assert_eq!(icon_sizes_with_small(0.85, 1.0, 1.0), vec![20, 37, 38]);
		assert_eq!(icon_sizes_with_small(1.0, 1.0, f32::NAN)[0], 20);
		assert_eq!(icon_sizes_with_small(0.3, 1.0, 1.0), icon_sizes(0.3, 1.0));

	}

	#[test]
	fn a_secondary_left_island_without_start_is_its_search_alone() {

		use fw_win::dock::monitors::Search;
		set_start_main_only(true);
		assert!(!secondary_logo(Some(Search::Field)));
		assert!(secondary_logo(None), "with the search hidden too the button stays: the island is never empty");
		assert_eq!(width_without_logo(Search::Field), left_width_with(Some(Search::Field), None, None) - LOGO - LOGO_GAP);
		assert_eq!(width_without_logo(Search::Button), left_width_with(Some(Search::Button), None, None) - LOGO - LOGO_GAP);
		set_start_main_only(false);
		assert!(secondary_logo(Some(Search::Field)));

	}

	#[test]
	fn icon_keys_tell_sources_apart() {

		use fw_win::dock::IconSource;
		let A = icon_key(&IconSource::File("C:\\a.exe".into()));
		let B = icon_key(&IconSource::File("C:\\b.exe".into()));
		let c = icon_key(&IconSource::Packaged("a!b".into()));
		assert_ne!(A, B);
		assert_ne!(A, c);
		assert_eq!(A, icon_key(&IconSource::File("C:\\a.exe".into())));

	}

	#[test]
	fn placeholders_show_a_letter() {

		assert_eq!(initial("chrome"), "C");
		assert_eq!(initial("  1Password"), "1");
		assert_eq!(initial("İstanbul"), "İ");
		assert_eq!(initial(""), "?");
		assert_eq!(initial("--"), "?");

	}
}

#[cfg(test)]
mod search_setting_tests {
	use super::*;
	use crate::settings::DockSearch;
	use fw_win::dock::monitors::Search;

	#[test]
	fn the_search_setting_shrinks_the_left_island() {

		assert_eq!(search_for(DockSearch::Field, Search::Field), Some(Search::Field));
		assert_eq!(search_for(DockSearch::Field, Search::Button), Some(Search::Button), "a narrow monitor keeps its button");
		assert_eq!(search_for(DockSearch::Icon, Search::Field), Some(Search::Button));
		assert_eq!(search_for(DockSearch::Hidden, Search::Field), None);
		let Field = left_width_with(Some(Search::Field), Some("12°"), None);
		let Icon = left_width_with(Some(Search::Button), Some("12°"), None);
		let none = left_width_with(None, Some("12°"), None);
		assert_eq!(Field - Icon, SEARCH_W - SEARCH_BUTTON);
		assert_eq!(Icon - none, LOGO_GAP + SEARCH_BUTTON);
		assert_eq!(left_width_with(None, None, None), SIDE_PAD + LOGO + SIDE_PAD, "the logo alone");
		assert_eq!(left_width_with(Some(Search::Field), Some("12°"), None), SEARCH_LEFT + SEARCH_W + WEATHER_GAP + weather_width_lines("12°", None) + SIDE_PAD);

	}
}
