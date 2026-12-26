use std::sync::Arc;
use std::time::Instant;

use gpui::*;
use fw_ui::{FluentBuilder as _, Icon, IconName as L, h_flex, v_flex};
use fw_ui::look::Popup;
use fw_ui::scrollbar::vertical_indicator;
use fw_ui::tokens::{BORDER, icon, input, radius, space, typography};
use fw_ui::tooltip;
use fw_win::dock::panel;
use fw_win::winkey::{ClipKey, EmojiEdit};
use fw_win::inputlang::search::{Layout as Keyboard, Stroke};
use super::query::Query;

use super::data::Index;
use super::grid::{CELL, FOOT, Grid, HEAD, PAD, SEARCH, STRIP, TITLE};
use super::history::worker::History;
use super::host;
use super::tabs::{Tab, TextGrid};
use super::grid::Layout;
mod clipboard;
mod field;
mod text;
use clipboard::Clipboard;
use field::{Drag, FieldState, SearchText};
use crate::glass_watch::{self, PopupGlass};
use crate::theme::Palette;
use crate::t;

fn categories(grid: &Grid) -> Vec<(L, &'static str)> {

	let Groups = [
		(L::Clock, t!("Son kullanılanlar")),
		(L::FaceGrinning, t!("Yüzler ve duygular")),
		(L::Users, t!("İnsanlar ve vücut")),
		(L::PawPrint, t!("Hayvanlar ve doğa")),
		(L::Coffee, t!("Yiyecek ve içecek")),
		(L::Plane, t!("Seyahat ve yerler")),
		(L::Trophy, t!("Etkinlikler")),
		(L::Lightbulb, t!("Nesneler")),
		(L::Heart, t!("Simgeler")),
		(L::Flag, t!("Bayraklar")),
	];
	grid.categories.iter().map(|&I| Groups[I]).collect()

}

fn tones() -> [(&'static str, &'static str); 6] {
	[
		("👋", t!("Varsayılan")),
		("👋🏻", t!("Açık cilt tonu")),
		("👋🏼", t!("Orta açık cilt tonu")),
		("👋🏽", t!("Orta cilt tonu")),
		("👋🏾", t!("Orta koyu cilt tonu")),
		("👋🏿", t!("Koyu cilt tonu")),
	]
}

#[derive(Clone, Copy, PartialEq)]
enum Preview {
	Cell(usize),
	Category(usize),
	Clear,
	ClearRecent,
	Tone,
	Sample(u8),
	Empty,
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
	Tabs,
	Field,
	Action,
	Tone,
	Picker(u8),
	ClearRecent,
	Grid,
}

impl Focus {
	fn cycle(self, Back: bool, Searching: bool, Cells: bool, Recent: bool) -> Self {

		use Focus::*;
		let mut Stops = if Searching { vec![Tabs, Field, Action, Tone] } else { vec![Tabs, Field, Tone, Action] };
		if Recent { Stops.push(ClearRecent); }
		if Cells { Stops.push(Grid); }
		let Here = if matches!(self, Picker(_)) { Tone } else { self };
		let Pos = Stops.iter().position(|&F| F == Here).unwrap_or(0);
		let Step = if Back { Stops.len() - 1 } else { 1 };
		Stops[(Pos + Step) % Stops.len()]

	}
}

struct Content {
	index: Arc<Index>,
	grid: Grid,
	browse: Option<Grid>,
	focus: Focus,
	tone: u8,
	keyboard: Keyboard,
	query: Query,
	field: FieldState,
	generation: u64,
	hover: Option<Preview>,
	opening: bool,
}

impl Content {
	fn choice(&self, Pos: usize) -> usize {
		self.grid.choice(&self.index, Pos, self.tone)
	}

	fn toggle_picker(&mut self) {

		self.focus = if matches!(self.focus, Focus::Picker(_)) { Focus::Tone } else { Focus::Picker(self.tone) };
		self.grid.strip = false;
		self.hover = None;
		self.field.drag = Drag::None;
		self.query.accent = None;
		self.query.waiting.clear();

	}
}

struct Pages {
	generation: u64,
	layout: Layout,
	tab: Tab,
	tabs: bool,
	loading: bool,
	opening: bool,
	since: Instant,
	kaomoji: TextGrid,
	symbols: TextGrid,
	clipboard: Clipboard,
	preview: Option<usize>,
}

pub(super) struct Panel {
	pages: Option<Pages>,
	note: Option<&'static str>,
	surface: Popup,
	content: Option<Content>,
	glass: Option<PopupGlass>,
	watch: Option<Task<()>>,
}

impl Panel {
	pub fn new(Surface: Popup) -> Self {
		Self { surface: Surface, pages: None, note: None, content: None, glass: None, watch: None }
	}

	fn attach(&mut self, Hwnd: isize, Window: &mut Window, Cx: &mut Context<Self>) {
		if self.surface.glass() && self.glass.is_none() {
			self.glass = Some(PopupGlass::start_dock_panel(Hwnd, Palette::for_window(Window).dark));
			self.watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.glass.as_mut()));
		}
	}

	pub fn note(&mut self, Note: &'static str, Hwnd: isize, Window: &mut Window, Cx: &mut Context<Self>) {

		self.attach(Hwnd, Window, Cx);
		self.note = Some(Note);
		Cx.notify();

	}

	pub fn show(&mut self, layout: Layout, tab: Tab, Ready: Option<host::Ready>, Generation: u64, Hwnd: isize, Window: &mut Window, Cx: &mut Context<Self>) {

		self.attach(Hwnd, Window, Cx);
		self.pages = Some(Pages {
			generation: Generation, layout, tab, tabs: false, loading: true, opening: true, since: Instant::now(),
			kaomoji: TextGrid::new(layout, true), symbols: TextGrid::new(layout, false),
			clipboard: Clipboard::new(layout, Cx), preview: None,
		});
		if Ready.is_some() { self.loaded(Ready, Cx); }
		if tab == Tab::Clipboard { self.refresh_clipboard(Cx); }
		Cx.notify();

	}

	pub fn loading(&self) -> bool {
		self.pages.as_ref().is_some_and(|P| P.loading)
	}

	pub fn loaded(&mut self, Ready: Option<host::Ready>, Cx: &mut Context<Self>) {

		let Some(P) = &mut self.pages else { return };
		P.loading = false;
		self.content = Ready.map(|(index, mut grid, tone, keyboard)| {
			if grid.layout != P.layout { grid.resize(P.layout); }
			Content {
				index, grid, tone, generation: P.generation, keyboard, browse: None, query: Query::default(),
				field: FieldState::default(), focus: Focus::Field, hover: None, opening: true,
			}
		});
		Cx.notify();

	}

	pub fn select(&mut self, tab: Tab, keyboard: bool, Cx: &mut Context<Self>) -> bool {

		let Some(P) = self.pages.as_mut().filter(|P| P.opening) else { return false };
		if !host::switch(P.generation, tab, keyboard, Cx) { return false; }
		if let Some(C) = &mut self.content {
			C.query.accent = None;
			C.query.waiting.clear();
			C.field.drag = Drag::None;
			C.grid.strip = false;
			C.focus = if keyboard { Focus::Tabs } else { Focus::Field };
			C.hover = None;
		}
		P.tab = tab;
		P.tabs = keyboard;
		P.preview = None;
		P.kaomoji.grid.strip = false;
		P.symbols.grid.strip = false;
		if tab == Tab::Clipboard {
			P.clipboard.enter();
			self.refresh_clipboard(Cx);
		}
		Cx.notify();
		true

	}

	pub fn resize(&mut self, layout: super::grid::Layout, Cx: &mut Context<Self>) {

		if let Some(P) = &mut self.pages {
			P.layout = layout;
			P.kaomoji.resize(layout);
			P.symbols.resize(layout);
			P.clipboard.resize(layout);
			P.preview = None;
			Cx.notify();
		}
		if let Some(C) = &mut self.content {
			C.grid.resize(layout);
			if let Some(Browse) = &mut C.browse {
				Browse.resize(layout);
			}
			C.field.drag = Drag::None;
			C.hover = None;
			Cx.notify();
		}

	}

	pub fn closing(&mut self, Cx: &mut Context<Self>) {

		if let Some(C) = self.content.as_mut() {
			C.opening = false;
			C.field.drag = Drag::None;
		}
		if let Some(P) = &mut self.pages {
			P.opening = false;
			P.since = Instant::now();
			Cx.notify();
		}

	}

	pub fn hide(&mut self, Cx: &mut Context<Self>) {

		self.watch = None;
		self.glass = None;
		self.pages = None;
		self.note = None;
		self.content = None;
		Cx.notify();

	}

	fn preview(&mut self, Item: Preview, On: bool, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_mut() else { return };
		if On != (C.hover == Some(Item)) {
			C.hover = On.then_some(Item);
			Cx.notify();
		}

	}

	fn choose(&self, Id: usize, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_ref().filter(|C| C.opening) else { return };
		let Generation = C.generation;
		let Text = C.index.entries()[Id].sequence.to_string();
		Cx.defer(move |Cx| host::choose(Generation, Tab::Emoji, host::Choice::Text(Text, Some(Id)), Cx));

	}

	fn set_tone(&mut self, tone: u8, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_mut().filter(|C| C.opening && matches!(C.focus, Focus::Picker(_))) else { return };
		C.tone = tone;
		C.toggle_picker();
		Cx.global::<History>().tone(tone);
		Cx.notify();

	}

	fn clear_recent(&mut self, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_mut().filter(|C| C.opening && C.grid.has_recent()) else { return };
		C.grid.clear_recent();
		C.grid.strip = false;
		C.focus = Focus::Grid;
		C.hover = None;
		C.query.edited();
		Cx.global::<History>().clear();
		Cx.notify();

	}

	pub fn dragging(&self) -> bool {
		self.content.as_ref().is_some_and(|C| C.field.drag != Drag::None)
	}

	pub fn end_drag(&mut self, Cx: &mut Context<Self>) {
		if let Some(C) = &mut self.content && C.field.drag != Drag::None {
			C.field.drag = Drag::None;
			Cx.notify();
		}
	}

	fn press_field(&mut self, Ev: &MouseDownEvent, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_mut().filter(|C| C.opening) else { return };
		C.focus = Focus::Field;
		C.grid.strip = false;
		C.hover = None;
		let At = C.field.layout.as_ref().map_or(C.query.text.len(), |L| C.query.display_to_text(L.hit(Ev.position)));
		match Ev.click_count {
			1 => C.query.set_caret(At, Ev.modifiers.shift),
			2 => C.query.select_word_at(At),
			_ => { C.query.select_all(); }
		}
		C.field.drag = if Ev.click_count == 1 { Drag::Caret } else { Drag::Hold };
		Cx.notify();

	}

	fn drag_field(&mut self, Position: Point<Pixels>, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_mut().filter(|C| C.opening && C.field.drag == Drag::Caret) else { return };
		let Some(L) = &C.field.layout else { return };
		let At = C.query.display_to_text(L.hit(Position));
		C.query.set_caret(At, true);
		Cx.notify();

	}

	fn clear(&mut self, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_mut() else { return };
		C.query.clear();
		C.field.drag = Drag::None;
		C.field.scroll_x = Pixels::ZERO;
		self.edited(Cx);

	}

	fn edited(&mut self, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_mut() else { return };
		C.focus = Focus::Field;
		C.hover = None;
		C.query.edited();
		C.grid.strip = false;
		if C.query.text.is_empty() {
			if let Some(grid) = C.browse.take() {
				C.grid = grid;
			}
		} else {
			let empty = Grid::results(C.grid.layout, Vec::new());
			let Old = std::mem::replace(&mut C.grid, empty);
			C.browse.get_or_insert(Old);
			if !C.query.running {
				self.scan(Cx);
			}
		}
		Cx.notify();

	}

	fn scan(&mut self, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_mut() else { return };
		let (Generation, Revision) = (C.generation, C.query.revision);
		let (index, Query) = (C.index.clone(), C.query.text.clone());
		C.query.running = true;
		Cx.spawn(async move |This, Cx| {
			let Ids = Cx.background_executor().spawn(async move { super::search::find(&index, &Query) }).await;
			let _ = This.update(Cx, |Panel, Cx| {
				let Some(C) = Panel.content.as_mut() else { return };
				if !C.opening || Generation != C.generation || C.index.code != fw_i18n::active().code() {
					return;
				}
				C.query.running = false;
				if !C.query.accepts(Revision) {
					if !C.query.text.is_empty() {
						Panel.scan(Cx);
					}
					return;
				}
				C.grid = Grid::results(C.grid.layout, Ids);
				for Key in std::mem::take(&mut C.query.waiting) {
					Panel.navigate(Key, Cx);
					if Key == ClipKey::Enter {
						break;
					}
				}
				Cx.notify();
			});
		}).detach();

	}

	pub fn input(&mut self, keyboard: Option<Keyboard>, Stroke: Stroke, Cx: &mut Context<Self>) {

		let Some(P) = self.pages.as_mut().filter(|P| P.opening) else { return };
		let Generation = P.generation;
		P.preview = None;
		if P.tabs && let Stroke::Nav(Key) = &Stroke {
			let Key = *Key;
			let Rtl = fw_i18n::active().is_rtl();
			let mut Next = P.tab.step(Key, Rtl);
			if Next == Tab::Emoji && self.content.is_none() {
				Next = Next.step(Key, Rtl);
				if Next == Tab::Emoji { Next = Tab::Kaomoji; }
			}
			if Next != P.tab {
				self.select(Next, true, Cx);
				return;
			}
			if matches!(Key, ClipKey::Down | ClipKey::Enter) {
				P.tabs = false;
				if let Some(C) = &mut self.content { C.focus = Focus::Field; }
				P.clipboard.enter();
				Cx.notify();
				return;
			}
			if !matches!(Key, ClipKey::Tab | ClipKey::Esc) { return; }
		}
		if P.tab != Tab::Emoji {
			if matches!(Stroke, Stroke::Nav(ClipKey::Esc)) {
				Cx.defer(move |Cx| host::dismiss(Generation, Cx));
			} else if P.tab == Tab::Clipboard {
				self.clip_key(Stroke, Cx);
			} else {
				self.text_key(Stroke, Cx);
			}
			return;
		}
		let Some(C) = self.content.as_mut().filter(|C| C.opening) else { return };
		if let Some(keyboard) = keyboard && C.keyboard != keyboard {
			C.query.accent = None;
			C.keyboard = keyboard;
		}
		C.hover = None;
		match Stroke {
			Stroke::Ignore => {}
			Stroke::Dead(Accent) => {
				C.focus = Focus::Field;
				C.grid.strip = false;
				if C.query.dead(Accent) {
					self.edited(Cx);
				}
			}
			Stroke::Text(Text) => {
				C.focus = Focus::Field;
				C.grid.strip = false;
				if C.query.append(&Text) {
					self.edited(Cx);
				}
			}
			Stroke::Backspace => {
				if matches!(C.focus, Focus::Picker(_)) { C.focus = Focus::Field; }
				if C.query.backspace(false) {
					self.edited(Cx);
				}
			}
			Stroke::Edit(Edit) => {
				if matches!(C.focus, Focus::Picker(_)) { C.focus = Focus::Field; }
				let Rtl = fw_ui::input::first_strong_is_rtl(&C.query.text);
				let mut Mutated = false;
				let Acted = match Edit {
					EmojiEdit::SelectAll => C.query.select_all(),
					EmojiEdit::Copy => {
						let IsOk = C.query.has_selection();
						if IsOk { Cx.write_to_clipboard(ClipboardItem::new_string(C.query.selected().to_owned())); }
						IsOk
					}
					EmojiEdit::Cut => {
						if let Some(Text) = C.query.cut() {
							Cx.write_to_clipboard(ClipboardItem::new_string(Text));
							Mutated = true;
							true
						} else {
							false
						}
					}
					EmojiEdit::Paste => {
						Mutated = Cx.read_from_clipboard().and_then(|Item| Item.text()).is_some_and(|Text| C.query.paste(&Text));
						Mutated
					}
					EmojiEdit::WordBackspace => { Mutated = C.query.backspace(true); Mutated }
					EmojiEdit::Delete => { Mutated = C.query.delete(false); Mutated }
					EmojiEdit::WordDelete => { Mutated = C.query.delete(true); Mutated }
					EmojiEdit::MoveLeft { word: Word, extend: Extend } => C.query.move_horizontal(true, Word, Extend, Rtl),
					EmojiEdit::MoveRight { word: Word, extend: Extend } => C.query.move_horizontal(false, Word, Extend, Rtl),
					EmojiEdit::MoveHome { extend: Extend } => C.query.move_edge(true, Extend),
					EmojiEdit::MoveEnd { extend: Extend } => C.query.move_edge(false, Extend),
				};
				if Acted {
					C.focus = Focus::Field;
					C.grid.strip = false;
					C.query.waiting.clear();
				}
				if Mutated {
					self.edited(Cx);
				}
			}
			Stroke::Nav(ClipKey::Esc) => {
				if matches!(C.focus, Focus::Picker(_)) {
					C.toggle_picker();
				} else if C.query.text.is_empty() && C.query.accent.is_none() {
					Cx.defer(move |Cx| host::dismiss(Generation, Cx));
				} else {
					self.clear(Cx);
				}
			}
			Stroke::Nav(ClipKey::Tab) | Stroke::BackTab => {
				C.query.accent = None;
				C.query.waiting.clear();
				let clear_recent = C.grid.has_recent() && C.grid.scroll == 0.;
				C.focus = C.focus.cycle(matches!(Stroke, Stroke::BackTab), C.browse.is_some(), !C.grid.ids.is_empty(), clear_recent);
				C.grid.strip = C.focus == Focus::Action && C.browse.is_none();
			}
			Stroke::Nav(ClipKey::Enter) if C.focus == Focus::Tone => C.toggle_picker(),
			Stroke::Nav(ClipKey::Enter) if C.focus == Focus::ClearRecent => self.clear_recent(Cx),
			Stroke::Nav(ClipKey::Enter) if C.focus == Focus::Action && C.browse.is_some() => self.clear(Cx),
			Stroke::Nav(Key) => {
				C.query.accent = None;
				if let Focus::Picker(tone) = C.focus {
					if Key == ClipKey::Enter {
						self.set_tone(tone, Cx);
					} else {
						C.focus = Focus::Picker(move_tone(tone, Key, fw_i18n::active().is_rtl()));
					}
				} else if C.focus == Focus::Field && C.query.waiting.is_empty() && !C.query.text.is_empty()
					&& matches!(Key, ClipKey::Left | ClipKey::Right | ClipKey::Home | ClipKey::End)
				{
					let Rtl = fw_ui::input::first_strong_is_rtl(&C.query.text);
					let Moved = match Key {
						ClipKey::Left => C.query.move_horizontal(true, false, false, Rtl),
						ClipKey::Right => C.query.move_horizontal(false, false, false, Rtl),
						ClipKey::Home => C.query.move_edge(true, false),
						_ => C.query.move_edge(false, false),
					};
					if !Moved && C.query.head == C.query.text.len() {
						if C.query.running && C.browse.is_some() { C.query.waiting.push(Key); } else { self.navigate(Key, Cx); }
					}
				} else if C.query.running && C.browse.is_some() {
					C.query.waiting.push(Key);
				} else {
					self.navigate(Key, Cx);
				}
			}
		}
		self.sync_focus();
		Cx.notify();

	}

	fn sync_focus(&mut self) {
		if let Some(P) = &mut self.pages && P.tab == Tab::Emoji && let Some(C) = &self.content {
			P.tabs = C.focus == Focus::Tabs;
		}
	}

	fn navigate(&mut self, Key: ClipKey, Cx: &mut Context<Self>) {

		let Some(C) = self.content.as_mut() else { return };
		if C.grid.ids.is_empty() {
			return;
		}
		if Key == ClipKey::Enter && !C.grid.strip {
			let Id = C.choice(C.grid.selected);
			self.choose(Id, Cx);
			return;
		}
		let Key = match (fw_i18n::active().is_rtl(), Key) {
			(true, ClipKey::Left) => ClipKey::Right,
			(true, ClipKey::Right) => ClipKey::Left,
			_ => Key,
		};
		C.grid.navigate(Key);
		C.focus = if C.grid.strip { Focus::Action } else { Focus::Grid };

	}
}

fn move_tone(tone: u8, Key: ClipKey, Rtl: bool) -> u8 {

	use ClipKey::*;
	match Key {
		Home | PageUp => 0,
		End | PageDown => 5,
		Left | Right if (Key == Left) != Rtl => tone.saturating_sub(1),
		Up => tone.saturating_sub(1),
		Left | Right | Down => (tone + 1).min(5),
		_ => tone,
	}

}

impl Render for Panel {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		self.sync_focus();
		let P = Palette::for_window(Window);
		let Fill = if self.glass.as_ref().is_some_and(PopupGlass::fallback) {
			glass_watch::dock_panel_fill(P.dark, true)
		} else {
			P.popup_fill(self.surface, self.glass.as_ref())
		};
		let Rem = px(crate::settings::text_rem());
		if Window.rem_size() != Rem { Window.set_rem_size(Rem); }
		let Font = Cx.global::<fw_ui::Theme>().font_family.clone();
		let Text = typography::BODY.size.to_pixels(Rem);
		let Root = div().size_full().bg(Fill).overflow_hidden().font_family(Font.clone()).text_size(Text).text_color(P.text);
		if let Some(Note) = self.note {
			let Line = if Note == "elevated" { t!("Kopyalandı. Bu pencere yönetici olarak çalışıyor, Ctrl+V'ye kendiniz basın.") }
				else { t!("Kopyalandı. Yapıştırmak için Ctrl+V'ye basın.") };
			return Root.flex().items_center().px(space::LG).child(Line).into_any_element();
		}
		let Some(Pages) = &self.pages else { return div().into_any_element() };
		let Generation = Pages.generation;
		let Frame = panel::frame(Pages.since.elapsed().as_millis() as u32, Pages.opening, crate::settings::animations());
		if !Frame.done { Window.request_animation_frame(); }
		let mut Header = h_flex().w_full().h(px(HEAD)).flex_none().items_center().gap(space::XXS);
		let CloseSide = px(30.);
		let Available = Pages.layout.width - 2. * PAD - f32::from(CloseSide + space::XXS.to_pixels(Rem) * 4.);
		let Widths = Tab::ALL.map(|tab| measure(tab.label(), Text, &Font, Window) + 14.);
		let Total = Widths.iter().sum::<f32>();
		let Icons = Total > Available;
		for (I, tab) in Tab::ALL.into_iter().enumerate() {
			let Selected = Pages.tab == tab;
			let Enabled = tab != Tab::Emoji || self.content.is_some();
			let Label = if Enabled { tab.label() } else if Pages.loading { t!("Emoji yükleniyor…") } else { t!("Emoji kullanılamıyor") };
			let Width = if Icons { Available / 4. } else { Widths[I] + (Available - Total) / 4. };
			let Button = div().id(("panel-tab", I)).relative().h(px(34.)).w(px(Width)).flex_none()
				.flex().items_center().justify_center().rounded(radius::MEDIUM)
				.text_color(if Selected { P.text } else { P.text_secondary })
				.when(Selected, |D| D.font_weight(FontWeight::MEDIUM)
					.child(div().absolute().bottom(px(1.)).w(px(20.)).h(px(2.)).rounded(radius::PILL).bg(P.accent)))
				.when(Selected && Pages.tabs, |D| D.border_2().border_color(P.accent).bg(P.selection))
				.when(!Enabled, |D| D.opacity(0.55))
				.when(Enabled, |D| D.cursor_pointer().hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
					.on_click(Cx.listener(move |v, _, _, Cx| {
						if v.pages.as_ref().is_some_and(|P| P.generation == Generation) { v.select(tab, false, Cx); }
					})))
				.tooltip(move |_, Cx| tooltip::label(Label, Cx));
			Header = Header.child(if !Icons {
				Button.child(div().truncate().child(tab.label()))
			} else if tab == Tab::Kaomoji || tab == Tab::Symbols {
				Button.child(if tab == Tab::Kaomoji { "ツ" } else { "Ω" })
			} else {
				Button.child(Icon::new(if tab == Tab::Emoji { L::FaceGrinning } else { L::ClipboardPaste })
					.size(icon::LG).text_color(if Selected { P.accent } else { P.text_secondary }))
			});
		}
		let Close = div().id("emoji-close").size(CloseSide).flex_none().flex().items_center().justify_center()
			.rounded(radius::MEDIUM).cursor_pointer().hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
			.child(Icon::new(L::X).size(icon::MD).text_color(P.text_secondary))
			.tooltip(|_, Cx| tooltip::label(t!("Kapat"), Cx))
			.on_click(Cx.listener(move |_, _, _, Cx| Cx.defer(move |Cx| host::dismiss(Generation, Cx))));
		let Body = v_flex().size_full().p(px(PAD)).opacity(Frame.opacity).mt(px(Frame.drop_px)).child(Header.child(Close));
		let Page = match Pages.tab {
			Tab::Emoji => self.emoji(P, Cx),
			Tab::Kaomoji | Tab::Symbols => self.text_page(Pages, &P, Window, Cx),
			Tab::Clipboard => self.clip_page(Pages, &P, Cx),
		};
		Root.child(Body.child(Page)).into_any_element()

	}
}

fn measure(Label: &str, Size: Pixels, Font: &SharedString, Window: &Window) -> f32 {

	let mut Run = Window.text_style().to_run(Label.len());
	Run.font.family = Font.clone();
	Run.font.weight = FontWeight::MEDIUM;
	Window.text_system().shape_line(Label.to_owned().into(), Size, &[Run], None).width.into()

}

impl Panel {
	fn emoji(&self, P: Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Some(C) = &self.content else { return div().into_any_element() };
		let Generation = C.generation;
		let grid = &C.grid;
		let L = grid.layout;
		let Groups = categories(grid);
		let tones = tones();
		let Picking = matches!(C.focus, Focus::Picker(_));
		let Active = grid.active();
		let Searching = C.browse.is_some();
		let Typing = C.focus == Focus::Field;
		let Revision = C.query.revision;
		let (Shown, CaretAt, SelRange, AccentRange) = C.query.display();
		let Prompt = if C.keyboard.ime { t!("Doğrudan yazın veya İngilizce arayın") } else { t!("Emoji ara") };
		let mut field = h_flex().id("emoji-field").flex_1().min_w_0().h(input::FORM_HEIGHT).items_center().pl(input::FIELD_X).pr(space::XXS)
			.gap(space::SM).bg(P.address_bg).rounded(radius::MEDIUM).border(BORDER).border_color(if Typing { P.accent } else { P.border }).cursor_text()
			.on_mouse_down(MouseButton::Left, Cx.listener(|v, Ev: &MouseDownEvent, _, Cx| v.press_field(Ev, Cx)))
			.child(Icon::new(L::Search).size(icon::MD).text_color(if Typing { P.accent } else { P.text_secondary }));
		let Line = div().flex_1().min_w_0().h_full().overflow_hidden()
			.child(SearchText::new(
				Cx.entity(), Shown.into(), Prompt.into(), CaretAt, SelRange, AccentRange, Typing,
				P.text, P.text_secondary, P.accent,
			));
		field = field.child(Line);
		if Searching {
			field = field.child(div().id("emoji-clear").size(px(28.)).flex_none().flex().items_center().justify_center()
				.rounded(radius::SMALL).cursor_pointer().hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
				.when(C.focus == Focus::Action, |D| D.border_2().border_color(P.accent))
				.child(Icon::new(L::X).size(icon::SM).text_color(P.text_secondary))
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_hover(Cx.listener(|v, On: &bool, _, Cx| v.preview(Preview::Clear, *On, Cx)))
				.on_click(Cx.listener(|v, _, _, Cx| v.clear(Cx))));
		}
		let tone = div().id("emoji-tone").size(input::FORM_HEIGHT).flex_none().flex().items_center().justify_center()
			.rounded(radius::MEDIUM).bg(if Picking { P.selection } else { P.address_bg }).cursor_pointer()
			.when(C.focus == Focus::Tone, |D| D.border_2().border_color(P.accent))
			.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
			.child(div().font_family("Segoe UI Emoji").text_size(px(19.)).child(tones[C.tone as usize].0))
			.on_hover(Cx.listener(|v, On: &bool, _, Cx| v.preview(Preview::Tone, *On, Cx)))
			.on_click(Cx.listener(|v, _, _, Cx| {
				if let Some(C) = v.content.as_mut().filter(|C| C.opening) {
					C.toggle_picker();
					Cx.notify();
				}
			}));
		let search = h_flex().w_full().h(px(SEARCH)).flex_none().items_center().px(space::XS).gap(space::SM).child(field).child(tone);

		let Slots = if Searching || Picking { 0 } else { (((L.width - PAD * 2.) / 32.) as usize).min(Groups.len()) };
		let Start = Active.saturating_sub(Slots / 2).min(Groups.len() - Slots);
		let mut Strip = h_flex().w_full().h(px(STRIP)).flex_shrink_0().justify_between().items_center();
		if Picking {
			let Width = ((L.width - PAD * 2.) / 6.).min(48.);
			Strip = Strip.justify_center();
			for (I, (Hand, Label)) in tones.into_iter().enumerate() {
				let tone = I as u8;
				let Saved = tone == C.tone;
				let Focused = C.focus == Focus::Picker(tone);
				Strip = Strip.child(div().id(("emoji-sample", I)).relative().w(px(Width)).h(px(34.))
					.flex().items_center().justify_center().rounded(radius::MEDIUM).cursor_pointer()
					.when(Saved, |D| D.bg(P.selection))
					.when(Focused, |D| D.border_2().border_color(P.accent))
					.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
					.child(div().font_family("Segoe UI Emoji").text_size(px(20.)).child(Hand))
					.when(Saved, |D| D.child(div().absolute().right(px(0.)).bottom(px(0.)).size(px(13.))
						.rounded(radius::PILL).bg(P.accent).flex().items_center().justify_center()
						.child(Icon::new(L::Check).size(px(10.)).text_color(P.accent_text))))
					.on_hover(Cx.listener(move |v, On: &bool, _, Cx| v.preview(Preview::Sample(tone), *On, Cx)))
					.tooltip(move |_, Cx| tooltip::label(Label, Cx))
					.on_click(Cx.listener(move |v, _, _, Cx| v.set_tone(tone, Cx))));
			}
		} else if Searching {
			let Status = if C.query.running { t!("Emoji aranıyor…").to_owned() } else {
				format!("{} {}", t!("Sonuçlar:"), grid.ids.len())
			};
			Strip = Strip.px(space::MD).text_color(P.text_secondary)
				.child(div().truncate().font_weight(FontWeight::MEDIUM).child(Status))
				.when(L.width > 280., |D| D.child(div().truncate().child(t!("Esc ile temizle"))));
		}
		for Group in Start..Start + Slots {
			let Selected = Active == Group;
			let Focused = Selected && grid.strip;
			let Mark = Preview::Category(Group);
			Strip = Strip.child(div().id(("emoji-group", Group)).size(px(32.)).flex().items_center().justify_center()
				.rounded(radius::MEDIUM).cursor_pointer()
				.when(Selected, |D| D.bg(P.selection))
				.when(Focused, |D| D.border_2().border_color(P.accent))
				.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
				.child(Icon::new(Groups[Group].0).size(icon::LG).text_color(if Selected { P.accent } else { P.text_secondary }))
				.on_hover(Cx.listener(move |v, On: &bool, _, Cx| v.preview(Mark, *On, Cx)))
				.on_click(Cx.listener(move |v, _, _, Cx| {
					if let Some(C) = v.content.as_mut().filter(|C| C.browse.is_none() && C.query.revision == Revision && C.generation == Generation) {
						C.focus = Focus::Grid;
						C.query.accent = None;
						C.grid.jump(Group);
						C.grid.strip = false;
						C.hover = None;
						Cx.notify();
					}
				})));
		}

		let mut Viewport = div().id("emoji-grid").relative().w_full().h(px(L.viewport())).flex_shrink_0().overflow_hidden()
			.on_scroll(Cx.listener(|v, Ev: &ScrollEvent, _, Cx| {
				if let Some(C) = &mut v.content {
					if C.focus == Focus::ClearRecent { C.focus = Focus::Grid; }
					C.grid.scroll_to(C.grid.scroll - f32::from(Ev.delta.pixel_delta(px(CELL)).y));
					C.hover = None;
					Cx.notify();
				}
			}));
		if Searching && !C.query.running && grid.ids.is_empty() {
			Viewport = Viewport.child(v_flex().size_full().items_center().justify_center().gap(space::SM).px(space::MD)
				.when(L.viewport() > 116., |D| D.child(Icon::new(L::SearchSlash).size(px(24.)).text_color(P.text_secondary)))
				.child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(t!("Emoji bulunamadı")))
				.when(L.viewport() > 76., |D| D.child(div().text_center().text_color(P.text_secondary)
					.child(t!("Daha kısa bir sözcük veya İngilizce deneyin.")))));
		}
		for Row in &grid.rows[grid.visible()] {
			let Top = Row.y - grid.scroll;
			if Row.heading {
				let mut Title = div().absolute().top(px(Top - TITLE)).left(px(L.inset())).right(space::XS)
					.h(px(TITLE)).flex().items_center().justify_between().text_color(P.text_secondary)
					.child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(Groups[Row.group].1));
				if grid.has_recent() && Row.group == 0 {
					Title = Title.child(div().id("emoji-clear-recent").h(px(TITLE)).px(space::SM).flex_none()
						.flex().items_center().rounded(radius::SMALL).cursor_pointer()
						.when(C.focus == Focus::ClearRecent, |D| D.border_2().border_color(P.accent))
						.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
						.when(L.width > 280., |D| D.child(t!("Temizle")))
						.when(L.width <= 280., |D| D.child(Icon::new(L::ListX).size(icon::SM).text_color(P.text_secondary)))
						.on_hover(Cx.listener(|v, On: &bool, _, Cx| v.preview(Preview::ClearRecent, *On, Cx)))
						.on_click(Cx.listener(|v, _, _, Cx| v.clear_recent(Cx))));
				}
				Viewport = Viewport.child(Title);
			}
			for Col in 0..Row.len {
				let Pos = Row.first + Col;
				let Id = C.choice(Pos);
				let Selected = Pos == grid.selected;
				let Mark = Preview::Cell(Id);
				let Ring = Selected && C.focus == Focus::Grid;
				let index = C.index.clone();
				let Key = if grid.recent(Pos) { "emoji-recent" } else { "emoji-cell" };
				let Cell = div().id((Key, Id)).absolute().top(px(Top)).left(px(L.inset() + Col as f32 * CELL))
					.size(px(CELL)).flex().items_center().justify_center().cursor_pointer().rounded(radius::MEDIUM)
					.when(Selected, |D| D.bg(P.selection))
					.when(Ring, |D| D.border_2().border_color(P.accent)
						.child(div().absolute().inset_0().rounded(radius::SMALL).border(BORDER).border_color(P.card_bg)))
					.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
					.child(div().font_family("Segoe UI Emoji").text_size(px(24.)).line_height(px(32.))
						.whitespace_nowrap().child(C.index.entries()[Id].sequence.to_string()))
					.on_mouse_move(Cx.listener(move |v, _: &MouseMoveEvent, _, Cx| v.preview(Mark, true, Cx)))
					.on_hover(Cx.listener(move |v, On: &bool, _, Cx| {
						if !*On {
							v.preview(Mark, false, Cx);
						}
					}))
					.tooltip(move |_, Cx| {
						let Name = index.words(Id).map_or("", |(Words, _)| Words.name);
						tooltip::text(Name.to_owned(), Cx)
					})
					.on_click(Cx.listener(move |v, _, _, Cx| {
						if v.content.as_ref().is_some_and(|C| C.generation == Generation && C.query.revision == Revision
							&& Pos < C.grid.ids.len() && C.choice(Pos) == Id) {
							v.choose(Id, Cx);
						}
					}));
				Viewport = Viewport.child(Cell);
			}
		}
		let Full = grid.rows.last().map_or(0., |R| R.y + CELL);
		if L.inset() >= 4. && let Some(Bar) = vertical_indicator(px(L.viewport()), px(Full), px(grid.scroll), px(18.), P.text_secondary) {
			Viewport = Viewport.child(Bar.right(BORDER));
		}
		let Current = match C.focus {
			Focus::Tabs => Preview::Empty,
			Focus::Tone => Preview::Tone,
			Focus::Picker(tone) => Preview::Sample(tone),
			Focus::ClearRecent => Preview::ClearRecent,
			Focus::Action if Searching => Preview::Clear,
			Focus::Action => Preview::Category(Active),
			_ if grid.ids.is_empty() => Preview::Empty,
			_ => Preview::Cell(C.choice(grid.selected)),
		};
		let Name = match C.hover.unwrap_or(Current) {
			Preview::Category(I) => Groups.get(I).map_or("", |Group| Group.1),
			Preview::Clear => t!("Emoji aramasını temizle"),
			Preview::ClearRecent => t!("Son kullanılan emojileri temizle"),
			Preview::Tone => t!("Cilt tonu"),
			Preview::Sample(tone) => tones[tone as usize].1,
			Preview::Empty if C.focus == Focus::Tabs => t!("Emoji"),
			Preview::Empty => "",
			Preview::Cell(Id) => C.index.words(Id).map_or("", |(Words, _)| Words.name),
		};
		let Footer = div().w_full().h(px(FOOT)).flex_shrink_0().px(space::MD).border_t(BORDER).border_color(P.divider)
			.flex().items_center().overflow_hidden();
		let Footer = if Searching && !C.query.running && grid.ids.is_empty() && !Picking
			&& C.focus != Focus::Tone && C.hover != Some(Preview::Tone) {
			Footer.id("emoji-reset").justify_center().cursor_pointer().rounded(radius::MEDIUM)
				.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
				.child(div().truncate().font_weight(FontWeight::MEDIUM).child(t!("Emoji aramasını temizle")))
				.on_click(Cx.listener(|v, _, _, Cx| v.clear(Cx))).into_any_element()
		} else {
			Footer.child(div().w_full().line_height(px(17.)).line_clamp(2).text_ellipsis().child(Name.to_owned())).into_any_element()
		};
		v_flex().flex_1().min_h_0().w_full().child(search).child(Strip).child(Viewport).child(Footer).into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::Focus::*;
	use super::{move_tone, ClipKey};

	#[test]
	fn tab_and_shift_tab_skip_a_grid_without_choices() {
		for (Searching, Cells, Recent, Stops) in [
			(false, true, false, vec![Tabs, Field, Tone, Action, Grid]),
			(false, true, true, vec![Tabs, Field, Tone, Action, ClearRecent, Grid]),
			(true, true, false, vec![Tabs, Field, Action, Tone, Grid]),
			(true, false, false, vec![Tabs, Field, Action, Tone]),
		] {
			for (I, &Stop) in Stops.iter().enumerate() {
				let Next = Stops[(I + 1) % Stops.len()];
				assert!(Stop.cycle(false, Searching, Cells, Recent) == Next);
				assert!(Next.cycle(true, Searching, Cells, Recent) == Stop);
			}
		}
	}

	#[test]
	fn picker_clamps_at_the_edges_and_mirrors_horizontal_arrows() {

		assert_eq!(move_tone(0, ClipKey::Left, false), 0);
		assert_eq!(move_tone(5, ClipKey::Right, false), 5);
		assert_eq!(move_tone(1, ClipKey::Left, true), 2);
		assert_eq!(move_tone(1, ClipKey::Right, true), 0);
		assert_eq!(move_tone(1, ClipKey::End, true), 5);
		assert_eq!(move_tone(4, ClipKey::Home, false), 0);

	}
}
