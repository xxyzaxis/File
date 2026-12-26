use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

const FRESH: Duration = Duration::from_secs(15);

const LONGEST: Duration = Duration::from_secs(30);

static CHOSEN: Mutex<String> = Mutex::new(String::new());

pub fn set(Program: &str) {
	*CHOSEN.lock().unwrap_or_else(|E| E.into_inner()) = Program.trim().trim_matches('"').to_string();
}

fn chosen() -> String {
	CHOSEN.lock().unwrap_or_else(|E| E.into_inner()).clone()
}

pub(crate) fn is_chosen() -> bool {
	!chosen().is_empty()
}

pub(crate) fn command() -> Command {

	let Program = chosen();
	if Program.is_empty() {
		return Command::new("git");
	}
	let mut c = Command::new(Program);
	c.env("WSLENV", shared_with_wsl(std::env::var("WSLENV").ok().as_deref()));
	c

}

fn shared_with_wsl(Current: Option<&str>) -> String {

	let mut Names: Vec<&str> = Current.unwrap_or_default().split(':').filter(|N| !N.is_empty()).collect();
	for Ours in ["GIT_TERMINAL_PROMPT", "GIT_OPTIONAL_LOCKS", "GIT_NO_LAZY_FETCH", "GIT_ALLOW_PROTOCOL"] {
		if !Names.iter().any(|N| N.split('/').next() == Some(Ours)) {
			Names.push(Ours);
		}
	}
	Names.join(":")

}

#[derive(Clone)]
struct Seen {
	version: Option<String>,
	hung: bool,
	native: bool,
	stamp: Option<(SystemTime, u64)>,
	at: Instant,
}

fn seen() -> MutexGuard<'static, HashMap<String, Seen>> {

	static SEEN: std::sync::LazyLock<Mutex<HashMap<String, Seen>>> = std::sync::LazyLock::new(Default::default);
	SEEN.lock().unwrap_or_else(|E| E.into_inner())

}

fn named(Setting: &str) -> &str {

	let Program = Setting.trim().trim_matches('"');
	if Program.is_empty() { "git" } else { Program }

}

fn stamp(Program: &str) -> Option<(SystemTime, u64)> {

	let path = Path::new(Program);
	let M = path.is_absolute().then(|| std::fs::metadata(path).ok())??;
	Some((M.modified().ok()?, M.len()))

}

fn version_in(Text: &str) -> Option<String> {
	Text.lines().find_map(|L| L.trim().strip_prefix("git version ")?.split_whitespace().next().map(str::to_string))
}

fn is_native(Program: &str) -> bool {

	let path = Path::new(Program);
	path.is_absolute() && crate::pe::info(path).and_then(|I| I.company).is_some_and(|c| c == "The Git Development Community")

}

fn ask(Program: &str) -> (Option<String>, bool) {

	let Spawned = Command::new(Program)
		.arg("--version")
		.current_dir(std::env::temp_dir())
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.creation_flags(0x0800_0000u32)
		.spawn();
	let mut Child = match Spawned {
		Ok(Child) => Child,
		Err(E) => {
			log::info!("git: {Program}: {E}");
			return (None, false);
		}
	};
	let Out = Child.stdout.take().expect("stdout piped");
	let (Tx, Rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let mut Text = Vec::new();
		let _ = Out.take(16 * 1024).read_to_end(&mut Text);
		let _ = Tx.send(Text);
	});
	let Text = Rx.recv_timeout(LONGEST);
	let _ = Child.kill();
	let _ = Child.wait();
	match Text {
		Ok(Text) => (version_in(&String::from_utf8_lossy(&Text)), false),
		Err(_) => (None, true),
	}

}

fn look(Program: &str) -> Seen {

	let stamp = stamp(Program);
	let (Version, Hung) = ask(Program);
	let Now = Seen { version: Version, hung: Hung, native: is_native(Program), stamp, at: Instant::now() };
	seen().insert(Program.to_string(), Now.clone());
	Now

}

fn known(Program: &str) -> Seen {

	let Before = seen().get(Program).cloned();
	match Before {
		Some(S) if S.stamp == stamp(Program) && (S.version.is_some() || S.hung || S.at.elapsed() < FRESH) => S,
		_ => look(Program),
	}

}

pub fn peek(Setting: &str) -> (Option<Option<String>>, bool) {
	match seen().get(named(Setting)) {
		Some(S) => (Some(S.version.clone()), S.hung || S.at.elapsed() < FRESH),
		None => (None, false),
	}
}

pub fn refresh(Setting: &str) -> bool {

	let Program = named(Setting);
	let Before = seen().get(Program).map(|S| S.version.clone());
	Before != Some(look(Program).version)

}

pub fn forget(Setting: &str) {
	seen().remove(named(Setting));
}

pub(crate) fn may_use_shell() -> bool {

	let Program = chosen();
	!Program.is_empty() && Program != "git" && !known(&Program).native

}

pub(crate) fn check(c: &Command) -> io::Result<()> {

	let Program = c.get_program().to_string_lossy();
	if Program == "git" {
		return Ok(());
	}
	let known = known(&Program);
	if known.version.is_none() {
		return Err(io::ErrorKind::NotFound.into());
	}
	if known.native {
		return Ok(());
	}
	match refused(c.get_args()) {
		None => Ok(()),
		Some(Arg) => Err(io::Error::new(io::ErrorKind::InvalidInput, crate::tr::tr("bu metin seçilen Git programına güvenle verilemez: {arg}").replace("{arg}", &Arg.to_string()))),
	}

}

pub(crate) fn refused<'a>(Args: impl Iterator<Item = &'a OsStr>) -> Option<String> {

	const PRINT_THROUGH_SHELL: [&str; 3] = ["rev-parse", "remote", "init"];
	let (mut CommandSeen, mut ConfigNext, mut NamesOnly) = (false, false, false);
	for Arg in Args {
		let Some(Arg) = Arg.to_str() else { return Some(Arg.to_string_lossy().into_owned()) };
		let Fine = if ConfigNext {
			ConfigNext = false;
			is_plain_config(Arg)
		} else if CommandSeen {
			let Ours = NamesOnly && Arg.starts_with("--format=");
			NamesOnly |= Arg == "--";
			!Ours && is_plain(Arg) && !PRINT_THROUGH_SHELL.contains(&Arg)
		} else {
			ConfigNext = Arg == "-c";
			CommandSeen = !Arg.starts_with('-');
			is_plain(Arg)
		};
		if !Fine {
			return Some(Arg.to_string());
		}
	}
	None

}

fn is_plain(Arg: &str) -> bool {

	let Ours = Arg.starts_with("--format=");
	let Quoted = Arg.contains(' ');
	!Arg.ends_with('\\')
		&& Arg.char_indices().all(|(I, c)| {
			c.is_alphanumeric()
				|| r" -_./\:=,+@".contains(c)
				|| (Ours && "%()".contains(c))
				|| (Quoted && "()~#".contains(c))
				|| (I > 0 && "~#".contains(c))
		})

}

fn is_plain_config(Arg: &str) -> bool {
	Arg.chars().filter(|c| *c == '=').count() == 1 && Arg.chars().all(|c| c.is_ascii_alphanumeric() || "._-=".contains(c))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn refuses(Args: &[&str]) -> Option<String> {
		refused(Args.iter().map(OsStr::new))
	}

	#[test]
	fn the_version_out_of_what_git_prints() {

		assert_eq!(version_in("git version 2.51.0.windows.1\r\n").as_deref(), Some("2.51.0.windows.1"));
		assert_eq!(version_in("git version 2.43.0\n").as_deref(), Some("2.43.0"));
		assert_eq!(version_in("git version 2.39.5 (Apple Git-154)\n").as_deref(), Some("2.39.5"));
		assert_eq!(version_in("Welcome to Ubuntu\ngit version 2.43.0\n").as_deref(), Some("2.43.0"), "a shell's greeting before it");
		for Other in ["", "git version \n", "bash: git: command not found\n", "Python 3.13.1\n", "my git version 2\n"] {
			assert_eq!(version_in(Other), None, "{Other:?}");
		}

	}

	#[test]
	fn our_variables_are_shared_with_wsl_once() {

		const OURS: &str = "GIT_TERMINAL_PROMPT:GIT_OPTIONAL_LOCKS:GIT_NO_LAZY_FETCH:GIT_ALLOW_PROTOCOL";
		assert_eq!(shared_with_wsl(None), OURS);
		assert_eq!(shared_with_wsl(Some("")), OURS);
		assert_eq!(shared_with_wsl(Some("A/p:B")), format!("A/p:B:{OURS}"));
		assert_eq!(shared_with_wsl(Some("GIT_OPTIONAL_LOCKS/u:A")), "GIT_OPTIONAL_LOCKS/u:A:GIT_TERMINAL_PROMPT:GIT_NO_LAZY_FETCH:GIT_ALLOW_PROTOCOL");

	}

	#[test]
	fn our_own_commands_are_fine() {

		const C: [&str; 4] = ["-c", "core.fsmonitor=false", "-c", "core.untrackedCache=false"];
		let Commands: &[&[&str]] = &[
			&["-c", "filter.lfs.clean=", "-c", "filter.lfs.required=false", "--no-optional-locks", "status", "--porcelain=v2", "--branch", "-z"],
			&["--no-optional-locks", "for-each-ref", "--format=%(HEAD)%00%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)", "refs/heads"],
			&["-c", "core.quotepath=false", "log", "--no-renames", "--format=%x01%h%x1f%s%x1f%an%x1f%ct", "--", "src/Program Files (x86)/C#"],
			&["log", "-1", "--format=%h%x00%s%x00%an%x00%ct", "--", r"C:\repo\a b.txt"],
			&["stash", "push", "--include-untracked", "-m", "foldwick checkout"],
			&["remote", "add", "origin", "https://example.com/~me/repo.git"],
			&["clone", "--progress", "--", "git@example.com:me/repo.git", "repo"],
			&["switch", "--track", "origin/özellik-1"],
			&["config", "-z", "--name-only", "--list"],
			&["init", "-q"],
		];
		for Args in Commands {
			let All: Vec<&str> = C.iter().chain(Args.iter()).copied().collect();
			assert_eq!(refuses(&All), None, "{Args:?}");
		}

	}

	#[test]
	fn a_file_named_like_our_format_texts_is_refused() {

		let Args = |a: &[&str]| refused(a.iter().map(OsStr::new));
		assert_eq!(Args(&["log", "--format=%h", "--", "a.txt"]), None);
		assert_eq!(Args(&["log", "--format=%h", "--", "--format=%PATH%"]).as_deref(), Some("--format=%PATH%"));

	}

	#[test]
	fn what_a_shell_would_act_on_is_refused() {
		for Name in ["a;calc", "a&calc", "a|calc", "`calc`", "$(calc)", "$HOME", "it's", "a\"b", "a>b", "a<b", "a\nb", "a!b", "a*", "a?", "{a,b}", "[ab]", "a^b", "a\\", "a＂b"] {
			assert_eq!(refuses(&["log", "--", Name]).as_deref(), Some(Name));
		}
	}

	#[test]
	fn a_filters_name_must_reach_git_as_it_is() {
		for Arg in ["filter.x;calc.clean=", "filter.x=c:/y.clean=", "filter.c:/y.clean=", "filter.[a].clean=", "filter.a b.clean=", r"filter.a\b.clean="] {
			assert_eq!(refuses(&["-c", Arg, "status"]).as_deref(), Some(Arg));
		}
	}

	#[test]
	fn a_name_wslgit_takes_for_a_command_is_refused() {
		for Word in ["remote", "init", "rev-parse"] {
			assert_eq!(refuses(&["log", "--", Word]).as_deref(), Some(Word));
			assert_eq!(refuses(&["-c", Word, "log"]).as_deref(), Some(Word));
			assert_eq!(refuses(&["log", "--", &format!("src/{Word}")]), None, "only the whole argument is one");
		}
	}

	#[test]
	fn a_program_that_is_not_there_has_no_version() {

		let Program = std::env::temp_dir().join(format!("fw-no-git-{}.exe", std::process::id())).display().to_string();
		assert_eq!(peek(&Program), (None, false));
		assert!(refresh(&Program), "from not looked at to not there");
		assert_eq!(peek(&Program), (Some(None), true));
		assert!(!refresh(&Program));
		assert_eq!(check(&Command::new(&Program)).unwrap_err().kind(), io::ErrorKind::NotFound);
		forget(&Program);
		assert_eq!(peek(&Program), (None, false));

	}

	#[test]
	fn git_from_the_path_is_given_everything() {

		let mut c = Command::new("git");
		c.args(["log", "--", "a;b", "remote"]);
		assert!(check(&c).is_ok());

	}
}
