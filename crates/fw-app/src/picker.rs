use std::cell::{Cell, RefCell};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use futures::StreamExt;
use fw_ui::{Icon, tokens::icon};
use fw_ui::input::{InputEvent, InputState};
use gpui::*;
use fw_core::Location;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use foldwick_dialog::proto::{Mode, Request, Response, first_ext, read_msg, write_msg};

use crate::folder_view::FolderView;
use crate::settings::DialogPlacement;
use crate::t;
use crate::theme::{self, Palette};
use crate::workspace::Workspace;

pub const PICK_PREFIX: &str = "\u{1}pick:";

pub struct PickSession {
	pub req: Request,
	pipe: RefCell<Option<File>>,
	pub name: Entity<InputState>,
	pub filter_ix: Cell<u32>,
	last_selection: RefCell<Vec<PathBuf>>,
	pub touched: Cell<bool>,
	_sub: RefCell<Option<Subscription>>,
	suggest: RefCell<Suggest>,
	pub ok_at: Rc<Cell<Option<Bounds<Pixels>>>>,
	uia: Option<Rc<fw_win::picker_uia::PickerUiaHandle>>,
}

#[derive(Default)]
struct Suggest {
	names: Vec<(String, bool)>,
	at: Option<usize>,
	dir: Option<PathBuf>,
}

const SUGGESTED: usize = 8;

impl PickSession {
	pub fn patterns(&self) -> String {
		self.req.filters.get(self.filter_ix.get().saturating_sub(1) as usize).map(|F| F.spec.clone()).unwrap_or_default()
	}

	pub fn folders_only(&self) -> bool {
		self.req.mode == Mode::Folder
	}

	fn answer(&self, Resp: Response) {
		if let Some(mut F) = self.pipe.borrow_mut().take() {
			if self.req.owner != 0 {
				let (Top, Taken) = fw_win::window::hand_foreground(self.req.owner);
				dialog_log(&format!("app picker: the foreground goes back to {Top:#x} (owner {:#x}), taken: {Taken}", self.req.owner));
			}
			if let Err(E) = write_msg(&mut F, &Resp) {
				log::warn!("picker answer: {E}");
				if self.req.owner != 0 {
					fw_win::window::enable(self.req.owner);
				}
			}
		}
	}
}

impl Drop for PickSession {
	fn drop(&mut self) {
		self.answer(Response { ok: false, paths: Vec::new(), filter_index: self.filter_ix.get(), windows: false });
	}
}

fn is_pick_pipe(Pipe: &str) -> bool {

	Pipe.len() > r"\\.\pipe\foldwick-pick-".len()
		&& Pipe.len() < 200
		&& Pipe[..r"\\.\pipe\foldwick-pick-".len()].eq_ignore_ascii_case(r"\\.\pipe\foldwick-pick-")
		&& Pipe[r"\\.\pipe\foldwick-pick-".len()..].chars().all(|c| c.is_ascii_alphanumeric() || c == '-')

}

pub fn begin(Pipe: String, Cx: &mut App) {

	if !is_pick_pipe(&Pipe) {
		log::warn!("picker request: not a dialog's pipe, ignored: {Pipe:?}");
		return;
	}
	let Task = Cx.background_spawn(async move {
		let mut F = std::fs::OpenOptions::new().read(true).write(true).open(&Pipe)?;
		let Req: Request = read_msg(&mut F)?;
		Ok::<_, std::io::Error>((F, Req))
	});
	Cx.spawn(async move |Cx| match Task.await {
		Ok((F, Req)) => {
			let Candidates = Cx.update(|Cx| start_folder_candidates(&Req, Cx));
			let Start = Cx
				.background_spawn(async move {
					resolve_start_folder(Candidates, |P, Limit| crate::is_dir_bounded(P.to_path_buf(), Limit))
				})
				.await;
			Cx.update(|Cx| open_window(F, Req, Start, Cx));
		}
		Err(E) => log::warn!("picker request: {E}"),
	})
	.detach();

}

fn takes_folders(Req: &Request) -> bool {
	Req.mode == Mode::Open && !Req.folder_label.trim().is_empty()
}

pub(crate) fn folder_choice(Takes: bool, Sel: &[(PathBuf, bool)], Typed: &str, Dir: Option<&Path>) -> Option<PathBuf> {

	if !Takes {
		return None;
	}
	match Sel {
		[(P, true)] => Some(P.clone()),
		[] if Typed.trim().is_empty() => Dir.map(Path::to_path_buf),
		_ => None,
	}

}

pub(crate) fn windows_app_lines(Apps: &[String], Off: &[String]) -> Vec<String> {

	let IsOff = |A: &str| Off.iter().any(|O| O.eq_ignore_ascii_case(A));
	Apps.iter().filter(|A| !IsOff(A)).cloned().chain(Off.iter().map(|O| format!("!{O}"))).collect()

}

pub(crate) fn mirror_windows_apps(Apps: Vec<String>, Off: Vec<String>) {
	std::thread::spawn(move || {
		let Some(path) = foldwick_dialog::proto::windows_apps_path() else { return };
		let Apps = windows_app_lines(&Apps, &Off);
		if Apps.is_empty() && !path.exists() {
			return;
		}
		if let Some(Dir) = path.parent() {
			let _ = std::fs::create_dir_all(Dir);
		}
		if let Err(E) = std::fs::write(&path, foldwick_dialog::proto::windows_apps_text(&Apps)) {
			log::warn!("dialog app list: {E}");
		}
	});
}

fn use_windows_dialog(Ws: &mut Workspace, Window: &mut Window, Cx: &mut Context<Workspace>) {

	let Some(S) = Ws.picker() else { return };
	let Key = app_key(&S.req);
	if !Key.is_empty() {
		crate::settings::update(Cx, move |St| {
			St.dialog_windows_off.retain(|O| !O.eq_ignore_ascii_case(&Key));
			if !St.dialog_windows_apps.contains(&Key) {
				St.dialog_windows_apps.push(Key);
				St.dialog_windows_apps.sort();
			}
		});
	}
	S.answer(Response { ok: false, paths: Vec::new(), filter_index: S.filter_ix.get(), windows: true });
	Workspace::hide_window(Window);
	Workspace::release_preview_host(Window);
	Window.remove_window();

}

fn windows_dialog_button(S: &PickSession, P: &Palette, Cx: &mut Context<Workspace>) -> Option<AnyElement> {

	use fw_ui::IconName as L;
	if app_key(&S.req).is_empty() {
		return None;
	}
	let App = S.req.app.trim().trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
	let Tip: SharedString = format!("{} {App}", t!("Bundan sonra Windows'un penceresini kullan:")).into();
	Some(
		div()
			.id("pick-windows-dialog")
			.size(px(36.))
			.flex()
			.flex_shrink_0()
			.items_center()
			.justify_center()
			.rounded(theme::RADIUS_SM)
			.cursor_pointer()
			.border_1()
			.border_color(P.border)
			.bg(P.card_bg)
			.hover(|D| D.bg(P.hover))
			.child(Icon::new(L::AppWindow).size(icon::MD).text_color(P.text_secondary))
			.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
			.on_click(Cx.listener(|Ws, _, Window, Cx| use_windows_dialog(Ws, Window, Cx)))
			.into_any_element(),
	)

}

fn app_key(Req: &Request) -> String {
	Req.app.trim().to_lowercase()
}

fn start_pin(Ws: &Workspace, S: &PickSession, P: &Palette, Cx: &mut Context<Workspace>) -> Option<AnyElement> {

	use fw_ui::IconName as L;
	let Key = app_key(&S.req);
	if Key.is_empty() {
		return None;
	}
	let Kept = Cx.try_global::<crate::settings::Settings>().and_then(|St| St.dialog_folders.get(&Key).cloned());
	let Dir = Ws.active_view().read(Cx).current_dir();
	let Here = matches!((&Kept, &Dir), (Some(k), Some(D)) if Path::new(k) == D.as_path());
	let App = S.req.app.trim().trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
	let Tip: SharedString = if Here {
		format!("{} {App}", t!("Artık hep burada açılmasın:")).into()
	} else {
		format!("{} {App}", t!("Hep bu klasörde açılsın:")).into()
	};
	let (Accent, IconColor) = (P.accent, P.text_secondary);
	Some(
		div()
			.id("pick-start-pin")
			.size(px(36.))
			.flex()
			.flex_shrink_0()
			.items_center()
			.justify_center()
			.rounded(theme::RADIUS_SM)
			.cursor_pointer()
			.border_1()
			.border_color(P.border)
			.bg(P.card_bg)
			.hover(|D| D.bg(P.hover))
			.child(Icon::new(L::Pin).size(icon::MD).text_color(if Here { Accent } else { IconColor }))
			.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
			.on_click(move |_, _, Cx| {
				let (Key, Dir) = (Key.clone(), Dir.clone());
				crate::settings::update(Cx, move |St| {
					if Here {
						St.dialog_folders.remove(&Key);
					} else if let Some(D) = Dir {
						St.dialog_folders.insert(Key, D.display().to_string());
					}
				});
			})
			.into_any_element(),
	)

}

fn mode_title(Mode: Mode) -> &'static str {
	match Mode {
		Mode::Open => t!("Aç"),
		Mode::Save => t!("Farklı kaydet"),
		Mode::Folder => t!("Klasör seç"),
	}
}

fn ok_label(Req: &Request) -> SharedString {

	if !Req.ok_label.trim().is_empty() {
		return Req.ok_label.replace('&', "").into();
	}
	match Req.mode {
		Mode::Open => t!("Seç"),
		Mode::Save => t!("Kaydet"),
		Mode::Folder => t!("Klasörü seç"),
	}
	.into()

}

fn picker_size(Display: Option<DisplayId>, Cx: &App) -> Size<Pixels> {

	let On = Display.and_then(|Id| Cx.displays().into_iter().find(|D| D.id() == Id)).or_else(|| Cx.primary_display());
	let Screen = On.map(|D| D.bounds().size).unwrap_or(size(px(1920.), px(1080.)));
	picker_size_for(Cx.global::<crate::settings::Settings>().picker_size, Screen)

}

fn owner_display(Owner: isize, Cx: &App) -> Option<DisplayId> {

	if Owner == 0 {
		return None;
	}
	let Id = DisplayId::new(fw_win::dock::monitors::monitor_of_window(Owner)? as u64);
	Cx.displays().into_iter().any(|D| D.id() == Id).then_some(Id)

}

fn picker_size_for(Kept: Option<[u16; 2]>, Screen: Size<Pixels>) -> Size<Pixels> {
	match Kept {
		Some([W, H]) => size(px(f32::from(W)).min(Screen.width * 0.95).max(px(640.)), px(f32::from(H)).min(Screen.height * 0.95).max(px(400.))),
		None => size(px(1100.).min(Screen.width * 0.7), px(700.).min(Screen.height * 0.7)),
	}
}

fn display_area(Display: Option<DisplayId>, Cx: &App) -> Bounds<Pixels> {
	Display
		.and_then(|Id| Cx.displays().into_iter().find(|D| D.id() == Id))
		.or_else(|| Cx.primary_display())
		.map(|D| D.visible_bounds())
		.unwrap_or_else(|| Bounds {
			origin: point(px(0.), px(0.)),
			size: size(px(1920.), px(1080.)),
		})
}

fn placement_bounds(Placement: DialogPlacement, Area: Bounds<Pixels>, Want: Size<Pixels>) -> Bounds<Pixels> {

	let Sz = size(Want.width.min(Area.size.width), Want.height.min(Area.size.height));
	match Placement {
		DialogPlacement::Center | DialogPlacement::Last => Bounds::centered_at(Area.center(), Sz),
		DialogPlacement::TopLeft => Bounds::new(Area.origin, Sz),
	}

}

fn left_at(Cx: &App) -> Option<(DisplayId, Point<Pixels>)> {

	let S = Cx.try_global::<crate::settings::Settings>().filter(|S| S.dialog_placement == DialogPlacement::Last)?;
	let (Key, [X, Y]) = S.picker_place.as_ref().filter(|(_, At)| At.iter().all(|V| V.is_finite()))?;
	let D = Cx.displays().into_iter().find(|D| D.uuid().is_ok_and(|Id| Id.to_string() == *Key))?;
	Some((D.id(), D.bounds().origin + point(px(*X), px(*Y))))

}

fn left_bounds(At: Point<Pixels>, Area: Bounds<Pixels>, Want: Size<Pixels>) -> Bounds<Pixels> {

	let Sz = size(Want.width.min(Area.size.width), Want.height.min(Area.size.height));
	let Last = Area.bottom_right() - point(Sz.width, Sz.height);
	Bounds::new(point(At.x.min(Last.x).max(Area.origin.x), At.y.min(Last.y).max(Area.origin.y)), Sz)

}

fn uia_place(S: &PickSession, Part: fw_win::picker_uia::PickerPart) -> impl IntoElement {

	let Uia = S.uia.clone();
	canvas(
		move |B, Window, _| {
			if let Some(U) = &Uia {
				let K = Window.scale_factor();
				let px = |V: Pixels| (f32::from(V) * K).round() as i32;
				U.set_bounds(Part, (px(B.origin.x), px(B.origin.y), px(B.size.width), px(B.size.height)));
			}
		},
		|_, _, _, _| {},
	)
	.absolute()
	.top_0()
	.left_0()
	.size_full()

}

pub(crate) fn name_from_pasted(Text: &str) -> String {
	Text.lines().map(str::trim).find(|L| !L.is_empty()).unwrap_or("").trim_matches('"').trim().to_string()
}

pub(crate) fn pasted_text(Ws: &mut Workspace, Text: &str, Window: &mut Window, Cx: &mut Context<Workspace>) {

	let Some(S) = Ws.picker() else { return };
	let Name = name_from_pasted(Text);
	if Name.is_empty() {
		return;
	}
	if let Some(U) = &S.uia {
		U.set_name(&Name);
	}
	S.name.update(Cx, |St, Cx| {
		St.set_value(Name, Window, Cx);
		St.focus(Window, Cx);
	});
	suggest(Ws, Cx);

}

#[cfg(test)]
mod pasted_text_tests {
	#[test]
	fn the_first_line_goes_into_the_name_box_without_its_quotes() {

		use super::name_from_pasted;
		assert_eq!(name_from_pasted(r#""C:\Users\me\report final.pdf""#), r"C:\Users\me\report final.pdf");
		assert_eq!(name_from_pasted("  notes.txt  "), "notes.txt");
		assert_eq!(name_from_pasted("\r\n\r\nfirst.txt\r\nsecond.txt"), "first.txt");
		assert_eq!(name_from_pasted("   \n  "), "");

	}
}

#[cfg(test)]
mod size_tests {
	#[test]
	fn a_built_in_program_can_be_switched_off_and_an_own_one_added() {

		use foldwick_dialog::proto::{keeps_windows_dialog, windows_apps_text};
		let file = |Apps: &[&str], Off: &[&str]| {
			let Own = |V: &[&str]| V.iter().map(|A| A.to_string()).collect::<Vec<_>>();
			windows_apps_text(&super::windows_app_lines(&Own(Apps), &Own(Off)))
		};
		assert!(keeps_windows_dialog(&file(&[], &[]), "firefox.exe"));
		let Off = file(&["myapp.exe"], &["firefox.exe"]);
		assert!(!keeps_windows_dialog(&Off, "Firefox.exe") && keeps_windows_dialog(&Off, "dia.exe") && keeps_windows_dialog(&Off, "MyApp.exe"));
		assert!(!keeps_windows_dialog(&file(&["FIREFOX.EXE"], &["firefox.exe"]), "firefox.exe"));

	}

	#[test]
	fn only_a_dialogs_pipe_is_opened() {

		assert!(super::is_pick_pipe(r"\\.\pipe\foldwick-pick-1234-0-0123456789abcdef0123456789abcdef"));
		assert!(!super::is_pick_pipe(r"\\host\share\x"));
		assert!(!super::is_pick_pipe(r"C:\Users\me\secret.txt"));
		assert!(!super::is_pick_pipe(r"\\.\pipe\foldwick-pick-..\x"));
		assert!(!super::is_pick_pipe(r"\\.\pipe\other"));

	}

	use super::{left_bounds, picker_size_for, placement_bounds};
	use gpui::{Bounds, point, px, size};

	#[test]
	fn the_buttons_at_the_bottom_fit_a_narrow_window() {

		use super::footer_fit;
		assert_eq!(footer_fit(900.), (12., 104.));
		assert_eq!(footer_fit(560.), (12., 104.));
		for Strip in [370., 410., 440., 479., 480., 520., 560., 640.] {
			let (Gap, Button) = footer_fit(Strip);
			assert!(32. + 3. * 36. + 6. * Gap + 64. + 2. * Button <= Strip, "{Strip}: {Gap} {Button}");
		}

	}

	#[test]
	fn the_pointer_snaps_only_in_the_save_dialog() {

		assert!(super::snap_pointer(super::Mode::Save));
		assert!(!super::snap_pointer(super::Mode::Open));
		assert!(!super::snap_pointer(super::Mode::Folder));

	}

	#[test]
	fn the_dialog_opens_at_the_size_it_was_left_at_within_the_screen() {

		let Laptop = size(px(1280.), px(720.));
		let First = picker_size_for(None, Laptop);
		assert!(First.width <= px(896.) && First.height <= px(504.), "at most 70 % of a 1080p laptop at 150 %: {First:?}");
		assert_eq!(picker_size_for(None, size(px(2560.), px(1440.))), size(px(1100.), px(700.)));
		assert_eq!(picker_size_for(Some([900, 560]), Laptop), size(px(900.), px(560.)));
		let Big = picker_size_for(Some([2400, 1300]), Laptop);
		assert!(Big.width <= px(1216.) && Big.height <= px(684.), "{Big:?}");

	}

	#[test]
	fn the_dialog_is_placed_in_the_target_monitor() {

		let Secondary = Bounds::new(point(px(-1920.), px(0.)), size(px(1920.), px(1040.)));
		let Want = size(px(1100.), px(700.));
		let Centered = placement_bounds(super::DialogPlacement::Center, Secondary, Want);
		assert_eq!(Centered.center(), Secondary.center());
		let TopLeft = placement_bounds(super::DialogPlacement::TopLeft, Secondary, Want);
		assert_eq!(TopLeft.origin, point(px(-1920.), px(0.)));
		assert_eq!(TopLeft.size, Want);
		let Clamped = placement_bounds(super::DialogPlacement::TopLeft, Secondary, size(px(3000.), px(1200.)));
		assert_eq!(Clamped.size, Secondary.size);
		let Clamped = placement_bounds(super::DialogPlacement::Center, Secondary, size(px(3000.), px(1200.)));
		assert_eq!(Clamped.center(), Secondary.center());
		assert_eq!(Clamped.size, Secondary.size);
		assert_eq!(placement_bounds(super::DialogPlacement::Last, Secondary, Want), Centered);

	}

	#[test]
	fn the_dialog_opens_where_it_was_left() {

		let Secondary = Bounds::new(point(px(-1920.), px(0.)), size(px(1920.), px(1040.)));
		let Want = size(px(1100.), px(700.));
		let There = point(px(-1500.), px(120.));
		assert_eq!(left_bounds(There, Secondary, Want), Bounds::new(There, Want));
		assert_eq!(left_bounds(point(px(-300.), px(900.)), Secondary, Want).origin, point(px(-1100.), px(340.)));
		assert_eq!(left_bounds(point(px(-2500.), px(-80.)), Secondary, Want).origin, Secondary.origin);
		assert_eq!(left_bounds(There, Secondary, size(px(3000.), px(1200.))), Secondary);

	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StartCandidate {
	path: String,
	require_confirmed: bool,
}

fn is_usable_active_folder(path: &Path) -> bool {
	!path.as_os_str().is_empty() && !fw_win::ftp::is_remote(path)
}

fn start_folders(Pinned: Option<String>, Active: Option<String>, Last: Option<String>, Req: &Request) -> Vec<StartCandidate> {

	let mut Out: Vec<StartCandidate> = Vec::new();
	if let Some(P) = Pinned {
		Out.push(StartCandidate { path: P, require_confirmed: false });
	}
	if let Some(A) = Active {
		Out.push(StartCandidate { path: A, require_confirmed: true });
	}
	if Req.folder_from_app == Some(false) {
		if let Some(L) = Last {
			Out.push(StartCandidate { path: L, require_confirmed: false });
		}
	}
	if let Some(F) = Req.folder.clone() {
		Out.push(StartCandidate { path: F, require_confirmed: false });
	}
	Out

}

fn resolve_start_folder(Candidates: Vec<StartCandidate>, mut Check: impl FnMut(&Path, std::time::Duration) -> Option<bool>) -> Location {

	for c in Candidates {
		let P = PathBuf::from(&c.path);
		let IsOk = if c.require_confirmed {
			Check(&P, std::time::Duration::from_millis(500)) == Some(true)
		} else {
			Check(&P, std::time::Duration::from_secs(2)) != Some(false)
		};
		if IsOk {
			return Location::Path(P);
		}
	}
	Location::Home

}

fn start_folder_candidates(Req: &Request, Cx: &App) -> Vec<StartCandidate> {

	let (Pinned, Last, AutoJump) = Cx.try_global::<crate::settings::Settings>().map_or((None, None, false), |S| {
		let Key = app_key(Req);
		(S.dialog_folders.get(&Key).cloned(), S.dialog_last_folders.get(&Key).cloned(), S.dialog_auto_jump)
	});
	let Active = if AutoJump {
		crate::workspace::active_folder(Cx)
			.filter(|P| is_usable_active_folder(P))
			.map(|P| P.display().to_string())
	} else {
		None
	};
	start_folders(Pinned, Active, Last, Req)

}

fn snap_pointer(Mode: Mode) -> bool {
	Mode == Mode::Save
}

fn finished_folder(Mode: Mode, Paths: &[PathBuf]) -> Option<PathBuf> {

	let First = Paths.first()?;
	if Mode == Mode::Folder || First.is_dir() { Some(First.clone()) } else { First.parent().map(Path::to_path_buf) }

}

fn open_window(Pipe: File, Req: Request, Start: Location, Cx: &mut App) {

	crate::preview_trace::process_facts("picker: window requested");
	let Title = {
		let Base = if Req.title.trim().is_empty() { mode_title(Req.mode).to_string() } else { Req.title.clone() };
		if Req.app.is_empty() { Base } else { format!("{Base} — {}", Req.app.trim_end_matches(".exe")) }
	};
	let Owner = Req.owner;
	let Left = left_at(Cx);
	let Display = Left.map(|(D, _)| D).or_else(|| owner_display(Owner, Cx));
	let Placement = Cx.try_global::<crate::settings::Settings>().map(|S| S.dialog_placement).unwrap_or_default();
	let (Area, Want) = (display_area(Display, Cx), picker_size(Display, Cx));
	let Bounds = match Left {
		Some((_, At)) => left_bounds(At, Area, Want),
		None => placement_bounds(Placement, Area, Want),
	};
	let Options = gpui::WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds)),
		display_id: Display,
		window_min_size: Some(size(px(640.), px(400.))),
		window_background: crate::theme::window_material(WindowBackgroundAppearance::MicaBackdrop),
		..fw_ui::title_bar::window_options()
	};
	let StartPath = Start.path().map(Path::to_path_buf);
	let Others: Vec<PathBuf> = crate::workspace::open_folders(Cx)
		.into_iter()
		.filter(|P| StartPath.as_ref().is_none_or(|S| !S.as_os_str().eq_ignore_ascii_case(P.as_os_str())))
		.take(12usize)
		.collect();
	let Pipe = RefCell::new(Some(Pipe));
	let ShownHwnd = Rc::new(Cell::new(0isize));
	let Sh = ShownHwnd.clone();
	let Opened = fw_ui::root::open(Options, Cx, move |Window, Cx| {
		Window.set_window_title(&Title);
		let Hwnd = crate::look::window::hwnd_of(Window);
		Sh.set(Hwnd);
		if Owner != 0 {
			fw_win::window::set_owner(Hwnd, Owner);
		}
		if Owner != 0 && fw_win::window::owner_chain_topmost(Owner) {
			let _ = fw_win::window::set_topmost(Hwnd, true);
			dialog_log("app picker: owner is always on top, picker made topmost");
		}
		fw_win::window::bring_to_front(Hwnd);
		if Owner != 0 {
			dialog_log(&format!("app picker: shown, above its owner: {:?}", fw_win::window::is_above(Hwnd, Owner)));
			raise_off_thread(Hwnd);
		}
		let Pipe = Pipe.borrow_mut().take();
		let UiaTitle = Title.clone();
		Cx.new(|Cx| {
			let mut Ws = Workspace::new(crate::workspace::WindowStart::At(Start), None, Window, Cx);
			for P in Others {
				Ws.add_quiet_tab(Location::Path(P), Window, Cx);
			}
			let EditLabel = if Req.mode == Mode::Folder { t!("Klasör:") } else { t!("Dosya adı:") };
			let Hint = EditLabel.trim_end_matches(':').to_string();
			let OkText = ok_label(&Req).to_string();
			let (UiaTx, mut UiaRx) = futures::channel::mpsc::unbounded();
			let Uia = fw_win::picker_uia::attach(
				Hwnd,
				fw_win::picker_uia::PickerUiaConfig {
					title: UiaTitle,
					edit_label: EditLabel.to_string(),
					ok_label: OkText,
					cancel_label: t!("İptal").to_string(),
					initial_name: Req.file_name.clone(),
				},
				move |Cmd| {
					let _ = UiaTx.unbounded_send(Cmd);
				},
			)
			.map(Rc::new);
			let Name = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(Hint).default_value(Req.file_name.clone()));
			let Session = Rc::new(PickSession {
				filter_ix: Cell::new(Req.filter_index.max(1)),
				req: Req,
				pipe: RefCell::new(Pipe),
				name: Name.clone(),
				last_selection: RefCell::new(Vec::new()),
				touched: Cell::new(false),
				_sub: RefCell::new(None),
				suggest: RefCell::default(),
				ok_at: Rc::new(Cell::new(None)),
				uia: Uia.clone(),
			});
			let Sub = Cx.subscribe_in(&Name, Window, |Ws: &mut Workspace, Input, Ev: &InputEvent, Window, Cx| {
				match Ev {
					InputEvent::PressEnter { .. } => accept(Ws, Window, Cx),
					InputEvent::Change => {
						if let Some(U) = Ws.picker().and_then(|S| S.uia.clone()) {
							U.set_name(&Input.read(Cx).value());
						}
						suggest(Ws, Cx);
					}
					_ => {}
				}
			});
			*Session._sub.borrow_mut() = Some(Sub);
			if Uia.is_some() {
				let WsWeak = Cx.entity().downgrade();
				Window
					.spawn(Cx, async move |Cx| {
						while let Some(Cmd) = UiaRx.next().await {
							let Res = Cx.update(|Window, Cx| {
								let Some(WsEnt) = WsWeak.upgrade() else { return };
								match Cmd {
									fw_win::picker_uia::PickerUiaCmd::SetName(Val) => {
										let _ = WsEnt.update(Cx, |Ws, Cx| {
											if let Some(S) = Ws.picker() {
												S.touched.set(true);
												S.name.update(Cx, |St, Cx| St.set_value(Val, Window, Cx));
											}
										});
									}
									fw_win::picker_uia::PickerUiaCmd::Accept => {
										let _ = WsEnt.update(Cx, |Ws, Cx| accept(Ws, Window, Cx));
									}
									fw_win::picker_uia::PickerUiaCmd::Cancel => {
										let _ = WsEnt.update(Cx, |Ws, _| cancel(Ws, Window));
									}
								}
							});
							if Res.is_err() {
								break;
							}
						}
					})
					.detach();
			}
			let Save = Session.req.mode == Mode::Save;
			let OkAt = Session.ok_at.clone();
			Ws.set_picker(Rc::clone(&Session), Window, Cx);
			if snap_pointer(Session.req.mode) && fw_win::sysparams::snap_to_default_button() {
				Window
					.spawn(Cx, async move |Cx| {
						Cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
						let _ = Cx.update(|Window, _| {
							let Some(B) = OkAt.get() else { return };
							let K = Window.scale_factor();
							let c = B.center();
							fw_win::sysparams::put_pointer_in(crate::look::window::hwnd_of(Window), (f32::from(c.x) * K).round() as i32, (f32::from(c.y) * K).round() as i32);
						});
					})
					.detach();
			}
			if Save {
				Cx.on_next_frame(Window, move |_, Window, Cx| select_name(&Name, Window, Cx));
			} else {
				let View = Ws.active_view();
				Cx.on_next_frame(Window, move |_, Window, Cx| {
					View.read(Cx).focus_handle(Cx).focus(Window, Cx);
				});
			}
			crate::preview_trace::mark("picker: workspace built");
			Ws
		})
	});
	let Picker = match Opened {
		Ok(Picker) => Picker,
		Err(E) => {
			log::error!("picker window: {E:#}");
			return;
		}
	};
	if Owner != 0 {
		let Shown = ShownHwnd.clone();
		Cx.spawn(async move |Cx| {
			loop {
				Cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
				let Hwnd = Shown.get();
				if Hwnd != 0 && !fw_win::window::exists(Hwnd) {
					break;
				}
				if !fw_win::window::exists(Owner) {
					dialog_log("app picker: the window that asked is gone, the picker closes");
					let (Handle, workspace) = &Picker;
					let _ = Handle.update(Cx, |_, Window, Cx| workspace.update(Cx, |Ws, _| cancel(Ws, Window)));
					break;
				}
			}
		})
		.detach();
	}
	Cx.spawn(async move |Cx| {
		let mut Waited = 0;
		let mut Retries = 0;
		for Ms in [50u64, 250, 600, 1200] {
			Cx.background_executor().timer(std::time::Duration::from_millis(Ms)).await;
			Waited += Ms;
			let Hwnd = ShownHwnd.get();
			if !should_retry_picker_front(Hwnd, fw_win::window::foreground(), fw_win::window::app_in_front()) {
				break;
			}
			log::info!("picker: not in front after {Ms} ms, bringing it forward");
			Retries += 1;
			fw_win::window::bring_to_front(Hwnd);
		}
		let Hwnd = ShownHwnd.get();
		dialog_log(&format!(
			"app picker: owner 0x{Owner:x}, in front: {}, {Retries} retries in {Waited} ms",
			Hwnd != 0 && fw_win::window::is_foreground(Hwnd)
		));
		let mut Last = String::new();
		let mut Lines = 0;
		let mut T = Waited;
		while Hwnd != 0 && T < 10_000 && Lines < 20 {
			Cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
			T += 100;
			if !fw_win::window::exists(Hwnd) {
				dialog_log(&format!("app picker: closed at {T} ms"));
				break;
			}
			if Owner != 0 && T <= 3_000 && !fw_win::window::app_in_front() && fw_win::window::is_above(Hwnd, Owner) == Some(false) {
				dialog_log(&format!("app picker at {T} ms: under its owner again, raised"));
				raise_off_thread(Hwnd);
			}
			let Front = fw_win::window::foreground();
			let State = format!(
				"front {}, picker's owner 0x{:x}, picker above its owner: {:?}",
				if Front == Hwnd { "picker".to_string() } else { fw_win::window::describe(Front) },
				fw_win::window::owner_of(Hwnd),
				if Owner != 0 { fw_win::window::is_above(Hwnd, Owner) } else { None },
			);
			if State != Last {
				dialog_log(&format!("app picker at {T} ms: {State}"));
				Last = State;
				Lines += 1;
			}
		}
	})
	.detach();

}

fn should_retry_picker_front(PickerHwnd: isize, FrontHwnd: isize, FrontIsOurApp: bool) -> bool {
	PickerHwnd != 0 && FrontHwnd != PickerHwnd && !FrontIsOurApp
}

#[cfg(test)]
mod front_retry_tests {
	use super::should_retry_picker_front;

	#[test]
	fn stops_retrying_once_picker_or_another_foldwick_window_is_in_front() {

		assert!(!should_retry_picker_front(0, 100, false), "invalid picker hwnd");
		assert!(!should_retry_picker_front(42, 42, true), "picker itself is foreground");
		assert!(!should_retry_picker_front(42, 99, true), "another Foldwick window is foreground");
		assert!(should_retry_picker_front(42, 99, false), "host app or another app is foreground");
		assert!(should_retry_picker_front(42, 0, false), "nothing is foreground");

	}
}

fn raise_off_thread(Hwnd: isize) {
	let _ = std::thread::Builder::new().name("picker-raise".into()).spawn(move || fw_win::window::raise_above_owner(Hwnd));
}

fn selection(Ws: &Workspace, Cx: &App) -> Vec<(PathBuf, bool)> {
	Ws.active_view().read(Cx).picker_selection_with_kind(Cx)
}

fn names_text(Paths: &[PathBuf]) -> String {

	let Name = |P: &PathBuf| P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	match Paths {
		[One] => Name(One),
		_ => Paths.iter().map(|P| format!("\"{}\"", Name(P))).collect::<Vec<_>>().join(" "),
	}

}

fn parse_names(Text: &str) -> Vec<String> {

	let T = Text.trim();
	if !T.contains('"') {
		return if T.is_empty() { Vec::new() } else { vec![T.to_string()] };
	}
	T.split('"').map(str::trim).filter(|S| !S.is_empty()).map(str::to_string).collect()

}

fn typed_shortcut(Dir: Option<&Path>, Text: &str) -> Option<PathBuf> {

	let Text = Text.trim();
	if Text.is_empty() || Text.contains('"') {
		return None;
	}
	let P = resolve(Dir, Text)?;
	if P.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk")) {
		return Some(P);
	}
	let mut Name = P.file_name()?.to_os_string();
	Name.push(".lnk");
	Some(P.with_file_name(Name))

}

fn resolve(Dir: Option<&Path>, Name: &str) -> Option<PathBuf> {

	let P = Path::new(Name);
	if P.is_absolute() {
		return Some(P.to_path_buf());
	}
	Dir.map(|D| D.join(Name))

}

pub(crate) fn save_ext(Spec: &str, DefaultExt: &str) -> Option<String> {

	let DefaultExt = DefaultExt.trim().trim_start_matches('.');
	first_ext(Spec).or_else(|| (!DefaultExt.is_empty()).then(|| DefaultExt.to_string()))

}

pub(crate) fn adds_type_ext(Typed: Option<&str>, Spec: &str, Known: impl Fn(&str) -> bool) -> bool {

	let Some(Ext) = Typed.filter(|E| !E.is_empty()) else { return true };
	let OfType = Spec.split(';').map(str::trim).filter_map(|P| P.strip_prefix("*.")).any(|E| E.eq_ignore_ascii_case(Ext));
	!OfType && !Known(Ext)

}

pub(crate) fn renamed_for_type(Name: &str, Old: &str, New: &str) -> Option<String> {

	let To = first_ext(New)?;
	let (Stem, Ext) = Name.rsplit_once('.')?;
	if Stem.is_empty() || Ext.eq_ignore_ascii_case(&To) {
		return None;
	}
	let OfOld = Old.split(';').map(str::trim).filter_map(|P| P.strip_prefix("*.")).any(|E| E.eq_ignore_ascii_case(Ext));
	OfOld.then(|| format!("{Stem}.{To}"))

}

fn suggested<'a>(Names: impl Iterator<Item = (&'a str, bool)> + Clone, Typed: &str) -> Vec<(String, bool)> {

	let Typed = Typed.trim_start().to_lowercase();
	let Begins = |Name: &str| {
		let mut N = Name.chars().flat_map(char::to_lowercase);
		Typed.chars().all(|c| N.next() == Some(c))
	};
	let Of = |Dirs: bool| Names.clone().filter(move |(_, Dir)| *Dir == Dirs);
	let Found: Vec<(String, bool)> = Of(false).chain(Of(true)).filter(|(N, _)| !Typed.is_empty() && Begins(N)).take(SUGGESTED).map(|(N, Dir)| (N.to_string(), Dir)).collect();
	match Found.as_slice() {
		[(One, _)] if One.to_lowercase() == Typed => Vec::new(),
		_ => Found,
	}

}

fn suggest(Ws: &Workspace, Cx: &mut Context<Workspace>) {

	let Some(S) = Ws.picker() else { return };
	let View = Ws.active_view().read(Cx);
	let Dir = View.current_dir();
	let Names = match Dir {
		Some(_) => suggested(View.visible.iter().map(|&Ei| View.entry(Ei)).map(|E| (&*E.name, E.is_dir())), &S.name.read(Cx).value()),
		None => Vec::new(),
	};
	S.suggest.replace(Suggest { names: Names, at: None, dir: Dir });
	Cx.notify();

}

fn take_suggestion(S: &PickSession, Ix: usize, Window: &mut Window, Cx: &mut App) {
	if let Some((Name, _)) = S.suggest.take().names.into_iter().nth(Ix) {
		S.name.update(Cx, |St, Cx| {
			St.set_value(Name, Window, Cx);
			St.focus(Window, Cx);
		});
	}
}

pub(crate) fn suggest_tab(S: &PickSession, Window: &mut Window, Cx: &mut App) -> bool {

	let First = (S.req.mode != Mode::Save && !S.suggest.borrow().names.is_empty()).then_some(0);
	let Some(At) = S.suggest.borrow().at.or(First) else { return false };
	take_suggestion(S, At, Window, Cx);
	true

}

pub(crate) fn suggest_key(S: &PickSession, Ev: &KeyDownEvent, Window: &mut Window, Cx: &mut Context<Workspace>) -> bool {

	let (N, At) = (S.suggest.borrow().names.len(), S.suggest.borrow().at);
	let M = &Ev.keystroke.modifiers;
	if N == 0 || M.modified() || M.shift {
		return false;
	}
	match Ev.keystroke.key.as_str() {
		Key @ ("down" | "up") => {
			let To = if Key == "down" { At.map_or(0, |I| (I + 1) % N) } else { At.map_or(N - 1, |I| (I + N - 1) % N) };
			S.suggest.borrow_mut().at = Some(To);
			let Name = S.suggest.borrow().names[To].0.clone();
			S.name.update(Cx, |St, Cx| St.set_value(Name, Window, Cx));
		}
		"escape" => drop(S.suggest.take()),
		_ => return false,
	}
	Cx.notify();
	true

}

fn suggestions(S: &Rc<PickSession>, P: &Palette) -> Option<AnyElement> {

	use fw_ui::IconName as L;
	let Shown = S.suggest.borrow();
	if Shown.names.is_empty() {
		return None;
	}
	let Rows = Shown.names.iter().enumerate().map(|(I, (Name, Dir))| {
		let S = S.clone();
		h_flex()
			.id(("pick-suggest", I))
			.mx_1()
			.px_2()
			.h(px(28.))
			.gap_2()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.text_sm()
			.when(Shown.at == Some(I), |D| D.bg(P.selection))
			.hover(|D| D.bg(P.hover))
			.cursor_pointer()
			.child(Icon::new(if *Dir { L::Folder } else { L::File }).size(icon::SM).text_color(if *Dir { P.accent } else { P.text_secondary }))
			.child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Name.clone()))
			.on_mouse_down(MouseButton::Left, move |_, Window, Cx| {
				Cx.stop_propagation();
				take_suggestion(&S, I, Window, Cx);
				Window.refresh();
			})
	});
	let List = v_flex()
		.absolute()
		.bottom(px(38.))
		.left_0()
		.right_0()
		.py_1()
		.rounded(theme::RADIUS)
		.bg(P.card_bg)
		.border_1()
		.border_color(P.border)
		.shadow_lg()
		.children(Rows);
	Some(deferred(List).with_priority(2).into_any_element())

}

fn sync_name(Ws: &Workspace, S: &PickSession, Window: &mut Window, Cx: &mut App) {

	let Sel = selection(Ws, Cx);
	let Wanted: Vec<PathBuf> = Sel.iter().filter(|(_, Dir)| *Dir == (S.req.mode == Mode::Folder)).map(|(P, _)| P.clone()).collect();
	if takes_folders(&S.req) && matches!(Sel.as_slice(), [(_, true)]) && !S.last_selection.borrow().is_empty() {
		S.last_selection.borrow_mut().clear();
		S.name.update(Cx, |St, Cx| St.set_value("", Window, Cx));
		return;
	}
	if S.req.mode == Mode::Save && !S.touched.get() {
		*S.last_selection.borrow_mut() = Wanted;
		return;
	}
	if Wanted.is_empty() || *S.last_selection.borrow() == Wanted {
		return;
	}
	*S.last_selection.borrow_mut() = Wanted.clone();
	let Text = names_text(&Wanted);
	S.name.update(Cx, |St, Cx| St.set_value(Text, Window, Cx));

}

fn finish(Ws: &mut Workspace, Paths: Vec<PathBuf>, Window: &mut Window, Cx: &mut App) {

	if let Some(S) = Ws.picker() {
		let Key = app_key(&S.req);
		if let Some(Dir) = finished_folder(S.req.mode, &Paths).filter(|_| !Key.is_empty()) {
			crate::settings::update(Cx, move |St| {
				St.dialog_last_folders.insert(Key, Dir.display().to_string());
			});
		}
		S.answer(Response { ok: true, paths: Paths.iter().map(|P| P.to_string_lossy().into_owned()).collect(), filter_index: S.filter_ix.get(), windows: false });
	}
	Workspace::hide_window(Window);
	Workspace::release_preview_host(Window);
	Window.remove_window();

}

pub(crate) fn cancel(Ws: &mut Workspace, Window: &mut Window) {

	answer_cancel(Ws);
	Workspace::hide_window(Window);
	Workspace::release_preview_host(Window);
	Window.remove_window();

}

pub(crate) fn answer_cancel(Ws: &mut Workspace) {
	if let Some(S) = Ws.picker() {
		S.answer(Response { ok: false, paths: Vec::new(), filter_index: S.filter_ix.get(), windows: false });
	}
}

pub(crate) fn picked(Ws: &mut Workspace, Paths: Vec<PathBuf>, Window: &mut Window, Cx: &mut Context<Workspace>) {

	let Some(S) = Ws.picker() else { return };
	if Paths.is_empty() {
		return accept(Ws, Window, Cx);
	}
	match S.req.mode {
		Mode::Folder => {}
		Mode::Open => {
			let Paths = if S.req.multi { Paths } else { Paths.into_iter().take(1).collect() };
			finish(Ws, Paths, Window, Cx);
		}
		Mode::Save => {
			if let Some(P) = Paths.into_iter().next() {
				let Name = P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
				S.name.update(Cx, |St, Cx| St.set_value(Name, Window, Cx));
				accept(Ws, Window, Cx);
			}
		}
	}

}

fn valid_save_target(Target: &Path) -> bool {
	Target.components().all(|c| match c {
		std::path::Component::Normal(N) => {
			let N = N.to_string_lossy();
			!N.contains([':', '*', '?', '"', '<', '>', '|']) && !N.ends_with('.') && !N.ends_with(' ')
		}
		_ => true,
	})
}

pub(crate) fn accept(Ws: &mut Workspace, Window: &mut Window, Cx: &mut Context<Workspace>) {

	let Some(S) = Ws.picker() else { return };
	S.suggest.take();
	if !matches!(S.req.mode, Mode::Folder) {
		let Dir = Ws.active_view().read(Cx).current_dir();
		let Text = S.name.read(Cx).value().trim().to_string();
		if let Some(Link) = typed_shortcut(Dir.as_deref(), &Text).filter(|L| L.is_file()) {
			Cx.spawn_in(Window, async move |Ws, Cx| {
				let folder = Cx.background_executor().spawn(async move { crate::folder_view::shortcut_folder(&Link) }).await;
				let _ = Ws.update_in(Cx, |Ws, Window, Cx| match folder {
					Some(To) => open_typed_folder(Ws, &S, To, Window, Cx),
					None => accept_as_typed(Ws, Window, Cx),
				});
			})
			.detach();
			return;
		}
	}
	accept_as_typed(Ws, Window, Cx);

}

fn name_after_folder(Req: &Request, FilterIx: u32) -> String {

	if Req.mode != Mode::Save {
		return String::new();
	}
	let Spec = |Ix: u32| Req.filters.get(Ix.saturating_sub(1) as usize).map_or("", |F| F.spec.as_str());
	renamed_for_type(&Req.file_name, Spec(Req.filter_index), Spec(FilterIx)).unwrap_or_else(|| Req.file_name.clone())

}

fn select_name(Name: &Entity<InputState>, Window: &mut Window, Cx: &mut App) {
	Name.update(Cx, |S, Cx| {
		let All = 0..S.value().len();
		S.focus(Window, Cx);
		S.set_selected_range(All, Cx);
	});
}

fn open_typed_folder(Ws: &mut Workspace, S: &PickSession, To: PathBuf, Window: &mut Window, Cx: &mut Context<Workspace>) {

	Ws.active_view().update(Cx, |V, Cx| V.navigate(Location::Path(To), Cx));
	let Name = name_after_folder(&S.req, S.filter_ix.get());
	let Back = !Name.is_empty();
	S.name.update(Cx, |St, Cx| St.set_value(Name, Window, Cx));
	if Back {
		S.touched.set(false);
		select_name(&S.name, Window, Cx);
	}

}

fn accept_as_typed(Ws: &mut Workspace, Window: &mut Window, Cx: &mut Context<Workspace>) {

	let Some(S) = Ws.picker() else { return };
	let View = Ws.active_view();
	let Dir = View.read(Cx).current_dir();
	let Text = S.name.read(Cx).value().trim().to_string();
	let Sel = selection(Ws, Cx);
	match S.req.mode {
		Mode::Folder => {
			let Chosen = match Sel.as_slice() {
				[(P, true)] => Some(P.clone()),
				_ => resolve(Dir.as_deref(), &Text).filter(|P| !Text.is_empty() && P.is_dir()).or(Dir),
			};
			match Chosen {
				Some(P) => finish(Ws, vec![P], Window, Cx),
				None => tell(t!("Bir klasöre girin ya da bir klasör seçin."), Window, Cx),
			}
		}
		Mode::Open => {
			if let Some(folder) = folder_choice(takes_folders(&S.req), &Sel, &Text, Dir.as_deref()) {
				return finish(Ws, vec![folder], Window, Cx);
			}
			let Files: Vec<PathBuf> = Sel.iter().filter(|(_, D)| !D).map(|(P, _)| P.clone()).collect();
			if !Files.is_empty() && Text == names_text(&Files) {
				return finish(Ws, if S.req.multi { Files } else { Files.into_iter().take(1).collect() }, Window, Cx);
			}
			let Names = parse_names(&Text);
			if Names.is_empty() {
				if let [(P, true)] = Sel.as_slice() {
					open_typed_folder(Ws, &S, P.clone(), Window, Cx);
				}
				return;
			}
			let Targets: Vec<PathBuf> = Names.iter().filter_map(|N| resolve(Dir.as_deref(), N)).collect();
			if let [One] = Targets.as_slice() {
				if One.is_dir() {
					return open_typed_folder(Ws, &S, One.clone(), Window, Cx);
				}
			}
			if Targets.is_empty() || Targets.iter().any(|T| !T.is_file()) {
				return tell(t!("Dosya bulunamadı. Adı ve klasörü denetleyin."), Window, Cx);
			}
			finish(Ws, if S.req.multi { Targets } else { Targets.into_iter().take(1).collect() }, Window, Cx);
		}
		Mode::Save => {
			if Text.is_empty() {
				return;
			}
			let Some(mut Target) = resolve(Dir.as_deref(), &Text) else {
				return tell(t!("Önce kaydedilecek klasörü açın."), Window, Cx);
			};
			if Target.is_dir() {
				return open_typed_folder(Ws, &S, Target, Window, Cx);
			}
			if !valid_save_target(&Target) {
				return tell(t!("Dosya adı şu karakterleri içeremez: \\ / : * ? \" < > | ve nokta ile bitemez."), Window, Cx);
			}
			let TypedExt = Target.extension().map(|E| E.to_string_lossy().into_owned());
			if adds_type_ext(TypedExt.as_deref(), &S.patterns(), fw_win::shell::is_known_ext)
				&& let Some(Ext) = save_ext(&S.patterns(), &S.req.default_ext)
			{
				let mut Name = Target.file_name().unwrap_or_default().to_os_string();
				Name.push(format!(".{Ext}"));
				Target.set_file_name(Name);
			}
			if Target.exists() && S.req.overwrite_prompt {
				confirm_overwrite(Target, Window, Cx);
				return;
			}
			finish(Ws, vec![Target], Window, Cx);
		}
	}

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AddressFileAction {
	Finish(PathBuf),
	ConfirmOverwrite { target: PathBuf, parent: Option<PathBuf>, name: String },
	Navigate(PathBuf),
}

pub(crate) fn address_file_action(Mode: Mode, OverwritePrompt: bool, path: PathBuf) -> AddressFileAction {
	match Mode {
		Mode::Open => AddressFileAction::Finish(path),
		Mode::Save if !OverwritePrompt => AddressFileAction::Finish(path),
		Mode::Save => AddressFileAction::ConfirmOverwrite {
			parent: path.parent().map(Path::to_path_buf),
			name: path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default(),
			target: path,
		},
		Mode::Folder => AddressFileAction::Navigate(path.parent().map(Path::to_path_buf).unwrap_or(path)),
	}
}

pub(crate) fn pick_address_file(Ws: &mut Workspace, Tab: Entity<FolderView>, path: PathBuf, Window: &mut Window, Cx: &mut Context<Workspace>) {

	let Some(S) = Ws.picker() else { return };
	match address_file_action(S.req.mode, S.req.overwrite_prompt, path) {
		AddressFileAction::Finish(Target) => finish(Ws, vec![Target], Window, Cx),
		AddressFileAction::ConfirmOverwrite { target: Target, parent: Parent, name: Name } => {
			if let Some(Parent) = Parent {
				let SameDir = Tab.read(Cx).current_dir().is_some_and(|D| D.as_os_str().eq_ignore_ascii_case(Parent.as_os_str()));
				if SameDir {
					if !Name.is_empty() {
						Tab.update(Cx, |V, Cx| V.select_now(Name.clone(), Cx));
					}
				} else {
					if !Name.is_empty() {
						Tab.update(Cx, |V, _| V.set_reselect(Name.clone()));
					}
					Tab.update(Cx, |V, Cx| V.navigate(Location::Path(Parent), Cx));
				}
			}
			S.touched.set(true);
			*S.last_selection.borrow_mut() = vec![Target.clone()];
			S.name.update(Cx, |St, Cx| St.set_value(Name, Window, Cx));
			confirm_overwrite(Target, Window, Cx);
		}
		AddressFileAction::Navigate(Dir) => {
			Tab.update(Cx, |V, Cx| V.navigate(Location::Path(Dir), Cx));
			if Ws.active_view() == Tab {
				Ws.focus_active(Window, Cx);
			}
		}
	}

}

fn confirm_overwrite(Target: PathBuf, Window: &mut Window, Cx: &mut Context<Workspace>) {

	let Name = Target.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	let WsHandle = Cx.entity().downgrade();
	let T2 = Target.clone();
	crate::prompt::show(
		format!("{Name} {}", t!("zaten var.")),
		Some(t!("Değiştirmek istiyor musunuz?").to_string()),
		None,
		vec![
			crate::prompt::Button::new(t!("Değiştir"), crate::prompt::Kind::Primary, move |_, Window, Cx| {
				if let Some(ws) = WsHandle.upgrade() {
					let p = T2.clone();
					ws.update(Cx, |ws, Cx| finish(ws, vec![p], Window, Cx));
				}
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);

}

fn tell(Msg: &str, Window: &mut Window, Cx: &mut App) {
	crate::prompt::show(Msg.to_string(), None, None, vec![crate::prompt::Button::new(t!("Tamam"), crate::prompt::Kind::Primary, |_, _, _| Ok(()))], Window, Cx);
}

fn footer_fit(StripW: f32) -> (f32, f32) {

	let Gap = if StripW < 480. { 6. } else { 12. };
	(Gap, ((StripW - 32. - 3. * 36. - 6. * Gap - 140.) / 2.).clamp(64., 104.0f32))

}

pub(crate) fn footer(Ws: &mut Workspace, S: &Rc<PickSession>, P: &Palette, StripW: f32, Window: &mut Window, Cx: &mut Context<Workspace>) -> AnyElement {

	sync_name(Ws, S, Window, Cx);
	if !S.name.read(Cx).focus_handle(Cx).is_focused(Window) || Ws.active_view().read(Cx).current_dir() != S.suggest.borrow().dir {
		S.suggest.take();
	}
	let IsOk: SharedString = {
		let Dir = Ws.active_view().read(Cx).current_dir();
		let Typed = S.name.read(Cx).value().to_string();
		match folder_choice(takes_folders(&S.req), &selection(Ws, Cx), &Typed, Dir.as_deref()) {
			Some(_) => S.req.folder_label.replace('&', "").into(),
			None => ok_label(&S.req),
		}
	};
	let Filter = (!S.req.filters.is_empty() && S.req.mode != Mode::Folder).then(|| {
		let Current: SharedString =
			S.req.filters.get(S.filter_ix.get().saturating_sub(1) as usize).map(|F| F.name.clone()).unwrap_or_default().into();
		let Me = Cx.entity().downgrade();
		let Filters = S.req.filters.clone();
		let Sel = S.filter_ix.get();
		div().w(px(240.)).flex_shrink(1.).min_w(px(64.)).child(crate::select_box::select_box_fill("pick-filter", P, Current, 36., move |_| {
			Filters
				.iter()
				.enumerate()
				.map(|(I, F)| {
					let Me = Me.clone();
					crate::select_box::Choice::new(F.name.clone(), Sel == I as u32 + 1, move |Window, Cx| {
						if let Some(Ws) = Me.upgrade() {
							Ws.update(Cx, |Ws, Cx| Ws.set_pick_filter(I as u32 + 1, Window, Cx));
						}
					})
				})
				.collect()
		}))
	});
	let (Gap, ButtonW) = footer_fit(StripW);
	let Tight = ButtonW < 104.0f32;
	let Button = |Id: &'static str, Label: SharedString, Primary: bool| {
		div()
			.id(Id)
			.h(px(36.))
			.min_w(px(ButtonW))
			.px_4()
			.when(Tight, |D| D.px_2())
			.flex()
			.flex_shrink(if Tight { 1. } else { 0. })
			.items_center()
			.justify_center()
			.rounded(theme::RADIUS_SM)
			.text_sm()
			.cursor_pointer()
			.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text).font_weight(FontWeight::SEMIBOLD).hover(|D| D.opacity(0.9)))
			.when(!Primary, |D| D.border_1().border_color(P.border).bg(P.card_bg).hover(|D| D.bg(P.hover)))
			.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Label))
	};
	use fw_ui::IconName as L;
	let icon = if S.req.mode == Mode::Folder { L::Folder } else { L::File };
	let Prefix = div().pl_1().pr_1().text_color(P.text_secondary).child(Icon::new(icon).size(px(15.)));
	let NameRow = h_flex()
		.w_full()
		.h(px(36.))
		.px_2()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.bg(P.hover)
		.border_1()
		.border_color(P.border)
		.child(div().flex_1().min_w_0().child(
			crate::text_menu::input(&S.name).appearance(false).prefix(Prefix),
		))
		.relative()
		.key_context(crate::actions::PICK_NAME_CTX)
		.child(uia_place(S, fw_win::picker_uia::PickerPart::Name))
		.children(suggestions(S, P));
	let QuickJumpBtn = div()
		.id("pick-quick-jump")
		.size(px(36.))
		.flex()
		.flex_shrink_0()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.cursor_pointer()
		.border_1()
		.border_color(P.border)
		.bg(P.card_bg)
		.hover(|D| D.bg(P.hover))
		.child(Icon::new(L::FolderOpen).size(icon::MD).text_color(P.text_secondary))
		.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Quick jump (Ctrl+G)"), Cx))
		.on_click(Cx.listener(|Ws, _, Window, Cx| Ws.toggle_quick_jump(Window, Cx)));
	let ActionRow = h_flex()
		.w_full()
		.gap(px(Gap))
		.items_center()
		.children(start_pin(Ws, S, P, Cx))
		.children(windows_dialog_button(S, P, Cx))
		.child(QuickJumpBtn)
		.children(Filter)
		.child(div().flex_1())
		.child({
			let At = S.ok_at.clone();
			Button("pick-ok", IsOk, true)
				.relative()
				.child(canvas(move |B, _, _| At.set(Some(B)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
				.child(uia_place(S, fw_win::picker_uia::PickerPart::Accept))
				.on_click(Cx.listener(|Ws, _, Window, Cx| accept(Ws, Window, Cx)))
		})
		.child(
			Button("pick-cancel", t!("İptal").into(), false)
				.relative()
				.child(uia_place(S, fw_win::picker_uia::PickerPart::Cancel))
				.on_click(Cx.listener(|Ws, _, Window, _| cancel(Ws, Window))),
		);
	v_flex()
		.w_full()
		.flex_shrink_0()
		.px_4()
		.py_3()
		.gap_2p5()
		.border_t_1()
		.border_color(P.divider)
		.bg(P.bar_bg)
		.child(NameRow)
		.child(ActionRow)
		.into_any_element()

}

#[cfg(test)]
mod tests {
	use super::{SUGGESTED, adds_type_ext, folder_choice, name_after_folder, names_text, parse_names, renamed_for_type, resolve, save_ext, suggested, typed_shortcut, valid_save_target};

	#[test]
	fn names_that_begin_with_the_typed_text_are_offered() {

		let Here = [("Invoices", true), ("inventory", true), ("Invoice 1.pdf", false), ("INVOICE 2.pdf", false), ("Notes.txt", false), ("Şema.pdf", false)];
		let Of = |Typed: &str| suggested(Here.iter().copied(), Typed).into_iter().map(|(N, _)| N).collect::<Vec<_>>();
		assert_eq!(Of("inv"), ["Invoice 1.pdf", "INVOICE 2.pdf", "Invoices", "inventory"]);
		assert_eq!(Of("invoice 2"), ["INVOICE 2.pdf"]);
		assert_eq!(Of("şE"), ["Şema.pdf"]);
		assert_eq!(Of("notes.TXT"), Vec::<String>::new(), "typed out already");
		assert_eq!(Of("voice"), Vec::<String>::new(), "only from the beginning");
		assert_eq!(Of(" "), Vec::<String>::new());
		assert_eq!(suggested((0..20).map(|_| ("a", false)), "A").len(), SUGGESTED);

	}

	#[test]
	fn a_typed_name_can_name_a_shortcut() {

		use std::path::PathBuf;
		let Here = Some(std::path::Path::new(r"C:\links"));
		assert_eq!(typed_shortcut(Here, "Projects"), Some(PathBuf::from(r"C:\links\Projects.lnk")));
		assert_eq!(typed_shortcut(Here, "Projects.lnk"), Some(PathBuf::from(r"C:\links\Projects.lnk")));
		assert_eq!(typed_shortcut(Here, "Projects.LNK"), Some(PathBuf::from(r"C:\links\Projects.LNK")));
		assert_eq!(typed_shortcut(Here, "notes.txt"), Some(PathBuf::from(r"C:\links\notes.txt.lnk")));
		assert_eq!(typed_shortcut(Here, r"D:\other\Work"), Some(PathBuf::from(r"D:\other\Work.lnk")));
		assert_eq!(typed_shortcut(Here, ""), None);
		assert_eq!(typed_shortcut(Here, "\"a\" \"b\""), None, "several names");

	}

	#[test]
	fn a_save_name_with_a_character_windows_refuses_is_not_taken() {

		use std::path::Path;
		assert!(!valid_save_target(Path::new(r"C:\Users\me\Downloads\Paper title: subtitle.pdf")));
		assert!(!valid_save_target(Path::new(r"C:\Users\me\Downloads\a?.pdf")));
		assert!(!valid_save_target(Path::new(r"C:\Users\me\Downloads\rapor.")));
		assert!(valid_save_target(Path::new(r"C:\Users\me\Downloads\Paper title - subtitle.pdf")));
		assert!(valid_save_target(Path::new(r"\\server\share\a b.pdf")));

	}

	#[test]
	fn a_version_number_at_the_end_of_a_name_is_not_its_extension() {

		let Known = |E: &str| ["xlsx", "txt", "png"].contains(&E);
		assert!(adds_type_ext(Some("0"), "*.xlsx", Known), "report_v2.0");
		assert!(adds_type_ext(None, "*.xlsx", Known));
		assert!(!adds_type_ext(Some("XLSX"), "*.xlsx", Known), "the type's own extension stays");
		assert!(!adds_type_ext(Some("txt"), "*.xlsx", Known), "a known type typed on purpose stays");
		assert!(!adds_type_ext(Some("prproj"), "*.prproj", |_| false), "the chosen type's own, even unregistered");

	}

	#[test]
	fn the_chosen_file_type_gives_the_extension() {

		assert_eq!(save_ext("*.jpg;*.jpeg", "png").as_deref(), Some("jpg"), "the chosen type over the app's default");
		assert_eq!(save_ext("*.*", "png").as_deref(), Some("png"), "All files: the app's default");
		assert_eq!(save_ext("*.*", ""), None);
		assert_eq!(save_ext("*.*", ".prproj").as_deref(), Some("prproj"), "a default given with its dot: no second dot (issue 2775)");
		assert_eq!(save_ext("*.*", "."), None);
		assert_eq!(renamed_for_type("photo.png", "*.png", "*.jpg;*.jpeg").as_deref(), Some("photo.jpg"));
		assert_eq!(renamed_for_type("photo.PNG", "*.png", "*.jpg").as_deref(), Some("photo.jpg"));
		assert_eq!(renamed_for_type("photo", "*.png", "*.jpg"), None, "no extension: it is added when saving");
		assert_eq!(renamed_for_type("notes.txt", "*.png", "*.jpg"), None, "an extension of another type stays");
		assert_eq!(renamed_for_type("photo.png", "*.png", "*.*"), None, "All files has no extension of its own");
		assert_eq!(renamed_for_type("my.photo.png", "*.png", "*.webp").as_deref(), Some("my.photo.webp"));

	}
	use std::path::{Path, PathBuf};

	#[test]
	fn the_button_of_an_open_dialog_selects_unless_the_app_names_it() {

		use foldwick_dialog::proto::{Mode, Request};
		let Open = Request { mode: Mode::Open, ..Default::default() };
		assert_eq!(super::ok_label(&Open), crate::t!("Seç"));
		assert_eq!(super::ok_label(&Request { ok_label: "&Open".into(), ..Open }), "Open", "the app's own words stay");

	}

	#[test]
	fn a_folder_typed_as_the_name_gives_the_save_name_back() {

		use foldwick_dialog::proto::{Filter, Mode, Request};
		let Filter = |Name: &str, Spec: &str| Filter { name: Name.into(), spec: Spec.into() };
		let Save = Request {
			mode: Mode::Save,
			file_name: "photo.png".into(),
			filters: vec![Filter("PNG", "*.png"), Filter("JPEG", "*.jpg;*.jpeg"), Filter("All files", "*.*")],
			filter_index: 1,
			..Default::default()
		};
		assert_eq!(name_after_folder(&Save, 1), "photo.png");
		assert_eq!(name_after_folder(&Save, 2), "photo.jpg", "the type chosen since then");
		assert_eq!(name_after_folder(&Save, 3), "photo.png");
		assert_eq!(name_after_folder(&Request { filters: Vec::new(), filter_index: 0, ..Save.clone() }, 1), "photo.png");
		assert_eq!(name_after_folder(&Request { mode: Mode::Open, ..Save.clone() }, 1), "", "an Open dialog has no name to keep");
		assert_eq!(name_after_folder(&Request { file_name: String::new(), ..Save }, 1), "");

	}

	#[test]
	fn an_app_that_takes_folders_gets_the_selected_folder_or_the_open_one() {

		let Dir = Path::new(r"C:\projeler");
		let folder = (PathBuf::from(r"C:\projeler\uygulama"), true);
		let file = (PathBuf::from(r"C:\projeler\pom.xml"), false);
		assert_eq!(folder_choice(true, &[folder.clone()], "", Some(Dir)), Some(folder.0.clone()));
		assert_eq!(folder_choice(true, &[folder.clone()], "pom.xml", Some(Dir)), Some(folder.0.clone()));
		assert_eq!(folder_choice(true, &[], "  ", Some(Dir)), Some(Dir.to_path_buf()));
		assert_eq!(folder_choice(true, &[], "", None), None, "no folder is open (a list of drives)");
		assert_eq!(folder_choice(true, &[file.clone()], "pom.xml", Some(Dir)), None);
		assert_eq!(folder_choice(true, &[], "pom.xml", Some(Dir)), None);
		assert_eq!(folder_choice(true, &[folder.clone(), file.clone()], "", Some(Dir)), None);
		assert_eq!(folder_choice(false, &[folder], "", Some(Dir)), None);
		assert_eq!(folder_choice(false, &[], "", Some(Dir)), None);

	}

	#[test]
	fn names_round_trip() {

		let Ps = vec![PathBuf::from(r"C:\a\bir.txt"), PathBuf::from(r"C:\a\iki dosya.txt")];
		assert_eq!(names_text(&Ps), "\"bir.txt\" \"iki dosya.txt\"");
		assert_eq!(parse_names(&names_text(&Ps)), vec!["bir.txt", "iki dosya.txt"]);
		assert_eq!(parse_names("  rapor.pdf "), vec!["rapor.pdf"]);
		assert!(parse_names("").is_empty());
		assert_eq!(resolve(Some(Path::new(r"C:\a")), "b.txt"), Some(PathBuf::from(r"C:\a\b.txt")));
		assert_eq!(resolve(None, r"D:\x.txt"), Some(PathBuf::from(r"D:\x.txt")));
		assert_eq!(resolve(None, "x.txt"), None);

	}

	#[test]
	fn address_file_action_handles_open_save_and_folder_modes() {

		use super::{AddressFileAction, address_file_action};
		use foldwick_dialog::proto::Mode;

		let Xpi = PathBuf::from(r"C:\Users\tb\Documents\firefox-extensions\Picket Domain Router-2.0.3.xpi");
		let Zip = PathBuf::from(r"C:\Users\tb\archive.zip");
		assert_eq!(address_file_action(Mode::Open, true, Xpi.clone()), AddressFileAction::Finish(Xpi.clone()));
		assert_eq!(address_file_action(Mode::Open, false, Zip.clone()), AddressFileAction::Finish(Zip));
		assert_eq!(address_file_action(Mode::Save, false, Xpi.clone()), AddressFileAction::Finish(Xpi.clone()));
		assert_eq!(
			address_file_action(Mode::Save, true, Xpi.clone()),
			AddressFileAction::ConfirmOverwrite {
				target: Xpi.clone(),
				parent: Some(PathBuf::from(r"C:\Users\tb\Documents\firefox-extensions")),
				name: "Picket Domain Router-2.0.3.xpi".into(),
			}
		);
		assert_eq!(
			address_file_action(Mode::Folder, false, Xpi),
			AddressFileAction::Navigate(PathBuf::from(r"C:\Users\tb\Documents\firefox-extensions"))
		);

	}
}

fn dialog_log(Line: &str) {

	use std::io::Write;
	let Some(Dir) = std::env::var_os("LOCALAPPDATA") else { return };
	let path = PathBuf::from(Dir).join("foldwick").join("dialog.log");
	let Secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_secs());
	if let Ok(mut F) = std::fs::OpenOptions::new().append(true).open(&path) {
		let _ = writeln!(F, "{Secs} foldwick[{}] app {} {Line}", std::process::id(), env!("CARGO_PKG_VERSION"));
	}

}

#[cfg(test)]
mod start_folder_tests {
	use super::{StartCandidate, finished_folder, is_usable_active_folder, resolve_start_folder, start_folders};
	use fw_core::history::Location;
	use foldwick_dialog::proto::{Mode, Request};
	use std::path::{Path, PathBuf};

	fn req(folder: Option<&str>, FromApp: Option<bool>) -> Request {
		Request { folder: folder.map(Into::into), folder_from_app: FromApp, ..Default::default() }
	}

	fn paths(Candidates: Vec<StartCandidate>) -> Vec<String> {
		Candidates.into_iter().map(|c| c.path).collect()
	}

	#[test]
	fn the_last_folder_comes_before_a_default_but_not_before_the_apps_choice_or_a_pin() {

		let Last = || Some(r"D:\Projects".to_string());
		assert_eq!(paths(start_folders(None, None, Last(), &req(Some(r"C:\Users\me\Documents"), Some(false)))), [r"D:\Projects", r"C:\Users\me\Documents"]);
		assert_eq!(paths(start_folders(None, None, Last(), &req(Some(r"C:\Work"), Some(true)))), [r"C:\Work"], "the app's own folder wins");
		assert_eq!(paths(start_folders(Some(r"E:\Pinned".into()), None, Last(), &req(None, Some(false)))), [r"E:\Pinned", r"D:\Projects"]);
		assert_eq!(paths(start_folders(None, None, Last(), &req(Some(r"C:\Old"), None))), [r"C:\Old"], "an older DLL: as before");

	}

	#[test]
	fn auto_jump_precedence_overrides_app_folder_but_respects_pins() {

		let Active = || Some(r"F:\ActiveTab".to_string());
		let Last = || Some(r"D:\LastUsed".to_string());
		let c = start_folders(None, Active(), Last(), &req(Some(r"C:\Users\me\Documents"), Some(false)));
		assert_eq!(paths(c.clone()), [r"F:\ActiveTab", r"D:\LastUsed", r"C:\Users\me\Documents"]);
		assert!(c[0].require_confirmed && !c[1].require_confirmed && !c[2].require_confirmed);
		assert_eq!(paths(start_folders(None, Active(), Last(), &req(None, Some(false)))), [r"F:\ActiveTab", r"D:\LastUsed"]);
		assert_eq!(paths(start_folders(None, Active(), Last(), &req(Some(r"C:\Work"), Some(true)))), [r"F:\ActiveTab", r"C:\Work"]);
		assert_eq!(
			paths(start_folders(Some(r"E:\Pinned".into()), Active(), Last(), &req(Some(r"C:\Docs"), Some(false)))),
			[r"E:\Pinned", r"F:\ActiveTab", r"D:\LastUsed", r"C:\Docs"]
		);
		assert_eq!(
			paths(start_folders(Some(r"E:\Pinned".into()), Active(), Last(), &req(Some(r"C:\Work"), Some(true)))),
			[r"E:\Pinned", r"F:\ActiveTab", r"C:\Work"]
		);
		assert_eq!(paths(start_folders(None, Active(), Last(), &req(None, None))), [r"F:\ActiveTab"]);
		assert_eq!(paths(start_folders(None, Active(), Last(), &req(Some(r"C:\Old"), None))), [r"F:\ActiveTab", r"C:\Old"]);

	}

	#[test]
	fn resolve_start_folder_falls_back_on_missing_or_timed_out_active_folder() {

		let Cands = start_folders(None, Some(r"\\offline\share".into()), Some(r"D:\Last".into()), &req(Some(r"C:\Default"), Some(false)));
		let Chosen = resolve_start_folder(Cands.clone(), |P, _| {
			if P == Path::new(r"\\offline\share") { None } else { Some(true) }
		});
		assert_eq!(Chosen, Location::Path(PathBuf::from(r"D:\Last")));
		let Chosen = resolve_start_folder(Cands, |P, _| {
			if P == Path::new(r"\\offline\share") { Some(false) } else { Some(true) }
		});
		assert_eq!(Chosen, Location::Path(PathBuf::from(r"D:\Last")));
		let OkCands = start_folders(None, Some(r"F:\Active".into()), Some(r"D:\Last".into()), &req(None, Some(false)));
		let Chosen = resolve_start_folder(OkCands, |_, _| Some(true));
		assert_eq!(Chosen, Location::Path(PathBuf::from(r"F:\Active")));
		let Wsl = start_folders(None, None, None, &req(Some(r"\\wsl$\Ubuntu\home"), Some(true)));
		assert_eq!(resolve_start_folder(Wsl, |_, _| None), Location::Path(PathBuf::from(r"\\wsl$\Ubuntu\home")));
		let Bad = start_folders(None, Some(r"Z:\Gone".into()), Some(r"Y:\Gone".into()), &req(None, Some(false)));
		assert_eq!(resolve_start_folder(Bad, |_, _| Some(false)), Location::Home);

	}

	#[test]
	fn active_folder_filter_rejects_empty_remote_and_archive_paths() {

		assert!(is_usable_active_folder(Path::new(r"C:\Users\me\Documents")));
		assert!(is_usable_active_folder(Path::new(r"\\server\share\docs")));
		assert!(!is_usable_active_folder(Path::new("")));
		assert!(!is_usable_active_folder(Path::new("ftp://example.com/pub")));
		assert!(!is_usable_active_folder(Path::new("sftp://host/home/user")));
		let Root = std::env::temp_dir().join(format!("fw-picker-autojump-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&Root).unwrap();
		let Archive = Root.join("pack.zip");
		std::fs::write(&Archive, b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
		for Inside in [Archive.clone(), Archive.join("sub")] {
			let Cands = start_folders(None, Some(Inside.display().to_string()), Some(Root.display().to_string()), &req(None, Some(false)));
			let Chosen = resolve_start_folder(Cands, |P, Limit| crate::is_dir_bounded(P.to_path_buf(), Limit));
			assert_eq!(Chosen, Location::Path(Root.clone()), "archive path {Inside:?} falls back to real folder");
		}
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_pick_is_remembered_by_its_folder() {

		let Dir = std::env::temp_dir();
		assert_eq!(finished_folder(Mode::Open, &[Dir.join("rapor.pdf")]), Some(Dir.clone()));
		assert_eq!(finished_folder(Mode::Save, &[Dir.join("new.txt")]), Some(Dir.clone()));
		assert_eq!(finished_folder(Mode::Folder, &[Dir.join("x")]), Some(Dir.join("x")));
		assert_eq!(finished_folder(Mode::Open, &[]), None::<PathBuf>);

	}
}
