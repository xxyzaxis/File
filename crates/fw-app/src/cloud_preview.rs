use super::*;
use crate::hyperdrive::transfer::temp::{self, Copies};
use crate::folder_view::QUICK_LOOK_OPEN;
use fw_core::{Entry, hyperdrive::CloudPath};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::time::Duration;

#[derive(Clone, PartialEq, Eq)]
struct Key {
	view: u64,
	service: u64,
	listing: u64,
	file: CloudPath,
	size: Option<u64>,
	modified: i64,
}

fn accepts(key: &Key, Current: Option<&Key>, Expected: &Arc<AtomicBool>, Reply: &Arc<AtomicBool>) -> bool {
	Current == Some(key) && Arc::ptr_eq(Expected, Reply) && !Reply.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
	Pane,
	Space,
	DirectLook,
}

enum State {
	Ask,
	Loading,
	Failed(String),
	Ready(Copies),
}

pub(super) struct CloudPreview {
	key: Key,
	entry: Entry,
	state: State,
	stop: Arc<AtomicBool>,
	tracked: Option<Arc<AtomicBool>>,
	action: Option<Action>,
	follow_from: Option<PathBuf>,
}

impl Drop for CloudPreview {
	fn drop(&mut self) {

		self.stop.store(true, Ordering::Relaxed);
		if let Some(Cancel) = &self.tracked { Cancel.store(true, Ordering::Relaxed); }

	}
}

impl CloudPreview {
	fn new(key: Key, entry: Entry) -> Self {
		Self { key, entry, state: State::Ask, stop: Arc::default(), tracked: None, action: None, follow_from: None }
	}

	pub(super) fn target(&self) -> Option<(PathBuf, Entry)> {

		let State::Ready(Copies) = &self.state else { return None };
		let mut entry = self.entry.clone();
		entry.size = Copies.bytes;
		Some((Copies.paths[0].clone(), entry))

	}

	fn show(&mut self, action: Option<Action>, Cx: &App) {

		let State::Ready(Copies) = &mut self.state else { return };
		let Path = Copies.paths[0].clone();
		let Settings = Cx.global::<crate::settings::Settings>();
		if action == Some(Action::Space) && Settings.space_quicklook {
			Copies.retain();
			crate::quicklook::space(Path, PathBuf::from(&Settings.quicklook_path));
			return;
		}
		if action == Some(Action::Space) && Settings.space_seer {
			Copies.retain();
			crate::seer::space(Path);
			return;
		}
		let Open = QUICK_LOOK_OPEN.load(Ordering::Relaxed);
		let Explicit = matches!(action, Some(Action::Space | Action::DirectLook));
		if !Settings.directlook_enabled || !Explicit && !Open { return; }
		let Address = self.key.file.address();
		let mut Last = LOOK_FOLLOWED.lock().unwrap();
		if !Explicit && (self.follow_from.is_none() || *Last != self.follow_from || Last.as_ref() == Some(&Address)) {
			return;
		}
		self.follow_from = Some(Address.clone());
		*Last = Some(Address);
		drop(Last);
		Copies.retain();
		let Follow = Open && action != Some(Action::Space);
		use crate::look::ipc::{Msg, send};
		send(if Follow { Msg::Follow(Path) } else { Msg::Toggle(Path) }, !Follow);
		QUICK_LOOK_OPEN.store(true, Ordering::Relaxed);

	}

	pub(super) fn placeholder(&self, P: &Palette, Cx: &Context<Workspace>) -> Option<AnyElement> {

		let mut Panel = v_flex().size_full().items_center().justify_center().gap_2().p_3()
			.text_color(P.text_secondary).text_size(px(13.)).overflow_hidden();
		match &self.state {
			State::Ready(_) => return None,
			State::Loading => return Some(Panel.child(format!("hyperdrive · {}", t!("İndiriliyor"))).into_any_element()),
			State::Failed(Reason) => Panel = Panel.child(Reason.clone()),
			State::Ask => {}
		}
		let mut Label = t!("İndir ve önizle").to_string();
		if let Some(Size) = self.key.size { Label.push_str(&format!(" ({})", format::size(Size))); }
		let key = self.key.clone();
		Some(Panel.child(div().id("hyperdrive-preview").role(Role::Button).aria_label(Label.clone())
			.cursor_pointer().px_3().py_2().rounded(theme::RADIUS).text_color(P.accent)
			.hover(|S| S.bg(P.hover)).child(Label)
			.on_click(Cx.listener(move |This, _, _, Cx| {
				if This.cloud_key(Cx).is_some_and(|(K, _)| K == key) {
					This.request_cloud_preview(Action::Pane, Cx);
				}
			}))).into_any_element())

	}
}

impl Workspace {
	fn cloud_key(&self, Cx: &App) -> Option<(Key, Entry)> {

		let View = self.active_tab();
		let (Service, Listing, File, Size, entry) = View.read(Cx).cloud_file()?;
		Some((Key { view: View.entity_id().as_u64(), service: Service, listing: Listing, file: File, size: Size, modified: entry.modified_ms }, entry))

	}

	fn cloud_finished(&mut self, Stop: &Arc<AtomicBool>, Result: Result<Copies, String>, Cx: &mut Context<Self>) {

		let Current = self.cloud_key(Cx);
		let Some(Preview) = &mut self.cloud_preview else { return };
		if !accepts(&Preview.key, Current.as_ref().map(|(K, _)| K), &Preview.stop, Stop) { return; }
		let action = Preview.action.take();
		Preview.state = match Result {
			Ok(Files) => State::Ready(Files),
			Err(_) if Preview.tracked.as_ref().is_some_and(|C| C.load(Ordering::Relaxed)) => State::Ask,
			Err(Reason) => State::Failed(Reason),
		};
		Preview.tracked = None;
		Preview.show(action, Cx);
		Cx.notify();

	}

	pub(super) fn request_cloud_preview(&mut self, action: Action, Cx: &mut Context<Self>) {

		let Some((key, entry)) = self.cloud_key(Cx) else { return };
		let Settings = Cx.global::<crate::settings::Settings>();
		if action == Action::Space && !Settings.space_quicklook && !Settings.space_seer && !Settings.directlook_enabled { return; }
		if let Some(Preview) = &mut self.cloud_preview && Preview.key == key && matches!(Preview.state, State::Ready(_)) {
			Preview.show(Some(action), Cx);
			Cx.notify();
			return;
		}
		self.cloud_preview = None;
		let mut Preview = CloudPreview::new(key.clone(), entry);
		Preview.action = Some(action);
		Preview.state = State::Loading;
		let This = Cx.entity().downgrade();
		let Token = Preview.stop.clone();
		let Cancel = temp::tracked(key.service, vec![key.file], Cx, move |Copies, Cx| {
			let _ = This.update(Cx, |Ws, Cx| {
				Ws.cloud_finished(&Token, Copies.ok_or_else(|| t!("hyperdrive dosyayı indiremedi.").to_string()), Cx);
			});
		});
		if let Some(Cancel) = Cancel {
			Preview.tracked = Some(Cancel);
		} else {
			return;
		}
		self.cloud_preview = Some(Preview);
		Cx.notify();

	}

	pub(super) fn sync_cloud_preview(&mut self, Pane: bool, Active: bool, Cx: &mut Context<Self>) {

		let Some((key, entry)) = self.cloud_key(Cx) else {
			self.cloud_preview = None;
			return;
		};
		let Open = QUICK_LOOK_OPEN.load(Ordering::Relaxed);
		if self.cloud_preview.as_ref().is_some_and(|P| P.key != key) { self.cloud_preview = None; }
		let FollowFrom = if Open {
			let Last = LOOK_FOLLOWED.lock().unwrap();
			let Ours = self.cloud_preview.as_ref().and_then(|P| P.follow_from.as_ref());
			if Active || Ours == Last.as_ref() { Last.clone() } else { None }
		} else { None };
		if !Pane && FollowFrom.is_none() && !self.cloud_preview.as_ref().is_some_and(|P| matches!(P.action, Some(Action::Space | Action::DirectLook))) {
			self.cloud_preview = None;
			return;
		}
		if let Some(Preview) = &mut self.cloud_preview {
			Preview.follow_from = FollowFrom;
			if Preview.follow_from.is_some() && Active { Preview.show(None, Cx); }
			return;
		}
		let mut Preview = CloudPreview::new(key.clone(), entry);
		Preview.follow_from = FollowFrom;
		if temp::automatic(key.size) {
			Preview.state = State::Loading;
			let Stop = Preview.stop.clone();
			Cx.spawn(async move |This, Cx| {
				Cx.background_executor().timer(Duration::from_millis(250)).await;
				if Stop.load(Ordering::Relaxed) { return; }
				let Cancel = Stop.clone();
				let (Tx, Rx) = futures::channel::oneshot::channel();
				let _ = std::thread::Builder::new().name("hyperdrive-preview".into()).spawn(move || {
					let Tracker = fw_win::fileops::Tracker::new(Box::new(|_, _, _| {}), Cancel);
					let Result = temp::download(key.service, vec![key.file], true, &Tracker);
					let _ = Tx.send(Result);
				});
				let Result = match Rx.await {
					Ok(Ok(Some(Files))) => Ok(Files),
					Ok(Err(E)) => Err(E.to_string()),
					_ => Err(t!("hyperdrive dosyayı indiremedi.").to_string()),
				};
				let _ = This.update(Cx, |Ws, Cx| Ws.cloud_finished(&Stop, Result, Cx));
			}).detach();
		}
		self.cloud_preview = Some(Preview);

	}
}

#[cfg(test)]
mod tests {
	use super::{Arc, AtomicBool, CloudPath, Key, Ordering, accepts};

	#[test]
	fn a_late_download_cannot_open_another_selection_or_a_second_request() {

		let File = CloudPath::root("work").unwrap().child("photo.jpg").unwrap();
		let key = Key { view: 1, service: 2, listing: 3, file: File, size: Some(4), modified: 5 };
		let Flag: Arc<AtomicBool> = Arc::default();
		let Valid = |Current: Option<&Key>| accepts(&key, Current, &Flag, &Flag);
		assert!(Valid(Some(&key)));
		assert!(!Valid(None));
		for Stale in [
			Key { view: 2, ..key.clone() },
			Key { service: 3, ..key.clone() },
			Key { listing: 4, ..key.clone() },
			Key { file: CloudPath::root("home").unwrap().child("photo.jpg").unwrap(), ..key.clone() },
			Key { size: None, ..key.clone() },
			Key { modified: 6, ..key.clone() },
		] {
			assert!(!Valid(Some(&Stale)));
		}
		assert!(!accepts(&key, Some(&key), &Flag, &Arc::default()));
		Flag.store(true, Ordering::Relaxed);
		assert!(!Valid(Some(&key)));

	}
}
