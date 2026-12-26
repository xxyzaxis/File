use std::time::Instant;
use gpui::*;
use crate::{FluentBuilder as _, Theme, h_flex, v_flex, input::{NextField, PreviousField}, keys::{self, Answer},
	motion::fade, scrollbar::{Scrollbar, ScrollbarMode}, tokens::{self, BORDER, dialog, input, motion, radius, space, typography}};

pub struct Colors {
	pub card: Hsla,
	pub text: Hsla,
	pub border: Hsla,
	pub danger: Hsla,
	pub normal: [Hsla; 3],
	pub accent: [Hsla; 3],
	pub accent_text: Hsla,
}

pub trait Form: Focusable + Sized + 'static {
	fn body(&self, Window: &Window, Cx: &mut Context<Dialog<Self>>) -> (Div, Colors);
	fn field_row(&self, Window: &Window, Cx: &App) -> Option<usize>;
	fn submit(&self, Cx: &mut App) -> Result<(), &'static str>;
}

pub struct Dialog<F> {
	pub form: F,
	title: &'static str,
	cancel: &'static str,
	ok: &'static str,
	error: Option<&'static str>,
	scope: FocusHandle,
	cancel_focus: FocusHandle,
	ok_focus: FocusHandle,
	restore: Option<FocusHandle>,
	scroll: ScrollHandle,
	mode: ScrollbarMode,
	started: Instant,
	closing: Option<f32>,
	remove: Option<Box<dyn FnOnce(&mut App)>>,
}

impl<F: Form> Dialog<F> {
	pub fn open(Form: F, Title: &'static str, Cancel: &'static str, IsOk: &'static str, Mode: ScrollbarMode,
		Window: &mut Window, Cx: &mut App, Remove: impl FnOnce(&mut App) + 'static) -> AnyView {

		let Restore = Window.focused(Cx);
		Form.focus_handle(Cx).focus(Window, Cx);
		Cx.new(|Cx| Self {
			form: Form, title: Title, cancel: Cancel, ok: IsOk, mode: Mode, restore: Restore, error: None,
			scope: Cx.focus_handle(), cancel_focus: Cx.focus_handle().tab_stop(true), ok_focus: Cx.focus_handle().tab_stop(true),
			scroll: ScrollHandle::new(), started: Instant::now(), closing: None, remove: Some(Box::new(Remove)),
		}).into()

	}

	fn tab(&self, Back: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let First = self.form.focus_handle(Cx);
		if Back && (First.is_focused(Window) || self.scope.is_focused(Window)) {
			self.ok_focus.focus(Window, Cx);
		} else if !Back && (self.ok_focus.is_focused(Window) || self.scope.is_focused(Window)) {
			First.focus(Window, Cx);
		} else if Back {
			Window.focus_prev(Cx);
		} else {
			Window.focus_next(Cx);
		}
		if self.ok_focus.is_focused(Window) || self.cancel_focus.is_focused(Window) {
			return;
		}
		if let Some(Row) = self.form.field_row(Window, Cx) {
			self.scroll.scroll_to_item(Row);
		} else {
			self.scroll.scroll_to_bottom();
		}

	}

	fn answer(&mut self, answer: Answer, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.closing.is_some() { return; }
		if answer == Answer::Submit && let Err(Message) = self.form.submit(Cx) {
			self.error = Some(Message);
			Cx.notify();
			return;
		}
		if let Some(Handle) = self.restore.take().filter(|F| F.is_rendered(Window)) {
			Handle.focus(Window, Cx);
		} else {
			Window.blur(Cx);
		}
		let Animate = !Cx.reduce_motion() && (Cx.global::<Theme>().animations)();
		self.closing = Some(fade(0., 1., self.started.elapsed(), motion::STANDARD, Animate));
		self.started = Instant::now();
		if !Animate && let Some(Remove) = self.remove.take() {
			Remove(Cx);
		}
		Cx.notify();

	}

	fn key(&mut self, Event: &KeyDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		let Stroke = &Event.keystroke;
		let Default = Stroke.key == "enter" && (self.scope.is_focused(Window) || self.form.field_row(Window, Cx).is_some());
		if let Some(answer) = keys::answer(&Stroke.key, Stroke.modifiers.modified(), Event.is_held, Default) {
			Cx.stop_propagation();
			self.answer(answer, Window, Cx);
		}

	}

	fn button(&self, answer: Answer, Colors: &Colors, Cx: &Context<Self>) -> Stateful<Div> {

		let Primary = answer == Answer::Submit;
		let (Id, Label, Fills, Ink) = if Primary {
			("ok", self.ok, Colors.accent, Colors.accent_text)
		} else {
			("cancel", self.cancel, Colors.normal, Colors.text)
		};
		let [Rest, Hover, Pressed] = Fills;
		typography::BODY.apply(h_flex()).id(Id).role(Role::Button).aria_label(Label)
			.track_focus(if Primary { &self.ok_focus } else { &self.cancel_focus })
			.justify_center().h(input::FIELD_HEIGHT).px(space::LG).rounded(radius::SMALL)
			.border(BORDER).border_color(if Primary { Rest } else { Colors.border })
			.bg(Rest).text_color(Ink).cursor_pointer()
			.hover(|S| S.bg(Hover)).active(|S| S.bg(Pressed))
			.focus_visible(|S| S.border_color(Colors.text))
			.child(Label)
			.on_click(Cx.listener(move |This, _, Window, Cx| This.answer(answer, Window, Cx)))

	}
}

fn placement(View: Size<Pixels>, Margin: Pixels) -> (Point<Pixels>, Size<Pixels>) {

	let Width = dialog::WIDTH.min((View.width - Margin * 2.).max(px(0.)));
	let Height = (View.height - Margin * 2.).max(px(0.));
	(point((View.width - Width) / 2., View.height * dialog::TOP), size(Width, Height))

}

impl<F: Form> Render for Dialog<F> {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let theme = Cx.global::<Theme>();
		let Family = theme.font_family.clone();
		let Animate = !Cx.reduce_motion() && (theme.animations)();
		let Elapsed = self.started.elapsed();
		let Opacity = match self.closing {
			None => fade(0., 1., Elapsed, motion::STANDARD, Animate),
			Some(From) => fade(From, 0., Elapsed, motion::QUICK, Animate),
		};
		if self.closing.is_some() && Opacity == 0. {
			if let Some(Remove) = self.remove.take() { Cx.defer(Remove); }
			return div().into_any_element();
		}
		if self.closing.is_some() || Opacity < 1. { Window.request_animation_frame(); }

		let (Rows, Colors) = self.form.body(Window, Cx);
		let Margin = space::LG.to_pixels(Window.rem_size());
		let (mut Origin, Limit) = placement(Window.viewport_size(), Margin + Window.client_inset().unwrap_or_default());
		Origin.y -= Margin * (1. - Opacity);
		let Card = tokens::raised(typography::BODY.apply(v_flex()))
			.w(Limit.width).max_h(Limit.height).py(space::LG).gap(space::SM)
			.bg(Colors.card).border_color(Colors.border).font_family(Family).text_color(Colors.text)
			.child(typography::TITLE.apply(div()).px(space::LG).flex_none().child(self.title))
			.child(v_flex().relative().min_h_0()
				.child(Rows.id("fields").min_h_0().px(space::LG).overflow_y_scroll()
					.restrict_scroll_to_axis().track_scroll(&self.scroll))
				.child(Scrollbar::vertical("form-scroll", &self.scroll, self.mode)))
			.children(self.error.map(|Message| div().id("validation").role(Role::Alert).aria_label(Message)
				.when(Window.is_a11y_active(), |D| D.a11y_synthetic_children(|Builder| Builder.parent_node().set_live(accesskit::Live::Assertive)))
				.flex_none().px(space::LG).text_color(Colors.danger).child(Message)))
			.child(h_flex().justify_end().flex_none().gap(space::SM).pt(space::SM).px(space::LG)
				.child(self.button(Answer::Cancel, &Colors, Cx))
				.child(self.button(Answer::Submit, &Colors, Cx)));

		div().id("form-dialog").absolute().inset_0().occlude().bg(dialog::VEIL).opacity(Opacity)
			.role(Role::AlertDialog).aria_label(self.title)
			.when(Window.is_a11y_active(), |D| D.a11y_synthetic_children(|Builder| Builder.parent_node().set_modal()))
			.track_focus(&self.scope).tab_group().key_context(keys::CONTEXT)
			.on_action(Cx.listener(|This, _: &NextField, Window, Cx| This.tab(false, Window, Cx)))
			.on_action(Cx.listener(|This, _: &PreviousField, Window, Cx| This.tab(true, Window, Cx)))
			.on_key_down(Cx.listener(Self::key))
			.on_any_mouse_down(|_, Window, Cx| {
				Window.prevent_default();
				Cx.stop_propagation();
			})
			.child(anchored().position(Origin).snap_to_window_with_margin(Edges::all(Margin)).child(Card))
			.when(self.closing.is_some(), |D| D.child(div().absolute().inset_0().occlude()))
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::placement;
	use gpui::{point, px, size};

	#[test]
	fn the_card_keeps_its_width_and_offset_until_it_runs_out_of_room() {

		let (Origin, Limit) = placement(size(px(900.), px(800.)), px(16.));
		assert_eq!(Origin, point(px(200.), px(80.)));
		assert_eq!(Limit, size(px(500.), px(768.)));
		let (Origin, Limit) = placement(size(px(430.), px(320.)), px(20.));
		assert_eq!(Origin.x, px(20.));
		assert_eq!(Limit, size(px(390.), px(280.)));
		assert_eq!(placement(size(px(10.), px(10.)), px(16.)).1, size(px(0.), px(0.)));

	}
}
