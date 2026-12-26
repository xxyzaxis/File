fn main() {

	let Start = std::time::Instant::now();
	let Tasks = fw_win::tasklist::tasks();
	let Took = Start.elapsed();
	let N = Tasks.len();
	for (Key, Windows) in fw_win::tasklist::grouped(Tasks) {
		println!("{Key}");
		for W in Windows {
			println!("    {}{}  [id {:?}, relaunch {:?}]", if W.minimized { "(küçük) " } else { "" }, W.title, W.app_id, W.relaunch);
		}
	}
	println!("\n{N} pencere, {Took:?}");

}
