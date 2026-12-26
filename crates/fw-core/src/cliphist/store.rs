use std::collections::VecDeque;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
	pub max_entries: usize,
	pub max_total_bytes: usize,
	pub max_text_bytes: usize,
	pub max_image_bytes: usize,
}

impl Default for Limits {
	fn default() -> Self {
		Limits { max_entries: 50, max_total_bytes: 8 << 20, max_text_bytes: 1 << 20, max_image_bytes: 4 << 20 }
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
	Text(String),
	Files { paths: Vec<PathBuf>, move_: bool },
	Image { png_or_dib: Vec<u8>, is_png: bool },
}

impl Kept {
	pub fn size(&self) -> usize {
		match self {
			Kept::Text(S) => S.len(),
			Kept::Files { paths: Paths, .. } => Paths.iter().map(|P| P.as_os_str().len()).sum(),
			Kept::Image { png_or_dib: PngOrDib, .. } => PngOrDib.len(),
		}
	}

	fn is_empty(&self) -> bool {
		match self {
			Kept::Text(S) => S.trim().is_empty(),
			Kept::Files { paths: Paths, .. } => Paths.is_empty(),
			Kept::Image { png_or_dib: PngOrDib, .. } => PngOrDib.is_empty(),
		}
	}

	fn same_content(&self, Other: &Kept) -> bool {
		match (self, Other) {
			(Kept::Text(A), Kept::Text(B)) => A == B,
			(Kept::Files { paths: A, .. }, Kept::Files { paths: B, .. }) => A == B,
			(Kept::Image { png_or_dib: A, .. }, Kept::Image { png_or_dib: B, .. }) => A == B,
			_ => false,
		}
	}

	fn wipe(&mut self) {
		match self {
			Kept::Text(S) => {
				let mut B = std::mem::take(S).into_bytes();
				B.fill(0);
			}
			Kept::Files { paths: Paths, .. } => Paths.clear(),
			Kept::Image { png_or_dib: PngOrDib, .. } => PngOrDib.fill(0),
		}
	}
}

#[derive(Clone, Debug)]
pub struct Entry {
	pub id: u64,
	pub kept: Kept,
	pub pinned: bool,
	pub at_ms: u64,
}

pub struct Store {
	list: VecDeque<Entry>,
	next_id: u64,
	limits: Limits,
	total: usize,
}

impl Store {
	pub fn new(Limits: Limits) -> Store {
		Store { list: VecDeque::new(), next_id: 1, limits: Limits, total: 0 }
	}

	fn item_cap(&self, Kept: &Kept) -> usize {
		match Kept {
			Kept::Text(_) => self.limits.max_text_bytes,
			Kept::Image { .. } => self.limits.max_image_bytes,
			Kept::Files { .. } => self.limits.max_total_bytes,
		}
	}

	pub fn add(&mut self, Kept: Kept, NowMs: u64) -> Option<u64> {

		if Kept.is_empty() || Kept.size() > self.item_cap(&Kept) {
			return None;
		}
		if let Some(Pos) = self.list.iter().position(|E| E.kept.same_content(&Kept)) {
			let mut E = self.list.remove(Pos).unwrap();
			E.at_ms = NowMs;
			let mut Old = std::mem::replace(&mut E.kept, Kept);
			Old.wipe();
			let Id = E.id;
			self.list.push_front(E);
			return Some(Id);
		}
		let Size = Kept.size();
		let (Pinned, PinnedBytes) = self.list.iter().filter(|E| E.pinned).fold((0usize, 0usize), |(N, B), E| (N + 1, B + E.kept.size()));
		if Pinned + 1 > self.limits.max_entries || PinnedBytes + Size > self.limits.max_total_bytes {
			let mut Kept = Kept;
			Kept.wipe();
			return None;
		}
		while self.list.len() + 1 > self.limits.max_entries || self.total + Size > self.limits.max_total_bytes {
			match self.list.iter().rposition(|E| !E.pinned) {
				Some(I) => {
					let mut Gone = self.list.remove(I).unwrap();
					self.total -= Gone.kept.size();
					Gone.kept.wipe();
				}
				None => return None,
			}
		}
		let Id = self.next_id;
		self.next_id += 1;
		self.total += Size;
		self.list.push_front(Entry { id: Id, kept: Kept, pinned: false, at_ms: NowMs });
		Some(Id)

	}

	pub fn remove(&mut self, Id: u64) -> bool {
		match self.list.iter().position(|E| E.id == Id) {
			Some(I) => {
				let mut Gone = self.list.remove(I).unwrap();
				self.total -= Gone.kept.size();
				Gone.kept.wipe();
				true
			}
			None => false,
		}
	}

	pub fn toggle_pin(&mut self, Id: u64) -> bool {
		match self.list.iter_mut().find(|E| E.id == Id) {
			Some(E) => {
				E.pinned = !E.pinned;
				E.pinned
			}
			None => false,
		}
	}

	pub fn clear(&mut self, KeepPinned: bool) {

		let mut Rest = VecDeque::new();
		for mut E in self.list.drain(..) {
			if KeepPinned && E.pinned {
				Rest.push_back(E);
			} else {
				E.kept.wipe();
			}
		}
		self.total = Rest.iter().map(|E| E.kept.size()).sum();
		self.list = Rest;

	}

	pub fn entries(&self) -> impl Iterator<Item = &Entry> {
		self.list.iter().filter(|E| E.pinned).chain(self.list.iter().filter(|E| !E.pinned))
	}

	pub fn get(&self, Id: u64) -> Option<&Entry> {
		self.list.iter().find(|E| E.id == Id)
	}

	pub fn bytes(&self) -> usize {
		self.total
	}

	pub fn len(&self) -> usize {
		self.list.len()
	}

	pub fn is_empty(&self) -> bool {
		self.list.is_empty()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn t(S: &str) -> Kept {
		Kept::Text(S.to_string())
	}
	fn texts(S: &Store) -> Vec<String> {
		S.entries().map(|E| match &E.kept { Kept::Text(X) => X.clone(), _ => "?".into() }).collect()
	}
	fn small(MaxEntries: usize, MaxTotal: usize) -> Store {
		Store::new(Limits { max_entries: MaxEntries, max_total_bytes: MaxTotal, max_text_bytes: 100, max_image_bytes: 100 })
	}

	#[test]
	fn newest_first_pinned_first() {

		let mut S = Store::new(Limits::default());
		let A = S.add(t("a"), 1).unwrap();
		S.add(t("b"), 2);
		S.add(t("c"), 3);
		assert_eq!(texts(&S), ["c", "b", "a"]);
		S.toggle_pin(A);
		assert_eq!(texts(&S), ["a", "c", "b"]);

	}

	#[test]
	fn same_text_moves_to_top_not_twice() {

		let mut S = Store::new(Limits::default());
		let A = S.add(t("a"), 1).unwrap();
		S.add(t("b"), 2);
		assert_eq!(S.add(t("a"), 3), Some(A));
		assert_eq!(texts(&S), ["a", "b"]);
		assert_eq!(S.len(), 2);
		assert_eq!(S.bytes(), 2);

	}

	#[test]
	fn limit_of_entries_drops_oldest_unpinned() {

		let mut S = small(3, 1000);
		let A = S.add(t("a"), 1).unwrap();
		S.add(t("b"), 2);
		S.add(t("c"), 3);
		S.toggle_pin(A);
		S.add(t("d"), 4);
		assert_eq!(texts(&S), ["a", "d", "c"]);

	}

	#[test]
	fn limit_of_bytes_drops_oldest_unpinned() {

		let mut S = small(50, 10);
		S.add(t("aaaa"), 1);
		S.add(t("bbbb"), 2);
		S.add(t("cccc"), 3);
		assert_eq!(texts(&S), ["cccc", "bbbb"]);
		assert_eq!(S.bytes(), 8);

	}

	#[test]
	fn pinned_survive_limits_and_clear_unpinned() {

		let mut S = small(2, 1000);
		let A = S.add(t("a"), 1).unwrap();
		let B = S.add(t("b"), 2).unwrap();
		S.toggle_pin(A);
		S.toggle_pin(B);
		assert_eq!(S.add(t("c"), 3), None);
		assert_eq!(texts(&S), ["b", "a"]);
		let mut S2 = small(5, 1000);
		let X = S2.add(t("x"), 1).unwrap();
		S2.add(t("y"), 2);
		S2.toggle_pin(X);
		S2.clear(true);
		assert_eq!(texts(&S2), ["x"]);
		assert_eq!(S2.bytes(), 1);

	}

	#[test]
	fn an_item_that_cannot_fit_evicts_nothing() {

		let mut S = small(10, 10);
		let P = S.add(t("12345678"), 1).unwrap();
		S.toggle_pin(P);
		S.add(t("ab"), 2);
		assert_eq!(S.add(t("vwxyz"), 3), None);
		assert_eq!(texts(&S), ["12345678", "ab"]);
		assert_eq!(S.bytes(), 10);
		assert!(S.add(t("cd"), 4).is_some());
		assert_eq!(texts(&S), ["12345678", "cd"]);
		let mut S = small(2, 100);
		for (I, X) in ["a", "b"].into_iter().enumerate() {
			let Id = S.add(t(X), I as u64).unwrap();
			S.toggle_pin(Id);
		}
		assert_eq!(S.add(t("c"), 9), None);
		assert_eq!(S.len(), 2);

	}

	#[test]
	fn a_picture_takes_half_the_room_at_most() {

		let L = Limits::default();
		assert!(L.max_image_bytes * 2 <= L.max_total_bytes, "one screenshot must not push every other entry out");

	}

	#[test]
	fn item_over_cap_is_refused() {

		let mut S = small(5, 1000);
		assert_eq!(S.add(t(&"x".repeat(101)), 1), None);
		assert_eq!(S.add(Kept::Image { png_or_dib: vec![1; 101], is_png: true }, 1), None);
		assert!(S.is_empty());

	}

	#[test]
	fn empty_text_is_refused() {

		let mut S = Store::new(Limits::default());
		assert_eq!(S.add(t(""), 1), None);
		assert_eq!(S.add(t("  \r\n\t"), 1), None);
		assert_eq!(S.add(Kept::Files { paths: vec![], move_: false }, 1), None);

	}

	#[test]
	fn remove_and_clear_zero_the_byte_count() {

		let mut S = Store::new(Limits::default());
		let A = S.add(t("hello"), 1).unwrap();
		S.add(t("world"), 2);
		assert_eq!(S.bytes(), 10);
		assert!(S.remove(A));
		assert!(!S.remove(A));
		assert_eq!(S.bytes(), 5);
		S.clear(false);
		assert_eq!(S.bytes(), 0);
		assert!(S.is_empty());

	}

	#[test]
	fn files_dedup_by_path_list() {

		let mut S = Store::new(Limits::default());
		let F = |M| Kept::Files { paths: vec![PathBuf::from("C:\\a.txt"), PathBuf::from("C:\\b.txt")], move_: M };
		let Id = S.add(F(false), 1).unwrap();
		assert_eq!(S.add(F(true), 2), Some(Id));
		assert_eq!(S.len(), 1);
		assert!(matches!(S.get(Id).map(|e| &e.kept), Some(Kept::Files { move_: true, .. })));
		assert_eq!(S.add(F(false), 3), Some(Id));
		assert!(matches!(S.get(Id).map(|e| &e.kept), Some(Kept::Files { move_: false, .. })));
		assert_eq!(S.len(), 1);
		let Other = Kept::Files { paths: vec![PathBuf::from("C:\\a.txt")], move_: false };
		assert_ne!(S.add(Other, 4), Some(Id));
		assert_eq!(S.len(), 2);

	}

	#[test]
	fn bytes_counts_images_and_text() {

		let mut S = Store::new(Limits::default());
		S.add(t("abc"), 1);
		S.add(Kept::Image { png_or_dib: vec![7; 40], is_png: false }, 2);
		assert_eq!(S.bytes(), 43);
		assert_eq!(S.get(1).map(|e| e.kept.size()), Some(3));

	}
}
