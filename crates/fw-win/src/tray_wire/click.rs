use super::{IconVersion, Point};

pub mod ev {
	pub const WM_MOUSEMOVE: u32 = 0x0200;
	pub const WM_LBUTTONDOWN: u32 = 0x0201;
	pub const WM_LBUTTONUP: u32 = 0x0202;
	pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
	pub const WM_RBUTTONDOWN: u32 = 0x0204;
	pub const WM_RBUTTONUP: u32 = 0x0205;
	pub const WM_MBUTTONDOWN: u32 = 0x0207;
	pub const WM_MBUTTONUP: u32 = 0x0208;
	pub const WM_MOUSEFIRST: u32 = 0x0200;
	pub const WM_MOUSELAST: u32 = 0x020E;
	pub const WM_CONTEXTMENU: u32 = 0x007B;
	pub const WM_USER: u32 = 0x0400;
	pub const NIN_SELECT: u32 = WM_USER;
	pub const NINF_KEY: u32 = 1;
	pub const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
	pub const NIN_BALLOONSHOW: u32 = WM_USER + 2;
	pub const NIN_BALLOONHIDE: u32 = WM_USER + 3;
	pub const NIN_BALLOONTIMEOUT: u32 = WM_USER + 4;
	pub const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
	pub const NIN_POPUPOPEN: u32 = WM_USER + 6;
	pub const NIN_POPUPCLOSE: u32 = WM_USER + 7;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostEvent {
	LeftClick,
	DoubleClick,
	RightClick,
	MiddleClick,
	HoverIn,
	HoverMove,
	HoverOut,
	KeyboardSelect,
	ContextMenuKey,
	BalloonShown,
	BalloonHidden,
	BalloonTimedOut,
	BalloonClicked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconRef {
	pub uid: u32,
	pub version: IconVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClickOptions {
	pub rich_popups: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Callback {
	pub event: u32,
	pub wparam: usize,
	pub lparam: isize,
}

pub fn events_for(Ev: HostEvent, Version: IconVersion, Opts: ClickOptions) -> Vec<u32> {

	use self::ev as e;
	let v3 = Version.at_least_v3();
	let mut Out = Vec::new();
	match Ev {
		HostEvent::LeftClick => {
			Out.extend([e::WM_LBUTTONDOWN, e::WM_LBUTTONUP]);
			if v3 {
				Out.push(e::NIN_SELECT);
			}
		}
		HostEvent::DoubleClick => {
			Out.extend([e::WM_LBUTTONDBLCLK, e::WM_LBUTTONUP]);
			if v3 {
				Out.push(e::NIN_SELECT);
			}
		}
		HostEvent::RightClick => {
			Out.extend([e::WM_RBUTTONDOWN, e::WM_RBUTTONUP]);
			if v3 {
				Out.push(e::WM_CONTEXTMENU);
			}
		}
		HostEvent::MiddleClick => Out.extend([e::WM_MBUTTONDOWN, e::WM_MBUTTONUP]),
		HostEvent::HoverIn => {
			Out.push(e::WM_MOUSEMOVE);
			if Version == IconVersion::V4 && Opts.rich_popups {
				Out.push(e::NIN_POPUPOPEN);
			}
		}
		HostEvent::HoverMove => Out.push(e::WM_MOUSEMOVE),
		HostEvent::HoverOut => {
			if Version == IconVersion::V4 && Opts.rich_popups {
				Out.push(e::NIN_POPUPCLOSE);
			}
		}
		HostEvent::KeyboardSelect => {
			if v3 {
				Out.push(e::NIN_KEYSELECT);
			} else {
				Out.extend([e::WM_LBUTTONDOWN, e::WM_LBUTTONUP]);
			}
		}
		HostEvent::ContextMenuKey => {
			if v3 {
				Out.push(e::WM_CONTEXTMENU);
			} else {
				Out.extend([e::WM_RBUTTONDOWN, e::WM_RBUTTONUP]);
			}
		}
		HostEvent::BalloonShown => Out.push(e::NIN_BALLOONSHOW),
		HostEvent::BalloonHidden => Out.push(e::NIN_BALLOONHIDE),
		HostEvent::BalloonTimedOut => Out.push(e::NIN_BALLOONTIMEOUT),
		HostEvent::BalloonClicked => Out.push(e::NIN_BALLOONUSERCLICK),
	}
	Out

}

pub fn event_has_anchor(Event: u32) -> bool {

	use self::ev as e;
	(e::WM_MOUSEFIRST..=e::WM_MOUSELAST).contains(&Event)
		|| matches!(Event, e::WM_CONTEXTMENU | e::NIN_SELECT | e::NIN_KEYSELECT | e::NIN_POPUPOPEN)

}

fn clamp16(V: i32) -> i16 {
	V.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

pub fn pack_anchor(P: Point) -> usize {
	(clamp16(P.x) as u16 as usize) | ((clamp16(P.y) as u16 as usize) << 16)
}

pub fn unpack_anchor(Wparam: usize) -> Point {
	Point { x: (Wparam as u16 as i16) as i32, y: ((Wparam >> 16) as u16 as i16) as i32 }
}

pub fn pack_lparam_v4(Event: u32, Uid: u32) -> isize {
	(((Event & 0xFFFF) | ((Uid & 0xFFFF) << 16)) as usize) as isize
}

pub fn unpack_lparam_v4(Lparam: isize) -> (u32, u32) {

	let V = Lparam as usize as u32;
	(V & 0xFFFF, V >> 16)

}

pub fn uid_fits_v4(Uid: u32) -> bool {
	Uid <= 0xFFFF
}

pub fn pack(Icon: IconRef, Event: u32, Anchor: Point) -> Callback {
	if Icon.version == IconVersion::V4 {
		let Wparam = if event_has_anchor(Event) { pack_anchor(Anchor) } else { 0 };
		Callback { event: Event, wparam: Wparam, lparam: pack_lparam_v4(Event, Icon.uid) }
	} else {
		Callback { event: Event, wparam: Icon.uid as usize, lparam: Event as isize }
	}
}

pub fn callbacks(Icon: IconRef, Ev: HostEvent, Anchor: Point, Opts: ClickOptions) -> Vec<Callback> {
	events_for(Ev, Icon.version, Opts).into_iter().map(|E| pack(Icon, E, Anchor)).collect()
}

pub fn callbacks_unknown(Uid: u32, Ev: HostEvent, Anchor: Point, Opts: ClickOptions) -> Vec<Callback> {

	use self::ev as e;
	let mut Out = callbacks(IconRef { uid: Uid, version: IconVersion::V0 }, Ev, Anchor, Opts);
	let Last = match Ev {
		HostEvent::LeftClick | HostEvent::DoubleClick => Some(e::NIN_SELECT),
		HostEvent::KeyboardSelect => Some(e::NIN_KEYSELECT),
		HostEvent::RightClick | HostEvent::ContextMenuKey => Some(e::WM_CONTEXTMENU),
		_ => None,
	};
	Out.extend(Last.map(|Event| pack(IconRef { uid: Uid, version: IconVersion::V4 }, Event, Anchor)));
	Out

}

pub fn anchor_for(Ev: HostEvent, Cursor: Point, IconTopLeft: Point) -> Point {
	match Ev {
		HostEvent::KeyboardSelect | HostEvent::ContextMenuKey => IconTopLeft,
		_ => Cursor,
	}
}

pub fn grants_foreground(Ev: HostEvent) -> bool {
	matches!(
		Ev,
		HostEvent::LeftClick
			| HostEvent::DoubleClick
			| HostEvent::RightClick
			| HostEvent::MiddleClick
			| HostEvent::KeyboardSelect
			| HostEvent::ContextMenuKey
			| HostEvent::BalloonClicked
	)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decoded {
	pub event: u32,
	pub uid: u32,
	pub anchor: Option<Point>,
}

pub fn decode(Version: IconVersion, Wparam: usize, Lparam: isize) -> Decoded {
	if Version == IconVersion::V4 {
		let (Event, Uid) = unpack_lparam_v4(Lparam);
		Decoded { event: Event, uid: Uid, anchor: event_has_anchor(Event).then(|| unpack_anchor(Wparam)) }
	} else {
		Decoded { event: Lparam as usize as u32, uid: Wparam as u32, anchor: None }
	}
}

#[cfg(test)]
mod tests {
	use super::ev as e;
	use super::*;
	use crate::tray_wire::XorShift;

	const V0: IconVersion = IconVersion::V0;
	const V3: IconVersion = IconVersion::V3;
	const V4: IconVersion = IconVersion::V4;
	const OFF: ClickOptions = ClickOptions { rich_popups: false };
	const RICH: ClickOptions = ClickOptions { rich_popups: true };

	#[test]
	fn numbers_match_windows() {

		use windows::Win32::UI::Shell as sh;
		use windows::Win32::UI::WindowsAndMessaging as wm;
		assert_eq!(e::WM_MOUSEMOVE, wm::WM_MOUSEMOVE);
		assert_eq!(e::WM_LBUTTONDOWN, wm::WM_LBUTTONDOWN);
		assert_eq!(e::WM_LBUTTONUP, wm::WM_LBUTTONUP);
		assert_eq!(e::WM_LBUTTONDBLCLK, wm::WM_LBUTTONDBLCLK);
		assert_eq!(e::WM_RBUTTONDOWN, wm::WM_RBUTTONDOWN);
		assert_eq!(e::WM_RBUTTONUP, wm::WM_RBUTTONUP);
		assert_eq!(e::WM_MBUTTONDOWN, wm::WM_MBUTTONDOWN);
		assert_eq!(e::WM_MBUTTONUP, wm::WM_MBUTTONUP);
		assert_eq!(e::WM_MOUSEFIRST, wm::WM_MOUSEFIRST);
		assert_eq!(e::WM_CONTEXTMENU, wm::WM_CONTEXTMENU);
		assert_eq!(e::WM_USER, wm::WM_USER);
		assert_eq!(e::NIN_SELECT, sh::NIN_SELECT);
		assert_eq!(e::NINF_KEY, sh::NINF_KEY);
		assert_eq!(e::NIN_KEYSELECT, sh::NIN_SELECT | sh::NINF_KEY, "the header defines it as NIN_SELECT | NINF_KEY");
		assert_eq!(e::NIN_BALLOONSHOW, sh::NIN_BALLOONSHOW);
		assert_eq!(e::NIN_BALLOONHIDE, sh::NIN_BALLOONHIDE);
		assert_eq!(e::NIN_BALLOONTIMEOUT, sh::NIN_BALLOONTIMEOUT);
		assert_eq!(e::NIN_BALLOONUSERCLICK, sh::NIN_BALLOONUSERCLICK);
		assert_eq!(e::NIN_POPUPOPEN, sh::NIN_POPUPOPEN);
		assert_eq!(e::NIN_POPUPCLOSE, sh::NIN_POPUPCLOSE);

	}

	#[test]
	fn left_click_table() {

		assert_eq!(events_for(HostEvent::LeftClick, V0, OFF), [e::WM_LBUTTONDOWN, e::WM_LBUTTONUP]);
		for V in [V3, V4] {
			assert_eq!(events_for(HostEvent::LeftClick, V, OFF), [e::WM_LBUTTONDOWN, e::WM_LBUTTONUP, e::NIN_SELECT]);
		}

	}

	#[test]
	fn double_click_table() {

		assert_eq!(events_for(HostEvent::DoubleClick, V0, OFF), [e::WM_LBUTTONDBLCLK, e::WM_LBUTTONUP]);
		assert_eq!(events_for(HostEvent::DoubleClick, V3, OFF), [e::WM_LBUTTONDBLCLK, e::WM_LBUTTONUP, e::NIN_SELECT]);
		assert_eq!(events_for(HostEvent::DoubleClick, V4, OFF), [e::WM_LBUTTONDBLCLK, e::WM_LBUTTONUP, e::NIN_SELECT]);

	}

	#[test]
	fn right_and_middle_click_table() {

		assert_eq!(events_for(HostEvent::RightClick, V0, OFF), [e::WM_RBUTTONDOWN, e::WM_RBUTTONUP]);
		for V in [V3, V4] {
			assert_eq!(events_for(HostEvent::RightClick, V, OFF), [e::WM_RBUTTONDOWN, e::WM_RBUTTONUP, e::WM_CONTEXTMENU]);
		}
		for V in [V0, V3, V4] {
			assert_eq!(events_for(HostEvent::MiddleClick, V, OFF), [e::WM_MBUTTONDOWN, e::WM_MBUTTONUP]);
		}

	}

	#[test]
	fn hover_table() {

		for V in [V0, V3] {
			for O in [OFF, RICH] {
				assert_eq!(events_for(HostEvent::HoverIn, V, O), [e::WM_MOUSEMOVE]);
				assert!(events_for(HostEvent::HoverOut, V, O).is_empty(), "only version 4 has popup close");
			}
		}
		assert_eq!(events_for(HostEvent::HoverIn, V4, OFF), [e::WM_MOUSEMOVE]);
		assert!(events_for(HostEvent::HoverOut, V4, OFF).is_empty());
		assert_eq!(events_for(HostEvent::HoverIn, V4, RICH), [e::WM_MOUSEMOVE, e::NIN_POPUPOPEN]);
		assert_eq!(events_for(HostEvent::HoverOut, V4, RICH), [e::NIN_POPUPCLOSE]);
		for V in [V0, V3, V4] {
			assert_eq!(events_for(HostEvent::HoverMove, V, RICH), [e::WM_MOUSEMOVE]);
		}

	}

	#[test]
	fn keyboard_table() {

		assert_eq!(events_for(HostEvent::KeyboardSelect, V0, OFF), [e::WM_LBUTTONDOWN, e::WM_LBUTTONUP]);
		assert_eq!(events_for(HostEvent::KeyboardSelect, V3, OFF), [e::NIN_KEYSELECT]);
		assert_eq!(events_for(HostEvent::KeyboardSelect, V4, OFF), [e::NIN_KEYSELECT]);
		assert_eq!(events_for(HostEvent::ContextMenuKey, V0, OFF), [e::WM_RBUTTONDOWN, e::WM_RBUTTONUP]);
		assert_eq!(events_for(HostEvent::ContextMenuKey, V3, OFF), [e::WM_CONTEXTMENU]);
		assert_eq!(events_for(HostEvent::ContextMenuKey, V4, OFF), [e::WM_CONTEXTMENU]);

	}

	#[test]
	fn balloon_events_are_the_same_in_every_version() {
		for V in [V0, V3, V4] {
			assert_eq!(events_for(HostEvent::BalloonShown, V, OFF), [e::NIN_BALLOONSHOW]);
			assert_eq!(events_for(HostEvent::BalloonHidden, V, OFF), [e::NIN_BALLOONHIDE]);
			assert_eq!(events_for(HostEvent::BalloonTimedOut, V, OFF), [e::NIN_BALLOONTIMEOUT]);
			assert_eq!(events_for(HostEvent::BalloonClicked, V, OFF), [e::NIN_BALLOONUSERCLICK]);
		}
	}

	#[test]
	fn packing_for_versions_0_and_3_is_uid_and_event() {
		for V in [V0, V3] {
			let Icon = IconRef { uid: 0x1234_5678, version: V };
			let Cb = callbacks(Icon, HostEvent::LeftClick, Point { x: 500, y: 600 }, OFF);
			assert_eq!(Cb[0], Callback { event: e::WM_LBUTTONDOWN, wparam: 0x1234_5678, lparam: 0x201 });
			assert!(Cb.iter().all(|c| c.wparam == 0x1234_5678), "the anchor is not sent below version 4");
			assert_eq!(Cb.last().unwrap().lparam, if V == V3 { e::NIN_SELECT as isize } else { e::WM_LBUTTONUP as isize });
		}
	}

	#[test]
	fn packing_for_version_4_is_anchor_and_event_plus_id() {

		let Icon = IconRef { uid: 0x0007, version: V4 };
		let Cb = callbacks(Icon, HostEvent::LeftClick, Point { x: 500, y: 600 }, OFF);
		assert_eq!(Cb.len(), 3);
		assert_eq!(Cb[0].wparam, (600usize << 16) | 500);
		assert_eq!(Cb[0].lparam, ((7isize) << 16) | 0x201);
		assert_eq!(Cb[2].lparam, (7isize << 16) | e::NIN_SELECT as isize);
		assert_eq!(Cb[2].wparam, (600usize << 16) | 500, "NIN_SELECT carries the anchor");
		let (Event, Id) = unpack_lparam_v4(Cb[1].lparam);
		assert_eq!((Event, Id), (e::WM_LBUTTONUP, 7));

	}

	#[test]
	fn negative_anchors_on_a_monitor_left_of_the_primary() {

		let Icon = IconRef { uid: 1, version: V4 };
		let P = Point { x: -1500, y: 20 };
		let Cb = pack(Icon, e::WM_RBUTTONUP, P);
		assert_eq!(Cb.wparam, ((20usize) << 16) | (-1500i16 as u16 as usize));
		assert_eq!(unpack_anchor(Cb.wparam), P, "GET_X_LPARAM sign-extends");
		let P = Point { x: 10, y: -700 };
		assert_eq!(unpack_anchor(pack_anchor(P)), P);
		assert_eq!(pack_anchor(Point { x: -1, y: -1 }), 0xFFFF_FFFF, "upper bits stay zero (MAKEWPARAM is a DWORD)");

	}

	#[test]
	fn anchors_beyond_sixteen_bits_are_clamped_not_wrapped() {

		assert_eq!(unpack_anchor(pack_anchor(Point { x: 40_000, y: -40_000 })), Point { x: 32767, y: -32768 });
		assert_eq!(unpack_anchor(pack_anchor(Point { x: i32::MAX, y: i32::MIN })), Point { x: 32767, y: -32768 });
		assert_eq!(unpack_anchor(pack_anchor(Point { x: 32767, y: -32768 })), Point { x: 32767, y: -32768 });

	}

	#[test]
	fn version_4_icon_id_keeps_the_low_sixteen_bits() {

		let Cb = pack(IconRef { uid: 0x0001_2345, version: V4 }, e::WM_LBUTTONUP, Point::default());
		assert_eq!(unpack_lparam_v4(Cb.lparam).1, 0x2345);
		assert!(!uid_fits_v4(0x0001_2345));
		assert!(uid_fits_v4(0xFFFF));
		assert!(uid_fits_v4(0));
		assert_eq!(unpack_lparam_v4(pack_lparam_v4(0xFFFF_FFFF, 0xFFFF_FFFF)), (0xFFFF, 0xFFFF));
		assert!(pack_lparam_v4(0xFFFF, 0xFFFF) > 0);

	}

	#[test]
	fn events_without_an_anchor_send_zero_in_wparam_for_version_4() {

		let Icon = IconRef { uid: 3, version: V4 };
		let P = Point { x: 11, y: 22 };
		for Event in [e::NIN_BALLOONSHOW, e::NIN_BALLOONHIDE, e::NIN_BALLOONTIMEOUT, e::NIN_BALLOONUSERCLICK, e::NIN_POPUPCLOSE] {
			assert_eq!(pack(Icon, Event, P).wparam, 0, "event {Event:#x}");
		}
		for Event in [e::WM_MOUSEMOVE, e::WM_LBUTTONDOWN, e::WM_RBUTTONUP, e::WM_CONTEXTMENU, e::NIN_SELECT, e::NIN_KEYSELECT, e::NIN_POPUPOPEN] {
			assert_eq!(unpack_anchor(pack(Icon, Event, P).wparam), P, "event {Event:#x}");
		}

	}

	#[test]
	fn balloon_events_for_old_versions_carry_the_uid() {

		let Icon = IconRef { uid: 99, version: V0 };
		let Cb = callbacks(Icon, HostEvent::BalloonClicked, Point::default(), OFF);
		assert_eq!(Cb, vec![Callback { event: e::NIN_BALLOONUSERCLICK, wparam: 99, lparam: e::NIN_BALLOONUSERCLICK as isize }]);

	}

	#[test]
	fn decode_inverts_pack() {

		let P = Point { x: -300, y: 1200 };
		for V in [V0, V3, V4] {
			for Uid in [0u32, 1, 7, 0xFFFF] {
				for Ev in [HostEvent::LeftClick, HostEvent::RightClick, HostEvent::DoubleClick, HostEvent::KeyboardSelect, HostEvent::BalloonShown, HostEvent::HoverIn] {
					let Icon = IconRef { uid: Uid, version: V };
					for (Cb, Event) in callbacks(Icon, Ev, P, RICH).iter().zip(events_for(Ev, V, RICH)) {
						let D = decode(V, Cb.wparam, Cb.lparam);
						assert_eq!(D.event, Event);
						assert_eq!(D.uid, Uid);
						match (V, event_has_anchor(Event)) {
							(IconVersion::V4, true) => assert_eq!(D.anchor, Some(P)),
							_ => assert_eq!(D.anchor, None),
						}
					}
				}
			}
		}

	}

	#[test]
	fn an_icon_of_unknown_version_gets_the_version_0_messages_and_then_the_one_a_version_4_program_waits_for() {

		let P = Point { x: 2400, y: 1380 };
		let Uid = 7;
		let Right = callbacks_unknown(Uid, HostEvent::RightClick, P, OFF);
		assert_eq!(Right[0], Callback { event: e::WM_RBUTTONDOWN, wparam: 7, lparam: e::WM_RBUTTONDOWN as isize });
		assert_eq!(Right[1], Callback { event: e::WM_RBUTTONUP, wparam: 7, lparam: e::WM_RBUTTONUP as isize });
		assert_eq!(Right.len(), 3);
		assert_eq!(decode(V4, Right[2].wparam, Right[2].lparam), Decoded { event: e::WM_CONTEXTMENU, uid: 7, anchor: Some(P) });
		let AsOld = decode(V0, Right[2].wparam, Right[2].lparam);
		assert!(AsOld.event > 0xFFFF, "(uID << 16) | event: not a mouse message, not WM_CONTEXTMENU, not a NIN_ notification");
		assert_eq!(decode(V4, Right[1].wparam, Right[1].lparam).event, e::WM_RBUTTONUP);

		let Last = |Ev| callbacks_unknown(Uid, Ev, P, OFF).last().map(|C| decode(V4, C.wparam, C.lparam).event);
		assert_eq!(Last(HostEvent::LeftClick), Some(e::NIN_SELECT));
		assert_eq!(Last(HostEvent::DoubleClick), Some(e::NIN_SELECT));
		assert_eq!(Last(HostEvent::KeyboardSelect), Some(e::NIN_KEYSELECT));
		assert_eq!(Last(HostEvent::ContextMenuKey), Some(e::WM_CONTEXTMENU));
		assert_eq!(callbacks_unknown(Uid, HostEvent::LeftClick, P, OFF).len(), 3, "down, up, NIN_SELECT");
		assert_eq!(callbacks_unknown(Uid, HostEvent::DoubleClick, P, OFF)[0].lparam, e::WM_LBUTTONDBLCLK as isize);
		for Ev in [HostEvent::MiddleClick, HostEvent::HoverIn, HostEvent::HoverMove, HostEvent::HoverOut, HostEvent::BalloonShown, HostEvent::BalloonClicked] {
			assert_eq!(callbacks_unknown(Uid, Ev, P, RICH), callbacks(IconRef { uid: Uid, version: V0 }, Ev, P, RICH), "{Ev:?}");
		}
		let Zero = callbacks_unknown(0, HostEvent::RightClick, P, OFF);
		assert_eq!(Zero[2].lparam, e::WM_CONTEXTMENU as isize);

	}

	#[test]
	fn keyboard_anchors_at_the_icon_corner() {

		let Cursor = Point { x: 900, y: 900 };
		let Corner = Point { x: 2300, y: 1400 };
		assert_eq!(anchor_for(HostEvent::KeyboardSelect, Cursor, Corner), Corner);
		assert_eq!(anchor_for(HostEvent::ContextMenuKey, Cursor, Corner), Corner);
		for Ev in [HostEvent::LeftClick, HostEvent::RightClick, HostEvent::HoverIn, HostEvent::DoubleClick, HostEvent::BalloonClicked] {
			assert_eq!(anchor_for(Ev, Cursor, Corner), Cursor);
		}

	}

	#[test]
	fn foreground_is_granted_for_the_events_that_open_things() {

		for Ev in [HostEvent::LeftClick, HostEvent::RightClick, HostEvent::DoubleClick, HostEvent::MiddleClick, HostEvent::KeyboardSelect, HostEvent::ContextMenuKey, HostEvent::BalloonClicked] {
			assert!(grants_foreground(Ev), "{Ev:?}");
		}
		for Ev in [HostEvent::HoverIn, HostEvent::HoverMove, HostEvent::HoverOut, HostEvent::BalloonShown, HostEvent::BalloonHidden, HostEvent::BalloonTimedOut] {
			assert!(!grants_foreground(Ev), "{Ev:?}");
		}

	}

	#[test]
	fn every_event_for_every_version_produces_a_list_without_panicking() {

		let Evs = [
			HostEvent::LeftClick,
			HostEvent::DoubleClick,
			HostEvent::RightClick,
			HostEvent::MiddleClick,
			HostEvent::HoverIn,
			HostEvent::HoverMove,
			HostEvent::HoverOut,
			HostEvent::KeyboardSelect,
			HostEvent::ContextMenuKey,
			HostEvent::BalloonShown,
			HostEvent::BalloonHidden,
			HostEvent::BalloonTimedOut,
			HostEvent::BalloonClicked,
		];
		let mut Rng = XorShift(99);
		for _ in 0..5000 {
			let V = [V0, V3, V4][Rng.below(3) as usize];
			let Icon = IconRef { uid: Rng.next() as u32, version: V };
			let P = Point { x: Rng.next() as i32, y: Rng.next() as i32 };
			let O = ClickOptions { rich_popups: Rng.below(2) == 1 };
			for Ev in Evs {
				let Cbs = callbacks(Icon, Ev, P, O);
				assert_eq!(Cbs.len(), events_for(Ev, V, O).len());
			}
		}
		for Ev in Evs {
			if Ev != HostEvent::HoverOut {
				for V in [V0, V3, V4] {
					assert!(!events_for(Ev, V, OFF).is_empty(), "{Ev:?} {V:?}");
				}
			}
		}

	}
}
