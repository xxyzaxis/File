use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{AnyElement, App, Hsla, InteractiveElement as _, IntoElement, ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px, rgb};
use fw_ui::tokens::{icon, radius};
use fw_ui::{FluentBuilder as _, Icon, IconName as L, h_flex, v_flex};

use crate::settings::{self, Settings};
use crate::t;
use crate::theme::Palette;

pub(crate) struct Card {
	pub label: SharedString,
	pub tip: Option<SharedString>,
	pub preview: AnyElement,
	pub selected: bool,
	pub pick: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

pub(crate) fn cards(Id: &'static str, P: &Palette, cards: Vec<Card>, Enabled: bool) -> AnyElement {

	let Pp = *P;
	h_flex()
		.flex_wrap()
		.items_stretch()
		.gap_2()
		.px_4()
		.pb_4()
		.children(cards.into_iter().enumerate().map(move |(I, C)| {
			let Selected = C.selected;
			let Tip = C.tip.clone().or_else(|| (C.label.chars().count() > 36).then(|| C.label.clone()));
			let Label = C.label.clone();
			v_flex()
				.id((Id, I))
				.relative()
				.w(px(132.0f32))
				.min_h(px(112.0f32))
				.p(px(7.))
				.gap_1()
				.items_center()
				.rounded(radius::MEDIUM)
				.when(Selected, |D| D.border_2().border_color(Pp.accent).bg(Pp.accent.opacity(0.10)))
				.when(!Selected, |D| D.border_1().border_color(Pp.border))
				.child(div().w(px(116.0f32)).h(px(56.0f32)).flex_shrink_0().child(C.preview))
				.child(div().w_full().flex_shrink_0().text_xs().text_center().line_clamp(3).text_ellipsis().child(Label.clone()))
				.when(Selected, |D| D.child(check_badge(&Pp)))
				.when_some(Tip, |D, Tip| D.tooltip(move |_, Cx| fw_ui::tooltip::text(Tip.clone(), Cx)))
				.when_some(C.pick.filter(|_| Enabled && !Selected), |D, Pick| {
					D.cursor_pointer().hover(move |St| St.bg(Pp.hover)).on_click(move |_, window, Cx| Pick(window, Cx))
				})
				.into_any_element()
		}))
		.into_any_element()

}

fn check_badge(P: &Palette) -> AnyElement {
	div()
		.absolute()
		.top(px(4.))
		.right(px(4.))
		.size(px(16.))
		.rounded_full()
		.bg(P.accent)
		.flex()
		.items_center()
		.justify_center()
		.child(Icon::new(L::Check).size(px(11.)).text_color(P.accent_text))
		.into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn pick_cards<T: Copy + PartialEq + 'static>(
	Id: &'static str,
	P: &Palette,
	Current: T,
	Options: Vec<(T, String)>,
	Preview: fn(&Palette, T) -> AnyElement,
	Enabled: bool,
	Own: Vec<&'static str>,
	Set: impl Fn(&mut Settings, T) + Copy + 'static,
) -> AnyElement {

	let Own: Rc<[&'static str]> = Own.into();
	let List = Options
		.into_iter()
		.map(|(V, Label)| {
			let Own = Own.clone();
			Card {
				label: Label.into(),
				tip: None,
				preview: Preview(P, V),
				selected: V == Current,
				pick: Some(Rc::new(move |window: &mut Window, Cx: &mut App| {
					let Before = Cx.global::<Settings>().clone();
					settings::update(Cx, |S| Set(S, V));
					note_pick(Id, Before, &Own, window, Cx);
				})),
			}
		})
		.collect();
	v_flex().w_full().child(cards(Id, P, List, Enabled)).children(note_line(P, Id)).into_any_element()

}

fn frame(Bg: impl Into<Hsla>, Border: Hsla) -> gpui::Div {
	div().relative().size_full().rounded(radius::SMALL).overflow_hidden().bg(Bg.into()).border_1().border_color(Border)
}

fn bar(Left: f32, Top: f32, W: f32, H: f32, Color: Hsla) -> AnyElement {
	div().absolute().left(px(Left)).top(px(Top)).w(px(W)).h(px(H)).rounded(px(2.)).bg(Color).into_any_element()
}

fn screen(P: &Palette) -> gpui::Div {
	frame(P.hover, P.border)
}

pub(crate) fn theme_preview(P: &Palette, Theme: crate::settings::ThemePref) -> AnyElement {

	use crate::settings::ThemePref;
	let Light: Hsla = rgb(0xF3F3F3).into();
	let Dark: Hsla = rgb(0x202020).into();
	let Black: Hsla = rgb(0x000000).into();
	let window = |Bg: Hsla, Text: Hsla| {
		div()
			.relative()
			.flex_1()
			.h_full()
			.bg(Bg)
			.child(bar(6., 6., 30., 4., Text))
			.child(bar(6., 16., 44., 3., Text.opacity(0.6)))
			.child(bar(6., 24., 36., 3., Text.opacity(0.6)))
			.child(div().absolute().right(px(6.)).top(px(6.)).size(px(6.)).rounded_full().bg(P.accent))
	};
	let White: Hsla = rgb(0xFFFFFF).into();
	let Ink: Hsla = rgb(0x1A1A1A).into();
	let Body = match Theme {
		ThemePref::System => h_flex().size_full().child(window(Light, Ink)).child(window(Dark, White)),
		ThemePref::Light => h_flex().size_full().child(window(Light, Ink)),
		ThemePref::Dark => h_flex().size_full().child(window(Dark, White)),
		ThemePref::Black => h_flex().size_full().child(window(Black, White)),
	};
	frame(Light, P.border).child(Body).into_any_element()

}

pub(crate) fn dock_style_preview(P: &Palette, Style: u8) -> AnyElement {

	let Island = P.text_secondary.opacity(0.55);
	let mut S = screen(P);
	if Style == 3 {
		return S.child(bar(16., 44., 116.0f32 - 32., 8., Island)).into_any_element();
	}
	if Style == 1 {
		S = S.child(bar(0., 0., 116.0f32, 40., P.selection));
	}
	if Style >= 1 {
		S = S.child(bar(2., 43., 116.0f32 - 6., 10., P.text_secondary.opacity(0.30)));
	}
	S.child(bar(8., 44., 22., 8., Island)).child(bar(38., 44., 40., 8., Island)).child(bar(86., 44., 22., 8., Island)).into_any_element()

}

pub(crate) fn taskbar_preview(P: &Palette, Layout: u8) -> AnyElement {

	let Start = P.accent;
	let app = P.text_secondary.opacity(0.7);
	let (StartX, AppsX) = match Layout {
		1 => (36., 46.),
		2 => (6., 16.),
		_ => (6., 42.),
	};
	let mut S = screen(P).child(bar(2., 42., 116.0f32 - 6., 12., P.text_secondary.opacity(0.25))).child(bar(StartX, 44., 8., 8., Start));
	for I in 0..4 {
		S = S.child(bar(AppsX + I as f32 * 10., 44., 8., 8., app));
	}
	S.into_any_element()

}

pub(crate) fn position_preview(P: &Palette, At: u8) -> AnyElement {

	let Dock = P.text_secondary.opacity(0.55);
	let S = screen(P);
	(if At == 1 { S.child(bar(116.0f32 - 14., 6., 8., 42., Dock)) } else { S.child(bar(20., 44., 74., 8., Dock)) }).into_any_element()

}

pub(crate) fn icon_preview(P: &Palette, Ic: L) -> AnyElement {
	frame(P.hover, P.border).flex().items_center().justify_center().child(Icon::new(Ic).size(icon::LG).text_color(P.text_secondary)).into_any_element()
}

pub(crate) fn glass_preview(P: &Palette, Preset: Option<crate::glass_preset::Preset>) -> AnyElement {

	use crate::glass_preset::Preset;
	let mut S = frame(P.accent.opacity(0.25), P.border).child(bar(0., 14., 116.0f32, 6., P.accent.opacity(0.6))).child(bar(0., 32., 116.0f32, 6., P.text.opacity(0.35)));
	let (WindowGlass, DockGlass) = match Preset {
		Some(Preset::Everywhere) => (true, true),
		Some(Preset::DockOnly) => (false, true),
		Some(Preset::None) => (false, false),
		None => (true, false),
	};
	let Solid = P.hover;
	S = S.child(bar(8., 4., 70., 36., if WindowGlass { Solid.opacity(0.45) } else { Solid }));
	S = S.child(bar(28., 44., 60., 8., if DockGlass { Solid.opacity(0.45) } else { Solid }));
	S.into_any_element()

}

struct Note {
	id: &'static str,
	before: Settings,
	fields: Vec<&'static str>,
	at: Instant,
}

thread_local! {
	static NOTE: RefCell<Option<Note>> = const { RefCell::new(None) };
}

const NOTE_FOR: Duration = Duration::from_secs(10);

fn changed_besides(Before: &Settings, After: &Settings, Own: &[&str]) -> Vec<&'static str> {

	let (A, B) = (toml::Table::try_from(Before).unwrap_or_default(), toml::Table::try_from(After).unwrap_or_default());
	crate::settings_spec::PLACEMENT
		.iter()
		.map(|Pl| Pl.field)
		.filter(|F| !Own.contains(F) && A.get(*F) != B.get(*F) && !crate::settings_reset::KEEP_PRIVATE.contains(F))
		.collect()

}

pub(crate) fn note_pick(Id: &'static str, Before: Settings, Own: &[&str], window: &mut Window, Cx: &mut App) {

	let Fields = changed_besides(&Before, Cx.global::<Settings>(), Own);
	if Fields.is_empty() {
		NOTE.with(|N| *N.borrow_mut() = None);
		return;
	}
	NOTE.with(|N| *N.borrow_mut() = Some(Note { id: Id, before: Before, fields: Fields, at: Instant::now() }));
	window
		.spawn(Cx, async move |Cx| {
			Cx.background_executor().timer(NOTE_FOR).await;
			let _ = Cx.update(|window, _| window.refresh());
		})
		.detach();

}

fn note_text(Fields: &[&'static str]) -> String {

	let mut Names: Vec<String> = Fields.iter().filter_map(|F| crate::settings_view::row_of_id(F).and_then(|R| R.1)).collect();
	Names.dedup();
	let More = Names.len() > 3;
	Names.truncate(3);
	let mut List = Names.join(", ");
	if More {
		List.push_str(", …");
	}
	if Fields.len() == 1 {
		t!("Bununla şu da değişti: {list}").replace("{list}", &List)
	} else {
		t!("Bununla {n} ayar değişti: {list}").replace("{n}", &Fields.len().to_string()).replace("{list}", &List)
	}

}

pub(crate) fn note_line(P: &Palette, Id: &'static str) -> Option<AnyElement> {

	let Text = NOTE.with(|N| N.borrow().as_ref().filter(|N| N.id == Id && N.at.elapsed() < NOTE_FOR).map(|N| note_text(&N.fields)))?;
	Some(
		h_flex()
			.pl(px(56.))
			.pr_4()
			.pb_3()
			.gap_3()
			.items_center()
			.child(div().flex_1().min_w_0().text_xs().text_color(P.text_secondary).whitespace_normal().child(Text))
			.child(crate::settings_view::button(("note-undo", 0usize), P, t!("Geri al"), |window, Cx| {
				undo_note(Cx);
				window.refresh();
			}))
			.into_any_element(),
	)

}

fn undo_note(Cx: &mut App) {

	let Some(Note) = NOTE.with(|N| N.borrow_mut().take()) else { return };
	let Before = toml::Table::try_from(&Note.before).unwrap_or_default();
	let mut Now = toml::Table::try_from(Cx.global::<Settings>()).unwrap_or_default();
	for F in &Note.fields {
		match Before.get(*F) {
			Some(V) => {
				Now.insert(F.to_string(), V.clone());
			}
			None => {
				Now.remove(*F);
			}
		}
	}
	if let Ok(Back) = Settings::parse_lenient_pub(&toml::to_string(&Now).unwrap_or_default()) {
		settings::update(Cx, move |S| *S = Back);
	}

}

#[cfg(test)]
mod tests {
	use super::{changed_besides, note_text};
	use crate::settings::Settings;

	#[test]
	fn a_pick_says_what_else_it_changed() {

		let D = Settings::default();
		let mut S = D.clone();
		S.dock_backdrop_always = true;
		S.dock_reserve = !D.dock_reserve;
		assert_eq!(changed_besides(&D, &S, &["dock_backdrop_always", "dock_maximized_backdrop"]), ["dock_reserve"]);
		crate::dock_page::while_turkish(|| {
			assert!(note_text(&["dock_reserve"]).contains("Dock için ekranda yer ayır"), "{}", note_text(&["dock_reserve"]));
		});
		assert!(changed_besides(&D, &D, &[]).is_empty());

	}
}
