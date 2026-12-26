use super::*;
use crate::clip_panel::{self as clip, Edit, Status, ROW_H, Row};

#[derive(Clone, Copy, PartialEq)]
enum Stop { List, Pin, Delete, Clear, Action }

pub(super) struct Clipboard {
	rows: Vec<Row>,
	selected: usize,
	top: usize,
	page: usize,
	scroll: f32,
	focus: Stop,
	status: Status,
	revision: u64,
	pending: bool,
}

fn page(Layout: Layout) -> usize {
	clip::page_size(Layout.height - 2. * PAD - HEAD - TITLE)
}

impl Clipboard {
	pub(super) fn new(Layout: Layout, Cx: &App) -> Self {

		let mut List = Self {
			rows: Vec::new(), selected: 0, top: 0, page: page(Layout), scroll: 0.,
			focus: Stop::List, status: clip::status(Cx), revision: 0, pending: false,
		};
		List.enter();
		List

	}

	pub(super) fn enter(&mut self) {
		self.focus = if self.action().is_some() { Stop::Action } else { Stop::List };
	}

	fn action(&self) -> Option<&'static str> {
		match self.status {
			Status::Off | Status::Unavailable => Some(t!("Ayarları aç")),
			Status::Failed => Some(t!("Yeniden dene")),
			_ => None,
		}
	}

	fn range(&self) -> std::ops::Range<usize> {
		clip::visible_rows(self.selected, self.rows.len(), self.page, self.top)
	}

	fn refresh(&mut self, Rows: Vec<Row>) {

		let Id = self.rows.get(self.selected).map(|R| R.id);
		let Ids: Vec<_> = Rows.iter().map(|R| R.id).collect();
		self.selected = clip::selected_index(&Ids, Id, self.selected);
		self.rows = Rows;
		self.top = self.range().start;
		if self.rows.is_empty() || self.focus == Stop::Clear && self.rows.iter().all(|R| R.pinned) {
			self.enter();
		}

	}

	pub(super) fn resize(&mut self, Layout: Layout) {

		self.page = page(Layout);
		self.top = self.range().start;

	}

	fn cycle(&mut self, Tabs: &mut bool, Back: bool) {

		let mut Stops = vec![None];
		if self.action().is_some() {
			Stops.push(Some(Stop::Action));
		} else if !self.rows.is_empty() {
			if self.rows.iter().any(|R| !R.pinned) { Stops.push(Some(Stop::Clear)); }
			Stops.extend([Some(Stop::List), Some(Stop::Pin), Some(Stop::Delete)]);
		}
		let I = Stops.iter().position(|&S| S == (!*Tabs).then_some(self.focus)).unwrap_or(0);
		let Next = Stops[(I + if Back { Stops.len() - 1 } else { 1 }) % Stops.len()];
		*Tabs = Next.is_none();
		if let Some(stop) = Next { self.focus = stop; }

	}
}

impl Panel {
	pub(in crate::emoji_panel) fn refresh_clipboard(&mut self, Cx: &mut Context<Self>) {

		let Some(Pages) = &mut self.pages else { return };
		let c = &mut Pages.clipboard;
		let status = clip::status(Cx);
		if status != c.status {
			c.status = status;
			c.enter();
			Cx.notify();
		}
		let Revision = clip::revision(Cx);
		if c.pending || c.revision == Revision || status != Status::Ready { return; }
		let Some(Rows) = clip::snapshot(Cx) else { return };
		let Generation = Pages.generation;
		c.pending = true;
		Cx.spawn(async move |This, Cx| {
			let Rows = Rows.await;
			let _ = This.update(Cx, |V, Cx| {
				let Some(P) = V.pages.as_mut().filter(|P| P.generation == Generation && P.opening) else { return };
				let c = &mut P.clipboard;
				c.pending = false;
				if Revision == clip::revision(Cx) {
					c.revision = Revision;
					c.refresh(Rows);
				}
				Cx.notify();
			});
		}).detach();

	}

	fn clip_edit(&self, Generation: u64, edit: Edit, Cx: &App) {
		if self.pages.as_ref().is_some_and(|P| P.generation == Generation && P.opening && P.tab == Tab::Clipboard) {
			clip::edit(edit, Cx);
		}
	}

	fn clip_action(&mut self, Cx: &mut Context<Self>) {

		let Some(P) = self.pages.as_ref().filter(|P| P.tab == Tab::Clipboard && P.opening) else { return };
		let Generation = P.generation;
		match P.clipboard.status {
			Status::Off | Status::Unavailable => Cx.defer(move |Cx| host::settings(Generation, Cx)),
			Status::Failed => {
				clip::sync(Cx);
				self.refresh_clipboard(Cx);
			}
			_ => {}
		}

	}

	pub(super) fn clip_key(&mut self, Stroke: Stroke, Cx: &mut Context<Self>) {

		let Some(P) = &mut self.pages else { return };
		let Generation = P.generation;
		let c = &mut P.clipboard;
		match Stroke {
			Stroke::BackTab | Stroke::Nav(ClipKey::Tab) => c.cycle(&mut P.tabs, matches!(Stroke, Stroke::BackTab)),
			Stroke::Nav(ClipKey::Enter) if c.focus == Stop::Action => self.clip_action(Cx),
			Stroke::Nav(Key) if !c.rows.is_empty() => {
				let Id = c.rows[c.selected].id;
				match Key {
					ClipKey::Delete => clip::edit(Edit::Delete(Id), Cx),
					ClipKey::Enter => match c.focus {
						Stop::Pin => clip::edit(Edit::Pin(Id), Cx),
						Stop::Delete => clip::edit(Edit::Delete(Id), Cx),
						Stop::Clear => clip::edit(Edit::Clear, Cx),
						Stop::List => Cx.defer(move |Cx| host::choose(Generation, Tab::Clipboard, host::Choice::Clipboard(Id), Cx)),
						Stop::Action => {}
					},
					_ => {
						c.focus = Stop::List;
						c.selected = clip::move_selection(c.selected, c.rows.len(), Key, c.page);
						c.top = c.range().start;
					}
				}
			}
			_ => {}
		}
		Cx.notify();

	}

	pub(super) fn clip_page(&self, Pages: &Pages, Palette: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let P = *Palette;
		let c = &Pages.clipboard;
		let Generation = Pages.generation;
		let Focused = |stop| !Pages.tabs && c.focus == stop;
		let mut Body = v_flex().w_full().flex_1().min_h_0().overflow_hidden();
		if c.rows.is_empty() {
			let (Title, Hint) = match c.status {
				Status::Off => (t!("Pano geçmişi kapalı"), t!("Kopyaladıklarınızı burada görmek için Ayarlar’dan pano geçmişini açın.")),
				Status::Unavailable => (t!("Pano geçmişi kullanılamıyor"), t!("Windows tuşuyla foldwick Başlat menüsünü açmayı etkinleştirin.")),
				Status::Failed => (t!("Pano geçmişi başlatılamadı"), t!("Yeniden deneyin.")),
				Status::Ready if c.revision != 0 => (t!("Henüz kopyalanan bir şey yok"), t!("Metin, dosya veya resim kopyalamak için Ctrl+C’ye basın.")),
				_ => (t!("Pano geçmişi yükleniyor…"), ""),
			};
			return Body.items_center().justify_center().gap(space::SM).px(space::MD).text_center()
				.when(Pages.layout.height > 300., |D| D.child(Icon::new(L::ClipboardPaste).size(px(26.)).text_color(P.text_secondary)))
				.child(div().font_weight(FontWeight::SEMIBOLD).child(Title))
				.child(div().text_color(P.text_secondary).child(Hint))
				.when_some(c.action(), |D, action| D.child(div().id("clip-settings").mt(space::BADGE_X).h(px(32.)).px(space::MD)
					.rounded(radius::MEDIUM).flex().items_center().cursor_pointer().bg(P.selection)
					.when(Focused(Stop::Action), |D| D.border_2().border_color(P.accent))
					.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed)).child(action)
					.on_click(Cx.listener(|V, _, _, Cx| V.clip_action(Cx)))))
				.into_any_element();
		}
		let Clear = div().id("clip-clear").h(px(TITLE)).px(space::SM).rounded(radius::SMALL).flex().items_center().cursor_pointer()
			.when(Focused(Stop::Clear), |D| D.border_2().border_color(P.accent))
			.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
			.child(div().truncate().child(t!("Tümünü temizle")))
			.tooltip(|_, Cx| tooltip::label(t!("Sabitlenenler kalır"), Cx))
			.on_click(Cx.listener(move |V, _, _, Cx| V.clip_edit(Generation, Edit::Clear, Cx)));
		Body = Body.child(h_flex().w_full().h(px(TITLE)).flex_none().px(space::BADGE_X).items_center().justify_between()
			.child(div().min_w_0().truncate().text_color(P.text_secondary).child(format!("{} · {}", t!("Pano geçmişi"), c.rows.len())))
			.when(c.rows.iter().any(|R| !R.pinned), |D| D.child(Clear)));
		let mut List = v_flex().id("clip-list").w_full().relative()
			.on_scroll(Cx.listener(|V, E: &ScrollEvent, _, Cx| {
				let Some(P) = &mut V.pages else { return };
				let c = &mut P.clipboard;
				c.scroll -= f32::from(E.delta.pixel_delta(px(ROW_H)).y);
				let Steps = (c.scroll / ROW_H) as isize;
				if Steps == 0 || c.rows.is_empty() { return; }
				c.scroll %= ROW_H;
				c.top = c.top.saturating_add_signed(Steps).min(c.rows.len().saturating_sub(c.page));
				c.selected = c.selected.clamp(c.top, c.top + c.page - 1);
				c.focus = Stop::List;
				P.tabs = false;
				Cx.notify();
			}));
		for I in c.range() {
			let row = &c.rows[I];
			let Id = row.id;
			let Selected = I == c.selected;
			let (Icon, Label) = match &row.shown {
				clip::Preview::Text(S) => (L::FileText, S.clone()),
				clip::Preview::File(N) => (L::File, N.clone()),
				clip::Preview::Files(N) => (L::Files, t!("{n} dosya").replace("{n}", &N.to_string())),
				clip::Preview::Image(Some((W, H))) => (L::Image, t!("Resim {w} x {h}").replace("{w}", &W.to_string()).replace("{h}", &H.to_string())),
				clip::Preview::Image(None) => (L::Image, t!("Resim").to_owned()),
			};
			let Small = |Name: &'static str, Icon: L, Hint: &'static str, stop: Stop, edit: Edit, Cx: &mut Context<Self>| {
				let Color = if stop == Stop::Pin && row.pinned { P.accent } else { P.text_secondary };
				div().id((Name, Id as usize)).size(px(28.)).flex_none().flex().items_center().justify_center().rounded(radius::SMALL)
					.when(Selected && Focused(stop), |D| D.border_2().border_color(P.accent))
					.hover(move |S| S.bg(P.pressed)).child(Icon::new(Icon).size(icon::SM).text_color(Color))
					.tooltip(move |_, Cx| tooltip::label(Hint, Cx))
					.on_click(Cx.listener(move |V, _, _, Cx| {
						Cx.stop_propagation();
						V.clip_edit(Generation, edit, Cx);
					}))
			};
			let (pin, Hint) = if row.pinned { (L::PinOff, t!("Sabitlemeyi kaldır")) } else { (L::Pin, t!("Sabitle")) };
			List = List.child(h_flex().id(("clip-row", Id as usize)).w_full().h(px(ROW_H)).flex_none().px(space::SM).gap(space::XS)
				.items_center().rounded(radius::MEDIUM).cursor_pointer()
				.when(Selected, |D| D.bg(P.selection))
				.when(Selected && Focused(Stop::List), |D| D.border_2().border_color(P.accent))
				.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
				.child(match row.thumb.clone() {
					Some(T) => img(T).flex_none().w(px(64.)).h(px(36.)).object_fit(ObjectFit::Contain).rounded(radius::SMALL).into_any_element(),
					None => Icon::new(Icon).size(icon::MD).text_color(P.text_secondary).into_any_element(),
				})
				.child(div().flex_1().min_w_0().truncate().child(Label))
				.child(Small("clip-pin", pin, Hint, Stop::Pin, Edit::Pin(Id), Cx))
				.child(Small("clip-delete", L::X, t!("Sil"), Stop::Delete, Edit::Delete(Id), Cx))
				.on_click(Cx.listener(move |_, _, _, Cx| Cx.defer(move |Cx| host::choose(Generation, Tab::Clipboard, host::Choice::Clipboard(Id), Cx)))));
		}
		let Bar = vertical_indicator(px(ROW_H * c.page as f32), px(ROW_H * c.rows.len() as f32),
			px(ROW_H * c.top as f32), px(0.), P.text_secondary);
		Body.child(List.children(Bar)).into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{Clipboard, Row, Status, Stop, clip};

	fn list(status: Status) -> Clipboard {

		let mut c = Clipboard {
			rows: vec![], selected: 0, top: 0, page: 2, scroll: 0.,
			focus: Stop::List, status, revision: 0, pending: false,
		};
		c.enter();
		c

	}

	fn rows(Ids: &[u64]) -> Vec<Row> {
		Ids.iter().map(|&Id| Row { id: Id, pinned: Id == 1, shown: clip::Preview::Text(Id.to_string()), thumb: None }).collect()
	}

	#[test]
	fn a_copy_keeps_the_same_entry_visible_and_clear_leaves_a_pinned_entry() {

		let mut c = list(Status::Ready);
		c.refresh(rows(&[1, 3, 2]));
		c.selected = 1;
		c.refresh(rows(&[1, 4, 3, 2]));
		assert_eq!(c.rows[c.selected].id, 3);
		assert_eq!(c.range(), 1..3);
		c.focus = Stop::Clear;
		c.refresh(rows(&[1]));
		assert_eq!(c.rows[c.selected].id, 1);
		assert!(c.focus == Stop::List);
		let mut Tabs = true;
		c.cycle(&mut Tabs, false);
		assert!(!Tabs && c.focus == Stop::List);

	}

	#[test]
	fn tab_walks_only_available_actions_in_both_directions() {

		let mut Tabs = true;
		let mut c = list(Status::Ready);
		c.refresh(rows(&[2]));
		for stop in [Stop::Clear, Stop::List, Stop::Pin, Stop::Delete] {
			c.cycle(&mut Tabs, false);
			assert!(!Tabs && c.focus == stop);
		}
		c.cycle(&mut Tabs, false);
		assert!(Tabs);
		c.cycle(&mut Tabs, true);
		assert!(!Tabs && c.focus == Stop::Delete);
		c.refresh(vec![]);
		c.cycle(&mut Tabs, false);
		assert!(Tabs);
		for status in [Status::Off, Status::Failed, Status::Unavailable] {
			let mut c = list(status);
			c.cycle(&mut Tabs, false);
			assert!(!Tabs && c.focus == Stop::Action);
			c.cycle(&mut Tabs, true);
			assert!(Tabs);
		}

	}
}
