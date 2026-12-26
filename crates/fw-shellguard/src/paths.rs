use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::statefile::ShellStateFile;

pub const HOST_FILE: &str = "foldwick.exe";

pub fn state_dir(Arg: Option<&Path>, Env: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {

	if let Some(D) = Arg.filter(|D| !D.as_os_str().is_empty()) {
		return D.to_path_buf();
	}
	if let Some(D) = Env("FOLDWICK_CONFIG_DIR").filter(|D| !D.is_empty()) {
		return PathBuf::from(D);
	}
	match Env("APPDATA").filter(|D| !D.is_empty()) {
		Some(D) => PathBuf::from(D).join("foldwick"),
		None => PathBuf::from("."),
	}

}

pub fn choose_state_dir(Arg: Option<&Path>, TestMode: bool, Env: &dyn Fn(&str) -> Option<OsString>, Temp: &Path, Pid: u32) -> PathBuf {

	if !TestMode {
		return state_dir(Arg, Env);
	}
	match Arg.filter(|D| !D.as_os_str().is_empty()) {
		Some(D) => D.to_path_buf(),
		None => Temp.join(format!("foldwick-shellguard-test-{Pid}")),
	}

}

pub fn host_exe(Arg: Option<&Path>, State: &ShellStateFile, CurrentExe: Option<&Path>) -> PathBuf {

	if let Some(P) = Arg {
		return P.to_path_buf();
	}
	if let Some(P) = State.host_exe() {
		return PathBuf::from(P);
	}
	CurrentExe.and_then(Path::parent).map(|D| D.join(HOST_FILE)).unwrap_or_else(|| PathBuf::from(HOST_FILE))

}

#[cfg(test)]
mod tests {
	use super::*;

	fn env_of(Pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
		move |K| Pairs.iter().find(|(N, _)| *N == K).map(|(_, V)| OsString::from(V))
	}

	#[test]
	fn state_dir_order() {

		let Env = env_of(&[("FOLDWICK_CONFIG_DIR", "C:\\cfg"), ("APPDATA", "C:\\roaming")]);
		assert_eq!(state_dir(Some(Path::new("D:\\x")), &Env), PathBuf::from("D:\\x"));
		assert_eq!(state_dir(None, &Env), PathBuf::from("C:\\cfg"));
		let Env = env_of(&[("APPDATA", "C:\\roaming")]);
		assert_eq!(state_dir(None, &Env), PathBuf::from("C:\\roaming").join("foldwick"));
		let Env = env_of(&[("FOLDWICK_CONFIG_DIR", ""), ("APPDATA", "C:\\roaming")]);
		assert_eq!(state_dir(Some(Path::new("")), &Env), PathBuf::from("C:\\roaming").join("foldwick"));
		assert_eq!(state_dir(None, &env_of(&[])), PathBuf::from("."));

	}

	#[test]
	fn test_mode_never_picks_the_real_state_folder() {

		let Env = env_of(&[("FOLDWICK_CONFIG_DIR", "C:\\cfg"), ("APPDATA", "C:\\roaming")]);
		let Temp = Path::new("C:\\tmp");
		assert_eq!(choose_state_dir(None, true, &Env, Temp, 77), PathBuf::from("C:\\tmp").join("foldwick-shellguard-test-77"));
		assert_eq!(choose_state_dir(Some(Path::new("")), true, &Env, Temp, 77), PathBuf::from("C:\\tmp").join("foldwick-shellguard-test-77"));
		assert_eq!(choose_state_dir(Some(Path::new("D:\\mine")), true, &Env, Temp, 77), PathBuf::from("D:\\mine"));
		assert_eq!(choose_state_dir(None, false, &Env, Temp, 77), PathBuf::from("C:\\cfg"));
		assert_eq!(choose_state_dir(Some(Path::new("D:\\x")), false, &Env, Temp, 77), PathBuf::from("D:\\x"));

	}

	#[test]
	fn host_order() {

		let mut State = ShellStateFile::empty();
		let Exe = Path::new("C:\\g\\guard.exe");
		assert_eq!(host_exe(None, &State, Some(Exe)), PathBuf::from("C:\\g").join(HOST_FILE));
		State.set_host_exe("C:\\app\\foldwick.exe");
		assert_eq!(host_exe(None, &State, Some(Exe)), PathBuf::from("C:\\app\\foldwick.exe"));
		assert_eq!(host_exe(Some(Path::new("X.exe")), &State, Some(Exe)), PathBuf::from("X.exe"));
		assert_eq!(host_exe(None, &ShellStateFile::empty(), None), PathBuf::from(HOST_FILE));

	}
}
