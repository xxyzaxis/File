use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, GraphicalEnvironment, WindowBounds, WindowingRequest};

use crate::workspace::WindowStart;

static TRIED: AtomicBool = AtomicBool::new(false);
static SWITCHING: AtomicBool = AtomicBool::new(false);

pub(crate) fn switching() -> bool {
	SWITCHING.load(Ordering::Relaxed)
}

pub(crate) fn open_on_x11(Start: WindowStart, Bounds: Option<WindowBounds>, Cx: &mut App) -> bool {

	let Some(Wayland) = Cx.graphical_environment() else { return false };
	let Some(X11) = x11_of(&Wayland) else { return false };
	if !Cx.windows().is_empty() || TRIED.swap(true, Ordering::Relaxed) {
		return false;
	}
	log::warn!("the window could not be drawn on Wayland: opening it through Xwayland ({:?})", X11.x11_display);
	SWITCHING.store(true, Ordering::Relaxed);
	Cx.spawn(async move |Cx| {
		let Switched = match Cx.update(|Cx| Cx.request_windowing(WindowingRequest::Headless)).await {
			Ok(()) => {
				let OnX11 = Cx.update(|Cx| Cx.request_windowing(WindowingRequest::Windowed(X11))).await;
				if OnX11.is_err() {
					let _ = Cx.update(|Cx| Cx.request_windowing(WindowingRequest::Windowed(Wayland))).await;
				}
				OnX11
			}
			Err(E) => Err(E),
		};
		SWITCHING.store(false, Ordering::Relaxed);
		match Switched {
			Ok(()) => {
				Cx.update(|Cx| crate::open_main_window_handle(Start, None, Bounds, Cx));
			}
			Err(E) => log::error!("switching to Xwayland: {E:#}"),
		}
	})
	.detach();
	true

}

fn x11_of(Env: &GraphicalEnvironment) -> Option<GraphicalEnvironment> {

	let Set = |V: &Option<std::ffi::OsString>| V.as_ref().is_some_and(|V| !V.is_empty());
	if !Set(&Env.wayland_display) || !Set(&Env.x11_display) {
		return None;
	}
	let mut X11 = Env.clone();
	X11.wayland_display = None;
	Some(X11)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn env(Wayland: Option<&str>, X11: Option<&str>) -> GraphicalEnvironment {
		GraphicalEnvironment {
			wayland_display: Wayland.map(Into::into),
			x11_display: X11.map(Into::into),
			xdg_runtime_dir: Some("/run/user/1000".into()),
			..Default::default()
		}
	}

	#[test]
	fn a_wayland_session_with_xwayland_gives_its_x_server() {

		let X11 = x11_of(&env(Some("wayland-0"), Some(":0"))).unwrap();
		assert_eq!(X11.wayland_display, None);
		assert_eq!(X11.x11_display.as_deref(), Some(std::ffi::OsStr::new(":0")));
		assert_eq!(X11.xdg_runtime_dir.as_deref(), Some(std::ffi::OsStr::new("/run/user/1000")));

	}

	#[test]
	fn no_switch_without_both_servers() {

		assert!(x11_of(&env(None, Some(":0"))).is_none());
		assert!(x11_of(&env(Some("wayland-0"), None)).is_none());
		assert!(x11_of(&env(Some("wayland-0"), Some(""))).is_none());
		assert!(x11_of(&env(Some(""), Some(":0"))).is_none());

	}
}
