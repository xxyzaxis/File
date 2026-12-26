use std::cell::Cell;
use std::path::PathBuf;

use fw_win::dock::startdrag::{self as rules, Feedback, Grid, Item, Scene, Slides, Where};

use super::*;
use crate::dock::host::{self, Kind};

const COPY_FOLDER: &str = "foldwick-start-drag";
const COPIES_KEPT: Duration = Duration::from_secs(3600);
const REST: Duration = Duration::from_millis(220);
const POLL: Duration = Duration::from_millis(50);
const GHOST_ROW: (f32, f32) = (220.0, 40.0);

#[derive(Clone)]
pub(super) enum Picked {
	Pin { app: AppEntry, slot: usize },
	Listed { app: AppEntry },
	Rec { path: PathBuf },
	Folder { name: String, slot: usize },
	FolderApp { app: AppEntry, folder_tile: usize, slot: usize },
}

impl Picked {
	fn item(&self) -> Item {
		match self {
			Picked::Pin { .. } => Item::Pinned,
			Picked::Listed { .. } => Item::Listed,
			Picked::Rec { .. } => Item::Recommended,
			Picked::Folder { .. } => Item::Folder,
			Picked::FolderApp { .. } => Item::FolderApp,
		}
	}

	fn app(&self) -> Option<&AppEntry> {
		match self {
			Picked::Pin { app: App, .. } | Picked::Listed { app: App } | Picked::FolderApp { app: App, .. } => Some(App),
			Picked::Rec { .. } | Picked::Folder { .. } => None,
		}
	}

	fn slot(&self) -> Option<usize> {
		match self {
			Picked::Pin { slot: Slot, .. } | Picked::Folder { slot: Slot, .. } | Picked::FolderApp { slot: Slot, .. } => Some(*Slot),
			_ => None,
		}
	}
}

struct Press {
	picked: Picked,
	at: Point<Pixels>,
	grab: Point<Pixels>,
}

enum Shortcut {
	Looking,
	Found(PathBuf),
	Copying,
	Ready(PathBuf),
	Missing,
}

impl Shortcut {
	fn may_leave(&self) -> bool {
		matches!(self, Shortcut::Found(_) | Shortcut::Copying | Shortcut::Ready(_))
	}
}

struct Carry {
	picked: Picked,
	pos: Point<Pixels>,
	grab: Point<Pixels>,
	over: Option<usize>,
	pending: Option<(usize, Instant)>,
	onto: Option<usize>,
	first: usize,
	count: usize,
	cols: usize,
	slides: Slides,
	shortcut: Shortcut,
	outside: bool,
	lost: rules::LostPointer,
	last_event: Instant,
}

#[derive(Default)]
pub(super) struct DragState {
	press: Option<Press>,
	carry: Option<Carry>,
	handed_over: bool,
	click: rules::ClickGate,
	pub(super) grid: Rc<Cell<Option<Bounds<Pixels>>>>,
	pub(super) folder_grid: Rc<Cell<Option<Bounds<Pixels>>>>,
	pub(super) folder_card: Rc<Cell<Option<Bounds<Pixels>>>>,
	poll: Option<Task<()>>,
	shortcut_task: Option<Task<()>>,
}

impl DragState {
	fn end_hand_over(&mut self) {

		self.handed_over = false;
		self.poll = None;

	}

	fn cancel(&mut self) -> bool {

		if self.handed_over {
			return false;
		}
		let Was = self.carry.is_some() || self.press.is_some();
		self.press = None;
		self.carry = None;
		self.poll = None;
		self.shortcut_task = None;
		if Was {
			self.click.drag_ended();
		}
		Was

	}

	fn reset_open(&mut self) {

		self.handed_over = false;
		self.cancel();
		self.click = rules::ClickGate::default();

	}
}

fn primary_down() -> bool {

	use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
	use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
	unsafe {
		let Vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
		(GetAsyncKeyState(i32::from(Vk.0)) as u16 & 0x8000) != 0
	}

}

fn show_feedback(Fb: Feedback) {
	if Fb == Feedback::NotAllowed {
		use windows::Win32::UI::WindowsAndMessaging::{IDC_NO, LoadCursorW, SetCursor};
		unsafe {
			if let Ok(C) = LoadCursorW(None, IDC_NO) {
				SetCursor(Some(C));
			}
		}
	}
}

fn window_rect(Hwnd: isize) -> Option<fw_win::dock::layout::Rect> {

	use windows::Win32::Foundation::{HWND, RECT};
	use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
	let mut R = RECT::default();
	unsafe { GetWindowRect(HWND(Hwnd as *mut _), &mut R).ok()? };
	Some(fw_win::dock::layout::Rect::new(R.left, R.top, R.right, R.bottom))

}

fn window_at(At: Option<(i32, i32)>) -> Option<isize> {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, WindowFromPoint};
	let (X, Y) = At?;
	let Hwnd = unsafe { WindowFromPoint(POINT { x: X, y: Y }) };
	if Hwnd.0.is_null() {
		return None;
	}
	let Root = unsafe { GetAncestor(Hwnd, GA_ROOT) };
	Some(if Root.0.is_null() { Hwnd.0 as isize } else { Root.0 as isize })

}

fn on_island(At: Option<(i32, i32)>, Cx: &App) -> bool {
	host::dock_monitors(Cx).into_iter().any(|(Mon, _)| {
		let Island = host::island_window_on(Mon, Kind::Middle, Cx).map(|(_, H)| H);
		rules::dropped_on_island(At, host::visible_glass_rect_on(Mon, Kind::Middle, Cx)) && rules::is_island_window(window_at(At), Island)
	})
}

fn copy_root() -> PathBuf {
	std::env::temp_dir().join(COPY_FOLDER)
}

fn prepare_copy(Link: &std::path::Path) -> Option<PathBuf> {

	let Root = copy_root();
	let Gone = rules::sweep(&Root, COPIES_KEPT);
	if Gone > 0 {
		log::debug!("start drag: {Gone} old shortcut copies removed");
	}
	match rules::drag_copy(Link, &Root) {
		Ok(Copy) => Some(Copy),
		Err(E) => {
			log::warn!("start drag: cannot copy an app's shortcut for a drag: {E}");
			None
		}
	}

}

impl StartView {

	pub(super) fn drag_active(&self) -> bool {
		self.drag.carry.is_some() || self.drag.handed_over
	}

	pub(super) fn held_pin(&self) -> Option<usize> {
		match &self.drag.carry.as_ref()?.picked {
			Picked::Pin { slot: Slot, .. } | Picked::Folder { slot: Slot, .. } => Some(*Slot),
			_ => None,
		}
	}

	pub(super) fn held_folder_app(&self) -> Option<(usize, usize)> {
		match &self.drag.carry.as_ref()?.picked {
			Picked::FolderApp { folder_tile: FolderTile, slot: Slot, .. } => Some((*FolderTile, *Slot)),
			_ => None,
		}
	}

	pub(super) fn dragging_out_of_folder(&self) -> bool {
		self.drag.carry.as_ref().is_some_and(|C| matches!(C.picked, Picked::FolderApp { .. }) && C.outside)
	}

	pub(super) fn click_allowed(&mut self) -> bool {
		self.drag.click.allow()
	}

	pub(super) fn slide_cell(&self, Local: usize, NowMs: u64) -> (f32, f32) {
		self.drag.carry.as_ref().map_or((0.0, 0.0), |C| C.slides.pos(Local, NowMs))
	}

	pub(super) fn sliding(&self, NowMs: u64) -> bool {
		self.drag.carry.as_ref().is_some_and(|C| !C.slides.settled(NowMs))
	}

	pub(super) fn landing_cell(&self) -> Option<(f32, f32)> {

		let C = self.drag.carry.as_ref()?;
		if matches!(C.picked, Picked::FolderApp { .. }) {
			return None;
		}
		let From = rules::local_slot(C.picked.slot()?, C.first, C.count)?;
		let Over = C.over.map(|s| rules::clamped_local_slot(s, C.first, C.count));
		let cell = *rules::cells_while_held(C.count, From, Over).get(From)?;
		Some(((cell % C.cols) as f32, (cell / C.cols) as f32))

	}

	pub(super) fn folder_landing_cell(&self) -> Option<(f32, f32)> {

		let C = self.drag.carry.as_ref()?;
		if !matches!(C.picked, Picked::FolderApp { .. }) {
			return None;
		}
		let Over = C.over?;
		let From = rules::local_slot(C.picked.slot()?, C.first, C.count)?;
		let cell = *rules::cells_while_held(C.count, From, Some(rules::clamped_local_slot(Over, C.first, C.count))).get(From)?;
		Some(((cell % C.cols) as f32, (cell / C.cols) as f32))

	}

	fn page_tiles(&self) -> (usize, usize) {

		let R = page::page_range(self.grid_page, self.layout.per_page, self.pin_cells.len());
		(R.start, R.len())

	}

	pub(super) fn tile_origin(&self, Slot: usize) -> Option<Point<Pixels>> {

		let B = self.drag.grid.get()?;
		let (First, Count) = self.page_tiles();
		let Local = rules::local_slot(Slot, First, Count)?;
		Some(point(B.origin.x + px(self.dims.cell * (Local % self.dims.cols) as f32), B.origin.y + px(page::TILE_H * (Local / self.dims.cols) as f32)))

	}

	fn grid_box(&self) -> Option<Grid> {

		let B = self.drag.grid.get()?;
		let (First, Count) = self.page_tiles();
		Some(Grid { origin: (f32::from(B.origin.x), f32::from(B.origin.y)), cell: (self.dims.cell, page::TILE_H), cols: self.dims.cols, rows: self.layout.rows, first: First, count: Count })

	}

	fn drag_scene(&self, Window: &Window, Cx: &App) -> Scene {

		let Size = Window.viewport_size();
		let grid = if self.page == Page::Home && self.query.trim().is_empty() { self.grid_box() } else { None };
		Scene { viewport: (f32::from(Size.width), f32::from(Size.height)), grid, island: host::visible_glass_rect(Kind::Middle, Cx), left: host::visible_glass_rect(Kind::Left, Cx) }

	}

	pub(super) fn folder_tile_origin(&self, Slot: usize) -> Option<Point<Pixels>> {

		let B = self.drag.folder_grid.get()?;
		let ScrollY = self.folder.as_ref().map_or(px(0.), |F| F.scroll.offset().y);
		Some(point(
			B.origin.x + px(CELL_W * (Slot % folder::FOLDER_COLS) as f32),
			B.origin.y + ScrollY + px(page::TILE_H * (Slot / folder::FOLDER_COLS) as f32),
		))

	}

	fn folder_grid_box(&self, Pos: (f32, f32)) -> Option<Grid> {

		let B = self.drag.folder_grid.get()?;
		let Top = f32::from(B.origin.y);
		let Bottom = Top + f32::from(B.size.height);
		if Pos.1 < Top || Pos.1 >= Bottom {
			return None;
		}
		let F = self.folder.as_ref()?;
		let Count = self.folder_at(F.tile)?.apps.len();
		let ScrollY = f32::from(F.scroll.offset().y);
		let Cols = folder::FOLDER_COLS;
		Some(Grid { origin: (f32::from(B.origin.x), Top + ScrollY), cell: (CELL_W, page::TILE_H), cols: Cols, rows: Count.div_ceil(Cols), first: 0, count: Count })

	}

	fn folder_where(&self, Pos: Point<Pixels>) -> Where {

		let P = (f32::from(Pos.x), f32::from(Pos.y));
		let Some(C) = self.drag.folder_card.get() else {
			return Where::Panel;
		};
		let Card = (f32::from(C.origin.x), f32::from(C.origin.y), f32::from(C.size.width), f32::from(C.size.height));
		rules::where_in_folder(P, Card, self.folder_grid_box(P))

	}

	pub(super) fn folder_grid_probe(&self) -> AnyElement {

		let Seen = self.drag.folder_grid.clone();
		canvas(move |Bounds, _, _| Seen.set(Some(Bounds)), |_, _, _, _| {}).absolute().size_full().into_any_element()

	}

	pub(super) fn folder_card_probe(&self) -> AnyElement {

		let Seen = self.drag.folder_card.clone();
		canvas(move |Bounds, _, _| Seen.set(Some(Bounds)), |_, _, _, _| {}).absolute().size_full().into_any_element()

	}

	pub(super) fn grid_probe(&self) -> AnyElement {

		let Seen = self.drag.grid.clone();
		canvas(move |Bounds, _, _| Seen.set(Some(Bounds)), |_, _, _, _| {}).absolute().size_full().into_any_element()

	}

	pub(super) fn drag_listeners(&self, Cx: &mut Context<Self>) -> AnyElement {

		let This = Cx.entity();
		canvas(
			|_, _, _| (),
			move |_, _, Window, _| {
				let T = This.clone();
				Window.on_mouse_event(move |Ev: &MouseMoveEvent, Phase, Window, Cx| {
					if Phase == DispatchPhase::Capture {
						T.update(Cx, |V, Cx| V.drag_move(Ev, Window, Cx));
					}
				});
				let T = This.clone();
				Window.on_mouse_event(move |Ev: &MouseUpEvent, Phase, Window, Cx| {
					if Phase == DispatchPhase::Capture {
						T.update(Cx, |V, Cx| V.drag_up(Ev, Window, Cx));
					}
				});
				let T = This.clone();
				Window.on_mouse_event(move |Ev: &MouseDownEvent, Phase, _, Cx| {
					if Phase == DispatchPhase::Capture {
						T.update(Cx, |V, Cx| V.drag_down(Ev, Cx));
					}
				});
			},
		)
		.absolute()
		.size_full().into_any_element()

	}

	pub(super) fn drag_press(&mut self, picked: Picked, At: Point<Pixels>, TileOrigin: Option<Point<Pixels>>, Cx: &mut Context<Self>) {

		let Ready = self.live() && !self.drag_active() && (!matches!(picked, Picked::Pin { .. } | Picked::Folder { .. } | Picked::FolderApp { .. }) || self.pins_loaded) && self.app_menu.is_none() && self.power == PowerMenu::Closed;
		if !Ready {
			self.drag.press = None;
			return;
		}
		let Grab = match TileOrigin {
			Some(O) => point(At.x - O.x, At.y - O.y),
			None => point(px(GHOST_ROW.1 / 2.0), px(GHOST_ROW.1 / 2.0)),
		};
		self.drag.press = Some(Press { picked, at: At, grab: Grab });
		Cx.notify();

	}

	fn drag_down(&mut self, Ev: &MouseDownEvent, Cx: &mut Context<Self>) {

		if Ev.button == MouseButton::Left {
			self.drag.click.pressed();
			self.drag.press = None;
			return;
		}
		if self.drag.carry.is_some() {
			self.cancel_drag(Cx);
			Cx.stop_propagation();
		}

	}

	fn drag_move(&mut self, Ev: &MouseMoveEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.shown || self.drag.handed_over || (self.drag.press.is_none() && self.drag.carry.is_none()) {
			return;
		}
		let Held = Ev.pressed_button == Some(MouseButton::Left);
		if self.drag.carry.is_none() {
			let Some(press) = &self.drag.press else { return };
			if !Held {
				self.drag.press = None;
				return;
			}
			let Scale = Window.scale_factor().max(0.5);
			let (Dx, Dy) = rules::drag_distance();
			let D = Ev.position - press.at;
			if !rules::moved_enough(f32::from(D.x), f32::from(D.y), (Dx as f32 / Scale, Dy as f32 / Scale)) {
				return;
			}
			self.begin_drag(Cx);
		}
		if !Held {
			self.cancel_drag(Cx);
			return;
		}
		self.carry_to(Ev.position, Window, Cx);

	}

	fn begin_drag(&mut self, Cx: &mut Context<Self>) {

		let Some(press) = self.drag.press.take() else { return };
		self.drag.click.drag_ended();
		let Press { picked, at: At, grab: Grab } = press;
		if let Picked::Rec { path: Path } = &picked {
			self.hand_to_system(vec![Path.clone()], None, Cx);
			return;
		}
		let (First, Count, Cols) = match &picked {
			Picked::FolderApp { folder_tile: FolderTile, .. } => (0, self.folder_at(*FolderTile).map_or(0, |F| F.apps.len()), folder::FOLDER_COLS),
			_ => {
				let (First, Count) = self.page_tiles();
				(First, Count, self.dims.cols)
			}
		};
		let Cells: Vec<(f32, f32)> = (0..Count).map(|J| ((J % Cols) as f32, (J / Cols) as f32)).collect();
		let Duration = if crate::settings::animations() { rules::SLIDE_MS } else { 0 };
		let Looking = if matches!(picked, Picked::FolderApp { .. }) { None } else { picked.app().cloned() };
		let Shortcut = if Looking.is_some() { Shortcut::Looking } else { Shortcut::Missing };
		self.drag.carry = Some(Carry {
			picked,
			pos: At,
			grab: Grab,
			over: None,
			pending: None,
			onto: None,
			first: First,
			count: Count,
			cols: Cols,
			slides: Slides::at_rest(&Cells, Duration),
			shortcut: Shortcut,
			outside: false,
			lost: rules::LostPointer::default(),
			last_event: Instant::now(),
		});
		if let Some(App) = Looking {
			self.drag.shortcut_task = Some(Cx.spawn(async move |This, Cx| {
				let Who = App.id.clone();
				let Link = Cx.background_executor().spawn(async move { rules::link_for(&App, &super::app_link_cache()) }).await;
				let _ = This.update(Cx, |Me, Cx| {
					if let Some(C) = Me.drag.carry.as_mut()
						&& C.picked.app().is_some_and(|A| A.id == Who)
					{
						C.shortcut = Link.map_or(Shortcut::Missing, Shortcut::Found);
						Cx.notify();
					}
				});
			}));
		}
		self.drag.poll = Some(Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(POLL).await;
				if !This.update(Cx, |Me, Cx| Me.poll_pointer(Cx)).unwrap_or(false) {
					break;
				}
			}
		}));
		Cx.notify();

	}

	fn poll_pointer(&mut self, Cx: &mut Context<Self>) -> bool {

		let Some(C) = self.drag.carry.as_mut() else { return false };
		let Cols = C.cols;
		let Quiet = u64::try_from(C.last_event.elapsed().as_millis()).unwrap_or(u64::MAX);
		if C.lost.look(primary_down(), Quiet) {
			self.cancel_drag(Cx);
			return false;
		}
		if let Some((Slot, Since)) = C.pending
			&& Since.elapsed() >= REST
		{
			C.pending = None;
			make_room(C, Some(Slot), Cols);
			Cx.notify();
		}
		true

	}

	pub(super) fn onto_cell(&self) -> Option<(f32, f32)> {

		let C = self.drag.carry.as_ref()?;
		let Onto = rules::local_slot(C.onto?, C.first, C.count)?;
		let From = rules::local_slot(C.picked.slot()?, C.first, C.count)?;
		let Hole = C.over.map(|s| rules::clamped_local_slot(s, C.first, C.count));
		let cell = *rules::cells_while_held(C.count, From, Hole).get(Onto)?;
		Some(((cell % self.dims.cols) as f32, (cell / self.dims.cols) as f32))

	}

	fn carry_to(&mut self, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.drag.carry.as_ref().is_some_and(|C| matches!(C.picked, Picked::FolderApp { .. })) {
			let At = self.folder_where(Pos);
			let Some(C) = self.drag.carry.as_mut() else { return };
			C.pos = Pos;
			C.last_event = Instant::now();
			C.onto = None;
			C.pending = None;
			let Over = match At {
				Where::Grid(Slot) => Some(Slot),
				_ => None,
			};
			if Over != C.over {
				let Cols = C.cols;
				make_room(C, Over, Cols);
			}
			C.outside = At == Where::Outside;
			Cx.notify();
			return;
		}
		let Scene = self.drag_scene(Window, Cx);
		let Screen = geo::cursor().unwrap_or((i32::MIN, i32::MIN));
		let Cols = self.dims.cols;
		let Some(C) = self.drag.carry.as_mut() else { return };
		C.pos = Pos;
		C.last_event = Instant::now();
		let At = rules::where_is((f32::from(Pos.x), f32::from(Pos.y)), Screen, &Scene);
		let item = C.picked.item();
		let SystemOk = C.shortcut.may_leave();
		let Fb = rules::feedback(item, At, C.picked.slot(), SystemOk);

		let Over = match (item, At) {
			(Item::Pinned | Item::Folder, Where::Grid(Slot)) => Some(Slot),
			_ => None,
		};
		let Middle = Scene.grid.and_then(|G| G.middle_at((f32::from(Pos.x), f32::from(Pos.y))));
		C.onto = match (item, Middle, C.picked.slot().and_then(|s| rules::local_slot(s, C.first, C.count))) {
			(Item::Pinned, Some(cell), Some(From)) => {
				let Hole = C.over.map(|s| rules::clamped_local_slot(s, C.first, C.count));
				cell.checked_sub(C.first).and_then(|cell| rules::tile_in_cell(C.count, From, Hole, cell)).map(|T| C.first + T)
			}
			_ => None,
		};
		if C.onto.is_some() || Over == C.over {
			C.pending = None;
		} else if Over.is_none() {
			C.pending = None;
			make_room(C, None, Cols);
		} else if C.pending.map(|(s, _)| s) != Over {
			C.pending = Over.map(|s| (s, Instant::now()));
		}

		let Leave = rules::drop_for(item, At, C.picked.slot(), SystemOk) == rules::Drop::HandToSystem;
		C.outside = Leave;
		let App = C.picked.app().cloned();
		let mut Hand = None;
		let mut CopyOf = None;
		if Leave {
			match &C.shortcut {
				Shortcut::Ready(P) => Hand = Some(P.clone()),
				Shortcut::Found(Link) => {
					CopyOf = Some(Link.clone());
					C.shortcut = Shortcut::Copying;
				}
				_ => {}
			}
		}
		let From = C.picked.slot();
		let TakesMiddle = !Leave && rules::drop_for(item, Where::Island, From, SystemOk) == rules::Drop::PinToDock;
		let TakesLeft = !Leave && rules::drop_for(item, Where::LeftIsland, From, SystemOk) == rules::Drop::PinToLeft;
		crate::dock::drop_hint::show(
			crate::dock::drop_hint::hint(TakesMiddle, At == Where::Island),
			crate::dock::drop_hint::hint(TakesLeft, At == Where::LeftIsland),
			Cx,
		);
		show_feedback(Fb);
		if let Some(Copy) = Hand {
			self.hand_to_system(vec![Copy], App, Cx);
			return;
		}
		if let (Some(Link), Some(App)) = (CopyOf, App) {
			self.start_copy(Link, App.id, Cx);
		}
		Cx.notify();

	}

	fn start_copy(&mut self, Link: PathBuf, Who: String, Cx: &mut Context<Self>) {
		self.drag.shortcut_task = Some(Cx.spawn(async move |This, Cx| {
			let Copy = Cx.background_executor().spawn(async move { prepare_copy(&Link) }).await;
			let _ = This.update(Cx, |Me, Cx| {
				let Some(C) = Me.drag.carry.as_mut() else { return };
				let Some(App) = C.picked.app().filter(|A| A.id == Who).cloned() else { return };
				if !matches!(C.shortcut, Shortcut::Copying) {
					return;
				}
				let Some(Copy) = Copy else {
					C.shortcut = Shortcut::Missing;
					Cx.notify();
					return;
				};
				C.shortcut = Shortcut::Ready(Copy.clone());
				if C.outside {
					Me.hand_to_system(vec![Copy], Some(App), Cx);
				} else {
					Cx.notify();
				}
			});
		}));
	}

	fn drag_up(&mut self, Ev: &MouseUpEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		if Ev.button != MouseButton::Left {
			return;
		}
		self.drag.press = None;
		let Scene = self.drag_scene(Window, Cx);
		let Screen = geo::cursor().unwrap_or((i32::MIN, i32::MIN));
		let Some(C) = self.drag.carry.take() else { return };
		self.drag.poll = None;
		self.drag.shortcut_task = None;
		crate::dock::drop_hint::clear(Cx);
		self.drag.click.drag_ended();
		if let Picked::FolderApp { app: App, folder_tile: FolderTile, slot: Slot } = C.picked {
			let At = self.folder_where(Ev.position);
			match rules::drop_for(Item::FolderApp, At, Some(Slot), false) {
				rules::Drop::Reorder { to: To } => self.commit_folder_reorder(FolderTile, Slot, To, Cx),
				rules::Drop::TakeOutOfFolder => self.take_out_of_folder(&App, Cx),
				_ => {}
			}
			Cx.notify();
			return;
		}
		let At = rules::where_is((f32::from(Ev.position.x), f32::from(Ev.position.y)), Screen, &Scene);
		if let (Some(Onto), Some(From)) = (C.onto, C.picked.slot()) {
			self.commit_group(From, Onto, Cx);
			return;
		}
		let SystemOk = C.shortcut.may_leave();
		match rules::drop_for(C.picked.item(), At, C.picked.slot(), SystemOk) {
			rules::Drop::Reorder { to: To } => {
				if let Some(From) = C.picked.slot() {
					self.commit_reorder(From, To, Cx);
				}
			}
			rules::Drop::PinToDock => {
				if let Some(App) = C.picked.app().cloned() {
					crate::dock::own_pins::pin_start_app(App, Cx);
					self.finish(Cx);
				}
			}
			rules::Drop::PinToLeft => {
				if let Some(App) = C.picked.app().cloned() {
					crate::dock::own_pins::pin_left_start_app(App, Cx);
					self.finish(Cx);
				}
			}
			rules::Drop::HandToSystem | rules::Drop::Nothing | rules::Drop::NotAllowed | rules::Drop::TakeOutOfFolder => {}
		}
		Cx.notify();

	}

	fn commit_reorder(&mut self, From: usize, To: usize, Cx: &mut Context<Self>) {

		if !self.pins_loaded || From == To {
			return;
		}
		let Perm = rules::apply_tile_move(self.pins.pins.len(), &self.pin_places, From, To);
		self.pins.pins = rules::permuted(&self.pins.pins, &Perm);
		self.rebuild_pin_cells();
		save_pins(self.pins.clone());
		self.spot = None;
		Cx.notify();

	}

	pub(super) fn cancel_drag(&mut self, Cx: &mut Context<Self>) {
		if self.drag.cancel() {
			crate::dock::drop_hint::clear(Cx);
			Cx.notify();
		}
	}

	pub(super) fn reset_drag(&mut self, Cx: &mut Context<Self>) {

		self.drag.reset_open();
		crate::dock::drop_hint::clear(Cx);

	}

	fn hand_to_system(&mut self, Files: Vec<PathBuf>, App: Option<AppEntry>, Cx: &mut Context<Self>) {

		self.drag.handed_over = true;
		self.drag.carry = None;
		self.drag.press = None;
		self.drag.shortcut_task = None;
		self.drag.click.drag_ended();
		crate::dock::drop_hint::clear(Cx);
		let UiThread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
		unsafe {
			let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
		}
		let (Tx, Rx) = futures::channel::oneshot::channel::<(Result<u32, String>, Option<(i32, i32)>)>();
		fw_win::sta::run_drag(move |Owner| {
			let Done = fw_win::dnd::drag_out_copy_only(Owner, UiThread, &Files).map(|Effect| Effect.0).map_err(|E| format!("{E:#}"));
			let _ = Tx.send((Done, geo::cursor()));
		});
		self.drag.poll = App.is_some().then(|| {
			Cx.spawn(async move |This, Cx| {
				loop {
					Cx.background_executor().timer(POLL).await;
					if !This.update(Cx, |Me, Cx| Me.poll_over_island(Cx)).unwrap_or(false) {
						break;
					}
				}
			})
		});
		let Hwnd = self.hwnd;
		Cx.spawn(async move |This, Cx| {
			let Answer = Rx.await;
			let _ = This.update(Cx, |Me, Cx| {
				Me.drag.end_hand_over();
				crate::dock::drop_hint::clear(Cx);
				let Ok((Done, At)) = Answer else {
					log::warn!("start drag: the shell thread gave no answer to the file drag");
					Cx.notify();
					return;
				};
				match Done {
					Ok(Effect) => {
						let OverPanel = window_rect(Hwnd).zip(At).is_some_and(|(R, (X, Y))| R.contains(X, Y));
						let on_island = on_island(At, Cx);
						if Effect != 0 && !OverPanel {
							if let (true, Some(App)) = (on_island, App) {
								crate::dock::own_pins::pin_start_app(App, Cx);
							}
							Me.finish(Cx);
						}
					}
					Err(E) => log::warn!("start drag: the file drag failed: {E}"),
				}
				Cx.notify();
			});
		})
		.detach();
		Cx.notify();

	}

	fn poll_over_island(&mut self, Cx: &mut Context<Self>) -> bool {

		if !self.drag.handed_over {
			return false;
		}
		let At = geo::cursor();
		crate::dock::drop_hint::show(crate::dock::drop_hint::hint(true, on_island(At, Cx)), crate::dock::drop_hint::hint(true, crate::dock::left::at_screen(At, Cx)), Cx);
		true

	}

	pub(super) fn render_ghost(&mut self, Pal: Palette, Cx: &mut Context<Self>) -> Option<AnyElement> {

		let (picked, Pos, Grab) = {
			let C = self.drag.carry.as_ref()?;
			(C.picked.clone(), C.pos, C.grab)
		};
		let (Left, Top) = (Pos.x - Grab.x, Pos.y - Grab.y);
		if let Picked::Folder { name: Name, slot: Slot } = &picked {
			let Apps = self.folder_at(*Slot)?.apps.clone();
			let Picture = self.folder_picture(&Apps, page::TILE_ICON, Pal, Cx);
			return Some(
				v_flex()
					.absolute()
					.left(Left)
					.top(Top)
					.w(px(self.dims.cell))
					.h(px(page::TILE_H))
					.items_center()
					.pt(px(12.))
					.gap(px(6.))
					.rounded(px(8.))
					.bg(Pal.pressed_fill().hsla())
					.child(Picture)
					.child(div().w_full().h(px(30.)).px(px(6.)).text_size(px(12.)).line_height(px(15.)).text_center().line_clamp(2).child(Name.clone()))
					.opacity(0.95)
					.into_any_element(),
			);
		}
		let App = picked.app()?.clone();
		let Ghost = match picked {
			Picked::Pin { .. } | Picked::FolderApp { .. } => {
				let W = if matches!(picked, Picked::FolderApp { .. }) { CELL_W } else { self.dims.cell };
				let Icon = self.app_picture(&App, page::TILE_ICON, Pal, Cx);
				v_flex()
					.absolute()
					.left(Left)
					.top(Top)
					.w(px(W))
					.h(px(page::TILE_H))
					.items_center()
					.pt(px(12.))
					.gap(px(6.))
					.rounded(px(8.))
					.bg(Pal.pressed_fill().hsla())
					.child(Icon)
					.child(div().w_full().h(px(30.)).px(px(6.)).text_size(px(12.)).line_height(px(15.)).text_center().line_clamp(2).child(App.name.clone()))
			}
			_ => {
				let Icon = self.app_picture(&App, 24.0, Pal, Cx);
				h_flex()
					.absolute()
					.left(Left)
					.top(Top)
					.w(px(GHOST_ROW.0))
					.h(px(GHOST_ROW.1))
					.px(px(10.))
					.gap_3()
					.items_center()
					.rounded(px(8.))
					.bg(Pal.pressed_fill().hsla())
					.child(Icon)
					.child(div().flex_1().min_w_0().truncate().text_sm().child(App.name.clone()))
			}
		};
		Some(Ghost.opacity(0.95).into_any_element())

	}
}

fn make_room(C: &mut Carry, Over: Option<usize>, Cols: usize) {

	C.over = Over;
	if let Some(From) = C.picked.slot().and_then(|s| rules::local_slot(s, C.first, C.count)) {
		let HeldOver = Over.map(|s| rules::clamped_local_slot(s, C.first, C.count));
		let Cells: Vec<(f32, f32)> = rules::cells_while_held(C.count, From, HeldOver).into_iter().map(|cell| ((cell % Cols) as f32, (cell / Cols) as f32)).collect();
		C.slides.retarget(&Cells, crate::dock::backdrop::now_ms());
	}

}

#[cfg(test)]
mod tests {
	use super::{COPIES_KEPT, COPY_FOLDER, DragState, GHOST_ROW, POLL, Picked, Press, Task, copy_root, point, px, rules};

	#[test]
	fn the_copies_of_shortcuts_live_in_the_temp_folder_and_are_kept_long_enough_for_a_slow_target() {

		assert!(copy_root().starts_with(std::env::temp_dir()));
		assert_eq!(copy_root().file_name().unwrap(), COPY_FOLDER);
		assert!(COPIES_KEPT.as_secs() >= 600);

	}

	#[test]
	fn a_lost_pointer_is_found_well_within_a_second() {

		let AtMost = rules::LostPointer::QUIET_MS + POLL.as_millis() as u64 * u64::from(rules::LostPointer::LOOKS);
		assert!(AtMost <= 1000, "{AtMost} ms");
		assert!(GHOST_ROW.0 > GHOST_ROW.1);

	}

	#[test]
	fn a_hand_over_whose_end_never_came_is_forgotten_when_the_panel_opens_again() {

		let mut D = DragState { handed_over: true, ..Default::default() };
		D.click.drag_ended();
		D.reset_open();
		assert!(!D.handed_over);
		assert!(D.click.allow(), "and the silenced click of the last drag is forgotten too");

	}

	#[test]
	fn the_end_of_the_systems_loop_frees_the_state_even_when_it_gave_no_answer() {

		let mut D = DragState { handed_over: true, ..Default::default() };
		D.end_hand_over();
		assert!(!D.handed_over);

	}

	#[test]
	fn closing_the_panel_does_not_cancel_a_drag_that_is_in_the_systems_loop() {

		let mut D = DragState { handed_over: true, poll: Some(Task::ready(())), ..Default::default() };
		assert!(!D.cancel());
		assert!(D.handed_over && D.poll.is_some(), "the island watch goes on until the loop's end");
		D.end_hand_over();
		assert!(D.poll.is_none());
		assert!(!D.cancel());
		assert!(D.click.allow());

	}

	#[test]
	fn a_press_that_is_put_back_silences_the_release_that_follows() {

		let press = Press { picked: Picked::Rec { path: "x".into() }, at: point(px(0.), px(0.)), grab: point(px(0.), px(0.)) };
		let mut D = DragState { press: Some(press), ..Default::default() };
		assert!(D.cancel());
		assert!(D.press.is_none());
		assert!(!D.click.allow(), "the release is not a click");
		assert!(D.click.allow());

	}
}
