use std::collections::HashMap;

use crate::panecompare::{self, ContentChecks, ContentPair, Item, Mark, name_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
	Left,
	Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeItem {
	pub name: String,
	pub dir: bool,
	pub size: u64,
	pub modified_ms: i64,
	pub link: bool,
}

pub trait TreeSource {
	fn list(&mut self, Side: Side, Rel: &str) -> std::io::Result<Vec<TreeItem>>;

	fn same_content(&mut self, _left: &str, _right: &str, _pair: &ContentPair) -> std::io::Result<Option<bool>> {
		Ok(Some(true))
	}
}

pub const MAX_DEPTH: usize = 256;

pub const MAX_REPORTED: usize = 50;

#[derive(Clone, Copy, Debug)]
pub struct Options {
	pub contents: bool,
	pub max_depth: usize,
}

impl Default for Options {
	fn default() -> Self {
		Options { contents: false, max_depth: MAX_DEPTH }
	}
}

#[derive(Clone, Copy, Debug)]
pub struct Found<'a> {
	pub key: &'a str,
	pub left: Option<&'a str>,
	pub right: Option<&'a str>,
	pub left_mark: Option<Mark>,
	pub right_mark: Option<Mark>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreadable {
	pub side: Option<Side>,
	pub path: String,
	pub error: String,
}

#[derive(Clone, Debug, Default)]
pub struct Outcome {
	pub differs: bool,
	pub folders_listed: u64,
	pub items_seen: u64,
	pub files_read: u64,
	pub unreadable: Vec<Unreadable>,
	pub unreadable_count: usize,
	pub links_not_entered: usize,
	pub too_deep: usize,
	pub peak_pending: usize,
	pub cancelled: bool,
}

impl Outcome {
	pub fn complete(&self) -> bool {
		!self.cancelled && self.unreadable_count == 0 && self.too_deep == 0
	}

	fn unreadable(&mut self, Side: Option<Side>, Path: &str, Error: std::io::Error) {

		self.unreadable_count += 1;
		if self.unreadable.len() < MAX_REPORTED {
			self.unreadable.push(Unreadable { side: Side, path: Path.to_string(), error: Error.to_string() });
		}

	}
}

struct Child {
	left: String,
	right: String,
	key: String,
}

struct Frame {
	left: String,
	right: String,
	key: String,
	pending: Vec<Child>,
	differs: bool,
}

fn join(Parent: &str, Name: &str) -> String {
	if Parent.is_empty() { Name.to_string() } else { format!("{Parent}\\{Name}") }
}

pub fn child_key(Parent: &str, Name: &str) -> String {
	join(Parent, &name_key(Name))
}

pub fn key_under(Root: &std::path::Path, Dir: &std::path::Path) -> Option<String> {

	let Rest = Dir.strip_prefix(Root).ok()?;
	let mut Key = String::new();
	for C in Rest.components() {
		let std::path::Component::Normal(Name) = C else { return None };
		Key = child_key(&Key, &Name.to_string_lossy());
	}
	Some(Key)

}

pub fn walk(Source: &mut dyn TreeSource, Opts: &Options, Cancelled: &dyn Fn() -> bool, Found: &mut dyn FnMut(&Found)) -> Outcome {

	let mut Out = Outcome::default();
	let mut Stack: Vec<Frame> = Vec::new();
	let mut PendingNow = 0usize;
	if let Some(Root) = level(Source, Opts, Cancelled, String::new(), String::new(), String::new(), &mut Out, Found) {
		PendingNow += Root.pending.len();
		Out.peak_pending = PendingNow;
		Stack.push(Root);
	}
	loop {
		let Depth = Stack.len();
		let Some(Top) = Stack.last_mut() else { break };
		let Next = if Out.cancelled { None } else { Top.pending.pop() };
		if let Some(Child) = Next {
			PendingNow -= 1;
			if Depth > Opts.max_depth {
				Out.too_deep += 1;
				continue;
			}
			let (Left, Right, Key) = (join(&Top.left, &Child.left), join(&Top.right, &Child.right), join(&Top.key, &Child.key));
			if let Some(Frame) = level(Source, Opts, Cancelled, Left, Right, Key, &mut Out, Found) {
				PendingNow += Frame.pending.len();
				Out.peak_pending = Out.peak_pending.max(PendingNow);
				Stack.push(Frame);
			}
			continue;
		}
		let Done = Stack.pop().expect("the top frame is there");
		PendingNow -= Done.pending.len();
		match Stack.last_mut() {
			Some(Parent) => {
				if Done.differs {
					Parent.differs = true;
					let mark = Some(Mark::DiffersInside);
					Found(&Found { key: &Done.key, left: Some(&Done.left), right: Some(&Done.right), left_mark: mark, right_mark: mark });
				}
			}
			None => Out.differs = Done.differs,
		}
	}
	Out

}

fn as_item(t: &TreeItem) -> Item<'_> {
	Item { name: &t.name, dir: t.dir, size: t.size, modified_ms: t.modified_ms }
}

fn list_side(Source: &mut dyn TreeSource, Side: Side, Rel: &str, Out: &mut Outcome) -> Option<Vec<TreeItem>> {

	Out.folders_listed += 1;
	match Source.list(Side, Rel) {
		Ok(Items) => {
			Out.items_seen += Items.len() as u64;
			Some(Items)
		}
		Err(E) => {
			Out.unreadable(Some(Side), Rel, E);
			None
		}
	}

}

#[allow(clippy::too_many_arguments)]
fn level(
	Source: &mut dyn TreeSource,
	Opts: &Options,
	Cancelled: &dyn Fn() -> bool,
	LeftRel: String,
	RightRel: String,
	Key: String,
	Out: &mut Outcome,
	Found: &mut dyn FnMut(&Found),
) -> Option<Frame> {

	if Cancelled() {
		Out.cancelled = true;
		return None;
	}
	let L = list_side(Source, Side::Left, &LeftRel, Out)?;
	let R = list_side(Source, Side::Right, &RightRel, Out)?;
	let (Li, Ri): (Vec<Item>, Vec<Item>) = (L.iter().map(as_item).collect(), R.iter().map(as_item).collect());
	let mut Checks = ContentChecks::new();
	if Opts.contents {
		for Pair in panecompare::content_pairs(&Li, &Ri, &ContentChecks::new()) {
			if Cancelled() {
				Out.cancelled = true;
				break;
			}
			let Left = join(&LeftRel, &Pair.left_name);
			match Source.same_content(&Left, &join(&RightRel, &Pair.right_name), &Pair) {
				Ok(Some(Same)) => {
					Out.files_read += 1;
					Checks.insert(Pair.key.clone(), Pair.checked(Same));
				}
				Ok(None) => {
					Out.cancelled = true;
					break;
				}
				Err(E) => Out.unreadable(None, &Left, E),
			}
		}
	}
	let C = panecompare::compare(&Li, &Ri, &Checks);
	let mut Frame = Frame { differs: C.left.summary.total() + C.right.summary.total() > 0, pending: Vec::new(), left: LeftRel, right: RightRel, key: Key };
	let RightByKey: HashMap<String, &TreeItem> = R.iter().map(|t| (name_key(&t.name), t)).collect();
	for t in &L {
		let K = name_key(&t.name);
		let Other = RightByKey.get(&K).copied();
		let (Lm, Rm) = (C.left.by_key.get(&K).copied(), C.right.by_key.get(&K).copied());
		if Lm.is_some() || Rm.is_some() {
			let Right = Other.map(|O| join(&Frame.right, &O.name));
			Found(&Found { key: &join(&Frame.key, &K), left: Some(&join(&Frame.left, &t.name)), right: Right.as_deref(), left_mark: Lm, right_mark: Rm });
		} else if let Some(O) = Other.filter(|O| t.dir && O.dir) {
			if t.link || O.link {
				Out.links_not_entered += 1;
			} else {
				Frame.pending.push(Child { left: t.name.clone(), right: O.name.clone(), key: K });
			}
		}
	}
	for t in &R {
		let K = name_key(&t.name);
		if C.right.by_key.get(&K) == Some(&Mark::Unique) {
			let Right = join(&Frame.right, &t.name);
			Found(&Found { key: &join(&Frame.key, &K), left: None, right: Some(&Right), left_mark: None, right_mark: Some(Mark::Unique) });
		}
	}
	Frame.pending.reverse();
	Some(Frame)

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::Cell;
	use std::collections::HashSet;

	const DIR: u64 = u64::MAX;
	const LINK: u64 = u64::MAX - 1;

	fn tree(Items: &[(&str, u64, i64)]) -> HashMap<String, Vec<TreeItem>> {

		let mut Map: HashMap<String, Vec<TreeItem>> = HashMap::new();
		Map.insert(String::new(), Vec::new());
		for &(Path, Size, Time) in Items {
			let Path = Path.trim_end_matches('\\');
			let Parts: Vec<&str> = Path.split('\\').collect();
			for I in 0..Parts.len() {
				let Parent = Parts[..I].join("\\");
				let Name = Parts[I];
				let Last = I + 1 == Parts.len();
				let Dir = !Last || Size == DIR || Size == LINK;
				let item = TreeItem {
					name: Name.to_string(),
					dir: Dir,
					size: if Dir { 0 } else { Size },
					modified_ms: if Last { Time } else { 1_700_000_000_000i64 },
					link: Last && Size == LINK,
				};
				let List = Map.entry(Parent).or_default();
				if !List.iter().any(|t| t.name == Name) {
					List.push(item);
				}
				if Dir && !(Last && Size == LINK) {
					Map.entry(Parts[..=I].join("\\")).or_default();
				}
			}
		}
		Map

	}

	#[derive(Default)]
	struct Mem {
		left: HashMap<String, Vec<TreeItem>>,
		right: HashMap<String, Vec<TreeItem>>,
		listed: Vec<(Side, String)>,
		denied: Vec<(Side, String)>,
		other_contents: HashSet<String>,
		reads: Cell<usize>,
	}

	impl Mem {
		fn new(Left: &[(&str, u64, i64)], Right: &[(&str, u64, i64)]) -> Self {
			Mem { left: tree(Left), right: tree(Right), ..Default::default() }
		}
	}

	impl TreeSource for Mem {
		fn list(&mut self, Side: Side, Rel: &str) -> std::io::Result<Vec<TreeItem>> {

			self.listed.push((Side, Rel.to_string()));
			if self.denied.contains(&(Side, Rel.to_string())) {
				return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"));
			}
			let Map = if Side == Side::Left { &self.left } else { &self.right };
			Map.get(Rel).cloned().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("no folder {Rel}")))

		}

		fn same_content(&mut self, Left: &str, _right: &str, _pair: &ContentPair) -> std::io::Result<Option<bool>> {

			self.reads.set(self.reads.get() + 1);
			Ok(Some(!self.other_contents.contains(Left)))

		}
	}

	type Row = (String, Option<String>, Option<String>, Option<Mark>, Option<Mark>);

	fn run(Src: &mut dyn TreeSource, Opts: &Options, Cancelled: &dyn Fn() -> bool) -> (Vec<Row>, Outcome) {

		let mut Rows: Vec<Row> = Vec::new();
		let Out = walk(Src, Opts, Cancelled, &mut |F| {
			Rows.push((F.key.to_string(), F.left.map(str::to_string), F.right.map(str::to_string), F.left_mark, F.right_mark))
		});
		Rows.sort_by(|A, B| A.0.cmp(&B.0));
		(Rows, Out)

	}

	fn find<'a>(Rows: &'a [Row], Key: &str) -> Option<&'a Row> {
		Rows.iter().find(|R| R.0 == Key)
	}

	fn marks(Rows: &[Row], Key: &str) -> (Option<Mark>, Option<Mark>) {
		find(Rows, Key).map_or((None, None), |R| (R.3, R.4))
	}

	const NEVER: &dyn Fn() -> bool = &|| false;

	#[test]
	fn equal_trees_have_nothing_to_show() {

		let Items = [("a\\b\\c.txt", 5, 1_700_000_000_000i64), ("a\\d.txt", 7, 1_700_000_000_000i64), ("e\\", DIR, 1_700_000_000_000i64), ("f.txt", 1, 1_700_000_000_000i64)];
		let mut Src = Mem::new(&Items, &Items);
		let (Rows, Out) = run(&mut Src, &Options::default(), NEVER);
		assert!(Rows.is_empty(), "{Rows:?}");
		assert!(!Out.differs);
		assert!(Out.complete());
		assert_eq!(Out.folders_listed, 8);

	}

	#[test]
	fn what_one_side_lacks_deep_down_is_unique_and_its_folders_differ_inside() {

		let Left = [("a\\b\\only.txt", 5, 1_700_000_000_000i64), ("a\\b\\same.txt", 5, 1_700_000_000_000i64), ("a\\x.txt", 1, 1_700_000_000_000i64)];
		let Right = [("a\\b\\same.txt", 5, 1_700_000_000_000i64), ("a\\c\\deep\\y.txt", 1, 1_700_000_000_000i64), ("a\\x.txt", 1, 1_700_000_000_000i64)];
		let mut Src = Mem::new(&Left, &Right);
		let (Rows, Out) = run(&mut Src, &Options::default(), NEVER);
		assert_eq!(marks(&Rows, "a\\b\\only.txt"), (Some(Mark::Unique), None));
		assert_eq!(find(&Rows, "a\\b\\only.txt").unwrap().1.as_deref(), Some("a\\b\\only.txt"));
		assert_eq!(marks(&Rows, "a\\c"), (None, Some(Mark::Unique)));
		assert_eq!(marks(&Rows, "a\\b"), (Some(Mark::DiffersInside), Some(Mark::DiffersInside)));
		assert_eq!(marks(&Rows, "a"), (Some(Mark::DiffersInside), Some(Mark::DiffersInside)));
		assert_eq!(Rows.len(), 4, "{Rows:?}");
		assert!(Out.differs);
		assert!(!Src.listed.iter().any(|(_, p)| p.starts_with("a\\c")), "{:?}", Src.listed);

	}

	#[test]
	fn a_folder_that_differs_only_deep_inside_is_marked_all_the_way_up() {

		let mut Left = vec![("top\\mid\\low\\f.txt", 5, 1_700_000_000_000i64), ("top\\other\\g.txt", 1, 1_700_000_000_000i64), ("calm\\h.txt", 1, 1_700_000_000_000i64)];
		let mut Right = Left.clone();
		Left.push(("top\\mid\\low\\changed.txt", 5, 1_700_000_000_000i64 + 60_000));
		Right.push(("top\\mid\\low\\changed.txt", 5, 1_700_000_000_000i64));
		let mut Src = Mem::new(&Left, &Right);
		let (Rows, Out) = run(&mut Src, &Options::default(), NEVER);
		assert_eq!(marks(&Rows, "top\\mid\\low\\changed.txt"), (Some(Mark::Newer), Some(Mark::Older)));
		for Folder in ["top\\mid\\low", "top\\mid", "top"] {
			assert_eq!(marks(&Rows, Folder), (Some(Mark::DiffersInside), Some(Mark::DiffersInside)), "{Folder}");
		}
		assert!(find(&Rows, "top\\other").is_none());
		assert!(find(&Rows, "calm").is_none());
		assert_eq!(Rows.len(), 4);
		assert!(Out.differs && Out.complete());

	}

	#[test]
	fn a_file_against_a_folder_differs_in_kind_and_is_not_entered() {

		let Left = [("x", 5, 1_700_000_000_000i64)];
		let Right = [("x\\inside.txt", 5, 1_700_000_000_000i64)];
		let mut Src = Mem::new(&Left, &Right);
		let (Rows, _) = run(&mut Src, &Options::default(), NEVER);
		assert_eq!(marks(&Rows, "x"), (Some(Mark::KindDiffers), Some(Mark::KindDiffers)));
		assert_eq!(Rows.len(), 1);
		assert!(!Src.listed.iter().any(|(_, p)| p == "x"));

	}

	#[test]
	fn names_meet_whatever_their_case_and_each_side_is_listed_by_its_own_names() {

		let Left = [("Photos\\A.JPG", 5, 1_700_000_000_000i64), ("Docs\\x.txt", 1, 1_700_000_000_000i64)];
		let Right = [("photos\\a.jpg", 5, 1_700_000_000_000i64), ("docs\\X.TXT", 2, 1_700_000_000_000i64)];
		let mut Src = Mem::new(&Left, &Right);
		let (Rows, _) = run(&mut Src, &Options::default(), NEVER);
		assert!(find(&Rows, "photos").is_none(), "{Rows:?}");
		let X = find(&Rows, "docs\\x.txt").expect("the file that differs");
		assert_eq!((X.1.as_deref(), X.2.as_deref()), (Some("Docs\\x.txt"), Some("docs\\X.TXT")));
		assert_eq!((X.3, X.4), (Some(Mark::Differs), Some(Mark::Differs)));
		let Docs = find(&Rows, "docs").unwrap();
		assert_eq!((Docs.1.as_deref(), Docs.2.as_deref()), (Some("Docs"), Some("docs")));
		assert!(Src.listed.contains(&(Side::Left, "Photos".into())) && Src.listed.contains(&(Side::Right, "photos".into())));
		let mut Src = Mem::new(&[("d\\kır.txt", 1, 1_700_000_000_000i64)], &[("d\\kir.txt", 1, 1_700_000_000_000i64)]);
		let (Rows, _) = run(&mut Src, &Options::default(), NEVER);
		assert_eq!(marks(&Rows, "d\\kır.txt"), (Some(Mark::Unique), None));
		assert_eq!(marks(&Rows, "d\\kir.txt"), (None, Some(Mark::Unique)));

	}

	#[test]
	fn links_and_junctions_are_never_entered() {

		let Left = [("loop\\", LINK, 1_700_000_000_000i64), ("out\\", LINK, 1_700_000_000_000i64), ("a.txt", 1, 1_700_000_000_000i64)];
		let Right = [("loop\\", LINK, 1_700_000_000_000i64), ("out\\real.txt", 3, 1_700_000_000_000i64), ("a.txt", 1, 1_700_000_000_000i64)];
		let mut Src = Mem::new(&Left, &Right);
		let (Rows, Out) = run(&mut Src, &Options::default(), NEVER);
		assert!(Rows.is_empty(), "{Rows:?}");
		assert_eq!(Out.links_not_entered, 2);
		assert_eq!(Src.listed, vec![(Side::Left, String::new()), (Side::Right, String::new())]);

	}

	#[test]
	fn an_unreadable_folder_is_reported_and_the_rest_is_walked() {

		let Left = [("locked\\a.txt", 1, 1_700_000_000_000i64), ("open\\b.txt", 1, 1_700_000_000_000i64)];
		let Right = [("locked\\a.txt", 2, 1_700_000_000_000i64), ("open\\b.txt", 2, 1_700_000_000_000i64)];
		let mut Src = Mem::new(&Left, &Right);
		Src.denied.push((Side::Right, "locked".into()));
		let (Rows, Out) = run(&mut Src, &Options::default(), NEVER);
		assert_eq!(Out.unreadable_count, 1);
		assert_eq!(Out.unreadable[0].side, Some(Side::Right));
		assert_eq!(Out.unreadable[0].path, "locked");
		assert!(!Out.complete());
		assert!(find(&Rows, "locked").is_none());
		assert_eq!(marks(&Rows, "open"), (Some(Mark::DiffersInside), Some(Mark::DiffersInside)));
		let mut Src = Mem::new(&Left, &Right);
		Src.denied.push((Side::Left, String::new()));
		let (Rows, Out) = run(&mut Src, &Options::default(), NEVER);
		assert!(Rows.is_empty());
		assert_eq!(Out.unreadable_count, 1);
		assert!(!Out.differs);

	}

	#[test]
	fn a_cancelled_walk_stops_and_keeps_what_it_found() {

		let mut Left = Vec::new();
		let mut Right = Vec::new();
		let Names: Vec<String> = (0..20).map(|I| format!("d{I:02}\\f.txt")).collect();
		for N in &Names {
			Left.push((N.as_str(), 1, 1_700_000_000_000i64));
			Right.push((N.as_str(), 2, 1_700_000_000_000i64));
		}
		let mut Src = Mem::new(&Left, &Right);
		let Calls = Cell::new(0usize);
		let Cancel = || {
			Calls.set(Calls.get() + 1);
			Calls.get() > 3
		};
		let (Rows, Out) = run(&mut Src, &Options::default(), &Cancel);
		assert!(Out.cancelled && !Out.complete());
		assert_eq!(Src.listed.len(), 6);
		assert_eq!(Rows.iter().filter(|r| r.3 == Some(Mark::DiffersInside)).count(), 2, "{Rows:?}");
		assert_eq!(marks(&Rows, "d00"), (Some(Mark::DiffersInside), Some(Mark::DiffersInside)));
		assert_eq!(marks(&Rows, "d00\\f.txt"), (Some(Mark::Differs), Some(Mark::Differs)));

	}

	#[test]
	fn contents_are_read_only_when_asked_and_mark_the_folders_above() {

		let Items = [("a\\b\\same.bin", 9, 1_700_000_000_000i64), ("a\\b\\other.bin", 9, 1_700_000_000_000i64), ("a\\b\\empty.bin", 0, 1_700_000_000_000i64), ("c.bin", 3, 1_700_000_000_000i64)];
		let mut Src = Mem::new(&Items, &Items);
		Src.other_contents.insert("a\\b\\other.bin".into());
		let (Rows, Out) = run(&mut Src, &Options::default(), NEVER);
		assert!(Rows.is_empty());
		assert_eq!(Src.reads.get(), 0, "nothing is read unless asked");
		assert_eq!(Out.files_read, 0);
		let (Rows, Out) = run(&mut Src, &Options { contents: true, ..Options::default() }, NEVER);
		assert_eq!(marks(&Rows, "a\\b\\other.bin"), (Some(Mark::ContentDiffers), Some(Mark::ContentDiffers)));
		assert_eq!(marks(&Rows, "a"), (Some(Mark::DiffersInside), Some(Mark::DiffersInside)));
		assert!(find(&Rows, "a\\b\\same.bin").is_none());
		assert_eq!(Out.files_read, 3);

	}

	#[test]
	fn folders_too_deep_are_left_out_and_counted() {

		let Left = [("a\\b\\c\\d\\f.txt", 1, 1_700_000_000_000i64)];
		let Right = [("a\\b\\c\\d\\f.txt", 2, 1_700_000_000_000i64)];
		let mut Src = Mem::new(&Left, &Right);
		let (Rows, Out) = run(&mut Src, &Options { max_depth: 2, ..Options::default() }, NEVER);
		assert_eq!(Out.too_deep, 1);
		assert!(Rows.is_empty(), "{Rows:?}");
		assert!(!Out.complete());

	}

	#[test]
	fn keys_of_folders_under_a_root() {

		let Root = std::path::Path::new("base");
		assert_eq!(key_under(Root, Root).as_deref(), Some(""));
		assert_eq!(key_under(Root, &Root.join("Photos").join("İz")).as_deref(), Some("photos\\i\u{307}z"));
		assert_eq!(key_under(Root, std::path::Path::new("elsewhere")), None);
		assert_eq!(child_key("photos", "A.JPG"), "photos\\a.jpg");
		assert_eq!(child_key("", "A.JPG"), "a.jpg");

	}

	struct Big {
		listed: HashMap<(Side, String), usize>,
	}

	impl TreeSource for Big {
		fn list(&mut self, Side: Side, Rel: &str) -> std::io::Result<Vec<TreeItem>> {

			*self.listed.entry((Side, Rel.to_string())).or_default() += 1;
			let Depth = if Rel.is_empty() { 0 } else { Rel.matches('\\').count() + 1 };
			let Dir = |Name: String| TreeItem { name: Name, dir: true, size: 0, modified_ms: 1_700_000_000_000i64, link: false };
			Ok(match Depth {
				0 => (0..100).map(|I| Dir(format!("d{I:03}"))).collect(),
				1 => (0..10).map(|I| Dir(format!("s{I}"))).collect(),
				_ => (0..100)
					.map(|I| {
						let Odd = Side == Side::Right && Rel == "d042\\s7" && I == 13;
						TreeItem { name: format!("f{I:02}"), dir: false, size: if Odd { 11 } else { 10 }, modified_ms: 1_700_000_000_000i64, link: false }
					})
					.collect(),
			})

		}
	}

	#[test]
	fn a_hundred_thousand_files_are_walked_once_with_little_held() {

		let mut Src = Big { listed: HashMap::new() };
		let (Rows, Out) = run(&mut Src, &Options::default(), NEVER);
		assert_eq!(marks(&Rows, "d042\\s7\\f13"), (Some(Mark::Differs), Some(Mark::Differs)));
		assert_eq!(marks(&Rows, "d042\\s7"), (Some(Mark::DiffersInside), Some(Mark::DiffersInside)));
		assert_eq!(marks(&Rows, "d042"), (Some(Mark::DiffersInside), Some(Mark::DiffersInside)));
		assert_eq!(Rows.len(), 3);
		assert_eq!(Out.folders_listed, 2 * (1 + 100 + 1_000));
		assert!(Src.listed.values().all(|&n| n == 1));
		assert_eq!(Src.listed.len(), 2 * 1_101);
		assert_eq!(Out.items_seen, 2 * (100 + 1_000 + 100_000));
		assert!(Out.peak_pending <= 100 + 10, "{}", Out.peak_pending);
		assert!(Out.complete());

	}
}
