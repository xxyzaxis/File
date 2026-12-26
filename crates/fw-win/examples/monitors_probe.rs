use fw_win::dock::monitors::{self, AppsWhere, Wants};

fn main() {

	let T0 = std::time::Instant::now();
	let Displays = monitors::displays();
	let ListUs = T0.elapsed().as_micros();
	println!("{} monitor(s), listed in {ListUs} us", Displays.len());
	for D in &Displays {
		println!(
			"  {} {}x{} at ({},{}) work {}x{} at {} dpi{}",
			D.name,
			D.info.rect.width(),
			D.info.rect.height(),
			D.info.rect.left,
			D.info.rect.top,
			D.info.work.width(),
			D.info.work.height(),
			D.info.dpi,
			if D.primary { "  (primary)" } else { "" }
		);
	}

	println!("secondary docks wanted: switch on {}, switch off {}", monitors::wanted(true, &Displays).len(), monitors::wanted(false, &Displays).len());
	let Have: Vec<(String, fw_win::dock::MonitorInfo)> = Vec::new();
	println!("changes from no secondary docks, switch on: {:?}", monitors::reconcile(&Have, &Displays, true).iter().map(|c| format!("{c:?}")).collect::<Vec<_>>());

	let Middle = fw_win::dock::layout::middle_width(&[44.0; 11], 1);
	for D in Displays.iter().filter(|D| !D.primary) {
		let Unit = D.info.scale().max(0.5);
		let W = Wants { area: D.info.work.width() as f32 / Unit, left_field: 276.0, left_button: 88.0, right_with_bell: 134.0, middle: Middle };
		println!("  {} holds {:?} at {:.0} units wide (a made-up middle island of {Middle:.0})", D.name, monitors::content(false, &W), W.area);
		let Narrow = Wants { area: 640.0, ..W };
		println!("  ... and at 640 units: {:?}", monitors::content(false, &Narrow));
	}

	let T1 = std::time::Instant::now();
	let Tasks = fw_win::tasklist::tasks();
	let ListedUs = T1.elapsed().as_micros();
	let T2 = std::time::Instant::now();
	let On: Vec<Option<isize>> = Tasks.iter().map(|T| monitors::monitor_of_window(T.hwnd)).collect();
	let AskedUs = T2.elapsed().as_micros();
	println!("{} task window(s) listed in {ListedUs} us; the monitor of each asked in {AskedUs} us in all ({} us each)", Tasks.len(), AskedUs / Tasks.len().max(1) as u128);
	println!("  with no monitor told: {}", On.iter().filter(|M| M.is_none()).count());
	let Groups = fw_win::tasklist::grouped(Tasks);
	for D in &Displays {
		let There = On.iter().filter(|M| **M == Some(D.info.handle)).count();
		let AppsAll = Groups.len();
		let AppsHere = monitors::filter_groups(AppsWhere::WindowMonitor, D.info.handle, Groups.clone(), |T| monitors::monitor_of_window(T.hwnd)).len();
		println!("  {}: {There} window(s); apps shown: {AppsAll} (every app everywhere), {AppsHere} (where the window is)", D.name);
	}

}
