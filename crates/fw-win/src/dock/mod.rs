pub mod appmenu;
pub mod attention;
pub mod badges;
pub mod band;
pub mod band_backdrop;
pub mod calendar;
pub mod clock;
pub mod corners;
pub mod covered;
pub mod dragkeys;
pub mod empty_spot;
pub mod fullscreen;
pub mod gaps;
pub mod ghost;
pub mod grow;
pub mod hyperisland;
pub mod grow_panels;
pub mod hit;
pub mod hover;
pub mod icon_shadow;
pub mod iconload;
pub mod iconpick;
pub mod icons;
pub mod iconwatch;
pub mod identity;
pub mod island;
pub mod lang_hint;
pub mod launch;
pub mod layout;
pub mod linkicon;
pub mod magnify;
pub mod model;
pub mod monitors;
pub mod ownpins;
pub mod panel;
pub mod pinorder;
pub mod pins;
pub mod preview;
pub mod recents;
pub mod searchmark;
pub mod power;
pub mod resample;
pub mod startapps;
pub mod startdrag;
pub mod startkeys;
pub mod startlist;
pub mod startpage;
pub mod startpane;
pub mod startpins;
pub mod startrecent;
pub mod startuser;
pub mod status_order;
pub mod size;
pub mod spring;
pub mod size_live;
pub mod system;
pub mod taskmgr;
pub mod thin;
pub mod toastpos;
pub mod tray_order;
pub mod tray_strip;
pub mod tray_tip;
pub mod triggers;
pub mod winmove;
pub mod winops;
pub mod zoomwatch;

pub use layout::{Islands, Rect, Widths};
pub use model::{ClickAction, DockApp, DockItem, HiddenPlaces, IconMiddleClick, IconSource, Launch, PinnedApp, Place};
pub use system::{DockSystem, MonitorInfo, SystemEvent, primary_monitor};

pub fn foreground_root() -> isize {
	root_in_front(unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }).0 as isize
}

fn root_in_front(Fg: windows::Win32::Foundation::HWND) -> windows::Win32::Foundation::HWND {

	use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GA_ROOTOWNER, GWL_EXSTYLE, GetAncestor, GetWindowLongPtrW, WS_EX_APPWINDOW};
	unsafe {
		if Fg.0.is_null() {
			return Fg;
		}
		let OwnButton = GetWindowLongPtrW(Fg, GWL_EXSTYLE) as u32 & WS_EX_APPWINDOW.0 != 0;
		choose_root(Fg, GetAncestor(Fg, GA_ROOTOWNER), GetAncestor(Fg, GA_ROOT), OwnButton)
	}

}

fn choose_root(
	Fg: windows::Win32::Foundation::HWND,
	Owner: windows::Win32::Foundation::HWND,
	Root: windows::Win32::Foundation::HWND,
	OwnButton: bool,
) -> windows::Win32::Foundation::HWND {

	let Owner = if Owner.0.is_null() { Fg } else { Owner };
	let Root = if Root.0.is_null() { Fg } else { Root };
	if Owner == Fg && Root != Fg {
		Root
	} else if OwnButton && Root == Fg {
		Fg
	} else {
		Owner
	}

}

#[cfg(test)]
mod tests {
	use super::choose_root;
	use windows::Win32::Foundation::HWND;

	fn h(n: isize) -> HWND {
		HWND(n as *mut _)
	}

	#[test]
	fn the_window_in_front_is_its_root_owner_or_the_window_it_is_embedded_in() {

		assert_eq!(choose_root(h(1), h(1), h(1), false), h(1), "a plain window stands for itself");
		assert_eq!(choose_root(h(2), h(1), h(2), false), h(1), "a dialog stands for the app that owns it");
		assert_eq!(choose_root(h(2), h(2), h(1), false), h(1), "an embedded view stands for the window that hosts it");
		assert_eq!(choose_root(h(0), h(0), h(0), false), h(0), "nothing in front");
		assert_eq!(choose_root(h(2), h(1), h(2), true), h(2), "an owned window with a button of its own stands for itself (issue 5809)");

	}
}
