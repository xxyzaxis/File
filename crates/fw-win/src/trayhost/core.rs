use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::clicks::{self, ClickOutcome, ClickRequest};
use super::model::{ApplyNote, IconId, ImageUpdate, Prepared};
use super::shared::{Shared, bump};
use super::traits::{Clock, IconPixels, OwnerSend, Raw, Relay, Relayed};
use crate::tray_wire::click::HostEvent;
use crate::tray_wire::forward::{Method, Outcome, reply_for};
use crate::tray_wire::notify::{BalloonKind, Nim, NotifyIconRequest};
use crate::tray_wire::rect::{IconRectQuery, RectPacking, pack_reply};
use crate::tray_wire::appbar::AbMessage;
use crate::tray_wire::{DW_ICON_RECT, IconKey, TrayRequest, WireError, parse_copydata};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoreConfig {
	pub log_only: bool,
	pub rect_packing: Option<RectPacking>,
	pub answer_first_add_as_explorer: bool,
}

pub struct Core {
	pub shared: Arc<Shared>,
	cfg: CoreConfig,
	relay: Box<dyn Relay>,
	pixels: Box<dyn IconPixels>,
	owners: Arc<dyn OwnerSend>,
	clock: Box<dyn Clock>,
	unknown_lines_left: AtomicU32,
	appbar: std::sync::OnceLock<Box<dyn super::appbar_server::AppBarServer + Send + Sync>>,
	unshown_balloons: parking_lot::Mutex<Vec<(IconId, u64)>>,
}

pub const UNSHOWN_BALLOON_MS: u64 = 5_000;

pub const UNKNOWN_LINES: u32 = 40;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Own {
	answer: bool,
	new_icon: bool,
	balloon: Option<IconId>,
}

impl Core {
	pub fn new(shared: Arc<Shared>, Cfg: CoreConfig, Relay: Box<dyn Relay>, Pixels: Box<dyn IconPixels>, Owners: Arc<dyn OwnerSend>, clock: Box<dyn Clock>) -> Core {
		Core { shared, cfg: Cfg, relay: Relay, pixels: Pixels, owners: Owners, clock, unknown_lines_left: AtomicU32::new(UNKNOWN_LINES), appbar: std::sync::OnceLock::new(), unshown_balloons: Default::default() }
	}

	pub fn set_appbar_server(&self, Server: Box<dyn super::appbar_server::AppBarServer + Send + Sync>) {
		let _ = self.appbar.set(Server);
	}

	pub fn config(&self) -> CoreConfig {
		self.cfg
	}

	pub fn on_copydata(&self, DwData: usize, Bytes: &[u8], raw: Raw) -> isize {

		let C = &self.shared.counters;
		bump(&C.messages);
		let mut EarlyParse = None;
		if DwData == DW_ICON_RECT && self.cfg.rect_packing.is_some() && !self.cfg.log_only {
			let Parsed = parse_copydata(DwData, Bytes);
			if let Ok(TrayRequest::IconRect(Q)) = &Parsed
				&& let Some(V) = self.guarded(|| self.rect_answer(Q)).flatten()
			{
				bump(&C.rect_queries);
				return V;
			}
			EarlyParse = Some(Parsed);
		}
		let Relayed = self.relay.relay(raw, Method::Send);
		let Verdict = match Relayed {
			Relayed::Done(Outcome) => {
				match Outcome {
					Outcome::Delivered(_) | Outcome::Posted => bump(&C.forwarded),
					Outcome::TimedOut => bump(&C.forward_timed_out),
					Outcome::TargetGone => bump(&C.forward_target_gone),
				}
				match Outcome {
					Outcome::Delivered(V) => Some(V != 0),
					_ => None,
				}
			}
			Relayed::NoTarget => {
				bump(&C.no_target);
				None
			}
		};
		let Parsed = EarlyParse.unwrap_or_else(|| parse_copydata(DwData, Bytes));
		let Served = match (&Relayed, &Parsed) {
			(Relayed::NoTarget, Ok(TrayRequest::AppBar(Req))) if !self.cfg.log_only => match self.appbar.get() {
				Some(Server) => self.guarded(|| super::appbar_server::answer(Server.as_ref(), Req)).flatten(),
				None => None,
			},
			_ => None,
		};
		let Own = self.guarded(|| self.own_step(Parsed, Verdict)).flatten();
		if matches!(Relayed, Relayed::NoTarget)
			&& let Some(Id) = Own.and_then(|O| O.balloon)
		{
			let Now = self.clock.now_ms();
			let mut List = self.unshown_balloons.lock();
			List.retain(|(I, _)| *I != Id);
			List.push((Id, Now));
		}
		match Relayed {
			Relayed::Done(Outcome::Delivered(0)) if Own.is_some_and(|O| O.new_icon) && !self.cfg.answer_first_add_as_explorer => 1,
			Relayed::Done(Outcome::Posted) => isize::from(Own.is_some_and(|O| O.answer)),
			Relayed::Done(Outcome) => reply_for(Outcome),
			Relayed::NoTarget => Served.unwrap_or_else(|| isize::from(Own.is_some_and(|O| O.answer))),
		}

	}

	fn guarded<T>(&self, F: impl FnOnce() -> T) -> Option<T> {
		match catch_unwind(AssertUnwindSafe(F)) {
			Ok(V) => Some(V),
			Err(_) => {
				bump(&self.shared.counters.handler_panics);
				log::error!("tray host: the handler panicked; the message was passed on before it ran");
				None
			}
		}
	}

	pub fn on_other(&self, raw: Raw, Method: Method) -> isize {

		bump(&self.shared.counters.other_messages_passed_on);
		match self.relay.relay(raw, Method) {
			Relayed::Done(O) => reply_for(O),
			Relayed::NoTarget => 0,
		}

	}

	pub fn on_taskbar_created(&self) {
		self.relay.invalidate();
	}

	pub fn explorer_tray(&self) -> Option<isize> {
		self.relay.target()
	}

	pub fn set_self(&self, Hwnd: isize) {
		self.relay.set_self(Hwnd);
	}

	pub fn click(&self, Req: &ClickRequest) -> ClickOutcome {

		if self.cfg.log_only {
			return ClickOutcome::UnknownIcon;
		}
		clicks::deliver(&self.shared, &*self.owners, Req)

	}

	pub fn end_unshown_balloons(&self) -> usize {
		self.end_balloons_due(self.clock.now_ms())
	}

	fn end_balloons_due(&self, NowMs: u64) -> usize {

		let mut Due = Vec::new();
		self.unshown_balloons.lock().retain(|(Id, At)| {
			let Over = NowMs.saturating_sub(*At) >= UNSHOWN_BALLOON_MS;
			if Over {
				Due.push(*Id);
			}
			!Over
		});
		for Id in &Due {
			let Req = ClickRequest { id: *Id, event: HostEvent::BalloonTimedOut, cursor: Default::default(), icon_top_left: Default::default(), opts: Default::default() };
			clicks::deliver(&self.shared, &*self.owners, &Req);
		}
		Due.len()

	}

	pub fn sweep(&self) -> usize {

		if self.cfg.log_only {
			return 0;
		}
		clicks::sweep(&self.shared, &*self.owners)

	}

	fn own_step(&self, Parsed: Result<TrayRequest, WireError>, Verdict: Option<bool>) -> Option<Own> {

		let C = &self.shared.counters;
		match Parsed {
			Err(WireError::UnknownKind(_)) => {
				bump(&C.unknown_kind);
				None
			}
			Err(_) => {
				bump(&C.unparsed);
				None
			}
			Ok(TrayRequest::Icon(Req)) => {
				bump(&C.notify);
				if Verdict == Some(false) {
					bump(&C.explorer_refused);
				}
				Some(if self.cfg.log_only { Own { answer: self.count_step(&Req), new_icon: false, balloon: None } } else { self.model_step(&Req, Verdict) })
			}
			Ok(TrayRequest::IconRect(_)) => {
				bump(&C.rect_queries);
				None
			}
			Ok(TrayRequest::AppBar(Req)) => {
				bump(&C.appbar);
				if self.owners.owner_pid(Req.hwnd_handle()) == Some(std::process::id()) {
					bump(&C.appbar_own);
				}
				if Req.message == AbMessage::New && Verdict == Some(false) {
					bump(&C.appbar_new_refused);
				}
				None
			}
			Ok(TrayRequest::ServiceObject(_)) => {
				bump(&C.service);
				None
			}
		}

	}

	fn count_nim(&self, Nim: Nim, Note: Option<ApplyNote>) {

		let C = &self.shared.counters;
		match (Nim, Note) {
			(_, Some(ApplyNote::Added)) | (Nim::Add, None) => bump(&C.adds),
			(_, Some(ApplyNote::ReAdded)) => bump(&C.re_adds),
			(_, Some(ApplyNote::Modified)) | (Nim::Modify, None) => bump(&C.modifies),
			(_, Some(ApplyNote::ModifyUnknown)) => bump(&C.modify_unknown),
			(_, Some(ApplyNote::Adopted)) => bump(&C.adopted),
			(_, Some(ApplyNote::AdoptedVersionGuessed)) => {
				bump(&C.adopted);
				bump(&C.adopted_version_guessed);
			}
			(_, Some(ApplyNote::Deleted)) | (Nim::Delete, None) => bump(&C.deletes),
			(_, Some(ApplyNote::DeleteUnknown)) => bump(&C.delete_unknown),
			(_, Some(ApplyNote::VersionSet)) | (Nim::SetVersion, None) => bump(&C.set_versions),
			(_, Some(ApplyNote::VersionRefused)) => bump(&C.version_refused),
			(_, Some(ApplyNote::Focus)) | (Nim::SetFocus, None) => bump(&C.set_focus),
			(_, Some(ApplyNote::Full)) => bump(&C.icons_full),
		}

	}

	fn count_step(&self, Req: &NotifyIconRequest) -> bool {

		self.count_nim(Req.message, None);
		if Req.data.balloon().is_some_and(|B| !B.is_removal()) {
			bump(&self.shared.counters.balloons);
		}
		self.shared.note_key(Req)

	}

	fn model_step(&self, Req: &NotifyIconRequest, Verdict: Option<bool>) -> Own {

		if Verdict == Some(false) && matches!(Req.message, Nim::Modify | Nim::SetVersion) {
			return Own::default();
		}
		let Prep = self.prepare(Req, Verdict);
		let Out = self.shared.apply(Req, Prep);
		self.count_nim(Req.message, Some(Out.note));
		if matches!(Out.note, ApplyNote::ModifyUnknown | ApplyNote::DeleteUnknown | ApplyNote::VersionRefused) {
			self.say_unknown(Req, Verdict);
		}
		let Balloon = Out.events.iter().find_map(|E| match E {
			super::model::TrayEvent::Balloon(Id) => Some(*Id),
			_ => None,
		});
		if Balloon.is_some() {
			bump(&self.shared.counters.balloons);
		}
		let NewIcon = Req.message == Nim::Add && Out.note == ApplyNote::Added;
		if NewIcon && Verdict == Some(false) {
			bump(&self.shared.counters.first_add_refused);
		}
		Own { answer: Out.answer, new_icon: NewIcon, balloon: Balloon }

	}

	fn say_unknown(&self, Req: &NotifyIconRequest, Verdict: Option<bool>) {

		if self.unknown_lines_left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err() {
			return;
		}
		let D = &Req.data;
		let OwnerExe = self.owners.owner_pid(D.hwnd_handle()).and_then(|Pid| self.owners.owner_exe(Pid));
		let Line = super::adopt::unknown_line(&super::adopt::UnknownFacts {
			message: Req.message,
			owner: super::adopt::owner_kind(OwnerExe.as_deref()),
			guid: super::adopt::guid_kind(match D.key() {
				IconKey::Guid(G) => Some(G),
				_ => None,
			}),
			verdict: Verdict,
			callback: D.callback().is_some(),
			picture: D.icon_handle().is_some_and(|H| H != 0),
		});
		log::info!("tray host: {Line}");

	}

	fn prepare(&self, Req: &NotifyIconRequest, Verdict: Option<bool>) -> Prepared {

		let mut Prep = Prepared { now_ms: self.clock.now_ms(), explorer_accepted: Verdict, ..Prepared::default() };
		if !matches!(Req.message, Nim::Add | Nim::Modify) {
			return Prep;
		}
		let D = &Req.data;
		Prep.image = match D.icon_handle() {
			None => ImageUpdate::Keep,
			Some(0) => ImageUpdate::Clear,
			Some(H) => match self.pixels.read(H) {
				Some(B) => ImageUpdate::Set(Arc::new(B)),
				None => {
					bump(&self.shared.counters.pixel_failures);
					ImageUpdate::Keep
				}
			},
		};
		if let Some(B) = D.balloon()
			&& !B.is_removal()
			&& B.kind == BalloonKind::User
			&& let Some(H) = B.user_icon
		{
			Prep.balloon_icon = self.pixels.read(H).map(Arc::new);
		}
		if Req.message == Nim::Add || (super::adopt::could_become_add(Req) && !self.shared.knows(Req)) {
			let Hwnd = D.hwnd_handle();
			Prep.owner = self.owners.owner_pid(Hwnd).map(|Pid| (Pid, self.owners.owner_exe(Pid).unwrap_or_default()));
		}
		Prep

	}

	fn rect_answer(&self, Q: &IconRectQuery) -> Option<isize> {

		let Packing = self.cfg.rect_packing?;
		let Part = Q.part()?;
		let rect = {
			let St = self.shared.state.lock();
			St.model.find_query(&Q.key()).and_then(|I| St.rects.get(&I.id).copied().or(St.fallback_rect))
		};
		let V = pack_reply(Packing, Part, rect?)?;
		bump(&self.shared.counters.rect_answered);
		Some(V as isize)

	}
}

#[cfg(test)]
mod tests {
	use super::super::fakes::{CallLog, FakeOwners, FakePixels, FakeRelay, ManualClock, new_log};
	use super::super::model::{IconId, test_util::*};
	use super::*;
	use crate::tray_wire::notify::{nif, tests_support::golden_full};
	use crate::tray_wire::{DW_APPBAR, DW_ICON_RECT, DW_NOTIFY_ICON, DW_SERVICE_OBJECT, Rect, WireGuid};

	struct Rig {
		core: Core,
		relay: Arc<FakeRelay>,
		pixels: FakePixels,
		owners: FakeOwners,
		log: CallLog,
	}

	fn rig(Target: Option<isize>, Cfg: CoreConfig) -> Rig {

		let Log = new_log();
		let Relay = Arc::new(FakeRelay::new(Target, Outcome::Delivered(1)).with_log(Log.clone()));
		let Pixels = FakePixels::with_log(Log.clone());
		let Owners = FakeOwners::new();
		let (shared, _rx) = Shared::new();
		let Core = Core::new(Arc::new(shared), Cfg, Box::new(Relay.clone()), Box::new(Pixels.clone()), Arc::new(Owners.clone()), Box::new(ManualClock::default()));
		Rig { core: Core, relay: Relay, pixels: Pixels, owners: Owners, log: Log }

	}

	fn raw() -> Raw {
		Raw { msg: 0x4A, wparam: 0x77, lparam: 0xABCD }
	}

	fn block(R: &NotifyIconRequest) -> Vec<u8> {
		R.encode()
	}

	fn icon_block(M: Nim, Hwnd: u32, Uid: u32, Flags: u32, Hicon: u32) -> Vec<u8> {

		let mut D = data(Hwnd, Uid, Flags);
		D.icon = Hicon;
		block(&req(M, D))

	}

	#[test]
	fn a_balloon_nobody_can_show_times_out_and_one_explorer_shows_does_not() {

		let mut D = data(1, 1, nif::MESSAGE | nif::INFO);
		D.info = "safe to remove".into();
		let B = block(&req(Nim::Add, D));
		for Target in [None, Some(200)] {
			let R = rig(Target, CoreConfig::default());
			R.owners.add_window(1, 50);
			R.core.on_copydata(DW_NOTIFY_ICON, &B, raw());
			assert_eq!(R.core.end_balloons_due(UNSHOWN_BALLOON_MS - 1), 0, "not before its time");
			let Due = usize::from(Target.is_none());
			assert_eq!(R.core.end_balloons_due(UNSHOWN_BALLOON_MS), Due);
			assert_eq!(R.owners.sent().iter().any(|s| s.1 == 0x8005), Target.is_none());
			assert_eq!(R.core.end_balloons_due(2 * UNSHOWN_BALLOON_MS), 0, "told once");
		}

	}

	#[test]
	fn every_message_is_passed_on_untouched_and_explorers_answer_comes_back() {

		let R = rig(Some(200), CoreConfig::default());
		R.relay.set_outcome(Outcome::Delivered(42));
		let B = icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &B, raw()), 42);
		assert_eq!(R.relay.relayed(), vec![(raw(), Method::Send)], "the message as it came: same wParam, same lParam");
		R.relay.set_outcome(Outcome::Delivered(0));
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &B, raw()), 0);
		R.relay.set_outcome(Outcome::TimedOut);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &B, raw()), 0);
		R.relay.set_outcome(Outcome::TargetGone);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &B, raw()), 0);
		let C = R.core.shared.counters.snapshot();
		assert_eq!((C.forwarded, C.forward_timed_out, C.forward_target_gone), (2, 1, 1));

	}

	#[test]
	fn appbar_service_object_and_unknown_kinds_are_passed_on_and_change_no_model() {

		let R = rig(Some(200), CoreConfig::default());
		for (Dw, Bytes) in [(DW_APPBAR, vec![0u8; 64]), (DW_SERVICE_OBJECT, vec![0u8; 20]), (7usize, vec![1u8; 10]), (DW_APPBAR, vec![])] {
			assert_eq!(R.core.on_copydata(Dw, &Bytes, raw()), 1);
		}
		assert_eq!(R.relay.relayed().len(), 4);
		assert_eq!(R.core.shared.generation(), 0);
		let C = R.core.shared.counters.snapshot();
		assert_eq!((C.appbar, C.service, C.unknown_kind, C.unparsed), (1, 1, 1, 1), "the empty appbar block is a parse failure");
		assert_eq!(C.messages, 4);

	}

	fn appbar_block(Message: crate::tray_wire::appbar::AbMessage, Hwnd: u32) -> Vec<u8> {

		use crate::tray_wire::appbar::{AbEdge, AppBarLayout, AppBarRequest};
		let _ = AbEdge::Bottom;
		AppBarRequest {
			layout: AppBarLayout::V3,
			abd_cb_size: 0x28,
			hwnd: Hwnd,
			callback_message: 0x8001,
			edge: 3,
			rect: Rect { left: 0, top: 1362, right: 2560, bottom: 1440 },
			lparam: 0,
			message: Message,
			shared_memory: 0x1234,
			source_pid: 4242,
			trailing_len: 0,
		}
		.encode()

	}

	#[test]
	fn the_docks_own_toolbar_messages_are_passed_on_untouched_and_counted_by_what_became_of_them() {

		use crate::tray_wire::appbar::AbMessage;
		let R = rig(Some(200), CoreConfig::default());
		R.owners.add_window(0x77, std::process::id());
		R.owners.add_window(0x88, std::process::id() + 1);
		R.relay.set_outcome(Outcome::Delivered(1));
		assert_eq!(R.core.on_copydata(DW_APPBAR, &appbar_block(AbMessage::New, 0x77), raw()), 1);
		assert_eq!(R.core.on_copydata(DW_APPBAR, &appbar_block(AbMessage::SetPos, 0x77), raw()), 1);
		assert_eq!(R.core.on_copydata(DW_APPBAR, &appbar_block(AbMessage::New, 0x88), raw()), 1);
		R.relay.set_outcome(Outcome::Delivered(0));
		assert_eq!(R.core.on_copydata(DW_APPBAR, &appbar_block(AbMessage::New, 0x77), raw()), 0);
		assert_eq!(R.core.on_copydata(DW_APPBAR, &appbar_block(AbMessage::QueryPos, 0x77), raw()), 0);
		R.relay.set_outcome(Outcome::TimedOut);
		assert_eq!(R.core.on_copydata(DW_APPBAR, &appbar_block(AbMessage::New, 0x77), raw()), 0);
		let C = R.core.shared.counters.snapshot();
		assert_eq!((C.appbar, C.appbar_own, C.appbar_new_refused, C.explorer_refused), (6, 5, 1, 0), "{C:?}");
		assert_eq!(R.relay.relayed().len(), 6, "every one of them went to Explorer's window");

	}

	#[test]
	fn a_block_that_does_not_parse_is_still_passed_on() {

		let R = rig(Some(200), CoreConfig::default());
		for Bytes in [vec![], vec![1, 2, 3], vec![0u8; 964], golden_full()[..20].to_vec()] {
			assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Bytes, raw()), 1);
		}
		assert_eq!(R.relay.relayed().len(), 4);
		assert_eq!(R.core.shared.counters.snapshot().unparsed, 4);
		assert!(R.core.shared.snapshot().icons.is_empty());

	}

	#[test]
	fn explorer_has_the_message_before_any_pixel_or_owner_work_starts() {

		let R = rig(Some(200), CoreConfig::default());
		R.pixels.set(-256, 16, 16, 9);
		let B = icon_block(Nim::Add, 1, 1, nif::MESSAGE | nif::ICON, 0xFFFF_FF00);
		R.core.on_copydata(DW_NOTIFY_ICON, &B, raw());
		let Log = R.log.lock().clone();
		assert_eq!(Log, vec!["relay".to_string(), "pixels 0xffffffffffffff00".to_string()], "Explorer first, then our own reading");
		let Snap = R.core.shared.snapshot();
		assert_eq!(Snap.icons.len(), 1);
		assert_eq!(Snap.icons[0].image.as_ref().map(|i| (i.width, i.height)), Some((16, 16)));

	}

	#[test]
	fn nothing_of_ours_runs_before_explorer_even_for_a_block_that_does_not_parse() {

		let R = rig(Some(200), CoreConfig::default());
		let Seen = Arc::new(parking_lot::Mutex::new(None));
		let (S2, shared) = (Seen.clone(), R.core.shared.clone());
		R.relay.set_hook(Arc::new(move || {
			let C = shared.counters.snapshot();
			*S2.lock() = Some((C.unparsed, C.notify, C.adds, C.unknown_kind));
		}));
		R.core.on_copydata(DW_NOTIFY_ICON, &[1, 2, 3], raw());
		assert_eq!(*Seen.lock(), Some((0, 0, 0, 0)), "at the moment Explorer got the message nothing had been parsed or counted");
		assert_eq!(R.core.shared.counters.snapshot().unparsed, 1);

	}

	fn version_msg(Version: u32) -> Vec<u8> {

		let mut V = data(1, 1, 0);
		V.timeout_or_version = Version;
		block(&req(Nim::SetVersion, V))

	}

	#[test]
	fn a_refused_re_add_keeps_the_version_explorer_kept() {

		let R = rig(Some(200), CoreConfig::default());
		let Add = icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0);
		R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw());
		R.core.on_copydata(DW_NOTIFY_ICON, &version_msg(4), raw());
		assert_eq!(R.core.shared.snapshot().icons[0].version.raw(), 4);
		R.relay.set_outcome(Outcome::Delivered(0));
		R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw());
		assert_eq!(R.core.shared.snapshot().icons[0].version.raw(), 4, "Explorer kept version 4, so does the model");
		R.relay.set_outcome(Outcome::Delivered(1));
		R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw());
		assert_eq!(R.core.shared.snapshot().icons[0].version.raw(), 0);
		assert_eq!(R.core.shared.counters.snapshot().explorer_refused, 1);

	}

	#[test]
	fn an_add_that_explorer_refused_still_fills_the_model() {

		let R = rig(Some(200), CoreConfig::default());
		R.relay.set_outcome(Outcome::Delivered(0));
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0), raw());
		assert_eq!(R.core.shared.snapshot().icons.len(), 1);

	}

	#[test]
	fn a_modify_or_version_change_that_explorer_refused_is_not_applied_and_reads_no_pixels() {

		let R = rig(Some(200), CoreConfig::default());
		R.pixels.set(0x77, 16, 16, 1);
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0), raw());
		R.relay.set_outcome(Outcome::Delivered(0));
		let mut D = data(1, 1, nif::TIP | nif::ICON);
		D.tip = "changed".into();
		D.icon = 0x77;
		R.core.on_copydata(DW_NOTIFY_ICON, &block(&req(Nim::Modify, D)), raw());
		R.core.on_copydata(DW_NOTIFY_ICON, &version_msg(4), raw());
		let I = &R.core.shared.snapshot().icons[0];
		assert_eq!((I.tip.as_str(), I.version.raw(), I.image.is_some()), ("", 0, false));
		assert!(R.pixels.reads().is_empty(), "no picture is read for a request that is not applied");
		assert_eq!(R.core.shared.counters.snapshot().explorer_refused, 2);

	}

	#[test]
	fn a_delete_is_applied_whatever_explorer_said() {

		let R = rig(Some(200), CoreConfig::default());
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0), raw());
		R.relay.set_outcome(Outcome::Delivered(0));
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Delete, 1, 1, 0, 0), raw());
		assert!(R.core.shared.snapshot().icons.is_empty(), "a ghost is worse than a missed icon");

	}

	#[test]
	fn a_timeout_or_a_vanished_window_is_no_verdict_and_the_request_is_applied() {
		for O in [Outcome::TimedOut, Outcome::TargetGone] {
			let R = rig(Some(200), CoreConfig::default());
			R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0), raw());
			R.relay.set_outcome(O);
			let mut D = data(1, 1, nif::TIP);
			D.tip = "later".into();
			R.core.on_copydata(DW_NOTIFY_ICON, &block(&req(Nim::Modify, D)), raw());
			assert_eq!(R.core.shared.snapshot().icons[0].tip, "later", "{O:?}");
		}
	}

	#[test]
	fn a_message_passed_on_without_waiting_is_answered_by_the_model() {

		let R = rig(Some(200), CoreConfig::default());
		R.relay.set_outcome(Outcome::Posted);
		let Add = icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 1, "a new icon: the add worked at this tray");
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 0, "the same icon again");
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Modify, 1, 1, nif::TIP, 0), raw()), 1);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Modify, 9, 9, nif::TIP, 0), raw()), 0);

	}

	#[test]
	fn a_picture_that_cannot_be_read_is_counted_and_the_icon_is_kept() {

		let R = rig(Some(200), CoreConfig::default());
		let B = icon_block(Nim::Add, 1, 1, nif::MESSAGE | nif::ICON, 0x1234);
		R.core.on_copydata(DW_NOTIFY_ICON, &B, raw());
		assert_eq!(R.core.shared.counters.snapshot().pixel_failures, 1);
		assert_eq!(R.core.shared.snapshot().icons.len(), 1);
		assert!(R.core.shared.snapshot().icons[0].image.is_none());
		let Before = R.pixels.reads().len();
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Modify, 1, 1, nif::ICON, 0), raw());
		assert_eq!(R.pixels.reads().len(), Before);

	}

	#[test]
	fn the_owner_is_looked_up_at_add_only() {

		let R = rig(Some(200), CoreConfig::default());
		R.owners.add_window(1, 50);
		R.owners.set_exe(50, "tool.exe");
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0), raw());
		let I = &R.core.shared.snapshot().icons[0];
		assert_eq!((I.owner_pid, I.owner_exe.as_str()), (50, "tool.exe"));
		R.owners.remove_window(1);
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Modify, 1, 1, nif::TIP, 0), raw());
		assert_eq!(R.core.shared.snapshot().icons[0].owner_pid, 50, "a modify does not ask again");

	}

	fn late_modify(Hwnd: u32, Uid: u32) -> Vec<u8> {

		let mut D = data(Hwnd, Uid, nif::MESSAGE | nif::ICON | nif::TIP);
		D.icon = 0x77;
		D.tip = "late".into();
		block(&req(Nim::Modify, D))

	}

	#[test]
	fn a_first_add_that_explorer_refuses_is_answered_yes_and_a_repeated_one_is_not() {

		let R = rig(Some(200), CoreConfig::default());
		R.relay.set_outcome(Outcome::Delivered(0));
		let Add = icon_block(Nim::Add, 0x10, 1, nif::MESSAGE | nif::TIP, 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 1, "new to us: the add worked at this tray");
		assert!(!R.core.shared.snapshot().icons[0].version_known, "Explorer holds a version we never saw");
		assert_eq!(R.core.shared.counters.snapshot().first_add_refused, 1);
		let Old = rig(Some(200), CoreConfig { answer_first_add_as_explorer: true, ..Default::default() });
		Old.relay.set_outcome(Outcome::Delivered(0));
		assert_eq!(Old.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 0, "the model holds it now: Explorer's answer goes back");
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Modify, 0x10, 1, nif::TIP, 0), raw()), 0);
		R.relay.set_outcome(Outcome::Delivered(1));
		let mut V = data(0x10, 1, 0);
		V.timeout_or_version = 4;
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &block(&req(Nim::SetVersion, V)), raw()), 1);
		let Icon = R.core.shared.snapshot().icons[0].clone();
		assert!(Icon.version_known && Icon.version.raw() == 4);

	}

	#[test]
	fn a_full_modify_for_an_icon_the_host_never_saw_is_adopted_when_explorer_accepted_it() {

		let R = rig(Some(200), CoreConfig::default());
		R.pixels.set(0x77, 16, 16, 1);
		R.owners.add_window(9, 60);
		R.owners.set_exe(60, "late.exe");
		R.core.on_copydata(DW_NOTIFY_ICON, &late_modify(9, 4), raw());
		let Snap = R.core.shared.snapshot();
		assert_eq!(Snap.icons.len(), 1);
		assert_eq!((Snap.icons[0].owner_pid, Snap.icons[0].owner_exe.as_str()), (60, "late.exe"));
		assert!(Snap.icons[0].image.is_some());
		let C = R.core.shared.counters.snapshot();
		assert_eq!((C.adopted, C.adopted_version_guessed, C.modify_unknown, C.modifies), (1, 1, 0, 0));
		assert!(C.summary().contains("adopted 1") && C.summary().contains("adopted_version_guessed 1"));

	}

	#[test]
	fn a_modify_that_explorer_refused_or_could_not_answer_is_not_adopted() {

		for Outcome in [Outcome::Delivered(0), Outcome::TimedOut] {
			let R = rig(Some(200), CoreConfig::default());
			R.pixels.set(0x77, 16, 16, 1);
			R.owners.add_window(9, 60);
			R.relay.set_outcome(Outcome);
			R.core.on_copydata(DW_NOTIFY_ICON, &late_modify(9, 4), raw());
			assert!(R.core.shared.snapshot().icons.is_empty(), "{Outcome:?}");
		}
		let R = rig(Some(200), CoreConfig::default());
		R.pixels.set(0x77, 16, 16, 1);
		R.core.on_copydata(DW_NOTIFY_ICON, &late_modify(9, 4), raw());
		assert!(R.core.shared.snapshot().icons.is_empty());
		assert_eq!(R.core.shared.counters.snapshot().modify_unknown, 1);
		let R = rig(None, CoreConfig::default());
		R.pixels.set(0x77, 16, 16, 1);
		R.owners.add_window(9, 60);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &late_modify(9, 4), raw()), 0);
		assert!(R.core.shared.snapshot().icons.is_empty());

	}

	#[test]
	fn a_version_the_program_set_before_it_was_adopted_is_kept() {

		let R = rig(Some(200), CoreConfig::default());
		R.pixels.set(0x77, 16, 16, 1);
		R.owners.add_window(9, 60);
		let mut V = data(9, 4, 0);
		V.timeout_or_version = 4;
		R.core.on_copydata(DW_NOTIFY_ICON, &block(&req(Nim::SetVersion, V)), raw());
		R.core.on_copydata(DW_NOTIFY_ICON, &late_modify(9, 4), raw());
		assert_eq!(R.core.shared.snapshot().icons[0].version.raw(), 4);
		let C = R.core.shared.counters.snapshot();
		assert_eq!((C.adopted, C.adopted_version_guessed), (1, 0), "the version was seen, so nothing was guessed");

	}

	#[test]
	fn requests_about_unknown_icons_are_described_a_bounded_number_of_times() {

		let R = rig(Some(200), CoreConfig::default());
		assert_eq!(R.core.unknown_lines_left.load(Ordering::Relaxed), UNKNOWN_LINES);
		let Del = |Uid: u32| block(&req(Nim::Delete, data(9, Uid, 0)));
		R.core.on_copydata(DW_NOTIFY_ICON, &Del(1), raw());
		assert_eq!(R.core.unknown_lines_left.load(Ordering::Relaxed), UNKNOWN_LINES - 1, "an unknown delete is described once");
		for Uid in 2..(UNKNOWN_LINES + 30) {
			R.core.on_copydata(DW_NOTIFY_ICON, &Del(Uid), raw());
		}
		assert_eq!(R.core.unknown_lines_left.load(Ordering::Relaxed), 0, "and then no more, however many come");
		assert_eq!(R.core.shared.counters.snapshot().delete_unknown as u32, UNKNOWN_LINES + 29, "the counter still counts every one");
		let R = rig(Some(200), CoreConfig::default());
		R.owners.add_window(9, 60);
		R.core.on_copydata(DW_NOTIFY_ICON, &block(&req(Nim::Add, data(9, 1, nif::MESSAGE))), raw());
		R.core.on_copydata(DW_NOTIFY_ICON, &block(&req(Nim::Delete, data(9, 1, 0))), raw());
		assert_eq!(R.core.unknown_lines_left.load(Ordering::Relaxed), UNKNOWN_LINES);

	}

	#[test]
	fn with_no_tray_window_of_explorers_a_tray_answers_by_the_table() {

		let R = rig(None, CoreConfig::default());
		let Add = icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 1, "a new icon");
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 0, "the same icon again");
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Modify, 1, 1, nif::TIP, 0), raw()), 1);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Modify, 9, 9, nif::TIP, 0), raw()), 0);
		let mut V = data(1, 1, 0);
		V.timeout_or_version = 4;
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &block(&req(Nim::SetVersion, V.clone())), raw()), 1);
		V.timeout_or_version = 2;
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &block(&req(Nim::SetVersion, V)), raw()), 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::SetFocus, 1, 1, 0, 0), raw()), 1);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Delete, 9, 9, 0, 0), raw()), 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Delete, 1, 1, 0, 0), raw()), 1);
		assert_eq!(R.core.on_copydata(DW_APPBAR, &[0; 64], raw()), 0);
		assert_eq!(R.core.on_copydata(DW_SERVICE_OBJECT, &[0; 20], raw()), 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &[1, 2, 3], raw()), 0);
		assert_eq!(R.core.on_other(raw(), Method::Send), 0);
		assert!(R.core.shared.counters.snapshot().no_target > 0);

	}

	#[test]
	fn explorer_that_comes_back_is_forwarded_to_again() {

		let R = rig(None, CoreConfig::default());
		let Add = icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 1);
		R.relay.set_target(Some(300));
		R.relay.set_outcome(Outcome::Delivered(5));
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Modify, 1, 1, nif::TIP, 0), raw()), 5);

	}

	#[test]
	fn taskbar_created_makes_the_relay_look_again_and_keeps_the_model() {

		let R = rig(Some(200), CoreConfig::default());
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0), raw());
		R.core.on_taskbar_created();
		assert_eq!(R.relay.invalidations(), 1);
		assert_eq!(R.core.shared.snapshot().icons.len(), 1);
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0), raw());
		assert_eq!(R.core.shared.snapshot().icons.len(), 1);
		assert_eq!(R.core.shared.counters.snapshot().re_adds, 1);

	}

	#[test]
	fn a_panic_in_the_own_handling_does_not_keep_the_message_from_explorer() {

		struct Boom;
		impl IconPixels for Boom {
			fn read(&self, _: isize) -> Option<super::super::model::IconBitmap> {
				panic!("a bug in the reader");
			}
		}
		let Log = new_log();
		let Relay = Arc::new(FakeRelay::new(Some(200), Outcome::Delivered(7)).with_log(Log.clone()));
		let (shared, _rx) = Shared::new();
		let Core = Core::new(Arc::new(shared), CoreConfig::default(), Box::new(Relay.clone()), Box::new(Boom), Arc::new(FakeOwners::new()), Box::new(ManualClock::default()));
		let B = icon_block(Nim::Add, 1, 1, nif::MESSAGE | nif::ICON, 0x55);
		assert_eq!(Core.on_copydata(DW_NOTIFY_ICON, &B, raw()), 7);
		assert_eq!(Relay.relayed().len(), 1);
		assert_eq!(Core.shared.counters.snapshot().handler_panics, 1);
		assert_eq!(Core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 2, 1, nif::MESSAGE, 0), raw()), 7);

	}

	#[test]
	fn another_message_arriving_while_one_waits_for_explorer_is_handled_not_deadlocked() {

		let R = rig(Some(200), CoreConfig::default());
		let Core = Arc::new(R.core);
		let Inner = Core.clone();
		let NestedAnswer = Arc::new(parking_lot::Mutex::new(None));
		let Na = NestedAnswer.clone();
		R.relay.set_hook(Arc::new(move || {
			if Na.lock().is_none() {
				*Na.lock() = Some(0);
				let V = Inner.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 2, 2, nif::MESSAGE, 0), raw());
				*Na.lock() = Some(V);
			}
		}));
		let V = Core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0), raw());
		assert_eq!(V, 1);
		assert_eq!(*NestedAnswer.lock(), Some(1));
		assert_eq!(Core.shared.snapshot().icons.len(), 2);
		assert_eq!(R.relay.relayed().len(), 2);

	}

	#[test]
	fn the_256_icon_bound_holds_and_the_message_still_goes_to_explorer() {

		let R = rig(Some(200), CoreConfig::default());
		for I in 0..300u32 {
			R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 1000 + I, 1, nif::MESSAGE, 0), raw());
		}
		assert_eq!(R.core.shared.snapshot().icons.len(), 256);
		assert_eq!(R.relay.relayed().len(), 300);
		assert_eq!(R.core.shared.counters.snapshot().icons_full, 44);

	}

	fn rect_query(Hwnd: u32, Uid: u32, Message: i32) -> Vec<u8> {

		let Q = IconRectQuery { magic: 0x3475_3423, message: Message, cb_size: 40, hwnd: Hwnd, uid: Uid, guid: WireGuid::default(), trailing_len: 0 };
		Q.encode()

	}

	fn with_icon_at(Cfg: CoreConfig) -> Rig {

		let R = rig(Some(200), Cfg);
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 0x10, 3, nif::MESSAGE, 0), raw());
		let Id = R.core.shared.snapshot().icons[0].id;
		R.core.shared.set_icon_rects(&[(Id, Rect { left: 2319, top: 1392, right: 2335, bottom: 1424 })]);
		R

	}

	#[test]
	fn a_rectangle_query_is_answered_from_the_interfaces_rectangle_once_the_packing_is_known() {

		let R = with_icon_at(CoreConfig { rect_packing: Some(RectPacking::Corners), ..Default::default() });
		let Before = R.relay.relayed().len();
		let First = R.core.on_copydata(DW_ICON_RECT, &rect_query(0x10, 3, 1), raw());
		let Second = R.core.on_copydata(DW_ICON_RECT, &rect_query(0x10, 3, 2), raw());
		assert_eq!(R.relay.relayed().len(), Before, "answered here, not passed on");
		let Rc = crate::tray_wire::rect::unpack_replies(RectPacking::Corners, First as u32, Second as u32);
		assert_eq!(Rc, Rect { left: 2319, top: 1392, right: 2335, bottom: 1424 });
		assert_eq!(R.core.shared.counters.snapshot().rect_answered, 2);

	}

	#[test]
	fn without_a_known_packing_or_a_known_place_the_query_goes_to_explorer() {

		let R = with_icon_at(CoreConfig::default());
		let Before = R.relay.relayed().len();
		R.core.on_copydata(DW_ICON_RECT, &rect_query(0x10, 3, 1), raw());
		assert_eq!(R.relay.relayed().len(), Before + 1, "packing unknown: Explorer answers");
		let R = with_icon_at(CoreConfig { rect_packing: Some(RectPacking::Axes), ..Default::default() });
		let Before = R.relay.relayed().len();
		R.core.on_copydata(DW_ICON_RECT, &rect_query(0x99, 3, 1), raw());
		R.core.on_copydata(DW_ICON_RECT, &rect_query(0x10, 3, 7), raw());
		assert_eq!(R.relay.relayed().len(), Before + 2, "an unknown icon and an unknown part are Explorer's");
		let (shared, _rx) = Shared::new();
		let R2 = Core::new(Arc::new(shared), CoreConfig { rect_packing: Some(RectPacking::Axes), ..Default::default() }, Box::new(FakeRelay::new(None, Outcome::Posted)), Box::new(FakePixels::new()), Arc::new(FakeOwners::new()), Box::new(ManualClock::default()));
		assert_eq!(R2.on_copydata(DW_ICON_RECT, &rect_query(0x10, 3, 1), raw()), 0, "no icon, nobody else: 0");

	}

	#[test]
	fn a_new_icon_not_drawn_yet_is_answered_with_the_fallback_place() {

		let R = rig(None, CoreConfig { rect_packing: Some(RectPacking::OriginSize), ..Default::default() });
		R.core.shared.set_fallback_rect(Some(Rect { left: 1626, top: 1041, right: 1649, bottom: 1064 }));
		R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Add, 0x10, 3, nif::MESSAGE, 0), raw());
		let Second = R.core.on_copydata(DW_ICON_RECT, &rect_query(0x10, 3, 2), raw());
		let First = R.core.on_copydata(DW_ICON_RECT, &rect_query(0x10, 3, 1), raw());
		let Rc = crate::tray_wire::rect::unpack_replies(RectPacking::OriginSize, First as u32, Second as u32);
		assert_eq!(Rc, Rect { left: 1626, top: 1041, right: 1649, bottom: 1064 });
		assert_eq!(R.core.on_copydata(DW_ICON_RECT, &rect_query(0x99, 3, 1), raw()), 0, "an icon the tray does not hold gets no place");

	}

	#[test]
	fn a_rectangle_beyond_sixteen_bits_is_left_to_explorer() {

		let R = with_icon_at(CoreConfig { rect_packing: Some(RectPacking::Axes), ..Default::default() });
		let Id = R.core.shared.snapshot().icons[0].id;
		R.core.shared.set_icon_rects(&[(Id, Rect { left: 40_000, top: 0, right: 40_016, bottom: 32 })]);
		let Before = R.relay.relayed().len();
		R.core.on_copydata(DW_ICON_RECT, &rect_query(0x10, 3, 1), raw());
		assert_eq!(R.relay.relayed().len(), Before + 1);

	}

	#[test]
	fn log_only_reads_no_pixels_keeps_no_text_and_still_forwards() {

		let R = rig(Some(200), CoreConfig { log_only: true, rect_packing: Some(RectPacking::Axes), ..Default::default() });
		R.pixels.set(0x77, 16, 16, 1);
		let mut D = data(1, 1, nif::MESSAGE | nif::ICON | nif::TIP | nif::INFO);
		D.icon = 0x77;
		D.tip = "a secret tooltip".into();
		D.info = "a secret balloon".into();
		D.info_title = "t".into();
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &block(&req(Nim::Add, D)), raw()), 1);
		assert!(R.pixels.reads().is_empty(), "no HICON is read");
		assert!(R.core.shared.snapshot().icons.is_empty(), "the model stays empty");
		assert_eq!(R.core.shared.icon_count(true), 1, "but the icons are counted");
		assert_eq!(R.relay.relayed().len(), 1);
		let C = R.core.shared.counters.snapshot();
		assert_eq!((C.adds, C.balloons), (1, 1));
		assert!(!format!("{C:?}").contains("secret"));
		assert!(!C.summary().contains("secret"));
		R.core.on_copydata(DW_ICON_RECT, &rect_query(1, 1, 1), raw());
		assert_eq!(R.relay.relayed().len(), 2);
		assert_eq!(R.core.click(&ClickRequest { id: IconId(1), event: crate::tray_wire::click::HostEvent::LeftClick, cursor: Default::default(), icon_top_left: Default::default(), opts: Default::default() }), ClickOutcome::UnknownIcon);
		assert_eq!(R.core.sweep(), 0);

	}

	#[test]
	fn log_only_with_no_tray_window_answers_by_the_keys_seen() {

		let R = rig(None, CoreConfig { log_only: true, rect_packing: None, ..Default::default() });
		let Add = icon_block(Nim::Add, 1, 1, nif::MESSAGE, 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 1);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &Add, raw()), 0);
		assert_eq!(R.core.on_copydata(DW_NOTIFY_ICON, &icon_block(Nim::Delete, 1, 1, 0, 0), raw()), 1);
		assert_eq!(R.core.shared.icon_count(true), 0);

	}

	#[test]
	fn random_blocks_are_always_passed_on_exactly_once() {

		let mut Rng = crate::tray_wire::XorShift(0xC0FF_EE00_1234_5678);
		let Valid = golden_full();
		let R = rig(Some(200), CoreConfig::default());
		let mut Sent = 0usize;
		for Round in 0..6000u32 {
			let Dw = [DW_NOTIFY_ICON, DW_NOTIFY_ICON, DW_APPBAR, DW_SERVICE_OBJECT, 9][Rng.below(5) as usize];
			let Bytes = match Round % 3 {
				0 => {
					let n = Rng.below(1200) as usize;
					Rng.bytes(n)
				}
				1 => {
					let mut V = Valid.clone();
					for _ in 0..1 + Rng.below(6) {
						let I = Rng.below(V.len() as u64) as usize;
						V[I] = Rng.next() as u8;
					}
					V
				}
				_ => {
					let n = Rng.below(Valid.len() as u64 + 1) as usize;
					Valid[..n].to_vec()
				}
			};
			R.core.on_copydata(Dw, &Bytes, raw());
			Sent += 1;
			assert_eq!(R.relay.relayed().len(), Sent, "round {Round}: one pass-on per message");
		}
		assert!(R.core.shared.snapshot().icons.len() <= 256);
		assert_eq!(R.core.shared.counters.snapshot().handler_panics, 0);

	}
}
