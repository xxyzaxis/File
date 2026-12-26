use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use fw_core::attrs;
use fw_core::media_duration::MediaProbe;
use fw_core::propcols::{PropCell, PropKind, PropValue};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::{
	PROPVARIANT, PropVariantToBoolean, PropVariantToDouble, PropVariantToFileTime, PropVariantToInt64, PropVariantToUInt64,
};
use windows::Win32::System::Variant::{
	PSTF_UTC, VT_BOOL, VT_FILETIME, VT_I1, VT_I2, VT_I4, VT_I8, VT_INT, VT_NULL, VT_R4, VT_R8, VT_UI1, VT_UI2, VT_UI4, VT_UI8, VT_UINT,
};
use windows::Win32::UI::Shell::PropertiesSystem::{
	GETPROPERTYSTOREFLAGS, GPS_BESTEFFORT, GPS_NO_OPLOCK, IPropertyDescription, IPropertyDescriptionList, IPropertyStore, PDEF_COLUMN,
	PDEF_VIEWABLE, PDFF_DEFAULT, PDTF_MASK_ALL, PDTF_MULTIPLEVALUES, PDVF_HIDDEN, PROPDESC_ENUMFILTER, PSEnumeratePropertyDescriptions,
	PSFormatForDisplayAlloc, PSGetPropertyDescriptionByName, PSGetPropertyKeyFromName, SHGetPropertyStoreFromParsingName,
};
use windows::core::{Interface, PCWSTR, PWSTR};

use crate::wide::wide;

pub fn kind_of_vartype(Vt: u16) -> PropKind {

	if Vt & 0xf000 != 0 {
		return PropKind::Text;
	}
	match Vt {
		2..=6 | 16..=23 => PropKind::Number,
		11 => PropKind::Bool,
		64 => PropKind::DateTime,
		_ => PropKind::Text,
	}

}

pub fn is_online_only(Attributes: u32) -> bool {
	Attributes & (attrs::OFFLINE | attrs::RECALL_ON_OPEN | attrs::RECALL_ON_DATA_ACCESS) != 0
}

pub fn filetime_to_unix_ms(Ticks: u64) -> i64 {

	if Ticks == 0 {
		return 0;
	}
	(Ticks / 10_000) as i64 - 11_644_473_600_000

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropInfo {
	pub canonical: String,
	pub display: String,
	pub kind: PropKind,
	pub default_width: u16,
	pub multiple: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
	Viewable,
	Column,
}

fn take_pwstr(P: PWSTR) -> String {

	if P.is_null() {
		return String::new();
	}
	let S = unsafe { P.to_string().unwrap_or_default() };
	unsafe { CoTaskMemFree(Some(P.0 as *const _)) };
	S

}

fn info_of(D: &IPropertyDescription) -> Option<PropInfo> {
	unsafe {
		let Canonical = take_pwstr(D.GetCanonicalName().ok()?);
		let Display = take_pwstr(D.GetDisplayName().ok()?);
		if Canonical.is_empty() || Display.trim().is_empty() {
			return None;
		}
		if D.GetViewFlags().is_ok_and(|F| F.0 & PDVF_HIDDEN.0 != 0) {
			return None;
		}
		let Kind = kind_of_vartype(D.GetPropertyType().unwrap_or(0));
		let Multiple = D.GetTypeFlags(PDTF_MASK_ALL).is_ok_and(|F| F.0 & PDTF_MULTIPLEVALUES.0 != 0);
		let Chars = D.GetDefaultColumnWidth().unwrap_or(0);
		let DefaultWidth = if Chars == 0 { fw_core::propcols::DEFAULT_WIDTH } else { (Chars * 7 + 16).clamp(90, 260) as u16 };
		Some(PropInfo { canonical: Canonical, display: Display.trim().to_string(), kind: Kind, default_width: DefaultWidth, multiple: Multiple })
	}
}

fn enumerate(Filter: PROPDESC_ENUMFILTER) -> Vec<PropInfo> {

	let mut Raw = std::ptr::null_mut();
	let List: IPropertyDescriptionList = unsafe {
		if PSEnumeratePropertyDescriptions(Filter, &IPropertyDescriptionList::IID, &mut Raw).is_err() || Raw.is_null() {
			return Vec::new();
		}
		IPropertyDescriptionList::from_raw(Raw)
	};
	let N = unsafe { List.GetCount().unwrap_or(0) };
	let mut Out: Vec<PropInfo> = (0..N)
		.filter_map(|I| {
			let D: IPropertyDescription = unsafe { List.GetAt(I).ok()? };
			info_of(&D)
		})
		.collect();
	Out.sort_by_cached_key(|P| (fw_core::sort::lower(&P.display), P.canonical.clone()));
	Out.dedup_by(|a, B| a.canonical == B.canonical);
	Out

}

pub fn list_properties(Which: Listing) -> Vec<PropInfo> {

	let Filter = match Which {
		Listing::Viewable => PDEF_VIEWABLE,
		Listing::Column => PDEF_COLUMN,
	};
	crate::sta::call(Duration::from_secs(30), move || enumerate(Filter)).unwrap_or_default()

}

pub fn describe(Names: &[Arc<str>]) -> Vec<Option<PropInfo>> {

	let N = Names.len();
	let Names: Vec<Arc<str>> = Names.to_vec();
	crate::sta::call(Duration::from_secs(15), move || {
		Names
			.iter()
			.map(|N| {
				let W = wide(&**N);
				let mut Raw = std::ptr::null_mut();
				unsafe {
					PSGetPropertyDescriptionByName(PCWSTR(W.as_ptr()), &IPropertyDescription::IID, &mut Raw).ok()?;
					if Raw.is_null() {
						return None;
					}
					info_of(&IPropertyDescription::from_raw(Raw))
				}
			})
			.collect()
	})
	.unwrap_or_else(|| vec![None; N])

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFail {
	Timeout,
	Unavailable,
	OnlineOnly,
}

pub trait PropSource: Send + Sync {
	fn read(&self, path: &Path, Names: &[Arc<str>]) -> Result<Vec<PropCell>, ReadFail>;
}

type KeyMap = Mutex<HashMap<Arc<str>, Option<PROPERTYKEY>>>;

pub struct SystemSource {
	limit: Duration,
	flags: GETPROPERTYSTOREFLAGS,
	keys: Arc<KeyMap>,
}

impl SystemSource {
	pub fn new(Limit: Duration) -> Self {
		Self { limit: Limit, flags: GPS_BESTEFFORT | GPS_NO_OPLOCK, keys: Arc::new(Mutex::new(HashMap::new())) }
	}

	pub fn with_flags(Limit: Duration, Flags: i32) -> Self {
		Self { flags: GETPROPERTYSTOREFLAGS(Flags), ..Self::new(Limit) }
	}
}

fn key_of(Keys: &KeyMap, Name: &Arc<str>) -> Option<PROPERTYKEY> {

	if let Some(K) = Keys.lock().get(Name) {
		return *K;
	}
	let W = wide(&**Name);
	let mut Key = PROPERTYKEY::default();
	let K = unsafe { PSGetPropertyKeyFromName(PCWSTR(W.as_ptr()), &mut Key) }.ok().map(|_| Key);
	Keys.lock().insert(Name.clone(), K);
	K

}

pub fn date_value(Ticks: u64) -> PropValue {
	if Ticks == 0 { PropValue::Empty } else { PropValue::Int(filetime_to_unix_ms(Ticks)) }
}

fn value_of(Pv: &PROPVARIANT, Text: &str) -> PropValue {

	let Vt = Pv.vt();
	if Vt.0 & 0xf000 != 0 {
		return PropValue::text(Text);
	}
	unsafe {
		match Vt {
			VT_I1 | VT_I2 | VT_I4 | VT_I8 | VT_INT | VT_UI1 | VT_UI2 | VT_UI4 | VT_UINT => PropVariantToInt64(Pv).map(PropValue::Int).unwrap_or_default(),
			VT_UI8 => PropVariantToUInt64(Pv).map(|V| PropValue::Int(V.min(i64::MAX as u64) as i64)).unwrap_or_default(),
			VT_R4 | VT_R8 => PropVariantToDouble(Pv).map(PropValue::float).unwrap_or_default(),
			VT_BOOL => PropVariantToBoolean(Pv).map(|B| PropValue::Int(i64::from(B.as_bool()))).unwrap_or_default(),
			VT_FILETIME => PropVariantToFileTime(Pv, PSTF_UTC)
				.map(|Ft| date_value((u64::from(Ft.dwHighDateTime) << 32) | u64::from(Ft.dwLowDateTime)))
				.unwrap_or_default(),
			_ => PropValue::text(Text),
		}
	}

}

fn read_cell(Store: &IPropertyStore, Key: &PROPERTYKEY) -> PropCell {

	let Ok(Pv) = (unsafe { Store.GetValue(Key) }) else { return PropCell::empty() };
	if Pv.is_empty() || Pv.vt() == VT_NULL {
		return PropCell::empty();
	}
	let Text = unsafe {
		match PSFormatForDisplayAlloc(Key, &Pv, PDFF_DEFAULT) {
			Ok(S) => take_pwstr(S).trim().to_string(),
			Err(_) => String::new(),
		}
	};
	let Value = value_of(&Pv, &Text);
	if Text.is_empty() && Value.is_empty() {
		return PropCell::empty();
	}
	PropCell::new(&Text, Value)

}

fn read_on_sta(path: &Path, Names: &[Arc<str>], Keys: &KeyMap, Flags: GETPROPERTYSTOREFLAGS) -> Result<Vec<PropCell>, ReadFail> {

	let mut W = wide(path);
	for c in W.iter_mut().filter(|c| **c == u16::from(b'/')) {
		*c = u16::from(b'\\');
	}
	let Store: IPropertyStore =
		unsafe { SHGetPropertyStoreFromParsingName(PCWSTR(W.as_ptr()), None, Flags) }.map_err(|_| ReadFail::Unavailable)?;
	Ok(Names
		.iter()
		.map(|N| match key_of(Keys, N) {
			Some(K) => read_cell(&Store, &K),
			None => PropCell::empty(),
		})
		.collect())

}

pub fn precheck(Attributes: u32) -> Result<(), ReadFail> {
	if is_online_only(Attributes) {
		Err(ReadFail::OnlineOnly)
	} else if Attributes & attrs::DIRECTORY != 0 {
		Err(ReadFail::Unavailable)
	} else {
		Ok(())
	}
}

pub const COMMENT: &str = "System.Comment";

pub const RATING: &str = "System.Rating";

pub const LINK_TARGET: &str = "System.Link.TargetParsingPath";

fn ini_text(Bytes: &[u8], Acp: u32) -> String {

	if let Some(Rest) = Bytes.strip_prefix(&[0xFF, 0xFE]) {
		let Units: Vec<u16> = Rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
		return String::from_utf16_lossy(&Units);
	}
	if let Some(Rest) = Bytes.strip_prefix(&[0xFE, 0xFF]) {
		let Units: Vec<u16> = Rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
		return String::from_utf16_lossy(&Units);
	}
	let Bytes = Bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(Bytes);
	if let Ok(Text) = std::str::from_utf8(Bytes) {
		return Text.to_string();
	}
	let Label = match Acp {
		932 => "shift_jis".to_string(),
		936 => "gbk".to_string(),
		949 => "euc-kr".to_string(),
		950 => "big5".to_string(),
		65001 => "utf-8".to_string(),
		_ => format!("windows-{Acp}"),
	};
	match encoding_rs::Encoding::for_label(Label.as_bytes()) {
		Some(Enc) => Enc.decode(Bytes).0.into_owned(),
		None => String::from_utf8_lossy(Bytes).into_owned(),
	}

}

fn folder_cells(path: &Path, Attributes: u32, Names: &[Arc<str>], Target: Option<&Path>) -> Vec<PropCell> {

	let WantIni = Attributes & (attrs::READONLY | attrs::SYSTEM) != 0 && Names.iter().any(|N| &**N == COMMENT || &**N == RATING);
	let Ini = WantIni.then(|| {
		std::fs::read(path.join("desktop.ini")).ok().map(|Bytes| {
			let Acp = unsafe { windows::Win32::Globalization::GetACP() };
			ini_text(&Bytes, Acp)
		})
	}).flatten();
	let Note = Ini.as_deref().and_then(fw_core::wintags::folder_note);
	let Rating = Ini.as_deref().and_then(fw_core::wintags::folder_rating);
	Names
		.iter()
		.map(|N| {
			if &**N == COMMENT {
				match &Note {
					Some(Text) => PropCell::new(Text, PropValue::text(Text)),
					None => PropCell::empty(),
				}
			} else if &**N == RATING {
				match Rating {
					Some(R) => PropCell::new(&R.to_string(), PropValue::Int(i64::from(R))),
					None => PropCell::empty(),
				}
			} else if &**N == LINK_TARGET {
				match Target {
					Some(t) => {
						let Text = t.to_string_lossy();
						PropCell::new(&Text, PropValue::text(&Text))
					}
					None => PropCell::empty(),
				}
			} else {
				PropCell::empty()
			}
		})
		.collect()

}

fn with_link_target(mut Cells: Vec<PropCell>, Names: &[Arc<str>], Target: Option<&Path>) -> Vec<PropCell> {

	if let Some(Target) = Target {
		let Text = Target.to_string_lossy();
		for (N, Cell) in Names.iter().zip(&mut Cells) {
			if &**N == LINK_TARGET {
				*Cell = PropCell::new(&Text, PropValue::text(&Text));
			}
		}
	}
	Cells

}

pub const DURATION: &str = "System.Media.Duration";
pub const FRAME_WIDTH: &str = "System.Video.FrameWidth";
pub const FRAME_HEIGHT: &str = "System.Video.FrameHeight";
pub const FRAME_RATE: &str = "System.Video.FrameRate";
pub const TOTAL_BITRATE: &str = "System.Video.TotalBitrate";

fn cell_is_empty(Cell: &PropCell) -> bool {
	Cell.value.is_empty() && Cell.text.is_empty()
}

fn video_fallback_wanted(Names: &[Arc<str>], Cells: &[PropCell]) -> bool {
	Names.iter().zip(Cells).any(|(N, c)| {
		matches!(&**N, DURATION | FRAME_WIDTH | FRAME_HEIGHT | FRAME_RATE | TOTAL_BITRATE) && cell_is_empty(c)
	})
}

fn duration_ticks(Names: &[Arc<str>], Cells: &[PropCell]) -> Option<u64> {
	Names.iter().zip(Cells).find_map(|(N, c)| match (&**N, &c.value) {
		(DURATION, PropValue::Int(V)) if *V > 0 => Some(*V as u64),
		_ => None,
	})
}

fn video_probe_wanted(Names: &[Arc<str>], Cells: &[PropCell]) -> bool {

	let Empty = |Want: &str| Names.iter().zip(Cells).any(|(N, c)| &**N == Want && cell_is_empty(c));
	Empty(DURATION) || Empty(FRAME_WIDTH) || Empty(FRAME_HEIGHT) || Empty(FRAME_RATE) || (Empty(TOTAL_BITRATE) && duration_ticks(Names, Cells).is_none())

}

fn has_probe_ext(path: &Path) -> bool {

	const EXTS: &[&str] = &["mp4", "m4v", "mov", "m4a", "3gp", "3g2", "mkv", "webm", "mka"];
	path.extension().and_then(|E| E.to_str()).is_some_and(|Ext| EXTS.iter().any(|E| Ext.eq_ignore_ascii_case(E)))

}

fn duration_text(Ticks: u64) -> String {

	let Secs = fw_core::format::duration_secs_from_100ns(Ticks).unwrap_or(0);
	format!("{:02}:{:02}:{:02}", Secs / 3600, Secs / 60 % 60, Secs % 60)

}

fn frame_rate_text(Milli: u32) -> String {

	let (Whole, Frac) = (Milli / 1000, Milli % 1000);
	if Frac == 0 {
		return Whole.to_string();
	}
	let mut Text = format!("{Whole}.{Frac:03}");
	while Text.ends_with('0') {
		Text.pop();
	}
	Text

}

fn total_bitrate_bps(FileSize: u64, Duration100ns: u64) -> Option<u64> {

	if FileSize == 0 || Duration100ns == 0 {
		return None;
	}
	let Bps = u128::from(FileSize) * 8 * 10_000_000 / u128::from(Duration100ns);
	(Bps > 0).then(|| u64::try_from(Bps).unwrap_or(u64::MAX))

}

fn int_cell(Text: String, Value: u64) -> PropCell {
	PropCell::new(&Text, PropValue::Int(Value.min(i64::MAX as u64) as i64))
}

pub fn fill_video_cells(Names: &[Arc<str>], Cells: &mut [PropCell], Probe: &MediaProbe, FileSize: u64) {

	for (Name, Cell) in Names.iter().zip(Cells.iter_mut()) {
		if !cell_is_empty(Cell) {
			continue;
		}
		*Cell = match &**Name {
			DURATION => Probe.duration_100ns.map_or_else(PropCell::empty, |t| int_cell(duration_text(t), t)),
			FRAME_WIDTH => Probe.width.map_or_else(PropCell::empty, |W| int_cell(W.to_string(), u64::from(W))),
			FRAME_HEIGHT => Probe.height.map_or_else(PropCell::empty, |H| int_cell(H.to_string(), u64::from(H))),
			FRAME_RATE => Probe.frame_rate_milli.map_or_else(PropCell::empty, |F| int_cell(frame_rate_text(F), u64::from(F))),
			_ => continue,
		};
	}
	let Some(Ticks) = duration_ticks(Names, Cells).or(Probe.duration_100ns) else { return };
	let Some(Bps) = total_bitrate_bps(FileSize, Ticks) else { return };
	for (Name, Cell) in Names.iter().zip(Cells.iter_mut()) {
		if &**Name == TOTAL_BITRATE && cell_is_empty(Cell) {
			*Cell = int_cell(format!("{} kbps", Bps.saturating_add(500) / 1000), Bps);
		}
	}

}

fn fill_missing_video_cells(path: &Path, Names: &[Arc<str>], Cells: &mut [PropCell], FileSize: u64) {

	if !video_fallback_wanted(Names, Cells) {
		return;
	}
	let Probe = if video_probe_wanted(Names, Cells) && has_probe_ext(path) {
		fw_core::media_duration::probe(path)
	} else {
		MediaProbe::default()
	};
	fill_video_cells(Names, Cells, &Probe, FileSize);

}

fn call_timed<R: Send + 'static>(QueueWait: Duration, RunLimit: Duration, F: impl FnOnce() -> R + Send + 'static) -> Option<R> {

	let (StartedTx, StartedRx) = std::sync::mpsc::sync_channel::<()>(1);
	let (Tx, Rx) = std::sync::mpsc::sync_channel::<R>(1);
	let Skip = Arc::new(AtomicBool::new(false));
	let SkipThere = Skip.clone();
	crate::sta::run(move |_| {
		if SkipThere.load(Ordering::SeqCst) {
			return;
		}
		let _ = StartedTx.send(());
		let _ = Tx.send(F());
	});
	if StartedRx.recv_timeout(QueueWait).is_err() {
		Skip.store(true, Ordering::SeqCst);
		return None;
	}
	Rx.recv_timeout(RunLimit).ok()

}

impl PropSource for SystemSource {
	fn read(&self, path: &Path, Names: &[Arc<str>]) -> Result<Vec<PropCell>, ReadFail> {

		use std::os::windows::fs::MetadataExt;
		let mut FileSize = 0;
		match std::fs::symlink_metadata(path) {
			Ok(Md) => {
				FileSize = Md.len();
				let Attributes = Md.file_attributes();
				if is_online_only(Attributes) {
					return Err(ReadFail::OnlineOnly);
				}
				let Target = if Attributes & attrs::REPARSE_POINT != 0 && Names.iter().any(|N| &**N == LINK_TARGET) {
					crate::listing::link_target(path).map(|t| std::path::absolute(&t).unwrap_or(t))
				} else {
					None
				};
				if Attributes & attrs::DIRECTORY != 0 {
					if Target.is_some() || Names.iter().any(|N| &**N == COMMENT || &**N == RATING) {
						return Ok(folder_cells(path, Attributes, Names, Target.as_deref()));
					}
					return Err(ReadFail::Unavailable);
				}
				let (P, N, Keys, Flags) = (path.to_path_buf(), Names.to_vec(), self.keys.clone(), self.flags);
				return match call_timed(QUEUE_WAIT, self.limit, move || read_on_sta(&P, &N, &Keys, Flags)) {
					Some(Ok(mut Cells)) => {
						fill_missing_video_cells(path, Names, &mut Cells, FileSize);
						Ok(with_link_target(Cells, Names, Target.as_deref()))
					}
					Some(Err(_)) if Target.is_some() => {
						Ok(with_link_target(vec![PropCell::empty(); Names.len()], Names, Target.as_deref()))
					}
					Some(Err(E)) => Err(E),
					None => Err(ReadFail::Timeout),
				};
			}
			Err(_) => Err(ReadFail::Unavailable),
		}

	}
}

pub const QUEUE_WAIT: Duration = Duration::from_secs(10);

type FakeAnswer = dyn Fn(&Path, &[Arc<str>]) -> Result<Vec<PropCell>, ReadFail> + Send + Sync;

pub struct FakeSource {
	answer: Box<FakeAnswer>,
	pub calls: AtomicUsize,
}

impl FakeSource {
	pub fn new(Answer: impl Fn(&Path, &[Arc<str>]) -> Result<Vec<PropCell>, ReadFail> + Send + Sync + 'static) -> Self {
		Self { answer: Box::new(Answer), calls: AtomicUsize::new(0) }
	}
}

impl PropSource for FakeSource {
	fn read(&self, path: &Path, Names: &[Arc<str>]) -> Result<Vec<PropCell>, ReadFail> {

		self.calls.fetch_add(1, Ordering::SeqCst);
		(self.answer)(path, Names)

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchEnd {
	Finished,
	Cancelled,
	Stalled,
}

pub const STRIKES: usize = 3;

pub fn read_batch<T>(
	Src: &dyn PropSource,
	Jobs: impl IntoIterator<Item = (T, PathBuf)>,
	Names: &[Arc<str>],
	Cancel: &AtomicBool,
	mut OnResult: impl FnMut(T, Result<Vec<PropCell>, ReadFail>),
) -> BatchEnd {

	let mut Strikes = 0;
	for (Tag, path) in Jobs {
		if Cancel.load(Ordering::Relaxed) {
			return BatchEnd::Cancelled;
		}
		let R = Src.read(&path, Names);
		if R == Err(ReadFail::Timeout) {
			Strikes += 1;
			OnResult(Tag, R);
			if Strikes >= STRIKES {
				return BatchEnd::Stalled;
			}
		} else {
			Strikes = 0;
			OnResult(Tag, R);
		}
	}
	BatchEnd::Finished

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueJob {
	pub path: PathBuf,
	pub size: u64,
	pub modified_ms: i64,
}

pub struct Done {
	pub job: QueueJob,
	pub names: Arc<[Arc<str>]>,
	pub result: Result<Vec<PropCell>, ReadFail>,
}

struct QueueState {
	jobs: VecDeque<QueueJob>,
	names: Arc<[Arc<str>]>,
	quit: bool,
	paused_until: Option<Instant>,
	running: bool,
	current: Option<PathBuf>,
}

struct QueueShared {
	state: Mutex<QueueState>,
	wake: Condvar,
}

pub struct ReadQueue {
	src: Arc<dyn PropSource>,
	sink: Arc<dyn Fn(Done) + Send + Sync>,
	shared: Arc<QueueShared>,
}

pub const STALL_PAUSE: Duration = Duration::from_secs(10);

impl ReadQueue {
	pub fn new(Src: Arc<dyn PropSource>, Sink: impl Fn(Done) + Send + Sync + 'static) -> Self {

		let Shared = Arc::new(QueueShared {
			state: Mutex::new(QueueState { jobs: VecDeque::new(), names: Arc::from(Vec::new()), quit: false, paused_until: None, running: false, current: None }),
			wake: Condvar::new(),
		});
		Self { src: Src, sink: Arc::new(Sink), shared: Shared }

	}

	pub fn replace(&self, Names: Arc<[Arc<str>]>, Jobs: Vec<QueueJob>) {

		let mut St = self.shared.state.lock();
		if St.paused_until.is_some_and(|t| Instant::now() < t) {
			return;
		}
		St.paused_until = None;
		St.names = Names;
		let Current = St.current.clone();
		St.jobs = Jobs.into_iter().filter(|J| Some(&J.path) != Current.as_ref()).collect();
		let Start = !St.running && !St.jobs.is_empty();
		if Start {
			St.running = true;
		}
		drop(St);
		if Start {
			let (Src, Sink, Shared) = (self.src.clone(), self.sink.clone(), self.shared.clone());
			let Spawned = std::thread::Builder::new().name("fw-propread".into()).spawn(move || run_queue(Src, Sink, Shared));
			if Spawned.is_err() {
				self.shared.state.lock().running = false;
			}
		} else {
			self.shared.wake.notify_one();
		}

	}

	pub fn clear(&self) {
		self.shared.state.lock().jobs.clear();
	}

	pub fn waiting(&self) -> usize {
		self.shared.state.lock().jobs.len()
	}

	pub fn paused(&self) -> bool {
		self.shared.state.lock().paused_until.is_some_and(|t| Instant::now() < t)
	}
}

impl Drop for ReadQueue {
	fn drop(&mut self) {

		let mut St = self.shared.state.lock();
		St.quit = true;
		St.jobs.clear();
		drop(St);
		self.shared.wake.notify_all();

	}
}

fn run_queue(Src: Arc<dyn PropSource>, Sink: Arc<dyn Fn(Done) + Send + Sync>, Shared: Arc<QueueShared>) {

	let mut Strikes = 0;
	loop {
		let (Job, Names) = {
			let mut St = Shared.state.lock();
			loop {
				if St.quit {
					St.running = false;
					return;
				}
				if let Some(J) = St.jobs.pop_front() {
					St.current = Some(J.path.clone());
					break (J, St.names.clone());
				}
				if Shared.wake.wait_for(&mut St, Duration::from_secs(60)).timed_out() && St.jobs.is_empty() {
					St.running = false;
					return;
				}
			}
		};
		let Result = Src.read(&Job.path, &Names);
		if Result == Err(ReadFail::Timeout) {
			Strikes += 1;
		} else {
			Strikes = 0;
		}
		Sink(Done { job: Job, names: Names, result: Result });
		let mut St = Shared.state.lock();
		St.current = None;
		if Strikes >= STRIKES {
			Strikes = 0;
			St.jobs.clear();
			St.paused_until = Some(Instant::now() + STALL_PAUSE);
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::mpsc;

	fn names(Items: &[&str]) -> Vec<Arc<str>> {
		Items.iter().map(|S| Arc::from(*S)).collect()
	}

	fn cell(S: &str) -> PropCell {
		PropCell::new(S, PropValue::text(S))
	}

	#[test]
	fn a_vartype_decides_the_kind() {

		assert_eq!(kind_of_vartype(31), PropKind::Text);
		assert_eq!(kind_of_vartype(19), PropKind::Number);
		assert_eq!(kind_of_vartype(21), PropKind::Number);
		assert_eq!(kind_of_vartype(5), PropKind::Number);
		assert_eq!(kind_of_vartype(64), PropKind::DateTime);
		assert_eq!(kind_of_vartype(11), PropKind::Bool);
		assert_eq!(kind_of_vartype(0x1000 | 31), PropKind::Text, "a list of strings");
		assert_eq!(kind_of_vartype(0x1000 | 19), PropKind::Text, "a list of numbers is shown as text");

	}

	#[test]
	fn online_only_files_are_the_ones_a_read_would_download() {

		assert!(is_online_only(attrs::RECALL_ON_DATA_ACCESS));
		assert!(is_online_only(attrs::RECALL_ON_OPEN | attrs::ARCHIVE));
		assert!(is_online_only(attrs::OFFLINE));
		assert!(!is_online_only(attrs::ARCHIVE | attrs::HIDDEN));
		assert!(!is_online_only(0));

	}

	#[test]
	fn file_times_become_unix_milliseconds() {

		assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000), 0, "1970");
		assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000 + 10_000_000), 1000);
		assert_eq!(filetime_to_unix_ms(0), 0);

	}

	#[test]
	fn a_batch_reads_in_order_and_stops_when_cancelled() {

		let Src = FakeSource::new(|P, N| Ok(N.iter().map(|_| cell(&P.to_string_lossy())).collect()));
		let Jobs: Vec<(usize, PathBuf)> = (0..5).map(|I| (I, PathBuf::from(format!("f{I}")))).collect();
		let Cancel = AtomicBool::new(false);
		let mut Got = Vec::new();
		let End = read_batch(&Src, Jobs.clone(), &names(&["a", "b"]), &Cancel, |t, R| Got.push((t, R.unwrap().len())));
		assert_eq!(End, BatchEnd::Finished);
		assert_eq!(Got, vec![(0, 2), (1, 2), (2, 2), (3, 2), (4, 2)]);

		let mut Seen = 0;
		let End = read_batch(&Src, Jobs, &names(&["a"]), &Cancel, |t, _| {
			Seen += 1;
			if t == 1 {
				Cancel.store(true, Ordering::Relaxed);
			}
		});
		assert_eq!(End, BatchEnd::Cancelled);
		assert_eq!(Seen, 2, "the file after the cancel was not read");

	}

	#[test]
	fn one_slow_file_does_not_stop_the_batch_but_three_in_a_row_do_on_a_fake_source() {

		let Src = FakeSource::new(|P, _| if P.to_string_lossy().starts_with("slow") { Err(ReadFail::Timeout) } else { Ok(vec![cell("x")]) });
		let Cancel = AtomicBool::new(false);
		let Run = |Files: &[&str]| {
			let mut Fails = 0;
			let End = read_batch(&Src, Files.iter().enumerate().map(|(I, F)| (I, PathBuf::from(F))), &names(&["a"]), &Cancel, |_, R| {
				Fails += usize::from(R.is_err());
			});
			(End, Fails)
		};
		assert_eq!(Run(&["a", "slow1", "b", "slow2", "c", "slow3", "d"]), (BatchEnd::Finished, 3), "answers in between reset the count");
		assert_eq!(Run(&["a", "slow1", "slow2", "slow3", "b", "c"]), (BatchEnd::Stalled, 3));

	}

	#[test]
	fn a_zero_date_is_no_value_and_the_attributes_decide_what_is_read() {

		assert_eq!(date_value(0), PropValue::Empty, "an empty FILETIME sorts with the files that have no date");
		assert_eq!(date_value(116_444_736_000_000_000 + 10_000_000), PropValue::Int(1000));
		assert_eq!(precheck(attrs::RECALL_ON_DATA_ACCESS), Err(ReadFail::OnlineOnly));
		assert_eq!(precheck(attrs::OFFLINE | attrs::ARCHIVE), Err(ReadFail::OnlineOnly));
		assert_eq!(precheck(attrs::DIRECTORY), Err(ReadFail::Unavailable));
		assert_eq!(precheck(attrs::ARCHIVE | attrs::HIDDEN), Ok(()));
		assert_eq!(precheck(attrs::DIRECTORY | attrs::RECALL_ON_OPEN), Err(ReadFail::OnlineOnly));

	}

	#[test]
	fn a_folder_note_reads_in_utf16_and_in_the_ansi_code_page() {

		let Text = "[.ShellClassInfo]\r\nInfoTip=\u{6e38}\u{620f}\u{5e93}\r\n";
		let mut Utf16 = vec![0xFF, 0xFE];
		Utf16.extend(Text.encode_utf16().flat_map(|U| U.to_le_bytes()));
		assert_eq!(fw_core::wintags::folder_note(&ini_text(&Utf16, 936)).as_deref(), Some("\u{6e38}\u{620f}\u{5e93}"));
		let mut Gbk = b"[.ShellClassInfo]\r\nInfoTip=".to_vec();
		Gbk.extend_from_slice(&[0xD3, 0xCE, 0xCF, 0xB7, 0xBF, 0xE2]);
		Gbk.extend_from_slice(b"\r\n");
		assert_eq!(fw_core::wintags::folder_note(&ini_text(&Gbk, 936)).as_deref(), Some("\u{6e38}\u{620f}\u{5e93}"));

	}

	#[test]
	fn work_in_front_of_a_job_on_the_shell_thread_is_not_charged_to_it() {

		crate::sta::run(|_| std::thread::sleep(Duration::from_millis(300)));
		assert_eq!(call_timed(Duration::from_secs(10), Duration::from_millis(100), || 7), Some(7));
		assert_eq!(call_timed(Duration::from_secs(10), Duration::from_millis(50), || std::thread::sleep(Duration::from_millis(400))), None);
		assert_eq!(call_timed(Duration::from_secs(10), Duration::from_secs(10), || 1), Some(1), "the thread lives on");

	}

	#[test]
	fn a_job_that_never_got_its_turn_is_skipped_when_the_turn_comes() {

		let Ran = Arc::new(AtomicBool::new(false));
		crate::sta::run(|_| std::thread::sleep(Duration::from_millis(300)));
		let R = Ran.clone();
		assert_eq!(call_timed(Duration::from_millis(50), Duration::from_secs(10), move || R.store(true, Ordering::SeqCst)), None);
		assert_eq!(call_timed(Duration::from_secs(10), Duration::from_secs(10), || 1), Some(1));
		assert!(!Ran.load(Ordering::SeqCst), "nobody was waiting for that file any more, so it was not read");

	}

	#[test]
	fn online_only_and_missing_files_are_reported_not_hidden() {

		let Src = FakeSource::new(|P, _| match P.to_string_lossy().as_ref() {
			"cloud" => Err(ReadFail::OnlineOnly),
			"gone" => Err(ReadFail::Unavailable),
			_ => Ok(vec![cell("v")]),
		});
		let mut Out = Vec::new();
		read_batch(&Src, [("cloud", PathBuf::from("cloud")), ("gone", PathBuf::from("gone")), ("ok", PathBuf::from("ok"))], &names(&["a"]), &AtomicBool::new(false), |t, R| {
			Out.push((t, R.map(|V| V.len())))
		});
		assert_eq!(Out, vec![("cloud", Err(ReadFail::OnlineOnly)), ("gone", Err(ReadFail::Unavailable)), ("ok", Ok(1))]);

	}

	fn job(Name: &str) -> QueueJob {
		QueueJob { path: PathBuf::from(Name), size: 1, modified_ms: 1 }
	}

	#[test]
	fn a_new_request_replaces_the_rows_that_have_not_started() {

		let (GateTx, GateRx) = mpsc::channel::<()>();
		let GateRx = Mutex::new(GateRx);
		let FirstStarted = Arc::new(AtomicBool::new(false));
		let Fs = FirstStarted.clone();
		let Src = Arc::new(FakeSource::new(move |P, _| {
			if P.to_string_lossy() == "first" {
				Fs.store(true, Ordering::SeqCst);
				let _ = GateRx.lock().recv_timeout(Duration::from_secs(10));
			}
			Ok(vec![cell("v")])
		}));
		let (Tx, Rx) = mpsc::channel::<String>();
		let Tx = Mutex::new(Tx);
		let Q = ReadQueue::new(Src.clone(), move |D| {
			let _ = Tx.lock().send(D.job.path.to_string_lossy().into_owned());
		});
		Q.replace(Arc::from(names(&["a"])), vec![job("first"), job("old1"), job("old2")]);
		while !FirstStarted.load(Ordering::SeqCst) {
			std::thread::sleep(Duration::from_millis(2));
		}
		Q.replace(Arc::from(names(&["a"])), vec![job("new1"), job("new2")]);
		assert_eq!(Q.waiting(), 2);
		GateTx.send(()).unwrap();
		let Got: Vec<String> = (0..3).map(|_| Rx.recv_timeout(Duration::from_secs(10)).unwrap()).collect();
		assert_eq!(Got, vec!["first", "new1", "new2"]);
		assert!(Rx.recv_timeout(Duration::from_millis(100)).is_err(), "old1 and old2 were never read");
		assert_eq!(Src.calls.load(Ordering::SeqCst), 3);

	}

	#[test]
	fn a_queue_that_stalls_pauses_and_nothing_is_read_while_it_does() {

		let Src = Arc::new(FakeSource::new(|_, _| Err(ReadFail::Timeout)));
		let (Tx, Rx) = mpsc::channel::<()>();
		let Tx = Mutex::new(Tx);
		let Q = ReadQueue::new(Src.clone(), move |_| {
			let _ = Tx.lock().send(());
		});
		Q.replace(Arc::from(names(&["a"])), (0..10).map(|I| job(&format!("f{I}"))).collect());
		for _ in 0..STRIKES {
			Rx.recv_timeout(Duration::from_secs(10)).unwrap();
		}
		let t = Instant::now();
		while !Q.paused() && t.elapsed() < Duration::from_secs(10) {
			std::thread::sleep(Duration::from_millis(2));
		}
		assert!(Q.paused());
		assert_eq!(Src.calls.load(Ordering::SeqCst), STRIKES, "the rest of the rows was not tried");
		Q.replace(Arc::from(names(&["a"])), vec![job("again")]);
		assert_eq!(Q.waiting(), 0, "a request during the pause is not queued");

	}

	#[test]
	fn dropping_the_queue_ends_its_thread() {

		let Src = Arc::new(FakeSource::new(|_, _| Ok(vec![cell("v")])));
		let Count = Arc::new(AtomicUsize::new(0));
		let c = Count.clone();
		let Q = ReadQueue::new(Src, move |_| {
			c.fetch_add(1, Ordering::SeqCst);
		});
		Q.replace(Arc::from(names(&["a"])), vec![job("x")]);
		let t = Instant::now();
		while Count.load(Ordering::SeqCst) < 1 && t.elapsed() < Duration::from_secs(10) {
			std::thread::sleep(Duration::from_millis(2));
		}
		let Shared = Q.shared.clone();
		drop(Q);
		let t = Instant::now();
		while Shared.state.lock().running && t.elapsed() < Duration::from_secs(10) {
			std::thread::sleep(Duration::from_millis(2));
		}
		assert!(!Shared.state.lock().running);

	}

	#[test]
	fn empty_video_cells_fill_from_the_header_probe() {

		let Wanted = names(&[DURATION, FRAME_WIDTH, FRAME_HEIGHT, FRAME_RATE, TOTAL_BITRATE, "System.Title"]);
		let Probe = MediaProbe { duration_100ns: Some(900_000_000), width: Some(1_920), height: Some(1_080), frame_rate_milli: Some(29_970) };
		let mut Cells = vec![PropCell::empty(), PropCell::empty(), PropCell::empty(), PropCell::empty(), PropCell::empty(), cell("Clip")];
		assert!(video_fallback_wanted(&Wanted, &Cells));
		assert!(video_probe_wanted(&Wanted, &Cells));
		fill_video_cells(&Wanted, &mut Cells, &Probe, 11_250_000);
		assert_eq!(Cells[0], PropCell::new("00:01:30", PropValue::Int(900_000_000)));
		assert_eq!(Cells[1], PropCell::new("1920", PropValue::Int(1_920)));
		assert_eq!(Cells[2], PropCell::new("1080", PropValue::Int(1_080)));
		assert_eq!(Cells[3], PropCell::new("29.97", PropValue::Int(29_970)));
		assert_eq!(Cells[4], PropCell::new("1000 kbps", PropValue::Int(1_000_000)));
		assert_eq!(Cells[5], cell("Clip"), "not a video cell, not touched");

		let mut Cells = vec![PropCell::new("00:00:10", PropValue::Int(100_000_000)), PropCell::empty()];
		fill_video_cells(&names(&[DURATION, FRAME_WIDTH]), &mut Cells, &Probe, 11_250_000);
		assert_eq!(Cells[0].value, PropValue::Int(100_000_000));
		assert_eq!(Cells[1].value, PropValue::Int(1_920));

		let mut Cells = vec![PropCell::empty(), PropCell::empty()];
		fill_video_cells(&names(&[FRAME_RATE, TOTAL_BITRATE]), &mut Cells, &MediaProbe::default(), 11_250_000);
		assert!(Cells.iter().all(|c| c.value.is_empty() && c.text.is_empty()));
		assert_eq!(frame_rate_text(30_000), "30");
		assert_eq!(frame_rate_text(23_976), "23.976");
		assert_eq!(total_bitrate_bps(0, 100_000_000), None);
		assert_eq!(total_bitrate_bps(1_000, 0), None);

	}

	#[test]
	fn a_blank_bitrate_needs_no_header_when_windows_gave_the_duration() {

		let Wanted = names(&[DURATION, FRAME_RATE, TOTAL_BITRATE]);
		let mut Cells = vec![PropCell::new("00:00:10", PropValue::Int(100_000_000)), PropCell::empty(), PropCell::empty()];
		assert!(video_probe_wanted(&Wanted, &Cells), "the frame rate is still missing");
		let Probe = MediaProbe { frame_rate_milli: Some(25_000), ..MediaProbe::default() };
		fill_video_cells(&Wanted, &mut Cells, &Probe, 12_500_000);
		assert_eq!(Cells[1], PropCell::new("25", PropValue::Int(25_000)));
		assert_eq!(Cells[2], PropCell::new("10000 kbps", PropValue::Int(10_000_000)));

		let Wanted = names(&[DURATION, TOTAL_BITRATE]);
		let Cells = vec![PropCell::new("00:00:10", PropValue::Int(100_000_000)), PropCell::empty()];
		assert!(video_fallback_wanted(&Wanted, &Cells));
		assert!(!video_probe_wanted(&Wanted, &Cells));
		assert!(!video_fallback_wanted(&names(&["System.Title"]), &[PropCell::empty()]));
		assert!(has_probe_ext(Path::new("clip.MKV")));
		assert!(!has_probe_ext(Path::new("clip.avi")));

	}

	#[test]
	fn the_system_source_reads_a_file_made_here_and_skips_a_folder() {

		let Dir = std::env::temp_dir().join(format!("fw-propcols-test-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("a.txt");
		std::fs::write(&File, vec![b'x'; 1536]).unwrap();
		let Src = SystemSource::new(Duration::from_secs(20));
		let Wanted = names(&["System.Size", "System.ItemTypeText", "System.Media.Duration", "No.Such.Property"]);
		let R = Src.read(&File, &Wanted);
		let Folder = Src.read(&Dir, &Wanted);
		let Missing = Src.read(&Dir.join("nope.txt"), &Wanted);
		let _ = std::fs::remove_dir_all(&Dir);
		let Cells = R.expect("the file is readable");
		assert_eq!(Cells.len(), 4);
		assert_eq!(Cells[0].value, PropValue::Int(1536), "the size is a number");
		assert!(!Cells[0].text.is_empty(), "and has the text Explorer shows");
		assert!(!Cells[1].text.is_empty());
		assert!(Cells[2].value.is_empty(), "a text file has no duration");
		assert!(Cells[3].value.is_empty(), "an unknown name is an empty cell, not an error");
		assert_eq!(Folder, Err(ReadFail::Unavailable));
		assert_eq!(Missing, Err(ReadFail::Unavailable));

	}

	#[test]
	fn a_link_target_fills_only_its_own_cell() {

		let Wanted = names(&[LINK_TARGET, "System.Size"]);
		let Cells = with_link_target(vec![PropCell::empty(), cell("x")], &Wanted, Some(Path::new(r"C:\real")));
		assert_eq!(&*Cells[0].text, r"C:\real");
		assert_eq!(Cells[0].value, PropValue::text(r"C:\real"));
		assert_eq!(&*Cells[1].text, "x", "the other cells keep the value the store gave");
		let Cells = with_link_target(vec![cell("shortcut target"), cell("x")], &Wanted, None);
		assert_eq!(&*Cells[0].text, "shortcut target", "no reparse target leaves the store value alone");

	}

	#[test]
	fn the_system_source_reads_the_target_of_a_junction() {

		let Dir = std::env::temp_dir().join(format!("fw-link-target-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("real")).unwrap();
		let Made = std::process::Command::new("cmd")
			.args(["/c", "mklink", "/J"])
			.arg(Dir.join("joined"))
			.arg(Dir.join("real"))
			.output()
			.is_ok_and(|O| O.status.success());
		if !Made {
			let _ = std::fs::remove_dir_all(&Dir);
			eprintln!("mklink /J did not run here: skipped");
			return;
		}
		let Src = SystemSource::new(Duration::from_secs(20));
		let Wanted = names(&[LINK_TARGET, "System.Size"]);
		let Cells = Src.read(&Dir.join("joined"), &Wanted).expect("the junction answers");
		let Plain = Src.read(&Dir.join("real"), &names(&[LINK_TARGET]));
		std::fs::remove_dir_all(Dir.join("real")).unwrap();
		let Broken = Src.read(&Dir.join("joined"), &Wanted).expect("a broken junction still answers");
		let _ = std::fs::remove_dir(Dir.join("joined"));
		let _ = std::fs::remove_dir_all(&Dir);
		let Want = Dir.join("real").to_string_lossy().to_lowercase();
		for Cells in [&Cells, &Broken] {
			assert_eq!(Cells[0].text.trim_end_matches('\\').to_lowercase(), Want, "the stored target is shown");
			assert!(Cells[1].value.is_empty(), "a folder link has no size value");
		}
		assert_eq!(Plain, Err(ReadFail::Unavailable), "a plain folder still has no link target");

	}

	#[test]
	fn a_relative_link_target_is_shown_without_dots() {

		let Dir = std::env::temp_dir().join(format!("fw-link-dots-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("links")).unwrap();
		let (Folder, File) = (Dir.join("links").join("folder"), Dir.join("links").join("file.txt"));
		let Made = std::os::windows::fs::symlink_dir(r"..\real", &Folder).is_ok() && std::os::windows::fs::symlink_file(r"..\real.txt", &File).is_ok();
		let Src = SystemSource::new(Duration::from_secs(20));
		let Read = Made.then(|| [&Folder, &File].map(|Link| Src.read(Link, &names(&[LINK_TARGET]))));
		let _ = std::fs::remove_dir(&Folder);
		let _ = std::fs::remove_dir_all(&Dir);
		let Some([Folder, File]) = Read else {
			eprintln!("symbolic links cannot be made here: skipped");
			return;
		};
		assert_eq!(&*Folder.expect("the folder link answers")[0].text, Dir.join("real").to_string_lossy());
		assert_eq!(&*File.expect("the file link answers")[0].text, Dir.join("real.txt").to_string_lossy());

	}

	#[test]
	fn the_system_lists_properties_with_display_names_and_describes_them_by_name() {

		let All = list_properties(Listing::Viewable);
		assert!(All.len() > 100, "{} properties", All.len());
		let Dur = All.iter().find(|P| P.canonical == "System.Media.Duration").expect("duration is listed");
		assert!(!Dur.display.is_empty());
		assert_eq!(Dur.kind, PropKind::Number);
		let Distinct: std::collections::HashSet<&str> = All.iter().map(|P| P.canonical.as_str()).collect();
		assert_eq!(Distinct.len(), All.len(), "no property twice");
		let D = describe(&names(&["System.Photo.DateTaken", "No.Such.Property"]));
		assert_eq!(D.len(), 2);
		assert_eq!(D[0].as_ref().map(|P| P.kind), Some(PropKind::DateTime));
		assert!(D[1].is_none());

	}
}
