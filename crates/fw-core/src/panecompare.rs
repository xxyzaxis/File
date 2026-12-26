use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

pub const TIME_SLACK_MS: i64 = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
	Unique,
	Newer,
	Older,
	Differs,
	KindDiffers,
	ContentDiffers,
	DiffersInside,
}

impl Mark {
	pub fn worth_copying(self) -> bool {
		!matches!(self, Mark::Older | Mark::KindDiffers | Mark::DiffersInside)
	}
}

#[derive(Clone, Copy, Debug)]
pub struct Item<'a> {
	pub name: &'a str,
	pub dir: bool,
	pub size: u64,
	pub modified_ms: i64,
}

impl<'a> Item<'a> {
	pub fn of(E: &'a crate::Entry) -> Self {
		Item { name: &E.name, dir: E.is_dir(), size: E.size, modified_ms: E.modified_ms }
	}
}

pub fn name_key(Name: &str) -> String {

	if Name.is_ascii() {
		return Name.to_ascii_lowercase();
	}
	Name.chars().flat_map(char::to_lowercase).collect()

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentCheck {
	pub size: u64,
	pub left_ms: i64,
	pub right_ms: i64,
	pub same: bool,
}

pub type ContentChecks = HashMap<String, ContentCheck>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
	pub unique: usize,
	pub newer: usize,
	pub older: usize,
	pub differs: usize,
}

impl Summary {
	pub fn total(&self) -> usize {
		self.unique + self.newer + self.older + self.differs
	}
}

#[derive(Clone, Debug, Default)]
pub struct Marks {
	pub by_key: HashMap<String, Mark>,
	pub summary: Summary,
}

impl Marks {
	pub fn get(&self, Name: &str) -> Option<Mark> {
		self.by_key.get(&name_key(Name)).copied()
	}
}

#[derive(Clone, Debug, Default)]
pub struct Comparison {
	pub left: Marks,
	pub right: Marks,
}

pub fn compare(Left: &[Item], Right: &[Item], Checks: &ContentChecks) -> Comparison {
	compare_with_inside(Left, Right, Checks, &|_| false)
}

pub fn compare_with_inside(Left: &[Item], Right: &[Item], Checks: &ContentChecks, Inside: &dyn Fn(&str) -> bool) -> Comparison {

	let RightByKey: HashMap<String, &Item> = Right.iter().map(|I| (name_key(I.name), I)).collect();
	let mut Out = Comparison::default();
	let mut Matched: std::collections::HashSet<&str> = std::collections::HashSet::new();
	for L in Left {
		let Key = name_key(L.name);
		let Some(R) = RightByKey.get(&Key) else {
			Out.left.add(Key, Mark::Unique);
			continue;
		};
		Matched.insert(R.name);
		let Marks = match pair_marks(L, R, Checks.get(&Key)) {
			None if L.dir && R.dir && Inside(&Key) => Some((Mark::DiffersInside, Mark::DiffersInside)),
			M => M,
		};
		if let Some((Lm, Rm)) = Marks {
			Out.left.add(Key.clone(), Lm);
			Out.right.add(Key, Rm);
		}
	}
	for R in Right {
		if !Matched.contains(R.name) {
			Out.right.add(name_key(R.name), Mark::Unique);
		}
	}
	Out

}

impl Marks {
	fn add(&mut self, Key: String, Mark: Mark) {

		match Mark {
			Mark::Unique => self.summary.unique += 1,
			Mark::Newer => self.summary.newer += 1,
			Mark::Older => self.summary.older += 1,
			Mark::Differs | Mark::KindDiffers | Mark::ContentDiffers | Mark::DiffersInside => self.summary.differs += 1,
		}
		self.by_key.insert(Key, Mark);

	}
}

fn pair_marks(L: &Item, R: &Item, Check: Option<&ContentCheck>) -> Option<(Mark, Mark)> {

	match (L.dir, R.dir) {
		(true, true) => return None,
		(true, false) | (false, true) => return Some((Mark::KindDiffers, Mark::KindDiffers)),
		(false, false) => {}
	}
	if L.modified_ms != 0 && R.modified_ms != 0 {
		let Gap = L.modified_ms - R.modified_ms;
		if Gap > TIME_SLACK_MS {
			return Some((Mark::Newer, Mark::Older));
		}
		if Gap < -TIME_SLACK_MS {
			return Some((Mark::Older, Mark::Newer));
		}
	}
	if L.size != R.size {
		return Some((Mark::Differs, Mark::Differs));
	}
	match Check {
		Some(C) if C.size == L.size && C.left_ms == L.modified_ms && C.right_ms == R.modified_ms && !C.same => Some((Mark::ContentDiffers, Mark::ContentDiffers)),
		_ => None,
	}

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentPair {
	pub key: String,
	pub left_name: String,
	pub right_name: String,
	pub size: u64,
	pub left_ms: i64,
	pub right_ms: i64,
}

impl ContentPair {
	pub fn checked(&self, Same: bool) -> ContentCheck {
		ContentCheck { size: self.size, left_ms: self.left_ms, right_ms: self.right_ms, same: Same }
	}
}

pub fn content_pairs(Left: &[Item], Right: &[Item], Checks: &ContentChecks) -> Vec<ContentPair> {

	let RightByKey: HashMap<String, &Item> = Right.iter().map(|I| (name_key(I.name), I)).collect();
	Left.iter()
		.filter(|L| !L.dir && L.size > 0)
		.filter_map(|L| {
			let Key = name_key(L.name);
			let R = RightByKey.get(&Key)?;
			if R.dir || pair_marks(L, R, None).is_some() {
				return None;
			}
			let Pair = ContentPair { key: Key, left_name: L.name.to_string(), right_name: R.name.to_string(), size: L.size, left_ms: L.modified_ms, right_ms: R.modified_ms };
			match Checks.get(&Pair.key) {
				Some(C) if *C == Pair.checked(C.same) => None,
				_ => Some(Pair),
			}
		})
		.collect()

}

pub fn same_reader(A: &mut dyn Read, B: &mut dyn Read, Progress: &mut dyn FnMut(u64), Cancelled: &dyn Fn() -> bool) -> std::io::Result<Option<bool>> {

	const CHUNK: usize = 1 << 20;
	let mut X = vec![0u8; CHUNK];
	let mut Y = vec![0u8; CHUNK];
	loop {
		if Cancelled() {
			return Ok(None);
		}
		let N = fill(A, &mut X)?;
		let M = fill(B, &mut Y)?;
		if N != M || X[..N] != Y[..M] {
			return Ok(Some(false));
		}
		if N == 0 {
			return Ok(Some(true));
		}
		Progress(N as u64);
	}

}

fn fill(R: &mut dyn Read, Buf: &mut [u8]) -> std::io::Result<usize> {

	let mut N = 0;
	while N < Buf.len() {
		match R.read(&mut Buf[N..]) {
			Ok(0) => break,
			Ok(K) => N += K,
			Err(E) if E.kind() == std::io::ErrorKind::Interrupted => {}
			Err(E) => return Err(E),
		}
	}
	Ok(N)

}

pub fn same_content(A: &Path, B: &Path, Progress: &mut dyn FnMut(u64), Cancelled: &dyn Fn() -> bool) -> std::io::Result<Option<bool>> {

	let mut Fa = std::fs::File::open(A)?;
	let mut Fb = std::fs::File::open(B)?;
	if Fa.metadata()?.len() != Fb.metadata()?.len() {
		return Ok(Some(false));
	}
	same_reader(&mut Fa, &mut Fb, Progress, Cancelled)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn file(Name: &str, Size: u64, ModifiedMs: i64) -> Item<'_> {
		Item { name: Name, dir: false, size: Size, modified_ms: ModifiedMs }
	}

	fn dir(Name: &str) -> Item<'_> {
		Item { name: Name, dir: true, size: 0, modified_ms: 1_000_000 }
	}

	#[test]
	fn what_one_side_lacks_is_unique_on_the_other() {

		let Left = [file("a.txt", 1, 1_700_000_000_000i64), dir("photos")];
		let Right = [file("b.txt", 1, 1_700_000_000_000i64)];
		let C = compare(&Left, &Right, &ContentChecks::new());
		assert_eq!(C.left.get("a.txt"), Some(Mark::Unique));
		assert_eq!(C.left.get("photos"), Some(Mark::Unique));
		assert_eq!(C.right.get("b.txt"), Some(Mark::Unique));
		assert_eq!(C.left.summary, Summary { unique: 2, ..Summary::default() });
		assert_eq!(C.right.summary, Summary { unique: 1, ..Summary::default() });

	}

	#[test]
	fn the_newer_file_is_newer_and_the_other_older() {

		let C = compare(&[file("a.txt", 1, 1_700_000_000_000i64 + 60_000)], &[file("a.txt", 1, 1_700_000_000_000i64)], &ContentChecks::new());
		assert_eq!(C.left.get("a.txt"), Some(Mark::Newer));
		assert_eq!(C.right.get("a.txt"), Some(Mark::Older));
		assert!(Mark::Newer.worth_copying());
		assert!(!Mark::Older.worth_copying());

	}

	#[test]
	fn times_two_seconds_apart_are_the_same_time() {

		let C = compare(&[file("a.txt", 5, 1_700_000_000_000i64 + 1_999)], &[file("a.txt", 5, 1_700_000_000_000i64)], &ContentChecks::new());
		assert_eq!(C.left.summary.total(), 0);
		assert_eq!(C.right.summary.total(), 0);
		let C = compare(&[file("a.txt", 5, 1_700_000_000_000i64)], &[file("a.txt", 5, 1_700_000_000_000i64 + 2_001)], &ContentChecks::new());
		assert_eq!(C.left.get("a.txt"), Some(Mark::Older));

	}

	#[test]
	fn same_time_and_another_size_differ_on_both_sides() {

		let C = compare(&[file("a.txt", 5, 1_700_000_000_000i64)], &[file("a.txt", 6, 1_700_000_000_000i64)], &ContentChecks::new());
		assert_eq!(C.left.get("a.txt"), Some(Mark::Differs));
		assert_eq!(C.right.get("a.txt"), Some(Mark::Differs));

	}

	#[test]
	fn a_file_against_a_folder_differs_in_kind_and_two_folders_are_equal() {

		let C = compare(&[file("x", 5, 1_700_000_000_000i64), dir("d")], &[dir("x"), dir("d")], &ContentChecks::new());
		assert_eq!(C.left.get("x"), Some(Mark::KindDiffers));
		assert_eq!(C.right.get("x"), Some(Mark::KindDiffers));
		assert_eq!(C.left.get("d"), None);
		assert_eq!(C.left.summary.differs, 1);
		assert!(!Mark::KindDiffers.worth_copying());
		assert!(Mark::Differs.worth_copying());

	}

	#[test]
	fn a_folder_known_to_differ_inside_is_marked_on_both_sides() {

		let Left = [dir("same"), dir("Changed"), file("x", 1, 1_700_000_000_000i64)];
		let Right = [dir("same"), dir("changed"), dir("x")];
		let C = compare_with_inside(&Left, &Right, &ContentChecks::new(), &|K| K == "changed" || K == "x");
		assert_eq!(C.left.get("Changed"), Some(Mark::DiffersInside));
		assert_eq!(C.right.get("changed"), Some(Mark::DiffersInside));
		assert_eq!(C.left.get("same"), None);
		assert_eq!(C.left.get("x"), Some(Mark::KindDiffers));
		assert_eq!(C.left.summary.differs, 2);
		assert!(!Mark::DiffersInside.worth_copying());

	}

	#[test]
	fn an_unknown_time_compares_by_size_only() {

		let C = compare(&[file("a.txt", 5, 0)], &[file("a.txt", 5, 1_700_000_000_000i64)], &ContentChecks::new());
		assert_eq!(C.left.summary.total(), 0);
		let C = compare(&[file("a.txt", 5, 0)], &[file("a.txt", 7, 1_700_000_000_000i64)], &ContentChecks::new());
		assert_eq!(C.left.get("a.txt"), Some(Mark::Differs));

	}

	#[test]
	fn names_meet_whatever_their_case() {

		let C = compare(&[file("Résumé.PDF", 5, 1_700_000_000_000i64)], &[file("rÉsumÉ.pdf", 5, 1_700_000_000_000i64)], &ContentChecks::new());
		assert_eq!(C.left.summary.total(), 0, "{:?}", C.left);
		assert_eq!(C.right.summary.total(), 0, "{:?}", C.right);

	}

	#[test]
	fn a_composed_and_a_decomposed_name_are_two_files() {

		let C = compare(&[file("résumé.pdf", 5, 1_700_000_000_000i64)], &[file("re\u{301}sume\u{301}.pdf", 5, 1_700_000_000_000i64)], &ContentChecks::new());
		assert_eq!(C.left.get("résumé.pdf"), Some(Mark::Unique));
		assert_eq!(C.right.get("re\u{301}sume\u{301}.pdf"), Some(Mark::Unique));

	}

	#[test]
	fn dotless_i_is_another_letter() {

		let C = compare(&[file("kır.txt", 5, 1_700_000_000_000i64)], &[file("kir.txt", 5, 1_700_000_000_000i64)], &ContentChecks::new());
		assert_eq!(C.left.get("kır.txt"), Some(Mark::Unique));
		assert_eq!(C.right.get("kir.txt"), Some(Mark::Unique));

	}

	#[test]
	fn a_contents_check_marks_files_that_differ_until_one_changes() {

		let Left = [file("a.bin", 5, 1_700_000_000_000i64), file("b.bin", 5, 1_700_000_000_000i64)];
		let Right = [file("a.bin", 5, 1_700_000_000_000i64), file("b.bin", 5, 1_700_000_000_000i64)];
		let Pairs = content_pairs(&Left, &Right, &ContentChecks::new());
		assert_eq!(Pairs.len(), 2);
		let mut Checks = ContentChecks::new();
		Checks.insert(Pairs[0].key.clone(), Pairs[0].checked(false));
		Checks.insert(Pairs[1].key.clone(), Pairs[1].checked(true));
		let C = compare(&Left, &Right, &Checks);
		assert_eq!(C.left.get("a.bin"), Some(Mark::ContentDiffers));
		assert_eq!(C.right.get("a.bin"), Some(Mark::ContentDiffers));
		assert_eq!(C.left.get("b.bin"), None);
		assert_eq!(C.left.summary.differs, 1);
		assert!(content_pairs(&Left, &Right, &Checks).is_empty());
		let Left = [file("a.bin", 5, 1_700_000_000_000i64 + 1_000), file("b.bin", 5, 1_700_000_000_000i64)];
		assert_eq!(compare(&Left, &Right, &Checks).left.get("a.bin"), None);
		assert_eq!(content_pairs(&Left, &Right, &Checks).len(), 1);

	}

	#[test]
	fn only_files_nothing_else_tells_apart_are_read() {

		let Left = [file("newer", 5, 1_700_000_000_000i64 + 60_000), file("size", 5, 1_700_000_000_000i64), file("empty", 0, 1_700_000_000_000i64), dir("d"), file("alone", 5, 1_700_000_000_000i64), file("same", 9, 1_700_000_000_000i64)];
		let Right = [file("newer", 5, 1_700_000_000_000i64), file("size", 6, 1_700_000_000_000i64), file("empty", 0, 1_700_000_000_000i64), dir("d"), file("same", 9, 1_700_000_000_000i64)];
		let Pairs = content_pairs(&Left, &Right, &ContentChecks::new());
		assert_eq!(Pairs.iter().map(|p| p.left_name.as_str()).collect::<Vec<_>>(), ["same"]);

	}

	#[test]
	fn readers_compare_by_their_bytes_across_chunks() {

		let Big: Vec<u8> = (0..3_000_000u32).map(|I| (I % 251) as u8).collect();
		let mut Other = Big.clone();
		let Never = || false;
		let mut read = 0u64;
		assert_eq!(same_reader(&mut &Big[..], &mut &Other[..], &mut |n| read += n, &Never).unwrap(), Some(true));
		assert_eq!(read, Big.len() as u64);
		Other[2_500_000] ^= 1;
		assert_eq!(same_reader(&mut &Big[..], &mut &Other[..], &mut |_| {}, &Never).unwrap(), Some(false));
		assert_eq!(same_reader(&mut &Big[..10], &mut &Big[..11], &mut |_| {}, &Never).unwrap(), Some(false));
		assert_eq!(same_reader(&mut &Big[..], &mut &Big[..], &mut |_| {}, &|| true).unwrap(), None);

	}

	struct Trickle<'a>(&'a [u8]);
	impl Read for Trickle<'_> {
		fn read(&mut self, Buf: &mut [u8]) -> std::io::Result<usize> {

			let N = Buf.len().min(7).min(self.0.len());
			Buf[..N].copy_from_slice(&self.0[..N]);
			self.0 = &self.0[N..];
			Ok(N)

		}
	}

	#[test]
	fn short_reads_do_not_make_equal_files_differ() {

		let Data: Vec<u8> = (0..100_000u32).map(|I| (I % 97) as u8).collect();
		assert_eq!(same_reader(&mut Trickle(&Data), &mut &Data[..], &mut |_| {}, &|| false).unwrap(), Some(true));

	}

	#[test]
	fn files_on_disk_are_compared() {

		let Dir = std::env::temp_dir().join(format!("fw-panecompare-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let (A, B, C) = (Dir.join("a"), Dir.join("b"), Dir.join("c"));
		std::fs::write(&A, b"hello").unwrap();
		std::fs::write(&B, b"hello").unwrap();
		std::fs::write(&C, b"hellO").unwrap();
		let Never = || false;
		assert_eq!(same_content(&A, &B, &mut |_| {}, &Never).unwrap(), Some(true));
		assert_eq!(same_content(&A, &C, &mut |_| {}, &Never).unwrap(), Some(false));
		std::fs::write(&C, b"hello!").unwrap();
		assert_eq!(same_content(&A, &C, &mut |_| {}, &Never).unwrap(), Some(false));
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
