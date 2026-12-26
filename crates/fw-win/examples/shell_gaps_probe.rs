use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use fw_win::engine_guard::{self, NoShellEngine, Op, Plan, with_no_shell};
use fw_win::fileops::{self, Tracker, Transfer};
use fw_win::shellhost::minimized::{MetricsApi, SystemMetrics};

fn main() {

	println!("shell window exists: {}", engine_guard::shell_present());
	println!("shell now: {:?}", fw_win::shellhost::appcmd::shell_now());

	let M = SystemMetrics.get();
	println!("minimized-windows metrics readable: {}; hide bit set (a shell, or something else, hides them): {:?}", M.is_some(), M.map(|M| M.hidden()));

	println!("-- what each operation does (shell present / no shell):");
	for Op in [Op::Rename, Op::PermanentDelete, Op::RecycleDelete, Op::Copy, Op::Move, Op::RestoreFromBin, Op::DeleteFromBin] {
		println!("   {Op:?}: {:?} / {:?}", engine_guard::plan(Op, true), engine_guard::plan(Op, false));
	}
	assert_eq!(engine_guard::plan(Op::RecycleDelete, false), Plan::Refuse);

	println!("-- the no-shell paths, run for real in a temp folder (the thread is told there is no shell window):");
	let Dir: PathBuf = std::env::temp_dir().join(format!("fw-shell-gaps-probe-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&Dir);
	std::fs::create_dir_all(Dir.join("dst")).unwrap();
	std::fs::write(Dir.join("a.txt"), b"a").unwrap();
	std::fs::create_dir_all(Dir.join("tree/sub")).unwrap();
	std::fs::write(Dir.join("tree/sub/f.txt"), b"f").unwrap();
	let Tracker = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
	with_no_shell(|| {
		let T = std::time::Instant::now();
		let R = fileops::rename(&Dir.join("a.txt"), "b.txt");
		println!("   rename a.txt -> b.txt: {R:?} in {:?}; b.txt exists: {}", T.elapsed(), Dir.join("b.txt").exists());

		let R = fileops::delete_tracked(&[Dir.join("b.txt")], false, Tracker.clone());
		let Refused = R.as_ref().err().and_then(|E| E.downcast_ref::<NoShellEngine>()).map(|N| N.op);
		println!("   delete to the Recycle Bin: refused = {Refused:?}; the file is still there: {}", Dir.join("b.txt").exists());
		if let Err(E) = &R {
			println!("   message: {E}");
		}

		let R = fileops::transfer_tracked(Transfer::Copy, &[Dir.join("b.txt")], &Dir.join("dst"), Tracker.clone());
		println!("   copy through the shell's engine: refused = {}", R.as_ref().err().and_then(|E| E.downcast_ref::<NoShellEngine>()).is_some());

		let T = std::time::Instant::now();
		let R = fileops::delete_tracked(&[Dir.join("tree"), Dir.join("b.txt")], true, Tracker.clone());
		println!("   permanent delete (our own): {R:?} in {:?}; tree gone: {}, b.txt gone: {}", T.elapsed(), !Dir.join("tree").exists(), !Dir.join("b.txt").exists());
	});
	let _ = std::fs::remove_dir_all(&Dir);

	println!("-- the activation manager asked for an id that is no app (nothing starts):");
	let T = std::time::Instant::now();
	let R = fw_win::activate::packaged("foldwick.probe.NoSuchPackage_0000000000000!App", "");
	println!("   {:?} in {:?}", R.map_err(|E| E.to_string()), T.elapsed());

}
