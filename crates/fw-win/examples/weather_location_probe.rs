use fw_win::weather::Outcome;
use fw_win::weather_location::{Fix, LocatedWeather, Permission, Position, PositionSource, choose_route, forecast_url_for, place_changed, should_ask};

struct Fake(Fix);

impl PositionSource for Fake {
	fn permission(&mut self) -> Permission {
		Permission::Allowed
	}
	fn position(&mut self) -> Fix {
		self.0
	}
}

fn main() {

	println!("-- the order: switch, city typed, Windows' permission, what Windows gave -> where the weather comes from");
	let Here = Position::from_degrees(39.754_321, 39.498_76).unwrap();
	for Switch in [false, true] {
		for City in [false, true] {
			for Permission in [Permission::Allowed, Permission::Unknown, Permission::Denied] {
				for Fix in [Fix::Found(Here), Fix::Denied, Fix::Unavailable] {
					let Asked = should_ask(Switch, Permission).then_some(Fix);
					let FixText = if Asked.is_some() { format!("{Fix:?}") } else { "not asked".to_string() };
					println!("switch {Switch:<5} city {City:<5} {Permission:<8?} {FixText:<28} -> {:?}", choose_route(Switch, City, Permission, Asked));
				}
			}
		}
	}

	println!("\n-- rounding to two decimals (the exact numbers never leave Position::from_degrees)");
	for (Lat, Lon) in [(39.754_321, 39.498_76), (-33.8698, 151.2099), (0.004, -0.004), (90.0, 180.0), (91.0, 0.0), (f64::NAN, 0.0)] {
		match Position::from_degrees(Lat, Lon) {
			Some(P) => println!("({Lat}, {Lon}) -> ({}, {})  {}", P.latitude(), P.longitude(), forecast_url_for(P)),
			None => println!("({Lat}, {Lon}) -> not a coordinate"),
		}
	}
	let Held = Position::from_degrees(39.7512, 39.4988);
	println!("same rounded place after a small move: {}", !place_changed(Held, Position::from_degrees(39.7549, 39.5011).unwrap()));
	println!("another place after a move of 0.01 degrees: {}", place_changed(Held, Position::from_degrees(39.7612, 39.4988).unwrap()));

	println!("\n-- a few refreshes against a fake network");
	let Forecast = r#"{"current":{"temperature_2m":6.4,"weather_code":3,"is_day":1}}"#;
	let Geocode = r#"{"results":[{"name":"X","latitude":39.75,"longitude":39.5}]}"#;
	for (Label, City, Switch, Fix) in [
		("switch on, position found, city typed", "Ankara", true, Fix::Found(Here)),
		("switch on, Windows refuses, city typed", "Ankara", true, Fix::Denied),
		("switch on, Windows refuses, no city", "", true, Fix::Denied),
		("switch on, no position in time, no city", "", true, Fix::Unavailable),
		("switch off, city typed", "Ankara", false, Fix::Found(Here)),
		("switch off, no city", "", false, Fix::Found(Here)),
	] {
		let mut Asked: Vec<String> = Vec::new();
		let mut W = LocatedWeather::new(City, Switch);
		let Out = W.refresh_with(&mut Fake(Fix), &mut |U| {
			Asked.push(U.split('?').next().unwrap_or("").to_string() + &U.split('?').nth(1).map(|Q| format!("?{}", Q.split('&').take(2).collect::<Vec<_>>().join("&"))).unwrap_or_default());
			Ok(if U.contains("geocoding") { Geocode.to_string() } else { Forecast.to_string() })
		});
		let Shown = match Out {
			Outcome::Weather(O) => format!("weather {}", O.text()),
			Outcome::UnknownPlace => "nothing (ask again in an hour)".to_string(),
			Outcome::Failed => "nothing (ask again soon)".to_string(),
		};
		println!("{Label}: {Shown}; {} request(s){}", Asked.len(), if Asked.is_empty() { String::new() } else { format!(" {Asked:?}") });
	}

	println!("\n-- Windows' privacy switches for location (read from the registry, nothing written)");
	println!("{:?}", fw_win::weather_location::windows_permission());

}
