use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fw_ui::input::{InputEvent, InputState};
use fw_ui::scrollbar::{Scrollbar, ScrollbarMode};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::bookmarks::Bookmark;
use crate::theme::{self, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpMode {
	Workspace,
	PickerOpen,
	PickerSave,
	PickerFolder,
}

impl JumpMode {
	pub fn folders_only(self) -> bool {
		self == JumpMode::PickerFolder
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
	OpenFoldwick = 0,
	OpenExplorer = 1,
	Bookmark = 2,
	Recent = 3,
	Indexed = 4,
}

impl Origin {
	fn tag(self) -> Option<&'static str> {
		match self {
			Origin::OpenFoldwick => Some(crate::t!("Open")),
			Origin::OpenExplorer => Some(crate::t!("Explorer")),
			Origin::Bookmark => Some(crate::t!("Bookmark")),
			Origin::Recent => Some(crate::t!("Recent")),
			Origin::Indexed => None,
		}
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
	pub path: PathBuf,
	pub name: String,
	pub is_dir: bool,
	pub origin: Origin,
}

impl Entry {
	pub fn folder(path: PathBuf, Origin: Origin) -> Self {

		let Name = fw_core::history::display_name(&path);
		Self { path, name: Name, is_dir: true, origin: Origin }

	}

	pub fn from_disk(path: PathBuf, IsDir: bool) -> Self {

		let Name = if IsDir {
			fw_core::history::display_name(&path)
		} else {
			crate::quick_search::file_name(&path)
		};
		Self { path, name: Name, is_dir: IsDir, origin: Origin::Indexed }

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IndexHint {
	Ready,
	Building,
	Off,
}

pub enum QuickJumpEvent {
	Dismiss,
	NavigateFolder(PathBuf),
	PickFile { path: PathBuf, reveal_only: bool },
	TypedPath(String),
}

impl EventEmitter<QuickJumpEvent> for QuickJump {}

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(if cfg!(target_os = "linux") { 160 } else { 60 });

pub(crate) fn path_key(P: &Path) -> String {

	let Raw = P.to_string_lossy();
	#[cfg(target_os = "linux")]
	if P.is_absolute() {
		let Trimmed = Raw.trim_end_matches('/');
		return if Trimmed.is_empty() { "/".into() } else { Trimmed.to_owned() };
	}
	let Trimmed = Raw.trim_end_matches(['\\', '/']);
	if Trimmed.len() == 2 && Trimmed.as_bytes().get(1) == Some(&b':') {
		format!("{}\\", Trimmed.to_lowercase())
	} else {
		Trimmed.to_lowercase()
	}

}

fn as_typed_path(Q: &str) -> Option<String> {

	let T = Q.trim().trim_matches('"');
	let B = T.as_bytes();
	let Looks = (B.len() >= 2 && B[1] == b':' && B[0].is_ascii_alphabetic()) || T.starts_with("\\\\") || T.starts_with('%');
	Looks.then(|| T.to_string())

}

pub(crate) fn local_bookmarks(Items: &[Bookmark]) -> Vec<Entry> {

	fn walk(Items: &[Bookmark], Out: &mut Vec<Entry>) {
		for Item in Items {
			match Item {
				Bookmark::Link { name: Name, target: Target } => {
					if let Some(path) = crate::bookmarks::local_path(Target) {
						let Label = if Name.trim().is_empty() { fw_core::history::display_name(&path) } else { Name.clone() };
						Out.push(Entry { path, name: Label, is_dir: true, origin: Origin::Bookmark });
					}
				}
				Bookmark::Folder { children: Children, .. } => walk(Children, Out),
			}
		}
	}
	let mut Out = Vec::new();
	walk(Items, &mut Out);
	Out

}

pub(crate) fn index_search_token(Query: &str) -> Option<String> {

	let mut Best: Option<&str> = None;
	for W in Query.split_whitespace() {
		let Trimmed = W.trim_matches(['\\', '/']);
		if Trimmed.is_empty() {
			continue;
		}
		let Better = match Best {
			None => true,
			Some(Prev) => Trimmed.chars().count() >= Prev.chars().count(),
		};
		if Better {
			Best = Some(Trimmed);
		}
	}
	Best.map(str::to_string)

}

pub(crate) fn match_entry(Name: &str, PathStr: &str, Words: &[String]) -> Option<i32> {

	if Words.is_empty() {
		return Some(0);
	}
	let FoldedName = crate::quick_search::fold(Name);
	let FoldedPath = crate::quick_search::fold(PathStr);
	let mut Total = 0i32;
	for W in Words {
		let Exact = if FoldedName == *W {
			120
		} else if FoldedName.starts_with(W.as_str()) {
			40
		} else {
			0
		};
		let Short = (32 - FoldedName.chars().count() as i32).max(0);
		let ByName = crate::command_palette::score(&FoldedName, W).map(|S| S + 40 + Exact + Short);
		let ByPath = crate::command_palette::score(&FoldedPath, W);
		Total += ByName.max(ByPath)?;
	}
	Some(Total)

}

fn origin_bonus(Origin: Origin, IsDir: bool, Mode: JumpMode) -> i32 {

	let Base = match Origin {
		Origin::OpenFoldwick => 160,
		Origin::OpenExplorer => 130,
		Origin::Bookmark => 95,
		Origin::Recent => 50,
		Origin::Indexed => 0,
	};
	let DirBonus = if IsDir {
		match Mode {
			JumpMode::PickerSave => 120,
			JumpMode::PickerOpen | JumpMode::Workspace => 25,
			JumpMode::PickerFolder => 0,
		}
	} else {
		0
	};
	Base + DirBonus

}

pub(crate) fn merge_rows(
	Mode: JumpMode,
	CurrentDir: Option<&Path>,
	RawQuery: &str,
	Locals: &[Entry],
	Indexed: &[Entry],
) -> (Option<String>, Vec<Entry>) {

	let Typed = as_typed_path(RawQuery);
	let Folded = crate::quick_search::fold(RawQuery.trim());
	let Words: Vec<String> = Folded.split_whitespace().map(str::to_string).collect();
	let CurrentKey = CurrentDir.map(path_key);

	if Words.is_empty() {
		let mut Seen = HashSet::new();
		let mut Out = Vec::new();
		for E in Locals {
			if Mode.folders_only() && !E.is_dir {
				continue;
			}
			let K = path_key(&E.path);
			if CurrentKey.as_deref() == Some(K.as_str()) {
				continue;
			}
			if Seen.insert(K) {
				Out.push(E.clone());
				if Out.len() >= 40usize {
					break;
				}
			}
		}
		return (Typed, Out);
	}

	let mut Seen = HashSet::new();
	let mut Scored: Vec<(i32, Origin, usize, Entry)> = Vec::new();
	for (Idx, E) in Locals.iter().chain(Indexed.iter()).enumerate() {
		if Mode.folders_only() && !E.is_dir {
			continue;
		}
		let K = path_key(&E.path);
		if !Seen.insert(K) {
			continue;
		}
		let PathStr = E.path.to_string_lossy();
		let Some(M) = match_entry(&E.name, &PathStr, &Words) else { continue };
		let Depth = E.path.components().count() as i32;
		let Total = M + origin_bonus(E.origin, E.is_dir, Mode) - Depth * 3;
		Scored.push((Total, E.origin, Idx, E.clone()));
	}
	Scored.sort_by(|A, B| B.0.cmp(&A.0).then(A.1.cmp(&B.1)).then(A.2.cmp(&B.2)));
	Scored.truncate(40usize);
	(Typed, Scored.into_iter().map(|(_, _, _, E)| E).collect())

}

fn search_disk(Query: &str, Mode: JumpMode, IndexOn: bool, IncludeHidden: bool) -> (Vec<Entry>, IndexHint) {

	let Trimmed = Query.trim();
	if Trimmed.is_empty() {
		return (Vec::new(), IndexHint::Ready);
	}
	let DirsOnly = Mode.folders_only();
	let Folded = crate::quick_search::fold(Trimmed);
	let Words: Vec<String> = Folded.split_whitespace().map(str::to_string).collect();
	if Words.is_empty() {
		return (Vec::new(), IndexHint::Ready);
	}
	let Some(Token) = index_search_token(Trimmed) else {
		return (Vec::new(), IndexHint::Ready);
	};
	let TokenFolded = crate::quick_search::fold(&Token);
	let Glob = Token.contains(['*', '?']);
	let PerRoot = if Words.len() > 1 { 180 } else { 60 };

	let Status = fw_win::indexer::status();
	let mut ReadyRoots = 0usize;
	let mut Building = IndexOn && Status.is_empty();
	let mut Entries = Vec::new();
	let mut Seen = HashSet::new();

	for (Root, State, _, _) in Status {
		match State {
			fw_win::indexer::State::Ready => ReadyRoots += 1,
			fw_win::indexer::State::Building => {
				Building = true;
				continue;
			}
			fw_win::indexer::State::Failed => continue,
		}
		let Rank = |Name: &str| if Glob { Some(500) } else { crate::quick_search::score(Name, &TokenFolded) };
		if let Some(Found) = fw_win::indexer::search_ranked_entries(&Token, &Root, IncludeHidden, DirsOnly, PerRoot, &Rank) {
			for (_, path, IsDir) in Found {
				let K = path_key(&path);
				if !Seen.insert(K) {
					continue;
				}
				let entry = Entry::from_disk(path, IsDir);
				if Words.len() == 1 || match_entry(&entry.name, &entry.path.to_string_lossy(), &Words).is_some() {
					Entries.push(entry);
				}
			}
		}
	}

	if ReadyRoots > 0 {
		return (Entries, IndexHint::Ready);
	}

	if fw_win::everything::available() {
		let EvHits = fw_win::everything::search(Trimmed, DirsOnly, 150);
		let Out = EvHits.into_iter().map(|(P, IsDir)| Entry::from_disk(P, IsDir)).collect();
		return (Out, IndexHint::Ready);
	}

	let Hint = if Building { IndexHint::Building } else if !IndexOn { IndexHint::Off } else { IndexHint::Ready };
	(Entries, Hint)

}

pub struct QuickJump {
	input: Entity<InputState>,
	mode: JumpMode,
	current_dir: Option<PathBuf>,
	index_on: bool,
	include_hidden: bool,
	locals: Vec<Entry>,
	indexed: Vec<Entry>,
	typed_path: Option<String>,
	rows: Vec<Entry>,
	selected: usize,
	hint: IndexHint,
	search_gen: u64,
	scroll: ScrollHandle,
	_sub: Subscription,
	_search_task: Option<Task<()>>,
	_explorer_task: Option<Task<()>>,
}

impl QuickJump {
	pub fn new(
		Mode: JumpMode,
		CurrentDir: Option<PathBuf>,
		OpenOwn: Vec<PathBuf>,
		Bookmarks: Vec<Bookmark>,
		Recent: Vec<crate::folder_history::Visit>,
		IndexOn: bool,
		IncludeHidden: bool,
		Window: &mut Window,
		Cx: &mut Context<Self>,
	) -> Self {

		let Placeholder = match Mode {
			JumpMode::PickerFolder => crate::t!("Quick jump: switch folder or search drives…"),
			JumpMode::PickerSave => crate::t!("Quick jump: switch save folder or search drives…"),
			JumpMode::PickerOpen | JumpMode::Workspace => crate::t!("Quick jump: open folders, bookmarks, or search drives…"),
		};
		let Input = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(Placeholder));
		let Sub = Cx.subscribe_in(&Input, Window, |This, _, Ev: &InputEvent, Window, Cx| match Ev {
			InputEvent::Change => This.on_query_change(Window, Cx),
			InputEvent::PressEnter { .. } => This.activate_selected(false, Cx),
			_ => {}
		});
		Input.update(Cx, |S, Cx| S.focus(Window, Cx));

		let mut Locals = Vec::new();
		for P in OpenOwn {
			Locals.push(Entry::folder(P, Origin::OpenFoldwick));
		}
		Locals.extend(local_bookmarks(&Bookmarks));
		for V in Recent {
			Locals.push(Entry::folder(V.path, Origin::Recent));
		}

		let ExplorerTask = Cx.spawn_in(Window, async move |This, Cx| {
			let Folders = Cx.background_executor().spawn(async move { fw_win::look::target::open_explorer_folders() }).await;
			if Folders.is_empty() {
				return;
			}
			let _ = This.update(Cx, |This, Cx| {
				let InsertAt = This.locals.iter().take_while(|E| E.origin == Origin::OpenFoldwick).count();
				let ExplorerEntries = Folders.into_iter().map(|P| Entry::folder(P, Origin::OpenExplorer));
				This.locals.splice(InsertAt..InsertAt, ExplorerEntries);
				This.rebuild_rows(false, Cx);
			});
		});

		let mut This = Self {
			input: Input,
			mode: Mode,
			current_dir: CurrentDir,
			index_on: IndexOn,
			include_hidden: IncludeHidden,
			locals: Locals,
			indexed: Vec::new(),
			typed_path: None,
			rows: Vec::new(),
			selected: 0,
			hint: IndexHint::Ready,
			search_gen: 0,
			scroll: ScrollHandle::new(),
			_sub: Sub,
			_search_task: None,
			_explorer_task: Some(ExplorerTask),
		};
		This.rebuild_rows(true, Cx);
		This

	}

	fn on_query_change(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.search_gen = self.search_gen.wrapping_add(1);
		let Generation = self.search_gen;
		let Raw = self.input.read(Cx).value().to_string();
		if Raw.trim().is_empty() {
			self._search_task = None;
			self.indexed.clear();
			self.hint = IndexHint::Ready;
			self.rebuild_rows(true, Cx);
			return;
		}
		self.indexed.clear();
		self.rebuild_rows(true, Cx);

		let Mode = self.mode;
		let IndexOn = self.index_on;
		let IncludeHidden = self.include_hidden;
		self._search_task = Some(Cx.spawn_in(Window, async move |This, Cx| {
			Cx.background_executor().timer(SEARCH_DEBOUNCE).await;
			let (Hits, Hint) = Cx.background_executor().spawn(async move { search_disk(&Raw, Mode, IndexOn, IncludeHidden) }).await;
			let _ = This.update(Cx, |This, Cx| {
				if This.search_gen != Generation {
					return;
				}
				This.indexed = Hits;
				This.hint = Hint;
				This.rebuild_rows(false, Cx);
			});
		}));

	}

	fn rebuild_rows(&mut self, ResetSelection: bool, Cx: &mut Context<Self>) {

		let Raw = self.input.read(Cx).value().to_string();
		let (Typed, Rows) = merge_rows(self.mode, self.current_dir.as_deref(), &Raw, &self.locals, &self.indexed);
		self.typed_path = Typed;
		self.rows = Rows;
		let Total = self.row_count();
		if ResetSelection || Total == 0 {
			self.selected = 0;
			self.scroll.set_offset(point(px(0.), px(0.)));
		} else if self.selected >= Total {
			self.selected = Total - 1;
		}
		Cx.notify();

	}

	fn row_count(&self) -> usize {
		self.rows.len() + usize::from(self.typed_path.is_some())
	}

	fn activate_selected(&mut self, RevealOnly: bool, Cx: &mut Context<Self>) {

		let mut Ix = self.selected;
		if let Some(Raw) = &self.typed_path {
			if Ix == 0 {
				Cx.emit(QuickJumpEvent::TypedPath(Raw.clone()));
				return;
			}
			Ix -= 1;
		}
		let Some(entry) = self.rows.get(Ix) else { return };
		if entry.is_dir {
			Cx.emit(QuickJumpEvent::NavigateFolder(entry.path.clone()));
		} else {
			Cx.emit(QuickJumpEvent::PickFile { path: entry.path.clone(), reveal_only: RevealOnly });
		}

	}

	fn render_row(&self, Ix: usize, icon: L, Label: String, Tag: Option<&'static str>, Detail: String, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Sel = Ix == self.selected;
		h_flex()
			.id(("qj-row", Ix))
			.h(px(38.0f32))
			.flex_shrink_0()
			.px_3()
			.gap_2p5()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.text_sm()
			.cursor_pointer()
			.when(Sel, |D| D.bg(P.selection))
			.when(!Sel, |D| D.hover(|S| S.bg(P.hover)))
			.child(Icon::new(icon).size(icon::MD).text_color(if Sel { P.accent } else { P.text_secondary }))
			.child(div().flex_shrink_0().max_w(px(220.)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(Label))
			.when_some(Tag, |D, T| {
				D.child(
					div()
						.flex_shrink_0()
						.px_1p5()
						.py_0p5()
						.rounded(theme::RADIUS_SM)
						.bg(P.hover)
						.border_1()
						.border_color(P.border)
						.text_xs()
						.text_color(P.text_secondary)
						.child(T),
				)
			})
			.child(
				div()
					.flex_1()
					.min_w_0()
					.overflow_hidden()
					.text_ellipsis()
					.whitespace_nowrap()
					.text_right()
					.text_xs()
					.text_color(P.text_tertiary)
					.child(Detail),
			)
			.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| {
				This.selected = Ix;
				This.activate_selected(Ev.modifiers().control, Cx);
			}))
			.into_any_element()

	}
}

impl Render for QuickJump {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let mut List = v_flex()
			.id("quick-jump-list")
			.gap(px(2.0f32))
			.max_h(px(11usize as f32 * 38.0f32 + (11usize - 1) as f32 * 2.0f32))
			.overflow_y_scroll()
			.track_scroll(&self.scroll);

		let mut Ix = 0usize;
		if let Some(Raw) = self.typed_path.clone() {
			List = List.child(self.render_row(Ix, L::FolderOpen, format!("{} {Raw}", crate::t!("Git:")), None, "Enter".into(), &P, Cx));
			Ix += 1;
		}
		let Rows = self.rows.clone();
		for E in Rows {
			let icon = match (E.origin, E.is_dir) {
				(Origin::OpenFoldwick, _) => L::FolderOpen,
				(Origin::OpenExplorer, _) => L::AppWindow,
				(Origin::Bookmark, _) => L::Bookmark,
				(Origin::Recent, _) => L::Clock,
				(Origin::Indexed, true) => L::Folder,
				(Origin::Indexed, false) => L::File,
			};
			let Detail = if E.is_dir {
				E.path.to_string_lossy().into_owned()
			} else {
				E.path.parent().map(|D| D.to_string_lossy().into_owned()).unwrap_or_default()
			};
			List = List.child(self.render_row(Ix, icon, E.name, E.origin.tag(), Detail, &P, Cx));
			Ix += 1;
		}
		let Total = self.row_count();
		let Scrolls = Total > 11usize;

		let HintText = match self.hint {
			IndexHint::Building => Some(crate::t!("File index is building — showing open, bookmarked and recent folders")),
			IndexHint::Off => Some(crate::t!("Enable the file index in Settings to search all drives")),
			IndexHint::Ready => None,
		};
		let FooterTip = if self.mode == JumpMode::PickerFolder {
			crate::t!("Enter: Go to folder  ·  Esc: Close")
		} else {
			crate::t!("Enter: Go / Open  ·  Ctrl+Enter: Show in folder  ·  Esc: Close")
		};

		div()
			.id("quick-jump-scrim")
			.absolute()
			.top_0()
			.left_0()
			.size_full()
			.bg(hsla(0., 0., 0., 0.25))
			.occlude()
			.on_mouse_down(MouseButton::Left, Cx.listener(|_, _, _, Cx| Cx.emit(QuickJumpEvent::Dismiss)))
			.child(
				v_flex()
					.id("quick-jump")
					.absolute()
					.top(px(64.))
					.left(relative(0.5))
					.ml(px(-310.))
					.w(px(620.))
					.p_2()
					.gap_2()
					.rounded(theme::RADIUS)
					.bg(P.card_bg)
					.border_1()
					.border_color(P.border)
					.shadow_lg()
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.capture_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
						let N = This.row_count();
						match Ev.keystroke.key.as_str() {
							"down" if N > 0 => {
								This.selected = (This.selected + 1) % N;
								This.scroll.scroll_to_item(This.selected);
								Cx.stop_propagation();
								Cx.notify();
							}
							"up" if N > 0 => {
								This.selected = (This.selected + N - 1) % N;
								This.scroll.scroll_to_item(This.selected);
								Cx.stop_propagation();
								Cx.notify();
							}
							"enter" if Ev.keystroke.modifiers.control => {
								Cx.stop_propagation();
								This.activate_selected(true, Cx);
							}
							"escape" => {
								Cx.stop_propagation();
								Cx.emit(QuickJumpEvent::Dismiss);
							}
							_ => {}
						}
					}))
					.child(crate::text_menu::palette_input(&self.input, &P, L::Search))
					.child(div().relative().child(List).when(Scrolls, |D| {
						D.child(
							Scrollbar::vertical("quick-jump-scrollbar", &self.scroll, ScrollbarMode::Always),
						)
					}))
					.when(Total == 0, |D| {
						D.child(div().p_3().text_sm().text_color(P.text_secondary).child(crate::t!("No matching folders or files")))
					})
					.child(
						h_flex()
							.px_2()
							.pt_1()
							.border_t_1()
							.border_color(P.divider)
							.justify_between()
							.gap_2()
							.text_xs()
							.text_color(P.text_tertiary)
							.child(FooterTip)
							.when_some(HintText, |D, H| D.child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(H))),
					),
			)

	}
}

#[cfg(test)]
mod tests {
	use super::{Entry, JumpMode, Origin, index_search_token, local_bookmarks, merge_rows, path_key};
	use crate::bookmarks::Bookmark;
	use std::path::{Path, PathBuf};

	fn dir(P: &str, Origin: Origin) -> Entry {
		Entry::folder(PathBuf::from(P), Origin)
	}

	fn file(P: &str) -> Entry {
		Entry::from_disk(PathBuf::from(P), false)
	}

	#[test]
	fn empty_query_prioritizes_open_folders_skips_current_and_deduplicates() {

		let Locals = vec![
			dir(r"C:\Work\Current", Origin::OpenFoldwick),
			dir(r"D:\Projects\App", Origin::OpenFoldwick),
			dir(r"d:\projects\app\", Origin::OpenExplorer),
			dir(r"E:\Docs", Origin::OpenExplorer),
			dir(r"C:\Work\Current\", Origin::Recent),
			dir(r"C:\Users\me\Downloads", Origin::Recent),
		];
		let (Typed, Rows) = merge_rows(JumpMode::PickerSave, Some(Path::new(r"C:\Work\Current")), "", &Locals, &[]);
		assert!(Typed.is_none());
		let Paths: Vec<_> = Rows.iter().map(|R| (R.path.to_string_lossy().into_owned(), R.origin)).collect();
		assert_eq!(
			Paths,
			vec![
				(r"D:\Projects\App".to_string(), Origin::OpenFoldwick),
				(r"E:\Docs".to_string(), Origin::OpenExplorer),
				(r"C:\Users\me\Downloads".to_string(), Origin::Recent),
			]
		);

	}

	#[test]
	fn multi_word_query_matches_across_parent_path_and_name() {

		let Indexed = vec![
			file(r"C:\AI\foldwick\crates\fw-app\src\picker.rs"),
			file(r"C:\Other\picker.rs"),
			dir(r"C:\AI\foldwick\outputs", Origin::Indexed),
		];
		let (_, Rows) = merge_rows(JumpMode::PickerOpen, None, "foldwick picker", &[], &Indexed);
		assert_eq!(Rows.len(), 1);
		assert_eq!(Rows[0].path, PathBuf::from(r"C:\AI\foldwick\crates\fw-app\src\picker.rs"));

	}

	#[test]
	fn save_mode_prefers_folders_and_folder_mode_drops_files() {

		let Indexed = vec![
			file(r"C:\Work\report.pdf"),
			dir(r"C:\Work\reports", Origin::Indexed),
		];
		let (_, SaveRows) = merge_rows(JumpMode::PickerSave, None, "report", &[], &Indexed);
		assert_eq!(SaveRows.len(), 2);
		assert!(SaveRows[0].is_dir, "Save mode should rank destination folders above files");

		let (_, FolderRows) = merge_rows(JumpMode::PickerFolder, None, "report", &[], &Indexed);
		assert_eq!(FolderRows.len(), 1);
		assert!(FolderRows[0].is_dir);

	}

	#[test]
	fn index_token_picks_longest_word_and_prefers_leaf_on_tie() {

		assert_eq!(index_search_token("ai picker").as_deref(), Some("picker"));
		assert_eq!(index_search_token("work docs").as_deref(), Some("docs"));
		assert_eq!(index_search_token("  foldwick  ").as_deref(), Some("foldwick"));
		assert_eq!(index_search_token("   "), None);

	}

	#[test]
	fn local_bookmarks_flattens_nested_and_skips_urls() {

		let Bms = vec![
			Bookmark::Link { name: "Web".into(), target: "https://example.com".into() },
			Bookmark::Link { name: "Work".into(), target: r"D:\Work".into() },
			Bookmark::Folder {
				name: "Group".into(),
				children: vec![Bookmark::Link { name: "".into(), target: r"\\nas\share".into() }],
			},
		];
		let Got = local_bookmarks(&Bms);
		assert_eq!(Got.len(), 2);
		assert_eq!(Got[0].path, PathBuf::from(r"D:\Work"));
		assert_eq!(Got[1].path, PathBuf::from(r"\\nas\share"));

	}

	#[test]
	fn exact_name_and_shallower_path_rank_first() {

		let Indexed = vec![
			file(r"C:\AI\foldwick\target\debug\foldwick_dialog.dll"),
			dir(r"C:\AI\foldwick", Origin::Indexed),
		];
		let (_, Rows) = merge_rows(JumpMode::PickerOpen, None, "foldwick", &[], &Indexed);
		assert_eq!(Rows[0].path, PathBuf::from(r"C:\AI\foldwick"));

	}

	#[cfg(target_os = "linux")]
	#[test]
	fn path_key_keeps_distinct_linux_names() {

		assert_ne!(path_key(Path::new("/tmp/A")), path_key(Path::new("/tmp/a")));
		assert_ne!(path_key(Path::new(r"/tmp/a\")), path_key(Path::new("/tmp/a")));
		assert_eq!(path_key(Path::new("/tmp/a/")), "/tmp/a");
		assert_eq!(path_key(Path::new("/")), "/");

	}

	#[test]
	fn path_key_preserves_drive_root_and_strips_other_trailing_separators() {

		assert_eq!(path_key(Path::new(r"C:\")), r"c:\");
		assert_eq!(path_key(Path::new(r"C:\Foo\")), r"c:\foo");
		assert_eq!(path_key(Path::new(r"c:\foo")), r"c:\foo");

	}
}
