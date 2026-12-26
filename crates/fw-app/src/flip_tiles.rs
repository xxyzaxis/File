use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::*;
use fw_core::Entry;

use crate::theme::Palette;

const REST: Duration = Duration::from_millis(140);
const STEPS: f32 = 120.0;

struct Hovered {
	path: PathBuf,
	view: EntityId,
	serial: u64,
	open: bool,
	drawn: Rc<Cell<(f32, f32)>>,
	side: Rc<Cell<u32>>,
	pointer: f32,
	shown: Option<(i32, Arc<RenderImage>)>,
	busy: bool,
	none: bool,
}

#[derive(Default)]
struct State {
	hovered: Option<Hovered>,
	serial: u64,
}
impl Global for State {}

pub fn is_video(E: &Entry) -> bool {
	!E.is_dir() && !E.is_cloud_placeholder() && crate::icons::category(E) == crate::icons::Category::Video && crate::video_thumb::handles(Path::new(&*E.name))
}

pub fn over(path: &Path, Visual: AnyElement, Width: Pixels, Height: Pixels, P: &Palette, Cx: &mut App) -> AnyElement {

	let Some(H) = Cx.default_global::<State>().hovered.as_ref().filter(|H| H.path == path) else { return Visual };
	let (Drawn, Side) = (H.drawn.clone(), H.side.clone());
	let Picture = H.shown.as_ref().map(|(_, Im)| Im.clone());
	let Place = Picture.is_some().then(|| H.step() as f32 / STEPS);
	let Measure = canvas(
		|_, _, _| {},
		move |Bounds, _, Window, _| {
			Drawn.set((f32::from(Bounds.origin.x), f32::from(Bounds.size.width)));
			Side.set((f32::from(Bounds.size.width.max(Bounds.size.height)) * Window.scale_factor()).ceil() as u32);
		},
	)
	.absolute()
	.size_full();
	let Accent = P.accent;
	let path = path.to_path_buf();
	div()
		.relative()
		.w(Width)
		.h(Height)
		.flex()
		.flex_shrink_0()
		.items_center()
		.justify_center()
		.overflow_hidden()
		.child(Measure)
		.on_mouse_move(move |Ev: &MouseMoveEvent, _, Cx| pointer_moved(&path, f32::from(Ev.position.x), Cx))
		.map(|D| match Picture {
			Some(Im) => D.child(img(Im).size_full().object_fit(ObjectFit::Contain)),
			None => D.child(Visual),
		})
		.when_some(Place, |D, Place| {
			D.child(
				div().absolute().left_0().bottom_0().w_full().h(px(3.0f32)).rounded_full().bg(gpui::black().opacity(0.45)).child(
					div().h_full().w(relative(Place)).rounded_full().bg(Accent),
				),
			)
		})
		.into_any_element()

}

pub fn enter(path: PathBuf, X: f32, View: EntityId, Cx: &mut App) {

	if Cx.default_global::<State>().hovered.as_ref().is_some_and(|H| H.path == path) {
		return;
	}
	stop(Cx);
	let St = Cx.default_global::<State>();
	St.serial += 1;
	let Serial = St.serial;
	St.hovered = Some(Hovered {
		path,
		view: View,
		serial: Serial,
		open: false,
		drawn: Rc::default(),
		side: Rc::default(),
		pointer: X,
		shown: None,
		busy: false,
		none: false,
	});
	Cx.notify(View);
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(REST).await;
		Cx.update(|Cx| {
			let Some(H) = current(Serial, Cx) else { return };
			H.open = true;
			next_frame(Serial, Cx);
		});
	})
	.detach();

}

pub fn leave(path: &Path, Cx: &mut App) {
	if Cx.default_global::<State>().hovered.as_ref().is_some_and(|H| H.path == path) {
		stop(Cx);
	}
}

pub fn stop(Cx: &mut App) {

	let Some(H) = Cx.default_global::<State>().hovered.take() else { return };
	release(H.shown.map(|(_, Im)| Im), Cx);
	Cx.notify(H.view);

}

fn current(Serial: u64, Cx: &mut App) -> Option<&mut Hovered> {
	Cx.default_global::<State>().hovered.as_mut().filter(|H| H.serial == Serial)
}

fn pointer_moved(path: &Path, X: f32, Cx: &mut App) {

	let Some(H) = Cx.default_global::<State>().hovered.as_mut().filter(|H| H.path == path) else { return };
	H.pointer = X;
	if !H.open {
		return;
	}
	let Serial = H.serial;
	next_frame(Serial, Cx);

}

impl Hovered {
	fn step(&self) -> i32 {

		let (Left, Width) = self.drawn.get();
		video_step(self.pointer, Left, Width)

	}
}

fn video_step(X: f32, Left: f32, Width: f32) -> i32 {

	if Width <= 0.0 {
		return 0;
	}
	(((X - Left) / Width).clamp(0.0, 1.0) * STEPS).round() as i32

}

fn next_frame(Serial: u64, Cx: &mut App) {

	let Some(H) = current(Serial, Cx) else { return };
	let Step = H.step();
	if H.busy || H.none || H.shown.as_ref().is_some_and(|(S, _)| *S == Step) {
		return;
	}
	H.busy = true;
	let (path, Side, Place) = (H.path.clone(), H.side.get().clamp(96, 1024), Step as f32 / STEPS);
	Cx.spawn(async move |Cx| {
		let Got = Cx.background_spawn(async move { crate::video_thumb::frame(&path, Side, Place).and_then(|B| crate::image_cache::to_render_image(&B)) }).await;
		Cx.update(|Cx| {
			let Some(H) = current(Serial, Cx) else { return };
			H.busy = false;
			H.none = Got.is_none();
			let View = H.view;
			let Some(Im) = Got else { return };
			let Old = H.shown.replace((Step, Im));
			release(Old.map(|(_, Im)| Im), Cx);
			Cx.notify(View);
			next_frame(Serial, Cx);
		});
	})
	.detach();

}

fn release(Picture: Option<Arc<RenderImage>>, Cx: &mut App) {
	if let Some(Im) = Picture {
		Cx.defer(move |Cx| Cx.drop_image(Im, None));
	}
}

#[cfg(test)]
mod tests {
	use super::{STEPS, is_video, video_step};

	#[test]
	fn a_video_goes_from_edge_to_edge() {

		assert_eq!(video_step(100.0, 100.0, 200.0), 0);
		assert_eq!(video_step(200.0, 100.0, 200.0), (STEPS / 2.0) as i32);
		assert_eq!(video_step(900.0, 100.0, 200.0), STEPS as i32);
		assert_eq!(video_step(150.0, 0.0, 0.0), 0, "not drawn yet");

	}

	#[test]
	fn only_videos_move() {

		let File = |Name: &str| fw_core::Entry::new(Name, fw_core::EntryKind::File, 1, 0, 0, 0);
		assert!(is_video(&File("a.mp4")) && !is_video(&File("a.png")));
		assert!(!is_video(&fw_core::Entry::new("a.mp4", fw_core::EntryKind::Dir, 0, 0, 0, 0)));

	}
}
