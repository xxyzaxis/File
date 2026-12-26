use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::*;
use fw_core::Entry;
use fw_core::history::Location;
use fw_win::shellfolder::ShellChild;

use super::FolderView;

pub(super) const MERGE_WAIT: Duration = Duration::from_millis(400);

const KEPT_FOLDERS: usize = 24;

static KEPT: Mutex<Vec<(String, Arc<Vec<ShellChild>>)>> = Mutex::new(Vec::new());

pub(super) fn remember_listing(Parsing: &str, Items: &[ShellChild]) {

	let Ok(mut Kept) = KEPT.lock() else { return };
	Kept.retain(|(P, _)| !P.eq_ignore_ascii_case(Parsing));
	Kept.push((Parsing.to_string(), Arc::new(Items.to_vec())));
	let Over = Kept.len().saturating_sub(KEPT_FOLDERS);
	Kept.drain(..Over);

}

pub(super) fn kept_listing(Parsing: &str) -> Option<Arc<Vec<ShellChild>>> {
	KEPT.lock().ok()?.iter().rev().find(|(P, _)| P.eq_ignore_ascii_case(Parsing)).map(|(_, L)| L.clone())
}

pub(super) fn entry_of(C: &ShellChild) -> Entry {

	let Kind = if C.is_folder { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File };
	Entry::new(&C.name, Kind, C.size.unwrap_or(0), C.modified_ms.unwrap_or(0), C.created_ms.unwrap_or(0), 0)

}

fn same_item(A: &ShellChild, B: &ShellChild) -> bool {
	A.name == B.name && A.size == B.size && A.modified_ms == B.modified_ms && A.created_ms == B.created_ms && A.is_folder == B.is_folder && A.fs_path == B.fs_path
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Merge {
	pub items: Vec<ShellChild>,
	pub from_old: Vec<Option<usize>>,
	pub added: usize,
	pub removed: usize,
	pub changed: usize,
	pub kept: usize,
}

impl Merge {
	pub fn is_same(&self) -> bool {
		self.added == 0 && self.removed == 0 && self.changed == 0
	}
}

pub(super) fn merge_shell_listing(Old: &[ShellChild], Found: Vec<ShellChild>) -> Merge {

	let mut Fresh: HashMap<&str, usize> = HashMap::with_capacity(Found.len());
	for (I, C) in Found.iter().enumerate() {
		Fresh.entry(C.parsing.as_str()).or_insert(I);
	}
	let mut M = Merge::default();
	let mut Taken: HashSet<usize> = HashSet::with_capacity(Found.len());
	for (Oi, O) in Old.iter().enumerate() {
		match Fresh.get(O.parsing.as_str()) {
			Some(&Ni) if Taken.insert(Ni) => {
				let N = &Found[Ni];
				if same_item(O, N) {
					M.items.push(O.clone());
					M.from_old.push(Some(Oi));
					M.kept += 1;
				} else {
					M.items.push(N.clone());
					M.from_old.push(None);
					M.changed += 1;
				}
			}
			_ => M.removed += 1,
		}
	}
	let mut Seen: HashSet<&str> = Old.iter().map(|O| O.parsing.as_str()).collect();
	for C in &Found {
		if Seen.insert(C.parsing.as_str()) {
			M.items.push(C.clone());
			M.from_old.push(None);
			M.added += 1;
		}
	}
	M

}

impl FolderView {
	pub(super) fn shell_merge_applies(&self) -> bool {
		matches!(self.location(), Location::Shell { parsing, .. } if !parsing.is_empty()) && self.error.is_none() && (!self.loading || !self.entries.is_empty())
	}

	pub(super) fn shell_merge_soon(&mut self, Cx: &mut Context<Self>) {

		let Generation = self.generation;
		self.shell_merge_wait = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(MERGE_WAIT).await;
			let _ = This.update(Cx, |V, Cx| {
				V.shell_merge_wait = None;
				if V.generation == Generation {
					V.shell_merge_now(Cx);
				}
			});
		}));

	}

	fn shell_merge_now(&mut self, Cx: &mut Context<Self>) {

		let Location::Shell { parsing: Parsing, .. } = self.location().clone() else { return };
		if self.loading {
			self.shell_merge_soon(Cx);
			return;
		}
		let Generation = self.generation;
		let Cancel = self.cancel.clone();
		let AskedBefore = crate::image_cache::DEVICE_THUMB_REQUESTS.load(Ordering::Relaxed);
		let Started = Instant::now();
		log::debug!("shell merge: reading {Parsing} again in the background ({} items shown)", self.shell_items.len());
		let (Tx, Rx) = futures::channel::oneshot::channel::<anyhow::Result<Vec<ShellChild>>>();
		let P = Parsing.clone();
		let Spawned = std::thread::Builder::new().name("fw-shell-merge".into()).spawn(move || {
			let mut Found = Vec::new();
			let R = fw_win::shellfolder::list(&P, &|| Cancel.load(Ordering::Relaxed), &mut |Batch| Found.extend(Batch)).map(|_| Found);
			let _ = Tx.send(R);
		});
		if Spawned.is_err() {
			return;
		}
		self.shell_merge_task = Some(Cx.spawn(async move |This, Cx| {
			let Ok(Found) = Rx.await else { return };
			let _ = This.update(Cx, |V, Cx| {
				V.shell_merge_task = None;
				if V.generation != Generation {
					return;
				}
				match Found {
					Ok(Found) => V.apply_shell_merge(&Parsing, Found, Started, AskedBefore, Cx),
					Err(E) => log::info!("shell merge: {Parsing} could not be read again: {E:#}"),
				}
			});
		}));

	}

	fn apply_shell_merge(&mut self, Parsing: &str, Found: Vec<ShellChild>, Started: Instant, AskedBefore: u64, Cx: &mut Context<Self>) {

		let M = merge_shell_listing(&self.shell_items, Found);
		let Retried = self.images.update(Cx, |C, _| C.retry_failed_device_thumbs());
		self.shell_merges += 1;
		log::debug!(
			"shell merge: {Parsing}: {} kept, {} added, {} changed, {} removed, {Retried} failed pictures to ask again, in {} ms ({} pictures asked meanwhile)",
			M.kept,
			M.added,
			M.changed,
			M.removed,
			Started.elapsed().as_millis(),
			crate::image_cache::DEVICE_THUMB_REQUESTS.load(Ordering::Relaxed).saturating_sub(AskedBefore)
		);
		if M.is_same() {
			remember_listing(Parsing, &self.shell_items);
			if Retried > 0 {
				Cx.notify();
			}
			return;
		}
		let Entries: Vec<Entry> = M
			.items
			.iter()
			.zip(&M.from_old)
			.map(|(C, From)| From.and_then(|I| self.entries.get(I).cloned()).unwrap_or_else(|| entry_of(C)))
			.collect();
		remember_listing(Parsing, &M.items);
		self.shell_items = M.items;
		self.soft_started = Started;
		self.swap_in(Entries, None, None, None, Cx);

	}

	pub(crate) fn remove_shell_items(&mut self, Parsings: &HashSet<String>, Cx: &mut Context<Self>) {

		if !matches!(self.location(), Location::Shell { .. }) || self.shell_items.len() != self.entries.len() {
			self.refresh(Cx);
			return;
		}
		let Gone = |C: &ShellChild| Parsings.contains(&C.parsing) || C.fs_path.as_ref().is_some_and(|P| Parsings.contains(&*P.to_string_lossy()));
		let Keep: Vec<bool> = self.shell_items.iter().map(|C| !Gone(C)).collect();
		let Removed = Keep.iter().filter(|K| !**K).count();
		if Removed == 0 {
			self.refresh(Cx);
			return;
		}
		log::debug!("shell merge: {Removed} deleted items taken out of the list, nothing read again");
		let Entries: Vec<Entry> = self.entries.iter().zip(&Keep).filter(|(_, K)| **K).map(|(E, _)| E.clone()).collect();
		let mut K = Keep.iter();
		self.shell_items.retain(|_| *K.next().unwrap_or(&true));
		if let Location::Shell { parsing: Parsing, .. } = self.location().clone() {
			remember_listing(&Parsing, &self.shell_items);
		}
		self.soft_started = Instant::now();
		self.swap_in(Entries, None, None, None, Cx);

	}
}

#[cfg(test)]
mod tests {
	use super::{kept_listing, merge_shell_listing, remember_listing};
	use fw_win::shellfolder::ShellChild;

	fn item(Id: u32, Name: &str, Size: u64, T: i64) -> ShellChild {
		ShellChild {
			name: Name.into(),
			parsing: format!(r"::{{20D04FE0-3AEA-1069-A2D8-08002B30309D}}\\\?\usb#phone\SID-{{10001,,1}}\{{{Id:08X}-0000-0000-0000-000000000000}}"),
			is_folder: false,
			fs_path: None,
			size: Some(Size),
			modified_ms: Some(T),
			created_ms: Some(T),
		}
	}

	#[test]
	fn a_new_reading_keeps_the_unchanged_items_and_puts_in_only_the_differences() {

		let Old = vec![item(1, "a.jpg", 10, 1), item(2, "b.jpg", 20, 2), item(3, "c.jpg", 30, 3)];
		let Found = vec![item(4, "d.jpg", 40, 4), item(3, "c.jpg", 31, 5), item(1, "a.jpg", 10, 1)];
		let M = merge_shell_listing(&Old, Found);
		assert_eq!((M.kept, M.changed, M.added, M.removed), (1, 1, 1, 1));
		let Names: Vec<&str> = M.items.iter().map(|C| C.name.as_str()).collect();
		assert_eq!(Names, ["a.jpg", "c.jpg", "d.jpg"], "the old items keep their places, the new ones come after them");
		assert_eq!(M.from_old, [Some(0), None, None], "only the unchanged one is taken over as it was");
		assert_eq!(M.items[1].size, Some(31), "a changed item is the new reading's");
		assert!(!M.is_same());

	}

	#[test]
	fn the_same_folder_read_again_changes_nothing() {

		let Old = vec![item(1, "a.jpg", 10, 1), item(2, "b.jpg", 20, 2)];
		let M = merge_shell_listing(&Old, Old.iter().rev().cloned().collect());
		assert!(M.is_same());
		assert_eq!(M.from_old, [Some(0), Some(1)]);
		let M = merge_shell_listing(&Old, vec![item(1, "a.jpg", 10, 1), item(1, "a.jpg", 10, 1), item(2, "b.jpg", 20, 2)]);
		assert!(M.is_same(), "{M:?}");
		assert_eq!(M.items.len(), 2);
		assert!(merge_shell_listing(&[], Vec::new()).is_same());
		let Gone = merge_shell_listing(&Old, Vec::new());
		assert_eq!((Gone.removed, Gone.items.len()), (2, 0));

	}

	#[test]
	fn a_folder_left_and_come_back_to_shows_its_last_listing() {

		let A = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#phone-test-kept\SID-1\{0009}";
		assert!(kept_listing(A).is_none());
		remember_listing(A, &[item(1, "a.jpg", 10, 1)]);
		remember_listing(A, &[item(1, "a.jpg", 10, 1), item(2, "b.jpg", 20, 2)]);
		let Kept = kept_listing(&A.to_uppercase()).expect("kept, found without regard to case");
		assert_eq!(Kept.len(), 2, "the last one");
		for I in 0..super::KEPT_FOLDERS {
			remember_listing(&format!("{A}-other-{I}"), &[]);
		}
		assert!(kept_listing(A).is_none(), "the oldest goes beyond the limit");

	}
}
