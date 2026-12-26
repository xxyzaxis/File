use std::time::Duration;

use fw_win::switcher::{self, ComRoute, Options};

fn median(mut V: Vec<Duration>) -> Duration {

	V.sort();
	V[V.len() / 2]

}

fn main() {

	let First = switcher::list(ComRoute::CallingThread, Options::default());
	let Runs = 20;
	let mut Last = switcher::list(ComRoute::CallingThread, Options::default());
	let (mut Totals, mut Facts, mut Desktops, mut Items) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
	for _ in 0..Runs {
		Last = switcher::list(ComRoute::CallingThread, Options::default());
		Totals.push(Last.took.total);
		Facts.push(Last.took.facts);
		Desktops.push(Last.took.desktops);
		Items.push(Last.took.items);
	}
	let WithOther = switcher::list(ComRoute::CallingThread, Options { other_desktops: true });
	let C = Last.counts;
	println!("top-level windows seen:         {}", C.windows_seen);
	println!("listed by default:              {}", C.listed);
	println!("  minimized:                    {}", C.minimized);
	println!("  suspended (kept):             {}", C.suspended);
	println!("cloaked, on another desktop:    {} (left out by default)", C.on_other_desktop);
	println!("cloaked, not minimized:         {} (left out: a frame with nothing behind it)", C.cloaked_not_minimized);
	println!("cloaked by their own app:       {} (left out)", C.cloaked_by_app);
	println!("cloaked, desktop unknown:       {} (left out)", C.desktop_unknown);
	println!("window in front is a listed one: {}", Last.front_listed);
	println!("with other desktops included:   {}", WithOther.counts.listed);
	println!("first call (cold):              {:?}", First.took.total);
	println!(
		"median of {Runs} calls:            total {:?} = facts {:?} + desktops {:?} + items {:?}",
		median(Totals),
		median(Facts),
		median(Desktops),
		median(Items)
	);
	let Distinct: std::collections::HashSet<&str> = Last.items.iter().map(|I| I.group.as_str()).collect();
	println!("distinct apps among the listed: {}", Distinct.len());
	let UnknownProgram = Last.items.iter().filter(|I| I.exe.is_none() && I.app_id.is_none()).count();
	println!("listed windows with no readable program: {UnknownProgram}");
	let DockTasks = fw_win::tasklist::tasks();
	println!("the dock's task rules list:     {} ({} minimized)", DockTasks.len(), DockTasks.iter().filter(|T| T.minimized).count());
	let Lay = switcher::layout::plan(Last.items.len(), fw_win::dock::Rect::new(0, 0, 2560, 1392), 1.0);
	println!("layout for them on 2560 x 1440 at 100 %: {} columns x {} rows, cards at {:.0} % size, {} shown", Lay.cols, Lay.rows, Lay.factor * 100.0, Lay.visible);

	let Work = fw_win::dock::Rect::new(0, 0, 2560, 1392);
	let mut Pure = Vec::new();
	for _ in 0..1000 {
		let T = std::time::Instant::now();
		let mut S = switcher::session::Session::open(Last.items.clone(), switcher::chord::Scope::AllWindows, false);
		let L = switcher::layout::plan(S.items().len(), Work, 1.0);
		S.fit(&L);
		let Cards: Vec<_> = (0..S.items().len()).map(|I| L.picture(I)).collect();
		std::hint::black_box(&Cards);
		Pure.push(T.elapsed());
	}
	println!("session + layout + card rectangles for {} windows: median {:?} (1000 runs)", Last.items.len(), median(Pure));

}
