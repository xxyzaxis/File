use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
	FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog,
	IFileSaveDialog, SIGDN_FILESYSPATH,
};
use windows::core::{Interface, PCWSTR};

use crate::wide::wide;

pub enum Pick<'a> {
	File { filters: &'a [(&'a str, &'a str)] },
	Folder,
	Save { filters: &'a [(&'a str, &'a str)], default_name: &'a str },
}

pub fn pick(Owner: HWND, Title: &str, Kind: Pick<'_>) -> Option<PathBuf> {
	unsafe {
		let Dialog: IFileDialog = match Kind {
			Pick::Save { .. } => CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?.cast().ok()?,
			_ => CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?.cast().ok()?,
		};
		let mut Opts = Dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM;
		let mut Keep: Vec<Vec<u16>> = Vec::new();
		let mut Specs: Vec<COMDLG_FILTERSPEC> = Vec::new();
		let Filters: &[(&str, &str)] = match &Kind {
			Pick::File { filters: Filters } | Pick::Save { filters: Filters, .. } => Filters,
			Pick::Folder => &[],
		};
		for (Label, Pattern) in Filters {
			Keep.push(wide(Label));
			let L = PCWSTR(Keep.last().unwrap().as_ptr());
			Keep.push(wide(Pattern));
			let P = PCWSTR(Keep.last().unwrap().as_ptr());
			Specs.push(COMDLG_FILTERSPEC { pszName: L, pszSpec: P });
		}
		if !Specs.is_empty() {
			let _ = Dialog.SetFileTypes(&Specs);
		}
		match &Kind {
			Pick::Folder => Opts |= FOS_PICKFOLDERS,
			Pick::Save { default_name: DefaultName, filters: Filters } => {
				Opts |= FOS_OVERWRITEPROMPT;
				if let (true, Some((_, Ext))) = (Filters.len() > 1, DefaultName.rsplit_once('.')) {
					let E = wide(Ext);
					let _ = Dialog.SetDefaultExtension(PCWSTR(E.as_ptr()));
				}
				let N = wide(DefaultName);
				let _ = Dialog.SetFileName(PCWSTR(N.as_ptr()));
			}
			Pick::File { .. } => {}
		}
		let _ = Dialog.SetOptions(Opts);
		let T = wide(Title);
		let _ = Dialog.SetTitle(PCWSTR(T.as_ptr()));
		Dialog.Show(Some(Owner)).ok()?;
		let Item = Dialog.GetResult().ok()?;
		let P = Item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
		let S = P.to_string().ok();
		CoTaskMemFree(Some(P.0 as *const _));
		S.map(PathBuf::from)
	}
}

pub fn starts_with_windows() -> bool {
	starts_with_windows_as("foldwick")
}

pub fn starts_with_windows_as(Name: &str) -> bool {
	windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Run").and_then(|K| K.get_string(Name)).is_ok()
}

pub fn set_start_with_windows(Exe: &Path, On: bool) -> windows::core::Result<()> {

	let Run = set_start_with_windows_as("foldwick", Exe, &["--background"], On);
	if let Err(E) = set_sign_in_task(Exe, On) {
		log::warn!("start with Windows: the sign-in task could not be {}: {E}", if On { "made" } else { "removed" });
	}
	Run

}

fn sign_in_task_name() -> String {
	format!("foldwick start ({})", std::env::var("USERNAME").unwrap_or_default())
}

fn xml_escape(S: &str) -> String {
	S.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn sign_in_task_xml(Exe: &Path, User: &str) -> String {

	let (Exe, User) = (xml_escape(&Exe.to_string_lossy()), xml_escape(User));
	format!(
		r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts foldwick when you sign in, without the delay of Windows' start-up list, so the Dock is there first. Made and removed by Settings in foldwick (Start with Windows).</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{User}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{User}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{Exe}</Command><Arguments>--background</Arguments></Exec></Actions>
</Task>
"#
	)

}

pub fn set_sign_in_task(Exe: &Path, On: bool) -> std::io::Result<()> {

	use std::os::windows::process::CommandExt;

	let Schtasks = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join(r"System32\schtasks.exe");
	let Name = sign_in_task_name();
	if !On {
		let Out = std::process::Command::new(&Schtasks).args(["/Delete", "/TN", &Name, "/F"]).creation_flags(0x0800_0000u32).output()?;
		if !Out.status.success() {
			let Said = String::from_utf8_lossy(&Out.stderr).trim().to_string();
			let Gone = Said.to_lowercase().contains("cannot find") || Said.contains("0x80070002");
			if !Gone && !Said.is_empty() {
				return Err(std::io::Error::other(Said));
			}
		}
		return Ok(());
	}
	let User = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
	let mut Bytes = vec![0xFF, 0xFE];
	for U in sign_in_task_xml(Exe, &User).encode_utf16() {
		Bytes.extend_from_slice(&U.to_le_bytes());
	}
	let File = std::env::temp_dir().join(format!("foldwick-sign-in-task-{}.xml", std::process::id()));
	std::fs::write(&File, &Bytes)?;
	let Out = std::process::Command::new(&Schtasks).args(["/Create", "/TN", &Name, "/XML"]).arg(&File).arg("/F").creation_flags(0x0800_0000u32).output();
	let _ = std::fs::remove_file(&File);
	let Out = Out?;
	if Out.status.success() {
		Ok(())
	} else {
		Err(std::io::Error::other(String::from_utf8_lossy(&Out.stderr).trim().to_string()))
	}

}

pub fn set_start_with_windows_as(Name: &str, Exe: &Path, Args: &[&str], On: bool) -> windows::core::Result<()> {

	let Key = windows_registry::CURRENT_USER.create(r"Software\Microsoft\Windows\CurrentVersion\Run")?;
	if On {
		let mut Cmd = format!("\"{}\"", Exe.display());
		for a in Args {
			Cmd.push(' ');
			Cmd.push_str(a);
		}
		Key.set_string(Name, Cmd)
	} else {
		match Key.remove_value(Name) {
			Ok(()) => Ok(()),
			Err(E) if E.code() == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
			Err(E) => Err(E),
		}
	}

}
