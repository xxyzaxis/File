use gpui::*;
use fw_win::dock::layout::Rect;

use super::host::{self, MonId};
use super::plan;

struct Strip {
	mon: MonId,
	handle: AnyWindowHandle,
	hwnd: isize,
	rect: Rect,
	behind: isize,
}

#[derive(Default)]
struct Strips(Vec<Strip>);

impl Global for Strips {}

pub(super) struct Want {
	pub mon: MonId,
	pub band: Rect,
	pub dark: bool,
	pub behind: isize,
}

struct StripView {
	dark: bool,
}

impl Render for StripView {
	fn render(&mut self, Window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {

		Window.keep_left_to_right(true);
		div().size_full().child(crate::seasonal::snow_strip(self.dark))

	}
}

pub(super) fn sync(Wanted: Vec<Want>, Cx: &mut App) {

	let Wanted: Vec<Want> = if crate::seasonal::on_dock(Cx) { Wanted } else { Vec::new() };
	let Have: Vec<Strip> = if Cx.has_global::<Strips>() { std::mem::take(&mut Cx.global_mut::<Strips>().0) } else { Vec::new() };
	let Had: Vec<MonId> = Have.iter().map(|X| X.mon).collect();
	let Rects: Vec<Option<Rect>> = Wanted.iter().map(|W| strip_rect(W.band, scale_of(W.mon, Cx))).collect();
	let mut Kept = Vec::new();
	for S in Have {
		let Same = Wanted.iter().zip(&Rects).find(|(W, _)| W.mon == S.mon).is_some_and(|(W, R)| *R == Some(S.rect) && W.behind == S.behind);
		match Same {
			true if fw_win::window::exists(S.hwnd) => Kept.push(S),
			_ => {
				let _ = S.handle.update(Cx, |_, Window, _| Window.remove_window());
			}
		}
	}
	let Missing: Vec<&Want> = Wanted.iter().filter(|W| !Kept.iter().any(|S| S.mon == W.mon)).collect();
	for W in Missing {
		if let Some(S) = open(W, Cx) {
			Kept.push(S);
		}
	}
	let After: Vec<MonId> = Kept.iter().map(|X| X.mon).collect();
	Cx.set_global(Strips(Kept));
	if Had != After {
		Cx.refresh_windows();
	}

}

pub(super) fn covers(Mon: MonId, Cx: &App) -> bool {
	Cx.try_global::<Strips>().is_some_and(|S| S.0.iter().any(|X| X.mon == Mon))
}

pub(super) fn stop(Cx: &mut App) {
	sync(Vec::new(), Cx);
}

fn scale_of(Mon: MonId, Cx: &App) -> f32 {
	host::dock_monitors(Cx).into_iter().find(|(Id, _)| *Id == Mon).map_or(1.0, |(_, M)| M.scale())
}

fn strip_rect(Band: Rect, Scale: f32) -> Option<Rect> {

	let H = (10.0f32 * Scale).ceil() as i32;
	(Band.width() > 0 && Band.height() > H).then(|| Rect::new(Band.left, Band.top, Band.right, Band.top + H))

}

fn open(W: &Want, Cx: &mut App) -> Option<Strip> {

	let Scale = scale_of(W.mon, Cx);
	let rect = strip_rect(W.band, Scale)?;
	let (X, Y, Width, Height) = plan::logical(rect, Scale);
	let Dark = W.dark;
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(X), px(Y)), size(px(Width), px(Height))))),
		window_min_size: Some(size(px(1.0), px(1.0))),
		titlebar: None,
		focus: false,
		show: true,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: WindowBackgroundAppearance::Transparent,
		..Default::default()
	};
	let Handle = match Cx.open_window_sync(Opts, move |_, Cx| Cx.new(|_| StripView { dark: Dark })) {
		Ok(H) => H,
		Err(E) => {
			log::warn!("dock: the bar's snow could not be opened: {E:#}");
			return None;
		}
	};
	let Hwnd = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).ok()?;
	fw_win::window::place_quietly(Hwnd, [rect.left, rect.top, rect.right, rect.bottom]);
	fw_win::window::set_border_color(Hwnd, 0xFFFF_FFFE);
	fw_win::dock::hit::set_region(Hwnd, &[fw_win::dock::hit::Part::Rect(Rect::new(0, 0, rect.width(), rect.height()))]);
	fw_win::window::set_click_through(Hwnd);
	fw_win::glass::exclude_from_capture(Hwnd, true);
	fw_win::window::place_behind(Hwnd, W.behind);
	Some(Strip { mon: W.mon, handle: Handle.into(), hwnd: Hwnd, rect, behind: W.behind })

}
