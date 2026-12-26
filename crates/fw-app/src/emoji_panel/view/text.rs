use super::*;

impl Pages {
	fn text_mut(&mut self) -> &mut TextGrid {
		if self.tab == Tab::Kaomoji { &mut self.kaomoji } else { &mut self.symbols }
	}
}

impl Panel {
	pub(super) fn text_key(&mut self, Stroke: Stroke, Cx: &mut Context<Self>) {

		let Some(P) = &mut self.pages else { return };
		let (Generation, Tab) = (P.generation, P.tab);
		match Stroke {
			Stroke::BackTab | Stroke::Nav(ClipKey::Tab) => {
				let Back = Stroke == Stroke::BackTab;
				let Tabs = P.tabs;
				let G = &mut P.text_mut().grid;
				let Next = if Tabs { 0 } else if G.strip { 1 } else { 2 };
				let Next = (Next + if Back { 2 } else { 1 }) % 3;
				G.strip = Next == 1;
				P.tabs = Next == 0;
			}
			Stroke::Nav(Key) => {
				let T = P.text_mut();
				if Key == ClipKey::Enter && !T.grid.strip {
					let Text = T.items[T.grid.selected].clone();
					Cx.defer(move |Cx| host::choose(Generation, Tab, host::Choice::Text(Text, None), Cx));
				} else {
					T.grid.navigate(match (fw_i18n::active().is_rtl(), Key) {
						(true, ClipKey::Left) => ClipKey::Right,
						(true, ClipKey::Right) => ClipKey::Left,
						_ => Key,
					});
				}
			}
			_ => {}
		}
		Cx.notify();

	}

	pub(super) fn text_page(&self, Pages: &Pages, Palette: &Palette, Window: &Window, Cx: &mut Context<Self>) -> AnyElement {

		let P = *Palette;
		let (Tab, Generation) = (Pages.tab, Pages.generation);
		let T = if Tab == Tab::Kaomoji { &Pages.kaomoji } else { &Pages.symbols };
		let G = &T.grid;
		let Font = Cx.global::<fw_ui::Theme>().font_family.clone();
		let L = G.layout;
		let Active = G.active();
		let Width = if T.faces { 160. } else { CELL };
		let Inset = (L.width - 2. * PAD - L.cols as f32 * Width) / 2.;
		let SampleSize = if T.faces { typography::CAPTION.size.to_pixels(Window.rem_size()) } else { px(17.) };
		let mut Strip = h_flex().w_full().h(px(STRIP)).flex_none().items_center().justify_between();
		for (I, Label) in T.names.into_iter().enumerate() {
			let Sample = if T.faces { ["＾ᴗ＾", "♡", "T_T", "ಠ_ಠ", "⊙_⊙", "ᵔᴥᵔ"][I] }
				else { ["…", "±", "→", "€", "α", "◆"][I] };
			Strip = Strip.child(div().id(("text-group", I)).w(px(((L.width - 2. * PAD) / 6.).min(52.))).h(px(32.))
				.flex().items_center().justify_center().rounded(radius::MEDIUM).cursor_pointer()
				.text_size(SampleSize).text_color(P.text_secondary)
				.when(I == Active, |D| D.bg(P.selection).text_color(P.accent))
				.when(I == Active && G.strip, |D| D.border_2().border_color(P.accent))
				.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed)).child(Sample)
				.tooltip(move |_, Cx| tooltip::label(Label, Cx))
				.on_click(Cx.listener(move |V, _, _, Cx| {
					if let Some(P) = V.pages.as_mut().filter(|P| P.tab == Tab && P.generation == Generation) {
						P.tabs = false;
						P.preview = None;
						let G = &mut P.text_mut().grid;
						G.jump(I);
						G.strip = false;
						Cx.notify();
					}
				})));
		}
		let mut Viewport = div().id("text-grid").relative().w_full().h(px(L.viewport())).flex_none().overflow_hidden()
			.on_scroll(Cx.listener(|V, E: &ScrollEvent, _, Cx| {
				if let Some(P) = &mut V.pages {
					P.preview = None;
					let G = &mut P.text_mut().grid;
					G.scroll_to(G.scroll - f32::from(E.delta.pixel_delta(px(CELL)).y));
					Cx.notify();
				}
			}));
		for Row in &G.rows[G.visible()] {
			let Y = Row.y - G.scroll;
			if Row.heading {
				Viewport = Viewport.child(div().absolute().top(px(Y - TITLE)).left(px(Inset) + space::XS.to_pixels(Window.rem_size())).right(space::XS)
					.h(px(TITLE)).flex().items_center().text_color(P.text_secondary)
					.child(div().truncate().font_weight(FontWeight::MEDIUM).child(T.names[Row.group])));
			}
			for Col in 0..Row.len {
				let Id = Row.first + Col;
				let Item = T.items[Id].clone();
				let Size = if T.faces {
					let Size = 15. * crate::settings::text_scale();
					Size * ((Width - 14.) / measure(&Item, px(Size), &Font, Window)).min(1.)
				} else { 21. };
				let Selected = G.selected == Id;
				Viewport = Viewport.child(div().id(("text-item", Id)).absolute().left(px(Inset + Col as f32 * Width)).top(px(Y))
					.w(px(Width)).h(px(CELL)).flex().items_center().justify_center().rounded(radius::MEDIUM).cursor_pointer()
					.when(Selected, |D| D.bg(P.selection))
					.when(Selected && !Pages.tabs && !G.strip, |D| D.border_2().border_color(P.accent))
					.hover(move |S| S.bg(P.hover)).active(move |S| S.bg(P.pressed))
					.child(div().text_size(px(Size)).whitespace_nowrap().child(Item.clone()))
					.on_mouse_move(Cx.listener(move |V, _: &MouseMoveEvent, _, Cx| {
						if let Some(P) = &mut V.pages && P.preview != Some(Id) {
							P.preview = Some(Id);
							Cx.notify();
						}
					}))
					.on_hover(Cx.listener(move |V, On: &bool, _, Cx| {
						if !*On && let Some(P) = &mut V.pages && P.preview == Some(Id) {
							P.preview = None;
							Cx.notify();
						}
					}))
					.on_click(Cx.listener(move |_, _, _, Cx| {
						let Text = Item.clone();
						Cx.defer(move |Cx| host::choose(Generation, Tab, host::Choice::Text(Text, None), Cx));
					})));
			}
		}
		let Item = &T.items[Pages.preview.filter(|&I| I < T.items.len()).unwrap_or(G.selected)];
		let Label = if Pages.tabs { Tab.label().to_owned() }
			else if G.strip { T.names[Active].to_owned() }
			else if T.faces { Item.clone() }
			else { format!("{Item}   U+{:04X}", Item.chars().next().unwrap_or_default() as u32) };
		let Footer = div().h(px(FOOT)).w_full().border_t(BORDER).border_color(P.divider).px(space::MD).flex().items_center()
			.child(div().truncate().child(Label));
		v_flex().w_full().flex_1().min_h_0().child(Strip).child(Viewport).child(Footer).into_any_element()

	}
}
