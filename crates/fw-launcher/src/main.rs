#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::os::windows::process::CommandExt;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {

	let Ok(Me) = std::env::current_exe() else { return ExitCode::FAILURE };
	let Update = Me.with_file_name("Update.exe");
	if !Update.exists() {
		return ExitCode::FAILURE;
	}
	const CREATE_NO_WINDOW: u32 = 0x0800_0000;
	match Command::new(&Update).arg("start").arg("--").args(std::env::args_os().skip(1)).creation_flags(CREATE_NO_WINDOW).spawn() {
		Ok(Child) => {
			let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(Child.id()) };
			ExitCode::SUCCESS
		}
		Err(_) => ExitCode::FAILURE,
	}

}
