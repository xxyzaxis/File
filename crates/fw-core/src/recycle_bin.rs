use std::collections::HashSet;

pub fn key_of(ParsingPath: &str) -> String {
	ParsingPath.to_lowercase()
}

pub fn command_targets(Shown: &[usize], Selected: &HashSet<usize>) -> Vec<usize> {
	Shown.iter().copied().filter(|I| Selected.contains(I)).collect()
}

pub fn click_selection(Shown: &[usize], Selected: &HashSet<usize>, Anchor: Option<usize>, Clicked: usize, Ctrl: bool, Shift: bool) -> (HashSet<usize>, Option<usize>) {

	let Place = |Row: usize| Shown.iter().position(|R| *R == Row);
	if Shift && let (Some(From), Some(To)) = (Anchor.and_then(Place), Place(Clicked)) {
		let mut Out = if Ctrl { Selected.clone() } else { HashSet::new() };
		Out.extend(Shown[From.min(To)..=From.max(To)].iter().copied());
		return (Out, Anchor);
	}
	if Ctrl {
		let mut Out = Selected.clone();
		if !Out.remove(&Clicked) {
			Out.insert(Clicked);
		}
		return (Out, Some(Clicked));
	}
	(HashSet::from([Clicked]), Some(Clicked))

}

pub fn sweep_selection(Shown: &[usize], From: usize, To: usize) -> HashSet<usize> {

	let Last = Shown.len().saturating_sub(1);
	let (A, b) = (From.min(To).min(Last), From.max(To).min(Last));
	Shown.get(A..=b).map(|R| R.iter().copied().collect()).unwrap_or_default()

}

pub fn band_selection(Shown: &[usize], Base: &HashSet<usize>, Top: f32, Bottom: f32, RowH: f32) -> HashSet<usize> {

	let mut Out = Base.clone();
	if Shown.is_empty() || RowH <= 0.0 || !Top.is_finite() || !Bottom.is_finite() {
		return Out;
	}
	let (Top, Bottom) = (Top.min(Bottom), Top.max(Bottom));
	let End = Shown.len() as f32 * RowH;
	if Bottom < 0.0 || Top >= End {
		return Out;
	}
	let First = (Top.max(0.0) / RowH).floor() as usize;
	let Last = ((Bottom.min(End - 0.001)) / RowH).floor() as usize;
	Out.extend(Shown[First.min(Shown.len() - 1)..=Last.min(Shown.len() - 1)].iter().copied());
	Out

}

pub fn key_selection(Shown: &[usize], Selected: &HashSet<usize>, Anchor: Option<usize>, Cursor: Option<usize>, Delta: isize, Extend: bool) -> Option<(HashSet<usize>, Option<usize>, usize, usize)> {

	let Last = Shown.len().checked_sub(1)?;
	let Place = |Row: usize| Shown.iter().position(|R| *R == Row);
	let Here = Cursor.and_then(Place).or_else(|| Anchor.and_then(Place)).or_else(|| Shown.iter().position(|R| Selected.contains(R)));
	let Next = if Delta <= isize::MIN / 4 {
		0
	} else if Delta >= isize::MAX / 4 {
		Last
	} else {
		match Here {
			Some(C) => (C as isize + Delta).clamp(0, Last as isize) as usize,
			None if Delta >= 0 => 0,
			None => Last,
		}
	};
	if Extend {
		let From = Anchor.and_then(Place).or(Here).unwrap_or(Next);
		let Out = Shown[From.min(Next)..=From.max(Next)].iter().copied().collect();
		Some((Out, Some(Shown[From]), Shown[Next], Next))
	} else {
		Some((HashSet::from([Shown[Next]]), Some(Shown[Next]), Shown[Next], Next))
	}

}

pub fn inverted(Shown: &[usize], Selected: &HashSet<usize>) -> HashSet<usize> {
	Shown.iter().copied().filter(|R| !Selected.contains(R)).collect()
}

#[cfg(test)]
mod selection_tests {
	use std::collections::HashSet;

	use super::{band_selection, click_selection, inverted, key_selection, sweep_selection};

	#[test]
	fn a_box_from_the_empty_space_selects_the_rows_it_meets() {

		let Shown = [7, 3, 9, 4];
		let none = HashSet::new();
		assert_eq!(band_selection(&Shown, &none, 130.0, 40.0, 32.0), set(&[3, 9, 4]));
		assert_eq!(band_selection(&Shown, &none, 140.0, 200.0, 32.0), set(&[]));
		assert_eq!(band_selection(&Shown, &none, -10.0, 5.0, 32.0), set(&[7]));
		assert_eq!(band_selection(&Shown, &set(&[7]), 100.0, 127.0, 32.0), set(&[7, 4]));
		assert_eq!(band_selection(&[], &none, 0.0, 50.0, 32.0), set(&[]));

	}

	fn set(Rows: &[usize]) -> HashSet<usize> {
		Rows.iter().copied().collect()
	}

	const SHOWN: [usize; 6] = [7, 2, 9, 4, 0, 5];

	#[test]
	fn a_drag_selects_the_shown_rows_between_its_ends_either_way() {

		assert_eq!(sweep_selection(&SHOWN, 1, 3), set(&[2, 9, 4]));
		assert_eq!(sweep_selection(&SHOWN, 4, 2), set(&[9, 4, 0]));
		assert_eq!(sweep_selection(&SHOWN, 5, 5), set(&[5]));
		assert_eq!(sweep_selection(&SHOWN, 2, 99), set(&[9, 4, 0, 5]), "past the last row: up to the last one");
		assert!(sweep_selection(&[], 0, 3).is_empty());

	}

	#[test]
	fn a_plain_click_selects_one_row_and_ctrl_adds_or_removes() {

		assert_eq!(click_selection(&SHOWN, &set(&[7, 2]), Some(7), 9, false, false), (set(&[9]), Some(9)));
		assert_eq!(click_selection(&SHOWN, &set(&[9]), Some(9), 4, true, false), (set(&[9, 4]), Some(4)));
		assert_eq!(click_selection(&SHOWN, &set(&[9, 4]), Some(4), 9, true, false), (set(&[4]), Some(9)), "a second Ctrl+click takes the row away");

	}

	#[test]
	fn shift_selects_the_shown_rows_between_the_anchor_and_the_click() {

		assert_eq!(click_selection(&SHOWN, &set(&[2]), Some(2), 0, false, true), (set(&[2, 9, 4, 0]), Some(2)), "downwards, the anchor stays");
		assert_eq!(click_selection(&SHOWN, &set(&[2, 9, 4, 0]), Some(2), 7, false, true), (set(&[7, 2]), Some(2)), "upwards from the same anchor: a new range");
		assert_eq!(click_selection(&SHOWN, &set(&[5]), Some(2), 9, true, true), (set(&[5, 2, 9]), Some(2)), "with Ctrl: added to what is selected");
		assert_eq!(click_selection(&SHOWN, &set(&[4]), Some(4), 4, false, true), (set(&[4]), Some(4)), "on the anchor itself: that row");

	}

	#[test]
	fn shift_without_an_anchor_that_is_shown_is_a_plain_click() {

		assert_eq!(click_selection(&SHOWN, &set(&[]), None, 4, false, true), (set(&[4]), Some(4)));
		assert_eq!(click_selection(&SHOWN, &set(&[]), Some(33), 4, false, true), (set(&[4]), Some(4)));

	}

	#[test]
	fn an_arrow_key_moves_the_selection_over_the_shown_rows() {

		assert_eq!(key_selection(&SHOWN, &set(&[2]), Some(2), Some(2), 1, false), Some((set(&[9]), Some(9), 9, 2)));
		assert_eq!(key_selection(&SHOWN, &set(&[7]), Some(7), Some(7), -1, false), Some((set(&[7]), Some(7), 7, 0)));
		assert_eq!(key_selection(&SHOWN, &set(&[5]), Some(5), Some(5), 1, false), Some((set(&[5]), Some(5), 5, 5)));
		assert_eq!(key_selection(&SHOWN, &set(&[]), None, None, 1, false), Some((set(&[7]), Some(7), 7, 0)));
		assert_eq!(key_selection(&SHOWN, &set(&[]), None, None, -1, false), Some((set(&[5]), Some(5), 5, 5)));
		assert_eq!(key_selection(&SHOWN, &set(&[4]), Some(4), Some(4), isize::MIN / 2, false), Some((set(&[7]), Some(7), 7, 0)));
		assert_eq!(key_selection(&SHOWN, &set(&[4]), Some(4), Some(4), isize::MAX / 2, false), Some((set(&[5]), Some(5), 5, 5)));
		assert_eq!(key_selection(&SHOWN, &set(&[2]), Some(2), Some(2), 20, false), Some((set(&[5]), Some(5), 5, 5)));
		assert_eq!(key_selection(&SHOWN, &set(&[9]), Some(33), Some(33), 1, false), Some((set(&[4]), Some(4), 4, 3)));
		assert_eq!(key_selection(&[], &set(&[]), None, None, 1, false), None);

	}

	#[test]
	fn a_shift_arrow_grows_and_shrinks_the_run_from_the_anchor() {

		assert_eq!(key_selection(&SHOWN, &set(&[2]), Some(2), Some(2), 1, true), Some((set(&[2, 9]), Some(2), 9, 2)));
		assert_eq!(key_selection(&SHOWN, &set(&[2, 9]), Some(2), Some(9), 1, true), Some((set(&[2, 9, 4]), Some(2), 4, 3)));
		assert_eq!(key_selection(&SHOWN, &set(&[2, 9, 4]), Some(2), Some(4), -1, true), Some((set(&[2, 9]), Some(2), 9, 2)));
		assert_eq!(key_selection(&SHOWN, &set(&[9]), Some(9), Some(9), isize::MAX / 2, true), Some((set(&[9, 4, 0, 5]), Some(9), 5, 5)));

	}

	#[test]
	fn inverting_takes_the_shown_rows_that_were_not_selected() {

		assert_eq!(inverted(&SHOWN, &set(&[7, 9, 5])), set(&[2, 4, 0]));
		assert_eq!(inverted(&SHOWN, &set(&[])), set(&SHOWN));
		assert_eq!(inverted(&SHOWN, &set(&[7, 2, 9, 4, 0, 5, 88])), set(&[]), "a selected row that is not shown is not brought in");

	}
}

pub fn is_real_folder(ShellFolder: bool, ShellStream: bool, FsIsDir: Option<bool>) -> bool {
	FsIsDir.unwrap_or(ShellFolder && !ShellStream)
}

pub fn fs_dir_answer(IsDir: bool, IsLink: bool) -> Option<bool> {
	if IsLink { None } else { Some(IsDir) }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeleteFacts {
	pub count: usize,
	pub folders: usize,
	pub bytes: u64,
}

pub fn delete_facts(Items: impl IntoIterator<Item = (bool, u64)>) -> DeleteFacts {

	let mut F = DeleteFacts::default();
	for (Dir, Size) in Items {
		F.count += 1;
		F.folders += usize::from(Dir);
		F.bytes = F.bytes.saturating_add(Size);
	}
	F

}

pub trait BinBackend {
	fn key(&self, ParsingPath: &str) -> String {
		key_of(ParsingPath)
	}
	fn list_keys(&self) -> anyhow::Result<Vec<String>>;
	fn delete_keys(&self, Keys: &[String]) -> anyhow::Result<()>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeleteReport {
	pub requested: usize,
	pub deleted: usize,
	pub left: usize,
	pub collateral: usize,
	pub error: Option<String>,
	pub unknown: bool,
}

impl DeleteReport {
	pub fn all_done(&self) -> bool {
		!self.unknown && self.error.is_none() && self.left == 0 && self.collateral == 0 && self.deleted == self.requested
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimedOut;

impl std::fmt::Display for TimedOut {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str(crate::tr::tr("Geri Dönüşüm Kutusu zamanında yanıt vermedi"))
	}
}

impl std::error::Error for TimedOut {}

pub fn delete_through(Backend: &dyn BinBackend, Keys: &[String]) -> DeleteReport {

	let mut Asked: Vec<String> = Keys.iter().map(|K| Backend.key(K)).collect();
	Asked.sort();
	Asked.dedup();
	let mut R = DeleteReport::default();
	if Asked.is_empty() {
		return R;
	}
	let Before: HashSet<String> = match Backend.list_keys() {
		Ok(V) => V.into_iter().map(|K| Backend.key(&K)).collect(),
		Err(E) => {
			R.requested = Asked.len();
			R.left = Asked.len();
			R.error = Some(format!("{E:#}"));
			return R;
		}
	};
	Asked.retain(|K| Before.contains(K));
	R.requested = Asked.len();
	if Asked.is_empty() {
		return R;
	}
	if let Err(E) = Backend.delete_keys(&Asked) {
		R.error = Some(format!("{E:#}"));
		if E.downcast_ref::<TimedOut>().is_some() {
			R.unknown = true;
			return R;
		}
	}
	match Backend.list_keys() {
		Ok(V) => {
			let After: HashSet<String> = V.into_iter().map(|K| Backend.key(&K)).collect();
			let AskedSet: HashSet<&String> = Asked.iter().collect();
			R.left = Asked.iter().filter(|K| After.contains(*K)).count();
			R.deleted = R.requested - R.left;
			R.collateral = Before.iter().filter(|K| !AskedSet.contains(K) && !After.contains(*K)).count();
		}
		Err(E) => {
			R.unknown = true;
			R.error.get_or_insert(format!("{E:#}"));
		}
	}
	R

}

pub trait EmptyBackend {
	fn count(&self) -> anyhow::Result<u64>;
	fn empty(&self) -> anyhow::Result<()>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmptyReport {
	pub before: u64,
	pub deleted: u64,
	pub left: u64,
	pub error: Option<String>,
	pub unknown: bool,
}

impl EmptyReport {
	pub fn all_done(&self) -> bool {
		!self.unknown && self.error.is_none() && self.left == 0
	}
}

pub fn empty_through(Backend: &dyn EmptyBackend) -> EmptyReport {

	let Before = match Backend.count() {
		Ok(N) => N,
		Err(E) => {
			return EmptyReport { unknown: true, error: Some(format!("{E:#}")), ..Default::default() };
		}
	};
	if Before == 0 {
		return EmptyReport::default();
	}
	let mut R = EmptyReport { before: Before, ..Default::default() };
	if let Err(E) = Backend.empty() {
		R.error = Some(format!("{E:#}"));
	}
	match Backend.count() {
		Ok(After) => {
			R.left = After;
			R.deleted = Before.saturating_sub(After);
		}
		Err(E) => {
			R.unknown = true;
			R.error.get_or_insert(format!("{E:#}"));
		}
	}
	R

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeBin {
	pub id: String,
	pub label: String,
	pub capacity_mb: u64,
	pub max_mb: Option<u32>,
	pub remove_immediately: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinSettings {
	pub volumes: Vec<VolumeBin>,
	pub confirm_delete: bool,
	pub confirm_locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeEdit {
	pub remove_immediately: bool,
	pub size_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinSettingsEdit {
	pub volumes: Vec<VolumeEdit>,
	pub confirm_delete: bool,
}

pub fn initial_edit(S: &BinSettings) -> BinSettingsEdit {
	BinSettingsEdit {
		volumes: S.volumes.iter().map(|V| VolumeEdit { remove_immediately: V.remove_immediately, size_text: V.max_mb.map(|M| M.to_string()).unwrap_or_default() }).collect(),
		confirm_delete: S.confirm_delete,
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
	NotANumber,
	TooSmall,
	TooBig(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeChange {
	pub id: String,
	pub max_mb: Option<u32>,
	pub remove_immediately: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
	pub volumes: Vec<VolumeChange>,
	pub confirm_delete: Option<bool>,
}

impl Changes {
	pub fn is_empty(&self) -> bool {
		self.volumes.is_empty() && self.confirm_delete.is_none()
	}
}

pub fn plan(Now: &BinSettings, Edit: &BinSettingsEdit) -> Result<Changes, Vec<(usize, Problem)>> {

	let mut Changes = Changes::default();
	let mut Problems = Vec::new();
	for (I, (V, E)) in Now.volumes.iter().zip(&Edit.volumes).enumerate() {
		let mut C = VolumeChange { id: V.id.clone(), max_mb: None, remove_immediately: None };
		if E.remove_immediately != V.remove_immediately {
			C.remove_immediately = Some(E.remove_immediately);
		}
		let Untouched = E.size_text.trim() == V.max_mb.map(|M| M.to_string()).unwrap_or_default();
		if !E.remove_immediately && !Untouched {
			let Text = E.size_text.trim();
			match parse_size(Text, V.capacity_mb) {
				Ok(Some(Mb)) if Some(Mb) != V.max_mb => C.max_mb = Some(Mb),
				Ok(Some(_)) => {}
				Ok(None) if V.max_mb.is_none() => {}
				Ok(None) => Problems.push((I, Problem::NotANumber)),
				Err(P) => Problems.push((I, P)),
			}
		}
		if C.max_mb.is_some() || C.remove_immediately.is_some() {
			Changes.volumes.push(C);
		}
	}
	if !Now.confirm_locked && Edit.confirm_delete != Now.confirm_delete {
		Changes.confirm_delete = Some(Edit.confirm_delete);
	}
	if Problems.is_empty() { Ok(Changes) } else { Err(Problems) }

}

fn parse_size(Text: &str, CapacityMb: u64) -> Result<Option<u32>, Problem> {

	if Text.is_empty() {
		return Ok(None);
	}
	if !Text.bytes().all(|b| b.is_ascii_digit()) {
		return Err(Problem::NotANumber);
	}
	let N: u64 = Text.parse().map_err(|_| Problem::TooBig(CapacityMb))?;
	if N < 1 {
		return Err(Problem::TooSmall);
	}
	if (CapacityMb > 0 && N > CapacityMb) || N > u32::MAX as u64 {
		return Err(Problem::TooBig(CapacityMb));
	}
	Ok(Some(N as u32))

}

pub trait BinSettingsStore {
	fn read(&self) -> anyhow::Result<BinSettings>;
	fn write(&self, Changes: &Changes) -> anyhow::Result<()>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveOutcome {
	Unchanged,
	Saved { volumes: usize, confirm: bool },
}

pub fn save(Store: &dyn BinSettingsStore, Now: &BinSettings, Edit: &BinSettingsEdit) -> Result<SaveOutcome, SaveError> {

	let Changes = plan(Now, Edit).map_err(SaveError::Invalid)?;
	if Changes.is_empty() {
		return Ok(SaveOutcome::Unchanged);
	}
	Store.write(&Changes).map_err(|E| SaveError::Failed(format!("{E:#}")))?;
	Ok(SaveOutcome::Saved { volumes: Changes.volumes.len(), confirm: Changes.confirm_delete.is_some() })

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
	Invalid(Vec<(usize, Problem)>),
	Failed(String),
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::RefCell;

	struct FakeBin {
		items: RefCell<Vec<String>>,
		stuck: Vec<String>,
		also_deletes: Option<String>,
		fail_with: Option<&'static str>,
		calls: RefCell<Vec<Vec<String>>>,
	}

	impl FakeBin {
		fn new(Items: &[&str]) -> Self {
			FakeBin { items: RefCell::new(Items.iter().map(|S| S.to_string()).collect()), stuck: vec![], also_deletes: None, fail_with: None, calls: RefCell::new(vec![]) }
		}
	}

	impl BinBackend for FakeBin {
		fn list_keys(&self) -> anyhow::Result<Vec<String>> {
			Ok(self.items.borrow().clone())
		}
		fn delete_keys(&self, Keys: &[String]) -> anyhow::Result<()> {

			self.calls.borrow_mut().push(Keys.to_vec());
			let mut Items = self.items.borrow_mut();
			Items.retain(|I| !Keys.contains(I) || self.stuck.contains(I));
			if let Some(X) = &self.also_deletes {
				Items.retain(|I| I != X);
			}
			match self.fail_with {
				Some(M) => Err(anyhow::anyhow!(M)),
				None => Ok(()),
			}

		}
	}

	fn s(V: &[&str]) -> Vec<String> {
		V.iter().map(|s| s.to_string()).collect()
	}

	#[test]
	fn a_command_applies_to_the_selected_rows_that_are_shown_in_the_order_shown() {

		let Shown = [4, 2, 7, 1];
		let Selected: HashSet<usize> = [1, 4, 9].into_iter().collect();
		assert_eq!(command_targets(&Shown, &Selected), vec![4, 1]);
		assert!(command_targets(&Shown, &HashSet::new()).is_empty());
		assert!(command_targets(&[], &Selected).is_empty());

	}

	#[test]
	fn a_compressed_folder_is_a_file_and_a_real_folder_is_a_folder() {

		assert!(!is_real_folder(true, true, None));
		assert!(!is_real_folder(true, true, Some(false)));
		assert!(!is_real_folder(true, false, Some(false)));
		assert!(is_real_folder(true, false, None));
		assert!(is_real_folder(true, false, Some(true)));
		assert!(!is_real_folder(false, false, None));
		assert!(is_real_folder(false, false, Some(true)));

	}

	#[test]
	fn the_confirmation_counts_items_folders_and_bytes() {

		let F = delete_facts([(true, 0), (false, 10), (false, 32)]);
		assert_eq!(F, DeleteFacts { count: 3, folders: 1, bytes: 42 });
		assert_eq!(delete_facts([]), DeleteFacts::default());
		assert_eq!(delete_facts([(false, u64::MAX), (false, 5)]).bytes, u64::MAX);

	}

	#[test]
	fn exactly_the_asked_items_are_deleted() {

		let Bin = FakeBin::new(&["a", "b", "c", "d"]);
		let R = delete_through(&Bin, &s(&["B", "c"]));
		assert_eq!(R, DeleteReport { requested: 2, deleted: 2, left: 0, collateral: 0, error: None, unknown: false });
		assert!(R.all_done());
		assert_eq!(*Bin.items.borrow(), s(&["a", "d"]));
		assert_eq!(*Bin.calls.borrow(), vec![s(&["b", "c"])]);

	}

	#[test]
	fn nothing_is_asked_of_the_backend_for_no_keys_or_keys_the_bin_does_not_have() {

		let Bin = FakeBin::new(&["a"]);
		assert_eq!(delete_through(&Bin, &[]), DeleteReport::default());
		let R = delete_through(&Bin, &s(&["zzz"]));
		assert_eq!((R.requested, R.deleted, R.left), (0, 0, 0));
		assert!(Bin.calls.borrow().is_empty());
		assert_eq!(*Bin.items.borrow(), s(&["a"]));

	}

	#[test]
	fn duplicate_keys_count_once() {

		let Bin = FakeBin::new(&["a", "b"]);
		let R = delete_through(&Bin, &s(&["a", "A", "a"]));
		assert_eq!((R.requested, R.deleted), (1, 1));

	}

	#[test]
	fn a_case_sensitive_bin_tells_case_variants_apart() {

		struct ExactBin(FakeBin);
		impl BinBackend for ExactBin {
			fn key(&self, ParsingPath: &str) -> String {
				ParsingPath.to_string()
			}
			fn list_keys(&self) -> anyhow::Result<Vec<String>> {
				self.0.list_keys()
			}
			fn delete_keys(&self, Keys: &[String]) -> anyhow::Result<()> {
				self.0.delete_keys(Keys)
			}
		}
		let Bin = ExactBin(FakeBin::new(&["/Trash/files/Report.txt", "/Trash/files/report.txt"]));
		let R = delete_through(&Bin, &s(&["/Trash/files/Report.txt"]));
		assert_eq!(R, DeleteReport { requested: 1, deleted: 1, left: 0, collateral: 0, error: None, unknown: false });
		assert_eq!(*Bin.0.items.borrow(), s(&["/Trash/files/report.txt"]), "the case variant stays");
		assert_eq!(*Bin.0.calls.borrow(), vec![s(&["/Trash/files/Report.txt"])], "asked for exactly that key, case kept");

	}

	#[test]
	fn an_item_that_would_not_go_is_counted_as_left() {

		let mut Bin = FakeBin::new(&["a", "b", "c"]);
		Bin.stuck = s(&["b"]);
		let R = delete_through(&Bin, &s(&["a", "b"]));
		assert_eq!((R.requested, R.deleted, R.left, R.collateral), (2, 1, 1, 0));
		assert!(!R.all_done());

	}

	#[test]
	fn an_error_is_reported_with_what_happened_anyway() {

		let mut Bin = FakeBin::new(&["a", "b"]);
		Bin.fail_with = Some("access denied");
		let R = delete_through(&Bin, &s(&["a"]));
		assert_eq!(R.error.as_deref(), Some("access denied"));
		assert_eq!((R.deleted, R.left), (1, 0));
		assert!(!R.all_done());

	}

	#[test]
	fn an_item_that_went_without_being_asked_for_is_reported_as_collateral() {

		let mut Bin = FakeBin::new(&["a", "b", "c"]);
		Bin.also_deletes = Some("c".into());
		let R = delete_through(&Bin, &s(&["a"]));
		assert_eq!((R.deleted, R.collateral), (1, 1));
		assert!(!R.all_done());

	}

	#[test]
	fn a_shell_that_did_not_answer_in_time_is_reported_as_unknown_and_is_not_asked_again() {

		struct Stuck {
			lists: RefCell<usize>,
		}
		impl BinBackend for Stuck {
			fn list_keys(&self) -> anyhow::Result<Vec<String>> {

				*self.lists.borrow_mut() += 1;
				Ok(vec!["a".into(), "b".into()])

			}
			fn delete_keys(&self, _: &[String]) -> anyhow::Result<()> {
				Err(anyhow::Error::new(TimedOut))
			}
		}
		let Bin = Stuck { lists: RefCell::new(0) };
		let R = delete_through(&Bin, &s(&["a"]));
		assert!(R.unknown && !R.all_done());
		assert_eq!((R.requested, R.deleted, R.left), (1, 0, 0));
		assert_eq!(*Bin.lists.borrow(), 1);
		assert!(R.error.is_some());

	}

	#[test]
	fn a_bin_that_cannot_be_listed_afterwards_claims_nothing() {

		struct DiesAfter {
			lists: RefCell<usize>,
		}
		impl BinBackend for DiesAfter {
			fn list_keys(&self) -> anyhow::Result<Vec<String>> {

				*self.lists.borrow_mut() += 1;
				if *self.lists.borrow() == 1 { Ok(vec!["a".into()]) } else { Err(anyhow::anyhow!("gone")) }

			}
			fn delete_keys(&self, _: &[String]) -> anyhow::Result<()> {
				Ok(())
			}
		}
		let R = delete_through(&DiesAfter { lists: RefCell::new(0) }, &s(&["a"]));
		assert!(R.unknown && !R.all_done());
		assert_eq!((R.deleted, R.left), (0, 0));

	}

	#[test]
	fn a_link_to_a_folder_is_left_to_the_shell_to_judge() {

		assert_eq!(fs_dir_answer(false, true), None);
		assert!(is_real_folder(true, false, fs_dir_answer(false, true)));
		assert_eq!(fs_dir_answer(false, false), Some(false));
		assert_eq!(fs_dir_answer(true, false), Some(true));
		assert!(!is_real_folder(true, true, fs_dir_answer(false, true)));

	}

	#[test]
	fn a_size_the_user_did_not_touch_is_not_checked() {

		let mut Now = settings();
		Now.volumes[0].capacity_mb = 500;
		let mut E = initial_edit(&Now);
		assert_eq!(plan(&Now, &E), Ok(Changes::default()));
		E.confirm_delete = false;
		let C = plan(&Now, &E).unwrap();
		assert_eq!(C.confirm_delete, Some(false));
		assert!(C.volumes.is_empty());
		E.volumes[0].size_text = "10001".into();
		assert_eq!(plan(&Now, &E), Err(vec![(0, Problem::TooBig(500))]));

	}

	#[test]
	fn a_bin_that_cannot_be_listed_claims_nothing() {

		struct Broken;
		impl BinBackend for Broken {
			fn list_keys(&self) -> anyhow::Result<Vec<String>> {
				Err(anyhow::anyhow!("no bin"))
			}
			fn delete_keys(&self, _: &[String]) -> anyhow::Result<()> {
				panic!("must not be called when the bin cannot be listed");
			}
		}
		let R = delete_through(&Broken, &s(&["a"]));
		assert_eq!((R.requested, R.deleted, R.left), (1, 0, 1));
		assert_eq!(R.error.as_deref(), Some("no bin"));

	}

	fn settings() -> BinSettings {
		BinSettings {
			volumes: vec![
				VolumeBin { id: "{AAA}".into(), label: "C:".into(), capacity_mb: 500_000, max_mb: Some(10_000), remove_immediately: false },
				VolumeBin { id: "{BBB}".into(), label: "D:".into(), capacity_mb: 1_000, max_mb: None, remove_immediately: false },
			],
			confirm_delete: true,
			confirm_locked: false,
		}
	}

	struct FakeStore {
		now: BinSettings,
		written: RefCell<Vec<Changes>>,
		fail: bool,
	}
	impl BinSettingsStore for FakeStore {
		fn read(&self) -> anyhow::Result<BinSettings> {
			Ok(self.now.clone())
		}
		fn write(&self, C: &Changes) -> anyhow::Result<()> {

			if self.fail {
				anyhow::bail!("registry refused");
			}
			self.written.borrow_mut().push(C.clone());
			Ok(())

		}
	}

	#[test]
	fn the_controls_start_as_the_settings_read() {

		let E = initial_edit(&settings());
		assert_eq!(E.volumes[0], VolumeEdit { remove_immediately: false, size_text: "10000".into() });
		assert_eq!(E.volumes[1], VolumeEdit { remove_immediately: false, size_text: String::new() });
		assert!(E.confirm_delete);
		assert_eq!(plan(&settings(), &E), Ok(Changes::default()));

	}

	#[test]
	fn only_what_differs_is_planned() {

		let Now = settings();
		let mut E = initial_edit(&Now);
		E.volumes[0].size_text = " 2048 ".into();
		E.confirm_delete = false;
		let C = plan(&Now, &E).unwrap();
		assert_eq!(C.volumes, vec![VolumeChange { id: "{AAA}".into(), max_mb: Some(2048), remove_immediately: None }]);
		assert_eq!(C.confirm_delete, Some(false));
		let mut E = initial_edit(&Now);
		E.volumes[1].size_text = "500".into();
		E.volumes[0].remove_immediately = true;
		E.volumes[0].size_text = "not looked at".into();
		let C = plan(&Now, &E).unwrap();
		assert_eq!(C.volumes.len(), 2);
		assert_eq!(C.volumes[0], VolumeChange { id: "{AAA}".into(), max_mb: None, remove_immediately: Some(true) });
		assert_eq!(C.volumes[1], VolumeChange { id: "{BBB}".into(), max_mb: Some(500), remove_immediately: None });
		assert_eq!(C.confirm_delete, None);

	}

	#[test]
	fn sizes_are_checked() {

		let Now = settings();
		let With = |T: &str| {
			let mut E = initial_edit(&Now);
			E.volumes[1].size_text = T.into();
			plan(&Now, &E)
		};
		assert_eq!(With("0"), Err(vec![(1, Problem::TooSmall)]));
		assert_eq!(With("1001"), Err(vec![(1, Problem::TooBig(1_000))]));
		assert_eq!(With("1000").map(|c| c.volumes.len()), Ok(1));
		assert_eq!(With("12a"), Err(vec![(1, Problem::NotANumber)]));
		assert_eq!(With("-5"), Err(vec![(1, Problem::NotANumber)]));
		assert_eq!(With("1.5"), Err(vec![(1, Problem::NotANumber)]));
		assert_eq!(With("99999999999999999999"), Err(vec![(1, Problem::TooBig(1_000))]));
		assert_eq!(With(""), Ok(Changes::default()));
		let mut E = initial_edit(&Now);
		E.volumes[0].size_text.clear();
		assert_eq!(plan(&Now, &E), Err(vec![(0, Problem::NotANumber)]));
		let mut Unknown = settings();
		Unknown.volumes[1].capacity_mb = 0;
		let mut E = initial_edit(&Unknown);
		E.volumes[1].size_text = "4000000".into();
		assert!(plan(&Unknown, &E).is_ok());
		E.volumes[1].size_text = "4294967296".into();
		assert!(plan(&Unknown, &E).is_err());

	}

	#[test]
	fn a_confirmation_fixed_by_policy_is_not_written() {

		let mut Now = settings();
		Now.confirm_locked = true;
		let mut E = initial_edit(&Now);
		E.confirm_delete = false;
		assert_eq!(plan(&Now, &E), Ok(Changes::default()));

	}

	#[test]
	fn save_writes_only_on_a_valid_change() {

		let Now = settings();
		let Store = FakeStore { now: Now.clone(), written: RefCell::new(vec![]), fail: false };
		assert_eq!(save(&Store, &Now, &initial_edit(&Now)), Ok(SaveOutcome::Unchanged));
		assert!(Store.written.borrow().is_empty());
		let mut Bad = initial_edit(&Now);
		Bad.volumes[0].size_text = "0".into();
		Bad.confirm_delete = false;
		assert_eq!(save(&Store, &Now, &Bad), Err(SaveError::Invalid(vec![(0, Problem::TooSmall)])));
		assert!(Store.written.borrow().is_empty());
		let mut Good = initial_edit(&Now);
		Good.confirm_delete = false;
		assert_eq!(save(&Store, &Now, &Good), Ok(SaveOutcome::Saved { volumes: 0, confirm: true }));
		assert_eq!(Store.written.borrow().len(), 1);
		assert_eq!(Store.written.borrow()[0].confirm_delete, Some(false));
		let broken = FakeStore { now: Now.clone(), written: RefCell::new(vec![]), fail: true };
		assert_eq!(save(&broken, &Now, &Good), Err(SaveError::Failed("registry refused".into())));

	}

	struct FakeEmpty {
		counts: RefCell<std::collections::VecDeque<anyhow::Result<u64>>>,
		empty_err: Option<&'static str>,
		emptied: RefCell<usize>,
	}

	impl EmptyBackend for FakeEmpty {
		fn count(&self) -> anyhow::Result<u64> {
			self.counts.borrow_mut().pop_front().expect("unexpected count call")
		}
		fn empty(&self) -> anyhow::Result<()> {

			*self.emptied.borrow_mut() += 1;
			match self.empty_err {
				Some(M) => Err(anyhow::anyhow!(M)),
				None => Ok(()),
			}

		}
	}

	#[test]
	fn empty_through_verifies_remaining_items_and_errors() {

		let IsOk = FakeEmpty { counts: RefCell::new([Ok(12), Ok(0)].into()), empty_err: None, emptied: RefCell::new(0) };
		let R = empty_through(&IsOk);
		assert_eq!(R, EmptyReport { before: 12, deleted: 12, left: 0, error: None, unknown: false });
		assert!(R.all_done());
		assert_eq!(*IsOk.emptied.borrow(), 1);

		let Silent = FakeEmpty { counts: RefCell::new([Ok(89), Ok(89)].into()), empty_err: None, emptied: RefCell::new(0) };
		let R = empty_through(&Silent);
		assert_eq!(R, EmptyReport { before: 89, deleted: 0, left: 89, error: None, unknown: false });
		assert!(!R.all_done());

		let Partial = FakeEmpty { counts: RefCell::new([Ok(10), Ok(3)].into()), empty_err: None, emptied: RefCell::new(0) };
		let R = empty_through(&Partial);
		assert_eq!(R, EmptyReport { before: 10, deleted: 7, left: 3, error: None, unknown: false });
		assert!(!R.all_done());

		let Failure = FakeEmpty { counts: RefCell::new([Ok(5), Ok(2)].into()), empty_err: Some("access denied"), emptied: RefCell::new(0) };
		let R = empty_through(&Failure);
		assert_eq!(R, EmptyReport { before: 5, deleted: 3, left: 2, error: Some("access denied".into()), unknown: false });
		assert!(!R.all_done());

		let Already = FakeEmpty { counts: RefCell::new([Ok(0)].into()), empty_err: None, emptied: RefCell::new(0) };
		let R = empty_through(&Already);
		assert!(R.all_done());
		assert_eq!(*Already.emptied.borrow(), 0);

		let FailBefore = FakeEmpty { counts: RefCell::new([Err(anyhow::anyhow!("boom"))].into()), empty_err: None, emptied: RefCell::new(0) };
		let R = empty_through(&FailBefore);
		assert!(R.unknown && !R.all_done() && R.error.as_deref() == Some("boom"));
		assert_eq!(*FailBefore.emptied.borrow(), 0);

		let FailAfter = FakeEmpty { counts: RefCell::new([Ok(4), Err(anyhow::anyhow!("gone"))].into()), empty_err: None, emptied: RefCell::new(0) };
		let R = empty_through(&FailAfter);
		assert!(R.unknown && !R.all_done() && R.error.as_deref() == Some("gone"));

	}
}
