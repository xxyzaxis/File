use super::bytes::{array16_at, set_u32, set_wide_field, u32_at, wide_field};
use super::{IconKey, IconVersion, WireError, WireGuid, NOTIFY_SIGNATURE, sign_extend_handle};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Nim {
	Add,
	Modify,
	Delete,
	SetFocus,
	SetVersion,
}

impl Nim {
	pub fn from_u32(V: u32) -> Option<Nim> {
		match V {
			0 => Some(Nim::Add),
			1 => Some(Nim::Modify),
			2 => Some(Nim::Delete),
			3 => Some(Nim::SetFocus),
			4 => Some(Nim::SetVersion),
			_ => None,
		}
	}

	pub fn as_u32(self) -> u32 {
		match self {
			Nim::Add => 0,
			Nim::Modify => 1,
			Nim::Delete => 2,
			Nim::SetFocus => 3,
			Nim::SetVersion => 4,
		}
	}

	pub fn name(self) -> &'static str {
		match self {
			Nim::Add => "NIM_ADD",
			Nim::Modify => "NIM_MODIFY",
			Nim::Delete => "NIM_DELETE",
			Nim::SetFocus => "NIM_SETFOCUS",
			Nim::SetVersion => "NIM_SETVERSION",
		}
	}
}

pub mod nif {
	pub const MESSAGE: u32 = 0x01;
	pub const ICON: u32 = 0x02;
	pub const TIP: u32 = 0x04;
	pub const STATE: u32 = 0x08;
	pub const INFO: u32 = 0x10;
	pub const GUID: u32 = 0x20;
	pub const REALTIME: u32 = 0x40;
	pub const SHOWTIP: u32 = 0x80;
}

pub mod nis {
	pub const HIDDEN: u32 = 1;
	pub const SHAREDICON: u32 = 2;
}

pub mod niif {
	pub const NONE: u32 = 0;
	pub const INFO: u32 = 1;
	pub const WARNING: u32 = 2;
	pub const ERROR: u32 = 3;
	pub const USER: u32 = 4;
	pub const ICON_MASK: u32 = 0x0F;
	pub const NOSOUND: u32 = 0x10;
	pub const LARGE_ICON: u32 = 0x20;
	pub const RESPECT_QUIET_TIME: u32 = 0x80;
}

pub mod off {
	pub const CB_SIZE: usize = 0x000;
	pub const HWND: usize = 0x004;
	pub const UID: usize = 0x008;
	pub const FLAGS: usize = 0x00C;
	pub const CALLBACK: usize = 0x010;
	pub const ICON: usize = 0x014;
	pub const TIP: usize = 0x018;
	pub const STATE: usize = 0x118;
	pub const STATE_MASK: usize = 0x11C;
	pub const INFO: usize = 0x120;
	pub const TIMEOUT_VERSION: usize = 0x320;
	pub const INFO_TITLE: usize = 0x324;
	pub const INFO_FLAGS: usize = 0x3A4;
	pub const GUID: usize = 0x3A8;
	pub const BALLOON_ICON: usize = 0x3B8;
	pub const END: usize = 0x3BC;
}

pub const TIP_UNITS: usize = 128;
pub const INFO_UNITS: usize = 256;
pub const TITLE_UNITS: usize = 64;

pub const HEADER_LEN: usize = 8;
pub const PAYLOAD_LEN: usize = HEADER_LEN + off::END;
pub const MIN_PAYLOAD_LEN: usize = HEADER_LEN + off::TIP;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DataTier {
	Core,
	V1,
	V2,
	V3,
	Full,
}

impl DataTier {
	pub fn from_len(N: usize) -> Option<DataTier> {
		if N >= off::END {
			Some(DataTier::Full)
		} else if N >= off::BALLOON_ICON {
			Some(DataTier::V3)
		} else if N >= off::INFO_FLAGS + 4 {
			Some(DataTier::V2)
		} else if N >= off::TIP + 64 * 2 {
			Some(DataTier::V1)
		} else if N >= off::TIP {
			Some(DataTier::Core)
		} else {
			None
		}
	}

	pub fn allowed_flags(self) -> u32 {

		let mut F = nif::MESSAGE | nif::ICON | nif::TIP | nif::REALTIME | nif::SHOWTIP;
		if self >= DataTier::V2 {
			F |= nif::STATE | nif::INFO;
		}
		if self >= DataTier::V3 {
			F |= nif::GUID;
		}
		F

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SenderLayout {
	pub bits: u8,
	pub variant: SenderVariant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SenderVariant {
	V1,
	V2,
	V3,
	Full,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalloonRequest {
	pub title: String,
	pub text: String,
	pub info_flags: u32,
	pub kind: BalloonKind,
	pub no_sound: bool,
	pub large_icon: bool,
	pub respect_quiet_time: bool,
	pub realtime: bool,
	pub user_icon: Option<isize>,
	pub timeout_ms: u32,
}

impl BalloonRequest {
	pub fn is_removal(&self) -> bool {
		self.text.is_empty()
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BalloonKind {
	None,
	Info,
	Warning,
	Error,
	User,
	Other(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateUpdate {
	pub state: u32,
	pub mask: u32,
}

impl StateUpdate {
	pub fn hidden(&self) -> Option<bool> {
		(self.mask & nis::HIDDEN != 0).then_some(self.state & nis::HIDDEN != 0)
	}

	pub fn shared_icon(&self) -> Option<bool> {
		(self.mask & nis::SHAREDICON != 0).then_some(self.state & nis::SHAREDICON != 0)
	}

	pub fn merge(&self, Stored: u32) -> u32 {
		(Stored & !self.mask) | (self.state & self.mask)
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyIconData {
	pub cb_size: u32,
	pub hwnd: u32,
	pub uid: u32,
	pub flags: u32,
	pub callback_message: u32,
	pub icon: u32,
	pub tip: String,
	pub state: u32,
	pub state_mask: u32,
	pub info: String,
	pub timeout_or_version: u32,
	pub info_title: String,
	pub info_flags: u32,
	pub guid: WireGuid,
	pub balloon_icon: u32,
	pub tier: DataTier,
}

impl NotifyIconData {
	pub fn parse(Data: &[u8]) -> Result<NotifyIconData, WireError> {

		let Tier = DataTier::from_len(Data.len()).ok_or(WireError::Truncated {
			what: "NOTIFYICONDATAW",
			need: off::TIP,
			have: Data.len(),
		})?;
		let Data = &Data[..Data.len().min(off::END)];
		let Scalar = |At: usize, Min: DataTier| if Tier >= Min { u32_at(Data, At).unwrap_or(0) } else { 0 };
		let Tip = wide_field(Data, off::TIP, TIP_UNITS);
		let (Info, InfoTitle) = if Tier >= DataTier::V2 {
			(wide_field(Data, off::INFO, INFO_UNITS), wide_field(Data, off::INFO_TITLE, TITLE_UNITS))
		} else {
			(String::new(), String::new())
		};
		let Guid = if Tier >= DataTier::V3 { array16_at(Data, off::GUID).map(WireGuid).unwrap_or_default() } else { WireGuid::default() };
		Ok(NotifyIconData {
			cb_size: Scalar(off::CB_SIZE, DataTier::Core),
			hwnd: Scalar(off::HWND, DataTier::Core),
			uid: Scalar(off::UID, DataTier::Core),
			flags: Scalar(off::FLAGS, DataTier::Core),
			callback_message: Scalar(off::CALLBACK, DataTier::Core),
			icon: Scalar(off::ICON, DataTier::Core),
			tip: Tip,
			state: Scalar(off::STATE, DataTier::V2),
			state_mask: Scalar(off::STATE_MASK, DataTier::V2),
			info: Info,
			timeout_or_version: Scalar(off::TIMEOUT_VERSION, DataTier::V2),
			info_title: InfoTitle,
			info_flags: Scalar(off::INFO_FLAGS, DataTier::V2),
			guid: Guid,
			balloon_icon: Scalar(off::BALLOON_ICON, DataTier::Full),
			tier: Tier,
		})

	}

	pub fn encode(&self) -> Vec<u8> {

		let mut B = vec![0u8; off::END];
		set_u32(&mut B, off::CB_SIZE, self.cb_size);
		set_u32(&mut B, off::HWND, self.hwnd);
		set_u32(&mut B, off::UID, self.uid);
		set_u32(&mut B, off::FLAGS, self.flags);
		set_u32(&mut B, off::CALLBACK, self.callback_message);
		set_u32(&mut B, off::ICON, self.icon);
		set_wide_field(&mut B, off::TIP, TIP_UNITS, &self.tip);
		set_u32(&mut B, off::STATE, self.state);
		set_u32(&mut B, off::STATE_MASK, self.state_mask);
		set_wide_field(&mut B, off::INFO, INFO_UNITS, &self.info);
		set_u32(&mut B, off::TIMEOUT_VERSION, self.timeout_or_version);
		set_wide_field(&mut B, off::INFO_TITLE, TITLE_UNITS, &self.info_title);
		set_u32(&mut B, off::INFO_FLAGS, self.info_flags);
		B[off::GUID..off::GUID + 16].copy_from_slice(&self.guid.0);
		set_u32(&mut B, off::BALLOON_ICON, self.balloon_icon);
		B

	}

	pub fn effective_flags(&self) -> u32 {
		self.flags & self.tier.allowed_flags()
	}

	fn has(&self, Flag: u32) -> bool {
		self.effective_flags() & Flag != 0
	}

	pub fn hwnd_handle(&self) -> isize {
		sign_extend_handle(self.hwnd)
	}

	pub fn key(&self) -> IconKey {
		if self.has(nif::GUID) && !self.guid.is_zero() {
			IconKey::Guid(self.guid)
		} else {
			IconKey::Wnd { hwnd: self.hwnd, uid: self.uid }
		}
	}

	pub fn callback(&self) -> Option<u32> {
		self.has(nif::MESSAGE).then_some(self.callback_message)
	}

	pub fn icon_handle(&self) -> Option<isize> {
		self.has(nif::ICON).then(|| sign_extend_handle(self.icon))
	}

	pub fn tip_text(&self) -> Option<&str> {
		self.has(nif::TIP).then_some(self.tip.as_str())
	}

	pub fn state_update(&self) -> Option<StateUpdate> {
		self.has(nif::STATE).then_some(StateUpdate { state: self.state, mask: self.state_mask })
	}

	pub fn balloon(&self) -> Option<BalloonRequest> {

		if !self.has(nif::INFO) {
			return None;
		}
		let Kind = match self.info_flags & niif::ICON_MASK {
			niif::NONE => BalloonKind::None,
			niif::INFO => BalloonKind::Info,
			niif::WARNING => BalloonKind::Warning,
			niif::ERROR => BalloonKind::Error,
			niif::USER => BalloonKind::User,
			Other => BalloonKind::Other(Other),
		};
		Some(BalloonRequest {
			title: self.info_title.clone(),
			text: self.info.clone(),
			info_flags: self.info_flags,
			kind: Kind,
			no_sound: self.info_flags & niif::NOSOUND != 0,
			large_icon: self.info_flags & niif::LARGE_ICON != 0,
			respect_quiet_time: self.info_flags & niif::RESPECT_QUIET_TIME != 0,
			realtime: self.flags & nif::REALTIME != 0,
			user_icon: (self.tier >= DataTier::Full && self.balloon_icon != 0).then(|| sign_extend_handle(self.balloon_icon)),
			timeout_ms: self.timeout_or_version,
		})

	}

	pub fn requested_version(&self) -> Option<IconVersion> {

		if self.tier < DataTier::V2 {
			return None;
		}
		IconVersion::from_raw(self.timeout_or_version)

	}

	pub fn sender_layouts(&self) -> Vec<SenderLayout> {

		const TABLE: [(u32, u8, SenderVariant); 8] = [
			(152, 32, SenderVariant::V1),
			(936, 32, SenderVariant::V2),
			(952, 32, SenderVariant::V3),
			(956, 32, SenderVariant::Full),
			(168, 64, SenderVariant::V1),
			(952, 64, SenderVariant::V2),
			(968, 64, SenderVariant::V3),
			(976, 64, SenderVariant::Full),
		];
		TABLE.iter().filter(|(Cb, _, _)| *Cb == self.cb_size).map(|&(_, Bits, Variant)| SenderLayout { bits: Bits, variant: Variant }).collect()

	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyIconRequest {
	pub message: Nim,
	pub data: NotifyIconData,
	pub trailing_len: usize,
	pub trailing_word: Option<u32>,
}

impl NotifyIconRequest {
	pub fn parse(Payload: &[u8]) -> Result<NotifyIconRequest, WireError> {

		let Sig = u32_at(Payload, 0).ok_or(WireError::Truncated { what: "tray notify header", need: HEADER_LEN, have: Payload.len() })?;
		let Msg = u32_at(Payload, 4).ok_or(WireError::Truncated { what: "tray notify header", need: HEADER_LEN, have: Payload.len() })?;
		if Sig != NOTIFY_SIGNATURE {
			return Err(WireError::BadSignature { found: Sig });
		}
		let Message = Nim::from_u32(Msg).ok_or(WireError::UnknownNotifyMessage(Msg))?;
		if Payload.len() < MIN_PAYLOAD_LEN {
			return Err(WireError::Truncated { what: "tray notify data", need: MIN_PAYLOAD_LEN, have: Payload.len() });
		}
		let Data = NotifyIconData::parse(&Payload[HEADER_LEN..])?;
		let TrailingLen = Payload.len().saturating_sub(PAYLOAD_LEN);
		let TrailingWord = if TrailingLen >= 4 { u32_at(Payload, PAYLOAD_LEN) } else { None };
		Ok(NotifyIconRequest { message: Message, data: Data, trailing_len: TrailingLen, trailing_word: TrailingWord })

	}

	pub fn encode(&self) -> Vec<u8> {

		let mut B = vec![0u8; HEADER_LEN];
		set_u32(&mut B, 0, NOTIFY_SIGNATURE);
		set_u32(&mut B, 4, self.message.as_u32());
		B.extend_from_slice(&self.data.encode());
		if let Some(W) = self.trailing_word {
			B.extend_from_slice(&W.to_le_bytes());
		}
		B

	}
}

pub fn nif_names(Flags: u32) -> String {

	let Names = [
		(nif::MESSAGE, "MESSAGE"),
		(nif::ICON, "ICON"),
		(nif::TIP, "TIP"),
		(nif::STATE, "STATE"),
		(nif::INFO, "INFO"),
		(nif::GUID, "GUID"),
		(nif::REALTIME, "REALTIME"),
		(nif::SHOWTIP, "SHOWTIP"),
	];
	let mut Out: Vec<String> = Names.iter().filter(|(B, _)| Flags & B != 0).map(|(_, N)| (*N).to_string()).collect();
	let Unknown = Flags & !0xFF;
	if Unknown != 0 {
		Out.push(format!("{Unknown:#x}"));
	}
	if Out.is_empty() {
		"-".into()
	} else {
		Out.join("|")
	}

}

#[cfg(test)]
pub(crate) mod tests_support {
	pub fn put32(B: &mut [u8], At: usize, V: u32) {
		B[At..At + 4].copy_from_slice(&V.to_le_bytes());
	}

	pub fn put_wide(B: &mut [u8], At: usize, S: &str) {
		for (I, U) in S.encode_utf16().enumerate() {
			B[At + I * 2..At + I * 2 + 2].copy_from_slice(&U.to_le_bytes());
		}
	}

	pub fn golden_full() -> Vec<u8> {

		let mut B = vec![0u8; 964];
		put32(&mut B, 0x000, 0x3475_3423);
		put32(&mut B, 0x004, 0);
		put32(&mut B, 0x008, 956);
		put32(&mut B, 0x00C, 0x0001_0ABC);
		put32(&mut B, 0x010, 7);
		put32(&mut B, 0x014, 0x3F);
		put32(&mut B, 0x018, 0x8000 + 5);
		put32(&mut B, 0x01C, 0xFFFF_FF00);
		put_wide(&mut B, 0x020, "Tip text");
		put32(&mut B, 0x120, 1);
		put32(&mut B, 0x124, 3);
		put_wide(&mut B, 0x128, "Balloon body");
		put32(&mut B, 0x328, 5000);
		put_wide(&mut B, 0x32C, "Balloon title");
		put32(&mut B, 0x3AC, 1 | 0x10);
		B[0x3B0..0x3C0].copy_from_slice(&[0x73, 0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D, 0x5B, 0x9C]);
		put32(&mut B, 0x3C0, 0x0002_0003);
		B

	}
}

#[cfg(test)]
mod tests {
	use super::tests_support::*;
	use super::*;
	use crate::tray_wire::XorShift;

	fn full() -> NotifyIconRequest {
		NotifyIconRequest::parse(&golden_full()).expect("golden block parses")
	}

	#[test]
	fn constants_match_the_sdk_header() {

		use windows::Win32::UI::Shell as sh;
		assert_eq!(nif::MESSAGE, sh::NIF_MESSAGE.0);
		assert_eq!(nif::ICON, sh::NIF_ICON.0);
		assert_eq!(nif::TIP, sh::NIF_TIP.0);
		assert_eq!(nif::STATE, sh::NIF_STATE.0);
		assert_eq!(nif::INFO, sh::NIF_INFO.0);
		assert_eq!(nif::GUID, sh::NIF_GUID.0);
		assert_eq!(nif::REALTIME, sh::NIF_REALTIME.0);
		assert_eq!(nif::SHOWTIP, sh::NIF_SHOWTIP.0);
		assert_eq!(nis::HIDDEN, sh::NIS_HIDDEN.0);
		assert_eq!(nis::SHAREDICON, sh::NIS_SHAREDICON.0);
		assert_eq!(niif::INFO, sh::NIIF_INFO.0);
		assert_eq!(niif::WARNING, sh::NIIF_WARNING.0);
		assert_eq!(niif::ERROR, sh::NIIF_ERROR.0);
		assert_eq!(niif::USER, sh::NIIF_USER.0);
		assert_eq!(niif::ICON_MASK, sh::NIIF_ICON_MASK.0);
		assert_eq!(niif::NOSOUND, sh::NIIF_NOSOUND.0);
		assert_eq!(niif::LARGE_ICON, sh::NIIF_LARGE_ICON.0);
		assert_eq!(niif::RESPECT_QUIET_TIME, sh::NIIF_RESPECT_QUIET_TIME.0);
		assert_eq!(Nim::Add.as_u32(), sh::NIM_ADD.0);
		assert_eq!(Nim::Modify.as_u32(), sh::NIM_MODIFY.0);
		assert_eq!(Nim::Delete.as_u32(), sh::NIM_DELETE.0);
		assert_eq!(Nim::SetFocus.as_u32(), sh::NIM_SETFOCUS.0);
		assert_eq!(Nim::SetVersion.as_u32(), sh::NIM_SETVERSION.0);

	}

	#[test]
	fn layout_sizes_match_the_real_structure() {

		assert_eq!(off::TIP + TIP_UNITS * 2, off::STATE);
		assert_eq!(off::INFO + INFO_UNITS * 2, off::TIMEOUT_VERSION);
		assert_eq!(off::INFO_TITLE + TITLE_UNITS * 2, off::INFO_FLAGS);
		assert_eq!(off::GUID + 16, off::BALLOON_ICON);
		assert_eq!(off::BALLOON_ICON + 4, off::END);
		assert_eq!(off::END, 956);
		assert_eq!(PAYLOAD_LEN, 964);
		assert_eq!(std::mem::size_of::<windows::Win32::UI::Shell::NOTIFYICONDATAW>(), 976);

	}

	#[test]
	fn golden_block_every_field() {

		let R = full();
		assert_eq!(R.message, Nim::Add);
		assert_eq!(R.trailing_len, 0);
		assert_eq!(R.trailing_word, None);
		let D = &R.data;
		assert_eq!(D.tier, DataTier::Full);
		assert_eq!(D.cb_size, 956);
		assert_eq!(D.hwnd, 0x0001_0ABC);
		assert_eq!(D.uid, 7);
		assert_eq!(D.flags, 0x3F);
		assert_eq!(D.callback_message, 0x8005);
		assert_eq!(D.icon, 0xFFFF_FF00);
		assert_eq!(D.tip, "Tip text");
		assert_eq!(D.state, 1);
		assert_eq!(D.state_mask, 3);
		assert_eq!(D.info, "Balloon body");
		assert_eq!(D.timeout_or_version, 5000);
		assert_eq!(D.info_title, "Balloon title");
		assert_eq!(D.info_flags, 0x11);
		assert_eq!(D.guid.to_string(), "{7820AE73-23E3-4229-82C1-E41CB67D5B9C}");
		assert_eq!(D.balloon_icon, 0x0002_0003);

	}

	#[test]
	fn accessors_apply_the_flags() {

		let R = full();
		let D = &R.data;
		assert_eq!(D.hwnd_handle(), 0x0001_0ABC);
		assert_eq!(D.callback(), Some(0x8005));
		assert_eq!(D.icon_handle(), Some(-256), "hIcon is sign-extended");
		assert_eq!(D.tip_text(), Some("Tip text"));
		let S = D.state_update().unwrap();
		assert_eq!(S.hidden(), Some(true));
		assert_eq!(S.shared_icon(), Some(false));
		let B = D.balloon().unwrap();
		assert_eq!(B.title, "Balloon title");
		assert_eq!(B.text, "Balloon body");
		assert_eq!(B.kind, BalloonKind::Info);
		assert!(B.no_sound && !B.large_icon && !B.respect_quiet_time && !B.realtime);
		assert_eq!(B.user_icon, Some(0x0002_0003));
		assert_eq!(B.timeout_ms, 5000);
		assert!(!B.is_removal());
		assert_eq!(D.key(), IconKey::Guid(D.guid));

		let mut Raw = golden_full();
		put32(&mut Raw, 0x014, 0);
		let R = NotifyIconRequest::parse(&Raw).unwrap();
		let D = &R.data;
		assert_eq!(D.callback(), None);
		assert_eq!(D.icon_handle(), None);
		assert_eq!(D.tip_text(), None);
		assert_eq!(D.state_update(), None);
		assert_eq!(D.balloon(), None);
		assert_eq!(D.key(), IconKey::Wnd { hwnd: 0x0001_0ABC, uid: 7 });

	}

	#[test]
	fn single_flags_each_enable_only_their_field() {
		for (Flag, Which) in [(nif::MESSAGE, 0), (nif::ICON, 1), (nif::TIP, 2), (nif::STATE, 3), (nif::INFO, 4), (nif::GUID, 5)] {
			let mut Raw = golden_full();
			put32(&mut Raw, 0x014, Flag);
			let D = NotifyIconRequest::parse(&Raw).unwrap().data;
			let Present = [
				D.callback().is_some(),
				D.icon_handle().is_some(),
				D.tip_text().is_some(),
				D.state_update().is_some(),
				D.balloon().is_some(),
				matches!(D.key(), IconKey::Guid(_)),
			];
			for (I, P) in Present.iter().enumerate() {
				assert_eq!(*P, I == Which, "flag {Flag:#x}, field {I}");
			}
		}
	}

	#[test]
	fn nif_guid_with_a_zero_guid_keys_by_window() {

		let mut Raw = golden_full();
		Raw[0x3B0..0x3C0].fill(0);
		let D = NotifyIconRequest::parse(&Raw).unwrap().data;
		assert_eq!(D.key(), IconKey::Wnd { hwnd: 0x0001_0ABC, uid: 7 });

	}

	#[test]
	fn icon_clear_and_removal_balloon() {

		let mut Raw = golden_full();
		put32(&mut Raw, 0x01C, 0);
		put_wide(&mut Raw, 0x128, "");
		Raw[0x128..0x128 + 24].fill(0);
		let D = NotifyIconRequest::parse(&Raw).unwrap().data;
		assert_eq!(D.icon_handle(), Some(0));
		assert!(D.balloon().unwrap().is_removal());

	}

	#[test]
	fn balloon_kinds_and_flags() {

		for (Flags, Kind) in [
			(0, BalloonKind::None),
			(1, BalloonKind::Info),
			(2, BalloonKind::Warning),
			(3, BalloonKind::Error),
			(4, BalloonKind::User),
			(5, BalloonKind::Other(5)),
			(0x0F, BalloonKind::Other(0x0F)),
		] {
			let mut Raw = golden_full();
			put32(&mut Raw, 0x3AC, Flags | 0x20 | 0x80);
			let B = NotifyIconRequest::parse(&Raw).unwrap().data.balloon().unwrap();
			assert_eq!(B.kind, Kind);
			assert!(B.large_icon && B.respect_quiet_time && !B.no_sound);
		}
		let mut Raw = golden_full();
		put32(&mut Raw, 0x014, 0x10 | 0x40);
		let B = NotifyIconRequest::parse(&Raw).unwrap().data.balloon().unwrap();
		assert!(B.realtime);
		put32(&mut Raw, 0x3C0, 0);
		assert_eq!(NotifyIconRequest::parse(&Raw).unwrap().data.balloon().unwrap().user_icon, None);

	}

	#[test]
	fn state_merge_changes_only_masked_bits() {

		let S = StateUpdate { state: 0b01, mask: 0b01 };
		assert_eq!(S.merge(0b10), 0b11);
		let S = StateUpdate { state: 0b00, mask: 0b01 };
		assert_eq!(S.merge(0b11), 0b10);
		let S = StateUpdate { state: 0b11, mask: 0b00 };
		assert_eq!(S.merge(0b10), 0b10, "an empty mask changes nothing");
		assert_eq!(StateUpdate { state: 2, mask: 2 }.shared_icon(), Some(true));
		assert_eq!(StateUpdate { state: 1, mask: 2 }.hidden(), None);

	}

	#[test]
	fn every_nim_message_parses_and_others_do_not() {

		for M in 0..5u32 {
			let mut Raw = golden_full();
			put32(&mut Raw, 4, M);
			assert_eq!(NotifyIconRequest::parse(&Raw).unwrap().message.as_u32(), M);
		}
		for M in [5u32, 6, 0xFF, u32::MAX] {
			let mut Raw = golden_full();
			put32(&mut Raw, 4, M);
			assert_eq!(NotifyIconRequest::parse(&Raw), Err(WireError::UnknownNotifyMessage(M)));
		}

	}

	#[test]
	fn set_version_reads_the_union_word() {
		for (V, Want) in [(0, Some(IconVersion::V0)), (3, Some(IconVersion::V3)), (4, Some(IconVersion::V4)), (1, None), (5, None), (5000, None)] {
			let mut Raw = golden_full();
			put32(&mut Raw, 4, 4);
			put32(&mut Raw, 0x328, V);
			let R = NotifyIconRequest::parse(&Raw).unwrap();
			assert_eq!(R.message, Nim::SetVersion);
			assert_eq!(R.data.requested_version(), Want, "version {V}");
		}
	}

	#[test]
	fn a_short_set_version_block_asks_for_nothing() {

		let mut Raw = golden_full();
		put32(&mut Raw, 4, 4);
		put32(&mut Raw, 0x328, 4);
		for N in MIN_PAYLOAD_LEN..=Raw.len() {
			let R = NotifyIconRequest::parse(&Raw[..N]).unwrap();
			let Whole = R.data.tier >= DataTier::V2;
			assert_eq!(R.data.requested_version(), Whole.then_some(IconVersion::V4), "len {N}");
		}

	}

	#[test]
	fn wrong_signature_is_rejected() {
		for Sig in [0u32, 0x3475_3422, 0x2334_7534, u32::MAX] {
			let mut Raw = golden_full();
			put32(&mut Raw, 0, Sig);
			assert_eq!(NotifyIconRequest::parse(&Raw), Err(WireError::BadSignature { found: Sig }));
		}
	}

	#[test]
	fn every_truncation_is_handled() {

		let Raw = golden_full();
		for N in 0..=Raw.len() {
			let R = NotifyIconRequest::parse(&Raw[..N]);
			if N < MIN_PAYLOAD_LEN {
				assert!(matches!(R, Err(WireError::Truncated { .. })), "len {N}: {R:?}");
			} else {
				let R = R.unwrap_or_else(|E| panic!("len {N}: {E}"));
				let Want = DataTier::from_len(N - 8).unwrap();
				assert_eq!(R.data.tier, Want, "len {N}");
				assert_eq!(R.data.hwnd, 0x0001_0ABC);
				if Want < DataTier::V2 {
					assert!(R.data.info.is_empty() && R.data.info_title.is_empty());
					assert_eq!(R.data.state_mask, 0);
					assert_eq!(R.data.state_update(), None);
					assert_eq!(R.data.balloon(), None);
				}
				if Want < DataTier::V3 {
					assert!(R.data.guid.is_zero());
					assert!(matches!(R.data.key(), IconKey::Wnd { .. }));
				}
				if Want < DataTier::Full {
					assert_eq!(R.data.balloon_icon, 0);
				}
			}
		}
		assert!(matches!(NotifyIconRequest::parse(&[1, 2, 3]), Err(WireError::Truncated { .. })));
		assert_eq!(NotifyIconRequest::parse(&[0; 8]), Err(WireError::BadSignature { found: 0 }));

	}

	#[test]
	fn tiers_follow_the_documented_sizes() {

		assert_eq!(DataTier::from_len(0), None);
		assert_eq!(DataTier::from_len(0x17), None);
		assert_eq!(DataTier::from_len(0x18), Some(DataTier::Core));
		assert_eq!(DataTier::from_len(0x97), Some(DataTier::Core));
		assert_eq!(DataTier::from_len(0x98), Some(DataTier::V1));
		assert_eq!(DataTier::from_len(0x3A7), Some(DataTier::V1));
		assert_eq!(DataTier::from_len(0x3A8), Some(DataTier::V2));
		assert_eq!(DataTier::from_len(0x3B7), Some(DataTier::V2));
		assert_eq!(DataTier::from_len(0x3B8), Some(DataTier::V3));
		assert_eq!(DataTier::from_len(0x3BB), Some(DataTier::V3));
		assert_eq!(DataTier::from_len(0x3BC), Some(DataTier::Full));
		assert_eq!(DataTier::from_len(100_000), Some(DataTier::Full));
		assert_eq!(DataTier::Core.allowed_flags() & (nif::STATE | nif::INFO | nif::GUID), 0);
		assert_eq!(DataTier::V2.allowed_flags() & nif::GUID, 0);
		assert_ne!(DataTier::V2.allowed_flags() & nif::INFO, 0);
		assert_ne!(DataTier::V3.allowed_flags() & nif::GUID, 0);

	}

	#[test]
	fn old_sender_blocks_ignore_flags_their_size_cannot_back() {

		let Raw = &golden_full()[..8 + 0x98];
		let D = NotifyIconRequest::parse(Raw).unwrap().data;
		assert_eq!(D.tier, DataTier::V1);
		assert_eq!(D.effective_flags(), nif::MESSAGE | nif::ICON | nif::TIP);
		assert_eq!(D.balloon(), None);
		assert_eq!(D.state_update(), None);
		assert!(matches!(D.key(), IconKey::Wnd { .. }));
		assert_eq!(D.tip_text(), Some("Tip text"));

	}

	#[test]
	fn v2_and_v3_sized_blocks() {

		let Raw = golden_full();
		let V2 = NotifyIconRequest::parse(&Raw[..8 + 0x3A8]).unwrap().data;
		assert_eq!(V2.tier, DataTier::V2);
		assert!(V2.balloon().is_some() && V2.state_update().is_some());
		assert!(V2.guid.is_zero() && matches!(V2.key(), IconKey::Wnd { .. }));
		let v3 = NotifyIconRequest::parse(&Raw[..8 + 0x3B8]).unwrap().data;
		assert_eq!(v3.tier, DataTier::V3);
		assert!(matches!(v3.key(), IconKey::Guid(_)));
		assert_eq!(v3.balloon().unwrap().user_icon, None, "hBalloonIcon is not inside a V3-sized block");

	}

	#[test]
	fn strings_that_fill_their_field_lose_the_last_unit() {

		let mut Raw = golden_full();
		for I in 0..128 {
			Raw[0x20 + I * 2] = b'x';
			Raw[0x20 + I * 2 + 1] = 0;
		}
		for I in 0..256 {
			Raw[0x128 + I * 2] = b'y';
			Raw[0x128 + I * 2 + 1] = 0;
		}
		for I in 0..64 {
			Raw[0x32C + I * 2] = b'z';
			Raw[0x32C + I * 2 + 1] = 0;
		}
		let D = NotifyIconRequest::parse(&Raw).unwrap().data;
		assert_eq!(D.tip, "x".repeat(127));
		assert_eq!(D.info, "y".repeat(255));
		assert_eq!(D.info_title, "z".repeat(63));

	}

	#[test]
	fn strings_stop_at_the_first_nul_and_keep_unicode() {

		let mut Raw = golden_full();
		Raw[0x20..0x20 + 256].fill(0);
		put_wide(&mut Raw, 0x20, "Sürücü \u{1F600}");
		Raw[0x20 + 2 * 20..0x20 + 2 * 20 + 2].copy_from_slice(&(b'Q' as u16).to_le_bytes());
		let D = NotifyIconRequest::parse(&Raw).unwrap().data;
		assert_eq!(D.tip, "Sürücü \u{1F600}");

	}

	#[test]
	fn round_trip_full_block() {

		let Raw = golden_full();
		let R = NotifyIconRequest::parse(&Raw).unwrap();
		assert_eq!(R.encode(), Raw, "bytes -> request -> bytes");
		assert_eq!(NotifyIconRequest::parse(&R.encode()).unwrap(), R, "request -> bytes -> request");

	}

	#[test]
	fn round_trip_with_trailing_word() {

		let mut Raw = golden_full();
		Raw.extend_from_slice(&4u32.to_le_bytes());
		let R = NotifyIconRequest::parse(&Raw).unwrap();
		assert_eq!(R.trailing_len, 4);
		assert_eq!(R.trailing_word, Some(4));
		assert_eq!(R.encode(), Raw);
		Raw.extend_from_slice(&[9; 30]);
		let R = NotifyIconRequest::parse(&Raw).unwrap();
		assert_eq!(R.trailing_len, 34);
		assert_eq!(R.trailing_word, Some(4));
		let mut Raw = golden_full();
		Raw.extend_from_slice(&[1, 2, 3]);
		let R = NotifyIconRequest::parse(&Raw).unwrap();
		assert_eq!((R.trailing_len, R.trailing_word), (3, None));

	}

	#[test]
	fn round_trip_built_from_fields() {

		let D = NotifyIconData {
			cb_size: 976,
			hwnd: 0xFFFF_0001,
			uid: 0xFFFF_FFFF,
			flags: nif::MESSAGE | nif::TIP | nif::GUID | nif::SHOWTIP,
			callback_message: 0x8123,
			icon: 0,
			tip: "x".repeat(127),
			state: 0,
			state_mask: 0,
			info: String::new(),
			timeout_or_version: 0,
			info_title: "t".repeat(63),
			info_flags: 0,
			guid: WireGuid::from_parts(1, 2, 3, [4; 8]),
			balloon_icon: 0,
			tier: DataTier::Full,
		};
		for Msg in [Nim::Add, Nim::Modify, Nim::Delete, Nim::SetFocus, Nim::SetVersion] {
			let R = NotifyIconRequest { message: Msg, data: D.clone(), trailing_len: 0, trailing_word: None };
			assert_eq!(NotifyIconRequest::parse(&R.encode()).unwrap(), R);
		}
		let mut Long = D.clone();
		Long.tip = "a".repeat(500);
		Long.info = "b".repeat(500);
		Long.info_title = "c".repeat(500);
		let Back = NotifyIconRequest::parse(&NotifyIconRequest { message: Nim::Add, data: Long, trailing_len: 0, trailing_word: None }.encode()).unwrap();
		assert_eq!(Back.data.tip.len(), 127);
		assert_eq!(Back.data.info.len(), 255);
		assert_eq!(Back.data.info_title.len(), 63);
		assert_eq!(Back.data.state, 0, "the field after the tip is untouched");

	}

	#[test]
	fn sixty_four_bit_and_thirty_two_bit_senders_send_the_same_layout() {

		let mut a = golden_full();
		let mut B = golden_full();
		put32(&mut a, 8, 956);
		put32(&mut B, 8, 976);
		let (Ra, Rb) = (NotifyIconRequest::parse(&a).unwrap(), NotifyIconRequest::parse(&B).unwrap());
		assert_eq!(Ra.data.sender_layouts(), vec![SenderLayout { bits: 32, variant: SenderVariant::Full }]);
		assert_eq!(Rb.data.sender_layouts(), vec![SenderLayout { bits: 64, variant: SenderVariant::Full }]);
		let mut RbFixed = Rb.clone();
		RbFixed.data.cb_size = 956;
		assert_eq!(Ra, RbFixed);

	}

	#[test]
	fn sender_layout_table() {

		for (Cb, Bits, Variant) in [
			(152, 32, SenderVariant::V1),
			(936, 32, SenderVariant::V2),
			(956, 32, SenderVariant::Full),
			(168, 64, SenderVariant::V1),
			(968, 64, SenderVariant::V3),
			(976, 64, SenderVariant::Full),
		] {
			let mut Raw = golden_full();
			put32(&mut Raw, 8, Cb);
			let L = NotifyIconRequest::parse(&Raw).unwrap().data.sender_layouts();
			assert_eq!(L, vec![SenderLayout { bits: Bits, variant: Variant }], "cbSize {Cb}");
		}
		let mut Raw = golden_full();
		put32(&mut Raw, 8, 952);
		let L = NotifyIconRequest::parse(&Raw).unwrap().data.sender_layouts();
		assert_eq!(L, vec![SenderLayout { bits: 32, variant: SenderVariant::V3 }, SenderLayout { bits: 64, variant: SenderVariant::V2 }]);
		for Cb in [0u32, 1, 100, 957, 4000, u32::MAX] {
			let mut Raw = golden_full();
			put32(&mut Raw, 8, Cb);
			assert!(NotifyIconRequest::parse(&Raw).unwrap().data.sender_layouts().is_empty(), "cbSize {Cb}");
		}

	}

	#[test]
	fn handles_are_sign_extended_for_win32() {

		let mut Raw = golden_full();
		put32(&mut Raw, 0x00C, 0xFFFF_FFFE);
		let D = NotifyIconRequest::parse(&Raw).unwrap().data;
		assert_eq!(D.hwnd_handle(), -2);
		assert_eq!(D.hwnd, 0xFFFF_FFFE, "the raw 32 bits are kept for the key");

	}

	#[test]
	fn nif_names_lists_bits() {

		assert_eq!(nif_names(0), "-");
		assert_eq!(nif_names(nif::MESSAGE | nif::ICON | nif::TIP), "MESSAGE|ICON|TIP");
		assert_eq!(nif_names(0xFF), "MESSAGE|ICON|TIP|STATE|INFO|GUID|REALTIME|SHOWTIP");
		assert_eq!(nif_names(0x100), "0x100");

	}

	#[test]
	fn huge_block_is_fine() {

		let mut Raw = golden_full();
		Raw.extend(std::iter::repeat_n(0xAB, 1_000_000));
		let R = NotifyIconRequest::parse(&Raw).unwrap();
		assert_eq!(R.trailing_len, 1_000_000);
		assert_eq!(R.data.tip, "Tip text");

	}

	#[test]
	fn random_blocks_with_a_good_header_never_panic() {

		let mut Rng = XorShift(0xDEAD_BEEF_CAFE_F00D);
		for _ in 0..20_000 {
			let N = Rng.below(1100) as usize;
			let mut B = NOTIFY_SIGNATURE.to_le_bytes().to_vec();
			B.extend_from_slice(&(Rng.below(5) as u32).to_le_bytes());
			B.extend(Rng.bytes(N));
			if let Ok(R) = NotifyIconRequest::parse(&B) {
				let D = &R.data;
				let _ = (D.key(), D.callback(), D.icon_handle(), D.tip_text(), D.state_update(), D.balloon(), D.requested_version(), D.sender_layouts());
				let _ = R.encode();
			}
		}

	}
}
