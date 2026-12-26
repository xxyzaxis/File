use std::path::{Path, PathBuf};
use std::time::Duration;

use fw_core::addrcmd::{self, CommandLine};

use crate::wide::wide;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
	pub exe: PathBuf,
	pub args: String,
}

pub fn is_program_file(P: &Path) -> bool {
	std::fs::symlink_metadata(P).map(|M| !M.is_dir()).unwrap_or(false)
}

pub fn search_dirs() -> Vec<PathBuf> {

	let mut Dirs: Vec<PathBuf> = Vec::new();
	let mut Add = |D: PathBuf| {
		if !D.as_os_str().is_empty() && !Dirs.iter().any(|X| same_path(X, &D)) {
			Dirs.push(D);
		}
	};
	if let Some(Root) = std::env::var_os("SystemRoot").map(PathBuf::from) {
		Add(Root.join("System32"));
		Add(Root);
	}
	if let Some(path) = std::env::var_os("PATH") {
		for D in std::env::split_paths(&path) {
			let S = D.to_string_lossy().trim_matches('"').to_string();
			Add(PathBuf::from(addrcmd::expand_vars(&S, &|N| std::env::var(N).ok())));
		}
	}
	if let Some(Local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
		Add(Local.join(r"Microsoft\WindowsApps"));
	}
	Dirs

}

fn same_path(a: &Path, B: &Path) -> bool {
	a.to_string_lossy().trim_end_matches(['\\', '/']).eq_ignore_ascii_case(B.to_string_lossy().trim_end_matches(['\\', '/']))
}

fn app_paths_lookup(ExeName: &str) -> Option<PathBuf> {

	let Key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{ExeName}");
	for Root in [windows_registry::CURRENT_USER, windows_registry::LOCAL_MACHINE] {
		let Ok(K) = Root.open(&Key) else { continue };
		let Ok(V) = K.get_string("") else { continue };
		let V = addrcmd::expand_vars(V.trim().trim_matches('"'), &|N| std::env::var(N).ok());
		if !V.is_empty() {
			return Some(PathBuf::from(V));
		}
	}
	None

}

pub fn find(Readings: &[CommandLine], WorkDir: &Path) -> Option<Found> {
	find_with(Readings, WorkDir, &search_dirs(), &app_paths_lookup, &is_program_file)
}

pub fn find_with(
	Readings: &[CommandLine],
	WorkDir: &Path,
	Dirs: &[PathBuf],
	AppPaths: &dyn Fn(&str) -> Option<PathBuf>,
	IsFile: &dyn Fn(&Path) -> bool,
) -> Option<Found> {

	for R in Readings {
		let Program = addrcmd::expand_vars(R.program.trim(), &|N| std::env::var(N).ok());
		if Program.is_empty() {
			continue;
		}
		let Hit = if addrcmd::has_dir_part(&Program) {
			let Base = if addrcmd::is_absolute(&Program) { PathBuf::from(&Program) } else { WorkDir.join(&Program) };
			let Base = Base.to_string_lossy().into_owned();
			addrcmd::candidate_names(&Base).into_iter().map(PathBuf::from).find(|P| IsFile(P))
		} else {
			let Names = addrcmd::candidate_names(&Program);
			Dirs.iter()
				.flat_map(|D| Names.iter().map(move |N| D.join(N)))
				.find(|P| IsFile(P))
				.or_else(|| AppPaths(&addrcmd::app_paths_name(&Program)).filter(|P| IsFile(P)))
		};
		if let Some(Exe) = Hit {
			return Some(Found { exe: Exe, args: R.args.clone() });
		}
	}
	None

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Started {
	Yes,
	Declined,
	Pending,
	Failed(String),
}

const START_WAIT: Duration = Duration::from_secs(15);

type ExecError = (u32, String);

pub fn start(Found: &Found, WorkDir: &Path) -> Started {

	let (Exe, Args, Dir) = (Found.exe.clone(), Found.args.clone(), WorkDir.to_path_buf());
	let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
	let Spawned = std::thread::Builder::new().name("fw-runcmd".into()).spawn(move || {
		let _ = Tx.send(exec(&Exe, &Args, &Dir));
	});
	if let Err(E) = Spawned {
		return Started::Failed(E.to_string());
	}
	wait_for_start(&Rx, START_WAIT)

}

pub fn wait_for_start(Rx: &std::sync::mpsc::Receiver<Result<(), ExecError>>, Limit: Duration) -> Started {

	use std::sync::mpsc::RecvTimeoutError;
	match Rx.recv_timeout(Limit) {
		Ok(Ok(())) => Started::Yes,
		Ok(Err((0x8007_04C7u32, _))) => Started::Declined,
		Ok(Err((_, Message))) => Started::Failed(Message),
		Err(RecvTimeoutError::Timeout) => {
			log::warn!("address command: the shell had not answered after {Limit:?}");
			Started::Pending
		}
		Err(RecvTimeoutError::Disconnected) => Started::Failed("the thread that starts programs ended without an answer".into()),
	}

}

fn exec(Exe: &Path, Args: &str, Dir: &Path) -> Result<(), ExecError> {

	use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
	use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
	use windows::core::PCWSTR;

	crate::shell::ensure_com();
	let File = wide(Exe);
	let Params = wide(Args);
	let Cwd = wide(Dir);
	let (MonMask, Monitor) = crate::shell::launch_monitor();
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: MonMask | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
		lpFile: PCWSTR(File.as_ptr()),
		lpParameters: if Args.is_empty() { PCWSTR::null() } else { PCWSTR(Params.as_ptr()) },
		lpDirectory: PCWSTR(Cwd.as_ptr()),
		nShow: SW_SHOWNORMAL.0,
		Anonymous: Monitor,
		..Default::default()
	};
	unsafe { ShellExecuteExW(&mut Info) }.map_err(|E| (E.code().0 as u32, E.message()))

}

#[cfg(test)]
mod tests {
	use super::*;

	fn cl(P: &str, a: &str) -> CommandLine {
		CommandLine { program: P.into(), args: a.into() }
	}

	struct Temp(PathBuf);
	impl Temp {
		fn new(Tag: &str) -> Self {

			let P = std::env::temp_dir().join(format!("fw-runcmd-{Tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&P);
			std::fs::create_dir_all(&P).unwrap();
			Temp(P)

		}
		fn file(&self, Rel: &str) -> PathBuf {

			let P = self.0.join(Rel);
			std::fs::create_dir_all(P.parent().unwrap()).unwrap();
			std::fs::write(&P, b"not a program").unwrap();
			P

		}
	}
	impl Drop for Temp {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	#[test]
	fn a_bare_name_is_searched_in_the_given_folders_in_order_and_gets_an_extension() {

		let T = Temp::new("bare");
		let (a, B) = (T.0.join("a"), T.0.join("b"));
		let InB = T.file(r"b\tool.exe");
		let Found = find_with(&[cl("tool", "/x y")], &T.0, &[a.clone(), B.clone()], &|_| None, &is_program_file);
		assert_eq!(Found, Some(Found { exe: InB.clone(), args: "/x y".into() }));
		let InA = T.file(r"a\tool.cmd");
		let Found = find_with(&[cl("tool", "")], &T.0, &[a, B], &|_| None, &is_program_file);
		assert_eq!(Found.map(|f| f.exe), Some(InA));
		std::fs::create_dir_all(T.0.join(r"c\dir.exe")).unwrap();
		assert_eq!(find_with(&[cl("dir", "")], &T.0, &[T.0.join("c")], &|_| None, &is_program_file), None);

	}

	#[test]
	fn the_open_folder_is_not_searched_for_a_bare_name() {

		let T = Temp::new("planted");
		T.file("cmd.exe");
		assert_eq!(find_with(&[cl("cmd", "")], &T.0, &[], &|_| None, &is_program_file), None);

	}

	#[test]
	fn a_program_with_a_folder_part_is_taken_from_there() {

		let T = Temp::new("dirpart");
		let Exe = T.file(r"My Tools\a b.exe");
		let Abs = Exe.to_string_lossy().into_owned();
		assert_eq!(find_with(&[cl(&Abs, "-q")], Path::new("Z:\\nowhere"), &[], &|_| None, &is_program_file), Some(Found { exe: Exe.clone(), args: "-q".into() }));
		let NoExt = Abs.trim_end_matches(".exe").to_string();
		assert_eq!(find_with(&[cl(&NoExt, "")], Path::new("Z:\\nowhere"), &[], &|_| None, &is_program_file).map(|f| f.exe), Some(Exe.clone()));
		assert_eq!(find_with(&[cl(r"My Tools\a b", "")], &T.0, &[], &|_| None, &is_program_file).map(|f| f.exe), Some(Exe.clone()));
		assert_eq!(find_with(&[cl(r"My Tools\a b", "")], &T.0.join("My Tools"), &[], &|_| None, &is_program_file), None);
		let Readings = fw_core::addrcmd::split_command(&format!("{Abs} status"));
		assert!(Readings.len() >= 2);
		assert_eq!(find_with(&Readings, &T.0, &[], &|_| None, &is_program_file), Some(Found { exe: Exe, args: "status".into() }));

	}

	#[test]
	fn app_paths_come_after_the_folders() {

		let T = Temp::new("apppaths");
		let Reg = T.file(r"Reg\prog.exe");
		let OnPath = T.file(r"Path\prog.exe");
		let Ask = |N: &str| (N == "prog.exe").then(|| Reg.clone());
		assert_eq!(find_with(&[cl("prog", "")], &T.0, &[T.0.join("Path")], &Ask, &is_program_file).map(|f| f.exe), Some(OnPath));
		assert_eq!(find_with(&[cl("prog", "")], &T.0, &[], &Ask, &is_program_file).map(|f| f.exe), Some(Reg));
		let Gone = |_: &str| Some(T.0.join("gone.exe"));
		assert_eq!(find_with(&[cl("prog", "")], &T.0, &[], &Gone, &is_program_file), None);
		assert_eq!(find_with(&[cl("nothing-like-this", "")], &T.0, &[], &|_| None, &is_program_file), None);

	}

	#[test]
	fn variables_in_the_program_are_expanded() {

		let T = Temp::new("vars");
		let Exe = T.file("x.exe");
		unsafe { std::env::set_var("FW_RUNCMD_TEST_DIR", &T.0) };
		let Found = find_with(&[cl(r"%FW_RUNCMD_TEST_DIR%\x", "")], Path::new("Z:\\"), &[], &|_| None, &is_program_file);
		assert_eq!(Found.map(|f| f.exe), Some(Exe));

	}

	#[test]
	fn the_answer_of_the_starting_thread_becomes_a_result() {

		use std::sync::mpsc::sync_channel;
		let Short = Duration::from_millis(20);
		let (Tx, Rx) = sync_channel(1);
		Tx.send(Ok(())).unwrap();
		assert_eq!(wait_for_start(&Rx, Short), Started::Yes);
		let (Tx, Rx) = sync_channel(1);
		Tx.send(Err((0x8007_04C7, "The operation was canceled by the user.".to_string()))).unwrap();
		assert_eq!(wait_for_start(&Rx, Short), Started::Declined);
		let (Tx, Rx) = sync_channel(1);
		Tx.send(Err((0x8007_0005, "Access is denied.".to_string()))).unwrap();
		assert_eq!(wait_for_start(&Rx, Short), Started::Failed("Access is denied.".into()));
		let (Tx, Rx) = sync_channel::<Result<(), ExecError>>(1);
		assert_eq!(wait_for_start(&Rx, Short), Started::Pending);
		drop(Tx);
		assert!(matches!(wait_for_start(&Rx, Short), Started::Failed(_)));

	}

	#[test]
	fn probe_well_known_programs() {

		for Name in ["cmd", "powershell", "pwsh", "wt", "notepad", "calc", "code", "no-such-program-foldwick-test"] {
			let R = [cl(Name, "")];
			let ViaDirs = find_with(&R, Path::new("C:\\"), &search_dirs(), &|_| None, &is_program_file).is_some();
			let ViaAny = find(&R, Path::new("C:\\")).is_some();
			let Way = if ViaDirs { "search path" } else if ViaAny { "App Paths" } else { "not found" };
			println!("probe: {Name:<34} {Way}");
		}
		assert!(find(&[cl("powershell", "")], Path::new("C:\\")).is_some());

	}

	#[test]
	fn cmd_is_found_in_the_system_folder() {

		let Found = find(&[cl("cmd", "/k dir")], Path::new("C:\\")).expect("cmd should be found");
		assert!(Found.exe.to_string_lossy().to_lowercase().ends_with(r"\system32\cmd.exe"), "{:?}", Found.exe);
		assert_eq!(Found.args, "/k dir");
		assert!(find(&[cl("no-such-program-foldwick-test", "")], Path::new("C:\\")).is_none());

	}
}
