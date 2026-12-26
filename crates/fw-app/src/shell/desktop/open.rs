use std::time::Instant;

use gpui::App;
use fw_core::Location;

pub const ENV_TRACE: &str = "FOLDWICK_TRACE_OPEN";

pub fn launch_arg(ParsingName: Option<&str>, Loc: &Location) -> Option<String> {
	match Loc {
		Location::Path(P) => Some(P.to_string_lossy().into_owned()),
		_ => ParsingName.map(str::to_string),
	}
}

pub fn pipe_message(Loc: &Location) -> Option<String> {
	match Loc {
		Location::Path(P) => Some(P.to_string_lossy().into_owned()),
		Location::Home => Some(fw_core::history::HOME_SHELL_PARSING.to_owned()),
		Location::RecycleBin => Some("shell:RecycleBinFolder".to_string()),
		Location::Shell { parsing: Parsing, name: Name } => Some(format!("{}{Parsing}\t{Name}", crate::workspace::SHELL_PREFIX)),
		_ => None,
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
	Pipe,
	Started,
	Failed,
}

pub fn deliver(Message: Option<&str>, PipeAllowed: bool, Send: impl FnOnce(&str) -> bool, Start: impl FnOnce() -> std::io::Result<()>) -> Delivery {

	if PipeAllowed && Message.is_some_and(Send) {
		return Delivery::Pipe;
	}
	match Start() {
		Ok(()) => Delivery::Started,
		Err(E) => {
			log::warn!("desktop: could not hand a folder to foldwick: {E}");
			Delivery::Failed
		}
	}

}

fn pipe_allowed() -> bool {
	std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_none()
}

pub(crate) fn tracing() -> bool {
	std::env::var_os(ENV_TRACE).is_some()
}

pub(crate) fn mark(What: &str) {
	if tracing() {
		let Ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis());
		log::warn!("open-trace: {What} (wall clock {Ms} ms)");
	}
}

pub fn hands_over() -> bool {
	crate::background::DOCK_PROCESS.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn open_location(ParsingName: Option<&str>, Loc: Location, Cx: &mut App) {

	if !hands_over() {
		crate::open_main_window(Some(Loc), None, None, Cx);
		return;
	}
	let Some(Arg) = launch_arg(ParsingName, &Loc) else { return };
	let Message = pipe_message(&Loc);
	mark("host: the double click is being handled");
	let Asked = Instant::now();
	let Spawned = std::thread::Builder::new().name("fw-desktop-open".into()).spawn(move || {
		let OnThread = Asked.elapsed();
		let How = deliver(
			Message.as_deref(),
			pipe_allowed(),
			|M| fw_win::single_instance::send_to(&fw_win::single_instance::instance_name(), M),
			|| {
				let Exe = std::env::current_exe()?;
				std::process::Command::new(Exe).arg(&Arg).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|_| ())
			},
		);
		if tracing() {
			log::warn!("open-trace: {How:?}; thread up after {} us, handed over after {} us (from the double click being handled)", OnThread.as_micros(), Asked.elapsed().as_micros());
			mark(if How == Delivery::Started { "host: foldwick.exe was started (the window comes after its own start-up: FOLDWICK_TRACE_START=1 in its environment shows it)" } else { "host: handed over" });
		}
	});
	if let Err(E) = Spawned {
		log::warn!("desktop: could not start the hand-over thread: {E}");
	}

}

#[cfg(test)]
mod tests {
	use super::{Delivery, deliver, hands_over, launch_arg, pipe_message};
	use fw_core::Location;
	use std::path::PathBuf;

	#[test]
	fn a_folder_is_handed_over_by_its_path_and_a_shell_place_by_its_name() {

		assert_eq!(launch_arg(None, &Location::Path(PathBuf::from(r"C:\Users\x\Desktop\Sub"))).as_deref(), Some(r"C:\Users\x\Desktop\Sub"));
		assert_eq!(launch_arg(Some("shell:RecycleBinFolder"), &Location::RecycleBin).as_deref(), Some("shell:RecycleBinFolder"));
		assert_eq!(launch_arg(None, &Location::RecycleBin), None, "a place with no name to hand over is not guessed");

	}

	#[test]
	fn the_pipe_gets_the_line_a_second_launch_would_have_sent() {

		assert_eq!(pipe_message(&Location::Path(PathBuf::from(r"C:\Users\x"))).as_deref(), Some(r"C:\Users\x"));
		assert_eq!(pipe_message(&Location::Home).as_deref(), Some(fw_core::history::HOME_SHELL_PARSING));
		assert_eq!(crate::workspace::parse_launch(&pipe_message(&Location::this_pc()).unwrap()).0, Location::this_pc());
		assert_eq!(pipe_message(&Location::RecycleBin).as_deref(), Some("shell:RecycleBinFolder"));
		let Shell = Location::Shell { parsing: "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}".into(), name: "Ağ".into() };
		let M = pipe_message(&Shell).unwrap();
		let (Loc, Sel) = crate::workspace::parse_launch(&M);
		assert_eq!((Loc, Sel), (Shell, None));
		assert_eq!(crate::workspace::parse_launch(&pipe_message(&Location::Home).unwrap()).0, Location::Home);
		assert_eq!(crate::workspace::parse_launch(&pipe_message(&Location::RecycleBin).unwrap()).0, Location::RecycleBin);
		assert_eq!(pipe_message(&Location::Settings), None, "a place with no word on the pipe goes by the command line");

	}

	#[test]
	fn a_running_foldwick_takes_the_place_from_its_pipe_and_nothing_is_started() {

		let mut Sent = Vec::new();
		let How = deliver(
			Some(r"C:\x"),
			true,
			|M| {
				Sent.push(M.to_string());
				true
			},
			|| panic!("no process when the pipe took it"),
		);
		assert_eq!((How, Sent), (Delivery::Pipe, vec![r"C:\x".to_string()]));
		assert_eq!(deliver(Some(""), true, |_| true, || panic!("no process")), Delivery::Pipe);

	}

	#[test]
	fn without_an_answer_on_the_pipe_a_process_is_started() {

		let mut Started = 0;
		assert_eq!(
			deliver(Some(r"C:\x"), true, |_| false, || {
				Started += 1;
				Ok(())
			}),
			Delivery::Started
		);
		assert_eq!(Started, 1);
		assert_eq!(deliver(None, true, |_| panic!("no line, no pipe"), || Ok(())), Delivery::Started);
		assert_eq!(deliver(Some("x"), false, |_| panic!("pipes are off for a test copy"), || Ok(())), Delivery::Started);
		assert_eq!(deliver(Some("x"), true, |_| false, || Err(std::io::Error::other("no exe"))), Delivery::Failed);

	}

	#[test]
	fn the_preview_opens_its_own_windows() {
		assert!(!hands_over());
	}
}
