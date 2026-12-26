use super::Question;
use crate::prompt::{self, Body, Button, Kind};
use crate::select_box::{Choice, select_box_fill};
use crate::theme::Palette;
use crate::t;
use fw_ui::input::{InputEvent, InputState};
use fw_ui::v_flex;
use gpui::*;
use std::cell::RefCell;
use std::rc::Rc;

struct Field {
	question: Rc<Question>,
	input: Entity<InputState>,
	guide: bool,
	_sub: Subscription,
}

fn label(Value: &str, Help: &str) -> String {
	if Help.is_empty() { Value.to_string() } else { format!("{Help} ({Value})") }
}

impl Render for Field {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Q = &self.question;
		let mut Form = v_flex().gap_2().w_full();
		if Q.retry {
			Form = Form.child(div().text_sm().text_color(P.danger).child(t!("Sağlayıcı yanıtı kabul etmedi. Tekrar deneyin.")));
		}
		if !Q.help.is_empty() {
			Form = Form.child(div().id("hyperdrive-help").max_h(px(160.)).overflow_y_scroll()
				.text_sm().text_color(P.text_secondary).child(Q.help.clone()));
		}
		if self.guide {
			Form = Form.child(div().id("hyperdrive-guide").cursor_pointer().text_sm().text_color(P.accent)
				.child(t!("rclone'un Google Drive kılavuzunu aç"))
				.on_click(|_, _, Cx| {
					Cx.background_spawn(async {
						let _ = fw_win::shell::open(std::path::Path::new("https://rclone.org/drive/#making-your-own-client-id"));
					}).detach();
				}));
		}
		let Name = if Q.required { format!("{} *", Q.name) } else { Q.name.clone() };
		Form = Form.child(div().text_sm().child(Name));
		if !Q.examples.is_empty() && !Q.masked {
			let Input = self.input.clone();
			let Value = Input.read(Cx).value().to_string();
			let Examples = Q.clone();
			let Current = Examples.examples.iter().find(|(V, _)| *V == Value)
				.map(|(V, H)| label(V, H)).unwrap_or_else(|| t!("Seçenekler").into());
			Form = Form.child(select_box_fill("hyperdrive-options", &P, Current, 32., move |_| {
				Examples.examples.iter().map(|(V, H)| {
					let Input = Input.clone();
					let Selected = *V == Value;
					let Answer = V.clone();
					Choice::new(label(V, H), Selected, move |W, Cx| {
						Input.update(Cx, |S, Cx| S.set_value(Answer.clone(), W, Cx));
					})
				}).collect()
			}));
		}
		Form.child(prompt::text_box(&self.input, Q.masked, None, P.accent, &P))

	}
}

pub(super) fn ask(
	Question: Question, Guide: bool,
	Answer: impl Fn(String, &mut Window, &mut App) -> Result<(), String> + 'static,
	Window: &mut Window, Cx: &mut App,
) {

	let Question = Rc::new(Question);
	let Field = Question.clone();
	let Made: Rc<RefCell<Option<Entity<InputState>>>> = Rc::default();
	let Slot = Made.clone();
	let body: prompt::MakeBody = Box::new(move |Submit, Window, Cx| {
		let Input = Cx.new(|Cx| InputState::new(Window, Cx).masked(Field.masked).default_value(Field.default.clone()));
		*Slot.borrow_mut() = Some(Input.clone());
		let View = Cx.new(|Cx| {
			let Sub = Cx.subscribe_in(&Input, Window, move |_: &mut Field, _, Ev: &InputEvent, W, Cx| {
				if let InputEvent::PressEnter { .. } = Ev { Submit(W, Cx); }
				Cx.notify();
			});
			Field { question: Field, input: Input.clone(), guide: Guide, _sub: Sub }
		});
		let Keys = Input.clone();
		Body {
			view: View.into(),
			has_keys: Rc::new(move |W, Cx| Keys.read(Cx).focus_handle(Cx).is_focused(W)),
			enter: Rc::new(move |_, W, Cx| W.focus(&Input.read(Cx).focus_handle(Cx), Cx)),
		}
	});
	let IsOk = Button::new(t!("Devam"), Kind::Primary, move |_, W, Cx| {
		let Some(Input) = Made.borrow().clone() else { return Ok(()) };
		let Value = Input.read(Cx).value().to_string();
		if !Question.valid(&Value) {
			return Err(if Value.is_empty() { t!("Bu alan zorunludur.") } else { t!("Listeden bir değer seçin.") }.into());
		}
		Answer(Value, W, Cx)
	});
	prompt::show_form(super::title(), None, body, vec![IsOk, Button::cancel()], Window, Cx);

}
