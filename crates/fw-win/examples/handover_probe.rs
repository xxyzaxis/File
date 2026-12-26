use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fw_win::handover;
use fw_win::single_instance::{self, Role};

fn epoch_ms() -> u128 {
	SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |D| D.as_millis())
}

fn log_path() -> PathBuf {
	PathBuf::from(std::env::var_os("HANDOVER_PROBE_LOG").expect("HANDOVER_PROBE_LOG"))
}

fn log(Line: &str) {
	if let Ok(mut F) = std::fs::OpenOptions::new().create(true).append(true).open(log_path()) {
		let _ = F.write_all(format!("{} {Line}\n", epoch_ms()).as_bytes());
	}
}

#[derive(Clone, Copy, PartialEq)]
enum Proto {
	Old,
	New,
}

#[derive(Clone, Copy)]
struct Plan {
	close_at: Option<u64>,
	save_ms: u64,
	teardown_ms: u64,
	busy: Option<(u64, u64)>,
	windowless: bool,
}

struct Req {
	text: String,
	ack: Option<handover::Ack>,
}

fn run_first(Proto: Proto, Plan: Plan) {

	let Role = match Proto {
		Proto::Old => single_instance::acquire("first"),
		Proto::New => handover::acquire("first"),
	};
	let Role::Primary(_guard) = Role else { std::process::exit(3) };
	let (Tx, Rx) = mpsc::channel::<Req>();
	let Tx = Mutex::new(Tx);
	match Proto {
		Proto::Old => single_instance::serve(move |M| {
			let _ = Tx.lock().unwrap().send(Req { text: M, ack: None });
		}),
		Proto::New => handover::serve(move |M, Ack| {
			let _ = Tx.lock().unwrap().send(Req { text: M, ack: Some(Ack) });
		}),
	}
	let Start = Instant::now();
	log(&format!("READY {}", epoch_ms()));
	let mut Closed = false;
	let mut BusyDone = Plan.busy.is_none();
	let mut WindowOpen = !Plan.windowless;
	let mut Stays = Plan.windowless;
	let Handle = |R: Req, Dying: bool, WindowOpen: &mut bool, Stays: &mut bool| {
		log(&format!("HANDLED {} {}", R.text, if Dying { "dying" } else { "alive" }));
		if !Dying && !*WindowOpen {
			*WindowOpen = true;
			*Stays = true;
		}
		if let Some(Ack) = R.ack
			&& Ack.done()
		{
			log("quit looked at again");
		}
	};
	loop {
		let Now = Start.elapsed().as_millis() as u64;
		if let Some((At, Len)) = Plan.busy
			&& !BusyDone
			&& Now >= At
		{
			log("BUSY begins");
			std::thread::sleep(Duration::from_millis(Len));
			BusyDone = true;
			log("BUSY ends");
		}
		if let Some(At) = Plan.close_at
			&& !Closed
			&& !Stays
			&& Now >= At
		{
			Closed = true;
			WindowOpen = false;
			log("LAST WINDOW CLOSED");
			let Go = match Proto {
				Proto::Old => true,
				Proto::New => handover::GATE.try_leave(),
			};
			if !Go {
				log("quit deferred: a request is in flight");
			} else {
				log("QUIT begins (UI thread blocked)");
				std::thread::sleep(Duration::from_millis(Plan.save_ms));
				while let Ok(R) = Rx.try_recv() {
					Handle(R, true, &mut WindowOpen, &mut Stays);
				}
				log("QUIT task queued, process tearing down");
				std::thread::sleep(Duration::from_millis(Plan.teardown_ms));
				log("EXIT");
				std::process::exit(0);
			}
		}
		if let Ok(R) = Rx.recv_timeout(Duration::from_millis(2)) {
			Handle(R, false, &mut WindowOpen, &mut Stays);
		}
		if Start.elapsed() > Duration::from_secs(60) {
			std::process::exit(4);
		}
	}

}

static TAKEN: Mutex<Vec<single_instance::InstanceGuard>> = Mutex::new(Vec::new());
static SERVING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static TAKER_HANDLED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn serve_as_taker(Proto: Proto) {

	let Group = std::env::var("FOLDWICK_INSTANCE").unwrap_or_default();
	{
		let mut Served = SERVING.lock().unwrap();
		if Served.contains(&Group) {
			return;
		}
		Served.push(Group);
	}
	match Proto {
		Proto::Old => single_instance::serve(|M| TAKER_HANDLED.lock().unwrap().push(M)),
		Proto::New => handover::serve(|M, Ack| {
			TAKER_HANDLED.lock().unwrap().push(M);
			Ack.done();
		}),
	}

}

#[derive(Clone, Debug, PartialEq)]
enum Outcome {
	Shown,
	Flicker,
	Lost,
	Double,
}

struct Row {
	scenario: String,
	shown: usize,
	flicker: usize,
	lost: usize,
	double: usize,
	took_ms: Vec<u128>,
}

fn run_scenario(Exe: &Path, Proto: Proto, Name: &str, Plan: Plan, n: usize, Spread: (i64, i64)) -> Row {

	let Log = std::env::temp_dir().join(format!("fw-handover-probe-{}-{}.log", std::process::id(), Name.replace(|c: char| !c.is_ascii_alphanumeric(), "_")));
	let _ = std::fs::remove_file(&Log);
	unsafe {
		std::env::set_var("HANDOVER_PROBE_LOG", &Log);
		let Base = std::env::var("HANDOVER_PROBE_GROUP").unwrap();
		std::env::set_var("FOLDWICK_INSTANCE", format!("{Base}-{}", Name.replace(|c: char| !c.is_ascii_alphanumeric(), "")));
	}
	TAKER_HANDLED.lock().unwrap().clear();
	let mut Cmd = std::process::Command::new(Exe);
	Cmd.arg("first")
		.arg(if Proto == Proto::Old { "old" } else { "new" })
		.arg(Plan.close_at.map_or("-".into(), |V| V.to_string()))
		.arg(Plan.save_ms.to_string())
		.arg(Plan.teardown_ms.to_string())
		.arg(Plan.busy.map_or("-".into(), |B| format!("{},{}", B.0, B.1)))
		.arg(if Plan.windowless { "w" } else { "-" });
	{
		use std::os::windows::process::CommandExt;
		Cmd.creation_flags(0x0800_0000);
	}
	let mut Child = Cmd.spawn().expect("spawn the first instance");
	let Begun = Instant::now();
	let ReadyAt = loop {
		if let Some(L) = std::fs::read_to_string(&Log).ok().and_then(|T| T.lines().find(|L| L.contains(" READY ")).map(str::to_string)) {
			break L.split_whitespace().next().and_then(|V| V.parse::<u128>().ok()).unwrap_or_else(epoch_ms);
		}
		assert!(Begun.elapsed() < Duration::from_secs(10), "the first instance never got ready (it ended with {:?}; log {})", Child.try_wait(), Log.display());
		std::thread::sleep(Duration::from_millis(5));
	};
	let Base = Plan.close_at.unwrap_or(Plan.busy.map_or(0, |B| B.0)) as i64;
	let (ResultsTx, ResultsRx) = mpsc::channel::<(usize, bool, u128)>();
	let mut Threads = vec![];
	for I in 0..n {
		let Offset = Base + Spread.0 + (Spread.1 - Spread.0) * I as i64 / n.max(1) as i64;
		let At = ReadyAt as i64 + Offset.max(0);
		let Tx = ResultsTx.clone();
		Threads.push(std::thread::spawn(move || {
			let Now = epoch_ms() as i64;
			if At > Now {
				std::thread::sleep(Duration::from_millis((At - Now) as u64));
			}
			let T = Instant::now();
			let Msg = format!("c{I}");
			let Role = match Proto {
				Proto::Old => single_instance::acquire(&Msg),
				Proto::New => handover::acquire(&Msg),
			};
			let (BecameFirst, Ms) = (matches!(Role, Role::Primary(_)), T.elapsed().as_millis());
			if let Role::Primary(G) = Role {
				TAKER_HANDLED.lock().unwrap().push(Msg);
				TAKEN.lock().unwrap().push(G);
				serve_as_taker(Proto);
			}
			let _ = Tx.send((I, BecameFirst, Ms));
		}));
	}
	drop(ResultsTx);
	for T in Threads {
		let _ = T.join();
	}
	let Results: Vec<(usize, bool, u128)> = ResultsRx.try_iter().collect();
	let Waited = Instant::now();
	while Waited.elapsed() < Duration::from_secs(8) && Child.try_wait().ok().flatten().is_none() {
		let BusyEnd = Plan.busy.map_or(0, |B| B.0 + B.1);
		if Plan.close_at.is_none() && epoch_ms() as i64 > ReadyAt as i64 + BusyEnd as i64 + 600 {
			break;
		}
		std::thread::sleep(Duration::from_millis(20));
	}
	let _ = Child.kill();
	let _ = Child.wait();
	let Text = std::fs::read_to_string(&Log).unwrap_or_default();
	if std::env::var_os("HANDOVER_PROBE_SHOW").is_some_and(|V| Name.contains(V.to_string_lossy().as_ref())) {
		let T0 = ReadyAt;
		eprintln!("--- {Name}: the first instance's log (ms after ready)");
		for L in Text.lines() {
			let mut P = L.splitn(2, ' ');
			let At: u128 = P.next().and_then(|V| V.parse().ok()).unwrap_or(0);
			if !L.contains("HANDLED") {
				eprintln!("{:>6} {}", At as i128 - T0 as i128, P.next().unwrap_or(""));
			}
		}
		let mut T = Results.iter().map(|R| R.2).collect::<Vec<_>>();
		T.sort();
		eprintln!("durations of the second launches: {T:?}");
	}
	let mut Row = Row { scenario: Name.to_string(), shown: 0, flicker: 0, lost: 0, double: 0, took_ms: vec![] };
	let Taker = TAKER_HANDLED.lock().unwrap().clone();
	for (I, _, Ms) in &Results {
		let Id = format!("c{I}");
		let ByFirst = Text.lines().find_map(|L| {
			let mut P = L.split_whitespace();
			(P.nth(1) == Some("HANDLED") && P.next() == Some(Id.as_str())).then(|| L.ends_with("dying"))
		});
		let Outcome = match ByFirst {
			Some(_) if Taker.contains(&Id) => Outcome::Double,
			Some(true) => Outcome::Flicker,
			Some(false) => Outcome::Shown,
			None if Taker.contains(&Id) => Outcome::Shown,
			None => Outcome::Lost,
		};
		match Outcome {
			Outcome::Shown => Row.shown += 1,
			Outcome::Flicker => Row.flicker += 1,
			Outcome::Lost => Row.lost += 1,
			Outcome::Double => Row.double += 1,
		}
		Row.took_ms.push(*Ms);
	}
	TAKEN.lock().unwrap().clear();
	std::thread::sleep(Duration::from_millis(150));
	let _ = std::fs::remove_file(&Log);
	Row

}

fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	unsafe {
		if Args.first().map(String::as_str) != Some("first") {
			std::env::set_var("FOLDWICK_INSTANCE", format!("probe{}", std::process::id()));
		}
		if std::env::var_os("FOLDWICK_CONFIG_DIR").is_none() {
			std::env::set_var("FOLDWICK_CONFIG_DIR", std::env::temp_dir().join("fw-handover-probe-config"));
		}
	}
	if Args.first().map(String::as_str) == Some("first") {
		let Proto = if Args[1] == "old" { Proto::Old } else { Proto::New };
		let Num = |S: &str| S.parse::<u64>().ok();
		let Plan = Plan {
			close_at: Num(&Args[2]),
			save_ms: Num(&Args[3]).unwrap_or(0),
			teardown_ms: Num(&Args[4]).unwrap_or(0),
			busy: Args[5].split_once(',').and_then(|(A, B)| Some((A.parse().ok()?, B.parse().ok()?))),
			windowless: Args[6] == "w",
		};
		run_first(Proto, Plan);
		return;
	}
	let Proto = if Args.first().map(String::as_str) == Some("old") { Proto::Old } else { Proto::New };
	let n: usize = Args.get(1).and_then(|V| V.parse().ok()).unwrap_or(40);
	unsafe { std::env::set_var("HANDOVER_PROBE_GROUP", std::env::var("FOLDWICK_INSTANCE").unwrap()) };
	let Exe = std::env::current_exe().unwrap();
	println!("protocol: {}, {n} second launches per scenario", if Proto == Proto::Old { "old (0.6.5: write and leave)" } else { "new (acknowledged hand-over)" });
	let Scenarios: Vec<(&str, Plan, (i64, i64))> = vec![
		("idle, window open", Plan { close_at: None, save_ms: 0, teardown_ms: 0, busy: None, windowless: false }, (50, 450)),
		("no window (tray / helper)", Plan { close_at: None, save_ms: 0, teardown_ms: 0, busy: None, windowless: true }, (50, 450)),
		("busy 1.5 s (UI blocked)", Plan { close_at: None, save_ms: 0, teardown_ms: 0, busy: Some((200, 1500)), windowless: false }, (-100, 1000)),
		("busy 10 s (past the old 8 s limit)", Plan { close_at: None, save_ms: 0, teardown_ms: 0, busy: Some((200, 10_000)), windowless: false }, (-100, 1000)),
		("closing: quit 30+150 ms", Plan { close_at: Some(400), save_ms: 30, teardown_ms: 150, busy: None, windowless: false }, (-150, 450)),
		("closing: quit 400+300 ms", Plan { close_at: Some(400), save_ms: 400, teardown_ms: 300, busy: None, windowless: false }, (-150, 900)),
		("closing: index stop 2000+300 ms", Plan { close_at: Some(400), save_ms: 2000, teardown_ms: 300, busy: None, windowless: false }, (-150, 2500)),
	];
	let mut Rows = vec![];
	for (Name, Plan, Spread) in Scenarios {
		Rows.push(run_scenario(&Exe, Proto, Name, Plan, n, Spread));
	}
	println!();
	println!("{:<34} {:>6} {:>8} {:>6} {:>7}   second launch lasted (ms): median / max", "scenario", "SHOWN", "FLICKER", "LOST", "DOUBLE");
	for R in &Rows {
		let mut T = R.took_ms.clone();
		T.sort();
		println!("{:<34} {:>6} {:>8} {:>6} {:>7}   {} / {}", R.scenario, R.shown, R.flicker, R.lost, R.double, T.get(T.len() / 2).copied().unwrap_or(0), T.last().copied().unwrap_or(0));
	}

}
