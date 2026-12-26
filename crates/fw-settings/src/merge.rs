use std::path::Path;

use toml::{Table, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
	pub path: Vec<String>,
	pub value: Option<Value>,
}

pub fn changes(Baseline: &Table, Mine: &Table) -> Vec<Change> {

	let mut Out = Vec::new();
	diff(Baseline, Mine, &mut Vec::new(), &mut Out);
	Out

}

fn diff(Base: &Table, Mine: &Table, path: &mut Vec<String>, Out: &mut Vec<Change>) {

	for (K, V) in Mine {
		path.push(K.clone());
		match (Base.get(K), V) {
			(Some(Value::Table(B)), Value::Table(M)) => diff(B, M, path, Out),
			(Some(B), M) if B == M => {}
			_ => Out.push(Change { path: path.clone(), value: Some(V.clone()) }),
		}
		path.pop();
	}
	for K in Base.keys().filter(|K| !Mine.contains_key(*K)) {
		path.push(K.clone());
		Out.push(Change { path: path.clone(), value: None });
		path.pop();
	}

}

pub fn apply(mut File: Table, Changes: &[Change]) -> Table {

	for C in Changes {
		set(&mut File, &C.path, C.value.clone());
	}
	File

}

fn set(table: &mut Table, path: &[String], Value: Option<Value>) {

	let Some((First, Rest)) = path.split_first() else { return };
	if Rest.is_empty() {
		match Value {
			Some(V) => {
				table.insert(First.clone(), V);
			}
			None => {
				table.remove(First);
			}
		}
		return;
	}
	match table.get_mut(First) {
		Some(Value::Table(T)) => set(T, Rest, Value),
		_ => {
			if Value.is_none() {
				return;
			}
			let mut T = Table::new();
			set(&mut T, Rest, Value);
			table.insert(First.clone(), Value::Table(T));
		}
	}

}

#[derive(Debug)]
pub enum FileState {
	Missing,
	Table(Table),
	Broken,
	Unreadable,
}

#[derive(Debug, PartialEq)]
pub enum Plan {
	Nothing,
	Write(Table),
	ReplaceBroken(Table),
}

pub fn plan(Baseline: &Table, Mine: &Table, File: FileState) -> Plan {

	let Ch = changes(Baseline, Mine);
	if Ch.is_empty() {
		return Plan::Nothing;
	}
	match File {
		FileState::Missing => Plan::Write(Mine.clone()),
		FileState::Broken => Plan::ReplaceBroken(Mine.clone()),
		FileState::Unreadable => Plan::Nothing,
		FileState::Table(T) => {
			let Merged = apply(T.clone(), &Ch);
			if Merged == T { Plan::Nothing } else { Plan::Write(Merged) }
		}
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
	Nothing,
	Wrote,
	ReplacedBroken,
	Unreadable,
	Failed,
}

pub fn read_state(path: &Path) -> FileState {
	match fw_core::read_config(path) {
		Ok(Text) => match toml::from_str::<Table>(Text.trim_start_matches('\u{feff}')) {
			Ok(T) => FileState::Table(T),
			Err(E) => {
				log::warn!("settings: {E}");
				FileState::Broken
			}
		},
		Err(E) if E.kind() == std::io::ErrorKind::NotFound => FileState::Missing,
		Err(E) if E.kind() == std::io::ErrorKind::InvalidData => FileState::Broken,
		Err(E) => {
			log::warn!("settings: the file cannot be read now ({E}); nothing was saved");
			FileState::Unreadable
		}
	}
}

fn resolved_path(path: &Path) -> std::path::PathBuf {

	let mut At = path.to_path_buf();
	for _ in 0..40 {
		let Ok(Meta) = std::fs::symlink_metadata(&At) else { break };
		if !Meta.file_type().is_symlink() {
			break;
		}
		let Ok(Target) = std::fs::read_link(&At) else { break };
		At = if Target.is_absolute() {
			Target
		} else {
			At.parent().map(|Dir| Dir.join(&Target)).unwrap_or(Target)
		};
	}
	At

}

pub fn save_with(path: &Path, Baseline: &Table, Mine: &Table) -> Saved {

	if changes(Baseline, Mine).is_empty() {
		return Saved::Nothing;
	}
	let Resolved = resolved_path(path);
	let path = &Resolved;
	let _lock = FileLock::acquire(path);
	let State = read_state(path);
	let Unreadable = matches!(State, FileState::Unreadable);
	let (table, Replaced) = match plan(Baseline, Mine, State) {
		Plan::Nothing => return if Unreadable { Saved::Unreadable } else { Saved::Nothing },
		Plan::Write(T) => (T, false),
		Plan::ReplaceBroken(T) => (T, true),
	};
	let Text = match toml::to_string_pretty(&table) {
		Ok(T) => T,
		Err(E) => {
			log::warn!("settings save: {E}");
			return Saved::Failed;
		}
	};
	if Replaced {
		log::warn!("settings: the file cannot be understood; it is set aside and this process's settings are written");
		fw_core::backup_corrupt(path);
	}
	if let Some(Dir) = path.parent() {
		let _ = std::fs::create_dir_all(Dir);
	}
	static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	let Tmp = path.with_extension(format!("toml.{}.{}.tmp", std::process::id(), n));
	if std::fs::write(&Tmp, Text).is_ok() && std::fs::rename(&Tmp, path).is_ok() {
		if Replaced { Saved::ReplacedBroken } else { Saved::Wrote }
	} else {
		let _ = std::fs::remove_file(&Tmp);
		Saved::Failed
	}

}

pub type BaselineCell = parking_lot::Mutex<Option<Table>>;

pub fn follow(Cell: &BaselineCell, File: Table) {
	*Cell.lock() = Some(File);
}

pub fn save_tracked(Cell: &BaselineCell, path: &Path, Mine: Table, DefaultBase: impl FnOnce() -> Table) -> Saved {

	let Baseline = Cell.lock().clone().unwrap_or_else(DefaultBase);
	let Saved = save_with(path, &Baseline, &Mine);
	match Saved {
		Saved::Wrote | Saved::ReplacedBroken | Saved::Nothing => *Cell.lock() = Some(Mine),
		Saved::Unreadable | Saved::Failed => {}
	}
	Saved

}

#[cfg(windows)]
struct FileLock(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl FileLock {
	fn acquire(path: &Path) -> Option<FileLock> {

		use windows::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
		use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
		use windows::core::PCWSTR;
		let Key = path.to_string_lossy().to_lowercase();
		let mut H: u32 = 0x811c_9dc5;
		for B in Key.bytes() {
			H = (H ^ u32::from(B)).wrapping_mul(0x0100_0193);
		}
		let Name = fw_win::wide::wide(format!("Local\\foldwick-settings-{H:08x}"));
		let Handle = unsafe { CreateMutexW(None, false, PCWSTR(Name.as_ptr())) }.ok()?;
		let Got = unsafe { WaitForSingleObject(Handle, 3_000) };
		if Got == WAIT_OBJECT_0 || Got == WAIT_ABANDONED {
			Some(FileLock(Handle))
		} else {
			log::warn!("settings: the save lock could not be had in 3 s; saving without it");
			let _ = unsafe { CloseHandle(Handle) };
			None
		}

	}
}

#[cfg(windows)]
impl Drop for FileLock {
	fn drop(&mut self) {

		use windows::Win32::Foundation::CloseHandle;
		use windows::Win32::System::Threading::ReleaseMutex;
		unsafe {
			let _ = ReleaseMutex(self.0);
			let _ = CloseHandle(self.0);
		}

	}
}

#[cfg(not(windows))]
struct FileLock(std::fs::File);

#[cfg(not(windows))]
impl FileLock {
	fn acquire(path: &Path) -> Option<FileLock> {

		if let Some(Dir) = path.parent() {
			let _ = std::fs::create_dir_all(Dir);
		}
		let mut LockName = path.as_os_str().to_os_string();
		LockName.push(".lock");
		let File = std::fs::OpenOptions::new()
			.create(true)
			.read(true)
			.write(true)
			.open(LockName)
			.ok()?;
		let Deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
		loop {
			match File.try_lock() {
				Ok(()) => return Some(FileLock(File)),
				Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < Deadline => {
					std::thread::sleep(std::time::Duration::from_millis(10));
				}
				Err(std::fs::TryLockError::WouldBlock) => {
					log::warn!("settings: the save lock could not be had in 3 s; saving without it");
					return None;
				}
				Err(std::fs::TryLockError::Error(_)) => return None,
			}
		}

	}
}

#[cfg(not(windows))]
impl Drop for FileLock {
	fn drop(&mut self) {
		let _ = self.0.unlock();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn table(Text: &str) -> Table {
		toml::from_str(Text).unwrap()
	}

	fn written(P: Plan) -> Table {
		match P {
			Plan::Write(T) | Plan::ReplaceBroken(T) => T,
			Plan::Nothing => panic!("nothing was written"),
		}
	}

	#[test]
	fn two_writers_changing_different_keys_both_survive() {

		let Base = table("a = 1\nb = 1\nc = 1\n");
		let FileAfterA = table("a = 2\nb = 1\nc = 1\n");
		let BMine = table("a = 1\nb = 2\nc = 1\n");
		let Merged = written(plan(&Base, &BMine, FileState::Table(FileAfterA)));
		assert_eq!(Merged, table("a = 2\nb = 2\nc = 1\n"), "B did not undo A's change to `a`");

	}

	#[test]
	fn the_same_key_changed_by_both_the_last_to_save_wins() {

		let Base = table("a = 1\n");
		let FileAfterA = table("a = 2\n");
		let BMine = table("a = 3\n");
		assert_eq!(written(plan(&Base, &BMine, FileState::Table(FileAfterA))), table("a = 3\n"));

	}

	#[test]
	fn a_key_this_build_does_not_know_survives_its_save() {

		let Base = table("a = 1\n[columns]\nsize = true\n");
		let File = table("a = 1\nfuture_switch = true\n[columns]\nsize = true\nfuture_column = \"x\"\n[future_table]\nk = 1\n");
		let Mine = table("a = 2\n[columns]\nsize = false\n");
		let Merged = written(plan(&Base, &Mine, FileState::Table(File)));
		assert_eq!(Merged, table("a = 2\nfuture_switch = true\n[columns]\nsize = false\nfuture_column = \"x\"\n[future_table]\nk = 1\n"));

	}

	#[test]
	fn a_process_that_changed_nothing_never_writes_whatever_the_file_holds() {

		let Base = table("a = 1\nb = 1\n");
		let Mine = Base.clone();
		for File in [FileState::Table(table("a = 9\nb = 9\n")), FileState::Missing, FileState::Broken, FileState::Unreadable] {
			assert_eq!(plan(&Base, &Mine, File), Plan::Nothing);
		}

	}

	#[test]
	fn a_value_set_back_to_its_default_is_no_longer_written_and_leaves_the_rest_alone() {

		let Base = table("a = 1\npos = \"bottom\"\n");
		let Mine = table("a = 1\n");
		let File = table("a = 5\npos = \"bottom\"\nother = 2\n");
		assert_eq!(written(plan(&Base, &Mine, FileState::Table(File))), table("a = 5\nother = 2\n"));

	}

	#[test]
	fn nested_tables_merge_key_by_key() {

		let Base = table("[keys]\nx = \"1\"\n");
		let FileAfterA = table("[keys]\nx = \"1\"\ny = \"A\"\n");
		let BMine = table("[keys]\nx = \"1\"\nz = \"B\"\n");
		assert_eq!(written(plan(&Base, &BMine, FileState::Table(FileAfterA))), table("[keys]\nx = \"1\"\ny = \"A\"\nz = \"B\"\n"));
		let BMine = table("[keys]\nz = \"B\"\n");
		assert_eq!(written(plan(&table(""), &BMine, FileState::Table(table("a = 1\n")))), table("a = 1\n[keys]\nz = \"B\"\n"));
		assert_eq!(written(plan(&table(""), &BMine, FileState::Table(table("keys = 3\n")))), table("[keys]\nz = \"B\"\n"));

	}

	#[test]
	fn a_missing_file_gets_the_whole_of_this_processs_settings_and_a_broken_one_is_set_aside_first() {

		let Base = table("a = 1\n");
		let Mine = table("a = 2\nb = 3\n");
		assert_eq!(plan(&Base, &Mine, FileState::Missing), Plan::Write(Mine.clone()));
		assert_eq!(plan(&Base, &Mine, FileState::Broken), Plan::ReplaceBroken(Mine.clone()));
		assert_eq!(plan(&Base, &Mine, FileState::Unreadable), Plan::Nothing);

	}

	#[test]
	fn a_file_that_already_has_the_values_is_not_written_again() {

		let Base = table("a = 1\n");
		let Mine = table("a = 2\n");
		assert_eq!(plan(&Base, &Mine, FileState::Table(table("a = 2\n"))), Plan::Nothing);

	}

	#[test]
	fn the_real_settings_a_desktop_switch_from_one_writer_and_a_session_from_another() {

		use crate::Settings;
		let OldBase = Table::try_from(Settings::default()).unwrap();
		let mut File = OldBase.clone();
		File.insert("shell_desktop_cover".into(), Value::Boolean(true));
		File.insert("a_key_from_the_future".into(), Value::String("kept".into()));
		let Old = Settings { session_tabs: vec!["C:\\x".into()], session_active: 0, ..Default::default() };
		let Mine = Table::try_from(&Old).unwrap();
		let Merged = written(plan(&OldBase, &Mine, FileState::Table(File)));
		assert_eq!(Merged.get("shell_desktop_cover"), Some(&Value::Boolean(true)), "the other writer's switch is still on");
		assert_eq!(Merged.get("a_key_from_the_future"), Some(&Value::String("kept".into())));
		let Text = toml::to_string_pretty(&Merged).unwrap();
		let Back = Settings::parse_lenient_pub(&Text).unwrap();
		assert!(Back.shell_desktop_cover);
		assert_eq!(Back.session_tabs, vec!["C:\\x".to_string()]);

	}

	#[test]
	fn the_real_settings_write_nothing_when_nothing_changed() {

		use crate::Settings;
		let Base = Table::try_from(Settings::default()).unwrap();
		let Mine = Table::try_from(Settings::default()).unwrap();
		assert!(changes(&Base, &Mine).is_empty());

	}

	fn scratch(Name: &str) -> std::path::PathBuf {

		let D = std::env::temp_dir().join(format!("fw-merge-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D.join("settings.toml")

	}

	#[test]
	fn saving_to_a_file_keeps_the_other_writers_change_and_an_unchanged_process_writes_nothing() {

		let P = scratch("file");
		std::fs::write(&P, "a = 1\nb = 1\nfuture = true\n").unwrap();
		let Base = table("a = 1\nb = 1\n");
		std::fs::write(&P, "a = 7\nb = 1\nfuture = true\n").unwrap();
		assert_eq!(save_with(&P, &Base, &table("a = 1\nb = 2\n")), Saved::Wrote);
		assert_eq!(table(&std::fs::read_to_string(&P).unwrap()), table("a = 7\nb = 2\nfuture = true\n"));
		let Stamp = std::fs::metadata(&P).unwrap().modified().unwrap();
		assert_eq!(save_with(&P, &Base, &Base.clone()), Saved::Nothing);
		assert_eq!(std::fs::metadata(&P).unwrap().modified().unwrap(), Stamp);
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

	}

	#[test]
	fn a_broken_file_is_set_aside_and_the_processs_settings_are_written() {

		let P = scratch("broken");
		std::fs::write(&P, "this is = = not toml [").unwrap();
		let Base = table("a = 1\n");
		assert_eq!(save_with(&P, &Base, &table("a = 2\n")), Saved::ReplacedBroken);
		assert_eq!(table(&std::fs::read_to_string(&P).unwrap()), table("a = 2\n"));
		let Kept = std::fs::read_dir(P.parent().unwrap()).unwrap().filter_map(Result::ok).filter(|E| E.file_name().to_string_lossy().contains(".bozuk-")).count();
		assert_eq!(Kept, 1, "the broken file is kept for repair");
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

	}

	#[test]
	fn saving_through_a_symlink_writes_the_target_and_keeps_the_link() {

		let P = scratch("symlink");
		let Dir = P.parent().unwrap().to_path_buf();
		let Dotfiles = Dir.join("dotfiles");
		std::fs::create_dir_all(&Dotfiles).unwrap();
		let Target = Dotfiles.join("settings.toml");
		std::fs::write(&Target, "a = 1\nb = 1\n").unwrap();
		#[cfg(unix)]
		std::os::unix::fs::symlink(&Target, &P).unwrap();
		#[cfg(windows)]
		if std::os::windows::fs::symlink_file(&Target, &P).is_err() {
			let _ = std::fs::remove_dir_all(&Dir);
			return;
		}
		let Base = table("a = 1\nb = 1\n");
		assert_eq!(save_with(&P, &Base, &table("a = 1\nb = 2\n")), Saved::Wrote);
		assert!(std::fs::symlink_metadata(&P).unwrap().file_type().is_symlink(), "the link is still a link");
		assert_eq!(table(&std::fs::read_to_string(&Target).unwrap()), table("a = 1\nb = 2\n"), "the file the link points at took the save");

		let Dangling = Dir.join("dangling.toml");
		let Named = Dotfiles.join("named.toml");
		#[cfg(unix)]
		std::os::unix::fs::symlink(&Named, &Dangling).unwrap();
		#[cfg(windows)]
		std::os::windows::fs::symlink_file(&Named, &Dangling).unwrap();
		assert_eq!(save_with(&Dangling, &Base, &table("a = 3\nb = 1\n")), Saved::Wrote);
		assert!(std::fs::symlink_metadata(&Dangling).unwrap().file_type().is_symlink(), "the dangling link is still a link");
		assert_eq!(table(&std::fs::read_to_string(&Named).unwrap()), table("a = 3\nb = 1\n"), "the named file was created with the save");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_follower_that_took_the_reload_as_its_baseline_does_not_write_the_reloaded_values_back() {

		let P = scratch("follow");
		let Cell: BaselineCell = parking_lot::Mutex::new(Some(table("a = 0
size = 5
")));
		follow(&Cell, table("a = 1
size = 5
"));
		std::fs::write(&P, "a = 2
size = 5
").unwrap();
		let Mine = table("a = 1
size = 9
");
		assert_eq!(save_tracked(&Cell, &P, Mine, || table("")), Saved::Wrote);
		assert_eq!(table(&std::fs::read_to_string(&P).unwrap()), table("a = 2
size = 9
"), "the file's newer `a` survived the dock's slider");
		assert_eq!(save_tracked(&Cell, &P, table("a = 1
size = 9
"), || table("")), Saved::Nothing);

		let Stale: BaselineCell = parking_lot::Mutex::new(Some(table("a = 0
size = 5
")));
		std::fs::write(&P, "a = 2
size = 5
").unwrap();
		assert_eq!(save_tracked(&Stale, &P, table("a = 1
size = 9
"), || table("")), Saved::Wrote);
		assert_eq!(table(&std::fs::read_to_string(&P).unwrap()), table("a = 1
size = 9
"), "this is the loss `follow` prevents");
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

	}

	#[test]
	fn a_save_that_did_not_happen_keeps_the_baseline_so_the_next_one_carries_the_change() {

		let P = scratch("keep");
		let Cell: BaselineCell = parking_lot::Mutex::new(Some(table("a = 0
")));
		std::fs::create_dir_all(&P).unwrap();
		let First = save_tracked(&Cell, &P, table("a = 1
"), || table(""));
		assert!(matches!(First, Saved::Failed | Saved::Unreadable), "{First:?}");
		assert_eq!(Cell.lock().clone(), Some(table("a = 0
")), "the change is still this process's to save");
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

	}

	#[test]
	fn many_writers_at_once_each_changing_its_own_key_lose_nothing() {

		let P = scratch("threads");
		std::fs::write(&P, (0..8).map(|I| format!("k{I} = 0\n")).collect::<String>()).unwrap();
		let Handles: Vec<_> = (0..8)
			.map(|I| {
				let P = P.clone();
				std::thread::spawn(move || {
					let mut Base = table(&(0..8).map(|J| format!("k{J} = 0\n")).collect::<String>());
					for Round in 1..=25 {
						let mut Mine = Base.clone();
						Mine.insert(format!("k{I}"), Value::Integer(Round));
						assert!(matches!(save_with(&P, &Base, &Mine), Saved::Wrote));
						Base = Mine;
					}
				})
			})
			.collect();
		for H in Handles {
			H.join().unwrap();
		}
		let End = table(&std::fs::read_to_string(&P).unwrap());
		for I in 0..8 {
			assert_eq!(End.get(&format!("k{I}")), Some(&Value::Integer(25)), "writer {I}'s last value");
		}
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

	}
}
