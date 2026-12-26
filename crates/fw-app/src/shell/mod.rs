pub mod autoplay;
pub mod cover;
pub mod desktop;
pub mod exits;
pub mod keylayer;
pub mod live;
pub mod lost_guard;
pub mod probe;
pub mod startup;
pub mod theme;
pub mod timing;
pub mod switcher;
pub mod trayhost;
pub mod taskbar_hide;

use std::sync::OnceLock;

pub use fw_win::shellhost::ShellMode;

pub const ARG: &str = "--shell";

pub fn is_host_arg(First: Option<&str>) -> bool {
	matches!(First, Some(crate::dock::ARG) | Some(ARG))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostInfo {
	pub mode: ShellMode,
	pub requested: Option<ShellMode>,
}

static HOST: OnceLock<HostInfo> = OnceLock::new();

pub fn requested_mode(Args: &[String]) -> Option<ShellMode> {

	let mut It = Args.iter();
	while let Some(A) = It.next() {
		if let Some(V) = A.strip_prefix("--mode=") {
			return ShellMode::parse(V);
		}
		if A == "--mode" {
			return It.next().and_then(|V| ShellMode::parse(V));
		}
	}
	None

}

pub fn note_host_start(Args: &[String]) -> HostInfo {

	let Info = HostInfo { mode: fw_win::shellhost::mode::detect(), requested: requested_mode(Args) };
	if Info.requested.is_some_and(|R| R != Info.mode) {
		log::warn!("shell host: asked to run as {:?}, found {:?}", Info.requested.map(ShellMode::name), Info.mode.name());
	}
	log::info!("shell host: mode {}", Info.mode.name());
	live::init(Info.mode);
	HOST.get_or_init(|| Info).clone()

}

pub fn mode() -> Option<ShellMode> {
	live::current().or_else(|| HOST.get().map(|H| H.mode))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn args(A: &[&str]) -> Vec<String> {
		A.iter().map(|S| S.to_string()).collect()
	}

	#[test]
	fn both_words_make_the_host_and_nothing_else_does() {

		assert!(is_host_arg(Some("--dock")));
		assert!(is_host_arg(Some("--shell")));
		assert!(!is_host_arg(Some("--shell-probe")));
		assert!(!is_host_arg(Some("--desktop-preview")));
		assert!(!is_host_arg(Some(r"C:\Users")));
		assert!(!is_host_arg(None));

	}

	#[test]
	fn the_requested_mode_is_read_from_the_command_line() {

		assert_eq!(requested_mode(&args(&["--shell", "--mode", "shell"])), Some(ShellMode::Shell));
		assert_eq!(requested_mode(&args(&["--shell", "--mode=beside"])), Some(ShellMode::Beside));
		assert_eq!(requested_mode(&args(&["--shell"])), None);
		assert_eq!(requested_mode(&args(&["--shell", "--mode", "both"])), None);
		assert_eq!(requested_mode(&args(&["--shell", "--mode"])), None);

	}
}
