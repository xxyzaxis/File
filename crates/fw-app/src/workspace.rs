#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;
use crate::t;
use std::path::{Path, PathBuf};

use fw_ui::scrollbar::{Scrollbar, ScrollbarMode};
use fw_ui::{Icon, IconName as L, tokens::{icon, scroll, toolbar}};
use fw_ui::input::{InputEvent, InputState};
use gpui::*;
use fw_core::{Location, format};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::actions::*;
use crate::folder_view::{FolderEvent, FolderView, GridStyle, ViewMode};
use crate::image_cache::ImageCache;
use crate::preview::Preview;
use crate::places::{self, Places};
use crate::settings::InactiveTabStyle;
use crate::theme::{self, Palette};

#[path = "sidebar_tree.rs"]
pub(crate) mod sidebar_tree;
#[path = "preview_dock.rs"]
mod preview_dock;
#[cfg(windows)]
#[path = "cloud_preview.rs"]
mod cloud_preview;
#[cfg(windows)]
#[path = "device_preview.rs"]
mod device_preview;
#[path = "address_cmd.rs"]
mod address_cmd;
#[path = "sidebar_groups_view.rs"]
mod sidebar_groups_view;
#[path = "projects_view.rs"]
mod projects_view;
#[path = "filter_strip.rs"]
pub(crate) mod filter_strip;

#[path = "drive_picker.rs"]
mod drive_picker;

#[path = "bookmarks_bar.rs"]
mod bookmarks_bar;

#[derive(Clone)]
struct PinDrag {
	ix: usize,
	path: PathBuf,
	title: SharedString,
}

impl Render for PinDrag {
	fn render(&mut self, Window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {

		let p = Palette::for_window(Window);
		div()
			.px_3()
			.py_1p5()
			.rounded(theme::RADIUS)
			.bg(p.card_bg)
			.border_1()
			.border_color(p.accent)
			.text_sm()
			.text_color(p.text)
			.shadow_md()
			.child(self.title.clone())

	}
}

#[derive(Clone)]
struct RecyclePinDrag {
	ix: usize,
}

impl Render for RecyclePinDrag {
	fn render(&mut self, Window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {

		let p = Palette::for_window(Window);
		div().px_3().py_1p5().rounded(theme::RADIUS).bg(p.card_bg).border_1().border_color(p.accent)
			.text_sm().text_color(p.text).shadow_md().child(t!("Geri Dönüşüm Kutusu"))

	}
}

#[derive(Clone)]
struct TabDrag {
	ix: usize,
	title: SharedString,
	location: Location,
	icon: L,
	windows_home: bool,
	pinned: bool,
	pill: Size<Pixels>,
}

fn tab_drag_popup_rect(Cursor: (i32, i32), CursorOffset: Point<Pixels>, Pill: Size<Pixels>, Scale: f32) -> fw_win::dock::layout::Rect {

	let Ox = f32::from(CursorOffset.x).clamp(0., f32::from(Pill.width));
	let Oy = f32::from(CursorOffset.y).clamp(0., f32::from(Pill.height));
	let X = Cursor.0 - (Ox * Scale).round() as i32;
	let Y = Cursor.1 - (Oy * Scale).round() as i32;
	let w = (f32::from(Pill.width) * Scale).ceil().max(1.) as i32;
	let h = (f32::from(Pill.height) * Scale).ceil().max(1.) as i32;
	fw_win::dock::layout::Rect::from_xywh(X, Y, w, h)

}

struct TabDragPopupView {
	title: SharedString,
	icon: L,
	windows_home: bool,
	pinned: bool,
}

impl Render for TabDragPopupView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let p = Palette::for_window(Window);
		let Centered = Cx.global::<crate::settings::Settings>().tab_title_centered;
		let Leading: AnyElement = if self.windows_home {
			crate::icons::windows_home_icon(icon::SM)
		} else {
			Icon::new(self.icon).size(icon::SM).text_color(p.accent).into_any_element()
		};
		h_flex()
			.size_full()
			.px_3()
			.gap_2()
			.items_center()
			.when(self.pinned, |D| D.px(px(0.)).justify_center())
			.when(Centered, |D| D.justify_center())
			.rounded(theme::RADIUS)
			.bg(p.tab_active)
			.border_1()
			.border_color(p.accent)
			.text_sm()
			.text_color(p.text)
			.child(Leading)
			.when(!self.pinned, |D| {
				D.child(div().when(!Centered, |D| D.flex_1()).min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(self.title.clone()))
			})

	}
}

struct SnappedTab {
	hwnd: isize,
	handle: AnyWindowHandle,
	ws: WeakEntity<Workspace>,
	tab_ix: usize,
	prev_active: usize,
	scale: f32,
	added: bool,
	rect: [i32; 4],
}

fn tab_bar_snap_hit(Cursor: (i32, i32), WinRect: [i32; 4], Scale: f32, AlreadySnapped: bool) -> bool {
	if AlreadySnapped {
		let PadX = (16.0 * Scale).round() as i32;
		let PadTop = (16.0 * Scale).round() as i32;
		let PadBot = (64.0 * Scale).round() as i32;
		Cursor.0 >= WinRect[0] - PadX
			&& Cursor.0 < WinRect[2] + PadX
			&& Cursor.1 >= WinRect[1] - PadTop
			&& Cursor.1 < WinRect[1] + PadBot
	} else {
		let BandH = (44.0 * Scale).round() as i32;
		Cursor.0 >= WinRect[0] && Cursor.0 < WinRect[2] && Cursor.1 >= WinRect[1] && Cursor.1 < WinRect[1] + BandH
	}
}

fn tab_column_snap_hit(Cursor: (i32, i32), WinRect: [i32; 4], Scale: f32, ColumnW: f32, AlreadySnapped: bool) -> bool {

	let Right = WinRect[0] + (ColumnW * Scale).round() as i32;
	if AlreadySnapped {
		let Pad = (16.0 * Scale).round() as i32;
		let PadIn = (20.0 * Scale).round() as i32;
		Cursor.0 >= WinRect[0] - Pad && Cursor.0 < Right + PadIn && Cursor.1 >= WinRect[1] - Pad && Cursor.1 < WinRect[3] + Pad
	} else {
		Cursor.0 >= WinRect[0] && Cursor.0 < Right && Cursor.1 >= WinRect[1] && Cursor.1 < WinRect[3]
	}

}

fn tab_snap_slot_from_widths(RelXLogical: f32, Widths: &[f32], CurrentIx: Option<usize>, PinnedCount: usize, ScrollX: f32) -> usize {

	let StartX = f32::from(fw_ui::tokens::caption::START) + TITLEBAR_LEAD + 4.0f32 + ScrollX;
	if Widths.is_empty() {
		return PinnedCount;
	}
	let mut Lefts = Vec::with_capacity(Widths.len());
	let mut X = StartX;
	for &w in Widths {
		Lefts.push(X);
		X += w + 4.0f32;
	}
	if let Some(Cur) = CurrentIx {
		let Cur = Cur.min(Widths.len() - 1);
		if Cur > PinnedCount && RelXLogical < Lefts[Cur - 1] + Widths[Cur - 1] * 0.5 {
			return Cur - 1;
		}
		if Cur + 1 < Widths.len() && RelXLogical > Lefts[Cur + 1] + Widths[Cur + 1] * 0.5 {
			return Cur + 1;
		}
		return Cur;
	}
	for I in PinnedCount..Widths.len() {
		if RelXLogical < Lefts[I] + Widths[I] * 0.5 {
			return I;
		}
	}
	Widths.len()

}

fn vtab_snap_slot(RelYLogical: f32, HeaderH: f32, TabCount: usize, CurrentIx: Option<usize>, PinnedCount: usize, ScrollY: f32) -> usize {

	const GAP: f32 = 4.0;
	if TabCount == 0 {
		return PinnedCount;
	}
	let ListTop = HeaderH + VTAB_ROW_H + GAP + ScrollY;
	let Line = if PinnedCount > 0 && PinnedCount < TabCount { 1.0 + 4.0 + 4.0 + GAP } else { 0.0 };
	let Middle = |I: usize| ListTop + I as f32 * (VTAB_ROW_H + GAP) + if I >= PinnedCount { Line } else { 0.0 } + VTAB_ROW_H * 0.5;
	if let Some(Cur) = CurrentIx {
		let Cur = Cur.min(TabCount - 1);
		if Cur > PinnedCount && RelYLogical < Middle(Cur - 1) {
			return Cur - 1;
		}
		if Cur + 1 < TabCount && RelYLogical > Middle(Cur + 1) {
			return Cur + 1;
		}
		return Cur;
	}
	(PinnedCount..TabCount).find(|&I| RelYLogical < Middle(I)).unwrap_or(TabCount)

}

fn reorder_snapped_tab(Snap: &mut SnappedTab, Cursor: (i32, i32), Cx: &mut App) {

	if !Snap.added {
		return;
	}
	let Some(Ws) = Snap.ws.upgrade() else { return };
	let RelX = (Cursor.0 - Snap.rect[0]) as f32 / Snap.scale;
	let RelY = (Cursor.1 - Snap.rect[1]) as f32 / Snap.scale;
	let _ = Snap.handle.update(Cx, |_, w, Cx| {
		Ws.update(Cx, |Ws, Cx| {
			let pinned = Ws.tabs.iter().take_while(|t| t.pinned).count();
			let Scroll = Ws.tab_scroll.offset();
			let slot = match Ws.tab_column_w(Cx) {
				Some(_) => vtab_snap_slot(RelY, f32::from(theme::titlebar_h()), Ws.tabs.len(), Some(Snap.tab_ix), pinned, f32::from(Scroll.y)),
				None => tab_snap_slot_from_widths(RelX, &Ws.tab_widths, Some(Snap.tab_ix), pinned, f32::from(Scroll.x)),
			};
			if slot != Snap.tab_ix && Snap.tab_ix < Ws.tabs.len() && slot < Ws.tabs.len() {
				Ws.move_tab(Snap.tab_ix, slot, w, Cx);
				Snap.tab_ix = slot;
			}
		});
	});

}

fn revert_snapped_tab(Snap: SnappedTab, Cx: &mut App) {

	let Some(Ws) = Snap.ws.upgrade() else { return };
	let _ = Snap.handle.update(Cx, |_, Window, Cx| {
		Ws.update(Cx, |Ws, Cx| {
			if Snap.added {
				Ws.remove_snapped_tab(Snap.tab_ix, Snap.prev_active, Window, Cx);
			} else if Snap.prev_active < Ws.tabs.len() {
				Ws.activate(Snap.prev_active, Window, Cx);
			}
		});
	});

}

#[derive(Default)]
struct TabDragPopupHost {
	made: Option<(WindowHandle<TabDragPopupView>, isize)>,
	shown: bool,
	generation: u64,
	cursor_offset: Point<Pixels>,
	pill: Size<Pixels>,
	perf_mode: bool,
	last_cursor: Option<(i32, i32)>,
	last_move: Option<std::time::Instant>,
	snapped: Option<SnappedTab>,
	hovered_target: Option<WeakEntity<Workspace>>,
	_tracker: Option<Task<()>>,
}

impl Global for TabDragPopupHost {}

fn set_tab_drag_hover(Target: Option<WeakEntity<Workspace>>, Cx: &mut App) {

	if !Cx.has_global::<TabDragPopupHost>() {
		return;
	}
	if Cx.global::<TabDragPopupHost>().hovered_target == Target {
		return;
	}
	let Old = std::mem::replace(&mut Cx.global_mut::<TabDragPopupHost>().hovered_target, Target.clone());
	if let Some(Ws) = Old.and_then(|w| w.upgrade()) {
		Ws.update(Cx, |Ws, Cx| {
			Ws.ext_tab_drag_over = false;
			Cx.notify();
		});
	}
	if let Some(Ws) = Target.and_then(|w| w.upgrade()) {
		Ws.update(Cx, |Ws, Cx| {
			Ws.ext_tab_drag_over = true;
			Cx.notify();
		});
	}

}

fn tab_drag_move_allowed(PerfMode: bool, LastMove: Option<std::time::Instant>, Now: std::time::Instant) -> bool {
	!PerfMode || LastMove.is_none_or(|t| Now.saturating_duration_since(t) >= std::time::Duration::from_millis(16))
}

fn take_tab_drag_state(Cx: &mut App) -> (Option<isize>, Option<SnappedTab>) {

	if !Cx.has_global::<TabDragPopupHost>() {
		return (None, None);
	}
	set_tab_drag_hover(None, Cx);
	let h = Cx.global_mut::<TabDragPopupHost>();
	h.generation += 1;
	h.shown = false;
	h.last_cursor = None;
	h.last_move = None;
	h._tracker = None;
	(h.made.map(|(_, Hwnd)| Hwnd), h.snapped.take())

}

fn hide_tab_drag_popup(Cx: &mut App) {

	let (Hwnd, Snapped) = take_tab_drag_state(Cx);
	if let Some(Snap) = Snapped {
		revert_snapped_tab(Snap, Cx);
	}
	if let Some(Hwnd) = Hwnd {
		Cx.spawn(async move |_| fw_win::dock::panel::hide(Hwnd)).detach();
	}

}

enum TabDragStep {
	Stop,
	SnapTarget(isize),
	ShowPill(fw_win::dock::layout::Rect),
	Noop,
}

fn show_tab_drag_popup(
	Drag: TabDrag,
	CursorOffset: Point<Pixels>,
	OwnerHwnd: isize,
	OwnerHandle: AnyWindowHandle,
	DisplayId: Option<DisplayId>,
	Dark: bool,
	Cx: &mut App,
) {

	let TabDrag { title: Title, location: Loc, icon, windows_home: WindowsHome, pinned, pill: Pill, .. } = Drag;
	let PerfMode = Cx.global::<crate::settings::Settings>().dock_performance;
	if Cx.try_global::<TabDragPopupHost>().is_none() {
		Cx.set_global(TabDragPopupHost::default());
	}
	let (_, OldSnapped) = take_tab_drag_state(Cx);
	if let Some(Old) = OldSnapped {
		revert_snapped_tab(Old, Cx);
	}
	let Generation = {
		let h = Cx.global_mut::<TabDragPopupHost>();
		h.generation += 1;
		h.shown = false;
		h.cursor_offset = CursorOffset;
		h.pill = Pill;
		h.perf_mode = PerfMode;
		h.last_cursor = None;
		h.last_move = None;
		h.generation
	};
	let Task = Cx.spawn(async move |Cx| {
		let Ready: Option<(WindowHandle<TabDragPopupView>, isize, bool)> = Cx.update(|Cx| {
			if Cx.try_global::<TabDragPopupHost>().is_none_or(|h| h.generation != Generation) || !Cx.has_active_drag() {
				return None;
			}
			if let Some((Handle, Hwnd)) = Cx.global::<TabDragPopupHost>().made
				&& Handle.update(Cx, |_, _, _| ()).is_ok()
			{
				return Some((Handle, Hwnd, false));
			}
			let MakeOpts = |Disp| WindowOptions {
				window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), Pill))),
				display_id: Disp,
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
			let Handle = Cx
				.open_window_sync(MakeOpts(DisplayId), move |_, Cx| {
					Cx.new(|_| TabDragPopupView { title: SharedString::default(), icon: L::Folder, windows_home: false, pinned: false })
				})
				.or_else(|E| {
					log::warn!("tab_drag_popup: open_window failed ({E:#}), retrying without display_id");
					Cx.open_window_sync(MakeOpts(None), move |_, Cx| {
						Cx.new(|_| TabDragPopupView { title: SharedString::default(), icon: L::Folder, windows_home: false, pinned: false })
					})
				})
				.map_err(|E| log::warn!("tab_drag_popup: open_window retry failed: {E:#}"))
				.ok()?;
			let Hwnd = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).ok().filter(|h| *h != 0)?;
			Cx.global_mut::<TabDragPopupHost>().made = Some((Handle, Hwnd));
			Some((Handle, Hwnd, true))
		});
		let Some((Handle, Hwnd, Created)) = Ready else { return };
		if Created {
			let _ = fw_win::dock::island::make_popup(Hwnd);
			fw_win::window::set_click_through(Hwnd);
		}
		let _ = Cx.update(|Cx| {
			let _ = Handle.update(Cx, |v, Window, Cx| {
				v.title = Title;
				v.icon = icon;
				v.windows_home = WindowsHome;
				v.pinned = pinned;
				Cx.notify();
				Window.refresh();
			});
		});
		fw_win::window::set_dark_mode(Hwnd, Dark);
		if Created {
			Cx.background_executor().timer(std::time::Duration::from_millis(17)).await;
		}
		let mut SnappedHwnd: isize = 0;
		let mut ButtonUpSince: Option<std::time::Instant> = None;
		let mut SawOwnerFg = false;
		loop {
			let ButtonLost = if fw_win::dock::panel::any_button_down() {
				ButtonUpSince = None;
				false
			} else {
				ButtonUpSince.get_or_insert_with(std::time::Instant::now).elapsed() >= std::time::Duration::from_millis(150)
			};
			let Fg = fw_win::dock::foreground_root();
			if OwnerHwnd != 0 && Fg == OwnerHwnd {
				SawOwnerFg = true;
			}
			let FgLost = SawOwnerFg && OwnerHwnd != 0 && Fg != 0 && Fg != OwnerHwnd && Fg != Hwnd;
			let ExternalCancel = FgLost || ButtonLost || fw_win::dock::dragkeys::escape_down();
			let Cursor = fw_win::dock::panel::cursor();
			let Under = Cursor.map_or(0, |c| fw_win::window::root_window_at_screen_excluding(c.0, c.1, Hwnd));
			let UnderRect = (Under != 0 && Under != OwnerHwnd).then(|| fw_win::window::rect_of(Under)).flatten();
			let SnappedRect = (SnappedHwnd != 0).then(|| fw_win::window::rect_of(SnappedHwnd)).flatten();
			let (Step, NextSnapped): (TabDragStep, isize) = Cx.update(|Cx| {
				let Active = Cx.has_active_drag();
				if !Cx.has_global::<TabDragPopupHost>() {
					return (TabDragStep::Stop, 0);
				}
				let Stop = Cx.global::<TabDragPopupHost>().generation != Generation || !Active || ExternalCancel;
				if Stop {
					set_tab_drag_hover(None, Cx);
					let Snapped = {
						let h = Cx.global_mut::<TabDragPopupHost>();
						h.shown = false;
						h.snapped.take()
					};
					if ExternalCancel {
						if let Some(Snap) = Snapped {
							revert_snapped_tab(Snap, Cx);
						}
						if Active {
							TAB_DRAGGED.store(-1, std::sync::atomic::Ordering::Relaxed);
							let _ = OwnerHandle.update(Cx, |_, Window, Cx| {
								Cx.stop_active_drag(Window);
							});
						}
					} else if let Some(Snap) = Snapped {
						Cx.global_mut::<TabDragPopupHost>().snapped = Some(Snap);
					}
					return (TabDragStep::Stop, 0);
				}
				let Some(c) = Cursor else { return (TabDragStep::Noop, SnappedHwnd) };
				let Now = std::time::Instant::now();
				if let Some(mut Snap) = Cx.global_mut::<TabDragPopupHost>().snapped.take() {
					if let Some(r) = SnappedRect
						&& let Some(TWs) = Snap.ws.upgrade()
						&& match TWs.read(Cx).tab_column_w(Cx) {
							Some(ColumnW) => tab_column_snap_hit(c, r, Snap.scale, ColumnW, true),
							None => tab_bar_snap_hit(c, r, Snap.scale, true),
						}
					{
						Snap.rect = r;
						reorder_snapped_tab(&mut Snap, c, Cx);
						let HwndKeep = Snap.hwnd;
						Cx.global_mut::<TabDragPopupHost>().snapped = Some(Snap);
						return (TabDragStep::Noop, HwndKeep);
					}
					revert_snapped_tab(Snap, Cx);
					let MonScale = fw_win::window::scale_at_screen(c.0, c.1);
					let h = Cx.global_mut::<TabDragPopupHost>();
					h.shown = true;
					h.last_cursor = Some(c);
					h.last_move = Some(Now);
					return (TabDragStep::ShowPill(tab_drag_popup_rect(c, h.cursor_offset, h.pill, MonScale)), 0);
				}
				let mut HoveredWs: Option<WeakEntity<Workspace>> = None;
				if Under != 0
					&& Under != OwnerHwnd
					&& let Some(r) = UnderRect
				{
					let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
					let Target = List.into_iter().find_map(|(THandle, TWs)| {
						let Up = TWs.upgrade().filter(|w| w.read(Cx).picker.is_none())?;
						let (THwnd, TScale) = THandle
							.update(Cx, |_, w, _| (crate::look::window::hwnd_of(w), w.scale_factor().max(0.01)))
							.ok()?;
						(THwnd == Under).then_some((THandle, TWs, Up, TScale))
					});
					if let Some((THandle, TWsWeak, TWs, TScale)) = Target {
						let ColumnW = TWs.read(Cx).tab_column_w(Cx);
						let OverTabs = match ColumnW {
							Some(w) => tab_column_snap_hit(c, r, TScale, w, false),
							None => tab_bar_snap_hit(c, r, TScale, false),
						};
						if OverTabs {
							let RelX = (c.0 - r[0]) as f32 / TScale;
							let RelY = (c.1 - r[1]) as f32 / TScale;
							let LocClone = Loc.clone();
							let SnapInfo = THandle
								.update(Cx, |_, w, Cx| {
									TWs.update(Cx, |Ws, Cx| {
										let PrevActive = Ws.active;
										let Before = Ws.tabs.len();
										let PinnedCnt = Ws.tabs.iter().take_while(|t| t.pinned).count();
										let Scroll = Ws.tab_scroll.offset();
										let WantSlot = match ColumnW {
											Some(_) => vtab_snap_slot(RelY, f32::from(theme::titlebar_h()), Before, None, PinnedCnt, f32::from(Scroll.y)),
											None => tab_snap_slot_from_widths(RelX, &Ws.tab_widths, None, PinnedCnt, f32::from(Scroll.x)),
										};
										Ws.open_tab(LocClone, w, Cx);
										Ws.tab_anim = None;
										let Added = Ws.tabs.len() > Before;
										let TabIx = if Added {
											let Ix = Ws.tabs.len() - 1;
											let slot = WantSlot.min(Ix);
											Ws.move_tab(Ix, slot, w, Cx);
											slot
										} else {
											Ws.active
										};
										(TabIx, PrevActive, Added)
									})
								})
								.ok();
							if let Some((TabIx, PrevActive, Added)) = SnapInfo {
								set_tab_drag_hover(None, Cx);
								let h = Cx.global_mut::<TabDragPopupHost>();
								h.shown = false;
								h.snapped = Some(SnappedTab {
									hwnd: Under,
									handle: THandle,
									ws: TWsWeak,
									tab_ix: TabIx,
									prev_active: PrevActive,
									scale: TScale,
									added: Added,
									rect: r,
								});
								return (TabDragStep::SnapTarget(Under), Under);
							}
						} else {
							HoveredWs = Some(TWsWeak);
						}
					}
				}
				set_tab_drag_hover(HoveredWs, Cx);
				let h = Cx.global_mut::<TabDragPopupHost>();
				if !h.shown || (h.last_cursor != Some(c) && tab_drag_move_allowed(h.perf_mode, h.last_move, Now)) {
					let MonScale = fw_win::window::scale_at_screen(c.0, c.1);
					h.shown = true;
					h.last_cursor = Some(c);
					h.last_move = Some(Now);
					return (TabDragStep::ShowPill(tab_drag_popup_rect(c, h.cursor_offset, h.pill, MonScale)), 0);
				}
				(TabDragStep::Noop, 0)
			});
			SnappedHwnd = NextSnapped;
			match Step {
				TabDragStep::Stop => {
					fw_win::dock::panel::hide(Hwnd);
					break;
				}
				TabDragStep::SnapTarget(TargetHwnd) => {
					fw_win::dock::panel::hide(Hwnd);
					fw_win::window::raise_no_activate(TargetHwnd);
				}
				TabDragStep::ShowPill(Rect) => {
					fw_win::dock::panel::show_at(Hwnd, Rect);
				}
				TabDragStep::Noop => {}
			}
			Cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
		}
	});
	Cx.global_mut::<TabDragPopupHost>()._tracker = Some(Task);

}

static TAB_DRAGGED: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(-1);

fn tab_release_goes_elsewhere(Snapped: bool, OnTop: isize, Own: isize, Others: &[isize]) -> bool {
	Snapped || (OnTop != 0 && OnTop != Own && Others.contains(&OnTop))
}

impl Render for TabDrag {
	fn render(&mut self, _: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if Cx.has_global::<TabDragPopupHost>() {
			let Now = std::time::Instant::now();
			let CanStep = {
				let h = Cx.global::<TabDragPopupHost>();
				tab_drag_move_allowed(h.perf_mode, h.last_move, Now)
			};
			if CanStep && let Some(c) = fw_win::dock::panel::cursor() {
				if Cx.global::<TabDragPopupHost>().snapped.is_some() && Cx.global::<TabDragPopupHost>().last_cursor != Some(c) {
					let mut Snap = Cx.global_mut::<TabDragPopupHost>().snapped.take();
					if let Some(ref mut s) = Snap {
						reorder_snapped_tab(s, c, Cx);
					}
					let h = Cx.global_mut::<TabDragPopupHost>();
					h.snapped = Snap;
					h.last_cursor = Some(c);
					h.last_move = Some(Now);
				} else {
					let h = Cx.global_mut::<TabDragPopupHost>();
					if h.shown && h.snapped.is_none() && let Some((_, Hwnd)) = h.made && h.last_cursor != Some(c) {
						h.last_cursor = Some(c);
						h.last_move = Some(Now);
						let Generation = h.generation;
						let MonScale = fw_win::window::scale_at_screen(c.0, c.1);
						let Rect = tab_drag_popup_rect(c, h.cursor_offset, h.pill, MonScale);
						Cx.spawn(async move |_, Cx| {
							let StillFloating = Cx.update(|Cx| {
								Cx.try_global::<TabDragPopupHost>()
									.is_some_and(|h| h.generation == Generation && h.shown && h.snapped.is_none())
							});
							if StillFloating {
								fw_win::dock::panel::show_at(Hwnd, Rect);
							}
						})
						.detach();
					}
				}
			}
		}
		div()

	}
}
#[derive(Clone)]
struct CompactRestore {
	rect: [i32; 4],
	maximized: bool,
	topmost: bool,
}

const SHELF_W: f32 = 260.;
const SHELF_MIN_W: f32 = 160.;
const NARROW_PREVIEW_LIST_MIN_W: f32 = 220.;
const STATUS_CENTER_BUTTON_W: f32 = 32.;
const CONTENT_BORDER_W: f32 = 1.;
const CONTENT_CARD_RIGHT_MARGIN_W: f32 = 8.;
#[cfg(target_os = "windows")]
const COMPACT_MIN: (u16, u16) = (crate::MAIN_WINDOW_MIN_SIZE.0 as u16, 300);
#[cfg(not(target_os = "windows"))]
const COMPACT_MIN: (u16, u16) = (340, 300);

#[derive(Clone, Copy, Debug, PartialEq)]
struct ToolbarChrome {
	compact: bool,
	pad_x_px: f32,
	gap_px: f32,
	nav_button_px: f32,
	mode_button_px: Pixels,
	omnibar_margin_x_px: f32,
	omnibar_min_w_px: f32,
}

fn toolbar_chrome(AvailableWidth: f32, ExplorerLook: bool, HasSettingsButton: bool) -> ToolbarChrome {

	let NavCount = 4. + if HasSettingsButton { 1. } else { 0. };
	let GapCount = NavCount + 1.;
	let FullGapPx = if ExplorerLook { 16. } else { 4. };
	let FullRequiredW = 16. + NavCount * 32. + STATUS_CENTER_BUTTON_W + GapCount * FullGapPx + 8. + 160.;
	if AvailableWidth >= FullRequiredW {
		ToolbarChrome {
			compact: false,
			pad_x_px: 8.,
			gap_px: FullGapPx,
			nav_button_px: 32.,
			mode_button_px: toolbar::MODE,
			omnibar_margin_x_px: 4.,
			omnibar_min_w_px: 160.,
		}
	} else {
		ToolbarChrome {
			compact: true,
			pad_x_px: 4.,
			gap_px: 2.,
			nav_button_px: 24.,
			mode_button_px: toolbar::COMPACT_MODE,
			omnibar_margin_x_px: 0.,
			omnibar_min_w_px: 0.,
		}
	}

}

fn main_sidebar_visible(SidebarOpen: bool, CompactMode: bool, ViewportWidth: f32, SidebarWidth: f32, VerticalTabsWidth: f32) -> bool {
	SidebarOpen && !CompactMode && ViewportWidth >= SidebarWidth + VerticalTabsWidth + fw_core::previewpane::LIST_MIN_W
}

fn narrow_sidebar_mode(CompactMode: bool, ViewportWidth: f32, SidebarWidth: f32, VerticalTabsWidth: f32) -> bool {
	!CompactMode && !main_sidebar_visible(true, false, ViewportWidth, SidebarWidth, VerticalTabsWidth)
}

fn vertical_tabs_layout(SettingWidth: f32, SettingCollapsed: bool, ViewportWidth: f32) -> (f32, bool, bool) {

	let FullWidth = vertical_tabs_width(SettingWidth, false);
	let RoomForFull = ViewportWidth >= FullWidth + fw_core::previewpane::LIST_MIN_W;
	let Collapsed = SettingCollapsed || !RoomForFull;
	(vertical_tabs_width(SettingWidth, Collapsed), Collapsed, RoomForFull)

}

fn toggle_right_preview(Open: bool, NoRoom: bool, Mode: crate::settings::NarrowPreviewMode) -> (bool, bool) {

	let FloatOnce = NoRoom && Mode == crate::settings::NarrowPreviewMode::Hide;
	(!Open || FloatOnce, FloatOnce)

}

fn normal_narrow_preview_fits(PreviewBottom: bool, RoomForPreview: bool, MainRowWidth: f32) -> bool {
	!PreviewBottom && !RoomForPreview && MainRowWidth >= NARROW_PREVIEW_LIST_MIN_W + PREVIEW_MIN
}

fn docked_right_preview_width(
	PaneShown: bool,
	PreviewBottom: bool,
	FloatingPreview: bool,
	ForceNormalPreview: bool,
	PreviewWidth: f32,
	MainRowWidth: f32,
) -> f32 {
	if !PaneShown || PreviewBottom || FloatingPreview {
		0.
	} else if ForceNormalPreview {
		PreviewWidth.min((MainRowWidth - NARROW_PREVIEW_LIST_MIN_W).max(PREVIEW_MIN))
	} else {
		PreviewWidth.min((MainRowWidth - fw_core::previewpane::LIST_MIN_W).max(PREVIEW_MIN))
	}
}

fn shelf_width(ShelfOpen: bool, MainRowWidth: f32, RightPreviewWidth: f32) -> Option<f32> {

	if !ShelfOpen {
		return None;
	}
	let RemainingWidth = MainRowWidth - RightPreviewWidth - fw_core::previewpane::LIST_MIN_W;
	let Width = RemainingWidth.min(SHELF_W);
	(Width >= SHELF_MIN_W).then_some(Width)

}

#[derive(Clone)]
struct Tab {
	left: Entity<FolderView>,
	right: Option<Entity<FolderView>>,
	right_active: bool,
	pinned: bool,
	name: Option<String>,
	opener: Option<EntityId>,
	back_to: Option<EntityId>,
	last_front: u64,
	used: TabUse,
}

#[derive(Clone, Copy, Default)]
struct TabUse {
	at: u64,
	reached: bool,
}

impl Tab {
	fn new(Left: Entity<FolderView>) -> Self {
		Self {
			left: Left,
			right: None,
			right_active: false,
			pinned: false,
			name: None,
			opener: None,
			back_to: None,
			last_front: now_secs(),
			used: TabUse::default(),
		}
	}

	fn view(&self) -> &Entity<FolderView> {
		match (&self.right, self.right_active) {
			(Some(r), true) => r,
			_ => &self.left,
		}
	}
}

struct SessionLabelCache {
	name: String,
	font: Font,
	font_size: Pixels,
	text_width: f32,
}

fn session_text_width(
	Cache: &mut Option<SessionLabelCache>,
	Name: &str,
	Font: &Font,
	FontSize: Pixels,
	Measure: impl FnOnce() -> f32,
) -> f32 {

	if let Some(Previous) = Cache
		&& Previous.name == Name && Previous.font == *Font && Previous.font_size == FontSize
	{
		return Previous.text_width;
	}
	let TextWidth = Measure();
	*Cache = Some(SessionLabelCache { name: Name.to_owned(), font: Font.clone(), font_size: FontSize, text_width: TextWidth });
	TextWidth

}

pub struct Workspace {
	tabs: Vec<Tab>,
	compact: Option<CompactRestore>,
	active: usize,
	closed: Vec<Location>,
	places: Entity<Places>,
	images: Entity<ImageCache>,
	ops: Entity<crate::status_center::Ops>,
	preview: Entity<Preview>,
	#[cfg(windows)]
	cloud_preview: Option<cloud_preview::CloudPreview>,
	#[cfg(windows)]
	device_preview: Option<device_preview::DevicePreview>,
	preview_open: bool,
	preview_no_room: bool,
	preview_narrow_float: bool,
	quick_look: Option<Entity<Preview>>,
	moved_off: Vec<(char, WeakEntity<FolderView>, Location, std::time::Instant)>,
	shelf: Entity<crate::shelf_view::ShelfView>,
	shelf_open: bool,
	address: Entity<InputState>,
	editing_address: bool,
	address_edit_loc: Option<Location>,
	search_mode: bool,
	search_everywhere: bool,
	live_search: Option<Task<()>>,
	frame_dark: Option<(bool, WindowAppearance)>,
	applied_backdrop: Option<crate::settings::BackdropPref>,
	backdrop_pref_seen: Option<crate::settings::BackdropPref>,
	glass_hwnd: isize,
	glass_dark: Option<bool>,
	glass_failed: bool,
	glass_shown: bool,
	glass_cloaked: bool,
	glass_capture: fw_win::glass::CaptureMode,
	glass_gen: u32,
	sidebar_lens: bool,
	sidebar_lens_claimed: std::cell::Cell<bool>,
	tab_lens: bool,
	tab_lens_claimed: bool,
	plus_lens_claimed: bool,
	addr_suggest: Vec<PathBuf>,
	addr_sel: Option<usize>,
	_addr_task: Option<Task<()>>,
	search: Entity<InputState>,
	search_hist_sel: Option<usize>,
	filter_bar: bool,
	filter_arrow_used: bool,
	filter_input: Entity<InputState>,
	project_naming: Option<projects_view::ProjectNaming>,
	parent_backspace: ParentBackspace,
	sidebar_open: bool,
	sidebar_w: f32,
	sidebar_width_explorer_mode: bool,
	sidebar_rail: bool,
	rail_peek: [bool; 2],
	rail_peek_bg: Option<Hsla>,
	rail_peek_open: bool,
	tab_dropdown_open: bool,
	narrow_sidebar_open: bool,
	rail_peek_closing: bool,
	rail_peek_serial: u64,
	rail_hovering: bool,
	rail_intent: fw_win::dock::thin::Intent,
	preview_w: f32,
	floating_preview_row: Option<f32>,
	preview_dock: preview_dock::Dock,
	_width_save: Option<Task<()>>,
	session_name: Option<String>,
	session_label_cache: Option<SessionLabelCache>,
	palette: Option<Entity<crate::command_palette::CommandPalette>>,
	dialog: Option<AnyView>,
	quick_jump: Option<Entity<crate::quick_jump::QuickJump>>,
	quick_jump_return_to_name: bool,
	bulk: Option<Entity<crate::bulk_rename::BulkRename>>,
	last_title: String,
	tab_scroll: ScrollHandle,
	sidebar_scroll_hovered: bool,
	sidebar_edge: i8,
	_sidebar_edge_task: Option<Task<()>>,
	tab_scrolled_to: Option<usize>,
	tabs_vertical: bool,
	tab_widths: Vec<f32>,
	ext_tab_drag_over: bool,
	tab_strip_w: f32,
	tab_anim: Option<(Entity<FolderView>, u64)>,
	tab_anim_serial: u64,
	asked_new_tab: bool,
	tab_pane_card: Option<PaneCard>,
	tab_card_wait: Option<u64>,
	tab_card_serial: u64,
	recent_list: Option<crate::recent_tab_list::RecentTabList>,
	recent_picked: bool,
	drag_hover_tab: Option<(usize, u64)>,
	sidebar_ext_drag: bool,
	tabbar_focus: FocusHandle,
	tabbar_cursor: usize,
	sidebar_focus: FocusHandle,
	sidebar_kb: usize,
	sidebar_kb_rows: std::cell::RefCell<Vec<Location>>,
	sidebar_kb_ring: Option<usize>,
	pin_insert: Option<(PathBuf, bool)>,
	pin_drag_dirs: DragDirCache,
	pin_header_drop: Option<PathBuf>,
	bookmark_rename: Option<(usize, Entity<InputState>, Subscription)>,
	bookmark_drop: Option<bookmarks_bar::DropPreview>,
	bookmarks_fit: Option<usize>,
	side_tree: sidebar_tree::Holder,
	open_libraries: std::collections::HashSet<PathBuf>,
	picker: Option<std::rc::Rc<crate::picker::PickSession>>,
	crumb_open: Option<(Option<PathBuf>, Entity<crate::fluent_menu::MenuView>)>,
	#[cfg(windows)]
	picker_size_gen: u64,
	viewport_w: f32,
	crumb_room: std::rc::Rc<std::cell::Cell<f32>>,
	hd_installed: bool,
	single_pane_once: bool,
	hd_seen: u64,
	last_session: Vec<String>,
	_bulk_sub: Option<Subscription>,
	_palette_sub: Option<Subscription>,
	_quick_jump_sub: Option<Subscription>,
	_subs: Vec<Subscription>,
}

#[derive(Default)]
pub struct OpenWorkspaces(Vec<(AnyWindowHandle, WeakEntity<Workspace>)>);
impl Global for OpenWorkspaces {}

#[derive(Default)]
struct LastActiveWorkspace(Option<(AnyWindowHandle, WeakEntity<Workspace>)>);
impl Global for LastActiveWorkspace {}

pub(crate) fn show_dialog(Title: &'static str, Form: impl fw_ui::dialog::Form, Window: &mut Window, Cx: &mut App) {

	let Some(Owner) = Cx.try_global::<OpenWorkspaces>().and_then(|All| All.0.iter()
		.find(|(Handle, _)| *Handle == Window.window_handle()).and_then(|(_, Ws)| Ws.upgrade())) else { return };
	Owner.update(Cx, |This, Cx| {
		if This.dialog.is_some() { return; }
		let Owner = Cx.weak_entity();
		This.dialog = Some(fw_ui::dialog::Dialog::open(Form, Title, t!("İptal"), t!("Tamam"),
			crate::folder_view::scrollbar_mode(), Window, Cx, move |Cx| {
				let _ = Owner.update(Cx, |This, Cx| {
					This.dialog = None;
					Cx.notify();
				});
			}));
		Cx.notify();
	});

}

#[derive(Default)]
struct PickerWindows(std::collections::HashSet<WindowId>);
impl Global for PickerWindows {}

#[derive(Clone)]
struct MainPlacement {
	bounds: [f32; 5],
	display: Option<(String, [f32; 2])>,
}

impl MainPlacement {
	fn capture(Window: &Window, Cx: &App) -> Option<Self> {

		#[cfg(windows)]
		if Workspace::hwnd(Window).is_some_and(|h| !unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(windows::Win32::Foundation::HWND(h as _))) }.as_bool()) {
			return None;
		}
		let (B, Max) = match Window.window_bounds() {
			WindowBounds::Windowed(B) => (B, 0.),
			WindowBounds::Maximized(B) | WindowBounds::Fullscreen(B) => (B, 1.),
		};
		if B.size.width < px(500.) || B.size.height < px(350.) {
			return None;
		}
		let Bounds = [f32::from(B.origin.x), f32::from(B.origin.y), f32::from(B.size.width), f32::from(B.size.height), Max];
		let CurrentDisplay = Window.display(Cx);
		let Display = Workspace::hwnd(Window)
			.and_then(fw_win::dock::monitors::monitor_of_window)
			.and_then(|h| {
				let OnMonitor = |Id| u64::from(Id) == h as u64;
				CurrentDisplay.as_ref().filter(|D| OnMonitor(D.id())).cloned()
					.or_else(|| Cx.displays().into_iter().find(|D| OnMonitor(D.id())))
			})
			.or(CurrentDisplay)
			.and_then(|D| {
				let Offset = B.origin - D.bounds().origin;
				Some((D.uuid().ok()?.to_string(), [f32::from(Offset.x), f32::from(Offset.y)]))
			});
		Some(Self { bounds: Bounds, display: Display })

	}

	fn apply(self, settings: &mut crate::settings::Settings) {

		settings.window = Some(self.bounds);
		settings.window_display = self.display;

	}
}

#[derive(Default)]
struct MainPlacements(std::collections::HashMap<WindowId, MainPlacement>);
impl Global for MainPlacements {}

fn remember_placement(Window: &Window, Cx: &mut App) {
	if let Some(Placement) = MainPlacement::capture(Window, Cx) {
		Cx.default_global::<MainPlacements>().0.insert(Window.window_handle().window_id(), Placement);
	}
}

pub(crate) fn save_closed_placement(Id: WindowId, Cx: &mut App) {
	if let Some(Placement) = Cx.default_global::<MainPlacements>().0.remove(&Id) {
		Cx.update_global::<crate::settings::Settings, _>(|s, _| Placement.apply(s));
		Cx.global::<crate::settings::Settings>().save();
	}
}

fn name_pin(path: PathBuf, Own: String, Window: &mut Window, Cx: &mut Context<Workspace>) {

	let Now = Cx.global::<crate::settings::Settings>().pinned_names.iter().find(|(p, _)| *p == path).map(|(_, n)| n.clone());
	crate::prompt::show(
		t!("Kenar çubuğundaki adı"),
		Some(t!("Klasörün kendi adı değişmez. Boş bırakılırsa klasörün adı görünür.").to_string()),
		Some((Now.unwrap_or_else(|| Own.clone()), Own.clone())),
		vec![
			crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |text, _, Cx| {
				let name = text.as_deref().map(|n| crate::places::typed_pin_name(n, &Own)).unwrap_or_default();
				let next = crate::places::with_pin_name(&Cx.global::<crate::settings::Settings>().pinned_names, &path, name);
				crate::settings::update(Cx, move |s| s.pinned_names = next);
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);

}

fn update_jump_list(places: &crate::places::Places, Names: &[(PathBuf, String)]) {

	static LAST: std::sync::Mutex<Option<(Vec<(String, PathBuf)>, Vec<(String, PathBuf)>, [&'static str; 4])>> = std::sync::Mutex::new(None);
	if !places.loaded || !places.extras_loaded || std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_some() || std::env::var_os("FOLDWICK_INSTANCE").is_some() {
		return;
	}
	let Pins: Vec<(String, PathBuf)> = places.pinned.iter().map(|p| (crate::places::pin_title(p, Names), p.path.clone())).collect();
	let Recent: Vec<(String, PathBuf)> = places
		.recent
		.iter()
		.filter(|r| r.is_dir && !Pins.iter().any(|(_, p)| *p == r.target))
		.take(6)
		.map(|r| (fw_win::localized::label_if_known(&r.target).map_or_else(|| r.name.clone(), |L| L.to_string()), r.target.clone()))
		.collect();
	let Labels = [t!("Yeni pencere"), t!("Yeni sekme"), t!("Sabitlenenler"), t!("Son klasörler")];
	{
		let mut Last = LAST.lock().unwrap();
		if Last.as_ref() == Some(&(Pins.clone(), Recent.clone(), Labels)) {
			return;
		}
		*Last = Some((Pins.clone(), Recent.clone(), Labels));
	}
	let Ok(Exe) = std::env::current_exe().map(|E| fw_win::package::launch_path(&E)) else { return };
	use std::sync::atomic::Ordering::Relaxed;
	static TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
	let Turn = TURN.fetch_add(1, Relaxed) + 1;
	std::thread::spawn(move || {
		std::thread::sleep(JUMP_LIST_SETTLE);
		if TURN.load(Relaxed) != Turn {
			return;
		}
		let Tasks = [(Labels[0], fw_win::jumplist::NEW_WINDOW_ARG), (Labels[1], "")];
		let Cats = [(Labels[2].to_string(), Pins), (Labels[3].to_string(), Recent)];
		if let Err(E) = fw_win::jumplist::set(&Exe, &Tasks, &Cats) {
			if TURN.load(Relaxed) == Turn {
				*LAST.lock().unwrap() = None;
			}
			if WARNED.swap(true, Relaxed) {
				log::debug!("jump list: {E:#}");
			} else {
				log::warn!("jump list: {E:#}");
			}
		}
	});

}

const JUMP_LIST_SETTLE: std::time::Duration = std::time::Duration::from_millis(400);

pub fn show_settings(Cx: &mut App) -> bool {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	let mut Fallback: Option<(AnyWindowHandle, Entity<Workspace>)> = None;
	for (Handle, Ws) in List.into_iter().rev() {
		let Some(Ws) = Ws.upgrade() else { continue };
		let (IsPicker, Tab) = {
			let w = Ws.read(Cx);
			(w.picker.is_some(), w.tabs.iter().position(|t| matches!(t.view().read(Cx).location(), Location::Settings)))
		};
		if IsPicker {
			continue;
		}
		if Fallback.is_none() {
			Fallback = Some((Handle, Ws.clone()));
		}
		let Some(Tab) = Tab else { continue };
		let Shown = Handle
			.update(Cx, |_, Window, Cx| {
				Ws.update(Cx, |w, Cx| w.activate(Tab, Window, Cx));
				come_to_front(Window);
			})
			.is_ok();
		if Shown {
			return true;
		}
	}
	if let Some((Handle, Ws)) = Fallback {
		let Shown = Handle
			.update(Cx, |_, Window, Cx| {
				Ws.update(Cx, |w, Cx| w.open_tab(Location::Settings, Window, Cx));
				come_to_front(Window);
			})
			.is_ok();
		if Shown {
			return true;
		}
	}
	crate::open_main_window_made(Some(Location::Settings), None, None, Cx)

}

fn come_to_front(Window: &mut Window) {

	let Hwnd = crate::look::window::hwnd_of(Window);
	fw_win::window::reveal_workspace(Hwnd);
	if Hwnd == 0 || fw_win::switcher::activate::activate(&mut fw_win::switcher::activate::Win32Ops, Hwnd) == fw_win::switcher::activate::Outcome::Gone {
		Window.activate_window();
	}

}

pub fn show_whats_new(Cx: &mut App) -> bool {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (Handle, Ws) in List.into_iter().rev() {
		let Some(Ws) = Ws.upgrade() else { continue };
		if Ws.read(Cx).picker.is_some() {
			continue;
		}
		let Shown = Handle
			.update(Cx, |_, Window, Cx| {
				Ws.update(Cx, |w, Cx| w.open_tab(Location::WhatsNew, Window, Cx));
				Window.activate_window();
			})
			.is_ok();
		if Shown {
			return true;
		}
	}
	crate::open_main_window_made(Some(Location::WhatsNew), None, None, Cx)

}

pub fn on_drive(path: &std::path::Path, Letter: char) -> bool {

	let s = path.to_string_lossy();
	let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
	let mut c = s.chars();
	matches!((c.next(), c.next()), (Some(l), Some(':')) if l.eq_ignore_ascii_case(&Letter))

}

pub fn release_drive(Letter: char, Cx: &mut App) {

	fw_win::indexer::release_drive(Letter);
	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (Handle, Ws) in List {
		let Some(Ws) = Ws.upgrade() else { continue };
		let _ = Handle.update(Cx, |_, _, Cx| Ws.update(Cx, |w, Cx| w.release_drive(Letter, Cx)));
	}

}

pub fn restore_drive(Letter: char, Cx: &mut App) {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (Handle, Ws) in List {
		let Some(Ws) = Ws.upgrade() else { continue };
		let _ = Handle.update(Cx, |_, _, Cx| Ws.update(Cx, |w, Cx| w.restore_drive(Letter, Cx)));
	}

}

pub fn release_paths(Paths: &[PathBuf], Cx: &mut App) {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (Handle, Ws) in List {
		let Some(Ws) = Ws.upgrade() else { continue };
		let _ = Handle.update(Cx, |_, _, Cx| Ws.update(Cx, |w, Cx| w.release_paths(Paths, Cx)));
	}

}

pub(crate) fn set_recycle_full(Full: bool, Cx: &mut App) {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (_, Ws) in List {
		if let Some(Ws) = Ws.upgrade() {
			let places = Ws.read(Cx).places.clone();
			places.update(Cx, |places, Cx| places.set_recycle_full(Full, Cx));
		}
	}

}

pub(crate) fn reload_bins(Cx: &mut App) {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (_, Ws) in List {
		let Some(Ws) = Ws.upgrade() else { continue };
		let (Views, places) = {
			let w = Ws.read(Cx);
			let Views: Vec<Entity<FolderView>> = w.tabs.iter().flat_map(|t| std::iter::once(t.left.clone()).chain(t.right.clone())).collect();
			(Views, w.places.clone())
		};
		for v in Views {
			v.update(Cx, |v, Cx| v.reload_bin(Cx));
		}
		places.update(Cx, |places, Cx| places.refresh_recycle_icon(Cx));
	}

}

pub(crate) fn open_analyses(Cx: &App) -> Vec<Entity<crate::disk_usage::DiskUsageView>> {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	let mut Found = Vec::new();
	for Ws in List.iter().filter_map(|(_, Ws)| Ws.upgrade()) {
		for t in &Ws.read(Cx).tabs {
			Found.extend(std::iter::once(&t.left).chain(&t.right).filter_map(|v| v.read(Cx).analysis()));
		}
	}
	Found

}

#[cfg(windows)]
pub(crate) fn reread_cloud(Folders: &std::collections::HashSet<PathBuf>, Cx: &mut App) {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (_, Ws) in List {
		let Some(Ws) = Ws.upgrade() else { continue };
		let Views: Vec<_> = Ws.read(Cx).tabs.iter().flat_map(|t| std::iter::once(t.left.clone()).chain(t.right.clone())).collect();
		for View in Views {
			if View.read(Cx).location().cloud_address().is_some_and(|p| Folders.contains(p)) {
				View.update(Cx, |v, Cx| v.refresh(Cx));
			}
		}
	}

}

pub(crate) fn reread_touched(Touched: &fw_core::touched::Touched, Cx: &mut App) {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for D in Touched.all_dirs() {
		fw_win::foldersize::shared_cache().invalidate_up(&D);
	}
	let Dirs = Touched.remote_dirs();
	for (_, Ws) in List {
		let Some(Ws) = Ws.upgrade() else { continue };
		let (Views, Tree) = {
			let w = Ws.read(Cx);
			let Views: Vec<Entity<FolderView>> = w.tabs.iter().flat_map(|t| std::iter::once(t.left.clone()).chain(t.right.clone())).collect();
			(Views, w.side_tree.view())
		};
		for v in Views {
			v.update(Cx, |v, Cx| v.reread_touched(Touched, Cx));
		}
		if let Some(Tree) = Tree.filter(|_| !Dirs.is_empty()) {
			Tree.update(Cx, |t, Cx| t.reread(&Dirs, Cx));
		}
	}

}

pub(crate) fn reread_archive(Archive: &Path, Cx: &mut App) {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (_, Ws) in List {
		let Some(Ws) = Ws.upgrade() else { continue };
		let Views: Vec<Entity<FolderView>> = Ws.read(Cx).tabs.iter().flat_map(|t| std::iter::once(t.left.clone()).chain(t.right.clone())).collect();
		for v in Views {
			v.update(Cx, |v, Cx| v.reread_archive(Archive, Cx));
		}
	}

}

pub fn main_windows(Cx: &App) -> Vec<AnyWindowHandle> {

	let Open = Cx.windows();
	Cx.try_global::<OpenWorkspaces>()
		.map(|G| Open.into_iter().filter(|w| G.0.iter().any(|(h, Ws)| Ws.upgrade().is_some() && w.window_id() == h.window_id())).collect())
		.unwrap_or_default()

}

pub(crate) fn browser_windows(Cx: &App) -> Vec<AnyWindowHandle> {

	let Open = Cx.windows();
	let Pickers = Cx.try_global::<PickerWindows>();
	Cx.try_global::<OpenWorkspaces>()
		.map(|G| {
			Open.into_iter()
				.filter(|w| {
					!Pickers.is_some_and(|p| p.0.contains(&w.window_id()))
						&& G.0.iter().any(|(h, Ws)| Ws.upgrade().is_some() && w.window_id() == h.window_id())
				})
				.collect()
		})
		.unwrap_or_default()

}

#[cfg(windows)]
pub(crate) fn active_folder(Cx: &App) -> Option<PathBuf> {

	let Open = Cx.windows();
	let LiveMain = |h: &AnyWindowHandle, Ws: &WeakEntity<Workspace>| -> Option<Entity<Workspace>> {
		let Ws = Ws.upgrade()?;
		if !Open.iter().any(|w| w.window_id() == h.window_id()) || Ws.read(Cx).picker.is_some() {
			return None;
		}
		Some(Ws)
	};
	if let Some((h, Ws)) = Cx.try_global::<LastActiveWorkspace>().and_then(|G| G.0.as_ref()) {
		if let Some(Ws) = LiveMain(h, Ws) {
			return Ws.read(Cx).active_tab().read(Cx).location().path().map(Path::to_path_buf);
		}
	}
	let All = Cx.try_global::<OpenWorkspaces>()?;
	for (h, Ws) in All.0.iter().rev() {
		if let Some(Ws) = LiveMain(h, Ws) {
			return Ws.read(Cx).active_tab().read(Cx).location().path().map(Path::to_path_buf);
		}
	}
	None

}

#[cfg(windows)]
pub(crate) fn open_folders(Cx: &App) -> Vec<PathBuf> {

	let Open = Cx.windows();
	let mut Out: Vec<PathBuf> = Vec::new();
	let Some(All) = Cx.try_global::<OpenWorkspaces>() else { return Out };
	for (h, Ws) in &All.0 {
		let Some(Ws) = Ws.upgrade() else { continue };
		if !Open.iter().any(|w| w.window_id() == h.window_id()) {
			continue;
		}
		let Ws = Ws.read(Cx);
		if Ws.picker.is_some() {
			continue;
		}
		for t in &Ws.tabs {
			for v in std::iter::once(&t.left).chain(t.right.as_ref()) {
				if let Some(p) = v.read(Cx).location().path() {
					let p = p.to_path_buf();
					if !Out.iter().any(|O| O.as_os_str().eq_ignore_ascii_case(p.as_os_str())) {
						Out.push(p);
					}
				}
			}
		}
	}
	Out

}

pub(crate) fn open_folders_active_first(Exclude: Option<EntityId>, Cx: &App) -> Vec<PathBuf> {

	let Open = Cx.windows();
	let mut Out: Vec<PathBuf> = Vec::new();
	let Some(All) = Cx.try_global::<OpenWorkspaces>() else { return Out };
	let mut PushUnique = |p: PathBuf| {
		if !Out.iter().any(|O| O.as_os_str().eq_ignore_ascii_case(p.as_os_str())) {
			Out.push(p);
		}
	};
	let Live: Vec<_> = All
		.0
		.iter()
		.rev()
		.filter_map(|(h, Ws)| {
			let Ws = Ws.upgrade()?;
			if Exclude == Some(Ws.entity_id()) || !Open.iter().any(|w| w.window_id() == h.window_id()) || Ws.read(Cx).picker.is_some() {
				return None;
			}
			Some(Ws)
		})
		.collect();
	for Ws in &Live {
		if let Some(p) = Ws.read(Cx).active_tab().read(Cx).location().path() {
			PushUnique(p.to_path_buf());
		}
	}
	for Ws in &Live {
		for t in &Ws.read(Cx).tabs {
			for v in std::iter::once(&t.left).chain(t.right.as_ref()) {
				if let Some(p) = v.read(Cx).location().path() {
					PushUnique(p.to_path_buf());
				}
			}
		}
	}
	Out

}

pub fn any_main_window(Cx: &App) -> bool {

	let Open = Cx.windows();
	Cx.try_global::<OpenWorkspaces>()
		.is_some_and(|G| G.0.iter().any(|(h, Ws)| Ws.upgrade().is_some() && Open.iter().any(|w| w.window_id() == h.window_id())))

}

pub(crate) const WIN_E_ARG: &str = "--win-e";
pub(crate) const WIN_E_PLACE: &str = "shell:MyComputerFolder";

pub(crate) fn win_e_place() -> &'static str {

	#[cfg(windows)]
	let LaunchTo = windows_registry::CURRENT_USER.open(fw_core::desktop::virtuals::KEY_ADVANCED).and_then(|K| K.get_u32("LaunchTo")).ok();
	#[cfg(not(windows))]
	let LaunchTo = None;
	win_e_place_for(LaunchTo)

}

fn win_e_place_for(LaunchTo: Option<u32>) -> &'static str {
	match LaunchTo {
		Some(2) => fw_core::history::HOME_SHELL_PARSING,
		_ => WIN_E_PLACE,
	}
}

pub const SELECT_PREFIX: &str = "\u{1}select:";

pub const SELECT_HERE_PREFIX: &str = "\u{1}select-here:";

pub const SELECT_TAB_PREFIX: &str = "\u{1}select-tab:";

#[cfg(target_os = "linux")]
pub const PROPERTIES_PREFIX: &str = "\u{1}properties:";

pub const SHELL_PREFIX: &str = "foldwick-shell:";

fn session_text(Loc: &Location) -> String {

	if let Some(folder) = Loc.cloud_address().and_then(fw_core::hyperdrive::CloudPath::parse) {
		return folder.address().to_string_lossy().into_owned();
	}
	match Loc {
		Location::Path(p) => fw_core::history::redact_credentials(&p.to_string_lossy()),
		Location::Search { root: Root, .. } => Root.to_string_lossy().into_owned(),
		Location::RecycleBin => "shell:RecycleBinFolder".into(),
		Location::Downloads => "foldwick:downloads".into(),
		Location::Settings => "foldwick:settings".into(),
		Location::Shell { parsing: Parsing, name: Name } => format!("{SHELL_PREFIX}{Parsing}\t{Name}"),
		_ => String::new(),
	}

}

fn session_record(Tabs: &[(Location, Option<(Location, bool)>)]) -> (Vec<String>, Vec<crate::settings::SessionPane>) {

	let Left = Tabs.iter().map(|(L, _)| session_text(L)).collect();
	let Panes = Tabs
		.iter()
		.enumerate()
		.filter_map(|(Tab, (_, Right))| Right.as_ref().map(|(Loc, Active)| crate::settings::SessionPane { tab: Tab, location: session_text(Loc), active: *Active }))
		.collect();
	(Left, Panes)

}

fn session_place(Text: &str) -> Location {
	if Text.is_empty() { Location::Home } else { parse_launch(Text).0 }
}

fn panes_to_restore(Panes: &[crate::settings::SessionPane], Tabs: usize) -> Vec<(usize, Location, bool)> {

	let mut Seen = std::collections::BTreeSet::new();
	Panes.iter().filter(|p| p.tab < Tabs && Seen.insert(p.tab)).map(|p| (p.tab, session_place(&p.location), p.active)).collect()

}

fn tab_marks(Tabs: &[(bool, Option<String>)]) -> Vec<crate::settings::SessionTabMark> {
	Tabs.iter()
		.enumerate()
		.filter(|(_, (pinned, Name))| *pinned || Name.is_some())
		.map(|(Tab, (pinned, Name))| crate::settings::SessionTabMark { tab: Tab, pinned: *pinned, name: Name.clone().unwrap_or_default() })
		.collect()
}

fn marks_to_restore(Marks: &[crate::settings::SessionTabMark], Tabs: usize) -> Vec<(bool, Option<String>)> {

	let mut Out: Vec<(bool, Option<String>)> = vec![(false, None); Tabs];
	for M in Marks.iter().filter(|M| M.tab < Tabs) {
		let Name = M.name.trim();
		Out[M.tab] = (M.pinned, (!Name.is_empty()).then(|| Name.to_string()));
	}
	let mut Run = true;
	for t in Out.iter_mut() {
		Run &= t.0;
		t.0 = Run;
	}
	Out

}

fn pin_destination(pinned: &[bool], Ix: usize) -> usize {
	pinned.iter().enumerate().filter(|(I, p)| **p && *I != Ix).count()
}

fn drag_destination(pinned: &[bool], From: usize, To: usize) -> usize {

	let Group = pinned.iter().filter(|p| **p).count();
	let Last = pinned.len().saturating_sub(1);
	if pinned.get(From).copied().unwrap_or(false) { To.min(Group.saturating_sub(1)) } else { To.clamp(Group, Last) }

}

fn beside_slot<K: PartialEq>(pinned: &[bool], Openers: &[Option<K>], From: usize, Me: &K) -> usize {

	let Start = (From + 1).max(pinned.iter().filter(|p| **p).count());
	Start + Openers.iter().skip(Start).take_while(|O| O.as_ref() == Some(Me)).count()

}

fn use_tab(Tabs: &mut [&mut TabUse], Ix: usize) {

	end_tab_walk(Tabs);
	let Last = Tabs.iter().map(|t| t.at).max().unwrap_or(0);
	if let Some(t) = Tabs.get_mut(Ix) {
		t.at = Last + 1;
	}

}

fn recent_order(Tabs: &[&mut TabUse]) -> Vec<usize> {

	let mut Order: Vec<usize> = (0..Tabs.len()).collect();
	Order.sort_by_key(|I| std::cmp::Reverse(Tabs[*I].at));
	Order

}

fn walk_tabs(Tabs: &mut [&mut TabUse], Active: usize, Forward: bool, Held: bool) -> usize {

	let Order = recent_order(Tabs);
	let n = Order.len();
	let Some(Place) = Order.iter().position(|I| *I == Active) else { return Active };
	let Step = if Forward { 1 } else { n - 1 };
	let Ix = Order[(Place + Step) % n];
	for (I, t) in Tabs.iter_mut().enumerate() {
		t.reached = I == Ix;
	}
	if !Held {
		end_tab_walk(Tabs);
	}
	Ix

}

fn walk_to_tab(Tabs: &mut [&mut TabUse], Ix: usize) {

	for (I, t) in Tabs.iter_mut().enumerate() {
		t.reached = I == Ix;
	}
	end_tab_walk(Tabs);

}

fn end_tab_walk(Tabs: &mut [&mut TabUse]) {
	if let Some(Ix) = Tabs.iter().position(|t| t.reached) {
		Tabs[Ix].reached = false;
		use_tab(Tabs, Ix);
	}
}

fn tab_after_close(Active: usize, Ix: usize, Left: usize, Back: Option<usize>) -> usize {

	if let Some(B) = Back.filter(|B| *B < Left) {
		return B;
	}
	let Next = if Active > Ix || Active >= Left { Active.saturating_sub(1) } else { Active };
	Next.min(Left.saturating_sub(1))

}

fn others_to_close(pinned: &[bool], Keep: usize) -> Vec<usize> {
	(0..pinned.len()).filter(|I| *I != Keep && !pinned[*I]).collect()
}

fn side_to_close(pinned: &[bool], Ix: usize, Right: bool) -> Vec<usize> {

	let Range = if Right { Ix + 1..pinned.len() } else { 0..Ix.min(pinned.len()) };
	Range.filter(|I| !pinned[*I]).collect()

}

fn now_secs() -> u64 {
	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_secs())
}

fn unused_to_close(Tabs: &[(bool, u64)], Active: usize, Now: u64, Hours: u32) -> Vec<usize> {

	if Hours == 0 {
		return Vec::new();
	}
	let Most = u64::from(Hours) * 3600;
	Tabs.iter().enumerate().filter(|(I, (pinned, Used))| *I != Active && !pinned && Now.saturating_sub(*Used) >= Most).map(|(I, _)| I).collect()

}

fn session_key(Left: &[String], Panes: &[crate::settings::SessionPane], Marks: &[crate::settings::SessionTabMark]) -> Vec<String> {
	Left.iter()
		.cloned()
		.chain(Panes.iter().map(|p| format!("\u{1}{}\u{1}{}", p.tab, p.location)))
		.chain(Marks.iter().map(|M| format!("\u{2}{}\u{2}{}\u{2}{}", M.tab, M.pinned, M.name)))
		.collect()
}

fn is_device_folder(Loc: &Location) -> bool {
	matches!(Loc, Location::Shell { parsing, .. } if parsing.starts_with("::") && !Loc.is_this_pc())
}

pub(crate) fn selection_for(p: &Path) -> Option<(Location, String)> {

	if let (Some(Dir), Some(Name)) = (p.parent(), p.file_name()) {
		return Some((Location::Path(Dir.to_path_buf()), Name.to_string_lossy().into_owned()));
	}
	#[cfg(windows)]
	if p.is_absolute() && p.parent().is_none()
		&& let Some(std::path::Component::Prefix(Prefix)) = p.components().next()
		&& let std::path::Prefix::Disk(Letter) | std::path::Prefix::VerbatimDisk(Letter) = Prefix.kind()
	{
		return Some((Location::this_pc(), format!("{}:\\", Letter as char)));
	}
	None

}

pub fn parse_launch(Msg: &str) -> (Location, Option<String>) {

	let M = Msg.trim();
	let M = if M == WIN_E_ARG { win_e_place() } else { M };
	if let Some(Rest) = M.strip_prefix(SHELL_PREFIX) {
		let (Parsing, Name) = Rest.split_once('\t').unwrap_or((Rest, ""));
		return (Location::Shell { parsing: Parsing.to_string(), name: Name.to_string() }, None);
	}
	if let Some(Loc) = Location::from_shell_name(M) {
		return (Loc, None);
	}
	if M.starts_with("::") {
		return (Location::Shell { parsing: M.to_string(), name: String::new() }, None);
	}
	if let Some((Parent, Name)) = M.strip_prefix(SELECT_PREFIX).and_then(|File| selection_for(Path::new(File))) {
		return (Parent, Some(Name));
	}
	if M.is_empty() { (Location::Home, None) } else { (Location::Path(PathBuf::from(M)), None) }

}

fn look_owner_index(Showing: Option<&std::path::Path>, Targets: &[Option<PathBuf>]) -> Option<usize> {

	let Showing = Showing?;
	Targets.iter().position(|t| t.as_deref() == Some(Showing))

}

fn step_quick_look(Forward: bool, Cx: &mut App) {

	if !crate::folder_view::QUICK_LOOK_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
		return;
	}
	let Showing = LOOK_FOLLOWED.lock().unwrap().clone();
	let Some((Handle, View)) = look_owner(Showing.as_deref(), Cx) else { return };
	let Done = Handle
		.update(Cx, |_, _, Cx| {
			let Filter = crate::look::system::LookFilter::from_settings(crate::look::config::get(Cx));
			View.update(Cx, |v, Cx| {
				let mut At = v.cursor_entry();
				loop {
					v.step_selection(Forward, Cx);
					let Now = v.cursor_entry();
					let Shown = v.preview_target().is_none_or(|(p, _)| Filter.allows(&p.to_string_lossy()));
					if Shown || Now == At {
						break;
					}
					At = Now;
				}
				#[cfg(windows)]
				if v.cloud_file().is_some() { Cx.emit(FolderEvent::CloudFollow); }
			});
			View.read(Cx).preview_target()
		})
		.ok();
	if let Some((path, E)) = Done.flatten() {
		*LOOK_FOLLOWED.lock().unwrap() = Some(path.clone());
		crate::archive_view::look_send(path, E.size, true);
	}

}

fn delete_from_quick_look(Shown: PathBuf, Permanently: bool, Cx: &mut App) {

	use std::sync::atomic::Ordering;
	if !crate::folder_view::QUICK_LOOK_OPEN.load(Ordering::Relaxed) {
		return;
	}
	let Some(path) = LOOK_FOLLOWED.lock().unwrap().clone().filter(|F| crate::spring_load::same_path(F, &Shown)) else {
		log::info!("look delete: {} is not the file the list sent", Shown.display());
		return;
	};
	let Some((Handle, View)) = look_owner(Some(&path), Cx) else { return };
	let Some(Next) = View.read(Cx).look_delete_next(&path) else {
		log::info!("look delete: {} is not a file of a folder under the list's cursor", path.display());
		return;
	};
	let Asked = Handle.update(Cx, |_, Window, Cx| {
		let Asks = View.read(Cx).delete_will_ask(std::slice::from_ref(&path), Permanently, Cx);
		if Asks {
			Window.activate_window();
		}
		View.update(Cx, |v, Cx| v.delete_paths(vec![path.clone()], Permanently, Window, Cx));
	});
	if Asked.is_err() {
		return;
	}
	log::info!("look delete: {} (next {:?})", path.display(), Next);
	Cx.spawn(async move |Cx| {
		let Until = std::time::Instant::now() + std::time::Duration::from_secs(600);
		loop {
			Cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
			let Still = crate::folder_view::QUICK_LOOK_OPEN.load(Ordering::Relaxed)
				&& LOOK_FOLLOWED.lock().unwrap().as_deref().is_some_and(|F| crate::spring_load::same_path(F, &path));
			if !Still || std::time::Instant::now() > Until {
				return;
			}
			let p = path.clone();
			if !Cx.background_executor().spawn(async move { p.exists() }).await {
				break;
			}
		}
		Cx.update(|Cx| {
			let _ = Handle.update(Cx, |_, _, Cx| View.update(Cx, |v, Cx| v.cursor_to_shown(Next.as_deref(), Cx)));
			*LOOK_FOLLOWED.lock().unwrap() = Next.clone();
			if Next.is_none() {
				crate::folder_view::QUICK_LOOK_OPEN.store(false, Ordering::Relaxed);
			}
			fw_win::look::win::allow_any_foreground();
			crate::look::ipc::send(crate::look::ipc::Msg::AfterDelete(Next), false);
		});
	})
	.detach();

}

fn look_owner(Showing: Option<&Path>, Cx: &mut App) -> Option<(AnyWindowHandle, Entity<FolderView>)> {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	let mut Lists: Vec<(AnyWindowHandle, Entity<FolderView>)> = Vec::new();
	for (Handle, Ws) in List.into_iter().rev() {
		let Some(Ws) = Ws.upgrade() else { continue };
		let Ws = Ws.read(Cx);
		if Ws.picker().is_some() {
			continue;
		}
		let Active = Ws.active_tab_index();
		let (mut Front, mut Rest) = (Vec::new(), Vec::new());
		for (Ix, (View, Other)) in Ws.tab_panes().into_iter().enumerate() {
			let Side = if Ix == Active { &mut Front } else { &mut Rest };
			Side.push(View);
			if let Some(Other) = Other {
				Side.push(Other);
			}
		}
		for View in Front.into_iter().chain(Rest) {
			Lists.push((Handle, View));
		}
	}
	let Targets: Vec<Option<PathBuf>> =
		Lists.iter().map(|(_, v)| {
			let Tab = v.read(Cx);
			#[cfg(windows)]
			if let Some((_, _, File, _, _)) = Tab.cloud_file() { return Some(File.address()); }
			Tab.preview_target().map(|(p, _)| p)
		}).collect();
	if let Some(Ix) = look_owner_index(Showing, &Targets) {
		let Owner = Lists.remove(Ix);
		Lists.insert(0, Owner);
	}
	Lists.into_iter().next()

}

pub(crate) fn open_workspaces(Cx: &App) -> Vec<(AnyWindowHandle, WeakEntity<Workspace>)> {
	Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default()
}

pub fn refresh_places_everywhere(Cx: &mut App) {
	for (_, Ws) in open_workspaces(Cx) {
		if let Some(Ws) = Ws.upgrade() {
			Ws.update(Cx, |w, Cx| w.places.update(Cx, |p, Cx| p.refresh(Cx)));
		}
	}
}

static CLOSE_ASKED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

static CLOSING: std::sync::Mutex<Vec<(isize, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

const CLOSING_TTL: std::time::Duration = std::time::Duration::from_secs(30);

fn mark_closing(Hwnd: isize) {
	if let Ok(mut G) = CLOSING.lock() {
		let Now = std::time::Instant::now();
		G.retain(|(_, t)| Now.saturating_duration_since(*t) < CLOSING_TTL);
		G.push((Hwnd, Now));
	}
}

fn closing_has(List: &[(isize, std::time::Instant)], Hwnd: isize, Now: std::time::Instant) -> bool {
	Hwnd != 0 && List.iter().any(|(h, t)| *h == Hwnd && Now.saturating_duration_since(*t) < CLOSING_TTL)
}

pub(crate) fn going_away(Hwnd: isize) -> bool {

	if Hwnd == 0 {
		return false;
	}
	let Asked = CLOSING.lock().is_ok_and(|G| closing_has(&G, Hwnd, std::time::Instant::now()));
	Asked || !fw_win::window::exists(Hwnd) || fw_win::window::close_pending(Hwnd)

}

fn note_close_asked() {
	if let Ok(mut G) = CLOSE_ASKED.lock() {
		*G = Some(std::time::Instant::now());
	}
}

pub(crate) fn close_took() -> Option<std::time::Duration> {
	CLOSE_ASKED.lock().ok().and_then(|mut G| G.take()).map(|t| t.elapsed())
}

fn timed_close_step<R>(What: &str, F: impl FnOnce() -> R) -> R {

	let t = std::time::Instant::now();
	let r = F();
	let Ms = t.elapsed().as_millis();
	if Ms >= 150 {
		log::warn!("close: {What} took {Ms} ms");
	}
	r

}

pub(crate) fn hide_all_windows(Cx: &mut App) {
	for w in Cx.windows() {
		let _ = w.update(Cx, |_, Window, _| Workspace::hide_window(Window));
	}
}

pub fn save_all_sessions(Cx: &mut App) {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (Handle, Ws) in List {
		let Some(Ws) = Ws.upgrade() else { continue };
		if Ws.read(Cx).picker.is_some() {
			continue;
		}
		let _ = Handle.update(Cx, |_, Window, Cx| {
			Ws.update(Cx, |w, Cx| w.save_session(Window, Cx));
		});
	}

}

pub(crate) fn windows_to_save(Cx: &mut App) -> Vec<crate::restart_windows::SavedWindow> {

	let mut List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	let Front = Cx.active_window().map(|w| w.window_id());
	List.sort_by_key(|(Handle, _)| Some(Handle.window_id()) == Front);
	let mut Out = Vec::new();
	for (Handle, Ws) in List {
		let Some(Ws) = Ws.upgrade() else { continue };
		if Ws.read(Cx).picker.is_some() {
			continue;
		}
		let Saved = Handle.update(Cx, |_, Window, Cx| {
			let Placement = MainPlacement::capture(Window, Cx);
			let Ws = Ws.read(Cx);
			let (Tabs, Panes, Marks) = Ws.session_now(Cx);
			let Session = crate::settings::NamedSession { name: Ws.session_name.clone().unwrap_or_default(), tabs: Tabs, panes: Panes, active: Ws.active, marks: Marks };
			let (Bounds, Display) = Placement.map_or((None, None), |p| (Some(p.bounds), p.display));
			crate::restart_windows::SavedWindow { session: Session, bounds: Bounds, display: Display }
		});
		Out.extend(Saved.ok());
	}
	Out

}

static PENDING_NAMED: std::sync::Mutex<Option<crate::settings::NamedSession>> = std::sync::Mutex::new(None);

pub fn open_named_session(Name: &str, Cx: &mut App) {

	let Some(Session) = Cx.global::<crate::settings::Settings>().saved_sessions.iter().find(|s| s.name == Name).cloned() else { return };
	*PENDING_NAMED.lock().unwrap() = Some(Session);
	crate::open_main_window(None, None, None, Cx);
	PENDING_NAMED.lock().unwrap().take();

}

fn free_session_name(Taken: &[String]) -> String {
	(1..).map(|n| format!("{} {n}", t!("Oturum"))).find(|n| !Taken.contains(n)).unwrap_or_default()
}

fn remember_named(List: &mut Vec<crate::settings::NamedSession>, Session: crate::settings::NamedSession) {
	match List.iter_mut().find(|s| s.name.eq_ignore_ascii_case(&Session.name)) {
		Some(Old) => *Old = Session,
		None => List.push(Session),
	}
}

fn select_in_open_folder(File: &std::path::Path, Cx: &mut App) -> bool {

	let (Some(Dir), Some(Name)) = (File.parent(), File.file_name()) else { return false };
	let Key = |p: &std::path::Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
	let Want = Key(Dir);
	let Name = Name.to_string_lossy().into_owned();
	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (Handle, Ws) in List.into_iter().rev() {
		let Some(Ws) = Ws.upgrade() else { continue };
		let View = Ws.read(Cx).active_view();
		let Here = matches!(View.read(Cx).location(), Location::Path(p) if Key(p) == Want);
		if !Here {
			continue;
		}
		let Name = Name.clone();
		if Handle
			.update(Cx, |_, Window, Cx| {
				View.update(Cx, |v, Cx| v.select_now(Name, Cx));
				Window.activate_window();
			})
			.is_ok()
		{
			return true;
		}
	}
	false

}

pub static START_SELECT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

static LOOK_FOLLOWED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

fn look_pair(Selection: &[(PathBuf, bool)], InsideArchive: impl Fn(&Path) -> bool) -> Option<(PathBuf, PathBuf)> {
	match Selection {
		[(A, false), (B, false)] if !InsideArchive(A) && !InsideArchive(B) => Some((A.clone(), B.clone())),
		_ => None,
	}
}

fn two_selected_files(Tab: &FolderView) -> Option<(PathBuf, PathBuf)> {

	let mut Sel = Tab.selected.iter().copied();
	let (Some(A), Some(B), None) = (Sel.next(), Sel.next(), Sel.next()) else { return None };
	let Shown: Vec<(PathBuf, bool)> =
		Tab.visible.iter().copied().filter(|&Ei| Ei == A || Ei == B).take(2).filter_map(|Ei| Some((Tab.path_of(Ei)?, Tab.entries.get(Ei as usize)?.is_dir()))).collect();
	look_pair(&Shown, |p| crate::archive_view::split_inside(p).is_some())

}

fn one_selected_file(Tab: &FolderView) -> Option<PathBuf> {

	let mut Sel = Tab.selected.iter().copied();
	let (Some(Ei), None) = (Sel.next(), Sel.next()) else { return None };
	if Tab.entries.get(Ei as usize)?.is_dir() {
		return None;
	}
	Tab.path_of(Ei)

}

pub(crate) fn opens_in_look(path: &std::path::Path, Cx: &App) -> bool {

	let s = Cx.global::<crate::settings::Settings>();
	let Allowed = || {
		use crate::look::{config::LookSettings, system::LookFilter};
		let Filter = Cx.try_global::<LookSettings>().map_or_else(|| LookFilter::from_settings(&LookSettings::load()), LookFilter::from_settings);
		Filter.allows(&path.to_string_lossy())
	};
	picture_opens_in_look(path, s.look_pictures_open, s.directlook_enabled, true) && Allowed()

}

fn picture_opens_in_look(path: &std::path::Path, LookPicturesOpen: bool, DirectlookEnabled: bool, FilterAllows: bool) -> bool {
	LookPicturesOpen
		&& DirectlookEnabled
		&& FilterAllows
		&& path
			.extension()
			.map(|X| X.to_string_lossy().to_lowercase())
			.is_some_and(|X| crate::look::viewers::image::EXTENSIONS.contains(&X.as_str()))
}

pub(crate) fn open_in_quick_look(path: PathBuf, Size: u64) {

	*LOOK_FOLLOWED.lock().unwrap() = Some(path.clone());
	crate::archive_view::look_send(path, Size, false);
	crate::folder_view::QUICK_LOOK_OPEN.store(true, std::sync::atomic::Ordering::Relaxed);

}

pub(crate) fn show_in_quick_look(path: PathBuf, Size: u64) {

	let Open = crate::folder_view::QUICK_LOOK_OPEN.load(std::sync::atomic::Ordering::Relaxed);
	*LOOK_FOLLOWED.lock().unwrap() = Some(path.clone());
	crate::archive_view::look_send(path, Size, Open);
	crate::folder_view::QUICK_LOOK_OPEN.store(true, std::sync::atomic::Ordering::Relaxed);

}

pub(crate) fn has_browser_window(Cx: &App) -> bool {

	let Open = Cx.windows();
	Cx.try_global::<OpenWorkspaces>().is_some_and(|G| {
		G.0.iter().any(|(h, Ws)| {
			Ws.upgrade().is_some_and(|w| w.read(Cx).picker.is_none())
				&& Open.iter().any(|w| w.window_id() == h.window_id())
		})
	})

}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WindowStart {
	Default,
	At(Location),
	RestoreAndAdd(Location),
	Saved(crate::restart_windows::SavedWindow),
}

impl From<Option<Location>> for WindowStart {
	fn from(Start: Option<Location>) -> Self {
		Start.map_or(Self::Default, Self::At)
	}
}

pub(crate) fn can_restore_win_e_session(Prefs: &crate::settings::Settings) -> bool {
	Prefs.run_in_background && Prefs.startup == crate::settings::StartupPref::Continue && !Prefs.session_tabs.is_empty()
}

#[derive(Debug, Default)]
struct FolderCheckCache {
	entries: std::collections::HashMap<PathBuf, bool>,
	last_observed: Option<PathBuf>,
}

impl FolderCheckCache {
	fn get(&self, path: &Path) -> Option<bool> {
		self.entries.get(path).copied()
	}

	fn set(&mut self, path: PathBuf, Valid: bool) {

		if self.entries.len() >= 16 && !self.entries.contains_key(&path) {
			self.entries.clear();
		}
		self.entries.insert(path, Valid);

	}

	fn claim_settings_probe(&mut self, Candidate: Option<&Path>) -> bool {

		if self.last_observed.as_deref() == Candidate {
			return false;
		}
		self.last_observed = Candidate.map(Path::to_path_buf);
		Candidate.is_some()

	}
}

static STARTUP_FOLDER_CACHE: std::sync::OnceLock<std::sync::Mutex<FolderCheckCache>> = std::sync::OnceLock::new();

fn cached_startup_folder(Candidate: &Path) -> Option<bool> {
	STARTUP_FOLDER_CACHE.get_or_init(Default::default).lock().unwrap_or_else(|E| E.into_inner()).get(Candidate)
}

fn store_startup_folder_check(Candidate: PathBuf, Valid: bool) {
	STARTUP_FOLDER_CACHE.get_or_init(Default::default).lock().unwrap_or_else(|E| E.into_inner()).set(Candidate, Valid);
}

fn claim_startup_folder_settings_probe(Candidate: Option<&Path>) -> bool {
	STARTUP_FOLDER_CACHE.get_or_init(Default::default).lock().unwrap_or_else(|E| E.into_inner()).claim_settings_probe(Candidate)
}

fn is_unc_syntax(Raw: &str) -> bool {
	Raw.starts_with(r"\\") || Raw.starts_with("//")
}

fn startup_folder_candidate(Prefs: &crate::settings::Settings) -> Option<PathBuf> {

	use crate::settings::{NewTabOpens, StartupPref};
	let Raw = match Prefs.startup {
		StartupPref::NewTab if Prefs.new_tab_opens == NewTabOpens::Folder => Prefs.new_tab_folder.as_str(),
		StartupPref::Pages if Prefs.startup_pages.len() == 1 => Prefs.startup_pages[0].as_str(),
		_ => return None,
	};
	if Raw.is_empty() || is_unc_syntax(Raw) {
		return None;
	}
	Some(PathBuf::from(Raw))

}

fn verify_local_folder(p: &Path) -> bool {
	!fw_win::drives::is_network_path(p) && p.is_dir()
}

fn needs_startup_folder_check(Msg: &str) -> bool {

	let Trimmed = Msg.trim();
	if Trimmed.is_empty() || Trimmed == WIN_E_ARG {
		return true;
	}
	if Trimmed == WIN_E_PLACE {
		return false;
	}
	parse_launch(Msg).0 == Location::Home

}

fn forwarded_launch_with(Msg: &str, StartupDir: Option<&Path>) -> (Location, Option<String>) {

	if Msg.trim() == WIN_E_ARG
		&& let Some(Dir) = StartupDir
	{
		return (Location::Path(Dir.to_path_buf()), None);
	}
	parse_launch(Msg)

}

pub(crate) fn win_e_folder(Msg: &str, Prefs: &crate::settings::Settings) -> Option<Location> {

	if Msg.trim() != WIN_E_ARG { return None; }
	startup_folder(Prefs).map(Location::Path)

}

#[cfg(test)]
fn forwarded_launch(Msg: &str, Prefs: &crate::settings::Settings) -> (Location, Option<String>) {
	win_e_folder(Msg, Prefs).map_or_else(|| parse_launch(Msg), |folder| (folder, None))
}

pub(crate) fn startup_folder(Prefs: &crate::settings::Settings) -> Option<PathBuf> {

	let p = startup_folder_candidate(Prefs)?;
	verify_local_folder(&p).then_some(p)

}

fn launch_window_start_with(
	Msg: &str,
	HasBrowserWindow: bool,
	Loc: Location,
	Prefs: &crate::settings::Settings,
	HasStartupFolder: bool,
) -> WindowStart {

	if !HasBrowserWindow {
		if Msg.trim().is_empty() {
			return WindowStart::Default;
		}
		if (Msg.trim() == WIN_E_ARG || Loc == Location::this_pc() && !Msg.starts_with(SELECT_PREFIX)) && can_restore_win_e_session(Prefs) {
			return WindowStart::RestoreAndAdd(Loc);
		}
	}
	let Trimmed = Msg.trim();
	if Loc == Location::Home && Trimmed != WIN_E_ARG && Trimmed != WIN_E_PLACE && HasStartupFolder {
		return WindowStart::Default;
	}
	WindowStart::At(Loc)

}

#[cfg(test)]
fn launch_window_start(Msg: &str, HasBrowserWindow: bool, Loc: Location, Prefs: &crate::settings::Settings) -> WindowStart {
	launch_window_start_with(Msg, HasBrowserWindow, Loc, Prefs, startup_folder(Prefs).is_some())
}

pub(crate) fn names_no_folder(Msg: &str) -> bool {

	let t = Msg.trim();
	t.is_empty() || t == WIN_E_ARG || t == fw_core::history::HOME_SHELL_PARSING

}

pub(crate) fn names_no_folder_for(Msg: &str, ThisPcOpensHome: bool) -> bool {
	names_no_folder(Msg) || (ThisPcOpensHome && !Msg.starts_with(SELECT_PREFIX) && parse_launch(Msg).0.is_this_pc())
}

pub fn route_ipc(Msg: String, Cx: &mut App) {
	route_ipc_shown(Msg, Cx);
}

const STARTUP_PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

enum RouteStep {
	Done(bool),
	NeedsProbe { msg: String, ours: bool, candidate: PathBuf },
}

async fn probe_startup_folder_bounded(Candidate: PathBuf, Cx: &mut AsyncApp) -> bool {

	let Probe = Candidate.clone();
	let ProbeTask = Cx.background_spawn(async move {
		let IsOk = verify_local_folder(&Probe);
		store_startup_folder_check(Probe, IsOk);
		IsOk
	});
	let timeout = Cx.background_executor().timer(STARTUP_PROBE_LIMIT);
	match futures::future::select(ProbeTask, timeout).await {
		futures::future::Either::Left((IsOk, _)) => IsOk,
		futures::future::Either::Right((_, pending)) => {
			pending.detach();
			false
		}
	}

}

pub fn route_ipc_shown(Msg: String, Cx: &mut App) -> bool {
	match route_ipc_step(Msg, Cx) {
		RouteStep::Done(Shown) => Shown,
		RouteStep::NeedsProbe { msg: Msg, ours: Ours, candidate: Candidate } => {
			Cx.spawn(async move |Cx| {
				let Valid = probe_startup_folder_bounded(Candidate.clone(), Cx).await;
				Cx.update(|Cx| {
					route_ipc_with_startup_folder(Msg, Ours, Valid.then_some(Candidate), Cx);
				});
			})
			.detach();
			true
		}
	}
}

pub fn route_ipc_with_ack(Msg: String, Cx: &mut App, Done: impl FnOnce(bool, &mut App) + 'static) {
	match route_ipc_step(Msg, Cx) {
		RouteStep::Done(Shown) => Done(Shown, Cx),
		RouteStep::NeedsProbe { msg: Msg, ours: Ours, candidate: Candidate } => {
			Cx.spawn(async move |Cx| {
				let Valid = probe_startup_folder_bounded(Candidate.clone(), Cx).await;
				Cx.update(|Cx| {
					let Shown = route_ipc_with_startup_folder(Msg, Ours, Valid.then_some(Candidate), Cx);
					Done(Shown, Cx);
				});
			})
			.detach();
		}
	}
}

fn route_ipc_step(Msg: String, Cx: &mut App) -> RouteStep {

	if Msg.trim() == crate::search_pipe::QUIT_MSG {
		Cx.defer(crate::background::quit_all);
		return RouteStep::Done(true);
	}
	if crate::search_pipe::handle_private(&Msg, Cx.global::<crate::settings::Settings>().name_index) {
		return RouteStep::Done(true);
	}
	if let Some(M) = crate::dock::control::MenuSettings::decode(&Msg) {
		if crate::dock::control::MenuSettings::of(Cx.global::<crate::settings::Settings>()) != M {
			crate::settings::update(Cx, move |s| M.apply(s));
		}
		return RouteStep::Done(true);
	}
	if let Some(Pipe) = Msg.strip_prefix(crate::picker::PICK_PREFIX) {
		crate::picker::begin(Pipe.to_string(), Cx);
		return RouteStep::Done(true);
	}
	match crate::look::ipc::ToApp::decode(&Msg) {
		Some(crate::look::ipc::ToApp::LookClosed) => {
			crate::folder_view::QUICK_LOOK_OPEN.store(false, std::sync::atomic::Ordering::Relaxed);
			*LOOK_FOLLOWED.lock().unwrap() = None;
			crate::quick_search::preview_closed(Cx);
			return RouteStep::Done(true);
		}
		Some(crate::look::ipc::ToApp::Step(Forward)) => {
			step_quick_look(Forward, Cx);
			return RouteStep::Done(true);
		}
		Some(crate::look::ipc::ToApp::Delete(Shown, Permanently)) => {
			delete_from_quick_look(Shown, Permanently, Cx);
			return RouteStep::Done(true);
		}
		Some(crate::look::ipc::ToApp::OpenSettings) => {
			crate::settings_view::open_page(crate::settings_view::Page::Look, Cx);
			return RouteStep::Done(show_settings(Cx));
		}
		None => {}
	}
	if let Some(Page) = Msg.strip_prefix(crate::settings_view::OPEN_PAGE_PREFIX) {
		crate::settings_view::open_link(Page.trim(), Cx);
		return RouteStep::Done(show_settings(Cx));
	}
	if let Some(File) = Msg.strip_prefix(SELECT_HERE_PREFIX) {
		if !select_in_open_folder(std::path::Path::new(File), Cx) {
			return route_ipc_step(format!("{SELECT_PREFIX}{File}"), Cx);
		}
		return RouteStep::Done(true);
	}
	#[cfg(target_os = "linux")]
	if let Some(Rest) = Msg.strip_prefix(PROPERTIES_PREFIX) {
		let Paths: Vec<PathBuf> = Rest.split('\0').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
		if !Paths.is_empty() {
			let Images = Cx
				.try_global::<OpenWorkspaces>()
				.and_then(|G| G.0.iter().rev().find_map(|(_, Ws)| Ws.upgrade().map(|w| w.read(Cx).images.clone())))
				.unwrap_or_else(|| crate::look::LookManager::images(Cx));
			crate::properties_view::open(Paths, Images, Cx);
		}
		return RouteStep::Done(true);
	}
	if Msg.trim() == fw_win::jumplist::NEW_WINDOW_ARG {
		let Start = untargeted_launch_tab(Cx.global::<crate::settings::Settings>());
		return RouteStep::Done(crate::open_main_window_made(Some(Start), None, None, Cx));
	}
	if crate::snip::is_arg(Some(Msg.trim())) {
		crate::snip::start(Cx);
		return RouteStep::Done(true);
	}
	if Msg.trim() == crate::downloads_view::LAUNCH_ARG {
		if !Cx.global::<crate::settings::Settings>().hd_downloads_in_tab && crate::hyperdownload::open_window(Vec::new(), Cx) {
			return RouteStep::Done(true);
		}
		crate::downloads_view::open_window(Cx);
		return RouteStep::Done(true);
	}
	if Msg.trim() == crate::quick_search::LAUNCH_ARG {
		crate::quick_search::toggle(Cx);
		return RouteStep::Done(true);
	}
	if let Some(Gid) = Msg.trim().strip_prefix(crate::hyperdownload::FOLLOW_PREFIX) {
		crate::hyperdownload::follow(Gid.to_string(), Cx);
		return RouteStep::Done(true);
	}
	crate::shell::desktop::open::mark("main: the line to open a place arrived");
	let (Msg, Ours) = match Msg.strip_prefix(SELECT_TAB_PREFIX) {
		Some(File) => (format!("{SELECT_PREFIX}{File}"), true),
		None => (Msg, false),
	};
	if names_no_folder_for(&Msg, Cx.global::<crate::settings::Settings>().this_pc_opens_home) && !Ours && Cx.global::<crate::settings::Settings>().reuse_window_on_launch && bring_forward_open_window(Cx) {
		crate::shell::desktop::open::mark("main: the open window was brought forward, no tab");
		return RouteStep::Done(true);
	}
	if needs_startup_folder_check(&Msg)
		&& let Some(Candidate) = startup_folder_candidate(Cx.global::<crate::settings::Settings>())
	{
		if let Some(Valid) = cached_startup_folder(&Candidate) {
			let refresh = Candidate.clone();
			Cx.background_spawn(async move {
				let IsOk = verify_local_folder(&refresh);
				store_startup_folder_check(refresh, IsOk);
			})
			.detach();
			return RouteStep::Done(route_ipc_with_startup_folder(Msg, Ours, Valid.then_some(Candidate), Cx));
		}
		return RouteStep::NeedsProbe { msg: Msg, ours: Ours, candidate: Candidate };
	}
	RouteStep::Done(route_ipc_with_startup_folder(Msg, Ours, None, Cx))

}

fn route_ipc_with_startup_folder(Msg: String, Ours: bool, StartupDir: Option<PathBuf>, Cx: &mut App) -> bool {

	let (Loc, Select) = if Msg.trim().is_empty() {
		(untargeted_launch_tab(Cx.global::<crate::settings::Settings>()), None)
	} else {
		forwarded_launch_with(&Msg, StartupDir.as_deref())
	};
	if let Location::Path(p) = &Loc {
		crate::launch_prefetch::start(p);
	}
	let List = if Cx.global::<crate::settings::Settings>().launch_in_new_window && !Ours {
		Vec::new()
	} else {
		Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default()
	};
	for (Handle, Ws) in List.into_iter().rev() {
		let Some(Ws) = Ws.upgrade() else { continue };
		if Handle.update(Cx, |_, Window, _| going_away(crate::look::window::hwnd_of(Window))).unwrap_or(false) {
			continue;
		}
		if Ws.read(Cx).picker.is_some() {
			continue;
		}
		let OnCurrent = Handle
			.update(Cx, |_, Window, _| fw_win::switcher::source::is_on_current_virtual_desktop(crate::look::window::hwnd_of(Window)))
			.unwrap_or(false);
		if !OnCurrent {
			continue;
		}
		let (Target, Sel) = (Loc.clone(), Select.clone());
		let IsOk = Handle
			.update(Cx, |_, Window, Cx| {
				Ws.update(Cx, |w, Cx| w.open_tab_selecting(Target, Sel, Window, Cx));
				let Hwnd = crate::look::window::hwnd_of(Window);
				fw_win::window::reveal_workspace(Hwnd);
				if Hwnd == 0 || fw_win::switcher::activate::activate(&mut fw_win::switcher::activate::Win32Ops, Hwnd) == fw_win::switcher::activate::Outcome::Gone {
					Window.activate_window();
				}
			})
			.is_ok();
		if IsOk {
			crate::shell::desktop::open::mark("main: the place is open in a new tab and the window asked to come forward");
			return true;
		}
	}
	*START_SELECT.lock().unwrap() = Select;
	let Start = launch_window_start_with(&Msg, has_browser_window(Cx), Loc, Cx.global::<crate::settings::Settings>(), StartupDir.is_some());
	let Made = crate::open_main_window_in_front_with_start(Start, None, Cx).is_some();
	crate::shell::desktop::open::mark("main: a new window was made for the place");
	Made

}

pub(crate) fn bring_forward_open_window(Cx: &mut App) -> bool {

	let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
	for (Handle, Ws) in List.into_iter().rev() {
		let Some(Ws) = Ws.upgrade() else { continue };
		if Handle.update(Cx, |_, Window, _| going_away(crate::look::window::hwnd_of(Window))).unwrap_or(false) {
			continue;
		}
		if Ws.read(Cx).picker.is_some() {
			continue;
		}
		let IsOk = Handle
			.update(Cx, |_, Window, _| {
				let Hwnd = crate::look::window::hwnd_of(Window);
				fw_win::window::reveal_workspace(Hwnd);
				if Hwnd == 0 || fw_win::switcher::activate::activate(&mut fw_win::switcher::activate::Win32Ops, Hwnd) == fw_win::switcher::activate::Outcome::Gone {
					Window.activate_window();
				}
			})
			.is_ok();
		if IsOk {
			return true;
		}
	}
	false

}

pub fn show_in_folder_from(From: AnyWindowHandle, File: &Path, Cx: &mut App) {

	let (Loc, Select) = parse_launch(&format!("{SELECT_PREFIX}{}", File.display()));
	let Here = Cx
		.try_global::<OpenWorkspaces>()
		.and_then(|G| G.0.iter().find(|(h, _)| *h == From).and_then(|(_, Ws)| Ws.upgrade()))
		.filter(|Ws| Ws.read(Cx).picker.is_none());
	if let Some(Ws) = Here
		&& From.update(Cx, |_, Window, Cx| Ws.update(Cx, |w, Cx| w.open_tab_selecting(Loc, Select, Window, Cx))).is_ok()
	{
		return;
	}
	route_ipc(format!("{SELECT_TAB_PREFIX}{}", File.display()), Cx);

}

fn remember_search(history: &mut Vec<String>, Q: &str) {

	let Q = Q.trim();
	if Q.is_empty() {
		return;
	}
	history.retain(|h| !h.eq_ignore_ascii_case(Q) && fw_core::entry::fold_case(h) != fw_core::entry::fold_case(Q));
	history.insert(0, Q.to_string());
	history.truncate(10);

}

fn search_history_step(Sel: Option<usize>, Rows: usize, Down: bool) -> Option<usize> {

	if Rows == 0 {
		return None;
	}
	Some(match (Sel, Down) {
		(None, true) => 0,
		(None, false) => Rows - 1,
		(Some(I), true) => (I + 1) % Rows,
		(Some(I), false) => (I + Rows - 1) % Rows,
	})

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TcKey {
	Copy,
	Move,
	NewFolder,
	Delete,
	Mark,
}

fn tc_key(Key: &Keystroke) -> Option<TcKey> {

	let M = &Key.modifiers;
	if M.control || M.alt || M.shift || M.platform {
		return None;
	}
	match Key.key.as_str() {
		"f5" => Some(TcKey::Copy),
		"f6" => Some(TcKey::Move),
		"f7" => Some(TcKey::NewFolder),
		"f8" => Some(TcKey::Delete),
		"insert" => Some(TcKey::Mark),
		_ => None,
	}

}

#[cfg(test)]
mod tc_key_tests {
	use super::{TcKey, tc_key};
	use gpui::{Keystroke, OperatingSystem};

	#[test]
	fn only_the_bare_keys_are_total_commanders() {

		let K = |s: &str| tc_key(&Keystroke::parse_with_os(s, OperatingSystem::Windows).unwrap());
		assert_eq!(K("f5"), Some(TcKey::Copy));
		assert_eq!(K("f6"), Some(TcKey::Move));
		assert_eq!(K("f7"), Some(TcKey::NewFolder));
		let Phone = fw_core::Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\?\usb#vid_04e8\SID-{10001,,242114080768}".into(), name: String::new() };
		assert!(super::is_device_folder(&Phone));
		assert!(!super::is_device_folder(&fw_core::Location::this_pc()));
		assert!(!super::is_device_folder(&fw_core::Location::Home));
		assert_eq!(K("f8"), Some(TcKey::Delete));
		assert_eq!(K("insert"), Some(TcKey::Mark));
		assert_eq!(K("shift-f5"), None);
		assert_eq!(K("ctrl-insert"), None);
		assert_eq!(K("shift-insert"), None);
		assert_eq!(K("alt-f7"), None);
		assert_eq!(K("f9"), None);

	}
}

#[cfg(test)]
mod search_history_tests {
	use super::search_history_step;

	#[test]
	fn the_arrow_keys_walk_the_previous_searches_and_wrap() {

		assert_eq!(search_history_step(None, 4, true), Some(0), "down starts at the first search");
		assert_eq!(search_history_step(None, 4, false), Some(3), "up starts at the clear row");
		assert_eq!(search_history_step(Some(0), 4, true), Some(1));
		assert_eq!(search_history_step(Some(3), 4, true), Some(0), "down past the clear row wraps to the top");
		assert_eq!(search_history_step(Some(0), 4, false), Some(3), "up past the first search wraps to the clear row");
		assert_eq!(search_history_step(Some(2), 4, false), Some(1));
		assert_eq!(search_history_step(None, 0, true), None, "no list, no highlight");

	}
}

fn one_tab_per_window(Loc: &Location) -> bool {
	matches!(Loc, Location::Settings | Location::RecycleBin | Location::Downloads | Location::WhatsNew)
}

fn same_place(A: &Location, B: &Location, ThisPcOpensHome: bool) -> bool {

	let Norm = |L: &Location| if ThisPcOpensHome && L.is_this_pc() { Location::Home } else { L.clone() };
	Norm(A) == Norm(B)

}

fn click_opens_tab(On: bool, Dialog: bool, Front: &Location, To: &Location, ThisPcOpensHome: bool) -> bool {
	On && !Dialog && !one_tab_per_window(To) && !same_place(Front, To, ThisPcOpensHome)
}

fn should_reuse_tab(Loc: &Location, ReuseExistingTab: bool) -> bool {
	one_tab_per_window(Loc) || (!matches!(Loc, Location::Home) && ReuseExistingTab)
}

fn new_tab_start(CurrentFolder: bool, Front: Option<Location>) -> Location {
	match Front.filter(|Loc| CurrentFolder && !one_tab_per_window(Loc)) {
		Some(Location::Search { root: Root, .. }) => Location::Path(Root),
		Some(Loc) => Loc,
		None => Location::Home,
	}
}

fn untouched_new_tab(Tabs: &[Vec<Location>], Active: usize, Start: &Location, ThisPcOpensHome: bool) -> Option<usize> {

	let IsNew = |Panes: &Vec<Location>| !Panes.is_empty() && Panes.iter().all(|L| same_place(L, Start, ThisPcOpensHome));
	if Tabs.get(Active).is_some_and(IsNew) { Some(Active) } else { Tabs.iter().position(IsNew) }

}

fn duplicate_tabs<K: PartialEq>(Keys: &[K], Active: usize) -> Vec<usize> {

	let mut Gone = Vec::new();
	for (I, K) in Keys.iter().enumerate() {
		let Keeper = if Keys.get(Active) == Some(K) { Active } else { Keys.iter().position(|O| O == K).unwrap_or(I) };
		if I != Keeper {
			Gone.push(I);
		}
	}
	Gone

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PaneCard {
	tab: u64,
	open: bool,
	grow: bool,
	serial: u64,
}

fn pane_card_on_hover(Card: Option<PaneCard>, Tab: u64, On: bool, Serial: u64) -> Option<PaneCard> {
	match (Card, On) {
		(Some(_), true) => Some(PaneCard { tab: Tab, open: true, grow: false, serial: Serial }),
		(None, true) => Some(PaneCard { tab: Tab, open: true, grow: true, serial: Serial }),
		(Some(c), false) if c.tab == Tab && c.open => Some(PaneCard { tab: Tab, open: false, grow: false, serial: Serial }),
		(c, false) => c,
	}
}

fn tab_pane_card(Card: PaneCard, Name: SharedString, TabW: f32, TabH: f32, p: &Palette) -> impl IntoElement {

	let Body = h_flex()
		.id(("tab-pane-card", Card.tab))
		.w(px(TabW.max(140.)))
		.h(px(26.0f32))
		.px_2()
		.gap_2()
		.items_center()
		.overflow_hidden()
		.rounded(theme::RADIUS_SM)
		.bg(p.card_bg)
		.border_1()
		.border_color(p.border)
		.shadow_md()
		.text_xs()
		.text_color(p.text_secondary)
		.child(Icon::new(L::Columns2).size(icon::XS).text_color(p.accent))
		.child(div().min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().child(Name));
	let Animate = crate::settings::animations();
	let Ms = std::time::Duration::from_millis(180u64);
	let Body: AnyElement = match (Card.open, Animate) {
		(true, true) if Card.grow => Body
			.with_animation(("tab-pane-card-in", Card.serial), Animation::new(Ms).with_easing(ease_out_quint()), |El, t| {
				El.h(px(26.0f32 * t)).opacity(t)
			})
			.into_any_element(),
		(true, _) => Body.into_any_element(),
		(false, true) => Body
			.with_animation(("tab-pane-card-out", Card.serial), Animation::new(Ms).with_easing(ease_out_quint()), |El, t| {
				El.h(px(26.0f32 * (1. - t))).opacity(1. - t)
			})
			.into_any_element(),
		(false, false) => div().into_any_element(),
	};
	div().absolute().top(px(TabH + 2.)).left_0().child(deferred(anchored().snap_to_window().child(Body)))

}

#[cfg(test)]
mod pane_card_tests {
	use super::{PaneCard, pane_card_on_hover};

	#[test]
	fn the_card_folds_out_once_and_follows_the_pointer_along_the_tabs() {

		let A = pane_card_on_hover(None, 1, true, 1);
		assert_eq!(A, Some(PaneCard { tab: 1, open: true, grow: true, serial: 1 }), "from outside: it folds out");
		let B = pane_card_on_hover(A, 2, true, 2);
		assert_eq!(B, Some(PaneCard { tab: 2, open: true, grow: false, serial: 2 }));
		assert_eq!(pane_card_on_hover(B, 1, false, 3), B);
		let Closing = pane_card_on_hover(B, 2, false, 4);
		assert_eq!(Closing, Some(PaneCard { tab: 2, open: false, grow: false, serial: 4 }));
		assert_eq!(pane_card_on_hover(Closing, 3, true, 5), Some(PaneCard { tab: 3, open: true, grow: false, serial: 5 }));
		assert_eq!(pane_card_on_hover(None, 3, false, 6), None, "no card: leaving opens none");

	}
}

#[cfg(test)]
mod duplicate_tab_tests {
	use super::duplicate_tabs;

	#[test]
	fn of_tabs_that_show_the_same_the_one_in_front_or_the_first_stays() {

		assert_eq!(duplicate_tabs(&["a", "b", "a", "c", "a"], 3), vec![2, 4]);
		assert_eq!(duplicate_tabs(&["a", "b", "a", "c", "a"], 2), vec![0, 4], "the tab in front stays");
		assert!(duplicate_tabs(&["a", "b", "c"], 0).is_empty());
		assert_eq!(duplicate_tabs(&[("a", None), ("a", Some("b")), ("a", None)], 1), vec![2], "a dual tab differs from a single one");

	}
}

#[cfg(test)]
mod new_tab_tests {
	use super::new_tab_start;
	use fw_core::Location;
	use std::path::PathBuf;

	#[test]
	fn a_new_tab_starts_at_home_or_where_the_front_tab_is() {

		let folder = Location::Path(PathBuf::from(r"C:\Work"));
		assert_eq!(new_tab_start(false, Some(folder.clone())), Location::Home);
		assert_eq!(new_tab_start(true, Some(folder.clone())), folder);
		assert_eq!(new_tab_start(true, None), Location::Home);

	}

	#[test]
	fn a_new_tab_from_a_search_opens_the_folder_it_started_from() {

		let search = Location::Search { root: PathBuf::from(r"C:\Work"), query: "report".into() };
		assert_eq!(new_tab_start(true, Some(search)), Location::Path(PathBuf::from(r"C:\Work")));

	}

	#[test]
	fn a_new_tab_from_settings_or_the_recycle_bin_starts_at_home() {

		assert_eq!(new_tab_start(true, Some(Location::Settings)), Location::Home);
		assert_eq!(new_tab_start(true, Some(Location::RecycleBin)), Location::Home);
		assert_eq!(new_tab_start(true, Some(Location::Downloads)), Location::Home);

	}
}

pub(crate) fn tab_terminal_dir(Loc: &Location) -> Option<PathBuf> {

	let Location::Path(p) = Loc else { return None };
	(!fw_core::hyperdrive::is_cloud(p) && !fw_win::ftp::is_remote(p) && fw_win::network::server_root(p).is_none() && !crate::nav_touch::may_hold_archive(p))
		.then(|| p.clone())

}

impl Workspace {
	pub(crate) fn new(
		Start: WindowStart,
		Ipc: Option<futures::channel::mpsc::UnboundedReceiver<String>>,
		window: &mut Window,
		Cx: &mut Context<Self>,
	) -> Self {

		fw_win::press_activate::install(crate::look::window::hwnd_of(window));
		fw_win::portable::mark_window(crate::look::window::hwnd_of(window), crate::installer::window_app_id());
		if let Some(mut Rx) = Ipc {
			Cx.spawn_in(window, async move |This, Cx| {
				use futures::StreamExt;
				while let Some(Msg) = Rx.next().await {
					let Candidate = Cx
						.update(|_, Cx| {
							(Msg.trim() == WIN_E_ARG)
								.then(|| startup_folder_candidate(Cx.global::<crate::settings::Settings>()))
								.flatten()
						})
						.ok()
						.flatten();
					let StartupDir = match Candidate {
						Some(path) => {
							let Probe = path.clone();
							let Valid = Cx.background_spawn(async move { verify_local_folder(&Probe) }).await;
							store_startup_folder_check(path.clone(), Valid);
							Valid.then_some(path)
						}
						None => None,
					};
					let IsOk = This
						.update_in(Cx, |Ws, window, Cx| {
							let (Loc, Select) = forwarded_launch_with(&Msg, StartupDir.as_deref());
							Ws.open_tab_selecting(Loc, Select, window, Cx);
							window.activate_window();
						})
						.is_ok();
					if !IsOk {
						break;
					}
				}
			})
			.detach();
		}
		let places = Cx.new(Places::new);
		let Images = Cx.new(ImageCache::new);
		Cx.observe(&Images, |_, _, Cx| Cx.notify()).detach();
		let Ops = Cx.global::<crate::status_center::OpsGlobal>().0.clone();
		Cx.observe(&Ops, |_, _, Cx| Cx.notify()).detach();
		let preview = {
			let Images = Images.clone();
			Cx.new(|Cx| Preview::new(Images, Cx))
		};
		Cx.observe(&places, |_, places, Cx| {
			update_jump_list(places.read(Cx), &Cx.global::<crate::settings::Settings>().pinned_names);
			Cx.notify()
		})
		.detach();
		let Address = Cx.new(|Cx| InputState::new(window, Cx).placeholder(t!("Yol girin")));
		let search = Cx.new(|Cx| InputState::new(window, Cx).placeholder(t!("Ada ya da *.pdf gibi bir kalıba göre arayın; Enter alt klasörlere de bakar")));
		let FilterInput = Cx.new(|Cx| InputState::new(window, Cx).placeholder(t!("Dosya adı")));

		let mut Subs = Vec::new();
		let Ws = Cx.entity().downgrade();
		let WindowId = window.window_handle().window_id();
		Subs.push(Cx.intercept_keystrokes(move |Ev, window, Cx| {
			if window.window_handle().window_id() != WindowId || Ev.keystroke.key != "backspace" {
				return;
			}
			if let Some(Ws) = Ws.upgrade() {
				Ws.update(Cx, |This, Cx| This.handle_parent_backspace(&Ev.keystroke, window, Cx));
			}
		}));
		let Ws = Cx.entity().downgrade();
		Subs.push(Cx.intercept_keystrokes(move |Ev, window, Cx| {
			if window.window_handle().window_id() != WindowId {
				return;
			}
			if let Some(Ws) = Ws.upgrade() {
				Ws.update(Cx, |This, Cx| {
					if This.tabbar_focus.is_focused(window) {
						This.tabbar_key(&Ev.keystroke, window, Cx);
					} else if This.sidebar_focus.is_focused(window) {
						This.sidebar_key(&Ev.keystroke, window, Cx);
					}
				});
			}
		}));
		let Ws = Cx.entity().downgrade();
		Subs.push(Cx.intercept_keystrokes(move |Ev, window, Cx| {
			if window.window_handle().window_id() != WindowId || tc_key(&Ev.keystroke).is_none() {
				return;
			}
			if let Some(Ws) = Ws.upgrade() {
				Ws.update(Cx, |This, Cx| This.handle_tc_key(&Ev.keystroke, window, Cx));
			}
		}));
		Subs.push(Cx.subscribe_in(&Address, window, |This, Input, Ev: &InputEvent, window, Cx| match Ev {
			InputEvent::PressEnter { .. } => {
				let FromCompletion = This.addr_sel.and_then(|I| This.addr_suggest.get(I)).is_some();
				let Text = match This.addr_sel.and_then(|I| This.addr_suggest.get(I)) {
					Some(p) => p.to_string_lossy().into_owned(),
					None => Input.read(Cx).value().to_string(),
				};
				This.finish_address_edit();
				if Text.trim().to_lowercase().starts_with("shell:") {
					let t = Text.trim().to_string();
					let Work = Cx.background_spawn(async move { fw_win::shell::resolve_shell_path(&t) });
					Cx.spawn_in(window, async move |This, Cx| {
						if let Some(p) = Work.await {
							let _ = This.update_in(Cx, |Ws, window, Cx| Ws.navigate(Location::Path(p), window, Cx));
						}
					})
					.detach();
					This.focus_active(window, Cx);
					Cx.notify();
					return;
				}
				This.enter_address_text(Text, FromCompletion, window, Cx);
			}
			InputEvent::Blur if !crate::fluent_menu::is_open(Cx) => {
				This.finish_address_edit();
				Cx.notify();
			}
			InputEvent::Change => {
				This.addr_sel = None;
				if This.editing_address {
					let Text = Input.read(Cx).value().to_string();
					This.update_suggestions(Text, Cx);
				}
			}
			_ => {}
		}));
		Subs.push(Cx.subscribe_in(&FilterInput, window, |This, Input, Ev: &InputEvent, window, Cx| match Ev {
			InputEvent::Change => {
				This.filter_arrow_used = false;
				let Q = Input.read(Cx).value().to_string();
				if let Some(Tab) = This.tabs.get(This.active).map(|t| t.view().clone()) {
					if !Q.is_empty() || Tab.read(Cx).query_by_filter {
						Tab.update(Cx, |v, Cx| v.set_filter_query(Q, Cx));
						if !This.search.read(Cx).value().is_empty() {
							This.search.update(Cx, |s, Cx| s.set_value("", window, Cx));
						}
					}
				}
			}
			InputEvent::PressEnter { .. } => {
				let ArrowUsed = std::mem::take(&mut This.filter_arrow_used);
				if Cx.global::<crate::settings::Settings>().filter_arrow_navigation {
					match This.active_tab().clone().update(Cx, |v, Cx| v.accept_filter_result(ArrowUsed, Cx)) {
						Some(true) if This.filter_bar => This.toggle_filter_bar(window, Cx),
						Some(false) => This.filter_arrow_used = true,
						_ => {}
					}
				} else {
					This.focus_active(window, Cx);
				}
			}
			InputEvent::Blur => This.filter_arrow_used = false,
			_ => {}
		}));
		Subs.push(Cx.subscribe_in(&search, window, |This, Input, Ev: &InputEvent, window, Cx| {
			if let InputEvent::PressEnter { .. } = Ev {
				if Input.read(Cx).value().trim().is_empty()
					&& let Some(I) = This.search_hist_sel.take()
				{
					let history = Cx.global::<crate::settings::Settings>().search_history.clone();
					match history.get(I) {
						Some(Q) => {
							let Q = Q.clone();
							This.search.update(Cx, |s, Cx| s.set_value(Q.clone(), window, Cx));
							This.run_search(Q, window, Cx);
						}
						None if I == history.len() && !history.is_empty() => {
							crate::settings::update(Cx, |s| s.search_history.clear());
							Cx.notify();
						}
						None => {}
					}
					return;
				}
				let Q = Input.read(Cx).value().trim().to_string();
				This.run_search(Q, window, Cx);
				return;
			}
			if let InputEvent::Change = Ev {
				This.search_hist_sel = None;
				let Q = Input.read(Cx).value().to_string();
				if let Some(Tab) = This.tabs.get(This.active).map(|t| t.view().clone()) {
					if !Q.is_empty() || !Tab.read(Cx).query_by_filter {
						Tab.update(Cx, |v, Cx| v.set_query(Q, Cx));
					}
				}
				This.schedule_live_search(Cx);
			}
			if let InputEvent::Blur = Ev {
				if This.search_mode && !crate::fluent_menu::is_open(Cx) {
					This.search_mode = false;
					This.search_hist_sel = None;
					Cx.notify();
				}
			}
		}));

		Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(std::time::Duration::from_secs(60)).await;
				if This.update(Cx, |Ws, Cx| Ws.close_unused_tabs(Cx)).is_err() {
					break;
				}
			}
		})
		.detach();

		Cx.spawn(async move |This, Cx| {
			let mut Last = (gpui_platform_windows::hybrid::switch_count(), gpui_platform_windows::hybrid::mode());
			loop {
				Cx.background_executor().timer(std::time::Duration::from_millis(800)).await;
				if This.upgrade().is_none() {
					break;
				}
				let Now = (gpui_platform_windows::hybrid::switch_count(), gpui_platform_windows::hybrid::mode());
				if Now != Last {
					Last = Now;
					if This.update(Cx, |_, Cx| Cx.notify()).is_err() {
						break;
					}
				}
			}
		})
		.detach();

		Cx.observe_global::<crate::settings::Settings>(|This, Cx| {
			update_jump_list(This.places.read(Cx), &Cx.global::<crate::settings::Settings>().pinned_names);
			This.sync_preview_height(Cx);
			let s = Cx.global::<crate::settings::Settings>();
			if This.picker.is_none() {
				This.preview_open = s.preview_open;
				if This.sidebar_rail != s.sidebar_rail {
					This.sidebar_rail = s.sidebar_rail;
					This.rail_peek = [false; 2];
					This.rail_peek_open = false;
					This.rail_peek_closing = false;
				}
			}
			This.sidebar_open = s.sidebar_open;
			let Candidate = startup_folder_candidate(s);
			if claim_startup_folder_settings_probe(Candidate.as_deref())
				&& let Some(Candidate) = Candidate
			{
				Cx.background_spawn(async move {
					let Valid = verify_local_folder(&Candidate);
					store_startup_folder_check(Candidate, Valid);
				})
				.detach();
			}
			Cx.notify();
		})
		.detach();
		Cx.observe_global::<crate::tags::Tags>(|_, Cx| Cx.notify()).detach();
		Cx.observe_global::<crate::stopped_drives::StoppedDrives>(|_, Cx| Cx.notify()).detach();
		Cx.observe_window_appearance(window, |_: &mut Self, window, Cx| {
			let Dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
			if crate::settings::system_dark_changed(Dark) {
				crate::settings::system_appearance_changed(Dark);
				crate::settings::follow_system_appearance(Cx);
				crate::icon_theme::clear_caches();
				crate::image_cache::clear_for_pack_change(Cx);
				crate::settings::prewarm_icon_pack(Cx);
			}
			window.refresh();
			Cx.notify();
		})
		.detach();
		Cx.observe_window_activation(window, |This: &mut Self, window, Cx| {
			if !window.is_window_active() {
				This.parent_backspace.reset();
				This.recent_keys_let_go(Cx);
				crate::sound_tiles::stop(Cx);
			}
			if window.is_window_active() {
				fw_win::dnd::sweep_drag_images();
				if This.picker.is_none() {
					Cx.default_global::<LastActiveWorkspace>().0 = Some((window.window_handle(), Cx.entity().downgrade()));
				}
			}
			if crate::settings::windows_file_explorer_theme() {
				Cx.notify();
			}
		})
		.detach();
		remember_placement(window, Cx);
		Cx.observe_window_bounds(window, |This: &mut Self, window, Cx| {
			if This.picker.is_none() {
				remember_placement(window, Cx);
			}
			This.preview.update(Cx, |Pv, _| Pv.invalidate_host());
			Cx.notify();
		})
		.detach();
		let Ws = Cx.entity().downgrade();
		window.on_window_should_close(Cx, move |window, Cx| {
			note_close_asked();
			mark_closing(crate::look::window::hwnd_of(window));
			Self::hide_window(window);
			if let Some(Ws) = Ws.upgrade() {
				timed_close_step("saving the session and the settings", || Ws.update(Cx, |w, Cx| w.save_session(window, Cx)));
			}
			timed_close_step("releasing the preview host", || Self::release_preview_host(window));
			true
		});
		let Prefs = Cx.global::<crate::settings::Settings>().clone();
		{
			let Entry = (window.window_handle(), Cx.entity().downgrade());
			let List = &mut Cx.default_global::<OpenWorkspaces>().0;
			List.retain(|(_, w)| w.upgrade().is_some());
			List.push(Entry);
		}
		let Shelf = Cx.new(crate::shelf_view::ShelfView::new);
		let ShelfSub = Cx.subscribe_in(&Shelf, window, |This, _, Ev, window, Cx| This.on_shelf_event(Ev, window, Cx));

		let mut This = Self {
			tabs: Vec::new(),
			active: 0,
			closed: Vec::new(),
			places,
			images: Images,
			ops: Ops,
			preview,
			#[cfg(windows)]
			cloud_preview: None,
			#[cfg(windows)]
			device_preview: None,
			quick_look: None,
			moved_off: Vec::new(),
			preview_open: Prefs.preview_open,
			preview_no_room: false,
			preview_narrow_float: false,
			shelf: Shelf,
			shelf_open: false,
			address: Address,
			editing_address: false,
			address_edit_loc: None,
			search_mode: false,
			search_everywhere: false,
			live_search: None,
			frame_dark: None,
			applied_backdrop: None,
			backdrop_pref_seen: None,
			glass_hwnd: 0,
			glass_dark: None,
			glass_failed: false,
			glass_shown: false,
			glass_cloaked: false,
			glass_capture: fw_win::glass::CaptureMode::Off,
			glass_gen: 0,
			sidebar_lens: false,
			sidebar_lens_claimed: std::cell::Cell::new(false),
			tab_lens: false,
			tab_lens_claimed: false,
			plus_lens_claimed: false,
			addr_suggest: Vec::new(),
			addr_sel: None,
			_addr_task: None,
			search,
			search_hist_sel: None,
			filter_bar: false,
			filter_arrow_used: false,
			filter_input: FilterInput,
			project_naming: None,
			parent_backspace: ParentBackspace::default(),
			sidebar_open: Prefs.sidebar_open,
			compact: None,
			sidebar_w: if Prefs.windows_file_explorer_theme {
				Prefs.sidebar_width_for_explorer_look()
			} else {
				Prefs.sidebar_width
			}
			.clamp(SIDEBAR_MIN, SIDEBAR_MAX),
			sidebar_width_explorer_mode: Prefs.windows_file_explorer_theme,
			sidebar_rail: Prefs.sidebar_rail,
			rail_peek: [false; 2],
			rail_peek_bg: None,
			rail_peek_open: false,
			tab_dropdown_open: false,
			narrow_sidebar_open: false,
			rail_peek_closing: false,
			rail_peek_serial: 0,
			rail_hovering: false,
			rail_intent: fw_win::dock::thin::Intent::default(),
			preview_w: Prefs.preview_width.clamp(PREVIEW_MIN, 2400.0f32),
			floating_preview_row: None,
			preview_dock: preview_dock::Dock::new(Prefs.preview_height),
			_width_save: None,
			session_name: None,
			session_label_cache: None,
			palette: None,
			dialog: None,
			quick_jump: None,
			quick_jump_return_to_name: false,
			bulk: None,
			last_title: String::new(),
			tab_scroll: ScrollHandle::new(),
			sidebar_scroll_hovered: false,
			sidebar_edge: 0,
			_sidebar_edge_task: None,
			tab_scrolled_to: None,
			tabs_vertical: false,
			tab_widths: Vec::new(),
			ext_tab_drag_over: false,
			tab_strip_w: 0.,
			tab_anim: None,
			tab_anim_serial: 0,
			asked_new_tab: false,
			tab_pane_card: None,
			tab_card_wait: None,
			tab_card_serial: 0,
			recent_list: None,
			recent_picked: false,
			drag_hover_tab: None,
			sidebar_ext_drag: false,
			tabbar_focus: Cx.focus_handle(),
			tabbar_cursor: 0,
			sidebar_focus: Cx.focus_handle(),
			sidebar_kb: 0,
			sidebar_kb_rows: std::cell::RefCell::new(Vec::new()),
			sidebar_kb_ring: None,
			pin_insert: None,
			pin_drag_dirs: DragDirCache::default(),
			pin_header_drop: None,
			bookmark_rename: None,
			bookmark_drop: None,
			bookmarks_fit: None,
			side_tree: Default::default(),
			open_libraries: Default::default(),
			picker: None,
			crumb_open: None,
			#[cfg(windows)]
			picker_size_gen: 0,
			viewport_w: 1300.,
			crumb_room: Default::default(),
			hd_installed: crate::addons::installed(crate::hyperdownload::ID).is_some(),
			single_pane_once: false,
			hd_seen: crate::addons::CHANGES.load(std::sync::atomic::Ordering::Relaxed),
			last_session: Vec::new(),
			_bulk_sub: None,
			_palette_sub: None,
			_quick_jump_sub: None,
			_subs: { let mut s = Subs; s.push(ShelfSub); s },
		};
		let mut Saved = None;
		let (Start, ExtraTab) = match Start {
			WindowStart::Default => (None, None),
			WindowStart::At(Loc) => (Some(Loc), None),
			WindowStart::RestoreAndAdd(Loc) => (None, Some(Loc)),
			WindowStart::Saved(w) => {
				Saved = Some(w.session);
				(None, None)
			}
		};
		if Start.is_none() && Saved.is_none() {
			Saved = PENDING_NAMED.lock().unwrap().take();
		}
		match (Start, Saved) {
			(Some(Loc), _) => {
				let Select = START_SELECT.lock().unwrap().take();
				This.open_tab_selecting(Loc, Select, window, Cx)
			}
			(None, Some(Named)) => {
				This.session_name = Some(Named.name.clone()).filter(|n| !n.is_empty());
				This.append_session_tabs(&Named.tabs, &Named.panes, window, Cx);
				if This.tabs.is_empty() {
					This.open_tab(Location::Home, window, Cx);
				}
				This.apply_marks(0, &Named.marks);
				let A = Named.active.min(This.tabs.len() - 1);
				This.activate(A, window, Cx);
			}
			(None, None) if Prefs.startup == crate::settings::StartupPref::Continue && !Prefs.session_tabs.is_empty() => {
				This.append_session_tabs(&Prefs.session_tabs, &Prefs.session_panes, window, Cx);
				This.apply_marks(0, &Prefs.session_tab_marks);
				if Prefs.session_tab_used.len() == This.tabs.len() {
					for (t, Used) in This.tabs.iter_mut().zip(&Prefs.session_tab_used) {
						t.last_front = *Used;
					}
				}
				let A = Prefs.session_active.min(This.tabs.len() - 1);
				This.activate(A, window, Cx);
			}
			(None, None) if Prefs.startup == crate::settings::StartupPref::Pages && !Prefs.startup_pages.is_empty() => {
				for t in &Prefs.startup_pages {
					let Loc = parse_location(t).unwrap_or(Location::Home);
					This.open_tab(Loc, window, Cx);
				}
				This.activate(0, window, Cx);
			}
			(None, None) => match startup_folder_candidate(&Prefs) {
				Some(Candidate) => {
					claim_startup_folder_settings_probe(Some(&Candidate));
					match cached_startup_folder(&Candidate) {
						Some(Valid) => {
							let Loc = if Valid { Location::Path(Candidate.clone()) } else { Location::Home };
							This.open_tab(Loc, window, Cx);
							Cx.background_spawn(async move {
								let IsOk = verify_local_folder(&Candidate);
								store_startup_folder_check(Candidate, IsOk);
							})
							.detach();
						}
						None => {
							This.open_tab(Location::Home, window, Cx);
							let Initial = This.tabs.first().map(|t| t.left.clone());
							Cx.spawn_in(window, async move |Ws, Cx| {
								let Probe = Candidate.clone();
								let Valid = Cx.background_spawn(async move { verify_local_folder(&Probe) }).await;
								store_startup_folder_check(Candidate.clone(), Valid);
								if !Valid {
									return;
								}
								let _ = Ws.update_in(Cx, |Ws, _window, Cx| {
									let Some(Initial) = Initial else { return };
									if Ws.tabs.len() == 1
										&& Ws.tabs[0].left == Initial
										&& Ws.tabs[0].right.is_none()
										&& *Initial.read(Cx).location() == Location::Home
										&& !Initial.read(Cx).history.can_back()
										&& !Initial.read(Cx).history.can_forward()
									{
										Initial.update(Cx, |v, Cx| {
											v.open_place(Location::Path(Candidate), Cx);
											v.history = fw_core::History::new(v.location().clone());
										});
									}
								});
							})
							.detach();
						}
					}
				}
				None => This.open_tab(Location::Home, window, Cx),
			},
		}
		if let Some(Loc) = ExtraTab {
			match This.tab_showing_place(&Loc, Prefs.this_pc_opens_home, Cx) {
				Some(Ix) => This.activate(Ix, window, Cx),
				None => This.open_tab(Loc, window, Cx),
			}
		}
		This.tab_anim = None;
		let Front = This.active;
		for (_, t) in This.tabs.iter_mut().enumerate().filter(|(I, _)| *I != Front) {
			t.used = TabUse::default();
		}
		This

	}

	fn toggle_preview(&mut self, Cx: &mut Context<Self>) {

		let (v, FloatOnce) = if self.preview_at_bottom(Cx) {
			(!self.preview_open, false)
		} else {
			toggle_right_preview(self.preview_open, self.preview_no_room, Cx.global::<crate::settings::Settings>().preview_narrow_mode)
		};
		self.preview_narrow_float = FloatOnce;
		if FloatOnce && self.preview_open {
			Cx.notify();
			return;
		}
		if self.picker.is_some() {
			self.preview_open = v;
			crate::settings::update(Cx, |s| s.picker_preview_open = v);
			Cx.notify();
		} else {
			crate::settings::update(Cx, |s| s.preview_open = v);
		}

	}

	#[cfg(windows)]
	pub(crate) fn set_picker(&mut self, Session: std::rc::Rc<crate::picker::PickSession>, Window: &mut Window, Cx: &mut Context<Self>) {

		let (Patterns, FoldersOnly) = (Session.patterns(), Session.folders_only());
		for t in &mut self.tabs {
			t.right = None;
			t.right_active = false;
			t.left.update(Cx, |v, Cx| {
				v.leave_split();
				v.set_picking(Patterns.clone(), FoldersOnly, Cx);
			});
		}
		Session.name.update(Cx, |St, Cx| St.focus(Window, Cx));
		self.picker = Some(Session);
		Cx.default_global::<PickerWindows>().0.insert(Window.window_handle().window_id());
		Cx.default_global::<MainPlacements>().0.remove(&Window.window_handle().window_id());
		Cx.observe_window_bounds(Window, |This: &mut Self, Window, Cx| {
			let s = Window.bounds().size;
			let Want = [f32::from(s.width).round() as u16, f32::from(s.height).round() as u16];
			let KeepPlace = Cx.global::<crate::settings::Settings>().dialog_placement == crate::settings::DialogPlacement::Last;
			let Place = if KeepPlace { MainPlacement::capture(Window, Cx).and_then(|p| p.display) } else { None };
			This.picker_size_gen += 1;
			let Generation = This.picker_size_gen;
			Cx.spawn(async move |This, Cx| {
				Cx.background_executor().timer(std::time::Duration::from_millis(600)).await;
				let _ = This.update(Cx, |This, Cx| {
					if This.picker_size_gen != Generation {
						return;
					}
					let Kept = Cx.global::<crate::settings::Settings>();
					let Moved = Place.is_some() && Kept.picker_place != Place;
					if Moved || Kept.picker_size != Some(Want) {
						crate::settings::update(Cx, |s| {
							s.picker_size = Some(Want);
							if Moved {
								s.picker_place = Place;
							}
						});
					}
				});
			})
			.detach();
		})
		.detach();
		self.preview_open = Cx.global::<crate::settings::Settings>().picker_preview_open;
		self.sidebar_rail = Cx.global::<crate::settings::Settings>().picker_sidebar_rail;
		let Ws = Cx.entity().downgrade();
		Window.on_window_should_close(Cx, move |Window, Cx| {
			note_close_asked();
			Self::hide_window(Window);
			if let Some(Ws) = Ws.upgrade() {
				Ws.update(Cx, |Ws, _| crate::picker::answer_cancel(Ws));
			}
			Self::release_preview_host(Window);
			true
		});
		Cx.notify();

	}

	pub(crate) fn is_picker(&self) -> bool {
		self.picker.is_some()
	}

	pub(crate) fn tab_panes(&self) -> Vec<(Entity<FolderView>, Option<Entity<FolderView>>)> {
		self.tabs
			.iter()
			.map(|t| {
				let Other = match (&t.right, t.right_active) {
					(Some(_), true) => Some(t.left.clone()),
					(Some(r), false) => Some(r.clone()),
					(None, _) => None,
				};
				(t.view().clone(), Other)
			})
			.collect()
	}

	pub(crate) fn active_tab_index(&self) -> usize {
		self.active
	}

	pub(crate) fn picker(&self) -> Option<std::rc::Rc<crate::picker::PickSession>> {
		self.picker.clone()
	}

	pub(crate) fn active_view(&self) -> Entity<FolderView> {
		self.active_tab().clone()
	}

	fn tab_hovered(&mut self, Key: u64, On: bool, Cx: &mut Context<Self>) {

		if On {
			self.tab_card_wait = Some(Key);
			if self.tab_pane_card.is_some() {
				self.show_pane_card(Key, Cx);
			} else {
				Cx.spawn(async move |This, Cx| {
					Cx.background_executor().timer(std::time::Duration::from_millis(250u64)).await;
					let _ = This.update(Cx, |This, Cx| {
						if This.tab_card_wait == Some(Key) {
							This.show_pane_card(Key, Cx);
						}
					});
				})
				.detach();
			}
			return;
		}
		if self.tab_card_wait == Some(Key) {
			self.tab_card_wait = None;
		}
		self.tab_card_serial += 1;
		let Next = pane_card_on_hover(self.tab_pane_card, Key, false, self.tab_card_serial);
		if Next == self.tab_pane_card {
			return;
		}
		self.tab_pane_card = Next;
		let Serial = self.tab_card_serial;
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(180u64 + 40)).await;
			let _ = This.update(Cx, |This, Cx| {
				if This.tab_pane_card.is_some_and(|c| !c.open && c.serial == Serial) {
					This.tab_pane_card = None;
					Cx.notify();
				}
			});
		})
		.detach();
		Cx.notify();

	}

	fn show_pane_card(&mut self, Key: u64, Cx: &mut Context<Self>) {

		self.tab_card_serial += 1;
		self.tab_pane_card = pane_card_on_hover(self.tab_pane_card, Key, true, self.tab_card_serial);
		Cx.notify();

	}

	#[cfg(windows)]
	pub(crate) fn set_pick_filter(&mut self, Ix: u32, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Pk) = self.picker.clone() else { return };
		let Before = Pk.patterns();
		Pk.filter_ix.set(Ix);
		let Patterns = Pk.patterns();
		if Pk.req.mode == foldwick_dialog::proto::Mode::Save {
			let Typed = Pk.name.read(Cx).value().to_string();
			if let Some(Name) = crate::picker::renamed_for_type(&Typed, &Before, &Patterns) {
				Pk.name.update(Cx, |St, Cx| St.set_value(Name, Window, Cx));
			}
		}
		for t in &self.tabs {
			for v in std::iter::once(&t.left).chain(t.right.as_ref()) {
				v.update(Cx, |v, Cx| v.set_picking(Patterns.clone(), Pk.folders_only(), Cx));
			}
		}
		Cx.notify();

	}

	fn save_session(&mut self, Window: &Window, Cx: &mut Context<Self>) {

		if self.picker.is_some() {
			return;
		}
		let Placement = MainPlacement::capture(Window, Cx);
		if let Some(Placement) = &Placement {
			Cx.default_global::<MainPlacements>().0.insert(Window.window_handle().window_id(), Placement.clone());
		}
		let (Tabs, Panes, Marks) = self.session_now(Cx);
		let Used = self.tabs_used(Cx);
		let Active = self.active;
		Cx.update_global::<crate::settings::Settings, _>(|s, _| {
			s.session_tabs = Tabs;
			s.session_panes = Panes;
			s.session_tab_marks = Marks;
			s.session_tab_used = Used;
			s.session_active = Active;
			if let Some(Placement) = Placement {
				Placement.apply(s);
			}
		});
		Cx.global::<crate::settings::Settings>().save();

	}

	fn session_now(&self, Cx: &App) -> (Vec<String>, Vec<crate::settings::SessionPane>, Vec<crate::settings::SessionTabMark>) {

		let Marks = tab_marks(&self.tabs.iter().map(|t| (t.pinned, t.name.clone())).collect::<Vec<_>>());
		let Tabs: Vec<(Location, Option<(Location, bool)>)> =
			self.tabs.iter().map(|t| (t.left.read(Cx).location().clone(), t.right.as_ref().map(|r| (r.read(Cx).location().clone(), t.right_active)))).collect();
		let (Left, Panes) = session_record(&Tabs);
		(Left, Panes, Marks)

	}

	fn tabs_used(&self, Cx: &App) -> Vec<u64> {

		if Cx.global::<crate::settings::Settings>().close_unused_tabs_hours == 0 {
			return Vec::new();
		}
		let Now = now_secs();
		self.tabs.iter().enumerate().map(|(I, t)| if I == self.active { Now } else { t.last_front }).collect()

	}

	fn append_session_tabs(
		&mut self,
		Tabs: &[String],
		Panes: &[crate::settings::SessionPane],
		Window: &mut Window,
		Cx: &mut Context<Self>,
	) {

		let Start = self.tabs.len();
		for Tab in Tabs {
			self.add_quiet_tab(session_place(Tab), Window, Cx);
		}
		for (Ix, Loc, Active) in panes_to_restore(Panes, self.tabs.len() - Start) {
			self.open_second_pane(Start + Ix, Loc, Active, Window, Cx);
		}

	}

	fn apply_marks(&mut self, From: usize, Marks: &[crate::settings::SessionTabMark]) {

		let n = self.tabs.len().saturating_sub(From);
		for (t, (pinned, Name)) in self.tabs.iter_mut().skip(From).zip(marks_to_restore(Marks, n)) {
			t.pinned = pinned;
			t.name = Name;
		}

	}

	fn open_second_pane(&mut self, Ix: usize, Loc: Location, Active: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.picker.is_some() || Ix >= self.tabs.len() || self.tabs[Ix].right.is_some() {
			return;
		}
		let View = self.new_view(Loc, Window, Cx);
		View.update(Cx, |v, _| v.dual = true);
		self.tabs[Ix].left.update(Cx, |v, _| v.dual = true);
		self.tabs[Ix].right = Some(View);
		self.tabs[Ix].right_active = Active;

	}

	fn active_tab(&self) -> &Entity<FolderView> {
		self.tabs[self.active].view()
	}

	fn pane_target(&self, Cx: &App) -> Option<(PathBuf, fw_core::Entry)> {

		#[cfg(windows)]
		if let Some(preview) = &self.cloud_preview { return preview.target(); }
		#[cfg(windows)]
		if let Some(preview) = &self.device_preview { return preview.target(); }
		self.active_tab().read(Cx).preview_target()

	}

	fn pane_content(&self, _p: &Palette, _cx: &Context<Self>) -> AnyElement {

		#[cfg(windows)]
		if let Some(Panel) = self.cloud_preview.as_ref().and_then(|Pv| Pv.placeholder(_p, _cx)) {
			return Panel;
		}
		#[cfg(windows)]
		if let Some(Panel) = self.device_preview.as_ref().and_then(|Pv| Pv.placeholder(_p)) {
			return Panel;
		}
		self.preview.clone().into_any_element()

	}

	pub(crate) fn preview_pair(&self, Cx: &App) -> Option<(PathBuf, PathBuf)> {

		let Here = self.active_tab().read(Cx);
		if Here.selected.len() != 1 {
			return two_selected_files(Here);
		}
		let Tab = &self.tabs[self.active];
		let (Left, Right) = (one_selected_file(Tab.left.read(Cx))?, one_selected_file(Tab.right.as_ref()?.read(Cx))?);
		look_pair(&[(Left, false), (Right, false)], |p| crate::archive_view::split_inside(p).is_some())

	}

	fn cycle_focus(&mut self, Forward: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.active_tab().read(Cx).renaming.is_some() {
			self.active_tab().update(Cx, |v, Cx| v.rename_step(Forward, Window, Cx));
			return;
		}
		if Cx.global::<crate::settings::Settings>().tab_focus_cycle && self.picker.is_none() {
			self.cycle_ring(Forward, Window, Cx);
			return;
		}
		let Tree = self.tree_focus(Cx);
		let Picker = self.picker();
		let InName = Picker.as_ref().is_some_and(|s| s.name.read(Cx).focus_handle(Cx).is_focused(Window));
		if Forward && InName && Picker.as_ref().is_some_and(|s| crate::picker::suggest_tab(s, Window, Cx)) {
			Cx.notify();
			return;
		}
		let Here = if self.editing_address {
			Pane::Address
		} else if InName {
			Pane::Name
		} else if Tree.as_ref().is_some_and(|F| F.is_focused(Window)) {
			Pane::Tree
		} else {
			Pane::List
		};
		match next_pane(Here, Forward, Tree.is_some(), Picker.is_some()) {
			Pane::Address => self.begin_address_edit(Window, Cx),
			Pane::Name => {
				if self.editing_address {
					self.finish_address_edit();
				}
				if let Some(s) = Picker {
					s.name.update(Cx, |St, Cx| St.focus(Window, Cx));
				}
				Cx.notify();
			}
			To => {
				if self.editing_address {
					self.finish_address_edit();
				}
				match (To, Tree) {
					(Pane::Tree, Some(F)) => {
						Window.focus(&F, Cx);
						self.tree_keyboard_entered(Cx);
					}
					_ => {
						self.focus_active(Window, Cx);
						self.active_tab().clone().update(Cx, |v, Cx| v.keyboard_entered(Cx));
					}
				}
				Cx.notify();
			}
		}

	}

	pub(crate) fn focus_active(&self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Fh = self.active_tab().read(Cx).focus.clone();
		Window.focus(&Fh, Cx);

	}

	fn cycle_ring(&mut self, Forward: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Tree = self.tree_focus(Cx);
		let Dual = self.tabs[self.active].right.is_some();
		let places = self.sidebar_open && Tree.is_none();
		let Here = if self.tabbar_focus.is_focused(Window) {
			Ring::Tabs
		} else if Tree.as_ref().is_some_and(|F| F.is_focused(Window)) {
			Ring::Tree
		} else if self.sidebar_focus.is_focused(Window) {
			Ring::Places
		} else if Dual && self.tabs[self.active].right_active {
			Ring::Right
		} else {
			Ring::Left
		};
		if self.editing_address {
			self.finish_address_edit();
		}
		match next_ring(Here, Forward, !self.tabs_vertical, Tree.is_some(), places, Dual) {
			Ring::Tabs => {
				self.tabbar_cursor = self.active;
				Window.focus(&self.tabbar_focus, Cx);
			}
			Ring::Places => {
				let Cur = self.active_tab().read(Cx).location().clone();
				self.sidebar_kb = self.sidebar_kb_rows.borrow().iter().position(|L| *L == Cur).unwrap_or(0);
				Window.focus(&self.sidebar_focus, Cx);
			}
			Ring::Tree => {
				if let Some(F) = Tree {
					Window.focus(&F, Cx);
					self.tree_keyboard_entered(Cx);
				}
			}
			To => {
				self.set_active_pane(To == Ring::Right, Cx);
				self.focus_active(Window, Cx);
				self.active_tab().clone().update(Cx, |v, Cx| v.keyboard_entered(Cx));
			}
		}
		Cx.notify();

	}

	fn tabbar_key(&mut self, Keystroke: &Keystroke, Window: &mut Window, Cx: &mut Context<Self>) {

		let M = &Keystroke.modifiers;
		if M.control || M.alt || M.platform || self.tabs.is_empty() {
			return;
		}
		let Key = Keystroke.key.as_str();
		match Key {
			"tab" => self.cycle_ring(!M.shift, Window, Cx),
			"enter" | "space" if !M.shift => {
				let Ix = self.tabbar_cursor.min(self.tabs.len() - 1);
				self.activate(Ix, Window, Cx);
				Window.focus(&self.tabbar_focus, Cx);
			}
			"escape" => {
				self.focus_active(Window, Cx);
				Cx.notify();
			}
			_ => match tabbar_step(self.tabbar_cursor, self.tabs.len(), Key).filter(|_| !M.shift) {
				Some(To) => {
					self.tabbar_cursor = To;
					Cx.notify();
				}
				None => return,
			},
		}
		Cx.stop_propagation();

	}

	fn sidebar_key(&mut self, Keystroke: &Keystroke, Window: &mut Window, Cx: &mut Context<Self>) {

		let M = &Keystroke.modifiers;
		if M.control || M.alt || M.platform {
			return;
		}
		let n = self.sidebar_kb_rows.borrow().len();
		match Keystroke.key.as_str() {
			"tab" => self.cycle_ring(!M.shift, Window, Cx),
			"escape" => {
				self.focus_active(Window, Cx);
				Cx.notify();
			}
			"enter" | "space" if !M.shift => {
				let Some(Target) = self.sidebar_kb_rows.borrow().get(self.sidebar_kb.min(n.saturating_sub(1))).cloned() else { return };
				self.navigate(Target, Window, Cx);
				Window.focus(&self.sidebar_focus, Cx);
				Cx.notify();
			}
			Key => match sidebar_step(self.sidebar_kb, n, Key).filter(|_| !M.shift) {
				Some(To) => {
					self.sidebar_kb = To;
					Cx.notify();
				}
				None => return,
			},
		}
		Cx.stop_propagation();

	}

	fn new_view(&mut self, Loc: Location, Window: &mut Window, Cx: &mut Context<Self>) -> Entity<FolderView> {

		let places = self.places.clone();
		let Images = self.images.clone();
		let Tab = Cx.new(|Cx| FolderView::new(Loc, places, Images, Cx));
		if let Some(Pk) = self.picker.clone() {
			Tab.update(Cx, |v, Cx| v.set_picking(Pk.patterns(), Pk.folders_only(), Cx));
		}
		let sub = Cx.subscribe_in(&Tab, Window, |This, Emitter, Ev: &FolderEvent, Window, Cx| match Ev {
			FolderEvent::Picked(Paths) => crate::picker::picked(This, Paths.clone(), Window, Cx),
			FolderEvent::PickerText(Text) => crate::picker::pasted_text(This, Text, Window, Cx),
			FolderEvent::SidebarMenu(path) => This.sidebar_menu(path.clone(), Window, Cx),
			FolderEvent::NetworkMenu => This.network_menu(Window, Cx),
			FolderEvent::ToOtherPane(Kind, Paths) => {
				if let Some(Other) = This.other_pane(Emitter) {
					let Dest = match Other.read(Cx).location() {
						Loc if Loc.cloud_address().is_some() => Loc.cloud_address().map(Path::to_path_buf),
						Location::Path(p) if !fw_core::hyperdrive::is_cloud(p) && !fw_win::ftp::is_remote(p) && fw_win::network::server_root(p).is_none() => Some(p.clone()),
						Loc @ Location::Shell { parsing: Parsing, .. } if is_device_folder(Loc) => Some(PathBuf::from(Parsing)),
						_ => None,
					};
					if let Some(Dest) = Dest {
						crate::status_center::transfer(Cx, *Kind, Paths.clone(), Dest);
					}
				}
			}
			FolderEvent::OpenInOtherPane(Loc) => {
				if let Some(Other) = This.other_pane(Emitter) {
					Other.update(Cx, |v, Cx| v.open_place(Loc.clone(), Cx));
				}
			}
			FolderEvent::OpenArchiveInOtherPane(Loc) => {
				let Ix = This.active;
				if This.tabs[Ix].right.is_none() {
					This.toggle_dual_pane(Window, Cx);
				}
				if let Some(Right) = This.tabs[Ix].right.clone() {
					This.tabs[Ix].right_active = true;
					Right.update(Cx, |v, Cx| v.open_place(Loc.clone(), Cx));
					This.focus_active(Window, Cx);
				}
				Cx.notify();
			}
			FolderEvent::OpenInNewTab(Loc) => {
				let Wanted = matches!(Loc, Location::DiskUsage(_));
				let Front = Wanted || Cx.global::<crate::settings::Settings>().focus_new_tab;
				This.open_tab_beside(Loc.clone(), None, Front, Window, Cx);
			}
			FolderEvent::OpenInNewTabSelecting(Loc, Name) => {
				let Front = Cx.global::<crate::settings::Settings>().focus_new_tab;
				This.open_tab_beside(Loc.clone(), Some(Name.clone()), Front, Window, Cx);
			}
			FolderEvent::OpenInBackgroundTab(Loc) => {
				This.open_tab_beside(Loc.clone(), None, false, Window, Cx);
			}
			FolderEvent::OpenInFrontTab(Loc) => This.open_tab_beside(Loc.clone(), None, true, Window, Cx),
			FolderEvent::OpenInNewWindow(Loc) => {
				let Loc = Loc.clone();
				let mut B = Window.bounds();
				B.origin.x += px(36.);
				B.origin.y += px(36.);
				Cx.defer(move |Cx| {
					crate::open_main_window_in_front_at(Some(Loc), Some(WindowBounds::Windowed(B)), Cx);
				});
			}
			FolderEvent::QuickLook => This.toggle_quick_look(Cx),
			#[cfg(windows)]
			FolderEvent::CloudDirectLook => {
				if Emitter.entity_id() == This.active_tab().entity_id() {
					This.request_cloud_preview(cloud_preview::Action::DirectLook, Cx);
				}
			}
			#[cfg(windows)]
			FolderEvent::CloudFollow => {
				if Emitter.entity_id() == This.active_tab().entity_id() {
					This.sync_cloud_preview(false, true, Cx);
					Cx.notify();
				}
			}
			FolderEvent::CloseDirectLook => This.close_direct_look(Cx),
			FolderEvent::Refreshed => {
				if Emitter.entity_id() == This.active_tab().entity_id() {
					This.preview.update(Cx, |Pv, _| Pv.listing_refreshed());
					Cx.notify();
				}
			}
			FolderEvent::Escape => {
				if This.picker.is_some() {
					crate::picker::cancel(This, Window);
				}
			}
			FolderEvent::ClearFilter => {
				Emitter.update(Cx, |v, Cx| v.set_query(String::new(), Cx));
				This.search.update(Cx, |s, Cx| s.set_value("", Window, Cx));
				if This.filter_bar {
					This.toggle_filter_bar(Window, Cx);
				}
				Cx.notify();
			}
			FolderEvent::StartFilter(Text) => {
				let Q = format!("{}{Text}", Emitter.read(Cx).filter.query);
				This.filter_bar = true;
				This.filter_arrow_used = false;
				This.filter_input.update(Cx, |s, Cx| {
					s.set_value(Q.clone(), Window, Cx);
					s.focus(Window, Cx);
				});
				Emitter.update(Cx, |v, Cx| v.set_filter_query(Q, Cx));
				Cx.notify();
			}
			FolderEvent::StartSearch(Text) => {
				let Q = if This.search_mode { format!("{}{Text}", This.search.read(Cx).value()) } else { Text.clone() };
				This.enter_search(Window, Cx);
				This.search.update(Cx, |s, Cx| {
					s.set_value(Q.clone(), Window, Cx);
					s.focus(Window, Cx);
				});
				Emitter.update(Cx, |v, Cx| v.set_query(Q, Cx));
				This.schedule_live_search(Cx);
				Cx.notify();
			}
			FolderEvent::NeedPassword(Archive, Wrong) => {
				let View = Emitter.downgrade();
				crate::archive_view::ask_password(Archive.clone(), *Wrong, Window, Cx, move |Cx| {
					let _ = View.update(Cx, |v, Cx| v.refresh(Cx));
				});
			}
			FolderEvent::SftpQuestion(Q) => crate::sftp_ask::ask(Q.clone(), Emitter.downgrade(), Window, Cx),
			FolderEvent::FtpQuestion(Q) => crate::ftp_ask::ask(Q.clone(), Emitter.downgrade(), Window, Cx),
			FolderEvent::BulkRename(Paths) => This.open_bulk_rename(Paths.clone(), Window, Cx),
			FolderEvent::AddToShelf(Paths) => {
				let Paths = Paths.clone();
				This.shelf.update(Cx, |s, Cx| {
					s.add(Paths, Cx);
				});
				This.shelf_open = true;
				Cx.notify();
			}
		});
		self._subs.push(sub);
		Cx.observe(&Tab, |_, _, Cx| Cx.notify()).detach();
		Tab

	}

	pub fn open_tab_selecting(&mut self, Loc: Location, Select: Option<String>, Window: &mut Window, Cx: &mut Context<Self>) {

		self.single_pane_once = Select.is_some() && Cx.global::<crate::settings::Settings>().reveal_single_pane;
		let Before = self.tabs.len();
		self.open_tab(Loc, Window, Cx);
		self.single_pane_once = false;
		if let Some(Name) = Select {
			if self.tabs.len() > Before {
				self.active_tab().update(Cx, |v, _| v.set_reselect(Name));
			} else {
				self.active_tab().update(Cx, |v, Cx| v.select_now(Name, Cx));
			}
		}

	}

	pub(crate) fn add_quiet_tab(&mut self, Loc: Location, Window: &mut Window, Cx: &mut Context<Self>) {

		let View = self.new_view(Loc, Window, Cx);
		self.tabs.push(Tab::new(View));

	}

	fn settings_tab_elsewhere(&self, Cx: &App) -> Option<usize> {
		self.tabs.iter().enumerate().find_map(|(I, t)| {
			let Shows = std::iter::once(&t.left).chain(t.right.as_ref()).any(|v| matches!(v.read(Cx).location(), Location::Settings));
			(I != self.active && Shows).then_some(I)
		})
	}

	fn tab_showing_place(&self, Loc: &Location, ThisPcOpensHome: bool, Cx: &App) -> Option<usize> {

		let Shows = |t: &Tab| std::iter::once(&t.left).chain(t.right.as_ref()).any(|v| same_place(v.read(Cx).location(), Loc, ThisPcOpensHome));
		if self.tabs.get(self.active).is_some_and(Shows) { Some(self.active) } else { self.tabs.iter().position(Shows) }

	}

	fn tab_showing(&self, Loc: &Location, Cx: &App) -> Option<usize> {

		let Shows = |t: &Tab| std::iter::once(&t.left).chain(t.right.as_ref()).any(|v| v.read(Cx).location() == Loc);
		if self.tabs.get(self.active).is_some_and(Shows) { Some(self.active) } else { self.tabs.iter().position(Shows) }

	}

	pub(crate) fn open_tab_as_set(&mut self, Loc: Location, Shift: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Front = Cx.global::<crate::settings::Settings>().focus_new_tab != Shift;
		self.open_tab_beside(Loc, None, Front, Window, Cx);

	}

	fn open_place_tab(&mut self, Loc: Location, Shift: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if matches!(Loc, Location::Home | Location::RecycleBin)
			&& let Some(Ix) = self.tab_showing(&Loc, Cx)
		{
			self.activate(Ix, Window, Cx);
			return;
		}
		self.open_tab_as_set(Loc, Shift, Window, Cx);

	}

	fn click_opens_tab(&self, On: bool, To: &Location, Cx: &App) -> bool {

		let ThisPcOpensHome = Cx.global::<crate::settings::Settings>().this_pc_opens_home;
		click_opens_tab(On, self.picker.is_some(), self.active_tab().read(Cx).location(), To, ThisPcOpensHome)

	}

	fn open_tab_beside(&mut self, Loc: Location, Select: Option<String>, Front: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		self.narrow_sidebar_open = false;
		let (From, Count) = (self.active, self.tabs.len());
		let Me = self.tabs.get(From).map(|t| t.left.entity_id());
		let Openers: Vec<Option<EntityId>> = self.tabs.iter().map(|t| t.opener).collect();
		self.open_tab_selecting(Loc, Select, Window, Cx);
		let Added = self.tabs.len() > Count;
		let Beside = Me.filter(|_| Added && Cx.global::<crate::settings::Settings>().new_tabs_beside);
		if let Some(Me) = Beside {
			self.move_tab(Count, beside_slot(&self.pinned_flags(), &Openers, From, &Me), Window, Cx);
		}
		let Opened = self.active;
		if Added && !Front {
			self.activate(From, Window, Cx);
			if let Some(t) = self.tabs.get_mut(Opened).filter(|_| Opened != From) {
				t.opener = Beside;
				t.used = TabUse::default();
			}
		}

	}

	fn duplicate_tab(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Tab) = self.tabs.get(Ix) else { return };
		let Left = Tab.left.read(Cx).location().clone();
		let Right = if self.picker.is_none() { Tab.right.as_ref().map(|r| (r.read(Cx).location().clone(), Tab.right_active)) } else { None };
		let Count = self.tabs.len();
		self.asked_new_tab = !one_tab_per_window(&Left);
		self.open_tab_beside(Left, None, true, Window, Cx);
		self.asked_new_tab = false;
		if self.tabs.len() <= Count {
			return;
		}
		let Some((Right, RightActive)) = Right else { return };
		let Ix = self.active;
		if self.tabs[Ix].right.is_some() {
			let View = self.new_view(Right, Window, Cx);
			View.update(Cx, |v, _| v.dual = true);
			self.tabs[Ix].right = Some(View);
			self.tabs[Ix].right_active = RightActive;
		} else {
			self.open_second_pane(Ix, Right, RightActive, Window, Cx);
		}
		self.focus_active(Window, Cx);
		Cx.notify();

	}

	pub fn open_tab(&mut self, Loc: Location, Window: &mut Window, Cx: &mut Context<Self>) {

		let Reuse = !std::mem::take(&mut self.asked_new_tab) && should_reuse_tab(&Loc, Cx.global::<crate::settings::Settings>().reuse_existing_tab);
		if Reuse
			&& let Some(Ix) = self.tab_showing(&Loc, Cx)
		{
			self.activate(Ix, Window, Cx);
			return;
		}
		let View = self.new_view(Loc, Window, Cx);
		self.tabs.push(Tab::new(View.clone()));
		let Ix = self.tabs.len() - 1;
		let Animate = crate::settings::animations();
		Cx.set_reduce_motion(!Animate);
		if Animate {
			self.tab_anim_serial += 1;
			let Serial = self.tab_anim_serial;
			self.tab_anim = Some((View, Serial));
			Cx.spawn(async move |This, Cx| {
				Cx.background_executor().timer(std::time::Duration::from_millis(200u64 + 160u64 + 100)).await;
				let _ = This.update(Cx, |Ws, Cx| {
					if Ws.tab_anim.as_ref().is_some_and(|(_, s)| *s == Serial) {
						Ws.tab_anim = None;
						Cx.notify();
					}
				});
			})
			.detach();
		}
		self.activate(Ix, Window, Cx);
		let DualKind = {
			let Loc = self.tabs[Ix].left.read(Cx).location();
			Loc.path().is_some() || matches!(Loc, Location::Home)
		};
		if self.picker.is_none() && Cx.global::<crate::settings::Settings>().dual_pane_new_tabs && DualKind && !self.single_pane_once {
			self.toggle_dual_pane(Window, Cx);
		}

	}

	fn drag_over_tab(&mut self, I: usize, Over: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Current = self.drag_hover_tab.map(|(t, _)| t);
		if !Over {
			if Current == Some(I) {
				self.drag_hover_tab = None;
			}
			return;
		}
		if I == self.active || Current == Some(I) {
			return;
		}
		self.tab_anim_serial += 1;
		let Serial = self.tab_anim_serial;
		self.drag_hover_tab = Some((I, Serial));
		Cx.spawn_in(Window, async move |This, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(500u64)).await;
			let _ = This.update_in(Cx, |Ws, Window, Cx| {
				if Ws.drag_hover_tab == Some((I, Serial)) && Cx.has_active_drag() && I < Ws.tabs.len() {
					Ws.drag_hover_tab = None;
					Ws.activate(I, Window, Cx);
				}
			});
		})
		.detach();

	}

	fn toggle_dual_pane(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Ix = self.active;
		if self.tabs[Ix].right.is_some() {
			let CloseLeft = match Cx.global::<crate::settings::Settings>().dual_pane_close {
				crate::settings::DualPaneClose::Right => false,
				crate::settings::DualPaneClose::Left => true,
				crate::settings::DualPaneClose::Inactive => self.tabs[Ix].right_active,
			};
			if CloseLeft && let Some(Right) = self.tabs[Ix].right.take() {
				self.tabs[Ix].left = Right;
			}
			self.tabs[Ix].right = None;
			self.tabs[Ix].right_active = false;
			self.tabs[Ix].left.update(Cx, |v, _| v.leave_split());
		} else {
			let Loc = self.tabs[Ix].left.read(Cx).location().clone();
			if !dual_pane_allowed(self.picker.is_some(), matches!(Loc, Location::Settings)) {
				return;
			}
			let View = self.new_view(Loc, Window, Cx);
			View.update(Cx, |v, _| v.dual = true);
			self.tabs[Ix].left.update(Cx, |v, _| v.dual = true);
			self.tabs[Ix].right = Some(View);
			self.tabs[Ix].right_active = true;
		}
		self.focus_active(Window, Cx);
		Cx.notify();

	}

	fn toggle_compare(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Ix = self.active;
		if self.tabs[Ix].right.is_none() {
			self.toggle_dual_pane(Window, Cx);
		}
		let Tab { left: Left, right: Right, .. } = self.tabs[Ix].clone();
		let Some(Right) = Right else { return };
		if Left.read(Cx).is_compared() {
			for v in [&Left, &Right] {
				v.update(Cx, |v, Cx| {
					v.compare = None;
					Cx.notify();
				});
			}
		} else {
			let (First, Second) = crate::folder_view::compare::CompareLink::pair(&Left, &Right);
			for (v, Link) in [(&Left, First), (&Right, Second)] {
				v.update(Cx, |v, Cx| {
					v.compare = Some(Link);
					Cx.notify();
				});
			}
		}
		Cx.notify();

	}

	fn select_compare_differences(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.tabs[self.active].left.read(Cx).is_compared() {
			self.toggle_compare(Window, Cx);
		}
		let pane = self.active_tab().clone();
		pane.update(Cx, |v, Cx| v.select_compare_differences(Cx));

	}

	fn compare_subfolders(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.tabs[self.active].left.read(Cx).is_compared() {
			self.toggle_compare(Window, Cx);
		}
		let Tab { left: Left, right: Right, .. } = self.tabs[self.active].clone();
		let Some(Right) = Right else { return };
		let On = !Left.read(Cx).compare_subfolders();
		Left.update(Cx, |v, Cx| {
			v.set_compare_subfolders(On);
			Cx.notify();
		});
		Right.update(Cx, |_, Cx| Cx.notify());

	}

	fn compare_contents(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.tabs[self.active].left.read(Cx).is_compared() {
			self.toggle_compare(Window, Cx);
		}
		let Tab { left: Left, right: Right, .. } = self.tabs[self.active].clone();
		if let Some(Right) = Right {
			crate::folder_view::compare::check_contents(&Left, &Right, Window, Cx);
		}

	}

	fn assign_settings_lens(&self, Owner: bool, Cx: &mut Context<Self>) {

		let Tab = &self.tabs[self.active];
		let Focused = Tab.view().clone();
		for v in std::iter::once(&Tab.left).chain(Tab.right.as_ref()) {
			let On = Owner && *v == Focused;
			if v.read(Cx).lens_owner != On {
				v.update(Cx, |v, _| v.lens_owner = On);
			}
		}

	}

	fn other_pane(&self, View: &Entity<FolderView>) -> Option<Entity<FolderView>> {
		self.tabs.iter().find_map(|t| match &t.right {
			Some(r) if r == View => Some(t.left.clone()),
			Some(r) if &t.left == View => Some(r.clone()),
			_ => None,
		})
	}

	fn set_active_pane(&mut self, Right: bool, Cx: &mut Context<Self>) {

		let t = &mut self.tabs[self.active];
		if t.right.is_some() && t.right_active != Right {
			t.right_active = Right;
			self.filter_arrow_used = false;
			Cx.notify();
		}

	}

	fn activate(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		use_tab(&mut self.tab_uses(), Ix);
		self.show_tab(Ix, Window, Cx);

	}

	fn step_recent_tab(&mut self, Forward: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::recent_tab_list::{Comes, RecentTabList, WAIT_MS, comes};
		let Active = self.active;
		let Held = Window.modifiers().modified();
		let Again = self.tabs.iter().any(|t| t.used.reached);
		let Ix = walk_tabs(&mut self.tab_uses(), Active, Forward, Held);
		self.show_tab(Ix, Window, Cx);
		let List = |Up, Wait| RecentTabList { up: Up, scroll: ScrollHandle::new(), scrolled_to: None, _wait: Wait };
		match comes(self.tabs.len(), Held, Again) {
			Comes::Never => self.recent_list = None,
			Comes::Now => self.recent_list.get_or_insert_with(|| List(true, None)).up = true,
			Comes::Soon => {
				let Wait = Cx.spawn(async move |This, Cx| {
					Cx.background_executor().timer(std::time::Duration::from_millis(WAIT_MS)).await;
					let _ = This.update(Cx, |This, Cx| {
						if let Some(L) = &mut This.recent_list {
							L.up = true;
							Cx.notify();
						}
					});
				});
				self.recent_list = Some(List(false, Some(Wait)));
			}
		}

	}

	fn recent_keys_let_go(&mut self, Cx: &mut Context<Self>) {

		end_tab_walk(&mut self.tab_uses());
		if self.recent_list.take().is_some() {
			Cx.notify();
		}

	}

	fn pick_recent_tab(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		self.recent_list = None;
		self.recent_picked = true;
		walk_to_tab(&mut self.tab_uses(), Ix);
		self.show_tab(Ix, Window, Cx);

	}

	fn render_recent_list(&mut self, p: &Palette, Window: &Window, Cx: &mut Context<Self>) -> Option<AnyElement> {

		use crate::recent_tab_list::{Row, panel, place_room, width};
		let Scroll = self.recent_list.as_ref().filter(|L| L.up)?.scroll.clone();
		if !Window.modifiers().modified() || !self.tabs.iter().any(|t| t.used.reached) {
			return None;
		}
		let Order = recent_order(&self.tab_uses());
		let Front = Order.iter().position(|I| *I == self.active)?;
		let s = Cx.global::<crate::settings::Settings>();
		let WindowsIcons = s.windows_file_explorer_theme || s.sidebar_windows_icons && !s.vertical_tabs;
		let DualTitles = s.dual_pane_tab_titles;
		let Style = Window.text_style();
		let Measure = |Text: &str, Rem: f32| f32::from(Window.text_system().layout_line(Text, rems(Rem).to_pixels(Window.rem_size()), &[Style.to_run(Text.len())], None).width);
		let PanelW = width(f32::from(Window.viewport_size().width));
		let mut Rows = Vec::with_capacity(Order.len());
		for I in Order {
			let Tab = &self.tabs[I];
			let View = Tab.view().read(Cx);
			let (location, icon) = (View.location().clone(), View.tab_icon());
			let BothPanes = Tab.right.as_ref().filter(|_| DualTitles && Tab.name.is_none());
			let Name = match (&Tab.name, BothPanes) {
				(Some(Own), _) => Own.clone(),
				(None, Some(Right)) => format!("{} | {}", Tab.left.read(Cx).title(Cx), Right.read(Cx).title(Cx)),
				(None, None) => View.title(Cx),
			};
			let Up = location.parent().filter(|_| BothPanes.is_none());
			let Place = Up.as_ref().and_then(Location::path).map(|D| {
				tab_path_shown(&D.display().to_string(), place_room(PanelW, Measure(&Name, 0.875)), &|Text: &str| Measure(Text, 0.75))
			});
			Rows.push(Row {
				icon,
				picture: self.tab_folder_icon(&location, WindowsIcons, Cx),
				windows_home: WindowsIcons && matches!(&location, Location::Home),
				name: crate::rtl::display_text(&Name).into(),
				place: crate::rtl::display_path(&Place.unwrap_or_default()).into(),
				pick: Box::new(Cx.listener(move |This, _: &MouseDownEvent, Window, Cx| This.pick_recent_tab(I, Window, Cx))),
			});
		}
		if let Some(L) = self.recent_list.as_mut().filter(|L| L.scrolled_to != Some(Front)) {
			L.scrolled_to = Some(Front);
			Scroll.scroll_to_item(Front);
		}
		Some(panel(Rows, Front, &Scroll, Window.viewport_size(), p))

	}

	fn tab_uses(&mut self) -> Vec<&mut TabUse> {
		self.tabs.iter_mut().map(|t| &mut t.used).collect()
	}

	fn show_tab(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		if Ix >= self.tabs.len() {
			return;
		}
		let Other = Ix != self.active;
		self.filter_arrow_used = false;
		self.active = Ix;
		self.tabs[Ix].opener = None;
		self.tabs[Ix].last_front = now_secs();
		if Other {
			self.active_tab().update(Cx, |v, Cx| v.reload_bin(Cx));
			if let Some(t) = self.tabs.get(Ix) {
				t.left.update(Cx, |v, Cx| v.play_tab_entrance(Cx));
				if let Some(r) = &t.right {
					r.update(Cx, |v, Cx| v.play_tab_entrance(Cx));
				}
			}
		}
		let (Q, ByFilter) = {
			let v = self.active_tab().read(Cx);
			(v.filter.query.clone(), v.query_by_filter)
		};
		if ByFilter && !Q.is_empty() {
			self.filter_bar = true;
			self.search.update(Cx, |s, Cx| s.set_value("", Window, Cx));
		} else {
			self.search.update(Cx, |s, Cx| s.set_value(Q, Window, Cx));
		}
		self.finish_address_edit();
		self.focus_active(Window, Cx);
		Cx.notify();

	}

	fn select_tab_number(&mut self, Num: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		let s = Cx.global::<crate::settings::Settings>();
		if !s.ctrl_number_tabs {
			Cx.propagate();
			return;
		}
		if let Some(Ix) = tab_index_for_number(Num, self.tabs.len(), s.ctrl_number_tabs, s.ctrl_9_last_tab) {
			self.activate(Ix, Window, Cx);
		}

	}

	fn close_tab(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		if Ix >= self.tabs.len() {
			return;
		}
		if self.tabs.get(Ix).is_some_and(|t| t.pinned) {
			return;
		}
		self.tab_scrolled_to = None;
		if let Some(Location::Path(Dir)) = self.tabs.get(Ix).map(|t| t.view().read(Cx).location().clone())
			&& !fw_core::hyperdrive::is_cloud(&Dir)
		{
			std::thread::spawn(move || fw_win::shell::note_recent(&Dir));
		}
		if self.tabs.len() <= 1 {
			if Cx.global::<crate::settings::Settings>().last_tab_close == crate::settings::LastTabClose::Home {
				if !matches!(self.active_tab().read(Cx).location(), Location::Home) {
					self.navigate(Location::Home, Window, Cx);
				}
				return;
			}
			Self::hide_window(Window);
			self.save_session(Window, Cx);
			Self::release_preview_host(Window);
			Window.remove_window();
			return;
		}
		let Tab = self.tabs.remove(Ix);
		self.closed.push(Tab.view().read(Cx).location().clone());
		let Back = Tab
			.back_to
			.filter(|_| Ix == self.active && matches!(Tab.left.read(Cx).location(), Location::Settings | Location::RecycleBin))
			.and_then(|Id| self.tabs.iter().position(|t| t.left.entity_id() == Id));
		self.activate(tab_after_close(self.active, Ix, self.tabs.len(), Back), Window, Cx);

	}

	fn tab_pressed(&mut self, Ix: usize, ClickCount: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		let Closes = ClickCount == 2 && Cx.global::<crate::settings::Settings>().double_click_closes_tab && self.tabs.get(Ix).is_some_and(|t| !t.pinned);
		if Closes {
			self.close_tab(Ix, Window, Cx);
		} else {
			self.activate(Ix, Window, Cx);
		}

	}

	fn remove_snapped_tab(&mut self, Ix: usize, RestoreActive: usize, Window: &mut Window, Cx: &mut Context<Self>) {
		if Ix < self.tabs.len() && self.tabs.len() > 1 {
			self.tabs.remove(Ix);
			self.tab_scrolled_to = None;
			self.activate(RestoreActive.min(self.tabs.len() - 1), Window, Cx);
		}
	}

	fn take_named_session(&mut self, Name: &str, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Named) = Cx.global::<crate::settings::Settings>().saved_sessions.iter().find(|s| s.name == Name).cloned() else { return };
		let Old = self.tabs.len();
		self.append_session_tabs(&Named.tabs, &Named.panes, Window, Cx);
		if self.tabs.len() == Old {
			return;
		}
		for I in (0..Old).rev() {
			let Tab = self.tabs.remove(I);
			self.closed.push(Tab.view().read(Cx).location().clone());
		}
		self.apply_marks(0, &Named.marks);
		self.tab_scrolled_to = None;
		self.session_name = Some(Named.name.clone());
		let A = Named.active.min(self.tabs.len() - 1);
		self.activate(A, Window, Cx);

	}

	fn close_other_tabs(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Keep = self.active;
		let KeepLeft = self.tabs[Keep].left.clone();
		for I in others_to_close(&self.pinned_flags(), Keep).into_iter().rev() {
			let Tab = self.tabs.remove(I);
			self.closed.push(Tab.view().read(Cx).location().clone());
		}
		self.tab_scrolled_to = None;
		let Ix = self.tabs.iter().position(|t| t.left == KeepLeft).unwrap_or(0);
		self.activate(Ix, Window, Cx);

	}

	fn close_unused_tabs(&mut self, Cx: &mut Context<Self>) {

		let Now = now_secs();
		if let Some(t) = self.tabs.get_mut(self.active) {
			t.last_front = Now;
		}
		if self.picker.is_some() || self.palette.is_some() || Cx.has_active_drag() || crate::fluent_menu::is_open(Cx) {
			return;
		}
		let Hours = Cx.global::<crate::settings::Settings>().close_unused_tabs_hours;
		let Ages: Vec<(bool, u64)> = self.tabs.iter().map(|t| (t.pinned, t.last_front)).collect();
		let Gone = unused_to_close(&Ages, self.active, Now, Hours);
		if Gone.is_empty() {
			return;
		}
		self.active -= Gone.iter().filter(|I| **I < self.active).count();
		for I in Gone.into_iter().rev() {
			let Tab = self.tabs.remove(I);
			self.closed.push(Tab.view().read(Cx).location().clone());
		}
		self.tab_scrolled_to = None;
		Cx.notify();

	}

	fn pinned_flags(&self) -> Vec<bool> {
		self.tabs.iter().map(|t| t.pinned).collect()
	}

	fn open_new_tab(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let s = Cx.global::<crate::settings::Settings>();
		let Current = s.new_tab_opens == crate::settings::NewTabOpens::Current;
		let Front = self.tabs.get(self.active).map(|t| t.view().read(Cx).location().clone());
		let Raw = (s.new_tab_opens == crate::settings::NewTabOpens::Folder && !s.new_tab_folder.is_empty()).then(|| s.new_tab_folder.clone());
		let Some(Raw) = Raw else {
			self.finish_open_new_tab(new_tab_start(Current, Front), Current, Window, Cx);
			return;
		};
		let Candidate = PathBuf::from(Raw);
		Cx.spawn_in(Window, async move |This, Cx| {
			let Probe = Candidate.clone();
			let Valid = Cx.background_spawn(async move { Probe.is_dir() }).await;
			let Start = if Valid { Location::Path(Candidate) } else { new_tab_start(false, Front) };
			let _ = This.update_in(Cx, |Ws, Window, Cx| {
				Ws.finish_open_new_tab(Start, false, Window, Cx);
			});
		})
		.detach();

	}

	fn finish_open_new_tab(&mut self, Start: Location, Current: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let There = {
			let s = Cx.global::<crate::settings::Settings>();
			(s.reuse_new_tab && !Current).then_some(s.this_pc_opens_home)
		}
		.and_then(|PcHome| {
			let Panes: Vec<Vec<Location>> =
				self.tabs.iter().map(|t| std::iter::once(&t.left).chain(t.right.as_ref()).map(|v| v.read(Cx).location().clone()).collect()).collect();
			untouched_new_tab(&Panes, self.active, &Start, PcHome)
		});
		if let Some(Ix) = There {
			self.activate(Ix, Window, Cx);
		} else {
			self.asked_new_tab = !one_tab_per_window(&Start);
			self.open_tab_beside(Start, None, true, Window, Cx);
			self.asked_new_tab = false;
		}
		if Cx.global::<crate::settings::Settings>().new_tab_address {
			Cx.on_next_frame(Window, |This, Window, Cx| This.begin_address_edit(Window, Cx));
		}

	}

	fn close_all_tabs(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Old = self.tabs.len();
		self.open_tab(Location::Home, Window, Cx);
		let Home = self.tabs.last().map(|t| t.left.clone());
		for I in (0..Old.min(self.tabs.len().saturating_sub(1))).rev() {
			if self.tabs[I].pinned {
				continue;
			}
			let Tab = self.tabs.remove(I);
			self.closed.push(Tab.view().read(Cx).location().clone());
		}
		self.tab_scrolled_to = None;
		let Ix = self.tabs.iter().position(|t| Some(&t.left) == Home.as_ref()).unwrap_or(0);
		self.activate(Ix, Window, Cx);

	}

	fn close_duplicate_tabs(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Gone = self.duplicates_to_close(Cx);
		if Gone.is_empty() {
			return;
		}
		let ActiveLeft = self.tabs[self.active].left.clone();
		for I in Gone.into_iter().rev() {
			let Tab = self.tabs.remove(I);
			self.closed.push(Tab.view().read(Cx).location().clone());
		}
		self.tab_scrolled_to = None;
		let Ix = self.tabs.iter().position(|t| t.left == ActiveLeft).unwrap_or(0);
		self.activate(Ix, Window, Cx);

	}

	fn duplicates_to_close(&self, Cx: &App) -> Vec<usize> {
		duplicate_tabs(&self.tab_keys(Cx), self.active).into_iter().filter(|I| !self.tabs[*I].pinned).collect()
	}

	fn tab_keys(&self, Cx: &App) -> Vec<(Location, Option<Location>)> {
		self.tabs.iter().map(|t| (t.left.read(Cx).location().clone(), t.right.as_ref().map(|r| r.read(Cx).location().clone()))).collect()
	}

	fn close_tabs_to_side(&mut self, Ix: usize, Right: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(KeepLeft) = self.tabs.get(Ix).map(|t| t.left.clone()) else { return };
		for I in side_to_close(&self.pinned_flags(), Ix, Right).into_iter().rev() {
			let Tab = self.tabs.remove(I);
			self.closed.push(Tab.view().read(Cx).location().clone());
		}
		self.tab_scrolled_to = None;
		let Ix = self.tabs.iter().position(|t| t.left == KeepLeft).unwrap_or(0);
		self.activate(Ix, Window, Cx);

	}

	fn move_tab(&mut self, From: usize, To: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		if From >= self.tabs.len() || To >= self.tabs.len() {
			return;
		}
		let To = drag_destination(&self.pinned_flags(), From, To);
		if From == To {
			return;
		}
		let ActiveLeft = self.tabs[self.active].left.clone();
		let t = self.tabs.remove(From);
		self.tabs.insert(To, t);
		self.active = self.tabs.iter().position(|t| t.left == ActiveLeft).unwrap_or(0);
		let _ = Window;
		Cx.notify();

	}

	fn set_tab_pinned(&mut self, Ix: usize, Pin: bool, Cx: &mut Context<Self>) {

		if Ix >= self.tabs.len() || self.tabs[Ix].pinned == Pin {
			return;
		}
		let To = pin_destination(&self.pinned_flags(), Ix);
		let ActiveLeft = self.tabs[self.active].left.clone();
		let mut Tab = self.tabs.remove(Ix);
		Tab.pinned = Pin;
		self.tabs.insert(To, Tab);
		self.active = self.tabs.iter().position(|t| t.left == ActiveLeft).unwrap_or(0);
		self.tab_scrolled_to = None;
		Cx.notify();

	}

	fn rename_tab(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Tab) = self.tabs.get(Ix) else { return };
		let folder = Tab.view().read(Cx).title(Cx);
		let Left = Tab.left.clone();
		let Current = Tab.name.clone().unwrap_or_default();
		let Me = Cx.entity().downgrade();
		crate::prompt::show(
			t!("Yeniden adlandır"),
			None,
			Some((Current, folder)),
			vec![
				crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |text, _, Cx| {
					let name = text.unwrap_or_default().trim().to_string();
					let _ = Me.update(Cx, |ws, Cx| {
						if let Some(t) = ws.tabs.iter_mut().find(|t| t.left == Left) {
							t.name = (!name.is_empty()).then_some(name);
						}
						Cx.notify();
					});
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	fn save_named_session(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let (Tabs, Panes, Marks) = self.session_now(Cx);
		let Active = self.active;
		let Taken: Vec<String> = Cx.global::<crate::settings::Settings>().saved_sessions.iter().map(|s| s.name.clone()).collect();
		let First = free_session_name(&Taken);
		let Asked = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
		let Me = Cx.entity().downgrade();
		crate::prompt::show(
			t!("Oturumu kaydet"),
			Some(t!("Bu penceredeki sekmeler bu adla kaydedilecek. Kaydedilen bir oturumu açmak için sekme menüsünden Oturum aç'ı seçin; yeni bir pencerede açılır.").to_string()),
			Some((First, String::new())),
			vec![
				crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |text, _, Cx| {
					let name = text.unwrap_or_default().trim().to_string();
					if name.is_empty() {
						return Err(t!("Bir ad yazın.").to_string());
					}
					if Taken.iter().any(|t| t.eq_ignore_ascii_case(&name)) && Asked.borrow().as_deref() != Some(name.as_str()) {
						*Asked.borrow_mut() = Some(name.clone());
						return Err(t!("Bu adla kaydedilmiş bir oturum var. Üzerine yazmak için yeniden Kaydet'e basın.").to_string());
					}
					let session = crate::settings::NamedSession { name: name.clone(), tabs: Tabs.clone(), panes: Panes.clone(), active: Active, marks: Marks.clone() };
					crate::settings::update(Cx, move |s| remember_named(&mut s.saved_sessions, session));
					let _ = Me.update(Cx, |ws, Cx| {
						ws.session_name = Some(name.clone());
						Cx.notify();
					});
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	fn tab_menu(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon};
		let Me = Cx.entity().downgrade();
		let Act = |F: fn(&mut Workspace, usize, &mut Window, &mut Context<Workspace>)| {
			let Me = Me.clone();
			move |w: &mut Window, Cx: &mut App| {
				let _ = Me.update(Cx, |Ws, Cx| F(Ws, Ix, w, Cx));
			}
		};
		let n = self.tabs.len();
		let Flags = self.pinned_flags();
		let IsPinned = Flags.get(Ix).copied().unwrap_or(false);
		let Items = vec![
			Item::action(t!("Yeni sekme"), MenuIcon::Lucide(L::Plus), Act(|Ws, _, w, Cx| Ws.open_new_tab(w, Cx))).hint("Ctrl+T"),
			Item::action(t!("Sekmeyi çoğalt"), MenuIcon::Lucide(L::Copy), Act(|Ws, Ix, w, Cx| Ws.duplicate_tab(Ix, w, Cx)))
			.hint("Ctrl+Shift+K"),
			Item::action(t!("Yeni pencereye taşı"), MenuIcon::Lucide(L::AppWindow), Act(|Ws, Ix, w, Cx| Ws.detach_tab(Ix, w, Cx))).enabled(n > 1),
			if IsPinned {
				Item::action(t!("Sabitlemeyi kaldır"), MenuIcon::Lucide(L::PinOff), Act(|Ws, Ix, _, Cx| Ws.set_tab_pinned(Ix, false, Cx)))
			} else {
				Item::action(t!("Sabitle"), MenuIcon::Lucide(L::Pin), Act(|Ws, Ix, _, Cx| Ws.set_tab_pinned(Ix, true, Cx)))
			},
			Item::action(t!("Yeniden adlandır"), MenuIcon::Lucide(L::Pencil), Act(|Ws, Ix, w, Cx| Ws.rename_tab(Ix, w, Cx))),
			Item::action(t!("Çift panel"), MenuIcon::Lucide(L::Columns2), Act(|Ws, Ix, w, Cx| {
				Ws.activate(Ix, w, Cx);
				Ws.toggle_dual_pane(w, Cx)
			}))
			.checked(self.tabs.get(Ix).is_some_and(|t| t.right.is_some()))
			.enabled(self.tabs.get(Ix).is_some_and(|t| {
				t.right.is_some() || dual_pane_allowed(self.picker.is_some(), matches!(t.left.read(Cx).location(), Location::Settings))
			}))
			.hint("Ctrl+Shift+D"),
			Item::Separator,
			Item::action(t!("Diğer sekmeleri kapat"), MenuIcon::None, Act(|Ws, Ix, w, Cx| {
				Ws.active = Ix;
				Ws.close_other_tabs(w, Cx)
			}))
			.enabled(!others_to_close(&Flags, Ix).is_empty()),
			Item::action(t!("Soldaki sekmeleri kapat"), MenuIcon::None, Act(|Ws, Ix, w, Cx| Ws.close_tabs_to_side(Ix, false, w, Cx)))
				.enabled(!side_to_close(&Flags, Ix, false).is_empty()),
			Item::action(t!("Sağdaki sekmeleri kapat"), MenuIcon::None, Act(|Ws, Ix, w, Cx| Ws.close_tabs_to_side(Ix, true, w, Cx)))
				.enabled(!side_to_close(&Flags, Ix, true).is_empty()),
			Item::action(t!("Yinelenen sekmeleri kapat"), MenuIcon::None, Act(|Ws, _, w, Cx| Ws.close_duplicate_tabs(w, Cx)))
				.enabled(!self.duplicates_to_close(Cx).is_empty()),
			Item::action(t!("Tüm sekmeleri kapat"), MenuIcon::None, Act(|Ws, _, w, Cx| Ws.close_all_tabs(w, Cx))),
			Item::action(t!("Sekmeyi kapat"), MenuIcon::Lucide(L::X), Act(|Ws, Ix, w, Cx| Ws.close_tab(Ix, w, Cx))).hint("Ctrl+W").enabled(!IsPinned),
			Item::Separator,
			Item::action(t!("Kapatılan sekmeyi yeniden aç"), MenuIcon::Lucide(L::RotateCcw), Act(|Ws, _, w, Cx| {
				if let Some(loc) = Ws.closed.pop() {
					Ws.open_tab(loc, w, Cx);
				}
			}))
			.hint("Ctrl+Shift+T")
			.enabled(!self.closed.is_empty()),
			Item::Separator,
			Item::action(t!("Oturumu kaydet…"), MenuIcon::Lucide(L::Save), Act(|Ws, _, w, Cx| Ws.save_named_session(w, Cx))),
		];
		let Saved: Vec<String> = Cx.global::<crate::settings::Settings>().saved_sessions.iter().map(|s| s.name.clone()).collect();
		let mut Items = Items;
		if let Some(Dir) = self.tabs.get(Ix).and_then(|t| tab_terminal_dir(t.view().read(Cx).location())) {
			#[cfg(windows)]
			let InExplorer = Dir.clone();
			let Open = move |_: &mut Window, _: &mut App| {
				let Dir = Dir.clone();
				crate::ctx_menu::open_terminal(Dir);
			};
			Items.insert(5, Item::action(t!("Terminalde aç"), MenuIcon::Lucide(L::SquareTerminal), Open));
			#[cfg(windows)]
			Items.insert(
				6,
				Item::action(t!("Dosya Gezgini'nde aç"), MenuIcon::Lucide(L::FolderOpen), move |_, Cx| {
					let Dir = InExplorer.clone();
					Cx.background_spawn(async move {
						fw_win::explorer_catch::quiet_for(std::time::Duration::from_secs(5));
						fw_win::default_fm::open_place_in_explorer(&Dir.to_string_lossy());
					})
					.detach();
				}),
			);
		}
		if !Saved.is_empty() {
			let Open: Vec<Item> = Saved
				.iter()
				.map(|n| {
					let n = n.clone();
					let Me = Me.clone();
					Item::action(n.clone(), MenuIcon::None, move |w, Cx| {
						if Cx.global::<crate::settings::Settings>().sessions_in_this_window
							&& let Some(Ws) = Me.upgrade()
						{
							Ws.update(Cx, |Ws, Cx| Ws.take_named_session(&n, w, Cx));
						} else {
							open_named_session(&n, Cx);
						}
					})
				})
				.collect();
			let Remove: Vec<Item> = Saved
				.iter()
				.map(|n| {
					let n = n.clone();
					Item::action(n.clone(), MenuIcon::None, move |_, Cx| {
						let n = n.clone();
						crate::settings::update(Cx, move |s| s.saved_sessions.retain(|X| X.name != n));
					})
				})
				.collect();
			Items.push(Item::sub(t!("Oturum aç"), MenuIcon::Lucide(L::FolderOpen), Open));
			Items.push(Item::sub(t!("Oturumu sil"), MenuIcon::Lucide(L::Trash), Remove));
		}
		crate::fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}

	fn crumb_picture(&self, Drive: Option<&Path>, Cx: &mut Context<Self>) -> Option<std::sync::Arc<gpui::RenderImage>> {
		self.images.update(Cx, |Images, Cx| match Drive {
			Some(Root) => Images.shell_icon_ui(&Root.to_string_lossy(), 16, Cx),
			None => {
				let folder = fw_core::Entry::new("folder", fw_core::EntryKind::Dir, 0, 0, 0, 0x10);
				Images.windows_icon(Path::new(""), &folder, crate::image_cache::row_icon_px(), Cx)
			}
		})
	}

	fn crumb_menu(&mut self, Dir: Option<PathBuf>, Window: &mut Window, Cx: &mut Context<Self>) {

		let IsDrives = Dir.is_none();
		let DirShown = Dir.clone();
		let WindowsIcons = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let Listing = Cx.background_spawn(async move {
			let mut Entries: Vec<(String, PathBuf)> = match &Dir {
				None => fw_win::drives::visible_drives().into_iter().map(|D| (crate::places::drive_name(&D), D.root)).collect(),
				Some(D) => {
					let mut v = Vec::new();
					let _ = fw_win::list_dir(D, 4096, &|| false, &mut |B| {
						for E in B {
							if E.is_dir() && !E.is_hidden() {
								v.push((E.name.to_string(), D.join(&*E.name)));
							}
						}
					});
					v.sort_by(|A, B| fw_core::sort::natural_cmp(&A.0, &B.0));
					v
				}
			};
			Entries.truncate(80);
			Entries
		});
		let Pos = Window.mouse_position() + point(px(-12.), px(14.));
		Cx.spawn_in(Window, async move |This, Cx| {
			use crate::fluent_menu::{Item, Menu, MenuIcon};
			let Entries = Listing.await;
			let _ = This.update_in(Cx, |This, Window, Cx| {
				let Me = Cx.entity().downgrade();
				let folder = MenuIcon::Tinted(L::Folder, crate::theme::kind_color(crate::icons::Category::Folder, true));
				let Items: Vec<Item> = if Entries.is_empty() {
					vec![Item::action(t!("(alt klasör yok)"), MenuIcon::None, |_, _| {}).enabled(false)]
				} else {
					Entries
						.into_iter()
						.map(|(n, path)| {
							let Me = Me.clone();
							let Picture = if WindowsIcons { This.crumb_picture(IsDrives.then_some(path.as_path()), Cx) } else { None };
							let icon = match Picture {
								Some(Im) => MenuIcon::Image(Im),
								None if IsDrives => MenuIcon::Lucide(L::HardDrive),
								None => folder.clone(),
							};
							Item::action(n, icon, move |w, Cx| {
								let p = path.clone();
								let _ = Me.update(Cx, |Ws, Cx| Ws.navigate(Location::Path(p), w, Cx));
							})
						})
						.collect()
				};
				let View = crate::fluent_menu::show_context_original_icons(Menu { quick: Vec::new(), items: Items }, Pos, Window, Cx);
				This.crumb_open = Some((DirShown, View));
			});
		})
		.detach();

	}

	fn crumb_hovered(&mut self, Dir: Option<PathBuf>, Window: &mut Window, Cx: &mut Context<Self>) {

		if Cx.global::<crate::settings::Settings>().windows_file_explorer_theme {
			let Drives: Vec<PathBuf> = if Dir.is_none() { self.places.read(Cx).drives.iter().map(|D| D.root.clone()).collect() } else { Vec::new() };
			for Root in &Drives {
				self.crumb_picture(Some(Root), Cx);
			}
			if Dir.is_some() {
				self.crumb_picture(None, Cx);
			}
		}
		let OtherOpen = self.crumb_open.as_ref().is_some_and(|(Shown, View)| *Shown != Dir && crate::fluent_menu::is_showing(View, Cx));
		if OtherOpen {
			self.crumb_menu(Dir, Window, Cx);
		}

	}

	fn close_direct_look(&mut self, Cx: &mut Context<Self>) {

		crate::look::ipc::send(crate::look::ipc::Msg::Close, false);
		crate::folder_view::QUICK_LOOK_OPEN.store(false, std::sync::atomic::Ordering::Relaxed);
		*LOOK_FOLLOWED.lock().unwrap() = None;
		Cx.notify();

	}

	pub(crate) fn preview_key(&mut self, Ev: &KeyDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		let K = &Ev.keystroke;
		if K.modifiers.modified() {
			return;
		}
		let Space = K.key == "space" && !K.modifiers.shift;
		let Moves = matches!(K.key.as_str(), "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown");
		if !(Space || Moves) || Window.context_stack().iter().any(|c| c.contains("Input")) {
			return;
		}
		Cx.stop_propagation();
		let List = self.active_tab().clone();
		Window.focus(&List.read(Cx).focus.clone(), Cx);
		if Moves {
			let Key = K.clone();
			Window.defer(Cx, move |Window, Cx| {
				Window.dispatch_keystroke(Key, Cx);
			});
			return;
		}
		if Ev.is_held {
			return;
		}
		if List.read(Cx).can_preview() || crate::folder_view::QUICK_LOOK_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
			self.toggle_quick_look(Cx);
		}

	}

	fn toggle_quick_look(&mut self, Cx: &mut Context<Self>) {

		use std::sync::atomic::Ordering;
		crate::sound_tiles::stop(Cx);
		#[cfg(windows)]
		if self.active_tab().read(Cx).cloud_file().is_some() {
			return self.request_cloud_preview(cloud_preview::Action::Space, Cx);
		}
		let settings = Cx.global::<crate::settings::Settings>();
		if settings.space_quicklook {
			match self.active_tab().read(Cx).preview_target() {
				Some((path, _)) => crate::quicklook::space(path, PathBuf::from(&settings.quicklook_path)),
				None => log::info!("quicklook: Space with nothing QuickLook can open"),
			}
			return;
		}
		if Cx.global::<crate::settings::Settings>().space_seer {
			match self.active_tab().read(Cx).preview_target() {
				Some((path, _)) if crate::archive_view::split_inside(&path).is_none() => crate::seer::space(path),
				Target => log::info!("seer: Space with nothing Seer can open ({:?})", Target.map(|(p, _)| p)),
			}
			return;
		}
		if !Cx.global::<crate::settings::Settings>().directlook_enabled {
			return;
		}
		let Open = crate::folder_view::QUICK_LOOK_OPEN.load(Ordering::Relaxed);
		if !Open {
			let Tab = self.active_tab().read(Cx);
			let Two = if Tab.selected.len() == 2 { Tab.selection_shown_with_kind() } else { Vec::new() };
			if let Some((Left, Right)) = look_pair(&Two, |p| crate::archive_view::split_inside(p).is_some()) {
				*LOOK_FOLLOWED.lock().unwrap() = Tab.preview_target().map(|(p, _)| p);
				crate::look::ipc::send(crate::look::ipc::Msg::Compare(Left, Right), true);
				crate::folder_view::QUICK_LOOK_OPEN.store(true, Ordering::Relaxed);
				Cx.notify();
				return;
			}
			let Alone = Tab.selected.len() <= 1 && Tab.selected.iter().all(|Ei| Tab.cursor_entry() == Some(*Ei));
			if let Some((Left, Right)) = Alone.then(|| Tab.compare_pair_at_cursor(Cx)).flatten() {
				*LOOK_FOLLOWED.lock().unwrap() = Tab.preview_target().map(|(p, _)| p);
				crate::look::ipc::send(crate::look::ipc::Msg::Compare(Left, Right), true);
				crate::folder_view::QUICK_LOOK_OPEN.store(true, Ordering::Relaxed);
				Cx.notify();
				return;
			}
		}
		let Target = self.active_tab().read(Cx).preview_target().map(|(p, E)| (p, E.size));
		match (Open, Target) {
			(true, None) => return self.close_direct_look(Cx),
			(false, Some((path, _))) if !crate::look::system::LookFilter::from_settings(crate::look::config::get(Cx)).allows(&path.to_string_lossy()) => return,
			(_, Some((path, Size))) => {
				*LOOK_FOLLOWED.lock().unwrap() = Some(path.clone());
				crate::archive_view::look_send(path, Size, false);
				if !Open {
					crate::folder_view::QUICK_LOOK_OPEN.store(true, Ordering::Relaxed);
				}
			}
			(false, None) => {}
		}
		Cx.notify();

	}

	fn release_paths(&mut self, Paths: &[PathBuf], Cx: &mut Context<Self>) {

		let Key = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").trim_end_matches('\\').to_lowercase();
		let Views: Vec<Entity<FolderView>> =
			self.tabs.iter().flat_map(|t| std::iter::once(t.left.clone()).chain(t.right.clone())).collect();
		for v in Views {
			let Some(Here) = v.read(Cx).location().path().map(Key) else { continue };
			let Gone = Paths.iter().find(|p| {
				let r = Key(p);
				!r.is_empty() && (Here == r || (Here.starts_with(&r) && Here.as_bytes().get(r.len()) == Some(&b'\\')))
			});
			if let Some(Parent) = Gone.and_then(|p| p.parent()).map(Path::to_path_buf) {
				v.update(Cx, |v, Cx| v.navigate(Location::Path(Parent), Cx));
			}
		}
		if let Some(Tree) = self.side_tree.view() {
			Tree.update(Cx, |t, Cx| t.release_paths(Paths, Cx));
		}

	}

	fn release_drive(&mut self, Letter: char, Cx: &mut Context<Self>) {

		let Views: Vec<Entity<FolderView>> =
			self.tabs.iter().flat_map(|t| std::iter::once(t.left.clone()).chain(t.right.clone())).collect();
		let Now = std::time::Instant::now();
		self.moved_off.retain_mut(|(L, Weak, _, At)| {
			if *L != Letter {
				return true;
			}
			let Some(v) = Weak.upgrade() else { return false };
			if *v.read(Cx).location() == Location::Home {
				*At = Now;
				true
			} else {
				false
			}
		});
		let mut Moved = false;
		for v in Views {
			let Here = v.read(Cx).location().path().is_some_and(|p| on_drive(p, Letter));
			if Here {
				self.moved_off.push((Letter, v.downgrade(), v.read(Cx).location().clone(), Now));
				v.update(Cx, |v, Cx| v.navigate(Location::Home, Cx));
				Moved = true;
			}
		}
		self.close_quick_look(Cx);
		if let Some(Tree) = self.side_tree.view() {
			Tree.update(Cx, |t, Cx| t.release_drive(Letter, Cx));
		}
		self.preview.update(Cx, |Pv, Cx| Pv.release_drive(Letter, Cx));
		self.images.update(Cx, |c, _| c.cancel_pending());
		if Moved {
			log::info!("{Letter}: is being removed; its panes went Home");
		}
		Cx.notify();

	}

	fn restore_drive(&mut self, Letter: char, Cx: &mut Context<Self>) {

		let (Mine, Rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.moved_off).into_iter().partition(|M| M.0 == Letter);
		self.moved_off = Rest;
		let Mine: Vec<_> = Mine.into_iter().filter(|M| M.3.elapsed() < std::time::Duration::from_secs(60)).collect();
		if Mine.is_empty() {
			return;
		}
		Cx.spawn(async move |_, Cx| {
			let There = Cx
				.background_executor()
				.spawn(async move { Mine.into_iter().filter(|M| M.2.path().is_some_and(Path::is_dir)).collect::<Vec<_>>() })
				.await;
			for (Letter, View, To, _) in There {
				let _ = View.update(Cx, |v, Cx| {
					if *v.location() == Location::Home {
						log::info!("{Letter}: stayed; a pane returns to it");
						v.replace_location(To, Cx);
					}
				});
			}
		})
		.detach();

	}

	fn close_quick_look(&mut self, Cx: &mut Context<Self>) {

		if let Some(Ql) = self.quick_look.take() {
			Ql.update(Cx, |Pv, _| Pv.set_occluded(true));
		}
		crate::folder_view::QUICK_LOOK_OPEN.store(false, std::sync::atomic::Ordering::Relaxed);
		Cx.notify();

	}

	fn open_bulk_rename(&mut self, Paths: Vec<PathBuf>, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::bulk_rename::{BulkRename, BulkRenameEvent, can_bulk_rename};
		if !can_bulk_rename(&Paths) {
			return;
		}
		let Br = Cx.new(|Cx| BulkRename::new(Paths, Window, Cx));
		self._bulk_sub = Some(Cx.subscribe_in(&Br, Window, |This, _, Ev: &BulkRenameEvent, Window, Cx| match Ev {
			BulkRenameEvent::Close => {
				This.bulk = None;
				This._bulk_sub = None;
				This.with_tab(Cx, |v, Cx| v.soft_reload(Cx));
				This.focus_active(Window, Cx);
				Cx.notify();
			}
		}));
		self.bulk = Some(Br);
		Cx.notify();

	}

	fn toggle_command_palette(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let WithFolders = Cx.global::<crate::settings::Settings>().palette_folder_history;
		self.toggle_palette(crate::command_palette::PaletteMode::Commands { with_folders: WithFolders }, Window, Cx)

	}

	fn toggle_palette(&mut self, Mode: crate::command_palette::PaletteMode, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::command_palette::{CommandPalette, PaletteEvent, PaletteMode};
		self.narrow_sidebar_open = false;
		self.quick_jump = None;
		self._quick_jump_sub = None;
		if self.palette.take().is_some() {
			self._palette_sub = None;
			self.focus_active(Window, Cx);
			Cx.notify();
			return;
		}
		if self.active_view().read(Cx).renaming.is_some() {
			self.active_view().update(Cx, |v, Cx| v.cancel_rename(Window, Cx));
		}
		let Folders = match Mode {
			PaletteMode::Commands { with_folders: false } => Vec::new(),
			_ => crate::folder_history::snapshot(),
		};
		let Tabs = if Mode == PaletteMode::Tabs {
			use crate::command_palette::TabEntry;
			let Open = self.tabs.iter().enumerate().map(|(I, t)| {
				let v = t.view().read(Cx);
				let Detail = v.location().path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
				TabEntry { label: v.title(Cx), detail: Detail, closed: false, id: I }
			});
			let Closed = self.closed.iter().enumerate().rev().take(30).map(|(I, Loc)| TabEntry {
				label: crate::i18n::td(&Loc.title()),
				detail: Loc.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
				closed: true,
				id: I,
			});
			Open.chain(Closed).collect()
		} else {
			Vec::new()
		};
		let Terminal = self.active_tab().read(Cx).location().path().is_some_and(crate::ctx_menu::can_open_terminal);
		let Pal = Cx.new(|Cx| CommandPalette::new(Mode, Folders, Tabs, Terminal, Window, Cx));
		self._palette_sub = Some(Cx.subscribe_in(&Pal, Window, |This, _, Ev: &PaletteEvent, Window, Cx| {
			This.palette = None;
			This._palette_sub = None;
			This.focus_active(Window, Cx);
			match Ev {
				PaletteEvent::Dismiss => {}
				PaletteEvent::Run(action) => Window.dispatch_action(action.boxed_clone(), Cx),
				PaletteEvent::Navigate(p) => {
					if let Some(Loc) = parse_location(&p.to_string_lossy()) {
						This.navigate(Loc, Window, Cx);
					}
				}
				PaletteEvent::Tab { closed: false, id: Id } => {
					if *Id < This.tabs.len() {
						This.activate(*Id, Window, Cx);
					}
				}
				PaletteEvent::Tab { closed: true, id: Id } => {
					if *Id < This.closed.len() {
						let Loc = This.closed.remove(*Id);
						This.open_tab(Loc, Window, Cx);
					}
				}
			}
			Cx.notify();
		}));
		self.palette = Some(Pal);
		Cx.notify();

	}

	fn handle_parent_backspace(&mut self, Key: &Keystroke, Window: &mut Window, Cx: &mut Context<Self>) {

		let Enabled = Cx.global::<crate::settings::Settings>().backspace_to_parent && !crate::actions::backspace_is_taken(Cx);
		let Recording = crate::keymap_editor::capturing(Cx).is_some();
		let FilterEmptyIfFocused = (self.filter_bar && self.filter_input.read(Cx).focus_handle(Cx).is_focused(Window))
			.then(|| self.filter_input.read(Cx).value().is_empty());
		let EmptyTarget = self.tabs.get(self.active).is_some_and(|Tab| {
			let View = Tab.view().read(Cx);
			parent_backspace_target(View.location(), Recording, FilterEmptyIfFocused,
				View.focus.is_focused(Window), View.renaming.is_some(), View.filter.query.is_empty())
		});
		match self.parent_backspace.press(Key, Enabled, EmptyTarget) {
			BackspaceDecision::Pass => {}
			BackspaceDecision::Consume => Cx.stop_propagation(),
			BackspaceDecision::Navigate => {
				Cx.stop_propagation();
				self.with_tab(Cx, |v, Cx| v.up(Cx));
			}
		}

	}

	fn handle_tc_key(&mut self, Key: &Keystroke, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(K) = tc_key(Key) else { return };
		if !Cx.global::<crate::settings::Settings>().tc_keys || self.picker.is_some() || crate::keymap_editor::capturing(Cx).is_some() {
			return;
		}
		let View = self.active_tab().clone();
		let (Focused, Renaming, Dual, folder) = {
			let v = View.read(Cx);
			let folder = matches!(v.location(), Location::Path(_) | Location::Search { .. })
				|| (is_device_folder(v.location()) && (v.dual || K == TcKey::Delete));
			(v.focus.is_focused(Window), v.renaming.is_some(), v.dual, folder)
		};
		if !Focused || Renaming || !folder {
			return;
		}
		Cx.stop_propagation();
		match K {
			TcKey::Copy | TcKey::Move if Dual && Cx.global::<crate::settings::Settings>().tc_confirm_ops => {
				let Kind = if K == TcKey::Copy { fw_win::fileops::Transfer::Copy } else { fw_win::fileops::Transfer::Move };
				let (Paths, Renaming) = View.update(Cx, |v, _| {
					let Paths = if v.location().cloud_address().is_some() { v.transfer_sources() } else { v.selection_paths() };
					(Paths, v.renaming.is_some())
				});
				let Target = self.other_pane(&View).and_then(|O| match O.read(Cx).location() {
					Loc if Loc.cloud_address().is_some() => Loc.cloud_address().map(|p| p.to_string_lossy().into_owned()),
					Location::Path(p) if !fw_core::hyperdrive::is_cloud(p) && !fw_win::ftp::is_remote(p) && fw_win::network::server_root(p).is_none() => Some(p.to_string_lossy().into_owned()),
					_ => None,
				});
				match Target {
					Some(Target) if !Paths.is_empty() && !Renaming => crate::tc_confirm::show_transfer(Kind, Paths, Target, Window, Cx),
					None if !Renaming => View.update(Cx, |v, Cx| v.to_other_pane(Kind, Cx)),
					_ => {}
				}
			}
			TcKey::Copy if Dual => View.update(Cx, |v, Cx| v.to_other_pane(fw_win::fileops::Transfer::Copy, Cx)),
			TcKey::Move if Dual => View.update(Cx, |v, Cx| v.to_other_pane(fw_win::fileops::Transfer::Move, Cx)),
			TcKey::Copy | TcKey::Move => {
				let (Paths, Dir) = {
					let v = View.read(Cx);
					(v.selection_paths(), v.location().path().map(|p| p.to_path_buf()).filter(|_| matches!(v.location(), Location::Path(_))))
				};
				let Some(Dir) = Dir else { return };
				if Paths.is_empty() || fw_win::ftp::is_ftp(&Dir) || crate::archive_view::is_browsable_path_by_name(&Dir) {
					return;
				}
				if K == TcKey::Copy {
					crate::status_center::copy_pick(Cx, Paths);
				} else {
					crate::status_center::move_pick(Cx, Paths);
				}
			}
			TcKey::NewFolder => View.update(Cx, |v, Cx| v.create_new(true, Window, Cx)),
			TcKey::Delete => View.update(Cx, |v, Cx| v.delete_selected(false, Window, Cx)),
			TcKey::Mark => View.update(Cx, |v, Cx| v.mark_and_step(Cx)),
		}

	}

	pub(crate) fn toggle_quick_jump(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::quick_jump::{JumpMode, QuickJump, QuickJumpEvent};
		self.palette = None;
		self._palette_sub = None;
		if self.quick_jump.take().is_some() {
			self._quick_jump_sub = None;
			let ToName = std::mem::take(&mut self.quick_jump_return_to_name);
			if ToName && let Some(s) = self.picker() {
				s.name.update(Cx, |St, Cx| St.focus(Window, Cx));
			} else {
				self.focus_active(Window, Cx);
			}
			Cx.notify();
			return;
		}
		if self.active_view().read(Cx).renaming.is_some() {
			self.active_view().update(Cx, |v, Cx| v.cancel_rename(Window, Cx));
		}
		let (Mode, ReturnToName) = match self.picker() {
			Some(s) => {
				use foldwick_dialog::proto::Mode;
				let M = match s.req.mode {
					Mode::Open => JumpMode::PickerOpen,
					Mode::Save => JumpMode::PickerSave,
					Mode::Folder => JumpMode::PickerFolder,
				};
				let Focused = s.name.read(Cx).focus_handle(Cx).is_focused(Window);
				(M, Focused)
			}
			None => (JumpMode::Workspace, false),
		};
		self.quick_jump_return_to_name = ReturnToName;
		let CurrentDir = self.active_tab().read(Cx).current_dir();
		let mut OpenOwn = open_folders_active_first(Some(Cx.entity_id()), Cx);
		if self.picker.is_none() {
			for t in &self.tabs {
				for v in std::iter::once(&t.left).chain(t.right.as_ref()) {
					if let Some(p) = v.read(Cx).location().path() {
						if !OpenOwn.iter().any(|O| O.as_os_str().eq_ignore_ascii_case(p.as_os_str())) {
							OpenOwn.push(p.to_path_buf());
						}
					}
				}
			}
		}
		let Bookmarks = crate::bookmarks::items(Cx);
		let Recent = crate::folder_history::snapshot();
		let (IndexOn, IncludeHidden) = {
			let St = Cx.global::<crate::settings::Settings>();
			(St.name_index, St.show_hidden)
		};
		let Qj = Cx.new(|Cx| QuickJump::new(Mode, CurrentDir, OpenOwn, Bookmarks, Recent, IndexOn, IncludeHidden, Window, Cx));
		self._quick_jump_sub = Some(Cx.subscribe_in(&Qj, Window, |This, _, Ev: &QuickJumpEvent, Window, Cx| {
			This.quick_jump = None;
			This._quick_jump_sub = None;
			let ToName = std::mem::take(&mut This.quick_jump_return_to_name);
			let IsSavePicker = This.picker().is_some_and(|s| s.req.mode == foldwick_dialog::proto::Mode::Save);
			let RestoreFocus = |This: &mut Self, Window: &mut Window, Cx: &mut Context<Self>, PreferName: bool| {
				if PreferName && let Some(s) = This.picker() {
					s.name.update(Cx, |St, Cx| St.focus(Window, Cx));
				} else {
					This.focus_active(Window, Cx);
				}
			};
			match Ev {
				QuickJumpEvent::Dismiss => RestoreFocus(This, Window, Cx, ToName),
				QuickJumpEvent::NavigateFolder(Dir) => {
					This.navigate(Location::Path(Dir.clone()), Window, Cx);
					RestoreFocus(This, Window, Cx, IsSavePicker || ToName);
				}
				QuickJumpEvent::PickFile { path, reveal_only: RevealOnly } => {
					let Tab = This.active_tab().clone();
					if This.picker.is_some() && !*RevealOnly {
						crate::picker::pick_address_file(This, Tab, path.clone(), Window, Cx);
					} else if let Some(Parent) = path.parent().map(Path::to_path_buf) {
						let Name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
						let SameDir = Tab.read(Cx).current_dir().is_some_and(|D| D.as_os_str().eq_ignore_ascii_case(Parent.as_os_str()));
						if SameDir {
							if !Name.is_empty() {
								Tab.update(Cx, |v, Cx| v.select_now(Name, Cx));
							}
						} else {
							if !Name.is_empty() {
								Tab.update(Cx, |v, _| v.set_reselect(Name));
							}
							This.navigate(Location::Path(Parent), Window, Cx);
						}
						RestoreFocus(This, Window, Cx, false);
					}
				}
				QuickJumpEvent::TypedPath(Raw) => {
					if let Some(Loc) = parse_location(Raw) {
						match Loc {
							#[cfg(windows)]
							Loc if Loc.cloud_address().is_some() => {
								if This.picker.is_none() && crate::hyperdrive::enabled() {
									This.navigate(Loc, Window, Cx);
								}
								This.focus_active(Window, Cx);
							}
							Location::Path(p) => {
								let Tab = This.active_tab().clone();
								let Probe = p.clone();
								let Work = Cx.background_spawn(async move { Probe.is_file() });
								Cx.spawn_in(Window, async move |This, Cx| {
									let IsFile = Work.await;
									let _ = This.update_in(Cx, |Ws, Window, Cx| {
										if IsFile && Ws.picker.is_some() {
											crate::picker::pick_address_file(Ws, Tab, p, Window, Cx);
										} else if IsFile && let Some(Parent) = p.parent().map(Path::to_path_buf) {
											let Name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
											if !Name.is_empty() {
												Tab.update(Cx, |v, _| v.set_reselect(Name));
											}
											Ws.navigate(Location::Path(Parent), Window, Cx);
											Ws.focus_active(Window, Cx);
										} else {
											Ws.navigate(Location::Path(p), Window, Cx);
											if IsSavePicker {
												if let Some(s) = Ws.picker() {
													s.name.update(Cx, |St, Cx| St.focus(Window, Cx));
												}
											} else {
												Ws.focus_active(Window, Cx);
											}
										}
										Cx.notify();
									});
								})
								.detach();
							}
							Other => {
								This.navigate(Other, Window, Cx);
								RestoreFocus(This, Window, Cx, IsSavePicker || ToName);
							}
						}
					} else {
						RestoreFocus(This, Window, Cx, ToName);
					}
				}
			}
			Cx.notify();
		}));
		self.quick_jump = Some(Qj);
		Cx.notify();

	}

	fn toggle_filter_bar(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.filter_bar = !self.filter_bar;
		self.filter_arrow_used = false;
		if self.filter_bar {
			self.filter_input.update(Cx, |s, Cx| s.focus(Window, Cx));
		} else {
			self.filter_input.update(Cx, |s, Cx| s.set_value("", Window, Cx));
			self.with_tab(Cx, |v, Cx| {
				if v.query_by_filter {
					v.set_query(String::new(), Cx)
				}
			});
			self.clear_choices(Cx);
			self.focus_active(Window, Cx);
		}
		Cx.notify();

	}

	fn render_filter_bar(&mut self, p: &Palette, Window: &mut Window, Cx: &mut Context<Self>) -> Option<AnyElement> {

		if !self.filter_bar {
			return None;
		}
		self.apply_choices(Cx);
		let Choices = self.render_choices(p, Cx);
		let Q = {
			let v = self.active_tab().read(Cx);
			if v.query_by_filter { v.filter.query.clone() } else { String::new() }
		};
		if self.filter_input.read(Cx).value().as_ref() != Q.as_str() {
			self.filter_arrow_used = false;
			self.filter_input.update(Cx, |s, Cx| s.set_value(Q, Window, Cx));
		}
		Some(
			h_flex()
				.px_4()
				.py_2()
				.gap_3()
				.items_center()
				.border_b_1()
				.border_color(p.divider)
				.child(Icon::new(L::Folder).size(icon::MD).text_color(crate::theme::kind_color(crate::icons::Category::Folder, true)))
				.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t!("Şunlara göre filtrele")))
				.child(
					div()
						.w(px(200.))
						.capture_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
							let K = &Ev.keystroke;
							if Cx.global::<crate::settings::Settings>().filter_arrow_navigation
								&& !K.modifiers.modified() && !K.modifiers.shift && matches!(K.key.as_str(), "up" | "down") {
								Cx.stop_propagation();
								This.filter_arrow_used = This.active_tab().clone().update(Cx, |v, Cx| v.step_filter_selection(K.key == "down", Cx));
							}
						}))
						.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
							if Ev.keystroke.key == "escape" {
								This.toggle_filter_bar(Window, Cx);
								Cx.stop_propagation();
							}
						}))
						.child(crate::text_menu::input(&self.filter_input).form(p.hover)
							.h(fw_ui::tokens::input::TOOLBAR_HEIGHT).clear_button(t!("Temizle"))),
				)
				.child(Choices)
				.into_any_element(),
		)

	}

	fn navigate(&mut self, Loc: Location, Window: &mut Window, Cx: &mut Context<Self>) {

		self.narrow_sidebar_open = false;
		if matches!(Loc, Location::Settings) && let Some(Ix) = self.settings_tab_elsewhere(Cx) {
			self.activate(Ix, Window, Cx);
			return;
		}
		if matches!(Loc, Location::Downloads)
			&& !Cx.global::<crate::settings::Settings>().hd_downloads_in_tab
			&& crate::hyperdownload::open_window(Vec::new(), Cx)
		{
			return;
		}
		if matches!(Loc, Location::Downloads) && Cx.global::<crate::settings::Settings>().hd_own_window {
			crate::downloads_view::open_window(Cx);
			return;
		}
		if matches!(Loc, Location::Downloads)
			&& let Some(Ix) = self.tab_showing(&Loc, Cx)
			&& Ix != self.active
		{
			self.activate(Ix, Window, Cx);
			return;
		}
		if matches!(Loc, Location::Settings | Location::RecycleBin)
			&& Cx.global::<crate::settings::Settings>().pages_in_new_tab
			&& !matches!(self.active_tab().read(Cx).location(), Location::Home | Location::Settings | Location::RecycleBin)
		{
			let (From, Count) = (self.tabs[self.active].left.entity_id(), self.tabs.len());
			self.open_tab_beside(Loc, None, true, Window, Cx);
			if self.tabs.len() > Count {
				self.tabs[self.active].back_to = Some(From);
			}
			return;
		}
		if matches!(Loc, Location::Settings) && self.tabs[self.active].right.is_some() {
			self.open_tab_beside(Loc, None, true, Window, Cx);
			return;
		}
		self.active_tab().clone().update(Cx, |v, Cx| v.open_place(Loc, Cx));
		self.search.update(Cx, |s, Cx| s.set_value("", Window, Cx));
		self.focus_active(Window, Cx);

	}

	fn go_by_crumb(&mut self, Loc: Location, Window: &mut Window, Cx: &mut Context<Self>) {

		if fw_core::history::child_toward(self.active_tab().read(Cx).location(), &Loc).is_none() {
			self.navigate(Loc, Window, Cx);
			return;
		}
		self.active_tab().clone().update(Cx, |v, Cx| v.go_up_to(Loc, Cx));
		self.search.update(Cx, |s, Cx| s.set_value("", Window, Cx));
		self.focus_active(Window, Cx);

	}

	fn toggle_shelf(&mut self, Cx: &mut Context<Self>) {

		self.shelf_open = !self.shelf_open;
		if self.shelf_open {
			self.shelf.update(Cx, |s, Cx| s.prune(Cx));
		}
		Cx.notify();

	}

	fn on_shelf_event(&mut self, Ev: &crate::shelf_view::ShelfEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::shelf_view::ShelfEvent;
		match Ev {
			ShelfEvent::Transfer(Kind, Items) => {
				let Dest = match self.active_tab().read(Cx).location() {
					Location::Path(p)
						if !fw_core::hyperdrive::is_cloud(p) && !fw_win::ftp::is_remote(p) && fw_win::network::server_root(p).is_none() =>
					{
						Some(p.clone())
					}
					_ => None,
				};
				if let Some(Dest) = Dest {
					crate::status_center::transfer(Cx, *Kind, Items.clone(), Dest);
					if *Kind == fw_win::fileops::Transfer::Move {
						self.shelf.update(Cx, |s, Cx| s.clear(Cx));
					}
				}
			}
			ShelfEvent::Reveal(p) => {
				if let Some(Parent) = p.parent() {
					self.navigate(Location::Path(Parent.to_path_buf()), Window, Cx);
				}
			}
			ShelfEvent::Close => {
				self.shelf_open = false;
				Cx.notify();
			}
		}

	}

	fn tab_actions_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon};
		self.narrow_sidebar_open = false;
		let Me = Cx.entity().downgrade();
		let With = |F: fn(&mut Workspace, &mut Window, &mut Context<Workspace>)| {
			let Me = Me.clone();
			move |w: &mut Window, Cx: &mut App| {
				let _ = Me.update(Cx, |Ws, Cx| F(Ws, w, Cx));
			}
		};
		let Split = self.tabs[self.active].right.is_some();
		let Vertical = Cx.global::<crate::settings::Settings>().dual_pane_vertical;
		let mut Items = vec![
			Item::action(t!("Yeni pencere"), MenuIcon::Lucide(L::AppWindow), |w, Cx| w.dispatch_action(Box::new(NewWindow), Cx)).hint("Ctrl+N"),
			if self.compact.is_some() {
				Item::action(t!("Kompakt görünümden çık"), MenuIcon::Lucide(L::Maximize2), With(|Ws, w, Cx| Ws.toggle_compact(w, Cx)))
			} else {
				Item::action(t!("Kompakt görünüme geç"), MenuIcon::Lucide(L::PictureInPicture2), With(|Ws, w, Cx| Ws.toggle_compact(w, Cx)))
			},
		];
		if self.picker.is_none() {
			if Split {
				Items.push(Item::sub(
					t!("Bölmeleri düzenle"),
					MenuIcon::Lucide(L::LayoutPanelLeft),
					vec![
						Item::action(t!("Yan yana"), MenuIcon::Lucide(L::Columns2), With(|Ws, w, Cx| Ws.arrange_panes(true, w, Cx))).checked(Vertical),
						Item::action(t!("Üst üste"), MenuIcon::Lucide(L::Rows2), With(|Ws, w, Cx| Ws.arrange_panes(false, w, Cx))).checked(!Vertical),
					],
				));
				Items.push(Item::action(t!("Etkin bölmeyi kapat"), MenuIcon::Lucide(L::X), With(|Ws, w, Cx| Ws.close_active_pane(w, Cx))));
			} else {
				Items.push(Item::sub(
					t!("Bölmeyi ayır"),
					MenuIcon::Lucide(L::LayoutPanelLeft),
					vec![
						Item::action(t!("Yan yana"), MenuIcon::Lucide(L::Columns2), With(|Ws, w, Cx| Ws.split_pane(true, w, Cx))).hint("Ctrl+Shift+D"),
						Item::action(t!("Üst üste"), MenuIcon::Lucide(L::Rows2), With(|Ws, w, Cx| Ws.split_pane(false, w, Cx))),
					],
				));
			}
		}
		Items.push(Item::Separator);
		Items.push(
			Item::action(t!("Kenar çubuğu"), MenuIcon::Lucide(L::PanelLeft), |w, Cx| w.dispatch_action(Box::new(ToggleSidebar), Cx))
				.checked(self.sidebar_open)
				.hint("Ctrl+B"),
		);
		let TreeOn = Cx.global::<crate::settings::Settings>().sidebar_tree;
		Items.push(Item::action(t!("Klasör ağacı"), MenuIcon::Lucide(L::FolderTree), |_, Cx| crate::settings::update(Cx, |s| s.sidebar_tree = !s.sidebar_tree)).checked(TreeOn));
		if self.picker.is_none() {
			let PreviewPos = Cx.global::<crate::settings::Settings>().preview_position;
			for (Pos, Label, icon) in [(fw_core::previewpane::PreviewPos::Right, t!("Önizleme sağda"), L::PanelRight), (fw_core::previewpane::PreviewPos::Bottom, t!("Önizleme altta"), L::PanelBottom)] {
				Items.push(Item::action(Label, MenuIcon::Lucide(icon), move |_, Cx| preview_dock::set_preview_position(Cx, Pos)).checked(PreviewPos == Pos));
			}
		}
		let Pos = point(px(6.), theme::titlebar_h());
		crate::fluent_menu::show_context(
			Menu {
				quick: Vec::new(),
				items: Items,
			},
			Pos,
			Window,
			Cx,
		);

	}

	fn render_tab_dropdown(&self, p: &Palette, Cx: &mut Context<Self>) -> Option<AnyElement> {

		if !self.tab_dropdown_open || self.tabs.len() <= 1 {
			return None;
		}
		let Hints = tab_hints(&self.tabs.iter().map(|t| t.view().read(Cx).location().path().map(Path::to_path_buf)).collect::<Vec<_>>());
		let mut List = v_flex().id("tab-dropdown-list").w_full().max_h(px(310.)).overflow_y_scroll().gap_0p5();
		for (I, Tab) in self.tabs.iter().enumerate() {
			let (Title, icon) = {
				let View = Tab.view().read(Cx);
				(Tab.name.clone().unwrap_or_else(|| View.title(Cx)), View.tab_icon())
			};
			let Label = match Hints.get(I).and_then(|h| h.as_deref()).filter(|_| Tab.name.is_none()) {
				Some(h) => format!("{Title}  @{h}"),
				None => Title,
			};
			let Active = I == self.active;
			let pinned = Tab.pinned;
			let row = h_flex()
				.id(("tab-dd-row", I))
				.w_full()
				.h(px(30.))
				.px_2()
				.gap_2()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.cursor_pointer()
				.when(Active, |D| D.bg(p.hover))
				.when(!Active, |D| D.hover(|s| s.bg(p.hover)))
				.child(Icon::new(icon).size(icon::SM).text_color(if Active { p.text } else { p.text_secondary }))
				.child(
					div()
						.flex_1()
						.min_w_0()
						.truncate()
						.text_sm()
						.when(Active, |D| D.font_weight(FontWeight::MEDIUM))
						.text_color(p.text)
						.child(Label),
				)
				.when(Active, |D| D.child(Icon::new(L::Check).size(icon::XS).text_color(p.text_secondary)))
				.when(!pinned, |D| {
					D.child(
						div()
							.id(("tab-dd-close", I))
							.size(px(22.))
							.flex_shrink_0()
							.flex()
							.items_center()
							.justify_center()
							.rounded(theme::RADIUS_SM)
							.text_color(p.text_secondary)
							.hover(|s| s.bg(p.pressed).text_color(p.text))
							.child(Icon::new(L::X).size(icon::XS))
							.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
							.on_click(Cx.listener(move |This, _, Window, Cx| {
								Cx.stop_propagation();
								This.close_tab(I, Window, Cx);
								if This.tabs.len() <= 1 {
									This.tab_dropdown_open = false;
								}
							})),
					)
				})
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_click(Cx.listener(move |This, _, Window, Cx| {
					Cx.stop_propagation();
					This.tab_dropdown_open = false;
					This.activate(I, Window, Cx);
				}))
				.when(!pinned, |D| {
					D.on_mouse_down(
						MouseButton::Middle,
						Cx.listener(move |This, _, Window, Cx| {
							Cx.stop_propagation();
							This.close_tab(I, Window, Cx);
							if This.tabs.len() <= 1 {
								This.tab_dropdown_open = false;
							}
						}),
					)
				});
			List = List.child(row);
		}
		let NewRow = h_flex()
			.id("tab-dd-new")
			.w_full()
			.h(px(30.))
			.px_2()
			.gap_2()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.cursor_pointer()
			.hover(|s| s.bg(p.hover))
			.child(Icon::new(L::Plus).size(icon::SM).text_color(p.text_secondary))
			.child(div().flex_1().min_w_0().truncate().text_sm().text_color(p.text).child(t!("Yeni sekme")))
			.child(div().text_xs().text_color(p.text_tertiary).child("Ctrl+T"))
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_click(Cx.listener(|This, _, Window, Cx| {
				Cx.stop_propagation();
				This.tab_dropdown_open = false;
				This.open_new_tab(Window, Cx);
			}));
		let CardW = (self.viewport_w - 16.).clamp(180., 280.);
		let CardBg = if self.glass_shown { Hsla { a: 0.90, ..p.content_bg } } else { p.card_bg };
		let Card = v_flex()
			.id("tab-dropdown-menu")
			.absolute()
			.top(theme::titlebar_h())
			.left(px(8.))
			.w(px(CardW))
			.p_1()
			.rounded(theme::RADIUS)
			.bg(CardBg)
			.border_1()
			.border_color(p.border)
			.shadow_lg()
			.occlude()
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_mouse_down(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
			.child(List)
			.child(div().h(px(1.)).my_1().mx_1().bg(p.divider))
			.child(NewRow);
		Some(
			div()
				.id("tab-dropdown-backdrop")
				.absolute()
				.inset_0()
				.occlude()
				.on_mouse_down(MouseButton::Left, Cx.listener(|This, _, _, Cx| {
					Cx.stop_propagation();
					This.tab_dropdown_open = false;
					Cx.notify();
				}))
				.on_mouse_up(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_click(|_, _, Cx| Cx.stop_propagation())
				.on_mouse_down(MouseButton::Right, Cx.listener(|This, _, _, Cx| {
					Cx.stop_propagation();
					This.tab_dropdown_open = false;
					Cx.notify();
				}))
				.on_mouse_up(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
				.child(Card)
				.into_any_element(),
		)

	}

	fn split_pane(&mut self, SideBySide: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.picker.is_some() {
			return;
		}
		crate::settings::update(Cx, |s| s.dual_pane_vertical = SideBySide);
		if self.tabs[self.active].right.is_none() {
			self.toggle_dual_pane(Window, Cx);
		}

	}

	fn arrange_panes(&mut self, SideBySide: bool, _: &mut Window, Cx: &mut Context<Self>) {

		crate::settings::update(Cx, |s| s.dual_pane_vertical = SideBySide);
		Cx.notify();

	}

	fn show_in_other_pane(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.tabs[self.active].right.is_none() {
			return self.toggle_dual_pane(Window, Cx);
		}
		let View = self.active_view();
		let Loc = View.read(Cx).location().clone();
		if !dual_pane_allowed(self.picker.is_some(), matches!(Loc, Location::Settings)) {
			return;
		}
		if let Some(Other) = self.other_pane(&View).filter(|O| *O.read(Cx).location() != Loc) {
			Other.update(Cx, |v, Cx| v.open_place(Loc, Cx));
		}

	}

	fn close_active_pane(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let t = &mut self.tabs[self.active];
		let Some(Right) = t.right.take() else { return };
		if !t.right_active {
			t.left = Right;
		}
		t.right_active = false;
		t.left.update(Cx, |v, _| v.leave_split());
		self.focus_active(Window, Cx);
		Cx.notify();

	}

	pub(crate) fn release_preview_host(Window: &Window) {
		if let Some(Owner) = Self::hwnd(Window) {
			fw_win::preview_host::detach_from(Owner);
		}
	}

	pub(crate) fn hide_window(Window: &Window) {
		if let Some(h) = Self::hwnd(Window) {
			fw_win::window::hide(h);
		}
	}

	fn hwnd(Window: &Window) -> Option<isize> {

		use raw_window_handle::{HasWindowHandle, RawWindowHandle};
		match HasWindowHandle::window_handle(Window).ok()?.as_raw() {
			RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
			_ => None,
		}

	}

	fn toggle_compact(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Hwnd) = Self::hwnd(Window) else { return };
		if let Some(r) = self.compact.take() {
			let (Rect, Maximized, Topmost) = (r.rect, r.maximized, r.topmost);
			Cx.spawn(async move |_, _| {
				fw_win::window::set_min_size(Hwnd, None);
				fw_win::window::place(Hwnd, Rect);
				if Maximized {
					fw_win::window::maximize(Hwnd);
				}
				if !Topmost {
					let _ = fw_win::window::set_topmost(Hwnd, false);
				}
			})
			.detach();
		} else {
			let Some((Rect, Maximized)) = fw_win::window::rect(Hwnd) else { return };
			let normal = if Maximized { None } else { Some(Rect) };
			let Topmost = fw_win::window::is_topmost(Hwnd);
			let Scale = Window.scale_factor();
			let (w, h) = ((420.0f32 * Scale) as i32, (560.0f32 * Scale) as i32);
			let (Right, Top) = (Rect[2], Rect[1].max(0));
			let Restore = normal.unwrap_or_else(|| {
				let B = Window.bounds();
				let O = |v: Pixels| (f32::from(v) * Scale) as i32;
				[O(B.origin.x), O(B.origin.y), O(B.origin.x + B.size.width), O(B.origin.y + B.size.height)]
			});
			let Small = [Right - w, Top, Right, Top + h];
			Cx.spawn(async move |_, _| {
				fw_win::window::set_min_size(Hwnd, Some((COMPACT_MIN.0, COMPACT_MIN.1)));
				fw_win::window::place(Hwnd, Small);
				let _ = fw_win::window::set_topmost(Hwnd, true);
			})
			.detach();
			self.compact = Some(CompactRestore { rect: Restore, maximized: Maximized, topmost: Topmost });
		}
		Cx.notify();

	}

	fn toggle_always_on_top(&mut self, Window: &mut Window) {

		use raw_window_handle::{HasWindowHandle, RawWindowHandle};
		if let Ok(h) = Window.window_handle() {
			if let RawWindowHandle::Win32(w) = h.as_raw() {
				let Hwnd = w.hwnd.get();
				let On = !fw_win::window::is_topmost(Hwnd);
				if let Err(E) = fw_win::window::set_topmost(Hwnd, On) {
					log::warn!("always on top: {E}");
				}
			}
		}

	}

	fn with_tab(&mut self, Cx: &mut Context<Self>, F: impl FnOnce(&mut FolderView, &mut Context<FolderView>)) {
		self.active_tab().clone().update(Cx, F);
	}

	fn finish_address_edit(&mut self) {

		self.editing_address = false;
		self.address_edit_loc = None;
		self.clear_suggestions();

	}

	fn nav_history(&mut self, Window: &mut Window, Cx: &mut Context<Self>, F: impl FnOnce(&mut FolderView, &mut Context<FolderView>)) {

		let Before = self.active_tab().read(Cx).location().clone();
		self.with_tab(Cx, F);
		if self.editing_address && *self.active_tab().read(Cx).location() != Before {
			self.finish_address_edit();
			self.focus_active(Window, Cx);
			Cx.notify();
		}

	}

	fn clear_suggestions(&mut self) {

		self.addr_suggest.clear();
		self.addr_sel = None;
		self._addr_task = None;

	}

	fn update_suggestions(&mut self, Text: String, Cx: &mut Context<Self>) {

		if Text.trim_start().starts_with(crate::aliases::PREFIX) && !Text.contains(['\\', '/']) {
			self._addr_task = None;
			self.addr_suggest = crate::aliases::matches(&Text).into_iter().map(|(_, p)| p).take(8).collect();
			self.addr_sel = None;
			Cx.notify();
			return;
		}
		let Expanded = expand_env(Text.trim());
		if fw_core::hyperdrive::is_cloud(Path::new(&Expanded)) || !fw_win::complete::completable(&Expanded) {
			self.clear_suggestions();
			Cx.notify();
			return;
		}
		let Hidden = Cx.global::<crate::settings::Settings>().show_hidden;
		let Work = Cx.background_spawn(async move { fw_win::complete::complete_dirs(&Expanded, 8, Hidden) });
		self._addr_task = Some(Cx.spawn(async move |This, Cx| {
			let List = Work.await;
			let _ = This.update(Cx, |Ws, Cx| {
				if Ws.editing_address {
					Ws.addr_suggest = List;
					Ws.addr_sel = None;
					Cx.notify();
				}
			});
		}));

	}

	fn accept_suggestion(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.editing_address && self.addr_suggest.is_empty() {
			self.cycle_focus(true, Window, Cx);
			return;
		}
		if !self.editing_address || self.addr_suggest.is_empty() {
			Cx.propagate();
			return;
		}
		let Pick = self.addr_sel.unwrap_or(0);
		if let Some(p) = self.addr_suggest.get(Pick).cloned() {
			let Text = format!("{}\\", p.to_string_lossy().trim_end_matches('\\'));
			self.address.update(Cx, |s, Cx| s.set_value(Text.clone(), Window, Cx));
			self.update_suggestions(Text, Cx);
		}

	}

	fn address_key(&mut self, Ev: &KeyDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.editing_address {
			return;
		}
		if self.addr_suggest.is_empty() {
			if Ev.keystroke.key == "escape" {
				Cx.stop_propagation();
				self.finish_address_edit();
				self.focus_active(Window, Cx);
				Cx.notify();
			}
			return;
		}
		let n = self.addr_suggest.len();
		match Ev.keystroke.key.as_str() {
			"down" | "up" => {
				self.addr_sel = Some(match (Ev.keystroke.key.as_str(), self.addr_sel) {
					("down", s) => s.map_or(0, |I| (I + 1) % n),
					(_, s) => s.map_or(n - 1, |I| (I + n - 1) % n),
				});
				if let Some(p) = self.addr_sel.and_then(|I| self.addr_suggest.get(I)) {
					let Text = p.to_string_lossy().into_owned();
					self.address.update(Cx, |s, Cx| s.set_value(Text, Window, Cx));
				}
				Cx.stop_propagation();
				Cx.notify();
			}
			"escape" => {
				self.clear_suggestions();
				Cx.notify();
			}
			_ => {}
		}

	}

	fn search_history_key(&mut self, Ev: &KeyDownEvent, Cx: &mut Context<Self>) {

		if !self.search_mode || !self.search.read(Cx).value().trim().is_empty() {
			return;
		}
		let Down = match Ev.keystroke.key.as_str() {
			"down" => true,
			"up" => false,
			_ => return,
		};
		if Ev.keystroke.modifiers.modified() || Ev.keystroke.modifiers.shift {
			return;
		}
		let history = Cx.global::<crate::settings::Settings>().search_history.len();
		if history == 0 {
			return;
		}
		self.search_hist_sel = search_history_step(self.search_hist_sel, history + 1, Down);
		Cx.stop_propagation();
		Cx.notify();

	}

	fn schedule_live_search(&mut self, Cx: &mut Context<Self>) {

		self.live_search = None;
		if !Cx.global::<crate::settings::Settings>().search_as_you_type {
			return;
		}
		let Tab = self.active_tab().clone();
		self.live_search = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(350u64)).await;
			let _ = This.update(Cx, |This, Cx| {
				if !This.search_mode || This.active_tab().entity_id() != Tab.entity_id() {
					return;
				}
				let Q = This.search.read(Cx).value().trim().to_string();
				if Q.chars().count() == 1 {
					return;
				}
				let folder = match Tab.read(Cx).location() {
					Location::Path(path) | Location::Search { root: path, .. } => path.clone(),
					_ => return,
				};
				let Root = if This.search_everywhere { PathBuf::new() } else { folder };
				Tab.update(Cx, |v, Cx| v.live_search(Root, Q, Cx));
			});
		}));

	}

	fn run_search(&mut self, Q: String, Window: &mut Window, Cx: &mut Context<Self>) {

		let Root = if self.search_everywhere {
			PathBuf::new()
		} else {
			match self.active_tab().read(Cx).location() {
				Location::Search { root: Root, .. } => Root.clone(),
				L => L.path().map(Path::to_path_buf).unwrap_or_default(),
			}
		};
		if Q.is_empty() {
			return;
		}
		self.live_search = None;
		crate::settings::update(Cx, |s| remember_search(&mut s.search_history, &Q));
		self.active_tab().clone().update(Cx, |v, Cx| v.navigate(Location::Search { root: Root, query: Q }, Cx));
		self.focus_active(Window, Cx);

	}

	fn render_search_history(&self, p: &Palette, Cx: &mut Context<Self>) -> Option<AnyElement> {

		if !self.search_mode || !self.search.read(Cx).value().trim().is_empty() {
			return None;
		}
		let history = Cx.global::<crate::settings::Settings>().search_history.clone();
		if history.is_empty() {
			return None;
		}
		let ClearSel = self.search_hist_sel == Some(history.len());
		let mut List = fw_ui::tokens::raised(v_flex()).absolute().top(px(38.)).left_0().right_0().py_1().bg(p.card_bg).border_color(p.border);
		let row = |Id: ElementId| h_flex().id(Id).mx_1().px_2().h(px(28.)).gap_2().items_center().rounded(theme::RADIUS_SM).text_sm().hover(|s| s.bg(p.hover)).cursor_pointer();
		for (I, Q) in history.into_iter().enumerate() {
			let Query = Q.clone();
			List = List.child(
				row(("search-hist", I).into())
					.when(self.search_hist_sel == Some(I), |D| D.bg(p.selection))
					.child(Icon::new(L::Clock).size(icon::SM).text_color(p.text_secondary))
					.child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Q))
					.on_mouse_down(
						MouseButton::Left,
						Cx.listener(move |This, _, Window, Cx| {
							Cx.stop_propagation();
							This.search.update(Cx, |s, Cx| s.set_value(Query.clone(), Window, Cx));
							This.run_search(Query.clone(), Window, Cx);
							Cx.notify();
						}),
					),
			);
		}
		List = List.child(
			row("search-hist-clear".into())
				.when(ClearSel, |D| D.bg(p.selection))
				.text_color(p.text_secondary)
				.child(Icon::new(L::Trash).size(icon::SM))
				.child(t!("Önceki aramaları temizle"))
				.on_mouse_down(
					MouseButton::Left,
					Cx.listener(|This, _, _, Cx| {
						Cx.stop_propagation();
						This.search_hist_sel = None;
						crate::settings::update(Cx, |s| s.search_history.clear());
						Cx.notify();
					}),
				),
		);
		Some(deferred(List).with_priority(2).into_any_element())

	}

	fn render_suggestions(&self, p: &Palette, Cx: &mut Context<Self>) -> Option<AnyElement> {

		if !self.editing_address || self.addr_suggest.is_empty() {
			return None;
		}
		let AliasMode = self.address.read(Cx).value().trim_start().starts_with(crate::aliases::PREFIX);
		let mut List = v_flex()
			.absolute()
			.top(px(38.))
			.left_0()
			.right_0()
			.py_1()
			.rounded(theme::RADIUS)
			.bg(p.card_bg)
			.border_1()
			.border_color(p.border)
			.shadow_lg();
		for (I, path) in self.addr_suggest.iter().enumerate() {
			let Sel = self.addr_sel == Some(I);
			let Target = path.clone();
			List = List.child(
				h_flex()
					.id(("addr-sug", I))
					.mx_1()
					.px_2()
					.h(px(28.))
					.gap_2()
					.items_center()
					.rounded(theme::RADIUS_SM)
					.text_sm()
					.when(Sel, |D| D.bg(p.selection))
					.hover(|s| s.bg(p.hover))
					.cursor_pointer()
					.child(Icon::new(L::Folder).size(icon::SM).text_color(p.accent))
					.children(AliasMode.then(|| crate::aliases::name_of(path)).flatten().map(|n| {
						div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).child(format!("@{n}"))
					}))
					.child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().when(AliasMode, |D| D.text_color(p.text_secondary)).child(crate::rtl::display_path(&path.to_string_lossy())))
					.on_mouse_down(
						MouseButton::Left,
						Cx.listener(move |This, _, Window, Cx| {
							Cx.stop_propagation();
							This.finish_address_edit();
							This.navigate(Location::Path(Target.clone()), Window, Cx);
							This.focus_active(Window, Cx);
							Cx.notify();
						}),
					),
			);
		}
		Some(deferred(List).with_priority(2).into_any_element())

	}

	fn begin_address_edit(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Loc = self.active_tab().read(Cx).location().clone();
		let Text = match &Loc {
			Location::Path(p) => p.to_string_lossy().into_owned(),
			Location::Search { root: Root, .. } => Root.to_string_lossy().into_owned(),
			Location::Shell { parsing: Parsing, .. } => self.active_tab().read(Cx).shell_address.clone().unwrap_or_else(|| Parsing.clone()),
			_ => String::new(),
		};
		self.editing_address = true;
		self.address_edit_loc = Some(Loc);
		self.address.update(Cx, |s, Cx| {
			s.set_value(Text, Window, Cx);
			s.focus(Window, Cx);
			s.select_all(Window, Cx);
		});
		Cx.notify();

	}

	fn popups_open(&self, Cx: &App) -> bool {
		crate::fluent_menu::is_open(Cx) || crate::flyout::is_open(Cx) || self.ops.read(Cx).open
	}

	fn render_top_tab_strip(
		&mut self,
		p: &Palette,
		TabStripW: f32,
		ControlMargin: f32,
		Window: &Window,
		Cx: &mut Context<Self>,
	) -> (AnyElement, AnyElement) {

		let PopupsOpen = self.popups_open(Cx);
		let ReachTop = Window.is_maximized() && Cx.global::<crate::settings::Settings>().tabs_reach_top;
		let mut Tabs = h_flex()
			.id("tabs")
			.role(Role::TabList)
			.aria_label(t!("Sekmeler"))
			.flex_shrink(1.)
			.min_w_0()
			.when(ReachTop, |D| D.h_full())
			.items_end()
			.gap(px(ControlMargin))
			.pl(px(ControlMargin))
			.overflow_x_scroll()
			.track_scroll(&self.tab_scroll)
			.occlude();
		if should_scroll_active_tab(self.tab_scrolled_to, self.active, self.tab_strip_w, TabStripW) {
			self.tab_scrolled_to = Some(self.active);
			self.tab_scroll.scroll_to_item(self.active);
		}
		self.tab_strip_w = TabStripW;
		let PinnedN = self.tabs.iter().filter(|t| t.pinned).count();
		let (NamePx, NameStyle) = (rems(0.875).to_pixels(Window.rem_size()), Window.text_style());
		let PinnedWs: Vec<f32> = self
			.tabs
			.iter()
			.map(|t| match t.name.as_deref().filter(|_| t.pinned) {
				Some(n) => {
					let w = Window.text_system().layout_line(n, NamePx, &[NameStyle.to_run(n.len())], None).width;
					(f32::from(w) + TAB_PINNED_NAMED_CHROME_W).clamp(36.0f32, 160.0f32)
				}
				None => 36.0f32,
			})
			.collect();
		let PinnedTotal: f32 = self.tabs.iter().zip(&PinnedWs).filter(|(t, _)| t.pinned).map(|(_, w)| w + ControlMargin).sum();
		let TabW = equal_tab_width((TabStripW - PinnedTotal).max(0.), self.tabs.len().saturating_sub(PinnedN), ControlMargin);
		let FitNames = Cx.global::<crate::settings::Settings>().tabs_fit_names;
		let TabTerminal = Cx.global::<crate::settings::Settings>().tab_terminal_button;
		let TabPath = Cx.global::<crate::settings::Settings>().tab_shows_path;
		let DualTabTitles = Cx.global::<crate::settings::Settings>().dual_pane_tab_titles;
		let PaneCardOn = Cx.global::<crate::settings::Settings>().dual_pane_tab_card;
		let Roomy = FitNames || TabW >= 110.;
		let CloseButtons = Cx.global::<crate::settings::Settings>().tab_close_buttons;
		let TitleCentered = Cx.global::<crate::settings::Settings>().tab_title_centered;
		let RemK = f32::from(Window.rem_size()) / 16.;
		let mut TabClaimed = false;
		let WindowsTheme = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let WindowsIcons = WindowsTheme || Cx.global::<crate::settings::Settings>().sidebar_windows_icons;
		let Ringed = (Cx.global::<crate::settings::Settings>().tab_focus_cycle && self.tabbar_focus.is_focused(Window))
			.then(|| self.tabbar_cursor.min(self.tabs.len().saturating_sub(1)));
		let RowH = f32::from(theme::titlebar_h());
		let Hints = tab_hints(&self.tabs.iter().map(|t| t.view().read(Cx).location().path().map(Path::to_path_buf)).collect::<Vec<_>>());
		let mut RenderedTabWidths = Vec::with_capacity(self.tabs.len());
		let InactiveTabStyle = Cx.global::<crate::settings::Settings>().inactive_tab_style;
		let TabCount = self.tabs.len();
		let CompactDropdown = narrow_tab_dropdown(TabStripW, TabCount);
		if !CompactDropdown {
			self.tab_dropdown_open = false;
		}
		for (I, Tab) in self.tabs.iter().enumerate() {
			if CompactDropdown && I != self.active {
				continue;
			}
			let (Title, icon, location) = {
				let View = Tab.view().read(Cx);
				(View.title(Cx), View.tab_icon(), View.location().clone())
			};
			let pinned = Tab.pinned;
			let Custom = Tab.name.clone();
			let NamedPin = pinned && Custom.is_some();
			let Title = Custom.clone().unwrap_or(Title);
			let TabDir = location.path().map(Path::to_path_buf);
			let ShellTabIcon = self.tab_folder_icon(&location, WindowsIcons, Cx);
			let WindowsHomeTab = WindowsIcons && matches!(&location, Location::Home);
			let TermDir = TabTerminal.then(|| tab_terminal_dir(&location)).flatten().filter(|_| !pinned);
			let OuterW = if pinned { PinnedWs[I] } else if FitNames { 220.0f32 } else { TabW };
			let EndRoom = if !CloseButtons && !pinned && TermDir.is_none() { 8.0f32 } else { 0. };
			let ChromeW = TAB_CHROME_W - if CloseButtons && !pinned { 0. } else { TAB_CLOSE_W } + EndRoom - if Roomy { 0. } else { 22. } + if TermDir.is_some() && Roomy { TAB_TERMINAL_W } else { 0. };
			let PathW = (OuterW - ChromeW).max(0.);
			let PathPx = rems(0.75).to_pixels(Window.rem_size());
			let MeasurePath = |Text: &str| f32::from(Window.text_system().layout_line(Text, PathPx, &[NameStyle.to_run(Text.len())], None).width);
			let PathTitle: Option<SharedString> = TabDir.as_ref().filter(|_| TabPath && Custom.is_none()).map(|D| tab_path_shown(&D.display().to_string(), PathW, &MeasurePath).into());
			let DualParts: Option<(SharedString, SharedString, bool)> = Tab.right.as_ref().filter(|_| DualTabTitles && Custom.is_none()).map(|Right| {
				let PaneTitle = |v: &FolderView| -> SharedString {
					if let Some(Dir) = v.location().path().filter(|_| TabPath) {
						return tab_path_shown(&Dir.display().to_string(), ((PathW - 12.) / 2.).max(0.), &MeasurePath).into();
					}
					v.title(Cx).into()
				};
				(PaneTitle(Tab.left.read(Cx)), PaneTitle(Right.read(Cx)), Tab.right_active)
			});
			let Hint: Option<SharedString> = Hints.get(I).cloned().flatten().filter(|_| PathTitle.is_none() && DualParts.is_none() && Custom.is_none()).map(|h| format!("@{h}").into());
			let OtherPane: Option<SharedString> = Tab.right.as_ref().filter(|_| PaneCardOn && DualParts.is_none()).map(|Right| {
				let Other = if Tab.right_active { &Tab.left } else { Right };
				Other.read(Cx).title(Cx).into()
			});
			let CardKey = Tab.left.entity_id().as_u64();
			let PaneCard = self.tab_pane_card.filter(|c| c.tab == CardKey && OtherPane.is_some());
			let Shown: SharedString = match &DualParts {
				Some((L, r, _)) => format!("{L} | {r}").into(),
				None => PathTitle.clone().unwrap_or_else(|| Title.clone().into()),
			};
			let TabW = if CompactDropdown {
				(TabStripW - ControlMargin).clamp(TAB_MIN_W, 220.0f32)
			} else if pinned {
				PinnedWs[I]
			} else if FitNames {
				let Measured = match &Hint {
					Some(h) => format!("{Shown}  {h}"),
					None => Shown.to_string(),
				};
				let Name = Window.text_system().layout_line(Measured.as_str(), NamePx, &[NameStyle.to_run(Measured.len())], None).width;
				let Close = if CloseButtons { 0. } else { TAB_CLOSE_W };
				(f32::from(Name) + TAB_CHROME_W - Close + EndRoom + if TermDir.is_some() { TAB_TERMINAL_W } else { 0. }).clamp(TAB_MIN_W, 220.0f32)
			} else {
				TabW
			};
			RenderedTabWidths.push(TabW);
			let CenterPad = if TitleCentered && !pinned {
				let Name = |Text: &str| f32::from(Window.text_system().layout_line(Text, NamePx, &[NameStyle.to_run(Text.len())], None).width);
				let TextW = match (&DualParts, &Hint, &PathTitle) {
					(Some((L, r, _)), ..) => 2. * Name(L).max(Name(r)) + Name("|") + 8. * RemK,
					(None, Some(h), _) => { let n = Name(&Shown); (n + Name(h) + 4. * RemK).max(n / 0.7) }
					(None, None, Some(path)) => MeasurePath(path),
					(None, None, None) => Name(&Shown),
				};
				let Gap = 8. * RemK;
				let IconW = if Roomy { f32::from(icon::SM) + Gap } else { 0. };
				let ButtonW = 22. + Gap;
				let EndW = 4. + EndRoom + if CloseButtons { ButtonW } else { 0. } + if TermDir.is_some() && Roomy { ButtonW } else { 0. };
				tab_center_pad(TabW, 12. * RemK, IconW + TextW, EndW)
			} else {
				0.
			};
			let Active = I == self.active;
			let ShowDivider = !Active && I + 1 < TabCount && I + 1 != self.active;
			let Black = crate::settings::theme_override() == crate::settings::ThemePref::Black;
			let TabPaint = inactive_tab_paint(p, InactiveTabStyle, Black, ShowDivider);
			let TabH = 28.;
			let Drag = TabDrag {
				ix: I,
				title: Shown.clone(),
				location: location.clone(),
				icon,
				windows_home: WindowsHomeTab,
				pinned,
				pill: size(px(TabW), px(TabH)),
			};
			let Accent = p.accent;
			let DropBg = p.selection;
			let TabLens = (Active && self.tab_lens && !TabClaimed).then(|| crate::glass::key_of(&Tab.left.entity_id().as_u64()));
			TabClaimed |= TabLens.is_some();
			let LensTab = TabLens.is_some();
			let Anim = self.tab_anim.as_ref().filter(|(v, _)| *v == Tab.left).map(|(_, s)| *s);
			let El = h_flex()
					.id(("tab", I))
					.role(Role::Tab)
					.aria_label(Shown.clone())
					.aria_selected(Active)
					.group("tab")
					.flex_shrink_0()
					.h(px(TabH))
					.w(px(TabW))
					.pl_3()
					.pr(px(4. + EndRoom))
					.gap_2()
					.items_center()
					.when(pinned && !NamedPin, |D| D.px(px(0.)).justify_center())
					.when(NamedPin, |D| D.px_2())
					.when(CenterPad > 0., |D| D.pl(px(12. * RemK + CenterPad)))
					.rounded(theme::RADIUS)
					.mb(px(2.))
					.text_sm()
					.when(Active && (TabLens.is_none() || crate::glass::lens_phase(self.glass_hwnd, crate::glass::SLOT_TAB) != crate::glass::LensPhase::Rest), |D| D.bg(p.tab_active))
					.when_some(TabLens, |D, Key| {
						D.relative().child(crate::glass::lens_probe_shaped(
							crate::glass::SLOT_TAB,
							Key,
							crate::glass::LensShape::Tab { radius: f32::from(theme::RADIUS) },
						))
					})
					.when(Active, |D| D.text_color(p.text))
					.when(!Active, |D| {
						D.when_some(TabPaint.bg, |D, Bg| D.bg(Bg))
							.when_some(TabPaint.border, |D, Border| D.border_1().border_color(Border))
							.text_color(p.text_secondary)
							.hover(|s| s.bg(TabPaint.hover_bg))
							.group_hover("tab", |s| s.bg(TabPaint.hover_bg))
					})
					.when_some(TabPaint.divider, |D, (Thickness, Color)| {
						D.relative().child(
							div()
								.absolute()
								.right_0()
								.top(px((TabH - 16.) / 2.))
								.w(px(Thickness))
								.h(px(16.))
								.when(Thickness > 1., |s| s.rounded_full())
								.bg(Color)
								.group_hover("tab", |s| s.opacity(0.)),
						)
					})
					.when(Ringed == Some(I), |D| {
						D.child(div().absolute().inset_0().rounded(theme::RADIUS).border_2().border_color(p.accent))
					})
					.when(Roomy, |D| {
						D.child(match ShellTabIcon {
							Some(Image) if Image.frame_count() > 1 => img(Image).size(icon::SM).flex_shrink_0().id("anim-icon").into_any_element(),
							Some(Image) => img(Image).size(icon::SM).flex_shrink_0().into_any_element(),
							None if WindowsHomeTab => crate::icons::windows_home_icon(icon::SM),
							None => Icon::new(icon).size(icon::SM).text_color(if Active { p.accent } else { p.text_secondary }).into_any_element(),
						})
					})
					.child(
						div()
							.flex_1()
							.min_w_0()
							.overflow_hidden()
							.whitespace_nowrap()
							.text_ellipsis()
							.when(pinned && !NamedPin, |D| D.hidden())
							.when(PathTitle.is_some(), |D| D.text_xs())
							.map(|D| match Hint.clone() {
								Some(h) => D.child(
									h_flex()
										.min_w_0()
										.gap_1()
										.child(div().min_w_0().flex_shrink_0().max_w(relative(0.7)).overflow_hidden().text_ellipsis().child(Shown.clone()))
										.child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(p.text_tertiary).child(h)),
								),
								None => match DualParts.clone() {
									Some((L, r, RightActive)) => D.child(
										h_flex()
											.min_w_0()
											.flex_1()
											.gap_1()
											.child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().when(RightActive, |D| D.text_color(p.text_tertiary)).child(L))
											.child(div().flex_shrink_0().text_color(p.text_tertiary).child("|"))
											.child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().when(!RightActive, |D| D.text_color(p.text_tertiary)).child(r)),
									),
									None => D.child(Shown.clone()),
								},
							}),
					)
					.when(!PopupsOpen && OtherPane.is_none() && (pinned || TabDir.is_some()), |D| {
						D.tooltip(move |_, Cx| fw_ui::tooltip::text(tab_tip(location.path(), pinned, Custom.as_deref(), &Shown), Cx))
					})
					.when(OtherPane.is_some(), |D| D.on_hover(Cx.listener(move |this, On: &bool, _, Cx| this.tab_hovered(CardKey, *On, Cx))))
					.when_some(PaneCard.zip(OtherPane.clone()), |D, (Card, Name)| D.child(tab_pane_card(Card, Name, TabW, TabH, &p)))
					.when_some(TermDir, |D, Dir| {
						D.child(
							div()
								.id(("tab-term", I))
								.size(px(22.))
								.flex_shrink_0()
								.flex()
								.items_center()
								.justify_center()
								.rounded(theme::RADIUS_SM)
								.text_color(if Active { p.text_secondary } else { p.text_tertiary })
								.when(!Active, |D| D.invisible())
								.when(!Roomy, |D| D.hidden())
								.group_hover("tab", |s| s.visible())
								.hover(|s| s.bg(p.pressed).text_color(p.text))
								.when(!PopupsOpen, |D| {
									D.tooltip(|_, Cx| {
										fw_ui::tooltip::label(t!("Terminalde aç"), Cx)
									})
								})
								.child(Icon::new(L::SquareTerminal).size(icon::XS))
								.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
								.on_click(Cx.listener(move |_this, Ev: &ClickEvent, _, _| {
									let Dir = Dir.clone();
									crate::ctx_menu::open_terminal_on_click(Dir, &Ev.modifiers());
								})),
						)
					})
					.when(CloseButtons && !pinned, |D| D.child(
						div()
							.id(("tab-close", I))
							.size(px(22.))
							.flex_shrink_0()
							.flex()
							.items_center()
							.justify_center()
							.rounded(theme::RADIUS_SM)
							.when(!Roomy && !Active, |D| D.invisible())
							.group_hover("tab", |s| s.visible())
							.hover(|s| s.bg(p.pressed))
							.child(Icon::new(L::X).size(icon::XS))
							.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
							.on_click(Cx.listener(move |this, _, Window, Cx| {
								Cx.stop_propagation();
								this.close_tab(I, Window, Cx);
							})),
					))
					.on_mouse_down(
						MouseButton::Left,
						Cx.listener(move |this, Ev: &MouseDownEvent, Window, Cx| {
							Cx.stop_propagation();
							this.tab_pressed(I, Ev.click_count, Window, Cx)
						}),
					)
					.on_mouse_down(
						MouseButton::Middle,
						Cx.listener(move |this, _: &MouseDownEvent, Window, Cx| this.close_tab(I, Window, Cx)),
					)
					.on_mouse_down(
						MouseButton::Right,
						Cx.listener(move |this, _: &MouseDownEvent, Window, Cx| this.tab_menu(I, Window, Cx)),
					)
					.on_drag_move::<ExternalPaths>(Cx.listener(move |this, Ev: &DragMoveEvent<ExternalPaths>, Window, Cx| {
						let Over = Ev.bounds.contains(&Ev.event.position);
						this.drag_over_tab(I, Over, Window, Cx);
					}))
					.on_drag(Drag, |D: &TabDrag, CursorOffset, Window, Cx| {
						TAB_DRAGGED.store(D.ix as isize, std::sync::atomic::Ordering::Relaxed);
						let Dark = Palette::for_window(Window).dark;
						let OwnerHwnd = crate::look::window::hwnd_of(Window);
						let OwnerHandle = Window.window_handle();
						let DisplayId = Window.display(Cx).map(|Disp| Disp.id());
						show_tab_drag_popup(D.clone(), CursorOffset, OwnerHwnd, OwnerHandle, DisplayId, Dark, Cx);
						Cx.new(|_| D.clone())
					})
					.drag_over::<TabDrag>(move |s, _, _, _| if LensTab { s.bg(Accent.opacity(0.22)) } else { s.border_l_2().border_color(Accent) })
					.on_drop(Cx.listener(move |this, D: &TabDrag, Window, Cx| {
						hide_tab_drag_popup(Cx);
						this.move_tab(D.ix, I, Window, Cx)
					}))
					.when_some(TabDir, |D, Dir| {
						D.drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(DropBg))
							.on_drag_move::<ExternalPaths>(crate::folder_view::drop_effect_over(Dir.clone()))
							.on_drop(move |Paths: &ExternalPaths, _, Cx| drop_files(Paths, Dir.clone(), Cx))
					});
			let item: AnyElement = match Anim {
				Some(Serial) => El
					.overflow_hidden()
					.with_animation(
						("tab-open", Serial),
						Animation::new(std::time::Duration::from_millis(200u64)).with_easing(ease_out_quint()),
						move |El, D| El.w(px(28. + (TabW - 28.) * D)).h(px(28. + (TabH - 28.) * D)).opacity(0.25 + 0.75 * D),
					)
					.into_any_element(),
				None => El.into_any_element(),
			};
			let StripBottom = px((RowH - (TabH + 2.)).max(0.));
			Tabs = if ReachTop && StripBottom > px(0.) {
				Tabs.child(
					v_flex()
						.id(("tab-reach", I))
						.group("tab")
						.flex_shrink_0()
						.h_full()
						.justify_end()
						.occlude()
						.on_mouse_down(
							MouseButton::Left,
							Cx.listener(move |this, Ev: &MouseDownEvent, Window, Cx| {
								if Ev.position.y < StripBottom {
									Cx.stop_propagation();
									this.tab_pressed(I, Ev.click_count, Window, Cx)
								}
							}),
						)
						.on_mouse_down(
							MouseButton::Middle,
							Cx.listener(move |this, Ev: &MouseDownEvent, Window, Cx| {
								if Ev.position.y < StripBottom {
									this.close_tab(I, Window, Cx)
								}
							}),
						)
						.child(item),
				)
			} else {
				Tabs.child(item)
			};
		}
		self.tab_widths = RenderedTabWidths;
		self.tab_lens_claimed = TabClaimed;
		let PlusLens = self.tab_lens;
		self.plus_lens_claimed = PlusLens;
		let FluentPlus = || {
			div()
				.size(px(14.))
				.flex()
				.items_center()
				.justify_center()
				.text_size(px(14.))
				.child("+")
				.into_any_element()
		};
		let NewTabIcon = if WindowsTheme {
			#[cfg(target_os = "windows")]
			{
				crate::icons::windows_theme_icon_glyph(L::Plus)
					.map(|Glyph| crate::icons::windows_theme_glyph(Glyph, icon::SM))
					.unwrap_or_else(FluentPlus)
			}
			#[cfg(not(target_os = "windows"))]
			{
				FluentPlus()
			}
		} else {
			Icon::new(L::Plus).size(icon::SM).into_any_element()
		};
		let new_tab = if CompactDropdown {
			div()
				.id("tab-dropdown")
				.role(Role::Button)
				.aria_label(t!("Sekmeler"))
				.flex_shrink_0()
				.ml(px(ControlMargin))
				.when(!PopupsOpen, |D| D.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Sekmeler"), Cx)))
				.size(px(TITLEBAR_NEW_TAB_SIZE))
				.mb(px(2.))
				.flex()
				.items_center()
				.justify_center()
				.rounded(theme::RADIUS_SM)
				.text_color(p.text_secondary)
				.when(self.tab_dropdown_open, |D| D.bg(p.hover))
				.hover(|s| s.bg(p.hover))
				.child(Icon::new(L::ChevronDown).size(icon::SM))
				.occlude()
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_click(Cx.listener(|this, _, _, Cx| {
					this.tab_dropdown_open = !this.tab_dropdown_open;
					Cx.notify();
				}))
				.on_mouse_down(MouseButton::Right, Cx.listener(|this, _, Window, Cx| {
					Cx.stop_propagation();
					this.tab_dropdown_open = false;
					this.toggle_palette(crate::command_palette::PaletteMode::Tabs, Window, Cx);
				}))
				.on_mouse_up(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
		} else {
			div()
				.id("new-tab")
				.role(Role::Button)
				.aria_label(t!("Yeni sekme"))
				.flex_shrink_0()
				.ml(px(ControlMargin))
				.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Yeni sekme  (Ctrl+T) · sağ tık: tüm sekmeler"), Cx))
				.size(px(TITLEBAR_NEW_TAB_SIZE))
				.mb(px(2.))
				.flex()
				.items_center()
				.justify_center()
				.when(!PlusLens, |D| D.rounded(theme::RADIUS_SM))
				.when(PlusLens, |D| {
					D.relative().rounded_full().child(crate::glass::lens_probe_shaped(
						crate::glass::SLOT_NEW_TAB,
						crate::glass::key_of("new-tab"),
						crate::glass::LensShape::Circle,
					))
				})
				.when(
					PlusLens && crate::glass::lens_phase(self.glass_hwnd, crate::glass::SLOT_NEW_TAB) != crate::glass::LensPhase::Rest,
					|D| D.bg(p.tab_active),
				)
				.text_color(p.text_secondary)
				.hover(|s| s.bg(p.hover))
				.child(NewTabIcon)
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_click(Cx.listener(|this, _, Window, Cx| this.open_new_tab(Window, Cx)))
				.on_mouse_down(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
				.on_mouse_up(
					MouseButton::Right,
					Cx.listener(|this, _, Window, Cx| this.toggle_palette(crate::command_palette::PaletteMode::Tabs, Window, Cx)),
				)
		};
		let new_tab: AnyElement = match self.tab_anim.as_ref().map(|(_, s)| *s) {
			Some(Serial) => {
				let Total = (200u64 + 160u64) as f32;
				let Start = 200u64 as f32 / Total;
				new_tab
					.relative()
					.with_animation(
						("plus-in", Serial),
						Animation::new(std::time::Duration::from_millis(200u64 + 160u64)),
						move |El, D| {
							let t = ((D - Start) / (1. - Start)).clamp(0., 1.);
							let E = ease_out_quint()(t);
							El.left(px(-26. * (1. - E))).opacity(E)
						},
					)
					.into_any_element()
			}
			None => new_tab.into_any_element(),
		};
		(Tabs.into_any_element(), new_tab)

	}

	fn render_titlebar(&mut self, p: &Palette, Window: &Window, Cx: &mut Context<Self>) -> impl IntoElement + use<> {

		let PopupsOpen = self.popups_open(Cx);
		let VerticalTabs = Cx.global::<crate::settings::Settings>().vertical_tabs && self.compact.is_none();
		let VtabW = if VerticalTabs {
			let s = Cx.global::<crate::settings::Settings>();
			vertical_tabs_layout(s.vertical_tabs_width, s.vertical_tabs_collapsed, self.viewport_w).0
		} else {
			0.
		};
		let SessionLabelName = self
			.session_name
			.clone()
			.filter(|Name| Cx.global::<crate::settings::Settings>().saved_sessions.iter().any(|Session| &Session.name == Name));
		let ControlMargin = f32::from(rems(0.25).to_pixels(Window.rem_size()));
		let LabelPadding = rems(0.5).to_pixels(Window.rem_size());
		let LabelGap = rems(0.375).to_pixels(Window.rem_size());
		let SessionLabelMaxW = titlebar_session_label_max_width(self.viewport_w, VtabW, VerticalTabs, ControlMargin);
		let SessionLabelWidth = SessionLabelName.as_ref().map(|Name| {
			let FontSize = rems(0.75).to_pixels(Window.rem_size());
			let Run = Window.text_style().to_run(Name.len());
			let Width = session_text_width(&mut self.session_label_cache, Name, &Run.font, FontSize, || {
				f32::from(Window.text_system().layout_line(Name, FontSize, std::slice::from_ref(&Run), None).width)
			});
			session_label_natural_width(Width, f32::from(LabelPadding), f32::from(LabelGap)).min(SessionLabelMaxW)
		});
		let SessionLabel = (SessionLabelMaxW > 0.).then(|| {
			SessionLabelName.map(|Name| {
				h_flex()
					.id("session-name")
					.flex_shrink_0()
					.max_w(px(SessionLabelMaxW))
					.overflow_hidden()
					.h(px(26.))
					.mb(px(3.))
					.ml(px(ControlMargin))
					.px(LabelPadding)
					.gap(LabelGap)
					.items_center()
					.rounded(theme::RADIUS_SM)
					.bg(p.hover)
					.border_1()
					.border_color(p.border)
					.text_xs()
					.text_color(p.text_secondary)
					.when(!PopupsOpen, |D| D.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Kayıtlı oturum"), Cx)))
					.child(Icon::new(L::Layers).size(px(13.0f32)).text_color(p.accent))
					.child(div().min_w_0().truncate().child(Name))
			})
		}).flatten();
		let (Tabs, new_tab): (Option<AnyElement>, Option<AnyElement>) = if VerticalTabs {
			(None, None)
		} else {
			let TabStripW = titlebar_tabs_width(self.viewport_w, SessionLabelWidth, ControlMargin);
			let (Tabs, Plus) = self.render_top_tab_strip(p, TabStripW, ControlMargin, Window, Cx);
			(Some(Tabs), Some(Plus))
		};

		let NarrowSidebar = narrow_sidebar_mode(self.compact.is_some(), self.viewport_w, if self.sidebar_rail { RAIL_W } else { self.sidebar_w }, VtabW);
		p.title_bar(
			theme::titlebar_h(),
			h_flex()
					.h_full()
					.w(px(titlebar_content_width(self.viewport_w, VtabW)))
					.min_w_0()
					.overflow_hidden()
					.items_end()
					.child(
						h_flex().flex_shrink_0().w(px(TITLEBAR_LEAD)).h_full().items_end().child(
							div()
								.id("tab-actions")
								.role(Role::Button)
								.aria_label(if NarrowSidebar { t!("Kenar çubuğu") } else { t!("Sekme eylemleri") })
								.ml(px(-2.))
								.mb(px(2.))
								.size(px(28.))
								.flex()
								.items_center()
								.justify_center()
								.rounded(theme::RADIUS_SM)
								.text_color(p.text_secondary)
								.when(NarrowSidebar && self.narrow_sidebar_open, |D| D.bg(p.hover))
								.hover(|s| s.bg(p.hover))
								.when(!PopupsOpen, |D| {
									D.tooltip(move |_, Cx| {
										fw_ui::tooltip::label(if NarrowSidebar { t!("Kenar çubuğu") } else { t!("Sekme eylemleri") }, Cx)
									})
								})
								.child(Icon::new(if self.compact.is_some() { L::PictureInPicture2 } else { L::PanelLeft }).size(icon::MD))
								.occlude()
								.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
								.on_click(Cx.listener(move |This, _, Window, Cx| {
									if NarrowSidebar {
										This.narrow_sidebar_open = !This.narrow_sidebar_open;
										Cx.notify();
									} else {
										This.tab_actions_menu(Window, Cx);
									}
								}))
								.on_mouse_down(MouseButton::Right, Cx.listener(move |This, _, Window, Cx| {
									Cx.stop_propagation();
									if NarrowSidebar {
										This.tab_actions_menu(Window, Cx);
									}
								}))
								.on_mouse_up(MouseButton::Right, |_, _, Cx| Cx.stop_propagation()),
						),
					)
					.children(SessionLabel)
					.children(Tabs)
					.children(new_tab)
					.when(!VerticalTabs, |D| D.child(div().flex_shrink_0().h_full().w(px(titlebar_drag_width(self.viewport_w)))))
					.when(!VerticalTabs, |D| {
						D.on_drop(Cx.listener(|This, D: &TabDrag, Window, Cx| {
							hide_tab_drag_popup(Cx);
							let Last = This.tabs.len().saturating_sub(1);
							This.move_tab(D.ix, Last, Window, Cx)
						}))
					}),
		)

	}

	fn tab_column_w(&self, Cx: &App) -> Option<f32> {
		self.tabs_vertical.then(|| {
			let s = Cx.global::<crate::settings::Settings>();
			vertical_tabs_layout(s.vertical_tabs_width, s.vertical_tabs_collapsed, self.viewport_w).0
		})
	}

	fn render_vertical_tabs(&mut self, p: &Palette, Window: &Window, Cx: &mut Context<Self>) -> AnyElement {

		let PopupsOpen = self.popups_open(Cx);
		let (SettingW, SettingCollapsed) = {
			let s = Cx.global::<crate::settings::Settings>();
			(s.vertical_tabs_width, s.vertical_tabs_collapsed)
		};
		let (Width, Collapsed, RoomForFull) = vertical_tabs_layout(SettingW, SettingCollapsed, self.viewport_w);
		self.tab_lens = false;
		if self.tab_scrolled_to != Some(self.active) {
			self.tab_scrolled_to = Some(self.active);
			self.tab_scroll.scroll_to_item(self.active);
		}
		let Hints = tab_hints(&self.tabs.iter().map(|t| t.view().read(Cx).location().path().map(Path::to_path_buf)).collect::<Vec<_>>());
		let PinnedN = self.tabs.iter().filter(|t| t.pinned).count();
		let mut List = v_flex()
			.id("vtab-list")
			.flex_1()
			.min_h_0()
			.px_1()
			.pb_1()
			.gap_1()
			.overflow_y_scroll()
			.track_scroll(&self.tab_scroll);
		for I in 0..self.tabs.len() {
			if I == PinnedN && PinnedN > 0 && PinnedN < self.tabs.len() {
				List = List.child(div().flex_shrink_0().h(px(1.)).mx_1().my_1().bg(p.divider));
			}
			List = List.child(self.vertical_tab(I, Width - 8., Collapsed, Hints.get(I).cloned().flatten(), PopupsOpen, p, Window, Cx));
		}
		let IconButton = |Id: &'static str, icon: L, Label: &'static str| {
			div()
				.id(Id)
				.role(Role::Button)
				.aria_label(Label)
				.flex_shrink_0()
				.size(px(22.))
				.flex()
				.items_center()
				.justify_center()
				.rounded(theme::RADIUS_SM)
				.text_color(p.text_secondary)
				.hover(|s| s.bg(p.hover))
				.when(!PopupsOpen, |D| D.tooltip(move |_, Cx| fw_ui::tooltip::label(Label, Cx)))
				.child(Icon::new(icon).size(icon::SM))
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
		};
		let search = IconButton("vtab-search", L::Search, t!("Sekmelerde ara"))
			.on_click(Cx.listener(|This, _, Window, Cx| This.toggle_palette(crate::command_palette::PaletteMode::Tabs, Window, Cx)));
		let Collapse = RoomForFull.then(|| {
			IconButton(
				"vtab-collapse",
				if Collapsed { L::PanelLeftOpen } else { L::PanelLeftClose },
				if Collapsed { t!("Sekme sütununu aç") } else { t!("Sekme sütununu daralt") },
			)
			.on_click(Cx.listener(move |_, _, _, Cx| {
				crate::settings::update(Cx, |s| s.vertical_tabs_collapsed = !SettingCollapsed);
			}))
		});
		let Header = h_flex()
			.flex_shrink_0()
			.h(theme::titlebar_h())
			.px_1()
			.gap_1()
			.items_center()
			.when(!RoomForFull, |D| D.justify_center())
			.child(search)
			.when(RoomForFull, |D| D.child(div().flex_1()))
			.children(Collapse);
		let new_tab = h_flex()
			.id("vtab-new")
			.role(Role::Button)
			.aria_label(t!("Yeni sekme"))
			.flex_shrink_0()
			.h(px(VTAB_ROW_H))
			.w(px(Width - 8.))
			.mx_1()
			.mb_1()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.text_color(p.text_secondary)
			.hover(|s| s.bg(p.hover))
			.when(!PopupsOpen, |D| {
				D.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Yeni sekme  (Ctrl+T) · sağ tık: tüm sekmeler"), Cx))
			})
			.when(Collapsed, |D| D.justify_center())
			.when(!Collapsed, |D| D.px_2().gap_2())
			.child(Icon::new(L::Plus).size(icon::SM))
			.when(!Collapsed, |D| D.child(t!("Yeni sekme")))
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_click(Cx.listener(|This, _, Window, Cx| This.open_new_tab(Window, Cx)))
			.on_mouse_down(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
			.on_mouse_up(
				MouseButton::Right,
				Cx.listener(|This, _, Window, Cx| This.toggle_palette(crate::command_palette::PaletteMode::Tabs, Window, Cx)),
			);
		v_flex()
			.id("vtab-rail")
			.role(Role::TabList)
			.aria_label(t!("Sekmeler"))
			.flex_shrink_0()
			.w(px(Width))
			.h_full()
			.flex()
			.flex_col()
			.bg(p.titlebar_bg)
			.border_r_1()
			.border_color(p.divider)
			.child(Header)
			.child(new_tab)
			.child(List)
			.when(self.viewport_w >= VTAB_MIN_W + fw_core::previewpane::LIST_MIN_W, |D| {
				D.child(resize_handle("vtab-resize", ResizeVtabs, false, gpui::layout_rtl()))
			})
			.into_any_element()

	}

	#[allow(clippy::too_many_arguments)]
	fn vertical_tab(&mut self, I: usize, Width: f32, Collapsed: bool, Hint: Option<String>, PopupsOpen: bool, p: &Palette, Window: &Window, Cx: &mut Context<Self>) -> AnyElement {

		let Some(Tab) = self.tabs.get(I).cloned() else { return div().into_any_element() };
		let (Title, icon, location) = {
			let View = Tab.view().read(Cx);
			(View.title(Cx), View.tab_icon(), View.location().clone())
		};
		let pinned = Tab.pinned;
		let Custom = Tab.name.clone();
		let Title = Custom.clone().unwrap_or(Title);
		let TabDir = location.path().map(Path::to_path_buf);
		let WindowsTheme = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let ShellTabIcon = self.tab_folder_icon(&location, WindowsTheme, Cx);
		let WindowsHomeTab = WindowsTheme && matches!(&location, Location::Home);
		let TabTerminal = Cx.global::<crate::settings::Settings>().tab_terminal_button;
		let TabPath = Cx.global::<crate::settings::Settings>().tab_shows_path;
		let DualTabTitles = Cx.global::<crate::settings::Settings>().dual_pane_tab_titles;
		let CloseButtons = Cx.global::<crate::settings::Settings>().tab_close_buttons;
		let InactiveTabStyle = Cx.global::<crate::settings::Settings>().inactive_tab_style;
		let TabCount = self.tabs.len();
		let TermDir = TabTerminal.then(|| tab_terminal_dir(&location)).flatten().filter(|_| !pinned);
		let ChromeW = 8. + 14. + 8. + 8. + 8. + if TermDir.is_some() { TAB_TERMINAL_W } else { 0. } + if CloseButtons && !pinned { TAB_CLOSE_W } else { 0. };
		let PathW = (Width - ChromeW).max(0.);
		let PathPx = rems(0.75).to_pixels(Window.rem_size());
		let PathStyle = Window.text_style();
		let MeasurePath = |Text: &str| f32::from(Window.text_system().layout_line(Text, PathPx, &[PathStyle.to_run(Text.len())], None).width);
		let PathTitle: Option<SharedString> = TabDir.as_ref().filter(|_| TabPath && Custom.is_none()).map(|D| tab_path_shown(&D.display().to_string(), PathW, &MeasurePath).into());
		let DualParts: Option<(SharedString, SharedString, bool)> = Tab.right.as_ref().filter(|_| DualTabTitles && Custom.is_none()).map(|Right| {
			let PaneTitle = |v: &FolderView| -> SharedString {
				if let Some(Dir) = v.location().path().filter(|_| TabPath) {
					return tab_path_shown(&Dir.display().to_string(), ((PathW - 12.) / 2.).max(0.), &MeasurePath).into();
				}
				v.title(Cx).into()
			};
			(PaneTitle(Tab.left.read(Cx)), PaneTitle(Right.read(Cx)), Tab.right_active)
		});
		let Hint: Option<SharedString> = Hint.filter(|_| PathTitle.is_none() && DualParts.is_none() && Custom.is_none()).map(|h| format!("@{h}").into());
		let Shown: SharedString = match &DualParts {
			Some((L, r, _)) => format!("{L} | {r}").into(),
			None => PathTitle.clone().unwrap_or_else(|| Title.clone().into()),
		};
		let Active = I == self.active;
		let ShowDivider = !Active && I + 1 < TabCount && I + 1 != self.active;
		let Black = crate::settings::theme_override() == crate::settings::ThemePref::Black;
		let TabPaint = inactive_tab_paint(p, InactiveTabStyle, Black, ShowDivider);
		let Drag = TabDrag {
			ix: I,
			title: Shown.clone(),
			location: location.clone(),
			icon,
			windows_home: WindowsHomeTab,
			pinned: Collapsed,
			pill: size(px(Width), px(VTAB_ROW_H)),
		};
		let Accent = p.accent;
		let DropBg = p.selection;
		h_flex()
			.id(("vtab", I))
			.role(Role::Tab)
			.aria_label(Shown.clone())
			.aria_selected(Active)
			.group("vtab")
			.flex_shrink_0()
			.h(px(VTAB_ROW_H))
			.w(px(Width))
			.items_center()
			.rounded(theme::RADIUS_SM)
			.text_sm()
			.when(Collapsed, |D| D.justify_center())
			.when(!Collapsed, |D| D.px_2().gap_2())
			.when(Active, |D| D.bg(p.tab_active))
			.when(!Active, |D| {
				D.when_some(TabPaint.bg, |D, Bg| D.bg(Bg))
					.when_some(TabPaint.border, |D, Border| D.border_1().border_color(Border))
					.text_color(p.text_secondary)
					.hover(|s| s.bg(TabPaint.hover_bg))
			})
			.when_some(TabPaint.divider, |D, (Thickness, Color)| {
				D.relative().child(
					div()
						.absolute()
						.bottom_0()
						.left_2()
						.right_2()
						.h(px(Thickness))
						.when(Thickness > 1., |s| s.rounded_full())
						.bg(Color)
						.group_hover("vtab", |s| s.opacity(0.)),
				)
			})
			.child(match ShellTabIcon {
				Some(Image) if Image.frame_count() > 1 => img(Image).size(icon::SM).flex_shrink_0().id("anim-icon").into_any_element(),
				Some(Image) => img(Image).size(icon::SM).flex_shrink_0().into_any_element(),
				None if WindowsHomeTab => crate::icons::windows_home_icon(icon::SM),
				None => Icon::new(icon).size(icon::SM).text_color(if Active { p.accent } else { p.text_secondary }).into_any_element(),
			})
			.when(!Collapsed, |D| {
				D.child(
					div()
						.flex_1()
						.min_w_0()
						.overflow_hidden()
						.whitespace_nowrap()
						.text_ellipsis()
						.when(PathTitle.is_some(), |D| D.text_xs())
						.map(|D| match Hint.clone() {
							Some(h) => D.child(
								h_flex()
									.min_w_0()
									.gap_1()
									.child(div().min_w_0().flex_shrink_0().max_w(relative(0.7)).overflow_hidden().text_ellipsis().child(Shown.clone()))
									.child(div().min_w_0().overflow_hidden().text_ellipsis().text_color(p.text_tertiary).child(h)),
							),
							None => match DualParts.clone() {
								Some((L, r, RightActive)) => D.child(
									h_flex()
										.min_w_0()
										.flex_1()
										.gap_1()
										.child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().when(RightActive, |D| D.text_color(p.text_tertiary)).child(L))
										.child(div().flex_shrink_0().text_color(p.text_tertiary).child("|"))
										.child(div().min_w_0().flex_1().overflow_hidden().text_ellipsis().when(!RightActive, |D| D.text_color(p.text_tertiary)).child(r)),
								),
								None => D.child(Shown.clone()),
							},
						}),
				)
			})
			.when(!PopupsOpen && (pinned || TabDir.is_some()), |D| {
				D.tooltip(move |_, Cx| fw_ui::tooltip::text(tab_tip(location.path(), pinned, Custom.as_deref(), &Shown), Cx))
			})
			.when_some(TermDir.filter(|_| !Collapsed), |D, Dir| {
				D.child(
					div()
						.id(("vtab-term", I))
						.size(px(22.))
						.flex_shrink_0()
						.flex()
						.items_center()
						.justify_center()
						.rounded(theme::RADIUS_SM)
						.text_color(if Active { p.text_secondary } else { p.text_tertiary })
						.when(!Active, |D| D.invisible())
						.group_hover("vtab", |s| s.visible())
						.hover(|s| s.bg(p.pressed).text_color(p.text))
						.when(!PopupsOpen, |D| {
							D.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Terminalde aç"), Cx))
						})
						.child(Icon::new(L::SquareTerminal).size(icon::XS))
						.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
						.on_click(Cx.listener(move |_this, Ev: &ClickEvent, _, _| {
							let Dir = Dir.clone();
							crate::ctx_menu::open_terminal_on_click(Dir, &Ev.modifiers());
						})),
				)
			})
			.when(CloseButtons && !pinned && !Collapsed, |D| {
				D.child(
					div()
						.id(("vtab-close", I))
						.size(px(22.))
						.flex_shrink_0()
						.flex()
						.items_center()
						.justify_center()
						.rounded(theme::RADIUS_SM)
						.when(!Active, |D| D.invisible())
						.group_hover("vtab", |s| s.visible())
						.hover(|s| s.bg(p.pressed))
						.child(Icon::new(L::X).size(icon::XS))
						.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
						.on_click(Cx.listener(move |this, _, Window, Cx| {
							Cx.stop_propagation();
							this.close_tab(I, Window, Cx);
						})),
				)
			})
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(move |this, Ev: &MouseDownEvent, Window, Cx| {
					Cx.stop_propagation();
					this.tab_pressed(I, Ev.click_count, Window, Cx)
				}),
			)
			.on_mouse_down(
				MouseButton::Middle,
				Cx.listener(move |this, _: &MouseDownEvent, Window, Cx| this.close_tab(I, Window, Cx)),
			)
			.on_mouse_down(
				MouseButton::Right,
				Cx.listener(move |this, _: &MouseDownEvent, Window, Cx| this.tab_menu(I, Window, Cx)),
			)
			.on_drag_move::<ExternalPaths>(Cx.listener(move |this, Ev: &DragMoveEvent<ExternalPaths>, Window, Cx| {
				let Over = Ev.bounds.contains(&Ev.event.position);
				this.drag_over_tab(I, Over, Window, Cx);
			}))
			.on_drag(Drag, |D: &TabDrag, CursorOffset, Window, Cx| {
				TAB_DRAGGED.store(D.ix as isize, std::sync::atomic::Ordering::Relaxed);
				let Dark = Palette::for_window(Window).dark;
				let OwnerHwnd = crate::look::window::hwnd_of(Window);
				let OwnerHandle = Window.window_handle();
				let DisplayId = Window.display(Cx).map(|Disp| Disp.id());
				show_tab_drag_popup(D.clone(), CursorOffset, OwnerHwnd, OwnerHandle, DisplayId, Dark, Cx);
				Cx.new(|_| D.clone())
			})
			.drag_over::<TabDrag>(move |s, _, _, _| s.border_t_2().border_color(Accent))
			.on_drop(Cx.listener(move |this, D: &TabDrag, Window, Cx| {
				hide_tab_drag_popup(Cx);
				this.move_tab(D.ix, I, Window, Cx)
			}))
			.when_some(TabDir, |D, Dir| {
				D.drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(DropBg))
					.on_drag_move::<ExternalPaths>(crate::folder_view::drop_effect_over(Dir.clone()))
					.on_drop(move |Paths: &ExternalPaths, _, Cx| drop_files(Paths, Dir.clone(), Cx))
			})
			.into_any_element()

	}

	fn set_vertical_tabs_width(&mut self, w: f32, Cx: &mut Context<Self>) {

		let MaxW = (self.viewport_w - fw_core::previewpane::LIST_MIN_W).clamp(VTAB_MIN_W, VTAB_MAX_W);
		let w = w.clamp(VTAB_MIN_W, MaxW);
		let (Width, Collapsed) = {
			let s = Cx.global::<crate::settings::Settings>();
			(s.vertical_tabs_width, s.vertical_tabs_collapsed)
		};
		if !Collapsed && (Width - w).abs() < 0.5 {
			return;
		}
		Cx.update_global::<crate::settings::Settings, _>(|s, _| {
			s.vertical_tabs_collapsed = false;
			s.vertical_tabs_width = w;
		});
		self._width_save = Some(Cx.spawn(async move |_, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
			let _ = Cx.update(|Cx| {
				let Snapshot = Cx.global::<crate::settings::Settings>().clone();
				std::thread::spawn(move || Snapshot.save());
			});
		}));
		Cx.notify();

	}

	fn set_pane_width(&mut self, Sidebar: bool, w: f32, Cx: &mut Context<Self>) {

		let VtabW = {
			let s = Cx.global::<crate::settings::Settings>();
			if s.vertical_tabs && self.compact.is_none() { vertical_tabs_layout(s.vertical_tabs_width, s.vertical_tabs_collapsed, self.viewport_w).0 } else { 0. }
		};
		if Sidebar {
			let Rail = if self.sidebar_rail { w < 120.0f32 + 30. } else { w < 120.0f32 };
			let Rail = Rail || (self.sidebar_rail && !wide_sidebar_fits(self.viewport_w, VtabW));
			if Rail != self.sidebar_rail {
				self.sidebar_rail = Rail;
				if self.picker.is_none() {
					Cx.update_global::<crate::settings::Settings, _>(|s, _| s.sidebar_rail = Rail);
				} else {
					crate::settings::update(Cx, |s| s.picker_sidebar_rail = Rail);
				}
				Cx.notify();
			}
			if Rail {
				return;
			}
		}
		let w = if Sidebar {
			w.clamp(SIDEBAR_MIN, sidebar_drag_max(self.viewport_w - VtabW))
		} else {
			let Side = if !self.sidebar_open { 0. } else if self.sidebar_rail { RAIL_W } else { self.sidebar_w };
			w.clamp(PREVIEW_MIN, preview_drag_max(self.floating_preview_row, self.viewport_w, Side))
		};
		let Cur = if Sidebar { &mut self.sidebar_w } else { &mut self.preview_w };
		if (*Cur - w).abs() < 0.5 {
			return;
		}
		*Cur = w;
		let ExplorerWidth = self.sidebar_width_explorer_mode;
		Cx.update_global::<crate::settings::Settings, _>(|s, _| {
			if Sidebar {
				if ExplorerWidth {
					s.explorer_sidebar_width = Some(w);
				} else {
					s.sidebar_width = w;
				}
			} else {
				s.preview_width = w;
			}
		});
		self._width_save = Some(Cx.spawn(async move |_, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
			let _ = Cx.update(|Cx| {
				let Snapshot = Cx.global::<crate::settings::Settings>().clone();
				std::thread::spawn(move || Snapshot.save());
			});
		}));
		Cx.notify();

	}

	fn current_pins(&self, Cx: &App) -> Vec<PathBuf> {
		Cx.global::<crate::settings::Settings>()
			.pinned
			.clone()
			.unwrap_or_else(|| self.places.read(Cx).pinned.iter().map(|F| F.path.clone()).collect())
	}

	fn move_sidebar_pin(&mut self, From: Option<&Path>, To: Option<&Path>, Cx: &mut Context<Self>) {

		let List = self.current_pins(Cx);
		let settings = Cx.global::<crate::settings::Settings>();
		let Bin = settings.sidebar_recycle_place == crate::settings::SidebarRecyclePlace::Pinned
			&& !settings.sidebar_hidden.iter().any(|s| s == "recycle");
		let Some((List, Position)) = reordered_sidebar_pins(&List, Bin, settings.recycle_pin_position, From, To) else { return };
		crate::settings::update(Cx, |s| {
			s.pinned = Some(List);
			if Bin { s.recycle_pin_position = Position; }
		});
		self.places.update(Cx, |p, Cx| p.refresh(Cx));

	}

	fn confirm_unpin(
		&mut self,
		path: PathBuf,
		Title: String,
		Window: &mut Window,
		Cx: &mut Context<Self>,
	) {

		let Me = Cx.entity().downgrade();
		let Message = format!("{Title}\n\n{}", t!("Bu öğeyi sabitlenenlerden kaldırmak istiyor musunuz?"));
		crate::prompt::show(
			t!("Emin misiniz?"),
			Some(Message),
			None,
			vec![
				crate::prompt::Button::new(
					t!("Tamam"),
					crate::prompt::Kind::Primary,
					move |_, _, Cx| {
						let _ = Me.update(Cx, |ws, Cx| ws.set_pinned(path.clone(), false, Cx));
						Ok(())
					},
				),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	fn hd_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon};
		let Top = Cx.global::<crate::settings::Settings>().hd_pinned_top;
		let Me = Cx.entity().downgrade();
		let Items = vec![
			Item::action(t!("Aç"), MenuIcon::Lucide(L::SquareArrowOutUpRight), {
				let Me = Me.clone();
				move |w: &mut Window, Cx: &mut App| {
					let _ = Me.update(Cx, |ws, Cx| ws.navigate(Location::Downloads, w, Cx));
				}
			}),
			Item::action(t!("Ayrı pencerede aç"), MenuIcon::Lucide(L::PictureInPicture2), |_: &mut Window, Cx: &mut App| crate::downloads_view::open_window(Cx)),
			Item::action(t!("Yeni sekmede aç"), MenuIcon::Lucide(L::SquarePlus), {
				let Me = Me.clone();
				move |w: &mut Window, Cx: &mut App| {
					let _ = Me.update(Cx, |ws, Cx| ws.open_tab_as_set(Location::Downloads, false, w, Cx));
				}
			}),
			Item::Separator,
			if Top {
				Item::action(t!("Kenar çubuğundan kaldır"), MenuIcon::Lucide(L::PinOff), |_, Cx: &mut App| crate::settings::update(Cx, |s| s.hd_pinned_top = false))
			} else {
				Item::action(t!("Kenar çubuğuna sabitle"), MenuIcon::Lucide(L::Pin), |_, Cx: &mut App| crate::settings::update(Cx, |s| s.hd_pinned_top = true))
			},
		];
		crate::fluent_menu::show_context(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}

	fn recycle_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon};
		let pinned = Cx.global::<crate::settings::Settings>().sidebar_recycle_place == crate::settings::SidebarRecyclePlace::Pinned;
		let Me = Cx.entity().downgrade();
		let Items = vec![
			Item::action(t!("Aç"), MenuIcon::Lucide(L::SquareArrowOutUpRight), {
				let Me = Me.clone();
				move |w: &mut Window, Cx: &mut App| {
					let _ = Me.update(Cx, |ws, Cx| ws.navigate(Location::RecycleBin, w, Cx));
				}
			}),
			if pinned {
				Item::action(t!("Kenar çubuğundan kaldır"), MenuIcon::Lucide(L::PinOff), |_, Cx: &mut App| {
					crate::settings::update(Cx, |s| s.sidebar_recycle_place = crate::settings::SidebarRecyclePlace::Bottom);
				})
			} else {
				Item::action(t!("Kenar çubuğuna sabitle"), MenuIcon::Lucide(L::Pin), |_, Cx: &mut App| {
					crate::settings::update(Cx, |s| s.sidebar_recycle_place = crate::settings::SidebarRecyclePlace::Pinned);
				})
			},
			Item::Separator,
			Item::action(t!("Son silineni geri yükle"), MenuIcon::Lucide(L::Undo2), |_, Cx: &mut App| {
				Cx.spawn(async move |Cx| {
					let restored = Cx
						.background_spawn(async {
							fw_win::shell::ensure_com();
							let last = fw_win::recycle::latest_item();
							match last {
								Ok(Some(it)) => match fw_win::recycle::restore(std::slice::from_ref(&it)) {
									Ok(_) => true,
									Err(e) => {
										log::warn!("recycle bin: restore the last item: {e:#}");
										false
									}
								},
								Ok(None) => false,
								Err(e) => {
									log::warn!("recycle bin: list: {e:#}");
									false
								}
							}
						})
						.await;
					if restored {
						let _ = Cx.update(|Cx| reload_bins(Cx));
					}
				})
				.detach();
			}),
			Item::action(t!("Geri Dönüşüm Kutusunu boşalt"), MenuIcon::Lucide(L::Trash), |Window, Cx: &mut App| {
				crate::recycle_view::confirm_empty(Window, Cx, |Cx| {
					Cx.spawn(async move |Cx| {
						Cx.background_spawn(async {
							fw_win::shell::ensure_com();
							if let Err(e) = fw_win::recycle::empty(false) {
								log::warn!("recycle bin: empty: {e:#}");
							}
						})
						.await;
						let _ = Cx.update(|Cx| reload_bins(Cx));
					})
					.detach();
				});
			}),
		];
		crate::fluent_menu::show_context(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}

	fn sidebar_menu(&mut self, path: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		#[cfg(windows)]
		let Shift = unsafe {
			windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0 as i32) < 0
		};
		#[cfg(not(windows))]
		let Shift = false;
		self.sidebar_menu_at(path, Shift, Window.mouse_position(), Window, Cx);

	}

	fn network_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon};
		use fw_win::network::{NetCmd, run_net_command};
		let Me = Cx.entity().downgrade();
		let Net = Location::Shell { parsing: fw_win::shellfolder::NETWORK.to_string(), name: t!("Ağ").to_string() };
		let Go = |F: fn(&mut Workspace, Location, &mut Window, &mut Context<Workspace>), Loc: Location| {
			let Me = Me.clone();
			move |w: &mut Window, Cx: &mut App| {
				let Loc = Loc.clone();
				let _ = Me.update(Cx, |Ws, Cx| F(Ws, Loc, w, Cx));
			}
		};
		let Cmd = |Label: &'static str, icon: L, c: NetCmd| Item::action(Label, MenuIcon::Lucide(icon), move |_, _| run_net_command(c));
		let Shortcuts = self.places.read(Cx).network.clone();
		let Pins = self.current_pins(Cx);
		let Ftp: Vec<Item> = crate::network_menu::ftp_connections(&Shortcuts, &Pins)
			.into_iter()
			.map(|(Name, Url)| Item::action(Name, MenuIcon::Lucide(L::Server), Go(|Ws, L, w, Cx| Ws.navigate(L, w, Cx), Location::Path(Url))))
			.collect();
		let Ftp = if Ftp.is_empty() { vec![Item::action(t!("FTP bağlantısı yok"), MenuIcon::Lucide(L::Server), |_, _| {}).enabled(false)] } else { Ftp };
		let Items = vec![
			Item::action(t!("Aç"), MenuIcon::Lucide(L::SquareArrowOutUpRight), Go(|Ws, L, w, Cx| Ws.navigate(L, w, Cx), Net.clone())),
			Item::action(t!("Yeni sekmede aç"), MenuIcon::Lucide(L::SquarePlus), Go(|Ws, L, w, Cx| Ws.open_tab_as_set(L, false, w, Cx), Net)),
			Item::Separator,
			Cmd(t!("Özellikler (Ağ ve Paylaşım Merkezi)"), L::Wrench, NetCmd::SharingCenter),
			Cmd(t!("Ağ bağlantıları (bağdaştırıcılar)"), L::Network, NetCmd::Adapters),
			Cmd(t!("Windows ağ ayarları"), L::Settings, NetCmd::Settings),
			Cmd(t!("Gelişmiş paylaşım ayarları"), L::Share2, NetCmd::AdvancedSharing),
			Item::Separator,
			Item::action(t!("Ağ sürücüsüne bağlan…"), MenuIcon::Lucide(L::HardDrive), |w, _| {
				let owner = Self::hwnd(w).unwrap_or(0);
				std::thread::spawn(move || fw_win::network::map_drive_dialog(owner));
			}),
			Item::action(t!("Ağ sürücüsü bağlantısını kes…"), MenuIcon::Lucide(L::HardDrive), |w, _| {
				let owner = Self::hwnd(w).unwrap_or(0);
				std::thread::spawn(move || fw_win::network::disconnect_drive_dialog(owner));
			}),
			Item::Separator,
			Cmd(t!("FTP ayarları"), L::Server, NetCmd::AddLocation),
			Item::sub(t!("FTP bağlantıları"), MenuIcon::Lucide(L::Globe), Ftp),
		];
		let At = Window.mouse_position();
		crate::fluent_menu::show(Menu { quick: Vec::new(), items: Items }, At, Window, Cx);

	}

	fn home_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon};
		let Me = Cx.entity().downgrade();
		let Other = Me.clone();
		let ShellOpen = |What: &'static str| {
			move |_: &mut Window, _: &mut App| fw_win::sta::run(move |_| {
				if let Err(E) = fw_win::shell::open(Path::new(What)) {
					log::warn!("cannot open {What}: {E:#}");
				}
			})
		};
		let mut Items = vec![
			Item::action(t!("Aç"), MenuIcon::Lucide(L::SquareArrowOutUpRight), move |w, Cx| {
				let _ = Me.update(Cx, |ws, Cx| ws.navigate(Location::Home, w, Cx));
			}),
			Item::action(t!("Yeni sekmede aç"), MenuIcon::Lucide(L::SquarePlus), move |w, Cx| {
				let _ = Other.update(Cx, |ws, Cx| ws.open_tab_as_set(Location::Home, false, w, Cx));
			}),
		];
		#[cfg(windows)]
		Items.extend([
			Item::Separator,
			Item::action(t!("Ağ sürücüsüne bağlan…"), MenuIcon::Lucide(L::Network), |w, _| {
				let Owner = Self::hwnd(w).unwrap_or(0);
				std::thread::spawn(move || fw_win::network::map_drive_dialog(Owner));
			}),
			Item::action(t!("Ağ sürücüsü bağlantısını kes…"), MenuIcon::Lucide(L::Network), |w, _| {
				let Owner = Self::hwnd(w).unwrap_or(0);
				std::thread::spawn(move || fw_win::network::disconnect_drive_dialog(Owner));
			}),
			Item::Separator,
			Item::action(t!("Bilgisayarı yönet"), MenuIcon::Lucide(L::Wrench), ShellOpen("compmgmt.msc")),
			Item::action(t!("Özellikler"), MenuIcon::Lucide(L::Info), ShellOpen("ms-settings:about")),
		]);
		crate::fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}

	fn sidebar_menu_at(&mut self, path: PathBuf, Classic: bool, At: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon, Sub};
		let Classic = Classic || Cx.global::<crate::settings::Settings>().menu.always_classic;
		if Classic {

			let row = |Id: u32, Label: &str| fw_win::ctxmenu::ExtraItem { id: Id, label: Label.to_string(), enabled: true };
			let Extra = if crate::ctx_menu::can_open_terminal(&path) {
				let (Open, Admin) = crate::ctx_menu::terminal_labels();
				vec![row(1u32, Open), row(2u32, Admin)]
			} else {
				Vec::new()
			};
			let P2 = path.clone();
			fw_win::sta::run(move |Owner| {
				#[cfg(windows)]
				let Pos = {
					let mut Pt = windows::Win32::Foundation::POINT::default();
					unsafe {
						let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut Pt);
					}
					(Pt.x, Pt.y)
				};
				#[cfg(not(windows))]
				let Pos = (0, 0);
				match fw_win::ctxmenu::show_for_one(Owner, &P2, Pos, true, &Extra) {
					Ok(fw_win::ctxmenu::MenuOutcome::Custom(1u32)) => crate::ctx_menu::open_terminal(P2.clone()),
					Ok(fw_win::ctxmenu::MenuOutcome::Custom(2u32)) => crate::ctx_menu::open_terminal_admin(P2.clone()),
					Ok(_) => {}
					Err(E) => log::warn!("sidebar menu: {E:#}"),
				}
			});
			return;
		}
		let Me = Cx.entity().downgrade();
		let IsPinned = self.current_pins(Cx).contains(&path);
		let Root = path.parent().is_none();
		let With = |F: fn(&mut Workspace, PathBuf, &mut Window, &mut Context<Workspace>)| {
			let (Me, path) = (Me.clone(), path.clone());
			move |w: &mut Window, Cx: &mut App| {
				let p = path.clone();
				let _ = Me.update(Cx, |Ws, Cx| F(Ws, p, w, Cx));
			}
		};
		let mut Items = vec![
			Item::action(t!("Aç"), MenuIcon::Lucide(L::SquareArrowOutUpRight), With(|Ws, p, w, Cx| Ws.navigate(Location::Path(p), w, Cx))),
			Item::action(t!("Yeni sekmede aç"), MenuIcon::Lucide(L::SquarePlus), With(|Ws, p, w, Cx| Ws.open_tab_as_set(Location::Path(p), false, w, Cx))),
			Item::action(t!("Yeni pencerede aç"), MenuIcon::Lucide(L::AppWindow), With(|_, p, w, Cx| {
				let mut b = w.bounds();
				b.origin.x += px(36.);
				b.origin.y += px(36.);
				Cx.defer(move |Cx| {
					crate::open_main_window_in_front_at(Some(Location::Path(p)), Some(WindowBounds::Windowed(b)), Cx);
				});
			})),
			Item::Separator,
			if IsPinned {
				Item::action(t!("Kenar çubuğundan kaldır"), MenuIcon::Lucide(L::PinOff), With(|Ws, p, _, Cx| Ws.set_pinned(p, false, Cx)))
			} else {
				Item::action(t!("Kenar çubuğuna sabitle"), MenuIcon::Lucide(L::Pin), With(|Ws, p, _, Cx| Ws.set_pinned(p, true, Cx)))
			},
		];
		if IsPinned {
			Items.push(Item::action(t!("Kenar çubuğundaki adı…"), MenuIcon::Lucide(L::PencilLine), With(|Ws, p, w, Cx| {
				let Own = Ws.places.read(Cx).pinned.iter().find(|F| F.path == p).map_or_else(|| fw_core::history::pin_name(&p), |F| crate::places::pin_title(F, &[]));
				name_pin(p, Own, w, Cx)
			})));
		}
		if Cx.global::<crate::settings::Settings>().sidebar_recent > 0 && crate::folder_history::is_listed(&path) {
			Items.push(Item::action(t!("Son klasörlerden kaldır"), MenuIcon::Lucide(L::ListX), With(|_, p, _, Cx| {
				crate::folder_history::forget(Some(&p));
				Cx.notify();
			})));
			Items.push(Item::action(t!("Klasör geçmişine alma"), MenuIcon::Lucide(L::EyeOff), With(|_, p, _, Cx| {
				crate::settings::update(Cx, |s| crate::folder_history::leave_out(&mut s.history_excluded, &p));
			})));
		}
		if !Root {
			let Listed = Cx.global::<crate::settings::Settings>().drive_places.contains(&path);
			let Label = if Listed { t!("Sürücüler bölümünden kaldır") } else { t!("Sürücüler bölümüne ekle") };
			Items.push(Item::action(Label, MenuIcon::Lucide(L::HardDrive), With(|_, p, _, Cx| crate::places::toggle_drive_place(p, Cx))));
			if Listed {
				let Now = crate::places::drive_place_icon(&path, Cx);
				let Choices: Vec<Item> = crate::places::DRIVE_PLACE_ICONS
					.iter()
					.map(|&(Key, icon, Name)| {
						let p = path.clone();
						let Chosen = Now.map_or(Key == "folder", |n| n == icon);
						Item::action(crate::i18n::t(Name), MenuIcon::Lucide(icon), move |_, Cx| crate::places::set_drive_place_icon(p.clone(), Key, Cx)).checked(Chosen)
					})
					.collect();
				Items.push(Item::sub(t!("Simge"), MenuIcon::Lucide(Now.unwrap_or(L::Folder)), Choices));
			}
		}
		if !Root {
			Items.extend(crate::sidebar_groups::menu_items(&path, Cx));
		}
		if !Root && Cx.global::<crate::settings::Settings>().menu.tags && !Cx.global::<crate::tags::Tags>().0.defs.is_empty() {
			Items.push(Item::sub(t!("Etiketler"), MenuIcon::Lucide(L::Tag), crate::tags::menu_items(std::slice::from_ref(&path), Cx)));
			if Cx.global::<crate::tags::Tags>().0.any_tagged(std::slice::from_ref(&path)) {
				let p = path.clone();
				Items.push(Item::action(t!("Tüm etiketleri kaldır"), MenuIcon::Lucide(L::Tag), move |_, Cx| {
					crate::tags::update(Cx, |t| t.clear(std::slice::from_ref(&p)));
				}));
			}
		}
		Items.extend([
			Item::action(t!("Yolu kopyala"), MenuIcon::Lucide(L::ClipboardCopy), With(|_, p, _, Cx| {
				Cx.write_to_clipboard(ClipboardItem::new_string(p.display().to_string()))
			})),
		]);
		#[cfg(target_os = "linux")]
		if fw_win::gvfs::mount_label(&path).is_some() {
			Items.push(Item::action(t!("Disconnect"), MenuIcon::Lucide(L::Eject), With(|Ws, p, w, Cx| Ws.disconnect_network_place(p, w, Cx))));
		}
		if crate::ctx_menu::can_open_terminal(&path) {
			Items.extend(crate::ctx_menu::terminal_rows(&path));
		}
		if let Some(Letter) = self.ejectable_drive(&path, Cx) {
			let Me = Me.clone();
			Items.push(Item::action(t!("Güvenle çıkar"), MenuIcon::Lucide(L::Eject), move |w, Cx| {
				let _ = Me.update(Cx, |Ws, Cx| Ws.eject_drive(Letter, w, Cx));
			}));
		}
		if path.parent().is_none() && !fw_win::localized::is_network(&path) {
			Items.push(Item::action(t!("Disk kullanımını göster"), MenuIcon::Lucide(L::ChartPie), With(|Ws, p, w, Cx| Ws.open_tab_beside(Location::DiskUsage(p), None, true, w, Cx))));
		}
		if path.parent().is_none() {
			Items.push(Item::action(t!("Ağ sürücüsüne bağlan…"), MenuIcon::Lucide(L::Network), With(|_, _, w, _| {
				let Owner = Self::hwnd(w).unwrap_or(0);
				std::thread::spawn(move || fw_win::network::map_drive_dialog(Owner));
			})));
			if fw_win::localized::is_network(&path) {
				Items.push(Item::action(t!("Ağ sürücüsü bağlantısını kes…"), MenuIcon::Lucide(L::Network), With(|_, _, w, _| {
					let Owner = Self::hwnd(w).unwrap_or(0);
					std::thread::spawn(move || fw_win::network::disconnect_drive_dialog(Owner));
				})));
			}
		}
		if Cx.global::<crate::settings::Settings>().show_flatten && path.parent().is_some() {
			Items.push(Item::action(
				t!("Klasörü düzleştir"),
				MenuIcon::Lucide(L::FolderTree),
				With(|Ws, p, w, Cx| {
					let View = Ws.active_view();
					View.update(Cx, |v, Cx| v.flatten_folder(p, w, Cx));
				}),
			));
		}
		if let Some(Tree) = self.side_tree.view().filter(|t| t.read(Cx).any_open()) {
			Items.push(Item::action(t!("Tüm klasörleri daralt"), MenuIcon::Lucide(L::ChevronsDownUp), move |_, Cx| {
				Tree.update(Cx, |t, Cx| t.collapse_all(Cx));
			}));
		}
		Items.extend([
			Item::action(t!("Özellikler"), MenuIcon::Lucide(L::Wrench), With(|Ws, p, _, Cx| {
				crate::properties_view::open(vec![p], Ws.images.clone(), Cx);
			}))
			.hint(crate::keymap_editor::menu_keys("Alt+Enter", Cx)),
		]);
		if !cfg!(target_os = "linux") && !fw_win::ftp::is_remote(&path) && crate::archive_view::split_inside(&path).is_none() {
			Items.push(Item::action(t!("Windows özellikleri…"), MenuIcon::Lucide(L::ExternalLink), With(|_, p, _, _| {
				std::thread::spawn(move || {
					if let Err(E) = fw_win::shell::properties(&p) {
						log::warn!("Windows properties of {}: {E:#}", p.display());
					}
				});
			})));
		}
		Items.extend([
			Item::Separator,
			Item::Sub { hint: None, mnemonic: None, label: t!("Diğer seçenekleri göster").into(), icon: MenuIcon::Lucide(L::Ellipsis), items: Sub::Pending { key: "more", fallback: None }, click: None },
		]);
		if self.places.read(Cx).cloud.iter().any(|c| c.path == path) {
			let At = Items.len() - 2;
			let Key = path.to_string_lossy().into_owned();
			Items.insert(
				At,
				Item::action(t!("Bu konumu gizle"), MenuIcon::Lucide(L::EyeOff), move |_, Cx| {
					let Key = Key.clone();
					crate::settings::update(Cx, move |s| {
						if !s.hidden_places.iter().any(|h| h.eq_ignore_ascii_case(&Key)) {
							s.hidden_places.push(Key);
						}
					})
				}),
			);
		}
		if let Some(Letter) = crate::settings_view::drive_letter(&path) {
			let At = Items.len() - 2;
			Items.insert(
				At,
				Item::action(t!("Bu sürücüyü gizle"), MenuIcon::Lucide(L::EyeOff), move |_, Cx| crate::settings::update(Cx, move |s| crate::settings_view::set_drive_hidden(s, Letter, true))),
			);
			let Key = path.to_string_lossy().into_owned();
			Items.insert(
				At + 1,
				Item::action(t!("Yalnızca kenar çubuğunda gizle"), MenuIcon::Lucide(L::PanelLeftClose), move |_, Cx| {
					let Key = Key.clone();
					crate::settings::update(Cx, move |s| {
						if !s.hidden_places.iter().any(|h| h.eq_ignore_ascii_case(&Key)) {
							s.hidden_places.push(Key);
						}
					})
				}),
			);
		}
		let quick = {
			use crate::fluent_menu::Quick;
			let Clip = |Kind: fw_win::fileops::Transfer| {
				let p = path.clone();
				move |_: &mut Window, _: &mut App| {
					let p = p.clone();
					fw_win::sta::run(move |Owner| {
						if let Err(E) = fw_win::clipboard::set_files(Owner, &[p], Kind) {
							log::warn!("clipboard: {E:#}");
						}
					});
				}
			};
			let mut quick = vec![
				Quick::new(L::Scissors, t!("Kes  (Ctrl+X)"), !Root, Clip(fw_win::fileops::Transfer::Move)),
				Quick::new(L::Copy, t!("Kopyala  (Ctrl+C)"), true, Clip(fw_win::fileops::Transfer::Copy)),
				Quick::new(L::ClipboardPaste, t!("Yapıştır  (Ctrl+V)"), fw_win::clipboard::can_paste(), With(|Ws, p, w, Cx| {
					Ws.active_tab().clone().update(Cx, |v, Cx| v.paste_to(p, w, Cx))
				})),
				Quick::new(L::TextCursorInput, t!("Yeniden adlandır  (F2)"), !Root, With(|Ws, p, w, Cx| Ws.rename_place(p, w, Cx))),
				Quick::new(
					L::Share2,
					t!("Paylaş"),
					!Root,
					With(|_, p, w, Cx| {
						crate::share::open(crate::look::window::hwnd_of(w), vec![p], Cx);
					}),
				),
				Quick::new(L::Trash, t!("Sil  (Del)"), !Root, With(|Ws, p, w, Cx| {
					Ws.active_tab().clone().update(Cx, |v, Cx| v.delete_paths(vec![p], false, w, Cx))
				})),
				Quick::new(
					L::Wrench,
					t!("Özellikler  (Alt+Enter)"),
					true,
					With(|Ws, p, _, Cx| {
						crate::properties_view::open(vec![p], Ws.images.clone(), Cx)
					}),
				),
			];
			if cfg!(target_os = "linux") {
				quick.retain(|Q| Q.icon != L::Share2);
			}
			quick
		};
		crate::ctx_menu::own_access_keys(&mut Items);
		let menu = if Cx.global::<crate::settings::Settings>().windows_file_explorer_theme {
			crate::fluent_menu::show_context_original_icons(Menu { quick, items: Items }, At, Window, Cx)
		} else {
			crate::fluent_menu::show(Menu { quick, items: Items }, At, Window, Cx)
		};
		let View = self.active_tab().downgrade();
		crate::ctx_menu::load_shell_more(menu.downgrade(), fw_win::ctxmenu::ShellTarget::One(path), View, Cx);

	}

	fn rename_place(&mut self, path: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		let Remote = fw_win::ftp::is_remote(&path);
		let Some(Old) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { return };
		let Me = Cx.entity().downgrade();
		crate::prompt::show(
			t!("Yeniden adlandır"),
			None,
			Some((Old.clone(), String::new())),
			vec![
				crate::prompt::Button::new(t!("Yeniden adlandır"), crate::prompt::Kind::Primary, move |text, _, Cx| {
					let name = text.unwrap_or_default().trim().to_string();
					let name = if Cx.global::<crate::settings::Settings>().fix_name_characters { fw_core::rename::tidy_name(&name) } else { name };
					const INVALID: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
					if name.is_empty() || name.contains(INVALID) || name.ends_with('.') {
						return Err(t!("Dosya adı şu karakterleri içeremez: \\ / : * ? \" < > | ve nokta ile bitemez.").to_string());
					}
					if name == Old {
						return Ok(());
					}
					let to = path.with_file_name(&name);
					let case_only = name.to_lowercase() == Old.to_lowercase();
					if !case_only && std::fs::symlink_metadata(&to).is_ok() {
						return Err(t!("Bu adda bir öğe zaten var. Başka bir ad deneyin.").to_string());
					}
					let (from, Me) = (path.clone(), Me.clone());
					let done = Cx.background_spawn({
						let (from, name) = (from.clone(), name.clone());
						async move {
							if Remote {
								fw_win::remote::rename(&from.to_string_lossy(), &name).map(|()| true).map_err(Into::into)
							} else {
								fw_win::fileops::rename(&from, &name)
							}
						}
					});
					Cx.spawn(async move |Cx| match done.await {
						Ok(true) => {
							let _ = Cx.update(|Cx| {
								if !Remote {
									crate::undo::push(crate::undo::UndoOp::Renamed { from: from.clone(), to: to.clone() });
								}
								crate::tags::update(Cx, |t| t.moved(&from, &to));
								let _ = Me.update(Cx, |ws, Cx| ws.place_renamed(&from, &to, Cx));
							});
						}
						Ok(false) => {}
						Err(e) => log::warn!("rename: {e:#}"),
					})
					.detach();
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	fn place_renamed(&mut self, From: &std::path::Path, To: &std::path::Path, Cx: &mut Context<Self>) {

		let Pins = self.current_pins(Cx);
		if let Some(List) = crate::places::pins_after(&Pins, From, Some(To)) {
			crate::settings::update(Cx, |s| s.pinned = Some(List));
		}
		crate::sidebar_groups::follow(Cx, From, Some(To));
		crate::places::pin_names_follow(Cx, From, Some(To));
		self.places.update(Cx, |p, Cx| p.refresh(Cx));
		for t in &self.tabs {
			for v in std::iter::once(&t.left).chain(t.right.as_ref()) {
				let Moved = match v.read(Cx).location() {
					Location::Path(p) => p.strip_prefix(From).ok().map(|Rest| To.join(Rest)),
					_ => None,
				};
				if let Some(Now) = Moved {
					v.update(Cx, |v, Cx| v.navigate(Location::Path(Now), Cx));
				}
			}
		}

	}

	fn pin_dropped(&mut self, Paths: &ExternalPaths, Cx: &mut Context<Self>) {

		self.sidebar_ext_drag = false;
		let Raw = Paths.paths().to_vec();
		if Raw.is_empty() {
			return;
		}
		Cx.spawn(async move |This, Cx| {
			let Dirs = Cx.background_spawn(async move { filter_local_dirs(Raw) }).await;
			if Dirs.is_empty() {
				return;
			}
			let _ = This.update(Cx, |Ws, Cx| {
				let mut List = Ws.current_pins(Cx);
				for D in Dirs {
					if !List.contains(&D) {
						List.push(D);
					}
				}
				crate::settings::update(Cx, |s| s.pinned = Some(List));
				Ws.places.update(Cx, |p, Cx| p.refresh(Cx));
			});
		})
		.detach();

	}

	fn pin_insert_over(&mut self, row: &Path, Ev: &DragMoveEvent<ExternalPaths>, Cx: &mut Context<Self>) {

		let At = Ev.event.position;
		let mut Want = None;
		if Ev.bounds.contains(&At) && self.drag_has_dir(Ev, Cx) {
			Want = pin_insert_zone(f32::from(Ev.bounds.top()), f32::from(Ev.bounds.bottom()), f32::from(At.y)).map(|After| (row.to_path_buf(), After));
			if Want.is_some() {
				gpui_platform_windows::dnd_hint::set(gpui_platform_windows::dnd_hint::LINK);
			}
		}
		let Mine = self.pin_insert.as_ref().is_some_and(|(p, _)| p == row);
		if (Want.is_some() || Mine) && self.pin_insert != Want {
			self.pin_insert = Want;
			Cx.notify();
		}

	}

	fn drag_has_dir(&mut self, Ev: &DragMoveEvent<ExternalPaths>, Cx: &mut Context<Self>) -> bool {

		let Query = self.pin_drag_dirs.query(Ev.drag(Cx).paths());
		match Query {
			DragDirQuery::Known(Has) => Has,
			DragDirQuery::Pending => false,
			DragDirQuery::Start { serial: Serial, cancel: Cancel } => {
				let List = Ev.drag(Cx).paths().to_vec();
				Cx.spawn(async move |This, Cx| {
					let Has = Cx.background_spawn(async move { has_local_dir(&List, &Cancel) }).await;
					let _ = This.update(Cx, |Ws, Cx| {
						if Ws.pin_drag_dirs.finish(Serial, Has) {
							Cx.notify();
						}
					});
				})
				.detach();
				false
			}
		}

	}

	fn pin_dropped_at(&mut self, Paths: &ExternalPaths, At: &Path, After: bool, Cx: &mut Context<Self>) {

		self.sidebar_ext_drag = false;
		let Raw = Paths.paths().to_vec();
		if Raw.is_empty() {
			return;
		}
		let At = At.to_path_buf();
		Cx.spawn(async move |This, Cx| {
			let Dirs = Cx.background_spawn(async move { filter_local_dirs(Raw) }).await;
			if Dirs.is_empty() {
				return;
			}
			let _ = This.update(Cx, |Ws, Cx| {
				let List = Ws.current_pins(Cx);
				let Some(New) = pins_with_inserted(&List, &Dirs, &At, After) else { return };
				crate::settings::update(Cx, |s| s.pinned = Some(New));
				Ws.places.update(Cx, |p, Cx| p.refresh(Cx));
			});
		})
		.detach();

	}

	fn set_pinned(&mut self, path: PathBuf, Pin: bool, Cx: &mut Context<Self>) {

		let mut List = self.current_pins(Cx);
		if !Pin {
			List.retain(|p| *p != path);
			crate::settings::update(Cx, |s| s.pinned_names.retain(|(p, _)| *p != path));
		} else if !List.contains(&path) {
			List.push(path);
		}
		crate::settings::update(Cx, |s| s.pinned = Some(List));
		self.places.update(Cx, |p, Cx| p.refresh(Cx));

	}

	fn tab_released_outside(&mut self, Ev: &MouseUpEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		let (PopupHwnd, Snapped) = take_tab_drag_state(Cx);
		let Ix = TAB_DRAGGED.swap(-1, std::sync::atomic::Ordering::Relaxed);
		if Ix < 0 || Ev.button != MouseButton::Left || !Cx.has_active_drag() {
			if let Some(Snap) = Snapped {
				revert_snapped_tab(Snap, Cx);
			}
			if let Some(Hwnd) = PopupHwnd {
				Cx.spawn(async move |_, _| fw_win::dock::panel::hide(Hwnd)).detach();
			}
			return;
		}
		let Ix = Ix as usize;
		let v = Window.viewport_size();
		let Inside = Ev.position.x >= px(0.) && Ev.position.y >= px(0.) && Ev.position.x <= v.width && Ev.position.y <= v.height;
		let OnTop = if Inside {
			fw_win::dock::panel::cursor().map_or(0, |c| fw_win::window::root_window_at_screen_excluding(c.0, c.1, PopupHwnd.unwrap_or(0)))
		} else {
			0
		};
		let Elsewhere = Inside && {
			let Own = crate::look::window::hwnd_of(Window);
			let Me = Cx.entity();
			let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
			let Others: Vec<isize> = List
				.into_iter()
				.filter_map(|(Handle, Ws)| {
					Ws.upgrade().filter(|w| *w != Me && w.read(Cx).picker.is_none())?;
					Handle.update(Cx, |_, w, _| crate::look::window::hwnd_of(w)).ok()
				})
				.collect();
			tab_release_goes_elsewhere(Snapped.is_some(), OnTop, Own, &Others)
		};
		if (Inside && !Elsewhere) || Ix >= self.tabs.len() {
			if let Some(Snap) = Snapped {
				revert_snapped_tab(Snap, Cx);
			}
			if let Some(Hwnd) = PopupHwnd {
				Cx.spawn(async move |_, _| fw_win::dock::panel::hide(Hwnd)).detach();
			}
			return;
		}
		if Inside {
			Cx.stop_propagation();
		}
		Cx.stop_active_drag(Window);
		if let Some(Snap) = Snapped {
			if let Some(Hwnd) = PopupHwnd {
				Cx.spawn(async move |_, _| fw_win::dock::panel::hide(Hwnd)).detach();
			}
			if self.tabs.len() <= 1 {
				Self::hide_window(Window);
				self.save_session(Window, Cx);
				Self::release_preview_host(Window);
				Window.remove_window();
			} else {
				self.release_tab(Ix, Window, Cx);
			}
			let _ = Snap.handle.update(Cx, |_, w, _| w.activate_window());
			return;
		}
		let Own = crate::look::window::hwnd_of(Window);
		let Scale = Window.scale_factor().max(0.01);
		let (X, Y) = ((f32::from(Ev.position.x) * Scale).round() as i32, (f32::from(Ev.position.y) * Scale).round() as i32);
		Cx.spawn_in(Window, async move |This, Cx| {
			if let Some(Hwnd) = PopupHwnd {
				fw_win::dock::panel::hide(Hwnd);
			}
			let Some((Under, At)) = fw_win::window::root_window_at(Own, X, Y) else { return };
			let Under = if OnTop != 0 { OnTop } else { Under };
			if Under == Own {
				return;
			}
			let _ = This.update_in(Cx, |This, Window, Cx| {
				if Ix >= This.tabs.len() {
					return;
				}
				let Loc = This.tabs[Ix].left.read(Cx).location().clone();
				let Me = Cx.entity();
				let List = Cx.try_global::<OpenWorkspaces>().map(|G| G.0.clone()).unwrap_or_default();
				let Target = List.into_iter().find_map(|(Handle, Ws)| {
					let Ws = Ws.upgrade().filter(|w| *w != Me && w.read(Cx).picker.is_none())?;
					(Handle.update(Cx, |_, w, _| crate::look::window::hwnd_of(w)).ok()? == Under).then_some((Handle, Ws))
				});
				match Target {
					Some((Handle, Ws)) => {
						if This.tabs.len() <= 1 {
							Self::hide_window(Window);
							This.save_session(Window, Cx);
							Self::release_preview_host(Window);
							Window.remove_window();
						} else {
							This.release_tab(Ix, Window, Cx);
						}
						let _ = Handle.update(Cx, |_, w, Cx| {
							Ws.update(Cx, |t, Cx| t.open_tab(Loc, w, Cx));
							w.activate_window();
						});
					}
					None if This.tabs.len() >= 2 => {
						This.release_tab(Ix, Window, Cx);
						let mut B = Window.bounds();
						B.origin = point(px(At.0 as f32 / Scale - 60.), px(At.1 as f32 / Scale - 16.));
						Cx.defer(move |Cx| {
							crate::open_main_window_in_front_at(Some(Loc), Some(WindowBounds::Windowed(B)), Cx);
						});
					}
					None => {}
				}
			});
		})
		.detach();

	}

	fn release_tab(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		if let Some(t) = self.tabs.get_mut(Ix) {
			t.pinned = false;
		}
		self.close_tab(Ix, Window, Cx);

	}

	fn detach_tab(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.tabs.len() < 2 || Ix >= self.tabs.len() {
			return;
		}
		let Loc = self.tabs[Ix].left.read(Cx).location().clone();
		self.release_tab(Ix, Window, Cx);
		let mut B = Window.bounds();
		B.origin.x += px(48.);
		B.origin.y += px(48.);
		Cx.defer(move |Cx| {
			crate::open_main_window_in_front_at(Some(Loc), Some(WindowBounds::Windowed(B)), Cx);
		});

	}

	fn show_history_menu(&mut self, Back: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Tab = self.active_tab().clone();
		let Titles: Vec<String> = {
			let v = Tab.read(Cx);
			let It: Box<dyn Iterator<Item = &Location>> =
				if Back { Box::new(v.history.back_entries()) } else { Box::new(v.history.forward_entries()) };
			It.take(16)
				.map(|L| match L {
					Location::Path(p) => p.to_string_lossy().into_owned(),
					Location::DiskUsage(p) => crate::disk_usage::title(p),
					Other => crate::i18n::td(&Other.title()),
				})
				.collect()
		};
		if Titles.is_empty() {
			return;
		}
		use crate::fluent_menu::{Item, Menu, MenuIcon};
		let Weak = Tab.downgrade();
		let Items: Vec<Item> = Titles
			.into_iter()
			.enumerate()
			.map(|(I, t)| {
				let Weak = Weak.clone();
				Item::action(t, MenuIcon::Lucide(L::Folder), move |_, Cx| {
					let _ = Weak.update(Cx, |v, Cx| v.jump(Back, I + 1, Cx));
				})
			})
			.collect();
		crate::fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}

	fn nav_button(
		&self,
		Id: &'static str,
		icon: L,
		ButtonPx: f32,
		Enabled: bool,
		p: &Palette,
		Cx: &mut Context<Self>,
		F: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
	) -> AnyElement {

		#[cfg(target_os = "windows")]
		let WindowsNavIcon = Cx
			.global::<crate::settings::Settings>()
			.windows_file_explorer_theme
			.then(|| crate::icons::windows_theme_icon_glyph(icon))
			.flatten()
			.map(|Glyph| crate::icons::windows_theme_glyph(Glyph, icon::MD));
		#[cfg(not(target_os = "windows"))]
		let WindowsNavIcon = None;
		div()
			.id(Id)
			.role(Role::Button)
			.aria_label(accessible_name(tooltip_text(Id)))
			.tooltip(move |_, Cx| fw_ui::tooltip::label(tooltip_text(Id), Cx))
			.size(px(ButtonPx))
			.flex_shrink_0()
			.flex()
			.items_center()
			.justify_center()
			.rounded(theme::RADIUS_SM)
			.text_color(if Enabled { p.text } else { p.text_tertiary })
			.when(Enabled, |D| {
				D.hover(|s| s.bg(p.hover))
					.active(|s| s.bg(p.pressed))
					.on_click(Cx.listener(move |This, _, Window, Cx| F(This, Window, Cx)))
			})
			.child(WindowsNavIcon.unwrap_or_else(|| Icon::new(icon).size(icon::MD).into_any_element()))
			.into_any_element()

	}

	fn render_toolbar(&mut self, AvailableWidth: f32, p: &Palette, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement + use<> {

		let PopupsOpen = self.popups_open(Cx);
		let ExplorerLook = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let HasSettingsButton = Cx.global::<crate::settings::Settings>().toolbar_extra.iter().any(|K| K == "settings");
		let Chrome = toolbar_chrome(AvailableWidth, ExplorerLook, HasSettingsButton);
		let Tab = self.active_tab().read(Cx);
		let CanBack = Tab.can_back(Cx);
		let CanFwd = Tab.can_forward(Cx);
		let Loc = Tab.location().clone();
		let CanUp = Loc.parent().is_some();
		let Searching = self.search_mode;
		let ActiveQuery: Option<SharedString> = match &Loc {
			_ if Searching => None,
			Location::Search { query: Query, .. } => Some(Query.as_str().into()),
			_ => {
				let Text = self.search.read(Cx).value();
				(!Text.is_empty()).then_some(Text)
			}
		};

		let Suggestions = if self.search_mode { self.render_search_history(p, Cx) } else { self.render_suggestions(p, Cx) };
		let Field: AnyElement = if Searching {
			crate::text_menu::input(&self.search).appearance(false).clear_button(crate::t!("Temizle")).into_any_element()
		} else if self.editing_address {
			crate::text_menu::input(&self.address).appearance(false).into_any_element()
		} else {
			self.render_breadcrumb(&Loc, p, Window, Cx).into_any_element()
		};
		let Focused = self.editing_address || Searching;
		let Chip = ActiveQuery.map(|Q| {
			h_flex()
				.id("search-chip")
				.when(!Chrome.compact, |D| D.flex_shrink_0())
				.when(Chrome.compact, |D| D.flex_shrink(1.).min_w(px(44.)))
				.max_w(px(220.))
				.h(px(24.))
				.pl_2()
				.gap_1()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.bg(p.selection)
				.text_xs()
				.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Aramayı düzenle"), Cx))
				.child(Icon::new(L::Search).size(icon::XS).text_color(p.accent))
				.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Q))
				.child(
					div()
						.id("search-chip-x")
						.size(px(22.))
						.flex_shrink_0()
						.flex()
						.items_center()
						.justify_center()
						.rounded(theme::RADIUS_SM)
						.hover(|s| s.bg(p.hover))
						.child(Icon::new(L::X).size(px(11.)))
						.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
						.on_click(Cx.listener(|This, _, Window, Cx| This.exit_search(Window, Cx))),
				)
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_click(Cx.listener(|This, _, Window, Cx| This.enter_search(Window, Cx)))
		});
		let Modes = p.toggle_colors(p.text_secondary);
		let ModeBtn = |Id: &'static str, icon: L, On: bool, Tip: &'static str, Cx: &mut Context<Self>, F: fn(&mut Self, &mut Window, &mut Context<Self>)| {
			let icon = Icon::new(icon).size(toolbar::MODE_ICON).into_any_element();
			Modes.button(Id, button_name(Tip), On, true, Some(icon), Cx.listener(move |This, _, Window, Cx| F(This, Window, Cx)))
				.size(Chrome.mode_button_px)
				.flex_shrink_0()
				.when(!PopupsOpen, |D| D.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx)))
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
		};
		let Omnibar = h_flex()
			.id("omnibar")
			.on_mouse_down_out(Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
				if This.editing_address && !crate::fluent_menu::is_open(Cx) {
					This.finish_address_edit();
					This.focus_active(Window, Cx);
					Cx.notify();
				}
			}))
			.role(Role::Group)
			.aria_label(if Searching { accessible_name(t!("Ara  (Ctrl+F)")) } else { t!("Adres").into() })
			.when(!Searching, |D| D.aria_description(Loc.path().map(|p| p.display().to_string()).unwrap_or_else(|| crate::i18n::td(&Loc.title()).to_string())))
			.flex_1()
			.min_w(px(Chrome.omnibar_min_w_px))
			.h(px(if ExplorerLook { 40. } else { 36. }))
			.mx(px(Chrome.omnibar_margin_x_px))
			.pl(px(if Chrome.compact { 6. } else { 8. }))
			.pr_1()
			.gap_1()
			.items_center()
			.when(ExplorerLook, |D| D.rounded(theme::RADIUS))
			.when(!ExplorerLook, |D| D.rounded_full())
			.bg({
				let Base = p.address_bar_fill();
				if Cx.global::<crate::settings::Settings>().accent_address_bar { theme::wash(Base, p.accent, theme::accent_wash_amount(p)) } else { Base }
			})
			.border_1()
			.border_color(if Focused { p.accent } else { p.border })
			.relative()
			.when(crate::seasonal::on(Cx), |D| D.child(crate::seasonal::frost(if ExplorerLook { f32::from(theme::RADIUS) } else { 18. }, p.dark)))
			.capture_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
				if This.search_mode && Ev.keystroke.key == "escape" {
					This.exit_search(Window, Cx);
					Cx.stop_propagation();
					return;
				}
				if This.search_mode {
					This.search_history_key(Ev, Cx);
				} else {
					This.address_key(Ev, Window, Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &fw_ui::input::NextField, Window, Cx| This.accept_suggestion(Window, Cx)))
			.on_action(Cx.listener(|This, _: &fw_ui::input::PreviousField, Window, Cx| {
				if This.editing_address {
					This.cycle_focus(false, Window, Cx);
				} else {
					Cx.propagate();
				}
			}))
			.when(Searching && !Chrome.compact, |D| D.child(Icon::new(L::Search).size(icon::SM).text_color(p.text_secondary)))
			.child(div().flex_1().min_w_0().overflow_hidden().child(Field))
			.children(Suggestions)
			.children(Chip)
			.when(!Chrome.compact, |D| D.child(div().w(px(1.)).h(px(18.)).mx_1().bg(p.divider)))
			.when(Searching, |D| {
				D.child(ModeBtn("omni-scope", L::Network, self.search_everywhere, t!("Her yerde ara"), Cx, |This, _, Cx| {
					This.search_everywhere = !This.search_everywhere;
					if This.picker().is_some() {
						let On = This.search_everywhere;
						crate::settings::update(Cx, |s| s.picker_search_everywhere = On);
					}
					Cx.notify();
				}))
			})
			.when(!Chrome.compact, |D| {
				D.child(ModeBtn("omni-cmd", L::SquareChevronRight, self.palette.is_some(), t!("Komut paleti  (Ctrl+Shift+P)"), Cx, |This, Window, Cx| {
					This.toggle_command_palette(Window, Cx)
				}))
			})
			.when(!Chrome.compact || !Searching, |D| {
				D.child(ModeBtn("omni-search", L::Search, Searching, t!("Ara  (Ctrl+F)"), Cx, |This, Window, Cx| This.enter_search(Window, Cx)))
			})
			.on_click(Cx.listener(|This, _, Window, Cx| {
				if !This.editing_address && !This.search_mode {
					This.begin_address_edit(Window, Cx);
				}
			}));

		let NavPx = Chrome.nav_button_px;
		h_flex()
			.w_full()
			.min_w_0()
			.h(px(theme::address_row_h(ExplorerLook)))
			.when(ExplorerLook, |D| D.bg(p.address_bg))
			.px(px(Chrome.pad_x_px))
			.gap(px(Chrome.gap_px))
			.items_center()
			.child(
				div()
					.flex_shrink_0()
					.on_mouse_down(MouseButton::Right, Cx.listener(|This, _, Window, Cx| This.show_history_menu(true, Window, Cx)))
					.child(self.nav_button("back", L::ArrowLeft, NavPx, CanBack, p, Cx, |This, Window, Cx| This.nav_history(Window, Cx, |v, Cx| v.back(Cx)))),
			)
			.child(
				div()
					.flex_shrink_0()
					.on_mouse_down(MouseButton::Right, Cx.listener(|This, _, Window, Cx| This.show_history_menu(false, Window, Cx)))
					.child(self.nav_button("fwd", L::ArrowRight, NavPx, CanFwd, p, Cx, |This, Window, Cx| This.nav_history(Window, Cx, |v, Cx| v.forward(Cx)))),
			)
			.child(self.nav_button("up", L::ArrowUp, NavPx, CanUp, p, Cx, |This, Window, Cx| This.nav_history(Window, Cx, |v, Cx| v.up(Cx))))
			.child(self.nav_button("refresh", L::RotateCw, NavPx, true, p, Cx, |This, _, Cx| This.with_tab(Cx, |v, Cx| v.refresh(Cx))))
			.child(Omnibar)
			.child(crate::status_center::render_button(&self.ops, p, Cx))
			.when(HasSettingsButton, |D| {
				D.child(
					div()
						.flex_shrink_0()
						.on_mouse_down(
							MouseButton::Middle,
							Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| This.open_tab_as_set(Location::Settings, Ev.modifiers.shift, Window, Cx)),
						)
						.child(self.nav_button("settings", L::Settings, NavPx, true, p, Cx, |This, w, Cx| This.navigate(Location::Settings, w, Cx))),
				)
			})

	}

	fn enter_search(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.active_tab().read(Cx).location().cloud_address().is_some() {
			self.finish_address_edit();
			if self.filter_bar {
				self.filter_input.update(Cx, |s, Cx| s.focus(Window, Cx));
			} else {
				self.toggle_filter_bar(Window, Cx);
			}
			return;
		}
		self.search_mode = true;
		self.search_hist_sel = None;
		self.finish_address_edit();
		self.search_everywhere = matches!(self.active_tab().read(Cx).location(), Location::Search { root, .. } if root.as_os_str().is_empty())
			|| (self.picker().is_some() && Cx.global::<crate::settings::Settings>().picker_search_everywhere);
		self.clear_suggestions();
		self.search.update(Cx, |s, Cx| s.focus(Window, Cx));
		Cx.notify();

	}

	fn exit_search(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.search_mode = false;
		self.search_hist_sel = None;
		self.live_search = None;
		self.search.update(Cx, |s, Cx| s.set_value("", Window, Cx));
		if let Some(Tab) = self.tabs.get(self.active).map(|t| t.view().clone()) {
			Tab.update(Cx, |v, Cx| {
				if !v.query_by_filter {
					v.set_query(String::new(), Cx);
				}
				if let Location::Search { root: Root, .. } = v.location().clone() {
					v.navigate(if Root.as_os_str().is_empty() { Location::Home } else { Location::Path(Root) }, Cx);
				}
			});
		}
		self.focus_active(Window, Cx);
		Cx.notify();

	}

	pub(super) fn bar_border(&self, p: &Palette, WindowsTheme: bool) -> Hsla {
		if !WindowsTheme || p.dark || self.glass_shown || theme::light_explorer_uses_material() { p.divider } else { gpui::rgb(0xDDE2E6).into() }
	}

	fn render_commandbar(&mut self, p: &Palette, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		use crate::fluent_menu::{Item, Menu, MenuIcon};

		if matches!(self.active_tab().read(Cx).location(), Location::RecycleBin) {
			return self.render_bin_commandbar(p, Window, Cx);
		}

		let Tab = self.active_tab().read(Cx);
		let InFolder = Tab.location().path().is_some();
		let Sel = Tab.selected.len();
		let HasSel = Sel > 0 && Tab.location().cloud_address().is_none();
		let InArchive = Tab.location().path().is_some_and(|p| crate::archive_view::open_archive_by_name(p).is_some());
		let ArchivesSel = InArchive || HasSel
			&& Sel <= 200
			&& Cx.global::<crate::settings::Settings>().toolbar_extra.iter().any(|K| K == "extract")
			&& Tab.selection_paths().iter().all(|p| fw_archive::is_supported(p));
		let InShell = matches!(Tab.location(), Location::Shell { .. });
		let CanOrganize = can_sort_or_filter(Tab.location());
		let WritableSel = HasSel;
		let FerrySel = HasSel && InFolder && !InShell && !Tab.location().path().is_some_and(crate::archive_view::is_browsable_path_by_name);
		let RotatableSel = HasSel
			&& Sel <= 200
			&& Cx.global::<crate::settings::Settings>().toolbar_extra.iter().any(|K| K == "rotateleft" || K == "rotateright")
			&& Tab.selection_paths().iter().all(|p| fw_win::rotate::can_rotate(p) && !crate::archive_view::is_browsable_path_by_name(p));
		let PreviewOpen = self.preview_open && !self.preview_no_room;
		let WindowsTheme = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let CommandWidth = if WindowsTheme && self.viewport_w >= 1200. { toolbar::WIDE_COMMAND_WIDTH } else { toolbar::COMMAND_WIDTH };
		let SortLabel = (WindowsTheme && self.viewport_w >= 1200.).then(|| crate::i18n::tx("Sırala", "Sort"));
		let ViewLabel = (WindowsTheme && self.viewport_w >= 1200.).then(|| crate::i18n::tx("Görünüm", "View"));
		let FilterOn = self.filter_bar;
		let CanFilter = filter_button_enabled(FilterOn, Tab.location());
		let Cloud = Tab.location().cloud_address().is_some() && !Tab.loading && Tab.error.is_none();
		let RenamableSel = HasSel && !InShell || Cloud && Sel == 1;
		let TransferSel = HasSel || Cloud && Sel > 0;
		let PasteOk = if Cloud {
			crate::ops::cloud_clipboard() || fw_win::clipboard::has_files()
		} else {
			InFolder && crate::ops::cloud_clipboard() || (InFolder || InShell) && fw_win::clipboard::can_paste()
		};
		let IconPx = px(crate::toolbar_layout::icon_px(Cx.global::<crate::settings::Settings>().toolbar_icon_size));
		let WindowsIcons = WindowsTheme || Cx.global::<crate::settings::Settings>().toolbar_windows_icons;
		let ToolbarIcon = |icon: L| {
			#[cfg(target_os = "windows")]
			if WindowsIcons {
				if let Some(Glyph) = crate::icons::windows_theme_icon_glyph(icon) {
					return crate::icons::windows_theme_glyph(Glyph, IconPx);
				}
			}
			Icon::new(icon).size(IconPx).into_any_element()
		};
		let Looks = Cx.global::<crate::settings::Settings>().toolbar_look.clone();
		let Look = |Name: &str| crate::toolbar_layout::look_of(&Looks, Name);

		let AccentIcons = Cx.global::<crate::settings::Settings>().toolbar_accent_icons;
		let (HasGroups, AllFolded) = (Tab.has_groups(), Tab.all_groups_folded());

		let Cmd = |Id: &'static str, icon: L, Tip: &'static str, Enabled: bool, Look: crate::toolbar_layout::Look, Cx: &mut Context<Self>, Run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
			let Word = Look.word_shown(false).then(|| crate::i18n::t_tip(Tip).split("  ").next().unwrap_or_default().to_string());
			div()
				.id(Id)
				.role(Role::Button)
				.aria_label(accessible_name(&crate::i18n::t_tip(Tip)))
				.h(px(theme::command_button_px()))
				.when(Word.is_none(), |D| D.w(CommandWidth).justify_center())
				.when(Word.is_some(), |D| D.px_2().gap_1p5().text_sm())
				.flex_shrink_0()
				.flex()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.text_color(if Enabled { p.text } else { p.text_tertiary })
				.tooltip(move |_, Cx| crate::preview::clear_of_preview(fw_ui::tooltip::text(crate::i18n::t_tip(Tip), Cx), Cx))
				.when(Enabled, |D| {
					D.hover(|s| s.bg(p.hover))
						.active(|s| s.bg(p.pressed))
						.on_click(Cx.listener(move |This, _, Window, Cx| Run(This, Window, Cx)))
				})
				.when(Look.icon(), |D| D.child(div().flex().when(AccentIcons && Enabled, |D| D.text_color(p.accent)).child(ToolbarIcon(icon))))
				.children(Word.map(|w| div().whitespace_nowrap().child(w)))
		};
		let HiddenShown = self.active_tab().read(Cx).filter.show_hidden;
		let (CanUndo, CanRedo) = {
			let (U, r) = crate::undo::next_labels();
			(U.is_some(), r.is_some())
		};
		let (ExtShown, DualOn, ShelfOn) = (Cx.global::<crate::settings::Settings>().show_extensions, self.tabs[self.active].right.is_some(), self.shelf_open);
		let PopupsOpen = self.popups_open(Cx);
		let Toggles = p.toggle_colors(if AccentIcons { p.accent } else { p.text });
		let Rem = Window.rem_size();
		let Toggle = |Id: &'static str, icon: L, Tip: &'static str, Selected: bool, Enabled: bool, Look: crate::toolbar_layout::Look,
					  Cx: &mut Context<Self>, Run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
			let Name = button_name(Tip);
			let icon = Look.icon().then(|| ToolbarIcon(icon));
			let Button = Toggles.button(Id, Name, Selected, Enabled, icon, Cx.listener(move |This, _, Window, Cx| Run(This, Window, Cx)))
				.h(px(theme::command_button_px()))
				.when(!PopupsOpen, |D| D.tooltip(move |_, Cx| crate::preview::clear_of_preview(fw_ui::tooltip::label(Tip, Cx), Cx)));
			if Look.word_shown(false) {
				fw_ui::toggle::labelled(Button, Name, if Enabled { p.text } else { p.text_tertiary }, Rem)
			} else {
				Button.w(CommandWidth)
			}
		};
		let drop = |Id: &'static str, icon: L, Label: Option<&'static str>, Tip: &'static str, Enabled: bool, Look: crate::toolbar_layout::Look, Cx: &mut Context<Self>, Which: fn(&Self, &App) -> crate::ctx_menu::BarMenu| {
			let Label: Option<SharedString> = Look.word_shown(Label.is_some()).then(|| Label.map(SharedString::from).unwrap_or_else(|| crate::i18n::t(Tip).into()));
			let Spot = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
			let Reported = Spot.clone();
			h_flex()
				.id(Id)
				.relative()
				.role(Role::Button)
				.aria_label(accessible_name(crate::i18n::t(Tip)))
				.h(px(theme::command_button_px()))
				.px_2()
				.gap_1()
				.flex_shrink_0()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.text_sm()
				.text_color(if Enabled { p.text } else { p.text_tertiary })
				.when(!PopupsOpen, |D| D.tooltip(move |_, Cx| crate::preview::clear_of_preview(fw_ui::tooltip::label(crate::i18n::t(Tip), Cx), Cx)))
				.when(Look.icon(), |D| D.child(div().flex().when(AccentIcons && Enabled, |D| D.text_color(p.accent)).child(ToolbarIcon(icon))))
				.children(Label.map(|L| div().whitespace_nowrap().child(L)))
				.when(!(WindowsIcons && Id == "cb-more"), |D| D.child(div().text_color(p.text_secondary).child(ToolbarIcon(L::ChevronDown))))
				.when(Enabled, |D| {
					D.hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)).on_click(Cx.listener(move |This, _ev: &ClickEvent, Window, Cx| {
						let menu = Which(This, Cx);
						let Pos = bar_menu_pos(Spot.get(), WindowsTheme);
						This.active_tab().clone().update(Cx, |v, Cx| v.show_bar_menu(menu, Pos, Window, Cx));
					}))
				})
				.child(canvas(move |B, _, _| Reported.set(B), |_, _, _, _| ()).absolute().top_0().left_0().size_full())
		};
		let Sep = || div().w(px(1.)).h(px(20.)).mx_1().bg(p.divider);
		let (Hidden, Extras, Commands) = {
			let St = Cx.global::<crate::settings::Settings>();
			(St.toolbar_hidden.clone(), St.toolbar_extra.clone(), St.toolbar_commands.clone())
		};
		let On = |K: &str| !Hidden.iter().any(|h| h == K);
		let Extra = |K: &str| Extras.iter().any(|h| h == K);
		let mut InlineCommands = Vec::new();
		let mut MenuCommands = Vec::new();
		for (I, Command) in Commands.into_iter().enumerate() {
			let Picture = Command.icon_path()
				.and_then(|path| self.images.update(Cx, |Cache, Cx| Cache.shell_icon(&path, 32, Cx)));
			if Command.in_menu {
				let Label = Command.menu_label().to_owned();
				let icon = Picture.map_or(MenuIcon::Lucide(L::SquareTerminal), MenuIcon::Image);
				let View = self.active_tab().downgrade();
				MenuCommands.push(Item::action(Label, icon, move |Window, Cx| {
					if let Some(View) = View.upgrade() {
						let View = View.read(Cx);
						crate::quick_commands::run(Command.clone(), View.current_dir(), View.selection_paths(), Window, Cx);
					}
				}));
			} else {
				InlineCommands.push((I, Command, Picture));
			}
		}
		let LayoutNow = {
			let v = self.active_tab().read(Cx);
			(v.view_mode, v.grid_style)
		};
		let LayoutButton = |Key: &str, Id: &'static str, icon: L, Name: &'static str, Mode: ViewMode, Style: GridStyle, Cx: &mut Context<Self>, Run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
			let Open = InFolder && LayoutNow.0 == Mode && (Mode != ViewMode::Grid || LayoutNow.1 == Style);
			Extra(Key).then(|| Toggle(Id, icon, Name, Open, InFolder, Look(Key), Cx, Run).flex_shrink_0().into_any_element())
		};
		let Order = crate::toolbar_layout::order(&Cx.global::<crate::settings::Settings>().toolbar_order, WindowsTheme);
		let mut Slots: Vec<Option<AnyElement>> = Vec::with_capacity(Order.len());
		let mut SlotsRight: Vec<Option<AnyElement>> = Vec::new();
		let mut RightSide = false;
		for Name in &Order {
			let Slots = if RightSide { &mut SlotsRight } else { &mut Slots };
			let El: Option<AnyElement> = match Name.as_str() {
				crate::toolbar_layout::SEP => {
					Slots.push(None);
					continue;
				}
				crate::toolbar_layout::GAP => {
					RightSide = true;
					continue;
				}
				"new" => On("new").then(|| {
					let Label = if WindowsTheme { crate::i18n::tx("Yeni", "New") } else { crate::i18n::t("Yeni") };
					drop("cb-new", L::CirclePlus, Some(Label), "Yeni öğe", InFolder || Cloud, Look("new"), Cx, |_, _| crate::ctx_menu::BarMenu::New).into_any_element()
				}),
				"newfolder" => Extra("newfolder").then(|| {
					Cmd("cb-newfolder", L::FolderPlus, "Yeni klasör  (Ctrl+Shift+N)", InFolder || Cloud, Look("newfolder"), Cx, |_, w, Cx| w.dispatch_action(Box::new(NewFolder), Cx)).into_any_element()
				}),
				"cut" => On("cut").then(|| {
					Cmd("cb-cut", L::Scissors, "Kes  (Ctrl+X)", TransferSel, Look("cut"), Cx, |This, w, Cx| {
						This.with_tab(Cx, |v, Cx| v.copy_to_clipboard(fw_win::fileops::Transfer::Move, w, Cx))
					})
					.into_any_element()
				}),
				"copy" => On("copy").then(|| {
					Cmd("cb-copy", L::Copy, "Kopyala  (Ctrl+C)", TransferSel, Look("copy"), Cx, |This, w, Cx| {
						This.with_tab(Cx, |v, Cx| v.copy_to_clipboard(fw_win::fileops::Transfer::Copy, w, Cx))
					})
					.into_any_element()
				}),
				"paste" => On("paste").then(|| Cmd("cb-paste", L::ClipboardPaste, "Yapıştır  (Ctrl+V)", PasteOk, Look("paste"), Cx, |This, w, Cx| This.with_tab(Cx, |v, Cx| v.paste(w, Cx))).into_any_element()),
				"rename" => On("rename").then(|| {
					Cmd("cb-rename", L::TextCursorInput, "Yeniden adlandır  (F2)", RenamableSel, Look("rename"), Cx, |This, w, Cx| This.with_tab(Cx, |v, Cx| v.rename_selection(w, Cx))).into_any_element()
				}),
				"share" => (On("share") && !cfg!(target_os = "linux")).then(|| Cmd("cb-share", L::Share2, "Paylaş", WritableSel, Look("share"), Cx, |This, w, Cx| This.with_tab(Cx, |v, Cx| v.share(w, Cx))).into_any_element()),
				"rotateleft" => Extra("rotateleft").then(|| {
					Cmd("cb-rotateleft", L::RotateCcwSquare, "Sola döndür", RotatableSel, Look("rotateleft"), Cx, |This, w, Cx| This.with_tab(Cx, |v, Cx| v.rotate_selection(false, w, Cx))).into_any_element()
				}),
				"rotateright" => Extra("rotateright").then(|| {
					Cmd("cb-rotateright", L::RotateCwSquare, "Sağa döndür", RotatableSel, Look("rotateright"), Cx, |This, w, Cx| This.with_tab(Cx, |v, Cx| v.rotate_selection(true, w, Cx))).into_any_element()
				}),
				"ferry" => Extra("ferry").then(|| drop("cb-ferry", L::Send, None, "Ferry ile gönder", FerrySel, Look("ferry"), Cx, |_, _| crate::ctx_menu::BarMenu::Ferry).into_any_element()),
				"delete" => On("delete").then(|| {
					Cmd("cb-delete", L::Trash, "Sil  (Del)", TransferSel, Look("delete"), Cx, |This, w, Cx| This.with_tab(Cx, |v, Cx| v.delete_selected(false, w, Cx))).into_any_element()
				}),
				"props" => On("props").then(|| {
					Cmd("cb-props", L::Wrench, "Özellikler  (Alt+Enter)", InFolder, Look("props"), Cx, |This, _, Cx| {
						This.with_tab(Cx, |v, Cx| if v.selection_paths().is_empty() { v.folder_properties(Cx) } else { v.properties(Cx) })
					})
					.into_any_element()
				}),
				"edit" => Extra("edit").then(|| {
					Cmd("cb-edit", L::FilePen, "Metin düzenleyicide düzenle  (F4)", HasSel, Look("edit"), Cx, |_, w, Cx| w.dispatch_action(Box::new(EditFiles), Cx)).into_any_element()
				}),
				"terminal" => Extra("terminal").then(|| {
					Cmd("cb-terminal", L::SquareTerminal, "Terminalde aç  (Ctrl+Shift+`)", InFolder, Look("terminal"), Cx, |_, w, Cx| {
						if crate::ctx_menu::wants_admin_terminal(&w.modifiers()) {
							w.dispatch_action(Box::new(OpenTerminalAdmin), Cx)
						} else {
							w.dispatch_action(Box::new(OpenTerminal), Cx)
						}
					})
					.into_any_element()
				}),
				"terminaladmin" => Extra("terminaladmin").then(|| {
					Cmd("cb-terminaladmin", L::ShieldCheck, "Terminalde yönetici olarak aç", InFolder, Look("terminaladmin"), Cx, |_, w, Cx| {
						w.dispatch_action(Box::new(OpenTerminalAdmin), Cx)
					})
					.into_any_element()
				}),
				"hidden" => Extra("hidden").then(|| {
					Toggle("cb-hidden", if HiddenShown { L::Eye } else { L::EyeOff }, t!("Gizli öğeleri göster/gizle  (Ctrl+H)"),
						HiddenShown && InFolder, InFolder, Look("hidden"), Cx, |_, w, Cx| w.dispatch_action(Box::new(ToggleHidden), Cx))
						.flex_shrink_0().into_any_element()
				}),
				"extensions" => Extra("extensions").then(|| {
					Toggle("cb-extensions", if ExtShown { L::FileType } else { L::File }, t!("Dosya uzantıları"), ExtShown, true, Look("extensions"), Cx, |_, w, Cx| {
						let v = !Cx.global::<crate::settings::Settings>().show_extensions;
						crate::settings::update(Cx, |s| s.show_extensions = v);
						w.refresh();
					})
					.flex_shrink_0()
					.into_any_element()
				}),
				"dual" => (self.picker.is_none() && Extra("dual")).then(|| {
					Toggle("cb-dual", L::Columns2, t!("Çift panel  (Ctrl+Shift+D)"), DualOn, true, Look("dual"), Cx, |_, w, Cx| {
						w.dispatch_action(Box::new(ToggleDualPane), Cx)
					}).flex_shrink_0().into_any_element()
				}),
				"shelf" => Extra("shelf").then(|| {
					Toggle("cb-shelf", L::Inbox, t!("Raf"), ShelfOn, true, Look("shelf"), Cx, |_, w, Cx| w.dispatch_action(Box::new(ToggleShelf), Cx))
						.flex_shrink_0().into_any_element()
				}),
				"refresh" => Extra("refresh").then(|| Cmd("cb-refresh", L::RotateCw, "Yenile  (F5)", true, Look("refresh"), Cx, |_, w, Cx| w.dispatch_action(Box::new(Refresh), Cx)).into_any_element()),
				"undo" => Extra("undo").then(|| Cmd("cb-undo", L::Undo2, "Geri al  (Ctrl+Z)", CanUndo, Look("undo"), Cx, |_, w, Cx| w.dispatch_action(Box::new(Undo), Cx)).into_any_element()),
				"redo" => Extra("redo").then(|| Cmd("cb-redo", L::Redo2, "Yinele  (Ctrl+Y)", CanRedo, Look("redo"), Cx, |_, w, Cx| w.dispatch_action(Box::new(Redo), Cx)).into_any_element()),
				"selectall" => Extra("selectall").then(|| {
					Cmd("cb-selectall", L::SquareCheck, "Tümünü seç", InFolder, Look("selectall"), Cx, |This, _, Cx| {
						This.active_tab().clone().update(Cx, |v, Cx| v.select_all_items(Cx))
					})
					.into_any_element()
				}),
				"selectnone" => Extra("selectnone").then(|| {
					Cmd("cb-selectnone", L::Square, "Hiçbirini seçme", InFolder && HasSel, Look("selectnone"), Cx, |This, _, Cx| {
						This.active_tab().clone().update(Cx, |v, Cx| v.select_no_items(Cx))
					})
					.into_any_element()
				}),
				"invertsel" => Extra("invertsel").then(|| {
					Cmd("cb-invertsel", L::ArrowLeftRight, "Seçimi tersine çevir", InFolder, Look("invertsel"), Cx, |This, _, Cx| {
						This.active_tab().clone().update(Cx, |v, Cx| v.invert_selected_items(Cx))
					})
					.into_any_element()
				}),
				"selectsame" => Extra("selectsame").then(|| {
					Cmd("cb-selectsame", L::Files, "Aynı türdekileri seç", InFolder && HasSel, Look("selectsame"), Cx, |This, _, Cx| {
						This.active_tab().clone().update(Cx, |v, Cx| v.select_same_type(Cx))
					})
					.into_any_element()
				}),
				"compress" => Extra("compress").then(|| drop("cb-compress", L::Archive, None, "Sıkıştır", HasSel && InFolder, Look("compress"), Cx, |_, _| crate::ctx_menu::BarMenu::Compress).into_any_element()),
				"extract" => (Extra("extract") || InArchive).then(|| drop("cb-extract", L::FolderOutput, None, "Çıkar", ArchivesSel, Look("extract"), Cx, |_, _| crate::ctx_menu::BarMenu::Extract).into_any_element()),
				"viewdetails" => LayoutButton(Name, "cb-viewdetails", L::List, t!("Ayrıntılar"), ViewMode::Details, GridStyle::Tiles, Cx, |This, _, Cx| {
					This.with_tab(Cx, |v, Cx| v.set_layout(ViewMode::Details, GridStyle::Tiles, Cx))
				}),
				"viewlist" => LayoutButton(Name, "cb-viewlist", L::TextAlignJustify, t!("Liste"), ViewMode::Grid, GridStyle::List, Cx, |This, _, Cx| {
					This.with_tab(Cx, |v, Cx| v.set_layout(ViewMode::Grid, GridStyle::List, Cx))
				}),
				"viewcards" => LayoutButton(Name, "cb-viewcards", L::LayoutList, t!("Kartlar"), ViewMode::Grid, GridStyle::Cards, Cx, |This, _, Cx| {
					This.with_tab(Cx, |v, Cx| v.set_layout(ViewMode::Grid, GridStyle::Cards, Cx))
				}),
				"viewgrid" => LayoutButton(Name, "cb-viewgrid", L::LayoutGrid, t!("Izgara"), ViewMode::Grid, GridStyle::Tiles, Cx, |This, _, Cx| {
					This.with_tab(Cx, |v, Cx| v.set_layout(ViewMode::Grid, GridStyle::Tiles, Cx))
				}),
				"viewphotos" => LayoutButton(Name, "cb-viewphotos", L::Images, t!("Fotoğraflar"), ViewMode::Grid, GridStyle::Photos, Cx, |This, _, Cx| {
					This.with_tab(Cx, |v, Cx| v.set_layout(ViewMode::Grid, GridStyle::Photos, Cx))
				}),
				"viewcolumns" => LayoutButton(Name, "cb-viewcolumns", L::Columns3, t!("Sütunlar"), ViewMode::Columns, GridStyle::Tiles, Cx, |This, _, Cx| {
					This.with_tab(Cx, |v, Cx| v.set_layout(ViewMode::Columns, GridStyle::Tiles, Cx))
				}),
				"more" => (On("more") && {
					let (undo, redo) = crate::undo::next_labels();
					!crate::ctx_menu::more_all_disabled(Cx.global::<crate::settings::Settings>(), undo.is_some(), redo.is_some(), HasSel)
				})
				.then(|| drop("cb-more", L::Ellipsis, None, "Diğer", InFolder, Look("more"), Cx, |_, _| crate::ctx_menu::BarMenu::More).into_any_element()),
				"sort" => On("sort").then(|| drop("cb-sort", L::ArrowUpDown, SortLabel, "Sırala ve gruplandır", CanOrganize, Look("sort"), Cx, |_, _| crate::ctx_menu::BarMenu::Sort).into_any_element()),
				"view" => On("view").then(|| {
					drop("cb-view", L::LayoutGrid, ViewLabel, "Görünüm", true, Look("view"), Cx, move |This, _| crate::ctx_menu::BarMenu::View { dual: This.tabs[This.active].right.is_some(), shelf: This.shelf_open }).into_any_element()
				}),
				_ => None,
			};
			if let Some(El) = El {
				Slots.push(Some(El));
			}
		}
		let LeftGroup: Vec<AnyElement> = crate::toolbar_layout::tidy(Slots).into_iter().map(|El| El.unwrap_or_else(|| Sep().into_any_element())).collect();
		let MovedRight: Vec<AnyElement> = crate::toolbar_layout::tidy(SlotsRight).into_iter().map(|El| El.unwrap_or_else(|| Sep().into_any_element())).collect();
		let MenuName = crate::i18n::tx("Özel komutlar", "Custom commands");
		let BarBorder = self.bar_border(p, WindowsTheme);
		let BookmarksAbove = self.picker.is_none() && Cx.global::<crate::settings::Settings>().bookmarks_bar;

		let MeasureAll = {
			let s = Cx.global::<crate::settings::Settings>();
			s.folder_sizes_button && !s.calculate_folder_sizes && matches!(self.active_tab().read(Cx).location(), Location::Path(_))
		}
		.then(|| {
			h_flex()
				.id("cb-measure-all")
				.role(Role::Button)
				.aria_label(accessible_name(crate::i18n::t("Tüm klasör boyutlarını hesapla")))
				.h(px(theme::command_button_px()))
				.px_2()
				.flex_shrink_0()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.hover(|s| s.bg(p.hover))
				.active(|s| s.bg(p.pressed))
				.tooltip(|_, Cx| crate::preview::clear_of_preview(fw_ui::tooltip::text(crate::i18n::t("Tüm klasör boyutlarını hesapla"), Cx), Cx))
				.child(Icon::new(L::Ruler).size(px(16.)))
				.on_click(Cx.listener(|This, _, _, Cx| This.with_tab(Cx, |v, Cx| v.measure_all_folders(Cx))))
		});

		let AccentBar = Cx.global::<crate::settings::Settings>().accent_commandbar;
		h_flex()
			.h(px(theme::command_bar_h(WindowsTheme)))
			.when(WindowsTheme, |D| D.bg(p.toolbar_bg))
			.when(AccentBar, |D| D.bg(theme::wash(if WindowsTheme { p.toolbar_bg } else { gpui::transparent_black() }, p.accent, theme::accent_wash_amount(p))))
			.when(WindowsTheme, |D| D.px_1())
			.when(!WindowsTheme, |D| D.px_2())
			.gap_0p5()
			.items_center()
			.when(WindowsTheme && !BookmarksAbove, |D| D.border_t_1())
			.border_b_1()
			.border_color(BarBorder)
			.when(self.picker.is_none(), |D| {
				D.on_mouse_down(MouseButton::Right, Cx.listener(|This, ev: &MouseDownEvent, Window, Cx| This.bookmarks_bar_menu(None, ev.position, Window, Cx)))
			})
			.children(LeftGroup)
			.children(MeasureAll)
			.children((!InlineCommands.is_empty() || !MenuCommands.is_empty()).then(Sep))
			.when(!InlineCommands.is_empty(), |D| {
				D.child(
					h_flex().id("cb-quick-commands").min_w_0().overflow_x_scroll().gap_1().children(
						InlineCommands.into_iter().map(|(I, Command, Picture)| {
							let Tip = SharedString::from(Command.tooltip_text());
							let Label = Command.button_label().map(str::to_owned);
							let icon = if let Some(Picture) = Picture {
								img(Picture).size(px(18.)).object_fit(ObjectFit::Contain).flex_shrink_0().into_any_element()
							} else {
								Icon::new(L::SquareTerminal).size(icon::LG).into_any_element()
							};
							div()
								.id(("cb-command", I))
								.role(Role::Button)
								.aria_label(Tip.clone())
								.h(px(theme::command_button_px()))
								.max_w(px(160.))
								.flex_shrink_0()
								.px_2()
								.flex()
								.items_center()
								.gap_1p5()
								.rounded(theme::RADIUS_SM)
								.text_sm()
								.tab_index(0)
								.cursor_pointer()
								.hover(|s| s.bg(p.hover))
								.active(|s| s.bg(p.pressed))
								.tooltip(move |_, Cx| crate::preview::clear_of_preview(fw_ui::tooltip::text(&Tip, Cx), Cx))
								.when(Label.is_none(), |D| D.w(CommandWidth).justify_center())
								.child(icon)
								.children(Label.map(|Label| div().truncate().child(Label)))
								.on_click(Cx.listener(move |This, _, Window, Cx| {
									let View = This.active_tab().read(Cx);
									crate::quick_commands::run(Command.clone(), View.current_dir(), View.selection_paths(), Window, Cx);
								}))
						}),
					),
				)
			})
			.when(!MenuCommands.is_empty(), |D| {
				let Spot = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
				let Reported = Spot.clone();
				D.child(
					h_flex().id("cb-quick-menu")
						.relative()
						.role(Role::Button).aria_label(MenuName)
						.h(px(theme::command_button_px())).px_2().gap_1().flex_shrink_0().items_center()
						.rounded(theme::RADIUS_SM).tab_index(0).cursor_pointer()
						.hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed))
						.when(!PopupsOpen, |D| D.tooltip(move |_, Cx| crate::preview::clear_of_preview(fw_ui::tooltip::label(MenuName, Cx), Cx)))
						.child(Icon::new(L::Layers).size(icon::MD))
						.child(Icon::new(L::ChevronDown).size(icon::XS).text_color(p.text_secondary))
						.child(canvas(move |B, _, _| Reported.set(B), |_, _, _, _| ()).absolute().top_0().left_0().size_full())
						.on_click(move |_ev, Window, Cx| {
							let Pos = bar_menu_pos(Spot.get(), WindowsTheme);
							crate::fluent_menu::show(Menu { quick: Vec::new(), items: MenuCommands.clone() }, Pos, Window, Cx);
						}),
				)
			})
			.child(div().flex_1())
			.children(MovedRight)
			.when(HasGroups && On("groups"), |D| {
				let Tip = if AllFolded { t!("Tüm grupları genişlet") } else { t!("Tüm grupları daralt") };
				D.child(
					div()
						.id("cb-groups")
						.role(Role::Button)
						.aria_label(Tip)
						.h(px(theme::command_button_px()))
						.w(px(36.))
						.flex()
						.items_center()
						.justify_center()
						.rounded(theme::RADIUS_SM)
						.hover(|s| s.bg(p.hover))
						.tooltip(move |_, Cx| crate::preview::clear_of_preview(fw_ui::tooltip::text(format!("{Tip}  (Ctrl+Shift+G)"), Cx), Cx))
						.on_click(Cx.listener(|This, _, _, Cx| {
							let Tab = This.active_tab().clone();
							Tab.update(Cx, |v, Cx| v.toggle_all_groups(Cx));
						}))
						.child(Icon::new(if AllFolded { L::ChevronsUpDown } else { L::ChevronsDownUp }).size(icon::MD)),
				)
			})
			.children({
				let Order = crate::toolbar_layout::right_order(&Cx.global::<crate::settings::Settings>().toolbar_right_order, WindowsTheme);
				let mut Els: Vec<AnyElement> = Vec::new();
				for Key in Order {
					let El: Option<AnyElement> = match Key.as_str() {
						"filter" => On("filter").then(|| {
							Toggle("cb-filter", L::ListFilter, t!("Filtrele"), FilterOn, CanFilter, crate::toolbar_layout::Look::Icon, Cx, Self::toggle_filter_bar)
								.into_any_element()
						}),
						"sort" => (!WindowsTheme && On("sort")).then(|| drop("cb-sort", L::ArrowUpDown, None, "Sırala ve gruplandır", CanOrganize, Look("sort"), Cx, |_, _| crate::ctx_menu::BarMenu::Sort).into_any_element()),
						"view" => (!WindowsTheme && On("view")).then(|| {
							drop("cb-view", L::LayoutGrid, None, "Görünüm", true, Look("view"), Cx, move |This, _| crate::ctx_menu::BarMenu::View { dual: This.tabs[This.active].right.is_some(), shelf: This.shelf_open }).into_any_element()
						}),
						"preview" => On("preview").then(|| {
							let Button = Toggle("cb-preview", L::PanelRight, t!("Önizleme bölmesi  (Alt+P)"), PreviewOpen, true,
								crate::toolbar_layout::Look::Icon, Cx, |This, _, Cx| This.toggle_preview(Cx));
							h_flex().child(Sep()).child(Button).into_any_element()
						}),
						_ => None,
					};
					Els.extend(El);
				}
				Els
			})
			.into_any_element()

	}

	fn render_bin_commandbar(&mut self, p: &Palette, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		let WindowsTheme = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let IconPx = px(crate::toolbar_layout::icon_px(Cx.global::<crate::settings::Settings>().toolbar_icon_size));
		#[cfg(windows)]
		let WindowsIcons = WindowsTheme || Cx.global::<crate::settings::Settings>().toolbar_windows_icons;
		let AccentIcons = Cx.global::<crate::settings::Settings>().toolbar_accent_icons;
		let ToolbarIcon = |icon: L| {
			#[cfg(target_os = "windows")]
			if WindowsIcons {
				if let Some(Glyph) = crate::icons::windows_theme_icon_glyph(icon) {
					return crate::icons::windows_theme_glyph(Glyph, IconPx);
				}
			}
			Icon::new(icon).size(IconPx).into_any_element()
		};
		let Cmd = |Id: &'static str, icon: L, Tip: &'static str, Enabled: bool| {
			let Word = crate::i18n::t_tip(Tip).split("  ").next().unwrap_or_default().to_string();
			div()
				.id(Id)
				.role(Role::Button)
				.aria_label(accessible_name(&crate::i18n::t_tip(Tip)))
				.h(px(theme::command_button_px()))
				.px_2()
				.gap_1p5()
				.text_sm()
				.flex_shrink_0()
				.flex()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.text_color(if Enabled { p.text } else { p.text_tertiary })
				.tooltip(move |_, Cx| crate::preview::clear_of_preview(fw_ui::tooltip::text(crate::i18n::t_tip(Tip), Cx), Cx))
				.when(Enabled, |D| D.hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)))
				.child(div().flex().when(AccentIcons && Enabled, |D| D.text_color(p.accent)).child(ToolbarIcon(icon)))
				.child(div().whitespace_nowrap().child(Word))
		};

		let Tab = self.active_tab().clone();
		let Bin = Tab.update(Cx, |v, Cx| v.bin_view(Cx));
		let St = Bin.read(Cx).bar();
		let search = Bin.update(Cx, |v, Cx| v.search_box(Window, Cx));
		let CanAct = St.has_sel && !St.busy;
		let CanEmpty = !St.empty && !St.busy;
		let Count = if St.loading {
			format!("{} · {}", t!("Yükleniyor…"), crate::i18n::items(St.count))
		} else if St.shown == St.count {
			format!("{} · {}", crate::i18n::items(St.count), fw_core::format::size(St.total))
		} else {
			format!("{} / {} · {}", St.shown, crate::i18n::items(St.count), fw_core::format::size(St.total))
		};
		let BarBorder = self.bar_border(p, WindowsTheme);
		let BookmarksAbove = self.picker.is_none() && Cx.global::<crate::settings::Settings>().bookmarks_bar;

		let AccentBar = Cx.global::<crate::settings::Settings>().accent_commandbar;
		h_flex()
			.h(px(theme::command_bar_h(WindowsTheme)))
			.when(WindowsTheme, |D| D.bg(p.toolbar_bg))
			.when(AccentBar, |D| D.bg(theme::wash(if WindowsTheme { p.toolbar_bg } else { gpui::transparent_black() }, p.accent, theme::accent_wash_amount(p))))
			.when(WindowsTheme, |D| D.px_1())
			.when(!WindowsTheme, |D| D.px_2())
			.gap_0p5()
			.items_center()
			.when(WindowsTheme && !BookmarksAbove, |D| D.border_t_1())
			.border_b_1()
			.border_color(BarBorder)
			.child(
				Cmd("rb-restore", L::Undo2, "Geri yükle", CanAct)
					.when(CanAct, |B| B.on_click(Cx.listener(|This, _, _, Cx| {
						This.active_tab().clone().update(Cx, |v, Cx| v.bin_view(Cx)).update(Cx, |v, Cx| v.restore_selected(Cx));
					}))),
			)
			.child(
				Cmd("rb-delete", L::TrashOff, "Kalıcı olarak sil", CanAct)
					.when(CanAct, |B| B.on_click(Cx.listener(|This, _, Window, Cx| {
						This.active_tab().clone().update(Cx, |v, Cx| v.bin_view(Cx)).update(Cx, |v, Cx| v.delete_selected(Window, Cx));
					}))),
			)
			.child(
				Cmd("rb-empty", L::Trash, "Kutuyu boşalt", CanEmpty)
					.when(CanEmpty, |B| B.on_click(Cx.listener(|This, _, Window, Cx| {
						This.active_tab().clone().update(Cx, |v, Cx| v.bin_view(Cx)).update(Cx, |v, WindowCx| v.empty_bin(Window, WindowCx));
					}))),
			)
			.child(div().w(px(1.)).h(px(20.)).mx_1().flex_shrink_0().bg(p.divider))
			.child(div().text_xs().min_w_0().truncate().text_color(p.text_secondary).child(Count))
			.children(St.status.as_ref().map(|(s, Problem)| {
				div().text_xs().min_w_0().ml_2().truncate().text_color(if *Problem { p.danger } else { p.text_secondary }).child(s.clone())
			}))
			.child(div().flex_1())
			.child(
				Cmd("rb-group", L::ListTree, "Gruplandır", true)
					.on_click(Cx.listener(|This, Ev: &ClickEvent, Window, Cx| {
						let At = Ev.position();
						This.active_tab().clone().update(Cx, |v, Cx| v.bin_view(Cx)).update(Cx, |v, Cx| v.group_menu(At, Window, Cx));
					})),
			)
			.child(crate::text_menu::bin_search(&search, p))
			.child(
				Cmd("rb-settings", L::Settings, "Geri Dönüşüm Kutusu ayarları", true)
					.on_click(Cx.listener(|This, _, Window, Cx| {
						This.active_tab().clone().update(Cx, |v, Cx| v.bin_view(Cx)).update(Cx, |v, Cx| v.open_settings(Window, Cx));
					})),
			)
			.into_any_element()

	}

	fn render_breadcrumb(&mut self, Loc: &Location, p: &Palette, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement + use<> {

		let DropBg = p.selection;
		let Room = self.crumb_room.clone();
		let mut row = h_flex().flex_1().min_w_0().relative().gap_0p5().items_center().text_sm().overflow_hidden().child(
			canvas(
				move |Bounds, Window, _| {
					let w = f32::from(Bounds.size.width);
					if (Room.get() - w).abs() > 1.0 {
						Room.set(w);
						Window.refresh();
					}
				},
				|_, _, _, _| (),
			)
			.absolute()
			.size_full(),
		);
		let Crumbs: Vec<(String, Location)> = match Loc {
			Location::Path(path) | Location::Search { root: path, .. } => breadcrumbs(path, Cx.global::<crate::settings::Settings>().address_real_names),
			Location::Shell { .. } => {
				let Tab = self.active_tab().read(Cx);
				let mut Crumbs: Vec<(String, Location)> = Tab
					.shell_trail
					.iter()
					.map(|(Name, Parsing)| (Name.clone(), Location::Shell { parsing: Parsing.clone(), name: Name.clone() }))
					.collect();
				Crumbs.push((Tab.title(Cx), Loc.clone()));
				Crumbs
			}
			Location::DiskUsage(path) => vec![(crate::disk_usage::title(path), Loc.clone())],
			Location::Tag(_) => vec![(self.active_tab().read(Cx).title(Cx), Loc.clone())],
			Other => vec![(crate::i18n::td(&Other.title()), Other.clone())],
		};
		let Measured = self.crumb_room.get();
		let Budget = if Measured > 0. { Measured } else { self.viewport_w - 260. - 4. * 36. - 9. * 36. - 90. };
		let Sm = px(f32::from(Window.rem_size()) * 0.875);
		let Font = Window.text_style().font();
		let Ts = Window.text_system();
		let Est = |L: &str| {
			let Run = TextRun { len: L.len(), font: Font.clone(), color: Hsla::default(), background_color: None, underline: None, strikethrough: None };
			crumb_width(f32::from(Ts.layout_line(L, Sm, &[Run], None).width))
		};
		let mut Crumbs = Crumbs;
		let mut Hidden: Option<Location> = None;
		while Crumbs.len() > 2 && Crumbs.iter().map(|(L, _)| Est(L)).sum::<f32>() + 60. > Budget {
			let (_, Loc) = Crumbs.remove(1);
			Hidden = Some(Loc);
		}
		let n = Crumbs.len();
		let WindowsTheme = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let HomeIcon = div()
			.id("crumb-home")
			.role(Role::Button)
			.aria_label(crate::i18n::td(&Location::Home.title()).to_string())
			.h(px(24.0f32))
			.flex()
			.items_center()
			.px_1()
			.rounded(theme::RADIUS_SM)
			.hover(|s| s.bg(p.hover))
			.child(if WindowsTheme {
				crate::icons::windows_home_icon(icon::SM)
			} else {
				Icon::new(L::House).size(icon::SM).text_color(p.text_secondary).into_any_element()
			})
			.on_click(Cx.listener(|This, _, Window, Cx| {
				Cx.stop_propagation();
				This.navigate(Location::Home, Window, Cx);
			}));
		row = row.child(HomeIcon);
		let Chevron = |Id: (&'static str, usize), Dir: Option<PathBuf>, p: &Palette, Cx: &mut Context<Self>| {
			let Cloud = Loc.cloud_address().is_some();
			div()
				.id(Id)
				.h(px(24.0f32))
				.flex()
				.items_center()
				.px_0p5()
				.rounded(theme::RADIUS_SM)
				.hover(|s| s.bg(p.hover))
				.child(Icon::new(L::ChevronRight).size(icon::XS).text_color(p.text_tertiary))
				.on_hover({
					let Dir = Dir.clone();
					Cx.listener(move |This, Hovered: &bool, Window, Cx| {
						if *Hovered && !Cloud {
							This.crumb_hovered(Dir.clone(), Window, Cx);
						}
					})
				})
				.on_click(Cx.listener(move |This, _, Window, Cx| {
					Cx.stop_propagation();
					if !Cloud {
						This.crumb_menu(Dir.clone(), Window, Cx);
					}
				}))
		};
		let DriveMenu = Cx.global::<crate::settings::Settings>().drive_menu_on_path_click;
		let FirstBounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>> = Default::default();
		let mut PrevDir: Option<PathBuf> = None;
		let LastDir = Crumbs.last().and_then(|(_, t)| t.path().map(Path::to_path_buf));
		for (I, (Label, Target)) in Crumbs.into_iter().enumerate() {
			if I == 1 {
				if let Some(h) = Hidden.clone() {
					row = row.child(Chevron(("crumb-chev-h", 0), PrevDir.clone(), p, Cx));
					PrevDir = h.path().map(Path::to_path_buf);
					row = row.child(
						div()
							.id("crumb-ellipsis")
							.h(px(24.0f32))
							.flex()
							.items_center()
							.px_1p5()
							.rounded(theme::RADIUS_SM)
							.text_color(p.text_secondary)
							.hover(|s| s.bg(p.hover).text_color(p.text))
							.child("…")
							.on_click(Cx.listener(move |This, _, Window, Cx| {
								Cx.stop_propagation();
								This.navigate(h.clone(), Window, Cx);
							})),
					);
				}
			}
			row = row.child(Chevron(("crumb-chev", I), PrevDir.clone(), p, Cx));
			PrevDir = Target.path().map(Path::to_path_buf);
			let Last = I + 1 == n;
			let OpensDrives = drive_picker::path_click_opens_drives(DriveMenu, self.editing_address, I, Target.path().is_some_and(drive_picker::is_drive_path));
			let SegBounds = FirstBounds.clone();
			row = row.child(
				div()
					.id(("crumb", I))
					.relative()
					.when(OpensDrives, |D| {
						D.child(
							canvas(move |Bounds, _, _| SegBounds.set(Bounds), |_, _, _, _| ())
								.absolute()
								.size_full(),
						)
					})
					.role(Role::Button)
					.aria_label(Label.clone())
					.h(px(24.0f32))
					.flex()
					.items_center()
					.px_1p5()
					.rounded(theme::RADIUS_SM)
					.whitespace_nowrap()
					.when(Last, |D| D.font_weight(FontWeight::MEDIUM))
					.when(!Last, |D| D.text_color(p.text_secondary))
					.hover(|s| s.bg(p.hover).text_color(p.text))
					.child(crate::rtl::display_text(&Label))
					.when_some(Target.path().map(Path::to_path_buf), |D, Dir| {
						let (CueDir, Accent) = (Dir.clone(), p.accent);
						let slot = crate::spring_load::Slot::Crumb(Cx.entity().entity_id(), I);
						D.drag_over::<ExternalPaths>(move |s, _, _, Cx| s.bg(crate::spring_load::cue(slot, &CueDir, DropBg, Accent, Cx)))
							.on_drag_move::<ExternalPaths>(crate::folder_view::drop_effect_over(Dir.clone()))
							.when(Target != *Loc, |D| {
								let (Ws, To, SpringDir) = (Cx.entity().downgrade(), Target.clone(), Dir.clone());
								D.on_drag_move::<ExternalPaths>(move |Ev, Window, Cx| {
									let (Ws, To) = (Ws.clone(), To.clone());
									let Open = move |Window: &mut Window, Cx: &mut App| {
										let _ = Ws.update(Cx, |Ws, Cx| Ws.go_by_crumb(To.clone(), Window, Cx));
									};
									crate::spring_load::hover(slot, &SpringDir, Ev, Ev.bounds.contains(&Ev.event.position), Window, Cx, &Open);
								})
							})
							.on_drop(move |Paths: &ExternalPaths, _, Cx| drop_files(Paths, Dir.clone(), Cx))
					})
					.when_some(Target.path().map(Path::to_path_buf), |D, Dir| {
						D.on_mouse_down(
							MouseButton::Right,
							Cx.listener(move |This, _: &MouseDownEvent, Window, Cx| {
								Cx.stop_propagation();
								This.sidebar_menu(Dir.clone(), Window, Cx);
							}),
						)
					})
					.when(crate::network_menu::is_network_root(&Target), |D| {
						D.on_mouse_down(
							MouseButton::Right,
							Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
								Cx.stop_propagation();
								This.network_menu(Window, Cx);
							}),
						)
					})
					.on_mouse_down(MouseButton::Middle, {
						let Target = Target.clone();
						Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| {
							Cx.stop_propagation();
							This.open_tab_as_set(Target.clone(), Ev.modifiers.shift, Window, Cx);
						})
					})
					.on_click({
						let SegBounds = FirstBounds.clone();
						Cx.listener(move |This, _, Window, Cx| {
							Cx.stop_propagation();
							if OpensDrives {
								let B = SegBounds.get();
								This.open_drive_picker_at(None, Some(point(B.left(), B.bottom() + px(2.))), Window, Cx);
							} else {
								This.go_by_crumb(Target.clone(), Window, Cx);
							}
						})
					}),
			);
		}
		if let Some(D) = LastDir {
			row = row.child(Chevron(("crumb-chev", 999), Some(D), p, Cx));
		}
		row

	}

	fn ejectable_drive(&self, path: &Path, Cx: &App) -> Option<char> {

		let Drives = &self.places.read(Cx).drives;
		Drives.iter().find(|D| D.root == path && (matches!(D.kind, fw_win::DriveKind::Removable | fw_win::DriveKind::Optical) || D.external)).map(|D| D.letter)

	}

	pub(crate) fn eject_drive(&mut self, Letter: char, Window: &mut Window, Cx: &mut Context<Self>) {

		let places = self.places.clone();
		Cx.spawn_in(Window, async move |_, Cx| {
			let _ = Cx.update(|_, Cx| release_drive(Letter, Cx));
			let Done = Cx
				.background_executor()
				.spawn(async move {
					let r = fw_win::sta::call(std::time::Duration::from_secs(30), move || fw_win::volume::eject(Letter).map_err(|E| E.to_string()));
					let Root = format!("{Letter}:\\");
					let mut Still = std::path::Path::new(&Root).exists();
					let Until = std::time::Instant::now() + std::time::Duration::from_secs(6);
					while Still && matches!(r, Some(Ok(()))) && std::time::Instant::now() < Until {
						std::thread::sleep(std::time::Duration::from_millis(250));
						Still = std::path::Path::new(&Root).exists();
					}
					(r, Still)
				})
				.await;
			let Asked = Cx.update(|Window, Cx| -> Option<(futures::channel::oneshot::Receiver<usize>, String)> {
				let Label = places
					.read(Cx)
					.drives
					.iter()
					.find(|D| D.letter.eq_ignore_ascii_case(&Letter))
					.map(|D| D.label.trim().to_string())
					.filter(|L| !L.is_empty())
					.unwrap_or_else(|| {
						if std::env::var_os("FOLDWICK_EJECT_FAKE").is_some() {
							"DENEME".to_string()
						} else {
							crate::i18n::t("USB Sürücü").to_string()
						}
					});
				places.update(Cx, |Pl, Cx| Pl.refresh(Cx));
				let (r, Still) = Done;
				if matches!(r, Some(Ok(()))) && !Still {
					return None;
				}
				log::warn!("sidebar: {Letter}: could not be removed safely: {r:?} (still there: {Still})");
				crate::log_drive_holders(Letter);
				let Why = match &r {
					Some(Err(E)) => format!("\n{E}"),
					_ => String::new(),
				};
				let Message = format!(
					"{}{Why}\n\n{}",
					crate::i18n::t("Kullanımda: açık dosyaları kapatıp yeniden deneyin"),
					crate::i18n::t("Bu aygıt kullanımda. Zorla durdurmak kaydedilmemiş verileri kaybettirebilir.")
				);
				let Labels = vec![
					(crate::i18n::t("Zorla durdur").into(), crate::prompt::Kind::Danger),
					(crate::i18n::t("İptal").into(), crate::prompt::Kind::Normal),
				];
				let Rx = crate::prompt::pick_rich_with_default(crate::i18n::t("Güvenle çıkar"), Message, None, Labels, 1, Window, Cx);
				Some((Rx, Label))
			});
			let Ok(Some((Rx, Label))) = Asked else { return };
			if Rx.await.unwrap_or(1) != 0 {
				return;
			}
			let Done = Cx.background_executor().spawn(async move { crate::admin_helper::usb_stop(Letter) }).await;
			let _ = Cx.update(|Window, Cx| match Done {
				Ok(DeviceId) => {
					log::info!("sidebar: {Letter}: force-stopped USB device ({DeviceId})");
					crate::stopped_drives::add(
						crate::stopped_drives::StoppedDrive { letter: Letter.to_ascii_uppercase(), label: Label, device_id: DeviceId },
						Cx,
					);
					places.update(Cx, |Pl, Cx| Pl.refresh(Cx));
				}
				Err(E) => {
					log::warn!("sidebar: {Letter}: force stop failed: {E}");
					if !E.is_empty() {
						crate::prompt::notice(crate::i18n::t("Güvenle çıkar"), E, Window, Cx);
					}
				}
			});
		})
		.detach();

	}

	pub(crate) fn reconnect_drive(&mut self, Letter: char, DeviceId: String, Window: &mut Window, Cx: &mut Context<Self>) {

		if crate::stopped_drives::busy(Cx).is_some() {
			return;
		}
		let places = self.places.clone();
		let Letter = Letter.to_ascii_uppercase();
		Cx.spawn_in(Window, async move |_, Cx| {
			let _ = Cx.update(|_, Cx| crate::stopped_drives::set_busy(Some(Letter), Cx));
			let Done = Cx.background_executor().spawn(async move { crate::admin_helper::usb_resume(&DeviceId) }).await;
			let _ = Cx.update(|Window, Cx| {
				crate::stopped_drives::set_busy(None, Cx);
				match Done {
					Ok(()) => {
						log::info!("sidebar: {Letter}: reconnected the USB device");
						crate::stopped_drives::remove(Letter, Cx);
						places.update(Cx, |Pl, Cx| Pl.refresh(Cx));
					}
					Err(E) => {
						log::warn!("sidebar: {Letter}: reconnect failed: {E}");
						if !E.is_empty() {
						crate::prompt::notice(crate::i18n::t("Bağlantı kesildi"), E, Window, Cx);
					}
					}
				}
			});
		})
		.detach();

	}

	fn sidebar_item(
		&self,
		Id: ElementId,
		icon: L,
		IconColor: Hsla,
		Label: String,
		Target: Location,
		Active: bool,
		PinIndicator: bool,
		Extra: Option<AnyElement>,
		p: &Palette,
		Cx: &mut Context<Self>,
		ThemeNames: &'static [&'static str],
	) -> impl IntoElement + use<> {
		self.sidebar_item_with_shell_icon(Id, icon, IconColor, Label, Target, Active, PinIndicator, Extra, p, Cx, ThemeNames, None)
	}

	fn tab_folder_icon(&self, location: &Location, WindowsIcons: bool, Cx: &mut Context<Self>) -> Option<std::sync::Arc<gpui::RenderImage>> {

		if WindowsIcons && matches!(location, Location::Home) {
			return self.images.update(Cx, |Images, Cx| Images.shell_icon_ui(fw_core::history::HOME_SHELL_PARSING, 16, Cx));
		}
		let Pack = self.tab_pack_icon(location.path(), Cx);
		let Location::Path(path) = location else { return Pack };
		Pack.or_else(|| {
			self.images.update(Cx, |Images, Cx| {
				if WindowsIcons {
					Images.tab_icon(path.clone(), 16, Cx)
				} else if should_probe_sidebar_path(path) {
					Images.custom_folder_icon_ui(path, 16, Cx)
				} else {
					None
				}
			})
		})

	}

	fn tab_pack_icon(&self, Dir: Option<&Path>, Cx: &mut Context<Self>) -> Option<std::sync::Arc<gpui::RenderImage>> {

		if !matches!(crate::settings::icon_theme(), crate::settings::IconThemePref::Freedesktop) {
			return None;
		}
		let path = Dir.filter(|p| p.parent().is_some() && should_probe_sidebar_path(p))?;
		let Parent = path.parent().unwrap_or_else(|| Path::new(""));
		let Name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
		let E = fw_core::Entry::new(&Name, fw_core::EntryKind::Dir, 0, 0, 0, 0x10 | 0x1);
		let mut Names = crate::icon_theme::special_folder_names(path).to_vec();
		Names.extend_from_slice(crate::icon_theme::FOLDER_NAMES);
		match self.images.update(Cx, |c, Cx| c.themed_or_native_picture(Parent, &E, &Names, crate::image_cache::ICON_PX, true, Cx)) {
			crate::image_cache::PackPicture::Ready(Im) => Some(Im),
			_ => None,
		}

	}

	fn sidebar_item_with_shell_icon(
		&self,
		Id: ElementId,
		icon: L,
		IconColor: Hsla,
		Label: String,
		Target: Location,
		Active: bool,
		PinIndicator: bool,
		Extra: Option<AnyElement>,
		p: &Palette,
		Cx: &mut Context<Self>,
		ThemeNames: &'static [&'static str],
		ShellIcon: Option<&str>,
	) -> impl IntoElement + use<> {

		let Target2 = Target.clone();
		let Target3 = Target.clone();
		let SpringTo = Target.clone();
		let DropDir = Target.path().map(Path::to_path_buf);
		let DropBg = p.selection;
		let DropBorder = p.accent;
		let Rail = self.sidebar_rail;
		let PinRow = PinIndicator && !Rail;
		let InsertHere = DropDir.as_ref().filter(|_| PinRow).and_then(|Dir| {
			let AtEdge = self.pin_insert.as_ref().filter(|(p, _)| p == Dir).map(|(_, After)| *After);
			AtEdge.or_else(|| self.pin_header_drop.as_ref().filter(|p| *p == Dir).map(|_| false))
		});
		let Metrics = crate::settings::explorer_metrics();
		let FromRail = self.in_rail_peek();
		let IconPx = sidebar_icon_px(Cx.global::<crate::settings::Settings>());
		let IconPx = if Rail || FromRail { IconPx.max(RAIL_ICON) } else { IconPx };
		let ReqPx = if IconPx > RAIL_ICON { crate::image_cache::ICON_PX.max(crate::image_cache::ui_px(IconPx as u32)) } else { crate::image_cache::ICON_PX };
		let Themed = if !matches!(crate::settings::icon_theme(), crate::settings::IconThemePref::Freedesktop) {
			None
		} else if let Some(path) = Target.path().filter(|p| should_probe_sidebar_path(p)) {
			let Dir = path.parent().unwrap_or_else(|| std::path::Path::new(""));
			let Name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
			let folder = ThemeNames == crate::icon_theme::FOLDER_NAMES;
			let Kind = if folder { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File };
			let E = fw_core::Entry::new(&Name, Kind, 0, 0, 0, if folder { 0x10 | 0x1 } else { 0x20 });
			let mut Names: Vec<&'static str> = if folder {
				crate::icon_theme::special_folder_names(path).to_vec()
			} else if ThemeNames.is_empty() {
				crate::icon_theme::special_folder_names(path).to_vec()
			} else {
				ThemeNames.to_vec()
			};
			if folder {
				Names.extend_from_slice(crate::icon_theme::FOLDER_NAMES);
			}
			match self.images.update(Cx, |c, Cx| c.themed_or_native_picture(Dir, &E, &Names, ReqPx, false, Cx)) {
				crate::image_cache::PackPicture::Ready(Im) => Some(Im),
				_ => None,
			}
		} else if !ThemeNames.is_empty() {
			let Pack = crate::settings::icon_theme_pack();
			match self.images.update(Cx, |c, Cx| c.pack_picture_for_names(&Pack, ThemeNames, ReqPx, Cx)) {
				crate::image_cache::PackPicture::Ready(Im) => Some(Im),
				_ => None,
			}
		} else {
			None
		};
		let LensKey = (Active && self.sidebar_lens && !self.sidebar_lens_claimed.replace(true)).then(|| crate::glass::key_of(&Target));
		let Fluent = Active && LensKey.is_none();
		let Letter = Target3.path().filter(|_| Rail).and_then(|p| {
			let s = p.to_str()?;
			let B = s.as_bytes();
			(B.len() <= 3 && B.len() >= 2 && B[1] == b':' && B[0].is_ascii_alphabetic()).then(|| (B[0] as char).to_ascii_uppercase())
		});
		let WindowsTheme = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let (Compact, Medium, ExtraCompact, TextPercent) = {
			let s = Cx.global::<crate::settings::Settings>();
			(s.sidebar_compact || s.sidebar_extra_compact, s.sidebar_medium && !s.sidebar_compact && !s.sidebar_extra_compact, s.sidebar_extra_compact, s.sidebar_text_percent)
		};
		let TextScale = if TextPercent == 0 { 1. } else { f32::from(TextPercent.clamp(75, 125)) / 100. };
		let RowH = sidebar_row_height(sidebar_row_base_height(Metrics, WindowsTheme, Rail, FromRail), Compact, Medium, ExtraCompact);
		let Gap = if WindowsTheme { 4. } else { 8. };
		let PeekTextW = (self.sidebar_w - (RAIL_W + IconPx) / 2. - Gap - if WindowsTheme { 8. + crate::settings::text_rem() / 2. } else { crate::settings::text_rem() }).max(0.);
		let PinTarget = if PinIndicator && !Rail && WindowsTheme && (Target.path().is_some() || matches!(Target, Location::RecycleBin)) {
			Some(Target.clone())
		} else {
			None
		};
		let Even = |v: f32| (v / 2.).round() * 2.;
		let PinBox = Even(if Metrics { 24. } else { 28. } * TextScale).min(RowH - if Compact { 4. } else if Medium { 6. } else { 8. });
		let PinGap = (RowH - PinBox) / 2.;
		let PinIcon = Even(16. * TextScale).min(if ExtraCompact { PinBox } else { f32::INFINITY });
		let PinAtEdge = PinTarget.is_some();
		let PinLabel = Label.clone();
		let PinId = Id.clone();
		let EjectLetter = if Rail || !Cx.global::<crate::settings::Settings>().sidebar_eject_button {
			None
		} else {
			Target.path().and_then(|path| self.ejectable_drive(path, Cx))
		};
		let EjectId = Id.clone();
		let EjectHover = p.pressed;
		let WindowsIcons = WindowsTheme || Cx.global::<crate::settings::Settings>().sidebar_windows_icons;
		let WindowsHome = WindowsIcons && matches!(&Target, Location::Home);
		let RecycleIconWatch = WindowsIcons && matches!(&Target, Location::RecycleBin);
		let ShellIcon = if WindowsIcons {
			let IconPx = IconPx as u32;
			match &Target {
				Location::Home => self.images.update(Cx, |Images, Cx| Images.shell_icon_ui(fw_core::history::HOME_SHELL_PARSING, IconPx, Cx)),
				Location::RecycleBin => {
					let State = crate::places::recycle_icon_state(self.places.read(Cx).recycle_full);
					self.images.update(Cx, |Images, Cx| {
						Images.shell_icon_state_ui("::{645ff040-5081-101b-9f08-00aa002f954e}", IconPx, State, Cx)
					})
				}
				_ => {
					let Parsing = ShellIcon
						.map(str::to_string)
						.or_else(|| Target.path().filter(|p| should_probe_sidebar_path(p)).map(|path| path.to_string_lossy().into_owned()))
						.or_else(|| match &Target {
							Location::Shell { parsing: Parsing, .. } => Some(Parsing.clone()),
							_ => None,
						});
					Parsing.and_then(|path| {
						self.images.update(Cx, |Images, Cx| {
							Images.shell_icon_ui(&path, IconPx, Cx)
						})
					})
				}
			}
		} else if Themed.is_none() && ThemeNames == crate::icon_theme::FOLDER_NAMES {
			let IconPx = IconPx as u32;
			Target.path().and_then(|path| {
				self.images.update(Cx, |Images, Cx| Images.custom_folder_icon_ui(path, IconPx, Cx))
			})
		} else {
			None
		};
		let TagDot = Target3.path().filter(|p| p.parent().is_some()).and_then(|p| crate::tags::first_color(p, Cx));
		let KbIx = {
			let mut Rows = self.sidebar_kb_rows.borrow_mut();
			Rows.push(Target.clone());
			Rows.len() - 1
		};
		let KbRinged = self.sidebar_kb_ring == Some(KbIx);
		h_flex()
			.id(Id)
			.role(Role::ListItem)
			.aria_label(Label.clone())
			.aria_selected(Active)
			.flex_shrink_0()
			.min_h(px(RowH))
			.when(WindowsTheme, |D| D.pl(if Rail { px(8.) } else { px(24.) }).pr(if PinAtEdge { px(PinGap) } else { px(8.) }))
			.when(!WindowsTheme, |D| D.px_2())
			.when(FromRail, |D| D.pl(px(rail_peek_icon_pad(WindowsTheme, IconPx, crate::settings::text_rem()))))
			.when(!Compact && !Medium, |D| D.py_1())
			.when(Medium, |D| D.py(px(2.)))
			.when(!Rail, |D| D.gap(px(Gap)))
			.items_center()
			.when(Rail, |D| D.justify_center())
			.rounded(if self.sidebar_lens { crate::glass::row_radius(32.) } else { theme::RADIUS_SM })
			.map(|D| if Metrics { D.text_size(px(12.)) } else { D.text_sm() })
			.when(TextPercent != 0, |D| {
				if Metrics { D.text_size(px(12. * TextScale)) } else { D.text_size(px(14. * TextScale)).line_height(px((20. * TextScale).round())) }
			})
			.relative()
			.when(Fluent, |D| D.bg(p.selection).child(theme::selection_pill(p)))
			.when(KbRinged, |D| D.child(div().absolute().inset_0().rounded(theme::RADIUS_SM).border_2().border_color(p.accent)))
			.when(LensKey.is_some() && crate::glass::lens_phase(self.glass_hwnd, crate::glass::SLOT_SIDEBAR) != crate::glass::LensPhase::Rest, |D| {
				D.child(crate::glass::lens_stand_in(p.dark, if ExtraCompact { RowH } else { 32. }))
			})
			.when_some(LensKey, |D, Key| D.child(crate::glass::lens_probe(crate::glass::SLOT_SIDEBAR, Key)))
			.when(!Active, |D| D.hover(|s| s.bg(p.hover)))
			.child(
				div()
					.relative()
					.flex_shrink_0()
					.child(match Themed {
						Some(Picture) if Picture.frame_count() > 1 => img(Picture).size(px(IconPx)).object_fit(ObjectFit::Contain).flex_shrink_0().id("anim-icon").into_any_element(),
						Some(Picture) => img(Picture).size(px(IconPx)).object_fit(ObjectFit::Contain).flex_shrink_0().into_any_element(),
						None => match ShellIcon {
							Some(Image) => img(Image).size(px(IconPx)).into_any_element(),
							None if WindowsHome => crate::icons::windows_home_icon(px(IconPx)),
							None => Icon::new(icon).size(px(IconPx)).text_color(IconColor).into_any_element(),
						},
					})
					.when_some(TagDot, |D, c| D.child(crate::tags::corner_dot(c, p.card_bg)))
					.when_some(Letter, |D, L| {
						D.child(
							div()
								.absolute()
								.right(px(-9.))
								.bottom(px(-7.))
								.min_w(px(15.))
								.h(px(15.))
								.px(px(2.))
								.flex()
								.items_center()
								.justify_center()
								.rounded(px(4.))
								.bg(p.sidebar_bg)
								.border_1()
								.border_color(p.border)
								.text_size(px(11.))
								.line_height(px(13.))
								.font_weight(FontWeight::BOLD)
								.text_color(p.text)
								.child(L.to_string()),
						)
					}),
			)
			.child({
				let Text = v_flex()
					.overflow_hidden()
					.child(div().whitespace_nowrap().overflow_hidden().text_ellipsis().when(EjectLetter.is_some(), |D| D.pr(px(22.))).when(crate::i18n::active().is_rtl(), |D| D.flex()).child(Label))
					.children(Extra);
				if Rail { div().w(px(0.)).overflow_hidden().invisible().child(Text.w(px(PeekTextW))) } else { Text.flex_1() }
			})
			.when_some(PinTarget, |D, location| {
				let PinTitle = PinLabel.clone();
				D.child(
					div()
						.id((PinId.clone(), "unpin"))
						.size(px(PinBox))
						.flex()
						.items_center()
						.justify_center()
						.rounded(theme::RADIUS_SM)
						.hover(|s| s.bg(p.hover))
						.on_click(Cx.listener(move |This, _, Window, Cx| {
							Cx.stop_propagation();
							if let Some(path) = location.path() {
								This.confirm_unpin(path.to_path_buf(), PinTitle.clone(), Window, Cx);
							} else if matches!(location, Location::RecycleBin) {
								crate::settings::update(Cx, |s| s.sidebar_recycle_place = crate::settings::SidebarRecyclePlace::Bottom);
							}
						}))
						.child(
							Icon::new(L::Pin)
								.size(px(PinIcon))
								.text_color(p.text_tertiary)
								.rotate(radians(-0.35)),
						),
				)
			})
			.when_some(EjectLetter, |D, Letter| {
				D.child(
					div()
						.id((EjectId.clone(), "eject"))
						.absolute()
						.right(px(if WindowsTheme { 8. } else { 6. }))
						.top(px(if ExtraCompact { 0. } else { 4. }))
						.size(px(if ExtraCompact { RowH.min(24.) } else { 24. }))
						.flex()
						.items_center()
						.justify_center()
						.rounded(theme::RADIUS_SM)
						.hover(move |s| s.bg(EjectHover))
						.tooltip(|_, Cx| fw_ui::tooltip::label(crate::i18n::t("Güvenle çıkar"), Cx))
						.on_click(Cx.listener(move |This, _, Window, Cx| {
							Cx.stop_propagation();
							This.eject_drive(Letter, Window, Cx);
						}))
						.child(Icon::new(L::Eject).size(icon::SM).text_color(p.text_tertiary)),
				)
			})
			.on_click(Cx.listener(move |This, Ev: &ClickEvent, Window, Cx| {
				let On = Cx.global::<crate::settings::Settings>().sidebar_in_new_tab;
				if !Ev.modifiers().control && !This.click_opens_tab(On, &Target, Cx) {
					This.navigate(Target.clone(), Window, Cx);
				} else if Ev.click_count() < 2 {
					This.open_place_tab(Target.clone(), Ev.modifiers().shift, Window, Cx);
				}
			}))
			.when(RecycleIconWatch, |D| {
				D.on_hover(Cx.listener(|This, Hovered: &bool, _, Cx| {
					This.places.update(Cx, |places, Cx| places.set_recycle_icon_hovered(*Hovered, Cx));
				}))
			})
			.when_some(Target3.path().map(Path::to_path_buf), |D, path| {
				D.on_mouse_down(
					MouseButton::Right,
					Cx.listener(move |This, _: &MouseDownEvent, Window, Cx| {
						Cx.stop_propagation();
						This.sidebar_menu(path.clone(), Window, Cx);
					}),
				)
			})
			.when(crate::network_menu::is_network_root(&Target3), |D| {
				D.on_mouse_down(
					MouseButton::Right,
					Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
						Cx.stop_propagation();
						This.network_menu(Window, Cx);
					}),
				)
			})
			.when(matches!(Target3, Location::Home), |D| {
				D.on_mouse_down(
					MouseButton::Right,
					Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
						Cx.stop_propagation();
						This.home_menu(Window, Cx);
					}),
				)
			})
			.when(matches!(Target3, Location::Downloads), |D| {
				D.on_mouse_down(
					MouseButton::Right,
					Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
						Cx.stop_propagation();
						This.hd_menu(Window, Cx);
					}),
				)
			})
			.when_some(if let Location::Tag(Id) = Target3 { Some(Id) } else { None }, |D, Id| {
				D.on_mouse_down(MouseButton::Right, move |_: &MouseDownEvent, Window, Cx| {
					Cx.stop_propagation();
					if let Some(Items) = crate::tags::sidebar_menu(Id, &Cx.global::<crate::tags::Tags>().0) {
						crate::fluent_menu::show_context(crate::fluent_menu::Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);
					}
				})
			})
			.when(matches!(Target3, Location::RecycleBin), |D| {
				D.on_mouse_down(
					MouseButton::Right,
					Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
						Cx.stop_propagation();
						This.recycle_menu(Window, Cx);
					}),
				)
			})
			.on_mouse_down(
				MouseButton::Middle,
				Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| This.open_place_tab(Target2.clone(), Ev.modifiers.shift, Window, Cx)),
			)
			.when_some(DropDir, |D, Dir| {
				let row = Dir.clone();
				let CueDir = Dir.clone();
				let SpringDir = Dir.clone();
				let slot = crate::spring_load::Slot::Sidebar(Cx.entity().entity_id(), KbIx);
				let IsOpen = self.active_tab().read(Cx).location().path().is_some_and(|Cur| crate::spring_load::same_path(Cur, &Dir));
				D.drag_over::<ExternalPaths>(move |s, _, _, Cx| if InsertHere.is_some() { s } else { s.bg(crate::spring_load::cue(slot, &CueDir, DropBg, DropBorder, Cx)).border_1().border_color(DropBorder) })
					.on_drag_move::<ExternalPaths>(crate::folder_view::drop_effect_over(Dir.clone()))
					.on_drag_move::<ExternalPaths>({
						let Ws = Cx.entity().downgrade();
						move |Ev, Window, Cx| {
							let Open = {
								let (Ws, To) = (Ws.clone(), SpringTo.clone());
								move |Window: &mut Window, Cx: &mut App| {
									let _ = Ws.update(Cx, |Ws, Cx| Ws.navigate(To.clone(), Window, Cx));
								}
							};
							let Inside = Ev.bounds.contains(&Ev.event.position) && !IsOpen && InsertHere.is_none();
							crate::spring_load::hover(slot, &SpringDir, Ev, Inside, Window, Cx, &Open);
						}
					})
					.when(PinRow, |D| {
						D.on_drag_move::<ExternalPaths>(Cx.listener(move |This, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| This.pin_insert_over(&row, Ev, Cx)))
					})
					.on_drop(Cx.listener(move |This, Paths: &ExternalPaths, _, Cx| match This.pin_insert.take() {
						Some((At, After)) if At == Dir => This.pin_dropped_at(Paths, &At, After, Cx),
						_ => drop_files(Paths, Dir.clone(), Cx),
					}))
			})
			.when_some(InsertHere, |D, After| {
				D.child(
					div()
						.absolute()
						.left(px(8.))
						.right(px(8.))
						.h(px(2.))
						.rounded_full()
						.bg(DropBorder)
						.when(After, |D| D.bottom(px(-2.)))
						.when(!After, |D| D.top(px(-2.))),
				)
			})
			.when(matches!(Target3, Location::RecycleBin), |D| {
				D.drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(DropBg).border_1().border_color(DropBorder))
					.on_drag_move::<ExternalPaths>(|Ev, _, _| {
						if Ev.bounds.contains(&Ev.event.position) {
							gpui_platform_windows::dnd_hint::set(gpui_platform_windows::dnd_hint::MOVE);
						}
					})
					.on_drop(|Paths: &ExternalPaths, _, Cx| {
						let Items = recycle_drop_items(Paths.paths());
						log::info!("sidebar: {} item(s) dropped on the Recycle Bin", Items.len());
						if !Items.is_empty() {
							crate::status_center::delete(Cx, Items, false);
						}
					})
			})

	}

	fn pinned_recycle_item(&self, p: &Palette, Cx: &mut Context<Self>) -> impl IntoElement + use<> {

		let Len = self.places.read(Cx).pinned.len();
		let Position = Cx.global::<crate::settings::Settings>().recycle_pin_position.unwrap_or(Len).min(Len);
		let Active = self.active_tab().read(Cx).location() == &Location::RecycleBin;
		let Accent = p.accent;
		let item = self.sidebar_item(
			"sb-recycle".into(), L::Trash, p.accent, t!("Geri Dönüşüm Kutusu").into(),
			Location::RecycleBin, Active, true, None, p, Cx, &["user-trash"],
		);
		div().id("sb-recycle-pin-wrap").flex_shrink_0()
			.on_drag(RecyclePinDrag { ix: Position }, |D, _, _, Cx| Cx.new(|_| D.clone()))
			.drag_over::<PinDrag>(move |s, D, _, _| {
				if D.ix < Position { s.border_b_2().border_color(Accent) } else { s.border_t_2().border_color(Accent) }
			})
			.on_drop(Cx.listener(|This, D: &PinDrag, _, Cx| This.move_sidebar_pin(Some(&D.path), None, Cx)))
			.child(item)

	}

	#[cfg(windows)]
	fn cloud_accounts(&self, accounts: crate::hyperdrive::Accounts, p: &Palette, RowH: f32, Cx: &Context<Self>) -> Option<AnyElement> {

		use crate::hyperdrive::Accounts;
		use fw_core::hyperdrive::CloudPath;
		let Label = match &accounts {
			Accounts::Hidden => return None,
			Accounts::Loading => t!("hyperdrive hesapları yükleniyor…"),
			Accounts::Failed => t!("hyperdrive hesapları okunamadı"),
			Accounts::Ready(Names) if Names.is_empty() => t!("hyperdrive hesabı yok"),
			Accounts::Ready(_) => t!("hyperdrive hesapları"),
		};
		let (Rail, FromRail) = (self.sidebar_rail, self.in_rail_peek());
		let s = Cx.global::<crate::settings::Settings>();
		let Explorer = s.windows_file_explorer_theme;
		let Scale = if s.sidebar_text_percent == 0 { 1. } else { f32::from(s.sidebar_text_percent.clamp(75, 125)) / 100. };
		let Size = if crate::settings::explorer_metrics() { 12. } else { 14. };
		let PlaceIcon = sidebar_icon_px(s);
		let row = || h_flex().flex_shrink_0().min_h(px(RowH)).items_center()
			.when(Rail, |D| D.justify_center())
			.when(Explorer && !Rail, |D| D.pl(px(24.)).pr(px(8.)))
			.when(!Explorer || Rail, |D| D.px_2())
			.gap(if Explorer { px(4.) } else { px(8.) });
		let Text = || div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis();
		let Loading = matches!(accounts, Accounts::Loading);
		let Tip = match &accounts {
			Accounts::Failed => format!("{Label} · {}", t!("Yeniden dene")),
			Accounts::Ready(Names) if Names.is_empty() => format!("{Label} · {}", t!("hyperdrive hesaplarını yenile")),
			Accounts::Ready(_) => t!("hyperdrive hesaplarını yenile").to_string(),
			_ => Label.to_string(),
		};
		let mut List = v_flex().flex_shrink_0().child(
			row().id("sb-hyperdrive-refresh").text_color(p.text_secondary).text_size(px(12. * Scale))
				.aria_label(Tip.clone())
				.tooltip(move |_, Cx| fw_ui::tooltip::text(Tip.clone(), Cx))
				.when(!Loading, |D| D.role(Role::Button).rounded(theme::RADIUS_SM).cursor_pointer()
					.hover(|s| s.bg(p.hover)).on_click(|_, _, Cx| crate::hyperdrive::refresh(true, Cx)))
				.when(!Rail, |D| D.child(Text().child(Label)))
				.child(Icon::new(if Loading { L::LoaderCircle } else { L::RefreshCw }).size(px(16.))),
		);
		let Extra = crate::hyperdrive::mount::extra_rows(&accounts);
		let Names: &[String] = match &accounts { Accounts::Ready(Names) => Names, _ => &[] };
		if matches!(accounts, Accounts::Ready(_)) {
			let Add = t!("hyperdrive hesabı ekle");
			List = List.child(
				row().when(FromRail, |D| D.pl(px(rail_peek_icon_pad(Explorer, PlaceIcon, crate::settings::text_rem()))))
					.id("sb-hyperdrive-add").role(Role::Button).aria_label(Add)
					.tooltip(move |_, Cx| fw_ui::tooltip::text(Add, Cx))
					.rounded(theme::RADIUS_SM).cursor_pointer().hover(|s| s.bg(p.hover))
					.on_click(|_, w, Cx| crate::hyperdrive::account::show(w, Cx))
					.child(Icon::new(L::Plus).size(px(PlaceIcon)).text_color(p.accent))
					.when(!Rail, |D| D.child(Text().text_size(px(Size * Scale)).text_color(p.text).child(Add))),
			);
		}
		if !Names.is_empty() || !Extra.is_empty() {
			let Active = self.active_tab().read(Cx).location().cloud_address().and_then(CloudPath::parse);
			for (I, Name) in Names.iter().chain(&Extra).enumerate() {
				let Root = CloudPath::root(Name).filter(|_| I < Names.len());
				let Tip = if fw_core::hyperdrive::drive_letter(Name) {
					t!("rclone tek harfli hesap adını sürücü harfi olarak okur. Bu hesabı hyperdrive ile kullanmak için rclone'da yeniden adlandırın.").to_string()
				} else {
					Name.clone()
				};
				let IconPx = if Rail || FromRail { PlaceIcon.max(RAIL_ICON) } else { PlaceIcon };
				let Account = row().when(FromRail, |D| D.pl(px(rail_peek_icon_pad(Explorer, IconPx, crate::settings::text_rem()))))
						.id(("sb-hyperdrive", I)).role(Role::ListItem).aria_label(Name.clone())
						.when(Root.is_none(), |D| D.opacity(0.5))
						.when(Active.as_ref().is_some_and(|A| A.remote() == Name), |D| D.bg(p.selection))
						.when_some(Root, |D, Root| D.cursor_pointer().hover(|s| s.bg(p.hover))
							.on_click(Cx.listener(move |This, _, Window, Cx| {
								This.navigate(Location::Path(Root.address()), Window, Cx);
								This.focus_active(Window, Cx);
							})))
						.tooltip(move |_, Cx| fw_ui::tooltip::text(Tip.clone(), Cx))
						.child(Icon::new(L::Cloud).size(px(IconPx)).text_color(p.accent))
						.when(!Rail, |D| D.child(Text().text_size(px(Size * Scale)).text_color(p.text).child(Name.clone())));
				if let Some(Control) = crate::hyperdrive::mount::control(Name) {
					let Tip = Control.label(Name);
					let icon = if Control.busy() { L::LoaderCircle } else if Control.letter.is_some() { L::Eject } else { L::HardDrive };
					let Name = Name.clone();
					let Button = h_flex().id(("sb-hyperdrive-drive", I)).role(Role::Button).aria_label(Tip.clone())
						.justify_center().gap_1().min_h(px(RowH)).px_2().flex_shrink_0().rounded(theme::RADIUS_SM)
						.text_color(p.text_secondary).text_size(px(12. * Scale))
						.tooltip(move |_, Cx| fw_ui::tooltip::text(Tip.clone(), Cx))
						.when(!Control.busy(), |D| D.cursor_pointer().hover(|s| s.bg(p.hover))
							.on_click(move |_, w, Cx| Control.click(&Name, w, Cx)))
						.when_some(Control.letter.filter(|_| !Rail), |D, Letter| D.child(format!("{Letter}:")))
						.child(Icon::new(icon).size(px(15.)));
					List = List.child(div().flex().when(Rail, |D| D.flex_col())
						.child(Account.when(!Rail, |D| D.flex_1().min_w_0())).child(Button));
				} else {
					List = List.child(Account);
				}
			}
		}
		Some(List.into_any_element())

	}

	fn render_sidebar(&mut self, p: &Palette, Cx: &mut Context<Self>) -> impl IntoElement + use<> {

		self.sidebar_kb_rows.borrow_mut().clear();
		let Changes = crate::addons::CHANGES.load(std::sync::atomic::Ordering::Relaxed);
		if Changes != self.hd_seen {
			self.hd_seen = Changes;
			self.hd_installed = crate::addons::installed(crate::hyperdownload::ID).is_some();
		}
		let Cur = self.active_tab().read(Cx).location().clone();
		let places = self.places.read(Cx);
		let pinned = places.pinned.clone();
		let SideHidden = &Cx.global::<crate::settings::Settings>().hidden_places;
		let Drives: Vec<_> = places
			.drives
			.iter()
			.filter(|D| !SideHidden.iter().any(|h| h.eq_ignore_ascii_case(&D.root.to_string_lossy())))
			.cloned()
			.collect();
		let PlacesLoaded = places.loaded;
		let Rail = self.sidebar_rail;
		let RailPeek = self.in_rail_peek();
		let RailLayout = Rail || RailPeek;
		let ExplorerLook = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let (Compact, Medium, ExtraCompact) = {
			let s = Cx.global::<crate::settings::Settings>();
			(s.sidebar_compact || s.sidebar_extra_compact, s.sidebar_medium && !s.sidebar_compact && !s.sidebar_extra_compact, s.sidebar_extra_compact)
		};
		let BelowDivider = if Compact { px(0.) } else if Medium { px(4.) } else { px(8.) };
		let FoldedKeys = Cx.global::<crate::settings::Settings>().sidebar_folded.clone();
		let Folded = |K: &str| !Rail && FoldedKeys.iter().any(|F| F == K);
		let SectionDivider = if p.dark || self.glass_shown || theme::light_explorer_uses_material() {
			p.divider
		} else {
			gpui::rgb(0xD1D1D1).into()
		};
		let Colors = scroll::classic(p.dark);
		let BarId = if Rail { "sidebar-scrollbar-rail" } else { "sidebar-scrollbar" };
		let SidebarScroll = self.side_tree.scroll_handle().clone();
		let SidebarScrollable = SidebarScroll.max_offset().y > px(0.);
		let ClassicBar = ExplorerLook && !Rail && SidebarScrollable && fw_win::scrollbars::always_shown();
		let BarRoom = if ClassicBar { f32::from(scroll::CLASSIC_TRACK) } else { 0. };
		let Header = |t: &'static str| {
			if Rail {
				return rail_section_line(ExtraCompact, if ExplorerLook { SectionDivider } else { p.divider });
			}
			let D = div().px_2().font_weight(FontWeight::SEMIBOLD).text_color(p.text_tertiary).when(!t.is_empty(), |D| D.child(t));
			if RailPeek {
				return rail_peek_heading(D, ExtraCompact);
			}
			let D = D
				.pt(px(if ExtraCompact { 4. } else if Compact { 8. } else { 12. }))
				.pb(px(if ExtraCompact { 2. } else { 4. }))
				.text_xs();
			if ExplorerLook { D.flex_shrink_0() } else { D }
		};
		if !Cx.has_active_drag() {
			self.sidebar_ext_drag = false;
			self.pin_insert = None;
			self.pin_drag_dirs.reset();
			self.pin_header_drop = None;
		}
		let ExtDrag = self.sidebar_ext_drag;
		let (DropBg, DropBorder) = (p.selection, p.accent);
		let Metrics = crate::settings::explorer_metrics();
		let mut Col = v_flex()
			.id(if Rail { "sidebar-rail" } else { "sidebar" })
			.role(Role::List)
			.aria_label(t!("Kenar çubuğu"))
			.w_full()
			.flex_1()
			.min_h_0()
			.when((!Metrics || RailLayout) && !ExtraCompact, |D| D.gap_0p5())
			.overflow_y_scroll()
			.track_scroll(&SidebarScroll)
			.when(ExplorerLook && !Rail, |D| D.pl(px(2.)).pr_2().py_2().scrollbar_width(px(BarRoom)))
			.when(ExplorerLook && Rail, |D| D.px(px(2.)).py_2())
			.when(!ExplorerLook, |D| D.px_2().py_1())
			.on_drag_move::<ExternalPaths>(Cx.listener(|This, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| {
				if !This.sidebar_ext_drag {
					This.sidebar_ext_drag = true;
					Cx.notify();
				}
				let (Top, Bottom, At) = (f32::from(Ev.bounds.top()), f32::from(Ev.bounds.bottom()), Ev.event.position);
				let Inside = Ev.bounds.contains(&At);
				This.sidebar_drag_edge(drag_edge(Inside, Top, Bottom, f32::from(At.y)), Cx);
			}));
		let mut Head = v_flex()
			.id("sidebar-pins")
			.w_full()
			.when((!Metrics || RailLayout) && !ExtraCompact, |D| D.gap_0p5())
			.when(ExplorerLook, |D| D.flex_shrink_0())
			.on_drop(Cx.listener(|This, D: &bookmarks_bar::BookmarkDrag, _, Cx| This.pin_bookmark(D, Cx)))
			.on_drag_move::<ExternalPaths>(Cx.listener(|This, _: &DragMoveEvent<ExternalPaths>, _, Cx| {
				if !This.sidebar_ext_drag {
					This.sidebar_ext_drag = true;
					Cx.notify();
				}
			}));
		Head = Head.child(self.sidebar_item(
			"sb-home".into(),
			if fw_core::history::HOME_AS_THIS_PC.load(std::sync::atomic::Ordering::Relaxed) { L::Monitor } else { L::House },
			p.accent,
			crate::i18n::td(&Location::Home.title()).into(),
			Location::Home,
			Cur == Location::Home,
			false,
			None,
			p,
			Cx,
			&["user-home", "folder-home"],
		));
		if !RailLayout && ExplorerLook {
			Head = Head.child(div().mx_2().mt(px(if ExtraCompact { 4. } else { 8. })).mb(BelowDivider).h(px(1.)).flex_shrink_0().bg(SectionDivider));
		}
		let PinsFolded = Folded("pinned");
		let PinHeading = if Cx.global::<crate::settings::Settings>().projects_on && !Rail {
			self.project_heading(Header(""), p, Cx)
		} else {
			Header(t!("Sabitlenenler"))
		};
		let PinHeader = self.sidebar_fold(PinHeading, t!("Sabitlenenler"), "pinned", PinsFolded, Rail, p, Cx);
		let pinned = if PinsFolded { Vec::new() } else { pinned };
		let FirstPin = pinned.first().map(|F| F.path.clone());
		let NonePinned = FirstPin.is_none();
		Head = Head.child(
			div()
				.id("sb-pin-header")
				.flex_shrink_0()
				.rounded(theme::RADIUS_SM)
				.child(PinHeader)
				.drag_over::<ExternalPaths>(move |s, _, _, _| if NonePinned { s.bg(DropBg) } else { s })
				.on_drag_move::<ExternalPaths>(Cx.listener(move |This, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| {
					let Over = Ev.bounds.contains(&Ev.event.position) && This.drag_has_dir(Ev, Cx);
					if Over {
						gpui_platform_windows::dnd_hint::set(gpui_platform_windows::dnd_hint::LINK);
					}
					let Want = if Over { FirstPin.clone() } else { None };
					if This.pin_header_drop != Want {
						This.pin_header_drop = Want;
						Cx.notify();
					}
				}))
				.on_drop(Cx.listener(|This, Paths: &ExternalPaths, _, Cx| match This.pin_header_drop.take() {
					Some(First) => This.pin_dropped_at(Paths, &First, false, Cx),
					None => This.pin_dropped(Paths, Cx),
				})),
		);
		let Accent = p.accent;
		let (HdTop, RecyclePlace, RecycleShown, RecyclePosition) = {
			let s = Cx.global::<crate::settings::Settings>();
			(
				self.hd_installed && s.hd_pinned_top,
				s.sidebar_recycle_place,
				!s.sidebar_hidden.iter().any(|K| K == "recycle"),
				s.recycle_pin_position,
			)
		};
		let BinLayout = sidebar_bin_layout(RecyclePlace, RecycleShown, self.hd_installed, HdTop);
		let mut ShownElsewhere = pinned.iter().any(|F| Cur == Location::Path(F.path.clone()));
		let Labels = {
			let Names = &Cx.global::<crate::settings::Settings>().pinned_names;
			let Named: Vec<(String, &std::path::Path)> = pinned.iter().map(|F| (crate::places::pin_title(F, Names), F.path.as_path())).collect();
			crate::places::pin_labels(&Named)
		};
		let mut RecycleItem = BinLayout.recycle_in_pinned.then(|| self.pinned_recycle_item(p, Cx).into_any_element());
		for (I, F) in pinned.into_iter().enumerate() {
			if RecyclePosition == Some(I) {
				Head = Head.children(RecycleItem.take());
			}
			let Loc = Location::Path(F.path.clone());
			let Active = Cur == Loc;
			let Title = Labels[I].clone();
			let Drag = PinDrag { ix: I, path: F.path.clone(), title: Title.clone().into() };
			let TargetPath = F.path.clone();
			let RecycleTarget = F.path.clone();
			let item = self.sidebar_item(("sb-pin", I).into(), F.icon, p.accent, Title, Loc, Active, true, None, p, Cx, crate::icon_theme::FOLDER_NAMES);
			Head = Head.child(
				div()
					.id(("sb-pin-wrap", I))
					.when(ExplorerLook, |D| D.flex_shrink_0())
					.on_drag(Drag, |D: &PinDrag, _, _, Cx| Cx.new(|_| D.clone()))
					.drag_over::<PinDrag>(move |s, D: &PinDrag, _, _| {
						if D.ix < I { s.border_b_2().border_color(Accent) } else { s.border_t_2().border_color(Accent) }
					})
					.on_drop(Cx.listener(move |This, D: &PinDrag, _, Cx| This.move_sidebar_pin(Some(&D.path), Some(&TargetPath), Cx)))
					.drag_over::<RecyclePinDrag>(move |s, D: &RecyclePinDrag, _, _| {
						if D.ix <= I { s.border_b_2().border_color(Accent) } else { s.border_t_2().border_color(Accent) }
					})
					.on_drop(Cx.listener(move |This, _: &RecyclePinDrag, _, Cx| This.move_sidebar_pin(None, Some(&RecycleTarget), Cx)))
					.drag_over::<bookmarks_bar::BookmarkDrag>(move |s, _, _, _| s.border_t_2().border_color(Accent))
					.on_drop(Cx.listener(|This, D: &bookmarks_bar::BookmarkDrag, _, Cx| This.pin_bookmark(D, Cx)))
					.child(item),
			);
		}
		if HdTop {
			Head = Head.child(self.sidebar_item(
				"sb-downloads".into(),
				L::ArrowDownToLine,
				crate::downloads_view::ember(),
				"hyperdownload".into(),
				Location::Downloads,
				Cur == Location::Downloads,
				false,
				None,
				p,
				Cx,
				&["folder-downloads", "user-downloads"],
			));
		}
		Head = Head.children(RecycleItem);
		if ExtDrag && Rail {
			Head = Head.child(
				h_flex()
					.id("sb-pin-drop")
					.min_h(px(32.))
					.px_2()
					.gap_2()
					.items_center()
					.rounded(theme::RADIUS_SM)
					.border_1()
					.border_dashed()
					.border_color(p.divider)
					.text_sm()
					.text_color(p.text_tertiary)
					.child(Icon::new(L::Pin).size(icon::MD))
					.when(!Rail, |D| D.child(t!("Sabitlemek için buraya bırakın")))
					.drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(DropBg).border_color(DropBorder))
					.on_drop(Cx.listener(|This, Paths: &ExternalPaths, _, Cx| This.pin_dropped(Paths, Cx))),
			);
		}
		let Recent = Cx.global::<crate::settings::Settings>().sidebar_recent;
		if Recent > 0 && !Rail {
			let List = crate::folder_history::listed(Recent, &self.current_pins(Cx));
			if List.is_none() {
				Cx.spawn(async move |This, Cx| {
					Cx.background_spawn(async { crate::folder_history::load() }).await;
					let _ = This.update(Cx, |_, Cx| Cx.notify());
				})
				.detach();
			}
			let mut List = List.unwrap_or_default();
			if !List.is_empty() {
				Head = Head.child(self.sidebar_fold(Header(t!("Son klasörler")), t!("Son klasörler"), "recent", Folded("recent"), Rail, p, Cx));
			}
			if Folded("recent") {
				List.clear();
			}
			let Named: Vec<(String, &Path)> = List
				.iter()
				.map(|F| (fw_win::localized::label_if_known(F).map_or_else(|| fw_core::history::display_name(F), |L| L.to_string()), F.as_path()))
				.collect();
			for (I, Name) in crate::places::pin_labels(&Named).into_iter().enumerate() {
				let Loc = Location::Path(List[I].clone());
				let Active = Cur == Loc && !self.shows_tree(Rail);
				let Tip: SharedString = List[I].to_string_lossy().into_owned().into();
				Head = Head.child(
					div()
						.id(Tip.clone())
						.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
						.child(self.sidebar_item(("sb-recent", I).into(), L::Folder, p.accent, Name, Loc, Active, false, None, p, Cx, crate::icon_theme::FOLDER_NAMES)),
				);
			}
		}
		let PinsApart = self.shows_tree(Rail) && !ExplorerLook;
		if ExplorerLook && !PinsApart && !RailLayout {
			Head = Head.child(div().mx_2().mt(px(if ExtraCompact { 4. } else { 8. })).mb(BelowDivider).h(px(1.)).flex_shrink_0().bg(SectionDivider));
		}
		let PinsTop = if PinsApart {
			Some(
				Head.px_2()
					.pt_1()
					.pb_1()
					.flex_shrink_0()
					.max_h(relative(0.45))
					.overflow_y_scroll()
					.border_b_1()
					.border_color(if ExplorerLook { SectionDivider } else { p.divider }),
			)
		} else {
			Col = Col.child(Head);
			None
		};
		let (WithGroups, GroupShown) = self.append_sidebar_groups(Col, &Cur, Rail, RailPeek, p, Cx);
		Col = WithGroups;
		ShownElsewhere |= GroupShown;
		let Hidden = Cx.global::<crate::settings::Settings>().sidebar_hidden.clone();
		let Shown = |K: &str| !Hidden.iter().any(|h| h == K);
		let DrivesSection = Shown("drives") && !self.shows_tree(Rail);
		let Drives = if DrivesSection { Drives } else { Vec::new() };
		let DrivesFolded = Folded("drives");
		let Stopped: Vec<crate::stopped_drives::StoppedDrive> =
			if DrivesSection && !Rail && !DrivesFolded { crate::stopped_drives::list(Cx) } else { Vec::new() };
		ShownElsewhere |= !DrivesFolded && Drives.iter().any(|D| Cur == Location::Path(D.root.clone()));
		if Cx.global::<crate::settings::Settings>().sidebar_user_folders {
			let mut Folders: Vec<(String, fw_win::KnownFolder, places::Pinned)> =
				self.places.read(Cx).user_folders.iter().map(|(K, F)| (crate::i18n::td(&F.title), *K, F.clone())).collect();
			let Turkish = crate::i18n::is_tr();
			Folders.sort_by(|(A, ..), (B, ..)| fw_win::dock::startlist::compare(A, B, Turkish));
			if !Folders.is_empty() {
				Col = Col.child(Header(t!("Kullanıcı klasörleri")));
			}
			ShownElsewhere |= Folders.iter().any(|(.., F)| Cur == Location::Path(F.path.clone()));
			for (I, (Name, Known, F)) in Folders.into_iter().enumerate() {
				let Loc = Location::Path(F.path);
				let Active = Cur == Loc;
				let row = self.sidebar_item_with_shell_icon(
					("sb-user", I).into(),
					F.icon,
					p.accent,
					Name,
					Loc,
					Active,
					false,
					None,
					p,
					Cx,
					crate::icon_theme::FOLDER_NAMES,
					Some(Known.this_pc_name()),
				);
				Col = Col.child(row);
			}
		}
		Col = self.append_tree(Col, &Cur, ShownElsewhere, Rail, p, Cx);
		let DrivePlaces: Vec<PathBuf> = if Shown("drives") { Cx.global::<crate::settings::Settings>().drive_places.clone() } else { Vec::new() };
		let NetApart = Shown("network") && Cx.global::<crate::settings::Settings>().sidebar_network_drives_apart;
		let IsNet = |D: &fw_win::drives::Drive| NetApart && D.kind == fw_win::drives::DriveKind::Network;
		if Drives.iter().any(|D| !IsNet(D)) || !DrivePlaces.is_empty() || !Stopped.is_empty() {
			Col = Col.child(self.sidebar_fold(Header(t!("Sürücüler")), t!("Sürücüler"), "drives", DrivesFolded, Rail, p, Cx));
		}
		let NetFolded = Folded("network");
		let Drives: Vec<_> = Drives.into_iter().filter(|D| if IsNet(D) { !NetFolded } else { !DrivesFolded }).collect();
		let DrivePlaces = if DrivesFolded { Vec::new() } else { DrivePlaces };
		let mut NetDriveRows: Vec<AnyElement> = Vec::new();
		let Space = DriveSpace::of(Cx.global::<crate::settings::Settings>());
		for (I, D) in Drives.into_iter().enumerate() {
			let Loc = Location::Path(D.root.clone());
			let Active = Cur == Loc;
			let Bar = Space.lines(&D, p);
			let row = self.sidebar_item(
				("sb-drive", I).into(),
				places::drive_icon(&D),
				p.text_secondary,
				crate::places::drive_name(&D),
				Loc,
				Active,
				false,
				Bar,
				p,
				Cx,
				places::drive_icon_names(D.kind),
			);
			if IsNet(&D) {
				NetDriveRows.push(row.into_any_element());
			} else {
				Col = Col.child(row);
			}
		}
		if !Stopped.is_empty() {
			let Busy = crate::stopped_drives::busy(Cx);
			let AnyBusy = Busy.is_some();
			let TextPercent = Cx.global::<crate::settings::Settings>().sidebar_text_percent;
			let TextScale = if TextPercent == 0 { 1. } else { f32::from(TextPercent.clamp(75, 125)) / 100. };
			let IconPx = sidebar_icon_px(Cx.global::<crate::settings::Settings>());
			let RowH = sidebar_row_height(sidebar_row_base_height(Metrics, ExplorerLook, Rail, RailPeek), Compact, Medium, ExtraCompact);
			for (I, D) in Stopped.into_iter().enumerate() {
				let IsBusy = Busy == Some(D.letter);
				let Label = if D.label.trim().is_empty() {
					format!("{}:", D.letter)
				} else {
					format!("{} ({}:)", D.label.trim(), D.letter)
				};
				let Letter = D.letter;
				let DeviceId = D.device_id;
				let ButtonLabel = if IsBusy { t!("Yeniden bağlanıyor…") } else { t!("Yeniden bağlan") };
				let Button = div()
					.id(("sb-stopped-reconnect", I))
					.flex_shrink_0()
					.h(px((RowH - 8.).clamp(24., 28.)))
					.px(px(8.))
					.flex()
					.items_center()
					.justify_center()
					.rounded(theme::RADIUS_SM)
					.border_1()
					.border_color(p.border)
					.text_size(px(12.))
					.text_color(if AnyBusy { p.text_tertiary } else { p.text })
					.when(!AnyBusy, |B| {
						B.bg(p.hover).cursor_pointer().hover(|s| s.bg(p.pressed)).active(|s| s.bg(p.selection)).on_click(Cx.listener(
							move |This, _, Window, Cx| {
								Cx.stop_propagation();
								This.reconnect_drive(Letter, DeviceId.clone(), Window, Cx);
							},
						))
					})
					.child(ButtonLabel);
				Col = Col.child(
					h_flex()
						.id(("sb-stopped-drive", I))
						.role(Role::ListItem)
						.aria_label(Label.clone())
						.flex_shrink_0()
						.min_h(px(RowH))
						.when(ExplorerLook, |D| D.pl(px(24.)).pr(px(8.)))
						.when(!ExplorerLook, |D| D.px_2())
						.when(self.in_rail_peek(), |D| D.pl(px(rail_peek_icon_pad(ExplorerLook, IconPx, crate::settings::text_rem()))))
						.when(!Compact && !Medium, |D| D.py_1())
						.when(Medium, |D| D.py(px(2.)))
						.gap(if ExplorerLook { px(4.) } else { px(8.) })
						.items_center()
						.rounded(theme::RADIUS_SM)
						.map(|D| if Metrics { D.text_size(px(12.)) } else { D.text_sm() })
						.when(TextPercent != 0, |D| {
							if Metrics {
								D.text_size(px(12. * TextScale))
							} else {
								D.text_size(px(14. * TextScale)).line_height(px((20. * TextScale).round()))
							}
						})
						.child(
							h_flex()
								.flex_1()
								.min_w_0()
								.items_center()
								.gap(if ExplorerLook { px(4.) } else { px(8.) })
								.opacity(0.55)
								.child(Icon::new(L::HardDrive).size(px(IconPx)).text_color(p.text_secondary))
								.child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().text_color(p.text_secondary).child(Label)),
						)
						.child(Button),
				);
			}
		}
		for (I, path) in DrivePlaces.into_iter().enumerate() {
			let Loc = Location::Path(path.clone());
			let Active = Cur == Loc;
			let Name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
			let icon = crate::places::drive_place_icon(&path, Cx).unwrap_or(L::Folder);
			Col = Col.child(self.sidebar_item(
				("sb-drive-place", I).into(),
				icon,
				p.accent,
				Name,
				Loc,
				Active,
				false,
				None,
				p,
				Cx,
				crate::icon_theme::FOLDER_NAMES,
			));
		}
		let Devices = if sidebar_lists_devices(&Hidden) { self.places.read(Cx).devices.clone() } else { Vec::new() };
		if !Devices.is_empty() {
			Col = Col.child(self.sidebar_fold(Header(t!("Cihazlar")), t!("Cihazlar"), "devices", Folded("devices"), Rail, p, Cx));
		}
		if !Devices.is_empty() && !Folded("devices") {
			for (I, D) in Devices.into_iter().enumerate() {
				let Loc = Location::Shell { parsing: D.parsing.clone(), name: D.name.clone() };
				let Active = Cur == Loc;
				Col = Col.child(self.sidebar_item(("sb-dev", I).into(), L::Usb, p.text_secondary, D.name.clone(), Loc, Active, false, None, p, Cx, &["drive-removable-media"]));
			}
		}
		let Cloud = visible_places(self.places.read(Cx).cloud.clone(), &Cx.global::<crate::settings::Settings>().hidden_places);
		#[cfg(windows)]
		let accounts = if self.picker.is_none() && Shown("cloud") && Cx.global::<crate::settings::Settings>().hyperdrive_enabled {
			crate::hyperdrive::accounts(Cx)
		} else {
			crate::hyperdrive::Accounts::Hidden
		};
		#[cfg(windows)]
		let HasAccounts = accounts != crate::hyperdrive::Accounts::Hidden;
		#[cfg(not(windows))]
		let HasAccounts = false;
		if (!Cloud.is_empty() || HasAccounts) && Shown("cloud") {
			Col = Col.child(self.sidebar_fold(Header(t!("Bulut ve Linux")), t!("Bulut ve Linux"), "cloud", Folded("cloud"), Rail, p, Cx));
		}
		if Shown("cloud") && !Folded("cloud") {
			for (I, c) in Cloud.into_iter().enumerate() {
				let Loc = Location::Path(c.path.clone());
				let Active = Cur == Loc;
				let Names: &'static [&'static str] = if c.title.starts_with("WSL:") { &["utilities-terminal", "terminal"] } else { &["folder-cloud", "folder-remote"] };
				Col = Col.child(self.sidebar_item_with_shell_icon(
					("sb-cloud", I).into(),
					c.icon,
					p.accent,
					crate::i18n::td(&c.title),
					Loc,
					Active,
					false,
					None,
					p,
					Cx,
					Names,
					c.shell_icon.as_deref(),
				));
			}
			#[cfg(windows)]
			if HasAccounts {
				let RowH = sidebar_row_height(sidebar_row_base_height(Metrics, ExplorerLook, Rail, RailPeek), Compact, Medium, ExtraCompact);
				Col = Col.children(self.cloud_accounts(accounts, p, RowH, Cx));
			}
		}
		let Libraries = self.places.read(Cx).libraries.clone();
		if !Libraries.is_empty() && Cx.global::<crate::settings::Settings>().show_libraries {
			Col = Col.child(self.sidebar_fold(Header(t!("Kütüphaneler")), t!("Kütüphaneler"), "libraries", Folded("libraries"), Rail, p, Cx));
		}
		if !Libraries.is_empty() && Cx.global::<crate::settings::Settings>().show_libraries && !Folded("libraries") {
			for (I, L) in Libraries.into_iter().enumerate() {
				let Loc = Location::Library { file: L.file.clone(), name: L.name.clone() };
				let Active = Cur == Loc;
				let Open = self.open_libraries.contains(&L.file);
				let Toggle = (!L.folders.is_empty()).then(|| {
					let File = L.file.clone();
					div()
						.id(("sb-lib-open", I))
						.size(px(20.))
						.flex()
						.items_center()
						.justify_center()
						.rounded(px(4.))
						.hover(|D| D.bg(p.hover))
						.child(Icon::new(if Open { L::ChevronDown } else { L::ChevronRight }).size(icon::XS).text_color(p.text_tertiary))
						.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
						.on_click(Cx.listener(move |This, _, _, Cx| {
							if !This.open_libraries.remove(&File) {
								This.open_libraries.insert(File.clone());
							}
							Cx.stop_propagation();
							Cx.notify();
						}))
						.into_any_element()
				});
				let row = self.sidebar_item(("sb-lib", I).into(), L::Library, p.accent, L.name, Loc, Active, false, None, p, Cx, crate::icon_theme::FOLDER_NAMES);
				Col = Col.child(div().relative().child(row).children(Toggle.map(|t| div().absolute().right(px(10.)).top_0().bottom_0().flex().items_center().child(t))));
				if Open {
					for (J, folder) in L.folders.iter().enumerate() {
						let Floc = Location::Path(folder.clone());
						let Factive = Cur == Floc;
						let Name = fw_core::history::display_name(folder);
						let row = self.sidebar_item(("sb-lib-f", I * 1000 + J).into(), L::Folder, p.text_secondary, Name, Floc, Factive, false, None, p, Cx, crate::icon_theme::FOLDER_NAMES);
						Col = Col.child(div().pl(px(if self.in_rail_peek() { 8. } else { 16. })).child(row));
					}
				}
			}
		}
		let Network = self.places.read(Cx).network.clone();
		if Shown("network") {
			Col = Col.child(self.sidebar_fold(Header(t!("Ağ")), t!("Ağ"), "network", Folded("network"), Rail, p, Cx));
		}
		if Shown("network") && !Folded("network") {
			let Net = Location::Shell { parsing: fw_win::shellfolder::NETWORK.to_string(), name: t!("Ağ").to_string() };
			let Active = Cur == Net;
			Col = Col.child(self.sidebar_item("sb-net-all".into(), L::Network, p.text_secondary, t!("Ağ").to_string(), Net, Active, false, None, p, Cx, &["network-workgroup", "network-server", "folder-remote"]));
			for (I, (Name, Target)) in Network.into_iter().enumerate() {
				let Loc = Location::Path(Target);
				let Active = Cur == Loc;
				Col = Col.child(self.sidebar_item(("sb-net", I).into(), L::Network, p.text_secondary, Name, Loc, Active, false, None, p, Cx, &["folder-network", "folder-remote", "network-server"]));
			}
			Col = Col.children(NetDriveRows);
		}
		let TagDefs = if Shown("tags") && PlacesLoaded { Cx.global::<crate::tags::Tags>().0.defs.clone() } else { Vec::new() };
		if Shown("tags") && PlacesLoaded {
			let Add = (!Rail).then(|| {
				div()
					.id("sb-tag-new")
					.role(Role::Button)
					.aria_label(t!("Yeni etiket"))
					.size(px(20.))
					.my(px(-4.))
					.flex()
					.flex_shrink_0()
					.items_center()
					.justify_center()
					.rounded(px(4.))
					.hover(|D| D.bg(p.hover))
					.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Yeni etiket"), Cx))
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.on_click(|_, Window, Cx| {
						Cx.stop_propagation();
						let Show = |Cx: &mut App| crate::settings::update(Cx, |s| s.sidebar_folded.retain(|K| K != "tags"));
						crate::tags::name_dialog(None, Show, Window, Cx)
					})
					.child(Icon::new(L::Plus).size(icon::SM).text_color(p.text_tertiary))
					.into_any_element()
			});
			Col = Col.child(self.sidebar_fold_with(Header(t!("Etiketler")), t!("Etiketler"), "tags", Folded("tags"), Rail, Add, p, Cx));
		}
		let TagDefs = if Folded("tags") { Vec::new() } else { TagDefs };
		for D in TagDefs {
			let Loc = Location::Tag(D.id);
			let Active = Cur == Loc;
			Col = Col.child(self.sidebar_item(
				("sb-tag", D.id as usize).into(),
				L::Tag,
				crate::tags::color(D.color),
				crate::i18n::td(&D.name),
				Loc,
				Active,
				false,
				None,
				p,
				Cx,
				&[],
			));
		}
		Col = Col.child(div().h(px(if ExtraCompact { 4. } else { 8. })).when(ExplorerLook, |D| D.flex_shrink_0()));
		let mut Bottom: Vec<AnyElement> = Vec::new();
		if BinLayout.hd_in_list || BinLayout.hd_at_bottom {
			let row = self.sidebar_item(
				"sb-downloads".into(),
				L::ArrowDownToLine,
				p.accent,
				"hyperdownload".into(),
				Location::Downloads,
				Cur == Location::Downloads,
				false,
				None,
				p,
				Cx,
				&["folder-downloads", "user-downloads"],
			);
			if BinLayout.hd_in_list {
				Col = Col.child(row);
			} else {
				Bottom.push(row.into_any_element());
			}
		}
		if BinLayout.recycle_in_list || BinLayout.recycle_at_bottom {
			let row = self.sidebar_item(
				"sb-recycle".into(),
				L::Trash,
				p.text_secondary,
				t!("Geri Dönüşüm Kutusu").into(),
				Location::RecycleBin,
				Cur == Location::RecycleBin,
				false,
				None,
				p,
				Cx,
				&["user-trash"],
			);
			if BinLayout.recycle_in_list {
				Col = Col.child(row);
			} else {
				Bottom.push(row.into_any_element());
			}
		}
		let settings = self.sidebar_item(
			"sb-settings".into(),
			L::Settings,
			p.text_secondary,
			t!("Ayarlar").into(),
			Location::Settings,
			Cur == Location::Settings,
			false,
			None,
			p,
			Cx,
			&[],
		);
		let SettingsOnBar = Cx.global::<crate::settings::Settings>().toolbar_extra.iter().any(|K| K == "settings");
		v_flex()
			.w(px(if self.sidebar_rail { RAIL_W } else { self.sidebar_w }))
			.h_full()
			.when(ExplorerLook, |D| D.bg(p.sidebar_bg))
			.child(
				v_flex()
					.relative()
					.flex_1()
					.min_h_0()
					.children(PinsTop)
					.child(Col)
					.children((!Rail).then(|| self.tree_sideways_bar(BarRoom, Colors.thumb, Colors.active, Cx)).flatten())
					.when(SidebarScrollable && !ClassicBar, |D| {
						D.child(
							Scrollbar::vertical(BarId, &SidebarScroll, crate::folder_view::scrollbar_mode()).in_layout(),
						)
					})
					.when(ClassicBar, |D| D.child(
						div()
							.id("sidebar-scrollbar-track")
							.absolute()
							.top_0()
							.bottom_0()
							.right_0()
							.w(scroll::CLASSIC_TRACK)
							.bg(Colors.track)
							.on_hover(Cx.listener(|This, Hovered: &bool, _, Cx| {
								if This.sidebar_scroll_hovered != *Hovered {
									This.sidebar_scroll_hovered = *Hovered;
									Cx.notify();
								}
							}))
							.child(Scrollbar::vertical(BarId, &SidebarScroll, ScrollbarMode::Always).in_layout().classic(Colors))
							.when(self.sidebar_scroll_hovered, |D| {
								D.child(
									div()
										.absolute()
										.top_0()
										.left_0()
										.right_0()
										.h(px(14.))
										.flex()
										.items_center()
										.justify_center()
										.child(Icon::new(L::ChevronUp).size(px(10.)).text_color(p.text_tertiary)),
								)
								.child(
									div()
										.absolute()
										.bottom_0()
										.left_0()
										.right_0()
										.h(px(14.))
										.flex()
										.items_center()
										.justify_center()
										.child(Icon::new(L::ChevronDown).size(px(10.)).text_color(p.text_tertiary)),
								)
							}),
					)),
			)
			.when(!Bottom.is_empty(), |D| {
				D.child(div().when(!ExplorerLook, |D| D.mx_2()).h(px(1.)).when(ExplorerLook, |D| D.flex_shrink_0()).bg(p.divider))
					.child(
						v_flex()
							.when(ExplorerLook && !Rail, |D| D.pl(px(2.)).pr(px(8. + BarRoom)))
							.when(ExplorerLook && Rail, |D| D.px(px(2.)))
							.when(!ExplorerLook, |D| D.px_2())
							.py_1()
							.children(Bottom),
					)
			})
			.when(!SettingsOnBar, |D| {
				D.child(div().when(!ExplorerLook, |D| D.mx_2()).h(px(1.)).when(ExplorerLook, |D| D.flex_shrink_0()).bg(p.divider))
					.child(
						div()
							.when(ExplorerLook && !Rail, |D| D.pl(px(2.)).pr(px(8. + BarRoom)))
							.when(ExplorerLook && Rail, |D| D.px(px(2.)))
							.when(!ExplorerLook, |D| D.px_2())
							.py_1()
							.child(settings),
					)
			})

	}

	fn sidebar_fold(&self, Heading: Div, Name: &'static str, Key: &'static str, Folded: bool, Rail: bool, p: &Palette, Cx: &mut Context<Self>) -> AnyElement {
		self.sidebar_fold_with(Heading, Name, Key, Folded, Rail, None, p, Cx)
	}

	fn sidebar_fold_with(
		&self,
		Heading: Div,
		Name: &'static str,
		Key: &'static str,
		Folded: bool,
		Rail: bool,
		Button: Option<AnyElement>,
		p: &Palette,
		Cx: &mut Context<Self>,
	) -> AnyElement {

		if Rail {
			return Heading.into_any_element();
		}
		let ExplorerLook = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let Group: SharedString = format!("sb-fold-{Key}").into();
		let HoverText = p.text_secondary;
		div()
			.id(ElementId::Name(Group.clone()))
			.role(Role::Button)
			.aria_label(Name)
			.aria_expanded(!Folded)
			.group(Group.clone())
			.when(ExplorerLook, |D| D.flex_shrink_0())
			.child(
				Heading
					.flex()
					.items_center()
					.justify_between()
					.gap_1()
					.group_hover(Group, move |s| s.text_color(HoverText))
					.child(
						h_flex()
							.flex_shrink_0()
							.gap_1()
							.items_center()
							.children(Button)
							.child(Icon::new(if Folded { L::ChevronRight } else { L::ChevronDown }).size(icon::XS).text_color(p.text_tertiary)),
					),
			)
			.when(Key == "network", |D| {
				D.on_mouse_down(
					MouseButton::Right,
					Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
						Cx.stop_propagation();
						This.network_menu(Window, Cx);
					}),
				)
			})
			.on_click(Cx.listener(move |This, _, Window, Cx| {
				if Key == "folders" && This.tree_focus(Cx).is_some_and(|F| F.is_focused(Window)) {
					This.focus_active(Window, Cx);
				}
				crate::settings::update(Cx, |s| s.toggle_sidebar_section(Key))
			}))
			.into_any_element()

	}

	fn render_statusbar(&mut self, p: &Palette, StripBarW: Option<f32>, Window: AnyWindowHandle, Cx: &mut Context<Self>) -> impl IntoElement + use<> {

		let InFolder = {
			let Loc = self.active_tab().read(Cx).location();
			Loc.path().is_some() || Loc.cloud_address().is_some() || matches!(Loc, Location::Tag(_) | Location::Library { .. } | Location::Search { .. })
		};
		let DurEnabled = Cx.global::<crate::settings::Settings>().statusbar_media_duration;
		self.active_tab().update(Cx, |Tab, Cx| Tab.sync_selection_duration(InFolder && DurEnabled, Cx));
		let Tab = self.active_tab().read(Cx);
		let Count = Tab.item_count();
		let (Sel, SelSize, HasDir) = Tab.selection_summary();
		let SelDur = if DurEnabled { Tab.selection_duration() } else { None };
		let Loading = Tab.loading;
		let Ms = Tab.load_ms;
		let Git = Tab.git.clone();
		let IdeButton = {
			let Prefs = Cx.global::<crate::settings::Settings>();
			let Show = match Prefs.ide_button {
				crate::settings::IdePref::Always => true,
				crate::settings::IdePref::GitRepos => Git.is_some(),
				crate::settings::IdePref::Never => false,
			};
			let Dir = Tab.location().path().map(Path::to_path_buf);
			let Ide = Prefs.ide_path.clone();
			(Show && Dir.is_some()).then(|| {
				let Dir = Dir.unwrap();
				h_flex()
					.id("open-ide")
					.h(px(22.))
					.px_2()
					.gap_1()
					.items_center()
					.rounded(theme::RADIUS_SM)
					.hover(|s| s.bg(p.hover).text_color(p.text))
					.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Klasörü düzenleyicide aç"), Cx))
					.child(Icon::new(L::Code).size(icon::XS))
					.child(t!("Aç"))
					.on_click(move |_, _, _| open_in_ide(Dir.clone(), Ide.clone()))
			})
		};
		let mut Left = h_flex().gap_3();
		let mut Busy = false;
		let mut HasDur = false;
		if InFolder {
			Left = Left.child(crate::i18n::items(Count));
			if Sel > 0 {
				let (s, DurShown) = format_selection_status(Sel, SelSize, HasDir, SelDur);
				HasDur = DurShown;
				Left = Left.child(div().text_color(p.text).child(s));
			}
			if let Some(Marks) = Tab.compare_marks(Cx) {
				Left = Left.child(
					h_flex()
						.gap_2()
						.items_center()
						.child(Icon::new(L::GitCompareArrows).size(icon::XS))
						.children(crate::folder_view::compare::summary_chips(&Marks.summary, Tab.compare_tree_busy(), p))
						.children(Tab.compare_tree_chips(p))
						.child(
							div()
								.id("cmp-end")
								.p_0p5()
								.rounded(theme::RADIUS_SM)
								.cursor_pointer()
								.hover(|s| s.bg(p.hover).text_color(p.text))
								.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Karşılaştırmayı bitir"), Cx))
								.child(Icon::new(L::X).size(icon::XS))
								.on_click(|_, Window, Cx| Window.dispatch_action(Box::new(ComparePanes), Cx)),
						),
				);
			}
			if Loading {
				let Text = Tab.search_stage.map_or_else(|| t!("Yükleniyor…").to_string(), |s| s.text().to_string());
				Left = Left.child(Text);
				Busy = true;
			}
			if let Some(s) = Tab.prop_status() {
				Left = Left.child(s);
				Busy = true;
			}
		}
		let Strip = StripBarW.and_then(|BarW| {
			let Held = fw_core::transfer::BarContents {
				items: InFolder,
				selected: InFolder && Sel > 0,
				duration: InFolder && Sel > 0 && HasDur,
				busy: Busy,
				git: Git.is_some(),
				ide: IdeButton.is_some(),
				update: matches!(crate::installer::state(), crate::installer::State::Ready(_)) || crate::addons_page::update_waiting().is_some(),
			};
			crate::transfer_view::strip(&self.ops, p, fw_core::transfer::strip_room(BarW, Held), Window, Cx)
		});
		let Perf = Cx.global::<crate::settings::Settings>().show_perf_info;
		h_flex()
			.h(px(32.))
			.flex_shrink_0()
			.px_3()
			.items_center()
			.justify_between()
			.border_t_1()
			.border_color(p.divider)
			.text_xs()
			.text_color(p.text_secondary)
			.child(Left)
			.children(Strip)
			.child(
				h_flex()
					.gap_3()
					.items_center()
					.children(Git.map(|G| {
						let View = self.active_tab().downgrade();
						let (Root, Ahead, Behind) = (G.root.clone(), G.ahead, G.behind);
						let Pill = |Id: &'static str| {
							h_flex()
								.id(Id)
								.h(px(22.))
								.px_2()
								.gap_1()
								.items_center()
								.rounded(theme::RADIUS_SM)
								.hover(|s| s.bg(p.hover).text_color(p.text))
								.active(|s| s.bg(p.pressed))
						};
						let (V1, R1) = (View.clone(), Root.clone());
						let Changes = (!G.is_clean()).then(|| {
							div().text_color(p.text_tertiary).child(format!("{} {}", G.files.len(), t!("değişiklik")))
						});
						h_flex()
							.gap_1()
							.items_center()
							.children(Changes)
							.child(
								Pill("git-sync")
									.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Çek / Gönder / Eşitle"), Cx))
									.child(Icon::new(L::ArrowDownUp).size(icon::XS))
									.child(format!("{Behind} / {Ahead}"))
									.on_click(move |Ev: &ClickEvent, Window, Cx| {
										crate::git_ui::sync_menu(V1.clone(), R1.clone(), Ahead, Behind, Ev.position(), Window, Cx)
									}),
							)
							.child(
								Pill("git-branch")
									.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Dallar"), Cx))
									.child(Icon::new(L::GitBranch).size(icon::XS))
									.child(G.branch.clone())
									.on_click(move |Ev: &ClickEvent, Window, Cx| {
										crate::git_ui::branch_menu(View.clone(), Root.clone(), Ev.position(), Window, Cx)
									}),
							)
					}))
					.children(IdeButton)
					.children(matches!(crate::installer::state(), crate::installer::State::Ready(_)).then(|| {
						h_flex()
							.id("update-ready")
							.h(px(22.))
							.px_2()
							.gap_1()
							.items_center()
							.rounded(theme::RADIUS_SM)
							.text_color(p.accent)
							.hover(|s| s.bg(p.hover))
							.child(Icon::new(L::RefreshCw).size(icon::XS))
							.child(t!("Güncelleme hazır"))
							.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Yeniden başlat ve güncelle"), Cx))
							.on_click(|_, _, Cx| {
								crate::installer::restart_to_update_saving(Cx);
							})
					}))
					.children(crate::addons_page::update_waiting().map(|What| {
						h_flex()
							.id("addon-update")
							.h(px(22.))
							.px_2()
							.gap_1()
							.items_center()
							.rounded(theme::RADIUS_SM)
							.text_color(p.accent)
							.hover(|s| s.bg(p.hover))
							.child(Icon::new(L::ArrowDownToLine).size(icon::XS))
							.child(What)
							.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Eklentinin yeni sürümünü kur"), Cx))
							.on_click(|_, _, Cx| crate::addons_page::update_waiting_now(Cx))
					}))
					.children(Ms.filter(|_| InFolder && Perf).map(|Ms| format!("{Ms} ms")))
					.children(Perf.then(|| render_backend_badge(p))),
			)

	}
}

fn format_selection_status(
	Sel: usize,
	SelSize: u64,
	HasDir: bool,
	SelDur: Option<crate::folder_view::SelectionDuration>,
) -> (String, bool) {

	let mut s = crate::i18n::items_selected(Sel);
	if !HasDir && SelSize > 0 {
		s.push_str(" · ");
		s.push_str(&format::size(SelSize));
	}
	let DurText = SelDur.and_then(|D| {
		let Secs = format::duration_secs_from_100ns(D.total_100ns)?;
		let Label = if D.counted == 1 && D.total_media == 1 { t!("Süre") } else { t!("Toplam süre") };
		let mut Out = format!("{Label} {}", format::duration(Secs));
		if D.loading {
			Out.push('…');
			if D.total_media > 1 {
				Out.push_str(&format!(" ({}/{})", D.counted.min(D.total_media), D.total_media));
			}
		} else if D.counted < D.total_media {
			Out.push_str(&format!(" ({}/{})", D.counted, D.total_media));
		}
		Some(Out)
	});
	if let Some(D) = DurText {
		s.push_str(" · ");
		s.push_str(&D);
		(s, true)
	} else {
		(s, false)
	}

}

const TITLEBAR_LEAD: f32 = 32.;
const TITLEBAR_WINDOW_BUTTONS_W: f32 = 150.;
const TITLEBAR_NEW_TAB_SIZE: f32 = 28.;
const TITLEBAR_DRAG_W: f32 = 40.;

const SESSION_LABEL_MAX_W: f32 = 180.;

const TAB_MIN_W: f32 = 72.;
const TAB_DROPDOWN_MAX_W: f32 = 240.;

const TAB_PINNED_NAMED_CHROME_W: f32 = 8. + 14. + 8. + 8.;

const VTAB_COLLAPSED_W: f32 = 56.;
const VTAB_MIN_W: f32 = 160.;
const VTAB_MAX_W: f32 = 360.;
const VTAB_ROW_H: f32 = 32.;

fn vertical_tabs_width(Setting: f32, Collapsed: bool) -> f32 {
	if Collapsed { VTAB_COLLAPSED_W } else { Setting.clamp(VTAB_MIN_W, VTAB_MAX_W) }
}
const TAB_CHROME_W: f32 = 12. + 14. + 8. + 8. + 22. + 4. + 2.;
const TAB_CLOSE_W: f32 = 22. + 8.;

const TAB_TERMINAL_W: f32 = 22. + 8.;

fn tab_center_pad(TabW: f32, Lead: f32, ContentW: f32, EndW: f32) -> f32 {

	let ContentW = ContentW.ceil() + 2.;
	let Centered = (TabW - ContentW) / 2. - Lead;
	Centered.min(TabW - Lead - ContentW - EndW).max(0.)

}
const SIDEBAR_MIN: f32 = 160.;
fn pin_insert_zone(Top: f32, Bottom: f32, Y: f32) -> Option<bool> {

	let Edge = (Bottom - Top) / 4.;
	if Y < Top + Edge {
		Some(false)
	} else if Y >= Bottom - Edge {
		Some(true)
	} else {
		None
	}

}

fn pins_with_inserted(Pins: &[PathBuf], Dirs: &[PathBuf], At: &Path, After: bool) -> Option<Vec<PathBuf>> {

	if Dirs.is_empty() || Dirs.iter().any(|D| D == At) {
		return None;
	}
	let mut Out: Vec<PathBuf> = Pins.iter().filter(|p| !Dirs.contains(p)).cloned().collect();
	let Ix = Out.iter().position(|p| p == At)? + usize::from(After);
	let mut Seen = Vec::new();
	for D in Dirs {
		if !Seen.contains(D) {
			Seen.push(D.clone());
		}
	}
	Out.splice(Ix..Ix, Seen);
	(Out != Pins).then_some(Out)

}

fn bar_menu_pos(Button: Bounds<Pixels>, WindowsTheme: bool) -> Point<Pixels> {

	let Bars = theme::address_row_h(WindowsTheme) + theme::command_bar_h(WindowsTheme);
	point(Button.left(), theme::titlebar_h() + px(Bars))

}

#[cfg(test)]
mod bar_menu_tests {
	use super::{bar_menu_pos, button_name, crumb_width};
	use gpui::{Bounds, point, px, size};

	#[test]
	fn toolbar_names_leave_the_shortcut_in_the_hint() {

		assert_eq!(button_name("Çift panel  (Ctrl+Shift+D)"), "Çift panel");
		assert_eq!(button_name("لوحة المعاينة  (Alt+P)"), "لوحة المعاينة");
		assert_eq!(button_name("Filter (active)"), "Filter (active)");

	}

	#[test]
	fn a_command_bar_menu_opens_on_its_buttons_left_edge() {

		let More = Bounds::new(point(px(512.), px(100.)), size(px(46.), px(32.)));
		assert_eq!(f32::from(bar_menu_pos(More, false).x), 512., "the menu's left edge is the button's, not the click's");
		let New = Bounds::new(point(px(96.), px(100.)), size(px(84.), px(32.)));
		assert_eq!(f32::from(bar_menu_pos(New, true).x), 96., "each button opens its own menu on its own edge");

	}

	#[test]
	fn a_crumb_takes_its_measured_name_and_its_chevron() {

		assert_eq!(crumb_width(84.), 114.);
		assert_eq!(crumb_width(0.), 30.);

	}
}

#[derive(Debug)]
enum DragDirProbe {
	Pending { first: PathBuf, last: PathBuf, len: usize, serial: u64, cancel: std::sync::Arc<std::sync::atomic::AtomicBool> },
	Ready { first: PathBuf, last: PathBuf, len: usize, has: bool },
}

#[derive(Debug)]
enum DragDirQuery {
	Known(bool),
	Pending,
	Start { serial: u64, cancel: std::sync::Arc<std::sync::atomic::AtomicBool> },
}

#[derive(Debug, Default)]
struct DragDirCache {
	state: Option<DragDirProbe>,
	serial: u64,
}

impl DragDirCache {
	fn reset(&mut self) {

		if let Some(DragDirProbe::Pending { cancel: Cancel, .. }) = self.state.take() {
			Cancel.store(true, std::sync::atomic::Ordering::Relaxed);
		}
		self.serial = self.serial.wrapping_add(1);

	}

	fn query(&mut self, Paths: &[PathBuf]) -> DragDirQuery {

		let (Some(First), Some(Last)) = (Paths.first(), Paths.last()) else {
			return DragDirQuery::Known(false);
		};
		let Len = Paths.len();
		match &self.state {
			Some(DragDirProbe::Ready { first: F, last: L, len: n, has: Has }) if F == First && L == Last && *n == Len => {
				return DragDirQuery::Known(*Has);
			}
			Some(DragDirProbe::Pending { first: F, last: L, len: n, .. }) if F == First && L == Last && *n == Len => {
				return DragDirQuery::Pending;
			}
			_ => {}
		}
		self.reset();
		let Serial = self.serial;
		let Cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
		self.state = Some(DragDirProbe::Pending {
			first: First.clone(),
			last: Last.clone(),
			len: Len,
			serial: Serial,
			cancel: Cancel.clone(),
		});
		DragDirQuery::Start { serial: Serial, cancel: Cancel }

	}

	fn finish(&mut self, Serial: u64, Has: bool) -> bool {
		match self.state.take() {
			Some(DragDirProbe::Pending { first: First, last: Last, len: Len, serial: s, .. }) if s == Serial => {
				self.state = Some(DragDirProbe::Ready { first: First, last: Last, len: Len, has: Has });
				true
			}
			Other => {
				self.state = Other;
				false
			}
		}
	}
}

impl Drop for DragDirCache {
	fn drop(&mut self) {
		if let Some(DragDirProbe::Pending { cancel: Cancel, .. }) = self.state.take() {
			Cancel.store(true, std::sync::atomic::Ordering::Relaxed);
		}
	}
}

fn has_local_dir(Paths: &[PathBuf], Cancel: &std::sync::atomic::AtomicBool) -> bool {

	for p in Paths {
		if Cancel.load(std::sync::atomic::Ordering::Relaxed) {
			return false;
		}
		if !fw_win::ftp::is_remote(p) && p.is_dir() {
			return true;
		}
	}
	false

}

fn filter_local_dirs(Paths: Vec<PathBuf>) -> Vec<PathBuf> {
	Paths.into_iter().filter(|p| !fw_win::ftp::is_remote(p) && p.is_dir()).collect()
}

#[cfg(test)]
mod pin_insert_tests {
	use super::{DragDirCache, DragDirQuery, filter_local_dirs, has_local_dir, pin_insert_zone, pins_with_inserted};
	use std::path::PathBuf;
	use std::sync::atomic::{AtomicBool, Ordering};

	fn p(s: &str) -> PathBuf {
		PathBuf::from(s)
	}

	#[test]
	fn the_quarters_of_a_row_pin_before_and_after_it() {

		assert_eq!(pin_insert_zone(100., 132., 100.), Some(false));
		assert_eq!(pin_insert_zone(100., 132., 107.9), Some(false));
		assert_eq!(pin_insert_zone(100., 132., 108.), None);
		assert_eq!(pin_insert_zone(100., 132., 123.9), None);
		assert_eq!(pin_insert_zone(100., 132., 124.), Some(true));
		assert_eq!(pin_insert_zone(100., 132., 131.9), Some(true));

	}

	#[test]
	fn folders_are_pinned_where_they_are_dropped() {

		let Pins = [p(r"C:\a"), p(r"C:\b"), p(r"C:\c")];
		assert_eq!(pins_with_inserted(&Pins, &[p(r"D:\x")], &p(r"C:\b"), false), Some(vec![p(r"C:\a"), p(r"D:\x"), p(r"C:\b"), p(r"C:\c")]));
		assert_eq!(pins_with_inserted(&Pins, &[p(r"D:\x")], &p(r"C:\b"), true), Some(vec![p(r"C:\a"), p(r"C:\b"), p(r"D:\x"), p(r"C:\c")]));
		assert_eq!(pins_with_inserted(&Pins, &[p(r"D:\x")], &p(r"C:\a"), false), Some(vec![p(r"D:\x"), p(r"C:\a"), p(r"C:\b"), p(r"C:\c")]));
		assert_eq!(pins_with_inserted(&Pins, &[p(r"D:\x")], &p(r"C:\c"), true), Some(vec![p(r"C:\a"), p(r"C:\b"), p(r"C:\c"), p(r"D:\x")]));
		assert_eq!(
			pins_with_inserted(&Pins, &[p(r"D:\x"), p(r"D:\y")], &p(r"C:\a"), true),
			Some(vec![p(r"C:\a"), p(r"D:\x"), p(r"D:\y"), p(r"C:\b"), p(r"C:\c")])
		);

	}

	#[test]
	fn a_pinned_folder_moves_and_nothing_else_changes() {

		let Pins = [p(r"C:\a"), p(r"C:\b"), p(r"C:\c")];
		assert_eq!(pins_with_inserted(&Pins, &[p(r"C:\c")], &p(r"C:\a"), false), Some(vec![p(r"C:\c"), p(r"C:\a"), p(r"C:\b")]));
		assert_eq!(pins_with_inserted(&Pins, &[p(r"C:\b")], &p(r"C:\a"), true), None, "already there");
		assert_eq!(pins_with_inserted(&Pins, &[p(r"C:\b")], &p(r"C:\b"), true), None, "onto itself");
		assert_eq!(pins_with_inserted(&Pins, &[], &p(r"C:\a"), true), None, "no folders");
		assert_eq!(pins_with_inserted(&Pins, &[p(r"D:\x")], &p(r"D:\gone"), true), None, "not pinned");

	}

	#[test]
	fn drag_dir_cache_deduplicates_probes_and_rejects_stale_results() {

		let mut Cache = DragDirCache::default();
		assert!(matches!(Cache.query(&[]), DragDirQuery::Known(false)));

		let DragA = [p("a.txt"), p("dir")];
		let (S1, C1) = match Cache.query(&DragA) {
			DragDirQuery::Start { serial: Serial, cancel: Cancel } => (Serial, Cancel),
			Other => panic!("expected Start, got {Other:?}"),
		};
		assert!(!C1.load(Ordering::Relaxed));
		assert!(matches!(Cache.query(&DragA), DragDirQuery::Pending));
		assert!(Cache.finish(S1, true));
		assert!(matches!(Cache.query(&DragA), DragDirQuery::Known(true)));

		let DragB = [p("b.txt")];
		let (S2, C2) = match Cache.query(&DragB) {
			DragDirQuery::Start { serial: Serial, cancel: Cancel } => (Serial, Cancel),
			Other => panic!("expected Start, got {Other:?}"),
		};
		assert!(!Cache.finish(S1, false), "stale serial must be ignored");
		Cache.reset();
		assert!(C2.load(Ordering::Relaxed), "reset must cancel in-flight probe");
		assert!(!Cache.finish(S2, true), "completion after reset must be ignored");

	}

	#[test]
	fn has_local_dir_and_filter_local_dirs_respect_cancel_and_remote_paths() {

		let Dir = std::env::temp_dir().join(format!("fw-drag-dir-test-{}", std::process::id()));
		let File = Dir.join("sample.txt");
		let _ = std::fs::create_dir_all(&Dir);
		let _ = std::fs::write(&File, b"x");

		let Cancel = AtomicBool::new(false);
		assert!(has_local_dir(&[File.clone(), Dir.clone()], &Cancel));
		assert!(!has_local_dir(&[File.clone(), p("ftp://host/dir")], &Cancel));

		let Cancelled = AtomicBool::new(true);
		assert!(!has_local_dir(&[Dir.clone()], &Cancelled));

		assert_eq!(filter_local_dirs(vec![File.clone(), Dir.clone(), p("ftp://host/dir")]), vec![Dir.clone()]);

		let _ = std::fs::remove_dir_all(&Dir);

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SidebarBinLayout {
	recycle_in_pinned: bool,
	recycle_in_list: bool,
	recycle_at_bottom: bool,
	hd_in_list: bool,
	hd_at_bottom: bool,
}

fn sidebar_bin_layout(
	Place: crate::settings::SidebarRecyclePlace,
	RecycleShown: bool,
	HdInstalled: bool,
	HdTop: bool,
) -> SidebarBinLayout {

	use crate::settings::SidebarRecyclePlace as P;
	let HdUnpinned = HdInstalled && !HdTop;
	SidebarBinLayout {
		recycle_in_pinned: RecycleShown && Place == P::Pinned,
		recycle_in_list: RecycleShown && Place == P::List,
		recycle_at_bottom: RecycleShown && Place == P::Bottom,
		hd_in_list: HdUnpinned && Place == P::List,
		hd_at_bottom: HdUnpinned && Place != P::List,
	}

}

fn recycle_drop_items(Paths: &[PathBuf]) -> Vec<PathBuf> {

	if crate::archive_view::dropped_from_inside(Paths) {
		return Vec::new();
	}
	Paths.iter().filter(|p| !fw_win::ftp::is_remote(p) && !fw_win::recycle::in_bin(p)).cloned().collect()

}

fn reordered_sidebar_pins(
	Pins: &[PathBuf], Bin: bool, Position: Option<usize>, From: Option<&Path>, To: Option<&Path>,
) -> Option<(Vec<PathBuf>, Option<usize>)> {

	let mut Rows: Vec<Option<PathBuf>> = Pins.iter().cloned().map(Some).collect();
	if Bin {
		Rows.insert(Position.unwrap_or(Rows.len()).min(Rows.len()), None);
	}
	let From = Rows.iter().position(|p| p.as_deref() == From)?;
	let To = Rows.iter().position(|p| p.as_deref() == To)?;
	if From == To { return None; }
	let row = Rows.remove(From);
	Rows.insert(To, row);
	let Position = Rows.iter().position(Option::is_none).filter(|I| *I + 1 < Rows.len());
	Some((Rows.into_iter().flatten().collect(), Position))

}

#[cfg(test)]
mod recycle_pin_order_tests {
	use super::{recycle_drop_items, reordered_sidebar_pins, sidebar_bin_layout, SidebarBinLayout};
	use crate::settings::SidebarRecyclePlace;
	use std::path::{Path, PathBuf};

	#[test]
	fn recycle_bin_appears_in_exactly_one_place_or_nowhere_when_hidden() {

		assert_eq!(
			sidebar_bin_layout(SidebarRecyclePlace::Bottom, true, true, false),
			SidebarBinLayout { recycle_in_pinned: false, recycle_in_list: false, recycle_at_bottom: true, hd_in_list: false, hd_at_bottom: true },
		);
		assert_eq!(
			sidebar_bin_layout(SidebarRecyclePlace::List, true, true, false),
			SidebarBinLayout { recycle_in_pinned: false, recycle_in_list: true, recycle_at_bottom: false, hd_in_list: true, hd_at_bottom: false },
		);
		assert_eq!(
			sidebar_bin_layout(SidebarRecyclePlace::Pinned, true, true, false),
			SidebarBinLayout { recycle_in_pinned: true, recycle_in_list: false, recycle_at_bottom: false, hd_in_list: false, hd_at_bottom: true },
		);
		assert_eq!(
			sidebar_bin_layout(SidebarRecyclePlace::Pinned, true, false, false),
			SidebarBinLayout { recycle_in_pinned: true, recycle_in_list: false, recycle_at_bottom: false, hd_in_list: false, hd_at_bottom: false },
		);
		for Place in [SidebarRecyclePlace::Bottom, SidebarRecyclePlace::List, SidebarRecyclePlace::Pinned] {
			let Layout = sidebar_bin_layout(Place, false, true, true);
			assert!(!Layout.recycle_in_pinned && !Layout.recycle_in_list && !Layout.recycle_at_bottom);
			assert!(!Layout.hd_in_list && !Layout.hd_at_bottom);
		}

	}

	#[test]
	fn a_drop_on_the_bin_takes_local_items_only() {

		let Paths = vec![
			PathBuf::from(r"C:\Users\a\Desktop\report.txt"),
			PathBuf::from("ftp://example.com/report.txt"),
			PathBuf::from(r"C:\$Recycle.Bin\S-1-5-21\$RABC123.txt"),
		];
		assert_eq!(recycle_drop_items(&Paths), [PathBuf::from(r"C:\Users\a\Desktop\report.txt")]);
		assert!(recycle_drop_items(&[]).is_empty());

	}

	#[test]
	fn recycle_bin_moves_to_top_middle_and_back_to_bottom() {

		let Pins: Vec<_> = ["A", "B", "C"].into_iter().map(PathBuf::from).collect();
		let (Same, Top) = reordered_sidebar_pins(&Pins, true, None, None, Some(Path::new("A"))).unwrap();
		assert_eq!(Same, Pins);
		assert_eq!(Top, Some(0));
		let (Same, Middle) = reordered_sidebar_pins(&Pins, true, Top, None, Some(Path::new("B"))).unwrap();
		assert_eq!(Same, Pins);
		assert_eq!(Middle, Some(2));
		let (Same, Bottom) = reordered_sidebar_pins(&Pins, true, Middle, None, Some(Path::new("C"))).unwrap();
		assert_eq!(Same, Pins);
		assert_eq!(Bottom, None);

	}

	#[test]
	fn folders_can_move_across_or_onto_the_bin() {

		let Pins: Vec<_> = ["A", "B", "C"].into_iter().map(PathBuf::from).collect();
		let (Moved, Position) = reordered_sidebar_pins(&Pins, true, Some(1), Some(Path::new("A")), Some(Path::new("C"))).unwrap();
		assert_eq!(Moved, [PathBuf::from("B"), PathBuf::from("C"), PathBuf::from("A")]);
		assert_eq!(Position, Some(0));
		let (Moved, Position) = reordered_sidebar_pins(&Pins, true, None, Some(Path::new("A")), None).unwrap();
		assert_eq!(Moved, [PathBuf::from("B"), PathBuf::from("C"), PathBuf::from("A")]);
		assert_eq!(Position, Some(2));

	}

	#[test]
	fn stale_positions_and_missing_targets_are_safe() {

		let Pins: Vec<_> = ["A", "B"].into_iter().map(PathBuf::from).collect();
		assert_eq!(reordered_sidebar_pins(&Pins, true, Some(99), None, Some(Path::new("A"))).unwrap().1, Some(0));
		assert!(reordered_sidebar_pins(&Pins, true, None, None, Some(Path::new("gone"))).is_none());
		assert!(reordered_sidebar_pins(&Pins, true, None, None, None).is_none());
		assert!(reordered_sidebar_pins(&[], true, None, None, None).is_none());
		assert!(reordered_sidebar_pins(&Pins, false, None, None, Some(Path::new("A"))).is_none());
		assert_eq!(reordered_sidebar_pins(&Pins, false, None, Some(Path::new("A")), Some(Path::new("B"))).unwrap().0,
			[PathBuf::from("B"), PathBuf::from("A")]);

	}
}

pub(crate) fn sidebar_icon_px(s: &crate::settings::Settings) -> f32 {
	f32::from(s.sidebar_icon_px.clamp(16, if s.sidebar_extra_compact { 20 } else { 24 }))
}

fn sidebar_row_height(Base: f32, Compact: bool, Medium: bool, ExtraCompact: bool) -> f32 {
	Base - if ExtraCompact { 12. } else if Compact { 8. } else if Medium { 4. } else { 0. }
}

fn sidebar_row_base_height(Metrics: bool, ExplorerLook: bool, Rail: bool, RailPeek: bool) -> f32 {

	let RailLayout = Rail || RailPeek;
	if RailLayout || (ExplorerLook && !Metrics) {
		36.
	} else {
		32.
	}

}

fn sidebar_section_separator_height(ExtraCompact: bool) -> f32 {
	if ExtraCompact { 10. } else { 17. }
}

fn rail_section_line(ExtraCompact: bool, Color: Hsla) -> Div {

	let Height = sidebar_section_separator_height(ExtraCompact);
	div().mx_2().h(px(Height)).flex_shrink_0().flex().items_center().child(div().w_full().h(px(1.)).bg(Color))

}

fn rail_peek_heading<E: Styled>(Heading: E, ExtraCompact: bool) -> E {

	let Height = px(sidebar_section_separator_height(ExtraCompact));
	let Heading = Heading.h(Height).flex_shrink_0().flex().items_center();
	if ExtraCompact { Heading.text_size(px(8.)).overflow_hidden() } else { Heading.text_xs() }.line_height(Height)

}

#[cfg(test)]
mod sidebar_density_tests {
	use super::{sidebar_icon_px, sidebar_row_base_height, sidebar_row_height, sidebar_section_separator_height};

	#[test]
	fn a_larger_icon_leaves_the_rows_as_they_are() {

		for (Compact, Medium, Extra) in [(false, false, false), (false, true, false), (true, false, false), (false, false, true)] {
			let Pad = if Compact || Extra { 0. } else if Medium { 4. } else { 8. };
			for Px in [0, 16, 20, 24, 400] {
				let s = crate::settings::Settings { sidebar_icon_px: Px, sidebar_extra_compact: Extra, ..Default::default() };
				let icon = sidebar_icon_px(&s);
				assert!((16. ..=24.).contains(&icon) && icon + Pad <= sidebar_row_height(32., Compact, Medium, Extra), "{Px} px, {icon} in {Compact} {Medium} {Extra}");
			}
		}
		assert_eq!(sidebar_icon_px(&Default::default()), 16.);

	}

	#[test]
	fn all_four_densities_keep_their_spacing_in_each_look() {
		for Base in [32., 36.] {
			assert_eq!(sidebar_row_height(Base, false, false, false), Base);
			assert_eq!(sidebar_row_height(Base, false, true, false), Base - 4.);
			assert_eq!(sidebar_row_height(Base, true, false, false), Base - 8.);
			assert_eq!(sidebar_row_height(Base, false, false, true), Base - 12.);
			assert_eq!(sidebar_row_height(Base, true, true, true), Base - 12.);
		}
	}

	#[test]
	fn rail_and_hover_peek_share_row_heights_and_section_spacing() {

		for Metrics in [false, true] {
			for ExplorerLook in [false, true] {
				assert_eq!(
					sidebar_row_base_height(Metrics, ExplorerLook, true, false),
					sidebar_row_base_height(Metrics, ExplorerLook, false, true),
				);
			}
		}
		assert_eq!(sidebar_section_separator_height(false), 17.);
		assert_eq!(sidebar_section_separator_height(true), 10.);

	}
}
const RAIL_W: f32 = 56.;
const RAIL_ICON: f32 = 18.;

fn titlebar_content_width(ViewportWidth: f32, VerticalTabsWidth: f32) -> f32 {
	(ViewportWidth - VerticalTabsWidth - TITLEBAR_WINDOW_BUTTONS_W).max(0.)
}

fn session_label_max_width(ViewportWidth: f32, ControlMargin: f32) -> f32 {
	(titlebar_tabs_width(ViewportWidth, None, ControlMargin) - TAB_MIN_W - ControlMargin).clamp(0., SESSION_LABEL_MAX_W)
}

fn titlebar_session_label_max_width(
	ViewportWidth: f32,
	VerticalTabsWidth: f32,
	VerticalTabs: bool,
	ControlMargin: f32,
) -> f32 {
	if VerticalTabs {
		(titlebar_content_width(ViewportWidth, VerticalTabsWidth) - TITLEBAR_LEAD - ControlMargin).clamp(0., SESSION_LABEL_MAX_W)
	} else {
		session_label_max_width(ViewportWidth, ControlMargin)
	}
}

fn session_label_natural_width(TextWidth: f32, Padding: f32, Gap: f32) -> f32 {
	TextWidth + 13.0f32 + Gap + 2. * Padding + 2.
}

fn narrow_tab_dropdown(StripWidth: f32, TabCount: usize) -> bool {
	TabCount > 1 && StripWidth < TAB_DROPDOWN_MAX_W
}

fn equal_tab_width(StripWidth: f32, Tabs: usize, Gap: f32) -> f32 {
	(StripWidth / Tabs.max(1) as f32 - Gap).clamp(TAB_MIN_W, 220.0f32)
}

fn titlebar_tabs_width(ViewportWidth: f32, SessionLabelWidth: Option<f32>, ControlMargin: f32) -> f32 {

	let TitlebarWidth = titlebar_content_width(ViewportWidth, 0.);
	let SessionLabelWidth = SessionLabelWidth.map_or(0., |Width| Width + ControlMargin);
	(TitlebarWidth - TITLEBAR_LEAD - TITLEBAR_NEW_TAB_SIZE - ControlMargin - SessionLabelWidth - titlebar_drag_width(ViewportWidth)).max(0.)

}

fn titlebar_drag_width(ViewportWidth: f32) -> f32 {
	if titlebar_content_width(ViewportWidth, 0.) >= 400.0f32 { TITLEBAR_DRAG_W } else { 0. }
}

fn should_scroll_active_tab(LastScrolledTab: Option<usize>, ActiveTab: usize, LastStripWidth: f32, StripWidth: f32) -> bool {
	LastScrolledTab != Some(ActiveTab) || StripWidth < LastStripWidth
}

struct InactiveTabPaint {
	bg: Option<Hsla>,
	border: Option<Hsla>,
	hover_bg: Hsla,
	divider: Option<(f32, Hsla)>,
}

fn inactive_tab_paint(p: &Palette, Style: InactiveTabStyle, Black: bool, ShowDivider: bool) -> InactiveTabPaint {
	match Style {
		InactiveTabStyle::Off => InactiveTabPaint { bg: None, border: None, hover_bg: p.hover, divider: None },
		InactiveTabStyle::Dividers | InactiveTabStyle::ThickDividers => {
			let Thick = Style == InactiveTabStyle::ThickDividers;
			let MinA = if Thick {
				if p.dark { 0.26 } else { 0.22 }
			} else if p.dark {
				0.24
			} else {
				0.20
			};
			InactiveTabPaint {
				bg: None,
				border: None,
				hover_bg: p.hover,
				divider: ShowDivider.then_some((if Thick { 2. } else { 1. }, Hsla { a: p.divider.a.max(MinA), ..p.divider })),
			}
		}
		InactiveTabStyle::Outlines => InactiveTabPaint {
			bg: Some(Hsla { a: if p.dark { 0.03 } else { 0.025 }, ..p.hover }),
			border: Some(Hsla { a: p.border.a.max(if p.dark { 0.18 } else { 0.16 }), ..p.border }),
			hover_bg: p.hover,
			divider: None,
		},
		InactiveTabStyle::Pills => {
			let Bg = if Black {
				Hsla { a: 0.045, ..p.text }
			} else if p.dark {
				Hsla { h: 0., s: 0., l: 0., a: 0.24 }
			} else {
				Hsla { h: 0., s: 0., l: 0., a: 0.055 }
			};
			let HoverBg = if p.dark { p.hover } else { Hsla { h: 0., s: 0., l: 0., a: 0.095 } };
			InactiveTabPaint { bg: Some(Bg), border: None, hover_bg: HoverBg, divider: None }
		}
	}
}

impl Workspace {
	fn rail_intent_look(&mut self, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		let s = Window.scale_factor();
		let (X, Y) = ((f32::from(Pos.x) * s) as i32, (f32::from(Pos.y) * s) as i32);
		let Slack = (fw_win::dock::thin::INTENT_SLACK * s).round() as i32;
		if self.rail_intent.inside(fw_win::process_age_ms(), X, Y, Slack) {
			self.open_rail_peek(Window, Cx);
		}

	}

	fn open_rail_peek(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.rail_peek[1] {
			let s = Window.scale_factor();
			let Height = f32::from(Window.viewport_size().height);
			let X = if gpui::layout_rtl() { f32::from(Window.viewport_size().width) - 3. } else { 3. };
			let At = |v: f32| (v * s) as i32;
			let Dark = Palette::for_window(Window).dark;
			self.rail_peek_bg = fw_win::window::screen_color(crate::look::window::hwnd_of(Window), At(X), At(110.), At(Height - 60.))
				.filter(|_| self.glass_hwnd == 0)
				.map(|[r, G, B]| Hsla::from(gpui::rgb(u32::from(r) << 16 | u32::from(G) << 8 | u32::from(B))))
				.filter(|c| rail_peek_color_matches(*c, Dark));
		}
		self.rail_peek[0] = true;
		Cx.notify();

	}
}

fn rail_peek_width(Full: f32, Shown: f32) -> f32 {
	(RAIL_W + (Full - RAIL_W) * Shown).max(RAIL_W)
}

fn rail_peek_icon_pad(ExplorerLook: bool, icon: f32, Rem: f32) -> f32 {
	(RAIL_W - icon) / 2. - if ExplorerLook { 2. } else { Rem / 2. }
}

fn rail_peek_color_matches(c: Hsla, Dark: bool) -> bool {
	if Dark { c.l < 0.45 } else { c.l > 0.55 }
}

fn from_rail_edge<E: Styled>(El: E, X: f32, Rtl: bool) -> E {
	if Rtl { El.right(px(X)) } else { El.left(px(X)) }
}

fn rail_peek_overlap(Full: f32, Shown: f32) -> f32 {
	(rail_peek_width(Full, Shown) - RAIL_W).max(0.)
}

fn rail_peek_bg_color(GlassOn: bool, Sampled: Option<Hsla>, ContentBg: Hsla) -> Hsla {
	if GlassOn {
		ContentBg
	} else {
		Sampled.unwrap_or(Hsla { a: 1., ..ContentBg })
	}
}

const SIDEBAR_MAX: f32 = 2400.;
fn sidebar_drag_max(ViewportW: f32) -> f32 {
	(ViewportW - fw_core::previewpane::LIST_MIN_W).clamp(SIDEBAR_MIN, SIDEBAR_MAX)
}
fn wide_sidebar_fits(ViewportW: f32, VerticalTabsW: f32) -> bool {
	main_sidebar_visible(true, false, ViewportW, SIDEBAR_MIN, VerticalTabsW)
}
const PREVIEW_MIN: f32 = 220.;

fn preview_drag_max(FloatingRow: Option<f32>, ViewportW: f32, Side: f32) -> f32 {

	let Room = match FloatingRow {
		Some(row) => row - 40.0f32,
		None => ViewportW - Side - fw_core::previewpane::LIST_MIN_W,
	};
	Room.clamp(PREVIEW_MIN, 2400.0f32)

}

fn pane_drag_width(X: f32, Left: f32, Right: f32, FromRight: bool) -> f32 {
	if FromRight { Right - X } else { X - Left }
}

#[derive(Clone)]
struct ResizeSidebar;
#[derive(Clone)]
struct ResizeVtabs;
#[derive(Clone)]
struct ResizePreview;
#[derive(Clone)]
struct ResizeSplit;

const SPLIT_MIN: f32 = 0.15;
const SPLIT_MAX: f32 = 0.85;

fn split_share(At: f32, Start: f32, Size: f32) -> f32 {
	if Size <= 0.0 { 0.5 } else { ((At - Start) / Size).clamp(SPLIT_MIN, SPLIT_MAX) }
}

struct ResizeGhost;
impl Render for ResizeGhost {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		div()
	}
}

fn resize_handle<T: Clone + 'static>(Id: &'static str, Payload: T, Left: bool, Mirrored: bool) -> impl IntoElement {
	div()
		.id(Id)
		.absolute()
		.top_0()
		.h_full()
		.w(px(6.))
		.map(|D| match (Left, Mirrored) {
			(true, false) => D.left(px(-3.)),
			(true, true) => D.right(px(-3.)),
			(false, _) => crate::rtl::at_trailing_edge(D, Mirrored),
		})
		.cursor_col_resize()
		.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
		.on_drag(Payload, |_, _, _, Cx| Cx.new(|_| ResizeGhost))
}

fn tab_tip(path: Option<&Path>, pinned: bool, Custom: Option<&str>, Shown: &SharedString) -> SharedString {
	match (path, pinned, Custom) {
		(Some(Dir), true, Some(Name)) => format!("{Name} - {}", Dir.display()).into(),
		(Some(Dir), _, _) => Dir.to_string_lossy().as_ref().into(),
		(None, _, _) => Shown.clone(),
	}
}

fn tab_path_shown(path: &str, MaxW: f32, Measure: &dyn Fn(&str) -> f32) -> String {

	if Measure(path) <= MaxW {
		return path.to_string();
	}
	let RootEnd = if path.starts_with(r"\\") {
		let mut Ends = path.match_indices('\\').map(|(I, _)| I + 1);
		Ends.nth(3).unwrap_or(path.len())
	} else if path.as_bytes().get(1) == Some(&b':') {
		if path.as_bytes().get(2) == Some(&b'\\') { 3 } else { 2 }
	} else if path.starts_with('/') {
		1
	} else {
		0
	};
	let Root = &path[..RootEnd.min(path.len())];
	let Shown = |Suffix: &str| format!("{Root}…{Suffix}");
	for (I, _) in path.match_indices(|c| c == '\\' || c == '/') {
		if I < RootEnd {
			continue;
		}
		let Candidate = Shown(&path[I..]);
		if Measure(&Candidate) <= MaxW {
			return Candidate;
		}
	}
	let Starts: Vec<usize> = path.char_indices().map(|(I, _)| I).filter(|&I| I >= RootEnd).collect();
	let (mut Lo, mut Hi) = (0usize, Starts.len());
	while Lo < Hi {
		let Mid = (Lo + Hi) / 2;
		if Measure(&Shown(&path[Starts[Mid]..])) <= MaxW {
			Hi = Mid;
		} else {
			Lo = Mid + 1;
		}
	}
	match Starts.get(Lo) {
		Some(&I) => Shown(&path[I..]),
		None => Shown(""),
	}

}

pub(crate) fn tab_hints(Paths: &[Option<PathBuf>]) -> Vec<Option<String>> {

	let Name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
	let Level = |p: &Path, Up: usize| -> Option<String> { p.ancestors().nth(Up).and_then(|A| A.file_name().or_else(|| A.to_str().map(std::ffi::OsStr::new))).map(|n| n.to_string_lossy().trim_end_matches('\\').to_string()) };
	Paths
		.iter()
		.map(|Me| {
			let Me = Me.as_deref()?;
			let Mine = Name(Me)?;
			let Others: Vec<&Path> = Paths
				.iter()
				.flatten()
				.map(PathBuf::as_path)
				.filter(|O| Name(O).as_deref() == Some(Mine.as_str()) && !O.as_os_str().eq_ignore_ascii_case(Me.as_os_str()))
				.collect();
			if Others.is_empty() {
				return None;
			}
			(1..=5).find_map(|Up| {
				let Here = Level(Me, Up)?;
				Others.iter().all(|O| Level(O, Up).is_none_or(|t| !t.eq_ignore_ascii_case(&Here))).then_some(Here)
			})
		})
		.collect()

}

fn button_name(Tooltip: &str) -> &str {
	Tooltip.split("  (").next().unwrap_or_default().trim()
}

fn accessible_name(Tooltip: &str) -> SharedString {
	SharedString::new(button_name(Tooltip))
}

fn tooltip_text(Id: &str) -> &'static str {
	match Id {
		"back" => t!("Geri  (Alt+←)"),
		"fwd" => t!("İleri  (Alt+→)"),
		"up" => t!("Üst klasör  (Alt+↑)"),
		"refresh" => t!("Yenile  (F5)"),
		"settings" => t!("Ayarlar"),
		"hidden" => t!("Gizli öğeleri göster/gizle  (Ctrl+H)"),
		"terminal" => t!("Terminalde aç"),
		"terminaladmin" => t!("Terminalde yönetici olarak aç"),
		"sort" => t!("Sıralama ve gruplama"),
		"v-details" => t!("Detaylar  (Ctrl+Shift+1)"),
		"v-grid" => t!("Izgara  (Ctrl+Shift+2)"),
		"v-cols" => t!("Sütunlar  (Ctrl+Shift+3)"),
		"v-dual" => t!("Çift panel  (Ctrl+Shift+D)"),
		"v-preview" => t!("Önizleme paneli  (Alt+P)"),
		"v-shelf" => t!("Raf"),
		_ => "",
	}
}

pub fn edit_in_text_editor(Paths: Vec<PathBuf>, Editor: String) {
	std::thread::spawn(move || {
		let Files: Vec<PathBuf> = Paths.into_iter().filter(|p| std::fs::metadata(p).is_ok_and(|M| M.is_file())).collect();
		if Files.is_empty() {
			return;
		}
		#[cfg(target_os = "linux")]
		if Editor.is_empty() || Path::new(&Editor).file_name().is_some_and(|n| n.eq_ignore_ascii_case("notepad.exe")) {
			if let Err(E) = fw_win::openwith::open_in_text_editor(&Files) {
				log::warn!("edit in text editor: {E:#}");
			}
			return;
		}
		let Notepad = Editor.is_empty() || Path::new(&Editor).file_name().is_some_and(|n| n.eq_ignore_ascii_case("notepad.exe"));
		let Program = if Editor.is_empty() { "notepad.exe".to_string() } else { Editor };
		let Runs: Vec<Vec<PathBuf>> = if Notepad { Files.into_iter().take(20).map(|F| vec![F]).collect() } else { vec![Files] };
		for Run in Runs {
			let Dir = Run[0].parent().map(Path::to_path_buf);
			let mut Cmd = std::process::Command::new(&Program);
			Cmd.args(&Run);
			if let Some(D) = Dir {
				Cmd.current_dir(D);
			}
			if let Err(E) = Cmd.spawn() {
				log::warn!("edit in text editor ({Program}): {E}");
				return;
			}
		}
	});
}

fn code_on_path() -> Option<PathBuf> {

	let path = std::env::var_os("PATH")?;
	std::env::split_paths(&path).filter(|D| D.is_absolute()).find_map(|D| ["code.cmd", "code.exe", "code.bat"].iter().map(|n| D.join(n)).find(|p| p.is_file()))

}

pub fn open_in_ide(Dir: PathBuf, Ide: String) {
	std::thread::spawn(move || {
		#[cfg(windows)]
		use std::os::windows::process::CommandExt;
		#[cfg(windows)]
		const CREATE_NO_WINDOW: u32 = 0x0800_0000;
		#[cfg(windows)]
		use fw_win::editors::folder_args;
		#[cfg(not(windows))]
		let folder_args = |_: &std::path::Path, Dir: &PathBuf| [Dir.clone()];
		let r = if Ide.is_empty() {
			match fw_win::editors::installed().first() {
				Some(Editor) => std::process::Command::new(&Editor.exe).args(folder_args(&Editor.exe, &Dir)).spawn(),
				None => match code_on_path() {
					Some(Code) => {
						let mut Command = std::process::Command::new(Code);
						Command.arg(&Dir);
						#[cfg(windows)]
						Command.creation_flags(CREATE_NO_WINDOW);
						Command.spawn()
					}
					None => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no editor found and no `code` on the PATH")),
				},
			}
		} else {
			std::process::Command::new(&Ide).args(folder_args(std::path::Path::new(&Ide), &Dir)).spawn()
		};
		if let Err(E) = r {
			log::warn!("open in editor: {E}");
		}
	});
}

fn crumb_width(TextWidth: f32) -> f32 {
	TextWidth + 30.
}

pub(crate) fn drop_files(Paths: &ExternalPaths, Dest: PathBuf, Cx: &mut App) {
	drop_files_then(Paths, Dest, Cx, |_, _| {});
}

pub(crate) fn drop_files_then(Paths: &ExternalPaths, Dest: PathBuf, Cx: &mut App, After: impl FnOnce(Vec<PathBuf>, &mut App) + 'static) {

	let Sources: Vec<PathBuf> = Paths.paths().to_vec();
	if Sources.is_empty() {
		return;
	}
	let Inside = crate::archive_view::dropped_from_inside(&Sources).then(|| Sources.clone());
	if Inside.or_else(|| crate::archive_view::dragged_members(&Sources)).is_some_and(|M| fw_win::dnd::is_invalid_drop(&M, &Dest)) {
		return;
	}
	if Sources.iter().any(|p| fw_win::recycle::in_bin(p)) {
		fw_win::sta::run(move |Owner| {
			if let Err(E) = fw_win::recycle::drop_into(Owner, &Dest, &Sources) {
				log::warn!("drop from the Recycle Bin: {E:#}");
			}
		});
		After(Vec::new(), Cx);
		return;
	}
	#[cfg(windows)]
	if gpui_platform_windows::dnd_hint::right_button() {
		ask_drop(Sources, Dest, Box::new(After), Cx);
		return;
	}
	#[cfg(windows)]
	let (Ctrl, Shift, Alt) = unsafe {
		use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
		(GetAsyncKeyState(VK_CONTROL.0 as i32) < 0, GetAsyncKeyState(VK_SHIFT.0 as i32) < 0, GetAsyncKeyState(VK_MENU.0 as i32) < 0)
	};
	#[cfg(not(windows))]
	let (Ctrl, Shift, Alt) = (false, false, false);
	drop_with_keys(Sources, Dest, Ctrl, Shift, Alt, After, Cx);

}

#[cfg(windows)]
fn ask_drop(Sources: Vec<PathBuf>, Dest: PathBuf, After: Box<dyn FnOnce(Vec<PathBuf>, &mut App)>, Cx: &mut App) {

	use crate::fluent_menu::{self, MenuIcon};
	let Allowed = gpui_platform_windows::dnd_hint::allowed();
	let After = std::rc::Rc::new(std::cell::RefCell::new(Some(After)));
	let item = |Label: &'static str, icon: L, Keys: (bool, bool, bool)| {
		let (Sources, Dest, After) = (Sources.clone(), Dest.clone(), After.clone());
		fluent_menu::Item::action(Label, MenuIcon::Lucide(icon), move |_, Cx| {
			let Some(After) = After.borrow_mut().take() else { return };
			let (Ctrl, Shift, Alt) = Keys;
			drop_with_keys(Sources.clone(), Dest.clone(), Ctrl, Shift, Alt, After, Cx);
		})
	};
	let mut Items = vec![item(t!("Buraya kopyala"), L::Copy, (true, false, false))];
	if Allowed & gpui_platform_windows::dnd_hint::MOVE != 0 {
		Items.push(item(t!("Buraya taşı"), L::Scissors, (false, true, false)));
	}
	if Allowed & gpui_platform_windows::dnd_hint::LINK != 0 && !fw_win::ftp::is_remote(&Dest) {
		Items.push(item(t!("Kısayolları burada oluştur"), L::Link, (false, false, true)));
	}
	let Probe = Cx.background_spawn(async move {
		let Labels = drop_extract_labels(&Sources, &Dest);
		(Sources, Dest, Labels)
	});
	Cx.spawn(async move |Cx| {
		let Began = std::time::Instant::now();
		while fw_win::dnd::our_drag_running() && Began.elapsed() < std::time::Duration::from_secs(5) {
			Cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
		}
		Cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
		let Some((Handle, At)) = Cx.update(window_under_cursor) else { return };
		let (Sources, Dest, Labels) = Probe.await;
		if let Some((HereLabel, NamedLabel)) = Labels {
			Items.push(fluent_menu::Item::Separator);
			let (S1, D1) = (Sources.clone(), Dest.clone());
			Items.push(fluent_menu::Item::action(HereLabel, MenuIcon::Lucide(L::FolderDown), move |_, Cx| {
				crate::status_center::extract_to(Cx, S1.clone(), crate::status_center::ExtractTo::Into(D1.clone()));
			}));
			Items.push(fluent_menu::Item::action(NamedLabel, MenuIcon::Lucide(L::FolderInput), move |_, Cx| {
				crate::status_center::extract_to(Cx, Sources.clone(), crate::status_center::ExtractTo::NamedInto(Dest.clone()));
			}));
		}
		Items.push(fluent_menu::Item::Separator);
		Items.push(fluent_menu::Item::action(t!("İptal"), MenuIcon::Lucide(L::X), |_, _| {}));
		let _ = Cx.update(|Cx| {
			let _ = Handle.update(Cx, |_, Window, Cx| {
				fluent_menu::show(fluent_menu::Menu { quick: Vec::new(), items: Items }, At, Window, Cx);
			});
		});
	})
	.detach();

}

#[cfg(any(windows, test))]
fn drop_extract_labels(Sources: &[PathBuf], Dest: &std::path::Path) -> Option<(String, String)> {

	if Sources.is_empty() || fw_win::ftp::is_remote(Dest) || !Sources.iter().all(|p| fw_archive::is_supported(p)) {
		return None;
	}
	if !Dest.is_dir() || Sources.iter().any(|p| p.is_dir()) {
		return None;
	}
	let Here = t!("Buraya çıkar").to_string();
	let Named = if Sources.len() > 1 {
		t!("Her birini kendi klasörüne çıkar").to_string()
	} else {
		format!("{} {}\\", t!("Klasöre çıkar:"), crate::ops::archive_stem(&Sources[0]))
	};
	Some((Here, Named))

}

#[cfg(windows)]
fn window_under_cursor(Cx: &mut App) -> Option<(AnyWindowHandle, Point<Pixels>)> {

	let mut p = windows::Win32::Foundation::POINT::default();
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) }.ok()?;
	let Top = unsafe { windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(p) };
	let mut Fallback: Option<(AnyWindowHandle, Point<Pixels>)> = None;
	for h in Cx.windows() {
		let Hit = h
			.update(Cx, |_, Window, _| {
				let Hwnd = crate::look::window::hwnd_of(Window);
				let Shown = Hwnd == 0
					|| unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(windows::Win32::Foundation::HWND(Hwnd as *mut _)) }.as_bool();
				let s = Window.scale_factor().max(0.01);
				let B = Window.bounds();
				let At = point(px(p.x as f32 / s) - B.origin.x, px(p.y as f32 / s) - B.origin.y);
				let Inside = Shown && At.x >= px(0.) && At.y >= px(0.) && At.x < B.size.width && At.y < B.size.height;
				let IsTop = Hwnd != 0 && windows::Win32::Foundation::HWND(Hwnd as *mut _) == Top;
				(Inside, IsTop, At)
			})
			.ok();
		if let Some((Inside, IsTop, At)) = Hit {
			if !Inside {
				continue;
			}
			if IsTop {
				return Some((h, At));
			}
			if Fallback.is_none() {
				Fallback = Some((h, At));
			}
		}
	}
	Fallback

}

fn drop_with_keys(Sources: Vec<PathBuf>, Dest: PathBuf, Ctrl: bool, Shift: bool, Alt: bool, After: impl FnOnce(Vec<PathBuf>, &mut App) + 'static, Cx: &mut App) {

	if crate::archive_view::dropped_from_inside(&Sources) {
		let After: Box<dyn FnOnce(Vec<PathBuf>, &mut App)> = Box::new(After);
		crate::archive_view::extract_dropped(Cx, Sources, move |Real, Cx| drop_with_keys(Real, Dest, Ctrl, Shift, Alt, After, Cx));
		return;
	}
	if crate::ops::drop_makes_links(Ctrl, Shift, Alt, gpui_platform_windows::dnd_hint::allowed()) && !fw_win::ftp::is_remote(&Dest) && Dest.is_dir() {
		Cx.spawn(async move |Cx| {
			Cx.background_spawn(async move { crate::ops::make_shortcuts(&Sources, &Dest) }).await;
			Cx.update(|Cx| After(Vec::new(), Cx));
		})
		.detach();
		return;
	}
	if fw_win::dnd::is_invalid_drop_as(&Sources, &Dest, crate::ops::drop_transfer(&Sources, &Dest, Ctrl, Shift)) {
		return;
	}
	if crate::ops::drop_transfer(&Sources, &Dest, Ctrl, Shift) == fw_win::fileops::Transfer::Copy
		&& crate::status_center::copy_hook_stand_ins(&Sources, &std::env::temp_dir())
		&& let Some(Arrived) = copy_stand_ins_now(&Sources, &Dest)
	{
		After(Arrived, Cx);
		return;
	}
	let Staged = staged_drop_dir(&Sources, &std::env::temp_dir());
	let (Sources, Held) = hold_archiver_drop(Sources, &std::env::temp_dir());
	let Held = Held.or(Staged);
	let Kind = crate::ops::drop_transfer(&Sources, &Dest, Ctrl, Shift);
	let Count = Sources.len();
	crate::status_center::transfer_then(Cx, Kind, Sources, Dest, move |Arrived, Cx| {
		if let Some(Here) = Held.filter(|_| Arrived.len() >= Count) {
			std::thread::spawn(move || match std::fs::remove_dir_all(&Here) {
				Ok(()) => log::info!("drop staging: {} cleaned up", Here.display()),
				Err(E) => log::warn!("drop staging: could not clean up {}: {E}", Here.display()),
			});
		}
		After(Arrived, Cx)
	});

}

#[cfg(windows)]
fn copy_stand_ins_now(Sources: &[PathBuf], Dest: &Path) -> Option<Vec<PathBuf>> {

	const LIMIT: std::time::Duration = std::time::Duration::from_secs(3);
	let (From, To) = (Sources.to_vec(), Dest.to_path_buf());
	let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
	std::thread::spawn(move || {
		let Targets: Vec<PathBuf> = From.iter().filter_map(|s| Some(To.join(s.file_name()?))).filter(|t| !t.exists()).collect();
		let Done = match fw_win::fileops::copy_quietly(&From, &To) {
			Err(E) if E.is::<fw_win::engine_guard::NoShellEngine>() => None,
			Err(E) => {
				log::info!("drop of a stand-in folder: {E:#}");
				Some(Vec::new())
			}
			Ok(()) => Some(Targets.into_iter().filter(|t| t.exists()).collect()),
		};
		let _ = Tx.send(Done);
	});
	Rx.recv_timeout(LIMIT).unwrap_or_else(|_| {
		log::warn!("drop of a stand-in folder: no answer from Windows' copy within {} s", LIMIT.as_secs());
		Some(Vec::new())
	})

}

#[cfg(not(windows))]
fn copy_stand_ins_now(_sources: &[PathBuf], _dest: &Path) -> Option<Vec<PathBuf>> {
	None
}

fn staged_drop_dir(Sources: &[PathBuf], Temp: &Path) -> Option<PathBuf> {

	let Root = Temp.join("foldwick-drop");
	let mut Dir: Option<PathBuf> = None;
	for Source in Sources {
		let Rest = Source.strip_prefix(&Root).ok()?;
		let mut Parts = Rest.components();
		let First = match Parts.next()? {
			std::path::Component::Normal(Name) => Name,
			_ => return None,
		};
		Parts.next()?;
		let Here = Root.join(First);
		match &Dir {
			None => Dir = Some(Here),
			Some(Known) if *Known == Here => {}
			Some(_) => return None,
		}
	}
	Dir

}

fn drops_dir(Temp: &Path) -> PathBuf {
	Temp.join("foldwick-drops")
}

pub(crate) fn sweep_old_drops(Temp: &Path) {

	let Ok(Old) = std::fs::read_dir(drops_dir(Temp)) else { return };
	for E in Old.flatten() {
		if E.metadata().and_then(|M| M.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|A| A > std::time::Duration::from_secs(24 * 3600))) {
			let _ = std::fs::remove_dir_all(E.path());
		}
	}

}

fn hold_archiver_drop(Sources: Vec<PathBuf>, Temp: &Path) -> (Vec<PathBuf>, Option<PathBuf>) {

	let Long = |p: &Path| -> PathBuf {
		std::fs::canonicalize(p).map_or_else(|_| p.to_path_buf(), |c| PathBuf::from(c.to_string_lossy().trim_start_matches(r"\\?\").to_string()))
	};
	let TempLong = Long(Temp);
	let FromArchiver = |p: &Path| {
		let PLong = Long(p);
		[(p, Temp), (PLong.as_path(), TempLong.as_path())].iter().any(|(p, t)| {
			p.strip_prefix(t).ok().and_then(|Rest| Rest.components().next()).is_some_and(|c| {
				let n = c.as_os_str().to_string_lossy().to_ascii_lowercase();
				n.starts_with("7z") || n.starts_with("rar$")
			})
		})
	};
	if Sources.is_empty() || !Sources.iter().all(|p| FromArchiver(p)) {
		return (Sources, None);
	}
	let Base = drops_dir(Temp);
	sweep_old_drops(Temp);
	let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_nanos());
	let Here = Base.join(Stamp.to_string());
	let mut Held = Vec::with_capacity(Sources.len());
	for Src in &Sources {
		let Some(Name) = Src.file_name() else {
			let _ = std::fs::remove_dir_all(&Here);
			return (Sources, None);
		};
		let To = Here.join(Name);
		if let Err(E) = keep_tree(Src, &To) {
			log::warn!("drop from an archiver: could not keep {}: {E}; the transfer takes it from where it is", Src.display());
			let _ = std::fs::remove_dir_all(&Here);
			return (Sources, None);
		}
		Held.push(To);
	}
	log::info!("drop from an archiver: {} item(s) kept in {}", Held.len(), Here.display());
	(Held, Some(Here))

}

fn keep_tree(From: &Path, To: &Path) -> std::io::Result<()> {

	if From.is_dir() {
		std::fs::create_dir_all(To)?;
		for E in std::fs::read_dir(From)? {
			let E = E?;
			keep_tree(&E.path(), &To.join(E.file_name()))?;
		}
		return Ok(());
	}
	if let Some(Parent) = To.parent() {
		std::fs::create_dir_all(Parent)?;
	}
	std::fs::hard_link(From, To).or_else(|_| std::fs::copy(From, To).map(|_| ()))

}

fn drag_edge(Inside: bool, Top: f32, Bottom: f32, Y: f32) -> i8 {
	if !Inside {
		0
	} else if Y - Top < 36.0f32 {
		-1
	} else if Bottom - Y < 36.0f32 {
		1
	} else {
		0
	}
}

impl Workspace {
	fn sidebar_drag_edge(&mut self, Dir: i8, Cx: &mut Context<Self>) {

		let Was = std::mem::replace(&mut self.sidebar_edge, Dir);
		if Dir == 0 || Was != 0 {
			return;
		}
		self._sidebar_edge_task = Some(Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
				let Go = This
					.update(Cx, |This, Cx| {
						let Dir = This.sidebar_edge;
						if Dir == 0 || !Cx.has_active_drag() {
							This.sidebar_edge = 0;
							return false;
						}
						let Scroll = This.side_tree.scroll_handle().clone();
						let (Now, Most) = (Scroll.offset(), Scroll.max_offset());
						let Y = (Now.y - px(12.0f32 * Dir as f32)).clamp(-Most.y, px(0.));
						if Y != Now.y {
							Scroll.set_offset(point(Now.x, Y));
							Cx.notify();
						}
						true
					})
					.unwrap_or(false);
				if !Go {
					break;
				}
			}
		}));

	}
}

#[cfg(test)]
mod split_tests {
	use super::{SPLIT_MAX, SPLIT_MIN, split_share};

	#[test]
	fn the_divider_follows_the_pointer_and_stops_before_a_pane_is_gone() {

		assert_eq!(split_share(600.0, 100.0, 1000.0), 0.5);
		assert_eq!(split_share(350.0, 100.0, 1000.0), 0.25);
		assert_eq!(split_share(0.0, 100.0, 1000.0), SPLIT_MIN);
		assert_eq!(split_share(5000.0, 100.0, 1000.0), SPLIT_MAX);
		assert_eq!(split_share(10.0, 0.0, 0.0), 0.5, "a tab with no size yet");

	}
}

#[cfg(test)]
mod sidebar_edge_tests {
	use super::drag_edge;

	#[test]
	fn a_drag_near_an_edge_of_the_list_scrolls_it_and_one_elsewhere_does_not() {

		assert_eq!(drag_edge(true, 100.0, 700.0, 110.0), -1);
		assert_eq!(drag_edge(true, 100.0, 700.0, 690.0), 1);
		assert_eq!(drag_edge(true, 100.0, 700.0, 400.0), 0);
		assert_eq!(drag_edge(false, 100.0, 700.0, 110.0), 0, "over the file list, not the sidebar");

	}
}

#[cfg(test)]
mod archiver_drop_tests {
	use super::hold_archiver_drop;

	#[test]
	fn an_archivers_extracted_files_are_kept_after_it_deletes_them_and_other_files_are_left_alone() {

		let Temp = std::env::temp_dir().join(format!("fw-archdrop-{}", std::process::id()));
		let Seven = Temp.join("7zE5A1B2C3D");
		std::fs::create_dir_all(Seven.join("folder")).unwrap();
		std::fs::write(Seven.join("doc.txt"), b"inside the archive").unwrap();
		std::fs::write(Seven.join("folder").join("deep.txt"), b"deeper").unwrap();
		let (Held, Here) = hold_archiver_drop(vec![Seven.join("doc.txt"), Seven.join("folder")], &Temp);
		assert!(Held.iter().all(|p| p.starts_with(Temp.join("foldwick-drops"))), "{Held:?}");
		let Here = Here.expect("kept in a folder of its own");
		assert!(Held.iter().all(|p| p.starts_with(&Here)), "the folder to clean up holds them all");
		std::fs::remove_dir_all(&Seven).unwrap();
		assert_eq!(std::fs::read(&Held[0]).unwrap(), b"inside the archive");
		assert_eq!(std::fs::read(Held[1].join("deep.txt")).unwrap(), b"deeper");
		let Own = Temp.join("mine").join("notes.txt");
		std::fs::create_dir_all(Own.parent().unwrap()).unwrap();
		std::fs::write(&Own, b"x").unwrap();
		assert_eq!(hold_archiver_drop(vec![Own.clone()], &Temp), (vec![Own.clone()], None));
		assert_eq!(hold_archiver_drop(vec![Own.clone(), Temp.join("7zEother").join("a")], &Temp).0.len(), 2);
		let _ = std::fs::remove_dir_all(&Temp);

	}

	#[test]
	fn one_staging_folder_is_recognised_and_mixed_sources_are_left_alone() {

		let Temp = std::env::temp_dir().join(format!("rfstaged{}", std::process::id()));
		let Here = Temp.join("foldwick-drop").join("123-456-0");
		let Sources = vec![Here.join("a.txt"), Here.join("folder").join("b.txt")];
		assert_eq!(super::staged_drop_dir(&Sources, &Temp), Some(Here.clone()));
		assert_eq!(super::staged_drop_dir(&[Here.join("a.txt"), Temp.join("mine.txt")], &Temp), None);
		assert_eq!(super::staged_drop_dir(&[Here.clone()], &Temp), None);
		assert_eq!(super::staged_drop_dir(&[Temp.join("foldwick-drop").join("..").join("mine.txt")], &Temp), None);

	}

	#[test]
	fn a_stand_in_folder_is_copied_before_the_drop_returns() {

		let Base = std::env::temp_dir().join(format!("fw-stand-in-now-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let (From, To) = (Base.join("fz3-17"), Base.join("to"));
		std::fs::create_dir_all(&From).unwrap();
		std::fs::create_dir_all(&To).unwrap();
		if let Some(Arrived) = super::copy_stand_ins_now(&[From], &To) {
			assert_eq!(Arrived, [To.join("fz3-17")]);
			assert!(Arrived[0].is_dir());
		}
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn drops_older_than_a_day_are_swept() {

		let Temp = std::env::temp_dir().join(format!("fw-archsweep-{}", std::process::id()));
		let (Old, New) = (super::drops_dir(&Temp).join("1"), super::drops_dir(&Temp).join("2"));
		std::fs::create_dir_all(&Old).unwrap();
		std::fs::create_dir_all(&New).unwrap();
		std::fs::write(Old.join("big.bin"), b"x").unwrap();
		let TwoDays = std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 3600);
		#[cfg(windows)]
		{
			use std::os::windows::fs::OpenOptionsExt;
			std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(&Old).unwrap().set_modified(TwoDays).unwrap();
		}
		#[cfg(not(windows))]
		{
			let _ = TwoDays;
			return;
		}
		super::sweep_old_drops(&Temp);
		assert!(!Old.exists(), "the old drop is gone");
		assert!(New.exists(), "today's stays");
		let _ = std::fs::remove_dir_all(&Temp);

	}
}

fn render_backend_badge(p: &Palette) -> impl IntoElement + use<> {

	use gpui_platform_windows::hybrid::{self, RendererMode};
	let Mode = hybrid::mode();
	let Backend = hybrid::current_backend_label();
	let ModeLabel = match Mode {
		RendererMode::Auto => t!("Oto"),
		RendererMode::Gpu => t!("Sabit"),
		RendererMode::Cpu => t!("Sabit"),
	};
	let IsCpu = Backend == "CPU";
	h_flex()
		.id("renderer-badge")
		.px_2()
		.py_0p5()
		.gap_1()
		.items_center()
		.rounded_full()
		.bg(p.hover)
		.hover(|s| s.bg(p.pressed))
		.cursor_pointer()
		.child(Icon::new(if IsCpu { L::Cpu } else { L::Gauge }).size(icon::XS).text_color(if IsCpu { p.danger } else { p.accent }))
		.child(format!("{Backend} · {ModeLabel}"))
		.on_click(|_, _, Cx| {
			use crate::settings::RendererPref;
			let Next = match hybrid::mode() {
				RendererMode::Auto => RendererPref::Gpu,
				RendererMode::Gpu => RendererPref::Cpu,
				RendererMode::Cpu => RendererPref::Auto,
			};
			crate::settings::update(Cx, |s| s.renderer = Next);
		})

}

fn breadcrumbs(path: &Path, Real: bool) -> Vec<(String, Location)> {

	if fw_core::hyperdrive::is_cloud(path) {
		let mut Crumbs = Vec::new();
		let mut folder = fw_core::hyperdrive::CloudPath::parse(path);
		while let Some(c) = folder {
			Crumbs.push((c.name().to_string(), Location::Path(c.address())));
			folder = c.parent();
		}
		Crumbs.reverse();
		return Crumbs;
	}
	if let Some(Server) = fw_win::network::server_root(path) {
		return vec![(fw_core::history::redact_credentials(&Server), Location::Path(path.to_path_buf()))];
	}
	if fw_win::ftp::is_remote(path) {
		return remote_breadcrumbs(path);
	}
	let mut Out = Vec::new();
	let mut Acc = PathBuf::new();
	for Comp in path.components() {
		Acc.push(Comp.as_os_str());
		if matches!(Comp, std::path::Component::RootDir) {
			if let Some(Last) = Out.last_mut() {
				let (_, Loc): &mut (String, Location) = Last;
				*Loc = Location::Path(Acc.clone());
			}
			continue;
		}
		let Label = match fw_win::localized::label_if_known(&Acc).filter(|_| !Real) {
			Some(L) => L.to_string(),
			None => fw_core::history::redact_credentials(Comp.as_os_str().to_string_lossy().trim_end_matches('\\')),
		};
		Out.push((Label, Location::Path(Acc.clone())));
	}
	Out

}

fn remote_breadcrumbs(path: &Path) -> Vec<(String, Location)> {

	let s = path.to_string_lossy().replace('\\', "/");
	let Some(I) = s.find("://") else { return Vec::new() };
	let (Scheme, Rest) = s.split_at(I + 3);
	let Authority = Rest.split('/').next().unwrap_or_default();
	let mut Acc = format!("{Scheme}{Authority}");
	let mut Out = vec![(fw_core::history::redact_credentials(Authority), Location::Path(PathBuf::from(&Acc)))];
	for Seg in Rest[Authority.len()..].split('/').filter(|s| !s.is_empty()) {
		Acc.push('/');
		Acc.push_str(Seg);
		Out.push((Seg.to_string(), Location::Path(PathBuf::from(&Acc))));
	}
	Out

}

pub(crate) fn untargeted_launch_tab(settings: &crate::settings::Settings) -> Location {

	if settings.startup == crate::settings::StartupPref::Pages {
		return settings.startup_pages.first().and_then(|Page| parse_location(Page)).unwrap_or(Location::Home);
	}
	Location::Home

}

fn parse_location(Text: &str) -> Option<Location> {

	let t = Text.trim().trim_matches('"');
	if cfg!(windows) && fw_core::hyperdrive::is_cloud(Path::new(t)) {
		return fw_core::hyperdrive::CloudPath::parse(Path::new(t)).map(|p| Location::Path(p.address()));
	}
	if t.is_empty() {
		return None;
	}
	let Lower = t.to_lowercase();
	if Lower == "home" || Lower == "ana sayfa" {
		return Some(Location::Home);
	}
	if t.starts_with(SHELL_PREFIX) {
		return Some(parse_launch(t).0);
	}
	if let Some(Place) = Location::from_shell_name(t) {
		return Some(Place);
	}
	#[cfg(windows)]
	if t.starts_with("::{") && !fw_win::shellfolder::is_applet(t) {
		return Some(parse_launch(t).0);
	}
	let Expanded = fw_core::addrcmd::tidy_typed_path(&expand_env(t));
	let mut p = PathBuf::from(&Expanded);
	if Expanded.starts_with(crate::aliases::PREFIX) {
		if let Some(r) = crate::aliases::resolve(&Expanded) {
			p = PathBuf::from(r);
		}
	}
	if Expanded.len() == 2 && Expanded.ends_with(':') {
		p = PathBuf::from(format!("{Expanded}\\"));
	}
	if !t.ends_with(['\\', '/']) && let Some(Place) = Location::from_saved_search_file(&p) {
		return Some(Place);
	}
	Some(Location::Path(p))

}

fn expand_env(s: &str) -> String {

	if let Some(r) = crate::aliases::resolve(s) {
		return r;
	}
	if let Some(r) = std::env::var("USERPROFILE").ok().and_then(|Home| fw_core::addrcmd::expand_home(s, &Home)) {
		return r;
	}
	let mut Out = String::new();
	let mut Rest = s;
	while let Some(Start) = Rest.find('%') {
		Out.push_str(&Rest[..Start]);
		let After = &Rest[Start + 1..];
		if let Some(End) = After.find('%') {
			let Name = &After[..End];
			match std::env::var(Name) {
				Ok(v) => Out.push_str(&v),
				Err(_) => {
					Out.push('%');
					Out.push_str(Name);
					Out.push('%');
				}
			}
			Rest = &After[End + 1..];
		} else {
			Out.push_str(&Rest[Start..]);
			Rest = "";
		}
	}
	Out.push_str(Rest);
	let HomeDrive = std::env::var("HOMEDRIVE").unwrap_or_default();
	fw_core::addrcmd::root_on_home_drive(&Out, &HomeDrive)

}

const GLASS_REVEAL_WAIT: std::time::Duration = std::time::Duration::from_millis(300);

const GLASS_FIRST_FRAME: std::time::Duration = std::time::Duration::from_millis(300);

impl Workspace {
	fn start_glass(&mut self, Dark: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Hwnd = crate::look::window::hwnd_of(Window);
		self.glass_gen = self.glass_gen.wrapping_add(1);
		let Attached = Hwnd != 0 && fw_win::glass::attach(Hwnd, Dark);
		if !Attached {
			let Why = match fw_win::glass::state(Hwnd) {
				fw_win::glass::GlassState::Failed(Why) => Why,
				_ => "the window has no handle".into(),
			};
			self.glass_hwnd = Hwnd;
			self.give_up_glass(Why, Cx);
			return;
		}
		self.glass_hwnd = Hwnd;
		self.glass_dark = Some(Dark);
		self.rail_peek_bg = None;
		fw_win::glass::set_freezable(Hwnd, true);
		let Generation = self.glass_gen;
		let Started = std::time::Instant::now();
		Cx.spawn_in(Window, async move |This, Cx| {
			loop {
				let Ok((Shown, Cloaked)) = This.update_in(Cx, |Ws, _, _| (Ws.glass_shown, Ws.glass_cloaked)) else { break };
				if Cloaked && Started.elapsed() >= GLASS_REVEAL_WAIT {
					let _ = This.update_in(Cx, |Ws, Window, _| Ws.reveal_after_glass(Window));
				}
				let Ms = if Shown { 500 } else if Started.elapsed() < GLASS_FIRST_FRAME { 8 } else { 50 };
				Cx.background_executor().timer(std::time::Duration::from_millis(Ms)).await;
				let Ok(GoOn) = This.update_in(Cx, |Ws, Window, Cx| Ws.check_glass(Generation, Window, Cx)) else { break };
				if !GoOn {
					break;
				}
			}
		})
		.detach();

	}

	fn check_glass(&mut self, Generation: u32, Window: &mut Window, Cx: &mut Context<Self>) -> bool {

		if Generation != self.glass_gen || self.glass_hwnd == 0 {
			return false;
		}
		match fw_win::glass::state(self.glass_hwnd) {
			fw_win::glass::GlassState::Failed(Why) => {
				self.give_up_glass(Why, Cx);
				false
			}
			fw_win::glass::GlassState::Off => {
				self.reveal_after_glass(Window);
				false
			}
			fw_win::glass::GlassState::Running => {
				if !self.glass_shown {
					self.glass_shown = true;
					crate::glass::forget_window(self.glass_hwnd);
					crate::glass::set_shown(self.glass_hwnd, true);
					Window.set_background_appearance(WindowBackgroundAppearance::Transparent);
					Cx.notify();
					self.reveal_after_glass(Window);
				}
				let Mode = fw_win::glass::capture_mode();
				if Mode != self.glass_capture {
					self.glass_capture = Mode;
					Cx.notify();
				}
				true
			}
			fw_win::glass::GlassState::Starting => true,
		}

	}

	fn reveal_after_glass(&mut self, Window: &mut Window) {
		if std::mem::take(&mut self.glass_cloaked) {
			let Hwnd = crate::look::window::hwnd_of(Window);
			fw_win::glass::set_opening(Hwnd, false);
			fw_win::window::set_cloaked(Hwnd, false);
			crate::start_mark(if self.glass_shown { "revealed with the glass" } else { "revealed without the glass" });
		}
	}

	fn give_up_glass(&mut self, Why: String, Cx: &mut Context<Self>) {

		log::warn!("glass: giving up on this window, Acrylic is used: {Why}");
		crate::glass::note_failure(&Why);
		if std::mem::take(&mut self.glass_cloaked) && self.glass_hwnd != 0 {
			fw_win::glass::set_opening(self.glass_hwnd, false);
			fw_win::window::set_cloaked(self.glass_hwnd, false);
		}
		if self.glass_hwnd != 0 {
			fw_win::glass::detach(self.glass_hwnd);
			crate::glass::set_shown(self.glass_hwnd, false);
			crate::glass::forget_window(self.glass_hwnd);
		}
		self.glass_hwnd = 0;
		self.glass_dark = None;
		self.glass_shown = false;
		self.glass_failed = true;
		crate::glass::set_failure(Some(Why));
		Cx.notify();

	}

	fn stop_glass(&mut self, Window: &mut Window) {

		self.reveal_after_glass(Window);
		self.glass_gen = self.glass_gen.wrapping_add(1);
		if self.glass_hwnd != 0 {
			fw_win::glass::detach(self.glass_hwnd);
			crate::glass::set_shown(self.glass_hwnd, false);
			crate::glass::forget_window(self.glass_hwnd);
			self.glass_hwnd = 0;
			self.glass_dark = None;
		}
		self.glass_shown = false;
		Window.set_background_appearance(WindowBackgroundAppearance::Opaque);

	}
}

impl Drop for Workspace {
	fn drop(&mut self) {
		if self.glass_hwnd != 0 {
			fw_win::glass::set_opening(self.glass_hwnd, false);
			fw_win::glass::detach(self.glass_hwnd);
			crate::glass::set_shown(self.glass_hwnd, false);
			crate::glass::forget_window(self.glass_hwnd);
		}
	}
}

impl Render for Workspace {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		{
			static FIRST: std::sync::Once = std::sync::Once::new();
			FIRST.call_once(|| crate::start_mark("first render"));
		}
		if fw_win::handover::tracing() {
			static SEEN: std::sync::Mutex<Vec<gpui::EntityId>> = std::sync::Mutex::new(Vec::new());
			let Id = Cx.entity_id();
			let mut Seen = SEEN.lock().unwrap_or_else(|E| E.into_inner());
			if !Seen.contains(&Id) {
				Seen.push(Id);
				fw_win::handover::trace("window: first render");
			}
		}
		crate::image_cache::set_ui_scale(Window.scale_factor());
		let Rem = crate::settings::text_rem();
		if f32::from(Window.rem_size()) != Rem {
			Window.set_rem_size(px(Rem));
		}
		let Prefs = Cx.global::<crate::settings::Settings>();
		if self.sidebar_width_explorer_mode != Prefs.windows_file_explorer_theme {
			self.sidebar_width_explorer_mode = Prefs.windows_file_explorer_theme;
			self.sidebar_w = if self.sidebar_width_explorer_mode {
				Prefs.sidebar_width_for_explorer_look()
			} else {
				Prefs.sidebar_width
			}
			.clamp(SIDEBAR_MIN, SIDEBAR_MAX);
		}
		if !self.tabs.is_empty() && address_edit_stale(self.editing_address, self.address_edit_loc.as_ref(), self.active_tab().read(Cx).location()) {
			self.finish_address_edit();
			self.focus_active(Window, Cx);
		} else if Window.focused(Cx).is_none() && !self.tabs.is_empty() {
			self.focus_active(Window, Cx);
		}
		let p = Palette::for_window(Window);
		let PickerMatte = self.picker.is_some()
			&& !Cx.global::<crate::settings::Settings>().picker_see_through
			&& !matches!(Cx.global::<crate::settings::Settings>().backdrop_in_use(), crate::settings::BackdropPref::Mica | crate::settings::BackdropPref::MicaAlt);
		let p = if PickerMatte { p.matte() } else { p };
		let Prefs = Cx.global::<crate::settings::Settings>();
		let (Backdrop, Tint, BgImage, BgOpacity, ShowToolbar, ShowStatusbar) = (
			Prefs.backdrop_in_use(),
			Prefs.tint,
			Prefs.background_image.clone(),
			Prefs.background_opacity,
			Prefs.show_toolbar,
			Prefs.show_statusbar,
		);
		let WindowsTheme = Prefs.windows_file_explorer_theme;
		let Compact = Prefs.compact_window;
		let Surface = crate::transfer_view::surface(Cx.global::<crate::settings::Settings>().transfer_progress, ShowStatusbar, self.picker.is_some());
		let Handle = Window.window_handle();
		let StripDue = Surface == crate::transfer_view::Surface::Strip && crate::transfer_view::strip_due(&self.ops, Handle, Cx);
		let ShowStatusbar = ShowStatusbar && (StripDue || !matches!(self.active_tab().read(Cx).location(), Location::Home | Location::Settings | Location::WhatsNew));
		use crate::settings::BackdropPref;
		if self.backdrop_pref_seen != Some(Backdrop) {
			if self.backdrop_pref_seen.is_some() {
				crate::glass::set_failure(None);
			}
			self.backdrop_pref_seen = Some(Backdrop);
			self.glass_failed = false;
		}
		let Backdrop = if crate::glass::forced() { BackdropPref::Glass } else { Backdrop };
		let Backdrop = if Backdrop == BackdropPref::Glass && (self.glass_failed || !crate::settings::glass_gpu()) { BackdropPref::Acrylic } else { Backdrop };
		let Black = crate::settings::theme_override() == crate::settings::ThemePref::Black;
		let Backdrop = if PickerMatte || Black { BackdropPref::Solid } else { Backdrop };
		if self.applied_backdrop != Some(Backdrop) {
			let FirstBackdrop = self.applied_backdrop.is_none();
			let WasGlass = self.applied_backdrop == Some(BackdropPref::Glass);
			self.applied_backdrop = Some(Backdrop);
			if WasGlass {
				self.stop_glass(Window);
			}
			Window.set_background_appearance(theme::main_window_material(match Backdrop {
				BackdropPref::Mica => WindowBackgroundAppearance::MicaBackdrop,
				BackdropPref::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
				BackdropPref::Acrylic => WindowBackgroundAppearance::Blurred,
				BackdropPref::Solid if crate::settings::solid_cleartype() => WindowBackgroundAppearance::Opaque,
				BackdropPref::Solid => WindowBackgroundAppearance::MicaBackdrop,
				BackdropPref::Glass => WindowBackgroundAppearance::MicaBackdrop,
			}));
			fw_win::window::set_system_corners(crate::look::window::hwnd_of(Window));
			if Backdrop == BackdropPref::Glass {
				if FirstBackdrop {
					let Hwnd = crate::look::window::hwnd_of(Window);
					if Hwnd != 0 {
						fw_win::glass::set_opening(Hwnd, true);
						fw_win::window::set_cloaked(Hwnd, true);
						self.glass_cloaked = true;
					}
				}
				self.start_glass(p.dark, Window, Cx);
			}
		}
		if self.glass_hwnd != 0 && self.glass_dark != Some(p.dark) {
			self.glass_dark = Some(p.dark);
			fw_win::glass::set_dark(self.glass_hwnd, p.dark);
		}
		let mut BackdropLayers: Vec<AnyElement> = Vec::new();
		if let Some(c) = Tint {
			let mut h: Hsla = rgb(c).into();
			h.a = if p.dark { 0.22 } else { 0.16 };
			BackdropLayers.push(div().absolute().inset_0().bg(h).into_any_element());
		}
		if let Some(path) = BgImage {
			BackdropLayers.push(
				img(path)
					.absolute()
					.inset_0()
					.size_full()
					.object_fit(ObjectFit::Cover)
					.opacity(BgOpacity.clamp(0.05, 0.6))
					.into_any_element(),
			);
		}
		let FrameKey = (p.dark, Window.appearance());
		if self.frame_dark != Some(FrameKey) {
			self.frame_dark = Some(FrameKey);
			self.rail_peek_bg = None;
			use raw_window_handle::{HasWindowHandle, RawWindowHandle};
			if let Ok(h) = Window.window_handle() {
				if let RawWindowHandle::Win32(w) = h.as_raw() {
					fw_win::window::set_dark_mode(w.hwnd.get(), p.dark);
				}
			}
		}
		self.viewport_w = f32::from(Window.viewport_size().width);
		let GlassOn = self.glass_shown && self.glass_hwnd != 0;
		self.tab_lens = GlassOn;
		self.tab_lens_claimed = false;
		self.plus_lens_claimed = false;
		let VerticalTabs = Cx.global::<crate::settings::Settings>().vertical_tabs && self.compact.is_none();
		if self.tabs_vertical != VerticalTabs {
			self.tabs_vertical = VerticalTabs;
			self.tab_scrolled_to = None;
			self.tab_scroll = ScrollHandle::new();
		}
		let VtabW = if VerticalTabs {
			let s = Cx.global::<crate::settings::Settings>();
			vertical_tabs_layout(s.vertical_tabs_width, s.vertical_tabs_collapsed, self.viewport_w).0
		} else {
			0.
		};
		let Titlebar = {
			let mut Hp = p;
			if Cx.global::<crate::settings::Settings>().accent_active_tab {
				Hp.tab_active = theme::wash(p.tab_active, p.accent, theme::accent_wash_amount(&p) * 2.);
			}
			self.render_titlebar(&Hp, Window, Cx)
		};
		self.tab_lens = false;
		let StripFrame = crate::glass::StripFrame {
			on_screen: true,
			tab_claimed: self.tab_lens_claimed,
			plus_claimed: self.plus_lens_claimed,
		};
		let Toolbar = self.render_toolbar((self.viewport_w - VtabW).max(0.), &p, Window, Cx);
		let BookmarksBar = self.render_bookmarks_bar(&p, Window, Cx);
		let OnHome = {
			let s = Cx.global::<crate::settings::Settings>();
			if s.windows_file_explorer_theme { s.commandbar_on_home_explorer_look } else { s.commandbar_on_home }
		};
		let ShowsFiles = matches!(self.active_tab().read(Cx).location(), Location::Path(_) | Location::Search { .. } | Location::Library { .. } | Location::Tag(_) | Location::Shell { .. } | Location::RecycleBin);
		let ShowCommandbar = ShowsFiles || (OnHome && matches!(self.active_tab().read(Cx).location(), Location::Home));
		let Commandbar = (ShowCommandbar && ShowToolbar).then(|| self.render_commandbar(&p, Window, Cx).into_any_element());
		let OverList = Cx.global::<crate::settings::Settings>().commandbar_over_list;
		let (TopCommandbar, ContentCommandbar) = if WindowsTheme && !OverList { (Commandbar, None) } else { (None, Commandbar) };
		let FilterStrip = if ShowsFiles { self.render_filter_bar(&p, Window, Cx) } else { None };
		let SideW = if self.sidebar_rail { RAIL_W } else { self.sidebar_w };
		let ShowSidebar = main_sidebar_visible(self.sidebar_open, self.compact.is_some(), self.viewport_w, SideW, VtabW);
		let NarrowSidebar = narrow_sidebar_mode(self.compact.is_some(), self.viewport_w, SideW, VtabW);
		if !NarrowSidebar {
			self.narrow_sidebar_open = false;
		}
		let PreviewBottom = self.preview_at_bottom(Cx);
		let SideUsed = if ShowSidebar { SideW } else { 0. };
		let LeftInset = if !WindowsTheme && !Compact && !ShowSidebar { 8. } else { 0. };
		let ContentSideUsed = SideUsed + LeftInset + VtabW;
		let (ViewportH, PreviewStacked) = if PreviewBottom { (f32::from(Window.viewport_size().height), self.preview_stacked(Cx)) } else { (0., false) };
		let RoomForPreview = self.preview_room(PreviewBottom, PreviewStacked, ContentSideUsed, ViewportH);
		self.sidebar_lens = GlassOn && !self.sidebar_rail;
		self.sidebar_lens_claimed.set(false);
		self.ensure_side_tree(Window, Cx);
		self.sidebar_kb_ring = (Cx.global::<crate::settings::Settings>().tab_focus_cycle && self.sidebar_focus.is_focused(Window)).then_some(self.sidebar_kb);
		let Sidebar = ShowSidebar.then(|| self.render_sidebar(&p, Cx));
		self.sidebar_lens = false;
		let Plan = crate::glass::lens_plan(
			GlassOn,
			ShowSidebar && !self.sidebar_rail,
			self.sidebar_lens_claimed.get(),
			matches!(self.active_tab().read(Cx).location(), Location::Settings),
			StripFrame,
		);
		if let Some(Fade) = Plan.clear_sidebar {
			crate::glass::clear_lens(self.glass_hwnd, crate::glass::SLOT_SIDEBAR, Fade);
		}
		if let Some(Fade) = Plan.clear_tab {
			crate::glass::clear_lens(self.glass_hwnd, crate::glass::SLOT_TAB, Fade);
		}
		if let Some(Fade) = Plan.clear_new_tab {
			crate::glass::clear_lens(self.glass_hwnd, crate::glass::SLOT_NEW_TAB, Fade);
		}
		if GlassOn && !Plan.settings_owner {
			crate::glass::clear_lens(self.glass_hwnd, crate::glass::SLOT_SETTINGS, false);
		}
		self.assign_settings_lens(Plan.settings_owner, Cx);
		let PeekWanted = ShowSidebar && self.sidebar_rail && (self.rail_peek[0] || self.rail_peek[1]);
		if PeekWanted != self.rail_peek_open {
			self.rail_peek_open = PeekWanted;
			if PeekWanted {
				self.side_tree.sync_peek_from_rail();
			} else {
				self.side_tree.sync_rail_from_peek();
			}
			self.rail_peek_serial += 1;
			self.rail_peek_closing = !PeekWanted && crate::settings::animations();
			if self.rail_peek_closing {
				let Serial = self.rail_peek_serial;
				Cx.spawn(async move |This, Cx| {
					Cx.background_executor().timer(std::time::Duration::from_millis(130u64)).await;
					let _ = This.update(Cx, |Ws, Cx| {
						if Ws.rail_peek_serial == Serial {
							Ws.rail_peek_closing = false;
							Cx.notify();
						}
					});
				})
				.detach();
			}
		} else if PeekWanted {
			self.side_tree.apply_pending_peek_sync();
		}
		if !self.sidebar_rail {
			self.rail_peek_closing = false;
		}
		let Peek = (PeekWanted || self.rail_peek_closing).then(|| {
			self.sidebar_rail = false;
			self.set_tree_peek(true);
			let Full = self.render_sidebar(&p, Cx);
			self.set_tree_peek(false);
			self.sidebar_rail = true;
			let (FullW, opening, Serial) = (self.sidebar_w, PeekWanted, self.rail_peek_serial);
			let Rtl = gpui::layout_rtl();
			let OverLine = if Rtl && WindowsTheme && !GlassOn { -1. } else { 0. };
			let Panel = from_rail_edge(div().id("rail-peek").absolute().top_0(), OverLine, Rtl)
				.h_full()
				.w(px(FullW))
				.overflow_hidden()
				.bg(rail_peek_bg_color(GlassOn, self.rail_peek_bg.filter(|c| rail_peek_color_matches(*c, p.dark)), p.content_bg))
				.map(|D| if Rtl { D.border_l_1().rounded_l(theme::RADIUS) } else { D.border_r_1().rounded_r(theme::RADIUS) })
				.border_color(p.border)
				.shadow_lg()
				.occlude()
				.on_hover(Cx.listener(|This, h: &bool, _, Cx| {
					This.rail_peek[1] = *h;
					Cx.notify();
				}))
				.child(div().h_full().w(px(FullW)).when(Rtl, |D| D.ml(px(-1.))).flex_shrink_0().child(Full))
				.child(resize_handle("rail-peek-resize", ResizeSidebar, false, Rtl));
			if !crate::settings::animations() {
				return Panel.into_any_element();
			}
			let (Ms, Bounce) = if opening { (240u64, 0.18f32) } else { (130u64, 0.0) };
			Panel
				.with_animation(
					("rail-peek-move", Serial as usize),
					Animation::new(std::time::Duration::from_millis(Ms)).with_easing(move |t| fw_win::dock::spring::curve_with(t, Bounce)),
					move |El, t| {
						let Shown = if opening { t } else { 1.0 - t };
						El.w(px(rail_peek_width(FullW, Shown)))
					},
				)
				.into_any_element()
		});
		let GlassPeek = GlassOn && Peek.is_some();
		let NarrowDrawer = (NarrowSidebar && self.narrow_sidebar_open).then(|| {
			let WasRail = self.sidebar_rail;
			self.sidebar_rail = false;
			let Full = self.render_sidebar(&p, Cx);
			self.sidebar_rail = WasRail;
			let DrawerW = self.sidebar_w.min((self.viewport_w - VtabW - 32.0).max(160.0));
			let Rtl = gpui::layout_rtl();
			let Panel = from_rail_edge(div().id("narrow-sidebar-drawer").absolute().top_0(), 0., Rtl)
				.h_full()
				.w(px(DrawerW))
				.overflow_hidden()
				.bg(rail_peek_bg_color(GlassOn, self.rail_peek_bg.filter(|c| rail_peek_color_matches(*c, p.dark)), p.content_bg))
				.map(|D| if Rtl { D.border_l_1().rounded_l(theme::RADIUS) } else { D.border_r_1().rounded_r(theme::RADIUS) })
				.border_color(p.border)
				.shadow_lg()
				.occlude()
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.child(div().h_full().w(px(DrawerW)).flex_shrink_0().child(Full));
			div()
				.id("narrow-sidebar-backdrop")
				.absolute()
				.inset_0()
				.occlude()
				.on_mouse_down(MouseButton::Left, Cx.listener(|This, _, _, Cx| {
					Cx.stop_propagation();
					This.narrow_sidebar_open = false;
					Cx.notify();
				}))
				.on_mouse_up(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_click(|_, _, Cx| Cx.stop_propagation())
				.on_mouse_down(MouseButton::Right, Cx.listener(|This, _, _, Cx| {
					Cx.stop_propagation();
					This.narrow_sidebar_open = false;
					Cx.notify();
				}))
				.on_mouse_up(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
				.child(Panel)
				.into_any_element()
		});
		let StripBarW = (Surface == crate::transfer_view::Surface::Strip).then(|| (f32::from(Window.viewport_size().width) - ContentSideUsed - 10.0).max(0.0));
		let Cards = (Surface == crate::transfer_view::Surface::Card)
			.then(|| crate::transfer_view::cards(&self.ops, &p, if ShowStatusbar { 44.0 } else { 12.0 }, Handle, Cx))
			.flatten();
		let Status = self.render_statusbar(&p, StripBarW, Handle, Cx);
		let FooterW = f32::from(Window.viewport_size().width) - ContentSideUsed - 10.0;
		let PickerFooter = self.picker.clone().map(|Pk| crate::picker::footer(self, &Pk, &p, FooterW, Window, Cx));
		let StarStrip = (self.picker.is_none() && crate::installer::star_due(Cx.global::<crate::settings::Settings>())).then(|| {
			let action = |Id: &'static str, Label: &'static str, Star: bool| {
				div()
					.id(Id)
					.px_2()
					.py_0p5()
					.rounded(theme::RADIUS_SM)
					.cursor_pointer()
					.when(Star, |D| D.text_color(p.accent))
					.hover(|s| s.bg(p.hover))
					.child(Label)
					.on_click(move |_, _, Cx| {
						if Star {
							std::thread::spawn(|| {
								let _ = fw_win::shell::open(std::path::Path::new(crate::installer::REPO));
							});
						}
						crate::settings::update(Cx, crate::suggest::star_answered);
					})
			};
			h_flex()
				.flex_shrink_0()
				.px_3()
				.py_1()
				.gap_2()
				.items_center()
				.border_t_1()
				.border_color(p.divider)
				.text_xs()
				.text_color(p.text_secondary)
				.child(Icon::new(L::Star).size(icon::XS).text_color(p.accent))
				.child(div().flex_1().child(t!("foldwick işinize yarıyor mu? GitHub'da bir yıldız, başkalarının da bulmasına yardım eder.")))
				.child(action("star-yes", t!("Yıldız ver"), true))
				.child(action("star-no", t!("Bir daha gösterme"), false))
		});
		let TipStrip = if self.picker.is_none() {
			crate::notices::strip(&p, Cx).or_else(|| {
				let Busy = self.ops.read(Cx).running() > 0;
				crate::suggest::strip(&p, Busy, Cx)
			})
		} else {
			None
		};
		let FolderTitle = self.active_tab().read(Cx).title(Cx);
		let Title = window_title_for(self.tabs[self.active].name.as_deref(), &FolderTitle, Cx.global::<crate::settings::Settings>().hide_app_name_in_title);
		if Title != self.last_title {
			Window.set_window_title(&Title);
			self.last_title = Title;
		}
		let (Session, Panes, Marks) = self.session_now(Cx);
		let Key = session_key(&Session, &Panes, &Marks);
		if Key != self.last_session && self.picker.is_none() {
			self.last_session = Key;
			let Used = self.tabs_used(Cx);
			let Active = self.active;
			Cx.defer(move |Cx| {
				Cx.update_global::<crate::settings::Settings, _>(|s, _| {
					s.session_tabs = Session;
					s.session_panes = Panes;
					s.session_tab_marks = Marks;
					s.session_tab_used = Used;
					s.session_active = Active;
				});
				let Snapshot = Cx.global::<crate::settings::Settings>().clone();
				std::thread::spawn(move || Snapshot.save());
			});
		}
		let TabState = self.tabs[self.active].clone();
		let Content: AnyElement = match &TabState.right {
			None => div().size_full().child(TabState.left.clone()).into_any_element(),
			Some(Right) => {
				let SideBySide = Cx.global::<crate::settings::Settings>().dual_pane_vertical;
				let Split = Some(Cx.global::<crate::settings::Settings>().dual_pane_split).filter(|s| s.is_finite()).map_or(0.5, |s| s.clamp(SPLIT_MIN, SPLIT_MAX));
				let ShowPaths = Cx.global::<crate::settings::Settings>().dual_pane_paths;
				let pane = |View: Entity<FolderView>, IsRight: bool, Active: bool, Cx: &mut Context<Self>| {
					let PaneButtons = Cx.global::<crate::settings::Settings>().pane_nav_buttons;
					let DriveMenu = Cx.global::<crate::settings::Settings>().drive_menu_on_path_click;
					let DriveBounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>> = Default::default();
					let PathStrip = (ShowPaths || PaneButtons).then(|| {
						let v = View.read(Cx);
						let (CanBack, CanUp) = (v.history.can_back(), v.location().parent().is_some());
						let Steps: Vec<(String, PathBuf)> = match v.location().path().filter(|_| ShowPaths) {
							Some(path) => {
								let mut Steps: Vec<(String, PathBuf)> = path.ancestors().map(|A| (fw_core::history::display_name(A), A.to_path_buf())).collect();
								Steps.reverse();
								Steps
							}
							None => Vec::new(),
						};
						let Title = Steps.is_empty().then(|| v.title(Cx));
						let Steps: Vec<(String, PathBuf)> = if Steps.len() > 5 {
							let n = Steps.len();
							let mut Kept = vec![Steps[0].clone(), ("…".to_string(), Steps[n - 4].1.clone())];
							Kept.extend(Steps[n - 3..].iter().cloned());
							Kept
						} else {
							Steps
						};
						let Last = Steps.len().saturating_sub(1);
						let Color = if Active { p.text } else { p.text_secondary };
						let NavButton = |Id: &'static str, icon: L, Enabled: bool, Tip: &'static str, Go: fn(&mut FolderView, &mut Context<FolderView>), Cx: &mut Context<Self>| {
							let View = View.clone();
							div()
								.id((Id, usize::from(IsRight)))
								.role(Role::Button)
								.aria_label(accessible_name(Tip))
								.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx))
								.size(px(20.))
								.flex_none()
								.flex()
								.items_center()
								.justify_center()
								.rounded(px(3.))
								.text_color(if Enabled { p.text } else { p.text_tertiary })
								.when(Enabled, |D| {
									D.cursor_pointer().hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)).on_click(Cx.listener(move |This, _: &ClickEvent, _, Cx| {
										Cx.stop_propagation();
										This.set_active_pane(IsRight, Cx);
										View.update(Cx, |v, Cx| Go(v, Cx));
									}))
								})
								.child(Icon::new(icon).size(icon::SM))
						};
						let Buttons = PaneButtons.then(|| {
							h_flex()
								.flex_none()
								.gap_0p5()
								.mr_1()
								.child(NavButton("pane-back", L::ArrowLeft, CanBack, t!("Geri"), |v, Cx| v.back(Cx), Cx))
								.child(NavButton("pane-up", L::ArrowUp, CanUp, t!("Yukarı"), |v, Cx| v.up(Cx), Cx))
						});
						div()
							.flex_none()
							.h(if WindowsTheme { px(32.) } else { theme::ROW_H })
							.pt(px(2.))
							.px_2()
							.flex()
							.items_center()
							.border_b_1()
							.border_color(p.divider)
							.text_xs()
							.text_color(Color)
							.overflow_hidden()
							.whitespace_nowrap()
							.children(Buttons)
							.when_some(Title, |D, t| D.px_3().text_ellipsis().child(t))
							.children(Steps.into_iter().enumerate().map(|(I, (Name, Dir))| {
								let View = View.clone();
								let OpensDrives = drive_picker::path_click_opens_drives(DriveMenu, false, I, drive_picker::is_drive_path(&Dir));
								let (SegBounds, ClickBounds) = (DriveBounds.clone(), DriveBounds.clone());
								h_flex()
									.flex_none()
									.items_center()
									.when(I > 0, |D| D.child(div().px_0p5().text_color(p.text_tertiary).child("›")))
									.child(
										div()
											.id(("pane-step", usize::from(IsRight) * 4096 + I))
											.relative()
											.px_1()
											.rounded(px(3.))
											.when(I == Last, |D| D.font_weight(FontWeight::MEDIUM))
											.when(I < Last || OpensDrives, |D| D.cursor_pointer().hover(|s| s.bg(p.hover)))
											.when(OpensDrives, |D| {
												D.child(canvas(move |Bounds, _, _| SegBounds.set(Bounds), |_, _, _, _| ()).absolute().size_full())
											})
											.child(Name)
											.when(OpensDrives, |D| {
												D.on_click(Cx.listener(move |This, _: &ClickEvent, Window, Cx| {
													Cx.stop_propagation();
													let B = ClickBounds.get();
													This.open_drive_picker_at(Some(IsRight), Some(point(B.left(), B.bottom() + px(2.))), Window, Cx);
												}))
											})
											.when(I < Last && !OpensDrives, |D| {
												D.on_click(Cx.listener(move |_, _: &ClickEvent, _, Cx| {
													View.update(Cx, |v, Cx| v.go_up_to(Location::Path(Dir.clone()), Cx));
												}))
											}),
									)
							}))
					});
					let HasStrip = PathStrip.is_some();
					div()
						.map(|D| match (IsRight, SideBySide) {
							(true, _) => D.flex_1(),
							(false, true) => D.flex_none().w(relative(Split)),
							(false, false) => D.flex_none().h(relative(Split)),
						})
						.min_w_0()
						.min_h_0()
						.when(SideBySide, |D| D.h_full())
						.when(!SideBySide, |D| D.w_full())
						.relative()
						.capture_any_mouse_down(Cx.listener(move |This, _: &MouseDownEvent, _, Cx| {
							if let Some(s) = This.picker() {
								s.touched.set(true);
							}
							This.set_active_pane(IsRight, Cx)
						}))
						.when_some(PathStrip, |D, Strip| D.flex().flex_col().child(Strip).child(div().flex_1().min_h_0().child(View.clone())))
						.when(!HasStrip, |D| D.child(View.clone()))
						.when(Active, |D| {
							D.child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(p.accent))
						})
				};
				let Left = pane(TabState.left.clone(), false, !TabState.right_active, Cx);
				let Right = pane(Right.clone(), true, TabState.right_active, Cx);
				let Handle = div()
					.id("split-resize")
					.absolute()
					.map(|D| {
						if SideBySide {
							let At = if gpui::layout_rtl() { 1. - Split } else { Split };
							D.top_0().bottom_0().left(relative(At)).ml(px(-3.)).w(px(7.)).cursor_col_resize()
						} else {
							D.left_0().right_0().top(relative(Split)).mt(px(-3.)).h(px(7.)).cursor_row_resize()
						}
					})
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.on_drag(ResizeSplit, |_, _, _, Cx| Cx.new(|_| ResizeGhost));
				let Follow = Cx.listener(move |_, E: &DragMoveEvent<ResizeSplit>, _, Cx| {
					let Share = if SideBySide {
						let X = pane_drag_width(f32::from(E.event.position.x), f32::from(E.bounds.left()), f32::from(E.bounds.right()), gpui::layout_rtl());
						split_share(X, 0., f32::from(E.bounds.size.width))
					} else {
						split_share(f32::from(E.event.position.y), f32::from(E.bounds.top()), f32::from(E.bounds.size.height))
					};
					if (Share - Cx.global::<crate::settings::Settings>().dual_pane_split).abs() > 0.001 {
						crate::settings::update_live(Cx, |s| s.dual_pane_split = Share);
					}
				});
				if SideBySide {
					h_flex().size_full().relative().on_drag_move(Follow).child(Left).child(div().flex_none().w(px(1.)).h_full().bg(p.divider)).child(Right).child(Handle).into_any_element()
				} else {
					v_flex().size_full().relative().on_drag_move(Follow).child(Left).child(div().flex_none().h(px(1.)).w_full().bg(p.divider)).child(Right).child(Handle).into_any_element()
				}
			}
		};
		let Previewable = {
			let Loc = self.active_tab().read(Cx).location();
			Loc.path().is_some() || Loc.cloud_address().is_some() || matches!(Loc, Location::Search { .. } | Location::Shell { .. })
		};
		let ContentLeftBorderW = if WindowsTheme { 0. } else { CONTENT_BORDER_W };
		let ContentRightInsetW = if !WindowsTheme && !Compact { CONTENT_BORDER_W + CONTENT_CARD_RIGHT_MARGIN_W } else { 0. };
		let MainRowWidth = (self.viewport_w - ContentSideUsed - ContentLeftBorderW - ContentRightInsetW).max(0.);
		let NarrowMode = Cx.global::<crate::settings::Settings>().preview_narrow_mode;
		let NarrowRight = !PreviewBottom && !RoomForPreview;
		self.preview_narrow_float &= NarrowRight && self.preview_open && NarrowMode == crate::settings::NarrowPreviewMode::Hide;
		let FloatingPreview = NarrowRight && (NarrowMode == crate::settings::NarrowPreviewMode::Float || self.preview_narrow_float);
		self.floating_preview_row = FloatingPreview.then_some(MainRowWidth);
		let ForceNormalPreview = NarrowMode == crate::settings::NarrowPreviewMode::Normal
			&& normal_narrow_preview_fits(PreviewBottom, RoomForPreview, MainRowWidth);
		let HasRoom = RoomForPreview || FloatingPreview || ForceNormalPreview;
		let PaneShown = self.preview_open && self.compact.is_none() && HasRoom && Previewable;
		#[cfg(windows)]
		self.sync_cloud_preview(PaneShown, Window.is_window_active(), Cx);
		#[cfg(windows)]
		self.sync_device_preview(PaneShown, Cx);
		let RightPreviewWidth = docked_right_preview_width(
			PaneShown,
			PreviewBottom,
			FloatingPreview,
			ForceNormalPreview,
			self.preview_w,
			MainRowWidth,
		);
		let ShelfW = shelf_width(self.shelf_open, MainRowWidth, RightPreviewWidth);
		let Shelf = ShelfW.map(|Width| {
			div()
				.w(px(Width))
				.flex_shrink_0()
				.h_full()
				.border_l_1()
				.border_color(p.divider)
				.child(self.shelf.clone())
		});
		let VerticalRail = VerticalTabs.then(|| self.render_vertical_tabs(&p, Window, Cx));
		if self.preview_no_room == HasRoom {
			self.preview_no_room = !HasRoom;
			Cx.notify();
		}
		let OverlayOpen = self.dialog.is_some() || crate::prompt::current(Window, Cx).is_some() || crate::conflict_dialog::current(Window, Cx).is_some() || self.ops.read(Cx).open || self.palette.is_some() || self.quick_jump.is_some() || self.bulk.is_some() || crate::organizer::is_open(Window, Cx) || crate::prop_chooser::is_open(Window, Cx) || crate::torrent_choice::is_open(Window, Cx);
		let RecentList = if OverlayOpen { None } else { self.render_recent_list(&p, Window, Cx) };
		let Covered = !PaneShown || OverlayOpen || RecentList.is_some() || self.quick_look.is_some();
		self.preview.update(Cx, |Pv, _| Pv.set_occluded(Covered));
		if Window.is_window_active() {
			fw_win::fileops::set_dialog_owner(crate::look::window::hwnd_of(Window));
		}
		if Cx.global::<crate::settings::Settings>().space_quicklook
			&& Window.is_window_active()
			&& let Some((path, E)) = self.active_tab().read(Cx).preview_target()
		{
			crate::quicklook::selection_is(&path, E.size);
		}
		if Cx.global::<crate::settings::Settings>().space_seer
			&& Window.is_window_active()
			&& let Some((path, _)) = self.active_tab().read(Cx).preview_target()
			&& crate::archive_view::split_inside(&path).is_none()
		{
			crate::seer::selection_is(&path);
		}
		let LookOpen = crate::folder_view::QUICK_LOOK_OPEN.load(std::sync::atomic::Ordering::Relaxed);
		if LookOpen && Window.is_window_active() {
			if let Some((path, E)) = self.active_tab().read(Cx).preview_target() {
				let mut Last = LOOK_FOLLOWED.lock().unwrap();
				if Last.as_ref() != Some(&path) {
					*Last = Some(path.clone());
					crate::archive_view::look_send(path, E.size, true);
				}
			}
		}
		let QlTarget = self.quick_look.as_ref().and_then(|_| self.active_tab().read(Cx).preview_target());
		if self.quick_look.is_some() && QlTarget.is_none() {
			self.close_quick_look(Cx);
		}
		let QuickLookLayer = self.quick_look.clone().map(|Ql| {
			Ql.update(Cx, |Pv, Cx| {
				Pv.set_occluded(OverlayOpen);
				Pv.set_target(QlTarget, Cx);
			});
			div()
				.id("quick-look")
				.absolute()
				.inset_0()
				.flex()
				.items_center()
				.justify_center()
				.bg(hsla(0., 0., 0., 0.45))
				.on_mouse_down(MouseButton::Left, Cx.listener(|This, _, _, Cx| This.close_quick_look(Cx)))
				.child(
					div()
						.id("quick-look-card")
						.w(relative(0.8))
						.h(relative(0.82))
						.p_4()
						.rounded(theme::RADIUS)
						.bg(p.card_bg)
						.border_1()
						.border_color(p.border)
						.shadow_lg()
						.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
						.child(Ql)
						.with_animation("ql-in", Animation::new(std::time::Duration::from_millis(140)).with_easing(ease_out_quint()), |El, t| {
							El.opacity(t)
						}),
				)
		});
		let preview = if PaneShown && !PreviewBottom {
			if self.active_tab().read(Cx).renaming.is_none() {
				let Target = self.pane_target(Cx);
				self.preview.update(Cx, |Pv, Cx| Pv.set_target(Target, Cx));
			}
			let Pair = self.preview_pair(Cx);
			self.preview.update(Cx, |Pv, Cx| Pv.set_pair(Pair, Cx));
			if FloatingPreview {
				let Pw = self.preview_w.min((MainRowWidth - 40.0f32).max(PREVIEW_MIN)).min(MainRowWidth);
				Some(
					div()
						.w(px(Pw))
						.absolute()
						.top_0()
						.bottom_0()
						.right_0()
						.bg(p.window_bg)
						.shadow_lg()
						.border_l_1()
						.border_color(p.divider)
						.child(self.pane_content(&p, Cx))
						.on_key_down(Cx.listener(Self::preview_key))
						.child(resize_handle("preview-resize", ResizePreview, true, false)),
				)
			} else {
				Some(
					div()
						.w(px(RightPreviewWidth))
						.flex_shrink_0()
						.h_full()
						.relative()
						.border_l_1()
						.border_color(p.divider)
						.child(self.pane_content(&p, Cx))
						.on_key_down(Cx.listener(Self::preview_key))
						.child(resize_handle("preview-resize", ResizePreview, true, gpui::layout_rtl())),
				)
			}
		} else {
			None
		};
		let BottomPane = self.preview_bottom_pane(preview_dock::BottomFrame { bottom: PreviewBottom, shown: PaneShown, stacked: PreviewStacked, side_w: ContentSideUsed, viewport_h: ViewportH }, &p, Cx);
		let ListSlot = div()
			.flex_1()
			.min_w_0()
			.h_full()
			.relative()
			.when(self.ext_tab_drag_over, |D| D.bg(p.selection))
			.drag_over::<TabDrag>(move |s, _, _, _| s.bg(p.selection))
			.on_drop(Cx.listener(|This, D: &TabDrag, Window, Cx| {
				hide_tab_drag_popup(Cx);
				This.detach_tab(D.ix, Window, Cx)
			}))
			.child(Content);
		let MainRow: AnyElement = if PreviewBottom {
			self.preview_bottom_row(ListSlot, Shelf, BottomPane, Cx)
		} else {
			h_flex().flex_1().min_h_0().relative().child(ListSlot).children(Shelf).children(preview).into_any_element()
		};

		let mut menu = crate::fluent_menu::current(Window, Cx);
		let Workspace = v_flex()
			.id("workspace")
			.capture_key_up(Cx.listener(|This, Ev: &KeyUpEvent, _, _| This.parent_backspace.release(&Ev.keystroke)))
			.on_modifiers_changed(Cx.listener(|This, Ev: &ModifiersChangedEvent, _, Cx| {
				if !Ev.modifiers.modified() {
					This.recent_keys_let_go(Cx);
				}
			}))
			.capture_any_mouse_down(Cx.listener(|This, Ev: &MouseDownEvent, _, Cx| {
				fw_win::dnd::sweep_drag_images();
				if This.recent_picked && Ev.click_count > 1 {
					Cx.stop_propagation();
				} else {
					This.recent_picked = false;
				}
			}))
			.on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.nav_history(Window, Cx, |v, Cx| v.back(Cx))))
			.on_mouse_down(MouseButton::Navigate(NavigationDirection::Forward), Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.nav_history(Window, Cx, |v, Cx| v.forward(Cx))))
			.child(fw_ui::selection::Selection::for_window(Window, Cx))
			.children(RecentList.as_ref().and(self.recent_list.as_ref()).map(|L| crate::recent_tab_list::wheel(&L.scroll)))
			.on_mouse_up_out(MouseButton::Left, Cx.listener(|This, Ev: &MouseUpEvent, Window, Cx| This.tab_released_outside(Ev, Window, Cx)))
			.capture_any_mouse_up(Cx.listener(|This, Ev: &MouseUpEvent, Window, Cx| {
				if Ev.button == MouseButton::Left && TAB_DRAGGED.load(std::sync::atomic::Ordering::Relaxed) >= 0 {
					This.tab_released_outside(Ev, Window, Cx);
				}
			}))
			.size_full()
			.bg(p.window_bg)
			.text_color(p.text)
			.when(fw_win::osver::build() < 22000 && !Window.is_maximized(), |D| D.border_t_1().border_color(p.border))
			.on_hover(Cx.listener(|This, Over: &bool, _, _| {
				if *Over && This.glass_hwnd != 0 {
					fw_win::glass::pointer_over(This.glass_hwnd);
				}
			}))
			.on_action(Cx.listener(|This, _: &GoBack, Window, Cx| This.nav_history(Window, Cx, |v, Cx| v.back(Cx))))
			.on_action(Cx.listener(|_, _: &RestartApp, _, Cx| crate::restart(Cx)))
			.on_action(Cx.listener(|This, _: &SaveSession, Window, Cx| This.save_named_session(Window, Cx)))
			.on_action(Cx.listener(|_, _: &MapNetworkDrive, Window, _| {
				let Owner = Self::hwnd(Window).unwrap_or(0);
				std::thread::spawn(move || fw_win::network::map_drive_dialog(Owner));
			}))
			.on_action(Cx.listener(|_, _: &DisconnectNetworkDrive, Window, _| {
				let Owner = Self::hwnd(Window).unwrap_or(0);
				std::thread::spawn(move || fw_win::network::disconnect_drive_dialog(Owner));
			}))
			.on_action(Cx.listener(|This, _: &GoForward, Window, Cx| This.nav_history(Window, Cx, |v, Cx| v.forward(Cx))))
			.on_action(Cx.listener(|This, _: &GoUp, Window, Cx| This.nav_history(Window, Cx, |v, Cx| v.up(Cx))))
			.on_action(Cx.listener(|This, _: &GoHome, Window, Cx| This.navigate(Location::Home, Window, Cx)))
			.on_action(Cx.listener(|This, _: &Refresh, _, Cx| This.with_tab(Cx, |v, Cx| v.refresh(Cx))))
			.on_action(Cx.listener(|This, _: &ToggleHidden, _, Cx| This.with_tab(Cx, |v, Cx| v.toggle_hidden(Cx))))
			.on_action(Cx.listener(|This, _: &NewTab, Window, Cx| This.open_new_tab(Window, Cx)))
			.on_action(Cx.listener(|This, _: &NewWindow, Window, Cx| {
				let Loc = This.active_tab().read(Cx).location().clone();
				let mut B = Window.bounds();
				B.origin.x += px(36.);
				B.origin.y += px(36.);
				Cx.defer(move |Cx| {
					crate::open_main_window_in_front_at(Some(Loc), Some(WindowBounds::Windowed(B)), Cx);
				});
			}))
			.on_action(Cx.listener(|This, _: &CloseTab, Window, Cx| {
				if crate::folder_view::QUICK_LOOK_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
					crate::look::ipc::send(crate::look::ipc::Msg::Close, false);
					crate::folder_view::QUICK_LOOK_OPEN.store(false, std::sync::atomic::Ordering::Relaxed);
					*LOOK_FOLLOWED.lock().unwrap() = None;
					Cx.notify();
					return;
				}
				let I = This.active;
				This.close_tab(I, Window, Cx)
			}))
			.on_action(Cx.listener(|This, _: &NextTab, Window, Cx| {
				let n = This.tabs.len();
				This.activate((This.active + 1) % n, Window, Cx)
			}))
			.on_action(Cx.listener(|This, _: &PrevTab, Window, Cx| {
				let n = This.tabs.len();
				This.activate((This.active + n - 1) % n, Window, Cx)
			}))
			.on_action(Cx.listener(|This, _: &NextRecentTab, Window, Cx| This.step_recent_tab(true, Window, Cx)))
			.on_action(Cx.listener(|This, _: &PrevRecentTab, Window, Cx| This.step_recent_tab(false, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectTab1, Window, Cx| This.select_tab_number(1, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectTab2, Window, Cx| This.select_tab_number(2, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectTab3, Window, Cx| This.select_tab_number(3, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectTab4, Window, Cx| This.select_tab_number(4, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectTab5, Window, Cx| This.select_tab_number(5, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectTab6, Window, Cx| This.select_tab_number(6, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectTab7, Window, Cx| This.select_tab_number(7, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectTab8, Window, Cx| This.select_tab_number(8, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectTab9, Window, Cx| This.select_tab_number(9, Window, Cx)))
			.on_action(Cx.listener(|This, _: &ReopenClosedTab, Window, Cx| {
				if let Some(Loc) = This.closed.pop() {
					This.open_tab(Loc, Window, Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &FocusAddress, Window, Cx| This.begin_address_edit(Window, Cx)))
			.on_action(Cx.listener(|This, _: &FocusNextPane, Window, Cx| This.cycle_focus(true, Window, Cx)))
			.on_action(Cx.listener(|This, _: &FocusPrevPane, Window, Cx| This.cycle_focus(false, Window, Cx)))
			.on_action(Cx.listener(|This, _: &TogglePreview, _, Cx| {
				This.toggle_preview(Cx);
			}))
			.on_action(Cx.listener(|This, _: &DuplicateTab, Window, Cx| This.duplicate_tab(This.active, Window, Cx)))
			.on_action(Cx.listener(|This, _: &CloseOtherTabs, Window, Cx| This.close_other_tabs(Window, Cx)))
			.on_action(Cx.listener(|This, _: &CloseAllTabs, Window, Cx| This.close_all_tabs(Window, Cx)))
			.on_action(Cx.listener(|This, _: &CloseTabsToRight, Window, Cx| This.close_tabs_to_side(This.active, true, Window, Cx)))
			.on_action(Cx.listener(|This, _: &CloseTabsToLeft, Window, Cx| This.close_tabs_to_side(This.active, false, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SplitPaneSideBySide, Window, Cx| This.split_pane(true, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SplitPaneStacked, Window, Cx| This.split_pane(false, Window, Cx)))
			.on_action(Cx.listener(|This, _: &CloseActivePane, Window, Cx| This.close_active_pane(Window, Cx)))
			.on_action(Cx.listener(|This, _: &ShowInOtherPane, Window, Cx| This.show_in_other_pane(Window, Cx)))
			.on_action(Cx.listener(|This, _: &OpenTerminalAdmin, _, Cx| {
				if let Some(Dir) = This.active_tab().read(Cx).location().path().map(Path::to_path_buf) {
					crate::ctx_menu::open_terminal_admin(Dir);
				}
			}))
			.on_action(Cx.listener(|_, _: &ToggleTheme, Window, Cx| {
				use crate::settings::ThemePref;
				let Dark = crate::theme::Palette::for_window(Window).dark;
				crate::settings::update(Cx, |s| s.theme = if Dark { ThemePref::Light } else { ThemePref::Dark });
			}))
			.on_action(Cx.listener(|This, _: &OrganizeFolder, Window, Cx| {
				match This.active_tab().read(Cx).location().path().map(Path::to_path_buf) {
					Some(Dir) => crate::organizer::organize_folder(Dir, Window, Cx),
					None => crate::organizer::not_a_folder(Window, Cx),
				}
			}))
			.on_action(Cx.listener(|This, _: &OpenIconThemesFolder, Window, Cx| {
				if let Some(D) = crate::settings::app_dir() {
					let D = D.join("icon-themes");
					let _ = std::fs::create_dir_all(&D);
					This.open_tab(Location::Path(D), Window, Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &EditFiles, _, Cx| {
				let Paths = This.active_tab().read(Cx).selection_paths();
				if !Paths.is_empty() {
					edit_in_text_editor(Paths, Cx.global::<crate::settings::Settings>().text_editor_path.clone());
				}
			}))
			.on_action(Cx.listener(|This, _: &OpenInIde, _, Cx| {
				if let Some(Dir) = This.active_tab().read(Cx).location().path().map(Path::to_path_buf) {
					let Ide = Cx.global::<crate::settings::Settings>().ide_path.clone();
					open_in_ide(Dir, Ide);
				}
			}))
			.on_action(Cx.listener(|_, _: &ToggleToolbar, _, Cx| {
				let v = !Cx.global::<crate::settings::Settings>().show_toolbar;
				crate::settings::update(Cx, |s| s.show_toolbar = v);
			}))
			.on_action(Cx.listener(|This, _: &ToggleSidebar, _, Cx| {
				let v = !This.sidebar_open;
				crate::settings::update(Cx, |s| s.sidebar_open = v);
			}))
			.on_action(Cx.listener(|This, _: &ToggleDualPane, Window, Cx| This.toggle_dual_pane(Window, Cx)))
			.on_action(Cx.listener(|This, _: &ComparePanes, Window, Cx| This.toggle_compare(Window, Cx)))
			.on_action(Cx.listener(|This, _: &CompareContents, Window, Cx| This.compare_contents(Window, Cx)))
			.on_action(Cx.listener(|This, _: &CompareSubfolders, Window, Cx| This.compare_subfolders(Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectCompareDifferences, Window, Cx| This.select_compare_differences(Window, Cx)))
			.on_action(Cx.listener(|This, _: &ToggleShelf, _, Cx| This.toggle_shelf(Cx)))
			.on_action(Cx.listener(|_, _: &ToggleBookmarksBar, _, Cx| crate::settings::update(Cx, |s| s.bookmarks_bar = !s.bookmarks_bar)))
			.on_action(Cx.listener(|_, _: &ToggleFullscreen, Window, _| Window.toggle_fullscreen()))
			.on_action(Cx.listener(|This, _: &ToggleAlwaysOnTop, Window, _| This.toggle_always_on_top(Window)))
			.on_action(Cx.listener(|This, _: &ToggleCompactOverlay, Window, Cx| This.toggle_compact(Window, Cx)))
			.on_action(Cx.listener(|This, _: &DrivePickerLeft, Window, Cx| This.open_drive_picker(false, Window, Cx)))
			.on_action(Cx.listener(|This, _: &DrivePickerRight, Window, Cx| This.open_drive_picker(true, Window, Cx)))
			.on_action(Cx.listener(|_, _: &ToggleSingleClick, _, Cx| {
				crate::settings::update(Cx, |s| s.single_click = next_click_pref(s.single_click));
			}))
			.on_action(Cx.listener(|This, _: &GoToFolderAlias, Window, Cx| {
				This.begin_address_edit(Window, Cx);
				This.address.update(Cx, |s, Cx| s.set_value("@", Window, Cx));
				This.update_suggestions("@".into(), Cx);
			}))
			.on_action(Cx.listener(|This, _: &ToggleCommandPalette, Window, Cx| This.toggle_command_palette(Window, Cx)))
			.on_action(Cx.listener(|This, _: &SearchFolderHistory, Window, Cx| {
				This.toggle_palette(crate::command_palette::PaletteMode::Folders, Window, Cx)
			}))
			.on_action(Cx.listener(|This, _: &SearchTabs, Window, Cx| This.toggle_palette(crate::command_palette::PaletteMode::Tabs, Window, Cx)))
			.on_action(Cx.listener(|This, _: &QuickJump, Window, Cx| This.toggle_quick_jump(Window, Cx)))
			.on_action(Cx.listener(|This, _: &GoSettings, Window, Cx| This.navigate(Location::Settings, Window, Cx)))
			.on_action(Cx.listener(|This, _: &GoRecycleBin, Window, Cx| This.navigate(Location::RecycleBin, Window, Cx)))
			.on_action(Cx.listener(|This, _: &SwitchPane, Window, Cx| {
				let r = !This.tabs[This.active].right_active;
				This.set_active_pane(r, Cx);
				This.focus_active(Window, Cx);
			}))
			.on_action(Cx.listener(|This, _: &ViewDetails, _, Cx| This.with_tab(Cx, |v, Cx| v.set_view_mode(ViewMode::Details, Cx))))
			.on_action(Cx.listener(|This, _: &ViewGrid, _, Cx| This.with_tab(Cx, |v, Cx| v.set_view_mode(ViewMode::Grid, Cx))))
			.on_action(Cx.listener(|This, _: &ViewColumns, _, Cx| This.with_tab(Cx, |v, Cx| v.set_view_mode(ViewMode::Columns, Cx))))
			.on_action(Cx.listener(|This, _: &ViewCards, _, Cx| {
				This.with_tab(Cx, |v, Cx| v.set_layout(ViewMode::Grid, crate::folder_view::GridStyle::Cards, Cx))
			}))
			.on_action(Cx.listener(|This, _: &ViewList, _, Cx| {
				This.with_tab(Cx, |v, Cx| v.set_layout(ViewMode::Grid, crate::folder_view::GridStyle::List, Cx))
			}))
			.on_action(Cx.listener(|This, _: &ViewPhotos, _, Cx| {
				This.with_tab(Cx, |v, Cx| v.set_layout(ViewMode::Grid, crate::folder_view::GridStyle::Photos, Cx))
			}))
			.on_action(Cx.listener(|This, _: &SortNameAToZ, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Name, fw_core::SortDir::Asc, Cx))))
			.on_action(Cx.listener(|This, _: &SortNameZToA, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Name, fw_core::SortDir::Desc, Cx))))
			.on_action(Cx.listener(|This, _: &SortModifiedNewestFirst, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Modified, fw_core::SortDir::Desc, Cx))))
			.on_action(Cx.listener(|This, _: &SortModifiedOldestFirst, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Modified, fw_core::SortDir::Asc, Cx))))
			.on_action(Cx.listener(|This, _: &SortCreatedNewestFirst, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Created, fw_core::SortDir::Desc, Cx))))
			.on_action(Cx.listener(|This, _: &SortCreatedOldestFirst, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Created, fw_core::SortDir::Asc, Cx))))
			.on_action(Cx.listener(|This, _: &SortTypeAToZ, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Type, fw_core::SortDir::Asc, Cx))))
			.on_action(Cx.listener(|This, _: &SortTypeZToA, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Type, fw_core::SortDir::Desc, Cx))))
			.on_action(Cx.listener(|This, _: &SortSizeLargestFirst, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Size, fw_core::SortDir::Desc, Cx))))
			.on_action(Cx.listener(|This, _: &SortSizeSmallestFirst, _, Cx| This.with_tab(Cx, |v, Cx| v.sort_fixed(fw_core::SortKey::Size, fw_core::SortDir::Asc, Cx))))
			.on_action(Cx.listener(|This, _: &ToggleFilter, Window, Cx| {
				if filter_button_enabled(This.filter_bar, This.active_tab().read(Cx).location()) {
					This.toggle_filter_bar(Window, Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &FocusSearch, Window, Cx| {
				This.enter_search(Window, Cx);
			}))
			.on_action(Cx.listener(|This, _: &OpenTerminal, _, Cx| {
				if let Some(Dir) = This.active_tab().read(Cx).location().path().map(Path::to_path_buf) {
					crate::ctx_menu::open_terminal(Dir);
				}
			}))
			.relative()
			.children(BackdropLayers)
			.child({
				let ContentArea = h_flex()
					.relative()
					.flex_1()
					.min_h_0()
					.on_drag_move(Cx.listener(|This, E: &DragMoveEvent<ResizePreview>, _, Cx| {
						let s = Cx.global::<crate::settings::Settings>();
						let Margin = if s.windows_file_explorer_theme || s.compact_window { 0. } else { 9. };
						let (Rtl, Floating) = (gpui::layout_rtl(), This.floating_preview_row.is_some());
						let Margin = if Rtl && Floating { if !This.sidebar_open { 0. } else if This.sidebar_rail { RAIL_W } else { This.sidebar_w } } else { Margin };
						let w = pane_drag_width(f32::from(E.event.position.x), f32::from(E.bounds.left()), f32::from(E.bounds.right()), !Rtl || Floating) - Margin;
						This.set_pane_width(false, w, Cx);
					}))
					.on_drag_move(Cx.listener(|This, E: &DragMoveEvent<ResizeSidebar>, _, Cx| {
						let w = pane_drag_width(f32::from(E.event.position.x), f32::from(E.bounds.left()), f32::from(E.bounds.right()), gpui::layout_rtl());
						This.set_pane_width(true, w, Cx);
					}))
					.children(Sidebar.map(|s| {
						div()
							.id("sidebar-slot")
							.h_full()
							.relative()
							.flex_shrink_0()
							.when(WindowsTheme && !GlassPeek, |D| D.border_r_1().border_color(p.divider))
							.child(div().h_full().when(GlassPeek, |D| D.opacity(0.)).child(s))
							.child(resize_handle("sidebar-resize", ResizeSidebar, false, gpui::layout_rtl()))
							.on_hover(Cx.listener(|This, h: &bool, Window, Cx| {
								if !This.sidebar_rail {
									return;
								}
								This.rail_hovering = *h;
								This.rail_intent.outside();
								if !*h {
									if This.rail_peek[0] {
										This.rail_peek[0] = false;
										Cx.notify();
									}
									return;
								}
								if This.rail_peek[0] {
									return;
								}
								This.rail_intent_look(Window.mouse_position(), Window, Cx);
								Cx.spawn_in(Window, async move |This, Cx| {
									loop {
										Cx.background_executor().timer(std::time::Duration::from_millis(25)).await;
										let GoOn = This
											.update_in(Cx, |This, Window, Cx| {
												if !This.sidebar_rail || !This.rail_hovering || This.rail_peek[0] {
													return false;
												}
												This.rail_intent_look(Window.mouse_position(), Window, Cx);
												!This.rail_peek[0]
											})
											.unwrap_or(false);
										if !GoOn {
											break;
										}
									}
								})
								.detach();
							}))
							.on_mouse_move(Cx.listener(|This, Ev: &MouseMoveEvent, Window, Cx| {
								if This.sidebar_rail && This.rail_hovering && !This.rail_peek[0] {
									This.rail_intent_look(Ev.position, Window, Cx);
								}
							}))
							.children(Peek.map(|D| deferred(D).with_priority(1)))
					}))
					.child({
						let ContentCard = div()
							.flex_1()
							.min_w_0()
							.h_full()
							.bg(p.content_bg)
							.overflow_hidden()
							.flex()
							.flex_col()
							.when(!WindowsTheme && !Compact, |D| D.mr_2().rounded(theme::RADIUS).border_1().border_color(p.border))
							.when(LeftInset > 0., |D| D.ml_2())
							.when(!WindowsTheme && Compact, |D| D.rounded_tl(theme::RADIUS).border_l_1().border_t_1().border_color(p.border))
							.children(ContentCommandbar)
							.children(FilterStrip)
							.child(div().flex_1().min_h_0().flex().flex_col().when(self.picker.is_some(), |D| {
								D.capture_any_mouse_down(Cx.listener(|This, _: &MouseDownEvent, _, _| {
									if let Some(s) = This.picker() {
										s.touched.set(true);
									}
								}))
							}).child(MainRow))
							.children(Cards)
							.children(TipStrip)
							.children(StarStrip)
							.when(ShowStatusbar, |D| D.child(Status))
							.children(PickerFooter)
							.when(self.picker.is_some(), |D| {
								D.capture_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
									let Some(s) = This.picker() else { return };
									let K = &Ev.keystroke;
									let Nav = matches!(K.key.as_str(), "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown");
									if Nav && !s.name.read(Cx).focus_handle(Cx).is_focused(Window) {
										s.touched.set(true);
									}
									if s.name.read(Cx).focus_handle(Cx).is_focused(Window) && crate::picker::suggest_key(&s, Ev, Window, Cx) {
										Cx.stop_propagation();
										return;
									}
									if K.key == "escape" && !K.modifiers.modified() && s.name.read(Cx).focus_handle(Cx).is_focused(Window) {
										Cx.stop_propagation();
										crate::picker::cancel(This, Window);
									}
								}))
								.capture_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
									let K = &Ev.keystroke;
									if !K.modifiers.alt || K.modifiers.control || K.modifiers.shift {
										return;
									}
									let Some(s) = This.picker() else { return };
									use foldwick_dialog::proto::Mode;
									match (K.key.as_str(), s.req.mode) {
										("s", Mode::Save | Mode::Folder) | ("o", Mode::Open | Mode::Folder) => {
											Cx.stop_propagation();
											crate::picker::accept(This, Window, Cx);
										}
										("n", _) => {
											Cx.stop_propagation();
											s.name.update(Cx, |St, Cx| St.focus(Window, Cx));
										}
										_ => {}
									}
								}))
							});
						if GlassPeek {
							let FullW = self.sidebar_w;
							let opening = PeekWanted;
							let Serial = self.rail_peek_serial;
							let Rtl = gpui::layout_rtl();
							let FarEdge = move |D: Stateful<Div>| if Rtl { D.left_0() } else { D.right_0() };
							let ClipBox = FarEdge(div().id("content-peek-clip").absolute().top_0().bottom_0()).overflow_hidden();
							let InnerBox = FarEdge(h_flex().id("content-peek-inner").absolute().top_0().bottom_0()).child(ContentCard);
							let Clipped = if crate::settings::animations() {
								let (Ms, Bounce) = if opening { (240u64, 0.18f32) } else { (130u64, 0.0) };
								let InnerEl = from_rail_edge(InnerBox, 0., Rtl).with_animation(
									("content-peek-inner", Serial as usize),
									Animation::new(std::time::Duration::from_millis(Ms)).with_easing(move |t| fw_win::dock::spring::curve_with(t, Bounce)),
									move |El, t| {
										let Shown = if opening { t } else { 1.0 - t };
										from_rail_edge(El, -rail_peek_overlap(FullW, Shown), Rtl)
									},
								);
								from_rail_edge(ClipBox, 0., Rtl)
									.child(InnerEl)
									.with_animation(
										("content-peek-clip", Serial as usize),
										Animation::new(std::time::Duration::from_millis(Ms)).with_easing(move |t| fw_win::dock::spring::curve_with(t, Bounce)),
										move |El, t| {
											let Shown = if opening { t } else { 1.0 - t };
											from_rail_edge(El, rail_peek_overlap(FullW, Shown), Rtl)
										},
									)
									.into_any_element()
							} else {
								let Overlap = rail_peek_overlap(FullW, 1.0);
								from_rail_edge(ClipBox, Overlap, Rtl).child(from_rail_edge(InnerBox, -Overlap, Rtl)).into_any_element()
							};
							div().flex_1().min_w_0().h_full().relative().child(Clipped).into_any_element()
						} else {
							ContentCard.into_any_element()
						}
					})
					.children(NarrowDrawer)
				;
				let Right = v_flex()
					.flex_1()
					.min_w_0()
					.min_h_0()
					.child(Titlebar)
					.child(Toolbar)
					.children(BookmarksBar)
					.children(TopCommandbar)
					.child(ContentArea)
					.when(!WindowsTheme && !Compact, |D| D.child(div().h(px(8.))));
				match VerticalRail {
					Some(Rail) => h_flex()
						.flex_1()
						.min_h_0()
						.min_w_0()
						.items_stretch()
						.on_drag_move(Cx.listener(|This, E: &DragMoveEvent<ResizeVtabs>, _, Cx| {
							let w = pane_drag_width(f32::from(E.event.position.x), f32::from(E.bounds.left()), f32::from(E.bounds.right()), gpui::layout_rtl());
							This.set_vertical_tabs_width(w, Cx);
						}))
						.child(Rail)
						.child(Right)
						.into_any_element(),
					None => Right.into_any_element(),
				}
			})
			.children(crate::status_center::render_flyout(
				&self.ops,
				&p,
				theme::titlebar_h() + px(if WindowsTheme { 60. } else { theme::address_row_h(false) - 4. }),
				Cx,
			))
			.children(crate::status_center::update_toast(&p, self.picker.is_some(), Cx.global::<crate::settings::Settings>().dismissed_update.as_deref()))
			.children(QuickLookLayer)
			.children(RecentList)
			.children(self.render_tab_dropdown(&p, Cx))
			.children(self.palette.clone())
			.children(self.quick_jump.clone())
			.children(if self.dialog.is_none() { menu.take() } else { None })
			.children(crate::select_box::overlay(Window, Cx))
			.children(crate::prompt::current(Window, Cx))
			.children(crate::prop_chooser::overlay(Window, Cx))
			.children(crate::torrent_choice::overlay(Window, Cx))
			.children(crate::conflict_dialog::current(Window, Cx))
			.children(crate::organizer::overlay(Window, Cx))
			.children(self.bulk.clone().map(|Br| {
				div()
					.absolute()
					.top_0()
					.left_0()
					.size_full()
					.flex()
					.items_center()
					.justify_center()
					.bg(hsla(0., 0., 0., 0.3))
					.occlude()
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.child(Br)
			}));
		if let Some(Dialog) = &self.dialog {
			let Layer = div().absolute().inset_0().child(Dialog.clone()).children(menu);
			div().relative().size_full().child(Workspace).child(deferred(Layer).with_priority(3)).into_any_element()
		} else {
			Workspace.into_any_element()
		}

	}
}

fn sidebar_lists_devices(Hidden: &[String]) -> bool {
	!Hidden.iter().any(|h| h == "devices")
}

#[cfg(test)]
mod tests {
	use super::{breadcrumbs, format_selection_status, look_pair, parse_location, picture_opens_in_look, tab_hints, tab_path_shown, vertical_tabs_width, VTAB_COLLAPSED_W, VTAB_MAX_W, VTAB_MIN_W};
	use crate::folder_view::SelectionDuration;
	use crate::t;
	use crate::workspace::tab_terminal_dir;
	use fw_core::Location;
	use std::path::{Path, PathBuf};

	#[test]
	fn the_sidebars_devices_have_their_own_switch() {

		let hide = |Keys: &[&str]| Keys.iter().map(|K| K.to_string()).collect::<Vec<_>>();
		assert!(super::sidebar_lists_devices(&hide(&[])));
		assert!(super::sidebar_lists_devices(&hide(&["drives"])));
		assert!(!super::sidebar_lists_devices(&hide(&["devices"])));
		assert!(!super::sidebar_lists_devices(&hide(&["network", "devices"])));

	}

	#[test]
	fn the_sidebar_may_be_dragged_wider_than_420_px_while_the_list_keeps_its_room() {

		assert_eq!(super::sidebar_drag_max(1600.), 1600. - fw_core::previewpane::LIST_MIN_W);
		assert!(super::sidebar_drag_max(1600.) > 420.);
		assert_eq!(super::sidebar_drag_max(300.), super::SIDEBAR_MIN);
		assert_eq!(super::sidebar_drag_max(9000.), super::SIDEBAR_MAX);

	}

	#[test]
	fn space_compares_two_selected_files_only() {

		let (A, B, c) = (PathBuf::from(r"C:\x\a.txt"), PathBuf::from(r"C:\x\b.txt"), PathBuf::from(r"C:\x\c"));
		let none = |_: &Path| false;
		assert_eq!(look_pair(&[(A.clone(), false), (B.clone(), false)], none), Some((A.clone(), B.clone())));
		assert_eq!(look_pair(&[(A.clone(), false)], none), None);
		assert_eq!(look_pair(&[(A.clone(), false), (B.clone(), false), (c.clone(), false)], none), None);
		assert_eq!(look_pair(&[(A.clone(), false), (c.clone(), true)], none), None);
		assert_eq!(look_pair(&[(A.clone(), false), (B.clone(), false)], |p: &Path| p == B.as_path()), None);

	}

	#[test]
	fn a_picture_the_preview_filter_leaves_out_opens_in_its_own_app() {

		let Psd = Path::new(r"C:\x\a.psd");
		assert!(picture_opens_in_look(Psd, true, true, true));
		assert!(!picture_opens_in_look(Psd, true, true, false));
		assert!(!picture_opens_in_look(Psd, false, true, true));
		assert!(!picture_opens_in_look(Path::new(r"C:\x\a.txt"), true, true, true));

	}

	#[test]
	fn the_picture_steps_the_list_that_shows_it_not_the_newest_one() {

		let (A, B) = (PathBuf::from(r"C:\x\a.png"), PathBuf::from(r"C:\x\b.png"));
		let Targets = vec![Some(B.clone()), None, Some(A.clone())];
		assert_eq!(super::look_owner_index(Some(A.as_path()), &Targets), Some(2));
		assert_eq!(super::look_owner_index(Some(B.as_path()), &Targets), Some(0));
		assert_eq!(super::look_owner_index(Some(Path::new(r"C:\x\gone.png")), &Targets), None);
		assert_eq!(super::look_owner_index(None, &Targets), None);
		assert_eq!(super::look_owner_index(Some(A.as_path()), &[]), None);

	}

	#[test]
	fn the_tabs_column_keeps_the_width_it_was_dragged_to_within_its_limits() {

		assert_eq!(vertical_tabs_width(200.0, false), 200.0);
		assert_eq!(vertical_tabs_width(20.0, false), VTAB_MIN_W);
		assert_eq!(vertical_tabs_width(9999.0, false), VTAB_MAX_W);
		assert_eq!(vertical_tabs_width(200.0, true), VTAB_COLLAPSED_W);

	}

	#[test]
	fn a_tab_s_icon_and_name_stand_in_its_middle_where_there_is_room() {

		use super::tab_center_pad;
		assert_eq!(tab_center_pad(180., 12., 60., 12.), 47.);
		assert_eq!(tab_center_pad(180., 12., 60., 34.), 47.);
		assert_eq!(tab_center_pad(180., 12., 122., 34.), 10.);
		assert_eq!(tab_center_pad(180., 12., 134., 34.), 0.);
		assert_eq!(tab_center_pad(72., 12., 400., 34.), 0.);

	}

	#[test]
	fn tab_hints_keep_the_whole_path_and_name_a_pinned_tab() {

		let Shown = "Home".into();
		let path = Some(Path::new(r"C:\work\files"));
		let Tip = |Dir, pinned, Name| super::tab_tip(Dir, pinned, Name, &Shown);
		assert_eq!(Tip(path, false, Some("Docs")), r"C:\work\files");
		assert_eq!(Tip(path, true, None), r"C:\work\files");
		assert_eq!(Tip(path, true, Some("Docs")), r"Docs - C:\work\files");
		assert_eq!(Tip(None, true, None), "Home");

	}

	#[test]
	fn a_path_on_a_tab_keeps_its_end() {

		let Measure = |s: &str| s.chars().count() as f32 * 10.;
		let path = r"C:\Program Files\Caesium Image Compressor\networkinformation";
		assert_eq!(tab_path_shown(path, 10_000., &Measure), path);
		assert_eq!(tab_path_shown(path, 300., &Measure), r"C:\…\networkinformation");
		assert_eq!(tab_path_shown(r"C:\Program Files\Caesium Image Compressor", 300., &Measure), r"C:\…\Caesium Image Compressor");
		assert_eq!(tab_path_shown(path, 500., &Measure), r"C:\…\Caesium Image Compressor\networkinformation");
		assert_eq!(tab_path_shown(r"C:\a\abcdefghijklmnopqrstuvwxyz", 150., &Measure), r"C:\…pqrstuvwxyz");
		assert_eq!(tab_path_shown(r"\\synology\series\a very long folder name\episode", 300., &Measure), r"\\synology\series\…\episode");

	}

	#[cfg(windows)]
	#[test]
	fn cloud_crumbs_and_restored_tabs_keep_the_account() {

		let Loc = parse_location(r"RCLONE:Work@home:\Photos\İzmir").unwrap();
		assert_eq!(super::session_place(&super::session_text(&Loc)), Loc);
		assert!(super::tab_terminal_dir(&Loc).is_none());
		assert!(parse_location("rclone:C:Windows").is_none());
		assert!(parse_location("rclone:work:../other").is_none());
		let Crumbs = breadcrumbs(Loc.cloud_address().unwrap(), false);
		assert_eq!(Crumbs, vec![
			("Work@home".into(), Location::Path("rclone:Work@home:".into())),
			("Photos".into(), Location::Path("rclone:Work@home:Photos".into())),
			("İzmir".into(), Loc),
		]);

	}

	#[test]
	fn crumbs() {

		fw_win::localized::warm(crate::nav_touch::label_paths(Path::new(r"C:\Users\demo")));
		let c = breadcrumbs(Path::new(r"C:\Users\demo"), false);
		let Labels: Vec<_> = c.iter().map(|(L, _)| L.as_str()).collect();
		let Users = fw_win::localized::label_if_known(Path::new(r"C:\Users")).map_or("Users".to_string(), |L| L.to_string());
		assert_eq!(Labels, vec!["C:", Users.as_str(), "demo"]);
		let Real: Vec<String> = breadcrumbs(Path::new(r"C:\Users\demo"), true).into_iter().map(|(L, _)| L).collect();
		assert_eq!(Real, vec!["C:", "Users", "demo"]);
		assert_ne!(Users, "");
		assert_eq!(c[0].1, Location::Path(PathBuf::from(r"C:\")));
		assert_eq!(parse_location("d:"), Some(Location::Path(PathBuf::from(r"d:\"))));
		let s = breadcrumbs(Path::new(r"\\synology"), false);
		assert_eq!(s, vec![("synology".to_string(), Location::Path(PathBuf::from(r"\\synology")))]);
		let Share = breadcrumbs(Path::new(r"\\synology\series\a"), false);
		assert_eq!(Share.last().map(|c| &c.1), Some(&Location::Path(PathBuf::from(r"\\synology\series\a"))));

	}

	#[test]
	fn an_ftp_folders_crumbs_keep_its_address() {

		let c = breadcrumbs(Path::new("ftp://u:pw@host:2121/enpub/sub"), false);
		let Locs: Vec<_> = c.iter().map(|(_, L)| L.clone()).collect();
		assert_eq!(
			Locs,
			vec![
				Location::Path(PathBuf::from("ftp://u:pw@host:2121")),
				Location::Path(PathBuf::from("ftp://u:pw@host:2121/enpub")),
				Location::Path(PathBuf::from("ftp://u:pw@host:2121/enpub/sub")),
			]
		);
		let Labels: Vec<_> = c.iter().map(|(L, _)| L.as_str()).collect();
		assert_eq!(Labels, vec!["u@host:2121", "enpub", "sub"]);
		assert_eq!(breadcrumbs(Path::new("ftp://host"), false), vec![("host".to_string(), Location::Path(PathBuf::from("ftp://host")))]);
		assert_eq!(breadcrumbs(Path::new(r"ftp://host\a"), false).last().map(|c| &c.1), Some(&Location::Path(PathBuf::from("ftp://host/a"))));
		let s = breadcrumbs(Path::new("sftp://u@host:2222/home/sub"), false);
		let Slocs: Vec<_> = s.iter().map(|(_, L)| L.clone()).collect();
		assert_eq!(
			Slocs,
			vec![
				Location::Path(PathBuf::from("sftp://u@host:2222")),
				Location::Path(PathBuf::from("sftp://u@host:2222/home")),
				Location::Path(PathBuf::from("sftp://u@host:2222/home/sub")),
			]
		);
		assert_eq!(breadcrumbs(Path::new(r"sftp://host\a"), false).last().map(|c| &c.1), Some(&Location::Path(PathBuf::from("sftp://host/a"))));

	}

	#[test]
	fn the_terminal_button_is_only_for_real_folders() {

		assert!(tab_terminal_dir(&Location::Home).is_none());
		assert!(tab_terminal_dir(&Location::Settings).is_none());
		let p = |s: &str| Some(PathBuf::from(s));
		let Hints = tab_hints(&[
			p(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs"),
			p(r"C:\Users\u\AppData\Roaming\Microsoft\Windows\Start Menu\Programs"),
			p(r"C:\Users\u\Music"),
			None,
			p(r"D:\a\x\Data"),
			p(r"E:\b\x\Data"),
		]);
		assert_eq!(Hints[0].as_deref(), Some("ProgramData"));
		assert_eq!(Hints[1].as_deref(), Some("Roaming"));
		assert_eq!(Hints[2], None, "a name no other tab has");
		assert_eq!(Hints[3], None);
		assert_eq!((Hints[4].as_deref(), Hints[5].as_deref()), (Some("a"), Some("b")));
		let Dir = std::env::temp_dir();
		assert_eq!(tab_terminal_dir(&Location::Path(Dir.clone())), Some(Dir));
		assert!(tab_terminal_dir(&Location::Path(PathBuf::from(r"C:\Downloads\photos.zip\2024"))).is_none());
		assert!(tab_terminal_dir(&Location::Path(PathBuf::from("ftp://example.com/pub"))).is_none());

	}

	#[test]
	fn selection_status_formats_size_and_media_duration() {

		let Single3m25s = (3 * 60 + 25) * 10_000_000u64;
		let (Single, SingleDur) = format_selection_status(
			1,
			44_354_764,
			false,
			Some(SelectionDuration { total_100ns: Single3m25s, counted: 1, total_media: 1, loading: false }),
		);
		assert!(SingleDur);
		let SingleParts: Vec<&str> = Single.split(" · ").collect();
		assert_eq!(SingleParts.len(), 3, "expected count, size, and single duration: {Single}");
		assert!(SingleParts[0].contains('1'), "expected item count in {Single}");
		assert!(!SingleParts[1].is_empty(), "expected non-empty size in {Single}");
		assert_eq!(SingleParts[2], format!("{} 3:25", t!("Süre")));

		let Total1h24m15s = (3600 + 24 * 60 + 15) * 10_000_000u64;
		let (Text, HasDur) = format_selection_status(
			50,
			4_509_715_660,
			false,
			Some(SelectionDuration { total_100ns: Total1h24m15s, counted: 50, total_media: 50, loading: false }),
		);
		assert!(HasDur);
		let Parts: Vec<&str> = Text.split(" · ").collect();
		assert_eq!(Parts.len(), 3, "expected count, size, and duration: {Text}");
		assert!(Parts[0].contains("50"), "expected item count in {Text}");
		assert!(!Parts[1].is_empty(), "expected non-empty size in {Text}");
		assert_eq!(Parts[2], format!("{} 1:24:15", t!("Toplam süre")));

		let (Partial, PartialDur) = format_selection_status(
			50,
			4_509_715_660,
			false,
			Some(SelectionDuration { total_100ns: Total1h24m15s, counted: 48, total_media: 50, loading: false }),
		);
		assert!(PartialDur);
		let PartialParts: Vec<&str> = Partial.split(" · ").collect();
		assert_eq!(PartialParts.len(), 3, "expected count, size, and partial duration: {Partial}");
		assert_eq!(PartialParts[2], format!("{} 1:24:15 (48/50)", t!("Toplam süre")));

		let (Mixed, MixedDur) = format_selection_status(
			50,
			4_509_715_660,
			true,
			Some(SelectionDuration { total_100ns: Total1h24m15s, counted: 49, total_media: 49, loading: false }),
		);
		assert!(MixedDur);
		let MixedParts: Vec<&str> = Mixed.split(" · ").collect();
		assert_eq!(MixedParts.len(), 2, "expected size omitted when has_dir is true: {Mixed}");
		assert!(MixedParts[0].contains("50"), "expected item count in {Mixed}");
		assert_eq!(MixedParts[1], format!("{} 1:24:15", t!("Toplam süre")));

		let (LoadingText, LoadingDur) = format_selection_status(
			3,
			10 * 1024 * 1024,
			false,
			Some(SelectionDuration { total_100ns: 45 * 10_000_000, counted: 1, total_media: 3, loading: true }),
		);
		assert!(LoadingDur);
		let LoadingParts: Vec<&str> = LoadingText.split(" · ").collect();
		assert_eq!(LoadingParts.len(), 3, "expected count, size, and loading duration: {LoadingText}");
		assert_eq!(LoadingParts[2], format!("{} 0:45… (1/3)", t!("Toplam süre")));

		let (SingleLoading, SingleLoadingDur) = format_selection_status(
			1,
			10 * 1024 * 1024,
			false,
			Some(SelectionDuration { total_100ns: 45 * 10_000_000, counted: 1, total_media: 1, loading: true }),
		);
		assert!(SingleLoadingDur);
		let SingleLoadingParts: Vec<&str> = SingleLoading.split(" · ").collect();
		assert_eq!(SingleLoadingParts[2], format!("{} 0:45…", t!("Süre")));

		let (Plain, PlainDur) = format_selection_status(4, 2048, false, None);
		assert!(!PlainDur);
		let PlainParts: Vec<&str> = Plain.split(" · ").collect();
		assert_eq!(PlainParts.len(), 2, "expected count and size only: {Plain}");
		assert!(PlainParts[0].contains('4'), "expected item count in {Plain}");

		let (Zero, ZeroDur) = format_selection_status(
			2,
			0,
			true,
			Some(SelectionDuration { total_100ns: 0, counted: 0, total_media: 1, loading: true }),
		);
		assert!(!ZeroDur);
		assert!(!Zero.contains(" · "), "expected count only when no size and zero duration: {Zero}");

	}
}

#[cfg(test)]
mod launch_tests {
	use super::{SELECT_PREFIX, parse_launch};

	#[test]
	fn configured_this_pc_is_a_shell_folder_for_a_new_or_background_window() {

		let settings = crate::settings::Settings {
			startup: crate::settings::StartupPref::Pages,
			startup_pages: vec!["shell:MyComputerFolder".into()],
			..Default::default()
		};
		let Expected = fw_core::Location::this_pc();
		assert_eq!(super::parse_location(&settings.startup_pages[0]), Some(Expected.clone()));
		assert_eq!(super::untargeted_launch_tab(&settings), Expected);
		assert_eq!(parse_launch("shell:MyComputerFolder").0, Expected);

	}

	use fw_core::Location;
	use std::path::PathBuf;

	#[test]
	#[cfg(windows)]
	fn selecting_a_drive_names_its_row_even_when_this_pc_opens_home() {

		let Msg = format!(r"{SELECT_PREFIX}D:\");
		assert_eq!(parse_launch(&Msg), (Location::this_pc(), Some(r"D:\".into())));
		assert!(!super::names_no_folder_for(&Msg, true));
		assert_eq!(super::selection_for(std::path::Path::new(r"\\server\share")), None);
		assert_eq!(parse_launch(&format!(r"{SELECT_PREFIX}D:\snips\")), (Location::Path(r"D:\".into()), Some("snips".into())));

	}

	#[test]
	fn select_messages() {

		let (Loc, Sel) = parse_launch(&format!(r"{SELECT_PREFIX}C:\Klasör\rapor ü.txt"));
		assert_eq!(Loc, Location::Path(PathBuf::from(r"C:\Klasör")));
		assert_eq!(Sel.as_deref(), Some("rapor ü.txt"));
		assert_eq!(parse_launch(r"C:\Windows"), (Location::Path(PathBuf::from(r"C:\Windows")), None));
		assert_eq!(parse_launch("  "), (Location::Home, None));
		let Phone = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\?\usb#vid_04e8\SID-{10001,,242114080768}";
		assert_eq!(parse_launch(Phone).0, Location::Shell { parsing: Phone.into(), name: String::new() });
		#[cfg(windows)]
		{
			assert_eq!(super::parse_location(Phone), Some(Location::Shell { parsing: Phone.into(), name: String::new() }));
			let Panel = "::{26EE0668-A00A-44D7-9371-BEB064C98683}";
			assert_eq!(super::parse_location(Panel), Some(Location::Path(PathBuf::from(Panel))));
		}
		assert_eq!(parse_launch(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}").0, Location::this_pc());

	}

	#[test]
	fn empty_launch_restores_session_only_when_no_browser_window_is_open() {

		use super::{WindowStart, launch_window_start};
		let Prefs = crate::settings::Settings::default();
		assert_eq!(launch_window_start("", false, Location::Home, &Prefs), WindowStart::Default);
		assert_eq!(launch_window_start("  ", false, Location::Home, &Prefs), WindowStart::Default);
		assert_eq!(launch_window_start("", true, Location::Home, &Prefs), WindowStart::At(Location::Home));

	}

	#[test]
	fn win_e_reopening_from_background_keeps_the_saved_session_and_opens_this_pc() {

		use super::{WIN_E_ARG, WIN_E_PLACE, WindowStart, launch_window_start};
		use crate::settings::{Settings, StartupPref};

		let (_, Select) = parse_launch(WIN_E_ARG);
		assert_eq!(Select, None);
		let Target = Location::from_shell_name(WIN_E_PLACE).unwrap();
		let mut Prefs = Settings::default();
		Prefs.run_in_background = true;
		Prefs.session_tabs.push(r"C:\Saved".into());
		assert_eq!(launch_window_start(WIN_E_ARG, false, Target.clone(), &Prefs), WindowStart::RestoreAndAdd(Target.clone()));
		assert_eq!(launch_window_start(WIN_E_ARG, true, Target.clone(), &Prefs), WindowStart::At(Target.clone()));
		assert_eq!(launch_window_start(WIN_E_PLACE, false, Target.clone(), &Prefs), WindowStart::RestoreAndAdd(Target.clone()));
		let Pipe = format!("{}::{{20d04fe0-3aea-1069-a2d8-08002b30309d}}", super::SHELL_PREFIX);
		assert_eq!(launch_window_start(&Pipe, false, parse_launch(&Pipe).0, &Prefs), WindowStart::RestoreAndAdd(Target.clone()));
		assert_eq!(launch_window_start(WIN_E_PLACE, true, Target.clone(), &Prefs), WindowStart::At(Target.clone()));
		let Docs = Location::Path(PathBuf::from(r"C:\Docs"));
		assert_eq!(launch_window_start(r"C:\Docs", false, Docs.clone(), &Prefs), WindowStart::At(Docs));

		Prefs.startup = StartupPref::Pages;
		assert_eq!(launch_window_start(WIN_E_ARG, false, Target.clone(), &Prefs), WindowStart::At(Target.clone()));
		Prefs.startup = StartupPref::Continue;
		Prefs.run_in_background = false;
		assert_eq!(launch_window_start(WIN_E_ARG, false, Target.clone(), &Prefs), WindowStart::At(Target.clone()));
		Prefs.run_in_background = true;
		Prefs.session_tabs.clear();
		assert_eq!(launch_window_start(WIN_E_ARG, false, Target.clone(), &Prefs), WindowStart::At(Target));

	}

	#[test]
	fn win_e_opens_where_file_explorer_is_set_to_open() {

		use super::{WIN_E_ARG, WIN_E_PLACE, win_e_place, win_e_place_for};

		assert_eq!(Location::from_shell_name(win_e_place_for(Some(2))), Some(Location::Home));
		let ThisPc = Location::from_shell_name(WIN_E_PLACE);
		assert_eq!(Location::from_shell_name(win_e_place_for(Some(1))), ThisPc);
		assert_eq!(Location::from_shell_name(win_e_place_for(None)), ThisPc, "no value: This PC, as before");
		assert_eq!(Location::from_shell_name(win_e_place_for(Some(3))), ThisPc, "Downloads and other values are not followed");
		assert_eq!(Some(parse_launch(WIN_E_ARG).0), Location::from_shell_name(win_e_place()));

	}

	#[test]
	fn the_second_pane_of_a_split_tab_comes_back_at_its_own_folder() {

		use super::{panes_to_restore, session_key, session_record};
		use crate::settings::SessionPane;
		let p = |s: &str| Location::Path(PathBuf::from(s));
		let Tabs = vec![(p(r"C:\Work"), Some((p(r"D:\Backup"), true))), (p(r"C:\Users"), None), (Location::Home, Some((Location::RecycleBin, false)))];
		let (Left, Panes) = session_record(&Tabs);
		assert_eq!(Left, [r"C:\Work", r"C:\Users", ""]);
		assert_eq!(
			Panes,
			[SessionPane { tab: 0, location: r"D:\Backup".into(), active: true }, SessionPane { tab: 2, location: "shell:RecycleBinFolder".into(), active: false }]
		);
		assert_eq!(panes_to_restore(&Panes, 3), [(0, p(r"D:\Backup"), true), (2, Location::RecycleBin, false)]);
		assert_eq!(panes_to_restore(&Panes, 2), [(0, p(r"D:\Backup"), true)]);
		let Twice = [SessionPane { tab: 1, location: r"C:\a".into(), active: false }, SessionPane { tab: 1, location: r"C:\b".into(), active: true }];
		assert_eq!(panes_to_restore(&Twice, 2), [(1, p(r"C:\a"), false)]);
		assert!(panes_to_restore(&[], 4).is_empty(), "a session from before this, or one with no split tab");
		let Moved = session_record(&[(p(r"C:\Work"), Some((p(r"E:\"), true)))]);
		let Focus = session_record(&[(p(r"C:\Work"), Some((p(r"D:\Backup"), false)))]);
		let One = session_record(&[(p(r"C:\Work"), Some((p(r"D:\Backup"), true)))]);
		let Closed = session_record(&[(p(r"C:\Work"), None)]);
		assert_ne!(session_key(&One.0, &One.1, &[]), session_key(&Moved.0, &Moved.1, &[]));
		assert_ne!(session_key(&One.0, &One.1, &[]), session_key(&Closed.0, &Closed.1, &[]));
		assert_eq!(session_key(&One.0, &One.1, &[]), session_key(&Focus.0, &Focus.1, &[]));

	}

	#[test]
	fn session_tabs_come_back_as_they_were() {

		let Phone = Location::Shell {
			parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\?\usb#vid_04e8&pid_6860#r58n#{6ac27878-a6fa-4155-ba85-f98f491d4f33}".into(),
			name: "Galaxy S24".into(),
		};
		for Loc in [Location::Path(PathBuf::from(r"C:\Kullanıcılar\Özer")), Location::RecycleBin, Location::Downloads, Location::Settings, Phone] {
			assert_eq!(parse_launch(&super::session_text(&Loc)).0, Loc);
		}
		assert_eq!(super::session_text(&Location::Tag(3)), "");

	}

	#[test]
	fn a_new_window_at_home_opens_the_folder_chosen_for_new_tabs() {

		use super::{WIN_E_ARG, WIN_E_PLACE, WindowStart, launch_window_start, startup_folder};
		use crate::settings::{NewTabOpens, Settings, StartupPref};

		let Dir = std::env::temp_dir().join(format!("fw-startup-folder-{}", std::process::id()));
		let _ = std::fs::create_dir_all(&Dir);

		let mut Prefs = Settings::default();
		Prefs.startup = StartupPref::NewTab;
		Prefs.new_tab_opens = NewTabOpens::Folder;
		Prefs.new_tab_folder = Dir.to_string_lossy().into_owned();
		assert_eq!(startup_folder(&Prefs), Some(Dir.clone()));
		assert_eq!(super::forwarded_launch(WIN_E_ARG, &Prefs), (Location::Path(Dir.clone()), None));
		assert_eq!(super::win_e_folder(WIN_E_PLACE, &Prefs), None);
		assert_eq!(super::win_e_folder(r"C:\Docs", &Prefs), None);

		let HomeClsid = "shell:::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}";
		assert_eq!(launch_window_start("", false, Location::Home, &Prefs), WindowStart::Default);
		assert_eq!(launch_window_start("", true, Location::Home, &Prefs), WindowStart::Default);
		assert_eq!(launch_window_start(HomeClsid, false, Location::Home, &Prefs), WindowStart::Default);
		assert_eq!(launch_window_start(HomeClsid, true, Location::Home, &Prefs), WindowStart::Default);

		let ThisPc = Location::from_shell_name(WIN_E_PLACE).unwrap();
		assert_eq!(launch_window_start(WIN_E_ARG, false, ThisPc.clone(), &Prefs), WindowStart::At(ThisPc.clone()));
		assert_eq!(launch_window_start(WIN_E_ARG, true, ThisPc.clone(), &Prefs), WindowStart::At(ThisPc.clone()));
		assert_eq!(launch_window_start(WIN_E_PLACE, false, ThisPc.clone(), &Prefs), WindowStart::At(ThisPc.clone()));
		assert_eq!(launch_window_start(WIN_E_PLACE, true, ThisPc.clone(), &Prefs), WindowStart::At(ThisPc));

		let Docs = Location::Path(PathBuf::from(r"C:\Docs"));
		assert_eq!(launch_window_start(r"C:\Docs", false, Docs.clone(), &Prefs), WindowStart::At(Docs.clone()));
		assert_eq!(launch_window_start(r"C:\Docs", true, Docs.clone(), &Prefs), WindowStart::At(Docs));

		Prefs.new_tab_folder = r"\\nonexistent-server\share".into();
		assert_eq!(startup_folder(&Prefs), None);
		assert_eq!(super::win_e_folder(WIN_E_ARG, &Prefs), None);

		Prefs.new_tab_folder = Dir.join("does-not-exist").to_string_lossy().into_owned();
		assert_eq!(startup_folder(&Prefs), None);
		assert_eq!(super::win_e_folder(WIN_E_ARG, &Prefs), None);

		Prefs.new_tab_folder = Dir.to_string_lossy().into_owned();
		Prefs.startup = StartupPref::Continue;
		assert_eq!(startup_folder(&Prefs), None);
		assert_eq!(super::win_e_folder(WIN_E_ARG, &Prefs), None);

		Prefs.startup = StartupPref::Pages;
		Prefs.startup_pages = vec![Dir.to_string_lossy().into_owned()];
		assert_eq!(super::forwarded_launch(WIN_E_ARG, &Prefs), (Location::Path(Dir.clone()), None));
		Prefs.startup_pages.push(std::env::temp_dir().to_string_lossy().into_owned());
		assert_eq!(super::win_e_folder(WIN_E_ARG, &Prefs), None);
		Prefs.startup_pages = vec![r"\\server\share".into()];
		assert_eq!(startup_folder(&Prefs), None);

		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn startup_folder_helpers_reject_unc_and_cache_verified_results() {

		use super::{
			FolderCheckCache, WIN_E_ARG, WIN_E_PLACE, WindowStart, forwarded_launch_with, is_unc_syntax, launch_window_start_with,
			needs_startup_folder_check, startup_folder_candidate,
		};
		use crate::settings::{NewTabOpens, Settings, StartupPref};

		assert!(is_unc_syntax(r"\\server\share"));
		assert!(is_unc_syntax("//server/share"));
		assert!(!is_unc_syntax(r"C:\Users"));

		let mut Prefs = Settings::default();
		Prefs.startup = StartupPref::NewTab;
		Prefs.new_tab_opens = NewTabOpens::Folder;
		Prefs.new_tab_folder = r"\\offline-host\share".into();
		assert_eq!(startup_folder_candidate(&Prefs), None);

		Prefs.new_tab_folder = r"C:\LocalFolder".into();
		assert_eq!(startup_folder_candidate(&Prefs), Some(PathBuf::from(r"C:\LocalFolder")));

		assert!(needs_startup_folder_check(""));
		assert!(needs_startup_folder_check(WIN_E_ARG));
		assert!(needs_startup_folder_check(fw_core::history::HOME_SHELL_PARSING));
		assert!(!needs_startup_folder_check(WIN_E_PLACE));
		assert!(!needs_startup_folder_check(r"C:\Docs"));

		let Resolved = PathBuf::from(r"C:\LocalFolder");
		assert_eq!(forwarded_launch_with(WIN_E_ARG, Some(&Resolved)), (Location::Path(Resolved.clone()), None));
		assert_eq!(launch_window_start_with("", true, Location::Home, &Prefs, true), WindowStart::Default);
		assert_eq!(launch_window_start_with("", true, Location::Home, &Prefs, false), WindowStart::At(Location::Home));

		let mut Cache = FolderCheckCache::default();
		assert_eq!(Cache.get(&Resolved), None);
		Cache.set(Resolved.clone(), true);
		assert_eq!(Cache.get(&Resolved), Some(true));
		Cache.set(Resolved.clone(), false);
		assert_eq!(Cache.get(&Resolved), Some(false));

		assert!(Cache.claim_settings_probe(Some(&Resolved)));
		assert!(!Cache.claim_settings_probe(Some(&Resolved)));
		let Other = PathBuf::from(r"C:\OtherFolder");
		assert!(Cache.claim_settings_probe(Some(&Other)));
		assert!(!Cache.claim_settings_probe(Some(&Other)));
		assert!(!Cache.claim_settings_probe(None));
		assert!(Cache.claim_settings_probe(Some(&Other)));

	}
}

#[cfg(test)]
mod rail_peek_tests {
	use super::{RAIL_ICON, RAIL_W, from_rail_edge, rail_peek_bg_color, rail_peek_color_matches, rail_peek_icon_pad, rail_peek_overlap, rail_peek_width};
	use gpui::{Hsla, Styled as _, div, px};

	#[test]
	fn the_sidebar_comes_out_of_the_rail_and_is_never_narrower_than_it() {

		assert_eq!(rail_peek_width(240.0, 0.0), RAIL_W);
		assert_eq!(rail_peek_width(240.0, 1.0), 240.0);
		assert!(rail_peek_width(240.0, 1.05) > 240.0, "the swing past its place");
		assert_eq!(rail_peek_width(240.0, -0.2), RAIL_W);
		assert!(rail_peek_width(240.0, 0.5) > RAIL_W && rail_peek_width(240.0, 0.5) < 240.0);

	}

	#[test]
	fn icons_keep_their_middle_when_the_sidebar_comes_out_of_the_rail() {
		for Rem in [12.0, 16.0, 20.0] {
			for (ExplorerLook, ListInset) in [(false, Rem / 2.0), (true, 2.0)] {
				for icon in [RAIL_ICON, 16.0, 20.0, 24.0] {
					let Start = ListInset + rail_peek_icon_pad(ExplorerLook, icon, Rem);
					assert_eq!(Start + icon / 2.0, RAIL_W / 2.0, "explorer look {ExplorerLook}, {icon} px icon, {Rem} px text");
					assert_eq!(Start.fract(), 0.0);
				}
			}
		}
	}

	#[test]
	fn sampled_rail_color_must_match_theme_polarity() {

		let DarkMica = Hsla::from(gpui::rgb(0x202228));
		let LightApp = Hsla::from(gpui::rgb(0xf3f3f3));
		let MidGrey = Hsla::from(gpui::rgb(0x808080));

		assert!(rail_peek_color_matches(DarkMica, true));
		assert!(!rail_peek_color_matches(LightApp, true));
		assert!(!rail_peek_color_matches(MidGrey, true));

		assert!(rail_peek_color_matches(LightApp, false));
		assert!(!rail_peek_color_matches(DarkMica, false));
		assert!(!rail_peek_color_matches(MidGrey, false));

	}

	#[test]
	fn rail_peek_uses_glass_wash_over_hyperglass_and_opaque_over_other_backdrops() {

		let mut ContentBg: gpui::Hsla = gpui::rgb(0x141414).into();
		ContentBg.a = 0.22;
		let Sampled: gpui::Hsla = gpui::rgb(0x2A3B4C).into();

		assert_eq!(rail_peek_bg_color(true, None, ContentBg), ContentBg);
		assert_eq!(rail_peek_bg_color(true, Some(Sampled), ContentBg), ContentBg);

		assert_eq!(rail_peek_bg_color(false, Some(Sampled), ContentBg), Sampled);
		let Fallback = rail_peek_bg_color(false, None, ContentBg);
		assert_eq!(Fallback.a, 1.0);
		assert_eq!(Fallback.h, ContentBg.h);
		assert_eq!(Fallback.s, ContentBg.s);
		assert_eq!(Fallback.l, ContentBg.l);

	}

	#[test]
	fn rail_peek_overlap_matches_extension_beyond_rail() {

		assert_eq!(rail_peek_overlap(240.0, 0.0), 0.0);
		assert_eq!(rail_peek_overlap(240.0, -0.2), 0.0);
		assert_eq!(rail_peek_overlap(240.0, 1.0), 240.0 - RAIL_W);
		assert_eq!(rail_peek_overlap(240.0, 0.5), rail_peek_width(240.0, 0.5) - RAIL_W);

	}

	#[test]
	fn the_sidebar_is_held_at_the_edge_the_rail_stands_at() {

		let mut Ltr = from_rail_edge(div(), 12., false);
		assert_eq!((Ltr.style().inset.left, Ltr.style().inset.right), (Some(px(12.).into()), None));
		let mut Rtl = from_rail_edge(div(), 12., true);
		assert_eq!((Rtl.style().inset.left, Rtl.style().inset.right), (None, Some(px(12.).into())));

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pane {
	Address,
	Tree,
	List,
	Name,
}

fn next_pane(Here: Pane, Forward: bool, Tree: bool, Picker: bool) -> Pane {

	let Order: Vec<Pane> = [Pane::Address, Pane::Tree, Pane::List, Pane::Name]
		.into_iter()
		.filter(|p| (*p != Pane::Tree || Tree) && (*p != Pane::Name || Picker))
		.collect();
	let I = Order.iter().position(|p| *p == Here).unwrap_or(Order.len() - 1);
	let n = Order.len();
	Order[if Forward { (I + 1) % n } else { (I + n - 1) % n }]

}

#[cfg(test)]
mod pane_tests {
	use super::{Pane, next_pane};

	#[test]
	fn tab_goes_round_the_address_bar_the_tree_and_the_list() {

		assert_eq!(next_pane(Pane::List, true, true, false), Pane::Address);
		assert_eq!(next_pane(Pane::Address, true, true, false), Pane::Tree);
		assert_eq!(next_pane(Pane::Tree, true, true, false), Pane::List);
		assert_eq!(next_pane(Pane::List, false, true, false), Pane::Tree);
		assert_eq!(next_pane(Pane::Address, false, true, false), Pane::List);
		assert_eq!(next_pane(Pane::Address, true, false, false), Pane::List, "no tree on screen: it is skipped");
		assert_eq!(next_pane(Pane::List, false, false, false), Pane::Address);

	}

	#[test]
	fn in_the_dialog_tab_from_the_list_reaches_the_name_box() {

		assert_eq!(next_pane(Pane::List, true, true, true), Pane::Name);
		assert_eq!(next_pane(Pane::List, true, false, true), Pane::Name);
		assert_eq!(next_pane(Pane::Name, false, true, true), Pane::List);
		assert_eq!(next_pane(Pane::Name, true, false, true), Pane::Address, "the box is the last stop: it goes round");
		assert_eq!(next_pane(Pane::Address, false, true, true), Pane::Name);

	}
}

#[cfg(test)]
mod sidebar_width_tests {
	use super::{pane_drag_width, SIDEBAR_MIN, VTAB_COLLAPSED_W, main_sidebar_visible, vertical_tabs_layout, wide_sidebar_fits};
	use fw_core::previewpane::LIST_MIN_W;

	#[test]
	fn a_pane_is_measured_from_the_end_of_the_row_it_stands_at() {

		assert_eq!(pane_drag_width(220., 0., 1134., false), 220.);
		assert_eq!(pane_drag_width(914., 0., 1134., true), 220.);

	}

	#[test]
	fn the_rail_is_not_dragged_wide_where_the_wide_sidebar_would_be_hidden() {

		assert!(main_sidebar_visible(true, false, 504., super::RAIL_W, 0.));
		assert!(!wide_sidebar_fits(504., 0.));
		assert!(wide_sidebar_fits(SIDEBAR_MIN + LIST_MIN_W, 0.));
		assert!(!wide_sidebar_fits(SIDEBAR_MIN + LIST_MIN_W, VTAB_COLLAPSED_W));

	}

	#[test]
	fn narrow_main_window_hides_sidebar_and_restores_it_when_widened() {

		let SavedSidebarWidth = 232.;
		let MinimumTestWidth = 320.;

		assert!(!main_sidebar_visible(true, false, MinimumTestWidth, SavedSidebarWidth, 0.));
		assert!(main_sidebar_visible(true, false, SavedSidebarWidth + LIST_MIN_W, SavedSidebarWidth, 0.));
		assert!(!main_sidebar_visible(true, false, SavedSidebarWidth + LIST_MIN_W, SavedSidebarWidth, VTAB_COLLAPSED_W));
		assert!(main_sidebar_visible(
			true,
			false,
			SavedSidebarWidth + VTAB_COLLAPSED_W + LIST_MIN_W,
			SavedSidebarWidth,
			VTAB_COLLAPSED_W,
		));

	}

	#[test]
	fn compact_mode_keeps_the_sidebar_hidden_at_wide_sizes() {

		let SavedSidebarWidth = 232.;
		let ExpandedWidth = SavedSidebarWidth + LIST_MIN_W;

		assert!(!main_sidebar_visible(true, true, ExpandedWidth, SavedSidebarWidth, 0.));

	}

	#[test]
	fn vertical_tabs_auto_collapse_in_narrow_snap_windows_and_restore_when_widened() {

		assert_eq!(vertical_tabs_layout(360., false, 320.), (VTAB_COLLAPSED_W, true, false));
		assert_eq!(vertical_tabs_layout(200., false, 320.), (VTAB_COLLAPSED_W, true, false));
		assert_eq!(vertical_tabs_layout(200., false, 200. + LIST_MIN_W), (200., false, true));
		assert_eq!(vertical_tabs_layout(200., true, 200. + LIST_MIN_W), (VTAB_COLLAPSED_W, true, true));

	}
}

#[cfg(test)]
mod responsive_chrome_tests {
	use super::{
		CONTENT_BORDER_W, CONTENT_CARD_RIGHT_MARGIN_W, NARROW_PREVIEW_LIST_MIN_W, SESSION_LABEL_MAX_W, SHELF_MIN_W,
		SHELF_W, STATUS_CENTER_BUTTON_W, TAB_MIN_W, TITLEBAR_LEAD, TITLEBAR_NEW_TAB_SIZE, TITLEBAR_WINDOW_BUTTONS_W, VTAB_COLLAPSED_W,
		PREVIEW_MIN, preview_drag_max, docked_right_preview_width, narrow_sidebar_mode, narrow_tab_dropdown, normal_narrow_preview_fits, session_label_max_width, session_text_width, shelf_width,
		should_scroll_active_tab, TAB_DROPDOWN_MAX_W, titlebar_content_width, TITLEBAR_DRAG_W, titlebar_session_label_max_width, titlebar_tabs_width, toolbar_chrome,
	};

	#[test]
	fn very_narrow_tab_strip_switches_to_single_tab_and_dropdown() {

		assert!(!narrow_tab_dropdown(TAB_DROPDOWN_MAX_W - 1., 1), "single tab keeps the + button");
		assert!(narrow_tab_dropdown(TAB_DROPDOWN_MAX_W - 1., 2));
		assert!(narrow_tab_dropdown(titlebar_tabs_width(400., None, 4.), 3));
		assert!(!narrow_tab_dropdown(TAB_DROPDOWN_MAX_W, 3));
		assert!(!narrow_tab_dropdown(titlebar_tabs_width(700., None, 4.), 3));

	}

	#[test]
	fn narrow_sidebar_mode_activates_when_docked_sidebar_no_longer_fits() {

		assert!(narrow_sidebar_mode(false, 320., 220., 0.));
		assert!(narrow_sidebar_mode(false, 420., 220., 0.));
		assert!(!narrow_sidebar_mode(false, 900., 220., 0.));
		assert!(!narrow_sidebar_mode(true, 320., 220., 0.), "compact overlay mode keeps its own corner button");

	}

	#[test]
	fn pressing_preview_when_hidden_opens_it_once_then_closes_it() {

		use crate::settings::NarrowPreviewMode::{Float, Hide, Normal};
		use super::toggle_right_preview;
		for Open in [false, true] {
			assert_eq!(toggle_right_preview(Open, true, Hide), (true, true));
			assert_eq!(toggle_right_preview(Open, false, Hide), (!Open, false));
			for Mode in [Float, Normal] {
				assert_eq!(toggle_right_preview(Open, true, Mode), (!Open, false));
			}
		}

	}

	#[test]
	fn shelf_leaves_the_minimum_list_width_and_returns_when_the_window_expands() {

		let ContentRowAt320 = 320. - 8. - CONTENT_BORDER_W - CONTENT_CARD_RIGHT_MARGIN_W - CONTENT_BORDER_W;
		let ContentRowAtMinShelf = 558. - 8. - CONTENT_BORDER_W - CONTENT_CARD_RIGHT_MARGIN_W - CONTENT_BORDER_W;
		let ContentRowAtFullShelf = 658. - 8. - CONTENT_BORDER_W - CONTENT_CARD_RIGHT_MARGIN_W - CONTENT_BORDER_W;

		assert_eq!(shelf_width(true, ContentRowAt320, 0.), None);
		assert_eq!(shelf_width(true, ContentRowAtMinShelf, 0.), Some(SHELF_MIN_W));
		assert_eq!(shelf_width(true, ContentRowAtFullShelf, 0.), Some(SHELF_W));
		assert_eq!(shelf_width(false, ContentRowAtFullShelf, 0.), None);

	}

	#[test]
	fn a_floating_preview_pane_is_dragged_as_far_as_it_is_drawn() {

		assert_eq!(preview_drag_max(Some(900.), 1100., 200.), 860.);
		assert_eq!(preview_drag_max(None, 1100., 200.), (1100. - 200. - fw_core::previewpane::LIST_MIN_W).max(PREVIEW_MIN));

	}

	#[test]
	fn shelf_accounts_for_docked_and_floating_narrow_preview_modes() {

		assert_eq!(shelf_width(true, 640., 100.), Some(SHELF_MIN_W));
		assert_eq!(shelf_width(true, 639., 100.), None);
		assert_eq!(docked_right_preview_width(true, false, true, false, 300., 560.), 0.);
		assert_eq!(shelf_width(true, 560., docked_right_preview_width(true, false, true, false, 300., 560.)), Some(180.));
		assert!(normal_narrow_preview_fits(false, false, 560.));
		let ForcedPreviewW = docked_right_preview_width(true, false, false, true, 300., 560.);
		assert_eq!(ForcedPreviewW, 300.);
		assert!(560. - ForcedPreviewW >= NARROW_PREVIEW_LIST_MIN_W);
		assert_eq!(shelf_width(true, 560., ForcedPreviewW), None);
		let NarrowRowAt320Vtabs = 320. - VTAB_COLLAPSED_W - 2. * CONTENT_BORDER_W - CONTENT_CARD_RIGHT_MARGIN_W;
		assert!(!normal_narrow_preview_fits(false, false, NarrowRowAt320Vtabs));
		assert_eq!(docked_right_preview_width(false, false, false, false, 300., NarrowRowAt320Vtabs), 0.);

	}

	#[test]
	fn a_saved_preview_width_wider_than_the_window_is_clamped_to_the_room() {

		assert_eq!(docked_right_preview_width(true, false, false, false, 1152., 1267.), 887.);
		assert_eq!(docked_right_preview_width(true, false, false, false, 300., 1000.), 300.);

	}

	#[test]
	fn toolbar_fits_at_320_with_vertical_tabs_and_explorer_theme() {
		for ExplorerLook in [false, true] {
			for HasSettings in [false, true] {
				for VtabW in [0., VTAB_COLLAPSED_W] {
					let Available = 320. - VtabW;
					let Chrome = toolbar_chrome(Available, ExplorerLook, HasSettings);
					assert_eq!(Chrome.mode_button_px, gpui::px(24.));
					let NavCount = 4. + if HasSettings { 1. } else { 0. };
					let GapCount = NavCount + 1.;
					let Outer = 2. * Chrome.pad_x_px
						+ NavCount * Chrome.nav_button_px
						+ STATUS_CENTER_BUTTON_W
						+ GapCount * Chrome.gap_px
						+ 2. * Chrome.omnibar_margin_x_px;
					let OmnibarRoom = Available - Outer;
					assert!(OmnibarRoom >= 92., "omnibar room {OmnibarRoom} at available={Available}");
					assert!(OmnibarRoom >= Chrome.omnibar_min_w_px);
				}
				let Wide = toolbar_chrome(700., ExplorerLook, HasSettings);
				assert!(!Wide.compact);
				assert_eq!(Wide.nav_button_px, 32.);
				assert_eq!(Wide.mode_button_px, gpui::px(28.));
				assert_eq!(Wide.omnibar_min_w_px, 160.);
			}
		}
	}

	#[test]
	fn narrower_tab_strip_scrolls_the_same_active_tab_and_widening_keeps_manual_position() {

		assert!(should_scroll_active_tab(Some(2), 2, 112., 72.));
		assert!(!should_scroll_active_tab(Some(2), 2, 72., 112.));
		assert!(!should_scroll_active_tab(Some(2), 2, 72., 72.));
		assert!(should_scroll_active_tab(Some(1), 2, 72., 72.));

	}

	#[test]
	fn long_session_label_keeps_the_plus_and_minimum_tab_viewport_at_320_pixels() {

		let LabelMaxWidth = session_label_max_width(320., 4.);
		assert_eq!(LabelMaxWidth, 30.);
		assert_eq!(session_label_max_width(1000., 4.), SESSION_LABEL_MAX_W);
		assert_eq!(titlebar_tabs_width(320., Some(LabelMaxWidth), 4.), TAB_MIN_W);
		assert_eq!(titlebar_content_width(320., VTAB_COLLAPSED_W), 320. - VTAB_COLLAPSED_W - TITLEBAR_WINDOW_BUTTONS_W);
		assert_eq!(
			titlebar_session_label_max_width(320., VTAB_COLLAPSED_W, true, 4.),
			320. - VTAB_COLLAPSED_W - TITLEBAR_WINDOW_BUTTONS_W - TITLEBAR_LEAD - 4.,
		);

	}

	#[test]
	fn titlebar_tab_width_accounts_for_the_new_tab_button_with_its_padding() {
		for Margin in [3., 4., 6.] {
			let Tabs = titlebar_tabs_width(1000., None, Margin);
			assert_eq!(Tabs + TITLEBAR_LEAD + TITLEBAR_NEW_TAB_SIZE + Margin + TITLEBAR_DRAG_W + TITLEBAR_WINDOW_BUTTONS_W, 1000.);
		}
	}

	#[test]
	fn two_equal_tabs_and_a_measured_session_label_fit_at_both_text_sizes() {
		for (Margin, Padding, Gap, ExpectedLabel) in [(4., 8., 6., 117.), (5., 10., 7.5, 122.5)] {
			let Label = super::session_label_natural_width(80., Padding, Gap);
			assert_eq!(Label, ExpectedLabel);
			let Strip = titlebar_tabs_width(600., Some(Label), Margin);
			let Tabs = 2. * (super::equal_tab_width(Strip, 2, Margin) + Margin);
			assert_eq!(Tabs + Margin + Label + TITLEBAR_LEAD + Margin + TITLEBAR_NEW_TAB_SIZE + TITLEBAR_DRAG_W + TITLEBAR_WINDOW_BUTTONS_W, 600.);
		}
	}

	#[test]
	fn session_text_is_measured_only_when_shaping_inputs_change() {

		use gpui::{font, px, FontWeight};
		let Regular = font("Segoe UI");
		let mut Bold = Regular.clone();
		Bold.weight = FontWeight::BOLD;
		let mut Cached = None;
		let mut Measurements = 0;
		for (Name, font, Size, Expected) in [
			("One", &Regular, 12., 1), ("One", &Regular, 12., 1), ("Two", &Regular, 12., 2),
			("Two", &Regular, 14., 3), ("Two", &Bold, 14., 4), ("Two", &Bold, 14., 4),
		] {
			let Width = session_text_width(&mut Cached, Name, font, px(Size), || {
				Measurements += 1;
				Measurements as f32
			});
			assert_eq!(Width, Expected as f32);
		}
		assert_eq!(Measurements, 4);

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ring {
	Tabs,
	Tree,
	Places,
	Left,
	Right,
}

fn next_ring(Here: Ring, Forward: bool, Tabs: bool, Tree: bool, places: bool, Dual: bool) -> Ring {

	let Order: Vec<Ring> = [Ring::Tabs, Ring::Tree, Ring::Places, Ring::Left, Ring::Right]
		.into_iter()
		.filter(|r| match r {
			Ring::Tabs => Tabs,
			Ring::Tree => Tree,
			Ring::Places => places && !Tree,
			Ring::Left => true,
			Ring::Right => Dual,
		})
		.collect();
	let n = Order.len();
	let I = Order.iter().position(|r| *r == Here).or_else(|| Order.iter().position(|r| *r == Ring::Left)).unwrap_or(0);
	Order[if Forward { (I + 1) % n } else { (I + n - 1) % n }]

}

fn sidebar_step(Cursor: usize, n: usize, Key: &str) -> Option<usize> {

	let Last = n.checked_sub(1)?;
	let Cursor = Cursor.min(Last);
	Some(match Key {
		"up" => Cursor.saturating_sub(1),
		"down" => (Cursor + 1).min(Last),
		"home" => 0,
		"end" => Last,
		_ => return None,
	})

}

fn tabbar_step(Cursor: usize, n: usize, Key: &str) -> Option<usize> {

	let Last = n.checked_sub(1)?;
	let Cursor = Cursor.min(Last);
	Some(match Key {
		"left" => if Cursor == 0 { Last } else { Cursor - 1 },
		"right" => if Cursor == Last { 0 } else { Cursor + 1 },
		"home" => 0,
		"end" => Last,
		_ => return None,
	})

}

#[cfg(test)]
mod ring_tests {
	use super::{Ring, next_ring, sidebar_step, tabbar_step};

	#[test]
	fn tab_goes_round_the_tab_bar_the_tree_and_both_panes() {

		let Fwd = |r| next_ring(r, true, true, true, true, true);
		assert_eq!(Fwd(Ring::Tabs), Ring::Tree);
		assert_eq!(Fwd(Ring::Tree), Ring::Left);
		assert_eq!(Fwd(Ring::Left), Ring::Right);
		assert_eq!(Fwd(Ring::Right), Ring::Tabs);
		assert_eq!(next_ring(Ring::Tabs, false, true, true, true, true), Ring::Right, "Shift+Tab goes the other way");
		assert_eq!(next_ring(Ring::Tabs, true, true, false, false, false), Ring::Left);
		assert_eq!(next_ring(Ring::Left, true, true, false, false, false), Ring::Tabs);
		assert_eq!(next_ring(Ring::Left, true, false, false, false, false), Ring::Left, "the list alone: Tab stays there");
		assert_eq!(next_ring(Ring::Right, true, true, true, true, false), Ring::Tabs, "a pane closed meanwhile: on from where it was");

	}

	#[test]
	fn with_the_tree_off_the_sidebars_places_are_the_stop() {

		let Fwd = |r| next_ring(r, true, true, false, true, true);
		assert_eq!(Fwd(Ring::Tabs), Ring::Places);
		assert_eq!(Fwd(Ring::Places), Ring::Left);
		assert_eq!(next_ring(Ring::Left, false, true, false, true, true), Ring::Places, "Shift+Tab from the list");
		assert_eq!(next_ring(Ring::Tabs, true, true, true, true, false), Ring::Tree);
		assert_eq!(sidebar_step(0, 5, "up"), Some(0));
		assert_eq!(sidebar_step(0, 5, "down"), Some(1));
		assert_eq!(sidebar_step(4, 5, "down"), Some(4));
		assert_eq!(sidebar_step(2, 5, "home"), Some(0));
		assert_eq!(sidebar_step(2, 5, "end"), Some(4));
		assert_eq!(sidebar_step(9, 5, "up"), Some(3), "a row past the last one (the sidebar got shorter) starts from the last");
		assert_eq!(sidebar_step(0, 0, "down"), None);
		assert_eq!(sidebar_step(0, 5, "left"), None);

	}

	#[test]
	fn the_tab_bars_ring_moves_round_the_tabs() {

		assert_eq!(tabbar_step(1, 4, "left"), Some(0));
		assert_eq!(tabbar_step(0, 4, "left"), Some(3));
		assert_eq!(tabbar_step(3, 4, "right"), Some(0));
		assert_eq!(tabbar_step(2, 4, "home"), Some(0));
		assert_eq!(tabbar_step(0, 4, "end"), Some(3));
		assert_eq!(tabbar_step(9, 4, "left"), Some(2), "a ring past the last tab (one closed) starts from the last");
		assert_eq!(tabbar_step(0, 4, "up"), None);
		assert_eq!(tabbar_step(0, 0, "right"), None);

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DriveSpace {
	bars: bool,
	numbers: bool,
	free: bool,
}

impl DriveSpace {
	fn of(s: &crate::settings::Settings) -> Self {
		Self { bars: s.sidebar_drive_bars, numbers: s.sidebar_drive_space, free: s.sidebar_drive_free }
	}

	fn shown(self, D: &fw_win::drives::Drive) -> (bool, bool) {

		if crate::places::is_google_drive_mount(D) {
			return (false, self.numbers);
		}
		(D.total > 0 && self.bars, D.total > 0 && self.numbers)

	}

	fn lines(self, D: &fw_win::drives::Drive, p: &Palette) -> Option<AnyElement> {

		let (Bar, Text) = self.shown(D);
		let Frac = D.used_fraction();
		let Cloud = crate::places::is_google_drive_mount(D);
		let Words = || if Cloud { t!("Bulut kotası için Google One’a bakın").to_string() } else { drive_space_text(D.total, D.free, self.free) };
		(Bar || Text).then(|| {
			v_flex()
				.w_full()
				.when(Bar, |c| {
					c.child(
						div()
							.mt(px(5.))
							.h(px(2.))
							.w_full()
							.rounded_full()
							.bg(p.pressed)
							.child(div().h_full().rounded_full().bg(if Frac > 0.9 { p.danger } else { p.accent }).w(relative(Frac))),
					)
				})
				.when(Text, |c| c.child(div().mt(px(2.)).text_xs().text_color(p.text_tertiary).when(!Cloud, |t| t.whitespace_nowrap()).child(Words())))
				.into_any_element()
		})

	}
}

fn drive_space_text(Total: u64, Free: u64, FreeOfTotal: bool) -> String {

	if FreeOfTotal {
		return format!("{} {} / {}", fw_core::format::size(Free), t!("boş"), fw_core::format::size(Total));
	}
	format!("{} / {}", fw_core::format::size(Total.saturating_sub(Free)), fw_core::format::size(Total))

}

pub(crate) fn visible_places(places: Vec<crate::places::Pinned>, Hidden: &[String]) -> Vec<crate::places::Pinned> {
	places.into_iter().filter(|c| !Hidden.iter().any(|h| c.path.as_os_str().eq_ignore_ascii_case(std::ffi::OsStr::new(h)))).collect()
}

#[cfg(test)]
mod recent_tab_tests {
	use super::{TabUse, end_tab_walk, recent_order, use_tab, walk_tabs, walk_to_tab};

	struct Tabs {
		used: Vec<TabUse>,
		active: usize,
	}

	impl Tabs {
		fn used_in(n: usize, Order: &[usize]) -> Self {

			let mut t = Tabs { used: vec![TabUse::default(); n], active: 0 };
			for Ix in Order {
				t.click(*Ix);
			}
			t

		}

		fn uses(&mut self) -> Vec<&mut TabUse> {
			self.used.iter_mut().collect()
		}

		fn click(&mut self, Ix: usize) {

			use_tab(&mut self.uses(), Ix);
			self.active = Ix;

		}

		fn step(&mut self, Forward: bool, Held: bool) -> usize {

			let Active = self.active;
			self.active = walk_tabs(&mut self.uses(), Active, Forward, Held);
			self.active

		}

		fn next(&mut self) -> usize {
			self.step(true, true)
		}

		fn previous(&mut self) -> usize {
			self.step(false, true)
		}

		fn let_go(&mut self) {
			end_tab_walk(&mut self.uses());
		}
	}

	#[test]
	fn a_press_let_go_each_time_goes_back_and_forth_between_the_last_two_tabs() {

		let mut t = Tabs::used_in(5, &[2, 0, 4]);
		for Want in [0, 4, 0, 4] {
			assert_eq!(t.next(), Want);
			t.let_go();
		}

	}

	#[test]
	fn the_rows_of_the_list_stand_still_while_the_presses_go_down_them() {

		let mut t = Tabs::used_in(4, &[3, 1, 0, 2]);
		let Rows = recent_order(&t.uses());
		assert_eq!(Rows, [2, 0, 1, 3]);
		for Want in [0, 1, 3, 2] {
			assert_eq!(t.next(), Want);
			assert_eq!(recent_order(&t.uses()), Rows);
		}
		t.previous();
		t.let_go();
		assert_eq!(recent_order(&t.uses()), [3, 2, 0, 1], "only then the tab reached comes to the top");

	}

	#[test]
	fn a_tab_picked_in_the_list_comes_before_the_one_the_walk_began_on() {

		let mut t = Tabs::used_in(5, &[3, 1, 4, 0, 2]);
		t.next();
		assert_eq!(t.next(), 4, "passed on the way, with the keys still held");
		walk_to_tab(&mut t.uses(), 3);
		t.active = 3;
		assert_eq!(recent_order(&t.uses()), [3, 2, 0, 4, 1]);
		assert_eq!(t.next(), 2, "back to where the walk began");
		t.let_go();
		assert_eq!(recent_order(&t.uses()), [2, 3, 0, 4, 1]);

	}

	#[test]
	fn a_shortcut_with_no_key_to_hold_does_too() {

		let mut t = Tabs::used_in(5, &[2, 0, 4]);
		for Want in [0, 4, 0, 4] {
			assert_eq!(t.step(true, false), Want);
		}

	}

	#[test]
	fn holding_the_keys_reaches_the_tabs_used_longer_ago() {

		let mut t = Tabs::used_in(4, &[3, 1, 0, 2]);
		assert_eq!([t.next(), t.next(), t.next()], [0, 1, 3]);
		assert_eq!(t.next(), 2, "past the last one, the first again");
		assert_eq!(t.previous(), 3, "and the other command goes the other way");
		assert_eq!(t.previous(), 1);
		t.let_go();
		assert_eq!([t.next(), t.next(), t.next()], [2, 0, 3], "only the tab it stopped on has moved to the top");

	}

	#[test]
	fn tabs_nobody_has_looked_at_come_last_in_the_order_of_the_strip() {

		let mut t = Tabs::used_in(5, &[4, 2]);
		assert_eq!([t.next(), t.next(), t.next(), t.next()], [4, 0, 1, 3]);

	}

	#[test]
	fn a_tab_brought_forward_with_the_keys_still_held_comes_after_the_one_reached() {

		let mut t = Tabs::used_in(4, &[3, 1, 0, 2]);
		t.next();
		assert_eq!(t.next(), 1);
		t.click(3);
		assert_eq!([t.next(), t.next(), t.next()], [1, 2, 0]);

	}

	#[test]
	fn closing_the_tab_reached_with_the_keys_still_held_leaves_the_order_of_the_others() {

		let mut t = Tabs::used_in(4, &[3, 1, 0, 2]);
		assert_eq!(t.next(), 0);
		t.used.remove(0);
		t.click(0);
		assert_eq!([t.next(), t.next()], [1, 2]);

	}

	#[test]
	fn a_window_with_one_tab_stays_on_it() {

		let mut t = Tabs::used_in(1, &[0]);
		assert_eq!([t.next(), t.previous()], [0, 0]);

	}
}

#[cfg(test)]
mod pinned_tab_tests {
	use super::{beside_slot, drag_destination, marks_to_restore, others_to_close, pin_destination, side_to_close, tab_after_close, tab_marks, unused_to_close};
	use crate::settings::{SessionTabMark, Settings};

	fn flip(Flags: &[bool], Ix: usize) -> Vec<bool> {

		let To = pin_destination(Flags, Ix);
		let mut v = Flags.to_vec();
		let Was = v.remove(Ix);
		v.insert(To, !Was);
		v

	}

	#[test]
	fn pinning_a_tab_puts_it_behind_the_other_pinned_ones() {

		assert_eq!(pin_destination(&[true, true, false, false, false], 3), 2);
		assert_eq!(flip(&[true, true, false, false, false], 3), vec![true, true, true, false, false]);
		assert_eq!(pin_destination(&[false, false, false], 2), 0, "the first pinned tab goes to the left end");
		assert_eq!(pin_destination(&[false, false, false], 0), 0);

	}

	#[test]
	fn unpinning_a_tab_puts_it_in_front_of_the_unpinned_ones() {

		assert_eq!(pin_destination(&[true, true, true, false], 0), 2);
		assert_eq!(flip(&[true, true, true, false], 0), vec![true, true, false, false]);
		assert_eq!(pin_destination(&[true, false, false], 0), 0);

	}

	#[test]
	fn a_dragged_tab_cannot_cross_the_pinned_line() {

		let F = [true, true, false, false, false];
		assert_eq!(drag_destination(&F, 3, 0), 2, "an unpinned tab dropped among pinned ones lands in front of the unpinned");
		assert_eq!(drag_destination(&F, 3, 4), 4);
		assert_eq!(drag_destination(&F, 0, 4), 1, "a pinned tab stays among the pinned");
		assert_eq!(drag_destination(&F, 1, 0), 0);
		assert_eq!(drag_destination(&[false, false, false], 0, 2), 2, "no pinned tab, no limit");

	}

	#[test]
	fn a_tab_opened_beside_the_current_one_keeps_the_order_it_was_opened_in() {

		let none = [None::<u32>; 4];
		assert_eq!(beside_slot(&[false; 4], &none, 1, &7), 2);
		assert_eq!(beside_slot(&[false; 4], &none, 3, &7), 4, "the last tab: at the end");
		assert_eq!(beside_slot(&[false; 5], &[None, None, Some(7), Some(7), None], 1, &7), 4);
		assert_eq!(beside_slot(&[false; 5], &[None, None, None, Some(7), None], 1, &7), 2, "the first one was looked at");
		assert_eq!(beside_slot(&[false; 4], &[None, None, Some(8), None], 1, &7), 2, "opened from another tab");
		assert_eq!(beside_slot(&[true, true, true, false], &none, 0, &7), 3, "after the pinned tabs");
		assert_eq!(beside_slot(&[true, true, false, false], &[None, None, Some(7), None], 0, &7), 3);

	}

	#[test]
	fn closing_a_page_tab_of_its_own_brings_back_the_tab_it_came_from() {

		assert_eq!(tab_after_close(1, 1, 3, None), 1);
		assert_eq!(tab_after_close(3, 3, 3, None), 2, "the last tab closed: the one before it");
		assert_eq!(tab_after_close(2, 0, 3, None), 1, "a tab before the one in front closed: the same tab stays in front");
		assert_eq!(tab_after_close(0, 2, 3, None), 0);
		assert_eq!(tab_after_close(4, 4, 4, Some(0)), 0);
		assert_eq!(tab_after_close(2, 2, 4, Some(1)), 1);
		assert_eq!(tab_after_close(1, 1, 1, Some(5)), 0, "a tab that is gone is not asked for");

	}

	#[test]
	fn tabs_not_used_for_the_chosen_time_are_closed() {

		let Now = 1_000_000;
		let Tabs = [(true, 0), (false, 0), (false, Now - 3599), (false, Now - 3600), (false, 0), (false, Now + 50)];
		assert_eq!(unused_to_close(&Tabs, 4, Now, 1), vec![1, 3]);
		assert_eq!(unused_to_close(&Tabs, 1, Now, 24), vec![4]);
		assert!(unused_to_close(&Tabs, 4, Now, 0).is_empty(), "off");

	}

	#[test]
	fn close_others_and_close_to_the_side_leave_pinned_tabs() {

		let F = [true, false, false, true, false];
		assert_eq!(others_to_close(&F, 2), vec![1, 4]);
		assert_eq!(others_to_close(&F, 0), vec![1, 2, 4]);
		assert_eq!(side_to_close(&F, 1, true), vec![2, 4]);
		assert_eq!(side_to_close(&F, 4, false), vec![1, 2]);
		assert!(side_to_close(&[true, true, false], 2, false).is_empty(), "nothing to close when only pinned tabs are on that side");
		assert!(others_to_close(&[true, false], 1).is_empty());

	}

	#[test]
	fn marks_round_trip_and_a_pin_behind_an_unpinned_tab_is_dropped() {

		let Tabs = vec![(true, Some("Work".to_string())), (true, None), (false, Some("Misc".to_string())), (false, None)];
		let Marks = tab_marks(&Tabs);
		assert_eq!(Marks.len(), 3, "a tab with neither mark is not written");
		assert_eq!(marks_to_restore(&Marks, 4), Tabs);
		let Odd = [
			SessionTabMark { tab: 0, pinned: false, name: String::new() },
			SessionTabMark { tab: 1, pinned: true, name: "  ".into() },
			SessionTabMark { tab: 9, pinned: true, name: "gone".into() },
		];
		assert_eq!(marks_to_restore(&Odd, 3), vec![(false, None); 3]);

	}

	#[test]
	fn a_settings_file_from_before_pinned_tabs_still_loads() {

		let Old: Settings = toml::from_str("session_tabs = [\"C:\\\\\"]\nsession_active = 0\n[[saved_sessions]]\nname = \"Work\"\ntabs = [\"D:\\\\\"]\n").unwrap();
		assert!(Old.session_tab_marks.is_empty());
		assert!(Old.saved_sessions[0].marks.is_empty());
		let Part: Settings = toml::from_str("[[session_tab_marks]]\ntab = 1\npinned = true\n").unwrap();
		assert_eq!(Part.session_tab_marks, [SessionTabMark { tab: 1, pinned: true, name: String::new() }]);
		let Marks = vec![SessionTabMark { tab: 0, pinned: true, name: "Work".into() }, SessionTabMark { tab: 3, pinned: false, name: "Misc".into() }];
		let s = Settings { session_tab_marks: Marks.clone(), ..Default::default() };
		let Back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
		assert_eq!(Back.session_tab_marks, Marks);

	}
}

fn window_title_for(CustomName: Option<&str>, ActiveFolderTitle: &str, HideAppName: bool) -> String {

	let Label = CustomName.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(ActiveFolderTitle);
	if HideAppName { Label.to_string() } else { format!("{Label} - foldwick") }

}

#[cfg(test)]
mod named_session_tests {
	use super::{remember_named, window_title_for};
	use crate::settings::{NamedSession, SessionPane, SessionTabMark, Settings};

	#[test]
	fn a_session_saved_again_under_its_name_replaces_the_old_one_in_place() {

		let s = |Name: &str, Tab: &str| NamedSession { name: Name.into(), tabs: vec![Tab.into()], ..Default::default() };
		let mut List = Vec::new();
		remember_named(&mut List, s("Work", "C:\\A"));
		remember_named(&mut List, s("Photos", "D:\\P"));
		remember_named(&mut List, s("work", "C:\\B"));
		assert_eq!(List.len(), 2);
		assert_eq!((List[0].name.as_str(), List[0].tabs[0].as_str()), ("work", "C:\\B"), "same place, the new tabs");
		assert_eq!(List[1].name, "Photos");

	}

	#[test]
	fn window_title_keeps_custom_tab_name_across_dual_pane_switches() {

		assert_eq!(window_title_for(Some("test1"), "Downloads", false), "test1 - foldwick");
		assert_eq!(window_title_for(Some("test1"), "Documents", false), "test1 - foldwick");
		assert_eq!(window_title_for(Some("  test1  "), "Documents", false), "test1 - foldwick");
		assert_eq!(window_title_for(None, "Downloads", false), "Downloads - foldwick");
		assert_eq!(window_title_for(Some("   "), "Downloads", false), "Downloads - foldwick");
		assert_eq!(window_title_for(Some("test1"), "Downloads", true), "test1");
		assert_eq!(window_title_for(None, "Downloads", true), "Downloads");
		assert_eq!(window_title_for(Some("   "), "Downloads", true), "Downloads");

	}

	#[test]
	fn named_session_with_dual_pane_and_custom_tab_name_round_trips_through_toml() {

		let Session = NamedSession {
			name: "mysession".into(),
			tabs: vec![String::new(), r"C:\Left".into()],
			panes: vec![SessionPane { tab: 1, location: r"D:\Right".into(), active: true }],
			active: 1,
			marks: vec![SessionTabMark { tab: 1, pinned: false, name: "test1".into() }],
		};
		let settings = Settings { saved_sessions: vec![Session.clone()], ..Default::default() };
		let Text = toml::to_string_pretty(&settings).unwrap();
		let Loaded = Settings::parse_lenient_pub(&Text).unwrap();
		assert_eq!(Loaded.saved_sessions, vec![Session]);

	}
}

#[cfg(test)]
mod hidden_places_tests {
	use super::visible_places;
	use crate::places::Pinned;
	use fw_ui::IconName as L;

	#[test]
	fn a_place_hidden_on_its_own_leaves_the_others() {

		let Place = |p: &str| Pinned { title: p.into(), path: p.into(), icon: L::Cloud, shell_icon: None };
		let All = vec![Place(r"C:\Users\u\OneDrive"), Place(r"C:\Users\u\Proton Drive"), Place(r"\wsl.localhost\Ubuntu")];
		let Shown = visible_places(All.clone(), &[r"c:\users\u\onedrive".into()]);
		let Paths: Vec<_> = Shown.iter().map(|p| p.path.to_string_lossy().into_owned()).collect();
		assert_eq!(Paths, [r"C:\Users\u\Proton Drive", r"\wsl.localhost\Ubuntu"], "the case of a path does not matter");
		assert_eq!(visible_places(All, &[]).len(), 3);

	}
}

pub(crate) fn tab_index_for_number(Num: usize, TabCount: usize, Enabled: bool, Ctrl9LastTab: bool) -> Option<usize> {

	if !Enabled || TabCount == 0 || !(1..=9).contains(&Num) {
		return None;
	}
	if Num == 9 && Ctrl9LastTab {
		Some(TabCount - 1)
	} else {
		let Ix = Num - 1;
		(Ix < TabCount).then_some(Ix)
	}

}

#[cfg(test)]
mod ctrl_number_tab_tests {
	use super::tab_index_for_number;

	#[test]
	fn disabled_returns_none_for_all_numbers() {
		for Num in 1..=9 {
			assert_eq!(tab_index_for_number(Num, 12, false, true), None);
			assert_eq!(tab_index_for_number(Num, 12, false, false), None);
		}
	}

	#[test]
	fn numbers_one_to_eight_jump_to_matching_tab_when_in_range() {

		for Num in 1..=8 {
			assert_eq!(tab_index_for_number(Num, 8, true, true), Some(Num - 1));
			assert_eq!(tab_index_for_number(Num, 8, true, false), Some(Num - 1));
		}
		assert_eq!(tab_index_for_number(4, 3, true, true), None);
		assert_eq!(tab_index_for_number(8, 5, true, false), None);

	}

	#[test]
	fn ctrl_9_respects_last_tab_option() {

		assert_eq!(tab_index_for_number(9, 3, true, true), Some(2));
		assert_eq!(tab_index_for_number(9, 12, true, true), Some(11));
		assert_eq!(tab_index_for_number(9, 5, true, false), None);
		assert_eq!(tab_index_for_number(9, 8, true, false), None);
		assert_eq!(tab_index_for_number(9, 9, true, false), Some(8));
		assert_eq!(tab_index_for_number(9, 12, true, false), Some(8));

	}

	#[test]
	fn edge_cases_return_none() {

		assert_eq!(tab_index_for_number(1, 0, true, true), None);
		assert_eq!(tab_index_for_number(0, 5, true, true), None);
		assert_eq!(tab_index_for_number(10, 12, true, true), None);

	}
}

fn address_edit_stale(EditingAddress: bool, EditLoc: Option<&Location>, CurrentLoc: &Location) -> bool {
	EditingAddress && EditLoc.is_some_and(|Loc| Loc != CurrentLoc)
}

#[cfg(test)]
mod address_edit_tests {
	use super::address_edit_stale;
	use fw_core::Location;
	use std::path::PathBuf;

	#[test]
	fn address_edit_becomes_stale_after_navigation() {

		let sub = Location::Path(PathBuf::from(r"C:\A\B"));
		let Parent = Location::Path(PathBuf::from(r"C:\A"));
		assert!(address_edit_stale(true, Some(&sub), &Parent));
		assert!(address_edit_stale(true, Some(&Parent), &Location::Home));

	}

	#[test]
	fn address_edit_stays_active_when_location_is_unchanged_or_not_editing() {

		let Cur = Location::Path(PathBuf::from(r"C:\A\B"));
		let Next = Location::Path(PathBuf::from(r"C:\A"));
		assert!(!address_edit_stale(true, Some(&Cur), &Cur));
		assert!(!address_edit_stale(false, Some(&Cur), &Next));
		assert!(!address_edit_stale(true, None, &Next));

	}
}

fn dual_pane_allowed(IsPicker: bool, IsSettings: bool) -> bool {
	!IsPicker && !IsSettings
}

fn can_sort_or_filter(Loc: &Location) -> bool {
	Loc.path().is_some() || Loc.cloud_address().is_some() || matches!(Loc, Location::Shell { .. })
}

fn next_click_pref(Now: crate::settings::ClickPref) -> crate::settings::ClickPref {
	match Now {
		crate::settings::ClickPref::Never => crate::settings::ClickPref::Always,
		crate::settings::ClickPref::Home | crate::settings::ClickPref::Folders | crate::settings::ClickPref::Always => crate::settings::ClickPref::Never,
	}
}

fn filter_button_enabled(FilterOpen: bool, Loc: &Location) -> bool {
	FilterOpen || can_sort_or_filter(Loc)
}

fn should_probe_sidebar_path(path: &Path) -> bool {
	!fw_win::fastcopy::on_wsl(path)
}

#[cfg(test)]
mod picker_single_pane_tests {
	use super::{Location, can_sort_or_filter, dual_pane_allowed, filter_button_enabled, should_probe_sidebar_path};
	use std::path::{Path, PathBuf};

	#[test]
	fn dual_pane_is_disallowed_in_picker_and_settings() {

		assert!(dual_pane_allowed(false, false));
		assert!(!dual_pane_allowed(true, false));
		assert!(!dual_pane_allowed(false, true));
		assert!(!dual_pane_allowed(true, true));

	}

	#[test]
	fn shell_and_disk_folders_allow_sort_and_filter() {

		let Phone = Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#phone".into(), name: "Phone".into() };
		assert!(can_sort_or_filter(&Phone));
		assert!(can_sort_or_filter(&Location::Path(PathBuf::from(r"C:\Photos"))));
		assert!(can_sort_or_filter(&Location::Search { root: PathBuf::from(r"C:\Photos"), query: "jpg".into() }));
		assert!(!can_sort_or_filter(&Location::Search { root: PathBuf::new(), query: "jpg".into() }));
		assert!(!can_sort_or_filter(&Location::Home));
		assert!(!can_sort_or_filter(&Location::RecycleBin));
		assert!(!can_sort_or_filter(&Location::Settings));
		assert!(!can_sort_or_filter(&Location::Downloads));

		assert!(!filter_button_enabled(false, &Location::Home));
		assert!(filter_button_enabled(true, &Location::Home));
		assert!(filter_button_enabled(false, &Phone));

	}

	#[test]
	fn wsl_paths_are_not_probed_for_sidebar_icons() {

		assert!(!should_probe_sidebar_path(Path::new(r"\\wsl.localhost\Ubuntu")));
		assert!(!should_probe_sidebar_path(Path::new(r"\\wsl$\Debian\home")));
		assert!(should_probe_sidebar_path(Path::new(r"C:\Users\me\Documents")));

	}

	#[test]
	fn tab_drag_popup_rect_clamps_grab_offset_to_pill() {

		use super::tab_drag_popup_rect;
		use gpui::{Point, px, size};

		let Pill = size(px(80.), px(34.));
		let r = tab_drag_popup_rect((500, 10), Point::new(px(40.), px(16.)), Pill, 1.0);
		assert_eq!((r.left, r.top, r.right - r.left, r.bottom - r.top), (460, -6, 80, 34));
		let r = tab_drag_popup_rect((500, 100), Point::new(px(160.), px(10.)), Pill, 1.5);
		assert_eq!((r.left, r.top, r.right - r.left, r.bottom - r.top), (380, 85, 120, 51));

	}

	#[test]
	fn tab_drag_move_allowed_throttles_only_in_performance_mode() {

		use super::tab_drag_move_allowed;
		use std::time::{Duration, Instant};

		let T0 = Instant::now();
		assert!(tab_drag_move_allowed(false, Some(T0), T0 + Duration::from_millis(4)));
		assert!(!tab_drag_move_allowed(true, Some(T0), T0 + Duration::from_millis(8)));
		assert!(tab_drag_move_allowed(true, Some(T0), T0 + Duration::from_millis(16)));
		assert!(tab_drag_move_allowed(true, None, T0));

	}

	#[test]
	fn tab_bar_snap_hit_and_slot_cover_enter_hysteresis_and_pinned() {

		use super::{TITLEBAR_LEAD, tab_bar_snap_hit, tab_snap_slot_from_widths};

		let r = [100, 50, 900, 650];
		assert!(tab_bar_snap_hit((300, 70), r, 1.0, false));
		assert!(!tab_bar_snap_hit((300, 100), r, 1.0, false));
		assert!(tab_bar_snap_hit((300, 106), r, 1.0, true));
		assert!(!tab_bar_snap_hit((300, 120), r, 1.0, true));
		let Base = 12.0 + TITLEBAR_LEAD + 4.0;
		let Ws = [36.0, 36.0, 140.0, 80.0];
		assert_eq!(tab_snap_slot_from_widths(Base + 10.0, &Ws, None, 2, 0.0), 2);
		assert_eq!(tab_snap_slot_from_widths(Base + 250.0, &Ws, Some(2), 2, 0.0), 2);
		assert_eq!(tab_snap_slot_from_widths(Base + 270.0, &Ws, Some(2), 2, 0.0), 3);

	}

	#[test]
	fn a_tab_let_go_of_over_a_foldwick_window_on_top_of_its_own_goes_there() {

		use super::tab_release_goes_elsewhere;
		let (Own, Other, Foreign) = (10, 20, 30);
		assert!(!tab_release_goes_elsewhere(false, Own, Own, &[Other]));
		assert!(tab_release_goes_elsewhere(false, Other, Own, &[Other]));
		assert!(tab_release_goes_elsewhere(true, Own, Own, &[Other]));
		assert!(tab_release_goes_elsewhere(true, 0, Own, &[]));
		assert!(!tab_release_goes_elsewhere(false, Foreign, Own, &[Other]));
		assert!(!tab_release_goes_elsewhere(false, 0, Own, &[Other]));

	}

	#[test]
	fn a_tab_snaps_into_a_column_of_tabs_where_the_pointer_is_along_it() {

		use super::{VTAB_ROW_H, tab_column_snap_hit, vtab_snap_slot};

		let r = [100, 50, 900, 650];
		assert!(tab_column_snap_hit((150, 600), r, 1.0, 200.0, false));
		assert!(!tab_column_snap_hit((310, 100), r, 1.0, 200.0, false));
		assert!(!tab_column_snap_hit((600, 60), r, 1.0, 200.0, false));
		assert!(tab_column_snap_hit((310, 100), r, 1.0, 200.0, true));
		assert!(!tab_column_snap_hit((330, 100), r, 1.0, 200.0, true));
		assert!(tab_column_snap_hit((390, 100), r, 1.5, 200.0, false));

		let Mid = |I: f32| 40.0 + VTAB_ROW_H + 4.0 + I * (VTAB_ROW_H + 4.0) + VTAB_ROW_H / 2.0;
		assert_eq!(vtab_snap_slot(80.0, 40.0, 4, None, 0, 0.0), 0);
		assert_eq!(vtab_snap_slot(Mid(1.0) + 1.0, 40.0, 4, None, 0, 0.0), 2);
		assert_eq!(vtab_snap_slot(600.0, 40.0, 4, None, 0, 0.0), 4);
		assert_eq!(vtab_snap_slot(80.0, 40.0, 4, None, 2, 0.0), 2);
		assert_eq!(vtab_snap_slot(Mid(2.0) + 12.0, 40.0, 4, None, 2, 0.0), 2);
		assert_eq!(vtab_snap_slot(Mid(2.0) + 14.0, 40.0, 4, None, 2, 0.0), 3);
		assert_eq!(vtab_snap_slot(Mid(1.0) + 1.0, 40.0, 4, None, 0, -36.0), 3);
		assert_eq!(vtab_snap_slot(Mid(2.0) - 1.0, 40.0, 5, Some(1), 0, 0.0), 1);
		assert_eq!(vtab_snap_slot(Mid(2.0) + 1.0, 40.0, 5, Some(1), 0, 0.0), 2);
		assert_eq!(vtab_snap_slot(Mid(0.0) - 1.0, 40.0, 5, Some(1), 0, 0.0), 0);
		assert_eq!(vtab_snap_slot(80.0, 40.0, 5, Some(2), 2, 0.0), 2);
		assert_eq!(vtab_snap_slot(80.0, 40.0, 0, None, 0, 0.0), 0);

	}

	#[test]
	fn toggle_single_click_switches_between_never_and_always() {

		use crate::settings::ClickPref;
		assert_eq!(super::next_click_pref(ClickPref::Never), ClickPref::Always);
		assert_eq!(super::next_click_pref(ClickPref::Always), ClickPref::Never);
		assert_eq!(super::next_click_pref(ClickPref::Folders), ClickPref::Never);
		assert_eq!(super::next_click_pref(ClickPref::Home), ClickPref::Never);

	}

	#[test]
	fn a_restored_tab_of_the_place_win_e_asks_for_is_not_added_again() {

		use super::same_place;
		let ThisPc = Location::this_pc();
		let folder = Location::Path(PathBuf::from("C:/Users"));
		assert!(same_place(&Location::Home, &Location::Home, false));
		assert!(same_place(&ThisPc, &ThisPc, false));
		assert!(!same_place(&ThisPc, &Location::Home, false), "two places while This PC stays This PC");
		assert!(same_place(&ThisPc, &Location::Home, true), "This PC opens Home: the restored Home tab is the one");
		assert!(same_place(&Location::Home, &ThisPc, true));
		assert!(!same_place(&folder, &Location::Home, true));
		assert!(!same_place(&folder, &ThisPc, true));

	}

	#[test]
	fn a_click_opens_a_tab_only_with_the_setting_and_for_a_place_not_in_front() {

		let (Here, There) = (Location::Path(PathBuf::from(r"C:\Users")), Location::Path(PathBuf::from(r"D:\Work")));
		assert!(super::click_opens_tab(true, false, &Here, &There, false));
		assert!(!super::click_opens_tab(false, false, &Here, &There, false), "the setting is off");
		assert!(!super::click_opens_tab(true, true, &Here, &There, false), "an Open / Save dialog goes there");
		assert!(!super::click_opens_tab(true, false, &Here, &Here, false), "the place in front");
		assert!(super::click_opens_tab(true, false, &Here, &Location::Home, false));
		for Page in [Location::Settings, Location::RecycleBin, Location::Downloads, Location::WhatsNew] {
			assert!(!super::click_opens_tab(true, false, &Here, &Page, false));
		}

	}

	#[test]
	fn should_reuse_tab_respects_setting_and_keeps_one_tab_pages() {

		let folder = Location::Path(PathBuf::from(r"C:\Users"));
		assert!(!super::should_reuse_tab(&folder, false));
		assert!(super::should_reuse_tab(&folder, true));
		assert!(!super::should_reuse_tab(&Location::Home, false));
		assert!(!super::should_reuse_tab(&Location::Home, true));
		for Page in [Location::Settings, Location::RecycleBin, Location::Downloads, Location::WhatsNew] {
			assert!(super::should_reuse_tab(&Page, false));
			assert!(super::should_reuse_tab(&Page, true));
		}

	}

	#[test]
	fn a_new_tab_asked_for_goes_to_the_one_that_is_still_new() {

		let At = |p: &str| Location::Path(PathBuf::from(p));
		let Find = |Tabs: &[Vec<Location>], Active, Start: &Location| super::untouched_new_tab(Tabs, Active, Start, false);
		let Tabs = vec![vec![At(r"C:\a")], vec![Location::Home], vec![Location::Home]];
		assert_eq!(Find(&Tabs, 0, &Location::Home), Some(1), "the first one");
		assert_eq!(Find(&Tabs, 2, &Location::Home), Some(2), "the one in front stays in front");
		assert_eq!(Find(&Tabs, 0, &At(r"D:\new")), None, "new tabs open a folder that no tab shows");
		assert_eq!(Find(&Tabs, 1, &At(r"C:\a")), Some(0), "and one that a tab shows");
		assert_eq!(Find(&[vec![Location::Home, At(r"C:\a")]], 0, &Location::Home), None);
		assert_eq!(Find(&[vec![Location::Home, Location::Home]], 0, &Location::Home), Some(0));
		assert_eq!(Find(&[], 0, &Location::Home), None);

	}
}

#[cfg(test)]
mod launch_reuse_tests {
	use super::{WIN_E_ARG, names_no_folder};
	use std::path::PathBuf;

	#[test]
	fn a_window_asked_to_close_counts_as_going_for_half_a_minute() {

		use super::{CLOSING_TTL, closing_has};
		use std::time::{Duration, Instant};
		let Now = Instant::now();
		let List = vec![(10isize, Now - Duration::from_secs(1)), (20, Now - CLOSING_TTL - Duration::from_secs(1))];
		assert!(closing_has(&List, 10, Now));
		assert!(!closing_has(&List, 20, Now), "a handle that was asked long ago may be another window now");
		assert!(!closing_has(&List, 30, Now));
		assert!(!closing_has(&List, 0, Now));

	}

	#[test]
	fn a_request_without_a_folder_is_a_plain_start_win_e_or_home() {

		for M in ["", "  ", "\n", WIN_E_ARG, fw_core::history::HOME_SHELL_PARSING] {
			assert!(names_no_folder(M), "{M:?}");
		}
		for M in [r"C:\Users", "shell:RecycleBinFolder", "--quick-search", "\u{1}select:C:/a.txt"] {
			assert!(!names_no_folder(M), "{M:?}");
		}

	}

	#[test]
	fn drop_extract_labels_detects_single_multi_mixed_and_non_archives() {

		use super::drop_extract_labels;
		use crate::t;

		let Dir = std::env::temp_dir();

		let Single = drop_extract_labels(&[PathBuf::from("demo.zip")], &Dir);
		let (Here, Named) = Single.expect("single archive should offer extraction");
		assert_eq!(Here, t!("Buraya çıkar"));
		assert!(Named.contains("demo\\"), "expected stem in {Named:?}");

		let (_, TarNamed) = drop_extract_labels(&[PathBuf::from("photos.tar.gz")], &Dir).expect("tar.gz should offer extraction");
		assert!(TarNamed.contains("photos\\"), "expected photos stem in {TarNamed:?}");

		let Multi = drop_extract_labels(&[PathBuf::from("a.zip"), PathBuf::from("b.7z")], &Dir);
		let (HereM, NamedM) = Multi.expect("multiple archives should offer extraction");
		assert_eq!(HereM, t!("Buraya çıkar"));
		assert_eq!(NamedM, t!("Her birini kendi klasörüne çıkar"));

		assert!(drop_extract_labels(&[PathBuf::from("a.zip"), PathBuf::from("notes.txt")], &Dir).is_none());

		assert!(drop_extract_labels(&[PathBuf::from("notes.txt")], &Dir).is_none());
		assert!(drop_extract_labels(&[], &Dir).is_none());

		assert!(drop_extract_labels(&[PathBuf::from("demo.zip")], &std::env::current_exe().unwrap()).is_none());
		assert!(drop_extract_labels(&[PathBuf::from("demo.zip")], std::path::Path::new("ftp://host/folder")).is_none());

	}
}

#[cfg(test)]
mod this_pc_start_tests {
	use super::{WIN_E_PLACE, names_no_folder_for};

	#[test]
	fn a_request_for_this_pc_names_no_folder_when_this_pc_opens_home() {

		let ThisPc = [WIN_E_PLACE, "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"];
		for M in ThisPc {
			assert!(names_no_folder_for(M, true), "{M:?}: This PC is Home, the open window shows it");
			assert!(!names_no_folder_for(M, false), "{M:?}: This PC stays a place of its own: a tab, as before");
		}
		for M in ["", "--win-e", "shell:Home"] {
			assert_eq!(names_no_folder_for(M, true), names_no_folder_for(M, false), "{M:?}");
		}
		for M in ["C:/Users", "shell:RecycleBinFolder", "--quick-search"] {
			assert!(!names_no_folder_for(M, true), "{M:?}");
		}

	}
}
