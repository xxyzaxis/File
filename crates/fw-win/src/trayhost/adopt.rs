use super::model::{ImageUpdate, Prepared};
use crate::tray_wire::notify::{Nim, NotifyIconRequest};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
	NotAModify,
	ExplorerDidNotAccept,
	NoCallback,
	NoPicture,
	NoOwner,
	AskedToBeHidden,
}

pub fn modify_as_add(Req: &NotifyIconRequest, Prep: &Prepared) -> Result<(), Why> {

	if Req.message != Nim::Modify {
		return Err(Why::NotAModify);
	}
	if Prep.explorer_accepted != Some(true) {
		return Err(Why::ExplorerDidNotAccept);
	}
	if Req.data.callback().is_none() {
		return Err(Why::NoCallback);
	}
	if !matches!(Prep.image, ImageUpdate::Set(_)) {
		return Err(Why::NoPicture);
	}
	if !Prep.owner.as_ref().is_some_and(|(Pid, _)| *Pid != 0) {
		return Err(Why::NoOwner);
	}
	if Req.data.state_update().is_some_and(|S| S.hidden() == Some(true)) {
		return Err(Why::AskedToBeHidden);
	}
	Ok(())

}

pub fn could_become_add(Req: &NotifyIconRequest) -> bool {
	Req.message == Nim::Modify && Req.data.callback().is_some() && Req.data.icon_handle().is_some_and(|H| H != 0)
}

pub fn wants_owner(Req: &NotifyIconRequest, Known: bool) -> bool {
	could_become_add(Req) && !Known
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerKind {
	Explorer,
	OtherProgram,
	Unknown,
}

pub fn owner_kind(ProgramFile: Option<&str>) -> OwnerKind {
	match ProgramFile.map(str::trim) {
		Some(N) if N.eq_ignore_ascii_case("explorer.exe") => OwnerKind::Explorer,
		Some(N) if !N.is_empty() => OwnerKind::OtherProgram,
		_ => OwnerKind::Unknown,
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuidKind {
	None,
	Volume,
	Network,
	Power,
	Other,
}

pub fn guid_kind(Guid: Option<crate::tray_wire::WireGuid>) -> GuidKind {

	use super::own_icons::{SystemIcon, system_icon_of};
	match Guid {
		None => GuidKind::None,
		Some(G) => match system_icon_of(&G) {
			Some(SystemIcon::Volume) => GuidKind::Volume,
			Some(SystemIcon::Network) => GuidKind::Network,
			Some(SystemIcon::Power) => GuidKind::Power,
			None => GuidKind::Other,
		},
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownFacts {
	pub message: Nim,
	pub owner: OwnerKind,
	pub guid: GuidKind,
	pub verdict: Option<bool>,
	pub callback: bool,
	pub picture: bool,
}

pub fn unknown_line(F: &UnknownFacts) -> String {

	let What = match F.message {
		Nim::Modify => "modify",
		Nim::Delete => "delete",
		Nim::SetVersion => "set-version",
		_ => "request",
	};
	let Owner = match F.owner {
		OwnerKind::Explorer => "Explorer",
		OwnerKind::OtherProgram => "another program",
		OwnerKind::Unknown => "unknown",
	};
	let Guid = match F.guid {
		GuidKind::None => "none",
		GuidKind::Volume => "the volume indicator's",
		GuidKind::Network => "the network indicator's",
		GuidKind::Power => "the power indicator's",
		GuidKind::Other => "another",
	};
	let Explorer = match F.verdict {
		Some(true) => "accepted",
		Some(false) => "refused",
		None => "no answer",
	};
	let Yn = |B| if B { "yes" } else { "no" };
	format!(
		"{What} for an icon the host never saw added: owner {Owner}, GUID {Guid}, Explorer {Explorer}, callback {}, picture {}",
		Yn(F.callback),
		Yn(F.picture)
	)

}

#[cfg(test)]
mod tests {
	use super::super::model::{IconBitmap, test_util::*};
	use super::*;
	use crate::tray_wire::notify::nif;
	use std::sync::Arc;

	fn full_modify() -> NotifyIconRequest {

		let mut D = data(7, 1, nif::MESSAGE | nif::ICON | nif::TIP);
		D.tip = "x".into();
		D.icon = 0x77;
		req(Nim::Modify, D)

	}

	fn ready() -> Prepared {
		Prepared {
			image: ImageUpdate::Set(Arc::new(IconBitmap::new(16, 16, vec![1; 16 * 16 * 4]).unwrap())),
			owner: Some((50, "a.exe".into())),
			explorer_accepted: Some(true),
			..Prepared::default()
		}
	}

	#[test]
	fn a_modify_that_carries_what_an_add_carries_and_that_explorer_accepted_is_an_add() {
		assert_eq!(modify_as_add(&full_modify(), &ready()), Ok(()));
	}

	#[test]
	fn every_missing_piece_keeps_it_a_modify() {

		let IsOk = ready();
		let NoVerdict = Prepared { explorer_accepted: None, ..IsOk.clone() };
		assert_eq!(modify_as_add(&full_modify(), &NoVerdict), Err(Why::ExplorerDidNotAccept), "no answer is no proof the icon exists");
		let Refused = Prepared { explorer_accepted: Some(false), ..IsOk.clone() };
		assert_eq!(modify_as_add(&full_modify(), &Refused), Err(Why::ExplorerDidNotAccept), "an icon Explorer does not have is not one to invent");
		let NoPic = Prepared { image: ImageUpdate::Keep, ..IsOk.clone() };
		assert_eq!(modify_as_add(&full_modify(), &NoPic), Err(Why::NoPicture));
		let Cleared = Prepared { image: ImageUpdate::Clear, ..IsOk.clone() };
		assert_eq!(modify_as_add(&full_modify(), &Cleared), Err(Why::NoPicture));
		let NoOwner = Prepared { owner: None, ..IsOk.clone() };
		assert_eq!(modify_as_add(&full_modify(), &NoOwner), Err(Why::NoOwner));
		let Pid0 = Prepared { owner: Some((0, String::new())), ..IsOk.clone() };
		assert_eq!(modify_as_add(&full_modify(), &Pid0), Err(Why::NoOwner));
		let TipOnly = req(Nim::Modify, data(7, 1, nif::ICON | nif::TIP));
		assert_eq!(modify_as_add(&TipOnly, &IsOk), Err(Why::NoCallback), "no callback message: nothing could be clicked");
		let Add = req(Nim::Add, data(7, 1, nif::MESSAGE | nif::ICON));
		assert_eq!(modify_as_add(&Add, &IsOk), Err(Why::NotAModify));

	}

	#[test]
	fn an_icon_that_asks_to_be_hidden_is_left_out() {

		let mut D = data(7, 1, nif::MESSAGE | nif::ICON | nif::STATE);
		D.state = 1;
		D.state_mask = 1;
		assert_eq!(modify_as_add(&req(Nim::Modify, D), &ready()), Err(Why::AskedToBeHidden));
		let mut D = data(7, 1, nif::MESSAGE | nif::ICON | nif::STATE);
		D.state = 0;
		D.state_mask = 1;
		assert_eq!(modify_as_add(&req(Nim::Modify, D), &ready()), Ok(()));

	}

	#[test]
	fn the_cheap_test_reads_only_the_request() {

		assert!(could_become_add(&full_modify()));
		assert!(!could_become_add(&req(Nim::Modify, data(7, 1, nif::ICON | nif::TIP))));
		assert!(!could_become_add(&req(Nim::Add, data(7, 1, nif::MESSAGE | nif::ICON))));

	}

	#[test]
	fn the_line_for_an_unknown_icon_says_kinds_and_never_a_name() {

		use super::super::own_icons::{SystemIcon, system_guid};
		let F = UnknownFacts { message: Nim::Delete, owner: owner_kind(Some("Explorer.EXE")), guid: GuidKind::Other, verdict: Some(true), callback: false, picture: false };
		assert_eq!(unknown_line(&F), "delete for an icon the host never saw added: owner Explorer, GUID another, Explorer accepted, callback no, picture no");
		assert_eq!(owner_kind(Some("vpn.exe")), OwnerKind::OtherProgram);
		assert_eq!(owner_kind(Some("  ")), OwnerKind::Unknown);
		assert_eq!(owner_kind(None), OwnerKind::Unknown);
		let Line = unknown_line(&UnknownFacts { owner: owner_kind(Some("secretprogram.exe")), guid: guid_kind(Some(system_guid(SystemIcon::Volume))), ..F });
		assert!(!Line.to_lowercase().contains("secretprogram") && !Line.contains("7820"), "{Line}");
		assert!(Line.contains("the volume indicator's"));
		let G = crate::tray_wire::WireGuid::from_parts(0xBA82_E2DC, 1, 2, [3; 8]);
		assert_eq!(guid_kind(Some(G)), GuidKind::Other);
		assert_eq!(guid_kind(None), GuidKind::None);

	}

	#[test]
	fn the_owner_is_looked_up_only_for_a_modify_that_could_become_an_add() {

		assert!(wants_owner(&full_modify(), false));
		assert!(!wants_owner(&full_modify(), true), "a known icon: a stream of updates costs no lookups");
		assert!(!wants_owner(&req(Nim::Modify, data(7, 1, nif::ICON | nif::TIP)), false), "no callback");
		assert!(!wants_owner(&req(Nim::Modify, data(7, 1, nif::MESSAGE | nif::TIP)), false), "no picture handle");
		let mut Cleared = data(7, 1, nif::MESSAGE | nif::ICON);
		Cleared.icon = 0;
		assert!(!wants_owner(&req(Nim::Modify, Cleared), false), "a null handle clears; there is no picture");
		let mut WithIcon = data(7, 1, nif::MESSAGE | nif::ICON);
		WithIcon.icon = 0x55;
		assert!(wants_owner(&req(Nim::Modify, WithIcon.clone()), false));
		assert!(!wants_owner(&req(Nim::Add, WithIcon), false), "an add always asks (that is the old rule, not this one)");

	}
}
