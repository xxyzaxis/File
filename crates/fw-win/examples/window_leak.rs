use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use fw_win::bench::{post_close, process_memory, windows_of};

fn main() -> anyhow::Result<()> {

	let mut A = std::env::args().skip(1);
	let Exe = PathBuf::from(A.next().expect("foldwick.exe"));
	let Folder = PathBuf::from(A.next().expect("folder"));
	let Count: usize = A.next().map_or(12, |S| S.parse().unwrap());
	let Cfg = std::env::temp_dir().join("fw-window-leak-cfg");
	let _ = std::fs::remove_dir_all(&Cfg);
	std::fs::create_dir_all(&Cfg)?;
	std::fs::write(
		Cfg.join("settings.toml"),
		"restore_session = false\nrun_in_background = true\nauto_update = false\nstar_asked = true\nstarts = 5\nname_index = false\ndirectlook_enabled = false\n",
	)?;
	let Log = std::env::temp_dir().join("fw-window-leak.log");
	let Launch = |First: bool| -> anyhow::Result<std::process::Child> {
		let mut C = Command::new(&Exe);
		C.arg(&Folder).env("FOLDWICK_CONFIG_DIR", &Cfg).env("FOLDWICK_MUTE", "1");
		if First {
			C.env("RUST_LOG", "info").stderr(std::fs::File::create(&Log)?);
		}
		Ok(C.spawn()?)
	};
	let mut Primary = Launch(true)?;
	let Pid = Primary.id();
	let Mb = |B: u64| B as f64 / 1048576.0;
	for I in 0..=Count {
		if I > 0 {
			Launch(false)?.wait()?;
		}
		let T = Instant::now();
		let Hwnd = loop {
			if let Some((H, _)) = windows_of(Pid).into_iter().find(|(_, Title)| !Title.is_empty()) {
				break H;
			}
			anyhow::ensure!(T.elapsed() < Duration::from_secs(20), "no window {I}");
			std::thread::sleep(Duration::from_millis(50));
		};
		std::thread::sleep(Duration::from_millis(2500));
		post_close(Hwnd);
		let T = Instant::now();
		while windows_of(Pid).iter().any(|(H, _)| *H == Hwnd) {
			anyhow::ensure!(T.elapsed() < Duration::from_secs(10), "window {I} didn't close");
			std::thread::sleep(Duration::from_millis(50));
		}
		std::thread::sleep(Duration::from_millis(2000));
		let (Ws, Private, Handles) = process_memory(Pid).ok_or_else(|| anyhow::anyhow!("process gone"))?;
		println!("after close {I:2}: {:6.0} MB private, {:5.0} MB working set, {Handles:5} handles", Mb(Private), Mb(Ws));
	}
	std::thread::sleep(Duration::from_secs(10));
	if let Some((Ws, Private, Handles)) = process_memory(Pid) {
		println!("after idle:     {:6.0} MB private, {:5.0} MB working set, {Handles:5} handles", Mb(Private), Mb(Ws));
	}
	let _ = Primary.kill();
	Ok(())

}
