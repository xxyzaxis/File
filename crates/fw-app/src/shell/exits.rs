#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
	AnotherHost,
	StopMessage,
	RestartMessage,
	SwitchOff,
	SessionEnding,
	NoMonitor,
	NoIsland,
	IslandsClosed,
	Panic,
	RunReturned,
}

impl Exit {
	pub const ALL: [Exit; 10] =
		[Exit::AnotherHost, Exit::StopMessage, Exit::RestartMessage, Exit::SwitchOff, Exit::SessionEnding, Exit::NoMonitor, Exit::NoIsland, Exit::IslandsClosed, Exit::Panic, Exit::RunReturned];

	pub fn describe(self) -> &'static str {
		match self {
			Exit::AnotherHost => "another host of this group answered its greeting, so this one leaves to it",
			Exit::StopMessage => "a stop message arrived on the host's pipe",
			Exit::RestartMessage => "a restart message arrived on the host's pipe, so it ends to start again",
			Exit::SwitchOff => "the Dock's switch is off in the settings file",
			Exit::SessionEnding => "the session is ending",
			Exit::NoMonitor => "this session has no monitor to put the dock on",
			Exit::NoIsland => "no island window could be opened",
			Exit::IslandsClosed => "all the island windows were closed",
			Exit::Panic => "a panic",
			Exit::RunReturned => "the application loop ended and nothing said why",
		}
	}
}

pub fn line(Exit: Exit, Detail: &str) -> String {

	let Detail = Detail.trim();
	if Detail.is_empty() { format!("shell host exits: {}", Exit.describe()) } else { format!("shell host exits: {} ({Detail})", Exit.describe()) }

}

pub fn log_exit(Exit: Exit, Detail: &str) {

	WRITTEN.store(true, std::sync::atomic::Ordering::Relaxed);
	log::warn!("{}", line(Exit, Detail));

}

static WRITTEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn catch_all_line(Written: bool) -> Option<String> {
	(!Written).then(|| line(Exit::RunReturned, ""))
}

pub fn after_run() {
	if crate::background::DOCK_PROCESS.load(std::sync::atomic::Ordering::Relaxed)
		&& let Some(L) = catch_all_line(WRITTEN.load(std::sync::atomic::Ordering::Relaxed))
	{
		log::warn!("{L}");
	}
}

pub fn on_panic(Info: &std::panic::PanicHookInfo<'_>) {
	if crate::background::DOCK_PROCESS.load(std::sync::atomic::Ordering::Relaxed) {
		log_exit(Exit::Panic, &Info.to_string());
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_way_out_has_its_own_reason() {

		let mut Seen = std::collections::HashSet::new();
		for E in Exit::ALL {
			assert!(!E.describe().is_empty());
			assert!(Seen.insert(E.describe()), "{E:?} repeats a reason");
		}
		assert_eq!(Seen.len(), Exit::ALL.len());

	}

	#[test]
	fn the_catch_all_speaks_only_when_nothing_else_did() {

		assert_eq!(catch_all_line(false).as_deref(), Some("shell host exits: the application loop ended and nothing said why"));
		assert_eq!(catch_all_line(true), None, "a normal stop already wrote its own reason");

	}

	#[test]
	fn the_line_names_the_reason_and_the_detail() {

		assert_eq!(line(Exit::StopMessage, ""), "shell host exits: a stop message arrived on the host's pipe");
		assert_eq!(line(Exit::Panic, " src\\x.rs:1 boom "), "shell host exits: a panic (src\\x.rs:1 boom)");

	}

	#[test]
	fn every_reason_is_written_where_the_process_ends() {

		let Places: [(&str, &str); 6] = [
			("AnotherHost", include_str!("../lib.rs")),
			("StopMessage", include_str!("../dock/host.rs")),
			("SwitchOff", include_str!("../dock/host.rs")),
			("NoMonitor", include_str!("../dock/host.rs")),
			("NoIsland", include_str!("../dock/host.rs")),
			("IslandsClosed", include_str!("../dock/host.rs")),
		];
		for (Name, Src) in Places {
			assert!(Src.contains(&format!("Exit::{Name}")), "Exit::{Name} is not written where that path ends");
		}
		assert!(include_str!("../lib.rs").contains("exits::on_panic"), "the panic hook does not write the line");
		assert!(include_str!("../lib.rs").contains("exits::after_run"), "the catch-all is not called after the application loop");
		assert!(include_str!("../../../fw-win/src/dock/system.rs").contains("the session is ending"), "the session end does not write its line");

	}
}
