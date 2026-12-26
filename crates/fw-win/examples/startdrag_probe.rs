use std::time::Instant;

use fw_win::dock::model::{Launch, looks_packaged};
use fw_win::dock::startdrag;

fn main() {

	let T = Instant::now();
	let Apps = fw_win::apps::list().unwrap_or_default();
	println!("apps listed: {} ({} ms)", Apps.len(), T.elapsed().as_millis());

	let Packaged = Apps.iter().filter(|A| looks_packaged(&A.id)).count();
	let T = Instant::now();
	let WithShortcut: Vec<_> = Apps.iter().filter(|A| startdrag::shortcut_of(A).is_some()).collect();
	println!("packaged (no shortcut file): {Packaged}");
	println!("classic with a Start-menu shortcut found by name: {} of {} ({} ms for all lookups, the folders walked once)", WithShortcut.len(), Apps.len() - Packaged, T.elapsed().as_millis());
	println!("classic without one (dock only): {}", Apps.len() - Packaged - WithShortcut.len());

	let (mut PkgOk, mut PkgN, mut LnkOk, mut LnkN, mut LinkLaunch, mut ExeLaunch) = (0, 0, 0, 0, 0, 0);
	let T = Instant::now();
	for A in Apps.iter().filter(|A| looks_packaged(&A.id)).take(20) {
		PkgN += 1;
		if startdrag::dock_pin_of(A, None).is_some_and(|P| matches!(P.launch, Launch::Packaged(_))) {
			PkgOk += 1;
		}
	}
	for A in WithShortcut.iter().take(20) {
		LnkN += 1;
		let Link = startdrag::shortcut_of(A);
		if let Some(P) = startdrag::dock_pin_of(A, Link.as_deref()) {
			LnkOk += 1;
			match P.launch {
				Launch::Link(_) => LinkLaunch += 1,
				Launch::Exe { .. } => ExeLaunch += 1,
				Launch::Packaged(_) => {}
			}
		}
	}
	println!("dock pins made: packaged {PkgOk} of {PkgN} sampled; classic with shortcut {LnkOk} of {LnkN} sampled ({LinkLaunch} start the shortcut, {ExeLaunch} the program) in {} ms", T.elapsed().as_millis());

	if let Some(First) = WithShortcut.first().and_then(|A| startdrag::shortcut_of(A)) {
		let Root = std::env::temp_dir().join(format!("fw-startdrag-probe-{}", std::process::id()));
		let T = Instant::now();
		match startdrag::drag_copy(&First, &Root) {
			Ok(Copy) => {
				let Same = std::fs::read(&Copy).ok() == std::fs::read(&First).ok();
				println!("drag copy made in {} us, same bytes as the original: {Same}, original still there: {}", T.elapsed().as_micros(), First.exists());
			}
			Err(E) => println!("drag copy failed: {E}"),
		}
		println!("swept: {}", startdrag::sweep(&Root, std::time::Duration::ZERO));
		let _ = std::fs::remove_dir_all(&Root);
	} else {
		println!("no shortcut found to copy");
	}

}
