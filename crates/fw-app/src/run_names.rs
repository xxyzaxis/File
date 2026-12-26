use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const REMEMBER: Duration = Duration::from_secs(300);

pub fn is_bare_name(Q: &str) -> bool {

	let N = Q.chars().count();
	(2..=64).contains(&N) && Q.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && Q.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) && !Q.ends_with('.')

}

pub fn app_file_stem(Id: &str) -> Option<String> {

	let File = Id.rsplit(['\\', '/']).next()?;
	let Lower = File.to_lowercase();
	let Stem = Lower.strip_suffix(".exe")?;
	(Id.contains(['\\', '/']) && !Stem.is_empty()).then(|| Stem.to_string())

}

pub fn known_names(Id: &str) -> &'static [&'static str] {
	if Id.eq_ignore_ascii_case("Microsoft.Windows.RemoteDesktop") { &["mstsc", "rdp"] } else { &[] }
}

pub fn stem_of(Q: &str) -> String {

	let Lower = Q.to_ascii_lowercase();
	Lower.strip_suffix(".exe").unwrap_or(&Lower).to_string()

}

static MEMO: Mutex<Option<HashMap<String, (Instant, Option<PathBuf>)>>> = Mutex::new(None);

pub fn resolve(Q: &str) -> Option<PathBuf> {

	let Q = Q.trim();
	if !is_bare_name(Q) {
		return None;
	}
	let Key = Q.to_ascii_lowercase();
	if let Some((At, Found)) = MEMO.lock().unwrap_or_else(|P| P.into_inner()).as_ref().and_then(|M| M.get(&Key).cloned())
		&& At.elapsed() < REMEMBER
	{
		return Found;
	}
	let Found = look(Q);
	let mut Memo = MEMO.lock().unwrap_or_else(|P| P.into_inner());
	let Map = Memo.get_or_insert_with(HashMap::new);
	if Map.len() >= 256usize {
		Map.clear();
	}
	Map.insert(Key, (Instant::now(), Found.clone()));
	Found

}

fn look(Name: &str) -> Option<PathBuf> {

	let Lower = Name.to_ascii_lowercase();
	if Lower.ends_with(".msc") || Lower.ends_with(".cpl") {
		return fw_win::runfind::search_dirs().into_iter().take(2).map(|D| D.join(Name)).find(|P| fw_win::runfind::is_program_file(P));
	}
	let Line = fw_core::addrcmd::CommandLine { program: Name.to_string(), args: String::new() };
	fw_win::runfind::find(&[Line], Path::new("")).map(|F| F.exe)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_a_bare_name_is_a_name() {

		for Yes in ["cmd", "dxdiag", "services.msc", "appwiz.cpl", "python3.11", "wt", "7z", "my-tool_2"] {
			assert!(is_bare_name(Yes), "{Yes}");
		}
		for No in ["", "c", "cmd /c del x", "cmd.exe /k", r"C:\Windows\cmd.exe", "..\\cmd", "tools/x", "\"cmd\"", "cmd|more", "a b", "*.exe", "cmd.", ".cmd", "çmd", &"x".repeat(65), "http://x", "a&b", "%comspec%"] {
			assert!(!is_bare_name(No), "{No:?}");
		}

	}

	#[test]
	fn the_program_of_a_classic_app_is_read_from_its_id() {

		assert_eq!(app_file_stem(r"{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}\cmd.exe").as_deref(), Some("cmd"));
		assert_eq!(app_file_stem(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\PowerShell.exe").as_deref(), Some("powershell"));
		assert_eq!(app_file_stem(r"C:\Program Files\Mozilla Firefox\firefox.exe").as_deref(), Some("firefox"));
		assert_eq!(app_file_stem("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), None);
		assert_eq!(app_file_stem(r"{GUID}\readme.txt"), None);
		assert_eq!(app_file_stem("cmd.exe"), None);
		assert_eq!(app_file_stem(r"{GUID}\.exe"), None);

	}

	#[test]
	fn a_name_with_and_without_exe_is_one_program() {

		assert_eq!(stem_of("CMD"), "cmd");
		assert_eq!(stem_of("cmd.exe"), "cmd");
		assert_eq!(stem_of("services.msc"), "services.msc");

	}

	#[test]
	fn what_is_no_name_is_never_looked_for() {

		assert_eq!(resolve(r"C:\Windows\System32\cmd.exe"), None);
		assert_eq!(resolve("cmd /c echo"), None);
		assert_eq!(resolve(""), None);

	}

	#[test]
	fn the_command_prompt_is_found_and_a_made_up_name_is_not() {

		let Cmd = resolve("cmd").expect("cmd.exe is in System32");
		assert!(Cmd.to_string_lossy().to_lowercase().ends_with(r"\cmd.exe"));
		assert_eq!(resolve("cmd"), Some(Cmd), "the remembered answer is the same");
		assert_eq!(resolve("no-such-program-foldwick-test"), None);
		assert!(resolve("services.msc").is_some_and(|p| p.to_string_lossy().to_lowercase().ends_with(r"\services.msc")));

	}
}
