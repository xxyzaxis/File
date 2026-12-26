#[cfg(windows)]
use std::sync::atomic::AtomicBool;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {

	env_logger::init();
	let Quick = std::env::args().any(|A| A == "quick");
	let mut Me = fw_app::bench::foldwick_app();
	Me.exe = std::env::current_exe()?.parent().unwrap().parent().unwrap().join("foldwick.exe");
	let mut Apps = vec![Me];
	Apps.extend(fw_win::bench::detect());
	let Plan = fw_app::bench::Plan {
		apps: Apps,
		open: if Quick { vec![fw_app::bench::OpenTest::Files10k] } else { fw_app::bench::OpenTest::ALL.to_vec() },
		copy: !Quick,
		engines: !Quick,
	};
	let Cancel = AtomicBool::new(false);
	let R = fw_app::bench::run(&Plan, &|P| eprintln!("{P:?}"), &Cancel)?;
	for O in &R.open {
		for A in &O.apps {
			match (A.median(), &A.error) {
				(Some(M), _) => eprintln!(
					"{:?} {:>13}: {:>7.0} ms (window {:>5.0}) cpu {:>6.0} ms  ram {:>4} MB peak {:>4} MB private {:>4} MB{}{}",
					O.test,
					A.app.name(),
					M.settled_ms,
					M.window_ms,
					M.cpu_ms,
					M.ram >> 20,
					M.peak_ram >> 20,
					M.private >> 20,
					if M.shared { " (shared process)" } else { "" },
					if M.timed_out { " TIMED OUT" } else { "" }
				),
				(None, Some(E)) => eprintln!("{:?} {:>13}: error {E}", O.test, A.app.name()),
				_ => {}
			}
		}
	}
	eprintln!("{:#?}", R.engines);
	eprintln!("{:?}", R.machine);
	Ok(())

}

#[cfg(not(windows))]
fn main() {}
