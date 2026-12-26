use std::path::PathBuf;

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::shelf::Shelf;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::fileops::Transfer;

use crate::theme::{self, Palette};

pub enum ShelfEvent {
	Transfer(Transfer, Vec<PathBuf>),
	Reveal(PathBuf),
	Close,
}

impl EventEmitter<ShelfEvent> for ShelfView {}

pub struct ShelfView {
	shelf: Shelf,
	_prune: Option<Task<()>>,
}

impl ShelfView {
	pub fn new(_cx: &mut Context<Self>) -> Self {
		Self { shelf: Shelf::default(), _prune: None }
	}

	pub fn add(&mut self, Paths: Vec<PathBuf>, Cx: &mut Context<Self>) -> usize {

		let N = self.shelf.add(Paths);
		Cx.notify();
		N

	}

	pub fn clear(&mut self, Cx: &mut Context<Self>) {

		self.shelf.clear();
		Cx.notify();

	}

	pub fn prune(&mut self, Cx: &mut Context<Self>) {

		let Items = self.shelf.items().to_vec();
		let Work = Cx.background_spawn(async move { Items.into_iter().filter(|P| !P.exists()).collect::<Vec<_>>() });
		self._prune = Some(Cx.spawn(async move |This, Cx| {
			let Gone = Work.await;
			if !Gone.is_empty() {
				let _ = This.update(Cx, |V, Cx| {
					for G in &Gone {
						V.shelf.remove(G);
					}
					Cx.notify();
				});
			}
		}));

	}

	fn button(Id: &'static str, Label: &'static str, icon: L, P: &Palette, Primary: bool) -> Stateful<Div> {
		h_flex()
			.id(Id)
			.gap_1()
			.items_center()
			.px_2()
			.py_1()
			.rounded(theme::RADIUS_SM)
			.text_xs()
			.cursor_pointer()
			.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text))
			.when(!Primary, |D| D.bg(P.hover).hover(|s| s.bg(P.pressed)))
			.child(Icon::new(icon).size(icon::XS))
			.child(Label)
	}
}

impl Render for ShelfView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Items = self.shelf.items().to_vec();
		let empty = Items.is_empty();

		let Header = h_flex()
			.items_center()
			.justify_between()
			.child(
				h_flex()
					.gap_1p5()
					.items_center()
					.child(Icon::new(L::Inbox).size(icon::SM).text_color(P.accent))
					.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(crate::t!("Raf")))
					.when(!empty, |D| D.child(div().text_xs().text_color(P.text_tertiary).child(format!("{}", Items.len())))),
			)
			.child(
				div()
					.id("shelf-close")
					.size(px(22.))
					.flex()
					.items_center()
					.justify_center()
					.rounded(theme::RADIUS_SM)
					.cursor_pointer()
					.hover(|s| s.bg(P.hover))
					.child(Icon::new(L::X).size(icon::XS))
					.on_click(Cx.listener(|_, _, _, Cx| Cx.emit(ShelfEvent::Close))),
			);

		let Body: AnyElement = if empty {
			div()
				.flex_1()
				.flex()
				.items_center()
				.justify_center()
				.px_4()
				.text_xs()
				.text_center()
				.text_color(P.text_tertiary)
				.child(
					div()
						.w_full()
						.min_w_0()
						.whitespace_normal()
						.child(crate::t!("Öğeleri sağ tık → \"Rafa ekle\" (Ctrl+Shift+S) ile buraya toplayın, sonra hepsini istediğiniz klasöre kopyalayın veya taşıyın.")),
				)
				.into_any_element()
		} else {
			let mut List = v_flex().id("shelf-list").flex_1().overflow_y_scroll().gap_0p5();
			for (I, Path) in Items.iter().enumerate() {
				let Name = fw_core::history::display_name(Path);
				let Parent = Path.parent().map(fw_core::history::display_name).unwrap_or_default();
				let IsDirGuess = Path.extension().is_none();
				let Reveal = Path.clone();
				let Remove = Path.clone();
				List = List.child(
					h_flex()
						.id(("shelf-item", I))
						.group("shelf-row")
						.gap_2()
						.items_center()
						.px_2()
						.py_1()
						.rounded(theme::RADIUS_SM)
						.hover(|s| s.bg(P.hover))
						.cursor_pointer()
						.on_click(Cx.listener(move |_, Ev: &ClickEvent, _, Cx| {
							if Ev.click_count() >= 2 {
								Cx.emit(ShelfEvent::Reveal(Reveal.clone()));
							}
						}))
						.child(
							Icon::new(if IsDirGuess { L::Folder } else { L::File })
								.size(icon::MD)
								.text_color(if IsDirGuess { P.accent } else { P.text_secondary }),
						)
						.child(
							v_flex()
								.flex_1()
								.min_w_0()
								.child(div().text_xs().overflow_hidden().text_ellipsis().whitespace_nowrap().child(crate::rtl::display_text(&Name)))
								.child(
									div()
										.text_xs()
										.text_color(P.text_tertiary)
										.overflow_hidden()
										.text_ellipsis()
										.whitespace_nowrap()
										.child(crate::rtl::display_text(&Parent)),
								),
						)
						.child(
							div()
								.id(("shelf-rm", I))
								.invisible()
								.group_hover("shelf-row", |s| s.visible())
								.size(px(20.))
								.flex()
								.items_center()
								.justify_center()
								.rounded(theme::RADIUS_SM)
								.hover(|s| s.bg(P.pressed))
								.child(Icon::new(L::X).size(px(11.)))
								.on_click(Cx.listener(move |This, _, _, Cx| {
									Cx.stop_propagation();
									This.shelf.remove(&Remove);
									Cx.notify();
								})),
						),
				);
			}
			List.into_any_element()
		};

		let Actions = h_flex()
			.gap_1()
			.flex_wrap()
			.child(Self::button("shelf-copy", crate::t!("Buraya kopyala"), L::Copy, &P, true).on_click(Cx.listener(|This, _, _, Cx| {
				let Items = This.shelf.items().to_vec();
				if !Items.is_empty() {
					Cx.emit(ShelfEvent::Transfer(Transfer::Copy, Items));
				}
			})))
			.child(Self::button("shelf-move", crate::t!("Buraya taşı"), L::FolderInput, &P, false).on_click(Cx.listener(|This, _, _, Cx| {
				let Items = This.shelf.items().to_vec();
				if !Items.is_empty() {
					Cx.emit(ShelfEvent::Transfer(Transfer::Move, Items));
				}
			})))
			.child(Self::button("shelf-clear", crate::t!("Temizle"), L::Trash, &P, false).on_click(Cx.listener(|This, _, _, Cx| {
				This.shelf.clear();
				Cx.notify();
			})));

		let DropFill = P.selection;
		let DropLine = P.accent;
		v_flex()
			.id("shelf-panel")
			.size_full()
			.gap_2()
			.p_3()
			.rounded(theme::RADIUS)
			.border_1()
			.border_color(gpui::transparent_black())
			.drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(DropFill).border_color(DropLine))
			.on_drop(Cx.listener(|This, Paths: &ExternalPaths, _, Cx| {
				if crate::archive_view::dropped_from_inside(Paths.paths()) {
					let Shelf = Cx.entity().downgrade();
					crate::archive_view::extract_dropped(Cx, Paths.paths().to_vec(), move |Real, Cx| {
						let _ = Shelf.update(Cx, |This, Cx| This.add(Real, Cx));
					});
					return;
				}
				let Added = This.add(Paths.paths().to_vec(), Cx);
				log::info!("shelf: {Added} dropped item(s) added");
			}))
			.child(Header)
			.child(Body)
			.when(!empty, |D| D.child(Actions))

	}
}
