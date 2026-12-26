use crate::settings_find::{FIND_PEAK, FIND_PULSES, FIND_PULSE_MS, find_mark_for, pulse_opacity};
use std::collections::{HashMap, HashSet};
#[cfg(not(target_os = "linux"))]
use std::path::PathBuf;

use fw_ui::scrollbar::{Scrollbar, ScrollbarMode};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::tokens::{self, space, typography};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
#[cfg(windows)]
use gpui_platform_windows::hybrid;
#[cfg(target_os = "linux")]
use crate::gpui_platform_windows::hybrid;

use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::select_box::{Choice, select_box};
use crate::i18n::Lang;
use crate::settings::{
	self, AnimPref, BackdropPref, ClickPref, DatePref, DefaultView, DeletePref, DialogPlacement, FolderAnimPref, IconThemePref, IdePref, InactiveTabStyle, PlaceholderIconsPref,
	LayoutDirection, ProgramCommands, RendererPref, Settings, StartupPref, ThemePref,
};
use crate::settings_nav::{self as nav, Cat, Place, Sub};
use crate::t;
use crate::look::config::LookSettings;
use crate::theme::{self, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
	General,
	Appearance,
	Dock,
	Desktop,
	Layout,
	Files,
	FileTypes,
	Actions,
	Tags,
	Look,
	Ferry,
	Search,
	Addons,
	Advanced,
	Speed,
	Organizer,
	About,
}

const PAGES: [(Page, L, &str); 17] = [
	(Page::General, L::Settings, "Genel"),
	(Page::Appearance, L::Palette, "Görünüm"),
	(Page::Dock, L::PanelBottom, "Dock"),
	(Page::Desktop, L::Monitor, "Masaüstü"),
	(Page::Layout, L::LayoutGrid, "Sayfa düzeni"),
	(Page::Files, L::Folder, "Dosyalar ve klasörler"),
	(Page::FileTypes, L::FileType, "Dosya türleri"),
	(Page::Actions, L::Keyboard, "Eylemler"),
	(Page::Tags, L::Tag, "Etiketler"),
	(Page::Look, L::Eye, "DirectLook"),
	(Page::Search, L::Search, "HyperSearch"),
	(Page::Ferry, L::Send, "Ferry"),
	(Page::Addons, L::Package, "Eklenti mağazası"),
	(Page::Advanced, L::Wrench, "Gelişmiş"),
	(Page::Speed, L::Gauge, "Hız testi"),
	(Page::Organizer, L::WandSparkles, "Dosya düzenleyici"),
	(Page::About, L::Info, "Hakkında"),
];

fn experimental(page: Page) -> bool {
	matches!(page, Page::Ferry)
}

#[cfg(test)]
fn page_title(page: Page, Name: &str) -> String {
	if experimental(page) { format!("{Name} ({})", t!("deneysel")) } else { Name.to_string() }
}

pub(crate) fn experimental_pill(p: &Palette) -> Div {
	div().flex_shrink_0().whitespace_nowrap().px(px(6.)).py(px(1.)).rounded_full().border_1().border_color(p.border).text_size(px(10.)).text_color(p.text_secondary).child(t!("Deneysel"))
}

struct Ui {
	at: Place,
	trail: Vec<(Place, Pixels)>,
	query_now: String,
	result_for: Option<String>,
	open: HashSet<&'static str>,
	opened_by_switch: HashSet<&'static str>,
	search: Option<Entity<fw_ui::input::InputState>>,
	shortcut_box: Option<Entity<fw_ui::input::InputState>>,
	shortcut_filter: ShortcutFilter,
	hg_focus: Vec<FocusHandle>,
	pane_w: f32,
	searched: Option<Searched>,
	link: Option<String>,
	focus_search: bool,
	filter: Option<crate::settings_changed::Filter>,
	filter_page: Option<Sub>,
	open_cats: HashSet<Cat>,
}
impl Global for Ui {}

struct Searched {
	lang: Lang,
	collected: Vec<Found>,
	kept: Vec<Found>,
	index: crate::settings_search::Index,
}

const NAV_STRIP_BELOW: f32 = 656.0;
const NAV_W: f32 = 248.0;
const NAV_STRIP_W: f32 = 60.0;

fn search_box_places(Strip: bool, sub: Option<Sub>) -> (bool, bool) {
	(!Strip, Strip && sub == Some(Sub::Overview))
}

pub(crate) fn nav_is_strip(PaneW: f32) -> bool {
	PaneW > 0.0 && PaneW < NAV_STRIP_BELOW
}

fn ui(Cx: &mut App) -> &mut Ui {

	if !Cx.has_global::<Ui>() {
		let Last = Cx.try_global::<Settings>().map(|S| S.settings_page.clone()).unwrap_or_default();
		let At = nav::place_from_arg(&Last).place.filter(|p| p.sub.is_some_and(nav::on_this_system)).unwrap_or(Place::sub(Sub::Overview));
		let FocusSearch = At.sub == Some(Sub::Overview);
		Cx.set_global(Ui { at: At, trail: Vec::new(), query_now: String::new(), result_for: None, open: HashSet::new(), opened_by_switch: HashSet::new(), search: None, shortcut_box: None, shortcut_filter: ShortcutFilter::default(), hg_focus: Vec::new(), pane_w: 0.0, searched: None, link: None, focus_search: FocusSearch, filter: None, filter_page: None, open_cats: HashSet::from([At.cat]) });
	}
	Cx.global_mut::<Ui>()

}

pub(crate) fn content_width(Cx: &mut App) -> f32 {

	let w = ui(Cx).pane_w;
	if w <= 0.0 { 0.0 } else { w - if nav_is_strip(w) { NAV_STRIP_W } else { NAV_W } - 44.0 }

}

#[derive(Debug, Clone, PartialEq)]
struct Found {
	title: String,
	desc: Option<String>,
	sub: Sub,
	expander: Option<&'static str>,
	experimental: bool,
}

thread_local! {
	static COLLECT: std::cell::RefCell<Option<Vec<Found>>> = const { std::cell::RefCell::new(None) };
	static COLLECT_AT: std::cell::Cell<(Sub, Option<&'static str>)> = const { std::cell::Cell::new((Sub::GeneralLanguage, None)) };
}

thread_local! {
	static FIND: std::cell::RefCell<Option<FindTarget>> = const { std::cell::RefCell::new(None) };
	static FIND_PICKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
	static PAGE_SCROLL: std::cell::RefCell<Option<ScrollHandle>> = const { std::cell::RefCell::new(None) };
	static SETTINGS_SCROLL_Y: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

struct FindTarget {
	title: String,
	scrolled: bool,
	generation: u64,
}

thread_local! {
	static DESC_OPEN: std::cell::RefCell<HashSet<String>> = std::cell::RefCell::new(HashSet::new());
}

pub(crate) fn desc_cut(Text: &str) -> Option<usize> {

	let mut Sentence = None;
	let mut Space = None;
	let mut Punctuation = false;
	let mut Limit = None;
	for (I, (Byte, c)) in Text.char_indices().enumerate() {
		if I >= 120usize && c.is_whitespace() {
			if Punctuation { Sentence = Some(Byte); }
			Space = Some(Byte);
		}
		if I == 160usize {
			Limit = Some(Byte);
			break;
		}
		Punctuation = matches!(c, '.' | '!' | '?');
	}
	let Byte = Sentence.or(Space).unwrap_or(Limit?);
	Text[Byte..].chars().nth(40usize - 1).map(|_| Byte)

}

fn desc_short(Text: &str, At: usize) -> String {

	let Part = Text[..At].trim_end();
	if Part.ends_with(['.', '!', '?']) { Part.to_string() } else { format!("{Part}…") }

}

fn never_cut(Title: &str) -> bool {
	[t!("Yönetici izni gereken özellikler"), t!("Windows kabuğu olarak foldwick (deneysel)")].contains(&Title)
}

fn disclosure(Desc: &str, At: usize, Open: bool, Label: &str) -> (SharedString, usize) {

	let mut Shown = if Open { Desc.to_string() } else { desc_short(Desc, At) };
	Shown.push(' ');
	let Link = Shown.len();
	Shown.push_str(Label);
	(Shown.into(), Link)

}

#[derive(::gpui::IntoElement)]
struct Description {
	title: SharedString,
	desc: SharedString,
	cut: usize,
	link: Hsla,
}

struct Measured {
	source: SharedString,
	width: Pixels,
	style: TextStyle,
	size: Pixels,
	fits: bool,
	shown: Option<(bool, &'static str, SharedString, usize)>,
}

impl RenderOnce for Description {
	fn render(self, Window: &mut Window, _: &mut App) -> impl IntoElement {

		use fw_ui::selection::SelectableText;
		let Self { title: Title, desc: Desc, cut: Cut, link: Link } = self;
		let found = FIND.with(|F| F.borrow().as_ref().is_some_and(|t| t.title == Title.as_str()));
		let Open = DESC_OPEN.with(|O| O.borrow().contains(Title.as_str()));
		let Label = if Open { t!("Daha az") } else { t!("Devamı") };
		let (Measure, Shown) = Window.with_global_id(Title.clone().into(), |Id, Window| {
			Window.with_element_state_mut(Id, |Slot: &mut Option<std::rc::Rc<std::cell::RefCell<Measured>>>, _| {
				let Measure = Slot.get_or_insert_with(|| std::rc::Rc::new(std::cell::RefCell::new(Measured {
					source: Desc.clone(), width: px(0.), style: TextStyle::default(), size: px(0.), fits: false, shown: None,
				})));
				let mut M = Measure.borrow_mut();
				if M.source != Desc {
					M.source = Desc.clone();
					M.size = px(0.);
					M.shown = None;
				}
				let Shown = if found || M.fits { None } else {
					if M.shown.as_ref().is_none_or(|(Was, Last, ..)| *Was != Open || *Last != Label) {
						let (Text, Start) = disclosure(&Desc, Cut, Open, Label);
						M.shown = Some((Open, Label, Text, Start));
					}
					M.shown.as_ref().map(|(_, _, Text, Start)| (Text.clone(), *Start))
				};
				(Measure.clone(), Shown)
			})
		});
		let Probe = canvas(move |Bounds, Window, _| {
			let Style = Window.text_style();
			let Size = Style.font_size.to_pixels(Window.rem_size());
			let mut M = Measure.borrow_mut();
			if M.width == Bounds.size.width && M.size == Size && M.style == Style { return; }
			M.width = Bounds.size.width;
			M.size = Size;
			M.style = Style;
			let Fits = Window.text_system().shape_text(M.source.clone(), Size, &[M.style.to_run(M.source.len())], Some(M.width), None)
				.is_ok_and(|Lines| Lines.iter().map(|L| L.row_count()).sum::<usize>() <= 2);
			if M.fits != Fits {
				M.fits = Fits;
				Window.request_animation_frame();
			}
		}, |_, _, _, _| {}).absolute().size_full();
		let Row = div().id(Title.clone()).relative().child(Probe);
		let Some((Shown, Start)) = Shown else {
			return Row.child(SelectableText::new("description", Desc));
		};
		Row.cursor_pointer()
			.on_click(move |Ev, Window, Cx| {
				Cx.stop_propagation();
				if let ClickEvent::Mouse(M) = Ev {
					let Moved = M.up.position - M.down.position;
					if tokens::selection::dragged(Moved) || M.up.click_count > 1 || M.down.modifiers.shift { return; }
				}
				if matches!(Ev, ClickEvent::Touch(t) if t.long_press) { return; }
				desc_toggle(&Title);
				Window.refresh();
			})
			.child(SelectableText::new("description", Shown).link_from(Start, Link))

	}
}

fn desc_view(p: &Palette, Title: SharedString, Desc: SharedString) -> AnyElement {

	let Text = typography::CAPTION.apply(div()).text_color(p.text_secondary).whitespace_normal();
	if let Some(Cut) = desc_cut(&Desc).filter(|_| !never_cut(&Title)) {
		Text.child(Description { title: Title, desc: Desc, cut: Cut, link: p.text }).into_any_element()
	} else {
		Text.child(fw_ui::selection::SelectableText::new(Title, Desc)).into_any_element()
	}

}

fn desc_toggle(Title: &str) {
	DESC_OPEN.with(|O| {
		let mut O = O.borrow_mut();
		if !O.remove(Title) {
			O.insert(Title.to_string());
		}
	});
}

pub(crate) fn found_mark<E: Styled + ParentElement>(Title: &str, p: &Palette, Row: E) -> E {

	if collecting() {
		return Row;
	}
	let Some(Generation) = FIND.with(|F| F.borrow().as_ref().filter(|t| t.title == Title).map(|t| t.generation)) else {
		return Row;
	};
	let Wash = div().absolute().inset_0().rounded(theme::RADIUS);
	let Wash = if crate::settings::animations() {
		let Accent = p.accent;
		Wash.with_animation(
			ElementId::Name(format!("find-pulse-{Generation}").into()),
			Animation::new(std::time::Duration::from_millis(FIND_PULSE_MS * FIND_PULSES as u64)),
			move |El, t| {
				let O = pulse_opacity(t);
				El.bg(Accent.opacity(O)).border_1().border_color(Accent.opacity((O * 2.5).min(1.0)))
			},
		)
		.into_any_element()
	} else {
		Wash.bg(p.accent.opacity(FIND_PEAK)).into_any_element()
	};
	Row.relative().rounded(theme::RADIUS).child(Wash).child(
		canvas(
			|_, _, _| (),
			|Bounds, _, Window, _| {
				let First = FIND.with(|F| F.borrow_mut().as_mut().is_some_and(|t| !std::mem::replace(&mut t.scrolled, true)));
				if let (true, Some(Scroll)) = (First, PAGE_SCROLL.with(|S| S.borrow().clone())) {
					let (View, Offset) = (Scroll.bounds(), Scroll.offset());
					let Y = Offset.y - (Bounds.top() - View.top() - px(24.));
					Scroll.set_offset(point(Offset.x, Y.min(px(0.))));
					Window.refresh();
				}
			},
		)
		.absolute()
		.size_full(),
	)

}

pub(crate) fn collecting() -> bool {
	COLLECT.with(|c| c.borrow().is_some())
}

fn note_setting(Title: &str, Desc: Option<&str>) {
	note_setting_marked(Title, Desc, false);
}

fn note_setting_marked(Title: &str, Desc: Option<&str>, Experimental: bool) {
	COLLECT.with(|c| {
		if let Some(List) = c.borrow_mut().as_mut() {
			let (sub, Expander) = COLLECT_AT.with(|A| A.get());
			List.push(Found { title: Title.to_string(), desc: Desc.map(str::to_string), sub, expander: Expander, experimental: Experimental });
		}
	});
}

pub(crate) fn page_words(sub: Sub) -> String {

	let Info = nav::info(sub);
	let cat = nav::CATS.iter().find(|c| c.0 == Info.cat).map_or("", |c| c.2);
	let mut Words: Vec<&str> = Vec::new();
	for Text in [Info.name, Info.shown_name(), Info.blurb, cat] {
		Words.push(Text);
		Words.push(crate::i18n::t(Text));
		Words.extend(crate::i18n::english_of(Text));
		Words.extend(crate::i18n::english_of(crate::i18n::t(Text)));
	}
	Words.join(" ")

}

fn kept(All: &[Found]) -> Vec<Found> {

	let mut Seen = HashSet::new();
	All.iter().filter(|F| Seen.insert((F.title.clone(), F.sub))).filter(|F| nav::on_this_system(F.sub)).cloned().collect()

}

fn index_of(Kept: &[Found]) -> crate::settings_search::Index {

	let Docs: Vec<crate::settings_search::Doc> = Kept
		.iter()
		.map(|F| crate::settings_search::Doc { title: F.title.clone(), desc: F.desc.clone().unwrap_or_default(), page: page_words(F.sub) })
		.collect();
	crate::settings_search::Index::new(&Docs)

}

fn ranked_in(Kept: &[Found], Index: &crate::settings_search::Index, Query: &str) -> Vec<(Found, crate::settings_search::Hit)> {
	Index.search(Query).into_iter().map(|h| (Kept[h.index].clone(), h)).collect()
}

fn ranked_kept(All: &[Found], Query: &str, Cx: &mut App) -> Vec<(Found, crate::settings_search::Hit)> {

	let Lang = crate::i18n::active();
	let U = ui(Cx);
	if !U.searched.as_ref().is_some_and(|S| S.lang == Lang && S.collected == All) {
		let kept = kept(All);
		let Index = index_of(&kept);
		U.searched = Some(Searched { lang: Lang, collected: All.to_vec(), kept, index: Index });
	}
	U.searched.as_ref().map(|S| ranked_in(&S.kept, &S.index, Query)).unwrap_or_default()

}

#[cfg(test)]
fn ranked(All: &[Found], Query: &str) -> Vec<(Found, crate::settings_search::Hit)> {

	let kept = kept(All);
	ranked_in(&kept, &index_of(&kept), Query)

}

#[cfg(test)]
fn matching(All: Vec<Found>, Query: &str) -> Vec<Found> {
	ranked(&All, Query).into_iter().map(|(F, _)| F).collect()
}

fn count_pill(p: &Palette, n: usize) -> Div {
	div().flex_shrink_0().whitespace_nowrap().px(px(6.)).py(px(1.)).rounded_full().bg(p.selection).text_size(px(10.)).text_color(p.text_secondary).child(n.to_string())
}

fn marked_text(Text: &str, Query: &str) -> StyledText {

	let Bold = HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
	let Marks: Vec<(std::ops::Range<usize>, HighlightStyle)> = crate::settings_search::marks(Text, Query).into_iter().map(|r| (r, Bold)).collect();
	StyledText::new(SharedString::from(Text.to_string())).with_highlights(Marks)

}

fn open_found(F: &Found, Query: &str, Window: &mut Window, Cx: &mut App) {

	open_place(Place::sub(F.sub), Cx);
	if let Some(K) = F.expander {
		ui(Cx).open.insert(K);
	}
	mark_found(F.title.clone(), Window, Cx);
	ui(Cx).result_for = Some(Query.to_string());
	Window.refresh();

}

fn result_rows(p: &Palette, found: Vec<(Found, crate::settings_search::Hit)>, Query: &str) -> Vec<AnyElement> {

	use crate::settings_search::{Tier, Why, groups};
	let keys: Vec<(Sub, bool)> = found.iter().map(|(F, h)| (F.sub, h.tier == Tier::Partly)).collect();
	let mut Rows: Vec<AnyElement> = Vec::new();
	let mut PartlySaid = false;
	for (Gi, G) in groups(&keys).into_iter().enumerate() {
		if G.partly && !std::mem::replace(&mut PartlySaid, true) {
			Rows.push(section(p, t!("Kısmen eşleşenler")));
		}
		Rows.push(typography::CAPTION.apply(div()).pt_2().px_1().text_color(p.text_secondary).child(path_text(G.key)).into_any_element());
		for &I in &G.rows {
			let (F, Hit) = &found[I];
			let Why = match &Hit.why {
				Why::Problem(Line) if !Line.is_empty() => Some(crate::i18n::t(Line).to_string()),
				Why::Word(w) => Some(t!("‘{x}’ ile eşleşiyor").replace("{x}", w)),
				Why::OldName(Name) if crate::settings_spec::trail_shown(env!("CARGO_PKG_VERSION"), crate::settings_spec::RENAMED_UNTIL) => Some(t!("Eski adı: ‘{x}’").replace("{x}", Name)),
				_ => None,
			};
			let (Target, q) = (F.clone(), Query.to_string());
			Rows.push(
				shell(p)
					.id(("set-found", I))
					.cursor_pointer()
					.hover(|S| S.bg(p.pressed))
					.on_click(move |_, Window, Cx| open_found(&Target, &q, Window, Cx))
					.child(
						h_flex()
							.min_h(px(52.))
							.px_4()
							.py_2()
							.gap_4()
							.items_center()
							.child(
								v_flex()
									.flex_1()
									.min_w_0()
									.gap_0p5()
									.child(div().min_w_0().whitespace_normal().text_sm().child(marked_text(&F.title, Query)))
									.children(F.desc.as_deref().map(|D| div().min_w_0().whitespace_normal().text_xs().text_color(p.text_secondary).child(marked_text(D, Query))))
									.children(Why.map(|w| div().min_w_0().whitespace_normal().text_xs().italic().text_color(p.text_secondary).child(w))),
							)
							.child(Icon::new(L::ChevronRight).size(icon::SM).text_color(p.text_secondary)),
					)
					.into_any_element(),
			);
		}
		if let (true, Some(First)) = (G.more > 0, G.first_hidden) {
			let (Target, q) = (found[First].0.clone(), Query.to_string());
			Rows.push(
				div()
					.id(("set-found-more", Gi))
					.px_1()
					.py_1()
					.cursor_pointer()
					.text_xs()
					.text_color(p.text_secondary)
					.hover(|S| S.text_color(p.text))
					.on_click(move |_, Window, Cx| open_found(&Target, &q, Window, Cx))
					.child(t!("Bu sayfada {n} ayar daha").replace("{n}", &G.more.to_string()))
					.into_any_element(),
			);
		}
	}
	Rows

}

fn no_results(p: &Palette, All: &[Found], Query: &str) -> Vec<AnyElement> {

	let mut Rows: Vec<AnyElement> = vec![div().pt_4().pb_2().text_sm().text_color(p.text_secondary).child(t!("‘{x}’ ile eşleşen ayar yok.").replace("{x}", Query)).into_any_element()];
	let mut Seen = HashSet::new();
	let All: Vec<&Found> = All.iter().filter(|F| Seen.insert((F.title.clone(), F.sub))).filter(|F| nav::on_this_system(F.sub)).collect();
	let Docs: Vec<crate::settings_search::Doc> = All.iter().map(|F| crate::settings_search::Doc { title: F.title.clone(), ..Default::default() }).collect();
	let Near = crate::settings_search::nearest(&Docs, Query, 3);
	if !Near.is_empty() {
		Rows.push(typography::CAPTION.apply(div()).px_1().text_color(p.text_secondary).child(t!("Bunu mu demek istediniz?")).into_any_element());
		for (n, I) in Near.into_iter().enumerate() {
			let (Target, q) = ((*All[I]).clone(), Query.to_string());
			Rows.push(
				shell(p)
					.id(("set-near", n))
					.cursor_pointer()
					.hover(|S| S.bg(p.pressed))
					.on_click(move |_, Window, Cx| open_found(&Target, &q, Window, Cx))
					.child(
						h_flex()
							.min_h(px(44.))
							.px_4()
							.gap_4()
							.items_center()
							.child(div().flex_1().min_w_0().whitespace_normal().text_sm().child(All[I].title.clone()))
							.child(div().flex_shrink_0().text_xs().text_color(p.text_secondary).child(path_text(All[I].sub))),
					)
					.into_any_element(),
			);
		}
	}
	let Windows: Vec<crate::quick_search::Item> = crate::settings_rows::find(&crate::quick_search::fold(Query), &|_| 0).into_iter().take(3).collect();
	if Windows.is_empty() {
		crate::settings_rows::warm();
	} else {
		Rows.push(section(p, &t!("Windows ayarlarında: ‘{x}’").replace("{x}", Query)));
		for (n, item) in Windows.into_iter().enumerate() {
			let crate::quick_search::Target::Setting { launch: Launch, .. } = item.target.clone() else { continue };
			let Id: &'static str = ["set-win-0", "set-win-1", "set-win-2"][n];
			Rows.push(link_row(p, Id, L::Settings, &item.title, (!item.detail.is_empty()).then_some(item.detail.as_str()), move |_, _| {
				let Launch = Launch.clone();
				std::thread::spawn(move || {
					if let Err(E) = crate::settings_rows::open(&Launch) {
						log::warn!("settings search: could not open a Windows setting: {E:#}");
					}
				});
			}));
		}
	}
	Rows

}

fn collect(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<Found> {

	COLLECT.with(|c| *c.borrow_mut() = Some(Vec::new()));
	for (page, _, _) in PAGES.iter().filter(|X| !sources_of(X.0).is_empty()) {
		let _ = page_parts(*page, p, S, Cx);
	}
	COLLECT.with(|c| c.borrow_mut().take()).unwrap_or_default()

}

fn old_page_of(sub: Sub) -> Option<Page> {
	PAGES.iter().map(|X| X.0).find(|&Pg| nav::from_old(Pg).sub == Some(sub))
}

thread_local! {
	static CURRENT_PART: std::cell::Cell<Option<Sub>> = const { std::cell::Cell::new(None) };
}

fn heading_repeats(Heading: &str, SubName: &str) -> bool {

	let (h, n) = (fw_core::entry::fold_case(Heading), fw_core::entry::fold_case(SubName));
	!h.is_empty() && (n.contains(&h) || h.contains(&n))

}

thread_local! {
	static PARTS: std::cell::RefCell<Vec<(usize, Sub)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn part_at(Len: usize, sub: Sub) {

	PARTS.with(|X| X.borrow_mut().push((Len, sub)));
	CURRENT_PART.with(|c| c.set(Some(sub)));
	note_as(sub);

}

pub(crate) fn note_as(sub: Sub) {
	if collecting() {
		COLLECT_AT.with(|A| A.set((sub, None)));
	}
}

const SOURCES: &[(Page, &[Sub])] = &[
	(Page::General, &[Sub::GeneralLanguage, Sub::TabsOpening, Sub::GeneralStartup, Sub::Tabs, Sub::ContextMenu, Sub::TwinPane, Sub::Scrolling, Sub::HyperMouse, Sub::GeneralSeasonal]),
	(Page::Actions, &[Sub::Shortcuts, Sub::ShortcutsGlobal]),
	(Page::Files, &[Sub::FilesView, Sub::FilesBehaviour, Sub::AppearanceBars, Sub::FilesDelete, Sub::FilesArchives, Sub::FilesCopy, Sub::FileSearch, Sub::GeneralLanguage, Sub::FilesSizes, Sub::AppearanceSidebar, Sub::Aliases]),
	(Page::Appearance, &[Sub::AppearanceTheme, Sub::AppearanceGlass, Sub::AppearanceText, Sub::AppearanceWindow, Sub::Tabs, Sub::AppearanceBars, Sub::AppearanceSidebar, Sub::FilesView, Sub::FilesPreview, Sub::AppearanceHome]),
	(Page::Advanced, &[Sub::FilesArchives, Sub::GeneralBackup, Sub::WindowsStartup, Sub::FilesCopy, Sub::FilesDelete, Sub::Performance, Sub::WindowsExplorer, Sub::Admin, Sub::WindowsDialogs, Sub::Diagnostics, Sub::Developer, Sub::Privacy]),
	(Page::Look, &[Sub::LookWindow, Sub::LookContent]),
	(Page::Speed, &[]),
	(Page::About, &[Sub::About, Sub::Updates, Sub::GeneralStartup]),
	(Page::Addons, &[Sub::Addons, Sub::AddonHyperDownload, Sub::AddonHyperTask, Sub::AddonInalterm, Sub::AddonHypersnip, Sub::AddonHyperdrive]),
	(Page::Dock, &[Sub::DockGeneral, Sub::DockLook, Sub::AppearanceGlass, Sub::DockLeft, Sub::DockMiddle, Sub::DockAltTab, Sub::DockRight]),
];

fn sources_of(page: Page) -> Vec<Sub> {
	SOURCES.iter().find(|X| X.0 == page).map_or_else(|| nav::from_old(page).sub.into_iter().collect(), |X| X.1.to_vec())
}

fn page_parts(page: Page, p: &Palette, S: &Settings, Cx: &mut App) -> Vec<(Sub, Vec<AnyElement>)> {

	let Home = nav::from_old(page).sub.unwrap_or(Sub::GeneralLanguage);
	PARTS.with(|X| X.borrow_mut().clear());
	CURRENT_PART.with(|c| c.set(Some(Home)));
	note_as(Home);
	let Rows = build_page(page, p, S, Cx);
	CURRENT_PART.with(|c| c.set(None));
	let Marks = PARTS.with(|X| std::mem::take(&mut *X.borrow_mut()));
	let mut Parts: Vec<(Sub, Vec<AnyElement>)> = vec![(Home, Vec::new())];
	let mut Next = Marks.into_iter().peekable();
	for (I, Row) in Rows.into_iter().enumerate() {
		while Next.peek().is_some_and(|M| M.0 <= I) {
			let (_, sub) = Next.next().unwrap();
			Parts.push((sub, Vec::new()));
		}
		Parts.last_mut().unwrap().1.push(Row);
	}
	Parts

}

fn build_sub(sub: Sub, p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	let mut Out = Vec::new();
	for page in PAGES.iter().map(|X| X.0).filter(|&Pg| sources_of(Pg).contains(&sub)) {
		for (Part, Rows) in page_parts(page, p, S, Cx) {
			if Part == sub {
				Out.extend(Rows);
			}
		}
	}
	Out

}

fn experimental_sub(sub: Sub) -> bool {
	old_page_of(sub).is_some_and(experimental)
}

fn build_page(page: Page, p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {
	match page {
		Page::General => general(p, S, Cx),
		Page::Appearance => appearance(p, S, Cx),
		Page::Dock => {
			let Size = crate::dock::size_slider::control(p, S, Cx);
			let Side = crate::dock::side_card::card(p, S, Cx);
			let Opacity = crate::dock_page::opacity_slider(p, S, Cx);
			if !collecting() {
				crate::dock::parts_status::poll(Cx);
			}
			crate::dock_page::page(p, S, Some(Size), Some(Side), Some(Opacity))
		}
		Page::Desktop => crate::desktop_page::page(p, S),
		Page::Layout => layout(p, S, Cx),
		Page::Files => files(p, S, Cx),
		Page::FileTypes => crate::open_rules_page::page(p, S),
		Page::Actions => actions(p, S, Cx),
		Page::Tags => tags(p, Cx),
		Page::Look => look(p, S, Cx),
		Page::Ferry => crate::ferry::page(p, S, Cx),
		Page::Search => quick_search_cards(p, S, Cx),
		Page::Addons => crate::addons_page::page(p, Cx),
		Page::Advanced => {
			let mut v = advanced(p, S, Cx);
			part_at(v.len(), Sub::Developer);
			v.push(section(p, t!("Geliştirici araçları")));
			v.extend(dev(p, S, Cx));
			part_at(v.len(), Sub::Privacy);
			v.extend(privacy(p, S, Cx));
			v
		}
		Page::Speed => crate::bench_view::page(p, Cx),
		Page::Organizer => crate::organizer::page::page(p, Cx),
		Page::About => about(p, Cx),
	}
}

pub const OPEN_PAGE_PREFIX: &str = "foldwick-settings-page:";

#[cfg(test)]
pub fn page_from_arg(Name: &str) -> Page {
	match Name {
		"speed" => Page::Speed,
		"general" => Page::General,
		"appearance" => Page::Appearance,
		"dock" => Page::Dock,
		"filetypes" => Page::FileTypes,
		"hypersearch" => Page::Search,
		"advanced" => Page::Advanced,
		"addons" => Page::Addons,
		"about" => Page::About,
		_ => Page::Look,
	}
}

pub fn open_link(Arg: &str, Cx: &mut App) {

	let (place, Title) = link_place(Arg);
	if let Some(place) = place {
		open_place(place, Cx);
	}
	ui(Cx).link = Title;

}

fn link_place(Arg: &str) -> (Option<Place>, Option<String>) {

	let Target = nav::place_from_arg(Arg);
	match Target.id.as_deref().and_then(row_of_id) {
		Some((sub, Title)) => (Some(Place::sub(sub)), Title),
		None => (Target.place, None),
	}

}

pub(crate) fn row_of_id(Id: &str) -> Option<(Sub, Option<String>)> {

	if Id == "action:speed_test" {
		return Some((Sub::Diagnostics, None));
	}
	if let Some(E) = crate::dock_page::entries().into_iter().find(|E| E.field == Id) {
		return Some((E.section.sub(), Some(E.title.to_string())));
	}
	if let Some(E) = crate::desktop_page::entries().into_iter().find(|E| E.field == Id) {
		return Some((Sub::Desktop, Some(E.title.to_string())));
	}
	let (_, Title, _) = crate::settings_spec::LABELS.iter().find(|(F, ..)| *F == Id)?;
	let sub = crate::settings_reset::sub_of_field(Id)?;
	Some((sub, Some(crate::i18n::t(Title).to_string())))

}

fn mark_link(p: &Palette, Window: &mut Window, Cx: &mut App) {

	let Some(Title) = ui(Cx).link.take() else {
		return;
	};
	let S = Cx.global::<Settings>().clone();
	let found: Vec<Found> = collect(p, &S, Cx).into_iter().filter(|F| F.title == Title).collect();
	let At = ui(Cx).at;
	if let Some(F) = found.iter().find(|F| Some(F.sub) == At.sub).or(found.first()) {
		open_place(Place::sub(F.sub), Cx);
		if let Some(K) = F.expander {
			ui(Cx).open.insert(K);
		}
	}
	mark_found(Title, Window, Cx);

}

pub fn open_page(page: Page, Cx: &mut App) {
	open_place(nav::from_old(page), Cx);
}

#[cfg(windows)]
pub(crate) fn open_addons(Window: &mut Window, Cx: &mut App) {

	open_page(Page::Addons, Cx);
	if let Some(search) = ui(Cx).search.clone() {
		search.update(Cx, |S, Cx| S.set_value("", Window, Cx));
	}
	PAGE_SCROLL.with(|S| {
		if let Some(Scroll) = S.borrow().as_ref() {
			Scroll.set_offset(Point::default());
		}
	});

}

pub(crate) fn set_filter(Filter: Option<crate::settings_changed::Filter>, page: Option<Sub>, Cx: &mut App) {

	let U = ui(Cx);
	U.filter = Filter;
	U.filter_page = Filter.and(page);
	U.result_for = None;
	PAGE_SCROLL.with(|S| {
		if let Some(Scroll) = S.borrow().as_ref() {
			Scroll.set_offset(Point::default());
		}
	});

}

pub fn open_place(place: Place, Cx: &mut App) {

	let From = (ui(Cx).at, PAGE_SCROLL.with(|S| S.borrow().as_ref().map_or(px(0.), |S| S.offset().y)));
	show_place(place, Cx);
	let U = ui(Cx);
	if U.at != From.0 {
		remember(&mut U.trail, From);
	}

}

fn remember(Trail: &mut Vec<(Place, Pixels)>, page: (Place, Pixels)) {

	if Trail.len() == 64usize {
		Trail.remove(0);
	}
	Trail.push(page);

}

fn show_place(place: Place, Cx: &mut App) {

	if ui(Cx).query_now.is_empty() {
		let U = ui(Cx);
		U.filter = None;
		U.filter_page = None;
	}
	let place = match place.sub {
		Some(sub) if !nav::on_this_system(sub) && !waits_for_addons(sub, Cx) => Place::cat(place.cat),
		None => Place::cat(place.cat),
		_ => place,
	};
	if ui(Cx).at != place {
		DESC_OPEN.with(|O| O.borrow_mut().clear());
		PAGE_SCROLL.with(|S| {
			if let Some(Scroll) = S.borrow().as_ref() {
				Scroll.set_offset(Point::default());
			}
		});
		ui(Cx).focus_search = place.sub == Some(Sub::Overview);
		if let Some(Addr) = place.sub.map(address_of) {
			if Cx.try_global::<Settings>().is_some_and(|S| S.settings_page != Addr) {
				Cx.defer(move |Cx| settings::update(Cx, |S| S.settings_page = Addr));
			}
		}
	}
	ui(Cx).at = place;
	ui(Cx).open_cats.insert(place.cat);
	ui(Cx).shortcut_box = None;

}

pub(crate) fn entered(Cx: &mut App) {

	ui(Cx).shortcut_box = None;
	ui(Cx).trail.clear();

}

fn address_of(sub: Sub) -> String {
	crate::settings_spec::Page::ALL
		.iter()
		.find(|p| nav::drawn_on(**p) == sub)
		.map_or_else(|| format!("{}/{}", nav::arg_of_cat(nav::cat_of(sub)), nav::arg_of(sub)), |p| p.address().to_string())
}

fn waits_for_addons(sub: Sub, Cx: &mut App) -> bool {

	let Waits = crate::addons_page::id_of_page(sub).is_some() && !crate::addons_page::pages_known();
	if Waits {
		crate::addons_page::watch_pages(Cx);
	}
	Waits

}

fn shows_page(Query: &str, ResultFor: Option<&str>) -> bool {
	Query.is_empty() || ResultFor == Some(Query)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackStep {
	Results,
	Before,
	Leave,
}

fn back_step(Query: &str, ResultFor: Option<&str>, Walked: bool) -> BackStep {

	if !Query.is_empty() {
		return if ResultFor == Some(Query) { BackStep::Results } else { BackStep::Leave };
	}
	if Walked { BackStep::Before } else { BackStep::Leave }

}

fn result_for_now(Query: &str, ResultFor: Option<&str>) -> Option<String> {
	if Query.is_empty() { None } else { ResultFor.map(str::to_string) }
}

fn show_results(Cx: &mut App) {

	ui(Cx).result_for = None;
	PAGE_SCROLL.with(|S| {
		if let Some(Scroll) = S.borrow().as_ref() {
			Scroll.set_offset(Point::default());
		}
	});

}

fn shows_results_again(Ev: &fw_ui::input::InputEvent) -> bool {

	use fw_ui::input::InputEvent;
	matches!(Ev, InputEvent::PressEnter { .. } | InputEvent::Focus)

}

pub(crate) fn can_go_back(Cx: &App) -> bool {
	Cx.try_global::<Ui>().is_some_and(|U| back_step(&U.query_now, U.result_for.as_deref(), !U.trail.is_empty()) != BackStep::Leave)
}

pub fn go_up(Cx: &mut App) -> bool {

	let Step = { let U = ui(Cx); back_step(&U.query_now, U.result_for.as_deref(), !U.trail.is_empty()) };
	match Step {
		BackStep::Results => show_results(Cx),
		BackStep::Before => {
			let Some((place, Y)) = ui(Cx).trail.pop() else { return false };
			show_place(place, Cx);
			PAGE_SCROLL.with(|S| {
				if let Some(Scroll) = S.borrow().as_ref() {
					Scroll.set_offset(point(px(0.), Y));
				}
			});
		}
		BackStep::Leave => return false,
	}
	true

}

pub(crate) fn switch(Id: impl Into<ElementId>, p: &Palette, On: bool, Toggle: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {

	let Id: ElementId = Id.into();
	let Track: AnyElement = if p.liquid {
		crate::liquid::switch_track(Id, p, On, false, Toggle)
	} else {
		let Knob = if On { p.accent_text } else { p.text_secondary };
		h_flex()
			.id(Id)
			.w(px(40.))
			.h(px(20.))
			.px(px(3.))
			.items_center()
			.rounded_full()
			.border_1()
			.tab_index(0)
			.when(On, |D| D.bg(p.accent).border_color(p.accent).justify_end())
			.when(!On, |D| D.border_color(p.text_secondary).hover(|S| S.bg(p.hover)))
			.child(div().size(px(12.)).rounded_full().bg(Knob))
			.on_click(move |_, Window, Cx| Toggle(Window, Cx))
			.into_any_element()
	};
	h_flex()
		.gap_3()
		.items_center()
		.child(
			v_flex()
				.items_end()
				.text_sm()
				.text_color(p.text_secondary)
				.whitespace_nowrap()
				.child(if On { t!("Açık") } else { t!("Kapalı") })
				.child(div().h(px(0.)).overflow_hidden().invisible().child(if On { t!("Kapalı") } else { t!("Açık") })),
		)
		.child(Track)
		.into_any_element()

}

pub(crate) fn sw(Id: &'static str, p: &Palette, On: bool, Set: fn(&mut Settings, bool)) -> AnyElement {
	switch(Id, p, On, move |_, Cx| settings::update(Cx, |S| Set(S, !On)))
}

fn size_steps<const N: usize>(Px: [f32; N], Default: u8) -> Vec<(u8, String)> {
	(0..N as u8)
		.map(|I| {
			let mut Label = format!("{} px", Px[I as usize] as u32);
			if I == Default {
				Label = format!("{Label} ({})", t!("varsayılan"));
			}
			(I, Label)
		})
		.collect()
}

pub(crate) fn dropdown<T: Copy + PartialEq + 'static>(Id: &'static str, p: &Palette, Current: T, Options: Vec<(T, String)>, Set: fn(&mut Settings, T)) -> AnyElement {
	dropdown_with_disabled(Id, p, Current, Options, |_| false, Set)
}

pub(crate) fn dropdown_then<T: Copy + PartialEq + 'static>(Id: &'static str, p: &Palette, Current: T, Options: Vec<(T, String)>, Set: fn(&mut Settings, T), Then: impl Fn(T, &mut App) + Copy + 'static) -> AnyElement {

	let Label = Options.iter().find(|(v, _)| *v == Current).map(|(_, L)| L.clone()).unwrap_or_default();
	select_box(Id, p, Label, move |_| {
		Options
			.iter()
			.map(|(v, L)| {
				let v = *v;
				Choice::new(L.clone(), v == Current, move |_, Cx| {
					Then(v, Cx);
					settings::update(Cx, |S| Set(S, v));
				})
			})
			.collect()
	})

}

pub(crate) fn dropdown_with_disabled<T: Copy + PartialEq + 'static>(
	Id: &'static str,
	p: &Palette,
	Current: T,
	Options: Vec<(T, String)>,
	IsDisabled: impl Fn(T) -> bool + Copy + 'static,
	Set: fn(&mut Settings, T),
) -> AnyElement {

	let Label = Options.iter().find(|(v, _)| *v == Current).map(|(_, L)| L.clone()).unwrap_or_default();
	select_box(Id, p, Label, move |_| {
		Options
			.iter()
			.map(|(v, L)| {
				let v = *v;
				let Disabled = IsDisabled(v);
				Choice::new(L.clone(), v == Current, move |_, Cx| {
					if !Disabled {
						settings::update(Cx, |S| Set(S, v));
					}
				})
				.disabled(Disabled)
			})
			.collect()
	})

}

fn icon_pack_dropdown(p: &Palette) -> AnyElement {

	let Current = settings::icon_theme_pack();
	let Label: SharedString = if Current.is_empty() {
		t!("Yerel (varsayılan)").into()
	} else {
		Current.clone().into()
	};
	select_box("icon-theme-pack", p, Label, move |_| {
		crate::icon_theme::refresh_packs();
		let NoneLabel: SharedString = t!("Yerel (varsayılan)").into();
		let mut Out = vec![Choice::new(NoneLabel, Current.is_empty(), |_, Cx| {
			settings::update(Cx, |S| {
				S.icon_theme = IconThemePref::Windows;
				S.icon_theme_pack.clear();
			});
		})];
		for Name in crate::icon_theme::available_packs() {
			let Selected = Name == Current;
			let Pack = Name.clone();
			Out.push(Choice::new(Name, Selected, move |_, Cx| {
				settings::update(Cx, |S| {
					S.icon_theme = IconThemePref::Freedesktop;
					S.icon_theme_pack = Pack.clone();
				});
			}));
		}
		Out
	})

}

fn open_icon_themes_folder(Window: &mut Window, Cx: &mut App) {
	if let Some(D) = settings::app_dir() {
		let D = D.join("icon-themes");
		let _ = std::fs::create_dir_all(&D);
		Window.dispatch_action(Box::new(crate::actions::OpenIconThemesFolder), Cx);
	}
}

fn icon_variant_dropdown(p: &Palette) -> Option<AnyElement> {

	let Current = settings::icon_theme_pack();
	let Variants = crate::icon_theme::theme_variants(&Current);
	if Variants.len() < 2 {
		return None;
	}
	let SelectedLabel: SharedString = Variants
		.iter()
		.find(|(_, Pack)| Pack == &Current)
		.map(|(Label, _)| Label.clone())
		.unwrap_or_else(|| Current.clone())
		.into();
	let Label: SharedString = format!("{}: {}", t!("Varyasyon"), SelectedLabel).into();
	Some(select_box("icon-theme-variant", p, Label, move |_| {
		crate::icon_theme::refresh_packs();
		Variants
			.iter()
			.map(|(Label, Pack)| {
				let Selected = Pack == &Current;
				let Pack = Pack.clone();
				let Label: SharedString = Label.clone().into();
				Choice::new(Label, Selected, move |_, Cx| {
					settings::update(Cx, |S| {
						S.icon_theme = IconThemePref::Freedesktop;
						S.icon_theme_pack = Pack.clone();
					});
				})
			})
			.collect()
	}))

}

pub(crate) fn button(Id: impl Into<ElementId>, p: &Palette, Label: impl Into<SharedString>, Run: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
	div()
		.id(Id)
		.h(px(32.))
		.px_4()
		.flex()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.bg(p.hover)
		.border_1()
		.border_color(p.border)
		.text_sm()
		.cursor_pointer()
		.tab_index(0)
		.hover(|S| S.bg(p.pressed))
		.active(|S| S.opacity(0.8))
		.child(Label.into())
		.on_click(move |_, Window, Cx| Run(Window, Cx))
		.into_any_element()
}

pub(crate) fn icon_button(Id: impl Into<ElementId>, p: &Palette, icon: L, Tip: impl Into<SharedString>, Run: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {

	let Tip: SharedString = Tip.into();
	let Dark = p.dark;
	let Base = div()
		.id(Id)
		.size(px(32.))
		.flex()
		.items_center()
		.justify_center()
		.cursor_pointer()
		.tab_index(0)
		.active(|S| S.opacity(0.8));
	let Styled = if p.liquid {
		Base.rounded_full()
			.bg(crate::liquid::dropdown_fill(Dark, false))
			.hover(move |S| S.bg(crate::liquid::dropdown_fill(Dark, true)))
	} else {
		Base.rounded(theme::RADIUS_SM)
			.bg(p.hover)
			.border_1()
			.border_color(p.border)
			.hover(|S| S.bg(p.pressed))
	};
	Styled
		.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
		.child(Icon::new(icon).size(icon::MD).text_color(p.text_secondary))
		.on_click(move |_, Window, Cx| Run(Window, Cx))
		.into_any_element()

}

pub(crate) const WORDS_MIN: f32 = 120.0;

pub(crate) fn beside(Control: AnyElement) -> Div {
	h_flex().flex_shrink_0().max_w_full().ml_auto().child(Control)
}

pub(crate) fn card_body(p: &Palette, icon: L, Title: SharedString, Desc: Option<SharedString>, Control: Option<AnyElement>) -> Div {
	card_body_marked(p, icon, Title, false, Desc, Control)
}

pub(crate) fn card_body_marked(p: &Palette, icon: L, Title: SharedString, Experimental: bool, Desc: Option<SharedString>, Control: Option<AnyElement>) -> Div {

	note_setting_marked(&Title, Desc.as_deref(), Experimental);
	let Marked = Title.clone();
	let Row = h_flex()
		.min_h(px(64.))
		.px(space::LG)
		.py(space::MD)
		.gap_x(space::LG)
		.gap_y(space::SM)
		.items_center()
		.flex_wrap()
		.child(
			h_flex()
				.flex_1()
				.min_w(px(WORDS_MIN + 34.))
				.gap(space::LG)
				.items_center()
				.child(Icon::new(icon).size(icon::LG).text_color(p.text))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.gap(space::XXS)
						.child(
							h_flex()
								.gap_2()
								.items_center()
								.child(typography::BODY.apply(div()).when(!crate::i18n::active().is_rtl(), |D| D.flex_1()).min_w_0().whitespace_normal().child(Title.clone()))
								.when(crate::settings_overview::is_new_title(&Title), |r| r.child(div().flex_shrink_0().size(px(6.)).rounded_full().bg(p.accent)))
								.when(Experimental, |r| r.child(experimental_pill(p))),
						)
						.children(Desc.map(|D| desc_view(p, Title.clone(), D))),
				),
		)
		.children(Control.map(beside));
	found_mark(&Marked, p, Row)

}

pub(crate) fn shell(p: &Palette) -> Div {
	v_flex().w_full().rounded(theme::RADIUS).bg(p.hover).border(tokens::BORDER).border_color(p.border)
}

pub(crate) fn card(p: &Palette, icon: L, Title: &str, Desc: Option<&str>, Control: AnyElement) -> AnyElement {
	shell(p)
		.child(card_body(p, icon, Title.to_string().into(), Desc.map(|D| D.to_string().into()), Some(Control)))
		.into_any_element()
}

fn disk_kind_name(kind: fw_win::drives::DiskKind) -> &'static str {

	use fw_win::drives::DiskKind::*;
	match kind {
		Hdd => t!("Sabit disk (HDD)"),
		SataSsd => t!("SATA SSD"),
		NvmeSsd => t!("NVMe SSD"),
		DramlessSsd => t!("DRAM'siz NVMe SSD"),
		UsbStick => t!("USB bellek, hafıza kartı"),
		Network => t!("Ağ"),
		Unknown => t!("Bilinmiyor"),
	}

}

fn disk_kind_warning(Detected: fw_win::drives::DiskKind, Chosen: fw_win::drives::DiskKind) -> Option<&'static str> {

	use fw_win::drives::DiskKind::*;
	if Detected == Chosen || Detected == Unknown {
		return None;
	}
	Some(match (Detected, Chosen) {
		(Hdd, _) => t!("Windows bunu dönen bir disk olarak bildiriyor: aynı anda birden çok dosya kopyalamak kafayı dosyalar arasında gezdirir ve kopyaları çok yavaşlatabilir."),
		(DramlessSsd, NvmeSsd) => t!("Windows bunu DRAM'siz bir SSD olarak bildiriyor: büyük kopyalarda diskin önbelleği dolunca hız düşebilir."),
		(_, Hdd) => t!("Windows bunu dönen bir disk olarak bildirmiyor: dosyalar tek tek kopyalanır, kopyalar gereğinden yavaş olur."),
		_ => t!("Windows bu sürücüyü başka bir tür olarak bildiriyor; kopyalama hızı seçtiğiniz türe göre ayarlanır."),
	})

}

fn detected_disks() -> Vec<(String, String, fw_win::drives::DiskKind)> {

	use std::sync::Mutex;
	use std::time::{Duration, Instant};
	static SEEN: Mutex<Option<(Instant, Vec<(String, String, fw_win::drives::DiskKind)>)>> = Mutex::new(None);
	let mut Seen = SEEN.lock().unwrap_or_else(|E| E.into_inner());
	if let Some((When, List)) = Seen.as_ref()
		&& When.elapsed() < Duration::from_secs(60)
	{
		return List.clone();
	}
	let List: Vec<(String, String, fw_win::drives::DiskKind)> = fw_win::drives::list_drives()
		.into_iter()
		.filter(|D| matches!(D.kind, fw_win::drives::DriveKind::Fixed | fw_win::drives::DriveKind::Removable))
		.map(|D| {
			let Info = fw_win::drives::disk_info(&D.root);
			let Name = Info.model.clone().unwrap_or_else(|| D.label.clone());
			(format!("{}:", D.letter.to_ascii_uppercase()), Name, fw_win::drives::kind_from(&Info))
		})
		.collect();
	*Seen = Some((Instant::now(), List.clone()));
	List

}

fn disk_kinds(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let Chosen = S.copy_disk_kinds.clone();
	let Pp = *p;
	expander(
		"disk-kinds",
		p,
		L::HardDrive,
		t!("Kopyalamada disk türleri"),
		Some(t!("Kopyalama motoru her sürücüde aynı anda kaç dosya kopyalayacağını diskin türüne göre seçer: dönen diskte tek tek, SSD'de birçoğunu birden. Otomatik, Windows'un bildirdiğini kullanır.")),
		None,
		move || {
			detected_disks()
				.into_iter()
				.map(|(Drive, Model, Detected)| {
					let Current = Chosen.get(&Drive).copied();
					let Label: SharedString = match Current {
						None => format!("{} ({})", t!("Otomatik"), disk_kind_name(Detected)).into(),
						Some(K) => disk_kind_name(K).into(),
					};
					let Key = Drive.clone();
					let Picker = select_box(SharedString::from(format!("disk-kind-{Drive}")), &Pp, Label, move |_| {
						let mut Out = vec![{
							let Key = Key.clone();
							Choice::new(format!("{} ({})", t!("Otomatik"), disk_kind_name(Detected)), Current.is_none(), move |_, Cx| {
								let Key = Key.clone();
								settings::update(Cx, move |S| {
									S.copy_disk_kinds.remove(&Key);
								})
							})
						}];
						for kind in fw_win::drives::DiskKind::CHOICES {
							let Key = Key.clone();
							Out.push(Choice::new(disk_kind_name(kind).to_string(), Current == Some(kind), move |_, Cx| {
								let Key = Key.clone();
								settings::update(Cx, move |S| {
									S.copy_disk_kinds.insert(Key, kind);
								})
							}));
						}
						Out
					});
					let mut Desc = format!("{Model} · {}: {}", t!("Windows'un bildirdiği"), disk_kind_name(Detected));
					if let Some(w) = Current.and_then(|c| disk_kind_warning(Detected, c)) {
						Desc = format!("{Desc}\n⚠ {w}");
					}
					card(&Pp, L::HardDrive, &Drive, Some(&Desc), Picker)
				})
				.collect()
		},
		Cx,
	)

}

fn expander(Key: &'static str, p: &Palette, icon: L, Title: &str, Desc: Option<&str>, Control: Option<AnyElement>, Children: impl FnOnce() -> Vec<AnyElement>, Cx: &mut App) -> AnyElement {

	let Open = ui(Cx).open.contains(Key);
	let Body = expander_head(Key, p, icon, Title, Desc, Control, Open);
	let Kids = if Open || collecting() { Some(expander_kids(Key, Children)) } else { None };
	shell(p).child(Body).when_some(Kids.filter(|_| Open), |D, Kids| D.child(div().h(px(1.)).bg(p.divider)).child(v_flex().py_1().children(Kids))).into_any_element()

}

fn expander_head(Key: &'static str, p: &Palette, icon: L, Title: &str, Desc: Option<&str>, Control: Option<AnyElement>, Open: bool) -> Stateful<Div> {

	let Chevron = div()
		.id(SharedString::from(format!("exp-chev-{Key}")))
		.size(px(28.))
		.flex()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.child(Icon::new(if Open { L::ChevronUp } else { L::ChevronDown }).size(icon::SM));
	let Control = Control.map(|c| div().on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation()).child(c));
	let HeaderControl = h_flex().gap_2().items_center().children(Control).child(Chevron).into_any_element();
	div()
		.id(SharedString::from(format!("exp-head-{Key}")))
		.rounded(theme::RADIUS)
		.cursor_pointer()
		.hover(|S| S.bg(p.pressed))
		.on_click(move |_, Window, Cx| {
			let U = ui(Cx);
			if !U.open.remove(Key) {
				U.open.insert(Key);
			}
			Window.refresh();
		})
		.child(card_body(p, icon, Title.to_string().into(), Desc.map(|D| D.to_string().into()), Some(HeaderControl)))

}

fn expander_kids<T>(Key: &'static str, Children: impl FnOnce() -> T) -> T {

	let At = COLLECT_AT.with(|A| A.get());
	COLLECT_AT.with(|A| A.set((At.0, Some(Key))));
	let Kids = Children();
	COLLECT_AT.with(|A| A.set(At));
	Kids

}

pub(crate) struct Kid {
	row: AnyElement,
	needs_parent: bool,
}

impl Kid {
	pub(crate) fn of(Row: AnyElement) -> Self {
		Self { row: Row, needs_parent: true }
	}

	pub(crate) fn free(Row: AnyElement) -> Self {
		Self { row: Row, needs_parent: false }
	}
}

pub(crate) fn inert_row(Row: AnyElement) -> AnyElement {
	div()
		.relative()
		.capture_key_down(|E, _, Cx| {
			if control_key(&E.keystroke) {
				Cx.stop_propagation();
			}
		})
		.capture_key_up(|E, _, Cx| {
			if control_key(&E.keystroke) {
				Cx.stop_propagation();
			}
		})
		.child(div().opacity(0.55).child(Row))
		.child(div().absolute().top_0().left_0().size_full().occlude())
		.into_any_element()
}

fn control_key(K: &Keystroke) -> bool {
	matches!(K.key.as_str(), "enter" | "space" | "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown")
}

pub(crate) fn turn_on_line(p: &Palette, Id: impl Into<ElementId>, Indent: f32, Text: impl Into<SharedString>, Label: &str, TurnOn: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
	h_flex()
		.pl(px(Indent))
		.pr_4()
		.py_2()
		.gap_x_3()
		.gap_y_1()
		.items_center()
		.flex_wrap()
		.child(typography::CAPTION.apply(div()).flex_1().min_w(px(WORDS_MIN)).whitespace_normal().text_color(p.text_secondary).child(Text.into()))
		.child(button(Id, p, Label.to_string(), TurnOn))
		.into_any_element()
}

pub(crate) fn needs_on(p: &Palette, Id: impl Into<ElementId>, Met: bool, Title: &str, Row: AnyElement, TurnOn: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {

	if Met {
		return Row;
	}
	let Text = t!("Bunu kullanmak için önce “{x}” ayarını açın.").replace("{x}", Title);
	v_flex().child(inert_row(Row)).child(turn_on_line(p, Id, 50., Text, t!("Şimdi aç"), TurnOn)).into_any_element()

}

pub(crate) fn inert_with_line(p: &Palette, Indent: f32, Text: impl Into<SharedString>, Row: AnyElement) -> AnyElement {
	v_flex().child(inert_row(Row)).child(div().pl(px(Indent)).pr_4().pb_2().child(typography::CAPTION.apply(div()).whitespace_normal().text_color(p.text_secondary).child(Text.into()))).into_any_element()
}

fn turn_on_to_use(Title: &str) -> String {
	t!("Bunları kullanmak için önce “{x}” ayarını açın.").replace("{x}", Title)
}

fn open_once(Key: &'static str, Cx: &mut App) {

	let U = ui(Cx);
	if U.opened_by_switch.insert(Key) {
		U.open.insert(Key);
	}

}

#[allow(clippy::too_many_arguments)]
pub(crate) fn toggle_expander(Key: &'static str, p: &Palette, icon: L, Title: &str, Desc: Option<&str>, On: bool, Set: fn(&mut Settings, bool), Children: impl FnOnce() -> Vec<Kid>, Cx: &mut App) -> AnyElement {

	let Control = switch(SharedString::from(format!("exp-sw-{Key}")), p, On, move |_, Cx| {
		if !On {
			open_once(Key, Cx);
		}
		settings::update(Cx, |S| Set(S, !On));
	});
	let Line = turn_on_to_use(Title);
	need_expander(Key, p, icon, Title, Desc, Control, On, Line, t!("Şimdi aç"), move |_, Cx| settings::update(Cx, |S| Set(S, true)), Children, Cx)

}

#[allow(clippy::too_many_arguments)]
pub(crate) fn need_expander(
	Key: &'static str,
	p: &Palette,
	icon: L,
	Title: &str,
	Desc: Option<&str>,
	Control: AnyElement,
	Met: bool,
	Line: String,
	Label: &str,
	TurnOn: impl Fn(&mut Window, &mut App) + 'static,
	Children: impl FnOnce() -> Vec<Kid>,
	Cx: &mut App,
) -> AnyElement {

	let Open = ui(Cx).open.contains(Key);
	let Body = expander_head(Key, p, icon, Title, Desc, Some(Control), Open);
	let Kids = expander_kids(Key, Children);
	if !Open {
		return shell(p).child(Body).into_any_element();
	}
	let mut Rows = Vec::with_capacity(Kids.len() + 1);
	if !Met && Kids.iter().any(|K| K.needs_parent) {
		Rows.push(turn_on_line(p, SharedString::from(format!("exp-on-{Key}")), 56., Line, Label, TurnOn));
	}
	Rows.extend(Kids.into_iter().map(|K| if !Met && K.needs_parent { inert_row(K.row) } else { K.row }));
	shell(p).child(Body).child(div().h(px(1.)).bg(p.divider)).child(v_flex().py_1().children(Rows)).into_any_element()

}

pub(crate) fn sub(p: &Palette, Title: &str, Desc: Option<&str>, Control: AnyElement) -> AnyElement {

	note_setting(Title, Desc);
	let Row = h_flex()
		.min_h(px(48.))
		.pl(px(56.))
		.pr_4()
		.py_2()
		.gap_x_4()
		.gap_y_2()
		.items_center()
		.flex_wrap()
		.child(
			v_flex()
				.flex_1()
				.min_w(px(WORDS_MIN))
				.child(div().min_w_0().whitespace_normal().text_sm().child(Title.to_string()))
				.children(Desc.map(|D| desc_view(p, SharedString::new(Title), SharedString::new(D)))),
		)
		.child(beside(Control));
	found_mark(Title, p, Row).into_any_element()

}

fn sub_icon(p: &Palette, icon: L, Title: &str, Desc: Option<&str>, Control: AnyElement) -> AnyElement {

	note_setting(Title, Desc);
	let Row = h_flex()
		.min_h(px(48.))
		.pl(px(30.))
		.pr_4()
		.py_2()
		.gap_x_4()
		.gap_y_2()
		.items_center()
		.flex_wrap()
		.child(div().w(px(16.)).flex_shrink_0().child(Icon::new(icon).size(icon::MD).text_color(p.text_secondary)))
		.child(
			v_flex()
				.flex_1()
				.min_w(px(WORDS_MIN))
				.child(div().min_w_0().whitespace_normal().text_sm().child(Title.to_string()))
				.children(Desc.map(|D| desc_view(p, SharedString::new(Title), SharedString::new(D)))),
		)
		.child(beside(Control));
	found_mark(Title, p, Row).into_any_element()

}

fn toolbar_icon_of(Key: &str) -> L {
	match Key {
		"new" => L::CirclePlus,
		"newfolder" => L::FolderPlus,
		"cut" => L::Scissors,
		"copy" => L::Copy,
		"paste" => L::ClipboardPaste,
		"rename" => L::TextCursorInput,
		"share" => L::Share2,
		"ferry" => L::Send,
		"rotateleft" => L::RotateCcwSquare,
		"rotateright" => L::RotateCwSquare,
		"delete" => L::Trash,
		"props" => L::Wrench,
		"edit" => L::FilePen,
		"terminal" => L::SquareTerminal,
		"terminaladmin" => L::ShieldCheck,
		"hidden" => L::Eye,
		"extensions" => L::FileType,
		"dual" => L::Columns2,
		"shelf" => L::Inbox,
		"refresh" => L::RotateCw,
		"undo" => L::Undo2,
		"redo" => L::Redo2,
		"selectall" => L::SquareCheck,
		"selectnone" => L::Square,
		"invertsel" => L::ArrowLeftRight,
		"selectsame" => L::Files,
		"compress" => L::Archive,
		"extract" => L::FolderOutput,
		"viewdetails" => L::List,
		"viewlist" => L::TextAlignJustify,
		"viewcards" => L::LayoutList,
		"viewgrid" => L::LayoutGrid,
		"viewphotos" => L::Images,
		"viewcolumns" => L::Columns3,
		"more" => L::Ellipsis,
		"filter" => L::ListFilter,
		"sort" => L::ArrowUpDown,
		"view" => L::LayoutGrid,
		"preview" => L::PanelRight,
		_ => L::Settings,
	}
}

pub(crate) fn section(p: &Palette, Title: &str) -> AnyElement {

	if CURRENT_PART.with(|c| c.get()).is_some_and(|sub| heading_repeats(Title, crate::i18n::t(nav::info(sub).shown_name()))) {
		return div().into_any_element();
	}
	group_heading(p, Title)

}

fn group_heading(p: &Palette, Title: &str) -> AnyElement {
	typography::LABEL.apply(div()).pt_5().pb(space::XS).text_color(p.text).child(Title.to_string()).into_any_element()
}

fn link_row(p: &Palette, Id: &'static str, icon: L, Title: &str, Desc: Option<&str>, Run: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
	shell(p)
		.id(Id)
		.hover(|S| S.bg(p.pressed))
		.on_click(move |_, Window, Cx| Run(Window, Cx))
		.child(card_body(
			p,
			icon,
			Title.to_string().into(),
			Desc.map(|D| D.to_string().into()),
			Some(Icon::new(L::SquareArrowOutUpRight).size(icon::SM).text_color(p.text_secondary).into_any_element()),
		))
		.into_any_element()
}

fn shown_title(sub: Sub) -> String {

	let Name = crate::i18n::t(nav::info(sub).shown_name());
	if experimental_sub(sub) { format!("{Name} ({})", t!("deneysel")) } else { Name.to_string() }

}

fn page_blurb(p: &Palette, Text: &'static str) -> AnyElement {
	div()
		.min_w_0()
		.pb(space::SM)
		.overflow_hidden()
		.whitespace_nowrap()
		.text_ellipsis()
		.text_sm()
		.text_color(p.text_secondary)
		.child(crate::i18n::t(Text))
		.into_any_element()
}

pub fn render(p: &Palette, Window: &mut Window, Cx: &mut App, LensOwner: bool, Scroll: &ScrollHandle) -> AnyElement {

	use fw_ui::input::InputState;
	mark_link(p, Window, Cx);
	crate::addons_page::watch_pages(Cx);
	if let Some(sub) = ui(Cx).at.sub.filter(|&sub| crate::addons_page::id_of_page(sub).is_some()) {
		if crate::addons_page::pages_known() && !nav::on_this_system(sub) {
			let cat = ui(Cx).at.cat;
			open_place(Place::cat(cat), Cx);
		}
	}
	let At = ui(Cx).at;
	let page = At.sub.and_then(old_page_of);
	PAGE_SCROLL.with(|h| *h.borrow_mut() = Some(Scroll.clone()));
	if page == Some(Page::Addons) {
		crate::addons_page::ensure_search(Window, Cx);
	}
	if At.sub == Some(Sub::Shortcuts) && ui(Cx).shortcut_box.is_none() {
		let E = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Ada veya tuşa göre filtrele")));
		Cx.observe(&E, |_, Cx| Cx.refresh_windows()).detach();
		ui(Cx).shortcut_box = Some(E);
	}
	let S = Cx.global::<Settings>().clone();
	crate::settings_overview::note_changes(&S, Cx);
	let search = match ui(Cx).search.clone() {
		Some(E) => E,
		None => {
			let E = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Ayarlarda ara")));
			Cx.observe(&E, |_, Cx| Cx.refresh_windows()).detach();
			Cx.subscribe(&E, |_, Ev: &fw_ui::input::InputEvent, Cx| {
				if shows_results_again(Ev) {
					show_results(Cx);
					Cx.refresh_windows();
				}
			})
			.detach();
			ui(Cx).search = Some(E.clone());
			E
		}
	};
	if std::mem::take(&mut ui(Cx).focus_search) {
		search.update(Cx, |St, Cx| St.focus(Window, Cx));
	}
	let Query = search.read(Cx).value().trim().to_string();
	{
		let U = ui(Cx);
		U.result_for = result_for_now(&Query, U.result_for.as_deref());
		U.query_now = Query.clone();
	}
	let (Filter, FilterPage) = (ui(Cx).filter, ui(Cx).filter_page);
	let PageShown = shows_page(&Query, ui(Cx).result_for.as_deref()) && !(Query.is_empty() && Filter.is_some());
	let Searchable = crate::settings_search::is_searchable(&Query);
	let Results = (!PageShown && (Searchable || Filter.is_some())).then(|| {
		let All = collect(p, &S, Cx);
		let found = if Searchable { ranked_kept(&All, &Query, Cx) } else { kept(&All).into_iter().enumerate().map(|(I, F)| (F, crate::settings_search::Hit::listed(I))).collect() };
		let found = match Filter {
			Some(F) => {
				let Titled = crate::settings_changed::titled(F, &S, FilterPage);
				found.into_iter().filter(|(X, _)| crate::settings_changed::keeps(F, X.sub, &X.title, X.experimental || experimental_sub(X.sub), Titled.as_ref())).collect()
			}
			None => found,
		};
		(All, found)
	});
	let PageChanged = FilterPage.filter(|_| !PageShown && !Searchable && Filter == Some(crate::settings_changed::Filter::Changed));
	let Counts: Option<HashMap<nav::Cat, usize>> = Results.as_ref().filter(|_| PageChanged.is_none()).map(|(_, found)| {
		let mut M = HashMap::new();
		for (F, _) in found {
			*M.entry(nav::cat_of(F.sub)).or_insert(0) += 1;
		}
		M
	});
	let Strip = nav_is_strip(ui(Cx).pane_w);
	let mut Nav = v_flex().id("settings-nav").w(px(if Strip { NAV_STRIP_W } else { NAV_W })).flex_shrink_0().h_full().overflow_y_scroll().px_3();
	Nav = if Strip { Nav.pt(rems(1.1875)) } else { Nav.pt_5() };
	let (BoxInNav, BoxInPage) = search_box_places(Strip, At.sub);
	if !Strip {
		Nav = Nav.child(typography::TITLE.apply(div()).flex_shrink_0().px(space::SM).pb(space::MD).child(t!("Ayarlar")));
	}
	if BoxInNav {
		Nav = Nav.child(crate::text_menu::search(&search, p).flex_shrink_0().mt_0p5().mb(rems(0.5625)));
	}
	let Lens = LensOwner && crate::glass::shown(crate::look::window::hwnd_of(Window));
	let LensMoving = Lens && crate::glass::lens_phase(crate::look::window::hwnd_of(Window), crate::glass::SLOT_SETTINGS) != crate::glass::LensPhase::Rest;
	let NavRow = |Selected: bool, Key: u64, h: f32| {
		h_flex()
			.h(px(h))
			.flex_shrink_0()
			.gap_3()
			.items_center()
			.relative()
			.rounded(if Lens { crate::glass::row_radius(h) } else { theme::RADIUS_SM })
			.text_sm()
			.when(Selected && !Lens, |D| D.bg(p.selection).child(theme::selection_pill(p)))
			.when(Selected && LensMoving, |D| D.child(crate::glass::lens_stand_in(p.dark, h)))
			.when(Selected && Lens, |D| D.child(crate::glass::lens_probe(crate::glass::SLOT_SETTINGS, Key)))
			.when(!Selected, |D| D.group_hover("set-nav-row", |S| S.bg(p.hover)))
	};
	enum NavRow {
		Cat(usize, Cat, L, &'static str),
		Page(&'static nav::SubInfo),
	}
	let OpenCats = ui(Cx).open_cats.clone();
	let Cats: Vec<_> = nav::CATS.iter().copied().filter(|c| !nav::subs(c.0).is_empty()).collect();
	let mut Rows: Vec<NavRow> = Vec::new();
	for (I, (cat, icon, Label)) in Cats.into_iter().enumerate() {
		Rows.push(NavRow::Cat(I, cat, icon, Label));
		let Pages = nav::subs(cat);
		if OpenCats.contains(&cat) && !Strip && Pages.len() > 1 {
			Rows.extend(Pages.into_iter().map(NavRow::Page));
		}
	}
	let Count = Rows.len();
	for (K, Entry) in Rows.into_iter().enumerate() {
		let (Row, place, Tip) = match Entry {
			NavRow::Cat(I, cat, icon, Label) => {
				let Open = cat == At.cat;
				let HasPages = nav::subs(cat).len() > 1;
				let Unfolded = OpenCats.contains(&cat);
				let Selected = Open && (Strip || !HasPages || !Unfolded);
				let Hits = Counts.as_ref().map(|c| c.get(&cat).copied().unwrap_or(0));
				let Dim = Hits == Some(0);
				let Row = NavRow(Selected, crate::glass::key_of(&("cat", I)), 36.)
					.when(!Strip, |D| D.px_3())
					.when(Strip, |D| D.justify_center())
					.child(Icon::new(icon).size(icon::MD).text_color(if Open { p.accent } else if Dim { p.text_tertiary } else { p.text_secondary }))
					.when(!Strip, |D| {
						D.child(
							h_flex()
								.flex_1()
								.min_w_0()
								.gap_2()
								.items_center()
								.child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().when(Dim, |D| D.text_color(p.text_tertiary)).child(crate::i18n::t(Label)))
								.when_some(Hits.filter(|n| *n > 0), |D, n| D.child(count_pill(p, n))),
						)
						.when(HasPages, |D| {
							let ChevronHover = p.pressed;
							D.child(
								div()
									.id(("set-nav-fold", I))
									.flex_shrink_0()
									.ml(px(-8.))
									.mr(px(-6.))
									.size(px(22.))
									.flex()
									.items_center()
									.justify_center()
									.rounded(theme::RADIUS_SM)
									.cursor_pointer()
									.hover(move |S| S.bg(ChevronHover))
									.child(Icon::new(if Unfolded { L::ChevronDown } else { L::ChevronRight }).size(icon::XS).text_color(p.text_tertiary))
									.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
									.on_click(move |_, Window, Cx| {
										Cx.stop_propagation();
										let Cats = &mut ui(Cx).open_cats;
										if !Cats.remove(&cat) {
											Cats.insert(cat);
										}
										Window.refresh();
									}),
							)
						})
					});
				(Row, Place::cat(cat), Strip.then_some(Label))
			}
			NavRow::Page(Info) => {
				let sub = Info.sub;
				let Row = NavRow(At.sub == Some(sub), crate::glass::key_of(&("page", sub)), 32.)
					.pl(px(40.))
					.pr_3()
					.child(
						h_flex()
							.min_w_0()
							.gap_2()
							.items_center()
							.child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(if At.sub == Some(sub) { p.text } else { p.text_secondary }).child(crate::i18n::t(Info.shown_name())))
							.when(experimental_sub(sub), |D| D.child(experimental_pill(p))),
					);
				(Row, Place::sub(sub), None)
			}
		};
		Nav = Nav.child(
			v_flex()
				.id(("set-nav", K))
				.flex_shrink_0()
				.group("set-nav-row")
				.pt(rems(0.0625))
				.when(K + 1 < Count, |D| D.pb(rems(0.0625)))
				.when_some(Tip, |D, Label| {
					D.tooltip(move |_, Cx| fw_ui::tooltip::label(crate::i18n::t(Label), Cx))
				})
				.on_click({
					let search = search.clone();
					move |_, Window, Cx| {
						open_place(place, Cx);
						ui(Cx).result_for = None;
						search.update(Cx, |S, Cx| S.set_value("", Window, Cx));
						Window.refresh();
					}
				})
				.child(Row),
		);
	}
	if PageShown && page == Some(Page::Ferry) {
		crate::ferry::page_seen(Window.window_handle(), Cx);
	}
	let CatName = nav::CATS.iter().find(|c| c.0 == At.cat).map(|c| crate::i18n::t(c.2)).unwrap_or_default();
	let mut path: Option<AnyElement> = None;
	let mut Blurb: Option<AnyElement> = None;
	let mut TitleChip: Option<AnyElement> = None;
	let (Title, Body): (String, Vec<AnyElement>) = if PageShown {
		match At.sub {
			None => (CatName.to_string(), Vec::new()),
			Some(sub) => {
				let Info = nav::info(sub);
				if nav::subs(At.cat).len() > 1 {
					path = Some(path_row(p, At.cat, CatName));
				}
				let Title = shown_title(sub);
				Blurb = Some(page_blurb(p, Info.blurb));
				let mut Body = Vec::new();
				if Strip && nav::subs(At.cat).len() > 1 {
					Body.push(page_pills(p, At));
				}
				if let Some(Line) = crate::settings_spec::moved_line(sub) {
					Body.push(typography::CAPTION.apply(div()).pb(space::SM).text_color(p.text_secondary).child(Line).into_any_element());
				}
				if sub != Sub::Overview {
					TitleChip = crate::settings_changed::page_chip(p, &S, &crate::look::config::get(Cx).clone(), sub, false);
				}
				if sub == Sub::Overview {
					if BoxInPage {
						Body.push(crate::text_menu::search(&search, p).w_full().into_any_element());
					}
					Body.push(crate::settings_changed::chips(p, None, None));
					Body.extend(crate::settings_overview::page(p, &S, Cx));
				} else {
					Body.extend(build_sub(sub, p, &S, Cx));
					Body.extend(related_rows(p, sub));
					Body.push(reset_card(p, sub));
				}
				(Title, Body)
			}
		}
	} else {
		let (All, found) = Results.unwrap_or_default();
		let mut Rows: Vec<AnyElement> = if BoxInPage { vec![crate::text_menu::search(&search, p).w_full().into_any_element()] } else { Vec::new() };
		if let Some(sub) = PageChanged {
			let cat = nav::cat_of(sub);
			if nav::subs(cat).len() > 1 {
				let Name = nav::CATS.iter().find(|c| c.0 == cat).map(|c| crate::i18n::t(c.2)).unwrap_or_default();
				path = Some(path_row(p, cat, Name));
			}
			Blurb = Some(page_blurb(p, nav::info(sub).blurb));
			TitleChip = crate::settings_changed::page_chip(p, &S, &crate::look::config::get(Cx).clone(), sub, true);
		} else if Searchable || Filter.is_some() {
			Rows.push(crate::settings_changed::chips(p, Filter, FilterPage));
		}
		Rows.extend(if !Searchable && Filter == Some(crate::settings_changed::Filter::Changed) {
			crate::settings_changed::view(p, &S, &crate::look::config::get(Cx).clone(), FilterPage)
		} else if !Searchable && Filter.is_none() {
			Vec::new()
		} else if found.is_empty() && Searchable {
			no_results(p, &All, &Query)
		} else if found.is_empty() {
			vec![div().pt_4().px_1().text_sm().text_color(p.text_secondary).child(t!("Burada gösterilecek ayar yok.")).into_any_element()]
		} else {
			result_rows(p, found, &Query)
		});
		let Title = match (PageChanged, Filter) {
			(Some(sub), _) => shown_title(sub),
			(None, Some(F)) if !Searchable => F.heading_on(FilterPage),
			_ => t!("Arama sonuçları").to_string(),
		};
		(Title, Rows)
	};
	h_flex()
		.size_full()
		.relative()
		.child(
			canvas(
				move |Bounds, _, Cx| {
					let w = f32::from(Bounds.size.width);
					let U = ui(Cx);
					if (U.pane_w - w).abs() > 0.5 {
						let Was = nav_is_strip(U.pane_w);
						U.pane_w = w;
						if nav_is_strip(w) != Was {
							Cx.defer(|Cx| Cx.refresh_windows());
						}
					}
				},
				|_, _, _, _| {},
			)
			.absolute()
			.top_0()
			.left_0()
			.size_full(),
		)
		.child(Nav)
		.child(
			div()
				.relative()
				.flex_1()
				.min_w_0()
				.h_full()
				.child(
					{
						let ScrollSeen = Scroll.clone();
						div().id("settings-page").size_full().overflow_y_scroll().track_scroll(Scroll).child(
							v_flex()
								.relative()
								.w_full()
								.max_w(px(980.))
								.px_6()
								.pt_5()
								.pb_8()
								.gap_2()
								.child(
									canvas(
										move |_, Window, Cx| {
											let Y = f32::from(ScrollSeen.offset().y);
											let Moved = SETTINGS_SCROLL_Y.with(|c| {
												let Prev = c.get();
												c.set(Some(Y));
												Prev.is_some_and(|p| (p - Y).abs() > 1.0)
											});
											if Moved {
												crate::select_box::close_open_for(Window.window_handle(), Cx);
											}
										},
										|_, _, _, _| {},
									)
									.absolute()
									.top_0()
									.left_0()
									.size_full(),
								)
								.children(path)
								.child(
									h_flex()
										.w_full()
										.min_w_0()
										.items_center()
										.justify_between()
										.gap_3()
										.pb(space::SM)
										.child(typography::TITLE.apply(div()).min_w_0().when(crate::i18n::active().is_rtl(), |D| D.flex()).child(Title))
										.children(TitleChip),
								)
								.children(Blurb)
								.children(Body),
						)
					},
				)
				.child(
					Scrollbar::vertical("settings-scrollbar", Scroll, ScrollbarMode::Always),
				),
		)
		.into_any_element()

}

pub(crate) fn mark_found(Title: String, Window: &mut Window, Cx: &mut App) {

	let Generation = FIND_PICKS.with(|c| {
		c.set(c.get() + 1);
		c.get()
	});
	FIND.with(|F| *F.borrow_mut() = Some(FindTarget { title: Title, scrolled: false, generation: Generation }));
	Window
		.spawn(Cx, async move |Cx| {
			Cx.background_executor().timer(find_mark_for(crate::settings::animations())).await;
			let _ = Cx.update(|Window, _| {
				FIND.with(|F| {
					let mut F = F.borrow_mut();
					if F.as_ref().is_some_and(|t| t.generation == Generation) {
						*F = None;
					}
				});
				Window.refresh();
			});
		})
		.detach();

}

fn related_rows(p: &Palette, sub: Sub) -> Vec<AnyElement> {

	let Links: Vec<_> = crate::settings_related::related(sub).iter().copied().filter(|&(To, _)| nav::on_this_system(To)).collect();
	if Links.is_empty() {
		return Vec::new();
	}
	let mut Out = vec![section(p, t!("İlgili ayarlar"))];
	for (I, &(To, Title)) in Links.iter().enumerate() {
		let Shown = crate::i18n::t(Title);
		Out.push(
			shell(p)
				.id(("settings-related", I))
				.cursor_pointer()
				.hover(|S| S.bg(p.pressed))
				.on_click(move |_, Window, Cx| {
					open_place(Place::sub(To), Cx);
					mark_found(Shown.to_string(), Window, Cx);
					Window.refresh();
				})
				.child(
					h_flex()
						.min_h(px(48.))
						.px_4()
						.py_2()
						.gap_4()
						.items_center()
						.child(Icon::new(nav::info(To).icon).size(icon::MD).text_color(p.text_secondary))
						.child(div().flex_1().min_w_0().text_sm().child(Shown))
						.child(div().flex_shrink_0().text_xs().text_color(p.text_secondary).child(path_text(To)))
						.child(Icon::new(L::ChevronRight).size(icon::SM).text_color(p.text_secondary)),
				)
				.into_any_element(),
		);
	}
	Out

}

fn reset_card(p: &Palette, sub: Sub) -> AnyElement {
	card(
		p,
		L::RotateCcw,
		t!("Bu sayfayı varsayılanlara döndür"),
		Some(t!("Bu sayfadaki ayarlar ilk kurulduğundaki değerlerine döner; diğer sayfaların ayarları ve dil aynen kalır. Etiketleriniz, sık kullanılanlarınız ve açık sekmeleriniz de kalır.")),
		button("reset-page", p, t!("Sıfırla…"), move |Window, Cx| confirm_reset(sub, Window, Cx)),
	)
}

fn reset_all_card(p: &Palette) -> AnyElement {
	card(
		p,
		L::RotateCcw,
		t!("Tüm ayarları varsayılanlara döndür"),
		Some(t!("Bütün ayarlar ilk kurulduğundaki değerlerine döner. Diliniz, etiketleriniz, sık kullanılanlarınız ve açık sekmeleriniz kalır; tekrar açılışta aynı sekmelerle açılır.")),
		button("reset-all", p, t!("Tümünü sıfırla…"), move |Window, Cx| confirm_reset_all(Window, Cx)),
	)
}

fn confirm_reset(sub: Sub, Window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Kind};
	let S = Cx.global::<Settings>().clone();
	let Changed = crate::settings_reset::changed_on(&S, sub);
	let LookChanged = if crate::settings_reset::look_fields_on(sub).is_empty() { Vec::new() } else { crate::settings_reset::look_changed_on(&LookSettings::load(), sub) };
	let Count = Changed.len() + LookChanged.len();
	let Message = if Count == 0 {
		format!(
			"{}\n\n{}",
			t!("Bu sayfada varsayılanından farklı bir ayar yok; yapılacak bir şey yok."),
			t!("Dönüş dilinize, etiketlerinize, sık kullanılanlarınıza ve sekmelerinize dokunmaz.")
		)
	} else {
		let page = crate::i18n::t(nav::info(sub).shown_name());
		let All: Vec<&'static str> = Changed.iter().chain(LookChanged.iter()).copied().collect();
		let Lines: Vec<String> = crate::settings_spec::reset_lines(&S, &All, page).into_iter().map(|L| format!("• {L}")).collect();
		format!(
			"{}\n{}\n\n{}",
			t!("Şunlar varsayılanlarına dönecek:"),
			Lines.join("\n"),
			t!("Diğer sayfaların ayarları, diliniz, etiketleriniz, sık kullanılanlarınız ve sekmeleriniz aynen kalır. Birkaç ayar ancak yeniden başlatılınca etkili olur; foldwick bunu sorar.")
		)
	};
	crate::prompt::show(
		t!("Bu sayfayı sıfırla"),
		Some(Message),
		None,
		vec![
			Button::new(t!("Sıfırla"), if Count == 0 { Kind::Normal } else { Kind::Danger }, move |_, Window, Cx| {
				let was = crate::settings_risky::win_key_on(Cx);
				if Count > 0 {
					crate::settings::update(Cx, |S| crate::settings_reset::reset_fields(S, sub));
				}
				crate::settings_risky::ask_if_win_key_turned_on(was, Window, Cx);
				if !LookChanged.is_empty() {
					reset_look_page(sub, Cx);
				}
				Window.refresh();
				Ok(())
			}),
			Button::cancel(),
		],
		Window,
		Cx,
	);

}

const LOOK_PAGES: [Sub; 2] = [Sub::LookWindow, Sub::LookContent];

fn reset_look_page(sub: Sub, Cx: &mut App) {

	let WasWide = LookSettings::load().look_system_wide;
	look_update(Cx, |L| crate::settings_reset::reset_look_fields(L, sub));
	if WasWide && !LookSettings::load().look_system_wide {
		look_starts_with_windows(false);
		crate::look::ipc::send(crate::look::ipc::Msg::Wake, true);
	}

}

fn confirm_reset_all(Window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Kind};
	let S = Cx.global::<Settings>().clone();
	let look = LookSettings::load();
	let Count = crate::settings_reset::changed_all(&S).len() + LOOK_PAGES.iter().map(|&sub| crate::settings_reset::look_changed_on(&look, sub).len()).sum::<usize>();
	let Message = if Count == 0 {
		format!(
			"{}\n\n{}",
			t!("Varsayılanından farklı bir ayar yok; yapılacak bir şey yok."),
			t!("Dönüş dilinize, etiketlerinize, sık kullanılanlarınıza ve sekmelerinize dokunmaz.")
		)
	} else {
		format!(
			"{}\n\n{}",
			format!("{} {}.", t!("Bütün ayarlar varsayılanlarına dönecek:"), Count),
			t!("Diliniz, etiketleriniz, sık kullanılanlarınız ve sekmeleriniz kalır. Birkaç ayar ancak yeniden başlatılınca etkili olur; foldwick bunu sorar.")
		)
	};
	crate::prompt::show(
		t!("Tüm ayarları sıfırla"),
		Some(Message),
		None,
		vec![
			Button::new(t!("Tümünü sıfırla"), if Count == 0 { Kind::Normal } else { Kind::Danger }, move |_, Window, Cx| {
				let was = crate::settings_risky::win_key_on(Cx);
				if Count > 0 {
					crate::settings::update(Cx, |S| crate::settings_reset::reset_all_fields(S));
					for sub in LOOK_PAGES {
						if !crate::settings_reset::look_changed_on(&LookSettings::load(), sub).is_empty() {
							reset_look_page(sub, Cx);
						}
					}
				}
				crate::settings_risky::ask_if_win_key_turned_on(was, Window, Cx);
				Window.refresh();
				Ok(())
			}),
			Button::cancel(),
		],
		Window,
		Cx,
	);

}

pub(crate) fn path_sources(sub: Sub) -> Vec<&'static str> {

	let Info = nav::info(sub);
	let mut Out: Vec<&'static str> = nav::CATS.iter().find(|c| c.0 == Info.cat).map(|c| c.2).into_iter().collect();
	if nav::subs(Info.cat).len() > 1 {
		Out.push(Info.shown_name());
	}
	Out

}

pub(crate) fn path_text(sub: Sub) -> String {

	let Info = nav::info(sub);
	let cat = nav::CATS.iter().find(|c| c.0 == Info.cat).map(|c| crate::i18n::t(c.2)).unwrap_or_default();
	if nav::subs(Info.cat).len() > 1 { format!("{cat} › {}", crate::i18n::t(Info.shown_name())) } else { cat.to_string() }

}

fn path_row(p: &Palette, cat: Cat, CatName: &str) -> AnyElement {
	h_flex()
		.id("settings-path")
		.gap_1()
		.items_center()
		.text_sm()
		.text_color(p.text_secondary)
		.cursor_pointer()
		.hover(|S| S.text_color(p.text))
		.on_click(move |_, Window, Cx| {
			open_place(Place::cat(cat), Cx);
			Window.refresh();
		})
		.child(CatName.to_string())
		.child(Icon::new(L::ChevronRight).size(icon::SM))
		.into_any_element()
}

fn page_pills(p: &Palette, At: Place) -> AnyElement {
	h_flex()
		.flex_wrap()
		.gap_1()
		.pb(space::SM)
		.children(nav::subs(At.cat).into_iter().enumerate().map(|(J, Info)| {
			let sub = Info.sub;
			let On = At.sub == Some(sub);
			div()
				.id(("set-nav-pill", J))
				.px_3()
				.py_1()
				.rounded_full()
				.text_sm()
				.cursor_pointer()
				.when(On, |D| D.bg(p.selection).text_color(p.text))
				.when(!On, |D| D.border_1().border_color(p.border).text_color(p.text_secondary).hover(|S| S.bg(p.hover)))
				.on_click(move |_, Window, Cx| {
					open_place(Place::sub(sub), Cx);
					Window.refresh();
				})
				.child(crate::i18n::t(Info.shown_name()))
		}))
		.into_any_element()
}

fn quick_search_cards(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	let Capture = crate::quick_search::CAPTURE_ACTION;
	let Waiting = crate::keymap_editor::capturing(Cx).as_deref() == Some(Capture);
	let Shown: SharedString = if Waiting { t!("Tuşlara basın…").into() } else { crate::keymap_editor::pretty(&S.quick_search_keys).into() };
	let KeysDesc = match crate::quick_search::problem() {
		Some(fw_win::hotkey::HotkeyError::Taken) if S.quick_search => t!("Bu kısayolu başka bir uygulama kullanıyor (ChatGPT, Gemini, PowerToys…): başka bir kısayol seçin"),
		Some(fw_win::hotkey::HotkeyError::Invalid) if S.quick_search => t!("Bu kısayol kullanılamıyor: Ctrl, Alt, Shift ya da Win ile bir tuş seçin"),
		_ => t!("Değiştirmek için tıklayıp yeni tuşlara basın"),
	};
	let Warn = S.quick_search && crate::quick_search::problem().is_some();
	let FileLimit = S.quick_search_file_limit();
	let mut FileLimits = vec![crate::quick_search::DEFAULT_FILE_RESULT_LIMIT, 15, 30, crate::quick_search::MAX_FILE_RESULT_LIMIT];
	if !FileLimits.contains(&FileLimit) {
		FileLimits.push(FileLimit);
		FileLimits.sort_unstable();
	}
	let Pill = div()
		.id("qs-keys")
		.px_3()
		.py_1()
		.rounded(px(4.))
		.border_1()
		.border_color(if Warn { p.danger } else { p.border })
		.text_sm()
		.cursor_pointer()
		.text_color(if Waiting { p.accent } else { p.text })
		.hover(|D| D.bg(p.pressed))
		.when(Waiting, |D| D.bg(p.selection))
		.child(Shown)
		.on_click(move |_, Window, Cx| {
			crate::keymap_editor::start(Capture.to_string(), Cx);
			Window.refresh();
		})
		.into_any_element();
	let Moved = S.quick_search_bar_moved.is_some();
	let BarPlace = div()
		.id("qs-bar-place")
		.px_3()
		.py_1()
		.rounded(px(4.))
		.border_1()
		.border_color(p.border)
		.text_sm()
		.text_color(if Moved { p.text } else { p.text_tertiary })
		.when(Moved, |D| {
			D.cursor_pointer().hover(|D| D.bg(p.pressed)).on_click(|_, Window, Cx| {
				crate::settings::update(Cx, |S| S.quick_search_bar_moved = None);
				Window.refresh();
			})
		})
		.child(t!("Sıfırla"))
		.into_any_element();
	let mut Cards = vec![
		card(
			p,
			L::Search,
			t!("HyperSearch: tek kısayolla her şeyi ara"),
			Some(if S.run_in_background {
				t!("Her yerden uygulamalar, dosyalar, klasörler, yer imleri ve web.")
			} else {
				t!("Her yerden uygulamalar, dosyalar, klasörler, yer imleri ve web. Pencere kapalıyken “Pencere kapatılınca arka planda çalışmaya devam et” gerekir.")
			}),
			sw("quick-search", p, S.quick_search, |S, v| S.quick_search = v),
		),
		card(p, L::Keyboard, t!("HyperSearch kısayolu"), Some(KeysDesc), Pill),
	];
	if cfg!(windows) && S.quick_search {
		Cards.push(card(
			p,
			L::Command,
			t!("Windows tuşu HyperSearch'ü açsın"),
			Some(t!("Windows tuşuna tek başına basmak Başlat yerine HyperSearch'ü açar. Win+E gibi kısayollar aynı kalır. foldwick çalışırken geçerlidir; tam ekran bir oyun ya da video öndeyken tuş Windows'undur.")),
			sw("qs-win-key", p, S.quick_search_win_key, |S, v| S.quick_search_win_key = v),
		));
	}
	Cards.extend([
		card(
			p,
			L::FolderSearch,
			t!("Gösterilen dosya ve klasör sayısı"),
			None,
			dropdown(
				"qs-file-limit",
				p,
				FileLimit,
				FileLimits.into_iter().map(|n| (n, n.to_string())).collect(),
				|S, v| S.quick_search_file_limit = v,
			),
		),
		card(
			p,
			L::Globe,
			t!("Web araması"),
			None,
			dropdown(
				"web-search",
				p,
				S.web_search,
				vec![
					(crate::settings::WebSearch::Google, "Google".into()),
					(crate::settings::WebSearch::Bing, "Bing".into()),
					(crate::settings::WebSearch::DuckDuckGo, "DuckDuckGo".into()),
					(crate::settings::WebSearch::Brave, "Brave Search".into()),
					(crate::settings::WebSearch::Yandex, "Yandex".into()),
				],
				|S, v| S.web_search = v,
			),
		),
		card(
			p,
			L::Bookmark,
			t!("Chrome ve Edge yer imlerini de ara"),
			Some(t!("Yer imleri bu bilgisayarda okunur, hiçbir yere gönderilmez")),
			sw("qs-bookmarks", p, S.quick_search_bookmarks, |S, v| S.quick_search_bookmarks = v),
		),
		card(
			p,
			L::Clock,
			t!("Boşken son kullanılanları göster"),
			Some(t!("Kapalıyken HyperSearch bir şey yazılana kadar boş açılır")),
			sw("qs-recent", p, S.quick_search_recent, |S, v| S.quick_search_recent = v),
		),
		card(
			p,
			L::Sparkles,
			t!("Çubuk görünümü"),
			Some(t!("HyperSearch, ekranın üst kısmında açılan, yuvarlak köşeli dar bir çubuk olur")),
			sw("qs-bar", p, S.quick_search_bar, |S, v| S.quick_search_bar = v),
		),
		card(
			p,
			L::Maximize,
			t!("Tam ekran uygulamaların üzerinde aç"),
			Some(t!("Açıkken HyperSearch, tam ekran video oynatıcılar veya tarayıcılar üzerindeyken de açılır")),
			sw("qs-allow-fullscreen", p, S.quick_search_allow_fullscreen, |S, v| S.quick_search_allow_fullscreen = v),
		),
	]);
	if S.quick_search_bar {
		Cards.push(card(p, L::Move, t!("Çubuğun yeri"), Some(t!("Çubuğu simgesinden sürükleyin; simgeye çift tıklamak onu kendi yerine döndürür")), BarPlace));
	}
	Cards

}

fn shell_off(Guard: &std::path::Path) {

	if let Err(E) = fw_win::shell_switch::set(Guard, false) {
		log::warn!("shell switch off: {E}");
	}
	if let Some(Dir) = crate::settings::app_dir() {
		std::thread::spawn(move || fw_win::desktop_colour::give_back(&Dir));
	}

}

fn shell_prompt_body(HasRuntime: bool) -> String {

	let mut Body = t!("Bir sonraki oturum açışında Explorer başlamaz; masaüstü, görev çubuğu ve Başlat foldwick'ten gelir. Deneysel: bazı Windows parçaları (bildirimler, bazı uygulamaların açılışı) eksik kalabilir. Geri dönmek için bu anahtarı kapatıp oturumu yeniden açın; oturum açarken Shift basılı tutmak da o seferlik Explorer'ı açar.").to_string();
	Body.push_str("\n\n");
	Body.push_str(t!("Şimdi bir şey değişmez: Explorer siz oturumu kapatana kadar çalışmaya devam eder. Geçmek için oturumu kapatıp yeniden açın ya da bilgisayarı yeniden başlatın."));
	if !HasRuntime {
		Body.push_str("\n\n");
		Body.push_str(t!("Uyarı: Bu Windows sürümünde ShellAppRuntime.exe yok (ör. Windows 10). Explorer olmadan Windows Ayarları, Store / UWP uygulamaları ve bazı Aç / Kaydet pencereleri çalışmaz ya da donabilir; \"Explorer'ın yerine, Dock'la\" modunu kullanmanız önerilir."));
	}
	Body

}

fn ask_shell_on(Guard: std::path::PathBuf, Window: &mut Window, Cx: &mut App, Then: impl FnOnce(&mut App) + 'static) {

	#[cfg(windows)]
	let Handle = Window.window_handle();
	let Rx = crate::prompt::pick_rich(
		t!("foldwick Windows kabuğu olsun mu?"),
		shell_prompt_body(fw_win::shell_switch::has_shell_app_runtime()),
		None,
		vec![(t!("Evet, aç").into(), crate::prompt::Kind::Primary), (t!("İptal").into(), crate::prompt::Kind::Normal)],
		Window,
		Cx,
	);
	Cx.spawn(async move |Cx| {
		if Rx.await == Ok(0) {
			let Set = fw_win::shell_switch::set(&Guard, true);
			if let Err(E) = &Set {
				log::warn!("shell switch on: {E}");
			}
			Cx.update(|Cx| {
				crate::dock_page::switch_on_for_shell(Cx);
				Then(Cx);
				Cx.refresh_windows()
			});
			#[cfg(windows)]
			if Set.is_ok() && fw_win::shell_switch::explorer_is_shell() {
				let Ask = Cx.update_window(Handle, |_, Window, Cx| {
					crate::prompt::pick_rich(
						t!("Oturumu şimdi kapatalım mı?"),
						t!("foldwick, oturumu kapatıp yeniden açtığınızda Windows kabuğu olur. Önce açık işlerinizi kaydedin.").to_string(),
						None,
						vec![(t!("Oturumu kapat").into(), crate::prompt::Kind::Primary), (t!("Sonra").into(), crate::prompt::Kind::Normal)],
						Window,
						Cx,
					)
				});
				if let Ok(Rx) = Ask
					&& Rx.await == Ok(0)
				{
					Cx.background_executor()
						.spawn(async {
							if let Err(E) = fw_win::dock::power::perform(fw_win::dock::power::Action::SignOut) {
								log::warn!("shell switch: sign out: {E:#}");
							}
						})
						.detach();
				}
			}
		}
	})
	.detach();

}

fn launch_window_card(p: &Palette, S: &Settings) -> AnyElement {
	card(
		p,
		L::AppWindow,
		t!("Başka programlardan açılan klasörler şurada açılsın"),
		Some(t!("Win+E, masaüstü, bağlantılar ve diğer programlar. Yeni sekme tek pencerede tutar; yeni pencere her klasöre kendi penceresini verir.")),
		launch_window_control(p, S),
	)
}

pub(crate) fn launch_window_control(p: &Palette, S: &Settings) -> AnyElement {
	dropdown("launch-newwin", p, S.launch_in_new_window, launch_window_choices(), |S, v| S.launch_in_new_window = v)
}

pub(crate) fn launch_window_choices() -> Vec<(bool, String)> {
	vec![(false, t!("Yeni sekmede").to_string()), (true, t!("Yeni pencerede").to_string())]
}

fn reuse_window_card(p: &Palette, S: &Settings) -> AnyElement {
	card(
		p,
		L::AppWindow,
		t!("foldwick'i yeniden başlatmak açık pencereyi öne getirsin"),
		Some(t!("Başlat menüsünden, bir kısayoldan ya da foldwick.exe ile klasör vermeden yeniden açınca, açık pencere (küçültülmüşse geri yüklenerek) öne gelir ve yeni sekme eklenmez. Yeni pencere Ctrl+N ile ya da menüden açılır.")),
		sw("reuse-window", p, S.reuse_window_on_launch, |S, v| S.reuse_window_on_launch = v),
	)
}

fn run_mode_name(M: crate::run_mode::Mode) -> &'static str {

	use crate::run_mode::Mode;
	match M {
		Mode::Beside => t!("Explorer'ın yanında"),
		Mode::Instead => t!("Explorer'ın yerine"),
		Mode::WithDock => t!("Explorer'ın yerine, Dock'la"),
		Mode::Shell => t!("Windows kabuğu (deneysel)"),
	}

}

fn run_mode_card(p: &Palette, S: &Settings) -> AnyElement {

	use crate::run_mode::Mode;
	let (Now, Facts, Guard) = run_mode_now(S);
	let Desc = match Now {
		Some(Mode::Beside) => t!("foldwick bir uygulama gibi açılır; klasörler, Win+E ve Windows'un görev çubuğu Explorer'da kalır."),
		Some(Mode::Instead) => t!("Klasörler ve Win+E foldwick'te açılır; Windows'un görev çubuğu ve masaüstü kalır. foldwick Windows'la başlar ve arka planda bekler."),
		Some(Mode::WithDock) => t!("Klasörler ve Win+E foldwick'te açılır; Windows'un görev çubuğu yerine foldwick'in Dock'u, Başlat'ı ve masaüstü gelir. Explorer arkada çalışmaya devam eder."),
		Some(Mode::Shell) => t!("Oturum açınca Explorer hiç başlamaz; masaüstü, Dock, Başlat ve klasörler foldwick'ten gelir."),
		None => t!("Şu anki anahtarlarınız bu modlardan birine uymuyor. Bir mod seçmek onları birlikte değiştirir."),
	};
	let Pp = *p;
	let Tile = move |Id: &'static str, icon: L, Name: &'static str, Line: &'static str, Selected: bool| {
		div()
			.id(Id)
			.px_3()
			.py_2p5()
			.rounded(theme::RADIUS)
			.border_1()
			.border_color(if Selected { Pp.accent } else { Pp.border })
			.when(Selected, |D| D.bg(Pp.accent.opacity(0.14)))
			.child(
				v_flex()
					.gap_1()
					.child(
						h_flex()
							.gap_2()
							.items_start()
							.child(Icon::new(icon).size(px(15.)).align_first_line().text_color(if Selected { Pp.accent } else { Pp.text }))
							.child(div().flex_1().min_w_0().text_sm().child(Name)),
					)
					.child(div().text_xs().text_color(Pp.text_secondary).child(Line)),
			)
	};
	let mut Tiles: Vec<AnyElement> = Vec::new();
	for M in Mode::ALL.into_iter().filter(|M| *M != Mode::Shell || Guard.is_some()) {
		let (Id, icon, Line) = match M {
			Mode::Beside => ("run-mode-beside", L::AppWindow, t!("Yalnızca uygulama")),
			Mode::Instead => ("run-mode-instead", L::FolderOpen, t!("Klasörler ve Win+E foldwick'te")),
			Mode::WithDock => ("run-mode-dock", L::PanelBottom, t!("Ayrıca Dock, Başlat ve masaüstü")),
			Mode::Shell => ("run-mode-shell", L::Monitor, t!("Explorer hiç başlamaz")),
		};
		let Selected = Now == Some(M);
		let Guard = Guard.clone();
		Tiles.push(
			Tile(Id, icon, run_mode_name(M), Line, Selected)
				.when(!Selected, |D| D.cursor_pointer().hover(move |St| St.bg(Pp.accent.opacity(0.06))))
				.on_click(move |_, Window, Cx| {
					if !Selected {
						choose_run_mode(M, Facts, Guard.clone(), Window, Cx);
					}
				})
				.into_any_element(),
		);
	}
	if Now.is_none() {
		Tiles.push(Tile("run-mode-custom", L::SlidersHorizontal, t!("Özel"), t!("Anahtarlar bir moda uymuyor"), true).into_any_element());
	}
	shell(p)
		.child(card_body(p, L::AppWindow, t!("foldwick nasıl çalışsın").into(), Some(Desc.into()), None))
		.child(div().grid().grid_cols(if Tiles.len() > 4 { 3 } else { 2 }).gap_2().px_4().pb_4().children(Tiles))
		.into_any_element()

}

fn run_mode_now(S: &Settings) -> (Option<crate::run_mode::Mode>, crate::run_mode::Facts, Option<std::path::PathBuf>) {

	let Guard = std::env::current_exe().ok().and_then(|E| fw_win::shell_switch::guard_next_to(&E)).filter(|_| !fw_win::package::is_packaged());
	let Facts = crate::run_mode::facts(
		S,
		crate::DEFAULT_FM.load(std::sync::atomic::Ordering::Relaxed),
		fw_win::dialogs::starts_with_windows(),
		Guard.as_ref().map(|G| fw_win::shell_switch::is_on(G)),
	);
	(crate::run_mode::mode_of(&Facts), Facts, Guard)

}

pub(crate) fn run_mode_words_now(S: &Settings, Cx: &mut App) -> Option<&'static str> {

	struct Read {
		at: std::time::Instant,
		starts_with_windows: bool,
		shell: Option<bool>,
	}
	thread_local! {
		static READ: std::cell::RefCell<Option<Read>> = const { std::cell::RefCell::new(None) };
		static READING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
	}
	let Stale = READ.with(|r| r.borrow().as_ref().is_none_or(|r| r.at.elapsed() > std::time::Duration::from_secs(2)));
	if Stale && !READING.with(|r| r.replace(true)) {
		Cx.spawn(async move |Cx| {
			let (StartsWithWindows, Shell) = Cx
				.background_executor()
				.spawn(async {
					let Guard = std::env::current_exe().ok().and_then(|E| fw_win::shell_switch::guard_next_to(&E)).filter(|_| !fw_win::package::is_packaged());
					(fw_win::dialogs::starts_with_windows(), Guard.as_ref().map(|G| fw_win::shell_switch::is_on(G)))
				})
				.await;
			READING.with(|r| r.set(false));
			let Changed = READ.with(|r| {
				let mut r = r.borrow_mut();
				let Changed = r.as_ref().is_none_or(|r| (r.starts_with_windows, r.shell) != (StartsWithWindows, Shell));
				*r = Some(Read { at: std::time::Instant::now(), starts_with_windows: StartsWithWindows, shell: Shell });
				Changed
			});
			if Changed {
				let _ = Cx.update(|Cx| Cx.refresh_windows());
			}
		})
		.detach();
	}
	let (StartsWithWindows, Shell) = READ.with(|r| r.borrow().as_ref().map(|r| (r.starts_with_windows, r.shell)))?;
	let Facts = crate::run_mode::facts(S, crate::DEFAULT_FM.load(std::sync::atomic::Ordering::Relaxed), StartsWithWindows, Shell);
	Some(crate::run_mode::mode_of(&Facts).map_or_else(|| t!("Özel"), run_mode_name))

}

fn choose_run_mode(To: crate::run_mode::Mode, Now: crate::run_mode::Facts, Guard: Option<std::path::PathBuf>, Window: &mut Window, Cx: &mut App) {

	let RunningAsShell = fw_win::shellhost::mode::detect() == fw_win::shellhost::ShellMode::Shell;
	let Plan = crate::run_mode::plan(To, &Now, RunningAsShell);
	let Apply = move |Cx: &mut App| {
		settings::update(Cx, |S| crate::run_mode::apply_settings(S, &Plan));
		let (Fm, Start) = (Plan.default_fm, Plan.start_with_windows);
		if let Some(On) = Fm {
			let Done = crate::settings_risky::default_fm(if On { crate::settings_risky::Fm::On } else { crate::settings_risky::Fm::Off });
			crate::settings_risky::refresh_after(Done, Cx);
		}
		if let (true, Ok(Exe)) = (Start.is_some(), std::env::current_exe().map(|E| fw_win::package::launch_path(&E))) {
			std::thread::spawn(move || {
				if let Some(On) = Start
					&& let Err(E) = fw_win::dialogs::set_start_with_windows(&Exe, On)
				{
					log::warn!("run mode, start with Windows: {E}");
				}
			});
		}
		Cx.refresh_windows();
	};
	match (Plan.shell, Guard) {
		(Some(true), Some(G)) => ask_shell_on(G, Window, Cx, Apply),
		(Some(false), Some(G)) => {
			shell_off(&G);
			Apply(Cx);
		}
		_ => Apply(Cx),
	}
	if Plan.default_fm == Some(true) && Plan.shell != Some(true) && !Plan.dock_kept_for_now {
		crate::settings_risky::ask_default_fm(false, Window, Cx);
	}
	if Plan.dock_kept_for_now {
		crate::prompt::notice(
			t!("foldwick nasıl çalışsın"),
			t!("Bir sonraki oturum açışında Explorer geri gelir. O zamana kadar Dock açık kalır, çünkü şu an Explorer çalışmıyor ve Dock olmadan görev çubuğu olmazdı; sonra Dock ve kabuk sayfasından kapatabilirsiniz.").to_string(),
			Window,
			Cx,
		);
	}

}

fn general(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	#[cfg(not(target_os = "linux"))]
	let (DateHelp, DateSystem) = (t!("Göreli: yakın zamanlar “5 dakika önce”, eskileri Windows'un biçiminde."), t!("Windows'unki"));
	#[cfg(target_os = "linux")]
	let (DateHelp, DateSystem) = (t!("Göreli: yakın zamanlar “5 dakika önce”, eskileri sistemin biçiminde."), t!("Sistemin"));
	let LayoutHelp = S.layout_direction.is_rtl(S.language).then(|| {
		t!("Sağdan sola yerleşim yeni: bazı yerler henüz soldan sağa okunabilir.")
	});
	let mut v = vec![
		card(
			p,
			L::Languages,
			t!("Dil"),
			None,
			dropdown(
				"lang",
				p,
				S.language,
				std::iter::once((Lang::System, t!("Sistem ayarını kullan").to_string()))
					.chain(Lang::all().into_iter().map(|l| {
						let Label = if l.is_rtl() {
							format!("{} (beta)", l.native_name())
						} else {
							l.native_name().to_string()
						};
						(l, Label)
					}))
					.collect(),
				|S, v| S.language = v,
			),
		),
		card(
			p,
			L::ArrowLeftRight,
			t!("Yerleşim yönü"),
			LayoutHelp,
			dropdown(
				"layoutdir",
				p,
				S.layout_direction,
				vec![
					(LayoutDirection::Auto, t!("Otomatik").into()),
					(LayoutDirection::Ltr, t!("Soldan sağa").into()),
					(LayoutDirection::Rtl, t!("Sağdan sola").into()),
				],
				|S, v| S.layout_direction = v,
			),
		),
		card(
			p,
			L::CalendarClock,
			t!("Tarih biçimi"),
			Some(DateHelp),
			dropdown(
				"datefmt",
				p,
				S.date_format,
				vec![
					(DatePref::Application, t!("Göreli (“5 dakika önce”)").into()),
					(DatePref::System, DateSystem.into()),
					(DatePref::Universal, t!("Evrensel (2026-11-05 13:45)").into()),
				],
				|S, v| S.date_format = v,
			),
		),
	];
	let StartupDd = dropdown(
		"startup",
		p,
		S.startup,
		vec![
			(StartupPref::Continue, t!("Kaldığınız yerden devam edin").into()),
			(StartupPref::NewTab, t!("Yeni sekme aç").into()),
			(StartupPref::Pages, t!("Belirli sayfaları aç").into()),
		],
		|S, v| S.startup = v,
	);
	let Pages = S.startup_pages.clone();
	let Pp = *p;
	part_at(v.len(), Sub::TabsOpening);
	v.push(launch_window_card(p, S));
	v.push(reuse_window_card(p, S));
	v.push(card(
		p,
		L::ArrowRight,
		t!("Klasör zaten bir sekmede açıksa yenisini açmak yerine o sekmeye geç"),
		None,
		sw("reuse-tab", p, S.reuse_existing_tab, |S, v| S.reuse_existing_tab = v),
	));
	v.push(card(p, L::SquarePlus, t!("Listeden açılan klasörler yeni sekmede açılsın"), None, sw("dir-newtab", p, S.open_folders_in_new_tab, |S, v| S.open_folders_in_new_tab = v)));
	v.push(card(
		p,
		L::Bookmark,
		t!("Yer imlerini yeni sekmede aç"),
		Some(t!("Yer imleri çubuğundaki bir klasöre tıklamak onu öndeki sekmenin yerine yeni bir sekmede açar.")),
		sw("bookmarks-newtab", p, S.bookmarks_in_new_tab, |S, v| S.bookmarks_in_new_tab = v),
	));
	v.push(card(
		p,
		L::PanelLeft,
		t!("Kenar çubuğundakileri yeni sekmede aç"),
		Some(t!("Kenar çubuğundaki bir yere ya da klasör ağacındaki bir klasöre tıklamak onu öndeki sekmenin yerine yeni bir sekmede açar.")),
		sw("sidebar-newtab", p, S.sidebar_in_new_tab, |S, v| S.sidebar_in_new_tab = v),
	));
	v.push(card(
		p,
		L::Settings,
		t!("Ayarlar ve Geri Dönüşüm Kutusu yeni sekmede açılsın"),
		Some(t!("Açık klasör yerinde kalır. Giriş sayfasından ya da bu iki sayfadan birinden açılınca aynı sekmede açılırlar.")),
		sw("pages-new-tab", p, S.pages_in_new_tab, |S, v| S.pages_in_new_tab = v),
	));
	v.push(card(
		p,
		L::Save,
		t!("Kayıtlı oturumlar bu pencerede açılsın"),
		Some(t!("Sekme menüsünden açılan oturum, yeni pencere yerine bu penceredeki sekmelerin yerini alır (kapanan sekmeler Ctrl+Shift+T ile geri gelir).")),
		sw("session-here", p, S.sessions_in_this_window, |S, v| S.sessions_in_this_window = v),
	));
	v.push(section(p, t!("Açılışta")));
	v.push(expander(
		"startup",
		p,
		L::Power,
		t!("foldwick açılınca"),
		None,
		Some(StartupDd),
		move || {
			let mut Rows: Vec<AnyElement> = Pages
				.iter()
				.enumerate()
				.map(|(I, page)| {
					let Shown = if page.is_empty() { t!("Ana Sayfa").to_string() } else { page.clone() };
					sub(
						&Pp,
						&Shown,
						None,
						button(("sp-del", I), &Pp, t!("Kaldır"), move |_, Cx| settings::update(Cx, |S| {
							if I < S.startup_pages.len() {
								S.startup_pages.remove(I);
							}
						})),
					)
				})
				.collect();
			Rows.push(sub(
				&Pp,
				t!("Belirli sayfalar"),
				Some(t!("\"Belirli sayfaları aç\" seçiliyken açılır.")),
				button("sp-use", &Pp, t!("Şu an açık sekmeleri kullan"), |_, Cx| {
					settings::update(Cx, |S| {
						S.startup_pages = S.session_tabs.clone();
						S.startup = StartupPref::Pages;
					})
				}),
			));
			Rows
		},
		Cx,
	));
	part_at(v.len(), Sub::GeneralStartup);
	v.push(card(
		p,
		L::Wand,
		t!("Hızlı kurulum"),
		Some(t!("Ana Sayfa'nın başında, foldwick'ten en iyi şekilde yararlanmak için önerilenler")),
		button("quick-setup", p, t!("Ana Sayfa'da göster"), |_, Cx| settings::update(Cx, |S| S.quick_setup_closed = false)),
	));
	v.push(card(
		p,
		L::Sparkles,
		t!("Öneriler"),
		Some(t!("İşe yarayacağı anda pencerenin altında tek satırlık bir öneri: her biri bir kez, günde en fazla bir tane")),
		sw("tips", p, !S.tips_off, |S, v| S.tips_off = !v),
	));
	part_at(v.len(), Sub::Tabs);
	let Pp = *p;
	let folder = S.new_tab_folder.clone();
	v.push(need_expander(
		"new-tab-opens",
		p,
		L::Plus,
		t!("Yeni sekme şunu açar"),
		Some(t!("Ctrl+T, + düğmesi ve sekme menüsü. Sekmeyi çoğalt (Ctrl+Shift+K) her zaman aynı klasörü açar.")),
		dropdown_then(
			"new-tab-opens",
			p,
			S.new_tab_opens,
			vec![
				(crate::settings::NewTabOpens::Home, t!("Ana sayfa").to_string()),
				(crate::settings::NewTabOpens::Current, t!("Açık olan klasör").to_string()),
				(crate::settings::NewTabOpens::Folder, t!("Seçtiğim klasör").to_string()),
			],
			|S, v| S.new_tab_opens = v,
			|v, Cx| {
				if v == crate::settings::NewTabOpens::Folder {
					open_once("new-tab-opens", Cx);
				}
			},
		),
		S.new_tab_opens == crate::settings::NewTabOpens::Folder,
		t!("Yalnızca yeni sekmeler “{x}” açarken kullanılır.").replace("{x}", t!("Seçtiğim klasör")),
		t!("Seç"),
		|_, Cx| settings::update(Cx, |S| S.new_tab_opens = crate::settings::NewTabOpens::Folder),
		move || {
			let Shown = if folder.is_empty() { t!("Henüz seçilmedi: yeni sekmeler Ana sayfayı açar").to_string() } else { folder.clone() };
			vec![Kid::of(sub(
				&Pp,
				t!("Yeni sekmenin klasörü"),
				Some(&Shown),
				button("new-tab-folder", &Pp, t!("Klasör seç…"), |_, Cx| {
					let (tx, rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
					let title = t!("Yeni sekmenin klasörü").to_string();
					fw_win::sta::run(move |owner| {
						let _ = tx.send(fw_win::dialogs::pick(owner, &title, fw_win::dialogs::Pick::Folder));
					});
					Cx.spawn(async move |Cx| {
						let Ok(Some(dir)) = rx.await else { return };
						let d = dir.to_string_lossy().to_string();
						Cx.update(|Cx| settings::update(Cx, |S| S.new_tab_folder = d));
					})
					.detach();
				}),
			))]
		},
		Cx,
	));
	let Reuse = card(
		p,
		L::ArrowRight,
		t!("Yeni sekme zaten açıksa ona geç"),
		Some(t!("Ctrl+T, + düğmesi ve sekme menüsü, yeni sekmenin açtığı yeri hâlâ gösteren bir sekme varsa bir tane daha açmak yerine o sekmeye geçer")),
		sw("reuse-new-tab", p, S.reuse_new_tab, |S, v| S.reuse_new_tab = v),
	);
	v.push(if S.new_tab_opens == crate::settings::NewTabOpens::Current { inert_with_line(p, 50., t!("Yeni sekmeler açık olan klasörü açarken kullanılmaz."), Reuse) } else { Reuse });
	v.push(card(
		p,
		L::X,
		t!("Son sekme kapatılınca"),
		Some(t!("Ctrl+W ya da sekmenin X düğmesi, pencerede tek sekme kalmışken")),
		dropdown(
			"last-tab-close",
			p,
			S.last_tab_close,
			vec![(crate::settings::LastTabClose::Window, t!("Pencereyi kapat").to_string()), (crate::settings::LastTabClose::Home, t!("Ana sayfaya dön").to_string())],
			|S, v| S.last_tab_close = v,
		),
	));
	v.push(card(p, L::SquarePlus, t!("Yeni sekmede açılan klasöre her zaman geç"), Some(t!("Bu ayar listeden veya kenar çubuğundan yeni sekmede açılan klasörler içindir. Ctrl+T veya artı düğmesi veya sekme menüsüyle açılan sekme her zaman öne gelir.")), sw("focus-tab", p, S.focus_new_tab, |S, v| S.focus_new_tab = v)));
	v.push(card(
		p,
		L::ArrowRight,
		t!("Yeni sekmeler geçerli sekmenin yanında açılsın"),
		Some(t!("Yeni sekmede açılan klasör, Ctrl+T ve artı düğmesi: sekme en sona değil, öndeki sekmenin hemen ardına eklenir")),
		sw("tabs-beside", p, S.new_tabs_beside, |S, v| S.new_tabs_beside = v),
	));
	part_at(v.len(), Sub::Tabs);
	v.push(card(
		p,
		L::X,
		t!("Sekmelerde kapatma düğmesi"),
		Some(t!("Kapalıyken yer sekmenin adına kalır; sekme orta tıkla ya da Ctrl+W ile kapanır")),
		sw("tab-close-btn", p, S.tab_close_buttons, |S, v| S.tab_close_buttons = v),
	));
	v.push(card(
		p,
		L::MoveHorizontal,
		t!("Sekmenin simgesi ve adı ortada"),
		Some(t!("Kapalıyken solda dururlar. Dikey sekmelerde her zaman soldadırlar.")),
		sw("tab-title-centered", p, S.tab_title_centered, |S, v| S.tab_title_centered = v),
	));
	v.push(card(
		p,
		L::X,
		t!("Sekmeye çift tıklayınca kapat"),
		Some(t!("Kapalıyken çift tık sekmeyi yalnızca öne getirir. Sabitlenmiş sekmeler kapanmaz.")),
		sw("tab-dblclick-close", p, S.double_click_closes_tab, |S, v| S.double_click_closes_tab = v),
	));
	v.push(card(
		p,
		L::Eraser,
		t!("Kullanılmayan sekmeleri kapat"),
		Some(t!("Bu kadar süre öne gelmeyen sekme kendiliğinden kapanır; Ctrl+Shift+T geri açar. Sabitlenmiş sekmeler kapanmaz.")),
		dropdown(
			"close-unused-tabs",
			p,
			S.close_unused_tabs_hours,
			vec![(0, t!("Hiçbir zaman").into()), (1, t!("1 saat sonra").into()), (24, t!("1 gün sonra").into()), (168, t!("1 hafta sonra").into())],
			|S, v| S.close_unused_tabs_hours = v,
		),
	));
	v.push(card(
		p,
		L::ArrowUpToLine,
		t!("Pencere büyükken sekmeler ekranın üst kenarına kadar"),
		Some(t!("İmleci ekranın en üstüne atıp sekmeye tıklayabilirsiniz. Kapalıyken sekmelerin üstündeki şerit pencereyi tutup çekmek için kalır.")),
		sw("tabs-reach-top", p, S.tabs_reach_top, |S, v| S.tabs_reach_top = v),
	));
	v.push(card(
		p,
		L::TextCursorInput,
		t!("Yeni sekmede adres çubuğuna yaz"),
		Some(t!("Ctrl+T ve + düğmesi: bir yolu hemen yazabilir ya da yapıştırabilirsiniz")),
		sw("new-tab-address", p, S.new_tab_address, |S, v| S.new_tab_address = v),
	));
	let Last9 = S.ctrl_9_last_tab;
	v.push(toggle_expander(
		"ctrl-number-tabs",
		p,
		L::Keyboard,
		t!("Ctrl+1–9 ile sekmeler arasında geç"),
		Some(t!("Ctrl+1–8 ilgili sekmeye geçer; Ctrl+9 son ya da 9. sekmeye geçer.")),
		S.ctrl_number_tabs,
		|S, v| S.ctrl_number_tabs = v,
		move || {
			vec![Kid::of(sub(
				&Pp,
				t!("Ctrl+9 son sekmeye geçsin"),
				Some(t!("Kapalıyken Ctrl+9, 9. sekmeye geçer.")),
				switch("ctrl-9-last-tab", &Pp, Last9, move |_, Cx| settings::update(Cx, |S| S.ctrl_9_last_tab = !Last9)),
			))]
		},
		Cx,
	));

	part_at(v.len(), Sub::TwinPane);
	v.push(section(p, t!("Çift bölme")));
	let (Pp, Single) = (*p, S.reveal_single_pane);
	v.push(toggle_expander(
		"dual-new",
		p,
		L::Columns2,
		t!("Yeni sekmeleri çift bölmeyle aç"),
		None,
		S.dual_pane_new_tabs,
		|S, v| S.dual_pane_new_tabs = v,
		move || {
			vec![Kid::of(sub(
				&Pp,
				t!("\"Klasörde göster\" istekleri tek bölmede açılsın"),
				Some(t!("Başka bir program (örneğin tarayıcının indirilenleri) bir dosyayı klasöründe göstermek istediğinde sekme tek bölmeyle açılır, seçili dosya kolayca görünür")),
				switch("reveal-single", &Pp, Single, move |_, Cx| settings::update(Cx, |S| S.reveal_single_pane = !Single)),
			))]
		},
		Cx,
	));
	{
		use crate::settings::DualPaneClose as C;
		v.push(card(
			p,
			L::PanelRightClose,
			t!("Çift bölme kapanınca kapanan bölme"),
			None,
			dropdown(
				"dual-close",
				p,
				S.dual_pane_close,
				vec![(C::Right, t!("Sağdaki").to_string()), (C::Left, t!("Soldaki").to_string()), (C::Inactive, t!("Kullanılmayan").to_string())],
				|S, v| S.dual_pane_close = v,
			),
		));
	}
	v.push(card(
		p,
		L::FolderOpen,
		t!("Çift bölmede her bölmenin yolu"),
		Some(t!("Her bölmenin üstünde kendi klasörünün yolu durur; adres çubuğu yalnızca etkin bölmeninkini gösterir")),
		sw("dual-paths", p, S.dual_pane_paths, |S, v| S.dual_pane_paths = v),
	));
	v.push(card(
		p,
		L::ArrowLeft,
		t!("Çift bölmede her bölmenin Geri ve Yukarı düğmeleri"),
		Some(t!("Her bölmenin üstündeki şeritte yalnızca o bölmeyi yöneten küçük Geri ve Yukarı düğmeleri durur; bölme yolları kapalı olsa da şerit görünür.")),
		sw("pane-nav-buttons", p, S.pane_nav_buttons, |S, v| S.pane_nav_buttons = v),
	));
	v.push(card(
		p,
		L::Columns2,
		t!("Sekme başlığında iki klasör"),
		Some(t!("Çift bölmeli sekme başlığında her iki bölmenin klasörünü gösterir (sol bölme önce); etkin bölmenin kısmı vurgulanır")),
		sw("dual-tab-titles", p, S.dual_pane_tab_titles, |S, v| S.dual_pane_tab_titles = v),
	));
	v.push(card(
		p,
		L::Columns2,
		t!("Sekmenin üzerine gelince öbür bölmenin klasörü"),
		Some(t!("İşaretçi çift bölmeli bir sekmenin üzerindeyken, başlıkta görünmeyen bölmenin klasörü sekmenin altında açılan bir kartta yazar")),
		sw("dual-tab-card", p, S.dual_pane_tab_card, |S, v| S.dual_pane_tab_card = v),
	));
	v.push(card(
		p,
		L::SquareSplitHorizontal,
		t!("Bölmeler"),
		None,
		dropdown(
			"dual-dir",
			p,
			S.dual_pane_vertical,
			vec![(true, t!("Yan yana").into()), (false, t!("Alt alta").into())],
			|S, v| S.dual_pane_vertical = v,
		),
	));

	part_at(v.len(), Sub::ContextMenu);
	v.push(section(p, t!("Hangi menü açılır")));
	v.push(card(
		p,
		L::Menu,
		t!("Her zaman klasik Windows menüsü"),
		Some(t!("Sağ tık, foldwick'in menüsü yerine Windows'un klasik menüsünü açar")),
		sw("always-classic", p, S.menu.always_classic, |S, v| S.menu.always_classic = v),
	));
	v.push(card(
		p,
		L::Menu,
		t!("Shift+sağ tık Windows'un klasik menüsünü açsın"),
		Some(t!("Kapalıyken Shift+sağ tık foldwick'in menüsünü bütün komutlarıyla açar.")),
		sw("shift-classic", p, S.menu.shift_classic, |S, v| S.menu.shift_classic = v),
	));
	v.push(card(
		p,
		L::Clock,
		t!("Son kullanılanlarda foldwick menüsü"),
		Some(t!("Giriş sayfasındaki son kullanılan öğelere sağ tıklayınca Windows'un menüsü yerine foldwick'in menüsü açılır")),
		sw("home-recent-menu", p, S.menu.home_recent_own_menu, |S, v| S.menu.home_recent_own_menu = v),
	));
	v.push(section(p, t!("foldwick'in komutları")));
	v.push(card(
		p,
		L::ListPlus,
		t!("Tüm komutları göster"),
		Some(t!("Kapalıyken seyrek kullanılan komutlar (Kısayol oluştur, Yolu kopyala, Disk kullanımı…) Shift+sağ tıkla ya da Shift+F10 ile gelir.")),
		sw("menu-all", p, S.menu_show_all, |S, v| S.menu_show_all = v),
	));
	let M = S.menu.clone();
	let Pp = *p;
	v.push(expander(
		"ctx",
		p,
		L::SquareMenu,
		t!("Menüdeki komutlar"),
		Some(t!("Menüde hangi komutların görüneceği")),
		None,
		move || {
			type Set = fn(&mut Settings, bool);
			let Rows: &[(&str, bool, Set)] = &[
				(t!("Yeni sekmede aç"), M.open_in_new_tab, |S, v| S.menu.open_in_new_tab = v),
				(t!("Yeni sekmede arka planda aç"), M.open_in_background_tab, |S, v| S.menu.open_in_background_tab = v),
				(t!("Yeni pencerede aç"), M.open_in_new_window, |S, v| S.menu.open_in_new_window = v),
				(t!("Öğe yolunu kopyala"), M.copy_path, |S, v| S.menu.copy_path = v),
				(t!("Adı kopyala"), M.copy_name, |S, v| S.menu.copy_name = v),
				(t!("Kısayol oluştur"), M.create_shortcut, |S, v| S.menu.create_shortcut = v),
				(t!("Kenar çubuğuna sabitle"), M.pin, |S, v| S.menu.pin = v),
				(t!("Sıkıştır / Çıkar"), M.compress, |S, v| S.menu.compress = v),
				(t!("Dönüştür"), M.convert, |S, v| S.menu.convert = v),
				(t!("Etiketler"), M.tags, |S, v| S.menu.tags = v),
				(t!("Seç"), M.select, |S, v| S.menu.select = v),
				(t!("Rafa ekle"), M.shelf, |S, v| S.menu.shelf = v),
				(t!("Terminalde aç"), M.terminal, |S, v| S.menu.terminal = v),
				(t!("Gönder"), M.send_to, |S, v| S.menu.send_to = v),
				(t!("Yazdır"), M.print, |S, v| S.menu.print = v),
				(t!("Klasöre taşı"), M.move_to, |S, v| S.menu.move_to = v),
				(t!("Git alt menüsü (depo başlat, klonla)"), M.git_menu, |S, v| S.menu.git_menu = v),
				(t!("Aç"), M.open, |S, v| S.menu.open = v),
				(t!("Özellikler"), M.properties, |S, v| S.menu.properties = v),
				(t!("Yenile"), M.refresh, |S, v| S.menu.refresh = v),
				(t!("Gizli öğeleri göster"), M.show_hidden, |S, v| S.menu.show_hidden = v),
				(t!("Sırala"), M.sort, |S, v| S.menu.sort = v),
				(t!("Gruplandır"), M.group_by, |S, v| S.menu.group_by = v),
				(t!("Disk kullanımını göster"), M.disk_usage, |S, v| S.menu.disk_usage = v),
				#[cfg(windows)]
				(t!("Adobe Bridge'de aç"), M.open_in_bridge, |S, v| S.menu.open_in_bridge = v),
			];
			Rows.iter().copied()
				.enumerate()
				.map(|(I, (Label, On, Set))| {
					let Hint = (Label == t!("Kısayol oluştur")).then(|| t!("Shift+sağ tık ya da Shift+F10 ile gelir, ya da \"Sağ tık menüsünde her zaman tüm komutlar\" açıkken"))
						.or_else(|| (Label == t!("Adı kopyala")).then(|| t!("\"Öğe yolunu kopyala\" kapalıyken bu da görünmez")));
					sub(&Pp, Label, Hint, switch(("ctx-sw", I), &Pp, On, move |_, Cx| settings::update(Cx, |S| Set(S, !On))))
				})
				.collect()
		},
		Cx,
	));
	v.push(card(
		p,
		L::FolderTree,
		t!("Düzleştirme seçeneğini göster"),
		Some(t!("Klasördeki tüm alt klasörlerin dosyalarını tek seviyeye taşır. Ctrl+Z ile geri alınır.")),
		sw("flatten", p, S.show_flatten, |S, v| S.show_flatten = v),
	));
	v.push(section(p, t!("Diğer programların komutları")));
	v.push(card(
		p,
		L::Layers,
		t!("Diğer programların komutları şuradan gelsin"),
		Some(t!("Windows 11'in yeni menüsündekiler, klasik menüdekiler ya da ikisi birden.")),
		dropdown(
			"program-cmds",
			p,
			S.menu.program_commands,
			vec![
				(ProgramCommands::Both, t!("İkisi de").to_string()),
				(ProgramCommands::NewMenu, t!("Yalnızca yeni menü").to_string()),
				(ProgramCommands::Classic, t!("Yalnızca klasik menü").to_string()),
			],
			|S, v| S.menu.program_commands = v,
		),
	));
	v.push(card(
		p,
		L::ListFilter,
		t!("Aynı komut iki menüde de varsa klasik olanı göster"),
		Some(t!("Bazı uygulamalar (NanaZip gibi) komutlarını hem Windows 11'in yeni menüsüne hem klasik menüye ekler; menüde yalnızca biri gösterilir. Kapalıyken yeni menüdeki, açıkken klasik menüdeki kalır.")),
		sw("classic-cmds", p, S.menu.prefer_classic_commands, |S, v| S.menu.prefer_classic_commands = v),
	));
	v.push(card(
		p,
		L::Ellipsis,
		t!("Kabuk uzantılarını alt menüye taşı"),
		Some(t!("Kapalıyken diğer uygulamaların öğeleri menünün sonunda listelenir.")),
		sw("shell-sub", p, S.menu.shell_submenu, |S, v| S.menu.shell_submenu = v),
	));
	v.push(hidden_commands_card(p, S));
	v.push(section(p, t!("Görünüm")));
	v.push(card(
		p,
		L::Rows3,
		t!("Simge düğmeleri yerine satırlar"),
		Some(t!("Menünün üstündeki simge düğmeleri (kes, kopyala, yapıştır, yeniden adlandır, sil…) gösterilmez; bu komutlar menünün başında adları ve kısayollarıyla satır olarak listelenir.")),
		sw("quick-rows", p, S.menu.quick_as_rows, |S, v| S.menu.quick_as_rows = v),
	));
	v.push(card(
		p,
		L::PanelLeftOpen,
		t!("Benzer komutlar satırın yanında düğme olarak"),
		Some(t!("Sağ tık menüsünde yönetici olarak çalıştırma, yeni sekmede açma, sola döndürme ve diğer panele taşıma, ana komutun satırının solunda küçük bir düğmedir. Kapalıyken her biri ayrı bir satırdır.")),
		sw("menu-side", p, S.menu_side_buttons, |S, v| S.menu_side_buttons = v),
	));
	v.push(section(p, t!("Ekstralar")));
	v.push(card(
		p,
		L::Replace,
		t!("Dönüştürme halkası"),
		Some(t!("Bir dosyaya orta tıklayınca ya da dosyaları sürüklerken geldikleri klasörde bir an durunca biçimler imlecin çevresinde açılır. Bir biçimde uzun durunca dönüştürme ayarları açılır.")),
		sw("convert-ring", p, S.menu.convert_ring, |S, v| S.menu.convert_ring = v),
	));
	v.push(card(
		p,
		L::Zap,
		t!("Menüyü önceden hazırla"),
		Some(t!("İşaretçi bir öğenin üzerinde durunca menüsü arka planda hazırlanır; sağ tık onu hemen açar. Windows'un kabuk uzantıları sağ tıklanmayan öğeler için de çalışır.")),
		sw("prepare-menu", p, S.menu.prepare_on_hover, |S, v| S.menu.prepare_on_hover = v),
	));

	part_at(v.len(), Sub::Scrolling);
	v.push(card(p, L::ChevronsUpDown, t!("Akıcı kaydırma"), Some(t!("Satır satır atlamak yerine kısa bir kayışla kaydırır")), sw("smooth", p, S.smooth_scroll, |S, v| S.smooth_scroll = v)));
	v.push(ctrl_wheel_card(p, S));
	v.push(card(
		p,
		L::MousePointer,
		t!("Dokunmatik yüzeyle sıkıştırınca boyut değişsin"),
		Some(t!("Açıkken iki parmakla sıkıştırmak veya açmak öğe boyutunu değiştirir (Ctrl+tekerlek gibi). Kapalıyken hareket yoksayılır.")),
		sw("pinch-zoom", p, S.pinch_zoom, |S, v| S.pinch_zoom = v),
	));
	v.push(card(
			p,
			L::MousePointer,
			t!("İki parmakla kaydırarak geri veya ileri git"),
			Some(t!("Dosya listesinde sağa kaydırınca geri, sola kaydırınca ileri gider. Yatay kaydırılabilen görünümlerde liste kayar.")),
			sw("swipe-history", p, S.swipe_history, |S, v| S.swipe_history = v),
		));
	part_at(v.len(), Sub::HyperMouse);
	v.push(cursor_blur_card(p, S, Cx));
	v.push(card(
		p,
		L::ScanEye,
		t!("Sallayınca imleci büyüt"),
		Some(t!("Mac'teki gibi: fareyi hızlıca sağa sola sallayınca imleç büyür, kaybolduğunda kolayca bulunur; durunca eski boyutuna döner.")),
		sw("cursor-shake", p, S.cursor_shake, |S, v| S.cursor_shake = v),
	));
	part_at(v.len(), Sub::GeneralSeasonal);
	v.push(card(
		p,
		L::Snowflake,
		t!("Yılbaşı süsleri"),
		Some(if crate::seasonal::season_now().is_some() {
			t!("10 Aralık ile 7 Ocak arasında Dock'un adalarının üstünde kar, arama kutularında buz olur. Hareket etmez, ek bir yük getirmez.")
		} else {
			t!("Şu an süslerin dönemi değil; bir sonraki dönem bir güncellemeyle gelir.")
		}),
		sw("seasonal-decor", p, S.seasonal_decor, |S, v| S.seasonal_decor = v),
	));
	v.push(card(
		p,
		L::PanelBottom,
		t!("Dock'ta süs olmasın"),
		Some(t!("Dock ve Başlat menüsü kar ve buz olmadan kalır; dosya yöneticisinin pencereleri ve HyperSearch süslerini korur.")),
		sw("seasonal-decor-no-dock", p, S.seasonal_decor_no_dock, |S, v| S.seasonal_decor_no_dock = v),
	));
	v.push(seasonal_snow_card(p, S, Cx));
	v

}

#[derive(Clone, Copy)]
enum SnowKnob {
	Amount,
	Size,
	Speed,
	Sway,
}

impl SnowKnob {
	const ALL: [SnowKnob; 4] = [SnowKnob::Amount, SnowKnob::Size, SnowKnob::Speed, SnowKnob::Sway];

	fn id(self) -> usize {
		10 + self as usize
	}

	fn range(self) -> (u16, u16, u16) {

		use crate::settings::SnowConfig;
		match self {
			SnowKnob::Amount => (SnowConfig::AMOUNT.0, SnowConfig::AMOUNT.1, 10),
			SnowKnob::Size => (SnowConfig::SIZE.0, SnowConfig::SIZE.1, 5),
			SnowKnob::Speed => (SnowConfig::SPEED.0, SnowConfig::SPEED.1, 5),
			SnowKnob::Sway => (SnowConfig::SWAY.0, SnowConfig::SWAY.1, 5),
		}

	}

	fn get(self, S: &Settings) -> u16 {

		let Snow = S.snow();
		match self {
			SnowKnob::Amount => Snow.amount,
			SnowKnob::Size => Snow.size,
			SnowKnob::Speed => Snow.speed,
			SnowKnob::Sway => Snow.sway,
		}

	}

	fn set(self, S: &mut Settings, v: u16) {
		match self {
			SnowKnob::Amount => S.seasonal_snow_amount = v,
			SnowKnob::Size => S.seasonal_snow_size = v,
			SnowKnob::Speed => S.seasonal_snow_speed = v,
			SnowKnob::Sway => S.seasonal_snow_sway = v,
		}
	}

	fn title(self) -> &'static str {
		match self {
			SnowKnob::Amount => t!("Kar tanesi sayısı"),
			SnowKnob::Size => t!("Kar tanesi boyutu"),
			SnowKnob::Speed => t!("Düşme hızı"),
			SnowKnob::Sway => t!("Yana salınım"),
		}
	}

	fn desc(self) -> &'static str {
		match self {
			SnowKnob::Amount => t!("1920x1080 bir masaüstündeki kar tanesi sayısı. Daha büyük masaüstlerine alanına göre daha fazlası düşer, ama hiçbir zaman 320'den çok değil."),
			SnowKnob::Size => t!("Kar tanelerinin büyüklüğü, olağan karın yüzdesi olarak."),
			SnowKnob::Speed => t!("Karın ne kadar hızlı yağdığı, olağan karın yüzdesi olarak."),
			SnowKnob::Sway => t!("Kar tanelerinin düşerken ne kadar yana savrulduğu. Sıfırda dümdüz düşerler."),
		}
	}

	fn shown(self, v: u16) -> String {
		match self {
			SnowKnob::Amount => v.to_string(),
			_ => crate::i18n::pct(f32::from(v)),
		}
	}
}

fn seasonal_snow_card(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let Toggle = sw("seasonal-desktop-snow", p, S.seasonal_desktop_snow, |S, v| S.seasonal_desktop_snow = v);
	let mut Rows: Vec<AnyElement> = Vec::new();
	for Knob in SnowKnob::ALL {
		let (Lo, Hi, Step) = Knob.range();
		let Value = Knob.get(S);
		let Spec = SliderSpec {
			id: Knob.id(),
			max: ((Hi - Lo) / Step) as u8,
			big: 5,
			get: std::rc::Rc::new(move |Cx| ((Knob.get(Cx.global::<Settings>()) - Lo) / Step) as u8),
			apply: std::rc::Rc::new(move |Pos, Cx| {
				let v = (Lo + u16::from(Pos) * Step).min(Hi);
				if Knob.get(Cx.global::<Settings>()) != v {
					settings::update_live(Cx, move |S| Knob.set(S, v));
				}
			}),
			release: Some(std::rc::Rc::new(|Cx| settings::update(Cx, |_| {}))),
		};
		let Control = h_flex()
			.gap_3()
			.items_center()
			.child(slider_for(Spec, p, ((Value - Lo) / Step) as u8, hg_focus(Cx, Knob.id()), slider_dragged(Cx, Knob.id())))
			.child(div().w(px(40.)).flex_shrink_0().text_right().text_sm().text_color(p.text_secondary).child(Knob.shown(Value)))
			.into_any_element();
		Rows.push(sub(p, Knob.title(), Some(Knob.desc()), Control));
	}
	let Smooth = sw("seasonal-snow-smooth", p, S.seasonal_snow_smooth, |S, v| S.seasonal_snow_smooth = v);
	let SmoothDesc = t!("Kar, ekranın yenileme hızında çizilir. Kapalıyken saniyede yaklaşık 30 kez çizilir ve daha az güç harcar.");
	Rows.push(sub(p, t!("Akıcı kar"), Some(SmoothDesc), Smooth));
	shell(p)
		.child(card_body(
			p,
			L::Snowflake,
			t!("Masaüstüne kar yağsın").into(),
			Some(t!("Mevsim sürdükçe duvar kâğıdının üzerine, simgelerin arkasına kar yağar. Tam ekran bir program masaüstünü kapladığında durur.").into()),
			Some(Toggle),
		))
		.child(div().h(px(1.)).bg(p.divider))
		.child(v_flex().py_1().children(Rows))
		.into_any_element()

}

const TINTS: [(&str, u32); 15] = [
	("Altın sarısı", 0xC19C00),
	("Turuncu", 0xCA5010),
	("Tuğla kırmızısı", 0xA4262C),
	("Kırmızı", 0xD13438),
	("Gül", 0xE3008C),
	("Mor", 0x881798),
	("İris", 0x8764B8),
	("Mavi", 0x0078D4),
	("Deniz", 0x038387),
	("Nane", 0x00B294),
	("Yeşil", 0x107C10),
	("Kamuflaj", 0x486860),
	("Fırtına", 0x4C4A48),
	("Mavi gri", 0x515C6B),
	("Gri", 0x7A7574),
];

pub(crate) fn drive_letter(path: &std::path::Path) -> Option<char> {

	let S = path.to_string_lossy();
	let Rest = S.strip_suffix(['\\', '/']).unwrap_or(&S);
	let mut c = Rest.chars();
	match (c.next(), c.next(), c.next()) {
		(Some(L), Some(':'), None) if L.is_ascii_alphabetic() => Some(L.to_ascii_uppercase()),
		_ => None,
	}

}

pub(crate) fn set_drive_hidden(S: &mut Settings, Letter: char, Hide: bool) {

	let mut Mask = fw_win::drives::mask_of_letters(&S.hidden_drives);
	if let Some(Bit) = fw_win::drives::letter_bit(Letter) {
		if Hide { Mask |= Bit } else { Mask &= !Bit }
	}
	S.hidden_drives = fw_win::drives::letters_of_mask(Mask).into_iter().map(String::from).collect();

}

fn hidden_drives_card(p: &Palette, S: &Settings) -> AnyElement {

	let Hidden = fw_win::drives::mask_of_letters(&S.hidden_drives);
	let ByExplorer = fw_win::drives::policy_hidden();
	let Present = fw_win::drives::drive_mask();
	let mut Row = h_flex().flex_wrap().gap_2().items_center().justify_end();
	for (I, Letter) in fw_win::drives::letters_of_mask(Present | Hidden).into_iter().enumerate() {
		let Bit = fw_win::drives::letter_bit(Letter).unwrap_or(0);
		let (Off, Forced) = (Hidden & Bit != 0, ByExplorer & Bit != 0);
		Row = Row.child(
			h_flex()
				.id(("drive-hide", I))
				.h(px(28.))
				.px_2p5()
				.gap_1p5()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.border_1()
				.border_color(if Off { p.accent } else { p.border })
				.bg(p.hover)
				.text_sm()
				.when(Off || Forced, |D| D.text_color(p.text_secondary))
				.cursor_pointer()
				.hover(|D| D.bg(p.pressed))
				.child(Icon::new(if Off || Forced { L::EyeOff } else { L::Eye }).size(icon::SM))
				.child(format!("{Letter}:"))
				.on_click(move |_, _, Cx| settings::update(Cx, move |S| set_drive_hidden(S, Letter, !Off))),
		);
	}
	card(
		p,
		L::HardDrive,
		t!("Gizlenen sürücüler"),
		Some(t!("Gizlediğiniz sürücü kenar çubuğunda, Ana Sayfa'da ve adres çubuğunun sürücü listesinde görünmez; adresini yazarak yine açabilirsiniz. Explorer'ın gizlediği sürücüler burada da gizlidir.")),
		Row.into_any_element(),
	)

}

fn more_hidden_row(p: &Palette, BarHidden: &[String]) -> AnyElement {

	const MORE: [(&str, &str); 8] = [
		("undo", "Geri al"),
		("redo", "Yinele"),
		("selectall", "Tümünü seç"),
		("selectnone", "Hiçbirini seçme"),
		("invertsel", "Seçimi tersine çevir"),
		("selectsame", "Aynı türdekileri seç"),
		("props", "Özellikler"),
		("settings", "Ayarlar"),
	];
	let mut Row = h_flex().flex_wrap().gap_2().items_center().justify_end();
	for (I, (Key, Label)) in MORE.into_iter().enumerate() {
		note_setting(crate::i18n::t(Label), None);
		let Name = format!("{}{Key}", crate::ctx_menu::MORE_HIDE_PREFIX);
		let Off = BarHidden.iter().any(|h| *h == Name);
		Row = Row.child(
			h_flex()
				.id(("more-hide", I))
				.h(px(28.))
				.px_2p5()
				.gap_1p5()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.border_1()
				.border_color(if Off { p.accent } else { p.border })
				.bg(p.hover)
				.text_sm()
				.when(Off, |D| D.text_color(p.text_secondary))
				.cursor_pointer()
				.hover(|D| D.bg(p.pressed))
				.child(Icon::new(if Off { L::EyeOff } else { L::Eye }).size(icon::SM))
				.child(crate::i18n::t(Label).to_string())
				.on_click(move |_, _, Cx| {
					let Name = Name.clone();
					settings::update(Cx, move |S| {
						if Off {
							S.toolbar_hidden.retain(|h| *h != Name);
						} else if !S.toolbar_hidden.contains(&Name) {
							S.toolbar_hidden.push(Name);
						}
					})
				}),
		);
	}
	sub(p, t!("Diğer menüsünden gizlenenler"), Some(t!("Bir komuta tıklayınca Diğer menüsünde gösterilmez; yeniden tıklayınca yine gösterilir. Çubuktan kaldırılan komutlar Diğer'e düşer.")), Row.into_any_element())

}

fn hidden_commands_card(p: &Palette, S: &Settings) -> AnyElement {

	use crate::ctx_menu::CommandOrigin;
	let mut All: Vec<(String, String, Option<CommandOrigin>)> = crate::ctx_menu::seen_commands().into_iter().map(|(K, Shown, O)| (K, Shown, Some(O))).collect();
	for h in &S.menu.hidden_commands {
		if !All.iter().any(|(K, _, _)| crate::ctx_menu::hides(h, K)) {
			All.push((h.clone(), fw_win::ctxmenu::readable_label(h).to_string(), None));
		}
	}
	All.sort_by(|A, B| A.0.cmp(&B.0));
	let mut Row = h_flex().flex_wrap().gap_2().items_center().justify_end();
	if All.is_empty() {
		Row = Row.child(div().text_sm().text_color(p.text_tertiary).child(t!("Henüz bir menü açılmadı")));
	}
	for (I, (Key, Shown, Origin)) in All.into_iter().enumerate() {
		let Off = S.menu.hidden_commands.iter().any(|h| crate::ctx_menu::hides(h, &Key));
		let Tip: SharedString = match Origin {
			Some(CommandOrigin::NewMenu) => t!("Windows 11'in yeni menüsünden").into(),
			Some(CommandOrigin::Classic) => t!("Klasik menüden").into(),
			None => t!("Gizli").into(),
		};
		Row = Row.child(
			h_flex()
				.id(("cmd-hide", I))
				.h(px(28.))
				.px_2p5()
				.gap_1p5()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.border_1()
				.border_color(if Off { p.accent } else { p.border })
				.bg(p.hover)
				.text_sm()
				.when(Off, |D| D.text_color(p.text_secondary))
				.cursor_pointer()
				.hover(|D| D.bg(p.pressed))
				.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
				.child(Icon::new(if Off { L::EyeOff } else { L::Eye }).size(icon::SM))
				.child(div().max_w(px(260.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(Shown))
				.on_click(move |_, _, Cx| {
					let Key = Key.clone();
					settings::update(Cx, move |S| {
						if Off {
							S.menu.hidden_commands.retain(|h| !crate::ctx_menu::hides(h, &Key));
						} else if !S.menu.hidden_commands.contains(&Key) {
							S.menu.hidden_commands.push(Key);
						}
					})
				}),
		);
	}
	card(
		p,
		L::EyeOff,
		t!("Gizlediğiniz program komutları"),
		Some(t!("Bir komuta tıklayınca sağ tık menüsünde gösterilmez; yeniden tıklayınca yine gösterilir. Burada foldwick açıldığından beri menülerde görülen komutlar ve gizlenenler var.")),
		Row.into_any_element(),
	)

}

fn hidden_places_card(p: &Palette, S: &Settings) -> AnyElement {

	let mut Row = h_flex().flex_wrap().gap_2().items_center().justify_end();
	for (I, path) in S.hidden_places.iter().enumerate() {
		let Name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
		let Key = path.clone();
		Row = Row.child(
			h_flex()
				.id(("place-hide", I))
				.h(px(28.))
				.px_2p5()
				.gap_1p5()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.border_1()
				.border_color(p.accent)
				.bg(p.hover)
				.text_sm()
				.text_color(p.text_secondary)
				.cursor_pointer()
				.hover(|D| D.bg(p.pressed))
				.child(Icon::new(L::EyeOff).size(icon::SM))
				.child(Name)
				.on_click(move |_, _, Cx| {
					let Key = Key.clone();
					settings::update(Cx, move |S| S.hidden_places.retain(|h| *h != Key))
				}),
		);
	}
	card(
		p,
		L::Cloud,
		t!("Gizli yerler (bulut ve Linux)"),
		Some(t!("Kenar çubuğunda tek tek gizlediğiniz konumlar. Birine tıklayınca yeniden görünür.")),
		Row.into_any_element(),
	)

}

pub(crate) const ACCENT_CHOICES: [u32; 9] = [0x0078D4, 0x8764B8, 0xE3008C, 0xE81123, 0xF7630C, 0xFFB900, 0x107C10, 0x00B7C3, 0x69797E];

pub(crate) fn accent_answer(Text: &str) -> Result<String, String> {
	fw_win::accent::parse_hex(Text).map(fw_win::accent::to_hex).ok_or_else(|| t!("Rengi #RRGGBB biçiminde yazın, örneğin #F7630C.").to_string())
}

fn accent_card(p: &Palette, S: &Settings) -> AnyElement {

	let Current = fw_win::accent::parse_hex(&S.accent_color);
	let Chip = |Id: &'static str, Label: &'static str, On: bool, p: &Palette| {
		div()
			.id(Id)
			.h(px(28.))
			.px_3()
			.flex()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.border_1()
			.border_color(if On { p.accent } else { p.border })
			.bg(p.hover)
			.text_sm()
			.cursor_pointer()
			.hover(|D| D.bg(p.pressed))
			.child(Label)
	};
	let mut Row = h_flex().flex_wrap().gap_2().items_center().justify_end().child(Chip("accent-windows", t!("Windows'un rengi"), Current.is_none(), p).on_click(|_, _, Cx| settings::update(Cx, |S| S.accent_color.clear())));
	let mut Swatches = h_flex().flex_shrink_0().gap_2().items_center();
	for (I, c) in ACCENT_CHOICES.into_iter().enumerate() {
		let On = Current == Some(c);
		Swatches = Swatches.child(
			div()
				.id(("accent-choice", I))
				.size(px(24.))
				.rounded_full()
				.bg(gpui::rgb(c))
				.border_2()
				.border_color(if On { p.text } else { gpui::transparent_black() })
				.cursor_pointer()
				.on_click(move |_, _, Cx| settings::update(Cx, move |S| S.accent_color = fw_win::accent::to_hex(c))),
		);
	}
	Row = Row.child(Swatches);
	let Custom = Current.is_some_and(|c| !ACCENT_CHOICES.contains(&c));
	let Shown = S.accent_color.clone();
	Row = Row.child(Chip("accent-own", t!("Kendi rengim…"), Custom, p).on_click(move |_, Window, Cx| {
		crate::prompt::show(
			t!("Vurgu rengi"),
			Some(t!("Rengi #RRGGBB biçiminde yazın, örneğin #F7630C.").to_string()),
			Some((Shown.clone(), "#F7630C".to_string())),
			vec![
				crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, |text, _, Cx| {
					let color = accent_answer(&text.unwrap_or_default())?;
					settings::update(Cx, move |S| S.accent_color = color);
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);
	}));
	card(
		p,
		L::Palette,
		t!("Vurgu rengi"),
		Some(t!("Düğmelerin, seçimin ve vurguların rengi: Windows'unki, hazır renklerden biri ya da kendi yazdığınız renk.")),
		Row.into_any_element(),
	)

}

fn glass_choice_label() -> String {
	format!("HyperGlass ({})", t!("yalnızca GPU"))
}

fn backdrop_card(p: &Palette, S: &Settings) -> AnyElement {

	let Choices = if crate::settings::materials_available() {
		vec![
			(BackdropPref::Mica, "Mica".into()),
			(BackdropPref::MicaAlt, "Mica Alt".into()),
			(BackdropPref::Acrylic, t!("Akrilik").into()),
			(BackdropPref::Solid, t!("Düz").into()),
			(BackdropPref::Glass, glass_choice_label()),
		]
	} else {
		vec![
			(BackdropPref::Solid, t!("Düz").into()),
			(BackdropPref::Acrylic, t!("Akrilik").into()),
			(BackdropPref::Glass, glass_choice_label()),
		]
	};
	let Shown = if S.backdrop == BackdropPref::Glass { BackdropPref::Glass } else { S.backdrop_in_use() };
	let Control = dropdown("backdrop", p, Shown, Choices, |S, v| {
		if v == BackdropPref::Glass {
			crate::settings::set_glass_no_device(false);
		}
		S.backdrop = v
	});
	let mut Notes: Vec<String> = Vec::new();
	if S.backdrop == BackdropPref::Glass {
		match crate::settings::glass_gpu_block() {
			Some(true) => Notes.push(t!("HyperGlass yalnızca ekran kartıyla çizilir. Arayüz işlemciyle çizilirken (Sistem › Performans › Çizim) yerine Akrilik kullanılır.").to_string()),
			Some(false) => Notes.push(t!("Bu bilgisayarın ekran kartı HyperGlass'ı çizemiyor (Direct3D 11 gerekir); yerine Akrilik kullanılıyor. HyperGlass'ı yeniden seçmek bir kez daha dener.").to_string()),
			None => {}
		}
	}
	if !crate::settings::materials_available() && S.backdrop_in_use() != BackdropPref::Solid {
		Notes.push(t!("Bu Windows sürümünde malzeme yalnızca ana pencereye uygulanır; menüler ve açılır pencereler düz kalır.").to_string());
	}
	if S.backdrop_in_use() == BackdropPref::Glass || crate::glass::forced() {
		Notes.push(t!("Pencerenin arkasındaki görüntüyü gerçek cam gibi büker ve buzlar. Ekranı canlı izleyip her değişiklikte yeniden çizdiği için Mica'dan daha fazla ekran kartı ve pil kullanır.").to_string());
		if fw_win::glass::capture_mode() == fw_win::glass::CaptureMode::Affinity {
			Notes.push(t!("Bu Windows sürümünde ya da ekran görüntüsü kenarlığı izni kapalıyken foldwick pencereleri ekran görüntülerinde, kayıtlarda ve ekran paylaşımında görünmez.").to_string());
		}
		if let Some(Why) = crate::glass::failure() {
			Notes.push(t!("Cam başlatılamadı: {reason}. Akrilik kullanılıyor.").replace("{reason}", &Why));
		}
	}
	shell(p)
		.child(card_body(
			p,
			L::Layers,
			t!("Pencere arka planı").into(),
			crate::settings::materials_available().then(|| t!("Mica duvar kâğıdınızdan ton alır; HyperGlass pencerenin arkasındakini gösterir ve ekran görüntülerinde görünmez.").into()),
			Some(Control),
		))
		.children(Notes.into_iter().map(|n| div().pl(px(56.)).pr_4().pb_3().text_xs().text_color(p.text_secondary).child(n)))
		.child({
			let Row = sub(
				p,
				t!("ClearType yazı"),
				Some(t!("Pencereler ve düz menüler opak olur, yazılar Windows'un ClearType yumuşatmasıyla çizilir. Yeniden açılan pencerelerde geçerli olur.")),
				sw("solid-cleartype", p, S.solid_cleartype, |S, v| S.solid_cleartype = v),
			);
			if S.backdrop_in_use() == BackdropPref::Solid { Row } else { inert_with_line(p, 56., t!("Yalnızca “{x}” açıkken işe yarar.").replace("{x}", t!("Düz")), Row) }
		})
		.into_any_element()

}

fn glass_preset_card(p: &Palette, S: &Settings) -> AnyElement {

	use crate::glass_preset::Preset;
	use crate::settings_cards::{Card, cards, glass_preview, note_line, note_pick};
	let Now = crate::glass_preset::of(S);
	let mut List: Vec<Card> = Preset::ALL
		.into_iter()
		.map(|Preset| {
			let Line = match Preset {
				Preset::Everywhere => t!("Pencere, menüler, Dock, Alt+Tab ve Aç / Kaydet penceresi"),
				Preset::DockOnly => t!("Pencere Mica kalır; Dock ve Alt+Tab cam"),
				Preset::None => t!("Pencere ve Dock düz ya da Mica; kayıt ve ekran paylaşımı için"),
			};
			Card {
				label: glass_preset_name(Some(Preset)).into(),
				tip: Some(Line.into()),
				preview: glass_preview(p, Some(Preset)),
				selected: Now == Some(Preset),
				pick: Some(std::rc::Rc::new(move |Window: &mut Window, Cx: &mut App| {
					let Before = Cx.global::<Settings>().clone();
					choose_glass(Preset, Cx);
					note_pick("glass-preset", Before, &[], Window, Cx);
				})),
			}
		})
		.collect();
	if Now.is_none() {
		List.push(Card { label: t!("Özel").into(), tip: Some(t!("Aşağıdaki ayarlar bunlardan birine uymuyor").into()), preview: glass_preview(p, None), selected: true, pick: None });
	}
	let Desc = t!("Camın nerede olacağını tek seçimle belirleyin; aşağıdaki ayarlar ince ayar için kalır.");
	shell(p)
		.child(card_body(p, L::Sparkles, t!("Cam").into(), Some(Desc.into()), None))
		.child(cards("glass-preset", p, List, true))
		.children(note_line(p, "glass-preset"))
		.child(div().pl(px(56.)).pr_4().pb_3().text_xs().text_color(p.text_secondary).child(t!("HyperGlass ekran görüntülerine, kayıtlara ve ekran paylaşımına (OBS, Discord aramaları) girmez. Bunlar için “Cam yok”u seçin.")))
		.into_any_element()

}

fn choose_glass(Preset: crate::glass_preset::Preset, Cx: &mut App) {

	if Preset == crate::glass_preset::Preset::Everywhere {
		crate::settings::set_glass_no_device(false);
	}
	settings::update(Cx, |S| crate::glass_preset::apply(S, Preset));

}

pub(crate) fn glass_preset_name(Preset: Option<crate::glass_preset::Preset>) -> &'static str {

	use crate::glass_preset::Preset;
	match Preset {
		Some(Preset::Everywhere) => t!("Her yerde cam"),
		Some(Preset::DockOnly) => t!("Yalnızca Dock'ta cam"),
		Some(Preset::None) => t!("Cam yok"),
		None => t!("Özel"),
	}

}

pub(crate) fn glass_preset_select(p: &Palette, S: &Settings) -> AnyElement {

	use crate::glass_preset::Preset;
	let Now = crate::glass_preset::of(S);
	select_box("ov-glass", p, glass_preset_name(Now), move |_| {
		Preset::ALL.into_iter().map(|Preset| Choice::new(glass_preset_name(Some(Preset)), Now == Some(Preset), move |_, Cx| if Now != Some(Preset) { choose_glass(Preset, Cx) })).collect()
	})

}

fn hyperglass_tuning(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let Window = S.backdrop_in_use() == BackdropPref::Glass || crate::glass::forced();
	let Unused = (!(Window || crate::dock_page::draws_glass(S))).then_some(t!("Şu an HyperGlass'ı kullanan bir şey yok: pencerenin arka planı HyperGlass değil, Dock da kapalı ya da düz."));
	hyperglass_card(p, S, Unused, Cx)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hg {
	Frost,
	Tint,
	Refraction,
	Saturation,
	Surface,
}

impl Hg {
	const ALL: [Hg; 5] = [Hg::Frost, Hg::Tint, Hg::Refraction, Hg::Saturation, Hg::Surface];

	fn get(self, S: &Settings) -> u8 {
		match self {
			Hg::Frost => S.hg_frost,
			Hg::Tint => S.hg_tint,
			Hg::Refraction => S.hg_refraction,
			Hg::Saturation => S.hg_saturation,
			Hg::Surface => S.hg_surface,
		}
		.min(100)
	}

	fn set(self, S: &mut Settings, v: u8) {

		let v = v.min(100);
		match self {
			Hg::Frost => S.hg_frost = v,
			Hg::Tint => S.hg_tint = v,
			Hg::Refraction => S.hg_refraction = v,
			Hg::Saturation => S.hg_saturation = v,
			Hg::Surface => S.hg_surface = v,
		}

	}

	fn title(self) -> &'static str {
		match self {
			Hg::Frost => t!("Bulanıklık"),
			Hg::Tint => t!("Ton"),
			Hg::Refraction => t!("Kenar kırılması"),
			Hg::Saturation => t!("Renk doygunluğu"),
			Hg::Surface => t!("Yüzey örtüsü"),
		}
	}

	fn desc(self) -> &'static str {
		match self {
			Hg::Frost => t!("Camın arkasındaki görüntünün ne kadar bulanık olacağı. En solda cam berraktır."),
			Hg::Tint => t!("Temanın tonunun görüntünün üstündeki payı. Koyu temada görüntüyü biraz da karartır."),
			Hg::Refraction => t!("Camın kenarlarının arkasındaki görüntüyü ne kadar büktüğü."),
			Hg::Saturation => t!("Camdan görünen renklerin canlılığı."),
			Hg::Surface => t!("Uygulamanın kendi yüzeylerinin camın üstündeki örtüsü. En solda örtü yoktur; yazılar zor okunabilir."),
		}
	}
}

const SLIDER_W: f32 = 220.;
const THUMB: f32 = 18.;

#[cfg(test)]
fn slider_value_at(X: f32, Left: f32, Width: f32, Thumb: f32) -> u8 {
	slider_position_at(X, Left, Width, Thumb, 100)
}

fn slider_position_at(X: f32, Left: f32, Width: f32, Thumb: f32, Max: u8) -> u8 {

	let Run = (Width - Thumb).max(1.0);
	(((X - Left - Thumb / 2.0) / Run).clamp(0.0, 1.0) * f32::from(Max)).round() as u8

}

static HG_DRAG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);

static SLIDER_HELD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);

#[cfg(test)]
fn slider_key(Value: u8, Key: &str, Shift: bool) -> Option<u8> {
	slider_key_in(Value, Key, Shift, 100, 10)
}

fn slider_key_in(Value: u8, Key: &str, Shift: bool, Max: u8, Big: u8) -> Option<u8> {

	let Step = if Shift { Big } else { 1 };
	let v = Value.min(Max);
	Some(match Key {
		"left" | "down" => v.saturating_sub(Step),
		"right" | "up" => v.saturating_add(Step).min(Max),
		"pagedown" => v.saturating_sub(Big),
		"pageup" => v.saturating_add(Big).min(Max),
		"home" => 0,
		"end" => Max,
		_ => return None,
	})

}

#[derive(Clone)]
struct SliderDrag(usize);

struct SliderGhost;
impl Render for SliderGhost {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		div()
	}
}

fn slider(Which: Hg, p: &Palette, Value: u8, Focus: FocusHandle, Dragging: bool) -> AnyElement {

	let Spec = SliderSpec {
		id: Which as usize,
		max: 100,
		big: 10,
		get: std::rc::Rc::new(move |Cx| Which.get(Cx.global::<Settings>())),
		apply: std::rc::Rc::new(move |v, Cx| {
			if Which.get(Cx.global::<Settings>()) != v {
				settings::update_live(Cx, |S| Which.set(S, v));
			}
		}),
		release: None,
	};
	slider_for(Spec, p, Value, Focus, Dragging)

}

#[derive(Clone)]
pub(crate) struct SliderSpec {
	pub id: usize,
	pub max: u8,
	pub big: u8,
	pub get: std::rc::Rc<dyn Fn(&App) -> u8>,
	pub apply: SliderStep,
	pub release: Option<SliderEnd>,
}

pub(crate) type SliderStep = std::rc::Rc<dyn Fn(u8, &mut App)>;
pub(crate) type SliderEnd = std::rc::Rc<dyn Fn(&mut App)>;

pub(crate) fn slider_for(Spec: SliderSpec, p: &Palette, Value: u8, Focus: FocusHandle, Dragging: bool) -> AnyElement {

	let Id = Spec.id;
	let Max = Spec.max.max(1);
	let Value = Value.min(Max);
	let Frac = f32::from(Value) / f32::from(Max);
	let Liquid = p.liquid;
	let ThumbW = if Liquid { crate::liquid::SL_REST_W } else { THUMB };
	let Group: Option<SharedString> = Liquid.then(|| format!("hg-slider-{Id}").into());
	let Bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
	let (ApplyDown, ApplyDrag, ApplyKey) = (Spec.apply.clone(), Spec.apply.clone(), Spec.apply.clone());
	let (BDown, FDown) = (Bounds.clone(), Focus.clone());
	let (BDrag, BProbe) = (Bounds.clone(), Bounds.clone());
	let Root = div()
		.id(("hg-slider", Id))
		.when_some(Group.clone(), |D, G| D.group(G))
		.relative()
		.w(px(SLIDER_W))
		.h(px(24.))
		.flex_shrink_0()
		.cursor_pointer()
		.rounded(px(12.))
		.border_1()
		.border_color(transparent_black())
		.track_focus(&Focus)
		.focus(|S| S.border_color(p.accent))
		.child(canvas(move |B, _, _| BProbe.set(B), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
	let Root = if let Some(Group) = Group {
		let (Track, Lane) = crate::liquid::slider_parts(Id, Group, p, SLIDER_W - 2.0 * crate::liquid::SL_BORDER, Frac, Dragging);
		Root.child(Track).child(Lane)
	} else {
		Root.child(
			div()
				.absolute()
				.left(px(THUMB / 2.0))
				.right(px(THUMB / 2.0))
				.top(px(10.))
				.h(px(4.))
				.rounded_full()
				.bg(p.pressed)
				.child(div().h_full().rounded_full().bg(p.accent).w(relative(Frac))),
		)
		.child(
			div().absolute().top(px(3.)).left_0().right(px(THUMB)).h(px(THUMB)).child(
				div()
					.absolute()
					.top_0()
					.left(relative(Frac))
					.size(px(THUMB))
					.rounded_full()
					.bg(p.card_bg)
					.border_1()
					.border_color(p.border)
					.child(div().m(px(4.)).size(px(8.)).rounded_full().bg(p.accent)),
			),
		)
	};
	let Root = Root
		.on_mouse_down(MouseButton::Left, move |E, Window, Cx| {
			Window.focus(&FDown, Cx);
			SLIDER_HELD.store(Id, std::sync::atomic::Ordering::Relaxed);
			let B = BDown.get();
			ApplyDown(slider_position_at(f32::from(E.position.x), f32::from(B.left()), f32::from(B.size.width), ThumbW, Max), Cx);
			Cx.stop_propagation();
		})
		.on_drag(SliderDrag(Id), |_, _, _, Cx| Cx.new(|_| SliderGhost))
		.on_drag_move(move |E: &DragMoveEvent<SliderDrag>, Window, Cx| {
			if E.drag(Cx).0 == Id {
				if Liquid && HG_DRAG.swap(Id, std::sync::atomic::Ordering::Relaxed) != Id {
					Window.refresh();
				}
				let B = BDrag.get();
				ApplyDrag(slider_position_at(f32::from(E.event.position.x), f32::from(B.left()), f32::from(B.size.width), ThumbW, Max), Cx);
			}
		})
		.capture_key_down({
			let Get = Spec.get.clone();
			let Big = Spec.big;
			move |Ev: &KeyDownEvent, _, Cx| {
				let Now = Get(Cx);
				if let Some(v) = slider_key_in(Now, Ev.keystroke.key.as_str(), Ev.keystroke.modifiers.shift, Max, Big) {
					ApplyKey(v, Cx);
					Cx.stop_propagation();
				}
			}
		});
	let Release = Spec.release.clone();
	if !Liquid && Release.is_none() {
		return Root.into_any_element();
	}
	let (ReleaseIn, ReleaseOut) = (Release.clone(), Release);
	Root.on_mouse_up(MouseButton::Left, move |_, Window, Cx| {
		HG_DRAG.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
		Window.refresh();
		if let Some(r) = &ReleaseIn
			&& SLIDER_HELD.swap(usize::MAX, std::sync::atomic::Ordering::Relaxed) == Id
		{
			r(Cx);
		}
	})
	.on_mouse_up_out(MouseButton::Left, move |_, Window, Cx| {
		HG_DRAG.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
		Window.refresh();
		if let Some(r) = &ReleaseOut
			&& SLIDER_HELD.swap(usize::MAX, std::sync::atomic::Ordering::Relaxed) == Id
		{
			r(Cx);
		}
	})
	.into_any_element()

}

#[cfg(windows)]
pub(crate) fn slider_frozen(p: &Palette, Value: u8, Max: u8) -> AnyElement {

	let Frac = if Max == 0 { 0.0 } else { (Value.min(Max) as f32) / (Max as f32) };
	div()
		.relative()
		.w(px(SLIDER_W))
		.h(px(24.))
		.flex_shrink_0()
		.opacity(0.42)
		.child(
			div()
				.absolute()
				.left(px(THUMB / 2.0))
				.right(px(THUMB / 2.0))
				.top(px(10.))
				.h(px(4.))
				.rounded_full()
				.bg(p.pressed)
				.child(div().h_full().rounded_full().bg(p.text_secondary).w(relative(Frac))),
		)
		.child(
			div().absolute().top(px(3.)).left_0().right(px(THUMB)).h(px(THUMB)).child(
				div()
					.absolute()
					.top_0()
					.left(relative(Frac))
					.size(px(THUMB))
					.rounded_full()
					.bg(p.card_bg)
					.border_1()
					.border_color(p.border)
					.child(div().m(px(4.)).size(px(8.)).rounded_full().bg(p.text_secondary)),
			),
		)
		.into_any_element()

}

pub(crate) fn slider_dragged(Cx: &App, Id: usize) -> bool {

	if !Cx.has_active_drag() {
		HG_DRAG.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
		return false;
	}
	HG_DRAG.load(std::sync::atomic::Ordering::Relaxed) == Id

}

pub(crate) fn hg_focus(Cx: &mut App, I: usize) -> FocusHandle {

	while ui(Cx).hg_focus.len() <= I {
		let h = Cx.focus_handle();
		ui(Cx).hg_focus.push(h);
	}
	ui(Cx).hg_focus[I].clone()

}

fn hyperglass_card(p: &Palette, S: &Settings, Unused: Option<&'static str>, Cx: &mut App) -> AnyElement {

	let Reset = button("hg-reset", p, t!("Varsayılana dön"), |_, Cx| settings::update(Cx, |S| S.reset_hyperglass()));
	let DragOn = Cx.has_active_drag();
	if !DragOn {
		HG_DRAG.store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
	}
	let Focus = Hg::ALL.map(|Which| hg_focus(Cx, Which as usize));
	expander(
		"hyperglass",
		p,
		L::Sparkles,
		t!("HyperGlass ayarları"),
		Some(t!("Cam görünümünü ayarlayın. Değişiklikler açık tüm pencerelerde hemen görünür.")),
		Some(Reset),
		move || {
			let mut Rows: Vec<AnyElement> = Vec::new();
			for (Which, Focus) in Hg::ALL.into_iter().zip(Focus) {
				let Value = Which.get(S);
				let Dragging = DragOn && HG_DRAG.load(std::sync::atomic::Ordering::Relaxed) == Which as usize;
				let Control = h_flex()
					.gap_3()
					.items_center()
					.child(slider(Which, p, Value, Focus, Dragging))
					.child(div().w(px(32.)).flex_shrink_0().text_right().text_sm().text_color(p.text_secondary).child(Value.to_string()))
					.into_any_element();
				Rows.push(sub(p, Which.title(), Some(Which.desc()), Control));
			}
			Rows.push(sub(
				p, t!("Ekranı kaplayan pencerelerde kenar kırılmasını kapat"), None,
				sw("hg-flat-maximized", p, S.hg_flat_maximized, |S, v| S.hg_flat_maximized = v),
			));
			Rows.push(sub(
				p,
				t!("Odakta değilken camı dondur"),
				Some(t!("Öndeki pencere değilse ve imleç üstünde durmuyorsa camın son görüntüsü kalır; arkada ne değişirse değişsin hiçbir şey yakalanmaz ya da çizilmez. Pencere öne gelince cam yeniden akar.")),
				sw("hg-freeze", p, S.hg_freeze_behind, |S, v| S.hg_freeze_behind = v),
			));
			match Unused {
				Some(Why) => {
					let Line = div().pl(px(56.)).pr_4().py_2().child(typography::CAPTION.apply(div()).whitespace_normal().text_color(p.text_secondary).child(Why)).into_any_element();
					std::iter::once(Line).chain(Rows.into_iter().map(inert_row)).collect()
				}
				None => Rows,
			}
		},
		Cx,
	)

}

#[derive(Clone, Copy)]
enum BlurKnob {
	Opacity,
	Length,
	Speed,
}

impl BlurKnob {
	const ALL: [BlurKnob; 3] = [BlurKnob::Opacity, BlurKnob::Length, BlurKnob::Speed];

	fn id(self) -> usize {
		7 + self as usize
	}

	fn range(self) -> (u8, u8) {
		match self {
			BlurKnob::Opacity => (5, 100),
			BlurKnob::Length => (fw_win::cursor_blur::MIN_LENGTH, fw_win::cursor_blur::MAX_LENGTH),
			BlurKnob::Speed => (5, 100),
		}
	}

	fn get(self, S: &Settings) -> u8 {

		let (Lo, Hi) = self.range();
		match self {
			BlurKnob::Opacity => S.cursor_blur_opacity,
			BlurKnob::Length => S.cursor_blur_length,
			BlurKnob::Speed => S.cursor_blur_speed,
		}
		.clamp(Lo, Hi)

	}

	fn set(self, S: &mut Settings, v: u8) {
		match self {
			BlurKnob::Opacity => S.cursor_blur_opacity = v,
			BlurKnob::Length => S.cursor_blur_length = v,
			BlurKnob::Speed => S.cursor_blur_speed = v,
		}
	}

	fn title(self) -> &'static str {
		match self {
			BlurKnob::Opacity => t!("Opaklık"),
			BlurKnob::Length => t!("İz uzunluğu"),
			BlurKnob::Speed => t!("Başlangıç hızı"),
		}
	}

	fn desc(self) -> &'static str {
		match self {
			BlurKnob::Opacity => t!("İmlece en yakın kopyanın ne kadar belirgin olacağı."),
			BlurKnob::Length => t!("İzin imlecin yolunu kaç milisaniye geriden izleyeceği. Uzun iz daha çok bulanık görünür."),
			BlurKnob::Speed => t!("İzin hangi hızdan sonra başlayacağı, saniyede santimetre. Yavaş harekette iz olmaz."),
		}
	}

	fn shown(self, v: u8) -> String {
		match self {
			BlurKnob::Opacity => crate::i18n::pct(f32::from(v)),
			BlurKnob::Length => format!("{v} ms"),
			BlurKnob::Speed => v.to_string(),
		}
	}
}

fn cursor_blur_card(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let Title = t!("İmleç hareket bulanıklığı");
	let Desc = t!("Fare hızlı hareket ederken imlecin arkasında, kendi resminin soluklaşan kopyalarından bir iz. Bütün ekranlarda ve her programda. Tam ekran oyunlarda ve sunumlarda çizilmez.");
	let Toggle = sw("cursor-blur", p, S.cursor_blur, |S, v| S.cursor_blur = v);
	if !S.cursor_blur {
		if collecting() {
			for Knob in BlurKnob::ALL {
				note_setting(Knob.title(), Some(Knob.desc()));
			}
			note_setting(t!("Hızlıyken gerçek imleci gizle"), Some(t!("Fare çok hızlı giderken imleç gizlenir, yalnızca bulanıklık görünür; yavaşlayınca ya da durunca hemen geri gelir.")));
		}
		return card(p, L::MousePointer, Title, Some(Desc), Toggle);
	}
	let mut Rows: Vec<AnyElement> = Vec::new();
	for Knob in BlurKnob::ALL {
		let (Lo, Hi) = Knob.range();
		let Value = Knob.get(S);
		let Spec = SliderSpec {
			id: Knob.id(),
			max: Hi - Lo,
			big: 10,
			get: std::rc::Rc::new(move |Cx| Knob.get(Cx.global::<Settings>()) - Lo),
			apply: std::rc::Rc::new(move |Pos, Cx| {
				let v = (Lo + Pos).min(Hi);
				if Knob.get(Cx.global::<Settings>()) != v {
					settings::update_live(Cx, move |S| Knob.set(S, v));
				}
			}),
			release: Some(std::rc::Rc::new(|Cx| settings::update(Cx, |_| {}))),
		};
		let Control = h_flex()
			.gap_3()
			.items_center()
			.child(slider_for(Spec, p, Value - Lo, hg_focus(Cx, Knob.id()), slider_dragged(Cx, Knob.id())))
			.child(div().w(px(40.)).flex_shrink_0().text_right().text_sm().text_color(p.text_secondary).child(Knob.shown(Value)))
			.into_any_element();
		Rows.push(sub(p, Knob.title(), Some(Knob.desc()), Control));
	}
	Rows.push(sub(
		p,
		t!("Hızlıyken gerçek imleci gizle"),
		Some(t!("Fare çok hızlı giderken imleç gizlenir, yalnızca bulanıklık görünür; yavaşlayınca ya da durunca hemen geri gelir.")),
		sw("cursor-blur-hide", p, S.cursor_blur_hide, |S, v| S.cursor_blur_hide = v),
	));
	shell(p)
		.child(card_body(p, L::MousePointer, Title.into(), Some(Desc.into()), Some(Toggle)))
		.child(div().h(px(1.)).bg(p.divider))
		.child(v_flex().py_1().children(Rows))
		.into_any_element()

}

fn selection_fade_card(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let Value = crate::settings::selection_fade_ms(S);
	let Spec = SliderSpec {
		id: 14,
		max: 16,
		big: 4,
		get: std::rc::Rc::new(|Cx| (crate::settings::selection_fade_ms(Cx.global::<Settings>()) / 25) as u8),
		apply: std::rc::Rc::new(|Pos, Cx| {
			let v = u16::from(Pos) * 25;
			if crate::settings::selection_fade_ms(Cx.global::<Settings>()) != v {
				settings::update_live(Cx, move |S| S.selection_fade_ms = v);
			}
		}),
		release: Some(std::rc::Rc::new(|Cx| settings::update(Cx, |_| {}))),
	};
	let Control = h_flex()
		.gap_3()
		.items_center()
		.child(slider_for(Spec, p, (Value / 25) as u8, hg_focus(Cx, 14), slider_dragged(Cx, 14)))
		.child(div().w(px(52.)).flex_shrink_0().text_right().text_sm().text_color(p.text_secondary).child(format!("{Value} ms")))
		.into_any_element();
	card(
		p,
		L::MousePointer,
		t!("Masaüstü seçiminin solması"),
		Some(t!("Bıraktıktan sonra masaüstündeki seçim dikdörtgeninin ne kadar sürede solacağı. Varsayılan, KDE Plasma'nın 100 ms'si; 0 anında kaybolur. Animasyonlar ayarına uyar.")),
		Control,
	)

}

fn appearance(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	let mut v: Vec<(AppearanceGroup, AnyElement)> = vec![
		(ag(AppearanceGroup::Theme), shell(p)
			.child(card_body(p, L::SunMoon, t!("Tema").into(), None, None))
			.child(crate::settings_cards::pick_cards(
				"theme",
				p,
				S.theme,
				vec![(ThemePref::System, t!("Sistem ayarını kullan").into()), (ThemePref::Light, crate::i18n::tx("Açık", "Light").into()), (ThemePref::Dark, t!("Koyu").into()), (ThemePref::Black, t!("Siyah (OLED)").into())],
				crate::settings_cards::theme_preview,
				true,
				vec!["theme"],
				|S, v| S.theme = v,
			))
			.into_any_element()),
		(ag(AppearanceGroup::Theme), card(
			p,
			L::Image,
			t!("Dosya ve klasör simgeleri").into(),
			Some(t!("Dosya ve klasör simgeleri. Sistem simgelerini kullanır; Freedesktop paketlerini listeden seçin ya da klasörü açın. Paketin varyasyonları varsa ayrıca seçilebilir.").into()),
			v_flex()
				.gap_2()
				.items_start()
				.child(
					h_flex()
						.gap_2()
						.items_center()
						.child(icon_pack_dropdown(p))
						.child(icon_button("icon-theme-folder", p, L::FolderOpen, t!("Gözat"), open_icon_themes_folder)),
				)
				.children(icon_variant_dropdown(p))
				.into_any_element(),
		)),
		(ag(AppearanceGroup::Glass), glass_preset_card(p, S)),
		(ag(AppearanceGroup::Glass), backdrop_card(p, S)),
		(ag(AppearanceGroup::Glass), card(
			p,
			L::Layers,
			t!("Menü arka planı"),
			Some(t!("Bağlam menülerinin ve açılır listelerin arka planını belirler. Renkler seçili temayı izler.")),
			dropdown(
				"menu-material",
				p,
				S.menu_material,
				vec![
					(settings::MenuMaterial::Automatic, t!("Pencereyle aynı").into()),
					(settings::MenuMaterial::Mica, "Mica".into()),
					(settings::MenuMaterial::MicaAlt, "Mica Alt".into()),
					(settings::MenuMaterial::Acrylic, t!("Akrilik").into()),
					(settings::MenuMaterial::Solid, t!("Düz").into()),
					(settings::MenuMaterial::Glass, "HyperGlass".into()),
				],
				|S, v| S.menu_material = v,
			),
		)),
		(ag(AppearanceGroup::Glass), hyperglass_tuning(p, S, Cx)),
		(ag(AppearanceGroup::Theme), accent_card(p, S)),
		(ag(AppearanceGroup::Theme), accent_parts_card(p, S, Cx)),
		(ag(AppearanceGroup::Tabs), card(
			p,
			L::AppWindow,
			t!("Sekmeler adları kadar geniş"),
			Some(t!("Kapalıyken bütün sekmeler eşit genişlikte. Açıkken her sekme adına göre genişler, en az 72 ve en çok 220 piksel.")),
			sw("tabs-fit", p, S.tabs_fit_names, |S, v| S.tabs_fit_names = v),
		)),
		(ag(AppearanceGroup::Tabs), card(
			p,
			L::FolderOpen,
			t!("Sekmede klasörün yolu"),
			Some(t!("Sekme, klasörün adı yerine tam yolunu küçük yazıyla gösterir; sığmayan yolun başı kesilir, sonu görünür.")),
			sw("tab-path", p, S.tab_shows_path, |S, v| S.tab_shows_path = v),
		)),
		(ag(AppearanceGroup::Toolbar), card(
			p,
			L::Bookmark,
			t!("Yer imleri çubuğu"),
			Some(t!("Adres çubuğunun altında, tarayıcılardaki gibi; tarayıcıların yer imi dosyalarını (HTML) içe ve dışa aktarır")),
			sw("bookmarks-bar", p, S.bookmarks_bar, |S, v| S.bookmarks_bar = v),
		)),
		(ag(AppearanceGroup::Toolbar), card(
			p,
			L::Bookmark,
			t!("Sürüklenen yer imine yer açılsın"),
			Some(t!("Sürüklenen yer imi yeni yerini hemen alır, diğerleri kayar (tarayıcı sekmeleri gibi)")),
			sw("bookmarks-live", p, S.bookmarks_live_drag, |S, v| S.bookmarks_live_drag = v),
		)),
		(ag(AppearanceGroup::Tabs), card(
			p,
			L::SquareTerminal,
			t!("Sekmelerde terminal düğmesi"),
			Some(t!("Her klasör sekmesinde, o klasörde bir terminal açan düğme.")),
			sw("tab-terminal", p, S.tab_terminal_button, |S, v| S.tab_terminal_button = v),
		)),
		(ag(AppearanceGroup::Tabs), card(
			p,
			L::AppWindow,
			t!("Etkin olmayan sekmeler"),
			Some(t!("Etkin olmayan sekmeler arasında ayırıcı çizgi, ince çerçeve ya da yumuşak dolgu gösterir; açık sekmeler birbirinden ayrılır.")),
			dropdown(
				"inactive-tab-style",
				p,
				S.inactive_tab_style,
				vec![
					(InactiveTabStyle::Off, t!("Kapalı").into()),
					(InactiveTabStyle::Dividers, t!("Ayırıcı çizgiler").into()),
					(InactiveTabStyle::ThickDividers, t!("Kalın ayırıcılar").into()),
					(InactiveTabStyle::Outlines, t!("İnce çerçeve").into()),
					(InactiveTabStyle::Pills, t!("Yumuşak dolgu").into()),
				],
				|S, v| S.inactive_tab_style = v,
			),
		)),
		(ag(AppearanceGroup::Tabs), {
			let (Pp, collapsed) = (*p, S.vertical_tabs_collapsed);
			toggle_expander(
				"vertical-tabs",
				p,
				L::PanelLeft,
				t!("Dikey sekmeler"),
				Some(t!("Sekmeler, tarayıcılardaki dikey sekmeler gibi pencerenin solunda bir sütunda durur; üstte bir şeritte değil.")),
				S.vertical_tabs,
				|S, v| S.vertical_tabs = v,
				move || {
					vec![Kid::of(sub(
						&Pp,
						t!("Daraltılmış sekme sütunu"),
						Some(t!("Soldaki sekme sütunu ince bir simge şeridi olur; üstündeki düğmeyle yeniden açılır.")),
						switch("vertical-tabs-collapsed", &Pp, collapsed, move |_, Cx| settings::update(Cx, |S| S.vertical_tabs_collapsed = !collapsed)),
					))]
				},
				Cx,
			)
		}),
		(ag(AppearanceGroup::Window), card(
			p,
			L::Activity,
			t!("Animasyonlar"),
			Some(t!("Dock'un simgeleri işaretçinin altında yine büyür, yalnızca yumuşak geçiş olmadan. Büyümeyi durdurmak için: Dock'un görünüşü › Simge büyütme › Kapalı.")),
			dropdown(
				"animations",
				p,
				S.animations,
				vec![
					(AnimPref::System, t!("Windows ayarına uy").into()),
					(AnimPref::On, t!("Açık").into()),
					(AnimPref::Off, t!("Kapalı").into()),
				],
				|S, v| S.animations = v,
			),
		)),
		(ag(AppearanceGroup::Window), selection_fade_card(p, S, Cx)),
		(ag(AppearanceGroup::Window), card(
			p,
			L::Layers,
			t!("Klasör geçişleri"),
			Some(t!("Klasörler ve sekmeler arasında geçerken WinUI benzeri kısa kayma ve belirme animasyonu. Hiçbir işi geciktirmez.")),
			dropdown(
				"folder-animations",
				p,
				S.folder_animations,
				vec![
					(FolderAnimPref::Off, t!("Kapalı").into()),
					(FolderAnimPref::Auto, t!("Otomatik (WinUI)").into()),
					(FolderAnimPref::BottomToTop, t!("Alttan üste").into()),
					(FolderAnimPref::TopToBottom, t!("Üstten alta").into()),
					(FolderAnimPref::RightToLeft, t!("Sağdan sola").into()),
					(FolderAnimPref::LeftToRight, t!("Soldan sağa").into()),
				],
				|S, v| S.folder_animations = v,
			),
		)),
		(ag(AppearanceGroup::Window), card(
			p,
			L::Layers,
			t!("Sekme değiştirirken de geçiş oynat"),
			Some(t!("Kapalıyken klasör geçişleri yalnızca klasör değiştirirken oynar, açık sekmeler arasında geçerken oynamaz.")),
			sw("folder-animations-on-tabs", p, S.folder_animations_on_tabs, |S, v| S.folder_animations_on_tabs = v),
		)),
		(ag(AppearanceGroup::Window), card(
			p,
			L::Folder,
			t!("Windows Dosya Gezgini gibi görünsün"),
			None,
			sw("windows-file-explorer-theme", p, S.windows_file_explorer_theme, |S, v| S.windows_file_explorer_theme = v),
		)),
		(ag(AppearanceGroup::Window), card(
			p,
			L::Ruler,
			t!("Dosya Gezgini'nin boyutları ve aralıkları"),
			Some(t!("Windows Dosya Gezgini görünümünde onun ölçüleri: listede ve kenar çubuğunda 12 piksel Segoe UI (açık temada siyah), Ayrıntılar satırları 28, kenar çubuğu satırları 32 piksel")),
			sw("explorer-metrics", p, S.explorer_metrics, |S, v| S.explorer_metrics = v),
		)),
		(ag(AppearanceGroup::Window), card(
			p,
			L::Menu,
			t!("Kompakt menüler"),
			Some(t!("Windows Dosya Gezgini görünümünde menüler Windows'un kendi menüsü boyutunda olur: daha sık satırlar ve 12 piksel yazı")),
			sw("compact-menus", p, S.compact_menus, |S, v| S.compact_menus = v),
		)),
		(ag(AppearanceGroup::Window), card(
			p,
			L::PanelTop,
			t!("Komut çubuğu yalnızca listenin üstünde"),
			Some(t!("Windows Dosya Gezgini görünümünde komut çubuğu kenar çubuğunun üstüne uzanmaz, bu görünüm kapalıyken olduğu gibi yalnızca listenin üstünde durur")),
			sw("commandbar-over-list", p, S.commandbar_over_list, |S, v| S.commandbar_over_list = v),
		)),
		(ag(AppearanceGroup::Toolbar), card(
			p,
			L::House,
			t!("Araç çubuğu Ana Sayfa'da da kalsın"),
			Some(t!("Ana Sayfa açıkken komut çubuğu gizlenmez, düğmeleri soluk kalır: çift bölmede bölmeler arasında geçince listeler yerinden oynamaz")),
			if S.windows_file_explorer_theme {
				sw("commandbar-on-home", p, S.commandbar_on_home_explorer_look, |S, v| S.commandbar_on_home_explorer_look = v)
			} else {
				sw("commandbar-on-home", p, S.commandbar_on_home, |S, v| S.commandbar_on_home = v)
			},
		)),
		(ag(AppearanceGroup::Toolbar), card(
			p,
			L::PanelTop,
			t!("Araç çubuğunun yüksekliği"),
			None,
			dropdown(
				"command-bar-height",
				p,
				S.command_bar_height,
				vec![
					(0u8, t!("Görünümün kendi yüksekliği").to_string()),
					(48, "48 px".to_string()),
					(44, "44 px".to_string()),
					(36, "36 px".to_string()),
				],
				|S, v| S.command_bar_height = v,
			),
		)),
		(ag(AppearanceGroup::Files), card(
			p,
			L::Rows3,
			t!("Sıkışık öğeler"),
			Some(t!("Explorer'ın sıkışık görünümü gibi: ayrıntılar görünümünde satırlar incelir, ızgarada öğeler birbirine ve adlar simgelerine yaklaşır. Her klasörde geçerlidir.")),
			sw("compact-items", p, S.compact_items, |S, v| S.compact_items = v),
		)),
		(ag(AppearanceGroup::Sidebar), card(
			p,
			L::PanelLeft,
			t!("Dar kenar çubuğu (yalnızca simgeler)"),
			Some(t!("Açıkken kenar çubuğu dar bir simge şeridine dönüşür ve üstüne gelince açılır. Kenarını sürükleyerek de değiştirebilirsiniz.")),
			sw("sidebar-rail", p, S.sidebar_rail, |S, v| S.sidebar_rail = v),
		)),
		(ag(AppearanceGroup::Files), card(
			p,
			L::Rows2,
			t!("Dönüşümlü satır renkleri"),
			Some(t!("Ayrıntılar, Liste ve Sütunlar görünümlerinde satırların biri açık biri koyu olur, yan yana satırlar daha kolay ayırt edilir.")),
			sw("alternating-rows", p, S.alternating_rows, |S, v| S.alternating_rows = v),
		)),
		(ag(AppearanceGroup::Files), card(
			p,
			L::Rows3,
			t!("Kılavuz çizgileri"),
			Some(t!("Ayrıntılar görünümünde satırların ve sütunların arasına ince çizgiler çizer. Her klasörde geçerlidir.")),
			dropdown(
				"grid-lines",
				p,
				S.grid_lines,
				vec![
					(crate::settings::GridLines::Off, t!("Yok").into()),
					(crate::settings::GridLines::Horizontal, t!("Yatay").into()),
					(crate::settings::GridLines::Vertical, t!("Dikey").into()),
					(crate::settings::GridLines::Both, t!("İkisi de").into()),
				],
				|S, v| S.grid_lines = v,
			),
		)),
		(ag(AppearanceGroup::Files), card(
			p,
			L::HardDrive,
			t!("Boyut sütununun birimi"),
			Some(t!("Ayrıntılar görünümünde bütün boyutlar aynı birimle yazılır, böylece kolayca karşılaştırılır. Otomatikte her boyut kendine uygun birimle yazılır.")),
			dropdown(
				"size-column-unit",
				p,
				S.size_column_unit,
				vec![
					(crate::settings::SizeUnit::Auto, t!("Otomatik").into()),
					(crate::settings::SizeUnit::Bytes, t!("Bayt").into()),
					(crate::settings::SizeUnit::Kb, "KB".into()),
					(crate::settings::SizeUnit::Mb, "MB".into()),
					(crate::settings::SizeUnit::Gb, "GB".into()),
				],
				|S, v| S.size_column_unit = v,
			),
		)),
		(ag(AppearanceGroup::Files), card(
			p,
			L::Paintbrush,
			t!("Seçili dosyalar"),
			Some(t!("Seçili dosya ve klasörler vurgu rengiyle bu güçte doldurulur; uzun listelerde daha kolay bulunurlar.")),
			dropdown(
				"selection-accent",
				p,
				S.selection_accent,
				vec![(0u8, t!("Sade gri").to_string()), (20, "20 %".to_string()), (35, "35 %".to_string()), (50, "50 %".to_string())],
				|S, v| S.selection_accent = v,
			),
		)),
		(ag(AppearanceGroup::Files), card(
			p,
			L::MoveVertical,
			t!("Son öğenin ötesine kaydır"),
			Some(t!("Pencereye sığmayan bir liste, son satırı en üste gelene kadar kaydırılabilir. Altında kalan boş yere sağ tıklayabilir veya dosya bırakabilirsiniz.")),
			sw("scroll-past-end", p, S.scroll_past_end, |S, v| S.scroll_past_end = v),
		)),
		(ag(AppearanceGroup::Files), {
			let (Pp, style) = (*p, S.heatmap_style);
			toggle_expander(
				"heatmap",
				p,
				L::CalendarClock,
				t!("Son değişiklikler ısı haritası"),
				Some(t!("Her öğenin kutusu ne kadar yakın zamanda değiştirildiğine göre hafifçe renklenir: en yeniler kırmızı, sonra turuncu, sarı, yeşil ve mavi; beş yıl ve daha eski olanlar mor. Sırala ve gruplandır menüsünden de açılıp kapatılır.")),
				S.heatmap,
				|S, v| S.heatmap = v,
				move || {
					vec![Kid::of(sub(
						&Pp,
						t!("Isı haritası stili"),
						Some(t!("Tüm satır: öğenin kutusu renklenir. Yaş sütunu: Ayrıntılar görünümünde yaş, renkli bir kutuyla ayrı bir sütunda gösterilir ve satırlar sade kalır; diğer görünümlerde satır renklenmeye devam eder.")),
						dropdown(
							"heatmap-style",
							&Pp,
							style,
							vec![(crate::settings::HeatStyle::Row, t!("Tüm satır").into()), (crate::settings::HeatStyle::Column, t!("Yaş sütunu").into())],
							|S, v| S.heatmap_style = v,
						),
					))]
				},
				Cx,
			)
		}),
		(ag(AppearanceGroup::Files), card(
			p,
			L::LayoutGrid,
			t!("Izgarada ad satırları"),
			Some(t!("Uzun adlar simgenin altında en çok bu kadar satıra yayılır")),
			dropdown("tile-name-lines", p, S.tile_name_lines.clamp(2, 4), vec![(2u8, "2".to_string()), (3, "3".to_string()), (4, "4".to_string())], |S, v| S.tile_name_lines = v),
		)),
		(ag(AppearanceGroup::Files), card(
			p,
			L::HardDrive,
			t!("Izgarada adın altında boyut"),
			Some(t!("Her öğenin altında boyutu yazar; klasörlerinki, boyutu biliniyorsa")),
			sw("tile-size-line", p, S.tile_size_line, |S, v| S.tile_size_line = v),
		)),
		(ag(AppearanceGroup::Files), card(
			p,
			L::MoveHorizontal,
			t!("Döşemeler satırı doldurur"),
			Some(t!("Izgara ve Kartlar'da döşemeler pencereyle genişler; sağda boş yer kalmaz")),
			sw("grid-fill-width", p, S.grid_fill_width, |S, v| S.grid_fill_width = v),
		)),
		(ag(AppearanceGroup::Window), card(
			p,
			L::Image,
			t!("foldwick'in kendi simgesi"),
			Some(t!("Başlat menüsündeki, masaüstündeki ve görev çubuğuna sabitlenmiş foldwick kısayollarının simgesi. Güncellemelerden sonra da kalır.")),
			h_flex()
				.gap_2()
				.child(button("app-icon-pick", p, t!("Seç…"), |Window, Cx| crate::app_icon::pick(Window, Cx)))
				.when(S.app_icon.is_some(), |D| D.child(button("app-icon-default", p, t!("Varsayılan"), |_, Cx| crate::app_icon::set(None, Cx))))
				.into_any_element(),
		)),
		(ag(AppearanceGroup::Window), card(
			p,
			L::PanelRight,
			t!("Kaydırma çubuğunu göster"),
			Some(t!("Ayrıntılar ve Izgara listelerinin sağında; sürükleyin ya da bir yere tıklayıp oraya atlayın.")),
			sw("scrollbar", p, S.show_scrollbar, |S, v| S.show_scrollbar = v),
		)),
	];
	if S.show_scrollbar {
		v.push((ag(AppearanceGroup::Window), card(
			p,
			L::PanelRight,
			t!("Kaydırma çubuğu hep görünsün"),
			Some(t!("Kapalıyken yalnızca kaydırırken görünür (Windows'ta kaydırma çubuklarını her zaman göster açıksa yine hep görünür).")),
			sw("scrollbar-always", p, S.scrollbar_always, |S, v| S.scrollbar_always = v),
		)));
	}
	let Tint = S.tint;
	let Pp = *p;
	let SwatchNow: AnyElement = match Tint {
		Some(c) => div().size(px(20.)).rounded(px(4.)).bg(rgb(c)).border_1().border_color(p.border).into_any_element(),
		None => div().text_sm().text_color(p.text_secondary).child(t!("Varsayılan")).into_any_element(),
	};
	v.push((ag(AppearanceGroup::Theme), expander(
		"tint",
		p,
		L::Paintbrush,
		t!("Arka plan rengi"),
		None,
		Some(SwatchNow),
		move || {
			let Tile = |Id: usize, Label: String, Color: Option<u32>, Selected: bool| {
				v_flex()
					.id(("tint", Id))
					.w(px(96.))
					.gap_1()
					.items_center()
					.p_1()
					.rounded(theme::RADIUS_SM)
					.border_1()
					.border_color(if Selected { Pp.accent } else { transparent_black() })
					.hover(|S| S.bg(Pp.pressed))
					.child(
						div()
							.w_full()
							.h(px(44.))
							.rounded(theme::RADIUS_SM)
							.border_1()
							.border_color(Pp.border)
							.when_some(Color, |D, c| D.bg(hsla_alpha(c, 0.55)))
							.when(Color.is_none(), |D| D.bg(Pp.content_bg)),
					)
					.child(div().text_xs().text_color(Pp.text_secondary).child(Label))
					.on_click(move |_, _, Cx| settings::update(Cx, |S| S.tint = Color))
			};
			let mut Grid = div().px_4().py_3().flex().flex_wrap().gap_2();
			Grid = Grid.child(Tile(0, t!("Varsayılan").to_string(), None, Tint.is_none()));
			for (I, (Name, c)) in TINTS.iter().enumerate() {
				Grid = Grid.child(Tile(I + 1, crate::i18n::t(Name).to_string(), Some(*c), Tint == Some(*c)));
			}
			vec![Grid.into_any_element()]
		},
		Cx,
	)));
	let Img = S.background_image.clone();
	let Opacity = S.background_opacity;
	let Pp = *p;
	let ImgDesc = Img.as_ref().map(|I| I.display().to_string());
	v.push((ag(AppearanceGroup::Theme), expander(
		"bgimg",
		p,
		L::Image,
		t!("Arka plan resmi"),
		Some(ImgDesc.as_deref().unwrap_or(t!("Yok"))),
		Some(button("bg-browse", p, t!("Gözat"), |Window, Cx| pick_into(Window, Cx, t!("Arka plan resmi"), PickTarget::BackgroundImage))),
		move || {
			vec![
				sub(
					&Pp,
					t!("Resmin belirginliği"),
					None,
					dropdown(
						"bg-opacity",
						&Pp,
						(Opacity * 100.).round() as u32,
						vec![(10, "%10".into()), (20, "%20".into()), (35, "%35".into()), (50, "%50".into())],
						|S, v| S.background_opacity = v as f32 / 100.,
					),
				),
				sub(&Pp, t!("Resmi kaldır"), None, button("bg-clear", &Pp, t!("Kaldır"), |_, Cx| settings::update(Cx, |S| S.background_image = None))),
			]
		},
		Cx,
	)));
	let Themes = crate::themes::list();
	let CurTheme = S.theme_folder.clone();
	let none = t!("Yok").to_string();
	let ShownTheme = if CurTheme.is_empty() { none.clone() } else { CurTheme.clone() };
	v.push((ag(AppearanceGroup::Theme), card(
		p,
		L::Palette,
		t!("Kurulu tema"),
		Some(t!("Ayar klasöründeki themes içinden bir klasör: theme.toml renkleri, icons klasörü simgeleri değiştirir. Biçimi GitHub'da docs/themes.md'de.")),
		select_box("theme-folder", p, ShownTheme, move |_| {
			std::iter::once(String::new())
				.chain(Themes.iter().cloned())
				.map(|Name| {
					let Label = if Name.is_empty() { none.clone() } else { Name.clone() };
					Choice::new(Label, Name == CurTheme, move |_, Cx| {
						let n = Name.clone();
						crate::theme_bundle::select(n, Cx)
					})
				})
				.collect()
		}),
	)));
	v.push((ag(AppearanceGroup::Theme), card(
		p,
		L::FileType,
		t!("Dosya adlarını türüne göre renklendir"),
		Some(t!("Dosya adı, tema klasörünün theme.toml dosyasında uzantısına verdiği rengi alır ([[file_colors]], GitHub'da docs/themes.md). Klasörler olağan renginde kalır.")),
		sw("file-type-colors", p, S.file_type_colors, |S, v| S.file_type_colors = v),
	)));
	v.push((ag(AppearanceGroup::Theme), card(
		p,
		L::Folder,
		t!("Boş klasörler için ayrı tema simgesi kullan"),
		Some(t!("Açıkken, seçili tema klasöründeki icons\\folder-empty simgesi boş yerel klasörlerde kullanılır.")),
		sw("theme-empty-folder-icon", p, S.theme_empty_folder_icon, |S, v| S.theme_empty_folder_icon = v),
	)));
	v.push((ag(AppearanceGroup::Theme), link_row(p, "open-themes", L::FolderOpen, t!("Tema klasörlerini aç"), None, |_, _| {
		if let Some(D) = crate::themes::dir() {
			let _ = std::fs::create_dir_all(&D);
			std::thread::spawn(move || {
				let _ = fw_win::shell::open(&D);
			});
		}
	})));
	let CurrentFont = S.font.clone().unwrap_or_default();
	let FontLabel = if CurrentFont.is_empty() { t!("Varsayılan").to_string() } else { CurrentFont.clone() };
	v.push((ag(AppearanceGroup::Text), card(
		p,
		L::Type,
		t!("Yazı tipi"),
		None,
		select_box("font", p, FontLabel, move |Cx| {
			interface_fonts(font_choices(Cx))
				.map(|F| {
					let Sel = F == CurrentFont;
					let BuiltIn = F == crate::ui_font::INAL_SANS;
					let Family = SharedString::from(F);
					let Label = if BuiltIn { t!("Inal Sans (önerilen)").into() } else if Family.is_empty() { t!("Varsayılan").into() } else { Family.clone() };
					let choice = Choice::new(Label, Sel, move |_, Cx| {
						let Name = if Family.is_empty() { None } else { Some(Family.to_string()) };
						settings::update(Cx, |S| S.font = Name)
					});
					if BuiltIn { choice.featured(crate::ui_font::INAL_SANS) } else { choice }
				})
				.collect()
		}),
	)));
	v.push((ag(AppearanceGroup::Text), card(
		p,
		L::CaseSensitive,
		t!("Yazı boyutu"),
		Some(t!("Dosya yöneticisinin pencerelerindeki yazıların boyutu")),
		dropdown(
			"text-size",
			p,
			u32::from(S.text_percent),
			vec![(87, t!("Çok küçük").into()), (93, t!("Küçük").into()), (100, t!("Normal").into()), (112, t!("Büyük").into()), (125, t!("Çok büyük").into())],
			|S, v| S.text_percent = v as u16,
		),
	)));
	v.push((ag(AppearanceGroup::Text), card(
		p,
		L::PanelLeft,
		t!("Kenar çubuğunda yazı boyutu"),
		Some(t!("Yalnızca kenar çubuğundaki yazıların boyutu; pencerenin geri kalanı değişmez")),
		dropdown(
			"sidebar-text-size",
			p,
			u32::from(S.sidebar_text_percent),
			vec![
				(0, t!("Pencereyle aynı").into()),
				(87, t!("Çok küçük").into()),
				(93, t!("Küçük").into()),
				(100, t!("Normal").into()),
				(112, t!("Büyük").into()),
				(125, t!("Çok büyük").into()),
			],
			|S, v| S.sidebar_text_percent = v as u16,
		),
	)));
	v.push((ag(AppearanceGroup::Text), card(
		p,
		L::PanelLeft,
		t!("Kenar çubuğunda simge boyutu"),
		Some(t!("Yalnızca kenar çubuğundaki simgelerin boyutu; satırlar ve yazılar değişmez")),
		dropdown(
			"sidebar-icon-size",
			p,
			u32::from(S.sidebar_icon_px),
			vec![(16, t!("Normal").into()), (20, t!("Büyük").into()), (24, t!("Çok büyük").into())],
			|S, v| S.sidebar_icon_px = v as u16,
		),
	)));
	v.push((ag(AppearanceGroup::Text), card(
		p,
		L::Minimize2,
		t!("Kompakt pencere"),
		Some(t!("Sekmeler, adres çubuğu ve komut çubuğu daha ince olur, içerik pencerenin sağına ve altına kadar uzanır. Simgeler ve yazılar aynı boyda kalır.")),
		sw("compact-window", p, S.compact_window, |S, v| S.compact_window = v),
	)));
	v.push((ag(AppearanceGroup::Text), card(
		p,
		L::Rows3,
		t!("Kenar çubuğu satırları"),
		Some(t!("Satırlar inceldikçe kaydırmadan daha çok yer görünür")),
		dropdown(
			"sidebar-compact",
			p,
			if S.sidebar_extra_compact { 3u8 } else if S.sidebar_compact { 2 } else if S.sidebar_medium { 1 } else { 0 },
			vec![(0u8, t!("Normal").to_string()), (1, t!("Orta yoğunlukta").to_string()), (2, t!("Sıkışık").to_string()), (3, t!("Çok sıkışık").to_string())],
			|S, v| {
				S.sidebar_extra_compact = v == 3;
				S.sidebar_compact = v == 2;
				S.sidebar_medium = v == 1;
			},
		),
	)));
	v.push((ag(AppearanceGroup::Window), card(p, L::PanelBottom, t!("Durum çubuğunu göster"), None, sw("statusbar", p, S.show_statusbar, |S, v| S.show_statusbar = v))));
	v.push((ag(AppearanceGroup::Window), card(
		p,
		L::Clock,
		t!("Durum çubuğunda toplam medya süresi"),
		Some(t!("Video veya ses dosyaları seçildiğinde durum çubuğunda toplam süreyi gösterir")),
		sw("statusbar-media-duration", p, S.statusbar_media_duration, |S, v| S.statusbar_media_duration = v),
	)));
	v.push((ag(AppearanceGroup::Window), card(
		p,
		L::Activity,
		t!("Durum çubuğunda performans bilgisi"),
		Some(t!("Klasörün listelenme süresi ve çizim yöntemi (GPU / CPU)")),
		sw("perf-info", p, S.show_perf_info, |S, v| S.show_perf_info = v),
	)));
	v.push((ag(AppearanceGroup::Window), card(
		p,
		L::PanelTop,
		t!("Pencere başlığında \" - foldwick\" gizle"),
		Some(t!("Görev çubuğu ve Alt+Tab'da yalnızca klasör adı görünür")),
		sw("hide-app-name-in-title", p, S.hide_app_name_in_title, |S, v| S.hide_app_name_in_title = v),
	)));
	v.push((ag(AppearanceGroup::Preview), card(p, L::PanelRight, t!("Önizleme paneli"), Some("Alt+P"), sw("preview", p, S.preview_open, |S, v| S.preview_open = v))));
	v.push((ag(AppearanceGroup::Preview), card(
		p,
		L::PanelBottom,
		t!("Önizleme paneli yeri"),
		Some(t!("Sağda: dosya listesinin yanında. Altta: listenin altında, tüm genişlikte; yüksekliği üst kenarından sürükleyerek ayarlanır")),
		dropdown(
			"preview-position",
			p,
			S.preview_position,
			vec![(fw_core::previewpane::PreviewPos::Right, t!("Sağda").into()), (fw_core::previewpane::PreviewPos::Bottom, t!("Altta").into())],
			|S, v| S.preview_position = v,
		),
	)));
	v.push((ag(AppearanceGroup::Preview), card(
		p,
		L::Info,
		t!("Önizlemede dosya bilgileri"),
		Some(t!("Önizlemenin altında türü, boyutu, tarihleri ve konumu gösterir")),
		sw("preview-details", p, S.preview_details, |S, v| S.preview_details = v),
	)));
	v.push((ag(AppearanceGroup::Preview), card(
		p,
		L::FolderOpen,
		t!("Önizlemede klasör içeriği"),
		Some(t!("Seçilen klasörün içindeki dosya ve klasörleri önizleme panelinde listeler")),
		sw("preview-folder-contents", p, S.preview_folder_contents, |S, v| S.preview_folder_contents = v),
	)));
	v.push((ag(AppearanceGroup::Preview), card(
		p,
		L::Play,
		t!("Videolar kendiliğinden oynasın"),
		Some(t!("Önizleme panelinde seçilen video dosyaları kendiliğinden oynamaya başlar")),
		sw("preview-autoplay-video", p, S.preview_autoplay_video, |S, v| S.preview_autoplay_video = v),
	)));
	v.push((ag(AppearanceGroup::Preview), card(
		p,
		L::PanelRight,
		t!("Pencere darken önizleme paneli"),
		Some(t!("Dar ya da dikey ekranlarda önizleme panelinin ne yapacağı")),
		dropdown(
			"preview-narrow-mode",
			p,
			S.preview_narrow_mode,
			vec![
				(crate::settings::NarrowPreviewMode::Hide, t!("Kapanır").into()),
				(crate::settings::NarrowPreviewMode::Float, t!("Listenin üstünde yüzer").into()),
				(crate::settings::NarrowPreviewMode::Normal, t!("Yerinde kalır").into()),
			],
			|S, v| S.preview_narrow_mode = v,
		),
	)));
	v.push((ag(AppearanceGroup::Preview), card(
		p,
		L::FileDiff,
		t!("Önizlemede iki dosyayı karşılaştır"),
		Some(t!("İki dosya seçiliyken (ya da bölünmüş sekmenin her panelinde birer dosya) önizleme farklarını göstermeyi önerir")),
		sw("preview-compare", p, S.preview_compare, |S, v| S.preview_compare = v),
	)));
	v.push((ag(AppearanceGroup::Preview), card(
		p,
		L::FileText,
		t!("PDF dosyalarını foldwick gösterir"),
		Some(t!("Önizleme PDF'leri DirectLook gibi kendisi çizer; kurulu PDF programının önizlemesi (araç çubuğu, araması) kullanılmaz")),
		sw("preview-pdf-own", p, S.preview_pdf_own, |S, v| S.preview_pdf_own = v),
	)));
	let ExplorerLook = S.windows_file_explorer_theme;
	let InExplorerLook = |Row: AnyElement| if ExplorerLook { inert_with_line(p, 50., t!("Dosya Gezgini görünümünde zaten açık."), Row) } else { Row };
	v.push((ag(AppearanceGroup::WinIcons), InExplorerLook(card(
		p,
		L::Image,
		t!("Windows'un simgeleri: kenar çubuğunda ve sekmelerde"),
		Some(t!("Kenar çubuğunun satırlarında ve sekmelerde Windows Dosya Gezgini'nin simgeleri")),
		sw("sidebar-win-icons", p, S.sidebar_windows_icons, |S, v| S.sidebar_windows_icons = v),
	))));
	let ToolbarIcons = card(
		p,
		L::Image,
		t!("Windows'un simgeleri: araç çubuğunda"),
		Some(t!("Araç çubuğunda Windows Dosya Gezgini'nin simgeleri")),
		sw("tb-win-icons", p, S.toolbar_windows_icons, |S, v| S.toolbar_windows_icons = v),
	);
	let ToolbarIcons = needs_on(p, "tb-win-icons-toolbar", S.show_toolbar || ExplorerLook, t!("Araç çubuğunu göster (Ctrl+Shift+B)"), ToolbarIcons, |_, Cx| settings::update(Cx, |S| S.show_toolbar = true));
	v.push((ag(AppearanceGroup::WinIcons), InExplorerLook(ToolbarIcons)));
	v.push((ag(AppearanceGroup::WinIcons), InExplorerLook(card(
		p,
		L::Image,
		t!("Windows'un simgeleri: menülerde"),
		Some(t!("Sağ tık menülerinde Windows Dosya Gezgini'nin simgeleri, görünümün geri kalanı değişmeden")),
		sw("menu-win-icons", p, S.menu_windows_icons, |S, v| S.menu_windows_icons = v),
	))));
	let Hidden = S.sidebar_hidden.clone();
	let Libs = S.show_libraries;
	let UserFolders = S.sidebar_user_folders;
	let Recent = S.sidebar_recent;
	let GroupsOn = S.sidebar_groups_on;
	let ProjectsOn = S.projects_on;
	let Space = S.sidebar_drive_space;
	let Bars = S.sidebar_drive_bars;
	let Free = S.sidebar_drive_free;
	let Eject = S.sidebar_eject_button;
	let NetApart = S.sidebar_network_drives_apart;
	let RecyclePlace = S.sidebar_recycle_place;
	let (TreeOn, TreeFollow) = (S.sidebar_tree, S.sidebar_tree_follow);
	let Pp = *p;
	v.push((ag(AppearanceGroup::Sidebar), expander(
		"sidebar",
		p,
		L::PanelLeft,
		t!("Kenar çubuğu bölümleri"),
		None,
		None,
		move || {
			let shown = |K: &str| !Hidden.iter().any(|h| h == K);
			vec![
				sub(&Pp, t!("Kullanıcı klasörleri"), Some(t!("Masaüstü, İndirilenler, Belgeler, Resimler, Müzik ve Videolar sabitlenenlerden ayrı, kendi bölümlerinde")), switch("sb-user-folders", &Pp, UserFolders, move |_, Cx| {
					settings::update(Cx, |S| S.sidebar_user_folders = !UserFolders)
				})),
				sub(
					&Pp,
					t!("Son klasörler"),
					Some(t!("En son gidilen klasörler, sabitlenenlerin altında kendi bölümlerinde")),
					dropdown(
						"sb-recent",
						&Pp,
						Recent,
						vec![(0, t!("Kapalı").to_string()), (5, "5".to_string()), (10, "10".to_string())],
						|S, v| S.sidebar_recent = v,
					),
				),
				sub(
					&Pp,
					t!("Klasör geçmişi"),
					Some(t!("Gidilen klasörler; kenar çubuğu, Ctrl+P, Ctrl+G ve komut paleti bunları gösterir")),
					button("sb-recent-clear", &Pp, t!("Temizle"), |_, Cx| {
						crate::folder_history::forget(None);
						Cx.refresh_windows();
					}),
				),
				sub(&Pp, t!("Klasör grupları"), Some(t!("Sabitlenenlerin altında kendi adlarınızla klasör grupları ve bir Yeni grup düğmesi")), switch("sb-groups", &Pp, GroupsOn, move |_, Cx| {
					settings::update(Cx, |S| S.sidebar_groups_on = !GroupsOn)
				})),
				sub(&Pp, t!("Projeler"), Some(t!("Sabitlenen klasör takımları; her seferinde biri gösterilir. Değiştirmek için sabitlenenlerin başlığına tıklayın.")), switch("sb-projects", &Pp, ProjectsOn, move |_, Cx| {
					settings::update(Cx, |S| {
						crate::projects::open(S, None);
						S.projects_on = !ProjectsOn;
					})
				})),
				sub(&Pp, t!("Sürücüler"), None, switch("sb-drives", &Pp, shown("drives"), {
					let On = shown("drives");
					move |_, Cx| settings::update(Cx, |S| show_section(S, "drives", !On))
				})),
				sub(&Pp, t!("Sürücülerin doluluk çubuğu"), Some(t!("Her sürücünün adının altında ne kadarının dolu olduğunu gösteren ince çubuk")), switch("sb-drive-bars", &Pp, Bars, move |_, Cx| {
					settings::update(Cx, |S| S.sidebar_drive_bars = !Bars)
				})),
				sub(&Pp, t!("Sürücü alanı sayıyla"), Some(t!("Her sürücünün çubuğunun altında kullanılan ve toplam alan")), switch("sb-drive-space", &Pp, Space, move |_, Cx| {
					settings::update(Cx, |S| S.sidebar_drive_space = !Space)
				})),
				sub(&Pp, t!("Boş alanı göster"), Some(t!("Sayılar kullanılan yerine boş alanı ve toplamı söyler")), switch("sb-drive-free", &Pp, Free, move |_, Cx| {
					settings::update(Cx, |S| S.sidebar_drive_free = !Free)
				})),
				sub(&Pp, t!("Güvenle çıkar düğmesi"), Some(t!("USB sürücülerin ve disklerin satırının sonunda; kapalıyken Güvenle çıkar yalnızca sağ tık menüsündedir")), switch("sb-eject", &Pp, Eject, move |_, Cx| {
					settings::update(Cx, |S| S.sidebar_eject_button = !Eject)
				})),
				sub(&Pp, t!("Cihazlar"), None, switch("sb-devices", &Pp, shown("devices"), {
					let On = shown("devices");
					move |_, Cx| settings::update(Cx, |S| show_section(S, "devices", !On))
				})),
				sub(&Pp, t!("Bulut ve Linux"), None, switch("sb-cloud", &Pp, shown("cloud"), {
					let On = shown("cloud");
					move |_, Cx| settings::update(Cx, |S| show_section(S, "cloud", !On))
				})),
				sub(&Pp, t!("Kütüphaneler"), Some(t!("Sabitlenenlerle aynı klasörleri gösterir")), switch("sb-libs", &Pp, Libs, move |_, Cx| {
					settings::update(Cx, |S| S.show_libraries = !Libs)
				})),
				sub(&Pp, t!("Ağ sürücüleri Ağ bölümünde"), Some(t!("Eşlenmiş ağ sürücüleri Sürücüler yerine Ağ bölümünde listelenir")), switch("sb-net-drives", &Pp, NetApart, move |_, Cx| {
					settings::update(Cx, |S| S.sidebar_network_drives_apart = !NetApart)
				})),
				sub(&Pp, t!("Ağ"), None, switch("sb-net", &Pp, shown("network"), {
					let On = shown("network");
					move |_, Cx| settings::update(Cx, |S| show_section(S, "network", !On))
				})),
				sub(&Pp, t!("Etiketler"), None, switch("sb-tags", &Pp, shown("tags"), {
					let On = shown("tags");
					move |_, Cx| settings::update(Cx, |S| show_section(S, "tags", !On))
				})),
				sub(&Pp, t!("Geri Dönüşüm Kutusu"), None, switch("sb-recycle-shown", &Pp, shown("recycle"), {
					let On = shown("recycle");
					move |_, Cx| settings::update(Cx, |S| show_section(S, "recycle", !On))
				})),
				sub(
					&Pp,
					t!("Geri Dönüşüm Kutusu'nun yeri"),
					Some(t!("En altta Ayarlar'ın üstünde, listede Etiketler'in altında (hyperdownload ile birlikte) ya da sabitlenmiş klasörlerin arasında")),
					dropdown(
						"sb-recycle-place",
						&Pp,
						RecyclePlace,
						vec![
							(settings::SidebarRecyclePlace::Bottom, t!("En altta").to_string()),
							(settings::SidebarRecyclePlace::List, t!("Listede").to_string()),
							(settings::SidebarRecyclePlace::Pinned, t!("Sabitlenenlerde").to_string()),
						],
						|S, v| S.sidebar_recycle_place = v,
					),
				),
				sub(&Pp, t!("Klasör ağacı"), Some(t!("Kenar çubuğunun altına, sürücüleri ve kullanıcı klasörünü açılıp kapanan bir ağaç olarak gösteren Klasörler bölümü ekler")), switch("sb-tree", &Pp, TreeOn, move |_, Cx| {
					settings::update(Cx, |S| S.sidebar_tree = !TreeOn)
				})),
				sub(&Pp, t!("Açık klasörü izle"), Some(t!("Gezindikçe ağaç, açık klasöre giden dalı açar, klasörü seçili gösterir ve görünür yere kaydırır")), switch("sb-tree-follow", &Pp, TreeFollow, move |_, Cx| {
					settings::update(Cx, |S| S.sidebar_tree_follow = !TreeFollow)
				})),
			]
		},
		Cx,
	)));
	let HistoryTitle = t!("Klasör geçmişine alınmayan klasörler");
	let HistoryDesc = t!("Bu klasörlere ve altlarına yapılan ziyaretler kaydedilmez; eklenen klasörün geçmişteki kayıtları da silinir.");
	note_setting(HistoryTitle, Some(HistoryDesc));
	v.push((ag(AppearanceGroup::Sidebar), folder_list(
		p,
		("history-excl-rm", "history-excl-add"),
		HistoryTitle,
		HistoryDesc.to_string(),
		t!("Klasör geçmişine alınmayacak klasör"),
		&S.history_excluded,
		|S| &mut S.history_excluded,
		None,
	)));
	let (BarHidden, BarExtra) = (S.toolbar_hidden.clone(), S.toolbar_extra.clone());
	let Commands = S.toolbar_commands.clone();
	let Explorer = S.windows_file_explorer_theme;
	let BarOrder = crate::toolbar_layout::order(&S.toolbar_order, Explorer);
	let BarLooks = S.toolbar_look.clone();
	let IconSize = S.toolbar_icon_size;
	v.push((ag(AppearanceGroup::Toolbar), card(p, L::PanelTop, t!("Araç çubuğunu göster (Ctrl+Shift+B)"), None, sw("toolbar", p, S.show_toolbar, |S, v| S.show_toolbar = v))));
	v.push((ag(AppearanceGroup::Toolbar), expander(
		"toolbar-buttons",
		p,
		L::PanelTop,
		t!("Araç çubuğu düğmeleri"),
		None,
		None,
		move || {
			use crate::toolbar_layout::{Look, SEP};
			const BUTTONS: [(&str, &str, &str, bool); 40] = [
				("new", "tb-new", "Yeni", false),
				("newfolder", "tb-newfolder", "Yeni klasör", true),
				("cut", "tb-cut", "Kes", false),
				("copy", "tb-copy", "Kopyala", false),
				("paste", "tb-paste", "Yapıştır", false),
				("rename", "tb-rename", "Yeniden adlandır", false),
				("share", "tb-share", "Paylaş", false),
				("ferry", "tb-ferry", "Ferry ile gönder", true),
				("rotateleft", "tb-rotateleft", "Sola döndür", true),
				("rotateright", "tb-rotateright", "Sağa döndür", true),
				("delete", "tb-delete", "Sil", false),
				("props", "tb-props", "Özellikler", false),
				("edit", "tb-edit", "Metin düzenleyicide düzenle", true),
				("terminal", "tb-terminal", "Terminalde aç", true),
				("terminaladmin", "tb-terminaladmin", "Terminalde yönetici olarak aç", true),
				("hidden", "tb-hidden", "Gizli öğeleri göster/gizle", true),
				("extensions", "tb-extensions", "Dosya uzantıları", true),
				("dual", "tb-dual", "Çift panel", true),
				("shelf", "tb-shelf", "Raf", true),
				("refresh", "tb-refresh", "Yenile", true),
				("undo", "tb-undo", "Geri al", true),
				("redo", "tb-redo", "Yinele", true),
				("selectall", "tb-selectall", "Tümünü seç", true),
				("selectnone", "tb-selectnone", "Hiçbirini seçme", true),
				("invertsel", "tb-invertsel", "Seçimi tersine çevir", true),
				("selectsame", "tb-selectsame", "Aynı türdekileri seç", true),
				("compress", "tb-compress", "Sıkıştır", true),
				("extract", "tb-extract", "Çıkar", true),
				("viewdetails", "tb-viewdetails", "Ayrıntılar görünümü", true),
				("viewlist", "tb-viewlist", "Liste görünümü", true),
				("viewcards", "tb-viewcards", "Kart görünümü", true),
				("viewgrid", "tb-viewgrid", "Izgara görünümü", true),
				("viewphotos", "tb-viewphotos", "Fotoğraf görünümü", true),
				("viewcolumns", "tb-viewcolumns", "Sütun görünümü", true),
				("more", "tb-more", "Diğer", false),
				("filter", "tb-filter", "Filtrele", false),
				("sort", "tb-sort", "Sırala ve gruplandır", false),
				("view", "tb-view", "Görünüm", false),
				("preview", "tb-preview", "Önizleme paneli", false),
				("settings", "tb-settings", "Ayarlar", true),
			];
			let ButtonOf = |Key: &str| BUTTONS.iter().find(|B| B.0 == Key).copied();
			let ShownSwitch = |Key: &'static str, Id: &'static str, Optional: bool| {
				let shown = if Optional { BarExtra.iter().any(|K| K == Key) } else { !BarHidden.iter().any(|K| K == Key) };
				switch(Id, &Pp, shown, move |_, Cx| {
					settings::update(Cx, |S| {
						let List = if Optional { &mut S.toolbar_extra } else { &mut S.toolbar_hidden };
						List.retain(|K| K != Key);
						if shown != Optional {
							List.push(Key.to_string());
						}
					})
				})
			};
			let LookBox = |Key: &'static str| {
				let Now = crate::toolbar_layout::look_of(&BarLooks, Key);
				let Name = |L: Look| -> &'static str {
					match L {
						Look::Auto => t!("Otomatik"),
						Look::Icon => t!("Simge"),
						Look::Text => t!("Yazı"),
						Look::Both => t!("Simge ve yazı"),
					}
				};
				crate::select_box::select_box_h(format!("tb-look-{Key}"), &Pp, Name(Now), 32., move |_| {
					[Look::Auto, Look::Icon, Look::Text, Look::Both]
						.into_iter()
						.map(|L| {
							Choice::new(Name(L), L == Now, move |_, Cx| {
								settings::update(Cx, |S| S.toolbar_look = crate::toolbar_layout::with_look(&S.toolbar_look, Key, L))
							})
						})
						.collect()
				})
			};
			let SetOrder = move |O: Vec<String>, Cx: &mut App| settings::update(Cx, move |S| S.toolbar_order = O);
			let Arrows = |I: usize| {
				let (Up, Down) = (BarOrder.clone(), BarOrder.clone());
				h_flex()
					.gap_1()
					.child(icon_button(("tb-up", I), &Pp, L::ChevronUp, t!("Yukarı taşı"), move |_, Cx| SetOrder(crate::toolbar_layout::moved(&Up, I, true), Cx)))
					.child(icon_button(("tb-down", I), &Pp, L::ChevronDown, t!("Aşağı taşı"), move |_, Cx| SetOrder(crate::toolbar_layout::moved(&Down, I, false), Cx)))
			};
			let mut Rows: Vec<AnyElement> = Vec::new();
			Rows.push(sub(
				&Pp,
				t!("Simge boyutu"),
				None,
				crate::select_box::select_box_h(
					"tb-icon-size",
					&Pp,
					match IconSize {
						settings::ToolbarIconSize::Small => t!("Küçük"),
						settings::ToolbarIconSize::Medium => t!("Orta boy"),
						settings::ToolbarIconSize::Large => t!("Büyük"),
					},
					32.,
					move |_| {
						[(settings::ToolbarIconSize::Small, t!("Küçük")), (settings::ToolbarIconSize::Medium, t!("Orta boy")), (settings::ToolbarIconSize::Large, t!("Büyük"))]
							.into_iter()
							.map(|(v, L)| Choice::new(L, v == IconSize, move |_, Cx| settings::update(Cx, |S| S.toolbar_icon_size = v)))
							.collect()
					},
				),
			));
			for (I, Name) in BarOrder.iter().enumerate() {
				if Name == crate::toolbar_layout::GAP {
					Rows.push(sub(&Pp, t!("Sağ taraf"), Some(t!("Altındaki düğmeler araç çubuğunun sağında durur")), Arrows(I).into_any_element()));
					continue;
				}
				if Name == SEP {
					let O = BarOrder.clone();
					let Remove = button(("tb-sep-x", I), &Pp, t!("Kaldır"), move |_, Cx| SetOrder(crate::toolbar_layout::without(&O, I), Cx));
					Rows.push(sub(&Pp, t!("Ayırıcı"), None, h_flex().gap_2().items_center().child(Arrows(I)).child(Remove).into_any_element()));
					continue;
				}
				let Some((Key, Id, Label, Optional)) = ButtonOf(Name) else { continue };
				let Controls = h_flex().gap_2().items_center().child(LookBox(Key)).child(Arrows(I)).child(ShownSwitch(Key, Id, Optional));
				Rows.push(sub_icon(&Pp, toolbar_icon_of(Key), crate::i18n::t(Label), None, Controls.into_any_element()));
			}
			let Right = crate::toolbar_layout::right_order(&S.toolbar_right_order, Explorer);
			for (I, Key) in Right.iter().enumerate() {
				let Some((Key, Id, Label, Optional)) = ButtonOf(Key) else { continue };
				let (Up, Down) = (Right.clone(), Right.clone());
				let SetRight = |O: Vec<String>, Cx: &mut App| settings::update(Cx, move |S| S.toolbar_right_order = O);
				let Arrows = h_flex()
					.gap_1()
					.child(icon_button(("tb-r-up", I), &Pp, L::ChevronUp, t!("Yukarı taşı"), move |_, Cx| SetRight(crate::toolbar_layout::moved(&Up, I, true), Cx)))
					.child(icon_button(("tb-r-down", I), &Pp, L::ChevronDown, t!("Aşağı taşı"), move |_, Cx| SetRight(crate::toolbar_layout::moved(&Down, I, false), Cx)));
				let Controls = h_flex().gap_2().items_center().when(matches!(Key, "sort" | "view"), |D| D.child(LookBox(Key))).child(Arrows).child(ShownSwitch(Key, Id, Optional));
				let Label = if Key == "view" { crate::i18n::tx("Görünüm", "View") } else { crate::i18n::t(Label) };
				Rows.push(sub_icon(&Pp, toolbar_icon_of(Key), Label, None, Controls.into_any_element()));
			}
			let ExitShown = !BarHidden.iter().any(|K| K == crate::ctx_menu::MORE_EXIT);
			Rows.push(sub(
				&Pp,
				t!("Diğer menüsünde Çıkış"),
				Some(t!("Diğer'de başka bir şey kalmayınca düğmesi de gizlenir")),
				switch("tb-more-exit", &Pp, ExitShown, move |_, Cx| {
					settings::update(Cx, |S| {
						S.toolbar_hidden.retain(|K| K != crate::ctx_menu::MORE_EXIT);
						if ExitShown {
							S.toolbar_hidden.push(crate::ctx_menu::MORE_EXIT.to_string());
						}
					})
				}),
			));
			let GroupsShown = !BarHidden.iter().any(|K| K == "groups");
			Rows.push(sub_icon(
				&Pp,
				L::ChevronsDownUp,
				t!("Tüm grupları daralt / genişlet"),
				Some(t!("Liste gruplara ayrılınca araç çubuğunun sağında görünür")),
				switch("tb-groups", &Pp, GroupsShown, move |_, Cx| {
					settings::update(Cx, |S| {
						S.toolbar_hidden.retain(|K| K != "groups");
						if GroupsShown {
							S.toolbar_hidden.push("groups".to_string());
						}
					})
				}),
			));
			Rows.push(more_hidden_row(&Pp, &BarHidden));
			let WithLine = BarOrder.clone();
			Rows.push(sub(
				&Pp,
				t!("Ayırıcı"),
				None,
				h_flex()
					.gap_2()
					.child(button("tb-add-sep", &Pp, t!("Ayırıcı ekle"), move |_, Cx| SetOrder(crate::toolbar_layout::with_line(&WithLine), Cx)))
					.child(button("tb-reset-order", &Pp, t!("Varsayılan sıra"), |_, Cx| settings::update(Cx, |S| {
						S.toolbar_order.clear();
						S.toolbar_right_order.clear();
					})))
					.into_any_element(),
			));
			Rows.extend(Commands.into_iter().enumerate().map(|(I, Command)| {
				sub(&Pp, Command.name(), Some(&Command.program), crate::quick_commands::controls(I, Command.clone(), &Pp).into_any_element())
			}));
			let Add = crate::i18n::tx("Komut ekle", "Add command");
			Rows.push(sub(
				&Pp,
				crate::i18n::tx("Özel komutlar", "Custom commands"),
				None,
				button("add-quick-command", &Pp, Add, |Window, Cx| crate::quick_commands::edit(None, Window, Cx)),
			));
			Rows
		},
		Cx,
	)));
	let InToolbar = |Key: &str| {
		crate::toolbar_layout::order(&S.toolbar_order, Explorer).iter().any(|O| O == Key)
			|| crate::toolbar_layout::right_order(&S.toolbar_right_order, Explorer).iter().any(|r| r == Key)
	};
	if !InToolbar("settings") {
		let SettingsShown = S.toolbar_extra.iter().any(|K| K == "settings");
		let Pp = p.clone();
		v.push((ag(AppearanceGroup::Toolbar), expander(
			"address-buttons",
			p,
			L::TextCursorInput,
			t!("Adres çubuğu düğmeleri"),
			None,
			None,
			move || {
				vec![sub(
					&Pp,
					t!("Ayarlar"),
					Some(t!("Adres çubuğunun sağında, Ayarlar'ı açan düğme")),
					switch("tb-settings", &Pp, SettingsShown, move |_, Cx| {
						settings::update(Cx, |S| {
							S.toolbar_extra.retain(|K| K != "settings");
							if !SettingsShown {
								S.toolbar_extra.push("settings".to_string());
							}
						})
					}),
				)]
			},
			Cx,
		)));
	}
	let HomeHidden = S.home_hidden.clone();
	let RecentArrivals = S.recent_arrivals;
	let SplitDrives = S.home_split_drives;
	v.push((AppearanceGroup::Home, card(
		p,
		L::Monitor,
		t!("Ana sayfanın adı \"Bu bilgisayar\" olsun"),
		Some(t!("Kenar çubuğunda, sekmede ve adres çubuğunda Ana Sayfa yerine Bu bilgisayar yazar.")),
		sw("home-this-pc", p, S.home_as_this_pc, |S, v| S.home_as_this_pc = v),
	)));
	let DrivesList = S.home_drives_list;
	v.push((ag(AppearanceGroup::Home), expander(
		"home-sections",
		p,
		L::House,
		t!("Ana sayfa bölümleri"),
		None,
		None,
		move || {
			const SECTIONS: [(&str, &str, &str); 6] = [
				("quick", "hm-quick", "Hızlı Erişim"),
				("drives", "hm-drives", "Sürücüler"),
				("devices", "hm-devices", "Cihazlar"),
				("network", "hm-network", "Ağ konumları"),
				("tags", "hm-tags", "Etiketler"),
				("recent", "hm-recent", "Son kullanılanlar"),
			];
			let mut Rows: Vec<AnyElement> = SECTIONS
				.iter()
				.map(|&(Key, Id, Label)| {
					let On = !HomeHidden.iter().any(|h| h == Key);
					sub(&Pp, crate::i18n::t(Label), None, switch(Id, &Pp, On, move |_, Cx| settings::update(Cx, |S| show_home_section(S, Key, !On))))
				})
				.collect();
			Rows.push(sub(
				&Pp,
				t!("Son kullanılanlarda indirilen ve kopyalanan dosyalar"),
				Some(t!("İndirilenler'e yeni gelen ve bu bilgisayara kopyalanan dosyalar, açılmasalar da listede görünür. Kapalıyken yalnızca açtığınız öğeler.")),
				switch("hm-recent-arrivals", &Pp, RecentArrivals, move |_, Cx| settings::update(Cx, |S| S.recent_arrivals = !RecentArrivals)),
			));
			Rows.push(sub(&Pp, crate::i18n::t("Sürücüleri gruplara ayır"), Some(crate::i18n::t("Yerel diskler, çıkarılabilir sürücüler (USB, disk) ve ağ sürücüleri ayrı başlıklar altında gösterilir, Bu bilgisayar'daki gibi.")), switch("hm-split-drives", &Pp, SplitDrives, move |_, Cx| settings::update(Cx, |S| S.home_split_drives = !SplitDrives))));
			Rows.push(sub(&Pp, crate::i18n::t("Sürücüleri liste olarak göster"), Some(crate::i18n::t("Sürücüler kart yerine satır satır gösterilir: ad, doluluk çubuğu, toplam boyut, boş alan ve dosya sistemi, Bu bilgisayar'ın Ayrıntılar görünümündeki gibi.")), switch("hm-drives-list", &Pp, DrivesList, move |_, Cx| settings::update(Cx, |S| S.home_drives_list = !DrivesList))));
			if SplitDrives {
				for (Key, Id, Label) in [("drives_local", "hm-drives-local", "Yerel diskler"), ("drives_removable", "hm-drives-removable", "Çıkarılabilir sürücüler"), ("drives_network", "hm-drives-network", "Ağ sürücüleri")] {
					let On = !HomeHidden.iter().any(|h| h == Key);
					Rows.push(sub(&Pp, crate::i18n::t(Label), None, switch(Id, &Pp, On, move |_, Cx| settings::update(Cx, |S| show_home_section(S, Key, !On)))));
				}
			}
			Rows
		},
		Cx,
	)));
	let mut Out = Vec::with_capacity(v.len() + AppearanceGroup::ALL.len());
	for Group in AppearanceGroup::ALL {
		let (Mine, Rest): (Vec<_>, Vec<_>) = v.into_iter().partition(|(G, _)| *G == Group);
		v = Rest;
		if !Mine.is_empty() {
			part_at(Out.len(), Group.sub());
			Out.push(section(p, Group.title()));
			Out.extend(Mine.into_iter().map(|(_, E)| E));
		}
	}
	Out

}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppearanceGroup {
	Theme,
	Glass,
	Text,
	Window,
	WinIcons,
	Tabs,
	Toolbar,
	Sidebar,
	Files,
	Preview,
	Home,
}

fn ag(G: AppearanceGroup) -> AppearanceGroup {

	note_as(G.sub());
	G

}

impl AppearanceGroup {
	fn sub(self) -> Sub {
		match self {
			Self::Theme => Sub::AppearanceTheme,
			Self::Text => Sub::AppearanceText,
			Self::Glass => Sub::AppearanceGlass,
			Self::Window | Self::WinIcons => Sub::AppearanceWindow,
			Self::Tabs => Sub::Tabs,
			Self::Toolbar => Sub::AppearanceBars,
			Self::Sidebar => Sub::AppearanceSidebar,
			Self::Files => Sub::FilesView,
			Self::Preview => Sub::FilesPreview,
			Self::Home => Sub::AppearanceHome,
		}
	}

	const ALL: [AppearanceGroup; 11] = [Self::Theme, Self::Glass, Self::Text, Self::Window, Self::WinIcons, Self::Tabs, Self::Toolbar, Self::Sidebar, Self::Files, Self::Preview, Self::Home];

	fn title(self) -> &'static str {
		match self {
			Self::Theme => t!("Tema"),
			Self::Glass => t!("Cam ve saydamlık"),
			Self::Text => t!("Yazı"),
			Self::Window => t!("Pencere"),
			Self::WinIcons => t!("Windows'un kendi simgeleri"),
			Self::Tabs => t!("Sekmeler"),
			Self::Toolbar => t!("Araç çubuğu"),
			Self::Sidebar => t!("Kenar çubuğu"),
			Self::Files => t!("Dosya listesi"),
			Self::Preview => t!("Önizleme paneli"),
			Self::Home => t!("Ana sayfa"),
		}
	}
}

fn hsla_alpha(c: u32, A: f32) -> Hsla {

	let mut h: Hsla = rgb(c).into();
	h.a = A;
	h

}

fn font_choices(Cx: &App) -> Vec<String> {

	crate::ui_font::register(Cx);
	built_in_first(sort_font_names(crate::themes::personal_fonts(Cx)))

}

fn interface_fonts(Names: Vec<String>) -> impl Iterator<Item = String> {

	let mut Names = Names.into_iter().peekable();
	let Recommended = Names.next_if(|Name| Name == crate::ui_font::INAL_SANS);
	Recommended.into_iter().chain(std::iter::once(String::new())).chain(Names)

}

fn built_in_first(mut Names: Vec<String>) -> Vec<String> {

	if let Some(I) = Names.iter().position(|n| n == crate::ui_font::INAL_SANS) {
		let Own = Names.remove(I);
		Names.insert(0, Own);
	}
	Names

}

fn sort_font_names(Names: Vec<String>) -> Vec<String> {

	let mut Out: Vec<String> = Names
		.into_iter()
		.filter(|F| {
			let Trimmed = F.trim();
			!Trimmed.is_empty() && !Trimmed.starts_with('.') && !Trimmed.starts_with('@')
		})
		.collect();
	Out.sort_by(|A, B| A.to_lowercase().cmp(&B.to_lowercase()).then_with(|| A.cmp(B)));
	Out.dedup();
	Out

}

fn apply_layout_card(p: &Palette) -> AnyElement {
	card(
		p,
		L::CopyCheck,
		t!("Düzenini değiştirdiğiniz klasörler kendi düzenini korur"),
		Some(t!("Sütunlar, bir klasörde sütun seçene kadar buradaki anahtarları izler; genişlikleri ve sıraları her klasörde kalır.")),
		button("apply-layout-all", p, t!("Bunları şimdi her klasöre uygula"), confirm_apply_layout),
	)
}

fn confirm_apply_layout(Window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Kind};
	let n = crate::layouts::folder_layout_count(Cx);
	if n == 0 {
		crate::prompt::notice(t!("Her klasöre uygula"), t!("Kendi düzenini hatırlayan bir klasör yok: her klasör buradaki varsayılanlarla açılıyor.").to_string(), Window, Cx);
		return;
	}
	let Message = t!("Kendi düzenini hatırlayan {n} klasör onu unutur ve yeniden açılınca buradaki düzeni, boyutları, sıralamayı ve gruplamayı alır. Sütunları kalır.").replace("{n}", &n.to_string());
	crate::prompt::show(
		t!("Her klasöre uygula"),
		Some(Message),
		None,
		vec![
			Button::new(t!("Uygula"), Kind::Danger, move |_, Window, Cx| {
				crate::layouts::forget_folder_layouts(Cx);
				Window.refresh();
				Ok(())
			}),
			Button::cancel(),
		],
		Window,
		Cx,
	);

}

fn accent_parts_card(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let Pp = *p;
	let AccentParts = [S.accent_active_tab, S.accent_address_bar, S.accent_commandbar];
	let AccentIcons = S.toolbar_accent_icons;
	let ToolbarShown = S.show_toolbar;
	expander(
		"accent-parts",
		p,
		L::Palette,
		t!("Vurgu rengi pencerenin üstünde"),
		Some(t!("Seçili sekme, adres çubuğu ve komut çubuğu vurgu renginin hafif bir tonunu alır, her biri kendi anahtarıyla.")),
		None,
		move || {
			const PARTS: [(&str, &str); 3] = [
				("accent-active-tab", "Seçili sekme"),
				("accent-address-bar", "Adres çubuğu"),
				("accent-commandbar", "Komut çubuğu"),
			];
			let mut Rows: Vec<AnyElement> = PARTS
				.iter()
				.enumerate()
				.map(|(I, &(Id, Label))| {
					let On = AccentParts[I];
					sub(&Pp, crate::i18n::t(Label), None, switch(Id, &Pp, On, move |_, Cx| settings::update(Cx, |S| {
						let Field = match I {
							0 => &mut S.accent_active_tab,
							1 => &mut S.accent_address_bar,
							_ => &mut S.accent_commandbar,
						};
						*Field = !On;
					})))
				})
				.collect();
			let Icons = sub(
				&Pp,
				t!("Simgeler vurgu renginde"),
				Some(t!("Araç çubuğunun simgeleri Windows'un vurgu renginde, Files'taki gibi")),
				switch("tb-accent-icons", &Pp, AccentIcons, move |_, Cx| settings::update(Cx, |S| S.toolbar_accent_icons = !AccentIcons)),
			);
			Rows.push(needs_on(&Pp, "tb-accent-icons-toolbar", ToolbarShown, t!("Araç çubuğunu göster (Ctrl+Shift+B)"), Icons, |_, Cx| settings::update(Cx, |S| S.show_toolbar = true)));
			Rows
		},
		Cx,
	)

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CtrlWheel {
	Zooms,
	Layouts,
	Scrolls,
}

impl CtrlWheel {
	pub(crate) const ALL: [CtrlWheel; 3] = [CtrlWheel::Zooms, CtrlWheel::Layouts, CtrlWheel::Scrolls];

	pub(crate) fn of(S: &Settings) -> Self {
		if S.ctrl_wheel_scrolls {
			CtrlWheel::Scrolls
		} else if S.ctrl_wheel_layouts {
			CtrlWheel::Layouts
		} else {
			CtrlWheel::Zooms
		}
	}

	fn name(self) -> &'static str {
		match self {
			CtrlWheel::Zooms => t!("Yakınlaştırır (Dosya Gezgini gibi)"),
			CtrlWheel::Layouts => t!("Düzeni değiştirir (Shift: boyutu)"),
			CtrlWheel::Scrolls => t!("Yalnızca kaydırır"),
		}
	}
}

fn ctrl_wheel_card(p: &Palette, S: &Settings) -> AnyElement {

	let Desc = if S.ctrl_wheel_layouts && S.ctrl_wheel_scrolls {
		t!("Ayar dosyasında iki anahtar da açık: yalnızca kaydırma geçerli. Bir seçim yapınca düzelir.")
	} else {
		t!("Dosya listesinin üzerinde Ctrl basılıyken tekerleğin ne yapacağı. Düzeni değiştirirken Ctrl+Shift+tekerlek o düzenin boyutunu değiştirir.")
	};
	card(
		p,
		L::MousePointer,
		t!("Ctrl+tekerlek"),
		Some(Desc),
		dropdown("ctrl-wheel", p, CtrlWheel::of(S), CtrlWheel::ALL.iter().map(|c| (*c, c.name().to_string())).collect(), |S, v| {
			S.ctrl_wheel_layouts = v == CtrlWheel::Layouts;
			S.ctrl_wheel_scrolls = v == CtrlWheel::Scrolls;
		}),
	)

}

fn layout(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	use fw_core::SortKey;
	let mut v = vec![
		apply_layout_card(p),
		card(
			p,
			L::FolderSync,
			t!("Her klasörde aynı düzen ve sıralama"),
			Some(t!("Aşağıdaki varsayılanlar her klasörün düzeni olur. Düzenini değiştirdiğiniz klasörler, bunu açana ya da “Bunları şimdi her klasöre uygula”yı kullanana kadar kendi düzenini korur.")),
			sw("sync-layout", p, S.sync_layout, |S, v| S.sync_layout = v),
		),
		card(
			p,
			L::LayoutGrid,
			t!("Yeni klasörlerin düzeni"),
			Some(t!("Uyarlanabilir: çoğunlukla resim/video olan klasörler ızgarada açılır.")),
			dropdown(
				"view",
				p,
				S.default_view,
				vec![
					(DefaultView::Details, t!("Ayrıntılar").into()),
					(DefaultView::Grid, t!("Izgara").into()),
					(DefaultView::Columns, t!("Sütunlar").into()),
					(DefaultView::List, t!("Liste").into()),
					(DefaultView::Cards, t!("Kartlar").into()),
					(DefaultView::Adaptive, t!("Uyarlanabilir").into()),
				],
				|S, v| S.default_view = v,
			),
		),
		card(
			p,
			L::Columns3,
			t!("Sütun görünümünü açılan klasörden başlat"),
			Some(t!("Sütun görünümünde soldaki üst klasör sütunlarını gizler.")),
			sw("columns-at-folder", p, S.column_view_start_at_folder, |S, v| S.column_view_start_at_folder = v),
		),
		card(
			p,
			L::Columns3,
			t!("Boş yere tıklayınca sonraki sütunlar açık kalsın"),
			Some(t!("Sütun görünümünde önceki bir sütunun boş yerine tıklamak o klasöre dönmez. Kapalıyken klasöre dönülür ve sağındaki sütunlar kapanır.")),
			sw("columns-keep-open", p, S.column_view_keep_open, |S, v| S.column_view_keep_open = v),
		),
		card(
			p,
			L::Rows3,
			t!("Satır boyutu (Ayrıntılar)"),
			Some(t!("Kendi düzeni olmayan klasörler Ayrıntılar ve Liste'de bu boyutta açılır")),
			dropdown("default-row-size", p, S.default_row_size, size_steps(crate::folder_view::ROW_SIZES, 1), |S, v| S.default_row_size = v),
		),
		card(
			p,
			L::LayoutGrid,
			t!("Simge boyutu (Izgara)"),
			Some(t!("Kendi düzeni olmayan klasörler ızgarada bu boyutta açılır")),
			dropdown("default-grid-size", p, S.default_grid_size, size_steps(crate::folder_view::GRID_SIZES.map(|g| g.0), 2), |S, v| S.default_grid_size = v),
		),
		section(p, t!("Sıralama ve gruplama")),
		card(
			p,
			L::ArrowUpDown,
			t!("Sırala"),
			None,
			dropdown(
				"sort",
				p,
				S.default_sort,
				vec![
					(SortKey::Name, t!("Ad").into()),
					(SortKey::Modified, t!("Değiştirme tarihi").into()),
					(SortKey::Created, t!("Oluşturma tarihi").into()),
					(SortKey::Type, t!("Tür").into()),
					(SortKey::Size, t!("Boyut").into()),
				],
				|S, v| S.default_sort = v,
			),
		),
		card(p, L::ArrowDownWideNarrow, t!("Azalan sırada"), None, sw("sort-desc", p, S.default_sort_desc, |S, v| S.default_sort_desc = v)),
		card(p, L::FolderUp, t!("Önce klasörler"), None, sw("dirs-first", p, S.folders_first, |S, v| S.folders_first = v)),
		card(
			p,
			L::CaseSensitive,
			t!("Önce klasörler yalnızca ada göre sıralamada"),
			Some(t!("Tarihe, boyuta, türe veya başka bir sütuna göre sıralamada klasörler ve dosyalar karışık durur.")),
			sw("dirs-first-by-name", p, S.folders_first_by_name_only, |S, v| S.folders_first_by_name_only = v),
		),
		card(
			p,
			L::ArrowUpDown,
			t!("Klasörler sıralamayla birlikte döner"),
			Some(t!("Azalan sırada klasörler Dosya Gezgini'ndeki gibi listenin sonuna geçer, artan sırada başa döner.")),
			sw("dirs-follow-sort", p, S.folders_follow_sort, |S, v| S.folders_follow_sort = v),
		),
		card(
			p,
			L::ListTree,
			t!("Gruplandır"),
			None,
			dropdown(
				"group",
				p,
				group_ix(&S.default_group),
				vec![
					(0, t!("Yok").into()),
					(1, t!("Ad").into()),
					(2, t!("Tür").into()),
					(3, t!("Değiştirme tarihi").into()),
					(4, t!("Boyut").into()),
					(5, t!("Oluşturma tarihi").into()),
					(6, t!("Yıl").into()),
					(7, t!("Ay").into()),
					(8, t!("Gün").into()),
					(9, t!("Etiket").into()),
				],
				|S, v| S.default_group = crate::folder_view::GroupBy::ALL[v.min(9)].1.into(),
			),
		),
		card(
			p,
			L::ChevronsDownUp,
			t!("Daraltılan grupları hatırla"),
			Some(t!("Bir klasörde daraltılan gruplar, klasör yeniden açıldığında da daraltılmış gelir; foldwick yeniden başlatıldıktan sonra da")),
			sw("keep-folds", p, S.remember_folded_groups, |S, v| S.remember_folded_groups = v),
		),
		section(p, t!("Ayrıntılar görünümü")),
	];
	let c = S.columns.clone();
	let Pp = *p;
	v.push(expander(
		"columns",
		p,
		L::Columns3,
		t!("Sütunlar"),
		Some(t!("Ad sütunu her zaman görünür")),
		None,
		move || {
			type Set = fn(&mut Settings, bool);
			let Rows: [(&str, bool, Set); 12] = [
				(t!("Değiştirme tarihi"), c.modified, |S, v| S.columns.modified = v),
				(t!("Oluşturma tarihi"), c.created, |S, v| S.columns.created = v),
				(t!("Tür"), c.kind, |S, v| S.columns.kind = v),
				(t!("Boyut"), c.size, |S, v| S.columns.size = v),
				(t!("Süre"), c.duration, |S, v| S.columns.duration = v),
				(t!("Dosya etiketi"), c.tags, |S, v| S.columns.tags = v),
				(t!("Git durumu"), c.git, |S, v| S.columns.git = v),
				(t!("Eşitleme durumu"), c.sync, |S, v| S.columns.sync = v),
				(t!("Son commit mesajı"), c.git_message, |S, v| S.columns.git_message = v),
				(t!("Commit yazarı"), c.git_author, |S, v| S.columns.git_author = v),
				(t!("Commit tarihi"), c.git_date, |S, v| S.columns.git_date = v),
				(t!("Commit kimliği"), c.git_hash, |S, v| S.columns.git_hash = v),
			];
			Rows.into_iter()
				.enumerate()
				.map(|(I, (Label, On, Set))| sub(&Pp, Label, None, switch(("col-sw", I), &Pp, On, move |_, Cx| settings::update(Cx, |S| Set(S, !On)))))
				.collect()
		},
		Cx,
	));
	v.push(card(
		p,
		L::Columns3,
		t!("Boş kalan genişliği Ad sütunu alsın"),
		Some(t!("Diğer sütunlar sağ kenarda durur; pencere genişleyince adlara daha çok yer kalır, daralınca önce Ad sütunu daralır.")),
		sw("name-fills", p, S.name_column_fills, |S, v| S.name_column_fills = v),
	));
	v

}

pub fn group_ix(G: &str) -> usize {
	crate::folder_view::GroupBy::ALL.iter().position(|(_, Name)| *Name == G).unwrap_or(0)
}

fn files(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	let mut v = vec![section(p, t!("Görünüm"))];
	let (h, Sys, Dot) = (S.show_hidden, S.show_system_files, S.show_dot_files);
	let Pp = *p;
	v.push(toggle_expander(
		"hidden",
		p,
		L::EyeOff,
		t!("Gizli öğeleri göster"),
		Some("Ctrl+H"),
		h,
		|S, v| S.show_hidden = v,
		move || {
			let Dots = sub(
				&Pp,
				t!("Nokta ile başlayan dosyaları göster"),
				Some(t!("Kapalıyken .git, .config gibi öğeler gizli sayılır")),
				switch("h3", &Pp, Dot, move |_, Cx| settings::update(Cx, |S| S.show_dot_files = !Dot)),
			);
			vec![
				Kid::of(sub(
					&Pp,
					t!("Korunan işletim sistemi dosyaları da"),
					Some(t!("desktop.ini, thumbs.db gibi sistem dosyaları")),
					switch("h2", &Pp, Sys, move |_, Cx| settings::update(Cx, |S| S.show_system_files = !Sys)),
				)),
				Kid::free(if h { inert_with_line(&Pp, 56., t!("Yalnızca gizli öğeler gösterilmezken işe yarar."), Dots) } else { Dots }),
			]
		},
		Cx,
	));
	let Names = S.hide_name_list.clone();
	v.push(toggle_expander(
		"hide-names",
		p,
		L::ListFilter,
		t!("Dosyaları ada göre gizle"),
		Some(t!("Adı listedeki bir desene uyan dosyalar, gizli öğeler gösterilirken de listelerde ve masaüstünde görünmez")),
		S.hide_names,
		|S, v| S.hide_names = v,
		move || {
			let Shown = if Names.trim().is_empty() { "—".to_string() } else { Names.clone() };
			vec![Kid::of(sub(
				&Pp,
				t!("Gizlenecek adlar"),
				Some(&Shown),
				button("hide-names-edit", &Pp, t!("Düzenle…"), move |window, Cx| {
					let ok = crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, |text, _, Cx| {
						settings::update(Cx, |S| S.hide_name_list = text.unwrap_or_default().trim().to_string());
						Ok(())
					});
					crate::prompt::show(
						t!("Gizlenecek adlar"),
						Some(t!("Noktalı virgülle ayırın; * herhangi bir metnin, ? tek bir karakterin yerine geçer. Örneğin: ZZZZZ*; *.tmp").to_string()),
						Some((Names.clone(), "ZZZZZ*; *.tmp".to_string())),
						vec![ok, crate::prompt::Button::cancel()],
						window,
						Cx,
					);
				}),
			))]
		},
		Cx,
	));
	let HideLnk = S.hide_shortcut_extensions;
	v.push(toggle_expander(
		"extensions",
		p,
		L::FileType,
		t!("Dosya uzantılarını göster"),
		None,
		S.show_extensions,
		|S, v| S.show_extensions = v,
		move || {
			vec![Kid::of(sub(
				&Pp,
				t!("Kısayol uzantılarını gizle"),
				Some(t!("Dosya uzantıları açıkken bile .lnk, .url, .pif ve .appref-ms uzantılarını gizler")),
				switch("hide-shortcut-ext", &Pp, HideLnk, move |_, Cx| settings::update(Cx, |S| S.hide_shortcut_extensions = !HideLnk)),
			))]
		},
		Cx,
	));
	v.push(card(
		p,
		L::Link,
		t!("Kısayol oklarını gizle"),
		Some(t!("Kısayolların simgesinin köşesindeki küçük ok, klasörlerde ve masaüstünde çizilmez")),
		sw("hide-shortcut-arrows", p, S.hide_shortcut_arrows, |S, v| S.hide_shortcut_arrows = v),
	));
	let PlaceholderChoices = || {
		vec![
			(PlaceholderIconsPref::Off, t!("Kapalı").into()),
			(PlaceholderIconsPref::Folders, t!("Yalnızca klasörler").into()),
			(PlaceholderIconsPref::Files, t!("Yalnızca dosyalar").into()),
			(PlaceholderIconsPref::All, t!("Dosyalar ve klasörler").into()),
		]
	};
	let (ListThumbs, Badge, BadgeCorner, AppBadge) = (S.list_thumbnails, S.video_badge, S.video_badge_corner, S.thumb_app_badge);
	let SharpPixels = S.thumb_sharp_pixels;
	let (Waves, HoverPlay) = (S.sound_waves, S.sound_hover_play);
	let (Placeholder, PreviewPlaceholder) = (S.windows_placeholder_icons, S.windows_preview_icons);
	#[cfg(windows)]
	let HideFolders = S.hide_folder_thumbnails;
	let TileFlip = S.tile_flip;
	v.push(toggle_expander(
		"thumbnails",
		p,
		L::Image,
		t!("Küçük resimleri göster"),
		None,
		S.show_thumbnails,
		|S, v| S.show_thumbnails = v,
		move || {
			vec![
				Kid::of(sub(&Pp, t!("Liste düzeninde de"), None, switch("thumbs-list", &Pp, ListThumbs, move |_, Cx| settings::update(Cx, |S| S.list_thumbnails = !ListThumbs)))),
				#[cfg(windows)]
				Kid::of(sub(
					&Pp,
					t!("Klasörlerin küçük resimlerini gizle"),
					Some(t!("Klasörler, içlerindeki resimlerle değil düz simgeleriyle gösterilir; dosyaların küçük resimleri kalır")),
					switch("thumbs-folders", &Pp, HideFolders, move |_, Cx| settings::update(Cx, |S| S.hide_folder_thumbnails = !HideFolders)),
				)),
				Kid::of(sub(
					&Pp,
					t!("Videolarda oynat işareti"),
					Some(t!("Izgarada videoların küçük resminin üstünde, resimlerden ayırt edilsin diye")),
					dropdown(
						"video-badge",
						&Pp,
						if !Badge { 0u8 } else if BadgeCorner { 2 } else { 1 },
						vec![(1u8, t!("Ortada").to_string()), (2, t!("Köşede, küçük").to_string()), (0, t!("Yok").to_string())],
						|S, v| {
							S.video_badge = v != 0;
							S.video_badge_corner = v == 2;
						},
					),
				)),
				Kid::of(sub(
					&Pp,
					t!("Videoların üzerinde kaydırarak gezin"),
					Some(t!("Izgarada işaretçiyi bir videonun kutucuğu üzerinde kaydırınca videoda ileri geri gidilir.")),
					switch("tile-flip", &Pp, TileFlip, move |_, Cx| settings::update(Cx, |S| S.tile_flip = !TileFlip)),
				)),
				Kid::of(sub(
					&Pp,
					t!("Küçük resimlerde uygulamanın simgesi"),
					Some(t!("Izgarada küçük resmin köşesinde, dosyayı açan uygulamanın küçük simgesi")),
					switch("thumb-app-badge", &Pp, AppBadge, move |_, Cx| settings::update(Cx, |S| S.thumb_app_badge = !AppBadge)),
				)),
				Kid::of(sub(
					&Pp,
					t!("Çok küçük resimlerin pikselleri keskin"),
					Some(t!("Kenarı en çok 128 piksel olan resimler (piksel sanatı, oyun dokuları) kutucuklarında bulanıklaşmadan büyütülür")),
					switch("thumb-sharp-pixels", &Pp, SharpPixels, move |_, Cx| settings::update(Cx, |S| S.thumb_sharp_pixels = !SharpPixels)),
				)),
				Kid::of(sub(
					&Pp,
					t!("Seslerin dalga biçimi"),
					Some(t!("Izgarada, ses dosyalarının kutucuğunda. Çalma açıkken dalga biçimi boyunca ilerleyerek seste ileri geri gidebilirsiniz.")),
					dropdown(
						"sound-waves",
						&Pp,
						if !Waves { 0u8 } else if HoverPlay { 2 } else { 1 },
						vec![(0u8, t!("Yok").to_string()), (1, t!("Göster").to_string()), (2, t!("Göster ve işaretçi üzerindeyken çal").to_string())],
						|S, v| {
							S.sound_waves = v != 0;
							S.sound_hover_play = v == 2;
						},
					),
				)),
				Kid::free(sub(
					&Pp,
					t!("Yüklenirken Windows simgeleri"),
					Some(t!("Bir öğenin kendi resmi gelene kadar ve önizleme bölmesinde, foldwick'in simgeleri yerine Windows'un o türün simgesi gösterilir (klasörün, dosya türünün, kişiselleştirilmiş simgenin)")),
					dropdown("win-icons", &Pp, Placeholder, PlaceholderChoices(), |S, v| S.windows_placeholder_icons = v),
				)),
				Kid::free(sub(
					&Pp,
					t!("…önizleme panelinde"),
					Some(t!("Önizleme panelinde küçük resmi olmayan öğeler için Windows simgeleri")),
					dropdown(
						"win-preview-icons",
						&Pp,
						PreviewPlaceholder,
						vec![
							(None, t!("Yukarıdakiyle aynı").into()),
							(Some(PlaceholderIconsPref::Off), t!("Kapalı").into()),
							(Some(PlaceholderIconsPref::Folders), t!("Yalnızca klasörler").into()),
							(Some(PlaceholderIconsPref::Files), t!("Yalnızca dosyalar").into()),
							(Some(PlaceholderIconsPref::All), t!("Dosyalar ve klasörler").into()),
						],
						|S, v| S.windows_preview_icons = v,
					),
				)),
			]
		},
		Cx,
	));
	v.push(card(
		p,
		L::BadgeCheck,
		t!("Diğer programların simge rozetleri"),
		Some(t!("Google Drive, OneDrive, TortoiseGit gibi programların Gezgin'de simgelerin köşesine koyduğu durum işaretleri.")),
		sw("overlays", p, S.show_overlays, |S, v| S.show_overlays = v),
	));
	v.push(card(p, L::SquareCheck, t!("Seçerken onay kutularını göster"), None, sw("checkboxes", p, S.show_checkboxes, |S, v| S.show_checkboxes = v)));
	v.push(card(
		p,
		L::FolderUp,
		t!("Listenin başında üst klasör (..) satırı"),
		Some(t!("Ayrıntılar ve Izgara görünümünde. Çift tıklamak ya da üzerindeyken Enter üst klasöre çıkar; seçilmez, sayılmaz, sürüklenmez.")),
		sw("parent-row", p, S.parent_row, |S, v| S.parent_row = v),
	));

	part_at(v.len(), Sub::FilesBehaviour);
	v.push(section(p, t!("Açma")));
	v.push(card(
		p,
		L::MousePointerClick,
		t!("Öğeleri tek tıklamayla aç"),
		None,
		dropdown(
			"single-click",
			p,
			S.single_click,
			vec![(ClickPref::Never, t!("Asla").into()), (ClickPref::Home, t!("Yalnızca ana sayfa").into()), (ClickPref::Folders, t!("Yalnızca klasörler").into()), (ClickPref::Always, t!("Her zaman").into())],
			|S, v| S.single_click = v,
		),
	));
	v.push(card(p, L::ArrowUp, t!("Boş alana çift tıklayınca üst klasöre çık"), None, sw("dbl-up", p, S.double_click_up, |S, v| S.double_click_up = v)));
	v.push(card(
		p,
		L::ArrowUp,
		t!("Orta tuşa tıklayınca üst klasöre çık"),
		Some(t!("Boş alana ya da Ayrıntılar görünümünde bir satırın ad dışındaki yerine orta tuşla tıklayınca üst klasöre çıkılır. Bir öğenin üstüne orta tuşla tıklamak onu yine yeni sekmede açar.")),
		sw("mid-up", p, S.middle_click_up, |S, v| S.middle_click_up = v),
	));
	v.push(card(
		p,
		L::MousePointerClick,
		t!("Ctrl+çift tıklamayla klasörü yeni sekmede aç"),
		Some(t!("Bir klasöre Ctrl ile çift tıklamak onu yeni sekmede açar; dosyalar normal şekilde açılır. Kapalıyken Ctrl+çift tıklama Explorer’daki gibi davranır.")),
		sw("ctrl-dbl-tab", p, S.ctrl_double_new_tab, |S, v| S.ctrl_double_new_tab = v),
	));
	v.push(card(
		p,
		L::House,
		t!("Bu bilgisayar yerine Ana Sayfayı aç"),
		Some(t!("Kenar çubuğundan, adres çubuğundan ya da bir sürücünün kökünden üst klasöre çıkınca Bu bilgisayar yerine sürücüleri de gösteren Ana Sayfa açılır. Geri düğmesi Bu bilgisayara dönmez.")),
		sw("this-pc-home", p, S.this_pc_opens_home, |S, v| S.this_pc_opens_home = v),
	));
	v.push(card(
		p,
		L::Info,
		t!("Üzerine gelince ayrıntıları göster"),
		Some(t!("İşaretçi bir öğenin üzerinde durunca boyutu, tarihleri ve resmin boyutlarını gösteren kutu")),
		sw("hover-details", p, S.item_hover_details, |S, v| S.item_hover_details = v),
	));
	v.push(section(p, t!("Klasörde yazmak")));
	let Typing = |S: &Settings| if S.type_to_search { 2 } else if S.type_to_filter && S.filter_arrow_navigation { 3 } else if S.type_to_filter { 1 } else { 0 };
	let TypingLabel = |n: u8| match n {
		1 => t!("Klasörü süzer"),
		2 => t!("Arama kutusuna yazar"),
		3 => t!("Süzer, oklar sonuçlarda gezer"),
		_ => t!("Adına atlar"),
	};
	let Now = Typing(S);
	v.push(card(
		p,
		L::ListFilter,
		t!("Klasörde yazınca"),
		Some(t!("Arama kutusunda yazılanlar bu klasörü süzer, Enter alt klasörlerde de arar.")),
		crate::select_box::select_box("type-action", p, TypingLabel(Now), move |Cx| {
			let Now = Typing(Cx.global::<Settings>());
			[0u8, 1, 3, 2]
				.into_iter()
				.map(|n| {
					Choice::new(TypingLabel(n), n == Now, move |_, Cx| {
						settings::update(Cx, move |S| {
							S.type_to_filter = n == 1 || n == 3;
							S.type_to_search = n == 2;
							S.filter_arrow_navigation = n == 3;
						})
					})
				})
				.collect()
		}),
	));
	v.push(section(p, t!("Seçim")));
	v.push(card(p, L::MousePointer, t!("Üzerine gelince seç"), None, sw("hover-sel", p, S.select_on_hover, |S, v| S.select_on_hover = v)));
	v.push(card(
		p,
		L::ListChecks,
		t!("Satırın boş yerinden sürükleyince seçim kutusu çizilsin"),
		Some(t!("Ayrıntılar ve Sütunlar görünümünde. Kapalıyken öğe, satırının neresinden tutulursa tutulsun sürüklenir.")),
		sw("row-box", p, S.row_selection_box, |S, v| S.row_selection_box = v),
	));
	v.push(card(
		p,
		L::ListChecks,
		t!("Ayrıntılar'da seçim kutusu yalnızca sütunların içinden başlasın"),
		Some(t!("Son sütunun sağındaki ve son satırın altındaki boş yerden sürüklemek seçim kutusu çizmez.")),
		sw("box-in-columns", p, S.details_box_in_columns, |S, v| S.details_box_in_columns = v),
	));
	v.push(card(
		p,
		L::ListChecks,
		t!("Ayrıntılar'da yalnızca ad ve simge seçsin"),
		Some(t!("Satırın geri kalanı boş alan gibi davranır. Seçim kutusu yalnızca ada veya simgeye değdiğinde öğeyi seçer.")),
		sw("details-name-only", p, S.details_name_only, |S, v| S.details_name_only = v),
	));
	v.push(card(p, L::FolderUp, t!("Yukarı çıkınca önceki klasörü seç"), None, sw("prev-sel", p, S.select_previous_on_up, |S, v| S.select_previous_on_up = v)));
	part_at(v.len(), Sub::AppearanceBars);
	v.push(group_heading(p, t!("Adres çubuğu")));
	v.push(card(
		p,
		L::SquareTerminal,
		t!("Adres çubuğundan komut çalıştır"),
		Some(t!("Adres çubuğuna yazılan metin var olan bir yer değilse program olarak aranır (cmd, powershell, wt…) ve açık klasörde başlatılır; Enter ile onaylanır")),
		sw("addr-cmd", p, S.address_commands, |S, v| S.address_commands = v),
	));
	v.push(card(
		p,
		L::FolderTree,
		t!("Adres çubuğunda klasörlerin gerçek adları"),
		Some(t!("Yol, Windows'un çevirdiği adlar yerine diskteki adlarla gösterilir (Users, Documents…), programların ve komutların kullandığı gibi")),
		sw("addr-real", p, S.address_real_names, |S, v| S.address_real_names = v),
	));
	v.push(card(
		p,
		L::HardDrive,
		t!("Yol çubuğunda sürücüye tıklayınca sürücü listesini aç"),
		Some(t!("Adres çubuğunun başındaki sürücü harfine (C:) tıklamak, Alt+F1 / Alt+F2 listesini o panel için açar. Sürücünün kökü için listede mevcut sürücüyü seçin.")),
		sw("drive-menu-on-path-click", p, S.drive_menu_on_path_click, |S, v| S.drive_menu_on_path_click = v),
	));
	part_at(v.len(), Sub::FilesDelete);
	v.push(card(
		p,
		L::Trash,
		t!("Silmeden önce sor"),
		None,
		dropdown(
			"confirm-del",
			p,
			S.confirm_delete,
			vec![
				(DeletePref::Always, t!("Her zaman").into()),
				(DeletePref::PermanentOnly, t!("Yalnızca kalıcı silmede").into()),
				(DeletePref::Never, t!("Asla").into()),
			],
			|S, v| S.confirm_delete = v,
		),
	));
	v.push(card(
		p,
		L::TrashOff,
		t!("Silinenleri Geri Dönüşüm Kutusu'na taşı"),
		Some(t!("Kapalıyken Delete de kalıcı olarak siler, Shift+Delete gibi")),
		sw("delete-to-bin", p, S.delete_to_bin, |S, v| S.delete_to_bin = v),
	));
	v.push(card(p, L::TriangleAlert, t!("Uzantı değişince uyar"), None, sw("ext-warn", p, S.warn_extension_change, |S, v| S.warn_extension_change = v)));
	v.push(card(
		p,
		L::Wand,
		t!("Windows'un adlarda izin vermediği karakterleri düzelt"),
		Some(t!("Windows'un kabul etmediği karakterler Enter'da düzeltilir: iki nokta \" - \" olur; / \\ | tire, \" tek tırnak olur; * ? < > çıkarılır.")),
		sw("fix-names", p, S.fix_name_characters, |S, v| S.fix_name_characters = v),
	));
	v.push(card(
		p,
		L::TextCursorInput,
		t!("F2 birden çok öğeyi yerinde yeniden adlandırır"),
		Some(t!("Seçili öğelerin adları birlikte düzenlenir: kutuda yazılan ya da silinen hepsinde olur, sağ tık sıra numarası ve tarih ekler. Kapalıyken toplu yeniden adlandırma penceresi açılır.")),
		sw("multi-rename", p, S.rename_several_in_place, |S, v| S.rename_several_in_place = v),
	));
	let SelectAll = card(
		p,
		L::TextCursorInput,
		t!("F2 ile birkaç öğe yeniden adlandırılırken adın tamamı seçili gelir"),
		Some(t!("Kutu açıldığında adın tamamı seçili olur: yazılan ad eskisinin yerine geçer ve hepsi aynı adı alınca Windows Gezgini gibi numaralanır. Kapalıyken imleç adın sonuna konur ve yazılan sona eklenir.")),
		sw("multi-rename-select-all", p, S.rename_several_select_all, |S, v| S.rename_several_select_all = v),
	);
	v.push(needs_on(p, "multi-rename-select-all-on", S.rename_several_in_place, t!("F2 birden çok öğeyi yerinde yeniden adlandırır"), SelectAll, |_, Cx| settings::update(Cx, |S| S.rename_several_in_place = true)));
	let Number = {
		use crate::settings::SameNameNumber as N;
		let Name = t!("ad");
		let Choices = [N::Spaced, N::Tight, N::Plain, N::Underscore].map(|n| (n, format!("{Name}{}", n.text(1)))).to_vec();
		card(
			p,
			L::TextCursorInput,
			t!("Aynı adı alan öğelerin numarası"),
			Some(t!("F2 ile birden çok öğeye aynı ad verilince her birinin sonuna eklenen numara")),
			dropdown("same-name-number", p, S.same_name_number, Choices, |S, v| S.same_name_number = v),
		)
	};
	v.push(needs_on(p, "same-name-number-on", S.rename_several_in_place, t!("F2 birden çok öğeyi yerinde yeniden adlandırır"), Number, |_, Cx| settings::update(Cx, |S| S.rename_several_in_place = true)));
	v.push(card(
		p,
		L::TextCursorInput,
		t!("Yeni öğeyi hemen yeniden adlandır"),
		Some(t!("Yeni bir dosya ya da klasör oluşturulunca adı seçili olarak hemen düzenlemeye açılır. Kapalıyken yeni öğe yalnızca seçilir.")),
		sw("rename-new-item", p, S.rename_new_item, |S, v| S.rename_new_item = v),
	));
	v.push(card(
		p,
		L::TextCursorInput,
		t!("Ad düzenlenirken ↑ ve ↓ komşu öğenin adına geçer"),
		Some(t!("↓ yazılan adı uygular ve alttaki öğenin adını düzenlemeye açar, ↑ üsttekinin adını. Öğelerin alt alta durduğu görünümlerde çalışır. Sekme tuşu bunu her zaman yapar.")),
		sw("rename-arrows", p, S.rename_arrows, |S, v| S.rename_arrows = v),
	));
	part_at(v.len(), Sub::FilesArchives);
	let (Pp, OpenIn) = (*p, S.archives_open_in);
	v.push(toggle_expander(
		"browse-arc",
		p,
		L::FileArchive,
		t!("Arşivleri klasör gibi aç"),
		Some(t!("ZIP, 7z ve tar dosyalarının içine çift tıklayarak girilir; içindeki dosyalar açılınca geçici bir klasöre çıkarılır")),
		S.browse_archives,
		|S, v| S.browse_archives = v,
		move || {
			use crate::settings::ArchiveOpen as A;
			let OtherPane = (OpenIn == A::OtherPane).then(|| t!("Tek bölmeli bir sekme bunun için ikiye bölünür."));
			vec![Kid::of(sub(
				&Pp,
				t!("Arşivler nerede açılsın"),
				OtherPane,
				dropdown("archives-open-in", &Pp, OpenIn, vec![(A::Here, t!("Aynı sekmede").to_string()), (A::NewTab, t!("Yeni sekmede").to_string()), (A::NewWindow, t!("Yeni pencerede").to_string()), (A::OtherPane, t!("Diğer panelde aç").to_string())], |S, v| {
					S.archives_open_in = v
				}),
			))]
		},
		Cx,
	));
	v.push(card(
		p,
		L::FolderOutput,
		t!("Arşivleri çift tıklayınca çıkar"),
		Some(t!("Çift tıklamak ya da Enter arşivi açmak yerine hemen çıkarır, Çıkar'a tıklamak gibi")),
		sw("extract-on-open", p, S.extract_on_open, |S, v| S.extract_on_open = v),
	));
	v.push(card(
		p,
		L::Lock,
		t!("Şifreli arşiv parolalarını oturum boyunca hatırla"),
		Some(t!("Kapalıyken parola bellekte tutulmaz ve her işlemde yeniden sorulur")),
		sw("archive-remember-pw", p, S.archive_remember_passwords, |S, v| S.archive_remember_passwords = v),
	));
	{
		use crate::settings::QuickCompress as Q;
		let mut Options = vec![(Q::Menu, t!("Yalnızca menüyü aç").to_string()), (Q::Zip, "ZIP".into()), (Q::SevenZ, "7z".into()), (Q::TarZst, "tar.zst".into()), (Q::TarGz, "tar.gz".into()), (Q::Tar, "tar".into())];
		if crate::archive_view::winrar().is_some() || S.quick_compress == Q::Rar {
			Options.push((Q::Rar, "RAR (WinRAR)".into()));
		}
		v.push(card(
			p,
			L::Archive,
			t!("Sıkıştır'a tıklayınca"),
			Some(t!("Sağ tık menüsünde Sıkıştır'a tıklamak seçilenleri bu biçimde hemen sıkıştırır; diğer seçenekler üzerine gelince açılır")),
			dropdown("quick-compress", p, S.quick_compress, Options, |S, v| S.quick_compress = v),
		));
	}
	{
		use crate::settings::PlainDrag as D;
		part_at(v.len(), Sub::FilesCopy);
		v.push(section(p, t!("Sürükleme ve yapıştırma")));
		v.push(card(
			p,
			L::Move,
			t!("Sürükleyip bırakınca"),
			Some(t!("Ctrl'siz ve Shift'siz bir sürükleme ne yapsın. Ctrl her zaman kopyalar, Shift her zaman taşır.")),
			dropdown(
				"plain-drag",
				p,
				S.plain_drag,
				vec![
					(D::Auto, t!("Windows gibi: aynı sürücüde taşı, başka sürücüye kopyala").to_string()),
					(D::Move, t!("Her zaman taşı").to_string()),
					(D::Copy, t!("Her zaman kopyala").to_string()),
				],
				|S, v| S.plain_drag = v,
			),
		));
		v.push(card(
			p,
			L::Move,
			t!("Sürüklerken üzerinde bekletilen klasör açılsın"),
			Some(t!("Dosyaları bir klasörün (listede, kenar çubuğunda, ağaçta ya da adres çubuğunda) üzerinde bir an tutunca o klasör açılır; bırakma daha derine yapılabilir")),
			sw("spring-folders", p, S.spring_folders, |S, v| S.spring_folders = v),
		));
		v.push(card(
			p,
			L::ClipboardPaste,
			t!("Yapıştırılan resmin biçimi"),
			Some(t!("Panodaki resim dosya olarak yapıştırıldığında kaydedileceği biçim. PNG kayıpsız; JPG ve WebP daha küçük dosya verir.")),
			dropdown(
				"paste-image-format",
				p,
				S.paste_image_format,
				vec![(crate::settings::PasteImageFormat::Png, "PNG".into()), (crate::settings::PasteImageFormat::Jpeg, "JPG".into()), (crate::settings::PasteImageFormat::Webp, "WebP".into())],
				|S, v| S.paste_image_format = v,
			),
		));
		v.push(card(
			p,
			L::Link,
			t!("Yeni kısayollara kısa ad"),
			Some(t!("Yeni bir kısayol yalnızca dosyanın adını alır: \"rapor.pdf - Kısayol\" yerine \"rapor\"")),
			sw("short-shortcut-names", p, S.short_shortcut_names, |S, v| S.short_shortcut_names = v),
		));
		use crate::settings::QuickExtract as X;
		let Options = vec![
			(X::Menu, t!("Yalnızca menüyü aç").to_string()),
			(X::Named, t!("Klasöre çıkar").to_string()),
			(X::Smart, t!("Akıllı çıkar").to_string()),
			(X::Here, t!("Buraya çıkar").to_string()),
		];
		part_at(v.len(), Sub::FilesArchives);
		v.push(card(
			p,
			L::FolderOutput,
			t!("Çıkar'a tıklayınca"),
			Some(t!("Sağ tık menüsünde Çıkar'a tıklamak arşivi bu şekilde hemen çıkarır; diğer seçenekler üzerine gelince açılır")),
			dropdown("quick-extract", p, S.quick_extract, Options, |S, v| S.quick_extract = v),
		));
	}
	v.push(card(
		p,
		L::FolderOutput,
		t!("Çıkardıktan sonra klasörü aç"),
		Some(t!("Bir arşiv yeni bir klasöre çıkarılınca o klasör yeni sekmede açılır")),
		sw("open-extracted", p, S.open_after_extract, |S, v| S.open_after_extract = v),
	));
	v.push(card(
		p,
		L::Trash,
		t!("Çıkardıktan sonra arşivi Geri Dönüşüm Kutusu'na taşı"),
		Some(t!("Yalnızca içindeki her şey çıkarıldıysa. Bir dosya atlandıysa ya da sürücüde Geri Dönüşüm Kutusu yoksa arşiv yerinde kalır")),
		sw("recycle-extracted", p, S.recycle_after_extract, |S, v| S.recycle_after_extract = v),
	));
	use crate::settings::ExtractTaken as T;
	v.push(card(
		p,
		L::CopyPlus,
		t!("Çıkarılan dosyanın adı zaten varsa"),
		Some(t!("Sor, kopyalamadaki gibi sorar; diğerleri sormadan bütün dosyalar için geçerlidir")),
		dropdown(
			"extract-taken",
			p,
			S.extract_taken,
			vec![
				(T::Ask, t!("Sor").to_string()),
				(T::Replace, t!("Değiştir").to_string()),
				(T::Skip, t!("Atla").to_string()),
				(T::KeepBoth, t!("İkisini de tut").to_string()),
			],
			|S, v| S.extract_taken = v,
		),
	));
	part_at(v.len(), Sub::FileSearch);
	v.push(card(
		p,
		L::Search,
		t!("Yazarken alt klasörlerde de ara"),
		Some(t!("Arama kutusu Enter beklemeden açık klasörün tamamını arar; kapalıyken yalnızca görünen klasör süzülür")),
		sw("search-as-you-type", p, S.search_as_you_type, |S, v| S.search_as_you_type = v),
	));
	v.push(card(
		p,
		L::Search,
		t!("Windows Arama dizini (dosya içerikleri, kind:, size:)"),
		Some(t!("Dizinlenmiş klasörlerde dosya içerikleri de aranır ve kind:picture, size:>10MB gibi filtreler çalışır")),
		sw("search-index", p, S.search_index, |S, v| S.search_index = v),
	));
	if Cx.global::<Settings>().name_index && !collecting() && fw_win::indexer::status().iter().any(|(_, St, ..)| *St == fw_win::indexer::State::Building) {
		static POLLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
		if !POLLING.swap(true, std::sync::atomic::Ordering::Relaxed) {
			Cx.spawn(async move |Cx| {
				loop {
					Cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
					let Building = Cx.update(|Cx| {
						let Building = fw_win::indexer::status().iter().any(|(_, St, ..)| *St == fw_win::indexer::State::Building);
						if Building {
							Cx.refresh_windows();
						}
						Building
					});
					if !Building {
						break;
					}
				}
				POLLING.store(false, std::sync::atomic::Ordering::Relaxed);
			})
			.detach();
		}
	}
	let (Pp, Hard) = (*p, S.index_hard_drives);
	v.push(toggle_expander(
		"name-index",
		p,
		L::Zap,
		t!("foldwick'in ad dizini (hızlı)"),
		Some(&name_index_status()),
		S.name_index,
		|S, v| S.name_index = v,
		move || {
			vec![Kid::of(sub(
				&Pp,
				t!("Sabit diskleri de dizinle"),
				Some(t!("Dönen diskler (HDD) varsayılan olarak dizine alınmaz: taranmaları dakikalar sürer ve duyulur. Açılırsa tarama bilgisayar boştayken yapılır.")),
				switch("index-hard-drives", &Pp, Hard, move |_, Cx| settings::update(Cx, |S| S.index_hard_drives = !Hard)),
			))]
		},
		Cx,
	));
	let IndexOn = |_: &mut Window, Cx: &mut App| settings::update(Cx, |S| S.name_index = true);
	let Drives = index_drives_card(p, S, Cx);
	v.push(needs_on(p, "index-drives-on", S.name_index, t!("foldwick'in ad dizini (hızlı)"), Drives, IndexOn));
	v.push(needs_on(p, "index-excluded-on", S.name_index, t!("foldwick'in ad dizini (hızlı)"), index_exclusions(p, S), IndexOn));
	part_at(v.len(), Sub::GeneralLanguage);
	v.push(card(
		p,
		L::HardDrive,
		t!("Boyut biçimi"),
		None,
		dropdown(
			"size-fmt",
			p,
			(S.decimal_sizes, S.binary_prefixes && !S.decimal_sizes),
			vec![
				((false, false), t!("1 KB = 1024 bayt").into()),
				((false, true), t!("1 KiB = 1024 bayt").into()),
				((true, false), t!("1 KB = 1000 bayt").into()),
			],
			|S, (Decimal, Iec)| {
				S.decimal_sizes = Decimal;
				S.binary_prefixes = Iec;
			},
		),
	));
	let (Pp, Net, OnDisk) = (*p, S.folder_sizes_on_network, S.folder_size_on_disk);
	part_at(v.len(), Sub::FilesSizes);
	v.push(toggle_expander(
		"folder-sizes",
		p,
		L::FolderSearch,
		t!("Klasör boyutlarını hesapla"),
		Some(t!("Boyut sütununda klasörlerin toplam boyutu gösterilir")),
		S.calculate_folder_sizes,
		|S, v| S.calculate_folder_sizes = v,
		move || {
			vec![
				Kid::free(h_flex()
					.mx_4()
					.my_2()
					.px_3()
					.py_2()
					.gap_2()
					.items_center()
					.rounded(theme::RADIUS_SM)
					.bg(hsla_alpha(0xFCE100, 0.12))
					.child(Icon::new(L::CircleAlert).size(icon::SM).text_color(rgb(0xFCE100)))
					.child(div().flex_1().min_w_0().whitespace_normal().text_xs().text_color(Pp.text).child(t!("Büyük klasörlerde disk ve işlemci yükü artabilir; hesap arka planda yapılır, arayüz donmaz.")))
					.into_any_element()),
				Kid::free(sub(
					&Pp,
					t!("Ağ sürücülerinde de hesapla"),
					Some(t!("Kapalıyken klasör boyutları yalnızca bu bilgisayarın sürücülerinde hesaplanır; ağ paylaşımları yorulmaz")),
					switch("calc-sizes-net", &Pp, Net, move |_, Cx| settings::update(Cx, |S| S.folder_sizes_on_network = !Net)),
				)),
				Kid::free(sub(
					&Pp,
					t!("Klasörlerde disk üzerindeki boyutu göster"),
					Some(t!("Boyut sütunu klasörler için dosya boyutlarının toplamı yerine kümelere yuvarlanmış boyutu gösterir; sıralama da buna göre yapılır")),
					switch("folder-on-disk", &Pp, OnDisk, move |_, Cx| settings::update(Cx, |S| S.folder_size_on_disk = !OnDisk)),
				)),
			]
		},
		Cx,
	));
	let SizesButton = card(
		p,
		L::Ruler,
		t!("Tüm klasör boyutları için düğme"),
		Some(t!("Komut çubuğuna, listedeki tüm klasörlerin boyutunu hesaplayan bir düğme koyar. Boyutlar kendiliğinden hesaplanırken görünmez.")),
		sw("calc-sizes-button", p, S.folder_sizes_button, |S, v| S.folder_sizes_button = v),
	);
	v.push(if S.calculate_folder_sizes { inert_with_line(p, 50., t!("“{x}” açıkken düğme görünmez.").replace("{x}", t!("Klasör boyutlarını hesapla")), SizesButton) } else { SizesButton });
	let HoverSize = card(
		p,
		L::MousePointer,
		t!("Üzerine gelince klasör boyutlarını hesapla"),
		Some(t!("Boyutu henüz bilinmiyorsa klasörün boyutunu üzerine gelince ayrıntı kutusunda otomatik olarak hesaplar")),
		sw("calc-size-hover", p, S.folder_size_on_hover, |S, v| S.folder_size_on_hover = v),
	);
	v.push(needs_on(p, "calc-size-hover-on", S.item_hover_details, t!("Üzerine gelince ayrıntıları göster"), HoverSize, |_, Cx| settings::update(Cx, |S| S.item_hover_details = true)));
	v.push(card(
		p,
		L::FolderSearch,
		t!("Klasör boyutu yalnızca istenince"),
		Some(t!("Önizleme seçilen klasörün boyutunu kendiliğinden hesaplamaz; altındaki Boyutu hesapla düğmesine basılınca hesaplar")),
		sw("preview-folder-size", p, S.preview_folder_size_on_request, |S, v| S.preview_folder_size_on_request = v),
	));
	v.push(card(
		p,
		L::Search,
		t!("Klasör boyutlarını Everything'den al"),
		Some(t!("Everything açıksa ve klasör boyutlarını dizinliyorsa (Seçenekler › Dizinler › Klasör boyutunu dizinle), klasör boyutları diski taramadan onun dizininden gelir. Everything'in bilmediği klasörler yalnızca «Klasör boyutlarını hesapla» açıkken ya da elle istendiğinde ölçülür.")),
		sw("sizes-everything", p, S.folder_sizes_everything, |S, v| S.folder_sizes_everything = v),
	));
	v.push(section(p, t!("Disk kullanımı")));
	v.push(card(
		p,
		L::Copy,
		t!("En küçük kopya dosya"),
		Some(t!("Disk kullanımının Kopyalar sekmesi bundan küçük dosyaları karşılaştırmaz")),
		dropdown(
			"dupes-min",
			p,
			S.duplicates_min_mb,
			std::iter::once((0, t!("Her boyut").to_string())).chain([1u32, 10, 100, 1024].into_iter().map(|M| (M, fw_core::format::size(M as u64 * 1024 * 1024)))).collect(),
			|S, v| S.duplicates_min_mb = v,
		),
	));

	part_at(v.len(), Sub::AppearanceSidebar);
	v.push(section(p, t!("Sürücüler")));
	v.push(hidden_drives_card(p, S));
	if !S.hidden_places.is_empty() {
		v.push(hidden_places_card(p, S));
	}
	part_at(v.len(), Sub::Aliases);
	v.push(section(p, t!("Klasör takma adları")));
	let Aliases: Vec<(String, std::path::PathBuf)> = S.folder_aliases.iter().map(|(n, p)| (n.clone(), p.clone())).collect();
	let Count = Aliases.len();
	v.push(expander(
		"aliases",
		p,
		L::AtSign,
		t!("Takma adlar"),
		Some(t!("Adres çubuğuna @ad yazarak klasöre gidin. Eklemek için bir klasöre Shift basılıyken sağ tıklayıp \"Takma ad ver…\" seçin (ya da Ayarlar › Sağ tık menüsü › Tüm komutları göster'i açın).")),
		Some(div().text_sm().text_color(p.text_secondary).child(Count.to_string()).into_any_element()),
		move || {
			if Aliases.is_empty() {
				return vec![sub(&Pp, t!("Henüz takma ad yok"), None, div().into_any_element())];
			}
			Aliases
				.into_iter()
				.enumerate()
				.map(|(I, (Name, path))| {
					let Key = Name.clone();
					sub(
						&Pp,
						&format!("@{Name}"),
						Some(&path.to_string_lossy()),
						button(("alias-rm", I), &Pp, t!("Kaldır"), move |_, Cx| {
							let Key = Key.clone();
							settings::update(Cx, move |S| {
								S.folder_aliases.remove(&Key);
							});
						}),
					)
				})
				.collect()
		},
		Cx,
	));
	v

}

fn shortcut_matches(Query: &str, Name: &str, English: &str, keys: &str) -> bool {

	let Text = fw_core::entry::fold_case(&format!("{Name} {English} {keys} {}", crate::keymap_editor::typed_names(keys)));
	Query.split_whitespace().all(|w| Text.contains(&fw_core::entry::fold_case(w)))

}

#[derive(Default)]
struct ShortcutFilter {
	query: String,
	shown: HashSet<String>,
}

impl ShortcutFilter {
	fn set_query(&mut self, Query: &str) {
		if self.query != Query {
			*self = Self { query: Query.to_string(), shown: HashSet::new() };
		}
	}

	fn shows(&mut self, action: &str, Name: &str, keys: &str) -> bool {

		if self.shown.contains(action) {
			return true;
		}
		let Shows = shortcut_matches(&self.query, Name, crate::command_palette::english_name(action), keys);
		if Shows {
			self.shown.insert(action.to_string());
		}
		Shows

	}
}

fn shortcut_filter_box(p: &Palette, state: &Entity<fw_ui::input::InputState>) -> Div {

	use fw_ui::input::Edit;
	let Emptied = state.clone();
	div().px_4().pt_3().child(
		div()
			.w(px(280.))
			.max_w_full()
			.capture_any_mouse_down(|_, Window, Cx| {
				crate::keymap_editor::cancel(Cx);
				Window.refresh();
			})
			.on_action(move |edit: &Edit, Window, Cx| {
				if *edit == Edit::Escape && !Emptied.read(Cx).value().is_empty() {
					Emptied.update(Cx, |S, Cx| S.set_value("", Window, Cx));
				} else {
					Cx.propagate();
				}
			})
			.child(crate::text_menu::search(state, p)),
	)

}

fn shortcut_grid(p: &Palette, Entries: Vec<(&'static str, &'static str, String)>, Capturing: Option<&str>, UserKeys: &dyn Fn(&str) -> Option<String>, Filter: &mut ShortcutFilter) -> Div {

	let Conflicts = crate::keymap_editor::conflicts(&Entries, UserKeys);
	let mut Pairs: Vec<(&str, &str)> = Entries
		.iter()
		.filter_map(|(Label, _, action)| Conflicts.get(action).map(|Other| {
			let (A, B) = (crate::i18n::t(Label), crate::i18n::t(Other));
			if A <= B { (A, B) } else { (B, A) }
		}))
		.collect();
	Pairs.sort();
	Pairs.dedup();
	let Clashes: Vec<String> = Pairs.into_iter().map(|(A, B)| format!("{A} = {B}")).collect();
	let mut Groups: Vec<Vec<AnyElement>> = (0..SHORTCUT_GROUPS.len()).map(|_| Vec::new()).collect();
	for (I, (Label, keys, action)) in Entries.into_iter().enumerate() {
		let Group = shortcut_group(&action).unwrap_or(SHORTCUT_GROUPS.len() - 1);
		let Custom = UserKeys(&action);
		let Clash = Conflicts.get(&action).map(|Other| format!("{} {}", t!("Aynı kısayol:"), crate::i18n::t(Other)));
		let Waiting = Capturing == Some(action.as_str());
		let Shown: SharedString = if Waiting {
			t!("Tuşlara basın…").into()
		} else if let Some(K) = &Custom {
			crate::keymap_editor::pretty(K).into()
		} else if keys.is_empty() {
			"—".into()
		} else {
			keys.into()
		};
		let Named = crate::i18n::t(Label);
		let NamedKeys = Custom.as_deref().map(crate::keymap_editor::pretty).unwrap_or_else(|| keys.to_string());
		note_setting(Named, (!NamedKeys.is_empty()).then_some(NamedKeys.as_str()));
		if !collecting() && !Filter.shows(&action, Named, &NamedKeys) {
			continue;
		}
		let Act = action.clone();
		let ResetAct = action.clone();
		let ClearAct = action.clone();
		let HasKeys = !crate::keymap_editor::has_no_keys(&action, Custom.as_deref());
		let Row = h_flex()
				.id(("kb", I))
				.group("kb-row")
				.w(px(380.))
				.h(px(32.))
				.px_2()
				.rounded(theme::RADIUS_SM)
				.justify_between()
				.items_center()
				.text_sm()
				.cursor_pointer()
				.hover(|S| S.bg(p.pressed))
				.when(Waiting, |D| D.bg(p.selection))
				.on_click(move |_, Window, Cx| {
					crate::keymap_editor::start(Act.clone(), Cx);
					Window.refresh();
				})
				.child(Named)
				.child(
					h_flex()
						.id(("kb-keys", I))
						.gap_1()
						.items_center()
						.child(
							div()
								.px_2()
								.py_0p5()
								.rounded(px(4.))
								.border_1()
								.border_color(p.border)
								.text_xs()
								.text_color(if Clash.is_some() && !Waiting {
									p.danger
								} else if Waiting || Custom.is_some() {
									p.accent
								} else {
									p.text_secondary
								})
								.when(Clash.is_some() && !Waiting, |D| D.border_color(p.danger))
								.child(Shown),
						)
						.when_some(Clash.filter(|_| !Waiting), |D, Tip| {
							D.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
						})
						.when(Custom.is_none() || Waiting, |D| D.child(div().px_1().text_xs().invisible().child("↺")))
						.when(Custom.is_some() && !Waiting, |D| {
							D.child(
								div()
									.id(("kb-reset", I))
									.px_1()
									.rounded(theme::RADIUS_SM)
									.text_xs()
									.text_color(p.text_secondary)
									.hover(|S| S.bg(p.pressed))
									.child("↺")
									.on_click(move |_, Window, Cx| {
										Cx.stop_propagation();
										crate::keymap_editor::reset(&ResetAct, Cx);
										Window.refresh();
									}),
							)
						})
						.child(
							div().size(px(20.)).flex_shrink_0().when(HasKeys && !Waiting, |D| {
								D.child(
									div()
										.id(("kb-clear", I))
										.size(px(20.))
										.flex()
										.items_center()
										.justify_center()
										.rounded(theme::RADIUS_SM)
										.invisible()
										.group_hover("kb-row", |S| S.visible())
										.hover(|S| S.bg(p.pressed))
										.child(Icon::new(L::Trash).size(px(12.)).text_color(p.text_secondary))
										.tooltip(|_, Cx| fw_ui::tooltip::text(t!("Kısayolu kaldır"), Cx))
										.on_click(move |_, Window, Cx| {
											Cx.stop_propagation();
											crate::keymap_editor::clear(&ClearAct, Cx);
											Window.refresh();
										}),
								)
							}),
						),
				);
		Groups[Group].push(found_mark(Named, p, Row).into_any_element());
	}
	let mut Out = v_flex().px_4().py_3().gap_2();
	if !Clashes.is_empty() {
		Out = Out.child(
			typography::CAPTION
				.apply(div())
				.whitespace_normal()
				.text_color(p.danger)
				.child(format!("{} {}", t!("Aynı kısayol:"), Clashes.join(" · "))),
		);
	}
	if Groups.iter().all(Vec::is_empty) {
		Out = Out.child(div().px_2().py_1().text_sm().text_color(p.text_secondary).child(t!("Eşleşen komut yok")));
	}
	for (Name, Rows) in SHORTCUT_GROUPS.iter().zip(Groups) {
		if Rows.is_empty() {
			continue;
		}
		Out = Out
			.child(typography::LABEL.apply(div()).pt_2().text_color(p.text_secondary).child(crate::i18n::t(Name)))
			.child(div().flex().flex_wrap().gap_x_6().gap_y_0p5().children(Rows));
	}
	Out

}

const SHORTCUT_GROUPS: [&str; 8] = ["Sekmeler", "Gezinme", "Görünüm", "Sıralama", "Bölmeler", "Seçim", "Dosya işlemleri", "Araçlar"];

fn shortcut_group(action: &str) -> Option<usize> {
	Some(match action {
		"NewTab" | "OpenSelectedInNewTab" | "NewWindow" | "CloseTab" | "NextTab" | "PrevTab" | "DuplicateTab" | "CloseOtherTabs" | "CloseAllTabs" | "CloseTabsToRight"
		| "CloseTabsToLeft" | "ReopenClosedTab" | "SearchTabs" | "OpenInNewWindow" | "SaveSession" | "NextRecentTab" | "PrevRecentTab" => 0,
		"GoBack" | "GoForward" | "GoUp" | "GoHome" | "GoSettings" | "GoRecycleBin" | "FocusAddress" | "FocusSearch" | "ToggleFilter"
		| "DrivePickerLeft" | "DrivePickerRight" | "GoToFolderAlias" | "SearchFolderHistory" | "QuickJump" | "Refresh" | "ShowContextMenu" => 1,
		"ToggleHidden" | "ViewDetails" | "ViewGrid" | "ViewColumns" | "ViewCards" | "ViewList" | "ViewPhotos" | "ZoomIn" | "ZoomOut" | "ToggleShelf" | "ToggleBookmarksBar"
		| "ToggleFullscreen" | "ToggleAlwaysOnTop" | "ToggleCompactOverlay" | "TogglePreview" | "ToggleSidebar" | "ToggleTheme"
		| "ToggleAllGroups" | "ToggleSingleClick" => 2,
		A if A.starts_with("Sort") => 3,
		"ToggleDualPane" | "SwitchPane" | "ComparePanes" | "CompareContents" | "CompareSubfolders" | "SelectCompareDifferences"
		| "SplitPaneSideBySide" | "SplitPaneStacked" | "CloseActivePane" | "ShowInOtherPane" | "CopyToOtherPane" | "MoveToOtherPane" => 4,
		"SelectAll" | "InvertSelection" | "ToggleSelection" => 5,
		"NewFolder" | "NewTextFile" | "DownloadFromLink" | "CopyItems" | "CutItems" | "PasteItems" | "PasteIntoSelected" | "PasteShortcut"
		| "DeleteItems" | "DeletePermanently" | "RenameItem" | "DuplicateItems" | "Undo" | "CopyPath" | "CopyName" | "CopyNameWithoutExtension"
		| "OpenWith" | "Properties" | "AddToShelf" | "RotateRight" | "RotateLeft" => 6,
		"OpenTerminal" | "OpenTerminalAdmin" | "OpenInIde" | "EditFiles" | "OrganizeFolder" | "MapNetworkDrive" | "DisconnectNetworkDrive"
		| "RestartApp" => 7,
		_ => return None,
	})
}

#[cfg(test)]
mod input_tests {
	use super::{CtrlWheel, SHORTCUT_GROUPS, Settings, shortcut_group};

	#[test]
	fn every_command_has_a_shortcut_group() {

		let Loose: Vec<String> = crate::command_palette::shortcut_entries().into_iter().map(|E| E.2).filter(|A| shortcut_group(A).is_none()).collect();
		assert!(Loose.is_empty(), "commands in no group of the shortcut grid: {Loose:?}");
		assert!(crate::i18n_en::EN.iter().filter(|(k, _)| SHORTCUT_GROUPS.contains(k)).count() == SHORTCUT_GROUPS.len(), "a group name has no English");

	}

	#[test]
	fn ctrl_wheel_reads_its_two_switches_as_the_file_list_does() {

		let Of = |Layouts: bool, Scrolls: bool| CtrlWheel::of(&Settings { ctrl_wheel_layouts: Layouts, ctrl_wheel_scrolls: Scrolls, ..Settings::default() });
		assert_eq!(Of(false, false), CtrlWheel::Zooms);
		assert_eq!(Of(true, false), CtrlWheel::Layouts);
		assert_eq!(Of(false, true), CtrlWheel::Scrolls);
		assert_eq!(Of(true, true), CtrlWheel::Scrolls, "the old both-on state reads as the one that wins");
		assert_eq!(CtrlWheel::of(&Settings::default()), CtrlWheel::Zooms, "nothing changes for anyone by default");
		let Src = include_str!("settings_view.rs");
		let card = &Src[Src.find("fn ctrl_wheel_card(").unwrap()..];
		let card = &card[..card.find("\n}\n").unwrap()];
		assert!(card.contains("S.ctrl_wheel_layouts = v == CtrlWheel::Layouts;") && card.contains("S.ctrl_wheel_scrolls = v == CtrlWheel::Scrolls;"));

	}
}

fn usb_hotkey_card(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let UsbCapture = crate::usb_hotkey::CAPTURE_ACTION;
	let UsbWaiting = crate::keymap_editor::capturing(Cx).as_deref() == Some(UsbCapture);
	let UsbShown: SharedString = if UsbWaiting {
		t!("Tuşlara basın…").into()
	} else if S.usb_stop_hotkey_keys.trim().is_empty() {
		t!("Kısayol seçin").into()
	} else {
		crate::keymap_editor::pretty(&S.usb_stop_hotkey_keys).into()
	};
	let UsbKeysDesc = match crate::usb_hotkey::problem() {
		Some(fw_win::hotkey::HotkeyError::Taken) if S.usb_stop_hotkey => t!("Bu kısayolu başka bir uygulama kullanıyor (ChatGPT, Gemini, PowerToys…): başka bir kısayol seçin"),
		Some(fw_win::hotkey::HotkeyError::Invalid) if S.usb_stop_hotkey => t!("Bu kısayol kullanılamıyor: Ctrl, Alt, Shift ya da Win ile bir tuş seçin"),
		_ => t!("Değiştirmek için tıklayıp yeni tuşlara basın"),
	};
	let UsbWarn = S.usb_stop_hotkey && crate::usb_hotkey::problem().is_some();
	let UsbPill = div()
		.id("usb-keys")
		.px_3()
		.py_1()
		.rounded(px(4.))
		.border_1()
		.border_color(if UsbWarn { p.danger } else { p.border })
		.text_sm()
		.cursor_pointer()
		.text_color(if UsbWaiting { p.accent } else { p.text })
		.hover(|D| D.bg(p.pressed))
		.when(UsbWaiting, |D| D.bg(p.selection))
		.child(UsbShown)
		.on_click(move |_, Window, Cx| {
			crate::keymap_editor::start(UsbCapture.to_string(), Cx);
			Window.refresh();
		})
		.into_any_element();
	toggle_expander(
		"usb-stop-hotkey",
		p,
		L::Usb,
		t!("USB sürücüyü zorla durdurma ya da yeniden bağlama kısayolu"),
		Some(t!("Kısayol ilk çıkarılabilir USB sürücüsünü zorla durdurur; durdurulmuş bir sürücü varsa onu yeniden bağlar. Zorla durdurma yönetici yardımcısını ister")),
		S.usb_stop_hotkey,
		|S, v| S.usb_stop_hotkey = v,
		|| vec![Kid::of(sub(p, t!("USB sürücüsünü durdurma kısayolu"), Some(UsbKeysDesc), UsbPill))],
		Cx,
	)

}

fn while_running(p: &Palette, Id: &'static str, S: &Settings, Row: AnyElement) -> AnyElement {

	if S.run_in_background || crate::settings_spec::Needs::DockOn.met(S) {
		return Row;
	}
	let Line = t!("Yalnızca foldwick çalışırken işe yarar. Pencere kapalıyken de işe yaraması için “{x}” ayarını açın.").replace("{x}", t!("Pencere kapatılınca arka planda çalışmaya devam et"));
	v_flex().child(Row).child(turn_on_line(p, Id, 50., Line, t!("Şimdi aç"), |_, Cx| settings::update(Cx, |S| S.run_in_background = true))).into_any_element()

}

fn actions(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	let Capturing = crate::keymap_editor::capturing(Cx);
	let Entries = crate::command_palette::shortcut_entries();
	let FilterBox = ui(Cx).shortcut_box.clone();
	let mut Filter = std::mem::take(&mut ui(Cx).shortcut_filter);
	Filter.set_query(FilterBox.as_ref().map(|E| E.read(Cx).value()).unwrap_or_default().trim());
	let Grid = shortcut_grid(p, Entries, Capturing.as_deref(), &|A| crate::keymap_editor::custom_keys(A, Cx), &mut Filter);
	ui(Cx).shortcut_filter = Filter;
	let mut v = vec![
		shell(p)
			.child(card_body(
				p,
				L::Keyboard,
				t!("Klavye kısayolları").into(),
				Some(t!("Değiştirmek için bir komuta tıklayıp yeni tuşlara basın (Esc: vazgeç, Delete: kısayolu kaldırır). ↺ varsayılana döndürür. Delete ya da Backspace tuşunun kendisi, kısayolu olmayan bir komuta verilebilir.").into()),
				None,
			))
			.child(div().h(px(1.)).bg(p.divider))
			.children(FilterBox.map(|E| shortcut_filter_box(p, &E)))
			.child(Grid)
			.into_any_element(),
		section(p, t!("Komut paleti")),
		card(
			p,
			L::Clock,
			t!("Komut paletinde geçmiş klasörleri göster"),
			Some(t!("Yazdıkça daha önce gidilen klasörler komutlarla birlikte listelenir. Ctrl+P her zaman yalnızca geçmiş klasörlerde arar.")),
			sw("palette-folders", p, S.palette_folder_history, |S, v| S.palette_folder_history = v),
		),
		section(p, t!("Gezinme")),
		card(
			p,
			L::Keyboard,
			t!("Tab ile sekmeler, kenar çubuğu ve paneller arasında dolaş"),
			Some(t!("Tab ve Shift+Tab sırayla sekme çubuğuna (Sol/Sağ sekme seçer, Enter getirir), kenar çubuğuna (klasör ağacı ya da yerler; oklar gezinir, Enter açar), sol ve sağ panele geçer. Odaklanan yer bir çerçeveyle gösterilir.")),
			sw("tab-focus-cycle", p, S.tab_focus_cycle, |S, v| S.tab_focus_cycle = v),
		),
		card(
			p,
			L::Keyboard,
			t!("Backspace ile üst klasöre git"),
			Some(t!("Kapalıyken Backspace dosya listesinde geçmişte geri gider. Açıkken filtre boşsa üst klasöre gider.")),
			sw("backspace-to-parent", p, S.backspace_to_parent, |S, v| S.backspace_to_parent = v),
		),
		section(p, t!("Tuş düzenleri")),
	];
	v.push(toggle_expander(
		"tc-keys",
		p,
		L::Keyboard,
		t!("Total Commander tuşları"),
		Some(t!("Dosya listesinde F5 ve F6 seçimi diğer panele kopyalar ve taşır. Tek panelde bir klasör sorarlar. F7 yeni klasör açar. F8 seçimi siler. Insert imleçteki öğeyi işaretleyip bir alta geçer. Boşluk imleçteki öğeyi işaretler ve yerinde kalır. Yıldız tuşu tümünü işaretler ya da işaretleri kaldırır. F3 önizlemeyi açar. Yenileme Ctrl+R ile yapılır. Paneller arasında Tab ya da komut paletiyle geçilir.")),
		S.tc_keys,
		|S, v| S.tc_keys = v,
		|| {
			vec![
				Kid::of(sub(
					p,
					t!("Total Commander tuşları önce sorsun (F5, F6, F8)"),
					Some(t!("F5 kopyalamadan, F6 taşımadan ve F8 silmeden önce öğelerin listesini gösteren bir soru açılır; kopyalama ve taşımada hedef klasör düzenlenebilir. Tamam (Enter) yapar, İptal (Esc) yapmaz. Total Commander tuşları açıkken çalışır.")),
					sw("tc-confirm-ops", p, S.tc_confirm_ops, |S, v| S.tc_confirm_ops = v),
				)),
				Kid::of(sub(
					p,
					t!("Total Commander tuşlarında oklar işaretleri kaldırsın"),
					Some(t!("Ctrl basılı değilken oklar, Home/End ve Page Up/Down imleci taşırken tüm işaretleri ve seçimi kaldırır. Ctrl ile imleç işaretlere dokunmadan gider, Shift seçimi genişletir; Insert, Boşluk ve * işaretlemeye devam eder. Total Commander tuşları açıkken çalışır.")),
					sw("tc-arrows-unmark", p, S.tc_arrows_unmark, |S, v| S.tc_arrows_unmark = v),
				)),
			]
		},
		Cx,
	));
	part_at(v.len(), Sub::ShortcutsGlobal);
	let Clip = card(
		p,
		L::ClipboardPaste,
		t!("Win+V ile foldwick pano geçmişini aç"),
		Some(t!("Dosya Gezgini'nin yanında Win+V'yi yalnızca bu anahtar alır; Windows kabuğuyken “Windows tuşu foldwick Başlat'ını açsın” da gerekir. foldwick çalışırken işe yarar.")),
		sw("clipboard-history", p, S.shell_clip_panel, |S, v| S.shell_clip_panel = v),
	);
	v.push(while_running(p, "clipboard-history-background", S, Clip));
	let Emoji = toggle_expander(
		"emoji-panel",
		p,
		L::Keyboard,
		t!("Win+. ile foldwick emoji panelini aç"),
		Some(t!("foldwick çalışırken Dosya Gezgini ile birlikte de kullanabilirsiniz. Pano geçmişini açmaz.")),
		S.emoji_panel,
		|S, v| S.emoji_panel = v,
		|| {
			let Row = sub(
				p,
				t!("Emoji ekledikten sonra paneli açık tut"),
				Some(t!("Enter veya tıklama ile emoji, kaomoji ya da sembol ekledikten sonra panel açık kalır; kapatmak için Esc’ye basın veya dışına tıklayın. Pano geçmişi öğeleri her zaman kapatır.")),
				sw("emoji-panel-stay-open", p, S.emoji_panel_stay_open, |S, v| S.emoji_panel_stay_open = v),
			);
			vec![if S.shell_clip_panel { Kid::free(Row) } else { Kid::of(Row) }]
		},
		Cx,
	);
	v.push(while_running(p, "emoji-panel-background", S, Emoji));
	v.push(usb_hotkey_card(p, S, Cx));
	v.extend(crate::snip::settings_cards(p, S));
	v.extend(shell_keys_left(p, S));
	v

}

fn shell_keys_left(p: &Palette, S: &Settings) -> Vec<AnyElement> {

	#[cfg(windows)]
	{
		let keys = crate::dock_page::Section::Keys;
		std::iter::once(section(p, keys.title())).chain(crate::dock_page::rows_of(p, S, keys)).collect()
	}
	#[cfg(not(windows))]
	{
		let _ = (p, S);
		Vec::new()
	}

}

fn tags(p: &Palette, Cx: &mut App) -> Vec<AnyElement> {

	let Defs = Cx.global::<crate::tags::Tags>().0.defs.clone();
	let mut List = v_flex().py_1();
	for D in Defs {
		let (Id, Name, Color) = (D.id, D.name.clone(), D.color);
		let RenameName = Name.clone();
		List = List.child(
			h_flex()
				.min_h(px(48.))
				.pl(px(56.))
				.pr_4()
				.gap_3()
				.items_center()
				.child(
					div()
						.id(("tag-color", Id as usize))
						.size(px(18.))
						.rounded_full()
						.bg(rgb(Color))
						.cursor_pointer()
						.on_click(move |Ev: &ClickEvent, Window, Cx| {
							let Items = crate::tags::color_items(Id, Color);
							fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Ev.position(), Window, Cx);
						}),
				)
				.child(div().flex_1().text_sm().child(crate::i18n::td(&Name)))
				.child(button(("tag-edit", Id as usize), p, t!("Yeniden adlandır"), move |Window, Cx| {
					crate::tags::name_dialog(Some((Id, crate::i18n::td(&RenameName))), |_| {}, Window, Cx)
				}))
				.child(button(("tag-del", Id as usize), p, t!("Sil"), move |Window, Cx| {
					crate::tags::delete_dialog(Id, Window, Cx)
				})),
		);
	}
	vec![
		shell(p)
			.child(card_body(
				p,
				L::Tag,
				t!("Etiketler").into(),
				Some(t!("Renkli etiketlerle dosyaları klasörlerden bağımsız gruplayın. Renge tıklayarak değiştirin.").into()),
				Some(button("tag-new", p, t!("Yeni etiket"), |Window, Cx| crate::tags::name_dialog(None, |_| {}, Window, Cx))),
			))
			.child(div().h(px(1.)).bg(p.divider))
			.child(List)
			.into_any_element(),
	]

}

fn dev(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	static LOOKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
	let (Editors, Fresh) = fw_win::editors::peek();
	if !Fresh && !LOOKING.swap(true, std::sync::atomic::Ordering::Relaxed) {
		Cx.spawn(async move |Cx| {
			let Changed = Cx.background_executor().spawn(async { fw_win::editors::refresh() }).await;
			LOOKING.store(false, std::sync::atomic::Ordering::Relaxed);
			if Changed {
				let _ = Cx.update(|Cx| Cx.refresh_windows());
			}
		})
		.detach();
	}
	let IdeLabel = if S.ide_path.is_empty() {
		match Editors.first() {
			Some(Editor) => format!("{}: {}", t!("Otomatik"), Editor.name),
			None => t!("VS Code (otomatik)").to_string(),
		}
	} else {
		match fw_win::editors::name_of(&Editors, std::path::Path::new(&S.ide_path)) {
			Some(Name) => Name.to_string(),
			None => S.ide_path.clone(),
		}
	};
	let Choices = Editors.iter().enumerate().map(|(I, Editor)| {
		let Exe = Editor.exe.display().to_string();
		button(("ide-editor", I), p, Editor.name, move |_, Cx| {
			let Exe = Exe.clone();
			settings::update(Cx, move |S| S.ide_path = Exe)
		})
	});
	vec![
		card(
			p,
			L::Code,
			t!("Durum çubuğunda \"Düzenleyicide aç\" düğmesi"),
			None,
			dropdown(
				"ide-btn",
				p,
				S.ide_button,
				vec![
					(IdePref::GitRepos, t!("Git depolarında göster").into()),
					(IdePref::Always, t!("Her zaman göster").into()),
					(IdePref::Never, t!("Gösterme").into()),
				],
				|S, v| S.ide_button = v,
			),
		),
		card(
			p,
			L::SquareTerminal,
			t!("Kod düzenleyici (“Düzenleyicide aç”)"),
			Some(&IdeLabel),
			h_flex()
				.gap_2()
				.flex_wrap()
				.justify_end()
				.children(Choices)
				.child(button("ide-browse", p, t!("Gözat"), |window, Cx| pick_into(window, Cx, t!("Düzenleyici seç"), PickTarget::Ide)))
				.child(button("ide-reset", p, t!("Otomatik"), |_, Cx| settings::update(Cx, |S| S.ide_path.clear())))
				.into_any_element(),
		),
		terminal_card(p, S, Cx),
		text_editor_card(p, S, &Editors, Cx),
		docx_template_card(p, S),
		card(
			p,
			L::GitCompare,
			t!("Git durumunu göster"),
			Some(t!("Depoların içinde dosyaların Git durumu, adın yanındaki işaret ve commit sütunları; kapalıyken liste için Git hiç çalıştırılmaz")),
			sw("git-integration", p, S.git_integration, |S, v| S.git_integration = v),
		),
		git_card(p, S, Cx),
	]

}

fn git_card(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	static LOOKING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
	fn looking() -> std::sync::MutexGuard<'static, Vec<String>> {
		LOOKING.lock().unwrap_or_else(|E| E.into_inner())
	}
	let (Version, Fresh) = fw_win::git_program::peek(&S.git_path);
	if !Fresh && !looking().contains(&S.git_path) {
		looking().push(S.git_path.clone());
		let Program = S.git_path.clone();
		Cx.spawn(async move |Cx| {
			let Asked = Program.clone();
			let Changed = Cx.background_executor().spawn(async move { fw_win::git_program::refresh(&Asked) }).await;
			looking().retain(|L| *L != Program);
			if Changed {
				let _ = Cx.update(|Cx| Cx.refresh_windows());
			}
		})
		.detach();
	}
	let found = match Version {
		Some(Some(Version)) => format!("Git {Version}"),
		Some(None) => t!("Git bulunamadı").to_string(),
		None => t!("Denetleniyor…").to_string(),
	};
	let Label = if S.git_path.is_empty() { format!("{}: {found}", t!("Otomatik")) } else { format!("{found} · {}", S.git_path) };
	card(
		p,
		L::GitBranch,
		"Git",
		Some(&Label),
		h_flex()
			.gap_2()
			.flex_wrap()
			.justify_end()
			.child(button("git-browse", p, t!("Gözat"), |Window, Cx| pick_into(Window, Cx, t!("Git programı seç"), PickTarget::Git)))
			.child(button("git-reset", p, t!("Otomatik"), |_, Cx| settings::update(Cx, |S| S.git_path.clear())))
			.into_any_element(),
	)

}

#[cfg(not(target_os = "linux"))]
fn automatic_text_editor(_cx: &mut App) -> String {
	t!("Otomatik: Not Defteri").to_string()
}

#[cfg(target_os = "linux")]
fn automatic_text_editor(Cx: &mut App) -> String {

	static NAME: std::sync::Mutex<Option<Option<String>>> = std::sync::Mutex::new(None);
	static LOOKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
	let Known = NAME.lock().unwrap_or_else(|E| E.into_inner()).clone();
	if Known.is_none() && !LOOKING.swap(true, std::sync::atomic::Ordering::Relaxed) {
		Cx.spawn(async move |Cx| {
			let Name = Cx.background_executor().spawn(async { fw_win::openwith::text_editor_name() }).await;
			*NAME.lock().unwrap_or_else(|E| E.into_inner()) = Some(Name);
			let _ = Cx.update(|Cx| Cx.refresh_windows());
		})
		.detach();
	}
	match Known.flatten() {
		Some(Name) => format!("{}: {Name}", t!("Otomatik")),
		None => t!("Otomatik").to_string(),
	}

}

fn text_editor_card(p: &Palette, S: &Settings, CodeEditors: &[fw_win::editors::Editor], Cx: &mut App) -> AnyElement {

	static FOUND: std::sync::OnceLock<Vec<(&'static str, String)>> = std::sync::OnceLock::new();
	let found = FOUND.get_or_init(|| {
		let Roots: Vec<std::path::PathBuf> = ["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(std::env::var_os).map(std::path::PathBuf::from).collect();
		let mut Out = Vec::new();
		for (Name, Rel) in [("Notepad++", r"Notepad++\notepad++.exe"), ("Sublime Text", r"Sublime Text\sublime_text.exe"), ("Sublime Text 3", r"Sublime Text 3\sublime_text.exe")] {
			if let Some(Exe) = Roots.iter().map(|r| r.join(Rel)).find(|p| p.is_file()) {
				Out.push((Name, Exe.display().to_string()));
			}
		}
		Out
	});
	let mut Choices: Vec<(String, String)> =
		if cfg!(target_os = "linux") { Vec::new() } else { vec![("Notepad".to_string(), "notepad.exe".to_string())] };
	Choices.extend(found.iter().map(|(n, E)| (n.to_string(), E.clone())));
	Choices.extend(CodeEditors.iter().map(|E| (E.name.to_string(), E.exe.display().to_string())));
	let NotepadOnLinux = cfg!(target_os = "linux") && S.text_editor_path.eq_ignore_ascii_case("notepad.exe");
	let Label = if S.text_editor_path.is_empty() || NotepadOnLinux {
		automatic_text_editor(Cx)
	} else {
		Choices.iter().find(|(_, E)| E.eq_ignore_ascii_case(&S.text_editor_path)).map_or_else(|| S.text_editor_path.clone(), |(n, _)| n.clone())
	};
	let Buttons = Choices.into_iter().enumerate().map(|(I, (Name, Exe))| {
		button(("text-editor-pick", I), p, Name, move |_, Cx| {
			let Exe = Exe.clone();
			settings::update(Cx, move |S| S.text_editor_path = Exe)
		})
	});
	card(
		p,
		L::FilePen,
		t!("Metin düzenleyici (F4)"),
		Some(&Label),
		h_flex()
			.gap_2()
			.flex_wrap()
			.justify_end()
			.children(Buttons)
			.child(button("text-editor-browse", p, t!("Gözat"), |Window, Cx| pick_into(Window, Cx, t!("Metin düzenleyici seç"), PickTarget::TextEditor)))
			.child(button("text-editor-reset", p, t!("Otomatik"), |_, Cx| settings::update(Cx, |S| S.text_editor_path.clear())))
			.into_any_element(),
	)

}

fn docx_template_card(p: &Palette, S: &Settings) -> AnyElement {

	let Label = if S.docx_template.is_empty() { t!("Yerleşik").to_string() } else { S.docx_template.clone() };
	card(
		p,
		L::FileText,
		t!("DOCX şablonu"),
		Some(&Label),
		h_flex()
			.gap_2()
			.flex_wrap()
			.justify_end()
			.child(button("docx-template-browse", p, t!("Gözat"), |Window, Cx| pick_into(Window, Cx, t!("DOCX şablonu seç"), PickTarget::DocxTemplate)))
			.child(button("docx-template-reset", p, t!("Varsayılan"), |_, Cx| settings::update(Cx, |S| S.docx_template.clear())))
			.into_any_element(),
	)

}

fn terminal_card(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	const KNOWN: &[(&str, &str)] = &[("pwsh.exe", "PowerShell 7"), ("powershell.exe", "Windows PowerShell"), ("cmd.exe", "cmd")];
	let Wt = fw_win::shell::is_windows_terminal(&S.terminal_path);
	let Inalterm = fw_win::shell::is_inalterm(&S.terminal_path);
	let HasInalterm = crate::addons::installed(crate::ctx_menu::INALTERM).is_some();
	let Profiles = wt_profiles(Cx);
	let Label = if S.terminal_path.is_empty() {
		t!("Otomatik: Windows Terminal, yoksa PowerShell").to_string()
	} else if Inalterm {
		"inalterm".to_string()
	} else if Wt && !S.terminal_arguments.is_empty() {
		format!("Windows Terminal · {}", S.terminal_arguments)
	} else if Wt {
		let profile = &S.terminal_profile;
		let Name = Profiles.iter().find(|p| p.id.eq_ignore_ascii_case(profile)).map(|p| p.name.clone());
		match Name.or_else(|| (!profile.is_empty() && !profile.starts_with('{')).then(|| profile.clone())) {
			Some(Name) => format!("Windows Terminal · {Name}"),
			None => "Windows Terminal".to_string(),
		}
	} else {
		KNOWN.iter().find(|(Exe, _)| Exe.eq_ignore_ascii_case(&S.terminal_path)).map_or_else(|| S.terminal_path.clone(), |(_, Name)| Name.to_string())
	};
	let Choices = KNOWN.iter().enumerate().map(|(I, (Exe, Name))| {
		let Exe = Exe.to_string();
		button(("terminal-pick", I), p, *Name, move |_, Cx| {
			let Exe = Exe.clone();
			settings::update(Cx, move |S| S.choose_terminal(Exe))
		})
	});
	let Chosen = Wt.then(|| WtChoice::of(S));
	card(
		p,
		L::SquareTerminal,
		t!("Terminal"),
		Some(&Label),
		h_flex()
			.gap_2()
			.flex_wrap()
			.justify_end()
			.child(menu_button("terminal-wt", p, "Windows Terminal", move |Cx| wt_profile_menu(Chosen.as_ref(), Cx)))
			.when(HasInalterm, |El| {
				El.child(button("terminal-inalterm", p, "inalterm", |_, Cx| {
					settings::update(Cx, |S| S.choose_terminal(crate::ctx_menu::INALTERM.to_string()))
				}))
			})
			.children(Choices)
			.child(button("terminal-browse", p, t!("Gözat"), |Window, Cx| pick_into(Window, Cx, t!("Terminal seç"), PickTarget::Terminal)))
			.child(button("terminal-reset", p, t!("Otomatik"), |_, Cx| {
				settings::update(Cx, |S| S.choose_terminal(String::new()))
			}))
			.into_any_element(),
	)

}

#[derive(Default)]
struct WtProfiles {
	list: std::rc::Rc<Vec<fw_win::wt_profiles::Profile>>,
	read: Option<std::time::Instant>,
	reading: bool,
}
impl Global for WtProfiles {}

fn wt_profiles(Cx: &mut App) -> std::rc::Rc<Vec<fw_win::wt_profiles::Profile>> {

	let state = Cx.default_global::<WtProfiles>();
	let Stale = state.read.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(60));
	if Stale && !state.reading {
		state.reading = true;
		Cx.spawn(async move |Cx| {
			let List = Cx.background_executor().spawn(async move { fw_win::wt_profiles::profiles(32u32) }).await;
			let _ = Cx.update(|Cx| {
				let state = Cx.default_global::<WtProfiles>();
				let Changed = state.read.is_none() || state.list.iter().map(|p| (&p.id, &p.name)).ne(List.iter().map(|p| (&p.id, &p.name)));
				*state = WtProfiles { list: std::rc::Rc::new(List), read: Some(std::time::Instant::now()), reading: false };
				if Changed {
					Cx.refresh_windows();
				}
			});
		})
		.detach();
	}
	Cx.default_global::<WtProfiles>().list.clone()

}

#[derive(Debug, PartialEq)]
enum WtChoice {
	Profile(String),
	Custom(String),
}

impl WtChoice {
	fn of(S: &Settings) -> Self {
		if S.terminal_arguments.is_empty() { Self::Profile(S.terminal_profile.clone()) } else { Self::Custom(S.terminal_arguments.clone()) }
	}

	fn text(&self, Profiles: &[fw_win::wt_profiles::Profile]) -> String {
		match self {
			Self::Custom(Text) => Text.clone(),
			Self::Profile(Id) => {
				let Named = Profiles.iter().find(|p| p.id.eq_ignore_ascii_case(Id)).filter(|p| p.unique_name).map(|p| p.name.as_str());
				fw_win::shell::wt_arguments_for(Named.unwrap_or(Id))
			}
		}
	}
}

const WT_ARGUMENTS_EXAMPLE: &str = r#"-d {folder} ; split-pane -p "Command Prompt" -d {folder}"#;

fn wt_arguments_answer(Text: &str) -> Result<String, String> {

	let Text = Text.trim();
	if fw_win::shell::wt_folder_misplaced(&settings::argument_list(Text)) {
		return Err(t!("{folder} yalnızca çalıştırılacak programdan önce, -d ya da --startingDirectory değeri olarak kullanılabilir. O program klasör için . kullanabilir.").to_string());
	}
	Ok(Text.to_string())

}

fn wt_arguments_dialog(Initial: String, Window: &mut Window, Cx: &mut App) {
	crate::prompt::show(
		t!("Windows Terminal bağımsız değişkenleri"),
		Some(t!("{folder}, açılacak klasördür. Sekmeleri ve bölmeleri \";\" ile ayırın. Boş bırakırsanız varsayılan profil kullanılır.").to_string()),
		Some((Initial, WT_ARGUMENTS_EXAMPLE.to_string())),
		vec![
			crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, |text, _, Cx| {
				let args = wt_arguments_answer(&text.unwrap_or_default())?;
				settings::update(Cx, move |s| {
					s.choose_terminal("wt.exe".to_string());
					s.terminal_arguments = args;
				});
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);
}

fn wt_profile_menu(Chosen: Option<&WtChoice>, Cx: &mut App) -> Vec<Item> {

	let pick = |Id: String| {
		move |_: &mut Window, Cx: &mut App| {
			let Id = Id.clone();
			settings::update(Cx, move |S| {
				S.choose_terminal("wt.exe".to_string());
				S.terminal_profile = Id;
			})
		}
	};
	let mut Items = vec![Item::action(t!("Varsayılan profil"), MenuIcon::Lucide(L::SquareTerminal), pick(String::new())).checked(matches!(Chosen, Some(WtChoice::Profile(Id)) if Id.is_empty()))];
	let Profiles = wt_profiles(Cx);
	if !Profiles.is_empty() {
		Items.push(Item::Separator);
	}
	for profile in Profiles.iter() {
		let icon = match &profile.icon {
			Some(B) => {
				let icon = fw_win::ctxmenu::ShellIcon { width: B.width, height: B.height, bgra: B.data.clone(), monochrome: false };
				fluent_menu::shell_icon(&icon, Cx).map(MenuIcon::Image).unwrap_or(MenuIcon::Lucide(L::SquareTerminal))
			}
			None => MenuIcon::Lucide(L::SquareTerminal),
		};
		let On = matches!(Chosen, Some(WtChoice::Profile(Id)) if Id.eq_ignore_ascii_case(&profile.id));
		Items.push(Item::action(profile.name.clone(), icon, pick(profile.id.clone())).checked(On));
	}
	Items.push(Item::Separator);
	let Initial = Chosen.unwrap_or(&WtChoice::Profile(String::new())).text(&Profiles);
	Items.push(
		Item::action(t!("Özel…"), MenuIcon::Lucide(L::SlidersHorizontal), move |Window, Cx| wt_arguments_dialog(Initial.clone(), Window, Cx))
			.checked(matches!(Chosen, Some(WtChoice::Custom(_)))),
	);
	Items

}

fn menu_button(Id: &'static str, p: &Palette, Label: impl Into<SharedString>, Items: impl Fn(&mut App) -> Vec<Item> + 'static) -> AnyElement {

	let Bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
	let Seen = Bounds.clone();
	div()
		.id(Id)
		.relative()
		.h(px(32.))
		.pl_4()
		.pr_3()
		.flex()
		.items_center()
		.gap_2()
		.rounded(theme::RADIUS_SM)
		.bg(p.hover)
		.border_1()
		.border_color(p.border)
		.text_sm()
		.cursor_pointer()
		.tab_index(0)
		.hover(|S| S.bg(p.pressed))
		.active(|S| S.opacity(0.8))
		.child(Label.into())
		.child(Icon::new(L::ChevronDown).size(icon::SM).text_color(p.text_secondary))
		.child(canvas(move |B, _, _| Seen.set(B), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
		.on_click(move |_, Window, Cx| {
			let B = Bounds.get();
			let Items = Items(Cx);
			let Longest = Items.iter().map(|I| if let Item::Action { label: Label, .. } = I { Label.chars().count() } else { 0 }).max().unwrap_or(0) as f32;
			let Width = (Longest * 7.6 + 110.).min(560.);
			fluent_menu::show_wide(Menu { quick: Vec::new(), items: Items }, point(B.left(), B.bottom() + px(4.)), Width, Window, Cx);
		})
		.into_any_element()

}

fn lsw(Id: &'static str, p: &Palette, On: bool, Set: fn(&mut LookSettings, bool)) -> AnyElement {
	switch(Id, p, On, move |_, Cx| look_update(Cx, |S| Set(S, !On)))
}

fn look_update(Cx: &mut App, F: impl FnOnce(&mut LookSettings)) {

	crate::look::config::update(Cx, F);
	crate::look::ipc::send(crate::look::ipc::Msg::Reload, false);

}

fn ldropdown<T: Copy + PartialEq + 'static>(Id: &'static str, p: &Palette, Current: T, Options: Vec<(T, String)>, Set: fn(&mut LookSettings, T)) -> AnyElement {

	let Label = Options.iter().find(|(v, _)| *v == Current).map(|(_, L)| L.clone()).unwrap_or_default();
	select_box(Id, p, Label, move |_| {
		Options.iter().map(|(v, L)| {
			let v = *v;
			Choice::new(L.clone(), v == Current, move |_, Cx| look_update(Cx, |S| Set(S, v)))
		}).collect()
	})

}

pub(crate) fn set_directlook(On: bool, Window: &mut Window, Cx: &mut App) {
	if On {
		directlook_on(Window, Cx);
	} else {
		settings::update(Cx, |S| S.directlook_enabled = false);
		crate::look::ipc::send(crate::look::ipc::Msg::Quit, false);
	}
}

fn directlook_on(_: &mut Window, Cx: &mut App) {

	settings::update(Cx, |S| S.directlook_enabled = true);
	crate::look::ipc::send(crate::look::ipc::Msg::Wake, true);

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpaceOpens {
	DirectLook,
	QuickLook,
	Seer,
}

impl SpaceOpens {
	pub(crate) const ALL: [SpaceOpens; 3] = [SpaceOpens::DirectLook, SpaceOpens::QuickLook, SpaceOpens::Seer];

	pub(crate) fn of(S: &Settings) -> Self {
		if S.space_quicklook {
			SpaceOpens::QuickLook
		} else if S.space_seer {
			SpaceOpens::Seer
		} else {
			SpaceOpens::DirectLook
		}
	}

	pub(crate) fn write(self, S: &mut Settings) {

		S.space_quicklook = self == SpaceOpens::QuickLook;
		S.space_seer = self == SpaceOpens::Seer;

	}

	fn name(self) -> &'static str {
		match self {
			SpaceOpens::DirectLook => "DirectLook",
			SpaceOpens::QuickLook => "QuickLook",
			SpaceOpens::Seer => "Seer",
		}
	}

	fn icon(self) -> L {
		match self {
			SpaceOpens::DirectLook => L::Eye,
			SpaceOpens::QuickLook => L::ScanEye,
			SpaceOpens::Seer => L::Search,
		}
	}
}

#[cfg(test)]
mod space_opens_tests {
	use super::SpaceOpens;
	use crate::settings::Settings;

	#[test]
	fn space_opens_reads_and_writes_its_two_switches() {

		for O in SpaceOpens::ALL {
			let mut S = Settings { space_quicklook: true, space_seer: true, ..Default::default() };
			O.write(&mut S);
			assert_eq!(SpaceOpens::of(&S), O);
			assert!(!(S.space_quicklook && S.space_seer));
		}
		assert_eq!(SpaceOpens::of(&Settings::default()), SpaceOpens::DirectLook);
		assert_eq!(SpaceOpens::of(&Settings { space_quicklook: true, space_seer: true, ..Default::default() }), SpaceOpens::QuickLook);

	}
}

fn look_starts_with_windows(On: bool) {
	if let Some((Exe, Args)) = crate::look::ipc::start_with_windows_command() {
		if let Err(E) = fw_win::dialogs::set_start_with_windows_as("DirectLook", &Exe, &Args, On) {
			log::warn!("DirectLook start with Windows: {E}");
		}
	}
}

fn look(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	use crate::settings::{LookBackdrop, LookImageTheme};
	let L = LookSettings::load();
	let Enabled = S.directlook_enabled;
	let mut v = vec![card(
		p,
		L::Eye,
		t!("DirectLook: Boşlukla önizleme"),
		Some(t!("Boşluk ile önizleme. Ayrı bir program olarak çalışır: foldwick'i yavaşlatmaz, biri kapanınca öteki etkilenmez.")),
		switch("dl-enabled", p, Enabled, move |Window, Cx| if Enabled {
			settings::update(Cx, |S| S.directlook_enabled = false);
			crate::look::ipc::send(crate::look::ipc::Msg::Quit, false);
		} else {
			directlook_on(Window, Cx);
		}),
	)];
	let Opens = SpaceOpens::of(S);
	let SpaceDesc = if S.space_quicklook && S.space_seer {
		t!("Ayar dosyasında iki anahtar da açık: “{x}” geçerli. Bir seçim yapınca düzelir.").replace("{x}", "QuickLook")
	} else {
		(match Opens {
			SpaceOpens::QuickLook if S.quicklook_path.is_empty() && !crate::quicklook::installed() => t!("QuickLook kurulu değil: Microsoft Store'dan ya da GitHub'dan (QL-Win/QuickLook) kurulabilir."),
			SpaceOpens::QuickLook => t!("Dosyalar QuickLook'a gönderilir ve açık önizleme seçimi izler. DirectLook'u yukarıdan kapatabilirsiniz."),
			SpaceOpens::Seer => t!("Seer ayrı bir uygulamadır, 1218.io'dan ya da Microsoft Store'dan alınır. Açık bir önizleme seçimi izler."),
			SpaceOpens::DirectLook => t!("Boşluk seçili dosyayı DirectLook'ta önizler. QuickLook ya da Seer kuruluysa onlar da seçilebilir."),
		})
		.to_string()
	};
	v.push(
		shell(p)
			.child(card_body(p, L::ScanEye, t!("Boşluk şunu açsın").into(), Some(SpaceDesc.into()), None))
			.child(crate::settings_cards::pick_cards(
				"space-opens",
				p,
				Opens,
				SpaceOpens::ALL.iter().map(|O| (*O, O.name().to_string())).collect(),
				|p, O| crate::settings_cards::icon_preview(p, O.icon()),
				true,
				vec!["space_quicklook", "space_seer"],
				|S, v| v.write(S),
			))
			.into_any_element(),
	);
	v.push(card(
		p,
		L::ScanEye,
		t!("QuickLook program yolu"),
		Some(if S.quicklook_path.is_empty() {
			t!("Otomatik algılanır. Taşınabilir sürümü kullanmak için QuickLook.exe dosyasını seçin.")
		} else {
			&S.quicklook_path
		}),
		h_flex()
			.gap_2()
			.child(button("ql-browse", p, t!("Gözat"), |Window, Cx| pick_into(Window, Cx, t!("QuickLook program yolu"), PickTarget::QuickLook)))
			.when(!S.quicklook_path.is_empty(), |Row| {
				Row.child(button("ql-auto", p, t!("Otomatik"), |_, Cx| settings::update(Cx, |S| S.quicklook_path.clear())))
			})
			.into_any_element(),
	));
	let n = std::cell::Cell::new(0usize);
	let Dl = |Row: AnyElement| -> AnyElement {
		n.set(n.get() + 1);
		needs_on(p, ("dl-needs", n.get()), Enabled, t!("DirectLook: Boşlukla önizleme"), Row, directlook_on)
	};
	let Po = S.look_pictures_open;
	v.push(Dl(card(
		p,
		L::Image,
		t!("Çift tıklama resimleri DirectLook'ta açsın"),
		Some(t!(
			"Bir resme çift tıklamak ya da Enter onu sistemin fotoğraf görüntüleyicisi yerine önizleme penceresinde gösterir; oklarla klasördeki resimler arasında gezilir."
		)),
		switch("dl-pictures-open", p, Po, move |_, Cx| settings::update(Cx, |S| S.look_pictures_open = !Po)),
	)));
	v.push(Dl(card(
		p,
		L::Monitor,
		t!("Explorer ve masaüstünde de Boşluk ile önizle"),
		Some(t!("Boşluk, Dosya Gezgini'nde ve masaüstünde de önizler. foldwick bunun için klavyeyi her yerde dinler ve Windows ile başlar.")),
		switch("look-wide", p, L.look_system_wide, {
			let On = L.look_system_wide;
			move |_, Cx| {
				look_update(Cx, |S| S.look_system_wide = !On);
				look_starts_with_windows(!On);
				crate::look::ipc::send(crate::look::ipc::Msg::Wake, true);
			}
		}),
	)));
	if L.look_system_wide && !L.look_ignore_quicklook && crate::look::system::quicklook_running() {
		v.push(Dl(card(
			p,
			L::TriangleAlert,
			t!("QuickLook çalışıyor"),
			Some(t!("İki uygulama aynı tuşu dinlemesin diye sistem geneli kısayol başlatılmadı")),
			button("look-force", p, t!("Yine de aç"), |Window, Cx| {
				look_update(Cx, |S| S.look_ignore_quicklook = true);
				Window.refresh();
			}),
		)));
	}
	let _ = Cx;
	v.extend([
		section(p, t!("Pencere")),
		Dl(card(
			p,
			L::Layers,
			t!("Arka plan"),
			None,
			ldropdown(
				"look-backdrop",
				p,
				L.look_backdrop,
				vec![
					(LookBackdrop::Mica, "Mica".into()),
					(LookBackdrop::Acrylic, "Acrylic".into()),
					(LookBackdrop::Tabbed, t!("Mica (sekmeli)").into()),
					(LookBackdrop::None, t!("Düz renk").into()),
				],
				|S, v| S.look_backdrop = v,
			),
		)),
		Dl(card(p, L::PictureInPicture, t!("Her zaman üstte"), None, lsw("look-top", p, L.look_topmost, |S, v| S.look_topmost = v))),
		Dl(card(p, L::PanelBottom, t!("Görev çubuğunda göster"), None, lsw("look-taskbar", p, L.look_show_in_taskbar, |S, v| S.look_show_in_taskbar = v))),
		Dl(card(
			p,
			L::AppWindow,
			t!("Bildirim alanında DirectLook simgesi"),
			Some(t!("foldwick arka planda çalışırken gösterilmez: tek simge foldwick'inkidir")),
			lsw("look-tray", p, L.look_tray_icon, |S, v| S.look_tray_icon = v),
		)),
		Dl(card(p, L::MousePointerClick, t!("Açılınca pencereyi odakla"), Some(t!("Kapalıyken klavye Explorer'da kalır: oklarla dosyalar arasında gezinilir")), lsw("look-focus", p, L.look_focus_on_open, |S, v| S.look_focus_on_open = v))),
		Dl(card(p, L::CircleX, t!("Başka pencereye geçince kapat"), Some(t!("Sabitlenmiş pencereler açık kalır")), lsw("look-lostfocus", p, L.look_close_on_lost_focus, |S, v| S.look_close_on_lost_focus = v))),
		Dl(card(p, L::Zap, t!("Geçiş animasyonu"), None, lsw("look-transition", p, L.look_transition, |S, v| S.look_transition = v))),
		Dl(card(p, L::RefreshCw, t!("Yeniden yükle düğmesi"), None, lsw("look-reload", p, L.look_show_reload, |S, v| S.look_show_reload = v))),
		Dl(card(p, L::Maximize2, t!("Pencere her dosyaya uysun"), Some(t!("Ok tuşlarıyla başka bir dosyaya geçince pencere o dosyanın boyutunu alır. Kendiniz boyutlandırdığınız ya da ekranı kaplayan bir pencere olduğu gibi kalır. Kapalıyken pencere boyutunu korur.")), lsw("look-fit-each", p, L.look_fit_each_file, |S, v| S.look_fit_each_file = v))),
		Dl(card(p, L::FolderSync, t!("Dosya değişince yeniden yükle"), None, lsw("look-autoreload", p, L.look_auto_reload, |S, v| S.look_auto_reload = v))),
	]);
	part_at(v.len(), Sub::LookContent);
	v.extend([
		section(p, t!("İçerik")),
		Dl(card(
			p,
			L::Image,
			t!("Resim zemini"),
			None,
			ldropdown(
				"look-imgtheme",
				p,
				L.look_image_theme,
				vec![(LookImageTheme::Dark, t!("Koyu").into()), (LookImageTheme::Light, t!("Açık").into())],
				|S, v| S.look_image_theme = v,
			),
		)),
		Dl(card(p, L::FileText, t!("PDF kenarlığını gizle"), None, lsw("look-pdf-borderless", p, L.look_pdf_borderless, |S, v| S.look_pdf_borderless = v))),
		Dl(card(p, L::RotateCw, t!("Videoları döngüde oynat"), None, lsw("look-loop", p, L.look_loop, |S, v| S.look_loop = v))),
		Dl(card(p, L::VolumeX, t!("Videoları sessiz başlat"), Some(t!("Önizlemede video seçildiğinde ses kapalı başlar; oynatma denetiminden açabilirsiniz")), lsw("look-muted", p, L.look_muted, |S, v| S.look_muted = v))),
		Dl(card(p, L::List, t!("Metinde satır numaraları"), Some(t!("Önizlemede Alt+L")), lsw("look-lines", p, L.look_text_line_numbers, |S, v| S.look_text_line_numbers = v))),
		Dl(card(p, L::TextAlignJustify, t!("Metinde sözcük kaydırma"), Some(t!("Önizlemede Alt+Z")), lsw("look-wrap", p, L.look_text_wrap, |S, v| S.look_text_wrap = v))),
	]);
	let FontLabel = if L.look_text_font.is_empty() { t!("Varsayılan").to_string() } else { L.look_text_font.clone() };
	let CurFont = L.look_text_font.clone();
	v.push(Dl(card(
		p,
		L::Type,
		t!("Metin yazı tipi"),
		None,
		select_box("look-font", p, FontLabel, move |Cx| {
			std::iter::once(String::new())
				.chain(font_choices(Cx))
				.map(|F| {
					let Label = if F.is_empty() { t!("Varsayılan").to_string() } else { F.clone() };
					let Sel = F == CurFont;
					Choice::new(Label, Sel, move |_, Cx| {
						let F = F.clone();
						look_update(Cx, |S| S.look_text_font = F)
					})
				})
				.collect()
		}),
	)));
	let CurSize = L.look_text_font_size.round() as u32;
	v.push(Dl(card(
		p,
		L::ALargeSmall,
		t!("Metin boyutu"),
		None,
		select_box("look-font-size", p, format!("{CurSize} px"), move |_| {
			[11u32, 12, 13, 14, 15, 16, 18, 20, 24]
				.into_iter()
				.map(|n| Choice::new(format!("{n} px"), n == CurSize, move |_, Cx| look_update(Cx, |S| S.look_text_font_size = n as f32)))
				.collect()
		}),
	)));
	v.push(section(p, t!("Dosya türleri")));
	v.push(Dl(card(
		p,
		L::ListFilter,
		t!("DirectLook hangi dosyaları önizlesin"),
		None,
		ldropdown(
			"look-ext-mode",
			p,
			L.look_ext_allow_mode,
			vec![(false, t!("Hepsi, listedekiler hariç").to_string()), (true, t!("Yalnızca listedekiler").to_string())],
			|S, v| S.look_ext_allow_mode = v,
		),
	)));
	let Allow = L.look_ext_allow_mode;
	let List = if Allow { L.look_ext_allowlist.clone() } else { L.look_ext_blocklist.clone() };
	let Shown = if List.trim().is_empty() { "—".to_string() } else { List.clone() };
	v.push(Dl(card(
		p,
		L::CircleSlash,
		if Allow { t!("Önizlenecek uzantılar") } else { t!("Önizlenmeyecek uzantılar") },
		Some(&Shown),
		button("look-ext-edit", p, t!("Düzenle…"), move |Window, Cx| {
			let IsOk = crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |Text, _, Cx| {
				let Text = normalize_exts(&Text.unwrap_or_default());
				look_update(Cx, |S| if Allow { S.look_ext_allowlist = Text } else { S.look_ext_blocklist = Text });
				Ok(())
			});
			crate::prompt::show(
				if Allow { t!("Önizlenecek uzantılar") } else { t!("Önizlenmeyecek uzantılar") },
				Some(t!("Noktalı virgülle ayırın, örneğin: .iso; .insv; .psd").to_string()),
				Some((List.clone(), ".iso; .insv".to_string())),
				vec![IsOk, crate::prompt::Button::cancel()],
				Window,
				Cx,
			);
		}),
	)));
	v

}

fn normalize_exts(Text: &str) -> String {

	let mut Out: Vec<String> = Vec::new();
	for Part in Text.split([';', ',', ' ']) {
		let p = Part.trim().trim_start_matches('*').to_lowercase();
		if p.is_empty() || p == "." {
			continue;
		}
		let E = if p.starts_with('.') { p } else { format!(".{p}") };
		if !Out.contains(&E) {
			Out.push(E);
		}
	}
	Out.join(";")

}

#[cfg(test)]
mod wt_choice_tests {
	use super::{Settings, WT_ARGUMENTS_EXAMPLE, WtChoice, wt_arguments_answer};
	use fw_win::wt_profiles::Profile;

	#[test]
	fn custom_starts_from_what_is_chosen() {

		let profile = |Name: &str, Id: &str, UniqueName| Profile { name: Name.into(), id: Id.into(), unique_name: UniqueName, icon: None };
		let List = [profile("Git Bash", "{aa}", true), profile("Same", "{bb}", false)];
		let Text = |Id: &str| WtChoice::Profile(Id.into()).text(&List);
		assert_eq!(Text(""), "-d {folder}");
		assert_eq!(Text("{AA}"), r#"-p "Git Bash" -d {folder}"#);
		assert_eq!(Text("{bb}"), "-p {bb} -d {folder}", "a name two profiles have does not name one");
		assert_eq!(Text("{gone}"), "-p {gone} -d {folder}");
		assert_eq!(WtChoice::Custom("-M".into()).text(&List), "-M");

	}

	#[test]
	fn choosing_a_terminal_discards_the_arguments_and_the_profile() {

		let mut S = Settings::default();
		S.terminal_arguments = "-M".into();
		assert_eq!(WtChoice::of(&S), WtChoice::Custom("-M".into()));
		S.terminal_profile = "{aa}".into();
		S.choose_terminal("wt.exe".into());
		assert_eq!(WtChoice::of(&S), WtChoice::Profile(String::new()));

	}

	#[test]
	fn what_custom_saves() {

		assert_eq!(wt_arguments_answer("   "), Ok(String::new()));
		assert_eq!(wt_arguments_answer(" -d {folder} "), Ok("-d {folder}".to_string()));
		assert!(wt_arguments_answer(WT_ARGUMENTS_EXAMPLE).is_ok(), "the example can be saved as it is");
		assert!(wt_arguments_answer("tool --open {folder}").is_err());

	}
}

#[cfg(test)]
mod ext_tests {
	#[test]
	fn a_description_stays_as_written() {

		let Source = "C:\\Users\\x\n1. a *b*";
		let (Shown, At) = super::disclosure(Source, 0, true, "Less");
		assert_eq!(&Shown[..At], format!("{Source} "));
		assert_eq!(&Shown[At..], "Less");
		let (Shown, At) = super::disclosure("Üç satır", "Üç".len(), false, "Devamı");
		assert_eq!(&Shown[..At], "Üç… ");
		assert_eq!(&Shown[At..], "Devamı");

	}

	#[test]
	fn a_settings_page_is_known_by_its_argument() {

		assert_eq!(super::page_from_arg("dock"), super::Page::Dock);
		assert_eq!(super::page_from_arg("addons"), super::Page::Addons);
		assert_eq!(super::page_from_arg(""), super::Page::Look);

	}

	#[test]
	fn extension_lists_are_normalized() {

		assert_eq!(super::normalize_exts("iso, .PSD ;; insv *.Mkv .iso"), ".iso;.psd;.insv;.mkv");
		assert_eq!(super::normalize_exts("  "), "");

	}
}

fn advanced(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	let StartOn = fw_win::dialogs::starts_with_windows();
	hybrid::watch_load(true);
	let Load = hybrid::load_snapshot();
	let Pct = |v: Option<f32>| v.map(crate::i18n::pct).unwrap_or_else(|| "—".into());
	let Live = format!(
		"{} {} · {} {} · {} {} · {} {:.1} ms · {} {}",
		t!("Şu an:"),
		hybrid::current_backend_label(),
		t!("GPU yükü"),
		Pct(Load.gpu_percent),
		t!("CPU yükü"),
		Pct(Load.cpu_percent),
		t!("son kare"),
		Load.last_frame_ms,
		hybrid::switch_count(),
		t!("geçiş")
	);
	let DfmOn = crate::DEFAULT_FM.load(std::sync::atomic::Ordering::Relaxed);
	let DialogsOn = crate::FILE_DIALOGS.load(std::sync::atomic::Ordering::Relaxed);
	let HasDll = std::env::current_exe().is_ok_and(|E| E.with_file_name(fw_win::dialog_reg::DLL_NAME).exists());
	note_as(Sub::FilesArchives);
	let Archives = {
		let Row = card(
			p,
			L::FileArchive,
			t!("Arşivleri foldwick ile aç"),
			Some(t!("Zip, 7z, rar, tar için varsayılan uygulama Windows'ta seçilir. Açılan sayfada foldwick'i varsayılan yapın.")),
			button("dfm-arch", p, t!("Varsayılan uygulamalar"), |_, _| {
				let page = format!("ms-settings:defaultapps?registeredAppUser={}", fw_win::default_fm::APP_NAME);
				if let Err(E) = fw_win::shell::open(std::path::Path::new(&page)) {
					log::warn!("default apps page: {E:#}");
				}
			}),
		);
		if DfmOn { Row } else { inert_with_line(p, 50., t!("Yalnızca “{x}” açıkken işe yarar.").replace("{x}", t!("Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın")), Row) }
	};
	let mut Out: Vec<AnyElement> = Vec::new();
	part_at(Out.len(), Sub::GeneralBackup);
	Out.extend(vec![
		link_row(p, "export", L::Upload, t!("Ayarları dışa aktar"), None, |Window, Cx| pick_into(Window, Cx, t!("Ayarları dışa aktar"), PickTarget::Export)),
		link_row(p, "import", L::Download, t!("Ayarları içe aktar"), None, |Window, Cx| pick_into(Window, Cx, t!("Ayarları içe aktar"), PickTarget::Import)),
		link_row(p, "edit-file", L::FilePen, t!("Ayar dosyasını düzenle"), Some(t!("settings.toml metin düzenleyicide açılır")), |_, Cx| {
			if let Some(path) = settings::path() {
				crate::workspace::edit_in_text_editor(vec![path], Cx.global::<Settings>().text_editor_path.clone());
			}
		}),
	]);
	Out.push(reset_all_card(p));
	part_at(Out.len(), Sub::WindowsStartup);
	let HideTray = S.hide_tray_icon;
	let Pp = *p;
	Out.extend(vec![
		card(
			p,
			L::Power,
			if cfg!(target_os = "linux") { t!("Oturum açıldığında foldwick'i aç") } else { t!("Windows başladığında foldwick'i aç") },
			None,
			switch("start-win", p, StartOn, move |Window, _| {
				if let Ok(Exe) = std::env::current_exe().map(|E| fw_win::package::launch_path(&E)) {
					if let Err(E) = fw_win::dialogs::set_start_with_windows(&Exe, !StartOn) {
						log::warn!("start with Windows: {E}");
					}
				}
				Window.refresh();
			}),
		),
		toggle_expander(
			"run-in-background",
			p,
			L::PanelBottom,
			t!("Pencere kapatılınca arka planda çalışmaya devam et"),
			Some(t!("Bildirim alanında bir simge kalır; yeni pencere anında açılır")),
			S.run_in_background,
			|S, v| S.run_in_background = v,
			move || {
				vec![Kid::of(sub(
					&Pp,
					t!("Tepsi simgesini gizle"),
					Some(t!("Tepside simge göstermeden arka planda çalışmayı sürdürür")),
					switch("hide-tray-icon", &Pp, HideTray, move |_, Cx| settings::update(Cx, |S| S.hide_tray_icon = !HideTray)),
				))]
			},
			Cx,
		),
	]);
	part_at(Out.len(), Sub::FilesCopy);
	Out.push(section(p, t!("Kopyalama motoru")));
	Out.extend(vec![
		card(
			p,
			L::Zap,
			t!("Hızlı dosya işlemleri"),
			Some(t!("Kopyalama, başka sürücüye taşıma ve kalıcı silme kendi paralel motorumuzla. Kapalıyken her şey Windows'un motoruyla yapılır.")),
			sw("fast-ops", p, S.fast_file_ops, |S, v| S.fast_file_ops = v),
		),
		disk_kinds(p, S, Cx),
	]);
	part_at(Out.len(), Sub::FilesDelete);
	Out.extend(vec![
		card(
			p,
			L::Trash,
			t!("Hızlı Geri Dönüşüm Kutusu"),
			Some(t!("NTFS sürücülerde silinen öğeler Geri Dönüşüm Kutusu'na tek adımda taşınır (20.000 dosya bir saniyeden kısa). Kapalıyken Windows'un motoru kullanılır.")),
			sw("fast-recycle", p, S.fast_recycle, |S, v| S.fast_recycle = v),
		),
	]);
	part_at(Out.len(), Sub::FilesCopy);
	Out.extend(vec![
		card(
			p,
			L::SquareTerminal,
			t!("WSL'e kopyalarken indirme işaretini bırakma"),
			Some(t!("Windows, internetten inen bir dosyanın yanına WSL'de ayrı bir \"Zone.Identifier\" dosyası yazar. Açıkken kopyalama onu siler.")),
			sw("wsl-zone", p, S.wsl_drop_zone, |S, v| S.wsl_drop_zone = v),
		),
		card(
			p,
			L::ShieldCheck,
			t!("Kopyaları doğrula"),
			Some(t!("Kopyalama bitince her dosya kaynağıyla karşılaştırılır. Tam doğrulama kopyayı diskten okur; daha uzun sürer.")),
			dropdown(
				"copy-verify",
				p,
				S.copy_verify,
				vec![
					(crate::settings::CopyVerify::Off, t!("Kapalı").into()),
					(crate::settings::CopyVerify::Quick, t!("Hızlı: boyut ve tarih").into()),
					(crate::settings::CopyVerify::Full, t!("Tam: içerik").into()),
				],
				|S, v| S.copy_verify = v,
			),
		),
		card(
			p,
			L::CopyPlus,
			t!("Ad çakışmasında öne çıkan yanıt"),
			Some(t!("Kopyalanan ya da taşınan bir ad hedefte zaten varsa, işlemin kartında renkli gösterilen düğme. Diğerleri yine bir tıkla seçilir.")),
			dropdown(
				"conflict-primary",
				p,
				S.conflict_primary,
				vec![
					(crate::settings::ConflictPrimary::KeepBoth, t!("İkisini de tut").into()),
					(crate::settings::ConflictPrimary::Replace, t!("Değiştir").into()),
					(crate::settings::ConflictPrimary::Skip, t!("Atla").into()),
				],
				|S, v| S.conflict_primary = v,
			),
		),
		card(
			p,
			L::MessageSquare,
			t!("Ad çakışmasını pencerenin ortasında sor"),
			Some(t!("Kopyalanan ya da taşınan bir ad hedefte zaten varsa soru bir iletişim kutusunda açılır. İlerleme şeridi ya da kartı yerinde kalır.")),
			sw("conflict-in-dialog", p, S.conflict_in_dialog, |S, v| S.conflict_in_dialog = v),
		),
		card(
			p,
			L::Gauge,
			t!("Kopyalama hız sınırı"),
			Some(t!("Ağa veya USB belleğe kopyalarken bağlantıyı tıkamamak için.")),
			dropdown(
				"copy-limit",
				p,
				S.copy_speed_limit,
				std::iter::once((0, t!("Sınırsız").to_string())).chain([5u32, 10, 25, 50, 100, 250].into_iter().map(|m| (m, format!("{m} MB/s")))).collect(),
				|S, v| S.copy_speed_limit = v,
			),
		),
		card(
			p,
			L::List,
			t!("Kopyalama ve taşıma işlerini sırayla çalıştır"),
			Some(t!("Yeni kopyalama ve taşıma işleri önceki bitene kadar sırada bekler.")),
			sw("copy-queue-one", p, S.copy_queue_one, |S, v| S.copy_queue_one = v),
		),
	]);
	Out.push(section(p, t!("İlerleme ve bildirimler")));
	Out.extend(vec![
		card(
			p,
			L::ListChecks,
			t!("İlerleme nerede görünsün"),
			Some(t!("Kopyalama, taşıma ve silme çalışırken ilerlemenin nerede görüneceği. Durum Merkezi düğmesindeki halka her durumda çalışır.")),
			dropdown(
				"transfer-progress",
				p,
				S.transfer_progress,
				vec![
					(crate::settings::TransferProgress::StatusBar, t!("Durum çubuğu").into()),
					(crate::settings::TransferProgress::FloatingCard, t!("Yüzen kart").into()),
					(crate::settings::TransferProgress::StatusCenter, t!("Yalnız Durum Merkezi").into()),
				],
				|S, v| S.transfer_progress = v,
			),
		),
		card(
			p,
			L::Eraser,
			t!("Biten işlemleri temizle"),
			Some(t!("Durum Merkezi'ndeki biten işlemler bu kadar süre sonra kendiliğinden kalkar")),
			dropdown(
				"status-clear",
				p,
				S.status_clear_hours,
				vec![(0, t!("Hiçbir zaman").into()), (1, t!("1 saat sonra").into()), (24, t!("1 gün sonra").into()), (168, t!("1 hafta sonra").into())],
				|S, v| S.status_clear_hours = v,
			),
		),
		card(
			p,
			L::Bell,
			t!("Uzun işlemler bitince bildirim göster"),
			Some(t!("Kopyalama, taşıma, sıkıştırma 10 saniyeden uzun sürdüyse ve foldwick önde değilse")),
			sw("notify-ops", p, S.notify_long_ops, |S, v| S.notify_long_ops = v),
		),
		card(
			p,
			L::Volume2,
			t!("Uzun işlemler bitince ses çal"),
			Some(t!("10 saniyeden uzun süren bir kopyalama, taşıma ya da sıkıştırma bitince Windows'un sesi çalar; başarısız olduysa hata sesi")),
			sw("sound-ops", p, S.sound_long_ops, |S, v| S.sound_long_ops = v),
		),
	]);
	part_at(Out.len(), Sub::Performance);
	Out.extend(vec![
		shell(p)
			.child(card_body(
				p,
				L::Activity,
				t!("Çizim").into(),
				Some(t!("Otomatik ekran kartıyla çizer, bir oyun onu meşgul ederken işlemciye geçer. foldwick çok CPU kullanıyorsa Ekran kartı'nı deneyin.").into()),
				Some(dropdown(
					"renderer",
					p,
					S.renderer,
					vec![(RendererPref::Auto, t!("Otomatik").into()), (RendererPref::Gpu, t!("Ekran kartı (GPU)").into()), (RendererPref::Cpu, t!("İşlemci (CPU)").into())],
					|S, v| S.renderer = v,
				)),
			))
			.child(div().pl(px(56.)).pr_4().pb_3().text_xs().text_color(p.text_tertiary).child(Live))
			.into_any_element(),
	]);
	part_at(Out.len(), Sub::WindowsExplorer);
	let CatchExplorer = card(
		p,
		L::ExternalLink,
		t!("Explorer pencereleri foldwick'e taşınsın"),
		Some(t!("Bir program bir klasörü Explorer'da açınca pencere kapanır ve klasör burada açılır. Bu Bilgisayar ve Denetim Masası Explorer'da kalır.")),
		sw("catch-explorer", p, S.catch_explorer_windows, |S, v| S.catch_explorer_windows = v),
	);
	let CatchExplorer = if S.run_in_background {
		CatchExplorer
	} else {
		let Line = t!("Yalnızca foldwick çalışırken işe yarar. Pencere kapalıyken de işe yaraması için “{x}” ayarını açın.").replace("{x}", t!("Pencere kapatılınca arka planda çalışmaya devam et"));
		v_flex()
			.child(CatchExplorer)
			.child(turn_on_line(p, "catch-explorer-background", 50., Line, t!("Şimdi aç"), |_, Cx| settings::update(Cx, |S| S.run_in_background = true)))
			.into_any_element()
	};
	Out.extend(vec![
		run_mode_card(p, S),
		card(
			p,
			L::AppWindow,
			t!("Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın"),
			Some(t!("Klasörler, Win+E ve Dosya Gezgini'nin kendisi foldwick'te açılır, yalnızca bu Windows kullanıcısı için. Dosya Gezgini'ni geri almak için kapatın.")),
			switch("dfm", p, DfmOn, move |Window, Cx| {
				let Done = crate::settings_risky::default_fm(if DfmOn { crate::settings_risky::Fm::Off } else { crate::settings_risky::Fm::On });
				crate::settings_risky::refresh_after(Done, Cx);
				if !DfmOn {
					crate::settings_risky::ask_default_fm(false, Window, Cx);
				}
				Window.refresh();
			}),
		),
		CatchExplorer,
	]);
	#[cfg(windows)]
	Out.push(crate::taskbar_pin::row(p, Cx));
	part_at(Out.len(), Sub::Admin);
	if crate::admin_helper::OFFERED || cfg!(debug_assertions) || crate::admin_helper::ON.load(std::sync::atomic::Ordering::Relaxed) {
		let On = crate::admin_helper::ON.load(std::sync::atomic::Ordering::Relaxed);
		let Busy = crate::admin_helper::busy();
		let mut Row = div().child(card(
			p,
			L::ShieldCheck,
			t!("Yönetici izni gereken özellikler"),
			Some(t!("Açınca Windows bir kez yönetici izni sorar; ondan sonra yönetici izni gereken özellikler sormadan çalışır. Kapalıyken foldwick hiçbir zaman yönetici izni istemez. Kapatınca yapılan her şey geri alınır.")),
			switch("admin-helper", p, On, move |Window, Cx| {
				if !crate::admin_helper::busy() {
					crate::admin_helper::toggle(!On, Cx);
				}
				Window.refresh();
			}),
		));
		Row = Row.child(
			div().pl(px(56.)).pr_4().pb_2().text_xs().text_color(p.text_tertiary).child(t!("Şu an: sabit disklerde (HDD) Disk kullanımı, sürücünün dosya tablosunu okuyarak klasörleri tek tek gezmekten çok daha hızlı taranır.")),
		);
		let Note = if Busy { Some(t!("Windows'un izin penceresi bekleniyor…").into()) } else { crate::admin_helper::note() };
		if let Some(n) = Note {
			Row = Row.child(div().pl(px(56.)).pr_4().pb_3().text_xs().text_color(p.text_tertiary).child(n));
		}
		Out.push(Row.into_any_element());
	}
	part_at(Out.len(), Sub::WindowsExplorer);
	if let Some(Guard) = std::env::current_exe().ok().and_then(|E| fw_win::shell_switch::guard_next_to(&E)).filter(|_| !fw_win::package::is_packaged()) {
		let On = fw_win::shell_switch::is_on(&Guard);
		Out.push(card(
			p,
			L::Monitor,
			t!("Windows kabuğu olarak foldwick (deneysel)"),
			Some(t!("Bir sonraki oturum açışından itibaren Explorer yerine foldwick'in masaüstü, dock'u ve Başlat'ı açılır. Kapatıp oturumu yeniden açınca Explorer geri gelir. Bir sorun olursa ya da oturum açarken Shift basılı tutulursa Explorer kendiliğinden açılır.")),
			switch("shell-switch", p, On, move |Window, Cx| {
				let Guard = Guard.clone();
				if On {
					shell_off(&Guard);
					Window.refresh();
					return;
				}
				ask_shell_on(Guard, Window, Cx, |_| {});
			}),
		));
	}
	if let Some(Other) = fw_win::default_fm::other_folder_handler(fw_win::default_fm::CLASSES) {
		let Who = Other.program.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| Other.command.clone());
		let mut Text = t!("{program} klasörleri açan program olarak kayıtlı: Windows klasörleri onunla açar, foldwick'in varsayılan dosya yöneticisi ayarı geçerli olmaz.").replace("{program}", &Who);
		if !Other.program_exists {
			Text.push(' ');
			Text.push_str(t!("Bu program artık bulunamıyor, bu yüzden klasörler açılmıyor olabilir (\"Uygulama bulunamadı\")."));
		}
		let Take = button("dfm-take-over", p, t!("Yine de foldwick kullansın"), |Window, Cx| {
			let WasOn = crate::DEFAULT_FM.load(std::sync::atomic::Ordering::Relaxed);
			let Done = crate::settings_risky::default_fm(crate::settings_risky::Fm::TakeOver);
			crate::settings_risky::refresh_after(Done, Cx);
			crate::settings_risky::ask_default_fm(WasOn, Window, Cx);
			Window.refresh();
		});
		Out.push(card(p, L::TriangleAlert, t!("Klasörleri başka bir program açıyor"), Some(&Text), Take));
	}
	part_at(Out.len(), Sub::FilesArchives);
	Out.push(Archives);
	part_at(Out.len(), Sub::WindowsDialogs);
	let DialogsDesc: String = {
		let Base = if HasDll {
			t!("Uygulamaların dosya açma, kaydetme ve klasör seçme pencereleri foldwick ile açılır. Pencereye kendi seçeneklerini ekleyen uygulamalarda Windows'un penceresi açılır. Açık uygulamalarda, yeniden başlatınca geçerli olur.")
		} else {
			t!("foldwick_dialog.dll bulunamadı: foldwick'i kurulum betiğiyle kurun.")
		};
		if fw_win::smart_app_control::is_on() { format!("{Base} {}", t!("Akıllı Uygulama Denetimi açık: foldwick imzalanana kadar tarayıcılarda indirmeler engellenebilir.")) } else { Base.to_string() }
	};
	let SetDialogs = move |On: bool| {
		if !HasDll && On {
			return;
		}
		std::thread::spawn(move || {
			let Classes = fw_win::dialog_reg::CLASSES;
			let r = crate::set_file_dialogs(On);
			if let Err(E) = r {
				log::warn!("file dialogs: {E:#}");
			}
			crate::FILE_DIALOGS.store(fw_win::dialog_reg::is_enabled(Classes), std::sync::atomic::Ordering::Relaxed);
		});
	};
	let DialogsTitle = t!("Aç / Kaydet pencerelerinde foldwick");
	let DialogsSwitch = switch("dlg", p, DialogsOn, move |Window, Cx| {
		if !DialogsOn && HasDll {
			open_once("dialogs", Cx);
		}
		SetDialogs(!DialogsOn);
		Window.refresh();
	});
	let (Pp, SeeThrough, Rail, Placement, AutoJump) = (*p, S.picker_see_through, S.picker_sidebar_rail, S.dialog_placement, S.dialog_auto_jump);
	let GlassWindow = matches!(S.backdrop_in_use(), BackdropPref::Glass | BackdropPref::Acrylic);
	let Folders: Vec<(String, String)> = S.dialog_folders.iter().map(|(A, D)| (A.clone(), D.clone())).collect();
	let NoDll = t!("foldwick_dialog.dll bulunamadı: foldwick'i kurulum betiğiyle kurun.");
	Out.push(need_expander(
		"dialogs",
		p,
		L::FolderOpen,
		DialogsTitle,
		Some(DialogsDesc.as_str()),
		DialogsSwitch,
		DialogsOn,
		turn_on_to_use(DialogsTitle),
		t!("Şimdi aç"),
		move |Window, _| {
			SetDialogs(true);
			Window.refresh();
		},
		move || {
			let Glass = sub(
				&Pp,
				t!("Aç / Kaydet penceresinde de HyperGlass"),
				Some(t!("Kapalıyken pencere mattır: arkasındaki program görünmez, yazılar okunaklı kalır. Açıkken ana pencerenin malzemesi kullanılır.")),
				switch("picker-glass", &Pp, SeeThrough, move |_, Cx| settings::update(Cx, |S| S.picker_see_through = !SeeThrough)),
			);
			let mut Kids = vec![
				if GlassWindow { Kid::of(Glass) } else { Kid::free(inert_with_line(&Pp, 56., t!("Yalnızca pencerenin arka plan malzemesi HyperGlass ya da Akrilik iken işe yarar."), Glass)) },
				Kid::of(sub(
					&Pp,
					t!("Aç / Kaydet penceresinde kenar çubuğu açık"),
					Some(t!("Kapalıyken kenar çubuğu bir simge şerididir, üstüne gelince açılır. Pencerede kenarını sürükleyerek de değişir.")),
					switch("picker-sidebar", &Pp, !Rail, move |_, Cx| settings::update(Cx, |S| S.picker_sidebar_rail = !Rail)),
				)),
				Kid::of(sub(
					&Pp,
					t!("Aç / Kaydet penceresi nerede açılsın"),
					Some(if Placement == DialogPlacement::Last {
						t!("Pencere en son bırakıldığı ekranda ve yerde açılır; o ekran yoksa programın olduğu ekranın ortasında.")
					} else {
						t!("Diğer programların Aç / Kaydet penceresi programın olduğu ekranda açılır; konumu buradan seçilir.")
					}),
					dropdown(
						"dialog-placement",
						&Pp,
						Placement,
						vec![
							(DialogPlacement::Center, t!("Ekranın ortası").into()),
							(DialogPlacement::TopLeft, t!("Sol üst köşe").into()),
							(DialogPlacement::Last, t!("En son bırakıldığı yer").into()),
						],
						|S, v| S.dialog_placement = v,
					),
				)),
				Kid::of(sub(
					&Pp,
					t!("Aç / Kaydet penceresi açık foldwick klasöründe başlasın"),
					Some(t!("Açıkken pencere, son etkin foldwick sekmesinin klasöründe açılır; program için sabitlenmiş bir klasör varsa o öne geçer. Kaydet pencerelerindeki dosya adı korunur.")),
					switch("dialog-auto-jump", &Pp, AutoJump, move |_, Cx| settings::update(Cx, |S| S.dialog_auto_jump = !AutoJump)),
				)),
			];
			for (I, (App, Dir)) in Folders.into_iter().enumerate() {
				let Key = App.clone();
				Kids.push(Kid::of(sub(
					&Pp,
					App.trim_end_matches(".exe"),
					Some(&format!("{} {Dir}", t!("Aç / Kaydet penceresi hep bu klasörde açılır:"))),
					button(("dlg-folder", I), &Pp, t!("Kaldır"), move |_, Cx| {
						let Key = Key.clone();
						crate::settings::update(Cx, move |S| {
							S.dialog_folders.remove(&Key);
						});
					}),
				)));
			}
			if !HasDll {
				let Line = div().pl(px(56.)).pr_4().py_2().child(typography::CAPTION.apply(div()).whitespace_normal().text_color(Pp.text_secondary).child(NoDll)).into_any_element();
				Kids = std::iter::once(Kid::free(Line)).chain(Kids.into_iter().map(|K| Kid::free(inert_row(K.row)))).collect();
			}
			Kids
		},
		Cx,
	));
	{
		let Apps = S.dialog_windows_apps.clone();
		let Pp = *p;
		let Add = button("dlg-windows-add", p, t!("Program ekle…"), |_, Cx| {
			let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
			let Title = t!("Windows'un Aç / Kaydet penceresini alacak program").to_string();
			let Label = t!("Programlar").to_string();
			fw_win::sta::run(move |Owner| {
				let _ = Tx.send(fw_win::dialogs::pick(Owner, &Title, fw_win::dialogs::Pick::File { filters: &[(&Label, "*.exe")] }));
			});
			Cx.spawn(async move |Cx| {
				let Ok(Some(Exe)) = Rx.await else { return };
				let Some(Key) = Exe.file_name().map(|n| n.to_string_lossy().trim().to_lowercase()).filter(|K| !K.is_empty()) else { return };
				Cx.update(|Cx| {
					settings::update(Cx, move |S| {
						if !S.dialog_windows_apps.contains(&Key) {
							S.dialog_windows_apps.push(Key);
							S.dialog_windows_apps.sort();
						}
					})
				});
			})
			.detach();
		});
		let Off = S.dialog_windows_off.clone();
		let BuiltIns: Vec<String> = foldwick_dialog::proto::BUILT_IN_WINDOWS_APPS.iter().map(|A| A.to_lowercase()).collect();
		let BuiltInRows: Vec<AnyElement> = BuiltIns
			.iter()
			.enumerate()
			.map(|(I, App)| {
				let Key = App.clone();
				let On = !Off.iter().any(|O| O.eq_ignore_ascii_case(App));
				sub(
					&Pp,
					App.trim_end_matches(".exe"),
					Some(t!("Bu programda Windows'un Aç / Kaydet penceresi açılır.")),
					switch(("dlg-built-in", I), &Pp, On, move |_, Cx| {
						let Key = Key.clone();
						crate::settings::update(Cx, move |S| {
							if S.dialog_windows_off.iter().any(|O| O.eq_ignore_ascii_case(&Key)) {
								S.dialog_windows_off.retain(|O| !O.eq_ignore_ascii_case(&Key));
							} else {
								S.dialog_windows_off.push(Key);
								S.dialog_windows_off.sort();
							}
						});
					}),
				)
			})
			.collect();
		let List = expander(
			"dlg-windows-apps",
			p,
			L::AppWindow,
			t!("Windows'un Aç / Kaydet penceresini alan programlar"),
			None,
			Some(Add),
			move || {
				let mut Rows = BuiltInRows;
				Rows.extend(Apps.iter()
					.enumerate()
					.map(|(I, App)| {
						let Key = App.clone();
						sub(
							&Pp,
							App.trim_end_matches(".exe"),
							Some(t!("Bu programda Windows'un Aç / Kaydet penceresi açılır.")),
							button(("dlg-windows", I), &Pp, t!("Kaldır"), move |_, Cx| {
								let Key = Key.clone();
								crate::settings::update(Cx, move |S| S.dialog_windows_apps.retain(|A| *A != Key));
							}),
						)
					})
					.collect::<Vec<AnyElement>>());
				Rows
			},
			Cx,
		);
		Out.push(if HasDll {
			needs_on(p, "dlg-windows-needs", DialogsOn, DialogsTitle, List, move |Window, _| {
				SetDialogs(true);
				Window.refresh();
			})
		} else {
			inert_with_line(p, 50., NoDll, List)
		});
	}
	part_at(Out.len(), Sub::Developer);
	Out.extend([
		card(
			p,
			L::SquareTerminal,
			t!("Betikler açık klasörleri okuyabilsin"),
			Some(t!("\"foldwick --state\" açık pencereleri, sekmelerin klasörlerini ve seçimi JSON olarak yazar. Yalnızca bu Windows kullanıcısının programları okuyabilir; hiçbir şey değiştirilemez.")),
			sw("state-api", p, S.state_api, |S, v| S.state_api = v),
		),
	]);
	part_at(Out.len(), Sub::Diagnostics);
	Out.extend([
		card(
			p,
			L::ScrollText,
			t!("Günlük dosyası"),
			Some(t!("Uyarılar ve hatalar foldwick.log dosyasına yazılır (en çok 1 MB; dolunca eskisi .old olur). Bir sorunu bildirirken eklenebilir.")),
			button("log-open", p, t!("Klasörde göster"), |_, Cx| {
				if let Some(path) = crate::logfile::path() {
					Cx.defer(move |Cx| crate::workspace::route_ipc(format!("{}{}", crate::workspace::SELECT_TAB_PREFIX, path.display()), Cx));
				}
			}),
		),
	]);
	note_setting(t!("Bu bilgisayarda hız testi"), Some(t!("foldwick'in hızını bu bilgisayarda ölçme")));
	Out.push(section(p, t!("Bu bilgisayarda hız testi")));
	Out.extend(crate::bench_view::page(p, Cx));
	part_at(Out.len(), Sub::Performance);
	Out.push(section(p, t!("Küçük resim önbelleği")));
	Out.extend(crate::thumb_cache::cards(p, S, Cx));
	Out

}

fn privacy(p: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	let On = |B: bool| if B { t!("Açık") } else { t!("Kapalı") };
	let Wide = crate::look::config::get(Cx).look_system_wide;
	let Rows: Vec<(Sub, Option<&'static str>, &'static str, String)> = vec![
		(Sub::Updates, Some("Güncellemeleri kendiliğinden denetle ve indir"), t!("Güncellemeleri kendiliğinden denetle ve indir"), format!("{} · GitHub", On(S.auto_update))),
		(Sub::Addons, None, t!("Eklenti listesi"), t!("Bir eklenti kuruluyken 6 saatte bir, eklenti mağazası açılınca da okunur").to_string()),
		(Sub::Addons, None, t!("Eklentilerin yıldız ve indirme sayıları"), t!("Eklenti mağazası açılınca GitHub'dan okunur, en çok 12 saatte bir").to_string()),
		(Sub::DockLeft, None, t!("Hava durumu"), t!("Yalnızca Dock'ta bir şehir ya da konum seçiliyken Open-Meteo'dan alınır").to_string()),
		(Sub::Ferry, Some("Bu bilgisayarı kimler görebilir"), "Ferry", if S.ferry_enabled {
			let who = match S.ferry_visibility {
				crate::settings::FerryVisibility::Off => t!("Hiç kimse"),
				crate::settings::FerryVisibility::Trusted => t!("Yalnız güvenilir cihazlar"),
				crate::settings::FerryVisibility::Everyone => t!("Herkes (10 dakika)"),
			};
			format!("{} · {}: {}", On(true), t!("Bu bilgisayarı kimler görebilir"), who)
		} else {
			On(false).to_string()
		}),
		(Sub::HyperSearch, Some("Chrome ve Edge yer imlerini de ara"), t!("Chrome ve Edge yer imlerini de ara"), format!("{} · {}", On(S.quick_search_bookmarks), t!("Yer imleri bu bilgisayarda okunur, hiçbir yere gönderilmez"))),
		(Sub::Developer, Some("Betikler açık klasörleri okuyabilsin"), t!("Betikler açık klasörleri okuyabilsin"), On(S.state_api).to_string()),
		(Sub::LookWindow, Some("Explorer ve masaüstünde de Boşluk ile önizle"), t!("Explorer ve masaüstünde de Boşluk ile önizle"), format!("{} · {}", On(Wide), t!("Açıkken bir klavye kancası Boşluk tuşunu her yerde dinler"))),
	];
	let mut Out = vec![
		typography::BODY
			.apply(div())
			.px_1()
			.pb_2()
			.whitespace_normal()
			.text_color(p.text_secondary)
			.child(t!("foldwick telemetri ve çökme raporu göndermez. Bilgisayarın dışına bir şey gönderen ya da bir şey okuyan her ayar burada; birine tıklayınca kendi sayfası açılır."))
			.into_any_element(),
	];
	for (I, (To, Mark, Title, state)) in Rows.into_iter().filter(|r| nav::on_this_system(r.0)).enumerate() {
		Out.push(
			shell(p)
				.id(("privacy-row", I))
				.cursor_pointer()
				.hover(|D| D.bg(p.pressed))
				.on_click(move |_, Window, Cx| {
					open_place(Place::sub(To), Cx);
					if let Some(M) = Mark {
						mark_found(crate::i18n::t(M).to_string(), Window, Cx);
					}
					Window.refresh();
				})
				.child(
					h_flex()
						.min_h(px(56.))
						.px_4()
						.py_2()
						.gap_4()
						.items_center()
						.child(Icon::new(nav::info(To).icon).size(icon::MD).text_color(p.text_secondary))
						.child(
							v_flex()
								.flex_1()
								.min_w_0()
								.child(div().text_sm().whitespace_normal().child(Title))
								.child(typography::CAPTION.apply(div()).whitespace_normal().text_color(p.text_secondary).child(state)),
						)
						.child(div().flex_shrink_0().text_xs().text_color(p.text_secondary).child(path_text(To)))
						.child(Icon::new(L::ChevronRight).size(icon::SM).text_color(p.text_secondary)),
				)
				.into_any_element(),
		);
	}
	Out

}

pub(crate) fn open_url(Url: &'static str) {
	std::thread::spawn(move || {
		let _ = fw_win::shell::open(std::path::Path::new(Url));
	});
}

pub(crate) fn update_channel_control(p: &Palette, S: &Settings) -> AnyElement {
	dropdown("update-channel", p, S.beta_updates, update_channels(), |S, v| S.beta_updates = v)
}

pub(crate) fn update_channels() -> Vec<(crate::settings::UpdateChannel, String)> {
	vec![
		(crate::settings::UpdateChannel::Stable, t!("Kararlı (Stable)").into()),
		(crate::settings::UpdateChannel::Canary, "Canary".into()),
		(crate::settings::UpdateChannel::Nightly, "Nightly".into()),
	]
}

fn update_card(p: &Palette, S: &Settings) -> AnyElement {

	use crate::installer::State;
	let state = crate::installer::state();
	let Text = match &state {
		State::NotInstalled => t!("Bu kopya kurulum programıyla kurulmadı: güncellemeleri GitHub'dan indirin.").to_string(),
		State::Store => t!("Güncellemeleri Microsoft Store getirir.").to_string(),
		State::StoreUpdate => t!("Microsoft Store'da yeni sürüm var.").to_string(),
		State::Idle => t!("Güncellemeler GitHub'dan gelir.").to_string(),
		State::Checking => t!("Denetleniyor…").to_string(),
		State::UpToDate => t!("foldwick güncel.").to_string(),
		State::Available(v) => format!("{} {v}", t!("Yeni sürüm var:")),
		State::Downloading(v, Pct) => format!("{} {v} · {}", t!("İndiriliyor:"), crate::i18n::pct(*Pct as f32)),
		State::Preparing(v) => format!("{} {v}", t!("Hazırlanıyor:")),
		State::Ready(v) => format!("{} {v}. {}", t!("İndirildi:"), t!("Yeniden başlatınca uygulanır.")),
		State::Failed(E) => format!("{} {E}", t!("Denetlenemedi:")),
	};
	let Control = match state {
		State::NotInstalled => div().into_any_element(),
		State::Store => h_flex()
			.gap_2()
			.child(button("upd-check", p, t!("Güncellemeleri denetle"), |Window, Cx| {
				check_updates_now(Cx);
				Window.refresh();
			}))
			.child(button("upd-store", p, t!("Microsoft Store'da aç"), |_, _| open_url(STORE_PAGE)))
			.into_any_element(),
		State::StoreUpdate => button("upd-store", p, t!("Microsoft Store'da aç"), |_, _| open_url(STORE_PAGE)),
		State::Ready(_) => h_flex()
			.gap_2()
			.child(button("upd-again", p, t!("Yeniden denetle"), |Window, Cx| {
				check_updates_now(Cx);
				Window.refresh();
			}))
			.child(button("upd-restart", p, t!("Yeniden başlat ve güncelle"), |_, Cx| {
				crate::installer::restart_to_update_saving(Cx);
			}))
			.into_any_element(),
		State::Available(_) => h_flex()
			.gap_2()
			.child(button("upd-again", p, t!("Yeniden denetle"), |Window, Cx| {
				check_updates_now(Cx);
				Window.refresh();
			}))
			.child(button("upd-download", p, t!("İndir"), |Window, Cx| {
				download_update_now(Cx);
				Window.refresh();
			}))
			.into_any_element(),
		State::Checking | State::Downloading(..) | State::Preparing(_) => div().into_any_element(),
		_ => button("upd-check", p, t!("Güncellemeleri denetle"), |Window, Cx| {
			check_updates_now(Cx);
			Window.refresh();
		}),
	};
	let _ = S;
	let icon = match state {
		State::Available(_) | State::Downloading(..) | State::Preparing(_) => L::Download,
		State::Ready(_) => L::CircleCheck,
		_ => L::RefreshCw,
	};
	let Tint = p.accent;
	let Layer = match state {
		State::Checking | State::Preparing(_) => Some(
			glow(Tint, 0.22)
				.w(relative(0.3))
				.with_animation(
					"upd-sweep",
					Animation::new(std::time::Duration::from_millis(1200)).repeat().with_easing(ease_in_out),
					|El, t| El.left(relative(-0.3 + 1.3 * t)),
				)
				.into_any_element(),
		),
		State::Downloading(_, Pct) => Some(
			div()
				.absolute()
				.top_0()
				.bottom_0()
				.left_0()
				.w(relative(Pct as f32 / 100.0))
				.overflow_hidden()
				.bg(Tint.opacity(0.18))
				.child(
					glow(Tint, 0.2).w(px(120.)).with_animation(
						"upd-run",
						Animation::new(std::time::Duration::from_millis(1000)).repeat(),
						|El, t| El.left(relative(-0.2 + 1.2 * t)),
					),
				)
				.into_any_element(),
		),
		State::Ready(_) => Some(div().absolute().inset_0().bg(Tint.opacity(0.14)).into_any_element()),
		_ => None,
	};
	shell(p)
		.relative()
		.overflow_hidden()
		.when(matches!(state, State::Ready(_)), |D| D.border_color(Tint.opacity(0.6)))
		.children(Layer)
		.child(card_body(p, icon, t!("Güncellemeler").into(), Some(Text.into()), Some(Control)))
		.into_any_element()

}

fn glow(c: Hsla, Alpha: f32) -> Div {

	let Half = |From: f32, To: f32| {
		div().flex_1().h_full().bg(linear_gradient(90., linear_color_stop(c.opacity(From), 0.), linear_color_stop(c.opacity(To), 1.)))
	};
	div().absolute().top_0().bottom_0().flex().child(Half(0., Alpha)).child(Half(Alpha, 0.))

}

pub(crate) const STORE_PAGE: &str = "ms-windows-store://downloadsandupdates";

pub(crate) fn check_updates_now(Cx: &mut App) {

	crate::installer::set_update_channel(Cx.global::<Settings>().beta_updates);
	let Download = Cx.global::<Settings>().auto_update;
	Cx.spawn(async move |Cx| {
		let Run = Cx.background_executor().spawn(async move { crate::installer::check(Download) });
		crate::installer::redraw_while_busy(Cx).await;
		Run.await;
		Cx.update(|Cx| Cx.refresh_windows());
	})
	.detach();

}

fn download_update_now(Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Run = Cx.background_executor().spawn(async { crate::installer::download_available() });
		crate::installer::redraw_while_busy(Cx).await;
		Run.await;
		Cx.update(|Cx| Cx.refresh_windows());
	})
	.detach();
}

pub(crate) const DISCORD_URL: &str = "";
pub(crate) const SOURCEFORGE_REVIEW_URL: &str = "";
pub(crate) const STORE_REVIEW_URL: &str = "";

fn about_wordmark(p: &Palette) -> AnyElement {

	use std::sync::{Arc, Mutex};
	static DRAWN: Mutex<[Option<Arc<gpui::RenderImage>>; 2]> = Mutex::new([None, None]);

	let Ink = if p.dark { crate::brand::WORDMARK_INK } else { "#1b1a1f" };
	let Image = {
		let mut Drawn = DRAWN.lock().unwrap_or_else(|E| E.into_inner());
		let Slot = &mut Drawn[p.dark as usize];
		if Slot.is_none() {
			*Slot = crate::brand::wordmark_image((44.0f32 * 2.0) as u32, Ink);
		}
		Slot.clone()
	};
	let Some(Image) = Image else { return div().into_any_element() };
	div()
		.px_1()
		.pt_2()
		.pb_3()
		.child(gpui::img(Image).h(px(44.0f32)).w(px(44.0f32 * crate::brand::wordmark_aspect())))
		.into_any_element()

}

fn about(p: &Palette, Cx: &mut App) -> Vec<AnyElement> {

	let Ver = crate::installer::version_full();
	let Version = format!("{} {Ver}", t!("Sürüm:"));
	let Pp = *p;
	let S = Cx.global::<Settings>().clone();
	let mut v = vec![
		about_wordmark(p),
		card(
			p,
			L::FolderOpen,
			"foldwick",
			Some(&Version),
			button("copy-ver", p, t!("Kopyala"), move |_, Cx| Cx.write_to_clipboard(ClipboardItem::new_string(format!("foldwick {Ver}")))),
		),
		div()
			.px_1()
			.text_xs()
			.text_color(p.text_secondary)
			.child(t!("Rust + GPUI ile yazılmış, hiç donmayan hafif dosya yöneticisi."))
			.into_any_element(),
		section(p, t!("Açık kaynak")),
		link_row(
			p,
			"icons8-credit",
			L::Image,
			"Icons8",
			Some("icons8.com"),
			|_, _| open_url("https://icons8.com/icon/Ey9jEx96rxU0/undo"),
		),
		expander(
			"libs",
			p,
			L::Library,
			t!("Üçüncü taraf kütüphaneler"),
			None,
			None,
			move || {
				[
					("GPUI", "Apache-2.0"),
					("Velopack", "MIT"),
					("windows-rs", "MIT / Apache-2.0"),
					("Lucide icons", "ISC"),
					("zip, sevenz-rust2, tar, flate2, zstd", "MIT / Apache-2.0"),
					("notify", "CC0 / Artistic-2.0"),
					("chrono, serde, toml", "MIT / Apache-2.0"),
				]
				.iter()
				.map(|(n, l)| sub(&Pp, n, Some(l), div().into_any_element()))
				.collect()
			},
			Cx,
		),
		expander(
			"emoji-license",
			p,
			L::ScrollText,
			t!("Emoji verileri"),
			Some("Unicode License v3"),
			None,
			|| {
				let notice = include_str!("../assets/emoji/unicode-license.txt");
				notice.replace("\r\n", "\n").split("\n\n").map(|paragraph| {
					div().px_4().py_1().whitespace_normal().text_sm().text_color(p.text)
						.child(paragraph.trim().replace('\n', " ")).into_any_element()
				}).collect()
			},
			Cx,
		),
	];
	part_at(v.len(), Sub::Updates);
	v.push(update_card(p, &S));
	let OwnUpdates: Vec<AnyElement> = if fw_win::package::is_packaged() {
		Vec::new()
	} else {
		vec![
		card(
			p,
			L::Download,
			t!("Güncellemeleri kendiliğinden denetle ve indir"),
			Some(t!("Arka planda denetlenir ve indirilir; bir sonraki açılışta uygulanır.")),
			sw("auto-upd", p, S.auto_update, |S, v| S.auto_update = v),
		),
		card(
			p,
			L::Sparkles,
			t!("Güncelleme kanalı"),
			Some(if crate::installer::is_beta(env!("CARGO_PKG_VERSION")) && S.beta_updates == crate::settings::UpdateChannel::Stable {
				t!("Bu kopya bir test sürümüdür: kanal Kararlı olsa da kendi kanalının sonraki sürümlerini alır, kararlı sürüm çıkınca ona geçer.")
			} else {
				t!("Kararlı yalnızca yayınlanan sürümleri alır, Canary betaları da, Nightly günlük yapıları da (bozulabilirler). Kararlı'ya dönünce bu sürüm, bir sonraki kararlı sürüm çıkana kadar kalır.")
			}),
			update_channel_control(p, &S),
		),
		]
	};
	v.extend(OwnUpdates);
	v.push(skipped_update_card(p, &S));
	v.push(card(
		p,
		L::Sparkles,
		t!("Güncellemeden sonra yenilikleri göster"),
		Some(t!("Güncellemeden sonra açılan ilk pencerede, yeni sürümün getirdiklerini anlatan bir sekme bir kez açılır.")),
		sw("whats-new", p, S.show_whats_new, |S, v| S.show_whats_new = v),
	));
	part_at(v.len(), Sub::GeneralStartup);
	if crate::whats_new::has_page_for_running_version() {
		v.push(link_row(p, "whats-new-open", L::Sparkles, t!("Yenilikler"), Some(t!("Bu sürümde neler yeni, bir sekmede.")), |_, Cx| {
			Cx.defer(|Cx| {
				crate::workspace::show_whats_new(Cx);
			});
		}));
	}
	v.push(link_row(p, "open-log", L::FolderOpen, t!("Kayıt ve ayar klasörünü aç"), settings::app_dir().map(|D| D.display().to_string()).as_deref(), |_, Cx| {
		if let Some(D) = settings::app_dir() {
			crate::open_main_window_in_front(Some(fw_core::history::Location::Path(D)), Cx);
		}
	}));
	v

}

fn skipped_update_card(p: &Palette, S: &Settings) -> AnyElement {

	let Control = match &S.dismissed_update {
		Some(_) => button("skipped-update-undo", p, t!("Geri al"), |_, Cx| settings::update(Cx, |S| S.dismissed_update = None)),
		None => div().into_any_element(),
	};
	let Desc = match &S.dismissed_update {
		Some(v) => t!("{v} sürümünü atladınız: bu sürüm için güncelleme bildirimi gösterilmez.").replace("{v}", v),
		None => t!("Atlanan bir sürüm yok.").to_string(),
	};
	card(p, L::SkipForward, t!("Atlanan sürüm"), Some(Desc.as_str()), Control)

}

fn show_home_section(S: &mut Settings, Key: &str, Show: bool) {

	S.home_hidden.retain(|h| h != Key);
	if !Show {
		S.home_hidden.push(Key.to_string());
	}

}

fn show_section(S: &mut Settings, Key: &str, Show: bool) {

	S.sidebar_hidden.retain(|h| h != Key);
	if !Show {
		S.sidebar_hidden.push(Key.to_string());
	}

}

enum PickTarget {
	BackgroundImage,
	Ide,
	Export,
	Import,
	Terminal,
	TextEditor,
	Git,
	QuickLook,
	DocxTemplate,
}

fn notice_on(Origin: AnyWindowHandle, Title: &str, Message: String, Cx: &mut App) {

	for w in [Some(Origin), Cx.active_window(), Cx.windows().first().copied()].into_iter().flatten() {
		if w.update(Cx, |_, Window, Cx| crate::prompt::notice(Title.to_string(), Message.clone(), Window, Cx)).is_ok() {
			return;
		}
	}
	log::warn!("a notice could not be shown: {Title}: {Message}");

}

fn pick_into(Window: &mut Window, Cx: &mut App, Title: &str, Target: PickTarget) {

	let Origin = Window.window_handle();
	let Title = Title.to_string();
	let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
	let Images = [(t!("Resimler"), "*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif")];
	let Exe = [(t!("Programlar"), "*.exe;*.cmd;*.bat")];
	let Toml = [(t!("Ayar dosyası"), "*.toml")];
	let Import = [(t!("Ayar dosyası"), "*.toml;*.zip")];
	let WithThemes = [(t!("Ayarlar ve temalar"), "*.zip"), (t!("Yalnızca ayarlar"), "*.toml")];
	let Docx = [(t!("DOCX şablonu"), "*.docx")];
	let (Images, Exe, Toml, Import, WithThemes, Docx) = (
		Images.map(|(A, B)| (A.to_string(), B.to_string())),
		Exe.map(|(A, B)| (A.to_string(), B.to_string())),
		Toml.map(|(A, B)| (A.to_string(), B.to_string())),
		Import.map(|(A, B)| (A.to_string(), B.to_string())),
		WithThemes.map(|(A, B)| (A.to_string(), B.to_string())),
		Docx.map(|(A, B)| (A.to_string(), B.to_string())),
	);
	let kind = match Target {
		PickTarget::BackgroundImage => 0,
		PickTarget::Ide => 1,
		PickTarget::Export => 2,
		PickTarget::Import => 3,
		PickTarget::Terminal => 4,
		PickTarget::TextEditor => 5,
		PickTarget::Git => 6,
		PickTarget::QuickLook => 7,
		PickTarget::DocxTemplate => 8,
	};
	fw_win::sta::run(move |Owner| {
		use fw_win::dialogs::{Pick, pick};
		fn f(v: &[(String, String)]) -> Vec<(&str, &str)> {
			v.iter().map(|(A, B)| (A.as_str(), B.as_str())).collect()
		}
		let r = match kind {
			0 => pick(Owner, &Title, Pick::File { filters: &f(&Images) }),
			1 | 4 | 5 | 6 => pick(Owner, &Title, Pick::File { filters: &f(&Exe) }),
			7 => pick(Owner, &Title, Pick::File { filters: &[("QuickLook", "QuickLook.exe")] }),
			8 => pick(Owner, &Title, Pick::File { filters: &f(&Docx) }),
			2 if crate::themes::list().is_empty() => pick(Owner, &Title, Pick::Save { filters: &f(&Toml), default_name: "foldwick-ayarlar.toml" }),
			2 => pick(Owner, &Title, Pick::Save { filters: &f(&WithThemes), default_name: "foldwick-ayarlar.zip" }),
			_ => pick(Owner, &Title, Pick::File { filters: &f(&Import) }),
		};
		let _ = Tx.send(r);
	});
	Cx.spawn(async move |Cx| {
		let Ok(Some(path)) = Rx.await else { return };
		let Read = if kind == 3 {
			let path = path.clone();
			Some(Cx.background_spawn(async move { crate::settings_bundle::read(&path, crate::themes::dir().as_deref()) }).await)
		} else {
			None
		};
		let _ = Cx.update(|Cx| match kind {
			0 => settings::update(Cx, |S| S.background_image = Some(path)),
			1 => settings::update(Cx, |S| S.ide_path = path.display().to_string()),
			4 => settings::update(Cx, |S| S.choose_terminal(path.display().to_string())),
			5 => settings::update(Cx, |S| S.text_editor_path = path.display().to_string()),
			8 => settings::update(Cx, |S| S.docx_template = path.display().to_string()),
			7 => {
				if crate::quicklook::valid_override(&path) {
					settings::update(Cx, |S| S.quicklook_path = path.display().to_string());
				} else {
					notice_on(Origin, t!("QuickLook program yolu"), t!("QuickLook.exe dosyasını seçin.").into(), Cx);
				}
			}
			6 => {
				let Program = path.display().to_string();
				fw_win::git_program::forget(&Program);
				settings::update(Cx, |S| S.git_path = Program)
			}
			2 => {
				let S = Cx.global::<Settings>().clone();
				let Dialogs = fw_win::dialog_reg::is_enabled(fw_win::dialog_reg::CLASSES);
				let Done = Cx.background_spawn(async move {
					let Table = toml::Table::try_from(&S).unwrap_or_default();
					let Text = crate::settings_transfer::export_text(&Table, Dialogs, &crate::settings_transfer::profile())?;
					match crate::themes::dir().filter(|_| crate::settings_bundle::is_bundle(&path)) {
						Some(Root) => crate::settings_bundle::write(&path, &Text, &Root, &crate::themes::list()),
						None => Ok(std::fs::write(&path, Text).map(|_| Vec::new())?),
					}
				});
				Cx.spawn(async move |Cx| {
					let Done = Done.await;
					Cx.update(|Cx| match Done {
						Ok(Left) if Left.is_empty() => {}
						Ok(Left) => notice_on(Origin, t!("Ayarları dışa aktar"), format!("{}\n\n• {}", t!("Ayarlar dışa aktarıldı. Bir temanın kullanamadığı şu dosyalar dışarıda kaldı:"), short_list(&Left)), Cx),
						Err(E) => {
							log::warn!("export settings: {E:#}");
							notice_on(Origin, t!("Ayarları dışa aktar"), format!("{}: {E}", t!("Ayarlar dışa aktarılamadı")), Cx);
						}
					});
				})
				.detach();
			}
			_ => {
				let Some(Read) = Read else { return };
				let (Read, Themes) = match Read {
					Ok(File) => (File.settings, File.new_themes),
					Err(E) => {
						log::warn!("import settings: {} could not be read: {E:#}", path.display());
						notice_on(Origin, t!("Ayarları içe aktar"), format!("{}: {E}", t!("Ayar dosyası okunamadı")), Cx);
						return;
					}
				};
				let (Text, Dialogs) = match crate::settings_transfer::import_text(Read.trim_start_matches('\u{feff}'), &crate::settings_transfer::profile()) {
					Ok(v) => v,
					Err(E) => {
						log::warn!("import settings: {} is not a settings file: {E}", path.display());
						notice_on(Origin, t!("Ayarları içe aktar"), format!("{}: {E}", t!("Ayar dosyası geçerli bir ayar dosyası değil")), Cx);
						return;
					}
				};
				let Classes = fw_win::dialog_reg::CLASSES;
				let Current = toml::Table::try_from(Cx.global::<Settings>()).unwrap_or_default();
				let Imported: toml::Table = toml::from_str(&Text).unwrap_or_default();
				let Programs = crate::settings_transfer::changed_programs(&Imported, &Current);
				let DialogsOn = Dialogs == Some(true) && !fw_win::dialog_reg::is_enabled(Classes);
				if Programs.is_empty() && !DialogsOn && Themes.is_empty() {
					if !crate::settings_transfer::apply_import(Text, Dialogs, true, Cx) {
						notice_on(Origin, t!("Ayarları içe aktar"), t!("Ayarlar alınamadı. Ayrıntı günlükte.").into(), Cx);
					}
					return;
				}
				let Brought = Imported.get("theme_folder").and_then(|v| v.as_str()).is_some_and(|n| Themes.iter().any(|t| t == n));
				let mut What: Vec<String> = Programs.iter().filter(|K| !Brought || **K != "theme_folder").map(|K| program_key_name(K).to_string()).collect();
				What.dedup();
				if DialogsOn {
					What.push(t!("foldwick'in Aç / Kaydet pencereleri").to_string());
				}
				if !Themes.is_empty() {
					What.push(format!("{}: {}", t!("Yeni temalar"), short_list(&Themes).replace("\n• ", ", ")));
				}
				let Lead = if !Themes.is_empty() && What.len() == 1 {
					t!("Bu dosyada temalar da var. Yalnızca dosyaya güveniyorsan al:")
				} else {
					t!("Bu dosya foldwick'in çalıştıracağı programları da değiştiriyor. Yalnızca dosyaya güveniyorsan al:")
				};
				let Message = format!("{Lead}\n\n• {}", What.join("\n• "));
				let mut Asked = None;
				for w in [Some(Origin), Cx.active_window(), Cx.windows().first().copied()].into_iter().flatten() {
					let Message = Message.clone();
					match w.update(Cx, |_, Window, Cx| {
						crate::prompt::pick_rich(
							t!("Ayarları içe aktar"),
							Message,
							None,
							vec![
								(t!("Bunları da al").into(), crate::prompt::Kind::Normal),
								(t!("Benimkiler kalsın").into(), crate::prompt::Kind::Primary),
								(t!("İptal").into(), crate::prompt::Kind::Normal),
							],
							Window,
							Cx,
						)
					}) {
						Ok(Rx) => {
							Asked = Some(Rx);
							break;
						}
						Err(E) => log::warn!("import settings: the question could not be shown on a window: {E}"),
					}
				}
				let Some(Rx) = Asked else {
					log::warn!("import settings: no window could show the question so nothing was imported");
					return;
				};
				Cx.spawn(async move |Cx| {
					let Take = match Rx.await {
						Ok(0) => true,
						Ok(1) => false,
						_ => return,
					};
					let Failed = if Take && !Themes.is_empty() {
						let Themes = Themes.clone();
						Cx.background_spawn(async move { crate::themes::dir().map(|D| crate::settings_bundle::install_themes(&path, &D, &Themes)).unwrap_or(Themes) }).await
					} else {
						Vec::new()
					};
					Cx.update(|Cx| {
						if !crate::settings_transfer::apply_import(Text, Dialogs, Take, Cx) {
							notice_on(Origin, t!("Ayarları içe aktar"), t!("Ayarlar alınamadı. Ayrıntı günlükte.").into(), Cx);
							return;
						}
						let Theme = Cx.global::<Settings>().theme_folder.clone();
						if Take && Themes.contains(&Theme) {
							crate::themes::set("");
							crate::themes::set(&Theme);
							crate::settings::SettingsExt::apply_text_size(Cx.global::<Settings>());
							settings::apply_window_theme(Cx);
						}
						if !Failed.is_empty() {
							notice_on(Origin, t!("Ayarları içe aktar"), format!("{}\n\n• {}", t!("Ayarlar alındı. Şu temalar alınamadı, ayrıntı günlükte:"), short_list(&Failed)), Cx);
						}
					});
				})
				.detach();
			}
		});
	})
	.detach();

}

fn short_list(Names: &[String]) -> String {

	let mut S = Names.iter().take(8usize).map(String::as_str).collect::<Vec<_>>().join("\n• ");
	if Names.len() > 8usize {
		S.push_str(&format!("\n• … (+{})", Names.len() - 8usize));
	}
	S

}

fn program_key_name(Key: &str) -> &'static str {
	match Key {
		"git_path" => t!("Git programı"),
		"ide_path" => t!("Kod düzenleyici"),
		"terminal_path" | "terminal_profile" => t!("Terminal"),
		"terminal_arguments" => t!("Windows Terminal bağımsız değişkenleri"),
		"quicklook_path" => t!("QuickLook program yolu"),
		"text_editor_path" => t!("Metin düzenleyici"),
		"docx_template" => t!("DOCX şablonu"),
		"open_rules" => t!("Dosya türlerinin açıldığı programlar"),
		"toolbar_commands" => t!("Özel komutlar"),
		"app_icon" => t!("foldwick'in kendi simgesi"),
		"background_image" => t!("Arka plan resmi"),
		"dock_start_icon" => t!("Başlat düğmesi simgesi"),
		"ferry_enabled" | "ferry_visibility" | "ferry_auto_accept_trusted" => t!("Ferry"),
		"dock_task_manager_program" => t!("Dock'ta Görev Yöneticisi"),
		"state_api" => t!("Betikler açık klasörleri okuyabilsin"),
		"pinned" | "startup_pages" | "new_tab_folder" | "folder_aliases" => t!("Başka bir bilgisayardaki klasörler"),
		_ => t!("Kurulu tema"),
	}
}

type DrivePick = (Vec<fw_win::drives::Drive>, Vec<String>, Vec<String>, Vec<fw_win::syncroots::SyncRoot>);

fn drive_pick(Cx: &mut App) -> DrivePick {

	static PICK: parking_lot::Mutex<Option<(std::time::Instant, DrivePick)>> = parking_lot::Mutex::new(None);
	static LOOKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
	let Fresh = PICK.lock().as_ref().is_some_and(|(At, _)| At.elapsed() < std::time::Duration::from_secs(60));
	if !Fresh && !LOOKING.swap(true, std::sync::atomic::Ordering::Relaxed) {
		Cx.spawn(async move |Cx| {
			let pick = Cx
				.background_executor()
				.spawn(async {
					let Drives = fw_win::drives::list_drives();
					let Letters = |Roots: Vec<std::path::PathBuf>| {
						Roots.iter().filter_map(|r| r.to_string_lossy().chars().next().map(|c| c.to_ascii_uppercase().to_string())).collect::<Vec<_>>()
					};
					(Drives, Letters(fw_win::indexer::local_roots(false)), Letters(fw_win::indexer::local_roots(true)), fw_win::syncroots::list())
				})
				.await;
			*PICK.lock() = Some((std::time::Instant::now(), pick));
			LOOKING.store(false, std::sync::atomic::Ordering::Relaxed);
			let _ = Cx.update(|Cx| Cx.refresh_windows());
		})
		.detach();
	}
	PICK.lock().as_ref().map(|(_, D)| D.clone()).unwrap_or_else(|| (Vec::new(), Vec::new(), Vec::new(), Vec::new()))

}

fn index_drives_card(p: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let (Drives, AutoSoft, AutoHard, Clouds) = drive_pick(Cx);
	let Auto: HashSet<String> = if S.index_hard_drives { AutoHard } else { AutoSoft }.into_iter().collect();
	let mut Rows = v_flex().py_1();
	for D in Drives.into_iter().filter(|D| !D.no_media) {
		let Letter = D.letter.to_ascii_uppercase().to_string();
		let On = S.index_drives.iter().any(|L| L.eq_ignore_ascii_case(&Letter)) || (S.index_drives.is_empty() && Auto.contains(&Letter));
		let (AutoAtClick, LetterAtClick) = (Auto.iter().cloned().collect::<Vec<String>>(), Letter.clone());
		Rows = Rows.child(
			h_flex()
				.min_h(px(40.))
				.pl(px(56.))
				.pr_4()
				.gap_3()
				.items_center()
				.child(Icon::new(if D.kind == fw_win::drives::DriveKind::Network { L::Network } else { L::HardDrive }).size(icon::SM).text_color(p.text_secondary))
				.child(div().flex_1().min_w_0().text_sm().text_ellipsis().overflow_hidden().whitespace_nowrap().child(crate::places::drive_name(&D)))
				.child(switch(
					ElementId::Name(SharedString::from(format!("idx-drive-{Letter}"))),
					p,
					On,
					move |_, Cx| {
						let (AutoAtClick, Letter) = (AutoAtClick.clone(), LetterAtClick.clone());
						settings::update(Cx, |S| {
							let mut List: Vec<String> = if S.index_drives.is_empty() { AutoAtClick } else { S.index_drives.clone() };
							if List.iter().any(|L| L.eq_ignore_ascii_case(&Letter)) {
								List.retain(|L| !L.eq_ignore_ascii_case(&Letter));
							} else {
								List.push(Letter);
								List.sort_by_key(|L| L.to_ascii_uppercase());
							}
							S.index_drives = List;
						});
					},
				)),
		);
	}
	if !Clouds.is_empty() {
		Rows = Rows
			.child(div().h(px(1.)).bg(p.divider))
			.child(
				h_flex()
					.min_h(px(36.))
					.pl(px(56.))
					.pr_4()
					.gap_2()
					.items_center()
					.child(Icon::new(L::Cloud).size(icon::SM).text_color(p.text_secondary))
					.child(
						v_flex()
							.flex_1()
							.min_w_0()
							.child(div().text_sm().child(t!("Bulut klasörleri")))
							.child(div().text_xs().text_color(p.text_secondary).child(t!("OneDrive ve benzeri bulut klasörleri buradan seçilir: seçilen klasörün kendi dizini tutulur, seçilmeyen disk taranırken atlanır."))),
					),
			);
		for r in Clouds {
			let path = r.path.to_string_lossy().trim_end_matches('\\').to_string();
			let On = S.index_clouds.iter().any(|c| c.eq_ignore_ascii_case(&path));
			let Picked = path.clone();
			Rows = Rows.child(
				h_flex()
					.min_h(px(40.))
					.pl(px(56.))
					.pr_4()
					.gap_3()
					.items_center()
					.child(Icon::new(L::Cloud).size(icon::SM).text_color(p.text_secondary))
					.child(div().flex_1().min_w_0().text_sm().text_ellipsis().overflow_hidden().whitespace_nowrap().child(if r.name.is_empty() { path.clone() } else { r.name }))
					.child(switch(
						ElementId::Name(SharedString::from(format!("idx-cloud-{path}"))),
						p,
						On,
						move |_, Cx| {
							let Picked = Picked.clone();
							settings::update(Cx, |S| {
								if S.index_clouds.iter().any(|c| c.eq_ignore_ascii_case(&Picked)) {
									S.index_clouds.retain(|c| !c.eq_ignore_ascii_case(&Picked));
								} else {
									S.index_clouds.push(Picked);
								}
							});
						},
					)),
			);
		}
	}
	shell(p)
		.child(card_body(p, L::Network, t!("Dizine alınacak sürücüler").into(), Some(t!("Ağ sürücüleri (SMB paylaşımları) buradan seçilirse dizine alınır: değişiklikler izlenir ve dizin arada bir yeniden taranır. Bulut klasörleri (OneDrive ve benzeri) de buradan seçilir. Hiçbir sürücü seçilmemişse yerel diskler otomatik dizine alınır.")).map(Into::into), None))
		.child(Rows)
		.into_any_element()

}

#[cfg(target_os = "linux")]
fn name_index_status() -> String {
	t!("Genel aramalar varsa KDE Baloo dizinini kullanır. Klasör içi aramalar dizine bağlı değildir.").to_string()
}

#[cfg(not(target_os = "linux"))]
fn name_index_status() -> String {

	let mut S = t!("Yerel sürücülerdeki dosya adları bir dizinde tutulur: alt klasörlerde arama milisaniyeler sürer. Dizin arka planda hazırlanır ve güncel tutulur.").to_string();
	let Entries: std::collections::HashMap<PathBuf, usize> = fw_win::indexer::entries_so_far().into_iter().collect();
	let Parts: Vec<String> = fw_win::indexer::status()
		.into_iter()
		.map(|(Root, state, Live, Mem)| {
			let r = Root.to_string_lossy().trim_end_matches('\\').to_string();
			match state {
				fw_win::indexer::State::Building => {
					let n = Entries.get(&Root).copied().unwrap_or(0);
					format!("{r} {} ({} {})", t!("hazırlanıyor…"), crate::bench_view::count(n as u64), t!("öğe"))
				}
				fw_win::indexer::State::Failed => format!("{r} {}", t!("dizinlenemedi")),
				fw_win::indexer::State::Ready => {
					t!("{root} {n} öğe, {mb} MB").replace("{root}", &r).replace("{n}", &crate::bench_view::count(Live as u64)).replace("{mb}", &(Mem >> 20).to_string())
				}
			}
		})
		.collect();
	if !Parts.is_empty() {
		S.push_str(" · ");
		S.push_str(&Parts.join(" · "));
	}
	S

}

fn index_names(p: &Palette, S: &Settings) -> Option<AnyElement> {

	let Names = fw_win::nameindex::optional_excluded_names();
	if Names.is_empty() {
		return None;
	}
	let mut Rows = v_flex().py_1().child(div().pl(px(56.)).pr_4().py_1().text_xs().text_color(p.text_secondary).child(t!(
		"Bu adlardaki klasörler her sürücüde dizinin dışında kalır. Birini kapatırsanız içindekiler de aramada bulunur; dizin büyür ve yeniden hazırlanır."
	)));
	for &Name in Names {
		let LeftOut = !S.index_let_in.iter().any(|n| n.eq_ignore_ascii_case(Name));
		Rows = Rows.child(
			h_flex()
				.min_h(px(40.))
				.pl(px(56.))
				.pr_4()
				.gap_3()
				.items_center()
				.child(Icon::new(L::FolderX).size(icon::SM).text_color(p.text_secondary))
				.child(div().flex_1().min_w_0().text_sm().child(if Name == "appdata" { "AppData" } else { Name }))
				.child(switch(ElementId::Name(SharedString::from(format!("idx-name-{Name}"))), p, LeftOut, move |_, Cx| {
					settings::update(Cx, |S| {
						if LeftOut {
							S.index_let_in.push(Name.to_string());
						} else {
							S.index_let_in.retain(|n| !n.eq_ignore_ascii_case(Name));
						}
					});
				})),
		);
	}
	Some(Rows.into_any_element())

}

fn index_exclusions(p: &Palette, S: &Settings) -> AnyElement {

	let Defaults = fw_win::nameindex::default_excluded_names().join(", ");
	let Desc = format!(
		"{} {Defaults}, Windows. {}",
		t!("Her zaman:"),
		t!("Bu klasörlerin içinde arama diskte yapılır. Bir klasörü sağ tıklayıp \"Aramada dizine alma\" ile de ekleyebilirsiniz.")
	);
	folder_list(
		p,
		("idx-excl-rm", "idx-excl-add"),
		t!("Dizine alınmayan klasörler"),
		Desc,
		t!("Dizine alınmayacak klasör"),
		&S.index_excluded,
		|S| &mut S.index_excluded,
		index_names(p, S),
	)

}

fn folder_list(
	p: &Palette,
	(RmId, AddId): (&'static str, &'static str),
	Title: &'static str,
	Desc: String,
	PickTitle: &'static str,
	Dirs: &[String],
	Of: fn(&mut Settings) -> &mut Vec<String>,
	More: Option<AnyElement>,
) -> AnyElement {

	let mut List = v_flex().py_1();
	for (I, Dir) in Dirs.iter().enumerate() {
		let D = Dir.clone();
		List = List.child(
			h_flex()
				.min_h(px(40.))
				.pl(px(56.))
				.pr_4()
				.gap_3()
				.items_center()
				.child(Icon::new(L::FolderX).size(icon::SM).text_color(p.text_secondary))
				.child(div().flex_1().min_w_0().text_sm().text_ellipsis().overflow_hidden().whitespace_nowrap().child(Dir.clone()))
				.child(
					div()
						.id((RmId, I))
						.p_1()
						.rounded(theme::RADIUS_SM)
						.hover(|St| St.bg(p.pressed))
						.child(Icon::new(L::X).size(icon::SM).text_color(p.text_secondary))
						.on_click(move |_, _, Cx| {
							let D = D.clone();
							settings::update(Cx, |S| Of(S).retain(|E| *E != D));
						}),
				),
		);
	}
	shell(p)
		.child(
			h_flex()
				.min_h(px(64.))
				.px(space::LG)
				.py(space::MD)
				.gap(space::LG)
				.items_center()
				.child(Icon::new(L::FolderX).size(icon::LG).text_color(p.text))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.child(div().text_sm().child(Title))
						.child(div().text_xs().text_color(p.text_secondary).child(Desc)),
				)
				.child(button(AddId, p, t!("Klasör ekle…"), move |_, Cx| {
					let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
					let Title = PickTitle.to_string();
					fw_win::sta::run(move |Owner| {
						let _ = Tx.send(fw_win::dialogs::pick(Owner, &Title, fw_win::dialogs::Pick::Folder));
					});
					Cx.spawn(async move |Cx| {
						let Ok(Some(Dir)) = Rx.await else { return };
						Cx.update(|Cx| {
							settings::update(Cx, |S| crate::folder_history::leave_out(Of(S), &Dir));
						});
					})
					.detach();
				})),
		)
		.when(!Dirs.is_empty(), |D| D.child(div().h(px(1.)).bg(p.divider)).child(List))
		.when_some(More, |D, More| D.child(div().h(px(1.)).bg(p.divider)).child(More))
		.into_any_element()

}

#[cfg(test)]
mod search_tests {
	use super::{COLLECT, COLLECT_AT, Found, matching};
	use crate::settings_nav::Sub;
	#[cfg(windows)]
	use crate::settings_nav::Cat;
	use crate::settings::Settings;
	use crate::theme::Palette;

	#[test]
	fn settings_are_found_by_every_word_of_the_query() {

		let f = |Title: &str, Desc: Option<&str>, sub: Sub| Found { title: Title.into(), desc: Desc.map(str::to_string), sub, expander: None, experimental: false };
		let All = vec![
			f("Arşivleri klasör gibi aç", Some("ZIP, 7z ve tar dosyaları"), Sub::FilesArchives),
			f("Önizleme paneli", None, Sub::FilesPreview),
			f("Önizleme paneli", None, Sub::FilesPreview),
			f("İlerleme çubuğu", None, Sub::AppearanceTheme),
		];
		let Titles = |q: &str| matching(All.clone(), q).into_iter().map(|f| f.title).collect::<Vec<_>>();
		assert_eq!(Titles("arşiv"), vec!["Arşivleri klasör gibi aç"]);
		assert_eq!(Titles("zip klasör"), vec!["Arşivleri klasör gibi aç"]);
		assert!(Titles("zip panel").is_empty());
		assert_eq!(Titles("ÖNİZLEME"), vec!["Önizleme paneli"]);
		assert_eq!(Titles("ilerleme"), vec!["İlerleme çubuğu"]);
		assert!(Titles("   ").is_empty());

	}

	#[test]
	fn settings_are_found_by_the_words_people_ask_with() {

		for (Title, _) in crate::settings_search::WORDS {
			assert!(crate::i18n_en::EN.iter().any(|(tr, _)| tr == Title), "no setting is called {Title:?} any more");
		}
		let f = |Title: &str| Found { title: Title.into(), desc: None, sub: Sub::AppearanceTheme, expander: None, experimental: false };
		let All = vec![f("Düz Dock (camsız)"), f("Simge büyütme"), f("Klasör boyutlarını hesapla"), f("Önizleme paneli")];
		let Titles = |q: &str| matching(All.clone(), q).into_iter().map(|f| f.title).collect::<Vec<_>>();
		assert_eq!(Titles("transparent"), vec!["Düz Dock (camsız)"]);
		assert_eq!(Titles("zoom"), vec!["Simge büyütme"]);
		assert_eq!(Titles("folder size"), vec!["Klasör boyutlarını hesapla"]);
		assert_eq!(Titles("şeffaf"), vec!["Düz Dock (camsız)"]);

	}

	#[test]
	fn a_setting_that_names_the_words_comes_before_those_its_page_names() {

		let f = |Title: &str| Found { title: Title.into(), desc: None, sub: Sub::DockLeft, expander: None, experimental: false };
		let All = vec![f("Başlat düğmesi"), f("Arama kutusu"), f("Hava durumu şehri")];
		let Titles = matching(All, "weather").into_iter().map(|f| f.title).collect::<Vec<_>>();
		assert_eq!(Titles.first().map(String::as_str), Some("Hava durumu şehri"), "{Titles:?}");
		assert_eq!(Titles.len(), 3, "the page's other settings are still found: {Titles:?}");

	}

	#[test]
	fn settings_are_found_by_the_name_of_their_page() {

		let f = |Title: &str, sub: Sub| Found { title: Title.into(), desc: None, sub, expander: None, experimental: false };
		let All = vec![f("İmleç hareket bulanıklığı", Sub::HyperMouse), f("Sallayınca imleci büyüt", Sub::HyperMouse), f("Akıcı kaydırma", Sub::Scrolling), f("Klavye kısayolları", Sub::Shortcuts)];
		let Titles = |q: &str| matching(All.clone(), q).into_iter().map(|f| f.title).collect::<Vec<_>>();
		assert_eq!(Titles("HyperMouse"), vec!["İmleç hareket bulanıklığı", "Sallayınca imleci büyüt"]);
		assert_eq!(Titles("hyper mouse"), vec!["İmleç hareket bulanıklığı", "Sallayınca imleci büyüt"]);
		assert!(Titles("sallayınca büyüyen").contains(&"İmleç hareket bulanıklığı".to_string()));
		assert_eq!(Titles("fare ve dokunmatik yüzey"), vec!["Akıcı kaydırma"]);
		assert!(Titles("mouse").contains(&"Akıcı kaydırma".to_string()));
		assert!(!Titles("HyperMouse").contains(&"Klavye kısayolları".to_string()));

	}

	#[test]
	fn the_move_to_a_folder_switch_is_off_by_default_and_found_by_its_name() {

		assert!(!Settings::default().menu.move_to);
		let Both: &[&str] = &["klasöre taşı", "move to a folder", "move"];
		for (Lang, Queries) in [(crate::i18n::Lang::Tr, Both), (crate::i18n::Lang::En, &Both[1..])] {
			crate::i18n::set(Lang);
			let Entry = Found { title: crate::t!("Klasöre taşı").into(), desc: None, sub: Sub::ContextMenu, expander: Some("ctx"), experimental: false };
			for &q in Queries {
				assert_eq!(matching(vec![Entry.clone()], q).len(), 1, "query {q:?} missed in {Lang:?}");
			}
		}
		crate::i18n::set(crate::i18n::Lang::Tr);

	}

	#[test]
	fn sidebar_rail_setting_is_searchable_by_rail_and_sidebar() {

		for Lang in [crate::i18n::Lang::Tr, crate::i18n::Lang::En] {
			crate::i18n::set(Lang);
			let Entry = Found {
				title: crate::t!("Dar kenar çubuğu (yalnızca simgeler)").into(),
				desc: Some(crate::t!("Açıkken kenar çubuğu dar bir simge şeridine dönüşür ve üstüne gelince açılır. Kenarını sürükleyerek de değiştirebilirsiniz.").into()),
				sub: Sub::AppearanceSidebar,
				expander: None,
				experimental: false,
			};
			for q in ["rail", "sidebar", "icon rail"] {
				assert_eq!(matching(vec![Entry.clone()], q).len(), 1, "query {q:?} missed in {Lang:?}");
			}
		}
		crate::i18n::set(crate::i18n::Lang::Tr);

	}

	fn noted_on_the_dock_page(S: &Settings, p: &Palette) -> Vec<Found> {

		COLLECT.with(|c| *c.borrow_mut() = Some(Vec::new()));
		COLLECT_AT.with(|A| A.set((Sub::DockGeneral, None)));
		let _ = crate::dock_page::page(p, S, None, None, None);
		COLLECT.with(|c| c.borrow_mut().take()).unwrap_or_default()

	}

	#[test]
	fn the_weather_from_position_card_stands_directly_after_the_weather_city_row() {
		crate::dock_page::while_turkish(|| {
			let p = Palette::light();
			let S = Settings { dock_enabled: true, ..Default::default() };
			let Titles: Vec<String> = noted_on_the_dock_page(&S, &p).into_iter().map(|F| F.title).collect();
			let City = Titles.iter().position(|t| t == "Hava durumu şehri").expect("the city row");
			assert_eq!(Titles.get(City + 1).map(String::as_str), Some("Konumumu kullan"), "{Titles:?}");
			assert!(City + 2 < Titles.len(), "the page goes on after the card: {Titles:?}");
			assert_eq!(Titles.iter().filter(|t| *t == "Konumumu kullan").count(), 1);
		});
	}

	#[test]
	fn the_shortcut_editor_commands_are_found_by_their_name_and_keys() {

		crate::i18n::set(crate::i18n::Lang::Tr);
		COLLECT.with(|c| *c.borrow_mut() = Some(Vec::new()));
		COLLECT_AT.with(|A| A.set((Sub::Shortcuts, None)));
		let mut Filter = super::ShortcutFilter { query: "no such command".into(), ..Default::default() };
		let Entries = crate::command_palette::shortcut_entries();
		let Count = Entries.len();
		let _ = super::shortcut_grid(&Palette::light(), Entries, None, &|_: &str| None, &mut Filter);
		let All = COLLECT.with(|c| c.borrow_mut().take()).unwrap_or_default();
		let Titles = |q: &str| matching(All.clone(), q).into_iter().map(|F| F.title).collect::<Vec<_>>();
		assert!(Titles("kopyala").iter().any(|t| t == "Kopyala"), "a command by its name: {:?}", Titles("kopyala"));
		assert!(Titles("ctrl+c").iter().any(|t| t == "Kopyala"), "a command by its keys: {:?}", Titles("ctrl+c"));
		assert!(All.iter().all(|F| F.sub == Sub::Shortcuts), "every row is on the keyboard page");
		assert_eq!(All.len(), Count);

	}

	#[test]
	fn the_shortcut_filter_finds_a_command_by_its_name_and_its_keys() {

		let M = |Query: &str, Name: &str, keys: &str| super::shortcut_matches(Query, Name, crate::i18n::english_of(Name).unwrap_or(""), keys);
		crate::dock_page::while_turkish(|| {
			assert!(M("", "Yapıştır", "Ctrl+V"), "an empty box shows everything");
			assert!(M("yapış", "Yapıştır", "Ctrl+V"));
			assert!(M("YAPIŞTIR", "Yapıştır", "Ctrl+V"));
			assert!(M("paste", "Yapıştır", "Ctrl+V"), "the English name");
			assert!(M("ctrl+v", "Yapıştır", "Ctrl+V"));
			assert!(!M("ctrl+v", "Seçili klasöre yapıştır", "Ctrl+Shift+V"), "keys as they are written, not each on its own");
			assert!(M("ctrl+shift", "Seçili klasöre yapıştır", "Ctrl+Shift+V"));
			assert!(M("f5", "Yenile", "F5") && M("f5", "Diğer panele kopyala", "Shift+F5"));
			assert!(M("paste shift", "Seçili klasöre yapıştır", "Ctrl+Shift+V"));
			assert!(!M("paste shift", "Yapıştır", "Ctrl+V"));
			assert!(M("alt+left", "Geri", "Alt+←") && M("delete", "Geri dönüşüm kutusuna taşı", "Del"));
			assert!(!M("paste", "Ayarlar", "Ctrl+,"));
		});

	}

	fn filtered(Filter: &mut super::ShortcutFilter, Query: &str, Custom: &dyn Fn(&str) -> Option<String>) -> Vec<String> {

		Filter.set_query(Query);
		crate::command_palette::shortcut_entries()
			.into_iter()
			.filter(|(Label, keys, action)| {
				let keys = Custom(action).map(|K| crate::keymap_editor::pretty(&K)).unwrap_or_else(|| keys.to_string());
				Filter.shows(action, crate::i18n::t(Label), &keys)
			})
			.map(|(_, _, action)| action)
			.collect()

	}

	#[test]
	fn the_shortcut_filter_knows_the_english_name_of_a_text_two_share() {

		crate::i18n::set(crate::i18n::Lang::from_code("de-DE"));
		let shown = |q: &str| filtered(&mut super::ShortcutFilter::default(), q, &|_: &str| None);
		let (Refresh, Back, German) = (shown("refresh"), shown("back"), shown("aktualisieren"));
		crate::i18n::set(crate::i18n::Lang::Tr);
		assert!(Refresh.contains(&"Refresh".to_string()), "{Refresh:?}");
		assert!(Back.contains(&"GoBack".to_string()), "{Back:?}");
		assert!(German.contains(&"Refresh".to_string()), "{German:?}");
		for (_, _, action) in crate::command_palette::shortcut_entries() {
			assert!(!crate::command_palette::english_name(&action).is_empty(), "{action} has no English name");
		}

	}

	#[test]
	fn the_shortcut_filter_goes_by_the_users_own_keys() {
		crate::dock_page::while_turkish(|| {
			let mut F = super::ShortcutFilter::default();
			let none = |_: &str| None;
			assert_eq!(filtered(&mut F, "", &none).len(), crate::command_palette::shortcut_entries().len());
			assert!(filtered(&mut F, "no such command", &none).is_empty());
			assert_eq!(filtered(&mut F, "f5", &none), ["Refresh", "CopyToOtherPane"]);
			let Own = |A: &str| match A {
				"Refresh" => Some("f9".to_string()),
				"Properties" => Some(crate::keymap_editor::cleared_key(A)),
				_ => None,
			};
			let mut F = super::ShortcutFilter::default();
			assert_eq!(filtered(&mut F, "f9", &Own), ["Refresh"]);
			assert_eq!(filtered(&mut F, "f5", &Own), ["CopyToOtherPane"]);
			assert!(!filtered(&mut F, "alt+enter", &Own).contains(&"Properties".to_string()));
		});
	}

	#[test]
	fn a_command_stays_in_the_filtered_list_when_its_keys_change() {
		crate::dock_page::while_turkish(|| {
			let mut F = super::ShortcutFilter::default();
			assert_eq!(filtered(&mut F, "f5", &|_: &str| None), ["Refresh", "CopyToOtherPane"]);
			let Recorded = |A: &str| (A == "Refresh").then(|| "f9".to_string());
			assert_eq!(filtered(&mut F, "f5", &Recorded), ["Refresh", "CopyToOtherPane"]);
			filtered(&mut F, "f", &Recorded);
			assert_eq!(filtered(&mut F, "f5", &Recorded), ["CopyToOtherPane"]);
		});
	}

	#[cfg(windows)]
	#[test]
	fn the_dock_page_follows_the_look_page_and_the_search_finds_every_dock_setting_on_it() {
		crate::dock_page::while_turkish(|| {
			assert_eq!(crate::settings_nav::cat_of(Sub::DockGeneral), Cat::Shell, "the Dock is in Dock and shell");
			for p in [Palette::light(), Palette::dark()] {
				for DockEnabled in [false, true] {
					let S = Settings { dock_enabled: DockEnabled, ..Default::default() };
					let Noted = noted_on_the_dock_page(&S, &p);
					let Entries: Vec<_> = crate::dock_page::entries().into_iter().filter(|E| !matches!(E.section, crate::dock_page::Section::HyperTask | crate::dock_page::Section::Keys)).collect();
					let Extra = crate::dock::weather_card::cards(&p, &S).len() + 3;
					assert_eq!(Noted.len(), Entries.len() + Extra, "one card per entry, none dropped and none twice");
					assert_eq!(Noted.last().map(|f| f.title.as_str()), Some("Ağ, ses, pil ve dil simgeleri"), "the buttons' card closes the page");
					for E in &Entries {
						let Hits = matching(Noted.clone(), E.title);
						assert!(Hits.iter().any(|f| f.title == E.title && f.sub == E.section.sub()), "{} is not found by its title on its island's page", E.field);
						if let Some(D) = E.desc {
							let Word = D.split_whitespace().find(|w| w.chars().count() > 6 && *w != "foldwick").unwrap_or(D);
							assert!(matching(Noted.clone(), Word).iter().any(|f| f.title == E.title), "{} is not found by `{Word}`", E.field);
						}
					}
					assert!(Noted.iter().all(|f| matches!(f.sub, Sub::DockGeneral | Sub::DockLook | Sub::AppearanceGlass | Sub::DockLeft | Sub::DockMiddle | Sub::DockAltTab | Sub::DockRight)));
				}
			}
		});
	}
}

#[cfg(test)]
mod desktop_page_tests {
	use super::{PAGES, Page, experimental, page_title};
	#[cfg(windows)]
	use {
		super::{COLLECT, COLLECT_AT, Found, matching},
		crate::settings_nav::{Cat, Sub},
		crate::settings::Settings,
		crate::theme::Palette,
	};

	#[cfg(windows)]
	fn noted_on_the_desktop_page(S: &Settings, p: &Palette) -> Vec<Found> {

		COLLECT.with(|c| *c.borrow_mut() = Some(Vec::new()));
		COLLECT_AT.with(|A| A.set((Sub::Desktop, None)));
		let _ = crate::desktop_page::page(p, S);
		COLLECT.with(|c| c.borrow_mut().take()).unwrap_or_default()

	}

	#[cfg(windows)]
	#[test]
	fn the_desktop_page_follows_the_dock_page_and_the_search_finds_every_desktop_setting_on_it() {
		crate::dock_page::while_turkish(|| {
			assert_eq!(crate::settings_nav::cat_of(Sub::Desktop), Cat::Shell, "the desktop is in Dock and shell, beside the Dock");
			for p in [Palette::light(), Palette::dark()] {
				for DockEnabled in [false, true] {
					let S = Settings { dock_enabled: DockEnabled, ..Default::default() };
					let Noted = noted_on_the_desktop_page(&S, &p);
					let Entries = crate::desktop_page::entries();
					assert_eq!(Noted.len(), Entries.len(), "one card per entry, none dropped and none twice");
					for E in &Entries {
						let Hits = matching(Noted.clone(), E.title);
						assert!(Hits.iter().any(|f| f.title == E.title && f.sub == Sub::Desktop), "{} is not found by its title", E.field);
					}
				}
			}
		});
	}

	#[test]
	fn the_experimental_pages_are_marked_and_the_mark_is_not_part_of_their_names() {
		crate::dock_page::while_turkish(|| {
			let Exp: Vec<Page> = PAGES.iter().map(|X| X.0).filter(|p| experimental(*p)).collect();
			assert_eq!(Exp, [Page::Ferry], "exactly these (the Dock and the desktop are no longer experimental)");
			for (page, _, Name) in PAGES {
				let Title = page_title(page, Name);
				if experimental(page) {
					assert!(Title.starts_with(Name) && Title.ends_with("(deneysel)"), "{Title}");
					assert!(!Name.contains("eney"), "the name in the list stays plain so the search and the translation find it: {Name}");
				} else {
					assert_eq!(Title, Name, "a page that is not experimental is not marked");
				}
			}
			let En: std::collections::HashSet<&str> = crate::i18n_en::EN.iter().map(|(K, _)| *K).collect();
			assert!(En.contains("Deneysel") && En.contains("deneysel"));
			assert!(En.contains("Masaüstü"));
		});
	}

	fn fn_body<'a>(Src: &'a str, Signature: &str) -> &'a str {

		let Start = Src.find(Signature).unwrap_or_else(|| panic!("{Signature} is not in the file any more"));
		let Open = Start + Src[Start..].find('{').expect("a body");
		let (mut Depth, mut InStr, mut Esc) = (0usize, false, false);
		for (I, c) in Src[Open..].char_indices() {
			if InStr {
				match (Esc, c) {
					(true, _) => Esc = false,
					(false, '\\') => Esc = true,
					(false, '"') => InStr = false,
					_ => {}
				}
				continue;
			}
			match c {
				'"' => InStr = true,
				'{' => Depth += 1,
				'}' => {
					Depth -= 1;
					if Depth == 0 {
						return &Src[Open..Open + I + 1];
					}
				}
				_ => {}
			}
		}
		panic!("{Signature} has no closing brace");

	}

	#[test]
	fn the_body_finder_stops_at_the_functions_own_closing_brace() {

		let Src = "fn a() { let s = \"}{\"; if x { y } }
fn b() { z }";
		assert_eq!(fn_body(Src, "fn a("), "{ let s = \"}{\"; if x { y } }");
		assert_eq!(fn_body(Src, "fn b("), "{ z }");

	}

	#[test]
	fn nothing_of_the_dock_or_the_desktop_is_on_the_developer_or_advanced_page() {

		let Src = include_str!("settings_view.rs");
		let dev = fn_body(Src, "fn dev(p: &Palette");
		let Adv = fn_body(Src, "fn advanced(p: &Palette");
		assert!(dev.len() > 300 && Adv.len() > 300, "{} {}", dev.len(), Adv.len());
		for (Name, Body) in [("dev", dev), ("advanced", Adv)] {
			for Needle in [".dock_", ".shell_desktop", ".shell_win", ".shell_own", ".shell_tray", ".shell_hide", ".desktop_"] {
				assert!(!Body.contains(Needle), "{Name} page still touches {Needle}");
			}
		}

	}
}

#[cfg(test)]
mod hyperglass_tests {
	use super::{Hg, SLIDER_W, THUMB, slider_key, slider_value_at};
	use crate::settings::Settings;

	#[test]
	fn only_a_drives_root_has_a_drive_letter() {

		use std::path::Path;
		assert_eq!(super::drive_letter(Path::new(r"V:\")), Some('V'));
		assert_eq!(super::drive_letter(Path::new("c:")), Some('C'));
		assert_eq!(super::drive_letter(Path::new("D:/")), Some('D'));
		for Other in [r"C:\Users", r"\\server\share", "", "C", r"1:\", r"C:\\"] {
			assert_eq!(super::drive_letter(Path::new(Other)), None, "{Other:?}");
		}

	}

	#[test]
	fn hiding_and_showing_a_drive_keeps_the_letters_once_and_in_order() {

		let mut S = crate::settings::Settings::default();
		super::set_drive_hidden(&mut S, 'v', true);
		super::set_drive_hidden(&mut S, 'D', true);
		super::set_drive_hidden(&mut S, 'V', true);
		assert_eq!(S.hidden_drives, ["D", "V"]);
		super::set_drive_hidden(&mut S, 'd', false);
		assert_eq!(S.hidden_drives, ["V"]);
		super::set_drive_hidden(&mut S, 'Z', false);
		super::set_drive_hidden(&mut S, '1', true);
		assert_eq!(S.hidden_drives, ["V"], "a drive that was not hidden, and what is no drive, change nothing");
		S.hidden_drives = vec!["v:".into(), "x".into(), "V".into(), "?".into()];
		super::set_drive_hidden(&mut S, 'A', true);
		assert_eq!(S.hidden_drives, ["A", "V", "X"]);

	}

	#[test]
	fn a_colour_of_the_users_own_is_kept_as_rrggbb_or_refused_with_words() {

		assert_eq!(super::accent_answer("f7630c"), Ok("#F7630C".to_string()));
		assert_eq!(super::accent_answer(" #abc "), Ok("#AABBCC".to_string()));
		assert!(super::accent_answer("turuncu").is_err());
		assert!(super::accent_answer("").is_err());
		let Unique: std::collections::HashSet<u32> = super::ACCENT_CHOICES.into_iter().collect();
		assert_eq!(Unique.len(), super::ACCENT_CHOICES.len());
		assert!(super::ACCENT_CHOICES.iter().all(|c| *c <= 0xFF_FFFF));

	}

	#[test]
	fn a_tag_colour_that_is_not_a_ready_one_is_the_users_own() {

		assert!(crate::tags::COLORS.iter().all(|(_, c)| !crate::tags::own_tag_color(*c)));
		assert!(crate::tags::own_tag_color(0xF7630C));

	}

	#[test]
	fn the_search_box_stays_at_the_top_of_the_list_on_every_page() {

		use crate::settings_nav::Sub;
		for sub in [Some(Sub::Overview), Some(Sub::DockGeneral), Some(Sub::Shortcuts), None] {
			assert_eq!(super::search_box_places(false, sub), (true, false), "{sub:?}");
		}
		assert_eq!(super::search_box_places(true, Some(Sub::Overview)), (false, true), "the strip has no room: the Overview draws it");
		assert_eq!(super::search_box_places(true, Some(Sub::DockGeneral)), (false, false));

	}

	#[test]
	fn a_narrow_pane_gets_the_strip_of_icons_and_a_readable_column() {

		assert!(!super::nav_is_strip(0.0), "a pane that was not measured yet gets the full list");
		assert!(super::nav_is_strip(480.0), "the narrowest window with the app's sidebar open");
		assert!(super::nav_is_strip(super::NAV_STRIP_BELOW - 1.0));
		assert!(!super::nav_is_strip(super::NAV_STRIP_BELOW));
		assert!(!super::nav_is_strip(1200.0));
		let Column = 480.0 - super::NAV_STRIP_W - 48.0;
		assert!(Column - 32.0 >= 320.0, "{Column}");
		assert!(Column - 32.0 >= super::WORDS_MIN + 34.0);
		assert!(super::NAV_STRIP_BELOW - super::NAV_W - 48.0 >= Column - 16.0);

	}

	#[test]
	fn the_thumbs_travel_maps_to_0_through_100() {

		for Thumb in [THUMB, crate::liquid::SL_REST_W] {
			let At = |X: f32| slider_value_at(X, 100.0, SLIDER_W, Thumb);
			assert_eq!(At(100.0), 0, "left of the track");
			assert_eq!(At(100.0 + Thumb / 2.0), 0);
			assert_eq!(At(100.0 + SLIDER_W - Thumb / 2.0), 100);
			assert_eq!(At(100.0 + SLIDER_W + 500.0), 100, "far right of the track, as a drag goes on past the end");
			assert_eq!(At(-300.0), 0);
			let Mid = At(100.0 + SLIDER_W / 2.0);
			assert_eq!(Mid, 50, "the middle of the track is the middle of the range");
			for v in [0u8, 1, 37, 52, 99, 100] {
				let Centre = 100.0 + f32::from(v) / 100.0 * (SLIDER_W - Thumb) + Thumb / 2.0;
				assert_eq!(At(Centre), v);
			}
		}
		for v in 0..=100u8 {
			let Centre = 100.0 + crate::liquid::slider_centre(SLIDER_W, f32::from(v) / 100.0);
			assert_eq!(slider_value_at(Centre, 100.0, SLIDER_W, crate::liquid::SL_REST_W), v);
		}
		assert_eq!(slider_value_at(5.0, 0.0, 0.0, THUMB), 0);

	}

	#[test]
	fn keys_move_a_slider_by_one_ten_or_to_an_end() {

		assert_eq!(slider_key(50, "right", false), Some(51));
		assert_eq!(slider_key(50, "up", false), Some(51));
		assert_eq!(slider_key(50, "left", false), Some(49));
		assert_eq!(slider_key(50, "down", false), Some(49));
		assert_eq!(slider_key(50, "right", true), Some(60));
		assert_eq!(slider_key(50, "left", true), Some(40));
		assert_eq!(slider_key(50, "pageup", false), Some(60));
		assert_eq!(slider_key(50, "pagedown", false), Some(40));
		assert_eq!(slider_key(50, "home", false), Some(0));
		assert_eq!(slider_key(50, "end", false), Some(100));
		assert_eq!(slider_key(0, "left", false), Some(0));
		assert_eq!(slider_key(3, "left", true), Some(0));
		assert_eq!(slider_key(100, "right", false), Some(100));
		assert_eq!(slider_key(95, "pageup", false), Some(100));
		assert_eq!(slider_key(200, "left", false), Some(99));
		assert_eq!(slider_key(50, "a", false), None);
		assert_eq!(slider_key(50, "enter", false), None);
		assert_eq!(slider_key(50, "tab", false), None);

	}

	#[test]
	fn each_slider_reads_and_writes_its_own_setting() {

		let mut S = Settings::default();
		for (I, Which) in Hg::ALL.into_iter().enumerate() {
			Which.set(&mut S, 10 + I as u8);
		}
		assert_eq!([S.hg_frost, S.hg_tint, S.hg_refraction, S.hg_saturation, S.hg_surface], [10, 11, 12, 13, 14]);
		for (I, Which) in Hg::ALL.into_iter().enumerate() {
			assert_eq!(Which.get(&S), 10 + I as u8);
			assert_eq!(Which as usize, I, "the slider id is the position on the card");
		}
		Hg::Frost.set(&mut S, 250);
		assert_eq!(S.hg_frost, 100);
		S.hg_tint = 180;
		assert_eq!(Hg::Tint.get(&S), 100);

	}

	#[test]
	fn every_label_and_description_is_there() {
		for Which in Hg::ALL {
			assert!(!Which.title().is_empty() && !Which.desc().is_empty());
		}
	}
}

#[cfg(test)]
mod font_tests {
	use super::sort_font_names;

	#[test]
	fn the_recommendation_keeps_its_family_name_and_the_default_stays_available() {

		let Choices = |Names: &[&str]| super::interface_fonts(Names.iter().map(|S| S.to_string()).collect()).collect::<Vec<_>>();
		assert_eq!(Choices(&["Inal Sans", "Arial"]), ["Inal Sans", "", "Arial"]);
		assert_eq!(Choices(&["Arial"]), ["", "Arial"]);
		assert_eq!(Choices(&[]), [""]);

	}

	#[test]
	fn the_built_in_font_heads_the_font_list() {

		let Names = |v: &[&str]| v.iter().map(|S| S.to_string()).collect::<Vec<_>>();
		assert_eq!(super::built_in_first(Names(&["Arial", "Inal Sans", "Segoe UI"])), Names(&["Inal Sans", "Arial", "Segoe UI"]));
		assert_eq!(super::built_in_first(Names(&["Arial", "Segoe UI"])), Names(&["Arial", "Segoe UI"]), "a list without it is left alone");

	}

	#[test]
	fn font_names_are_filtered_deduped_and_alphabetical() {

		let Names = vec![
			"Tahoma".into(),
			".SystemUIFont".into(),
			"@Yu Gothic".into(),
			"   ".into(),
			"".into(),
			"arial".into(),
			"Arial".into(),
			"Arial".into(),
			"BIZ UDGothic".into(),
			"游ゴシック".into(),
			"Consolas".into(),
			" @Vertical".into(),
		];
		assert_eq!(
			sort_font_names(Names),
			vec!["Arial", "arial", "BIZ UDGothic", "Consolas", "Tahoma", "游ゴシック"]
		);

	}
}

#[cfg(test)]
mod desc_cut_tests {
	use super::desc_cut;

	fn shown(Text: &str) -> Option<usize> {
		desc_cut(Text).map(|Bytes| {
			assert!(Text.is_char_boundary(Bytes), "cut inside a character");
			Text[..Bytes].chars().count()
		})
	}

	#[test]
	fn a_long_description_is_cut_at_a_sentence_and_a_short_one_is_kept() {

		assert_eq!(shown(&"x".repeat(160)), None);
		assert_eq!(shown(&"x".repeat(199)), None);
		let Sentence = format!("{}. {}", "a".repeat(129), "b".repeat(169));
		assert_eq!(Sentence.chars().count(), 300);
		assert_eq!(shown(&Sentence), Some(130));
		let Words = "abcd ".repeat(60);
		assert_eq!(shown(&Words), Some(159));
		let Turkish = "ğüşıöç ".repeat(45);
		let n = shown(&Turkish).expect("315 characters are cut");
		assert!((120..=160).contains(&n), "{n}");

	}

	#[test]
	fn a_cut_after_a_full_stop_gets_no_ellipsis_and_one_inside_a_sentence_does() {

		assert_eq!(super::desc_short("One sentence. Two", 13), "One sentence.");
		assert_eq!(super::desc_short("one two three", 7), "one two…");

	}
}

#[cfg(test)]
mod placement_tests {
	fn sub_in_source(Func: &str, Title: &str) -> Option<String> {

		let Src = include_str!("settings_view.rs");
		let Start = Src.find(&format!("\nfn {Func}(")).unwrap_or_else(|| panic!("fn {Func} is not in the file"));
		let End = Src[Start + 1..].find("\nfn ").map_or(Src.len(), |E| Start + 1 + E);
		let Body = &Src[Start..End];
		let At = Body.find(&format!("t!(\"{Title}\")")).unwrap_or_else(|| panic!("{Title} is not in fn {Func}"));
		let Before = &Body[..At];
		let Mark = Before.rfind("part_at(")?;
		let sub = &Before[Mark..];
		let S = sub.find("Sub::")? + 5;
		Some(sub[S..].chars().take_while(|c| c.is_alphanumeric()).collect())

	}

	#[test]
	fn a_picked_result_shows_its_page_until_the_query_changes() {

		use super::shows_page;
		assert!(shows_page("", None), "no search: the page");
		assert!(!shows_page("arşiv", None), "a search: the results");
		assert!(shows_page("arşiv", Some("arşiv")), "a result picked for this query: its page");
		assert!(!shows_page("arşivler", Some("arşiv")), "the query changed since: the results again");

	}

	#[test]
	fn only_one_page_gives_diagnostics_its_rows() {

		let From: Vec<_> = super::PAGES.iter().map(|X| X.0).filter(|&Pg| super::sources_of(Pg).contains(&crate::settings_nav::Sub::Diagnostics)).collect();
		assert!(From == [super::Page::Advanced]);

	}

	#[test]
	fn every_id_opens_its_rows_page_with_its_title() {

		use crate::settings_nav::{Place, Sub};
		let Dock = crate::dock_page::entries();
		let Desktop = crate::desktop_page::entries();
		let mut Resolved = 0;
		for place in crate::settings_spec::PLACEMENT {
			let Some(page) = place.page else { continue };
			let Some((sub, Title)) = super::row_of_id(place.field) else { continue };
			Resolved += 1;
			for Addr in [page.address().to_string(), page.address().to_uppercase()] {
				let (Opened, Mark) = super::link_place(&format!("{Addr}#{}", place.field));
				assert_eq!(Opened, Some(Place::sub(sub)), "{Addr}#{}", place.field);
				assert!(Mark.is_some() && Mark == Title, "{Addr}#{}: no title to mark", place.field);
			}
			let Drawn = Dock.iter().any(|E| E.field == place.field && E.section.sub() == sub)
				|| Desktop.iter().any(|E| E.field == place.field && sub == Sub::Desktop)
				|| crate::settings_reset::fields_on(sub).contains(&place.field);
			assert!(Drawn, "{} resolves to {sub:?}, which does not draw it", place.field);
		}
		for F in crate::settings_spec::LABELS.iter().map(|L| L.0).chain(Dock.iter().map(|E| E.field)).chain(Desktop.iter().map(|E| E.field)) {
			assert!(super::row_of_id(F).is_some(), "{F} has a row but its id does not resolve");
		}
		assert!(Resolved > 250, "only {Resolved} ids resolve");
		assert_eq!(super::link_place("Dock/Dock#dock_autohide").0, Some(Place::sub(Sub::DockGeneral)));
		assert_eq!(super::link_place("dock/dock#no_such_setting"), (Some(Place::sub(Sub::DockGeneral)), None));
		assert_eq!(super::link_place("dock/dock#Dock_Autohide"), (Some(Place::sub(Sub::DockGeneral)), None), "ids are kept as typed");
		assert_eq!(super::link_place("system/diagnostics#action:speed_test"), (Some(Place::sub(Sub::Diagnostics)), None));
		assert_eq!(super::link_place("#dock_autohide").0, Some(Place::sub(Sub::DockGeneral)));
		assert_eq!(super::link_place(""), (None, None));

	}

	#[test]
	fn back_goes_to_the_results_then_out_of_them_and_otherwise_to_the_page_before() {

		use super::{BackStep, back_step};
		assert_eq!(back_step("kopya", Some("kopya"), true), BackStep::Results);
		assert_eq!(back_step("kopya", None, true), BackStep::Leave, "the results are on screen");
		assert_eq!(back_step("", None, true), BackStep::Before);
		assert_eq!(back_step("", None, false), BackStep::Leave);
		assert_eq!(super::result_for_now("", Some("kopya")), None);
		assert_eq!(super::result_for_now("kopya", Some("kopya")).as_deref(), Some("kopya"));

	}

	#[test]
	fn back_remembers_the_pages_in_order_and_where_they_were() {

		use crate::settings_nav::{Place, Sub};
		use gpui::px;
		let mut Trail = Vec::new();
		for I in 0..100 {
			super::remember(&mut Trail, (Place::sub(if I % 2 == 0 { Sub::About } else { Sub::FilesCopy }), px(-(I as f32))));
		}
		assert_eq!(Trail.len(), 64);
		assert_eq!(Trail.pop(), Some((Place::sub(Sub::FilesCopy), px(-99.))));
		assert_eq!(Trail.first(), Some(&(Place::sub(Sub::About), px(-36.))));

	}

	#[test]
	fn enter_and_a_click_in_the_search_box_show_the_results_again() {

		use fw_ui::input::InputEvent;
		assert!(super::shows_results_again(&InputEvent::PressEnter { secondary: false, shift: false }));
		assert!(super::shows_results_again(&InputEvent::Focus));
		assert!(!super::shows_results_again(&InputEvent::Change));
		assert!(!super::shows_results_again(&InputEvent::Blur));

	}

	fn marked_subs(Src: &str, Func: &str) -> Vec<String> {

		let Start = Src.find(&format!("fn {Func}(")).unwrap_or_else(|| panic!("fn {Func}"));
		let End = Src[Start..].find("\n}").map_or(Src.len(), |E| Start + E);
		let Body = &Src[Start..End];
		let mut Out = Vec::new();
		for Mark in ["part_at(", "note_as("] {
			for (I, _) in Body.match_indices(Mark) {
				let Rest = &Body[I..];
				let Line = &Rest[..Rest.find('\n').unwrap_or(Rest.len())];
				if let Some(At) = Line.find("Sub::") {
					Out.push(Line[At + 5..].chars().take_while(|c| c.is_alphanumeric()).collect());
				}
			}
		}
		Out

	}

	#[test]
	fn every_marked_row_is_drawn_and_no_sub_page_is_empty() {

		use super::{PAGES, Page, sources_of};
		use crate::settings_nav::SUBS;
		let View = include_str!("settings_view.rs");
		let Dock = include_str!("dock_page.rs");
		let Name = |sub: crate::settings_nav::Sub| format!("{sub:?}");
		for (Func, Src, page) in [
			("general", View, Page::General),
			("files", View, Page::Files),
			("advanced", View, Page::Advanced),
			("look", View, Page::Look),
			("build_page", View, Page::Advanced),
		] {
			let Fed: Vec<String> = sources_of(page).into_iter().map(Name).collect();
			for sub in marked_subs(Src, Func) {
				assert!(Fed.contains(&sub), "fn {Func} marks rows for {sub}, which {page:?} does not give rows to: they would never show");
			}
		}
		#[cfg(windows)]
		for Sec in crate::dock_page::Section::ALL.into_iter().filter(|S| !matches!(S, crate::dock_page::Section::HyperTask | crate::dock_page::Section::Keys)) {
			assert!(sources_of(Page::Dock).contains(&Sec.sub()), "{Sec:?}");
		}
		assert!(include_str!("addons_page.rs").contains("crate::dock_page::rows_of(P, Cx.global::<crate::settings::Settings>(), crate::dock_page::Section::HyperTask)"));
		let _ = Dock;
		let Fed: std::collections::HashSet<_> = PAGES.iter().flat_map(|X| sources_of(X.0)).collect();
		for Info in SUBS.iter().filter(|I| I.sub != crate::settings_nav::Sub::Overview) {
			assert!(Fed.contains(&Info.sub), "{:?} gets rows from no page: an empty page in the list", Info.sub);
		}

	}

	#[test]
	fn a_heading_that_repeats_its_sub_page_name_is_not_drawn_and_one_that_says_more_is() {

		use super::heading_repeats;
		assert!(heading_repeats("Sağ tık menüsü", "Sağ tık menüsü"));
		assert!(heading_repeats("Ana sayfa", "Ana Sayfa"), "case does not matter");
		assert!(heading_repeats("SOL ADA", "Dock: sol ada"), "a part of the name");
		assert!(heading_repeats("Davranışlar", "Davranış"), "the name is a part of it");
		assert!(heading_repeats("Tema", "Tema ve renkler"));
		assert!(!heading_repeats("Sürücüler", "Kenar çubuğu"));
		assert!(!heading_repeats("Deneysel", "Windows ile bütünleşme"));
		assert!(!heading_repeats("Yazı", "Tema ve renkler"));

	}

	#[test]
	fn every_heading_of_the_appearance_page_lands_on_its_sub_page() {

		use super::AppearanceGroup as G;
		use crate::settings_nav::Sub;
		let Want = [
			(G::Theme, Sub::AppearanceTheme),
			(G::Glass, Sub::AppearanceGlass),
			(G::Text, Sub::AppearanceText),
			(G::Window, Sub::AppearanceWindow),
			(G::WinIcons, Sub::AppearanceWindow),
			(G::Tabs, Sub::Tabs),
			(G::Toolbar, Sub::AppearanceBars),
			(G::Sidebar, Sub::AppearanceSidebar),
			(G::Files, Sub::FilesView),
			(G::Preview, Sub::FilesPreview),
			(G::Home, Sub::AppearanceHome),
		];
		assert_eq!(Want.len(), G::ALL.len());
		for (G, sub) in Want {
			assert_eq!(G.sub(), sub);
			assert!(super::sources_of(super::Page::Appearance).contains(&sub), "{sub:?} is not fed by the Appearance page");
		}

	}

	#[test]
	fn the_settings_people_looked_for_elsewhere_are_on_the_sub_page_they_belong_to() {

		let On = |Func: &str, Title: &str| sub_in_source(Func, Title);
		assert_eq!(On("actions", "Win+V ile foldwick pano geçmişini aç").as_deref(), Some("ShortcutsGlobal"));
		assert_eq!(On("actions", "Win+. ile foldwick emoji panelini aç").as_deref(), Some("ShortcutsGlobal"));
		assert_eq!(On("actions", "Backspace ile üst klasöre git"), None, "a key of the file list stays on Shortcuts in foldwick");
		assert_eq!(On("general", "Tüm komutları göster").as_deref(), Some("ContextMenu"));
		assert_eq!(On("general", "Benzer komutlar satırın yanında düğme olarak").as_deref(), Some("ContextMenu"));
		assert_eq!(On("general", "Sekmelerde kapatma düğmesi").as_deref(), Some("Tabs"));
		assert_eq!(On("general", "Dil"), None, "the language stays on the page's own sub-page");
		assert_eq!(On("files", "Arşivleri klasör gibi aç").as_deref(), Some("FilesArchives"));
		assert_eq!(On("files", "foldwick'in ad dizini (hızlı)").as_deref(), Some("FileSearch"));
		assert_eq!(On("files", "Boyut biçimi").as_deref(), Some("GeneralLanguage"));
		assert_eq!(On("files", "Silmeden önce sor").as_deref(), Some("FilesDelete"));
		assert_eq!(On("advanced", "Windows kabuğu olarak foldwick (deneysel)").as_deref(), Some("WindowsExplorer"));
		assert_eq!(On("advanced", "Klasörleri başka bir program açıyor").as_deref(), Some("WindowsExplorer"));
		assert_eq!(On("advanced", "Explorer pencereleri foldwick'e taşınsın").as_deref(), Some("WindowsExplorer"));
		assert_eq!(On("advanced", "Pencere kapatılınca arka planda çalışmaya devam et").as_deref(), Some("WindowsStartup"));
		assert_eq!(On("advanced", "Tepsi simgesini gizle").as_deref(), Some("WindowsStartup"));
		assert_eq!(On("advanced", "Aç / Kaydet pencerelerinde foldwick").as_deref(), Some("WindowsDialogs"));
		assert_eq!(On("advanced", "Windows'un Aç / Kaydet penceresini alan programlar").as_deref(), Some("WindowsDialogs"));
		assert_eq!(On("advanced", "Kopyaları doğrula").as_deref(), Some("FilesCopy"));
		assert_eq!(On("advanced", "Günlük dosyası").as_deref(), Some("Diagnostics"));
		assert_eq!(On("advanced", "Ayarları dışa aktar").as_deref(), Some("GeneralBackup"));
		assert_eq!(On("look", "Her zaman üstte"), None, "a window setting stays on DirectLook › Pencere");
		assert_eq!(On("look", "Videoları döngüde oynat").as_deref(), Some("LookContent"));
		assert_eq!(On("look", "Önizlenecek uzantılar").as_deref(), Some("LookContent"));

	}

	#[test]
	fn shell_prompt_warns_when_shell_app_runtime_is_missing() {

		let WithRt = super::shell_prompt_body(true);
		let WithoutRt = super::shell_prompt_body(false);
		assert!(!WithRt.contains("ShellAppRuntime.exe"));
		assert!(WithoutRt.contains("ShellAppRuntime.exe"));

	}
}

#[cfg(test)]
mod no_value_hides_tests {
	const VIEW: &str = include_str!("settings_view.rs");

	fn fn_body<'a>(Src: &'a str, Name: &str) -> &'a str {

		let Start = Src.find(&format!("\nfn {Name}(")).or_else(|| Src.find(&format!("\npub(crate) fn {Name}("))).or_else(|| Src.find(&format!("\npub fn {Name}("))).unwrap_or_else(|| panic!("fn {Name}"));
		let End = Src[Start + 1..].find("\n}\n").map_or(Src.len(), |E| Start + 1 + E);
		&Src[Start..End]

	}

	fn part<'a>(Body: &'a str, sub: Option<&str>) -> &'a str {

		let From = match sub {
			None => 0,
			Some(sub) => Body.find(&format!("Sub::{sub});")).unwrap_or_else(|| panic!("no mark for {sub}")),
		};
		let To = Body[From + 1..].find("part_at(").map_or(Body.len(), |E| From + 1 + E);
		&Body[From..To]

	}

	fn value_hidden_rows(Body: &str) -> Vec<String> {

		let Lines: Vec<&str> = Body.lines().collect();
		let mut Out = Vec::new();
		for (I, L) in Lines.iter().enumerate() {
			let t = L.trim();
			let Conditional = (t.starts_with("if ") || t.starts_with("} else")) && t.ends_with('{');
			let Indent = L.len() - L.trim_start().len();
			let Next = Lines[I + 1..].iter().take_while(|n| n.len() - n.trim_start().len() > Indent).take(3).copied().collect::<Vec<_>>().join("\n").to_lowercase();
			if Conditional && ["v.push(", "out.push(", "v.extend(", "out.extend("].iter().any(|w| Next.contains(w)) {
				Out.push(format!("{t}\n{Next}"));
			}
			if t.to_lowercase().starts_with("return v") || t.to_lowercase().starts_with("return out") {
				Out.push(t.to_string());
			}
		}
		Out

	}

	#[test]
	fn the_guard_sees_a_row_left_out_by_a_value() {

		let Src = "fn f() {\n    if s.x {\n        v.push(card());\n    }\n    if s.y { 1 } else { 2 };\n}\n";
		assert_eq!(value_hidden_rows(Src).len(), 1);
		assert_eq!(value_hidden_rows("    if !enabled {\n        return v;\n    }\n").len(), 1);

	}

	#[test]
	fn what_the_list_shows_leaves_no_row_out_by_a_value() {

		let Files = part(fn_body(VIEW, "files"), None);
		assert_eq!(value_hidden_rows(Files), Vec::<String>::new());
		for found in value_hidden_rows(fn_body(VIEW, "appearance")) {
			assert!(!found.contains("AppearanceGroup::Files"), "{found}");
		}
		for Key in ["\"hidden\"", "\"extensions\"", "\"thumbnails\""] {
			assert!(Files.contains(&format!("toggle_expander(\n\t\t{Key}")), "{Key} is an expander with its switch");
		}
		assert!(fn_body(VIEW, "appearance").contains("toggle_expander(\n\t\t\t\t\"heatmap\""));

	}

	fn parts_of<'a>(Body: &'a str, sub: &str) -> Vec<&'a str> {

		let Mark = format!("Sub::{sub});");
		let Parts: Vec<&str> = Body
			.match_indices(&Mark)
			.map(|(At, _)| {
				let To = Body[At + 1..].find("part_at(").map_or(Body.len(), |E| At + 1 + E);
				&Body[At..To]
			})
			.collect();
		assert!(!Parts.is_empty(), "no part of {sub}");
		Parts

	}

	#[test]
	fn the_tabs_page_leaves_no_row_out_by_a_value() {

		for Part in parts_of(fn_body(VIEW, "general"), "Tabs") {
			assert_eq!(value_hidden_rows(Part), Vec::<String>::new());
		}
		for found in value_hidden_rows(fn_body(VIEW, "appearance")) {
			assert!(!found.contains("AppearanceGroup::Tabs"), "{found}");
		}

	}

	#[test]
	fn the_archives_page_leaves_no_row_out_by_a_value() {

		for Func in ["files", "advanced"] {
			for Part in parts_of(fn_body(VIEW, Func), "FilesArchives") {
				assert_eq!(value_hidden_rows(Part), Vec::<String>::new(), "fn {Func}");
			}
		}
		assert!(!fn_body(VIEW, "advanced").contains("dfm_on.then("));

	}

	#[test]
	fn the_search_in_folders_page_leaves_no_row_out_by_a_value() {
		for Part in parts_of(fn_body(VIEW, "files"), "FileSearch") {
			assert_eq!(value_hidden_rows(Part), Vec::<String>::new());
		}
	}

	#[test]
	fn the_directlook_pages_leave_no_row_out_by_a_value() {

		for found in value_hidden_rows(fn_body(VIEW, "look")) {
			assert!(found.contains("quicklook_running()"), "{found}");
		}
		assert!(fn_body(VIEW, "look").contains("needs_on(p, (\"dl-needs\""));

	}

	#[test]
	fn the_ferry_page_leaves_no_row_out_by_a_value() {

		let page = fn_body(include_str!("ferry.rs"), "page");
		for found in value_hidden_rows(page) {
			assert!(["peers.is_empty()", "Trusted.is_empty()", "Some(Problem) = Problem"].iter().any(|data| found.contains(data)), "{found}");
		}
		assert_eq!(page.matches("V.push(Need(card(").count() + page.matches("V.push(Need(shell(P).child(card_body(").count(), 5, "the four settings and the search for devices wait for Ferry");

	}

	#[test]
	fn the_store_makes_its_setting_before_the_list_comes() {

		let search = fn_body(include_str!("addons_page.rs"), "page");
		assert_eq!(search.matches("auto_update_card(P, Cx)").count(), 1, "in the search's branch");
		let page = fn_body(include_str!("addons_page.rs"), "store");
		assert_eq!(page.matches("auto_update_card(P, Cx)").count(), 1, "on the page");
		let Loading = page.find("Eklenti listesi okunuyor").expect("the page says so while the list loads");
		for (At, _) in page.match_indices("auto_update_card(P, Cx)") {
			assert!(At < Loading, "made before the page waits for the list");
		}
		assert!(!page.contains("addons_auto_update"), "no second card for it after the list");

	}

	#[test]
	fn the_windows_pages_leave_no_row_out_by_a_value() {

		let Body = fn_body(VIEW, "advanced");
		for sub in ["WindowsExplorer", "WindowsStartup", "WindowsDialogs"] {
			for Part in parts_of(Body, sub) {
				for found in value_hidden_rows(Part) {
					assert!(["Some(Guard) =", "Some(Other) ="].iter().any(|ok| found.contains(ok)), "{sub}: {found}");
				}
			}
		}
		assert!(Body.contains("toggle_expander(\n\t\t\t\"run-in-background\""), "background mode heads its expander");
		assert!(Body.contains("need_expander(\n\t\t\"dialogs\""), "the Open / Save switch heads its expander");
		assert!(Body.contains("needs_on(p, \"dlg-windows-needs\""), "the programs' list waits for the switch");

	}

	#[test]
	fn the_glass_page_leaves_no_row_out_by_a_value() {

		for found in value_hidden_rows(fn_body(VIEW, "appearance")) {
			assert!(!found.contains("AppearanceGroup::Glass"), "{found}");
		}
		assert!(!fn_body(VIEW, "appearance").contains("V.insert("), "no row is put in by a value");
		assert!(!fn_body(VIEW, "backdrop_card").contains(".when(s.backdrop_in_use() == BackdropPref::Solid"), "ClearType is always made");
		let Order: Vec<usize> = ["glass_preset_card(p, S)", "backdrop_card(p, S)", "\"menu-material\"", "hyperglass_tuning(p, S, Cx)"]
			.iter()
			.map(|r| fn_body(VIEW, "appearance").find(r).unwrap_or_else(|| panic!("{r}")))
			.collect();
		assert!(Order.windows(2).all(|w| w[0] < w[1]), "the Glass page's order: {Order:?}");

	}

	#[test]
	fn the_files_pages_leave_no_row_out_by_a_value() {

		let Files = fn_body(VIEW, "files");
		for sub in ["FilesBehaviour", "FilesCopy", "FilesSizes"] {
			for Part in parts_of(Files, sub) {
				assert_eq!(value_hidden_rows(Part), Vec::<String>::new(), "{sub}");
			}
		}
		for Part in parts_of(fn_body(VIEW, "advanced"), "FilesCopy") {
			assert_eq!(value_hidden_rows(Part), Vec::<String>::new());
		}
		assert_eq!(value_hidden_rows(fn_body(VIEW, "layout")), Vec::<String>::new());
		let Sizes = parts_of(Files, "FilesSizes").concat();
		for Row in ["toggle_expander(\n\t\t\"folder-sizes\"", "needs_on(p, \"calc-size-hover-on\"", "\"preview-folder-size\"", "\"dupes-min\""] {
			assert!(Sizes.contains(Row), "Folder sizes has {Row}");
		}
		assert!(!fn_body(VIEW, "appearance").contains("preview_folder_size_on_request"), "the preview's folder size has one home");
		let Copy = parts_of(Files, "FilesCopy").concat();
		assert!(Copy.contains("\"paste-image-format\""), "the pasted picture's format is a Copy and move row");
		assert!(fn_body(VIEW, "layout").contains("apply_layout_card(p)"), "Layout and sorting starts with the apply row");

	}

	#[test]
	fn the_opening_page_holds_its_rows_once_in_order() {

		let Parts = parts_of(fn_body(VIEW, "general"), "TabsOpening");
		assert_eq!(Parts.len(), 1);
		assert_eq!(value_hidden_rows(Parts[0]), Vec::<String>::new());
		let Order: Vec<usize> = ["launch_window_card(p, S)", "reuse_window_card(p, S)", "\"reuse-tab\"", "\"dir-newtab\"", "\"pages-new-tab\"", "\"session-here\"", "t!(\"Açılışta\")", "expander(\n\t\t\"startup\""]
			.iter()
			.map(|r| Parts[0].find(r).unwrap_or_else(|| panic!("{r}")))
			.collect();
		assert!(Order.windows(2).all(|w| w[0] < w[1]), "the page's order: {Order:?}");
		for Func in ["files", "advanced", "appearance"] {
			for Row in ["launch_window_card(p, S)", "reuse_window_card(p, S)", "\"dir-newtab\""] {
				assert!(!fn_body(VIEW, Func).contains(Row), "{Func} draws {Row} too");
			}
		}

	}

	#[test]
	fn the_dual_pane_page_leaves_no_row_out_by_a_value() {
		for Part in parts_of(fn_body(VIEW, "general"), "TwinPane") {
			assert_eq!(value_hidden_rows(Part), Vec::<String>::new());
		}
	}
}
