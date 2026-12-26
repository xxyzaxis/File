use std::sync::mpsc;
use std::time::{Duration, Instant};

use fw_win::single_instance::{Role, acquire_app, instance_name, send_to, serve_app};

fn median(V: &mut [f64]) -> f64 {

	V.sort_by(|A, B| A.partial_cmp(B).unwrap());
	V[V.len() / 2]

}

fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let Some(Exe) = Args.first() else {
		eprintln!("usage: open_handover_probe <foldwick.exe> [runs]");
		std::process::exit(2);
	};
	if std::env::var_os("FOLDWICK_INSTANCE").is_none() || std::env::var_os("FOLDWICK_CONFIG_DIR").is_none() {
		eprintln!("refusing to run: FOLDWICK_INSTANCE and FOLDWICK_CONFIG_DIR must be set, so that the user's own foldwick is never reached");
		std::process::exit(2);
	}
	let Runs: usize = Args.get(1).and_then(|S| S.parse().ok()).unwrap_or(10);
	let App = instance_name();
	let _guard = match acquire_app(&App, "") {
		Role::Primary(G) => G,
		Role::Forwarded => {
			eprintln!("another copy of this test instance runs: stop it first");
			std::process::exit(1);
		}
	};
	let (Tx, Rx) = mpsc::channel::<(String, Instant)>();
	let Tx = std::sync::Mutex::new(Tx);
	serve_app(&App, move |M| {
		let _ = Tx.lock().unwrap().send((M, Instant::now()));
	});
	let Up = Instant::now();
	while !send_to(&App, "probe: hello") {
		assert!(Up.elapsed() < Duration::from_secs(3), "the pipe never came up");
		std::thread::sleep(Duration::from_millis(10));
	}
	let _ = Rx.recv_timeout(Duration::from_secs(3));

	let (mut PipeMs, mut ProcMsgMs, mut ProcExitMs) = (Vec::new(), Vec::new(), Vec::new());
	for I in 0..Runs {
		let T0 = Instant::now();
		assert!(send_to(&App, "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), "pipe write failed");
		let (_, At) = Rx.recv_timeout(Duration::from_secs(3)).expect("the line did not arrive");
		PipeMs.push(At.duration_since(T0).as_secs_f64() * 1000.0);

		let T0 = Instant::now();
		let mut Child = std::process::Command::new(Exe)
			.arg("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}")
			.stdin(std::process::Stdio::null())
			.stdout(std::process::Stdio::null())
			.stderr(std::process::Stdio::null())
			.spawn()
			.expect("could not start the program");
		let Got = Rx.recv_timeout(Duration::from_secs(30));
		let MsgAt = Got.as_ref().map(|(_, At)| At.duration_since(T0).as_secs_f64() * 1000.0).unwrap_or(f64::NAN);
		let Status = Child.wait().expect("wait");
		let ExitAt = T0.elapsed().as_secs_f64() * 1000.0;
		println!("run {I}: pipe {:.2} ms | process: line after {:.0} ms, ended after {:.0} ms ({Status})", PipeMs[I], MsgAt, ExitAt);
		ProcMsgMs.push(MsgAt);
		ProcExitMs.push(ExitAt);
	}
	println!(
		"median over {Runs}: pipe write to line arriving {:.2} ms; started copy: line arriving {:.0} ms, process ended {:.0} ms",
		median(&mut PipeMs),
		median(&mut ProcMsgMs),
		median(&mut ProcExitMs)
	);

}
