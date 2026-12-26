use std::path::{Path, PathBuf};

fn root() -> PathBuf {
	PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn code_of(path: &Path) -> String {

	let Text = std::fs::read_to_string(path).unwrap_or_else(|E| panic!("{}: {E}", path.display()));
	Text.lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")

}

fn rust_files(Dir: &Path, Out: &mut Vec<PathBuf>) {

	let Ok(Rd) = std::fs::read_dir(Dir) else { return };
	for E in Rd.flatten() {
		let P = E.path();
		if P.is_dir() {
			rust_files(&P, Out);
		} else if P.extension().is_some_and(|X| X == "rs") {
			Out.push(P);
		}
	}

}

fn all(Sub: &str) -> Vec<PathBuf> {

	let mut V = Vec::new();
	rust_files(&root().join(Sub), &mut V);
	V

}

const WINDOW_CHANGING: &[&str] = &["SetWindowPos", "ShowWindow", "SendMessage", "PostMessage", "SendNotifyMessage", "SetWindowLong", "MoveWindow", "DestroyWindow", "CloseWindow", "EndTask"];

#[test]
fn only_tbwin_changes_a_window_and_only_once_in_one_place() {

	for F in all("src") {
		let Name = F.strip_prefix(root()).unwrap().to_string_lossy().replace('\\', "/");
		let Code = code_of(&F);
		for Bad in WINDOW_CHANGING {
			if Code.contains(Bad) && Name != "src/win/tbwin.rs" {
				let Allowed = matches!(Name.as_str(), "src/win/hotkey.rs" | "src/win/ui.rs" | "src/win/procs.rs") && !Bad.contains("SetWindowPos");
				assert!(Allowed, "{Name} mentions {Bad}");
			}
		}
	}
	let Tb = code_of(&root().join("src/win/tbwin.rs"));
	assert_eq!(Tb.matches("SetWindowPos(").count(), 1, "one call, in one place");
	assert!(Tb.contains("SWP_ASYNCWINDOWPOS") && Tb.contains("SWP_NOZORDER") && Tb.contains("SWP_NOACTIVATE"));
	for Bad in ["ShowWindow", "SendMessage", "PostMessage", "ABM_", "SHAppBarMessage", "SystemParametersInfo", "Reg", "SetWindowLong", "MoveWindow"] {
		assert!(!Tb.contains(Bad), "tbwin.rs mentions {Bad}");
	}

}

#[test]
fn nothing_in_tests_or_examples_acts_on_a_window() {

	let This = root().join("tests").join("tb_static.rs");
	let mut Files = all("tests");
	Files.extend(all("examples"));
	for F in Files {
		if F == This {
			continue;
		}
		let Code = code_of(&F);
		let ListedAsData = F.file_name().is_some_and(|N| N == "dryrun_proof.rs");
		let Api: &[&str] = if ListedAsData { &[] } else { WINDOW_CHANGING };
		for Bad in Api.iter().chain(["set_visible", "RealTaskbar", "sweep_show_all", "show_recorded", ".hide(", "show_and_verify", "SWP_HIDEWINDOW", "SWP_SHOWWINDOW"].iter()) {
			assert!(!Code.contains(Bad), "{} mentions {Bad}", F.display());
		}
	}

}

#[test]
fn the_probe_only_lists() {

	let Code = code_of(&root().join("examples").join("taskbar_probe.rs"));
	assert!(Code.contains("list_taskbar_windows"));
	assert!(Code.contains("ShellStateFile::peek") && !Code.contains("::load("), "the state file is peeked, never moved or written");
	for Bad in [".save(", "fs::write", "create_dir", "Command::new", "CreateWindow", "RegisterHotKey"] {
		assert!(!Code.contains(Bad), "the probe mentions {Bad}");
	}

}

#[test]
fn the_guard_changes_no_persistent_taskbar_setting() {
	for F in all("src") {
		let Code = code_of(&F);
		let Name = F.strip_prefix(root()).unwrap().to_string_lossy().replace('\\', "/");
		assert!(!Code.contains("ABM_SETSTATE") && !Code.contains("SHAppBarMessage"), "{Name} touches the app-bar state");
		if Code.contains("SPI_SETWORKAREA") {
			assert!(Name == "src/win/workarea.rs", "{Name} sets the work area");
			assert!(!Code.contains("SPIF_UPDATEINIFILE"), "the work area must not be written to the profile");
		}
	}
}

#[test]
fn the_guard_sets_the_work_area_as_a_per_monitor_aware_caller() {

	let Code = code_of(&root().join("src/win/workarea.rs"));
	assert!(Code.contains("SetThreadDpiAwarenessContext") && Code.contains("DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2"));
	let AtSet = Code.find("SPI_SETWORKAREA, 0").expect("the call");
	let AtAware = Code.find("SetThreadDpiAwarenessContext(DPI").expect("awareness");
	assert!(AtAware < AtSet, "aware first, then the call");

}
