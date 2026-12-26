use std::time::{Duration, Instant};

use super::mode::{self, Owner, ShellMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppCommand {
	VolumeMute,
	VolumeDown,
	VolumeUp,
	MediaNext,
	MediaPrevious,
	MediaStop,
	MediaPlayPause,
	Other(u16),
}

impl AppCommand {
	pub fn from_code(Code: u16) -> AppCommand {
		match Code {
			8 => AppCommand::VolumeMute,
			9 => AppCommand::VolumeDown,
			10 => AppCommand::VolumeUp,
			11 => AppCommand::MediaNext,
			12 => AppCommand::MediaPrevious,
			13 => AppCommand::MediaStop,
			14 => AppCommand::MediaPlayPause,
			N => AppCommand::Other(N),
		}
	}
}

pub fn command_of_lparam(Lparam: isize) -> u16 {
	(((Lparam as usize >> 16) & 0xFFFF) as u16) & !0xF000
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaAction {
	Next,
	Previous,
	PlayPause,
	Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeAction {
	Up,
	Down,
	ToggleMute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
	Nothing,
	Media(MediaAction),
	Volume(VolumeAction),
	AppKey(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
	Explorer,
	Foreign,
	Nobody,
}

pub fn shell_of(Owner: Option<&Owner>, WindowsDir: &str) -> Shell {
	match Owner {
		None => Shell::Nobody,
		Some(O) if O.own_process => Shell::Nobody,
		Some(O) => match mode::decide(Some(O), WindowsDir) {
			ShellMode::Beside => Shell::Explorer,
			ShellMode::Shell if O.program.eq_ignore_ascii_case("ShellAppRuntime.exe") => Shell::Nobody,
			ShellMode::Shell => Shell::Foreign,
		},
	}
}

pub fn shell_now() -> Shell {
	shell_of(mode::shell_window_owner().as_ref(), &crate::startup::system::windows_dir())
}

pub fn decide(Command: AppCommand, Shell: Shell) -> Do {

	if Shell != Shell::Nobody {
		return Do::Nothing;
	}
	match Command {
		AppCommand::MediaNext => Do::Media(MediaAction::Next),
		AppCommand::MediaPrevious => Do::Media(MediaAction::Previous),
		AppCommand::MediaPlayPause => Do::Media(MediaAction::PlayPause),
		AppCommand::MediaStop => Do::Media(MediaAction::Stop),
		AppCommand::VolumeUp => Do::Volume(VolumeAction::Up),
		AppCommand::VolumeDown => Do::Volume(VolumeAction::Down),
		AppCommand::VolumeMute => Do::Volume(VolumeAction::ToggleMute),
		AppCommand::Other(N) => Do::AppKey(N),
	}

}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppKeyValues {
	pub shell_execute: Option<String>,
	pub association: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppKeyLaunch {
	Run(String),
	Association(String),
}

pub const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";

pub fn app_key_launch(Code: u16, User: &AppKeyValues, Machine: &AppKeyValues) -> Option<AppKeyLaunch> {

	let Given = |v: &Option<String>| v.as_deref().map(str::trim).filter(|S| !S.is_empty()).map(str::to_string);
	for v in [User, Machine] {
		if let Some(S) = Given(&v.shell_execute) {
			return Some(AppKeyLaunch::Run(S));
		}
		if let Some(a) = Given(&v.association) {
			return Some(AppKeyLaunch::Association(a));
		}
	}
	match Code {
		7 => Some(AppKeyLaunch::Association("http".into())),
		15 => Some(AppKeyLaunch::Association("mailto".into())),
		17 => Some(AppKeyLaunch::Run(THIS_PC.into())),
		18 => Some(AppKeyLaunch::Run("calc.exe".into())),
		_ => None,
	}

}

pub fn is_shell_place(S: &str) -> bool {
	S.starts_with("::") || S.get(..6).is_some_and(|P| P.eq_ignore_ascii_case("shell:"))
}

fn app_key_values(Root: &windows_registry::Key, Code: u16) -> AppKeyValues {
	match Root.open(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\AppKey\{Code}")) {
		Ok(K) => AppKeyValues { shell_execute: K.get_string("ShellExecute").ok(), association: K.get_string("Association").ok() },
		Err(_) => AppKeyValues::default(),
	}
}

fn associated_program(Assoc: &str) -> Option<std::path::PathBuf> {

	use windows::Win32::UI::Shell::{ASSOCF_IS_PROTOCOL, ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW};
	let Flags = if Assoc.starts_with('.') { ASSOCF_NONE } else { ASSOCF_IS_PROTOCOL };
	let (a, Verb) = (crate::wide::wide(Assoc), crate::wide::wide("open"));
	let mut Buf = [0u16; 1024];
	let mut Len = Buf.len() as u32;
	let Hr = unsafe { AssocQueryStringW(Flags, ASSOCSTR_EXECUTABLE, windows::core::PCWSTR(a.as_ptr()), windows::core::PCWSTR(Verb.as_ptr()), Some(windows::core::PWSTR(Buf.as_mut_ptr())), &mut Len) };
	let Path = std::path::PathBuf::from(crate::wide::from_wide(&Buf));
	(Hr.is_ok() && Path.is_file() && !Path.to_string_lossy().to_ascii_lowercase().contains(r"\windowsapps\")).then_some(Path)

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
	pub volume: f32,
	pub muted: bool,
	pub steps: u32,
}

pub const WINDOWS_STEP: f32 = 0.02;

pub fn step_of(Steps: u32) -> f32 {
	if (2..=101).contains(&Steps) { 1.0 / (Steps - 1) as f32 } else { WINDOWS_STEP }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumePlan {
	pub volume: Option<f32>,
	pub muted: Option<bool>,
}

pub fn plan_volume(Action: VolumeAction, Level: Level, Pending: Option<f32>) -> VolumePlan {
	match Action {
		VolumeAction::ToggleMute => VolumePlan { volume: None, muted: Some(!Level.muted) },
		VolumeAction::Up | VolumeAction::Down => {
			let Base = Pending.unwrap_or(Level.volume);
			let Delta = if Action == VolumeAction::Up { step_of(Level.steps) } else { -step_of(Level.steps) };
			let v = (Base + Delta).clamp(0.0, 1.0);
			VolumePlan { volume: Some(v), muted: Level.muted.then_some(false) }
		}
	}
}

pub const PENDING_MS: u64 = 600;

pub trait Outputs {
	fn media(&mut self, Action: MediaAction);
	fn level(&mut self) -> Option<Level>;
	fn set_volume(&mut self, Fraction: f32);
	fn set_muted(&mut self, Muted: bool);
	fn app_key(&mut self, Code: u16) -> bool;
}

#[derive(Default)]
pub struct Executor {
	pending: Option<(Instant, f32)>,
}

impl Executor {
	pub fn new() -> Executor {
		Executor::default()
	}

	pub fn run(&mut self, D: Do, Now: Instant, Out: &mut dyn Outputs) -> bool {
		match D {
			Do::Nothing => false,
			Do::AppKey(Code) => Out.app_key(Code),
			Do::Media(a) => {
				Out.media(a);
				true
			}
			Do::Volume(a) => {
				let Some(Level) = Out.level() else { return false };
				let Pending = self.pending.filter(|(T, _)| Now.saturating_duration_since(*T) < Duration::from_millis(PENDING_MS)).map(|(_, v)| v);
				let Plan = plan_volume(a, Level, Pending);
				if let Some(v) = Plan.volume {
					Out.set_volume(v);
					self.pending = Some((Now, v));
				}
				if let Some(m) = Plan.muted {
					Out.set_muted(m);
				}
				true
			}
		}
	}
}

pub fn act(Code: u16, Shell: Shell, Ex: &mut Executor, Now: Instant, Out: &mut dyn Outputs) -> Do {

	let D = decide(AppCommand::from_code(Code), Shell);
	Ex.run(D, Now, Out);
	D

}

pub struct SystemOutputs;

impl Outputs for SystemOutputs {
	fn media(&mut self, Action: MediaAction) {

		use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;
		crate::sysstatus::init_mta();
		let Session = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().ok().and_then(|Op| Op.join().ok()).and_then(|m| m.GetCurrentSession().ok());
		let Some(S) = Session else {
			log::debug!("media key: there is no media session to send {Action:?} to");
			return;
		};
		let _ = match Action {
			MediaAction::Next => S.TrySkipNextAsync(),
			MediaAction::Previous => S.TrySkipPreviousAsync(),
			MediaAction::PlayPause => S.TryTogglePlayPauseAsync(),
			MediaAction::Stop => S.TryStopAsync(),
		};

	}

	fn level(&mut self) -> Option<Level> {

		use crate::sysstatus::audio;
		let S = audio::snapshot().filter(|S| S.available).unwrap_or_else(audio::read_once);
		S.available.then_some(Level { volume: S.volume, muted: S.muted, steps: S.steps })

	}

	fn set_volume(&mut self, Fraction: f32) {
		crate::sysstatus::audio::set_volume(Fraction);
	}

	fn set_muted(&mut self, Muted: bool) {
		crate::sysstatus::audio::set_muted(Muted);
	}

	fn app_key(&mut self, Code: u16) -> bool {

		let User = app_key_values(windows_registry::CURRENT_USER, Code);
		let Machine = app_key_values(windows_registry::LOCAL_MACHINE, Code);
		let Some(Launch) = app_key_launch(Code, &User, &Machine) else { return false };
		let Started = match &Launch {
			AppKeyLaunch::Run(Place) if is_shell_place(Place) => {
				std::env::current_exe().map_err(anyhow::Error::from).and_then(|Exe| std::process::Command::new(Exe).arg(Place).spawn().map(drop).map_err(Into::into))
			}
			AppKeyLaunch::Run(Program) => crate::shell::run_program(std::path::Path::new(Program), "", None),
			AppKeyLaunch::Association(Assoc) => match associated_program(Assoc) {
				Some(Program) => crate::shell::run_program(&Program, "", None),
				None if !Assoc.starts_with('.') && !Assoc.eq_ignore_ascii_case("http") && !Assoc.eq_ignore_ascii_case("https") => {
					crate::shell::run_program(std::path::Path::new(&format!("{Assoc}:")), "", None)
				}
				None => Err(anyhow::anyhow!("no program is registered for {Assoc}")),
			},
		};
		if let Err(E) = &Started {
			log::warn!("application command {Code} ({Launch:?}): {E:#}");
		}
		Started.is_ok()

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[derive(Default)]
	struct Fake {
		media: Vec<MediaAction>,
		level: Option<Level>,
		volumes: Vec<f32>,
		mutes: Vec<bool>,
		keys: Vec<u16>,
	}

	impl Outputs for Fake {
		fn media(&mut self, a: MediaAction) {
			self.media.push(a);
		}
		fn level(&mut self) -> Option<Level> {
			self.level
		}
		fn set_volume(&mut self, F: f32) {

			self.volumes.push(F);
			if let Some(L) = &mut self.level {
				L.volume = F;
			}

		}
		fn set_muted(&mut self, m: bool) {
			self.mutes.push(m);
		}
		fn app_key(&mut self, Code: u16) -> bool {

			self.keys.push(Code);
			true

		}
	}

	const ALL: [u16; 7] = [8, 9, 10, 11, 12, 13, 14];

	#[test]
	fn the_codes_are_the_documented_values() {

		use AppCommand::*;
		assert_eq!(ALL.map(AppCommand::from_code), [VolumeMute, VolumeDown, VolumeUp, MediaNext, MediaPrevious, MediaStop, MediaPlayPause]);
		assert_eq!(AppCommand::from_code(7), Other(7), "browser home");
		assert_eq!(AppCommand::from_code(46), Other(46), "direct play is left alone");

	}

	#[test]
	fn the_command_is_taken_out_of_the_high_word_without_the_device_bits() {

		assert_eq!(command_of_lparam((11isize) << 16), 11);
		assert_eq!(command_of_lparam((((11u32 | 0x1000) as isize) << 16) | 0x0004), 11, "OEM key, shift down");
		assert_eq!(command_of_lparam((((14u32 | 0x8000) as isize) << 16) | 0x0001), 14, "mouse");

	}

	#[test]
	fn beside_a_running_explorer_nothing_is_done_with_any_command() {
		for Code in 0..=60u16 {
			assert_eq!(decide(AppCommand::from_code(Code), Shell::Explorer), Do::Nothing, "command {Code}");
			assert_eq!(decide(AppCommand::from_code(Code), Shell::Foreign), Do::Nothing, "command {Code} (another shell answers)");
		}
	}

	#[test]
	fn beside_a_running_explorer_no_key_reaches_any_output() {

		let mut Ex = Executor::new();
		let mut Out = Fake { level: Some(Level { volume: 0.5, muted: false, steps: 51 }), ..Default::default() };
		for Code in ALL {
			assert_eq!(act(Code, Shell::Explorer, &mut Ex, Instant::now(), &mut Out), Do::Nothing);
		}
		assert!(Out.media.is_empty() && Out.volumes.is_empty() && Out.mutes.is_empty(), "Explorer answers; we would double every key");

	}

	#[test]
	fn who_answers_is_worked_out_from_the_owner_of_the_shell_window() {

		let Owner = |Program: &str, Path: &str, Own: bool| Owner { class: "Progman".into(), program: Program.into(), path: Some(Path.into()), pid: 7, own_process: Own };
		assert_eq!(shell_of(None, r"C:\Windows"), Shell::Nobody);
		assert_eq!(shell_of(Some(&Owner("explorer.exe", r"C:\Windows\explorer.exe", false)), r"C:\Windows"), Shell::Explorer);
		assert_eq!(shell_of(Some(&Owner("cairodesktop.exe", r"C:\Cairo\CairoDesktop.exe", false)), r"C:\Windows"), Shell::Foreign);
		assert_eq!(shell_of(Some(&Owner("foldwick.exe", r"C:\x\foldwick.exe", true)), r"C:\Windows"), Shell::Nobody);
		assert_eq!(shell_of(Some(&Owner("ShellAppRuntime.exe", r"C:\Windows\System32\ShellAppRuntime.exe", false)), r"C:\Windows"), Shell::Nobody);

	}

	#[test]
	fn with_nobody_answering_a_key_reaches_the_outputs_through_act() {

		let mut Ex = Executor::new();
		let mut Out = Fake { level: Some(Level { volume: 0.5, muted: false, steps: 51 }), ..Default::default() };
		assert_eq!(act(11, Shell::Nobody, &mut Ex, Instant::now(), &mut Out), Do::Media(MediaAction::Next));
		assert_eq!(act(10, Shell::Nobody, &mut Ex, Instant::now(), &mut Out), Do::Volume(VolumeAction::Up));
		assert_eq!(act(7, Shell::Nobody, &mut Ex, Instant::now(), &mut Out), Do::AppKey(7));
		assert_eq!(Out.media, [MediaAction::Next]);
		assert_eq!(Out.keys, [7]);
		assert_eq!(Out.volumes.len(), 1);

	}

	#[test]
	fn without_explorer_the_seven_commands_are_taken_and_all_others_go_to_the_app_key_table() {

		use {MediaAction as M, VolumeAction as V};
		let Want = [Do::Volume(V::ToggleMute), Do::Volume(V::Down), Do::Volume(V::Up), Do::Media(M::Next), Do::Media(M::Previous), Do::Media(M::Stop), Do::Media(M::PlayPause)];
		for (Code, D) in ALL.iter().zip(Want) {
			assert_eq!(decide(AppCommand::from_code(*Code), Shell::Nobody), D, "command {Code}");
		}
		for Code in (0..=60u16).filter(|c| !ALL.contains(c)) {
			assert_eq!(decide(AppCommand::from_code(Code), Shell::Nobody), Do::AppKey(Code), "command {Code}");
		}

	}

	#[test]
	fn launch_keys_follow_the_app_key_table_and_windows_defaults() {

		let none = AppKeyValues::default();
		let Run = |S: &str| AppKeyValues { shell_execute: Some(S.into()), association: None };
		let Assoc = |S: &str| AppKeyValues { shell_execute: None, association: Some(S.into()) };
		assert_eq!(app_key_launch(7, &none, &none), Some(AppKeyLaunch::Association("http".into())));
		assert_eq!(app_key_launch(15, &none, &none), Some(AppKeyLaunch::Association("mailto".into())));
		assert_eq!(app_key_launch(17, &none, &none), Some(AppKeyLaunch::Run(THIS_PC.into())));
		assert_eq!(app_key_launch(18, &none, &none), Some(AppKeyLaunch::Run("calc.exe".into())));
		assert_eq!(app_key_launch(1, &none, &none), None, "browser back belongs to the program in front");
		assert_eq!(app_key_launch(16, &none, &none), None);
		assert_eq!(app_key_launch(18, &Run(r"C:\Tools\SpeedCrunch.exe"), &Run("calc.exe")), Some(AppKeyLaunch::Run(r"C:\Tools\SpeedCrunch.exe".into())));
		assert_eq!(app_key_launch(16, &none, &Assoc(".cda")), Some(AppKeyLaunch::Association(".cda".into())));
		assert_eq!(app_key_launch(15, &AppKeyValues { shell_execute: Some("  ".into()), association: Some("mailto".into()) }, &none), Some(AppKeyLaunch::Association("mailto".into())));
		assert_eq!(app_key_launch(40, &Assoc("http"), &none), Some(AppKeyLaunch::Association("http".into())));
		assert!(is_shell_place(THIS_PC) && is_shell_place("Shell:Downloads") && !is_shell_place("calc.exe"));

	}

	#[test]
	fn a_volume_key_steps_by_two_percent_or_the_endpoints_own_step() {

		assert_eq!(step_of(0), 0.02);
		assert!((step_of(51) - 0.02).abs() < 1e-6, "Windows' usual 51 positions");
		assert!((step_of(101) - 0.01).abs() < 1e-6);
		assert_eq!(step_of(256), 0.02, "a finer endpoint is not stepped one tick at a time");
		assert_eq!(step_of(1), 0.02);

	}

	#[test]
	fn volume_up_and_down_are_clamped_and_unmute() {

		let L = Level { volume: 0.5, muted: false, steps: 51 };
		assert!((plan_volume(VolumeAction::Up, L, None).volume.unwrap() - 0.52).abs() < 1e-6);
		assert!((plan_volume(VolumeAction::Down, L, None).volume.unwrap() - 0.48).abs() < 1e-6);
		assert_eq!(plan_volume(VolumeAction::Up, L, None).muted, None);
		let Top = Level { volume: 0.99, ..L };
		assert_eq!(plan_volume(VolumeAction::Up, Top, None).volume, Some(1.0));
		let Bottom = Level { volume: 0.01, ..L };
		assert_eq!(plan_volume(VolumeAction::Down, Bottom, None).volume, Some(0.0));
		let Muted = Level { muted: true, ..L };
		assert_eq!(plan_volume(VolumeAction::Up, Muted, None).muted, Some(false));
		assert_eq!(plan_volume(VolumeAction::ToggleMute, Muted, None), VolumePlan { volume: None, muted: Some(false) });
		assert_eq!(plan_volume(VolumeAction::ToggleMute, L, None), VolumePlan { volume: None, muted: Some(true) });

	}

	#[test]
	fn a_held_key_steps_from_what_it_asked_for_not_from_a_reading_that_is_behind() {

		let mut Ex = Executor::new();
		struct Slow(Fake);
		impl Outputs for Slow {
			fn media(&mut self, a: MediaAction) {
				self.0.media(a)
			}
			fn level(&mut self) -> Option<Level> {
				Some(Level { volume: 0.5, muted: false, steps: 51 })
			}
			fn set_volume(&mut self, F: f32) {
				self.0.volumes.push(F)
			}
			fn set_muted(&mut self, m: bool) {
				self.0.mutes.push(m)
			}
			fn app_key(&mut self, Code: u16) -> bool {
				self.0.app_key(Code)
			}
		}
		let mut Out = Slow(Fake::default());
		let T0 = Instant::now();
		for I in 0..3u64 {
			assert!(Ex.run(Do::Volume(VolumeAction::Up), T0 + Duration::from_millis(I * 30), &mut Out));
		}
		let v = &Out.0.volumes;
		assert!((v[0] - 0.52).abs() < 1e-6 && (v[1] - 0.54).abs() < 1e-6 && (v[2] - 0.56).abs() < 1e-6, "{v:?}");
		Ex.run(Do::Volume(VolumeAction::Up), T0 + Duration::from_secs(5), &mut Out);
		assert!((Out.0.volumes[3] - 0.52).abs() < 1e-6);

	}

	#[test]
	fn media_commands_go_to_the_media_session_and_nothing_else_is_touched() {

		let mut Ex = Executor::new();
		let mut Out = Fake::default();
		for a in [MediaAction::Next, MediaAction::Previous, MediaAction::PlayPause, MediaAction::Stop] {
			assert!(Ex.run(Do::Media(a), Instant::now(), &mut Out));
		}
		assert_eq!(Out.media, [MediaAction::Next, MediaAction::Previous, MediaAction::PlayPause, MediaAction::Stop]);
		assert!(Out.volumes.is_empty() && Out.mutes.is_empty());
		assert!(!Ex.run(Do::Nothing, Instant::now(), &mut Out));

	}

	#[test]
	fn with_no_sound_device_a_volume_key_does_nothing() {

		let mut Ex = Executor::new();
		let mut Out = Fake::default();
		assert!(!Ex.run(Do::Volume(VolumeAction::Up), Instant::now(), &mut Out));
		assert!(Out.volumes.is_empty() && Out.mutes.is_empty());

	}

	#[test]
	fn mute_toggles_from_the_reading_and_a_muted_volume_up_unmutes() {

		let mut Ex = Executor::new();
		let mut Out = Fake { level: Some(Level { volume: 0.3, muted: true, steps: 51 }), ..Default::default() };
		Ex.run(Do::Volume(VolumeAction::ToggleMute), Instant::now(), &mut Out);
		assert_eq!(Out.mutes, [false]);
		Ex.run(Do::Volume(VolumeAction::Up), Instant::now(), &mut Out);
		assert_eq!(Out.mutes, [false, false], "volume up on a muted device unmutes it");
		assert!((Out.volumes[0] - 0.32).abs() < 1e-6);

	}
}
