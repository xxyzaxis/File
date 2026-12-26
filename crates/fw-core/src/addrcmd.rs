use std::path::{Path, PathBuf};

pub const EXEC_EXTS: [&str; 4] = ["com", "exe", "bat", "cmd"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLine {
	pub program: String,
	pub args: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
	Place(PathBuf),
	Command(Vec<CommandLine>),
	Neither,
}

pub fn decide(Text: &str, Places: &[PathBuf], Exists: &dyn Fn(&Path) -> bool) -> Intent {

	let T = Text.trim();
	if T.is_empty() {
		return Intent::Neither;
	}
	if let Some(P) = Places.iter().find(|P| Exists(P)) {
		return Intent::Place(P.clone());
	}
	if looks_like_url(T) {
		return Intent::Neither;
	}
	let Readings = split_command(T);
	if Readings.is_empty() { Intent::Neither } else { Intent::Command(Readings) }

}

pub fn is_name_pattern(Text: &str) -> bool {

	let T = Text.trim();
	!T.is_empty() && T.contains(['*', '?']) && !T.contains(['\\', '/', ':']) && !T.contains(char::is_whitespace) && !looks_like_url(T)

}

pub fn looks_like_url(T: &str) -> bool {

	let First = T.split_whitespace().next().unwrap_or("");
	let Some(I) = First.find("://") else { return false };
	let Scheme = &First[..I];
	Scheme.len() >= 2 && Scheme.starts_with(|C: char| C.is_ascii_alphabetic()) && Scheme.chars().all(|C| C.is_ascii_alphanumeric() || matches!(C, '+' | '-' | '.'))

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Launch<'a> {
	pub address: bool,
	pub dir: Option<&'a Path>,
}

pub fn launch(Target: &Path) -> Launch<'_> {

	let Address = looks_like_url(&Target.to_string_lossy());
	Launch { address: Address, dir: if Address { None } else { Target.parent().filter(|P| !P.as_os_str().is_empty()) } }

}

pub fn is_plain_place(Text: &str) -> bool {

	let T = Text.trim().trim_matches('"');
	if T.is_empty() {
		return true;
	}
	let Lower = T.to_lowercase();
	Lower == "home"
		|| Lower == "ana sayfa"
		|| Lower.starts_with("shell:")
		|| T.starts_with('@')
		|| T.starts_with("\\\\")
		|| T.starts_with("//")
		|| (T.ends_with(['\\', '/']) && is_single_token(Text.trim()))
		|| (T.len() == 2 && T.ends_with(':'))
		|| looks_like_url(T)

}

fn is_single_token(Raw: &str) -> bool {

	if !Raw.contains(char::is_whitespace) {
		return true;
	}
	Raw.len() >= 2 && Raw.starts_with('"') && Raw.ends_with('"') && !Raw[1..Raw.len() - 1].contains('"')

}

pub fn normalize_lexical(P: &Path) -> PathBuf {

	use std::path::Component;
	if P.components().any(|C| matches!(C, Component::Prefix(pc) if pc.kind().is_verbatim())) {
		return P.to_path_buf();
	}
	let mut Out: Vec<Component> = Vec::new();
	for C in P.components() {
		match C {
			Component::CurDir => {}
			Component::ParentDir => match Out.last() {
				Some(Component::Normal(_)) => {
					Out.pop();
				}
				Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
				_ => Out.push(C),
			},
			_ => Out.push(C),
		}
	}
	if Out.is_empty() { PathBuf::from(".") } else { Out.iter().collect() }

}

pub fn split_command(Text: &str) -> Vec<CommandLine> {

	let T = Text.trim();
	if T.is_empty() {
		return Vec::new();
	}
	if let Some(Rest) = T.strip_prefix('"') {
		let (Program, Args) = match Rest.find('"') {
			Some(I) => (&Rest[..I], Rest[I + 1..].trim_start()),
			None => (Rest, ""),
		};
		let Program = Program.trim();
		return if Program.is_empty() { Vec::new() } else { vec![CommandLine { program: Program.to_string(), args: Args.to_string() }] };
	}
	let mut Out = Vec::new();
	let mut Push = |End: usize| {
		let (Program, Args) = (&T[..End], T[End..].trim_start());
		Out.push(CommandLine { program: Program.to_string(), args: Args.to_string() });
	};
	let FirstEnd = T.find(char::is_whitespace).unwrap_or(T.len());
	Push(FirstEnd);
	if is_drive_path(&T[..FirstEnd]) {
		let mut At = FirstEnd;
		while let Some(Off) = T[At..].find(char::is_whitespace) {
			let Sp = At + Off;
			let Next = T[Sp..].find(|C: char| !C.is_whitespace()).map_or(T.len(), |N| Sp + N);
			if Next >= T.len() {
				break;
			}
			let End = T[Next..].find(char::is_whitespace).map_or(T.len(), |N| Next + N);
			if End > FirstEnd {
				Push(End);
			}
			At = Next;
		}
	}
	Out.dedup();
	Out

}

fn is_drive_path(S: &str) -> bool {

	let B = S.as_bytes();
	B.len() >= 3 && B[0].is_ascii_alphabetic() && B[1] == b':' && (B[2] == b'\\' || B[2] == b'/')

}

pub fn has_dir_part(Program: &str) -> bool {
	Program.contains(['\\', '/', ':'])
}

pub fn is_absolute(Program: &str) -> bool {
	is_drive_path(Program) || Program.starts_with("\\\\")
}

pub fn candidate_names(Program: &str) -> Vec<String> {

	let Name = Program.rsplit(['\\', '/']).next().unwrap_or(Program);
	let Ext = Name.rfind('.').map(|I| Name[I + 1..].to_ascii_lowercase());
	if Ext.as_deref().is_some_and(|E| EXEC_EXTS.contains(&E)) {
		return vec![Program.to_string()];
	}
	EXEC_EXTS.iter().map(|E| format!("{Program}.{E}")).collect()

}

pub fn app_paths_name(Program: &str) -> String {

	let Lower = Program.to_ascii_lowercase();
	if Lower.ends_with(".exe") { Program.to_string() } else { format!("{Program}.exe") }

}

pub fn expand_home(S: &str, Home: &str) -> Option<String> {

	let Rest = S.strip_prefix('~')?;
	if Home.is_empty() || !(Rest.is_empty() || Rest.starts_with(['\\', '/'])) {
		return None;
	}
	Some(format!("{}{Rest}", Home.trim_end_matches(['\\', '/'])))

}

pub fn expand_vars(S: &str, Lookup: &dyn Fn(&str) -> Option<String>) -> String {

	let mut Out = String::new();
	let mut Rest = S;
	while let Some(Start) = Rest.find('%') {
		Out.push_str(&Rest[..Start]);
		let After = &Rest[Start + 1..];
		match After.find('%') {
			Some(End) => {
				let Name = &After[..End];
				match Lookup(Name).filter(|_| !Name.is_empty()) {
					Some(V) => Out.push_str(&V),
					None => {
						Out.push('%');
						Out.push_str(Name);
						Out.push('%');
					}
				}
				Rest = &After[End + 1..];
			}
			None => {
				Out.push_str(&Rest[Start..]);
				Rest = "";
			}
		}
	}
	Out.push_str(Rest);
	Out

}

pub fn root_on_home_drive(S: &str, HomeDrive: &str) -> String {

	let Rooted = S.starts_with('\\') && !S.starts_with(r"\\");
	let Drive = HomeDrive.as_bytes();
	if Rooted && Drive.len() == 2 && Drive[0].is_ascii_alphabetic() && Drive[1] == b':' {
		format!("{HomeDrive}{S}")
	} else {
		S.to_string()
	}

}

pub fn tidy_typed_path(S: &str) -> String {

	let B = S.as_bytes();
	let Drive = B.len() >= 2 && B[0].is_ascii_alphabetic() && B[1] == b':' && !S[2..].starts_with("//");
	let Unc = (S.starts_with(r"\\") || S.starts_with("//")) && !S.contains("://");
	if !Drive && !Unc {
		return S.to_string();
	}
	let Flipped = S.replace('/', r"\");
	let (Head, Rest) = if Unc { (r"\\", &Flipped[2..]) } else { ("", Flipped.as_str()) };
	let mut Out = String::with_capacity(S.len());
	Out.push_str(Head);
	let mut LastSep = Unc;
	for C in Rest.chars() {
		if C == '\\' {
			if LastSep {
				continue;
			}
			LastSep = true;
		} else {
			LastSep = false;
		}
		Out.push(C);
	}
	if Drive {
		Out.replace_range(0..1, &Out[0..1].to_ascii_uppercase());
	}
	Out

}

#[cfg(test)]
mod tests {
	#[test]
	fn a_name_pattern_in_the_address_field_is_a_search() {

		assert!(super::is_name_pattern("*jpg"));
		assert!(super::is_name_pattern(" report?.docx "));
		assert!(!super::is_name_pattern("notepad *.txt"), "a command with a pattern argument stays a command");
		assert!(!super::is_name_pattern("Documents"), "a plain name is a place or a command");
		assert!(!super::is_name_pattern(r"C:\*.jpg"), "with a folder in it, it stays the path way");
		assert!(!super::is_name_pattern(r"\\?\C:\x"), "the long path prefix is no pattern");
		assert!(!super::is_name_pattern("https://example.com/?q=1"));
		assert!(!super::is_name_pattern(""));

	}

	#[test]
	fn an_address_is_launched_as_an_address() {

		for Url in ["https://github.com/example/foldwick", "https://foldwick.example", "ms-windows-store://downloadsandupdates", "ftp://host:21/DCIM"] {
			let L = launch(Path::new(Url));
			assert_eq!(L.dir, None, "{Url}");
			assert!(L.address, "{Url}");
		}
		let File = launch(Path::new("C:/Users/me/a.txt"));
		assert!(!File.address);
		assert_eq!(File.dir, Some(Path::new("C:/Users/me")));
		assert_eq!(launch(Path::new("a.txt")).dir, None);
		let Place = launch(Path::new("shell:AppsFolder"));
		assert!(!Place.address);
		assert_eq!(Place.dir, None);

	}
	#[test]
	fn a_tilde_at_the_start_is_the_users_folder() {

		let Home = r"C:\Users\ada";
		assert_eq!(super::expand_home("~", Home).as_deref(), Some(Home));
		assert_eq!(super::expand_home(r"~\Downloads", Home).as_deref(), Some(r"C:\Users\ada\Downloads"));
		assert_eq!(super::expand_home("~/Desktop", Home).as_deref(), Some(r"C:\Users\ada/Desktop"));
		assert_eq!(super::expand_home(r"~\", r"C:\Users\ada\").as_deref(), Some(r"C:\Users\ada\"));
		for T in ["~ada", r"C:\PROGRA~1", "x~", "~.txt"] {
			assert_eq!(super::expand_home(T, Home), None, "{T}");
		}
		assert_eq!(super::expand_home("~", ""), None);

	}

	use super::*;

	fn cl(P: &str, A: &str) -> CommandLine {
		CommandLine { program: P.into(), args: A.into() }
	}

	#[test]
	fn splits_the_first_word_from_the_arguments() {

		assert_eq!(split_command("cmd"), vec![cl("cmd", "")]);
		assert_eq!(split_command("  cmd /k dir  "), vec![cl("cmd", "/k dir")]);
		assert_eq!(split_command("powershell   -NoExit -Command \"ls\""), vec![cl("powershell", "-NoExit -Command \"ls\"")]);
		assert_eq!(split_command(""), vec![]);
		assert_eq!(split_command("   "), vec![]);

	}

	#[test]
	fn a_quoted_first_part_is_the_program() {

		assert_eq!(split_command(r#""C:\Program Files\Git\git.exe" status -s"#), vec![cl(r"C:\Program Files\Git\git.exe", "status -s")]);
		assert_eq!(split_command(r#""C:\a b\x.exe""#), vec![cl(r"C:\a b\x.exe", "")]);
		assert_eq!(split_command(r#""C:\a b\x.exe /s"#), vec![cl(r"C:\a b\x.exe /s", "")]);
		assert_eq!(split_command(r#""" arg"#), vec![]);
		assert_eq!(split_command(r#"cmd /c "echo hi""#), vec![cl("cmd", r#"/c "echo hi""#)]);

	}

	#[test]
	fn an_unquoted_full_path_with_spaces_gives_longer_readings_after_the_first_word() {

		let R = split_command(r"C:\Program Files\Git\git.exe status -s");
		assert_eq!(
			R,
			vec![
				cl(r"C:\Program", r"Files\Git\git.exe status -s"),
				cl(r"C:\Program Files\Git\git.exe", "status -s"),
				cl(r"C:\Program Files\Git\git.exe status", "-s"),
				cl(r"C:\Program Files\Git\git.exe status -s", ""),
			]
		);
		assert_eq!(split_command("my program here"), vec![cl("my", "program here")]);
		assert_eq!(split_command(r"tools\x.exe a b"), vec![cl(r"tools\x.exe", "a b")]);
		assert_eq!(split_command("C:\\a  b\\x.exe  /s").first(), Some(&cl("C:\\a", "b\\x.exe  /s")));
		assert!(split_command("C:\\a  b\\x.exe  /s").contains(&cl("C:\\a  b\\x.exe", "/s")));

	}

	#[test]
	fn candidate_file_names() {

		assert_eq!(candidate_names("cmd"), ["cmd.com", "cmd.exe", "cmd.bat", "cmd.cmd"]);
		assert_eq!(candidate_names("cmd.exe"), ["cmd.exe"]);
		assert_eq!(candidate_names("CMD.EXE"), ["CMD.EXE"]);
		assert_eq!(candidate_names("run.Bat"), ["run.Bat"]);
		assert_eq!(candidate_names(r"C:\a b\tool"), [r"C:\a b\tool.com", r"C:\a b\tool.exe", r"C:\a b\tool.bat", r"C:\a b\tool.cmd"]);
		assert_eq!(candidate_names("python3.11")[1], "python3.11.exe");
		assert_eq!(candidate_names(r"C:\v1.exe\tool")[1], r"C:\v1.exe\tool.exe");
		assert_eq!(candidate_names("notes.txt")[1], "notes.txt.exe");
		assert_eq!(app_paths_name("wt"), "wt.exe");
		assert_eq!(app_paths_name("Chrome.EXE"), "Chrome.EXE");

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn place_command_or_neither() {

		let Folder = PathBuf::from(r"D:\Work");
		let Exists = |P: &Path| P == Path::new(r"D:\Work") || P == Path::new(r"D:\Work\cmd") || P == Path::new(r"C:\Users\x");
		assert_eq!(decide(r"C:\Users\x", &[PathBuf::from(r"C:\Users\x")], &Exists), Intent::Place(PathBuf::from(r"C:\Users\x")));
		assert_eq!(decide("cmd", &[PathBuf::from("cmd"), Folder.join("cmd")], &Exists), Intent::Place(Folder.join("cmd")));
		assert_eq!(decide("cmd /k dir", &[PathBuf::from("cmd /k dir"), Folder.join("cmd /k dir")], &Exists), Intent::Command(vec![cl("cmd", "/k dir")]));
		assert_eq!(decide("wt", &[PathBuf::from("wt")], &|_| false), Intent::Command(vec![cl("wt", "")]));
		assert_eq!(decide("x", &[PathBuf::from("first"), PathBuf::from("second")], &|P| P == Path::new("second")), Intent::Place(PathBuf::from("second")));
		assert_eq!(decide("", &[], &Exists), Intent::Neither);
		assert_eq!(decide("   ", &[], &Exists), Intent::Neither);
		assert_eq!(decide("https://example.com/a b", &[], &Exists), Intent::Neither);
		assert_eq!(decide("HTTP://example.com", &[], &Exists), Intent::Neither);
		assert_eq!(decide("\"\"", &[], &Exists), Intent::Neither);

	}

	#[test]
	fn urls_are_told_from_paths() {

		assert!(looks_like_url("https://foldwick.example"));
		assert!(looks_like_url("ftp://host/dir"));
		assert!(looks_like_url("git+ssh://host/x y"));
		assert!(!looks_like_url(r"C:\a\b"));
		assert!(!looks_like_url("://x"));
		assert!(!looks_like_url("1http://x"));
		assert!(!looks_like_url("cmd /c echo ://"));

	}

	#[test]
	fn what_can_only_be_a_place() {

		for T in ["home", "Ana Sayfa", "shell:Downloads", "@proje", "@proje\\src", r"\\server\share", "//server/share", r"C:\Users\", "D:", "c:", "https://x.y", r#""C:\Program Files\""#, ""] {
			assert!(is_plain_place(T), "{T}");
		}
		for T in ["cmd", "cmd /k dir", r"C:\Windows", r"C:\Windows\notepad", "docs", "%USERPROFILE%", "..", r"..\x", "wt -d ."] {
			assert!(!is_plain_place(T), "{T}");
		}

	}

	#[test]
	fn a_command_whose_text_ends_with_a_separator_is_still_a_command() {

		for T in [r"explorer C:\Users\", r"cmd /k cd C:\", r"wt -d C:\", r"code .\", r"cmd /c dir C:/", r#"  wt -d "C:\a b\"  "#] {
			assert!(!is_plain_place(T), "{T}");
		}
		assert!(is_plain_place(r"  C:\Users\  "));
		assert!(is_plain_place(r#""C:\Program Files\""#));
		assert!(!is_plain_place(r#""C:\Program Files\" /s"#));
		assert_eq!(decide(r"cmd /k cd C:\", &[PathBuf::from(r"cmd /k cd C:\")], &|_| false), Intent::Command(vec![cl("cmd", r"/k cd C:\")]));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn lexical_normalising() {

		let N = |S: &str| normalize_lexical(Path::new(S));
		assert_eq!(N(r"C:\a\b\.."), PathBuf::from(r"C:\a"));
		assert_eq!(N(r"C:\a\.\b\..\c"), PathBuf::from(r"C:\a\c"));
		assert_eq!(N(r"C:\a\..\..\.."), PathBuf::from(r"C:\"));
		assert_eq!(N(r"..\x"), PathBuf::from(r"..\x"));
		assert_eq!(N(r"a\..\..\x"), PathBuf::from(r"..\x"));
		assert_eq!(N(r"a\.."), PathBuf::from("."));
		assert_eq!(N(r"\\server\share\a\..\b"), PathBuf::from(r"\\server\share\b"));
		assert_eq!(N(r"\\?\C:\a\..\b"), PathBuf::from(r"\\?\C:\a\..\b"));

	}

	#[test]
	fn variables_are_expanded_and_unknown_ones_stay() {

		let Lookup = |N: &str| (N == "WINDIR").then(|| r"C:\Windows".to_string());
		assert_eq!(expand_vars(r"%WINDIR%\system32\cmd.exe", &Lookup), r"C:\Windows\system32\cmd.exe");
		assert_eq!(expand_vars(r"%NOPE%\x", &Lookup), r"%NOPE%\x");
		assert_eq!(expand_vars("100% sure", &Lookup), "100% sure");
		assert_eq!(expand_vars("%%", &Lookup), "%%");
		assert_eq!(expand_vars("a%WINDIR", &Lookup), "a%WINDIR");

	}

	#[test]
	fn a_rooted_path_without_a_drive_goes_on_the_home_drive() {

		assert_eq!(root_on_home_drive(r"\Users\ada", "C:"), r"C:\Users\ada");
		assert_eq!(root_on_home_drive(r"\\nas\media", "C:"), r"\\nas\media");
		assert_eq!(root_on_home_drive(r"D:\Work", "C:"), r"D:\Work");
		assert_eq!(root_on_home_drive(r"work\notes", "C:"), r"work\notes");
		assert_eq!(root_on_home_drive(r"\Users\ada", ""), r"\Users\ada");
		assert_eq!(root_on_home_drive(r"\Users\ada", "CC"), r"\Users\ada");

	}

	#[test]
	fn dir_parts() {

		assert!(has_dir_part(r"tools\x.exe"));
		assert!(has_dir_part("C:x"));
		assert!(!has_dir_part("cmd"));
		assert!(is_absolute(r"C:\a"));
		assert!(is_absolute(r"\\s\a"));
		assert!(!is_absolute(r"tools\a"));

	}
}

#[cfg(test)]
mod tidy_tests {
	use super::tidy_typed_path as t;

	#[test]
	fn a_drive_path_is_written_as_explorer_writes_it() {

		assert_eq!(t("e:/"), r"E:\");
		assert_eq!(t("e:"), "E:");
		assert_eq!(t("e:/work//notes/"), r"E:\work\notes\");
		assert_eq!(t(r"c:\Users\me"), r"C:\Users\me");
		assert_eq!(t(r"C:\Users\\me"), r"C:\Users\me");

	}

	#[test]
	fn a_server_path_keeps_its_two_leading_backslashes() {

		assert_eq!(t("//nas/media/films"), r"\\nas\media\films");
		assert_eq!(t(r"\\nas\\media"), r"\\nas\media");
		assert_eq!(t(r"\\?\C:\long"), r"\\?\C:\long");

	}

	#[test]
	fn anything_else_is_left_alone() {
		for S in ["ftp://host/dir", "shell:Downloads", "notes", r"work\notes", "@docs/sub", "http://x.y/z", "c://odd"] {
			assert_eq!(t(S), S, "{S}");
		}
	}
}
