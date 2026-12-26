use std::collections::VecDeque;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use fw_core::media_duration::MediaProbe;
use fw_core::propcols::{PropCell, PropKind, PropValue};

pub const COMMENT: &str = "System.Comment";
pub const LINK_TARGET: &str = "System.Link.TargetParsingPath";
pub const RATING: &str = "System.Rating";

pub const DURATION: &str = "System.Media.Duration";
pub const FRAME_WIDTH: &str = "System.Video.FrameWidth";
pub const FRAME_HEIGHT: &str = "System.Video.FrameHeight";
pub const FRAME_RATE: &str = "System.Video.FrameRate";
pub const TOTAL_BITRATE: &str = "System.Video.TotalBitrate";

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFail {
	Timeout,
	Unavailable,
	OnlineOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchEnd {
	Finished,
	Cancelled,
	Stalled,
}

pub const STRIKES: usize = 3;
pub const STALL_PAUSE: Duration = Duration::from_secs(10);

struct Def {
	canonical: &'static str,
	display: &'static str,
	kind: PropKind,
	width: u16,
}

const SCHEMA: &[Def] = &[
	Def { canonical: "System.Image.Dimensions", display: "Boyutlar", kind: PropKind::Text, width: 120 },
	Def { canonical: "System.Image.HorizontalSize", display: "Genişlik", kind: PropKind::Number, width: 90 },
	Def { canonical: "System.Image.VerticalSize", display: "Yükseklik", kind: PropKind::Number, width: 90 },
	Def { canonical: "System.Image.BitDepth", display: "Bit derinliği", kind: PropKind::Number, width: 90 },
	Def { canonical: "System.Photo.DateTaken", display: "Çekim tarihi", kind: PropKind::DateTime, width: 150 },
	Def { canonical: "System.Photo.CameraModel", display: "Kamera modeli", kind: PropKind::Text, width: 140 },
	Def { canonical: "System.Photo.CameraManufacturer", display: "Kamera üreticisi", kind: PropKind::Text, width: 130 },
	Def { canonical: DURATION, display: "Süre", kind: PropKind::Number, width: 100 },
	Def { canonical: FRAME_WIDTH, display: "Kare genişliği", kind: PropKind::Number, width: 100 },
	Def { canonical: FRAME_HEIGHT, display: "Kare yüksekliği", kind: PropKind::Number, width: 100 },
	Def { canonical: FRAME_RATE, display: "Kare hızı", kind: PropKind::Number, width: 100 },
	Def { canonical: TOTAL_BITRATE, display: "Toplam bit hızı", kind: PropKind::Number, width: 110 },
	Def { canonical: "System.Audio.EncodingBitrate", display: "Ses bit hızı", kind: PropKind::Number, width: 100 },
	Def { canonical: "System.Audio.SampleRate", display: "Örnekleme hızı", kind: PropKind::Number, width: 110 },
	Def { canonical: "System.Audio.ChannelCount", display: "Kanallar", kind: PropKind::Number, width: 90 },
	Def { canonical: LINK_TARGET, display: "Bağlantı hedefi", kind: PropKind::Text, width: 220 },
	Def { canonical: COMMENT, display: "Yorumlar", kind: PropKind::Text, width: 180 },
	Def { canonical: "System.FileOwner", display: "Sahip", kind: PropKind::Text, width: 110 },
	Def { canonical: "System.Security.Permissions", display: "İzinler", kind: PropKind::Text, width: 110 },
];

impl Def {
	fn to_info(&self) -> PropInfo {
		PropInfo {
			canonical: self.canonical.to_string(),
			display: crate::tr::tr(self.display).to_string(),
			kind: self.kind,
			default_width: self.width,
			multiple: false,
		}
	}
}

pub fn list_properties(_which: Listing) -> Vec<PropInfo> {
	SCHEMA.iter().map(Def::to_info).collect()
}

pub fn describe(Names: &[Arc<str>]) -> Vec<Option<PropInfo>> {
	Names.iter().map(|N| SCHEMA.iter().find(|D| D.canonical == &**N).map(Def::to_info)).collect()
}

pub trait PropSource: Send + Sync {
	fn read(&self, path: &Path, Names: &[Arc<str>]) -> Result<Vec<PropCell>, ReadFail>;
}

pub struct SystemSource;

impl SystemSource {
	pub fn new(_limit: Duration) -> Self {
		Self
	}
	pub fn with_flags(_limit: Duration, _flags: i32) -> Self {
		Self
	}
}

impl PropSource for SystemSource {
	fn read(&self, path: &Path, Names: &[Arc<str>]) -> Result<Vec<PropCell>, ReadFail> {

		if Names.is_empty() {
			return Ok(Vec::new());
		}
		let Ok(Lmd) = std::fs::symlink_metadata(path) else {
			return Err(ReadFail::Unavailable);
		};
		let mut Cells = vec![PropCell::empty(); Names.len()];

		let WantAny = |Set: &[&str]| Names.iter().any(|N| Set.contains(&&**N));
		let WantLink = WantAny(&[LINK_TARGET]);
		let WantComment = WantAny(&[COMMENT]);
		let WantPosix = WantAny(&["System.FileOwner", "System.Security.Permissions"]);
		let WantMedia = WantAny(&[DURATION, FRAME_WIDTH, FRAME_HEIGHT, FRAME_RATE, TOTAL_BITRATE, "System.Audio.EncodingBitrate", "System.Audio.SampleRate", "System.Audio.ChannelCount"]);
		let WantPic = WantAny(&["System.Image.Dimensions", "System.Image.HorizontalSize", "System.Image.VerticalSize", "System.Image.BitDepth", "System.Photo.DateTaken", "System.Photo.CameraModel", "System.Photo.CameraManufacturer"]);

		if WantLink && Lmd.file_type().is_symlink()
			&& let Ok(Target) = std::fs::read_link(path)
		{
			let Text = Target.to_string_lossy();
			set_cell(Names, &mut Cells, LINK_TARGET, text_cell(&Text));
		}
		if WantComment
			&& let Some(Comment) = read_xdg_comment(path)
		{
			set_cell(Names, &mut Cells, COMMENT, text_cell(&Comment));
		}
		if WantPosix {
			if let Some(Owner) = owner_name(Lmd.uid()) {
				set_cell(Names, &mut Cells, "System.FileOwner", text_cell(&Owner));
			}
			let Perms = format_mode(Lmd.mode());
			set_cell(Names, &mut Cells, "System.Security.Permissions", text_cell(&Perms));
		}

		let IsFile = Lmd.is_file() || (Lmd.file_type().is_symlink() && std::fs::metadata(path).is_ok_and(|M| M.is_file()));
		if !IsFile {
			return Ok(Cells);
		}

		if WantMedia {
			fill_media_cells(path, Names, &mut Cells);
		}
		if WantPic && has_picture_ext(path)
			&& let Some(Pic) = crate::platform::props::picture_info(path)
		{
			let Dims = format!("{} × {}", Pic.width, Pic.height);
			set_cell(Names, &mut Cells, "System.Image.Dimensions", text_cell(&Dims));
			set_cell(Names, &mut Cells, "System.Image.HorizontalSize", int_cell(Pic.width.to_string(), u64::from(Pic.width)));
			set_cell(Names, &mut Cells, "System.Image.VerticalSize", int_cell(Pic.height.to_string(), u64::from(Pic.height)));
			set_cell(Names, &mut Cells, "System.Image.BitDepth", int_cell(Pic.bit_depth.to_string(), u64::from(Pic.bit_depth)));
			if let (Some(Text), Some(Ms)) = (Pic.taken_text, Pic.taken_ms) {
				set_cell(Names, &mut Cells, "System.Photo.DateTaken", PropCell::new(&Text, PropValue::Int(Ms)));
			}
			if let Some(Model) = Pic.model {
				set_cell(Names, &mut Cells, "System.Photo.CameraModel", text_cell(&Model));
			}
			if let Some(Make) = Pic.make {
				set_cell(Names, &mut Cells, "System.Photo.CameraManufacturer", text_cell(&Make));
			}
		}

		Ok(Cells)

	}
}

fn set_cell(Names: &[Arc<str>], Cells: &mut [PropCell], Want: &str, Value: PropCell) {
	for (N, C) in Names.iter().zip(Cells.iter_mut()) {
		if &**N == Want && C.value.is_empty() && C.text.is_empty() {
			*C = Value.clone();
		}
	}
}

fn text_cell(Text: &str) -> PropCell {
	PropCell::new(Text, PropValue::text(Text))
}

fn int_cell(Text: String, Value: u64) -> PropCell {
	PropCell::new(&Text, PropValue::Int(Value.min(i64::MAX as u64) as i64))
}

fn has_video_probe_ext(path: &Path) -> bool {

	const EXTS: &[&str] = &["mp4", "m4v", "mov", "m4a", "3gp", "3g2", "mkv", "webm", "mka"];
	path.extension().and_then(|E| E.to_str()).is_some_and(|Ext| EXTS.iter().any(|E| Ext.eq_ignore_ascii_case(E)))

}

fn has_audio_ext(path: &Path) -> bool {

	const EXTS: &[&str] = &["mp3", "mp2", "flac", "wav"];
	path.extension().and_then(|E| E.to_str()).is_some_and(|Ext| EXTS.iter().any(|E| Ext.eq_ignore_ascii_case(E)))

}

fn has_picture_ext(path: &Path) -> bool {

	const EXTS: &[&str] = &["png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "bmp", "ico", "tif", "tiff", "qoi"];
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

fn fill_video_cells(Names: &[Arc<str>], Cells: &mut [PropCell], Probe: &MediaProbe, FileSize: u64) {

	if let Some(t) = Probe.duration_100ns {
		set_cell(Names, Cells, DURATION, int_cell(duration_text(t), t));
	}
	if let Some(W) = Probe.width {
		set_cell(Names, Cells, FRAME_WIDTH, int_cell(W.to_string(), u64::from(W)));
	}
	if let Some(H) = Probe.height {
		set_cell(Names, Cells, FRAME_HEIGHT, int_cell(H.to_string(), u64::from(H)));
	}
	if let Some(F) = Probe.frame_rate_milli {
		set_cell(Names, Cells, FRAME_RATE, int_cell(frame_rate_text(F), u64::from(F)));
	}
	if let Some(Ticks) = Probe.duration_100ns
		&& let Some(Bps) = total_bitrate_bps(FileSize, Ticks)
	{
		let Label = format!("{} kbps", Bps.saturating_add(500) / 1000);
		set_cell(Names, Cells, TOTAL_BITRATE, int_cell(Label, Bps));
	}

}

fn fill_media_cells(path: &Path, Names: &[Arc<str>], Cells: &mut [PropCell]) {
	if has_video_probe_ext(path) {
		let Size = std::fs::metadata(path).map(|M| M.len()).unwrap_or(0);
		let Probe = fw_core::media_duration::probe(path);
		fill_video_cells(Names, Cells, &Probe, Size);
	} else if has_audio_ext(path)
		&& let Some((A, FileSize)) = crate::platform::props::audio_info(path)
	{
		if let Some(Secs) = A.secs.filter(|S| S.is_finite() && *S > 0.0) {
			let Ticks = (Secs * 10_000_000.0).round() as u64;
			set_cell(Names, Cells, DURATION, int_cell(duration_text(Ticks), Ticks));
			if let Some(Bps) = total_bitrate_bps(FileSize, Ticks) {
				let Label = format!("{} kbps", Bps.saturating_add(500) / 1000);
				set_cell(Names, Cells, "System.Audio.EncodingBitrate", int_cell(Label.clone(), Bps));
				set_cell(Names, Cells, TOTAL_BITRATE, int_cell(Label, Bps));
			}
		}
		let Khz = format!("{} kHz", A.rate as f64 / 1000.0);
		set_cell(Names, Cells, "System.Audio.SampleRate", int_cell(Khz, u64::from(A.rate)));
		set_cell(Names, Cells, "System.Audio.ChannelCount", int_cell(A.channels.to_string(), u64::from(A.channels)));
	}
}

fn read_xdg_comment(path: &Path) -> Option<String> {

	let CPath = CString::new(path.as_os_str().as_bytes()).ok()?;
	let Attr = c"user.xdg.comment";
	let mut Buf = [0u8; 4096];
	let N = unsafe { libc::lgetxattr(CPath.as_ptr(), Attr.as_ptr(), Buf.as_mut_ptr().cast(), Buf.len()) };
	if N <= 0 {
		return None;
	}
	let S = String::from_utf8_lossy(&Buf[..N as usize]).trim().to_string();
	(!S.is_empty()).then_some(S)

}

fn owner_name(Uid: u32) -> Option<String> {

	let mut Pwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
	let mut Buf = vec![0u8; 1024];
	let mut Result: *mut libc::passwd = std::ptr::null_mut();
	let Rc = unsafe { libc::getpwuid_r(Uid, Pwd.as_mut_ptr(), Buf.as_mut_ptr().cast(), Buf.len(), &mut Result) };
	if Rc == 0 && !Result.is_null() {
		let Name = unsafe { std::ffi::CStr::from_ptr((*Result).pw_name) }.to_string_lossy();
		if !Name.is_empty() {
			return Some(Name.into_owned());
		}
	}
	Some(Uid.to_string())

}

fn format_mode(Mode: u32) -> String {

	let mut S = String::with_capacity(9);
	for Shift in [6, 3, 0] {
		let Bits = (Mode >> Shift) & 7;
		S.push(if Bits & 4 != 0 { 'r' } else { '-' });
		S.push(if Bits & 2 != 0 { 'w' } else { '-' });
		S.push(if Bits & 1 != 0 { 'x' } else { '-' });
	}
	S

}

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

impl ReadQueue {
	pub fn new(Src: Arc<dyn PropSource>, Sink: impl Fn(Done) + Send + Sync + 'static) -> Self {

		let Shared = Arc::new(QueueShared {
			state: Mutex::new(QueueState {
				jobs: VecDeque::new(),
				names: Arc::from(Vec::new()),
				quit: false,
				paused_until: None,
				running: false,
				current: None,
			}),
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
		let TimedOut = Result == Err(ReadFail::Timeout);
		{
			let mut St = Shared.state.lock();
			St.current = None;
			if TimedOut {
				Strikes += 1;
				if Strikes >= STRIKES {
					St.jobs.clear();
					St.paused_until = Some(Instant::now() + STALL_PAUSE);
					Strikes = 0;
				}
			} else {
				Strikes = 0;
			}
		}
		Sink(Done { job: Job, names: Names, result: Result });
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn scratch(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-linux-propcols-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn schema_lists_and_describes_common_properties() {

		let All = list_properties(Listing::Viewable);
		assert!(All.iter().any(|p| p.canonical == DURATION));
		assert!(All.iter().any(|p| p.canonical == "System.Image.Dimensions"));
		assert!(All.iter().any(|p| p.canonical == LINK_TARGET));
		let Asked: Vec<Arc<str>> = vec![Arc::from(DURATION), Arc::from("System.DoesNotExist")];
		let Desc = describe(&Asked);
		assert_eq!(Desc[0].as_ref().map(|p| p.canonical.as_str()), Some(DURATION));
		assert!(Desc[1].is_none());

	}

	#[test]
	fn reads_image_wav_symlink_and_permissions() {

		let Dir = scratch("read");
		let ImgPath = Dir.join("sample.png");
		image::RgbaImage::from_pixel(32, 18, image::Rgba([10, 20, 30, 255])).save(&ImgPath).unwrap();

		let Src = SystemSource::new(Duration::from_secs(2));
		let Names: Vec<Arc<str>> = ["System.Image.Dimensions", "System.Image.HorizontalSize", "System.Image.VerticalSize", "System.Image.BitDepth", "System.Security.Permissions", "System.FileOwner"]
			.into_iter()
			.map(Arc::from)
			.collect();
		let Cells = Src.read(&ImgPath, &Names).unwrap();
		assert_eq!(&*Cells[0].text, "32 × 18");
		assert_eq!(Cells[1].value, PropValue::Int(32));
		assert_eq!(Cells[2].value, PropValue::Int(18));
		assert_eq!(Cells[3].value, PropValue::Int(32));
		assert_eq!(Cells[4].text.len(), 9);
		assert!(!Cells[5].text.is_empty());

		let WavPath = Dir.join("tone.wav");
		let mut Wav = Vec::new();
		Wav.extend_from_slice(b"RIFF");
		Wav.extend_from_slice(&(36u32 + 176_400).to_le_bytes());
		Wav.extend_from_slice(b"WAVEfmt ");
		Wav.extend_from_slice(&16u32.to_le_bytes());
		Wav.extend_from_slice(&1u16.to_le_bytes());
		Wav.extend_from_slice(&2u16.to_le_bytes());
		Wav.extend_from_slice(&44_100u32.to_le_bytes());
		Wav.extend_from_slice(&176_400u32.to_le_bytes());
		Wav.extend_from_slice(&4u16.to_le_bytes());
		Wav.extend_from_slice(&16u16.to_le_bytes());
		Wav.extend_from_slice(b"data");
		Wav.extend_from_slice(&176_400u32.to_le_bytes());
		Wav.resize(44 + 176_400, 0);
		std::fs::write(&WavPath, &Wav).unwrap();

		let AudioNames: Vec<Arc<str>> = [DURATION, "System.Audio.SampleRate", "System.Audio.ChannelCount"].into_iter().map(Arc::from).collect();
		let Acells = Src.read(&WavPath, &AudioNames).unwrap();
		assert_eq!(&*Acells[0].text, "00:00:01");
		assert_eq!(Acells[0].value, PropValue::Int(10_000_000));
		assert_eq!(&*Acells[1].text, "44.1 kHz");
		assert_eq!(Acells[2].value, PropValue::Int(2));

		let Link = Dir.join("ptr");
		std::os::unix::fs::symlink(&ImgPath, &Link).unwrap();
		let Lcells = Src.read(&Link, &[Arc::from(LINK_TARGET)]).unwrap();
		assert_eq!(&*Lcells[0].text, ImgPath.to_string_lossy().as_ref());

		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn read_queue_delivers_results_off_calling_thread() {

		let (Tx, Rx) = std::sync::mpsc::channel();
		let Src = Arc::new(FakeSource::new(|_, Names| {
			Ok(vec![text_cell("ok"); Names.len()])
		}));
		let Q = ReadQueue::new(Src.clone(), move |Done| {
			let _ = Tx.send(Done);
		});
		let Names: Arc<[Arc<str>]> = Arc::from(vec![Arc::from(DURATION)]);
		Q.replace(Names, vec![QueueJob { path: PathBuf::from("/tmp/a"), size: 1, modified_ms: 2 }]);
		let Done = Rx.recv_timeout(Duration::from_secs(2)).unwrap();
		assert_eq!(Done.job.path, PathBuf::from("/tmp/a"));
		assert_eq!(Done.result.unwrap()[0].text.as_ref(), "ok");
		assert_eq!(Src.calls.load(Ordering::SeqCst), 1);

	}

	#[test]
	fn video_probe_leaves_audio_bitrate_empty() {

		let Names: Vec<Arc<str>> = [DURATION, FRAME_WIDTH, FRAME_HEIGHT, FRAME_RATE, TOTAL_BITRATE, "System.Audio.EncodingBitrate"]
			.into_iter()
			.map(Arc::from)
			.collect();
		let mut Cells = vec![PropCell::empty(); Names.len()];
		let Probe = MediaProbe {
			duration_100ns: Some(20_000_000),
			width: Some(1920),
			height: Some(1080),
			frame_rate_milli: Some(29_970),
		};
		fill_video_cells(&Names, &mut Cells, &Probe, 2_500_000);
		assert_eq!(&*Cells[0].text, "00:00:02");
		assert_eq!(Cells[1].value, PropValue::Int(1920));
		assert_eq!(Cells[2].value, PropValue::Int(1080));
		assert_eq!(&*Cells[3].text, "29.97");
		assert_eq!(&*Cells[4].text, "10000 kbps");
		assert!(Cells[5].text.is_empty() && Cells[5].value.is_empty(), "video must not fill System.Audio.EncodingBitrate with total bitrate");

	}
}
