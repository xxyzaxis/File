pub const ARG: &str = "--cursor-blur";

pub const MAX_COPIES: usize = 100;
pub const MAX_BOX: i32 = 1024;
pub const MAX_LENGTH: u8 = 150;
pub const MIN_LENGTH: u8 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
	pub opacity: u8,
	pub length: u8,
	pub min_speed: u8,
	pub hide: bool,
	pub hide_speed: u8,
	pub blur: bool,
	pub shake: bool,
}

impl Default for Params {
	fn default() -> Self {
		Params { opacity: 50, length: 25, min_speed: 29, hide: true, hide_speed: 30, blur: true, shake: false }
	}
}

impl Params {
	pub fn line(&self) -> String {
		format!(
			"opacity={} length={} minspeed={} hide={} hidespeed={} blur={} shake={}",
			self.opacity,
			self.length,
			self.min_speed,
			u8::from(self.hide),
			self.hide_speed,
			u8::from(self.blur),
			u8::from(self.shake)
		)
	}

	pub fn parse(Line: &str, Base: Params) -> Params {

		let mut P = Base;
		for Word in Line.split_whitespace() {
			let Some((Key, Value)) = Word.split_once('=') else { continue };
			let Ok(N) = Value.trim().parse::<u32>() else { continue };
			let N = N.min(255) as u8;
			match Key {
				"opacity" => P.opacity = N.min(100),
				"length" => P.length = N.clamp(MIN_LENGTH, MAX_LENGTH),
				"minspeed" => P.min_speed = N.min(200),
				"hide" => P.hide = N != 0,
				"hidespeed" => P.hide_speed = N.clamp(10, 120),
				"blur" => P.blur = N != 0,
				"shake" => P.shake = N != 0,
				_ => {}
			}
		}
		P

	}

	fn pack(self) -> u64 {
		u64::from(self.opacity)
			| (u64::from(self.length) << 8)
			| (u64::from(self.min_speed) << 16)
			| (u64::from(self.hide) << 24)
			| (u64::from(self.hide_speed) << 32)
			| (u64::from(self.blur) << 40)
			| (u64::from(self.shake) << 41)
	}

	fn unpack(V: u64) -> Params {
		Params {
			opacity: V as u8,
			length: (V >> 8) as u8,
			min_speed: (V >> 16) as u8,
			hide: (V >> 24) & 1 != 0,
			hide_speed: (V >> 32) as u8,
			blur: (V >> 40) & 1 != 0,
			shake: (V >> 41) & 1 != 0,
		}
	}
}

pub fn threshold_px_per_s(CmPerS: f32, Dpi: u32) -> f32 {
	CmPerS / 2.54 * Dpi.max(1) as f32
}

pub struct Trail {
	pts: Vec<(f32, f32)>,
	ages: Vec<f32>,
	fade: f32,
	since: f32,
	speed: f32,
}

impl Default for Trail {
	fn default() -> Self {
		Trail { pts: Vec::with_capacity(512usize + 1), ages: Vec::with_capacity(512usize + 1), fade: 0.0, since: 0.0, speed: 0.0 }
	}
}

impl Trail {
	pub fn reset(&mut self) {

		self.pts.clear();
		self.ages.clear();
		self.fade = 0.0;
		self.since = 0.0;
		self.speed = 0.0;

	}

	pub fn step(&mut self, Pos: (i32, i32), Dt: f32, Threshold: f32, Length: u8) -> bool {

		let P = (Pos.0 as f32, Pos.1 as f32);
		self.since += Dt.max(0.0);
		let Fast = match self.pts.first() {
			Some(&(X, Y)) if (X, Y) != P => {
				let Speed = (P.0 - X).hypot(P.1 - Y) / self.since.max(0.001);
				self.since = 0.0;
				self.speed = Speed;
				Some(Speed > 0.0 && Speed >= Threshold)
			}
			Some(_) if self.since < 0.03f32 => None,
			Some(_) => Some(false),
			None => {
				self.since = 0.0;
				Some(false)
			}
		};
		let Window = f32::from(Length.clamp(MIN_LENGTH, MAX_LENGTH)) / 1000.0;
		for a in &mut self.ages {
			*a += Dt.max(0.0);
		}
		self.pts.insert(0, P);
		self.ages.insert(0, 0.0);
		let Keep = self.ages.iter().take_while(|&&a| a <= Window + 1e-4).count().min(512usize);
		self.pts.truncate(Keep);
		self.ages.truncate(Keep);
		match Fast {
			Some(true) => self.fade = 1.0,
			Some(false) => {
				self.fade = self.fade - Dt.max(0.0) / Window;
				if self.fade < 1e-3 {
					self.fade = 0.0;
				}
			}
			None => {}
		}
		self.visible()

	}

	pub fn visible(&self) -> bool {
		self.fade > 0.0 && self.arc() >= 1.0
	}

	pub fn still(&self) -> bool {
		matches!((self.pts.first(), self.pts.get(1)), (Some(a), Some(b)) if a == b)
	}

	pub fn fade(&self) -> f32 {
		self.fade
	}

	pub fn window_speed(&self) -> f32 {
		match self.ages.last() {
			Some(&Span) if Span >= 0.004 => self.arc() / Span,
			_ => 0.0,
		}
	}

	pub fn hide_wanted(&self, Hidden: bool, Threshold: f32) -> bool {

		if self.since > 0.03f32 {
			return false;
		}
		let V = self.window_speed();
		V > Threshold || (Hidden && V > Threshold * 0.5)

	}

	pub fn arc(&self) -> f32 {
		self.pts.windows(2).map(|W| (W[0].0 - W[1].0).hypot(W[0].1 - W[1].1)).sum()
	}

	pub fn copies(&self, Window: f32, Cover: f32, Peak: f32, Head: f32, Max: usize, Out: &mut Vec<Ghost>) {

		Out.clear();
		let Arc = self.arc();
		if Arc < 1.0 || Max == 0 || (Peak <= 0.0 && Head <= 0.0) || Window <= 0.0 {
			return;
		}
		let Step = (Arc / Max as f32).max(1.0);
		let Overlap = Cover / Step;
		for I in 1..self.pts.len() {
			let ((Ax, Ay), (Bx, By)) = (self.pts[I - 1], self.pts[I]);
			let (Aa, Ab) = (self.ages[I - 1], self.ages[I]);
			let D = (Bx - Ax).hypot(By - Ay);
			if D < 0.5 {
				continue;
			}
			let K = ((D / Step) as usize).max(1);
			for C in 0..K {
				if Out.len() >= 2 * Max {
					break;
				}
				let T = C as f32 / K as f32;
				let Age = (Aa + (Ab - Aa) * T) / Window;
				if Age >= 1.0 {
					continue;
				}
				let Target = (Peak * strength_at(Age)).max(Head * (1.0 - Age / HEAD_SPAN)).min(1.0);
				let a = if Overlap > 1.0 { 1.0 - (1.0 - Target).powf(1.0 / Overlap) } else { Target };
				if a * 255.0 < 0.5 {
					continue;
				}
				Out.push(Ghost { x: Ax + (Bx - Ax) * T, y: Ay + (By - Ay) * T, a });
			}
		}
		Out.reverse();

	}
}

pub const HEAD_STRENGTH: f32 = 0.95;
pub const HEAD_SPAN: f32 = 0.35;

pub fn strength_at(Age: f32) -> f32 {

	let a = Age.clamp(0.0, 1.0);
	1.0 - a * a

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ghost {
	pub x: f32,
	pub y: f32,
	pub a: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
	pub x: i32,
	pub y: i32,
	pub alpha: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxRect {
	pub left: i32,
	pub top: i32,
	pub w: i32,
	pub h: i32,
}

pub struct Shake {
	last: Option<(f32, f32)>,
	clock: f32,
	dir: [i8; 2],
	leg: [f32; 2],
	leg_start: [f32; 2],
	turns: [Vec<f32>; 2],
}

impl Default for Shake {
	fn default() -> Self {
		Shake { last: None, clock: 0.0, dir: [0; 2], leg: [0.0; 2], leg_start: [0.0; 2], turns: [Vec::with_capacity(16), Vec::with_capacity(16)] }
	}
}

impl Shake {
	const WINDOW: f32 = 1.2;
	const LEG_TIME: f32 = 0.3;
	const TURNS: usize = 6;

	pub fn reset(&mut self) {

		self.last = None;
		self.dir = [0; 2];
		self.leg = [0.0; 2];
		self.turns.iter_mut().for_each(Vec::clear);

	}

	pub fn step(&mut self, Pos: (i32, i32), Dt: f32, Dpi: u32) -> bool {

		self.clock += Dt.max(0.0);
		let P = (Pos.0 as f32, Pos.1 as f32);
		let MinLeg = 80.0 * Dpi.max(1) as f32 / 96.0;
		if let Some(L) = self.last {
			let D = [P.0 - L.0, P.1 - L.1];
			for a in 0..2 {
				if D[a].abs() < 0.5 {
					continue;
				}
				let Way: i8 = if D[a] > 0.0 { 1 } else { -1 };
				if self.dir[a] == Way {
					self.leg[a] += D[a].abs();
				} else {
					if self.dir[a] != 0 && self.leg[a] >= MinLeg && self.clock - self.leg_start[a] <= Self::LEG_TIME {
						self.turns[a].push(self.clock);
					}
					self.dir[a] = Way;
					self.leg[a] = D[a].abs();
					self.leg_start[a] = self.clock;
				}
			}
		}
		self.last = Some(P);
		let Since = self.clock - Self::WINDOW;
		for T in &mut self.turns {
			T.retain(|&At| At >= Since);
		}
		self.turns.iter().any(|T| T.len() >= Self::TURNS)

	}
}

pub const SHAKE_SCALE: f32 = 3.5;

pub struct Grow {
	scale: f32,
	speed: f32,
	target: f32,
	calm: f32,
}

impl Default for Grow {
	fn default() -> Self {
		Grow { scale: 1.0, speed: 0.0, target: 1.0, calm: 0.0 }
	}
}

impl Grow {
	const HOLD: f32 = 0.35;
	const STIFF: f32 = 260.0;
	const DAMP: f32 = 19.3;

	pub fn step(&mut self, Dt: f32, Shaking: bool) -> f32 {

		let Dt = Dt.clamp(0.0, 0.1);
		if Shaking {
			self.calm = 0.0;
			self.target = SHAKE_SCALE;
		} else {
			self.calm += Dt;
			if self.calm > Self::HOLD {
				self.target = 1.0;
			}
		}
		let N = (Dt / 0.004).ceil().max(1.0) as usize;
		let H = Dt / N as f32;
		for _ in 0..N {
			let Pull = Self::STIFF * (self.target - self.scale) - Self::DAMP * self.speed;
			self.speed += Pull * H;
			self.scale += self.speed * H;
		}
		if self.target == 1.0 && (self.scale - 1.0).abs() < 0.003 && self.speed.abs() < 0.05 {
			self.scale = 1.0;
			self.speed = 0.0;
		}
		self.scale

	}

	pub fn active(&self) -> bool {
		self.target > 1.0 || self.scale != 1.0 || self.speed != 0.0
	}
}

pub fn picture_factor(LoadedW: i32, OwnW: i32) -> f32 {
	LoadedW as f32 / OwnW.max(1) as f32
}

pub fn resample(Src: &CursorImage, F: f32, Out: &mut CursorImage) {

	let F = F.max(0.01);
	let (W, H) = (((Src.w as f32 * F).round() as usize).max(1), ((Src.h as f32 * F).round() as usize).max(1));
	Out.w = W;
	Out.h = H;
	Out.hot_x = (Src.hot_x as f32 * F).round() as i32;
	Out.hot_y = (Src.hot_y as f32 * F).round() as i32;
	Out.px.clear();
	Out.px.resize(W * H, 0);
	if Src.w == 0 || Src.h == 0 {
		return;
	}
	let At = |I: f32, N: usize| {
		let V = ((I + 0.5) / F - 0.5).clamp(0.0, (N - 1) as f32);
		let I0 = V.floor() as usize;
		(I0, (I0 + 1).min(N - 1), V - I0 as f32)
	};
	let Mix = |a: u32, B: u32, T: f32| -> [f32; 4] {
		let C = |Px: u32, S: u32| ((Px >> S) & 0xFF) as f32;
		[24, 16, 8, 0].map(|S| C(a, S) * (1.0 - T) + C(B, S) * T)
	};
	for Y in 0..H {
		let (Y0, Y1, Ty) = At(Y as f32, Src.h);
		for X in 0..W {
			let (X0, X1, Tx) = At(X as f32, Src.w);
			let Top = Mix(Src.px[Y0 * Src.w + X0], Src.px[Y0 * Src.w + X1], Tx);
			let Bottom = Mix(Src.px[Y1 * Src.w + X0], Src.px[Y1 * Src.w + X1], Tx);
			let V: [u32; 4] = std::array::from_fn(|I| (Top[I] * (1.0 - Ty) + Bottom[I] * Ty).round().clamp(0.0, 255.0) as u32);
			Out.px[Y * W + X] = (V[0] << 24) | (V[1] << 16) | (V[2] << 8) | V[3];
		}
	}

}

#[derive(Clone, Debug, Default)]
pub struct CursorImage {
	pub w: usize,
	pub h: usize,
	pub hot_x: i32,
	pub hot_y: i32,
	pub px: Vec<u32>,
}

impl CursorImage {
	fn visible(&self) -> Option<(usize, usize, usize, usize)> {

		let (mut L, mut T, mut R, mut B) = (usize::MAX, usize::MAX, 0, 0);
		for (I, &Px) in self.px.iter().enumerate() {
			if Px >> 24 != 0 {
				let (X, Y) = (I % self.w.max(1), I / self.w.max(1));
				(L, T, R, B) = (L.min(X), T.min(Y), R.max(X + 1), B.max(Y + 1));
			}
		}
		(L != usize::MAX).then_some((L, T, R, B))

	}

	pub fn cropped(self) -> CursorImage {

		let Some((L, T, R, B)) = self.visible() else { return self };
		let (W, H) = (R - L, B - T);
		let mut Px = Vec::with_capacity(W * H);
		for Y in T..B {
			Px.extend_from_slice(&self.px[Y * self.w + L..Y * self.w + R]);
		}
		CursorImage { w: W, h: H, hot_x: self.hot_x - L as i32, hot_y: self.hot_y - T as i32, px: Px }

	}
}

pub fn layout(Copies: &[Ghost], Img: &CursorImage, Cap: i32, Strength: f32, Out: &mut Vec<Placed>) -> Option<BoxRect> {

	Out.clear();
	if Img.w == 0 || Img.h == 0 || Strength <= 0.0 {
		return None;
	}
	let (W, H) = (Img.w as i32, Img.h as i32);
	let Corner = |C: &Ghost| ((C.x - Img.hot_x as f32).round() as i32, (C.y - Img.hot_y as f32).round() as i32);
	let (mut L, mut T, mut R, mut B) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
	let mut First = Copies.len();
	for (I, C) in Copies.iter().enumerate().rev() {
		let (X, Y) = Corner(C);
		let (Nl, Nt, Nr, Nb) = (L.min(X), T.min(Y), R.max(X + W), B.max(Y + H));
		if Nr - Nl > Cap || Nb - Nt > Cap {
			break;
		}
		(L, T, R, B) = (Nl, Nt, Nr, Nb);
		First = I;
	}
	for C in &Copies[First..] {
		let Alpha = (C.a * Strength * 255.0).round().clamp(0.0, 255.0) as u8;
		if Alpha == 0 {
			continue;
		}
		let (X, Y) = Corner(C);
		Out.push(Placed { x: X - L, y: Y - T, alpha: Alpha });
	}
	if Out.is_empty() {
		return None;
	}
	Some(BoxRect { left: L, top: T, w: R - L, h: B - T })

}

#[inline]
fn scale(Px: u32, a: u32) -> u32 {

	let Rb = ((Px & 0x00FF_00FF) * a >> 8) & 0x00FF_00FF;
	let Ag = (((Px >> 8) & 0x00FF_00FF) * a) & 0xFF00_FF00;
	Rb | Ag

}

pub fn render(Dst: &mut [u32], Stride: usize, W: usize, H: usize, Img: &CursorImage, Copies: &[Placed]) {

	for Row in Dst.chunks_mut(Stride).take(H) {
		let N = W.min(Row.len());
		Row[..N].fill(0);
	}
	for C in Copies {
		let a = u32::from(C.alpha) + u32::from(C.alpha >> 7);
		let X0 = C.x.max(0);
		let Y0 = C.y.max(0);
		let X1 = (C.x + Img.w as i32).min(W as i32);
		let Y1 = (C.y + Img.h as i32).min(H as i32);
		if X0 >= X1 || Y0 >= Y1 {
			continue;
		}
		for Y in Y0..Y1 {
			let SrcRow = &Img.px[(Y - C.y) as usize * Img.w..][..Img.w];
			let DstRow = &mut Dst[Y as usize * Stride..];
			for X in X0..X1 {
				let S = SrcRow[(X - C.x) as usize];
				if S == 0 {
					continue;
				}
				let S = scale(S, a);
				let D = &mut DstRow[X as usize];
				*D = S + scale(*D, 256 - (S >> 24));
			}
		}
	}

}

pub fn from_two_backgrounds(Black: &[u32], White: &[u32], Out: &mut [u32]) {
	for ((O, &B), &Wh) in Out.iter_mut().zip(Black).zip(White) {
		let Ch = |V: u32, S: u32| ((V >> S) & 0xFF) as i32;
		let mut Diff = 0;
		let mut Inverts = false;
		for S in [0, 8, 16] {
			let D = Ch(Wh, S) - Ch(B, S);
			if D < -32 {
				Inverts = true;
			}
			Diff = Diff.max(D);
		}
		if Inverts {
			*O = 0xFF80_8080;
			continue;
		}
		let a = (255 - Diff).clamp(0, 255) as u32;
		let C = |S: u32| (Ch(B, S) as u32).min(a) << S;
		*O = (a << 24) | C(16) | C(8) | C(0);
	}
}

#[cfg(windows)]
pub use win::{helper_main, restore_if_hidden};

#[cfg(windows)]
mod win {
	use std::ffi::c_void;
	use std::io::BufRead;
	use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
	use std::sync::{Condvar, Mutex};
	use std::time::{Duration, Instant};

	use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
	use windows::Win32::Graphics::Dwm::DwmFlush;
	use windows::Win32::Graphics::Gdi::{
		AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
		DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetMonitorInfoW, GetObjectW, HBITMAP, HDC, HGDIOBJ, MONITOR_DEFAULTTONEAREST,
		MONITORINFO, MonitorFromPoint, MonitorFromWindow, SelectObject,
	};
	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext};
	use windows::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE, RegisterRawInputDevices};
	use windows::Win32::UI::Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
	use windows::Win32::UI::WindowsAndMessaging::{
		CURSOR_SHOWING, CURSORINFO, CreateWindowExW, DI_NORMAL, DefWindowProcW, DispatchMessageW, DrawIconEx, GetClipCursor, GetCursorInfo,
		GetDesktopWindow, GetForegroundWindow, GetIconInfo, GetMessageW, GetShellWindow, GetSystemMetrics, GetWindowRect, HCURSOR, HICON,
		HWND_MESSAGE, HWND_TOPMOST, ICONINFO, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassExW,
		SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_SETCURSORS, SW_HIDE, SW_SHOWNOACTIVATE,
		SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SYSTEM_CURSOR_ID, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, CreateCursor, DestroyCursor,
		SetSystemCursor, SetWindowPos, ShowWindow, SystemParametersInfoW, ULW_ALPHA, UpdateLayeredWindow, WM_INPUT, WM_QUIT, WNDCLASSEXW, WS_EX_LAYERED,
		WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
	};
	use windows::Win32::System::Registry::HKEY_CURRENT_USER;
	use windows::Win32::UI::WindowsAndMessaging::{IMAGE_CURSOR, LR_LOADFROMFILE, LoadCursorW, LoadImageW};
	use windows::core::{PCWSTR, w};

	use super::*;

	static PARAMS: AtomicU64 = AtomicU64::new(0);

	fn marker() -> std::path::PathBuf {
		std::env::temp_dir().join("foldwick-cursor-blur-hidden")
	}

	fn reload_cursors() {
		unsafe {
			let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
		}
	}

	pub fn restore_if_hidden() {
		if marker().exists() {
			reload_cursors();
			let _ = std::fs::remove_file(marker());
		}
	}

	static HIDE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
	static HIDDEN: AtomicBool = AtomicBool::new(false);

	fn want_hidden(On: bool) {

		let mut W = HIDE.0.lock().unwrap_or_else(|E| E.into_inner());
		if *W != On {
			*W = On;
			HIDE.1.notify_one();
		}

	}

	fn hider() {

		const IDS: [u32; 17] = [32512, 32513, 32514, 32515, 32516, 32631, 32642, 32643, 32644, 32645, 32646, 32648, 32649, 32650, 32651, 32671, 32672];
		let And = [0xFFu8; 128];
		let Xor = [0u8; 128];
		let mut On = false;
		loop {
			let Want = {
				let mut W = HIDE.0.lock().unwrap_or_else(|E| E.into_inner());
				while *W == On {
					W = HIDE.1.wait(W).unwrap_or_else(|E| E.into_inner());
				}
				*W
			};
			if Want {
				if std::fs::write(marker(), b"1").is_err() {
					std::thread::sleep(std::time::Duration::from_millis(500));
					continue;
				}
				for Id in IDS {
					unsafe {
						if let Ok(C) = CreateCursor(None, 0, 0, 32, 32, And.as_ptr().cast(), Xor.as_ptr().cast())
							&& SetSystemCursor(C, SYSTEM_CURSOR_ID(Id)).is_err()
						{
							let _ = DestroyCursor(C);
						}
					}
				}
			} else {
				reload_cursors();
				let _ = std::fs::remove_file(marker());
			}
			On = Want;
			HIDDEN.store(On, Ordering::Relaxed);
		}

	}

	fn exit(Code: i32) -> ! {

		restore_if_hidden();
		std::process::exit(Code)

	}

	const PAUSE_CHECK: Duration = Duration::from_millis(500);

	const QUIET: Duration = Duration::from_millis(100);

	pub fn helper_main() -> i32 {

		PARAMS.store(Params::default().pack(), Ordering::Relaxed);
		restore_if_hidden();
		unsafe {
			let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
		}
		let Reader = std::thread::Builder::new().name("fw-cursor-blur-in".into()).spawn(|| {
			let Stdin = std::io::stdin();
			let mut Line = String::new();
			let mut Lock = Stdin.lock();
			loop {
				Line.clear();
				match Lock.read_line(&mut Line) {
					Ok(0) | Err(_) => exit(0),
					Ok(_) => {
						let Now = Params::unpack(PARAMS.load(Ordering::Relaxed));
						PARAMS.store(Params::parse(&Line, Now).pack(), Ordering::Relaxed);
					}
				}
			}
		});
		if Reader.is_err() {
			return 1;
		}
		if std::thread::Builder::new().name("fw-cursor-blur-hide".into()).spawn(hider).is_err() {
			return 1;
		}
		let Code = match Helper::new() {
			Some(mut H) => H.run(),
			None => 2,
		};
		exit(Code)

	}

	struct Helper {
		sink: HWND,
		win: HWND,
		shown: bool,
		trail: Trail,
		copies: Vec<Ghost>,
		placed: Vec<Placed>,
		cursor: Option<(isize, CursorImage)>,
		shapes: Vec<(isize, CursorImage)>,
		canvas: Canvas,
		shake: Shake,
		grow: Grow,
		big: Option<(isize, CursorImage, f32)>,
		scaled: CursorImage,
	}

	impl Helper {
		fn new() -> Option<Helper> {
			unsafe {
				let Hinst = GetModuleHandleW(None).ok()?;
				let Class = w!("foldwick.CursorBlur");
				let Wc = WNDCLASSEXW {
					cbSize: size_of::<WNDCLASSEXW>() as u32,
					lpfnWndProc: Some(window_proc),
					hInstance: Hinst.into(),
					lpszClassName: Class,
					..Default::default()
				};
				RegisterClassExW(&Wc);
				let Sink = CreateWindowExW(Default::default(), Class, w!(""), Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(Hinst.into()), None).ok()?;
				let Ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
				let Win = CreateWindowExW(Ex, Class, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, Some(Hinst.into()), None).ok()?;
				let H = Helper { sink: Sink, win: Win, shown: false, trail: Trail::default(), copies: Vec::with_capacity(MAX_COPIES), placed: Vec::with_capacity(MAX_COPIES), cursor: None, shapes: Vec::new(), canvas: Canvas::default(), shake: Shake::default(), grow: Grow::default(), big: None, scaled: CursorImage::default() };
				H.listen(true).then_some(H)
			}
		}

		fn listen(&self, On: bool) -> bool {

			let Dev = RAWINPUTDEVICE {
				usUsagePage: 0x01,
				usUsage: 0x02,
				dwFlags: if On { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
				hwndTarget: if On { self.sink } else { HWND::default() },
			};
			unsafe { RegisterRawInputDevices(&[Dev], size_of::<RAWINPUTDEVICE>() as u32).is_ok() }

		}

		fn run(&mut self) -> i32 {
			loop {
				let mut Msg = MSG::default();
				let R = unsafe { GetMessageW(&mut Msg, None, 0, 0) };
				if R.0 <= 0 {
					return 0;
				}
				unsafe { DispatchMessageW(&Msg) };
				if Msg.message != WM_INPUT {
					continue;
				}
				if paused() {
					self.wait_out_pause();
					continue;
				}
				if self.frames() == Stop::Quit {
					return 0;
				}
			}
		}

		fn wait_out_pause(&mut self) {

			self.hide();
			self.listen(false);
			loop {
				unsafe { MsgWaitForMultipleObjects(None, false, PAUSE_CHECK.as_millis() as u32, QS_ALLINPUT) };
				if drain().0 == Stop::Quit {
					exit(0);
				}
				if !paused() {
					break;
				}
			}
			self.listen(true);

		}

		fn frames(&mut self) -> Stop {

			self.trail.reset();
			self.shake.reset();
			unsafe {
				let _ = SetWindowPos(self.win, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
			}
			let mut LastCheck = Instant::now();
			let mut Last = Instant::now();
			let mut LastInput = Instant::now();
			loop {
				if LastCheck.elapsed() >= PAUSE_CHECK {
					LastCheck = Instant::now();
					if paused() {
						self.hide();
						return Stop::Idle;
					}
				}
				let P = Params::unpack(PARAMS.load(Ordering::Relaxed));
				let mut Ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
				let Now = Instant::now();
				let Dt = Now.duration_since(Last).as_secs_f32();
				Last = Now;
				if unsafe { GetCursorInfo(&mut Ci) }.is_err() || (Ci.flags.0 & CURSOR_SHOWING.0) == 0 || Ci.hCursor.is_invalid() {
					self.hide();
					self.trail.reset();
					if LastInput.elapsed() >= QUIET {
						return Stop::Idle;
					}
				} else {
					let Pos = (Ci.ptScreenPos.x, Ci.ptScreenPos.y);
					let Dpi = monitor_dpi(Ci.ptScreenPos);
					let Fast = self.trail.step(Pos, Dt, threshold_px_per_s(f32::from(P.min_speed), Dpi), P.length);
					let Shaking = P.shake && self.shake.step(Pos, Dt, Dpi);
					let Scale = self.grow.step(Dt, Shaking);
					if self.grow.active() {
						if !HIDDEN.load(Ordering::Relaxed) && self.big.as_ref().is_none_or(|(K, _, _)| *K != Ci.hCursor.0 as isize) {
							self.big = big_picture(Ci.hCursor).map(|(Img, K)| (Ci.hCursor.0 as isize, Img, K));
						}
						want_hidden(self.big.is_some());
						if !(HIDDEN.load(Ordering::Relaxed) && self.draw_big(Pos, Scale)) {
							self.hide_window();
						}
						self.finish_frame();
						match drain() {
							(Stop::Quit, _) => return Stop::Quit,
							(_, N) if N > 0 => LastInput = Instant::now(),
							_ => {}
						}
						continue;
					}
					let Hide = P.blur
						&& P.hide
						&& P.opacity > 0
						&& (HIDDEN.load(Ordering::Relaxed) || self.ready(Ci.hCursor))
						&& self.trail.hide_wanted(HIDDEN.load(Ordering::Relaxed), threshold_px_per_s(f32::from(P.hide_speed), Dpi));
					want_hidden(Hide);
					let Draw = P.blur && (Fast || Hide) && P.opacity > 0;
					if !(Draw && self.draw(Ci.hCursor, Dpi, P)) {
						want_hidden(false);
						self.hide();
						if !self.trail.visible() && LastInput.elapsed() >= QUIET {
							return Stop::Idle;
						}
					}
				}
				if !self.shown {
					want_hidden(false);
				}
				self.finish_frame();
				let (Stop, N) = drain();
				if Stop == Stop::Quit {
					return Stop::Quit;
				}
				if N > 0 {
					LastInput = Instant::now();
				}
			}

		}

		fn finish_frame(&self) {
			if unsafe { DwmFlush() }.is_err() {
				std::thread::sleep(Duration::from_millis(8));
			}
		}

		fn draw_big(&mut self, Pos: (i32, i32), Scale: f32) -> bool {

			let Some((_, Big, K)) = &self.big else { return false };
			resample(Big, Scale / K, &mut self.scaled);
			self.copies.clear();
			self.copies.push(Ghost { x: Pos.0 as f32, y: Pos.1 as f32, a: 1.0 });
			let Some(Rect) = layout(&self.copies, &self.scaled, MAX_BOX, 1.0, &mut self.placed) else { return false };
			let Some(Stride) = self.canvas.fit(Rect.w, Rect.h) else { return false };
			render(self.canvas.pixels(), Stride, Rect.w as usize, Rect.h as usize, &self.scaled, &self.placed);
			self.present(Rect)

		}

		fn ready(&self, Cursor: HCURSOR) -> bool {
			self.cursor.as_ref().is_some_and(|(K, _)| *K == Cursor.0 as isize)
		}

		fn draw(&mut self, Cursor: HCURSOR, Dpi: u32, P: Params) -> bool {

			let Key = Cursor.0 as isize;
			if self.cursor.as_ref().is_none_or(|(K, _)| *K != Key) {
				if let Some(I) = self.shapes.iter().position(|(K, _)| *K == Key) {
					let (K, Img) = self.shapes.swap_remove(I);
					if let Some(Old) = self.cursor.replace((K, Img)) {
						self.shapes.push(Old);
					}
				} else if let Some(Img) = capture(Cursor).filter(|Img| Img.px.iter().any(|&Px| Px >> 24 != 0)) {
					if let Some(Old) = self.cursor.replace((Key, Img)) {
						if self.shapes.len() >= 16usize {
							self.shapes.remove(0);
						}
						self.shapes.push(Old);
					}
				}
			}
			let Some((_, Img)) = &self.cursor else { return false };
			let Cover = 10.0 * Dpi as f32 / 96.0;
			let Window = f32::from(P.length) / 1000.0;
			let Peak = f32::from(P.opacity) / 100.0 * self.trail.fade();
			let Head = if HIDDEN.load(Ordering::Relaxed) { HEAD_STRENGTH * self.trail.fade() } else { 0.0 };
			self.trail.copies(Window, Cover, Peak, Head, MAX_COPIES, &mut self.copies);
			let Strength = 1.0;
			let Some(Rect) = layout(&self.copies, Img, MAX_BOX, Strength, &mut self.placed) else { return false };
			let Some(Stride) = self.canvas.fit(Rect.w, Rect.h) else { return false };
			let Buf = self.canvas.pixels();
			render(Buf, Stride, Rect.w as usize, Rect.h as usize, Img, &self.placed);
			self.present(Rect)

		}

		fn present(&mut self, Rect: BoxRect) -> bool {

			unsafe {
				let _ = GdiFlush();
				let Blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
				let Dst = POINT { x: Rect.left, y: Rect.top };
				let Size = SIZE { cx: Rect.w, cy: Rect.h };
				let Src = POINT { x: 0, y: 0 };
				if UpdateLayeredWindow(self.win, None, Some(&Dst), Some(&Size), Some(self.canvas.dc), Some(&Src), COLORREF(0), Some(&Blend), ULW_ALPHA).is_err() {
					return false;
				}
				if !self.shown {
					let _ = ShowWindow(self.win, SW_SHOWNOACTIVATE);
					self.shown = true;
				}
			}
			true

		}

		fn hide(&mut self) {

			want_hidden(false);
			self.hide_window();

		}

		fn hide_window(&mut self) {
			if self.shown {
				unsafe {
					let _ = ShowWindow(self.win, SW_HIDE);
				}
				self.shown = false;
			}
		}
	}

	unsafe extern "system" fn window_proc(H: HWND, M: u32, W: WPARAM, L: LPARAM) -> LRESULT {
		unsafe { DefWindowProcW(H, M, W, L) }
	}

	#[derive(PartialEq)]
	enum Stop {
		Idle,
		Quit,
	}

	fn drain() -> (Stop, usize) {

		let mut Msg = MSG::default();
		let mut Inputs = 0;
		while unsafe { PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE) }.as_bool() {
			if Msg.message == WM_QUIT {
				return (Stop::Quit, Inputs);
			}
			Inputs += usize::from(Msg.message == WM_INPUT);
			unsafe { DispatchMessageW(&Msg) };
		}
		(Stop::Idle, Inputs)

	}

	fn monitor_dpi(Pt: POINT) -> u32 {

		let (mut X, mut Y) = (96, 96);
		unsafe {
			let Mon = MonitorFromPoint(Pt, MONITOR_DEFAULTTONEAREST);
			if GetDpiForMonitor(Mon, MDT_EFFECTIVE_DPI, &mut X, &mut Y).is_err() {
				return 96;
			}
		}
		X

	}

	fn paused() -> bool {

		if let Ok(State) = unsafe { SHQueryUserNotificationState() }
			&& (State == QUNS_BUSY || State == QUNS_RUNNING_D3D_FULL_SCREEN || State == QUNS_PRESENTATION_MODE)
		{
			return true;
		}
		unsafe {
			let Fg = GetForegroundWindow();
			if Fg.is_invalid() || Fg == GetShellWindow() || Fg == GetDesktopWindow() {
				return false;
			}
			let mut Wr = RECT::default();
			if GetWindowRect(Fg, &mut Wr).is_err() {
				return false;
			}
			let mut Mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
			if !GetMonitorInfoW(MonitorFromWindow(Fg, MONITOR_DEFAULTTONEAREST), &mut Mi).as_bool() {
				return false;
			}
			let M = Mi.rcMonitor;
			let Covers = Wr.left <= M.left && Wr.top <= M.top && Wr.right >= M.right && Wr.bottom >= M.bottom;
			if !Covers {
				return false;
			}
			let mut Ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
			let Hidden = GetCursorInfo(&mut Ci).is_ok() && (Ci.flags.0 & CURSOR_SHOWING.0) == 0;
			let mut Clip = RECT::default();
			let Clipped = GetClipCursor(&mut Clip).is_ok() && {
				let (Vx, Vy) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
				let (Vw, Vh) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
				Clip.left > Vx || Clip.top > Vy || Clip.right < Vx + Vw || Clip.bottom < Vy + Vh
			};
			Hidden || Clipped
		}

	}

	struct Dib {
		dc: HDC,
		bmp: HBITMAP,
		old: HGDIOBJ,
		bits: *mut u32,
		w: i32,
		h: i32,
	}

	impl Dib {
		fn new(W: i32, H: i32) -> Option<Dib> {
			unsafe {
				let Dc = CreateCompatibleDC(None);
				if Dc.is_invalid() {
					return None;
				}
				let Bmi = BITMAPINFO {
					bmiHeader: BITMAPINFOHEADER {
						biSize: size_of::<BITMAPINFOHEADER>() as u32,
						biWidth: W,
						biHeight: -H,
						biPlanes: 1,
						biBitCount: 32,
						biCompression: BI_RGB.0,
						..Default::default()
					},
					..Default::default()
				};
				let mut Bits: *mut c_void = std::ptr::null_mut();
				let Ok(Bmp) = CreateDIBSection(Some(Dc), &Bmi, DIB_RGB_COLORS, &mut Bits, None, 0) else {
					let _ = DeleteDC(Dc);
					return None;
				};
				if Bits.is_null() {
					let _ = DeleteObject(HGDIOBJ(Bmp.0));
					let _ = DeleteDC(Dc);
					return None;
				}
				let Old = SelectObject(Dc, HGDIOBJ(Bmp.0));
				Some(Dib { dc: Dc, bmp: Bmp, old: Old, bits: Bits.cast(), w: W, h: H })
			}
		}

		fn pixels(&mut self) -> &mut [u32] {
			unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
		}
	}

	impl Drop for Dib {
		fn drop(&mut self) {
			unsafe {
				SelectObject(self.dc, self.old);
				let _ = DeleteObject(HGDIOBJ(self.bmp.0));
				let _ = DeleteDC(self.dc);
			}
		}
	}

	#[derive(Default)]
	struct Canvas {
		dib: Option<Dib>,
		dc: HDC,
	}

	impl Canvas {
		fn fit(&mut self, W: i32, H: i32) -> Option<usize> {

			let Fits = self.dib.as_ref().is_some_and(|D| D.w >= W && D.h >= H);
			if !Fits {
				let Round = |V: i32| ((V + 127) / 128 * 128).min(MAX_BOX);
				let (Ow, Oh) = self.dib.as_ref().map_or((0, 0), |D| (D.w, D.h));
				self.dib = None;
				self.dib = Dib::new(Round(W.max(Ow)), Round(H.max(Oh)));
			}
			let D = self.dib.as_ref()?;
			self.dc = D.dc;
			Some(D.w as usize)

		}

		fn pixels(&mut self) -> &mut [u32] {
			match self.dib.as_mut() {
				Some(D) => D.pixels(),
				None => &mut [],
			}
		}
	}

	fn capture(Cursor: HCURSOR) -> Option<CursorImage> {
		capture_at(Cursor, 1).map(|(Img, _)| Img)
	}

	const SCHEME: [(u16, &str); 17] = [
		(32512, "Arrow"),
		(32513, "IBeam"),
		(32514, "Wait"),
		(32515, "Crosshair"),
		(32516, "UpArrow"),
		(32631, "NWPen"),
		(32642, "SizeNWSE"),
		(32643, "SizeNESW"),
		(32644, "SizeWE"),
		(32645, "SizeNS"),
		(32646, "SizeAll"),
		(32648, "No"),
		(32649, "Hand"),
		(32650, "AppStarting"),
		(32651, "Help"),
		(32671, "Pin"),
		(32672, "Person"),
	];

	fn scheme_file(Cursor: HCURSOR) -> Option<String> {

		let (_, Name) = SCHEME.iter().find(|(Id, _)| unsafe { LoadCursorW(None, PCWSTR(usize::from(*Id) as *const u16)) }.is_ok_and(|C| C == Cursor))?;
		crate::bench::reg_string(HKEY_CURRENT_USER, r"Control Panel\Cursors", Name).filter(|P| !P.trim().is_empty())

	}

	fn big_picture(Cursor: HCURSOR) -> Option<(CursorImage, f32)> {

		let Seen = |Img: &CursorImage| Img.px.iter().any(|&Px| Px >> 24 != 0);
		let (W, _, _, _) = icon_info(Cursor)?;
		let Size = ((W as f32 * SHAKE_SCALE).round() as i32).clamp(1, 256);
		if let Some(Path) = scheme_file(Cursor) {
			let Wide: Vec<u16> = Path.encode_utf16().chain(Some(0)).collect();
			if let Ok(H) = unsafe { LoadImageW(None, PCWSTR(Wide.as_ptr()), IMAGE_CURSOR, Size, Size, LR_LOADFROMFILE) } {
				let Big = HCURSOR(H.0);
				let Loaded = icon_info(Big).map(|(Bw, _, _, _)| Bw).unwrap_or(Size);
				let Got = capture_at(Big, 1);
				unsafe {
					let _ = DestroyCursor(Big);
				}
				if let Some((Img, _)) = Got.filter(|(Img, _)| Seen(Img)) {
					return Some((Img, picture_factor(Loaded, W)));
				}
			}
		}
		capture_at(Cursor, 4).filter(|(Img, _)| Seen(Img)).map(|(Img, K)| (Img, K as f32))

	}

	fn icon_info(Cursor: HCURSOR) -> Option<(i32, i32, i32, i32)> {
		unsafe {
			let mut Ii = ICONINFO::default();
			GetIconInfo(HICON(Cursor.0), &mut Ii).ok()?;
			let SizeOfBmp = |B: HBITMAP| {
				let mut Bm = BITMAP::default();
				(!B.is_invalid() && GetObjectW(HGDIOBJ(B.0), size_of::<BITMAP>() as i32, Some((&mut Bm as *mut BITMAP).cast())) != 0).then_some((Bm.bmWidth, Bm.bmHeight))
			};
			let Size = SizeOfBmp(Ii.hbmColor).or_else(|| SizeOfBmp(Ii.hbmMask).map(|(W, H)| (W, H / 2)));
			if !Ii.hbmColor.is_invalid() {
				let _ = DeleteObject(HGDIOBJ(Ii.hbmColor.0));
			}
			if !Ii.hbmMask.is_invalid() {
				let _ = DeleteObject(HGDIOBJ(Ii.hbmMask.0));
			}
			let (W, H) = Size?;
			Some((W, H, Ii.xHotspot as i32, Ii.yHotspot as i32))
		}
	}

	fn capture_at(Cursor: HCURSOR, K: i32) -> Option<(CursorImage, i32)> {
		unsafe {
			let Icon = HICON(Cursor.0);
			let (W, H, HotX, HotY) = icon_info(Cursor)?;
			let (W, H) = (W.clamp(1, 256), H.clamp(1, 256));
			let K = K.clamp(1, 256 / W.max(H));
			let (W, H) = (W * K, H * K);
			let mut Black = Dib::new(W, H)?;
			let mut White = Dib::new(W, H)?;
			Black.pixels().fill(0xFF00_0000);
			White.pixels().fill(0xFFFF_FFFF);
			DrawIconEx(Black.dc, 0, 0, Icon, W, H, 0, None, DI_NORMAL).ok()?;
			DrawIconEx(White.dc, 0, 0, Icon, W, H, 0, None, DI_NORMAL).ok()?;
			let _ = GdiFlush();
			let mut Px = vec![0u32; (W * H) as usize];
			from_two_backgrounds(Black.pixels(), White.pixels(), &mut Px);
			Some((CursorImage { w: W as usize, h: H as usize, hot_x: HotX * K, hot_y: HotY * K, px: Px }.cropped(), K))
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn params_line_round_trips() {

		let P = Params { opacity: 70, length: 140, min_speed: 40, hide: false, hide_speed: 50, blur: true, shake: true };
		assert_eq!(P.line(), "opacity=70 length=140 minspeed=40 hide=0 hidespeed=50 blur=1 shake=1");
		assert_eq!(Params::parse(&P.line(), Params::default()), P);

	}

	#[test]
	fn params_parse_clamps_and_ignores_unknown() {

		let Base = Params::default();
		assert_eq!(Params::parse("", Base), Base);
		assert_eq!(Params::parse("opacity=500 length=1 minspeed=900", Base), Params { opacity: 100, length: MIN_LENGTH, min_speed: 200, ..Base });
		assert_eq!(Params::parse("length=999", Base).length, MAX_LENGTH);
		assert_eq!(Params::parse("colour=red opacity=abc length=8\r\n", Base), Params { length: MIN_LENGTH, ..Base });
		assert_eq!(Params::parse("opacity=0", Base).opacity, 0);

	}

	#[test]
	fn params_pack_round_trips() {

		let P = Params { opacity: 100, length: 32, min_speed: 200, hide: true, hide_speed: 120, blur: false, shake: true };
		assert_eq!(Params::unpack(P.pack()), P);

	}

	#[test]
	fn threshold_follows_dpi() {

		let T = threshold_px_per_s(29.0, 96);
		assert!((T - 1096.0).abs() < 1.0, "{T}");
		assert!((threshold_px_per_s(29.0, 192) - 2.0 * T).abs() < 0.01);
		assert_eq!(threshold_px_per_s(0.0, 96), 0.0);

	}

	#[test]
	fn slow_movement_draws_nothing() {

		let mut T = Trail::default();
		let Thr = threshold_px_per_s(29.0, 96);
		for I in 0..20 {
			assert!(!T.step((I * 10, 0), 1.0 / 60.0, Thr, 160), "frame {I}");
		}

	}

	#[test]
	fn fast_movement_draws_then_fades_when_stopped() {

		let mut T = Trail::default();
		let Thr = threshold_px_per_s(29.0, 96);
		assert!(!T.step((0, 0), 1.0 / 60.0, Thr, 160), "no speed on the first frame");
		for I in 1..6 {
			assert!(T.step((I * 40, 0), 1.0 / 60.0, Thr, 160));
		}
		assert_eq!(T.fade(), 1.0);
		let mut Frames = 0;
		while T.step((200, 0), 1.0 / 60.0, Thr, 160) {
			Frames += 1;
			assert!(Frames <= 10);
		}
		assert!(T.still() && !T.visible());

	}

	#[test]
	fn frames_between_reports_neither_stop_nor_speed_up_the_trail() {

		let Thr = threshold_px_per_s(29.0, 96);
		let Dt = 1.0 / 300.0;
		let mut T = Trail::default();
		let mut Shown = 0;
		for F in 0..60 {
			if T.step(((F / 3) * 16, 0), Dt, Thr, 160) {
				Shown += 1;
				assert_eq!(T.fade(), 1.0, "frame {F}");
			}
		}
		assert!(Shown > 50, "{Shown}");
		let mut T = Trail::default();
		for F in 0..60 {
			assert!(!T.step(((F / 3) * 8, 0), Dt, Thr, 160), "frame {F}");
		}

	}

	#[test]
	fn trail_keeps_the_last_length_milliseconds() {

		let mut T = Trail::default();
		for I in 0..50 {
			T.step((I * 100, 0), 1.0 / 60.0, 0.0, 67);
		}
		assert!((T.arc() - 400.0).abs() < 0.01, "{}", T.arc());
		let mut T = Trail::default();
		for I in 0..250 {
			T.step((I * 20, 0), 1.0 / 300.0, 0.0, 67);
		}
		assert!((T.arc() - 400.0).abs() < 0.01, "{}", T.arc());

	}

	#[test]
	fn copies_are_capped_and_strongest_behind_the_pointer() {

		let mut T = Trail::default();
		for I in 0..11 {
			T.step((I * 100, 0), 1.0 / 600.0, 0.0, 25);
		}
		let mut Out = Vec::new();
		T.copies(0.025, 10.0, 0.5, 0.0, MAX_COPIES, &mut Out);
		assert!(!Out.is_empty() && Out.len() <= 2 * MAX_COPIES, "{}", Out.len());
		assert!(Out.windows(2).all(|w| w[0].x <= w[1].x));
		let Newest = Out.last().unwrap();
		assert!(Newest.x > 980.0 && (Newest.a - 0.5).abs() < 0.01, "{Newest:?}");
		let Mid = Out.iter().find(|G| G.x >= 500.0).unwrap();
		assert!(Mid.a > 0.4, "{Mid:?}");
		let mut T = Trail::default();
		T.step((0, 0), 1.0 / 600.0, 0.0, 25);
		T.step((30, 0), 1.0 / 600.0, 0.0, 25);
		T.copies(0.025, 10.0, 0.5, 0.0, MAX_COPIES, &mut Out);
		assert_eq!(Out.len(), 30);
		let N = Out.last().unwrap().a;
		assert!((N - (1.0 - 0.5f32.powf(0.1))).abs() < 0.01, "{N}");
		let mut T = Trail::default();
		for I in 0..11 {
			T.step((I * 100, 0), 1.0 / 600.0, 0.0, 25);
		}
		T.copies(0.025, 10.0, 0.5, HEAD_STRENGTH, MAX_COPIES, &mut Out);
		let Newest = Out.last().unwrap();
		assert!((Newest.a - HEAD_STRENGTH).abs() < 0.01, "{Newest:?}");
		let Mid = Out.iter().find(|G| G.x >= 500.0).unwrap();
		assert!(Mid.a > 0.4 && Mid.a < 0.6, "{Mid:?}");
		let mut T = Trail::default();
		T.step((0, 0), 1.0 / 600.0, 0.0, 25);
		T.step((30, 0), 1.0 / 600.0, 0.0, 25);
		T.copies(0.000_1, 10.0, 0.5, 0.0, MAX_COPIES, &mut Out);
		assert!(Out.iter().all(|G| G.x > 28.0));

	}

	#[test]
	fn strength_is_full_at_the_pointer_and_falls_to_the_tail() {

		assert_eq!(strength_at(0.0), 1.0);
		assert!((strength_at(0.5) - 0.75).abs() < 1e-6);
		assert_eq!(strength_at(1.0), 0.0);
		assert_eq!(strength_at(2.0), 0.0);

	}

	#[test]
	fn the_pointer_hides_when_fast_and_comes_back_when_slow_or_still() {

		let Thr = 1000.0;
		let mut T = Trail::default();
		let mut At = |T: &mut Trail, X: i32| T.step((X, 0), 0.01, 0.0, 25);
		At(&mut T, 0);
		At(&mut T, 20);
		assert!(T.hide_wanted(false, Thr));
		At(&mut T, 32);
		At(&mut T, 40);
		assert!(!T.hide_wanted(false, Thr) && T.hide_wanted(true, Thr));
		At(&mut T, 44);
		assert!(T.hide_wanted(true, Thr));
		At(&mut T, 46);
		assert!(!T.hide_wanted(true, Thr));
		At(&mut T, 90);
		assert!(T.hide_wanted(true, Thr));
		T.step((90, 0), 0.04, 0.0, 25);
		assert!(!T.hide_wanted(true, Thr));

	}

	#[test]
	fn one_uneven_report_does_not_flip_the_pointer() {

		let Thr = 1000.0;
		let mut T = Trail::default();
		let (mut X, mut Flips, mut Hidden) = (0.0f32, 0, false);
		for I in 0..40 {
			let Dt = if I % 2 == 0 { 0.004 } else { 0.016 };
			X += 800.0 * Dt;
			T.step((X as i32, 0), Dt, 0.0, 25);
			let H = T.hide_wanted(Hidden, Thr);
			Flips += usize::from(I > 4 && H != Hidden);
			Hidden = H;
		}
		assert_eq!(Flips, 0);

	}

	#[test]
	fn a_quick_shake_is_found_and_a_fling_or_slow_wander_is_not() {

		let mut S = Shake::default();
		let mut Found = None;
		for F in 0..60 {
			let Leg = (F / 5) as i32;
			let Into = (F % 5) as i32 * 20;
			let X = if Leg % 2 == 0 { Into } else { 100 - Into };
			if S.step((X, 0), 0.01, 96) && Found.is_none() {
				Found = Some(F);
			}
		}
		assert!(Found.is_some_and(|F| F < 40), "{Found:?}");
		let mut S = Shake::default();
		assert!((0..25).all(|F| {
			let (Leg, Into) = ((F / 5) as i32, (F % 5) as i32 * 20);
			!S.step((if Leg % 2 == 0 { Into } else { 100 - Into }, 0), 0.01, 96)
		}));
		let mut S = Shake::default();
		assert!((0..40).all(|F| {
			let (Leg, Into) = ((F / 5) as i32, (F % 5) as i32 * 9);
			!S.step((if Leg % 2 == 0 { Into } else { 45 - Into }, 0), 0.01, 96)
		}));
		let mut S = Shake::default();
		assert!((0..60).all(|F| !S.step((F * 30, 0), 0.01, 96)));
		let mut S = Shake::default();
		assert!((0..400).all(|F| {
			let Leg = F / 50;
			let Into = (F % 50) * 60 / 50;
			!S.step((if Leg % 2 == 0 { Into } else { 60 - Into }, 0), 0.01, 96)
		}));
		let mut S = Shake::default();
		assert!((0..100).all(|F| !S.step((if (F / 2) % 2 == 0 { (F % 2) * 5 } else { 10 - (F % 2) * 5 }, 0), 0.01, 96)));

	}

	#[test]
	fn the_pointer_springs_up_holds_and_springs_back() {

		let mut G = Grow::default();
		assert!(!G.active());
		let Peak = (0..50).map(|_| G.step(0.01, true)).fold(0.0, f32::max);
		assert!(Peak > SHAKE_SCALE + 0.1 && Peak < SHAKE_SCALE + 0.5, "{Peak}");
		assert!((G.step(0.01, true) - SHAKE_SCALE).abs() < 0.02);
		assert!((G.step(0.2, false) - SHAKE_SCALE).abs() < 0.02);
		let Low = (0..150).map(|_| G.step(0.01, false)).fold(f32::MAX, f32::min);
		assert!(Low < 0.95 && Low > 0.6, "{Low}");
		assert_eq!(G.step(0.01, false), 1.0);
		assert!(!G.active());
		let mut G = Grow::default();
		let V = G.step(0.1, true);
		assert!(V.is_finite() && V > 1.0 && V < SHAKE_SCALE + 1.0, "{V}");

	}

	#[test]
	fn resample_scales_size_hotspot_and_keeps_colours() {

		let mut Src = img(4, 4, 0xFF20_4060);
		Src.hot_x = 1;
		Src.hot_y = 2;
		let mut Out = CursorImage::default();
		resample(&Src, 2.5, &mut Out);
		assert_eq!((Out.w, Out.h, Out.hot_x, Out.hot_y), (10, 10, 3, 5));
		assert!(Out.px.iter().all(|&p| p == 0xFF20_4060));
		resample(&Src, 0.5, &mut Out);
		assert_eq!((Out.w, Out.h), (2, 2));

	}

	#[test]
	fn the_picture_factor_follows_the_loaded_size() {

		assert_eq!(picture_factor(128, 64), 2.0);
		assert_eq!(picture_factor(224, 64), 3.5);

	}

	#[test]
	fn the_picture_is_cut_to_its_visible_shape() {

		let mut I = img(32, 32, 0);
		for Y in 4..23 {
			for X in 2..14 {
				I.px[Y * 32 + X] = 0xFF00_0000;
			}
		}
		assert!(img(8, 8, 0).visible().is_none());
		let mut I = I;
		I.hot_x = 3;
		I.hot_y = 5;
		let C = I.cropped();
		assert_eq!((C.w, C.h, C.hot_x, C.hot_y), (12, 19, 1, 1));
		assert!(C.px.iter().all(|&p| p == 0xFF00_0000));

	}

	fn img(W: usize, H: usize, Px: u32) -> CursorImage {
		CursorImage { w: W, h: H, hot_x: 0, hot_y: 0, px: vec![Px; W * H] }
	}

	#[test]
	fn layout_boxes_the_copies_with_negative_coordinates() {

		let I = CursorImage { hot_x: 2, hot_y: 3, ..img(32, 32, 0xFF00_0000) };
		let Copies = [Ghost { x: -100.0, y: -50.0, a: 0.5 }, Ghost { x: -20.0, y: 10.0, a: 1.0 }];
		let mut Out = Vec::new();
		let R = layout(&Copies, &I, MAX_BOX, 1.0, &mut Out).unwrap();
		assert_eq!(R, BoxRect { left: -102, top: -53, w: 112, h: 92 });
		assert_eq!(Out, vec![Placed { x: 0, y: 0, alpha: 128 }, Placed { x: 80, y: 60, alpha: 255 }]);

	}

	#[test]
	fn layout_drops_the_far_copies_to_stay_within_the_cap() {

		let I = img(32, 32, 0xFF00_0000);
		let Copies: Vec<Ghost> = (0..16).map(|K| Ghost { x: K as f32 * 200.0, y: 0.0, a: 1.0 }).collect();
		let mut Out = Vec::new();
		let R = layout(&Copies, &I, MAX_BOX, 1.0, &mut Out).unwrap();
		assert!(R.w <= MAX_BOX && R.h <= MAX_BOX);
		assert_eq!(Out.len(), 5);
		assert_eq!(R.left, 2200);
		assert!(layout(&Copies, &I, MAX_BOX, 0.0, &mut Out).is_none(), "nothing at zero strength");

	}

	#[test]
	fn blend_scales_and_composites() {

		let I = img(2, 2, 0xFFFF_FFFF);
		let mut Dst = vec![0xDEAD_BEEFu32; 4 * 3];
		render(&mut Dst, 4, 3, 3, &I, &[Placed { x: 1, y: 1, alpha: 128 }]);
		assert_eq!(Dst[0], 0, "cleared");
		assert_eq!(Dst[3], 0xDEAD_BEEF, "outside the box (stride) untouched");
		let P = Dst[4 + 1];
		assert_eq!(P >> 24, 128);
		assert_eq!((P >> 16) & 0xFF, 128);
		render(&mut Dst, 4, 3, 3, &I, &[Placed { x: 1, y: 1, alpha: 128 }, Placed { x: 1, y: 1, alpha: 255 }]);
		assert_eq!(Dst[4 + 1], 0xFFFF_FFFF);
		render(&mut Dst, 4, 3, 3, &I, &[Placed { x: -1, y: -1, alpha: 255 }, Placed { x: 2, y: 2, alpha: 255 }]);
		assert_eq!(Dst[0], 0xFFFF_FFFF);
		assert_eq!(Dst[4 * 2 + 2], 0xFFFF_FFFF);

	}

	#[test]
	fn blend_stays_premultiplied() {

		let I = img(1, 1, 0x8080_0000);
		let mut Dst = vec![0u32; 1];
		render(&mut Dst, 1, 1, 1, &I, &[Placed { x: 0, y: 0, alpha: 255 }, Placed { x: 0, y: 0, alpha: 255 }]);
		assert_eq!(Dst[0], 0xC0C0_0000);

	}

	#[test]
	fn two_backgrounds_give_alpha_colour_and_inverted_grey() {

		let Black = [0xFF00_0000, 0xFF00_0000, 0xFFFF_FFFF, 0xFF40_0000, 0xFFFF_FFFF];
		let White = [0xFFFF_FFFF, 0xFF00_0000, 0xFFFF_FFFF, 0xFFBF_7F7F, 0xFF00_0000];
		let mut Out = [0u32; 5];
		from_two_backgrounds(&Black, &White, &mut Out);
		assert_eq!(Out[0], 0, "transparent");
		assert_eq!(Out[1], 0xFF00_0000, "opaque black");
		assert_eq!(Out[2], 0xFFFF_FFFF, "opaque white");
		assert_eq!(Out[3], 0x8040_0000);
		assert_eq!(Out[4], 0xFF80_8080, "inverting pixel");

	}
}
