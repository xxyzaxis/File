pub mod app;
pub mod config;
pub mod geometry;
pub mod ipc;
pub mod trace;
pub mod lyrics;
pub mod stream;
pub mod system;
pub mod viewer;
pub mod viewers;
pub mod window;

use std::path::PathBuf;

use gpui::*;

use crate::look::config::LookSettings;
use crate::settings::LookBackdrop;
use geometry::Rect;
use window::LookWindow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShowOpts {
	pub topmost: bool,
	pub pin: bool,
}

#[derive(Default)]
pub struct LookManager {
	active: Option<WindowHandle<LookWindow>>,
	pinned: Vec<WindowHandle<LookWindow>>,
	images: Option<Entity<crate::image_cache::ImageCache>>,
}

impl Global for LookManager {}

fn rect(r: [f32; 4]) -> Rect {
	Rect { x: r[0], y: r[1], w: r[2], h: r[3] }
}

fn backdrop(S: &LookSettings) -> WindowBackgroundAppearance {
	crate::theme::cleartype_material(match S.look_backdrop {
		LookBackdrop::Mica => WindowBackgroundAppearance::MicaBackdrop,
		LookBackdrop::Acrylic => WindowBackgroundAppearance::Blurred,
		LookBackdrop::Tabbed => WindowBackgroundAppearance::MicaAltBackdrop,
		LookBackdrop::None => WindowBackgroundAppearance::Opaque,
	})
}

fn native(Path: PathBuf) -> PathBuf {
	if cfg!(windows) { PathBuf::from(Path.to_string_lossy().replace('/', "\\")) } else { Path }
}

impl LookManager {
	fn global(Cx: &mut App) -> &mut LookManager {
		Cx.default_global::<LookManager>()
	}

	pub fn images(Cx: &mut App) -> Entity<crate::image_cache::ImageCache> {

		if let Some(I) = &Self::global(Cx).images {
			return I.clone();
		}
		let I = Cx.new(crate::image_cache::ImageCache::new);
		Self::global(Cx).images = Some(I.clone());
		I

	}

	fn with_active<R>(Cx: &mut App, F: impl FnOnce(&mut LookWindow, &mut Window, &mut Context<LookWindow>) -> R) -> Option<R> {

		let h = Self::global(Cx).active?;
		match h.update(Cx, F) {
			Ok(r) => Some(r),
			Err(_) => {
				Self::global(Cx).active = None;
				Self::report_windows(Cx);
				None
			}
		}

	}

	fn report_windows(Cx: &mut App) {

		let M = Self::global(Cx);
		let Handles: Vec<_> = M.active.iter().chain(M.pinned.iter()).copied().collect();
		let mut Hwnds = Vec::new();
		let mut Alive = Vec::new();
		for h in Handles {
			if let Ok(Hw) = h.read_with(Cx, |V, _| V.hwnd) {
				Hwnds.push(Hw);
				Alive.push(h);
			}
		}
		let M = Self::global(Cx);
		M.pinned.retain(|h| Alive.contains(h));
		if M.active.is_some_and(|h| !Alive.contains(&h)) {
			M.active = None;
		}
		fw_win::look::hook::set_own_windows(Hwnds);

	}

	pub fn show(Path: PathBuf, Opts: ShowOpts, Cx: &mut App) {

		trace::start();
		let Path = native(Path);
		let FocusOnOpen = Cx.global::<LookSettings>().look_focus_on_open;
		if Opts.pin {
			Self::pin_current(Cx);
		} else if Self::with_active(Cx, |V, W, Cx| {
			V.set_path(Path.clone(), W, Cx);
			if FocusOnOpen {
				W.activate_window();
			}
			if Opts.topmost {
				V.set_topmost(true, Cx);
			} else if !V.topmost {
				fw_win::look::win::raise_without_focus(V.hwnd);
			} else if fw_win::window::is_minimized(V.hwnd) {
				fw_win::look::win::raise_without_focus(V.hwnd);
				fw_win::look::win::set_topmost(V.hwnd, true);
			}
		})
		.is_some()
		{
			return;
		}
		Self::open(Path, Opts, None, Cx);
		if Opts.pin {
			Self::pin_current(Cx);
		}

	}

	fn open(Path: PathBuf, Opts: ShowOpts, Other: Option<PathBuf>, Cx: &mut App) {

		let S = Cx.global::<LookSettings>().clone();
		let Work = rect(fw_win::look::win::work_area_at_cursor());
		let Slow = Other.is_none() && fw_win::drives::slow_to_read(&Path);
		let (Viewer, Prepared): (Box<dyn viewer::Viewer>, _) = match &Other {
			Some(O) => viewers::compare::open(&Path, O, Cx),
			None if Slow => (Box::new(window::Opening), window::Opening::prepared(&Path)),
			None => window::prepare_viewer(&Path, Cx),
		};
		let Size = geometry::fit(Prepared.preferred, Work, Prepared.fit_ratio);
		let r = geometry::first_rect(Size, Work);
		let Topmost = Opts.topmost || S.look_topmost;
		let DisplayId = Cx
			.displays()
			.into_iter()
			.find(|D| {
				let B = D.visible_bounds();
				(f32::from(B.origin.x) - Work.x).abs() < 2.0 && (f32::from(B.origin.y) - Work.y).abs() < 2.0
			})
			.map(|D| D.id());
		let Options = gpui::WindowOptions {
			display_id: DisplayId,
			window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(r.x), px(r.y)), size: gpui::size(px(r.w), px(r.h)) })),
			window_min_size: Some(gpui::size(px(320.), px(180.))),
			window_background: backdrop(&S),
			focus: S.look_focus_on_open,
			..fw_ui::title_bar::window_options()
		};
		#[cfg(target_os = "linux")]
		let Options = gpui::WindowOptions { app_id: Some("com.foldwick.directlook".into()), ..Options };
		let ShowInTaskbar = S.look_show_in_taskbar;
		match Cx.open_window_sync(Options, move |Window, Cx| {
			let Hwnd = window::hwnd_of(Window);
			fw_win::look::win::set_show_in_taskbar(Hwnd, ShowInTaskbar);
			if Topmost {
				fw_win::look::win::set_topmost(Hwnd, true);
			}
			Cx.new(|Cx| {
				let mut W = LookWindow::new(Path, Topmost, Viewer, Prepared, Window, Cx);
				W.other = Other;
				W
			})
		}) {
			Ok(h) => {
				if S.look_focus_on_open {
					let _ = h.update(Cx, |_, Window, _| Window.activate_window());
				}
				if !Topmost {
					let _ = h.update(Cx, |V, Window, _| {
						let Hwnd = V.hwnd;
						fw_win::look::win::raise_without_focus(Hwnd);
						Window.on_next_frame(move |_, _| fw_win::look::win::raise_without_focus(Hwnd));
					});
				}
				Self::global(Cx).active = Some(h);
				Self::report_windows(Cx);
				if Slow {
					let _ = h.update(Cx, |V, Window, Cx| V.load_in_background(true, Window, Cx));
				}
			}
			Err(E) => log::error!("look window: {E:#}"),
		}

	}

	pub fn compare(Left: PathBuf, Right: PathBuf, Cx: &mut App) {

		trace::start();
		let (Left, Right) = (native(Left), native(Right));
		let FocusOnOpen = Cx.global::<LookSettings>().look_focus_on_open;
		if Self::with_active(Cx, |V, W, Cx| {
			V.set_pair(Left.clone(), Right.clone(), W, Cx);
			if FocusOnOpen {
				W.activate_window();
			}
			if !V.topmost {
				fw_win::look::win::raise_without_focus(V.hwnd);
			}
		})
		.is_some()
		{
			return;
		}
		Self::open(Left, ShowOpts::default(), Some(Right), Cx);

	}

	pub fn close(Cx: &mut App) {

		Self::with_active(Cx, |_, W, _| W.remove_window());
		Self::global(Cx).active = None;
		Self::report_windows(Cx);

	}

	pub fn release_drive(Letter: char, Cx: &mut App) {

		if Self::current_path(Cx).is_some_and(|P| crate::workspace::on_drive(&P, Letter)) {
			Self::close(Cx);
		}
		let Pinned = std::mem::take(&mut Self::global(Cx).pinned);
		let mut Kept = Vec::new();
		for h in Pinned {
			let Gone = h.update(Cx, |V, W, _| crate::workspace::on_drive(&V.path, Letter).then(|| W.remove_window())).ok().flatten().is_some();
			if !Gone {
				Kept.push(h);
			}
		}
		Self::global(Cx).pinned = Kept;
		Self::report_windows(Cx);

	}

	pub fn reload(Cx: &mut App) {
		Self::with_active(Cx, |V, W, Cx| V.reload(W, Cx));
	}

	pub fn fullscreen(Cx: &mut App) {
		Self::with_active(Cx, |_, W, _| W.toggle_fullscreen());
	}

	pub fn switch(Path: PathBuf, Cx: &mut App) {

		let Path = native(Path);
		if Self::current_path(Cx).as_ref() == Some(&Path) {
			return;
		}
		Self::with_active(Cx, |V, W, Cx| V.set_path(Path, W, Cx));

	}

	pub fn show_after_delete(Path: PathBuf, Cx: &mut App) {

		let Path = native(Path);
		Self::with_active(Cx, |V, W, Cx| {
			V.set_path(Path, W, Cx);
			W.activate_window();
		});

	}

	pub fn run_and_close(Cx: &mut App) {

		if let Some(P) = Self::current_path(Cx) {
			fw_win::sta::run(move |_| {
				crate::open_rules_page::follow_file();
				if let Err(E) = fw_win::openrules::open(&P) {
					log::warn!("look run: {E:#}");
				}
			});
		}
		Self::close(Cx);

	}

	pub fn pin_current(Cx: &mut App) {

		let Some(h) = Self::global(Cx).active.take() else { return };
		if h
			.update(Cx, |V, _, Cx| {
				V.pinned = true;
				Cx.notify();
			})
			.is_ok()
		{
			Self::global(Cx).pinned.push(h);
		}
		Self::report_windows(Cx);

	}

	pub fn toggle_pin(Handle: AnyWindowHandle, Cx: &mut App) {

		let Some(h) = Handle.downcast::<LookWindow>() else { return };
		let M = Self::global(Cx);
		if matches!(
			toggle_membership(&mut M.active, &mut M.pinned, h, |h: &WindowHandle<LookWindow>| h.window_id()),
			Toggle::Untracked
		) {
			return;
		}
		let Actives: Vec<_> = Self::global(Cx).active.iter().copied().collect();
		let Pinneds: Vec<_> = Self::global(Cx).pinned.iter().copied().collect();
		for h in Actives {
			let _ = h.update(Cx, |V, _, Cx| {
				V.pinned = false;
				Cx.notify();
			});
		}
		for h in Pinneds {
			let _ = h.update(Cx, |V, _, Cx| {
				V.pinned = true;
				Cx.notify();
			});
		}
		Self::report_windows(Cx);

	}

	pub fn is_visible(Cx: &mut App) -> bool {
		Self::with_active(Cx, |_, _, _| ()).is_some()
	}

	pub fn toggle_action_for(Cx: &mut App) -> ToggleAction {

		let Some(Hwnd) = Self::with_active(Cx, |V, _, _| V.hwnd) else {
			return ToggleAction::Open;
		};
		let Minimized = fw_win::window::is_minimized(Hwnd);
		if Minimized {
			return toggle_action(true, true, false, None, None, None);
		}
		let Front = fw_win::window::foreground();
		let IsForeground = Front == 0 || Front == Hwnd;
		let AboveForeground = if IsForeground { None } else { fw_win::window::is_above(Hwnd, Front) };
		let (PreviewRect, FrontRect) = if AboveForeground == Some(false) {
			(fw_win::window::rect_of(Hwnd), fw_win::window::rect_of(Front))
		} else {
			(None, None)
		};
		toggle_action(true, false, IsForeground, AboveForeground, PreviewRect, FrontRect)

	}

	pub fn current_path(Cx: &mut App) -> Option<PathBuf> {
		Self::with_active(Cx, |V, _, _| V.path.clone())
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleAction {
	Open,
	Raise,
	Close,
}

fn toggle_action(
	Open: bool,
	Minimized: bool,
	IsForeground: bool,
	AboveForeground: Option<bool>,
	PreviewRect: Option<[i32; 4]>,
	FrontRect: Option<[i32; 4]>,
) -> ToggleAction {

	if !Open {
		return ToggleAction::Open;
	}
	if Minimized {
		return ToggleAction::Raise;
	}
	if !IsForeground && AboveForeground == Some(false) {
		if let (Some(A), Some(B)) = (PreviewRect, FrontRect) {
			if rects_overlap(A, B) {
				return ToggleAction::Raise;
			}
		}
	}
	ToggleAction::Close

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Toggle {
	Pinned,
	Unpinned,
	Untracked,
}

fn rects_overlap(A: [i32; 4], B: [i32; 4]) -> bool {
	A[0] < B[2] && B[0] < A[2] && A[1] < B[3] && B[1] < A[3]
}

fn toggle_membership<H, I>(Active: &mut Option<H>, Pinned: &mut Vec<H>, Handle: H, IdOf: impl Fn(&H) -> I) -> Toggle
where
	H: Copy + PartialEq,
	I: PartialEq,
{

	let Id = IdOf(&Handle);
	if let Some(Pos) = Pinned.iter().position(|h| IdOf(h) == Id) {
		Pinned.remove(Pos);
		if let Some(Old) = Active.take() {
			if IdOf(&Old) != Id {
				Pinned.push(Old);
			}
		}
		*Active = Some(Handle);
		return Toggle::Unpinned;
	}
	if Active.is_some_and(|h| IdOf(&h) == Id) {
		Pinned.push(Handle);
		*Active = None;
		return Toggle::Pinned;
	}
	Toggle::Untracked

}

#[cfg(test)]
mod tests {
	use super::{Toggle, ToggleAction, rects_overlap, toggle_action, toggle_membership};

	fn id(N: &u64) -> u64 {
		*N
	}

	#[test]
	fn pinning_twice_unpins_the_same_window() {

		let (mut Active, mut Pinned) = (Some(1u64), Vec::new());
		assert_eq!(toggle_membership(&mut Active, &mut Pinned, 1, id), Toggle::Pinned);
		assert_eq!((Active, Pinned.as_slice()), (None, [1].as_slice()));
		assert_eq!(toggle_membership(&mut Active, &mut Pinned, 1, id), Toggle::Unpinned);
		assert_eq!((Active, Pinned.as_slice()), (Some(1), [].as_slice()));

	}

	#[test]
	fn unpinning_a_pinned_window_pins_the_active_one_in_its_place() {

		let (mut Active, mut Pinned) = (Some(2u64), vec![1u64]);
		assert_eq!(toggle_membership(&mut Active, &mut Pinned, 1, id), Toggle::Unpinned);
		assert_eq!((Active, Pinned.as_slice()), (Some(1), [2].as_slice()));

	}

	#[test]
	fn a_window_the_manager_does_not_track_changes_nothing() {

		let (mut Active, mut Pinned) = (Some(2u64), vec![1u64]);
		assert_eq!(toggle_membership(&mut Active, &mut Pinned, 9, id), Toggle::Untracked);
		assert_eq!((Active, Pinned.as_slice()), (Some(2), [1].as_slice()));

	}

	#[test]
	fn rectangles_overlap_only_when_they_share_area() {

		assert!(rects_overlap([0, 0, 100, 100], [50, 50, 150, 150]));
		assert!(rects_overlap([0, 0, 200, 200], [50, 50, 60, 60]));
		assert!(!rects_overlap([0, 0, 100, 100], [100, 0, 200, 100]));
		assert!(!rects_overlap([0, 0, 100, 100], [0, 100, 100, 200]));
		assert!(!rects_overlap([0, 0, 100, 100], [200, 200, 300, 300]));

	}

	#[test]
	fn toggle_raises_covered_or_minimized_preview_and_closes_visible_one() {

		let Front = Some([0, 0, 1200, 800]);
		let Overlapping = Some([100, 100, 600, 500]);
		let Beside = Some([1200, 100, 1700, 500]);
		let Offscreen = Some([-32000, -32000, -31840, -31972]);

		assert_eq!(toggle_action(false, false, false, None, None, None), ToggleAction::Open);
		assert_eq!(toggle_action(true, true, false, Some(false), Offscreen, Front), ToggleAction::Raise);
		assert_eq!(toggle_action(true, true, true, None, Offscreen, Front), ToggleAction::Raise);
		assert_eq!(toggle_action(true, false, false, Some(false), Overlapping, Front), ToggleAction::Raise);
		assert_eq!(toggle_action(true, false, false, Some(false), Beside, Front), ToggleAction::Close);
		assert_eq!(toggle_action(true, false, false, Some(true), Overlapping, Front), ToggleAction::Close);
		assert_eq!(toggle_action(true, false, true, None, Overlapping, Front), ToggleAction::Close);
		assert_eq!(toggle_action(true, false, false, None, Overlapping, Front), ToggleAction::Close);

	}
}
