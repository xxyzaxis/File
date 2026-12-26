use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const FILE: &str = "tray-order.json";
pub const VERSION: u32 = 1;
pub const MAX_REMEMBERED: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StableId(String);

fn is_guid_body(S: &str) -> bool {

	let B = S.as_bytes();
	B.len() == 36 && B.iter().enumerate().all(|(I, c)| if matches!(I, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })

}

impl StableId {
	pub fn from_guid(Guid: &str) -> Option<StableId> {

		let T = Guid.trim();
		let Body = T.strip_prefix('{').and_then(|R| R.strip_suffix('}')).unwrap_or(T);
		if !is_guid_body(Body) || Body.bytes().all(|c| c == b'0' || c == b'-') {
			return None;
		}
		Some(StableId(format!("guid:{{{}}}", Body.to_lowercase())))

	}

	pub fn from_program(Exe: &str, Id: u32) -> StableId {
		StableId(format!("exe:{}|{Id}", Exe.trim().replace('/', "\\").to_lowercase()))
	}

	pub fn of(Guid: Option<&str>, Exe: &str, Id: u32) -> StableId {
		Guid.and_then(StableId::from_guid).unwrap_or_else(|| StableId::from_program(Exe, Id))
	}

	pub fn from_stored(S: &str) -> Option<StableId> {

		if let Some(Rest) = S.strip_prefix("guid:") {
			let Id = StableId::from_guid(Rest)?;
			return (Id.0 == S).then_some(Id);
		}
		let Rest = S.strip_prefix("exe:")?;
		let (path, Id) = Rest.rsplit_once('|')?;
		let IdOk = !Id.is_empty() && Id.bytes().all(|c| c.is_ascii_digit()) && Id.parse::<u32>().is_ok();
		(IdOk && path == path.to_lowercase() && !path.contains('/') && path.trim() == path).then(|| StableId(S.to_string()))

	}

	pub fn as_str(&self) -> &str {
		&self.0
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dest {
	Strip,
	Hidden,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arrangement {
	pub all: Vec<usize>,
	pub hidden: Vec<bool>,
}

impl Arrangement {
	pub fn strip(&self) -> Vec<usize> {
		self.all.iter().copied().filter(|&I| !self.hidden[I]).collect()
	}

	pub fn hidden_list(&self) -> Vec<usize> {
		self.all.iter().copied().filter(|&I| self.hidden[I]).collect()
	}
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayOrder {
	order: Vec<StableId>,
	hidden: Vec<StableId>,
	shown: Vec<StableId>,
}

impl TrayOrder {
	pub fn new() -> TrayOrder {
		TrayOrder::default()
	}

	pub fn is_empty(&self) -> bool {
		self.order.is_empty() && self.hidden.is_empty() && self.shown.is_empty()
	}

	pub fn place_of(&self, Id: &StableId) -> Dest {
		if self.shown.contains(Id) && !self.hidden.contains(Id) { Dest::Strip } else { Dest::Hidden }
	}

	fn is_hidden(&self, Id: &StableId) -> bool {
		self.place_of(Id) == Dest::Hidden
	}

	pub fn arrange(&self, Present: &[StableId]) -> Arrangement {

		let mut Rank: HashMap<&StableId, usize> = HashMap::with_capacity(self.order.len());
		for (I, Id) in self.order.iter().enumerate() {
			Rank.entry(Id).or_insert(I);
		}
		let mut All: Vec<usize> = (0..Present.len()).collect();
		let Placed = |I: usize| Rank.get(&Present[I]).copied();
		All.sort_by(|&a, &B| match (Placed(a), Placed(B)) {
			(Some(X), Some(Y)) => X.cmp(&Y).then(a.cmp(&B)),
			(Some(_), None) => std::cmp::Ordering::Less,
			(None, Some(_)) => std::cmp::Ordering::Greater,
			(None, None) => Present[a].cmp(&Present[B]).then(a.cmp(&B)),
		});
		let Hidden = Present.iter().map(|Id| self.is_hidden(Id)).collect();
		Arrangement { all: All, hidden: Hidden }

	}

	pub fn reorder(&mut self, Present: &[StableId], Who: usize, Dest: Dest, At: usize) -> bool {

		if Who >= Present.len() {
			return false;
		}
		let Arr = self.arrange(Present);
		let Before = Arr.clone();
		let mut Strip: Vec<usize> = Arr.strip();
		let mut Hid: Vec<usize> = Arr.hidden_list();
		Strip.retain(|&I| I != Who);
		Hid.retain(|&I| I != Who);
		let List = if Dest == Dest::Strip { &mut Strip } else { &mut Hid };
		List.insert(At.min(List.len()), Who);

		let Fresh: Vec<StableId> = Strip.iter().chain(Hid.iter()).map(|&I| Present[I].clone()).collect();
		let PresentSet: HashSet<&StableId> = Present.iter().collect();
		let mut Next = Fresh.iter();
		let mut Order: Vec<StableId> = Vec::with_capacity(self.order.len().max(Fresh.len()));
		let mut Seen: HashSet<StableId> = HashSet::new();
		for Id in &self.order {
			if PresentSet.contains(Id) {
				for N in Next.by_ref() {
					if Seen.insert(N.clone()) {
						Order.push(N.clone());
						break;
					}
				}
			} else if Seen.insert(Id.clone()) {
				Order.push(Id.clone());
			}
		}
		for N in Next {
			if Seen.insert(N.clone()) {
				Order.push(N.clone());
			}
		}
		self.order = Order;

		let Id = &Present[Who];
		self.hidden.retain(|H| H != Id);
		self.shown.retain(|S| S != Id);
		match Dest {
			Dest::Hidden => self.hidden.push(Id.clone()),
			Dest::Strip => self.shown.push(Id.clone()),
		}
		self.trim(&PresentSet);
		self.arrange(Present) != Before

	}

	fn trim(&mut self, Present: &HashSet<&StableId>) {

		let mut Over = self.order.len().saturating_sub(MAX_REMEMBERED);
		if Over > 0 {
			self.order.retain(|Id| {
				if Over > 0 && !Present.contains(Id) {
					Over -= 1;
					false
				} else {
					true
				}
			});
		}
		let Kept: HashSet<&StableId> = self.order.iter().collect();
		self.hidden.retain(|H| Kept.contains(H) || Present.contains(H));
		self.hidden.truncate(MAX_REMEMBERED);
		self.shown.retain(|S| Kept.contains(S) || Present.contains(S));
		self.shown.truncate(MAX_REMEMBERED);

	}

	pub fn to_json(&self) -> String {

		let Ids = |L: &[StableId]| L.iter().map(|I| I.0.clone()).collect::<Vec<_>>();
		let File = FileForm { version: VERSION, order: Ids(&self.order), hidden: Ids(&self.hidden), shown: Some(Ids(&self.shown)) };
		serde_json::to_string_pretty(&File).unwrap_or_else(|_| "{}".into()) + "\n"

	}

	pub fn parse(Text: &str) -> Option<TrayOrder> {

		let File: FileForm = serde_json::from_str(Text).ok()?;
		if File.version > VERSION {
			return None;
		}
		let mut Seen = HashSet::new();
		let mut Order: Vec<StableId> = File.order.iter().filter_map(|S| StableId::from_stored(S)).filter(|I| Seen.insert(I.clone())).collect();
		let mut SeenH = HashSet::new();
		let Hidden: Vec<StableId> = File.hidden.iter().filter_map(|S| StableId::from_stored(S)).filter(|I| SeenH.insert(I.clone())).collect();
		for H in &Hidden {
			if Seen.insert(H.clone()) {
				Order.push(H.clone());
			}
		}
		Order.truncate(MAX_REMEMBERED);
		let mut SeenS = HashSet::new();
		let Shown: Vec<StableId> = match &File.shown {
			Some(List) => List.iter().filter_map(|S| StableId::from_stored(S)).filter(|I| SeenS.insert(I.clone())).collect(),
			None => Order.iter().filter(|I| !Hidden.contains(I)).cloned().collect(),
		};
		for S in &Shown {
			if Seen.insert(S.clone()) {
				Order.push(S.clone());
			}
		}
		Order.truncate(MAX_REMEMBERED);
		Some(TrayOrder { order: Order, hidden: Hidden, shown: Shown })

	}
}

#[derive(Serialize, Deserialize)]
struct FileForm {
	#[serde(default)]
	version: u32,
	#[serde(default)]
	order: Vec<String>,
	#[serde(default)]
	hidden: Vec<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	shown: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded {
	Absent,
	Unreadable,
	Found(TrayOrder),
}

pub fn load_checked(path: &Path) -> Loaded {
	match std::fs::read_to_string(path) {
		Ok(Text) => TrayOrder::parse(&Text).map_or(Loaded::Unreadable, Loaded::Found),
		Err(E) if E.kind() == std::io::ErrorKind::NotFound => Loaded::Absent,
		Err(_) => Loaded::Unreadable,
	}
}

pub fn set_aside(path: &Path) -> std::io::Result<PathBuf> {

	for N in 1..100 {
		let Name = if N == 1 { "broken".to_string() } else { format!("broken{N}") };
		let To = path.with_extension(format!("json.{Name}"));
		if !To.exists() {
			std::fs::rename(path, &To)?;
			return Ok(To);
		}
	}
	Err(std::io::Error::other("too many set-aside tray order files"))

}

pub fn save(path: &Path, Order: &TrayOrder) -> std::io::Result<()> {

	if let Some(Dir) = path.parent() {
		std::fs::create_dir_all(Dir)?;
	}
	let Tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
	{
		let mut F = std::fs::File::create(&Tmp)?;
		F.write_all(Order.to_json().as_bytes())?;
		F.sync_all()?;
	}
	std::fs::rename(&Tmp, path).inspect_err(|_| {
		let _ = std::fs::remove_file(&Tmp);
	})

}

#[cfg(test)]
mod tests {
	use super::*;

	fn g(N: u8) -> StableId {
		StableId::from_guid(&format!("{{{N:08x}-0000-4000-8000-000000000001}}")).unwrap()
	}
	fn p(Name: &str, Id: u32) -> StableId {
		StableId::from_program(&format!("C:\\Apps\\{Name}.exe"), Id)
	}

	fn show_all(Order: &mut TrayOrder, Present: &[StableId]) {
		for I in 0..Present.len() {
			Order.reorder(Present, I, Dest::Strip, I);
		}
	}

	#[test]
	fn a_guid_is_known_in_one_spelling() {

		let a = StableId::from_guid("{7820AE73-23E3-4229-82C1-E41CB67D5B9C}").unwrap();
		let B = StableId::from_guid("7820ae73-23e3-4229-82c1-e41cb67d5b9c").unwrap();
		assert_eq!(a, B);
		assert_eq!(a.as_str(), "guid:{7820ae73-23e3-4229-82c1-e41cb67d5b9c}");
		assert!(StableId::from_guid("").is_none());
		assert!(StableId::from_guid("{1234}").is_none());
		assert!(StableId::from_guid("{zzzzzzzz-23e3-4229-82c1-e41cb67d5b9c}").is_none());
		assert!(StableId::from_guid("{00000000-0000-0000-0000-000000000000}").is_none());

	}

	#[test]
	fn a_program_and_its_id_are_known_in_one_spelling() {

		let a = StableId::from_program("C:\\Program Files\\Foo\\Foo.EXE", 7);
		let B = StableId::from_program(" c:/program files/foo/foo.exe ", 7);
		assert_eq!(a, B);
		assert_ne!(a, StableId::from_program("c:\\program files\\foo\\foo.exe", 8), "another icon of the same program");
		assert_eq!(a.as_str(), "exe:c:\\program files\\foo\\foo.exe|7");

	}

	#[test]
	fn the_guid_wins_over_the_program_when_there_is_a_usable_one() {

		let With = StableId::of(Some("{7820AE73-23E3-4229-82C1-E41CB67D5B9C}"), "c:\\a.exe", 1);
		assert!(With.as_str().starts_with("guid:"));
		let Zero = StableId::of(Some("{00000000-0000-0000-0000-000000000000}"), "c:\\a.exe", 1);
		assert_eq!(Zero, StableId::from_program("c:\\a.exe", 1));
		assert_eq!(StableId::of(None, "c:\\a.exe", 1), Zero);

	}

	#[test]
	fn what_the_module_wrote_it_reads_back_and_nothing_else() {

		for Id in [g(1), p("Foo", 3), StableId::from_program("", 0)] {
			assert_eq!(StableId::from_stored(Id.as_str()), Some(Id.clone()), "{Id:?}");
		}
		for Bad in ["", "guid:", "guid:{1234}", "GUID:{00000001-0000-4000-8000-000000000001}", "exe:c:\\a.exe", "exe:c:\\a.exe|x", "exe:C:\\A.exe|1", "exe:c:/a.exe|1", "tip:3 new messages", "exe:c:\\a.exe|99999999999"] {
			assert_eq!(StableId::from_stored(Bad), None, "{Bad:?}");
		}
		assert_eq!(StableId::from_stored("guid:{7820AE73-23E3-4229-82C1-E41CB67D5B9C}"), None);

	}

	#[test]
	fn icons_with_the_same_identity_share_one_place_and_one_hiding() {

		let Present = vec![p("Twin", 1), p("Solo", 2), p("Twin", 1), g(3)];
		let mut O = TrayOrder::new();
		assert!(O.reorder(&Present, 2, Dest::Strip, 0));
		let Arr = O.arrange(&Present);
		assert_eq!(Arr.all, vec![0, 2, 1, 3], "the twins stay together, in the host's order, in front");
		assert_eq!(Arr.hidden, vec![false, true, false, true], "both twins are on the strip, the others still wait in the panel");
		assert!(O.reorder(&Present, 1, Dest::Strip, 2));
		assert!(O.reorder(&Present, 3, Dest::Strip, 3));
		assert!(!O.reorder(&Present, 0, Dest::Strip, 0));
		assert!(!O.reorder(&Present, 2, Dest::Strip, 1), "a drag of one twin over the other is no change");
		assert!(O.reorder(&Present, 0, Dest::Hidden, usize::MAX));
		assert_eq!(O.arrange(&Present).hidden, vec![true, false, true, false]);
		let Back = TrayOrder::parse(&O.to_json()).unwrap();
		assert_eq!(Back.arrange(&Present), O.arrange(&Present));

	}

	#[test]
	fn path_less_identities_collide_by_id_alone() {

		let a = StableId::from_program("", 4);
		let B = StableId::from_program("  ", 4);
		assert_eq!(a, B);
		assert_eq!(a.as_str(), "exe:|4");
		assert_eq!(StableId::from_stored(a.as_str()), Some(a.clone()));
		let Present = vec![a.clone(), p("Other", 4), B];
		let mut O = TrayOrder::new();
		show_all(&mut O, &Present);
		assert!(O.reorder(&Present, 0, Dest::Hidden, usize::MAX));
		assert_eq!(O.arrange(&Present).hidden, vec![true, false, true], "both path-less icons are hidden, the one with a path is not");

	}

	#[test]
	fn an_empty_list_keeps_the_hosts_order_and_every_icon_waits_in_the_panel() {

		let Order = TrayOrder::new();
		let Present = vec![g(1), g(2), g(3)];
		let a = Order.arrange(&Present);
		assert_eq!(a.all, vec![0, 1, 2]);
		assert!(a.strip().is_empty(), "as on Windows: an icon the user has not placed is in the hidden-icons panel");
		assert_eq!(a.hidden_list(), vec![0, 1, 2]);
		assert!(Order.is_empty());
		for Id in &Present {
			assert_eq!(Order.place_of(Id), Dest::Hidden);
		}

	}

	#[test]
	fn only_what_the_user_dragged_to_the_strip_is_on_it() {

		let mut Order = TrayOrder::new();
		let Present = vec![g(1), g(2), g(3), g(4)];
		assert!(Order.reorder(&Present, 2, Dest::Strip, 0));
		let a = Order.arrange(&Present);
		assert_eq!(a.strip(), vec![2]);
		assert_eq!(a.hidden_list(), vec![0, 1, 3]);
		assert_eq!(Order.place_of(&g(3)), Dest::Strip);
		assert_eq!(Order.place_of(&g(1)), Dest::Hidden);
		let More = vec![g(1), g(2), g(3), g(4), g(5)];
		assert_eq!(Order.arrange(&More).strip(), vec![2]);
		assert!(Order.arrange(&More).hidden[4]);

	}

	#[test]
	fn a_placement_survives_the_dock_and_the_program_restarting() {

		let mut Order = TrayOrder::new();
		let Present = vec![p("Mail", 1), g(2), p("Cloud", 3)];
		assert!(Order.reorder(&Present, 2, Dest::Strip, 0));
		assert!(Order.reorder(&Present, 0, Dest::Strip, 1));
		let Text = Order.to_json();
		let Reread = TrayOrder::parse(&Text).unwrap();
		assert_eq!(Reread, Order);
		let Later = vec![g(2), p("New", 9), p("Mail", 1), p("Cloud", 3)];
		let a = Reread.arrange(&Later);
		assert_eq!(a.strip().iter().map(|&i| Later[i].clone()).collect::<Vec<_>>(), vec![p("Cloud", 3), p("Mail", 1)]);
		assert_eq!(a.hidden_list().iter().map(|&i| Later[i].clone()).collect::<Vec<_>>(), vec![g(2), p("New", 9)]);

	}

	#[test]
	fn icons_nobody_placed_keep_one_order_whatever_order_the_programs_arrive_in() {

		let Order = TrayOrder::new();
		let Ids = vec![p("Mail", 1), g(2), p("Cloud", 3), p("Backup", 4)];
		let Names = |Present: &[StableId]| {
			let a = Order.arrange(Present);
			a.hidden_list().iter().map(|&I| Present[I].clone()).collect::<Vec<_>>()
		};
		let First = Names(&Ids);
		for Rotation in 0..Ids.len() {
			let mut Shuffled = Ids.clone();
			Shuffled.rotate_left(Rotation);
			assert_eq!(Names(&Shuffled), First, "rotation {Rotation}");
		}
		let mut Reversed = Ids.clone();
		Reversed.reverse();
		assert_eq!(Names(&Reversed), First);
		let mut Placed = TrayOrder::new();
		assert!(Placed.reorder(&Ids, 2, Dest::Strip, 0));
		let a = Placed.arrange(&Reversed);
		assert_eq!(a.strip().iter().map(|&I| Reversed[I].clone()).collect::<Vec<_>>(), vec![p("Cloud", 3)]);

	}

	#[test]
	fn a_list_written_before_the_panel_was_the_default_keeps_its_strip() {

		let Old = r#"{"version":1,"order":["guid:{00000001-0000-4000-8000-000000000001}","guid:{00000002-0000-4000-8000-000000000001}","guid:{00000003-0000-4000-8000-000000000001}"],"hidden":["guid:{00000002-0000-4000-8000-000000000001}"]}"#;
		let T = TrayOrder::parse(Old).unwrap();
		assert_eq!(T.shown, vec![g(1), g(3)]);
		let Present = vec![g(1), g(2), g(3), g(4)];
		let a = T.arrange(&Present);
		assert_eq!(a.strip(), vec![0, 2], "what was on the strip still is");
		assert_eq!(a.hidden_list(), vec![1, 3], "the hidden one stays hidden, the new one waits in the panel");
		let Text = T.to_json();
		assert!(Text.contains("\"shown\""));
		assert_eq!(TrayOrder::parse(&Text).unwrap().arrange(&Present), a);
		let NoneShown = r#"{"version":1,"order":["guid:{00000001-0000-4000-8000-000000000001}"],"hidden":[],"shown":[]}"#;
		assert!(TrayOrder::parse(NoneShown).unwrap().arrange(&Present).strip().is_empty());
		let Both = r#"{"version":1,"order":[],"hidden":["guid:{00000001-0000-4000-8000-000000000001}"],"shown":["guid:{00000001-0000-4000-8000-000000000001}","guid:{00000002-0000-4000-8000-000000000001}"]}"#;
		let B = TrayOrder::parse(Both).unwrap();
		assert_eq!(B.arrange(&Present).strip(), vec![1]);
		assert!(B.order.contains(&g(2)));

	}

	#[test]
	fn the_users_order_wins_and_new_icons_go_to_the_end() {

		let mut Order = TrayOrder::new();
		let Present = vec![g(1), g(2), g(3)];
		show_all(&mut Order, &Present);
		assert!(Order.reorder(&Present, 2, Dest::Strip, 0));
		assert_eq!(Order.arrange(&Present).strip(), vec![2, 0, 1]);
		let More = vec![g(1), g(2), g(3), g(4)];
		assert_eq!(Order.arrange(&More).strip(), vec![2, 0, 1]);
		assert_eq!(*Order.arrange(&More).all.last().unwrap(), 3);
		let Shuffled = vec![g(3), g(4), g(1), g(2)];
		let a = Order.arrange(&Shuffled);
		assert_eq!(a.strip().iter().map(|&i| Shuffled[i].clone()).collect::<Vec<_>>(), vec![g(3), g(1), g(2)]);

	}

	#[test]
	fn moving_to_the_place_it_already_has_changes_nothing() {

		let mut Order = TrayOrder::new();
		let Present = vec![g(1), g(2), g(3)];
		show_all(&mut Order, &Present);
		assert!(!Order.reorder(&Present, 1, Dest::Strip, 1), "the place it already has");
		assert_eq!(Order.arrange(&Present).strip(), vec![0, 1, 2]);
		assert!(Order.reorder(&Present, 0, Dest::Strip, 2));
		assert!(!Order.reorder(&Present, 0, Dest::Strip, 2));
		assert!(!Order.reorder(&Present, 0, Dest::Strip, 99), "past the end is the end");
		assert!(!Order.reorder(&Present, 9, Dest::Strip, 0), "no such icon");

	}

	#[test]
	fn an_icon_moved_to_the_overflow_is_hidden_and_one_moved_out_is_shown() {

		let mut Order = TrayOrder::new();
		let Present = vec![g(1), g(2), g(3)];
		show_all(&mut Order, &Present);
		assert!(Order.reorder(&Present, 1, Dest::Hidden, usize::MAX));
		let a = Order.arrange(&Present);
		assert_eq!(a.strip(), vec![0, 2]);
		assert_eq!(a.hidden_list(), vec![1]);
		assert!(a.hidden[1]);
		assert!(Order.reorder(&Present, 1, Dest::Strip, 0));
		let a = Order.arrange(&Present);
		assert_eq!(a.strip(), vec![1, 0, 2]);
		assert!(a.hidden_list().is_empty());
		assert!(Order.hidden.is_empty());

	}

	#[test]
	fn the_overflow_keeps_its_own_order() {

		let mut Order = TrayOrder::new();
		let Present = vec![g(1), g(2), g(3), g(4)];
		show_all(&mut Order, &Present);
		Order.reorder(&Present, 0, Dest::Hidden, usize::MAX);
		Order.reorder(&Present, 2, Dest::Hidden, usize::MAX);
		Order.reorder(&Present, 3, Dest::Hidden, 0);
		assert_eq!(Order.arrange(&Present).hidden_list(), vec![3, 0, 2]);
		assert_eq!(Order.arrange(&Present).strip(), vec![1]);

	}

	#[test]
	fn an_icon_that_is_not_there_keeps_its_place_and_its_hiding() {

		let mut Order = TrayOrder::new();
		let All = vec![g(1), g(2), g(3)];
		show_all(&mut Order, &All);
		Order.reorder(&All, 1, Dest::Hidden, usize::MAX);
		Order.reorder(&All, 2, Dest::Strip, 0);
		let some = vec![g(1), g(3)];
		assert_eq!(Order.arrange(&some).strip(), vec![1, 0]);
		Order.reorder(&some, 0, Dest::Strip, 0);
		assert!(Order.order.contains(&g(2)));
		let Back = Order.arrange(&All);
		assert!(Back.hidden[1]);
		assert_eq!(Back.hidden_list(), vec![1]);
		assert_eq!(Back.strip(), vec![0, 2]);

	}

	#[test]
	fn the_tip_text_plays_no_part() {

		let mut Order = TrayOrder::new();
		let Present = vec![p("Mail", 1), p("Mail", 2)];
		show_all(&mut Order, &Present);
		Order.reorder(&Present, 1, Dest::Strip, 0);
		assert_eq!(Order.arrange(&Present).strip(), vec![1, 0]);
		let Again = vec![p("Mail", 1), p("Mail", 2)];
		assert_eq!(Order.arrange(&Again).strip(), vec![1, 0]);

	}

	#[test]
	fn the_list_is_kept_to_its_size_and_the_icons_that_are_there_stay() {

		let mut Order = TrayOrder::new();
		let Many: Vec<StableId> = (0..(MAX_REMEMBERED as u32 + 40)).map(|I| p("App", I)).collect();
		for I in 0..Many.len() {
			Order.reorder(&Many, I, Dest::Strip, I);
		}
		assert!(Order.order.len() >= MAX_REMEMBERED);
		let Few: Vec<StableId> = Many.iter().take(5).cloned().collect();
		Order.reorder(&Few, 0, Dest::Hidden, 0);
		assert!(Order.order.len() <= MAX_REMEMBERED);
		for F in &Few {
			assert!(Order.order.contains(F), "an icon that is there is never trimmed");
		}

	}

	#[test]
	fn the_file_round_trips_and_is_tolerant() {

		let mut Order = TrayOrder::new();
		let Present = vec![g(1), p("Mail", 4), g(3)];
		Order.reorder(&Present, 2, Dest::Strip, 0);
		Order.reorder(&Present, 1, Dest::Hidden, usize::MAX);
		let Text = Order.to_json();
		assert!(Text.contains("\"version\": 1"));
		assert_eq!(TrayOrder::parse(&Text), Some(Order.clone()));
		let Messy = r#"{"version":1,"order":["guid:{00000003-0000-4000-8000-000000000001}","tip:hello","guid:{00000003-0000-4000-8000-000000000001}"],"hidden":["exe:c:\\a.exe|1","???"]}"#;
		let T = TrayOrder::parse(Messy).unwrap();
		assert_eq!(T.order, vec![g(3), StableId::from_program("c:\\a.exe", 1)]);
		assert_eq!(T.hidden, vec![StableId::from_program("c:\\a.exe", 1)]);
		assert_eq!(T.shown, vec![g(3)], "an old file: what was in the order and not hidden was on the strip");
		assert_eq!(TrayOrder::parse("{}"), Some(TrayOrder::new()));
		assert_eq!(TrayOrder::parse("{\"version\":2,\"order\":[]}"), None);
		assert_eq!(TrayOrder::parse("not json"), None);
		assert_eq!(TrayOrder::parse(""), None);

	}

	fn tmp(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-trayorder-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn the_file_is_written_whole_and_read_back_and_a_missing_one_is_absent() {

		let Dir = tmp("save");
		let path = Dir.join(FILE);
		assert_eq!(load_checked(&path), Loaded::Absent);
		let mut Order = TrayOrder::new();
		let Present = vec![g(1), g(2)];
		Order.reorder(&Present, 1, Dest::Strip, 0);
		save(&path, &Order).unwrap();
		assert_eq!(load_checked(&path), Loaded::Found(Order.clone()));
		let Left: Vec<_> = std::fs::read_dir(&Dir).unwrap().filter_map(|E| E.ok()).map(|E| E.file_name().to_string_lossy().into_owned()).collect();
		assert_eq!(Left, vec![FILE.to_string()]);
		Order.reorder(&Present, 0, Dest::Hidden, 0);
		save(&path, &Order).unwrap();
		assert_eq!(load_checked(&path), Loaded::Found(Order));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_file_that_cannot_be_read_is_set_aside_and_never_written_over() {

		let Dir = tmp("aside");
		let path = Dir.join(FILE);
		std::fs::write(&path, "{ half written").unwrap();
		assert_eq!(load_checked(&path), Loaded::Unreadable);
		let Moved = set_aside(&path).unwrap();
		assert!(!path.exists());
		assert_eq!(std::fs::read_to_string(&Moved).unwrap(), "{ half written");
		std::fs::write(&path, "again").unwrap();
		let Second = set_aside(&path).unwrap();
		assert_ne!(Moved, Second);
		assert_eq!(std::fs::read_to_string(&Moved).unwrap(), "{ half written");
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
