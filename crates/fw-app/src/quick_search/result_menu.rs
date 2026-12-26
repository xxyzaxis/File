use super::*;
use crate::fluent_menu::{self, Item as Row, Menu, MenuIcon};
use fw_win::ctxmenu::{self, MenuOutcome, ShellTarget};
use std::rc::Rc;

#[cfg(windows)]
use windows::Win32::Foundation::HWND as MenuOwner;
#[cfg(not(windows))]
type MenuOwner = isize;

pub(super) fn menu_key(Key: &str, M: &Modifiers) -> bool {
	!M.control && !M.alt && !M.platform && matches!((Key, M.shift), ("right" | "menu", false) | ("f10", true))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
	Open, Location, Preview, Admin, OpenWith, Terminal, Copy, CopyPath, CopyLink, Properties, More, Forget,
}

fn commands(Target: &Target, Recent: bool) -> Vec<Command> {

	use Command::*;
	let mut Rows = vec![Open];
	match Target {
		Target::Path { path: Path, dir: Dir } => {
			#[cfg(windows)]
			if !Dir {
				let Ext = Path.extension().and_then(|S| S.to_str()).unwrap_or_default().to_ascii_lowercase();
				if fw_win::dock::startpane::is_program_ext(&Ext) {
					Rows.push(Admin);
				} else {
					Rows.push(OpenWith);
				}
			}
			if Path.parent().is_some() {
				Rows.push(Location);
			}
			if *Dir {
				Rows.push(Terminal);
			}
			Rows.push(Preview);
			if Path.parent().is_some() {
				Rows.push(Copy);
			}
			Rows.push(CopyPath);
			#[cfg(windows)]
			Rows.extend([Properties, More]);
		}
		Target::Url { .. } | Target::Web { .. } => Rows.push(CopyLink),
		Target::App { .. } | Target::Setting { .. } | Target::Calc { .. } | Target::RecycleBin => {}
	}
	if Recent {
		Rows.push(Forget);
	}
	Rows

}

fn face(Action: Command, Target: &Target) -> (&'static str, L, &'static str) {

	use Command::*;
	match Action {
		Open => match Target {
			Target::Calc { .. } => (t!("Panoya kopyala"), L::Copy, "Enter"),
			Target::Web { .. } => (t!("Webde ara"), L::Search, "Enter"),
			Target::Url { .. } => (t!("Tarayıcıda aç"), L::Globe, "Enter"),
			_ => (t!("Aç"), L::SquareArrowOutUpRight, "Enter"),
		},
		Location => (t!("Dosya konumunu aç"), L::FolderOpen, "Ctrl+Enter"),
		Preview => (t!("Hızlı Bakış"), L::Eye, "Shift+Enter"),
		Admin => (t!("Yönetici olarak çalıştır"), L::ShieldCheck, ""),
		OpenWith => (t!("Birlikte aç…"), L::AppWindow, ""),
		Terminal => (t!("Terminalde aç"), L::SquareTerminal, ""),
		Copy => (t!("Kopyala"), L::Copy, ""),
		CopyPath => (t!("Yolu kopyala"), L::ClipboardCopy, ""),
		CopyLink => (t!("Bağlantıyı kopyala"), L::Link, ""),
		Properties => (t!("Özellikler"), L::Info, ""),
		More => (t!("Daha fazla seçenek göster"), L::Ellipsis, ""),
		Forget => (t!("Listeden kaldır"), L::X, "Shift+Delete"),
	}

}

fn screen_point(Pos: Point<Pixels>, Window: &Window) -> (i32, i32) {

	let At = Window.bounds().origin + Pos;
	let Device = |V: Pixels| (f32::from(V) * Window.scale_factor()).round() as i32;
	(Device(At.x), Device(At.y))

}

impl QuickSearch {
	pub(super) fn press_result(&mut self, Ix: usize, Child: usize, Ev: &MouseDownEvent) {

		if self.dragging || self.generation != self.items_generation {
			return;
		}
		let Some(Item) = self.items.get(Ix).cloned() else { return };
		if Ev.button == MouseButton::Right {
			self.selected = Ix;
		}
		self.drag_press = Some(DragPress { ix: Ix, child: Child, item: Item, origin: Ev.position, button: Ev.button });

	}

	pub(super) fn show_result_menu(&mut self, Ix: usize, Child: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.generation != self.items_generation || self.dragging {
			return;
		}
		let Some(Item) = self.items.get(Ix) else { return };
		self.selected = Ix;
		let Some(Bounds) = self.scroll.bounds_for_item(Child) else { return };
		let Pos = point(self.scroll.bounds().right() + px(4.), Bounds.top().max(self.scroll.bounds().top()));
		let Screen = screen_point(Pos, Window);
		let Generation = self.generation;
		let mut Rows = Vec::new();
		for Action in commands(&Item.target, Item.section == Section::Recent) {
			if matches!(Action, Command::Copy | Command::More | Command::Forget) {
				Rows.push(Row::Separator);
			}
			let (Label, Icon, Hint) = face(Action, &Item.target);
			let Me = Cx.entity().downgrade();
			let Target = Item.target.clone();
			let mut row = Row::action(Label, MenuIcon::Lucide(Icon), move |_, Cx| {
				let _ = Me.update(Cx, |This, Cx| {
					if This.generation == Generation && This.items.get(Ix).is_some_and(|I| I.target == Target) {
						This.selected = Ix;
						This.run_command(Action, &Target, Screen, Cx);
					}
				});
			});
			if !Hint.is_empty() {
				row = row.hint(Hint);
			}
			Rows.push(row);
		}
		let App = match &Item.target {
			#[cfg(windows)]
			Target::App { id: Id, .. } => Some(PathBuf::from(fw_win::apps::parsing_of(Id))),
			_ => None,
		};
		if App.is_some() {
			Rows.insert(1, Row::action(t!("Yükleniyor…"), MenuIcon::None, |_, _| {}).enabled(false));
		}
		let menu = fluent_menu::show_context(Menu { items: Rows.clone(), ..Default::default() }, Pos, Window, Cx);
		menu.update(Cx, |View, _| View.back_on_left = true);
		if let Some(Target) = App {
			load_app_actions(Target, Screen, menu.downgrade(), Rows, Cx);
		}
		Cx.notify();

	}

	fn run_command(&mut self, Action: Command, Target: &Target, Screen: (i32, i32), Cx: &mut Context<Self>) {

		use Command::*;
		match (Action, Target) {
			(Open, _) => return self.activate(How::Open, Cx),
			(Location, _) => return self.activate(How::ShowInFolder, Cx),
			(Preview, _) => return self.activate(How::Preview, Cx),
			(Forget, _) => return self.forget_recent(Some(self.selected), Cx),
			(CopyLink, Target::Url { url: Url }) => Cx.write_to_clipboard(ClipboardItem::new_string(Url.clone())),
			(CopyLink, Target::Web { query: Query }) => {
				let Url = web_url(Cx.global::<Settings>().web_search, Query);
				Cx.write_to_clipboard(ClipboardItem::new_string(Url));
			}
			(CopyPath, Target::Path { path: Path, .. }) => Cx.write_to_clipboard(ClipboardItem::new_string(Path.display().to_string())),
			(Terminal, Target::Path { path: Path, dir: true }) => crate::ctx_menu::open_terminal(Path.clone()),
			(Admin, Target::Path { path: Path, dir: false }) => {
				let P = Path.clone();
				launch(move || {
					if let Err(E) = fw_win::dock::startapps::launch_file_as_admin(&P)
						&& !fw_win::dock::startapps::is_cancelled(&E)
					{
						log::warn!("quick search: run as administrator: {E:#}");
					}
				});
			}
			(Copy, Target::Path { path: Path, .. }) => {
				let P = Path.clone();
				let guard = LaunchGuard::new();
				fw_win::sta::run_clipboard(move |Owner| {
					let _guard = guard;
					if let Err(E) = fw_win::clipboard::set_files(Owner, &[P], fw_win::fileops::Transfer::Copy) {
						log::warn!("quick search: copy: {E:#}");
					}
				});
			}
			(OpenWith | Properties, Target::Path { path: Path, .. }) => {
				let P = Path.clone();
				let guard = LaunchGuard::new();
				fw_win::sta::run(move |_| {
					let _guard = guard;
					let Result = if Action == OpenWith { fw_win::shell::open_with(&P) } else { fw_win::shell::properties(&P) };
					if let Err(E) = Result {
						log::warn!("quick search: {Action:?}: {E:#}");
					}
				});
			}
			(More, Target::Path { path: Path, .. }) => {
				let P = Path.clone();
				shell_command(move |Owner| ctxmenu::show_for_one(Owner, &P, Screen, false, &[]), Cx);
			}
			_ => return,
		}
		close_later(Cx);

	}
}

fn shell_command(Run: impl FnOnce(MenuOwner) -> anyhow::Result<MenuOutcome> + Send + 'static, Cx: &mut App) {

	let guard = LaunchGuard::new();
	let (Tx, Rx) = futures::channel::oneshot::channel();
	fw_win::sta::run_menu(move |Owner| {
		let _ = Tx.send(Run(Owner));
	});
	Cx.spawn(async move |Cx| {
		let _guard = guard;
		match Rx.await {
			Ok(Ok(MenuOutcome::OpenLocation(P))) => {
				let Msg = format!("{}{}", crate::workspace::SELECT_HERE_PREFIX, P.display());
				Cx.update(|Cx| crate::workspace::route_ipc(Msg, Cx));
			}
			Ok(Err(E)) if !fw_win::dock::startapps::is_cancelled(&E) => log::warn!("quick search: shell command: {E:#}"),
			_ => {}
		}
	}).detach();

}

struct Session(u64);

impl Drop for Session {
	fn drop(&mut self) {

		let Id = self.0;
		fw_win::sta::run_menu(move |_| ctxmenu::release(Id));

	}
}

fn app_icon(Verb: &str) -> Option<L> {
	Some(match Verb.to_ascii_lowercase().as_str() {
		"runas" => L::ShieldCheck,
		"openfilelocation" | "opencontaining" => L::FolderOpen,
		"opennewwindow" => L::AppWindow,
		"pintostartscreen" | "taskbarpin" | "startpin" => L::Pin,
		"unpinfromstartscreen" | "taskbarunpin" | "startunpin" => L::PinOff,
		"uninstall" => L::Trash,
		"properties" => L::Info,
		_ => return None,
	})
}

fn load_app_actions(Path: PathBuf, Screen: (i32, i32), menu: WeakEntity<fluent_menu::MenuView>, mut Rows: Vec<Row>, Cx: &mut App) {

	let (Tx, Rx) = futures::channel::oneshot::channel();
	fw_win::sta::run_menu(move |Owner| {
		let Result = ctxmenu::build_deferring(Owner, &ShellTarget::One(Path)).ok().map(|(Id, Items)| (Session(Id), Items));
		let _ = Tx.send(Result);
	});
	Cx.spawn(async move |Cx| {
		let Ok(Result) = Rx.await else { return };
		Cx.update(|Cx| {
			let Some(menu) = menu.upgrade().filter(|M| fluent_menu::is_showing(M, Cx)) else { return };
			let mut Extra = Vec::new();
			if let Some((session, Items)) = Result {
				let session = Rc::new(session);
				for It in Items {
					let Some(Icon) = app_icon(&It.verb) else { continue };
					if It.id == 0 || It.separator {
						continue;
					}
					let (session, Id) = (session.clone(), It.id);
					let row = Row::action(It.label, MenuIcon::Lucide(Icon), move |_, Cx| {
						let Token = session.0;
						shell_command(move |Owner| ctxmenu::invoke(Owner, Token, Id, Screen), Cx);
						Cx.defer(close);
					});
					Extra.push(row.enabled(It.enabled));
				}
			}
			Rows.splice(1..=1, Extra);
			menu.update(Cx, |M, Cx| M.set_root(Rows, Cx));
		});
	}).detach();

}

#[cfg(test)]
mod tests {
	use super::{Command::*, Target, app_icon, commands, menu_key};
	use gpui::Modifiers;

	#[cfg(windows)]
	#[test]
	fn files_folders_and_drive_roots_have_different_actions() {

		let Actions = |P: &str, Dir| commands(&Target::Path { path: P.into(), dir: Dir }, false);
		assert_eq!(Actions(r"C:\work\notes.txt", false), [Open, OpenWith, Location, Preview, Copy, CopyPath, Properties, More]);
		assert_eq!(Actions(r"C:\work", true), [Open, Location, Terminal, Preview, Copy, CopyPath, Properties, More]);
		assert_eq!(Actions(r"C:\", true), [Open, Terminal, Preview, CopyPath, Properties, More]);
		assert!(Actions("tool.EXE", false).contains(&Admin));
		assert!(!Actions("notes.exe.pdf", false).contains(&Admin));
		assert!(!Actions("folder.exe", true).contains(&Admin));

	}

	#[test]
	fn apps_use_windows_actions_and_recent_removal_is_separate() {

		assert_eq!(commands(&Target::App { id: "app".into(), name: "Example".into() }, true), [Open, Forget]);
		assert_eq!(commands(&Target::Url { url: "https://example.com".into() }, false), [Open, CopyLink]);
		for Verb in ["RunAs", "OpenFileLocation", "OpenNewWindow", "UnpinFromStartScreen", "TaskbarPin", "Uninstall"] {
			assert!(app_icon(Verb).is_some());
		}
		assert!(app_icon("open").is_none());
		assert!(app_icon("delete").is_none());
		assert!(app_icon("link").is_none());
		assert!(app_icon("TASKBARUNPIN").is_some());

	}

	#[test]
	fn plain_right_opens_actions_but_modified_arrows_still_edit_text() {

		let Plain = Modifiers::default();
		assert!(menu_key("right", &Plain));
		assert!(menu_key("menu", &Plain));
		assert!(menu_key("f10", &Modifiers { shift: true, ..Plain }));
		assert!(!menu_key("right", &Modifiers { shift: true, ..Plain }));
		assert!(!menu_key("right", &Modifiers { control: true, ..Plain }));
		assert!(!menu_key("left", &Plain));

	}
}
