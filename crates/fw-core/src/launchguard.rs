use std::path::Path;

const CMD_READS: [char; 10] = ['&', '|', '<', '>', '^', '%', '!', '"', '\r', '\n'];

fn is_program(Exe: &Path, Names: &[&str]) -> bool {
	Exe.file_stem().is_some_and(|S| Names.iter().any(|N| S.eq_ignore_ascii_case(N)))
}

pub fn splits_terminal(Exe: &Path, path: &str) -> bool {
	path.contains(';') && is_program(Exe, &["wt", "windowsterminal"])
}

pub fn takes_as_names<'a>(Exe: &Path, Args: &[String], Files: impl IntoIterator<Item = &'a str>) -> bool {

	let Files: Vec<&str> = Files.into_iter().collect();
	if is_program(Exe, &["cmd"]) {
		return !Files.iter().any(|F| F.contains(CMD_READS));
	}
	if is_program(Exe, &["powershell", "pwsh"]) {
		let All: Vec<String> = Args.iter().cloned().chain(Files.iter().map(|F| F.to_string())).collect();
		let Plain = |F: &&str| F.chars().all(|C| C.is_alphanumeric() || matches!(C, '\\' | ':' | '.' | '_' | '-'));
		return powershell_runs_a_file(&All) || Files.iter().all(Plain);
	}
	!Files.iter().any(|F| splits_terminal(Exe, F))

}

pub fn powershell_runs_a_file(Args: &[String]) -> bool {

	let Switch = |A: &str| -> Option<String> {
		let T = A.trim_start_matches(['-', '/', '\u{2013}', '\u{2014}', '\u{2015}']);
		(T.len() < A.len() && !T.is_empty()).then(|| T.to_ascii_lowercase())
	};
	let Is = |Name: &str, Full: &str, Shortest: usize| Name.len() >= Shortest && Full.starts_with(Name);
	let TakesValue = |N: &str| {
		Is(N, "executionpolicy", 2) || N == "ep" || Is(N, "windowstyle", 1) || Is(N, "workingdirectory", 2) || N == "wd" || Is(N, "configurationname", 4)
			|| Is(N, "inputformat", 2) || Is(N, "outputformat", 2) || Is(N, "settingsfile", 2) || Is(N, "version", 1)
	};
	let mut ValueNext = false;
	for A in Args {
		if ValueNext {
			ValueNext = false;
			continue;
		}
		let Some(N) = Switch(A) else { return false };
		if Is(&N, "file", 1) {
			return true;
		}
		if TakesValue(&N) {
			ValueNext = true;
			continue;
		}
		if N.starts_with('c') || N.starts_with('e') || N == "cwa" {
			return false;
		}
	}
	false

}

#[cfg(test)]
mod tests {
	use super::{Path, splits_terminal, takes_as_names};

	fn takes(Exe: &str, Args: &[&str], File: &str) -> bool {
		takes_as_names(Path::new(Exe), &Args.iter().map(|A| A.to_string()).collect::<Vec<_>>(), [File])
	}

	#[test]
	fn a_name_that_is_a_command_never_reaches_a_shell() {

		for Ps in ["C:/W/powershell.exe", "C:/P/pwsh.exe", "PowerShell.EXE"] {
			for Name in ["C:/x/$(calc).txt", "C:\\x\\a;calc.txt", "C:\\x\\a b.txt", "C:\\x\\it's.txt", "C:\\x\\a`b.txt", "C:\\x\\a\u{2019}b.txt", "C:\\x\\a&b.txt"] {
				assert!(!takes(Ps, &[], Name), "{Ps} {Name}");
				assert!(!takes(Ps, &["-Command", "Get-Item"], Name), "{Ps} {Name}");
				assert!(takes(Ps, &["-File", "s.ps1"], Name), "after a script it is that script's argument: {Name}");
			}
			assert!(takes(Ps, &[], "C:\\x\\\u{131}\u{15f}_1.ps1"), "a script on PowerShell's icon still runs");
		}
		for Name in ["C:\\a&calc.txt", "C:\\100%.txt", "C:\\a^b.txt", "C:\\a!b.txt"] {
			assert!(!takes("C:/W/System32/cmd.exe", &["/k"], Name), "{Name}");
		}
		assert!(takes("cmd.exe", &["/k"], "C:\\a (1) b.txt"));
		assert!(splits_terminal(Path::new("wt.exe"), "C:\\a;calc.txt") && !takes("WindowsTerminal.exe", &[], "C:\\a;calc.txt"));

	}

	#[test]
	fn other_programs_get_any_name() {
		for Name in ["C:\\$(calc).txt", "C:\\a&b;c 100%.txt"] {
			assert!(takes("C:/Program Files/VLC/vlc.exe", &["--one-instance"], Name), "{Name}");
		}
	}

	#[test]
	fn powershell_takes_paths_only_after_file() {

		let IsOk = |V: &[&str]| super::powershell_runs_a_file(&V.iter().map(|S| S.to_string()).collect::<Vec<_>>());
		assert!(IsOk(&["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "C:/s.ps1", "$(calc).txt"]));
		assert!(IsOk(&["-f", "C:/s.ps1", "x"]));
		assert!(IsOk(&["/File", "C:/s.ps1"]));
		assert!(!IsOk(&["C:/x/$(calc).txt"]), "a plain argument is a command to Windows PowerShell");
		assert!(!IsOk(&["-Command", "Get-Item", "x"]));
		assert!(!IsOk(&["/c", "x"]));
		assert!(!IsOk(&["\u{2013}c", "x"]), "another dash");
		assert!(!IsOk(&["-cwa", "x"]));
		assert!(!IsOk(&["-commandw", "x"]));
		assert!(!IsOk(&["-EncodedCommand", "AAA"]));
		assert!(!IsOk(&["-NoProfile"]), "no -File at all");

	}
}
