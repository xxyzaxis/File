use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{RecvTimeoutError, Receiver};
use fw_win::desktop::regnotify::{RegWatch, watch_keys_with};
use fw_win::desktop::themewall::{self, ThemeSlideshow};
use fw_win::shellhost::ShellMode;

const WALLPAPERS: &str = fw_core::desktop::wallpaper::KEY_WALLPAPERS;

static WATCH: Mutex<Option<RegWatch>> = Mutex::new(None);

const THEME_SETTLES: Duration = Duration::from_secs(10);

struct ActiveSlideshow {
	theme: PathBuf,
	slideshow: ThemeSlideshow,
	next_at: Instant,
}

pub fn watch() {

	let Initial = themewall::current_theme();
	let Last: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(Initial.clone()));
	let (Tx, Rx) = crossbeam_channel::unbounded();
	let ChangedTx = Tx.clone();
	let W = watch_keys_with(
		&[r"Software\Microsoft\Windows\CurrentVersion\Themes", WALLPAPERS],
		false,
		Arc::new(move |Key| {
			let Now = themewall::current_theme();
			let Changed = Key == r"Software\Microsoft\Windows\CurrentVersion\Themes";
			if Changed {
				let mut Seen = Last.lock().unwrap_or_else(|E| E.into_inner());
				if *Seen == Now {
					return;
				}
				Seen.clone_from(&Now);
			}
			if let Err(E) = ChangedTx.send((Now, Changed)) {
				log::warn!("shell: theme wallpaper update was not queued: {E}");
			}
		}),
	);
	*WATCH.lock().unwrap_or_else(|E| E.into_inner()) = Some(W);
	if let Err(E) = Tx.send((Initial, false)) {
		log::warn!("shell: initial theme wallpaper was not queued: {E}");
	}
	if let Err(E) = std::thread::Builder::new().name("fw-theme-wallpaper".into()).spawn(move || follow_theme(Rx)) {
		log::warn!("shell: theme wallpaper follower could not start: {E}");
	}

}

fn follow_theme(Rx: Receiver<(Option<PathBuf>, bool)>) {

	let mut Active: Option<ActiveSlideshow> = None;
	let mut ChosenAt: Option<Instant> = None;
	loop {
		let Wait = Active
			.as_ref()
			.map(|S| S.next_at.saturating_duration_since(Instant::now()))
			.unwrap_or(Duration::from_secs(24 * 60 * 60));
		match Rx.recv_timeout(Wait) {
			Ok((Theme, Changed)) => {
				if Changed {
					ChosenAt = Some(Instant::now());
				}
				let Fresh = ChosenAt.is_some_and(|T| T.elapsed() < THEME_SETTLES);
				Active = Theme.and_then(|Theme| configure_theme(Theme, Changed, Fresh));
				if Active.is_some() {
					ChosenAt = None;
				}
			}
			Err(RecvTimeoutError::Timeout) => {
				let Some(Slideshow) = Active.as_mut() else { continue };
				if !themewall::windows_slideshow_active() {
					log::info!("shell: theme slideshow stopped because Windows is no longer using a slideshow background");
					Active = None;
					continue;
				}
				match themewall::slideshow(&Slideshow.theme) {
					Ok(Some(Latest)) => Slideshow.slideshow = Latest,
					Ok(None) => {
						log::warn!("shell: the active theme no longer has a slideshow");
						Active = None;
						continue;
					}
					Err(Why) => {
						log::warn!("shell: the active theme slideshow could not be reread: {Why}");
						Active = None;
						continue;
					}
				}
				if super::live::current() == Some(ShellMode::Shell)
					&& themewall::shows_slideshow(&Slideshow.slideshow, themewall::current_wallpaper().as_deref())
				{
					if let Err(Why) = advance(&Slideshow.theme, &Slideshow.slideshow) {
						log::warn!("shell: slideshow did not advance: {Why}");
					}
				}
				Slideshow.next_at = Instant::now() + Duration::from_millis(Slideshow.slideshow.interval_ms);
			}
			Err(RecvTimeoutError::Disconnected) => return,
		}
	}

}

fn configure_theme(Theme: PathBuf, Changed: bool, Fresh: bool) -> Option<ActiveSlideshow> {

	if super::live::current() != Some(ShellMode::Shell) {
		return None;
	}
	match themewall::slideshow(&Theme) {
		Ok(Some(Slideshow)) => {
			if !themewall::windows_slideshow_active() {
				log::info!("shell: theme slideshow was not started because Windows is not using a slideshow background");
				return None;
			}
			if Fresh {
				let Some(Picture) = themewall::next_picture(&Slideshow, None, random_seed()) else { return None };
				if let Err(Why) = themewall::apply_slideshow_picture(&Theme, &Picture) {
					log::info!("shell: slideshow was left as it is: {Why}");
					return None;
				}
			}
			log::info!("shell: the theme slideshow is running");
			Some(ActiveSlideshow { theme: Theme, next_at: Instant::now() + Duration::from_millis(Slideshow.interval_ms), slideshow: Slideshow })
		}
		Ok(None) => {
			if !Changed {
				return None;
			}
			match themewall::apply(&Theme) {
				Ok(_) => log::info!("shell: a theme was chosen, its wallpaper is on the desktop"),
				Err(Why) => log::info!("shell: a theme was chosen, its wallpaper was left as it is: {Why}"),
			}
			None
		}
		Err(Why) => {
			log::info!("shell: a theme was chosen, its wallpaper was left as it is: {Why}");
			None
		}
	}

}

fn advance(Theme: &std::path::Path, Slideshow: &ThemeSlideshow) -> Result<(), String> {

	if !themewall::windows_slideshow_active() {
		return Err("Windows is no longer using a slideshow background".into());
	}
	let Some(Picture) = themewall::next_picture(Slideshow, themewall::current_wallpaper().as_deref(), random_seed()) else {
		return Err("the theme slideshow has no pictures".into());
	};
	themewall::apply_slideshow_picture(Theme, &Picture).map(|_| ())

}

fn random_seed() -> u64 {
	SystemTime::now().duration_since(UNIX_EPOCH).map(|D| D.as_nanos() as u64).unwrap_or(0)
}

pub fn advance_slideshow() -> anyhow::Result<bool> {

	if super::live::current() != Some(ShellMode::Shell) {
		return Ok(false);
	}
	if !themewall::windows_slideshow_active() {
		return Ok(true);
	}
	let Some(Theme) = themewall::current_theme() else { return Ok(false) };
	let Some(Slideshow) = themewall::slideshow(&Theme).map_err(|E| anyhow::anyhow!("{E}"))? else { return Ok(false) };
	advance(&Theme, &Slideshow).map_err(|E| anyhow::anyhow!("{E}"))?;
	Ok(true)

}
