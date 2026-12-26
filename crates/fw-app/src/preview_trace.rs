use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

fn state() -> &'static Option<(Instant, Mutex<std::fs::File>)> {

	static S: OnceLock<Option<(Instant, Mutex<std::fs::File>)>> = OnceLock::new();
	S.get_or_init(|| {
		std::env::var_os("FOLDWICK_PREVIEW_TRACE")?;
		let Dir = std::env::var_os("FOLDWICK_CONFIG_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
		let _ = std::fs::create_dir_all(&Dir);
		let F = std::fs::OpenOptions::new().create(true).append(true).open(Dir.join("preview-trace.log")).ok()?;
		Some((Instant::now(), Mutex::new(F)))
	})

}

pub fn on() -> bool {
	state().is_some()
}

pub fn mark(Text: &str) {

	let Some((T0, F)) = state() else { return };
	if let Ok(mut F) = F.lock() {
		let _ = writeln!(F, "+{:>10.1} ms [{}] {Text}", T0.elapsed().as_secs_f64() * 1000.0, std::thread::current().name().unwrap_or("ui"));
	}

}

#[cfg(windows)]
fn cpu_times() -> Option<(u64, u64)> {

	use windows::Win32::Foundation::FILETIME;
	use windows::Win32::System::Threading::GetSystemTimes;
	let (mut Idle, mut Kernel, mut User) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
	unsafe { GetSystemTimes(Some(&mut Idle), Some(&mut Kernel), Some(&mut User)).ok()? };
	let N = |F: FILETIME| (u64::from(F.dwHighDateTime) << 32) | u64::from(F.dwLowDateTime);
	Some((N(Idle), N(Kernel) + N(User)))

}

#[cfg(not(windows))]
fn cpu_times() -> Option<(u64, u64)> {
	None
}

fn busy_percent(From: Option<(u64, u64)>) -> String {
	match (From, cpu_times()) {
		(Some((I0, T0)), Some((I1, T1))) if T1 > T0 => format!("{:.0} %", 100.0 * (1.0 - (I1 - I0) as f64 / (T1 - T0) as f64)),
		_ => "unknown".to_string(),
	}
}

#[cfg(windows)]
pub fn process_facts(What: &str) {

	if !on() {
		return;
	}
	use windows::Win32::System::Threading::{
		GetCurrentProcess, GetPriorityClass, GetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
	};
	unsafe {
		let Me = GetCurrentProcess();
		let Class = GetPriorityClass(Me);
		let mut St = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: 0, StateMask: 0 };
		let IsOk = GetProcessInformation(Me, ProcessPowerThrottling, &mut St as *mut _ as *mut std::ffi::c_void, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32).is_ok();
		mark(&format!(
			"{What}: process priority class 0x{Class:x} (0x20 normal, 0x4000 below normal, 0x40 idle), power throttling control 0x{:x} state 0x{:x} (asked ok: {IsOk})",
			St.ControlMask, St.StateMask
		));
	}

}

#[derive(Default)]
pub struct PaneTrace {
	seq: u32,
	selected_at: Option<Instant>,
	cpu_at_select: Option<(u64, u64)>,
	asked: bool,
	shown: bool,
}

impl PaneTrace {
	pub fn selected(&mut self, Ext: &str, Size: u64) {

		if !on() {
			return;
		}
		self.seq += 1;
		self.selected_at = Some(Instant::now());
		self.cpu_at_select = cpu_times();
		self.asked = false;
		self.shown = false;
		mark(&format!("pane #{} selected: .{Ext}, {} KB", self.seq, Size / 1024));

	}

	pub fn asked(&mut self, Px: u32, Urgent: bool, Held: bool) {

		if !on() || self.asked || self.selected_at.is_none() {
			return;
		}
		self.asked = true;
		let Since = self.selected_at.map_or(0.0, |T| T.elapsed().as_secs_f64() * 1000.0);
		mark(&format!("pane #{} asks for the picture at {Px} px (urgent lane: {Urgent}), {Since:.1} ms after selecting; previous picture held meanwhile: {Held}", self.seq));

	}

	pub fn shown(&mut self) {

		if !on() || self.shown || self.selected_at.is_none() {
			return;
		}
		self.shown = true;
		let Since = self.selected_at.map_or(0.0, |T| T.elapsed().as_secs_f64() * 1000.0);
		mark(&format!("pane #{} PICTURE IN HAND {Since:.1} ms after selecting; the machine was {} busy meanwhile", self.seq, busy_percent(self.cpu_at_select)));

	}
}

pub fn pool_answer(Urgent: bool, Dropped: bool, IsOk: bool, Waited: Duration, Took: Duration) {

	if !on() {
		return;
	}
	let Slow = Waited > Duration::from_millis(500) || Took > Duration::from_millis(250);
	if Urgent || Slow {
		mark(&format!(
			"pool answer: {} lane, dropped {Dropped}, picture {IsOk}, waited {:.1} ms in the queue, made in {:.1} ms",
			if Urgent { "urgent" } else { "worker" },
			Waited.as_secs_f64() * 1000.0,
			Took.as_secs_f64() * 1000.0
		));
	}

}
