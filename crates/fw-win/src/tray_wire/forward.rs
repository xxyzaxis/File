use super::{TrayRequest, WireError, parse_copydata, TRAY_CLASS};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
	pub hwnd: isize,
	pub class: String,
	pub pid: u32,
	pub exe: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfIdentity {
	pub hwnd: isize,
	pub pid: u32,
	pub exe: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PickPolicy {
	pub accept_other_hosts: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
	Real,
	Unknown,
	OtherHost,
	Ours,
	WrongClass,
}

fn same_exe(a: &str, B: &str) -> bool {

	let Name = |S: &str| S.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
	!Name(a).is_empty() && Name(a) == Name(B)

}

pub fn judge(W: &WindowInfo, Me: &SelfIdentity) -> Verdict {

	if W.class != TRAY_CLASS {
		return Verdict::WrongClass;
	}
	if W.hwnd == Me.hwnd || W.pid == Me.pid || W.exe.as_deref().is_some_and(|E| same_exe(E, &Me.exe)) {
		return Verdict::Ours;
	}
	match W.exe.as_deref() {
		Some(E) if same_exe(E, "explorer.exe") => Verdict::Real,
		Some(_) => Verdict::OtherHost,
		None => Verdict::Unknown,
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
	Forward { target: isize },
	Refuse { reply: isize },
}

pub fn pick_real_tray(Candidates: &[WindowInfo], Me: &SelfIdentity, Policy: PickPolicy) -> Option<isize> {

	let mut Best: Option<(u8, isize)> = None;
	for W in Candidates {
		let Rank = match judge(W, Me) {
			Verdict::Real => 0,
			Verdict::Unknown => 1,
			Verdict::OtherHost if Policy.accept_other_hosts => 2,
			_ => continue,
		};
		if Best.is_none_or(|(R, _)| Rank < R) {
			Best = Some((Rank, W.hwnd));
		}
	}
	Best.map(|(_, H)| H)

}

pub fn decide(Candidates: &[WindowInfo], Me: &SelfIdentity, Policy: PickPolicy) -> Action {
	match pick_real_tray(Candidates, Me, Policy) {
		Some(Target) => Action::Forward { target: Target },
		None => Action::Refuse { reply: 0 },
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
	pub parsed: Result<TrayRequest, WireError>,
	pub action: Action,
}

pub fn plan(DwData: usize, Bytes: &[u8], Candidates: &[WindowInfo], Me: &SelfIdentity, Policy: PickPolicy) -> Plan {
	Plan { parsed: parse_copydata(DwData, Bytes), action: decide(Candidates, Me, Policy) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
	Send,
	Post,
	Local,
}

pub const WM_TRAY_LOAD_IN_PROC: u32 = 0x0400u32 + 238;
const WM_USER_POSTED: u32 = 0x0400u32 + 372;

pub const LOCAL_LOG_LIMIT: usize = 256;

pub fn is_registered_message(Msg: u32) -> bool {
	(0xC000u32..=0xFFFF).contains(&Msg)
}

pub fn shared_atom_owner_pid(AtomName: &str) -> Option<u32> {

	let Bytes = AtomName.as_bytes();
	if Bytes.len() != 32 {
		return None;
	}
	let mut Raw = [0u8; 24];
	let mut Acc: u32 = 0;
	let mut Bits: u32 = 0;
	let mut Out = 0usize;
	for &Ch in Bytes {
		let V: u32 = match Ch {
			b'`' => 0,
			0x21..=0x5F => u32::from(Ch - 0x20),
			_ => return None,
		};
		Acc |= V << Bits;
		Bits += 6;
		while Bits >= 8 {
			Raw[Out] = Acc as u8;
			Out += 1;
			Acc >>= 8;
			Bits -= 8;
		}
	}
	let Magic = u64::from_le_bytes(Raw[0..8].try_into().ok()?);
	if Magic != 0x4352_414Du64 {
		return None;
	}
	let Pid = u64::from_le_bytes(Raw[16..24].try_into().ok()?);
	u32::try_from(Pid).ok()

}

pub fn method_for(Msg: u32, TaskbarCreated: u32) -> Method {

	if Msg == TaskbarCreated && TaskbarCreated != 0 {
		return Method::Local;
	}
	match Msg {
		0x004Au32 | 0x0111u32 | 0x001Cu32 => Method::Send,
		WM_USER_POSTED => Method::Post,
		M if (0x0400u32..0xC000u32).contains(&M) => Method::Send,
		_ => Method::Local,
	}

}

pub fn should_log_local(Msg: u32, TaskbarCreated: u32, Seen: &mut std::collections::HashSet<u32>) -> bool {

	if !is_registered_message(Msg) || (Msg == TaskbarCreated && TaskbarCreated != 0) || Seen.len() >= LOCAL_LOG_LIMIT {
		return false;
	}
	Seen.insert(Msg)

}

pub fn real_tray_present(Candidates: &[WindowInfo], Me: &SelfIdentity) -> bool {
	Candidates.iter().any(|W| judge(W, Me) == Verdict::Real)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
	Delivered(isize),
	TimedOut,
	TargetGone,
	Posted,
}

pub fn reply_for(Outcome: Outcome) -> isize {
	match Outcome {
		Outcome::Delivered(R) => R,
		Outcome::TimedOut | Outcome::TargetGone | Outcome::Posted => 0,
	}
}

pub fn should_retry(Outcome: Outcome) -> bool {
	matches!(Outcome, Outcome::TargetGone)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::tray_wire::XorShift;
	use crate::tray_wire::notify::tests_support::golden_full;

	fn me() -> SelfIdentity {
		SelfIdentity { hwnd: 100, pid: 5000, exe: "tray_spy.exe".into() }
	}

	fn win(Hwnd: isize, Pid: u32, Exe: Option<&str>) -> WindowInfo {
		WindowInfo { hwnd: Hwnd, class: TRAY_CLASS.into(), pid: Pid, exe: Exe.map(str::to_string) }
	}

	const P: PickPolicy = PickPolicy { accept_other_hosts: false };

	#[test]
	fn explorers_window_is_picked() {

		let c = [win(100, 5000, Some("tray_spy.exe")), win(200, 1234, Some("explorer.exe"))];
		assert_eq!(pick_real_tray(&c, &me(), P), Some(200));
		assert_eq!(decide(&c, &me(), P), Action::Forward { target: 200 });

	}

	#[test]
	fn never_forwards_to_ourselves() {

		let c = [win(100, 5000, Some("tray_spy.exe"))];
		assert_eq!(pick_real_tray(&c, &me(), P), None);
		assert_eq!(decide(&c, &me(), P), Action::Refuse { reply: 0 });
		let c = [win(100, 1, Some("explorer.exe"))];
		assert_eq!(pick_real_tray(&c, &me(), P), None);
		let c = [win(101, 5000, None), win(102, 5000, Some("explorer.exe"))];
		assert_eq!(pick_real_tray(&c, &me(), P), None);

	}

	#[test]
	fn a_second_copy_of_the_same_program_is_not_a_target() {

		let c = [win(300, 6000, Some(r"C:\x\TRAY_SPY.EXE")), win(200, 1234, Some("explorer.exe"))];
		assert_eq!(judge(&c[0], &me()), Verdict::Ours);
		assert_eq!(pick_real_tray(&c, &me(), P), Some(200));
		let Only = [win(300, 6000, Some("tray_spy.exe"))];
		assert_eq!(pick_real_tray(&Only, &me(), PickPolicy { accept_other_hosts: true }), None);

	}

	#[test]
	fn explorer_beats_unknown_beats_other_hosts_regardless_of_z_order() {

		let Other = win(10, 1, Some("retrobar.exe"));
		let Unknown = win(20, 2, None);
		let real = win(30, 3, Some("Explorer.EXE"));
		let All = PickPolicy { accept_other_hosts: true };
		assert_eq!(pick_real_tray(&[Other.clone(), Unknown.clone(), real.clone()], &me(), All), Some(30));
		assert_eq!(pick_real_tray(&[Other.clone(), Unknown.clone()], &me(), All), Some(20));
		assert_eq!(pick_real_tray(std::slice::from_ref(&Other), &me(), All), Some(10));
		assert_eq!(pick_real_tray(std::slice::from_ref(&Other), &me(), P), None);
		assert_eq!(pick_real_tray(&[Other, Unknown.clone()], &me(), P), Some(20));
		let Real2 = win(31, 4, Some("explorer.exe"));
		assert_eq!(pick_real_tray(&[real, Real2], &me(), P), Some(30));

	}

	#[test]
	fn the_class_is_checked_not_assumed() {

		let mut W = win(200, 1234, Some("explorer.exe"));
		W.class = "Shell_SecondaryTrayWnd".into();
		assert_eq!(judge(&W, &me()), Verdict::WrongClass);
		W.class = "shell_traywnd".into();
		assert_eq!(judge(&W, &me()), Verdict::WrongClass, "class names compare exactly");
		assert_eq!(pick_real_tray(&[W], &me(), P), None);

	}

	#[test]
	fn exe_paths_and_cases_compare_by_file_name() {

		assert!(same_exe(r"C:\Windows\explorer.exe", "EXPLORER.EXE"));
		assert!(same_exe("C:/Windows/explorer.exe", "explorer.exe"));
		assert!(!same_exe("explorer.exe", "explorer.exe.bak"));
		assert!(!same_exe("", ""), "empty names never match");
		assert!(!same_exe(r"C:\x\", r"C:\y\"));

	}

	#[test]
	fn nobody_to_forward_to_refuses_with_zero() {
		assert_eq!(decide(&[], &me(), P), Action::Refuse { reply: 0 });
	}

	#[test]
	fn a_parse_error_never_changes_the_action() {

		let c = [win(200, 1234, Some("explorer.exe"))];
		let Want = Action::Forward { target: 200 };
		for (Dw, Bytes) in [
			(1usize, vec![]),
			(1, vec![1, 2, 3]),
			(1, vec![0; 964]),
			(0, vec![9; 10]),
			(2, vec![]),
			(3, vec![0xFF; 5]),
			(77, vec![1; 40]),
			(usize::MAX, vec![]),
		] {
			let p = plan(Dw, &Bytes, &c, &me(), P);
			assert!(p.parsed.is_err(), "{Dw} {Bytes:?}");
			assert_eq!(p.action, Want);
		}
		let p = plan(1, &golden_full(), &[], &me(), P);
		assert!(p.parsed.is_ok());
		assert_eq!(p.action, Action::Refuse { reply: 0 });

	}

	#[test]
	fn random_input_always_gets_an_action() {

		let mut Rng = XorShift(0x1234_5678_9ABC_DEF1);
		let c = [win(200, 1234, Some("explorer.exe"))];
		for _ in 0..5_000 {
			let N = Rng.below(1500) as usize;
			let Bytes = Rng.bytes(N);
			let Dw = Rng.below(8) as usize;
			assert_eq!(plan(Dw, &Bytes, &c, &me(), P).action, Action::Forward { target: 200 });
		}

	}

	#[test]
	fn forwarding_methods() {

		assert_eq!(method_for(0x004A, 0xC0BEu32), Method::Send, "WM_COPYDATA");
		assert_eq!(method_for(0x0111, 0xC0BEu32), Method::Send, "WM_COMMAND");
		assert_eq!(method_for(0x001C, 0xC0BEu32), Method::Send, "WM_ACTIVATEAPP");
		assert_eq!(method_for(0x0400 + 50, 0xC0BEu32), Method::Send, "taskbar button messages");
		assert_eq!(method_for(0x0400 + 372, 0xC0BEu32), Method::Post);
		assert_eq!(method_for(0x0400, 0xC0BEu32), Method::Send);
		assert_eq!(method_for(0x7FFF, 0xC0BEu32), Method::Send, "the last WM_USER-range message");

	}

	#[test]
	fn the_wm_app_range_is_private_to_the_window_and_is_passed_on() {

		assert_eq!(method_for(0x8000, 0xC0BEu32), Method::Send);
		assert_eq!(method_for(0xBFFF, 0xC0BEu32), Method::Send);
		assert_eq!(method_for(0x9123, 0), Method::Send, "also when TaskbarCreated could not be registered");

	}

	#[test]
	fn registered_messages_stay_local_but_are_reported_once() {

		assert_eq!(method_for(0xC000, 0xC0BEu32), Method::Local, "registered messages");
		assert_eq!(method_for(0xFFFF, 0xC0BEu32), Method::Local);
		assert_eq!(method_for(u32::MAX, 0xC0BEu32), Method::Local);
		assert!(is_registered_message(0xC000) && is_registered_message(0xFFFF));
		assert!(!is_registered_message(0xBFFF) && !is_registered_message(0x0400) && !is_registered_message(u32::MAX));
		let mut Seen = std::collections::HashSet::new();
		assert!(should_log_local(0xC123, 0xC0BEu32, &mut Seen));
		assert!(!should_log_local(0xC123, 0xC0BEu32, &mut Seen));
		assert!(should_log_local(0xC124, 0xC0BEu32, &mut Seen));
		assert!(!should_log_local(0xC0BEu32, 0xC0BEu32, &mut Seen));
		assert!(!should_log_local(0x0014, 0xC0BEu32, &mut Seen));
		assert!(!should_log_local(0x0400, 0xC0BEu32, &mut Seen));
		for M in 0xC000..=0xFFFFu32 {
			should_log_local(M, 0xC0BEu32, &mut Seen);
		}
		assert!(Seen.len() <= LOCAL_LOG_LIMIT);

	}

	#[test]
	fn only_explorers_own_window_opens_the_gate() {

		let Unknown = win(20, 2, None);
		let Other = win(10, 1, Some("retrobar.exe"));
		let real = win(30, 3, Some("explorer.exe"));
		let Mine = win(100, 5000, Some("tray_spy.exe"));
		assert!(real_tray_present(&[Mine.clone(), real], &me()));
		assert!(!real_tray_present(&[Unknown, Other, Mine], &me()));
		assert!(!real_tray_present(&[], &me()));

	}

	#[test]
	fn taskbar_created_and_housekeeping_stay_local() {

		assert_eq!(method_for(0xC0BEu32, 0xC0BEu32), Method::Local);
		for M in [0x0001u32, 0x0002, 0x0005, 0x000F, 0x0010, 0x0014, 0x001A, 0x0046, 0x0047, 0x0113, 0x007E, 0x0214, 0x0081, 0x0083, 0x0085, 0x00FF] {
			assert_eq!(method_for(M, 0xC0BEu32), Method::Local, "{M:#x}");
		}
		assert_eq!(method_for(0, 0), Method::Local);
		assert_eq!(method_for(0xC123, 0), Method::Local);

	}

	#[test]
	fn replies_come_from_the_target_or_are_zero() {

		assert_eq!(reply_for(Outcome::Delivered(1)), 1);
		assert_eq!(reply_for(Outcome::Delivered(0)), 0);
		assert_eq!(reply_for(Outcome::Delivered(-5)), -5);
		assert_eq!(reply_for(Outcome::Delivered(0x0003_0001)), 0x0003_0001);
		assert_eq!(reply_for(Outcome::TimedOut), 0);
		assert_eq!(reply_for(Outcome::TargetGone), 0);
		assert_eq!(reply_for(Outcome::Posted), 0);
		assert!(should_retry(Outcome::TargetGone));
		assert!(!should_retry(Outcome::TimedOut), "a hung target is not asked twice: the sender is waiting");
		assert!(!should_retry(Outcome::Delivered(0)));

	}

	#[test]
	fn shared_atom_owner_pid_decodes_real_shcore_marc_atoms_and_rejects_others() {

		assert_eq!(shared_atom_owner_pid("-%D4#!`````B8````````0Y6````````"), Some(23444));
		assert_eq!(shared_atom_owner_pid("-%D4#!`````$0````````@+6````````"), Some(22712));
		assert_eq!(shared_atom_owner_pid("-%D4#!`````#C````````P4)````````"), Some(9548));
		assert_eq!(shared_atom_owner_pid("TaskbarCreated"), None);
		assert_eq!(shared_atom_owner_pid(""), None);
		assert_eq!(shared_atom_owner_pid("-%D4#!`````B8````````0Y6```````"), None);
		assert_eq!(shared_atom_owner_pid("-%D4#!`````B8````````0Y6`````````"), None);
		assert_eq!(shared_atom_owner_pid("`````````B8````````0Y6``````````"), None);
		assert_eq!(shared_atom_owner_pid("-%D4#!`````B8````````0Y6```````~"), None);

	}
}
