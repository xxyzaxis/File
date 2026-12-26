use super::*;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(250);

#[derive(Clone, PartialEq, Eq)]
struct Key {
	view: u64,
	parsing: String,
	size: Option<u64>,
	modified: i64,
}

enum State {
	Copying,
	TooLarge,
	Failed,
	Ready(PathBuf),
}

pub(super) struct DevicePreview {
	key: Key,
	entry: fw_core::Entry,
	state: State,
	stop: Arc<AtomicBool>,
}

impl Drop for DevicePreview {
	fn drop(&mut self) {

		self.stop.store(true, Ordering::Relaxed);
		if let State::Ready(Path) = &self.state
			&& let Some(Dir) = Path.parent().map(Path::to_path_buf)
		{
			std::thread::spawn(move || {
				std::thread::sleep(Duration::from_secs(2));
				let _ = std::fs::remove_dir_all(Dir);
			});
		}

	}
}

fn copies(Size: Option<u64>) -> bool {
	Size.is_some_and(|N| N <= crate::archive_view::PREVIEW_EXTRACT_MAX)
}

fn copy_one(Parsing: &str) -> Option<PathBuf> {

	use windows::Win32::UI::Shell::FOF_NO_UI;
	let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_nanos());
	let Dest = crate::archive_view::temp_root().join(format!("cihaz-onizleme-{Stamp:x}"));
	std::fs::create_dir_all(&Dest).ok()?;
	if let Err(E) = fw_win::fileops::shell_copy(&[PathBuf::from(Parsing)], &Dest, FOF_NO_UI.0 as u32) {
		log::warn!("device preview: the file could not be copied off the device: {E:#}");
		let _ = std::fs::remove_dir_all(&Dest);
		return None;
	}
	let Copy = std::fs::read_dir(&Dest).ok()?.flatten().map(|E| E.path()).find(|P| P.is_file());
	if Copy.is_none() {
		let _ = std::fs::remove_dir_all(&Dest);
	}
	Copy

}

impl DevicePreview {
	pub(super) fn target(&self) -> Option<(PathBuf, fw_core::Entry)> {

		let State::Ready(Path) = &self.state else { return None };
		Some((Path.clone(), self.entry.clone()))

	}

	pub(super) fn placeholder(&self, P: &Palette) -> Option<AnyElement> {

		let Note = match &self.state {
			State::Ready(_) => return None,
			State::Copying => Some(t!("Kopyalanıyor").to_string()),
			State::TooLarge => Some(t!("Boyut çok büyük").to_string()),
			State::Failed => None,
		};
		let mut Panel = v_flex().size_full().items_center().justify_center().gap_2().p_3()
			.text_color(P.text_secondary).text_size(px(13.)).overflow_hidden()
			.child(div().text_color(P.text).child(self.entry.name.to_string()));
		if let Some(Size) = self.key.size {
			Panel = Panel.child(format::size(Size));
		}
		if let Some(Note) = Note {
			Panel = Panel.child(Note);
		}
		Some(Panel.into_any_element())

	}
}

impl Workspace {
	fn device_key(&self, Cx: &App) -> Option<(Key, fw_core::Entry)> {

		let View = self.active_tab();
		let (Parsing, Size, Entry) = View.read(Cx).device_file()?;
		Some((Key { view: View.entity_id().as_u64(), parsing: Parsing, size: Size, modified: Entry.modified_ms }, Entry))

	}

	pub(super) fn sync_device_preview(&mut self, Pane: bool, Cx: &mut Context<Self>) {

		let Some((Key, Entry)) = self.device_key(Cx).filter(|_| Pane) else {
			self.device_preview = None;
			return;
		};
		if self.device_preview.as_ref().is_some_and(|P| P.key == Key) {
			return;
		}
		let TooLarge = !copies(Key.size);
		let Preview = DevicePreview { key: Key.clone(), entry: Entry, state: if TooLarge { State::TooLarge } else { State::Copying }, stop: Arc::default() };
		if !TooLarge {
			let Stop = Preview.stop.clone();
			let Parsing = Key.parsing.clone();
			Cx.spawn(async move |This, Cx| {
				Cx.background_executor().timer(SETTLE).await;
				if Stop.load(Ordering::Relaxed) { return; }
				let (Tx, Rx) = futures::channel::oneshot::channel();
				let _ = std::thread::Builder::new().name("device-preview".into()).spawn(move || {
					let _ = Tx.send(copy_one(&Parsing));
				});
				let Copy = Rx.await.ok().flatten();
				let _ = This.update(Cx, |Ws, Cx| {
					match Ws.device_preview.as_mut() {
						Some(P) if P.key == Key && !Stop.load(Ordering::Relaxed) => {
							P.state = Copy.map_or(State::Failed, State::Ready);
							Cx.notify();
						}
						_ => if let Some(Dir) = Copy.as_deref().and_then(Path::parent).map(Path::to_path_buf) {
							Cx.background_spawn(async move { let _ = std::fs::remove_dir_all(Dir); }).detach();
						},
					}
				});
			}).detach();
		}
		self.device_preview = Some(Preview);

	}
}

#[cfg(test)]
mod tests {
	use super::copies;

	#[test]
	fn only_a_file_of_known_and_modest_size_is_copied_off_the_device() {

		assert!(copies(Some(3 << 20)), "a photo");
		assert!(copies(Some(crate::archive_view::PREVIEW_EXTRACT_MAX)));
		assert!(!copies(Some(crate::archive_view::PREVIEW_EXTRACT_MAX + 1)), "a long video");
		assert!(!copies(None), "a device that gave no size");

	}
}
