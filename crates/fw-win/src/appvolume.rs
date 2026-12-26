use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, FILETIME, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
	AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
use windows::core::{Interface, PCWSTR};

use crate::dock::winops;
use crate::sysstatus::audio;

pub const STEP: i32 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
	pub volume: f32,
	pub muted: bool,
}

impl Level {
	pub fn percent(&self) -> i32 {
		(self.volume.clamp(0.0, 1.0) * 100.0).round() as i32
	}
}

pub fn stepped(Now: Level, Notches: i32, Step: i32) -> Level {

	if Notches == 0 {
		return Now;
	}
	let Step = Step.clamp(1, 100);
	let Cur = Now.percent();
	let Grid = if Notches > 0 { Cur.div_euclid(Step) } else { (Cur + Step - 1).div_euclid(Step) };
	let Next = ((Grid + Notches) * Step).clamp(0, 100);
	Level { volume: Next as f32 / 100.0, muted: Now.muted && Notches < 0 }

}

pub fn combined(Levels: &[Level]) -> Option<Level> {

	let First = *Levels.first()?;
	Some(Levels.iter().skip(1).fold(First, |a, L| Level { volume: a.volume.max(L.volume), muted: a.muted && L.muted }))

}

pub fn take_notches(Rest: &mut f32, Turned: f32) -> i32 {

	if !Turned.is_finite() {
		return 0;
	}
	*Rest += Turned;
	let Whole = Rest.trunc();
	*Rest -= Whole;
	Whole.clamp(-20.0, 20.0) as i32

}

pub fn notch_lines_of_pages(Pages: f32) -> f32 {
	Pages * 3.0
}

pub fn notches_of_lines(Lines: f32, LinesPerNotch: u32) -> f32 {

	let Per = if (1..=100).contains(&LinesPerNotch) { LinesPerNotch } else { 3 };
	Lines / Per as f32

}

pub fn owner_of(Pid: u32, ParentOf: &dyn Fn(u32) -> Option<u32>, Created: &dyn Fn(u32) -> u64, HasWindow: &dyn Fn(u32) -> bool, Stop: &[u32]) -> Option<u32> {

	let mut At = Pid;
	for _ in 0..24usize {
		if At <= 4 || Stop.contains(&At) {
			return None;
		}
		if HasWindow(At) {
			return Some(At);
		}
		let Parent = ParentOf(At)?;
		if Parent == At {
			return None;
		}
		let (Mine, Theirs) = (Created(At), Created(Parent));
		if Mine != 0 && Theirs != 0 && Theirs > Mine {
			return None;
		}
		At = Parent;
	}
	None

}

fn parents() -> HashMap<u32, u32> {

	let mut Out = HashMap::new();
	unsafe {
		let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Out };
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More {
			Out.insert(E.th32ProcessID, E.th32ParentProcessID);
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
	}
	Out

}

pub(crate) fn created_at(Pid: u32) -> u64 {
	unsafe {
		let Ok(Handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return 0 };
		let (mut Made, mut Ended, mut Kernel, mut User) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
		let IsOk = GetProcessTimes(Handle, &mut Made, &mut Ended, &mut Kernel, &mut User).is_ok();
		let _ = CloseHandle(Handle);
		if IsOk { (u64::from(Made.dwHighDateTime) << 32) | u64::from(Made.dwLowDateTime) } else { 0 }
	}
}

pub fn wheel_lines() -> u32 {

	let mut Lines = 3u32;
	let _ = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some(&mut Lines as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
	Lines

}

fn pids_of(Windows: &[isize]) -> Vec<u32> {

	let mut Out: Vec<u32> = Vec::new();
	for W in winops::refs(Windows) {
		if let Some(Pid) = winops::task_owner(W).and_then(|O| O.app_pid())
			&& !Out.contains(&Pid)
		{
			Out.push(Pid);
		}
	}
	Out

}

struct Session {
	pid: u32,
	system: bool,
	volume: ISimpleAudioVolume,
}

fn endpoints(En: &IMMDeviceEnumerator) -> Vec<(String, IMMDevice)> {

	let mut Out = Vec::new();
	unsafe {
		let Ok(Devices) = En.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return Out };
		for d in 0..Devices.GetCount().unwrap_or(0) {
			let Ok(Dev) = Devices.Item(d) else { continue };
			let Some(Id) = audio::device_id(&Dev) else { continue };
			Out.push((Id, Dev));
		}
	}
	Out

}

fn enumerator() -> Option<IMMDeviceEnumerator> {
	unsafe {
		let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
		CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()
	}
}

fn device_sessions(Dev: &IMMDevice, System: bool) -> Vec<Session> {

	let mut Out = Vec::new();
	unsafe {
		let Ok(Manager) = Dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return Out };
		let Ok(List) = Manager.GetSessionEnumerator() else { return Out };
		for I in 0..List.GetCount().unwrap_or(0) {
			let Ok(Control) = List.GetSession(I) else { continue };
			if Control.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
				continue;
			}
			let Ok(Two) = Control.cast::<IAudioSessionControl2>() else { continue };
			let IsSystem = Two.IsSystemSoundsSession() == S_OK;
			if IsSystem && !System {
				continue;
			}
			let Ok(Pid) = Two.GetProcessId() else { continue };
			let Ok(Volume) = Control.cast::<ISimpleAudioVolume>() else { continue };
			Out.push(Session { pid: Pid, system: IsSystem, volume: Volume });
		}
	}
	Out

}

fn sessions() -> Vec<Session> {

	let Some(En) = enumerator() else { return Vec::new() };
	endpoints(&En).iter().flat_map(|(_, Dev)| device_sessions(Dev, false)).collect()

}

fn sessions_of(AppWindows: &[isize], AllWindows: &[isize]) -> Vec<Session> {

	let App = pids_of(AppWindows);
	if App.is_empty() {
		return Vec::new();
	}
	let mut Windowed = pids_of(AllWindows);
	for P in &App {
		if !Windowed.contains(P) {
			Windowed.push(*P);
		}
	}
	let All = sessions();
	if All.is_empty() {
		return All;
	}
	let Tree = parents();
	let mut Stop = vec![unsafe { GetCurrentProcessId() }];
	Stop.extend(winops::shell_pid());
	let owner = |Pid: u32| owner_of(Pid, &|P| Tree.get(&P).copied(), &created_at, &|P| Windowed.contains(&P), &Stop);
	All.into_iter().filter(|s| owner(s.pid).is_some_and(|O| App.contains(&O))).collect()

}

pub fn probe(AllWindows: &[isize]) -> Vec<(u32, Option<u32>, Option<Level>)> {

	let Windowed = pids_of(AllWindows);
	let Tree = parents();
	let mut Stop = vec![unsafe { GetCurrentProcessId() }];
	Stop.extend(winops::shell_pid());
	sessions().iter().map(|s| (s.pid, owner_of(s.pid, &|P| Tree.get(&P).copied(), &created_at, &|P| Windowed.contains(&P), &Stop), level_of(s))).collect()

}

fn level_of(s: &Session) -> Option<Level> {
	unsafe { Some(Level { volume: s.volume.GetMasterVolume().ok()?, muted: s.volume.GetMute().map(|B| B.as_bool()).unwrap_or(false) }) }
}

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

pub fn read(AppWindows: &[isize], AllWindows: &[isize]) -> (usize, Option<Level>) {

	let Mine = sessions_of(AppWindows, AllWindows);
	let Levels: Vec<Level> = Mine.iter().filter_map(level_of).collect();
	(Mine.len(), combined(&Levels))

}

pub fn nudge(AppWindows: &[isize], AllWindows: &[isize], Notches: i32, Step: i32) -> Option<Level> {

	let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|E| E.into_inner());
	let Mine = sessions_of(AppWindows, AllWindows);
	let Levels: Vec<Level> = Mine.iter().filter_map(level_of).collect();
	let Now = combined(&Levels)?;
	let Next = stepped(Now, Notches, Step);
	for s in &Mine {
		unsafe {
			let _ = s.volume.SetMasterVolume(Next.volume, std::ptr::null());
			if Notches > 0 {
				let _ = s.volume.SetMute(false, std::ptr::null());
			}
		}
	}
	Some(Next)

}

#[derive(Clone, Debug, PartialEq)]
pub struct MixerApp {
	pub name: String,
	pub exe: Option<PathBuf>,
	pub package: Option<String>,
	pub system: bool,
	pub level: Level,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MixerDevice {
	pub id: String,
	pub name: String,
	pub default: bool,
	pub level: Level,
	pub apps: Vec<MixerApp>,
}

pub fn mixer_name(Exe: Option<&std::path::Path>, Pid: u32) -> String {
	Exe.and_then(|P| P.file_stem()).map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| format!("#{Pid}"))
}

pub fn mixer_rows(Sessions: Vec<(String, MixerApp)>) -> Vec<(String, MixerApp)> {

	let mut Rows: Vec<(String, MixerApp, Vec<Level>)> = Vec::new();
	for (Device, App) in Sessions {
		match Rows.iter_mut().find(|(d, a, _)| *d == Device && a.name == App.name && a.system == App.system) {
			Some((_, Have, Levels)) => {
				Levels.push(App.level);
				if Have.exe.is_none() {
					Have.exe = App.exe;
				}
				if Have.package.is_none() {
					Have.package = App.package;
				}
			}
			None => {
				let Level = App.level;
				Rows.push((Device, App, vec![Level]));
			}
		}
	}
	let mut Out: Vec<(String, MixerApp)> = Rows
		.into_iter()
		.filter_map(|(Device, mut App, Levels)| {
			App.level = combined(&Levels)?;
			Some((Device, App))
		})
		.collect();
	Out.sort_by_key(|(_, a)| (!a.system, a.name.to_lowercase()));
	Out

}

pub fn mixer_devices(mut Devices: Vec<MixerDevice>, Rows: Vec<(String, MixerApp)>) -> Vec<MixerDevice> {

	for (Device, App) in Rows {
		if let Some(d) = Devices.iter_mut().find(|d| d.id == Device) {
			d.apps.push(App);
		}
	}
	Devices.retain(|d| d.default || d.apps.iter().any(|a| !a.system));
	Devices.sort_by_key(|d| (!d.default, d.name.to_lowercase()));
	Devices

}

fn session_name(s: &Session) -> String {
	if s.system { String::new() } else { mixer_name(crate::tasklist::process_exe_path(s.pid).as_deref(), s.pid) }
}

fn device_level(Dev: &IMMDevice) -> Option<Level> {
	unsafe {
		let Ep = Dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()?;
		Some(Level { volume: Ep.GetMasterVolumeLevelScalar().ok()?, muted: Ep.GetMute().map(|B| B.as_bool()).unwrap_or(false) })
	}
}

pub fn mixer() -> Vec<MixerDevice> {

	let Some(En) = enumerator() else { return Vec::new() };
	let Default = unsafe { En.GetDefaultAudioEndpoint(eRender, eConsole).ok().and_then(|d| audio::device_id(&d)) };
	let mut Devices = Vec::new();
	let mut Sessions = Vec::new();
	for (Id, Dev) in endpoints(&En) {
		let Some(Level) = device_level(&Dev) else { continue };
		let Name = unsafe { audio::friendly_name(&Dev) }.unwrap_or_else(|| Id.clone());
		for s in device_sessions(&Dev, true) {
			let Some(Level) = level_of(&s) else { continue };
			let (Exe, Package) = if s.system { (None, None) } else { (crate::tasklist::process_exe_path(s.pid), crate::dock::identity::process_aumid(s.pid)) };
			let Name = if s.system { String::new() } else { mixer_name(Exe.as_deref(), s.pid) };
			Sessions.push((Id.clone(), MixerApp { name: Name, exe: Exe, package: Package, system: s.system, level: Level }));
		}
		Devices.push(MixerDevice { default: Default.as_deref() == Some(Id.as_str()), id: Id, name: Name, level: Level, apps: Vec::new() });
	}
	mixer_devices(Devices, mixer_rows(Sessions))

}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Target {
	App { device: String, name: String },
	Device(String),
}

fn device_by_id(En: &IMMDeviceEnumerator, Id: &str) -> Option<IMMDevice> {

	let W = crate::wide::wide(Id);
	unsafe { En.GetDevice(PCWSTR(W.as_ptr())).ok() }

}

fn apply_mixer_level(Target: &Target, Volume: f32) {

	let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|E| E.into_inner());
	let Volume = Volume.clamp(0.0, 1.0);
	let Some(En) = enumerator() else { return };
	match Target {
		Target::App { device: Device, name: Name } => {
			let Some(Dev) = device_by_id(&En, Device) else { return };
			for s in device_sessions(&Dev, true).iter().filter(|s| session_name(s) == *Name) {
				unsafe {
					let _ = s.volume.SetMasterVolume(Volume, std::ptr::null());
					if Volume > 0.0 {
						let _ = s.volume.SetMute(false, std::ptr::null());
					}
				}
			}
		}
		Target::Device(Id) => {
			let Some(Dev) = device_by_id(&En, Id) else { return };
			unsafe {
				let Ok(Ep) = Dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else { return };
				let _ = Ep.SetMasterVolumeLevelScalar(Volume, std::ptr::null());
				if Volume > 0.0 {
					let _ = Ep.SetMute(false, std::ptr::null());
				}
			}
		}
	}

}

fn queue_level(Target: Target, Volume: f32) {

	static QUEUE: std::sync::OnceLock<std::sync::mpsc::Sender<(Target, f32)>> = std::sync::OnceLock::new();
	let Tx = QUEUE.get_or_init(|| {
		let (Tx, Rx) = std::sync::mpsc::channel::<(Target, f32)>();
		let Spawned = std::thread::Builder::new().name("fw-mixer".into()).spawn(move || {
			while let Ok(First) = Rx.recv() {
				let mut Latest: HashMap<Target, f32> = HashMap::from([First]);
				while let Ok((Target, V)) = Rx.try_recv() {
					Latest.insert(Target, V);
				}
				for (Target, V) in Latest {
					apply_mixer_level(&Target, V);
				}
			}
		});
		if let Err(E) = Spawned {
			log::warn!("mixer: the thread did not start: {E}");
		}
		Tx
	});
	let _ = Tx.send((Target, Volume));

}

pub fn set_mixer_level(Device: &str, Name: &str, Volume: f32) {
	queue_level(Target::App { device: Device.to_string(), name: Name.to_string() }, Volume);
}

pub fn set_device_level(Device: &str, Volume: f32) {
	queue_level(Target::Device(Device.to_string()), Volume);
}

#[cfg(test)]
mod tests {
	#[test]
	fn a_page_at_a_time_wheel_is_one_notch_per_detent() {

		assert_eq!(super::notches_of_lines(super::notch_lines_of_pages(1.0), u32::MAX), 1.0);
		assert_eq!(super::notches_of_lines(super::notch_lines_of_pages(-2.0), u32::MAX), -2.0);
		assert_eq!(super::notches_of_lines(super::notch_lines_of_pages(0.25), 3), 0.25);

	}

	use super::*;

	#[test]
	fn the_mixer_names_a_program_by_its_file_and_lists_it_once() {

		use std::path::Path;
		assert_eq!(mixer_name(Some(Path::new(r"C:\Program Files\Google\Chrome\Application\chrome.exe")), 7), "chrome");
		assert_eq!(mixer_name(Some(Path::new(r"D:\Oyun\Forza Horizon.exe")), 7), "Forza Horizon");
		assert_eq!(mixer_name(None, 4812), "#4812");
		let Rows = mixer_rows(vec![on("hp", "Spotify", 80, false), on("hp", "chrome", 40, false), on("hp", "chrome", 40, false), on("hp", "discord", 100, true)]);
		assert_eq!(shown(&Rows), [("hp", "chrome", 40, false), ("hp", "discord", 100, true), ("hp", "Spotify", 80, false)]);
		assert!(mixer_rows(Vec::new()).is_empty());

	}

	fn on(Device: &str, Name: &str, Percent: i32, Muted: bool) -> (String, MixerApp) {
		(Device.into(), MixerApp { name: Name.into(), exe: None, package: None, system: false, level: Level { volume: Percent as f32 / 100.0, muted: Muted } })
	}

	fn shown(Rows: &[(String, MixerApp)]) -> Vec<(&str, &str, i32, bool)> {
		Rows.iter().map(|(d, a)| (d.as_str(), a.name.as_str(), a.level.percent(), a.level.muted)).collect()
	}

	#[test]
	fn a_program_on_two_devices_is_two_rows_each_with_its_own_level() {

		let Rows = mixer_rows(vec![on("hp", "chrome", 40, false), on("kulaklik", "chrome", 90, false), on("hp", "chrome", 60, true)]);
		assert_eq!(shown(&Rows), [("hp", "chrome", 60, false), ("kulaklik", "chrome", 90, false)]);
		let mut Later = on("hp", "Spotify", 50, false);
		Later.1.exe = Some(PathBuf::from(r"C:\Program Files\WindowsApps\Spotify\Spotify.exe"));
		Later.1.package = Some("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".into());
		let Rows = mixer_rows(vec![on("hp", "Spotify", 30, false), Later]);
		assert_eq!(Rows.len(), 1);
		assert!(Rows[0].1.exe.is_some() && Rows[0].1.package.is_some());
		let mut System = on("hp", "", 70, false);
		System.1.system = true;
		let Rows = mixer_rows(vec![on("hp", "Audacity", 50, false), System]);
		assert!(Rows[0].1.system && Rows[1].1.name == "Audacity");

	}

	#[test]
	fn the_default_device_leads_the_mixer_and_the_others_follow_by_name() {

		let Dev = |Id: &str, Name: &str, Default: bool| MixerDevice { id: Id.into(), name: Name.into(), default: Default, level: Level { volume: 0.5, muted: false }, apps: Vec::new() };
		let Devices = vec![
			Dev("tv", "LG TV (NVIDIA High Definition Audio)", false),
			Dev("hp", "Hoparlör (Realtek)", true),
			Dev("bt", "AirPods", false),
			Dev("mon", "GO27Q24 (AMD High Definition Audio)", false),
		];
		let mut System = on("mon", "", 90, false);
		System.1.system = true;
		let Rows = mixer_rows(vec![on("hp", "chrome", 40, false), on("bt", "Spotify", 80, false), on("bt", "chrome", 20, false), on("gone", "vlc", 100, false), System]);
		let Out = mixer_devices(Devices, Rows);
		let Ids: Vec<&str> = Out.iter().map(|d| d.id.as_str()).collect();
		assert_eq!(Ids, ["hp", "bt"], "another device with no program on it, or only the system's sounds, is left out");
		let Apps = |I: usize| Out[I].apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>();
		assert_eq!(Apps(0), ["chrome"]);
		assert_eq!(Apps(1), ["chrome", "Spotify"], "a device's programs by name, as before");
		let Quiet = mixer_devices(vec![Dev("hp", "Hoparlör (Realtek)", true)], Vec::new());
		assert_eq!(Quiet.len(), 1, "the default device keeps its section and its own slider with nothing playing");
		assert!(Out.iter().all(|d| d.apps.iter().all(|a| a.name != "vlc")), "a device that went while it was read takes its rows with it");
		assert!(mixer_devices(Vec::new(), Vec::new()).is_empty());

	}

	#[test]
	#[ignore = "reads the sound sessions of the PC it runs on; run by hand"]
	fn what_this_pc_plays() {

		let M = mixer();
		println!("devices in the mixer: {}, default among them: {}, programs: {}", M.len(), M.iter().any(|d| d.default), M.iter().map(|d| d.apps.len()).sum::<usize>());

	}

	fn at(Percent: i32) -> Level {
		Level { volume: Percent as f32 / 100.0, muted: false }
	}

	#[test]
	fn a_notch_goes_to_the_next_multiple_of_the_step() {

		assert_eq!(stepped(at(50), 1, STEP).percent(), 55);
		assert_eq!(stepped(at(50), -1, STEP).percent(), 45);
		assert_eq!(stepped(at(63), 1, STEP).percent(), 65);
		assert_eq!(stepped(at(63), -1, STEP).percent(), 60);
		assert_eq!(stepped(at(63), 3, STEP).percent(), 75);
		assert_eq!(stepped(at(63), -2, STEP).percent(), 55);
		assert_eq!(stepped(at(98), 1, STEP).percent(), 100);
		assert_eq!(stepped(at(100), 4, STEP).percent(), 100);
		assert_eq!(stepped(at(3), -1, STEP).percent(), 0);
		assert_eq!(stepped(at(0), -5, STEP).percent(), 0);
		assert_eq!(stepped(at(0), 1, STEP).percent(), 5);
		assert_eq!(stepped(at(63), 1, 1).percent(), 64);
		assert_eq!(stepped(at(63), -2, 10).percent(), 50);
		assert_eq!(stepped(at(63), 1, 0).percent(), 64, "no step at all is taken as the smallest");
		assert_eq!(stepped(Level { volume: 0.634, muted: true }, 0, STEP), Level { volume: 0.634, muted: true });
		assert_eq!(stepped(Level { volume: 1.7, muted: false }, -1, STEP).percent(), 95);

	}

	#[test]
	fn turning_up_takes_the_mute_off_and_turning_down_leaves_it() {

		let Muted = Level { volume: 0.4, muted: true };
		assert_eq!(stepped(Muted, 1, STEP), Level { volume: 0.45, muted: false });
		assert_eq!(stepped(Muted, -1, STEP), Level { volume: 0.35, muted: true });
		assert!(!stepped(at(40), -1, STEP).muted && !stepped(at(40), 1, STEP).muted);

	}

	#[test]
	fn several_sessions_read_as_the_loudest_and_are_muted_only_together() {

		assert_eq!(combined(&[]), None);
		assert_eq!(combined(&[at(30)]), Some(at(30)));
		assert_eq!(combined(&[at(30), at(80), at(10)]), Some(at(80)));
		let M = |P: i32| Level { volume: P as f32 / 100.0, muted: true };
		assert_eq!(combined(&[M(30), at(20)]), Some(at(30)), "one of them still sounds");
		assert_eq!(combined(&[M(30), M(60)]), Some(M(60)));

	}

	#[test]
	fn the_wheel_gives_whole_notches_and_keeps_the_rest() {

		let mut Rest = 0.0;
		assert_eq!(take_notches(&mut Rest, 1.0), 1);
		assert_eq!(take_notches(&mut Rest, -2.0), -2);
		assert_eq!((take_notches(&mut Rest, 0.25), take_notches(&mut Rest, 0.25), take_notches(&mut Rest, 0.25)), (0, 0, 0));
		assert_eq!(take_notches(&mut Rest, 0.25), 1);
		assert!(Rest.abs() < 1e-6);
		assert_eq!((take_notches(&mut Rest, 0.6), take_notches(&mut Rest, -0.6)), (0, 0));
		assert_eq!(take_notches(&mut Rest, f32::NAN), 0);
		assert_eq!(take_notches(&mut Rest, 500.0), 20, "one event never turns the level through more than its range");
		assert_eq!(notches_of_lines(3.0, 3), 1.0);
		assert_eq!(notches_of_lines(-6.0, 3), -2.0);
		assert_eq!(notches_of_lines(5.0, 5), 1.0);
		assert_eq!(notches_of_lines(3.0, 0), 1.0);
		assert_eq!(notches_of_lines(3.0, u32::MAX), 1.0, "a page at a time");

	}

	fn owner(Pid: u32, World: &[(u32, u32, u64)], Windows: &[u32], Stop: &[u32]) -> Option<u32> {

		let Parent = |P: u32| World.iter().find(|W| W.0 == P).map(|W| W.1);
		let Created = |P: u32| World.iter().find(|W| W.0 == P).map_or(0, |W| W.2);
		owner_of(Pid, &Parent, &Created, &|P| Windows.contains(&P), Stop)

	}

	#[test]
	fn a_sound_belongs_to_the_nearest_process_with_a_window() {

		let World = [(100, 4, 10), (200, 100, 20), (210, 200, 30), (300, 100, 40), (310, 300, 50), (320, 310, 60), (330, 320, 70), (400, 100, 80)];
		let (Windows, Stop) = ([200, 300, 320], [100, 999]);
		assert_eq!(owner(200, &World, &Windows, &Stop), Some(200), "the app's own process");
		assert_eq!(owner(210, &World, &Windows, &Stop), Some(200), "its helper");
		assert_eq!(owner(310, &World, &Windows, &Stop), Some(300));
		assert_eq!(owner(320, &World, &Windows, &Stop), Some(320), "a player started from a terminal is its own, not the terminal's");
		assert_eq!(owner(330, &World, &Windows, &Stop), Some(320));
		assert_eq!(owner(400, &World, &Windows, &Stop), None);
		assert_eq!(owner(100, &World, &[100], &Stop), None, "the shell itself is never an owner");
		assert_eq!(owner(0, &World, &Windows, &Stop), None);
		assert_eq!(owner(4, &World, &Windows, &Stop), None);
		assert_eq!(owner(5000, &World, &Windows, &Stop), None);
		assert_eq!(owner(600, &[(600, 601, 5)], &[601], &Stop), Some(601), "a parent the list no longer has is still asked for its window");
		assert_eq!(owner(600, &[(600, 601, 5)], &[], &Stop), None);

	}

	#[test]
	fn a_parent_number_that_a_newer_process_took_is_not_a_parent() {

		let World = [(200, 100, 90), (210, 200, 30)];
		assert_eq!(owner(210, &World, &[200], &[100]), None);
		let World = [(200, 100, 20), (210, 200, 30)];
		assert_eq!(owner(210, &World, &[200], &[100]), Some(200));
		let World = [(200, 100, 0), (210, 200, 30)];
		assert_eq!(owner(210, &World, &[200], &[100]), Some(200));
		let World = [(700, 701, 1), (701, 700, 1)];
		assert_eq!(owner(700, &World, &[], &[]), None);
		assert_eq!(owner(800, &[(800, 800, 1)], &[], &[]), None);

	}

	#[test]
	fn an_app_without_windows_has_no_sound_and_nothing_is_changed() {

		assert_eq!(read(&[], &[]), (0, None));
		assert_eq!(read(&[0x7FFF_FFF1], &[0x7FFF_FFF1]), (0, None));
		assert_eq!(nudge(&[], &[], 3, STEP), None);
		assert_eq!(nudge(&[0x7FFF_FFF1], &[], -3, STEP), None);
		assert!((1..=100).contains(&wheel_lines()) || wheel_lines() == u32::MAX || wheel_lines() == 0);
		let Me = std::process::id();
		assert!(parents().contains_key(&Me));
		assert_ne!(created_at(Me), 0);

	}
}
