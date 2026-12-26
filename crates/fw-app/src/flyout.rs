use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::*;
use fw_ui::look::Popup;
use fw_ui::v_flex;

use crate::glass_watch::{self, PopupGlass};
#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;
use crate::theme::Palette;

pub type Body = Rc<dyn Fn(&Palette, &mut Window, &mut App) -> AnyElement>;

struct Host {
	window: Option<AnyWindowHandle>,
	key: &'static str,
	closed: Option<(&'static str, Instant)>,
}
impl Global for Host {}

fn host(Cx: &mut App) -> &mut Host {

	if !Cx.has_global::<Host>() {
		Cx.set_global(Host { window: None, key: "", closed: None });
	}
	Cx.global_mut::<Host>()

}

pub fn is_open(Cx: &App) -> bool {
	Cx.try_global::<Host>().is_some_and(|H| H.window.is_some())
}

pub fn close(Cx: &mut App) {
	if let Some(W) = host(Cx).window.take() {
		gpui_platform_windows::KEEP_ACTIVE_LOOK.store(false, std::sync::atomic::Ordering::Relaxed);
		let _ = W.update(Cx, |_, Window, _| Window.remove_window());
	}
}

pub fn toggle(Key: &'static str, Pos: Point<Pixels>, Width: f32, Body: Body, ExplorerStyle: bool, Owner: &mut Window, Cx: &mut App) {

	let H = host(Cx);
	if H.window.is_some() && H.key == Key {
		close(Cx);
		return;
	}
	if H.closed.is_some_and(|(K, T)| K == Key && T.elapsed() < Duration::from_millis(350)) {
		H.closed = None;
		return;
	}
	close(Cx);
	let Vw = f32::from(Owner.viewport_size().width);
	let X = f32::from(Pos.x).min(Vw - Width - 8.).max(8.);
	let mut Origin = Owner.bounds().origin + point(px(X), Pos.y);
	if let Some(Area) = Owner.display(Cx).map(|D| D.bounds()) {
		let Right = Area.origin.x + Area.size.width - px(Width + 8.);
		Origin.x = Origin.x.min(Right).max(Area.origin.x + px(8.));
	}
	let Palette = Palette::for_window(Owner);
	let Dark = Palette.dark;
	let Surface = crate::theme::popup(Cx, Palette.liquid, ExplorerStyle);
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(Origin, size(px(Width), px(80.))))),
		display_id: crate::theme::popup_display(Owner, Cx),
		titlebar: None,
		focus: true,
		show: true,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: Surface.background(true),
		..Default::default()
	};
	gpui_platform_windows::KEEP_ACTIVE_LOOK.store(true, std::sync::atomic::Ordering::Relaxed);
	let R = Cx.open_window_sync(Opts, move |W, Cx| {
		let Hwnd = crate::theme::style_popup(W, Cx, Dark, Surface.glass());
		crate::glass::keep_out_of_capture(Hwnd);
		Cx.new(|Cx| FlyoutView::new(Key, Width, Body, Surface, Dark, W, Cx))
	});
	match R {
		Ok(W) => {
			let H = host(Cx);
			H.window = Some(W.into());
			H.key = Key;
		}
		Err(E) => {
			gpui_platform_windows::KEEP_ACTIVE_LOOK.store(false, std::sync::atomic::Ordering::Relaxed);
			log::warn!("flyout: {E:#}")
		}
	}

}

struct FlyoutView {
	key: &'static str,
	width: f32,
	body: Body,
	surface: Popup,
	focus: FocusHandle,
	glass: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	_subs: Vec<Subscription>,
}

impl FlyoutView {
	fn new(
		Key: &'static str,
		Width: f32,
		Body: Body,
		Surface: Popup,
		Dark: bool,
		Window: &mut Window,
		Cx: &mut Context<Self>,
	) -> Self {

		let Subs = vec![crate::fluent_menu::observe_lost(Window, Cx, |This: &mut Self, _, Cx| {
			let Key = This.key;
			Cx.defer(move |Cx| {
				let h = host(Cx);
				if h.key == Key && h.window.is_some() {
					h.closed = Some((Key, Instant::now()));
					close(Cx);
				}
			});
		})];
		let Focus = Cx.focus_handle();
		Window.focus(&Focus, Cx);
		let Glass = Surface.glass().then(|| PopupGlass::start(crate::look::window::hwnd_of(Window), Dark));
		let Watch = Glass.is_some().then(|| glass_watch::watch(Cx, |This: &mut Self| This.glass.as_mut()));
		Self { key: Key, width: Width, body: Body, surface: Surface, focus: Focus, glass: Glass, _watch: Watch, _subs: Subs }

	}
}

impl Render for FlyoutView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Content = (self.body)(&P, Window, Cx);
		let Vh = Window.viewport_size().height;
		let Width = self.width;
		self.surface.panel(v_flex(), P.border)
			.size_full()
			.bg(P.popup_fill(self.surface, self.glass.as_ref()))
			.track_focus(&self.focus)
			.font_family(Cx.global::<fw_ui::Theme>().font_family.clone())
			.text_color(P.text)
			.on_key_down(|Ev: &KeyDownEvent, _, Cx| {
				if Ev.keystroke.key == "escape" {
					Cx.defer(close);
				}
			})
			.child(
				div().relative().w_full().child(Content).child(
					canvas(
						move |B, Window, _| {
							let H = B.size.height.ceil();
							if (f32::from(H) - f32::from(Vh)).abs() > 1. {
								Window.on_next_frame(move |W, _| W.resize(size(px(Width), H)));
							}
						},
						|_, _, _, _| {},
					)
					.absolute()
					.inset_0(),
				),
			)

	}
}
