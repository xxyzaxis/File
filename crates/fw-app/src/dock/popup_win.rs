use gpui::*;
use fw_win::dock::layout::Rect;

pub fn open_hidden<V: Render + 'static>(
	Initial: (f32, f32),
	Display: Option<DisplayId>,
	Near: Rect,
	Scale: f32,
	OnClose: fn(&mut App),
	Build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
	Cx: &mut App,
) -> Option<WindowHandle<V>> {

	let (X, Y, _, _) = super::plan::logical(Near, Scale);
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(X), px(Y)), size(px(Initial.0), px(Initial.1))))),
		display_id: Display,
		titlebar: None,
		focus: false,
		show: false,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: WindowBackgroundAppearance::Transparent,
		inactive_frame_interval: None,
		..Default::default()
	};
	match Cx.open_window_sync(Opts, move |Window, Cx| Cx.new(|Cx| Build(Window, Cx))) {
		Ok(H) => {
			let _ = H.update(Cx, |_, Window, Cx| {
				Window.on_window_should_close(Cx, move |_, Cx| {
					Cx.defer(OnClose);
					false
				});
			});
			Some(H)
		}
		Err(E) => {
			log::error!("dock: cannot make a pop-up window: {E:#}");
			None
		}
	}

}

pub fn anchor_basis(Cx: &App) -> Option<(f32, Rect, Rect)> {

	let (Scale, Work) = super::host::monitor_work(Cx)?;
	let Glass = super::host::popup_glass_rect_on(super::host::active(Cx), Cx)?;
	Some((Scale, Work, Glass))

}
