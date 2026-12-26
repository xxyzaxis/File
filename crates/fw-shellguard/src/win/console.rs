use std::io::Write;

use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE};

fn std_out_is_usable() -> bool {
	match unsafe { GetStdHandle(STD_OUTPUT_HANDLE) } {
		Ok(H) => !H.is_invalid() && !H.0.is_null(),
		Err(_) => false,
	}
}

pub fn out() -> Box<dyn Write> {

	if std_out_is_usable() {
		return Box::new(std::io::stdout());
	}
	let Attached = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok();
	if Attached && let Ok(F) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
		return Box::new(F);
	}
	Box::new(std::io::sink())

}
