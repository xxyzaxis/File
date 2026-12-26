pub mod keys;
mod view;

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::*;
use fw_win::dock::panel as geo;
use fw_win::switcher::activate::{self, Outcome, Win32Ops};
use fw_win::switcher::chord::{Effect, Scope};
use fw_win::switcher::layout;
use fw_win::switcher::session::Session;
use fw_win::switcher::{ComRoute, Options};

pub use view::{SwitcherView, forget_icons};

pub const ARG: &str = "--switcher-preview";

#[derive(Clone)]
pub struct OpenRequest {
	pub scope: Scope,
	pub backwards: bool,
	pub hooked: bool,
	pub on_closed: Option<Rc<dyn Fn(Closing, &mut App)>>,
}

impl Default for OpenRequest {
	fn default() -> Self {
		OpenRequest { scope: Scope::AllWindows, backwards: false, hooked: false, on_closed: None }
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closing {
	Chosen(isize),
	Cancelled,
	LostForeground,
}

struct Active {
	handle: WindowHandle<SwitcherView>,
	on_closed: Option<Rc<dyn Fn(Closing, &mut App)>>,
}
impl Global for Active {}

pub fn is_open(Cx: &App) -> bool {
	Cx.has_global::<Active>()
}

pub fn open_preview(Cx: &mut App) -> bool {
	open(OpenRequest::default(), Cx)
}

pub fn open_task_view(Cx: &mut App) -> bool {

	if is_open(Cx) {
		apply_effect(Effect::Step { backwards: false }, Cx);
		return true;
	}
	open(OpenRequest::default(), Cx)

}

pub fn open(Req: OpenRequest, Cx: &mut App) -> bool {

	if is_open(Cx) {
		return true;
	}
	let Started = Instant::now();
	let Some(Mon) = fw_win::switcher::monitor_at_cursor() else {
		log::warn!("switcher: no monitor under the pointer");
		return false;
	};
	let Listing = fw_win::switcher::list(ComRoute::OwnThread, Options::default());
	let ListedAt = Started.elapsed();
	let Previous = fw_win::dock::foreground_root();
	let mut session = Session::open_from(Listing.items, Req.scope, Req.backwards, Listing.front_listed);
	let Plan = layout::plan(session.items().len(), Mon.work, Mon.scale());
	session.fit(&Plan);
	let Dark = fw_win::accent::system_is_dark();

	let Display = DisplayId::new(Mon.handle as u64);
	let (W, H) = Plan.window_logical();
	let Bounds = Bounds::centered(Some(Display), size(px(W), px(H)), Cx);
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds)),
		display_id: Some(Display),
		titlebar: None,
		focus: false,
		show: false,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: WindowBackgroundAppearance::Transparent,
		..Default::default()
	};
	let Hooked = Req.hooked;
	let Opened = Cx.open_window_sync(Opts, move |Window, Cx| Cx.new(|Cx| SwitcherView::new(session, Plan, Mon.work, Previous, Dark, Hooked, Window, Cx)));
	let Handle = match Opened {
		Ok(H) => H,
		Err(E) => {
			log::error!("switcher: cannot make the window: {E:#}");
			return false;
		}
	};
	let CreatedAt = Started.elapsed();
	let Ok(Hwnd) = Handle.update(Cx, |V, _, _| V.hwnd()) else { return false };
	if Hooked {
		fw_win::window::answer_no_activate(Hwnd);
	}
	Cx.set_global(Active { handle: Handle, on_closed: Req.on_closed });
	let Counts = Listing.counts;
	let Took = Listing.took;
	Cx.spawn(async move |Cx| {
		fw_win::window::set_dark_mode(Hwnd, Dark);
		fw_win::switcher::mark_shell_window(Hwnd);
		geo::show_at(Hwnd, Plan.window);
		geo::show_at(Hwnd, Plan.window);
		if !Hooked {
			fw_win::window::bring_to_front_quietly(Hwnd);
		}
		let ShownAt = Started.elapsed();
		let (Cards, Live) = Cx.update(|Cx| Handle.update(Cx, |V, Window, Cx| {
			V.on_shown(Window, Cx);
			V.counts()
		})
		.unwrap_or((0, 0)));
		log::info!(
			"switcher: opened in {:?}: listing {:?} (facts {:?}, desktops {:?}, items {:?}; {} windows seen, {} listed, {} minimized, {} suspended, {} on other desktops), window made at {:?}, shown at {:?}, pictures and glass done at {:?}; {Cards} cards, {Live} live pictures",
			Started.elapsed(),
			ListedAt,
			Took.facts,
			Took.desktops,
			Took.items,
			Counts.windows_seen,
			Counts.listed,
			Counts.minimized,
			Counts.suspended,
			Counts.on_other_desktop,
			CreatedAt,
			ShownAt,
			Started.elapsed(),
		);
	})
	.detach();
	true

}

pub fn apply_effect(Effect: Effect, Cx: &mut App) {

	let Some(Active) = Cx.try_global::<Active>().map(|A| A.handle) else { return };
	let _ = Active.update(Cx, |V, _, Cx| V.apply(Effect, Cx));

}

const ACTIVATE_LIMIT: Duration = Duration::from_millis(1500);

async fn within<T>(Answer: impl Future<Output = T>, Limit: impl Future<Output = ()>) -> Option<T> {
	match futures::future::select(std::pin::pin!(Answer), std::pin::pin!(Limit)).await {
		futures::future::Either::Left((t, _)) => Some(t),
		futures::future::Either::Right(_) => None,
	}
}

pub fn close(How: Closing, Cx: &mut App) {

	let Some((Active, OnClosed)) = Cx.try_global::<Active>().map(|A| (A.handle, A.on_closed.clone())) else { return };
	Cx.remove_global::<Active>();
	Cx.spawn(async move |Cx| {
		let Outcome = match How {
			Closing::Chosen(Hwnd) => {
				let (Tx, Rx) = futures::channel::oneshot::channel();
				std::thread::spawn(move || {
					let _ = Tx.send(activate::activate(&mut Win32Ops, Hwnd));
				});
				let Limit = Cx.background_executor().timer(ACTIVATE_LIMIT);
				let Came = within(Rx, Limit).await;
				if Came.is_none() {
					log::warn!("switcher: the chosen window's program does not answer; the switcher goes without waiting for it");
				}
				Came.and_then(Result::ok)
			}
			_ => None,
		};
		let Gone = Cx.update(|Cx| {
			Active
				.update(Cx, |V, Window, Cx| {
					if crate::fluent_menu::is_open_for(Window.window_handle().window_id(), Cx) {
						crate::fluent_menu::close(Window, Cx);
					}
					let Ids = (V.hwnd(), V.previous());
					V.teardown(Cx);
					Window.remove_window();
					Ids
				})
				.ok()
		});
		if let (Some((Hwnd, Previous)), Closing::Cancelled) = (Gone, How) {
			let Fg = fw_win::dock::foreground_root();
			if let Some(Target) = geo::restore_to(Previous, Fg, Hwnd, geo::exists(Previous)) {
				geo::give_back(Target);
			}
		}
		match Outcome {
			Some(Outcome::Done) | None => {}
			Some(Outcome::Gone) => log::debug!("switcher: the chosen window is gone"),
			Some(Outcome::Flashed) => log::info!("switcher: the chosen window would not come forward; its button flashes"),
		}
		if let Some(F) = OnClosed {
			Cx.update(|Cx| F(How, Cx));
		}
	})
	.detach();

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_switcher_does_not_wait_for_ever_for_the_chosen_window() {

		use super::within;
		use futures::executor::block_on;
		use std::future::{pending, ready};
		assert_eq!(block_on(within(pending::<u8>(), ready(()))), None);
		assert_eq!(block_on(within(ready(7u8), pending())), Some(7));

	}
}
