use std::cell::Cell;
use std::rc::Rc;

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::folder_view::{FolderView, GridStyle, ViewMode};
use crate::t;
use crate::theme::{self, Palette};

pub fn open(View: WeakEntity<FolderView>, Dual: bool, Shelf: bool, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) {

	let Owner = Window.window_handle();
	let Dual = Rc::new(Cell::new(Dual));
	let Shelf = Rc::new(Cell::new(Shelf));
	let Body: crate::flyout::Body = Rc::new(move |P, Window, Cx| {
		let Some(V) = View.upgrade() else { return div().into_any_element() };
		render(&V, Owner, Dual.clone(), Shelf.clone(), P, Window, Cx)
	});
	let ExplorerStyle = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
	crate::flyout::toggle("layout", Pos, 476.0f32, Body, ExplorerStyle, Window, Cx);

}

fn section(P: &Palette, Title: &str) -> Div {
	div().px_4().pt_3().pb_2().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(P.text).child(Title.to_string())
}

fn divider(P: &Palette) -> Div {
	div().mt_2().h(px(1.)).w_full().bg(P.divider)
}

fn render(V: &Entity<FolderView>, Owner: AnyWindowHandle, Dual: Rc<Cell<bool>>, Shelf: Rc<Cell<bool>>, P: &Palette, _window: &mut Window, Cx: &mut App) -> AnyElement {

	let (Mode, Style, Size, Hidden, Compared, Subfolders) = {
		let R = V.read(Cx);
		(R.view_mode, R.grid_style, R.layout_size(), R.filter.show_hidden, R.is_compared(), R.compare_subfolders())
	};
	let S = Cx.global::<crate::settings::Settings>().clone();
	let Weak = V.downgrade();

	let Tile = |Id: &'static str, icon: L, Label: &str, M: ViewMode, St: GridStyle| {
		let On = Mode == M && (M != ViewMode::Grid || Style == St);
		let W = Weak.clone();
		v_flex()
			.id(Id)
			.w(px(68.))
			.h(px(68.))
			.gap_1()
			.items_center()
			.justify_center()
			.rounded(theme::RADIUS)
			.text_xs()
			.when(On, |D| D.bg(P.accent).text_color(P.accent_text))
			.when(!On, |D| D.bg(P.hover).hover(|S| S.bg(P.pressed)))
			.child(Icon::new(icon).size(icon::XL))
			.child(Label.to_string())
			.on_click(move |_, window, Cx| {
				let _ = W.update(Cx, |V, Cx| V.set_layout(M, St, Cx));
				window.refresh();
			})
	};
	let Tiles = h_flex()
		.px_4()
		.gap_2()
		.justify_between()
		.child(Tile("lt-details", L::List, t!("Ayrıntılar"), ViewMode::Details, GridStyle::Tiles))
		.child(Tile("lt-list", L::TextAlignJustify, t!("Liste"), ViewMode::Grid, GridStyle::List))
		.child(Tile("lt-cards", L::LayoutList, t!("Kartlar"), ViewMode::Grid, GridStyle::Cards))
		.child(Tile("lt-grid", L::LayoutGrid, t!("Izgara"), ViewMode::Grid, GridStyle::Tiles))
		.child(Tile("lt-photos", L::Images, t!("Fotoğraflar"), ViewMode::Grid, GridStyle::Photos))
		.child(Tile("lt-cols", L::Columns3, t!("Sütunlar"), ViewMode::Columns, GridStyle::Tiles));

	let Enabled = Size.is_some();
	let StopsCount = FolderView::size_stops(Mode, Style).max(2);
	let MaxStop = StopsCount - 1;
	let Cur = Size.unwrap_or(1).min(MaxStop as u8) as usize;
	let Frac = Cur as f32 / MaxStop as f32;
	let TrackColor = if Enabled { P.accent } else { P.text_tertiary };
	let mut StopRow = h_flex().absolute().inset_0();
	for I in 0..StopsCount {
		let W = Weak.clone();
		StopRow = StopRow.child(
			div()
				.id(("lt-stop", I))
				.flex_1()
				.h_full()
				.when(Enabled, |D| D.cursor_pointer())
				.on_click(move |_, window, Cx| {
					let _ = W.update(Cx, |V, Cx| V.set_layout_size(stop_value(I), Cx));
					window.refresh();
				}),
		);
	}
	let Slider = div()
		.relative()
		.mx_4()
		.h(px(24.))
		.child(
			div()
				.absolute()
				.left(px(KNOB_R))
				.right(px(KNOB_R))
				.top(px(10.))
				.h(px(4.))
				.rounded_full()
				.bg(P.pressed)
				.child(div().h_full().rounded_full().bg(TrackColor).w(relative(Frac))),
		)
		.child(
			div()
				.absolute()
				.top(px(3.))
				.left(px(knob_left(Frac)))
				.size(px(18.0f32))
				.rounded_full()
				.bg(P.card_bg)
				.border_1()
				.border_color(P.border)
				.child(div().m(px(4.)).size(px(8.)).rounded_full().bg(TrackColor)),
		)
		.child(StopRow);
	let SizeIcons = div()
		.relative()
		.mx_4()
		.mt_1()
		.h(px(MAX_ICON_SIZE))
		.text_color(if Enabled { P.text_secondary } else { P.text_tertiary })
		.children(size_stop_specs(StopsCount).into_iter().enumerate().map(|(I, (CenterX, IconSize))| {
			let W = Weak.clone();
			div()
				.id(("lt-size-icon", I))
				.absolute()
				.left(px(CenterX - IconSize / 2.))
				.top(px((MAX_ICON_SIZE - IconSize) / 2.))
				.text_color(if stop_selected(I, Cur, Enabled) {
					P.accent
				} else if Enabled {
					P.text_secondary
				} else {
					P.text_tertiary
				})
				.when(Enabled, |D| D.cursor_pointer())
				.on_click(move |_, window, Cx| {
					let _ = W.update(Cx, |V, Cx| V.set_layout_size(stop_value(I), Cx));
					window.refresh();
				})
				.child(
					Icon::new(if Mode == ViewMode::Details { L::Rows3 } else { L::Image })
						.size(px(IconSize)),
				)
		}));

	let Row = |Label: &str, Control: AnyElement| {
		h_flex().px_4().h(px(44.)).items_center().child(div().flex_1().text_sm().child(Label.to_string())).child(Control)
	};
	let WHidden = Weak.clone();
	let Ext = S.show_extensions;
	let Thumbs = S.show_thumbnails;
	let Adaptive = S.default_view == crate::settings::DefaultView::Adaptive;
	let (D, Sh) = (Dual.get(), Shelf.get());
	let Dual2 = Dual.clone();
	let Shelf2 = Shelf.clone();
	let ColumnsFirst = S.list_columns_first;
	let ListShown = Mode == ViewMode::Grid && Style == GridStyle::List;
	let TilesShown = Mode == ViewMode::Grid && Style == GridStyle::Tiles;
	let VideosShown = Mode == ViewMode::Grid && Style != GridStyle::List;
	let (NameLines, SizeLine, Flip) = (S.tile_name_lines.clamp(2, 4), S.tile_size_line, S.tile_flip);
	let Pinned = |Key: &str| crate::toolbar_layout::view_item_pinned(S.show_toolbar, &S.toolbar_extra, Key);

	v_flex()
		.w_full()
		.pb_2()
		.child(section(P, t!("Sayfa düzeni")))
		.child(Tiles)
		.child(divider(P))
		.child(section(P, t!("Boyut")).when(!Enabled, |D| D.text_color(P.text_tertiary)))
		.child(Slider)
		.child(SizeIcons)
		.child(divider(P))
		.when(!Pinned("hidden"), |El| {
			El.child(Row(
				t!("Gizli öğeler"),
				crate::settings_view::switch("lt-hidden", P, Hidden, move |window, Cx| {
					let _ = WHidden.update(Cx, |V, Cx| V.toggle_hidden(Cx));
					window.refresh();
				}),
			))
		})
		.when(!Pinned("extensions"), |El| {
			El.child(Row(
				t!("Dosya uzantıları"),
				crate::settings_view::switch("lt-ext", P, Ext, move |window, Cx| {
					crate::settings::update(Cx, |S| S.show_extensions = !Ext);
					window.refresh();
				}),
			))
		})
		.child(Row(
			t!("Küçük resimler"),
			crate::settings_view::switch("lt-thumbs", P, Thumbs, move |window, Cx| {
				crate::settings::update(Cx, |S| S.show_thumbnails = !Thumbs);
				window.refresh();
			}),
		))
		.when(ListShown, |D| {
			D.child(Row(
				t!("Listeyi sütun sütun doldur"),
				crate::settings_view::switch("lt-colfirst", P, ColumnsFirst, move |window, Cx| {
					crate::settings::update(Cx, |S| S.list_columns_first = !ColumnsFirst);
					window.refresh();
				}),
			))
		})
		.when(TilesShown, |D| {
			D.child(Row(t!("Izgarada ad satırları"), name_lines_choice(P, NameLines))).child(Row(
				t!("Izgarada adın altında boyut"),
				crate::settings_view::switch("lt-size-line", P, SizeLine, move |window, Cx| {
					crate::settings::update(Cx, |S| S.tile_size_line = !SizeLine);
					window.refresh();
				}),
			))
		})
		.when(VideosShown && Thumbs, |D| {
			D.child(Row(
				t!("Videoların üzerinde kaydırarak gezin"),
				crate::settings_view::switch("lt-flip", P, Flip, move |window, Cx| {
					crate::settings::update(Cx, |S| S.tile_flip = !Flip);
					window.refresh();
				}),
			))
		})
		.child(Row(
			t!("Uyarlanabilir düzen"),
			crate::settings_view::switch("lt-adaptive", P, Adaptive, move |window, Cx| {
				crate::settings::update(Cx, |S| {
					S.default_view = if Adaptive { crate::settings::DefaultView::Details } else { crate::settings::DefaultView::Adaptive }
				});
				window.refresh();
			}),
		))
		.when(!Pinned("dual"), |El| {
			El.child(Row(
				t!("Çift panel"),
				crate::settings_view::switch("lt-dual", P, D, move |window, Cx| {
					Dual2.set(!Dual2.get());
					let _ = Owner.update(Cx, |_, W, Cx| W.dispatch_action(Box::new(crate::actions::ToggleDualPane), Cx));
					window.refresh();
				}),
			))
		})
		.when(D, |El| {
			El.child(Row(
				t!("Panelleri karşılaştır"),
				crate::settings_view::switch("lt-compare", P, Compared, move |window, Cx| {
					let _ = Owner.update(Cx, |_, W, Cx| W.dispatch_action(Box::new(crate::actions::ComparePanes), Cx));
					window.refresh();
				}),
			))
		})
		.when(D && Compared, |El| {
			El.child(Row(
				t!("Alt klasörleri de karşılaştır"),
				crate::settings_view::switch("lt-compare-sub", P, Subfolders, move |window, Cx| {
					let _ = Owner.update(Cx, |_, W, Cx| W.dispatch_action(Box::new(crate::actions::CompareSubfolders), Cx));
					window.refresh();
				}),
			))
		})
		.when(!Pinned("shelf"), |El| {
			El.child(Row(
				t!("Raf"),
				crate::settings_view::switch("lt-shelf", P, Sh, move |window, Cx| {
					Shelf2.set(!Shelf2.get());
					let _ = Owner.update(Cx, |_, W, Cx| W.dispatch_action(Box::new(crate::actions::ToggleShelf), Cx));
					window.refresh();
				}),
			))
		})
		.into_any_element()

}

fn name_lines_choice(P: &Palette, Now: u8) -> AnyElement {

	let Hover = P.hover;
	let Button = |Lines: u8| {
		let On = Lines == Now;
		div()
			.id(("lt-name-lines", Lines as usize))
			.size(px(28.))
			.flex()
			.items_center()
			.justify_center()
			.rounded(theme::RADIUS_SM)
			.text_sm()
			.when(On, |D| D.bg(P.accent).text_color(P.accent_text))
			.when(!On, |D| D.hover(move |S| S.bg(Hover)))
			.child(Lines.to_string())
			.on_click(move |_, Window, Cx| {
				crate::settings::update(Cx, |S| S.tile_name_lines = Lines);
				Window.refresh();
			})
	};
	h_flex().gap_1().children((2..=4).map(Button)).into_any_element()

}

const SLIDER_TRACK_W: f32 = 476.0f32 - 32.;

const KNOB_R: f32 = 18.0f32 / 2.;
const MIN_ICON_SIZE: f32 = 12.;
const MAX_ICON_SIZE: f32 = 20.;

fn knob_left(Frac: f32) -> f32 {
	Frac.clamp(0., 1.) * (SLIDER_TRACK_W - 18.0f32)
}

fn size_stop_specs(Stops: usize) -> Vec<(f32, f32)> {

	let Stops = Stops.max(2);
	let MaxStop = (Stops - 1) as f32;
	(0..Stops)
		.map(|I| {
			let Frac = I as f32 / MaxStop;
			let CenterX = knob_left(Frac) + KNOB_R;
			let IconSize = MIN_ICON_SIZE + (MAX_ICON_SIZE - MIN_ICON_SIZE) * Frac;
			(CenterX, IconSize)
		})
		.collect()

}

fn stop_value(I: usize) -> u8 {
	I.min(u8::MAX as usize) as u8
}

fn stop_selected(I: usize, Cur: usize, Enabled: bool) -> bool {
	Enabled && I == Cur
}

#[cfg(test)]
mod tests {
	use super::{KNOB_R, MAX_ICON_SIZE, MIN_ICON_SIZE, knob_left, size_stop_specs, stop_selected, stop_value};

	#[test]
	fn stop_icons_match_stop_count_and_align_with_knob_centers() {
		for Stops in [5usize, 8usize] {
			let Specs = size_stop_specs(Stops);
			assert_eq!(Specs.len(), Stops);
			assert!((Specs[0].1 - MIN_ICON_SIZE).abs() < 1e-4);
			assert!((Specs[Stops - 1].1 - MAX_ICON_SIZE).abs() < 1e-4);

			for (I, &(CenterX, IconSize)) in Specs.iter().enumerate() {
				let Frac = I as f32 / (Stops - 1) as f32;
				let KnobCenter = knob_left(Frac) + KNOB_R;
				assert!(
					(CenterX - KnobCenter).abs() < 1e-4,
					"stop {I}/{Stops} icon center {CenterX} != knob center {KnobCenter}"
				);
				if I > 0 {
					assert!(IconSize > Specs[I - 1].1);
					assert!(CenterX > Specs[I - 1].0);
				}
			}
		}
	}

	#[test]
	fn smallest_stop_is_reachable_and_shown_selected() {
		for Stops in [5usize, 8usize] {
			assert_eq!(stop_value(0), 0, "stop 0 of {Stops} must select a size");
			assert_eq!(crate::folder_view::ROW_SIZES[stop_value(0) as usize], 22., "Details row height at stop 0");
			assert_eq!(crate::folder_view::GRID_SIZES[stop_value(0) as usize].0, 76., "Grid tile width at stop 0");
			assert!(stop_selected(0, 0, true), "stop 0 of {Stops} must show as selected at size 0");
			assert!(!stop_selected(1, 0, true));
			assert!(!stop_selected(0, 1, true));
			assert!(!stop_selected(0, 0, false), "a layout without sizes shows no selected stop");
			let Specs = size_stop_specs(Stops);
			assert!((Specs[0].0 - (knob_left(0.) + KNOB_R)).abs() < 1e-4);
			assert!((Specs[0].1 - MIN_ICON_SIZE).abs() < 1e-4);
		}
	}

	#[test]
	fn details_five_stop_sizes_preserve_existing_scale() {

		let Sizes: Vec<f32> = size_stop_specs(5).into_iter().map(|(_, S)| S).collect();
		assert_eq!(Sizes, vec![12., 14., 16., 18., 20.]);

	}
}
