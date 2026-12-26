use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
	DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
	DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmFlush, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
	AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
	CreateRectRgn, CreateRoundRectRgn, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetStockObject, HBRUSH, HGDIOBJ, SelectObject,
	SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, HWND_TOPMOST, IDC_ARROW, LoadCursorW, RegisterClassExW,
	SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
	ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_RBUTTONUP, WNDCLASSEXW,
	WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::glass::{GlassEffects, GlassOptions, GlassState};

use super::island;
use super::layout::{DockEdge, Rect};

const CLASS_LAYERED: PCWSTR = w!("foldwick.DockBackdropLayered");
const CLASS_GLASS: PCWSTR = w!("foldwick.DockBackdropGlass");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
	MergeBar,
	Blur,
	Solid,
}

impl Style {
	fn surface_kind(self, UseGlass: bool) -> SurfaceKind {
		match self {
			Style::MergeBar | Style::Blur if UseGlass => SurfaceKind::Glass,
			_ => SurfaceKind::Layered,
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceKind {
	Glass,
	Layered,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
	pub mon: u32,
	pub rect: Rect,
	pub edge: DockEdge,
	pub style: Style,
	pub dark: bool,
	pub use_glass: bool,
	pub shape: [f32; 4],
	pub radius_px: f32,
	pub rim_edges: [f32; 4],
	pub alpha: f32,
	pub solid_theme: Option<(u32, u32)>,
	pub behind_hwnd: isize,
}

pub fn wanted(Reserve: bool, Fullscreen: bool, Tucked: bool, Maximized: bool, Always: bool, HideMaximized: bool) -> bool {
	Reserve && !Fullscreen && !Tucked && if HideMaximized { Maximized } else { Always || Maximized }
}

pub fn wanted_unified(Fullscreen: bool, Tucked: bool) -> bool {
	!Fullscreen && !Tucked
}

#[inline]
pub fn ease_in_out_cubic(T: f32) -> f32 {

	let T = T.clamp(0.0, 1.0);
	if T < 0.5 {
		4.0 * T * T * T
	} else {
		1.0 - (-2.0 * T + 2.0).powi(3) / 2.0
	}

}

pub fn wait_vsync() {
	if unsafe { DwmFlush() }.is_err() {
		std::thread::sleep(Duration::from_millis(8));
	}
}

pub fn band_rect(Monitor: Rect, Work: Rect, Edge: DockEdge, FallbackThickness: i32) -> Rect {
	match Edge {
		DockEdge::Bottom => {
			if Work.bottom < Monitor.bottom && Work.bottom > Monitor.top {
				Rect::new(Monitor.left, Work.bottom, Monitor.right, Monitor.bottom)
			} else {
				let T = FallbackThickness.clamp(1, Monitor.height().max(1));
				Rect::new(Monitor.left, Monitor.bottom - T, Monitor.right, Monitor.bottom)
			}
		}
		DockEdge::Right => {
			if Work.right < Monitor.right && Work.right > Monitor.left {
				Rect::new(Work.right, Monitor.top, Monitor.right, Monitor.bottom)
			} else {
				let T = FallbackThickness.clamp(1, Monitor.width().max(1));
				Rect::new(Monitor.right - T, Monitor.top, Monitor.right, Monitor.bottom)
			}
		}
	}
}

pub fn union_rects(Rects: &[Rect]) -> Option<Rect> {

	let mut Iter = Rects.iter().copied().filter(|R| R.width() > 0 && R.height() > 0);
	let First = Iter.next()?;
	Some(Iter.fold(First, |Acc, R| Rect::new(Acc.left.min(R.left), Acc.top.min(R.top), Acc.right.max(R.right), Acc.bottom.max(R.bottom))))

}

pub fn progressive_wipe_clips(
	Active: bool,
	BarLtrb: [f32; 4],
	LeftWin: Option<Rect>,
	MiddleWin: Option<Rect>,
	RightWin: Option<Rect>,
	Edge: DockEdge,
) -> (Option<[f32; 4]>, Option<[f32; 4]>, Option<[f32; 4]>) {

	if !Active {
		return (None, None, None);
	}
	let MidClip = MiddleWin.map(|_| [0.0; 4]);

	let LeftClip = LeftWin.and_then(|W| match Edge {
		DockEdge::Bottom => {
			let BarL = BarLtrb[0];
			if BarL >= W.right as f32 {
				None
			} else if BarL <= W.left as f32 {
				Some([0.0; 4])
			} else {
				Some([0.0, 0.0, (BarL - W.left as f32).max(0.0), W.height().max(0) as f32])
			}
		}
		DockEdge::Right => {
			let BarT = BarLtrb[1];
			if BarT >= W.bottom as f32 {
				None
			} else if BarT <= W.top as f32 {
				Some([0.0; 4])
			} else {
				Some([0.0, 0.0, W.width().max(0) as f32, (BarT - W.top as f32).max(0.0)])
			}
		}
	});

	let RightClip = RightWin.and_then(|W| match Edge {
		DockEdge::Bottom => {
			let BarR = BarLtrb[2];
			if BarR <= W.left as f32 {
				None
			} else if BarR >= W.right as f32 {
				Some([0.0; 4])
			} else {
				Some([(BarR - W.left as f32).max(0.0), 0.0, W.width().max(0) as f32, W.height().max(0) as f32])
			}
		}
		DockEdge::Right => {
			let BarB = BarLtrb[3];
			if BarB <= W.top as f32 {
				None
			} else if BarB >= W.bottom as f32 {
				Some([0.0; 4])
			} else {
				Some([0.0, (BarB - W.top as f32).max(0.0), W.width().max(0) as f32, W.height().max(0) as f32])
			}
		}
	});

	(LeftClip, MidClip, RightClip)

}

pub fn pill_wipe_effects(
	Active: bool,
	BarLtrb: [f32; 4],
	RadiusPx: f32,
	Left: Option<(Rect, Rect)>,
	MiddleWin: Option<Rect>,
	Right: Option<(Rect, Rect)>,
	Edge: DockEdge,
) -> (GlassEffects, GlassEffects, GlassEffects) {

	if !Active {
		return (GlassEffects::default(), GlassEffects::default(), GlassEffects::default());
	}

	let mut MidFx = GlassEffects::default();
	MidFx.clip_rect = MiddleWin.map(|_| [0.0; 4]);

	let FadeDist = (RadiusPx * 2.0).max(32.0);

	let mut LeftFx = GlassEffects::default();
	if let Some((G, W)) = Left {
		let (BarEdge, GOuter, GInner, WOrigin, InnerRimIdx) = match Edge {
			DockEdge::Bottom => (BarLtrb[0], G.left as f32, G.right as f32, W.left as f32, 2usize),
			DockEdge::Right => (BarLtrb[1], G.top as f32, G.bottom as f32, W.top as f32, 3usize),
		};
		LeftFx.rim_edges[InnerRimIdx] = ((BarEdge - GInner) / FadeDist).clamp(0.0, 1.0);
		let Span = (GInner - GOuter).max(1.0);
		let U = ((BarEdge - GOuter) / Span).clamp(0.0, 1.0);
		let Cut = BarEdge + RadiusPx.max(0.0).min(Span * 0.5) * U;
		LeftFx.clip_rect = if BarEdge <= GOuter + 0.5 || Cut <= GOuter {
			Some([0.0; 4])
		} else if Cut >= GInner {
			None
		} else {
			let Extent = (Cut - WOrigin).max(0.0);
			Some(match Edge {
				DockEdge::Bottom => [0.0, 0.0, Extent, W.height().max(0) as f32],
				DockEdge::Right => [0.0, 0.0, W.width().max(0) as f32, Extent],
			})
		};
	}

	let mut RightFx = GlassEffects::default();
	if let Some((G, W)) = Right {
		let (BarEdge, GInner, GOuter, WOrigin, InnerRimIdx) = match Edge {
			DockEdge::Bottom => (BarLtrb[2], G.left as f32, G.right as f32, W.left as f32, 0usize),
			DockEdge::Right => (BarLtrb[3], G.top as f32, G.bottom as f32, W.top as f32, 1usize),
		};
		RightFx.rim_edges[InnerRimIdx] = ((GInner - BarEdge) / FadeDist).clamp(0.0, 1.0);
		let Span = (GOuter - GInner).max(1.0);
		let U = ((GOuter - BarEdge) / Span).clamp(0.0, 1.0);
		let Cut = BarEdge - RadiusPx.max(0.0).min(Span * 0.5) * U;
		RightFx.clip_rect = if BarEdge >= GOuter - 0.5 || Cut >= GOuter {
			Some([0.0; 4])
		} else if Cut <= GInner {
			None
		} else {
			let Start = (Cut - WOrigin).max(0.0);
			Some(match Edge {
				DockEdge::Bottom => [Start, 0.0, W.width().max(0) as f32, W.height().max(0) as f32],
				DockEdge::Right => [0.0, Start, W.width().max(0) as f32, W.height().max(0) as f32],
			})
		};
	}

	(LeftFx, MidFx, RightFx)

}

pub fn blur_under_weights(
	BarLtrb: [f32; 4],
	Alpha: f32,
	Left: Option<Rect>,
	Right: Option<Rect>,
	Edge: DockEdge,
) -> (f32, f32, f32) {

	let a = if Alpha.is_finite() { Alpha.clamp(0.0, 1.0) } else { 0.0 };
	if a <= 0.0 {
		return (0.0, 0.0, 0.0);
	}
	let OverlapFrac = |rect: Rect| -> f32 {
		let (BarMin, BarMax, IslMin, IslMax) = match Edge {
			DockEdge::Bottom => (BarLtrb[0], BarLtrb[2], rect.left as f32, rect.right as f32),
			DockEdge::Right => (BarLtrb[1], BarLtrb[3], rect.top as f32, rect.bottom as f32),
		};
		let Span = IslMax - IslMin;
		if !BarMin.is_finite() || !BarMax.is_finite() || Span <= 0.0 {
			return 0.0;
		}
		let Overlap = (BarMax.min(IslMax) - BarMin.max(IslMin)).max(0.0);
		(Overlap / Span).clamp(0.0, 1.0)
	};
	let Lw = Left.map_or(0.0, |R| OverlapFrac(R) * a);
	let Rw = Right.map_or(0.0, |R| OverlapFrac(R) * a);
	(Lw, a, Rw)

}

pub fn morph_rect(Start: Rect, End: Rect, StartRadius: f32, EndRadius: f32, T: f32) -> ([f32; 4], f32) {

	let E = ease_in_out_cubic(T);
	let Lerp = |a: f32, B: f32| a + (B - a) * E;
	let L = Lerp(Start.left as f32, End.left as f32);
	let Top = Lerp(Start.top as f32, End.top as f32);
	let R = Lerp(Start.right as f32, End.right as f32);
	let B = Lerp(Start.bottom as f32, End.bottom as f32);
	let Rad = Lerp(StartRadius, EndRadius).max(0.0);
	([L, Top, R, B], Rad)

}

#[inline]
fn smoothstep(a: f32, B: f32, X: f32) -> f32 {

	let U = ((X - a) / (B - a)).clamp(0.0, 1.0);
	U * U * (3.0 - 2.0 * U)

}

pub fn merge_bar_frame(Start: Rect, Band: Rect, StartRadius: f32, Edge: DockEdge, T: f32) -> ([f32; 4], f32, [f32; 4]) {

	let T = T.clamp(0.0, 1.0);
	let R0 = StartRadius.max(0.0);
	if T <= 0.0 {
		return ([Start.left as f32, Start.top as f32, Start.right as f32, Start.bottom as f32], R0, [1.0; 4]);
	}
	if T >= 1.0 {
		return ([Band.left as f32, Band.top as f32, Band.right as f32, Band.bottom as f32], 0.0, [0.0; 4]);
	}
	let E = ease_in_out_cubic(T);
	let VE = ease_in_out_cubic(((T - 0.12) / 0.80).clamp(0.0, 1.0));
	let Lerp = |a: f32, B: f32, U: f32| a + (B - a) * U;
	let Overshoot = R0.max(24.0) * 1.4;
	let ExitSpan = (Overshoot + R0.max(1.0)).max(1.0);
	let CrossRim = 1.0 - smoothstep(0.25, 0.92, T);

	match Edge {
		DockEdge::Bottom => {
			let RawL = Lerp(Start.left as f32, Band.left as f32 - Overshoot, E);
			let RawR = Lerp(Start.right as f32, Band.right as f32 + Overshoot, E);
			let L = RawL.clamp(Band.left as f32, Band.right as f32);
			let R = RawR.clamp(Band.left as f32, Band.right as f32);
			let Top = Lerp(Start.top as f32, Band.top as f32, VE).clamp(Band.top as f32, Band.bottom as f32);
			let Bottom = Lerp(Start.bottom as f32, Band.bottom as f32, VE).clamp(Band.top as f32, Band.bottom as f32);

			let LRem = ((RawL - (Band.left as f32 - Overshoot)) / ExitSpan).clamp(0.0, 1.0);
			let RRem = (((Band.right as f32 + Overshoot) - RawR) / ExitSpan).clamp(0.0, 1.0);
			let Radius = R0 * LRem.max(RRem);
			let Rim = [smoothstep(0.0, 1.0, LRem), CrossRim, smoothstep(0.0, 1.0, RRem), CrossRim];
			([L, Top, R, Bottom], Radius, Rim)
		}
		DockEdge::Right => {
			let RawT = Lerp(Start.top as f32, Band.top as f32 - Overshoot, E);
			let RawB = Lerp(Start.bottom as f32, Band.bottom as f32 + Overshoot, E);
			let Top = RawT.clamp(Band.top as f32, Band.bottom as f32);
			let Bottom = RawB.clamp(Band.top as f32, Band.bottom as f32);
			let L = Lerp(Start.left as f32, Band.left as f32, VE).clamp(Band.left as f32, Band.right as f32);
			let R = Lerp(Start.right as f32, Band.right as f32, VE).clamp(Band.left as f32, Band.right as f32);

			let TRem = ((RawT - (Band.top as f32 - Overshoot)) / ExitSpan).clamp(0.0, 1.0);
			let BRem = (((Band.bottom as f32 + Overshoot) - RawB) / ExitSpan).clamp(0.0, 1.0);
			let Radius = R0 * TRem.max(BRem);
			let Rim = [CrossRim, smoothstep(0.0, 1.0, TRem), CrossRim, smoothstep(0.0, 1.0, BRem)];
			([L, Top, R, Bottom], Radius, Rim)
		}
	}

}

pub fn unified_frame(Start: Rect, Pill: Rect, Radius: f32, T: f32) -> ([f32; 4], f32, [f32; 4]) {

	let R = Radius.max(0.0);
	let (Ltrb, Rad) = morph_rect(Start, Pill, R, R, T.clamp(0.0, 1.0));
	(Ltrb, Rad, [1.0; 4])

}

pub fn to_local_shape(ScreenLtrb: [f32; 4], Win: Rect) -> [f32; 4] {

	let X = (ScreenLtrb[0] - Win.left as f32).max(0.0);
	let Y = (ScreenLtrb[1] - Win.top as f32).max(0.0);
	let W = (ScreenLtrb[2] - ScreenLtrb[0]).max(0.0);
	let H = (ScreenLtrb[3] - ScreenLtrb[1]).max(0.0);
	[X, Y, W, H]

}

pub fn lowest_island(Hwnds: &[isize]) -> isize {

	let mut Lowest = 0isize;
	for &H in Hwnds {
		if H == 0 || !crate::window::exists(H) {
			continue;
		}
		if Lowest == 0 || island::is_above(Lowest, H) {
			Lowest = H;
		}
	}
	Lowest

}

pub fn glass_ready(Mon: u32) -> bool {

	let Hwnd = list().iter().find(|W| W.mon == Mon && W.kind == SurfaceKind::Glass).map(|W| W.hwnd);
	match Hwnd {
		Some(H) => matches!(crate::glass::state(H), GlassState::Running | GlassState::Failed(_)),
		None => false,
	}

}

#[inline]
fn premul_bgra(R: u8, G: u8, B: u8, a: u8) -> u32 {

	let Af = u32::from(a);
	let Pr = (u32::from(R) * Af + 127) / 255;
	let Pg = (u32::from(G) * Af + 127) / 255;
	let Pb = (u32::from(B) * Af + 127) / 255;
	(Af << 24) | (Pr << 16) | (Pg << 8) | Pb

}

#[inline]
fn lerp_u8(a: u8, B: u8, Num: usize, Den: usize) -> u8 {

	if Den == 0 {
		return a;
	}
	let a = i32::from(a);
	let B = i32::from(B);
	(a + ((B - a) * Num as i32) / Den as i32).clamp(0, 255) as u8

}

pub fn render_solid_pixels(Width: usize, Height: usize, Edge: DockEdge, Dark: bool) -> Vec<u32> {
	render_solid_pixels_themed(Width, Height, Edge, Dark, None)
}

pub fn move_monitor_pos(Mon: u32, Left: i32, Top: i32) {

	let Hwnd = {
		let mut Wins = list();
		let Some(W) = Wins.iter_mut().find(|W| W.mon == Mon) else { return };
		let Rw = W.spec.rect.width();
		let Rh = W.spec.rect.height();
		let Next = Rect::from_xywh(Left, Top, Rw, Rh);
		if W.spec.rect == Next {
			return;
		}
		W.spec.rect = Next;
		W.hwnd
	};
	let H = hwnd_of(Hwnd);
	unsafe {
		let _ = SetWindowPos(H, None, Left, Top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
	}

}

pub fn render_solid_pixels_themed(Width: usize, Height: usize, Edge: DockEdge, Dark: bool, SolidTheme: Option<(u32, u32)>) -> Vec<u32> {

	if Width == 0 || Height == 0 {
		return Vec::new();
	}
	if let Some((FillRgb, BorderRgb)) = SolidTheme {
		let Fill = premul_bgra(((FillRgb >> 16) & 0xFF) as u8, ((FillRgb >> 8) & 0xFF) as u8, (FillRgb & 0xFF) as u8, 255);
		let Border = premul_bgra(((BorderRgb >> 16) & 0xFF) as u8, ((BorderRgb >> 8) & 0xFF) as u8, (BorderRgb & 0xFF) as u8, 255);
		let mut Pixels = vec![Fill; Width * Height];
		match Edge {
			DockEdge::Bottom => Pixels[0..Width].fill(Border),
			DockEdge::Right => {
				for Y in 0..Height {
					Pixels[Y * Width] = Border;
				}
			}
		}
		return Pixels;
	}
	let (Start, End) = if Dark {
		((18, 19, 24, 255), (14, 15, 19, 255))
	} else {
		((243, 244, 247, 255), (236, 238, 242, 255))
	};
	let mut Pixels = vec![0u32; Width * Height];
	match Edge {
		DockEdge::Bottom => {
			let Den = Height.saturating_sub(1);
			for Y in 0..Height {
				let Px = premul_bgra(lerp_u8(Start.0, End.0, Y, Den), lerp_u8(Start.1, End.1, Y, Den), lerp_u8(Start.2, End.2, Y, Den), lerp_u8(Start.3, End.3, Y, Den));
				Pixels[Y * Width..(Y + 1) * Width].fill(Px);
			}
		}
		DockEdge::Right => {
			let Den = Width.saturating_sub(1);
			let mut RowColors = vec![0u32; Width];
			for (X, Slot) in RowColors.iter_mut().enumerate() {
				*Slot = premul_bgra(lerp_u8(Start.0, End.0, X, Den), lerp_u8(Start.1, End.1, X, Den), lerp_u8(Start.2, End.2, X, Den), lerp_u8(Start.3, End.3, X, Den));
			}
			for Y in 0..Height {
				Pixels[Y * Width..(Y + 1) * Width].copy_from_slice(&RowColors);
			}
		}
	}
	Pixels

}

type RightClickHandler = Box<dyn Fn(u32, i32, i32) + Send>;

static ON_RIGHT_CLICK: Mutex<Option<RightClickHandler>> = Mutex::new(None);

pub fn on_right_click(Handler: impl Fn(u32, i32, i32) + Send + 'static) {
	*ON_RIGHT_CLICK.lock().unwrap_or_else(|P| P.into_inner()) = Some(Box::new(Handler));
}

pub fn clear_right_click() {
	*ON_RIGHT_CLICK.lock().unwrap_or_else(|P| P.into_inner()) = None;
}

#[derive(Clone, Copy)]
struct Win {
	mon: u32,
	hwnd: isize,
	kind: SurfaceKind,
	spec: Spec,
}

static WINDOWS: Mutex<Vec<Win>> = Mutex::new(Vec::new());

static GLASS_REFUSED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn kind_for(Style: Style, UseGlass: bool, Refused: bool) -> SurfaceKind {
	if Refused { SurfaceKind::Layered } else { Style.surface_kind(UseGlass) }
}

fn glass_refused(Mon: u32) -> bool {
	GLASS_REFUSED.lock().is_ok_and(|R| R.contains(&Mon))
}

pub fn recover_after_wake() -> bool {

	let HadRefused = GLASS_REFUSED.lock().is_ok_and(|mut R| {
		let Any = !R.is_empty();
		R.clear();
		Any
	});
	let Failed: Vec<Win> = list()
		.iter()
		.copied()
		.filter(|W| W.kind == SurfaceKind::Glass && matches!(crate::glass::state(W.hwnd), GlassState::Failed(_) | GlassState::Off))
		.collect();
	let HadFailed = !Failed.is_empty();
	for W in Failed {
		destroy_win(W);
	}
	HadRefused || HadFailed

}

pub fn needs_wake_retry() -> bool {

	if GLASS_REFUSED.lock().is_ok_and(|R| !R.is_empty()) {
		return true;
	}
	list()
		.iter()
		.any(|W| W.kind == SurfaceKind::Glass && matches!(crate::glass::state(W.hwnd), GlassState::Failed(_) | GlassState::Off))

}

fn list() -> MutexGuard<'static, Vec<Win>> {
	WINDOWS.lock().unwrap_or_else(|P| P.into_inner())
}

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut _)
}

fn insert_after(BehindHwnd: isize) -> HWND {
	if BehindHwnd != 0 && crate::window::exists(BehindHwnd) {
		hwnd_of(BehindHwnd)
	} else {
		HWND_TOPMOST
	}
}

fn glass_options_for(Spec: Spec) -> GlassOptions {
	GlassOptions {
		dark: Spec.dark,
		radius_px: Some(Spec.radius_px.max(0.0)),
		cut_corners: true,
		shape: Some(Spec.shape),
		shadow: None,
		notch_ear: None,
	}
}

fn glass_effects_for(Spec: Spec) -> GlassEffects {
	GlassEffects {
		rim_edges: Spec.rim_edges,
		clip_rect: None,
		opacity: Spec.alpha,
		acrylic: if Spec.style == Style::Blur { 1.0 } else { 0.0 },
		..GlassEffects::default()
	}
}

fn destroy_win(W: Win) {

	let H = hwnd_of(W.hwnd);
	let _ = unsafe { ShowWindow(H, SW_HIDE) };
	if W.kind == SurfaceKind::Glass {
		crate::glass::detach(W.hwnd);
	}
	let _ = unsafe { DestroyWindow(H) };
	list().retain(|X| X.hwnd != W.hwnd);

}

pub fn sync(Want: &[Spec]) {

	let Have: Vec<Win> = list().clone();

	let mut Keep = Vec::new();
	for W in Have {
		let Still = Want.iter().find(|s| s.mon == W.mon);
		let GlassFailed = W.kind == SurfaceKind::Glass && matches!(crate::glass::state(W.hwnd), GlassState::Failed(_));
		if GlassFailed && !glass_refused(W.mon) {
			log::warn!("dock: the glass bar was refused on monitor {}; a plain bar is drawn there until the Dock starts again", W.mon);
			if let Ok(mut R) = GLASS_REFUSED.lock() {
				R.push(W.mon);
			}
		}
		let SameKind = Still.is_some_and(|s| kind_for(s.style, s.use_glass, glass_refused(s.mon)) == W.kind);
		if SameKind && !GlassFailed && crate::window::exists(W.hwnd) {
			Keep.push(W);
		} else {
			destroy_win(W);
		}
	}

	for &Spec in Want {
		if Spec.rect.width() <= 0 || Spec.rect.height() <= 0 {
			continue;
		}
		if let Some(Existing) = Keep.iter().find(|W| W.mon == Spec.mon).copied() {
			update_existing(Existing, Spec);
		} else if let Some(Win) = create(Spec) {
			list().push(Win);
		}
	}
	let Bands: Vec<isize> = list().iter().map(|W| W.hwnd).collect();
	for Band in Bands {
		super::corners::stay_above(Band);
	}

}

pub fn clear() {
	sync(&[]);
}

fn update_existing(Existing: Win, Spec: Spec) {

	let H = hwnd_of(Existing.hwnd);
	let RectChanged = Existing.spec.rect != Spec.rect;
	let ZChanged = Existing.spec.behind_hwnd != Spec.behind_hwnd
		|| (Spec.behind_hwnd != 0 && island::is_above(Existing.hwnd, Spec.behind_hwnd));

	match Existing.kind {
		SurfaceKind::Glass => {
			if RectChanged || ZChanged {
				let After = ZChanged.then(|| insert_after(Spec.behind_hwnd));
				let mut Flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
				if !RectChanged {
					Flags |= SWP_NOMOVE | SWP_NOSIZE;
				}
				if !ZChanged {
					Flags |= SWP_NOZORDER;
				}
				unsafe {
					let _ = SetWindowPos(H, After, Spec.rect.left, Spec.rect.top, Spec.rect.width(), Spec.rect.height(), Flags);
				}
			}
			let OptsChanged = Existing.spec.dark != Spec.dark
				|| Existing.spec.style != Spec.style
				|| Existing.spec.shape != Spec.shape
				|| (Existing.spec.radius_px - Spec.radius_px).abs() > 0.05;
			let RimChanged = Existing.spec.rim_edges.iter().zip(Spec.rim_edges).any(|(a, B)| (a - B).abs() > 0.004);
			let AlphaChanged = (Existing.spec.alpha - Spec.alpha).abs() > 0.004;
			if RimChanged || AlphaChanged || Existing.spec.style != Spec.style {
				crate::glass::set_effects(Existing.hwnd, glass_effects_for(Spec));
			}
			if OptsChanged || RectChanged {
				crate::glass::set_options(Existing.hwnd, glass_options_for(Spec));
			}
		}
		SurfaceKind::Layered => {
			let ContentChanged = RectChanged
				|| Existing.spec.edge != Spec.edge
				|| Existing.spec.style != Spec.style
				|| Existing.spec.dark != Spec.dark
				|| Existing.spec.solid_theme != Spec.solid_theme;
			let AlphaChanged = (Existing.spec.alpha - Spec.alpha).abs() > 0.002;
			let ShapeChanged = Existing.spec.shape != Spec.shape || (Existing.spec.radius_px - Spec.radius_px).abs() > 0.05;
			if ContentChanged {
				paint_layered_full(H, Spec);
			} else if AlphaChanged {
				update_layered_alpha(H, Spec.alpha);
			}
			if ShapeChanged || RectChanged {
				apply_shape_region(H, Spec);
			}
			if ZChanged || ContentChanged {
				let After = insert_after(Spec.behind_hwnd);
				unsafe {
					let _ = SetWindowPos(H, Some(After), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
				}
			}
		}
	}

	if let Some(W) = list().iter_mut().find(|W| W.hwnd == Existing.hwnd) {
		W.spec = Spec;
	}

}

fn create(Spec: Spec) -> Option<Win> {
	match kind_for(Spec.style, Spec.use_glass, glass_refused(Spec.mon)) {
		SurfaceKind::Glass => create_glass(Spec).or_else(|| create_layered(Spec)),
		SurfaceKind::Layered => create_layered(Spec),
	}
}

fn register_class(Once: &Once, Name: PCWSTR) -> Option<windows::Win32::Foundation::HMODULE> {
	unsafe {
		let Hinst = GetModuleHandleW(None).ok()?;
		Once.call_once(|| {
			let Wc = WNDCLASSEXW {
				cbSize: size_of::<WNDCLASSEXW>() as u32,
				lpfnWndProc: Some(layered_proc),
				hInstance: Hinst.into(),
				lpszClassName: Name,
				hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
				hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
				..Default::default()
			};
			RegisterClassExW(&Wc);
		});
		Some(Hinst)
	}
}

fn configure_dwm(H: HWND) {
	unsafe {
		let Set = |Attr, Value: u32| {
			let _ = DwmSetWindowAttribute(H, Attr, &Value as *const u32 as *const _, size_of::<u32>() as u32);
		};
		Set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
		Set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
		Set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0 as u32);
		crate::desktop_peek::track(H);
	}
}

fn create_glass(Spec: Spec) -> Option<Win> {

	static CLASS_ONCE: Once = Once::new();
	let Hinst = register_class(&CLASS_ONCE, CLASS_GLASS)?;
	let R = Spec.rect;
	unsafe {
		let Ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
		let H = CreateWindowExW(Ex, CLASS_GLASS, w!(""), WS_POPUP, R.left, R.top, R.width(), R.height(), None, None, Some(Hinst.into()), None).ok()?;
		configure_dwm(H);
		let Hwnd = H.0 as isize;
		let After = insert_after(Spec.behind_hwnd);
		let _ = SetWindowPos(H, Some(After), R.left, R.top, R.width(), R.height(), SWP_NOACTIVATE | SWP_NOOWNERZORDER);
		let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
		let _ = SetWindowPos(H, Some(After), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
		if !crate::glass::attach_with(Hwnd, glass_options_for(Spec)) {
			let _ = DestroyWindow(H);
			return None;
		}
		crate::glass::set_effects(Hwnd, glass_effects_for(Spec));
		Some(Win { mon: Spec.mon, hwnd: Hwnd, kind: SurfaceKind::Glass, spec: Spec })
	}

}

fn create_layered(Spec: Spec) -> Option<Win> {

	static CLASS_ONCE: Once = Once::new();
	let Hinst = register_class(&CLASS_ONCE, CLASS_LAYERED)?;
	let R = Spec.rect;
	unsafe {
		let Ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
		let H = CreateWindowExW(Ex, CLASS_LAYERED, w!(""), WS_POPUP, R.left, R.top, R.width(), R.height(), None, None, Some(Hinst.into()), None).ok()?;
		configure_dwm(H);
		paint_layered_full(H, Spec);
		apply_shape_region(H, Spec);
		let After = insert_after(Spec.behind_hwnd);
		let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
		let _ = SetWindowPos(H, Some(After), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
		Some(Win { mon: Spec.mon, hwnd: H.0 as isize, kind: SurfaceKind::Layered, spec: Spec })
	}

}

fn apply_shape_region(H: HWND, Spec: Spec) {

	let W = Spec.rect.width().max(0) as f32;
	let Ht = Spec.rect.height().max(0) as f32;
	let Full = Spec.radius_px < 0.5
		&& Spec.shape[0] <= 0.5
		&& Spec.shape[1] <= 0.5
		&& Spec.shape[2] >= W - 0.5
		&& Spec.shape[3] >= Ht - 0.5;
	unsafe {
		if Full {
			let _ = SetWindowRgn(H, None, false);
			return;
		}
		let X0 = Spec.shape[0].round() as i32;
		let Y0 = Spec.shape[1].round() as i32;
		let X1 = (Spec.shape[0] + Spec.shape[2]).round() as i32;
		let Y1 = (Spec.shape[1] + Spec.shape[3]).round() as i32;
		let D = (Spec.radius_px.max(0.0) * 2.0).round() as i32;
		let Hrgn = if D > 1 {
			CreateRoundRectRgn(X0, Y0, X1 + 1, Y1 + 1, D, D)
		} else {
			CreateRectRgn(X0, Y0, X1, Y1)
		};
		if !Hrgn.is_invalid() && SetWindowRgn(H, Some(Hrgn), false) == 0 {
			let _ = DeleteObject(HGDIOBJ(Hrgn.0));
		}
	}

}

fn alpha_byte(Alpha: f32) -> u8 {
	(Alpha.clamp(0.0, 1.0) * 255.0).round().clamp(0.0, 255.0) as u8
}

fn update_layered_alpha(H: HWND, Alpha: f32) {

	let Blend = BLENDFUNCTION {
		BlendOp: AC_SRC_OVER as u8,
		BlendFlags: 0,
		SourceConstantAlpha: alpha_byte(Alpha),
		AlphaFormat: AC_SRC_ALPHA as u8,
	};
	unsafe {
		let _ = UpdateLayeredWindow(H, None, None, None, None, None, COLORREF(0), Some(&Blend), ULW_ALPHA);
	}

}

fn paint_layered_full(H: HWND, Spec: Spec) {

	let W = Spec.rect.width().max(1) as usize;
	let Ht = Spec.rect.height().max(1) as usize;
	let Pixels = render_solid_pixels_themed(W, Ht, Spec.edge, Spec.dark, Spec.solid_theme);
	if Pixels.is_empty() {
		return;
	}
	unsafe {
		let MemDc = CreateCompatibleDC(None);
		if MemDc.is_invalid() {
			return;
		}
		let Bmi = BITMAPINFO {
			bmiHeader: BITMAPINFOHEADER {
				biSize: size_of::<BITMAPINFOHEADER>() as u32,
				biWidth: W as i32,
				biHeight: -(Ht as i32),
				biPlanes: 1,
				biBitCount: 32,
				biCompression: BI_RGB.0,
				..Default::default()
			},
			..Default::default()
		};
		let mut Bits: *mut c_void = std::ptr::null_mut();
		if let Ok(Hbmp) = CreateDIBSection(Some(MemDc), &Bmi, DIB_RGB_COLORS, &mut Bits, None, 0) {
			if !Bits.is_null() {
				std::ptr::copy_nonoverlapping(Pixels.as_ptr(), Bits.cast::<u32>(), Pixels.len());
				let Old = SelectObject(MemDc, HGDIOBJ(Hbmp.0));
				let PtDst = POINT { x: Spec.rect.left, y: Spec.rect.top };
				let Size = SIZE { cx: W as i32, cy: Ht as i32 };
				let PtSrc = POINT { x: 0, y: 0 };
				let Blend = BLENDFUNCTION {
					BlendOp: AC_SRC_OVER as u8,
					BlendFlags: 0,
					SourceConstantAlpha: alpha_byte(Spec.alpha),
					AlphaFormat: AC_SRC_ALPHA as u8,
				};
				let _ = UpdateLayeredWindow(H, None, Some(&PtDst), Some(&Size), Some(MemDc), Some(&PtSrc), COLORREF(0), Some(&Blend), ULW_ALPHA);
				let _ = SelectObject(MemDc, Old);
			}
			let _ = DeleteObject(HGDIOBJ(Hbmp.0));
		}
		let _ = DeleteDC(MemDc);
	}

}

fn dispatch_right_click(Hwnd: HWND) {

	let Key = Hwnd.0 as isize;
	let Mon = list().iter().find(|W| W.hwnd == Key).map(|W| W.mon);
	let Some(Mon) = Mon else { return };
	let mut Pt = POINT::default();
	if unsafe { GetCursorPos(&mut Pt) }.is_err() {
		return;
	}
	if let Some(Handler) = ON_RIGHT_CLICK.lock().unwrap_or_else(|P| P.into_inner()).as_ref() {
		Handler(Mon, Pt.x, Pt.y);
	}

}

unsafe extern "system" fn layered_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	match Msg {
		WM_MOUSEACTIVATE => return LRESULT(3isize),
		WM_RBUTTONUP => {
			dispatch_right_click(Hwnd);
			return LRESULT(0);
		}
		WM_ERASEBKGND => return LRESULT(1),
		WM_NCDESTROY => list().retain(|W| W.hwnd != Hwnd.0 as isize),
		_ => {}
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

}

#[cfg(test)]
mod tests {
	use super::*;

	const MON: Rect = Rect::new(0, 0, 2560, 1440);

	#[test]
	fn a_monitor_whose_glass_was_refused_gets_the_plain_bar() {

		assert_eq!(kind_for(Style::MergeBar, true, false), SurfaceKind::Glass);
		assert_eq!(kind_for(Style::Blur, true, false), SurfaceKind::Glass);
		assert_eq!(kind_for(Style::MergeBar, true, true), SurfaceKind::Layered);
		assert_eq!(kind_for(Style::Blur, true, true), SurfaceKind::Layered);
		assert_eq!(kind_for(Style::Solid, true, false), SurfaceKind::Layered);
		assert_eq!(kind_for(Style::MergeBar, false, false), SurfaceKind::Layered);

	}

	#[test]
	fn wake_recovery_clears_refused_monitors_and_reports_pending_retry() {

		let _ = recover_after_wake();
		assert!(!needs_wake_retry());
		if let Ok(mut R) = GLASS_REFUSED.lock() {
			R.push(99);
		}
		assert!(glass_refused(99));
		assert!(needs_wake_retry());
		assert!(recover_after_wake());
		assert!(!glass_refused(99));
		assert!(!needs_wake_retry());
		assert!(!recover_after_wake());

	}

	#[test]
	fn wanted_requires_reserve_visible_and_maximized() {

		assert!(wanted(true, false, false, true, false, false));
		assert!(wanted_unified(false, false));
		assert!(!wanted_unified(true, false));
		assert!(!wanted_unified(false, true));
		assert!(!wanted_unified(true, true));
		assert!(!wanted(false, false, false, true, false, false));
		assert!(!wanted(true, true, false, true, false, false));
		assert!(!wanted(true, false, true, true, false, false));
		assert!(!wanted(true, false, false, false, false, false));
		assert!(wanted(true, false, false, false, true, false));
		assert!(!wanted(false, false, false, false, true, false));
		assert!(!wanted(true, true, false, false, true, false));
		assert!(!wanted(true, false, true, false, true, false));
		assert!(!wanted(true, false, false, false, false, true));
		assert!(!wanted(true, false, false, false, true, true));
		assert!(wanted(true, false, false, true, false, true));
		assert!(wanted(true, false, false, true, true, true));
		assert!(!wanted(false, false, false, true, false, true));
		assert!(!wanted(true, true, false, true, true, true));
		assert!(!wanted(true, false, true, true, true, true));

	}

	#[test]
	fn progressive_wipe_clips_islands_pixel_by_pixel_as_bar_sweeps() {

		let Lw = Rect::new(10, 1380, 310, 1440);
		let Mw = Rect::new(900, 1380, 1660, 1440);
		let Rw = Rect::new(2250, 1380, 2550, 1440);

		let (Lc, Mc, Rc) = progressive_wipe_clips(true, [500.0, 1380.0, 2000.0, 1440.0], Some(Lw), Some(Mw), Some(Rw), DockEdge::Bottom);
		assert_eq!(Lc, None);
		assert_eq!(Mc, Some([0.0; 4]));
		assert_eq!(Rc, None);

		let (Lc, _, Rc) = progressive_wipe_clips(true, [210.0, 1380.0, 2350.0, 1440.0], Some(Lw), Some(Mw), Some(Rw), DockEdge::Bottom);
		assert_eq!(Lc, Some([0.0, 0.0, 200.0, 60.0]));
		assert_eq!(Rc, Some([100.0, 0.0, 300.0, 60.0]));

		let (Lc, _, Rc) = progressive_wipe_clips(true, [0.0, 1380.0, 2560.0, 1440.0], Some(Lw), Some(Mw), Some(Rw), DockEdge::Bottom);
		assert_eq!(Lc, Some([0.0; 4]));
		assert_eq!(Rc, Some([0.0; 4]));

	}

	#[test]
	fn a_themed_solid_bar_is_the_theme_fill_with_a_hairline_on_its_inner_edge() {

		let (Fill, Border) = (0x202020, 0x404040);
		let Px = render_solid_pixels_themed(8, 4, DockEdge::Bottom, true, Some((Fill, Border)));
		assert!(Px[..8].iter().all(|&p| p == premul_bgra(0x40, 0x40, 0x40, 255)), "the top row is the border");
		assert!(Px[8..].iter().all(|&p| p == premul_bgra(0x20, 0x20, 0x20, 255)), "the rest is the fill");
		let Px = render_solid_pixels_themed(8, 4, DockEdge::Right, true, Some((Fill, Border)));
		assert!((0..4).all(|y| Px[y * 8] == premul_bgra(0x40, 0x40, 0x40, 255) && Px[y * 8 + 1] == premul_bgra(0x20, 0x20, 0x20, 255)));
		assert_eq!(render_solid_pixels_themed(8, 4, DockEdge::Bottom, true, None), render_solid_pixels(8, 4, DockEdge::Bottom, true));

	}

	#[test]
	fn solid_pixels_are_valid_premultiplied_bgra() {
		for Edge in [DockEdge::Bottom, DockEdge::Right] {
			for Dark in [true, false] {
				let Pixels = render_solid_pixels(16, 12, Edge, Dark);
				assert_eq!(Pixels.len(), 16 * 12);
				let ExpectedStart = if Dark { premul_bgra(18, 19, 24, 255) } else { premul_bgra(243, 244, 247, 255) };
				match Edge {
					DockEdge::Bottom => assert!(Pixels[..16].iter().all(|&P| P == ExpectedStart)),
					DockEdge::Right => assert!((0..12).all(|y| Pixels[y * 16] == ExpectedStart)),
				}
				for &P in &Pixels {
					let a = (P >> 24) & 0xff;
					let R = (P >> 16) & 0xff;
					let G = (P >> 8) & 0xff;
					let B = P & 0xff;
					assert!(R <= a && G <= a && B <= a);
				}
			}
		}
	}

	#[test]
	fn pill_wipe_dissolves_facing_inner_rims_and_clips_at_exact_outer_edges() {

		let Lg = Rect::new(12, 1388, 312, 1436);
		let Lw = Rect::new(8, 1384, 316, 1440);
		let Mw = Rect::new(896, 1360, 1664, 1440);
		let Rg = Rect::new(2248, 1388, 2548, 1436);
		let Rw = Rect::new(2244, 1384, 2552, 1440);

		let (L, M, R) = pill_wipe_effects(true, [900.0, 1364.0, 1660.0, 1436.0], 24.0, Some((Lg, Lw)), Some(Mw), Some((Rg, Rw)), DockEdge::Bottom);
		assert_eq!(M.clip_rect, Some([0.0; 4]));
		assert_eq!(L.rim_edges, [1.0; 4]);
		assert_eq!(L.clip_rect, None);
		assert_eq!(R.rim_edges, [1.0; 4]);
		assert_eq!(R.clip_rect, None);

		let (L, _, R) = pill_wipe_effects(true, [336.0, 1364.0, 2224.0, 1436.0], 24.0, Some((Lg, Lw)), Some(Mw), Some((Rg, Rw)), DockEdge::Bottom);
		assert!((L.rim_edges[2] - 0.5).abs() < 0.01);
		assert_eq!(L.rim_edges[0], 1.0);
		assert!((R.rim_edges[0] - 0.5).abs() < 0.01);
		assert_eq!(R.rim_edges[2], 1.0);
		assert_eq!(L.clip_rect, None);
		assert_eq!(R.clip_rect, None);

		let (L, _, R) = pill_wipe_effects(true, [162.0, 1364.0, 2398.0, 1436.0], 24.0, Some((Lg, Lw)), Some(Mw), Some((Rg, Rw)), DockEdge::Bottom);
		assert_eq!(L.rim_edges[2], 0.0);
		assert_eq!(R.rim_edges[0], 0.0);
		assert!(L.clip_rect.is_some_and(|c| c[2] > 0.0 && c[2] < Lw.width() as f32));
		assert!(R.clip_rect.is_some_and(|c| c[0] > 0.0 && c[0] < Rw.width() as f32));

		let (L, _, R) = pill_wipe_effects(true, [12.0, 1364.0, 2548.0, 1436.0], 24.0, Some((Lg, Lw)), Some(Mw), Some((Rg, Rw)), DockEdge::Bottom);
		assert_eq!(L.clip_rect, Some([0.0; 4]));
		assert_eq!(R.clip_rect, Some([0.0; 4]));

	}

	#[test]
	fn merge_bar_frame_starts_as_bordered_middle_and_ends_gapless_borderless() {

		let Band = Rect::new(0, 1360, 2560, 1440);
		let Mid = Rect::new(900, 1364, 1660, 1436);

		let (Rect0, Rad0, Rim0) = merge_bar_frame(Mid, Band, 24.0, DockEdge::Bottom, 0.0);
		assert_eq!(Rect0, [900.0, 1364.0, 1660.0, 1436.0]);
		assert!((Rad0 - 24.0).abs() < 0.01);
		assert_eq!(Rim0, [1.0; 4]);

		let (RectMid, RadMid, RimMid) = merge_bar_frame(Mid, Band, 24.0, DockEdge::Bottom, 0.5);
		assert!(RectMid[0] < 900.0 && RectMid[2] > 1660.0);
		assert!((RadMid - 24.0).abs() < 0.01);
		assert_eq!(RimMid[0], 1.0);
		assert_eq!(RimMid[2], 1.0);
		assert!(RimMid[1] > 0.0 && RimMid[1] < 1.0);

		let (Rect1, Rad1, Rim1) = merge_bar_frame(Mid, Band, 24.0, DockEdge::Bottom, 1.0);
		assert_eq!(Rect1, [0.0, 1360.0, 2560.0, 1440.0]);
		assert_eq!(Rad1, 0.0);
		assert_eq!(Rim1, [0.0; 4]);

		let Rband = Rect::new(2480, 0, 2560, 1440);
		let Rmid = Rect::new(2484, 500, 2556, 940);
		let (Rr1, Rrad1, Rrim1) = merge_bar_frame(Rmid, Rband, 24.0, DockEdge::Right, 1.0);
		assert_eq!(Rr1, [2480.0, 0.0, 2560.0, 1440.0]);
		assert_eq!(Rrad1, 0.0);
		assert_eq!(Rrim1, [0.0; 4]);

	}

	#[test]
	fn unified_frame_starts_at_the_middle_island_and_ends_as_one_bordered_pill() {

		let Mid = Rect::new(900, 1364, 1660, 1436);
		let Pill = Rect::new(12, 1364, 2548, 1436);

		let (Rect0, Rad0, Rim0) = unified_frame(Mid, Pill, 24.0, 0.0);
		assert_eq!(Rect0, [900.0, 1364.0, 1660.0, 1436.0]);
		assert!((Rad0 - 24.0).abs() < 0.01);
		assert_eq!(Rim0, [1.0; 4]);

		let (RectMid, RadMid, RimMid) = unified_frame(Mid, Pill, 24.0, 0.5);
		assert!(RectMid[0] < 900.0 && RectMid[0] > 12.0);
		assert!(RectMid[2] > 1660.0 && RectMid[2] < 2548.0);
		assert_eq!((RectMid[1], RectMid[3]), (1364.0, 1436.0), "its height never changes");
		assert!((RadMid - 24.0).abs() < 0.01);
		assert_eq!(RimMid, [1.0; 4]);

		let (Rect1, Rad1, Rim1) = unified_frame(Mid, Pill, 24.0, 1.0);
		assert_eq!(Rect1, [12.0, 1364.0, 2548.0, 1436.0]);
		assert_eq!(Rad1, 24.0);
		assert_eq!(Rim1, [1.0; 4]);

	}

	#[test]
	fn the_unified_pill_is_the_bounding_box_of_the_islands() {

		let L = Rect::new(10, 1392, 310, 1440);
		let M = Rect::new(900, 1368, 1660, 1440);
		let R = Rect::new(2250, 1392, 2550, 1440);
		assert_eq!(union_rects(&[L, M, R]), Some(Rect::new(10, 1368, 2550, 1440)));
		assert_eq!(union_rects(&[L]), Some(L));
		assert_eq!(union_rects(&[]), None);
		assert_eq!(union_rects(&[L, Rect::new(500, 1400, 500, 1440), R]), Some(Rect::new(10, 1392, 2550, 1440)));
		let Tall = Rect::new(2250, 1368, 2550, 1440);
		assert_eq!(union_rects(&[L, M, Tall]), Some(Rect::new(10, 1368, 2550, 1440)));

	}

	#[test]
	fn band_rect_handles_bottom_and_right_edges() {

		assert_eq!(band_rect(MON, Rect::new(0, 0, 2560, 1380), DockEdge::Bottom, 80), Rect::new(0, 1380, 2560, 1440));
		assert_eq!(band_rect(MON, Rect::new(0, 0, 2480, 1440), DockEdge::Right, 60), Rect::new(2480, 0, 2560, 1440));

	}

	#[test]
	fn blur_under_weights_tracks_alpha_for_middle_and_sweep_overlap_for_sides() {

		let Lg = Rect::new(12, 1388, 312, 1436);
		let Rg = Rect::new(2248, 1388, 2548, 1436);

		assert_eq!(blur_under_weights([0.0, 1360.0, 2560.0, 1440.0], 0.0, Some(Lg), Some(Rg), DockEdge::Bottom), (0.0, 0.0, 0.0));

		let (Lw, Mw, Rw) = blur_under_weights([900.0, 1364.0, 1660.0, 1436.0], 0.75, Some(Lg), Some(Rg), DockEdge::Bottom);
		assert_eq!(Lw, 0.0);
		assert!((Mw - 0.75).abs() < 1e-6);
		assert_eq!(Rw, 0.0);

		let (Lw, Mw, Rw) = blur_under_weights([162.0, 1364.0, 2323.0, 1436.0], 0.8, Some(Lg), Some(Rg), DockEdge::Bottom);
		assert!((Lw - 0.4).abs() < 1e-5);
		assert!((Mw - 0.8).abs() < 1e-5);
		assert!((Rw - 0.2).abs() < 1e-5);

		assert_eq!(blur_under_weights([0.0, 1360.0, 2560.0, 1440.0], 1.0, Some(Lg), Some(Rg), DockEdge::Bottom), (1.0, 1.0, 1.0));
		let (Lw, Mw, Rw) = blur_under_weights([0.0, 1360.0, 2560.0, 1440.0], 0.6, Some(Lg), Some(Rg), DockEdge::Bottom);
		assert!((Lw - 0.6).abs() < 1e-5);
		assert!((Mw - 0.6).abs() < 1e-5);
		assert!((Rw - 0.6).abs() < 1e-5);

	}

	#[test]
	fn blur_under_weights_supports_right_edge_and_monotonic_morph_sweep() {

		let Band = Rect::new(2480, 0, 2560, 1440);
		let TopIsl = Rect::new(2484, 20, 2556, 220);
		let MidIsl = Rect::new(2484, 520, 2556, 920);
		let BotIsl = Rect::new(2484, 1220, 2556, 1420);

		let (Tw, Mw, Bw) = blur_under_weights([2480.0, 120.0, 2560.0, 1370.0], 0.5, Some(TopIsl), Some(BotIsl), DockEdge::Right);
		assert!((Tw - 0.25).abs() < 1e-5);
		assert!((Mw - 0.5).abs() < 1e-5);
		assert!((Bw - 0.375).abs() < 1e-5);

		let mut Prev = (0.0f32, 0.0f32, 0.0f32);
		for Step in 0..=100 {
			let T = Step as f32 / 100.0;
			let (Bar, _) = morph_rect(MidIsl, Band, 24.0, 0.0, T);
			let Alpha = smoothstep(0.0, 0.35, T);
			let Cur = blur_under_weights(Bar, Alpha, Some(TopIsl), Some(BotIsl), DockEdge::Right);
			assert!(Cur.0 >= Prev.0 - 1e-6 && Cur.0 <= Cur.1 + 1e-6 && Cur.0 <= 1.0);
			assert!(Cur.1 >= Prev.1 - 1e-6 && Cur.1 <= 1.0);
			assert!(Cur.2 >= Prev.2 - 1e-6 && Cur.2 <= Cur.1 + 1e-6 && Cur.2 <= 1.0);
			if Step == 0 {
				assert_eq!(Cur, (0.0, 0.0, 0.0));
			}
			if Step == 100 {
				assert_eq!(Cur, (1.0, 1.0, 1.0));
			}
			Prev = Cur;
		}

	}

	#[test]
	fn blur_under_weights_handles_missing_and_degenerate_inputs() {

		let Bar = [0.0, 1360.0, 2560.0, 1440.0];
		let Lg = Rect::new(12, 1388, 312, 1436);
		let Rg = Rect::new(2248, 1388, 2548, 1436);

		assert_eq!(blur_under_weights(Bar, 0.5, None, None, DockEdge::Bottom), (0.0, 0.5, 0.0));

		let Empty = Rect::new(100, 1380, 100, 1440);
		let Inverted = Rect::new(300, 1380, 100, 1440);
		assert_eq!(blur_under_weights(Bar, 1.0, Some(Empty), Some(Inverted), DockEdge::Bottom), (0.0, 1.0, 0.0));

		assert_eq!(blur_under_weights([100.0, 1360.0, 100.0, 1440.0], 1.0, Some(Lg), Some(Rg), DockEdge::Bottom), (0.0, 1.0, 0.0));
		assert_eq!(blur_under_weights([300.0, 1360.0, 50.0, 1440.0], 1.0, Some(Lg), Some(Rg), DockEdge::Bottom), (0.0, 1.0, 0.0));

		assert_eq!(blur_under_weights(Bar, -0.5, Some(Lg), Some(Rg), DockEdge::Bottom), (0.0, 0.0, 0.0));
		assert_eq!(blur_under_weights(Bar, 2.5, Some(Lg), Some(Rg), DockEdge::Bottom), (1.0, 1.0, 1.0));
		assert_eq!(blur_under_weights(Bar, f32::NAN, Some(Lg), Some(Rg), DockEdge::Bottom), (0.0, 0.0, 0.0));
		assert_eq!(blur_under_weights(Bar, f32::INFINITY, Some(Lg), Some(Rg), DockEdge::Bottom), (0.0, 0.0, 0.0));
		assert_eq!(blur_under_weights(Bar, f32::NEG_INFINITY, Some(Lg), Some(Rg), DockEdge::Bottom), (0.0, 0.0, 0.0));

		assert_eq!(blur_under_weights([f32::NAN, 1360.0, 2560.0, 1440.0], 0.8, Some(Lg), Some(Rg), DockEdge::Bottom), (0.0, 0.8, 0.0));
		assert_eq!(blur_under_weights([0.0, 1360.0, f32::INFINITY, 1440.0], 0.8, Some(Lg), Some(Rg), DockEdge::Bottom), (0.0, 0.8, 0.0));
		assert_eq!(blur_under_weights([2480.0, f32::NEG_INFINITY, 2560.0, 1440.0], 0.8, Some(Lg), Some(Rg), DockEdge::Right), (0.0, 0.8, 0.0));

	}
}
