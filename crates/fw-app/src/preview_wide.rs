use super::*;
use fw_core::previewpane::{self as pp, VisualKind};

impl Preview {
	pub(super) fn render_wide(&mut self, Path: PathBuf, E: Entry, Size: (f32, f32), Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		let P = Palette::for_window(Window);
		let Cat = icons::category(&E);
		let Dir = Path.parent().map(Path::to_path_buf).unwrap_or_default();
		let Real = self.real_of(&Path);
		let Pdf = self.own_pdf(Real.as_ref(), &E, P.hover, Cx);
		let Handler = Pdf.is_none() && !self.is_hidden() && Real.is_some() && self.wants_handler(&Path, &E, Cx);
		let Playable = !Handler && self.playable(&Path, &E);
		let Video = matches!(Cat, Category::Video);
		let VideoOn = Playable && Video && !self.is_hidden() && self.player.as_ref().is_some_and(|Pl| Pl.path == Path && Pl.started);

		let Text = self.text.as_ref().filter(|(Tp, _)| *Tp == Path).map(|(_, T)| T.clone());
		let HasExtra = self.extra.as_ref().is_some_and(|(Xp, _)| *Xp == Path);
		let HasBlock = Text.is_some() || HasExtra;
		let Kind = if HasBlock {
			VisualKind::Compact
		} else if Handler || Pdf.is_some() || (Playable && Video) {
			VisualKind::Wide
		} else if Playable {
			VisualKind::Audio
		} else {
			VisualKind::Picture
		};
		let HashEl = self.wide_hash(&Path, &E, &P, Cx);
		let mut Inner = pp::inner(Size.0, Size.1, Kind);
		if HashEl.is_none() {
			if let Some(A) = Inner.actions_w.take() {
				Inner.props_w += A + pp::WIDE_GAP;
			}
		}

		let (HashUnder, HashSide) = if Inner.actions_w.is_some() { (None, HashEl) } else { (HashEl, None) };

		let BarH = if Playable { 36. + 8. } else { 0. };
		let (Vw, Vh) = (Inner.visual_w, (Inner.visual_h - BarH).max(40.));
		let Visual: AnyElement = if VideoOn {
			let Me = Cx.entity().downgrade();
			let Hp = Path.clone();
			div()
				.w(px(Vw))
				.h(px(Vh))
				.flex_shrink_0()
				.rounded(theme::RADIUS)
				.bg(gpui::black())
				.child(
					canvas(
						move |Bounds, Window, Cx| {
							let _ = Me.update(Cx, |Pv, Cx| Pv.place_video(Hp.clone(), Bounds, Window, Cx));
						},
						|_, _, _, _| {},
					)
					.size_full(),
				)
				.into_any_element()
		} else if let Some(Pages) = Pdf {
			div().w(px(Vw)).h(px(Vh)).flex_shrink_0().child(Pages).into_any_element()
		} else if Handler {
			let Me = Cx.entity().downgrade();
			let Hp = Real.unwrap_or_else(|| Path.clone());
			div()
				.w(px(Vw))
				.h(px(Vh))
				.flex_shrink_0()
				.rounded(theme::RADIUS)
				.bg(P.hover)
				.child(
					canvas(
						move |Bounds, Window, Cx| {
							let _ = Me.update(Cx, |Pv, _| Pv.place_host(Hp.clone(), Bounds, Window));
						},
						|_, _, _, _| {},
					)
					.size_full(),
				)
				.into_any_element()
		} else {
			self.hide_host();
			let Thumb = self.thumb_or_hold(&Dir, &E, PREVIEW_PX, Cx);
			let Inside: AnyElement = match Thumb {
				Some(Im) => img(Im).w_full().h_full().object_fit(ObjectFit::Contain).into_any_element(),
				None => Icon::new(icons::icon_for(Cat)).size(px((Vh * 0.5).clamp(32., 72.))).text_color(theme::kind_color(Cat, P.dark)).into_any_element(),
			};
			div()
				.w(px(Vw))
				.h(px(Vh))
				.flex_shrink_0()
				.flex()
				.items_center()
				.justify_center()
				.overflow_hidden()
				.rounded(theme::RADIUS)
				.bg(P.hover)
				.child(Inside)
				.into_any_element()
		};
		let VisualCol = v_flex()
			.w(px(Vw))
			.flex_shrink_0()
			.h_full()
			.gap_2()
			.child(Visual)
			.when(Playable, |C| C.child(self.render_player_bar(&P, Video, Cx)));

		let Rows = self.property_rows(&Path, &E, Cx);
		let InfoW = pp::info_width(Inner.props_w, HasBlock);
		let Plan = pp::property_plan((InfoW - 4.).max(0.), pp::props_avail_h(Inner.props_h, HashUnder.is_some()), Rows.len());
		let Columns = Plan.columns.iter().map(|R| {
			v_flex()
				.w(px(Plan.col_w))
				.flex_shrink_0()
				.gap(px(pp::PROP_GAP))
				.children(Rows[R.clone()].iter().map(|(K, V)| prop_row(&P, K, V.clone())))
		});
		let FullName = SharedString::from(crate::rtl::display_text(&E.name));
		let Cut = pp::name_may_be_cut(E.name.chars().count(), if HasBlock { InfoW } else { Inner.props_w });
		let Info = v_flex()
			.id("pv-wide-info")
			.min_w_0()
			.h_full()
			.gap_1p5()
			.overflow_y_scroll()
			.when(HasBlock, |D| D.w(px(InfoW)).flex_shrink_0())
			.when(!HasBlock, |D| D.flex_1())
			.child(
				div()
					.id("pv-wide-name")
					.h(px(pp::TITLE_H))
					.flex_shrink_0()
					.overflow_hidden()
					.whitespace_nowrap()
					.text_ellipsis()
					.text_sm()
					.font_weight(FontWeight::SEMIBOLD)
					.child(FullName.clone())
					.when(Cut, |D| D.tooltip(move |_, Cx| fw_ui::tooltip::text(&FullName, Cx))),
			)
			.child(h_flex().gap(px(pp::PROP_COL_GAP)).items_start().children(Columns))
			.children(HashUnder);

		let Block: Option<AnyElement> = if let Some(Text) = Text {
			Some(
				div()
					.id("preview-text")
					.flex_1()
					.min_w_0()
					.h_full()
					.overflow_y_scroll()
					.p_2()
					.rounded(theme::RADIUS_SM)
					.bg(P.tile_bg)
					.border_1()
					.border_color(P.border)
					.text_xs()
					.map(|D| match Text {
						PreviewText::Markdown(Doc) => Doc.in_pane(D, Window),
						PreviewText::Plain(T) => D.font_family("Cascadia Mono").text_color(P.text_secondary)
							.child(code_text(&T, self.spans.as_ref().filter(|(Sp, _)| *Sp == Path).map(|(_, S)| S.as_ref()), Window, Cx)),
					})
					.into_any_element(),
			)
		} else {
			self.extra
				.as_ref()
				.filter(|(Xp, _)| *Xp == Path)
				.map(|(_, X)| div().flex_1().min_w_0().h_full().overflow_hidden().child(render_extra_sized(&P, X, true)).into_any_element())
		};

		let Actions = Inner.actions_w.zip(HashSide).map(|(W, El)| v_flex().id("pv-wide-actions").w(px(W)).flex_shrink_0().h_full().overflow_y_scroll().child(El));

		h_flex()
			.id("preview-wide")
			.size_full()
			.p_3()
			.gap_4()
			.items_start()
			.overflow_hidden()
			.child(VisualCol)
			.child(Info)
			.children(Block)
			.children(Actions)
			.into_any_element()

	}

	fn wide_hash(&mut self, Path: &Path, E: &Entry, P: &Palette, Cx: &mut Context<Self>) -> Option<AnyElement> {

		if E.is_dir() || fw_win::sftp::is_sftp(Path) {
			return None;
		}
		let Path2 = Path.to_path_buf();
		Some(
			div()
				.id("hash-btn")
				.px_3()
				.py_1p5()
				.rounded(theme::RADIUS_SM)
				.bg(P.hover)
				.hover(|S| S.bg(P.pressed))
				.cursor_pointer()
				.text_sm()
				.child(t!("Hash hesapla (MD5, SHA…)"))
				.on_click(Cx.listener(move |This, _, _, Cx| crate::properties_view::open_hashes(Path2.clone(), This.images.clone(), Cx)))
				.into_any_element(),
		)

	}
}
