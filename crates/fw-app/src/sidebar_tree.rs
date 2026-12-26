use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use fw_core::navtree::{Change, DirItem, ListFailure, LoadRequest, NavTree, NodeId, RootKind, RootSpec, Row, RowKind, SLOW_LOAD_MS, TreeFilter, TreeKey, norm, scroll_goal, visible_range};
use fw_win::DriveKind;
use fw_win::listing::ListError;
use fw_win::watch::DirWatch;

use super::*;
use fw_ui::tokens::icon;

const INDENT: f32 = 16.;

const NAME_ROOM: f32 = 96.;
const ROW_LEAD: f32 = 8. + 16. + 4. + 16. + 4.;
const ROW_TAIL: f32 = 8.;

const TEXT_ROOM: f32 = 0.75 * 1.618;
const SLIDE_MS: f32 = 180.;

fn indent_of(Depth: u16) -> f32 {
	INDENT * f32::from(Depth)
}

fn row_top(row: usize, RowH: f32, Taller: &[(usize, f32)]) -> f32 {
	row as f32 * RowH + Taller.iter().filter(|(Ix, _)| *Ix < row).map(|(_, More)| More).sum::<f32>()
}

fn row_height(row: usize, RowH: f32, Taller: &[(usize, f32)]) -> f32 {
	RowH + Taller.iter().find(|(Ix, _)| *Ix == row).map_or(0., |(_, More)| *More)
}

fn sideways_goal(Cur: f32, Indent: f32, Width: f32) -> f32 {

	if Width <= 1.0 {
		return Cur.max(0.0);
	}
	let Most = Indent.max(0.0);
	let Least = (Indent + ROW_LEAD + NAME_ROOM + ROW_TAIL - Width).clamp(0.0, Most);
	Cur.clamp(Least, Most)

}

fn sideways_most(Deepest: u16, Width: f32) -> f32 {
	sideways_goal(0.0, indent_of(Deepest), Width.max(0.0)) * f32::from(u8::from(Width > 1.0))
}

pub(crate) const BAR_H: f32 = 12.;
const BAR_THUMB_LEAST: f32 = 0.15;

pub(crate) fn bar_thumb(X: f32, Most: f32, Width: f32) -> (f32, f32) {

	if Most <= 0.0 || Width <= 0.0 {
		return (0.0, 1.0);
	}
	let W = (Width / (Width + Most)).clamp(BAR_THUMB_LEAST, 1.0);
	((1.0 - W) * (X / Most).clamp(0.0, 1.0), W)

}

pub(crate) fn bar_slide(Left: f32, Track: f32, Most: f32, Width: f32) -> f32 {

	let Room = Track * (1.0 - bar_thumb(0.0, Most, Width).1);
	if Room <= 0.0 { 0.0 } else { Most * (Left / Room).clamp(0.0, 1.0) }

}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slide {
	from: f32,
	to: f32,
	since: Option<Instant>,
}

impl Slide {
	const REST: Slide = Slide { from: 0.0, to: 0.0, since: None };

	fn at(&self, Now: Instant) -> (f32, bool) {

		let Some(Since) = self.since else { return (self.to, false) };
		let X = Now.saturating_duration_since(Since).as_secs_f32() * 1000.0 / SLIDE_MS;
		if X >= 1.0 { (self.to, false) } else { (self.from + (self.to - self.from) * fw_win::dock::spring::curve_with(X, 0.0), true) }

	}

	fn go(&mut self, To: f32, Now: Instant, Animated: bool) {

		if (To - self.to).abs() < 0.5 {
			return;
		}
		*self = Slide { from: self.at(Now).0, to: To, since: Animated.then_some(Now) };

	}
}

pub enum TreeEvent {
	Navigate(PathBuf),
	OpenTab(PathBuf, bool),
	Menu(PathBuf),
	KeyMenu(PathBuf, Point<Pixels>),
	Rename(PathBuf),
	Delete(PathBuf, bool),
	Leave,
	Eject(char),
}

fn delete_target(path: &Path) -> Option<PathBuf> {
	path.parent().map(|_| path.to_path_buf())
}

enum Msg {
	Changes(PathBuf, Vec<Change>),
	Rescan(PathBuf),
}

#[derive(Clone, Copy)]
struct Frame {
	mark: Option<(usize, bool)>,
	focused: bool,
	now: u64,
	aside: f32,
}

#[derive(Clone, Copy)]
struct Goal {
	row: usize,
	centre: bool,
	tries: u8,
}

pub struct SidebarTree {
	model: NavTree,
	places: Entity<Places>,
	images: Entity<crate::image_cache::ImageCache>,
	scroll: ScrollHandle,
	focus: FocusHandle,
	tree_top: Rc<Cell<f32>>,
	tree_w: Rc<Cell<f32>>,
	row_h: f32,
	taller: Vec<(usize, f32)>,
	slide: Slide,
	slid_marked: Option<(NodeId, u16)>,
	slid_cursor: Option<(NodeId, u16)>,
	slid_width: f32,
	deepest: (usize, u16),
	epoch: Instant,
	goal: Option<Goal>,
	last_roots: Vec<(PathBuf, String, RootKind)>,
	shown_elsewhere: bool,
	lens: Option<(u64, isize)>,
	selected_in_view: bool,
	in_dialog: bool,
	home: Option<PathBuf>,
	followed: Option<(Option<PathBuf>, bool)>,
	was_home: bool,
	to_top: bool,
	watchers: HashMap<String, DirWatch>,
	typed: crate::shell::desktop::typeahead::TypeSelect,
	pending_watch: HashSet<String>,
	wanted: HashSet<String>,
	tx: mpsc::UnboundedSender<Msg>,
	_rx_task: gpui::Task<()>,
	_subs: Vec<gpui::Subscription>,
}

impl EventEmitter<TreeEvent> for SidebarTree {}

#[derive(Default)]
pub struct Holder {
	view: Option<Entity<SidebarTree>>,
	scroll: ScrollHandle,
	peek_scroll: ScrollHandle,
	pending_peek_frac: Option<f32>,
	in_peek: bool,
	sub: Option<gpui::Subscription>,
	bar_track: Rc<Cell<(f32, f32)>>,
	bar_grab: Rc<Cell<f32>>,
}

#[derive(Clone)]
struct TreeBarDrag;

impl Holder {
	pub(super) fn scroll_handle(&self) -> &ScrollHandle {
		if self.in_peek { &self.peek_scroll } else { &self.scroll }
	}

	pub(super) fn sync_rail_from_peek(&mut self) {

		self.pending_peek_frac = None;
		let PeekY = f32::from(self.peek_scroll.offset().y);
		let PeekMax = f32::from(self.peek_scroll.max_offset().y);
		let RailMax = f32::from(self.scroll.max_offset().y);
		let TargetY = sync_scroll_y(PeekY, PeekMax, RailMax);
		self.scroll.set_offset(point(self.scroll.offset().x, px(TargetY)));

	}

	pub(super) fn sync_peek_from_rail(&mut self) {

		let RailY = f32::from(self.scroll.offset().y);
		let RailMax = f32::from(self.scroll.max_offset().y);
		let PeekMax = f32::from(self.peek_scroll.max_offset().y);
		if PeekMax > 0.0 {
			self.pending_peek_frac = None;
			let TargetY = sync_scroll_y(RailY, RailMax, PeekMax);
			self.peek_scroll.set_offset(point(self.peek_scroll.offset().x, px(TargetY)));
		} else if RailMax > 0.0 && RailY < 0.0 {
			self.pending_peek_frac = Some((-RailY / RailMax).clamp(0.0, 1.0));
			self.peek_scroll.set_offset(point(self.peek_scroll.offset().x, px(RailY)));
		} else {
			self.pending_peek_frac = None;
			self.peek_scroll.set_offset(point(self.peek_scroll.offset().x, px(0.)));
		}

	}

	pub(super) fn apply_pending_peek_sync(&mut self) {
		if let Some(Frac) = self.pending_peek_frac {
			let PeekMax = f32::from(self.peek_scroll.max_offset().y);
			if PeekMax > 0.0 {
				self.pending_peek_frac = None;
				self.peek_scroll.set_offset(point(self.peek_scroll.offset().x, px(-(Frac * PeekMax))));
			}
		}
	}

	pub(super) fn view(&self) -> Option<Entity<SidebarTree>> {
		self.view.clone()
	}
}

pub(super) fn sync_scroll_y(SrcY: f32, SrcMax: f32, DstMax: f32) -> f32 {

	if SrcMax <= 0.0 || DstMax <= 0.0 {
		return 0.0;
	}
	let Frac = (-SrcY / SrcMax).clamp(0.0, 1.0);
	-(Frac * DstMax)

}

fn list_folders(path: &Path) -> Result<Vec<DirItem>, ListFailure> {

	let mut Out = Vec::new();
	let mut Leaves = Vec::new();
	let Probe = !fw_win::drives::is_network_path(path);
	let R = fw_win::list_dir(path, 4096, &|| false, &mut |Batch| {
		for E in Batch.iter().filter(|E| E.is_dir()) {
			Leaves.push(Probe && !E.is_symlink() && !E.is_cloud_placeholder());
			Out.push(dir_item(E));
		}
	});
	let mut Probed = 0;
	for (item, May) in Out.iter_mut().zip(Leaves) {
		if May && Probed < 512usize {
			Probed += 1;
			item.leaf = fw_win::has_subfolder(&path.join(&item.name)) == Some(false);
		}
	}
	match R {
		Ok(_) => Ok(Out),
		Err(ListError::NotFound) => Err(ListFailure::NotFound),
		Err(E) => Err(ListFailure::Other(crate::i18n::td(&E.to_string()))),
	}

}

fn read_changes(Dir: &Path, Names: Vec<String>) -> Result<Vec<Change>, ListError> {
	Names
		.into_iter()
		.map(|N| {
			fw_win::stat_entry(Dir, &N).map(|E| match E {
				Some(E) if E.is_dir() => Change { name: E.name.to_string(), item: Some(dir_item(&E)) },
				_ => Change { name: N, item: None },
			})
		})
		.collect()
}

fn dir_item(E: &fw_core::Entry) -> DirItem {
	DirItem {
		name: E.name.to_string(),
		label: E.label.as_deref().map(str::to_string),
		hidden: E.is_hidden(),
		system: E.is_system(),
		own_icon: fw_win::thumbs::folder_has_own_icon(E.attrs),
		leaf: false,
	}
}

fn root_kind(K: DriveKind) -> RootKind {
	match K {
		DriveKind::Removable => RootKind::Removable,
		DriveKind::Network => RootKind::Network,
		DriveKind::Optical => RootKind::Optical,
		_ => RootKind::Fixed,
	}
}

fn root_icon_names(Kind: RootKind) -> &'static [&'static str] {
	match Kind {
		RootKind::Profile => &["user-home", "folder-home"],
		RootKind::Fixed => &["drive-harddisk", "drive-harddisk-system"],
		RootKind::Removable => &["drive-removable-media", "drive-harddisk-usb", "drive-harddisk"],
		RootKind::External => &["drive-harddisk-usb", "drive-harddisk"],
		RootKind::Network => &["network-server", "folder-remote"],
		RootKind::Optical => &["drive-optical", "drive-cdrom"],
	}
}

impl SidebarTree {
	fn new(Places: Entity<Places>, Images: Entity<crate::image_cache::ImageCache>, Scroll: ScrollHandle, Cx: &mut Context<Self>) -> Self {

		let (Tx, mut Rx) = mpsc::unbounded::<Msg>();
		let Task = Cx.spawn(async move |This, Cx| {
			while let Some(Msg) = Rx.next().await {
				if This.update(Cx, |T, Cx| T.on_msg(Msg, Cx)).is_err() {
					break;
				}
			}
		});
		let Sub = Cx.observe(&Places, |T, _, Cx| T.refresh_roots(Cx));
		let TagsSub = Cx.observe_global::<crate::tags::Tags>(|_, Cx| Cx.notify());
		let ThemeSub = Cx.observe_global::<crate::settings::Settings>(|_, Cx| Cx.notify());
		let mut This = Self {
			model: NavTree::new(),
			places: Places,
			images: Images,
			scroll: Scroll,
			focus: Cx.focus_handle(),
			tree_top: Rc::new(Cell::new(0.)),
			tree_w: Rc::new(Cell::new(0.)),
			row_h: 30.0f32,
			taller: Vec::new(),
			slide: Slide::REST,
			slid_marked: None,
			slid_cursor: None,
			slid_width: 0.,
			deepest: (0, 0),
			epoch: Instant::now(),
			goal: None,
			last_roots: Vec::new(),
			shown_elsewhere: false,
			lens: None,
			selected_in_view: true,
			in_dialog: false,
			home: dirs::home_dir(),
			followed: None,
			was_home: false,
			to_top: false,
			typed: Default::default(),
			watchers: HashMap::new(),
			pending_watch: HashSet::new(),
			wanted: HashSet::new(),
			tx: Tx,
			_rx_task: Task,
			_subs: vec![Sub, TagsSub, ThemeSub],
		};
		This.refresh_roots(Cx);
		This

	}

	fn now(&self) -> u64 {
		self.epoch.elapsed().as_millis() as u64
	}

	fn refresh_roots(&mut self, Cx: &mut Context<Self>) {

		let Places = self.places.read(Cx);
		if !Places.loaded {
			return;
		}
		let mut Specs = Vec::new();
		if let Some(Home) = self.home.clone() {
			Specs.push(RootSpec { label: fw_core::history::display_name(&Home), path: Home, kind: RootKind::Profile });
		}
		for D in &Places.drives {
			let Kind = if D.external { RootKind::External } else { root_kind(D.kind) };
			Specs.push(RootSpec { path: D.root.clone(), label: crate::places::drive_name(D), kind: Kind });
		}
		let Key: Vec<(PathBuf, String, RootKind)> = Specs.iter().map(|S| (S.path.clone(), S.label.clone(), S.kind)).collect();
		if Key == self.last_roots {
			Cx.notify();
			return;
		}
		self.last_roots = Key;
		let Reqs = self.model.set_roots(Specs, self.now());
		self.start_loads(Reqs, Cx);
		self.after_change(Cx);

	}

	pub fn sync(&mut self, Cur: Option<&Path>, Home: bool, ShownElsewhere: bool, Lens: Option<(u64, isize)>, Cx: &mut Context<Self>) {

		if self.shown_elsewhere != ShownElsewhere || self.lens != Lens {
			self.shown_elsewhere = ShownElsewhere;
			self.lens = Lens;
			Cx.notify();
		}
		if scroll_to_top_for_home(self.was_home, Home, Cx.global::<crate::settings::Settings>().sidebar_tree_follow) {
			self.to_top = true;
			Cx.notify();
		}
		self.was_home = Home;
		let S = Cx.global::<crate::settings::Settings>();
		let Filter = TreeFilter { show_hidden: S.show_hidden, show_system: S.show_system_files, dot_hidden: !S.show_dot_files };
		let Follow = S.sidebar_tree_follow && !ShownElsewhere;
		let mut Changed = self.model.set_filter(Filter);
		let Key = (Cur.map(Path::to_path_buf), Follow);
		if self.followed.as_ref() != Some(&Key) {
			self.followed = Some(Key);
			let Reqs = self.model.follow(Cur, self.now(), Follow);
			self.start_loads(Reqs, Cx);
			Changed = true;
		}
		if Changed {
			self.after_change(Cx);
		}

	}

	pub fn has_selected_row(&self) -> bool {
		self.selected_in_view && self.model.marked_row().is_some_and(|(_, Own)| Own)
	}

	fn after_change(&mut self, Cx: &mut Context<Self>) {

		self.sync_watchers(Cx);
		Cx.notify();

	}

	fn start_loads(&mut self, Reqs: Vec<LoadRequest>, Cx: &mut Context<Self>) {

		for Req in Reqs {
			let path = Req.path.clone();
			let Work = Cx.background_spawn(async move { list_folders(&path) });
			Cx.spawn(async move |This, Cx| {
				let Result = Work.await;
				let _ = This.update(Cx, |T, Cx| T.finish_load(Req, Result, Cx));
			})
			.detach();
		}
		if self.model.any_loading() {
			Cx.spawn(async move |This, Cx| {
				Cx.background_executor().timer(Duration::from_millis(SLOW_LOAD_MS + 30)).await;
				let _ = This.update(Cx, |_, Cx| Cx.notify());
			})
			.detach();
		}

	}

	fn finish_load(&mut self, Req: LoadRequest, Result: Result<Vec<DirItem>, ListFailure>, Cx: &mut Context<Self>) {

		let More = self.model.apply_listing(&Req, Result, self.now());
		self.start_loads(More, Cx);
		self.after_change(Cx);

	}

	fn on_msg(&mut self, Msg: Msg, Cx: &mut Context<Self>) {
		match Msg {
			Msg::Changes(Dir, changes) => {
				if self.model.apply_changes(&Dir, changes) {
					self.after_change(Cx);
				}
			}
			Msg::Rescan(Dir) => {
				let Reqs = self.model.rescan(&Dir);
				self.start_loads(Reqs, Cx);
			}
		}
	}

	pub(super) fn reread(&mut self, Dirs: &[PathBuf], Cx: &mut Context<Self>) {
		for Dir in Dirs {
			let Reqs = self.model.rescan(Dir);
			self.start_loads(Reqs, Cx);
		}
	}

	fn sync_watchers(&mut self, Cx: &mut Context<Self>) {

		let Want: HashMap<String, PathBuf> = self.model.watch_set().into_iter().map(|P| (norm(&P), P)).collect();
		self.watchers.retain(|K, _| Want.contains_key(K));
		self.pending_watch.retain(|K| Want.contains_key(K));
		self.wanted = Want.keys().cloned().collect();
		for (Key, path) in Want {
			if self.watchers.contains_key(&Key) || !self.pending_watch.insert(Key.clone()) {
				continue;
			}
			let Tx = self.tx.clone();
			let Setup = Cx.background_spawn(async move {
				let Dir = path.clone();
				fw_win::watch::watch_dir_changes(&path, Duration::from_millis(250), move |Ch| {
					let Msg = if Ch.rescan || Ch.names.is_empty() {
						Msg::Rescan(Dir.clone())
					} else {
						match read_changes(&Dir, Ch.names) {
							Ok(C) => Msg::Changes(Dir.clone(), C),
							Err(_) => Msg::Rescan(Dir.clone()),
						}
					};
					let _ = Tx.unbounded_send(Msg);
				})
				.map_err(|E| log::warn!("tree watch {path:?}: {E}"))
				.ok()
			});
			Cx.spawn(async move |This, Cx| {
				let W = Setup.await;
				let _ = This.update(Cx, |T, _| {
					T.pending_watch.remove(&Key);
					if let Some(W) = W
						&& T.wanted.contains(&Key)
					{
						T.watchers.insert(Key, W);
					}
				});
			})
			.detach();
		}

	}

	fn follow_setting(&self, Cx: &App) -> bool {
		Cx.global::<crate::settings::Settings>().sidebar_tree_follow
	}

	fn click_row(&mut self, Id: NodeId, Ev: &ClickEvent, Cx: &mut Context<Self>) {

		let Some(path) = self.model.path_of(Id).map(Path::to_path_buf) else { return };
		if Ev.modifiers().control {
			self.model.set_cursor(Id);
			Cx.emit(TreeEvent::OpenTab(path, false));
		} else if Cx.global::<crate::settings::Settings>().sidebar_in_new_tab && !self.in_dialog && !self.model.is_marked(&path) {
			self.model.set_cursor(Id);
			if Ev.click_count() < 2 {
				Cx.emit(TreeEvent::OpenTab(path, Ev.modifiers().shift));
			}
		} else {
			self.select(Id, path, Cx);
		}
		Cx.notify();

	}

	fn select(&mut self, Id: NodeId, path: PathBuf, Cx: &mut Context<Self>) {

		self.model.select_node(Id);
		let Follow = self.follow_setting(Cx);
		self.followed = Some((Some(path.clone()), Follow));
		Cx.emit(TreeEvent::Navigate(path));

	}

	fn toggle(&mut self, Id: NodeId, Cx: &mut Context<Self>) {

		let Reqs = self.model.toggle(Id, self.now());
		self.model.set_cursor(Id);
		self.start_loads(Reqs, Cx);
		self.after_change(Cx);

	}

	pub fn collapse_all(&mut self, Cx: &mut Context<Self>) {
		if self.model.collapse_all(self.now()) {
			self.after_change(Cx);
		}
	}

	pub fn release_drive(&mut self, Letter: char, Cx: &mut Context<Self>) {
		if self.model.collapse_drive(Letter, self.now()) {
			self.after_change(Cx);
		}
	}

	pub fn release_paths(&mut self, Paths: &[PathBuf], Cx: &mut Context<Self>) {
		if self.model.collapse_under(Paths, self.now()) {
			self.after_change(Cx);
		}
	}

	pub fn any_open(&self) -> bool {
		self.model.any_open()
	}

	fn retry(&mut self, Id: NodeId, Cx: &mut Context<Self>) {

		let Reqs = self.model.retry(Id, self.now());
		self.start_loads(Reqs, Cx);
		self.after_change(Cx);

	}

	fn on_key(&mut self, Ev: &KeyDownEvent, Cx: &mut Context<Self>) {

		let M = &Ev.keystroke.modifiers;
		let Key = Ev.keystroke.key.as_str();
		if M.control || M.alt || M.platform {
			return;
		}
		if Key == "menu" || (Key == "f10" && M.shift) {
			if let Some(row) = self.model.cursor_row()
				&& let Some(path) = self.model.rows().get(row).and_then(|R| self.model.path_of(R.id)).map(Path::to_path_buf)
			{
				Cx.stop_propagation();
				Cx.emit(TreeEvent::KeyMenu(path, self.row_anchor(row)));
			}
			return;
		}
		if Key == "f2" && !M.shift {
			Cx.stop_propagation();
			self.rename_cursor(Cx);
			return;
		}
		if Key == "delete" {
			Cx.stop_propagation();
			self.delete_cursor(M.shift, Cx);
			return;
		}
		let Typed = Ev.keystroke.key_char.as_deref();
		let PlusMinus = match (Key, Typed) {
			("+", _) | ("add", _) | (_, Some("+")) => Some(TreeKey::Open),
			("-", _) | ("subtract", _) | (_, Some("-")) => Some(TreeKey::Close),
			("*", _) | ("multiply", _) | (_, Some("*")) => Some(TreeKey::OpenAll),
			_ => None,
		};
		if let Some(K) = PlusMinus {
			Cx.stop_propagation();
			self.apply_key(K, Cx);
			return;
		}
		if let Some(Ch) = Typed
			&& !Ch.is_empty()
			&& Ch.chars().all(|C| !C.is_control() && !C.is_whitespace())
			&& !matches!(Key, "up" | "down" | "left" | "right" | "home" | "end" | "enter" | "escape" | "tab")
		{
			Cx.stop_propagation();
			let Now = self.now();
			let Items: Vec<(NodeId, String)> = self
				.model
				.rows()
				.iter()
				.filter(|R| R.kind == fw_core::navtree::RowKind::Node)
				.map(|R| (R.id, self.model.info(R, Now).label.to_string()))
				.collect();
			let Cursor = self.model.cursor_row().and_then(|I| self.model.rows().get(I)).map(|R| R.id);
			if let Some(Id) = self.typed.key(Ch, Now, &Items, Cursor.as_ref()) {
				self.model.set_cursor(Id);
				if let Some(row) = self.model.cursor_row() {
					self.goal = Some(Goal { row, centre: false, tries: 2 });
				}
				Cx.notify();
			}
			return;
		}
		if M.shift {
			return;
		}
		let K = match Key {
			"up" => TreeKey::Up,
			"down" => TreeKey::Down,
			"left" => TreeKey::Left,
			"right" => TreeKey::Right,
			"home" => TreeKey::Home,
			"end" => TreeKey::End,
			"enter" => TreeKey::Enter,
			"escape" | "tab" => {
				Cx.stop_propagation();
				Cx.emit(TreeEvent::Leave);
				return;
			}
			_ => return,
		};
		Cx.stop_propagation();
		self.apply_key(K, Cx);

	}

	fn rename_cursor(&mut self, Cx: &mut Context<Self>) {
		if let Some(row) = self.model.cursor_row()
			&& let Some(path) = self.model.rows().get(row).and_then(|R| self.model.path_of(R.id)).map(Path::to_path_buf)
		{
			Cx.emit(TreeEvent::Rename(path));
		}
	}

	fn delete_cursor(&mut self, Permanent: bool, Cx: &mut Context<Self>) {
		if let Some(row) = self.model.cursor_row()
			&& let Some(R) = self.model.rows().get(row)
			&& R.kind == RowKind::Node
			&& let Some(path) = self.model.path_of(R.id).and_then(delete_target)
		{
			Cx.emit(TreeEvent::Delete(path, Permanent));
		}
	}

	pub(super) fn keyboard_entered(&mut self, Cx: &mut Context<Self>) {

		let row = self
			.model
			.cursor_row()
			.or_else(|| self.model.marked_row().map(|(R, _)| R))
			.or_else(|| (!self.model.rows().is_empty()).then_some(0));
		let Some(row) = row else { return };
		if self.model.cursor_row().is_none()
			&& let Some(Id) = self.model.rows().get(row).map(|R| R.id)
		{
			self.model.set_cursor(Id);
		}
		self.goal = Some(Goal { row, centre: false, tries: 2 });
		Cx.notify();

	}

	fn apply_key(&mut self, K: TreeKey, Cx: &mut Context<Self>) {

		let R = self.model.key(K, self.now());
		self.start_loads(R.loads, Cx);
		if let Some(row) = R.cursor_row {
			self.goal = Some(Goal { row, centre: false, tries: 2 });
		}
		if let Some((Id, path)) = R.navigate {
			self.select(Id, path, Cx);
		}
		if R.changed {
			self.after_change(Cx);
		}

	}

	fn slide_by(&mut self, Dx: f32, Cx: &mut Context<Self>) -> bool {

		let Most = sideways_most(self.deepest.1, self.tree_w.get());
		let To = (self.slide.to + Dx).clamp(0.0, Most);
		if (To - self.slide.to).abs() > 0.01 {
			self.slide = Slide { from: To, to: To, since: None };
			Cx.notify();
		}
		Most > 0.0

	}

	fn sideways_state(&self) -> Option<(f32, f32, f32)> {

		let Width = self.tree_w.get();
		let Most = sideways_most(self.deepest.1, Width);
		(Most > 0.5).then(|| (self.slide.at(Instant::now()).0.clamp(0.0, Most), Most, Width))

	}

	fn slide_bar_to(&mut self, Left: f32, Track: f32, Cx: &mut Context<Self>) {

		let Width = self.tree_w.get();
		let Most = sideways_most(self.deepest.1, Width);
		let To = bar_slide(Left, Track, Most, Width);
		if (To - self.slide.to).abs() > 0.01 || self.slide.since.is_some() {
			self.slide = Slide { from: To, to: To, since: None };
			Cx.notify();
		}

	}

	fn sideways(&mut self, Mark: Option<(usize, bool)>, Focused: bool, Window: &mut Window) -> f32 {

		let Width = self.tree_w.get();
		if Width <= 1.0 {
			return 0.0;
		}
		let Rows = self.model.rows();
		let AtRow = |I: usize| Rows.get(I).map(|R| (R.id, R.depth));
		let Marked = Mark.and_then(|(I, _)| AtRow(I));
		let Cursor = if Focused { self.model.cursor_row().and_then(AtRow) } else { None };
		if Rows.len() != self.deepest.0 {
			self.deepest = (Rows.len(), Rows.iter().map(|R| R.depth).max().unwrap_or(0));
		}
		let mut MovedFor = None;
		if (Width - self.slid_width).abs() > 0.5 {
			self.slid_width = Width;
			MovedFor = Cursor.or(Marked);
		}
		if Marked != self.slid_marked {
			self.slid_marked = Marked;
			MovedFor = Marked.or(MovedFor);
		}
		if Cursor != self.slid_cursor {
			self.slid_cursor = Cursor;
			MovedFor = Cursor.or(MovedFor);
		}
		let (Now, Animated) = (Instant::now(), crate::settings::animations());
		let Most = sideways_most(self.deepest.1, Width);
		let To = match MovedFor {
			Some((_, Depth)) => sideways_goal(self.slide.to, indent_of(Depth), Width).min(Most),
			None => self.slide.to.min(Most),
		};
		self.slide.go(To, Now, Animated);
		let (X, Sliding) = self.slide.at(Now);
		if Sliding {
			Window.request_animation_frame();
		}
		X

	}

	fn drive_at<'a>(&self, path: &Path, Cx: &'a App) -> Option<&'a fw_win::drives::Drive> {
		self.places.read(Cx).drives.iter().find(|D| D.root == path)
	}

	fn taller_rows(&self, Rem: f32, Cx: &App) -> Vec<(usize, f32)> {

		let Space = DriveSpace::of(Cx.global::<crate::settings::Settings>());
		let Roots = self.model.rows().iter().enumerate().filter(|(_, R)| R.depth == 0);
		Roots
			.filter_map(|(Ix, R)| {
				let (Bar, Text) = Space.shown(self.drive_at(self.model.path_of(R.id)?, Cx)?);
				let More = if Bar { 7.0f32 } else { 0. } + if Text { 2. + (Rem * TEXT_ROOM).ceil() } else { 0. };
				(More > 0.).then_some((Ix, More))
			})
			.collect()

	}

	fn row_anchor(&self, row: usize) -> Point<Pixels> {

		let B = self.scroll.bounds();
		let Top = f32::from(B.origin.y) + f32::from(self.scroll.offset().y) + self.tree_top.get() + row_top(row, self.row_h, &self.taller);
		let Y = (Top + row_height(row, self.row_h, &self.taller)).clamp(f32::from(B.origin.y) + self.row_h, f32::from(B.origin.y + B.size.height).max(f32::from(B.origin.y) + self.row_h));
		point(B.origin.x + px(40.), px(Y))

	}

	fn apply_goal(&mut self, Cx: &mut Context<Self>) {

		let Some(Goal) = self.goal else { return };
		let ViewH = f32::from(self.scroll.bounds().size.height);
		if ViewH <= 1. {
			return;
		}
		let Cur = -f32::from(self.scroll.offset().y);
		let Top = self.tree_top.get() + row_top(Goal.row, self.row_h, &self.taller);
		let Want = scroll_goal(Cur, ViewH, Top, row_height(Goal.row, self.row_h, &self.taller), Goal.centre);
		if (Want - Cur).abs() > 0.5 {
			self.scroll.set_offset(point(self.scroll.offset().x, px(-Want)));
		}
		self.goal = (Goal.tries > 1).then_some(Goal { tries: Goal.tries - 1, ..Goal });
		if self.goal.is_some() {
			Cx.notify();
		}

	}

	fn row_icon(Root: Option<RootKind>, Expanded: bool) -> L {
		match Root {
			Some(RootKind::Profile) => L::House,
			Some(RootKind::Removable) => L::Usb,
			Some(RootKind::Network) => L::Network,
			Some(RootKind::Optical) => L::Disc3,
			Some(RootKind::Fixed | RootKind::External) => L::HardDrive,
			None if Expanded => L::FolderOpen,
			None => L::Folder,
		}
	}

	fn render_row(&self, Ix: usize, row: Row, Frame: &Frame, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Frame { mark: Mark, focused: Focused, now: Now, aside: Aside } = *Frame;
		let mut Info = self.model.info(&row, Now);
		let IsOpen = Info.selected;
		Info.selected &= !self.shown_elsewhere;
		let Id = row.id;
		let Lead = 8. + indent_of(row.depth) - Aside;
		let Pad = Lead.max(0.);
		let Cut = Lead.min(0.);
		let Deep = row.depth > 6u16;
		if row.kind == RowKind::Error {
			let Text = if Info.not_found { t!("Klasör bulunamadı").to_string() } else { format!("{}: {}", t!("Açılamadı"), Info.error.unwrap_or_default()) };
			return h_flex()
				.id(("tree-err", Id as usize))
				.h(px(self.row_h))
				.w_full()
				.pl(px((Lead + 16. + 4.).max(0.)))
				.pr_2()
				.gap_1()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.text_xs()
				.text_color(P.text_tertiary)
				.hover(|S| S.bg(P.hover))
				.child(Icon::new(L::TriangleAlert).size(icon::XS))
				.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Text))
				.on_click(Cx.listener(move |This, _: &ClickEvent, _, Cx| This.retry(Id, Cx)))
				.into_any_element();
		}
		let Selected = Info.selected;
		let Lens = self.lens.filter(|_| Selected);
		let Covers = !Selected && Mark == Some((Ix, false));
		let Cursor = Info.cursor && Focused;
		let (Expanded, CanExpand, Root, Hidden, Slow) = (Info.expanded, Info.can_expand, Info.root, Info.hidden, Info.slow);
		let Freedesktop = matches!(crate::settings::icon_theme(), crate::settings::IconThemePref::Freedesktop);
		let ReqPx = crate::image_cache::ICON_PX;
		let (Dir, Name) = (Info.path.parent().unwrap_or_else(|| std::path::Path::new("")), Info.path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default());
		let E = fw_core::Entry::new(&Name, fw_core::EntryKind::Dir, 0, 0, 0, 0x10 | 0x1);
		let FolderPicture = if Freedesktop {
			let mut Names: Vec<&'static str> = match Root {
				Some(Kind) => root_icon_names(Kind).to_vec(),
				None => crate::icon_theme::special_folder_names(Info.path).to_vec(),
			};
			if Root.is_none() {
				Names.extend_from_slice(crate::icon_theme::FOLDER_NAMES);
			}
			match self.images.update(Cx, |C, Cx| C.themed_or_native_picture(Dir, &E, &Names, ReqPx, false, Cx)) {
				crate::image_cache::PackPicture::Ready(Im) => Some(Im),
				_ => None,
			}
		} else if (Info.own_icon || crate::image_cache::folder_icon_given(Info.path)) && Root.is_none() {
			self.images.update(Cx, |C, Cx| if C.folder_names_icon(Info.path, Cx) { C.icon(Dir, &E, Cx) } else { None })
		} else {
			None
		};
		let TagDot = Info.path.parent().and_then(|_| crate::tags::first_color(Info.path, Cx));
		let WindowsIcons = {
			let S = Cx.global::<crate::settings::Settings>();
			S.windows_file_explorer_theme || S.sidebar_windows_icons
		};
		let IconPx = crate::workspace::sidebar_icon_px(Cx.global::<crate::settings::Settings>());
		let RootDriveIcon = (WindowsIcons
			&& matches!(Root, Some(RootKind::Fixed | RootKind::Removable | RootKind::Network | RootKind::Optical)))
		.then(|| {
			self.images.update(Cx, |Images, Cx| {
				Images.shell_icon_ui(&Info.path.to_string_lossy(), IconPx as u32, Cx)
			})
		})
		.flatten();
		let WindowsHome = WindowsIcons && Root == Some(RootKind::Profile);
		let IconColor = match Root {
			Some(RootKind::Profile) => P.accent,
			Some(_) => P.text_secondary,
			None => theme::kind_color(crate::icons::Category::Folder, P.dark),
		};
		let IconColor = if Hidden { IconColor.opacity(0.55) } else { IconColor };
		let Chevron: AnyElement = if Slow {
			div()
				.child(Icon::new(L::LoaderCircle).size(icon::XS).text_color(P.text_tertiary))
				.with_animation(("tree-wait", Id as usize), Animation::new(Duration::from_millis(2700u64)), |El, T| {
					let T = (T * 3.).fract();
					El.opacity(0.35 + 0.65 * (1. - (2. * T - 1.).abs()))
				})
				.into_any_element()
		} else if CanExpand {
			Icon::new(if Expanded { L::ChevronDown } else { L::ChevronRight }).size(icon::XS).text_color(P.text_tertiary).into_any_element()
		} else {
			div().into_any_element()
		};
		let DropDir = Info.path.to_path_buf();
		let (DropBg, DropBorder) = (P.selection, P.accent);
		let FullName = Deep.then(|| SharedString::from(crate::rtl::display_text(&Info.label)));
		let EjectLetter = (Cx.global::<crate::settings::Settings>().sidebar_eject_button && matches!(Root, Some(RootKind::Removable | RootKind::Optical | RootKind::External)))
			.then(|| Info.path.to_str().and_then(|S| S.chars().next()).filter(|C| C.is_ascii_alphabetic()))
			.flatten();
		let EjectHover = P.pressed;
		let RowH = row_height(Ix, self.row_h, &self.taller);
		let Space = Root.and_then(|_| self.drive_at(Info.path, Cx)).and_then(|D| DriveSpace::of(Cx.global::<crate::settings::Settings>()).lines(D, P));
		h_flex()
			.id(("tree-row", Id as usize))
			.role(Role::TreeItem)
			.aria_label(Info.label.to_string())
			.aria_level(usize::from(row.depth) + 1)
			.aria_selected(Selected)
			.when(CanExpand, |D| D.aria_expanded(Expanded))
			.h(px(RowH))
			.w_full()
			.pl(px(Pad))
			.pr_2()
			.gap_1()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.text_sm()
			.relative()
			.when(Cut < 0., |D| D.overflow_hidden())
			.when(Selected && Lens.is_none(), |D| D.bg(P.selection).child(theme::selection_pill(P)))
			.when_some(Lens, |D, (Key, Hwnd)| {
				let Moving = crate::glass::lens_phase(Hwnd, crate::glass::SLOT_SIDEBAR) != crate::glass::LensPhase::Rest;
				D.when(Moving, |D| D.child(crate::glass::lens_stand_in(P.dark, RowH))).child(crate::glass::lens_probe(crate::glass::SLOT_SIDEBAR, Key))
			})
			.when(Covers, |D| D.bg(P.hover))
			.when(Cursor && !Selected, |D| D.bg(P.pressed))
			.when(!Selected && !Covers && !Cursor, |D| D.hover(|S| S.bg(P.hover)))
			.when_some(FullName, |D, Name| D.tooltip(move |_, Cx| fw_ui::tooltip::text(&Name, Cx)))
			.child(
				div()
					.id(("tree-chev", Id as usize))
					.w(px(16.))
					.h(px(RowH))
					.flex_shrink_0()
					.when(Cut < 0., |D| D.ml(px(Cut)))
					.flex()
					.items_center()
					.justify_center()
					.rounded(theme::RADIUS_SM)
					.when(CanExpand, |D| D.hover(|S| S.bg(P.pressed)))
					.child(Chevron)
					.on_click(Cx.listener(move |This, _: &ClickEvent, Window, Cx| {
						Cx.stop_propagation();
						Window.focus(&This.focus, Cx);
						This.toggle(Id, Cx);
					})),
			)
			.child(
				div()
					.relative()
					.size(px(IconPx))
					.flex_shrink_0()
					.child(match FolderPicture.or(RootDriveIcon) {
						Some(Picture) if Picture.frame_count() > 1 => img(Picture).size(px(IconPx)).id("anim-icon").into_any_element(),
						Some(Picture) => img(Picture).size(px(IconPx)).into_any_element(),
						None if WindowsHome => crate::icons::windows_home_icon(px(IconPx)),
						None => Icon::new(Self::row_icon(Root, Expanded))
							.size(px(IconPx))
							.text_color(IconColor)
							.into_any_element(),
					})
					.when_some(TagDot, |D, C| D.child(crate::tags::corner_dot(C, P.card_bg))),
			)
			.child(
				div()
					.flex_1()
					.min_w_0()
					.overflow_hidden()
					.text_ellipsis()
					.whitespace_nowrap()
					.when(Hidden, |D| D.opacity(0.7))
					.child(crate::rtl::display_text(&Info.label))
					.children(Space),
			)
			.when_some(EjectLetter, |D, Letter| {
				D.child(
					div()
						.id(("tree-eject", Id as usize))
						.flex_shrink_0()
						.size(px(22.))
						.flex()
						.items_center()
						.justify_center()
						.rounded(theme::RADIUS_SM)
						.hover(move |S| S.bg(EjectHover))
						.tooltip(|_, Cx| fw_ui::tooltip::label(crate::i18n::t("Güvenle çıkar"), Cx))
						.on_click(Cx.listener(move |_, _: &ClickEvent, _, Cx| {
							Cx.stop_propagation();
							Cx.emit(TreeEvent::Eject(Letter));
						}))
						.child(Icon::new(L::Eject).size(icon::SM).text_color(P.text_tertiary)),
				)
			})
			.on_click(Cx.listener(move |This, Ev: &ClickEvent, Window, Cx| {
				Window.focus(&This.focus, Cx);
				if Ev.click_count() == 2 && CanExpand {
					This.toggle(Id, Cx);
					return;
				}
				This.click_row(Id, Ev, Cx);
			}))
			.on_mouse_down(
				MouseButton::Right,
				Cx.listener(move |This, _: &MouseDownEvent, Window, Cx| {
					Cx.stop_propagation();
					Window.focus(&This.focus, Cx);
					This.model.set_cursor(Id);
					if let Some(path) = This.model.path_of(Id).map(Path::to_path_buf) {
						Cx.emit(TreeEvent::Menu(path));
					}
					Cx.notify();
				}),
			)
			.on_mouse_down(
				MouseButton::Middle,
				Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
					if let Some(path) = This.model.path_of(Id).map(Path::to_path_buf) {
						Cx.emit(TreeEvent::OpenTab(path, Ev.modifiers.shift));
					}
				}),
			)
			.drag_over::<ExternalPaths>({
				let CueDir = DropDir.clone();
				let slot = crate::spring_load::Slot::Tree(Cx.entity().entity_id(), Id as usize);
				move |S, _, _, Cx| S.bg(crate::spring_load::cue(slot, &CueDir, DropBg, DropBorder, Cx)).border_1().border_color(DropBorder)
			})
			.on_drag_move::<ExternalPaths>(crate::folder_view::drop_effect_over(DropDir.clone()))
			.on_drag_move::<ExternalPaths>({
				let (Tree, Dir) = (Cx.entity().downgrade(), DropDir.clone());
				let slot = crate::spring_load::Slot::Tree(Cx.entity().entity_id(), Id as usize);
				move |Ev, Window, Cx| {
					let Open = {
						let (Tree, Dir) = (Tree.clone(), Dir.clone());
						move |_: &mut Window, Cx: &mut App| {
							let _ = Tree.update(Cx, |_, Cx| Cx.emit(TreeEvent::Navigate(Dir.clone())));
						}
					};
					let Inside = Ev.bounds.contains(&Ev.event.position) && !IsOpen;
					crate::spring_load::hover(slot, &Dir, Ev, Inside, Window, Cx, &Open);
				}
			})
			.on_drop(move |Paths: &ExternalPaths, _, Cx| drop_files(Paths, DropDir.clone(), Cx))
			.into_any_element()

	}
}

impl Render for SidebarTree {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		self.row_h = if Cx.global::<crate::settings::Settings>().sidebar_extra_compact { 22. } else { 30.0f32 };
		self.taller = self.taller_rows(f32::from(Window.rem_size()), Cx);
		let Now = self.now();
		if let Some(row) = self.model.take_scroll_target() {
			let Sidebar = self.scroll.bounds();
			if !Sidebar.contains(&Window.mouse_position()) {
				self.goal = Some(Goal { row, centre: true, tries: 2 });
			}
		}
		if std::mem::take(&mut self.to_top) && !self.scroll.bounds().contains(&Window.mouse_position()) {
			self.scroll.set_offset(point(self.scroll.offset().x, px(0.)));
			self.goal = None;
		}
		self.apply_goal(Cx);
		let N = self.model.rows().len();
		let ViewH = f32::from(self.scroll.bounds().size.height);
		let IntoTree = -f32::from(self.scroll.offset().y) - self.tree_top.get();
		let More: f32 = self.taller.iter().map(|(_, H)| H).sum();
		let (First, Last) = visible_range(N, IntoTree - More, if ViewH > 1. { ViewH + More } else { ViewH }, self.row_h, 6usize, 40usize);
		let InView = self.model.marked_row().is_none_or(|(row, _)| (First..Last).contains(&row));
		if InView != self.selected_in_view {
			self.selected_in_view = InView;
			Cx.notify();
		}
		let (Mark, Focused) = (self.model.marked_row().filter(|_| !self.shown_elsewhere), self.focus.is_focused(Window));
		let Aside = self.sideways(Mark, Focused, Window);
		let Frame = Frame { mark: Mark, focused: Focused, now: Now, aside: Aside };
		let Rows: Vec<AnyElement> = (First..Last)
			.map(|Ix| {
				let row = self.model.rows()[Ix];
				self.render_row(Ix, row, &Frame, &P, Cx)
			})
			.collect();
		let Me = Cx.entity();
		let Scroll = self.scroll.clone();
		let Top = self.tree_top.clone();
		let Wide = self.tree_w.clone();
		let Probe = canvas(
			move |B, Window, Cx| {
				let Y = f32::from(B.origin.y - Scroll.bounds().origin.y - Scroll.offset().y);
				let W = f32::from(B.size.width);
				if (Top.get() - Y).abs() > 0.5 || (Wide.get() - W).abs() > 0.5 {
					Top.set(Y);
					Wide.set(W);
					Me.update(Cx, |_, Cx| Cx.notify());
					Window.request_animation_frame();
				}
			},
			|_, _, _, _| {},
		)
		.absolute()
		.top_0()
		.left_0()
		.w_full()
		.h(px(1.));
		div()
			.id("folder-tree")
			.role(Role::Tree)
			.aria_label(t!("Klasörler"))
			.relative()
			.w_full()
			.h(px(row_top(N, self.row_h, &self.taller)))
			.track_focus(&self.focus)
			.key_context(crate::actions::TREE_CTX)
			.on_action(Cx.listener(|_, _: &crate::actions::LeaveTree, _, Cx| {
				Cx.stop_propagation();
				Cx.emit(TreeEvent::Leave);
			}))
			.on_action(Cx.listener(|This, _: &crate::actions::RenameItem, _, Cx| {
				Cx.stop_propagation();
				This.rename_cursor(Cx);
			}))
			.on_action(Cx.listener(|This, _: &crate::actions::DeleteItems, _, Cx| {
				Cx.stop_propagation();
				This.delete_cursor(false, Cx);
			}))
			.on_action(Cx.listener(|This, _: &crate::actions::DeletePermanently, _, Cx| {
				Cx.stop_propagation();
				This.delete_cursor(true, Cx);
			}))
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| This.on_key(Ev, Cx)))
			.on_scroll(Cx.listener(|This, Ev: &ScrollEvent, _, Cx| {
				let Dx = match Ev.delta {
					ScrollDelta::Pixels(D) => f32::from(D.x),
					ScrollDelta::Lines(L) => L.x * INDENT,
				};
				if Dx.abs() > 0.01 && This.slide_by(-Dx, Cx) {
					Cx.stop_propagation();
				}
			}))
			.child(Probe)
			.child(v_flex().absolute().top(px(row_top(First, self.row_h, &self.taller))).left_0().w_full().children(Rows))

	}
}

impl Workspace {
	pub(super) fn ensure_side_tree(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let On = Cx.global::<crate::settings::Settings>().sidebar_tree;
		if !On {
			if self.side_tree.view.is_some() {
				self.side_tree.view = None;
				self.side_tree.sub = None;
			}
			return;
		}
		let InDialog = self.picker.is_some();
		if let Some(View) = self.side_tree.view.clone() {
			if View.read(Cx).in_dialog != InDialog {
				View.update(Cx, |T, _| T.in_dialog = InDialog);
			}
			return;
		}
		let (Places, Scroll) = (self.places.clone(), self.side_tree.scroll.clone());
		let Images = self.images.clone();
		let View = Cx.new(|Cx| SidebarTree::new(Places, Images, Scroll, Cx));
		let Sub = Cx.subscribe_in(&View, Window, |This, _, Ev: &TreeEvent, Window, Cx| This.on_tree_event(Ev, Window, Cx));
		self.side_tree.view = Some(View);
		self.side_tree.sub = Some(Sub);

	}

	pub(super) fn shows_tree(&self, Rail: bool) -> bool {
		!Rail && self.side_tree.view.is_some() && !self.side_tree.in_peek
	}

	pub(super) fn tree_folded(&self, Cx: &App) -> bool {
		Cx.global::<crate::settings::Settings>().sidebar_section_folded("folders")
	}

	pub(super) fn tree_focus(&self, Cx: &App) -> Option<FocusHandle> {
		(self.sidebar_open && self.shows_tree(self.sidebar_rail) && !self.tree_folded(Cx)).then(|| self.side_tree.view.as_ref().map(|V| V.read(Cx).focus.clone())).flatten()
	}

	pub(super) fn tree_keyboard_entered(&mut self, Cx: &mut Context<Self>) {
		if let Some(T) = self.side_tree.view.clone() {
			T.update(Cx, |T, Cx| T.keyboard_entered(Cx));
		}
	}

	pub(super) fn set_tree_peek(&mut self, Peek: bool) {
		self.side_tree.in_peek = Peek;
	}

	pub(super) fn in_rail_peek(&self) -> bool {
		self.side_tree.in_peek
	}

	fn on_tree_event(&mut self, Ev: &TreeEvent, Window: &mut Window, Cx: &mut Context<Self>) {
		match Ev {
			TreeEvent::Navigate(path) => {
				self.active_tab().clone().update(Cx, |V, Cx| V.open_place(Location::Path(path.clone()), Cx));
				self.search.update(Cx, |S, Cx| S.set_value("", Window, Cx));
			}
			TreeEvent::OpenTab(path, Shift) => self.open_tab_as_set(Location::Path(path.clone()), *Shift, Window, Cx),
			TreeEvent::Menu(path) => self.sidebar_menu(path.clone(), Window, Cx),
			TreeEvent::KeyMenu(path, At) => self.sidebar_menu_at(path.clone(), false, *At, Window, Cx),
			TreeEvent::Leave => {
				if Cx.global::<crate::settings::Settings>().tab_focus_cycle {
					self.set_active_pane(false, Cx);
				}
				self.focus_active(Window, Cx);
				self.active_tab().clone().update(Cx, |V, Cx| V.keyboard_entered(Cx));
			}
			TreeEvent::Rename(path) => self.rename_place(path.clone(), Window, Cx),
			TreeEvent::Delete(path, Permanent) => {
				self.active_tab().clone().update(Cx, |V, Cx| V.delete_paths(vec![path.clone()], *Permanent, Window, Cx));
			}
			TreeEvent::Eject(Letter) => self.eject_drive(*Letter, Window, Cx),
		}
	}

	pub(super) fn append_tree(&mut self, Col: Stateful<Div>, Cur: &Location, ShownElsewhere: bool, Rail: bool, P: &Palette, Cx: &mut Context<Self>) -> Stateful<Div> {

		if Rail {
			return Col;
		}
		let Some(View) = self.side_tree.view.clone().filter(|_| !self.side_tree.in_peek) else { return Col };
		let Col = Col.on_mouse_down(
			MouseButton::Right,
			Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.sidebar_own_menu(Window, Cx)),
		);
		let Folded = self.tree_folded(Cx);
		let Heading = self.sidebar_fold(
			div().px_2().pt_3().pb_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(P.text_tertiary).child(t!("Klasörler")),
			t!("Klasörler"),
			"folders",
			Folded,
			Rail,
			P,
			Cx,
		);
		if Folded {
			return Col.child(Heading);
		}
		let path = match Cur {
			Location::Path(P) if !fw_core::hyperdrive::is_cloud(P) => Some(P.clone()),
			_ => None,
		};
		let Lens = (self.sidebar_lens && !ShownElsewhere && !self.sidebar_lens_claimed.get() && View.read(Cx).has_selected_row()).then(|| {
			self.sidebar_lens_claimed.set(true);
			(crate::glass::key_of(Cur), self.glass_hwnd)
		});
		View.update(Cx, |T, Cx| T.sync(path.as_deref(), matches!(Cur, Location::Home), ShownElsewhere, Lens, Cx));
		let Bar = View.read(Cx).sideways_state().is_some();
		Col.track_scroll(&self.side_tree.scroll).child(
			v_flex()
				.when(Bar, |D| D.pb(px(BAR_H)))
				.child(Heading)
				.child(View),
		)

	}

	pub(super) fn tree_sideways_bar(&self, Right: f32, Thumb: Hsla, ThumbHover: Hsla, Cx: &mut Context<Self>) -> Option<AnyElement> {

		if self.tree_folded(Cx) {
			return None;
		}
		let View = self.side_tree.view.clone().filter(|_| !self.side_tree.in_peek)?;
		let (X, Most, Width) = View.read(Cx).sideways_state()?;
		let (Start, Share) = bar_thumb(X, Most, Width);
		let (Track, Grab) = (self.side_tree.bar_track.clone(), self.side_tree.bar_grab.clone());
		let Probe = canvas(
			{
				let Track = Track.clone();
				move |B, _, _| Track.set((f32::from(B.origin.x), f32::from(B.size.width)))
			},
			|_, _, _, _| {},
		)
		.absolute()
		.size_full();
		let ThumbEl = div()
			.id("tree-sideways-thumb")
			.group("tree-sideways-thumb")
			.absolute()
			.top_0()
			.h_full()
			.left(relative(Start))
			.w(relative(Share))
			.flex()
			.items_center()
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_drag(TreeBarDrag, move |_, At: Point<Pixels>, _, Cx| {
				Grab.set(f32::from(At.x));
				Cx.new(|_| ResizeGhost)
			})
			.child(div().w_full().h(px(4.)).rounded_full().bg(Thumb).group_hover("tree-sideways-thumb", move |S| S.h(px(6.)).bg(ThumbHover)));
		Some(
			div()
				.id("tree-sideways-bar")
				.absolute()
				.left(px(6.))
				.right(px(Right + 6.))
				.bottom_0()
				.h(px(BAR_H))
				.occlude()
				.child(Probe)
				.on_mouse_down(
					MouseButton::Left,
					Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
						Cx.stop_propagation();
						let (Left, Wide) = Track.get();
						if Wide > 1.0
							&& let Some(View) = This.side_tree.view.clone()
						{
							let At = f32::from(Ev.position.x) - Left - Wide * Share / 2.0;
							View.update(Cx, |T, Cx| T.slide_bar_to(At, Wide, Cx));
						}
					}),
				)
				.on_drag_move(Cx.listener(|This, Ev: &DragMoveEvent<TreeBarDrag>, _, Cx| {
					let (Left, Wide) = (f32::from(Ev.bounds.origin.x), f32::from(Ev.bounds.size.width));
					let At = f32::from(Ev.event.position.x) - Left - This.side_tree.bar_grab.get();
					if let Some(View) = This.side_tree.view.clone() {
						View.update(Cx, |T, Cx| T.slide_bar_to(At, Wide, Cx));
					}
				}))
				.child(ThumbEl)
				.into_any_element(),
		)

	}

	fn sidebar_own_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon};
		let S = Cx.global::<crate::settings::Settings>();
		let (On, Follow) = (S.sidebar_tree, S.sidebar_tree_follow);
		let mut Items = vec![Item::action(t!("Klasör ağacı"), MenuIcon::Lucide(L::FolderTree), move |_, Cx| {
			crate::settings::update(Cx, |S| S.sidebar_tree = !On)
		})
		.checked(On)];
		if On {
			Items.push(Item::action(t!("Açık klasörü izle"), MenuIcon::Lucide(L::Crosshair), move |_, Cx| {
				crate::settings::update(Cx, |S| S.sidebar_tree_follow = !Follow)
			})
			.checked(Follow));
		}
		crate::fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}
}

fn scroll_to_top_for_home(WasHome: bool, Home: bool, Follow: bool) -> bool {
	Follow && Home && !WasHome
}

#[cfg(test)]
mod tests {
	use super::{DriveKind, Duration, ListFailure, Msg, NavTree, PathBuf, RootKind, RootSpec, list_folders, read_changes, root_kind};
	use std::time::Instant;

	fn scratch(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-tree-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn tree_delete_takes_a_folder_and_never_a_drive_root() {

		use super::delete_target;
		use std::path::Path;
		assert_eq!(delete_target(Path::new(r"D:\joker")), Some(PathBuf::from(r"D:\joker")));
		assert_eq!(delete_target(Path::new(r"D:\")), None);
		assert_eq!(delete_target(Path::new(r"\\server\share\folder")), Some(PathBuf::from(r"\\server\share\folder")));

	}

	#[test]
	fn the_sidebar_goes_back_to_its_top_when_home_opens() {

		use super::scroll_to_top_for_home;
		assert!(scroll_to_top_for_home(false, true, true), "a folder was open, now Home");
		assert!(!scroll_to_top_for_home(true, true, true), "Home stays open: the user's scrolling is left alone");
		assert!(!scroll_to_top_for_home(false, false, true), "another folder or place: the follow step decides");
		assert!(!scroll_to_top_for_home(false, true, false), "with the follow setting off the sidebar is never moved");

	}

	#[test]
	fn a_taller_drive_moves_the_rows_under_it_down() {

		let Taller = [(1, 7.), (4, 28.)];
		let mut Top = 0.;
		for row in 0..8 {
			assert_eq!(super::row_top(row, 30., &Taller), Top, "row {row}");
			Top += super::row_height(row, 30., &Taller);
		}
		assert_eq!(Top, 8. * 30. + 35.);
		assert_eq!(super::row_top(8, 30., &[]), 240.);

	}

	#[test]
	fn every_level_is_indented_more_than_its_parent() {

		use super::indent_of;
		assert_eq!((indent_of(0), indent_of(1), indent_of(6), indent_of(7), indent_of(40)), (0., 16., 96., 112., 640.));
		for Depth in 0..60 {
			assert_eq!(indent_of(Depth + 1) - indent_of(Depth), super::INDENT, "level {Depth} and its children");
		}

	}

	#[test]
	fn the_sideways_bar_shows_where_the_tree_stands_and_takes_it_there() {

		use super::{BAR_THUMB_LEAST, bar_slide, bar_thumb};
		let (W, Most, Track) = (240.0, 80.0, 200.0);
		assert_eq!(bar_thumb(0., Most, W), (0.0, 0.75), "at rest: at the left, three quarters of the track");
		assert_eq!(bar_thumb(Most, Most, W), (0.25, 0.75), "moved all the way: at the right end");
		assert_eq!(bar_thumb(Most * 2., Most, W), (0.25, 0.75), "never past the end");
		assert_eq!(bar_thumb(0., 0., W), (0.0, 1.0), "nothing to move: the whole track");
		assert_eq!(bar_thumb(0., 100_000., W).1, BAR_THUMB_LEAST, "a very deep tree: the thumb can still be grabbed");
		assert_eq!(bar_slide(0., Track, Most, W), 0.);
		assert_eq!(bar_slide(25., Track, Most, W), 40.);
		assert_eq!(bar_slide(50., Track, Most, W), Most);
		assert_eq!((bar_slide(-30., Track, Most, W), bar_slide(900., Track, Most, W)), (0., Most), "dragged past an end: held there");
		assert_eq!(bar_slide(10., 0., Most, W), 0., "a track not measured yet");
		for Left in [0.0_f32, 10., 33., 50.] {
			let X = bar_slide(Left, Track, Most, W);
			assert!((bar_thumb(X, Most, W).0 * Track - Left).abs() < 0.01, "thumb at {Left}");
		}

	}

	#[test]
	fn a_deep_row_moves_the_tree_sideways_by_the_least_that_shows_it() {

		use super::{NAME_ROOM, ROW_LEAD, ROW_TAIL, indent_of, sideways_goal, sideways_most};
		let W = 240.0;
		let Need = |Depth: u16| indent_of(Depth) + ROW_LEAD + NAME_ROOM + ROW_TAIL - W;
		assert_eq!(sideways_goal(0., indent_of(3), W), 0., "a shallow row: nothing moves");
		assert_eq!((Need(8), sideways_goal(0., indent_of(8), W)), (40., 40.), "by exactly what its name is short of");
		assert_eq!(sideways_goal(60., indent_of(8), W), 60., "moved enough already: it stays");
		assert_eq!(sideways_goal(100., indent_of(2), W), 32., "moved past a shallow row's start: back to it, no further");
		assert_eq!(sideways_goal(100., indent_of(0), W), 0.);
		assert_eq!(sideways_goal(0., indent_of(1), 60.), 16., "a sidebar too narrow for the name's room: the row's start wins");
		assert_eq!(sideways_goal(12., indent_of(9), 0.), 12., "not measured yet: left as it is");
		assert_eq!((sideways_most(8, W), sideways_most(2, W), sideways_most(30, 0.)), (40., 0., 0.));
		for Depth in 0..40u16 {
			let X = sideways_goal(0., indent_of(Depth), W);
			assert!(X <= indent_of(Depth), "level {Depth}: the chevron is in view");
			assert!(indent_of(Depth) + ROW_LEAD + NAME_ROOM + ROW_TAIL - X <= W + 0.01, "level {Depth}: the name has its room");
		}

	}

	#[test]
	fn the_slide_ends_where_it_was_sent() {

		use super::{SLIDE_MS, Slide};
		let T0 = std::time::Instant::now();
		let After = |Ms: f32| T0 + std::time::Duration::from_secs_f32(Ms / 1000.0);
		let mut S = Slide::REST;
		S.go(80., T0, true);
		assert_eq!(S.at(T0), (0., true));
		let (Mid, Moving) = S.at(After(SLIDE_MS / 2.0));
		assert!(Moving && Mid > 0. && Mid < 80., "{Mid}");
		assert_eq!(S.at(After(SLIDE_MS)), (80., false));
		S.go(0., After(SLIDE_MS / 2.0), true);
		assert_eq!(S.at(After(SLIDE_MS / 2.0)).0, Mid);
		assert_eq!(S.at(After(SLIDE_MS * 2.0)), (0., false));
		let mut S = Slide::REST;
		S.go(50., T0, false);
		assert_eq!(S.at(T0), (50., false));
		S.go(50.3, T0, true);
		assert_eq!(S, Slide { from: 0., to: 50., since: None });

	}

	#[test]
	fn a_listing_has_the_folders_only_with_their_flags() {

		let D = scratch("list");
		for N in ["b", "a10", "a2", "gizli"] {
			std::fs::create_dir(D.join(N)).unwrap();
		}
		std::fs::write(D.join("dosya.txt"), b"x").unwrap();
		let IsOk = std::process::Command::new("attrib").arg("+h").arg(D.join("gizli")).status().map(|S| S.success()).unwrap_or(false);
		let mut Got = list_folders(&D).unwrap();
		Got.sort_by(|A, B| A.name.cmp(&B.name));
		let Names: Vec<&str> = Got.iter().map(|I| I.name.as_str()).collect();
		assert_eq!(Names, ["a10", "a2", "b", "gizli"], "a file is not a tree node");
		if IsOk {
			assert!(Got.iter().find(|I| I.name == "gizli").unwrap().hidden);
		}
		assert!(!Got.iter().find(|I| I.name == "b").unwrap().hidden);
		assert_eq!(list_folders(&D.join("yok")), Err(ListFailure::NotFound));
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn the_watcher_names_become_folders_or_nothing() {

		let D = scratch("changes");
		std::fs::create_dir(D.join("Yeni")).unwrap();
		std::fs::write(D.join("dosya.txt"), b"x").unwrap();
		let Got = read_changes(&D, vec!["yeni".into(), "dosya.txt".into(), "yok".into()]).unwrap();
		assert_eq!(Got[0].item.as_ref().map(|i| i.name.as_str()), Some("Yeni"), "the name as the disk spells it");
		assert!(Got[1].item.is_none() && Got[2].item.is_none());
		assert!(read_changes(&D, vec!["a*b".into()]).is_err());
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn an_open_node_follows_the_disk() {

		let D = scratch("follow");
		std::fs::create_dir(D.join("birinci")).unwrap();
		let mut Tree = NavTree::new();
		Tree.set_roots(vec![RootSpec { path: D.clone(), label: "kök".into(), kind: RootKind::Fixed }], 0);
		let Root = Tree.rows()[0].id;
		let Req = Tree.toggle(Root, 0).remove(0);
		Tree.apply_listing(&Req, list_folders(&Req.path), 1);
		let Names = |T: &NavTree| T.rows().iter().skip(1).map(|R| T.info(R, 0).label.to_string()).collect::<Vec<_>>();
		assert_eq!(Names(&Tree), ["birinci"]);
		assert_eq!(Tree.watch_set(), std::slice::from_ref(&D));
		let (Tx, Rx) = std::sync::mpsc::channel::<Msg>();
		let Dir = D.clone();
		let W = fw_win::watch::watch_dir_changes(&D, Duration::from_millis(100), move |Ch| {
			let Msg = if Ch.rescan || Ch.names.is_empty() {
				Msg::Rescan(Dir.clone())
			} else {
				match read_changes(&Dir, Ch.names) {
					Ok(C) => Msg::Changes(Dir.clone(), C),
					Err(_) => Msg::Rescan(Dir.clone()),
				}
			};
			let _ = Tx.send(Msg);
		})
		.unwrap();
		std::thread::sleep(Duration::from_millis(100));
		let Settle = |Tree: &mut NavTree, Want: &[&str]| {
			let Start = Instant::now();
			while Start.elapsed() < Duration::from_secs(5) {
				if let Ok(M) = Rx.recv_timeout(Duration::from_millis(100)) {
					match M {
						Msg::Changes(Dir, C) => {
							Tree.apply_changes(&Dir, C);
						}
						Msg::Rescan(Dir) => {
							for R in Tree.rescan(&Dir) {
								Tree.apply_listing(&R, list_folders(&R.path), 2);
							}
						}
					}
				}
				if Names(Tree) == Want {
					return;
				}
			}
			panic!("the tree shows {:?}, wanted {Want:?}", Names(Tree));
		};
		std::fs::create_dir(D.join("ikinci")).unwrap();
		Settle(&mut Tree, &["birinci", "ikinci"]);
		std::fs::rename(D.join("birinci"), D.join("yeni ad")).unwrap();
		Settle(&mut Tree, &["ikinci", "yeni ad"]);
		std::fs::remove_dir(D.join("ikinci")).unwrap();
		Settle(&mut Tree, &["yeni ad"]);
		std::fs::write(D.join("dosya.txt"), b"x").unwrap();
		std::thread::sleep(Duration::from_millis(400));
		while let Ok(Msg::Changes(Dir, C)) = Rx.try_recv() {
			assert!(!Tree.apply_changes(&Dir, C));
		}
		assert_eq!(Names(&Tree), ["yeni ad"]);
		drop(W);
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn drive_kinds_map_to_root_kinds() {

		assert_eq!(root_kind(DriveKind::Removable), RootKind::Removable);
		assert_eq!(root_kind(DriveKind::Network), RootKind::Network);
		assert_eq!(root_kind(DriveKind::Optical), RootKind::Optical);
		assert_eq!(root_kind(DriveKind::Fixed), RootKind::Fixed);
		assert_eq!(root_kind(DriveKind::RamDisk), RootKind::Fixed);

	}

	#[test]
	fn sidebar_rail_and_peek_scroll_sync_preserves_alignment_across_unequal_heights() {

		use super::sync_scroll_y;
		let (RailMax, PeekMax) = (180.0_f32, 320.0_f32);
		assert_eq!(sync_scroll_y(0.0, PeekMax, RailMax), 0.0);
		let RailMid = sync_scroll_y(-160.0, PeekMax, RailMax);
		assert!((RailMid - -90.0).abs() < 0.01, "rail_mid={RailMid}");
		assert!((sync_scroll_y(RailMid, RailMax, PeekMax) - -160.0).abs() < 0.01);
		let RailEnd = sync_scroll_y(-PeekMax, PeekMax, RailMax);
		assert!((RailEnd - -RailMax).abs() < 0.01, "rail_end={RailEnd}");
		assert!((sync_scroll_y(RailEnd, RailMax, PeekMax) - -PeekMax).abs() < 0.01);

		assert_eq!(sync_scroll_y(-120.0, 120.0, 0.0), 0.0);
		assert_eq!(sync_scroll_y(0.0, 0.0, 120.0), 0.0);

		assert_eq!(sync_scroll_y(50.0, PeekMax, RailMax), 0.0);
		assert_eq!(sync_scroll_y(-999.0, PeekMax, RailMax), -RailMax);

	}
}
