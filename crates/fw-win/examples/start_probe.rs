use std::time::{Duration, Instant};

use fw_win::apps::App;
use fw_win::dock::{power, startapps, startlist, startpins};

fn main() {

	let Turkish = fw_win::encoding::user_locale_is_turkish();
	println!("user locale is Turkish: {Turkish}");

	let T = Instant::now();
	let Listed = fw_win::sta::call(Duration::from_secs(20), fw_win::apps::list);
	let Apps: Vec<App> = match Listed {
		Some(Ok(A)) => A,
		Some(Err(E)) => {
			println!("apps::list failed: {E:#}");
			return;
		}
		None => {
			println!("apps::list: no answer from the shell thread in 20 s");
			return;
		}
	};
	println!("installed apps: {} (cold list on the shell thread: {} ms)", Apps.len(), T.elapsed().as_millis());
	let T = Instant::now();
	let Again = fw_win::sta::call(Duration::from_secs(20), fw_win::apps::list);
	println!("  the same list again: {} apps, {} ms", Again.and_then(|R| R.ok()).map_or(0, |A| A.len()), T.elapsed().as_millis());

	let T = Instant::now();
	let (Apps, Rows) = startlist::sort_and_rows(Apps, Turkish);
	let RowsUs = T.elapsed().as_micros();
	let Headers: Vec<String> = Rows.iter().filter_map(|R| if let startlist::Row::Header(H) = R { Some(H.clone()) } else { None }).collect();
	println!("sort and rows: {} ({} headers: {}) in {RowsUs} us", Rows.len(), Headers.len(), Headers.join(" "));
	let UniqueHeaders = Headers.iter().collect::<std::collections::HashSet<_>>().len() == Headers.len();
	println!("each heading appears once: {UniqueHeaders}");

	let T = Instant::now();
	let Taskbar = fw_win::dock::pins::read_pins();
	let Seeded = startpins::seed(&Taskbar, &Apps);
	println!("taskbar pins: {}, seed for Start: {} ({} ms)", Taskbar.len(), Seeded.len(), T.elapsed().as_millis());
	for Tb in &Taskbar {
		let Hit = Seeded.iter().any(|P| Apps.iter().any(|A| A.id == P.id && (A.name.to_lowercase() == Tb.name.to_lowercase() || Tb.aumid.as_deref().is_some_and(|X| X.eq_ignore_ascii_case(&A.id)))));
		if !Hit {
			println!("  a taskbar pin matched by program or not at all: name length {}", Tb.name.chars().count());
		}
	}

	let T = Instant::now();
	let Sample: Vec<&App> = Apps.iter().take(30).collect();
	let Found = Sample.iter().filter(|A| startapps::location(A).is_some()).count();
	println!("program found for {Found} of the first {} apps ({} ms for all)", Sample.len(), T.elapsed().as_millis());

	let N = power::display_name();
	println!("display name: {} characters", N.chars().count());

}
