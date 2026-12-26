use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const FILE: &str = "shell-timing.log";

static WRITTEN: Mutex<Option<Vec<String>>> = Mutex::new(None);

static PENDING: AtomicUsize = AtomicUsize::new(0);

static PENDING_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

const LATE_MS: u64 = 1500;

static LATE_WRITTEN: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn on() -> bool {

	static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*ON.get_or_init(|| std::env::var_os(fw_win::shellhost::ready::VAR).is_some() && std::env::args().any(|A| A == "--shell"))

}

pub fn mark(Step: &str) {

	if !on() {
		return;
	}
	let mut G = WRITTEN.lock().unwrap_or_else(|E| E.into_inner());
	let First = G.is_none();
	let Written = G.get_or_insert_with(Vec::new);
	if Written.iter().any(|S| S == Step) {
		return;
	}
	Written.push(Step.to_string());
	let Some(Dir) = crate::settings::local_data_dir() else { return };
	let Line = format!("{:>7} ms  {Step}\r\n", fw_win::process_age_ms());
	let File = if First {
		std::fs::File::create(Dir.join(FILE))
	} else {
		std::fs::OpenOptions::new().append(true).create(true).open(Dir.join(FILE))
	};
	if let Ok(mut F) = File {
		let _ = F.write_all(Line.as_bytes());
	}

}

pub fn frame_begin() {

	PENDING.store(0, Ordering::Relaxed);
	if on() {
		PENDING_NAMES.lock().unwrap_or_else(|E| E.into_inner()).clear();
	}

}

pub fn icon_pending(Name: &str) {

	PENDING.fetch_add(1, Ordering::Relaxed);
	if on() {
		let mut Names = PENDING_NAMES.lock().unwrap_or_else(|E| E.into_inner());
		if Names.len() < 40 {
			Names.push(Name.to_string());
		}
	}

}

pub fn frame_done(Items: usize) {

	if !on() || Items == 0 {
		return;
	}
	mark(&format!("desktop of {Items} icons: first frame with its icons laid out"));
	let Pending = PENDING.load(Ordering::Relaxed);
	if Pending == 0 {
		mark(&format!("desktop of {Items} icons: every icon has its picture"));
	} else if fw_win::process_age_ms() >= LATE_MS {
		let mut Written = LATE_WRITTEN.lock().unwrap_or_else(|E| E.into_inner());
		if !Written.contains(&Items) {
			Written.push(Items);
			drop(Written);
			let Names = PENDING_NAMES.lock().unwrap_or_else(|E| E.into_inner()).join(", ");
			mark(&format!("desktop of {Items} icons: {Pending} still without their picture after {LATE_MS} ms: {Names}"));
		}
	}

}
