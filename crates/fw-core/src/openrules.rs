use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenRule {
	pub exts: Vec<String>,
	pub programs: Vec<String>,
	pub double_click: bool,
	pub only_these: bool,
}

impl Default for OpenRule {
	fn default() -> Self {
		OpenRule { exts: Vec::new(), programs: Vec::new(), double_click: true, only_these: false }
	}
}

pub fn clean_ext(Raw: &str) -> Option<String> {

	let E = Raw.trim().trim_start_matches(['*', '.']).to_lowercase();
	let IsOk = !E.is_empty() && E.len() <= 32 && !E.chars().any(|C| C.is_whitespace() || matches!(C, '.' | '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | ','));
	IsOk.then_some(E)

}

pub fn parse_exts(Text: &str) -> Result<Vec<String>, String> {

	let mut Out: Vec<String> = Vec::new();
	for Piece in Text.split([',', ';', ' ', '\t', '\n']).map(str::trim).filter(|P| !P.is_empty()) {
		let E = clean_ext(Piece).ok_or_else(|| Piece.to_string())?;
		if !Out.contains(&E) {
			Out.push(E);
		}
	}
	Ok(Out)

}

pub fn type_ext(path: &Path) -> Option<String> {

	let Name = path.file_name()?.to_string_lossy();
	let (_, Ext) = Name.rsplit_once('.')?;
	(!Ext.is_empty()).then(|| Ext.to_string())

}

pub fn ext_of(path: &Path) -> Option<String> {
	clean_ext(&type_ext(path)?)
}

pub fn rule_for<'a>(Rules: &'a [OpenRule], Ext: &str) -> Option<&'a OpenRule> {

	let Ext = Ext.to_lowercase();
	Rules.iter().find(|R| R.exts.iter().any(|E| *E == Ext))

}

pub fn programs_for<'a>(Rules: &'a [OpenRule], Ext: &str) -> &'a [String] {
	rule_for(Rules, Ext).map_or(&[], |R| R.programs.as_slice())
}

pub fn default_program<'a>(Rules: &'a [OpenRule], Ext: &str) -> Option<&'a str> {
	rule_for(Rules, Ext).filter(|R| R.double_click).and_then(|R| R.programs.first()).map(String::as_str)
}

pub fn only_these(Rules: &[OpenRule], Ext: &str) -> bool {
	rule_for(Rules, Ext).is_some_and(|R| R.only_these && !R.programs.is_empty())
}

pub fn taken(Rules: &[OpenRule], Except: Option<usize>, Exts: &[String]) -> Vec<String> {
	Exts.iter().filter(|E| Rules.iter().enumerate().any(|(I, R)| Some(I) != Except && R.exts.contains(E))).cloned().collect()
}

pub fn clean_program(Raw: &str) -> Option<String> {

	let P = Raw.trim().trim_matches('"').trim();
	(!P.is_empty()).then(|| P.to_string())

}

pub fn program_label(path: &str) -> String {

	let Stem = Path::new(path).file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default();
	if Stem.is_empty() { path.to_string() } else { Stem }

}

pub fn runs_by_itself(Ext: &str) -> bool {
	matches!(Ext.to_lowercase().as_str(), "exe" | "com" | "bat" | "cmd" | "msi" | "scr" | "lnk" | "ps1" | "vbs" | "appref-ms")
}

pub fn new_rule(Exts: Vec<String>) -> OpenRule {

	let DoubleClick = !Exts.iter().any(|E| runs_by_itself(E));
	OpenRule { exts: Exts, programs: Vec::new(), double_click: DoubleClick, only_these: false }

}

pub fn moved<T: Clone>(List: &[T], Ix: usize, By: i32) -> Vec<T> {

	let mut Out = List.to_vec();
	if Ix >= Out.len() {
		return Out;
	}
	let To = (Ix as i64 + i64::from(By)).clamp(0, Out.len() as i64 - 1) as usize;
	let Item = Out.remove(Ix);
	Out.insert(To, Item);
	Out

}

pub fn exts_line(Rule: &OpenRule) -> String {
	Rule.exts.iter().map(|E| format!(".{E}")).collect::<Vec<_>>().join(", ")
}

pub fn file_argument(File: &Path) -> String {

	let S = File.to_string_lossy();
	if S.ends_with('\\') { format!("\"{S}\\\"") } else { format!("\"{S}\"") }

}

#[cfg(test)]
mod tests {
	use super::*;

	fn rule(Exts: &[&str], Programs: &[&str], DoubleClick: bool) -> OpenRule {
		OpenRule { exts: Exts.iter().map(|S| S.to_string()).collect(), programs: Programs.iter().map(|S| S.to_string()).collect(), double_click: DoubleClick, only_these: false }
	}

	#[test]
	fn an_extension_is_kept_without_its_dot_and_in_lower_case() {

		assert_eq!(clean_ext(".DLL"), Some("dll".into()));
		assert_eq!(clean_ext("  js "), Some("js".into()));
		assert_eq!(clean_ext("*.sys"), Some("sys".into()));
		assert_eq!(clean_ext("7z"), Some("7z".into()));
		assert_eq!(clean_ext("appref-ms"), Some("appref-ms".into()));
		for Bad in ["", ".", "  ", "a b", "tar.gz", r"c:\x", "a/b", "a*", "x?", "\"dll\""] {
			assert_eq!(clean_ext(Bad), None, "{Bad:?}");
		}
		assert_eq!(clean_ext(&"x".repeat(33)), None, "no extension is that long");

	}

	#[test]
	fn what_the_user_types_is_read_as_a_list_of_extensions() {

		assert_eq!(parse_exts("dll, .exe; *.sys  js"), Ok(vec!["dll".into(), "exe".into(), "sys".into(), "js".into()]));
		assert_eq!(parse_exts("DLL, dll, .Dll"), Ok(vec!["dll".into()]), "each once");
		assert_eq!(parse_exts("   "), Ok(Vec::new()));
		assert_eq!(parse_exts("dll, tar.gz"), Err("tar.gz".into()), "the piece that is no extension is named");
		assert_eq!(parse_exts(r"C:\x"), Err(r"C:\x".into()));

	}

	#[test]
	fn a_dotfile_name_is_its_own_extension() {

		assert_eq!(ext_of(Path::new(".gitignore")), Some("gitignore".into()));
		assert_eq!(ext_of(Path::new(".GITIGNORE")), Some("gitignore".into()));
		assert_eq!(ext_of(Path::new(".env.local")), Some("local".into()));
		assert_eq!(ext_of(Path::new("README")), None);
		assert_eq!(ext_of(Path::new(".")), None);
		assert_eq!(ext_of(Path::new("..")), None);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_files_extension() {

		assert_eq!(ext_of(Path::new(r"C:\a\Lib.DLL")), Some("dll".into()));
		assert_eq!(ext_of(Path::new(r"C:\a\arşiv.tar.gz")), Some("gz".into()));
		assert_eq!(ext_of(Path::new(r"C:\a\README")), None);
		assert_eq!(ext_of(Path::new("a/.gitignore")).as_deref(), Some("gitignore"), "Windows' type of such a name (issue 6187)");
		assert_eq!(ext_of(Path::new("a/name.")), None);
		assert_eq!(ext_of(Path::new(r"C:\a\.gitignore")), Some("gitignore".into()));

	}

	#[test]
	fn the_first_list_that_names_an_extension_is_its_list() {

		let Rules = [rule(&["dll", "sys"], &[r"C:\t\dnSpy.exe", r"C:\t\ghidraRun.bat"], true), rule(&["js"], &[r"C:\t\codium.exe"], true), rule(&["dll"], &[r"C:\never.exe"], true)];
		assert_eq!(programs_for(&Rules, "dll"), [r"C:\t\dnSpy.exe".to_string(), r"C:\t\ghidraRun.bat".to_string()]);
		assert_eq!(programs_for(&Rules, "DLL").len(), 2, "cases are not told apart");
		assert_eq!(programs_for(&Rules, "sys").len(), 2);
		assert_eq!(default_program(&Rules, "js"), Some(r"C:\t\codium.exe"));
		assert!(programs_for(&Rules, "txt").is_empty());
		assert_eq!(default_program(&Rules, "txt"), None);
		assert_eq!(default_program(&[], "dll"), None);

	}

	#[test]
	fn a_list_can_be_all_that_open_with_shows() {

		let mut Rules = vec![rule(&["wav", "mp4"], &[r"C:\VLC\vlc.exe"], true), rule(&["txt"], &[], true)];
		assert!(!only_these(&Rules, "wav"), "off until asked for");
		Rules.iter_mut().for_each(|R| R.only_these = true);
		assert!(only_these(&Rules, "wav") && only_these(&Rules, "MP4"));
		assert!(!only_these(&Rules, "txt"), "a list without a program hides nothing");
		assert!(!only_these(&Rules, "png"), "a type without a list");

	}

	#[test]
	fn a_list_can_leave_the_double_click_to_windows() {

		let Rules = [rule(&["exe"], &[r"C:\t\ghidraRun.bat"], false), rule(&["bin"], &[], true)];
		assert_eq!(default_program(&Rules, "exe"), None, "a double click still runs the program");
		assert_eq!(programs_for(&Rules, "exe").len(), 1, "and the tool is offered under Open with");
		assert_eq!(default_program(&Rules, "bin"), None, "a list without programs opens nothing");
		assert!(!new_rule(vec!["exe".into()]).double_click);
		assert!(!new_rule(vec!["txt".into(), "bat".into()]).double_click);
		assert!(new_rule(vec!["dll".into(), "js".into()]).double_click);
		assert!(runs_by_itself("EXE") && runs_by_itself("lnk") && !runs_by_itself("dll") && !runs_by_itself(""));
		assert!(OpenRule::default().double_click, "a list read from a file without the key");

	}

	#[test]
	fn an_extension_belongs_to_one_list() {

		let Rules = [rule(&["dll", "sys"], &[], true), rule(&["js"], &[], true)];
		let Typed: Vec<String> = vec!["js".into(), "ts".into(), "dll".into()];
		assert_eq!(taken(&Rules, None, &Typed), ["js".to_string(), "dll".to_string()]);
		assert_eq!(taken(&Rules, Some(1), &Typed), ["dll".to_string()], "its own extensions are not taken from the list being changed");
		assert!(taken(&Rules, Some(0), &["dll".into(), "sys".into(), "bin".into()]).is_empty());
		assert!(taken(&[], None, &Typed).is_empty());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_programs_path_and_name() {

		assert_eq!(clean_program(r#"  "C:\Program Files\dnSpy\dnSpy.exe"  "#), Some(r"C:\Program Files\dnSpy\dnSpy.exe".into()));
		assert_eq!(clean_program(r"C:\t\x.exe"), Some(r"C:\t\x.exe".into()));
		assert_eq!(clean_program("  \"\"  "), None);
		assert_eq!(clean_program(""), None);
		assert_eq!(program_label(r"C:\Program Files\dnSpy\dnSpy.exe"), "dnSpy");
		assert_eq!(program_label(r"C:\ghidra\ghidraRun.bat"), "ghidraRun");
		assert_eq!(program_label("notepad"), "notepad");
		assert_eq!(program_label(""), "");

	}

	#[test]
	fn a_program_moves_one_place_and_stays_at_an_end() {

		let L = ["a", "b", "c"];
		assert_eq!(moved(&L, 2, -1), ["a", "c", "b"]);
		assert_eq!(moved(&L, 0, 1), ["b", "a", "c"]);
		assert_eq!(moved(&L, 0, -1), L, "the first stays first");
		assert_eq!(moved(&L, 2, 1), L, "the last stays last");
		assert_eq!(moved(&L, 2, -9), ["c", "a", "b"], "a long way is the end");
		assert_eq!(moved(&L, 7, -1), L, "an index that is not there changes nothing");
		assert_eq!(moved::<&str>(&[], 0, 1), Vec::<&str>::new());

	}

	#[test]
	fn the_file_is_handed_to_the_program_in_quotes() {

		assert_eq!(file_argument(Path::new(r"C:\my files\a b.dll")), r#""C:\my files\a b.dll""#);
		assert_eq!(file_argument(Path::new(r"D:\")), r#""D:\\""#, "a closing backslash does not swallow the quote");
		assert_eq!(exts_line(&rule(&["dll", "sys"], &[], true)), ".dll, .sys");
		assert_eq!(exts_line(&rule(&[], &[], true)), "");

	}

	#[test]
	fn a_list_survives_the_settings_file() {

		let R = rule(&["dll"], &[r"C:\t\dnSpy.exe"], false);
		let Text = serde_json::to_string(&R).unwrap();
		assert_eq!(serde_json::from_str::<OpenRule>(&Text).unwrap(), R);
		let ByHand: OpenRule = serde_json::from_str(r#"{"exts":["js"],"programs":["C:\\x.exe"]}"#).unwrap();
		assert!(ByHand.double_click);

	}
}
