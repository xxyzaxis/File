use super::model::IconId;
use super::shared::{Shared, bump};
use super::traits::OwnerSend;
use crate::tray_wire::Point;
use crate::tray_wire::click::{ClickOptions, HostEvent, IconRef, anchor_for, callbacks, callbacks_unknown, grants_foreground};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickRequest {
	pub id: IconId,
	pub event: HostEvent,
	pub cursor: Point,
	pub icon_top_left: Point,
	pub opts: ClickOptions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickOutcome {
	Sent(usize),
	UnknownIcon,
	NoCallback,
	OwnerGone,
	OwnerChanged,
	Failed { sent: usize },
}

pub fn owner_alive(Owners: &dyn OwnerSend, Hwnd: isize, Pid: u32) -> bool {
	Pid != 0 && Owners.is_window(Hwnd) && Owners.owner_pid(Hwnd) == Some(Pid)
}

pub type OwnerRef = (isize, u32);

pub fn deliver(shared: &Shared, Owners: &dyn OwnerSend, Req: &ClickRequest) -> ClickOutcome {
	deliver_expecting(shared, Owners, Req, None)
}

pub fn deliver_expecting(shared: &Shared, Owners: &dyn OwnerSend, Req: &ClickRequest, Expect: Option<OwnerRef>) -> ClickOutcome {

	let Found = {
		let St = shared.state.lock();
		St.model.get(Req.id).map(|I| (I.hwnd_handle(), I.uid, I.callback, I.version, I.version_known, I.owner_pid))
	};
	let Some((Hwnd, Uid, Callback, Version, VersionKnown, Pid)) = Found else { return ClickOutcome::UnknownIcon };
	if Expect.is_some_and(|E| E != (Hwnd, Pid)) {
		return ClickOutcome::OwnerChanged;
	}
	let Some(Callback) = Callback else { return ClickOutcome::NoCallback };
	if !owner_alive(Owners, Hwnd, Pid) {
		shared.drop_icon(Req.id);
		bump(&shared.counters.clicks_dropped);
		return ClickOutcome::OwnerGone;
	}
	if grants_foreground(Req.event) {
		Owners.allow_foreground(Owners.owner_pid(Hwnd).unwrap_or(Pid));
	}
	let Anchor = anchor_for(Req.event, Req.cursor, Req.icon_top_left);
	let mut Sent = 0;
	let List = if VersionKnown { callbacks(IconRef { uid: Uid, version: Version }, Req.event, Anchor, Req.opts) } else { callbacks_unknown(Uid, Req.event, Anchor, Req.opts) };
	for Cb in List {
		if !Owners.send_notify(Hwnd, Callback, Cb.wparam, Cb.lparam) {
			return ClickOutcome::Failed { sent: Sent };
		}
		Sent += 1;
		bump(&shared.counters.clicks_sent);
	}
	ClickOutcome::Sent(Sent)

}

pub fn sweep(shared: &Shared, Owners: &dyn OwnerSend) -> usize {

	let List = shared.state.lock().model.owners();
	let Dead: Vec<IconId> = List.into_iter().filter(|(_, Hwnd, Pid)| !owner_alive(Owners, *Hwnd, *Pid)).map(|(Id, _, _)| Id).collect();
	Dead.into_iter().filter(|Id| shared.drop_icon(*Id)).count()

}

#[cfg(test)]
mod tests {
	use super::super::fakes::FakeOwners;
	use super::super::model::Prepared;
	use super::super::model::test_util::*;
	use super::*;
	use crate::tray_wire::IconVersion;
	use crate::tray_wire::click::ev;
	use crate::tray_wire::notify::{Nim, nif};

	fn shared_with(Version: IconVersion, Hwnd: u32, Uid: u32, Pid: u32) -> (Shared, IconId) {

		let (S, _rx) = Shared::new();
		S.apply(&req(Nim::Add, data(Hwnd, Uid, nif::MESSAGE)), Prepared { owner: Some((Pid, "a.exe".into())), ..Default::default() });
		if Version != IconVersion::V0 {
			let mut D = data(Hwnd, Uid, 0);
			D.timeout_or_version = Version.raw();
			S.apply(&req(Nim::SetVersion, D), Prepared::default());
		}
		let Id = S.snapshot().icons[0].id;
		(S, Id)

	}

	fn click(Id: IconId, Event: HostEvent) -> ClickRequest {
		ClickRequest { id: Id, event: Event, cursor: Point { x: 500, y: 600 }, icon_top_left: Point { x: 490, y: 590 }, opts: ClickOptions::default() }
	}

	#[test]
	fn a_left_click_on_a_version_3_icon_is_down_up_select_with_the_foreground_first() {

		let (S, Id) = shared_with(IconVersion::V3, 0x1234, 7, 50);
		let O = FakeOwners::new();
		O.add_window(0x1234, 50);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::LeftClick)), ClickOutcome::Sent(3));
		let Log = O.log();
		assert_eq!(Log[0], "allow_foreground 50", "the foreground is handed over before the first message");
		assert_eq!(
			&Log[1..],
			&[
				format!("send {:#x} {:#x} {:#x} {:#x}", 0x1234, 0x8005, 7, ev::WM_LBUTTONDOWN),
				format!("send {:#x} {:#x} {:#x} {:#x}", 0x1234, 0x8005, 7, ev::WM_LBUTTONUP),
				format!("send {:#x} {:#x} {:#x} {:#x}", 0x1234, 0x8005, 7, ev::NIN_SELECT),
			]
		);

	}

	#[test]
	fn a_right_click_on_a_version_4_icon_packs_the_anchor_and_the_id() {

		let (S, Id) = shared_with(IconVersion::V4, 0x1234, 7, 50);
		let O = FakeOwners::new();
		O.add_window(0x1234, 50);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::RightClick)), ClickOutcome::Sent(3));
		let Sent = O.sent();
		assert_eq!(Sent[0], (0x1234, 0x8005, (600usize << 16) | 500, ((7isize) << 16) | ev::WM_RBUTTONDOWN as isize));
		assert_eq!(Sent[2], (0x1234, 0x8005, (600usize << 16) | 500, ((7isize) << 16) | ev::WM_CONTEXTMENU as isize));

	}

	#[test]
	fn an_icon_explorer_had_before_us_gets_a_right_click_a_version_4_program_can_read() {

		let (S, _rx) = Shared::new();
		let Refused = Prepared { owner: Some((77, "a.exe".into())), explorer_accepted: Some(false), ..Default::default() };
		S.apply(&req(Nim::Add, data(0x500, 9, nif::MESSAGE)), Refused);
		let Id = S.snapshot().icons[0].id;
		let O = FakeOwners::new();
		O.add_window(0x500, 77);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::RightClick)), ClickOutcome::Sent(3));
		let (Anchor, v4) = ((600usize << 16) | 500, |Event: u32| (9isize << 16) | Event as isize);
		assert_eq!(
			&O.log()[1..],
			&[
				format!("send {:#x} {:#x} {:#x} {:#x}", 0x500, 0x8005, 9, ev::WM_RBUTTONDOWN),
				format!("send {:#x} {:#x} {:#x} {:#x}", 0x500, 0x8005, 9, ev::WM_RBUTTONUP),
				format!("send {:#x} {:#x} {:#x} {:#x}", 0x500, 0x8005, Anchor, v4(ev::WM_CONTEXTMENU)),
			]
		);
		let mut D = data(0x500, 9, 0);
		D.timeout_or_version = 4;
		S.apply(&req(Nim::SetVersion, D), Prepared { explorer_accepted: Some(true), ..Default::default() });
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::RightClick)), ClickOutcome::Sent(3));
		assert_eq!(
			&O.log()[5..],
			&[
				format!("send {:#x} {:#x} {:#x} {:#x}", 0x500, 0x8005, Anchor, v4(ev::WM_RBUTTONDOWN)),
				format!("send {:#x} {:#x} {:#x} {:#x}", 0x500, 0x8005, Anchor, v4(ev::WM_RBUTTONUP)),
				format!("send {:#x} {:#x} {:#x} {:#x}", 0x500, 0x8005, Anchor, v4(ev::WM_CONTEXTMENU)),
			]
		);

	}

	#[test]
	fn a_keyboard_activation_anchors_at_the_icon_corner() {

		let (S, Id) = shared_with(IconVersion::V4, 0x1234, 7, 50);
		let O = FakeOwners::new();
		O.add_window(0x1234, 50);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::KeyboardSelect)), ClickOutcome::Sent(1));
		assert_eq!(O.sent()[0], (0x1234, 0x8005, (590usize << 16) | 490, ((7isize) << 16) | ev::NIN_KEYSELECT as isize));
		let (S0, Id0) = shared_with(IconVersion::V0, 0x1234, 7, 50);
		let O0 = FakeOwners::new();
		O0.add_window(0x1234, 50);
		assert_eq!(deliver(&S0, &O0, &click(Id0, HostEvent::KeyboardSelect)), ClickOutcome::Sent(2));
		assert_eq!(O0.sent()[0].2, 7);
		assert_eq!(O0.sent()[0].3, ev::WM_LBUTTONDOWN as isize);

	}

	#[test]
	fn a_double_click_and_a_middle_click() {

		let (S, Id) = shared_with(IconVersion::V0, 0x1234, 7, 50);
		let O = FakeOwners::new();
		O.add_window(0x1234, 50);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::DoubleClick)), ClickOutcome::Sent(2));
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::MiddleClick)), ClickOutcome::Sent(2));
		let Kinds: Vec<isize> = O.sent().iter().map(|S| S.3).collect();
		assert_eq!(Kinds, vec![ev::WM_LBUTTONDBLCLK as isize, ev::WM_LBUTTONUP as isize, ev::WM_MBUTTONDOWN as isize, ev::WM_MBUTTONUP as isize]);

	}

	#[test]
	fn hover_does_not_hand_over_the_foreground() {

		let (S, Id) = shared_with(IconVersion::V3, 0x1234, 7, 50);
		let O = FakeOwners::new();
		O.add_window(0x1234, 50);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::HoverMove)), ClickOutcome::Sent(1));
		assert!(!O.log().iter().any(|l| l.starts_with("allow_foreground")));

	}

	#[test]
	fn an_owner_that_is_gone_is_dropped_and_never_sent_to() {

		let (S, Id) = shared_with(IconVersion::V3, 0x1234, 7, 50);
		let O = FakeOwners::new();
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::LeftClick)), ClickOutcome::OwnerGone);
		assert!(O.log().is_empty(), "no message, no foreground grant: {:?}", O.log());
		assert!(S.snapshot().icons.is_empty());
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::LeftClick)), ClickOutcome::UnknownIcon);
		assert_eq!(S.counters.snapshot().clicks_dropped, 1);

	}

	#[test]
	fn a_click_expecting_one_owner_is_refused_when_the_icon_has_another_now() {

		let (S, Id) = shared_with(IconVersion::V3, 0x1234, 7, 50);
		let O = FakeOwners::new();
		O.add_window(0x1234, 50);
		assert_eq!(deliver_expecting(&S, &O, &click(Id, HostEvent::LeftClick), Some((0x1234, 50))), ClickOutcome::Sent(3));
		let Before = O.log().len();
		for Other in [(0x1234, 99), (0x4321, 50)] {
			assert_eq!(deliver_expecting(&S, &O, &click(Id, HostEvent::LeftClick), Some(Other)), ClickOutcome::OwnerChanged);
		}
		assert_eq!(O.log().len(), Before);
		assert_eq!(S.snapshot().icons.len(), 1);
		assert_eq!(deliver_expecting(&S, &O, &click(Id, HostEvent::LeftClick), None), ClickOutcome::Sent(3));

	}

	#[test]
	fn a_window_that_belongs_to_another_process_now_is_not_the_owner() {

		let (S, Id) = shared_with(IconVersion::V3, 0x1234, 7, 50);
		let O = FakeOwners::new();
		O.add_window(0x1234, 99);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::RightClick)), ClickOutcome::OwnerGone);
		assert!(O.sent().is_empty());
		assert!(S.snapshot().icons.is_empty());

	}

	#[test]
	fn an_owner_of_unknown_process_is_never_sent_to() {

		let (S, Id) = shared_with(IconVersion::V0, 0x1234, 7, 0);
		let O = FakeOwners::new();
		O.add_window(0x1234, 12345);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::LeftClick)), ClickOutcome::OwnerGone);
		assert!(O.log().is_empty(), "no foreground grant, no message: {:?}", O.log());
		assert!(S.snapshot().icons.is_empty());

	}

	#[test]
	fn no_callback_means_nothing_to_send() {

		let (S, _rx) = Shared::new();
		S.apply(&req(Nim::Add, data(1, 1, nif::TIP)), Prepared::default());
		let Id = S.snapshot().icons[0].id;
		let O = FakeOwners::new();
		O.add_window(1, 0);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::LeftClick)), ClickOutcome::NoCallback);
		assert!(O.log().is_empty());
		assert_eq!(S.snapshot().icons.len(), 1, "an icon without a callback is not dropped for that");

	}

	#[test]
	fn a_failed_send_stops_the_sequence() {

		let (S, Id) = shared_with(IconVersion::V3, 0x1234, 7, 50);
		let O = FakeOwners::new();
		O.add_window(0x1234, 50);
		O.fail_sends_after(1);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::LeftClick)), ClickOutcome::Failed { sent: 1 });
		assert_eq!(S.snapshot().icons.len(), 1, "a refused send (an elevated owner) does not drop the icon");

	}

	#[test]
	fn the_sweep_drops_the_dead_and_keeps_the_living() {

		let (S, _rx) = Shared::new();
		for (H, Pid) in [(10u32, 1u32), (11, 2), (12, 3)] {
			S.apply(&req(Nim::Add, data(H, 1, nif::MESSAGE)), Prepared { owner: Some((Pid, "x.exe".into())), ..Default::default() });
		}
		let O = FakeOwners::new();
		O.add_window(10, 1);
		O.add_window(12, 77);
		assert_eq!(sweep(&S, &O), 2);
		let Left: Vec<u32> = S.snapshot().icons.iter().map(|I| I.hwnd).collect();
		assert_eq!(Left, vec![10]);
		assert_eq!(sweep(&S, &O), 0);
		assert!(O.sent().is_empty(), "the sweep sends nothing");

	}

	#[test]
	fn a_negative_window_handle_is_widened_with_its_sign() {

		let (S, _rx) = Shared::new();
		S.apply(&req(Nim::Add, data(0xFFFF_FFF0, 1, nif::MESSAGE)), Prepared { owner: Some((8, "a.exe".into())), ..Default::default() });
		let Id = S.snapshot().icons[0].id;
		let O = FakeOwners::new();
		O.add_window(-16, 8);
		assert_eq!(deliver(&S, &O, &click(Id, HostEvent::LeftClick)), ClickOutcome::Sent(2));
		assert_eq!(O.sent()[0].0, -16);

	}
}
