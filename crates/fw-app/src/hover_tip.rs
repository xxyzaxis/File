use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::*;
use fw_ui::look::Popup;
use fw_core::Entry;
use fw_win::dock::island;
use fw_win::dock::layout::Rect;
use fw_win::dock::panel as geo;
use fw_win::git::FileState;

use crate::glass_watch::{self, PopupGlass};
use crate::theme::{self, Palette};

pub const DWELL_MS: u64 = crate::folder_view::ITEM_TIP_DELAY.as_millis() as u64;
pub const LEAVE_GRACE_MS: u64 = 120;
const LOOK_EVERY: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TipInput<K> {
	Item(Option<K>),
	Leave(K),
	Press,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TipOutput<K> {
	Nothing,
	Show(K),
	Hide,
}

#[derive(Clone, Debug)]
pub struct HoverTipMachine<K> {
	shown: Option<K>,
	dwell: Option<(K, u64)>,
	leave_due: Option<u64>,
	on_item: Option<K>,
	suppressed: Option<K>,
}

impl<K> Default for HoverTipMachine<K> {
	fn default() -> Self {
		Self { shown: None, dwell: None, leave_due: None, on_item: None, suppressed: None }
	}
}

impl<K: Clone + PartialEq> HoverTipMachine<K> {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn shown(&self) -> Option<&K> {
		self.shown.as_ref()
	}

	fn hide(&mut self) -> TipOutput<K> {

		self.dwell = None;
		self.leave_due = None;
		if self.shown.take().is_some() { TipOutput::Hide } else { TipOutput::Nothing }

	}

	pub fn dismiss(&mut self) -> TipOutput<K> {

		self.on_item = None;
		self.hide()

	}

	pub fn input(&mut self, NowMs: u64, Input: TipInput<K>) -> TipOutput<K> {
		match Input {
			TipInput::Press => {
				self.suppressed = self.on_item.clone();
				self.hide()
			}
			TipInput::Leave(K) => {
				if self.on_item.as_ref() == Some(&K) { self.input(NowMs, TipInput::Item(None)) } else { TipOutput::Nothing }
			}
			TipInput::Item(K) => {
				self.on_item = K.clone();
				if self.suppressed.is_some() && self.suppressed != K {
					self.suppressed = None;
				}
				match (self.shown.clone(), K) {
					(Some(Cur), Some(Next)) => {
						self.leave_due = None;
						self.dwell = None;
						if Cur == Next {
							TipOutput::Nothing
						} else {
							self.shown = None;
							if self.suppressed.as_ref() != Some(&Next) {
								self.dwell = Some((Next, NowMs.saturating_add(DWELL_MS)));
							}
							TipOutput::Hide
						}
					}
					(Some(_), None) => {
						self.dwell = None;
						if self.leave_due.is_none() {
							self.leave_due = Some(NowMs.saturating_add(LEAVE_GRACE_MS));
						}
						TipOutput::Nothing
					}
					(None, Some(Next)) => {
						self.leave_due = None;
						if self.suppressed.as_ref() == Some(&Next) {
							self.dwell = None;
							TipOutput::Nothing
						} else {
							self.dwell = Some((Next, NowMs.saturating_add(DWELL_MS)));
							TipOutput::Nothing
						}
					}
					(None, None) => {
						self.dwell = None;
						self.leave_due = None;
						TipOutput::Nothing
					}
				}
			}
		}
	}

	pub fn tick(&mut self, NowMs: u64) -> TipOutput<K> {

		if let Some(Due) = self.leave_due
			&& NowMs >= Due
		{
			self.leave_due = None;
			if self.on_item.is_none() {
				return self.hide();
			}
		}
		if let Some((ref K, Due)) = self.dwell
			&& NowMs >= Due
		{
			let K = K.clone();
			self.dwell = None;
			if self.on_item.as_ref() == Some(&K) && self.suppressed.as_ref() != Some(&K) {
				self.shown = Some(K.clone());
				return TipOutput::Show(K);
			}
		}
		TipOutput::Nothing

	}

	pub fn deadline(&self) -> Option<u64> {
		match (self.leave_due, self.dwell.as_ref().map(|(_, D)| *D)) {
			(Some(A), Some(B)) => Some(A.min(B)),
			(Some(A), None) => Some(A),
			(None, Some(B)) => Some(B),
			(None, None) => None,
		}
	}
}

fn text_units(S: &str) -> usize {
	S.chars()
		.map(|c| {
			let U = c as u32;
			let Wide = matches!(U, 0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x20000..=0x3FFFD);
			if Wide { 2 } else { 1 }
		})
		.sum()
}

pub fn estimate_card_size(Title: &str, Rows: &[(&'static str, String)], HasGit: bool) -> (f32, f32) {

	let LongestRow = Rows.iter().map(|(L, V)| text_units(L) + text_units(V) + 4).max().unwrap_or(0);
	let Chars = text_units(Title).max(LongestRow);
	let W = (Chars as f32 * 7.2 + 44.0).clamp(220.0, 360.0);
	let TitleLines = ((text_units(Title) as f32 * 7.8) / (W - 36.0)).ceil().clamp(1.0, 3.0);
	let RowCount = Rows.len() + usize::from(HasGit);
	let ValueW = (W - 24.0 - 96.0 - 12.0).max(60.0);
	let Wrapped: f32 = Rows.iter().map(|(_, V)| ((text_units(V) as f32 * 6.8) / ValueW).ceil().max(1.0) - 1.0).sum();
	let H = 20.0 + TitleLines * 20.0 + if RowCount > 0 { 17.0 + RowCount as f32 * 20.0 + Wrapped * 16.0 } else { 0.0 };
	(W, H.max(44.0))

}

pub fn place_tip(Cursor: (i32, i32), SizeLogical: (f32, f32), Scale: f32, Work: Rect) -> Rect {

	let S = Scale.max(0.5);
	let W = (SizeLogical.0 * S).round() as i32;
	let H = (SizeLogical.1 * S).round() as i32;
	let Ox = (14.0 * S).round() as i32;
	let Oy = (18.0 * S).round() as i32;
	let mut Left = Cursor.0 + Ox;
	if Left + W > Work.right {
		Left = Cursor.0 - W - Ox;
	}
	let mut Top = Cursor.1 + Oy;
	if Top + H > Work.bottom {
		Top = Cursor.1 - H - (8.0 * S).round() as i32;
	}
	let MaxLeft = (Work.right - W).max(Work.left);
	let MaxTop = (Work.bottom - H).max(Work.top);
	Left = Left.clamp(Work.left, MaxLeft);
	Top = Top.clamp(Work.top, MaxTop);
	Rect { left: Left, top: Top, right: Left + W, bottom: Top + H }

}

pub type ItemTipKey = (isize, String);

#[derive(Clone)]
pub struct ItemTipData {
	pub measure: Option<gpui::WeakEntity<crate::folder_view::FolderView>>,
	pub entry: Entry,
	pub path: Option<PathBuf>,
	pub folder_size: Option<String>,
	pub media: Vec<(&'static str, String)>,
	pub git: Option<FileState>,
	pub dark: bool,
	pub owner_hwnd: isize,
	pub scale: f32,
	pub work: Rect,
	pub display: Option<DisplayId>,
}

struct Made {
	handle: WindowHandle<HoverTipView>,
	hwnd: isize,
}

struct HoverTipHost {
	machine: HoverTipMachine<ItemTipKey>,
	anchor: Option<(ItemTipKey, ItemTipData)>,
	shown_data: Option<ItemTipData>,
	made: Option<Made>,
	t0: Instant,
	timer: Option<Task<()>>,
	looker: Option<Task<()>>,
	shown: bool,
	generation: u64,
}

impl Global for HoverTipHost {}

fn host_g(Cx: &mut App) -> &mut HoverTipHost {

	if !Cx.has_global::<HoverTipHost>() {
		Cx.set_global(HoverTipHost {
			machine: HoverTipMachine::new(),
			anchor: None,
			shown_data: None,
			made: None,
			t0: Instant::now(),
			timer: None,
			looker: None,
			shown: false,
			generation: 0,
		});
	}
	Cx.global_mut::<HoverTipHost>()

}

pub fn hover(Anchor: Option<(ItemTipKey, ItemTipData)>, Cx: &mut App) {

	if cfg!(target_os = "linux") {
		return;
	}
	let Input = match Anchor {
		Some((Key, Data)) => {
			host_g(Cx).anchor = Some((Key.clone(), Data));
			TipInput::Item(Some(Key))
		}
		None => TipInput::Item(None),
	};
	feed(Input, Cx);

}

pub fn hover_leave(Key: ItemTipKey, Cx: &mut App) {
	if Cx.has_global::<HoverTipHost>() {
		feed(TipInput::Leave(Key), Cx);
	}
}

pub fn update_media(Path: &PathBuf, Media: Vec<(&'static str, String)>, Cx: &mut App) {

	if !Cx.has_global::<HoverTipHost>() {
		return;
	}
	if let Some((_, ref mut D)) = Cx.global_mut::<HoverTipHost>().anchor
		&& D.path.as_ref() == Some(Path)
	{
		D.media = Media.clone();
	}
	let Some(H) = Cx.try_global::<HoverTipHost>() else { return };
	if !H.shown {
		return;
	}
	let Some(mut Data) = H.shown_data.clone().filter(|D| D.path.as_ref() == Some(Path)) else {
		return;
	};
	Data.media = Media;
	let Some(Key) = H.machine.shown().cloned() else { return };
	host_g(Cx).shown_data = Some(Data);
	Cx.defer(move |Cx| show_now(Key, true, Cx));

}

pub fn update_folder_size(Path: &PathBuf, Size: Option<String>, Cx: &mut App) {

	if !Cx.has_global::<HoverTipHost>() {
		return;
	}
	if let Some((_, ref mut D)) = Cx.global_mut::<HoverTipHost>().anchor
		&& D.path.as_ref() == Some(Path)
	{
		D.folder_size = Size.clone();
	}
	let Some(H) = Cx.try_global::<HoverTipHost>() else { return };
	if !H.shown {
		return;
	}
	let Some(mut Data) = H.shown_data.clone().filter(|D| D.path.as_ref() == Some(Path) && D.folder_size != Size) else {
		return;
	};
	Data.folder_size = Size;
	let Some(Key) = H.machine.shown().cloned() else { return };
	host_g(Cx).shown_data = Some(Data);
	Cx.defer(move |Cx| show_now(Key, true, Cx));

}

pub fn press(Cx: &mut App) {
	if Cx.has_global::<HoverTipHost>() {
		feed(TipInput::Press, Cx);
	}
}

pub fn dismiss(Cx: &mut App) {

	if !Cx.has_global::<HoverTipHost>() {
		return;
	}
	let Out = Cx.global_mut::<HoverTipHost>().machine.dismiss();
	act(Out, Cx);
	rearm(Cx);

}

pub fn shutdown(Cx: &mut App) {

	if !Cx.has_global::<HoverTipHost>() {
		return;
	}
	let Host = Cx.remove_global::<HoverTipHost>();
	if let Some(M) = Host.made {
		let _ = M.handle.update(Cx, |V, Window, Cx| {
			V.on_hidden(Cx);
			Window.remove_window();
		});
	}

}

fn feed(Input: TipInput<ItemTipKey>, Cx: &mut App) {

	let Host = host_g(Cx);
	let Now = Host.t0.elapsed().as_millis() as u64;
	let Out = Host.machine.input(Now, Input);
	act(Out, Cx);
	rearm(Cx);

}

fn act(Out: TipOutput<ItemTipKey>, Cx: &mut App) {
	match Out {
		TipOutput::Show(Key) => {
			Cx.spawn(async move |Cx| {
				Cx.update(|Cx| show_now(Key, false, Cx));
			})
			.detach();
		}
		TipOutput::Hide => {
			Cx.spawn(async move |Cx| {
				let Some((Handle, Hwnd)) = Cx.update(hide_begin) else { return };
				geo::hide(Hwnd);
				Cx.update(|Cx| {
					let _ = Handle.update(Cx, |V, _, Cx| V.on_hidden(Cx));
				});
			})
			.detach();
		}
		TipOutput::Nothing => {}
	}
}

fn rearm(Cx: &mut App) {

	let (Due, Now) = {
		let Host = host_g(Cx);
		(Host.machine.deadline(), Host.t0.elapsed().as_millis() as u64)
	};
	let Timer = Due.map(|Due| {
		let Wait = Due.saturating_sub(Now);
		Cx.spawn(async move |Cx| {
			Cx.background_executor().timer(Duration::from_millis(Wait)).await;
			Cx.update(tick);
		})
	});
	host_g(Cx).timer = Timer;

}

fn tick(Cx: &mut App) {

	let Some(Host) = Cx.try_global::<HoverTipHost>() else { return };
	let Now = Host.t0.elapsed().as_millis() as u64;
	let Out = Cx.global_mut::<HoverTipHost>().machine.tick(Now);
	act(Out, Cx);
	rearm(Cx);

}

fn ensure_window(Data: &ItemTipData, Cx: &mut App) -> Option<(WindowHandle<HoverTipView>, isize)> {

	if let Some(M) = Cx.try_global::<HoverTipHost>().and_then(|H| H.made.as_ref()).cloned()
		&& M.handle.update(Cx, |_, _, _| ()).is_ok()
	{
		return Some((M.handle, M.hwnd));
	}
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(260.), px(120.))))),
		display_id: Data.display,
		titlebar: None,
		focus: false,
		show: false,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: WindowBackgroundAppearance::Transparent,
		..Default::default()
	};
	let Handle = Cx.open_window_sync(Opts, move |_, Cx| Cx.new(|_| HoverTipView::new())).ok()?;
	let Hwnd = Handle
		.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window))
		.ok()
		.filter(|H| *H != 0)?;
	if let Err(E) = island::make_popup(Hwnd) {
		log::warn!("hover_tip: could not style popup window: {E:#}");
	}
	fw_win::window::set_click_through(Hwnd);
	crate::glass::keep_out_of_capture(Hwnd);
	host_g(Cx).made = Some(Made { handle: Handle, hwnd: Hwnd });
	Some((Handle, Hwnd))

}

impl Clone for Made {
	fn clone(&self) -> Self {
		Self { handle: self.handle, hwnd: self.hwnd }
	}
}

fn show_now(Key: ItemTipKey, IsSwap: bool, Cx: &mut App) {

	let Some(H) = Cx.try_global::<HoverTipHost>() else { return };
	if H.machine.shown() != Some(&Key) {
		return;
	}
	if crate::fluent_menu::is_open(Cx) {
		dismiss(Cx);
		return;
	}
	let Some(Data) = H
		.anchor
		.as_ref()
		.filter(|(K, _)| K == &Key)
		.map(|(_, D)| D.clone())
		.or_else(|| IsSwap.then(|| H.shown_data.clone()).flatten())
	else {
		return;
	};
	if Data.owner_hwnd == 0 || fw_win::dock::foreground_root() != Data.owner_hwnd {
		dismiss(Cx);
		return;
	}
	let Some((Handle, Hwnd)) = ensure_window(&Data, Cx) else { return };
	let Some(Cursor) = geo::cursor() else {
		dismiss(Cx);
		return;
	};
	let Rows = match Data.path.as_ref() {
		Some(P) => crate::preview::item_property_rows(P, &Data.entry, Data.folder_size.clone(), &Data.media),
		None => Vec::new(),
	};
	let SizeLogical = estimate_card_size(Data.entry.shown(), &Rows, Data.git.is_some());
	let (Scale, Work) = (Data.scale, Data.work);
	let Generation = {
		let Host = host_g(Cx);
		Host.generation += 1;
		Host.shown = true;
		Host.shown_data = Some(Data.clone());
		Host.generation
	};
	let OwnerHwnd = Data.owner_hwnd;
	let Dark = Data.dark;
	if !IsSwap && let (Some(List), Some(Path)) = (Data.measure.clone(), Data.path.clone()) {
		let _ = List.update(Cx, |V, Cx| V.hover_card_opened(&Path, Cx));
	}
	let _ = Handle.update(Cx, |V, _, Cx| V.set_data(Data, SizeLogical.0, Generation, Cx));
	Cx.spawn(async move |Cx| {
		let _ = Handle.update(Cx, |_, Window, _| Window.refresh());
		Cx.background_executor().timer(Duration::from_millis(17)).await;
		if Cx.update(|Cx| {
			Cx.try_global::<HoverTipHost>().is_none_or(|H| H.generation != Generation)
				|| crate::fluent_menu::is_open(Cx)
				|| fw_win::dock::foreground_root() != OwnerHwnd
		}) {
			return;
		}
		let Measured = Handle.update(Cx, |V, _, _| V.measured(Generation)).ok().flatten();
		let H = Measured.map_or(SizeLogical.1, window_height_for);
		let rect = place_tip(Cursor, (SizeLogical.0, H), Scale, Work);
		fw_win::window::set_dark_mode(Hwnd, Dark);
		if Measured.is_none() {
			fw_win::window::set_cloaked(Hwnd, true);
			geo::show_at(Hwnd, rect);
			let _ = Handle.update(Cx, |_, Window, _| Window.refresh());
			Cx.background_executor().timer(Duration::from_millis(34)).await;
			let After = Handle.update(Cx, |V, _, _| V.measured(Generation)).ok().flatten();
			let (SameGeneration, Current) = Cx.update(|Cx| {
				Cx.try_global::<HoverTipHost>().map_or((false, false), |H| (H.generation == Generation, H.generation == Generation && H.shown))
			});
			if let Some(M) = After.filter(|_| Current).map(window_height_for).filter(|M| (M - H).abs() >= 1.0) {
				geo::show_at(Hwnd, place_tip(Cursor, (SizeLogical.0, M), Scale, Work));
			}
			if SameGeneration {
				fw_win::window::set_cloaked(Hwnd, false);
			}
		} else {
			fw_win::window::set_cloaked(Hwnd, false);
			geo::show_at(Hwnd, rect);
		}
		let Liquid = crate::glass::liquid(OwnerHwnd);
		let _ = Handle.update(Cx, |V, _, Cx| V.on_shown(Hwnd, Dark, Liquid, Cx));
		Cx.update(|Cx| start_looking(Generation, OwnerHwnd, Cx));
	})
	.detach();

}

fn hide_begin(Cx: &mut App) -> Option<(WindowHandle<HoverTipView>, isize)> {

	let H = Cx.try_global::<HoverTipHost>()?;
	if H.machine.shown().is_some() || !H.shown {
		return None;
	}
	let Made = H.made.as_ref()?;
	let (Handle, Hwnd) = (Made.handle, Made.hwnd);
	let H = Cx.global_mut::<HoverTipHost>();
	H.shown = false;
	let Gone = H.shown_data.take();
	H.generation += 1;
	H.looker = None;
	if let Some(D) = Gone
		&& let (Some(List), Some(Path)) = (D.measure, D.path)
	{
		let _ = List.update(Cx, |V, Cx| V.hover_card_closed(&Path, Cx));
	}
	Some((Handle, Hwnd))

}

fn start_looking(Generation: u64, OwnerHwnd: isize, Cx: &mut App) {

	let Task = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(LOOK_EVERY).await;
			if !Cx.update(|Cx| look_once(Generation, OwnerHwnd, Cx)) {
				break;
			}
		}
	});
	let Host = host_g(Cx);
	if Host.generation == Generation {
		Host.looker = Some(Task);
	}

}

fn look_once(Generation: u64, OwnerHwnd: isize, Cx: &mut App) -> bool {

	let Some(H) = Cx.try_global::<HoverTipHost>() else { return false };
	if !H.shown || H.generation != Generation {
		return false;
	}
	if crate::fluent_menu::is_open(Cx) || fw_win::dock::foreground_root() != OwnerHwnd {
		dismiss(Cx);
		return false;
	}
	if let (Some(c), Some([L, T, R, B])) = (geo::cursor(), fw_win::window::rect_of(OwnerHwnd)) {
		if c.0 < L || c.0 >= R || c.1 < T || c.1 >= B {
			dismiss(Cx);
			return false;
		}
	}
	true

}

fn window_height_for(ContentH: f32) -> f32 {
	(ContentH + 18.0).ceil()
}

pub struct HoverTipView {
	data: Option<ItemTipData>,
	glass: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	tip_w: f32,
	generation: u64,
	probe: Rc<Cell<Option<(u64, f32)>>>,
}

impl HoverTipView {
	fn new() -> Self {
		Self { data: None, glass: None, _watch: None, tip_w: 220.0, generation: 0, probe: Rc::new(Cell::new(None)) }
	}

	fn set_data(&mut self, Data: ItemTipData, TipW: f32, Generation: u64, Cx: &mut Context<Self>) {

		self.data = Some(Data);
		self.tip_w = TipW;
		self.generation = Generation;
		self.probe.set(None);
		Cx.notify();

	}

	fn measured(&self, Generation: u64) -> Option<f32> {
		self.probe.get().filter(|(G, _)| *G == Generation).map(|(_, H)| H)
	}

	fn on_shown(&mut self, Hwnd: isize, Dark: bool, Liquid: bool, Cx: &mut Context<Self>) {

		if Liquid && self.glass.is_none() {
			self.glass = Some(PopupGlass::start(Hwnd, Dark));
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.glass.as_mut()));
		} else if !Liquid && self.glass.is_some() {
			self.glass = None;
			self._watch = None;
		}
		Cx.notify();

	}

	fn on_hidden(&mut self, Cx: &mut Context<Self>) {

		self.glass = None;
		self._watch = None;
		self.data = None;
		Cx.notify();

	}
}

impl Render for HoverTipView {
	fn render(&mut self, Window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {

		let Some(D) = &self.data else {
			return div().size_full().into_any_element();
		};
		let P = Palette::for_window(Window);
		let Surface = if self.glass.is_some() { Popup::Glass } else { Popup::Card };
		let Card = crate::folder_view::item_tip_card(&D.entry, D.path.as_ref(), D.folder_size.clone(), &D.media, D.git, &P, Window, self.tip_w);
		let Probe = self.probe.clone();
		let Generation = self.generation;
		div()
			.size_full()
			.flex()
			.flex_col()
			.items_start()
			.rounded(theme::RADIUS)
			.bg(P.popup_fill(Surface, self.glass.as_ref()))
			.border_1()
			.border_color(P.border)
			.px(px(10.))
			.py(px(8.))
			.child(
				div()
					.relative()
					.w(px(self.tip_w - 22.))
					.flex_shrink_0()
					.child(
						canvas(
							move |B, _, _| Probe.set(Some((Generation, f32::from(B.size.height)))),
							|_, _, _, _| {},
						)
						.absolute()
						.top_0()
						.left_0()
						.size_full(),
					)
					.child(Card),
			)
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn a_chinese_card_is_measured_wide_enough() {

		assert_eq!(super::text_units("ab"), 2);
		assert_eq!(super::text_units("文件"), 4);
		let (Latin, _) = super::estimate_card_size("abcdefghijklmnopqrst", &[], false);
		let (Chinese, _) = super::estimate_card_size("文件夹文件夹文件夹文件夹文件夹文件夹文件夹", &[], false);
		assert!(Chinese > Latin);

	}

	use super::{DWELL_MS as D, HoverTipMachine, Rect, TipInput, TipOutput, estimate_card_size, place_tip};

	#[test]
	fn a_long_path_makes_the_card_taller() {

		let Short = estimate_card_size("resources", &[("Тип", "Папка".into()), ("Расположение", r"C:\Cloud".into())], false);
		let Long = estimate_card_size(
			"resources",
			&[("Тип", "Папка".into()), ("Расположение", r"C:\Cloud\Yandex.Disk\Protocol2077\CFxOwl\txData\resources\more\and\more".into())],
			false,
		);
		assert!(Long.1 >= Short.1 + 16.0, "{Short:?} {Long:?}");

	}

	#[test]
	fn window_height_adds_padding_and_border_and_rounds_up() {

		assert_eq!(super::window_height_for(100.0), 118.0);
		assert_eq!(super::window_height_for(100.2), 119.0);

	}

	#[test]
	fn dwell_opens_after_the_dwell_and_not_before() {

		let mut M = HoverTipMachine::new();
		assert_eq!(M.input(0, TipInput::Item(Some(1))), TipOutput::Nothing);
		assert_eq!(M.tick(D - 1), TipOutput::Nothing);
		assert_eq!(M.tick(D), TipOutput::Show(1));
		assert_eq!(M.shown(), Some(&1));

	}

	#[test]
	fn dismiss_cancels_pending_and_visible_cards() {

		let mut M = HoverTipMachine::new();
		M.input(0, TipInput::Item(Some(1)));
		assert_eq!(M.dismiss(), TipOutput::Nothing);
		assert_eq!(M.tick(D), TipOutput::Nothing);
		M.input(D, TipInput::Item(Some(1)));
		assert_eq!(M.tick(2 * D), TipOutput::Show(1));
		assert_eq!(M.dismiss(), TipOutput::Hide);
		assert_eq!(M.tick(3 * D), TipOutput::Nothing);

	}

	#[test]
	fn moving_to_another_item_hides_at_once_and_waits_the_dwell_again() {

		let mut M = HoverTipMachine::new();
		M.input(0, TipInput::Item(Some(1)));
		assert_eq!(M.tick(D), TipOutput::Show(1));
		assert_eq!(M.input(D + 20, TipInput::Item(Some(2))), TipOutput::Hide);
		assert_eq!(M.shown(), None);
		assert_eq!(M.tick(D + 20 + D - 1), TipOutput::Nothing);
		assert_eq!(M.tick(D + 20 + D), TipOutput::Show(2));
		assert_eq!(M.shown(), Some(&2));

	}

	#[test]
	fn brief_gap_keeps_the_card_but_the_next_item_hides_it_and_a_long_gap_hides() {

		let mut M = HoverTipMachine::new();
		M.input(0, TipInput::Item(Some(1)));
		assert_eq!(M.tick(D), TipOutput::Show(1));
		assert_eq!(M.input(D + 50, TipInput::Item(None)), TipOutput::Nothing);
		assert_eq!(M.tick(D + 120), TipOutput::Nothing);
		assert_eq!(M.input(D + 130, TipInput::Item(Some(2))), TipOutput::Hide);
		assert_eq!(M.input(D + 200, TipInput::Item(None)), TipOutput::Nothing);
		assert_eq!(M.tick(D + 320), TipOutput::Nothing);

		let mut M = HoverTipMachine::new();
		M.input(0, TipInput::Item(Some(1)));
		assert_eq!(M.tick(D), TipOutput::Show(1));
		assert_eq!(M.input(D + 50, TipInput::Item(None)), TipOutput::Nothing);
		assert_eq!(M.tick(D + 170), TipOutput::Hide);

	}

	#[test]
	fn a_late_leave_of_the_old_item_does_not_cancel_the_new_items_wait() {

		let mut M = HoverTipMachine::new();
		M.input(0, TipInput::Item(Some(1)));
		assert_eq!(M.tick(D), TipOutput::Show(1));
		assert_eq!(M.input(D + 20, TipInput::Item(Some(2))), TipOutput::Hide);
		assert_eq!(M.input(D + 20, TipInput::Leave(1)), TipOutput::Nothing);
		assert_eq!(M.tick(2 * D + 20), TipOutput::Show(2));
		assert_eq!(M.input(2 * D + 30, TipInput::Leave(2)), TipOutput::Nothing);
		assert_eq!(M.tick(2 * D + 150), TipOutput::Hide);

	}

	#[test]
	fn press_hides_and_suppresses_until_leave() {

		let mut M = HoverTipMachine::new();
		M.input(0, TipInput::Item(Some(1)));
		assert_eq!(M.tick(D), TipOutput::Show(1));
		assert_eq!(M.input(D + 10, TipInput::Press), TipOutput::Hide);
		M.input(D + 20, TipInput::Item(Some(1)));
		assert_eq!(M.tick(D + 500), TipOutput::Nothing);
		M.input(D + 510, TipInput::Item(Some(2)));
		assert_eq!(M.tick(2 * D + 510), TipOutput::Show(2));

	}

	#[test]
	fn place_tip_flips_and_clamps_within_monitor_work_area() {

		let Work = Rect { left: 1920, top: 0, right: 3840, bottom: 1040 };
		let R = place_tip((3800, 1020), (300.0, 140.0), 1.0, Work);
		assert!(R.right <= Work.right && R.left >= Work.left);
		assert!(R.bottom <= Work.bottom && R.top >= Work.top);

	}
}
