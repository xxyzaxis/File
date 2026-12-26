pub mod fakes;
pub mod layer;
pub mod machine;
pub mod mask;
pub mod queue;
pub mod remote;
pub mod service;
pub mod shared;

pub use layer::KeyLayer;
pub use machine::{Combo, WinMachine, WinOutcome};
pub use mask::{MASK_VK, MaskSender, SendInputMask};
pub use queue::{ClipKey, EmojiEdit, EmojiKey, Posted};
pub use service::{Beat, Deliver, KeyProbe, KeyService, SystemProbe, Why};
pub use shared::{CLIP_LEASE_MS, Clock, HEARTBEAT_EVERY_MS, STALE_AFTER_MS, PanelMode, Shared, Tracked};

#[cfg(test)]
mod scans {

	fn sources() -> Vec<(&'static str, &'static str)> {
		vec![
			("machine.rs", include_str!("machine.rs")),
			("layer.rs", include_str!("layer.rs")),
			("shared.rs", include_str!("shared.rs")),
			("queue.rs", include_str!("queue.rs")),
			("mask.rs", include_str!("mask.rs")),
			("service.rs", include_str!("service.rs")),
			("fakes.rs", include_str!("fakes.rs")),
			("mod.rs", include_str!("mod.rs")),
			("hook.rs", include_str!("../switcher/hook.rs")),
			("chord.rs", include_str!("../switcher/chord.rs")),
		]
	}

	fn code_of(Text: &str) -> String {
		Text.split("#[cfg(test)]").next().unwrap_or(Text).lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
	}

	fn log_statements(Code: &str) -> Vec<String> {

		let mut Out = Vec::new();
		let mut Rest = Code;
		while let Some(At) = Rest.find("log::") {
			let Tail = &Rest[At..];
			let End = Tail.find(");").map_or(Tail.len(), |E| E + 2);
			Out.push(Tail[..End].to_string());
			Rest = &Tail[End.min(Tail.len())..];
		}
		Out

	}

	#[test]
	fn the_only_send_input_in_the_keyboard_layer_is_the_mask_keys() {

		let mut Calls = Vec::new();
		for (Name, Text) in sources() {
			let Code = code_of(Text);
			let N = Code.matches("SendInput(").count();
			if N > 0 {
				Calls.push((Name, N));
			}
			for Other in ["keybd_event", "mouse_event", "PostMessageW", "SendMessageW", "SendNotifyMessage", "PostThreadMessageW(self.thread_id, WM_KEY", "RegisterHotKey"] {
				assert!(!Code.contains(Other), "{Name} uses {Other}");
			}
		}
		assert_eq!(Calls, vec![("mask.rs", 1)], "exactly one SendInput call, in mask.rs");
		let Mask = code_of(include_str!("mask.rs"));
		assert_eq!(Mask.matches("wVk:").count(), 1, "one key is described");
		assert!(Mask.contains("wVk: VIRTUAL_KEY(MASK_VK)"), "and it is the mask key");
		assert_eq!(Mask.matches("VIRTUAL_KEY(").count(), 1, "no other virtual key is built there");

	}

	#[test]
	fn no_key_code_is_formatted_into_a_log_line() {

		let Banned = ["vk", "scan", "flags", "RawKey", "KeyInput", "Key::", "mods", "input", "tracked", "believed", "Posted"];
		let mut Lines = 0;
		for (Name, Text) in sources() {
			for Stmt in log_statements(&code_of(Text)) {
				Lines += 1;
				for Word in Banned {
					assert!(!Stmt.contains(Word), "{Name}: a log line mentions `{Word}`: {Stmt}");
				}
			}
		}
		assert!(Lines > 0, "the scan found the log lines it is meant to check");

	}

	#[test]
	fn the_hook_callback_files_do_not_log_at_all() {
		for (Name, Text) in sources() {
			if ["machine.rs", "layer.rs", "shared.rs", "queue.rs", "mask.rs", "hook.rs", "chord.rs"].contains(&Name) {
				let Code = code_of(Text);
				for Banned in ["log::", "println!", "eprintln!", "dbg!"] {
					assert!(!Code.contains(Banned), "{Name} uses {Banned}");
				}
			}
		}
	}

	#[test]
	fn the_hook_callback_files_have_no_allocation_no_locks_and_nothing_that_waits() {
		for (Name, Text) in sources() {
			if !["machine.rs", "layer.rs", "shared.rs", "queue.rs", "mask.rs", "chord.rs"].contains(&Name) {
				continue;
			}
			let Code = code_of(Text);
			for Banned in [
				"Vec", "String", "format!", "vec!", "Box::new", "Arc::new", "Rc::new", ".to_string()", ".to_vec()", ".collect", ".clone()", "Mutex", "RwLock", ".lock()",
				"thread::sleep", ".recv(", ".join(", "thread::park", "Condvar", "Instant::now", "SystemTime", "CoCreateInstance", "CoInitialize",
			] {
				if Name == "shared.rs" && Banned == "Instant::now" {
					continue;
				}
				assert!(!Code.contains(Banned), "{Name} uses {Banned}");
			}
		}
	}

	#[test]
	fn nothing_but_hook_rs_installs_a_keyboard_hook() {
		for (Name, Text) in sources() {
			let Code = code_of(Text);
			let Installs = Code.contains("SetWindowsHookEx");
			assert_eq!(Installs, Name == "hook.rs", "{Name}");
		}
	}

	#[test]
	fn no_test_of_the_layer_starts_the_real_hook() {

		let Real = concat!("Low", "LevelHook");
		for (Name, Text) in sources() {
			if Name == "hook.rs" || Name == "mod.rs" {
				continue;
			}
			let Tests = Text.split("#[cfg(test)]").skip(1).collect::<Vec<_>>().join("\n");
			assert!(!Tests.contains(Real), "{Name}: a test mentions the real hook");
		}
		let Svc = include_str!("service.rs");
		let Tests = Svc.split("#[cfg(test)]").nth(1).unwrap_or_default();
		assert_eq!(Tests.matches("KeyService::system(").count(), 1);
		let After = Tests.split("KeyService::system(").nth(1).unwrap_or_default();
		assert!(!After.contains("set_wanted"), "the real service is never switched on in a test");

	}
}
