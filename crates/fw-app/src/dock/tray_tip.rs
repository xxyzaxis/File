use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::*;
use fw_win::dock::island;
use fw_win::dock::layout::Rect;
use fw_win::dock::panel as geo;
use fw_win::dock::tray_tip::{self as rules, TipInput, TipMachine, TipOutput};

use super::backdrop::IslandGlass;
use super::host;
use super::popup_win;
use super::tray_source::IconKey;
use crate::glass_watch::{self, PopupGlass};

const LOOK_EVERY: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
	pub key: IconKey,
	pub text: String,
	pub rect: Rect,
	pub clear_top: i32,
}

struct Made {
	handle: WindowHandle<TipView>,
	hwnd: isize,
}

struct TipHost {
	machine: TipMachine<IconKey>,
	anchor: Option<Anchor>,
	shown_for: Option<Anchor>,
	made: Option<Made>,
	t0: Instant,
	timer: Option<Task<()>>,
	looker: Option<Task<()>>,
	shown: bool,
	generation: u64,
}

impl Global for TipHost {}

fn host_g(Cx: &mut App) -> &mut TipHost {

	if !Cx.has_global::<TipHost>() {
		Cx.set_global(TipHost { machine: TipMachine::new(), anchor: None, shown_for: None, made: None, t0: Instant::now(), timer: None, looker: None, shown: false, generation: 0 });
	}
	Cx.global_mut::<TipHost>()

}

pub fn hover(Anchor: Option<Anchor>, Cx: &mut App) {

	let Input = match Anchor {
		Some(A) => {
			let Key = A.key;
			host_g(Cx).anchor = Some(A);
			TipInput::Icon(Some(Key))
		}
		None => TipInput::Icon(None),
	};
	feed(Input, Cx);

}

pub fn update(Anchor: Option<Anchor>, Cx: &mut App) {

	let Some(H) = Cx.try_global::<TipHost>() else { return };
	let Some(Open) = H.machine.shown().copied() else { return };
	match Anchor {
		Some(A) if A.key == Open => {
			let Same = H.shown_for.as_ref() == Some(&A);
			host_g(Cx).anchor = Some(A);
			if !Same {
				Cx.defer(move |Cx| show_now(Open, Instant::now(), Cx));
			}
		}
		_ => dismiss(Cx),
	}

}

pub fn press(Cx: &mut App) {
	if Cx.has_global::<TipHost>() {
		feed(TipInput::Press, Cx);
	}
}

pub fn block(On: bool, Cx: &mut App) {
	if On || Cx.has_global::<TipHost>() {
		feed(TipInput::Block(On), Cx);
	}
}

pub fn dismiss(Cx: &mut App) {

	if !Cx.has_global::<TipHost>() {
		return;
	}
	let Out = Cx.global_mut::<TipHost>().machine.dismiss();
	act(Out, Cx);
	rearm(Cx);

}

pub fn window_ids(Cx: &App) -> Vec<WindowId> {
	Cx.try_global::<TipHost>().and_then(|H| H.made.as_ref().map(|M| M.handle.window_id())).into_iter().collect()
}

pub fn shutdown(Cx: &mut App) {

	if !Cx.has_global::<TipHost>() {
		return;
	}
	let Host = Cx.remove_global::<TipHost>();
	if let Some(M) = Host.made {
		let _ = M.handle.update(Cx, |V, Window, Cx| {
			V.on_hidden(Cx);
			Window.remove_window();
		});
	}

}

fn feed(Input: TipInput<IconKey>, Cx: &mut App) {

	let Host = host_g(Cx);
	let Now = Host.t0.elapsed().as_millis() as u64;
	let Out = Host.machine.input(Now, Input);
	act(Out, Cx);
	rearm(Cx);

}

fn act(Out: TipOutput<IconKey>, Cx: &mut App) {
	match Out {
		TipOutput::Show(Key) | TipOutput::Swap(Key) => {
			let Started = Instant::now();
			Cx.spawn(async move |Cx| {
				Cx.update(|Cx| show_now(Key, Started, Cx));
			})
			.detach();
		}
		TipOutput::Hide => {
			Cx.spawn(async move |Cx| {
				let Some((Handle, Hwnd)) = Cx.update(hide_begin) else { return };
				geo::hide(Hwnd);
				Cx.update(|Cx| {
					let _ = Handle.update(Cx, |V, _, Cx| V.on_hidden(Cx));
				});
			})
			.detach();
		}
		TipOutput::Nothing => {}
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

	let Some(Host) = Cx.try_global::<TipHost>() else { return };
	let Now = Host.t0.elapsed().as_millis() as u64;
	let Out = Cx.global_mut::<TipHost>().machine.tick(Now);
	act(Out, Cx);
	rearm(Cx);

}

fn on_window_close(Cx: &mut App) {
	dismiss(Cx);
}

fn ensure_window(IslandGlass: &Rc<RefCell<IslandGlass>>, Cx: &mut App) -> Option<(WindowHandle<TipView>, isize, bool)> {

	if let Some(M) = Cx.try_global::<TipHost>().and_then(|H| H.made.as_ref()) {
		return Some((M.handle, M.hwnd, false));
	}
	let (Scale, _, Glass) = popup_win::anchor_basis(Cx)?;
	let Display = Cx.primary_display().map(|D| D.id());
	let Isl = IslandGlass.clone();
	let Initial = rules::size(0.0, 1);
	let Handle = popup_win::open_hidden(Initial, Display, Glass, Scale, on_window_close, move |_, _| TipView::new(Isl), Cx)?;
	let Hwnd = Handle
		.update(Cx, |V, Window, _| {
			let H = crate::look::window::hwnd_of(Window);
			V.hwnd = H;
			H
		})
		.ok()
		.filter(|H| *H != 0)?;
	if let Err(E) = island::make_popup(Hwnd) {
		log::warn!("tray: the tip window could not be styled: {E:#}");
	}
	host_g(Cx).made = Some(Made { handle: Handle, hwnd: Hwnd });
	Some((Handle, Hwnd, true))

}

fn show_now(Key: IconKey, Started: Instant, Cx: &mut App) {

	let Some(H) = Cx.try_global::<TipHost>() else { return };
	if H.machine.shown() != Some(&Key) {
		return;
	}
	let Some(Anchor) = H.anchor.clone().filter(|A| A.key == Key) else { return };
	if host::is_fullscreen(Cx) {
		dismiss(Cx);
		return;
	}
	let Some((Scale, Work, _)) = popup_win::anchor_basis(Cx) else { return };
	let Some(IslandGlass) = super::tray_strip::island_glass(Cx) else { return };
	let Some((Handle, Hwnd, MadeNow)) = ensure_window(&IslandGlass, Cx) else {
		log::warn!("tray: cannot make the tip window");
		return;
	};
	let (Width, Lines) = Handle.update(Cx, |_, Window, _| measure(&Anchor.text, Window)).ok().flatten()
		.unwrap_or_else(|| (rules::MAX_TEXT_W, Anchor.text.lines().count().max(4)));
	let Size = rules::size(Width, Lines);
	let rect = if host::vertical(Cx) && let Some(Glass) = host::current_glass_rect_on(host::MonId::HOME, host::Kind::Right, Cx).filter(|G| G.covers(&Anchor.rect)) {
		fw_win::dock::preview::beside_icon((Anchor.rect.top + Anchor.rect.bottom) / 2, Glass.left, Size, Scale, host::side_size_on(host::MonId::HOME, Cx), Work)
	} else {
		rules::rect((Anchor.rect.left + Anchor.rect.right) / 2, Anchor.clear_top.min(Anchor.rect.top), Anchor.rect.bottom, Size, Scale, Work)
	};
	let Dark = IslandGlass.borrow().dark();
	let Text = Anchor.text.clone();
	let _ = Handle.update(Cx, |V, _, Cx| V.set_text(Text, Cx));
	let Generation = {
		let Host = host_g(Cx);
		Host.generation += 1;
		Host.shown = true;
		Host.shown_for = Some(Anchor.clone());
		Host.generation
	};
	Cx.spawn(async move |Cx| {
		let _ = Handle.update(Cx, |_, Window, _| Window.refresh());
		Cx.background_executor().timer(Duration::from_millis(17)).await;
		if Cx.update(|Cx| Cx.try_global::<TipHost>().is_none_or(|H| H.generation != Generation)) {
			return;
		}
		fw_win::window::set_dark_mode(Hwnd, Dark);
		geo::show_at(Hwnd, rect);
		Cx.update(|Cx| {
			let _ = Handle.update(Cx, |V, _, Cx| V.on_shown(Dark, Cx));
			log::debug!("tray: tip shown in {:?}{}", Started.elapsed(), if MadeNow { "; window made for it" } else { "" });
			start_looking(Generation, Anchor.rect, Cx);
		});
	})
	.detach();

}

fn measure(Text: &str, Window: &Window) -> Option<(f32, usize)> {

	let Text: SharedString = Text.to_string().into();
	let Run = Window.text_style().to_run(Text.len());
	match Window.text_system().shape_text(Text, px(12.0f32), &[Run], Some(px(rules::MAX_TEXT_W)), None) {
		Ok(Lines) => Some((
			Lines.iter().map(|L| f32::from(L.width())).fold(0.0, f32::max),
			Lines.iter().map(|L| L.wrap_boundaries().len() + 1).sum(),
		)),
		Err(E) => {
			log::warn!("tray: the tip's text could not be measured: {E:#}");
			None
		}
	}

}

fn hide_begin(Cx: &mut App) -> Option<(WindowHandle<TipView>, isize)> {

	let H = Cx.try_global::<TipHost>()?;
	if H.machine.shown().is_some() || !H.shown {
		return None;
	}
	let Made = H.made.as_ref()?;
	let (Handle, Hwnd) = (Made.handle, Made.hwnd);
	let H = Cx.global_mut::<TipHost>();
	H.shown = false;
	H.shown_for = None;
	H.generation += 1;
	H.looker = None;
	Some((Handle, Hwnd))

}

fn start_looking(Generation: u64, Icon: Rect, Cx: &mut App) {

	let Task = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(LOOK_EVERY).await;
			if !Cx.update(|Cx| look_once(Generation, Icon, Cx)) {
				break;
			}
		}
	});
	let Host = host_g(Cx);
	if Host.generation == Generation {
		Host.looker = Some(Task);
	}

}

fn look_once(Generation: u64, Icon: Rect, Cx: &mut App) -> bool {

	let Some(H) = Cx.try_global::<TipHost>() else { return false };
	if !H.shown || H.generation != Generation {
		return false;
	}
	if host::is_fullscreen(Cx) {
		dismiss(Cx);
		return false;
	}
	if geo::cursor().is_some_and(|C| rules::pointer_off(C, Icon)) {
		feed(TipInput::Icon(None), Cx);
		return Cx.try_global::<TipHost>().is_some_and(|H| H.generation == Generation && H.machine.shown().is_some());
	}
	true

}

pub struct TipView {
	island: Rc<RefCell<IslandGlass>>,
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	text: SharedString,
}

impl TipView {
	fn new(Island: Rc<RefCell<IslandGlass>>) -> Self {
		TipView { island: Island, hwnd: 0, popup: None, _watch: None, shown: false, text: SharedString::default() }
	}

	fn set_text(&mut self, Text: String, Cx: &mut Context<Self>) {

		self.text = Text.into();
		self.shown = true;
		Cx.notify();

	}

	fn on_shown(&mut self, Dark: bool, Cx: &mut Context<Self>) {

		if self.popup.is_none() && self.shown {
			self.popup = Some(PopupGlass::start_dock_panel(self.hwnd, Dark));
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.popup.as_mut()));
		}
		Cx.notify();

	}

	fn on_hidden(&mut self, Cx: &mut Context<Self>) {

		self.popup = None;
		self._watch = None;
		self.shown = false;
		self.text = SharedString::default();
		Cx.notify();

	}
}

impl Render for TipView {
	fn render(&mut self, Window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown {
			return div().size_full().into_any_element();
		}
		let (Pal, _) = host::frame_palette(&self.island, Window);
		let Dark = Pal.mix < 0.5;
		let Fill = glass_watch::dock_panel_fill(Dark, self.popup.as_ref().is_none_or(|G| G.fallback()));
		let Lines = rules::lines_in_height(f32::from(Window.viewport_size().height));
		div()
			.size_full()
			.bg(Fill)
			.text_color(Pal.text().hsla())
			.text_size(px(12.0f32))
			.px(px(rules::PAD_X))
			.py(px(rules::PAD_Y))
			.child(div().w_full().line_height(px(rules::LINE_H)).line_clamp(Lines).text_ellipsis().child(self.text.clone()))
			.into_any_element()

	}
}
