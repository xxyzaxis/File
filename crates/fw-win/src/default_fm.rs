use windows_registry::{CURRENT_USER, Key};

pub use crate::default_fm_undo::*;

fn set_command(Base: &Key, Sub: &str, Command: &str) -> anyhow::Result<()> {

	let K = Base.create(Sub)?;
	K.set_string("", Command)?;
	K.set_string("DelegateExecute", "")?;
	Ok(())

}

fn set_shell_class_verb(Base: &Key, Exe: &str, Clsid: &str, ShellName: &str) -> anyhow::Result<()> {
	set_command(Base, &format!(r"{Clsid}\shell\open\command"), &format!("\"{Exe}\" \"{ShellName}\""))
}

fn add_directory_open(Base: &Key, ClassesRoot: &str, Command: &str) -> anyhow::Result<bool> {

	let Shell = Base.create(r"Directory\shell")?;
	let Default = Shell.get_string("").unwrap_or_default();
	if !Default.is_empty() && !Default.eq_ignore_ascii_case("open") {
		return Ok(false);
	}
	let Backup = backup_key(ClassesRoot);
	if Shell.open("open").is_ok() {
		let Ok(Saved) = CURRENT_USER.open(&Backup).and_then(|K| K.get_string("AutoDirectory")) else { return Ok(false) };
		if verb_command(ClassesRoot, r"Directory\shell\open").as_deref() != Some(Saved.as_str()) {
			return Ok(false);
		}
		if Saved == Command && Default.eq_ignore_ascii_case("open") {
			return Ok(false);
		}
	} else if let Ok(Machine) = windows_registry::LOCAL_MACHINE.open(format!(r"{ClassesRoot}\Directory\shell")) {
		let Verb = Machine.get_string("").unwrap_or_default();
		if Machine.open("open").is_ok() || !["", "none", "open"].iter().any(|V| Verb.eq_ignore_ascii_case(V)) {
			return Ok(false);
		}
	}
	let Backup = CURRENT_USER.create(Backup)?;
	if Backup.get_string("Saved").is_err() {
		Backup.set_string("ShellDefault", &Default)?;
		Backup.set_string("OpenCommand", "")?;
		Backup.set_string("Saved", "1")?;
	}
	Backup.set_string("AutoDirectory", Command)?;
	Shell.create(r"open\command")?.set_string("", Command)?;
	Shell.set_string("", "open")?;
	Ok(true)

}

pub fn enable(Exe: &str, ClassesRoot: &str) -> anyhow::Result<()> {

	let Base = CURRENT_USER.create(ClassesRoot)?;
	let Cmd = format!("\"{Exe}\" \"%1\"");
	set_command(&Base, r"Folder\shell\open\command", &Cmd)?;
	set_command(&Base, r"Folder\shell\explore\command", &Cmd)?;
	add_directory_open(&Base, ClassesRoot, &Cmd)?;
	set_command(&Base, &format!(r"{WIN_E_CLSID}\shell\opennewwindow\command"), &format!("\"{Exe}\""))?;
	for (Clsid, ShellName) in SHELL_CLASS_VERBS {
		set_shell_class_verb(&Base, Exe, Clsid, ShellName)?;
	}
	remove_archive_verbs(ClassesRoot);
	register_app(Exe, ClassesRoot)

}

pub fn register_app(Exe: &str, ClassesRoot: &str) -> anyhow::Result<()> {

	let Base = CURRENT_USER.create(ClassesRoot)?;
	let P = Base.create(PROGID)?;
	P.set_string("", type_name())?;
	let Icon = Base.create(format!(r"{PROGID}\DefaultIcon"))?;
	if !keeps_icon(Icon.get_string("").ok().as_deref()) {
		Icon.set_expand_string("", r"%SystemRoot%\system32\zipfldr.dll")?;
	}
	let _ = Base.remove_tree(format!(r"{PROGID}\shell"));
	Base.create(format!(r"{PROGID}\shell\open\command"))?.set_string("", format!("\"{Exe}\" \"%1\""))?;
	let App = Base.create(format!(r"{PROGID}\Application"))?;
	App.set_string("ApplicationName", "foldwick")?;
	let Chosen = App.get_string("ApplicationIcon").ok().filter(|V| is_chosen_icon(V));
	App.set_string("ApplicationIcon", Chosen.unwrap_or_else(|| app_icon_value(Exe)))?;
	App.set_string("ApplicationCompany", "foldwick")?;
	for e in ARCHIVE_EXTS {
		Base.create(format!(r"{e}\OpenWithProgids"))?.set_string(PROGID, "")?;
	}
	let Root = software_root(ClassesRoot);
	let CapsPath = format!(r"{Root}\foldwick\Capabilities");
	let Caps = CURRENT_USER.create(&CapsPath)?;
	Caps.set_string("ApplicationName", "foldwick")?;
	Caps.set_string("ApplicationDescription", crate::tr::tr("Hızlı dosya yöneticisi"))?;
	let Fa = Caps.create("FileAssociations")?;
	for e in ARCHIVE_EXTS {
		Fa.set_string(e, PROGID)?;
	}
	CURRENT_USER.create(format!(r"{Root}\RegisteredApplications"))?.set_string(APP_NAME, &CapsPath)?;
	Ok(())

}

fn app_icon_value(File: &str) -> String {
	format!("\"{File}\",0")
}

fn is_chosen_icon(Value: &str) -> bool {
	crate::tasklist::icon_resource(Value).is_some_and(|(File, _)| !crate::app_icon::points_at_us(&File.to_string_lossy()) && File.exists())
}

pub fn set_app_icon(Icon: Option<&str>, ClassesRoot: &str) -> bool {

	let Some(Exe) = verb_command(ClassesRoot, &format!(r"{PROGID}\shell\open")).as_deref().and_then(program_of) else { return false };
	let Ok(App) = CURRENT_USER.options().read().write().open(format!(r"{ClassesRoot}\{PROGID}\Application")) else { return false };
	let Wanted = match Icon.map(str::trim).filter(|I| !I.is_empty()) {
		Some(I) => app_icon_value(I),
		None => app_icon_value(&Exe.to_string_lossy()),
	};
	if App.get_string("ApplicationIcon").is_ok_and(|V| V.eq_ignore_ascii_case(&Wanted)) {
		return false;
	}
	App.set_string("ApplicationIcon", Wanted).is_ok()

}

fn keeps_icon(Value: Option<&str>) -> bool {

	let Some((File, _)) = Value.and_then(|V| crate::tasklist::icon_resource(&crate::localized::expand_env(V))) else { return false };
	!File.is_absolute() || File.exists()

}

fn type_name() -> &'static str {
	crate::tr::tr("Sıkıştırılmış arşiv")
}

fn app_registered(Exe: &str, ClassesRoot: &str) -> bool {
	verb_command(ClassesRoot, &format!(r"{PROGID}\shell\open")).is_some_and(|c| c == format!("\"{Exe}\" \"%1\""))
		&& CURRENT_USER.open(format!(r"{}\RegisteredApplications", software_root(ClassesRoot))).and_then(|K| K.get_string(APP_NAME)).is_ok()
		&& CURRENT_USER.open(format!(r"{ClassesRoot}\{PROGID}\Application")).and_then(|K| K.get_string("ApplicationName")).is_ok()
		&& CURRENT_USER.open(format!(r"{ClassesRoot}\{PROGID}\shell\open\command")).and_then(|K| K.get_string("DelegateExecute")).is_err()
		&& CURRENT_USER.open(format!(r"{ClassesRoot}\{PROGID}")).and_then(|K| K.get_string("")).is_ok_and(|D| D == type_name())
		&& CURRENT_USER
			.open(format!(r"{}\foldwick\Capabilities\FileAssociations", software_root(ClassesRoot)))
			.is_ok_and(|K| ARCHIVE_EXTS.iter().all(|e| K.get_string(e).is_ok_and(|P| P == PROGID)))
}

pub fn add_archives(Exe: &str, ClassesRoot: &str) -> bool {

	if !is_enabled(ClassesRoot) {
		return false;
	}
	let Removed = remove_archive_verbs(ClassesRoot);
	let Added = !app_registered(Exe, ClassesRoot) && register_app(Exe, ClassesRoot).is_ok();
	let mut ClassVerbs = false;
	if let Ok(Base) = CURRENT_USER.create(ClassesRoot) {
		if let Some(Command) = verb_command(ClassesRoot, r"Folder\shell\open") {
			ClassVerbs |= add_directory_open(&Base, ClassesRoot, &Command).unwrap_or(false);
		}
		for (Clsid, ShellName) in SHELL_CLASS_VERBS {
			if verb_command(ClassesRoot, &format!(r"{Clsid}\shell\open")).is_none_or(|c| c.trim().is_empty()) {
				ClassVerbs |= set_shell_class_verb(&Base, Exe, Clsid, ShellName).is_ok();
			}
		}
	}
	Removed || Added || ClassVerbs

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherHandler {
	pub command: String,
	pub program: Option<std::path::PathBuf>,
	pub program_exists: bool,
}

fn other_handler_of(ClassesRoot: &str, Class: &str) -> Option<OtherHandler> {

	let Verb = CURRENT_USER
		.open(format!(r"{ClassesRoot}\{Class}\shell"))
		.and_then(|K| K.get_string(""))
		.ok()
		.filter(|V| !V.trim().is_empty())
		.unwrap_or_else(|| "open".into());
	let Command = verb_command(ClassesRoot, &format!(r"{Class}\shell\{Verb}"))?;
	if Command.to_lowercase().contains("foldwick") {
		return None;
	}
	let Program = program_of(&Command);
	let ProgramExists = Program.as_ref().is_some_and(|P| P.exists());
	Some(OtherHandler { command: Command, program: Program, program_exists: ProgramExists })

}

pub fn other_folder_handler(ClassesRoot: &str) -> Option<OtherHandler> {
	HANDLER_CLASSES.iter().find_map(|(Class, ..)| other_handler_of(ClassesRoot, Class))
}

pub fn take_over_folders(Exe: &str, ClassesRoot: &str) -> anyhow::Result<()> {

	let Base = CURRENT_USER.create(ClassesRoot)?;
	let Backup = CURRENT_USER.create(backup_key(ClassesRoot))?;
	if let Ok(Saved) = Backup.get_string("AutoDirectory") {
		if verb_command(ClassesRoot, r"Directory\shell\open").as_deref() != Some(Saved.as_str()) {
			Backup.remove_value("Saved")?;
		}
		Backup.remove_value("AutoDirectory")?;
	}
	for (Class, DefaultName, OpenName, SavedName) in HANDLER_CLASSES {
		if Class != "Directory" && other_handler_of(ClassesRoot, Class).is_none() {
			continue;
		}
		let Shell = Base.create(format!(r"{Class}\shell"))?;
		if Backup.get_string(SavedName).is_err() {
			Backup.set_string(DefaultName, Shell.get_string("").unwrap_or_default())?;
			Backup.set_string(OpenName, verb_command(ClassesRoot, &format!(r"{Class}\shell\open")).unwrap_or_default())?;
			Backup.set_string(SavedName, "1")?;
		}
		Shell.set_string("", "open")?;
		set_command(&Base, &format!(r"{Class}\shell\open\command"), &format!("\"{Exe}\" \"%1\""))?;
	}
	Ok(())

}

pub fn registered_exe(ClassesRoot: &str) -> Option<std::path::PathBuf> {

	let V = CURRENT_USER.open(format!(r"{ClassesRoot}\Folder\shell\open\command")).and_then(|K| K.get_string("")).ok()?;
	let V = V.trim();
	let Exe = match V.strip_prefix('"') {
		Some(Rest) => Rest.split('"').next()?,
		None => V.split(' ').next()?,
	};
	Exe.to_lowercase().contains("foldwick").then(|| Exe.into())

}

pub fn heal(Current: &str, ClassesRoot: &str) -> bool {

	if !std::path::Path::new(Current).exists() {
		return false;
	}
	match registered_exe(ClassesRoot) {
		Some(Old) if !Old.exists() => enable(Current, ClassesRoot).is_ok(),
		Some(_) => false,
		None if verb_command(ClassesRoot, r"Folder\shell\explore").is_some_and(|c| c.to_lowercase().contains("foldwick")) => {
			enable(Current, ClassesRoot).is_ok()
		}
		None => false,
	}

}

pub fn should_forward_to_explorer(Arg: &str) -> bool {

	let a = Arg.trim().trim_matches('"');
	!a.is_empty() && (a.starts_with("::") || a.starts_with("shell:") || !std::path::Path::new(a).is_dir())

}

pub fn open_place_in_explorer(Arg: &str) -> bool {

	use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
	use windows::core::{PCWSTR, w};
	let File = crate::wide::wide(Arg.trim().trim_matches('"'));
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
		lpVerb: w!("opennewwindow"),
		lpFile: PCWSTR(File.as_ptr()),
		nShow: windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL.0,
		..Default::default()
	};
	crate::shell::ensure_com();
	let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX) };
	unsafe { ShellExecuteExW(&mut Info) }.is_ok()

}

pub fn is_shell_place(Arg: &str) -> bool {

	let a = Arg.trim().trim_matches('"');
	a.starts_with("::") || a.get(..6).is_some_and(|P| P.eq_ignore_ascii_case("shell:"))

}

fn forward_log() -> std::path::PathBuf {
	std::env::temp_dir().join("foldwick-forward.txt")
}

fn now_ms() -> u128 {
	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis())
}

pub fn forwarded_recently(Arg: &str) -> bool {
	forwarded_within(&forward_log(), Arg, now_ms(), 5_000)
}

pub fn note_forward(Arg: &str) {
	note_in(&forward_log(), Arg, now_ms());
}

fn forwarded_within(Log: &std::path::Path, Arg: &str, Now: u128, WindowMs: u128) -> bool {

	let Ok(Text) = std::fs::read_to_string(Log) else { return false };
	Text.lines().filter_map(|L| L.split_once('\t')).any(|(T, a)| a == Arg && T.parse::<u128>().is_ok_and(|T| Now.saturating_sub(T) <= WindowMs))

}

fn note_in(Log: &std::path::Path, Arg: &str, Now: u128) {

	let Old = std::fs::read_to_string(Log).unwrap_or_default();
	let mut Lines: Vec<&str> = Old.lines().filter(|L| !L.is_empty()).collect();
	let Keep = Lines.len().saturating_sub(7);
	Lines.drain(..Keep);
	let mut Out: String = Lines.iter().map(|L| format!("{L}\n")).collect();
	Out.push_str(&format!("{Now}\t{Arg}\n"));
	let _ = std::fs::write(Log, Out);

}

#[cfg(test)]
mod tests {
	#[test]
	fn another_programs_folder_handler_is_seen_taken_over_and_given_back() {

		let Root = format!(r"Software\foldwick-test-handler-{}\Classes", std::process::id());
		let Base = CURRENT_USER.create(&Root).unwrap();
		assert_eq!(other_folder_handler(&Root), None, "nothing there");
		Base.create(r"Directory\shell").unwrap().set_string("", "open").unwrap();
		let Exe = std::path::PathBuf::from(std::env::var("WINDIR").unwrap()).join(r"System32\cmd.exe");
		let Theirs = format!(r#""{}" "%1""#, Exe.display());
		Base.create(r"Directory\shell\open\command").unwrap().set_string("", &Theirs).unwrap();
		let H = other_folder_handler(&Root).unwrap();
		assert_eq!(H.program, Some(Exe.clone()));
		take_over_folders(r"C:\x\foldwick.exe", &Root).unwrap();
		assert_eq!(other_folder_handler(&Root), None, "ours now");
		take_over_folders(r"C:\x\foldwick.exe", &Root).unwrap();
		disable(&Root).unwrap();
		assert_eq!(other_folder_handler(&Root).map(|H| H.command), Some(Theirs), "the first program's own command back");
		let _ = CURRENT_USER.remove_tree(Root.trim_end_matches(r"\Classes"));

	}

	#[test]
	fn another_programs_drive_handler_is_seen_taken_over_and_given_back() {

		let Root = format!(r"Software\foldwick-test-drive-{}\Classes", std::process::id());
		let Base = CURRENT_USER.create(&Root).unwrap();
		take_over_folders(r"C:\x\foldwick.exe", &Root).unwrap();
		assert!(verb_command(&Root, r"Drive\shell\open").is_none(), "no Drive key is made where there was none");
		disable(&Root).unwrap();
		Base.create(r"Drive\shell").unwrap().set_string("", "open").unwrap();
		let Exe = std::path::PathBuf::from(std::env::var("WINDIR").unwrap()).join(r"System32\cmd.exe");
		let Theirs = format!(r#""{}" "%1""#, Exe.display());
		Base.create(r"Drive\shell\open\command").unwrap().set_string("", &Theirs).unwrap();
		Base.create(r"Directory\shell\open\command").unwrap().set_string("", r#""C:\x\foldwick.exe" "%1""#).unwrap();
		let H = other_folder_handler(&Root).expect("the drive's handler is seen");
		assert_eq!(H.program, Some(Exe.clone()));
		take_over_folders(r"C:\x\foldwick.exe", &Root).unwrap();
		assert_eq!(other_folder_handler(&Root), None, "ours now");
		assert_eq!(verb_command(&Root, r"Drive\shell\open").as_deref(), Some(r#""C:\x\foldwick.exe" "%1""#));
		take_over_folders(r"C:\x\foldwick.exe", &Root).unwrap();
		disable(&Root).unwrap();
		assert_eq!(verb_command(&Root, r"Drive\shell\open").as_deref(), Some(Theirs.as_str()), "the other program's own command back");
		let _ = CURRENT_USER.remove_tree(Root.trim_end_matches(r"\Classes"));

	}

	#[test]
	fn a_folder_handler_whose_program_is_gone_is_not_given_back() {

		let Root = format!(r"Software\foldwick-test-gone-{}\Classes", std::process::id());
		let Base = CURRENT_USER.create(&Root).unwrap();
		Base.create(r"Directory\shell").unwrap().set_string("", "openinfp").unwrap();
		Base.create(r"Directory\shell\openinfp\command").unwrap().set_string("", r#""Z:\uninstalled\FPilot.exe" "%1""#).unwrap();
		Base.create(r"Directory\shell\open\command").unwrap().set_string("", r#""Z:\uninstalled\FPilot.exe" "%1""#).unwrap();
		take_over_folders(r"C:\x\foldwick.exe", &Root).unwrap();
		disable(&Root).unwrap();
		assert!(verb_command(&Root, r"Directory\shell\open").is_none(), "no command naming the removed program");
		let Default = CURRENT_USER.open(format!(r"{Root}\Directory\shell")).and_then(|K| K.get_string("")).unwrap_or_default();
		assert!(Default.is_empty(), "nor its default verb: {Default:?}");
		let _ = CURRENT_USER.remove_tree(Root.trim_end_matches(r"\Classes"));

	}

	#[test]
	fn a_saved_command_works_only_while_its_program_is_there() {

		let Exe = std::env::current_exe().unwrap();
		assert!(command_still_works(&format!(r#""{}" "%1""#, Exe.display())));
		assert!(!command_still_works(r#""Z:\uninstalled\FPilot.exe" "%1""#));
		assert!(!command_still_works(r"Z:\uninstalled\FPilot.exe %1"));
		assert!(command_still_works("explorer.exe %1"), "not a full path: cannot be told, kept");
		assert!(!command_still_works(""));
		let Windir = std::env::var("WINDIR").unwrap();
		assert!(command_still_works(r#""%WINDIR%\explorer.exe" "%1""#), "{Windir}");

	}

	use super::*;

	#[test]
	fn directory_open_for_packaged_apps_is_reversible() {

		let Root = format!(r"Software\foldwick-test-directory-{}\Classes", std::process::id());
		let Base = CURRENT_USER.create(&Root).unwrap();
		let Shell = Base.create(r"Directory\shell").unwrap();
		let Exe = r"C:\Program Files\foldwick.exe";
		let Command = format!(r#""{Exe}" "%1""#);
		enable(Exe, &Root).unwrap();
		assert_eq!(Shell.get_string("").unwrap(), "open");
		assert_eq!(Shell.open(r"open\command").unwrap().get_string("").unwrap(), Command);
		assert!(Base.open(r"Drive\shell").is_err());
		enable(Exe, &Root).unwrap();
		disable(&Root).unwrap();
		assert!(Shell.get_string("").is_err());
		assert!(Shell.open("open").is_err());

		set_command(&Base, r"Folder\shell\open\command", &Command).unwrap();
		assert!(add_archives(Exe, &Root));
		assert_eq!(Shell.open(r"open\command").unwrap().get_string("").unwrap(), Command);
		assert!(!add_archives(Exe, &Root));
		Shell.create(r"open\command").unwrap().set_string("", "other.exe %1").unwrap();
		disable(&Root).unwrap();
		assert_eq!(Shell.open(r"open\command").unwrap().get_string("").unwrap(), "other.exe %1");
		let _ = CURRENT_USER.remove_tree(software_root(&Root));

	}

	#[test]
	fn enabling_leaves_existing_directory_verbs_alone() {

		let Root = format!(r"Software\foldwick-test-verbs-{}\Classes", std::process::id());
		let Shell = CURRENT_USER.create(format!(r"{Root}\Directory\shell")).unwrap();
		let Exe = r"C:\x\foldwick.exe";
		Shell.set_string("", "custom").unwrap();
		enable(Exe, &Root).unwrap();
		assert_eq!(Shell.get_string("").unwrap(), "custom");
		assert!(Shell.open("open").is_err());
		Shell.remove_value("").unwrap();
		Shell.create(r"open\command").unwrap().set_string("DelegateExecute", "other").unwrap();
		add_archives(Exe, &Root);
		disable(&Root).unwrap();
		let K = Shell.open(r"open\command").unwrap();
		assert_eq!(K.get_string("DelegateExecute").unwrap(), "other");
		assert!(K.get_string("").is_err());
		let _ = CURRENT_USER.remove_tree(software_root(&Root));

	}

	#[test]
	fn enable_disable_in_scratch_key() {

		let Root = format!(r"Software\foldwick-test-{}\Classes", std::process::id());
		enable(r"C:\x\foldwick.exe", &Root).unwrap();
		assert!(is_enabled(&Root));
		let K = CURRENT_USER.open(format!(r"{Root}\{WIN_E_CLSID}\shell\opennewwindow\command")).unwrap();
		assert_eq!(K.get_string("").unwrap(), "\"C:\\x\\foldwick.exe\"");
		assert_eq!(verb_command(&Root, &format!(r"{RECYCLE_BIN_CLSID}\shell\open")).as_deref(), Some(r#""C:\x\foldwick.exe" "shell:RecycleBinFolder""#));
		assert_eq!(verb_command(&Root, &format!(r"{THIS_PC_CLSID}\shell\open")).as_deref(), Some(r#""C:\x\foldwick.exe" "shell:MyComputerFolder""#));
		assert!(!ARCHIVE_VERBS.iter().any(|v| ours(&Root, v)));
		assert!(app_registered(r"C:\x\foldwick.exe", &Root));
		let Fa = CURRENT_USER.open(format!(r"Software\foldwick-test-{}\foldwick\Capabilities\FileAssociations", std::process::id())).unwrap();
		assert_eq!(Fa.get_string(".zip").unwrap(), PROGID);
		let Base = CURRENT_USER.create(&Root).unwrap();
		set_command(&Base, &format!(r"{}\command", ARCHIVE_VERBS[1]), r#""C:\x\foldwick.exe" "%1""#).unwrap();
		assert!(add_archives(r"C:\x\foldwick.exe", &Root));
		assert!(!ours(&Root, ARCHIVE_VERBS[1]));
		assert!(!add_archives(r"C:\x\foldwick.exe", &Root));
		let _ = Base.remove_tree(format!(r"{RECYCLE_BIN_CLSID}\shell\open"));
		let _ = Base.remove_tree(format!(r"{THIS_PC_CLSID}\shell\open"));
		assert!(add_archives(r"C:\x\foldwick.exe", &Root));
		assert!(ours(&Root, &format!(r"{RECYCLE_BIN_CLSID}\shell\open")));
		assert!(ours(&Root, &format!(r"{THIS_PC_CLSID}\shell\open")));
		assert!(!add_archives(r"C:\x\foldwick.exe", &Root));
		let _ = Base.remove_tree(r"Folder\shell\open\command");
		assert!(!is_enabled(&Root));
		assert!(heal(&std::env::current_exe().unwrap().display().to_string(), &Root));
		assert!(is_enabled(&Root));
		disable(&Root).unwrap();
		assert!(!is_enabled(&Root));
		assert_eq!(verb_command(&Root, &format!(r"{RECYCLE_BIN_CLSID}\shell\open")), None);
		assert_eq!(verb_command(&Root, &format!(r"{THIS_PC_CLSID}\shell\open")), None);
		assert!(!ARCHIVE_VERBS.iter().any(|v| ours(&Root, v)));
		assert!(!app_registered(r"C:\x\foldwick.exe", &Root));
		assert!(CURRENT_USER.open(format!(r"{Root}\{PROGID}")).is_err());
		set_command(&Base, &format!(r"{}\command", ARCHIVE_VERBS[0]), r"C:\7z\7zFM.exe %1").unwrap();
		set_command(&Base, &format!(r"{RECYCLE_BIN_CLSID}\shell\open\command"), r"C:\other\other.exe").unwrap();
		set_command(&Base, &format!(r"{THIS_PC_CLSID}\shell\open\command"), r"C:\other\other.exe").unwrap();
		disable(&Root).unwrap();
		assert!(CURRENT_USER.open(format!(r"{Root}\{}\command", ARCHIVE_VERBS[0])).is_ok());
		assert_eq!(verb_command(&Root, &format!(r"{RECYCLE_BIN_CLSID}\shell\open")).as_deref(), Some(r"C:\other\other.exe"));
		assert_eq!(verb_command(&Root, &format!(r"{THIS_PC_CLSID}\shell\open")).as_deref(), Some(r"C:\other\other.exe"));
		let _ = CURRENT_USER.remove_tree(format!(r"Software\foldwick-test-{}", std::process::id()));
		assert!(should_forward_to_explorer("::{26EE0668-A00A-44D7-9371-BEB064C98683}"));
		assert!(is_shell_place("::{26EE0668-A00A-44D7-9371-BEB064C98683}"));
		assert!(is_shell_place("\"shell:::{26EE0668-A00A-44D7-9371-BEB064C98683}\""));
		assert!(is_shell_place("Shell:Fonts"));
		assert!(!is_shell_place(r"C:\Users"));
		assert!(!is_shell_place(r"\\nas\share"));
		assert!(!should_forward_to_explorer(r"C:\Windows"));

	}

	#[test]
	fn open_with_shows_the_chosen_app_icon() {

		let Root = format!(r"Software\foldwick-openwith-{}\Classes", std::process::id());
		let key = format!(r"{Root}\{PROGID}\Application");
		let Icon = || CURRENT_USER.open(&key).unwrap().get_string("ApplicationIcon").unwrap();
		let Folder = format!(r"{}\explorer.exe", std::env::var("WINDIR").unwrap());
		assert!(!set_app_icon(Some(&Folder), &Root));
		assert!(CURRENT_USER.open(&key).is_err(), "choosing an icon registers nothing");
		enable(r"C:\x\foldwick.exe", &Root).unwrap();
		assert_eq!(Icon(), r#""C:\x\foldwick.exe",0"#);
		assert!(set_app_icon(Some(&Folder), &Root));
		assert_eq!(Icon(), format!("\"{Folder}\",0"));
		assert!(!set_app_icon(Some(&Folder), &Root), "nothing to do the second time");
		enable(r"C:\y\foldwick.exe", &Root).unwrap();
		assert_eq!(Icon(), format!("\"{Folder}\",0"), "an update keeps it");
		assert!(set_app_icon(None, &Root));
		assert_eq!(Icon(), r#""C:\y\foldwick.exe",0"#, "the program that the entry opens now");
		enable(r"C:\z\foldwick.exe", &Root).unwrap();
		assert_eq!(Icon(), r#""C:\z\foldwick.exe",0"#, "the program's own icon follows the program");
		assert!(set_app_icon(Some(r"Z:\gone\mine.ico"), &Root));
		enable(r"C:\z\foldwick.exe", &Root).unwrap();
		assert_eq!(Icon(), r#""C:\z\foldwick.exe",0"#);
		disable(&Root).unwrap();
		let _ = CURRENT_USER.remove_tree(Root.trim_end_matches(r"\Classes"));

	}

	#[test]
	fn an_update_keeps_the_users_own_archive_icon() {

		let Root = format!(r"Software\foldwick-icon-{}\Classes", std::process::id());
		let key = format!(r"{Root}\{PROGID}\DefaultIcon");
		let Icon = || CURRENT_USER.open(&key).unwrap().get_string("").unwrap();
		let Zip = r"%SystemRoot%\system32\zipfldr.dll";
		enable(r"C:\x\foldwick.exe", &Root).unwrap();
		assert_eq!(Icon(), Zip, "a new registration has the zip folder icon");
		let Own = format!(r#""{}\explorer.exe",0"#, std::env::var("WINDIR").unwrap());
		CURRENT_USER.create(&key).unwrap().set_string("", &Own).unwrap();
		enable(r"C:\y\foldwick.exe", &Root).unwrap();
		assert_eq!(Icon(), Own);
		assert_eq!(verb_command(&Root, &format!(r"{PROGID}\shell\open")).as_deref(), Some(r#""C:\y\foldwick.exe" "%1""#), "the rest is written again");
		CURRENT_USER.create(&key).unwrap().set_string("", r#""Z:\uninstalled\WinRAR.exe",0"#).unwrap();
		enable(r"C:\y\foldwick.exe", &Root).unwrap();
		assert_eq!(Icon(), Zip);
		disable(&Root).unwrap();
		let _ = CURRENT_USER.remove_tree(Root.trim_end_matches(r"\Classes"));

	}

	#[test]
	fn an_archive_icon_that_can_be_shown_is_kept() {

		assert!(!keeps_icon(None) && !keeps_icon(Some("")) && !keeps_icon(Some("  ")));
		assert!(keeps_icon(Some(r"%WINDIR%\explorer.exe")) && keeps_icon(Some(r"%WINDIR%\explorer.exe,-100")));
		assert!(keeps_icon(Some("imageres.dll,-174")), "found by Windows itself");
		assert!(!keeps_icon(Some(r"Z:\uninstalled\WinRAR.exe,0")));

	}

	#[test]
	fn a_registration_from_before_an_archive_type_was_added_gains_it() {

		let Root = format!(r"Software\foldwick-types-{}\Classes", std::process::id());
		let Fa = format!(r"Software\foldwick-types-{}\foldwick\Capabilities\FileAssociations", std::process::id());
		let Progids = format!(r"{Root}\.gz\OpenWithProgids");
		enable(r"C:\x\foldwick.exe", &Root).unwrap();
		assert_eq!(CURRENT_USER.open(&Fa).unwrap().get_string(".gz").unwrap(), PROGID);
		assert!(CURRENT_USER.open(&Progids).unwrap().get_string(PROGID).is_ok());
		CURRENT_USER.options().read().write().open(&Fa).unwrap().remove_value(".gz").unwrap();
		CURRENT_USER.options().read().write().open(&Progids).unwrap().remove_value(PROGID).unwrap();
		assert!(!app_registered(r"C:\x\foldwick.exe", &Root));
		assert!(add_archives(r"C:\x\foldwick.exe", &Root));
		assert_eq!(CURRENT_USER.open(&Fa).unwrap().get_string(".gz").unwrap(), PROGID);
		assert!(CURRENT_USER.open(&Progids).unwrap().get_string(PROGID).is_ok());
		assert!(!add_archives(r"C:\x\foldwick.exe", &Root), "nothing left to do");
		disable(&Root).unwrap();
		let _ = CURRENT_USER.remove_tree(format!(r"Software\foldwick-types-{}", std::process::id()));

	}

	#[test]
	fn heals_a_missing_exe() {

		let Root = format!(r"Software\foldwick-heal-{}\Classes", std::process::id());
		let Me = std::env::current_exe().unwrap().display().to_string();
		enable(r"C:\yok\foldwick.exe", &Root).unwrap();
		assert_eq!(registered_exe(&Root), Some(std::path::PathBuf::from(r"C:\yok\foldwick.exe")));
		let Fake = std::env::temp_dir().join(format!("foldwick-heal-{}.exe", std::process::id()));
		std::fs::copy(&Me, &Fake).unwrap();
		assert!(heal(&Fake.display().to_string(), &Root));
		assert_eq!(registered_exe(&Root), Some(Fake.clone()));
		assert_eq!(verb_command(&Root, r"Directory\shell\open"), verb_command(&Root, r"Folder\shell\open"));
		assert!(!heal(&Fake.display().to_string(), &Root));
		let _ = CURRENT_USER.remove_tree(format!(r"Software\foldwick-heal-{}", std::process::id()));
		let _ = std::fs::remove_file(&Fake);

	}

	#[test]
	fn forward_loop_guard() {

		let Log = std::env::temp_dir().join(format!("fw-fwd-{}.txt", std::process::id()));
		let _ = std::fs::remove_file(&Log);
		assert!(!forwarded_within(&Log, r"\\nas", 1_000, 5_000));
		note_in(&Log, r"\\nas", 1_000);
		assert!(forwarded_within(&Log, r"\\nas", 4_000, 5_000));
		assert!(!forwarded_within(&Log, r"\\nas", 9_000, 5_000));
		assert!(!forwarded_within(&Log, r"\\other", 2_000, 5_000));
		for I in 0..20 {
			note_in(&Log, &format!("x{I}"), 2_000 + I);
		}
		assert_eq!(std::fs::read_to_string(&Log).unwrap().lines().count(), 8);
		let _ = std::fs::remove_file(&Log);

	}

	#[test]
	fn disable_removes_the_archive_registration_values() {

		let Root = format!(r"Software\foldwick-test-unreg-{}\Classes", std::process::id());
		let Software = format!(r"Software\foldwick-test-unreg-{}", std::process::id());
		enable(r"C:\x\foldwick.exe", &Root).unwrap();
		assert!(CURRENT_USER.open(format!(r"{Root}\.zip\OpenWithProgids")).and_then(|k| k.get_string(PROGID)).is_ok());
		assert!(CURRENT_USER.open(format!(r"{Software}\RegisteredApplications")).and_then(|k| k.get_string(APP_NAME)).is_ok());
		disable(&Root).unwrap();
		assert!(CURRENT_USER.open(format!(r"{Root}\.zip\OpenWithProgids")).and_then(|k| k.get_string(PROGID)).is_err(), "the .zip OpenWithProgids value stays");
		assert!(CURRENT_USER.open(format!(r"{Software}\RegisteredApplications")).and_then(|k| k.get_string(APP_NAME)).is_err(), "the RegisteredApplications entry stays");
		let _ = CURRENT_USER.remove_tree(Software);

	}
}
