use std::time::Duration;

use crate::weather::{self, Outcome, WeatherFeed};

pub const LOCATE_TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_POSITION_AGE: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Position {
	lat_centi: i32,
	lon_centi: i32,
}

impl Position {
	pub fn from_degrees(Latitude: f64, Longitude: f64) -> Option<Position> {

		if !Latitude.is_finite() || !Longitude.is_finite() || Latitude.abs() > 90.0 || Longitude.abs() > 180.0 {
			return None;
		}
		Some(Position { lat_centi: (Latitude * 100.0).round() as i32, lon_centi: (Longitude * 100.0).round() as i32 })

	}

	pub fn latitude(&self) -> f64 {
		f64::from(self.lat_centi) / 100.0
	}

	pub fn longitude(&self) -> f64 {
		f64::from(self.lon_centi) / 100.0
	}
}

pub fn place_changed(Held: Option<Position>, Now: Position) -> bool {
	Held != Some(Now)
}

pub fn forecast_url_for(P: Position) -> String {
	weather::forecast_url(P.latitude(), P.longitude())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
	Allowed,
	Denied,
	Unknown,
}

pub fn permission_from_values(User: Option<&str>, Machine: Option<&str>, DesktopApps: Option<&str>) -> Permission {

	let Is = |V: Option<&str>, Word: &str| V.is_some_and(|S| S.trim().eq_ignore_ascii_case(Word));
	if Is(User, "Deny") || Is(Machine, "Deny") || Is(DesktopApps, "Deny") {
		Permission::Denied
	} else if Is(User, "Allow") {
		Permission::Allowed
	} else {
		Permission::Unknown
	}

}

const CONSENT: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";

fn consent_value(Root: &windows_registry::Key, Sub: &str) -> Option<String> {

	let Path = if Sub.is_empty() { CONSENT.to_string() } else { format!(r"{CONSENT}\{Sub}") };
	Root.open(Path).ok()?.get_string("Value").ok()

}

pub fn windows_permission() -> Permission {

	let User = consent_value(windows_registry::CURRENT_USER, "");
	let Machine = consent_value(windows_registry::LOCAL_MACHINE, "");
	let Desktop = consent_value(windows_registry::CURRENT_USER, "NonPackaged");
	permission_from_values(User.as_deref(), Machine.as_deref(), Desktop.as_deref())

}

const PERMISSION_FRESH: Duration = Duration::from_secs(3);

#[derive(Default)]
struct PermissionCache {
	last: Option<(std::time::Instant, Permission)>,
	reading: bool,
}

impl PermissionCache {
	fn ask(&mut self, Now: std::time::Instant) -> (Permission, bool) {

		let Answer = self.last.map_or(Permission::Unknown, |(_, P)| P);
		let Fresh = self.last.is_some_and(|(At, _)| Now.saturating_duration_since(At) < PERMISSION_FRESH);
		let Start = !Fresh && !self.reading;
		if Start {
			self.reading = true;
		}
		(Answer, Start)

	}

	fn done(&mut self, Now: std::time::Instant, P: Permission) {

		self.last = Some((Now, P));
		self.reading = false;

	}
}

pub fn windows_permission_cached() -> Permission {

	use std::sync::Mutex;
	use std::time::Instant;
	static CACHE: Mutex<Option<PermissionCache>> = Mutex::new(None);
	let (Answer, Start) = CACHE.lock().unwrap_or_else(|P| P.into_inner()).get_or_insert_with(PermissionCache::default).ask(Instant::now());
	if Start {
		let Spawned = std::thread::Builder::new().name("fw-location-consent".into()).spawn(|| {
			let P = windows_permission();
			CACHE.lock().unwrap_or_else(|E| E.into_inner()).get_or_insert_with(PermissionCache::default).done(Instant::now(), P);
		});
		if Spawned.is_err() {
			CACHE.lock().unwrap_or_else(|E| E.into_inner()).get_or_insert_with(PermissionCache::default).reading = false;
		}
	}
	Answer

}

pub const SETTINGS_PAGE: &str = "ms-settings:privacy-location";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
	Found(Position),
	Denied,
	Unavailable,
}

pub trait PositionSource {
	fn permission(&mut self) -> Permission;
	fn position(&mut self) -> Fix;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
	NoSource,
	Denied,
	NoPosition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
	Location(Position),
	City,
	Nothing(Reason),
}

pub fn should_ask(Switch: bool, Permission: Permission) -> bool {
	Switch && Permission != Permission::Denied
}

pub fn choose_route(Switch: bool, CityGiven: bool, Permission: Permission, Fix: Option<Fix>) -> Route {

	if should_ask(Switch, Permission)
		&& let Some(Fix::Found(P)) = Fix
	{
		return Route::Location(P);
	}
	if CityGiven {
		return Route::City;
	}
	if !Switch {
		return Route::Nothing(Reason::NoSource);
	}
	if Permission == Permission::Denied || Fix == Some(Fix::Denied) {
		Route::Nothing(Reason::Denied)
	} else {
		Route::Nothing(Reason::NoPosition)
	}

}

#[derive(Clone, Debug)]
pub struct LocatedWeather {
	feed: WeatherFeed,
	switch: bool,
	held: Option<Position>,
}

impl LocatedWeather {
	pub fn new(City: &str, UseLocation: bool) -> LocatedWeather {
		LocatedWeather { feed: WeatherFeed::new(City), switch: UseLocation, held: None }
	}

	pub fn active(&self) -> bool {
		self.switch || self.feed.active()
	}

	pub fn refresh_with(&mut self, Source: &mut dyn PositionSource, Get: &mut dyn FnMut(&str) -> anyhow::Result<String>) -> Outcome {

		if !self.active() {
			return Outcome::UnknownPlace;
		}
		let Permission = if self.switch { Source.permission() } else { Permission::Unknown };
		let Fix = should_ask(self.switch, Permission).then(|| Source.position());
		match choose_route(self.switch, self.feed.active(), Permission, Fix) {
			Route::Location(P) => {
				if place_changed(self.held, P) {
					log::debug!("weather: the place of the forecast changed");
				}
				self.held = Some(P);
				let Result = Get(&forecast_url_for(P)).and_then(|Body| weather::parse_current(&Body));
				match Result {
					Ok(O) => Outcome::Weather(O),
					Err(E) => {
						log::warn!("weather: {E:#}");
						Outcome::Failed
					}
				}
			}
			Route::City => {
				self.held = None;
				let Result = self.feed.refresh_with(Get);
				match &Result {
					Ok(None) => log::info!("weather: no place named {:?}", self.feed.city()),
					Err(E) => log::warn!("weather: {E:#}"),
					_ => {}
				}
				weather::outcome_of(&Result)
			}
			Route::Nothing(Reason::NoSource) => Outcome::UnknownPlace,
			Route::Nothing(Reason::Denied) => {
				log::info!("weather: Windows does not let desktop apps use the location");
				Outcome::UnknownPlace
			}
			Route::Nothing(Reason::NoPosition) => {
				log::info!("weather: Windows gave no position");
				Outcome::Failed
			}
		}

	}

	pub fn poll(&mut self) -> Outcome {
		self.refresh_with(&mut WindowsLocator, &mut |U| weather::http_get(U, weather::TIMEOUT_MS))
	}
}

pub struct WindowsLocator;

impl PositionSource for WindowsLocator {
	fn permission(&mut self) -> Permission {
		windows_permission()
	}

	fn position(&mut self) -> Fix {

		let (Tx, Rx) = std::sync::mpsc::channel();
		let Spawned = std::thread::Builder::new().name("fw-locate".into()).spawn(move || {
			let _ = Tx.send(ask_windows());
		});
		if Spawned.is_err() {
			return Fix::Unavailable;
		}
		Rx.recv_timeout(LOCATE_TIMEOUT + Duration::from_secs(5)).unwrap_or(Fix::Unavailable)

	}
}

fn ask_windows() -> Fix {

	use windows::Devices::Geolocation::{Geolocator, PositionAccuracy, PositionStatus};
	use windows::Foundation::TimeSpan;
	use windows::Win32::Foundation::E_ACCESSDENIED;
	crate::sysstatus::init_mta();
	let Ticks = |D: Duration| TimeSpan { Duration: (D.as_nanos() / 100) as i64 };
	let Ok(Locator) = Geolocator::new() else { return Fix::Unavailable };
	let _ = Locator.SetDesiredAccuracy(PositionAccuracy::Default);
	let Answer = Locator.GetGeopositionAsyncWithAgeAndTimeout(Ticks(MAX_POSITION_AGE), Ticks(LOCATE_TIMEOUT)).and_then(|Op| Op.join());
	match Answer {
		Ok(Position) => {
			let Point = Position.Coordinate().and_then(|C| C.Point()).and_then(|P| P.Position());
			match Point.ok().and_then(|B| Position::from_degrees(B.Latitude, B.Longitude)) {
				Some(P) => Fix::Found(P),
				None => Fix::Unavailable,
			}
		}
		Err(E) if E.code() == E_ACCESSDENIED => Fix::Denied,
		Err(_) => {
			if Locator.LocationStatus().is_ok_and(|S| S == PositionStatus::Disabled) {
				Fix::Denied
			} else {
				Fix::Unavailable
			}
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	struct Fake {
		permission: Permission,
		fix: Fix,
		asked_permission: u32,
		asked_position: u32,
	}

	impl Fake {
		fn new(Permission: Permission, Fix: Fix) -> Fake {
			Fake { permission: Permission, fix: Fix, asked_permission: 0, asked_position: 0 }
		}
	}

	impl PositionSource for Fake {
		fn permission(&mut self) -> Permission {

			self.asked_permission += 1;
			self.permission

		}
		fn position(&mut self) -> Fix {

			self.asked_position += 1;
			self.fix

		}
	}

	fn pos(Lat: f64, Lon: f64) -> Position {
		Position::from_degrees(Lat, Lon).unwrap()
	}

	#[test]
	fn coordinates_are_cut_to_two_decimals() {

		let P = pos(39.754_321, 39.498_76);
		assert_eq!((P.latitude(), P.longitude()), (39.75, 39.5));
		let Q = pos(-33.869_8, 151.209_9);
		assert_eq!((Q.latitude(), Q.longitude()), (-33.87, 151.21));
		assert_eq!(pos(0.125, 0.0).latitude(), 0.13);
		assert_eq!(pos(-0.125, 0.0).latitude(), -0.13);
		assert_eq!(pos(-0.001, 0.0).latitude(), 0.0);
		assert!(pos(-0.001, 0.0).latitude().is_sign_positive());
		assert_eq!(pos(90.0, 180.0).longitude(), 180.0);
		assert_eq!(pos(-90.0, -180.0).latitude(), -90.0);

	}

	#[test]
	fn numbers_that_are_not_coordinates_are_refused() {
		for (Lat, Lon) in [(f64::NAN, 0.0), (0.0, f64::NAN), (f64::INFINITY, 0.0), (0.0, f64::NEG_INFINITY), (90.01, 0.0), (0.0, 180.01), (-91.0, 0.0), (0.0, -181.0)] {
			assert_eq!(Position::from_degrees(Lat, Lon), None, "{Lat} {Lon}");
		}
	}

	#[test]
	fn the_place_changes_only_when_the_rounded_numbers_do() {

		let Held = pos(39.7512, 39.4988);
		assert!(!place_changed(Some(Held), pos(39.7549, 39.5011)));
		assert!(place_changed(Some(Held), pos(39.7612, 39.4988)));
		assert!(place_changed(Some(Held), pos(39.7512, 39.5112)));
		assert!(place_changed(None, Held));

	}

	#[test]
	fn the_forecast_address_carries_the_rounded_numbers_only() {

		let Url = forecast_url_for(pos(39.754_321, 39.498_76));
		assert!(Url.starts_with("https://api.open-meteo.com/v1/forecast?"), "{Url}");
		assert!(Url.contains("latitude=39.7500&longitude=39.5000&"), "{Url}");
		for (Lat, Lon) in [(12.345_678_9, -98.765_432_1), (0.000_4, 0.000_6), (-45.678_9, 170.123_4)] {
			let Url = forecast_url_for(pos(Lat, Lon));
			for Key in ["latitude=", "longitude="] {
				let Value = Url.split(Key).nth(1).unwrap().split('&').next().unwrap();
				let Decimals = Value.split('.').nth(1).unwrap();
				assert_eq!(Decimals.len(), 4, "{Value}");
				assert!(Decimals[2..].chars().all(|c| c == '0'), "{Value} has more than two real decimals");
			}
		}

	}

	#[test]
	fn windows_privacy_values_mean_what_they_say() {

		use Permission::*;
		assert_eq!(permission_from_values(Some("Allow"), Some("Allow"), Some("Allow")), Allowed);
		assert_eq!(permission_from_values(Some("Allow"), None, None), Allowed);
		assert_eq!(permission_from_values(Some("Allow"), Some("Allow"), Some("Deny")), Denied, "desktop apps refused");
		assert_eq!(permission_from_values(Some("Deny"), Some("Allow"), Some("Allow")), Denied, "location services off for the user");
		assert_eq!(permission_from_values(Some("Allow"), Some("Deny"), Some("Allow")), Denied, "location services off for the PC");
		assert_eq!(permission_from_values(Some(" deny "), None, None), Denied, "case and spaces do not matter");
		assert_eq!(permission_from_values(None, None, None), Unknown);
		assert_eq!(permission_from_values(None, Some("Allow"), Some("Allow")), Unknown);
		assert_eq!(permission_from_values(Some("Prompt"), None, None), Unknown);

	}

	#[test]
	fn the_order_is_location_then_city_then_nothing() {

		let Here = pos(39.75, 39.5);
		use Permission::*;
		let Found = Some(Fix::Found(Here));
		for Permission in [Allowed, Unknown] {
			for City in [false, true] {
				assert_eq!(choose_route(true, City, Permission, Found), Route::Location(Here), "{Permission:?} city {City}");
			}
		}
		for Fix in [Some(Fix::Denied), Some(Fix::Unavailable)] {
			assert_eq!(choose_route(true, true, Allowed, Fix), Route::City);
			assert_eq!(choose_route(true, true, Unknown, Fix), Route::City);
		}
		assert_eq!(choose_route(true, true, Denied, None), Route::City);
		assert_eq!(choose_route(true, true, Denied, Found), Route::City);
		assert_eq!(choose_route(true, false, Denied, Found), Route::Nothing(Reason::Denied));
		for Permission in [Allowed, Denied, Unknown] {
			assert_eq!(choose_route(false, true, Permission, None), Route::City);
			assert_eq!(choose_route(false, true, Permission, Found), Route::City, "a position is never used with the switch off");
		}
		assert_eq!(choose_route(false, false, Allowed, None), Route::Nothing(Reason::NoSource));
		assert_eq!(choose_route(true, false, Denied, None), Route::Nothing(Reason::Denied));
		assert_eq!(choose_route(true, false, Allowed, Some(Fix::Denied)), Route::Nothing(Reason::Denied));
		assert_eq!(choose_route(true, false, Allowed, Some(Fix::Unavailable)), Route::Nothing(Reason::NoPosition));
		assert_eq!(choose_route(true, false, Unknown, Some(Fix::Unavailable)), Route::Nothing(Reason::NoPosition));

	}

	#[test]
	fn windows_is_asked_only_with_the_switch_on_and_no_known_refusal() {

		assert!(should_ask(true, Permission::Allowed));
		assert!(should_ask(true, Permission::Unknown));
		assert!(!should_ask(true, Permission::Denied));
		assert!(!should_ask(false, Permission::Allowed));
		assert!(!should_ask(false, Permission::Unknown));

	}

	fn http_for(Urls: &mut Vec<String>) -> impl FnMut(&str) -> anyhow::Result<String> + '_ {
		move |U: &str| {
			Urls.push(U.to_string());
			Ok(if U.contains("geocoding") { r#"{"results":[{"name":"Erzincan","latitude":39.75,"longitude":39.5}]}"#.to_string() } else { r#"{"current":{"temperature_2m":12.3,"weather_code":3,"is_day":1}}"#.to_string() })
		}
	}

	#[test]
	fn with_a_position_one_forecast_for_the_rounded_place_and_no_geocoding() {

		let mut Urls = Vec::new();
		let mut Source = Fake::new(Permission::Allowed, Fix::Found(pos(39.754_321, 39.498_76)));
		let mut W = LocatedWeather::new("Ankara", true);
		let Out = W.refresh_with(&mut Source, &mut http_for(&mut Urls));
		assert!(matches!(Out, Outcome::Weather(o) if o.code == 3), "{Out:?}");
		assert_eq!(Urls.len(), 1, "{Urls:?}");
		assert!(Urls[0].contains("latitude=39.7500&longitude=39.5000"), "{Urls:?}");
		assert!(!Urls.iter().any(|u| u.contains("geocoding") || u.contains("Ankara")), "the typed city is not sent when the position is used");
		assert_eq!((Source.asked_permission, Source.asked_position), (1, 1));

	}

	#[test]
	fn a_refresh_asks_for_the_position_again_and_the_forecast_again_for_the_same_place() {

		let mut Urls = Vec::new();
		let mut Source = Fake::new(Permission::Allowed, Fix::Found(pos(39.75, 39.5)));
		let mut W = LocatedWeather::new("", true);
		W.refresh_with(&mut Source, &mut http_for(&mut Urls));
		W.refresh_with(&mut Source, &mut http_for(&mut Urls));
		assert_eq!(Source.asked_position, 2);
		assert_eq!(Urls.len(), 2);
		assert_eq!(Urls[0], Urls[1]);
		Source.fix = Fix::Found(pos(39.7541, 39.4962));
		W.refresh_with(&mut Source, &mut http_for(&mut Urls));
		assert_eq!(Urls[2], Urls[0]);
		Source.fix = Fix::Found(pos(41.01, 28.97));
		W.refresh_with(&mut Source, &mut http_for(&mut Urls));
		assert_ne!(Urls[3], Urls[0]);
		assert!(Urls[3].contains("latitude=41.0100&longitude=28.9700"));

	}

	#[test]
	fn a_refusal_from_the_settings_is_not_even_asked_and_the_city_takes_over() {

		let mut Urls = Vec::new();
		let mut Source = Fake::new(Permission::Denied, Fix::Found(pos(1.0, 2.0)));
		let mut W = LocatedWeather::new("Erzincan", true);
		let Out = W.refresh_with(&mut Source, &mut http_for(&mut Urls));
		assert!(matches!(Out, Outcome::Weather(_)));
		assert_eq!(Source.asked_position, 0, "Windows was not asked for the position");
		assert_eq!(Urls.len(), 2, "geocoding and forecast for the typed city: {Urls:?}");
		assert!(Urls[0].contains("geocoding") && Urls[0].contains("name=Erzincan"));

	}

	#[test]
	fn a_refusal_without_a_city_is_no_weather_and_no_request_and_a_long_wait() {

		let mut Urls = Vec::new();
		let mut Source = Fake::new(Permission::Denied, Fix::Found(pos(1.0, 2.0)));
		let mut W = LocatedWeather::new("", true);
		assert_eq!(W.refresh_with(&mut Source, &mut http_for(&mut Urls)), Outcome::UnknownPlace);
		let mut Source = Fake::new(Permission::Unknown, Fix::Denied);
		let mut W = LocatedWeather::new("   ", true);
		assert_eq!(W.refresh_with(&mut Source, &mut http_for(&mut Urls)), Outcome::UnknownPlace);
		assert!(Urls.is_empty(), "nothing was sent: {Urls:?}");

	}

	#[test]
	fn no_position_in_time_falls_back_to_the_city_or_fails_softly() {

		let mut Urls = Vec::new();
		let mut Source = Fake::new(Permission::Allowed, Fix::Unavailable);
		let mut WithCity = LocatedWeather::new("Erzincan", true);
		assert!(matches!(WithCity.refresh_with(&mut Source, &mut http_for(&mut Urls)), Outcome::Weather(_)));
		let Before = Urls.len();
		let mut NoCity = LocatedWeather::new("", true);
		assert_eq!(NoCity.refresh_with(&mut Source, &mut http_for(&mut Urls)), Outcome::Failed);
		assert_eq!(Urls.len(), Before, "a missing position sends nothing");

	}

	#[test]
	fn with_the_switch_off_nothing_changes_from_before() {

		let mut Urls = Vec::new();
		let mut Source = Fake::new(Permission::Allowed, Fix::Found(pos(1.0, 2.0)));
		let mut W = LocatedWeather::new(" Erzincan ", false);
		assert!(W.active());
		let Out = W.refresh_with(&mut Source, &mut http_for(&mut Urls));
		assert!(matches!(Out, Outcome::Weather(_)));
		assert_eq!((Source.asked_permission, Source.asked_position), (0, 0), "Windows' location is never touched with the switch off");
		assert!(Urls[0].contains("geocoding") && Urls[0].contains("name=Erzincan&"));
		let mut More = Vec::new();
		W.refresh_with(&mut Source, &mut http_for(&mut More));
		assert_eq!(More.len(), 1);
		let mut Idle = LocatedWeather::new("", false);
		assert!(!Idle.active());
		let mut none = Vec::new();
		assert_eq!(Idle.refresh_with(&mut Source, &mut http_for(&mut none)), Outcome::UnknownPlace);
		assert!(none.is_empty());
		assert_eq!((Source.asked_permission, Source.asked_position), (0, 0));

	}

	#[test]
	fn a_failing_network_with_a_position_is_a_failure_and_not_a_fallback() {

		let mut Source = Fake::new(Permission::Allowed, Fix::Found(pos(39.75, 39.5)));
		let mut W = LocatedWeather::new("Erzincan", true);
		assert_eq!(W.refresh_with(&mut Source, &mut |_| anyhow::bail!("offline")), Outcome::Failed);
		assert_eq!(W.refresh_with(&mut Source, &mut |_| Ok("<html>".into())), Outcome::Failed);

	}

	#[test]
	fn the_cached_permission_never_waits_and_starts_one_read_at_a_time() {

		use std::time::Instant;
		let T0 = Instant::now();
		let mut C = PermissionCache::default();
		assert_eq!(C.ask(T0), (Permission::Unknown, true));
		assert_eq!(C.ask(T0), (Permission::Unknown, false));
		C.done(T0, Permission::Denied);
		assert_eq!(C.ask(T0 + Duration::from_secs(1)), (Permission::Denied, false));
		let Later = T0 + PERMISSION_FRESH + Duration::from_secs(1);
		assert_eq!(C.ask(Later), (Permission::Denied, true));
		assert_eq!(C.ask(Later), (Permission::Denied, false));
		C.done(Later, Permission::Allowed);
		assert_eq!(C.ask(Later), (Permission::Allowed, false));

	}

	#[test]
	fn the_settings_page_is_the_privacy_location_page() {
		assert_eq!(SETTINGS_PAGE, "ms-settings:privacy-location");
	}
}
