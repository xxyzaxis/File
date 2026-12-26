pub const LIST_W: f32 = 296.0;
pub const ICON: f32 = 56.0;
pub const ROW_H: f32 = 34.0;
pub const JUMP_MAX: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	App,
	Program,
	File,
	Folder,
	Link,
	Web,
	Setting,
	Answer,
	StartMain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
	Open,
	Admin,
	Location,
	PinStart,
	UnpinStart,
	PinDock,
	UnpinDock,
	Uninstall,
	OpenWith,
	CopyPath,
	CopyLink,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
	pub has_program: bool,
	pub pinned_start: bool,
	pub pinned_dock: bool,
	pub no_dock_pin: bool,
	pub pin_start: bool,
}

pub fn actions(Kind: Kind, F: Facts) -> Vec<Act> {
	match Kind {
		Kind::App => {
			let mut V = vec![Act::Open, Act::Admin];
			if F.has_program {
				V.push(Act::Location);
			}
			V.push(if F.pinned_start { Act::UnpinStart } else { Act::PinStart });
			if F.pinned_dock {
				V.push(Act::UnpinDock);
			} else if !F.no_dock_pin {
				V.push(Act::PinDock);
			}
			V.push(Act::Uninstall);
			V
		}
		Kind::Program => {
			let mut V = vec![Act::Open, Act::Admin, Act::Location];
			if F.pin_start {
				V.push(if F.pinned_start { Act::UnpinStart } else { Act::PinStart });
			}
			V.push(Act::CopyPath);
			V
		}
		Kind::File => {
			let mut V = vec![Act::Open, Act::OpenWith, Act::Location];
			if F.pin_start {
				V.push(if F.pinned_start { Act::UnpinStart } else { Act::PinStart });
			}
			V.push(Act::CopyPath);
			V
		}
		Kind::Folder => {
			let mut V = vec![Act::Open, Act::Location];
			if F.pin_start {
				V.push(if F.pinned_start { Act::UnpinStart } else { Act::PinStart });
			}
			V.push(Act::CopyPath);
			V
		}
		Kind::Link => vec![Act::Open, Act::CopyLink],
		Kind::Web | Kind::Setting | Kind::Answer | Kind::StartMain => vec![Act::Open],
	}
}

pub fn shortcut(Act: Act) -> Option<&'static str> {
	match Act {
		Act::Open => Some("Enter"),
		Act::Admin => Some("Ctrl+Shift+Enter"),
		Act::Location => Some("Ctrl+Enter"),
		_ => None,
	}
}

pub fn enter_act(Ctrl: bool, Shift: bool) -> Act {
	match (Ctrl, Shift) {
		(true, true) => Act::Admin,
		(true, false) => Act::Location,
		_ => Act::Open,
	}
}

pub fn starts_group(Actions: &[Act], Ix: usize) -> bool {

	let Lasting = |a: Act| matches!(a, Act::PinStart | Act::UnpinStart | Act::PinDock | Act::UnpinDock);
	match Actions.get(Ix) {
		Some(Act::Uninstall) => true,
		Some(a) if Lasting(*a) => Ix > 0 && !Lasting(Actions[Ix - 1]),
		_ => false,
	}

}

pub fn is_program_ext(Ext: &str) -> bool {
	matches!(Ext, "exe" | "com" | "bat" | "cmd")
}

pub fn jump_order(Sections: usize, TasksFrom: Option<usize>) -> Vec<usize> {
	match TasksFrom.filter(|&T| T < Sections) {
		Some(T) => (T..Sections).chain(0..T).collect(),
		None => (0..Sections).collect(),
	}
}

pub fn jump_shown(Lens: &[usize], Max: usize) -> Vec<usize> {

	let mut Left = Max;
	Lens.iter()
		.map(|&N| {
			let Take = N.min(Left);
			Left -= Take;
			Take
		})
		.collect()

}

pub fn step(Cursor: usize, Up: bool, Rows: usize) -> usize {
	super::startlist::step_results(Cursor.min(Rows.saturating_sub(1)), Up, Rows)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn opening_is_always_first_and_every_kind_has_it() {
		for Kind in [Kind::App, Kind::Program, Kind::File, Kind::Folder, Kind::Link, Kind::Web, Kind::Setting, Kind::Answer, Kind::StartMain] {
			for F in [Facts::default(), Facts { has_program: true, pinned_start: true, pinned_dock: true, no_dock_pin: false, pin_start: true }] {
				let a = actions(Kind, F);
				assert_eq!(a[0], Act::Open, "{Kind:?}");
				let Unique: std::collections::HashSet<Act> = a.iter().copied().collect();
				assert_eq!(Unique.len(), a.len(), "{Kind:?}: no action twice");
			}
		}
	}

	#[test]
	fn an_app_offers_its_folder_only_when_it_has_a_program_and_pins_by_what_it_is_now() {

		let Classic = actions(Kind::App, Facts { has_program: true, pinned_start: false, ..Default::default() });
		assert_eq!(Classic, [Act::Open, Act::Admin, Act::Location, Act::PinStart, Act::PinDock, Act::Uninstall]);
		let Packaged = actions(Kind::App, Facts { has_program: false, pinned_start: true, ..Default::default() });
		assert_eq!(Packaged, [Act::Open, Act::Admin, Act::UnpinStart, Act::PinDock, Act::Uninstall]);
		let DockPinned = actions(Kind::App, Facts { has_program: true, pinned_start: true, pinned_dock: true, ..Default::default() });
		assert_eq!(DockPinned, [Act::Open, Act::Admin, Act::Location, Act::UnpinStart, Act::UnpinDock, Act::Uninstall]);
		assert!(starts_group(&DockPinned, 3) && !starts_group(&DockPinned, 4) && starts_group(&DockPinned, 5));
		let DockOnly = actions(Kind::App, Facts { has_program: false, pinned_start: false, pinned_dock: true, ..Default::default() });
		assert_eq!(DockOnly, [Act::Open, Act::Admin, Act::PinStart, Act::UnpinDock, Act::Uninstall]);
		assert!(starts_group(&DockOnly, 2) && !starts_group(&DockOnly, 3) && starts_group(&DockOnly, 4));
		let Unpinnable = actions(Kind::App, Facts { has_program: false, pinned_start: false, pinned_dock: false, no_dock_pin: true, ..Default::default() });
		assert!(!Unpinnable.contains(&Act::PinDock));
		let PinnedEvenIfFlag = actions(Kind::App, Facts { has_program: false, pinned_start: false, pinned_dock: true, no_dock_pin: true, ..Default::default() });
		assert!(PinnedEvenIfFlag.contains(&Act::UnpinDock));
		assert_eq!(*Classic.last().unwrap(), Act::Uninstall);
		assert!(starts_group(&Classic, Classic.len() - 1));
		assert!(starts_group(&Classic, 3) && !starts_group(&Classic, 4));
		assert!(!starts_group(&Classic, 0) && !starts_group(&Classic, 1) && !starts_group(&Classic, 2));

	}

	#[test]
	fn files_folders_and_links() {

		assert_eq!(actions(Kind::File, Facts::default()), [Act::Open, Act::OpenWith, Act::Location, Act::CopyPath]);
		assert_eq!(actions(Kind::Program, Facts::default()), [Act::Open, Act::Admin, Act::Location, Act::CopyPath]);
		assert!(is_program_ext("exe") && is_program_ext("cmd") && is_program_ext("bat") && is_program_ext("com"));
		assert!(!is_program_ext("txt") && !is_program_ext("") && !is_program_ext("lnk") && !is_program_ext("msi"));
		assert_eq!(actions(Kind::Folder, Facts::default()), [Act::Open, Act::Location, Act::CopyPath]);
		assert_eq!(actions(Kind::Link, Facts::default()), [Act::Open, Act::CopyLink]);
		for Kind in [Kind::Web, Kind::Setting, Kind::Answer, Kind::StartMain] {
			assert_eq!(actions(Kind, Facts::default()), [Act::Open]);
		}
		let File = actions(Kind::File, Facts::default());
		assert!((0..File.len()).all(|i| !starts_group(&File, i)), "nothing lasting among a file's actions");
		let PinnedFile = Facts { pin_start: true, pinned_start: true, ..Default::default() };
		assert_eq!(actions(Kind::Program, PinnedFile), [Act::Open, Act::Admin, Act::Location, Act::UnpinStart, Act::CopyPath]);
		assert_eq!(actions(Kind::File, PinnedFile), [Act::Open, Act::OpenWith, Act::Location, Act::UnpinStart, Act::CopyPath]);
		assert_eq!(actions(Kind::Folder, PinnedFile), [Act::Open, Act::Location, Act::UnpinStart, Act::CopyPath]);
		assert!(starts_group(&actions(Kind::File, PinnedFile), 3));
		let UnpinnedFile = Facts { pin_start: true, ..Default::default() };
		assert_eq!(actions(Kind::File, UnpinnedFile)[3], Act::PinStart);

	}

	#[test]
	fn enter_with_the_modifier_keys_is_the_three_ways_of_opening() {

		assert_eq!(enter_act(false, false), Act::Open);
		assert_eq!(enter_act(false, true), Act::Open, "Shift alone is nothing special");
		assert_eq!(enter_act(true, false), Act::Location);
		assert_eq!(enter_act(true, true), Act::Admin);
		assert_eq!(shortcut(Act::Open), Some("Enter"));
		assert_eq!(shortcut(Act::Location), Some("Ctrl+Enter"));
		assert_eq!(shortcut(Act::Admin), Some("Ctrl+Shift+Enter"));
		assert_eq!(shortcut(Act::CopyPath), None);

	}

	#[test]
	fn the_jump_list_is_cut_to_a_glance_and_no_heading_stands_over_nothing() {

		assert_eq!(jump_shown(&[2, 3], 7), [2, 3]);
		assert_eq!(jump_shown(&[4, 10, 5], 7), [4, 3, 0], "the third section has no line left");
		assert_eq!(jump_shown(&[10], 7), [7]);
		assert_eq!(jump_shown(&[], 7), Vec::<usize>::new());
		assert_eq!(jump_shown(&[0, 2], 7), [0, 2]);
		assert_eq!(jump_shown(&[3, 3], 0), [0, 0]);

	}

	#[test]
	fn the_tasks_of_a_jump_list_come_first_in_the_pane() {

		assert_eq!(jump_order(5, Some(3)), [3, 4, 0, 1, 2]);
		assert_eq!(jump_order(3, None), [0, 1, 2]);
		assert_eq!(jump_order(2, Some(0)), [0, 1], "only tasks");
		assert_eq!(jump_order(2, Some(9)), [0, 1], "an index past the end is no tasks");
		assert_eq!(jump_order(0, None), Vec::<usize>::new());

	}

	#[test]
	fn the_cursor_goes_round_the_rows() {

		assert_eq!(step(0, false, 4), 1);
		assert_eq!(step(3, false, 4), 0);
		assert_eq!(step(0, true, 4), 3);
		assert_eq!(step(9, true, 4), 2, "a cursor past the end (the rows became fewer) counts from the last row");
		assert_eq!(step(0, false, 0), 0);

	}

	#[test]
	fn the_list_and_the_pane_share_the_panels_width() {

		let Pane = super::super::startpage::PANEL_W - LIST_W;
		assert!(Pane >= 320.0, "room for an action with its keys beside it: {Pane}");
		assert!(LIST_W >= 260.0, "room for a result's name");

	}
}
