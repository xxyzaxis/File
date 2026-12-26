use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize};

use parking_lot::Mutex;
use fw_core::propcols::{PropCache, PropCell, PropValue};
use fw_win::propcols as wp;

use super::*;

const DURATION_PROP: &str = "System.Media.Duration";
const READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

const MAX_SHELL_FALLBACK: usize = 500;
const MAX_FAST_WORKERS: usize = 8;

static SPINNING_DRIVES: OnceLock<Mutex<HashMap<u8, bool>>> = OnceLock::new();

fn is_spinning_drive(path: &Path) -> bool {

	let Some(S) = path.to_str() else { return false };
	let B = S.as_bytes();
	if B.len() < 2 || B[1] != b':' || !B[0].is_ascii_alphabetic() {
		return false;
	}
	let Letter = B[0].to_ascii_uppercase();
	let Map = SPINNING_DRIVES.get_or_init(Default::default);
	if let Some(&Spinning) = Map.lock().get(&Letter) {
		return Spinning;
	}
	let Spinning = fw_win::drives::seek_penalty(path) == Some(true);
	Map.lock().insert(Letter, Spinning);
	Spinning

}

fn fast_worker_count(EligibleLen: usize, Spinning: bool, AvailableCores: usize) -> usize {
	if EligibleLen <= 2 || Spinning {
		1
	} else {
		EligibleLen.min(MAX_FAST_WORKERS).min(AvailableCores).max(1)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionDuration {
	pub total_100ns: u64,
	pub counted: usize,
	pub total_media: usize,
	pub loading: bool,
}

pub(super) fn is_media_ext(Ext: &str) -> bool {

	const EXTS: &[&str] = &[
		"mp4", "m4v", "mkv", "mov", "avi", "wmv", "webm", "mts", "m2ts", "ts", "mpg", "mpeg", "3gp", "3g2", "flv", "asf", "vob", "ogv", "mxf",
		"mp3", "flac", "m4a", "aac", "ogg", "oga", "opus", "wav", "wma", "aiff", "aif", "ape", "alac", "mka", "wv",
	];
	EXTS.iter().any(|E| Ext.eq_ignore_ascii_case(E))

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SelectionKey {
	generation: u64,
	entries_gen: u64,
	count: usize,
	xor_hash: u64,
	sum_hash: u64,
	marquee: bool,
}

fn mix64(mut X: u64) -> u64 {

	X = X.wrapping_add(0x9e37_79b9_7f4a_7c15);
	X = (X ^ (X >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
	X = (X ^ (X >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
	X ^ (X >> 31)

}

fn selection_key(Generation: u64, EntriesGen: u64, Selected: &HashSet<u32>, Marquee: bool) -> SelectionKey {

	let mut XorHash = 0u64;
	let mut SumHash = 0u64;
	for &I in Selected {
		let H = mix64(u64::from(I));
		XorHash ^= H;
		SumHash = SumHash.wrapping_add(H);
	}
	SelectionKey { generation: Generation, entries_gen: EntriesGen, count: Selected.len(), xor_hash: XorHash, sum_hash: SumHash, marquee: Marquee }

}

#[derive(Default)]
pub(super) struct SelDurationState {
	fast_key: Option<(u64, u64, u64, bool)>,
	key: Option<SelectionKey>,
	result: Option<SelectionDuration>,
	job_gen: u64,
	cancel: Option<Arc<AtomicBool>>,
	_task: Option<Task<()>>,
}

impl Drop for SelDurationState {
	fn drop(&mut self) {
		if let Some(c) = self.cancel.take() {
			c.store(true, Ordering::Relaxed);
		}
	}
}

struct MediaCandidate {
	path: PathBuf,
	size: u64,
	modified_ms: i64,
}

fn ticks_of(Cell: &PropCell) -> Option<u64> {
	match &Cell.value {
		PropValue::Int(V) if *V > 0 => Some(*V as u64),
		_ => None,
	}
}

fn hms_text(Ticks: u64) -> Arc<str> {

	let Secs = fw_core::format::duration_secs_from_100ns(Ticks).unwrap_or(0);
	Arc::from(format!("{:02}:{:02}:{:02}", Secs / 3600, Secs / 60 % 60, Secs % 60))

}

fn has_fast_header_ext(path: &Path) -> bool {

	const FAST_EXTS: &[&str] = &["mp4", "m4v", "mov", "m4a", "3gp", "3g2", "mkv", "webm", "mka"];
	path.extension().and_then(|E| E.to_str()).is_some_and(|Ext| FAST_EXTS.iter().any(|E| Ext.eq_ignore_ascii_case(E)))

}

fn read_fast_local_100ns(path: &Path) -> Option<u64> {

	if !has_fast_header_ext(path) {
		return None;
	}
	#[cfg(windows)]
	{
		use std::os::windows::fs::MetadataExt;
		let Md = std::fs::symlink_metadata(path).ok()?;
		wp::precheck(Md.file_attributes()).ok()?;
	}
	fw_core::media_duration::duration_100ns(path)

}

#[allow(clippy::too_many_arguments)]
fn run_fast_phase(
	Todo: &[MediaCandidate],
	Eligible: &[usize],
	BaseTotal: u64,
	BaseCounted: usize,
	Spinning: bool,
	FastRead: &(dyn Fn(&Path) -> Option<u64> + Sync),
	Cancel: &AtomicBool,
	OnProgress: &(dyn Fn(u64, usize) + Sync),
) -> Vec<u64> {

	if Eligible.is_empty() || Cancel.load(Ordering::Relaxed) {
		return Vec::new();
	}

	let Cores = std::thread::available_parallelism().map_or(4, |N| N.get());
	let NWorkers = fast_worker_count(Eligible.len(), Spinning, Cores);
	let Start = Instant::now();
	let LiveTotal = AtomicU64::new(BaseTotal);
	let LiveCounted = AtomicUsize::new(BaseCounted);
	let LastPingMs = AtomicU64::new(0);

	let RecordHit = |Ticks: u64| {
		let CurTotal = LiveTotal.fetch_add(Ticks, Ordering::Relaxed).saturating_add(Ticks);
		let CurCounted = LiveCounted.fetch_add(1, Ordering::Relaxed) + 1;
		let Elapsed = Start.elapsed().as_millis() as u64;
		let Prev = LastPingMs.load(Ordering::Relaxed);
		let FirstLarge = Eligible.len() >= 10 && Prev == 0 && CurCounted == BaseCounted + 1;
		if FirstLarge || Elapsed.saturating_sub(Prev) >= 120u64 {
			let Mark = Elapsed.max(1);
			if LastPingMs.compare_exchange(Prev, Mark, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
				OnProgress(CurTotal, CurCounted);
			}
		}
	};

	if NWorkers <= 1 {
		let mut Out = vec![0u64; Eligible.len()];
		for (Slot, &Idx) in Out.iter_mut().zip(Eligible) {
			if Cancel.load(Ordering::Relaxed) {
				break;
			}
			if let Some(Ticks) = FastRead(&Todo[Idx].path)
				&& Ticks > 0
			{
				*Slot = Ticks;
				RecordHit(Ticks);
			}
		}
		return Out;
	}

	let Next = AtomicUsize::new(0);
	let NextRef = &Next;
	let RecordHitRef = &RecordHit;
	let mut Buckets: Vec<Vec<(usize, u64)>> = (0..NWorkers).map(|_| Vec::with_capacity(Eligible.len() / NWorkers + 1)).collect();
	let BucketSlots = Buckets.as_mut_slice();
	std::thread::scope(|S| {
		for Bucket in BucketSlots {
			S.spawn(move || {
				while !Cancel.load(Ordering::Relaxed) {
					let K = NextRef.fetch_add(1, Ordering::Relaxed);
					let Some(&Idx) = Eligible.get(K) else { break };
					if let Some(Ticks) = FastRead(&Todo[Idx].path)
						&& Ticks > 0
					{
						Bucket.push((K, Ticks));
						RecordHitRef(Ticks);
					}
				}
			});
		}
	});

	let mut Out = vec![0u64; Eligible.len()];
	for Bucket in Buckets {
		for (K, Ticks) in Bucket {
			Out[K] = Ticks;
		}
	}
	Out

}

#[allow(clippy::too_many_arguments)]
fn gather_durations(
	Todo: &[MediaCandidate],
	BaseTotal: u64,
	BaseCounted: usize,
	CheckNetwork: bool,
	Spinning: bool,
	FastRead: &(dyn Fn(&Path) -> Option<u64> + Sync),
	Src: &dyn wp::PropSource,
	Cache: &Mutex<PropCache>,
	Cancel: &AtomicBool,
	OnTimeout: &dyn Fn(PathBuf, u64, i64),
	OnProgress: &(dyn Fn(u64, usize) + Sync),
) -> (u64, usize, wp::BatchEnd) {

	let mut Eligible: Vec<usize> = Vec::with_capacity(Todo.len());
	if CheckNetwork {
		let mut NetCache: HashMap<PathBuf, bool> = HashMap::new();
		for (Idx, c) in Todo.iter().enumerate() {
			if Cancel.load(Ordering::Relaxed) {
				return (BaseTotal, BaseCounted, wp::BatchEnd::Cancelled);
			}
			let Parent = c.path.parent().filter(|P| !P.as_os_str().is_empty()).unwrap_or(c.path.as_path());
			let IsNet = if let Some(&Net) = NetCache.get(Parent) {
				Net
			} else {
				let Net = fw_win::localized::is_network(Parent);
				NetCache.insert(Parent.to_path_buf(), Net);
				Net
			};
			if !IsNet {
				Eligible.push(Idx);
			}
		}
	} else {
		Eligible.extend(0..Todo.len());
	}

	let mut Total100ns = BaseTotal;
	let mut Counted = BaseCounted;
	let PropName: Arc<str> = Arc::from(DURATION_PROP);

	let Phase1 = run_fast_phase(Todo, &Eligible, BaseTotal, BaseCounted, Spinning, FastRead, Cancel, OnProgress);
	let mut Phase1Hits: Vec<(usize, u64)> = Vec::new();
	let mut Fallback: Vec<usize> = Vec::new();
	for (Idx, Ticks) in Eligible.into_iter().zip(Phase1) {
		if Ticks > 0 {
			Total100ns = Total100ns.saturating_add(Ticks);
			Counted += 1;
			Phase1Hits.push((Idx, Ticks));
		} else {
			Fallback.push(Idx);
		}
	}
	if !Phase1Hits.is_empty() {
		let mut Guard = Cache.lock();
		for (Idx, Ticks) in Phase1Hits {
			let c = &Todo[Idx];
			let Cell = PropCell {
				text: hms_text(Ticks),
				value: PropValue::Int(Ticks.min(i64::MAX as u64) as i64),
			};
			Guard.put(c.path.clone(), c.size, c.modified_ms, vec![(PropName.clone(), Cell)]);
		}
	}

	if Cancel.load(Ordering::Relaxed) {
		return (Total100ns, Counted, wp::BatchEnd::Cancelled);
	}

	if Fallback.is_empty() || Fallback.len() > MAX_SHELL_FALLBACK {
		return (Total100ns, Counted, wp::BatchEnd::Finished);
	}

	if Total100ns > 0 {
		OnProgress(Total100ns, Counted);
	}

	let FallbackJobs: Vec<(usize, PathBuf)> = Fallback.into_iter().map(|Idx| (Idx, Todo[Idx].path.clone())).collect();
	let Names = [PropName.clone()];
	let mut LastPing = Instant::now();

	let End = wp::read_batch(Src, FallbackJobs, &Names, Cancel, |Idx, Res| {
		let c = &Todo[Idx];
		match Res {
			Ok(Cells) => {
				let Cell = Cells.into_iter().next().unwrap_or_else(PropCell::empty);
				if let Some(Ticks) = ticks_of(&Cell) {
					Total100ns = Total100ns.saturating_add(Ticks);
					Counted += 1;
				}
				Cache.lock().put(c.path.clone(), c.size, c.modified_ms, vec![(PropName.clone(), Cell)]);
			}
			Err(wp::ReadFail::Timeout) => {
				OnTimeout(c.path.clone(), c.size, c.modified_ms);
			}
			Err(_) => {
				Cache.lock().put(c.path.clone(), c.size, c.modified_ms, vec![(PropName.clone(), PropCell::empty())]);
			}
		}
		if Total100ns > 0 && LastPing.elapsed() >= std::time::Duration::from_millis(200u64) {
			LastPing = Instant::now();
			OnProgress(Total100ns, Counted);
		}
	});

	(Total100ns, Counted, End)

}

impl FolderView {
	pub(super) fn sel_duration_reset(&mut self) {

		if let Some(c) = self.sel_dur.cancel.take() {
			c.store(true, Ordering::Relaxed);
		}
		self.sel_dur._task = None;
		self.sel_dur.fast_key = None;
		self.sel_dur.key = None;
		self.sel_dur.result = None;
		self.sel_dur.job_gen = self.sel_dur.job_gen.wrapping_add(1);

	}

	pub(crate) fn selection_duration(&self) -> Option<SelectionDuration> {
		self.sel_dur.result.filter(|D| D.total_100ns > 0)
	}

	pub(crate) fn sync_selection_duration(&mut self, Enabled: bool, Cx: &mut Context<Self>) {

		if !Enabled || self.loading || self.selected.is_empty() {
			if self.sel_dur.fast_key.is_some()
				|| self.sel_dur.key.is_some()
				|| self.sel_dur.result.is_some()
				|| self.sel_dur.cancel.is_some()
				|| self.sel_dur._task.is_some()
			{
				self.sel_duration_reset();
			}
			return;
		}

		let Fast = (self.generation, self.entries_gen, self.selection_gen, self.marquee.is_some());
		if self.sel_dur.fast_key == Some(Fast) {
			return;
		}

		let Key = selection_key(self.generation, self.entries_gen, &self.selected, self.marquee.is_some());
		if self.sel_dur.key == Some(Key) {
			self.sel_dur.fast_key = Some(Fast);
			return;
		}

		let CheckNetwork = match self.location() {
			Location::Path(_) => self.props_local().then_some(false),
			Location::Search { root: Root, .. } if !Root.as_os_str().is_empty() => Some(true),
			Location::Tag(_) | Location::Library { .. } => Some(true),
			_ => None,
		};
		let Some(CheckNetwork) = CheckNetwork else {
			self.sel_duration_reset();
			self.sel_dur.fast_key = Some(Fast);
			self.sel_dur.key = Some(Key);
			return;
		};

		let mut Candidates: Vec<MediaCandidate> = Vec::new();
		for &Ei in &self.selected {
			let Some(E) = self.entries.get(Ei as usize) else { continue };
			if E.is_dir() || E.is_cloud_placeholder() || !is_media_ext(&E.ext) {
				continue;
			}
			let Some(path) = self.path_of(Ei) else { continue };
			if CheckNetwork && (crate::archive_view::is_browsable_path_by_name(&path) || fw_win::ftp::is_remote(&path)) {
				continue;
			}
			Candidates.push(MediaCandidate { path, size: E.size, modified_ms: E.modified_ms });
		}

		if Candidates.is_empty() {
			self.sel_duration_reset();
			self.sel_dur.fast_key = Some(Fast);
			self.sel_dur.key = Some(Key);
			return;
		}

		let TotalMedia = Candidates.len();
		let mut CachedTotal = 0u64;
		let mut CachedCounted = 0usize;
		let mut Uncached: Vec<usize> = Vec::new();
		for (Ci, Chunk) in Candidates.chunks(2048).enumerate() {
			let Guard = prop_cols::shared_cache().lock();
			for (K, c) in Chunk.iter().enumerate() {
				match Guard.get(&c.path, c.size, c.modified_ms, DURATION_PROP) {
					Some(Cell) => {
						if let Some(T) = ticks_of(Cell) {
							CachedTotal = CachedTotal.saturating_add(T);
							CachedCounted += 1;
						}
					}
					None => Uncached.push(Ci * 2048 + K),
				}
			}
		}

		let mut Todo: Vec<MediaCandidate> = Vec::new();
		if !Uncached.is_empty() {
			let Now = Instant::now();
			let mut Slots: Vec<Option<MediaCandidate>> = Candidates.into_iter().map(Some).collect();
			Todo.reserve(Uncached.len().min(2000usize + 1));
			for Idx in Uncached {
				if let Some(c) = Slots[Idx].take()
					&& !prop_cols::backoff_is_waiting(&c.path, c.size, c.modified_ms, Now)
				{
					Todo.push(c);
					if Todo.len() > 2000usize {
						break;
					}
				}
			}
		}

		if let Some(c) = self.sel_dur.cancel.take() {
			c.store(true, Ordering::Relaxed);
		}
		self.sel_dur._task = None;
		self.sel_dur.job_gen = self.sel_dur.job_gen.wrapping_add(1);
		let MyGen = self.sel_dur.job_gen;
		self.sel_dur.fast_key = Some(Fast);
		self.sel_dur.key = Some(Key);

		if Todo.is_empty() || self.marquee.is_some() || Todo.len() > 2000usize {
			self.sel_dur.result = (CachedTotal > 0).then_some(SelectionDuration {
				total_100ns: CachedTotal,
				counted: CachedCounted,
				total_media: TotalMedia,
				loading: false,
			});
			return;
		}

		self.sel_dur.result = (CachedTotal > 0).then_some(SelectionDuration {
			total_100ns: CachedTotal,
			counted: CachedCounted,
			total_media: TotalMedia,
			loading: true,
		});

		let Cancel = Arc::new(AtomicBool::new(false));
		self.sel_dur.cancel = Some(Cancel.clone());
		self.sel_dur._task = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(30u64)).await;
			if Cancel.load(Ordering::Relaxed) {
				return;
			}
			let (Tx, mut Rx) = mpsc::unbounded::<(u64, usize, bool)>();
			let WorkerCancel = Cancel.clone();
			let Worker = Cx.background_executor().spawn(async move {
				let Src = wp::SystemSource::new(READ_LIMIT);
				let Spinning = Todo.first().is_some_and(|c| is_spinning_drive(&c.path));
				let OnTimeout = |path: PathBuf, Size: u64, ModifiedMs: i64| {
					prop_cols::backoff_note(path, Size, ModifiedMs, Instant::now());
				};
				let OnProgress = |Total: u64, Counted: usize| {
					let _ = Tx.unbounded_send((Total, Counted, true));
				};
				let (Total, Counted, End) = gather_durations(
					&Todo,
					CachedTotal,
					CachedCounted,
					CheckNetwork,
					Spinning,
					&read_fast_local_100ns,
					&Src,
					prop_cols::shared_cache(),
					&WorkerCancel,
					&OnTimeout,
					&OnProgress,
				);
				prop_cols::bump_cache_version();
				if End != wp::BatchEnd::Cancelled {
					let _ = Tx.unbounded_send((Total, Counted, false));
				}
			});

			while let Some(mut Latest) = Rx.next().await {
				while let Ok(Next) = Rx.try_recv() {
					Latest = Next;
				}
				let (Total, Counted, Loading) = Latest;
				if This
					.update(Cx, |V, Cx| {
						if V.sel_dur.job_gen != MyGen {
							return;
						}
						V.sel_dur.result = (Total > 0).then_some(SelectionDuration {
							total_100ns: Total,
							counted: Counted,
							total_media: TotalMedia,
							loading: Loading,
						});
						if !Loading {
							V.sel_dur.cancel = None;
						}
						Cx.notify();
					})
					.is_err()
				{
					Cancel.store(true, Ordering::Relaxed);
					break;
				}
			}
			drop(Worker);
		}));

	}
}

#[cfg(test)]
mod tests {
	use std::collections::HashSet;

	use super::{MAX_FAST_WORKERS, fast_worker_count, is_media_ext, selection_key};
	#[cfg(windows)]
	use {
		std::path::{Path, PathBuf},
		std::sync::Arc,
		std::sync::atomic::{AtomicBool, Ordering},
		parking_lot::Mutex,
		fw_core::propcols::{PropCache, PropCell, PropValue},
		fw_win::propcols::{BatchEnd, FakeSource, ReadFail},
		super::{DURATION_PROP, MAX_SHELL_FALLBACK, MediaCandidate, gather_durations, hms_text, read_fast_local_100ns, ticks_of},
	};

	#[cfg(windows)]
	fn candidates(Base: &Path, Count: usize) -> Vec<MediaCandidate> {
		(0..Count)
			.map(|I| MediaCandidate { path: Base.join(format!("clip{I}.mp4")), size: 1024 + I as u64, modified_ms: 5_000 + I as i64 })
			.collect()
	}

	#[cfg(windows)]
	fn clip_index(path: &Path) -> usize {
		path.file_stem().unwrap().to_string_lossy().strip_prefix("clip").unwrap().parse().unwrap()
	}

	#[cfg(windows)]
	fn make_mp4(Ms: u32) -> Vec<u8> {

		let mut Ftyp = Vec::with_capacity(16);
		Ftyp.extend_from_slice(&16u32.to_be_bytes());
		Ftyp.extend_from_slice(b"ftypisom\0\0\0\0");

		let mut Mvhd = vec![0u8; 28];
		Mvhd[0..4].copy_from_slice(&28u32.to_be_bytes());
		Mvhd[4..8].copy_from_slice(b"mvhd");
		Mvhd[20..24].copy_from_slice(&1_000u32.to_be_bytes());
		Mvhd[24..28].copy_from_slice(&Ms.to_be_bytes());

		let mut Out = Ftyp;
		Out.extend_from_slice(&((8 + Mvhd.len()) as u32).to_be_bytes());
		Out.extend_from_slice(b"moov");
		Out.extend_from_slice(&Mvhd);
		Out

	}

	#[cfg(windows)]
	struct TempCleanup(Vec<PathBuf>);

	#[cfg(windows)]
	impl Drop for TempCleanup {
		fn drop(&mut self) {
			for P in &self.0 {
				let _ = std::fs::remove_file(P);
			}
		}
	}

	#[test]
	fn is_media_ext_matches_video_and_audio_and_skips_projects_and_docs() {

		for Ext in [
			"mp4", "MP4", "m4v", "mkv", "MkV", "mov", "avi", "wmv", "webm", "mts", "m2ts", "m2TS", "ts", "mpg", "mpeg", "3gp", "3g2", "flv", "asf", "vob",
			"ogv", "mxf", "mp3", "MP3", "flac", "FLAC", "m4a", "aac", "ogg", "oga", "opus", "wav", "wma", "aiff", "aif", "ape", "alac", "mka", "wv",
		] {
			assert!(is_media_ext(Ext), "expected {Ext:?} to be recognized as media");
		}
		for Ext in ["", "prproj", "aep", "drp", "mid", "midi", "jpg", "jpeg", "png", "gif", "pdf", "docx", "txt", "zip", "rs", "exe"] {
			assert!(!is_media_ext(Ext), "expected {Ext:?} to be excluded");
		}

	}

	#[test]
	fn selection_key_is_order_independent_and_tracks_marquee() {

		let mut A = HashSet::new();
		for I in [3u32, 17, 42, 999, 0, 12345] {
			A.insert(I);
		}
		let mut B = HashSet::new();
		for I in [12345u32, 0, 999, 42, 17, 3] {
			B.insert(I);
		}
		assert_eq!(selection_key(1, 2, &A, false), selection_key(1, 2, &B, false));
		assert_ne!(selection_key(1, 2, &A, false), selection_key(1, 2, &A, true));
		assert_ne!(selection_key(1, 2, &A, false), selection_key(2, 2, &A, false));
		assert_ne!(selection_key(1, 2, &A, false), selection_key(1, 3, &A, false));

		B.insert(77);
		assert_ne!(selection_key(1, 2, &A, false), selection_key(1, 2, &B, false));

	}

	#[cfg(windows)]
	#[test]
	fn gather_durations_sums_50_clips_without_truncation_and_warms_cache() {

		let Cache = Mutex::new(PropCache::with_cap(100));
		let Todo = candidates(Path::new("C:/fw-sel-dur-test-a"), 50);
		let Src = FakeSource::new(|_, _| Ok(vec![PropCell::new("00:00:01", PropValue::Int(16_000_000))]));
		let Cancel = AtomicBool::new(false);

		let (Total, Counted, End) = gather_durations(&Todo, 0, 0, false, false, &|_| None, &Src, &Cache, &Cancel, &|_, _, _| {}, &|_, _| {});
		assert_eq!(End, BatchEnd::Finished);
		assert_eq!(Total, 800_000_000);
		assert_eq!(Counted, 50);
		assert_eq!(Src.calls.load(Ordering::SeqCst), 50);

		let Guard = Cache.lock();
		let mut CachedTotal = 0u64;
		let mut CachedCounted = 0usize;
		for c in &Todo {
			let Cell = Guard.get(&c.path, c.size, c.modified_ms, DURATION_PROP).expect("clip should be cached");
			let Ticks = ticks_of(Cell).expect("cached duration ticks should be positive");
			CachedTotal += Ticks;
			CachedCounted += 1;
		}
		assert_eq!(CachedTotal, 800_000_000);
		assert_eq!(CachedCounted, 50);

	}

	#[cfg(windows)]
	#[test]
	fn gather_durations_handles_timeout_backoff_errors_and_cancellation() {

		let Cache = Mutex::new(PropCache::with_cap(100));
		let Todo = candidates(Path::new("C:/fw-sel-dur-test-b"), 5);
		let Src = FakeSource::new(|P, _| match clip_index(P) {
			0 => Ok(vec![PropCell::new("00:00:05", PropValue::Int(50_000_000))]),
			1 => Err(ReadFail::Timeout),
			2 => Err(ReadFail::Unavailable),
			3 => Ok(vec![PropCell::empty()]),
			4 => Ok(vec![PropCell::new("00:00:10", PropValue::Int(100_000_000))]),
			_ => unreachable!(),
		});
		let Cancel = AtomicBool::new(false);
		let Timeouts: Mutex<Vec<(PathBuf, u64, i64)>> = Mutex::new(Vec::new());
		let OnTimeout = |path: PathBuf, Size: u64, ModifiedMs: i64| {
			Timeouts.lock().push((path, Size, ModifiedMs));
		};

		let (Total, Counted, End) = gather_durations(&Todo, 0, 0, false, false, &|_| None, &Src, &Cache, &Cancel, &OnTimeout, &|_, _| {});
		assert_eq!(End, BatchEnd::Finished);
		assert_eq!(Total, 150_000_000);
		assert_eq!(Counted, 2);
		assert_eq!(Timeouts.lock().as_slice(), &[(Todo[1].path.clone(), Todo[1].size, Todo[1].modified_ms)]);

		{
			let Guard = Cache.lock();
			assert_eq!(Guard.get(&Todo[0].path, Todo[0].size, Todo[0].modified_ms, DURATION_PROP).and_then(ticks_of), Some(50_000_000));
			assert!(
				Guard.get(&Todo[1].path, Todo[1].size, Todo[1].modified_ms, DURATION_PROP).is_none(),
				"timeout must not cache an empty cell"
			);
			assert!(
				Guard
					.get(&Todo[2].path, Todo[2].size, Todo[2].modified_ms, DURATION_PROP)
					.is_some_and(|c| c.value.is_empty()),
				"unavailable should be cached as empty"
			);
			assert!(
				Guard
					.get(&Todo[3].path, Todo[3].size, Todo[3].modified_ms, DURATION_PROP)
					.is_some_and(|c| c.value.is_empty()),
				"empty duration should be cached"
			);
			assert_eq!(Guard.get(&Todo[4].path, Todo[4].size, Todo[4].modified_ms, DURATION_PROP).and_then(ticks_of), Some(100_000_000));
		}

		let Cache2 = Mutex::new(PropCache::with_cap(100));
		let Todo2 = candidates(Path::new("C:/fw-sel-dur-test-c"), 20);
		let Cancel2 = Arc::new(AtomicBool::new(false));
		let CancelFlag = Cancel2.clone();
		let Src2 = FakeSource::new(move |P, _| {
			if clip_index(P) == 3 {
				CancelFlag.store(true, Ordering::Relaxed);
			}
			Ok(vec![PropCell::new("00:00:02", PropValue::Int(20_000_000))])
		});
		let (Total2, Counted2, End2) =
			gather_durations(&Todo2, 10_000_000, 1, false, false, &|_| None, &Src2, &Cache2, &Cancel2, &|_, _, _| {}, &|_, _| {});
		assert_eq!(End2, BatchEnd::Cancelled);
		assert_eq!(Src2.calls.load(Ordering::SeqCst), 4);
		assert_eq!(Total2, 10_000_000 + 4 * 20_000_000);
		assert_eq!(Counted2, 5);

		let NetTodo = vec![MediaCandidate { path: PathBuf::from(r"\\server\share\clip0.mp4"), size: 100, modified_ms: 1 }];
		let NetSrc = FakeSource::new(|_, _| Ok(vec![PropCell::new("00:00:01", PropValue::Int(10_000_000))]));
		let (NetTotal, NetCounted, NetEnd) =
			gather_durations(&NetTodo, 0, 0, true, false, &|_| None, &NetSrc, &Cache2, &AtomicBool::new(false), &|_, _, _| {}, &|_, _| {});
		assert_eq!(NetEnd, BatchEnd::Finished);
		assert_eq!(NetSrc.calls.load(Ordering::SeqCst), 0);
		assert_eq!(NetTotal, 0);
		assert_eq!(NetCounted, 0);

	}

	#[cfg(windows)]
	#[test]
	fn gather_durations_fast_path_reads_real_file_without_touching_shell_fallback() {

		let Mp4 = make_mp4(1_600);
		let Pid = std::process::id();
		let Dir = std::env::temp_dir();
		let mut Paths = Vec::new();
		let mut Todo = Vec::new();
		for I in 0..3 {
			let path = Dir.join(format!("fw-sel-dur-fast-{Pid}-{I}.mp4"));
			std::fs::write(&path, &Mp4).expect("write temp mp4");
			Todo.push(MediaCandidate { path: path.clone(), size: Mp4.len() as u64, modified_ms: 10_000 + I as i64 });
			Paths.push(path);
		}
		let _cleanup = TempCleanup(Paths);

		let Cache = Mutex::new(PropCache::with_cap(32));
		let Src = FakeSource::new(|_, _| panic!("shell fallback must not be called when Phase 1 resolves all files"));
		let Cancel = AtomicBool::new(false);

		let (Total, Counted, End) =
			gather_durations(&Todo, 0, 0, false, false, &read_fast_local_100ns, &Src, &Cache, &Cancel, &|_, _, _| {}, &|_, _| {});
		assert_eq!(End, BatchEnd::Finished);
		assert_eq!(Total, 48_000_000);
		assert_eq!(Counted, 3);
		assert_eq!(Src.calls.load(Ordering::SeqCst), 0);

		let Guard = Cache.lock();
		for c in &Todo {
			let Cell = Guard.get(&c.path, c.size, c.modified_ms, DURATION_PROP).expect("fast hit should warm PropCache");
			assert_eq!(Cell.value, PropValue::Int(16_000_000));
			assert_eq!(&*Cell.text, "00:00:02");
		}
		assert_eq!(&*hms_text(3_765 * 10_000_000), "01:02:45");

	}

	#[cfg(windows)]
	#[test]
	fn gather_durations_mixed_phase1_and_fallback_reports_progress_and_caps_shell() {

		let Cache = Mutex::new(PropCache::with_cap(100));
		let Todo = candidates(Path::new("C:/fw-sel-dur-test-mix"), 6);
		let Fast: fn(&Path) -> Option<u64> = |P| (clip_index(P) % 2 == 0).then_some(10_000_000);
		let Src = FakeSource::new(|_, _| Ok(vec![PropCell::new("00:00:02", PropValue::Int(20_000_000))]));
		let Cancel = AtomicBool::new(false);
		let ProgressPings: Mutex<Vec<(u64, usize)>> = Mutex::new(Vec::new());

		let (Total, Counted, End) = gather_durations(
			&Todo,
			0,
			0,
			false,
			false,
			&Fast,
			&Src,
			&Cache,
			&Cancel,
			&|_, _, _| {},
			&|T, c| ProgressPings.lock().push((T, c)),
		);
		assert_eq!(End, BatchEnd::Finished);
		assert_eq!(Total, 3 * 10_000_000 + 3 * 20_000_000);
		assert_eq!(Counted, 6);
		assert_eq!(Src.calls.load(Ordering::SeqCst), 3);
		assert_eq!(ProgressPings.lock().first().copied(), Some((30_000_000, 3)));

		let Cache2 = Mutex::new(PropCache::with_cap(100));
		let Todo2 = candidates(Path::new("C:/fw-sel-dur-test-cap"), MAX_SHELL_FALLBACK + 2);
		let Fast2: fn(&Path) -> Option<u64> = |P| (clip_index(P) == 0).then_some(15_000_000);
		let Src2 = FakeSource::new(|_, _| panic!("Phase 2 should be skipped when fallback exceeds MAX_SHELL_FALLBACK"));
		let (Total2, Counted2, End2) =
			gather_durations(&Todo2, 0, 0, false, false, &Fast2, &Src2, &Cache2, &AtomicBool::new(false), &|_, _, _| {}, &|_, _| {});
		assert_eq!(End2, BatchEnd::Finished);
		assert_eq!(Total2, 15_000_000);
		assert_eq!(Counted2, 1);
		assert_eq!(Src2.calls.load(Ordering::SeqCst), 0);

	}

	#[test]
	fn fast_worker_count_uses_one_thread_on_hdd_and_parallel_on_ssd() {

		assert_eq!(fast_worker_count(1122, true, 16), 1, "spinning HDD must stay sequential");
		assert_eq!(fast_worker_count(50, true, 8), 1);
		assert_eq!(fast_worker_count(1122, false, 16), MAX_FAST_WORKERS);
		assert_eq!(fast_worker_count(50, false, 4), 4);
		assert_eq!(fast_worker_count(2, false, 16), 1);
		assert_eq!(fast_worker_count(4, false, 16), 4);

	}

	#[cfg(windows)]
	#[test]
	fn gather_durations_phase1_emits_live_progress_on_large_hdd_batch() {

		let Cache = Mutex::new(PropCache::with_cap(64));
		let Todo = candidates(Path::new("F:/fw-sel-dur-hdd"), 15);
		let Src = FakeSource::new(|_, _| panic!("Phase 2 must not run when Phase 1 handles every clip"));
		let Cancel = AtomicBool::new(false);
		let Pings: Mutex<Vec<(u64, usize)>> = Mutex::new(Vec::new());

		let (Total, Counted, End) = gather_durations(
			&Todo,
			0,
			0,
			false,
			true,
			&|_| Some(10_000_000),
			&Src,
			&Cache,
			&Cancel,
			&|_, _, _| {},
			&|T, c| Pings.lock().push((T, c)),
		);
		assert_eq!(End, BatchEnd::Finished);
		assert_eq!(Total, 150_000_000);
		assert_eq!(Counted, 15);
		let Recorded = Pings.lock();
		assert!(!Recorded.is_empty(), "large Phase 1 batch should emit live progress before finishing");
		assert_eq!(Recorded[0], (10_000_000, 1));

	}
}
