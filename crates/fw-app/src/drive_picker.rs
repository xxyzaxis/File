use fw_ui::IconName as L;
use gpui::*;
use fw_core::Location;
use fw_win::shellfolder::ShellChild;
use fw_win::Drive;

use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::t;

use super::Workspace;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct PickerRow {
	pub label: String,
	pub hint: Option<String>,
	pub mnemonic: Option<char>,
	pub target: Location,
	pub icon: L,
	pub shell: Option<String>,
	pub current: bool,
}

pub(super) fn drive_picker_rows(Drives: &[Drive], Devices: &[ShellChild], Cur: &Location) -> Vec<PickerRow> {

	let Drives = crate::places::sorted_by_letter(Drives);
	let OnPath = |Root: &std::path::Path| match Cur {
		Location::Path(P) | Location::Search { root: P, .. } => {
			let (P, R) = (P.to_string_lossy(), Root.to_string_lossy());
			matches!((P.get(..2), R.get(..2)), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
		}
		_ => false,
	};
	let mut Rows: Vec<PickerRow> = Drives
		.into_iter()
		.map(|D| {
			let Letter = D.letter.to_ascii_uppercase();
			PickerRow {
				label: crate::places::drive_name_letter_first(D),
				hint: (D.total > 0).then(|| super::drive_space_text(D.total, D.free, true)),
				mnemonic: Letter.to_lowercase().next(),
				target: Location::Path(D.root.clone()),
				icon: crate::places::drive_icon(D),
				shell: Some(D.root.to_string_lossy().into_owned()),
				current: OnPath(&D.root),
			}
		})
		.collect();
	Rows.extend(Devices.iter().map(|c| PickerRow {
		label: c.name.clone(),
		hint: Some(t!("Taşınabilir cihaz").to_string()),
		mnemonic: None,
		target: Location::Shell { parsing: c.parsing.clone(), name: c.name.clone() },
		icon: L::Usb,
		shell: Some(c.parsing.clone()),
		current: matches!(Cur, Location::Shell { parsing, .. } if parsing.get(..c.parsing.len()).is_some_and(|head| head.eq_ignore_ascii_case(&c.parsing))),
	}));
	Rows

}

pub(super) fn picker_width(Texts: &[(f32, f32)], Extra: f32, Least: f32, Most: f32) -> f32 {

	let Widest = Texts.iter().map(|(Label, Hint)| Label + Hint).fold(0., f32::max);
	(Widest + Extra).max(Least).min(Most.max(120.)).ceil()

}

pub(super) fn is_drive_path(path: &std::path::Path) -> bool {

	use std::path::{Component, Prefix};
	matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))

}

pub(super) fn path_click_opens_drives(Setting: bool, EditingAddress: bool, Index: usize, IsDrive: bool) -> bool {
	Setting && !EditingAddress && Index == 0 && IsDrive
}

impl Workspace {
	pub(super) fn open_drive_picker(&mut self, Right: bool, Window: &mut Window, Cx: &mut Context<Self>) {
		self.open_drive_picker_at(Some(Right), None, Window, Cx);
	}

	pub(super) fn open_drive_picker_at(&mut self, Right: Option<bool>, Anchor: Option<Point<Pixels>>, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Tab) = self.tabs.get(self.active) else { return };
		let Right = Right.unwrap_or(Tab.right_active) && Tab.right.is_some();
		let View = if Right { Tab.right.clone() } else { Some(Tab.left.clone()) };
		let Some(View) = View else { return };
		let (Origin, Cur) = {
			let V = View.read(Cx);
			(V.content_origin(), V.location().clone())
		};
		let (Drives, Devices) = {
			let Places = self.places.read(Cx);
			(Places.drives.clone(), Places.devices.clone())
		};
		let Rows = drive_picker_rows(&Drives, &Devices, &Cur);
		log::debug!("drive picker: {} rows for the {} pane", Rows.len(), if Right { "right" } else { "left" });
		if Rows.is_empty() {
			return;
		}
		let Current = Rows.iter().position(|R| R.current);
		let Width = {
			let Scale = crate::settings::text_scale();
			let Compact = crate::settings::compact_menus();
			let Style = Window.text_style();
			let (Main, Small) = (px(if Compact { 12. * Scale } else { 14. * Scale }), px(12. * Scale));
			let Measure = |Text: &str, Size: Pixels| f32::from(Window.text_system().layout_line(Text, Size, &[Style.to_run(Text.len())], None).width);
			let Texts: Vec<(f32, f32)> = Rows.iter().map(|R| (Measure(&R.label, Main), R.hint.as_deref().map_or(0., |H| Measure(H, Small)))).collect();
			let Win = f32::from(Window.bounds().size.width);
			let Screen = Window.display(Cx).map(|D| f32::from(D.bounds().size.width)).unwrap_or(Win);
			picker_width(&Texts, (138.0f32 * Scale).round(), 300. * Scale, Win.min(Screen) - 24.)
		};
		let Ws = Cx.entity().downgrade();
		let mut Items = Vec::with_capacity(Rows.len());
		for Row in Rows {
			let Picture = Row.shell.as_deref().and_then(|S| self.images.update(Cx, |c, Cx| c.shell_icon_ui(S, 16, Cx)));
			let Icon = match Picture {
				Some(Im) => MenuIcon::Image(Im),
				None => MenuIcon::Lucide(Row.icon),
			};
			let (Ws, Target) = (Ws.clone(), Row.target.clone());
			let mut item = Item::action(Row.label, Icon, move |Window, Cx| {
				let Target = Target.clone();
				let _ = Ws.update(Cx, |This, Cx| This.drive_picked(Right, Target, Window, Cx));
			})
			.mnemonic(Row.mnemonic)
			.checked(Row.current);
			if let Some(H) = Row.hint {
				item = item.hint(H);
			}
			Items.push(item);
		}
		let menu = fluent_menu::show_wide(Menu { quick: Vec::new(), items: Items }, Anchor.unwrap_or(Origin + point(px(12.), px(8.))), Width, Window, Cx);
		if let Some(Ix) = Current {
			fluent_menu::highlight(&menu, Ix, Cx);
		}

	}

	fn drive_picked(&mut self, Right: bool, Target: Location, Window: &mut Window, Cx: &mut Context<Self>) {

		log::debug!("drive picker: {} pane to {Target:?}", if Right { "right" } else { "left" });
		self.set_active_pane(Right, Cx);
		self.navigate(Target, Window, Cx);
		self.focus_active(Window, Cx);
		Cx.notify();

	}
}

#[cfg(test)]
mod tests {
	use super::{drive_picker_rows, is_drive_path, path_click_opens_drives, picker_width};
	use fw_core::Location;
	use fw_win::shellfolder::ShellChild;
	use fw_win::{Drive, DriveKind};
	use std::path::PathBuf;

	fn drive(Letter: char, Label: &str, Kind: DriveKind) -> Drive {
		Drive {
			root: PathBuf::from(format!("{Letter}:\\")),
			letter: Letter,
			label: Label.into(),
			kind: Kind,
			total: 500_000_000_000,
			free: 120_000_000_000,
			fs: "NTFS".into(),
			external: false,
			no_media: false,
		}
	}

	#[test]
	fn the_list_names_each_drive_by_letter_and_label_then_the_phones() {

		let Drives = [drive('K', "Проекты", DriveKind::Fixed), drive('C', "Система", DriveKind::Fixed), drive('E', "", DriveKind::Removable)];
		let Phone = ShellChild {
			name: "Galaxy A52s".into(),
			parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8&pid_6860".into(),
			is_folder: true,
			fs_path: None,
			size: None,
			modified_ms: None,
			created_ms: None,
		};
		let Rows = drive_picker_rows(&Drives, std::slice::from_ref(&Phone), &Location::Path(PathBuf::from(r"k:\Hermes\cache")));
		let Labels: Vec<&str> = Rows.iter().map(|R| R.label.as_str()).collect();
		assert_eq!(Labels, ["C:  Система", "E:  USB Sürücü", "K:  Проекты", "Galaxy A52s"], "by letter, a drive with no label by its kind");
		assert_eq!(Rows.iter().map(|R| R.mnemonic).collect::<Vec<_>>(), [Some('c'), Some('e'), Some('k'), None], "the letter picks it");
		assert_eq!(Rows.iter().map(|R| R.current).collect::<Vec<_>>(), [false, false, true, false], "the pane is on K:, whatever the case");
		assert_eq!(Rows[0].target, Location::Path(PathBuf::from(r"C:\")));
		assert!(Rows[0].hint.as_deref().is_some_and(|h| h.contains('/')), "the free space of the whole");
		assert_eq!(Rows[3].target, Location::Shell { parsing: Phone.parsing.clone(), name: "Galaxy A52s".into() });
		let Inside = Location::Shell { parsing: format!(r"{}\SID-{{10001,,1}}\{{0009}}", Phone.parsing), name: "DCIM".into() };
		let Rows = drive_picker_rows(&Drives, std::slice::from_ref(&Phone), &Inside);
		assert_eq!(Rows.iter().map(|R| R.current).collect::<Vec<_>>(), [false, false, false, true]);
		assert!(drive_picker_rows(&[], &[], &Location::Home).is_empty());

	}

	#[test]
	fn the_list_is_as_wide_as_its_widest_row_but_not_wider_than_the_room() {

		let Rows = [(60., 80.), (190., 90.), (40., 70.)];
		assert_eq!(picker_width(&Rows, 138., 300., 1000.), 418., "the widest row (190 + 90) and the room around it");
		assert_eq!(picker_width(&[(20., 30.)], 138., 300., 1000.), 300., "never narrower than the usual menu");
		assert_eq!(picker_width(&Rows, 138., 300., 380.), 380., "a narrow window: only then are the names cut short");
		assert_eq!(picker_width(&Rows, 138., 300., 40.), 120., "a tiny window still gets a usable list");
		assert_eq!(picker_width(&[], 138., 300., 1000.), 300.);

	}

	#[test]
	fn the_drives_are_by_letter_with_the_letter_first_and_the_phones_last() {

		let Drives = [drive('L', "Видео разное", DriveKind::Fixed), drive('k', "DOC PROJECTS", DriveKind::Fixed), drive('C', "SYSTEMA", DriveKind::Fixed), drive('A', "", DriveKind::Removable)];
		let Phone = ShellChild { name: "Phone".into(), parsing: "::{x}-usb".into(), is_folder: true, fs_path: None, size: None, modified_ms: None, created_ms: None };
		let Rows = drive_picker_rows(&Drives, std::slice::from_ref(&Phone), &Location::Home);
		let Labels: Vec<&str> = Rows.iter().map(|R| R.label.as_str()).collect();
		assert_eq!(Labels, ["A:  USB Sürücü", "C:  SYSTEMA", "K:  DOC PROJECTS", "L:  Видео разное", "Phone"]);

	}

	#[test]
	fn only_the_first_segment_opens_the_drives_and_only_when_asked() {

		assert!(path_click_opens_drives(true, false, 0, true));
		assert!(!path_click_opens_drives(false, false, 0, true), "off by default: the click goes to the root as before");
		assert!(!path_click_opens_drives(true, true, 0, true), "a text box is left alone");
		assert!(!path_click_opens_drives(true, false, 1, true));
		assert!(!path_click_opens_drives(true, false, 5, true));
		assert!(!path_click_opens_drives(true, false, 0, false), "This PC, a server or a phone first: its own click");

	}

	#[test]
	fn only_a_drive_letter_path_is_a_drive_segment() {

		use std::path::Path;
		assert!(is_drive_path(Path::new(r"L:\")));
		assert!(is_drive_path(Path::new(r"C:\Users\x")));
		assert!(is_drive_path(Path::new(r"\\?\D:\a")));
		assert!(!is_drive_path(Path::new(r"\\server\share\a")));
		assert!(!is_drive_path(Path::new("ftp://host/a")));
		assert!(!is_drive_path(Path::new("")));

	}
}
