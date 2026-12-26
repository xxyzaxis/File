use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use super::layout::Rect;
use super::model::{DockApp, IconSource, Launch, PinnedApp, looks_packaged};
use super::ownpins::{OwnPin, PinFile};
use super::startpins::Pin;
use crate::apps::App;

pub fn drag_distance() -> (i32, i32) {

	use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG};
	let (X, Y) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
	(X.max(1), Y.max(1))

}

pub fn moved_enough(Dx: f32, Dy: f32, Limit: (f32, f32)) -> bool {
	Dx.abs() > Limit.0 || Dy.abs() > Limit.1
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LostPointer {
	looks: u8,
}

impl LostPointer {
	pub const LOOKS: u8 = 3;
	pub const QUIET_MS: u64 = 400;

	pub fn look(&mut self, Down: bool, QuietMs: u64) -> bool {

		if Down || QuietMs < Self::QUIET_MS {
			self.looks = 0;
			return false;
		}
		self.looks = self.looks.saturating_add(1);
		self.looks >= Self::LOOKS

	}
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ClickGate {
	silenced: bool,
}

impl ClickGate {
	pub fn drag_ended(&mut self) {
		self.silenced = true;
	}

	pub fn pressed(&mut self) {
		self.silenced = false;
	}

	pub fn allow(&mut self) -> bool {
		!std::mem::take(&mut self.silenced)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
	Pinned,
	Listed,
	Recommended,
	Folder,
	FolderApp,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
	pub origin: (f32, f32),
	pub cell: (f32, f32),
	pub cols: usize,
	pub rows: usize,
	pub first: usize,
	pub count: usize,
}

impl Grid {
	pub fn slot_at(&self, P: (f32, f32)) -> Option<usize> {

		if self.count == 0 || self.cols == 0 || self.cell.0 <= 0.0 || self.cell.1 <= 0.0 {
			return None;
		}
		let (X, Y) = (P.0 - self.origin.0, P.1 - self.origin.1);
		if X < 0.0 || Y < 0.0 || X >= self.cell.0 * self.cols as f32 || Y >= self.cell.1 * self.rows as f32 {
			return None;
		}
		let (Col, row) = ((X / self.cell.0) as usize, (Y / self.cell.1) as usize);
		Some(self.first + (row * self.cols + Col).min(self.count - 1))

	}

	pub fn middle_at(&self, P: (f32, f32)) -> Option<usize> {

		if self.count == 0 || self.cols == 0 || self.cell.0 <= 0.0 || self.cell.1 <= 0.0 {
			return None;
		}
		let (X, Y) = (P.0 - self.origin.0, P.1 - self.origin.1);
		if X < 0.0 || Y < 0.0 {
			return None;
		}
		let (Col, row) = ((X / self.cell.0) as usize, (Y / self.cell.1) as usize);
		let (Fx, Fy) = (X / self.cell.0 - Col as f32, Y / self.cell.1 - row as f32);
		let Cell = row * self.cols + Col;
		(Col < self.cols && row < self.rows && Cell < self.count && (0.22..=0.78).contains(&Fx) && (0.06..=0.66).contains(&Fy)).then_some(self.first + Cell)

	}

	pub fn cell_of(&self, Local: usize) -> (f32, f32) {

		let Cols = self.cols.max(1);
		((Local % Cols) as f32, (Local / Cols) as f32)

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
	Grid(usize),
	Panel,
	Island,
	LeftIsland,
	Outside,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene {
	pub viewport: (f32, f32),
	pub grid: Option<Grid>,
	pub island: Option<Rect>,
	pub left: Option<Rect>,
}

pub fn where_is(Panel: (f32, f32), Screen: (i32, i32), Scene: &Scene) -> Where {

	let Inside = Panel.0 >= 0.0 && Panel.1 >= 0.0 && Panel.0 < Scene.viewport.0 && Panel.1 < Scene.viewport.1;
	if Inside {
		return Scene.grid.and_then(|G| G.slot_at(Panel)).map_or(Where::Panel, Where::Grid);
	}
	if Scene.island.is_some_and(|R| R.contains(Screen.0, Screen.1)) {
		return Where::Island;
	}
	if Scene.left.is_some_and(|R| R.contains(Screen.0, Screen.1)) {
		return Where::LeftIsland;
	}
	Where::Outside

}

pub fn where_in_folder(Panel: (f32, f32), Card: (f32, f32, f32, f32), Grid: Option<Grid>) -> Where {

	if let Some(Slot) = Grid.and_then(|G| G.slot_at(Panel)) {
		return Where::Grid(Slot);
	}
	let InCard = Panel.0 >= Card.0 && Panel.1 >= Card.1 && Panel.0 < Card.0 + Card.2 && Panel.1 < Card.1 + Card.3;
	if InCard { Where::Panel } else { Where::Outside }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drop {
	Reorder { to: usize },
	TakeOutOfFolder,
	PinToDock,
	PinToLeft,
	HandToSystem,
	Nothing,
	NotAllowed,
}

pub fn drop_for(Item: Item, At: Where, From: Option<usize>, SystemOk: bool) -> Drop {
	match (Item, At) {
		(Item::Recommended, _) => Drop::HandToSystem,
		(Item::Pinned | Item::Folder, Where::Grid(Slot)) => if From == Some(Slot) { Drop::Nothing } else { Drop::Reorder { to: Slot } },
		(Item::FolderApp, Where::Grid(Slot)) => if From == Some(Slot) { Drop::Nothing } else { Drop::Reorder { to: Slot } },
		(Item::FolderApp, Where::Panel) => Drop::Nothing,
		(Item::FolderApp, Where::Island | Where::LeftIsland | Where::Outside) => Drop::TakeOutOfFolder,
		(Item::Folder, Where::Island | Where::LeftIsland | Where::Outside) => Drop::NotAllowed,
		(Item::Listed, Where::Grid(_)) | (_, Where::Panel) => Drop::Nothing,
		(_, Where::Island) => Drop::PinToDock,
		(_, Where::LeftIsland) => Drop::PinToLeft,
		(_, Where::Outside) => if SystemOk { Drop::HandToSystem } else { Drop::NotAllowed },
	}
}

pub fn dropped_on_island(At: Option<(i32, i32)>, Island: Option<Rect>) -> bool {
	At.zip(Island).is_some_and(|((X, Y), R)| R.contains(X, Y))
}

pub fn is_island_window(WindowAt: Option<isize>, Island: Option<isize>) -> bool {
	matches!((WindowAt, Island), (Some(w), Some(i)) if w == i)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feedback {
	Plain,
	DockTakes,
	NotAllowed,
}

pub fn feedback(Item: Item, At: Where, From: Option<usize>, SystemOk: bool) -> Feedback {
	match drop_for(Item, At, From, SystemOk) {
		Drop::PinToDock => Feedback::DockTakes,
		Drop::NotAllowed => Feedback::NotAllowed,
		_ => Feedback::Plain,
	}
}

pub fn move_to(Len: usize, From: usize, To: usize) -> Vec<usize> {

	let mut Order: Vec<usize> = (0..Len).collect();
	if Len == 0 || From >= Len {
		return Order;
	}
	let To = To.min(Len - 1);
	let Tile = Order.remove(From);
	Order.insert(To, Tile);
	Order

}

pub fn cells_while_held(Len: usize, From: usize, Over: Option<usize>) -> Vec<usize> {

	let Order = match Over {
		Some(To) => move_to(Len, From, To),
		None => (0..Len).collect(),
	};
	let mut Cells = vec![0; Len];
	for (Cell, &Tile) in Order.iter().enumerate() {
		Cells[Tile] = Cell;
	}
	Cells

}

pub fn tile_in_cell(Len: usize, From: usize, Over: Option<usize>, Cell: usize) -> Option<usize> {
	cells_while_held(Len, From, Over).iter().position(|&c| c == Cell).filter(|&T| T != From)
}

pub fn local_slot(Slot: usize, First: usize, Count: usize) -> Option<usize> {
	Slot.checked_sub(First).filter(|L| *L < Count)
}

pub fn clamped_local_slot(Slot: usize, First: usize, Count: usize) -> usize {
	Slot.saturating_sub(First).min(Count.saturating_sub(1))
}

pub fn shown_in(file: &super::startpins::PinFile, Apps: &[App]) -> Vec<usize> {
	shown_positions(&file.pins, |P| Apps.iter().any(|a| super::startpins::same_id(&a.id, &P.id)))
}

pub fn shown_positions(Pins: &[Pin], Installed: impl Fn(&Pin) -> bool) -> Vec<usize> {
	Pins.iter().enumerate().filter(|(_, P)| Installed(P)).map(|(I, _)| I).collect()
}

pub fn apply_move(FileLen: usize, Shown: &[usize], From: usize, To: usize) -> Vec<usize> {

	let mut Out: Vec<usize> = (0..FileLen).collect();
	if From >= Shown.len() {
		return Out;
	}
	let Order = move_to(Shown.len(), From, To);
	for (Cell, &Tile) in Order.iter().enumerate() {
		if let (Some(&Place), Some(&Old)) = (Shown.get(Cell), Shown.get(Tile))
			&& Place < FileLen
			&& Old < FileLen
		{
			Out[Place] = Old;
		}
	}
	Out

}

pub fn tiles(Pins: &[Pin], Shown: &[usize]) -> Vec<Vec<usize>> {

	let mut Out: Vec<Vec<usize>> = Vec::new();
	let mut FolderTile: Vec<(String, usize)> = Vec::new();
	for &P in Shown {
		match Pins.get(P).and_then(|pin| pin.folder.clone()) {
			Some(Name) => match FolderTile.iter().find(|(N, _)| *N == Name) {
				Some(&(_, T)) => Out[T].push(P),
				None => {
					FolderTile.push((Name, Out.len()));
					Out.push(vec![P]);
				}
			},
			None => Out.push(vec![P]),
		}
	}
	Out

}

pub fn apply_tile_move(FileLen: usize, Tiles: &[Vec<usize>], From: usize, To: usize) -> Vec<usize> {

	let mut Out: Vec<usize> = (0..FileLen).collect();
	if From >= Tiles.len() {
		return Out;
	}
	let Order = move_to(Tiles.len(), From, To);
	let mut Places: Vec<usize> = Tiles.iter().flatten().copied().collect();
	Places.sort_unstable();
	let Members: Vec<usize> = Order.iter().flat_map(|&T| Tiles[T].iter().copied()).collect();
	for (&Place, &Old) in Places.iter().zip(&Members) {
		if Place < FileLen && Old < FileLen {
			Out[Place] = Old;
		}
	}
	Out

}

pub fn apply_folder_move(FileLen: usize, Tiles: &[Vec<usize>], FolderTile: usize, From: usize, To: usize) -> Vec<usize> {

	let Some(Members) = Tiles.get(FolderTile) else {
		return (0..FileLen).collect();
	};
	apply_move(FileLen, Members, From, To)

}

pub fn fresh_folder_name(Pins: &[Pin], Base: &str) -> String {

	let Taken = |N: &str| Pins.iter().any(|P| P.folder.as_deref() == Some(N));
	if !Taken(Base) {
		return Base.to_string();
	}
	(2..).map(|I| format!("{Base} {I}")).find(|N| !Taken(N)).unwrap_or_else(|| Base.to_string())

}

pub fn group_onto(Pins: &mut Vec<Pin>, Tiles: &[Vec<usize>], From: usize, Onto: usize, NewName: &str) -> bool {

	if From == Onto || From >= Tiles.len() || Onto >= Tiles.len() || Tiles[From].len() != 1 {
		return false;
	}
	let Target = Tiles[Onto][0];
	let Name = match Pins.get(Target).and_then(|P| P.folder.clone()) {
		Some(N) => N,
		None => {
			if let Some(P) = Pins.get_mut(Target) {
				P.folder = Some(NewName.to_string());
			}
			NewName.to_string()
		}
	};
	let Moved = Tiles[From][0];
	if let Some(P) = Pins.get_mut(Moved) {
		P.folder = Some(Name);
	}
	let Last = Tiles[Onto].iter().copied().max().unwrap_or(Target);
	move_pin_after(Pins, Moved, Last);
	true

}

fn move_pin_after(Pins: &mut Vec<Pin>, Pos: usize, After: usize) {

	if Pos >= Pins.len() || After >= Pins.len() || Pos == After {
		return;
	}
	let pin = Pins.remove(Pos);
	let At = if Pos < After { After } else { After + 1 };
	Pins.insert(At.min(Pins.len()), pin);

}

pub fn tidy_folders(Pins: &mut [Pin]) {

	let Names: Vec<Option<String>> = Pins.iter().map(|P| P.folder.clone()).collect();
	for P in Pins.iter_mut() {
		if let Some(N) = &P.folder
			&& Names.iter().filter(|M| M.as_deref() == Some(N.as_str())).count() < 2
		{
			P.folder = None;
		}
	}

}

pub fn take_out_of_folder(Pins: &mut Vec<Pin>, Pos: usize) {

	let Some(Name) = Pins.get_mut(Pos).and_then(|P| P.folder.take()) else { return };
	let Left: Vec<usize> = Pins.iter().enumerate().filter(|(_, P)| P.folder.as_deref() == Some(Name.as_str())).map(|(I, _)| I).collect();
	if let Some(&Last) = Left.last() {
		move_pin_after(Pins, Pos, Last);
	}
	tidy_folders(Pins);

}

pub fn rename_folder(Pins: &mut [Pin], Old: &str, New: &str) -> bool {

	let New = New.trim();
	if New.is_empty() || New == Old || Pins.iter().any(|P| P.folder.as_deref() == Some(New)) {
		return false;
	}
	let mut Any = false;
	for P in Pins.iter_mut().filter(|P| P.folder.as_deref() == Some(Old)) {
		P.folder = Some(New.to_string());
		Any = true;
	}
	Any

}

pub fn permuted(Pins: &[Pin], Perm: &[usize]) -> Vec<Pin> {

	let mut Seen = vec![false; Pins.len()];
	let IsOk = Perm.len() == Pins.len()
		&& Perm.iter().all(|&I| {
			let Fresh = I < Seen.len() && !Seen[I];
			if Fresh {
				Seen[I] = true;
			}
			Fresh
		});
	if !IsOk {
		return Pins.to_vec();
	}
	Perm.iter().map(|&I| Pins[I].clone()).collect()

}

pub const SLIDE_MS: u32 = 120;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slide {
	from: (f32, f32),
	to: (f32, f32),
	started_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slides {
	tiles: Vec<Slide>,
	duration_ms: u32,
}

impl Slides {
	pub fn at_rest(Cells: &[(f32, f32)], DurationMs: u32) -> Slides {
		Slides { tiles: Cells.iter().map(|&c| Slide { from: c, to: c, started_ms: 0 }).collect(), duration_ms: DurationMs }
	}

	fn pos_of(&self, S: &Slide, NowMs: u64) -> (f32, f32) {

		let Elapsed = NowMs.saturating_sub(S.started_ms) as f32;
		if self.duration_ms == 0 || Elapsed >= self.duration_ms as f32 {
			return S.to;
		}
		let T = super::spring::curve(Elapsed / self.duration_ms as f32);
		(S.from.0 + (S.to.0 - S.from.0) * T, S.from.1 + (S.to.1 - S.from.1) * T)

	}

	pub fn pos(&self, I: usize, NowMs: u64) -> (f32, f32) {
		self.tiles.get(I).map_or((0.0, 0.0), |S| self.pos_of(S, NowMs))
	}

	pub fn retarget(&mut self, Cells: &[(f32, f32)], NowMs: u64) {

		if Cells.len() != self.tiles.len() {
			*self = Slides::at_rest(Cells, self.duration_ms);
			return;
		}
		for (I, &Cell) in Cells.iter().enumerate() {
			let S = self.tiles[I];
			if S.to != Cell {
				let Here = self.pos_of(&S, NowMs);
				self.tiles[I] = Slide { from: Here, to: Cell, started_ms: NowMs };
			}
		}

	}

	pub fn settled(&self, NowMs: u64) -> bool {
		self.duration_ms == 0 || self.tiles.iter().all(|S| S.from == S.to || NowMs.saturating_sub(S.started_ms) >= self.duration_ms as u64)
	}
}

pub fn start_menu_dirs() -> Vec<PathBuf> {
	["ProgramData", "APPDATA"].iter().filter_map(std::env::var_os).map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs")).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
	pub path: PathBuf,
	pub shown: Option<String>,
}

fn fold(S: &str) -> String {
	S.trim().to_lowercase()
}

fn name_matches(Files: &[Listed], Name: &str) -> Vec<PathBuf> {

	let Want = fold(Name);
	if Want.is_empty() {
		return Vec::new();
	}
	Files
		.iter()
		.rev()
		.filter(|f| f.path.file_stem().is_some_and(|S| fold(&S.to_string_lossy()) == Want) || f.shown.as_deref().is_some_and(|N| fold(N) == Want))
		.map(|f| f.path.clone())
		.collect()

}

pub fn pick_shortcut(Files: &[Listed], Name: &str) -> Option<PathBuf> {
	name_matches(Files, Name).into_iter().next()
}

pub(crate) fn pick_confirmed(Files: &[Listed], Name: &str, Target: &Path, Args: &str, Resolve: impl Fn(&Path) -> Option<(PathBuf, String)>) -> Option<PathBuf> {

	let SameArgs = |a: &str| a.trim().eq_ignore_ascii_case(Args.trim());
	let Matches = name_matches(Files, Name);
	let Read: Vec<(PathBuf, Option<(PathBuf, String)>)> = Matches.iter().map(|P| (P.clone(), Resolve(P))).collect();
	let StartsIt = |R: &Option<(PathBuf, String)>| R.as_ref().is_some_and(|(T, _)| crate::apps_direct::same_target(T, Target));
	if let Some((P, _)) = Read.iter().find(|(_, R)| StartsIt(R) && R.as_ref().is_some_and(|(_, a)| SameArgs(a))) {
		return Some(P.clone());
	}
	if let Some((P, _)) = Read.iter().find(|(_, R)| StartsIt(R)) {
		return Some(P.clone());
	}
	let mut Exact: Vec<PathBuf> = Vec::new();
	let mut ByTarget: Vec<PathBuf> = Vec::new();
	for f in Files.iter().rev() {
		if Matches.contains(&f.path) {
			continue;
		}
		let Some((T, a)) = Resolve(&f.path) else { continue };
		if crate::apps_direct::same_target(&T, Target) {
			if SameArgs(&a) {
				Exact.push(f.path.clone());
			} else {
				ByTarget.push(f.path.clone());
			}
		}
	}
	if !Exact.is_empty() {
		let Shown = fold(Name);
		let Score = |P: &PathBuf| {
			let Stem = P.file_stem().map(|S| fold(&S.to_string_lossy())).unwrap_or_default();
			let folder = P.parent().and_then(|d| d.file_name()).map(|S| fold(&S.to_string_lossy())).unwrap_or_default();
			usize::from(!Stem.is_empty() && Shown.contains(&Stem)) + usize::from(!folder.is_empty() && Shown.contains(&folder))
		};
		let mut Best = Exact[0].clone();
		for P in &Exact[1..] {
			if Score(P) > Score(&Best) {
				Best = P.clone();
			}
		}
		return Some(Best);
	}
	(ByTarget.len() == 1).then(|| ByTarget[0].clone())

}

pub fn localized_names(Ini: &str, Resolve: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {

	let mut InSection = false;
	let mut Out = Vec::new();
	for Line in Ini.lines().map(str::trim) {
		if Line.starts_with('[') {
			InSection = Line.eq_ignore_ascii_case("[LocalizedFileNames]");
			continue;
		}
		if !InSection {
			continue;
		}
		let Some((file, Value)) = Line.split_once('=') else { continue };
		let (file, Value) = (file.trim(), Value.trim());
		if file.is_empty() || Value.is_empty() {
			continue;
		}
		let Shown = if Value.starts_with('@') { Resolve(Value) } else { Some(Value.to_string()) };
		if let Some(Shown) = Shown.filter(|S| !S.trim().is_empty()) {
			Out.push((file.to_string(), Shown));
		}
	}
	Out

}

fn ini_text(Bytes: &[u8]) -> String {

	if let [0xFF, 0xFE, rest @ ..] = Bytes {
		let Units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
		return String::from_utf16_lossy(&Units);
	}
	String::from_utf8_lossy(Bytes).into_owned()

}

fn resolve_resource(Reference: &str) -> Option<String> {

	use windows::Win32::UI::Shell::SHLoadIndirectString;
	use windows::core::PCWSTR;
	let From = crate::wide::wide(Reference);
	let mut Buf = [0u16; 260];
	unsafe { SHLoadIndirectString(PCWSTR(From.as_ptr()), &mut Buf, None).ok()? };
	Some(crate::wide::from_wide(&Buf)).filter(|S| !S.is_empty())

}

fn collect_shortcuts(dir: &Path, Depth: u32, Out: &mut Vec<Listed>) {

	let Ok(Rd) = std::fs::read_dir(dir) else { return };
	let mut Here: Vec<Listed> = Vec::new();
	for E in Rd.flatten() {
		let P = E.path();
		match E.file_type() {
			Ok(T) if T.is_dir() && Depth > 0 => collect_shortcuts(&P, Depth - 1, Out),
			Ok(T)
				if T.is_file()
					&& P.extension().is_some_and(|X| X.eq_ignore_ascii_case("lnk") || X.eq_ignore_ascii_case("url")) =>
			{
				Here.push(Listed { path: P, shown: None })
			}
			_ => {}
		}
	}
	if !Here.is_empty()
		&& let Ok(Bytes) = std::fs::read(dir.join("desktop.ini"))
	{
		let Names = localized_names(&ini_text(&Bytes), resolve_resource);
		for L in &mut Here {
			let file = L.path.file_name().map(|N| N.to_string_lossy().to_lowercase());
			L.shown = Names.iter().find(|(f, _)| Some(f.to_lowercase()) == file).map(|(_, S)| S.clone());
		}
	}
	Out.extend(Here);

}

const SHORTCUTS_KEPT: Duration = Duration::from_secs(60);

fn shortcut_files() -> Vec<Listed> {

	static CACHE: Mutex<Option<(Instant, Vec<Listed>)>> = Mutex::new(None);
	let mut c = CACHE.lock().unwrap_or_else(|P| P.into_inner());
	if let Some((At, V)) = c.as_ref()
		&& At.elapsed() < SHORTCUTS_KEPT
	{
		return V.clone();
	}
	let mut Out = Vec::new();
	for d in start_menu_dirs() {
		collect_shortcuts(&d, 4, &mut Out);
	}
	*c = Some((Instant::now(), Out.clone()));
	Out

}

pub fn shortcut_of(app: &App) -> Option<PathBuf> {

	if looks_packaged(&app.id) {
		return None;
	}
	let Files = shortcut_files();
	let Matches = name_matches(&Files, &app.name);
	if Matches.len() == 1 {
		return Matches.into_iter().next();
	}
	confirmed_shortcut(app, Files)

}

fn confirmed_shortcut(app: &App, Files: Vec<Listed>) -> Option<PathBuf> {

	let app = app.clone();
	crate::sta::call(Duration::from_secs(15), move || {
		let Parsing = app.parsing();
		let Target = super::startapps::target_of(&Parsing)?;
		let Args = crate::apps_direct::arguments_of(&Parsing).unwrap_or_default();
		pick_confirmed(&Files, &app.name, &Target, &Args, |P| crate::shortcut::resolve(P).ok().map(|I| (I.target, I.args)))
	})
	.flatten()

}

pub fn link_for(app: &App, Cache: &Path) -> Option<PathBuf> {

	if !looks_packaged(&app.id) {
		return shortcut_of(app);
	}
	let Link = Cache.join(format!("{}.lnk", link_file_name(&app.name, &app.id)));
	if Link.is_file() {
		return Some(Link);
	}
	std::fs::create_dir_all(Cache).ok()?;
	match crate::shortcut::create_for_item(&Link, &format!("shell:AppsFolder\\{}", app.id)) {
		Ok(()) => Some(Link),
		Err(E) => {
			log::warn!("start: no shortcut could be made for the packaged app {}: {E:#}", app.id);
			None
		}
	}

}

pub fn link_file_name(Name: &str, Id: &str) -> String {

	let Clean = |S: &str| S.chars().filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control()).collect::<String>().trim().trim_end_matches('.').to_string();
	let N = Clean(Name);
	if N.is_empty() { Clean(Id) } else { N }

}

pub fn drag_copy(Link: &Path, Root: &Path) -> std::io::Result<PathBuf> {

	let Name = Link.file_name().ok_or_else(|| std::io::Error::other("a shortcut with no name"))?;
	static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	let Stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
	let N = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	let dir = Root.join(format!("{Stamp:x}-{}-{N}", std::process::id()));
	std::fs::create_dir_all(&dir)?;
	let To = dir.join(Name);
	if let Err(E) = std::fs::copy(Link, &To) {
		let _ = std::fs::remove_dir(&dir);
		return Err(E);
	}
	Ok(To)

}

pub fn sweep(Root: &Path, OlderThan: Duration) -> usize {

	let Ok(Rd) = std::fs::read_dir(Root) else { return 0 };
	let mut Gone = 0;
	for E in Rd.flatten() {
		let Old = E.metadata().and_then(|M| M.modified()).ok().and_then(|T| T.elapsed().ok()).is_some_and(|Age| Age >= OlderThan);
		if Old && E.file_type().is_ok_and(|T| T.is_dir()) && std::fs::remove_dir_all(E.path()).is_ok() {
			Gone += 1;
		}
	}
	Gone

}

pub fn dock_pin_of(app: &App, Shortcut: Option<&Path>) -> Option<PinnedApp> {

	if looks_packaged(&app.id) {
		return Some(PinnedApp {
			name: app.name.clone(),
			aumid: Some(app.id.to_lowercase()),
			exe: None,
			launch: Launch::Packaged(app.id.clone()),
			icon: IconSource::Packaged(app.id.clone()),
		});
	}
	if let Some(Link) = Shortcut {
		let (Link, Name) = (Link.to_path_buf(), app.name.clone());
		if let Some(P) = crate::sta::call(Duration::from_secs(15), move || super::pins::pinned_from_shortcut(&Link, &Name)).flatten() {
			return Some(P);
		}
	}
	let Target = super::startapps::location(app).filter(|T| T.extension().is_some_and(|E| E.eq_ignore_ascii_case("exe")) && T.is_file())?;
	Some(PinnedApp {
		name: app.name.clone(),
		aumid: None,
		exe: Some(Target.to_string_lossy().to_lowercase()),
		launch: Launch::Exe { path: Target.clone(), args: String::new() },
		icon: IconSource::File(Target),
	})

}

fn as_dock_app(P: &PinnedApp) -> DockApp {
	DockApp {
		key: P.aumid.clone().or_else(|| P.exe.clone()).unwrap_or_default(),
		name: P.name.clone(),
		pinned: false,
		launch: Some(P.launch.clone()),
		icon: P.icon.clone(),
		windows: Vec::new(),
		active: false,
	}
}

fn find_on_dock(file: &PinFile, P: &PinnedApp) -> Option<(bool, usize)> {

	let app = as_dock_app(P);
	if !app.key.is_empty() {
		if let Some(I) = file.find(&app) {
			return Some((false, I));
		}
		if let Some(I) = file.find_left(&app) {
			return Some((true, I));
		}
	}
	if P.aumid.is_some()
		&& let Some(Exe) = P.exe.as_deref().filter(|E| !E.is_empty())
	{
		let Exe = Exe.to_lowercase();
		let SameExe = |pin: &OwnPin| {
			if pin.aumid.is_some() {
				return false;
			}
			match &pin.exe {
				Some(E) => E.to_lowercase() == Exe,
				None => matches!(&pin.launch, super::ownpins::LaunchRec::Exe { path, .. } if path.to_string_lossy().to_lowercase() == Exe),
			}
		};
		if let Some(I) = file.pins.iter().position(SameExe) {
			return Some((false, I));
		}
		if let Some(I) = file.left.iter().position(SameExe) {
			return Some((true, I));
		}
	}
	None

}

pub fn already_on_dock(file: &PinFile, P: &PinnedApp) -> bool {

	let app = as_dock_app(P);
	app.key.is_empty() || find_on_dock(file, P).is_some()

}

pub fn on_dock_lists(Pins: &[PinnedApp], Left: &[PinnedApp], P: &PinnedApp) -> bool {

	let file = PinFile {
		version: 1,
		seeded: true,
		pins: Pins.iter().map(OwnPin::from_pinned).collect(),
		left: Left.iter().map(OwnPin::from_pinned).collect(),
	};
	find_on_dock(&file, P).is_some()

}

pub fn remove_from_dock(file: &mut PinFile, P: &PinnedApp) -> bool {
	match find_on_dock(file, P) {
		Some((false, I)) => {
			file.pins.remove(I);
			true
		}
		Some((true, I)) => {
			file.left.remove(I);
			true
		}
		None => false,
	}
}

pub fn add_to_dock(file: &mut PinFile, P: &PinnedApp, Keep: impl FnOnce(PinnedApp) -> PinnedApp) -> bool {

	if already_on_dock(file, P) {
		return false;
	}
	file.pins.push(OwnPin::from_pinned(&Keep(P.clone())));
	true

}

pub fn copy_link_unique(From: &Path, dir: &Path) -> Option<PathBuf> {

	let Stem = From.file_stem()?.to_string_lossy().into_owned();
	let Ext = From.extension().map(|E| E.to_string_lossy().into_owned()).unwrap_or_else(|| "lnk".into());
	std::fs::create_dir_all(dir).ok()?;
	for N in 1..100 {
		let Name = if N == 1 { format!("{Stem}.{Ext}") } else { format!("{Stem} ({N}).{Ext}") };
		let To = dir.join(Name);
		if To.exists() {
			continue;
		}
		return std::fs::copy(From, &To).ok().map(|_| To);
	}
	None

}

pub fn localized(P: PinnedApp, dir: &Path) -> PinnedApp {
	match &P.launch {
		Launch::Link(Original) => match copy_link_unique(Original, dir) {
			Some(Own) => PinnedApp { launch: Launch::Link(Own), ..P },
			None => P,
		},
		_ => P,
	}
}

#[cfg(test)]
mod folder_tests {
	use super::*;

	fn pin(Id: &str, folder: Option<&str>) -> Pin {
		Pin { id: Id.into(), name: Id.into(), folder: folder.map(String::from) }
	}

	#[test]
	fn a_folders_pins_are_one_tile_where_the_first_stands() {

		let Pins = vec![pin("a", None), pin("b", Some("Work")), pin("gone", None), pin("c", None), pin("d", Some("Work"))];
		let Shown = vec![0, 1, 3, 4];
		assert_eq!(tiles(&Pins, &Shown), vec![vec![0], vec![1, 4], vec![3]]);

	}

	#[test]
	fn a_tile_moves_with_all_its_pins_and_a_hidden_pin_stays() {

		let Pins = vec![pin("a", None), pin("b", Some("Work")), pin("gone", None), pin("c", None), pin("d", Some("Work"))];
		let T = tiles(&Pins, &[0, 1, 3, 4]);
		let Moved = permuted(&Pins, &apply_tile_move(Pins.len(), &T, 1, 0));
		let Ids: Vec<&str> = Moved.iter().map(|P| P.id.as_str()).collect();
		assert_eq!(Ids, ["b", "d", "gone", "a", "c"], "the folder's pins together, the hidden pin in its place");

	}

	#[test]
	fn dropping_an_app_on_another_makes_a_folder_and_on_a_folder_joins_it() {

		let mut Pins = vec![pin("a", None), pin("b", None), pin("c", None)];
		let T = tiles(&Pins, &[0, 1, 2]);
		let Name = fresh_folder_name(&Pins, "Folder");
		assert!(group_onto(&mut Pins, &T, 2, 0, &Name));
		assert_eq!(Pins.iter().map(|p| (p.id.as_str(), p.folder.as_deref())).collect::<Vec<_>>(), [("a", Some("Folder")), ("c", Some("Folder")), ("b", None)]);
		let T = tiles(&Pins, &[0, 1, 2]);
		assert_eq!(T, vec![vec![0, 1], vec![2]]);
		assert!(group_onto(&mut Pins, &T, 1, 0, "unused"), "b joins the folder");
		assert!(Pins.iter().all(|p| p.folder.as_deref() == Some("Folder")));
		let T = tiles(&Pins, &[0, 1, 2]);
		assert!(!group_onto(&mut Pins, &T, 0, 0, "x"), "a tile on itself");

	}

	#[test]
	fn a_folder_left_with_one_app_is_no_folder() {

		let mut Pins = vec![pin("a", Some("F")), pin("b", Some("F"))];
		take_out_of_folder(&mut Pins, 1);
		assert!(Pins.iter().all(|p| p.folder.is_none()));
		let mut Pins = vec![pin("a", Some("F")), pin("b", Some("F")), pin("c", Some("F")), pin("d", None)];
		take_out_of_folder(&mut Pins, 0);
		assert_eq!(Pins.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["b", "c", "a", "d"]);
		assert!(Pins[2].folder.is_none() && Pins[0].folder.is_some());
		let mut Pins = vec![pin("a", Some("F")), pin("x", None)];
		tidy_folders(&mut Pins);
		assert!(Pins[0].folder.is_none());

	}

	#[test]
	fn the_middle_of_a_cell_is_on_the_tile_and_its_edges_are_between_tiles() {

		let G = Grid { origin: (0.0, 0.0), cell: (100.0, 100.0), cols: 6, rows: 2, first: 6, count: 8 };
		assert_eq!(G.middle_at((150.0, 30.0)), Some(7));
		assert_eq!(G.middle_at((105.0, 30.0)), None, "near the left edge");
		assert_eq!(G.middle_at((150.0, 90.0)), None, "the name, low in the tile");
		assert_eq!(G.middle_at((350.0, 130.0)), None, "beyond the last tile (cell 9 of 8)");
		assert_eq!(G.middle_at((150.0, 130.0)), Some(13));
		assert_eq!(tile_in_cell(4, 0, Some(2), 0), Some(1));
		assert_eq!(tile_in_cell(4, 0, Some(2), 2), None);
		assert_eq!(tile_in_cell(4, 0, None, 3), Some(3));

	}

	#[test]
	fn a_folder_moves_in_the_grid_and_goes_nowhere_else() {

		assert_eq!(drop_for(Item::Folder, Where::Grid(3), Some(1), false), Drop::Reorder { to: 3 });
		assert_eq!(drop_for(Item::Folder, Where::Island, Some(1), true), Drop::NotAllowed);
		assert_eq!(drop_for(Item::Folder, Where::Outside, Some(1), true), Drop::NotAllowed);

	}

	#[test]
	fn a_new_folders_name_is_free_and_a_rename_needs_a_free_name() {

		let mut Pins = vec![pin("a", Some("Folder")), pin("b", Some("Folder")), pin("c", Some("Folder 2")), pin("d", Some("Folder 2"))];
		assert_eq!(fresh_folder_name(&Pins, "Folder"), "Folder 3");
		assert!(!rename_folder(&mut Pins, "Folder", "Folder 2"), "taken");
		assert!(!rename_folder(&mut Pins, "Folder", "  "), "empty");
		assert!(rename_folder(&mut Pins, "Folder", "Games"));
		assert_eq!(Pins[0].folder.as_deref(), Some("Games"));

	}

	#[test]
	fn an_app_in_an_open_folder_reorders_within_it_and_leaves_when_dropped_outside_the_card() {

		let Pins = vec![
			pin("x", None),
			pin("a", Some("Tools")),
			pin("gone", Some("Tools")),
			pin("b", Some("Tools")),
			pin("y", None),
			pin("c", Some("Tools")),
		];
		let Shown = vec![0, 1, 3, 4, 5];
		let T = tiles(&Pins, &Shown);
		assert_eq!(T[1], vec![1, 3, 5]);
		let Moved = permuted(&Pins, &apply_folder_move(Pins.len(), &T, 1, 2, 0));
		assert_eq!(
			Moved.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
			["x", "c", "gone", "a", "y", "b"],
			"only the shown apps of the folder trade places; uninstalled and other pins stay put"
		);
		let T2 = tiles(&Moved, &Shown);
		assert_eq!(T2[1], vec![1, 3, 5]);

		let Grid = Grid { origin: (100.0, 100.0), cell: (80.0, 80.0), cols: 4, rows: 1, first: 0, count: 3 };
		let Card = (84.0, 40.0, 352.0, 156.0);
		assert_eq!(where_in_folder((110.0, 110.0), Card, Some(Grid)), Where::Grid(0));
		assert_eq!(where_in_folder((270.0, 110.0), Card, Some(Grid)), Where::Grid(2));
		assert_eq!(where_in_folder((150.0, 60.0), Card, Some(Grid)), Where::Panel);
		assert_eq!(drop_for(Item::FolderApp, Where::Panel, Some(0), true), Drop::Nothing);
		assert_eq!(drop_for(Item::FolderApp, Where::Grid(0), Some(0), true), Drop::Nothing);
		assert_eq!(drop_for(Item::FolderApp, Where::Grid(2), Some(0), true), Drop::Reorder { to: 2 });
		assert_eq!(where_in_folder((20.0, 20.0), Card, Some(Grid)), Where::Outside);
		assert_eq!(drop_for(Item::FolderApp, Where::Outside, Some(0), true), Drop::TakeOutOfFolder);

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dock::model::IconSource;

	#[test]
	fn a_packaged_apps_shortcut_is_named_after_the_app() {

		assert_eq!(link_file_name("Claude", "Claude_pzs8sxrjxfjjc!Claude"), "Claude");
		assert_eq!(link_file_name("Paint 3D: Edit?", "x!y"), "Paint 3D Edit");
		assert_eq!(link_file_name("  ...  ", "Microsoft.App_8wekyb3d8bbwe!App"), "Microsoft.App_8wekyb3d8bbwe!App", "nothing left of the name");

	}

	fn pin(Id: &str) -> Pin {
		Pin { id: Id.into(), name: Id.into(), folder: None }
	}

	fn ids(V: &[Pin]) -> Vec<&str> {
		V.iter().map(|P| P.id.as_str()).collect()
	}

	fn grid() -> Grid {
		Grid { origin: (28.0, 60.0), cell: (100.0, 90.0), cols: 6, rows: 3, first: 18, count: 14 }
	}

	#[test]
	fn a_press_is_a_click_until_it_has_moved_more_than_the_drag_distance() {

		let Limit = (4.0, 4.0);
		assert!(!moved_enough(0.0, 0.0, Limit));
		assert!(!moved_enough(4.0, -4.0, Limit), "exactly the distance is still a click");
		assert!(moved_enough(4.5, 0.0, Limit));
		assert!(moved_enough(0.0, -5.0, Limit));
		assert!(moved_enough(-9.0, 9.0, Limit));
		let (X, Y) = drag_distance();
		assert!(X >= 1 && Y >= 1 && X < 100 && Y < 100);

	}

	#[test]
	fn the_grid_says_which_slot_a_point_is_over_and_nothing_outside_it() {

		let G = grid();
		assert_eq!(G.slot_at((30.0, 62.0)), Some(18));
		assert_eq!(G.slot_at((127.9, 62.0)), Some(18));
		assert_eq!(G.slot_at((128.1, 62.0)), Some(19));
		assert_eq!(G.slot_at((30.0, 151.0)), Some(24));
		assert_eq!(G.slot_at((140.0, 241.0)), Some(18 + 13));
		assert_eq!(G.slot_at((600.0, 241.0)), Some(18 + 13));
		assert_eq!(G.slot_at((27.9, 100.0)), None);
		assert_eq!(G.slot_at((100.0, 59.9)), None);
		assert_eq!(G.slot_at((28.0 + 600.0, 100.0)), None);
		assert_eq!(G.slot_at((100.0, 60.0 + 270.0)), None);
		assert_eq!(Grid { count: 0, ..G }.slot_at((30.0, 62.0)), None);
		assert_eq!(G.cell_of(0), (0.0, 0.0));
		assert_eq!(G.cell_of(7), (1.0, 1.0));

	}

	#[test]
	fn where_the_pointer_is_comes_from_the_rectangles() {

		let Scene = Scene { viewport: (642.0, 720.0), grid: Some(grid()), island: Some(Rect::new(800, 1300, 1700, 1380)), left: Some(Rect::new(20, 1300, 400, 1380)) };
		assert_eq!(where_is((40.0, 70.0), (40, 70), &Scene), Where::Grid(18));
		assert_eq!(where_is((40.0, 400.0), (40, 400), &Scene), Where::Panel);
		assert_eq!(where_is((900.0, 600.0), (1000, 1340), &Scene), Where::Island);
		assert_eq!(where_is((900.0, 600.0), (1000, 1200), &Scene), Where::Outside);
		assert_eq!(where_is((-600.0, 600.0), (100, 1340), &Scene), Where::LeftIsland);
		assert_eq!(drop_for(Item::Pinned, Where::LeftIsland, Some(2), false), Drop::PinToLeft);
		assert_eq!(drop_for(Item::Listed, Where::LeftIsland, None, true), Drop::PinToLeft);
		assert_eq!(drop_for(Item::Folder, Where::LeftIsland, Some(1), true), Drop::NotAllowed);
		assert_eq!(where_is((-600.0, 600.0), (100, 1340), &Scene { left: None, ..Scene }), Where::Outside);
		assert_eq!(where_is((-5.0, 100.0), (-5, 100), &Scene), Where::Outside, "left of the window");
		assert_eq!(where_is((300.0, 720.0), (300, 720), &Scene), Where::Outside, "the window's bottom edge is outside it");
		let List = Scene { grid: None, ..Scene };
		assert_eq!(where_is((40.0, 70.0), (40, 70), &List), Where::Panel);
		let none = Scene { island: None, ..Scene };
		assert_eq!(where_is((900.0, 600.0), (1000, 1340), &none), Where::Outside);
		let Over = Scene { island: Some(Rect::new(0, 0, 2000, 2000)), ..Scene };
		assert_eq!(where_is((40.0, 400.0), (40, 400), &Over), Where::Panel);

	}

	#[test]
	fn each_kind_of_item_may_be_dropped_only_where_it_means_something() {

		use super::Drop::*;
		use super::Item::*;
		assert_eq!(drop_for(Pinned, Where::Grid(5), Some(2), true), Reorder { to: 5 });
		assert_eq!(drop_for(Pinned, Where::Grid(2), Some(2), true), Nothing, "onto itself");
		assert_eq!(drop_for(Pinned, Where::Panel, Some(2), true), Nothing);
		assert_eq!(drop_for(Pinned, Where::Island, Some(2), false), PinToDock, "a packaged app can go to the dock");
		assert_eq!(drop_for(Pinned, Where::Outside, Some(2), true), HandToSystem);
		assert_eq!(drop_for(Pinned, Where::Outside, Some(2), false), NotAllowed, "a packaged app can go nowhere else");
		assert_eq!(drop_for(Listed, Where::Grid(0), None, true), Nothing);
		assert_eq!(drop_for(Listed, Where::Island, None, false), PinToDock);
		assert_eq!(drop_for(Listed, Where::Outside, None, true), HandToSystem);
		assert_eq!(drop_for(Listed, Where::Outside, None, false), NotAllowed);
		for At in [Where::Grid(1), Where::Panel, Where::Island, Where::Outside] {
			assert_eq!(drop_for(Recommended, At, None, false), HandToSystem);
		}

	}

	#[test]
	fn a_drop_the_system_ran_is_on_the_dock_when_it_ended_over_the_island() {

		let Island = Some(Rect::new(800, 1300, 1700, 1380));
		assert!(dropped_on_island(Some((1000, 1340)), Island));
		assert!(!dropped_on_island(Some((1000, 1200)), Island));
		assert!(!dropped_on_island(Some((1700, 1340)), Island), "the right edge is outside");
		assert!(!dropped_on_island(None, Island), "a pointer that could not be read is nowhere");
		assert!(!dropped_on_island(Some((1000, 1340)), None), "no island known");

	}

	#[test]
	fn a_drop_the_system_ran_is_on_the_dock_only_when_the_island_itself_is_the_window_there() {

		assert!(is_island_window(Some(0x1234), Some(0x1234)));
		assert!(!is_island_window(Some(0x1234), Some(0x9999)), "another program's window is under the island's rectangle");
		assert!(!is_island_window(None, Some(0x1234)));
		assert!(!is_island_window(Some(0x1234), None), "the island's window is not known");
		assert!(!is_island_window(None, None));

	}

	#[test]
	fn the_feedback_follows_the_drop() {

		assert_eq!(feedback(Item::Pinned, Where::Island, Some(0), false), Feedback::DockTakes);
		assert_eq!(feedback(Item::Pinned, Where::Outside, Some(0), false), Feedback::NotAllowed);
		assert_eq!(feedback(Item::Pinned, Where::Outside, Some(0), true), Feedback::Plain);
		assert_eq!(feedback(Item::Pinned, Where::Grid(3), Some(0), true), Feedback::Plain);
		assert_eq!(feedback(Item::Listed, Where::Panel, None, false), Feedback::Plain);

	}

	#[test]
	fn dropping_a_pin_at_the_first_the_last_a_middle_place_or_on_itself() {

		assert_eq!(move_to(5, 2, 0), [2, 0, 1, 3, 4], "first");
		assert_eq!(move_to(5, 2, 4), [0, 1, 3, 4, 2], "last");
		assert_eq!(move_to(5, 2, 3), [0, 1, 3, 2, 4], "between d and e");
		assert_eq!(move_to(5, 2, 1), [0, 2, 1, 3, 4], "between a and b");
		assert_eq!(move_to(5, 2, 2), [0, 1, 2, 3, 4], "onto itself");
		assert_eq!(move_to(5, 0, 99), [1, 2, 3, 4, 0]);
		assert_eq!(move_to(5, 9, 1), [0, 1, 2, 3, 4]);
		assert!(move_to(0, 0, 0).is_empty());
		assert_eq!(move_to(1, 0, 3), [0]);

	}

	#[test]
	fn while_a_pin_is_held_the_others_stand_in_the_cells_that_make_room() {

		assert_eq!(cells_while_held(4, 1, None), [0, 1, 2, 3]);
		assert_eq!(cells_while_held(4, 1, Some(3)), [0, 3, 1, 2]);
		assert_eq!(cells_while_held(4, 3, Some(0)), [1, 2, 3, 0]);
		assert_eq!(cells_while_held(4, 2, Some(2)), [0, 1, 2, 3], "over itself nothing moves");

	}

	#[test]
	fn a_pin_of_an_app_that_is_not_installed_keeps_its_place_in_the_file() {

		let file = [pin("a"), pin("GONE"), pin("b"), pin("c"), pin("GONE2"), pin("d")];
		let Shown = shown_positions(&file, |P| !P.id.starts_with("GONE"));
		assert_eq!(Shown, [0, 2, 3, 5]);
		let Perm = apply_move(file.len(), &Shown, 3, 0);
		let Out = permuted(&file, &Perm);
		assert_eq!(ids(&Out), ["d", "GONE", "a", "b", "GONE2", "c"]);
		let Out = permuted(&file, &apply_move(file.len(), &Shown, 0, 3));
		assert_eq!(ids(&Out), ["b", "GONE", "c", "d", "GONE2", "a"]);
		assert_eq!(permuted(&file, &apply_move(file.len(), &Shown, 1, 1)), file.to_vec());
		assert_eq!(permuted(&file, &apply_move(file.len(), &Shown, 9, 0)), file.to_vec());
		for From in 0..4 {
			for To in 0..6 {
				let mut Got: Vec<String> = permuted(&file, &apply_move(file.len(), &Shown, From, To)).into_iter().map(|P| P.id).collect();
				Got.sort();
				let mut Want: Vec<String> = file.iter().map(|P| P.id.clone()).collect();
				Want.sort();
				assert_eq!(Got, Want);
			}
		}

	}

	#[test]
	fn a_slot_of_the_second_page_is_a_global_index_and_a_position_on_the_page_by_subtraction() {

		let G = grid();
		let file: Vec<Pin> = (0..40).map(|I| pin(&format!("p{I}"))).collect();
		let Shown = shown_positions(&file, |_| true);
		let To = G.slot_at((G.origin.0 + 5.0, G.origin.1 + 5.0)).unwrap();
		assert_eq!(To, 18);
		assert_eq!(local_slot(To, G.first, G.count), Some(0));
		assert_eq!(local_slot(31, G.first, G.count), Some(13));
		assert_eq!(local_slot(32, G.first, G.count), None, "the next page's first tile is not on this one");
		assert_eq!(local_slot(3, G.first, G.count), None, "an earlier page's tile is not on this one");
		assert_eq!(clamped_local_slot(3, G.first, G.count), 0);
		assert_eq!(clamped_local_slot(99, G.first, G.count), 13);
		assert_eq!(clamped_local_slot(20, G.first, 0), 0, "a page with no tiles is not a division by nothing");
		let Out = permuted(&file, &apply_move(file.len(), &Shown, 20, To));
		assert_eq!(Out[18].id, "p20");
		assert_eq!(Out[19].id, "p18");
		assert_eq!(Out[20].id, "p19");
		assert_eq!(Out[17].id, "p17");
		assert_eq!(Out[21].id, "p21");

	}

	#[test]
	fn the_shown_pins_are_the_ones_the_grid_resolves_in_the_same_order() {

		let app = |Id: &str| App { name: Id.into(), id: Id.into() };
		let Apps = [app("A"), app("b"), app("C"), app("d")];
		let file = super::super::startpins::PinFile {
			version: 1,
			seeded: true,
			pins: vec![pin("D"), pin("GONE"), pin("B"), pin("a"), pin("GONE2"), pin("c")],
		};
		let Shown = shown_in(&file, &Apps);
		let Resolved: Vec<&str> = file.resolve(&Apps).into_iter().map(|(_, P)| P.id.as_str()).collect();
		let ByPositions: Vec<&str> = Shown.iter().map(|&I| file.pins[I].id.as_str()).collect();
		assert_eq!(ByPositions, Resolved);
		assert_eq!(Shown, [0, 2, 3, 5]);
		let Out = permuted(&file.pins, &apply_move(file.pins.len(), &Shown, 3, 0));
		assert_eq!(ids(&Out), ["c", "GONE", "D", "B", "GONE2", "a"]);

	}

	#[test]
	fn a_lost_pointer_needs_a_button_that_looks_up_for_several_looks_and_no_events_meanwhile() {

		let Quiet = LostPointer::QUIET_MS;
		let mut L = LostPointer::default();
		for _ in 0..20 {
			assert!(!L.look(false, 50));
		}
		assert!(!L.look(false, Quiet));
		assert!(!L.look(false, Quiet));
		assert!(!L.look(true, Quiet));
		assert!(!L.look(false, Quiet));
		assert!(!L.look(false, Quiet));
		assert!(!L.look(false, 10));
		assert!(!L.look(false, Quiet));
		assert!(!L.look(false, Quiet));
		let mut L = LostPointer::default();
		for _ in 1..LostPointer::LOOKS {
			assert!(!L.look(false, Quiet));
		}
		assert!(L.look(false, Quiet));

	}

	#[test]
	fn the_click_that_ends_a_drag_does_nothing_and_the_next_one_works() {

		let mut G = ClickGate::default();
		assert!(G.allow(), "an ordinary click");
		G.drag_ended();
		assert!(!G.allow(), "the release of a drag");
		assert!(G.allow(), "the silence is used up by one click");
		G.drag_ended();
		G.pressed();
		assert!(G.allow());

	}

	#[test]
	fn something_that_is_not_a_permutation_changes_nothing() {

		let file = [pin("a"), pin("b"), pin("c")];
		assert_eq!(permuted(&file, &[0, 0, 1]), file.to_vec());
		assert_eq!(permuted(&file, &[0, 1]), file.to_vec());
		assert_eq!(permuted(&file, &[0, 1, 7]), file.to_vec());
		assert_eq!(ids(&permuted(&file, &[2, 0, 1])), ["c", "a", "b"]);

	}

	#[test]
	fn the_tiles_slide_as_the_docks_spring_and_a_new_target_starts_from_where_the_tile_is() {

		let At = |c: usize| (c as f32, 0.0);
		let mut S = Slides::at_rest(&[At(0), At(1), At(2)], SLIDE_MS);
		assert!(S.settled(0));
		assert_eq!(S.pos(1, 5), At(1));
		S.retarget(&[At(2), At(1), At(0)], 1000);
		assert!(!S.settled(1000));
		assert_eq!(S.pos(0, 1000), At(0), "it starts where it was");
		let Mid = S.pos(0, 1000 + u64::from(SLIDE_MS) / 2);
		assert!(Mid.0 > 1.7 && Mid.0 < 2.0, "half the time is most of the way: {Mid:?}");
		assert!((0..=SLIDE_MS).all(|T| (0.0..=2.0).contains(&S.pos(0, 1000 + u64::from(T)).0)));
		assert_eq!(S.pos(0, 1000 + u64::from(SLIDE_MS)), At(2));
		assert!(S.settled(1000 + u64::from(SLIDE_MS)));
		assert_eq!(S.pos(1, 1010), At(1), "a tile whose cell did not change does not move");
		let mut T = Slides::at_rest(&[At(0)], SLIDE_MS);
		T.retarget(&[At(4)], 0);
		let Here = T.pos(0, u64::from(SLIDE_MS) / 2);
		T.retarget(&[At(0)], u64::from(SLIDE_MS) / 2);
		assert_eq!(T.pos(0, u64::from(SLIDE_MS) / 2), Here, "no jump when the target turns");
		assert_eq!(T.pos(0, u64::from(SLIDE_MS) * 2), At(0));
		let mut Off = Slides::at_rest(&[At(0)], 0);
		Off.retarget(&[At(3)], 50);
		assert_eq!(Off.pos(0, 50), At(3));
		assert!(Off.settled(50));
		let mut U = Slides::at_rest(&[At(0)], SLIDE_MS);
		U.retarget(&[At(1), At(2)], 7);
		assert_eq!(U.pos(1, 7), At(2));

	}

	fn listed(path: &str, Shown: Option<&str>) -> Listed {
		Listed { path: PathBuf::from(path), shown: Shown.map(str::to_string) }
	}

	#[test]
	fn a_shortcut_is_found_by_the_apps_name_without_regard_to_case_and_the_users_own_wins() {

		let Files = vec![
			listed(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Paint.lnk", None),
			listed(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Accessories\Notepad.lnk", Some("Not Defteri")),
			listed(r"C:\Users\u\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\PAINT.LNK", None),
			listed(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Işık Ayarları.lnk", None),
		];
		let At = |I: usize| Some(Files[I].path.clone());
		assert_eq!(pick_shortcut(&Files, "paint"), At(2), "the later (the user's own) folder wins");
		assert_eq!(pick_shortcut(&Files, "Notepad"), At(1), "by the file name");
		assert_eq!(pick_shortcut(&Files, "Not Defteri"), At(1), "by the name Windows shows for it");
		assert_eq!(pick_shortcut(&Files, "  not defteri "), At(1));
		assert_eq!(pick_shortcut(&Files, "Işık Ayarları"), At(3));
		assert_eq!(pick_shortcut(&Files, "Calculator"), None);
		assert_eq!(pick_shortcut(&Files, ""), None);
		assert_eq!(pick_shortcut(&[], "Paint"), None);

	}

	#[test]
	fn a_shared_shortcut_name_is_settled_by_the_target_it_starts() {

		let Files = vec![
			listed(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Equalizer APO\Configurator.lnk", None),
			listed(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\ViPER4Windows\Configurator.lnk", None),
			listed(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\ViPER4Windows\Control Panel.lnk", None),
		];
		let Resolve = |P: &Path| {
			let Target = if P.to_string_lossy().contains("Equalizer") { r"C:\Program Files\EqualizerAPO\Configurator.exe" } else { r"C:\Program Files\ViPER4Windows\ViPER4Windows.exe" };
			Some((PathBuf::from(Target), String::new()))
		};
		let Viper = Path::new(r"C:\Program Files\ViPER4Windows\ViPER4Windows.exe");
		assert_eq!(pick_confirmed(&Files, "Configurator", Viper, "", Resolve), Some(Files[1].path.clone()));
		assert_eq!(pick_confirmed(&Files, "ViPER4Windows Configurator", Viper, "", Resolve), Some(Files[1].path.clone()));
		let Other = Path::new(r"C:\Program Files\Other\Other.exe");
		assert_eq!(pick_confirmed(&Files, "Configurator", Other, "", Resolve), None);

	}

	#[test]
	fn the_names_a_folder_gives_its_shortcuts_are_read_from_its_desktop_ini() {

		let Ini = "[.ShellClassInfo]\r\nLocalizedResourceName=@x.dll,-1\r\n\r\n[LocalizedFileNames]\r\nNotepad.lnk=@%SystemRoot%\\system32\\shell32.dll,-22042\r\nPaint.lnk=Boyama\r\nBroken.lnk=@nothing,-1\r\n=empty\r\nNoValue.lnk=\r\n\r\n[Other]\r\nX.lnk=Not this one\r\n";
		let Resolve = |R: &str| (R == "@%SystemRoot%\\system32\\shell32.dll,-22042").then(|| "Not Defteri".to_string());
		let Got = localized_names(Ini, Resolve);
		assert_eq!(Got, vec![("Notepad.lnk".to_string(), "Not Defteri".to_string()), ("Paint.lnk".to_string(), "Boyama".to_string())]);
		assert!(localized_names("no sections at all", Resolve).is_empty());
		let mut Bytes = vec![0xFF, 0xFE];
		for U in "[LocalizedFileNames]\r\nA.lnk=Işık\r\n".encode_utf16() {
			Bytes.extend(U.to_le_bytes());
		}
		assert_eq!(localized_names(&ini_text(&Bytes), Resolve), vec![("A.lnk".to_string(), "Işık".to_string())]);
		assert_eq!(ini_text(b"[LocalizedFileNames]"), "[LocalizedFileNames]");

	}

	#[test]
	fn a_resource_name_is_loaded_from_windows_own_files() {

		assert!(resolve_resource("@%SystemRoot%\\system32\\shell32.dll,-22042").is_some());
		assert!(resolve_resource("@nothing-here.dll,-1").is_none());

	}

	#[test]
	fn a_packaged_app_has_no_shortcut_to_drag_and_a_classic_one_may() {

		let Store = App { name: "Calculator".into(), id: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into() };
		assert_eq!(shortcut_of(&Store), None, "no folder is even looked at for a package");
		let Classic = App { name: "Zzz-no-such-app-1f3a9".into(), id: r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\zzz-no-such-app-1f3a9.exe".into() };
		assert_eq!(shortcut_of(&Classic), None, "nothing in the Start menu has this name");

	}

	fn tmp(Name: &str) -> PathBuf {

		let d = std::env::temp_dir().join(format!("fw-startdrag-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(&d).unwrap();
		d

	}

	#[test]
	fn the_drag_carries_a_copy_and_leaves_the_original_where_it_is() {

		let dir = tmp("copy");
		let Original = dir.join("Paint.lnk");
		std::fs::write(&Original, b"link bytes").unwrap();
		let Root = dir.join("drag");
		let a = drag_copy(&Original, &Root).unwrap();
		let b = drag_copy(&Original, &Root).unwrap();
		assert_ne!(a.parent(), b.parent(), "a folder of its own for each drag");
		assert_eq!(a.file_name().unwrap(), "Paint.lnk");
		assert_eq!(std::fs::read(&a).unwrap(), b"link bytes");
		assert_eq!(std::fs::read(&Original).unwrap(), b"link bytes");
		assert!(drag_copy(&dir.join("missing.lnk"), &Root).is_err());
		assert_eq!(sweep(&Root, Duration::from_secs(3600)), 0);
		assert!(a.exists() && b.exists());
		assert_eq!(sweep(&Root, Duration::ZERO), 2);
		assert!(!a.exists() && !b.exists() && Original.exists());
		assert_eq!(sweep(&dir.join("nowhere"), Duration::ZERO), 0);
		let _ = std::fs::remove_dir_all(&dir);

	}

	fn pinned(Name: &str, Aumid: Option<&str>, Exe: Option<&str>, launch: Launch) -> PinnedApp {
		PinnedApp { name: Name.into(), aumid: Aumid.map(str::to_lowercase), exe: Exe.map(str::to_lowercase), launch, icon: IconSource::File(PathBuf::from("x.exe")) }
	}

	#[test]
	fn an_app_already_on_the_dock_is_not_added_again_and_a_new_one_goes_to_the_end() {

		let ChromeFromTaskbar = pinned("Chrome", None, Some(r"C:\a\chrome.exe"), Launch::Link(PathBuf::from(r"C:\cfg\dock-pins\Chrome.lnk")));
		let Store = pinned("Hesap", Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), None, Launch::Packaged("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()));
		let mut file = PinFile::default();
		file.seed(&[ChromeFromTaskbar, Store]);
		let ChromeStart = pinned("Google Chrome", None, Some(r"C:\a\Chrome.exe"), Launch::Link(PathBuf::from(r"C:\ProgramData\Start Menu\Programs\Google Chrome.lnk")));
		assert!(already_on_dock(&file, &ChromeStart));
		assert!(!add_to_dock(&mut file, &ChromeStart, |p| p));
		let StoreAgain = pinned("Calculator", Some("microsoft.windowscalculator_8wekyb3d8bbwe!app"), None, Launch::Packaged("microsoft.windowscalculator_8wekyb3d8bbwe!app".into()));
		assert!(!add_to_dock(&mut file, &StoreAgain, |p| p));
		assert_eq!(file.pins.len(), 2);
		let Paint = pinned("Paint", None, Some(r"C:\w\mspaint.exe"), Launch::Link(PathBuf::from(r"C:\ProgramData\Start Menu\Programs\Paint.lnk")));
		assert!(add_to_dock(&mut file, &Paint, |mut p| {
			p.launch = Launch::Link(PathBuf::from(r"C:\cfg\dock-pins\Paint.lnk"));
			p
		}));
		assert_eq!(file.pins.len(), 3);
		assert_eq!(file.pins[2].name, "Paint");
		assert_eq!(file.pins[2].exe.as_deref(), Some(r"c:\w\mspaint.exe"));
		assert_eq!(file.pins[2].to_pinned().launch, Launch::Link(PathBuf::from(r"C:\cfg\dock-pins\Paint.lnk")), "the stored pin is what `keep` made");
		assert!(!add_to_dock(&mut file, &Paint, |p| p));
		assert_eq!(file.pins.len(), 3);

	}

	#[test]
	fn a_pin_with_no_identity_is_not_added() {

		let Nameless = pinned("???", None, None, Launch::Exe { path: PathBuf::new(), args: String::new() });
		let mut file = PinFile::default();
		assert!(!add_to_dock(&mut file, &Nameless, |p| p));
		assert!(file.pins.is_empty());
		assert!(!on_dock_lists(&[], &[], &Nameless));
		assert!(!remove_from_dock(&mut file, &Nameless));

	}

	#[test]
	fn start_pin_matches_and_removes_dock_pins_across_aumid_exe_and_left_lists() {

		let SteamDock = pinned("Steam", None, Some(r"C:\Program Files (x86)\Steam\steam.exe"), Launch::Link(PathBuf::from(r"C:\cfg\dock-pins\Steam.lnk")));
		let PwaDock = pinned("Example App", Some("chrome._crx_abc"), Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"), Launch::Link(PathBuf::from(r"C:\cfg\dock-pins\Example.lnk")));
		let LeftTool = pinned("LeftTool", None, None, Launch::Exe { path: PathBuf::from(r"C:\Tools\left.exe"), args: String::new() });
		let mut file = PinFile::default();
		file.seed(&[SteamDock.clone(), PwaDock.clone()]);
		file.left.push(OwnPin::from_pinned(&LeftTool));

		let SteamStart = pinned("Steam", Some("Valve.Steam.Client"), Some(r"C:\Program Files (x86)\Steam\Steam.exe"), Launch::Link(PathBuf::from(r"C:\ProgramData\Start Menu\Programs\Steam\Steam.lnk")));
		assert!(already_on_dock(&file, &SteamStart));
		assert!(on_dock_lists(&[SteamDock.clone(), PwaDock.clone()], &[LeftTool.clone()], &SteamStart));

		let ChromeStart = pinned("Google Chrome", Some("Chrome"), Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"), Launch::Link(PathBuf::from(r"C:\ProgramData\Start Menu\Programs\Google Chrome.lnk")));
		assert!(!already_on_dock(&file, &ChromeStart));
		assert!(!on_dock_lists(&[SteamDock.clone(), PwaDock.clone()], &[LeftTool.clone()], &ChromeStart));

		assert!(remove_from_dock(&mut file, &SteamStart));
		assert_eq!(file.pins.len(), 1);
		assert_eq!(file.pins[0].name, "Example App");
		let LeftStart = pinned("LeftTool", Some("Vendor.LeftTool"), Some(r"C:\Tools\left.exe"), Launch::Link(PathBuf::from(r"C:\Start\LeftTool.lnk")));
		assert!(on_dock_lists(&[], &[LeftTool], &LeftStart));
		assert!(remove_from_dock(&mut file, &LeftStart));
		assert!(file.left.is_empty());
		assert!(!remove_from_dock(&mut file, &SteamStart));

	}

	#[test]
	fn a_packaged_app_becomes_a_package_pin_without_asking_the_shell() {

		let app = App { name: "Hesap Makinesi".into(), id: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into() };
		let P = dock_pin_of(&app, None).unwrap();
		assert_eq!(P.aumid.as_deref(), Some("microsoft.windowscalculator_8wekyb3d8bbwe!app"));
		assert_eq!(P.launch, Launch::Packaged(app.id.clone()));
		assert_eq!(P.icon, IconSource::Packaged(app.id));
		assert!(P.exe.is_none());

	}

	#[test]
	fn a_copy_for_the_dock_never_takes_the_place_of_a_file_that_is_there() {

		let dir = tmp("unique");
		let From = dir.join("Start Paint.lnk");
		std::fs::write(&From, b"new").unwrap();
		let Own = dir.join("dock-pins");
		std::fs::create_dir_all(&Own).unwrap();
		std::fs::write(Own.join("Start Paint.lnk"), b"taskbar's own copy").unwrap();
		let Got = copy_link_unique(&From, &Own).unwrap();
		assert_eq!(Got.file_name().unwrap(), "Start Paint (2).lnk");
		assert_eq!(std::fs::read(Own.join("Start Paint.lnk")).unwrap(), b"taskbar's own copy", "the one that was there is untouched");
		assert_eq!(std::fs::read(&Got).unwrap(), b"new");
		let Again = copy_link_unique(&From, &Own).unwrap();
		assert_eq!(Again.file_name().unwrap(), "Start Paint (3).lnk");
		assert!(copy_link_unique(&dir.join("missing.lnk"), &Own).is_none());
		let LinkPin = pinned("Paint", None, Some("c:\\w\\mspaint.exe"), Launch::Link(From.clone()));
		let Kept = localized(LinkPin.clone(), &Own);
		assert_eq!(Kept.launch, Launch::Link(Own.join("Start Paint (4).lnk")));
		assert_eq!(Kept.exe, LinkPin.exe);
		let ExePin = pinned("Exe", None, Some("c:\\w\\x.exe"), Launch::Exe { path: PathBuf::from("c:\\w\\x.exe"), args: String::new() });
		assert_eq!(localized(ExePin.clone(), &Own), ExePin);
		let Gone = pinned("Gone", None, Some("c:\\w\\g.exe"), Launch::Link(dir.join("missing.lnk")));
		assert_eq!(localized(Gone.clone(), &Own), Gone);
		let _ = std::fs::remove_dir_all(&dir);

	}
}
