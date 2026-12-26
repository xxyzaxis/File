pub mod actions;
mod app_menu;
mod backdrop;
mod band_backdrop;
mod snow_strip;
mod bin_feed;
pub(crate) mod cal_feed;
mod cal_view;
mod cc_model;
pub mod control;
mod control_centre;
mod corners;
mod drop_hint;
mod eject_view;
mod empty;
mod feedback;
mod gaps;
mod grow_host;
mod grow_head;
mod grow_view;
mod host;
pub(crate) mod hyperisland;
pub(crate) use host::{dock_edge, secondary_dock_monitors};
mod hover_preview;
mod island_menu;
mod icon_levels;
mod icon_shadow;
mod icons;
mod jump_source;
mod lang_hint;
mod left;
pub(crate) mod look;
mod middle;
mod net_speed;
mod notif_model;
mod notif_state;
mod notif_view;
mod open_here;
pub(crate) mod own_pins;
pub(crate) mod parts;
pub(crate) mod parts_status;
mod panel;
pub(crate) use panel::panel_theme;
pub(crate) mod panel_parts;
mod plan;
pub(crate) mod popup_win;
mod recent_apps;
mod reorder;
mod right;
pub mod size_pref;
pub mod cc_card;
pub mod menu_card;
pub mod status_card;
pub(crate) mod side_card;
pub(crate) mod size_slider;
mod search;
mod start;
mod start_button;
mod sys_menu;
mod sysstate;
mod thin;
mod task_feed;
mod tone;
mod tray_overflow;
pub(crate) mod tray_feed;
pub(crate) mod tray_source;
mod tray_strip;
mod tray_tip;
pub(crate) mod weather_card;
mod weather_text;

use futures::channel::mpsc::UnboundedReceiver;
use gpui::App;

pub const ARG: &str = "--dock";

pub fn restart_requested() -> bool {
	host::restart_requested()
}

pub fn acquire() -> Option<(fw_win::single_instance::InstanceGuard, UnboundedReceiver<String>)> {
	match fw_win::single_instance::acquire_app(control::APP, "hello") {
		fw_win::single_instance::Role::Forwarded => None,
		fw_win::single_instance::Role::Primary(Guard) => {
			if fw_win::single_instance::is_announced(control::APP) {
				log::warn!("dock: another dock is running (it did not answer in time); this process ends");
				return None;
			}
			if let Some(Here) = fw_win::single_instance::announce(control::APP) {
				std::mem::forget(Here);
			}
			let (Tx, Rx) = futures::channel::mpsc::unbounded::<String>();
			fw_win::single_instance::serve_app(control::APP, move |M| {
				let _ = Tx.unbounded_send(M);
			});
			Some((Guard, Rx))
		}
	}
}

pub fn run(Messages: Option<UnboundedReceiver<String>>, Cx: &mut App) {
	host::run(Messages, Cx);
}

pub fn toggle_start(Cx: &mut App) -> bool {
	panel::toggle_start_reported(Cx)
}

pub fn toggle_control_centre(Cx: &mut App) -> bool {
	panel::toggle_right_by_key(panel::CONTROL_CENTRE_ID, panel::toggle_control_centre_on, Cx)
}

pub fn toggle_notifications(Cx: &mut App) -> bool {
	panel::toggle_right_by_key(panel::NOTIFICATIONS, panel::toggle_notifications_on, Cx)
}

pub fn open_system_menu(Cx: &mut App) -> bool {

	let Some((Mon, Glass)) = host::active_left_glass(Cx) else { return false };
	sys_menu::open(Mon, Glass, Cx);
	true

}

pub fn open_search(Cx: &mut App) -> bool {

	let s = Cx.try_global::<crate::settings::Settings>();
	if s.is_none_or(|s| s.dock_own_start) && !s.is_some_and(|s| s.dock_search_hypersearch) {
		panel::toggle_start_reported(Cx)
	} else {
		actions::open_quick_search();
		true
	}

}

pub fn open_app_number(n: usize, Cx: &mut App) {
	if let Some(Island) = host::middle_island_on(host::MonId::HOME, Cx) {
		Island.update(Cx, |M, Cx| M.open_app_number(n, Cx));
	}
}

pub fn focus_tray_strip(Cx: &mut App) -> bool {
	tray_strip::focus_strip(Cx)
}

pub fn open_power_menu(Cx: &mut App) -> bool {
	panel::open_start_power_menu(Cx)
}

pub fn is_fullscreen(Cx: &App) -> bool {
	host::any_fullscreen(Cx)
}

pub(super) fn skip_power_confirmation_for(s: Option<&crate::settings::Settings>) -> bool {
	s.is_some_and(|s| s.dock_power_skip_confirmation)
}

pub(super) fn skip_power_confirmation(Cx: &App) -> bool {
	skip_power_confirmation_for(Cx.try_global::<crate::settings::Settings>())
}

#[cfg(test)]
mod tests {
	use super::skip_power_confirmation_for;
	use crate::settings::Settings;

	#[test]
	fn power_confirmation_asks_when_settings_are_unavailable_or_off() {

		assert!(!skip_power_confirmation_for(None));
		assert!(!skip_power_confirmation_for(Some(&Settings::default())));
		let Skipped = Settings { dock_power_skip_confirmation: true, ..Default::default() };
		assert!(skip_power_confirmation_for(Some(&Skipped)));

	}
}
