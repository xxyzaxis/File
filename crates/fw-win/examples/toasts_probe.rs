use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fw_win::dock::calendar;
use fw_win::toasts::{self, Access, Ago};

fn main() {

	let WatchSecs: u64 = std::env::args().nth(1).and_then(|A| A.parse().ok()).unwrap_or(0);

	println!("-- calendar inputs");
	let First = calendar::first_day_of_week();
	let Today = calendar::today();
	let Grid = calendar::month_grid(Today.year, Today.month, First, Some(Today));
	println!(
		"first day of the week: {First} (0 = Monday)  today is weekday {}  grid: {} rows x {} columns, {} days in the month, {} marked today",
		Today.weekday(),
		Grid.len(),
		Grid[0].len(),
		Grid.iter().flatten().filter(|C| C.in_month).count(),
		Grid.iter().flatten().filter(|C| C.today).count()
	);
	println!("long time pattern has seconds: {}", calendar::long_time_pattern().contains('s'));

	println!("-- the listener (one reading, on the reader thread)");
	let (Tx, Rx) = channel();
	let Started = Instant::now();
	let W = toasts::listener::watch(toasts::POLL_EVERY, move |S| {
		let _ = Tx.send(S.clone());
	});
	let FirstSnap = match Rx.recv_timeout(Duration::from_secs(10)) {
		Ok(S) => S,
		Err(_) => {
			println!("NO reading within 10 s");
			return;
		}
	};
	println!("first callback after {} ms: access {:?}, {} notifications", Started.elapsed().as_millis(), FirstSnap.access, FirstSnap.toasts.len());
	if FirstSnap.access == Access::Granted {
		let Groups = toasts::group(&FirstSnap.toasts);
		let Now = toasts::now_unix();
		let TodayDay = toasts::local_day(Now);
		let (mut NowN, mut MinN, mut HourN, mut YestN, mut DateN) = (0, 0, 0, 0, 0);
		for T in &FirstSnap.toasts {
			match toasts::ago(Now - T.created, TodayDay, toasts::local_day(T.created)) {
				Ago::Now => NowN += 1,
				Ago::Minutes(_) => MinN += 1,
				Ago::Hours(_) => HourN += 1,
				Ago::Yesterday => YestN += 1,
				Ago::Date => DateN += 1,
			}
		}
		println!(
			"groups: {}  with an app id: {}  with a title: {}  with a body: {}  body lines after the clamp, at most: {}",
			Groups.len(),
			FirstSnap.toasts.iter().filter(|T| !T.app_id.is_empty()).count(),
			FirstSnap.toasts.iter().filter(|T| !T.title.is_empty()).count(),
			FirstSnap.toasts.iter().filter(|T| !T.body.is_empty()).count(),
			FirstSnap.toasts.iter().map(|T| toasts::body_lines(&T.body).lines().count()).max().unwrap_or(0),
		);
		println!("ages: now {NowN}, minutes {MinN}, hours {HourN}, yesterday {YestN}, older {DateN}");
		println!("draw order has {} ids, all different: {}", toasts::draw_order(&FirstSnap.toasts, &Groups).len(), {
			let mut o = toasts::draw_order(&FirstSnap.toasts, &Groups);
			o.sort_unstable();
			o.dedup();
			o.len() == FirstSnap.toasts.len()
		});
	} else {
		println!("(access is not granted: the panel would show its one line and the button to {})", toasts::PRIVACY_PAGE);
	}

	println!("-- two polls apart: does the list flicker?");
	W.refresh();
	match Rx.recv_timeout(toasts::POLL_EVERY + Duration::from_secs(2)) {
		Ok(Second) => {
			let D = toasts::diff(&FirstSnap.toasts, &Second.toasts);
			println!("the list changed between two polls: {} added, {} removed, {} changed", D.added.len(), D.removed.len(), D.changed.len());
		}
		Err(_) => println!("no second callback within {} s: the readings were the same, so there was nothing to redraw", toasts::POLL_EVERY.as_secs() + 2),
	}
	drop(W);

	println!("-- the dot's worker (one count now; then, if asked, the events of the folder)");
	let Dir = toasts::hint::notifications_dir();
	println!("notification folder exists: {}", Dir.as_ref().is_some_and(|D| D.is_dir()));
	let (Tx, Rx) = channel();
	let Dot = toasts::hint::start(move |C| {
		let _ = Tx.send(C);
	});
	match Rx.recv_timeout(Duration::from_secs(10)) {
		Ok(C) => println!("first count: access {:?}, {} notifications, the folder is watched: {}", C.access, C.count, Dot.hinted()),
		Err(_) => println!("no first count within 10 s"),
	}
	if WatchSecs > 0 {
		if let Some(D) = Dir.filter(|D| D.is_dir()) {
			let Events = Arc::new(AtomicUsize::new(0));
			let E = Events.clone();
			let Watch = fw_win::watch::watch_dir(&D, Duration::from_millis(300), move || {
				E.fetch_add(1, Ordering::SeqCst);
			});
			if Watch.is_ok() {
				println!("counting the folder's change bursts for {WatchSecs} s (nothing is done with them) ...");
				std::thread::sleep(Duration::from_secs(WatchSecs));
				println!("change bursts seen in {WatchSecs} s: {}", Events.load(Ordering::SeqCst));
			} else {
				println!("the folder cannot be watched");
			}
		}
		let mut Later = 0;
		while Rx.try_recv().is_ok() {
			Later += 1;
		}
		println!("count changes the dot told meanwhile: {Later}");
	}
	drop(Dot);
	std::thread::sleep(Duration::from_millis(300));
	println!("done");

}
