use std::path::Path;
use std::time::{Duration, Instant};

use fw_win::indexer;

fn wait_for(What: &str, Root: &Path, Pattern: &str, Want: bool) {

	let T = Instant::now();
	loop {
		let Hits = indexer::search(Pattern, Root, false, 100).unwrap_or_default();
		if Hits.is_empty() != Want {
			println!("{What}: seen after {:.1} s", T.elapsed().as_secs_f32());
			return;
		}
		if T.elapsed() > Duration::from_secs(15) {
			println!("{What}: NOT seen after 15 s");
			return;
		}
		std::thread::sleep(Duration::from_millis(100));
	}

}

fn main() {

	let Base = std::env::temp_dir().join(format!("fw-follow-{}", std::process::id()));
	let Root = Base.join("root");
	std::fs::create_dir_all(Root.join("a/b")).unwrap();
	std::fs::write(Root.join("a/b/old.txt"), b"x").unwrap();
	indexer::start(vec![Root.clone()], Base.join("index"));
	let T = Instant::now();
	while !indexer::status().iter().all(|S| S.1 == indexer::State::Ready) {
		std::thread::sleep(Duration::from_millis(50));
	}
	println!("ready after {:.1} s", T.elapsed().as_secs_f32());
	std::thread::sleep(Duration::from_millis(1500));
	std::fs::write(Root.join("a/b/zebra note.txt"), b"x").unwrap();
	wait_for("new file deep inside", &Root, "zebra", true);
	std::fs::create_dir_all(Root.join("new/inner")).unwrap();
	std::fs::write(Root.join("new/inner/quokka.md"), b"x").unwrap();
	wait_for("new folder with a file", &Root, "quokka", true);
	std::fs::remove_file(Root.join("a/b/old.txt")).unwrap();
	wait_for("deleted file", &Root, "old.txt", false);
	std::fs::rename(Root.join("a"), Root.join("renamed")).unwrap();
	let T = Instant::now();
	loop {
		let Hits = indexer::search("zebra", &Root, false, 10).unwrap_or_default();
		if Hits.iter().any(|P| P.starts_with(Root.join("renamed"))) {
			println!("renamed folder: seen after {:.1} s", T.elapsed().as_secs_f32());
			break;
		}
		if T.elapsed() > Duration::from_secs(15) {
			println!("renamed folder: NOT seen after 15 s ({Hits:?})");
			break;
		}
		std::thread::sleep(Duration::from_millis(100));
	}
	indexer::stop();
	let _ = std::fs::remove_dir_all(&Base);

}
