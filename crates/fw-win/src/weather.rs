use std::time::Duration;

use serde::Deserialize;

pub const REFRESH_EVERY: Duration = Duration::from_secs(30 * 60);
pub const TIMEOUT_MS: u32 = 8_000;
const MAX_BODY: usize = 256 * 1024;

const GEOCODING: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
	pub name: String,
	pub latitude: f64,
	pub longitude: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
	pub temp_c: f32,
	pub code: u8,
	pub is_day: bool,
}

impl Observation {
	pub fn text(&self) -> String {
		self.text_in(false)
	}

	pub fn text_in(&self, Fahrenheit: bool) -> String {

		let T = if Fahrenheit { self.temp_c * 9.0 / 5.0 + 32.0 } else { self.temp_c };
		temperature_text(T)

	}

	pub fn glyph(&self) -> char {
		glyph(self.code, self.is_day)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
	Clear,
	MainlyClear,
	PartlyCloudy,
	Overcast,
	Fog,
	Drizzle,
	Rain,
	FreezingRain,
	RainShowers,
	Snow,
	SnowGrains,
	SnowShowers,
	Thunderstorm,
	ThunderstormHail,
	Unknown,
}

pub fn condition(Code: u8) -> Condition {
	match Code {
		0 => Condition::Clear,
		1 => Condition::MainlyClear,
		2 => Condition::PartlyCloudy,
		3 => Condition::Overcast,
		45 | 48 => Condition::Fog,
		51 | 53 | 55 => Condition::Drizzle,
		56 | 57 | 66 | 67 => Condition::FreezingRain,
		61 | 63 | 65 => Condition::Rain,
		71 | 73 | 75 => Condition::Snow,
		77 => Condition::SnowGrains,
		80..=82 => Condition::RainShowers,
		85 | 86 => Condition::SnowShowers,
		95 => Condition::Thunderstorm,
		96 | 99 => Condition::ThunderstormHail,
		_ => Condition::Unknown,
	}
}

pub fn glyph(Code: u8, IsDay: bool) -> char {
	match condition(Code) {
		Condition::Clear | Condition::MainlyClear => {
			if IsDay {
				'\u{E706}'
			} else {
				'\u{EC46}'
			}
		}
		Condition::PartlyCloudy | Condition::Overcast | Condition::Unknown => '\u{E753}',
		Condition::Fog => '\u{EA37}',
		Condition::Drizzle | Condition::Rain | Condition::FreezingRain | Condition::RainShowers => '\u{EB42}',
		Condition::Snow | Condition::SnowGrains | Condition::SnowShowers => '\u{EA38}',
		Condition::Thunderstorm | Condition::ThunderstormHail => '\u{E945}',
	}
}

pub fn temperature_text(T: f32) -> String {

	if !T.is_finite() {
		return String::new();
	}
	format!("{}°", T.round() as i32)

}

pub fn percent_encode(S: &str) -> String {

	let mut Out = String::with_capacity(S.len() * 3);
	for B in S.bytes() {
		if B.is_ascii_alphanumeric() || matches!(B, b'-' | b'_' | b'.' | b'~') {
			Out.push(B as char);
		} else {
			Out.push_str(&format!("%{B:02X}"));
		}
	}
	Out

}

pub fn geocode_url(City: &str) -> String {
	format!("{GEOCODING}?name={}&count=1&language=en&format=json", percent_encode(City.trim()))
}

pub fn forecast_url(Latitude: f64, Longitude: f64) -> String {
	format!("{FORECAST}?latitude={Latitude:.4}&longitude={Longitude:.4}&current=temperature_2m,weather_code,is_day&timezone=auto")
}

#[derive(Deserialize)]
struct GeoResponse {
	results: Option<Vec<GeoHit>>,
}

#[derive(Deserialize)]
struct GeoHit {
	name: Option<String>,
	latitude: f64,
	longitude: f64,
}

#[derive(Deserialize)]
struct ForecastResponse {
	current: Option<Current>,
}

#[derive(Deserialize)]
struct Current {
	temperature_2m: Option<f64>,
	weather_code: Option<i64>,
	is_day: Option<i64>,
}

pub fn parse_geocode(Json: &str) -> anyhow::Result<Option<Place>> {

	let R: GeoResponse = serde_json::from_str(Json)?;
	Ok(R.results.and_then(|V| V.into_iter().next()).filter(|H| H.latitude.is_finite() && H.longitude.is_finite() && H.latitude.abs() <= 90.0 && H.longitude.abs() <= 180.0).map(
		|H| Place { name: H.name.unwrap_or_default(), latitude: H.latitude, longitude: H.longitude },
	))

}

pub fn parse_current(Json: &str) -> anyhow::Result<Observation> {

	let R: ForecastResponse = serde_json::from_str(Json)?;
	let c = R.current.ok_or_else(|| anyhow::anyhow!("the answer has no current weather"))?;
	let T = c.temperature_2m.ok_or_else(|| anyhow::anyhow!("the answer has no temperature"))?;
	let Code = c.weather_code.ok_or_else(|| anyhow::anyhow!("the answer has no weather code"))?;
	anyhow::ensure!(T.is_finite() && (-100.0..=70.0).contains(&T), "a temperature of {T} degrees is not believable");
	Ok(Observation { temp_c: T as f32, code: u8::try_from(Code).unwrap_or(u8::MAX), is_day: c.is_day.unwrap_or(1) != 0 })

}

fn split_https(Url: &str) -> Option<(&str, &str)> {

	let Rest = Url.strip_prefix("https://")?;
	let Slash = Rest.find('/')?;
	Some((&Rest[..Slash], &Rest[Slash..]))

}

struct Handle(*mut std::ffi::c_void);

impl Drop for Handle {
	fn drop(&mut self) {
		if !self.0.is_null() {
			unsafe {
				let _ = windows::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
			}
		}
	}
}

fn nonnull(H: *mut std::ffi::c_void, What: &str) -> anyhow::Result<Handle> {

	if H.is_null() {
		anyhow::bail!("{What}: {}", windows::core::Error::from_thread());
	}
	Ok(Handle(H))

}

pub fn http_get(Url: &str, TimeoutMs: u32) -> anyhow::Result<String> {
	http_get_limited(Url, TimeoutMs, MAX_BODY)
}

pub fn http_get_limited(Url: &str, TimeoutMs: u32, MaxBody: usize) -> anyhow::Result<String> {

	use windows::Win32::Networking::WinHttp::{
		WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpConnect,
		WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
	};
	use windows::core::{PCWSTR, w};
	let (Host, Path) = split_https(Url).ok_or_else(|| anyhow::anyhow!("not an https URL: {Url}"))?;
	let (HostW, PathW) = (crate::wide::wide(Host), crate::wide::wide(Path));
	let Started = std::time::Instant::now();
	unsafe {
		let Agent = w!("foldwick-dock");
		let mut Session = WinHttpOpen(Agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
		if Session.is_null() {
			Session = WinHttpOpen(Agent, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
		}
		let Session = nonnull(Session, "WinHttpOpen")?;
		let T = TimeoutMs.min(i32::MAX as u32) as i32;
		WinHttpSetTimeouts(Session.0, T, T, T, T)?;
		let Connection = nonnull(WinHttpConnect(Session.0, PCWSTR(HostW.as_ptr()), 443, 0), "WinHttpConnect")?;
		let Request = nonnull(
			WinHttpOpenRequest(Connection.0, w!("GET"), PCWSTR(PathW.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE),
			"WinHttpOpenRequest",
		)?;
		WinHttpSendRequest(Request.0, None, None, 0, 0, 0)?;
		WinHttpReceiveResponse(Request.0, std::ptr::null_mut())?;
		let mut Status = 0u32;
		let mut Len = size_of::<u32>() as u32;
		WinHttpQueryHeaders(
			Request.0,
			WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
			PCWSTR::null(),
			Some(&mut Status as *mut u32 as *mut _),
			&mut Len,
			std::ptr::null_mut(),
		)?;
		anyhow::ensure!(Status == 200, "{Host} answered {Status}");
		let mut Body: Vec<u8> = Vec::new();
		let TotalLimit = Duration::from_millis(TimeoutMs as u64 * 3);
		loop {
			anyhow::ensure!(Started.elapsed() < TotalLimit, "{Host} answered too slowly");
			let mut Avail = 0u32;
			WinHttpQueryDataAvailable(Request.0, &mut Avail)?;
			if Avail == 0 {
				break;
			}
			let At = Body.len();
			anyhow::ensure!(At + Avail as usize <= MaxBody, "the answer of {Host} is too big");
			Body.resize(At + Avail as usize, 0);
			let mut Got = 0u32;
			WinHttpReadData(Request.0, Body[At..].as_mut_ptr() as *mut _, Avail, &mut Got)?;
			Body.truncate(At + Got as usize);
			if Got == 0 {
				break;
			}
		}
		Ok(String::from_utf8(Body)?)
	}

}

#[derive(Clone, Debug, Default)]
pub struct WeatherFeed {
	city: String,
	place: Option<Place>,
}

impl WeatherFeed {
	pub fn new(City: &str) -> WeatherFeed {
		WeatherFeed { city: City.trim().to_string(), place: None }
	}

	pub fn city(&self) -> &str {
		&self.city
	}

	pub fn set_city(&mut self, City: &str) {

		let City = City.trim();
		if City != self.city {
			self.city = City.to_string();
			self.place = None;
		}

	}

	pub fn active(&self) -> bool {
		!self.city.is_empty()
	}

	pub fn refresh_with(&mut self, Get: &mut dyn FnMut(&str) -> anyhow::Result<String>) -> anyhow::Result<Option<Observation>> {

		if !self.active() {
			return Ok(None);
		}
		if self.place.is_none() {
			match parse_geocode(&Get(&geocode_url(&self.city))?)? {
				Some(P) => self.place = Some(P),
				None => return Ok(None),
			}
		}
		let Some(P) = &self.place else { return Ok(None) };
		let Obs = parse_current(&Get(&forecast_url(P.latitude, P.longitude))?)?;
		Ok(Some(Obs))

	}

	pub fn refresh(&mut self) -> anyhow::Result<Option<Observation>> {
		self.refresh_with(&mut |U| http_get(U, TIMEOUT_MS))
	}

	pub fn poll(&mut self) -> Outcome {

		let Result = self.refresh();
		let Outcome = outcome_of(&Result);
		match &Result {
			Ok(None) if self.active() => log::info!("weather: no place named {:?}", self.city),
			Err(E) => log::warn!("weather: {E:#}"),
			_ => {}
		}
		Outcome

	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
	Weather(Observation),
	UnknownPlace,
	Failed,
}

impl Outcome {
	pub fn observation(&self) -> Option<Observation> {
		match self {
			Outcome::Weather(O) => Some(*O),
			_ => None,
		}
	}
}

pub fn outcome_of(Result: &anyhow::Result<Option<Observation>>) -> Outcome {
	match Result {
		Ok(Some(O)) => Outcome::Weather(*O),
		Ok(None) => Outcome::UnknownPlace,
		Err(_) => Outcome::Failed,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const GEO: &str = r#"{"results":[{"id":315202,"name":"Erzincan","latitude":39.75,"longitude":39.5,"elevation":1180.0,"feature_code":"PPLA","country_code":"TR","admin1":"Erzincan","country":"Türkiye"},{"id":1,"name":"Other","latitude":1.0,"longitude":2.0}],"generationtime_ms":0.6}"#;

	#[test]
	fn geocode_answer_gives_the_first_place() {

		let P = parse_geocode(GEO).unwrap().unwrap();
		assert_eq!(P, Place { name: "Erzincan".into(), latitude: 39.75, longitude: 39.5 });

	}

	#[test]
	fn an_unknown_city_has_no_results_key() {

		assert_eq!(parse_geocode(r#"{"generationtime_ms":0.4}"#).unwrap(), None);
		assert_eq!(parse_geocode(r#"{"results":[]}"#).unwrap(), None);
		assert_eq!(parse_geocode(r#"{"results":[{"name":"x","latitude":123.0,"longitude":0.0}]}"#).unwrap(), None);
		assert!(parse_geocode("<html>").is_err());

	}

	#[test]
	fn forecast_answer_gives_temperature_code_and_daylight() {

		let O = parse_current(r#"{"latitude":39.75,"longitude":39.5,"timezone":"Europe/Istanbul","current_units":{"temperature_2m":"°C"},"current":{"time":"2026-11-12T14:00","interval":900,"temperature_2m":12.3,"weather_code":3,"is_day":1}}"#).unwrap();
		assert_eq!(O, Observation { temp_c: 12.3, code: 3, is_day: true });
		assert_eq!(O.text(), "12°");
		let Night = parse_current(r#"{"current":{"temperature_2m":-3.6,"weather_code":71,"is_day":0}}"#).unwrap();
		assert!(!Night.is_day);
		assert_eq!(Night.text(), "-4°");
		assert!(parse_current(r#"{"current":{"temperature_2m":5.0,"weather_code":0}}"#).unwrap().is_day);

	}

	#[test]
	fn broken_forecasts_are_errors() {

		assert!(parse_current(r#"{"latitude":1}"#).is_err());
		assert!(parse_current(r#"{"current":{"weather_code":1}}"#).is_err());
		assert!(parse_current(r#"{"current":{"temperature_2m":null,"weather_code":1}}"#).is_err());
		assert!(parse_current(r#"{"current":{"temperature_2m":12.0}}"#).is_err());
		assert!(parse_current(r#"{"current":{"temperature_2m":999.0,"weather_code":1}}"#).is_err());
		assert!(parse_current("").is_err());
		assert_eq!(parse_current(r#"{"current":{"temperature_2m":1.0,"weather_code":1000}}"#).unwrap().code, 255);

	}

	#[test]
	fn temperatures_read_like_the_taskbar_weather() {

		assert_eq!(temperature_text(12.0), "12°");
		assert_eq!(temperature_text(12.5), "13°");
		assert_eq!(temperature_text(-3.0), "-3°");
		assert_eq!(temperature_text(-0.4), "0°");
		assert_eq!(temperature_text(0.0), "0°");
		assert_eq!(temperature_text(f32::NAN), "");

	}

	#[test]
	fn wmo_codes_map_to_conditions() {

		use Condition::*;
		let Cases = [
			(0, Clear), (1, MainlyClear), (2, PartlyCloudy), (3, Overcast), (45, Fog), (48, Fog), (51, Drizzle), (53, Drizzle), (55, Drizzle), (56, FreezingRain),
			(57, FreezingRain), (61, Rain), (63, Rain), (65, Rain), (66, FreezingRain), (67, FreezingRain), (71, Snow), (73, Snow), (75, Snow), (77, SnowGrains),
			(80, RainShowers), (81, RainShowers), (82, RainShowers), (85, SnowShowers), (86, SnowShowers), (95, Thunderstorm), (96, ThunderstormHail),
			(99, ThunderstormHail), (4, Unknown), (44, Unknown), (100, Unknown),
		];
		for (Code, Want) in Cases {
			assert_eq!(condition(Code), Want, "code {Code}");
		}

	}

	#[test]
	fn every_code_has_a_glyph_from_the_icon_font_and_sun_becomes_moon_at_night() {

		for Code in 0..=255u8 {
			for Day in [true, false] {
				let G = glyph(Code, Day);
				assert!(('\u{E000}'..='\u{F8FF}').contains(&G), "code {Code} day {Day}: {G:?} is not a private-use code point");
			}
		}
		assert_eq!(glyph(0, true), '\u{E706}');
		assert_eq!(glyph(0, false), '\u{EC46}');
		assert_eq!(glyph(1, false), '\u{EC46}');
		assert_eq!(glyph(3, true), glyph(3, false), "clouds do not change at night");
		assert_eq!(glyph(61, true), '\u{EB42}');
		assert_eq!(glyph(95, true), '\u{E945}');
		assert_ne!(glyph(61, true), glyph(71, true), "rain and snow differ");
		assert_ne!(glyph(45, true), glyph(3, true), "fog and cloud differ");

	}

	#[test]
	fn urls_are_encoded() {

		assert_eq!(percent_encode("Erzincan"), "Erzincan");
		assert_eq!(percent_encode("İstanbul"), "%C4%B0stanbul");
		assert_eq!(percent_encode("New York"), "New%20York");
		assert_eq!(percent_encode("a&b=c"), "a%26b%3Dc");
		assert_eq!(geocode_url("  Şanlıurfa "), "https://geocoding-api.open-meteo.com/v1/search?name=%C5%9Eanl%C4%B1urfa&count=1&language=en&format=json");
		assert_eq!(
			forecast_url(39.75, 39.5),
			"https://api.open-meteo.com/v1/forecast?latitude=39.7500&longitude=39.5000&current=temperature_2m,weather_code,is_day&timezone=auto"
		);
		assert_eq!(split_https("https://api.open-meteo.com/v1/forecast?x=1"), Some(("api.open-meteo.com", "/v1/forecast?x=1")));
		assert_eq!(split_https("http://api.open-meteo.com/v1"), None);

	}

	#[test]
	fn a_refresh_ends_as_weather_an_unknown_place_or_a_failure() {

		let Obs = Observation { temp_c: 12.0, code: 3, is_day: true };
		assert_eq!(outcome_of(&Ok(Some(Obs))), Outcome::Weather(Obs));
		assert_eq!(outcome_of(&Ok(None)), Outcome::UnknownPlace);
		assert_eq!(outcome_of(&Err(anyhow::anyhow!("offline"))), Outcome::Failed);
		assert_eq!(Outcome::Weather(Obs).observation(), Some(Obs));
		assert_eq!(Outcome::UnknownPlace.observation(), None);
		assert_eq!(Outcome::Failed.observation(), None);

	}

	#[test]
	fn an_empty_city_makes_no_request_at_all() {

		let mut Calls = 0;
		for City in ["", "   ", "\t\n"] {
			let mut Feed = WeatherFeed::new(City);
			assert!(!Feed.active());
			let R = Feed.refresh_with(&mut |_| {
				Calls += 1;
				anyhow::bail!("must not be asked")
			});
			assert!(matches!(R, Ok(None)));
		}
		assert_eq!(Calls, 0);

	}

	#[test]
	fn the_place_is_asked_once_and_the_forecast_every_time() {

		let mut Urls: Vec<String> = Vec::new();
		let mut Feed = WeatherFeed::new(" Erzincan ");
		let mut Get = |U: &str| -> anyhow::Result<String> {
			Urls.push(U.to_string());
			Ok(if U.contains("geocoding") { GEO.to_string() } else { r#"{"latitude":39.75,"longitude":39.5,"timezone":"Europe/Istanbul","current_units":{"temperature_2m":"°C"},"current":{"time":"2026-11-12T14:00","interval":900,"temperature_2m":12.3,"weather_code":3,"is_day":1}}"#.to_string() })
		};
		let a = Feed.refresh_with(&mut Get).unwrap().unwrap();
		let B = Feed.refresh_with(&mut Get).unwrap().unwrap();
		assert_eq!(a, B);
		assert_eq!(Urls.len(), 3, "{Urls:?}");
		assert!(Urls[0].starts_with(GEOCODING) && Urls[0].contains("name=Erzincan&"));
		assert!(Urls[1].starts_with(FORECAST) && Urls[1].contains("latitude=39.7500"));
		assert_eq!(Feed.city(), "Erzincan");
		Feed.set_city("Ankara");
		let mut N = 0;
		let _ = Feed.refresh_with(&mut |U| {
			N += 1;
			Ok(if U.contains("geocoding") { GEO.to_string() } else { r#"{"latitude":39.75,"longitude":39.5,"timezone":"Europe/Istanbul","current_units":{"temperature_2m":"°C"},"current":{"time":"2026-11-12T14:00","interval":900,"temperature_2m":12.3,"weather_code":3,"is_day":1}}"#.to_string() })
		});
		assert_eq!(N, 2);
		Feed.set_city(" Ankara ");
		let mut N = 0;
		let _ = Feed.refresh_with(&mut |_| {
			N += 1;
			Ok(r#"{"latitude":39.75,"longitude":39.5,"timezone":"Europe/Istanbul","current_units":{"temperature_2m":"°C"},"current":{"time":"2026-11-12T14:00","interval":900,"temperature_2m":12.3,"weather_code":3,"is_day":1}}"#.to_string())
		});
		assert_eq!(N, 1);

	}

	#[test]
	fn an_unknown_city_and_a_failing_network_show_nothing() {

		let mut Feed = WeatherFeed::new("Nowhereville");
		assert!(matches!(Feed.refresh_with(&mut |_| Ok(r#"{"generationtime_ms":0.2}"#.into())), Ok(None)));
		let mut Feed = WeatherFeed::new("Erzincan");
		assert!(Feed.refresh_with(&mut |_| anyhow::bail!("offline")).is_err());
		let mut N = 0;
		let R = Feed.refresh_with(&mut |U| {
			N += 1;
			Ok(if U.contains("geocoding") { GEO.to_string() } else { r#"{"latitude":39.75,"longitude":39.5,"timezone":"Europe/Istanbul","current_units":{"temperature_2m":"°C"},"current":{"time":"2026-11-12T14:00","interval":900,"temperature_2m":12.3,"weather_code":3,"is_day":1}}"#.to_string() })
		});
		assert!(R.unwrap().is_some());
		assert_eq!(N, 2);

	}

	#[test]
	fn a_non_https_url_is_refused_before_any_connection() {

		assert!(http_get("http://api.open-meteo.com/v1/forecast", 100).is_err());
		assert!(http_get("ftp://x/y", 100).is_err());
		assert!(http_get("https://", 100).is_err());

	}

	#[test]
	fn fahrenheit_conversion_rounds_and_formats() {

		let O = |TempC| Observation { temp_c: TempC, code: 0, is_day: true };
		assert_eq!(O(0.0).text_in(false), "0°");
		assert_eq!(O(0.0).text_in(true), "32°");
		assert_eq!(O(100.0).text_in(true), "212°");
		assert_eq!(O(-40.0).text_in(true), "-40°");
		assert_eq!(O(20.0).text_in(true), "68°");
		assert_eq!(O(-17.8).text_in(true), "0°");

	}
}
