use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fw_ui::input::{InputEvent, InputState};
use gpui::*;
use fw_ui::v_flex;
use fw_win::fileops::Transfer;

use crate::prompt::{Body, Button, Kind, text_box};
use crate::t;
use crate::theme::Palette;

pub(crate) fn item_names(Paths: &[PathBuf]) -> Vec<String> {
	Paths.iter().map(|P| fw_core::history::display_name(P)).collect()
}

pub(crate) fn target_from_text(Text: &str) -> Option<PathBuf> {

	let T = Text.trim().trim_matches('"').trim();
	(!T.is_empty()).then(|| PathBuf::from(T))

}

fn is_shell_target(P: &Path) -> bool {
	fw_core::hyperdrive::is_cloud(P) || P.to_string_lossy().starts_with("::") || fw_win::ftp::is_remote(P)
}

pub(crate) fn is_whole_target(P: &Path) -> bool {
	P.is_absolute() || is_shell_target(P)
}

struct Confirm {
	target: Option<Entity<InputState>>,
	names: Vec<SharedString>,
	focus: FocusHandle,
	_sub: Option<Subscription>,
}

impl Render for Confirm {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Target = self.target.as_ref().map(|I| {
			let Focused = I.read(Cx).focus_handle(Cx).is_focused(Window);
			div().w_full().child(text_box(I, false, None, if Focused { P.accent } else { P.border }, &P))
		});
		let mut List = v_flex()
			.id("tc-confirm-list")
			.w_full()
			.max_h(px(220.))
			.overflow_y_scroll()
			.rounded(crate::theme::RADIUS_SM)
			.border_1()
			.border_color(P.border)
			.bg(P.content_bg)
			.py_1();
		for Name in &self.names {
			List = List.child(div().px_2().py(px(2.)).text_sm().text_color(P.text).truncate().child(Name.clone()));
		}
		v_flex().w_full().gap_2().track_focus(&self.focus).children(Target).child(List)

	}
}

fn body(Names: Vec<String>, TargetText: Option<String>, Made: Rc<RefCell<Option<Entity<InputState>>>>) -> crate::prompt::MakeBody {
	Box::new(move |Submit, Window, Cx| {
		let Target = TargetText.map(|Text| {
			Cx.new(|Cx| {
				let mut S = InputState::new(Window, Cx).placeholder(t!("Hedef klasör"));
				S.set_value(Text, Window, Cx);
				S.select_all(Window, Cx);
				S
			})
		});
		if let Some(T) = &Target {
			let Handle = T.read(Cx).focus_handle(Cx);
			Window.focus(&Handle, Cx);
		}
		*Made.borrow_mut() = Target.clone();
		let Names: Vec<SharedString> = Names.into_iter().map(SharedString::from).collect();
		let View = Cx.new(|Cx| {
			let Sub = Target.as_ref().map(|I| {
				Cx.subscribe_in(I, Window, move |_: &mut Confirm, _, Ev: &InputEvent, Window, Cx| {
					if let InputEvent::PressEnter { .. } = Ev {
						Submit(Window, Cx);
					}
				})
			});
			Confirm { target: Target, names: Names, focus: Cx.focus_handle(), _sub: Sub }
		});
		let (Keys, Enter) = (View.clone(), View.clone());
		Body {
			view: View.into(),
			has_keys: Rc::new(move |Window: &Window, Cx: &App| Keys.read(Cx).target.as_ref().is_some_and(|I| I.read(Cx).focus_handle(Cx).is_focused(Window))),
			enter: Rc::new(move |_first: bool, Window: &mut Window, Cx: &mut App| {
				let Confirm = Enter.read(Cx);
				let Handle = match Confirm.target.clone() {
					Some(I) => I.read(Cx).focus_handle(Cx),
					None => Confirm.focus.clone(),
				};
				Window.focus(&Handle, Cx);
			}),
		}
	})
}

pub(crate) fn show_transfer(kind: Transfer, Paths: Vec<PathBuf>, Target: String, Window: &mut Window, Cx: &mut App) {

	let N = crate::i18n::items(Paths.len());
	let (Title, Message) = match kind {
		Transfer::Copy => (t!("Kopyala"), t!("{items} şuraya kopyalansın:").replace("{items}", &N)),
		Transfer::Move => (t!("Taşıma"), t!("{items} şuraya taşınsın:").replace("{items}", &N)),
	};
	let Made: Rc<RefCell<Option<Entity<InputState>>>> = Rc::default();
	let Form = body(item_names(&Paths), Some(Target), Made.clone());
	let IsOk = Button::new(t!("Tamam"), Kind::Primary, move |_, _, Cx| {
		let Some(Input) = Made.borrow().clone() else { return Ok(()) };
		let Text = Input.read(Cx).value().to_string();
		let Some(Dest) = target_from_text(&Text) else { return Err(t!("Hedef klasörü yazın.").to_string()) };
		if !is_whole_target(&Dest) {
			return Err(t!("Hedef klasörü yazın.").to_string());
		}
		start_transfer(kind, Paths.clone(), Dest, Cx);
		Ok(())
	});
	crate::prompt::show_form(Title, Some(Message), Form, vec![IsOk, Button::cancel()], Window, Cx);

}

fn start_transfer(kind: Transfer, Paths: Vec<PathBuf>, Dest: PathBuf, Cx: &mut App) {

	if is_shell_target(&Dest) {
		crate::status_center::transfer(Cx, kind, Paths, Dest);
		return;
	}
	Cx.spawn(async move |Cx| {
		let Made = Dest.clone();
		let Ready = Cx.background_executor().spawn(async move { Made.is_dir() || std::fs::create_dir_all(&Made).is_ok() }).await;
		Cx.update(|Cx| {
			if Ready {
				crate::status_center::transfer(Cx, kind, Paths, Dest);
			} else {
				log::warn!("tc confirm: the folder {} cannot be made", Dest.display());
			}
		});
	})
	.detach();

}

pub(crate) fn show_delete(Paths: &[PathBuf], Permanent: bool, Run: impl Fn(&mut App) + 'static, Window: &mut Window, Cx: &mut App) {
	show_delete_named(item_names(Paths), Permanent, Run, Window, Cx)
}

pub(crate) fn show_delete_named(Names: Vec<String>, Permanent: bool, Run: impl Fn(&mut App) + 'static, Window: &mut Window, Cx: &mut App) {

	let N = crate::i18n::items(Names.len());
	let Message = if Permanent {
		t!("{items} geri alınamayacak şekilde silinsin mi?").replace("{items}", &N)
	} else {
		t!("{items} geri dönüşüm kutusuna taşınsın mı?").replace("{items}", &N)
	};
	let Form = body(Names, None, Rc::default());
	let IsOk = Button::new(t!("Sil"), if Permanent { Kind::Danger } else { Kind::Primary }, move |_, _, Cx| {
		Run(Cx);
		Ok(())
	});
	crate::prompt::show_form(t!("Sil"), Some(Message), Form, vec![IsOk, Button::cancel()], Window, Cx);

}

#[cfg(test)]
mod tests {
	use super::{is_whole_target, item_names, target_from_text};
	use std::path::PathBuf;

	#[test]
	fn the_target_box_is_a_folder_with_its_edges_and_quotes_taken_off() {

		assert_eq!(target_from_text(r#"  "D:\Backup\new"  "#), Some(PathBuf::from(r"D:\Backup\new")));
		assert_eq!(target_from_text(r"C:\x"), Some(PathBuf::from(r"C:\x")));
		assert_eq!(target_from_text("   "), None);
		assert_eq!(target_from_text(""), None);

	}

	#[test]
	fn a_bare_name_is_no_target() {

		use std::path::Path;
		assert!(is_whole_target(Path::new(r"D:\Backup\new")));
		assert!(is_whole_target(Path::new(r"\\server\share\x")));
		assert!(!is_whole_target(Path::new("new folder")));
		assert!(!is_whole_target(Path::new(r"sub\folder")));

	}

	#[test]
	fn the_list_names_each_item_by_its_last_part() {

		let Names = item_names(&[PathBuf::from(r"C:\a\report.txt"), PathBuf::from(r"C:\a\Photos")]);
		assert_eq!(Names, vec!["report.txt".to_string(), "Photos".to_string()]);

	}
}
