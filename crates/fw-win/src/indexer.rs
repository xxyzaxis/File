use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use parking_lot::{Mutex, RwLock};

use crate::nameindex::Index;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
	Building,
	Ready,
	Failed,
}

struct Slot {
	root: PathBuf,
	file: PathBuf,
	index: RwLock<Option<Index>>,
	state: AtomicU8,
	dirty: Mutex<HashSet<PathBuf>>,
	changed_since_save: AtomicBool,
	journaled: bool,
	spinning: bool,
	network: bool,
	cloud: bool,
	rescanning: AtomicBool,
	ignore: PathBuf,
	save_lock: Mutex<()>,
	hold: Mutex<Hold>,
	progress: Arc<AtomicUsize>,
}

#[derive(Default)]
struct Hold {
	watcher: Option<notify::RecommendedWatcher>,
	released: Option<Instant>,
}

const RELEASE_GRACE: Duration = Duration::from_secs(20);

fn watch(Slot: &Arc<Slot>) -> Option<notify::RecommendedWatcher> {

	let Weak = Arc::downgrade(Slot);
	let Made = notify::recommended_watcher(move |Res: notify::Result<notify::Event>| {
		let Ok(Ev) = Res else { return };
		if matches!(Ev.kind, notify::EventKind::Access(_)) {
			return;
		}
		let Some(Slot) = Weak.upgrade() else { return };
		let mut d = Slot.dirty.lock();
		for P in Ev.paths {
			if P.starts_with(&Slot.ignore) {
				continue;
			}
			if let Some(Parent) = P.parent() {
				d.insert(Parent.to_path_buf());
			}
		}
	});
	match Made {
		Ok(mut W) => match W.watch(&Slot.root, RecursiveMode::Recursive) {
			Ok(()) => Some(W),
			Err(e) => {
				log::info!("indexer: no watch on {}: {e}", Slot.root.display());
				None
			}
		},
		Err(e) => {
			log::info!("indexer: watcher: {e}");
			None
		}
	}

}

fn on_drive(Root: &Path, Letter: char) -> bool {

	let S = Root.to_string_lossy();
	let mut c = S.chars();
	c.next().is_some_and(|L| L.eq_ignore_ascii_case(&Letter)) && c.next() == Some(':')

}

pub fn release_drive(Letter: char) -> usize {

	let Slots: Vec<Arc<Slot>> = service().lock().as_ref().map(|S| S.slots.clone()).unwrap_or_default();
	let mut n = 0;
	for Slot in Slots.iter().filter(|S| !S.journaled && !S.network && on_drive(&S.root, Letter)) {
		release(Slot);
		n += 1;
		log::info!("indexer: {} is let go of for an eject", Slot.root.display());
	}
	n

}

fn release(Slot: &Slot) {

	let Watcher = {
		let mut H = Slot.hold.lock();
		H.released = Some(Instant::now());
		H.watcher.take()
	};
	drop(Watcher);

}

const IDLE_BEFORE_WALK: Duration = Duration::from_secs(60);

const RESCAN_NETWORK: Duration = Duration::from_secs(30 * 60);

fn idle_for() -> Duration {

	use windows::Win32::System::SystemInformation::GetTickCount;
	use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
	let mut Li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
	if !unsafe { GetLastInputInfo(&mut Li) }.as_bool() {
		return Duration::MAX;
	}
	Duration::from_millis(unsafe { GetTickCount() }.wrapping_sub(Li.dwTime) as u64)

}

fn wait_until_idle(Root: &Path, Cancel: &AtomicBool) -> bool {

	if cfg!(test) {
		return true;
	}
	let mut Said = false;
	while !Cancel.load(Ordering::Relaxed) {
		if idle_for() >= IDLE_BEFORE_WALK {
			return true;
		}
		if !Said {
			log::info!("indexer: {}: walking once the PC is idle", Root.display());
			Said = true;
		}
		std::thread::sleep(Duration::from_secs(5));
	}
	false

}

const STUCK_WALK_LIMIT: Duration = Duration::from_secs(5 * 60);
const STUCK_QUIET: Duration = Duration::from_secs(10 * 60);
const STUCK_IDLE: Duration = Duration::from_secs(2 * 60);
static STUCK: parking_lot::Mutex<Option<(PathBuf, Instant)>> = parking_lot::Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Quota {
	Go,
	Wait,
	GiveUp,
}

fn quota(Root: &Path, Started: Option<Instant>, Now: Instant, Idle: Duration) -> Quota {

	if let Some(Since) = Started
		&& Now.duration_since(Since) >= STUCK_WALK_LIMIT
	{
		return Quota::GiveUp;
	}
	let Stuck = STUCK.lock();
	let Some((StuckRoot, GivenUp)) = Stuck.as_ref() else { return Quota::Go };
	if StuckRoot != Root {
		return Quota::Go;
	}
	if Now.duration_since(*GivenUp) >= STUCK_QUIET || Idle >= STUCK_IDLE {
		return Quota::Go;
	}
	Quota::Wait

}

fn mark_stuck(Root: &Path) {

	*STUCK.lock() = Some((Root.to_path_buf(), Instant::now()));
	log::info!(
		"indexer: {} is not walked again for a while: a walk of it did not finish in {} s (issue 2839)",
		Root.display(),
		STUCK_WALK_LIMIT.as_secs()
	);

}

fn clear_stuck(Root: &Path) {

	let mut G = STUCK.lock();
	if G.as_ref().is_some_and(|(R, _)| R == Root) {
		*G = None;
	}

}

struct Service {
	slots: Vec<Arc<Slot>>,
	cancel: Arc<AtomicBool>,
	threads: Vec<std::thread::JoinHandle<()>>,
}

static SERVICE: OnceLock<Mutex<Option<Service>>> = OnceLock::new();

fn service() -> &'static Mutex<Option<Service>> {
	SERVICE.get_or_init(|| Mutex::new(None))
}

fn file_for(Dir: &Path, Root: &Path) -> PathBuf {

	let Tag: String = Root.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
	Dir.join(format!("{}.rfidx", Tag.trim_matches('_')))

}

pub fn start(Roots: Vec<PathBuf>, Dir: PathBuf) {

	stop();
	let _ = std::fs::create_dir_all(&Dir);
	let Cancel = Arc::new(AtomicBool::new(false));
	let mut Slots = Vec::new();
	for Root in Roots {
		let Journaled = crate::usn::query(&Root).is_some();
		let Spinning = crate::drives::seek_penalty(&Root) == Some(true);
		let network = crate::drives::is_network_path(&Root);
		let Cloud = !Journaled && !network && is_cloud_drive(&Root);
		let Slot = Arc::new(Slot {
			file: file_for(&Dir, &Root),
			root: Root,
			index: RwLock::new(None),
			state: AtomicU8::new(State::Building as u8),
			dirty: Mutex::new(HashSet::new()),
			changed_since_save: AtomicBool::new(false),
			journaled: Journaled,
			spinning: Spinning,
			network,
			cloud: Cloud,
			rescanning: AtomicBool::new(false),
			ignore: Dir.clone(),
			save_lock: Mutex::new(()),
			hold: Mutex::new(Hold::default()),
			progress: Arc::new(AtomicUsize::new(0)),
		});
		if Slot.journaled {
			Slots.push(Slot);
			continue;
		}
		Slot.hold.lock().watcher = watch(&Slot);
		Slots.push(Slot);
	}
	let mut Threads = Vec::with_capacity(Slots.len());
	for Slot in &Slots {
		let (Slot, Cancel) = (Slot.clone(), Cancel.clone());
		if let Ok(H) = std::thread::Builder::new().name("fw-indexer".into()).spawn(move || run(Slot, Cancel)) {
			Threads.push(H);
		}
	}
	*service().lock() = Some(Service { slots: Slots, cancel: Cancel, threads: Threads });

}

pub fn forget_made_otherwise(Dir: &Path, LeftOut: &[String]) {

	let Kept = Dir.join("left-out.txt");
	let mut Now: Vec<String> = LeftOut.iter().map(|F| F.trim_end_matches('\\').to_lowercase()).collect();
	Now.sort();
	Now.dedup();
	let Text = std::fs::read_to_string(&Kept).unwrap_or_default();
	let Before: Vec<&str> = Text.lines().collect();
	let Gone = Before.iter().copied().filter(|B| !Now.iter().any(|n| n == B));
	let Changed: Vec<&str> = Gone.chain(Now.iter().map(String::as_str).filter(|n| !Before.contains(n))).collect();
	if Changed.is_empty() {
		return;
	}
	stop();
	let mut Files: HashSet<PathBuf> = Changed.iter().flat_map(|c| Path::new(c).ancestors()).map(|Root| file_for(Dir, Root)).collect();
	if Changed.iter().any(|c| !Path::new(c).is_absolute()) {
		Files.extend(std::fs::read_dir(Dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|F| F.extension().is_some_and(|X| X == "rfidx")));
	}
	if !Files.iter().map(|F| remove_saved(F)).fold(true, |All, Gone| All & Gone) {
		return;
	}
	let _ = std::fs::create_dir_all(Dir);
	if let Err(e) = std::fs::write(&Kept, Now.join("\n")) {
		log::info!("indexer: writing {}: {e}", Kept.display());
	}

}

fn remove_saved(File: &Path) -> bool {

	let _ = std::fs::remove_file(Index::position_file(File));
	match std::fs::remove_file(File) {
		Ok(()) => log::info!("indexer: {} is made again: other folders are left out now", File.display()),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
		Err(e) => {
			log::info!("indexer: removing {}: {e}", File.display());
			return false;
		}
	}
	true

}

pub fn stop() {
	if let Some(S) = service().lock().take() {
		S.cancel.store(true, Ordering::Relaxed);
		for Slot in &S.slots {
			let Watcher = Slot.hold.lock().watcher.take();
			drop(Watcher);
		}
		for H in S.threads {
			let _ = H.join();
		}
		for Slot in &S.slots {
			save(Slot);
		}
	}
}

fn save(Slot: &Slot) {

	let _save_guard = Slot.save_lock.lock();
	if !Slot.changed_since_save.load(Ordering::Relaxed) {
		match Slot.index.read().as_ref().map(|Ix| Ix.save_position(&Slot.file)) {
			None | Some(Ok(true)) => return,
			Some(_) => {}
		}
	}
	{
		let mut Guard = Slot.index.write();
		if let Some(Ix) = Guard.as_mut() {
			if Ix.len() > 0 && Ix.len() - Ix.live() > Ix.len() / 5 {
				Ix.compact();
			}
		}
	}
	if let Some(Ix) = Slot.index.read().as_ref() {
		Slot.changed_since_save.store(false, Ordering::Relaxed);
		if let Err(e) = Ix.save(&Slot.file) {
			Slot.changed_since_save.store(true, Ordering::Relaxed);
			log::info!("indexer: saving {}: {e}", Slot.file.display());
		}
	}

}

fn run(Slot: Arc<Slot>, Cancel: Arc<AtomicBool>) {

	match Index::load(&Slot.file) {
		Ok(Ix) if Ix.root() == Slot.root => {
			log::info!("indexer: {} loaded, {} entries", Slot.root.display(), Ix.live());
			*Slot.index.write() = Some(Ix);
			Slot.state.store(State::Ready as u8, Ordering::Relaxed);
		}
		_ => {}
	}
	let T = Instant::now();
	let Loaded = Slot.index.read().is_some();
	let Caught = Loaded.then(|| crate::nameindex::catch_up_locked(&Slot.index, &Cancel));
	match Caught {
		Some(Ok(n)) => {
			log::info!("indexer: {} caught up from the change journal in {:.2} s, {n} folders listed again", Slot.root.display(), T.elapsed().as_secs_f32());
			Slot.changed_since_save.store(true, Ordering::Relaxed);
			save(&Slot);
			follow(Slot, &Cancel);
			return;
		}
		Some(Err(e)) => {
			let Saved = Slot.index.read().as_ref().and_then(|Ix| Ix.journal());
			log::info!("indexer: {}: the change journal can't tell ({e:?}; saved at {Saved:?}, journal now {:?}), walking", Slot.root.display(), crate::usn::query(&Slot.root));
		}
		None => {}
	}
	if (Loaded || Slot.spinning) && !wait_until_idle(&Slot.root, &Cancel) {
		return;
	}
	if Slot.journaled {
		Slot.progress.store(0, Ordering::Relaxed);
		let Fresh = Index::build_counting(&Slot.root, &Cancel, &Slot.progress);
		Slot.progress.store(0, Ordering::Relaxed);
		finish_walk(&Slot, Fresh);
		follow(Slot, &Cancel);
		return;
	}
	let WalkStop = Arc::new(AtomicBool::new(false));
	let Started = Instant::now();
	let (S2, W2) = (Slot.clone(), WalkStop.clone());
	let Walk = std::thread::Builder::new().name("fw-indexer-walk".into()).spawn(move || {
		S2.progress.store(0, Ordering::Relaxed);
		let Fresh = Index::build_counting(&S2.root, &W2, &S2.progress);
		S2.progress.store(0, Ordering::Relaxed);
		let Stopped = W2.load(Ordering::Relaxed);
		(Fresh, Stopped)
	});
	let Fresh = match Walk {
		Ok(Handle) => {
			while !Handle.is_finished() && quota(&Slot.root, Some(Started), Instant::now(), idle_for()) != Quota::GiveUp && !Cancel.load(Ordering::Relaxed) {
				std::thread::sleep(Duration::from_secs(1));
			}
			if Cancel.load(Ordering::Relaxed) {
				WalkStop.store(true, Ordering::Relaxed);
			}
			if !Handle.is_finished() && quota(&Slot.root, Some(Started), Instant::now(), idle_for()) == Quota::GiveUp {
				WalkStop.store(true, Ordering::Relaxed);
				mark_stuck(&Slot.root);
				log::info!("indexer: {}: giving up a walk that did not finish in {} s (issue 2839)", Slot.root.display(), Started.elapsed().as_secs());
			}
			match Handle.join() {
				Ok((Fresh, Stopped)) => Some((Fresh, Stopped)),
				Err(_) => None,
			}
		}
		Err(_) => None,
	};
	match Fresh {
		Some((Fresh, Stopped)) if !Stopped && !Cancel.load(Ordering::Relaxed) => {
			clear_stuck(&Slot.root);
			finish_walk(&Slot, Fresh);
		}
		_ => {
		}
	}
	follow(Slot, &Cancel);

}

fn finish_walk(Slot: &Slot, Fresh: Index) {
	if Fresh.is_empty() && Slot.index.read().is_none() {
		Slot.state.store(State::Failed as u8, Ordering::Relaxed);
	} else {
		*Slot.index.write() = Some(Fresh);
		Slot.state.store(State::Ready as u8, Ordering::Relaxed);
		Slot.changed_since_save.store(true, Ordering::Relaxed);
		save(Slot);
	}
}

const POSITION_EVERY: Duration = Duration::from_secs(5 * 60);

const WHOLE_SAVE_EVERY: Duration = Duration::from_secs(30 * 60);

fn follow(Slot: Arc<Slot>, Cancel: &Arc<AtomicBool>) {

	if Slot.journaled {
		return follow_journal(&Slot, Cancel);
	}
	let mut LastSave = Instant::now();
	let RescanPeriod = (Slot.network || Slot.cloud).then_some(RESCAN_NETWORK);
	let mut LastRescan = Instant::now();
	let mut Seen = crate::usn::query(&Slot.root).map(|J| J.next);
	let mut SaidStuck = false;
	while !Cancel.load(Ordering::Relaxed) {
		std::thread::sleep(Duration::from_secs(1));
		if quota(&Slot.root, None, Instant::now(), idle_for()) == Quota::Wait {
			if !SaidStuck {
				log::info!("indexer: {} is left alone until it is quiet (issue 2839)", Slot.root.display());
				SaidStuck = true;
			}
			continue;
		}
		SaidStuck = false;
		let Released = Slot.hold.lock().released;
		if let Some(Since) = Released {
			if Since.elapsed() < RELEASE_GRACE || !Slot.root.exists() {
				continue;
			}
			let Again = watch(&Slot);
			let Stayed = {
				let mut H = Slot.hold.lock();
				let Same = H.released == Some(Since);
				if Same {
					H.released = None;
					H.watcher = Again;
				}
				Same
			};
			if !Stayed {
				continue;
			}
			log::info!("indexer: {} stayed: watched again", Slot.root.display());
			if quota(&Slot.root, None, Instant::now(), idle_for()) == Quota::Go && !Slot.rescanning.swap(true, Ordering::Relaxed) {
				let (S2, C2) = (Slot.clone(), Cancel.clone());
				let _ = std::thread::Builder::new().name("fw-indexer".into()).spawn(move || {
					if wait_until_idle(&S2.root, &C2) && S2.hold.lock().released.is_none() {
						let Fresh = Index::build(&S2.root, &C2);
						if !C2.load(Ordering::Relaxed) && !Fresh.is_empty() && S2.hold.lock().released.is_none() {
							*S2.index.write() = Some(Fresh);
							S2.changed_since_save.store(true, Ordering::Relaxed);
							save(&S2);
						}
					}
					S2.rescanning.store(false, Ordering::Relaxed);
				});
			}
		}
		let Now = crate::usn::query(&Slot.root).map(|J| J.next);
		let Dirs: Vec<PathBuf> = Slot.dirty.lock().drain().collect();
		if !Dirs.is_empty() {
			crate::nameindex::refresh_locked(&Slot.index, &Dirs, Cancel);
			Slot.changed_since_save.store(true, Ordering::Relaxed);
		}
		if let Some(Next) = Seen {
			if let Some(Ix) = Slot.index.write().as_mut() {
				Ix.set_journal_next(Next);
			}
		}
		Seen = Now;
		if let Some(Period) = RescanPeriod
			&& quota(&Slot.root, None, Instant::now(), idle_for()) == Quota::Go
			&& LastRescan.elapsed() >= Period
			&& !Slot.rescanning.swap(true, Ordering::Relaxed)
		{
			LastRescan = Instant::now();
			let (S2, C2) = (Slot.clone(), Cancel.clone());
			let _ = std::thread::Builder::new().name("fw-indexer".into()).spawn(move || {
				S2.progress.store(0, Ordering::Relaxed);
				let Fresh = Index::build_counting(&S2.root, &C2, &S2.progress);
				S2.progress.store(0, Ordering::Relaxed);
				if !C2.load(Ordering::Relaxed) && !Fresh.is_empty() {
					log::info!("indexer: {} re-walked, {} entries", S2.root.display(), Fresh.live());
					*S2.index.write() = Some(Fresh);
					S2.changed_since_save.store(true, Ordering::Relaxed);
					save(&S2);
				}
				S2.rescanning.store(false, Ordering::Relaxed);
			});
		}
		if !Slot.changed_since_save.load(Ordering::Relaxed) && LastSave.elapsed() > POSITION_EVERY {
			save(Slot.as_ref());
			LastSave = Instant::now();
		} else if LastSave.elapsed() > WHOLE_SAVE_EVERY {
			save(&Slot);
			LastSave = Instant::now();
		}
	}

}

const SEARCH_WAIT: Duration = Duration::from_secs(2);

fn most_specific_root<'a>(Roots: impl Iterator<Item = &'a Path>, Under: &Path) -> Option<usize> {

	let Lower = Under.to_string_lossy().to_lowercase();
	Roots
		.enumerate()
		.filter(|(_, Root)| Under.starts_with(Root) || Lower.starts_with(&Root.to_string_lossy().to_lowercase()))
		.max_by_key(|(_, Root)| Root.as_os_str().len())
		.map(|(I, _)| I)

}

pub fn search(Pattern: &str, Under: &Path, IncludeHidden: bool, Max: usize) -> Option<Vec<PathBuf>> {

	let Slot = {
		let G = service().lock();
		let S = G.as_ref()?;
		S.slots.get(most_specific_root(S.slots.iter().map(|S| S.root.as_path()), Under)?)?.clone()
	};
	if Slot.state.load(Ordering::Relaxed) != State::Ready as u8 {
		return None;
	}
	let Ix = Slot.index.try_read_for(SEARCH_WAIT)?;
	Ix.as_ref()?.search(Pattern, Some(Under), IncludeHidden, Max)

}

pub fn search_ranked(Pattern: &str, Under: &Path, IncludeHidden: bool, Max: usize, Rank: &(dyn Fn(&str) -> Option<i32> + Sync)) -> Option<Vec<(i32, PathBuf)>> {

	let Slot = {
		let G = service().lock();
		let S = G.as_ref()?;
		S.slots.get(most_specific_root(S.slots.iter().map(|S| S.root.as_path()), Under)?)?.clone()
	};
	if Slot.state.load(Ordering::Relaxed) != State::Ready as u8 {
		return None;
	}
	let Ix = Slot.index.try_read_for(SEARCH_WAIT)?;
	Ix.as_ref()?.search_ranked(Pattern, Some(Under), IncludeHidden, Max, Rank)

}

pub fn search_ranked_entries(
	Pattern: &str,
	Under: &Path,
	IncludeHidden: bool,
	DirsOnly: bool,
	Max: usize,
	Rank: &(dyn Fn(&str) -> Option<i32> + Sync),
) -> Option<Vec<(i32, PathBuf, bool)>> {

	let Slot = {
		let G = service().lock();
		let S = G.as_ref()?;
		S.slots.get(most_specific_root(S.slots.iter().map(|S| S.root.as_path()), Under)?)?.clone()
	};
	if Slot.state.load(Ordering::Relaxed) != State::Ready as u8 {
		return None;
	}
	let Ix = Slot.index.try_read_for(SEARCH_WAIT)?;
	Ix.as_ref()?.search_ranked_entries(Pattern, Some(Under), IncludeHidden, DirsOnly, Max, Rank)

}

pub fn status() -> Vec<(PathBuf, State, usize, usize)> {

	let G = service().lock();
	let Some(S) = G.as_ref() else { return Vec::new() };
	S.slots
		.iter()
		.map(|Slot| {
			let state = match Slot.state.load(Ordering::Relaxed) {
				X if X == State::Ready as u8 => State::Ready,
				X if X == State::Failed as u8 => State::Failed,
				_ => State::Building,
			};
			let (Live, Mem) = Slot.index.try_read().and_then(|I| I.as_ref().map(|I| (I.live(), I.memory()))).unwrap_or((0, 0));
			(Slot.root.clone(), state, Live, Mem)
		})
		.collect()

}

pub fn local_roots(HardDrives: bool) -> Vec<PathBuf> {
	crate::drives::list_drives()
		.into_iter()
		.filter(indexed_by_itself)
		.filter(|d| HardDrives || crate::drives::seek_penalty(&d.root) != Some(true))
		.map(|d| d.root)
		.collect()
}

pub fn network_roots() -> Vec<PathBuf> {
	crate::drives::list_drives()
		.into_iter()
		.filter(|d| d.kind == crate::drives::DriveKind::Network && !d.fs.is_empty())
		.map(|d| d.root)
		.collect()
}

pub fn roots_for_letters(Letters: &[String]) -> Vec<PathBuf> {

	let Want: HashSet<String> = Letters
		.iter()
		.filter_map(|S| S.trim().trim_end_matches(':').trim_end_matches('\\').chars().next())
		.map(|c| c.to_ascii_uppercase().to_string())
		.collect();
	if Want.is_empty() {
		return Vec::new();
	}
	crate::drives::list_drives()
		.into_iter()
		.filter(|d| Want.contains(&d.letter.to_ascii_uppercase().to_string()))
		.map(|d| d.root)
		.collect()

}

fn is_cloud_drive(Root: &Path) -> bool {
	crate::drives::list_drives().iter().any(|d| d.root == Root && looks_like_cloud(d))
}

fn indexed_by_itself(d: &crate::drives::Drive) -> bool {
	d.kind == crate::drives::DriveKind::Fixed && !d.external && matches!(d.fs.to_ascii_uppercase().as_str(), "NTFS" | "REFS")
}

fn looks_like_cloud(d: &crate::drives::Drive) -> bool {
	d.kind == crate::drives::DriveKind::Fixed && !d.external && !d.fs.is_empty() && !matches!(d.fs.to_ascii_uppercase().as_str(), "NTFS" | "REFS")
}

pub fn entries_so_far() -> Vec<(PathBuf, usize)> {

	let G = service().lock();
	let Some(S) = G.as_ref() else { return Vec::new() };
	S.slots
		.iter()
		.map(|Slot| (Slot.root.clone(), Slot.progress.load(Ordering::Relaxed)))
		.collect()

}

pub fn running() -> bool {
	service().lock().is_some()
}

fn follow_journal(Slot: &Slot, Cancel: &AtomicBool) {

	let mut LastSave = Instant::now();
	let mut Unreadable = 0;
	while !Cancel.load(Ordering::Relaxed) {
		std::thread::sleep(Duration::from_secs(1));
		let R = crate::nameindex::catch_up_locked(&Slot.index, Cancel);
		match R {
			Ok(0) => Unreadable = 0,
			Ok(_) => {
				Unreadable = 0;
				Slot.changed_since_save.store(true, Ordering::Relaxed);
			}
			Err(crate::usn::Gap::Unreadable) if Unreadable < 10 => Unreadable += 1,
			Err(e) => {
				log::info!("indexer: {}: lost the change journal ({e:?}), walking again", Slot.root.display());
				if !wait_until_idle(&Slot.root, Cancel) {
					return;
				}
				Slot.progress.store(0, Ordering::Relaxed);
				let Fresh = Index::build_counting(&Slot.root, Cancel, &Slot.progress);
				Slot.progress.store(0, Ordering::Relaxed);
				if Cancel.load(Ordering::Relaxed) {
					return;
				}
				*Slot.index.write() = Some(Fresh);
				Slot.changed_since_save.store(true, Ordering::Relaxed);
				Unreadable = 0;
			}
		}
		if !Slot.changed_since_save.load(Ordering::Relaxed) && LastSave.elapsed() > POSITION_EVERY {
			save(Slot);
			LastSave = Instant::now();
		} else if LastSave.elapsed() > WHOLE_SAVE_EVERY {
			save(Slot);
			LastSave = Instant::now();
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_most_specific_root_answers_for_a_path() {

		let Roots = [Path::new(r"C:\"), Path::new(r"D:\"), Path::new(r"D:\Dmitry Novikov")];
		let Pick = |Under: &str| most_specific_root(Roots.iter().copied(), Path::new(Under));
		assert_eq!(Pick(r"D:\Dmitry Novikov\Docs\a.txt"), Some(2));
		assert_eq!(Pick(r"D:\Dmitry Novikov"), Some(2));
		assert_eq!(Pick(r"d:\dmitry novikov\x"), Some(2));
		assert_eq!(Pick(r"D:\Other\a.txt"), Some(1));
		assert_eq!(Pick(r"C:\Users"), Some(0));
		assert_eq!(Pick(r"E:\none"), None);
		let Reversed = [Path::new(r"D:\Dmitry Novikov"), Path::new(r"D:\")];
		assert_eq!(most_specific_root(Reversed.iter().copied(), Path::new(r"D:\Dmitry Novikov\x")), Some(0));

	}

	#[test]
	fn a_walk_given_up_as_stuck_holds_the_quiet_and_a_finished_one_clears_it() {

		let Root = Path::new(r"C:\rf2839-quota-root");
		let Now = Instant::now();
		let Started = Now - STUCK_WALK_LIMIT;
		assert_eq!(quota(Root, Some(Started), Now, Duration::ZERO), Quota::GiveUp);
		assert_eq!(quota(Root, Some(Now), Now, Duration::ZERO), Quota::Go);
		{
			let mut G = STUCK.lock();
			*G = None;
		}
		assert_eq!(quota(Root, None, Now, Duration::ZERO), Quota::Go);
		mark_stuck(Root);
		assert_eq!(quota(Root, None, Instant::now(), Duration::ZERO), Quota::Wait);
		assert_eq!(quota(Root, None, Instant::now(), STUCK_IDLE), Quota::Go);
		assert_eq!(quota(Root, None, Instant::now() + STUCK_QUIET, Duration::ZERO), Quota::Go);
		assert_eq!(quota(Path::new(r"D:\other"), None, Instant::now(), Duration::ZERO), Quota::Go);
		clear_stuck(Root);
		assert_eq!(quota(Root, None, Instant::now(), Duration::ZERO), Quota::Go);
		mark_stuck(Root);
		clear_stuck(Path::new(r"E:\elsewhere"));
		assert_eq!(quota(Root, None, Instant::now(), Duration::ZERO), Quota::Wait);
		clear_stuck(Root);

	}

	fn plain_slot(Root: &Path, Dir: &Path) -> Arc<Slot> {
		Arc::new(Slot {
			root: Root.to_path_buf(),
			file: file_for(Dir, Root),
			index: RwLock::new(None),
			state: AtomicU8::new(State::Ready as u8),
			dirty: Mutex::new(HashSet::new()),
			changed_since_save: AtomicBool::new(false),
			journaled: false,
			spinning: false,
			network: false,
			cloud: false,
			rescanning: AtomicBool::new(false),
			ignore: Dir.to_path_buf(),
			hold: Mutex::new(Hold::default()),
			progress: Arc::new(AtomicUsize::new(0)),
			save_lock: Mutex::new(()),
		})
	}

	#[test]
	fn a_root_let_go_of_for_an_eject_is_no_longer_held_open() {

		let Base = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("fw-indexer-release-{}", std::process::id()));
		let (Root, Dir) = (Base.join("root"), Base.join("saved"));
		std::fs::create_dir_all(&Root).unwrap();
		std::fs::create_dir_all(&Dir).unwrap();
		let Slot = plain_slot(&Root, &Dir);
		Slot.hold.lock().watcher = watch(&Slot);
		assert!(Slot.hold.lock().watcher.is_some(), "a folder of the temp folder can be watched");
		let Me = [(std::process::id(), "this test".to_string())];
		let Prefix = format!(r"\\?\{}", Root.to_string_lossy().trim_start_matches(r"\\?\"));
		let Held = || crate::holders::handles_of(&Me, &Prefix, None).0.iter().any(|L| L.contains("watched or listed"));
		assert!(Held(), "the watcher holds the root: {:?}", crate::holders::handles_of(&Me, &Prefix, None).0);
		std::fs::write(Root.join("new.txt"), b"x").unwrap();
		let Until = Instant::now() + Duration::from_secs(3);
		while Slot.dirty.lock().is_empty() && Instant::now() < Until {
			std::thread::sleep(Duration::from_millis(20));
		}
		assert!(!Slot.dirty.lock().is_empty(), "a new file marks its folder");
		release(&Slot);
		assert!(Slot.hold.lock().released.is_some() && Slot.hold.lock().watcher.is_none());
		let Until = Instant::now() + Duration::from_secs(3);
		while Held() && Instant::now() < Until {
			std::thread::sleep(Duration::from_millis(20));
		}
		assert!(!Held(), "the root is let go of: {:?}", crate::holders::handles_of(&Me, &Prefix, None).0);
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_root_is_told_from_its_drive_letter() {

		assert!(on_drive(Path::new(r"D:\"), 'd'));
		assert!(on_drive(Path::new(r"d:\photos"), 'D'));
		assert!(!on_drive(Path::new(r"E:\"), 'D'));
		assert!(!on_drive(Path::new(r"\\nas\share"), 'n'));

	}

	#[test]
	fn a_saved_index_is_kept_only_with_the_folders_it_was_made_with() {

		let Dir = std::env::temp_dir().join(format!("fw-indexer-forget-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Roots = [r"C:\", r"D:\", r"D:\Cloud", r"D:\Other"].map(|R| file_for(&Dir, Path::new(R)));
		let save = || {
			for F in &Roots {
				std::fs::write(F, b"x").unwrap();
				std::fs::write(Index::position_file(F), b"x").unwrap();
			}
		};
		let There = || {
			assert_eq!(Roots.each_ref().map(|F| F.exists()), Roots.each_ref().map(|F| Index::position_file(F).exists()));
			Roots.each_ref().map(|F| F.exists())
		};
		let List = |V: &[&str]| V.iter().map(|S| S.to_string()).collect::<Vec<_>>();
		save();
		forget_made_otherwise(&Dir, &[]);
		assert_eq!(There(), [true; 4], "nothing was ever left out");
		forget_made_otherwise(&Dir, &List(&[r"D:\Cloud\Photos"]));
		assert_eq!(There(), [true, false, false, true]);
		save();
		forget_made_otherwise(&Dir, &List(&[r"d:\cloud\photos\"]));
		assert_eq!(There(), [true; 4], "the same folder, written another way");
		forget_made_otherwise(&Dir, &List(&[r"D:\Cloud\Photos", r"C:\Old"]));
		assert_eq!(There(), [false, true, true, true]);
		save();
		forget_made_otherwise(&Dir, &[]);
		assert_eq!(There(), [false, false, false, true], "let in again");
		save();
		forget_made_otherwise(&Dir, &List(&["AppData"]));
		assert_eq!(There(), [false; 4], "a name counts on every drive");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	fn drive(Kind: crate::drives::DriveKind, Fs: &str, External: bool) -> crate::drives::Drive {
		crate::drives::Drive { root: PathBuf::from("G:\\"), letter: 'G', label: String::new(), kind: Kind, total: 0, free: 0, fs: Fs.into(), external: External, no_media: false }
	}

	#[test]
	fn only_an_internal_fixed_volume_without_ntfs_counts_as_a_cloud_drive() {

		use crate::drives::DriveKind::*;
		assert!(looks_like_cloud(&drive(Fixed, "FAT32", false)));
		assert!(!looks_like_cloud(&drive(Fixed, "NTFS", false)));
		assert!(!looks_like_cloud(&drive(Fixed, "ReFS", false)));
		assert!(!looks_like_cloud(&drive(Fixed, "exFAT", true)));
		assert!(!looks_like_cloud(&drive(Removable, "FAT32", false)));
		assert!(!looks_like_cloud(&drive(Network, "NTFS", false)));
		assert!(!looks_like_cloud(&drive(Fixed, "", false)));

	}

	#[test]
	fn an_external_disk_is_not_indexed_unless_it_is_picked() {

		use crate::drives::DriveKind::*;
		assert!(indexed_by_itself(&drive(Fixed, "NTFS", false)));
		assert!(indexed_by_itself(&drive(Fixed, "ReFS", false)));
		assert!(!indexed_by_itself(&drive(Fixed, "NTFS", true)));
		assert!(!indexed_by_itself(&drive(Removable, "NTFS", false)));
		assert!(!indexed_by_itself(&drive(Fixed, "exFAT", false)));
		assert!(!indexed_by_itself(&drive(Network, "NTFS", false)));

	}

	#[test]
	fn a_start_that_catches_up_from_the_journal_saves_and_searches() {

		let Dir = std::env::temp_dir().join(format!("fw-indexer-start-{}", std::process::id()));
		let Root = Dir.join("tree");
		std::fs::create_dir_all(Root.join("sub")).unwrap();
		if crate::usn::query(&Root).is_none() {
			eprintln!("no change journal on this volume, skipped");
			return;
		}
		std::fs::write(Root.join("sub").join("eski.txt"), b"x").unwrap();
		let File = Dir.join("tree.rfidx");
		Index::build(&Root, &AtomicBool::new(false)).save(&File).unwrap();
		let SavedAt = std::fs::metadata(&File).unwrap().modified().unwrap();
		std::thread::sleep(Duration::from_millis(50));
		std::fs::write(Root.join("sub").join("yeni.txt"), b"x").unwrap();
		let Slot = Arc::new(Slot {
			root: Root.clone(),
			file: File.clone(),
			index: RwLock::new(None),
			state: AtomicU8::new(State::Building as u8),
			dirty: Mutex::new(HashSet::new()),
			changed_since_save: AtomicBool::new(false),
			journaled: true,
			spinning: false,
			network: false,
			cloud: false,
			rescanning: AtomicBool::new(false),
			ignore: Dir.clone(),
			save_lock: Mutex::new(()),
			hold: Mutex::new(Hold::default()),
			progress: Arc::new(AtomicUsize::new(0)),
		});
		let Cancel = Arc::new(AtomicBool::new(false));
		{
			let (Slot, Cancel) = (Slot.clone(), Cancel.clone());
			std::thread::spawn(move || run(Slot, Cancel));
		}
		let Start = Instant::now();
		loop {
			let Saved = std::fs::metadata(&File).ok().and_then(|M| M.modified().ok()).is_some_and(|M| M > SavedAt);
			let Found = Slot
				.index
				.try_read_for(Duration::from_millis(100))
				.and_then(|G| G.as_ref().and_then(|Ix| Ix.search("yeni", None, false, 10)))
				.is_some_and(|Hits| !Hits.is_empty());
			if Saved && Found {
				break;
			}
			assert!(Start.elapsed() < Duration::from_secs(20), "the start did not catch up, save and search in 20 s (saved {Saved}, found {Found})");
			std::thread::sleep(Duration::from_millis(100));
		}
		Cancel.store(true, Ordering::Relaxed);
		std::thread::sleep(Duration::from_millis(1200));
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
