use std::cell::{Cell, RefCell};
use std::rc::Rc;

use fw_ui::input::{InputEvent, InputState};
use fw_ui::v_flex;
use gpui::*;
use fw_win::ftp::Question;

use crate::folder_view::FolderView;
use crate::prompt::{Body, Button, Kind, text_box};
use crate::t;
use crate::theme::Palette;

struct Form {
	fields: Vec<Entity<InputState>>,
	_subs: Vec<Subscription>,
}

impl Form {
	fn new(WithName: bool, Submit: Rc<dyn Fn(&mut Window, &mut App)>, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let mut Fields = Vec::new();
		if WithName {
			Fields.push(Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Kullanıcı adı"))));
		}
		Fields.push(Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Parola")).masked(true)));
		let Subs = Fields
			.iter()
			.map(|I| {
				let Submit = Submit.clone();
				Cx.subscribe_in(I, Window, move |This: &mut Form, Input, Ev: &InputEvent, Window, Cx| {
					if let InputEvent::PressEnter { .. } = Ev {
						match This.fields.iter().position(|F| F == Input).and_then(|At| This.fields.get(At + 1)) {
							Some(Next) => Next.update(Cx, |S, Cx| S.focus(Window, Cx)),
							None => Submit(Window, Cx),
						}
					}
				})
			})
			.collect();
		Self { fields: Fields, _subs: Subs }

	}

	fn at(&self, Window: &Window, Cx: &App) -> Option<usize> {
		self.fields.iter().position(|I| I.read(Cx).focus_handle(Cx).is_focused(Window))
	}

	fn enter(&self, First: bool, Window: &mut Window, Cx: &mut Context<Self>) {
		if let Some(I) = if First { self.fields.first() } else { self.fields.last() } {
			I.update(Cx, |S, Cx| S.focus(Window, Cx));
		}
	}

	fn tab(&mut self, Step: isize, Window: &mut Window, Cx: &mut Context<Self>) {
		match self.at(Window, Cx).and_then(|I| I.checked_add_signed(Step)).and_then(|I| self.fields.get(I)) {
			Some(I) => I.update(Cx, |S, Cx| S.focus(Window, Cx)),
			None => Cx.propagate(),
		}
	}
}

impl Render for Form {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let (At, Last) = (self.at(Window, Cx), self.fields.len() - 1);
		v_flex()
			.id("ftp-login")
			.gap_2()
			.on_action(Cx.listener(|This, _: &crate::actions::DialogNext, Window, Cx| This.tab(1, Window, Cx)))
			.on_action(Cx.listener(|This, _: &crate::actions::DialogPrev, Window, Cx| This.tab(-1, Window, Cx)))
			.children(self.fields.iter().enumerate().map(|(I, F)| text_box(F, I == Last, None, if At == Some(I) { P.accent } else { P.border }, &P)))

	}
}

pub fn ask(Q: Question, View: WeakEntity<FolderView>, Window: &mut Window, Cx: &mut App) {

	let Title = match &Q.user {
		Some(User) => format!("{} — {User}@{}", t!("Parola"), Q.server),
		None => t!("Sign in to {server}").replace("{server}", &Q.server),
	};
	let Msg = match Q.refused.as_deref() {
		Some(Answer) if !Answer.is_empty() => format!("{}\n{Answer}", t!("The server did not accept this sign-in. Try again.")),
		Some(_) => t!("The server did not accept this sign-in. Try again.").to_string(),
		None => t!("The server asks for a sign-in. It is kept until foldwick closes and is not saved.").to_string(),
	};
	let Form: Rc<RefCell<Option<Entity<Form>>>> = Rc::default();
	let (Made, WithName) = (Form.clone(), Q.user.is_none());
	let body: crate::prompt::MakeBody = Box::new(move |Submit, Window, Cx| {
		let View = Cx.new(|Cx| Form::new(WithName, Submit, Window, Cx));
		*Made.borrow_mut() = Some(View.clone());
		let (Keys, Enter) = (View.clone(), View.clone());
		Body {
			view: View.into(),
			has_keys: Rc::new(move |Window: &Window, Cx: &App| Keys.read(Cx).at(Window, Cx).is_some()),
			enter: Rc::new(move |First: bool, Window: &mut Window, Cx: &mut App| Enter.update(Cx, |F, Cx| F.enter(First, Window, Cx))),
		}
	});
	let (Tx, Rx) = futures::channel::oneshot::channel::<()>();
	let Tx = Cell::new(Some(Tx));
	let OnOk = View.clone();
	let IsOk = Button::new(t!("Tamam"), Kind::Primary, move |_, _, Cx| {
		let Typed: Vec<String> = Form.borrow().iter().flat_map(|F| F.read(Cx).fields.iter().map(|I| I.read(Cx).value().to_string()).collect::<Vec<_>>()).collect();
		let (User, Password) = match (&Q.user, Typed.as_slice()) {
			(Some(User), [Password]) => (User.clone(), Password.clone()),
			(None, [User, Password]) if !User.trim().is_empty() => (User.trim().to_string(), Password.clone()),
			_ => return Err(t!("Enter a user name.").to_string()),
		};
		if let Some(Tx) = Tx.take() {
			let _ = Tx.send(());
		}
		fw_win::ftp::set_login(&Q.url, User, Password);
		let _ = OnOk.update(Cx, |V, Cx| V.refresh(Cx));
		Ok(())
	});
	crate::prompt::show_form(Title, Some(Msg), body, vec![IsOk, Button::cancel()], Window, Cx);
	Cx.spawn(async move |Cx| {
		if Rx.await.is_err() {
			crate::sftp_ask::cancelled(&View, Cx);
		}
	})
	.detach();

}
