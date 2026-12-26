use super::bytes::{i32_at, i64_at, set_i32, set_i64, set_u32, u32_at};
use super::{Rect, WireError, sign_extend_handle};

pub const ABD_LEN: usize = 0x28;
pub const V3_LEN: usize = 0x40;
pub const VISTA_MIN_LEN: usize = 0x34;
pub const VISTA_LEN: usize = 0x38;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbMessage {
	New,
	Remove,
	QueryPos,
	SetPos,
	GetState,
	GetTaskbarPos,
	Activate,
	GetAutoHideBar,
	SetAutoHideBar,
	WindowPosChanged,
	SetState,
	Unknown(u32),
}

impl AbMessage {
	pub fn from_u32(V: u32) -> AbMessage {
		match V {
			0 => AbMessage::New,
			1 => AbMessage::Remove,
			2 => AbMessage::QueryPos,
			3 => AbMessage::SetPos,
			4 => AbMessage::GetState,
			5 => AbMessage::GetTaskbarPos,
			6 => AbMessage::Activate,
			7 => AbMessage::GetAutoHideBar,
			8 => AbMessage::SetAutoHideBar,
			9 => AbMessage::WindowPosChanged,
			10 => AbMessage::SetState,
			Other => AbMessage::Unknown(Other),
		}
	}

	pub fn as_u32(self) -> u32 {
		match self {
			AbMessage::New => 0,
			AbMessage::Remove => 1,
			AbMessage::QueryPos => 2,
			AbMessage::SetPos => 3,
			AbMessage::GetState => 4,
			AbMessage::GetTaskbarPos => 5,
			AbMessage::Activate => 6,
			AbMessage::GetAutoHideBar => 7,
			AbMessage::SetAutoHideBar => 8,
			AbMessage::WindowPosChanged => 9,
			AbMessage::SetState => 10,
			AbMessage::Unknown(V) => V,
		}
	}

	pub fn name(self) -> String {
		match self {
			AbMessage::New => "ABM_NEW".into(),
			AbMessage::Remove => "ABM_REMOVE".into(),
			AbMessage::QueryPos => "ABM_QUERYPOS".into(),
			AbMessage::SetPos => "ABM_SETPOS".into(),
			AbMessage::GetState => "ABM_GETSTATE".into(),
			AbMessage::GetTaskbarPos => "ABM_GETTASKBARPOS".into(),
			AbMessage::Activate => "ABM_ACTIVATE".into(),
			AbMessage::GetAutoHideBar => "ABM_GETAUTOHIDEBAR".into(),
			AbMessage::SetAutoHideBar => "ABM_SETAUTOHIDEBAR".into(),
			AbMessage::WindowPosChanged => "ABM_WINDOWPOSCHANGED".into(),
			AbMessage::SetState => "ABM_SETSTATE".into(),
			AbMessage::Unknown(V) => format!("ABM_{V}"),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbEdge {
	Left,
	Top,
	Right,
	Bottom,
	Other(u32),
}

impl AbEdge {
	pub fn from_u32(V: u32) -> AbEdge {
		match V {
			0 => AbEdge::Left,
			1 => AbEdge::Top,
			2 => AbEdge::Right,
			3 => AbEdge::Bottom,
			Other => AbEdge::Other(Other),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppBarLayout {
	Vista,
	V3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppBarRequest {
	pub layout: AppBarLayout,
	pub abd_cb_size: u32,
	pub hwnd: u32,
	pub callback_message: u32,
	pub edge: u32,
	pub rect: Rect,
	pub lparam: i64,
	pub message: AbMessage,
	pub shared_memory: i64,
	pub source_pid: u32,
	pub trailing_len: usize,
}

impl AppBarRequest {
	pub fn parse(B: &[u8]) -> Result<AppBarRequest, WireError> {

		if B.len() < VISTA_MIN_LEN {
			return Err(WireError::Truncated { what: "appbar message", need: VISTA_MIN_LEN, have: B.len() });
		}
		let Rd = |O: usize| u32_at(B, O).unwrap_or(0);
		let Ri = |O: usize| i32_at(B, O).unwrap_or(0);
		let Message = AbMessage::from_u32(Rd(0x28));
		let (Layout, SharedMemory, SourcePid, Used) = if B.len() >= V3_LEN {
			(AppBarLayout::V3, i64_at(B, 0x30).unwrap_or(0), Rd(0x38), V3_LEN)
		} else {
			(AppBarLayout::Vista, sign_extend_handle(Rd(0x2C)) as i64, Rd(0x30), B.len().min(VISTA_LEN))
		};
		Ok(AppBarRequest {
			layout: Layout,
			abd_cb_size: Rd(0),
			hwnd: Rd(4),
			callback_message: Rd(8),
			edge: Rd(0x0C),
			rect: Rect { left: Ri(0x10), top: Ri(0x14), right: Ri(0x18), bottom: Ri(0x1C) },
			lparam: i64_at(B, 0x20).unwrap_or(0),
			message: Message,
			shared_memory: SharedMemory,
			source_pid: SourcePid,
			trailing_len: B.len() - Used,
		})

	}

	pub fn hwnd_handle(&self) -> isize {
		sign_extend_handle(self.hwnd)
	}

	pub fn edge_kind(&self) -> AbEdge {
		AbEdge::from_u32(self.edge)
	}

	pub fn abd_size_is_expected(&self) -> bool {
		self.abd_cb_size as usize == ABD_LEN
	}

	pub fn encode(&self) -> Vec<u8> {

		let Len = match self.layout {
			AppBarLayout::V3 => V3_LEN,
			AppBarLayout::Vista => VISTA_LEN,
		};
		let mut B = vec![0u8; Len];
		set_u32(&mut B, 0, self.abd_cb_size);
		set_u32(&mut B, 4, self.hwnd);
		set_u32(&mut B, 8, self.callback_message);
		set_u32(&mut B, 0x0C, self.edge);
		set_i32(&mut B, 0x10, self.rect.left);
		set_i32(&mut B, 0x14, self.rect.top);
		set_i32(&mut B, 0x18, self.rect.right);
		set_i32(&mut B, 0x1C, self.rect.bottom);
		set_i64(&mut B, 0x20, self.lparam);
		set_u32(&mut B, 0x28, self.message.as_u32());
		match self.layout {
			AppBarLayout::V3 => {
				set_i64(&mut B, 0x30, self.shared_memory);
				set_u32(&mut B, 0x38, self.source_pid);
			}
			AppBarLayout::Vista => {
				set_u32(&mut B, 0x2C, self.shared_memory as u32);
				set_u32(&mut B, 0x30, self.source_pid);
			}
		}
		B

	}
}

pub fn reply(Abd: &[u8]) -> Option<(u32, Rect)> {

	if Abd.len() < ABD_LEN {
		return None;
	}
	Some((u32_at(Abd, 0x0C)?, Rect { left: i32_at(Abd, 0x10)?, top: i32_at(Abd, 0x14)?, right: i32_at(Abd, 0x18)?, bottom: i32_at(Abd, 0x1C)? }))

}

pub fn write_reply(Abd: &mut [u8], Edge: u32, rect: Rect) -> bool {

	if Abd.len() < ABD_LEN {
		return false;
	}
	set_u32(Abd, 0x0C, Edge);
	set_i32(Abd, 0x10, rect.left);
	set_i32(Abd, 0x14, rect.top);
	set_i32(Abd, 0x18, rect.right);
	set_i32(Abd, 0x1C, rect.bottom);
	true

}

#[cfg(test)]
pub(crate) mod tests_support {
	use super::super::notify::tests_support::put32;

	fn base(Len: usize) -> Vec<u8> {

		let mut B = vec![0u8; Len];
		put32(&mut B, 0x00, 0x28);
		put32(&mut B, 0x04, 0x0001_0DEF);
		put32(&mut B, 0x08, 0x8100);
		put32(&mut B, 0x0C, 3);
		put32(&mut B, 0x10, (-1920i32) as u32);
		put32(&mut B, 0x14, 1392);
		put32(&mut B, 0x18, 0);
		put32(&mut B, 0x1C, 1440);
		B[0x20..0x28].copy_from_slice(&0x1_0000_0001i64.to_le_bytes());
		B

	}

	pub fn golden_v3() -> Vec<u8> {

		let mut B = base(0x40);
		put32(&mut B, 0x28, 3);
		B[0x30..0x38].copy_from_slice(&0x1234_5678_9ABCi64.to_le_bytes());
		put32(&mut B, 0x38, 4242);
		B

	}

	pub fn golden_vista() -> Vec<u8> {

		let mut B = base(0x38);
		put32(&mut B, 0x28, 0);
		put32(&mut B, 0x2C, 0xFFFF_FFF0);
		put32(&mut B, 0x30, 777);
		B

	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn a_written_reply_reads_back() {

		let mut Abd = vec![0u8; super::ABD_LEN];
		let Band = super::Rect { left: 0, top: 1032, right: 1920, bottom: 1080 };
		assert!(super::write_reply(&mut Abd, 3, Band));
		assert_eq!(super::reply(&Abd), Some((3, Band)));
		assert!(!super::write_reply(&mut [0u8; 8], 3, Band), "too short: nothing written");

	}

	use super::tests_support::*;
	use super::*;

	#[test]
	fn message_numbers_match_the_sdk_header() {

		use windows::Win32::UI::Shell as sh;
		for (M, V) in [
			(AbMessage::New, sh::ABM_NEW),
			(AbMessage::Remove, sh::ABM_REMOVE),
			(AbMessage::QueryPos, sh::ABM_QUERYPOS),
			(AbMessage::SetPos, sh::ABM_SETPOS),
			(AbMessage::GetState, sh::ABM_GETSTATE),
			(AbMessage::GetTaskbarPos, sh::ABM_GETTASKBARPOS),
			(AbMessage::Activate, sh::ABM_ACTIVATE),
			(AbMessage::GetAutoHideBar, sh::ABM_GETAUTOHIDEBAR),
			(AbMessage::SetAutoHideBar, sh::ABM_SETAUTOHIDEBAR),
			(AbMessage::WindowPosChanged, sh::ABM_WINDOWPOSCHANGED),
			(AbMessage::SetState, sh::ABM_SETSTATE),
		] {
			assert_eq!(M.as_u32(), V, "{}", M.name());
			assert_eq!(AbMessage::from_u32(V), M);
		}
		assert_eq!(AbMessage::from_u32(11), AbMessage::Unknown(11));
		assert_eq!(AbMessage::Unknown(99).as_u32(), 99);
		assert_eq!(AbMessage::Unknown(99).name(), "ABM_99");

	}

	#[test]
	fn golden_v3_every_field() {

		let R = AppBarRequest::parse(&golden_v3()).unwrap();
		assert_eq!(R.layout, AppBarLayout::V3);
		assert!(R.abd_size_is_expected());
		assert_eq!(R.hwnd, 0x0001_0DEF);
		assert_eq!(R.hwnd_handle(), 0x0001_0DEF);
		assert_eq!(R.callback_message, 0x8100);
		assert_eq!(R.edge_kind(), AbEdge::Bottom);
		assert_eq!(R.rect, Rect { left: -1920, top: 1392, right: 0, bottom: 1440 });
		assert_eq!(R.lparam, 0x1_0000_0001);
		assert_eq!(R.message, AbMessage::SetPos);
		assert_eq!(R.shared_memory, 0x1234_5678_9ABC);
		assert_eq!(R.source_pid, 4242);
		assert_eq!(R.trailing_len, 0);

	}

	#[test]
	fn golden_vista_every_field() {

		let R = AppBarRequest::parse(&golden_vista()).unwrap();
		assert_eq!(R.layout, AppBarLayout::Vista);
		assert_eq!(R.message, AbMessage::New);
		assert_eq!(R.shared_memory, -16, "a 32-bit handle is sign-extended");
		assert_eq!(R.source_pid, 777);
		assert_eq!(R.rect.left, -1920);
		assert_eq!(R.trailing_len, 0);

	}

	#[test]
	fn layout_is_chosen_by_length() {

		let v3 = golden_v3();
		for N in 0..=v3.len() + 20 {
			let mut B = v3.clone();
			B.resize(N.max(v3.len()), 0);
			let B = &B[..N.min(B.len())];
			let R = AppBarRequest::parse(B);
			if N < VISTA_MIN_LEN {
				assert!(matches!(R, Err(WireError::Truncated { .. })), "len {N}");
			} else if N < V3_LEN {
				let R = R.unwrap();
				assert_eq!(R.layout, AppBarLayout::Vista, "len {N}");
				assert_eq!(R.trailing_len, N.saturating_sub(VISTA_LEN), "len {N}");
			} else {
				let R = R.unwrap();
				assert_eq!(R.layout, AppBarLayout::V3, "len {N}");
				assert_eq!(R.trailing_len, N - V3_LEN, "len {N}");
			}
		}

	}

	#[test]
	fn round_trips() {
		for Raw in [golden_v3(), golden_vista()] {
			let R = AppBarRequest::parse(&Raw).unwrap();
			assert_eq!(R.encode(), Raw);
			assert_eq!(AppBarRequest::parse(&R.encode()).unwrap(), R);
		}
	}

	#[test]
	fn padding_is_ignored_on_read() {

		let mut a = golden_v3();
		let mut B = golden_v3();
		a[0x2C..0x30].fill(0);
		B[0x2C..0x30].fill(0xFF);
		B[0x3C..0x40].fill(0xEE);
		assert_eq!(AppBarRequest::parse(&a).unwrap(), AppBarRequest::parse(&B).unwrap());

	}

	#[test]
	fn unexpected_cb_size_is_reported_not_refused() {

		let mut B = golden_v3();
		B[0..4].copy_from_slice(&0x30u32.to_le_bytes());
		let R = AppBarRequest::parse(&B).unwrap();
		assert!(!R.abd_size_is_expected());
		assert_eq!(R.abd_cb_size, 0x30);

	}

	#[test]
	fn unknown_message_and_edge_are_kept() {

		let mut B = golden_v3();
		B[0x28..0x2C].copy_from_slice(&0xDEAD_u32.to_le_bytes());
		B[0x0C..0x10].copy_from_slice(&9u32.to_le_bytes());
		let R = AppBarRequest::parse(&B).unwrap();
		assert_eq!(R.message, AbMessage::Unknown(0xDEAD));
		assert_eq!(R.edge_kind(), AbEdge::Other(9));
		assert_eq!(AppBarRequest::parse(&R.encode()).unwrap(), R);

	}

	#[test]
	fn vista_encode_cuts_a_wide_shared_handle() {

		let mut R = AppBarRequest::parse(&golden_vista()).unwrap();
		R.shared_memory = 0x1_0000_0005;
		let Back = AppBarRequest::parse(&R.encode()).unwrap();
		assert_eq!(Back.shared_memory, 5);

	}

	#[test]
	fn huge_block_is_fine() {

		let mut B = golden_v3();
		B.extend(std::iter::repeat_n(7u8, 500_000));
		let R = AppBarRequest::parse(&B).unwrap();
		assert_eq!(R.trailing_len, 500_000);
		assert_eq!(R.message, AbMessage::SetPos);

	}

	const SEEN: [u8; 0x40] = [
		0x28, 0x00, 0x00, 0x00, 0x84, 0x04, 0x59, 0x00, 0x01, 0x80, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
		0x00, 0x0a, 0x00, 0x00, 0x96, 0xfd, 0xff, 0xff, 0xa0, 0x0f, 0x00, 0x00, 0x96, 0x07, 0x00, 0x00,
		0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
		0xda, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x74, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
	];

	#[test]
	fn a_request_seen_on_windows_11_reads_as_v3_and_is_built_again_byte_for_byte() {

		let R = AppBarRequest::parse(&SEEN).unwrap();
		assert_eq!(R.layout, AppBarLayout::V3);
		assert_eq!((R.abd_cb_size, R.hwnd, R.callback_message, R.edge), (0x28, 0x0059_0484, 0x8001, 3));
		assert_eq!(R.rect, Rect { left: 2560, top: -618, right: 4000, bottom: 1942 });
		assert_eq!((R.message, R.shared_memory, R.source_pid), (AbMessage::QueryPos, 0xc0da, 7540));
		assert_eq!(R.encode(), SEEN, "what the dock sends itself is what shell32 sends");

	}

	#[test]
	fn the_answer_is_the_edge_and_the_rectangle_of_the_shared_block() {

		let mut Abd = SEEN[..ABD_LEN].to_vec();
		Abd[0x10..0x20].copy_from_slice(&[0, 0, 0, 0, 0x70, 0x05, 0, 0, 0x00, 0x0a, 0, 0, 0xa0, 0x05, 0, 0]);
		assert_eq!(reply(&Abd), Some((3, Rect { left: 0, top: 1392, right: 2560, bottom: 1440 })));
		assert_eq!(reply(&Abd[..ABD_LEN - 1]), None);

	}
}
