use std::sync::Arc;

use fw_win::switcher::hook::{FakeFeed, KeyFeed, LLKHF_ALTDOWN, LLKHF_INJECTED, VK_LMENU, VK_TAB};
use fw_win::winkey::fakes::FakeMask;
use fw_win::winkey::machine::VK_LWIN;
use fw_win::winkey::{Clock, KeyLayer, Posted, STALE_AFTER_MS, Shared};

struct Rig {
	feed: FakeFeed,
	shared: Arc<Shared>,
	clock: Arc<Clock>,
	mask: Arc<FakeMask>,
}

fn rig(LogOnly: bool) -> Rig {

	let clock = Arc::new(Clock::manual());
	clock.set(10_000);
	let shared = Arc::new(Shared::new(clock.clone(), LogOnly));
	shared.set_wanted(true, true);
	shared.beat(false);
	let Mask = Arc::new(FakeMask::default());
	let mut Layer = KeyLayer::new(shared.clone(), Mask.clone(), false, false);
	let mut Feed = FakeFeed::default();
	Feed.start_raw(Box::new(move |K| Layer.on_event(K))).expect("a fake feed starts");
	Rig { feed: Feed, shared, clock, mask: Mask }

}

fn show(Name: &str, R: &mut Rig, Script: &[(&str, u32, u32, u32, bool)]) {

	let Before = R.mask.sent();
	let mut Line = String::new();
	for (What, Vk, Scan, Flags, Down) in Script {
		let Swallowed = R.feed.push_raw(*Vk, *Scan, *Flags, *Down);
		Line.push_str(&format!("{What}{}{} ", if *Down { "+" } else { "-" }, if Swallowed { "(swallowed)" } else { "" }));
	}
	let Posts: Vec<Posted> = std::iter::from_fn(|| R.shared.pop()).collect();
	println!("{Name}\n  events: {Line}\n  mask keys asked for: {}\n  posted: {Posts:?}", R.mask.sent() - Before);

}

fn main() {

	let Tap = [("Win", VK_LWIN, 0x5B, 0, true), ("Win", VK_LWIN, 0x5B, 0, false)];
	let Chord = [("Win", VK_LWIN, 0x5B, 0, true), ("E", 0x45, 0x12, 0, true), ("E", 0x45, 0x12, 0, false), ("Win", VK_LWIN, 0x5B, 0, false)];
	let AltTab = [
		("Alt", VK_LMENU, 0x38, LLKHF_ALTDOWN, true),
		("Tab", VK_TAB, 0x0F, LLKHF_ALTDOWN, true),
		("Tab", VK_TAB, 0x0F, LLKHF_ALTDOWN, false),
		("Alt", VK_LMENU, 0x38, 0, false),
	];
	let InjectedTap = [("Win", VK_LWIN, 0x5B, LLKHF_INJECTED, true), ("Win", VK_LWIN, 0x5B, LLKHF_INJECTED, false)];

	let mut R = rig(false);
	show("a clean tap of the Windows key", &mut R, &Tap);
	show("Win+E (a chord)", &mut R, &Chord);
	show("a tap sent by a program (the dock's own Start button)", &mut R, &InjectedTap);
	show("Alt+Tab, released", &mut R, &AltTab);

	R.clock.set(10_000 + STALE_AFTER_MS + 1);
	show("Alt+Tab with a stale heartbeat (fails open)", &mut R, &AltTab);
	show("a tap with a stale heartbeat (fails open)", &mut R, &Tap);

	let mut L = rig(true);
	show("log-only: a tap", &mut L, &Tap);
	show("log-only: Alt+Tab", &mut L, &AltTab);

}
