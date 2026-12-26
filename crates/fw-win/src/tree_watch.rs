use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

pub struct TreeWatch {
	_w: RecommendedWatcher,
}

#[derive(Debug, Default, Clone)]
pub struct TreeChanges {
	pub paths: Vec<PathBuf>,
	pub rescan: bool,
}

pub fn watch_tree(Dir: &Path, Debounce: Duration, OnChange: impl Fn(TreeChanges) + Send + Sync + 'static) -> anyhow::Result<TreeWatch> {

	enum Ev {
		Paths(Vec<PathBuf>),
		Rescan,
	}
	let (Tx, Rx) = crossbeam_channel::unbounded::<Ev>();
	let mut W = notify::recommended_watcher(move |Res: notify::Result<notify::Event>| match Res {
		Ok(Ev) => {
			if !matches!(Ev.kind, notify::EventKind::Access(_)) {
				let _ = Tx.send(if Ev.need_rescan() || Ev.paths.is_empty() { Ev::Rescan } else { Ev::Paths(Ev.paths) });
			}
		}
		Err(_) => {
			let _ = Tx.send(Ev::Rescan);
		}
	})?;
	W.watch(Dir, RecursiveMode::Recursive)?;
	let OnChange = Arc::new(OnChange);
	let MaxWait = Debounce * 5;
	std::thread::Builder::new().name("fw-tree-watch".into()).spawn(move || {
		while let Ok(First) = Rx.recv() {
			let mut Ch = TreeChanges::default();
			let mut Seen = std::collections::HashSet::new();
			let Take = |Ev: Ev, Ch: &mut TreeChanges, Seen: &mut std::collections::HashSet<PathBuf>| match Ev {
				Ev::Rescan => Ch.rescan = true,
				Ev::Paths(Ps) => {
					for P in Ps {
						if !Ch.rescan && Seen.insert(P.clone()) {
							Ch.paths.push(P);
							if Ch.paths.len() > 2048usize {
								Ch.rescan = true;
							}
						}
					}
				}
			};
			Take(First, &mut Ch, &mut Seen);
			let Burst = std::time::Instant::now();
			loop {
				let Left = MaxWait.saturating_sub(Burst.elapsed());
				if Left.is_zero() {
					break;
				}
				match Rx.recv_timeout(Debounce.min(Left)) {
					Ok(Ev) => Take(Ev, &mut Ch, &mut Seen),
					Err(crossbeam_channel::RecvTimeoutError::Timeout) => break,
					Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
				}
			}
			if Ch.rescan {
				Ch.paths.clear();
			}
			OnChange(Ch);
		}
	})?;
	Ok(TreeWatch { _w: W })

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::Instant;

	#[test]
	fn reports_files_in_subfolders() {

		let Dir = std::env::temp_dir().join(format!("fw-treewatch-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("alt").join("derin")).unwrap();
		let Got = Arc::new(std::sync::Mutex::new(Vec::<TreeChanges>::new()));
		let G2 = Got.clone();
		let W = watch_tree(&Dir, Duration::from_millis(100), move |C| G2.lock().unwrap().push(C)).unwrap();
		std::thread::sleep(Duration::from_millis(100));
		std::fs::write(Dir.join("alt").join("derin").join("yeni şarkı.txt"), b"x").unwrap();
		let Start = Instant::now();
		let mut Found = false;
		while Start.elapsed() < Duration::from_secs(4) && !Found {
			for C in Got.lock().unwrap().iter() {
				Found |= C.rescan || C.paths.iter().any(|P| P.file_name().is_some_and(|N| N == "yeni şarkı.txt"));
			}
			std::thread::sleep(Duration::from_millis(50));
		}
		drop(W);
		let _ = std::fs::remove_dir_all(&Dir);
		assert!(Found, "{:?}", Got.lock().unwrap());

	}
}
