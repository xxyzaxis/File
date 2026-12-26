use std::sync::Arc;

use crossbeam_channel::Receiver;

use super::fakes::FakeOwners;
use super::model::{IconBitmap, ImageUpdate, Prepared, TrayEvent};
use super::shared::Shared;
use super::view::TrayView;
use crate::tray_wire::notify::{DataTier, Nim, NotifyIconData, NotifyIconRequest, nif, nis};
use crate::tray_wire::{IconVersion, WireGuid};

#[derive(Clone, Copy, Debug)]
pub struct IconRef {
	pub hwnd: u32,
	pub uid: u32,
	pub guid: Option<WireGuid>,
}

#[derive(Clone, Debug)]
pub struct IconSpec {
	pub hwnd: u32,
	pub uid: u32,
	pub pid: u32,
	pub exe: String,
	pub tip: String,
	pub guid: Option<WireGuid>,
	pub picture: Option<(u32, u32, Vec<u8>)>,
	pub version: IconVersion,
}

impl IconSpec {
	pub fn new(Hwnd: u32, Uid: u32, Pid: u32, Exe: &str, Tip: &str) -> IconSpec {
		IconSpec { hwnd: Hwnd, uid: Uid, pid: Pid, exe: Exe.to_string(), tip: Tip.to_string(), guid: None, picture: None, version: IconVersion::V0 }
	}

	pub fn as_ref(&self) -> IconRef {
		IconRef { hwnd: self.hwnd, uid: self.uid, guid: self.guid }
	}
}

pub struct FakeHost {
	pub shared: Arc<Shared>,
	pub owners: FakeOwners,
	pub view: TrayView,
	pub events: Receiver<TrayEvent>,
}

fn data(R: IconRef, Flags: u32) -> NotifyIconData {

	let (Flags, Guid) = match R.guid {
		Some(G) => (Flags | nif::GUID, G),
		None => (Flags, WireGuid::default()),
	};
	NotifyIconData {
		cb_size: 956,
		hwnd: R.hwnd,
		uid: R.uid,
		flags: Flags,
		callback_message: 0x8005,
		icon: 0,
		tip: String::new(),
		state: 0,
		state_mask: 0,
		info: String::new(),
		timeout_or_version: 0,
		info_title: String::new(),
		info_flags: 0,
		guid: Guid,
		balloon_icon: 0,
		tier: DataTier::Full,
	}

}

fn request(M: Nim, D: NotifyIconData) -> NotifyIconRequest {
	NotifyIconRequest { message: M, data: D, trailing_len: 0, trailing_word: None }
}

fn bitmap(P: &(u32, u32, Vec<u8>)) -> Arc<IconBitmap> {
	Arc::new(IconBitmap::new(P.0, P.1, P.2.clone()).expect("a test picture within bounds"))
}

impl FakeHost {
	pub fn new(LogOnly: bool) -> FakeHost {

		let (shared, Events) = Shared::new();
		let shared = Arc::new(shared);
		let Owners = FakeOwners::new();
		let View = TrayView::new(shared.clone(), Arc::new(Owners.clone()), LogOnly);
		FakeHost { shared, owners: Owners, view: View, events: Events }

	}

	pub fn add(&self, Spec: &IconSpec) {

		self.owners.add_window(Spec.hwnd as isize, Spec.pid);
		let mut Flags = nif::MESSAGE | nif::TIP;
		if Spec.picture.is_some() {
			Flags |= nif::ICON;
		}
		let mut D = data(Spec.as_ref(), Flags);
		D.tip = Spec.tip.clone();
		let Image = Spec.picture.as_ref().map_or(ImageUpdate::Keep, |P| ImageUpdate::Set(bitmap(P)));
		self.shared.apply(&request(Nim::Add, D), Prepared { image: Image, owner: Some((Spec.pid, Spec.exe.clone())), ..Default::default() });
		if Spec.version != IconVersion::V0 {
			let mut V = data(Spec.as_ref(), 0);
			V.timeout_or_version = Spec.version.raw();
			self.shared.apply(&request(Nim::SetVersion, V), Prepared::default());
		}

	}

	pub fn set_tip(&self, R: IconRef, Tip: &str) {

		let mut D = data(R, nif::TIP);
		D.tip = Tip.to_string();
		self.shared.apply(&request(Nim::Modify, D), Prepared::default());

	}

	pub fn set_picture(&self, R: IconRef, Picture: &(u32, u32, Vec<u8>)) {
		self.shared.apply(&request(Nim::Modify, data(R, nif::ICON)), Prepared { image: ImageUpdate::Set(bitmap(Picture)), ..Default::default() });
	}

	pub fn balloon(&self, R: IconRef) {

		let mut D = data(R, nif::INFO);
		D.info = "x".into();
		D.info_title = "y".into();
		self.shared.apply(&request(Nim::Modify, D), Prepared::default());

	}

	pub fn set_hidden(&self, R: IconRef, Hidden: bool) {

		let mut D = data(R, nif::STATE);
		D.state = if Hidden { nis::HIDDEN } else { 0 };
		D.state_mask = nis::HIDDEN;
		self.shared.apply(&request(Nim::Modify, D), Prepared::default());

	}

	pub fn delete(&self, R: IconRef) {
		self.shared.apply(&request(Nim::Delete, data(R, 0)), Prepared::default());
	}

	pub fn rects(&self) -> Vec<(i32, i32, i32, i32)> {
		self.shared.state.lock().rects.values().map(|R| (R.left, R.top, R.right, R.bottom)).collect()
	}

	pub fn sent(&self) -> Vec<(isize, u32, usize, isize)> {
		self.owners.sent()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_added_icon_is_in_the_snapshot_with_its_owner_and_picture() {

		let H = FakeHost::new(false);
		let mut Spec = IconSpec::new(0x10, 3, 77, "mail.exe", "Posta");
		Spec.picture = Some((2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]));
		H.add(&Spec);
		let Snap = H.view.snapshot();
		assert_eq!(Snap.icons.len(), 1);
		let I = &Snap.icons[0];
		assert_eq!((I.hwnd, I.uid, I.owner_pid, I.owner_exe.as_str(), I.tip.as_str()), (0x10, 3, 77, "mail.exe", "Posta"));
		assert_eq!(I.image.as_ref().map(|b| (b.width, b.height)), Some((2, 1)));
		assert!(matches!(H.events.try_recv(), Ok(TrayEvent::Added(_))));

	}

	#[test]
	fn a_guid_icon_is_keyed_by_its_guid_and_can_be_hidden_and_deleted() {

		let H = FakeHost::new(false);
		let mut Spec = IconSpec::new(0x10, 3, 77, "mail.exe", "Posta");
		Spec.guid = Some(WireGuid::from_parts(1, 2, 3, [4; 8]));
		H.add(&Spec);
		H.set_hidden(Spec.as_ref(), true);
		assert!(H.view.snapshot().icons[0].hidden());
		H.set_hidden(Spec.as_ref(), false);
		assert!(!H.view.snapshot().icons[0].hidden());
		H.delete(Spec.as_ref());
		assert!(H.view.snapshot().icons.is_empty());

	}
}
