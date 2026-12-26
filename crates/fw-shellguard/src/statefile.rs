use std::io;
use std::path::{Path, PathBuf};

use crate::json::Json;
use crate::machine::{Crash, Persist, Reason};
use crate::tbmodel::{HideRecord, Target};

pub const STATE_VERSION: u64 = 1;
pub const MAX_BYTES: u64 = 256 * 1024;
pub const FILE_NAME: &str = "shell-state.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadStatus {
	Missing,
	Ok,
	Corrupt(String),
	FromNewer(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkAreaRec {
	pub monitor: String,
	pub rect: [i32; 4],
}

#[derive(Clone, Debug)]
pub struct ShellStateFile {
	doc: Json,
	pub status: LoadStatus,
	pub writable: bool,
}

pub fn path_in(Dir: &Path) -> PathBuf {
	Dir.join(FILE_NAME)
}

impl ShellStateFile {
	pub fn empty() -> ShellStateFile {
		ShellStateFile { doc: Json::Obj(vec![("version".into(), Json::num(STATE_VERSION))]), status: LoadStatus::Missing, writable: true }
	}

	pub fn peek(path: &Path) -> ShellStateFile {

		let mut F = ShellStateFile::empty();
		let Meta = match std::fs::metadata(path) {
			Ok(M) => M,
			Err(E) if E.kind() == io::ErrorKind::NotFound => return F,
			Err(E) => {
				F.status = LoadStatus::Corrupt(format!("cannot stat: {E}"));
				return F;
			}
		};
		if Meta.len() > MAX_BYTES {
			F.status = LoadStatus::Corrupt(format!("{} bytes is too large", Meta.len()));
			return F;
		}
		let Bytes = match std::fs::read(path) {
			Ok(b) => b,
			Err(E) => {
				F.status = LoadStatus::Corrupt(format!("cannot read: {E}"));
				return F;
			}
		};
		let Ok(Text) = String::from_utf8(Bytes) else {
			F.status = LoadStatus::Corrupt("not UTF-8".into());
			return F;
		};
		match Json::parse(Text.trim_start_matches('\u{feff}')) {
			Ok(Doc) if Doc.is_obj() => {
				let Version = Doc.get("version").and_then(Json::as_u64).unwrap_or(STATE_VERSION);
				F.doc = Doc;
				if Version > STATE_VERSION {
					F.status = LoadStatus::FromNewer(Version);
					F.writable = false;
				} else {
					F.status = LoadStatus::Ok;
				}
			}
			Ok(_) => F.status = LoadStatus::Corrupt("not a JSON object".into()),
			Err(E) => F.status = LoadStatus::Corrupt(E),
		}
		F

	}

	pub fn load(path: &Path) -> ShellStateFile {

		let F = ShellStateFile::peek(path);
		if matches!(F.status, LoadStatus::Corrupt(_)) {
			let mut Aside = path.as_os_str().to_owned();
			Aside.push(".corrupt");
			let _ = std::fs::rename(path, PathBuf::from(Aside));
		}
		F

	}

	pub fn save(&self, path: &Path) -> io::Result<()> {

		if !self.writable {
			return Err(io::Error::other("the state file is from a newer version; not rewritten"));
		}
		if let Some(Dir) = path.parent().filter(|D| !D.as_os_str().is_empty()) {
			std::fs::create_dir_all(Dir)?;
		}
		let mut Tmp = path.as_os_str().to_owned();
		Tmp.push(".tmp");
		let Tmp = PathBuf::from(Tmp);
		let Result = std::fs::write(&Tmp, self.doc.to_pretty()).and_then(|()| std::fs::rename(&Tmp, path));
		if Result.is_err() {
			let _ = std::fs::remove_file(&Tmp);
		}
		Result

	}

	pub fn is_corrupt(&self) -> bool {
		matches!(self.status, LoadStatus::Corrupt(_))
	}

	pub fn mode(&self) -> Option<&str> {
		self.doc.get("mode").and_then(Json::as_str)
	}

	pub fn host_exe(&self) -> Option<&str> {
		self.doc.get("host_exe").and_then(Json::as_str).filter(|S| !S.is_empty())
	}

	pub fn set_host_exe(&mut self, path: &str) {
		self.doc.set("host_exe", Json::Str(path.to_string()));
	}

	pub fn host_pid(&self) -> Option<u32> {
		self.doc.get("host_pid").and_then(Json::as_u64).and_then(|P| u32::try_from(P).ok()).filter(|P| *P != 0)
	}

	pub fn set_host_pid(&mut self, Pid: Option<u32>) {
		match Pid {
			Some(P) => self.doc.set("host_pid", Json::num(u64::from(P))),
			None => self.doc.remove("host_pid"),
		}
	}

	pub fn last_known_good_build(&self) -> Option<&str> {
		self.doc.get("last_known_good_build").and_then(Json::as_str)
	}

	pub fn crashes(&self) -> Vec<Crash> {

		let Some(List) = self.doc.get("crashes").and_then(Json::as_arr) else { return Vec::new() };
		List.iter()
			.filter_map(|V| match V {
				Json::Num(_) => V.as_u64().map(|At| Crash { at: At, uptime_ms: u64::MAX }),
				Json::Obj(_) => {
					let At = V.get("t").and_then(Json::as_u64)?;
					Some(Crash { at: At, uptime_ms: V.get("up").and_then(Json::as_u64).unwrap_or(u64::MAX) })
				}
				_ => None,
			})
			.collect()

	}

	pub fn fallback_reason(&self) -> Option<Reason> {
		self.doc.get("fallback_reason").and_then(Json::as_str).and_then(Reason::parse)
	}

	pub fn value_cleared(&self) -> Option<bool> {
		self.doc.get("value_cleared").and_then(Json::as_bool)
	}

	pub fn unresolved(&self) -> Option<Reason> {
		match (self.fallback_reason(), self.value_cleared()) {
			(Some(R), Some(false)) if R.deletes_value() => Some(R),
			_ => None,
		}
	}

	pub fn pending_restore(&self) -> bool {
		self.doc.get("pending_restore").and_then(Json::as_bool).unwrap_or(false)
	}

	pub fn original_work_areas(&self) -> Vec<WorkAreaRec> {

		let Some(List) = self.doc.get("original_work_areas").and_then(Json::as_arr) else { return Vec::new() };
		List.iter()
			.filter_map(|V| {
				let Monitor = V.get("monitor")?.as_str()?.to_string();
				let R = V.get("rect")?.as_arr()?;
				if R.len() != 4 {
					return None;
				}
				let N = |I: usize| R[I].as_i64().and_then(|X| i32::try_from(X).ok());
				Some(WorkAreaRec { monitor: Monitor, rect: [N(0)?, N(1)?, N(2)?, N(3)?] })
			})
			.collect()

	}

	pub fn set_original_work_areas(&mut self, Areas: &[WorkAreaRec]) {

		let List = Areas
			.iter()
			.map(|a| {
				let Rect = a.rect.iter().map(|N| Json::Num(N.to_string())).collect();
				Json::Obj(vec![("monitor".to_string(), Json::Str(a.monitor.clone())), ("rect".to_string(), Json::Arr(Rect))])
			})
			.collect();
		self.doc.set("original_work_areas", Json::Arr(List));

	}

	pub fn set_pending_restore(&mut self, On: bool) {
		self.doc.set("pending_restore", Json::Bool(On));
	}

	pub fn hidden_taskbar(&self) -> Option<HideRecord> {

		let O = self.doc.get("hidden_taskbar")?;
		let HostPid = O.get("host_pid").and_then(Json::as_u64).and_then(|P| u32::try_from(P).ok()).filter(|P| *P != 0)?;
		let HostStart = O.get("host_start").and_then(Json::as_u64).unwrap_or(0);
		let AtMs = O.get("at").and_then(Json::as_u64).unwrap_or(0);
		let Windows: Vec<Target> = O
			.get("windows")
			.and_then(Json::as_arr)?
			.iter()
			.map(|V| {
				Some(Target {
					handle: isize::try_from(V.get("hwnd")?.as_i64()?).ok()?,
					class: V.get("class")?.as_str()?.to_string(),
					pid: u32::try_from(V.get("pid")?.as_u64()?).ok()?,
					start: V.get("start").and_then(Json::as_u64).unwrap_or(0),
				})
			})
			.collect::<Option<Vec<Target>>>()?;
		if Windows.is_empty() { None } else { Some(HideRecord { host_pid: HostPid, host_start: HostStart, at_ms: AtMs, windows: Windows }) }

	}

	pub fn set_hidden_taskbar(&mut self, Rec: &HideRecord) {

		let Windows = Rec
			.windows
			.iter()
			.map(|T| {
				Json::Obj(vec![
					("hwnd".to_string(), Json::Num((T.handle as i64).to_string())),
					("class".to_string(), Json::Str(T.class.clone())),
					("pid".to_string(), Json::num(u64::from(T.pid))),
					("start".to_string(), Json::num(T.start)),
				])
			})
			.collect();
		let O = Json::Obj(vec![
			("host_pid".to_string(), Json::num(u64::from(Rec.host_pid))),
			("host_start".to_string(), Json::num(Rec.host_start)),
			("at".to_string(), Json::num(Rec.at_ms)),
			("windows".to_string(), Json::Arr(Windows)),
		]);
		self.doc.set("hidden_taskbar", O);

	}

	pub fn clear_hidden_taskbar(&mut self) {
		self.doc.remove("hidden_taskbar");
	}

	pub fn has_hidden_taskbar_key(&self) -> bool {
		self.doc.get("hidden_taskbar").is_some()
	}

	fn set_crashes(&mut self, Crashes: &[Crash]) {

		let List = Crashes
			.iter()
			.map(|C| {
				let mut O = vec![("t".to_string(), Json::num(C.at))];
				if C.uptime_ms != u64::MAX {
					O.push(("up".to_string(), Json::num(C.uptime_ms)));
				}
				Json::Obj(O)
			})
			.collect();
		self.doc.set("crashes", Json::Arr(List));

	}

	pub fn apply(&mut self, P: &Persist) {
		match P {
			Persist::Crashes(C) => self.set_crashes(C),
			Persist::Ready { build: Build, crashes: Crashes } => {
				self.set_crashes(Crashes);
				if let Some(b) = Build {
					self.doc.set("last_known_good_build", Json::Str(b.clone()));
				}
			}
			Persist::FallbackStart { reason: Reason, crashes: Crashes } => {
				self.set_crashes(Crashes);
				self.doc.set("fallback_reason", Json::Str(Reason.as_str().into()));
				self.doc.set("value_cleared", Json::Bool(!Reason.deletes_value()));
			}
			Persist::FallbackEnd { reason: Reason, cleared: Cleared, explorer_up: ExplorerUp } => {
				self.doc.set("fallback_reason", Json::Str(Reason.as_str().into()));
				self.doc.set("value_cleared", Json::Bool(*Cleared));
				self.doc.set("fallback_explorer_up", Json::Bool(*ExplorerUp));
				if Reason.deletes_value() && *Cleared {
					self.set_crashes(&[]);
				}
			}
		}
	}

	pub fn clear_fallback(&mut self) {

		for K in ["fallback_reason", "value_cleared", "fallback_explorer_up"] {
			self.doc.remove(K);
		}
		self.set_crashes(&[]);

	}
}

pub struct FsStore {
	pub path: PathBuf,
}

impl crate::sys::StateStore for FsStore {
	fn load(&mut self) -> ShellStateFile {
		ShellStateFile::load(&self.path)
	}
	fn save(&mut self, File: &ShellStateFile) -> Result<(), String> {
		File.save(&self.path).map_err(|E| E.to_string())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-shellguard-test-{}-{}", std::process::id(), Tag));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn cleanup(D: &Path) {
		let _ = std::fs::remove_dir_all(D);
	}

	#[test]
	fn missing_file_gives_defaults_and_creates_nothing() {

		let D = temp("missing");
		let F = ShellStateFile::load(&path_in(&D));
		assert_eq!(F.status, LoadStatus::Missing);
		assert!(F.crashes().is_empty() && !F.pending_restore() && F.unresolved().is_none());
		assert!(!path_in(&D).exists());
		cleanup(&D);

	}

	#[test]
	fn round_trip_and_atomic_write_leaves_no_temp() {

		let D = temp("roundtrip");
		let P = path_in(&D);
		let mut F = ShellStateFile::empty();
		F.apply(&Persist::Ready { build: Some("26300.9974".into()), crashes: vec![Crash { at: 5, uptime_ms: 7 }, Crash { at: 9, uptime_ms: u64::MAX }] });
		F.set_pending_restore(true);
		F.save(&P).unwrap();
		let Back = ShellStateFile::load(&P);
		assert_eq!(Back.status, LoadStatus::Ok);
		assert_eq!(Back.last_known_good_build(), Some("26300.9974"));
		assert_eq!(Back.crashes(), vec![Crash { at: 5, uptime_ms: 7 }, Crash { at: 9, uptime_ms: u64::MAX }]);
		assert!(Back.pending_restore());
		let Names: Vec<String> = std::fs::read_dir(&D).unwrap().map(|E| E.unwrap().file_name().to_string_lossy().into_owned()).collect();
		assert_eq!(Names, vec![FILE_NAME.to_string()]);
		cleanup(&D);

	}

	#[test]
	fn unknown_keys_survive_a_rewrite() {

		let D = temp("unknown");
		let P = path_in(&D);
		std::fs::write(&P, r#"{"version":1,"mode":"shell","host_key":{"x":[1,2,3]},"original_work_areas":[{"monitor":"\\\\.\\DISPLAY1","rect":[0,0,1920,1040]}]}"#).unwrap();
		let mut F = ShellStateFile::load(&P);
		assert_eq!(F.original_work_areas(), vec![WorkAreaRec { monitor: "\\\\.\\DISPLAY1".into(), rect: [0, 0, 1920, 1040] }]);
		F.apply(&Persist::Crashes(vec![Crash { at: 1, uptime_ms: 2 }]));
		F.save(&P).unwrap();
		let Text = std::fs::read_to_string(&P).unwrap();
		let Doc = Json::parse(&Text).unwrap();
		assert_eq!(Doc.get("host_key").unwrap().get("x").unwrap().as_arr().unwrap().len(), 3);
		assert_eq!(Doc.get("mode").unwrap().as_str(), Some("shell"));
		assert_eq!(ShellStateFile::peek(&P).crashes().len(), 1);
		cleanup(&D);

	}

	#[test]
	fn corrupt_files_are_moved_aside_and_replaced_by_defaults() {

		let D = temp("corrupt");
		let P = path_in(&D);
		let mut Cases: Vec<Vec<u8>> = vec![
			b"".to_vec(),
			b"{\"version\":1,\"crashes\":[".to_vec(),
			b"[1,2,3]".to_vec(),
			b"\"hello\"".to_vec(),
			vec![0xff, 0xfe, 0x00, 0x01],
			b"{\"version\":1}{\"version\":1}".to_vec(),
		];
		Cases.push(vec![b'x'; (MAX_BYTES + 1) as usize]);
		for (I, Bytes) in Cases.iter().enumerate() {
			std::fs::write(&P, Bytes).unwrap();
			let F = ShellStateFile::load(&P);
			assert!(F.is_corrupt(), "case {I}: {:?}", F.status);
			assert!(F.crashes().is_empty() && F.unresolved().is_none());
			assert!(!P.exists(), "case {I}: the corrupt file must be moved aside");
			assert!(D.join("shell-state.json.corrupt").exists());
			F.save(&P).unwrap();
			assert_eq!(ShellStateFile::peek(&P).status, LoadStatus::Ok);
		}
		cleanup(&D);

	}

	#[test]
	fn peek_never_touches_a_corrupt_file() {

		let D = temp("peek");
		let P = path_in(&D);
		std::fs::write(&P, b"{{{").unwrap();
		let F = ShellStateFile::peek(&P);
		assert!(F.is_corrupt());
		assert!(P.exists() && !D.join("shell-state.json.corrupt").exists());
		cleanup(&D);

	}

	#[test]
	fn newer_version_is_read_but_never_rewritten() {

		let D = temp("newer");
		let P = path_in(&D);
		let Original = r#"{"version":2,"pending_restore":true,"crashes":[{"t":10,"up":20}],"shiny":true}"#;
		std::fs::write(&P, Original).unwrap();
		let mut F = ShellStateFile::load(&P);
		assert_eq!(F.status, LoadStatus::FromNewer(2));
		assert!(!F.writable);
		assert!(F.pending_restore());
		assert_eq!(F.crashes().len(), 1);
		F.apply(&Persist::Crashes(vec![]));
		assert!(F.save(&P).is_err());
		assert_eq!(std::fs::read_to_string(&P).unwrap(), Original);
		cleanup(&D);

	}

	#[test]
	fn wrong_types_of_single_keys_are_ignored_not_fatal() {

		let D = temp("types");
		let P = path_in(&D);
		std::fs::write(&P, r#"{"version":1,"crashes":"many","pending_restore":"yes","fallback_reason":7,"original_work_areas":[{"monitor":1},{"monitor":"a","rect":[1,2,3]},{"monitor":"b","rect":[1,2,3,4]}]}"#).unwrap();
		let F = ShellStateFile::load(&P);
		assert_eq!(F.status, LoadStatus::Ok);
		assert!(F.crashes().is_empty() && !F.pending_restore() && F.fallback_reason().is_none());
		assert_eq!(F.original_work_areas().len(), 1);
		cleanup(&D);

	}

	#[test]
	fn plain_number_crash_lists_of_the_plan_are_read() {

		let D = temp("plain");
		let P = path_in(&D);
		std::fs::write(&P, r#"{"version":1,"crashes":[100,200,"x",300]}"#).unwrap();
		let F = ShellStateFile::load(&P);
		assert_eq!(F.crashes().iter().map(|c| c.at).collect::<Vec<_>>(), vec![100, 200, 300]);
		assert!(F.crashes().iter().all(|c| c.uptime_ms == u64::MAX));
		cleanup(&D);

	}

	#[test]
	fn fallback_bookkeeping_and_unresolved_detection() {

		let mut F = ShellStateFile::empty();
		F.apply(&Persist::FallbackStart { reason: Reason::CrashLoop, crashes: vec![Crash { at: 1, uptime_ms: 1 }] });
		assert_eq!(F.unresolved(), Some(Reason::CrashLoop), "pessimistic until the value is gone");
		F.apply(&Persist::FallbackEnd { reason: Reason::CrashLoop, cleared: true, explorer_up: true });
		assert_eq!(F.unresolved(), None);
		assert!(F.crashes().is_empty(), "a cleared value resets the crash log");

		let mut G = ShellStateFile::empty();
		G.apply(&Persist::FallbackStart { reason: Reason::SafeMode, crashes: vec![] });
		assert_eq!(G.unresolved(), None, "safe mode leaves the value on purpose");

		let mut H = ShellStateFile::empty();
		H.apply(&Persist::FallbackStart { reason: Reason::Escape, crashes: vec![] });
		H.apply(&Persist::FallbackEnd { reason: Reason::Escape, cleared: false, explorer_up: true });
		assert_eq!(H.unresolved(), Some(Reason::Escape));
		H.clear_fallback();
		assert_eq!(H.unresolved(), None);

	}

	#[test]
	fn work_areas_round_trip_with_negative_origins() {

		let Areas = vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 1920, 1040] }, WorkAreaRec { monitor: "B".into(), rect: [-1080, -200, 0, 1720] }];
		let mut F = ShellStateFile::empty();
		F.set_original_work_areas(&Areas);
		let D = temp("areas");
		F.save(&path_in(&D)).unwrap();
		assert_eq!(ShellStateFile::load(&path_in(&D)).original_work_areas(), Areas);
		cleanup(&D);

	}

	#[test]
	fn the_host_pid_round_trips_and_is_removed() {

		let D = temp("hostpid");
		let P = path_in(&D);
		let mut F = ShellStateFile::empty();
		assert_eq!(F.host_pid(), None);
		F.set_host_pid(Some(4242));
		F.save(&P).unwrap();
		let mut Back = ShellStateFile::load(&P);
		assert_eq!(Back.host_pid(), Some(4242));
		Back.set_host_pid(None);
		Back.save(&P).unwrap();
		assert_eq!(ShellStateFile::peek(&P).host_pid(), None);
		for Text in [r#"{"version":1,"host_pid":0}"#, r#"{"version":1,"host_pid":-5}"#, r#"{"version":1,"host_pid":99999999999}"#, r#"{"version":1,"host_pid":"7"}"#] {
			std::fs::write(&P, Text).unwrap();
			assert_eq!(ShellStateFile::peek(&P).host_pid(), None, "{Text}");
		}
		cleanup(&D);

	}

	fn rec() -> HideRecord {
		HideRecord {
			host_pid: 4242,
			host_start: 133_700_000_000_000_000,
			at_ms: 1_731_000_000_000,
			windows: vec![
				Target { handle: 0x10_0A2E, class: "Shell_TrayWnd".into(), pid: 8800, start: 133_699_000_000_000_001 },
				Target { handle: -65_538, class: "Shell_SecondaryTrayWnd".into(), pid: 8800, start: 133_699_000_000_000_001 },
			],
		}
	}

	#[test]
	fn the_hidden_taskbar_record_round_trips_with_64_bit_times_and_negative_handles() {

		let D = temp("hidden");
		let P = path_in(&D);
		let mut F = ShellStateFile::empty();
		assert!(F.hidden_taskbar().is_none() && !F.has_hidden_taskbar_key());
		F.set_hidden_taskbar(&rec());
		F.set_pending_restore(true);
		F.save(&P).unwrap();
		let Back = ShellStateFile::load(&P);
		assert_eq!(Back.hidden_taskbar(), Some(rec()));
		assert!(Back.pending_restore());
		let mut Back = Back;
		Back.clear_hidden_taskbar();
		assert!(Back.hidden_taskbar().is_none() && !Back.has_hidden_taskbar_key());
		cleanup(&D);

	}

	#[test]
	fn a_garbled_hidden_taskbar_record_is_none_but_the_key_is_still_seen() {

		let D = temp("hidden-bad");
		let P = path_in(&D);
		for Text in [
			r#"{"version":1,"hidden_taskbar":"yes"}"#,
			r#"{"version":1,"hidden_taskbar":{"host_pid":0,"windows":[{"hwnd":1,"class":"Shell_TrayWnd","pid":2}]}}"#,
			r#"{"version":1,"hidden_taskbar":{"host_pid":5,"windows":[]}}"#,
			r#"{"version":1,"hidden_taskbar":{"host_pid":5,"windows":[{"hwnd":"x","class":1,"pid":-2}]}}"#,
			r#"{"version":1,"hidden_taskbar":{"host_pid":5}}"#,
		] {
			std::fs::write(&P, Text).unwrap();
			let F = ShellStateFile::peek(&P);
			assert!(F.hidden_taskbar().is_none(), "{Text}");
			assert!(F.has_hidden_taskbar_key(), "{Text}");
		}
		std::fs::write(&P, r#"{"version":1,"hidden_taskbar":{"host_pid":5,"windows":[{"hwnd":"x"},{"hwnd":7,"class":"Shell_TrayWnd","pid":9}]}}"#).unwrap();
		let F = ShellStateFile::peek(&P);
		assert!(F.hidden_taskbar().is_none() && F.has_hidden_taskbar_key(), "a partly unreadable record is garbled as a whole");
		std::fs::write(&P, r#"{"version":1,"hidden_taskbar":{"host_pid":5,"windows":[{"hwnd":7,"class":"Shell_TrayWnd","pid":9}]}}"#).unwrap();
		let R = ShellStateFile::peek(&P).hidden_taskbar().unwrap();
		assert_eq!((R.host_pid, R.host_start, R.windows.len(), R.windows[0].start), (5, 0, 1, 0));
		cleanup(&D);

	}

	#[test]
	fn the_hidden_taskbar_record_survives_the_guards_own_rewrites() {

		let D = temp("hidden-keep");
		let P = path_in(&D);
		let mut F = ShellStateFile::empty();
		F.set_hidden_taskbar(&rec());
		F.save(&P).unwrap();
		let mut G = ShellStateFile::load(&P);
		G.apply(&Persist::Crashes(vec![Crash { at: 1, uptime_ms: 2 }]));
		G.save(&P).unwrap();
		assert_eq!(ShellStateFile::peek(&P).hidden_taskbar(), Some(rec()));
		cleanup(&D);

	}

	#[test]
	fn save_creates_missing_folders() {

		let D = temp("mkdir");
		let P = D.join("a").join("b").join(FILE_NAME);
		ShellStateFile::empty().save(&P).unwrap();
		assert!(P.exists());
		cleanup(&D);

	}

	#[test]
	fn a_leftover_temp_file_is_harmless() {

		let D = temp("tmp");
		let P = path_in(&D);
		std::fs::write(D.join("shell-state.json.tmp"), b"half a wri").unwrap();
		assert_eq!(ShellStateFile::load(&P).status, LoadStatus::Missing);
		ShellStateFile::empty().save(&P).unwrap();
		assert_eq!(ShellStateFile::peek(&P).status, LoadStatus::Ok);
		cleanup(&D);

	}
}
