fn main() -> anyhow::Result<()> {

	let Want = std::env::args().nth(1).unwrap_or_default().to_lowercase();
	let Go = std::env::args().nth(2).as_deref() == Some("go");
	let Apps = fw_win::apps::list()?;
	println!("{} apps", Apps.len());
	for App in Apps.iter().filter(|A| !Want.is_empty() && A.name.to_lowercase().contains(&Want)).take(4) {
		let Target = fw_win::dock::startapps::location(App);
		let App1 = App.clone();
		let Way = fw_win::sta::call(std::time::Duration::from_secs(10), move || fw_win::apps::direct_way_of(&App1));
		println!("{:?}: id {:?}, file behind it {:?}, direct way {:?}", App.name, App.id, Target, Way);
		if let Some(Way) = std::env::args().nth(2).filter(|W| W == "shell" || W == "direct") {
			let App2 = App.clone();
			let T = std::time::Instant::now();
			let R = fw_win::sta::call(std::time::Duration::from_secs(40), move || if Way == "shell" { fw_win::shellfolder::open(&App2.parsing()) } else { fw_win::apps::launch_directly_for_probe(&App2) });
			println!("  {:?} after {} ms", R.map(|x| x.map_err(|e| e.to_string())), T.elapsed().as_millis());
			break;
		}
		if Go {
			println!("  start: {:?}", fw_win::dock::startapps::launch(App).map_err(|e| e.to_string()));
			break;
		}
	}
	Ok(())

}
