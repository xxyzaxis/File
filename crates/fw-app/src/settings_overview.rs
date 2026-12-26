use std::cell::RefCell;

use gpui::{App, AnyElement, InteractiveElement as _, IntoElement, ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px};
use fw_ui::tokens::{icon, space, typography};
use fw_ui::{FluentBuilder as _, Icon, IconName as L, h_flex, v_flex};

use crate::settings::{self, Settings};
use crate::settings_nav::{Place, Sub};
use crate::settings_view::{WORDS_MIN, button, mark_found, open_place, path_text, shell};
use crate::t;
use crate::theme::{self, Palette};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Tile {
	pub id: &'static str,
	pub title: Option<&'static str>,
	pub home: Option<Sub>,
}

const fn tile(Id: &'static str, Title: Option<&'static str>, Home: Option<Sub>) -> Tile {
	Tile { id: Id, title: Title, home: Home }
}

pub(crate) const MOST_ASKED: [Tile; 12] = [
	tile("preset:run_mode", Some("foldwick nasıl çalışsın"), Some(Sub::WindowsExplorer)),
	tile("preset:glass", Some("Cam"), Some(Sub::AppearanceGlass)),
	tile("dock_magnify", None, None),
	tile("beta_updates", Some("Güncelleme kanalı"), None),
	tile("shell_taskbar_fully_hidden", None, None),
	tile("dock_hyperisland", None, None),
	tile("shell_own_switcher", None, None),
	tile("desktop_live_wallpaper", None, None),
	tile("menu_show_all", Some("Tüm komutları göster"), None),
	tile("dock_tray_all_icons", None, None),
	tile("dock_apps_left", None, None),
	tile("launch_in_new_window", Some("Başka programlardan açılan klasörler şurada açılsın"), None),
];

pub(crate) const FEATURES: [(&str, &str, L); 8] = [
	("dock_enabled", "Dock", L::PanelBottom),
	("shell_desktop_cover", "Masaüstü", L::Monitor),
	("directlook_enabled", "DirectLook", L::Eye),
	("quick_search", "HyperSearch", L::Search),
	("dock_hyperisland", "HyperIsland", L::Sparkles),
	("cursor_blur", "HyperMouse", L::MousePointer),
	("ferry_enabled", "Ferry", L::Send),
	("org:auto_enabled", "Dosya düzenleyici", L::WandSparkles),
];

pub(crate) const NEW_IN: &[(&str, &str)] = &[];

pub(crate) fn is_new_title(Title: &str) -> bool {

	if NEW_IN.is_empty() {
		return false;
	}
	thread_local! {
		static NEW_TITLES: RefCell<Option<(crate::i18n::Lang, Vec<String>)>> = const { RefCell::new(None) };
	}
	let Lang = crate::i18n::active();
	NEW_TITLES.with(|N| {
		let mut N = N.borrow_mut();
		if N.as_ref().is_none_or(|(L, _)| *L != Lang) {
			let Titles = NEW_IN
				.iter()
				.filter(|(_, V)| new_in_this_version(V, env!("CARGO_PKG_VERSION")))
				.filter_map(|(F, _)| crate::settings_view::row_of_id(F).and_then(|R| R.1))
				.collect();
			*N = Some((Lang, Titles));
		}
		N.as_ref().is_some_and(|(_, t)| t.iter().any(|X| X == Title))
	})

}

fn new_in_this_version(Version: &str, Running: &str) -> bool {

	let Core = |V: &str| V.trim().trim_start_matches('v').split(['-', '+']).next().unwrap_or("").to_string();
	Core(Version) == Core(Running)

}

fn target(t: &Tile) -> (Sub, String, Option<String>) {

	if t.title.is_none() {
		if let Some((sub, Some(Title))) = crate::settings_view::row_of_id(t.id) {
			return (sub, Title.clone(), Some(Title));
		}
	}
	let sub = t.home.or_else(|| crate::settings_reset::sub_of_field(t.id)).unwrap_or(Sub::Overview);
	let Title = crate::i18n::t(t.title.unwrap_or(t.id)).to_string();
	(sub, Title.clone(), Some(Title))

}

fn on_off(On: bool) -> &'static str {
	if On { t!("Açık") } else { t!("Kapalı") }
}

fn value_and_control(Id: &'static str, P: &Palette, S: &Settings, Cx: &mut App) -> (String, Option<AnyElement>) {

	use crate::settings_view::{glass_preset_name, glass_preset_select, launch_window_choices, launch_window_control, run_mode_words_now, sw, update_channel_control, update_channels};
	match Id {
		"preset:run_mode" => (run_mode_words_now(S, Cx).unwrap_or_default().to_string(), None),
		"preset:glass" => (glass_preset_name(crate::glass_preset::of(S)).to_string(), Some(glass_preset_select(P, S))),
		"beta_updates" => (update_channels().into_iter().find(|(C, _)| *C == S.beta_updates).map(|(_, L)| L).unwrap_or_default(), Some(update_channel_control(P, S))),
		"menu_show_all" => (on_off(S.menu_show_all).to_string(), Some(sw("menu-all", P, S.menu_show_all, |S, V| S.menu_show_all = V))),
		"launch_in_new_window" => (launch_window_choices().into_iter().find(|(C, _)| *C == S.launch_in_new_window).map(|(_, L)| L).unwrap_or_default(), Some(launch_window_control(P, S))),
		"desktop_live_wallpaper" => match crate::desktop_page::switch_of(S, Id) {
			Some((On, Set)) => (on_off(On).to_string(), Some(crate::settings_view::switch("desktop-live-wallpaper", P, On, move |_, Cx| settings::update(Cx, |S| Set(S, !On))))),
			None => (String::new(), None),
		},
		_ => match crate::dock_page::mirror(P, S, Id) {
			Some((Control, Value)) => (Value.unwrap_or_default(), Some(Control)),
			None => (String::new(), None),
		},
	}

}

fn go(sub: Sub, Mark: Option<String>, window: &mut Window, Cx: &mut App) {

	open_place(Place::sub(sub), Cx);
	if let Some(M) = Mark {
		mark_found(M, window, Cx);
	}
	window.refresh();

}

pub(crate) fn go_button(P: &Palette, Id: (&'static str, usize), sub: Sub, Mark: Option<String>) -> AnyElement {

	let Pp = *P;
	div()
		.id(Id)
		.flex_shrink_0()
		.p_1()
		.rounded(theme::RADIUS_SM)
		.cursor_pointer()
		.hover(move |D| D.bg(Pp.pressed))
		.tooltip(move |_, Cx| fw_ui::tooltip::text(path_text(sub), Cx))
		.child(Icon::new(L::ChevronRight).size(icon::SM).text_color(P.text_secondary))
		.on_click(move |_, window, Cx| go(sub, Mark.clone(), window, Cx))
		.into_any_element()

}

fn row(P: &Palette, Title: String, Line: String, Right: Vec<AnyElement>) -> AnyElement {
	shell(P)
		.child(
			h_flex()
				.min_h(px(56.))
				.pl_4()
				.pr_2()
				.py_2()
				.gap_x_3()
				.gap_y(space::SM)
				.items_center()
				.flex_wrap()
				.child(
					v_flex()
						.flex_1()
						.min_w(px(WORDS_MIN))
						.child(div().text_sm().whitespace_normal().child(Title))
						.when(!Line.is_empty(), |D| D.child(typography::CAPTION.apply(div()).whitespace_normal().text_color(P.text_secondary).child(Line))),
				)
				.child(h_flex().flex_shrink_0().max_w_full().ml_auto().gap_3().items_center().children(Right)),
		)
		.into_any_element()
}

fn heading(P: &Palette, Title: &str) -> AnyElement {
	typography::LABEL.apply(div()).pt_5().pb(space::XS).text_color(P.text).child(Title.to_string()).into_any_element()
}

pub(crate) fn page(P: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	let mut Out = Vec::new();
	Out.push(heading(P, t!("En çok sorulanlar")));
	let Cols = if crate::settings_view::content_width(Cx) < 720. { 1 } else { 2 };
	let Targets = drawn(S, |D| D.tiles.clone());
	let Tiles: Vec<AnyElement> = MOST_ASKED
		.iter()
		.zip(Targets)
		.enumerate()
		.filter_map(|(I, (t, (sub, Title, Mark)))| {
			if !crate::settings_nav::on_this_system(sub) {
				return None;
			}
			let (Value, Control) = value_and_control(t.id, P, S, Cx);
			let mut Right: Vec<AnyElement> = Control.into_iter().map(|C| div().min_w_0().child(C).into_any_element()).collect();
			Right.push(go_button(P, ("ov-go", I), sub, Mark));
			Some(row(P, Title, Value, Right))
		})
		.collect();
	Out.push(div().grid().grid_cols(Cols).gap_2().children(Tiles).into_any_element());
	Out.push(heading(P, t!("Ana özellikler")));
	Out.push(h_flex().flex_wrap().gap_2().children(FEATURES.iter().enumerate().map(|(I, &(Id, Name, Ic))| feature_chip(P, S, I, Id, Name, Ic, Cx))).into_any_element());
	Out.push(heading(P, t!("Son değiştirilenler")));
	let Rows = drawn(S, |D| D.recent.clone());
	let Shown: Vec<(usize, Sub, String, Option<String>, String, i64)> = S
		.settings_recent
		.iter()
		.zip(Rows)
		.enumerate()
		.filter_map(|(I, ((_, Old, At), row))| {
			let (sub, Title, Words) = row?;
			Some((I, sub, Title?, Words, Old.clone(), *At))
		})
		.take(5usize)
		.collect();
	if Shown.is_empty() {
		Out.push(typography::BODY.apply(div()).px_1().text_color(P.text_secondary).child(t!("Henüz bir ayar değiştirilmedi.")).into_any_element());
	}
	for (I, sub, Title, Words, Old, At) in Shown {
		let Field = S.settings_recent[I].0.clone();
		let Was = Words.map(|W| format!(" · {}", t!("Önceki değer: {v}").replace("{v}", &W))).unwrap_or_default();
		let Line = format!("{}{Was} · {}", fw_core::format::datetime(At), path_text(sub));
		let undo = button(("ov-undo", I), P, t!("Geri al"), move |window, Cx| {
			let Was = crate::settings_risky::win_key_on(Cx);
			undo(&Field, &Old, Cx);
			crate::settings_risky::ask_if_win_key_turned_on(Was, window, Cx);
		});
		Out.push(row(P, Title.clone(), Line, vec![undo, go_button(P, ("ov-recent", I), sub, Some(Title))]));
	}
	let Changed = drawn(S, |D| D.differ) + crate::settings_changed::look_changed(&crate::look::config::get(Cx).clone()).len();
	if Changed > 0 {
		let Title = t!("Varsayılandan farklı ayarlar: {n}").replace("{n}", &Changed.to_string());
		let Pp = *P;
		let Open = div()
			.id(("ov-changed", 0usize))
			.flex_shrink_0()
			.p_1()
			.rounded(theme::RADIUS_SM)
			.cursor_pointer()
			.hover(move |D| D.bg(Pp.pressed))
			.child(Icon::new(L::ChevronRight).size(icon::SM).text_color(P.text_secondary))
			.on_click(|_, window, Cx| {
				crate::settings_view::set_filter(Some(crate::settings_changed::Filter::Changed), None, Cx);
				window.refresh();
			})
			.into_any_element();
		Out.push(row(P, Title, t!("Her biri şimdiki değeri, varsayılanı ve kendi sıfırlamasıyla").to_string(), vec![Open]));
	}
	if !NEW_IN.is_empty() {
		Out.push(heading(P, t!("Bu sürümde yeni")));
		for (I, (Field, _)) in NEW_IN.iter().enumerate() {
			if let Some((sub, Some(Title))) = crate::settings_view::row_of_id(Field) {
				Out.push(row(P, Title.clone(), path_text(sub), vec![go_button(P, ("ov-new", I), sub, Some(Title))]));
			}
		}
	}
	Out

}

fn feature_state(Id: &str, S: &Settings, Cx: &mut App) -> (bool, bool) {
	match Id {
		"shell_desktop_cover" => crate::desktop_page::switch_of(S, Id).map_or((false, false), |(On, _)| (On, true)),
		"directlook_enabled" => (S.directlook_enabled, true),
		"quick_search" => (S.quick_search, true),
		"cursor_blur" => (S.cursor_blur, true),
		"ferry_enabled" => (S.ferry_enabled, true),
		"org:auto_enabled" => (crate::organizer::state(Cx).file.auto_enabled, true),
		_ => crate::dock_page::switch_of(S, Id).map_or((false, false), |(On, Live, _)| (On, Live)),
	}
}

fn set_feature(Id: &'static str, On: bool, window: &mut Window, Cx: &mut App) {

	match Id {
		"shell_desktop_cover" => {
			if let Some((_, Set)) = crate::desktop_page::switch_of(Cx.global::<Settings>(), Id) {
				settings::update(Cx, |S| Set(S, On));
			}
		}
		"directlook_enabled" => crate::settings_view::set_directlook(On, window, Cx),
		"quick_search" => settings::update(Cx, |S| S.quick_search = On),
		"cursor_blur" => settings::update(Cx, |S| S.cursor_blur = On),
		"ferry_enabled" => settings::update(Cx, |S| S.ferry_enabled = On),
		"org:auto_enabled" => crate::organizer::update(Cx, |F| F.auto_enabled = On),
		_ => {
			if let Some((_, _, Set)) = crate::dock_page::switch_of(Cx.global::<Settings>(), Id) {
				settings::update(Cx, |S| Set(S, On));
			}
		}
	}
	window.refresh();

}

fn feature_chip(P: &Palette, S: &Settings, I: usize, Id: &'static str, Name: &'static str, Ic: L, Cx: &mut App) -> AnyElement {

	let (On, Usable) = feature_state(Id, S, Cx);
	let Pp = *P;
	let Label: SharedString = format!("{}: {}", crate::i18n::t(Name), on_off(On)).into();
	h_flex()
		.id(("ov-feature", I))
		.h(px(32.))
		.px_3()
		.gap_2()
		.items_center()
		.rounded_full()
		.border_1()
		.border_color(if On { P.accent } else { P.border })
		.when(On, |D| D.bg(P.accent.opacity(0.14)))
		.child(Icon::new(Ic).size(icon::SM).text_color(if On { P.accent } else { P.text_secondary }))
		.child(div().text_sm().child(Label))
		.when(Usable, |D| D.cursor_pointer().hover(move |St| St.bg(Pp.pressed)).on_click(move |_, window, Cx| set_feature(Id, !On, window, Cx)))
		.when(!Usable, |D| D.opacity(0.55))
		.into_any_element()

}

thread_local! {
	static SEEN: RefCell<Option<(u64, toml::Table)>> = const { RefCell::new(None) };
	static DRAWN: RefCell<Option<Drawn>> = const { RefCell::new(None) };
}

struct Drawn {
	changes: u64,
	differ: usize,
	tiles: Vec<(Sub, String, Option<String>)>,
	recent: Vec<Option<(Sub, Option<String>, Option<String>)>>,
}

fn recent_rows(S: &Settings) -> Vec<Option<(Sub, Option<String>, Option<String>)>> {

	let mut Titled = 0;
	S.settings_recent
		.iter()
		.map(|(Field, Old, _)| {
			let (sub, Title) = crate::settings_view::row_of_id(Field)?;
			let Words = if Title.is_some() && Titled < 5usize {
				Titled += 1;
				with_old_value(S, Field, Old).and_then(|Then| crate::settings_spec::value_words(Field, &Then))
			} else {
				None
			};
			Some((sub, Title, Words))
		})
		.collect()

}

fn drawn<T>(S: &Settings, Read: impl FnOnce(&Drawn) -> T) -> T {

	let Changes = settings::changes();
	DRAWN.with(|D| {
		let mut D = D.borrow_mut();
		if D.as_ref().is_none_or(|D| D.changes != Changes) {
			*D = Some(Drawn {
				changes: Changes,
				differ: crate::settings_changed::changed_now(S).len(),
				tiles: MOST_ASKED.iter().map(target).collect(),
				recent: recent_rows(S),
			});
		}
		Read(D.as_ref().expect("just set"))
	})

}

fn recordable(Field: &str) -> bool {

	use crate::settings_spec::Role;
	crate::settings_spec::place_of(Field).is_some_and(|P| matches!(P.role, Role::Hero | Role::Top | Role::Child))
		&& !crate::settings_reset::KEEP_PRIVATE.contains(&Field)
		&& crate::settings_view::row_of_id(Field).is_some_and(|R| R.1.is_some())

}

fn record_of(Field: &str) -> (String, Vec<String>) {
	match crate::dock_page::merged_row_of(Field) {
		Some((Main, Fields)) => (Main.to_string(), Fields.into_iter().map(str::to_string).collect()),
		None => (Field.to_string(), vec![Field.to_string()]),
	}
}

fn recorded(Before: &toml::Table, After: &toml::Table, List: &[(String, String, i64)], NowMs: i64, Keep: impl Fn(&str) -> bool) -> Option<Vec<(String, String, i64)>> {

	let mut Changed: Vec<(String, Vec<String>)> =
		After.keys().chain(Before.keys()).filter(|K| Before.get(*K) != After.get(*K)).map(|K| record_of(K)).filter(|(Key, _)| Keep(Key)).collect();
	Changed.sort_unstable();
	Changed.dedup();
	if Changed.is_empty() {
		return None;
	}
	let mut Out = List.to_vec();
	for (Key, Fields) in Changed {
		Out.retain(|(G, ..)| *G != Key);
		let mut Olds = toml::Table::new();
		for F in &Fields {
			if let Some(V) = Before.get(F) {
				Olds.insert(F.clone(), V.clone());
			}
		}
		let Old = if Olds.is_empty() { String::new() } else { toml::to_string(&Olds).unwrap_or_default() };
		Out.insert(0, (Key, Old, NowMs));
	}
	Out.truncate(20usize);
	Some(Out)

}

fn with_old_value(S: &Settings, Field: &str, Old: &str) -> Option<Settings> {

	let mut Table = toml::Table::try_from(S).ok()?;
	let Olds = toml::from_str::<toml::Table>(Old).ok().unwrap_or_default();
	for F in record_of(Field).1 {
		match Olds.get(&F) {
			Some(V) => {
				Table.insert(F, V.clone());
			}
			None => {
				Table.remove(&F);
			}
		}
	}
	let mut Back = Settings::parse_lenient_pub(&toml::to_string(&Table).ok()?).ok()?;
	Back.settings_recent.retain(|(F, ..)| F != Field);
	Some(Back)

}

fn undo(Field: &str, Old: &str, Cx: &mut App) {

	let Some(Back) = with_old_value(Cx.global::<Settings>(), Field, Old) else {
		log::warn!("settings: the old value of {Field} could not be put back");
		return;
	};
	settings::update(Cx, move |S| *S = Back);
	let Now = toml::Table::try_from(Cx.global::<Settings>()).ok().map(|t| (settings::changes(), t));
	SEEN.with(|X| *X.borrow_mut() = Now);

}

pub(crate) fn note_changes(S: &Settings, Cx: &mut App) {

	let Changes = settings::changes();
	if SEEN.with(|X| X.borrow().as_ref().is_some_and(|(C, _)| *C == Changes)) {
		return;
	}
	let Ok(Now) = toml::Table::try_from(S) else { return };
	let Some((_, Before)) = SEEN.with(|X| X.borrow_mut().replace((Changes, Now.clone()))) else { return };
	let At = chrono::Local::now().timestamp_millis();
	if let Some(List) = recorded(&Before, &Now, &S.settings_recent, At, recordable) {
		Cx.defer(move |Cx| settings::update(Cx, |S| S.settings_recent = List));
	}

}

#[cfg(test)]
mod tests {
	use super::{FEATURES, MOST_ASKED, recorded, target, with_old_value};
	use crate::settings::Settings;
	use crate::settings_spec::{Role, place_of};

	#[test]
	fn every_tile_points_at_an_existing_setting_and_its_home() {

		let En: std::collections::HashSet<&str> = crate::i18n_en::EN.iter().map(|(K, _)| *K).collect();
		let mut Ids = std::collections::HashSet::new();
		for t in &MOST_ASKED {
			assert!(Ids.insert(t.id), "{} has two tiles", t.id);
			let (sub, _, _) = target(t);
			if let Some(Title) = t.title {
				assert!(En.contains(Title), "{Title} has no English");
				assert!(include_str!("settings_view.rs").contains(&format!("t!(\"{Title}\")")), "{Title} is the title of no row");
			}
			if t.id.starts_with("preset:") {
				assert!(t.home.is_some() && t.title.is_some(), "{}: a preset names its page and its card", t.id);
				continue;
			}
			let place = place_of(t.id).unwrap_or_else(|| panic!("{} is no setting", t.id));
			assert_ne!(place.role, Role::Bookkeeping, "{}", t.id);
			assert_eq!(Some(sub), crate::settings_reset::sub_of_field(t.id), "{}: the tile goes to another page than its home", t.id);
			assert!(t.title.is_some() || crate::settings_view::row_of_id(t.id).is_some_and(|r| r.1.is_some()), "{}: no title", t.id);
		}
		assert_eq!(MOST_ASKED.len(), 12);
		for (Id, ..) in FEATURES.iter().filter(|F| !F.0.starts_with("org:")) {
			let place = place_of(Id).unwrap_or_else(|| panic!("{Id} is no setting"));
			assert_ne!(place.role, Role::Bookkeeping, "{Id}");
		}
		assert!(crate::settings_reset::fields_on(crate::settings_nav::Sub::Overview).is_empty(), "the Overview is the home of nothing");

	}

	#[test]
	fn recently_changed_keeps_the_old_values_and_undo_puts_them_back() {

		let D = Settings::default();
		let Before = toml::Table::try_from(&D).unwrap();
		let S = Settings { show_hidden: !D.show_hidden, starts: 9, ..Default::default() };
		let After = toml::Table::try_from(&S).unwrap();
		let Keep = |F: &str| F != "starts";
		let List = recorded(&Before, &After, &[], 5, Keep).unwrap();
		assert_eq!(List.len(), 1, "{List:?}");
		assert_eq!(List[0].0, "show_hidden");
		assert_eq!(List[0].2, 5);
		assert!(recorded(&After, &After, &List, 6, Keep).is_none(), "nothing changed, nothing kept");
		let Back = with_old_value(&S, "show_hidden", &List[0].1).unwrap();
		assert_eq!(Back.show_hidden, D.show_hidden);
		assert_eq!(Back.starts, 9, "only the field goes back");
		let t = toml::Table::new();
		let mut Later = t.clone();
		Later.insert("some_colour".into(), toml::Value::String("#FFFFFF".into()));
		let L = recorded(&t, &Later, &[], 1, |_| true).unwrap();
		assert_eq!(L[0], ("some_colour".to_string(), String::new(), 1));
		let Many: Vec<(String, String, i64)> = (0..25).map(|I| (format!("f{I}"), String::new(), I)).collect();
		let L = recorded(&Before, &After, &Many, 99, Keep).unwrap();
		assert_eq!(L.len(), 20);
		assert_eq!(L[0].0, "show_hidden");
		let Again = recorded(&After, &Before, &L, 100, Keep).unwrap();
		assert_eq!(Again.iter().filter(|e| e.0 == "show_hidden").count(), 1);
		assert_eq!(Again[0], ("show_hidden".to_string(), list_value(&After, "show_hidden"), 100));
		for F in ["show_hidden", "menu_show_all"] {
			assert!(super::recordable(F), "{F}");
		}
		assert!(!super::recordable("starts") && !super::recordable("settings_recent") && !super::recordable("window"));
		#[cfg(windows)]
		{
			let Layout = |V: u8| {
				let mut S = Settings::default();
				crate::dock_page::set_taskbar_layout(&mut S, V);
				S
			};
			let (Zero, One) = (Layout(0), Layout(1));
			let L = recorded(&toml::Table::try_from(&Zero).unwrap(), &toml::Table::try_from(&One).unwrap(), &[], 7, super::recordable).unwrap();
			assert_eq!(L.len(), 1, "{L:?}");
			assert_eq!(L[0].0, "dock_apps_left");
			let Back = with_old_value(&One, &L[0].0, &L[0].1).unwrap();
			assert_eq!(crate::dock_page::taskbar_layout_of(&Back), 0);
			let app = Settings { dock_scroll_volume: true, dock_scroll_volume_overall: false, ..Default::default() };
			let mut System = app.clone();
			crate::dock_page::set_scroll_volume(&mut System, 2);
			assert_ne!(crate::dock_page::scroll_volume_of(&System), crate::dock_page::scroll_volume_of(&app));
			let L = recorded(&toml::Table::try_from(&app).unwrap(), &toml::Table::try_from(&System).unwrap(), &[], 8, super::recordable).unwrap();
			assert_eq!(L.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["dock_scroll_volume"]);
			let Back = with_old_value(&System, &L[0].0, &L[0].1).unwrap();
			assert_eq!((Back.dock_scroll_volume, Back.dock_scroll_volume_overall), (true, false));
			assert!(crate::dock_page::merged_row_of("dock_maximized_backdrop").is_none());
			let Rows = super::recent_rows(&Settings { settings_recent: vec![L[0].clone(), List[0].clone()], ..System.clone() });
			let Words: Vec<Option<String>> = Rows.into_iter().map(|R| R.and_then(|R| R.2)).collect();
			let Tr = |On: bool| if On { crate::t!("Açık") } else { crate::t!("Kapalı") }.to_string();
			assert_eq!(Words, [Some(crate::t!("Uygulamanın sesi").to_string()), Some(Tr(D.show_hidden))]);
		}

	}

	fn list_value(t: &toml::Table, F: &str) -> String {

		let mut One = toml::Table::new();
		One.insert(F.to_string(), t.get(F).unwrap().clone());
		toml::to_string(&One).unwrap()

	}

	#[test]
	fn a_new_in_version_is_the_running_one_or_its_beta() {

		assert!(super::new_in_this_version("1.3.5", "1.3.5-beta.2"));
		assert!(super::new_in_this_version("1.3.5", "1.3.5"));
		assert!(!super::new_in_this_version("1.3.4", "1.3.5"));
		for (F, V) in super::NEW_IN {
			assert!(crate::settings_view::row_of_id(F).is_some_and(|r| r.1.is_some()), "{F} has no row to mark");
			assert!(!V.is_empty());
		}
		if super::NEW_IN.is_empty() {
			assert!(!super::is_new_title("Dock boyutu"));
		}

	}
}
