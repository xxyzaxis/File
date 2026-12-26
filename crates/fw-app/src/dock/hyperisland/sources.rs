use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::StreamExt as _;
use gpui::*;
use fw_win::dock::hyperisland::{Activity, LockKey, TransferState, pipe};
use fw_win::sysstatus::bluetooth::Device;
use fw_win::sysstatus::power::BatterySnapshot;
use fw_win::shellhost::appcmd::{Shell, shell_now};
use fw_win::sysstatus::media::{self, Artwork, MediaSession, MediaSnapshot, Timeline, Transport};
use fw_win::dock::icons::icon_bgra_chain;
use fw_win::dock::model::IconSource;
use fw_win::sysstatus::{Subscription, audio, bluetooth, hyperwatch, power};

use super::Event;

pub const USER_WINDOW_MS: u64 = 600;

pub fn user_caused(LastKeyMs: Option<u64>, NowMs: u64) -> bool {
	LastKeyMs.is_some_and(|K| NowMs >= K && NowMs - K <= USER_WINDOW_MS)
}

fn clock_ms() -> u64 {

	static START: OnceLock<Instant> = OnceLock::new();
	START.get_or_init(Instant::now).elapsed().as_millis() as u64

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserChange {
	Key,
	Dock,
}

static LAST_KEY: AtomicU64 = AtomicU64::new(0);

static LAST_DOCK: AtomicU64 = AtomicU64::new(0);

pub fn note_user_change() {
	LAST_DOCK.store(clock_ms() + 1, Ordering::Relaxed);
}

fn note_key() {
	LAST_KEY.store(clock_ms() + 1, Ordering::Relaxed);
}

fn stored_time(Value: u64) -> Option<u64> {
	match Value {
		0 => None,
		T => Some(T - 1),
	}
}

fn last_key() -> Option<u64> {
	stored_time(LAST_KEY.load(Ordering::Relaxed))
}

fn last_change(NowMs: u64) -> Option<UserChange> {

	let Key = last_key().filter(|T| user_caused(Some(*T), NowMs));
	let Dock = stored_time(LAST_DOCK.load(Ordering::Relaxed)).filter(|T| user_caused(Some(*T), NowMs));
	match (Key, Dock) {
		(Some(K), Some(D)) if D >= K => Some(UserChange::Dock),
		(Some(_), _) => Some(UserChange::Key),
		(None, Some(_)) => Some(UserChange::Dock),
		(None, None) => None,
	}

}

pub fn volume_alert(Change: Option<UserChange>, shell: Shell) -> bool {
	match Change {
		Some(UserChange::Dock) => true,
		Some(UserChange::Key) => shell == Shell::Nobody,
		None => false,
	}
}

pub fn brightness_changed(Before: Option<u32>, Now: u32) -> bool {
	Before.is_some_and(|B| B != Now)
}

pub fn brightness_alert(shell: Shell) -> bool {
	shell == Shell::Nobody
}

pub fn music_alert(Before: Option<&(String, String, bool)>, Now: &MediaSession, UserKey: bool) -> Option<Activity> {

	let B = Before?;
	if Now.title.is_empty() {
		return None;
	}
	let NewTrack = B.0 != Now.title || B.1 != Now.artist;
	let Toggled = B.2 != Now.playing && UserKey;
	(NewTrack || Toggled).then(|| music_of(Now))

}

pub fn music_of(Now: &MediaSession) -> Activity {

	let Title = if Now.title.is_empty() { Now.app.clone() } else { Now.title.clone() };
	Activity::Music { title: Title, artist: Now.artist.clone(), app: Now.app.clone(), playing: Now.playing }

}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
	pub can_previous: bool,
	pub can_next: bool,
	pub can_toggle: bool,
	pub app: String,
	pub aumid: String,
	pub sources: usize,
	pub source: usize,
	pub can_seek: bool,
	pub playing: bool,
	pub timeline: Option<Timeline>,
}

pub fn player_of(S: &MediaSession, Snap: &MediaSnapshot) -> Player {
	Player {
		app: S.app.clone(),
		aumid: Snap.aumid.clone(),
		sources: Snap.sources,
		source: Snap.source,
		can_previous: S.can_previous,
		can_next: S.can_next,
		can_toggle: S.can_toggle,
		can_seek: S.can_seek,
		playing: S.playing,
		timeline: Snap.timeline,
	}
}

static APP_ICON: std::sync::Mutex<Option<(String, Option<std::sync::Arc<Artwork>>)>> = std::sync::Mutex::new(None);

pub fn app_icon(Aumid: &str) -> Option<std::sync::Arc<Artwork>> {
	APP_ICON.lock().unwrap_or_else(|E| E.into_inner()).as_ref().filter(|(Id, _)| Id == Aumid).and_then(|(_, A)| A.clone())
}

fn keep_app_icon(Aumid: &str, Tx: &UnboundedSender<Event>) {

	let mut Kept = APP_ICON.lock().unwrap_or_else(|E| E.into_inner());
	if Kept.as_ref().is_some_and(|(Id, _)| Id == Aumid) {
		return;
	}
	*Kept = Some((Aumid.to_string(), None));
	drop(Kept);
	static NEXT: AtomicU64 = AtomicU64::new(1);
	let (Aumid, Tx) = (Aumid.to_string(), Tx.clone());
	let Spawned = std::thread::Builder::new().name("fw-hypericon".into()).spawn(move || {
		let Ok(Icon) = icon_bgra_chain(&[IconSource::Packaged(Aumid.clone())], 32u32) else { return };
		let Art = std::sync::Arc::new(Artwork { size: 32u32, bgra: Icon.data, id: NEXT.fetch_add(1, Ordering::Relaxed) });
		if let Some(Kept) = APP_ICON.lock().unwrap_or_else(|E| E.into_inner()).as_mut().filter(|(Id, _)| *Id == Aumid) {
			Kept.1 = Some(Art);
			let _ = Tx.unbounded_send(Event::Cover);
		}
	});
	if let Err(E) = Spawned {
		log::warn!("hyperisland: the player's icon was not read: {E}");
	}

}

pub fn open_player() {

	let Some(P) = player().filter(|P| !P.aumid.is_empty()) else { return };
	let Spawned = std::thread::Builder::new().name("fw-hyperopen".into()).spawn(move || media::open_player(&P.aumid));
	if let Err(E) = Spawned {
		log::warn!("hyperisland: the player was not opened: {E}");
	}

}

pub fn sought(Ms: u64) {
	if let Some(T) = PLAYER.lock().unwrap_or_else(|E| E.into_inner()).as_mut().and_then(|P| P.timeline.as_mut()) {
		T.position_ms = Ms.min(T.duration_ms);
		T.at = Instant::now();
	}
}

static PLAYER: std::sync::Mutex<Option<Player>> = std::sync::Mutex::new(None);

pub fn player() -> Option<Player> {
	PLAYER.lock().unwrap_or_else(|E| E.into_inner()).clone()
}

fn keep_player(P: Option<Player>) {
	*PLAYER.lock().unwrap_or_else(|E| E.into_inner()) = P;
}

static LOCK_KEYS: AtomicBool = AtomicBool::new(false);

pub fn set_lock_keys(On: bool) {
	LOCK_KEYS.store(On, Ordering::Relaxed);
}

const LOCK_LOOKS_MS: [u64; 2] = [40, 120];

fn tell_lock(Vk: u16, Tx: UnboundedSender<Event>) {

	let Some(Key) = LockKey::of(Vk) else { return };
	let Spawned = std::thread::Builder::new().name("fw-hyperlock".into()).spawn(move || {
		let mut Told = None;
		for Wait in LOCK_LOOKS_MS {
			std::thread::sleep(std::time::Duration::from_millis(Wait));
			let On = hyperwatch::lock_on(Vk);
			if Told != Some(On) {
				Told = Some(On);
				let _ = Tx.unbounded_send(Event::Push(Activity::LockKey { key: Key, on: On }));
			}
		}
	});
	if let Err(E) = Spawned {
		log::warn!("hyperisland: the lock key was not read: {E}");
	}

}

pub const LOW_AT: [u8; 2] = [20, 10];

pub fn headset_connected(Before: &[Device], Now: &[Device]) -> Vec<Device> {

	let Same = |A: &Device, B: &Device| match (&A.address, &B.address) {
		(Some(X), Some(Y)) => X == Y,
		_ => A.name == B.name,
	};
	Now.iter().filter(|D| D.connected && D.audio && !Before.iter().any(|B| B.connected && Same(B, D))).cloned().collect()

}

pub fn power_alert(Before: Option<BatterySnapshot>, Now: BatterySnapshot) -> Option<Activity> {

	let B = Before?;
	if !Now.present || !B.present {
		return None;
	}
	if B.on_ac != Now.on_ac {
		return Some(Activity::Power { plugged: Now.on_ac, percent: Now.percent, low: false });
	}
	let (Some(Was), Some(Is)) = (B.percent, Now.percent) else { return None };
	(!Now.on_ac && LOW_AT.iter().any(|&At| Was > At && Is <= At)).then_some(Activity::Power { plugged: false, percent: Some(Is), low: true })

}

static COVER: std::sync::Mutex<Option<(String, std::sync::Arc<Artwork>)>> = std::sync::Mutex::new(None);

pub fn cover_for(Title: &str) -> Option<std::sync::Arc<Artwork>> {
	COVER.lock().unwrap_or_else(|E| E.into_inner()).as_ref().filter(|(T, _)| T == Title).map(|(_, A)| A.clone())
}

fn keep_cover(Now: &MediaSession) -> bool {

	let New = Now.artwork.clone().map(|A| (Now.title.clone(), A));
	let mut C = COVER.lock().unwrap_or_else(|E| E.into_inner());
	let Key = |X: &Option<(String, std::sync::Arc<Artwork>)>| X.as_ref().map(|(T, A)| (T.clone(), A.id));
	let Changed = Key(&C) != Key(&New);
	*C = New;
	Changed

}

pub const TRANSFER_AFTER_MS: u64 = 1200;

#[derive(Debug, Default)]
pub struct TransferWatch {
	seen: Option<(u64, u64)>,
	shown: Option<(u64, String)>,
}

pub fn transfer_news(
	W: &mut TransferWatch,
	Running: Option<(u64, String, Option<u32>)>,
	Phase: impl Fn(u64) -> Option<crate::status_center::OpPhase>,
	NowMs: u64,
) -> Vec<Event> {

	use crate::status_center::OpPhase;
	let mut Out = Vec::new();
	let Newest = Running.as_ref().map(|R| R.0);
	if let Some((Id, Title)) = W.shown.clone()
		&& Newest != Some(Id)
	{
		W.shown = None;
		match Phase(Id) {
			Some(OpPhase::Done) => Out.push(Event::Push(Activity::Transfer { title: Title, fraction: Some(1.0), state: TransferState::Done })),
			Some(OpPhase::Failed(Why)) => Out.push(Event::Push(Activity::Transfer { title: Title, fraction: None, state: TransferState::Failed(Why) })),
			_ => {}
		}
	} else if let Some((Id, _)) = W.seen
		&& Newest != Some(Id)
		&& let Some(OpPhase::Failed(Why)) = Phase(Id)
	{
		Out.push(Event::Push(Activity::Transfer { title: crate::t!("İşlem başarısız oldu").to_string(), fraction: None, state: TransferState::Failed(Why) }));
	}
	match Running {
		Some((Id, Title, Pct)) => {
			let First = match W.seen {
				Some((S, At)) if S == Id => At,
				_ => {
					W.seen = Some((Id, NowMs));
					NowMs
				}
			};
			if NowMs.saturating_sub(First) >= TRANSFER_AFTER_MS {
				W.shown = Some((Id, Title.clone()));
				Out.push(Event::Update(Activity::Transfer { title: Title, fraction: Pct.map(|P| P.min(100) as f32 / 100.0), state: TransferState::Running }));
			}
		}
		None => W.seen = None,
	}
	Out

}

pub struct Sources {
	_pipe: Option<pipe::Server>,
	_notices: Task<()>,
	_ops: Option<gpui::Subscription>,
	_audio: Subscription,
	_watch: Subscription,
	_power: Subscription,
	_bluetooth: Subscription,
	media: media::Media,
	_pump: Task<()>,
}

impl Sources {
	pub fn next_source(&self) {
		self.media.next_source();
	}

	pub fn seek(&self, Ms: u64) {
		self.media.seek(Ms);
	}

	pub fn transport(&self, T: Transport) {
		self.media.transport(T);
	}
}

pub fn push(A: Activity, Cx: &mut App) {
	super::apply(Event::Push(A), Cx);
}

pub fn start(Cx: &mut App) -> Sources {

	let (mut Post, mut Notices) = futures::channel::mpsc::channel(4);
	let Server = pipe::serve(move |Request| {
		let _ = Post.try_send(Request);
	});
	let Notices = Cx.spawn(async move |Cx| {
		while let Some(Request) = Notices.next().await {
			Cx.update(|Cx| super::refresh_with_notice(Some(Request), Cx));
		}
	});
	let (Tx, mut Rx) = unbounded::<Event>();
	let AudioTx: UnboundedSender<Event> = Tx.clone();
	let Last = std::sync::Mutex::new(None::<(f32, bool)>);
	let AudioSub = audio::subscribe(move |Snap| {
		if !Snap.available {
			return;
		}
		let Now = (Snap.volume, Snap.muted);
		let mut Prev = Last.lock().unwrap_or_else(|E| E.into_inner());
		let Changed = Prev.is_some_and(|P| P != Now);
		*Prev = Some(Now);
		let Change = last_change(clock_ms());
		if Changed && Change.is_some_and(|C| volume_alert(Some(C), shell_now())) {
			let _ = AudioTx.unbounded_send(Event::Push(Activity::Volume { level: Snap.volume, muted: Snap.muted }));
		}
	});
	let PowerTx = Tx.clone();
	let LastPower = std::sync::Mutex::new(None::<BatterySnapshot>);
	let PowerSub = power::subscribe(move |Now| {
		let mut Prev = LastPower.lock().unwrap_or_else(|E| E.into_inner());
		if let Some(A) = power_alert(*Prev, Now) {
			let _ = PowerTx.unbounded_send(Event::Push(A));
		}
		*Prev = Some(Now);
	});
	let BtTx = Tx.clone();
	let LastDevices = std::sync::Mutex::new(None::<Vec<Device>>);
	let BtSub = bluetooth::subscribe_paced(bluetooth::Pace::Background, move |Snap| {
		let mut Prev = LastDevices.lock().unwrap_or_else(|E| E.into_inner());
		if let Some(Before) = Prev.as_ref() {
			for D in headset_connected(Before, &Snap.devices) {
				let _ = BtTx.unbounded_send(Event::Push(Activity::Headset { name: D.name, battery: D.battery }));
			}
		}
		*Prev = Some(Snap.devices.clone());
	});
	let MediaTx = Tx.clone();
	let LastTrack = std::sync::Mutex::new(None::<(String, String, bool)>);
	let MediaWatch = media::subscribe(move |Snap| {
		let Some(Now) = Snap.session.as_ref() else {
			keep_player(None);
			let _ = MediaTx.unbounded_send(Event::Cover);
			return;
		};
		keep_player(Some(player_of(Now, Snap)));
		keep_app_icon(&Snap.aumid, &MediaTx);
		if keep_cover(Now) {
			let _ = MediaTx.unbounded_send(Event::Cover);
		}
		let mut Prev = LastTrack.lock().unwrap_or_else(|E| E.into_inner());
		if let Some(A) = music_alert(Prev.as_ref(), Now, user_caused(last_key(), clock_ms())) {
			let _ = MediaTx.unbounded_send(Event::Push(A));
		}
		*Prev = Some((Now.title.clone(), Now.artist.clone(), Now.playing));
		let _ = MediaTx.unbounded_send(Event::Refresh(music_of(Now)));
	});
	let WatchTx = Tx;
	let LastBrightness = std::sync::Mutex::new(None::<u32>);
	let Watch = hyperwatch::start(move |Signal| match Signal {
		hyperwatch::Signal::UserKey => note_key(),
		hyperwatch::Signal::LockKey(Vk) => {
			if LOCK_KEYS.load(Ordering::Relaxed) {
				tell_lock(Vk, WatchTx.clone());
			}
		}
		hyperwatch::Signal::PanelBrightness(V) => {
			let mut Prev = LastBrightness.lock().unwrap_or_else(|E| E.into_inner());
			if brightness_changed(*Prev, V) && brightness_alert(shell_now()) {
				let _ = WatchTx.unbounded_send(Event::Push(Activity::Brightness { level: V as f32 / 100.0 }));
			}
			*Prev = Some(V);
		}
	});
	let Pump = Cx.spawn(async move |Cx| {
		while let Some(Event) = Rx.next().await {
			Cx.update(|Cx| super::apply(Event, Cx));
		}
	});
	let mut Transfers = TransferWatch::default();
	let Ops = Cx.try_global::<crate::status_center::OpsGlobal>().map(|G| G.0.clone()).map(|Ops| {
		Cx.observe(&Ops, move |Ops, Cx| {
			let O = Ops.read(Cx);
			let Events = transfer_news(&mut Transfers, O.newest_running(), |Id| O.summary(Id).map(|S| S.1), clock_ms());
			for E in Events {
				super::apply(E, Cx);
			}
		})
	});
	Sources { _pipe: Server, _notices: Notices, _ops: Ops, _audio: AudioSub, _watch: Watch, _power: PowerSub, _bluetooth: BtSub, media: MediaWatch, _pump: Pump }

}

#[cfg(test)]
mod tests {
	use super::{TRANSFER_AFTER_MS, TransferWatch, UserChange, brightness_alert, brightness_changed, headset_connected, music_alert, power_alert, transfer_news, user_caused, volume_alert};
	use crate::dock::hyperisland::Event;
	use crate::status_center::OpPhase;

	fn run(Id: u64, Pct: u32) -> Option<(u64, String, Option<u32>)> {
		Some((Id, format!("op {Id}"), Some(Pct)))
	}

	#[test]
	fn an_operation_shows_after_a_moment_and_its_end_is_news() {

		let mut W = TransferWatch::default();
		let Running = |_| Some(OpPhase::Running);
		assert!(transfer_news(&mut W, run(1, 0), Running, 0).is_empty(), "not at once");
		assert!(transfer_news(&mut W, run(1, 10), Running, TRANSFER_AFTER_MS - 1).is_empty());
		let E = transfer_news(&mut W, run(1, 40), Running, TRANSFER_AFTER_MS);
		assert_eq!(E, vec![Event::Update(Activity::Transfer { title: "op 1".into(), fraction: Some(0.4), state: TransferState::Running })]);
		let E = transfer_news(&mut W, None, |_| Some(OpPhase::Done), TRANSFER_AFTER_MS + 500);
		assert_eq!(E, vec![Event::Push(Activity::Transfer { title: "op 1".into(), fraction: Some(1.0), state: TransferState::Done })]);
		assert!(transfer_news(&mut W, None, |_| Some(OpPhase::Done), TRANSFER_AFTER_MS + 900).is_empty(), "the end is told once");

	}

	#[test]
	fn a_quick_operation_shows_nothing_unless_it_failed_and_a_cancel_is_no_news() {

		let mut W = TransferWatch::default();
		transfer_news(&mut W, run(1, 0), |_| Some(OpPhase::Running), 0);
		assert!(transfer_news(&mut W, None, |_| Some(OpPhase::Done), 300).is_empty(), "a quick copy does not flash");
		transfer_news(&mut W, run(2, 0), |_| Some(OpPhase::Running), 1000);
		let E = transfer_news(&mut W, None, |_| Some(OpPhase::Failed("disk full".into())), 1200);
		assert!(matches!(&E[..], [Event::Push(Activity::Transfer { state: TransferState::Failed(why), .. })] if why == "disk full"));
		transfer_news(&mut W, run(3, 0), |_| Some(OpPhase::Running), 5000);
		transfer_news(&mut W, run(3, 50), |_| Some(OpPhase::Running), 5000 + TRANSFER_AFTER_MS);
		assert!(transfer_news(&mut W, None, |_| Some(OpPhase::Cancelled), 9000).is_empty());

	}

	#[test]
	fn a_newer_operation_takes_over_after_its_own_moment() {

		let mut W = TransferWatch::default();
		transfer_news(&mut W, run(1, 0), |_| Some(OpPhase::Running), 0);
		transfer_news(&mut W, run(1, 20), |_| Some(OpPhase::Running), 2000);
		assert!(transfer_news(&mut W, run(2, 0), |_| Some(OpPhase::Running), 2500).is_empty());
		let E = transfer_news(&mut W, run(2, 30), |_| Some(OpPhase::Running), 2500 + TRANSFER_AFTER_MS);
		assert!(matches!(&E[..], [Event::Update(Activity::Transfer { state: TransferState::Running, .. })]));

	}
	use fw_win::shellhost::appcmd::Shell;
	use fw_win::sysstatus::media::MediaSession;

	fn track(Title: &str, Artist: &str, Playing: bool) -> MediaSession {
		MediaSession { app: "Spotify".into(), title: Title.into(), artist: Artist.into(), playing: Playing, can_previous: true, can_next: true, can_toggle: true, can_seek: true, artwork: None }
	}

	#[test]
	fn the_island_keeps_what_the_session_allows_and_which_of_the_players_it_is() {

		let mut S = track("", "", false);
		S.can_next = false;
		let Snap = fw_win::sysstatus::media::MediaSnapshot { sources: 3, source: 1, aumid: "Spotify.exe".into(), ..Default::default() };
		let P = super::player_of(&S, &Snap);
		assert_eq!((P.sources, P.source, P.aumid.as_str(), P.can_next, P.can_previous), (3, 1, "Spotify.exe", false, true));
		assert!(matches!(super::music_of(&S), Activity::Music { title, .. } if title == "Spotify"), "no title yet: the program's name");

	}

	#[test]
	fn a_new_track_is_news_and_a_pause_only_after_a_key() {

		let Was = ("Song".to_string(), "Band".to_string(), true);
		assert!(matches!(music_alert(Some(&Was), &track("Next", "Band", true), false), Some(Activity::Music { .. })), "a new track");
		assert_eq!(music_alert(Some(&Was), &track("Song", "Band", false), false), None, "paused by the program itself");
		assert!(music_alert(Some(&Was), &track("Song", "Band", false), true).is_some(), "paused with the media key");
		assert_eq!(music_alert(None, &track("Song", "Band", true), true), None, "the first reading");
		assert_eq!(music_alert(Some(&Was), &track("", "", true), true), None, "nothing playing");

	}

	#[test]
	fn only_a_real_brightness_change_is_news() {

		assert!(!brightness_changed(None, 70), "the reading at the start");
		assert!(!brightness_changed(Some(70), 70), "the same value again");
		assert!(brightness_changed(Some(70), 60));
		assert!(brightness_alert(Shell::Nobody));
		assert!(!brightness_alert(Shell::Explorer));
		assert!(!brightness_alert(Shell::Foreign));

	}
	use fw_win::dock::hyperisland::{Activity, TransferState};
	use fw_win::sysstatus::bluetooth::Device;
	use fw_win::sysstatus::power::from_status;

	fn dev(Name: &str, Connected: bool, Audio: bool) -> Device {
		Device { name: Name.into(), connected: Connected, audio: Audio, address: Some(format!("{:0>12}", Name.len())), ..Default::default() }
	}

	#[test]
	fn a_headset_that_connects_is_announced_once() {

		let Mouse = dev("Mouse", true, false);
		let Before = vec![Mouse.clone(), dev("Buds Pro", false, true)];
		let Now = vec![Mouse.clone(), dev("Buds Pro", true, true)];
		assert_eq!(headset_connected(&Before, &Now).iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Buds Pro"]);
		assert!(headset_connected(&Now, &Now).is_empty(), "the same list again: nothing");
		assert!(headset_connected(&[], &[dev("Mouse", true, false)]).is_empty(), "not a sound device");

	}

	#[test]
	fn the_charger_and_low_battery_are_announced_once_each() {

		let OnBattery = |P: u8| from_status(0, 0, P, 0, 3600);
		let Plugged = |P: u8| from_status(1, 8, P, 0, u32::MAX);
		assert_eq!(power_alert(Some(OnBattery(40)), Plugged(40)), Some(Activity::Power { plugged: true, percent: Some(40), low: false }));
		assert_eq!(power_alert(Some(Plugged(40)), OnBattery(40)), Some(Activity::Power { plugged: false, percent: Some(40), low: false }));
		assert_eq!(power_alert(Some(OnBattery(21)), OnBattery(20)), Some(Activity::Power { plugged: false, percent: Some(20), low: true }));
		assert_eq!(power_alert(Some(OnBattery(20)), OnBattery(19)), None);
		assert_eq!(power_alert(Some(OnBattery(11)), OnBattery(10)), Some(Activity::Power { plugged: false, percent: Some(10), low: true }));

	}

	#[test]
	fn the_first_reading_announces_nothing() {

		assert_eq!(power_alert(None, from_status(1, 8, 50, 0, u32::MAX)), None);
		assert_eq!(power_alert(Some(from_status(0, 128, 0, 0, 0)), from_status(1, 128, 0, 0, 0)), None, "no battery");

	}

	#[test]
	fn a_volume_key_beside_another_shell_shows_only_that_shell_bar() {

		assert!(!volume_alert(Some(UserChange::Key), Shell::Explorer));
		assert!(!volume_alert(Some(UserChange::Key), Shell::Foreign));
		assert!(volume_alert(Some(UserChange::Key), Shell::Nobody));
		assert!(volume_alert(Some(UserChange::Dock), Shell::Explorer));
		assert!(!volume_alert(None, Shell::Nobody));

	}

	#[test]
	fn only_changes_right_after_a_key_or_our_control_count() {

		assert!(user_caused(Some(1000), 1500));
		assert!(user_caused(Some(1000), 1600));
		assert!(!user_caused(Some(1000), 1700));
		assert!(!user_caused(None, 5000), "a program's own change shows nothing");

	}
}
