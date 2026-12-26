pub mod appbar;
pub(crate) mod bytes;
pub mod click;
pub mod dump;
pub mod forward;
pub mod notify;
pub mod rect;
pub mod service;

use std::fmt;

pub use appbar::AppBarRequest;
pub use notify::NotifyIconRequest;
pub use rect::IconRectQuery;
pub use service::ServiceObjectRequest;

pub const NOTIFY_SIGNATURE: u32 = 0x3475_3423;

pub const DW_APPBAR: usize = 0;
pub const DW_NOTIFY_ICON: usize = 1;
pub const DW_SERVICE_OBJECT: usize = 2;
pub const DW_ICON_RECT: usize = 3;

pub const TRAY_CLASS: &str = "Shell_TrayWnd";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
	Truncated { what: &'static str, need: usize, have: usize },
	BadSignature { found: u32 },
	UnknownKind(usize),
	UnknownNotifyMessage(u32),
}

impl fmt::Display for WireError {
	fn fmt(&self, F: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			WireError::Truncated { what: What, need: Need, have: Have } => write!(F, "{What}: need {Need} bytes, have {Have}"),
			WireError::BadSignature { found: Found } => write!(F, "bad signature {Found:#010x} (want {NOTIFY_SIGNATURE:#010x})"),
			WireError::UnknownKind(K) => write!(F, "unknown dwData {K}"),
			WireError::UnknownNotifyMessage(M) => write!(F, "unknown NIM message {M}"),
		}
	}
}

impl std::error::Error for WireError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayKind {
	AppBar,
	NotifyIcon,
	ServiceObject,
	IconRect,
}

impl TrayKind {
	pub fn from_dw_data(Dw: usize) -> Option<TrayKind> {
		match Dw {
			DW_APPBAR => Some(TrayKind::AppBar),
			DW_NOTIFY_ICON => Some(TrayKind::NotifyIcon),
			DW_SERVICE_OBJECT => Some(TrayKind::ServiceObject),
			DW_ICON_RECT => Some(TrayKind::IconRect),
			_ => None,
		}
	}

	pub fn dw_data(self) -> usize {
		match self {
			TrayKind::AppBar => DW_APPBAR,
			TrayKind::NotifyIcon => DW_NOTIFY_ICON,
			TrayKind::ServiceObject => DW_SERVICE_OBJECT,
			TrayKind::IconRect => DW_ICON_RECT,
		}
	}

	pub fn name(self) -> &'static str {
		match self {
			TrayKind::AppBar => "appbar",
			TrayKind::NotifyIcon => "notify-icon",
			TrayKind::ServiceObject => "service-object",
			TrayKind::IconRect => "icon-rect",
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayRequest {
	AppBar(AppBarRequest),
	Icon(NotifyIconRequest),
	ServiceObject(ServiceObjectRequest),
	IconRect(IconRectQuery),
}

impl TrayRequest {
	pub fn kind(&self) -> TrayKind {
		match self {
			TrayRequest::AppBar(_) => TrayKind::AppBar,
			TrayRequest::Icon(_) => TrayKind::NotifyIcon,
			TrayRequest::ServiceObject(_) => TrayKind::ServiceObject,
			TrayRequest::IconRect(_) => TrayKind::IconRect,
		}
	}
}

pub fn parse_copydata(DwData: usize, Bytes: &[u8]) -> Result<TrayRequest, WireError> {
	match TrayKind::from_dw_data(DwData).ok_or(WireError::UnknownKind(DwData))? {
		TrayKind::AppBar => AppBarRequest::parse(Bytes).map(TrayRequest::AppBar),
		TrayKind::NotifyIcon => NotifyIconRequest::parse(Bytes).map(TrayRequest::Icon),
		TrayKind::ServiceObject => ServiceObjectRequest::parse(Bytes).map(TrayRequest::ServiceObject),
		TrayKind::IconRect => IconRectQuery::parse(Bytes).map(TrayRequest::IconRect),
	}
}

pub fn sign_extend_handle(H: u32) -> isize {
	H as i32 as isize
}

pub fn narrow_handle(H: isize) -> u32 {
	H as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum IconVersion {
	#[default]
	V0,
	V3,
	V4,
}

impl IconVersion {
	pub fn from_raw(V: u32) -> Option<IconVersion> {
		match V {
			0 => Some(IconVersion::V0),
			3 => Some(IconVersion::V3),
			4 => Some(IconVersion::V4),
			_ => None,
		}
	}

	pub fn raw(self) -> u32 {
		match self {
			IconVersion::V0 => 0,
			IconVersion::V3 => 3,
			IconVersion::V4 => 4,
		}
	}

	pub fn at_least_v3(self) -> bool {
		self >= IconVersion::V3
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
	pub left: i32,
	pub top: i32,
	pub right: i32,
	pub bottom: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
	pub x: i32,
	pub y: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct WireGuid(pub [u8; 16]);

impl WireGuid {
	pub fn is_zero(&self) -> bool {
		self.0 == [0u8; 16]
	}

	pub fn from_parts(D1: u32, D2: u16, D3: u16, D4: [u8; 8]) -> WireGuid {

		let mut B = [0u8; 16];
		B[0..4].copy_from_slice(&D1.to_le_bytes());
		B[4..6].copy_from_slice(&D2.to_le_bytes());
		B[6..8].copy_from_slice(&D3.to_le_bytes());
		B[8..16].copy_from_slice(&D4);
		WireGuid(B)

	}
}

impl fmt::Display for WireGuid {
	fn fmt(&self, F: &mut fmt::Formatter<'_>) -> fmt::Result {

		let B = &self.0;
		write!(
			F,
			"{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
			u32::from_le_bytes([B[0], B[1], B[2], B[3]]),
			u16::from_le_bytes([B[4], B[5]]),
			u16::from_le_bytes([B[6], B[7]]),
			B[8],
			B[9],
			B[10],
			B[11],
			B[12],
			B[13],
			B[14],
			B[15]
		)

	}
}

impl fmt::Debug for WireGuid {
	fn fmt(&self, F: &mut fmt::Formatter<'_>) -> fmt::Result {
		fmt::Display::fmt(self, F)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconKey {
	Guid(WireGuid),
	Wnd { hwnd: u32, uid: u32 },
}

#[cfg(test)]
pub(crate) struct XorShift(pub u64);

#[cfg(test)]
impl XorShift {
	pub fn next(&mut self) -> u64 {

		let mut X = self.0;
		X ^= X >> 12;
		X ^= X << 25;
		X ^= X >> 27;
		self.0 = X;
		X.wrapping_mul(0x2545_F491_4F6C_DD1D)

	}

	pub fn below(&mut self, N: u64) -> u64 {
		self.next() % N
	}

	pub fn bytes(&mut self, N: usize) -> Vec<u8> {
		(0..N).map(|_| self.next() as u8).collect()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn handles_sign_extend_and_narrow() {

		assert_eq!(sign_extend_handle(0), 0);
		assert_eq!(sign_extend_handle(0x0001_0002), 0x0001_0002);
		assert_eq!(sign_extend_handle(0x7FFF_FFFF), 0x7FFF_FFFF);
		assert_eq!(sign_extend_handle(0x8000_0000), -0x8000_0000);
		assert_eq!(sign_extend_handle(0xFFFF_FFFF), -1);
		for H in [0u32, 1, 0x1234_5678, 0x8000_0001, 0xFFFF_FFFF] {
			assert_eq!(narrow_handle(sign_extend_handle(H)), H);
		}
		assert_eq!(narrow_handle(0x1_0000_0042), 0x42);

	}

	#[test]
	fn kinds_round_trip() {

		for K in [TrayKind::AppBar, TrayKind::NotifyIcon, TrayKind::ServiceObject, TrayKind::IconRect] {
			assert_eq!(TrayKind::from_dw_data(K.dw_data()), Some(K));
			assert!(!K.name().is_empty());
		}
		assert_eq!(TrayKind::from_dw_data(4), None);
		assert_eq!(TrayKind::from_dw_data(usize::MAX), None);

	}

	#[test]
	fn unknown_kind_is_an_error_not_a_panic() {

		assert_eq!(parse_copydata(4, &[0; 100]), Err(WireError::UnknownKind(4)));
		assert_eq!(parse_copydata(usize::MAX, &[]), Err(WireError::UnknownKind(usize::MAX)));

	}

	#[test]
	fn versions_are_0_3_4_only() {

		assert_eq!(IconVersion::from_raw(0), Some(IconVersion::V0));
		assert_eq!(IconVersion::from_raw(3), Some(IconVersion::V3));
		assert_eq!(IconVersion::from_raw(4), Some(IconVersion::V4));
		for Bad in [1, 2, 5, 6, 0x100, u32::MAX] {
			assert_eq!(IconVersion::from_raw(Bad), None, "{Bad}");
		}
		assert!(!IconVersion::V0.at_least_v3());
		assert!(IconVersion::V3.at_least_v3());
		assert!(IconVersion::V4.at_least_v3());
		assert_eq!(IconVersion::default(), IconVersion::V0);
		for V in [IconVersion::V0, IconVersion::V3, IconVersion::V4] {
			assert_eq!(IconVersion::from_raw(V.raw()), Some(V));
		}

	}

	#[test]
	fn guid_displays_in_registry_form() {

		let G = WireGuid::from_parts(0x7820AE73, 0x23E3, 0x4229, [0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C]);
		assert_eq!(G.to_string(), "{7820AE73-23E3-4229-82C1-E41CB67D5B9C}");
		assert_eq!(&G.0[0..4], &[0x73, 0xAE, 0x20, 0x78], "Data1 is little endian in memory");
		assert!(!G.is_zero());
		assert!(WireGuid::default().is_zero());
		assert_eq!(WireGuid::default().to_string(), "{00000000-0000-0000-0000-000000000000}");

	}

	#[test]
	fn fuzz_never_panics() {

		let mut Rng = XorShift(0x9E37_79B9_7F4A_7C15);
		let ValidNotify = notify::tests_support::golden_full();
		let ValidAppbar = appbar::tests_support::golden_v3();
		let ValidService = service::tests_support::golden();
		let ValidRect = rect::tests_support::golden();
		for Round in 0..40_000u32 {
			let Dw = Rng.below(6) as usize;
			let mut B = match Round % 4 {
				0 => {
					let N = Rng.below(1200) as usize;
					Rng.bytes(N)
				}
				1 => {
					let N = Rng.below(1100) as usize;
					let mut V = NOTIFY_SIGNATURE.to_le_bytes().to_vec();
					V.extend_from_slice(&(Rng.below(7) as u32).to_le_bytes());
					V.extend(Rng.bytes(N));
					V
				}
				2 => {
					let Src = match Rng.below(4) {
						0 => &ValidNotify,
						1 => &ValidAppbar,
						2 => &ValidService,
						_ => &ValidRect,
					};
					let Cut = Rng.below(Src.len() as u64 + 8) as usize;
					Src[..Cut.min(Src.len())].to_vec()
				}
				_ => {
					let mut V = match Rng.below(4) {
						0 => ValidNotify.clone(),
						1 => ValidAppbar.clone(),
						2 => ValidService.clone(),
						_ => ValidRect.clone(),
					};
					for _ in 0..1 + Rng.below(8) {
						let I = Rng.below(V.len() as u64) as usize;
						V[I] = Rng.next() as u8;
					}
					V
				}
			};
			if Round % 4000 == 0 {
				B.extend(Rng.bytes(200_000));
			}
			if let Ok(Req) = parse_copydata(Dw, &B) {
				match Req {
					TrayRequest::Icon(I) => {
						assert!(I.data.tip.encode_utf16().count() <= 127);
						assert!(I.data.info.encode_utf16().count() <= 255);
						assert!(I.data.info_title.encode_utf16().count() <= 63);
					}
					TrayRequest::AppBar(a) => assert!(a.trailing_len <= B.len()),
					_ => {}
				}
			}
		}

	}
}
