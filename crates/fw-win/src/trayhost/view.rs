use std::sync::Arc;

use super::clicks::{self, ClickOutcome, ClickRequest, OwnerRef};
use super::model::{IconId, Snapshot};
use super::shared::{Counts, Shared};
use super::traits::OwnerSend;
use crate::tray_wire::Rect;

#[derive(Clone)]
pub struct TrayView {
	shared: Arc<Shared>,
	owners: Arc<dyn OwnerSend>,
	log_only: bool,
}

impl TrayView {
	pub fn new(shared: Arc<Shared>, Owners: Arc<dyn OwnerSend>, LogOnly: bool) -> TrayView {
		TrayView { shared, owners: Owners, log_only: LogOnly }
	}

	pub fn log_only(&self) -> bool {
		self.log_only
	}

	pub fn generation(&self) -> u64 {
		self.shared.generation()
	}

	pub fn snapshot(&self) -> Snapshot {
		self.shared.snapshot()
	}

	pub fn snapshot_if_changed(&self, Last: u64) -> Option<Snapshot> {
		self.shared.snapshot_if_changed(Last)
	}

	pub fn heartbeat(&self) -> u64 {
		self.shared.heartbeat()
	}

	pub fn counts(&self) -> Counts {
		self.shared.counters.snapshot()
	}

	pub fn icon_count(&self) -> usize {
		self.shared.icon_count(self.log_only)
	}

	pub fn set_icon_rects(&self, Rects: &[(IconId, Rect)]) {
		self.shared.set_icon_rects(Rects);
	}

	pub fn set_fallback_rect(&self, rect: Option<Rect>) {
		self.shared.set_fallback_rect(rect);
	}

	pub fn click(&self, Req: &ClickRequest) -> ClickOutcome {

		if self.log_only {
			return ClickOutcome::UnknownIcon;
		}
		clicks::deliver(&self.shared, &*self.owners, Req)

	}

	pub fn click_expecting(&self, Req: &ClickRequest, Expect: OwnerRef) -> ClickOutcome {

		if self.log_only {
			return ClickOutcome::UnknownIcon;
		}
		clicks::deliver_expecting(&self.shared, &*self.owners, Req, Some(Expect))

	}

	pub fn sweep(&self) -> usize {

		if self.log_only {
			return 0;
		}
		clicks::sweep(&self.shared, &*self.owners)

	}
}

#[cfg(test)]
mod tests {
	use super::super::fakes::FakeOwners;
	use super::super::model::{Prepared, test_util::*};
	use super::*;
	use crate::tray_wire::Point;
	use crate::tray_wire::click::HostEvent;
	use crate::tray_wire::notify::{Nim, nif};

	#[test]
	fn the_view_reads_the_model_and_clicks_through_the_owners() {

		let (S, _rx) = Shared::new();
		let S = Arc::new(S);
		let Owners = FakeOwners::new();
		Owners.add_window(0x40, 9);
		let V = TrayView::new(S.clone(), Arc::new(Owners.clone()), false);
		assert_eq!(V.generation(), 0);
		assert!(V.snapshot_if_changed(0).is_none());
		S.apply(&req(Nim::Add, data(0x40, 1, nif::MESSAGE)), Prepared { owner: Some((9, "x.exe".into())), ..Default::default() });
		let Snap = V.snapshot_if_changed(0).expect("changed");
		assert_eq!(Snap.icons.len(), 1);
		assert_eq!(V.icon_count(), 1);
		let Id = Snap.icons[0].id;
		let Out = V.click(&ClickRequest { id: Id, event: HostEvent::LeftClick, cursor: Point::default(), icon_top_left: Point::default(), opts: Default::default() });
		assert_eq!(Out, ClickOutcome::Sent(2));
		Owners.remove_window(0x40);
		assert_eq!(V.sweep(), 1);
		assert_eq!(V.icon_count(), 0);
		assert_eq!(V.counts().dead_dropped, 1);

	}

	#[test]
	fn a_log_only_view_has_nothing_to_click_or_sweep() {

		let (S, _rx) = Shared::new();
		let V = TrayView::new(Arc::new(S), Arc::new(FakeOwners::new()), true);
		assert!(V.log_only());
		assert_eq!(V.sweep(), 0);
		assert_eq!(V.click(&ClickRequest { id: IconId(1), event: HostEvent::LeftClick, cursor: Point::default(), icon_top_left: Point::default(), opts: Default::default() }), ClickOutcome::UnknownIcon);

	}
}
