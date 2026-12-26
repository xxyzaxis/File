use super::bytes::{array16_at, i32_at, set_i32, set_u32, u32_at};
use super::{IconKey, Rect, WireError, WireGuid, NOTIFY_SIGNATURE, sign_extend_handle};

pub const LEN: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RectMessage {
	First,
	Second,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconRectQuery {
	pub magic: i32,
	pub message: i32,
	pub cb_size: i32,
	pub hwnd: u32,
	pub uid: u32,
	pub guid: WireGuid,
	pub trailing_len: usize,
}

impl IconRectQuery {
	pub fn parse(B: &[u8]) -> Result<IconRectQuery, WireError> {

		let Truncated = || WireError::Truncated { what: "icon rect query", need: LEN, have: B.len() };
		if B.len() < LEN {
			return Err(Truncated());
		}
		Ok(IconRectQuery {
			magic: i32_at(B, 0).ok_or_else(Truncated)?,
			message: i32_at(B, 4).ok_or_else(Truncated)?,
			cb_size: i32_at(B, 8).ok_or_else(Truncated)?,
			hwnd: u32_at(B, 0x10).ok_or_else(Truncated)?,
			uid: u32_at(B, 0x14).ok_or_else(Truncated)?,
			guid: WireGuid(array16_at(B, 0x18).ok_or_else(Truncated)?),
			trailing_len: B.len() - LEN,
		})

	}

	pub fn encode(&self) -> Vec<u8> {

		let mut B = vec![0u8; LEN];
		set_i32(&mut B, 0, self.magic);
		set_i32(&mut B, 4, self.message);
		set_i32(&mut B, 8, self.cb_size);
		set_u32(&mut B, 0x10, self.hwnd);
		set_u32(&mut B, 0x14, self.uid);
		B[0x18..0x28].copy_from_slice(&self.guid.0);
		B

	}

	pub fn part(&self) -> Option<RectMessage> {
		match self.message {
			1 => Some(RectMessage::First),
			2 => Some(RectMessage::Second),
			_ => None,
		}
	}

	pub fn magic_is_notify_signature(&self) -> bool {
		self.magic as u32 == NOTIFY_SIGNATURE
	}

	pub fn key(&self) -> IconKey {
		if self.guid.is_zero() {
			IconKey::Wnd { hwnd: self.hwnd, uid: self.uid }
		} else {
			IconKey::Guid(self.guid)
		}
	}

	pub fn hwnd_handle(&self) -> isize {
		sign_extend_handle(self.hwnd)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RectPacking {
	Axes,
	Corners,
	OriginSize,
}

fn make_long(Lo: i32, Hi: i32) -> Option<u32> {

	let Lo = i16::try_from(Lo).ok()?;
	let Hi = i16::try_from(Hi).ok()?;
	Some((Lo as u16 as u32) | ((Hi as u16 as u32) << 16))

}

fn split_long(V: u32) -> (i32, i32) {
	(V as u16 as i16 as i32, (V >> 16) as u16 as i16 as i32)
}

pub fn pack_reply(Packing: RectPacking, Which: RectMessage, R: Rect) -> Option<u32> {
	match (Packing, Which) {
		(RectPacking::Axes, RectMessage::First) => make_long(R.left, R.right),
		(RectPacking::Axes, RectMessage::Second) => make_long(R.top, R.bottom),
		(RectPacking::Corners, RectMessage::First) => make_long(R.left, R.top),
		(RectPacking::Corners, RectMessage::Second) => make_long(R.right, R.bottom),
		(RectPacking::OriginSize, RectMessage::First) => make_long(R.left, R.top),
		(RectPacking::OriginSize, RectMessage::Second) => make_long(R.right.checked_sub(R.left)?, R.bottom.checked_sub(R.top)?).filter(|&V| V != 0 && V != u32::MAX),
	}
}

pub fn unpack_replies(Packing: RectPacking, First: u32, Second: u32) -> Rect {

	let (A, B) = split_long(First);
	let (C, D) = split_long(Second);
	match Packing {
		RectPacking::Axes => Rect { left: A, right: B, top: C, bottom: D },
		RectPacking::Corners => Rect { left: A, top: B, right: C, bottom: D },
		RectPacking::OriginSize => Rect { left: A, top: B, right: A + C, bottom: B + D },
	}

}

pub fn matching_packings(First: u32, Second: u32, Known: Rect) -> Vec<RectPacking> {
	[RectPacking::Axes, RectPacking::Corners, RectPacking::OriginSize].into_iter().filter(|P| unpack_replies(*P, First, Second) == Known).collect()
}

#[cfg(test)]
pub(crate) mod tests_support {
	use super::super::notify::tests_support::put32;

	pub fn golden() -> Vec<u8> {

		let mut B = vec![0u8; 40];
		put32(&mut B, 0x00, 0x3475_3423);
		put32(&mut B, 0x04, 1);
		put32(&mut B, 0x08, 40);
		put32(&mut B, 0x10, 0x0001_0ABC);
		put32(&mut B, 0x14, 9);
		B

	}
}

#[cfg(test)]
mod tests {
	use super::tests_support::*;
	use super::*;
	use crate::tray_wire::XorShift;

	#[test]
	fn golden_parses_and_round_trips() {

		let R = IconRectQuery::parse(&golden()).unwrap();
		assert_eq!(R.magic as u32, 0x3475_3423);
		assert!(R.magic_is_notify_signature());
		assert_eq!(R.part(), Some(RectMessage::First));
		assert_eq!(R.cb_size, 40);
		assert_eq!(R.hwnd, 0x0001_0ABC);
		assert_eq!(R.uid, 9);
		assert!(R.guid.is_zero());
		assert_eq!(R.key(), IconKey::Wnd { hwnd: 0x0001_0ABC, uid: 9 });
		assert_eq!(R.trailing_len, 0);
		assert_eq!(R.encode(), golden());

	}

	#[test]
	fn guid_wins_over_window() {

		let mut B = golden();
		B[0x18..0x28].copy_from_slice(&[1; 16]);
		let R = IconRectQuery::parse(&B).unwrap();
		assert_eq!(R.key(), IconKey::Guid(WireGuid([1; 16])));
		assert_eq!(R.encode(), B);

	}

	#[test]
	fn message_numbers() {
		for (M, Want) in [(1, Some(RectMessage::First)), (2, Some(RectMessage::Second)), (0, None), (3, None), (-1, None), (i32::MAX, None)] {
			let mut B = golden();
			B[4..8].copy_from_slice(&M.to_le_bytes());
			assert_eq!(IconRectQuery::parse(&B).unwrap().part(), Want, "message {M}");
		}
	}

	#[test]
	fn unknown_magic_is_not_refused() {

		let mut B = golden();
		B[0..4].copy_from_slice(&0u32.to_le_bytes());
		let R = IconRectQuery::parse(&B).unwrap();
		assert!(!R.magic_is_notify_signature());

	}

	#[test]
	fn every_truncation_is_an_error() {

		let G = golden();
		for N in 0..LEN {
			assert!(matches!(IconRectQuery::parse(&G[..N]), Err(WireError::Truncated { need: 40, .. })), "len {N}");
		}
		let mut Longer = G.clone();
		Longer.extend_from_slice(&[0; 9]);
		assert_eq!(IconRectQuery::parse(&Longer).unwrap().trailing_len, 9);

	}

	#[test]
	fn negative_handle_widens() {

		let mut B = golden();
		B[0x10..0x14].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
		assert_eq!(IconRectQuery::parse(&B).unwrap().hwnd_handle(), -1);

	}

	const RECTS: [Rect; 5] = [
		Rect { left: 2319, top: 1392, right: 2560 - 1, bottom: 1440 },
		Rect { left: -1920, top: 20, right: -1900, bottom: 44 },
		Rect { left: 0, top: 0, right: 16, bottom: 16 },
		Rect { left: -32768, top: -32768, right: 32767, bottom: 32767 },
		Rect { left: 100, top: 100, right: 100, bottom: 100 },
	];

	#[test]
	fn replies_round_trip_under_each_packing() {
		for Packing in [RectPacking::Axes, RectPacking::Corners] {
			for R in RECTS {
				let A = pack_reply(Packing, RectMessage::First, R).unwrap();
				let B = pack_reply(Packing, RectMessage::Second, R).unwrap();
				assert_eq!(unpack_replies(Packing, A, B), R, "{Packing:?} {R:?}");
			}
		}
	}

	#[test]
	fn packing_layouts_are_what_the_docs_say() {

		let R = Rect { left: 1, top: 2, right: 3, bottom: 4 };
		assert_eq!(pack_reply(RectPacking::Axes, RectMessage::First, R), Some(0x0003_0001));
		assert_eq!(pack_reply(RectPacking::Axes, RectMessage::Second, R), Some(0x0004_0002));
		assert_eq!(pack_reply(RectPacking::Corners, RectMessage::First, R), Some(0x0002_0001));
		assert_eq!(pack_reply(RectPacking::Corners, RectMessage::Second, R), Some(0x0004_0003));
		let N = Rect { left: -1, top: -2, right: 0, bottom: 0 };
		assert_eq!(pack_reply(RectPacking::Corners, RectMessage::First, N), Some(0xFFFE_FFFF));

	}

	#[test]
	fn coordinates_beyond_sixteen_bits_are_refused_not_wrapped() {

		let R = Rect { left: 40_000, top: 0, right: 40_001, bottom: 10 };
		assert_eq!(pack_reply(RectPacking::Axes, RectMessage::First, R), None);
		assert!(pack_reply(RectPacking::Axes, RectMessage::Second, R).is_some(), "the vertical half still fits");
		assert_eq!(pack_reply(RectPacking::Corners, RectMessage::First, R), None);
		let R = Rect { left: 0, top: -32769, right: 0, bottom: 0 };
		assert_eq!(pack_reply(RectPacking::Corners, RectMessage::First, R), None);

	}

	#[test]
	fn calibration_tells_the_readings_apart() {

		let Known = RECTS[0];
		for Packing in [RectPacking::Axes, RectPacking::Corners] {
			let A = pack_reply(Packing, RectMessage::First, Known).unwrap();
			let B = pack_reply(Packing, RectMessage::Second, Known).unwrap();
			assert_eq!(matching_packings(A, B, Known), vec![Packing]);
		}
		let Deg = RECTS[4];
		let A = pack_reply(RectPacking::Axes, RectMessage::First, Deg).unwrap();
		let B = pack_reply(RectPacking::Axes, RectMessage::Second, Deg).unwrap();
		assert_eq!(matching_packings(A, B, Deg).len(), 2);
		assert!(matching_packings(0x1234_5678, 0x9ABC_DEF0, Known).is_empty());

	}

	fn shell32_reading(First: u32, Second: u32) -> Rect {

		let Left = First as u16 as i16 as i32;
		let Top = (First >> 16) as u16 as i16 as i32;
		Rect { left: Left, top: Top, right: Left + (Second as u16 as i16 as i32), bottom: Top + ((Second >> 16) as u16 as i16 as i32) }

	}

	#[test]
	fn origin_size_is_what_shell32_rebuilds() {

		for R in RECTS.into_iter().take(3) {
			let A = pack_reply(RectPacking::OriginSize, RectMessage::First, R).unwrap();
			let B = pack_reply(RectPacking::OriginSize, RectMessage::Second, R).unwrap();
			assert_eq!(shell32_reading(A, B), R, "{R:?}");
			assert_eq!(unpack_replies(RectPacking::OriginSize, A, B), R);
		}
		let R = Rect { left: 1, top: 2, right: 25, bottom: 26 };
		assert_eq!(pack_reply(RectPacking::OriginSize, RectMessage::First, R), Some(0x0002_0001));
		assert_eq!(pack_reply(RectPacking::OriginSize, RectMessage::Second, R), Some(0x0018_0018));

	}

	#[test]
	fn an_empty_icon_rectangle_is_not_answered_as_a_failure_code() {

		let Empty = Rect { left: 100, top: 100, right: 100, bottom: 100 };
		assert_eq!(pack_reply(RectPacking::OriginSize, RectMessage::Second, Empty), None);

	}

	#[test]
	fn unpack_never_panics() {

		let mut Rng = XorShift(7);
		for _ in 0..10_000 {
			let (A, B) = (Rng.next() as u32, Rng.next() as u32);
			for P in [RectPacking::Axes, RectPacking::Corners] {
				let _ = unpack_replies(P, A, B);
			}
		}

	}
}
