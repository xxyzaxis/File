#![windows_subsystem = "windows"]

fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let Code = match fw_elevate::parse_args(&Args) {
		None => fw_elevate::exit::BAD_ARGS,
		#[cfg(windows)]
		Some(fw_elevate::Command::Install { sid: Sid }) => fw_elevate::win::install(&Sid),
		#[cfg(windows)]
		Some(fw_elevate::Command::Uninstall { sid: Sid }) => fw_elevate::win::uninstall(&Sid),
		#[cfg(windows)]
		Some(fw_elevate::Command::Serve) => fw_elevate::win::serve(),
		#[cfg(not(windows))]
		Some(_) => fw_elevate::exit::FAILED,
	};
	std::process::exit(Code as i32);

}
