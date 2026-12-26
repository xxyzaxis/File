use std::path::{Path, PathBuf};

use fw_shellguard::cli::{Args, Mode, Simulation};
use fw_shellguard::dryrun::{Inputs, gather, render};
use fw_shellguard::statefile::ShellStateFile;

fn source(Rel: &str) -> String {

	let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(Rel);
	let Text = std::fs::read_to_string(&path).unwrap_or_else(|E| panic!("{}: {E}", path.display()));
	Text.lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")

}

const FORBIDDEN: &[&str] = &[
	"RegSetValue", "RegDeleteValue", "RegDeleteKey", "RegCreateKey", "RegSaveKey", "RegRestoreKey", "RegLoadKey", "RegRenameKey",
	"KEY_SET_VALUE", "KEY_WRITE", "KEY_ALL_ACCESS", "KEY_CREATE_SUB_KEY", "reg_set", "reg_delete",
	"CreateWindow", "MessageBox", "ShowWindow", "SetWindowPos", "SendMessage", "PostMessage", "SendInput", "keybd_event", "mouse_event",
	"RegisterHotKey", "SetWindowsHookEx", "RegisterShellHook", "SetShellWindow", "SetTaskmanWindow", "SystemParametersInfo", "AllocConsole",
	"CreateProcess", "ShellExecute", "Command::new", "std::process", "TerminateProcess", "OpenProcess", "CreateEvent", "SetEvent", "OpenEvent",
	"fs::write", "File::create", "create_dir", "remove_file", "remove_dir", "fs::rename", "fs::copy", "OpenOptions", "set_permissions",
	"crate::win::", "fw_shellguard::win::", "Runner", "run_guard", "run_beside", "Sys {", "StateStore", ".save(", "::load(", "quarantine",
];

#[test]
fn the_dry_run_files_name_no_write_window_process_or_hook_api() {
	for Rel in ["src/dryrun.rs", "src/winro.rs"] {
		let Code = source(Rel);
		for Bad in FORBIDDEN {
			assert!(!Code.contains(Bad), "{Rel} mentions {Bad:?}");
		}
	}
}

#[test]
fn the_only_registry_calls_are_open_query_and_close_with_the_query_right() {

	let Code = source("src/winro.rs");
	let mut Found = std::collections::BTreeSet::new();
	let Bytes = Code.as_bytes();
	let mut I = 0;
	while I + 3 < Bytes.len() {
		if &Bytes[I..I + 3] == b"Reg" && (I == 0 || !(Bytes[I - 1].is_ascii_alphanumeric() || Bytes[I - 1] == b'_')) && Bytes[I + 3].is_ascii_uppercase() {
			let End = (I..Bytes.len()).find(|&J| !Bytes[J].is_ascii_alphanumeric()).unwrap_or(Bytes.len());
			Found.insert(Code[I..End].to_string());
			I = End;
		} else {
			I += 1;
		}
	}
	let Expected: std::collections::BTreeSet<String> = ["RegCloseKey", "RegOpenKeyExW", "RegQueryValueExW"].iter().map(|S| S.to_string()).collect();
	assert_eq!(Found, Expected);
	assert!(Code.contains("KEY_QUERY_VALUE"));

}

#[test]
fn dryrun_reads_the_state_file_with_peek_only() {

	let Code = source("src/dryrun.rs");
	assert!(Code.contains("ShellStateFile::peek"));
	assert!(!Code.contains("ShellStateFile::load"));

}

fn inputs(Shell: Option<&str>) -> Inputs {
	Inputs {
		shell_value: Ok(Shell.map(str::to_owned)),
		override_policy: Ok(None),
		safe_mode: false,
		shift_held: false,
		build: Some("26300.9974".into()),
		state: ShellStateFile::empty(),
		state_path: PathBuf::from("shell-state.json"),
		host: PathBuf::from("C:\\somewhere\\foldwick.exe"),
		host_exists: true,
	}
}

fn args() -> Args {
	Args { dry_run: true, ..Args::default() }
}

fn text(Lines: &[String]) -> String {
	Lines.join("\n")
}

fn line_of(Lines: &[String], Needle: &str) -> usize {
	Lines.iter().position(|L| L.contains(Needle)).unwrap_or_else(|| panic!("no line with {Needle:?} in:\n{}", text(Lines)))
}

#[test]
fn the_default_plan_starts_the_host_and_then_waits() {

	let Lines = render(&inputs(Some("\"C:\\Users\\someone\\secret folder\\guard.exe\"")), &args(), 1_000_000);
	let All = text(&Lines);
	assert!(All.contains("Nothing is written, no window is created, no program is started"));
	assert!(All.contains("set (program: guard.exe)"));
	assert!(!All.contains("someone") && !All.contains("secret"), "folders and user names are never printed:\n{All}");
	assert!(line_of(&Lines, "create the session's ShellReadyEvent") < line_of(&Lines, "start the shell host"));
	assert!(line_of(&Lines, "start the shell host") < line_of(&Lines, "signal ShellReadyEvent"));
	assert!(All.contains("then: the guard waits on the host's process handle"));
	assert!(!All.contains("delete the Winlogon Shell value"), "a plain run deletes nothing");
	assert!(All.contains("Would the host be started by a real run at sign-in: yes"));

}

#[test]
fn no_shell_value_or_no_host_means_no_start() {

	let All = text(&render(&inputs(None), &args(), 0));
	assert!(All.contains("not set, so Windows starts Explorer"));
	assert!(All.contains("Would the host be started by a real run at sign-in: no"));
	let mut I = inputs(Some("guard.exe"));
	I.host_exists = false;
	assert!(text(&render(&I, &args(), 0)).contains("NOT found"));

}

#[test]
fn a_policy_that_overrides_the_shell_is_called_out() {

	let mut I = inputs(Some("guard.exe"));
	I.override_policy = Ok(Some(1));
	assert!(text(&render(&I, &args(), 0)).contains("the organisation sets the shell"));

}

#[test]
fn panic_plan_deletes_the_value_before_it_starts_explorer() {

	let Lines = render(&inputs(Some("guard.exe")), &Args { panic: true, ..args() }, 0);
	assert!(line_of(&Lines, "release the shell identity") < line_of(&Lines, "delete the Winlogon Shell value"));
	assert!(line_of(&Lines, "delete the Winlogon Shell value") < line_of(&Lines, "start explorer.exe by its full path"));
	assert!(text(&Lines).contains("exit the guard with code 0"));

}

#[test]
fn safe_mode_and_shift_plans_leave_the_value() {
	for (Safe, Shift) in [(true, false), (false, true)] {
		let mut I = inputs(Some("guard.exe"));
		I.safe_mode = Safe;
		I.shift_held = Shift;
		let All = text(&render(&I, &args(), 0));
		assert!(!All.contains("delete the Winlogon Shell value"));
		assert!(All.contains("start explorer.exe by its full path"));
	}
}

#[test]
fn scenarios_show_the_whole_way_back() {

	let Crash = text(&render(&inputs(Some("guard.exe")), &Args { simulate: Some(Simulation::CrashLoop), ..args() }, 1_000_000));
	assert!(Crash.contains("fall-back reason: crash_loop") && Crash.contains("delete the Winlogon Shell value") && Crash.contains("exit the guard with code 0"), "{Crash}");
	let Escape = text(&render(&inputs(Some("guard.exe")), &Args { simulate: Some(Simulation::Escape), ..args() }, 0));
	assert!(Escape.contains("fall-back reason: escape") && Escape.contains("exit the guard with code 0"));
	let Leave = text(&render(&inputs(Some("guard.exe")), &Args { simulate: Some(Simulation::UserExit), ..args() }, 0));
	assert!(Leave.contains("fall-back reason: user_exit"));

}

#[test]
fn the_beside_plan_only_shows_the_taskbar_and_the_flag() {

	let Lines = render(&inputs(None), &Args { mode: Mode::Beside(4242), ..args() }, 0);
	let All = text(&Lines);
	assert!(All.contains("beside-guard for process 4242"));
	assert!(All.contains("show the Windows taskbar again") && All.contains("clear pending_restore"));
	assert!(!All.contains("explorer.exe"));

}

fn snapshot(Dir: &Path) -> Vec<(String, Vec<u8>)> {

	let mut V: Vec<_> = std::fs::read_dir(Dir)
		.unwrap()
		.map(|E| {
			let E = E.unwrap();
			(E.file_name().to_string_lossy().into_owned(), std::fs::read(E.path()).unwrap())
		})
		.collect();
	V.sort();
	V

}

#[test]
fn gather_and_render_change_nothing_on_disk_even_for_a_corrupt_state_file() {

	let Dir = std::env::temp_dir().join(format!("fw-shellguard-test-{}-dryrun", std::process::id()));
	let _ = std::fs::remove_dir_all(&Dir);
	std::fs::create_dir_all(&Dir).unwrap();
	std::fs::write(Dir.join("shell-state.json"), b"{ not json").unwrap();
	std::fs::write(Dir.join("other.txt"), b"x").unwrap();
	let Before = snapshot(&Dir);

	let A = Args { dry_run: true, state_dir: Some(Dir.clone()), host: Some(Dir.join("no-such-host.exe")), ..Args::default() };
	let Inp = gather(&A);
	let Lines = render(&Inp, &A, 1_000_000);
	assert!(text(&Lines).contains("State file: Corrupt"));
	assert!(text(&Lines).contains("NOT found"));

	assert_eq!(snapshot(&Dir), Before, "the dry run must leave the folder as it found it");
	let _ = std::fs::remove_dir_all(&Dir);

}
