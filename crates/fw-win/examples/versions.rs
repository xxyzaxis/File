use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use fw_win::bench::{App, AppKind, measure_open};

fn main() {

	let mut A = std::env::args().skip(1);
	let Folder = PathBuf::from(A.next().expect("folder"));
	let Runs: usize = A.next().expect("runs").parse().unwrap();
	let Cfg = std::env::temp_dir().join("fw-versions-cfg");
	let _ = std::fs::create_dir_all(&Cfg);
	let _ = std::fs::write(Cfg.join("settings.toml"), "restore_session = false\nrun_in_background = false\nauto_update = false\nstar_asked = true\nstarts = 1\n");
	let mut Apps: Vec<(String, App)> = A
		.map(|S| {
			let (Label, Exe) = S.split_once('=').expect("label=exe");
			let Env = vec![
				("FOLDWICK_MULTI_INSTANCE".into(), "1".into()),
				("FOLDWICK_CONFIG_DIR".into(), Cfg.to_string_lossy().into_owned()),
				("FOLDWICK_MUTE".into(), "1".into()),
				("FOLDWICK_NO_INDEX".into(), "1".into()),
			];
			(Label.to_string(), App { kind: AppKind::Foldwick, exe: PathBuf::from(Exe), env: Env })
		})
		.collect();
	let Explorer = fw_win::bench::detect().into_iter().find(|X| X.kind == AppKind::Explorer).unwrap();
	Apps.push(("File Explorer".into(), Explorer));
	let Cancel = AtomicBool::new(false);
	let mut Results: Vec<Vec<fw_win::bench::OpenResult>> = vec![Vec::new(); Apps.len()];
	for R in 0..=Runs {
		for (K, (Label, app)) in Apps.iter().enumerate() {
			match measure_open(app, &Folder, Duration::from_secs(45), &Cancel) {
				Ok(M) => {
					eprintln!("run {R} {Label}: {:.0} ms, cpu {:.0} ms, private {} MB", M.settled_ms, M.cpu_ms, M.private >> 20);
					if R > 0 {
						Results[K].push(M);
					}
				}
				Err(E) => eprintln!("run {R} {Label}: {E:#}"),
			}
			std::thread::sleep(Duration::from_millis(400));
		}
	}
	for ((Label, _), Rs) in Apps.iter().zip(&mut Results) {
		Rs.sort_by(|A, B| A.settled_ms.total_cmp(&B.settled_ms));
		if let Some(M) = Rs.get(Rs.len() / 2) {
			let mut Cpu: Vec<f64> = Rs.iter().map(|X| X.cpu_ms).collect();
			Cpu.sort_by(f64::total_cmp);
			let mut Mem: Vec<u64> = Rs.iter().map(|X| X.private).collect();
			Mem.sort();
			println!("{Label:>14}: open {:.0} ms (window {:.0}), cpu {:.0} ms, private {} MB", M.settled_ms, M.window_ms, Cpu[Cpu.len() / 2], Mem[Mem.len() / 2] >> 20);
		}
	}

}
