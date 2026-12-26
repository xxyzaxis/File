use fw_core::desktop::grid::IconSize;
use fw_core::desktop::items::Origin;
use fw_core::desktop::store::SortName;
use fw_core::desktop::virtuals::VirtualKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
	File { dir: bool, origin: Origin },
	Virtual(VirtualKind),
}

impl Kind {
	pub fn is_virtual(self) -> bool {
		matches!(self, Kind::Virtual(_))
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ItemCtx {
	pub read_only: bool,
	pub bin_full: bool,
	pub bin_locked: bool,
	pub compress: bool,
	pub archives: bool,
	pub dock_pin: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemCmd {
	Open,
	OpenLocation,
	OpenWith,
	PinToDock,
	CreateShortcut,
	EmptyBin,
	CopyPath,
	Compress,
	Extract,
	Properties,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row<C> {
	Cmd(C, bool),
	Sep,
	More,
}

fn join<C>(Groups: Vec<Vec<Row<C>>>) -> Vec<Row<C>> {

	let mut Out = Vec::new();
	for G in Groups.into_iter().filter(|G| !G.is_empty()) {
		if !Out.is_empty() {
			Out.push(Row::Sep);
		}
		Out.extend(G);
	}
	Out

}

pub const fn virtual_has_properties(K: VirtualKind) -> bool {
	!matches!(K, VirtualKind::ControlPanel)
}

pub fn item_menu(Sel: &[Kind], Ctx: ItemCtx) -> Vec<Row<ItemCmd>> {

	use ItemCmd::*;
	let Files = !Sel.is_empty() && Sel.iter().all(|K| !K.is_virtual());
	let Single = Sel.len() == 1;
	let OneVirtual = match Sel {
		[Kind::Virtual(K)] => Some(*K),
		_ => None,
	};
	let mut open = vec![Row::Cmd(Open, true)];
	if Single && Files {
		open.push(Row::Cmd(OpenLocation, true));
	}
	if Single && matches!(Sel[0], Kind::File { dir: false, .. }) {
		open.push(Row::Cmd(OpenWith, true));
	}
	if Files {
		open.push(Row::Cmd(CreateShortcut, !Ctx.read_only));
	}
	if Files && Ctx.compress {
		open.push(Row::Cmd(Compress, !Ctx.read_only));
		if Ctx.archives && Sel.iter().all(|K| matches!(K, Kind::File { dir: false, .. })) {
			open.push(Row::Cmd(Extract, !Ctx.read_only));
		}
	}
	if OneVirtual == Some(VirtualKind::RecycleBin) {
		open.push(Row::Cmd(EmptyBin, Ctx.bin_full && !Ctx.read_only && !Ctx.bin_locked));
	}
	if Single && Ctx.dock_pin {
		open.push(Row::Cmd(PinToDock, true));
	}
	let mut Info = Vec::new();
	if Files {
		Info.push(Row::Cmd(CopyPath, true));
	}
	match OneVirtual {
		Some(K) if virtual_has_properties(K) => Info.push(Row::Cmd(Properties, true)),
		Some(_) => {}
		None => Info.push(Row::Cmd(Properties, Files)),
	}
	join(vec![open, Info, vec![Row::More]])

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quick {
	pub cut: bool,
	pub copy: bool,
	pub rename: bool,
	pub delete: bool,
}

pub fn item_quick(Sel: &[Kind], Ctx: ItemCtx) -> Quick {

	let Own = !Sel.is_empty() && Sel.iter().all(|K| matches!(K, Kind::File { origin: Origin::User, .. }));
	let CanChange = Own && !Ctx.read_only;
	let Origins: Option<Vec<Origin>> = Sel.iter().map(|K| if let Kind::File { origin: Origin, .. } = K { Some(*Origin) } else { None }).collect();
	let Delete = !Sel.is_empty() && Origins.is_some_and(|O| super::policy::delete_items(Ctx.read_only, Ctx.bin_locked, &O).is_ok());
	Quick { cut: CanChange, copy: Sel.iter().any(|K| !K.is_virtual()), rename: CanChange && Sel.len() == 1, delete: Delete }

}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BgCtx {
	pub read_only: bool,
	pub clipboard_files: bool,
	pub undo: Option<String>,
	pub redo: Option<String>,
	pub has_folder: bool,
	pub icons_forced_hidden: bool,
	pub slideshow: bool,
	pub hide_refresh: bool,
	pub hide_sort: bool,
	pub hide_terminal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BgCmd {
	View,
	SortBy,
	Refresh,
	Paste,
	PasteShortcut,
	Undo(String),
	Redo(String),
	New,
	DisplaySettings,
	Personalize,
	NextBackground,
	OpenTerminal,
	OpenInFoldwick,
}

pub fn background_menu(Ctx: &BgCtx) -> Vec<Row<BgCmd>> {

	use BgCmd::*;
	let mut view = vec![Row::Cmd(View, true)];
	if !Ctx.hide_sort {
		view.push(Row::Cmd(SortBy, true));
	}
	if !Ctx.hide_refresh {
		view.push(Row::Cmd(Refresh, true));
	}
	let mut Ours = Vec::new();
	if paste_enabled(Ctx) {
		Ours.push(Row::Cmd(Paste, true));
		Ours.push(Row::Cmd(PasteShortcut, true));
	}
	if !Ctx.read_only {
		if let Some(u) = &Ctx.undo {
			Ours.push(Row::Cmd(Undo(u.clone()), true));
		}
		if let Some(R) = &Ctx.redo {
			Ours.push(Row::Cmd(Redo(R.clone()), true));
		}
	}
	let Make = vec![Row::Cmd(New, !Ctx.read_only)];
	let mut Pages = Vec::new();
	if Ctx.slideshow {
		Pages.push(Row::Cmd(NextBackground, true));
	}
	Pages.extend([Row::Cmd(DisplaySettings, true), Row::Cmd(Personalize, true)]);
	let Terminal: Vec<Row<BgCmd>> = if Ctx.has_folder && !Ctx.hide_terminal { vec![Row::Cmd(OpenTerminal, true)] } else { Vec::new() };
	join(vec![view, Ours, Make, Pages, Terminal, vec![Row::More]])

}

pub fn more_prefix(Ctx: &BgCtx) -> Vec<BgCmd> {
	if Ctx.has_folder { vec![BgCmd::OpenInFoldwick] } else { Vec::new() }
}

pub fn paste_enabled(Ctx: &BgCtx) -> bool {
	Ctx.clipboard_files && !Ctx.read_only
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewCmd {
	Size(IconSize),
	Spacing,
	AutoArrange,
	AlignToGrid,
	ShowIcons,
}

pub fn view_menu(Ctx: &BgCtx) -> Vec<Row<ViewCmd>> {

	use ViewCmd::*;
	join(vec![
		vec![Row::Cmd(Size(IconSize::Large), true), Row::Cmd(Size(IconSize::Medium), true), Row::Cmd(Size(IconSize::Small), true)],
		vec![Row::Cmd(Spacing, true), Row::Cmd(AutoArrange, true), Row::Cmd(AlignToGrid, true)],
		vec![Row::Cmd(ShowIcons, !Ctx.icons_forced_hidden)],
	])

}

pub const SIZE_KEYS: [(IconSize, &str); 3] = [(IconSize::Large, "ctrl-shift-2"), (IconSize::Medium, "ctrl-shift-3"), (IconSize::Small, "ctrl-shift-4")];

pub fn size_hint(size: IconSize) -> &'static str {
	match size {
		IconSize::Large => "Ctrl+Shift+2",
		IconSize::Medium => "Ctrl+Shift+3",
		IconSize::Small => "Ctrl+Shift+4",
	}
}

pub const SORT_ORDER: [SortName; 4] = [SortName::Name, SortName::Size, SortName::Type, SortName::Modified];

pub fn sort_hint(Current: SortName, Descending: bool, Row: SortName) -> Option<&'static str> {
	(Row == Current).then_some(if Descending { "\u{2193}" } else { "\u{2191}" })
}

pub fn sort_choice(Current: SortName, Descending: bool, Chosen: SortName) -> (SortName, bool) {
	if Chosen == Current { (Chosen, !Descending) } else { (Chosen, false) }
}

#[cfg(test)]
mod tests {
	use super::ItemCmd::*;
	use super::*;

	const U: Origin = Origin::User;
	fn file() -> Kind {
		Kind::File { dir: false, origin: U }
	}
	fn dir() -> Kind {
		Kind::File { dir: true, origin: U }
	}
	fn public() -> Kind {
		Kind::File { dir: false, origin: Origin::Public }
	}
	fn v(K: VirtualKind) -> Kind {
		Kind::Virtual(K)
	}
	fn cmds(Rows: &[Row<ItemCmd>]) -> Vec<(ItemCmd, bool)> {
		Rows.iter().filter_map(|R| if let Row::Cmd(c, E) = R { Some((*c, *E)) } else { None }).collect()
	}
	const RW: ItemCtx = ItemCtx { read_only: false, bin_full: true, bin_locked: false, compress: true, archives: false, dock_pin: false };

	#[test]
	fn a_file_has_open_open_with_shortcut_path_and_properties() {

		let M = item_menu(&[file()], RW);
		assert_eq!(
			M,
			[
				Row::Cmd(Open, true),
				Row::Cmd(OpenLocation, true),
				Row::Cmd(OpenWith, true),
				Row::Cmd(CreateShortcut, true),
				Row::Cmd(Compress, true),
				Row::Sep,
				Row::Cmd(CopyPath, true),
				Row::Cmd(Properties, true),
				Row::Sep,
				Row::More
			]
		);

	}

	#[test]
	fn open_file_location_is_the_one_selected_items_and_none_of_a_system_icon() {

		assert_eq!(cmds(&item_menu(&[dir()], RW))[1], (OpenLocation, true));
		assert!(cmds(&item_menu(&[public()], RW)).contains(&(OpenLocation, true)), "a Public Desktop item is somewhere too");
		assert!(cmds(&item_menu(&[file()], ItemCtx { read_only: true, bin_full: false, bin_locked: false, compress: true, archives: false, dock_pin: false })).contains(&(OpenLocation, true)));
		assert!(!cmds(&item_menu(&[file(), dir()], RW)).iter().any(|(c, _)| *c == OpenLocation));
		assert!(!cmds(&item_menu(&[file(), v(VirtualKind::ThisPc)], RW)).iter().any(|(c, _)| *c == OpenLocation));
		assert!(!cmds(&item_menu(&[v(VirtualKind::RecycleBin)], RW)).iter().any(|(c, _)| *c == OpenLocation));

	}

	#[test]
	fn a_folder_or_several_items_have_no_open_with_but_may_get_a_shortcut() {

		assert!(!cmds(&item_menu(&[dir()], RW)).iter().any(|(c, _)| *c == OpenWith));
		let Two = cmds(&item_menu(&[file(), file()], RW));
		assert!(!Two.iter().any(|(c, _)| *c == OpenWith), "Open with is for one file");
		assert!(Two.contains(&(CreateShortcut, true)));
		assert!(Two.contains(&(Properties, true)));

	}

	#[test]
	fn the_read_only_preview_makes_no_shortcut_but_still_opens_and_shows_properties() {

		let M = cmds(&item_menu(&[file()], ItemCtx { read_only: true, bin_full: false, bin_locked: false, compress: true, archives: false, dock_pin: false }));
		assert!(M.contains(&(CreateShortcut, false)));
		assert!(M.contains(&(Open, true)) && M.contains(&(Properties, true)));

	}

	#[test]
	fn an_item_of_the_public_desktop_gets_a_shortcut_on_our_own_desktop() {
		assert!(cmds(&item_menu(&[public()], RW)).contains(&(CreateShortcut, true)));
	}

	#[test]
	fn files_can_be_compressed_from_the_desktop_and_system_icons_cannot() {

		assert!(cmds(&item_menu(&[dir()], RW)).contains(&(Compress, true)));
		assert!(cmds(&item_menu(&[file(), dir()], RW)).contains(&(Compress, true)));
		assert!(!cmds(&item_menu(&[v(VirtualKind::ThisPc)], RW)).iter().any(|(c, _)| *c == Compress));
		assert!(!cmds(&item_menu(&[file(), v(VirtualKind::ThisPc)], RW)).iter().any(|(c, _)| *c == Compress));
		let Off = ItemCtx { compress: false, ..RW };
		assert!(!cmds(&item_menu(&[file()], Off)).iter().any(|(c, _)| *c == Compress), "switched off in Settings stays off");
		let Ro = ItemCtx { read_only: true, ..RW };
		assert!(cmds(&item_menu(&[file()], Ro)).contains(&(Compress, false)), "the protected preview makes no archive");

	}

	#[test]
	fn archives_can_be_extracted_from_the_desktop() {

		let Zip = ItemCtx { archives: true, ..RW };
		let M = cmds(&item_menu(&[file()], Zip));
		let At = M.iter().position(|(c, _)| *c == Compress).unwrap();
		assert_eq!(M[At + 1], (Extract, true));
		assert!(cmds(&item_menu(&[file(), public()], Zip)).contains(&(Extract, true)), "several archives at once");
		let Has = |Sel: &[Kind], Ctx| cmds(&item_menu(Sel, Ctx)).iter().any(|(c, _)| *c == Extract);
		assert!(!Has(&[file()], RW), "not an archive");
		assert!(!Has(&[dir()], Zip), "a folder with an archive's name");
		assert!(!Has(&[file(), dir()], Zip));
		assert!(!Has(&[v(VirtualKind::ThisPc)], Zip));
		assert!(!Has(&[file()], ItemCtx { compress: false, ..Zip }), "switched off in Settings stays off");
		assert!(cmds(&item_menu(&[file()], ItemCtx { read_only: true, ..Zip })).contains(&(Extract, false)), "the protected preview extracts nothing");

	}

	#[test]
	fn the_recycle_bin_can_be_opened_emptied_and_asked_about() {

		let M = item_menu(&[v(VirtualKind::RecycleBin)], RW);
		assert_eq!(M, [Row::Cmd(Open, true), Row::Cmd(EmptyBin, true), Row::Sep, Row::Cmd(Properties, true), Row::Sep, Row::More]);
		assert!(cmds(&item_menu(&[v(VirtualKind::RecycleBin)], ItemCtx { read_only: false, bin_full: false, bin_locked: false, compress: true, archives: false, dock_pin: false })).contains(&(EmptyBin, false)));
		assert!(cmds(&item_menu(&[v(VirtualKind::RecycleBin)], ItemCtx { read_only: true, bin_full: true, bin_locked: false, compress: true, archives: false, dock_pin: false })).contains(&(EmptyBin, false)));

	}

	#[test]
	fn a_scratch_desktops_bin_is_the_real_one_and_cannot_be_emptied_from_there() {

		let Scratch = ItemCtx { read_only: false, bin_full: true, bin_locked: true, compress: true, archives: false, dock_pin: false };
		let M = cmds(&item_menu(&[v(VirtualKind::RecycleBin)], Scratch));
		assert!(M.contains(&(EmptyBin, false)), "shown dimmed, not usable");
		assert!(M.contains(&(Open, true)) && M.contains(&(Properties, true)));
		assert!(cmds(&item_menu(&[file()], Scratch)).contains(&(CreateShortcut, true)));

	}

	#[test]
	fn no_other_icon_offers_to_empty_the_bin_or_make_shortcuts_to_itself() {

		for K in [VirtualKind::ThisPc, VirtualKind::UserFiles, VirtualKind::Network, VirtualKind::ControlPanel] {
			let M = cmds(&item_menu(&[v(K)], RW));
			for Bad in [EmptyBin, OpenWith, CreateShortcut, CopyPath, OpenLocation] {
				assert!(!M.iter().any(|(c, _)| *c == Bad), "{K:?} offers {Bad:?}");
			}
			assert!(M.contains(&(Open, true)));
		}
		assert!(!cmds(&item_menu(&[file()], RW)).iter().any(|(x, _)| *x == EmptyBin), "a file has no Empty Recycle Bin");

	}

	#[test]
	fn this_pc_has_open_and_properties_and_control_panel_only_open() {

		assert_eq!(item_menu(&[v(VirtualKind::ThisPc)], RW), [Row::Cmd(Open, true), Row::Sep, Row::Cmd(Properties, true), Row::Sep, Row::More]);
		assert_eq!(item_menu(&[v(VirtualKind::ControlPanel)], RW), [Row::Cmd(Open, true), Row::Sep, Row::More], "an applet list has no Properties");
		assert!(virtual_has_properties(VirtualKind::Network) && virtual_has_properties(VirtualKind::UserFiles) && !virtual_has_properties(VirtualKind::ControlPanel));

	}

	#[test]
	fn a_mixed_selection_opens_but_has_no_one_properties_window() {

		let M = cmds(&item_menu(&[file(), v(VirtualKind::ThisPc)], RW));
		assert!(M.contains(&(Open, true)));
		assert!(M.contains(&(Properties, false)));
		assert!(!M.iter().any(|(c, _)| matches!(c, CreateShortcut | CopyPath | OpenWith)));
		let TwoIcons = cmds(&item_menu(&[v(VirtualKind::ThisPc), v(VirtualKind::Network)], RW));
		assert!(TwoIcons.contains(&(Properties, false)));

	}

	#[test]
	fn no_menu_starts_or_ends_with_a_separator_or_has_two_in_a_row() {

		let Sels: Vec<Vec<Kind>> = vec![
			vec![file()],
			vec![dir()],
			vec![public()],
			vec![file(), dir()],
			vec![file(), v(VirtualKind::ThisPc)],
			vec![v(VirtualKind::ThisPc)],
			vec![v(VirtualKind::ControlPanel)],
			vec![v(VirtualKind::RecycleBin)],
			vec![v(VirtualKind::Network), v(VirtualKind::UserFiles)],
		];
		for Sel in Sels {
			for Ctx in [RW, ItemCtx { read_only: true, bin_full: false, bin_locked: false, compress: true, archives: false, dock_pin: false }] {
				let M = item_menu(&Sel, Ctx);
				assert!(matches!(M.first(), Some(Row::Cmd(Open, true))), "{Sel:?}");
				assert_eq!(M.last(), Some(&Row::More));
				assert!(M.windows(2).all(|w| !(w[0] == Row::Sep && w[1] == Row::Sep)), "{Sel:?}");
				assert!(!matches!(M.last(), Some(Row::Sep)));
			}
		}

	}

	#[test]
	fn the_quick_buttons_follow_who_owns_the_item() {

		let Q = |Sel: &[Kind], Ro: bool| item_quick(Sel, ItemCtx { read_only: Ro, bin_full: false, bin_locked: false, compress: true, archives: false, dock_pin: false });
		assert_eq!(Q(&[file()], false), Quick { cut: true, copy: true, rename: true, delete: true });
		assert_eq!(Q(&[file(), dir()], false), Quick { cut: true, copy: true, rename: false, delete: true }, "rename is for one");
		assert_eq!(Q(&[public()], false), Quick { cut: false, copy: true, rename: false, delete: true }, "the Public Desktop is copied, and deleted only for everyone");
		assert_eq!(Q(&[file(), public()], false), Quick { cut: false, copy: true, rename: false, delete: true });
		assert_eq!(Q(&[v(VirtualKind::RecycleBin)], false), Quick { cut: false, copy: false, rename: false, delete: false }, "a system icon is not a file");
		assert_eq!(Q(&[file()], true), Quick { cut: false, copy: true, rename: false, delete: false }, "the protected preview only copies");
		assert!(Q(&[file(), v(VirtualKind::ThisPc)], false).copy);
		assert_eq!(Q(&[], false), Quick { cut: false, copy: false, rename: false, delete: false });

	}

	#[test]
	fn single_item_offers_pin_to_dock_when_supported() {

		let Ctx = ItemCtx { dock_pin: true, ..RW };
		let M = cmds(&item_menu(&[v(VirtualKind::ThisPc)], Ctx));
		assert!(M.contains(&(PinToDock, true)));
		let Multi = cmds(&item_menu(&[v(VirtualKind::ThisPc), file()], Ctx));
		assert!(!Multi.iter().any(|(c, _)| *c == PinToDock));

	}

	fn bg(F: impl FnOnce(&mut BgCtx)) -> Vec<Row<BgCmd>> {

		let mut c = BgCtx { has_folder: true, ..Default::default() };
		F(&mut c);
		background_menu(&c)

	}
	fn bg_cmds(Rows: &[Row<BgCmd>]) -> Vec<(BgCmd, bool)> {
		Rows.iter().filter_map(|R| if let Row::Cmd(c, E) = R { Some((c.clone(), *E)) } else { None }).collect()
	}
	fn no_doubled_or_edge_separators<C: PartialEq>(M: &[Row<C>]) -> bool {
		M.windows(2).all(|W| !(W[0] == Row::Sep && W[1] == Row::Sep)) && !matches!(M.first(), Some(Row::Sep)) && !matches!(M.last(), Some(Row::Sep))
	}

	#[test]
	fn the_empty_desktop_has_windows_11s_menu_in_its_order_and_grouping() {

		use BgCmd::*;
		assert_eq!(
			bg(|_| {}),
			[
				Row::Cmd(View, true),
				Row::Cmd(SortBy, true),
				Row::Cmd(Refresh, true),
				Row::Sep,
				Row::Cmd(New, true),
				Row::Sep,
				Row::Cmd(DisplaySettings, true),
				Row::Cmd(Personalize, true),
				Row::Sep,
				Row::Cmd(OpenTerminal, true),
				Row::Sep,
				Row::More
			]
		);

	}

	#[test]
	fn our_paste_undo_and_redo_rows_are_one_group_directly_under_refresh_and_only_when_they_can_act() {

		use BgCmd::*;
		let Full = bg(|c| {
			c.clipboard_files = true;
			c.undo = Some("Silme".into());
			c.redo = Some("Yeniden adlandırma".into());
		});
		assert_eq!(
			Full,
			[
				Row::Cmd(View, true),
				Row::Cmd(SortBy, true),
				Row::Cmd(Refresh, true),
				Row::Sep,
				Row::Cmd(Paste, true),
				Row::Cmd(PasteShortcut, true),
				Row::Cmd(Undo("Silme".into()), true),
				Row::Cmd(Redo("Yeniden adlandırma".into()), true),
				Row::Sep,
				Row::Cmd(New, true),
				Row::Sep,
				Row::Cmd(DisplaySettings, true),
				Row::Cmd(Personalize, true),
				Row::Sep,
				Row::Cmd(OpenTerminal, true),
				Row::Sep,
				Row::More
			]
		);
		let OnlyUndo = bg(|c| c.undo = Some("Silme".into()));
		assert_eq!(bg_cmds(&OnlyUndo)[3], (Undo("Silme".into()), true));
		assert!(!bg_cmds(&OnlyUndo).iter().any(|(c, _)| matches!(c, Paste | PasteShortcut | Redo(_))));
		let OnlyPaste = bg_cmds(&bg(|c| c.clipboard_files = true));
		assert!(OnlyPaste.contains(&(Paste, true)) && OnlyPaste.contains(&(PasteShortcut, true)));
		assert!(!OnlyPaste.iter().any(|(c, _)| matches!(c, Undo(_) | Redo(_))));
		let Ro = bg_cmds(&bg(|c| {
			c.read_only = true;
			c.clipboard_files = true;
			c.undo = Some("Silme".into());
			c.redo = Some("Silme".into());
		}));
		assert!(!Ro.iter().any(|(c, _)| matches!(c, Paste | PasteShortcut | Undo(_) | Redo(_))), "{Ro:?}");
		assert!(Ro.contains(&(New, false)), "New is there and dimmed");

	}

	#[test]
	fn nothing_else_is_at_the_top_level_and_no_separator_is_doubled_or_at_an_edge() {

		use BgCmd::*;
		for Flags in 0u8..16 {
			for HasFolder in [true, false] {
				let M = bg(|c| {
					c.has_folder = HasFolder;
					c.read_only = Flags & 1 != 0;
					c.clipboard_files = Flags & 2 != 0;
					if Flags & 4 != 0 {
						c.undo = Some("a".into());
					}
					if Flags & 8 != 0 {
						c.redo = Some("b".into());
					}
				});
				assert!(no_doubled_or_edge_separators(&M), "{Flags} {HasFolder}: {M:?}");
				assert_eq!(M.last(), Some(&Row::More));
				for (c, _) in bg_cmds(&M) {
					assert!(matches!(c, View | SortBy | Refresh | Paste | PasteShortcut | Undo(_) | Redo(_) | New | DisplaySettings | Personalize | OpenTerminal), "{c:?} at the top level");
				}
			}
		}

	}

	#[test]
	fn the_sort_switch_takes_only_sort_out() {

		let Menu = |HideSort: bool| bg_cmds(&background_menu(&BgCtx { has_folder: true, hide_sort: HideSort, ..Default::default() }));
		let mut All = Menu(false);
		assert!(All.iter().any(|(c, _)| *c == BgCmd::SortBy));
		All.retain(|(c, _)| *c != BgCmd::SortBy);
		assert_eq!(Menu(true), All);

	}

	#[test]
	fn open_in_foldwick_is_the_first_of_more_options_and_only_with_a_folder() {

		let Off = bg_cmds(&background_menu(&BgCtx { has_folder: true, hide_refresh: true, hide_terminal: true, ..Default::default() }));
		assert!(!Off.iter().any(|(c, _)| matches!(c, BgCmd::Refresh | BgCmd::OpenTerminal)));
		let With = BgCtx { has_folder: true, ..Default::default() };
		let Without = BgCtx { has_folder: false, ..Default::default() };
		assert_eq!(more_prefix(&With), [BgCmd::OpenInFoldwick]);
		assert!(more_prefix(&Without).is_empty());
		assert!(!bg_cmds(&background_menu(&With)).iter().any(|(c, _)| *c == BgCmd::OpenInFoldwick));

	}

	#[test]
	fn a_desktop_without_a_folder_has_no_terminal_and_keeps_the_pages_of_windows() {

		let M = bg(|c| c.has_folder = false);
		let Cmds = bg_cmds(&M);
		assert!(!Cmds.iter().any(|(c, _)| *c == BgCmd::OpenTerminal));
		assert!(Cmds.contains(&(BgCmd::DisplaySettings, true)) && Cmds.contains(&(BgCmd::Personalize, true)));
		assert!(!Cmds.iter().any(|(c, _)| *c == BgCmd::NextBackground), "no slideshow: no next background");
		let With = bg_cmds(&background_menu(&BgCtx { slideshow: true, ..Default::default() }));
		assert!(With.contains(&(BgCmd::NextBackground, true)), "a running slideshow offers the next background");
		assert!(no_doubled_or_edge_separators(&M));

	}

	#[test]
	fn paste_needs_files_on_the_clipboard_and_a_writable_desktop() {

		assert!(paste_enabled(&BgCtx { clipboard_files: true, ..Default::default() }));
		assert!(!paste_enabled(&BgCtx { clipboard_files: true, read_only: true, ..Default::default() }));
		assert!(!paste_enabled(&BgCtx::default()));

	}

	#[test]
	fn gorunum_holds_the_three_sizes_the_spacing_the_two_arrangement_switches_and_the_icons_switch() {

		use ViewCmd::*;
		let M = view_menu(&BgCtx::default());
		assert_eq!(
			M,
			[
				Row::Cmd(Size(IconSize::Large), true),
				Row::Cmd(Size(IconSize::Medium), true),
				Row::Cmd(Size(IconSize::Small), true),
				Row::Sep,
				Row::Cmd(Spacing, true),
				Row::Cmd(AutoArrange, true),
				Row::Cmd(AlignToGrid, true),
				Row::Sep,
				Row::Cmd(ShowIcons, true)
			]
		);
		assert_eq!(view_menu(&BgCtx { read_only: true, ..Default::default() }), M);
		assert_eq!(view_menu(&BgCtx { icons_forced_hidden: true, ..Default::default() }).last(), Some(&Row::Cmd(ShowIcons, false)));
		assert!(no_doubled_or_edge_separators(&M));

	}

	#[test]
	fn the_size_keys_are_explorers_and_each_has_its_hint() {

		assert_eq!(SIZE_KEYS, [(IconSize::Large, "ctrl-shift-2"), (IconSize::Medium, "ctrl-shift-3"), (IconSize::Small, "ctrl-shift-4")]);
		for (size, Key) in SIZE_KEYS {
			let Written: String = Key.split('-').map(|W| W[..1].to_uppercase() + &W[1..]).collect::<Vec<_>>().join("+");
			assert_eq!(size_hint(size), Written, "{size:?}");
		}
		for S in [IconSize::Small, IconSize::Medium, IconSize::Large] {
			assert!(SIZE_KEYS.iter().any(|(k, _)| *k == S), "{S:?}");
		}

	}

	#[test]
	fn the_sort_menu_lists_ad_boyut_oge_turu_degistirme_tarihi_and_the_chosen_key_turns_the_order_round() {

		assert_eq!(SORT_ORDER, [SortName::Name, SortName::Size, SortName::Type, SortName::Modified]);
		assert_eq!(sort_choice(SortName::Name, false, SortName::Size), (SortName::Size, false));
		assert_eq!(sort_choice(SortName::Name, true, SortName::Size), (SortName::Size, false), "a new key starts ascending");
		assert_eq!(sort_choice(SortName::Size, false, SortName::Size), (SortName::Size, true));
		assert_eq!(sort_choice(SortName::Size, true, SortName::Size), (SortName::Size, false));

	}

	#[test]
	fn the_chosen_sort_key_shows_which_way_the_order_runs_and_no_other_row_shows_anything() {

		assert_eq!(sort_hint(SortName::Name, false, SortName::Name), Some("\u{2191}"));
		assert_eq!(sort_hint(SortName::Name, true, SortName::Name), Some("\u{2193}"), "a descending desktop does not look like an ascending one");
		for Row in SORT_ORDER.into_iter().filter(|R| *R != SortName::Size) {
			assert_eq!(sort_hint(SortName::Size, true, Row), None, "{Row:?}");
		}

	}
}
