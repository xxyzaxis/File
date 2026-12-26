pub mod notice;
pub mod pipe;

#[derive(Debug, Clone, PartialEq)]
pub enum Activity {
	Volume { level: f32, muted: bool },
	Brightness { level: f32 },
	Headset { name: String, battery: Option<u8> },
	Power { plugged: bool, percent: Option<u8>, low: bool },
	Language { code: String },
	SafeToRemove { letter: char, label: String },
	Music { title: String, artist: String, app: String, playing: bool },
	Transfer { title: String, fraction: Option<f32>, state: TransferState },
	LockKey { key: LockKey, on: bool },
	AddOn(notice::Notice),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockKey {
	Caps,
	Num,
	Scroll,
}

impl LockKey {
	pub fn of(Vk: u16) -> Option<LockKey> {
		match Vk {
			0x14 => Some(LockKey::Caps),
			0x90 => Some(LockKey::Num),
			0x91 => Some(LockKey::Scroll),
			_ => None,
		}
	}

	pub fn name(self) -> &'static str {
		match self {
			LockKey::Caps => "Caps Lock",
			LockKey::Num => "Num Lock",
			LockKey::Scroll => "Scroll Lock",
		}
	}
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransferState {
	Running,
	Done,
	Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
	Volume,
	Brightness,
	Headset,
	Power,
	Language,
	SafeToRemove,
	Music,
	Transfer,
	LockKey,
	AddOn,
}

impl Activity {
	pub fn kind(&self) -> Kind {
		match self {
			Activity::Volume { .. } => Kind::Volume,
			Activity::Brightness { .. } => Kind::Brightness,
			Activity::Headset { .. } => Kind::Headset,
			Activity::Power { .. } => Kind::Power,
			Activity::Language { .. } => Kind::Language,
			Activity::SafeToRemove { .. } => Kind::SafeToRemove,
			Activity::Music { .. } => Kind::Music,
			Activity::Transfer { .. } => Kind::Transfer,
			Activity::LockKey { .. } => Kind::LockKey,
			Activity::AddOn(_) => Kind::AddOn,
		}
	}

	fn lifetime(&self) -> u64 {
		match self {
			Activity::AddOn(N) => N.ms,
			_ => duration_ms(self.kind()),
		}
	}
}

pub fn duration_ms(Kind: Kind) -> u64 {
	match Kind {
		Kind::Volume | Kind::Brightness | Kind::LockKey => 1500,
		Kind::Headset | Kind::Power | Kind::Language | Kind::SafeToRemove | Kind::Music => 3000,
		Kind::Transfer => 3000,
		Kind::AddOn => 4000,
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
	Hidden,
	Compact,
	CompactAndMinimal,
	Expanded,
}

pub const MAX_HOVER_MS: u64 = 30_000;

#[derive(Debug, Clone, Default)]
pub struct Island {
	live: Vec<(Activity, u64)>,
	expanded: bool,
	notice_hovered: bool,
	hover_since: u64,
	closed: bool,
	turns: usize,
}

impl Island {
	pub fn new() -> Island {
		Island::default()
	}

	pub fn push(&mut self, a: Activity, NowMs: u64) {

		self.hover_notice(false, NowMs);
		let Kind = a.kind();
		self.live.retain(|(X, _)| X.kind() != Kind);
		let Until = NowMs + a.lifetime();
		self.live.insert(0, (a, Until));
		self.closed = false;
		self.turns = 0;

	}

	pub fn update(&mut self, a: Activity, NowMs: u64) {

		let Kind = a.kind();
		let Until = NowMs + a.lifetime();
		match self.live.iter_mut().find(|(X, _)| X.kind() == Kind) {
			Some(Slot) => *Slot = (a, Until),
			None => self.push(a, NowMs),
		}

	}

	pub fn refresh(&mut self, a: Activity) -> bool {

		let Kind = a.kind();
		match self.live.iter_mut().find(|(X, _)| X.kind() == Kind) {
			Some(Slot) if Slot.0 != a => {
				Slot.0 = a;
				true
			}
			_ => false,
		}

	}

	pub fn add_notice_action(&mut self, Index: usize, Action: notice::Action) -> bool {

		for (a, _) in &mut self.live {
			if let Activity::AddOn(N) = a {
				N.actions.insert(Index.min(N.actions.len()), Action);
				return true;
			}
		}
		false

	}

	pub fn hover_notice(&mut self, Over: bool, NowMs: u64) {

		if Over == self.notice_hovered || self.closed {
			return;
		}
		if let Some((Activity::AddOn(N), Until)) = self.live.first_mut() && N.v == 2 {
			self.notice_hovered = Over;
			if Over {
				self.hover_since = NowMs;
			} else {
				*Until = NowMs + N.ms;
			}
		}

	}

	pub fn dismiss_notice(&mut self, NowMs: u64) {
		if !self.closed && matches!(self.compact(), Some(Activity::AddOn(_))) {
			self.collapse(NowMs);
			self.live.remove(0);
			self.notice_hovered = false;
			self.turns = 0;
		}
	}

	pub fn tick(&mut self, NowMs: u64) -> bool {

		if self.expanded {
			return false;
		}
		if self.notice_hovered && NowMs >= self.hover_since.saturating_add(MAX_HOVER_MS) {
			self.hover_notice(false, NowMs);
		}
		let Before = self.live.len();
		self.live.retain(|(a, Until)| *Until > NowMs || (self.notice_hovered && matches!(a, Activity::AddOn(_))));
		if self.live.is_empty() {
			self.closed = false;
			self.turns = 0;
		}
		self.live.len() != Before

	}

	pub fn has_live(&self) -> bool {
		!self.live.is_empty()
	}

	pub fn form(&self) -> Form {
		match (self.live.len(), self.expanded) {
			(0, _) => Form::Hidden,
			_ if self.closed => Form::Hidden,
			(_, true) => Form::Expanded,
			(1, false) => Form::Compact,
			_ => Form::CompactAndMinimal,
		}
	}

	pub fn compact(&self) -> Option<&Activity> {
		self.live.first().map(|(a, _)| a)
	}

	pub fn minimal(&self) -> Option<&Activity> {
		if self.expanded { None } else { self.live.get(1).map(|(a, _)| a) }
	}

	pub fn cycle(&mut self, NowMs: u64) {

		if self.live.is_empty() {
			return;
		}
		self.hover_notice(false, NowMs);
		self.expanded = false;
		if self.closed {
			self.closed = false;
			self.turns = 0;
		} else if self.turns + 1 >= self.live.len() {
			let Back = self.turns % self.live.len();
			self.live.rotate_right(Back);
			self.closed = true;
			self.turns = 0;
			return;
		} else {
			self.live.rotate_left(1);
			self.turns += 1;
		}
		self.live[0].1 = self.live[0].1.max(NowMs + self.live[0].0.lifetime());

	}

	pub fn expand(&mut self) {
		if !self.live.is_empty() {
			self.expanded = true;
		}
	}

	pub fn collapse(&mut self, NowMs: u64) {

		if !self.expanded {
			return;
		}
		self.expanded = false;
		for (a, Until) in &mut self.live {
			*Until = NowMs + a.lifetime();
		}

	}

	pub fn next_deadline(&self) -> Option<u64> {

		if self.expanded {
			return None;
		}
		let Held = self.notice_hovered.then(|| self.hover_since.saturating_add(MAX_HOVER_MS));
		self.live.iter().skip(usize::from(self.notice_hovered)).map(|(_, Until)| *Until).chain(Held).min()

	}

	pub fn notice_hovered(&self) -> bool {
		self.notice_hovered
	}

	pub fn clear(&mut self) {

		self.live.clear();
		self.notice_hovered = false;
		self.expanded = false;
		self.closed = false;
		self.turns = 0;

	}
}

use super::layout::Rect;

pub const COMPACT_H: f32 = 36.0;
pub const MINIMAL_D: f32 = 36.0;
pub const GAP: f32 = 8.0;
pub const EXPANDED_W: f32 = 360.0;
pub const FULL_SCREEN_LIFT: f32 = 24.0;

pub fn compact_width(Kind: Kind) -> f32 {
	match Kind {
		Kind::Volume | Kind::Brightness => 220.0,
		Kind::Language => 96.0,
		Kind::Headset | Kind::Power | Kind::SafeToRemove => 240.0,
		Kind::Music => 320.0,
		Kind::Transfer | Kind::AddOn => 300.0,
		Kind::LockKey => 180.0,
	}
}

pub const MIN_W: f32 = 96.0;
pub const MAX_W: f32 = 380.0;

pub fn content_width(a: &Activity) -> f32 {

	let Letters = |S: &str| S.chars().count() as f32;
	let Chrome = 58.0;
	let W = match a {
		Activity::Volume { .. } | Activity::Brightness { .. } | Activity::LockKey { .. } => compact_width(a.kind()),
		Activity::Language { code: Code } => Chrome + Letters(Code) * 9.0,
		Activity::Headset { name: Name, battery: Battery } => Chrome + Letters(Name) * 7.5 + Battery.map_or(0.0, |_| 44.0),
		Activity::Power { percent: Percent, low: Low, plugged: Plugged } => Chrome + if *Plugged || *Low { 92.0 } else { 46.0 } + Percent.map_or(0.0, |_| 40.0),
		Activity::SafeToRemove { label: Label, .. } => Chrome + 90.0 + Letters(Label) * 6.5,
		Activity::Music { title: Title, artist: Artist, .. } => Chrome + Letters(Title) * 7.5 + Letters(Artist) * 6.5 + 24.0,
		Activity::AddOn(N) => Chrome + (Letters(&N.title) * 7.5).max(Letters(&N.app) * 6.5 + N.subtitle.as_deref().map_or(0.0, |S| 10.0 + Letters(S) * 6.5)),
		Activity::Transfer { title: Title, state: TransferState::Running, .. } => Chrome + Letters(Title).min(22.0) * 7.5 + 130.0,
		Activity::Transfer { title: Title, state: TransferState::Done, .. } => Chrome + 44.0 + Letters(Title) * 6.5,
		Activity::Transfer { title: Title, state: TransferState::Failed(Why), .. } => Chrome + Letters(Title) * 7.5 + Letters(Why) * 6.5,
	};
	W.clamp(MIN_W, MAX_W)

}

pub fn expanded_height(Kind: Kind) -> f32 {
	match Kind {
		Kind::Volume | Kind::Brightness | Kind::LockKey => 96.0,
		Kind::Headset | Kind::Power | Kind::Language | Kind::SafeToRemove => 120.0,
		Kind::Music => 160.0,
		Kind::Transfer | Kind::AddOn => 120.0,
	}
}

pub fn corner_radius(Kind: Kind, H: f32) -> f32 {

	let Full = H / 2.0;
	if Kind == Kind::Music { Full.min(44.0) } else { Full }

}

pub fn rect_for(Form: Form, Kind: Option<Kind>, Anchor: Rect, Unit: f32, FullScreen: bool) -> Rect {

	let Kind = Kind.unwrap_or(Kind::Volume);
	rect_sized(Form, Kind, compact_width(Kind), Anchor, Unit, FullScreen)

}

pub fn rect_sized(Form: Form, Kind: Kind, CompactW: f32, Anchor: Rect, Unit: f32, FullScreen: bool) -> Rect {

	let Px = |V: f32| (V * Unit).round() as i32;
	let Bottom = if FullScreen { Anchor.bottom - Px(FULL_SCREEN_LIFT) } else { Anchor.top - Px(GAP) };
	let (W, H) = match Form {
		Form::Hidden => (Px(CompactW), 0),
		Form::Compact => (Px(CompactW), Px(COMPACT_H)),
		Form::CompactAndMinimal => (Px(CompactW) + Px(GAP) + Px(MINIMAL_D), Px(COMPACT_H)),
		Form::Expanded => (Px(EXPANDED_W), Px(expanded_height(Kind))),
	};
	let Centre = (Anchor.left + Anchor.right) / 2;
	let Left = Centre - W / 2;
	Rect::new(Left, Bottom - H, Left + W, Bottom)

}

pub fn target_monitor(Front: Option<Rect>, Monitors: &[Rect], Primary: Rect) -> Rect {

	let Some(F) = Front else { return Primary };
	let (X, Y) = ((F.left + F.right) / 2, (F.top + F.bottom) / 2);
	Monitors.iter().copied().find(|M| X >= M.left && X < M.right && Y >= M.top && Y < M.bottom).unwrap_or(Primary)

}

pub fn suppress_in_fullscreen(Kind: Kind, FullScreen: bool, HideMusicFullscreen: bool) -> bool {
	FullScreen && HideMusicFullscreen && Kind == Kind::Music
}

#[cfg(test)]
mod tests {
	use super::*;

	fn copying(Pct: f32) -> Activity {
		Activity::Transfer { title: "Copying 3 items".into(), fraction: Some(Pct), state: TransferState::Running }
	}

	#[test]
	fn a_running_operation_goes_on_in_its_place_without_taking_the_front() {

		let mut I = Island::new();
		I.update(copying(0.1), 0);
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Transfer), "the first one is news");
		I.push(Activity::Volume { level: 0.5, muted: false }, 100);
		I.update(copying(0.2), 200);
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Volume), "the volume alert keeps the front");
		assert_eq!(I.minimal(), Some(&copying(0.2)));
		for T in (1000..=9000).step_by(1000) {
			I.update(copying(T as f32 / 10_000.0), T);
			I.tick(T);
		}
		assert!(I.live.iter().any(|(a, _)| a.kind() == Kind::Transfer));

	}

	#[test]
	fn an_update_does_not_open_an_island_the_user_closed() {

		let mut I = Island::new();
		I.update(copying(0.1), 0);
		I.cycle(10);
		assert_eq!(I.form(), Form::Hidden);
		I.update(copying(0.5), 1000);
		assert_eq!(I.form(), Form::Hidden);
		I.push(Activity::Transfer { title: "Copying 3 items".into(), fraction: None, state: TransferState::Done }, 2000);
		assert_eq!(I.form(), Form::Compact, "the end is news");

	}

	#[test]
	fn a_running_operation_s_width_does_not_grow_with_a_long_title() {

		let Short = content_width(&Activity::Transfer { title: "x".repeat(22), fraction: Some(0.5), state: TransferState::Running });
		let Long = content_width(&Activity::Transfer { title: "x".repeat(200), fraction: Some(0.5), state: TransferState::Running });
		assert_eq!(Short, Long);
		assert!(Long <= MAX_W);

	}

	#[test]
	fn a_refresh_changes_what_is_there_and_nothing_else() {

		let Song = |Playing| Activity::Music { title: "Song".into(), artist: "Band".into(), app: "Spotify".into(), playing: Playing };
		let mut I = Island::new();
		assert!(!I.refresh(Song(true)), "nothing is added");
		assert_eq!(I.form(), Form::Hidden);
		I.push(Song(true), 0);
		I.push(Activity::Volume { level: 0.5, muted: false }, 100);
		assert!(I.refresh(Song(false)));
		assert!(!I.refresh(Song(false)), "the same again");
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Volume), "not brought to the front");
		assert_eq!(I.minimal(), Some(&Song(false)));
		assert_eq!(I.next_deadline(), Some(1600), "the times stand");
		I.cycle(200);
		I.cycle(210);
		assert_eq!(I.form(), Form::Hidden);
		assert!(I.refresh(Song(true)));
		assert_eq!(I.form(), Form::Hidden, "a closed island stays closed");

	}

	#[test]
	fn the_three_lock_keys_and_no_other() {

		assert_eq!([0x14, 0x90, 0x91].map(LockKey::of), [Some(LockKey::Caps), Some(LockKey::Num), Some(LockKey::Scroll)]);
		assert_eq!(LockKey::of(0x2D), None, "Insert has no state to show");
		let a = Activity::LockKey { key: LockKey::Caps, on: true };
		assert_eq!((a.kind(), content_width(&a), duration_ms(a.kind())), (Kind::LockKey, 180.0, 1500));

	}

	#[test]
	fn a_volume_alert_lasts_a_second_and_a_half_after_the_last_change() {

		let mut I = Island::new();
		I.push(Activity::Volume { level: 0.5, muted: false }, 0);
		I.push(Activity::Volume { level: 0.6, muted: false }, 1000);
		assert!(!I.tick(2400));
		assert_eq!(I.form(), Form::Compact);
		assert!(I.tick(2500));
		assert_eq!(I.form(), Form::Hidden);

	}

	#[test]
	fn the_newer_kind_takes_the_compact_place_and_the_older_becomes_minimal() {

		let mut I = Island::new();
		I.push(Activity::Power { plugged: true, percent: Some(40), low: false }, 0);
		I.push(Activity::Volume { level: 0.3, muted: false }, 100);
		assert_eq!(I.form(), Form::CompactAndMinimal);
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Volume));
		assert_eq!(I.minimal().map(Activity::kind), Some(Kind::Power));
		I.tick(1600);
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Power));
		assert_eq!(I.form(), Form::Compact);

	}

	#[test]
	fn never_more_than_two_on_screen_and_cycle_brings_the_others() {

		let mut I = Island::new();
		I.push(Activity::Language { code: "TR".into() }, 0);
		I.push(Activity::Power { plugged: false, percent: Some(80), low: false }, 10);
		I.push(Activity::Volume { level: 0.2, muted: false }, 20);
		assert_eq!(I.form(), Form::CompactAndMinimal);
		I.cycle(30);
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Power));

	}

	#[test]
	fn an_expanded_island_does_not_time_out_until_collapsed() {

		let mut I = Island::new();
		I.push(Activity::Brightness { level: 0.7 }, 0);
		I.expand();
		assert!(!I.tick(10_000));
		assert_eq!(I.form(), Form::Expanded);
		I.collapse(10_000);
		I.tick(10_000 + 1500);
		assert_eq!(I.form(), Form::Hidden);

	}

	#[test]
	fn a_double_click_goes_round_the_activities_and_closed() {

		let mut I = Island::new();
		I.push(Activity::Language { code: "TR".into() }, 0);
		I.push(Activity::Volume { level: 0.2, muted: false }, 10);
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Volume));
		I.cycle(20);
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Language));
		I.cycle(30);
		assert_eq!(I.form(), Form::Hidden, "after the last one: closed");
		assert!(I.has_live(), "closed by the user, the activities are still there");
		I.cycle(40);
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Volume), "and round again");

	}

	#[test]
	fn one_activity_closes_and_opens_on_a_double_click_and_news_opens_it() {

		let mut I = Island::new();
		I.push(Activity::Headset { name: "Buds".into(), battery: None }, 0);
		I.cycle(10);
		assert_eq!(I.form(), Form::Hidden);
		I.cycle(20);
		assert_eq!(I.form(), Form::Compact);
		I.cycle(30);
		I.push(Activity::Volume { level: 0.5, muted: false }, 40);
		assert_eq!(I.form(), Form::CompactAndMinimal, "new news opens a closed island");

	}

	#[test]
	fn the_island_follows_the_monitor_of_the_window_in_front() {

		let (a, B) = (Rect::new(0, 0, 2560, 1440), Rect::new(2560, -400, 4480, 680));
		assert_eq!(target_monitor(Some(Rect::new(2700, -300, 3800, 500)), &[a, B], a), B);
		assert_eq!(target_monitor(Some(Rect::new(100, 100, 900, 700)), &[a, B], a), a);
		assert_eq!(target_monitor(None, &[a, B], a), a);
		assert_eq!(target_monitor(Some(Rect::new(9000, 0, 9100, 100)), &[a, B], a), a, "off every monitor: the primary");

	}

	#[test]
	fn a_new_track_shows_for_three_seconds() {

		let mut I = Island::new();
		I.push(Activity::Music { title: "Song".into(), artist: "Band".into(), app: "Spotify".into(), playing: true }, 0);
		assert_eq!(I.compact().map(Activity::kind), Some(Kind::Music));
		assert!(!I.tick(2999));
		assert!(I.tick(3000));
		assert_eq!(compact_width(Kind::Music), 320.0);

	}

	#[test]
	fn the_island_is_as_wide_as_what_it_says() {

		let Short = content_width(&Activity::Language { code: "TR".into() });
		let Long = content_width(&Activity::Music { title: "A rather long song title".into(), artist: "Some Band".into(), app: "Spotify".into(), playing: true });
		assert_eq!(Short, MIN_W, "a language code: the narrowest island");
		assert!(Long > 300.0 && Long <= MAX_W, "{Long}");
		let Huge = content_width(&Activity::Music { title: "x".repeat(200), artist: String::new(), app: String::new(), playing: true });
		assert_eq!(Huge, MAX_W, "never wider than the widest");
		assert_eq!(content_width(&Activity::Volume { level: 0.5, muted: false }), 220.0);

	}

	#[test]
	fn only_the_tall_music_form_has_less_than_a_full_capsules_corners() {

		assert_eq!(corner_radius(Kind::Music, COMPACT_H), 18.0);
		assert_eq!(corner_radius(Kind::Music, expanded_height(Kind::Music)), 44.0);
		assert_eq!(corner_radius(Kind::Headset, expanded_height(Kind::Headset)), 60.0);

	}

	#[test]
	fn nothing_left_means_no_deadline() {
		assert_eq!(Island::new().next_deadline(), None);
	}

	#[test]
	fn the_compact_island_stands_centred_above_the_middle_island_and_never_overlaps_it() {

		let Mid = Rect::new(800, 1350, 1760, 1430);
		let R = rect_for(Form::Compact, Some(Kind::Volume), Mid, 1.0, false);
		assert_eq!(R.bottom, Mid.top - 8);
		assert_eq!((R.left + R.right) / 2, (Mid.left + Mid.right) / 2);
		assert_eq!(R.width(), 220);
		assert_eq!(R.height(), 36);

	}

	#[test]
	fn in_full_screen_it_stands_at_the_bottom_centre_of_the_monitor() {

		let Mon = Rect::new(0, 0, 2560, 1440);
		let R = rect_for(Form::Compact, Some(Kind::Brightness), Mon, 1.25, true);
		assert_eq!(R.bottom, 1440 - 30);
		assert_eq!((R.left + R.right) / 2, 1280);

	}

	#[test]
	fn hidden_is_a_zero_height_strip_where_the_compact_island_stands() {

		let Mid = Rect::new(800, 1350, 1760, 1430);
		let H = rect_for(Form::Hidden, Some(Kind::Volume), Mid, 1.0, false);
		assert_eq!(H.height(), 0);
		assert_eq!(H.bottom, Mid.top - 8);

	}

	#[test]
	fn the_minimal_circle_widens_the_island_to_the_right() {

		let Mid = Rect::new(800, 1350, 1760, 1430);
		let a = rect_for(Form::Compact, Some(Kind::Volume), Mid, 1.0, false);
		let B = rect_for(Form::CompactAndMinimal, Some(Kind::Volume), Mid, 1.0, false);
		assert_eq!(B.width(), a.width() + 8 + 36);

	}

	#[test]
	fn music_alerts_can_be_suppressed_in_full_screen_without_hiding_other_alerts() {

		assert!(suppress_in_fullscreen(Kind::Music, true, true));
		assert!(!suppress_in_fullscreen(Kind::Music, false, true));
		assert!(!suppress_in_fullscreen(Kind::Music, true, false));
		for Kind in [
			Kind::Volume,
			Kind::Brightness,
			Kind::Headset,
			Kind::Power,
			Kind::Language,
			Kind::SafeToRemove,
			Kind::Transfer,
			Kind::LockKey,
			Kind::AddOn,
		] {
			assert!(!suppress_in_fullscreen(Kind, true, true), "{Kind:?} still shows in full screen");
		}

	}
}
