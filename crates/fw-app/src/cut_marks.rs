use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fw_win::fileops::Transfer;

struct Marks {
	paths: HashSet<PathBuf>,
	seq: Option<u32>,
}

static MARKS: Mutex<Option<Marks>> = Mutex::new(None);

pub fn cutting(Paths: Option<&[PathBuf]>) {

	let mut M = MARKS.lock().unwrap_or_else(|E| E.into_inner());
	*M = Paths.map(|P| Marks { paths: P.iter().cloned().collect(), seq: None });

}

pub fn written(Paths: &[PathBuf]) {

	let mut M = MARKS.lock().unwrap_or_else(|E| E.into_inner());
	if let Some(Marks) = M.as_mut()
		&& Marks.seq.is_none()
		&& Paths.iter().all(|P| Marks.paths.contains(P))
	{
		Marks.seq = Some(fw_win::clipboard::sequence());
	}

}

pub fn any() -> bool {

	let mut M = MARKS.lock().unwrap_or_else(|E| E.into_inner());
	if let Some(Marks) = M.as_ref()
		&& let Some(Seq) = Marks.seq
		&& Seq != fw_win::clipboard::sequence()
	{
		*M = None;
	}
	M.is_some()

}

pub fn is_cut(path: &Path) -> bool {
	MARKS.lock().unwrap_or_else(|E| E.into_inner()).as_ref().is_some_and(|M| M.paths.contains(path))
}

pub fn cancel() -> bool {

	let Paths: Vec<PathBuf> = {
		let mut M = MARKS.lock().unwrap_or_else(|E| E.into_inner());
		if let Some(Marks) = M.as_ref()
			&& let Some(Seq) = Marks.seq
			&& Seq != fw_win::clipboard::sequence()
		{
			*M = None;
		}
		match M.take() {
			Some(Marks) => Marks.paths.into_iter().collect(),
			None => return false,
		}
	};
	empty_if_cut(Paths);
	true

}

pub fn pasted(Kind: Transfer, Paths: &[PathBuf]) {

	if Kind != Transfer::Move {
		return;
	}
	forget(Paths);
	empty_if_cut(Paths.to_vec());

}

fn forget(Paths: &[PathBuf]) {

	let mut M = MARKS.lock().unwrap_or_else(|E| E.into_inner());
	if M.as_ref().is_some_and(|Marks| Paths.iter().any(|P| Marks.paths.contains(P))) {
		*M = None;
	}

}

fn empty_if_cut(Paths: Vec<PathBuf>) {
	fw_win::sta::run_clipboard(move |Owner| {
		let Clip = fw_win::clipboard::get_files(Owner).map_err(|E| log::warn!("clipboard: {E:#}")).ok().flatten();
		if Clip.is_some_and(|(Clip, Kind)| is_our_cut(&Clip, Kind, &Paths))
			&& let Err(E) = fw_win::clipboard::clear(Owner)
		{
			log::warn!("clipboard: {E:#}");
		}
	});
}

fn is_our_cut(Clip: &[PathBuf], Kind: Transfer, Paths: &[PathBuf]) -> bool {
	Kind == Transfer::Move && Clip.len() == Paths.len() && Clip.iter().all(|P| Paths.contains(P))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_the_same_files_to_be_moved_are_our_cut() {

		let Paths = vec![PathBuf::from(r"C:\a\one.txt"), PathBuf::from(r"C:\a\two.txt")];
		assert!(is_our_cut(&Paths, Transfer::Move, &Paths));
		assert!(is_our_cut(&Paths.iter().rev().cloned().collect::<Vec<_>>(), Transfer::Move, &Paths), "the order on the clipboard does not matter");
		assert!(!is_our_cut(&Paths, Transfer::Copy, &Paths), "a copy is not a pending move");
		assert!(!is_our_cut(&Paths[..1], Transfer::Move, &Paths), "fewer files are another cut");
		assert!(!is_our_cut(&[PathBuf::from(r"C:\a\one.txt"), PathBuf::from(r"C:\b\three.txt")], Transfer::Move, &Paths), "other files are another program's");

	}

	#[test]
	fn a_pasted_cut_loses_its_marks_and_another_cut_keeps_them() {

		let Cut = vec![PathBuf::from(r"C:\a\one.txt"), PathBuf::from(r"C:\a\two.txt")];
		cutting(Some(&Cut));
		forget(&[PathBuf::from(r"C:\b\other.txt")]);
		assert!(is_cut(&Cut[0]), "a paste of other items leaves this cut as it was");
		forget(&Cut);
		assert!(!is_cut(&Cut[0]) && !is_cut(&Cut[1]), "once moved, the items are no longer drawn as cut");

	}
}
