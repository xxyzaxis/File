pub mod hint;
pub mod listener;
pub mod mute;
mod restext;

use std::fmt;
use std::time::{Duration, Instant};

pub const POLL_EVERY: Duration = Duration::from_secs(2);
pub const REMOVE_SETTLE: Duration = Duration::from_millis(250);
pub const REMOVE_MAX_WAIT: Duration = Duration::from_millis(750);
pub const HR_NOT_FOUND: i32 = 0x80070490u32 as i32;

pub fn batch_refused(Total: usize, Succeeded: usize, NonNotFoundFailed: usize) -> bool {
	Total > 0 && Succeeded == 0 && NonNotFoundFailed > 0
}

pub fn remove_burst_due(Burst: Option<(Instant, Instant)>) -> Option<Instant> {
	Burst.map(|(First, Last)| (Last + REMOVE_SETTLE).min(First + REMOVE_MAX_WAIT))
}

pub const PRIVACY_PAGE: &str = "ms-settings:privacy-notifications";

pub const MAX_TITLE: usize = 160;
pub const MAX_BODY: usize = 600;
pub const READ_PARALLEL_MIN: usize = 16;
pub const READ_MAX_WORKERS: usize = 8;

pub fn read_worker_count(Items: usize) -> usize {
	if Items < READ_PARALLEL_MIN { 1 } else { (Items / 8).clamp(1, READ_MAX_WORKERS) }
}

pub fn toast_texts(Elements: impl IntoIterator<Item = String>) -> Option<(String, String)> {

	let mut Kept = Elements.into_iter().map(|S| S.trim().to_string()).filter(|S| !S.is_empty());
	let Title: String = Kept.next()?.chars().take(MAX_TITLE).collect();
	let Body: String = Kept.collect::<Vec<_>>().join("\n").chars().take(MAX_BODY).collect();
	Some((Title, Body))

}

#[derive(Clone, PartialEq, Eq)]
pub struct Toast {
	pub id: u32,
	pub app_id: String,
	pub app: String,
	pub title: String,
	pub body: String,
	pub created: i64,
}

impl fmt::Debug for Toast {
	fn fmt(&self, F: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(F, "Toast #{} (title {} chars, body {} chars)", self.id, self.title.chars().count(), self.body.chars().count())
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawAccess {
	Allowed,
	Denied,
	Unspecified,
	Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
	Granted,
	Denied,
	NotAsked,
	Unavailable,
}

pub fn access_of(Raw: RawAccess) -> Access {
	match Raw {
		RawAccess::Allowed => Access::Granted,
		RawAccess::Denied => Access::Denied,
		RawAccess::Unspecified => Access::NotAsked,
		RawAccess::Failed => Access::Unavailable,
	}
}

impl Access {
	pub fn may_read(self) -> bool {
		self == Access::Granted
	}
}

pub fn dot_visible(Access: Access, Count: usize) -> bool {
	Access.may_read() && Count > 0
}

pub fn readable_count(Ids: impl Iterator<Item = Option<u32>>) -> usize {
	Ids.filter(|Id| Id.is_some()).count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fake {
	Many,
	Arriving,
	Empty,
	Denied,
	NotAsked,
}

pub fn parse_fake(V: &str) -> Option<Fake> {
	match V.trim().to_ascii_lowercase().as_str() {
		"many" => Some(Fake::Many),
		"arriving" => Some(Fake::Arriving),
		"empty" => Some(Fake::Empty),
		"denied" => Some(Fake::Denied),
		"notasked" => Some(Fake::NotAsked),
		_ => None,
	}
}

pub fn fake_from_env() -> Option<Fake> {
	std::env::var("FOLDWICK_TOASTS_FAKE").ok().and_then(|V| parse_fake(&V))
}

pub const REMOVE_ENV: &str = "FOLDWICK_TOASTS_REMOVE";

pub fn removal_enabled(fake: Option<Fake>, Env: Option<&str>) -> bool {
	match fake {
		Some(Fake::Many | Fake::Arriving) => true,
		Some(_) => false,
		None => !Env.is_some_and(|V| matches!(V.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off")),
	}
}

pub fn fake_toasts(Now: i64) -> Vec<Toast> {

	let T = |Id: u32, App: &str, Title: &str, Body: &str, Age: i64| Toast { id: Id, app_id: String::new(), app: App.into(), title: Title.into(), body: Body.into(), created: Now - Age };
	vec![
		T(1001, "Deneme Posta", "Yeni ileti", "Toplantı yarın saat ikide.\nGündem ekte.", 20),
		T(1002, "Deneme Posta", "Başka bir ileti", "", 5 * 60 + 10),
		T(1003, "Deneme Sohbet", "Bir başlık, ekrana sığmayacak kadar uzun bir başlık olsun diye uzatılmış", "Birinci satır\nİkinci satır\nÜçüncü satır\nDördüncü satır\nBeşinci satır", 2 * 3_600 + 30),
		T(1004, "Deneme Sohbet", "Kısa", "Tek satırlık bir metin.", 26 * 3_600),
		T(1005, "Deneme Takvim", "Etkinlik", "Bu bir deneme bildirimidir; gerçek bir bildirim değildir.", 3 * 86_400),
	]

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
	pub access: Access,
	pub toasts: Vec<Toast>,
	pub remove_refused: bool,
}

impl Snapshot {
	pub fn empty(Access: Access) -> Snapshot {
		Snapshot { access: Access, toasts: Vec::new(), remove_refused: false }
	}

	pub fn removal_offered(&self) -> bool {
		self.access.may_read() && !self.toasts.is_empty() && !self.remove_refused
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
	pub app_id: String,
	pub app: String,
	pub items: Vec<usize>,
}

pub fn group_key(T: &Toast) -> String {
	if T.app_id.trim().is_empty() { T.app.trim().to_lowercase() } else { T.app_id.trim().to_lowercase() }
}

fn newest_first(a: &Toast, B: &Toast) -> std::cmp::Ordering {
	B.created.cmp(&a.created).then(B.id.cmp(&a.id))
}

pub fn group(Toasts: &[Toast]) -> Vec<Group> {

	let mut Order: Vec<usize> = (0..Toasts.len()).collect();
	Order.sort_by(|&a, &B| newest_first(&Toasts[a], &Toasts[B]));
	let mut Groups: Vec<(String, Group)> = Vec::new();
	for I in Order {
		let Key = group_key(&Toasts[I]);
		match Groups.iter_mut().find(|(K, _)| *K == Key) {
			Some((_, G)) => G.items.push(I),
			None => Groups.push((Key, Group { app_id: Toasts[I].app_id.clone(), app: Toasts[I].app.clone(), items: vec![I] })),
		}
	}
	Groups.into_iter().map(|(_, G)| G).collect()

}

pub fn draw_order(Toasts: &[Toast], Groups: &[Group]) -> Vec<u32> {
	Groups.iter().flat_map(|G| G.items.iter().map(|&I| Toasts[I].id)).collect()
}

pub fn clamp_text(Text: &str, MaxLines: usize, MaxChars: usize) -> String {

	let mut Out = String::new();
	let mut Cut = false;
	for (Lines, Line) in Text.split(['\n', '\r']).map(str::trim).filter(|L| !L.is_empty()).enumerate() {
		if Lines == MaxLines {
			Cut = true;
			break;
		}
		if Lines > 0 {
			Out.push('\n');
		}
		let Room = MaxChars.saturating_sub(Out.chars().count());
		let N = Line.chars().count();
		if N > Room {
			Out.extend(Line.chars().take(Room.saturating_sub(1)));
			Cut = true;
			break;
		}
		Out.push_str(Line);
	}
	if Cut {
		let Trimmed = Out.trim_end().trim_end_matches('…').len();
		Out.truncate(Trimmed);
		if !Out.is_empty() {
			Out.push('…');
		}
	}
	Out

}

pub fn body_lines(Body: &str) -> String {
	clamp_text(Body, 3, 240)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ago {
	Now,
	Minutes(u32),
	Hours(u32),
	Yesterday,
	Date,
}

pub fn ago(AgeSecs: i64, Today: i64, Then: i64) -> Ago {
	if AgeSecs < 60 {
		Ago::Now
	} else if AgeSecs < 3_600 {
		Ago::Minutes((AgeSecs / 60) as u32)
	} else if AgeSecs < 86_400 {
		Ago::Hours((AgeSecs / 3_600) as u32)
	} else if Today - Then == 1 {
		Ago::Yesterday
	} else {
		Ago::Date
	}
}

pub fn age_of(Created: i64, Now: i64, Today: i64, Then: impl FnOnce() -> i64) -> Option<Ago> {
	(Created > 0).then(|| ago(Now - Created, Today, Then()))
}

pub fn take_turn<'a>(Read: Option<Snapshot>, Removal: &mut RemoveWatch, Refused: bool, RemovalOn: bool, Last: &'a mut Option<Snapshot>) -> Option<&'a Snapshot> {

	let mut Snap = Read?;
	Removal.polled(&Snap.toasts.iter().map(|T| T.id).collect::<Vec<_>>());
	Snap.remove_refused = Refused || !RemovalOn || !Removal.offer();
	if Last.as_ref() == Some(&Snap) {
		return None;
	}
	*Last = Some(Snap);
	Last.as_ref()

}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
	pub added: Vec<u32>,
	pub removed: Vec<u32>,
	pub changed: Vec<u32>,
}

impl Diff {
	pub fn is_empty(&self) -> bool {
		self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
	}
}

pub fn diff(Old: &[Toast], New: &[Toast]) -> Diff {

	let mut D = Diff::default();
	for N in New {
		match Old.iter().find(|O| O.id == N.id) {
			None => D.added.push(N.id),
			Some(O) if O != N => D.changed.push(N.id),
			Some(_) => {}
		}
	}
	D.removed = Old.iter().filter(|O| !New.iter().any(|N| N.id == O.id)).map(|O| O.id).collect();
	D

}

pub fn keep_cursor(OldOrder: &[u32], Cursor: Option<u32>, NewOrder: &[u32]) -> Option<u32> {

	let C = Cursor?;
	if NewOrder.contains(&C) {
		return Some(C);
	}
	let At = OldOrder.iter().position(|&I| I == C)?;
	OldOrder[At + 1..].iter().chain(OldOrder[..At].iter().rev()).copied().find(|I| NewOrder.contains(I)).or_else(|| NewOrder.first().copied())

}

#[derive(Clone, Debug, Default)]
pub struct RemoveWatch {
	asked: Vec<(u32, u8)>,
	works: bool,
	ignored: bool,
}

impl RemoveWatch {
	pub const LOOKS: u8 = 2;

	pub fn asked(&mut self, Ids: impl IntoIterator<Item = u32>) {
		self.asked.extend(Ids.into_iter().map(|I| (I, 0)));
	}

	pub fn polled(&mut self, Listed: &[u32]) {

		let mut Ignored = false;
		let mut Works = false;
		self.asked.retain_mut(|(Id, Looks)| {
			if !Listed.contains(Id) {
				Works = true;
				return false;
			}
			*Looks += 1;
			if *Looks >= Self::LOOKS {
				Ignored = true;
				return false;
			}
			true
		});
		self.works |= Works;
		if Ignored && !self.works {
			self.ignored = true;
		}

	}

	pub fn offer(&self) -> bool {
		!self.ignored
	}

	pub fn pending(&self) -> bool {
		!self.asked.is_empty()
	}
}

pub const HINT_MIN_GAP: Duration = Duration::from_secs(3);
pub const HINT_SETTLE: Duration = Duration::from_millis(800);
pub const HINT_BURST_CAP: Duration = Duration::from_secs(3);
pub const HINT_MAX_GAP: Duration = Duration::from_secs(60);
pub const HINT_ECHO_BASE: Duration = Duration::from_secs(2);
pub const HINT_ECHO_MAX: Duration = Duration::from_secs(30);
pub const HINT_LOOP_STOP: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintNotice {
	None,
	SelfWriteEchoIgnored,
	SlowedDown,
	Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelWait {
	Poll(Duration),
	Until(Option<Instant>),
}

pub fn panel_wait(fake: bool, RemovalPending: bool, Access: Option<Access>, Hinted: bool, SelfWrites: bool, Due: Option<Instant>, Poll: Duration) -> PanelWait {

	if fake || RemovalPending || !Access.is_some_and(Access::may_read) {
		return PanelWait::Poll(Poll);
	}
	if Hinted {
		return PanelWait::Until(Due);
	}
	if SelfWrites {
		return PanelWait::Until(None);
	}
	PanelWait::Poll(Poll)

}

pub fn read_at(LastRead: Option<Instant>, FirstHint: Instant, LastHint: Instant) -> Instant {
	read_after_gap(HINT_MIN_GAP, LastRead, FirstHint, LastHint)
}

fn read_after_gap(Gap: Duration, LastRead: Option<Instant>, FirstHint: Instant, LastHint: Instant) -> Instant {

	let Earliest = LastRead.map_or(FirstHint, |T| T + Gap);
	(LastHint + HINT_SETTLE).min(FirstHint + HINT_BURST_CAP).max(Earliest)

}

#[derive(Clone, Copy, Debug, Default)]
pub struct HintTimer {
	burst: Option<(Instant, Instant)>,
	paused: bool,
	told_while_paused: bool,
	idle_reads: u32,
	self_writes: bool,
	ignore_until: Option<Instant>,
	stopped: bool,
}

impl HintTimer {
	pub fn hint(&mut self, Now: Instant) {

		if self.paused || self.stopped {
			return;
		}
		if self.ignore_until.is_some_and(|Until| Now < Until) {
			return;
		}
		match &mut self.burst {
			Some((_, Last)) => *Last = Now,
			None => self.burst = Some((Now, Now)),
		}

	}

	pub fn panel_told(&mut self, Now: Instant, HasItems: bool) {

		if self.paused {
			self.told_while_paused = true;
		}
		self.idle_reads = 0;
		self.stopped = false;
		if HasItems {
			let Until = Now + self.echo_window();
			self.ignore_until = Some(self.ignore_until.map_or(Until, |Prev| Prev.max(Until)));
		}

	}

	pub fn set_paused(&mut self, Paused: bool, Now: Instant) {

		if Paused == self.paused {
			return;
		}
		self.paused = Paused;
		if Paused {
			self.burst = None;
			self.told_while_paused = false;
		} else {
			self.idle_reads = 0;
			self.stopped = false;
			if !std::mem::take(&mut self.told_while_paused) {
				self.ignore_until = None;
				self.hint(Now);
			}
		}

	}

	pub fn due(&self, LastRead: Option<Instant>) -> Option<Instant> {
		self.burst.map(|(First, Last)| read_after_gap(self.gap(), LastRead, First, Last))
	}

	pub fn gap(&self) -> Duration {
		(HINT_MIN_GAP * 2u32.pow(self.idle_reads.min(5))).min(HINT_MAX_GAP)
	}

	pub fn echo_window(&self) -> Duration {

		let Shift = if self.self_writes { self.idle_reads } else { self.idle_reads.saturating_sub(2) };
		(HINT_ECHO_BASE * 2u32.pow(Shift.min(4))).min(HINT_ECHO_MAX)

	}

	pub fn self_writes(&self) -> bool {
		self.self_writes
	}

	pub fn read_done(&mut self, Changed: bool, Finished: Instant, WroteSelf: bool) -> HintNotice {

		self.burst = None;
		let FirstSelfWrite = WroteSelf && !self.self_writes;
		if WroteSelf {
			self.self_writes = true;
		}
		if Changed {
			self.idle_reads = 0;
		} else {
			self.idle_reads = self.idle_reads.saturating_add(1);
		}
		if WroteSelf || self.idle_reads >= 2 {
			let Until = Finished + self.echo_window();
			self.ignore_until = Some(self.ignore_until.map_or(Until, |Prev| Prev.max(Until)));
		} else {
			self.ignore_until = None;
		}
		if self.self_writes && !self.stopped && self.idle_reads >= HINT_LOOP_STOP {
			self.stopped = true;
			return HintNotice::Stopped;
		}
		if FirstSelfWrite {
			return HintNotice::SelfWriteEchoIgnored;
		}
		if !self.self_writes && self.idle_reads == 3 {
			return HintNotice::SlowedDown;
		}
		HintNotice::None

	}
}

pub fn unix_from_ticks(Ticks: i64) -> i64 {
	Ticks.div_euclid(10_000_000) - 11_644_473_600i64
}

pub fn now_unix() -> i64 {

	use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
	let Ft = unsafe { GetSystemTimeAsFileTime() };
	unix_from_ticks((i64::from(Ft.dwHighDateTime) << 32) | i64::from(Ft.dwLowDateTime))

}

pub fn local_clock(Unix: i64) -> Option<crate::dock::clock::ClockTime> {

	use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
	use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
	let Ticks = (Unix + 11_644_473_600i64).checked_mul(10_000_000).filter(|T| *T >= 0)?;
	let Ft = FILETIME { dwLowDateTime: (Ticks & 0xFFFF_FFFF) as u32, dwHighDateTime: (Ticks >> 32) as u32 };
	let (mut Utc, mut Local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
	unsafe {
		FileTimeToSystemTime(&Ft, &mut Utc).ok()?;
		SystemTimeToTzSpecificLocalTime(None, &Utc, &mut Local).ok()?;
	}
	Some(crate::dock::clock::ClockTime {
		year: Local.wYear,
		month: Local.wMonth as u8,
		day: Local.wDay as u8,
		hour: Local.wHour as u8,
		minute: Local.wMinute as u8,
		second: Local.wSecond as u8,
		millisecond: Local.wMilliseconds,
	})

}

pub fn local_day(Unix: i64) -> i64 {
	local_clock(Unix).map_or(0, |T| crate::dock::calendar::days_from_civil(i32::from(T.year), T.month, T.day))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn toast(Id: u32, AppId: &str, App: &str, Created: i64) -> Toast {
		Toast { id: Id, app_id: AppId.into(), app: App.into(), title: format!("t{Id}"), body: String::new(), created: Created }
	}

	#[test]
	fn only_a_granted_access_reads_the_list_and_nothing_asks() {

		assert_eq!(access_of(RawAccess::Allowed), Access::Granted);
		assert_eq!(access_of(RawAccess::Denied), Access::Denied);
		assert_eq!(access_of(RawAccess::Unspecified), Access::NotAsked);
		assert_eq!(access_of(RawAccess::Failed), Access::Unavailable);
		assert!(Access::Granted.may_read());
		for a in [Access::Denied, Access::NotAsked, Access::Unavailable] {
			assert!(!a.may_read(), "{a:?}");
			assert!(!dot_visible(a, 5), "no dot without access: {a:?}");
		}
		assert!(dot_visible(Access::Granted, 1));
		assert!(!dot_visible(Access::Granted, 0));

	}

	#[test]
	fn the_bell_counts_only_what_the_panel_can_show() {

		assert_eq!(readable_count([Some(1), None, Some(2)].into_iter()), 2);
		assert_eq!(readable_count([None, None].into_iter()), 0);
		assert_eq!(readable_count(std::iter::empty::<Option<u32>>()), 0);

	}

	#[test]
	fn zero_content_toasts_and_blank_leading_elements_are_skipped() {

		assert_eq!(toast_texts(["\n\t\t\t".into(), "\n\t\t".into()]), None);
		assert_eq!(toast_texts(Vec::<String>::new()), None);
		assert_eq!(
			toast_texts(["\n\t".into(), "  Title  ".into(), "   ".into(), " Body ".into()]),
			Some(("Title".into(), "Body".into()))
		);
		assert_eq!(toast_texts(["Only title".into()]), Some(("Only title".into(), String::new())));
		let LongTitle = "ş".repeat(MAX_TITLE + 20);
		let LongBody = "ğ".repeat(MAX_BODY + 20);
		let (T, B) = toast_texts([LongTitle, LongBody]).unwrap();
		assert_eq!(T.chars().count(), MAX_TITLE);
		assert_eq!(B.chars().count(), MAX_BODY);

	}

	#[test]
	fn the_call_that_asks_for_consent_is_never_made() {
		for (Name, Src) in [("mod.rs", include_str!("mod.rs")), ("listener.rs", include_str!("listener.rs")), ("hint.rs", include_str!("hint.rs"))] {
			let Code: String = Src.lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
			let Ask = ["Request", "AccessAsync("].concat();
			assert!(!Code.contains(&Ask), "{Name} calls the consent API");
		}
	}

	#[test]
	fn the_made_up_list_is_a_real_test_of_the_panel_and_is_off_unless_asked_for() {

		assert_eq!(parse_fake("many"), Some(Fake::Many));
		assert_eq!(parse_fake("arriving"), Some(Fake::Arriving));
		assert_eq!(parse_fake(" Denied "), Some(Fake::Denied));
		assert_eq!(parse_fake("notasked"), Some(Fake::NotAsked));
		assert_eq!(parse_fake("empty"), Some(Fake::Empty));
		assert_eq!(parse_fake(""), None);
		assert_eq!(parse_fake("1"), None);
		let Now = 1_800_000_000;
		let List = fake_toasts(Now);
		let Groups = group(&List);
		assert_eq!(Groups.len(), 3, "three programs");
		assert!(List.iter().all(|T| T.app_id.is_empty()), "a click starts nothing");
		let mut Ids: Vec<u32> = List.iter().map(|T| T.id).collect();
		Ids.sort_unstable();
		Ids.dedup();
		assert_eq!(Ids.len(), List.len());
		let Kinds: Vec<Ago> = List.iter().map(|T| ago(Now - T.created, local_day(Now), local_day(T.created))).collect();
		assert!(Kinds.contains(&Ago::Now) && Kinds.iter().any(|k| matches!(k, Ago::Minutes(_))) && Kinds.iter().any(|k| matches!(k, Ago::Hours(_))));
		assert!(Kinds.contains(&Ago::Yesterday) || Kinds.contains(&Ago::Date));
		assert!(List.iter().any(|T| T.body.lines().count() > 3), "a body that gets cut");
		assert!(List.iter().any(|T| T.title.chars().count() > 60), "a title that gets cut");
		assert!(List.iter().any(|T| T.body.is_empty()));

	}

	#[test]
	fn a_toast_never_shows_its_text_in_debug_output() {

		let T = Toast { id: 7, app_id: "a".into(), app: "App".into(), title: "SECRET-TITLE".into(), body: "SECRET-BODY".into(), created: 0 };
		let Shown = format!("{T:?} {:?}", Snapshot { access: Access::Granted, toasts: vec![T.clone()], remove_refused: false });
		assert!(!Shown.contains("SECRET"), "{Shown}");
		assert!(Shown.contains("#7"));

	}

	#[test]
	fn notifications_are_grouped_by_program_newest_first() {

		let List = vec![
			toast(1, "chat", "Chat", 100),
			toast(2, "mail", "Mail", 300),
			toast(3, "chat", "Chat", 200),
			toast(4, "news", "News", 250),
			toast(5, "mail", "Mail", 50),
		];
		let G = group(&List);
		assert_eq!(G.iter().map(|G| G.app.as_str()).collect::<Vec<_>>(), ["Mail", "News", "Chat"]);
		assert_eq!(G[0].items, vec![1, 4], "mail: id 2 (300) then id 5 (50)");
		assert_eq!(G[2].items, vec![2, 0], "chat: id 3 (200) then id 1 (100)");
		assert_eq!(draw_order(&List, &G), vec![2, 5, 4, 3, 1]);
		let mut All: Vec<usize> = G.iter().flat_map(|G| G.items.clone()).collect();
		All.sort_unstable();
		assert_eq!(All, vec![0, 1, 2, 3, 4]);

	}

	#[test]
	fn the_order_does_not_depend_on_how_windows_listed_them() {

		let a = vec![toast(1, "x", "X", 100), toast(2, "x", "X", 100), toast(3, "y", "Y", 100)];
		let mut B = a.clone();
		B.reverse();
		let Order = |L: &[Toast]| draw_order(L, &group(L));
		assert_eq!(Order(&a), Order(&B), "equal times: the later id is the newer");
		assert_eq!(Order(&a), vec![3, 2, 1]);
		let L = vec![toast(1, "", "Photos", 10), toast(2, "", "photos", 20), toast(3, "p!app", "Photos", 30)];
		assert_eq!(group(&L).len(), 2);
		assert_eq!(group(&[]).len(), 0);

	}

	#[test]
	fn the_body_is_cut_to_three_lines_and_a_number_of_characters() {

		assert_eq!(clamp_text("a\nb\nc", 3, 100), "a\nb\nc");
		assert_eq!(clamp_text("a\nb\nc\nd", 3, 100), "a\nb\nc…", "a fourth line is cut and says so");
		assert_eq!(clamp_text("  a  \n\n  \r\nb\r\n", 3, 100), "a\nb", "blank lines and edge spaces go");
		assert_eq!(clamp_text("", 3, 100), "");
		assert_eq!(clamp_text("\n \n", 3, 100), "");
		assert_eq!(clamp_text("abcdefghij", 3, 5), "abcd…", "the length limit counts the ellipsis");
		assert_eq!(clamp_text("abcde", 3, 5), "abcde", "exactly the limit is not cut");
		assert_eq!(clamp_text("çğıöşü çğıöşü", 3, 7), "çğıöşü…");
		assert_eq!(clamp_text("a…\nb\nc\nd", 3, 100), "a…\nb\nc…");
		assert_eq!(clamp_text("a\nb", 1, 100), "a…");
		assert_eq!(body_lines("1\n2\n3\n4"), "1\n2\n3…");
		let Long = "x".repeat(1000);
		assert_eq!(body_lines(&Long).chars().count(), 240);

	}

	#[test]
	fn how_long_ago() {

		assert_eq!(ago(0, 100, 100), Ago::Now);
		assert_eq!(ago(59, 100, 100), Ago::Now);
		assert_eq!(ago(-30, 100, 100), Ago::Now, "a clock behind the notification's");
		assert_eq!(ago(60, 100, 100), Ago::Minutes(1));
		assert_eq!(ago(5 * 60 + 59, 100, 100), Ago::Minutes(5));
		assert_eq!(ago(3_599, 100, 100), Ago::Minutes(59));
		assert_eq!(ago(3_600, 100, 100), Ago::Hours(1));
		assert_eq!(ago(2 * 3_600 + 5, 100, 100), Ago::Hours(2));
		assert_eq!(ago(86_399, 100, 99), Ago::Hours(23), "three hours before midnight is still hours");
		assert_eq!(ago(86_400, 100, 99), Ago::Yesterday);
		assert_eq!(ago(30 * 3_600, 100, 99), Ago::Yesterday);
		assert_eq!(ago(49 * 3_600, 100, 98), Ago::Date);
		assert_eq!(ago(10 * 86_400, 100, 90), Ago::Date);

	}

	#[test]
	fn a_poll_that_found_the_same_list_changes_nothing() {

		let a = vec![toast(1, "x", "X", 1), toast(2, "y", "Y", 2)];
		let mut B = a.clone();
		B.reverse();
		assert!(diff(&a, &a).is_empty());
		assert!(diff(&a, &B).is_empty(), "only the order differs: nothing to redraw");
		assert!(diff(&[], &[]).is_empty());

	}

	#[test]
	fn what_was_added_removed_or_changed_is_told_apart() {

		let Old = vec![toast(1, "x", "X", 1), toast(2, "y", "Y", 2), toast(3, "z", "Z", 3)];
		let mut New = vec![toast(2, "y", "Y", 2), toast(3, "z", "Z", 3), toast(4, "w", "W", 4)];
		New[1].title = "other".into();
		let D = diff(&Old, &New);
		assert_eq!(D, Diff { added: vec![4], removed: vec![1], changed: vec![3] });
		assert!(!D.is_empty());

	}

	#[test]
	fn the_keyboard_cursor_stays_on_its_notification() {

		let Old = [10, 11, 12, 13];
		assert_eq!(keep_cursor(&Old, Some(12), &[20, 10, 12, 13]), Some(12));
		assert_eq!(keep_cursor(&Old, Some(11), &[10, 12, 13]), Some(12));
		assert_eq!(keep_cursor(&Old, Some(13), &[10, 11, 12]), Some(12));
		assert_eq!(keep_cursor(&Old, Some(11), &[10]), Some(10));
		assert_eq!(keep_cursor(&Old, Some(11), &[30, 31]), Some(30));
		assert_eq!(keep_cursor(&Old, Some(11), &[]), None);
		assert_eq!(keep_cursor(&Old, None, &[10, 11]), None);
		assert_eq!(keep_cursor(&Old, Some(99), &[10]), None);

	}

	#[test]
	fn a_removal_that_is_ignored_takes_the_x_away_and_one_that_works_keeps_it() {

		let mut w = RemoveWatch::default();
		assert!(w.offer(), "before anything is tried");
		assert!(!w.pending());
		w.asked([5]);
		assert!(w.pending());
		w.polled(&[5, 6]);
		assert!(w.offer(), "one look is not enough: Windows may be a moment behind");
		assert!(w.pending(), "still waiting for its second look");
		w.polled(&[5, 6]);
		assert!(!w.offer(), "still listed after two looks: the call is ignored");
		assert!(!w.pending(), "settled");
		let mut w = RemoveWatch::default();
		w.asked([5]);
		w.polled(&[6]);
		assert!(!w.pending(), "gone on the first look: no follow-up poll needed");
		w.polled(&[6]);
		assert!(w.offer());
		w.asked([6]);
		w.polled(&[6]);
		w.polled(&[6]);
		assert!(w.offer());
		let mut w = RemoveWatch::default();
		w.asked([1, 2, 3]);
		w.polled(&[2, 3]);
		w.polled(&[2, 3]);
		assert!(w.offer());

	}

	fn at(Base: Instant, Ms: u64) -> Instant {
		Base + Duration::from_millis(Ms)
	}

	#[test]
	fn the_hint_waits_for_the_folder_to_settle_and_never_reads_more_than_once_in_three_seconds() {

		let B = Instant::now();
		assert_eq!(read_at(None, at(B, 0), at(B, 0)), at(B, 800));
		assert_eq!(read_at(Some(B), at(B, 20_000), at(B, 20_000)), at(B, 20_800));
		assert_eq!(read_at(Some(B), at(B, 1_000), at(B, 1_000)), at(B, 3_000));
		assert_eq!(read_at(Some(B), at(B, 2_500), at(B, 2_500)), at(B, 3_300));
		assert_eq!(read_at(None, at(B, 0), at(B, 2_900)), at(B, 3_000));

	}

	#[test]
	fn a_second_hint_inside_the_wait_never_brings_the_read_closer_than_the_gap() {

		let B = Instant::now();
		let mut T = HintTimer::default();
		T.hint(at(B, 500));
		assert_eq!(T.due(Some(B)), Some(at(B, 3_000)));
		T.hint(at(B, 1_000));
		assert_eq!(T.due(Some(B)), Some(at(B, 3_000)), "still not before 3 s since the read");
		for Ms in (1_000..2_900).step_by(100) {
			T.hint(at(B, Ms));
			assert!(T.due(Some(B)).unwrap() >= at(B, 3_000), "hint at {Ms} ms");
		}
		assert_eq!(T.read_done(true, at(B, 3_000), false), HintNotice::None);
		assert_eq!(T.due(Some(B)), None, "nothing waits after the read");

	}

	#[test]
	fn a_self_writing_read_ignores_its_own_echo_and_still_catches_later_notifications() {

		let B = Instant::now();
		let mut T = HintTimer::default();
		assert_eq!(T.read_done(true, B, true), HintNotice::SelfWriteEchoIgnored);
		assert!(T.self_writes());
		T.hint(B);
		T.hint(at(B, 350));
		T.hint(at(B, 1_999));
		assert_eq!(T.due(Some(B)), None, "self-echoes never schedule another read");
		T.hint(at(B, 5_000));
		assert_eq!(T.due(Some(B)), Some(at(B, 5_800)), "later change is read normally");
		assert_eq!(T.read_done(true, at(B, 6_000), true), HintNotice::None);
		T.hint(at(B, 6_400));
		assert_eq!(T.due(Some(at(B, 6_000))), None, "its echo is also dropped");
		assert_eq!(T.read_done(true, at(B, 10_000), false), HintNotice::None);
		T.hint(at(B, 10_400));
		assert_eq!(T.due(Some(at(B, 10_000))), Some(at(B, 13_000)), "non-writing read keeps immediate responsiveness");

	}

	#[test]
	fn a_late_self_write_widens_its_echo_window_and_eventually_stops() {

		let B = Instant::now();
		let mut T = HintTimer::default();
		assert_eq!(T.read_done(true, B, true), HintNotice::SelfWriteEchoIgnored);
		assert_eq!(T.echo_window(), Duration::from_secs(2));
		T.hint(at(B, 3_500));
		assert!(T.due(Some(B)).is_some());
		assert_eq!(T.read_done(false, at(B, 4_500), true), HintNotice::None);
		assert_eq!(T.echo_window(), Duration::from_secs(4));
		T.hint(at(B, 8_000));
		assert_eq!(T.due(Some(at(B, 4_500))), None, "caught by the 4 s window");
		let mut stopped = false;
		let mut Cursor = at(B, 100_000);
		for _ in 0..HINT_LOOP_STOP {
			if T.read_done(false, Cursor, true) == HintNotice::Stopped {
				stopped = true;
			}
			Cursor += Duration::from_secs(60);
		}
		assert!(stopped, "hard stop engages on persistent self-writing loop");
		T.hint(Cursor + Duration::from_secs(3_600));
		assert_eq!(T.due(Some(Cursor)), None, "stopped timer ignores further folder hints");
		T.set_paused(true, Cursor + Duration::from_secs(3_610));
		T.panel_told(Cursor + Duration::from_secs(3_611), true);
		T.set_paused(false, Cursor + Duration::from_secs(3_620));
		assert_eq!(T.due(Some(Cursor + Duration::from_secs(3_611))), None, "panel already told the count: no redundant read on close");
		T.hint(Cursor + Duration::from_secs(3_630));
		assert!(T.due(Some(Cursor + Duration::from_secs(3_611))).is_some(), "hints resume after the panel is used");

	}

	#[test]
	fn a_folder_that_keeps_changing_while_the_count_stays_slows_the_reads_down() {

		let B = Instant::now();
		let mut T = HintTimer::default();
		assert_eq!(T.gap(), HINT_MIN_GAP);
		let mut Warned = 0;
		for I in 0..10u64 {
			if T.read_done(false, at(B, I * 1_000), false) == HintNotice::SlowedDown {
				Warned += 1;
			}
		}
		assert_eq!(Warned, 1, "said once");
		assert_eq!(T.gap(), HINT_MAX_GAP);
		T.hint(at(B, 10_000));
		assert_eq!(T.due(Some(at(B, 9_000))), None, "inside adaptive echo window");
		T.hint(at(B, 40_000));
		assert_eq!(T.due(Some(at(B, 9_000))), Some(at(B, 69_000)), "a minute after the last read");
		assert_eq!(T.read_done(true, at(B, 69_000), false), HintNotice::None);
		assert_eq!(T.gap(), HINT_MIN_GAP, "a new count: every 3 s again");
		T.read_done(false, at(B, 75_000), false);
		T.set_paused(true, at(B, 76_000));
		T.set_paused(false, at(B, 77_000));
		assert_eq!(T.gap(), HINT_MIN_GAP, "the panel closing: every 3 s again");

	}

	#[test]
	fn the_hint_timer_is_silent_while_the_panel_is_open_and_skips_redundant_close_read_when_told() {

		let B = Instant::now();
		let mut T = HintTimer::default();
		T.hint(at(B, 100));
		T.set_paused(true, at(B, 200));
		assert_eq!(T.due(None), None, "what waited is dropped: the panel reads the list itself");
		T.hint(at(B, 300));
		T.hint(at(B, 400));
		assert_eq!(T.due(None), None, "changes while open read nothing");
		T.set_paused(true, at(B, 500));
		assert_eq!(T.due(None), None, "opening twice changes nothing");
		T.set_paused(false, at(B, 10_000));
		assert_eq!(T.due(Some(B)), Some(at(B, 10_800)), "closed without a panel reading: one read after the settle time");
		T.set_paused(false, at(B, 11_000));
		assert_eq!(T.due(Some(B)), Some(at(B, 10_800)), "closing twice does not ask again");
		T.set_paused(true, at(B, 20_000));
		T.panel_told(at(B, 20_200), true);
		T.set_paused(false, at(B, 20_400));
		assert_eq!(T.due(Some(at(B, 20_200))), None, "panel already told the count");
		T.hint(at(B, 20_600));
		assert_eq!(T.due(Some(at(B, 20_200))), None, "panel's own folder echo right after close is ignored");
		T.hint(at(B, 23_000));
		assert_eq!(T.due(Some(at(B, 20_200))), Some(at(B, 23_800)), "later real change is read");

	}

	#[test]
	fn open_panel_waits_on_folder_watch_instead_of_polling_when_access_is_granted() {

		let B = Instant::now();
		let Poll = POLL_EVERY;
		assert_eq!(panel_wait(true, false, Some(Access::Granted), true, true, None, Poll), PanelWait::Poll(Poll));
		assert_eq!(panel_wait(false, true, Some(Access::Granted), true, true, None, Poll), PanelWait::Poll(Poll));
		assert_eq!(panel_wait(false, false, Some(Access::Denied), true, false, None, Poll), PanelWait::Poll(Poll));
		assert_eq!(panel_wait(false, false, None, true, false, None, Poll), PanelWait::Poll(Poll));
		assert_eq!(panel_wait(false, false, Some(Access::Granted), true, true, None, Poll), PanelWait::Until(None));
		assert_eq!(panel_wait(false, false, Some(Access::Granted), true, false, Some(at(B, 5_000)), Poll), PanelWait::Until(Some(at(B, 5_000))));
		assert_eq!(panel_wait(false, false, Some(Access::Granted), false, true, None, Poll), PanelWait::Until(None));
		assert_eq!(panel_wait(false, false, Some(Access::Granted), false, false, None, Poll), PanelWait::Poll(Poll));

	}

	#[test]
	fn removing_is_on_in_the_real_mode_unless_switched_off() {

		assert!(removal_enabled(None, None));
		assert!(removal_enabled(None, Some("")));
		assert!(removal_enabled(None, Some("1")));
		assert!(!removal_enabled(None, Some("0")));
		assert!(!removal_enabled(None, Some(" Off ")));
		assert!(removal_enabled(Some(Fake::Many), None), "the made-up list is in memory");
		for F in [Fake::Empty, Fake::Denied, Fake::NotAsked] {
			assert!(!removal_enabled(Some(F), None));
		}

	}

	#[test]
	fn the_x_is_offered_only_for_a_readable_list_that_is_not_refused() {

		let List = vec![toast(1, "x", "X", 1)];
		let IsOk = Snapshot { access: Access::Granted, toasts: List.clone(), remove_refused: false };
		assert!(IsOk.removal_offered());
		assert!(!Snapshot { remove_refused: true, ..IsOk.clone() }.removal_offered());
		assert!(!Snapshot { toasts: vec![], ..IsOk.clone() }.removal_offered());
		assert!(!Snapshot { access: Access::Denied, ..IsOk }.removal_offered());

	}

	#[test]
	fn a_notification_without_a_time_has_no_age() {

		assert_eq!(age_of(0, 1_000, 100, || panic!("not asked for an unknown time")), None);
		assert_eq!(age_of(-5, 1_000, 100, || panic!("not asked")), None);
		assert_eq!(age_of(940, 1_000, 100, || 100), Some(Ago::Minutes(1)));

	}

	#[test]
	fn a_poll_that_failed_is_not_an_empty_list() {

		let List = Snapshot { access: Access::Granted, toasts: vec![toast(5, "x", "X", 10), toast(6, "y", "Y", 20)], remove_refused: false };
		let (mut w, mut Last) = (RemoveWatch::default(), None);
		assert_eq!(take_turn(Some(List.clone()), &mut w, false, true, &mut Last).map(|S| S.toasts.len()), Some(2));
		assert_eq!(take_turn(Some(List.clone()), &mut w, false, true, &mut Last), None, "the same list tells nobody");
		w.asked([5]);
		for _ in 0..3 {
			assert_eq!(take_turn(None, &mut w, false, true, &mut Last), None, "a failed read tells nobody (the panel keeps its list)");
		}
		assert_eq!(Last.as_ref().map(|S| S.toasts.len()), Some(2), "the last good reading is kept");
		assert!(take_turn(Some(List.clone()), &mut w, false, true, &mut Last).is_none());
		let Told = take_turn(Some(List.clone()), &mut w, false, true, &mut Last).map(|S| S.remove_refused);
		assert_eq!(Told, Some(true), "listed after two real looks: the x is withdrawn");
		let (mut w, mut Last) = (RemoveWatch::default(), None);
		assert_eq!(take_turn(Some(List), &mut w, false, false, &mut Last).map(|S| S.remove_refused), Some(true));

	}

	#[test]
	fn windows_ticks_become_unix_seconds() {

		assert_eq!(unix_from_ticks(116_444_736_000_000_000), 0);
		assert_eq!(unix_from_ticks(116_444_736_000_000_000 + 10_000_000 * 86_400), 86_400);
		assert_eq!(unix_from_ticks(116_444_736_000_000_000 - 10_000_000), -1);

	}

	#[test]
	fn read_worker_count_scales_and_caps() {

		for N in [0, 1, 15] {
			assert_eq!(read_worker_count(N), 1, "small list ({N}) stays sequential");
		}
		assert_eq!(read_worker_count(16), 2);
		assert_eq!(read_worker_count(64), 8);
		assert_eq!(read_worker_count(103), 8);
		assert_eq!(read_worker_count(500), 8);

	}

	#[test]
	fn already_gone_notifications_do_not_hide_remove_buttons() {

		assert!(!batch_refused(0, 0, 0));
		assert!(!batch_refused(1, 0, 0));
		assert!(!batch_refused(3, 1, 2));
		assert!(batch_refused(2, 0, 1));
		assert_eq!(HR_NOT_FOUND as u32, 0x80070490);

	}

	#[test]
	fn remove_burst_debounces_and_caps_at_max_wait() {

		let Base = Instant::now();
		assert_eq!(remove_burst_due(None), None);
		assert_eq!(remove_burst_due(Some((Base, Base))), Some(Base + REMOVE_SETTLE));
		let Second = Base + Duration::from_millis(150);
		assert_eq!(remove_burst_due(Some((Base, Second))), Some(Second + REMOVE_SETTLE));
		let Late = Base + Duration::from_millis(600);
		assert_eq!(remove_burst_due(Some((Base, Late))), Some(Base + REMOVE_MAX_WAIT));

	}

	#[test]
	fn the_local_day_of_now_is_the_calendar_day_of_the_local_clock() {

		let Now = now_unix();
		assert!(Now > 1_700_000_000, "{Now}");
		let T = local_clock(Now).expect("local time");
		let Cal = crate::dock::calendar::today();
		let D = local_day(Now) - Cal.days();
		assert!(D.abs() <= 1, "{T:?} {Cal:?}");
		let Back = local_day(Now) - local_day(Now - 86_400);
		assert!((1..=2).contains(&Back), "{Back}");

	}
}
