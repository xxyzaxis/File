use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use fw_ui::input::InputState;
use gpui::*;
use fw_core::rename::RenameError;

use crate::prompt::{Body, Button, Kind};
use crate::t;
use crate::theme::Palette;

#[derive(Debug, PartialEq)]
pub(crate) enum ListError {
	Empty,
	Bad(String, RenameError),
}

pub(crate) fn names_from_text(Text: &str) -> Result<Vec<String>, ListError> {

	let mut Names: Vec<String> = Vec::new();
	for Line in Text.lines() {
		let Name = Line.trim();
		if Name.is_empty() {
			continue;
		}
		fw_core::rename::validate(Name).map_err(|E| ListError::Bad(Name.to_string(), E))?;
		let Key = Name.to_lowercase();
		if !Names.iter().any(|N| N.to_lowercase() == Key) {
			Names.push(Name.to_string());
		}
	}
	if Names.is_empty() { Err(ListError::Empty) } else { Ok(Names) }

}

fn say(E: &ListError) -> String {
	match E {
		ListError::Empty => t!("Her satıra bir klasör adı yazın.").to_string(),
		ListError::Bad(Name, Why) => format!("{Name}: {Why}"),
	}
}

struct Names {
	names: Entity<InputState>,
}

impl Render for Names {
	fn render(&mut self, Window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		crate::text_menu::textarea(&self.names, &Palette::for_window(Window), None)
	}
}

pub(crate) fn show(Dir: PathBuf, Done: Rc<dyn Fn(&mut App)>, Window: &mut Window, Cx: &mut App) {

	let Names: Rc<std::cell::RefCell<Option<Entity<InputState>>>> = Rc::default();
	let Made = Names.clone();
	let body: crate::prompt::MakeBody = Box::new(move |_submit, Window, Cx| {
		let State = Cx.new(|Cx| InputState::new(Window, Cx).rows(8).placeholder(t!("Her satıra bir ad")));
		let Handle = State.read(Cx).focus_handle(Cx);
		Window.focus(&Handle, Cx);
		*Made.borrow_mut() = Some(State.clone());
		let View = Cx.new(|_| Names { names: State.clone() });
		let (Keys, Enter) = (State.clone(), State);
		Body {
			view: View.into(),
			has_keys: Rc::new(move |Window: &Window, Cx: &App| Keys.read(Cx).focus_handle(Cx).is_focused(Window)),
			enter: Rc::new(move |_first: bool, Window: &mut Window, Cx: &mut App| {
				let Handle = Enter.read(Cx).focus_handle(Cx);
				Window.focus(&Handle, Cx);
			}),
		}
	});
	let Shown = fw_core::history::display_name(&Dir);
	let Create = Button::new(t!("Oluştur"), Kind::Primary, move |_, _, Cx| {
		let Some(State) = Names.borrow().clone() else { return Ok(()) };
		let Text = State.read(Cx).value().to_string();
		let List = names_from_text(&Text).map_err(|E| say(&E))?;
		make(Dir.clone(), List, Done.clone(), Cx);
		Ok(())
	});
	crate::prompt::show_form(t!("Listeden klasörler"), Some(t!("Klasörler burada oluşturulur: {dir}").replace("{dir}", &Shown)), body, vec![Create, Button::cancel()], Window, Cx);

}

fn make(Dir: PathBuf, List: Vec<String>, Done: Rc<dyn Fn(&mut App)>, Cx: &mut App) {

	let Made: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
	let (WorkMade, EndMade) = (Made.clone(), Made);
	crate::status_center::start_with(
		Cx,
		t!("Yeni klasörler").to_string(),
		move |_| {
			for Name in &List {
				let Path = fw_win::fileops::new_folder(&Dir, Name)?;
				WorkMade.lock().unwrap().push(Path);
			}
			Ok(true)
		},
		Some(Box::new(move |_, Cx| {
			let Paths = std::mem::take(&mut *EndMade.lock().unwrap());
			if !Paths.is_empty() {
				crate::undo::push(crate::undo::UndoOp::CreatedAll { paths: Paths });
			}
			Done(Cx);
		})),
	);

}

#[cfg(test)]
mod tests {
	use super::{ListError, names_from_text};
	use fw_core::rename::RenameError;

	#[test]
	fn each_line_is_a_name_with_its_spaces_and_without_its_edges() {

		assert_eq!(names_from_text("Photos 2026\n  Tax papers  \r\n\n\nReceipts\n"), Ok(vec!["Photos 2026".into(), "Tax papers".into(), "Receipts".into()]));
		assert_eq!(names_from_text("one"), Ok(vec!["one".into()]));

	}

	#[test]
	fn a_name_given_twice_is_made_once() {
		assert_eq!(names_from_text("Music\nmusic\nMUSIC\nVideos"), Ok(vec!["Music".into(), "Videos".into()]));
	}

	#[test]
	fn a_list_with_a_bad_name_makes_nothing() {

		assert_eq!(names_from_text("fine\na/b\nalso fine"), Err(ListError::Bad("a/b".into(), RenameError::InvalidChars)));
		assert_eq!(names_from_text("CON"), Err(ListError::Bad("CON".into(), RenameError::Reserved)));
		assert_eq!(names_from_text("dots..."), Err(ListError::Bad("dots...".into(), RenameError::TrailingDotSpace)));

	}

	#[test]
	fn a_list_without_a_name_is_empty() {

		assert_eq!(names_from_text(""), Err(ListError::Empty));
		assert_eq!(names_from_text("  \n\t\n"), Err(ListError::Empty));

	}
}
