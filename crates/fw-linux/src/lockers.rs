use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const MAX_FILES: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locker {
	pub pid: u32,
	pub name: String,
}

pub fn who_holds(Paths: &[PathBuf]) -> anyhow::Result<Vec<Locker>> {

	let Dirs: Vec<PathBuf> = Paths.iter().filter(|P| P.is_dir()).cloned().collect();
	let mut Out = holding_files(Paths);
	for L in working_in(&Dirs) {
		if !Out.iter().any(|O| O.pid == L.pid) {
			Out.push(L);
		}
	}
	Out.sort_by(|A, B| A.name.to_lowercase().cmp(&B.name.to_lowercase()));
	Ok(Out)

}

pub fn who_holds_within(Paths: &[PathBuf], _limit: std::time::Duration) -> Vec<Locker> {
	who_holds(Paths).unwrap_or_default()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldFile {
	pub path: PathBuf,
	pub lockers: Vec<Locker>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Holdings {
	pub files: Vec<HeldFile>,
	pub folder_lockers: Vec<Locker>,
	pub partial: bool,
}

pub fn holdings(Paths: &[PathBuf]) -> anyhow::Result<Holdings> {

	let mut Out = Holdings::default();
	for P in Paths {
		let Lockers = who_holds(std::slice::from_ref(P))?;
		if Lockers.is_empty() {
			continue;
		}
		if P.is_dir() {
			for L in Lockers {
				if !Out.folder_lockers.iter().any(|X| X.pid == L.pid) {
					Out.folder_lockers.push(L);
				}
			}
		} else {
			Out.files.push(HeldFile { path: P.clone(), lockers: Lockers });
		}
	}
	Ok(Out)

}

pub fn holdings_within(Paths: &[PathBuf], _limit: std::time::Duration) -> Holdings {
	holdings(Paths).unwrap_or_default()
}

fn holding_files(Paths: &[PathBuf]) -> Vec<Locker> {

	let Wanted: HashSet<PathBuf> = files_of(Paths).iter().map(|F| real(F)).collect();
	if Wanted.is_empty() {
		return Vec::new();
	}
	let mut Out = Vec::new();
	for Pid in pids() {
		if holds_any(Pid, &Wanted) {
			if let Some(Name) = name_of(Pid) {
				Out.push(Locker { pid: Pid, name: Name });
			}
		}
	}
	Out

}

fn holds_any(Pid: u32, Wanted: &HashSet<PathBuf>) -> bool {

	let Ok(Fds) = std::fs::read_dir(format!("/proc/{Pid}/fd")) else { return false };
	Fds.flatten().any(|Fd| std::fs::read_link(Fd.path()).is_ok_and(|Target| Wanted.contains(&Target)))

}

fn files_of(Paths: &[PathBuf]) -> Vec<PathBuf> {

	let mut Out = Vec::new();
	for P in Paths {
		if P.is_dir() {
			walk(P, 0, &mut Out);
		} else {
			Out.push(P.clone());
		}
		if Out.len() >= MAX_FILES {
			Out.truncate(MAX_FILES);
			break;
		}
	}
	Out

}

fn walk(Dir: &Path, Depth: usize, Out: &mut Vec<PathBuf>) {

	let Ok(Rd) = std::fs::read_dir(Dir) else { return };
	let mut Sub = Vec::new();
	for E in Rd.flatten() {
		if Out.len() >= MAX_FILES {
			return;
		}
		let Ok(T) = E.file_type() else { continue };
		if T.is_dir() {
			if !T.is_symlink() {
				Sub.push(E.path());
			}
		} else {
			Out.push(E.path());
		}
	}
	if Depth < 4usize {
		for D in Sub {
			walk(&D, Depth + 1, Out);
		}
	}

}

pub fn working_in(Dirs: &[PathBuf]) -> Vec<Locker> {

	let mut Out = Vec::new();
	if Dirs.is_empty() {
		return Out;
	}
	let Dirs: Vec<PathBuf> = Dirs.iter().map(|D| real(D)).collect();
	for Pid in pids() {
		if Pid <= 1 {
			continue;
		}
		if let Some(Cwd) = working_folder(Pid) {
			if Dirs.iter().any(|D| Cwd.starts_with(D)) {
				if let Some(Name) = name_of(Pid) {
					Out.push(Locker { pid: Pid, name: Name });
				}
			}
		}
	}
	Out

}

fn working_folder(Pid: u32) -> Option<PathBuf> {

	let Cwd = std::fs::read_link(format!("/proc/{Pid}/cwd")).ok()?;
	Some(without_deleted(Cwd))

}

fn without_deleted(path: PathBuf) -> PathBuf {
	match path.to_str().and_then(|S| S.strip_suffix(" (deleted)")) {
		Some(Stripped) => PathBuf::from(Stripped),
		None => path,
	}
}

fn real(P: &Path) -> PathBuf {
	std::fs::canonicalize(P).unwrap_or_else(|_| P.to_path_buf())
}

fn pids() -> Vec<u32> {

	let Ok(Rd) = std::fs::read_dir("/proc") else { return Vec::new() };
	Rd.flatten().filter_map(|E| E.file_name().to_str()?.parse().ok()).collect()

}

fn name_of(Pid: u32) -> Option<String> {

	if let Ok(Exe) = std::fs::read_link(format!("/proc/{Pid}/exe")) {
		if let Some(Name) = without_deleted(Exe).file_name() {
			return Some(Name.to_string_lossy().into_owned());
		}
	}
	let Comm = std::fs::read_to_string(format!("/proc/{Pid}/comm")).ok()?;
	let Name = Comm.trim_end();
	(!Name.is_empty()).then(|| Name.to_string())

}

fn target_pid(Pid: u32) -> Option<libc::pid_t> {

	if Pid <= 1 || Pid == std::process::id() {
		return None;
	}
	let Raw = libc::pid_t::try_from(Pid).ok()?;
	(Raw > 1).then_some(Raw)

}

pub fn can_close(L: &Locker) -> bool {
	target_pid(L.pid).is_some()
}

pub fn ask_to_close(Pid: u32) -> usize {

	let Some(Raw) = target_pid(Pid) else { return 0; };
	if unsafe { libc::kill(Raw, libc::SIGTERM) } == 0 { 1 } else { 0 }

}

pub fn end(Pid: u32) -> anyhow::Result<()> {

	let Some(Raw) = target_pid(Pid) else {
		anyhow::bail!("refusing to terminate invalid or protected pid {Pid}");
	};
	if unsafe { libc::kill(Raw, libc::SIGKILL) } != 0 {
		let Failure = std::io::Error::last_os_error();
		if Failure.raw_os_error() != Some(libc::ESRCH) {
			return Err(Failure.into());
		}
	}
	Ok(())

}

pub fn running(Pid: u32) -> bool {

	let Some(Raw) = target_pid(Pid) else { return false; };
	if unsafe { libc::kill(Raw, 0) } == 0 {
		true
	} else {
		std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
	}

}

#[cfg(test)]
mod tests {
	use std::io::Write;

	#[test]
	fn a_file_held_open_names_the_program_that_holds_it() {

		let Dir = std::env::temp_dir().join(format!("fw-lockers-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join("held.txt");
		let mut F = std::fs::File::create(&path).unwrap();
		F.write_all(b"x").unwrap();
		let Held = super::who_holds(&[path.clone()]).unwrap();
		assert!(Held.iter().any(|l| l.pid == std::process::id()), "{Held:?}");
		drop(F);
		let Free = super::who_holds(&[path.clone()]).unwrap();
		assert!(!Free.iter().any(|l| l.pid == std::process::id()), "{Free:?}");
		let F2 = std::fs::File::open(&path).unwrap();
		let ByFolder = super::who_holds(&[Dir.clone()]).unwrap();
		assert!(ByFolder.iter().any(|l| l.pid == std::process::id()), "{ByFolder:?}");
		drop(F2);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_program_working_in_a_folder_is_named_for_it() {

		let Base = std::env::temp_dir().join(format!("fw-lockers-cwd-{}", std::process::id()));
		let Inner = Base.join("work").join("deeper");
		std::fs::create_dir_all(&Inner).unwrap();
		std::fs::create_dir_all(Base.join("worker")).unwrap();
		let mut Child = std::process::Command::new("sleep").arg("20").current_dir(&Inner).spawn().unwrap();
		let Pid = Child.id();
		let Held = |D: &std::path::Path| super::working_in(&[D.to_path_buf()]).iter().any(|L| L.pid == Pid);
		let Seen = (0..100).any(|_| {
			std::thread::sleep(std::time::Duration::from_millis(50));
			Held(&Inner)
		});
		let (Parent, Beside) = (Held(&Base.join("work")), Held(&Base.join("worker")));
		let _ = Child.kill();
		let _ = Child.wait();
		let _ = std::fs::remove_dir_all(&Base);
		assert!(Seen, "the child's own folder");
		assert!(Parent, "the folder around it");
		assert!(!Beside, "a folder whose name only starts the same");

	}
}
