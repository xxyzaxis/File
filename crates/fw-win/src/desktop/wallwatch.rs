use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
pub use fw_core::desktop::wallpaper::{Cause, Changed, is_wallpaper_setting_change};
use fw_core::desktop::wallpaper::{Stamper, Tracker, WATCHED_KEYS, Wallpaper};

pub trait WallpaperWatch {
	fn start(&self, Notify: Arc<dyn Fn(Cause) + Send + Sync>) -> Box<dyn Send>;
}

pub trait WallpaperReader: Send + Sync {
	fn read(&self) -> Wallpaper;
}

pub struct SystemWatch {
	pub themes_dir: Option<PathBuf>,
}

impl SystemWatch {
	pub fn standard() -> Self {
		SystemWatch { themes_dir: std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Themes")).filter(|P| P.is_dir()) }
	}
}

struct Guards {
	_reg: super::regnotify::RegWatch,
	_dir: Option<crate::watch::DirWatch>,
}

impl WallpaperWatch for SystemWatch {
	fn start(&self, Notify: Arc<dyn Fn(Cause) + Send + Sync>) -> Box<dyn Send> {

		let N = Notify.clone();
		let Reg = super::regnotify::watch_keys(&WATCHED_KEYS, Arc::new(move |K| N(Cause::RegistryKey(K))));
		let Dir = self.themes_dir.as_ref().and_then(|D| {
			let N = Notify.clone();
			crate::watch::watch_dir(D, Duration::from_millis(150), move || N(Cause::ThemesFolder)).ok()
		});
		Box::new(Guards { _reg: Reg, _dir: Dir })

	}
}

pub struct Follower {
	tx: Sender<Cause>,
	_guard: Box<dyn Send>,
}

impl Follower {
	pub fn start(
		Watch: &dyn WallpaperWatch,
		Reader: Arc<dyn WallpaperReader>,
		Stamper: Arc<dyn Stamper + Send + Sync>,
		Debounce: Duration,
		OnChange: impl Fn(Wallpaper, Changed) + Send + Sync + 'static,
	) -> Follower {

		let (Tx, Rx) = crossbeam_channel::unbounded::<Cause>();
		let Tx2 = Tx.clone();
		let Guard = Watch.start(Arc::new(move |C| {
			let _ = Tx2.send(C);
		}));
		let _ = Tx.send(Cause::Manual);
		std::thread::Builder::new()
			.name("fw-wallfollow".into())
			.spawn(move || run(Rx, Reader, Stamper, Debounce, OnChange))
			.expect("spawn the wallpaper follower");
		Follower { tx: Tx, _guard: Guard }

	}

	pub fn poke(&self, Cause: Cause) {
		let _ = self.tx.send(Cause);
	}
}

fn run(Rx: Receiver<Cause>, Reader: Arc<dyn WallpaperReader>, Stamper: Arc<dyn Stamper + Send + Sync>, Debounce: Duration, OnChange: impl Fn(Wallpaper, Changed)) {

	let mut Tracker = Tracker::default();
	while let Ok(_first) = Rx.recv() {
		if !super::settle(&Rx, Debounce, Debounce * 5) {
			return;
		}
		let Now = Reader.read();
		if let Some(changed) = Tracker.update(Now.clone(), Stamper.as_ref()) {
			OnChange(Now, changed);
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use parking_lot::Mutex;
	use fw_core::desktop::geom::{Rect, Rgb};
	use fw_core::desktop::placement::Position;
	use fw_core::desktop::wallpaper::{BackgroundKind, FileStamp, MonitorWallpaper, Source};
	use std::path::Path;
	use std::sync::atomic::{AtomicUsize, Ordering};

	type Notify = Arc<dyn Fn(Cause) + Send + Sync>;
	type Log = Arc<Mutex<Vec<(String, Changed)>>>;

	struct Hand(Mutex<Option<Notify>>);
	impl WallpaperWatch for Hand {
		fn start(&self, Notify: Arc<dyn Fn(Cause) + Send + Sync>) -> Box<dyn Send> {

			*self.0.lock() = Some(Notify);
			Box::new(())

		}
	}
	impl Hand {
		fn fire(&self, C: Cause) {
			(self.0.lock().as_ref().unwrap())(C);
		}
	}

	struct Reader {
		pic: Mutex<String>,
		position: Mutex<Position>,
		reads: AtomicUsize,
	}
	impl WallpaperReader for Reader {
		fn read(&self) -> Wallpaper {

			self.reads.fetch_add(1, Ordering::SeqCst);
			Wallpaper {
				source: Source::Registry,
				monitors: vec![MonitorWallpaper { device: "M".into(), rect: Rect::new(0, 0, 10, 10), picture: Some(PathBuf::from(self.pic.lock().clone())) }],
				position: *self.position.lock(),
				position_assumed: false,
				background: Rgb(0, 0, 0),
				kind: BackgroundKind::Picture,
				slideshow: None,
				per_desktop: vec![],
			}

		}
	}
	struct Stamps(Mutex<i64>);
	impl Stamper for Stamps {
		fn stamp(&self, _: &Path) -> Option<FileStamp> {
			Some(FileStamp { modified_ms: *self.0.lock(), size: 1 })
		}
	}

	fn setup() -> (Arc<Hand>, Arc<Reader>, Arc<Stamps>, Log, Follower) {

		let hand = Arc::new(Hand(Mutex::new(None)));
		let Reader = Arc::new(Reader { pic: Mutex::new("a".into()), position: Mutex::new(Position::Fill), reads: AtomicUsize::new(0) });
		let stamps = Arc::new(Stamps(Mutex::new(1)));
		let Log = Arc::new(Mutex::new(Vec::new()));
		let L2 = Log.clone();
		let F = Follower::start(&*hand, Reader.clone(), stamps.clone(), Duration::from_millis(60), move |W, C| {
			L2.lock().push((W.monitors[0].picture.clone().unwrap().to_string_lossy().into_owned(), C));
		});
		(hand, Reader, stamps, Log, F)

	}
	fn wait_for(Log: &Mutex<Vec<(String, Changed)>>, N: usize) {

		let T = std::time::Instant::now();
		while Log.lock().len() < N && T.elapsed() < Duration::from_secs(5) {
			std::thread::sleep(Duration::from_millis(10));
		}

	}

	#[test]
	fn the_first_read_then_only_real_changes_and_a_burst_is_one_read() {

		let (hand, Reader, stamps, Log, F) = setup();
		wait_for(&Log, 1);
		assert!(Log.lock()[0].1.first);
		assert_eq!(Reader.reads.load(Ordering::SeqCst), 1);

		hand.fire(Cause::RegistryKey("Control Panel\\Desktop"));
		std::thread::sleep(Duration::from_millis(250));
		assert_eq!(Reader.reads.load(Ordering::SeqCst), 2);
		assert_eq!(Log.lock().len(), 1);

		*Reader.pic.lock() = "b".into();
		for _ in 0..5 {
			hand.fire(Cause::RegistryKey("Control Panel\\Desktop"));
			std::thread::sleep(Duration::from_millis(10));
		}
		wait_for(&Log, 2);
		std::thread::sleep(Duration::from_millis(200));
		assert_eq!(Reader.reads.load(Ordering::SeqCst), 3, "the burst was read once");
		assert_eq!(Log.lock().len(), 2);
		assert!(Log.lock()[1].1.pictures);
		assert_eq!(Log.lock()[1].0, "b");

		*stamps.0.lock() = 2;
		hand.fire(Cause::ThemesFolder);
		wait_for(&Log, 3);
		assert!(Log.lock()[2].1.rewritten && !Log.lock()[2].1.pictures);

		*Reader.position.lock() = Position::Fit;
		assert!(is_wallpaper_setting_change(0x14));
		F.poke(Cause::SettingChange);
		wait_for(&Log, 4);
		assert!(Log.lock()[3].1.position);
		drop(F);

	}

	#[test]
	fn a_steady_stream_of_events_does_not_hold_the_read_off_for_ever() {

		let (hand, Reader, _stamps, Log, F) = setup();
		let T = std::time::Instant::now();
		while T.elapsed() < Duration::from_millis(900) {
			hand.fire(Cause::RegistryKey("Control Panel\\Desktop"));
			std::thread::sleep(Duration::from_millis(15));
		}
		assert!(Reader.reads.load(Ordering::SeqCst) >= 1, "the wallpaper was read while the events were still coming");
		wait_for(&Log, 1);
		assert!(Log.lock()[0].1.first);
		drop(F);

	}

	#[test]
	fn the_real_watch_starts_and_stops() {

		let Dir = std::env::temp_dir().join(format!("fw-wallwatch-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let W = SystemWatch { themes_dir: Some(Dir.clone()) };
		let Hits = Arc::new(AtomicUsize::new(0));
		let H2 = Hits.clone();
		let Guard = W.start(Arc::new(move |C| {
			if matches!(C, Cause::ThemesFolder) {
				H2.fetch_add(1, Ordering::SeqCst);
			}
		}));
		std::thread::sleep(Duration::from_millis(100));
		std::fs::write(Dir.join("TranscodedWallpaper"), b"x").unwrap();
		let T = std::time::Instant::now();
		while Hits.load(Ordering::SeqCst) == 0 && T.elapsed() < Duration::from_secs(5) {
			std::thread::sleep(Duration::from_millis(20));
		}
		assert!(Hits.load(Ordering::SeqCst) >= 1, "the folder watch reports a write");
		drop(Guard);
		let _ = std::fs::remove_dir_all(&Dir);
		let _ = SystemWatch::standard();

	}
}
