use super::bytes::{array16_at, set_u32, u32_at};
use super::{WireError, WireGuid};

pub const LEN: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAction {
	LoadInProc,
	Disable,
	Enable,
	Unknown(u32),
}

impl ServiceAction {
	pub fn from_u32(V: u32) -> ServiceAction {
		match V {
			1 => ServiceAction::LoadInProc,
			2 => ServiceAction::Disable,
			3 => ServiceAction::Enable,
			Other => ServiceAction::Unknown(Other),
		}
	}

	pub fn as_u32(self) -> u32 {
		match self {
			ServiceAction::LoadInProc => 1,
			ServiceAction::Disable => 2,
			ServiceAction::Enable => 3,
			ServiceAction::Unknown(V) => V,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceObjectRequest {
	pub clsid: WireGuid,
	pub action: ServiceAction,
	pub trailing_len: usize,
}

impl ServiceObjectRequest {
	pub fn parse(B: &[u8]) -> Result<ServiceObjectRequest, WireError> {

		let Truncated = || WireError::Truncated { what: "service object request", need: LEN, have: B.len() };
		let Clsid = WireGuid(array16_at(B, 0).ok_or_else(Truncated)?);
		let Flag = u32_at(B, 16).ok_or_else(Truncated)?;
		Ok(ServiceObjectRequest { clsid: Clsid, action: ServiceAction::from_u32(Flag), trailing_len: B.len() - LEN })

	}

	pub fn encode(&self) -> Vec<u8> {

		let mut B = vec![0u8; LEN];
		B[0..16].copy_from_slice(&self.clsid.0);
		set_u32(&mut B, 16, self.action.as_u32());
		B

	}
}

#[cfg(test)]
pub(crate) mod tests_support {
	pub fn golden() -> Vec<u8> {

		let mut B = vec![0u8; 20];
		B[0..16].copy_from_slice(&[0xA3, 0xC8, 0xCE, 0x35, 0xE6, 0x2B, 0xD2, 0x11, 0x87, 0x73, 0x92, 0xE2, 0x20, 0x52, 0x41, 0x53]);
		B[16..20].copy_from_slice(&3u32.to_le_bytes());
		B

	}
}

#[cfg(test)]
mod tests {
	use super::tests_support::*;
	use super::*;

	#[test]
	fn golden_parses() {

		let R = ServiceObjectRequest::parse(&golden()).unwrap();
		assert_eq!(R.clsid.to_string(), "{35CEC8A3-2BE6-11D2-8773-92E220524153}");
		assert_eq!(R.action, ServiceAction::Enable);
		assert_eq!(R.trailing_len, 0);
		assert_eq!(R.encode(), golden());

	}

	#[test]
	fn actions() {
		for (V, A) in [(1, ServiceAction::LoadInProc), (2, ServiceAction::Disable), (3, ServiceAction::Enable), (0, ServiceAction::Unknown(0)), (9, ServiceAction::Unknown(9))] {
			let mut B = golden();
			B[16..20].copy_from_slice(&(V as u32).to_le_bytes());
			let R = ServiceObjectRequest::parse(&B).unwrap();
			assert_eq!(R.action, A);
			assert_eq!(R.encode(), B);
		}
	}

	#[test]
	fn every_truncation_is_an_error() {

		let G = golden();
		for N in 0..LEN {
			assert!(matches!(ServiceObjectRequest::parse(&G[..N]), Err(WireError::Truncated { need: 20, .. })), "len {N}");
		}
		let mut Longer = G.clone();
		Longer.extend_from_slice(&[1; 11]);
		assert_eq!(ServiceObjectRequest::parse(&Longer).unwrap().trailing_len, 11);

	}
}
