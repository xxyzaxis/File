use fw_core::desktop::grid::Cell;
use fw_core::desktop::items::ItemId;
use fw_win::fileops::Transfer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accepts {
	Folder,
	Program,
	RecycleBin,
	Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Over {
	pub id: ItemId,
	pub accepts: Accepts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropAction {
	MoveIcons { cell: Cell },
	HandTo { target: ItemId, accepts: Accepts },
	TakeIn,
	Reject(Why),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
	OutsideCanvas,
	ReadOnly,
	IntoItself,
	NotFiles,
}

pub struct Where<'a> {
	pub over: Option<&'a Over>,
	pub cell: Option<Cell>,
}

pub fn decide_icons(Dragged: &[ItemId], At: &Where, AllFiles: bool, ReadOnly: bool) -> DropAction {

	if let Some(Over) = At.over {
		let Itself = Dragged.contains(&Over.id);
		if !Itself && AllFiles {
			match Over.accepts {
				Accepts::Folder | Accepts::RecycleBin if ReadOnly => return DropAction::Reject(Why::ReadOnly),
				Accepts::Folder | Accepts::RecycleBin | Accepts::Program => return DropAction::HandTo { target: Over.id.clone(), accepts: Over.accepts },
				Accepts::Nothing => {}
			}
		}
	}
	match At.cell {
		Some(cell) => DropAction::MoveIcons { cell },
		None => DropAction::Reject(Why::OutsideCanvas),
	}

}

pub fn decide_external(FromHere: bool, DraggedHere: &[ItemId], At: &Where, ReadOnly: bool) -> DropAction {

	if let Some(Over) = At.over {
		let Itself = DraggedHere.contains(&Over.id);
		if !Itself {
			match Over.accepts {
				Accepts::Folder | Accepts::RecycleBin if ReadOnly => return DropAction::Reject(Why::ReadOnly),
				Accepts::Folder | Accepts::RecycleBin | Accepts::Program => return DropAction::HandTo { target: Over.id.clone(), accepts: Over.accepts },
				Accepts::Nothing => {}
			}
		} else if FromHere && matches!(Over.accepts, Accepts::Folder) {
			return match At.cell {
				Some(cell) => DropAction::MoveIcons { cell },
				None => DropAction::Reject(Why::IntoItself),
			};
		}
	}
	if FromHere {
		return match At.cell {
			Some(cell) => DropAction::MoveIcons { cell },
			None => DropAction::Reject(Why::OutsideCanvas),
		};
	}
	if At.cell.is_none() && At.over.is_none() {
		return DropAction::Reject(Why::OutsideCanvas);
	}
	if ReadOnly { DropAction::Reject(Why::ReadOnly) } else { DropAction::TakeIn }

}

pub fn lights_up(Dragged: &[ItemId], Over: &Over, AllFiles: bool, ReadOnly: bool) -> bool {

	let At = Where { over: Some(Over), cell: Some(Cell::new(0, 0)) };
	matches!(decide_icons(Dragged, &At, AllFiles, ReadOnly), DropAction::HandTo { .. })

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
	Refused,
	Copy,
	Move,
}

pub fn effect_of(Action: &DropAction, TakeIn: Transfer, IntoFolder: Option<Transfer>) -> Effect {

	let Of = |T: Transfer| match T {
		Transfer::Copy => Effect::Copy,
		Transfer::Move => Effect::Move,
	};
	match Action {
		DropAction::Reject(_) => Effect::Refused,
		DropAction::MoveIcons { .. } => Effect::Move,
		DropAction::TakeIn => Of(TakeIn),
		DropAction::HandTo { accepts: Accepts::Folder, .. } => IntoFolder.map_or(Effect::Refused, Of),
		DropAction::HandTo { accepts: Accepts::RecycleBin, .. } => Effect::Move,
		DropAction::HandTo { accepts: Accepts::Program, .. } => Effect::Copy,
		DropAction::HandTo { accepts: Accepts::Nothing, .. } => Effect::Refused,
	}

}

pub fn accepts_of(IsDir: bool, IsShortcutOrProgram: bool, IsRecycleBin: bool, IsVirtual: bool) -> Accepts {
	if IsRecycleBin {
		Accepts::RecycleBin
	} else if IsVirtual {
		Accepts::Nothing
	} else if IsDir {
		Accepts::Folder
	} else if IsShortcutOrProgram {
		Accepts::Program
	} else {
		Accepts::Nothing
	}
}

pub fn is_program_name(Name: &str) -> bool {

	let Lower = Name.to_lowercase();
	[".exe", ".lnk", ".bat", ".cmd", ".com"].iter().any(|E| Lower.ends_with(E))

}

#[cfg(test)]
mod tests {
	use super::*;

	fn id(N: &str) -> ItemId {
		ItemId::user(N)
	}
	fn over(N: &str, A: Accepts) -> Over {
		Over { id: id(N), accepts: A }
	}
	const C: Cell = Cell::new(3, 4);

	#[test]
	fn icons_dropped_on_an_empty_cell_move() {

		let At = Where { over: None, cell: Some(C) };
		assert_eq!(decide_icons(&[id("a")], &At, true, false), DropAction::MoveIcons { cell: C });
		assert_eq!(decide_icons(&[id("a")], &At, true, true), DropAction::MoveIcons { cell: C });
		let Out = Where { over: None, cell: None };
		assert_eq!(decide_icons(&[id("a")], &Out, true, false), DropAction::Reject(Why::OutsideCanvas));

	}

	#[test]
	fn icons_dropped_on_themselves_or_on_something_that_takes_nothing_move_to_that_cell() {

		let Itself = over("a", Accepts::Folder);
		let At = Where { over: Some(&Itself), cell: Some(C) };
		assert_eq!(decide_icons(&[id("a"), id("b")], &At, true, false), DropAction::MoveIcons { cell: C }, "onto itself");
		let Doc = over("doc.txt", Accepts::Nothing);
		let At = Where { over: Some(&Doc), cell: Some(C) };
		assert_eq!(decide_icons(&[id("a")], &At, true, false), DropAction::MoveIcons { cell: C }, "the store finds the nearest free cell");

	}

	#[test]
	fn icons_dropped_on_a_folder_a_program_or_the_bin_are_handed_over() {
		for (A, Name) in [(Accepts::Folder, "dir"), (Accepts::Program, "app.exe"), (Accepts::RecycleBin, "bin")] {
			let O = over(Name, A);
			let At = Where { over: Some(&O), cell: Some(C) };
			assert_eq!(decide_icons(&[id("a")], &At, true, false), DropAction::HandTo { target: id(Name), accepts: A });
		}
	}

	#[test]
	fn the_read_only_preview_hands_files_to_programs_but_not_into_folders_or_the_bin() {

		let Prog = over("app.exe", Accepts::Program);
		let At = Where { over: Some(&Prog), cell: Some(C) };
		assert!(matches!(decide_icons(&[id("a")], &At, true, true), DropAction::HandTo { .. }));
		for A in [Accepts::Folder, Accepts::RecycleBin] {
			let O = over("x", A);
			let At = Where { over: Some(&O), cell: Some(C) };
			assert_eq!(decide_icons(&[id("a")], &At, true, true), DropAction::Reject(Why::ReadOnly));
		}

	}

	#[test]
	fn virtual_items_can_be_moved_but_not_handed_to_a_folder() {

		let Dir = over("dir", Accepts::Folder);
		let At = Where { over: Some(&Dir), cell: Some(C) };
		let ThisPc = ItemId::virtual_item(fw_core::desktop::virtuals::VirtualKind::ThisPc);
		assert_eq!(decide_icons(&[ThisPc], &At, false, false), DropAction::MoveIcons { cell: C });

	}

	#[test]
	fn files_from_outside_on_an_empty_place_are_taken_in_unless_read_only() {

		let At = Where { over: None, cell: Some(C) };
		assert_eq!(decide_external(false, &[], &At, false), DropAction::TakeIn);
		assert_eq!(decide_external(false, &[], &At, true), DropAction::Reject(Why::ReadOnly));
		let Out = Where { over: None, cell: None };
		assert_eq!(decide_external(false, &[], &Out, false), DropAction::Reject(Why::OutsideCanvas));
		let Doc = over("d.txt", Accepts::Nothing);
		let At = Where { over: Some(&Doc), cell: Some(C) };
		assert_eq!(decide_external(false, &[], &At, false), DropAction::TakeIn);

	}

	#[test]
	fn files_from_outside_on_a_folder_a_program_or_the_bin_are_handed_over() {

		let Dir = over("dir", Accepts::Folder);
		let At = Where { over: Some(&Dir), cell: Some(C) };
		assert_eq!(decide_external(false, &[], &At, false), DropAction::HandTo { target: id("dir"), accepts: Accepts::Folder });
		assert_eq!(decide_external(false, &[], &At, true), DropAction::Reject(Why::ReadOnly));
		let Prog = over("p.lnk", Accepts::Program);
		let At = Where { over: Some(&Prog), cell: Some(C) };
		assert!(matches!(decide_external(false, &[], &At, true), DropAction::HandTo { .. }));

	}

	#[test]
	fn our_own_items_that_come_back_are_moves_not_copies() {

		let At = Where { over: None, cell: Some(C) };
		assert_eq!(decide_external(true, &[id("a")], &At, false), DropAction::MoveIcons { cell: C });
		assert_eq!(decide_external(true, &[id("a")], &At, true), DropAction::MoveIcons { cell: C }, "also read-only: only the layout changes");
		let Me = over("a", Accepts::Folder);
		let At = Where { over: Some(&Me), cell: Some(C) };
		assert_eq!(decide_external(true, &[id("a")], &At, false), DropAction::MoveIcons { cell: C });
		let At = Where { over: Some(&Me), cell: None };
		assert_eq!(decide_external(true, &[id("a")], &At, false), DropAction::Reject(Why::IntoItself));
		let Other = over("b", Accepts::Folder);
		let At = Where { over: Some(&Other), cell: Some(C) };
		assert!(matches!(decide_external(true, &[id("a")], &At, false), DropAction::HandTo { .. }));

	}

	#[test]
	fn only_a_target_that_will_take_the_files_lights_up() {

		let Dir = over("dir", Accepts::Folder);
		let Prog = over("app.exe", Accepts::Program);
		let Doc = over("d.txt", Accepts::Nothing);
		assert!(lights_up(&[id("a")], &Dir, true, false));
		assert!(!lights_up(&[id("a")], &Dir, true, true), "read-only: the folder does not take them, so it is not lit");
		assert!(lights_up(&[id("a")], &Prog, true, true), "a program is still handed the files");
		assert!(!lights_up(&[id("a")], &Doc, true, false));
		assert!(!lights_up(&[id("dir")], &Dir, true, false), "not onto itself");
		assert!(!lights_up(&[id("a")], &Dir, false, false), "virtual items cannot be handed to a folder");

	}

	#[test]
	fn the_pointer_never_promises_what_the_drop_will_not_do() {

		let AtCell = Where { over: None, cell: Some(C) };
		let Dir = over("dir", Accepts::Folder);
		let OnDir = Where { over: Some(&Dir), cell: Some(C) };
		let Prog = over("p.exe", Accepts::Program);
		let OnProg = Where { over: Some(&Prog), cell: Some(C) };
		let Bin = over("bin", Accepts::RecycleBin);
		let OnBin = Where { over: Some(&Bin), cell: Some(C) };
		let Out = Where { over: None, cell: None };
		let E = |A: &DropAction, T: Transfer, F: Option<Transfer>| effect_of(A, T, F);
		assert_eq!(E(&decide_external(false, &[], &AtCell, false), Transfer::Move, None), Effect::Move);
		assert_eq!(E(&decide_external(false, &[], &AtCell, false), Transfer::Copy, None), Effect::Copy);
		assert_eq!(E(&decide_external(false, &[], &OnDir, false), Transfer::Move, Some(Transfer::Copy)), Effect::Copy, "the folder's own rule, not the desktop's");
		assert_eq!(E(&decide_external(false, &[], &OnBin, false), Transfer::Copy, None), Effect::Move);
		assert_eq!(E(&decide_external(false, &[], &Out, false), Transfer::Copy, None), Effect::Refused);
		assert_eq!(E(&decide_external(false, &[], &AtCell, true), Transfer::Move, None), Effect::Refused);
		assert_eq!(E(&decide_external(false, &[], &OnDir, true), Transfer::Move, Some(Transfer::Move)), Effect::Refused);
		assert_eq!(E(&decide_external(false, &[], &OnBin, true), Transfer::Move, None), Effect::Refused);
		assert_eq!(E(&decide_external(false, &[], &OnProg, true), Transfer::Move, None), Effect::Copy);
		assert_eq!(E(&decide_external(false, &[], &OnProg, false), Transfer::Move, None), Effect::Copy);
		assert_eq!(E(&decide_external(false, &[], &OnDir, false), Transfer::Move, None), Effect::Refused);

	}

	#[test]
	fn target_kinds() {

		assert_eq!(accepts_of(true, false, false, false), Accepts::Folder);
		assert_eq!(accepts_of(false, true, false, false), Accepts::Program);
		assert_eq!(accepts_of(false, false, false, false), Accepts::Nothing);
		assert_eq!(accepts_of(true, false, true, true), Accepts::RecycleBin);
		assert_eq!(accepts_of(true, false, false, true), Accepts::Nothing, "This PC takes nothing");
		assert!(is_program_name("Setup.EXE") && is_program_name("Chrome.lnk") && !is_program_name("notes.txt"));

	}
}
