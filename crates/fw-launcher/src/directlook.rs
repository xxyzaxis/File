#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::{Command, ExitCode};

fn main() -> ExitCode {

	let Ok(Me) = std::env::current_exe() else { return ExitCode::FAILURE };
	let App = Me.with_file_name("foldwick.exe");
	if !App.exists() {
		return ExitCode::FAILURE;
	}
	match Command::new(&App).arg("--directlook").args(std::env::args_os().skip(1)).spawn() {
		Ok(Child) => {
			let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(Child.id()) };
			ExitCode::SUCCESS
		}
		Err(_) => ExitCode::FAILURE,
	}

}
