use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Simulation {
	CrashLoop,
	Escape,
	UserExit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
	Shell,
	Beside(u32),
	Check,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
	pub mode: Mode,
	pub panic: bool,
	pub dry_run: bool,
	pub simulate: Option<Simulation>,
	pub test_shell: Option<PathBuf>,
	pub test_explorer: Option<PathBuf>,
	pub test_hotkey: bool,
	pub state_dir: Option<PathBuf>,
	pub host: Option<PathBuf>,
	pub link: Option<(String, String)>,
	pub ignored: Vec<String>,
}

impl Default for Args {
	fn default() -> Self {
		Args {
			mode: Mode::Shell,
			panic: false,
			dry_run: false,
			simulate: None,
			test_shell: None,
			test_explorer: None,
			test_hotkey: false,
			state_dir: None,
			host: None,
			link: None,
			ignored: Vec::new(),
		}
	}
}

pub fn parse<I: IntoIterator<Item = OsString>>(Args: I) -> Result<Args, String> {

	let mut a = Args::default();
	let mut It = Args.into_iter();
	let mut Beside = None;
	let mut Check = false;
	let (mut Ready, mut Done) = (None, None);
	while let Some(Raw) = It.next() {
		let S = Raw.to_string_lossy().into_owned();
		let mut Value = |Flag: &str| -> Result<OsString, String> { It.next().ok_or_else(|| format!("{Flag} needs a value")) };
		match S.as_str() {
			"--panic" => a.panic = true,
			"--dry-run" => a.dry_run = true,
			"--check" => Check = true,
			"--test-hotkey" => a.test_hotkey = true,
			"--beside-guard" => {
				let V = Value("--beside-guard")?;
				let Pid: u32 = V.to_string_lossy().parse().map_err(|_| "--beside-guard needs a process id".to_string())?;
				if Pid == 0 {
					return Err("--beside-guard needs a process id above 0".into());
				}
				Beside = Some(Pid);
			}
			"--test-shell" => a.test_shell = Some(PathBuf::from(Value("--test-shell")?)),
			"--test-explorer" => a.test_explorer = Some(PathBuf::from(Value("--test-explorer")?)),
			"--state-dir" => a.state_dir = Some(PathBuf::from(Value("--state-dir")?)),
			"--host" => a.host = Some(PathBuf::from(Value("--host")?)),
			"--ready-event" => Ready = Some(Value("--ready-event")?.to_string_lossy().into_owned()),
			"--done-event" => Done = Some(Value("--done-event")?.to_string_lossy().into_owned()),
			"--simulate" => {
				let V = Value("--simulate")?;
				a.simulate = Some(match V.to_string_lossy().as_ref() {
					"crash-loop" => Simulation::CrashLoop,
					"escape" => Simulation::Escape,
					"user-exit" => Simulation::UserExit,
					Other => return Err(format!("--simulate: unknown scenario {Other:?} (crash-loop, escape, user-exit)")),
				});
			}
			_ => a.ignored.push(S),
		}
	}
	if let Some(Pid) = Beside {
		if a.panic || a.test_shell.is_some() {
			return Err("--beside-guard cannot be combined with --panic or --test-shell".into());
		}
		a.mode = Mode::Beside(Pid);
		match (Ready, Done) {
			(None, None) => {}
			(Some(R), Some(D)) => {
				if !R.starts_with("Local\\") || !D.starts_with("Local\\") || R == D {
					return Err("--ready-event and --done-event need two different names that start with Local\\".into());
				}
				a.link = Some((R, D));
			}
			_ => return Err("--ready-event and --done-event go together".into()),
		}
	} else if Ready.is_some() || Done.is_some() {
		return Err("--ready-event and --done-event only make sense with --beside-guard".into());
	}
	if Check {
		a.mode = Mode::Check;
	}
	if a.simulate.is_some() && !a.dry_run {
		return Err("--simulate only makes sense with --dry-run".into());
	}
	if a.test_explorer.is_some() && a.test_shell.is_none() {
		return Err("--test-explorer only makes sense with --test-shell".into());
	}
	if a.test_shell.is_some() && a.panic {
		return Err("--test-shell cannot be combined with --panic".into());
	}
	if a.test_shell.is_some() && a.test_explorer.is_none() && !a.dry_run {
		return Err("--test-shell needs --test-explorer <exe>: the program that stands in for Explorer (the real one is never started in a test run)".into());
	}
	Ok(a)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn p(Args: &[&str]) -> Result<Args, String> {
		parse(Args.iter().map(OsString::from))
	}

	#[test]
	fn no_arguments_is_the_shell() {
		assert_eq!(p(&[]).unwrap(), Args::default());
	}

	#[test]
	fn panic_and_dry_run() {

		let a = p(&["--panic"]).unwrap();
		assert!(a.panic && !a.dry_run && a.mode == Mode::Shell);
		let a = p(&["--dry-run", "--panic", "--simulate", "escape"]).unwrap();
		assert!(a.panic && a.dry_run && a.simulate == Some(Simulation::Escape));

	}

	#[test]
	fn beside_guard_takes_a_pid() {

		assert_eq!(p(&["--beside-guard", "4321"]).unwrap().mode, Mode::Beside(4321));
		assert!(p(&["--beside-guard"]).is_err());
		assert!(p(&["--beside-guard", "abc"]).is_err());
		assert!(p(&["--beside-guard", "0"]).is_err());
		assert!(p(&["--beside-guard", "-5"]).is_err());
		assert!(p(&["--beside-guard", "5", "--panic"]).is_err());
		assert!(p(&["--beside-guard", "5", "--test-shell", "x.exe"]).is_err());

	}

	#[test]
	fn beside_guard_takes_the_hosts_two_events_or_none() {

		let a = p(&["--beside-guard", "5", "--ready-event", "Local\\r-1", "--done-event", "Local\\d-1"]).unwrap();
		assert_eq!(a.link, Some(("Local\\r-1".to_string(), "Local\\d-1".to_string())));
		assert_eq!(p(&["--beside-guard", "5"]).unwrap().link, None);
		assert!(p(&["--beside-guard", "5", "--ready-event", "Local\\r"]).is_err(), "one without the other");
		assert!(p(&["--beside-guard", "5", "--done-event", "Local\\d"]).is_err());
		assert!(p(&["--beside-guard", "5", "--ready-event", "Global\\r", "--done-event", "Local\\d"]).is_err(), "machine-wide names are refused");
		assert!(p(&["--beside-guard", "5", "--ready-event", "Local\\x", "--done-event", "Local\\x"]).is_err(), "two different events");
		assert!(p(&["--ready-event", "Local\\r", "--done-event", "Local\\d"]).is_err(), "not outside the beside role");

	}

	#[test]
	fn test_shell_modes() {

		let a = p(&["--test-shell", "fake.exe", "--test-explorer", "notepad.exe", "--test-hotkey", "--state-dir", "d"]).unwrap();
		assert_eq!(a.test_shell, Some(PathBuf::from("fake.exe")));
		assert_eq!(a.test_explorer, Some(PathBuf::from("notepad.exe")));
		assert!(a.test_hotkey);
		assert_eq!(a.state_dir, Some(PathBuf::from("d")));
		assert!(p(&["--test-shell"]).is_err());
		assert!(p(&["--test-shell", "fake.exe"]).is_err());
		assert!(p(&["--test-shell", "fake.exe", "--dry-run"]).is_ok());
		assert!(p(&["--test-explorer", "x.exe"]).is_err());
		assert!(p(&["--test-shell", "x.exe", "--panic"]).is_err());

	}

	#[test]
	fn simulate_needs_dry_run_and_a_known_name() {

		assert!(p(&["--simulate", "crash-loop"]).is_err());
		assert!(p(&["--dry-run", "--simulate", "boom"]).is_err());
		assert!(p(&["--dry-run", "--simulate"]).is_err());
		assert_eq!(p(&["--dry-run", "--simulate", "user-exit"]).unwrap().simulate, Some(Simulation::UserExit));
		assert_eq!(p(&["--dry-run", "--simulate", "crash-loop"]).unwrap().simulate, Some(Simulation::CrashLoop));

	}

	#[test]
	fn unknown_arguments_are_kept_and_ignored_not_fatal() {

		let a = p(&["--shell", "--mode", "shell", "extra"]).unwrap();
		assert_eq!(a.ignored, vec!["--shell", "--mode", "shell", "extra"]);
		assert_eq!(a.mode, Mode::Shell);

	}

	#[test]
	fn check_wins_over_the_default_mode() {
		assert_eq!(p(&["--check"]).unwrap().mode, Mode::Check);
	}

	#[test]
	fn a_flag_swallowing_the_next_flag_is_a_value_not_a_flag() {

		let a = p(&["--host", "--panic"]).unwrap();
		assert_eq!(a.host, Some(PathBuf::from("--panic")));
		assert!(!a.panic);

	}
}
