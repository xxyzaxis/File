use std::path::{Path, PathBuf};
use std::process::Command;

use fw_win::dock::hyperisland::notice::{Action, Notice, Target, Verb};

fn file_or_folder(path: &Path) -> bool {
	path.metadata().is_ok_and(|M| M.is_file() || M.is_dir())
}

fn executable(path: &Path) -> bool {
	path.is_absolute() && path.extension().is_some_and(|Ext| Ext.eq_ignore_ascii_case("exe"))
}

pub(super) fn available(App: &str, action: &Action) -> bool {
	action.target(App, file_or_folder, |Id| crate::addons::program(Id).is_some_and(|P| executable(&P))).is_some()
}

pub(super) fn follow(Notice: Notice, action: Option<Action>) {

	let mut Program = None;
	let Installed = |Id: &str| {
		Program = crate::addons::program(Id);
		Program.is_some()
	};
	let Target = match &action {
		Some(A) => A.target(&Notice.app, file_or_folder, Installed),
		None => Notice.target(file_or_folder, Installed),
	};
	match Target {
		Some(Target::Select(path)) => select(path),
		Some(Target::Address(Verb, Address)) => {
			if let Some(mut Cmd) = Program.and_then(|Exe| address_command(Exe, Verb, Address)) {
				let _ = Cmd.spawn();
			}
		}
		None => {}
	}

}

fn address_command(Exe: PathBuf, Verb: Verb, Address: &str) -> Option<Command> {

	if !executable(&Exe) {
		return None;
	}
	let mut Cmd = Command::new(Exe);
	Cmd.arg(match Verb { Verb::Open => "--open", Verb::Copy => "--copy" }).arg(Address);
	Some(Cmd)

}

fn select(path: &Path) {

	let mut path = fw_core::history::clean_path(path);
	let Some((Parent, Name)) = crate::workspace::selection_for(&path) else { return };
	if let fw_core::Location::Path(Dir) = Parent {
		let Ok(Some(Entry)) = fw_win::stat_entry(&Dir, &Name) else { return };
		path = Dir.join(&*Entry.name);
	}
	let Message = format!("{}{}", crate::workspace::SELECT_PREFIX, path.display());
	if std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_none()
		&& fw_win::single_instance::send_to(&fw_win::single_instance::instance_name(), &Message)
	{
		return;
	}
	if let Ok(Exe) = std::env::current_exe() {
		let _ = selection_command(&Exe, &path).spawn();
	}

}

pub(crate) const SELECT_ARG: &str = "--island-select";
pub(crate) const SELECT_ENV: &str = "FOLDWICK_ISLAND_SELECT";

fn selection_command(Exe: &Path, path: &Path) -> Command {

	let mut Cmd = Command::new(Exe);
	Cmd.arg(SELECT_ARG).env(SELECT_ENV, path);
	Cmd

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::ffi::OsStr;

	#[test]
	fn the_address_is_a_single_argument_even_with_quotes_and_switches() {

		let Exe = Path::new(r"C:\add ons\hypersnip.exe");
		let Address = r#"hypersnip:show "a b" --other & more"#;
		for (Verb, Flag) in [(Verb::Copy, "--copy"), (Verb::Open, "--open")] {
			let Cmd = address_command(Exe.into(), Verb, Address).unwrap();
			assert_eq!(Cmd.get_program(), Exe.as_os_str());
			assert!(Cmd.get_args().eq([OsStr::new(Flag), OsStr::new(Address)]));
		}
		for Bad in [r"C:\test.cmd", r"C:\test.bat", "hypersnip.exe"] {
			assert!(address_command(Bad.into(), Verb::Copy, Address).is_none());
		}

	}

	#[test]
	fn a_cold_start_keeps_the_item_off_the_command_line() {

		let Exe = Path::new(r"C:\app\foldwick.exe");
		let File = Path::new(r"C:\clips\A & B, test.exe");
		let Cmd = selection_command(Exe, File);
		assert_eq!(Cmd.get_program(), Exe.as_os_str());
		assert!(Cmd.get_args().eq([OsStr::new(SELECT_ARG)]));
		assert!(Cmd.get_envs().eq([(OsStr::new(SELECT_ENV), Some(File.as_os_str()))]));

	}
}
