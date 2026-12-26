use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::fileops::Tracker;

fn is_reparse(M: &std::fs::Metadata) -> bool {

	use std::os::windows::fs::MetadataExt;
	M.file_attributes() & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT.0 != 0

}

fn dir_attr(M: &std::fs::Metadata) -> bool {

	use std::os::windows::fs::MetadataExt;
	M.file_attributes() & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY.0 != 0

}

fn remove_file(P: &Path) -> std::io::Result<()> {
	match std::fs::remove_file(P) {
		Err(E) if E.kind() == std::io::ErrorKind::PermissionDenied => {
			let mut Perm = std::fs::symlink_metadata(P)?.permissions();
			if !Perm.readonly() {
				return Err(E);
			}
			#[allow(clippy::permissions_set_readonly_false)]
			Perm.set_readonly(false);
			std::fs::set_permissions(P, Perm)?;
			std::fs::remove_file(P)
		}
		R => R,
	}
}

fn remove_link_or_dir(P: &Path) -> std::io::Result<()> {
	std::fs::remove_dir(P).or_else(|E| {
		let mut Perm = std::fs::symlink_metadata(P)?.permissions();
		if !Perm.readonly() {
			return Err(E);
		}
		#[allow(clippy::permissions_set_readonly_false)]
		Perm.set_readonly(false);
		std::fs::set_permissions(P, Perm)?;
		std::fs::remove_dir(P)
	})
}

fn walk(Root: &Path, Files: &mut Vec<PathBuf>, Links: &mut Vec<PathBuf>, Dirs: &mut Vec<PathBuf>) -> std::io::Result<()> {

	let mut Stack = vec![Root.to_path_buf()];
	while let Some(D) = Stack.pop() {
		for E in std::fs::read_dir(&D)? {
			let E = E?;
			let M = E.metadata()?;
			let P = E.path();
			if is_reparse(&M) {
				if dir_attr(&M) { Links.push(P) } else { Files.push(P) }
			} else if M.is_dir() {
				Stack.push(P);
			} else {
				Files.push(P);
			}
		}
		Dirs.push(D);
	}
	Ok(())

}

pub fn delete_permanent(Paths: &[PathBuf], Tracker: Arc<Tracker>, Threads: usize) -> anyhow::Result<bool> {
	delete_inner(Paths, Tracker, Threads, true)
}

pub fn delete_without_shell(Paths: &[PathBuf], Tracker: Arc<Tracker>, Threads: usize) -> anyhow::Result<bool> {
	delete_inner(Paths, Tracker, Threads, false)
}

pub fn remove_verified(Files: &[PathBuf], Dirs: &[PathBuf]) -> bool {

	let Next = AtomicUsize::new(0);
	let Failed = AtomicUsize::new(0);
	let Threads = threads_for(Dirs.first().map(std::slice::from_ref).unwrap_or(Files)).min(Files.len().max(1));
	std::thread::scope(|S| {
		for _ in 0..Threads {
			S.spawn(|| {
				while let Some(F) = Files.get(Next.fetch_add(1, Ordering::Relaxed)) {
					if let Err(E) = remove_file(F) {
						log::info!("move: source {} kept ({E})", F.display());
						Failed.fetch_add(1, Ordering::Relaxed);
					}
				}
			});
		}
	});
	for D in Dirs.iter().rev() {
		if remove_link_or_dir(D).is_err() {
			Failed.fetch_add(1, Ordering::Relaxed);
		}
	}
	Failed.load(Ordering::Relaxed) == 0

}

fn delete_inner(Paths: &[PathBuf], Tracker: Arc<Tracker>, Threads: usize, ShellFallback: bool) -> anyhow::Result<bool> {

	let mut Files = Vec::new();
	let mut Links = Vec::new();
	let mut Dirs: Vec<PathBuf> = Vec::new();
	let mut ToShell = Vec::new();
	for P in Paths {
		let M = match std::fs::symlink_metadata(P) {
			Ok(M) => M,
			Err(E) if !ShellFallback && E.kind() == std::io::ErrorKind::NotFound => continue,
			Err(_) => {
				ToShell.push(P.clone());
				continue;
			}
		};
		if is_reparse(&M) {
			if dir_attr(&M) { Links.push(P.clone()) } else { Files.push(P.clone()) }
		} else if M.is_dir() {
			let (mut F, mut L, mut D) = (Vec::new(), Vec::new(), Vec::new());
			if walk(P, &mut F, &mut L, &mut D).is_err() {
				ToShell.push(P.clone());
				continue;
			}
			Files.extend(F);
			Links.extend(L);
			Dirs.extend(D);
		} else {
			Files.push(P.clone());
		}
	}
	let Total = (Files.len() + Links.len() + Dirs.len()).max(1);
	let Done = AtomicUsize::new(0);
	let Next = AtomicUsize::new(0);
	let Report = |Name: Option<String>| {
		let D = Done.load(Ordering::Relaxed).min(Total);
		(Tracker.on_progress)(1000, (D * 1000 / Total) as u32, Name);
	};
	std::thread::scope(|S| {
		for _ in 0..Threads.clamp(1, Files.len().max(1)) {
			S.spawn(|| {
				while !Tracker.stopped() {
					let I = Next.fetch_add(1, Ordering::Relaxed);
					let Some(F) = Files.get(I) else { return };
					if let Err(E) = remove_file(F) {
						log::info!("fastdelete: {} ({E})", F.display());
					}
					let N = Done.fetch_add(1, Ordering::Relaxed);
					if N % 128 == 0 {
						Report(F.file_name().map(|N| N.to_string_lossy().into_owned()));
					}
				}
			});
		}
	});
	if Tracker.cancel.load(Ordering::Relaxed) {
		return Ok(false);
	}
	for L in &Links {
		if Tracker.stopped() {
			return Ok(false);
		}
		if let Err(E) = remove_link_or_dir(L) {
			log::info!("fastdelete: link {} ({E})", L.display());
		}
		Done.fetch_add(1, Ordering::Relaxed);
	}
	for D in Dirs.iter().rev() {
		if Tracker.stopped() {
			return Ok(false);
		}
		if let Err(E) = remove_link_or_dir(D) {
			log::info!("fastdelete: dir {} ({E})", D.display());
		}
		Done.fetch_add(1, Ordering::Relaxed);
	}
	Report(None);
	let Left: Vec<PathBuf> = Paths.iter().filter(|P| std::fs::symlink_metadata(P).is_ok() && !ToShell.contains(P)).cloned().collect();
	ToShell.extend(Left);
	let mut IsOk = true;
	if !ShellFallback {
		return Ok(ToShell.is_empty());
	}
	#[cfg(test)]
	if !ToShell.is_empty() {
		panic!("would hand to the shell: {ToShell:?}");
	}
	if !ToShell.is_empty() {
		IsOk = crate::fileops::delete_tracked(&ToShell, true, Tracker)?;
	}
	let mut Parents: Vec<&Path> = Paths.iter().filter_map(|P| P.parent()).collect();
	Parents.dedup();
	for P in Parents {
		crate::shell::notify_updated(P);
	}
	Ok(IsOk)

}

pub fn threads_for(Paths: &[PathBuf]) -> usize {

	let Cores = std::thread::available_parallelism().map_or(4, |N| N.get());
	match Paths.first().and_then(|P| crate::drives::seek_penalty(P)) {
		Some(true) => 2,
		Some(false) => Cores.clamp(2, 16),
		None => Cores.clamp(2, 8),
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::atomic::AtomicBool;

	fn tracker() -> Arc<Tracker> {
		Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))))
	}

	#[test]
	fn deletes_tree_but_not_link_targets() {

		let Base = std::env::temp_dir().join(format!("fw-fastdel-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let Victim = Base.join("silinecek");
		let Keep = Base.join("korunacak");
		std::fs::create_dir_all(Victim.join("a/b/c")).unwrap();
		std::fs::create_dir_all(&Keep).unwrap();
		std::fs::write(Keep.join("önemli.txt"), b"dokunma").unwrap();
		for I in 0..500 {
			std::fs::write(Victim.join(format!("a/b/c/f{I}.txt")), b"x").unwrap();
		}
		let Ro = Victim.join("a/salt-okunur.txt");
		std::fs::write(&Ro, b"ro").unwrap();
		let mut Perm = std::fs::metadata(&Ro).unwrap().permissions();
		Perm.set_readonly(true);
		std::fs::set_permissions(&Ro, Perm).unwrap();
		let J = Victim.join("bağlantı");
		let St = std::process::Command::new("cmd")
			.args(["/c", "mklink", "/J"])
			.arg(&J)
			.arg(&Keep)
			.output()
			.unwrap();
		assert!(St.status.success(), "{}", String::from_utf8_lossy(&St.stderr));
		let Lone = Base.join("tek.txt");
		std::fs::write(&Lone, b"1").unwrap();
		assert!(delete_permanent(&[Victim.clone(), Lone.clone()], tracker(), 8).unwrap());
		assert!(!Victim.exists() && !Lone.exists());
		assert_eq!(std::fs::read(Keep.join("önemli.txt")).unwrap(), b"dokunma");
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_paused_delete_waits_until_it_is_resumed_or_cancelled() {

		let Base = std::env::temp_dir().join(format!("fw-fastdel-pause-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let Folders = Base.join("folders");
		std::fs::create_dir_all(Folders.join("a/b")).unwrap();
		let T = tracker();
		T.paused.store(true, Ordering::Relaxed);
		let (T2, P) = (T.clone(), Folders.clone());
		let Work = std::thread::spawn(move || delete_permanent(&[P], T2, 2));
		std::thread::sleep(std::time::Duration::from_millis(400));
		assert!(Folders.join("a/b").exists(), "nothing is deleted while paused");
		assert!(!Work.is_finished());
		T.paused.store(false, Ordering::Relaxed);
		assert!(Work.join().unwrap().unwrap());
		assert!(!Folders.exists());

		let Files = Base.join("files");
		std::fs::create_dir_all(&Files).unwrap();
		for I in 0..200 {
			std::fs::write(Files.join(format!("f{I}.txt")), b"x").unwrap();
		}
		let Paused = Arc::new(AtomicBool::new(false));
		let Pause = Paused.clone();
		let mut T = Tracker::new(Box::new(move |_, _, _| Pause.store(true, Ordering::Relaxed)), Arc::new(AtomicBool::new(false)));
		T.paused = Paused;
		let T = Arc::new(T);
		let (T2, P) = (T.clone(), Files.clone());
		let Work = std::thread::spawn(move || delete_permanent(&[P], T2, 1));
		while !T.paused.load(Ordering::Relaxed) && !Work.is_finished() {
			std::thread::sleep(std::time::Duration::from_millis(5));
		}
		std::thread::sleep(std::time::Duration::from_millis(300));
		assert_eq!(std::fs::read_dir(&Files).unwrap().count(), 199);
		T.cancel.store(true, Ordering::Relaxed);
		assert!(!Work.join().unwrap().unwrap(), "cancel ends the wait");
		assert_eq!(std::fs::read_dir(&Files).unwrap().count(), 199);
		let _ = std::fs::remove_dir_all(&Base);

	}
}
