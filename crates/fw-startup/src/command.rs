pub const MAX_COMMAND_CHARS: usize = 32_767;

pub trait Files {
	fn is_file(&self, Path: &str) -> bool;
	fn exists(&self, Path: &str) -> bool;
	fn long_path(&self, Path: &str) -> String {
		Path.to_string()
	}
}

pub trait Environment {
	fn expand(&self, S: &str) -> String;
	fn search_dirs(&self) -> Vec<String>;
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SplitHow {
	Quoted,
	UnterminatedQuote,
	Candidate(usize),
	NotFound,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
	pub program: String,
	pub args: String,
	pub found: bool,
	pub how: SplitHow,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SplitError {
	Empty,
	TooLong,
}

fn is_ws(C: char) -> bool {
	matches!(C, ' ' | '\t' | '\r' | '\n')
}

fn has_dir_part(S: &str) -> bool {
	S.contains(['\\', '/', ':'])
}

fn last_part(S: &str) -> &str {
	S.rsplit(['\\', '/']).next().unwrap_or(S)
}

fn with_default_extension(Candidate: &str) -> String {

	let Last = last_part(Candidate);
	if Last.contains('.') { Candidate.to_string() } else { format!("{Candidate}.exe") }

}

fn join(Dir: &str, Name: &str) -> String {
	format!("{}\\{}", Dir.trim_end_matches(['\\', '/']), Name)
}

fn is_absolute(P: &str) -> bool {

	let B = P.as_bytes();
	(B.len() >= 3 && B[0].is_ascii_alphabetic() && B[1] == b':' && matches!(B[2], b'\\' | b'/')) || P.starts_with(r"\\")

}

fn resolve(Candidate: &str, Files: &dyn Files, Dirs: &mut Option<Vec<String>>, Env: &dyn Environment) -> Option<String> {

	if Candidate.is_empty() {
		return None;
	}
	let Name = with_default_extension(Candidate);
	if has_dir_part(&Name) {
		return (is_absolute(&Name) && Files.is_file(&Name)).then_some(Name);
	}
	let Dirs = Dirs.get_or_insert_with(|| Env.search_dirs());
	Dirs.iter().map(|D| join(D, &Name)).find(|P| is_absolute(P) && Files.is_file(P))

}

pub fn split_command(Command: &str, Files: &dyn Files, Env: &dyn Environment) -> Result<Split, SplitError> {

	let Command = Command.split('\0').next().unwrap_or("");
	if Command.len() > 4 * MAX_COMMAND_CHARS || Command.encode_utf16().count() > MAX_COMMAND_CHARS {
		return Err(SplitError::TooLong);
	}
	let S = Command.trim_matches(is_ws);
	if S.is_empty() {
		return Err(SplitError::Empty);
	}
	let mut Dirs: Option<Vec<String>> = None;

	if let Some(Rest) = S.strip_prefix('"') {
		let (Inner, Args, How) = match Rest.find('"') {
			Some(I) => (&Rest[..I], Rest[I + 1..].trim_matches(is_ws), SplitHow::Quoted),
			None => (Rest, "", SplitHow::UnterminatedQuote),
		};
		if Inner.trim_matches(is_ws).is_empty() {
			return Err(SplitError::Empty);
		}
		return Ok(match resolve(Inner, Files, &mut Dirs, Env) {
			Some(P) => Split { program: P, args: Args.to_string(), found: true, how: How },
			None => Split { program: Inner.to_string(), args: Args.to_string(), found: false, how: How },
		});
	}

	let mut Ends: Vec<usize> = Vec::new();
	let mut PrevWs = false;
	for (I, C) in S.char_indices() {
		let Ws = is_ws(C);
		if Ws && !PrevWs {
			Ends.push(I);
			if Ends.len() >= 32usize - 1 {
				break;
			}
		}
		PrevWs = Ws;
	}
	Ends.push(S.len());
	Ends.dedup();
	for (N, &End) in Ends.iter().enumerate() {
		if let Some(P) = resolve(&S[..End], Files, &mut Dirs, Env) {
			return Ok(Split { program: P, args: S[End..].trim_start_matches(is_ws).to_string(), found: true, how: SplitHow::Candidate(N) });
		}
	}
	let First = Ends[0];
	Ok(Split { program: S[..First].to_string(), args: S[First..].trim_start_matches(is_ws).to_string(), found: false, how: SplitHow::NotFound })

}

pub fn expand_with(S: &str, Lookup: &dyn Fn(&str) -> Option<String>) -> String {

	let mut Out = String::with_capacity(S.len());
	let mut Rest = S;
	while let Some(I) = Rest.find('%') {
		Out.push_str(&Rest[..I]);
		let After = &Rest[I + 1..];
		match After.find('%') {
			Some(J) => {
				let Name = &After[..J];
				match if Name.is_empty() { None } else { Lookup(Name) } {
					Some(V) => Out.push_str(&V),
					None => {
						Out.push('%');
						Out.push_str(Name);
						Out.push('%');
					}
				}
				Rest = &After[J + 1..];
			}
			None => {
				Out.push('%');
				Rest = After;
			}
		}
	}
	Out.push_str(Rest);
	Out

}

pub fn path_key(P: &str) -> String {

	let mut S = P.trim().replace('/', "\\");
	if let Some(R) = S.strip_prefix(r"\\?\") {
		S = R.to_string();
	}
	let Unc = S.starts_with(r"\\");
	let mut Out = String::with_capacity(S.len());
	let mut PrevSep = false;
	for C in S.chars() {
		let Sep = C == '\\';
		if Sep && PrevSep && !(Unc && Out.len() == 1) {
			continue;
		}
		Out.push(C);
		PrevSep = Sep;
	}
	while Out.len() > 3 && Out.ends_with('\\') {
		Out.pop();
	}
	Out.to_lowercase()

}

const GENERIC_HOSTS: &[&str] = &[
	"rundll32.exe",
	"cmd.exe",
	"powershell.exe",
	"pwsh.exe",
	"wscript.exe",
	"cscript.exe",
	"mshta.exe",
	"regsvr32.exe",
	"msiexec.exe",
	"explorer.exe",
	"conhost.exe",
	"schtasks.exe",
	"reg.exe",
	"wmic.exe",
	"java.exe",
	"javaw.exe",
	"node.exe",
	"python.exe",
	"pythonw.exe",
	"dllhost.exe",
	"svchost.exe",
];

pub fn running_check_is_meaningful(Program: &str) -> bool {

	let Name = last_part(Program).to_lowercase();
	Name.ends_with(".exe") && !GENERIC_HOSTS.contains(&Name.as_str())

}

pub fn file_name_lower(Program: &str) -> String {
	last_part(Program.trim_end_matches(['\\', '/'])).to_lowercase()
}

#[cfg(test)]
pub(crate) mod fakes {
	use super::*;
	use std::collections::HashSet;

	#[derive(Default)]
	pub struct FakeFiles {
		pub files: HashSet<String>,
		pub dirs: HashSet<String>,
		pub probes: std::cell::Cell<usize>,
	}

	impl FakeFiles {
		pub fn with(Files: &[&str]) -> FakeFiles {
			FakeFiles { files: Files.iter().map(|F| path_key(F)).collect(), ..Default::default() }
		}
	}

	impl Files for FakeFiles {
		fn is_file(&self, Path: &str) -> bool {

			self.probes.set(self.probes.get() + 1);
			self.files.contains(&path_key(Path))

		}
		fn exists(&self, Path: &str) -> bool {
			self.is_file(Path) || self.dirs.contains(&path_key(Path))
		}
	}

	pub struct FakeEnv {
		pub vars: Vec<(String, String)>,
		pub dirs: Vec<String>,
	}

	impl FakeEnv {
		pub fn standard() -> FakeEnv {
			FakeEnv {
				vars: vec![
					("ProgramFiles".into(), r"C:\Program Files".into()),
					("SystemRoot".into(), r"C:\WINDOWS".into()),
					("APPDATA".into(), r"C:\Users\u\AppData\Roaming".into()),
				],
				dirs: vec![r"C:\WINDOWS\system32".into(), r"C:\WINDOWS".into(), r"C:\Tools".into()],
			}
		}
	}

	impl Environment for FakeEnv {
		fn expand(&self, S: &str) -> String {
			expand_with(S, &|Name| self.vars.iter().find(|(K, _)| K.eq_ignore_ascii_case(Name)).map(|(_, V)| V.clone()))
		}
		fn search_dirs(&self) -> Vec<String> {
			self.dirs.clone()
		}
	}
}

#[cfg(test)]
mod tests {
	use super::fakes::*;
	use super::*;

	fn split(Cmd: &str, Files: &[&str]) -> Result<Split, SplitError> {
		split_command(Cmd, &FakeFiles::with(Files), &FakeEnv::standard())
	}

	#[test]
	fn a_quoted_program_with_arguments() {

		let S = split(r#""C:\Program Files\App\app.exe" --minimized /x"#, &[r"C:\Program Files\App\app.exe"]).unwrap();
		assert_eq!(S.program, r"C:\Program Files\App\app.exe");
		assert_eq!(S.args, "--minimized /x");
		assert!(S.found);
		assert_eq!(S.how, SplitHow::Quoted);

	}

	#[test]
	fn a_quoted_program_followed_at_once_by_its_arguments() {

		let S = split(r#""C:\a\b.exe"/s"#, &[r"C:\a\b.exe"]).unwrap();
		assert_eq!((S.program.as_str(), S.args.as_str()), (r"C:\a\b.exe", "/s"));

	}

	#[test]
	fn an_unquoted_path_with_spaces_is_found_by_trying_the_candidates() {

		let S = split(r"C:\Program Files\App\app.exe -x -y", &[r"C:\Program Files\App\app.exe"]).unwrap();
		assert_eq!(S.program, r"C:\Program Files\App\app.exe");
		assert_eq!(S.args, "-x -y");
		assert_eq!(S.how, SplitHow::Candidate(1), "C:\\Program(.exe) was candidate 0, the whole path is candidate 1");

	}

	#[test]
	fn several_spaces_in_a_path_take_several_candidates() {

		let P = r"C:\Program Files\Sub Dir\prog name.exe";
		let S = split(&format!("{P} a b"), &[P]).unwrap();
		assert_eq!(S.program, P);
		assert_eq!(S.args, "a b");
		assert_eq!(S.how, SplitHow::Candidate(3));

	}

	#[test]
	fn createprocess_takes_the_shortest_candidate_that_is_a_file() {

		let S = split(r"C:\Program Files\App\app.exe", &[r"C:\Program.exe", r"C:\Program Files\App\app.exe"]).unwrap();
		assert_eq!(S.program, r"C:\Program.exe");
		assert_eq!(S.args, r"Files\App\app.exe");
		assert_eq!(S.how, SplitHow::Candidate(0));

	}

	#[test]
	fn exe_is_added_to_a_candidate_without_an_extension() {

		let S = split(r"C:\Tools\tool /s", &[r"C:\Tools\tool.exe"]).unwrap();
		assert_eq!((S.program.as_str(), S.args.as_str()), (r"C:\Tools\tool.exe", "/s"));
		let S = split(r#""C:\Tools\tool" /s"#, &[r"C:\Tools\tool.exe"]).unwrap();
		assert_eq!(S.program, r"C:\Tools\tool.exe");
		let S = split(r"C:\Tools\tool.txt", &[r"C:\Tools\tool.txt.exe"]).unwrap();
		assert!(!S.found);

	}

	#[test]
	fn a_name_without_a_folder_is_looked_for_in_the_search_folders_in_order() {

		let S = split(r"rundll32.exe shell32.dll,Control_RunDLL", &[r"C:\WINDOWS\system32\rundll32.exe", r"C:\Tools\rundll32.exe"]).unwrap();
		assert_eq!(S.program, r"C:\WINDOWS\system32\rundll32.exe");
		assert_eq!(S.args, "shell32.dll,Control_RunDLL");
		let S = split("ctfmon", &[r"C:\Tools\ctfmon.exe"]).unwrap();
		assert_eq!(S.program, r"C:\Tools\ctfmon.exe");
		assert_eq!(S.args, "");

	}

	#[test]
	fn rundll32_lines() {

		let Rd = r"C:\WINDOWS\system32\rundll32.exe";
		let S = split(&format!(r#"{Rd} C:\WINDOWS\system32\mshtml.dll,PrintHTML "%1""#), &[Rd]).unwrap();
		assert_eq!(S.program, Rd);
		assert_eq!(S.args, r#"C:\WINDOWS\system32\mshtml.dll,PrintHTML "%1""#);
		let S = split(&format!(r#""{Rd}" "C:\Program Files\X\x.dll",Start"#), &[Rd]).unwrap();
		assert_eq!(S.program, Rd);
		assert_eq!(S.args, r#""C:\Program Files\X\x.dll",Start"#);

	}

	#[test]
	fn a_program_that_is_not_there_is_reported_as_the_first_token() {

		let S = split(r"C:\Gone\app.exe -x -y", &[]).unwrap();
		assert!(!S.found);
		assert_eq!(S.how, SplitHow::NotFound);
		assert_eq!(S.program, r"C:\Gone\app.exe");
		assert_eq!(S.args, "-x -y");
		let S = split(r#""C:\Gone\app.exe" -x"#, &[]).unwrap();
		assert!(!S.found);
		assert_eq!((S.program.as_str(), S.args.as_str()), (r"C:\Gone\app.exe", "-x"));

	}

	#[test]
	fn white_space_inside_quotes_belongs_to_the_file_name() {

		let S = split(r#"" C:\a.exe" x"#, &[r"C:\a.exe"]).unwrap();
		assert!(!S.found, "{S:?}");
		assert_eq!(split(r#""  ""#, &[]), Err(SplitError::Empty));
		assert!(split(r"   C:\a.exe", &[r"C:\a.exe"]).unwrap().found);

	}

	#[test]
	fn a_program_with_a_relative_folder_part_is_not_found() {

		let OnDisk = [r"sub\x.exe", r"\x.exe", "C:x.exe", "./x.exe", r"..\x.exe", r"C:\WINDOWS\system32\sub\x.exe"];
		for Line in [r"sub\x.exe", r"\x.exe", "C:x.exe", "./x.exe", r"..\x.exe", r#""sub\x.exe" /s"#] {
			assert!(!split(Line, &OnDisk).unwrap().found, "{Line}");
		}
		assert!(split(r"\\srv\share\x.exe", &[r"\\srv\share\x.exe"]).unwrap().found);
		let Env = FakeEnv { vars: vec![], dirs: vec![".".into(), r"C:\Tools".into()] };
		let F = FakeFiles::with(&[r".\t.exe", r"C:\Tools\t.exe"]);
		assert_eq!(split_command("t", &F, &Env).unwrap().program, r"C:\Tools\t.exe");

	}

	#[test]
	fn a_path_with_around_the_candidate_limit_of_white_space_runs_is_still_found_whole() {
		for Runs in [32usize - 2, 32usize - 1, 32usize, 32usize + 1, 32usize + 40] {
			let P = format!(r"C:\{}\app.exe", vec!["d"; Runs + 1].join(" "));
			let S = split(&P, &[&P]).unwrap_or_else(|E| panic!("{Runs}: {E:?}"));
			assert!(S.found, "{Runs} runs of white space inside the path");
			assert_eq!((S.program.as_str(), S.args.as_str()), (P.as_str(), ""));
		}
	}

	#[test]
	fn a_folder_is_not_a_program() {

		let mut F = FakeFiles::default();
		F.dirs.insert(path_key(r"C:\Tools\thing.exe"));
		let S = split_command(r"C:\Tools\thing.exe", &F, &FakeEnv::standard()).unwrap();
		assert!(!S.found);

	}

	#[test]
	fn an_unclosed_quote_takes_the_rest_as_the_program() {

		let S = split(r#""C:\Program Files\App\app.exe --x"#, &[]).unwrap();
		assert_eq!(S.how, SplitHow::UnterminatedQuote);
		assert_eq!(S.program, r"C:\Program Files\App\app.exe --x");
		assert_eq!(S.args, "");
		assert!(!S.found);

	}

	#[test]
	fn variables_are_expanded_by_the_environment_trait_before_the_split() {

		let Env = FakeEnv::standard();
		let Files = FakeFiles::with(&[r"C:\Program Files\Foo\foo.exe"]);
		let Expanded = Env.expand(r#""%ProgramFiles%\Foo\foo.exe" -s %UNKNOWN%"#);
		assert_eq!(Expanded, r#""C:\Program Files\Foo\foo.exe" -s %UNKNOWN%"#, "unknown variables stay as written");
		let S = split_command(&Expanded, &Files, &Env).unwrap();
		assert_eq!(S.program, r"C:\Program Files\Foo\foo.exe");
		assert_eq!(S.args, "-s %UNKNOWN%");
		assert_eq!(Env.expand("%systemroot%\\x"), r"C:\WINDOWS\x");

	}

	#[test]
	fn no_program_at_all() {
		for Cmd in ["", "   ", "\t\r\n", "\"\"", "\"   \"", "\"", "\0", "\0C:\\a.exe"] {
			assert_eq!(split(Cmd, &[]), Err(SplitError::Empty), "{Cmd:?}");
		}
	}

	#[test]
	fn an_embedded_nul_ends_the_line() {

		let S = split("C:\\a.exe\0 --evil", &[r"C:\a.exe"]).unwrap();
		assert_eq!(S.program, r"C:\a.exe");
		assert_eq!(S.args, "", "what follows the NUL is not part of the command");
		let S = split("\"C:\\a b.exe\0\" x", &[]).unwrap();
		assert!(!S.args.contains("x"));

	}

	#[test]
	fn a_line_longer_than_createprocess_takes_is_refused_without_probing_the_disk() {

		let Files = FakeFiles::default();
		let Long = format!("C:\\{}.exe", "a".repeat(40_000));
		assert_eq!(split_command(&Long, &Files, &FakeEnv::standard()), Err(SplitError::TooLong));
		let WideBytesMany = "𝄞".repeat(20_000);
		assert_eq!(split_command(&WideBytesMany, &Files, &FakeEnv::standard()), Err(SplitError::TooLong));
		assert_eq!(Files.probes.get(), 0);
		let Wide = "é".repeat(20_000);
		assert!(split_command(&Wide, &FakeFiles::default(), &FakeEnv::standard()).is_ok());

	}

	#[test]
	fn thousands_of_spaces_cost_a_bounded_number_of_probes() {

		let Files = FakeFiles::default();
		let Hostile = "a ".repeat(15_000);
		let S = split_command(&Hostile, &Files, &FakeEnv::standard()).unwrap();
		assert!(!S.found);
		assert_eq!(S.program, "a");
		assert!(Files.probes.get() <= 32usize * 3, "{} probes", Files.probes.get());

	}

	#[test]
	fn the_longest_legal_line_still_splits() {

		let Files = FakeFiles::default();
		let Line = format!("C:\\a.exe {}", "x".repeat(MAX_COMMAND_CHARS - 10));
		let S = split_command(&Line, &Files, &FakeEnv::standard()).unwrap();
		assert_eq!(S.program, r"C:\a.exe");

	}

	#[test]
	fn white_space_around_and_between_is_not_part_of_the_pieces() {

		let S = split("   \"C:\\a.exe\"   \t -x  ", &[r"C:\a.exe"]).unwrap();
		assert_eq!((S.program.as_str(), S.args.as_str()), (r"C:\a.exe", "-x"));

	}

	#[test]
	fn expansion_leaves_what_it_does_not_know_and_odd_percent_signs_alone() {

		let Lookup = |N: &str| (N.eq_ignore_ascii_case("a")).then(|| "X".to_string());
		assert_eq!(expand_with("%a%%A%", &Lookup), "XX");
		assert_eq!(expand_with("%b% %a%", &Lookup), "%b% X");
		assert_eq!(expand_with("100%", &Lookup), "100%");
		assert_eq!(expand_with("%%", &Lookup), "%%");
		assert_eq!(expand_with("50% of %a% and 5%", &Lookup), "50% of %a% and 5%");
		assert_eq!(expand_with("", &Lookup), "");
		let Again = |N: &str| (N == "a").then(|| "%a%".to_string());
		assert_eq!(expand_with("%a%", &Again), "%a%");
		assert_eq!(expand_with(&"%".repeat(1_000_000), &Lookup).len(), 1_000_000);

	}

	#[test]
	fn path_keys_compare_spellings() {

		assert_eq!(path_key(r"C:\Program Files\A\"), path_key(r"c:/program files//a"));
		assert_eq!(path_key(r"\\?\C:\X\y.EXE"), path_key(r"c:\x\y.exe"));
		assert_ne!(path_key(r"C:\x\y.exe"), path_key(r"C:\x\z.exe"));
		assert_eq!(path_key(r"\\server\share\f"), r"\\server\share\f");
		assert_eq!(path_key("C:\\"), "c:\\");

	}

	#[test]
	fn the_running_check_is_meaningful_for_ordinary_programs_only() {

		assert!(running_check_is_meaningful(r"C:\Program Files\Discord\Update.exe"));
		assert!(!running_check_is_meaningful(r"C:\WINDOWS\system32\RunDLL32.EXE"));
		assert!(!running_check_is_meaningful(r"C:\x\start.bat"));
		assert!(!running_check_is_meaningful(r"C:\x\a.lnk"));
		assert!(!running_check_is_meaningful(""));
		assert_eq!(file_name_lower(r"C:\X\CtfMon.EXE"), "ctfmon.exe");

	}
}
