use crate::t;
use crate::status_center::DeleteHistory;
use std::path::PathBuf;

use gpui::*;
use parking_lot::Mutex;
use fw_win::fileops::{Names, Transfer};

#[derive(Debug, Clone)]
pub enum UndoOp {
	Renamed { from: PathBuf, to: PathBuf },
	RenamedAll { dir: PathBuf, pairs: Vec<(String, String)> },
	Created { path: PathBuf },
	CreatedAll { paths: Vec<PathBuf> },
	Transferred { kind: Transfer, pairs: Vec<(PathBuf, PathBuf)> },
	Recycled { pairs: Vec<(PathBuf, PathBuf)> },
	Flattened { dir: PathBuf, rec: crate::ops::Flattened },
	Organized { rec: crate::organizer::Record },
}

static HISTORY: Mutex<History> = Mutex::new(History { undo: Vec::new(), redo: Vec::new(), pending: None });

#[derive(Default)]
struct History {
	undo: Vec<UndoOp>,
	redo: Vec<UndoOp>,
	pending: Option<Replay>,
}

#[derive(Clone, Copy)]
enum Replay {
	Undo,
	Redo,
	Superseded,
}

impl History {
	fn push_undo(&mut self, Op: UndoOp) {

		self.undo.push(Op);
		if self.undo.len() > 50usize {
			self.undo.remove(0);
		}

	}

	fn push(&mut self, Op: UndoOp) {

		self.redo.clear();
		if matches!(self.pending, Some(Replay::Undo)) {
			self.pending = Some(Replay::Superseded);
		}
		self.push_undo(Op);

	}

	fn begin(&mut self, Action: Replay) -> Option<UndoOp> {

		if self.pending.is_some() {
			return None;
		}
		let Op = match Action {
			Replay::Undo => self.undo.pop()?,
			Replay::Redo => self.redo.pop()?,
			Replay::Superseded => return None,
		};
		if matches!(Op, UndoOp::Recycled { .. }) {
			self.pending = Some(Action);
		} else if matches!(Action, Replay::Redo) {
			self.push_undo(Op.clone());
		} else if !matches!(Op, UndoOp::Created { .. } | UndoOp::CreatedAll { .. }) {
			self.redo.push(Op.clone());
		}
		Some(Op)

	}

	fn finish(&mut self, Pairs: Vec<(PathBuf, PathBuf)>) {

		let Action = self.pending.take();
		if Pairs.is_empty() {
			return;
		}
		let Op = UndoOp::Recycled { pairs: Pairs };
		match Action {
			Some(Replay::Undo) => self.redo.push(Op),
			Some(Replay::Redo) => self.push_undo(Op),
			_ => {}
		}

	}
}

#[derive(Default)]
pub(crate) struct RecycleReplay {
	pairs: Vec<(PathBuf, PathBuf)>,
}

impl RecycleReplay {
	pub(crate) fn moved(&mut self, Pairs: Vec<(PathBuf, PathBuf)>) {
		self.pairs = Pairs;
	}
}

impl Drop for RecycleReplay {
	fn drop(&mut self) {
		HISTORY.lock().finish(std::mem::take(&mut self.pairs));
	}
}

pub fn push(Op: UndoOp) {
	HISTORY.lock().push(Op);
}

fn label(Op: &UndoOp) -> &'static str {
	match Op {
		UndoOp::Renamed { .. } | UndoOp::RenamedAll { .. } => t!("Yeniden adlandırma"),
		UndoOp::Created { .. } | UndoOp::CreatedAll { .. } => t!("Oluşturma"),
		UndoOp::Transferred { kind: Transfer::Copy, .. } => t!("Kopyalama"),
		UndoOp::Transferred { kind: Transfer::Move, .. } => t!("Taşıma"),
		UndoOp::Recycled { .. } => t!("Silme"),
		UndoOp::Flattened { .. } => t!("Klasörü düzleştirme"),
		UndoOp::Organized { .. } => t!("Düzenleme"),
	}
}

pub fn next_labels() -> (Option<&'static str>, Option<&'static str>) {

	let H = HISTORY.lock();
	if H.pending.is_some() { return (None, None); }
	(H.undo.last().map(label), H.redo.last().map(label))

}

pub fn undo(Cx: &mut App) {

	let Some(Op) = HISTORY.lock().begin(Replay::Undo) else { return };
	undo_op(Op, Cx);

}

pub fn last_made(Path: &std::path::Path) -> bool {

	let H = HISTORY.lock();
	H.pending.is_none() && top_made(&H.undo, Path)

}

fn top_made(Stack: &[UndoOp], Path: &std::path::Path) -> bool {
	match Stack.last() {
		Some(UndoOp::Transferred { pairs: Pairs, .. } | UndoOp::Recycled { pairs: Pairs }) => Pairs.iter().any(|(_, Made)| Made == Path),
		_ => false,
	}
}

#[cfg(test)]
mod tests {
	use super::{History, PathBuf, Replay, Transfer, UndoOp, by_folder, top_made};

	fn recycled(Name: &str, Bin: &str) -> (PathBuf, PathBuf) {
		(Name.into(), Bin.into())
	}

	#[test]
	fn a_second_undo_uses_the_new_bin_entry_and_only_items_actually_moved() {

		let mut H = History::default();
		let A = recycled("one", "$RA");
		let B = recycled("two", "$RB");
		let c = recycled("one", "$RC");
		H.push(UndoOp::Recycled { pairs: vec![A.clone(), B] });
		H.begin(Replay::Undo).unwrap();
		assert!(H.begin(Replay::Redo).is_none());
		H.finish(vec![A.clone()]);
		let Some(UndoOp::Recycled { pairs: Pairs }) = H.begin(Replay::Redo) else { panic!() };
		assert_eq!(Pairs, vec![A]);
		assert!(H.begin(Replay::Undo).is_none());
		H.finish(vec![c.clone()]);
		let Some(UndoOp::Recycled { pairs: Pairs }) = H.begin(Replay::Undo) else { panic!() };
		assert_eq!(Pairs, vec![c]);
		H.finish(Vec::new());
		assert!(H.begin(Replay::Redo).is_none(), "a failed restore cannot delete a replacement");

	}

	#[test]
	fn a_failed_redelete_does_not_undo_a_consumed_bin_entry() {

		let mut H = History::default();
		let A = recycled("one", "$RA");
		H.push(UndoOp::Recycled { pairs: vec![A.clone()] });
		H.begin(Replay::Undo).unwrap();
		H.finish(vec![A]);
		H.begin(Replay::Redo).unwrap();
		H.finish(Vec::new());
		assert!(H.begin(Replay::Undo).is_none());

	}

	#[test]
	fn a_new_edit_during_restore_still_clears_redo() {

		let mut H = History::default();
		let A = recycled("one", "$RA");
		H.push(UndoOp::Recycled { pairs: vec![A.clone()] });
		H.begin(Replay::Undo).unwrap();
		H.push(UndoOp::Created { path: "another".into() });
		H.finish(vec![A]);
		assert!(H.begin(Replay::Redo).is_none());
		assert!(matches!(H.begin(Replay::Undo), Some(UndoOp::Created { .. })));

	}

	#[test]
	fn a_moved_item_goes_back_under_its_own_name() {

		let P = |s: &str| PathBuf::from(s);
		let Pairs = [("a/photo.jpg", "b/photo (2).jpg"), ("a/kept.jpg", "b/kept.jpg"), ("c/note.txt", "b/note as asked.txt"), ("::{phone}/id1", "b/IMG.jpg")];
		let Groups = by_folder(Pairs.iter().map(|(Was, Is)| (P(Is), P(Was))));
		let (Items, names) = &Groups[&P("a")];
		assert_eq!(*Items, vec![P("b/photo (2).jpg"), P("b/kept.jpg")]);
		assert_eq!(names.len(), 1, "only an item whose name changed gets one");
		assert_eq!(names[&P("b/photo (2).jpg")], "photo.jpg");
		assert_eq!(Groups[&P("c")].1[&P("b/note as asked.txt")], "note.txt");
		assert!(Groups[&P("::{phone}")].1.is_empty(), "a phone's id is not a name");
		let Again = by_folder(Pairs.iter().map(|(Was, Is)| (P(Was), P(Is))));
		assert_eq!(Again[&P("b")].1[&P("a/photo.jpg")], "photo (2).jpg");
		assert_eq!(Again[&P("b")].1.len(), 2);

	}

	#[test]
	fn the_undo_button_of_a_card_needs_its_own_record_on_top_of_the_stack() {

		let Made = PathBuf::from(r"C:\fw-test-card\made.bin");
		let Copy = UndoOp::Transferred { kind: Transfer::Copy, pairs: vec![(PathBuf::from(r"C:\fw-test-card\src.bin"), Made.clone())] };
		let Bin = UndoOp::Recycled { pairs: vec![(PathBuf::from(r"C:\fw-test-card\gone.bin"), PathBuf::from(r"C:\$Recycle.Bin\S-1\$R123.bin"))] };
		assert!(!top_made(&[], &Made), "an empty stack");
		assert!(top_made(&[Copy.clone()], &Made));
		assert!(!top_made(&[Copy.clone()], std::path::Path::new(r"C:\fw-test-card\src.bin")), "the source is not what the copy made");
		assert!(top_made(std::slice::from_ref(&Bin), std::path::Path::new(r"C:\$Recycle.Bin\S-1\$R123.bin")));
		assert!(!top_made(&[Copy.clone(), UndoOp::Created { path: PathBuf::from(r"C:\fw-test-card\other") }], &Made));
		assert!(top_made(&[Bin, Copy], &Made));

	}
}

pub fn forget_organized(Token: u64) -> bool {

	let mut H = HISTORY.lock();
	let Some(I) = H.undo.iter().rposition(|Op| matches!(Op, UndoOp::Organized { rec } if rec.token == Token)) else { return false };
	let Op = H.undo.remove(I);
	H.redo.push(Op);
	true

}

fn by_folder(Pairs: impl Iterator<Item = (PathBuf, PathBuf)>) -> std::collections::BTreeMap<PathBuf, (Vec<PathBuf>, Names)> {

	let mut Groups: std::collections::BTreeMap<PathBuf, (Vec<PathBuf>, Names)> = Default::default();
	for (Now, To) in Pairs {
		let Some(Parent) = To.parent() else { continue };
		let (Items, names) = Groups.entry(Parent.to_path_buf()).or_default();
		if To.file_name() != Now.file_name() && !crate::status_center::is_shell_name(&Now) && !crate::status_center::is_shell_name(&To) {
			if let Some(Name) = To.file_name() {
				names.insert(Now.clone(), Name.into());
			}
		}
		Items.push(Now);
	}
	Groups

}

pub(crate) fn reversed(Pairs: &[(String, String)]) -> Vec<(String, String)> {
	Pairs.iter().map(|(Old, New)| (New.clone(), Old.clone())).collect()
}

fn rename_batch(Title: &str, Dir: PathBuf, Pairs: Vec<(String, String)>, Cx: &mut App) {
	crate::status_center::start(Cx, format!("{Title} {}", crate::i18n::items(Pairs.len())), move |_| {
		let (_, Errors) = crate::bulk_rename::rename_all(&Dir, &Pairs);
		anyhow::ensure!(Errors.is_empty(), "{}", Errors.join("\n"));
		Ok(true)
	});
}

fn undo_op(Op: UndoOp, Cx: &mut App) {
	match Op {
		UndoOp::RenamedAll { dir: Dir, pairs: Pairs } => rename_batch(t!("Geri alınıyor: yeniden adlandırma →"), Dir, reversed(&Pairs), Cx),
		UndoOp::Renamed { from: From, to: To } => {
			let Name = From.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
			crate::status_center::start(Cx, format!("{} {Name}", t!("Geri alınıyor: yeniden adlandırma →")), move |_| {
				fw_win::fileops::rename(&To, &Name)
			});
		}
		UndoOp::Created { path: Path } => crate::status_center::delete_ex(Cx, vec![Path], false, DeleteHistory::Ignore),
		UndoOp::CreatedAll { paths: Paths } => crate::status_center::delete_ex(Cx, Paths, false, DeleteHistory::Ignore),
		UndoOp::Transferred { kind: Transfer::Copy, pairs: Pairs } => {
			crate::status_center::delete_ex(Cx, Pairs.into_iter().map(|(_, Dst)| Dst).collect(), false, DeleteHistory::Ignore)
		}
		UndoOp::Transferred { kind: Transfer::Move, pairs: Pairs } => {
			for (Dir, (Items, names)) in by_folder(Pairs.into_iter().map(|(Src, Dst)| (Dst, Src))) {
				crate::status_center::transfer_replayed(Cx, Transfer::Move, Items, Dir, names);
			}
		}
		UndoOp::Recycled { pairs: Pairs } => {
			let mut Replay = RecycleReplay::default();
			let N = Pairs.len();
			crate::status_center::start(Cx, format!("{} {}", t!("Geri dönüşüm kutusundan geri yükleniyor:"), crate::i18n::items(N)), move |T| {
				let Cancel = T.cancel.clone();
				let R = fw_win::recycle::restore_moved(&Pairs, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed));
				let Restored = !R.done.is_empty();
				Replay.moved(R.done);
				if !R.taken.is_empty() {
					let Wanted: Vec<String> = R.taken.iter().map(|(_, Bin)| Bin.to_string_lossy().into_owned()).collect();
					let Items = fw_win::recycle::items_by_keys(&Wanted)?;
					anyhow::ensure!(Items.len() == Wanted.len(), t!("öğeler geri dönüşüm kutusunda bulunamadı"));
					fw_win::recycle::restore(&Items)?;
				}
				anyhow::ensure!(Restored || !R.taken.is_empty() || R.gone == 0, t!("öğeler geri dönüşüm kutusunda bulunamadı"));
				Ok(true)
			});
		}
		UndoOp::Flattened { dir: Dir, rec: Rec } => {
			let Name = fw_core::history::display_name(&Dir);
			crate::status_center::start(Cx, format!("{} {Name}", t!("Geri alınıyor: düzleştirme →")), move |_| crate::ops::unflatten(&Rec));
		}
		UndoOp::Organized { rec: Rec } => crate::organizer::undo_run(Rec, None, Cx),
	}
}

pub fn redo(Cx: &mut App) {

	let Some(Op) = HISTORY.lock().begin(Replay::Redo) else { return };
	match Op {
		UndoOp::RenamedAll { dir: Dir, pairs: Pairs } => rename_batch(t!("Yineleniyor: yeniden adlandırma →"), Dir, Pairs, Cx),
		UndoOp::Renamed { from: From, to: To } => {
			let Name = To.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
			crate::status_center::start(Cx, format!("{} {Name}", t!("Yineleniyor: yeniden adlandırma →")), move |_| {
				fw_win::fileops::rename(&From, &Name)
			});
		}
		UndoOp::Created { .. } | UndoOp::CreatedAll { .. } => {}
		UndoOp::Transferred { kind: Kind, pairs: Pairs } => {
			for (Dir, (Items, names)) in by_folder(Pairs.into_iter()) {
				crate::status_center::transfer_replayed(Cx, Kind, Items, Dir, names);
			}
		}
		UndoOp::Recycled { pairs: Pairs } => {
			crate::status_center::delete_ex(Cx, Pairs.into_iter().map(|(Orig, _)| Orig).collect(), false, DeleteHistory::Redo(RecycleReplay::default()))
		}
		UndoOp::Flattened { dir: Dir, rec: Rec } => {
			let Name = fw_core::history::display_name(&Dir);
			crate::status_center::start(Cx, format!("{} {Name}", t!("Yineleniyor: düzleştirme →")), move |_| crate::ops::reflatten(&Rec));
		}
		UndoOp::Organized { rec: Rec } => crate::organizer::redo_run(Rec, Cx),
	}

}
