use crate::settings::Settings;

const DAY_MS: i64 = 24 * 3600 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tip {
	FileManager,
	CatchExplorer,
	Archives,
	Admin,
	Dock,
	Background,
}

impl Tip {
	pub const ALL: [Tip; 6] = [Tip::FileManager, Tip::CatchExplorer, Tip::Archives, Tip::Admin, Tip::Dock, Tip::Background];

	pub fn key(self) -> &'static str {
		match self {
			Tip::FileManager => "file-manager",
			Tip::CatchExplorer => "catch-explorer",
			Tip::Archives => "archives",
			Tip::Admin => "admin",
			Tip::Dock => "dock",
			Tip::Background => "background",
		}
	}

	pub fn from_key(K: &str) -> Option<Tip> {
		Tip::ALL.into_iter().find(|T| T.key() == K)
	}
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
	pub now_ms: i64,
	pub file_manager: bool,
	pub admin: bool,
	pub busy: bool,
	pub other_strip: bool,
}

fn settled(T: Tip, S: &Settings, F: &Facts) -> bool {
	S.tips_done.iter().any(|D| D == T.key())
		|| match T {
			Tip::FileManager => F.file_manager,
			Tip::CatchExplorer => S.catch_explorer_windows,
			Tip::Archives => S.quick_setup_clicked.iter().any(|K| K == "archives"),
			Tip::Admin => F.admin,
			Tip::Dock => S.dock_enabled,
			Tip::Background => S.run_in_background,
		}
}

pub fn due(S: &Settings, F: &Facts) -> Option<Tip> {

	if S.tips_off || F.busy || F.other_strip || S.first_start_ms == 0 {
		return None;
	}
	if S.tip_answered_ms > 0 && F.now_ms - S.tip_answered_ms < DAY_MS {
		return None;
	}
	if let Some(T) = S.tips_waiting.iter().filter_map(|K| Tip::from_key(K)).find(|&T| !settled(T, S, F)) {
		return Some(T);
	}
	if S.starts >= 2 && !settled(Tip::Background, S, F) {
		return Some(Tip::Background);
	}
	if !S.quick_setup_closed {
		return None;
	}
	let Days = (F.now_ms - S.first_start_ms) / DAY_MS;
	let After = |T: Tip, D: i64| (Days >= D && !settled(T, S, F)).then_some(T);
	if F.file_manager {
		After(Tip::CatchExplorer, 2)
	} else {
		After(Tip::FileManager, 2)
	}
	.or_else(|| if S.starts >= 10 { After(Tip::Dock, 3) } else { None })

}

fn same_day(A: i64, B: i64) -> bool {

	let Day = |Ms| chrono::DateTime::from_timestamp_millis(Ms).map(|D| D.with_timezone(&chrono::Local).date_naive());
	A > 0 && Day(A) == Day(B)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Invitation {
	Discord,
	Review,
}

#[derive(Clone, Copy)]
enum InvitationAnswer {
	Open,
	Later,
	Never,
}

fn invitation_due(S: &Settings, F: &Facts) -> Option<Invitation> {

	if S.tips_off || F.busy || F.other_strip || same_day(S.strip_answered_ms, F.now_ms) {
		return None;
	}
	let Age = F.now_ms.saturating_sub(S.first_start_ms);
	if S.first_start_ms <= 0 || S.starts < 5 || Age < 5 * DAY_MS {
		return None;
	}
	let Ready = |Shown, Answered, Next| {
		Shown == 0 || (Next > 0 && F.now_ms >= Next) || (Answered < Shown && same_day(Shown, F.now_ms))
	};
	if Ready(S.discord_shown_ms, S.discord_answered_ms, S.discord_next_ms)
		&& !same_day(S.review_shown_ms.max(S.review_answered_ms), F.now_ms)
	{
		return Some(Invitation::Discord);
	}
	let discord = S.discord_shown_ms.max(S.discord_answered_ms);
	if Age >= 14 * DAY_MS && discord > 0 && F.now_ms.saturating_sub(discord) >= 7 * DAY_MS
		&& Ready(S.review_shown_ms, S.review_answered_ms, S.review_next_ms)
	{
		return Some(Invitation::Review);
	}
	None

}

impl Invitation {
	fn shown(self, S: &mut Settings, NowMs: i64) {

		let (Shown, Next) = match self {
			Self::Discord => (&mut S.discord_shown_ms, &mut S.discord_next_ms),
			Self::Review => (&mut S.review_shown_ms, &mut S.review_next_ms),
		};
		*Next = if *Shown == 0 {
			let Tomorrow = chrono::DateTime::from_timestamp_millis(NowMs)
				.and_then(|D| D.with_timezone(&chrono::Local).date_naive().succ_opt())
				.and_then(|D| D.and_hms_opt(0, 0, 0))
				.and_then(|D| D.and_local_timezone(chrono::Local).earliest());
			Tomorrow.map_or(NowMs.saturating_add(DAY_MS), |D| D.timestamp_millis()).saturating_add(30 * DAY_MS)
		} else {
			0
		};
		*Shown = NowMs;

	}

	fn answered(self, S: &mut Settings, Answer: InvitationAnswer, NowMs: i64) {

		let (Shown, answered, Next) = match self {
			Self::Discord => (S.discord_shown_ms, &mut S.discord_answered_ms, &mut S.discord_next_ms),
			Self::Review => (S.review_shown_ms, &mut S.review_answered_ms, &mut S.review_next_ms),
		};
		*answered = NowMs.max(Shown);
		*Next = if matches!(Answer, InvitationAnswer::Later) && *Next > 0 {
			answered.saturating_add(30 * DAY_MS)
		} else {
			0
		};

	}

	fn url(self, Packaged: bool) -> &'static str {

		use crate::settings_view::{DISCORD_URL, SOURCEFORGE_REVIEW_URL, STORE_REVIEW_URL};
		match self {
			Self::Discord => DISCORD_URL,
			Self::Review if Packaged => STORE_REVIEW_URL,
			Self::Review => SOURCEFORGE_REVIEW_URL,
		}

	}
}

pub(crate) fn star_answered(S: &mut Settings) {

	if crate::installer::star_due(S) {
		S.strip_answered_ms = chrono::Utc::now().timestamp_millis();
	}
	S.star_asked = true;

}

pub fn note_wanted(T: Tip, S: &mut Settings) {
	if !S.tips_done.iter().any(|D| D == T.key()) && !S.tips_waiting.iter().any(|W| W == T.key()) {
		S.tips_waiting.push(T.key().to_string());
	}
}

pub fn answered(T: Tip, S: &mut Settings, NowMs: i64) {

	S.tips_waiting.retain(|W| W != T.key());
	if !S.tips_done.iter().any(|D| D == T.key()) {
		S.tips_done.push(T.key().to_string());
	}
	S.tip_answered_ms = NowMs;

}

#[cfg(test)]
mod tests {
	use super::{DAY_MS, Facts, Tip, answered, due, note_wanted};
	use super::{Invitation, Invitation::{Discord, Review}, InvitationAnswer, invitation_due};
	use crate::settings::Settings;

	#[test]
	fn background_off_is_suggested_first_from_the_second_start() {

		let mut S = used_for(0, 1);
		S.run_in_background = false;
		assert_eq!(due(&S, &at(1_800_000_000_000i64)), None, "not on the very first start");
		S.starts = 2;
		assert_eq!(due(&S, &at(1_800_000_000_000i64)), Some(Tip::Background));
		S.run_in_background = true;
		assert_eq!(due(&S, &at(1_800_000_000_000i64)), None, "on already: nothing to suggest");
		S.run_in_background = false;
		answered(Tip::Background, &mut S, 1_800_000_000_000i64);
		assert_ne!(due(&S, &at(1_800_000_000_000i64 + 2 * DAY_MS)), Some(Tip::Background), "answered once, never again");

	}

	fn used_for(Days: i64, Starts: u32) -> Settings {
		Settings { first_start_ms: 1_800_000_000_000i64 - Days * DAY_MS, starts: Starts, quick_setup_closed: true, ..Default::default() }
	}

	fn at(NowMs: i64) -> Facts {
		Facts { now_ms: NowMs, ..Default::default() }
	}

	#[test]
	fn discord_waits_five_days_and_five_starts_with_or_without_quick_setup() {

		let mut S = used_for(5, 5);
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64 - 1)), None);
		assert_eq!(invitation_due(&used_for(20, 4), &at(1_800_000_000_000i64)), None);
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64)), Some(Discord));
		S.quick_setup_closed = false;
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64)), Some(Discord));
		S.first_start_ms = 0;
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64)), None);

	}

	#[test]
	fn discord_waits_out_a_copy_and_the_day_of_a_star_strip() {

		use chrono::TimeZone;
		let Noon = chrono::Local.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap().timestamp_millis();
		let mut S = Settings { first_start_ms: Noon - 20 * DAY_MS, starts: 50, ..Default::default() };
		assert_eq!(invitation_due(&S, &Facts { busy: true, ..at(Noon) }), None);
		assert_eq!(invitation_due(&S, &Facts { other_strip: true, ..at(Noon) }), None);
		S.strip_answered_ms = Noon;
		assert_eq!(invitation_due(&S, &at(Noon + DAY_MS / 3)), None);
		assert_eq!(invitation_due(&S, &at(Noon + DAY_MS)), Some(Discord));
		S.tips_off = true;
		assert_eq!(invitation_due(&S, &at(Noon + DAY_MS)), None);

	}

	#[test]
	fn review_waits_two_weeks_and_a_week_from_discords_answer_or_showing() {

		let mut S = used_for(14, 5);
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64)), Some(Discord), "the first Home visit");
		let Shown = 1_800_000_000_000i64 - 7 * DAY_MS;
		Discord.shown(&mut S, Shown);
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64 - 1)), None);
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64)), Some(Review), "Discord went unanswered");
		S.first_start_ms += 1;
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64)), None, "not quite two weeks");
		S.first_start_ms -= 1;
		Discord.answered(&mut S, InvitationAnswer::Never, Shown + 100);
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64 + 99)), None);
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64 + 100)), Some(Review));

	}

	#[test]
	fn review_waits_out_a_copy_and_the_day_of_a_star_strip() {

		let mut S = used_for(20, 50);
		Discord.shown(&mut S, 1_800_000_000_000i64 - 10 * DAY_MS);
		assert_eq!(invitation_due(&S, &Facts { busy: true, ..at(1_800_000_000_000i64) }), None);
		assert_eq!(invitation_due(&S, &Facts { other_strip: true, ..at(1_800_000_000_000i64) }), None);
		S.strip_answered_ms = 1_800_000_000_000i64;
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64)), None);
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64 + 2 * DAY_MS)), Some(Review));
		S.quick_setup_closed = false;
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64 + 2 * DAY_MS)), Some(Review));
		S.tips_off = true;
		assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64 + 2 * DAY_MS)), None);

	}

	#[test]
	fn the_first_invitation_on_home_keeps_the_day_even_after_an_answer() {

		use chrono::TimeZone;
		let Noon = chrono::Local.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap().timestamp_millis();
		let mut S = Settings { first_start_ms: Noon - 40 * DAY_MS, starts: 5, ..Default::default() };
		Discord.shown(&mut S, Noon - 30 * DAY_MS);
		Discord.answered(&mut S, InvitationAnswer::Later, Noon - 30 * DAY_MS);
		assert_eq!(invitation_due(&S, &at(Noon - 1)), Some(Review));
		let mut Morning = S.clone();
		Review.shown(&mut Morning, Noon - 1);
		assert_eq!(invitation_due(&Morning, &at(Noon)), Some(Review), "Discord became due at noon");
		Review.answered(&mut Morning, InvitationAnswer::Open, Noon);
		assert_eq!(invitation_due(&Morning, &at(Noon + 1)), None);
		assert_eq!(invitation_due(&Morning, &at(Noon + DAY_MS)), Some(Discord));

		assert_eq!(invitation_due(&S, &at(Noon)), Some(Discord), "both were waiting");
		Discord.shown(&mut S, Noon);
		Discord.answered(&mut S, InvitationAnswer::Later, Noon);
		assert_eq!(invitation_due(&S, &at(Noon + 1)), None);
		assert_eq!(invitation_due(&S, &at(Noon + 7 * DAY_MS)), Some(Review));

	}

	fn ready_for(Card: Invitation, Now: i64) -> Settings {

		let mut S = Settings { first_start_ms: Now - 20 * DAY_MS, starts: 5, ..Default::default() };
		if Card == Review {
			Discord.shown(&mut S, Now - 10 * DAY_MS);
			Discord.answered(&mut S, InvitationAnswer::Never, Now - 10 * DAY_MS);
		}
		assert_eq!(invitation_due(&S, &at(Now)), Some(Card));
		S

	}

	#[test]
	fn opening_or_declining_either_invitation_ends_it() {
		for Card in [Discord, Review] {
			for Answer in [InvitationAnswer::Open, InvitationAnswer::Never] {
				let mut S = ready_for(Card, 1_800_000_000_000i64);
				Card.shown(&mut S, 1_800_000_000_000i64);
				assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64 + 1)), Some(Card), "a redraw");
				Card.answered(&mut S, Answer, 1_800_000_000_000i64 + 1);
				assert_eq!(invitation_due(&S, &at(1_800_000_000_000i64 + 1)), None);
				assert_ne!(invitation_due(&S, &at(1_800_000_000_000i64 + 60 * DAY_MS)), Some(Card));
			}
		}
	}

	#[test]
	fn later_allows_one_more_showing_a_month_after_the_answer() {
		for Card in [Discord, Review] {
			let mut S = ready_for(Card, 1_800_000_000_000i64);
			Card.shown(&mut S, 1_800_000_000_000i64);
			Card.answered(&mut S, InvitationAnswer::Later, 1_800_000_000_000i64 + 100);
			let Again = 1_800_000_000_000i64 + 100 + 30 * DAY_MS;
			assert_ne!(invitation_due(&S, &at(Again - 1)), Some(Card));
			assert_eq!(invitation_due(&S, &at(Again)), Some(Card));
			Card.shown(&mut S, Again);
			assert_eq!(invitation_due(&S, &at(Again)), Some(Card));
			assert_ne!(invitation_due(&S, &at(Again + 31 * DAY_MS)), Some(Card), "the reminder was seen");
			Card.answered(&mut S, InvitationAnswer::Later, Again + 1);
			assert_ne!(invitation_due(&S, &at(Again + 31 * DAY_MS)), Some(Card));
		}
	}

	#[test]
	fn ignoring_an_invitation_gets_one_more_day_after_a_month() {

		use chrono::TimeZone;
		let Midnight = chrono::Local.with_ymd_and_hms(2026, 12, 16, 0, 0, 0).unwrap().timestamp_millis();
		for Card in [Discord, Review] {
			let mut S = ready_for(Card, Midnight - DAY_MS / 2);
			Card.shown(&mut S, Midnight - DAY_MS / 2);
			assert_eq!(invitation_due(&S, &at(Midnight - 1)), Some(Card), "back on Home that evening");
			assert_eq!(invitation_due(&S, &at(Midnight)), None);
			let Again = Midnight + 30 * DAY_MS;
			assert_ne!(invitation_due(&S, &at(Again - 1)), Some(Card));
			assert_eq!(invitation_due(&S, &at(Again)), Some(Card));
			Card.shown(&mut S, Again);
			assert_eq!(invitation_due(&S, &at(Again + 1)), Some(Card));
			assert_ne!(invitation_due(&S, &at(Again + 60 * DAY_MS)), Some(Card), "no third day");
		}

	}

	#[test]
	fn nothing_on_the_first_days_and_the_file_manager_first() {

		assert_eq!(due(&used_for(0, 3), &at(1_800_000_000_000i64)), None, "a new install has Quick setup, no tip");
		assert_eq!(due(&used_for(2, 5), &at(1_800_000_000_000i64)), Some(Tip::FileManager));
		let F = Facts { file_manager: true, ..at(1_800_000_000_000i64) };
		assert_eq!(due(&used_for(2, 5), &F), Some(Tip::CatchExplorer), "folders open here: the Explorer windows next");
		let mut S = used_for(3, 12);
		S.catch_explorer_windows = true;
		assert_eq!(due(&S, &F), Some(Tip::Dock));
		S.dock_enabled = true;
		assert_eq!(due(&S, &F), None, "everything is on");

	}

	#[test]
	fn a_tip_comes_once_and_the_next_waits_a_day() {

		let mut S = used_for(5, 20);
		assert_eq!(due(&S, &at(1_800_000_000_000i64)), Some(Tip::FileManager));
		answered(Tip::FileManager, &mut S, 1_800_000_000_000i64);
		assert_eq!(due(&S, &at(1_800_000_000_000i64 + DAY_MS / 2)), None, "one a day");
		assert_eq!(due(&S, &at(1_800_000_000_000i64 + DAY_MS)), Some(Tip::Dock), "the file manager is not offered again");

	}

	#[test]
	fn a_tip_asked_for_on_screen_comes_first_but_never_beside_another_strip_or_a_copy() {

		let mut S = used_for(5, 20);
		note_wanted(Tip::Archives, &mut S);
		note_wanted(Tip::Archives, &mut S);
		assert_eq!(S.tips_waiting.len(), 1, "waits once");
		assert_eq!(due(&S, &at(1_800_000_000_000i64)), Some(Tip::Archives));
		assert_eq!(due(&S, &Facts { busy: true, ..at(1_800_000_000_000i64) }), None, "not while a copy runs");
		assert_eq!(due(&S, &Facts { other_strip: true, ..at(1_800_000_000_000i64) }), None, "not beside the star strip");
		answered(Tip::Archives, &mut S, 1_800_000_000_000i64);
		note_wanted(Tip::Archives, &mut S);
		assert!(S.tips_waiting.is_empty(), "an answered tip is not asked for again");

	}

	#[test]
	fn quick_setup_open_keeps_the_dated_tips_away_and_the_switch_keeps_all_away() {

		let mut S = used_for(5, 20);
		S.quick_setup_closed = false;
		assert_eq!(due(&S, &at(1_800_000_000_000i64)), None, "Home shows them already");
		note_wanted(Tip::Admin, &mut S);
		assert_eq!(due(&S, &at(1_800_000_000_000i64)), Some(Tip::Admin), "one asked for on screen still comes");
		S.tips_off = true;
		assert_eq!(due(&S, &at(1_800_000_000_000i64)), None);

	}
}

use std::sync::atomic::Ordering::Relaxed;

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::settings::{self, BackdropPref};
use crate::t;
use crate::theme::{self, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
	FileManager,
	CatchExplorer,
	Dock,
	Glass,
	Archives,
	Dialogs,
	Background,
	StartWithWindows,
	Admin,
}

const ITEMS: [Item; 9] = [
	Item::FileManager,
	Item::CatchExplorer,
	Item::Dock,
	Item::Glass,
	Item::Archives,
	Item::Dialogs,
	Item::Background,
	Item::StartWithWindows,
	Item::Admin,
];

struct Now {
	file_manager: bool,
	dialogs: bool,
	has_dialog_dll: bool,
	start_with_windows: bool,
	admin: bool,
}

static SLOW: std::sync::Mutex<Option<(std::time::Instant, bool, bool)>> = std::sync::Mutex::new(None);
static SLOW_READING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn slow_facts() -> (bool, bool) {

	let Last = *SLOW.lock().unwrap_or_else(|E| E.into_inner());
	let Stale = Last.is_none_or(|(At, _, _)| At.elapsed() > std::time::Duration::from_secs(3));
	if Stale && !SLOW_READING.swap(true, Relaxed) {
		std::thread::spawn(|| {
			read_slow_facts();
			SLOW_READING.store(false, Relaxed);
		});
	}
	Last.map_or((false, false), |(_, Dll, Start)| (Dll, Start))

}

fn read_slow_facts() {

	let Dll = std::env::current_exe().is_ok_and(|E| E.with_file_name(fw_win::dialog_reg::DLL_NAME).exists());
	let Start = fw_win::dialogs::starts_with_windows();
	*SLOW.lock().unwrap_or_else(|E| E.into_inner()) = Some((std::time::Instant::now(), Dll, Start));

}

fn now() -> Now {

	let (HasDialogDll, StartWithWindows) = slow_facts();
	Now {
		file_manager: crate::DEFAULT_FM.load(Relaxed),
		dialogs: crate::FILE_DIALOGS.load(Relaxed),
		has_dialog_dll: HasDialogDll,
		start_with_windows: StartWithWindows,
		admin: crate::admin_helper::ON.load(Relaxed),
	}

}

impl Item {
	fn texts(self) -> (L, &'static str, &'static str) {
		match self {
			Item::FileManager => (
				L::AppWindow,
				t!("Klasörler foldwick'te açılsın"),
				t!("Win+E, masaüstündeki klasörler ve diğer programların \"Klasörde göster\" komutu"),
			),
			Item::CatchExplorer => (
				L::ExternalLink,
				t!("Explorer pencerelerini yakala"),
				t!("Explorer'da açılan bir klasör, onu kim açmış olursa olsun foldwick'te açılır"),
			),
			Item::Dock => (L::PanelBottom, t!("Dock"), t!("Görev çubuğu yerine Başlat, uygulamalar, tepsi ve saat; tek anahtarla kapanır")),
			Item::Glass => (L::Sparkles, "HyperGlass", t!("Pencerelerin arkası cam gibi buzlu görünür")),
			Item::Archives => (
				L::FileArchive,
				t!("Arşivler foldwick'te açılsın"),
				t!("Zip, 7z, rar çift tıklayınca açılır; Windows'un sayfasında foldwick'i seçin"),
			),
			Item::Dialogs => (L::FolderOpen, t!("Aç / Kaydet pencereleri"), t!("Diğer programların dosya açma ve kaydetme pencereleri foldwick ile açılır")),
			Item::Background => (L::Zap, t!("Arka planda çalış"), t!("Pencere kapanınca da hazır bekler; klasörler birkaç kat hızlı açılır")),
			Item::StartWithWindows => (L::Power, t!("Windows ile başlat"), t!("Oturum açılınca arka planda başlar")),
			Item::Admin => (
				L::ShieldCheck,
				t!("Yönetici izni gereken özellikler"),
				t!("Windows bir kez izin sorar; sonra örneğin sabit diskte Disk kullanımı çok daha hızlı çıkar"),
			),
		}
	}

	fn offered(self, N: &Now) -> bool {

		if cfg!(target_os = "linux") && self != Item::Background {
			return false;
		}
		match self {
			Item::Dialogs => N.has_dialog_dll || N.dialogs,
			Item::Admin => crate::admin_helper::OFFERED || N.admin,
			_ => true,
		}

	}

	fn is_on(self, S: &Settings, N: &Now) -> bool {
		match self {
			Item::FileManager => N.file_manager,
			Item::CatchExplorer => S.catch_explorer_windows,
			Item::Dock => S.dock_enabled,
			Item::Glass => S.backdrop == BackdropPref::Glass,
			Item::Archives => S.quick_setup_clicked.iter().any(|K| K == "archives"),
			Item::Dialogs => N.dialogs,
			Item::Background => S.run_in_background,
			Item::StartWithWindows => N.start_with_windows,
			Item::Admin => N.admin,
		}
	}
}

fn in_background(Cx: &mut App, Job: impl FnOnce() + Send + 'static) {
	Cx.spawn(async move |Cx| {
		Cx.background_executor()
			.spawn(async move {
				Job();
				read_slow_facts();
			})
			.await;
		let _ = Cx.update(|Cx| Cx.refresh_windows());
	})
	.detach();
}

fn open_default_apps() {

	let Page = format!("ms-settings:defaultapps?registeredAppUser={}", fw_win::default_fm::APP_NAME);
	if let Err(E) = fw_win::shell::open(std::path::Path::new(&Page)) {
		log::warn!("default apps page: {E:#}");
	}

}

fn turn(Item: Item, On: bool, Cx: &mut App) {
	match Item {
		Item::FileManager => {
			let Done = crate::settings_risky::default_fm(if On { crate::settings_risky::Fm::On } else { crate::settings_risky::Fm::Off });
			in_background(Cx, move || {
				let _ = Done.recv();
			});
		}
		Item::CatchExplorer => settings::update(Cx, |S| S.catch_explorer_windows = On),
		Item::Dock => settings::update(Cx, |S| S.dock_enabled = On),
		Item::Glass => settings::update(Cx, |S| {
			S.backdrop = if On {
				BackdropPref::Glass
			} else if settings::materials_available() {
				BackdropPref::Mica
			} else {
				BackdropPref::Solid
			}
		}),
		Item::Archives => {
			std::thread::spawn(open_default_apps);
			settings::update(Cx, |S| {
				if !S.quick_setup_clicked.iter().any(|K| K == "archives") {
					S.quick_setup_clicked.push("archives".into());
				}
			});
		}
		Item::Dialogs => in_background(Cx, move || {
			let Classes = fw_win::dialog_reg::CLASSES;
			let R = crate::set_file_dialogs(On);
			if let Err(E) = R {
				log::warn!("file dialogs: {E:#}");
			}
			crate::FILE_DIALOGS.store(fw_win::dialog_reg::is_enabled(Classes), Relaxed);
		}),
		Item::Background => settings::update(Cx, |S| S.run_in_background = On),
		Item::StartWithWindows => in_background(Cx, move || {
			if let Ok(Exe) = std::env::current_exe().map(|E| fw_win::package::launch_path(&E)) {
				if let Err(E) = fw_win::dialogs::set_start_with_windows(&Exe, On) {
					log::warn!("start with Windows: {E}");
				}
			}
		}),
		Item::Admin => {
			if !crate::admin_helper::busy() {
				crate::admin_helper::toggle(On, Cx);
			}
		}
	}
}

fn turn_asked(Item: Item, On: bool, Window: &mut Window, Cx: &mut App) {

	let WasOn = crate::DEFAULT_FM.load(Relaxed);
	turn(Item, On, Cx);
	if Item == Item::FileManager && On && !WasOn {
		crate::settings_risky::ask_default_fm(false, Window, Cx);
	}

}

#[cfg(windows)]
pub(crate) fn open_folders_in_foldwick(Dialogs: bool, Window: &mut Window, Cx: &mut App) {

	turn_asked(Item::FileManager, true, Window, Cx);
	turn(Item::CatchExplorer, true, Cx);
	if Dialogs {
		turn(Item::Dialogs, true, Cx);
	}

}

pub fn quick_setup_shown(Cx: &App) -> bool {

	let S = Cx.global::<Settings>();
	!S.quick_setup_closed && !shown_items(S, &now()).is_empty()

}

fn shown_items(S: &Settings, N: &Now) -> Vec<Item> {
	ITEMS.into_iter().filter(|I| I.offered(N) && !(*I == Item::Background && S.run_in_background)).collect()
}

fn home_card(P: &Palette) -> Div {
	v_flex()
		.p_4()
		.gap_2()
		.rounded(theme::RADIUS)
		.bg(P.tile_bg)
		.border_1()
		.border_color(P.border)
}

pub(crate) fn invitation(P: &Palette, NowMs: i64, Cx: &mut App) -> Option<AnyElement> {

	use crate::settings_view::button;
	let S = Cx.global::<Settings>();
	let Facts = Facts {
		now_ms: NowMs,
		busy: Cx.global::<crate::status_center::OpsGlobal>().0.read(Cx).running() > 0,
		other_strip: crate::installer::star_due(S),
		..Default::default()
	};
	let Card = invitation_due(S, &Facts).filter(|C| !C.url(fw_win::package::is_packaged()).is_empty())?;
	let Packaged = fw_win::package::is_packaged();
	let (Shown, icon, Title, Line, Action) = match Card {
		Invitation::Discord => (
			S.discord_shown_ms,
			L::Users,
			t!("foldwick Discord sunucusu"),
			t!("Sorularını sor, fikirlerini paylaş ve yeni özellikleri ilk deneyenlerden ol."),
			t!("Discord'a katıl"),
		),
		Invitation::Review => (
			S.review_shown_ms,
			L::Star,
			if Packaged { t!("foldwick'i Microsoft Store'da değerlendir") } else { t!("foldwick'i SourceForge'da değerlendir") },
			t!("Deneyimini paylaşarak başkalarının da foldwick'i keşfetmesine yardımcı olabilirsin."),
			t!("Değerlendir"),
		),
	};
	if !same_day(Shown, NowMs) {
		Cx.update_global::<Settings, _>(|S, _| Card.shown(S, NowMs));
		let Snapshot = Cx.global::<Settings>().clone();
		std::thread::spawn(move || Snapshot.save());
	}
	let Answer = move |Choice: InvitationAnswer, Cx: &mut App| {
		let Now = chrono::Utc::now().timestamp_millis();
		settings::update(Cx, |S| Card.answered(S, Choice, Now));
		if matches!(Choice, InvitationAnswer::Open) {
			crate::settings_view::open_url(Card.url(Packaged));
		}
	};
	Some(home_card(P)
		.child(
			h_flex()
				.gap_2()
				.items_center()
				.child(Icon::new(icon).size(px(16.)).text_color(P.accent))
				.child(div().flex_1().min_w_0().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(P.text).child(Title))
				.child(
					div()
						.id(("invitation-close", Card as usize))
						.p_1()
						.rounded(theme::RADIUS_SM)
						.cursor_pointer()
						.hover(|St| St.bg(P.hover))
						.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Sonra"), Cx))
						.child(Icon::new(L::X).size(px(14.)).text_color(P.text_secondary))
						.on_click(move |_, _, Cx| Answer(InvitationAnswer::Later, Cx)),
				),
		)
		.child(div().text_xs().text_color(P.text_secondary).child(Line))
		.child(
			h_flex()
				.gap_2()
				.flex_wrap()
				.child(button(("invitation-open", Card as usize), P, Action, move |_, Cx| Answer(InvitationAnswer::Open, Cx)))
				.child(button(("invitation-later", Card as usize), P, t!("Sonra"), move |_, Cx| Answer(InvitationAnswer::Later, Cx)))
				.child(button(("invitation-never", Card as usize), P, t!("Bir daha gösterme"), move |_, Cx| Answer(InvitationAnswer::Never, Cx))),
		)
		.into_any_element())

}

pub fn quick_setup(P: &Palette, Width: f32, Cx: &App) -> AnyElement {

	let S = Cx.global::<Settings>();
	let N = now();
	let Items = shown_items(S, &N);
	let Done = Items.iter().filter(|I| I.is_on(S, &N)).count();
	let Cols = if Width >= (if crate::i18n::active().is_rtl() { 1200. } else { 900. }) { 2 } else { 1 };
	let mut Grid = div().grid().grid_cols(Cols).gap_x_4().gap_y_1();
	for Item in Items.iter().copied() {
		let (icon, Title, Line) = Item.texts();
		let On = Item.is_on(S, &N);
		let Control = if Item == Item::Archives {
			crate::settings_view::button("qs-archives", P, t!("Seç"), |_, Cx| turn(Item::Archives, true, Cx))
		} else {
			crate::settings_view::switch(("qs", Item as usize), P, On, move |Window, Cx| {
				turn_asked(Item, !On, Window, Cx);
				Window.refresh();
			})
		};
		Grid = Grid.child(
			h_flex()
				.gap_3()
				.py_1p5()
				.items_center()
				.min_w_0()
				.child(Icon::new(icon).size(icon::MD).text_color(if On { P.accent } else { P.text_secondary }))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.child(div().text_sm().text_color(P.text).when(crate::i18n::active().is_rtl(), |D| D.flex()).child(Title))
						.child(div().text_xs().text_color(P.text_tertiary).when(crate::i18n::active().is_rtl(), |D| D.flex()).child(Line)),
				)
				.child(Control),
		);
	}
	home_card(P)
		.child(
			h_flex()
				.gap_2()
				.items_center()
				.child(Icon::new(L::Wand).size(icon::MD).text_color(P.accent))
				.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(P.text).child(t!("Hızlı kurulum")))
				.child(div().text_xs().text_color(P.text_tertiary).child(format!("{Done} / {}", Items.len())))
				.child(div().flex_1())
				.child(
					div()
						.id("qs-close")
						.p_1()
						.rounded(theme::RADIUS_SM)
						.cursor_pointer()
						.hover(|St| St.bg(P.hover))
						.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Kapat; Ayarlar › Yardım ve ipuçları'ndan yeniden açılır"), Cx))
						.child(Icon::new(L::X).size(icon::SM).text_color(P.text_secondary))
						.on_click(|_, _, Cx| settings::update(Cx, |S| S.quick_setup_closed = true)),
				),
		)
		.child(div().when(crate::i18n::active().is_rtl(), |D| D.flex()).text_xs().text_color(P.text_secondary).child(t!(
			"foldwick'ten en iyi şekilde yararlanmak için önerilenler. Hiçbiri siz açmadan açılmaz; hepsi Ayarlar'dan geri alınır."
		)))
		.child(Grid)
		.into_any_element()

}

impl Tip {
	fn texts(self) -> (L, &'static str, &'static str) {
		match self {
			Tip::FileManager => (L::AppWindow, t!("Win+E ve masaüstündeki klasörler hâlâ Explorer'ı açıyor. foldwick'te açılsınlar mı?"), t!("Aç")),
			Tip::CatchExplorer => (
				L::ExternalLink,
				t!("Bazı programlar Explorer'ı kendileri açıyor. O pencereler de foldwick'te açılsın mı?"),
				t!("Aç"),
			),
			Tip::Archives => (
				L::FileArchive,
				t!("Arşivler çift tıklayınca da foldwick'te açılabilir: Windows'un sayfasında foldwick'i seçin."),
				t!("Seç"),
			),
			Tip::Admin => (
				L::ShieldCheck,
				t!("Bu sabit diskte Disk kullanımı çok daha hızlı çıkabilir. Yönetici izni gereken özellikleri açarsanız Windows bir kez sorar."),
				t!("Aç"),
			),
			Tip::Dock => (L::PanelBottom, t!("foldwick Dock'unu denemek ister misiniz? Görev çubuğunun yerine geçer, tek anahtarla kapanır."), t!("Dene")),
			Tip::Background => (
				L::Zap,
				t!("Arka planda çalışma kapalı, bu yüzden foldwick her pencerede sıfırdan başlıyor. Açarsanız klasörler birkaç kat hızlı açılır."),
				t!("Aç"),
			),
		}
	}

	fn take(self, Window: &mut Window, Cx: &mut App) {
		match self {
			Tip::FileManager => turn_asked(Item::FileManager, true, Window, Cx),
			Tip::CatchExplorer => turn(Item::CatchExplorer, true, Cx),
			Tip::Archives => turn(Item::Archives, true, Cx),
			Tip::Admin => turn(Item::Admin, true, Cx),
			Tip::Dock => turn(Item::Dock, true, Cx),
			Tip::Background => turn(Item::Background, true, Cx),
		}
	}
}

pub fn wanted(T: Tip, Cx: &mut App) {

	let S = Cx.global::<Settings>();
	if S.tips_off || S.tips_done.iter().any(|D| D == T.key()) || S.tips_waiting.iter().any(|W| W == T.key()) {
		return;
	}
	settings::update(Cx, |S| note_wanted(T, S));

}

pub fn strip(P: &Palette, Busy: bool, Cx: &mut App) -> Option<AnyElement> {

	let P = *P;
	if crate::admin_helper::WOULD_HELP.swap(false, Relaxed) {
		Cx.defer(|Cx| wanted(Tip::Admin, Cx));
	}
	let S = Cx.global::<Settings>();
	let Facts = Facts {
		now_ms: chrono::Utc::now().timestamp_millis(),
		file_manager: crate::DEFAULT_FM.load(Relaxed),
		admin: crate::admin_helper::ON.load(Relaxed),
		busy: Busy,
		other_strip: crate::installer::star_due(S),
	};
	let Tip = due(S, &Facts)?;
	let (icon, Text, Yes) = Tip.texts();
	let Answer = move |Id: &'static str, Label: &'static str, Take: bool| {
		div()
			.id(Id)
			.px_2()
			.py_0p5()
			.flex_shrink_0()
			.rounded(theme::RADIUS_SM)
			.cursor_pointer()
			.when(Take, |D| D.text_color(P.accent))
			.hover(|St| St.bg(P.hover))
			.child(Label)
			.on_click(move |_, Window, Cx| {
				if Take {
					Tip.take(Window, Cx);
				}
				let Now = chrono::Utc::now().timestamp_millis();
				settings::update(Cx, |S| answered(Tip, S, Now));
			})
	};
	Some(
		h_flex()
			.flex_shrink_0()
			.px_3()
			.py_1()
			.gap_2()
			.items_center()
			.border_t_1()
			.border_color(P.divider)
			.text_xs()
			.text_color(P.text_secondary)
			.child(Icon::new(icon).size(icon::XS).text_color(P.accent))
			.child(div().flex_1().min_w_0().child(Text))
			.child(Answer("tip-yes", Yes, true))
			.child(Answer("tip-no", t!("Hayır"), false))
			.into_any_element(),
	)

}
