use crate::bookmarks::{self, Bookmark};
use crate::fluent_menu::{Item, Menu, MenuIcon};
use fw_ui::size::{RenameSize, rename_frame};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use super::*;
use fw_ui::tokens::icon;

#[derive(Clone, Copy)]
pub(super) struct Measures {
	bar: Pixels,
	button: Pixels,
	text: Pixels,
}

impl Measures {
	fn now(Window: &Window, Cx: &App) -> Self {
		if Cx.global::<crate::settings::Settings>().bookmarks_bar_tab_height {
			Measures { bar: theme::titlebar_h(), button: px(28.), text: rems(0.875).to_pixels(Window.rem_size()) }
		} else {
			let Text = rems(0.875).to_pixels(Window.rem_size());
			let Button = (Text + px(12.)).round();
			Measures { bar: Button + px(6.), button: Button, text: Text }
		}
	}
}

#[derive(Clone)]
pub(super) struct BookmarkDrag {
	pub(super) ix: usize,
	name: SharedString,
	target: Option<String>,
	picture: Option<Arc<RenderImage>>,
	folder: bool,
	m: Measures,
}

impl Render for BookmarkDrag {
	fn render(&mut self, Window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Icon: AnyElement = match (&self.picture, self.folder, &self.target) {
			(Some(Picture), _, _) => img(Picture.clone()).size(px(16.)).flex_shrink_0().into_any_element(),
			(None, true, _) => Icon::new(L::Folder).size(icon::MD).text_color(theme::kind_color(crate::icons::Category::Folder, P.dark)).into_any_element(),
			(None, false, Some(T)) if bookmarks::local_path(T).is_none() => Icon::new(L::Globe).size(icon::MD).text_color(P.text_secondary).into_any_element(),
			_ => div().size(px(16.)).into_any_element(),
		};
		h_flex()
			.h(self.m.button)
			.px_2()
			.gap_1p5()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.bg(P.card_bg)
			.border_1()
			.border_color(P.accent)
			.shadow_md()
			.text_size(self.m.text)
			.text_color(P.text)
			.child(Icon)
			.child(div().max_w(px(180.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(self.name.clone()))

	}
}

const OVERFLOW_W: Pixels = px(28.);

#[derive(Clone)]
pub(super) struct DropPreview {
	from: Option<usize>,
	to: usize,
	new: Option<Bookmark>,
	count: usize,
}

impl Workspace {
	pub(super) fn render_bookmarks_bar(&mut self, P: &Palette, Window: &Window, Cx: &mut Context<Self>) -> Option<AnyElement> {

		let S = Cx.global::<crate::settings::Settings>();
		if !S.bookmarks_bar || self.picker.is_some() {
			return None;
		}
		let ExplorerLook = S.windows_file_explorer_theme;
		let Live = S.bookmarks_live_drag;
		let M = Measures::now(Window, Cx);
		let Items = bookmarks::items(Cx);
		if !Live || !Cx.has_active_drag() || self.bookmark_drop.as_ref().is_some_and(|Pv| Pv.from.is_some_and(|F| F >= Items.len())) {
			self.bookmark_drop = None;
		}
		let DropBg = P.selection;
		let mut Bar = h_flex()
			.id("bookmarks-bar")
			.relative()
			.w_full()
			.h(M.bar)
			.flex_shrink_0()
			.px_2()
			.gap_0p5()
			.items_center()
			.overflow_hidden()
			.text_size(M.text)
			.text_color(P.text)
			.when(ExplorerLook, |D| D.bg(P.toolbar_bg))
			.border_b_1()
			.border_color(self.bar_border(P, ExplorerLook))
			.when(!Live, |D| {
				D.drag_over::<ExternalPaths>(move |St, _, _, _| St.bg(DropBg))
					.drag_over::<BookmarkDrag>(move |St, _, _, _| St.bg(DropBg))
					.drag_over::<PinDrag>(move |St, _, _, _| St.bg(DropBg))
			})
			.when(Live, |D| {
				D.on_drag_move::<BookmarkDrag>(Cx.listener(|This, Ev: &DragMoveEvent<BookmarkDrag>, _, Cx| {
					let Inside = Ev.bounds.contains(&Ev.event.position);
					let From = Ev.drag(Cx).ix;
					This.bookmark_drop_track(Inside, Some(From), || (None, 1), Cx);
				}))
				.on_drag_move::<PinDrag>(Cx.listener(|This, Ev: &DragMoveEvent<PinDrag>, _, Cx| {
					let Inside = Ev.bounds.contains(&Ev.event.position);
					let Path = Ev.drag(Cx).path.clone();
					This.bookmark_drop_track(Inside, None, || (Some(Bookmark::for_path(&Path)), 1), Cx);
				}))
				.on_drag_move::<ExternalPaths>(Cx.listener(|This, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| {
					let Inside = Ev.bounds.contains(&Ev.event.position);
					let Paths = Ev.drag(Cx).paths().to_vec();
					This.bookmark_drop_track(Inside, None, || (Paths.first().map(|P| Bookmark::for_path(P)), Paths.len()), Cx);
				}))
			})
			.on_drop(Cx.listener(|This, Paths: &ExternalPaths, _, Cx| {
				let At = This.bookmark_drop.take().filter(|Pv| Pv.from.is_none()).map(|Pv| Pv.to);
				let List: Vec<Bookmark> = Paths.paths().iter().map(|P| Bookmark::for_path(P)).collect();
				bookmarks::update(Cx, move |B| {
					let At = At.unwrap_or(B.len()).min(B.len());
					B.splice(At..At, List);
				});
			}))
			.on_drop(Cx.listener(|This, D: &BookmarkDrag, _, Cx| {
				let From = D.ix;
				let At = This.bookmark_drop.take().filter(|Pv| Pv.from == Some(From)).map(|Pv| Pv.to);
				bookmarks::update(Cx, move |B| {
					if From < B.len() {
						let item = B.remove(From);
						B.insert(At.unwrap_or(B.len()).min(B.len()), item);
					}
				})
			}))
			.on_drop(Cx.listener(|This, D: &PinDrag, _, Cx| {
				let At = This.bookmark_drop.take().filter(|Pv| Pv.from.is_none()).map(|Pv| Pv.to);
				let B = Bookmark::for_path(&D.path);
				bookmarks::update(Cx, move |List| List.insert(At.unwrap_or(List.len()).min(List.len()), B));
			}))
			.on_mouse_down(MouseButton::Right, Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| This.bookmarks_bar_menu(None, Ev.position, Window, Cx)));
		let Preview = self.bookmark_drop.clone();
		if Items.is_empty() && Preview.is_none() && !bookmarks::is_loading(Cx) {
			Bar = Bar.child(
				div()
					.px_1()
					.text_xs()
					.text_color(P.text_tertiary)
					.whitespace_nowrap()
					.child(t!("Klasörleri saklamak için buraya sürükleyin ya da yer imlerini içe aktarmak için sağ tıklayın")),
			);
		}
		let Others: Vec<usize> = (0..Items.len()).filter(|&I| Preview.as_ref().is_none_or(|Pv| Pv.from != Some(I))).collect();
		let N = Others.len();
		let Fit = if Preview.is_some() { None } else { self.bookmarks_fit.filter(|&F| F < Items.len()) };
		let Edges: Rc<RefCell<Vec<Option<Pixels>>>> = Rc::new(RefCell::new(vec![None; Items.len()]));
		for K in 0..=N {
			if let Some(Pv) = &Preview
				&& Pv.to.min(N) == K
			{
				let Hole = self.bookmark_hole(Pv, &Items, M, P, Cx);
				Bar = Bar.child(Hole);
			}
			if let Some(&I) = Others.get(K) {
				let Slot = Live.then_some((K, K + 1 == N));
				let Edge = Edges.clone();
				let Button = div()
					.relative()
					.flex_shrink_0()
					.when(Fit.is_some_and(|F| I >= F), |D| D.invisible())
					.child(self.bookmark_button(I, &Items[I], Slot, M, P, Cx))
					.child(canvas(move |B, _, _| Edge.borrow_mut()[I] = Some(B.right()), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
				Bar = Bar.child(Button);
			}
		}
		let Me = Cx.entity().downgrade();
		let Measuring = Preview.is_none();
		Bar = Bar.child(
			canvas(
				move |Bounds, Window, Cx| {
					if !Measuring {
						return;
					}
					let Right = Bounds.right() - px(8.);
					let Fits = bookmarks_that_fit(&Edges.borrow(), Right, OVERFLOW_W);
					let _ = Me.update(Cx, |Ws, Cx| {
						if Ws.bookmarks_fit != Fits {
							Ws.bookmarks_fit = Fits;
							Cx.notify();
							Window.request_animation_frame();
						}
					});
				},
				|_, _, _, _| {},
			)
			.absolute()
			.top_0()
			.left_0()
			.size_full(),
		);
		if let Some(F) = Fit {
			Bar = Bar.child(self.bookmarks_overflow_button(F, M, P, Cx));
		}
		Some(Bar.into_any_element())

	}

	fn bookmarks_overflow_button(&mut self, From: usize, M: Measures, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {
		h_flex()
			.id("bookmarks-overflow")
			.absolute()
			.right(px(4.))
			.top((M.bar - M.button) / 2.)
			.h(M.button)
			.w(OVERFLOW_W - px(4.))
			.justify_center()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.cursor_pointer()
			.hover(|St| St.bg(P.hover))
			.active(|St| St.bg(P.pressed))
			.text_color(P.text_secondary)
			.child(Icon::new(L::ChevronRight).size(icon::MD).text_color(P.text_secondary))
			.child(div().ml(px(-10.)).child(Icon::new(L::ChevronRight).size(icon::MD).text_color(P.text_secondary)))
			.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Daha fazla yer imi"), Cx))
			.on_click(Cx.listener(move |_, Ev: &ClickEvent, Window, Cx| {
				let Items = bookmarks::items(Cx);
				let Some(Rest) = Items.get(From..) else { return };
				let Me = Cx.entity().downgrade();
				let Pos = point(Ev.position().x - px(8.), Ev.position().y + px(16.));
				crate::fluent_menu::show(Menu { quick: Vec::new(), items: bookmark_items(Me, Rest) }, Pos, Window, Cx);
			}))
			.into_any_element()
	}

	fn bookmark_icon(&mut self, B: &Bookmark, P: &Palette, Cx: &mut Context<Self>) -> (AnyElement, Option<Arc<RenderImage>>) {

		let FolderColor = theme::kind_color(crate::icons::Category::Folder, P.dark);
		match B {
			Bookmark::Folder { .. } => (Icon::new(L::Folder).size(icon::MD).text_color(FolderColor).into_any_element(), None),
			Bookmark::Link { target: Target, .. } => match bookmarks::local_path(Target) {
				Some(Path) => match self.images.update(Cx, |Im, Cx| Im.shell_icon_ui(&Path.to_string_lossy(), 16, Cx)) {
					Some(Picture) => (img(Picture.clone()).size(px(16.)).flex_shrink_0().into_any_element(), Some(Picture)),
					None => (Icon::new(L::Folder).size(icon::MD).text_color(FolderColor).into_any_element(), None),
				},
				None => (Icon::new(L::Globe).size(icon::MD).text_color(P.text_secondary).into_any_element(), None),
			},
		}

	}

	fn bookmark_hole(&mut self, Pv: &DropPreview, Items: &[Bookmark], M: Measures, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Shown = match Pv.from {
			Some(F) => Items.get(F).cloned(),
			None => Pv.new.clone(),
		};
		let (Icon, Name): (AnyElement, SharedString) = match (&Shown, Pv.count) {
			(Some(B), 1) => (self.bookmark_icon(B, P, Cx).0, B.name().to_string().into()),
			(_, Count) => (Icon::new(L::Bookmark).size(icon::MD).text_color(P.accent).into_any_element(), crate::i18n::items(Count).into()),
		};
		h_flex()
			.id("bookmark-hole")
			.h(M.button)
			.px_2()
			.gap_1p5()
			.items_center()
			.flex_shrink_0()
			.rounded(theme::RADIUS_SM)
			.bg(P.selection)
			.border_1()
			.border_color(P.selection_border)
			.child(div().opacity(0.45).child(Icon))
			.child(div().opacity(0.45).max_w(px(180.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(Name))
			.into_any_element()

	}

	fn bookmark_drop_track(&mut self, Inside: bool, From: Option<usize>, New: impl FnOnce() -> (Option<Bookmark>, usize), Cx: &mut Context<Self>) {
		match (&mut self.bookmark_drop, Inside) {
			(None, true) => {
				let N = bookmarks::items(Cx).len();
				let (New, Count) = New();
				self.bookmark_drop = Some(DropPreview { from: From, to: From.unwrap_or(N), new: New, count: Count });
				Cx.notify();
			}
			(Some(Pv), false) => match Pv.from {
				Some(F) if Pv.to != F => {
					Pv.to = F;
					Cx.notify();
				}
				Some(_) => {}
				None => {
					self.bookmark_drop = None;
					Cx.notify();
				}
			},
			_ => {}
		}
	}

	fn bookmark_drop_over(&mut self, K: usize, Last: bool, Bounds: Bounds<Pixels>, Pos: Point<Pixels>, Cx: &mut Context<Self>) {

		let Some(Pv) = self.bookmark_drop.as_mut() else { return };
		if Pos.y < Bounds.top() - px(2.) || Pos.y > Bounds.bottom() + px(2.) || (K > 0 && Pos.x < Bounds.left()) || (!Last && Pos.x >= Bounds.right()) {
			return;
		}
		let Middle = Bounds.center().x;
		let To = if K >= Pv.to && Pos.x > Middle {
			K + 1
		} else if K < Pv.to && Pos.x < Middle {
			K
		} else {
			return;
		};
		if To != Pv.to {
			Pv.to = To;
			Cx.notify();
		}

	}

	fn bookmark_button(&mut self, I: usize, B: &Bookmark, Slot: Option<(usize, bool)>, M: Measures, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let (Icon, Picture) = self.bookmark_icon(B, P, Cx);
		let IsFolder = matches!(B, Bookmark::Folder { .. });
		let Tip: SharedString = match B {
			Bookmark::Link { target: Target, .. } => Target.clone().into(),
			Bookmark::Folder { children: Children, .. } => t!("{n} yer imi").replace("{n}", &Children.len().to_string()).into(),
		};
		let (Clicked, Middle) = (B.clone(), B.clone());
		let Accent = P.accent;
		let Drag = BookmarkDrag {
			ix: I,
			name: B.name().to_string().into(),
			target: if let Bookmark::Link { target: Target, .. } = B { Some(Target.clone()) } else { None },
			picture: Picture,
			folder: IsFolder,
			m: M,
		};
		let Renaming = self.bookmark_rename.as_ref().is_some_and(|(At, _, _)| *At == I);
		let Label: AnyElement = match &self.bookmark_rename {
			Some((At, Input, _)) if *At == I => rename_frame(P.card_bg, P.accent)
				.w(px(180.))
				.h(M.button - px(4.))
				.flex()
				.items_center()
				.px(fw_ui::tokens::space::XS)
				.text_size(M.text)
				.text_color(P.text)
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.capture_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
					if Ev.keystroke.key == "escape" {
						Cx.stop_propagation();
						This.bookmark_rename = None;
						Cx.notify();
					}
				}))
				.child(RenameSize::label(M.text).single(crate::text_menu::input(Input).appearance(false)))
				.into_any_element(),
			_ => div().max_w(px(180.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(B.name().to_string()).into_any_element(),
		};
		let mut Button = h_flex()
			.id(("bookmark", I))
			.h(M.button)
			.px(if Renaming { px(4.) } else { px(8.) })
			.gap_1p5()
			.items_center()
			.flex_shrink_0()
			.rounded(theme::RADIUS_SM)
			.cursor_pointer()
			.hover(|St| St.bg(P.hover))
			.active(|St| St.bg(P.pressed))
			.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
			.child(Icon)
			.child(Label)
			.on_drag(Drag, |D: &BookmarkDrag, _, _, Cx| Cx.new(|_| D.clone()));
		Button = match Slot {
			Some((K, Last)) => Button
				.on_drag_move::<BookmarkDrag>(Cx.listener(move |This, Ev: &DragMoveEvent<BookmarkDrag>, _, Cx| This.bookmark_drop_over(K, Last, Ev.bounds, Ev.event.position, Cx)))
				.on_drag_move::<PinDrag>(Cx.listener(move |This, Ev: &DragMoveEvent<PinDrag>, _, Cx| This.bookmark_drop_over(K, Last, Ev.bounds, Ev.event.position, Cx)))
				.on_drag_move::<ExternalPaths>(Cx.listener(move |This, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| This.bookmark_drop_over(K, Last, Ev.bounds, Ev.event.position, Cx))),
			None => Button
				.drag_over::<BookmarkDrag>(move |St, D: &BookmarkDrag, _, _| {
					if D.ix < I { St.border_r_2().border_color(Accent) } else { St.border_l_2().border_color(Accent) }
				})
				.on_drop(Cx.listener(move |_, D: &BookmarkDrag, _, Cx| {
					Cx.stop_propagation();
					let From = D.ix;
					bookmarks::update(Cx, move |B| {
						if From < B.len() && From != I {
							let item = B.remove(From);
							B.insert(I.min(B.len()), item);
						}
					})
				}))
				.drag_over::<PinDrag>(move |St, _, _, _| St.border_l_2().border_color(Accent))
				.on_drop(Cx.listener(move |_, D: &PinDrag, _, Cx| {
					Cx.stop_propagation();
					let B = Bookmark::for_path(&D.path);
					bookmarks::update(Cx, move |List| List.insert(I.min(List.len()), B));
				})),
		};
		Button
			.when(IsFolder, |D| D.child(Icon::new(L::ChevronDown).size(icon::XS).text_color(P.text_secondary)))
			.on_click(Cx.listener(move |This, Ev: &ClickEvent, Window, Cx| {
				if This.bookmark_rename.as_ref().is_some_and(|(At, _, _)| *At == I) {
					return;
				}
				match &Clicked {
					Bookmark::Link { target: Target, .. } if Ev.modifiers().control => This.open_bookmark(Target, Some(Ev.modifiers().shift), Window, Cx),
					Bookmark::Link { target: Target, .. } => This.click_bookmark(Target, Ev.modifiers().shift, Ev.click_count(), Window, Cx),
					Bookmark::Folder { children: Children, .. } => {
						let Me = Cx.entity().downgrade();
						let Pos = point(Ev.position().x - px(8.), Ev.position().y + px(16.));
						crate::fluent_menu::show(Menu { quick: Vec::new(), items: bookmark_items(Me, Children) }, Pos, Window, Cx);
					}
				}
			}))
			.on_mouse_down(MouseButton::Middle, Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| {
				if let Bookmark::Link { target: Target, .. } = &Middle {
					This.open_bookmark(Target, Some(Ev.modifiers.shift), Window, Cx);
				}
			}))
			.on_mouse_down(MouseButton::Right, Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| {
				Cx.stop_propagation();
				This.bookmarks_bar_menu(Some(I), Ev.position, Window, Cx);
			}))
			.into_any_element()

	}

	fn click_bookmark(&mut self, Target: &str, Shift: bool, Clicks: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		let On = Cx.global::<crate::settings::Settings>().bookmarks_in_new_tab;
		let InTab = bookmarks::local_path(Target).is_some_and(|Path| self.click_opens_tab(On, &Location::Path(Path), Cx));
		if InTab && Clicks > 1 {
			return;
		}
		self.open_bookmark(Target, InTab.then_some(Shift), Window, Cx);

	}

	pub(super) fn open_bookmark(&mut self, Target: &str, new_tab: Option<bool>, Window: &mut Window, Cx: &mut Context<Self>) {
		match bookmarks::local_path(Target) {
			Some(Path) => {
				let TargetTab = new_tab.is_none().then(|| {
					let Tab = self.active_tab();
					(Tab.downgrade(), Tab.read(Cx).location().clone())
				});
				let Probe = Path.clone();
				let Opened = Cx.background_spawn(async move {
					if Probe.is_file() {
						if let Err(E) = fw_win::shell::open(&Probe) {
							log::warn!("bookmark: {E:#}");
						}
						true
					} else {
						false
					}
				});
				Cx.spawn_in(Window, async move |This, Cx| {
					if Opened.await {
						return;
					}
					let _ = This.update_in(Cx, |Ws, Window, Cx| {
						let Loc = Location::Path(Path);
						if let Some(Shift) = new_tab {
							Ws.open_tab_as_set(Loc, Shift, Window, Cx);
						} else if let Some((Tab, StartLoc)) = TargetTab
							&& let Some(Tab) = Tab.upgrade()
							&& Tab.read(Cx).location() == &StartLoc
						{
							Tab.update(Cx, |V, Cx| V.open_place(Loc, Cx));
						}
					});
				})
				.detach();
			}
			None => {
				let Url = PathBuf::from(Target);
				Cx.background_spawn(async move {
					if let Err(E) = fw_win::shell::open(&Url) {
						log::warn!("bookmark: {E:#}");
					}
				})
				.detach();
			}
		}
	}

	pub(super) fn bookmarks_bar_menu(&mut self, Ix: Option<usize>, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		let Me = Cx.entity().downgrade();
		let Now = bookmarks::items(Cx);
		let icon = |L: L| MenuIcon::Lucide(L);
		let mut V: Vec<Item> = Vec::new();
		let Shown = Cx.global::<crate::settings::Settings>().bookmarks_bar;
		if !Shown {
			V.push(Item::action(t!("Yer imleri çubuğunu göster"), icon(L::Bookmark), |_, Cx| crate::settings::update(Cx, |S| S.bookmarks_bar = true)));
			V.push(Item::Separator);
		}
		if let Some(I) = Ix
			&& let Some(B) = Now.get(I)
		{
			if let Bookmark::Link { target: Target, .. } = B {
				let (M, T) = (Me.clone(), Target.clone());
				V.push(Item::action(t!("Aç"), icon(L::SquareArrowOutUpRight), move |W, Cx| {
					let _ = M.update(Cx, |Ws, Cx| Ws.open_bookmark(&T, None, W, Cx));
				}));
				if bookmarks::local_path(Target).is_some() {
					let (M, T) = (Me.clone(), Target.clone());
					V.push(Item::action(t!("Yeni sekmede aç"), icon(L::Plus), move |W, Cx| {
						let _ = M.update(Cx, |Ws, Cx| Ws.open_bookmark(&T, Some(false), W, Cx));
					}));
				}
			}
			let M = Me.clone();
			V.push(Item::action(t!("Yeniden adlandır"), icon(L::PencilLine), move |W, Cx| {
				let _ = M.update(Cx, |Ws, Cx| Ws.start_bookmark_rename(I, W, Cx));
			}));
			if I > 0 {
				V.push(Item::action(t!("Sola taşı"), icon(L::ArrowLeft), move |_, Cx| {
					bookmarks::update(Cx, move |B| {
						if I < B.len() {
							B.swap(I - 1, I)
						}
					})
				}));
			}
			if I + 1 < Now.len() {
				V.push(Item::action(t!("Sağa taşı"), icon(L::ArrowRight), move |_, Cx| {
					bookmarks::update(Cx, move |B| {
						if I + 1 < B.len() {
							B.swap(I, I + 1)
						}
					})
				}));
			}
			V.push(Item::action(t!("Çubuktan kaldır"), icon(L::Trash), move |_, Cx| {
				bookmarks::update(Cx, move |B| {
					if I < B.len() {
						B.remove(I);
					}
				})
			}));
			V.push(Item::Separator);
		}
		if let Some(Here) = self.active_tab().read(Cx).location().path().map(Path::to_path_buf) {
			V.push(Item::action(t!("Bu klasörü çubuğa ekle"), icon(L::Bookmark), move |_, Cx| {
				let B = Bookmark::for_path(&Here);
				bookmarks::update(Cx, |List| List.push(B));
			}));
		}
		let M = Me.clone();
		V.push(Item::action(t!("Yer imlerini içe aktar…"), icon(L::Download), move |_, Cx| {
			let _ = M.update(Cx, |Ws, Cx| Ws.import_bookmarks(Cx));
		}));
		let M = Me.clone();
		V.push(
			Item::action(t!("Yer imlerini dışa aktar…"), icon(L::Upload), move |_, Cx| {
				let _ = M.update(Cx, |Ws, Cx| Ws.export_bookmarks(Cx));
			})
			.enabled(!bookmarks::is_loading(Cx)),
		);
		if Shown {
			let Tall = Cx.global::<crate::settings::Settings>().bookmarks_bar_tab_height;
			V.push(Item::Separator);
			V.push(Item::sub(
				t!("Çubuğun yüksekliği"),
				icon(L::MoveVertical),
				vec![
					Item::action(t!("Otomatik, yazıya göre"), MenuIcon::None, |_, Cx| crate::settings::update(Cx, |S| S.bookmarks_bar_tab_height = false)).checked(!Tall),
					Item::action(t!("Sekme satırı kadar"), MenuIcon::None, |_, Cx| crate::settings::update(Cx, |S| S.bookmarks_bar_tab_height = true)).checked(Tall),
				],
			));
			V.push(Item::action(t!("Yer imleri çubuğunu gizle"), icon(L::EyeOff), |_, Cx| crate::settings::update(Cx, |S| S.bookmarks_bar = false)));
		}
		crate::fluent_menu::show(Menu { quick: Vec::new(), items: V }, Pos, Window, Cx);

	}

	pub(super) fn pin_bookmark(&mut self, D: &BookmarkDrag, Cx: &mut Context<Self>) {

		let Some(Path) = D.target.as_deref().and_then(bookmarks::local_path) else { return };
		let Probe = Path.clone();
		let IsDir = Cx.background_spawn(async move { Probe.is_dir() });
		Cx.spawn(async move |This, Cx| {
			if IsDir.await {
				let _ = This.update(Cx, |Ws, Cx| Ws.set_pinned(Path, true, Cx));
			}
		})
		.detach();

	}

	fn start_bookmark_rename(&mut self, I: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		let Name = bookmarks::items(Cx).get(I).map(|B| B.name().to_string()).unwrap_or_default();
		let Input = Cx.new(|Cx| InputState::new(Window, Cx));
		Input.update(Cx, |St, Cx| St.set_value(Name, Window, Cx));
		let Sub = Cx.subscribe_in(&Input, Window, |_, Input, Ev: &InputEvent, _, Cx| {
			if matches!(Ev, InputEvent::PressEnter { .. }) || matches!(Ev, InputEvent::Blur) && !crate::fluent_menu::is_open(Cx) {
				let Typed = Input.read(Cx).value().to_string();
				Cx.spawn(async move |This, Cx| {
					let _ = This.update(Cx, |Ws, Cx| Ws.finish_bookmark_rename(Typed, Cx));
				})
				.detach();
			}
		});
		Input.update(Cx, |St, Cx| St.focus(Window, Cx));
		self.bookmark_rename = Some((I, Input, Sub));
		Cx.notify();

	}

	fn finish_bookmark_rename(&mut self, Typed: String, Cx: &mut Context<Self>) {

		let Some((I, _, _)) = self.bookmark_rename.take() else { return };
		let Name = Typed.trim().to_string();
		if !Name.is_empty() {
			bookmarks::update(Cx, move |B| match B.get_mut(I) {
				Some(Bookmark::Link { name: N, .. } | Bookmark::Folder { name: N, .. }) => *N = Name,
				None => {}
			});
		}
		Cx.notify();

	}

	fn import_bookmarks(&mut self, Cx: &mut Context<Self>) {

		let (Tx, Rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
		fw_win::sta::run(move |Owner| {
			let Filters = [(t!("Yer imleri (HTML)"), "*.html;*.htm")];
			let _ = Tx.send(fw_win::dialogs::pick(Owner, t!("Yer imlerini içe aktar"), fw_win::dialogs::Pick::File { filters: &Filters }));
		});
		Cx.spawn(async move |_, Cx| {
			let Ok(Some(Path)) = Rx.await else { return };
			let Parsed = Cx
				.background_executor()
				.spawn(async move {
					let Text = match std::fs::read_to_string(&Path) {
						Ok(Text) => Text,
						Err(E) => {
							log::warn!("bookmarks import: {E}");
							return None;
						}
					};
					let Found = bookmarks::parse_html(Text.trim_start_matches('\u{feff}'));
					log::info!("bookmarks: {} read from {}", Found.len(), Path.display());
					(!Found.is_empty()).then_some((Path, Found))
				})
				.await;
			let Some((Path, Found)) = Parsed else { return };
			let Name = Path.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_else(|| t!("İçe aktarılanlar").into());
			Cx.update(|Cx| {
				bookmarks::update(Cx, move |B| {
					if B.is_empty() {
						*B = Found;
					} else {
						B.push(Bookmark::Folder { name: Name, children: Found });
					}
				})
			});
		})
		.detach();

	}

	fn export_bookmarks(&mut self, Cx: &mut Context<Self>) {

		let Html = bookmarks::to_html(&bookmarks::items(Cx));
		fw_win::sta::run(move |Owner| {
			let Filters = [(t!("Yer imleri (HTML)"), "*.html")];
			let Picked = fw_win::dialogs::pick(
				Owner,
				t!("Yer imlerini dışa aktar"),
				fw_win::dialogs::Pick::Save { filters: &Filters, default_name: "foldwick-bookmarks.html" },
			);
			if let Some(Path) = Picked
				&& let Err(E) = std::fs::write(&Path, Html)
			{
				log::warn!("bookmarks: {E:#}");
			}
		});

	}
}

fn bookmarks_that_fit(Edges: &[Option<Pixels>], Right: Pixels, Overflow: Pixels) -> Option<usize> {

	if Edges.iter().any(Option::is_none) || Edges.iter().flatten().all(|&E| E <= Right) {
		return None;
	}
	Some(Edges.iter().flatten().take_while(|&&E| E <= Right - Overflow).count())

}

fn bookmark_items(Me: WeakEntity<Workspace>, List: &[Bookmark]) -> Vec<Item> {

	if List.is_empty() {
		return vec![Item::action(t!("Boş"), MenuIcon::None, |_, _| {}).enabled(false)];
	}
	List.iter()
		.map(|B| match B {
			Bookmark::Link { name: Name, target: Target } => {
				let (M, T) = (Me.clone(), Target.clone());
				let Icon = if bookmarks::local_path(Target).is_some() { MenuIcon::Lucide(L::Folder) } else { MenuIcon::Lucide(L::Globe) };
				Item::action(Name.clone(), Icon, move |W, Cx| {
					let _ = M.update(Cx, |Ws, Cx| Ws.click_bookmark(&T, false, 1, W, Cx));
				})
			}
			Bookmark::Folder { name: Name, children: Children } => Item::sub(Name.clone(), MenuIcon::Lucide(L::Folder), bookmark_items(Me.clone(), Children)),
		})
		.collect()

}

#[cfg(test)]
mod tests {
	use super::bookmarks_that_fit;
	use gpui::px;

	#[test]
	fn the_bookmarks_past_the_bars_end_go_behind_the_overflow_button() {

		let Edges = |V: &[f32]| V.iter().map(|&E| Some(px(E))).collect::<Vec<_>>();
		assert_eq!(bookmarks_that_fit(&Edges(&[100., 200., 300.]), px(300.), px(28.)), None);
		assert_eq!(bookmarks_that_fit(&Edges(&[100., 200., 290., 380.]), px(300.), px(28.)), Some(2));
		assert_eq!(bookmarks_that_fit(&Edges(&[100., 200., 260., 380.]), px(300.), px(28.)), Some(3));
		assert_eq!(bookmarks_that_fit(&Edges(&[400.]), px(300.), px(28.)), Some(0));
		assert_eq!(bookmarks_that_fit(&[Some(px(100.)), None], px(300.), px(28.)), None);

	}
}
