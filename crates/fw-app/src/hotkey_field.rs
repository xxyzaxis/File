use std::rc::Rc;

use gpui::*;
use fw_core::hotkey::{self, Decision, Held, Refusal};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::t;
use crate::theme::{self, Palette};

type OnKey = Rc<dyn Fn(Decision, &mut Window, &mut App)>;

#[derive(Default)]
struct Armed(Option<(WeakFocusHandle, OnKey)>);
impl Global for Armed {}

pub struct HotkeyState {
	pub focus: FocusHandle,
	pub message: Option<&'static str>,
	focused: bool,
	_subs: Vec<Subscription>,
}

impl HotkeyState {
	pub fn new<T: 'static>(Window: &mut Window, Cx: &mut Context<T>) -> Self {

		let Focus = Cx.focus_handle();
		let Subs = vec![Cx.on_focus(&Focus, Window, |_, _, Cx| Cx.notify()), Cx.on_focus_out(&Focus, Window, |_, _, _, Cx| Cx.notify())];
		Self { focus: Focus, message: None, focused: false, _subs: Subs }

	}

	pub fn sync(&mut self, Window: &Window) {

		self.focused = self.focus.is_focused(Window);
		if !self.focused {
			self.message = None;
		}

	}
}

pub fn decide_keystroke(K: &Keystroke) -> Option<Decision> {

	let M = &K.modifiers;
	if (K.key == "tab" || K.key == "escape") && !M.control && !M.alt && !M.platform {
		return None;
	}
	let held = Held { ctrl: M.control, alt: M.alt, shift: M.shift, win: M.platform };
	Some(match hotkey::vk_from_key_name(&K.key) {
		Some(Vk) => hotkey::decide(Vk, held),
		None => Decision::Refused(Refusal::KeyNotAllowed),
	})

}

pub fn arm(Focus: &FocusHandle, OnKey: OnKey, Window: &mut Window, Cx: &mut App) {

	if Cx.try_global::<Armed>().is_none() {
		Cx.set_global(Armed::default());
		Cx.intercept_keystrokes(|Ev, Window, Cx| {
			let Some((Handle, OnKey)) = Cx.try_global::<Armed>().and_then(|A| A.0.clone()) else { return };
			let Some(Handle) = Handle.upgrade() else { return };
			if !Handle.is_focused(Window) {
				return;
			}
			let Some(Decision) = decide_keystroke(&Ev.keystroke) else { return };
			Cx.stop_propagation();
			OnKey(Decision, Window, Cx);
		})
		.detach();
	}
	Cx.global_mut::<Armed>().0 = Some((Focus.downgrade(), OnKey));
	Window.focus(Focus, Cx);

}

pub fn row(
	P: &Palette,
	State: &HotkeyState,
	Label: &'static str,
	Word: u16,
	OnPress: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {

	let Focused = State.focused;
	let Text = hotkey::text(Word);
	let (Shown, Dim) = match (Text.is_empty(), Focused) {
		(false, _) => (Text, false),
		(true, true) => (t!("Tuşlara basın…").to_string(), true),
		(true, false) => (t!("Yok").to_string(), true),
	};
	h_flex()
		.w_full()
		.gap_3()
		.items_start()
		.py(px(4.))
		.text_sm()
		.child(div().w(px(130.)).flex_shrink_0().h(px(30.)).flex().items_center().text_color(P.text_secondary).child(Label))
		.child(
			v_flex()
				.flex_1()
				.min_w_0()
				.gap_1()
				.child(
					div()
						.id("lnk-hotkey")
						.track_focus(&State.focus)
						.h(px(30.))
						.px_2()
						.flex()
						.items_center()
						.rounded(theme::RADIUS_SM)
						.bg(P.content_bg)
						.border_1()
						.border_color(if State.message.is_some() { P.danger } else if Focused { P.accent } else { P.border })
						.cursor_pointer()
						.when(Dim, |D| D.text_color(P.text_tertiary))
						.child(Shown)
						.on_mouse_down(MouseButton::Left, move |_, Window, Cx| {
							OnPress(Window, Cx);
							Cx.stop_propagation();
						}),
				)
				.when(Focused && State.message.is_none(), |D| D.child(div().text_xs().text_color(P.text_tertiary).child(t!("Silmek için Backspace"))))
				.children(State.message.map(|M| div().text_xs().text_color(P.danger).child(M))),
		)
		.into_any_element()

}
