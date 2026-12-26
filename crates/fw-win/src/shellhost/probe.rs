use std::path::Path;

use fw_core::desktop::registry::{Hive, RegRead};
use serde_json::{Value, json};

use super::mode::{Owner, ShellMode};
use crate::desktop::monitors::MonitorInfo;

pub const GUARD_EXE: &str = "foldwick-shellguard.exe";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
	pub mode: ShellMode,
	pub requested_mode: Option<String>,
	pub session: u32,
	pub build: Option<String>,
	pub shell_window: Option<Owner>,
	pub tray_window: Option<Owner>,
	pub shell_value_user: Option<String>,
	pub shell_value_machine: Option<String>,
	pub override_shell_policy: Option<u32>,
	pub monitors: Vec<MonitorInfo>,
	pub guard_next_to_exe: bool,
	pub settings_on: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Inputs {
	pub requested_mode: Option<String>,
	pub settings_on: Vec<String>,
}

fn nonempty(S: Option<String>) -> Option<String> {
	S.filter(|V| !V.trim().is_empty())
}

fn file_name_of(Value: &str) -> String {

	let V = Value.trim().trim_start_matches('"');
	let Program = if let Some((Quoted, _)) = Value.trim().strip_prefix('"').and_then(|R| R.split_once('"')) { Quoted } else { V.split_whitespace().next().unwrap_or(V) };
	Program.rsplit(['\\', '/']).next().unwrap_or(Program).to_string()

}

impl Report {
	#[allow(clippy::too_many_arguments)]
	pub fn build(
		Reg: &dyn RegRead,
		Mode: ShellMode,
		Session: u32,
		ShellWindow: Option<Owner>,
		TrayWindow: Option<Owner>,
		Monitors: Vec<MonitorInfo>,
		ExeDir: Option<&Path>,
		GuardExists: &dyn Fn(&Path) -> bool,
		Inputs: Inputs,
	) -> Report {

		let build = Reg.string(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuild").map(|B| match Reg.dword(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "UBR") {
			Some(U) => format!("{B}.{U}"),
			None => B,
		});
		Report {
			mode: Mode,
			requested_mode: Inputs.requested_mode,
			session: Session,
			build,
			shell_window: ShellWindow,
			tray_window: TrayWindow,
			shell_value_user: nonempty(Reg.string(Hive::CurrentUser, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon", "Shell")),
			shell_value_machine: nonempty(Reg.string(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon", "Shell")),
			override_shell_policy: Reg.dword(Hive::LocalMachine, r"SOFTWARE\Microsoft\PolicyManager\current\device\WindowsLogon", "OverrideShellProgram"),
			monitors: Monitors,
			guard_next_to_exe: ExeDir.is_some_and(|D| GuardExists(&D.join(GUARD_EXE))),
			settings_on: Inputs.settings_on,
		}

	}

	pub fn to_json(&self) -> Value {

		let Owner = |O: &Option<Owner>| match O {
			None => Value::Null,
			Some(O) => json!({ "class": O.class, "program": O.program, "own_process": O.own_process }),
		};
		let rect = |L: i32, T: i32, R: i32, B: i32| json!({ "left": L, "top": T, "right": R, "bottom": B, "width": R - L, "height": B - T });
		json!({
			"mode": self.mode.name(),
			"requested_mode": self.requested_mode,
			"session": self.session,
			"build": self.build,
			"shell_window": Owner(&self.shell_window),
			"tray_window": Owner(&self.tray_window),
			"winlogon_shell": { "user": self.shell_value_user.as_deref().map(file_name_of), "machine": self.shell_value_machine.as_deref().map(file_name_of), "policy_override": self.override_shell_policy },
			"monitors": self.monitors.iter().enumerate().map(|(i, m)| json!({
				"index": i + 1,
				"primary": m.primary,
				"rect": rect(m.rect.left, m.rect.top, m.rect.right, m.rect.bottom),
				"work_area": rect(m.work.left, m.work.top, m.work.right, m.work.bottom),
				"dpi": m.dpi,
				"scale_percent": m.scale_percent,
			})).collect::<Vec<_>>(),
			"guard": { "program": GUARD_EXE, "next_to_exe": self.guard_next_to_exe },
			"settings_on": self.settings_on,
		})

	}

	pub fn to_pretty_string(&self) -> String {
		serde_json::to_string_pretty(&self.to_json()).unwrap_or_default()
	}
}

pub fn gather(Inputs: Inputs) -> Report {

	crate::desktop::monitors::make_process_per_monitor_aware();
	let ExeDir = std::env::current_exe().ok().and_then(|P| P.parent().map(Path::to_path_buf));
	let ShellWindow = super::mode::shell_window_owner();
	let Mode = super::mode::decide(ShellWindow.as_ref(), &crate::startup::system::windows_dir());
	Report::build(
		&crate::desktop::registry::SystemRegistry,
		Mode,
		crate::single_instance::session_id(),
		ShellWindow,
		super::mode::tray_window_owner(),
		crate::desktop::monitors::list(),
		ExeDir.as_deref(),
		&|P| P.is_file(),
		Inputs,
	)

}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::desktop::geom::Rect;
	use fw_core::desktop::registry::MemRegistry;

	fn monitor(Primary: bool, rect: Rect) -> MonitorInfo {
		MonitorInfo { device_key: "SECRET-DEVICE-KEY".into(), adapter_name: r"\\.\DISPLAY1".into(), rect, work: Rect::new(rect.left, rect.top, rect.right, rect.bottom - 48), primary: Primary, dpi: 96, scale_percent: 100 }
	}
	fn explorer() -> Owner {
		Owner { class: "Progman".into(), program: "explorer.exe".into(), path: Some(r"C:\Windows\explorer.exe".into()), pid: 4242, own_process: false }
	}
	fn tray() -> Owner {
		Owner { class: "Shell_TrayWnd".into(), ..explorer() }
	}
	fn reg() -> MemRegistry {
		MemRegistry::new()
			.with_string(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuild", "26300")
			.with_dword(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "UBR", 9974)
			.with_string(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon", "Shell", "explorer.exe")
	}

	fn build(Reg: &MemRegistry, Guard: bool, Inputs: Inputs) -> Report {
		Report::build(
			Reg,
			ShellMode::Beside,
			1,
			Some(explorer()),
			Some(tray()),
			vec![monitor(true, Rect::new(0, 0, 2560, 1440)), monitor(false, Rect::new(2560, -618, 4000, 1942))],
			Some(Path::new(r"C:\Users\someone\app")),
			&|P| Guard && P.ends_with(GUARD_EXE),
			Inputs,
		)
	}

	#[test]
	fn the_report_says_what_was_found() {

		let R = build(&reg(), true, Inputs { requested_mode: Some("shell".into()), settings_on: vec!["shell_desktop_cover".into()] });
		assert_eq!(R.build.as_deref(), Some("26300.9974"));
		assert_eq!(R.shell_value_user, None, "not set for the user");
		assert_eq!(R.shell_value_machine.as_deref(), Some("explorer.exe"));
		assert_eq!(R.override_shell_policy, None);
		assert!(R.guard_next_to_exe);
		let J = R.to_json();
		assert_eq!(J["mode"], "beside");
		assert_eq!(J["requested_mode"], "shell");
		assert_eq!(J["shell_window"]["program"], "explorer.exe");
		assert_eq!(J["shell_window"]["class"], "Progman");
		assert_eq!(J["tray_window"]["class"], "Shell_TrayWnd");
		assert_eq!(J["monitors"].as_array().unwrap().len(), 2);
		assert_eq!(J["monitors"][1]["rect"]["left"], 2560);
		assert_eq!(J["monitors"][1]["rect"]["top"], -618);
		assert_eq!(J["monitors"][1]["work_area"]["height"], 2560 - 48);
		assert_eq!(J["guard"]["next_to_exe"], true);
		assert_eq!(J["settings_on"][0], "shell_desktop_cover");

	}

	#[test]
	fn nothing_that_belongs_to_the_user_leaks_into_the_report() {

		let Text = build(&reg(), false, Inputs::default()).to_pretty_string();
		assert!(!Text.contains("someone"), "no path with a user name");
		assert!(!Text.contains("SECRET-DEVICE-KEY"), "no device identifiers");
		assert!(!Text.contains("C:\\\\Windows"), "no paths at all");
		assert!(!Text.contains("4242"), "no process ids");

	}

	#[test]
	fn a_missing_guard_a_missing_shell_and_an_unset_policy_are_reported_as_such() {

		let R = Report::build(&MemRegistry::new(), ShellMode::Shell, 2, None, None, vec![], None, &|_| true, Inputs::default());
		assert!(!R.guard_next_to_exe, "no exe directory, no guard");
		let J = R.to_json();
		assert!(J["shell_window"].is_null() && J["tray_window"].is_null());
		assert!(J["build"].is_null());
		assert_eq!(J["mode"], "shell");
		assert_eq!(J["monitors"].as_array().unwrap().len(), 0);
		let R = build(&reg(), false, Inputs::default());
		assert!(!R.guard_next_to_exe);

	}

	#[test]
	fn an_organisations_shell_policy_and_a_users_shell_value_are_both_shown() {

		let R = MemRegistry::new()
			.with_string(Hive::CurrentUser, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon", "Shell", r"C:\x\foldwick-shellguard.exe")
			.with_dword(Hive::LocalMachine, r"SOFTWARE\Microsoft\PolicyManager\current\device\WindowsLogon", "OverrideShellProgram", 1);
		let Rep = build(&R, true, Inputs::default());
		assert_eq!(Rep.override_shell_policy, Some(1));
		assert!(Rep.shell_value_user.is_some());
		let J = Rep.to_json();
		assert_eq!(J["winlogon_shell"]["policy_override"], 1);
		assert_eq!(J["winlogon_shell"]["user"], "foldwick-shellguard.exe");

	}

	#[test]
	fn a_shell_value_is_printed_as_its_program_name() {

		assert_eq!(file_name_of("explorer.exe"), "explorer.exe");
		assert_eq!(file_name_of(r"C:\Users\Ada\AppData\Local\foldwick\shell\guard.exe"), "guard.exe");
		assert_eq!(file_name_of(r#""C:\Program Files\x\guard.exe" --flag"#), "guard.exe");
		assert_eq!(file_name_of(r"C:\Users\Ada\guard.exe --flag"), "guard.exe");
		assert_eq!(file_name_of(""), "");

	}

	#[test]
	fn an_empty_shell_value_counts_as_not_set() {

		let R = MemRegistry::new().with_string(Hive::CurrentUser, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon", "Shell", "  ");
		assert_eq!(build(&R, false, Inputs::default()).shell_value_user, None);

	}

	#[test]
	fn the_real_report_can_be_made_and_printed() {

		let R = gather(Inputs::default());
		assert!(!R.monitors.is_empty());
		let Text = R.to_pretty_string();
		assert!(Text.contains("\"mode\""));
		assert!(R.build.is_some());

	}
}
