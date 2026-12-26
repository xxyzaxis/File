use std::path::{Path, PathBuf};

use gpui::App;

use crate::settings::NamedSession;

const KEPT_MS: i64 = 60 * 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct SavedWindow {
	pub session: NamedSession,
	pub bounds: Option<[f32; 5]>,
	pub display: Option<(String, [f32; 2])>,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Saved {
	at_ms: i64,
	windows: Vec<SavedWindow>,
}

fn file() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("windows-after-restart.json"))
}

pub(crate) fn remember(Cx: &mut App) {

	let Windows = crate::workspace::windows_to_save(Cx);
	let Some(path) = file() else { return };
	if let Err(E) = write(&path, Windows, chrono::Utc::now().timestamp_millis()) {
		log::warn!("restart: the open windows were not written down: {E}");
	}

}

#[cfg(windows)]
pub(crate) fn forget() {
	if let Some(path) = file() {
		let _ = std::fs::remove_file(path);
	}
}

pub(crate) fn reopen(Cx: &mut App) -> usize {

	let Windows = file().map(|P| take(&P, chrono::Utc::now().timestamp_millis())).unwrap_or_default();
	Windows.into_iter().filter(|W| crate::open_saved_window(W.clone(), Cx)).count()

}

fn write(path: &Path, Windows: Vec<SavedWindow>, AtMs: i64) -> std::io::Result<()> {

	if Windows.is_empty() {
		return match std::fs::remove_file(path) {
			Err(E) if E.kind() != std::io::ErrorKind::NotFound => Err(E),
			_ => Ok(()),
		};
	}
	if let Some(Dir) = path.parent() {
		std::fs::create_dir_all(Dir)?;
	}
	std::fs::write(path, serde_json::to_vec(&Saved { at_ms: AtMs, windows: Windows })?)

}

fn take(path: &Path, NowMs: i64) -> Vec<SavedWindow> {

	let Ok(Bytes) = std::fs::read(path) else { return Vec::new() };
	if let Err(E) = std::fs::remove_file(path) {
		log::warn!("restart: {} could not be removed, its windows are not opened: {E}", path.display());
		return Vec::new();
	}
	let Saved: Saved = serde_json::from_slice(&Bytes).unwrap_or_default();
	if (NowMs - Saved.at_ms).abs() > KEPT_MS {
		return Vec::new();
	}
	Saved.windows.into_iter().filter(|W| !W.session.tabs.is_empty()).collect()

}

#[cfg(test)]
mod tests {
	use super::*;

	struct Folder(PathBuf);

	impl Folder {
		fn new() -> Self {

			static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
			let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
			let Dir = std::env::temp_dir().join(format!("fw-restart-windows-{}-{n}", std::process::id()));
			std::fs::create_dir_all(&Dir).unwrap();
			Self(Dir)

		}
	}

	impl Drop for Folder {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	fn window(Tabs: &[&str]) -> SavedWindow {
		SavedWindow {
			session: NamedSession { tabs: Tabs.iter().map(|T| T.to_string()).collect(), active: Tabs.len().saturating_sub(1), ..Default::default() },
			bounds: Some([-1200., 40.5, 900., 600., 1.]),
			display: Some(("a-display".into(), [80., 40.5])),
		}
	}

	#[test]
	fn every_window_comes_back_once() {

		let Dir = Folder::new();
		let path = Dir.0.join("foldwick").join("windows-after-restart.json");
		let Open = vec![window(&["C:\\Work", "D:\\Photos"]), window(&[""])];
		write(&path, Open.clone(), 1_000).unwrap();
		assert_eq!(take(&path, 61_000), Open, "in their order, the one in front last");
		assert!(!path.exists());
		assert!(take(&path, 61_000).is_empty(), "the start after that one opens as the setting says");

	}

	#[test]
	fn an_old_or_damaged_file_opens_nothing_and_is_gone() {

		let Dir = Folder::new();
		let path = Dir.0.join("windows-after-restart.json");
		write(&path, vec![window(&["C:\\"])], 0).unwrap();
		assert!(take(&path, KEPT_MS + 1).is_empty());
		assert!(!path.exists());
		std::fs::write(&path, "{\"at_ms\": 5, \"windows\": [{").unwrap();
		assert!(take(&path, 5).is_empty());
		assert!(!path.exists());

	}

	#[test]
	fn a_restart_with_no_window_open_leaves_no_file() {

		let Dir = Folder::new();
		let path = Dir.0.join("windows-after-restart.json");
		write(&path, Vec::new(), 1).unwrap();
		write(&path, vec![window(&["C:\\"])], 1).unwrap();
		write(&path, Vec::new(), 2).unwrap();
		assert!(!path.exists());

	}
}
