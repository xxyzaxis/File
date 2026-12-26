use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use fw_win::dock::layout::Rect;
use fw_win::dock::tray_order::StableId;
use fw_win::dock::tray_strip::ClickKind;
use fw_win::dock::tray_tip as rules;
use fw_win::tray_wire::click::{ClickOptions, HostEvent};
use fw_win::tray_wire::{self as wire, IconKey as WireKey, Point};
use fw_win::trayhost::own_icons::{self, OwnButtons, Owner};
use fw_win::trayhost::{ClickOutcome, ClickRequest, IconId, OwnerRef, Snapshot, TrayEvent, TrayView};

use super::tray_source::{Bitmap, IconKey, Subscription, TrayClick, TrayIcon, TraySnapshot};

const GAP: Duration = Duration::from_millis(40);

pub trait HostPort: Send + Sync + 'static {
	fn log_only(&self) -> bool;
	fn snapshot(&self) -> Snapshot;
	fn click(&self, Req: &ClickRequest, Expect: OwnerRef) -> ClickOutcome;
	fn set_icon_rects(&self, Rects: &[(IconId, wire::Rect)]);
	fn set_fallback_rect(&self, rect: Option<wire::Rect>);
}

impl HostPort for TrayView {
	fn log_only(&self) -> bool {
		TrayView::log_only(self)
	}
	fn snapshot(&self) -> Snapshot {
		TrayView::snapshot(self)
	}
	fn click(&self, Req: &ClickRequest, Expect: OwnerRef) -> ClickOutcome {
		TrayView::click_expecting(self, Req, Expect)
	}
	fn set_icon_rects(&self, Rects: &[(IconId, wire::Rect)]) {
		TrayView::set_icon_rects(self, Rects)
	}
	fn set_fallback_rect(&self, rect: Option<wire::Rect>) {
		TrayView::set_fallback_rect(self, rect)
	}
}

pub trait PathResolver: Send + 'static {
	fn exe_path(&mut self, Pid: u32) -> Option<String>;
}

struct RealPaths;

impl PathResolver for RealPaths {
	fn exe_path(&mut self, Pid: u32) -> Option<String> {
		fw_win::tasklist::process_exe_path(Pid).map(|P| P.to_string_lossy().into_owned())
	}
}

pub fn stable_id(Icon: &fw_win::trayhost::TrayIcon, Path: Option<&str>) -> StableId {

	let Exe = Path.filter(|P| !P.trim().is_empty()).unwrap_or(Icon.owner_exe.as_str());
	match Icon.key {
		WireKey::Guid(G) => StableId::of(Some(&G.to_string()), Exe, Icon.uid),
		WireKey::Wnd { uid: Uid, .. } => StableId::of(None, Exe, Uid),
	}

}

pub fn bgra_to_rgba(Bgra: &[u8]) -> Vec<u8> {

	let mut Out = Vec::with_capacity(Bgra.len() - Bgra.len() % 4);
	for P in Bgra.as_chunks::<4>().0 {
		Out.extend_from_slice(&[P[2], P[1], P[0], P[3]]);
	}
	Out

}

pub fn host_event(Kind: ClickKind) -> HostEvent {
	match Kind {
		ClickKind::Left => HostEvent::LeftClick,
		ClickKind::LeftDouble => HostEvent::DoubleClick,
		ClickKind::Right => HostEvent::RightClick,
		ClickKind::Middle => HostEvent::MiddleClick,
		ClickKind::KeySelect => HostEvent::KeyboardSelect,
		ClickKind::KeyContext => HostEvent::ContextMenuKey,
		ClickKind::HoverIn => HostEvent::HoverIn,
		ClickKind::HoverMove => HostEvent::HoverMove,
		ClickKind::HoverOut => HostEvent::HoverOut,
	}
}

pub fn click_options(Kind: ClickKind) -> ClickOptions {
	ClickOptions { rich_popups: matches!(Kind, ClickKind::HoverIn | ClickKind::HoverMove | ClickKind::HoverOut) }
}

pub fn icon_was_there(Outcome: ClickOutcome) -> bool {
	!matches!(Outcome, ClickOutcome::UnknownIcon | ClickOutcome::OwnerGone | ClickOutcome::OwnerChanged)
}

pub fn compose_key(Epoch: u32, Id: IconId) -> Option<IconKey> {
	u32::try_from(Id.0).ok().map(|Low| (u64::from(Epoch) << 32) | u64::from(Low))
}

pub fn split_key(Key: IconKey) -> (u32, IconId) {
	((Key >> 32) as u32, IconId(Key & 0xFFFF_FFFF))
}

pub fn path_is_program(Path: &str, Exe: &str) -> bool {

	let Exe = Exe.trim();
	if Exe.is_empty() {
		return true;
	}
	let Name = Path.rsplit(['\\', '/']).next().unwrap_or(Path);
	Name.to_lowercase() == Exe.to_lowercase()

}

pub fn wire_rect(R: Rect) -> wire::Rect {
	wire::Rect { left: R.left, top: R.top, right: R.right, bottom: R.bottom }
}

struct Seen {
	image_generation: u64,
	tip: String,
	picture: Option<Arc<Bitmap>>,
	generation: u64,
}

struct PathEntry {
	path: Option<String>,
	tries: u8,
}

pub const OWN_BUTTONS: OwnButtons = OwnButtons { volume: true, network: true, power: true };

fn windows_dir() -> String {
	std::env::var("SystemRoot").or_else(|_| std::env::var("windir")).unwrap_or_else(|_| "C:\\Windows".to_string())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeedCounts {
	pub shown: usize,
	pub with_guid: usize,
	pub of_explorer: usize,
	pub left_out: usize,
}

pub struct Converter {
	paths: Box<dyn PathResolver>,
	buttons: OwnButtons,
	security_shown: bool,
	windows_dir: String,
	counts: FeedCounts,
	epoch: u32,
	path_cache: HashMap<(u32, String), PathEntry>,
	owners: HashMap<IconKey, OwnerRef>,
	seen: HashMap<IconId, Seen>,
	next_generation: u64,
}

impl Converter {
	pub fn new(Paths: Box<dyn PathResolver>) -> Converter {
		Converter {
			paths: Paths,
			buttons: OWN_BUTTONS,
			security_shown: true,
			windows_dir: windows_dir(),
			counts: FeedCounts::default(),
			epoch: 0,
			path_cache: HashMap::new(),
			owners: HashMap::new(),
			seen: HashMap::new(),
			next_generation: 0,
		}
	}

	pub fn with_epoch(mut self, Epoch: u32) -> Converter {

		self.epoch = Epoch;
		self

	}

	pub fn set_shown(&mut self, Buttons: OwnButtons, SecurityShown: bool) {

		self.buttons = Buttons;
		self.security_shown = SecurityShown;

	}

	#[cfg(test)]
	pub fn with_buttons(mut self, Buttons: OwnButtons, WindowsDir: &str) -> Converter {

		self.buttons = Buttons;
		self.windows_dir = WindowsDir.to_string();
		self

	}

	pub fn counts(&self) -> FeedCounts {
		self.counts
	}

	pub fn owners(&self) -> HashMap<IconKey, OwnerRef> {
		self.owners.clone()
	}

	fn path_of(&mut self, Icon: &fw_win::trayhost::TrayIcon) -> Option<String> {

		if matches!(Icon.key, WireKey::Guid(g) if StableId::from_guid(&g.to_string()).is_some()) {
			return None;
		}
		self.owner_path(Icon)

	}

	fn owner_path(&mut self, Icon: &fw_win::trayhost::TrayIcon) -> Option<String> {

		if Icon.owner_pid == 0 {
			return None;
		}
		let Key = (Icon.owner_pid, Icon.owner_exe.clone());
		let Tries = match self.path_cache.get(&Key) {
			Some(E) if E.path.is_some() || E.tries >= 3u8 => return E.path.clone(),
			Some(E) => E.tries,
			None => 0,
		};
		let Entry = match self.paths.exe_path(Icon.owner_pid) {
			Some(P) if path_is_program(&P, &Icon.owner_exe) => PathEntry { path: Some(P), tries: Tries },
			Some(_) => PathEntry { path: None, tries: 3u8 },
			None => PathEntry { path: None, tries: Tries + 1 },
		};
		let Found = Entry.path.clone();
		self.path_cache.insert(Key, Entry);
		Found

	}

	fn duplicates_own_button(&mut self, Ic: &fw_win::trayhost::TrayIcon) -> bool {

		if Ic.owner_exe.trim().eq_ignore_ascii_case(own_icons::SECURITY_PROGRAM) {
			if !self.security_shown {
				return false;
			}
			let Path = self.owner_path(Ic);
			let Owner = match Path.as_deref() {
				Some(P) => Owner::Path(P),
				None => Owner::Name(&Ic.owner_exe),
			};
			return own_icons::is_security_program(Owner, &self.windows_dir);
		}
		let WireKey::Guid(Guid) = Ic.key else { return false };
		if !own_icons::needs_owner_check(Some(&Guid)) {
			return false;
		}
		let Path = self.owner_path(Ic);
		let Owner = match Path.as_deref() {
			Some(P) => Owner::Path(P),
			None if !Ic.owner_exe.is_empty() => Owner::Name(&Ic.owner_exe),
			None => Owner::Unknown,
		};
		own_icons::duplicate_of(Owner, Some(&Guid), &self.windows_dir, self.buttons).is_some()

	}

	pub fn convert(&mut self, Snap: &Snapshot) -> Vec<TrayIcon> {

		let mut Out = Vec::with_capacity(Snap.icons.len());
		let mut Present: HashSet<IconId> = HashSet::with_capacity(Snap.icons.len());
		let mut LivePaths: HashSet<(u32, String)> = HashSet::new();
		let mut Owners: HashMap<IconKey, OwnerRef> = HashMap::with_capacity(Snap.icons.len());
		let mut Counts = FeedCounts::default();
		for Ic in &Snap.icons {
			Present.insert(Ic.id);
			LivePaths.insert((Ic.owner_pid, Ic.owner_exe.clone()));
			if Ic.hidden() {
				continue;
			}
			Counts.shown += 1;
			Counts.with_guid += usize::from(matches!(Ic.key, WireKey::Guid(_)));
			Counts.of_explorer += usize::from(Ic.owner_exe.trim().eq_ignore_ascii_case("explorer.exe"));
			if self.duplicates_own_button(Ic) {
				Counts.left_out += 1;
				continue;
			}
			let Some(Key) = compose_key(self.epoch, Ic.id) else { continue };
			let Tip = rules::clean(&Ic.tip);
			let Id = {
				let Path = self.path_of(Ic);
				stable_id(Ic, Path.as_deref())
			};
			let (Picture, Generation) = match self.seen.get(&Ic.id) {
				Some(s) if s.image_generation == Ic.image_generation && s.tip == Tip => (s.picture.clone(), s.generation),
				Some(s) if s.image_generation == Ic.image_generation => {
					self.next_generation += 1;
					(s.picture.clone(), self.next_generation)
				}
				_ => {
					self.next_generation += 1;
					let Pic = Ic.image.as_ref().map(|B| Arc::new(Bitmap { width: B.width, height: B.height, rgba: bgra_to_rgba(&B.bgra) }));
					(Pic, self.next_generation)
				}
			};
			self.seen.insert(Ic.id, Seen { image_generation: Ic.image_generation, tip: Tip.clone(), picture: Picture.clone(), generation: Generation });
			Owners.insert(Key, (Ic.hwnd_handle(), Ic.owner_pid));
			Out.push(TrayIcon { key: Key, id: Id, tip: Tip, picture: Picture, generation: Generation });
		}
		self.owners = Owners;
		self.counts = Counts;
		self.seen.retain(|Id, _| Present.contains(Id));
		self.path_cache.retain(|K, _| LivePaths.contains(K));
		Out

	}
}

type Callback = Arc<dyn Fn() + Send + Sync>;

struct Slot(Mutex<Option<Callback>>);

impl Slot {
	fn call(&self) {

		let G = self.0.lock().unwrap_or_else(|P| P.into_inner());
		if let Some(Cb) = G.as_ref() {
			Cb();
		}

	}
}

struct Pump {
	quit: Sender<()>,
	thread: Option<JoinHandle<()>>,
}

struct Published {
	snap: Arc<TraySnapshot>,
	owners: HashMap<IconKey, OwnerRef>,
}

struct Inner {
	port: Option<Arc<dyn HostPort>>,
	published: Option<Published>,
	epoch: u32,
	seq: u64,
	subs: Vec<(u64, Arc<Slot>)>,
	next_sub: u64,
	pump: Option<Pump>,
	wake: Option<Sender<()>>,
	shown: (OwnButtons, bool),
}

pub struct Feed {
	inner: Mutex<Inner>,
}

impl Feed {
	pub fn new() -> Arc<Feed> {
		Arc::new(Feed { inner: Mutex::new(Inner::default()) })
	}

	fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
		self.inner.lock().unwrap_or_else(|P| P.into_inner())
	}

	pub fn snapshot(&self) -> Option<TraySnapshot> {
		self.lock().published.as_ref().map(|P| (*P.snap).clone())
	}

	pub fn set_buttons_shown(&self, Buttons: OwnButtons, SecurityShown: bool) {

		let Wake = {
			let mut G = self.lock();
			if G.shown == (Buttons, SecurityShown) {
				return;
			}
			G.shown = (Buttons, SecurityShown);
			G.wake.clone()
		};
		if let Some(Wake) = Wake {
			let _ = Wake.send(());
		}

	}

	#[cfg(test)]
	pub fn attached(&self) -> bool {
		self.lock().port.is_some()
	}

	fn notify(Slots: Vec<Arc<Slot>>) {
		for s in Slots {
			s.call();
		}
	}

	fn slots(Inner: &Inner) -> Vec<Arc<Slot>> {
		Inner.subs.iter().map(|(_, s)| s.clone()).collect()
	}

	pub fn subscribe(self: &Arc<Self>, OnChange: Callback) -> Subscription {

		let slot = Arc::new(Slot(Mutex::new(Some(OnChange))));
		let Id = {
			let mut G = self.lock();
			G.next_sub += 1;
			let Id = G.next_sub;
			G.subs.push((Id, slot.clone()));
			Id
		};
		let Feed = Arc::downgrade(self);
		Subscription::new(move || {
			slot.0.lock().unwrap_or_else(|P| P.into_inner()).take();
			if let Some(Feed) = Feed.upgrade() {
				Feed.lock().subs.retain(|(I, _)| *I != Id);
			}
		})

	}

	fn publish(&self, Icons: Vec<TrayIcon>, Owners: HashMap<IconKey, OwnerRef>) -> bool {

		let Slots = {
			let mut G = self.lock();
			if G.port.is_none() {
				return false;
			}
			if G.published.as_ref().is_some_and(|P| P.snap.icons == Icons && P.owners == Owners) {
				return false;
			}
			G.seq += 1;
			let Generation = G.seq;
			G.published = Some(Published { snap: Arc::new(TraySnapshot { generation: Generation, icons: Icons }), owners: Owners });
			Feed::slots(&G)
		};
		Feed::notify(Slots);
		true

	}

	pub fn attach(self: &Arc<Self>, Port: Arc<dyn HostPort>, Events: Receiver<TrayEvent>, Paths: Box<dyn PathResolver>, Gap: Duration) -> Attachment {

		self.detach();
		let LogOnly = Port.log_only();
		let (QuitTx, QuitRx) = crossbeam_channel::bounded::<()>(0);
		let Epoch = {
			let mut G = self.lock();
			G.epoch = G.epoch.wrapping_add(1);
			G.port = Some(Port.clone());
			G.epoch
		};
		if !LogOnly {
			let Feed = self.clone();
			let (WakeTx, WakeRx) = crossbeam_channel::unbounded::<()>();
			self.lock().wake = Some(WakeTx);
			let Spawned = std::thread::Builder::new().name("fw-tray-feed".into()).spawn(move || run_pump(Feed, Port, Events, WakeRx, QuitRx, Paths, Gap, Epoch));
			match Spawned {
				Ok(Thread) => self.lock().pump = Some(Pump { quit: QuitTx, thread: Some(Thread) }),
				Err(E) => {
					log::warn!("tray feed: the pump thread could not start: {E}");
					let mut G = self.lock();
					G.port = None;
					G.wake = None;
				}
			}
		}
		Attachment { feed: Some(self.clone()), epoch: Epoch }

	}

	pub fn detach(&self) {
		self.detach_if(None);
	}

	fn detach_if(&self, Epoch: Option<u32>) {

		let Pump = {
			let mut G = self.lock();
			if Epoch.is_some_and(|E| E != G.epoch) {
				return;
			}
			G.port = None;
			G.wake = None;
			G.pump.take()
		};
		if let Some(mut P) = Pump {
			drop(P.quit);
			if let Some(T) = P.thread.take() {
				let _ = T.join();
			}
		}
		let Slots = {
			let mut G = self.lock();
			G.published.take().map(|_| Feed::slots(&G))
		};
		if let Some(Slots) = Slots {
			Feed::notify(Slots);
		}

	}

	pub fn deliver_click(&self, Key: IconKey, Click: TrayClick) -> bool {

		let (Epoch, Id) = split_key(Key);
		let (Port, Owner) = {
			let G = self.lock();
			let Owner = G
				.published
				.as_ref()
				.filter(|P| Epoch == G.epoch && P.snap.icons.iter().any(|I| I.key == Key && I.id == Click.id))
				.and_then(|P| P.owners.get(&Key).copied());
			(G.port.clone(), Owner)
		};
		let (Some(Port), Some(Owner)) = (Port, Owner) else { return false };
		let At = Point { x: Click.at.0, y: Click.at.1 };
		let Req = ClickRequest { id: Id, event: host_event(Click.kind), cursor: At, icon_top_left: At, opts: click_options(Click.kind) };
		let Outcome = Port.click(&Req, Owner);
		log::debug!("tray feed: click {:?} -> {:?}", Click.kind, Outcome);
		icon_was_there(Outcome)

	}

	pub fn has_host(&self) -> bool {
		self.lock().port.as_ref().is_some_and(|P| !P.log_only())
	}

	pub fn click_program(&self, TargetExe: &std::path::Path, Kind: ClickKind, At: (i32, i32)) -> bool {

		let Port = self.lock().port.clone();
		let Some(Port) = Port else { return false };
		if Port.log_only() {
			return false;
		}
		Self::click_program_in(&*Port, TargetExe, Kind, At, |Pid| {
			fw_win::tasklist::process_exe_path(Pid).map(|P| P.to_string_lossy().into_owned())
		})

	}

	fn click_program_in(
		Port: &dyn HostPort,
		TargetExe: &std::path::Path,
		Kind: ClickKind,
		At: (i32, i32),
		mut ResolvePath: impl FnMut(u32) -> Option<String>,
	) -> bool {

		let WantFull = normalize_target_path(TargetExe);
		let WantName = TargetExe.file_name().map(|N| N.to_string_lossy().to_lowercase()).unwrap_or_default();
		if WantName.is_empty() {
			return false;
		}
		let Snap = Port.snapshot();
		let mut Candidates: Vec<((u8, bool), IconId, OwnerRef)> = Vec::new();
		for Ic in &Snap.icons {
			if Ic.callback.is_none() || Ic.owner_pid == 0 {
				continue;
			}
			let Resolved = ResolvePath(Ic.owner_pid);
			let Rank = if let Some(ref P) = Resolved {
				if normalize_target_path(std::path::Path::new(P)) == WantFull {
					2
				} else if path_is_program(P, &WantName) {
					1
				} else {
					0
				}
			} else if !Ic.owner_exe.trim().is_empty() && Ic.owner_exe.trim().eq_ignore_ascii_case(&WantName) {
				1
			} else {
				0
			};
			if Rank > 0 {
				Candidates.push(((Rank, !Ic.hidden()), Ic.id, (Ic.hwnd_handle(), Ic.owner_pid)));
			}
		}
		Candidates.sort_by(|A, B| B.0.cmp(&A.0));
		let Pt = Point { x: At.0, y: At.1 };
		let Event = host_event(Kind);
		let Opts = click_options(Kind);
		for (_, Id, Owner) in Candidates {
			let Req = ClickRequest { id: Id, event: Event, cursor: Pt, icon_top_left: Pt, opts: Opts };
			if matches!(Port.click(&Req, Owner), ClickOutcome::Sent(N) if N > 0) {
				return true;
			}
		}
		false

	}

	pub fn report_icon_rects(&self, Rects: &[(IconKey, Rect)]) {

		let (Port, Current) = {
			let G = self.lock();
			(G.port.clone(), G.epoch)
		};
		let Some(Port) = Port else { return };
		let List: Vec<(IconId, wire::Rect)> = Rects
			.iter()
			.filter_map(|(K, R)| {
				let (Epoch, Id) = split_key(*K);
				(Epoch == Current).then(|| (Id, wire_rect(*R)))
			})
			.collect();
		Port.set_icon_rects(&List);

	}

	pub fn report_fallback_rect(&self, rect: Option<Rect>) {

		let Port = self.lock().port.clone();
		if let Some(Port) = Port {
			Port.set_fallback_rect(rect.map(wire_rect));
		}

	}
}

impl Default for Inner {
	fn default() -> Self {
		Inner { port: None, published: None, epoch: 0, seq: 0, subs: Vec::new(), next_sub: 0, pump: None, wake: None, shown: (OWN_BUTTONS, true) }
	}
}

impl Default for Feed {
	fn default() -> Self {
		Feed { inner: Mutex::new(Inner::default()) }
	}
}

pub struct Attachment {
	feed: Option<Arc<Feed>>,
	epoch: u32,
}

impl Drop for Attachment {
	fn drop(&mut self) {
		if let Some(F) = self.feed.take() {
			F.detach_if(Some(self.epoch));
		}
	}
}

fn run_pump(Feed: Arc<Feed>, Port: Arc<dyn HostPort>, Events: Receiver<TrayEvent>, Wake: Receiver<()>, Quit: Receiver<()>, Paths: Box<dyn PathResolver>, Gap: Duration, Epoch: u32) {

	let mut Conv = Converter::new(Paths).with_epoch(Epoch);
	let mut Said = FeedCounts::default();
	let mut Rebuild = |Conv: &mut Converter| {
		let (Buttons, SecurityShown) = Feed.lock().shown;
		Conv.set_shown(Buttons, SecurityShown);
		let Icons = Conv.convert(&Port.snapshot());
		if Conv.counts() != Said {
			Said = Conv.counts();
			let FeedCounts { shown: Shown, with_guid: WithGuid, of_explorer: OfExplorer, left_out: LeftOut } = Said;
			log::info!("tray feed: {Shown} icon(s) not hidden by their programs, {WithGuid} with a GUID, {OfExplorer} of Explorer, {LeftOut} left out as duplicates of the dock's own volume or network button");
		}
		Feed.publish(Icons, Conv.owners());
	};
	Rebuild(&mut Conv);
	loop {
		match Quit.recv_timeout(Gap) {
			Err(RecvTimeoutError::Timeout) => {}
			_ => return,
		}
		crossbeam_channel::select! {
			recv(Quit) -> _ => return,
			recv(Wake) -> _ => {}
			recv(Events) -> msg => {
				if msg.is_err() {
					return;
				}
			}
		}
		while Events.try_recv().is_ok() {}
		while Wake.try_recv().is_ok() {}
		Rebuild(&mut Conv);
	}

}

fn global() -> &'static Arc<Feed> {

	static FEED: std::sync::OnceLock<Arc<Feed>> = std::sync::OnceLock::new();
	FEED.get_or_init(Feed::new)

}

pub fn attach(View: TrayView, Events: Receiver<TrayEvent>) -> Attachment {
	global().attach(Arc::new(View), Events, Box::new(RealPaths), GAP)
}

pub(super) fn set_buttons_shown(Buttons: OwnButtons, SecurityShown: bool) {
	global().set_buttons_shown(Buttons, SecurityShown);
}

pub(super) fn snapshot() -> Option<TraySnapshot> {
	global().snapshot()
}

pub(super) fn subscribe(OnChange: Callback) -> Subscription {
	global().subscribe(OnChange)
}

pub(super) fn deliver_click(Key: IconKey, Click: TrayClick) -> bool {
	global().deliver_click(Key, Click)
}

pub(super) fn has_host() -> bool {
	global().has_host()
}

pub(super) fn click_program(Path: &std::path::Path, Kind: ClickKind, At: (i32, i32)) -> bool {
	global().click_program(Path, Kind, At)
}

fn normalize_target_path(P: &std::path::Path) -> String {

	let s = P.to_string_lossy();
	let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
	s.replace('/', "\\").to_lowercase()

}

pub(super) fn report_icon_rects(Rects: &[(IconKey, Rect)]) {
	global().report_icon_rects(Rects);
}

pub(super) fn report_fallback_rect(rect: Option<Rect>) {
	global().report_fallback_rect(rect);
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_win::trayhost::testkit::{FakeHost, IconSpec};
	use fw_win::tray_wire::WireGuid;
	use std::sync::atomic::{AtomicUsize, Ordering};

	struct Table {
		map: HashMap<u32, String>,
		asked: Arc<AtomicUsize>,
	}

	impl PathResolver for Table {
		fn exe_path(&mut self, Pid: u32) -> Option<String> {

			self.asked.fetch_add(1, Ordering::SeqCst);
			self.map.get(&Pid).cloned()

		}
	}

	fn table(Entries: &[(u32, &str)]) -> (Box<dyn PathResolver>, Arc<AtomicUsize>) {

		let Asked = Arc::new(AtomicUsize::new(0));
		(Box::new(Table { map: Entries.iter().map(|(P, s)| (*P, s.to_string())).collect(), asked: Asked.clone() }), Asked)

	}

	fn pic(W: u32, H: u32, B: u8, G: u8, R: u8, A: u8) -> (u32, u32, Vec<u8>) {
		(W, H, (0..W * H).flat_map(|_| [B, G, R, A]).collect())
	}

	fn spec(Hwnd: u32, Uid: u32, Pid: u32, Exe: &str, Tip: &str) -> IconSpec {
		IconSpec::new(Hwnd, Uid, Pid, Exe, Tip)
	}

	fn convert(Host: &FakeHost, Paths: &[(u32, &str)]) -> Vec<TrayIcon> {
		Converter::new(table(Paths).0).convert(&Host.view.snapshot())
	}

	#[test]
	fn the_identity_is_the_guid_else_the_program_path_and_id() {

		let H = FakeHost::new(false);
		let mut WithGuid = spec(1, 5, 10, "mail.exe", "a");
		WithGuid.guid = Some(WireGuid::from_parts(0x7820AE73, 0x23E3, 0x4229, [0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C]));
		H.add(&WithGuid);
		H.add(&spec(2, 7, 20, "cloud.exe", "b"));
		let Icons = convert(&H, &[(10, "C:\\Apps\\Mail.exe"), (20, "C:\\Apps\\Cloud.EXE")]);
		assert_eq!(Icons[0].id, StableId::from_guid("{7820ae73-23e3-4229-82c1-e41cb67d5b9c}").unwrap());
		assert_eq!(Icons[1].id, StableId::from_program("c:\\apps\\cloud.exe", 7), "the path is resolved, lower-cased by the identity");
		assert_ne!(Icons[0].key, Icons[1].key);

	}

	fn system_spec(Hwnd: u32, Pid: u32, Exe: &str, Kind: own_icons::SystemIcon) -> IconSpec {

		let mut s = spec(Hwnd, 0, Pid, Exe, "tip");
		s.guid = Some(own_icons::system_guid(Kind));
		s

	}

	#[test]
	fn windows_own_volume_and_network_icons_are_left_out_and_a_third_partys_stay() {

		use own_icons::SystemIcon::{Network, Volume};
		let H = FakeHost::new(false);
		H.add(&system_spec(1, 10, "explorer.exe", Volume));
		H.add(&system_spec(2, 10, "explorer.exe", Network));
		H.add(&spec(4, 7, 10, "explorer.exe", "an Explorer icon with no GUID"));
		H.add(&spec(5, 1, 30, "vpn.exe", "a VPN"));
		let Paths = [(10, "C:\\Windows\\explorer.exe"), (30, "C:\\Apps\\vpn.exe")];
		let (TableA, Asked) = table(&Paths);
		let mut c = Converter::new(TableA).with_buttons(OWN_BUTTONS, "C:\\Windows");
		let Icons = c.convert(&H.view.snapshot());
		assert_eq!(c.counts().left_out, 2);
		assert_eq!(Icons.iter().map(|i| i.tip.as_str()).collect::<Vec<_>>(), vec!["an Explorer icon with no GUID", "a VPN"]);
		assert_eq!(H.view.snapshot().icons.len(), 4);
		assert_eq!(Asked.load(Ordering::SeqCst), 2);
		let mut c = Converter::new(table(&Paths).0).with_buttons(OwnButtons { volume: false, network: true, power: false }, "C:\\Windows");
		let Icons = c.convert(&H.view.snapshot());
		assert_eq!((c.counts().left_out, Icons.len()), (1, 3));
		let D = FakeHost::new(false);
		D.add(&system_spec(3, 20, "RtkNGUI64.exe", Volume));
		let mut c = Converter::new(table(&[(20, "C:\\Program Files\\Realtek\\RtkNGUI64.exe")]).0).with_buttons(OWN_BUTTONS, "C:\\Windows");
		assert_eq!((c.convert(&D.view.snapshot()).len(), c.counts().left_out), (1, 0));

	}

	#[test]
	fn the_counts_for_the_log_say_what_the_strip_is_made_of_and_nothing_else() {

		use own_icons::SystemIcon::{Network, Power, Volume};
		let H = FakeHost::new(false);
		H.add(&system_spec(1, 10, "explorer.exe", Volume));
		H.add(&system_spec(2, 10, "Explorer.EXE", Network));
		H.add(&spec(4, 7, 10, "explorer.exe", "no GUID"));
		H.add(&system_spec(3, 20, "RtkNGUI64.exe", Power));
		H.add(&spec(5, 1, 30, "vpn.exe", "a VPN"));
		let Paths = [(10, r"C:\Windows\explorer.exe"), (20, r"C:\Program Files\Realtek\RtkNGUI64.exe"), (30, r"C:\Apps\vpn.exe")];
		let mut c = Converter::new(table(&Paths).0).with_buttons(OWN_BUTTONS, r"C:\Windows");
		c.convert(&H.view.snapshot());
		assert_eq!(c.counts(), FeedCounts { shown: 5, with_guid: 3, of_explorer: 3, left_out: 2 });
		assert_eq!(format!("{:?}", c.counts()), "FeedCounts { shown: 5, with_guid: 3, of_explorer: 3, left_out: 2 }");

	}

	#[test]
	fn an_owner_that_cannot_be_read_keeps_a_system_icon_unless_it_is_called_explorer() {

		use own_icons::SystemIcon::Volume;
		for (Exe, Pid, Kept) in [("somebody.exe", 10, true), ("Explorer.EXE", 11, false), ("", 0, true)] {
			let H = FakeHost::new(false);
			H.add(&system_spec(1, Pid, Exe, Volume));
			let mut c = Converter::new(table(&[]).0).with_buttons(OWN_BUTTONS, "C:\\Windows");
			let Icons = c.convert(&H.view.snapshot());
			assert_eq!(Icons.len() == 1, Kept, "{Exe:?}: only a file name of explorer.exe is taken for Windows' when the path cannot be had");
		}

	}

	#[test]
	fn the_buttons_the_feed_assumes_are_the_ones_the_right_island_draws() {

		let Right = include_str!("right.rs");
		assert!(Right.contains("\"dock-volume\"") && Right.contains("\"dock-network\""));
		assert!(Right.contains("\"dock-battery\""), "the battery button (issue 149)");
		assert_eq!(OWN_BUTTONS, OwnButtons { volume: true, network: true, power: true });
		for Told in ["set_buttons_shown", "Status::Volume", "Status::Network", "Status::Battery", "Status::Security"] {
			assert!(Right.contains(Told), "right.rs tells the feed about {Told}");
		}

	}

	#[test]
	fn without_a_readable_path_the_file_name_stands_in_and_only_then_nothing() {

		let H = FakeHost::new(false);
		H.add(&spec(1, 3, 10, "mail.exe", "a"));
		H.add(&spec(2, 3, 0, "", "b"));
		let Icons = convert(&H, &[]);
		assert_eq!(Icons[0].id, StableId::from_program("mail.exe", 3));
		assert_eq!(Icons[1].id, StableId::from_program("", 3));
		let (Paths, Asked) = table(&[]);
		let mut c = Converter::new(Paths);
		c.convert(&H.view.snapshot());
		assert_eq!(Asked.load(Ordering::SeqCst), 1, "only the owner with a process was looked up");

	}

	#[test]
	fn a_path_is_looked_up_once_per_process_not_once_per_rebuild() {

		let H = FakeHost::new(false);
		H.add(&spec(1, 1, 10, "a.exe", "a"));
		H.add(&spec(2, 2, 10, "a.exe", "b"));
		let (Paths, Asked) = table(&[(10, "C:\\a.exe")]);
		let mut c = Converter::new(Paths);
		for _ in 0..5 {
			c.convert(&H.view.snapshot());
		}
		assert_eq!(Asked.load(Ordering::SeqCst), 1);
		H.delete(spec(1, 1, 10, "a.exe", "").as_ref());
		H.delete(spec(2, 2, 10, "a.exe", "").as_ref());
		c.convert(&H.view.snapshot());
		H.add(&spec(1, 1, 10, "a.exe", "a"));
		c.convert(&H.view.snapshot());
		assert_eq!(Asked.load(Ordering::SeqCst), 2);

	}

	#[test]
	fn pictures_are_rgba_and_the_tip_is_cleaned() {

		let H = FakeHost::new(false);
		let mut s = spec(1, 1, 10, "a.exe", "  Posta \r\n  3   yeni\u{7} ileti ");
		s.picture = Some(pic(2, 2, 10, 20, 30, 255));
		H.add(&s);
		let Icons = convert(&H, &[(10, "C:\\a.exe")]);
		let P = Icons[0].picture.as_ref().expect("a picture");
		assert!(P.is_whole());
		assert_eq!(&P.rgba[..4], &[30, 20, 10, 255], "red first");
		assert_eq!(Icons[0].tip, "Posta\n3 yeni ileti");
		assert_eq!(bgra_to_rgba(&[1, 2, 3, 4, 9]), vec![3, 2, 1, 4], "a stray byte is dropped, not carried");

	}

	#[test]
	fn a_hidden_icon_is_not_in_the_strip_and_comes_back_with_a_new_generation() {

		let H = FakeHost::new(false);
		let A = spec(1, 1, 10, "a.exe", "a");
		H.add(&A);
		H.add(&spec(2, 2, 11, "b.exe", "b"));
		let mut c = Converter::new(table(&[]).0);
		let First = c.convert(&H.view.snapshot());
		assert_eq!(First.len(), 2);
		H.set_hidden(A.as_ref(), true);
		let Hidden = c.convert(&H.view.snapshot());
		assert_eq!(Hidden.iter().map(|i| i.tip.as_str()).collect::<Vec<_>>(), vec!["b"]);
		H.set_hidden(A.as_ref(), false);
		let Back = c.convert(&H.view.snapshot());
		assert_eq!(Back.len(), 2);
		assert_eq!(Back[1].key, First[1].key, "the other icon keeps its key");
		assert_eq!(Back[1].generation, First[1].generation, "and its generation: nothing about it changed");

	}

	#[test]
	fn an_icons_generation_moves_with_its_picture_or_tip_and_with_nothing_else() {

		let H = FakeHost::new(false);
		let mut s = spec(1, 1, 10, "a.exe", "bir");
		s.picture = Some(pic(2, 2, 1, 1, 1, 255));
		H.add(&s);
		let mut c = Converter::new(table(&[]).0);
		let G0 = c.convert(&H.view.snapshot())[0].generation;
		H.balloon(s.as_ref());
		H.set_tip(s.as_ref(), "bir");
		let Same = c.convert(&H.view.snapshot());
		assert_eq!(Same[0].generation, G0);
		H.set_tip(s.as_ref(), "iki");
		let G1 = c.convert(&H.view.snapshot())[0].generation;
		assert_ne!(G1, G0);
		H.set_picture(s.as_ref(), &pic(2, 2, 9, 9, 9, 255));
		let After = c.convert(&H.view.snapshot());
		assert_ne!(After[0].generation, G1);
		assert_eq!(After[0].picture.as_ref().unwrap().rgba[0], 9);
		let Again = c.convert(&H.view.snapshot());
		assert!(Arc::ptr_eq(After[0].picture.as_ref().unwrap(), Again[0].picture.as_ref().unwrap()));

	}

	#[test]
	fn clicks_map_one_to_one_to_the_wire_events() {

		for (K, E) in [
			(ClickKind::Left, HostEvent::LeftClick),
			(ClickKind::LeftDouble, HostEvent::DoubleClick),
			(ClickKind::Right, HostEvent::RightClick),
			(ClickKind::Middle, HostEvent::MiddleClick),
			(ClickKind::KeySelect, HostEvent::KeyboardSelect),
			(ClickKind::KeyContext, HostEvent::ContextMenuKey),
			(ClickKind::HoverIn, HostEvent::HoverIn),
			(ClickKind::HoverMove, HostEvent::HoverMove),
			(ClickKind::HoverOut, HostEvent::HoverOut),
		] {
			assert_eq!(host_event(K), E);
		}
		assert!(click_options(ClickKind::HoverIn).rich_popups);
		assert!(click_options(ClickKind::HoverOut).rich_popups);
		assert!(!click_options(ClickKind::Left).rich_popups);
		assert!(icon_was_there(ClickOutcome::Sent(2)));
		assert!(icon_was_there(ClickOutcome::NoCallback));
		assert!(icon_was_there(ClickOutcome::Failed { sent: 0 }));
		assert!(!icon_was_there(ClickOutcome::UnknownIcon));
		assert!(!icon_was_there(ClickOutcome::OwnerGone));
		assert_eq!(wire_rect(Rect::new(1, 2, 3, 4)), wire::Rect { left: 1, top: 2, right: 3, bottom: 4 });

	}

	const WAIT: Duration = Duration::from_secs(5);

	fn counter(Feed: &Arc<Feed>) -> (Subscription, Receiver<()>) {

		let (Tx, Rx) = crossbeam_channel::unbounded::<()>();
		let Sub = Feed.subscribe(Arc::new(move || {
			let _ = Tx.send(());
		}));
		(Sub, Rx)

	}

	fn attach_fake(Feed: &Arc<Feed>, Host: &FakeHost, Paths: Box<dyn PathResolver>) -> Attachment {
		Feed.attach(Arc::new(Host.view.clone()), Host.events.clone(), Paths, Duration::from_millis(5))
	}

	fn wait_for(Feed: &Arc<Feed>, Rx: &Receiver<()>, IsOk: impl Fn(&Option<TraySnapshot>) -> bool) -> Option<TraySnapshot> {

		let End = std::time::Instant::now() + WAIT;
		loop {
			let s = Feed.snapshot();
			if IsOk(&s) {
				return s;
			}
			assert!(std::time::Instant::now() < End, "the feed never reached the expected state");
			let _ = Rx.recv_timeout(Duration::from_millis(50));
		}

	}

	#[test]
	fn hiding_a_status_button_gives_windows_own_icon_back_to_the_strip() {

		use own_icons::SystemIcon::Volume;
		let H = FakeHost::new(false);
		H.add(&system_spec(1, 10, "explorer.exe", Volume));
		H.add(&spec(2, 0, 20, "SecurityHealthSystray.exe", "Windows Security"));
		let Paths = [(10, "C:\\Windows\\explorer.exe"), (20, "C:\\Windows\\System32\\SecurityHealthSystray.exe")];
		let Feed = Feed::new();
		let (_sub, Rx) = counter(&Feed);
		let _attached = attach_fake(&Feed, &H, table(&Paths).0);
		let Snap = wait_for(&Feed, &Rx, |s| s.is_some());
		assert_eq!(Snap.unwrap().icons.len(), 0, "both icons duplicate a drawn button");
		Feed.set_buttons_shown(OwnButtons { volume: false, network: true, power: true }, false);
		let Snap = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 2));
		assert_eq!(Snap.unwrap().icons.len(), 2, "the hidden buttons' icons are back");
		Feed.set_buttons_shown(OWN_BUTTONS, true);
		let Snap = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.is_empty()));
		assert!(Snap.unwrap().icons.is_empty());

	}

	#[test]
	fn with_no_host_attached_there_is_no_snapshot_and_no_click_goes_anywhere() {

		let Feed = Feed::new();
		assert!(Feed.snapshot().is_none());
		assert!(!Feed.attached());
		let Id = StableId::from_program("x", 1);
		assert!(!Feed.deliver_click(1, TrayClick { kind: ClickKind::Left, at: (0, 0), id: Id }));
		Feed.report_icon_rects(&[(1, Rect::new(0, 0, 1, 1))]);

	}

	#[test]
	fn attaching_publishes_what_is_there_and_tells_subscribers_then_follows_changes() {

		let Feed = Feed::new();
		let (_sub, Rx) = counter(&Feed);
		let Host = FakeHost::new(false);
		let A = spec(1, 1, 10, "a.exe", "bir");
		Host.add(&A);
		let Att = attach_fake(&Feed, &Host, table(&[(10, "C:\\a.exe")]).0);
		let Snap = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 1)).unwrap();
		assert_eq!(Snap.icons[0].tip, "bir");
		let G0 = Snap.generation;
		Host.set_tip(A.as_ref(), "iki");
		let Snap = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons[0].tip == "iki")).unwrap();
		assert!(Snap.generation > G0);
		Host.add(&spec(2, 2, 11, "b.exe", "uc"));
		let Snap = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 2)).unwrap();
		assert_eq!(Snap.icons[1].tip, "uc");
		drop(Att);
		assert!(Feed.snapshot().is_none(), "the host stopped: the snapshot is gone");
		assert!(!Feed.attached());

	}

	#[test]
	fn detaching_tells_the_subscribers_once_and_a_dropped_subscription_hears_nothing() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		Host.add(&spec(1, 1, 10, "a.exe", "a"));
		let (Sub, Rx) = counter(&Feed);
		let (_other, Rx2) = counter(&Feed);
		let Att = attach_fake(&Feed, &Host, table(&[]).0);
		wait_for(&Feed, &Rx2, |s| s.is_some());
		while Rx.try_recv().is_ok() {}
		while Rx2.try_recv().is_ok() {}
		drop(Sub);
		drop(Att);
		assert!(Rx.try_recv().is_err(), "silent after its handle is dropped");
		assert_eq!(Rx2.try_iter().count(), 1, "the other subscriber was told the snapshot is gone, once");
		Feed.detach();
		assert!(Rx2.try_recv().is_err());

	}

	#[test]
	fn a_change_the_strip_does_not_draw_wakes_nobody() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		let A = spec(1, 1, 10, "a.exe", "a");
		Host.add(&A);
		let (_sub, Rx) = counter(&Feed);
		let _att = attach_fake(&Feed, &Host, table(&[]).0);
		wait_for(&Feed, &Rx, |s| s.is_some());
		std::thread::sleep(Duration::from_millis(60));
		while Rx.try_recv().is_ok() {}
		Host.balloon(A.as_ref());
		Host.balloon(A.as_ref());
		Host.set_tip(A.as_ref(), "marker");
		wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons[0].tip == "marker"));
		assert!(Rx.try_iter().count() <= 1, "the balloons alone woke nobody; the tip change woke at most once");

	}

	#[test]
	fn a_burst_of_changes_wakes_the_interface_at_most_once_per_gap_and_the_last_change_is_always_seen() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		let A = spec(1, 1, 10, "a.exe", "0");
		Host.add(&A);
		let (_sub, Rx) = counter(&Feed);
		let Stamps: Arc<Mutex<Vec<std::time::Instant>>> = Arc::default();
		let Log = Stamps.clone();
		let _stamp = Feed.subscribe(Arc::new(move || Log.lock().unwrap().push(std::time::Instant::now())));
		let Gap = Duration::from_millis(40);
		let _att = Feed.attach(Arc::new(Host.view.clone()), Host.events.clone(), table(&[]).0, Gap);
		wait_for(&Feed, &Rx, |s| s.is_some());
		let Begun = std::time::Instant::now();
		for N in 1..=100 {
			Host.set_tip(A.as_ref(), &N.to_string());
			std::thread::sleep(Duration::from_millis(2));
		}
		wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons[0].tip == "100"));
		let Stamps = Stamps.lock().unwrap().clone();
		assert!(Stamps.len() >= 2, "the burst was seen");
		for W in Stamps.windows(2) {
			assert!(W[1] - W[0] + Duration::from_millis(2) >= Gap, "two rebuilds {:?} apart, the gap is {Gap:?}", W[1] - W[0]);
		}
		let Span = Begun.elapsed();
		let Most = (Span.as_millis() / Gap.as_millis()) as usize + 3;
		assert!(Stamps.len() <= Most, "{} wake-ups in {Span:?} for 100 changes (at most {Most} at one per {Gap:?})", Stamps.len());

	}

	#[test]
	fn a_log_only_host_is_attached_but_gives_no_snapshot() {

		let Feed = Feed::new();
		let Host = FakeHost::new(true);
		let Att = attach_fake(&Feed, &Host, table(&[]).0);
		assert!(Feed.attached());
		assert!(Feed.snapshot().is_none());
		assert!(!Feed.deliver_click(1, TrayClick { kind: ClickKind::Left, at: (0, 0), id: StableId::from_program("x", 1) }));
		drop(Att);
		assert!(!Feed.attached());

	}

	#[test]
	fn a_click_reaches_the_owner_only_with_the_right_key_and_identity() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		Host.add(&spec(0x40, 7, 50, "a.exe", "a"));
		Host.add(&spec(0x41, 8, 51, "b.exe", "b"));
		let (_sub, Rx) = counter(&Feed);
		let _att = attach_fake(&Feed, &Host, table(&[(50, "C:\\a.exe"), (51, "C:\\b.exe")]).0);
		let Snap = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 2)).unwrap();
		let (A, B) = (&Snap.icons[0], &Snap.icons[1]);
		assert!(!Feed.deliver_click(A.key, TrayClick { kind: ClickKind::Left, at: (5, 6), id: B.id.clone() }));
		assert!(!Feed.deliver_click(9999, TrayClick { kind: ClickKind::Left, at: (5, 6), id: A.id.clone() }));
		assert!(Host.sent().is_empty());
		assert!(Feed.deliver_click(A.key, TrayClick { kind: ClickKind::Left, at: (5, 6), id: A.id.clone() }));
		let Sent = Host.sent();
		assert_eq!(Sent.len(), 2);
		assert!(Sent.iter().all(|s| s.0 == 0x40 && s.1 == 0x8005 && s.2 == 7), "to the owner of the first icon, with its id: {Sent:?}");

	}

	#[test]
	fn a_click_after_the_owner_changed_under_the_same_icon_is_refused() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		let mut A = spec(0x40, 7, 50, "a.exe", "tip");
		A.guid = Some(WireGuid::from_parts(1, 2, 3, [4; 8]));
		Host.add(&A);
		Feed.lock().port = Some(Arc::new(Host.view.clone()));
		let mut Conv = Converter::new(table(&[]).0);
		let Icons = Conv.convert(&Host.view.snapshot());
		assert!(Feed.publish(Icons.clone(), Conv.owners()));
		let mut B = spec(0x80, 7, 60, "b.exe", "tip");
		B.guid = A.guid;
		Host.add(&B);
		assert_eq!(Host.view.snapshot().icons.len(), 1);
		let I = &Icons[0];
		assert!(!Feed.deliver_click(I.key, TrayClick { kind: ClickKind::Left, at: (1, 2), id: I.id.clone() }), "the user clicked A's picture");
		assert!(Host.sent().is_empty(), "nothing went to B: {:?}", Host.sent());

	}

	#[test]
	fn a_click_on_an_icon_whose_owner_is_gone_is_false_and_sends_nothing() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		Host.add(&spec(0x40, 7, 50, "a.exe", "a"));
		let (_sub, Rx) = counter(&Feed);
		let _att = attach_fake(&Feed, &Host, table(&[]).0);
		let Snap = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 1)).unwrap();
		Host.owners.remove_window(0x40);
		let I = &Snap.icons[0];
		assert!(!Feed.deliver_click(I.key, TrayClick { kind: ClickKind::Right, at: (0, 0), id: I.id.clone() }));
		assert!(Host.sent().is_empty());

	}

	#[test]
	fn a_click_from_the_keyboard_is_anchored_at_the_icons_corner() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		let mut s = spec(0x40, 7, 50, "a.exe", "a");
		s.version = fw_win::tray_wire::IconVersion::V4;
		Host.add(&s);
		let (_sub, Rx) = counter(&Feed);
		let _att = attach_fake(&Feed, &Host, table(&[]).0);
		let Snap = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 1)).unwrap();
		let I = &Snap.icons[0];
		assert!(Feed.deliver_click(I.key, TrayClick { kind: ClickKind::KeySelect, at: (490, 590), id: I.id.clone() }));
		assert_eq!(Host.sent()[0].2, (590usize << 16) | 490);

	}

	#[test]
	fn rectangles_reach_the_host_for_icons_it_holds() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		Host.add(&spec(0x40, 7, 50, "a.exe", "a"));
		let (_sub, Rx) = counter(&Feed);
		let _att = attach_fake(&Feed, &Host, table(&[]).0);
		let Snap = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 1)).unwrap();
		let Key = Snap.icons[0].key;
		Feed.report_icon_rects(&[(Key, Rect::new(10, 20, 34, 44)), (4242, Rect::new(0, 0, 1, 1))]);
		assert_eq!(Host.rects(), vec![(10, 20, 34, 44)]);

	}

	#[test]
	fn a_second_attach_replaces_the_first() {

		let Feed = Feed::new();
		let First = FakeHost::new(false);
		First.add(&spec(1, 1, 10, "a.exe", "one"));
		let Second = FakeHost::new(false);
		Second.add(&spec(2, 2, 11, "b.exe", "two"));
		let (_sub, Rx) = counter(&Feed);
		let A1 = attach_fake(&Feed, &First, table(&[]).0);
		wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons[0].tip == "one"));
		let A2 = attach_fake(&Feed, &Second, table(&[]).0);
		wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons[0].tip == "two"));
		drop(A1);
		assert!(Feed.attached());
		assert_eq!(Feed.snapshot().expect("the second host's snapshot stays").icons[0].tip, "two");
		drop(A2);
		assert!(!Feed.attached());
		assert!(Feed.snapshot().is_none());

	}

	#[test]
	fn a_restarted_host_never_reuses_a_key_of_an_earlier_one() {

		let Feed = Feed::new();
		let (_sub, Rx) = counter(&Feed);
		let First = FakeHost::new(false);
		First.add(&spec(1, 1, 10, "a.exe", "one"));
		let att = attach_fake(&Feed, &First, table(&[]).0);
		let Old = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 1)).unwrap().icons.remove(0);
		drop(att);
		let Second = FakeHost::new(false);
		Second.add(&spec(1, 1, 10, "a.exe", "one"));
		let _att = attach_fake(&Feed, &Second, table(&[]).0);
		let New = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 1)).unwrap().icons.remove(0);
		assert_ne!(Old.key, New.key, "a strip that caches by key and generation would show the old picture");
		assert_eq!(Old.id, New.id, "(the identity is the same program: the order file still applies)");
		assert!(!Feed.deliver_click(Old.key, TrayClick { kind: ClickKind::Left, at: (0, 0), id: Old.id.clone() }));
		Feed.report_icon_rects(&[(Old.key, Rect::new(1, 2, 3, 4))]);
		assert!(Second.sent().is_empty());
		assert!(Second.rects().is_empty());
		assert!(Feed.deliver_click(New.key, TrayClick { kind: ClickKind::Left, at: (0, 0), id: New.id.clone() }));
		Feed.report_icon_rects(&[(New.key, Rect::new(1, 2, 3, 4))]);
		assert_eq!(Second.rects(), vec![(1, 2, 3, 4)]);

	}

	#[test]
	fn an_owner_that_changes_under_the_same_icon_is_a_change_of_the_snapshot_and_clicks_then_go_to_the_new_owner() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		let mut A = spec(0x40, 7, 50, "a.exe", "tip");
		A.guid = Some(WireGuid::from_parts(1, 2, 3, [4; 8]));
		Host.add(&A);
		let (_sub, Rx) = counter(&Feed);
		let _att = attach_fake(&Feed, &Host, table(&[]).0);
		let First = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.icons.len() == 1)).unwrap();
		let mut B = spec(0x80, 7, 60, "b.exe", "tip");
		B.guid = A.guid;
		Host.add(&B);
		let G0 = First.generation;
		let Second = wait_for(&Feed, &Rx, |s| s.as_ref().is_some_and(|s| s.generation > G0)).unwrap();
		assert_eq!(Second.icons, First.icons, "nothing the strip draws differs");
		let I = &Second.icons[0];
		assert!(Feed.deliver_click(I.key, TrayClick { kind: ClickKind::Left, at: (1, 2), id: I.id.clone() }));
		assert!(Host.sent().iter().all(|m| m.0 == 0x80), "to the owner of the snapshot that was drawn last: {:?}", Host.sent());

	}

	struct Flaky {
		fail: usize,
		path: Option<String>,
		asked: Arc<AtomicUsize>,
	}

	impl PathResolver for Flaky {
		fn exe_path(&mut self, _pid: u32) -> Option<String> {

			let N = self.asked.fetch_add(1, Ordering::SeqCst);
			if N < self.fail { None } else { self.path.clone() }

		}
	}

	fn flaky(Fail: usize, Path: Option<&str>) -> (Box<dyn PathResolver>, Arc<AtomicUsize>) {

		let Asked = Arc::new(AtomicUsize::new(0));
		(Box::new(Flaky { fail: Fail, path: Path.map(str::to_string), asked: Asked.clone() }), Asked)

	}

	#[test]
	fn a_path_is_the_programs_only_if_its_file_name_is_the_one_the_host_recorded() {

		assert!(path_is_program(r"C:\Apps\Mail.exe", "mail.exe"));
		assert!(path_is_program("C:/Apps/MAIL.EXE", "Mail.exe"));
		assert!(path_is_program(r"C:\Apps\Anything.exe", ""), "no recorded name: nothing to compare");
		assert!(!path_is_program(r"C:\Apps\Other.exe", "mail.exe"));
		assert!(!path_is_program(r"C:\Apps\xmail.exe", "mail.exe"), "a longer name is not the name");

	}

	#[test]
	fn a_process_number_reused_by_another_program_does_not_lend_its_path() {

		let H = FakeHost::new(false);
		H.add(&spec(1, 3, 10, "mail.exe", "a"));
		let (Paths, Asked) = table(&[(10, r"C:\Apps\Other.exe")]);
		let mut c = Converter::new(Paths);
		for _ in 0..4 {
			let Icons = c.convert(&H.view.snapshot());
			assert_eq!(Icons[0].id, StableId::from_program("mail.exe", 3), "the recorded file name stands in");
		}
		assert_eq!(Asked.load(Ordering::SeqCst), 1, "a path that belongs to another program is not asked for again");

	}

	#[test]
	fn a_path_that_could_not_be_read_is_tried_again_a_few_times_and_then_left() {

		let H = FakeHost::new(false);
		H.add(&spec(1, 3, 10, "mail.exe", "a"));
		let (Paths, Asked) = flaky(1, Some(r"C:\Apps\Mail.exe"));
		let mut c = Converter::new(Paths);
		assert_eq!(c.convert(&H.view.snapshot())[0].id, StableId::from_program("mail.exe", 3));
		assert_eq!(c.convert(&H.view.snapshot())[0].id, StableId::from_program(r"c:\apps\mail.exe", 3));
		c.convert(&H.view.snapshot());
		assert_eq!(Asked.load(Ordering::SeqCst), 2, "a path that was read is kept");
		let (Paths, Asked) = flaky(usize::MAX, None);
		let mut c = Converter::new(Paths);
		for _ in 0..(3u8 as usize + 5) {
			c.convert(&H.view.snapshot());
		}
		assert_eq!(Asked.load(Ordering::SeqCst), 3u8 as usize);

	}

	#[test]
	fn keys_carry_the_attach_number_in_their_upper_half() {

		let K = compose_key(3, IconId(9)).unwrap();
		assert_eq!(split_key(K), (3, IconId(9)));
		assert_ne!(compose_key(1, IconId(1)), compose_key(2, IconId(1)));
		assert_eq!(compose_key(0, IconId(5)), Some(5), "a converter that was given no number makes the host's own");
		assert_eq!(compose_key(1, IconId(u64::from(u32::MAX) + 1)), None);

	}

	type Threads = Arc<Mutex<Vec<(std::thread::ThreadId, Option<String>)>>>;

	struct OnThread {
		threads: Threads,
	}

	impl PathResolver for OnThread {
		fn exe_path(&mut self, _pid: u32) -> Option<String> {

			let T = std::thread::current();
			self.threads.lock().unwrap().push((T.id(), T.name().map(str::to_string)));
			Some("C:\\a.exe".into())

		}
	}

	#[test]
	fn the_pump_does_its_work_off_the_interface_thread() {

		let Feed = Feed::new();
		let Host = FakeHost::new(false);
		Host.add(&spec(1, 1, 10, "a.exe", "a"));
		Host.add(&spec(2, 2, 11, "a.exe", "b"));
		let Threads = Arc::new(Mutex::new(Vec::new()));
		let (_sub, Rx) = counter(&Feed);
		let _att = attach_fake(&Feed, &Host, Box::new(OnThread { threads: Threads.clone() }));
		wait_for(&Feed, &Rx, |s| s.is_some());
		let Before = Threads.lock().unwrap().len();
		assert!(Before >= 2, "the lookups were made");
		for _ in 0..100 {
			let _ = Feed.snapshot();
		}
		let I = Feed.snapshot().unwrap().icons.remove(0);
		Feed.deliver_click(I.key, TrayClick { kind: ClickKind::Left, at: (0, 0), id: I.id.clone() });
		Feed.report_icon_rects(&[(I.key, Rect::new(0, 0, 1, 1))]);
		let Seen = Threads.lock().unwrap().clone();
		assert_eq!(Seen.len(), Before, "no lookup on the caller's thread");
		let Me = std::thread::current().id();
		assert!(Seen.iter().all(|(id, name)| *id != Me && name.as_deref() == Some("fw-tray-feed")), "{Seen:?}");

	}

	#[test]
	fn click_program_matches_guid_and_hwnd_icons_skips_dead_owners_and_requires_sent_messages() {

		let H = FakeHost::new(false);
		let mut GuidQq = spec(0x100, 1, 10, "QQ.exe", "QQ");
		GuidQq.guid = Some(WireGuid::from_parts(0x11223344, 0x5566, 0x7788, [1, 2, 3, 4, 5, 6, 7, 8]));
		H.add(&GuidQq);
		H.owners.add_window(0x100, 10);

		H.add(&spec(0x200, 1, 20, "Weixin.exe", "old"));
		H.owners.remove_window(0x200);
		H.add(&spec(0x201, 2, 21, "Weixin.exe", "live"));
		H.owners.add_window(0x201, 21);

		H.add(&spec(0x300, 1, 30, "chrome.exe", "Chrome"));
		H.owners.add_window(0x300, 30);

		let Paths: HashMap<u32, String> = HashMap::from([
			(10, r"C:\Program Files\Tencent\QQNT\QQ.exe".into()),
			(20, r"C:\Program Files\Tencent\Weixin\Weixin.exe".into()),
			(30, r"C:\Program Files\Google\Chrome\Application\chrome.exe".into()),
		]);

		assert!(Feed::click_program_in(&H.view, std::path::Path::new(r"C:\Program Files\Tencent\QQNT\QQ.exe"), ClickKind::Left, (320, 900), |pid| Paths.get(&pid).cloned()));
		assert!(H.owners.sent().iter().any(|s| s.0 == 0x100));

		assert!(Feed::click_program_in(&H.view, std::path::Path::new(r"C:\Program Files\Tencent\Weixin\Weixin.exe"), ClickKind::Left, (400, 900), |pid| Paths.get(&pid).cloned()));
		assert!(H.owners.sent().iter().any(|s| s.0 == 0x201));
		assert!(!H.owners.sent().iter().any(|s| s.0 == 0x300), "unrelated app icon was not clicked");

		assert!(!Feed::click_program_in(&H.view, std::path::Path::new(r"C:\Apps\Other.exe"), ClickKind::Left, (0, 0), |pid| Paths.get(&pid).cloned()));

	}

	fn code() -> String {

		let Src = include_str!("tray_feed.rs");
		Src.split("#[cfg(test)]
mod tests").next().unwrap_or(Src).lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")

	}

	#[test]
	fn no_log_line_prints_a_tip_a_name_or_a_path_and_no_window_function_is_called() {

		let code = code();
		let mut Statements = 0;
		for Stmt in code.split("log::").skip(1) {
			Statements += 1;
			let Line = Stmt.split(");").next().unwrap_or("");
			for Banned in ["tip", "title", "name", "path", "exe", "text", "snapshot", "icons", "picture"] {
				assert!(!Line.contains(Banned), "a log line mentions `{Banned}`: {Line}");
			}
			let Args: Vec<&str> = Line.splitn(3, '"').collect();
			let Printed = Args.get(2).map_or("", |A| A.trim().trim_start_matches(',').trim());
			assert!(["", "Click.kind, Outcome"].contains(&Printed), "a log line prints `{Printed}`: {Line}");
			let Placeholders: Vec<&str> = Args.get(1).map_or(vec![], |F| F.split('{').skip(1).filter_map(|P| P.split('}').next()).collect());
			assert!(Placeholders.iter().all(|P| ["", ":?", "e", "E", "shown", "Shown", "WithGuid", "OfExplorer", "LeftOut"].contains(P)), "a log line has {Placeholders:?}: {Line}");
		}
		assert!(Statements >= 2, "the scan found the log lines");
		for Banned in ["CreateWindow", "SendMessage", "PostMessage", "SetWindowPos", "ShowWindow", "windows::", "TrayHost::start"] {
			assert!(!code.contains(Banned), "{Banned}");
		}

	}
}
