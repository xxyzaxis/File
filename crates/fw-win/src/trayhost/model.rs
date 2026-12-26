use std::sync::Arc;

use crate::tray_wire::notify::{BalloonKind, Nim, NotifyIconRequest, nis};
use crate::tray_wire::{IconKey, IconVersion, WireGuid};

pub const MAX_ICONS: usize = 256;
pub const MAX_ICON_PX: u32 = 64;
pub const MAX_TIP_CHARS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IconId(pub u64);

#[derive(Clone, PartialEq, Eq)]
pub struct IconBitmap {
	pub width: u32,
	pub height: u32,
	pub bgra: Vec<u8>,
}

impl IconBitmap {
	pub fn new(Width: u32, Height: u32, Bgra: Vec<u8>) -> Option<IconBitmap> {

		let IsOk = (1..=MAX_ICON_PX).contains(&Width) && (1..=MAX_ICON_PX).contains(&Height) && Bgra.len() == (Width * Height * 4) as usize;
		IsOk.then_some(IconBitmap { width: Width, height: Height, bgra: Bgra })

	}
}

impl std::fmt::Debug for IconBitmap {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(F, "IconBitmap({}x{})", self.width, self.height)
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes(pub u8);

impl Changes {
	pub const IMAGE: u8 = 1;
	pub const TIP: u8 = 2;
	pub const STATE: u8 = 4;
	pub const VERSION: u8 = 8;
	pub const CALLBACK: u8 = 16;
	pub const OWNER: u8 = 32;
	pub fn has(self, Bit: u8) -> bool {
		self.0 & Bit != 0
	}
	pub fn is_empty(self) -> bool {
		self.0 == 0
	}
	fn set(&mut self, Bit: u8) {
		self.0 |= Bit;
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Balloon {
	pub seq: u64,
	pub title: String,
	pub text: String,
	pub kind: BalloonKind,
	pub info_flags: u32,
	pub no_sound: bool,
	pub large_icon: bool,
	pub respect_quiet_time: bool,
	pub realtime: bool,
	pub user_icon: Option<Arc<IconBitmap>>,
	pub at_ms: u64,
}

#[derive(Clone, Debug)]
pub struct TrayIcon {
	pub id: IconId,
	pub key: IconKey,
	pub hwnd: u32,
	pub uid: u32,
	pub callback: Option<u32>,
	pub version: IconVersion,
	pub version_known: bool,
	pub tip: String,
	pub state: u32,
	pub image: Option<Arc<IconBitmap>>,
	pub owner_pid: u32,
	pub owner_exe: String,
	pub added_seq: u64,
	pub generation: u64,
	pub image_generation: u64,
	pub balloon: Option<Balloon>,
}

impl TrayIcon {
	pub fn hidden(&self) -> bool {
		self.state & nis::HIDDEN != 0
	}

	pub fn shared_icon(&self) -> bool {
		self.state & nis::SHAREDICON != 0
	}

	pub fn hwnd_handle(&self) -> isize {
		crate::tray_wire::sign_extend_handle(self.hwnd)
	}
}

#[derive(Clone, Debug, Default)]
pub enum ImageUpdate {
	#[default]
	Keep,
	Clear,
	Set(Arc<IconBitmap>),
}

#[derive(Clone, Debug, Default)]
pub struct Prepared {
	pub image: ImageUpdate,
	pub balloon_icon: Option<Arc<IconBitmap>>,
	pub owner: Option<(u32, String)>,
	pub now_ms: u64,
	pub explorer_accepted: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
	Added(IconId),
	Changed(IconId, Changes),
	Removed(IconId),
	Balloon(IconId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyNote {
	Added,
	ReAdded,
	Modified,
	ModifyUnknown,
	Adopted,
	AdoptedVersionGuessed,
	Deleted,
	DeleteUnknown,
	VersionSet,
	VersionRefused,
	Focus,
	Full,
}

#[derive(Clone, Debug)]
pub struct ApplyOutcome {
	pub answer: bool,
	pub events: Vec<TrayEvent>,
	pub note: ApplyNote,
	pub removed: Option<IconId>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
	pub generation: u64,
	pub icons: Vec<TrayIcon>,
}

#[derive(Default)]
pub struct TrayModel {
	icons: Vec<TrayIcon>,
	next_id: u64,
	generation: u64,
	seq: u64,
	balloon_seq: u64,
	pending_versions: std::collections::HashMap<IconKey, IconVersion>,
}

fn clamp_chars(S: &str, Max: usize) -> String {
	match S.char_indices().nth(Max) {
		Some((At, _)) => S[..At].to_string(),
		None => S.to_string(),
	}
}

impl TrayModel {
	pub fn new() -> TrayModel {
		TrayModel::default()
	}

	pub fn generation(&self) -> u64 {
		self.generation
	}

	pub fn len(&self) -> usize {
		self.icons.len()
	}

	pub fn is_empty(&self) -> bool {
		self.icons.is_empty()
	}

	pub fn icons(&self) -> &[TrayIcon] {
		&self.icons
	}

	pub fn get(&self, Id: IconId) -> Option<&TrayIcon> {
		self.icons.iter().find(|I| I.id == Id)
	}

	pub fn find(&self, Key: &IconKey) -> Option<&TrayIcon> {
		self.icons.iter().find(|I| I.key == *Key)
	}

	pub fn find_wnd(&self, Hwnd: u32, Uid: u32) -> Option<&TrayIcon> {
		self.icons.iter().find(|I| I.hwnd == Hwnd && I.uid == Uid)
	}

	pub fn find_query(&self, Key: &IconKey) -> Option<&TrayIcon> {
		match Key {
			IconKey::Guid(G) => self.icons.iter().find(|I| matches!(I.key, IconKey::Guid(k) if k == *G)),
			IconKey::Wnd { hwnd: Hwnd, uid: Uid } => self.find_wnd(*Hwnd, *Uid),
		}
	}

	pub fn snapshot(&self) -> Snapshot {
		Snapshot { generation: self.generation, icons: self.icons.clone() }
	}

	fn bump(&mut self) -> u64 {

		self.generation += 1;
		self.generation

	}

	pub fn remove(&mut self, Id: IconId) -> bool {

		let Some(At) = self.icons.iter().position(|I| I.id == Id) else { return false };
		self.icons.remove(At);
		self.bump();
		true

	}

	pub fn apply(&mut self, Req: &NotifyIconRequest, Prep: Prepared) -> ApplyOutcome {

		let D = &Req.data;
		let Key = D.key();
		let Pos = self.icons.iter().position(|I| I.key == Key);
		let Outcome = |Answer, Note, Events: Vec<TrayEvent>, Removed| ApplyOutcome { answer: Answer, events: Events, note: Note, removed: Removed };
		let Adopting = Req.message == Nim::Modify && Pos.is_none() && super::adopt::modify_as_add(Req, &Prep).is_ok();
		let Message = if Adopting { Nim::Add } else { Req.message };
		match Message {
			Nim::Add => {
				let ExplorerAccepted = Prep.explorer_accepted;
				let (At, Fresh) = match Pos {
					Some(At) => (At, false),
					None => {
						if self.icons.len() >= MAX_ICONS {
							return Outcome(false, ApplyNote::Full, vec![], None);
						}
						self.seq += 1;
						self.next_id += 1;
						self.icons.push(TrayIcon {
							id: IconId(self.next_id),
							key: Key,
							hwnd: D.hwnd,
							uid: D.uid,
							callback: None,
							version: IconVersion::V0,
							version_known: true,
							tip: String::new(),
							state: 0,
							image: None,
							owner_pid: 0,
							owner_exe: String::new(),
							added_seq: self.seq,
							generation: 0,
							image_generation: 0,
							balloon: None,
						});
						(self.icons.len() - 1, true)
					}
				};
				let (mut changes, NewBalloon) = self.merge(At, Req, Prep.clone());
				let Remembered = self.pending_versions.remove(&Key);
				let ExplorersOwn = Adopting || (Fresh && ExplorerAccepted == Some(false));
				if ExplorersOwn {
					match Remembered {
						Some(V) => self.icons[At].version = V,
						None => self.icons[At].version_known = false,
					}
				}
				let VersionGuessed = Adopting && Remembered.is_none();
				if !Fresh {
					let Icon = &mut self.icons[At];
					if ExplorerAccepted != Some(false) {
						if Icon.version != IconVersion::V0 {
							Icon.version = IconVersion::V0;
							changes.set(Changes::VERSION);
						}
						Icon.version_known = true;
					}
					if Icon.hwnd != D.hwnd || Icon.uid != D.uid {
						Icon.hwnd = D.hwnd;
						Icon.uid = D.uid;
						changes.set(Changes::OWNER);
					}
				}
				if let Some((Pid, Exe)) = Prep.owner {
					let Icon = &mut self.icons[At];
					if Icon.owner_pid != Pid || Icon.owner_exe != Exe {
						Icon.owner_pid = Pid;
						Icon.owner_exe = Exe;
						changes.set(Changes::OWNER);
					}
				}
				let Id = self.icons[At].id;
				let mut Events = Vec::new();
				if Fresh {
					Events.push(TrayEvent::Added(Id));
				} else if !changes.is_empty() {
					Events.push(TrayEvent::Changed(Id, changes));
				}
				if Fresh || !changes.is_empty() {
					let G = self.bump();
					self.icons[At].generation = G;
				}
				self.push_balloon_event(At, NewBalloon, &mut Events);
				let Note = match (Adopting, Fresh) {
					(true, _) if VersionGuessed => ApplyNote::AdoptedVersionGuessed,
					(true, _) => ApplyNote::Adopted,
					(false, true) => ApplyNote::Added,
					(false, false) => ApplyNote::ReAdded,
				};
				Outcome(Fresh, Note, Events, None)
			}
			Nim::Modify => {
				let Some(At) = Pos else { return Outcome(false, ApplyNote::ModifyUnknown, vec![], None) };
				let (changes, NewBalloon) = self.merge(At, Req, Prep);
				let Id = self.icons[At].id;
				let mut Events = Vec::new();
				if !changes.is_empty() {
					let G = self.bump();
					self.icons[At].generation = G;
					Events.push(TrayEvent::Changed(Id, changes));
				}
				self.push_balloon_event(At, NewBalloon, &mut Events);
				Outcome(true, ApplyNote::Modified, Events, None)
			}
			Nim::Delete => match Pos {
				Some(At) => {
					let Id = self.icons[At].id;
					self.icons.remove(At);
					self.bump();
					Outcome(true, ApplyNote::Deleted, vec![TrayEvent::Removed(Id)], Some(Id))
				}
				None => {
					self.pending_versions.remove(&Key);
					Outcome(false, ApplyNote::DeleteUnknown, vec![], None)
				}
			},
			Nim::SetVersion => {
				let (Some(At), Some(V)) = (Pos, D.requested_version()) else {
					if Pos.is_none()
						&& Prep.explorer_accepted == Some(true)
						&& let Some(V) = D.requested_version()
						&& (self.pending_versions.len() < MAX_ICONS || self.pending_versions.contains_key(&Key))
					{
						self.pending_versions.insert(Key, V);
					}
					return Outcome(false, ApplyNote::VersionRefused, vec![], None);
				};
				let mut Events = Vec::new();
				self.icons[At].version_known = true;
				if self.icons[At].version != V {
					self.icons[At].version = V;
					let G = self.bump();
					self.icons[At].generation = G;
					Events.push(TrayEvent::Changed(self.icons[At].id, Changes(Changes::VERSION)));
				}
				Outcome(true, ApplyNote::VersionSet, Events, None)
			}
			Nim::SetFocus => Outcome(true, ApplyNote::Focus, vec![], None),
		}

	}

	fn merge(&mut self, At: usize, Req: &NotifyIconRequest, Prep: Prepared) -> (Changes, bool) {

		let D = &Req.data;
		let mut Ch = Changes::default();
		let mut NewBalloon = false;
		if let Some(Cb) = D.callback()
			&& self.icons[At].callback != Some(Cb)
		{
			self.icons[At].callback = Some(Cb);
			Ch.set(Changes::CALLBACK);
		}
		if let Some(Tip) = D.tip_text() {
			let Tip = clamp_chars(Tip, MAX_TIP_CHARS);
			if self.icons[At].tip != Tip {
				self.icons[At].tip = Tip;
				Ch.set(Changes::TIP);
			}
		}
		if let Some(St) = D.state_update() {
			let Merged = St.merge(self.icons[At].state);
			if self.icons[At].state != Merged {
				self.icons[At].state = Merged;
				Ch.set(Changes::STATE);
			}
		}
		match Prep.image {
			ImageUpdate::Keep => {}
			ImageUpdate::Clear => {
				if self.icons[At].image.is_some() {
					self.icons[At].image = None;
					Ch.set(Changes::IMAGE);
				}
			}
			ImageUpdate::Set(Img) => {
				if self.icons[At].image.as_deref() != Some(&*Img) {
					self.icons[At].image = Some(Img);
					Ch.set(Changes::IMAGE);
				}
			}
		}
		if Ch.has(Changes::IMAGE) {
			self.icons[At].image_generation = self.generation + 1;
		}
		if let Some(B) = D.balloon() {
			if B.is_removal() {
				self.icons[At].balloon = None;
			} else {
				self.balloon_seq += 1;
				NewBalloon = true;
				self.icons[At].balloon = Some(Balloon {
					seq: self.balloon_seq,
					title: B.title,
					text: B.text,
					kind: B.kind,
					info_flags: B.info_flags,
					no_sound: B.no_sound,
					large_icon: B.large_icon,
					respect_quiet_time: B.respect_quiet_time,
					realtime: B.realtime,
					user_icon: Prep.balloon_icon,
					at_ms: Prep.now_ms,
				});
			}
		}
		(Ch, NewBalloon)

	}

	fn push_balloon_event(&mut self, At: usize, Stored: bool, Events: &mut Vec<TrayEvent>) {
		if Stored {
			let G = self.bump();
			self.icons[At].generation = G;
			Events.push(TrayEvent::Balloon(self.icons[At].id));
		}
	}

	pub fn owners(&self) -> Vec<(IconId, isize, u32)> {
		self.icons.iter().map(|I| (I.id, I.hwnd_handle(), I.owner_pid)).collect()
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum StableKey {
	Guid(WireGuid),
	ExeUid { exe: String, uid: u32 },
}

impl TrayIcon {
	pub fn stable_key(&self) -> StableKey {
		match self.key {
			IconKey::Guid(G) => StableKey::Guid(G),
			IconKey::Wnd { uid: Uid, .. } => StableKey::ExeUid { exe: self.owner_exe.to_ascii_lowercase(), uid: Uid },
		}
	}
}

#[cfg(test)]
pub(crate) mod test_util {
	use super::*;
	use crate::tray_wire::notify::{NotifyIconData, DataTier, nif};

	pub fn data(Hwnd: u32, Uid: u32, Flags: u32) -> NotifyIconData {
		NotifyIconData {
			cb_size: 956,
			hwnd: Hwnd,
			uid: Uid,
			flags: Flags,
			callback_message: 0x8005,
			icon: 0,
			tip: String::new(),
			state: 0,
			state_mask: 0,
			info: String::new(),
			timeout_or_version: 0,
			info_title: String::new(),
			info_flags: 0,
			guid: WireGuid::default(),
			balloon_icon: 0,
			tier: DataTier::Full,
		}
	}

	pub fn req(M: Nim, D: NotifyIconData) -> NotifyIconRequest {
		NotifyIconRequest { message: M, data: D, trailing_len: 0, trailing_word: None }
	}

	pub fn add(Hwnd: u32, Uid: u32) -> NotifyIconRequest {
		req(Nim::Add, data(Hwnd, Uid, nif::MESSAGE | nif::TIP))
	}

	pub fn bitmap(W: u32, H: u32, Fill: u8) -> Arc<IconBitmap> {
		Arc::new(IconBitmap::new(W, H, vec![Fill; (W * H * 4) as usize]).unwrap())
	}
}

#[cfg(test)]
mod tests {
	use super::test_util::*;
	use super::*;
	use crate::tray_wire::notify::nif;

	fn none() -> Prepared {
		Prepared::default()
	}

	#[test]
	fn add_modify_delete_answers_follow_the_table() {

		let mut M = TrayModel::new();
		let O = M.apply(&add(1, 1), none());
		assert!(O.answer);
		assert_eq!(O.note, ApplyNote::Added);
		assert_eq!(M.len(), 1);
		let O = M.apply(&add(1, 1), none());
		assert!(!O.answer);
		assert_eq!(O.note, ApplyNote::ReAdded);
		assert_eq!(M.len(), 1);
		assert!(M.apply(&req(Nim::Modify, data(1, 1, nif::TIP)), none()).answer);
		let O = M.apply(&req(Nim::Modify, data(9, 9, nif::TIP)), none());
		assert!(!O.answer);
		assert_eq!(O.note, ApplyNote::ModifyUnknown);
		assert_eq!(M.len(), 1, "an unknown modify is not an implicit add");
		let O = M.apply(&req(Nim::Delete, data(9, 9, 0)), none());
		assert!(!O.answer);
		assert_eq!(O.note, ApplyNote::DeleteUnknown);
		let O = M.apply(&req(Nim::Delete, data(1, 1, 0)), none());
		assert!(O.answer);
		assert!(O.removed.is_some());
		assert!(M.is_empty());
		assert!(M.apply(&req(Nim::SetFocus, data(7, 7, 0)), none()).answer);

	}

	#[test]
	fn set_version_takes_only_0_3_4_on_a_known_icon() {

		let mut M = TrayModel::new();
		M.apply(&add(1, 1), none());
		for (V, IsOk) in [(4u32, true), (3, true), (0, true), (1, false), (2, false), (5, false), (99, false)] {
			let mut D = data(1, 1, 0);
			D.timeout_or_version = V;
			let O = M.apply(&req(Nim::SetVersion, D), none());
			assert_eq!(O.answer, IsOk, "version {V}");
		}
		let mut D = data(1, 1, 0);
		D.timeout_or_version = 4;
		M.apply(&req(Nim::SetVersion, D.clone()), none());
		assert_eq!(M.icons()[0].version, IconVersion::V4);
		D.hwnd = 8;
		assert!(!M.apply(&req(Nim::SetVersion, D), none()).answer);
		let mut Short = data(1, 1, 0);
		Short.tier = crate::tray_wire::notify::DataTier::V1;
		Short.timeout_or_version = 0;
		assert!(!M.apply(&req(Nim::SetVersion, Short), none()).answer);
		assert_eq!(M.icons()[0].version, IconVersion::V4);

	}

	#[test]
	fn a_new_add_starts_the_version_over() {

		let mut M = TrayModel::new();
		M.apply(&add(1, 1), none());
		let mut D = data(1, 1, 0);
		D.timeout_or_version = 4;
		M.apply(&req(Nim::SetVersion, D), none());
		assert_eq!(M.icons()[0].version, IconVersion::V4);
		let O = M.apply(&add(1, 1), none());
		assert_eq!(M.icons()[0].version, IconVersion::V0, "Windows forgets the version at every add");
		assert!(matches!(O.events.as_slice(), [TrayEvent::Changed(_, c)] if c.has(Changes::VERSION)));

	}

	#[test]
	fn only_the_fields_whose_flag_is_set_are_merged() {

		let mut M = TrayModel::new();
		let mut D = data(1, 1, nif::MESSAGE | nif::TIP);
		D.tip = "first".into();
		M.apply(&req(Nim::Add, D), none());
		let mut D = data(1, 1, nif::ICON);
		D.tip = "stale".into();
		D.callback_message = 0x9999;
		M.apply(&req(Nim::Modify, D), Prepared { image: ImageUpdate::Set(bitmap(16, 16, 7)), ..none() });
		let I = &M.icons()[0];
		assert_eq!(I.tip, "first");
		assert_eq!(I.callback, Some(0x8005));
		assert!(I.image.is_some());

	}

	#[test]
	fn state_merges_under_the_mask() {

		let mut M = TrayModel::new();
		let mut D = data(1, 1, nif::STATE);
		D.state = 3;
		D.state_mask = 3;
		M.apply(&req(Nim::Add, D), none());
		assert!(M.icons()[0].hidden() && M.icons()[0].shared_icon());
		let mut D = data(1, 1, nif::STATE);
		D.state = 0;
		D.state_mask = 1;
		M.apply(&req(Nim::Modify, D), none());
		assert!(!M.icons()[0].hidden() && M.icons()[0].shared_icon());

	}

	#[test]
	fn icon_clear_keeps_and_replaces() {

		let mut M = TrayModel::new();
		M.apply(&req(Nim::Add, data(1, 1, nif::MESSAGE | nif::ICON)), Prepared { image: ImageUpdate::Set(bitmap(16, 16, 1)), ..none() });
		assert!(M.icons()[0].image.is_some());
		M.apply(&req(Nim::Modify, data(1, 1, nif::ICON)), Prepared { image: ImageUpdate::Keep, ..none() });
		assert!(M.icons()[0].image.is_some(), "a picture that could not be read leaves the old one");
		M.apply(&req(Nim::Modify, data(1, 1, nif::ICON)), Prepared { image: ImageUpdate::Clear, ..none() });
		assert!(M.icons()[0].image.is_none());

	}

	#[test]
	fn a_guid_names_the_icon_whatever_the_window() {

		let mut M = TrayModel::new();
		let G = WireGuid::from_parts(1, 2, 3, [4; 8]);
		let mut D = data(1, 1, nif::GUID | nif::MESSAGE);
		D.guid = G;
		M.apply(&req(Nim::Add, D.clone()), none());
		D.hwnd = 77;
		D.uid = 5;
		let O = M.apply(&req(Nim::Add, D), none());
		assert_eq!(O.note, ApplyNote::ReAdded);
		assert_eq!(M.len(), 1);
		assert_eq!(M.icons()[0].hwnd, 77);
		assert_eq!(M.icons()[0].uid, 5);
		let mut D = data(1, 1, nif::MESSAGE);
		D.guid = G;
		M.apply(&req(Nim::Add, D), none());
		assert_eq!(M.len(), 2);
		assert!(M.find_query(&IconKey::Wnd { hwnd: 77, uid: 5 }).is_some());
		assert!(M.find_query(&IconKey::Guid(G)).is_some());

	}

	#[test]
	fn at_most_256_icons() {

		let mut M = TrayModel::new();
		for I in 0..MAX_ICONS as u32 {
			assert!(M.apply(&add(100 + I, 1), none()).answer);
		}
		let G = M.generation();
		let O = M.apply(&add(9999, 1), none());
		assert!(!O.answer);
		assert_eq!(O.note, ApplyNote::Full);
		assert_eq!(M.len(), MAX_ICONS);
		assert_eq!(M.generation(), G, "a refused add changes nothing");
		M.apply(&req(Nim::Delete, data(100, 1, 0)), none());
		assert!(M.apply(&add(9999, 1), none()).answer);

	}

	#[test]
	fn tips_are_cut_at_256_characters_not_bytes() {

		let mut M = TrayModel::new();
		let mut D = data(1, 1, nif::TIP);
		D.tip = "ş".repeat(400);
		M.apply(&req(Nim::Add, D), none());
		assert_eq!(M.icons()[0].tip.chars().count(), MAX_TIP_CHARS);
		assert_eq!(clamp_chars("abc", 10), "abc");
		assert_eq!(clamp_chars("abc", 3), "abc");
		assert_eq!(clamp_chars("abc", 2), "ab");

	}

	#[test]
	fn generations_move_only_when_something_changed() {

		let mut M = TrayModel::new();
		M.apply(&add(1, 1), none());
		let G1 = M.generation();
		assert_eq!(M.icons()[0].generation, G1);
		let mut D = data(1, 1, nif::TIP);
		D.tip = "x".into();
		M.apply(&req(Nim::Modify, D.clone()), none());
		let G2 = M.generation();
		assert!(G2 > G1);
		let O = M.apply(&req(Nim::Modify, D), none());
		assert_eq!(M.generation(), G2);
		assert!(O.events.is_empty());
		let O = M.apply(&req(Nim::Modify, data(1, 1, nif::ICON)), Prepared { image: ImageUpdate::Set(bitmap(16, 16, 5)), ..none() });
		let G3 = M.generation();
		assert!(G3 > G2 && !O.events.is_empty());
		assert_eq!(M.icons()[0].image_generation, G3, "the picture's stamp is the generation of the change");
		M.apply(&req(Nim::Modify, data(1, 1, nif::ICON)), Prepared { image: ImageUpdate::Set(bitmap(16, 16, 5)), ..none() });
		assert_eq!(M.generation(), G3);
		M.apply(&req(Nim::Modify, data(1, 1, nif::ICON)), Prepared { image: ImageUpdate::Set(bitmap(16, 16, 6)), ..none() });
		assert!(M.generation() > G3);
		let Stamp = M.icons()[0].generation;
		M.apply(&add(2, 1), none());
		assert_eq!(M.icons()[0].generation, Stamp);
		assert_eq!(M.icons()[1].generation, M.generation());
		let Before = M.generation();
		M.apply(&req(Nim::Delete, data(2, 1, 0)), none());
		assert!(M.generation() > Before);

	}

	#[test]
	fn events_say_what_happened() {

		let mut M = TrayModel::new();
		let O = M.apply(&add(1, 1), none());
		let Id = M.icons()[0].id;
		assert_eq!(O.events, vec![TrayEvent::Added(Id)]);
		let mut D = data(1, 1, nif::TIP);
		D.tip = "t".into();
		let O = M.apply(&req(Nim::Modify, D), none());
		assert_eq!(O.events, vec![TrayEvent::Changed(Id, Changes(Changes::TIP))]);
		let O = M.apply(&req(Nim::Delete, data(1, 1, 0)), none());
		assert_eq!(O.events, vec![TrayEvent::Removed(Id)]);
		assert_eq!(O.removed, Some(Id));

	}

	#[test]
	fn ids_are_not_reused() {

		let mut M = TrayModel::new();
		M.apply(&add(1, 1), none());
		let a = M.icons()[0].id;
		M.apply(&req(Nim::Delete, data(1, 1, 0)), none());
		M.apply(&add(1, 1), none());
		assert_ne!(M.icons()[0].id, a);
		assert!(M.get(a).is_none());

	}

	#[test]
	fn balloons_are_kept_and_removed_and_announced_once() {

		let mut M = TrayModel::new();
		M.apply(&add(1, 1), none());
		let mut D = data(1, 1, nif::INFO);
		D.info = "body".into();
		D.info_title = "title".into();
		D.info_flags = 1;
		let O = M.apply(&req(Nim::Modify, D.clone()), Prepared { now_ms: 42, ..none() });
		let Id = M.icons()[0].id;
		assert_eq!(O.events, vec![TrayEvent::Balloon(Id)]);
		let B = M.icons()[0].balloon.clone().unwrap();
		assert_eq!((B.title.as_str(), B.text.as_str(), B.seq, B.at_ms), ("title", "body", 1, 42));
		D.info.clear();
		let O = M.apply(&req(Nim::Modify, D), none());
		assert!(M.icons()[0].balloon.is_none());
		assert!(O.events.is_empty());
		let mut D2 = data(1, 1, nif::INFO);
		D2.info = "again".into();
		M.apply(&req(Nim::Modify, D2), none());
		let O = M.apply(&req(Nim::Modify, data(1, 1, nif::TIP)), none());
		assert!(M.icons()[0].balloon.is_some());
		assert!(!O.events.iter().any(|e| matches!(e, TrayEvent::Balloon(_))));

	}

	#[test]
	fn owner_is_taken_at_add_and_a_re_add_refreshes_it() {

		let mut M = TrayModel::new();
		M.apply(&add(1, 1), Prepared { owner: Some((10, "a.exe".into())), ..none() });
		assert_eq!((M.icons()[0].owner_pid, M.icons()[0].owner_exe.as_str()), (10, "a.exe"));
		M.apply(&req(Nim::Modify, data(1, 1, nif::TIP)), none());
		assert_eq!(M.icons()[0].owner_pid, 10, "a modify keeps the owner");
		M.apply(&add(1, 1), Prepared { owner: Some((11, "b.exe".into())), ..none() });
		assert_eq!(M.icons()[0].owner_pid, 11);

	}

	#[test]
	fn stable_keys_do_not_use_the_window() {

		let mut M = TrayModel::new();
		M.apply(&add(5, 3), Prepared { owner: Some((1, "Chrome.EXE".into())), ..none() });
		let K1 = M.icons()[0].stable_key();
		assert_eq!(K1, StableKey::ExeUid { exe: "chrome.exe".into(), uid: 3 });
		let mut M2 = TrayModel::new();
		M2.apply(&add(999, 3), Prepared { owner: Some((77, "chrome.exe".into())), ..none() });
		assert_eq!(M2.icons()[0].stable_key(), K1, "another window, another pid, the same icon for the user's order");

	}

	fn adoptable() -> Prepared {
		Prepared { image: ImageUpdate::Set(bitmap(16, 16, 3)), owner: Some((50, "a.exe".into())), explorer_accepted: Some(true), ..none() }
	}

	fn full_modify(Hwnd: u32, Uid: u32) -> NotifyIconRequest {

		let mut D = data(Hwnd, Uid, nif::MESSAGE | nif::ICON | nif::TIP);
		D.tip = "late".into();
		req(Nim::Modify, D)

	}

	#[test]
	fn a_full_modify_that_explorer_accepted_for_an_unknown_icon_is_taken_as_the_add_we_missed() {

		let mut M = TrayModel::new();
		let O = M.apply(&full_modify(5, 2), adoptable());
		assert_eq!(O.note, ApplyNote::AdoptedVersionGuessed, "no version was seen: version 0 is a guess and is counted as one");
		assert!(O.answer);
		assert!(matches!(O.events.as_slice(), [TrayEvent::Added(_)]));
		assert_eq!(M.len(), 1);
		let I = &M.icons()[0];
		assert_eq!((I.hwnd, I.uid, I.callback, I.tip.as_str(), I.owner_pid, I.version), (5, 2, Some(0x8005), "late", 50, IconVersion::V0));
		assert!(I.image.is_some());
		assert_eq!(M.apply(&full_modify(5, 2), Prepared { explorer_accepted: Some(true), ..none() }).note, ApplyNote::Modified);
		assert_eq!(M.len(), 1);

	}

	#[test]
	fn nothing_is_invented_without_proof_or_without_the_pieces() {

		for (Prep, Why) in [
			(Prepared { explorer_accepted: Some(false), ..adoptable() }, "Explorer refused"),
			(Prepared { explorer_accepted: None, ..adoptable() }, "no verdict"),
			(Prepared { image: ImageUpdate::Keep, ..adoptable() }, "no picture"),
			(Prepared { owner: None, ..adoptable() }, "no owner"),
		] {
			let mut M = TrayModel::new();
			let O = M.apply(&full_modify(5, 2), Prep);
			assert_eq!((O.note, M.len()), (ApplyNote::ModifyUnknown, 0), "{Why}");
			assert!(!O.answer);
		}
		let mut M = TrayModel::new();
		let O = M.apply(&req(Nim::Modify, data(5, 2, nif::TIP)), adoptable());
		assert_eq!((O.note, M.len()), (ApplyNote::ModifyUnknown, 0));

	}

	#[test]
	fn a_version_seen_before_the_adoption_is_used_and_a_delete_forgets_it() {

		let mut M = TrayModel::new();
		let mut V = data(5, 2, 0);
		V.timeout_or_version = 4;
		let O = M.apply(&req(Nim::SetVersion, V.clone()), Prepared { explorer_accepted: Some(true), ..none() });
		assert_eq!(O.note, ApplyNote::VersionRefused, "still no icon to give a version to");
		let O = M.apply(&full_modify(5, 2), adoptable());
		assert_eq!(O.note, ApplyNote::Adopted, "the version was seen, so nothing was guessed");
		assert_eq!(M.icons()[0].version, IconVersion::V4);
		let mut M = TrayModel::new();
		M.apply(&req(Nim::SetVersion, V.clone()), Prepared { explorer_accepted: Some(false), ..none() });
		M.apply(&full_modify(5, 2), adoptable());
		assert_eq!(M.icons()[0].version, IconVersion::V0);
		let mut M = TrayModel::new();
		M.apply(&req(Nim::SetVersion, V), Prepared { explorer_accepted: Some(true), ..none() });
		M.apply(&req(Nim::Delete, data(5, 2, 0)), none());
		M.apply(&full_modify(5, 2), adoptable());
		assert_eq!(M.icons()[0].version, IconVersion::V0, "the program deleted its icon: what it said before is gone");
		let mut M = TrayModel::new();
		let mut V = data(6, 1, 0);
		V.timeout_or_version = 3;
		M.apply(&req(Nim::SetVersion, V), Prepared { explorer_accepted: Some(true), ..none() });
		M.apply(&add(6, 1), none());
		M.apply(&req(Nim::Delete, data(6, 1, 0)), none());
		M.apply(&full_modify(6, 1), adoptable());
		assert_eq!(M.icons()[0].version, IconVersion::V0);

	}

	#[test]
	fn remembered_versions_are_bounded() {

		let mut M = TrayModel::new();
		for I in 0..(MAX_ICONS as u32 + 50) {
			let mut V = data(1000 + I, 1, 0);
			V.timeout_or_version = 3;
			M.apply(&req(Nim::SetVersion, V), Prepared { explorer_accepted: Some(true), ..none() });
		}
		assert_eq!(M.pending_versions.len(), MAX_ICONS);

	}

	#[test]
	fn the_bitmap_is_bounded_and_does_not_print_its_pixels() {

		assert!(IconBitmap::new(64, 64, vec![0; 64 * 64 * 4]).is_some());
		assert!(IconBitmap::new(65, 64, vec![0; 65 * 64 * 4]).is_none());
		assert!(IconBitmap::new(0, 4, vec![]).is_none());
		assert!(IconBitmap::new(2, 2, vec![0; 15]).is_none());
		assert_eq!(format!("{:?}", bitmap(16, 16, 9)), "IconBitmap(16x16)");

	}
}
