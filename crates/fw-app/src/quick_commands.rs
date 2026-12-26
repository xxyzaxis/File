use std::path::{Path, PathBuf};

use gpui::*;
use fw_ui::dialog::{Colors, Dialog, Form};
use fw_ui::input::InputState;
use fw_ui::{h_flex, v_flex, tokens::{space, typography}};
use crate::i18n::tx;
use crate::program_launch::{Arg, accepts_program, launch, launch_error, split_arguments};
use crate::settings::{self, Settings};

pub use fw_settings::quick_command::QuickCommand;
use fw_settings::quick_command::expand_path;

fn program_arguments(Command: &QuickCommand, Folder: Option<&Path>, Selected: &[PathBuf]) -> anyhow::Result<Vec<Arg>> {

	let mut Arguments = Vec::new();
	for Token in split_arguments(&Command.arguments)? {
		match Token.to_str() {
			Some("{folder}") => {
				Arguments.push(Arg::Path(Folder.ok_or_else(|| anyhow::anyhow!("{}", tx("Önce bir klasör açın.", "Open a folder first.")))?.as_os_str().to_owned()));
			}
			Some("{selection}" | "%sel%") => {
				anyhow::ensure!(!Selected.is_empty(), "{}", tx("Önce dosyaları seçin.", "Select files first."));
				Arguments.extend(Selected.iter().map(|P| Arg::Path(P.as_os_str().to_owned())));
			}
			_ => Arguments.push(Arg::Text(Token)),
		}
	}
	Ok(Arguments)

}

fn valid_program(Program: &str) -> bool {

	let Expanded = expand_path(Program);
	!Expanded.is_empty() && (!fw_core::addrcmd::has_dir_part(&Expanded) || Path::new(&Expanded).is_absolute())

}

pub(crate) fn run(Command: QuickCommand, Folder: Option<PathBuf>, Selection: Vec<PathBuf>, Window: &mut Window, Cx: &mut App) {

	let Arguments = match program_arguments(&Command, Folder.as_deref(), &Selection) {
		Ok(Args) => Args,
		Err(Failure) => return launch_error(Failure, Window, Cx),
	};
	let Window = Window.window_handle();
	let (TxResult, Result) = futures::channel::oneshot::channel();
	std::thread::spawn(move || {
		let run = || {
			let Program = expand_path(&Command.program);
			let path = PathBuf::from(&Program);
			let Exe = if path.is_absolute() && accepts_program(&path) {
				path
			} else {
				let Line = fw_core::addrcmd::CommandLine { program: Program, args: String::new() };
				fw_win::runfind::find(&[Line], Path::new(""))
					.ok_or_else(|| anyhow::anyhow!("{}", tx("Program bulunamadı.", "Program not found.")))?.exe
			};
			launch(Exe, Arguments, Folder)
		};
		let _ = TxResult.send(run());
	});
	Cx.spawn(async move |Cx| match Result.await {
		Ok(Ok(Some(Folder))) => {
			Cx.update(|Cx| crate::workspace::route_ipc_shown(Folder.to_string_lossy().into_owned(), Cx));
		}
		Ok(Err(Failure)) => {
			let _ = Window.update(Cx, |_, Window, Cx| launch_error(Failure, Window, Cx));
		}
		_ => {}
	}).detach();

}

pub(crate) fn edit(Index: Option<usize>, Window: &mut Window, Cx: &mut App) {

	let Current = Index.and_then(|I| Cx.global::<Settings>().toolbar_commands.get(I)).cloned();
	let Initial = Current.clone().unwrap_or(QuickCommand {
		label: String::new(), program: String::new(), arguments: String::new(), icon: None, tooltip: String::new(), in_menu: false,
	});
	let Label = Cx.new(|Cx| InputState::new(Window, Cx).default_value(Initial.label).placeholder(tx("Düğme adı", "Button label")));
	let Tooltip = Cx.new(|Cx| InputState::new(Window, Cx).default_value(Initial.tooltip)
		.placeholder(tx("Düğme veya program adı", "Button or program name")));
	let Program = Cx.new(|Cx| InputState::new(Window, Cx).default_value(Initial.program).placeholder(r"C:\Tools\tool.exe"));
	let Args = Cx.new(|Cx| InputState::new(Window, Cx).default_value(Initial.arguments).placeholder("--input {selection}"));
	let Icon = Cx.new(|Cx| InputState::new(Window, Cx).default_value(Initial.icon.unwrap_or_default())
		.placeholder(tx("Program simgesini kullan", "Use the program's icon")));
	let Form = CommandEditor {
		index: Index, current: Current, label: Label, tooltip: Tooltip, program: Program, args: Args, icon: Icon, in_menu: Initial.in_menu,
		labels: Labels {
			label: tx("Düğme adı (isteğe bağlı)", "Button label (optional)"),
			tooltip: tx("Araç ipucu (isteğe bağlı)", "Tooltip (optional)"),
			program: tx("Program yolu veya PATH üzerindeki adı", "Program path or name on PATH"),
			args: tx("Bağımsız değişkenler (isteğe bağlı)", "Arguments (optional)"),
			hint: tx(
				"{folder} açık klasörü, {selection} seçilen her yolu ayrı bir bağımsız değişken olarak ekler.",
				"{folder} passes the current folder. {selection} passes each selected path as a separate argument.",
			),
			icon: tx("Simge (isteğe bağlı)", "Icon (optional)"),
			browse: tx("Gözat…", "Browse…"),
			menu: tx("Açılır menüde göster", "Show in menu"),
		},
	};
	crate::workspace::show_dialog(tx("Araç çubuğu komutu", "Toolbar command"), Form, Window, Cx);

}

struct Labels {
	label: &'static str,
	tooltip: &'static str,
	program: &'static str,
	args: &'static str,
	hint: &'static str,
	icon: &'static str,
	browse: &'static str,
	menu: &'static str,
}

struct CommandEditor {
	index: Option<usize>,
	current: Option<QuickCommand>,
	label: Entity<InputState>,
	tooltip: Entity<InputState>,
	program: Entity<InputState>,
	args: Entity<InputState>,
	icon: Entity<InputState>,
	in_menu: bool,
	labels: Labels,
}

impl Focusable for CommandEditor {
	fn focus_handle(&self, Cx: &App) -> FocusHandle {
		self.label.focus_handle(Cx)
	}
}

impl Form for CommandEditor {
	fn field_row(&self, Window: &Window, Cx: &App) -> Option<usize> {
		[(&self.label, 0), (&self.tooltip, 0), (&self.program, 1), (&self.args, 2), (&self.icon, 3)]
			.into_iter().find_map(|(Field, Row)| Field.focus_handle(Cx).is_focused(Window).then_some(Row))
	}

	fn body(&self, Window: &Window, Cx: &mut Context<Dialog<Self>>) -> (Div, Colors) {

		let P = crate::theme::Palette::for_window(Window);
		let Labels = &self.labels;
		let Icon = self.icon.clone();
		let Browse = crate::settings_view::button("browse-command-icon", &P, Labels.browse,
			move |Window, Cx| pick_icon(Icon.clone(), Window, Cx));
		let Editor = Cx.weak_entity();
		let Switch = crate::settings_view::switch("command-in-menu", &P, self.in_menu, move |_, Cx| {
			let _ = Editor.update(Cx, |dialog, Cx| {
				dialog.form.in_menu = !dialog.form.in_menu;
				Cx.notify();
			});
		});
		let Field = |Label: &'static str, Input: &Entity<InputState>| {
			v_flex().min_w_0().gap(space::XS).child(Label).child(crate::text_menu::input(Input))
		};
		let Rows = v_flex().gap(space::SM)
			.child(h_flex().flex_none().gap(space::SM).items_end()
				.child(Field(Labels.label, &self.label).flex_1())
				.child(Field(Labels.tooltip, &self.tooltip).flex_1()))
			.child(Field(Labels.program, &self.program).flex_none())
			.child(Field(Labels.args, &self.args).flex_none()
				.child(typography::CAPTION.apply(div()).text_color(P.text_secondary).child(Labels.hint)))
			.child(h_flex().flex_none().gap(space::SM).items_end()
				.child(Field(Labels.icon, &self.icon).flex_1()).child(Browse))
			.child(h_flex().flex_none().pt(space::XS).justify_between().gap(space::MD)
				.child(Labels.menu).child(Switch));
		(Rows, P.dialog_colors())

	}

	fn submit(&self, Cx: &mut App) -> Result<(), &'static str> {

		let (Program, Icon) = command_paths(&self.program.read(Cx).value(), &self.icon.read(Cx).value())?;
		let Command = QuickCommand {
			label: self.label.read(Cx).value().trim().to_owned(), program: Program,
			arguments: self.args.read(Cx).value().to_string(), icon: Icon,
			tooltip: self.tooltip.read(Cx).value().trim().to_owned(), in_menu: self.in_menu,
		};
		settings::update(Cx, |S| save_command(&mut S.toolbar_commands, self.index, self.current.as_ref(), Command));
		Ok(())

	}
}

fn save_command(Commands: &mut Vec<QuickCommand>, Index: Option<usize>, Current: Option<&QuickCommand>, Command: QuickCommand) {
	if let Some(I) = Index {
		if let Some(Row) = Commands.get_mut(I) && Some(&*Row) == Current {
			*Row = Command;
		}
	} else {
		Commands.push(Command);
	}
}

fn command_paths(Program: &str, Icon: &str) -> Result<(String, Option<String>), &'static str> {

	let Program = Program.trim().trim_matches('"');
	let Icon = Icon.trim().trim_matches('"');
	if !valid_program(Program) {
		return Err(tx("Programın adını veya tam yolunu girin.", "Enter a program name or absolute path."));
	}
	if !Icon.is_empty() && !Path::new(&expand_path(Icon)).is_absolute() {
		return Err(tx("Simge dosyasının tam yolunu girin.", "Enter the full path to an icon file."));
	}
	Ok((Program.to_owned(), (!Icon.is_empty()).then(|| Icon.to_owned())))

}

fn pick_icon(Input: Entity<InputState>, Window: &Window, Cx: &mut App) {

	let Window = Window.window_handle();
	let (Send, Receive) = futures::channel::oneshot::channel();
	let Title = tx("Simge seçin", "Choose an icon");
	let Files = tx("Simge dosyaları", "Icon files");
	fw_win::sta::run(move |Owner| {
		let _ = Send.send(fw_win::dialogs::pick(Owner, Title, fw_win::dialogs::Pick::File { filters: &[(Files, "*.ico;*.png;*.exe;*.lnk")] }));
	});
	Cx.spawn(async move |Cx| {
		if let Ok(Some(path)) = Receive.await {
			let _ = Window.update(Cx, |_, Window, Cx| Input.update(Cx, |Input, Cx| {
				Input.set_value(path.to_string_lossy().into_owned(), Window, Cx);
			}));
		}
	}).detach();

}

pub(crate) fn controls(Index: usize, Command: QuickCommand, P: &crate::theme::Palette) -> impl IntoElement {

	use crate::settings_view::button;
	h_flex().gap_2()
		.child(button(("edit-quick-command", Index), P, tx("Düzenle", "Edit"), move |Window, Cx| edit(Some(Index), Window, Cx)))
		.child(button(("remove-quick-command", Index), P, tx("Kaldır", "Remove"), move |_, Cx| {
			settings::update(Cx, |S| {
				if S.toolbar_commands.get(Index) == Some(&Command) {
					S.toolbar_commands.remove(Index);
				}
			});
		}))

}

#[cfg(test)]
mod tests {
	use std::ffi::OsString;
	use std::path::Path;

	use super::{Arg, QuickCommand, command_paths, program_arguments, save_command, valid_program};

	#[test]
	fn the_editor_rejects_relative_paths_and_keeps_a_blank_icon_optional() {

		assert!(command_paths("   ", "").is_err());
		assert!(command_paths(r"tools\app.exe", "").is_err());
		assert!(command_paths("tool", "icon.ico").is_err());
		assert_eq!(command_paths(" \"tool\" ", "  "), Ok(("tool".into(), None)));
		let Icon = if cfg!(windows) { r"C:\My Icons\tool.ico" } else { "/My Icons/tool.ico" };
		assert_eq!(command_paths("tool", &format!(" \"{Icon}\" ")), Ok(("tool".into(), Some(Icon.into()))));

	}

	#[test]
	fn add_and_edit_keep_the_other_windows_changes() {

		let Original: QuickCommand = serde_json::from_str(r#"{"program":"tool"}"#).unwrap();
		let mut Commands = Vec::new();
		save_command(&mut Commands, None, None, Original.clone());
		let Edited = QuickCommand { in_menu: true, ..Original.clone() };
		save_command(&mut Commands, Some(0), Some(&Original), Edited.clone());
		save_command(&mut Commands, Some(0), Some(&Original), Original.clone());
		save_command(&mut Commands, Some(1), Some(&Original), Original.clone());
		assert_eq!(Commands, [Edited]);

	}

	#[test]
	fn an_icon_only_command_does_not_require_a_button_label() {

		let mut Command: QuickCommand = serde_json::from_str(r#"{"program":"C:\\Tools\\update_all.bat","tooltip":"Update tools"}"#).unwrap();
		assert_eq!(Command.button_label(), None);
		assert_eq!(Command.name(), "update_all");
		assert_eq!(Command.tooltip_text(), "Update tools");
		assert_eq!(Command.menu_label(), "Update tools");
		Command.tooltip.clear();
		assert_eq!(Command.tooltip_text(), "update_all");

	}

	#[test]
	fn toolbar_accepts_environment_paths_and_commands_saved_before_icons() {

		let Command: QuickCommand = serde_json::from_str(r#"{"label":"Editor","program":"%SystemRoot%\\notepad.exe","arguments":"\"%sel%\""}"#).unwrap();
		assert!(valid_program(&Command.program));
		assert!(!valid_program(r"relative\tool.exe"));
		assert!(Command.icon.is_none());
		assert_eq!(Command.button_label(), Some("Editor"));
		assert_eq!(Command.tooltip_text(), "Editor");
		assert!(!Command.in_menu);
		assert_eq!(Command.icon_path(), Some(format!(r"{}\notepad.exe", std::env::var("SystemRoot").unwrap())));
		let path = Path::new(r"C:\A folder\file.txt").to_path_buf();
		assert_eq!(program_arguments(&Command, None, std::slice::from_ref(&path)).unwrap(), vec![Arg::Path(path.into_os_string())]);

	}

	#[test]
	fn placeholders_keep_spaces_and_expand_to_separate_arguments() {

		let Command = QuickCommand { label: "Tool".into(), program: "tool.exe".into(), arguments: r#"--name "two words" {folder} {selection}"#.into(), icon: None, tooltip: String::new(), in_menu: false };
		let Folder = Path::new(r"C:\A folder\");
		let Files = [Folder.join("one & two.txt"), Folder.join("три.txt")];
		let Arguments = program_arguments(&Command, Some(Folder), &Files).unwrap();
		assert_eq!(Arguments, [
			Arg::Text(OsString::from("--name")),
			Arg::Text(OsString::from("two words")),
			Arg::Path(Folder.as_os_str().to_owned()),
			Arg::Path(Files[0].clone().into_os_string()),
			Arg::Path(Files[1].clone().into_os_string()),
		]);
		assert!(program_arguments(&Command, Some(Folder), &[]).is_err());
		assert!(program_arguments(&Command, None, &Files).is_err());

	}

	#[test]
	fn putting_a_command_in_the_menu_survives_a_settings_round_trip() {

		let Command: QuickCommand = toml::from_str("label = 'My tool'\nprogram = 'tool.exe'\ntooltip = 'Run the tool'\nin_menu = true").unwrap();
		let Saved = toml::to_string(&Command).unwrap();
		let Restored: QuickCommand = toml::from_str(&Saved).unwrap();
		assert_eq!(Command, Restored);
		assert!(Restored.in_menu);
		assert_eq!(Restored.menu_label(), "My tool");

	}
}
