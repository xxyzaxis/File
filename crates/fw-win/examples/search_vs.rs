use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fw_win::bench::{AppKind, measure_change, measure_launch, place_on_top, windows_of};

fn main() -> anyhow::Result<()> {

	let mut A = std::env::args().skip(1);
	let Exe = PathBuf::from(A.next().expect("foldwick.exe"));
	let Root = PathBuf::from(A.next().expect("folder"));
	let Query = A.next().expect("query");
	let Rounds: usize = A.next().map_or(3, |S| S.parse().unwrap());
	let Enc = |S: &str| S.replace('%', "%25").replace('&', "%26").replace('\\', "%5C").replace(':', "%3A");
	let Link = format!("search-ms:query={}&crumb=location:{}", Enc(&Query), Enc(&Root.to_string_lossy()));
	let Quiet = Duration::from_millis(1000);
	let Timeout = Duration::from_secs(180);

	let Cfg = std::env::temp_dir().join("fw-search-vs-cfg");
	let _ = std::fs::create_dir_all(&Cfg);
	std::fs::write(Cfg.join("settings.toml"), "restore_session = false\nrun_in_background = false\nauto_update = false\nstar_asked = true\nstarts = 1\ndirectlook_enabled = false\n")?;
	let Log = std::env::temp_dir().join("fw-search-vs.log");
	let Env = |C: &mut Command| {
		C.env("FOLDWICK_CONFIG_DIR", &Cfg).env("FOLDWICK_INSTANCE", "search-vs").env("FOLDWICK_INDEX", "1").env("FOLDWICK_INDEX_ROOTS", &Root).env("FOLDWICK_MUTE", "1").env("RUST_LOG", "info");
	};
	let mut C = Command::new(&Exe);
	C.arg(&Root).stderr(std::fs::File::create(&Log)?);
	Env(&mut C);
	let mut App = C.spawn()?;
	let T = Instant::now();
	let Hwnd = loop {
		if let Some((H, _)) = windows_of(App.id()).into_iter().next() {
			break H;
		}
		anyhow::ensure!(T.elapsed() < Duration::from_secs(20), "no foldwick window");
		std::thread::sleep(Duration::from_millis(100));
	};
	place_on_top(Hwnd);
	eprintln!("waiting for the index…");
	loop {
		let Text = std::fs::read_to_string(&Log).unwrap_or_default();
		if Text.lines().any(|L| L.contains("indexer:") && L.contains("walked")) {
			break;
		}
		anyhow::ensure!(T.elapsed() < Duration::from_secs(300), "the index didn't get ready");
		std::thread::sleep(Duration::from_millis(500));
	}
	std::thread::sleep(Duration::from_secs(2));
	eprintln!("index ready after {:.1} s", T.elapsed().as_secs_f32());

	let Explorer = fw_win::bench::detect().into_iter().find(|X| X.kind == AppKind::Explorer).unwrap();
	let Cancel = AtomicBool::new(false);
	let (mut Ours, mut Theirs) = (Vec::new(), Vec::new());
	for R in 0..=Rounds {
		let Send = || -> anyhow::Result<()> {
			let mut C = Command::new(&Exe);
			use std::os::windows::process::CommandExt;
			C.raw_arg(format!("\"{Link}\""));
			Env(&mut C);
			C.status()?;
			Ok(())
		};
		match measure_change(Hwnd, Send, Quiet, Timeout) {
			Ok((Ms, Ch)) => {
				eprintln!("round {R} foldwick: {Ms:.0} ms ({} picture changes)", Ch.len());
				if R > 0 {
					Ours.push(Ms);
				}
			}
			Err(E) => eprintln!("round {R} foldwick: {E:#}"),
		}
		std::thread::sleep(Duration::from_millis(800));
		match measure_launch(&Explorer, std::ffi::OsStr::new(&Link), &Query, Quiet, Timeout, &Cancel) {
			Ok(M) => {
				eprintln!("round {R} Explorer: {:.0} ms (window {:.0} ms){}", M.settled_ms, M.window_ms, if M.timed_out { " TIMED OUT" } else { "" });
				if R > 0 {
					Theirs.push(M.settled_ms);
				}
			}
			Err(E) => eprintln!("round {R} Explorer: {E:#}"),
		}
		std::thread::sleep(Duration::from_millis(800));
	}
	let _ = App.kill();
	let Med = |mut V: Vec<f64>| {
		V.sort_by(f64::total_cmp);
		V.get(V.len() / 2).copied().unwrap_or(f64::NAN)
	};
	let IndexLine = std::fs::read_to_string(&Log).unwrap_or_default().lines().filter(|L| L.contains("search: the index answered")).last().map(str::to_string);
	println!("foldwick: {:.0} ms   File Explorer: {:.0} ms   (medians of {Rounds})", Med(Ours), Med(Theirs));
	if let Some(L) = IndexLine {
		println!("{L}");
	}
	Ok(())

}
