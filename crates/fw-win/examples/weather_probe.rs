fn main() -> anyhow::Result<()> {

	let City = std::env::args().nth(1).unwrap_or_else(|| "London".into());
	let Geo = fw_win::weather::http_get(&fw_win::weather::geocode_url(&City), 8000)?;
	let Some(Place) = fw_win::weather::parse_geocode(&Geo)? else {
		println!("no such place: {City}");
		return Ok(());
	};
	let Cur = fw_win::weather::http_get(&fw_win::weather::forecast_url(Place.latitude, Place.longitude), 8000)?;
	let Obs = fw_win::weather::parse_current(&Cur)?;
	println!("{Place:?}\n{Obs:?}");
	Ok(())

}
