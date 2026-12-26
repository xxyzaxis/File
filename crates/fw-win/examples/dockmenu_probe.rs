use std::path::PathBuf;
use std::time::Instant;

use fw_win::dock::appmenu::{self, Fixed};
use fw_win::dock::model::DockItem;
use fw_win::dock::ownpins::{self, Loaded, PinFile};
use fw_win::dock::{identity, model, pins, preview, winops};

fn own_pin_file() -> PathBuf {

	let Dir = std::env::var_os("FOLDWICK_CONFIG_DIR")
		.filter(|D| !D.is_empty())
		.map(PathBuf::from)
		.or_else(|| std::env::var_os("APPDATA").map(|A| PathBuf::from(A).join("foldwick")))
		.unwrap_or_default();
	Dir.join(ownpins::FILE)

}

fn main() {

	let T = Instant::now();
	let WindowsPins = pins::read_pins();
	println!("== WINDOWS TASKBAR PINS (read only): {} in {:?}", WindowsPins.len(), T.elapsed());

	let File = own_pin_file();
	match ownpins::load_checked(&File) {
		Loaded::Absent => println!("== DOCK'S OWN PIN LIST: no file (the island follows the taskbar)"),
		Loaded::Unreadable => println!("== DOCK'S OWN PIN LIST: a file that cannot be read (the island follows the taskbar; it would be set aside, never written over)"),
		Loaded::Found(F) => println!("== DOCK'S OWN PIN LIST: a file, seeded: {}, {} pins", F.seeded, F.pins.len()),
	}

	let T = Instant::now();
	let Groups = identity::running_groups();
	let TookGroups = T.elapsed();
	let Foreground = fw_win::dock::foreground_root();
	let Items = model::merge(&WindowsPins, Groups, Foreground);
	let Apps: Vec<_> = Items.iter().filter_map(|I| if let DockItem::App(A) = I { Some(A) } else { None }).collect();
	let Running: Vec<_> = Apps.iter().filter(|A| A.running()).collect();
	println!("== DOCK ITEMS: {} apps ({} running, {} pinned by the taskbar), groups read in {:?}", Apps.len(), Running.len(), Apps.iter().filter(|A| A.pinned).count(), TookGroups);

	let mut Seeded = PinFile::default();
	Seeded.seed(&WindowsPins);
	let Found = Apps.iter().filter(|A| A.pinned && Seeded.find(A).is_some()).count();
	let Pinned = Apps.iter().filter(|A| A.pinned).count();
	let FalseHits = Apps.iter().filter(|A| !A.pinned && Seeded.find(A).is_some()).count();
	println!("== DRY-RUN SEEDING: {} pins copied; {Found} of {Pinned} pinned apps found again; {FalseHits} unpinned apps wrongly found", Seeded.pins.len());

	let (mut open, mut Pin, mut Unpin, mut CloseOne, mut CloseAll, mut End, mut NothingToPin) = (0, 0, 0, 0, 0, 0, 0);
	let mut EndLines: Vec<String> = Vec::new();
	for A in &Apps {
		let CanPin = ownpins::pin_from_app(A).is_some();
		if !CanPin && !A.pinned {
			NothingToPin += 1;
		}
		let Targets = fw_win::dock::winops::end_task_processes(&fw_win::dock::winops::refs(&A.windows));
		if A.running() {
			EndLines.push(format!("   {:<28} {} window(s) -> {}", A.name.chars().take(28).collect::<String>(), A.windows.len(), if Targets.is_empty() { "no row (the shell's, or a frame with nothing inside)".to_string() } else { format!("{} process(es): {Targets:?}", Targets.len()) }));
		}
		for Row in appmenu::fixed_rows(A.launch.is_some(), A.launch.as_ref().is_some_and(|L| L.file().is_some()), CanPin, A.pinned, A.windows.len(), !Targets.is_empty()) {
			match Row {
				Fixed::Open => open += 1,
				Fixed::Pin => Pin += 1,
				Fixed::Unpin => Unpin += 1,
				Fixed::CloseWindow => CloseOne += 1,
				Fixed::CloseAll(_) => CloseAll += 1,
				Fixed::EndTask => End += 1,
				Fixed::RunAsAdmin | Fixed::OpenLocation | Fixed::Properties | Fixed::MoveToMonitor(_) | Fixed::FitToScreen | Fixed::PinStart | Fixed::UnpinStart | Fixed::PinHere | Fixed::PinEverywhere => {}
			}
		}
	}
	println!("== APP MENUS: rows over all apps: name {open}, pin {Pin}, unpin {Unpin}, close one window {CloseOne}, close all {CloseAll}, end task {End}; apps that cannot be pinned: {NothingToPin}");
	println!("== END TASK would end (nothing is ended by this probe):");
	for L in &EndLines {
		println!("{L}");
	}

	let All: Vec<isize> = Apps.iter().flat_map(|A| A.windows.iter().copied()).collect();
	println!("== APP SOUND (read only; the wheel's lines per notch: {}):", fw_win::appvolume::wheel_lines());
	for A in Apps.iter().filter(|A| A.running()) {
		let T = Instant::now();
		let (N, Level) = fw_win::appvolume::read(&A.windows, &All);
		let Name: String = A.name.chars().take(28).collect();
		match Level {
			Some(L) => println!("   {Name:<28} {N} session(s), {} %{}  ({:?})", L.percent(), if L.muted { ", muted" } else { "" }, T.elapsed()),
			None => println!("   {Name:<28} no sound session  ({:?})", T.elapsed()),
		}
	}

	for (Pid, Owner, Level) in fw_win::appvolume::probe(&All) {
		let Exe = |P: u32| fw_win::tasklist::process_exe_path(P).and_then(|E| E.file_name().map(|N| N.to_string_lossy().into_owned())).unwrap_or_else(|| "?".into());
		println!("   session of {Pid} ({}) -> {} : {}", Exe(Pid), Owner.map_or("nobody".to_string(), |o| format!("{o} ({})", Exe(o))), Level.map_or("?".to_string(), |L| format!("{} %", L.percent())));
	}

	let Layouts = fw_win::inputlang::layouts();
	let Now = fw_win::inputlang::current();
	println!("== INPUT LANGUAGE: {} layout(s): {:?}; the window in front types in {:?}", Layouts.len(), Layouts.iter().map(|L| fw_win::inputlang::code(*L)).collect::<Vec<_>>(), Now.code);

	let T = Instant::now();
	let (mut Total, mut Minimized, mut Untitled) = (0usize, 0usize, 0usize);
	for A in &Running {
		for &W in &A.windows {
			Total += 1;
			if winops::is_minimized(W) {
				Minimized += 1;
			}
			if winops::window_title(W).trim().is_empty() {
				Untitled += 1;
			}
		}
	}
	println!("== PREVIEW CARDS: {Total} windows of {} running apps ({Minimized} minimised: large icon; {Untitled} without a title), titles read in {:?}", Running.len(), T.elapsed());
	if let Some(Biggest) = Running.iter().map(|A| A.windows.len()).max() {
		let G = preview::grid(Biggest, 2560.0);
		let (W, H) = preview::layout(&vec![None; Biggest], 2560.0).size();
		println!("   the biggest app has {Biggest} windows: {} columns x {} rows, {} shown, {} not shown, window {W:.0} x {H:.0} logical px (shapes unknown: 16:10)", G.cols, G.rows, G.shown, G.hidden);
	}
	{
		use fw_win::switcher::thumbs::{Dwm, ThumbApi, usable_size};
		let (mut Low, mut Mid, mut High, mut Unknown) = (0usize, 0usize, 0usize, 0usize);
		for A in &Running {
			for &W in &A.windows {
				match usable_size(Dwm.window_size(W), winops::is_minimized(W)) {
					None => Unknown += 1,
					Some(s) => {
						let Ph = preview::pic_height(Some(s));
						if Ph <= (preview::pic_w() * preview::MIN_PIC_RATIO).round() {
							Low += 1
						} else if Ph >= (preview::pic_w() * preview::MAX_PIC_RATIO).round() {
							High += 1
						} else {
							Mid += 1
						}
					}
				}
			}
		}
		println!("   box heights of those windows: {Low} at the lowest limit, {Mid} between, {High} at the highest limit, {Unknown} not known (16:10)");
	}

}
