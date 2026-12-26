use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::sort::natural_cmp;

pub type NodeId = u32;

pub const SLOW_LOAD_MS: u64 = 300;
pub const COLLAPSE_GRACE_MS: u64 = 30_000;
pub const MAX_WATCHES: usize = 32;
pub const NODE_BUDGET: usize = 30_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootKind {
	Profile,
	Fixed,
	Removable,
	External,
	Network,
	Optical,
}

#[derive(Clone, Debug)]
pub struct RootSpec {
	pub path: PathBuf,
	pub label: String,
	pub kind: RootKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirItem {
	pub name: String,
	pub label: Option<String>,
	pub hidden: bool,
	pub system: bool,
	pub own_icon: bool,
	pub leaf: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeFilter {
	pub show_hidden: bool,
	pub show_system: bool,
	pub dot_hidden: bool,
}

impl TreeFilter {
	fn accepts(&self, Name: &str, Hidden: bool, System: bool) -> bool {

		if !self.show_hidden && (Hidden || (self.dot_hidden && Name.starts_with('.'))) {
			return false;
		}
		if !self.show_system && System && Hidden {
			return false;
		}
		true

	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadRequest {
	pub id: NodeId,
	pub ver: u32,
	pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListFailure {
	NotFound,
	Other(String),
}

#[derive(Clone, Debug)]
pub struct Change {
	pub name: String,
	pub item: Option<DirItem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Load {
	Unloaded,
	Loading(u64),
	Loaded,
	Failed(Fail),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Fail {
	NotFound,
	Other(String),
}

struct Node {
	live: bool,
	key: String,
	path: PathBuf,
	name: String,
	label: Option<String>,
	parent: Option<NodeId>,
	children: Vec<NodeId>,
	expanded: bool,
	load: Load,
	hidden: bool,
	system: bool,
	own_icon: bool,
	root: Option<RootKind>,
	leaf: bool,
	ver: u32,
	user_collapsed_ms: Option<u64>,
	seq: u64,
	rescan_after: bool,
	inflight: bool,
	open_below: u8,
}

impl Node {
	fn shown(&self) -> &str {
		self.label.as_deref().unwrap_or(&self.name)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
	Node,
	Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
	pub id: NodeId,
	pub depth: u16,
	pub kind: RowKind,
}

pub struct NodeInfo<'a> {
	pub path: &'a Path,
	pub label: &'a str,
	pub expanded: bool,
	pub can_expand: bool,
	pub loading: bool,
	pub slow: bool,
	pub selected: bool,
	pub cursor: bool,
	pub root: Option<RootKind>,
	pub hidden: bool,
	pub own_icon: bool,
	pub error: Option<&'a str>,
	pub not_found: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeKey {
	Up,
	Down,
	Left,
	Right,
	Home,
	End,
	Enter,
	Open,
	Close,
	OpenAll,
}

pub const OPEN_ALL_LEVELS: u8 = 4;
pub const OPEN_ALL_MAX: usize = 300;

#[derive(Debug, Default)]
pub struct KeyResult {
	pub loads: Vec<LoadRequest>,
	pub navigate: Option<(NodeId, PathBuf)>,
	pub cursor_row: Option<usize>,
	pub changed: bool,
}

#[derive(Default)]
pub struct NavTree {
	nodes: Vec<Node>,
	free: Vec<NodeId>,
	roots: Vec<NodeId>,
	index: HashMap<String, Vec<NodeId>>,
	rows: Vec<Row>,
	filter: TreeFilter,
	next_gen: u32,
	expand_seq: u64,
	selected: Option<NodeId>,
	selected_key: Option<String>,
	reveal: Option<String>,
	reveal_opens: bool,
	scroll_pending: bool,
	cursor: Option<NodeId>,
	row_of: Vec<u32>,
	budget_override: Option<usize>,
	open_all_left: usize,
}

pub fn norm(P: &Path) -> String {

	let S = P.to_string_lossy();
	let S = S.strip_prefix(r"\\?\").filter(|R| !R.starts_with("UNC\\")).unwrap_or(&S);
	let T = S.replace('/', "\\").to_lowercase();
	let T = T.trim_end_matches('\\');
	if T.len() == 2 && T.ends_with(':') {
		format!("{T}\\")
	} else {
		T.to_string()
	}

}

fn child_key(ParentKey: &str, Name: &str) -> String {
	format!("{}\\{}", ParentKey.trim_end_matches('\\'), Name.to_lowercase())
}

fn is_under(Root: &str, Key: &str) -> bool {

	let R = Root.trim_end_matches('\\');
	Key == Root || (Key.len() > R.len() && Key.starts_with(R) && Key.as_bytes()[R.len()] == b'\\')

}

pub fn visible_range(N: usize, IntoTree: f32, ViewH: f32, RowH: f32, Overscan: usize, FirstFrameRows: usize) -> (usize, usize) {

	if ViewH <= 1. {
		return (0, N.min(FirstFrameRows));
	}
	let First = ((IntoTree / RowH).floor().max(0.) as usize).saturating_sub(Overscan).min(N);
	let Last = (((IntoTree + ViewH) / RowH).ceil().max(0.) as usize + Overscan).min(N);
	(First.min(Last), Last)

}

pub fn scroll_goal(Cur: f32, ViewH: f32, RowTop: f32, RowH: f32, Centre: bool) -> f32 {
	if Centre {
		if RowTop >= Cur + RowH && RowTop + 2. * RowH <= Cur + ViewH { Cur } else { (RowTop - ViewH / 3.).max(0.) }
	} else if RowTop < Cur + 4. {
		(RowTop - 4.).max(0.)
	} else if RowTop + RowH > Cur + ViewH - 4. {
		(RowTop + RowH - ViewH + 4.).max(0.)
	} else {
		Cur
	}
}

impl NavTree {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn rows(&self) -> &[Row] {
		&self.rows
	}

	pub fn filter(&self) -> TreeFilter {
		self.filter
	}

	pub fn set_filter(&mut self, F: TreeFilter) -> bool {

		if F == self.filter {
			return false;
		}
		self.filter = F;
		self.rebuild();
		true

	}

	fn live(&self, Id: NodeId) -> bool {
		self.nodes.get(Id as usize).is_some_and(|N| N.live)
	}

	fn bump_gen(&mut self) -> u32 {

		self.next_gen = self.next_gen.wrapping_add(1);
		self.next_gen

	}

	fn alloc(&mut self, Key: String, path: PathBuf, Name: String, Parent: Option<NodeId>) -> NodeId {

		let Ver = self.bump_gen();
		let Node = Node {
			live: true,
			key: Key.clone(),
			path,
			name: Name,
			label: None,
			parent: Parent,
			children: Vec::new(),
			expanded: false,
			load: Load::Unloaded,
			hidden: false,
			system: false,
			own_icon: false,
			root: None,
			leaf: false,
			ver: Ver,
			user_collapsed_ms: None,
			seq: 0,
			rescan_after: false,
			inflight: false,
			open_below: 0,
		};
		let Id = match self.free.pop() {
			Some(Id) => {
				self.nodes[Id as usize] = Node;
				Id
			}
			None => {
				self.nodes.push(Node);
				(self.nodes.len() - 1) as NodeId
			}
		};
		self.index.entry(Key).or_default().push(Id);
		Id

	}

	fn free_subtree(&mut self, Id: NodeId) {

		let mut Stack = vec![Id];
		while let Some(N) = Stack.pop() {
			if !self.live(N) {
				continue;
			}
			let (Key, Kids) = {
				let Node = &mut self.nodes[N as usize];
				Node.live = false;
				Node.path = PathBuf::new();
				Node.name = String::new();
				Node.label = None;
				Node.load = Load::Unloaded;
				(std::mem::take(&mut Node.key), std::mem::take(&mut Node.children))
			};
			if let Some(V) = self.index.get_mut(&Key) {
				V.retain(|&X| X != N);
				if V.is_empty() {
					self.index.remove(&Key);
				}
			}
			if self.selected == Some(N) {
				self.selected = None;
			}
			if self.cursor == Some(N) {
				self.cursor = None;
			}
			self.free.push(N);
			Stack.extend(Kids);
		}

	}

	fn sort_children(&mut self, Id: NodeId) {

		let mut Kids = std::mem::take(&mut self.nodes[Id as usize].children);
		Kids.sort_by(|&A, &B| natural_cmp(self.nodes[A as usize].shown(), self.nodes[B as usize].shown()));
		self.nodes[Id as usize].children = Kids;

	}

	pub fn set_roots(&mut self, Specs: Vec<RootSpec>, NowMs: u64) -> Vec<LoadRequest> {

		let mut Next: Vec<NodeId> = Vec::new();
		let mut Seen = HashSet::new();
		for Spec in Specs {
			let Key = norm(&Spec.path);
			if !Seen.insert(Key.clone()) {
				continue;
			}
			let Existing = self.roots.iter().copied().find(|&R| self.nodes[R as usize].key == Key);
			let Id = match Existing {
				Some(Id) => Id,
				None => {
					let Name = Spec.path.to_string_lossy().trim_end_matches('\\').to_string();
					self.alloc(Key, Spec.path.clone(), Name, None)
				}
			};
			let N = &mut self.nodes[Id as usize];
			N.label = Some(Spec.label);
			N.root = Some(Spec.kind);
			Next.push(Id);
		}
		let Old = std::mem::take(&mut self.roots);
		for R in Old {
			if !Next.contains(&R) {
				self.free_subtree(R);
			}
		}
		self.roots = Next;
		self.rebuild();
		self.pump(NowMs)

	}

	pub fn root_count(&self) -> usize {
		self.roots.len()
	}

	fn visible(&self, Id: NodeId) -> bool {

		let N = &self.nodes[Id as usize];
		N.root.is_some() || self.filter.accepts(&N.name, N.hidden, N.system)

	}

	fn rebuild(&mut self) {

		let mut Rows = Vec::with_capacity(self.rows.len().max(64));
		let mut Stack: Vec<(NodeId, u16)> = self.roots.iter().rev().map(|&R| (R, 0)).collect();
		while let Some((Id, Depth)) = Stack.pop() {
			Rows.push(Row { id: Id, depth: Depth, kind: RowKind::Node });
			let N = &self.nodes[Id as usize];
			if !N.expanded {
				continue;
			}
			if matches!(N.load, Load::Failed(_)) {
				Rows.push(Row { id: Id, depth: Depth + 1, kind: RowKind::Error });
				continue;
			}
			for &C in N.children.iter().rev() {
				if self.visible(C) {
					Stack.push((C, Depth + 1));
				}
			}
		}
		self.row_of.clear();
		self.row_of.resize(self.nodes.len(), u32::MAX);
		for (I, R) in Rows.iter().enumerate() {
			if R.kind == RowKind::Node {
				self.row_of[R.id as usize] = I as u32;
			}
		}
		self.rows = Rows;
		if let Some(C) = self.cursor
			&& !self.live(C)
		{
			self.cursor = None;
		}

	}

	pub fn row_index(&self, Id: NodeId) -> Option<usize> {

		let P = *self.row_of.get(Id as usize)? as usize;
		self.rows.get(P).filter(|R| R.id == Id && R.kind == RowKind::Node).map(|_| P)

	}

	pub fn info(&self, Row: &Row, NowMs: u64) -> NodeInfo<'_> {

		let N = &self.nodes[Row.id as usize];
		let (Error, NotFound) = match (&N.load, Row.kind) {
			(Load::Failed(Fail::Other(M)), RowKind::Error) => (Some(M.as_str()), false),
			(Load::Failed(Fail::NotFound), RowKind::Error) => (Some(""), true),
			_ => (None, false),
		};
		NodeInfo {
			path: &N.path,
			label: N.shown(),
			expanded: N.expanded,
			can_expand: self.can_expand(Row.id),
			loading: matches!(N.load, Load::Loading(_)),
			slow: matches!(N.load, Load::Loading(t) if NowMs.saturating_sub(t) >= SLOW_LOAD_MS),
			selected: self.selected == Some(Row.id),
			cursor: self.cursor == Some(Row.id),
			root: N.root,
			hidden: N.hidden,
			own_icon: N.own_icon,
			error: Error,
			not_found: NotFound,
		}

	}

	pub fn path_of(&self, Id: NodeId) -> Option<&Path> {
		self.live(Id).then(|| self.nodes[Id as usize].path.as_path())
	}

	fn spread_open(&mut self, Id: NodeId, NowMs: u64) -> Vec<LoadRequest> {

		let mut Reqs = Vec::new();
		let mut Stack = vec![Id];
		while let Some(N) = Stack.pop() {
			if !self.live(N) {
				continue;
			}
			let Levels = self.nodes[N as usize].open_below;
			if Levels == 0 {
				continue;
			}
			if !self.nodes[N as usize].expanded {
				if self.open_all_left == 0 || !self.can_expand(N) {
					self.nodes[N as usize].open_below = 0;
					continue;
				}
				self.open_all_left -= 1;
				Reqs.extend(self.expand_node(N, NowMs, true));
			}
			if self.nodes[N as usize].load != Load::Loaded {
				continue;
			}
			self.nodes[N as usize].open_below = 0;
			if Levels > 1 {
				for C in self.nodes[N as usize].children.clone() {
					if self.visible(C) {
						self.nodes[C as usize].open_below = Levels - 1;
						Stack.push(C);
					}
				}
			}
		}
		Reqs

	}

	pub fn can_expand(&self, Id: NodeId) -> bool {

		let N = &self.nodes[Id as usize];
		match N.load {
			Load::Loaded => N.children.iter().any(|&C| self.visible(C)),
			Load::Unloaded if N.leaf => false,
			_ => true,
		}

	}

	pub fn loading_since(&self, Id: NodeId) -> Option<u64> {
		match self.nodes.get(Id as usize).map(|N| &N.load) {
			Some(Load::Loading(T)) => Some(*T),
			_ => None,
		}
	}

	pub fn any_loading(&self) -> bool {
		self.rows.iter().any(|R| R.kind == RowKind::Node && matches!(self.nodes[R.id as usize].load, Load::Loading(_)))
	}

	fn request(&mut self, Id: NodeId) -> LoadRequest {

		let Ver = self.bump_gen();
		let N = &mut self.nodes[Id as usize];
		N.ver = Ver;
		N.inflight = true;
		N.rescan_after = false;
		LoadRequest { id: Id, ver: Ver, path: N.path.clone() }

	}

	fn expand_node(&mut self, Id: NodeId, NowMs: u64, ByUser: bool) -> Vec<LoadRequest> {

		let Was = self.nodes[Id as usize].expanded;
		self.expand_seq += 1;
		let Seq = self.expand_seq;
		{
			let N = &mut self.nodes[Id as usize];
			N.expanded = true;
			N.seq = Seq;
			if ByUser {
				N.user_collapsed_ms = None;
			}
		}
		let mut Reqs = Vec::new();
		match self.nodes[Id as usize].load {
			Load::Unloaded | Load::Failed(_) => {
				self.nodes[Id as usize].load = Load::Loading(NowMs);
				Reqs.push(self.request(Id));
			}
			Load::Loading(_) => {}
			Load::Loaded => {
				if !Was {
					Reqs.push(self.request(Id));
					let mut Stack: Vec<NodeId> = self.nodes[Id as usize].children.clone();
					while let Some(C) = Stack.pop() {
						let (Open, Loaded) = {
							let N = &self.nodes[C as usize];
							(N.expanded, N.load == Load::Loaded)
						};
						if Open && Loaded {
							Reqs.push(self.request(C));
							Stack.extend(self.nodes[C as usize].children.iter().copied());
						}
					}
				}
			}
		}
		Reqs

	}

	fn collapse_node(&mut self, Id: NodeId, NowMs: u64, ByUser: bool) {

		let N = &mut self.nodes[Id as usize];
		N.expanded = false;
		if ByUser {
			N.user_collapsed_ms = Some(NowMs);
		}
		if let Some(C) = self.cursor
			&& C != Id
			&& self.is_below(C, Id)
		{
			self.cursor = Some(Id);
		}

	}

	fn is_below(&self, mut Node: NodeId, Ancestor: NodeId) -> bool {

		while let Some(P) = self.nodes[Node as usize].parent {
			if P == Ancestor {
				return true;
			}
			Node = P;
		}
		false

	}

	pub fn toggle(&mut self, Id: NodeId, NowMs: u64) -> Vec<LoadRequest> {

		if !self.live(Id) {
			return Vec::new();
		}
		let Reqs = if self.nodes[Id as usize].expanded {
			self.collapse_node(Id, NowMs, true);
			self.trim();
			Vec::new()
		} else {
			self.expand_node(Id, NowMs, true)
		};
		self.rebuild();
		Reqs

	}

	pub fn collapse_all(&mut self, NowMs: u64) -> bool {

		let Open: Vec<NodeId> = (0..self.nodes.len() as NodeId)
			.filter(|&Id| self.live(Id) && self.nodes[Id as usize].expanded)
			.collect();
		if Open.is_empty() {
			return false;
		}
		for Id in Open {
			self.collapse_node(Id, NowMs, true);
		}
		self.trim();
		self.rebuild();
		true

	}

	pub fn collapse_drive(&mut self, Letter: char, NowMs: u64) -> bool {

		let OnDrive = |P: &Path| {
			let S = P.to_string_lossy();
			let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
			let mut C = S.chars();
			C.next().is_some_and(|L| L.eq_ignore_ascii_case(&Letter)) && C.next() == Some(':')
		};
		let Open: Vec<NodeId> = (0..self.nodes.len() as NodeId)
			.filter(|&Id| self.live(Id) && self.nodes[Id as usize].expanded && OnDrive(&self.nodes[Id as usize].path))
			.collect();
		if Open.is_empty() {
			return false;
		}
		for Id in Open {
			self.collapse_node(Id, NowMs, true);
		}
		self.trim();
		self.rebuild();
		true

	}

	pub fn collapse_under(&mut self, Roots: &[PathBuf], NowMs: u64) -> bool {

		fn key(P: &Path) -> String {

			let S = P.to_string_lossy();
			let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
			S.trim_end_matches('\\').to_lowercase()

		}
		let Roots: Vec<String> = Roots.iter().map(|R| key(R)).filter(|R| !R.is_empty()).collect();
		let Under = |P: &Path| {
			let P = key(P);
			Roots.iter().any(|R| P == *R || (P.starts_with(R.as_str()) && P.as_bytes().get(R.len()) == Some(&b'\\')))
		};
		let Open: Vec<NodeId> = (0..self.nodes.len() as NodeId)
			.filter(|&Id| self.live(Id) && self.nodes[Id as usize].expanded && Under(&self.nodes[Id as usize].path))
			.collect();
		if Open.is_empty() {
			return false;
		}
		for Id in Open {
			self.collapse_node(Id, NowMs, true);
		}
		self.trim();
		self.rebuild();
		true

	}

	pub fn any_open(&self) -> bool {
		(0..self.nodes.len() as NodeId).any(|Id| self.live(Id) && self.nodes[Id as usize].expanded)
	}

	pub fn retry(&mut self, Id: NodeId, NowMs: u64) -> Vec<LoadRequest> {

		if !self.live(Id) || !matches!(self.nodes[Id as usize].load, Load::Failed(_)) {
			return Vec::new();
		}
		self.nodes[Id as usize].load = Load::Loading(NowMs);
		let R = self.request(Id);
		self.rebuild();
		vec![R]

	}

	pub fn apply_listing(&mut self, Req: &LoadRequest, Result: Result<Vec<DirItem>, ListFailure>, NowMs: u64) -> Vec<LoadRequest> {

		let Id = Req.id;
		if !self.live(Id) || self.nodes[Id as usize].ver != Req.ver {
			return Vec::new();
		}
		self.nodes[Id as usize].inflight = false;
		let mut Reqs = Vec::new();
		if Result.is_err() {
			self.nodes[Id as usize].open_below = 0;
		}
		match Result {
			Err(ListFailure::NotFound) => match self.nodes[Id as usize].parent {
				Some(P) => {
					self.nodes[P as usize].children.retain(|&C| C != Id);
					self.free_subtree(Id);
				}
				None => self.nodes[Id as usize].load = Load::Failed(Fail::NotFound),
			},
			Err(ListFailure::Other(M)) => {
				if self.nodes[Id as usize].load != Load::Loaded {
					self.nodes[Id as usize].load = Load::Failed(Fail::Other(M));
				}
				self.nodes[Id as usize].rescan_after = false;
			}
			Ok(Items) => {
				self.merge(Id, Items);
				self.nodes[Id as usize].load = Load::Loaded;
				if std::mem::take(&mut self.nodes[Id as usize].rescan_after) {
					Reqs.push(self.request(Id));
				}
				if self.nodes[Id as usize].open_below > 0 {
					Reqs.extend(self.spread_open(Id, NowMs));
				}
			}
		}
		self.rebuild();
		Reqs.extend(self.pump(NowMs));
		Reqs

	}

	fn apply_item(&mut self, Id: NodeId, It: &DirItem) {

		let N = &mut self.nodes[Id as usize];
		if N.name != It.name {
			N.path.set_file_name(&It.name);
			N.name = It.name.clone();
			self.repath_below(Id);
		}
		let N = &mut self.nodes[Id as usize];
		N.label = It.label.clone();
		N.hidden = It.hidden;
		N.system = It.system;
		N.own_icon = It.own_icon;
		N.leaf = It.leaf;

	}

	fn repath_below(&mut self, Id: NodeId) {

		let mut Stack = vec![Id];
		while let Some(N) = Stack.pop() {
			let Base = self.nodes[N as usize].path.clone();
			let Kids = self.nodes[N as usize].children.clone();
			for C in Kids {
				let Name = self.nodes[C as usize].name.clone();
				self.nodes[C as usize].path = Base.join(Name);
				Stack.push(C);
			}
		}

	}

	fn add_child(&mut self, Parent: NodeId, It: &DirItem) -> NodeId {

		let Key = child_key(&self.nodes[Parent as usize].key, &It.name);
		let path = self.nodes[Parent as usize].path.join(&It.name);
		let Id = self.alloc(Key, path, It.name.clone(), Some(Parent));
		self.apply_item(Id, It);
		Id

	}

	fn merge(&mut self, Id: NodeId, Items: Vec<DirItem>) {

		let Old = std::mem::take(&mut self.nodes[Id as usize].children);
		let mut ByName: HashMap<String, NodeId> = Old.iter().map(|&C| (self.nodes[C as usize].name.to_lowercase(), C)).collect();
		let mut Kids = Vec::with_capacity(Items.len());
		let mut Seen = HashSet::new();
		for It in &Items {
			let Lk = It.name.to_lowercase();
			if !Seen.insert(Lk.clone()) {
				continue;
			}
			match ByName.remove(&Lk) {
				Some(C) => {
					self.apply_item(C, It);
					Kids.push(C);
				}
				None => {
					let C = self.add_child(Id, It);
					Kids.push(C);
				}
			}
		}
		for (_, Gone) in ByName {
			self.free_subtree(Gone);
		}
		self.nodes[Id as usize].children = Kids;
		self.sort_children(Id);

	}

	pub fn apply_changes(&mut self, Dir: &Path, Changes: Vec<Change>) -> bool {

		let Some(Ids) = self.index.get(&norm(Dir)).cloned() else { return false };
		let mut Touched = false;
		for Id in Ids {
			if !self.live(Id) {
				continue;
			}
			match self.nodes[Id as usize].load {
				Load::Loaded => {
					if self.nodes[Id as usize].inflight {
						self.nodes[Id as usize].rescan_after = true;
					}
				}
				Load::Loading(_) => {
					self.nodes[Id as usize].rescan_after = true;
					continue;
				}
				_ => continue,
			}
			let mut Resort = false;
			let mut Removed = HashSet::new();
			for Ch in &Changes {
				let Ckey = child_key(&self.nodes[Id as usize].key, &Ch.name);
				let Existing = self.index.get(&Ckey).and_then(|V| V.iter().copied().find(|&C| self.nodes[C as usize].parent == Some(Id)));
				match (Existing, &Ch.item) {
					(Some(C), Some(It)) => {
						let Before = (self.nodes[C as usize].name.clone(), self.nodes[C as usize].label.clone(), self.nodes[C as usize].hidden, self.nodes[C as usize].system);
						self.apply_item(C, It);
						let N = &self.nodes[C as usize];
						if Before != (N.name.clone(), N.label.clone(), N.hidden, N.system) {
							Resort = true;
							Touched = true;
						}
					}
					(Some(C), None) => {
						Removed.insert(C);
						self.free_subtree(C);
						Touched = true;
					}
					(None, Some(It)) => {
						let C = self.add_child(Id, It);
						if !Removed.remove(&C) {
							self.nodes[Id as usize].children.push(C);
						}
						Resort = true;
						Touched = true;
					}
					(None, None) => {}
				}
			}
			if !Removed.is_empty() {
				self.nodes[Id as usize].children.retain(|C| !Removed.contains(C));
			}
			if Resort {
				self.sort_children(Id);
			}
		}
		if Touched {
			self.rebuild();
		}
		Touched

	}

	pub fn rescan(&mut self, Dir: &Path) -> Vec<LoadRequest> {

		let Ids = self.index.get(&norm(Dir)).cloned().unwrap_or_default();
		let mut Reqs = Vec::new();
		for Id in Ids {
			if !self.live(Id) {
				continue;
			}
			if self.nodes[Id as usize].inflight || matches!(self.nodes[Id as usize].load, Load::Loading(_)) {
				self.nodes[Id as usize].rescan_after = true;
			} else if self.nodes[Id as usize].load == Load::Loaded {
				Reqs.push(self.request(Id));
			}
		}
		Reqs

	}

	fn trim(&mut self) {

		let Budget = self.budget_override.unwrap_or(NODE_BUDGET);
		let Live = self.nodes.len() - self.free.len();
		if Live <= Budget {
			return;
		}
		let Target = Budget - Budget / 4;
		let Sel = self.selected_key.as_deref();
		let mut Cands: Vec<(u64, NodeId)> = self
			.nodes
			.iter()
			.enumerate()
			.filter(|(_, N)| N.live && !N.expanded && N.load == Load::Loaded && !N.children.is_empty() && !N.inflight && !Sel.is_some_and(|K| is_under(&N.key, K)))
			.map(|(I, N)| (N.seq, I as NodeId))
			.collect();
		Cands.sort_unstable();
		let mut Now = Live;
		for (_, Id) in Cands {
			if Now <= Target {
				break;
			}
			if !self.live(Id) {
				continue;
			}
			let Before = self.free.len();
			for C in std::mem::take(&mut self.nodes[Id as usize].children) {
				self.free_subtree(C);
			}
			Now -= self.free.len() - Before;
			let N = &mut self.nodes[Id as usize];
			N.load = Load::Unloaded;
			N.rescan_after = false;
		}

	}

	pub fn watch_set(&self) -> Vec<PathBuf> {

		let mut Found: Vec<(bool, u64, NodeId)> = Vec::new();
		let mut Stack: Vec<NodeId> = self.roots.clone();
		while let Some(Id) = Stack.pop() {
			let N = &self.nodes[Id as usize];
			if !N.expanded {
				continue;
			}
			if matches!(N.load, Load::Loaded | Load::Loading(_)) {
				let OnBranch = self.selected_key.as_deref().is_some_and(|K| is_under(&N.key, K));
				Found.push((OnBranch, N.seq, Id));
			}
			Stack.extend(N.children.iter().copied().filter(|&C| self.nodes[C as usize].expanded));
		}
		Found.sort_by(|A, B| B.0.cmp(&A.0).then(B.1.cmp(&A.1)));
		let mut Seen = HashSet::new();
		let mut Out = Vec::new();
		for (_, _, Id) in Found {
			let N = &self.nodes[Id as usize];
			if Seen.insert(N.key.clone()) {
				Out.push(N.path.clone());
				if Out.len() >= MAX_WATCHES {
					break;
				}
			}
		}
		Out

	}

	pub fn follow(&mut self, Target: Option<&Path>, NowMs: u64, OpenBranch: bool) -> Vec<LoadRequest> {
		match Target {
			None => {
				self.selected = None;
				self.selected_key = None;
				self.reveal = None;
				self.scroll_pending = false;
				Vec::new()
			}
			Some(P) => {
				let Key = norm(P);
				self.selected = None;
				self.selected_key = Some(Key.clone());
				self.reveal = Some(Key);
				self.reveal_opens = OpenBranch;
				self.scroll_pending = OpenBranch;
				self.pump(NowMs)
			}
		}
	}

	pub fn select_node(&mut self, Id: NodeId) {

		if !self.live(Id) {
			return;
		}
		self.selected = Some(Id);
		self.selected_key = Some(self.nodes[Id as usize].key.clone());
		self.reveal = None;
		self.scroll_pending = false;
		self.cursor = Some(Id);

	}

	pub fn is_marked(&self, path: &Path) -> bool {
		self.selected_key.as_deref() == Some(norm(path).as_str())
	}

	fn pump(&mut self, NowMs: u64) -> Vec<LoadRequest> {

		let Some(Key) = self.reveal.clone() else { return Vec::new() };
		let mut Reqs = Vec::new();
		let Best = self.roots.iter().copied().filter(|&R| is_under(&self.nodes[R as usize].key, &Key)).max_by_key(|&R| self.nodes[R as usize].key.len());
		let Some(mut Cur) = Best else {
			if !self.roots.is_empty() {
				self.reveal = None;
			}
			return Reqs;
		};
		let mut Structural = false;
		loop {
			let (Nk, State, Expanded, Blocked) = {
				let N = &self.nodes[Cur as usize];
				(
					N.key.clone(),
					N.load.clone(),
					N.expanded,
					N.user_collapsed_ms.is_some_and(|T| NowMs.saturating_sub(T) < COLLAPSE_GRACE_MS),
				)
			};
			if Nk == Key {
				self.selected = Some(Cur);
				self.reveal = None;
				break;
			}
			if matches!(State, Load::Failed(_)) || (!Expanded && (Blocked || !self.reveal_opens)) {
				self.reveal = None;
				break;
			}
			if !Expanded {
				Reqs.extend(self.expand_node(Cur, NowMs, false));
				Structural = true;
			}
			if !matches!(State, Load::Loaded) {
				if !self.reveal_opens {
					self.reveal = None;
				}
				break;
			}
			let Rest = Key[Nk.trim_end_matches('\\').len()..].trim_start_matches('\\');
			let Some(Comp) = Rest.split('\\').next().filter(|C| !C.is_empty()) else {
				self.reveal = None;
				break;
			};
			let Want = child_key(&Nk, Comp);
			let Next = self.index.get(&Want).and_then(|V| V.iter().copied().find(|&C| self.nodes[C as usize].parent == Some(Cur)));
			match Next {
				Some(C) if self.visible(C) => Cur = C,
				_ => {
					self.reveal = None;
					break;
				}
			}
		}
		if Structural {
			self.rebuild();
		}
		Reqs

	}

	pub fn take_scroll_target(&mut self) -> Option<usize> {

		if !self.scroll_pending || self.reveal.is_some() {
			return None;
		}
		self.scroll_pending = false;
		self.marked_row().map(|(I, _)| I)

	}

	pub fn marked_row(&self) -> Option<(usize, bool)> {

		if let Some(Id) = self.selected
			&& let Some(I) = self.row_index(Id)
		{
			return Some((I, true));
		}
		let mut Key = self.selected_key.clone()?;
		loop {
			if let Some(Ids) = self.index.get(&Key) {
				for &Id in Ids {
					if let Some(I) = self.row_index(Id) {
						return Some((I, false));
					}
				}
			}
			let Cut = Key.rfind('\\')?;
			Key.truncate(Cut);
			if Key.is_empty() || Key.ends_with(':') {
				Key.push('\\');
				if let Some(Ids) = self.index.get(&Key) {
					for &Id in Ids {
						if let Some(I) = self.row_index(Id) {
							return Some((I, false));
						}
					}
				}
				return None;
			}
		}

	}

	pub fn selected_id(&self) -> Option<NodeId> {
		self.selected.filter(|&I| self.live(I))
	}

	pub fn set_cursor(&mut self, Id: NodeId) {
		if self.live(Id) {
			self.cursor = Some(Id);
		}
	}

	pub fn cursor_row(&self) -> Option<usize> {
		self.cursor.and_then(|C| self.row_index(C))
	}

	fn node_rows_from(&self, Start: usize, Forward: bool) -> Option<usize> {
		if Forward {
			(Start..self.rows.len()).find(|&I| self.rows[I].kind == RowKind::Node)
		} else {
			(0..=Start.min(self.rows.len().saturating_sub(1))).rev().find(|&I| self.rows[I].kind == RowKind::Node)
		}
	}

	pub fn key(&mut self, K: TreeKey, NowMs: u64) -> KeyResult {

		let mut Out = KeyResult::default();
		if self.rows.is_empty() {
			return Out;
		}
		let Cur = self.cursor_row().or_else(|| self.marked_row().map(|(I, _)| I));
		let MoveTo = |This: &mut Self, Out: &mut KeyResult, Row: usize| {
			This.cursor = Some(This.rows[Row].id);
			Out.cursor_row = Some(Row);
			Out.changed = true;
		};
		match K {
			TreeKey::Up | TreeKey::Down => {
				let Target = match (Cur, K) {
					(None, _) => self.node_rows_from(0, true),
					(Some(C), TreeKey::Down) => self.node_rows_from(C + 1, true),
					(Some(C), _) => C.checked_sub(1).and_then(|P| self.node_rows_from(P, false)),
				};
				if let Some(T) = Target {
					MoveTo(self, &mut Out, T);
				} else if self.cursor.is_none()
					&& let Some(C) = Cur
				{
					MoveTo(self, &mut Out, C);
				}
			}
			TreeKey::Home => {
				if let Some(T) = self.node_rows_from(0, true) {
					MoveTo(self, &mut Out, T);
				}
			}
			TreeKey::End => {
				if let Some(T) = self.node_rows_from(self.rows.len() - 1, false) {
					MoveTo(self, &mut Out, T);
				}
			}
			TreeKey::Right => {
				let Some(C) = Cur else {
					if let Some(T) = self.node_rows_from(0, true) {
						MoveTo(self, &mut Out, T);
					}
					return Out;
				};
				let Id = self.rows[C].id;
				if self.rows[C].kind != RowKind::Node {
					return Out;
				}
				if !self.nodes[Id as usize].expanded {
					if self.can_expand(Id) {
						Out.loads = self.expand_node(Id, NowMs, true);
						self.rebuild();
						self.cursor = Some(Id);
						Out.cursor_row = self.row_index(Id);
						Out.changed = true;
					}
				} else if let Some(Next) = self.rows.get(C + 1)
					&& Next.kind == RowKind::Node
					&& Next.depth == self.rows[C].depth + 1
				{
					MoveTo(self, &mut Out, C + 1);
				}
			}
			TreeKey::Left => {
				let Some(C) = Cur else { return Out };
				let Id = self.rows[C].id;
				if self.rows[C].kind != RowKind::Node {
					return Out;
				}
				if self.nodes[Id as usize].expanded {
					self.collapse_node(Id, NowMs, true);
					self.trim();
					self.rebuild();
					self.cursor = Some(Id);
					Out.cursor_row = self.row_index(Id);
					Out.changed = true;
				} else if let Some(P) = self.nodes[Id as usize].parent
					&& let Some(Row) = self.row_index(P)
				{
					MoveTo(self, &mut Out, Row);
				}
			}
			TreeKey::OpenAll => {
				let Some(C) = Cur else { return Out };
				let Id = self.rows[C].id;
				if self.rows[C].kind != RowKind::Node {
					return Out;
				}
				self.nodes[Id as usize].open_below = OPEN_ALL_LEVELS;
				self.open_all_left = OPEN_ALL_MAX;
				Out.loads = self.spread_open(Id, NowMs);
				self.rebuild();
				self.cursor = Some(Id);
				Out.cursor_row = self.row_index(Id);
				Out.changed = true;
			}
			TreeKey::Open | TreeKey::Close => {
				let Some(C) = Cur else { return Out };
				let Id = self.rows[C].id;
				if self.rows[C].kind != RowKind::Node {
					return Out;
				}
				let Open = self.nodes[Id as usize].expanded;
				if K == TreeKey::Open && !Open && self.can_expand(Id) {
					Out.loads = self.expand_node(Id, NowMs, true);
				} else if K == TreeKey::Close && Open {
					self.collapse_node(Id, NowMs, true);
					self.trim();
				} else {
					return Out;
				}
				self.rebuild();
				self.cursor = Some(Id);
				Out.cursor_row = self.row_index(Id);
				Out.changed = true;
			}
			TreeKey::Enter => {
				if let Some(C) = Cur
					&& self.rows[C].kind == RowKind::Node
				{
					self.cursor = Some(self.rows[C].id);
					Out.navigate = Some((self.rows[C].id, self.nodes[self.rows[C].id as usize].path.clone()));
					Out.changed = true;
				}
			}
		}
		Out

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn item(Name: &str) -> DirItem {
		DirItem { name: Name.into(), label: None, hidden: false, system: false, own_icon: false, leaf: false }
	}

	fn items(Names: &[&str]) -> Vec<DirItem> {
		Names.iter().map(|N| item(N)).collect()
	}

	fn root(path: &str, Label: &str, Kind: RootKind) -> RootSpec {
		RootSpec { path: PathBuf::from(path), label: Label.into(), kind: Kind }
	}

	fn tree() -> NavTree {

		let mut T = NavTree::new();
		T.set_roots(vec![root(r"C:\Users\ali", "ali", RootKind::Profile), root(r"C:\", "Yerel Disk (C:)", RootKind::Fixed), root(r"D:\", "Veri (D:)", RootKind::Fixed)], 0);
		T

	}

	fn labels(T: &NavTree) -> Vec<(u16, String)> {
		T.rows().iter().map(|R| (R.depth, if R.kind == RowKind::Node { T.info(R, 0).label.to_string() } else { "!".into() })).collect()
	}

	fn id_of(T: &NavTree, path: &str) -> NodeId {

		let Ids = &T.index[&norm(Path::new(path))];
		Ids[0]

	}

	fn answer(T: &mut NavTree, Req: &LoadRequest, Disk: &HashMap<String, Vec<DirItem>>, Now: u64) -> Vec<LoadRequest> {

		let R = match Disk.get(&norm(&Req.path)) {
			Some(V) => Ok(V.clone()),
			None => Err(ListFailure::NotFound),
		};
		T.apply_listing(Req, R, Now)

	}

	fn disk() -> HashMap<String, Vec<DirItem>> {

		let mut D = HashMap::new();
		D.insert(norm(Path::new(r"C:\")), items(&["Users", "Windows", "Program Files"]));
		D.insert(norm(Path::new(r"C:\Users")), items(&["ali", "Public"]));
		D.insert(norm(Path::new(r"C:\Users\ali")), items(&["Documents", "Downloads", "dir10", "dir2"]));
		D.insert(norm(Path::new(r"C:\Users\ali\Documents")), items(&["a", "b"]));
		D.insert(norm(Path::new(r"C:\Windows")), items(&["System32"]));
		D.insert(norm(Path::new(r"D:\")), items(&[]));
		D

	}

	fn follow_all(T: &mut NavTree, path: &str, Now: u64) {

		let mut Todo = T.follow(Some(Path::new(path)), Now, true);
		let D = disk();
		let mut Guard = 0;
		while let Some(R) = Todo.pop() {
			Todo.extend(answer(T, &R, &D, Now));
			Guard += 1;
			assert!(Guard < 50);
		}

	}

	#[test]
	fn keys_ignore_case_slashes_prefixes_and_trailing_separators() {

		assert_eq!(norm(Path::new(r"C:\Users\Ali\")), r"c:\users\ali");
		assert_eq!(norm(Path::new("C:/Users/Ali")), r"c:\users\ali");
		assert_eq!(norm(Path::new(r"\\?\C:\Users")), r"c:\users");
		assert_eq!(norm(Path::new(r"C:")), r"c:\");
		assert_eq!(norm(Path::new(r"c:\")), r"c:\");
		assert!(is_under(r"c:\", r"c:\users"));
		assert!(is_under(r"c:\users", r"c:\users\ali"));
		assert!(!is_under(r"c:\users", r"c:\users2"));
		assert_eq!(child_key(r"c:\", "Users"), r"c:\users");
		assert_eq!(child_key(r"c:\users", "Ali"), r"c:\users\ali");

	}

	#[test]
	fn roots_come_in_the_given_order_closed() {

		let T = tree();
		assert_eq!(labels(&T), vec![(0, "ali".to_string()), (0, "Yerel Disk (C:)".to_string()), (0, "Veri (D:)".to_string())]);
		assert!(T.can_expand(T.rows()[1].id), "a folder that was not listed yet shows a chevron");

	}

	#[test]
	fn opening_a_node_lists_it_once_and_the_children_sort_like_the_file_list() {

		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let Reqs = T.toggle(C, 10);
		assert_eq!(Reqs.len(), 1);
		assert_eq!(Reqs[0].path, PathBuf::from(r"C:\"));
		let Row = T.rows()[1];
		assert!(T.info(&Row, 10).loading && !T.info(&Row, 10).slow);
		assert!(T.info(&Row, 10 + SLOW_LOAD_MS).slow, "a listing that takes long shows the spinner");
		assert_eq!(T.loading_since(C), Some(10));
		assert!(T.any_loading());
		T.apply_listing(&Reqs[0], Ok(items(&["Windows", "dir10", "dir2", "Users"])), 20);
		let Names: Vec<String> = labels(&T).into_iter().filter(|(D, _)| *D == 1).map(|(_, N)| N).collect();
		assert_eq!(Names, ["dir2", "dir10", "Users", "Windows"]);
		assert!(!T.info(&T.rows()[1], 20).loading);
		assert!(!T.any_loading());

	}

	#[test]
	fn collapse_all_leaves_only_the_roots() {

		let mut T = tree();
		assert!(!T.any_open());
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		T.apply_listing(&R, Ok(items(&["a", "b"])), 0);
		let A = id_of(&T, r"C:\a");
		let R = T.toggle(A, 0).remove(0);
		T.apply_listing(&R, Ok(items(&["deep"])), 0);
		assert!(T.any_open());
		assert!(T.rows().len() > 3);
		assert!(T.collapse_all(5));
		assert_eq!(labels(&T).iter().map(|(d, _)| *d).collect::<Vec<_>>(), [0, 0, 0], "only the three roots");
		assert!(!T.any_open());
		assert!(!T.collapse_all(6), "nothing left to close");

	}

	#[test]
	fn a_drive_to_be_ejected_has_its_open_folders_closed_and_no_watch_left() {

		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		T.apply_listing(&R, Ok(items(&["a"])), 0);
		let D = id_of(&T, r"D:\");
		let R = T.toggle(D, 0).remove(0);
		T.apply_listing(&R, Ok(items(&["DCIM"])), 0);
		let Dcim = id_of(&T, r"D:\DCIM");
		let R = T.toggle(Dcim, 0).remove(0);
		T.apply_listing(&R, Ok(items(&["100CANON"])), 0);
		assert!(T.watch_set().iter().any(|p| p.starts_with(r"D:\")));
		assert!(T.collapse_drive('d', 5));
		assert!(!T.watch_set().iter().any(|p| p.starts_with(r"D:\")), "nothing on D: is watched");
		assert!(T.watch_set().iter().any(|p| p.starts_with(r"C:\")), "C: is left as it was");
		assert!(!T.collapse_drive('D', 6), "nothing left open on D:");

	}

	#[test]
	fn a_folder_known_to_hold_no_folder_has_no_arrow_until_it_is_listed() {

		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		let mut Leaf = item("Libros normales");
		Leaf.leaf = true;
		T.apply_listing(&R, Ok(vec![Leaf, item("dunno")]), 0);
		let (L, D) = (id_of(&T, r"C:\Libros normales"), id_of(&T, r"C:\dunno"));
		assert!(!T.can_expand(L), "known to hold no folder: no arrow");
		assert!(T.can_expand(D), "not looked into: an arrow, as before");
		let R = T.toggle(L, 0).remove(0);
		T.apply_listing(&R, Ok(items(&["new"])), 0);
		assert!(T.can_expand(L), "a folder made in it since");

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn folders_to_be_deleted_have_their_open_branches_closed_and_no_watch_left() {

		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		T.apply_listing(&R, Ok(items(&["New folder", "New folder2", "keep"])), 0);
		for P in [r"C:\New folder", r"C:\keep", r"C:\New folder2"] {
			let Id = id_of(&T, P);
			let R = T.toggle(Id, 0).remove(0);
			T.apply_listing(&R, Ok(items(&["New folder"])), 0);
		}
		let Inner = id_of(&T, r"C:\New folder\New folder");
		let R = T.toggle(Inner, 0).remove(0);
		T.apply_listing(&R, Ok(items(&["deep"])), 0);
		assert!(T.watch_set().iter().any(|P| P.starts_with(r"C:\New folder\")));
		assert!(T.collapse_under(&[PathBuf::from(r"\\?\c:\new FOLDER\")], 5));
		let Watched = T.watch_set();
		assert!(!Watched.iter().any(|P| P.to_string_lossy().to_lowercase().starts_with(r"c:\new folder\") || P.as_os_str() == r"C:\New folder"), "{Watched:?}");
		assert!(Watched.iter().any(|P| P.as_os_str() == r"C:\New folder2"), "a folder whose name only begins the same stays open");
		assert!(Watched.iter().any(|P| P.as_os_str() == r"C:\keep"), "{Watched:?}");
		assert!(!T.collapse_under(&[PathBuf::from(r"C:\New folder")], 6), "nothing left open there");

	}

	#[test]
	fn a_localized_name_is_what_is_shown_and_sorted_by() {

		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		let mut Dl = item("Downloads");
		Dl.label = Some("İndirilenler".into());
		T.apply_listing(&R, Ok(vec![item("Zeta"), Dl, item("Alfa")]), 0);
		let Names: Vec<String> = labels(&T).into_iter().filter(|(D, _)| *D == 1).map(|(_, N)| N).collect();
		assert_eq!(Names, ["Alfa", "İndirilenler", "Zeta"]);

	}

	#[test]
	fn hidden_and_system_folders_follow_the_settings_without_listing_again() {

		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		let mut Hid = item("gizli");
		Hid.hidden = true;
		let mut Sys = item("$Recycle.Bin");
		Sys.hidden = true;
		Sys.system = true;
		T.apply_listing(&R, Ok(vec![item("a"), Hid, Sys, item(".git")]), 0);
		let Count = |T: &NavTree| T.rows().iter().filter(|R| R.depth == 1).count();
		assert_eq!(Count(&T), 2, "a and .git (dot files are shown unless asked)");
		T.set_filter(TreeFilter { show_hidden: true, show_system: false, dot_hidden: false });
		assert_eq!(Count(&T), 3, "the hidden one shows, the hidden system one does not");
		T.set_filter(TreeFilter { show_hidden: true, show_system: true, dot_hidden: false });
		assert_eq!(Count(&T), 4);
		T.set_filter(TreeFilter { show_hidden: false, show_system: false, dot_hidden: true });
		assert_eq!(Count(&T), 1);
		assert!(!T.set_filter(TreeFilter { show_hidden: false, show_system: false, dot_hidden: true }), "no change, no work");

	}

	#[test]
	fn an_answer_for_a_node_that_was_listed_again_or_freed_is_dropped() {

		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let First = T.toggle(C, 0).remove(0);
		T.nodes[C as usize].load = Load::Failed(Fail::Other("x".into()));
		let Again = T.retry(C, 3).remove(0);
		assert!(T.apply_listing(&First, Ok(items(&["old"])), 4).is_empty());
		assert!(labels(&T).iter().all(|(_, N)| N != "old"), "the stale answer changed nothing");
		T.apply_listing(&Again, Ok(items(&["new"])), 5);
		assert_eq!(labels(&T)[2], (1, "new".to_string()));
		let N = id_of(&T, r"C:\new");
		let Req = T.toggle(N, 6).remove(0);
		T.apply_listing(&Req, Err(ListFailure::NotFound), 8);
		assert!(labels(&T).iter().all(|(_, N)| N != "new"));
		assert!(!T.live(N));
		let Reuse = T.add_child(C, &item("other"));
		assert_eq!(Reuse, N, "the slot is reused");
		assert!(T.apply_listing(&Req, Ok(items(&["ghost"])), 9).is_empty());
		assert!(T.nodes[Reuse as usize].children.is_empty());

	}

	#[test]
	fn a_failed_listing_is_a_quiet_row_and_a_click_tries_again() {

		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		T.apply_listing(&R, Err(ListFailure::Other("Erişim reddedildi".into())), 1);
		let Rows = T.rows().to_vec();
		assert_eq!(Rows[2].kind, RowKind::Error);
		assert_eq!(Rows[2].depth, 1);
		assert_eq!(T.info(&Rows[2], 1).error, Some("Erişim reddedildi"));
		let Retry = T.retry(C, 2);
		assert_eq!(Retry.len(), 1);
		assert!(T.info(&T.rows()[1], 2).loading);
		T.apply_listing(&Retry[0], Ok(items(&["x"])), 3);
		assert_eq!(T.rows().len(), 4);
		let Refresh = T.rescan(Path::new(r"C:\")).remove(0);
		T.apply_listing(&Refresh, Err(ListFailure::Other("x".into())), 4);
		assert_eq!(T.rows().len(), 4);
		assert!(T.rows().iter().all(|R| R.kind == RowKind::Node));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn following_opens_the_branch_one_listing_at_a_time_and_marks_the_folder() {

		let mut T = tree();
		let D = disk();
		let Todo = T.follow(Some(Path::new(r"C:\Users\ali\Documents\a")), 100, true);
		assert_eq!(Todo.len(), 1);
		assert_eq!(Todo[0].path, PathBuf::from(r"C:\Users\ali"));
		let Next = answer(&mut T, &Todo[0], &D, 100);
		assert_eq!(Next.len(), 1, "Documents is the next one to list");
		assert_eq!(Next[0].path, PathBuf::from(r"C:\Users\ali\Documents"));
		assert!(T.take_scroll_target().is_none(), "not there yet");
		let End = answer(&mut T, &Next[0], &D, 100);
		assert!(End.is_empty());
		let Row = T.take_scroll_target().expect("the row to scroll to");
		assert_eq!(T.info(&T.rows()[Row], 0).label, "a");
		assert!(T.info(&T.rows()[Row], 0).selected);
		assert_eq!(T.rows()[Row].depth, 2);
		assert!(T.take_scroll_target().is_none(), "scrolled once");
		assert!(!T.nodes[id_of(&T, r"C:\") as usize].expanded);
		assert!(T.follow(Some(Path::new(r"C:\Users\ali\Documents\b")), 200, true).is_empty());
		assert_eq!(T.marked_row().map(|m| m.1), Some(true));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn following_a_drive_branch_opens_each_level_and_keeps_siblings_closed() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Windows\System32", 0);
		let L = labels(&T);
		assert!(L.contains(&(2, "System32".to_string())));
		assert!(!T.nodes[id_of(&T, r"C:\Program Files") as usize].expanded);
		assert!(T.nodes[id_of(&T, r"C:\Windows") as usize].expanded);
		assert!(T.marked_row().unwrap().1);

	}

	#[test]
	fn a_branch_the_user_just_closed_stays_closed_and_the_closed_node_carries_the_mark() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Users\ali\Documents", 1_000);
		let Ali = id_of(&T, r"C:\Users\ali");
		T.toggle(Ali, 2_000);
		let Before = T.rows().len();
		let Reqs = T.follow(Some(Path::new(r"C:\Users\ali\Documents\a")), 12_000, true);
		assert!(Reqs.is_empty(), "the walk does not reopen what was just closed");
		assert_eq!(T.rows().len(), Before);
		let (Row, Exact) = T.marked_row().unwrap();
		assert!(!Exact);
		assert_eq!(T.info(&T.rows()[Row], 0).label, "ali", "the closed node carries the mark");
		assert!(T.take_scroll_target().is_some_and(|r| r == Row));
		let Again = T.follow(Some(Path::new(r"C:\Users\ali\Documents\b")), 2_000 + COLLAPSE_GRACE_MS + 1, true);
		assert!(Again.iter().any(|r| r.path == Path::new(r"C:\Users\ali")), "the branch is listed again quietly when it opens");
		assert!(T.nodes[Ali as usize].expanded);
		T.toggle(Ali, 500_000);
		T.toggle(Ali, 500_001);
		assert!(T.nodes[Ali as usize].user_collapsed_ms.is_none());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_folder_hidden_by_the_settings_ends_the_walk_at_its_parent() {

		let mut T = tree();
		let mut D = disk();
		let mut Hid = item("gizli");
		Hid.hidden = true;
		D.get_mut(&norm(Path::new(r"C:\Windows"))).unwrap().push(Hid);
		let mut Todo = T.follow(Some(Path::new(r"C:\Windows\gizli")), 0, true);
		while let Some(R) = Todo.pop() {
			Todo.extend(answer(&mut T, &R, &D, 0));
		}
		let (Row, Exact) = T.marked_row().unwrap();
		assert!(!Exact);
		assert_eq!(T.info(&T.rows()[Row], 0).label, "Windows");

	}

	#[test]
	fn a_place_outside_the_tree_selects_nothing() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Windows", 0);
		assert!(T.follow(None, 1, true).is_empty());
		assert!(T.marked_row().is_none());
		assert!(T.follow(Some(Path::new(r"\\sunucu\paylaşım")), 2, true).is_empty());
		assert!(T.marked_row().is_none());
		assert!(T.take_scroll_target().is_none());

	}

	#[test]
	fn a_follow_that_comes_before_the_roots_waits_for_them() {

		let mut T = NavTree::new();
		assert!(T.follow(Some(Path::new(r"C:\Users")), 0, true).is_empty());
		let Reqs = T.set_roots(vec![root(r"C:\", "C", RootKind::Fixed)], 5);
		assert_eq!(Reqs.len(), 1, "the roots arrived: the walk starts");
		assert_eq!(Reqs[0].path, PathBuf::from(r"C:\"));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_folder_made_removed_or_renamed_inside_an_open_node_shows_up_and_goes() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Users\ali\Documents\a", 0);
		let Docs = id_of(&T, r"C:\Users\ali\Documents");
		let Before: Vec<String> = labels(&T).into_iter().map(|(_, N)| N).collect();
		assert!(Before.contains(&"a".to_string()));
		let Parent = Path::new(r"C:\Users\ali");
		assert!(T.apply_changes(Parent, vec![Change { name: "Yeni".into(), item: Some(item("Yeni")) }]));
		assert!(labels(&T).iter().any(|(_, N)| N == "Yeni"));
		assert!(T.apply_changes(Parent, vec![Change { name: "dir2".into(), item: None }, Change { name: "iki".into(), item: Some(item("iki")) }]));
		let L: Vec<String> = labels(&T).into_iter().map(|(_, N)| N).collect();
		assert!(!L.contains(&"dir2".to_string()) && L.contains(&"iki".to_string()));
		assert!(T.nodes[Docs as usize].expanded);
		assert!(T.apply_changes(Parent, vec![Change { name: "documents".into(), item: None }]));
		assert!(!labels(&T).iter().any(|(_, N)| N == "Documents" || N == "a"));
		assert!(!T.live(Docs));
		assert!(!T.index.contains_key(&norm(Path::new(r"C:\Users\ali\Documents"))));
		assert!(!T.apply_changes(Parent, vec![Change { name: "x.txt".into(), item: None }]));
		assert!(!T.apply_changes(Path::new(r"C:\Windows"), vec![Change { name: "q".into(), item: Some(item("q")) }]));
		assert!(T.apply_changes(Parent, vec![Change { name: "downloads".into(), item: Some(item("DOWNLOADS")) }]));
		assert!(labels(&T).iter().any(|(_, N)| N == "DOWNLOADS"));
		assert_eq!(T.path_of(id_of(&T, r"C:\Users\ali\downloads")), Some(Path::new(r"C:\Users\ali\DOWNLOADS")));

	}

	#[test]
	fn a_listing_again_keeps_what_was_open_and_drops_what_is_gone() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Users\ali\Documents\a", 0);
		let Docs = id_of(&T, r"C:\Users\ali\Documents");
		let Req = T.rescan(Path::new(r"C:\Users\ali")).remove(0);
		T.apply_listing(&Req, Ok(items(&["documents", "yeni"])), 5);
		assert!(T.live(Docs), "same folder, same node");
		assert!(T.nodes[Docs as usize].expanded);
		let L: Vec<String> = labels(&T).into_iter().map(|(_, N)| N).collect();
		assert!(L.contains(&"yeni".to_string()) && !L.contains(&"Downloads".to_string()));
		let N = id_of(&T, r"C:\Users\ali\yeni");
		let R1 = T.toggle(N, 6).remove(0);
		assert!(!T.apply_changes(Path::new(r"C:\Users\ali\yeni"), vec![Change { name: "k".into(), item: Some(item("k")) }]));
		let More = T.apply_listing(&R1, Ok(items(&[])), 7);
		assert_eq!(More.len(), 1);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn only_open_nodes_are_watched_the_open_folders_branch_first_and_never_more_than_the_cap() {

		let mut T = tree();
		assert!(T.watch_set().is_empty(), "nothing open, nothing watched");
		follow_all(&mut T, r"C:\Users\ali\Documents", 0);
		let Set = T.watch_set();
		assert_eq!(Set, [PathBuf::from(r"C:\Users\ali")], "only the profile folder is open (Documents is the open folder, not opened)");
		let Docs = id_of(&T, r"C:\Users\ali\Documents");
		let Rq = T.toggle(Docs, 5).remove(0);
		answer(&mut T, &Rq, &disk(), 5);
		assert_eq!(T.watch_set(), [PathBuf::from(r"C:\Users\ali\Documents"), PathBuf::from(r"C:\Users\ali")]);
		let Ali = id_of(&T, r"C:\Users\ali");
		T.toggle(Ali, 6);
		assert!(T.watch_set().is_empty());
		T.toggle(Ali, 7);
		assert_eq!(T.watch_set().len(), 2);
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 8).remove(0);
		answer(&mut T, &R, &disk(), 8);
		let Users = id_of(&T, r"C:\Users");
		let R = T.toggle(Users, 9).remove(0);
		answer(&mut T, &R, &disk(), 9);
		let SecondAli = T.index[&norm(Path::new(r"C:\Users\ali"))][1];
		let R = T.toggle(SecondAli, 10).remove(0);
		answer(&mut T, &R, &disk(), 10);
		let W = T.watch_set();
		assert_eq!(W.iter().filter(|p| p.as_path() == Path::new(r"C:\Users\ali")).count(), 1);
		assert_eq!(W.len(), 4, "C:\\, Users, ali and Documents: {W:?}");
		assert!(T.apply_changes(Path::new(r"C:\Users\ali"), vec![Change { name: "Yeni".into(), item: Some(item("Yeni")) }]));
		assert_eq!(labels(&T).iter().filter(|(_, N)| N == "Yeni").count(), 2);
		let mut Many = NavTree::new();
		Many.set_roots(vec![root(r"C:\", "C", RootKind::Fixed)], 0);
		let C = id_of(&Many, r"C:\");
		let R = Many.toggle(C, 0).remove(0);
		let Names: Vec<String> = (0..100).map(|I| format!("f{I}")).collect();
		Many.apply_listing(&R, Ok(Names.iter().map(|N| item(N)).collect()), 0);
		for (I, N) in Names.iter().enumerate() {
			let Id = id_of(&Many, &format!(r"C:\{N}"));
			let Rq = Many.toggle(Id, I as u64 + 1).remove(0);
			Many.apply_listing(&Rq, Ok(items(&["k"])), 0);
		}
		let W = Many.watch_set();
		assert_eq!(W.len(), MAX_WATCHES);
		assert_eq!(W[0], PathBuf::from(r"C:\f99"), "the newest first");

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn reopening_a_branch_lists_it_and_the_open_folders_below_it_again() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Windows\System32", 0);
		let Win = id_of(&T, r"C:\Windows");
		let C = id_of(&T, r"C:\");
		T.toggle(C, 2);
		let Reqs = T.toggle(C, 3);
		let Paths: Vec<PathBuf> = Reqs.iter().map(|R| R.path.clone()).collect();
		assert!(Paths.contains(&PathBuf::from(r"C:\")), "{Paths:?}");
		assert!(Paths.contains(&PathBuf::from(r"C:\Windows")), "{Paths:?}");
		assert!(T.nodes[Win as usize].expanded);
		assert!(labels(&T).iter().any(|(_, n)| n == "System32"));
		assert!(!T.any_loading());

	}

	#[test]
	fn with_the_follow_setting_off_the_open_folder_is_marked_only_when_its_row_is_there() {

		let mut T = tree();
		assert!(T.follow(Some(Path::new(r"C:\Users\ali\Documents")), 0, false).is_empty());
		assert!(!T.marked_row().unwrap().1, "the closest open folder above carries the mark");
		assert!(T.take_scroll_target().is_none());
		assert_eq!(T.rows().len(), 3);
		let Ali = id_of(&T, r"C:\Users\ali");
		let R = T.toggle(Ali, 1).remove(0);
		answer(&mut T, &R, &disk(), 1);
		assert!(T.follow(Some(Path::new(r"C:\Users\ali\Documents")), 2, false).is_empty());
		let (Row, Exact) = T.marked_row().unwrap();
		assert!(Exact);
		assert_eq!(T.info(&T.rows()[Row], 0).label, "Documents");
		assert!(T.take_scroll_target().is_none());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_click_selects_that_very_row_even_when_the_folder_stands_in_the_tree_twice() {

		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		answer(&mut T, &R, &disk(), 0);
		let Users = id_of(&T, r"C:\Users");
		let R = T.toggle(Users, 1).remove(0);
		answer(&mut T, &R, &disk(), 1);
		let UnderDrive = T.index[&norm(Path::new(r"C:\Users\ali"))][1];
		T.select_node(UnderDrive);
		assert!(T.is_marked(Path::new(r"c:\users\ali\")));
		assert_eq!(T.selected_id(), Some(UnderDrive));
		let (Row, Exact) = T.marked_row().unwrap();
		assert!(Exact);
		assert_eq!(T.rows()[Row].id, UnderDrive);
		assert!(T.take_scroll_target().is_none(), "no jump to the other copy");
		assert!(!T.is_marked(Path::new(r"C:\Users")));

	}

	#[test]
	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn the_star_opens_the_folders_below_as_they_are_listed() {

		let mut T = tree();
		let D = disk();
		T.key(TreeKey::Down, 0);
		T.key(TreeKey::Down, 0);
		let K = T.key(TreeKey::OpenAll, 1);
		assert_eq!(K.loads.len(), 1, "the row's own folder is read first");
		let mut Pending = K.loads;
		let mut Answered = 0;
		while let Some(Req) = Pending.pop() {
			Answered += 1;
			assert!(Answered < 200, "it ends");
			Pending.extend(answer(&mut T, &Req, &D, 2));
		}
		let Open = T.nodes.iter().filter(|N| N.live && N.expanded).count();
		assert!(Open > 2, "more than the row's own folder opened: {Open}");
		let Waiting: Vec<_> = T.nodes.iter().filter(|N| N.live && N.open_below > 0).map(|N| (N.path.clone(), N.open_below, N.expanded)).collect();
		assert!(Waiting.is_empty(), "nothing is left waiting: {Waiting:?}");

	}

	#[test]
	fn plus_opens_and_minus_closes_where_the_cursor_is() {

		let mut T = tree();
		let D = disk();
		T.key(TreeKey::Down, 0);
		T.key(TreeKey::Down, 0);
		assert!(!T.key(TreeKey::Close, 1).changed, "minus on a closed folder does nothing");
		let K = T.key(TreeKey::Open, 1);
		assert_eq!((K.loads.len(), K.cursor_row), (1, Some(1)));
		answer(&mut T, &K.loads[0], &D, 2);
		let OpenRows = T.rows().len();
		let K = T.key(TreeKey::Open, 3);
		assert!(!K.changed && K.cursor_row.is_none(), "plus on an open folder does nothing: it does not go to the first child");
		let K = T.key(TreeKey::Close, 4);
		assert_eq!((K.changed, K.cursor_row), (true, Some(1)));
		assert!(T.rows().len() < OpenRows);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn the_keyboard_walks_opens_closes_and_navigates() {

		let mut T = tree();
		let D = disk();
		let K = T.key(TreeKey::Down, 0);
		assert_eq!(K.cursor_row, Some(0));
		T.key(TreeKey::Down, 0);
		let K = T.key(TreeKey::Right, 1);
		assert_eq!(K.loads.len(), 1);
		assert_eq!(K.loads[0].path, PathBuf::from(r"C:\"));
		assert!(T.key(TreeKey::Right, 1).cursor_row.is_none());
		answer(&mut T, &K.loads[0], &D, 2);
		let K = T.key(TreeKey::Right, 3);
		assert_eq!(K.cursor_row, Some(2));
		assert_eq!(T.info(&T.rows()[2], 0).label, "Program Files");
		let K = T.key(TreeKey::Left, 3);
		assert_eq!(K.cursor_row, Some(1));
		let K = T.key(TreeKey::Left, 4);
		assert!(K.changed);
		assert_eq!(T.rows().len(), 3);
		assert!(T.nodes[id_of(&T, r"C:\") as usize].user_collapsed_ms.is_some());
		let K = T.key(TreeKey::Enter, 5);
		assert_eq!(K.navigate.map(|(_, p)| p), Some(PathBuf::from(r"C:\")));
		assert_eq!(T.key(TreeKey::Up, 5).cursor_row, Some(0));
		assert_eq!(T.key(TreeKey::Up, 5).cursor_row, None);
		assert_eq!(T.key(TreeKey::End, 5).cursor_row, Some(2));
		assert_eq!(T.key(TreeKey::Down, 5).cursor_row, None);
		assert_eq!(T.key(TreeKey::Home, 5).cursor_row, Some(0));
		let mut T = tree();
		follow_all(&mut T, r"C:\Windows\System32", 0);
		let Sys = id_of(&T, r"C:\Windows\System32");
		T.set_cursor(Sys);
		T.toggle(id_of(&T, r"C:\"), 9);
		assert_eq!(T.cursor_row(), Some(1));

	}

	#[test]
	fn the_cursor_skips_error_rows_and_starts_at_the_open_folder() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Windows", 0);
		let K = T.key(TreeKey::Down, 0);
		let Row = K.cursor_row.unwrap();
		assert!(Row > T.marked_row().unwrap().0);
		let mut T = tree();
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		T.apply_listing(&R, Err(ListFailure::Other("x".into())), 0);
		T.set_cursor(C);
		let K = T.key(TreeKey::Down, 0);
		assert_eq!(T.rows()[K.cursor_row.unwrap()].kind, RowKind::Node);
		assert_eq!(T.info(&T.rows()[K.cursor_row.unwrap()], 0).label, "Veri (D:)");

	}

	#[test]
	fn a_drive_that_goes_away_takes_its_branch_and_one_that_stays_keeps_its_state() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Windows", 0);
		let Keep = id_of(&T, r"C:\");
		T.set_roots(vec![root(r"C:\Users\ali", "ali", RootKind::Profile), root(r"C:\", "Yerel Disk (C:)", RootKind::Fixed)], 5);
		assert_eq!(T.root_count(), 2);
		assert!(T.live(Keep) && T.nodes[Keep as usize].expanded);
		assert!(!labels(&T).iter().any(|(_, n)| n == "Veri (D:)"));
		T.set_roots(vec![root(r"C:\Users\ali", "ali", RootKind::Profile)], 6);
		assert!(!T.live(Keep));
		assert_eq!(labels(&T), vec![(0, "ali".to_string())]);

	}

	#[test]
	fn thousands_of_rows_stay_cheap_to_rebuild() {

		let mut T = NavTree::new();
		T.set_roots(vec![root(r"C:\", "C", RootKind::Fixed)], 0);
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		let Names: Vec<String> = (0..20_000).map(|I| format!("klasör {I}")).collect();
		let Start = std::time::Instant::now();
		T.apply_listing(&R, Ok(Names.iter().map(|N| item(N)).collect()), 0);
		let Took = Start.elapsed();
		assert_eq!(T.rows().len(), 20_001);
		assert_eq!(T.info(&T.rows()[1], 0).label, "klasör 0");
		assert_eq!(T.info(&T.rows()[20_000], 0).label, "klasör 19999");
		assert!(Took < std::time::Duration::from_secs(2), "{Took:?}");

	}

	#[test]
	fn a_change_that_comes_while_a_quiet_relist_is_on_its_way_is_not_taken_away_again() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Users\ali\Documents", 0);
		let Ali = id_of(&T, r"C:\Users\ali");
		T.toggle(Ali, 1);
		let Relist = T.toggle(Ali, 2).into_iter().find(|R| R.path == Path::new(r"C:\Users\ali")).expect("the node is listed again, quietly");
		assert!(T.apply_changes(Path::new(r"C:\Users\ali"), vec![Change { name: "Yeni".into(), item: Some(item("Yeni")) }]));
		assert!(labels(&T).iter().any(|(_, n)| n == "Yeni"));
		let More = T.apply_listing(&Relist, Ok(items(&["Documents", "Downloads", "dir10", "dir2"])), 3);
		assert_eq!(More.len(), 1, "listed once more after it");
		T.apply_listing(&More[0], Ok(items(&["Documents", "Downloads", "dir10", "dir2", "Yeni"])), 4);
		assert!(labels(&T).iter().any(|(_, n)| n == "Yeni"), "the new folder is there");
		let Quiet = T.rescan(Path::new(r"C:\Users\ali")).remove(0);
		assert!(T.apply_listing(&Quiet, Ok(items(&["Documents", "Yeni"])), 5).is_empty());

	}

	#[test]
	fn reports_that_come_while_a_folder_is_being_listed_ask_for_one_more_listing_not_one_each() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Users\ali\Documents", 0);
		let Ali = Path::new(r"C:\Users\ali");
		let First = T.rescan(Ali).remove(0);
		assert!(T.rescan(Ali).is_empty(), "one listing at a time");
		assert!(T.rescan(Ali).is_empty());
		let More = T.apply_listing(&First, Ok(items(&["Documents"])), 5);
		assert_eq!(More.len(), 1, "one more, for all the reports");
		assert!(T.apply_listing(&More[0], Ok(items(&["Documents"])), 6).is_empty());
		let Fail = T.rescan(Ali).remove(0);
		assert!(T.rescan(Ali).is_empty());
		assert!(T.apply_listing(&Fail, Err(ListFailure::Other("x".into())), 7).is_empty());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn closed_branches_are_freed_above_the_budget_but_never_the_open_folders_branch() {

		let mut T = NavTree::new();
		T.budget_override = Some(20);
		T.set_roots(vec![root(r"C:\", "C", RootKind::Fixed)], 0);
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		let Folders: Vec<String> = (0..10).map(|I| format!("f{I}")).collect();
		T.apply_listing(&R, Ok(Folders.iter().map(|N| item(N)).collect()), 0);
		for N in &Folders {
			let Id = id_of(&T, &format!(r"C:\{N}"));
			let Rq = T.toggle(Id, 1).remove(0);
			T.apply_listing(&Rq, Ok(items(&["k0", "k1", "k2", "k3", "k4"])), 1);
		}
		let Live = |T: &NavTree| T.nodes.len() - T.free.len();
		assert_eq!(Live(&T), 1 + 10 + 50);
		assert!(T.follow(Some(Path::new(r"C:\f3\k1")), 2, true).is_empty());
		for (I, N) in Folders.iter().enumerate() {
			T.toggle(id_of(&T, &format!(r"C:\{N}")), 100 + I as u64);
		}
		let F3 = id_of(&T, r"C:\f3");
		assert_eq!(T.nodes[F3 as usize].children.len(), 5, "the open folder's branch is kept");
		assert_eq!(Live(&T), 1 + 10 + 5);
		let F5 = id_of(&T, r"C:\f5");
		assert!(T.nodes[F5 as usize].children.is_empty() && T.can_expand(F5), "a freed branch still shows its chevron");
		assert!(T.marked_row().is_some());
		let Again = T.toggle(F5, 200);
		assert_eq!(Again.len(), 1);
		assert!(T.info(&T.rows().iter().copied().find(|R| R.id == F5).unwrap(), 200).loading);
		T.apply_listing(&Again[0], Ok(items(&["k0"])), 201);
		assert_eq!(T.nodes[F5 as usize].children.len(), 1);
		let mut Small = tree();
		follow_all(&mut Small, r"C:\Windows\System32", 0);
		let Win = id_of(&Small, r"C:\Windows");
		Small.toggle(Win, 5);
		assert!(!Small.nodes[Win as usize].children.is_empty());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_case_only_rename_gives_what_is_open_below_it_the_new_spelling() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Users\ali\Documents\a", 0);
		let A = id_of(&T, r"C:\Users\ali\Documents\a");
		assert!(T.apply_changes(Path::new(r"C:\Users\ali"), vec![Change { name: "documents".into(), item: Some(item("DOCUMENTS")) }]));
		assert_eq!(T.path_of(A), Some(Path::new(r"C:\Users\ali\DOCUMENTS\a")));
		assert!(T.nodes[id_of(&T, r"C:\Users\ali\Documents") as usize].expanded, "still open");
		assert!(T.marked_row().unwrap().1, "still the open folder");

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_link_that_leads_back_up_cannot_make_the_walk_or_the_watches_loop() {

		let mut T = NavTree::new();
		T.set_roots(vec![root(r"C:\", "C", RootKind::Fixed)], 0);
		let Lister = |P: &Path| -> Vec<DirItem> {
			match norm(P).as_str() {
				r"c:\" => items(&["a"]),
				r"c:\a\loop\loop\loop" => items(&["x"]),
				_ => items(&["loop"]),
			}
		};
		let mut Todo = T.follow(Some(Path::new(r"C:\a\loop\loop\loop\x")), 0, true);
		let mut Guard = 0;
		while let Some(R) = Todo.pop() {
			let L = Lister(&R.path);
			Todo.extend(T.apply_listing(&R, Ok(L), 0));
			Guard += 1;
			assert!(Guard < 20, "the walk stops");
		}
		let (Row, Exact) = T.marked_row().unwrap();
		assert!(Exact);
		assert_eq!(T.rows()[Row].depth, 5);
		assert_eq!(T.watch_set().len(), 5, "every level is a folder of its own: C:\\, a, and three loops");

	}

	#[test]
	fn a_root_that_stays_takes_the_new_label_and_kind() {

		let mut T = tree();
		T.set_roots(vec![root(r"C:\Users\ali", "ali", RootKind::Profile), root(r"C:\", "Sistem (C:)", RootKind::Removable)], 1);
		let Rows = T.rows().to_vec();
		assert_eq!(T.info(&Rows[1], 1).label, "Sistem (C:)");
		assert_eq!(T.info(&Rows[1], 1).root, Some(RootKind::Removable));
		assert_eq!(Rows.len(), 2);

	}

	#[test]
	fn the_row_of_a_node_is_found_without_a_scan_and_never_wrongly() {

		let mut T = tree();
		follow_all(&mut T, r"C:\Users\ali\Documents\a", 0);
		for (I, R) in T.rows().to_vec().iter().enumerate() {
			assert_eq!(T.row_index(R.id), Some(I));
		}
		let B = id_of(&T, r"C:\Users\ali\Documents\b");
		let Docs = id_of(&T, r"C:\Users\ali\Documents");
		assert!(T.row_index(B).is_some());
		T.toggle(Docs, 9);
		assert_eq!(T.row_index(B), None);
		T.toggle(Docs, 10);
		T.apply_changes(Path::new(r"C:\Users\ali\Documents"), vec![Change { name: "b".into(), item: None }]);
		assert_eq!(T.row_index(B), None, "freed");
		assert_eq!(T.row_index(10_000), None);

	}

	#[test]
	fn the_rows_that_are_built_follow_the_scroll_position() {

		assert_eq!(visible_range(1000, 0., 0., 30., 6, 40), (0, 40));
		assert_eq!(visible_range(10, 0., 0., 30., 6, 40), (0, 10));
		assert_eq!(visible_range(1000, 3000., 300., 30., 6, 40), (94, 116));
		assert_eq!(visible_range(1000, -50., 300., 30., 6, 40), (0, 15));
		assert_eq!(visible_range(10, 5000., 300., 30., 6, 40), (10, 10));
		assert_eq!(visible_range(1000, 29_800., 300., 30., 6, 40), (987, 1000));

	}

	#[test]
	fn the_scroll_goal_shows_the_row_with_the_least_movement_or_puts_it_in_the_upper_third() {

		assert_eq!(scroll_goal(100., 300., 150., 30., true), 100.);
		assert_eq!(scroll_goal(100., 300., 1000., 30., true), 900.);
		assert_eq!(scroll_goal(500., 300., 10., 30., true), 0.);
		assert_eq!(scroll_goal(0., 300., 280., 30., true), 180., "too close to the lower edge");
		assert_eq!(scroll_goal(100., 300., 150., 30., false), 100.);
		assert_eq!(scroll_goal(100., 300., 90., 30., false), 86.);
		assert_eq!(scroll_goal(100., 300., 390., 30., false), 124.);
		assert_eq!(scroll_goal(100., 300., 2., 30., false), 0.);

	}

	#[test]
	fn freed_nodes_release_their_heap_buffers_and_reuse_cleanly() {

		let mut T = NavTree::new();
		T.budget_override = Some(10);
		T.set_roots(vec![root(r"C:\", "C", RootKind::Fixed)], 0);
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		let Folders: Vec<String> = (0..5).map(|I| format!("f{I}")).collect();
		T.apply_listing(&R, Ok(Folders.iter().map(|N| item(N)).collect()), 0);
		for N in &Folders {
			let Id = id_of(&T, &format!(r"C:\{N}"));
			let Rq = T.toggle(Id, 1).remove(0);
			let Subs: Vec<DirItem> = (0..5)
				.map(|J| {
					let mut It = item(&format!("child_{J}"));
					It.label = Some(format!("Localized Child {J}"));
					It
				})
				.collect();
			T.apply_listing(&Rq, Ok(Subs), 1);
		}
		let Failing = id_of(&T, r"C:\f0\child_0");
		let Fr = T.toggle(Failing, 2).remove(0);
		T.apply_listing(&Fr, Err(ListFailure::Other("Access denied".into())), 3);

		assert!(T.collapse_all(10));
		assert!(!T.free.is_empty(), "trim freed slots above the budget");
		for N in &T.nodes {
			if !N.live {
				assert_eq!(N.path.capacity(), 0);
				assert_eq!(N.name.capacity(), 0);
				assert!(N.label.is_none());
				assert_eq!(N.load, Load::Unloaded);
				assert_eq!(N.key.capacity(), 0);
				assert_eq!(N.children.capacity(), 0);
			}
		}

		let SlabBefore = T.nodes.len();
		let Rc = T.toggle(C, 20).remove(0);
		T.apply_listing(&Rc, Ok(items(&["fresh0", "fresh1"])), 21);
		assert_eq!(T.nodes.len(), SlabBefore);
		let Shown: Vec<String> = labels(&T).into_iter().filter(|(D, _)| *D == 1).map(|(_, N)| N).collect();
		assert_eq!(Shown, ["fresh0", "fresh1"]);

	}

	#[test]
	fn bulk_and_interleaved_changes_keep_exact_order_and_handle_slot_reuse() {

		let mut T = NavTree::new();
		T.set_roots(vec![root(r"C:\", "C", RootKind::Fixed)], 0);
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		let Init: Vec<DirItem> = (0..20).map(|I| item(&format!("d{I:02}"))).collect();
		T.apply_listing(&R, Ok(Init), 1);
		let BulkRemove: Vec<Change> = (0..20).step_by(2).map(|I| Change { name: format!("d{I:02}"), item: None }).collect();
		assert!(T.apply_changes(Path::new(r"C:\"), BulkRemove));
		let Remaining: Vec<String> = labels(&T).into_iter().filter(|(D, _)| *D == 1).map(|(_, N)| N).collect();
		let Expected: Vec<String> = (1..20).step_by(2).map(|I| format!("d{I:02}")).collect();
		assert_eq!(Remaining, Expected);
		assert_eq!(T.nodes[C as usize].children.len(), 10);
		for N in &T.nodes {
			if !N.live {
				assert_eq!(N.path.capacity(), 0);
				assert_eq!(N.name.capacity(), 0);
			}
		}

		let mut T = NavTree::new();
		T.set_roots(vec![root(r"C:\", "C", RootKind::Fixed)], 0);
		let C = id_of(&T, r"C:\");
		let R = T.toggle(C, 0).remove(0);
		T.apply_listing(&R, Ok(items(&["a", "b", "c", "d", "e"])), 1);
		assert!(T.free.is_empty());
		let BId = id_of(&T, r"C:\b");
		let Batch = vec![
			Change { name: "b".into(), item: None },
			Change { name: "b_new".into(), item: Some(item("b_new")) },
			Change { name: "c".into(), item: None },
			Change { name: "c".into(), item: Some(item("c")) },
			Change { name: "temp".into(), item: Some(item("temp")) },
			Change { name: "temp".into(), item: None },
			Change { name: "d".into(), item: Some(item("D")) },
			Change { name: "d".into(), item: None },
			Change { name: "a".into(), item: None },
			Change { name: "a".into(), item: Some(item("a")) },
			Change { name: "a".into(), item: None },
			Change { name: "e".into(), item: Some(item("E")) },
		];
		assert!(T.apply_changes(Path::new(r"C:\"), Batch));
		assert_eq!(id_of(&T, r"C:\b_new"), BId, "slot from removed sibling was reused in the same batch");
		let Kids = &T.nodes[C as usize].children;
		let Uniq: HashSet<NodeId> = Kids.iter().copied().collect();
		assert_eq!(Kids.len(), 3);
		assert_eq!(Uniq.len(), 3, "no duplicate child ids after slot reuse");
		let Shown: Vec<String> = labels(&T).into_iter().filter(|(D, _)| *D == 1).map(|(_, N)| N).collect();
		assert_eq!(Shown, ["b_new", "c", "E"]);

		let Cid = id_of(&T, r"C:\c");
		let Rc = T.toggle(Cid, 2).remove(0);
		T.apply_listing(&Rc, Ok(items(&["sub1", "sub2"])), 3);
		assert!(T.apply_changes(
			Path::new(r"C:\"),
			vec![Change { name: "c".into(), item: None }, Change { name: "z_new".into(), item: Some(item("z_new")) }],
		));
		assert!(!T.live(Cid));
		let Kids = &T.nodes[C as usize].children;
		let Uniq: HashSet<NodeId> = Kids.iter().copied().collect();
		assert_eq!(Kids.len(), 3);
		assert_eq!(Uniq.len(), 3);
		let Shown: Vec<String> = labels(&T).into_iter().filter(|(D, _)| *D == 1).map(|(_, N)| N).collect();
		assert_eq!(Shown, ["b_new", "E", "z_new"]);

	}
}
