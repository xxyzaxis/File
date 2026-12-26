use fw_ui::IconName as L;
use gpui::*;
use fw_win::weather_location::{Permission, SETTINGS_PAGE};

use crate::settings::{self, Settings};
use crate::settings_view::{button, card, switch};
use crate::t;
use crate::theme::Palette;

pub fn refusal_line_shown(SwitchOn: bool, Permission: Permission) -> bool {
	SwitchOn && Permission == Permission::Denied
}

pub fn cards(P: &Palette, S: &Settings) -> Vec<AnyElement> {

	let On = S.dock_weather_location;
	let mut Out = vec![card(
		P,
		L::MapPin,
		t!("Konumumu kullan"),
		Some(t!("Bilgisayarın yaklaşık konumu (yaklaşık bir kilometreye yuvarlanmış) Windows'tan istenir ve hava durumunu almak için Open-Meteo'ya gönderilir; başka hiçbir yere gönderilmez.")),
		switch("dock-weather-location", P, On, move |_, Cx| settings::update(Cx, |S| S.dock_weather_location = !On)),
	)];
	if refusal_line_shown(On, fw_win::weather_location::windows_permission_cached()) {
		Out.push(card(
			P,
			L::TriangleAlert,
			t!("Konum Windows'ta kapalı ya da masaüstü uygulamalara izin verilmemiş; şehir adı yazılmışsa o kullanılır."),
			None,
			button("dock-weather-location-open", P, t!("Konum ayarlarını aç"), |_, _| {
				std::thread::spawn(|| {
					let _ = fw_win::shell::open(std::path::Path::new(SETTINGS_PAGE));
				});
			}),
		));
	}
	let Fahrenheit = S.dock_weather_fahrenheit;
	Out.push(card(
		P,
		L::Sun,
		t!("Fahrenheit kullan"),
		None,
		switch("dock-weather-fahrenheit", P, Fahrenheit, move |_, Cx| settings::update(Cx, |S| S.dock_weather_fahrenheit = !Fahrenheit)),
	));
	Out

}

#[cfg(test)]
mod tests {
	use super::{Permission, refusal_line_shown};

	#[test]
	fn the_refusal_line_needs_the_switch_on_and_a_known_refusal() {

		assert!(refusal_line_shown(true, Permission::Denied));
		assert!(!refusal_line_shown(true, Permission::Allowed));
		assert!(!refusal_line_shown(true, Permission::Unknown), "an unreadable setting is not a refusal");
		assert!(!refusal_line_shown(false, Permission::Denied), "nothing is said to a user who did not ask");

	}
}
