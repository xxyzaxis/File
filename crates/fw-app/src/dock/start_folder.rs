use fw_ui::scrollbar::Scrollbar;
use fw_win::dock::startdrag as rules;

use super::*;

#[derive(Clone, Debug)]
pub(super) struct PinFolder {
	pub name: String,
	pub apps: Vec<usize>,
}

pub(super) struct OpenFolder {
	pub tile: usize,
	pub name: String,
	pub input: Option<Entity<InputState>>,
	pub scroll: ScrollHandle,
	_sub: Option<Subscription>,
}

pub(super) const FOLDER_COLS: usize = 4;
const FOLDER_PAD: f32 = 16.0;
const FOLDER_HEAD: f32 = 44.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct FolderLayout {
	x: f32,
	y: f32,
	w: f32,
	grid_h: f32,
	scrollable: bool,
}

fn folder_card_layout(ViewW: f32, ViewH: f32, AppCount: usize, FieldInRow: bool) -> FolderLayout {

	let Rows = AppCount.div_ceil(FOLDER_COLS).max(1);
	let W = FOLDER_COLS as f32 * CELL_W + 2.0 * FOLDER_PAD;
	let (TopInset, BottomInset) = if FieldInRow {
		(page::FOOTER_H + page::DIVIDER_H + 12.0f32, 12.0f32)
	} else {
		(page::TOP_PAD + page::SEARCH_H + 12.0f32, page::FOOTER_H + page::DIVIDER_H + 12.0f32)
	};
	let AvailH = (ViewH - TopInset - BottomInset).max(FOLDER_HEAD + page::TILE_H + 2.0 * FOLDER_PAD);
	let MaxRows = ((AvailH - FOLDER_HEAD - 2.0 * FOLDER_PAD) / page::TILE_H).floor().max(1.0) as usize;
	let VisibleRows = Rows.min(MaxRows);
	let GridH = VisibleRows as f32 * page::TILE_H;
	let H = FOLDER_HEAD + GridH + 2.0 * FOLDER_PAD;
	let X = ((ViewW - W) / 2.0).max(8.0);
	let Y = (TopInset + ((ViewH - TopInset - BottomInset - H) / 2.0).max(0.0)).max(8.0);
	FolderLayout { x: X, y: Y, w: W, grid_h: GridH, scrollable: Rows > VisibleRows }

}

impl StartView {
	pub(super) fn folder_at(&self, I: usize) -> Option<&PinFolder> {
		self.pin_folders.get(I).and_then(Option::as_ref)
	}

	pub(super) fn folder_picture(&mut self, Apps: &[usize], Logical: f32, Pal: Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Pad = Logical / 12.0;
		let Gap = Logical / 18.0;
		let Mini = (Logical - 2.0 * Pad - Gap) / 2.0;
		let mut Cells: Vec<AnyElement> = Vec::new();
		for &A in Apps.iter().take(4) {
			if let Some(App) = self.apps.get(A).cloned() {
				Cells.push(div().size(px(Mini)).flex().items_center().justify_center().child(self.app_picture(&App, Mini, Pal, Cx)).into_any_element());
			}
		}
		let mut Rows = v_flex().gap(px(Gap));
		let mut It = Cells.into_iter();
		for _ in 0..2 {
			let mut Line = h_flex().gap(px(Gap)).h(px(Mini));
			for _ in 0..2 {
				Line = Line.child(It.next().unwrap_or_else(|| div().size(px(Mini)).into_any_element()));
			}
			Rows = Rows.child(Line);
		}
		div().size(px(Logical)).p(px(Pad)).rounded(px(Logical / 4.5)).bg(Pal.hover_fill().hsla()).child(Rows).into_any_element()

	}

	pub(super) fn folder_tile(&mut self, I: usize, folder: &PinFolder, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>) -> Stateful<Div> {

		let (Hover, SelFill) = (Pal.hover_fill().hsla(), Theme.selection);
		let Selected = self.spot == Some(Spot::Pin(I));
		let Picture = self.folder_picture(&folder.apps, page::TILE_ICON, Pal, Cx);
		let Name = folder.name.clone();
		let HeldName = folder.name.clone();
		v_flex()
			.id(("pin", I))
			.relative()
			.w(px(self.dims.cell))
			.h(px(page::TILE_H))
			.flex_shrink_0()
			.items_center()
			.pt(px(12.))
			.gap(px(6.))
			.rounded(px(8.))
			.cursor_pointer()
			.when(Selected, |D| D.bg(SelFill).child(theme::selection_pill(&Theme)))
			.when(!Selected, |D| D.hover(move |S| S.bg(Hover)))
			.child(Picture)
			.child(div().w_full().h(px(30.)).px(px(6.)).text_size(px(12.)).line_height(px(15.)).text_center().line_clamp(2).child(Name))
			.on_click(Cx.listener(move |This, _, _, Cx| {
				if This.click_allowed() {
					This.open_folder(I, Cx)
				}
			}))
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
					let Origin = This.tile_origin(I);
					This.drag_press(drag::Picked::Folder { name: HeldName.clone(), slot: I }, Ev.position, Origin, Cx)
				}),
			)

	}

	pub(super) fn open_folder(&mut self, I: usize, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let Some(F) = self.folder_at(I) else { return };
		let Name = F.name.clone();
		self.app_menu = None;
		self.folder = Some(OpenFolder { tile: I, name: Name, input: None, scroll: ScrollHandle::new(), _sub: None });
		Cx.notify();

	}

	pub(super) fn ensure_folder_field(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(F) = self.folder.as_mut() else { return };
		if F.input.is_some() {
			return;
		}
		let Name = F.name.clone();
		let Input = Cx.new(|Cx| InputState::new(Window, Cx).default_value(Name));
		let Sub = Cx.subscribe_in(&Input, Window, |This: &mut Self, _, Ev: &InputEvent, _, Cx| match Ev {
			InputEvent::PressEnter { .. } => This.commit_folder_name(Cx),
			InputEvent::Blur if !crate::fluent_menu::is_open(Cx) => This.commit_folder_name(Cx),
			_ => {}
		});
		F.input = Some(Input);
		F._sub = Some(Sub);

	}

	pub(super) fn commit_folder_name(&mut self, Cx: &mut Context<Self>) {

		let Some(F) = self.folder.as_ref() else { return };
		let Some(Typed) = F.input.as_ref().map(|I| I.read(Cx).value().to_string()) else { return };
		let Old = F.name.clone();
		if !self.pins_loaded || !rules::rename_folder(&mut self.pins.pins, &Old, &Typed) {
			return;
		}
		if let Some(F) = self.folder.as_mut() {
			F.name = Typed.trim().to_string();
		}
		self.rebuild_pin_cells();
		save_pins(self.pins.clone());
		Cx.notify();

	}

	pub(super) fn close_folder(&mut self, Cx: &mut Context<Self>) {
		if self.folder.is_some() {
			if self.held_folder_app().is_some() {
				self.cancel_drag(Cx);
			}
			self.commit_folder_name(Cx);
			self.folder = None;
			self.app_menu = None;
			Cx.notify();
		}
	}

	pub(super) fn commit_folder_reorder(&mut self, FolderTile: usize, From: usize, To: usize, Cx: &mut Context<Self>) {

		if !self.pins_loaded || From == To {
			return;
		}
		let Perm = rules::apply_folder_move(self.pins.pins.len(), &self.pin_places, FolderTile, From, To);
		self.pins.pins = rules::permuted(&self.pins.pins, &Perm);
		self.rebuild_pin_cells();
		save_pins(self.pins.clone());
		Cx.notify();

	}

	pub(super) fn commit_group(&mut self, From: usize, Onto: usize, Cx: &mut Context<Self>) {

		if !self.pins_loaded {
			return;
		}
		let Name = rules::fresh_folder_name(&self.pins.pins, t!("Klasör"));
		let Tiles = self.pin_places.clone();
		if rules::group_onto(&mut self.pins.pins, &Tiles, From, Onto, &Name) {
			self.rebuild_pin_cells();
			save_pins(self.pins.clone());
			self.spot = None;
		}
		Cx.notify();

	}

	pub(super) fn take_out_of_folder(&mut self, App: &AppEntry, Cx: &mut Context<Self>) {

		if !self.live() || !self.pins_loaded {
			return;
		}
		let Some(Pos) = self.pins.pins.iter().position(|P| startpins::same_id(&P.id, &App.id)) else { return };
		rules::take_out_of_folder(&mut self.pins.pins, Pos);
		self.rebuild_pin_cells();
		save_pins(self.pins.clone());
		if self.folder.as_ref().is_some_and(|F| self.folder_at(F.tile).is_none_or(|G| G.name != F.name)) {
			self.folder = None;
		}
		Cx.notify();

	}

	fn folder_app_tile(&mut self, FolderTile: usize, Slot: usize, A: usize, App: &AppEntry, Pal: Palette, Cx: &mut Context<Self>) -> Stateful<Div> {

		let Hover = Pal.hover_fill().hsla();
		let Icon = self.app_picture(App, page::TILE_ICON, Pal, Cx);
		let (A1, A2, A3) = (App.clone(), App.clone(), App.clone());
		v_flex()
			.id(("folder-app", A))
			.w(px(CELL_W))
			.h(px(page::TILE_H))
			.flex_shrink_0()
			.items_center()
			.pt(px(12.))
			.gap(px(6.))
			.rounded(px(8.))
			.cursor_pointer()
			.hover(move |S| S.bg(Hover))
			.child(Icon)
			.child(div().w_full().min_w_0().h(px(30.)).px(px(6.)).text_size(px(12.)).line_height(px(15.)).text_center().overflow_hidden().line_clamp(2).text_ellipsis().child(App.name.clone()))
			.on_click(Cx.listener(move |This, _, _, Cx| {
				if This.click_allowed() {
					This.launch_app(A1.clone(), Cx)
				}
			}))
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
					Cx.stop_propagation();
					let Origin = This.folder_tile_origin(Slot);
					This.drag_press(drag::Picked::FolderApp { app: A3.clone(), folder_tile: FolderTile, slot: Slot }, Ev.position, Origin, Cx)
				}),
			)
			.on_mouse_down(MouseButton::Right, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
				Cx.stop_propagation();
				This.open_menu_in_folder(A2.clone(), Ev.position, Cx)
			}))

	}

	pub(super) fn render_folder(&mut self, Pal: Palette, ViewW: f32, ViewH: f32, Window: &mut Window, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Some(F) = self.folder.as_ref() else { return Vec::new() };
		if !self.query.trim().is_empty() || self.page != Page::Home {
			return Vec::new();
		}
		let FolderTile = F.tile;
		let Scroll = F.scroll.clone();
		let Some(folder) = self.folder_at(FolderTile).cloned() else { return Vec::new() };
		let Input = F.input.clone();
		let (Hover, Border) = (Pal.hover_fill().hsla(), Pal.separator().hsla());
		let Dark = Pal.mix < 0.5;
		let Plain = self.popup.as_ref().is_none_or(|G| G.fallback());
		let Fill = glass_watch::dock_panel_fill(Dark, Plain);
		let Lay = folder_card_layout(ViewW, ViewH, folder.apps.len(), crate::dock::grow_host::field_in_row(Cx));
		let Held = self.held_folder_app().filter(|(T, _)| *T == FolderTile).map(|(_, S)| S);
		let mut GridScroll = v_flex().id("start-folder-apps").w_full().h_full().overflow_y_scroll().track_scroll(&Scroll);
		if let Some(HeldSlot) = Held {
			let Now = crate::dock::backdrop::now_ms();
			if self.sliding(Now) {
				Window.request_animation_frame();
			}
			let mut Stage = div().relative().w_full().h(px(folder.apps.len().div_ceil(FOLDER_COLS).max(1) as f32 * page::TILE_H)).flex_shrink_0();
			if let Some((Col, Row)) = self.folder_landing_cell() {
				Stage = Stage.child(div().absolute().left(px(Col * CELL_W)).top(px(Row * page::TILE_H)).w(px(CELL_W)).h(px(page::TILE_H)).rounded(px(8.)).bg(Hover));
			}
			for (Slot, &A) in folder.apps.iter().enumerate() {
				if Slot == HeldSlot {
					continue;
				}
				let Some(App) = self.apps.get(A).cloned() else { continue };
				let (Col, Row) = self.slide_cell(Slot, Now);
				let Tile = self.folder_app_tile(FolderTile, Slot, A, &App, Pal, Cx);
				Stage = Stage.child(Tile.absolute().left(px(Col * CELL_W)).top(px(Row * page::TILE_H)));
			}
			GridScroll = GridScroll.child(Stage);
		} else {
			for (R, Line) in folder.apps.chunks(FOLDER_COLS).enumerate() {
				let mut Row = h_flex().h(px(page::TILE_H)).flex_shrink_0();
				for (C, &A) in Line.iter().enumerate() {
					let Some(App) = self.apps.get(A).cloned() else { continue };
					let Slot = R * FOLDER_COLS + C;
					Row = Row.child(self.folder_app_tile(FolderTile, Slot, A, &App, Pal, Cx));
				}
				GridScroll = GridScroll.child(Row);
			}
		}
		let Grid = div()
			.relative()
			.w_full()
			.h(px(Lay.grid_h))
			.child(self.folder_grid_probe())
			.child(GridScroll)
			.when(Lay.scrollable && Cx.global::<crate::settings::Settings>().show_scrollbar, |D| {
				D.child(Scrollbar::vertical("start-folder-scrollbar", &Scroll, crate::folder_view::scrollbar_mode()))
			});
		let Close = Cx.listener(|This: &mut Self, _: &MouseDownEvent, _, Cx| {
			Cx.stop_propagation();
			This.close_folder(Cx);
		});
		let CloseR = Cx.listener(|This: &mut Self, _: &MouseDownEvent, _, Cx| {
			Cx.stop_propagation();
			This.close_folder(Cx);
		});
		let Backdrop = div().id("start-folder-backdrop").absolute().inset_0().on_mouse_down(MouseButton::Left, Close).on_mouse_down(MouseButton::Right, CloseR);
		let NameField = match Input {
			Some(I) => div().w(px((Lay.w - 2.0 * FOLDER_PAD).min(260.0))).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(crate::text_menu::input(&I).appearance(false).font_family(fw_ui::theme::system_font(Cx))).into_any_element(),
			None => div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(folder.name.clone()).into_any_element(),
		};
		let Card = v_flex()
			.id("start-folder")
			.absolute()
			.left(px(Lay.x))
			.top(px(Lay.y))
			.w(px(Lay.w))
			.p(px(FOLDER_PAD))
			.rounded(theme::RADIUS)
			.bg(Fill)
			.border_1()
			.border_color(if self.dragging_out_of_folder() { Border.opacity(0.45) } else { Border })
			.shadow_lg()
			.occlude()
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.child(self.folder_card_probe())
			.child(h_flex().h(px(FOLDER_HEAD)).flex_shrink_0().items_center().px(px(12.)).child(NameField))
			.child(Grid);
		vec![Backdrop.into_any_element(), Card.into_any_element()]

	}
}

#[cfg(test)]
mod tests {
	use super::{FOLDER_HEAD, FOLDER_PAD, folder_card_layout, page};

	#[test]
	fn folder_card_stays_between_search_and_footer_and_shows_whole_rows() {

		let Lay = folder_card_layout(page::PANEL_W, page::PANEL_MAX_H, 26, false);
		let SearchBottom = page::TOP_PAD + page::SEARCH_H;
		let FooterTop = page::PANEL_MAX_H - page::FOOTER_H - page::DIVIDER_H;
		let CardH = FOLDER_HEAD + Lay.grid_h + 2.0 * FOLDER_PAD;
		assert!(Lay.y >= SearchBottom, "card must not cover the search field");
		assert!(Lay.y + CardH <= FooterTop, "card must not overlap the footer");
		assert_eq!(Lay.grid_h % page::TILE_H, 0.0, "grid height must be whole rows so no row is clipped in half");
		assert!(Lay.scrollable, "26 apps overflow the visible rows and need a scrollbar");

		let Small = folder_card_layout(page::PANEL_W, page::PANEL_MAX_H, 6, false);
		assert_eq!(Small.grid_h, 2.0 * page::TILE_H);
		assert!(!Small.scrollable);

		let Grown = folder_card_layout(page::PANEL_W, page::PANEL_MAX_H, 26, true);
		assert!(Grown.y >= page::FOOTER_H + page::DIVIDER_H);
		assert_eq!(Grown.grid_h % page::TILE_H, 0.0);

	}
}
