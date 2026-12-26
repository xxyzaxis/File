use std::sync::Arc;

use gpui::*;
use fw_core::desktop::geom::Rect;
use fw_win::snip::geom::{self, Pt};
use fw_win::snip::model::{self, Outcome};

use super::{State, plan};

pub struct OverlayView {
	ix: usize,
	state: Entity<State>,
	image: Arc<RenderImage>,
	last: Option<Pt>,
	pointer: Option<Point<Pixels>>,
	_sub: Subscription,
}

impl OverlayView {
	pub fn new(Ix: usize, state: Entity<State>, Image: Arc<RenderImage>, Cx: &mut Context<Self>) -> Self {

		let Sub = Cx.observe(&state, |_, _, Cx| Cx.notify());
		OverlayView { ix: Ix, state, image: Image, last: None, pointer: None, _sub: Sub }

	}

	pub fn release_picture(&mut self, Window: &mut Window) {
		let _ = Window.drop_image(self.image.clone());
	}

	fn to_screen(&self, Pos: Point<Pixels>, Cx: &App) -> Pt {

		let M = self.state.read(Cx).model.monitors()[self.ix];
		geom::to_screen(&M, (f32::from(Pos.x), f32::from(Pos.y)))

	}

	fn moved(&mut self, Pos: Point<Pixels>, Cx: &mut Context<Self>) {

		if self.pointer != Some(Pos) {
			self.pointer = Some(Pos);
			Cx.notify();
		}
		let P = self.to_screen(Pos, Cx);
		if self.last == Some(P) {
			return;
		}
		self.last = Some(P);
		self.state.update(Cx, |S, Cx| {
			S.model.pointer_moved(P);
			Cx.notify();
		});

	}

	fn pressed(&mut self, Pos: Point<Pixels>, Cx: &mut Context<Self>) {

		let P = self.to_screen(Pos, Cx);
		self.last = Some(P);
		self.state.update(Cx, |S, Cx| {
			S.model.press(P);
			Cx.notify();
		});

	}

	fn released(&mut self, Pos: Point<Pixels>, Cx: &mut Context<Self>) {

		let P = self.to_screen(Pos, Cx);
		self.last = Some(P);
		let Outcome = self.state.update(Cx, |S, Cx| {
			let O = S.model.release(P);
			Cx.notify();
			O
		});
		match Outcome {
			Outcome::Take(Region) => Cx.defer(move |Cx| super::take(Region, Cx)),
			Outcome::Cancel => Cx.defer(super::cancel),
			Outcome::Pending => {}
		}

	}

	fn cancelled(&mut self, Cx: &mut Context<Self>) {

		self.state.update(Cx, |S, _| {
			S.model.cancel();
		});
		Cx.defer(super::cancel);

	}
}

fn accent() -> Hsla {
	rgb(fw_win::accent::color()).into()
}

impl Render for OverlayView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let Size = Window.viewport_size();
		let (W, H) = (f32::from(Size.width), f32::from(Size.height));
		let (M, Target, Limit, Mode) = {
			let St = self.state.read(Cx);
			(St.model.monitors()[self.ix], St.model.highlight(), St.model.limit(), St.model.mode())
		};
		let Hole = Target.map(|R| geom::to_local(&M, R));
		let Dim: Hsla = hsla(0.0, 0.0, 0.0, 0.5f32);

		let mut Root = div()
			.id(("snip-overlay", self.ix))
			.font_family(super::ui_font(Cx))
			.relative()
			.size_full()
			.overflow_hidden()
			.bg(black())
			.cursor_crosshair()
			.child(img(self.image.clone()).absolute().top_0().left_0().size_full().object_fit(ObjectFit::Fill));
		for (X, Y, Sw, Sh) in plan::dim_strips(W, H, Hole) {
			Root = Root.child(div().absolute().left(px(X)).top(px(Y)).w(px(Sw)).h(px(Sh)).bg(Dim));
		}
		if let Some((X, Y, Hw, Hh)) = Hole.and_then(|R| plan::clip_to(R, W, H)) {
			let Outline = div().absolute().left(px(X)).top(px(Y)).w(px(Hw)).h(px(Hh)).border_color(accent());
			Root = Root.child(if Mode == model::Mode::Window { Outline.border_4() } else { Outline.border_1() });
		}
		if let Some(R) = Target {
			let Text = plan::size_text(R.width(), R.height());
			let Lw = (plan::label_width(Text.chars().count()) * M.scale).round() as i32;
			let Lh = (plan::LABEL_H * M.scale).round() as i32;
			let At = model::label_place(R, (Lw, Lh), &Limit);
			if self.state.read(Cx).model.monitors().get(self.ix).is_some_and(|Mm| Mm.rect.contains(At.0, At.1)) {
				let (Lx, Ly, ..) = geom::to_local(&M, Rect::new(At.0, At.1, At.0 + 1, At.1 + 1));
				Root = Root.child(
					div()
						.absolute()
						.left(px(Lx))
						.top(px(Ly))
						.h(px(plan::LABEL_H))
						.w(px(plan::label_width(Text.chars().count())))
						.flex()
						.items_center()
						.justify_center()
						.rounded(px(6.))
						.bg(hsla(0.0, 0.0, 0.0, 0.78))
						.text_color(hsla(0.0, 0.0, 1.0, 0.95))
						.text_size(px(12.5))
						.child(Text),
				);
			}
		}
		if let Some(At) = self.pointer {
			Root = Root.children(cross_at(At));
		}
		Root.on_mouse_move(Cx.listener(|This, Ev: &MouseMoveEvent, _, Cx| This.moved(Ev.position, Cx)))
			.on_hover(Cx.listener(|This, Hovered: &bool, _, Cx| {
				if !*Hovered && This.pointer.take().is_some() {
					Cx.notify();
				}
			}))
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(|This, Ev: &MouseDownEvent, _, Cx| {
					This.pressed(Ev.position, Cx);
				}),
			)
			.on_mouse_down(MouseButton::Right, Cx.listener(|This, _: &MouseDownEvent, _, Cx| This.cancelled(Cx)))
			.on_mouse_up(MouseButton::Left, Cx.listener(|This, Ev: &MouseUpEvent, _, Cx| This.released(Ev.position, Cx)))
			.on_mouse_up_out(MouseButton::Left, Cx.listener(|This, Ev: &MouseUpEvent, _, Cx| This.released(Ev.position, Cx)))

	}
}

fn cross_at(At: Point<Pixels>) -> Vec<Div> {

	let (X, Y) = (f32::from(At.x).round(), f32::from(At.y).round());
	let Edge = hsla(0.0, 0.0, 0.0, 0.65);
	let Line = hsla(0.0, 0.0, 1.0, 0.95);
	let Bar = |Left: f32, Top: f32, W: f32, H: f32, C: Hsla| div().absolute().left(px(Left)).top(px(Top)).w(px(W)).h(px(H)).bg(C);
	let A = 11.0f32;
	vec![
		Bar(X - A - 1.0, Y - 1.0, 2.0 * A + 3.0, 3.0, Edge),
		Bar(X - 1.0, Y - A - 1.0, 3.0, 2.0 * A + 3.0, Edge),
		Bar(X - A, Y, 2.0 * A + 1.0, 1.0, Line),
		Bar(X, Y - A, 1.0, 2.0 * A + 1.0, Line),
	]

}
