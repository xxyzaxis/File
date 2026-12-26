use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

pub struct DirWatch {
	_w: RecommendedWatcher,
}

#[derive(Debug, Default, Clone)]
pub struct Changes {
	pub names: Vec<String>,
	pub rescan: bool,
}

pub fn watch_dir(Dir: &Path, Debounce: Duration, OnChange: impl Fn() + Send + Sync + 'static) -> anyhow::Result<DirWatch> {
	watch_dir_mode(Dir, RecursiveMode::NonRecursive, Debounce, move |_| OnChange())
}

pub fn watch_dir_tree(Dir: &Path, Debounce: Duration, OnChange: impl Fn() + Send + Sync + 'static) -> anyhow::Result<DirWatch> {
	watch_dir_mode(Dir, RecursiveMode::Recursive, Debounce, move |_| OnChange())
}

pub fn watch_dir_changes(Dir: &Path, Debounce: Duration, OnChange: impl Fn(Changes) + Send + Sync + 'static) -> anyhow::Result<DirWatch> {
	watch_dir_mode(Dir, RecursiveMode::NonRecursive, Debounce, OnChange)
}

fn watch_dir_mode(
	Dir: &Path,
	Mode: RecursiveMode,
	Debounce: Duration,
	OnChange: impl Fn(Changes) + Send + Sync + 'static,
) -> anyhow::Result<DirWatch> {

	enum Ev {
		Paths(Vec<std::path::PathBuf>),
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
	let Watched = Dir.to_string_lossy().trim_start_matches(r"\\?\").trim_end_matches('\\').to_lowercase();
	let NameOf = move |P: &Path| -> Option<String> {
		let Parent = P.parent()?.to_string_lossy().trim_start_matches(r"\\?\").trim_end_matches('\\').to_lowercase();
		if Parent != Watched {
			return None;
		}
		Some(P.file_name()?.to_str()?.to_string())
	};
	let Target = if Dir.as_os_str().len() >= 240 {
		use std::os::windows::ffi::OsStringExt;
		let mut Long = crate::wide::long_path(Dir);
		Long.pop();
		std::path::PathBuf::from(std::ffi::OsString::from_wide(&Long))
	} else {
		Dir.to_path_buf()
	};
	W.watch(&Target, Mode)?;
	let OnChange = Arc::new(OnChange);
	let MaxWait = Debounce * 5;
	std::thread::Builder::new().name("fw-watch".into()).spawn(move || {
		while let Ok(First) = Rx.recv() {
			let mut Ch = Changes::default();
			let mut Seen = std::collections::HashSet::new();
			let mut Take = |Ev: Ev, Ch: &mut Changes| match Ev {
				Ev::Rescan => Ch.rescan = true,
				Ev::Paths(Ps) => {
					for P in Ps {
						match NameOf(&P) {
							Some(N) if !Ch.rescan => {
								if Seen.insert(N.clone()) {
									Ch.names.push(N);
								}
								if Ch.names.len() > 256usize {
									Ch.rescan = true;
								}
							}
							Some(_) => {}
							None => Ch.rescan = true,
						}
					}
				}
			};
			Take(First, &mut Ch);
			let Burst = std::time::Instant::now();
			loop {
				let Left = MaxWait.saturating_sub(Burst.elapsed());
				if Left.is_zero() {
					break;
				}
				match Rx.recv_timeout(Debounce.min(Left)) {
					Ok(Ev) => Take(Ev, &mut Ch),
					Err(crossbeam_channel::RecvTimeoutError::Timeout) => break,
					Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
				}
			}
			if Ch.rescan {
				Ch.names.clear();
			}
			OnChange(Ch);
		}
	})?;
	Ok(DirWatch { _w: W })

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::atomic::{AtomicUsize, Ordering};
	use std::time::Instant;

	#[test]
	fn reports_the_changed_names() {

		let Dir = std::env::temp_dir().join(format!("fw-watch-names-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(Dir.join("eski.txt"), b"x").unwrap();
		std::fs::write(Dir.join("silinecek.txt"), b"x").unwrap();
		let Got = Arc::new(std::sync::Mutex::new(Vec::<Changes>::new()));
		let G2 = Got.clone();
		let _w = watch_dir_changes(&Dir, Duration::from_millis(100), move |C| G2.lock().unwrap().push(C)).unwrap();
		std::thread::sleep(Duration::from_millis(100));
		std::fs::write(Dir.join("yeni şarkı.txt"), b"x").unwrap();
		std::fs::rename(Dir.join("eski.txt"), Dir.join("Yeni Ad.txt")).unwrap();
		std::fs::remove_file(Dir.join("silinecek.txt")).unwrap();
		let Start = Instant::now();
		let mut Names = std::collections::BTreeSet::new();
		while Start.elapsed() < Duration::from_secs(3) {
			for C in Got.lock().unwrap().iter() {
				assert!(!C.rescan, "{C:?}");
				Names.extend(C.names.iter().cloned());
			}
			if Names.len() >= 4 {
				break;
			}
			std::thread::sleep(Duration::from_millis(50));
		}
		let Want: std::collections::BTreeSet<String> = ["yeni şarkı.txt", "eski.txt", "Yeni Ad.txt", "silinecek.txt"].iter().map(|S| S.to_string()).collect();
		assert_eq!(Names, Want);
		assert!(crate::stat_entry(&Dir, "Yeni Ad.txt").unwrap().is_some());
		assert!(crate::stat_entry(&Dir, "silinecek.txt").unwrap().is_none());
		assert_eq!(&*crate::stat_entry(&Dir, "yeni ad.txt").unwrap().unwrap().name, "Yeni Ad.txt");
		drop(_w);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_burst_without_pause_still_reports() {

		let Dir = std::env::temp_dir().join(format!("fw-watch-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Calls = Arc::new(AtomicUsize::new(0));
		let LastCall = Arc::new(std::sync::Mutex::new(None::<Instant>));
		let (C2, L2) = (Calls.clone(), LastCall.clone());
		let _w = watch_dir(&Dir, Duration::from_millis(150), move || {
			C2.fetch_add(1, Ordering::Relaxed);
			*L2.lock().unwrap() = Some(Instant::now());
		})
		.unwrap();
		let Start = Instant::now();
		let mut I = 0;
		let mut LastWrite = Start;
		while Start.elapsed() < Duration::from_secs(2) {
			std::fs::write(Dir.join(format!("f{}.txt", I % 50)), format!("{I}")).unwrap();
			LastWrite = Instant::now();
			I += 1;
			std::thread::sleep(Duration::from_millis(30));
		}
		let During = Calls.load(Ordering::Relaxed);
		assert!(During >= 2, "reported {During} times during a 2 s burst");
		std::thread::sleep(Duration::from_millis(400));
		let Last = LastCall.lock().unwrap().expect("reported");
		assert!(Last > LastWrite, "the burst's last change was not reported");
		drop(_w);
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
