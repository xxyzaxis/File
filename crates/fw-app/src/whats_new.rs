use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use fw_ui::scrollbar::{Scrollbar, ScrollbarMode};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use serde::Deserialize;

use crate::settings_nav::{Place, Sub};
use crate::t;
use crate::theme::{self, Palette};

const FILES: &[&str] = &[include_str!("../whats_new/1.3.3.toml"), include_str!("../whats_new/1.3.4-beta.3.toml"), include_str!("../whats_new/1.3.4.toml"), include_str!("../whats_new/1.3.5-beta.1.toml")];

#[derive(Debug, Deserialize)]
pub struct Text {
	pub en: String,
	pub tr: String,
}

impl Text {
	fn shown(&self, Turkish: bool) -> &str {
		if Turkish { &self.tr } else { &self.en }
	}
}

#[derive(Debug, Deserialize)]
pub struct Card {
	pub icon: String,
	pub title: Text,
	pub text: Text,
	#[serde(default)]
	pub action: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Release {
	pub version: String,
	pub title: Text,
	pub subtitle: Text,
	#[serde(rename = "card")]
	pub cards: Vec<Card>,
}

pub fn releases() -> &'static [Release] {

	static ALL: OnceLock<Vec<Release>> = OnceLock::new();
	ALL.get_or_init(|| {
		let mut All: Vec<Release> = FILES
			.iter()
			.filter_map(|text| match toml::from_str::<Release>(text) {
				Ok(R) => Some(R),
				Err(E) => {
					log::error!("what's new: a bundled page does not parse: {E}");
					None
				}
			})
			.collect();
		All.sort_by_key(|R| std::cmp::Reverse(core_of(&R.version)));
		All
	})

}

pub type Core = (u32, u32, u32, u32, u32);

pub fn core_of(Version: &str) -> Option<Core> {

	let V = Version.trim().trim_start_matches('v').split('+').next()?;
	let (Core, Pre) = match V.split_once('-') {
		Some((C, P)) => (C, Some(P)),
		None => (V, None),
	};
	let mut Parts = Core.split('.');
	let Major = Parts.next()?.parse().ok()?;
	let Minor = Parts.next()?.parse().ok()?;
	let Patch = Parts.next()?.parse().ok()?;
	if Parts.next().is_some() {
		return None;
	}
	let (Stage, N) = match Pre {
		None => (1, 0),
		Some(P) => {
			let Digits: String = P.chars().rev().take_while(|C| C.is_ascii_digit()).collect::<Vec<_>>().into_iter().rev().collect();
			(0, Digits.parse().unwrap_or(0))
		}
	};
	Some((Major, Minor, Patch, Stage, N))

}

fn recorded_form(Version: &str) -> String {
	Version.trim().trim_start_matches('v').split('+').next().unwrap_or_default().to_string()
}

#[derive(Debug, PartialEq, Eq)]
pub struct Decision {
	pub record: Option<String>,
	pub show: bool,
	pub since: Option<Core>,
}

const NEW_INSTALL_MS: i64 = 10 * 60 * 1000;

pub fn is_existing_install(FirstStartMs: i64, NowMs: i64) -> bool {
	FirstStartMs > 0 && NowMs - FirstStartMs > NEW_INSTALL_MS
}

pub fn decide(Seen: &str, Current: &str, Enabled: bool, ExistingInstall: bool, Releases: &[Release]) -> Decision {

	let Nothing = Decision { record: None, show: false, since: None };
	let Some(Now) = core_of(Current) else { return Nothing };
	let Record = Some(recorded_form(Current));
	let Since = core_of(Seen).map(|Was| if Was.3 == 1 && Now.3 == 0 && (Was.0, Was.1, Was.2) == (Now.0, Now.1, Now.2) { (Was.0, Was.1, Was.2, 0, 0) } else { Was });
	let Updated = match Since {
		Some(Was) if Was >= Now => return Nothing,
		Some(_) => true,
		None => ExistingInstall,
	};
	if !Updated {
		return Decision { record: Record, show: false, since: None };
	}
	let HasPage = Releases.iter().any(|R| core_of(&R.version) == Some(Now));
	Decision { record: Record, show: Enabled && HasPage, since: Since }

}

pub fn pages<'a>(Releases: &'a [Release], Current: Core, Since: Option<Core>) -> Vec<&'a Release> {

	let mut Out: Vec<&Release> = Releases.iter().filter(|R| core_of(&R.version) == Some(Current)).collect();
	if let Some(Was) = Since {
		let mut Between: Vec<&Release> = Releases.iter().filter(|R| core_of(&R.version).is_some_and(|C| C > Was && C < Current)).collect();
		Between.sort_by_key(|R| std::cmp::Reverse(core_of(&R.version)));
		Out.extend(Between);
	}
	Out

}

fn running_version() -> String {

	if std::env::var_os("FOLDWICK_CONFIG_DIR").is_some()
		&& let Ok(V) = std::env::var("FOLDWICK_WHATS_NEW_VERSION")
	{
		return V;
	}
	env!("CARGO_PKG_VERSION").to_string()

}

pub fn has_page_for_running_version() -> bool {
	core_of(&running_version()).is_some_and(|Now| !pages(releases(), Now, None).is_empty())
}

static SINCE: Mutex<Option<Core>> = Mutex::new(None);

pub fn offer(Cx: &mut App) {

	static OFFERED: AtomicBool = AtomicBool::new(false);
	if OFFERED.swap(true, Ordering::Relaxed) {
		return;
	}
	let (Seen, Enabled, FirstStartMs) = {
		let s = Cx.global::<crate::settings::Settings>();
		(s.whats_new_seen.clone(), s.show_whats_new, s.first_start_ms)
	};
	let NowMs = chrono::Utc::now().timestamp_millis();
	let D = decide(&Seen, &running_version(), Enabled, is_existing_install(FirstStartMs, NowMs), releases());
	if let Some(V) = D.record {
		crate::settings::update(Cx, |s| s.whats_new_seen = V);
	}
	if !D.show {
		return;
	}
	*SINCE.lock().unwrap_or_else(|E| E.into_inner()) = D.since;
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(600)).await;
		let _ = Cx.update(|Cx| {
			crate::workspace::show_whats_new(Cx);
		});
	})
	.detach();

}

const ITEM_MS: f32 = 240.0;

const TOTAL_MS: f32 = ITEM_MS + 40.0f32 * 4usize as f32;

fn entrance(T: f32, Index: usize) -> f32 {

	let Start = Index.min(4usize) as f32 * 40.0f32;
	let Local = ((T * TOTAL_MS - Start) / ITEM_MS).clamp(0.0, 1.0);
	1.0 - (1.0 - Local).powi(3)

}

fn entering() -> bool {

	static STARTED: Mutex<Option<Instant>> = Mutex::new(None);
	let Started = *STARTED.lock().unwrap_or_else(|E| E.into_inner()).get_or_insert_with(Instant::now);
	Started.elapsed() < Duration::from_millis(TOTAL_MS as u64 + 150)

}

fn stage(Inner: AnyElement, Index: usize, Animate: bool) -> AnyElement {

	let Part = div().w_full().child(Inner);
	if !Animate {
		return Part.into_any_element();
	}
	Part.with_animation(("whats-new-in", Index), Animation::new(Duration::from_millis(TOTAL_MS as u64)), move |El, T| {
		let K = entrance(T, Index);
		El.relative().top(px((1.0 - K) * 14.0f32)).opacity(K)
	})
	.into_any_element()

}

fn icon_named(Name: &str) -> Option<L> {
	Some(match Name {
		"snowflake" => L::Snowflake,
		"move-vertical" => L::MoveVertical,
		"pointer" => L::MousePointer,
		"refresh" => L::RefreshCw,
		"languages" => L::Languages,
		"keyboard" => L::Keyboard,
		"sparkles" => L::Sparkles,
		"eye" => L::Eye,
		"panel-bottom" => L::PanelBottom,
		"archive" => L::Archive,
		"hard-drive" => L::HardDrive,
		"zap" => L::Zap,
		_ => return None,
	})
}

fn action_place(Name: &str) -> Option<Place> {
	Some(Place::sub(match Name {
		"seasonal" => Sub::GeneralSeasonal,
		"dock" => Sub::DockGeneral,
		"desktop" => Sub::Desktop,
		"about" => Sub::Updates,
		"language" => Sub::GeneralLanguage,
		"shortcuts" => Sub::Shortcuts,
		"addons" => Sub::Addons,
		_ => return None,
	}))
}

pub fn render(P: &Palette, Cx: &App, Scroll: &ScrollHandle) -> AnyElement {

	let Turkish = crate::i18n::is_tr();
	let Current = core_of(&running_version());
	let Since = *SINCE.lock().unwrap_or_else(|E| E.into_inner());
	let All = releases();
	let Shown: Vec<&Release> = match Current {
		Some(Now) => pages(All, Now, Since),
		None => Vec::new(),
	};
	let Shown = if Shown.is_empty() { All.iter().take(1).collect() } else { Shown };
	let Animate = crate::settings::animations() && entering();
	let _ = Cx;

	let mut Parts: Vec<AnyElement> = Vec::new();
	if let Some(Newest) = Shown.first() {
		Parts.push(hero(P, Newest, Turkish));
		for (I, Card) in Newest.cards.iter().enumerate() {
			Parts.push(card_view(P, I, Card, Turkish));
		}
	}
	let mut Column = v_flex().w_full().max_w(px(760.)).px_6().pt_8().pb_10().gap_4();
	for (I, Part) in Parts.into_iter().enumerate() {
		Column = Column.child(stage(Part, I, Animate));
	}
	if Shown.len() > 1 {
		Column = Column.child(div().pt_4().px_1().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(P.text_secondary).child(t!("Aradaki sürümlerde de")));
		for (I, release) in Shown.iter().skip(1).enumerate() {
			Column = Column.child(older_release(P, I, release, Turkish));
		}
	}
	div()
		.relative()
		.size_full()
		.child(
			div()
				.id("whats-new-page")
				.size_full()
				.overflow_y_scroll()
				.track_scroll(Scroll)
				.child(h_flex().w_full().justify_center().child(Column)),
		)
		.child(Scrollbar::vertical("whats-new-scrollbar", Scroll, ScrollbarMode::Always))
		.into_any_element()

}

fn hero(P: &Palette, release: &Release, Turkish: bool) -> AnyElement {

	let (Strong, Faint) = if P.dark { (0.30, 0.05) } else { (0.22, 0.04) };
	v_flex()
		.w_full()
		.gap_3()
		.px_8()
		.py_8()
		.rounded(px(16.))
		.border_1()
		.border_color(P.border)
		.bg(linear_gradient(135., linear_color_stop(P.accent.opacity(Strong), 0.), linear_color_stop(P.accent.opacity(Faint), 1.)))
		.child(
			h_flex()
				.gap_2()
				.items_center()
				.child(Icon::new(L::Sparkles).size(icon::MD).text_color(P.accent))
				.child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(P.accent).child(format!("foldwick {}", release.version))),
		)
		.child(div().text_3xl().font_weight(FontWeight::BOLD).whitespace_normal().child(release.title.shown(Turkish).to_string()))
		.child(div().text_base().text_color(P.text_secondary).whitespace_normal().child(release.subtitle.shown(Turkish).to_string()))
		.into_any_element()

}

fn card_view(P: &Palette, Index: usize, Card: &Card, Turkish: bool) -> AnyElement {

	let place = Card.action.as_deref().and_then(action_place).filter(|Pl| Pl.sub.is_none_or(crate::settings_nav::on_this_system));
	let icon = icon_named(&Card.icon).unwrap_or(L::Sparkles);
	let Words = v_flex()
		.flex_1()
		.min_w_0()
		.gap_1()
		.child(div().text_base().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(Card.title.shown(Turkish).to_string()))
		.child(div().text_sm().text_color(P.text_secondary).whitespace_normal().child(Card.text.shown(Turkish).to_string()))
		.when_some(place, |D, place| {
			D.child(h_flex().pt_2().child(crate::settings_view::button(("whats-new-open", Index), P, t!("Bu ayarı aç"), move |_, Cx| {
				Cx.defer(move |Cx| {
					crate::settings_view::open_place(place, Cx);
					crate::workspace::show_settings(Cx);
				});
			})))
		});
	h_flex()
		.w_full()
		.gap_4()
		.px_5()
		.py_4()
		.items_start()
		.rounded(theme::RADIUS)
		.bg(P.tile_bg)
		.border_1()
		.border_color(P.border)
		.child(
			div()
				.size(px(40.))
				.flex_shrink_0()
				.rounded(px(10.))
				.bg(P.accent.opacity(0.14))
				.flex()
				.items_center()
				.justify_center()
				.child(Icon::new(icon).size(icon::XL).text_color(P.accent)),
		)
		.child(Words)
		.into_any_element()

}

fn older_release(P: &Palette, Index: usize, release: &Release, Turkish: bool) -> AnyElement {

	let Rows = release.cards.iter().map(|Card| {
		h_flex()
			.gap_3()
			.items_start()
			.child(div().pt(px(2.)).child(Icon::new(icon_named(&Card.icon).unwrap_or(L::Sparkles)).size(icon::SM).text_color(P.accent)))
			.child(
				div()
					.flex_1()
					.min_w_0()
					.text_sm()
					.whitespace_normal()
					.child(div().font_weight(FontWeight::MEDIUM).child(Card.title.shown(Turkish).to_string()))
					.child(div().text_xs().text_color(P.text_secondary).child(Card.text.shown(Turkish).to_string())),
			)
	});
	v_flex()
		.id(("whats-new-older", Index))
		.w_full()
		.gap_2()
		.px_5()
		.py_3()
		.rounded(theme::RADIUS)
		.border_1()
		.border_color(P.border)
		.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("{} · {}", release.version, release.title.shown(Turkish))))
		.children(Rows)
		.into_any_element()

}

#[cfg(test)]
mod tests {
	use super::{FILES, ITEM_MS, NEW_INSTALL_MS, Release, TOTAL_MS, Text, Decision, action_place, core_of, decide, entrance, icon_named, is_existing_install, pages, releases};

	fn page(Version: &str) -> Release {
		Release {
			version: Version.into(),
			title: Text { en: "t".into(), tr: "t".into() },
			subtitle: Text { en: "s".into(), tr: "s".into() },
			cards: Vec::new(),
		}
	}

	#[test]
	fn versions_compare_by_x_y_z_then_their_beta_before_the_release() {

		assert_eq!(core_of("1.3.3"), Some((1, 3, 3, 1, 0)));
		assert_eq!(core_of("v1.3.3-beta.2"), Some((1, 3, 3, 0, 2)));
		assert_eq!(core_of("1.3.3+abc"), Some((1, 3, 3, 1, 0)));
		assert!(core_of("1.3.4-beta.2") < core_of("1.3.4-beta.3"));
		assert!(core_of("1.3.4-beta.3") < core_of("1.3.4"));
		assert!(core_of("1.3.4-beta.10") > core_of("1.3.4-beta.9"), "numbers, not text");
		assert_eq!(core_of("1.3"), None);
		assert_eq!(core_of("1.3.3.4"), None);
		assert_eq!(core_of(""), None);
		assert!(core_of("1.10.0") > core_of("1.9.9"), "numbers, not text");

	}

	#[test]
	fn decide_covers_install_update_switch_downgrade_and_skipped_versions() {

	{
		let All = [page("1.3.3")];
		let D = decide("", "1.3.3", true, false, &All);
		assert_eq!(D, Decision { record: Some("1.3.3".into()), show: false, since: None });
	}
	{
		let All = [page("1.3.3")];
		let D = decide("1.3.2", "1.3.3", true, true, &All);
		assert!(D.show);
		assert_eq!(D.record.as_deref(), Some("1.3.3"));
		assert_eq!(D.since, Some((1, 3, 2, 1, 0)));
		assert_eq!(decide("1.3.3", "1.3.3", true, true, &All), Decision { record: None, show: false, since: None });
	}
	{
		let All = [page("1.3.3")];
		let D = decide("", "1.3.3", true, true, &All);
		assert!(D.show, "empty record, first started long ago");
		assert_eq!(D.since, None, "no known version to list the skipped ones from");
		assert!(is_existing_install(1_000, 1_000 + NEW_INSTALL_MS + 1));
		assert!(!is_existing_install(1_000, 1_000 + NEW_INSTALL_MS - 1), "a first start a minute ago is a new install");
		assert!(!is_existing_install(0, 5_000_000_000_000), "a test copy never counted a first start");
	}
	{
		let All = [page("1.3.3")];
		let D = decide("1.3.3", "1.3.4", true, true, &All);
		assert_eq!(D, Decision { record: Some("1.3.4".into()), show: false, since: Some((1, 3, 3, 1, 0)) });
	}
	{
		let All = [page("1.3.3")];
		let D = decide("1.3.2", "1.3.3", false, true, &All);
		assert!(!D.show);
		assert_eq!(D.record.as_deref(), Some("1.3.3"), "turning it on later does not bring this page back");
	}
	{
		let All = [page("1.3.3")];
		assert_eq!(decide("1.3.3", "1.3.2", true, true, &All), Decision { record: None, show: false, since: None });
		assert_eq!(decide("1.3.3-beta.2", "1.3.3-beta.1", true, true, &All), Decision { record: None, show: false, since: None });
		assert_eq!(decide("1.3.3", "not a version", true, true, &All), Decision { record: None, show: false, since: None });
	}
	{
		let All = [page("1.4.0"), page("1.3.5"), page("1.3.3"), page("1.3.1")];
		let D = decide("1.3.2", "1.4.0", true, true, &All);
		assert!(D.show);
		let Shown: Vec<&str> = pages(&All, (1, 4, 0, 1, 0), D.since).iter().map(|R| R.version.as_str()).collect();
		assert_eq!(Shown, ["1.4.0", "1.3.5", "1.3.3"], "1.3.1 was seen already");
		let Alone: Vec<&str> = pages(&All, (1, 4, 0, 1, 0), None).iter().map(|R| R.version.as_str()).collect();
		assert_eq!(Alone, ["1.4.0"]);
	}

	}

	#[test]
	fn every_beta_shows_its_own_page() {

		let All = [page("1.3.4-beta.3"), page("1.3.3")];
		let D = decide("1.3.4", "1.3.4-beta.3", true, true, &All);
		assert!(D.show);
		assert_eq!(D.record.as_deref(), Some("1.3.4-beta.3"));
		assert_eq!(decide("1.3.4-beta.3", "1.3.4-beta.3", true, true, &All), Decision { record: None, show: false, since: None });
		let D = decide("1.3.4-beta.3", "1.3.4-beta.4", true, true, &All);
		assert_eq!(D, Decision { record: Some("1.3.4-beta.4".into()), show: false, since: Some((1, 3, 4, 0, 3)) });
		let FromBeta2 = decide("1.3.4-beta.2", "1.3.4-beta.3", true, true, &All);
		assert!(FromBeta2.show);
		let All2 = [page("1.3.4"), page("1.3.4-beta.3")];
		let Shown: Vec<&str> = pages(&All2, (1, 3, 4, 1, 0), Some((1, 3, 4, 0, 2))).iter().map(|R| R.version.as_str()).collect();
		assert_eq!(Shown, ["1.3.4", "1.3.4-beta.3"], "a beta page skipped on the way is listed under the release's");

	}

	#[test]
	fn the_entrance_is_staggered_calm_and_ends_at_rest() {

		assert!(TOTAL_MS <= 400.0, "at most 400 ms in all");
		assert_eq!(entrance(0.0, 0), 0.0);
		assert_eq!(entrance(1.0, 0), 1.0);
		assert_eq!(entrance(1.0, 9), 1.0, "a late part is at rest at the end too");
		let T = (ITEM_MS / 2.0) / TOTAL_MS;
		assert!(entrance(T, 0) > 0.5);
		assert_eq!(entrance(T, 4), 0.0);
		let mut Last = 0.0;
		for I in 0..=100 {
			let K = entrance(I as f32 / 100.0, 2);
			assert!(K >= Last);
			Last = K;
		}

	}

	#[test]
	fn every_bundled_page_parses_and_speaks_both_languages() {

		assert_eq!(releases().len(), FILES.len(), "a page that does not parse is left out");
		for R in releases() {
			let Core = core_of(&R.version).unwrap_or_else(|| panic!("{}: not an x.y.z version", R.version));
			assert!(Core.2 < 10, "{}: a last part has one digit (after 1.3.9 comes 1.4.0)", R.version);
			for text in [&R.title, &R.subtitle] {
				assert!(!text.en.trim().is_empty() && !text.tr.trim().is_empty(), "{}: a title or subtitle lacks a language", R.version);
			}
			assert!(!R.cards.is_empty(), "{}: no cards", R.version);
			assert!(R.cards.len() <= 8, "{}: a few highlights, not a list", R.version);
			for C in &R.cards {
				let Name = &C.title.en;
				for text in [&C.title, &C.text] {
					assert!(!text.en.trim().is_empty() && !text.tr.trim().is_empty(), "{}: card '{Name}' lacks a language", R.version);
				}
				assert_ne!(C.title.en, C.title.tr, "{}: card '{Name}' was not translated", R.version);
				assert!(icon_named(&C.icon).is_some(), "{}: card '{Name}': unknown icon '{}'", R.version, C.icon);
				if let Some(A) = &C.action {
					assert!(action_place(A).is_some(), "{}: card '{Name}': unknown action '{A}'", R.version);
				}
			}
		}

	}

	#[test]
	fn versions_are_unique_and_every_file_in_the_folder_is_bundled() {

		let mut Seen = std::collections::HashSet::new();
		for R in releases() {
			assert!(Seen.insert(core_of(&R.version)), "{}: two pages for one version", R.version);
		}
		let Dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("whats_new");
		let Files = std::fs::read_dir(&Dir).unwrap().filter_map(|E| E.ok()).filter(|E| E.path().extension().is_some_and(|X| X == "toml")).count();
		assert_eq!(Files, FILES.len(), "a file in whats_new/ is not listed in FILES");
		for R in releases() {
			assert!(Dir.join(format!("{}.toml", R.version)).exists(), "{}: the file is not named after its version", R.version);
		}

	}
}
