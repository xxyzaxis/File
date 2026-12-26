use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui::*;

use super::parts::{Part, Why};

pub const FILE: &str = "dock-parts.txt";

const HOST_EVERY: Duration = Duration::from_secs(3);
const PAGE_EVERY: Duration = Duration::from_secs(2);
const PAGE_GIVES_UP: Duration = Duration::from_secs(30);

pub fn encode(Faults: &[(Part, Why)]) -> String {
	Faults.iter().map(|(P, W)| format!("{} {}\n", P.token(), W.token())).collect()
}

pub fn decode(Text: &str) -> Vec<(Part, Why)> {

	let mut Out: Vec<(Part, Why)> = Vec::new();
	for Line in Text.lines() {
		let mut Words = Line.split_whitespace();
		let (Some(P), Some(W)) = (Words.next(), Words.next()) else { continue };
		if let (Some(P), Some(W)) = (Part::from_token(P), Why::from_token(W))
			&& !Out.contains(&(P, W))
		{
			Out.push((P, W));
		}
	}
	Out

}

pub fn why_of_fault(F: fw_win::taskbar_hide::Fault) -> Why {

	use fw_win::taskbar_hide::Fault;
	match F {
		Fault::GuardMissing => Why::GuardMissing,
		Fault::GuardNotConfirmed => Why::GuardNotConfirmed,
		Fault::GuardLost => Why::GuardLost,
		Fault::RecordNotSaved => Why::RecordNotSaved,
	}

}

pub fn merge(Noted: &[(Part, Why)], Taskbar: Option<Why>) -> Vec<(Part, Why)> {

	let mut All: Vec<(Part, Why)> = Noted.to_vec();
	if let Some(W) = Taskbar {
		All.retain(|(P, _)| *P != Part::Taskbar);
		All.push((Part::Taskbar, W));
	}
	All.sort_by_key(|(P, _)| Part::ALL.iter().position(|X| X == P));
	All.dedup();
	All

}

fn file_path() -> Option<std::path::PathBuf> {
	crate::settings::path().and_then(|P| P.parent().map(|D| D.join(FILE)))
}

static NOTED: Mutex<Vec<(Part, Why)>> = Mutex::new(Vec::new());

pub fn note(Part: Part, Why: Option<Why>) {

	let mut G = NOTED.lock().unwrap_or_else(|P| P.into_inner());
	G.retain(|(P, _)| *P != Part);
	if let Some(W) = Why {
		G.push((Part, W));
	}

}

static WRITTEN: Mutex<Option<Vec<(Part, Why)>>> = Mutex::new(None);

fn look(Taskbar: Option<Why>) -> Vec<(Part, Why)> {

	let Noted = NOTED.lock().unwrap_or_else(|P| P.into_inner()).clone();
	let Now = merge(&Noted, Taskbar);
	let mut Written = WRITTEN.lock().unwrap_or_else(|P| P.into_inner());
	if Written.as_ref() != Some(&Now) {
		*Written = Some(Now.clone());
		let Seq = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
		write_in_background(Now.clone(), Seq);
	}
	Now

}

static LATEST: AtomicU64 = AtomicU64::new(0);
static WRITING: Mutex<()> = Mutex::new(());

fn write_ordered(Path: &std::path::Path, Faults: &[(Part, Why)], Seq: u64, Latest: &AtomicU64, Writing: &Mutex<()>) -> bool {

	let _one = Writing.lock().unwrap_or_else(|P| P.into_inner());
	if Latest.load(Ordering::SeqCst) != Seq {
		return false;
	}
	if Faults.is_empty() {
		let _ = std::fs::remove_file(Path);
	} else if let Err(E) = std::fs::write(Path, encode(Faults)) {
		log::warn!("dock parts: the status file could not be written: {E}");
		return false;
	}
	true

}

fn write_in_background(Faults: Vec<(Part, Why)>, Seq: u64) {

	let Some(Path) = file_path() else { return };
	let Spawned = std::thread::Builder::new().name("fw-parts-status".into()).spawn(move || {
		write_ordered(&Path, &Faults, Seq, &LATEST, &WRITING);
	});
	if let Err(E) = Spawned {
		log::warn!("dock parts: the status writer could not start: {E}");
	}

}

pub fn stop() {

	let Seq = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
	if let Some(Path) = file_path() {
		let _one = WRITING.lock().unwrap_or_else(|P| P.into_inner());
		if LATEST.load(Ordering::SeqCst) == Seq {
			let _ = std::fs::remove_file(Path);
		}
	}

}

pub fn start(Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		loop {
			let Alive = Cx.update(|Cx| {
				if !Cx.has_global::<super::host::Host>() {
					return false;
				}
				look(crate::shell::taskbar_hide::fault(Cx).map(why_of_fault));
				true
			});
			if !Alive {
				break;
			}
			Cx.background_executor().timer(HOST_EVERY).await;
		}
	})
	.detach();
}

struct Seen {
	faults: Vec<(Part, Why)>,
	asked: Option<Instant>,
}

static SEEN: Mutex<Seen> = Mutex::new(Seen { faults: Vec::new(), asked: None });
static LOOPING: AtomicBool = AtomicBool::new(false);

pub fn cached() -> Vec<(Part, Why)> {
	SEEN.lock().unwrap_or_else(|P| P.into_inner()).faults.clone()
}

fn read_now() -> Vec<(Part, Why)> {

	if !super::control::is_running() {
		return Vec::new();
	}
	file_path().and_then(|P| std::fs::read_to_string(P).ok()).map(|T| decode(&T)).unwrap_or_default()

}

fn wants_looking(Asked: Option<Instant>, Now: Instant, DockOn: bool) -> bool {
	DockOn && Asked.is_some_and(|T| Now.saturating_duration_since(T) < PAGE_GIVES_UP)
}

pub fn poll(Cx: &mut App) {

	let On = Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_enabled);
	SEEN.lock().unwrap_or_else(|P| P.into_inner()).asked = Some(Instant::now());
	if !On || LOOPING.swap(true, Ordering::SeqCst) {
		return;
	}
	Cx.spawn(async move |Cx| {
		loop {
			let Found = Cx.background_executor().spawn(async { read_now() }).await;
			let Again = Cx.update(|Cx| {
				let Changed = {
					let mut G = SEEN.lock().unwrap_or_else(|P| P.into_inner());
					let Changed = G.faults != Found;
					G.faults = Found;
					Changed
				};
				if Changed {
					Cx.refresh_windows();
				}
				let On = Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_enabled);
				let Asked = SEEN.lock().unwrap_or_else(|P| P.into_inner()).asked;
				wants_looking(Asked, Instant::now(), On)
			});
			if !Again {
				break;
			}
			Cx.background_executor().timer(PAGE_EVERY).await;
		}
		LOOPING.store(false, Ordering::SeqCst);
	})
	.detach();

}

#[cfg(test)]
mod tests {
	use super::{AtomicU64, Duration, Instant, Mutex, NOTED, PAGE_GIVES_UP, FILE, Part, Why, decode, encode, merge, note, why_of_fault, wants_looking, write_ordered};
	use std::sync::atomic::Ordering;

	#[test]
	fn the_file_round_trips_and_an_empty_set_is_an_empty_file() {

		let Faults = vec![(Part::Taskbar, Why::GuardMissing), (Part::WinKey, Why::HookRefused), (Part::Switcher, Why::HookRefused)];
		assert_eq!(decode(&encode(&Faults)), Faults);
		assert_eq!(encode(&[]), "");
		assert!(decode("").is_empty());

	}

	#[test]
	fn a_line_that_is_not_understood_is_skipped_and_a_pair_is_listed_once() {

		let Text = "taskbar guard-missing\nnonsense words\ntaskbar something-new\n\nwinkey\ntaskbar guard-missing\r\n  tray   not-started  \n";
		assert_eq!(decode(Text), [(Part::Taskbar, Why::GuardMissing), (Part::TrayHost, Why::NotStarted)]);

	}

	#[test]
	fn the_faults_to_write_are_the_noted_ones_and_the_taskbars_in_the_order_of_the_parts() {

		assert!(merge(&[], None).is_empty());
		let Noted = [(Part::TrayHost, Why::NotStarted), (Part::WinKey, Why::HookRefused)];
		assert_eq!(merge(&Noted, Some(Why::GuardLost)), [(Part::Taskbar, Why::GuardLost), (Part::WinKey, Why::HookRefused), (Part::TrayHost, Why::NotStarted)]);
		assert_eq!(merge(&[(Part::Taskbar, Why::NotStarted)], Some(Why::GuardMissing)), [(Part::Taskbar, Why::GuardMissing)]);
		assert_eq!(merge(&[(Part::Taskbar, Why::NotStarted)], None), [(Part::Taskbar, Why::NotStarted)]);

	}

	#[test]
	fn the_fault_of_the_taskbar_becomes_the_reason_the_page_tells() {

		use fw_win::taskbar_hide::Fault;
		assert_eq!(why_of_fault(Fault::GuardMissing), Why::GuardMissing);
		assert_eq!(why_of_fault(Fault::GuardNotConfirmed), Why::GuardNotConfirmed);
		assert_eq!(why_of_fault(Fault::GuardLost), Why::GuardLost);
		assert_eq!(why_of_fault(Fault::RecordNotSaved), Why::RecordNotSaved);

	}

	#[test]
	fn a_part_that_started_takes_its_fault_away() {

		note(Part::Desktop, Some(Why::NotStarted));
		assert!(NOTED.lock().unwrap().contains(&(Part::Desktop, Why::NotStarted)));
		note(Part::Desktop, Some(Why::NotStarted));
		assert_eq!(NOTED.lock().unwrap().iter().filter(|(p, _)| *p == Part::Desktop).count(), 1, "noted twice is noted once");
		note(Part::Desktop, None);
		assert!(!NOTED.lock().unwrap().iter().any(|(p, _)| *p == Part::Desktop));

	}

	#[test]
	fn a_write_that_was_overtaken_writes_nothing_so_the_newest_word_is_the_one_on_file() {

		let Dir = std::env::temp_dir().join(format!("fw-parts-status-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Path = Dir.join(FILE);
		let (Latest, Lock) = (AtomicU64::new(0), Mutex::new(()));
		let Fault = [(Part::Taskbar, Why::GuardMissing)];
		Latest.store(2, Ordering::SeqCst);
		assert!(write_ordered(&Path, &[], 2, &Latest, &Lock), "the newest write goes through (nothing to remove here)");
		assert!(!write_ordered(&Path, &Fault, 1, &Latest, &Lock), "the older write finds it was overtaken");
		assert!(!Path.exists(), "so the file the clear left is not brought back");
		Latest.store(3, Ordering::SeqCst);
		assert!(write_ordered(&Path, &Fault, 3, &Latest, &Lock));
		assert_eq!(decode(&std::fs::read_to_string(&Path).unwrap()), Fault);
		Latest.store(4, Ordering::SeqCst);
		assert!(write_ordered(&Path, &[], 4, &Latest, &Lock));
		assert!(!Path.exists());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn the_page_looks_only_while_it_is_drawn_and_the_switch_is_on() {

		let T0 = Instant::now();
		assert!(wants_looking(Some(T0), T0 + Duration::from_secs(5), true));
		assert!(!wants_looking(Some(T0), T0 + Duration::from_secs(5), false), "the switch is off: nothing to look for");
		assert!(!wants_looking(Some(T0), T0 + PAGE_GIVES_UP + Duration::from_secs(1), true), "not drawn for a long time");
		assert!(!wants_looking(None, T0, true));

	}

	#[test]
	fn the_status_file_lives_in_the_settings_folder_and_carries_words_only() {

		assert_eq!(FILE, "dock-parts.txt");
		let Text = encode(&[(Part::Taskbar, Why::GuardMissing)]);
		assert!(!Text.contains('\\') && !Text.contains(':'), "no path, no name: {Text}");

	}
}
