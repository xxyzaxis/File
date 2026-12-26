use gpui::*;

gpui::actions!(
	foldwick,
	[
		GoBack,
		BackspaceBack,
		GoForward,
		LeaveTree,
		FocusNextPane,
		FocusPrevPane,
		DialogNext,
		DialogPrev,
		GoUp,
		GoHome,
		Refresh,
		OpenSelected,
		OpenInDirectLook,
		SelectNext,
		SelectPrev,
		SelectFirst,
		SelectLast,
		SelectAll,
		ExtendNext,
		ExtendPrev,
		ExtendFirst,
		ExtendLast,
		ExtendPageDown,
		ExtendPageUp,
		PageDown,
		PageUp,
		NewTab,
		CloseTab,
		NextTab,
		PrevTab,
		NextRecentTab,
		PrevRecentTab,
		ReopenClosedTab,
		SelectTab1,
		SelectTab2,
		SelectTab3,
		SelectTab4,
		SelectTab5,
		SelectTab6,
		SelectTab7,
		SelectTab8,
		SelectTab9,
		FocusAddress,
		FocusSearch,
		ToggleHidden,
		OpenTerminal,
		EditFiles,
		Properties,
		ClearSelection,
		CopyItems,
		CutItems,
		PasteItems,
		PasteIntoSelected,
		PasteShortcut,
		DeleteItems,
		DeletePermanently,
		DuplicateItems,
		CopyToOtherPane,
		MoveToOtherPane,
		RenameItem,
		NewFolder,
		NewTextFile,
		DownloadFromLink,
		ShowContextMenu,
		CopyPath,
		CopyName,
		CopyNameWithoutExtension,
		OpenWith,
		SelectLeft,
		SelectRight,
		ExtendLeft,
		ExtendRight,
		ViewDetails,
		ViewGrid,
		TogglePreview,
		ToggleSidebar,
		ToggleDualPane,
		SwitchPane,
		ComparePanes,
		DrivePickerLeft,
		DrivePickerRight,
		CompareContents,
		CompareSubfolders,
		SelectCompareDifferences,
		ToggleCommandPalette,
		SearchFolderHistory,
		SearchTabs,
		QuickJump,
		GoSettings,
		GoRecycleBin,
		ViewColumns,
		ViewCards,
		ViewList,
		ViewPhotos,
		Undo,
		MapNetworkDrive,
		RestartApp,
		SaveSession,
		DisconnectNetworkDrive,
		NewWindow,
		ZoomIn,
		ZoomOut,
		AddToShelf,
		InvertSelection,
		ToggleSelection,
		ToggleShelf,
		ToggleBookmarksBar,
		ToggleFullscreen,
		ToggleAlwaysOnTop,
		ToggleCompactOverlay,
		ToggleSingleClick,
		GoToFolderAlias,
		RotateRight,
		RotateLeft,
		ToggleToolbar,
		Redo,
		DuplicateTab,
		CloseOtherTabs,
		CopyPathQuoted,
		OpenInIde,
		ToggleTheme,
		CloseAllTabs,
		CloseTabsToRight,
		CloseTabsToLeft,
		SplitPaneSideBySide,
		SplitPaneStacked,
		CloseActivePane,
		ShowInOtherPane,
		OpenInNewWindow,
		OpenSelectedInNewTab,
		OpenTerminalAdmin,
		OrganizeFolder,
		ToggleAllGroups,
		OpenIconThemesFolder,
		SortNameAToZ,
		SortNameZToA,
		SortModifiedNewestFirst,
		SortModifiedOldestFirst,
		SortCreatedNewestFirst,
		SortCreatedOldestFirst,
		SortTypeAToZ,
		SortTypeZToA,
		SortSizeLargestFirst,
		SortSizeSmallestFirst,
		ToggleFilter,
	]
);

pub const FOLDER_CTX: &str = "FolderView";
pub const TREE_CTX: &str = "FolderTree";
pub const DIALOG_CTX: &str = "Dialog";
pub const PICK_NAME_CTX: &str = "PickName";

struct Bound(std::ops::Range<usize>);
impl Global for Bound {}

impl Bound {
	fn remaining(&self, Map: &Keymap) -> Option<Vec<KeyBinding>> {

		if self.0.end > Map.bindings().len() { return None; }
		let Before = Map.bindings().take(self.0.start);
		let After = Map.bindings().skip(self.0.end);
		Some(Before.chain(After).cloned().collect())

	}
}

pub fn rebind(Cx: &mut App) {

	let Keymap = Cx.key_bindings();
	if let Some(Others) = Cx.try_global::<Bound>().and_then(|bound| bound.remaining(&Keymap.borrow())) {
		Cx.clear_key_bindings();
		Cx.bind_keys(Others);
	}
	let Start = Keymap.borrow().bindings().len();
	bind(Cx);
	bind_user(Cx);
	let End = Keymap.borrow().bindings().len();
	Cx.set_global(Bound(Start..End));

}

fn bind_user(Cx: &mut App) {

	let Map = Cx.global::<crate::settings::Settings>().keybindings.clone();
	let mut Bindings = Vec::new();
	for (Keys, action) in Map.pairs() {
		if crate::keymap_editor::is_cleared(Keys) {
			continue;
		}
		let Name = if action.contains("::") { action.to_string() } else { format!("foldwick::{action}") };
		match Cx.build_action(&Name, None) {
			Ok(A) => match user_binding(Keys, A, Cx) {
				Ok(B) => Bindings.push(B),
				Err(E) => log::warn!("keybinding {Keys:?}: {E}"),
			},
			Err(E) => log::warn!("keybinding {Keys:?} -> {action:?}: {E}"),
		}
	}
	Cx.bind_keys(Bindings);

}

pub(crate) fn user_binding(Keys: &str, action: Box<dyn Action>, Cx: &App) -> Result<KeyBinding, InvalidKeystrokeError> {

	let OutsideText = if types_text(Keys) || deletes(Keys) { KeyBindingContextPredicate::parse("!Input").ok().map(std::rc::Rc::new) } else { None };
	KeyBinding::load(Keys, action, OutsideText, false, None, Cx)

}

pub(crate) fn types_text(Keys: &str) -> bool {

	let mut Strokes = Keys.split_whitespace();
	let (Some(Stroke), None) = (Strokes.next(), Strokes.next()) else { return false };
	let (Mods, Key) = if Stroke == "-" {
		("", "-")
	} else if let Some(M) = Stroke.strip_suffix("--") {
		(M, "-")
	} else {
		Stroke.rsplit_once('-').unwrap_or(("", Stroke))
	};
	let Typed = Key == "space" || Key.chars().count() == 1;
	Typed && Mods.split('-').all(|M| M.is_empty() || M.eq_ignore_ascii_case("shift"))

}

fn bind_defaults(Cx: &mut App, Bindings: impl IntoIterator<Item = KeyBinding>) {

	let Custom: std::collections::HashSet<String> =
		Cx.global::<crate::settings::Settings>().keybindings.pairs().map(|(_, A)| short_name(A).to_string()).collect();
	let Own = own_deleting_keys(Cx);
	let Bindings = without_customized(Bindings, &Custom);
	Cx.bind_keys(Bindings.into_iter().filter(|B| !matches!(B.keystrokes(), [k] if !k.modifiers().modified() && Own.iter().any(|o| o == k.key()))));

}

fn deletes(Keys: &str) -> bool {
	matches!(Keys, "backspace" | "delete")
}

fn own_deleting_keys(Cx: &App) -> Vec<String> {
	Cx.global::<crate::settings::Settings>().keybindings.pairs().map(|(Keys, _)| Keys).filter(|K| deletes(K)).map(str::to_string).collect()
}

pub(crate) fn backspace_is_taken(Cx: &App) -> bool {
	own_deleting_keys(Cx).iter().any(|K| K == "backspace")
}

fn short_name(action: &str) -> &str {
	action.rsplit("::").next().unwrap_or(action)
}

fn without_customized(Bindings: impl IntoIterator<Item = KeyBinding>, Custom: &std::collections::HashSet<String>) -> Vec<KeyBinding> {
	Bindings.into_iter().filter(|B| !Custom.contains(short_name(B.action().name()))).collect()
}

pub(crate) fn parent_backspace_list(location: &fw_core::Location) -> bool {
	matches!(location, fw_core::Location::Path(_) | fw_core::Location::Search { .. } | fw_core::Location::Tag(_) | fw_core::Location::Library { .. } | fw_core::Location::Shell { .. })
}

pub(crate) fn parent_backspace_target(
	location: &fw_core::Location, Recording: bool, FilterEmptyIfFocused: Option<bool>,
	ListFocused: bool, Renaming: bool, QueryEmpty: bool,
) -> bool {

	if Recording || !parent_backspace_list(location) || Renaming {
		return false;
	}
	FilterEmptyIfFocused.unwrap_or(ListFocused && QueryEmpty)

}

#[derive(Default)]
pub(crate) struct ParentBackspace {
	down: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BackspaceDecision {
	Pass,
	Consume,
	Navigate,
}

impl ParentBackspace {
	pub(crate) fn press(&mut self, Key: &Keystroke, ParentMode: bool, EmptyTarget: bool) -> BackspaceDecision {

		if Key.key != "backspace" {
			return BackspaceDecision::Pass;
		}
		let WasDown = std::mem::replace(&mut self.down, true);
		if !ParentMode || !EmptyTarget || Key.modifiers.modified() {
			return BackspaceDecision::Pass;
		}
		if WasDown { BackspaceDecision::Consume } else { BackspaceDecision::Navigate }

	}

	pub(crate) fn release(&mut self, Key: &Keystroke) {
		if Key.key == "backspace" {
			self.reset();
		}
	}

	pub(crate) fn reset(&mut self) {
		self.down = false;
	}
}

fn nav_bindings() -> [KeyBinding; 4] {
	[
		KeyBinding::new("alt-left", GoBack, None),
		KeyBinding::new("alt-right", GoForward, None),
		KeyBinding::new("back", GoBack, None),
		KeyBinding::new("forward", GoForward, None),
	]
}

fn bind(Cx: &mut App) {

	let F = Some(FOLDER_CTX);
	bind_defaults(Cx, [KeyBinding::new("tab", LeaveTree, Some(TREE_CTX))]);
	bind_defaults(Cx, [
		KeyBinding::new("tab", FocusNextPane, Some(FOLDER_CTX)),
		KeyBinding::new("shift-tab", FocusPrevPane, Some(FOLDER_CTX)),
		KeyBinding::new("shift-tab", FocusPrevPane, Some(TREE_CTX)),
		KeyBinding::new("tab", FocusNextPane, Some(PICK_NAME_CTX)),
		KeyBinding::new("shift-tab", FocusPrevPane, Some(PICK_NAME_CTX)),
	]);
	bind_defaults(Cx, [KeyBinding::new("tab", DialogNext, Some(DIALOG_CTX)), KeyBinding::new("shift-tab", DialogPrev, Some(DIALOG_CTX))]);
	bind_defaults(Cx, nav_bindings());
	bind_defaults(Cx, [
		KeyBinding::new("alt-up", GoUp, None),
		KeyBinding::new("alt-home", GoHome, None),
		KeyBinding::new("backspace", BackspaceBack, F),
		KeyBinding::new("f5", Refresh, None),
		KeyBinding::new("ctrl-r", Refresh, None),
		KeyBinding::new("enter", OpenSelected, F),
		KeyBinding::new("ctrl-enter", OpenInDirectLook, F),
		KeyBinding::new("down", SelectNext, F),
		KeyBinding::new("up", SelectPrev, F),
		KeyBinding::new("home", SelectFirst, F),
		KeyBinding::new("end", SelectLast, F),
		KeyBinding::new("shift-home", ExtendFirst, F),
		KeyBinding::new("shift-end", ExtendLast, F),
		KeyBinding::new("shift-pagedown", ExtendPageDown, F),
		KeyBinding::new("shift-pageup", ExtendPageUp, F),
		KeyBinding::new("ctrl-a", SelectAll, F),
		KeyBinding::new("shift-down", ExtendNext, F),
		KeyBinding::new("shift-up", ExtendPrev, F),
		KeyBinding::new("pagedown", PageDown, F),
		KeyBinding::new("pageup", PageUp, F),
		KeyBinding::new("escape", ClearSelection, F),
		KeyBinding::new("alt-enter", Properties, F),
		KeyBinding::new("ctrl-c", CopyItems, F),
		KeyBinding::new("ctrl-x", CutItems, F),
		KeyBinding::new("ctrl-v", PasteItems, F),
		KeyBinding::new("ctrl-shift-v", PasteIntoSelected, F),
		KeyBinding::new("ctrl-insert", CopyItems, F),
		KeyBinding::new("shift-insert", PasteItems, F),
		KeyBinding::new("delete", DeleteItems, F),
		KeyBinding::new("ctrl-d", DeleteItems, F),
		KeyBinding::new("ctrl-alt-d", DuplicateItems, F),
		KeyBinding::new("shift-f5", CopyToOtherPane, F),
		KeyBinding::new("shift-f6", MoveToOtherPane, F),
		KeyBinding::new("shift-delete", DeletePermanently, F),
		KeyBinding::new("f2", RenameItem, F),
		KeyBinding::new("f4", EditFiles, F),
		KeyBinding::new("ctrl-shift-n", NewFolder, F),
		KeyBinding::new("shift-f10", ShowContextMenu, F),
		KeyBinding::new("menu", ShowContextMenu, F),
		KeyBinding::new("ctrl-shift-c", CopyPath, F),
		KeyBinding::new("left", SelectLeft, F),
		KeyBinding::new("right", SelectRight, F),
		KeyBinding::new("shift-left", ExtendLeft, F),
		KeyBinding::new("shift-right", ExtendRight, F),
		KeyBinding::new("ctrl-shift-1", ViewDetails, None),
		KeyBinding::new("ctrl-shift-2", ViewGrid, None),
		KeyBinding::new("ctrl-shift-3", ViewColumns, None),
		KeyBinding::new("ctrl-shift-4", ViewCards, None),
		KeyBinding::new("ctrl-shift-5", ViewList, None),
		KeyBinding::new("ctrl-shift-6", ViewPhotos, None),
		KeyBinding::new("ctrl-z", Undo, F),
		KeyBinding::new("alt-p", TogglePreview, None),
		KeyBinding::new("ctrl-b", ToggleSidebar, None),
		KeyBinding::new("ctrl-shift-b", ToggleToolbar, None),
		KeyBinding::new("ctrl-y", Redo, F),
		KeyBinding::new("ctrl-shift-k", DuplicateTab, None),
		KeyBinding::new("ctrl-alt-c", CopyPathQuoted, F),
		KeyBinding::new("ctrl-alt-t", ToggleTheme, None),
		KeyBinding::new("ctrl-shift-d", ToggleDualPane, None),
		KeyBinding::new("shift-f2", ComparePanes, None),
		KeyBinding::new("alt-f1", DrivePickerLeft, None),
		KeyBinding::new("alt-f2", DrivePickerRight, None),
		KeyBinding::new("f6", SwitchPane, None),
		KeyBinding::new("ctrl-shift-p", ToggleCommandPalette, None),
		KeyBinding::new("ctrl-alt-shift-r", RestartApp, None),
		KeyBinding::new("f1", ToggleCommandPalette, None),
		KeyBinding::new("ctrl-p", SearchFolderHistory, None),
		KeyBinding::new("ctrl-shift-a", SearchTabs, None),
		KeyBinding::new("ctrl-g", QuickJump, None),
		KeyBinding::new("ctrl-,", GoSettings, None),
		KeyBinding::new("ctrl-t", NewTab, None),
		KeyBinding::new("ctrl-n", NewWindow, None),
		KeyBinding::new("ctrl-shift-s", AddToShelf, F),
		KeyBinding::new("ctrl-space", ToggleSelection, F),
		KeyBinding::new("ctrl-shift-g", ToggleAllGroups, F),
		KeyBinding::new("f11", ToggleFullscreen, None),
		KeyBinding::new("ctrl-=", ZoomIn, F),
		KeyBinding::new("ctrl-+", ZoomIn, F),
		KeyBinding::new("ctrl--", ZoomOut, F),
		KeyBinding::new("ctrl-w", CloseTab, None),
		KeyBinding::new("ctrl-shift-w", CloseActivePane, None),
		KeyBinding::new("ctrl-alt-enter", OpenInNewWindow, F),
		KeyBinding::new("shift-enter", OpenSelectedInNewTab, F),
		KeyBinding::new("ctrl-tab", NextTab, None),
		KeyBinding::new("ctrl-shift-tab", PrevTab, None),
		KeyBinding::new("ctrl-pagedown", NextTab, None),
		KeyBinding::new("ctrl-pageup", PrevTab, None),
		KeyBinding::new("ctrl-shift-t", ReopenClosedTab, None),
		KeyBinding::new("ctrl-1", SelectTab1, None),
		KeyBinding::new("ctrl-2", SelectTab2, None),
		KeyBinding::new("ctrl-3", SelectTab3, None),
		KeyBinding::new("ctrl-4", SelectTab4, None),
		KeyBinding::new("ctrl-5", SelectTab5, None),
		KeyBinding::new("ctrl-6", SelectTab6, None),
		KeyBinding::new("ctrl-7", SelectTab7, None),
		KeyBinding::new("ctrl-8", SelectTab8, None),
		KeyBinding::new("ctrl-9", SelectTab9, None),
		KeyBinding::new("ctrl-l", FocusAddress, None),
		KeyBinding::new("alt-d", FocusAddress, None),
		KeyBinding::new("ctrl-f", FocusSearch, None),
		KeyBinding::new("ctrl-e", FocusSearch, None),
		KeyBinding::new("ctrl-shift-f", ToggleFilter, None),
		KeyBinding::new("ctrl-h", ToggleHidden, None),
		KeyBinding::new("ctrl-shift-`", OpenTerminal, None),
	]);
	bind_layout_shifted(Cx);
	bind_layout_digits(Cx);

}

thread_local! {
	static LAYOUT_FORMS: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn bind_layout_shifted(Cx: &mut App) {

	let Wanted: [(u16, Box<dyn Fn() -> Box<dyn Action>>); 7] = [
		(0x31, Box::new(|| Box::new(ViewDetails))),
		(0x32, Box::new(|| Box::new(ViewGrid))),
		(0x33, Box::new(|| Box::new(ViewColumns))),
		(0x34, Box::new(|| Box::new(ViewCards))),
		(0x35, Box::new(|| Box::new(ViewList))),
		(0x36, Box::new(|| Box::new(ViewPhotos))),
		(0xC0, Box::new(|| Box::new(OpenTerminal))),
	];
	let mut Bindings = Vec::new();
	let mut Forms = Vec::new();
	for (Vk, action) in Wanted {
		let Some(Ch) = fw_win::keys::shifted_char(Vk) else { continue };
		if Ch.chars().any(|c| c.is_alphanumeric()) {
			continue;
		}
		if matches!(Ch.as_str(), "+" | "-" | "=") {
			continue;
		}
		let Keys = format!("ctrl-{Ch}");
		match KeyBinding::load(&Keys, action(), None, false, None, Cx) {
			Ok(B) => {
				Bindings.push(B);
				Forms.push(Keys);
			}
			Err(E) => log::debug!("layout binding {Keys:?}: {E}"),
		}
	}
	let Forms = Forms.join(" ");
	let Said = LAYOUT_FORMS.with(|F| F.replace(Forms.clone()));
	if Said != Forms {
		log::info!(target: "foldwick::start", "shortcuts: Ctrl+Shift+1..6 and the terminal's keys arrive as [{Forms}] on this keyboard layout");
	}
	bind_defaults(Cx, Bindings);

}

fn digit_form_wanted(Key: &str) -> bool {

	let mut Chars = Key.chars();
	let (Some(c), None) = (Chars.next(), Chars.next()) else { return false };
	!c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '=')

}

fn bind_layout_digits(Cx: &mut App) {

	let Actions: [Box<dyn Fn() -> Box<dyn Action>>; 9] = [
		Box::new(|| Box::new(SelectTab1)),
		Box::new(|| Box::new(SelectTab2)),
		Box::new(|| Box::new(SelectTab3)),
		Box::new(|| Box::new(SelectTab4)),
		Box::new(|| Box::new(SelectTab5)),
		Box::new(|| Box::new(SelectTab6)),
		Box::new(|| Box::new(SelectTab7)),
		Box::new(|| Box::new(SelectTab8)),
		Box::new(|| Box::new(SelectTab9)),
	];
	let mut Bindings = Vec::new();
	for (I, action) in Actions.iter().enumerate() {
		let Some(Ch) = fw_win::keys::unshifted_char(0x31 + I as u16) else { continue };
		if !digit_form_wanted(&Ch) {
			continue;
		}
		let Keys = format!("ctrl-{Ch}");
		match KeyBinding::load(&Keys, action(), None, false, None, Cx) {
			Ok(B) => Bindings.push(B),
			Err(E) => log::debug!("layout binding {Keys:?}: {E}"),
		}
	}
	bind_defaults(Cx, Bindings);

}

#[cfg(test)]
mod tests {
	use super::{BackspaceDecision, DuplicateItems, FOLDER_CTX, NewTab, ParentBackspace, ZoomIn, nav_bindings, parent_backspace_target, short_name, types_text, without_customized};
	use fw_core::Location;
	use gpui::{Action, KeyBinding, Keymap, Keystroke, OperatingSystem};

	#[test]
	fn only_layout_digit_forms_that_take_nothing_else_are_bound() {

		for K in ["&", "é", "\"", "'", "(", "è", "_", "ç"] {
			assert!(super::digit_form_wanted(K), "{K}");
		}
		for K in ["2", "a", "-", "+", "=", "ab", ""] {
			assert!(!super::digit_form_wanted(K), "{K}");
		}

	}

	#[test]
	fn rebinding_keeps_control_keys_and_later_window_bindings_once() {

		let Map = Keymap::new(vec![
			KeyBinding::new("tab", fw_ui::input::NextField, Some("FwField")),
			KeyBinding::new("ctrl-t", NewTab, None),
			KeyBinding::new("ctrl-d", DuplicateItems, None),
			KeyBinding::new("ctrl-+", ZoomIn, Some("DesktopView")),
		]);
		let Kept = super::Bound(1..3).remaining(&Map).unwrap();
		let Names: Vec<_> = Kept.iter().map(|B| B.action().name()).collect();
		assert_eq!(Names, ["fw_field::NextField", "foldwick::ZoomIn"]);
		assert!(super::Bound(1..5).remaining(&Map).is_none());

	}

	#[test]
	fn saved_shortcuts_keep_their_action_names() {

		assert_eq!(NewTab.name(), "foldwick::NewTab");
		#[cfg(windows)]
		assert_eq!(crate::shell::desktop::IconsLarge.name(), "foldwick_desktop::IconsLarge");

	}

	fn key(Keys: &str) -> Keystroke {
		Keystroke::parse_with_os(Keys, OperatingSystem::Windows).unwrap()
	}

	#[test]
	fn parent_backspace_navigates_once_until_release() {

		let mut State = ParentBackspace::default();
		let Backspace = key("backspace");
		assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Navigate);
		for _ in 0..5 {
			assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Consume);
		}
		State.release(&key("a"));
		assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Consume);
		State.release(&Backspace);
		assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Navigate);

	}

	#[test]
	fn clearing_the_filter_does_not_navigate_until_a_new_press() {

		let mut State = ParentBackspace::default();
		let Backspace = key("backspace");
		assert_eq!(State.press(&Backspace, true, false), BackspaceDecision::Pass);
		assert_eq!(State.press(&Backspace, true, false), BackspaceDecision::Pass);
		assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Consume);
		State.release(&Backspace);
		assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Navigate);
		assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Consume);

	}

	#[test]
	fn parent_backspace_leaves_history_other_inputs_and_modified_keys_alone() {

		let mut State = ParentBackspace::default();
		let Backspace = key("backspace");
		for _ in 0..3 {
			assert_eq!(State.press(&Backspace, false, true), BackspaceDecision::Pass);
		}
		State.release(&Backspace);
		assert_eq!(State.press(&Backspace, true, false), BackspaceDecision::Pass);
		assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Consume);
		State.release(&Backspace);
		for Keys in ["shift-backspace", "ctrl-backspace", "alt-left", "alt-up"] {
			let K = key(Keys);
			assert_eq!(State.press(&K, true, true), BackspaceDecision::Pass);
			State.release(&K);
		}
		assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Navigate);
		State.reset();
		assert_eq!(State.press(&Backspace, true, true), BackspaceDecision::Navigate);

	}

	#[test]
	fn parent_backspace_yields_to_shortcut_recording_even_with_list_focus() {

		let Folder = Location::Path("C:\\test".into());
		let mut State = ParentBackspace::default();
		let Backspace = key("backspace");
		for Filter in [None, Some(true)] {
			let Target = parent_backspace_target(&Folder, true, Filter, true, false, true);
			assert!(!Target);
			assert_eq!(State.press(&Backspace, true, Target), BackspaceDecision::Pass);
			State.release(&Backspace);
		}
		let Target = parent_backspace_target(&Folder, false, None, true, false, true);
		assert_eq!(State.press(&Backspace, true, Target), BackspaceDecision::Navigate);

	}

	#[test]
	fn parent_backspace_excludes_settings_and_other_non_list_pages() {
		for Page in [Location::Settings, Location::Home, Location::Downloads, Location::RecycleBin, Location::DiskUsage("C:\\test".into())] {
			for Filter in [None, Some(true)] {
				assert!(!parent_backspace_target(&Page, false, Filter, true, false, true));
			}
		}
	}

	#[test]
	fn parent_backspace_only_uses_exact_list_or_empty_filter_focus() {

		let Folder = Location::Path("C:\\test".into());
		assert!(parent_backspace_target(&Folder, false, None, true, false, true));
		assert!(parent_backspace_target(&Folder, false, Some(true), false, false, true));
		assert!(!parent_backspace_target(&Folder, false, Some(false), true, false, true));
		assert!(!parent_backspace_target(&Folder, false, None, false, false, true));
		assert!(!parent_backspace_target(&Folder, false, None, true, true, true));
		assert!(!parent_backspace_target(&Folder, false, None, true, false, false));

	}

	#[test]
	fn a_custom_shortcut_takes_the_place_of_the_built_in_one() {

		let Defaults = || {
			[
				KeyBinding::new("ctrl-alt-d", DuplicateItems, Some(FOLDER_CTX)),
				KeyBinding::new("ctrl-=", ZoomIn, Some(FOLDER_CTX)),
				KeyBinding::new("ctrl-+", ZoomIn, Some(FOLDER_CTX)),
				KeyBinding::new("ctrl-t", NewTab, None),
			]
		};
		let Names = |B: Vec<KeyBinding>| B.iter().map(|B| short_name(B.action().name()).to_string()).collect::<Vec<_>>();
		assert_eq!(without_customized(Defaults(), &Default::default()).len(), 4);
		let Custom = ["DuplicateItems".to_string(), short_name("foldwick::ZoomIn").to_string()].into_iter().collect();
		assert_eq!(Names(without_customized(Defaults(), &Custom)), ["NewTab"]);

	}

	#[test]
	fn a_shortcut_that_types_a_character_is_known_from_one_that_does_not() {

		for Keys in ["f", "F", "shift-f", "1", "-", "shift--", "/", "space", "shift-space", "ğ"] {
			assert!(types_text(Keys), "{Keys}");
		}
		for Keys in ["ctrl-f", "alt-f", "ctrl-shift-n", "win-e", "ctrl--", "f2", "f12", "delete", "enter", "shift-f10", "ctrl-k ctrl-f", "g g", "back", "forward", ""] {
			assert!(!types_text(Keys), "{Keys}");
		}

	}

	#[test]
	fn only_backspace_and_delete_alone_are_kept_for_text_boxes() {

		assert!(super::deletes("backspace") && super::deletes("delete"));
		for Keys in ["ctrl-backspace", "shift-delete", "f2", ""] {
			assert!(!super::deletes(Keys), "{Keys}");
		}

	}

	#[test]
	fn browser_back_and_forward_keys_bind_to_history_navigation() {

		let Bindings = nav_bindings();
		for Os in [OperatingSystem::Windows, OperatingSystem::Linux] {
			let Back = Keystroke::parse_with_os("back", Os).unwrap();
			let Forward = Keystroke::parse_with_os("forward", Os).unwrap();
			assert!(
				Bindings.iter().any(|b| matches!(b.keystrokes(), [k] if Back.should_match(k)) && short_name(b.action().name()) == "GoBack"),
				"browser back key must trigger GoBack on {Os:?}"
			);
			assert!(
				Bindings.iter().any(|b| matches!(b.keystrokes(), [k] if Forward.should_match(k)) && short_name(b.action().name()) == "GoForward"),
				"browser forward key must trigger GoForward on {Os:?}"
			);
		}
		let Custom = ["GoBack".to_string()].into_iter().collect();
		let Remaining = without_customized(Bindings, &Custom);
		assert_eq!(Remaining.len(), 2);
		assert!(Remaining.iter().all(|b| short_name(b.action().name()) == "GoForward"));

	}
}
