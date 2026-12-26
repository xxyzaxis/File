use windows_registry::CURRENT_USER;

pub const CLASSES: &str = r"Software\Classes";
pub const WIN_E_CLSID: &str = r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
pub const RECYCLE_BIN_CLSID: &str = r"CLSID\{645FF040-5081-101B-9F08-00AA002F954E}";
pub const THIS_PC_CLSID: &str = r"CLSID\{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
pub const SHELL_CLASS_VERBS: [(&str, &str); 2] = [
	(RECYCLE_BIN_CLSID, "shell:RecycleBinFolder"),
	(THIS_PC_CLSID, "shell:MyComputerFolder"),
];
pub const ARCHIVE_VERBS: [&str; 2] = [r"CompressedFolder\shell\open", r"ArchiveFolder\shell\open"];

pub const ARCHIVE_EXTS: [&str; 13] = [".zip", ".7z", ".rar", ".tar", ".tgz", ".txz", ".tzst", ".tbz2", ".tbz", ".gz", ".bz2", ".xz", ".zst"];
pub const PROGID: &str = "foldwick.Archive";
pub const APP_NAME: &str = "foldwick";

pub fn software_root(ClassesRoot: &str) -> &str {
	ClassesRoot.strip_suffix(r"\Classes").unwrap_or(ClassesRoot)
}

pub fn unregister_app(ClassesRoot: &str) {

	let Ok(Base) = CURRENT_USER.create(ClassesRoot) else { return };
	let _ = Base.remove_tree(PROGID);
	for E in ARCHIVE_EXTS {
		if let Ok(K) = Base.options().read().write().open(format!(r"{E}\OpenWithProgids")) {
			let _ = K.remove_value(PROGID);
		}
	}
	let Root = software_root(ClassesRoot);
	let _ = CURRENT_USER.remove_tree(format!(r"{Root}\foldwick"));
	if let Ok(K) = CURRENT_USER.options().read().write().open(format!(r"{Root}\RegisteredApplications")) {
		let _ = K.remove_value(APP_NAME);
	}

}

pub fn verb_command(ClassesRoot: &str, Verb: &str) -> Option<String> {
	CURRENT_USER.open(format!(r"{ClassesRoot}\{Verb}\command")).and_then(|K| K.get_string("")).ok()
}

pub fn ours(ClassesRoot: &str, Verb: &str) -> bool {
	verb_command(ClassesRoot, Verb).is_some_and(|V| V.to_lowercase().contains("foldwick"))
}

pub fn remove_archive_verbs(ClassesRoot: &str) -> bool {

	let Ok(Base) = CURRENT_USER.create(ClassesRoot) else { return false };
	let mut Removed = false;
	for V in ARCHIVE_VERBS {
		if ours(ClassesRoot, V) {
			Removed |= Base.remove_tree(V).is_ok();
		}
	}
	Removed

}

pub const HANDLER_CLASSES: [(&str, &str, &str, &str); 2] =
	[("Directory", "ShellDefault", "OpenCommand", "Saved"), ("Drive", "DriveShellDefault", "DriveOpenCommand", "DriveSaved")];

pub fn backup_key(ClassesRoot: &str) -> String {
	format!(r"{}\foldwick\FolderHandlerBackup", software_root(ClassesRoot))
}

pub fn program_of(Command: &str) -> Option<std::path::PathBuf> {

	let C = Command.trim();
	let P = match C.strip_prefix('"') {
		Some(Rest) => Rest.split('"').next()?,
		None => C.split(' ').next()?,
	};
	(!P.is_empty()).then(|| expand_vars(P).into())

}

fn expand_vars(S: &str) -> String {

	let mut Out = String::new();
	let mut Rest = S;
	while let Some(Start) = Rest.find('%') {
		let Some(Len) = Rest[Start + 1..].find('%') else { break };
		let Name = &Rest[Start + 1..Start + 1 + Len];
		Out.push_str(&Rest[..Start]);
		match std::env::var(Name) {
			Ok(V) if !Name.is_empty() => Out.push_str(&V),
			_ => Out.push_str(&Rest[Start..Start + Len + 2]),
		}
		Rest = &Rest[Start + Len + 2..];
	}
	Out.push_str(Rest);
	Out

}

pub fn command_still_works(Command: &str) -> bool {
	match program_of(Command) {
		Some(P) if P.is_absolute() => P.exists(),
		Some(_) => true,
		None => false,
	}
}

pub fn give_back_folders(ClassesRoot: &str) {

	let Ok(Backup) = CURRENT_USER.open(backup_key(ClassesRoot)) else { return };
	for (Class, DefaultName, OpenName, SavedName) in HANDLER_CLASSES {
		if Backup.get_string(SavedName).is_err() {
			continue;
		}
		let (mut Default, mut open) = (Backup.get_string(DefaultName).unwrap_or_default(), Backup.get_string(OpenName).unwrap_or_default());
		if !open.is_empty() && !command_still_works(&open) {
			(Default, open) = (String::new(), String::new());
		}
		let Auto = if Class == "Directory" { Backup.get_string("AutoDirectory").ok() } else { None };
		if Auto.as_ref().is_some_and(|Saved| verb_command(ClassesRoot, r"Directory\shell\open").as_ref() != Some(Saved)) {
			continue;
		}
		if let Ok(Base) = CURRENT_USER.create(ClassesRoot) {
			if open.is_empty() {
				let _ = Base.remove_tree(format!(r"{Class}\shell\open"));
			} else if let Ok(K) = Base.create(format!(r"{Class}\shell\open\command")) {
				let _ = K.set_string("", &open);
				let _ = K.remove_value("DelegateExecute");
			}
			if let Ok(Shell) = Base.create(format!(r"{Class}\shell")) {
				if Auto.is_some() && !Shell.get_string("").is_ok_and(|V| V == "open") {
					continue;
				}
				let _ = if Default.is_empty() { Shell.remove_value("") } else { Shell.set_string("", &Default) };
			}
		}
	}
	let _ = CURRENT_USER.remove_tree(backup_key(ClassesRoot));

}

pub fn disable(ClassesRoot: &str) -> anyhow::Result<()> {

	let Base = CURRENT_USER.create(ClassesRoot)?;
	for Sub in [r"Folder\shell\open", r"Folder\shell\explore", WIN_E_CLSID] {
		let _ = Base.remove_tree(Sub);
	}
	for (Clsid, _) in SHELL_CLASS_VERBS {
		if ours(ClassesRoot, &format!(r"{Clsid}\shell\open")) {
			let _ = Base.remove_tree(format!(r"{Clsid}\shell\open"));
		}
	}
	give_back_folders(ClassesRoot);
	remove_archive_verbs(ClassesRoot);
	unregister_app(ClassesRoot);
	Ok(())

}

pub fn is_enabled(ClassesRoot: &str) -> bool {
	CURRENT_USER
		.open(format!(r"{ClassesRoot}\Folder\shell\open\command"))
		.and_then(|K| K.get_string(""))
		.map(|V| V.to_lowercase().contains("foldwick"))
		.unwrap_or(false)
}
