use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_win::dock::island;
use fw_win::dock::layout::Rect;
use fw_win::dock::panel as geo;
use fw_win::dock::preview::{self, Input, Layout, Machine, Output};
use fw_win::dock::winops::{self, WinRef};
use fw_win::dock::{DockApp, DockItem};
use fw_win::switcher::thumbs::{Dwm, Picture, ThumbSet, probe_size};

use super::backdrop::IslandGlass;
use super::host;
use super::popup_win;
use crate::glass_watch::{self, PopupGlass};
use crate::settings::Settings;

const LOOK_EVERY: Duration = Duration::from_millis(100);

#[derive(Clone)]
pub struct IconInfo {
	pub app: DockApp,
	pub icon: Option<Arc<RenderImage>>,
	pub icon_small: Option<Arc<RenderImage>>,
	pub anchor_x: f32,
	pub reach: f32,
	pub glass: Rc<RefCell<IslandGlass>>,
}

struct Made {
	handle: WindowHandle<PreviewView>,
	hwnd: isize,
}

struct PreviewHost {
	machine: Machine<String>,
	info: Option<IconInfo>,
	refs: Vec<WinRef>,
	rect: Rect,
	made: Option<Made>,
	t0: Instant,
	timer: Option<Task<()>>,
	looker: Option<Task<()>>,
	shown: bool,
	generation: u64,
	basis: Option<(f32, Rect, i32)>,
	orders: std::collections::HashMap<String, Vec<isize>>,
}

impl Global for PreviewHost {}

fn host_g(Cx: &mut App) -> &mut PreviewHost {

	if !Cx.has_global::<PreviewHost>() {
		Cx.set_global(PreviewHost {
			machine: Machine::new(),
			info: None,
			refs: Vec::new(),
			rect: Rect::default(),
			made: None,
			t0: Instant::now(),
			timer: None,
			looker: None,
			shown: false,
			generation: 0,
			basis: None,
			orders: std::collections::HashMap::new(),
		});
	}
	Cx.global_mut::<PreviewHost>()

}

fn enabled(Cx: &App) -> bool {
	Cx.try_global::<Settings>().is_none_or(|S| S.dock_hover_previews)
}

pub fn icon_hover(Info: Option<IconInfo>, Cx: &mut App) {

	if !enabled(Cx) {
		return;
	}
	let input = match Info {
		Some(I) => {
			let Key = I.app.key.clone();
			let mut Refs = winops::refs(&I.app.windows);
			let Host = host_g(Cx);
			let Now: Vec<isize> = Refs.iter().map(|R| R.hwnd).collect();
			let Order = preview::keep_order(Host.orders.entry(Key.clone()).or_default(), &Now);
			Refs.sort_by_key(|R| Order.iter().position(|H| *H == R.hwnd).unwrap_or(usize::MAX));
			if Refs.is_empty() {
				Host.orders.remove(&Key);
			}
			Host.refs = Refs;
			Host.info = Some(I);
			Input::Icon(Some(Key))
		}
		None => Input::Icon(None),
	};
	feed(input, Cx);

}

pub fn windows_changed(Glass: &Rc<RefCell<IslandGlass>>, Items: &[DockItem], Cx: &mut App) {

	if !Cx.has_global::<PreviewHost>() {
		return;
	}
	let H = host_g(Cx);
	let Some(Info) = H.info.as_mut().filter(|I| Rc::ptr_eq(Glass, &I.glass)) else { return };
	if H.machine.shown().is_none() && H.machine.deadline().is_none() {
		return;
	}
	let Some(App) = Items.iter().find_map(|Item| match Item {
		DockItem::App(A) if A.key == Info.app.key && A.running() => Some(A),
		_ => None,
	}) else {
		dismiss(Cx);
		return;
	};
	let Before = &mut Info.app.windows;
	if *Before == App.windows {
		return;
	}
	let Key = &Info.app.key;
	let Order = preview::keep_order(H.orders.entry(Key.clone()).or_default(), &App.windows);
	let Refs = updated_cards(&H.refs, Before, &Order, WinRef::of);
	Before.clone_from(&App.windows);
	if Refs != H.refs {
		H.refs = Refs;
		if H.machine.shown() == Some(Key) {
			act(Output::Swap(Key.clone()), Cx);
		}
	}

}

fn updated_cards(Cards: &[WinRef], Before: &[isize], Order: &[isize], Lookup: impl Fn(isize) -> Option<WinRef>) -> Vec<WinRef> {
	Order.iter().filter_map(|&Hwnd| {
		if Before.contains(&Hwnd) { Cards.iter().find(|W| W.hwnd == Hwnd).copied() } else { Lookup(Hwnd) }
	}).collect()
}

pub fn clicked(Cx: &mut App) {
	if Cx.has_global::<PreviewHost>() {
		feed(Input::Click, Cx);
	}
}

pub fn panel_opening(Cx: &mut App) {
	if Cx.has_global::<PreviewHost>() {
		feed(Input::Click, Cx);
	}
}

pub fn block(On: bool, Cx: &mut App) {
	if On || Cx.has_global::<PreviewHost>() {
		feed(Input::Block(On), Cx);
	}
}

fn preview_hover(Inside: bool, Cx: &mut App) {
	feed(Input::Preview(Inside), Cx);
}

pub fn is_shown(Cx: &App) -> bool {
	Cx.try_global::<PreviewHost>().is_some_and(|H| H.shown)
}

pub fn window_ids(Cx: &App) -> Vec<WindowId> {
	Cx.try_global::<PreviewHost>().and_then(|H| H.made.as_ref().map(|M| M.handle.window_id())).into_iter().collect()
}

pub fn shutdown(Cx: &mut App) {

	if !Cx.has_global::<PreviewHost>() {
		return;
	}
	let Host = Cx.remove_global::<PreviewHost>();
	if let Some(M) = Host.made {
		let _ = M.handle.update(Cx, |V, Window, Cx| {
			V.on_hidden(Window, Cx);
			Window.remove_window();
		});
	}

}

fn feed(input: Input<String>, Cx: &mut App) {

	let Host = host_g(Cx);
	let Now = Host.t0.elapsed().as_millis() as u64;
	let Out = Host.machine.input(Now, input);
	act(Out, Cx);
	rearm(Cx);

}

fn act(Out: Output<String>, Cx: &mut App) {
	match Out {
		Output::Open(Key) | Output::Swap(Key) => {
			let Started = Instant::now();
			Cx.spawn(async move |Cx| {
				Cx.update(|Cx| show_now(Key, Started, Cx));
			})
			.detach();
		}
		Output::Close => {
			Cx.spawn(async move |Cx| {
				let Some((Handle, Hwnd)) = Cx.update(hide_begin) else { return };
				geo::hide(Hwnd);
				Cx.update(|Cx| {
					let _ = Handle.update(Cx, |V, Window, Cx| V.on_hidden(Window, Cx));
				});
			})
			.detach();
		}
		Output::Nothing => {}
	}
}

fn rearm(Cx: &mut App) {

	let (Due, Now) = {
		let Host = host_g(Cx);
		(Host.machine.deadline(), Host.t0.elapsed().as_millis() as u64)
	};
	let Timer = Due.map(|Due| {
		let Wait = Due.saturating_sub(Now);
		Cx.spawn(async move |Cx| {
			Cx.background_executor().timer(Duration::from_millis(Wait)).await;
			Cx.update(tick);
		})
	});
	host_g(Cx).timer = Timer;

}

fn tick(Cx: &mut App) {

	let Some(Host) = Cx.try_global::<PreviewHost>() else { return };
	let Now = Host.t0.elapsed().as_millis() as u64;
	let Out = Cx.global_mut::<PreviewHost>().machine.tick(Now);
	act(Out, Cx);
	rearm(Cx);

}

fn dismiss(Cx: &mut App) {

	if !Cx.has_global::<PreviewHost>() {
		return;
	}
	let Out = Cx.global_mut::<PreviewHost>().machine.dismiss();
	act(Out, Cx);
	rearm(Cx);

}

fn on_window_close(Cx: &mut App) {
	dismiss(Cx);
}

fn ensure_window(Island: &Rc<RefCell<IslandGlass>>, Cx: &mut App) -> Option<(WindowHandle<PreviewView>, isize, bool)> {

	if let Some(M) = Cx.try_global::<PreviewHost>().and_then(|H| H.made.as_ref()) {
		return Some((M.handle, M.hwnd, false));
	}
	let (Scale, _, Glass) = popup_win::anchor_basis(Cx)?;
	let Display = Cx.primary_display().map(|D| D.id());
	let Isl = Island.clone();
	let Handle = popup_win::open_hidden(preview::layout(&[None], 1000.0).size(), Display, Glass, Scale, on_window_close, move |_, _| PreviewView::new(Isl), Cx)?;
	let Hwnd = Handle.update(Cx, |V, Window, _| {
		let H = crate::look::window::hwnd_of(Window);
		V.hwnd = H;
		H
	}).ok().filter(|H| *H != 0)?;
	if let Err(E) = island::make_popup(Hwnd) {
		log::warn!("dock: the preview window could not be styled: {E:#}");
	}
	host_g(Cx).made = Some(Made { handle: Handle, hwnd: Hwnd });
	Some((Handle, Hwnd, true))

}

fn show_now(Key: String, Started: Instant, Cx: &mut App) {

	let Some(H) = Cx.try_global::<PreviewHost>() else { return };
	if H.machine.shown() != Some(&Key) {
		return;
	}
	let Some(Info) = H.info.clone().filter(|I| I.app.key == Key) else { return };
	if host::is_fullscreen(Cx) {
		dismiss(Cx);
		return;
	}
	let Some((Scale, Work, Glass)) = popup_win::anchor_basis(Cx) else { return };
	let Some((Handle, Hwnd, MadeNow)) = ensure_window(&Info.glass, Cx) else {
		log::warn!("dock: cannot make the hover preview's window");
		return;
	};
	let Alive: Vec<WinRef> = Cx.try_global::<PreviewHost>().map(|H| H.refs.iter().copied().filter(|W| W.is_still()).collect()).unwrap_or_default();
	if Alive.is_empty() {
		dismiss(Cx);
		return;
	}
	let Grid = preview::grid(Alive.len(), Work.width() as f32 / Scale);
	let Cards: Vec<Card> = Alive.iter().take(Grid.shown).map(|&W| Card { win: W, title: winops::window_title(W.hwnd), minimized: winops::is_minimized(W.hwnd) }).collect();
	let ProbeStarted = Instant::now();
	let mut dwm = Dwm;
	let mut Sources: Vec<Option<(i32, i32)>> = Cards.iter().map(|C| probe_size(&mut dwm, Hwnd, C.win.hwnd, C.minimized)).collect();
	Sources.resize(Alive.len(), None);
	let Unknown = Sources.iter().take(Cards.len()).filter(|S| S.is_none()).count();
	let ProbeTook = ProbeStarted.elapsed();
	let Dock = host::size_on(host::active(Cx), Cx);
	let Near = Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_preview_near);
	let NearGap = preview::preview_gap(Info.reach, Dock);
	let layout = if Near && host::vertical(Cx) {
		preview::layout_in(&Sources, preview::room_beside_with_gap(Glass.left, Scale, NearGap, Work), Work.height() as f32 / Scale)
	} else if Near {
		preview::layout_in(&Sources, Work.width() as f32 / Scale, preview::room_above_with_gap(Glass.top, Scale, NearGap, Work))
	} else {
		preview::layout_in(&Sources, Work.width() as f32 / Scale, if host::vertical(Cx) { Work.height() as f32 / Scale } else { preview::room_above(Glass.top, Scale, Dock, Work) })
	};
	let Size = layout.size();
	let rect = if host::vertical(Cx) {
		if Near {
			preview::beside_icon_with_gap(Info.anchor_x.round() as i32, Glass.left, Size, Scale, NearGap, Work)
		} else {
			preview::beside_icon(Info.anchor_x.round() as i32, Glass.left, Size, Scale, Dock, Work)
		}
	} else if Near {
		preview::above_icon_with_gap(Info.anchor_x.round() as i32, Glass.top, Size, Scale, NearGap, Work)
	} else {
		preview::above_icon(Info.anchor_x.round() as i32, Glass.top, Size, Scale, Dock, Work)
	};
	let Dark = Info.glass.borrow().dark();
	let (Count, Hidden, Anchor) = (Cards.len(), Grid.hidden, Info.anchor_x.round() as i32);
	let _ = Handle.update(Cx, |V, _, Cx| V.set_cards(Cards, layout, Info.icon.clone(), Info.icon_small.clone(), Scale, Cx));
	let Generation = {
		let Host = host_g(Cx);
		Host.generation += 1;
		Host.shown = true;
		Host.basis = Some((Scale, Work, Glass.top));
		Host.rect = rect;
		Host.generation
	};
	Cx.spawn(async move |Cx| {
		fw_win::window::set_dark_mode(Hwnd, Dark);
		geo::show_at(Hwnd, rect);
		let Pointer = geo::cursor().map(|(X, Y)| ((X - rect.left) as f32 / Scale, (Y - rect.top) as f32 / Scale));
		Cx.update(|Cx| {
			let Live = Handle.update(Cx, |V, _, Cx| V.on_shown(Dark, Pointer, Cx)).unwrap_or(0);
			log::info!(
				"dock: hover preview shown in {:?} at x={Anchor} ({Count} cards, {Live} live pictures, shapes asked in {ProbeTook:?}, {Unknown} of unknown shape{}{})",
				Started.elapsed(),
				if Hidden > 0 { format!(", {Hidden} windows not shown") } else { String::new() },
				if MadeNow { "; window made for it" } else { "" }
			);
			start_looking(Generation, Cx);
		});
	})
	.detach();

}

fn hide_begin(Cx: &mut App) -> Option<(WindowHandle<PreviewView>, isize)> {

	let H = Cx.try_global::<PreviewHost>()?;
	if H.machine.shown().is_some() || !H.shown {
		return None;
	}
	let Made = H.made.as_ref()?;
	let (Handle, Hwnd) = (Made.handle, Made.hwnd);
	let H = Cx.global_mut::<PreviewHost>();
	H.shown = false;
	H.generation += 1;
	H.looker = None;
	Some((Handle, Hwnd))

}

fn start_looking(Generation: u64, Cx: &mut App) {

	let Task = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(LOOK_EVERY).await;
			if !Cx.update(|Cx| look_once(Generation, Cx)) {
				break;
			}
		}
	});
	let Host = host_g(Cx);
	if Host.generation == Generation {
		Host.looker = Some(Task);
	}

}

fn look_once(Generation: u64, Cx: &mut App) -> bool {

	let Some(H) = Cx.try_global::<PreviewHost>() else { return false };
	if !H.shown || H.generation != Generation {
		return false;
	}
	let Then = H.basis;
	let Key = H.machine.shown().cloned();
	let rect = H.rect;
	let Now = popup_win::anchor_basis(Cx).map(|(S, W, G)| (S, W, G.top));
	if host::is_fullscreen(Cx) || Now != Then || !enabled(Cx) {
		dismiss(Cx);
		return false;
	}
	let Some(Key) = Key else { return false };
	if let (Some(Cursor), Some((Scale, _, Glass))) = (geo::cursor(), popup_win::anchor_basis(Cx))
		&& {
			let Edge = host::dock_edge(Cx);
			let Axes = |R| fw_win::dock::layout::edge_axes(R, Edge);
			let Pointer = if host::vertical(Cx) { (Cursor.1, Cursor.0) } else { Cursor };
			let mut Glasses = vec![Axes(Glass)];
			Glasses.extend([host::Kind::Left, host::Kind::Right].into_iter().filter_map(|Kind| host::current_glass_rect(Kind, Cx)).map(|R| Axes(R)));
			preview::pointer_away(Pointer, Axes(rect), &Glasses, Scale, host::size_on(host::active(Cx), Cx))
		}
	{
		feed(Input::Icon(None), Cx);
		feed(Input::Preview(false), Cx);
		if Cx.try_global::<PreviewHost>().is_none_or(|H| H.generation != Generation || H.machine.shown().is_none()) {
			return false;
		}
	}
	let Host = host_g(Cx);
	let Before = Host.refs.len();
	Host.refs.retain(|W| W.is_still());
	if Host.refs.len() == Before {
		return true;
	}
	if Host.refs.is_empty() {
		dismiss(Cx);
		return false;
	}
	show_now(Key, Instant::now(), Cx);
	false

}

fn activate_window(Win: WinRef, Cx: &mut App) {

	if !Win.is_still() {
		log::debug!("dock: the window of a preview card is gone");
		feed(Input::Click, Cx);
		return;
	}
	let Hwnd = Win.hwnd;
	std::thread::spawn(move || {
		use fw_win::switcher::activate::{self, Outcome, Win32Ops};
		match activate::activate(&mut Win32Ops, Hwnd) {
			Outcome::Done => {}
			Outcome::Gone => log::debug!("dock: the window of a preview card is gone"),
			Outcome::Flashed => log::info!("dock: the window would not come forward; its button flashes"),
		}
	});
	feed(Input::Click, Cx);

}

fn middle_closes(Cx: &App) -> bool {
	Cx.try_global::<Settings>().is_some_and(|S| S.dock_preview_middle_close)
}

fn close_window(Win: WinRef, Cx: &mut App) {

	if !winops::close_window(Win) {
		log::debug!("dock: a window could not be asked to close");
		return;
	}
	let Some(Key) = Cx.try_global::<PreviewHost>().and_then(|H| H.machine.shown().cloned()) else { return };
	let Host = host_g(Cx);
	let Before = Host.refs.len();
	Host.refs.retain(|W| *W != Win);
	if Host.refs.len() == Before {
		return;
	}
	if Host.refs.is_empty() {
		dismiss(Cx);
	} else {
		let Started = Instant::now();
		Cx.spawn(async move |Cx| {
			Cx.update(|Cx| show_now(Key, Started, Cx));
		})
		.detach();
	}

}

#[derive(Clone, Debug)]
struct Card {
	win: WinRef,
	title: String,
	minimized: bool,
}

pub struct PreviewView {
	island: Rc<RefCell<IslandGlass>>,
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	cards: Vec<Card>,
	layout: Layout,
	icon: Option<Arc<RenderImage>>,
	icon_small: Option<Arc<RenderImage>>,
	scale: f32,
	thumbs: Option<ThumbSet<Dwm>>,
	pictures: Vec<Picture>,
	hover: Option<usize>,
}

impl PreviewView {
	fn new(Island: Rc<RefCell<IslandGlass>>) -> Self {
		PreviewView {
			island: Island,
			hwnd: 0,
			popup: None,
			_watch: None,
			shown: false,
			cards: Vec::new(),
			layout: preview::layout(&[], 1000.0),
			icon: None,
			icon_small: None,
			scale: 1.0,
			thumbs: None,
			pictures: Vec::new(),
			hover: None,
		}
	}

	fn set_cards(&mut self, Cards: Vec<Card>, layout: Layout, icon: Option<Arc<RenderImage>>, IconSmall: Option<Arc<RenderImage>>, Scale: f32, Cx: &mut Context<Self>) {

		self.thumbs = None;
		self.pictures.clear();
		self.cards = Cards;
		self.layout = layout;
		self.icon = icon;
		self.icon_small = IconSmall;
		self.scale = Scale;
		self.hover = None;
		self.shown = true;
		Cx.notify();

	}

	fn on_shown(&mut self, Dark: bool, Pointer: Option<(f32, f32)>, Cx: &mut Context<Self>) -> usize {

		if self.shown {
			self.hover = Pointer.and_then(|P| self.layout.card_at(P)).filter(|I| *I < self.cards.len());
		}
		if self.popup.is_none() && self.shown {
			self.popup = Some(PopupGlass::start_dock_panel_thin_rim(self.hwnd, Dark, rim_cap()));
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.popup.as_mut()));
		}
		let Origin = thumb_origin(self.hwnd);
		let Boxes: Vec<(isize, bool, Rect)> =
			self.cards.iter().enumerate().map(|(I, C)| (C.win.hwnd, C.minimized, preview::to_device(self.layout.card(I).picture, self.scale))).collect();
		if let Some(First) = Boxes.first() {
			log::info!(
				"dock: hover preview pictures: {} boxes, the first {}x{} at ({}, {}) in client px, client area starts at {:?} in the window",
				Boxes.len(),
				First.2.width(),
				First.2.height(),
				First.2.left,
				First.2.top,
				Origin
			);
		}
		let mut Set = ThumbSet::new(Dwm, self.hwnd).with_origin(Origin);
		self.pictures = Set.show(&Boxes);
		self.thumbs = Some(Set);
		Cx.notify();
		self.pictures.iter().filter(|P| matches!(P, Picture::Live(_))).count()

	}

	fn on_hidden(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.thumbs = None;
		self.pictures.clear();
		self.popup = None;
		self._watch = None;
		self.cards.clear();
		self.hover = None;
		self.shown = false;
		self.icon = None;
		self.icon_small = None;
		Cx.notify();

	}

	fn hover_card(&mut self, I: usize, On: bool, Cx: &mut Context<Self>) {
		if On {
			if self.hover != Some(I) {
				self.hover = Some(I);
				Cx.notify();
			}
		} else if self.hover == Some(I) {
			self.hover = None;
			Cx.notify();
		}
	}
}

fn rim_cap() -> f32 {
	std::env::var("FOLDWICK_PREVIEW_RIM").ok().and_then(|V| V.trim().parse::<f32>().ok()).filter(|V| (1.0..=44.0).contains(V)).unwrap_or(8.0f32)
}

fn thumb_origin(Hwnd: isize) -> (i32, i32) {

	if std::env::var("FOLDWICK_PREVIEW_THUMB_ORIGIN").is_ok_and(|V| V == "0") {
		return (0, 0);
	}
	geo::client_origin_in_window(Hwnd)

}

fn with_alpha(mut C: Hsla, A: f32) -> Hsla {

	C.a = A;
	C

}

impl Render for PreviewView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown || self.cards.is_empty() {
			return div().size_full().into_any_element();
		}
		let (Pal, _) = host::frame_palette(&self.island, Window);
		let Dark = Pal.mix < 0.5;
		let Fill = glass_watch::dock_panel_fill(Dark, self.popup.as_ref().is_none_or(|G| G.fallback()));
		let (CardHot, Secondary, Text) = (Pal.hover_fill().hsla(), Pal.text_secondary().hsla(), Pal.text().hsla());
		let IconTile = if Dark { with_alpha(rgb(0x000000).into(), 0.28) } else { with_alpha(rgb(0x000000).into(), 0.10) };
		let mut Root = div()
			.id("hover-preview")
			.relative()
			.size_full()
			.bg(Fill)
			.text_color(Text)
			.text_size(px(12.))
			.on_hover(Cx.listener(|_, On: &bool, _, Cx| preview_hover(*On, Cx)));
		for (I, Card) in self.cards.iter().enumerate() {
			let B = self.layout.card(I);
			let [X, Y, W, H] = B.card;
			let Live = matches!(self.pictures.get(I), Some(Picture::Live(_)));
			let Hot = self.hover == Some(I);
			let Title: SharedString = if Card.title.trim().is_empty() { crate::t!("(adsız)").into() } else { Card.title.clone().into() };
			let Win = Card.win;
			let PictureBox = div()
				.absolute()
				.left(px(B.picture_in_card[0]))
				.top(px(B.picture_in_card[1]))
				.w(px(B.picture_in_card[2]))
				.h(px(B.picture_in_card[3]))
				.rounded(px(4.))
				.flex()
				.items_center()
				.justify_center()
				.when(!Live, |D| D.bg(IconTile).when_some(self.icon.clone(), |D, Img| D.child(gpui::img(Img).size(px(48.)))));
			let Row = div()
				.absolute()
				.left(px(B.title_in_card[0]))
				.top(px(B.title_in_card[1]))
				.w(px(B.title_in_card[2]))
				.h(px(B.title_in_card[3]))
				.px(px(3.))
				.flex()
				.items_center()
				.gap(px(6.))
				.child(div().size(px(16.)).flex_shrink_0().when_some(self.icon_small.clone(), |D, Img| D.child(gpui::img(Img).size(px(16.)))))
				.child(div().flex_1().min_w_0().truncate().child(Title))
				.child(
					div()
						.id(("pv-close", I))
						.size(px(preview::CLOSE_SIZE))
						.flex_shrink_0()
						.flex()
						.items_center()
						.justify_center()
						.rounded_full()
						.cursor_pointer()
						.hover(move |S| S.bg(CardHot))
						.child(Icon::new(L::X).size(icon::XS).text_color(if Hot { Text } else { Secondary }))
						.on_mouse_down(MouseButton::Left, Cx.listener(move |_, _, _, Cx| {
							Cx.stop_propagation();
							close_window(Win, Cx);
						})),
				);
			Root = Root.child(
				div()
					.id(("pv-card", I))
					.absolute()
					.left(px(X))
					.top(px(Y))
					.w(px(W))
					.h(px(H))
					.rounded(px(7.))
					.when(Hot, |D| D.bg(CardHot))
					.cursor_pointer()
					.on_hover(Cx.listener(move |This, On: &bool, _, Cx| This.hover_card(I, *On, Cx)))
					.on_click(Cx.listener(move |_, _, _, Cx| activate_window(Win, Cx)))
					.on_mouse_up(MouseButton::Middle, Cx.listener(move |_, _, _, Cx| {
						if middle_closes(Cx) {
							close_window(Win, Cx);
						}
					}))
					.child(PictureBox)
					.child(Row),
			);
		}
		Root.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::with_alpha;

	#[test]
	fn an_open_preview_tracks_taskbar_changes_without_reopening_a_closed_card() {

		use super::{WinRef, updated_cards};
		let Main = WinRef { hwnd: 1, pid: 10 };
		let Pet = WinRef { hwnd: 2, pid: 10 };
		let Hidden = updated_cards(&[Main, Pet], &[1, 2, 3], &[1, 3], |_| panic!("no new window"));
		assert_eq!(Hidden, [Main]);
		let Restored = updated_cards(&Hidden, &[1, 3], &[1, 3, 2], |H| (H == 2).then_some(Pet));
		assert_eq!(Restored, [Main, Pet]);

	}

	#[test]
	fn the_previews_are_on_by_default_and_a_file_from_before_them_reads_as_on() {

		assert!(crate::settings::Settings::default().dock_hover_previews);
		assert!(crate::settings::Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap().dock_hover_previews, "a file from before it: on");
		let Off = crate::settings::Settings { dock_hover_previews: false, ..Default::default() };
		let Back = crate::settings::Settings::parse_lenient_pub(&toml::to_string_pretty(&Off).unwrap()).unwrap();
		assert!(!Back.dock_hover_previews, "off survives a save and a load");
		assert!(crate::settings::Settings::parse_lenient_pub("dock_hover_previews = \"nein\"\n").unwrap().dock_hover_previews, "a wrong value falls back to the default");

	}

	#[test]
	fn a_wash_keeps_its_colour_and_takes_the_opacity() {

		let C = with_alpha(gpui::rgb(0x000000).into(), 0.28);
		assert!((C.a - 0.28).abs() < 1e-6);
		assert_eq!(C.l, 0.0);

	}
}
