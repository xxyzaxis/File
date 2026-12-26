use std::cell::RefCell;
use std::collections::HashSet;

use gpui::{AnyElement, InteractiveElement as _, IntoElement, ParentElement, StatefulInteractiveElement as _, Styled, div, px};
use fw_ui::tokens::{space, typography};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::look::config::LookSettings;
use crate::settings::{self, Settings};
use crate::settings_nav::Sub;
use crate::t;
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Filter {
	Changed,
	New,
	Experimental,
	Admin,
}

impl Filter {
	pub(crate) const ALL: [Filter; 4] = [Filter::Changed, Filter::New, Filter::Experimental, Filter::Admin];

	pub(crate) fn label(self) -> &'static str {
		match self {
			Filter::Changed => t!("Değiştirilenler"),
			Filter::New => t!("Yeni"),
			Filter::Experimental => t!("Deneysel"),
			Filter::Admin => t!("Yönetici izni isteyenler"),
		}
	}

	pub(crate) fn heading(self) -> &'static str {
		match self {
			Filter::Changed => t!("Varsayılandan farklı ayarlar"),
			Filter::New => t!("Bu sürümde yeni"),
			Filter::Experimental => t!("Deneysel ayarlar"),
			Filter::Admin => t!("Yönetici izni isteyen ayarlar"),
		}
	}

	pub(crate) fn heading_on(self, Page: Option<Sub>) -> String {
		match Page {
			Some(sub) => format!("{} · {}", self.heading(), crate::i18n::t(crate::settings_nav::info(sub).shown_name())),
			None => self.heading().to_string(),
		}
	}

	pub(crate) fn offered(self) -> bool {
		self != Filter::New || !crate::settings_overview::NEW_IN.is_empty()
	}
}

pub(crate) const NEEDS_ADMIN: &[&str] = &["Yönetici izni gereken özellikler", "USB sürücüyü zorla durdurma ya da yeniden bağlama kısayolu"];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Changed {
	pub sub: Sub,
	pub title: Option<String>,
	pub fields: Vec<&'static str>,
	pub now: Option<String>,
	pub default: Option<String>,
	pub action: Option<String>,
}

pub(crate) fn changed(S: &Settings) -> Vec<Changed> {

	let D = Settings::default();
	let mut Seen: HashSet<&str> = HashSet::new();
	let mut Out: Vec<Changed> = Vec::new();
	for F in crate::settings_reset::changed_all(S) {
		if F == "keybindings" {
			continue;
		}
		let (Key, Fields) = crate::dock_page::merged_row_of(F).unwrap_or((F, vec![F]));
		if !Seen.insert(Key) {
			continue;
		}
		let Some((sub, Title)) = crate::settings_view::row_of_id(Key).or_else(|| crate::settings_reset::sub_of_field(Key).map(|sub| (sub, None))) else {
			continue;
		};
		Out.push(Changed { sub, title: Title, fields: Fields, now: crate::settings_spec::value_words(Key, S), default: crate::settings_spec::value_words(Key, &D), action: None });
	}
	Out.extend(shortcut_rows(S));
	let Order = |sub: Sub| crate::settings_nav::SUBS.iter().position(|I| I.sub == sub).unwrap_or(usize::MAX);
	Out.sort_by_key(|C| Order(C.sub));
	Out

}

fn shortcut_rows(S: &Settings) -> Vec<Changed> {

	let Entries = crate::command_palette::shortcut_entries();
	let mut Seen: HashSet<String> = HashSet::new();
	let mut Out: Vec<Changed> = Vec::new();
	for (Keys, Action) in S.keybindings.pairs() {
		let Short = Action.strip_prefix("foldwick::").unwrap_or(Action);
		if !Seen.insert(Short.to_string()) {
			continue;
		}
		let Found = Entries.iter().find(|(_, _, A)| A == Short);
		Out.push(Changed {
			sub: Sub::Shortcuts,
			title: Some(Found.map(|(Label, _, _)| Label.to_string()).unwrap_or_else(|| Short.to_string())),
			fields: vec!["keybindings"],
			now: Some(crate::keymap_editor::pretty(Keys)),
			default: Found.and_then(|(_, BuiltIn, _)| (!BuiltIn.is_empty()).then(|| BuiltIn.to_string())),
			action: Some(Short.to_string()),
		});
	}
	Out

}

thread_local! {
	static CHANGED: RefCell<Option<(u64, Vec<Changed>)>> = const { RefCell::new(None) };
}

pub(crate) fn changed_now(S: &Settings) -> Vec<Changed> {

	let n = settings::changes();
	CHANGED.with(|C| {
		let mut C = C.borrow_mut();
		if C.as_ref().is_none_or(|(At, _)| *At != n) {
			*C = Some((n, changed(S)));
		}
		C.as_ref().map(|(_, V)| V.clone()).unwrap_or_default()
	})

}

pub(crate) fn look_changed(Look: &LookSettings) -> Vec<Changed> {
	[Sub::LookWindow, Sub::LookContent]
		.into_iter()
		.flat_map(|sub| crate::settings_reset::look_changed_on(Look, sub).into_iter().map(move |F| Changed { sub, title: None, fields: vec![F], now: None, default: None, action: None }))
		.collect()
}

pub(crate) fn changed_all_now(S: &Settings, Look: &LookSettings) -> Vec<Changed> {

	let mut Out = changed_now(S);
	Out.extend(look_changed(Look));
	let Order = |sub: Sub| crate::settings_nav::SUBS.iter().position(|I| I.sub == sub).unwrap_or(usize::MAX);
	Out.sort_by_key(|C| Order(C.sub));
	Out

}

pub(crate) fn reset_row(S: &Settings, Fields: &[&'static str]) -> Option<Settings> {

	if let Some(Back) = Fields.first().and_then(|F| crate::dock_page::reset_field(S, F)) {
		return Some(Back);
	}
	let mut Table = toml::Table::try_from(S).ok()?;
	let Defaults = toml::Table::try_from(Settings::default()).ok()?;
	for F in Fields {
		match Defaults.get(*F) {
			Some(V) => {
				Table.insert(F.to_string(), V.clone());
			}
			None => {
				Table.remove(*F);
			}
		}
	}
	Settings::parse_lenient_pub(&toml::to_string(&Table).ok()?).ok()

}

pub(crate) fn reset_shortcut(S: &Settings, Action: &str) -> Settings {

	let mut Back = S.clone();
	Back.keybindings.remove(Action);
	Back

}

pub(crate) fn titled(Filter: Filter, S: &Settings, Page: Option<Sub>) -> Option<HashSet<(Sub, String)>> {
	match Filter {
		Filter::Changed => Some(changed_now(S).into_iter().filter(|C| Page.is_none_or(|P| P == C.sub)).filter_map(|C| Some((C.sub, C.title?))).collect()),
		Filter::New => Some(crate::settings_overview::NEW_IN.iter().filter_map(|(F, _)| crate::settings_view::row_of_id(F)).filter_map(|(sub, T)| Some((sub, T?))).collect()),
		Filter::Experimental | Filter::Admin => None,
	}
}

pub(crate) fn keeps(Filter: Filter, sub: Sub, Title: &str, Experimental: bool, Titled: Option<&HashSet<(Sub, String)>>) -> bool {
	match Filter {
		Filter::Changed | Filter::New => Titled.is_some_and(|T| T.contains(&(sub, Title.to_string()))),
		Filter::Experimental => Experimental || Title.contains(&format!("({})", t!("deneysel"))),
		Filter::Admin => sub == Sub::Admin || NEEDS_ADMIN.iter().any(|X| crate::i18n::t(X) == Title),
	}
}

pub(crate) fn chips(P: &Palette, Active: Option<Filter>, Page: Option<Sub>) -> AnyElement {

	let Pp = *P;
	h_flex()
		.flex_wrap()
		.gap_2()
		.pt(space::SM)
		.pb(space::XS)
		.children(Filter::ALL.into_iter().enumerate().filter(|(_, F)| F.offered()).map(|(I, F)| {
			let On = Active == Some(F);
			div()
				.id(("set-filter", I))
				.h(px(28.))
				.px_3()
				.flex()
				.items_center()
				.rounded_full()
				.border_1()
				.border_color(if On { P.accent } else { P.border })
				.when(On, |D| D.bg(P.accent.opacity(0.14)))
				.text_sm()
				.cursor_pointer()
				.hover(move |D| D.bg(Pp.pressed))
				.child(F.label())
				.on_click(move |_, Window, Cx| {
					crate::settings_view::set_filter((!On).then_some(F), if On { None } else { Page }, Cx);
					Window.refresh();
				})
		}))
		.into_any_element()

}

pub(crate) fn page_chip(P: &Palette, S: &Settings, Look: &LookSettings, sub: Sub, Active: bool) -> Option<AnyElement> {

	let n = changed_all_now(S, Look).iter().filter(|C| C.sub == sub).count();
	if n == 0 && !Active {
		return None;
	}
	let Pp = *P;
	Some(
		div()
			.id("set-page-changed")
			.flex_shrink_0()
			.h(px(26.))
			.px_3()
			.flex()
			.items_center()
			.rounded_full()
			.border_1()
			.border_color(P.accent)
			.when(Active, |D| D.bg(P.accent.opacity(0.14)))
			.text_xs()
			.text_color(P.accent)
			.cursor_pointer()
			.hover(move |D| D.bg(Pp.pressed))
			.child(t!("Değiştirilenler: {n}").replace("{n}", &n.to_string()))
			.on_click(move |_, Window, Cx| {
				if Active {
					crate::settings_view::set_filter(None, None, Cx);
				} else {
					crate::settings_view::set_filter(Some(Filter::Changed), Some(sub), Cx);
				}
				Window.refresh();
			})
			.into_any_element(),
	)

}

pub(crate) fn view(P: &Palette, S: &Settings, Look: &LookSettings, Page: Option<Sub>) -> Vec<AnyElement> {

	let Rows: Vec<Changed> = changed_all_now(S, Look).into_iter().filter(|C| Page.is_none_or(|X| X == C.sub)).collect();
	if Rows.is_empty() {
		return vec![typography::BODY.apply(div()).pt_4().px_1().text_color(P.text_secondary).child(t!("Varsayılanından farklı bir ayar yok.")).into_any_element()];
	}
	let mut Out: Vec<AnyElement> = Vec::new();
	let mut I = 0;
	let mut Subs: Vec<Sub> = Rows.iter().map(|C| C.sub).collect();
	Subs.dedup();
	for (Gi, sub) in Subs.into_iter().enumerate() {
		if Page.is_none() {
			Out.push(typography::CAPTION.apply(div()).pt_2().px_1().text_color(P.text_secondary).child(crate::settings_view::path_text(sub)).into_any_element());
		}
		let Here: Vec<&Changed> = Rows.iter().filter(|C| C.sub == sub).collect();
		let Unnamed = Here.iter().filter(|C| C.title.is_none()).count();
		for C in Here.into_iter().filter(|C| C.title.is_some()) {
			let Title = C.title.clone().unwrap_or_default();
			let Line = match (&C.now, &C.default) {
				(Some(Now), Some(D)) => format!("{Now} → {D}"),
				(Some(Now), None) => Now.clone(),
				(_, Some(D)) => format!("{} {D}", t!("varsayılan:")),
				_ => String::new(),
			};
			let Fields = C.fields.clone();
			let Action = C.action.clone();
			let Reset = crate::settings_view::button(("set-changed-reset", I), P, t!("Varsayılana döndür"), move |Window, Cx| {
				let Was = crate::settings_risky::win_key_on(Cx);
				let Back = match &Action {
					Some(A) => Some(reset_shortcut(Cx.global::<Settings>(), A)),
					None => reset_row(Cx.global::<Settings>(), &Fields),
				};
				if let Some(Back) = Back {
					settings::update(Cx, move |S| *S = Back);
				}
				if Action.is_some() {
					crate::actions::rebind(Cx);
				}
				crate::settings_risky::ask_if_win_key_turned_on(Was, Window, Cx);
				Window.refresh();
			});
			Out.push(
				crate::settings_view::shell(P)
					.child(
						h_flex()
							.min_h(px(52.))
							.pl_4()
							.pr_2()
							.py_2()
							.gap_3()
							.items_center()
							.child(
								v_flex()
									.flex_1()
									.min_w_0()
									.child(div().text_sm().whitespace_normal().child(Title.clone()))
									.when(!Line.is_empty(), |D| D.child(typography::CAPTION.apply(div()).whitespace_normal().text_color(P.text_secondary).child(Line))),
							)
							.child(Reset)
							.child(crate::settings_overview::go_button(P, ("set-changed-go", I), sub, Some(Title))),
					)
					.into_any_element(),
			);
			I += 1;
		}
		if Unnamed > 0 {
			Out.push(
				div()
					.id(("set-changed-more", Gi))
					.px_1()
					.py_1()
					.cursor_pointer()
					.text_xs()
					.text_color(P.text_secondary)
					.hover(|S| S.text_color(P.text))
					.on_click(move |_, Window, Cx| {
						crate::settings_view::open_place(crate::settings_nav::Place::sub(sub), Cx);
						Window.refresh();
					})
					.child(t!("Bu sayfada {n} değişiklik daha").replace("{n}", &Unnamed.to_string()))
					.into_any_element(),
			);
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::{Filter, changed, keeps, look_changed, reset_row, reset_shortcut};
	use crate::look::config::LookSettings;
	use crate::settings::Settings;
	use crate::settings_nav::Sub;

	#[test]
	fn the_changed_view_lists_each_changed_row_once_and_its_reset_puts_it_back() {

		assert!(changed(&Settings::default()).is_empty(), "nothing differs from the defaults");
		let S = Settings { show_hidden: true, dock_enabled: true, dock_apps_left: true, dock_left_centre: true, shell_own_switcher: false, ..Default::default() };
		let Rows = changed(&S);
		let Layout: Vec<_> = Rows.iter().filter(|C| C.fields.contains(&"dock_apps_left") || C.fields.contains(&"dock_left_centre")).collect();
		assert_eq!(Layout.len(), 1, "{Rows:?}");
		for C in &Rows {
			assert_eq!(Some(C.sub), crate::settings_reset::sub_of_field(C.fields[0]), "{C:?} is not listed on its home");
		}
		let Switcher = Rows.iter().find(|C| C.fields == ["shell_own_switcher"]).expect("the switcher's row");
		assert!(Switcher.title.is_some() && Switcher.now.is_some() && Switcher.default.is_some(), "{Switcher:?}");
		let mut Now = S.clone();
		for C in &Rows {
			Now = reset_row(&Now, &C.fields).unwrap();
		}
		assert!(changed(&Now).is_empty(), "{:?}", changed(&Now));
		let Back = reset_row(&S, &["show_hidden"]).unwrap();
		assert!(!Back.show_hidden && Back.dock_enabled && !Back.shell_own_switcher);
		let Private = Settings { settings_page: "dock/dock".into(), whats_new_seen: "1.0.0".into(), ..Default::default() };
		assert!(changed(&Private).is_empty());

	}

	#[test]
	fn directlooks_settings_count_in_the_changed_list() {

		assert!(look_changed(&LookSettings::default()).is_empty(), "nothing differs from the defaults");
		let Look = LookSettings { look_loop: true, look_topmost: true, look_volume: 0.5, look_topmost_settled: false, ..LookSettings::default() };
		let Rows = look_changed(&Look);
		assert_eq!(Rows.len(), 2, "{Rows:?}");
		assert!(Rows.iter().any(|c| c.sub == Sub::LookContent && c.fields == ["look_loop"]), "{Rows:?}");
		assert!(Rows.iter().any(|c| c.sub == Sub::LookWindow && c.fields == ["look_topmost"]), "{Rows:?}");

	}

	#[test]
	fn changed_shortcuts_stand_by_command() {

		let mut S = Settings::default();
		S.keybindings.record("f8", "CloseOtherTabs");
		S.keybindings.record("f8", "CloseAllTabs");
		S.keybindings.record("none:DeleteItems", "DeleteItems");
		S.keybindings.record("f9", "NoSuchCommand");
		let Rows = changed(&S);
		assert_eq!(Rows.len(), 4, "{Rows:?}");
		assert!(Rows.iter().all(|C| C.sub == Sub::Shortcuts && C.title.is_some() && C.action.is_some()), "{Rows:?}");
		let Other = Rows.iter().find(|C| C.action.as_deref() == Some("CloseOtherTabs")).expect("the shared keys row");
		assert_eq!((Other.now.as_deref(), Other.default.as_deref()), (Some("F8"), None), "{Other:?}");
		let Cleared = Rows.iter().find(|C| C.action.as_deref() == Some("DeleteItems")).expect("the cleared row");
		assert_eq!((Cleared.now.as_deref(), Cleared.default.as_deref()), (Some("—"), Some("Del")), "{Cleared:?}");
		let Back = reset_shortcut(&S, "CloseOtherTabs");
		let Rows = changed(&Back);
		assert_eq!(Rows.len(), 3, "{Rows:?}");
		assert!(Rows.iter().any(|C| C.action.as_deref() == Some("CloseAllTabs")), "the other command on F8 stays: {Rows:?}");

	}

	#[test]
	fn the_chips_keep_what_they_name() {

		let Set: std::collections::HashSet<(Sub, String)> = [(Sub::DockAltTab, "x".to_string())].into_iter().collect();
		assert!(keeps(Filter::Changed, Sub::DockAltTab, "x", false, Some(&Set)));
		assert!(!keeps(Filter::Changed, Sub::DockGeneral, "x", false, Some(&Set)));
		assert!(!keeps(Filter::New, Sub::DockAltTab, "y", false, Some(&Set)));
		assert!(keeps(Filter::Experimental, Sub::Tabs, "any", true, None));
		assert!(keeps(Filter::Admin, Sub::Admin, "any", false, None));
		assert!(!keeps(Filter::Admin, Sub::Tabs, "any", false, None));
		assert_eq!(Filter::New.offered(), !crate::settings_overview::NEW_IN.is_empty());

	}
}
