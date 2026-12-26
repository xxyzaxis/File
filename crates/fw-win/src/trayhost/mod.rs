pub mod adopt;
pub mod appbar_server;
pub mod clicks;
pub mod core;
pub mod fakes;
pub mod handshake;
pub mod host;
pub mod lifecycle;
pub mod model;
pub mod order;
pub mod own_icons;
pub mod pixels;
pub mod relay;
pub mod shared;
pub mod stall;
pub mod testkit;
pub mod traits;
pub mod view;
pub mod win;

pub use clicks::{ClickOutcome, ClickRequest, OwnerRef};
pub use host::{TrayHost, TrayHostConfig};
pub use model::{IconBitmap, IconId, Snapshot, StableKey, TrayEvent, TrayIcon};
pub use shared::Counts;
pub use stall::{StallEvent, StallWatch};
pub use view::TrayView;

#[cfg(test)]
mod scans {

	fn sources() -> Vec<(&'static str, &'static str)> {
		vec![
			("adopt.rs", include_str!("adopt.rs")),
			("appbar_server.rs", include_str!("appbar_server.rs")),
			("own_icons.rs", include_str!("own_icons.rs")),
			("clicks.rs", include_str!("clicks.rs")),
			("core.rs", include_str!("core.rs")),
			("fakes.rs", include_str!("fakes.rs")),
			("handshake.rs", include_str!("handshake.rs")),
			("host.rs", include_str!("host.rs")),
			("lifecycle.rs", include_str!("lifecycle.rs")),
			("model.rs", include_str!("model.rs")),
			("order.rs", include_str!("order.rs")),
			("pixels.rs", include_str!("pixels.rs")),
			("relay.rs", include_str!("relay.rs")),
			("shared.rs", include_str!("shared.rs")),
			("stall.rs", include_str!("stall.rs")),
			("traits.rs", include_str!("traits.rs")),
			("view.rs", include_str!("view.rs")),
			("win.rs", include_str!("win.rs")),
		]
	}

	fn code_of(Text: &str) -> String {
		Text.split("#[cfg(test)]").next().unwrap_or(Text).lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
	}

	fn tests_of(Text: &str) -> String {
		Text.split("#[cfg(test)]").skip(1).collect::<Vec<_>>().join("\n").lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
	}

	#[test]
	fn only_win_rs_talks_to_windows() {
		for (Name, Text) in sources() {
			let Code = code_of(Text);
			let Touches = Code.contains("windows::") || Code.contains("windows_registry");
			assert_eq!(Touches, Name == "win.rs", "{Name}");
		}
	}

	#[test]
	fn nothing_here_can_reach_the_registry_the_shell_identity_hotkeys_hooks_or_other_programs() {
		for (Name, Text) in sources() {
			let Code = code_of(Text);
			for Banned in [
				"SetShellWindow",
				"SetTaskmanWindow",
				"Progman",
				"RegisterHotKey",
				"SetWindowsHookEx",
				"RegSetValue",
				"RegCreateKey",
				"RegDeleteKey",
				"RegDeleteValue",
				"windows_registry",
				"ShellExecute",
				"CreateProcess",
				"Command::new",
				"TerminateProcess",
				"ExitWindows",
				"SystemParametersInfo",
				"SHAppBarMessage",
				"Shell_NotifyIcon",
				"keybd_event",
				"SendInput",
				"CoCreateInstance",
				"CoInitialize",
				"std::fs::write",
				"File::create",
			] {
				assert!(!Code.contains(Banned), "{Name} uses {Banned}");
			}
		}
	}

	#[test]
	fn windows_that_are_moved_or_shown_are_only_ours() {

		let Win = code_of(include_str!("win.rs"));
		let mut Calls = 0;
		for Call in Win.split("SetWindowPos(").skip(1) {
			Calls += 1;
			let First = Call.split(',').next().unwrap_or("").trim();
			assert!(["H", "Me", "Child", "h", "me", "child"].contains(&First), "SetWindowPos on `{First}`");
		}
		assert_eq!(Calls, 4, "the raise, the window mirror, the child mirror and the band in shell mode");
		assert_eq!(Win.matches("ShowWindow(").count(), 1);
		assert!(Win.contains("ShowWindow(Hwnd, SW_SHOWNOACTIVATE)"));
		for Call in Win.split("DestroyWindow(").skip(1) {
			let First = Call.split(')').next().unwrap_or("").trim();
			assert!(["H", "Hwnd", "B", "h", "hwnd", "b"].contains(&First), "DestroyWindow on `{First}`");
		}
		assert_eq!(Win.matches("SendMessageTimeoutW(").count(), 3);
		assert!(Win.contains("SendMessageTimeoutW(H, raw.msg, WPARAM(raw.wparam), LPARAM(raw.lparam)"));
		assert!(Win.contains("SendMessageTimeoutW(H, raw.msg, WPARAM(raw.wparam), LPARAM(raw.lparam), SMTO_ABORTIFHUNG, 0, None)"));
		assert!(Win.contains("SendMessageTimeoutW(hwnd_of(Explorer), Msg, Wp, Lp,"));
		assert!(Win.contains("PostMessageW(Some(hwnd_of(Explorer)), Msg, Wp, Lp)"));
		assert_eq!(Win.matches("HWND_BROADCAST,").count(), 2, "the import and the one call");

	}

	#[test]
	fn no_test_starts_the_real_host_or_touches_a_window() {

		for (Name, Text) in sources() {
			let Tests = tests_of(Text);
			for Banned in ["TrayHost::start(", "win::spawn", "host_thread", "Win32Window", "Win32Sender", "Win32Finder", "Win32Broadcast", "Win32Owners", "CreateWindowEx", "PostMessage", "SendMessage", "SendNotifyMessage"] {
				assert!(!Tests.contains(Banned), "{Name}: a test mentions {Banned}");
			}
		}
		let T = tests_of(include_str!("win.rs"));
		assert!(T.contains("CreateIconIndirect") && !T.contains("RegisterClass"));

	}

	fn split_literals(Stmt: &str) -> (String, String) {

		let (mut Lits, mut Rest, mut InStr, mut PrevBackslash) = (String::new(), String::new(), false, false);
		for Ch in Stmt.chars() {
			if InStr {
				if Ch == '"' && !PrevBackslash {
					InStr = false;
					Lits.push(' ');
				} else {
					Lits.push(Ch);
				}
				PrevBackslash = Ch == '\\' && !PrevBackslash;
			} else if Ch == '"' {
				InStr = true;
				PrevBackslash = false;
			} else {
				Rest.push(Ch);
			}
		}
		(Lits, Rest)

	}

	const LOG_BANNED: [&str; 11] = ["tip", "title", "info", "text", "owner_exe", "exe", "bgra", "pixels", "image", "balloon", "name"];

	fn log_problem(Stmt: &str) -> Option<String> {

		let AfterMacro = Stmt.find('(').map_or("", |I| &Stmt[I + 1..]);
		let (Lits, Args) = split_literals(AfterMacro);
		for Word in LOG_BANNED {
			if Lits.contains(&format!("{{{Word}")) {
				return Some(format!("the format string prints `{Word}`"));
			}
			if Args.split(|C: char| !(C.is_alphanumeric() || C == '_')).any(|Tok| Tok == Word) {
				return Some(format!("an argument mentions `{Word}`"));
			}
		}
		None

	}

	#[test]
	fn the_log_scan_catches_field_accesses_and_inline_arguments() {

		assert!(log_problem(r#"log::info!("seen {}", icon.tip);"#).is_some(), "a field access, which the old scan let through");
		assert!(log_problem(r#"log::info!("seen {}", x.owner_exe);"#).is_some());
		assert!(log_problem(r#"log::info!("seen {tip}");"#).is_some());
		assert!(log_problem(r#"log::info!("seen {}", snap.icons[0].title.len());"#).is_some());
		assert!(log_problem(r#"log::info!("the tip is a word in a sentence", n);"#).is_none(), "words inside a fixed sentence are judged by eye");
		assert!(log_problem(r#"log::info!("{n} icon(s) dropped", );"#).is_none());
		assert!(log_problem(r#"log::warn!("cannot start: {e}");"#).is_none());

	}

	#[test]
	fn no_log_line_names_a_tip_a_title_a_text_a_program_or_a_picture() {

		let mut Lines = 0;
		for (Name, Text) in sources() {
			let Code = code_of(Text);
			let mut Rest = Code.as_str();
			while let Some(At) = Rest.find("log::") {
				let Tail = &Rest[At..];
				let End = Tail.find(");").map_or(Tail.len(), |E| E + 2);
				let Stmt = &Tail[..End];
				Lines += 1;
				if let Some(Why) = log_problem(Stmt) {
					panic!("{Name}: {Why}: {Stmt}");
				}
				Rest = &Tail[End.min(Tail.len())..];
			}
		}
		assert!(Lines > 0, "the scan found the log lines it is meant to check");

	}

	#[test]
	fn the_tick_does_not_walk_every_window_and_a_closed_window_is_forgotten_by_its_object() {

		let Win = code_of(include_str!("win.rs"));
		assert_eq!(Win.matches("EnumWindows(").count(), 0);
		let First = Win.split("fn first_tray_hwnd").nth(1).unwrap_or("").split("
pub struct").next().unwrap_or("");
		assert!(First.contains("FindWindowW(") && !First.contains("EnumWindows"));
		let Tick = Win.split("fn tick()").nth(1).unwrap_or("").split("static RUNNING").next().unwrap_or("");
		assert!(Tick.contains("next_tick_mirrors()"));
		for Arm in ["WM_ENDSESSION =>", "WM_CLOSE =>"] {
			let Body = Win.split(Arm).nth(1).unwrap_or("").split("LRESULT(0)").next().unwrap_or("");
			assert!(Body.contains("destroy_own(Hwnd)") && !Body.contains("DestroyWindow("), "{Arm}");
		}

	}
}
