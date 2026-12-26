use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
	GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager, GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};

use super::{Subscription, init_mta};

pub const ART_PX: u32 = 128;

#[derive(Debug)]
pub struct Artwork {
	pub size: u32,
	pub bgra: Vec<u8>,
	pub id: u64,
}

#[derive(Clone, Debug)]
pub struct MediaSession {
	pub app: String,
	pub title: String,
	pub artist: String,
	pub playing: bool,
	pub can_previous: bool,
	pub can_next: bool,
	pub can_toggle: bool,
	pub can_seek: bool,
	pub artwork: Option<Arc<Artwork>>,
}

impl PartialEq for MediaSession {
	fn eq(&self, O: &Self) -> bool {
		self.app == O.app
			&& self.title == O.title
			&& self.artist == O.artist
			&& self.playing == O.playing
			&& self.can_previous == O.can_previous
			&& self.can_next == O.can_next
			&& self.can_toggle == O.can_toggle
			&& self.can_seek == O.can_seek
			&& self.artwork.as_ref().map(|a| a.id) == O.artwork.as_ref().map(|a| a.id)
	}
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MediaSnapshot {
	pub available: bool,
	pub session: Option<MediaSession>,
	pub timeline: Option<Timeline>,
	pub sources: usize,
	pub source: usize,
	pub aumid: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timeline {
	pub duration_ms: u64,
	pub position_ms: u64,
	pub at: std::time::Instant,
}

impl Timeline {
	pub fn position_at(&self, Now: std::time::Instant, Playing: bool) -> u64 {

		let Moved = if Playing { Now.saturating_duration_since(self.at).as_millis() as u64 } else { 0 };
		(self.position_ms + Moved).min(self.duration_ms)

	}

	pub fn fraction_at(&self, Now: std::time::Instant, Playing: bool) -> f32 {
		if self.duration_ms == 0 { 0.0 } else { self.position_at(Now, Playing) as f32 / self.duration_ms as f32 }
	}
}

pub fn timeline_of(Start: i64, End: i64, Position: i64, Age: i64, Now: std::time::Instant) -> Option<Timeline> {

	let Length = End.checked_sub(Start).filter(|L| *L > 0)?;
	let At = Now.checked_sub(Duration::from_nanos(Age.max(0) as u64 * 100)).unwrap_or(Now);
	Some(Timeline { duration_ms: (Length / 10_000) as u64, position_ms: ((Position - Start).clamp(0, Length) / 10_000) as u64, at: At })

}

pub fn position_ticks(Start: i64, Ms: u64) -> i64 {
	Start.saturating_add((Ms as i64).saturating_mul(10_000))
}

pub fn clock(Ms: u64) -> String {

	let S = Ms / 1000;
	if S >= 3600 { format!("{}:{:02}:{:02}", S / 3600, S / 60 % 60, S % 60) } else { format!("{}:{:02}", S / 60, S % 60) }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
	Previous,
	PlayPause,
	Next,
}

pub type ArtKey = (String, String, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtNext {
	Done,
	RetryLater,
}

#[derive(Debug, Default)]
pub struct ArtState {
	key: Option<ArtKey>,
	art: Option<Arc<Artwork>>,
	fresh: bool,
	misses: u8,
}

static NEXT_ART_ID: AtomicU64 = AtomicU64::new(1);

impl ArtState {
	pub fn new() -> Self {
		ArtState::default()
	}

	pub fn picture(&self) -> Option<Arc<Artwork>> {
		self.art.clone()
	}

	pub fn needs_decode(&self, Key: &ArtKey) -> bool {
		self.key.as_ref() != Some(Key) || !self.fresh
	}

	pub fn clear(&mut self) {

		self.key = None;
		self.art = None;
		self.fresh = false;
		self.misses = 0;

	}

	pub fn offer(&mut self, Key: ArtKey, Decoded: Option<(Vec<u8>, u32)>) -> ArtNext {

		let SameApp = self.key.as_ref().is_some_and(|K| K.0 == Key.0);
		if self.key.as_ref() != Some(&Key) {
			self.misses = 0;
		}
		self.key = Some(Key);
		match Decoded {
			Some((Bgra, Size)) => {
				let Id = NEXT_ART_ID.fetch_add(1, Ordering::Relaxed);
				self.art = Some(Arc::new(Artwork { size: Size, bgra: Bgra, id: Id }));
				self.fresh = true;
				self.misses = 0;
				ArtNext::Done
			}
			None => {
				self.fresh = false;
				self.misses = self.misses.saturating_add(1);
				if SameApp && self.art.is_some() && self.misses < 2 {
					ArtNext::RetryLater
				} else {
					self.art = None;
					ArtNext::Done
				}
			}
		}

	}
}

pub fn app_name(Aumid: &str) -> String {

	let S = Aumid.trim();
	let Tail = S.rsplit_once('!').map_or(S, |(_, App)| App);
	let Tail = Tail.rsplit(['\\', '/']).next().unwrap_or(Tail);
	let Lower = Tail.to_ascii_lowercase();
	let Tail = if Lower.ends_with(".exe") { &Tail[..Tail.len() - 4] } else { Tail };
	let Tail = if S.contains('!') { Tail } else { Tail.split('_').next().unwrap_or(Tail) };
	let Name = Tail.rsplit('.').find(|P| !P.is_empty()).unwrap_or(Tail);
	let mut Chars = Name.chars();
	match Chars.next() {
		Some(c) => c.to_uppercase().collect::<String>() + Chars.as_str(),
		None => String::new(),
	}

}

pub fn is_install_hash(Aumid: &str) -> bool {
	(12..=16).contains(&Aumid.len()) && Aumid.bytes().all(|b| b.is_ascii_hexdigit()) && Aumid.bytes().any(|b| b.is_ascii_digit())
}

pub fn rgba_to_bgra(Px: &mut [u8]) {
	for P in Px.as_chunks_mut::<4>().0 {
		P.swap(0, 2);
	}
}

pub fn decode_artwork(Bytes: &[u8], Size: u32, Id: u64) -> Option<Artwork> {

	let Img = image::load_from_memory(Bytes).ok()?;
	let Fitted = Img.resize_to_fill(Size, Size, image::imageops::FilterType::Triangle);
	let mut Rgba = Fitted.to_rgba8().into_raw();
	rgba_to_bgra(&mut Rgba);
	Some(Artwork { size: Size, bgra: Rgba, id: Id })

}

enum Msg {
	Read,
	Transport(Transport),
	Seek(u64),
	NextSource,
	Quit,
}

const BURST: Duration = Duration::from_millis(100);

pub struct Media {
	tx: Sender<Msg>,
	_end: Subscription,
}

impl Media {
	pub fn transport(&self, t: Transport) {
		let _ = self.tx.send(Msg::Transport(t));
	}

	pub fn seek(&self, Ms: u64) {
		let _ = self.tx.send(Msg::Seek(Ms));
	}

	pub fn next_source(&self) {
		let _ = self.tx.send(Msg::NextSource);
	}
}

pub fn subscribe(Callback: impl Fn(&MediaSnapshot) + Send + Sync + 'static) -> Media {

	let (Tx, Rx) = channel::<Msg>();
	let Wake = Tx.clone();
	let Spawned = std::thread::Builder::new().name("fw-media".into()).spawn(move || {
		init_mta();
		let Some(Mgr) = manager() else {
			Callback(&MediaSnapshot::default());
			return;
		};
		let Poke = || {
			let Tx = Wake.clone();
			move || {
				let _ = Tx.send(Msg::Read);
			}
		};
		let (a, b) = (Poke(), Poke());
		let TSessions = Mgr
			.SessionsChanged(&TypedEventHandler::new(move |_, _| {
				a();
				Ok(())
			}))
			.ok();
		let TCurrent = Mgr
			.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
				b();
				Ok(())
			}))
			.ok();
		let mut State = Reader { wake: Wake.clone(), current: None, art: ArtState::new(), pick: None, hashed: None };
		let mut Last: Option<MediaSnapshot> = None;
		let Tell = |S: MediaSnapshot, Last: &mut Option<MediaSnapshot>| {
			if Last.as_ref() != Some(&S) {
				Callback(&S);
				*Last = Some(S);
			}
		};
		Tell(State.read(&Mgr), &mut Last);
		'run: while let Ok(Msg) = Rx.recv() {
			match Msg {
				Msg::Quit => break,
				Msg::Transport(t) => {
					State.send(t);
					continue;
				}
				Msg::Seek(Ms) => {
					State.seek(Ms);
					continue;
				}
				Msg::NextSource => State.turn(&Mgr),
				Msg::Read => {}
			}
			loop {
				match Rx.recv_timeout(BURST) {
					Ok(Msg::Quit) => break 'run,
					Ok(Msg::Transport(t)) => State.send(t),
					Ok(Msg::Seek(Ms)) => State.seek(Ms),
					Ok(Msg::NextSource) => State.turn(&Mgr),
					Ok(Msg::Read) => continue,
					Err(_) => break,
				}
			}
			Tell(State.read(&Mgr), &mut Last);
		}
		State.leave();
		take_off(&Mgr, TSessions, TCurrent);
	});
	if let Err(E) = Spawned {
		log::warn!("media: the thread did not start: {E}");
	}
	let Quit = Tx.clone();
	Media { tx: Tx, _end: Subscription::new(move || { let _ = Quit.send(Msg::Quit); }) }

}

fn take_off(Mgr: &GlobalSystemMediaTransportControlsSessionManager, Sessions: Option<i64>, Current: Option<i64>) {

	if let Some(t) = Sessions {
		let _ = Mgr.RemoveSessionsChanged(t);
	}
	if let Some(t) = Current {
		let _ = Mgr.RemoveCurrentSessionChanged(t);
	}

}

fn manager() -> Option<GlobalSystemMediaTransportControlsSessionManager> {
	GlobalSystemMediaTransportControlsSessionManager::RequestAsync().ok()?.join().ok()
}

pub fn is_program_of(Aumid: &str, Exe: &std::path::Path) -> bool {

	let Want = Aumid.to_lowercase();
	let Full = Exe.to_string_lossy().to_lowercase();
	let File = Full.rsplit(['\\', '/']).next().unwrap_or(&Full);
	!Want.is_empty() && (Want == Full || Want == File || Some(Want.as_str()) == File.strip_suffix(".exe"))

}

pub fn open_player(Aumid: &str) {

	use crate::dock::model::{IconSource, Launch, PinnedApp, pin_matches};
	use crate::switcher::activate::{Win32Ops, activate};
	init_mta();
	let Pin = PinnedApp {
		name: String::new(),
		aumid: Some(Aumid.to_lowercase()),
		exe: None,
		launch: Launch::Packaged(Aumid.to_string()),
		icon: IconSource::Packaged(Aumid.to_string()),
	};
	let Groups = crate::dock::identity::running_groups();
	let Window = Groups
		.iter()
		.find(|(Group, Tasks)| pin_matches(&Pin, Group, Tasks) || Tasks.iter().any(|t| t.exe.as_deref().is_some_and(|E| is_program_of(Aumid, E))))
		.and_then(|(_, Tasks)| Tasks.first());
	match Window {
		Some(t) => {
			activate(&mut Win32Ops, t.hwnd);
		}
		None => {
			if let Err(E) = crate::dock::launch::start_packaged_with(Aumid, "") {
				log::warn!("media: the player {Aumid} could not be opened: {E:#}");
			}
		}
	}

}

pub fn read_once() -> MediaSnapshot {

	init_mta();
	let Some(Mgr) = manager() else { return MediaSnapshot::default() };
	let (Tx, _rx) = channel::<Msg>();
	Reader { wake: Tx, current: None, art: ArtState::new(), pick: None, hashed: None }.read(&Mgr)

}

struct Reader {
	wake: Sender<Msg>,
	current: Option<(GlobalSystemMediaTransportControlsSession, String, i64, i64, i64)>,
	art: ArtState,
	pick: Option<String>,
	hashed: Option<(String, String)>,
}

fn id_of(S: &GlobalSystemMediaTransportControlsSession) -> String {
	S.SourceAppUserModelId().map(|S| S.to_string()).unwrap_or_default()
}

pub fn next_source(Count: usize, Shown: Option<usize>) -> Option<usize> {
	(Count > 0).then(|| Shown.map_or(0, |I| (I + 1) % Count))
}

fn now_ticks() -> i64 {

	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| 116_444_736_000_000_000i64 + (D.as_nanos() / 100) as i64).unwrap_or(0)

}

const ART_RETRY: Duration = Duration::from_millis(1500);

impl Reader {
	fn sessions(Mgr: &GlobalSystemMediaTransportControlsSessionManager) -> Vec<GlobalSystemMediaTransportControlsSession> {
		Mgr.GetSessions().map(|V| V.into_iter().collect()).unwrap_or_default()
	}

	fn turn(&mut self, Mgr: &GlobalSystemMediaTransportControlsSessionManager) {

		let All = Self::sessions(Mgr);
		let Shown = self.current.as_ref().and_then(|(_, Id, ..)| All.iter().position(|S| id_of(S) == *Id));
		self.pick = next_source(All.len(), Shown).and_then(|I| All.get(I)).map(id_of);

	}

	fn label(&mut self, Id: &str) -> String {

		if !is_install_hash(Id) {
			return app_name(Id);
		}
		if let Some((Known, Name)) = &self.hashed
			&& Known == Id
		{
			return Name.clone();
		}
		let Some(Name) = crate::dock::pins::packaged_name(Id) else { return String::new() };
		self.hashed = Some((Id.to_string(), Name.clone()));
		Name

	}

	fn read(&mut self, Mgr: &GlobalSystemMediaTransportControlsSessionManager) -> MediaSnapshot {

		let All = Self::sessions(Mgr);
		let Picked = self.pick.as_ref().and_then(|Want| All.iter().find(|S| id_of(S) == *Want).cloned());
		if Picked.is_none() {
			self.pick = None;
		}
		let Some(Session) = Picked.or_else(|| Mgr.GetCurrentSession().ok()) else {
			self.leave();
			self.art.clear();
			return MediaSnapshot { available: true, ..Default::default() };
		};
		let Id = id_of(&Session);
		let (Sources, Source) = (All.len().max(1), All.iter().position(|S| id_of(S) == Id).unwrap_or(0));
		if self.current.as_ref().is_none_or(|(S, ..)| *S != Session) {
			self.leave();
			let c = self.wake.clone();
			let T3 = Session
				.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
					let _ = c.send(Msg::Read);
					Ok(())
				}))
				.unwrap_or(0);
			let (a, b) = (self.wake.clone(), self.wake.clone());
			let T1 = Session
				.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
					let _ = a.send(Msg::Read);
					Ok(())
				}))
				.unwrap_or(0);
			let T2 = Session
				.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
					let _ = b.send(Msg::Read);
					Ok(())
				}))
				.unwrap_or(0);
			self.current = Some((Session.clone(), Id.clone(), T1, T2, T3));
		}
		let App = self.label(&Id);
		let (Playing, CanPrevious, CanNext, CanToggle, CanSeek) = match Session.GetPlaybackInfo() {
			Ok(Info) => {
				let c = Info.Controls().ok();
				let Flag = |F: fn(&windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackControls) -> windows::core::Result<bool>| c.as_ref().and_then(|c| F(c).ok()).unwrap_or(false);
				(
					Info.PlaybackStatus().ok() == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing),
					Flag(|c| c.IsPreviousEnabled()),
					Flag(|c| c.IsNextEnabled()),
					Flag(|c| c.IsPlayPauseToggleEnabled()) || Flag(|c| c.IsPlayEnabled()) || Flag(|c| c.IsPauseEnabled()),
					Flag(|c| c.IsPlaybackPositionEnabled()),
				)
			}
			Err(_) => (false, false, false, false, false),
		};
		let (mut Title, mut Artist) = (String::new(), String::new());
		if let Some(Props) = Session.TryGetMediaPropertiesAsync().ok().and_then(|Op| Op.join().ok()) {
			Title = Props.Title().map(|S| S.to_string()).unwrap_or_default();
			Artist = Props.Artist().map(|S| S.to_string()).unwrap_or_default();
			let Key = (App.clone(), Title.clone(), Artist.clone());
			if self.art.needs_decode(&Key) {
				let Decoded = Props.Thumbnail().ok().and_then(|t| stream_bytes(&t)).and_then(|b: Vec<u8>| decode_artwork(&b, ART_PX, 0)).map(|a| (a.bgra, a.size));
				if self.art.offer(Key, Decoded) == ArtNext::RetryLater {
					let Wake = self.wake.clone();
					std::thread::spawn(move || {
						std::thread::sleep(ART_RETRY);
						let _ = Wake.send(Msg::Read);
					});
				}
			}
		}
		let Timeline = Session.GetTimelineProperties().ok().and_then(|t| {
			let Ticks = |V: windows::core::Result<windows::Foundation::TimeSpan>| V.map(|D| D.Duration).unwrap_or(0);
			let Updated = t.LastUpdatedTime().map(|D| D.UniversalTime).unwrap_or(0);
			let Age = if Updated > 0 { now_ticks() - Updated } else { 0 };
			timeline_of(Ticks(t.StartTime()), Ticks(t.EndTime()), Ticks(t.Position()), Age, std::time::Instant::now())
		});
		MediaSnapshot {
			available: true,
			session: Some(MediaSession { app: App, title: Title, artist: Artist, playing: Playing, can_previous: CanPrevious, can_next: CanNext, can_toggle: CanToggle, can_seek: CanSeek, artwork: self.art.picture() }),
			timeline: Timeline,
			sources: Sources,
			source: Source,
			aumid: Id,
		}

	}

	fn send(&self, t: Transport) {

		let Some((S, ..)) = self.current.as_ref() else { return };
		let _ = match t {
			Transport::Previous => S.TrySkipPreviousAsync(),
			Transport::PlayPause => S.TryTogglePlayPauseAsync(),
			Transport::Next => S.TrySkipNextAsync(),
		};

	}

	fn seek(&self, Ms: u64) {

		let Some((S, ..)) = self.current.as_ref() else { return };
		let Start = S.GetTimelineProperties().and_then(|t| t.StartTime()).map(|D| D.Duration).unwrap_or(0);
		let _ = S.TryChangePlaybackPositionAsync(position_ticks(Start, Ms));

	}

	fn leave(&mut self) {
		if let Some((S, _, T1, T2, T3)) = self.current.take() {
			let _ = S.RemovePlaybackInfoChanged(T1);
			let _ = S.RemoveMediaPropertiesChanged(T2);
			let _ = S.RemoveTimelinePropertiesChanged(T3);
		}
	}
}

fn stream_bytes(R: &IRandomAccessStreamReference) -> Option<Vec<u8>> {

	let Stream = R.OpenReadAsync().ok()?.join().ok()?;
	let Size = u32::try_from(Stream.Size().ok()?).ok().filter(|&N| N > 0 && N <= 8 * 1024 * 1024)?;
	let Reader = DataReader::CreateDataReader(&Stream.GetInputStreamAt(0).ok()?).ok()?;
	Reader.LoadAsync(Size).ok()?.join().ok()?;
	let mut Buf = vec![0u8; Size as usize];
	Reader.ReadBytes(&mut Buf).ok()?;
	Some(Buf)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_tracks_place_is_told_from_its_start_and_moves_on_while_it_plays() {

		let Now = std::time::Instant::now();
		let S = 10_000_000i64;
		let t = timeline_of(0, 200 * S, 65 * S, 0, Now).unwrap();
		assert_eq!((t.duration_ms, t.position_ms, t.at), (200_000, 65_000, Now));
		assert_eq!(t.position_at(Now, true), 65_000);
		assert_eq!(t.position_at(Now + Duration::from_secs(10), true), 75_000);
		assert_eq!(t.position_at(Now + Duration::from_secs(10), false), 65_000, "paused: it stands");
		assert_eq!(t.position_at(Now + Duration::from_secs(1_000), true), 200_000, "never past the end");
		assert!((t.fraction_at(Now, true) - 0.325).abs() < 1e-6);
		let Old = timeline_of(0, 200 * S, 65 * S, 4 * S, Now).unwrap();
		assert_eq!(Old.position_at(Now, true), 69_000);
		assert_eq!(timeline_of(5 * S, 65 * S, 20 * S, 0, Now).map(|t| (t.duration_ms, t.position_ms)), Some((60_000, 15_000)));
		assert_eq!(timeline_of(0, 60 * S, 90 * S, 0, Now).map(|t| t.position_ms), Some(60_000));
		assert_eq!(timeline_of(0, 60 * S, -3 * S, -9, Now).map(|t| (t.position_ms, t.at)), Some((0, Now)));
		assert_eq!(position_ticks(5 * S, 15_000), 20 * S, "a jump is counted from the track's start");
		assert_eq!(timeline_of(0, 0, 0, 0, Now), None);
		assert_eq!(timeline_of(9 * S, 3 * S, 0, 0, Now), None);
		assert_eq!(Timeline { duration_ms: 0, position_ms: 0, at: Now }.fraction_at(Now, true), 0.0);
		assert_eq!([clock(0), clock(7_900), clock(205_000), clock(3_765_000)], ["0:00", "0:07", "3:25", "1:02:45"]);

	}

	#[test]
	fn the_card_turns_to_the_next_program_and_round_again() {

		assert_eq!(next_source(3, Some(0)), Some(1));
		assert_eq!(next_source(3, Some(2)), Some(0));
		assert_eq!(next_source(1, Some(0)), Some(0));
		assert_eq!(next_source(2, None), Some(0), "the one shown is gone: the first");
		assert_eq!(next_source(0, None), None);

	}

	#[test]
	fn a_players_window_is_found_by_its_programs_name() {

		let Exe = std::path::Path::new(r"C:\Users\a\AppData\Roaming\Spotify\Spotify.exe");
		assert!(is_program_of("Spotify.exe", Exe));
		assert!(is_program_of("spotify", Exe));
		assert!(is_program_of(r"C:\Users\a\AppData\Roaming\Spotify\Spotify.exe", Exe));
		assert!(!is_program_of("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", Exe), "a packaged app is matched by its id");
		assert!(!is_program_of("", Exe));

	}

	#[test]
	fn a_program_name_from_an_app_user_model_id() {

		assert_eq!(app_name("Spotify.exe"), "Spotify");
		assert_eq!(app_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
		assert_eq!(app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "ZuneMusic");
		assert_eq!(app_name("chrome.exe"), "Chrome");
		assert_eq!(app_name(r"C:\Program Files\VideoLAN\VLC\vlc.exe"), "Vlc");
		assert_eq!(app_name("  MSEdge  "), "MSEdge");
		assert_eq!(app_name(""), "");
		assert_eq!(app_name("Microsoft.WindowsMediaPlayer_8wekyb3d8bbwe"), "WindowsMediaPlayer");

	}

	#[test]
	fn a_browsers_install_hash_is_told_from_a_programs_name() {

		assert!(is_install_hash("308046B0AF4A39CB"));
		assert!(is_install_hash("F0DC299D809B9700"));
		assert!(!is_install_hash("Spotify.exe"));
		assert!(!is_install_hash("MSEdge"));
		assert!(!is_install_hash("Chrome"));
		assert!(!is_install_hash("DeadBeefCafe"));
		assert!(!is_install_hash(""));

	}

	#[test]
	fn red_and_blue_swap_and_green_and_alpha_stay() {

		let mut Px = [1u8, 2, 3, 4, 10, 20, 30, 40];
		rgba_to_bgra(&mut Px);
		assert_eq!(Px, [3, 2, 1, 4, 30, 20, 10, 40]);
		let mut Odd = [1u8, 2, 3, 4, 5];
		rgba_to_bgra(&mut Odd);
		assert_eq!(Odd, [3, 2, 1, 4, 5]);

	}

	#[test]
	fn a_picture_is_cut_to_a_square_of_the_asked_size_and_bytes_that_are_no_picture_give_none() {

		let mut Png = Vec::new();
		{
			let Img = image::RgbaImage::from_pixel(4, 2, image::Rgba([255, 0, 0, 255]));
			Img.write_to(&mut std::io::Cursor::new(&mut Png), image::ImageFormat::Png).unwrap();
		}
		let a = decode_artwork(&Png, 8, 7).expect("decodes");
		assert_eq!((a.size, a.id, a.bgra.len()), (8, 7, 8 * 8 * 4));
		assert_eq!(&a.bgra[0..4], &[0, 0, 255, 255]);
		assert!(decode_artwork(b"not a picture", 8, 1).is_none());
		assert!(decode_artwork(&[], 8, 1).is_none());

	}

	fn key(App: &str, Title: &str) -> ArtKey {
		(App.into(), Title.into(), "A".into())
	}

	fn pic(N: u8) -> Option<(Vec<u8>, u32)> {
		Some((vec![N; 4], 1))
	}

	#[test]
	fn a_new_track_whose_picture_comes_late_gets_that_picture_not_the_old_one_for_good() {

		let mut a = ArtState::new();
		assert!(a.needs_decode(&key("Spotify", "Bir")));
		assert_eq!(a.offer(key("Spotify", "Bir"), pic(1)), ArtNext::Done);
		let First = a.picture().unwrap().id;
		assert!(!a.needs_decode(&key("Spotify", "Bir")), "nothing to do again for the same track");
		assert!(a.needs_decode(&key("Spotify", "Iki")));
		assert_eq!(a.offer(key("Spotify", "Iki"), None), ArtNext::RetryLater);
		assert_eq!(a.picture().unwrap().id, First);
		assert!(a.needs_decode(&key("Spotify", "Iki")));
		assert_eq!(a.offer(key("Spotify", "Iki"), pic(2)), ArtNext::Done);
		let Second = a.picture().unwrap();
		assert_ne!(Second.id, First);
		assert_eq!(Second.bgra, vec![2; 4]);
		assert!(!a.needs_decode(&key("Spotify", "Iki")));

	}

	#[test]
	fn a_track_that_never_gets_a_picture_loses_the_old_cover_instead_of_wearing_it() {

		let mut a = ArtState::new();
		a.offer(key("Spotify", "Bir"), pic(1));
		assert_eq!(a.offer(key("Spotify", "Iki"), None), ArtNext::RetryLater);
		assert_eq!(a.offer(key("Spotify", "Iki"), None), ArtNext::Done);
		assert!(a.picture().is_none());
		assert_eq!(a.offer(key("Spotify", "Uc"), pic(3)), ArtNext::Done);
		assert!(a.picture().is_some());

	}

	#[test]
	fn another_app_starts_without_the_cover_of_the_first_and_no_session_forgets_everything() {

		let mut a = ArtState::new();
		a.offer(key("Spotify", "Bir"), pic(1));
		assert_eq!(a.offer(key("Chrome", "Video"), None), ArtNext::Done, "no retry for a stranger cover");
		assert!(a.picture().is_none());
		a.offer(key("Chrome", "Video"), pic(5));
		a.clear();
		assert!(a.picture().is_none());
		assert!(a.needs_decode(&key("Chrome", "Video")));

	}

	#[test]
	fn a_reopened_panel_never_gets_the_picture_number_it_kept_from_before() {

		let mut Before = ArtState::new();
		Before.offer(key("Spotify", "Bir"), pic(1));
		let Kept = Before.picture().unwrap().id;
		let mut After = ArtState::new();
		After.offer(key("Spotify", "Iki"), pic(2));
		assert_ne!(After.picture().unwrap().id, Kept);

	}

	#[test]
	fn two_sessions_are_the_same_when_what_is_shown_is_the_same() {

		let Art = |Id| Some(Arc::new(Artwork { size: 1, bgra: vec![0; 4], id: Id }));
		let Base = MediaSession { app: "A".into(), title: "T".into(), artist: "R".into(), playing: true, can_previous: true, can_next: true, can_toggle: true, can_seek: true, artwork: Art(1) };
		assert_eq!(Base, MediaSession { artwork: Art(1), ..Base.clone() }, "the same picture number is the same picture");
		assert_ne!(Base, MediaSession { artwork: Art(2), ..Base.clone() });
		assert_ne!(Base, MediaSession { artwork: None, ..Base.clone() });
		assert_ne!(Base, MediaSession { playing: false, ..Base.clone() });

	}
}
