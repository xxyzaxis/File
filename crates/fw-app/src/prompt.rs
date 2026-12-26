use std::cell::Cell;
use std::rc::Rc;

use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName, tokens::icon};
use gpui::*;
use fw_ui::look::Popup;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::theme::{self, Palette};

pub type OnButton = Rc<dyn Fn(Option<String>, &mut Window, &mut App) -> Result<(), String>>;

pub struct Button {
	pub label: SharedString,
	pub kind: Kind,
	pub run: OnButton,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
	Primary,
	Normal,
	Danger,
}

impl Button {
	pub fn new(Label: impl Into<SharedString>, kind: Kind, Run: impl Fn(Option<String>, &mut Window, &mut App) -> Result<(), String> + 'static) -> Self {
		Self { label: Label.into(), kind, run: Rc::new(Run) }
	}
	pub fn cancel() -> Self {
		Self::new(crate::t!("İptal"), Kind::Normal, |_, _, _| Ok(()))
	}
}

pub struct Choice {
	pub label: SharedString,
	pub options: Vec<SharedString>,
	pub selected: Rc<std::cell::Cell<usize>>,
}

pub struct SideButton {
	pub icon: IconName,
	pub tip: SharedString,
	pub run: Rc<dyn Fn(&mut App) -> bool>,
}

pub struct Check {
	pub label: SharedString,
	pub note: SharedString,
	pub on: Rc<std::cell::Cell<bool>>,
}

pub struct Body {
	pub view: AnyView,
	pub has_keys: Rc<dyn Fn(&Window, &App) -> bool>,
	pub enter: Rc<dyn Fn(bool, &mut Window, &mut App)>,
}

pub type MakeBody = Box<dyn FnOnce(Rc<dyn Fn(&mut Window, &mut App)>, &mut Window, &mut App) -> Body>;

pub struct DialogView {
	title: SharedString,
	message: Option<SharedString>,
	error: Option<SharedString>,
	input: Option<Entity<InputState>>,
	textarea: Option<Entity<InputState>>,
	masked: bool,
	choices: Vec<Choice>,
	checks: Vec<Check>,
	body: Option<Body>,
	buttons: Vec<Button>,
	side: Option<SideButton>,
	focus: FocusHandle,
	keyed: Option<usize>,
	default: Option<usize>,
	snap_ix: Option<usize>,
	snap_at: Rc<Cell<Option<Bounds<Pixels>>>>,
	rich: Option<Rich>,
	owner: Option<AnyWindowHandle>,
	anchor: Rc<Cell<Option<f32>>>,
	card_h: Rc<Cell<f32>>,
	glass: Option<crate::glass_watch::PopupGlass>,
	_glass_watch: Option<Task<()>>,
	surface: Popup,
	_sub: Option<Subscription>,
}

pub struct Rich {
	pub symbol: IconName,
	pub item: (IconName, SharedString, Option<SharedString>),
	pub list: Option<(SharedString, Vec<(IconName, SharedString, SharedString)>)>,
}

struct Host(Option<(AnyWindowHandle, Entity<DialogView>, Option<FocusHandle>, Option<AnyWindowHandle>)>);
impl Global for Host {}

pub fn show(
	Title: impl Into<SharedString>,
	Message: Option<String>,
	Input: Option<(String, String)>,
	Buttons: Vec<Button>,
	Window: &mut Window,
	Cx: &mut App,
) {
	show_with(Title, Message, Input, Vec::new(), Buttons, Window, Cx)
}

pub fn show_with(
	Title: impl Into<SharedString>,
	Message: Option<String>,
	Input: Option<(String, String)>,
	Choices: Vec<Choice>,
	Buttons: Vec<Button>,
	Window: &mut Window,
	Cx: &mut App,
) {
	show_inner(Title, Message, Input, false, false, Choices, Vec::new(), Buttons, None, None, None, None, Window, Cx)
}

#[cfg(windows)]
pub fn show_multiline(Title: impl Into<SharedString>, Message: Option<String>, Input: Option<(String, String)>, Buttons: Vec<Button>, Window: &mut Window, Cx: &mut App) {
	show_inner(Title, Message, Input, false, true, Vec::new(), Vec::new(), Buttons, None, None, None, None, Window, Cx)
}

#[allow(clippy::too_many_arguments)]
pub fn show_with_checks(
	Title: impl Into<SharedString>,
	Message: Option<String>,
	Choices: Vec<Choice>,
	Checks: Vec<Check>,
	Buttons: Vec<Button>,
	Side: Option<SideButton>,
	Window: &mut Window,
	Cx: &mut App,
) {
	show_inner(Title, Message, None, false, false, Choices, Checks, Buttons, None, Side, None, None, Window, Cx)
}

pub fn show_form(Title: impl Into<SharedString>, Message: Option<String>, Body: MakeBody, Buttons: Vec<Button>, Window: &mut Window, Cx: &mut App) {
	show_inner(Title, Message, None, false, false, Vec::new(), Vec::new(), Buttons, None, None, Some(Body), None, Window, Cx)
}

pub fn notice(Title: impl Into<SharedString>, Message: String, Window: &mut Window, Cx: &mut App) {
	show(Title, Some(Message), None, vec![Button::new(crate::t!("Tamam"), Kind::Primary, |_, _, _| Ok(()))], Window, Cx)
}

pub fn ask(Title: impl Into<SharedString>, Message: String, Window: &mut Window, Cx: &mut App) -> futures::channel::oneshot::Receiver<bool> {

	let (Tx, Rx) = futures::channel::oneshot::channel::<bool>();
	let Tx = Rc::new(std::cell::Cell::new(Some(Tx)));
	let Answer = |Yes: bool| {
		let Tx = Tx.clone();
		move |_: Option<String>, _: &mut Window, _: &mut App| {
			if let Some(Tx) = Tx.take() {
				let _ = Tx.send(Yes);
			}
			Ok(())
		}
	};
	let Buttons = vec![Button::new(crate::t!("Evet"), Kind::Primary, Answer(true)), Button::new(crate::t!("Hayır"), Kind::Normal, Answer(false))];
	show(Title, Some(Message), None, Buttons, Window, Cx);
	Rx

}

pub fn pick_rich(
	Title: impl Into<SharedString>,
	Message: String,
	Rich: Option<Rich>,
	Labels: Vec<(SharedString, Kind)>,
	Window: &mut Window,
	Cx: &mut App,
) -> futures::channel::oneshot::Receiver<usize> {
	pick_rich_inner(Title, Message, Rich, Labels, None, Window, Cx)
}

pub fn pick_rich_with_default(
	Title: impl Into<SharedString>,
	Message: String,
	Rich: Option<Rich>,
	Labels: Vec<(SharedString, Kind)>,
	DefaultIx: usize,
	Window: &mut Window,
	Cx: &mut App,
) -> futures::channel::oneshot::Receiver<usize> {
	pick_rich_inner(Title, Message, Rich, Labels, Some(DefaultIx), Window, Cx)
}

#[allow(clippy::too_many_arguments)]
fn pick_rich_inner(
	Title: impl Into<SharedString>,
	Message: String,
	Rich: Option<Rich>,
	Labels: Vec<(SharedString, Kind)>,
	Default: Option<usize>,
	Window: &mut Window,
	Cx: &mut App,
) -> futures::channel::oneshot::Receiver<usize> {

	let (Tx, Rx) = futures::channel::oneshot::channel::<usize>();
	let Tx = Rc::new(std::cell::Cell::new(Some(Tx)));
	let Buttons = Labels
		.into_iter()
		.enumerate()
		.map(|(Ix, (Label, kind))| {
			let Tx = Tx.clone();
			Button::new(Label, kind, move |_: Option<String>, _: &mut Window, _: &mut App| {
				if let Some(Tx) = Tx.take() {
					let _ = Tx.send(Ix);
				}
				Ok(())
			})
		})
		.collect();
	show_inner(Title, Some(Message), None, false, false, Vec::new(), Vec::new(), Buttons, Rich, None, None, Default, Window, Cx);
	Rx

}

pub fn show_secret(Title: impl Into<SharedString>, Message: Option<String>, Placeholder: String, Buttons: Vec<Button>, Window: &mut Window, Cx: &mut App) {
	show_inner(Title, Message, Some((String::new(), Placeholder)), true, false, Vec::new(), Vec::new(), Buttons, None, None, None, None, Window, Cx)
}

#[allow(clippy::too_many_arguments)]
fn show_inner(
	Title: impl Into<SharedString>,
	Message: Option<String>,
	Input: Option<(String, String)>,
	Masked: bool,
	Multiline: bool,
	Choices: Vec<Choice>,
	Checks: Vec<Check>,
	Buttons: Vec<Button>,
	Rich: Option<Rich>,
	Side: Option<SideButton>,
	Body: Option<MakeBody>,
	Default: Option<usize>,
	Window: &mut Window,
	Cx: &mut App,
) {

	crate::hover_tip::dismiss(Cx);
	let Restore = Window.focused(Cx);
	let Parts = Parts { title: Title.into(), message: Message, input: Input, masked: Masked, multiline: Multiline, choices: Choices, checks: Checks, buttons: Buttons, rich: Rich, side: Side, body: Body, default: Default };
	let OwnerHwnd = crate::look::window::hwnd_of(Window);
	let Buried = fw_win::desktop::cover::is_cover(OwnerHwnd) || fw_win::window::is_topmost(OwnerHwnd);
	if (crate::settings::glass_available() && crate::glass::shown(OwnerHwnd)) || Buried || card_out_of_sight(RICH_W, Window, Cx) {
		show_windowed(Parts, Restore, OwnerHwnd, Buried, Window, Cx);
		return;
	}
	let View = make_view(Parts, None, Window, Cx);
	snap_pointer(&View, Window, Cx);
	focus_view(&View, Window, Cx);
	Cx.set_global(Host(Some((Window.window_handle(), View, Restore, None))));
	Window.refresh();

}

const CARD_MARGIN: f32 = 24.;

pub(crate) fn card_out_of_sight(Width: f32, Window: &Window, Cx: &App) -> bool {

	if !cfg!(windows) {
		return false;
	}
	let Win = Window.bounds();
	Window.display(Cx).is_some_and(|D| !card_fits(Win, size(px(Width), Win.size.height - px(CARD_MARGIN)), D.visible_bounds()))

}

fn card_fits(Win: Bounds<Pixels>, Card: Size<Pixels>, Area: Bounds<Pixels>) -> bool {

	let Card = size(Card.width.min(Win.size.width), Card.height.min(Win.size.height));
	let At = Bounds::new(Win.center() - point(Card.width / 2., Card.height / 2.), Card);
	At.left() >= Area.left() && At.top() >= Area.top() && At.right() <= Area.right() && At.bottom() <= Area.bottom()

}

fn kept_in(Start: f32, Len: f32, Lo: f32, Hi: f32) -> f32 {
	Start.min(Hi - Len).max(Lo)
}

pub(crate) fn origin_in_sight(Width: f32, Height: f32, Window: &Window, Cx: &App) -> Point<Pixels> {

	let Ob = Window.bounds();
	let mut Origin = point(Ob.origin.x + (Ob.size.width - px(Width)) / 2., Ob.origin.y + (Ob.size.height - px(Height)) / 2.);
	if let Some(Area) = Window.display(Cx).map(|D| D.visible_bounds()).filter(|_| cfg!(windows)) {
		Origin.x = px(kept_in(Origin.x.into(), Width, Area.left().into(), Area.right().into()));
		Origin.y = px(kept_in(Origin.y.into(), Height, Area.top().into(), Area.bottom().into()));
	}
	Origin

}

struct Parts {
	title: SharedString,
	message: Option<String>,
	input: Option<(String, String)>,
	masked: bool,
	multiline: bool,
	choices: Vec<Choice>,
	checks: Vec<Check>,
	buttons: Vec<Button>,
	rich: Option<Rich>,
	side: Option<SideButton>,
	body: Option<MakeBody>,
	default: Option<usize>,
}

fn show_windowed(Parts: Parts, Restore: Option<FocusHandle>, OwnerHwnd: isize, Topmost: bool, Window: &mut Window, Cx: &mut App) {

	let Owner = Window.window_handle();
	let Width = if Parts.rich.is_some() { RICH_W } else { 440.0f32 };
	let Height = 220.;
	let Origin = origin_in_sight(Width, Height, Window, Cx);
	let Dark = Palette::for_window(Window).dark;
	let Surface = theme::popup(Cx, true, false);
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(Origin, size(px(Width), px(Height))))),
		display_id: Window.display(Cx).map(|D| D.id()),
		titlebar: None,
		focus: true,
		show: true,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: Surface.background(false),
		..Default::default()
	};
	let Made: Rc<std::cell::RefCell<Option<Entity<DialogView>>>> = Rc::default();
	let Got = Made.clone();
	let Opened = Cx.open_window_sync(Opts, move |W, Cx| {
		let Hwnd = crate::theme::style_popup(W, Cx, Dark, false);
		fw_win::window::set_owner(Hwnd, OwnerHwnd);
		crate::glass::keep_out_of_capture(Hwnd);
		let View = make_view(Parts, Some(Owner), W, Cx);
		View.update(Cx, |V, Cx| {
			V.surface = Surface;
			if Surface.glass() {
				V.glass = Some(crate::glass_watch::PopupGlass::start_panel(Hwnd, Dark));
				V._glass_watch = Some(crate::glass_watch::watch(Cx, |T: &mut DialogView| T.glass.as_mut()));
			}
		});
		snap_pointer(&View, W, Cx);
		focus_view(&View, W, Cx);
		fw_win::window::bring_to_front(Hwnd);
		if Topmost {
			let _ = fw_win::window::set_topmost(Hwnd, true);
		}
		*Got.borrow_mut() = Some(View.clone());
		View
	});
	let View = Made.borrow_mut().take();
	match (Opened, View) {
		(Ok(Handle), Some(View)) => {
			Cx.set_global(Host(Some((Owner, View, Restore, Some(Handle.into())))));
			Window.refresh();
		}
		(R, _) => {
			if let Err(E) = R {
				log::warn!("dialog window: {E:#}");
			}
		}
	}

}

fn snap_pointer(View: &Entity<DialogView>, Window: &mut Window, Cx: &mut App) {
	if fw_win::sysparams::snap_to_default_button() {
		let At = View.read(Cx).snap_at.clone();
		Window
			.spawn(Cx, async move |Cx| {
				Cx.background_executor().timer(std::time::Duration::from_millis(220)).await;
				let _ = Cx.update(|Window, _| {
					let (Some(B), Some(Hwnd)) = (At.get(), window_hwnd(Window)) else { return };
					let K = Window.scale_factor();
					let C = B.center();
					fw_win::sysparams::put_pointer_in(Hwnd, (f32::from(C.x) * K).round() as i32, (f32::from(C.y) * K).round() as i32);
				});
			})
			.detach();
	}
}

fn focus_view(View: &Entity<DialogView>, Window: &mut Window, Cx: &mut App) {

	if let Some(Enter) = View.read(Cx).body.as_ref().map(|B| B.enter.clone()) {
		return Enter(true, Window, Cx);
	}
	if let Some(T) = View.read(Cx).textarea.clone() {
		T.update(Cx, |S, Cx| S.focus(Window, Cx));
		return;
	}
	match View.read(Cx).input.clone() {
		Some(I) => I.update(Cx, |S, Cx| S.focus(Window, Cx)),
		None => Window.focus(&View.read(Cx).focus.clone(), Cx),
	}

}

const RICH_W: f32 = 520.;

fn make_view(Parts: Parts, Owner: Option<AnyWindowHandle>, window: &mut Window, Cx: &mut App) -> Entity<DialogView> {

	let Parts { title: Title, message: Message, input: Input, masked: Masked, multiline: Multiline, choices: Choices, checks: Checks, buttons: Buttons, rich: Rich, side: Side, body: Body, default: Default } = Parts;
	Cx.new(|Cx| {
		let Me: WeakEntity<DialogView> = Cx.weak_entity();
		let Body = Body.map(|Make| {
			let Submit: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window: &mut Window, Cx: &mut App| {
				let Me = Me.clone();
				window.defer(Cx, move |window, Cx| {
					let _ = Me.update(Cx, |D, Cx| D.press_primary(window, Cx));
				});
			});
			Make(Submit, window, Cx)
		});
		let (Input, Textarea) = if Multiline {
			let Textarea = Input.map(|(Initial, Placeholder)| {
				Cx.new(|Cx| InputState::new(window, Cx).auto_grow(2, 8).placeholder(Placeholder).default_value(Initial))
			});
			(None, Textarea)
		} else {
			let Input = Input.map(|(Initial, Placeholder)| {
				Cx.new(|Cx| {
					let mut S = InputState::new(window, Cx).placeholder(Placeholder).masked(Masked);
					S.set_value(Initial, window, Cx);
					S
				})
			});
			(Input, None)
		};
		let Sub = if let Some(T) = Textarea.as_ref() {
			Some(Cx.subscribe_in(T, window, |This: &mut DialogView, _, Ev: &InputEvent, _window, Cx| {
				if let InputEvent::Change = Ev
					&& This.error.take().is_some()
				{
					Cx.notify();
				}
			}))
		} else {
			Input.as_ref().map(|I| {
				Cx.subscribe_in(I, window, |This: &mut DialogView, _, Ev: &InputEvent, window, Cx| {
					if let InputEvent::PressEnter { .. } = Ev {
						This.press_primary(window, Cx);
					} else if let InputEvent::Change = Ev {
						if This.error.take().is_some() {
							Cx.notify();
						}
					}
				})
			})
		};
		let Main = Default.or_else(|| main_button(&Buttons.iter().map(|B| B.kind).collect::<Vec<_>>()));
		let Keyed = if Input.is_some() || Textarea.is_some() || Body.is_some() { None } else { Main.or(Some(0)) };
		let SnapIx = Main.or(if Buttons.is_empty() { None } else { Some(0) });
		DialogView {
			title: Title.into(),
			message: Message.map(Into::into),
			error: None,
			input: Input,
			textarea: Textarea,
			masked: Masked,
			choices: Choices,
			checks: Checks,
			body: Body,
			buttons: Buttons,
			side: Side,
			default: Default,
			focus: Cx.focus_handle(),
			keyed: Keyed,
			snap_ix: SnapIx,
			snap_at: Rc::new(Cell::new(None)),
			rich: Rich,
			owner: Owner,
			anchor: Rc::new(Cell::new(None)),
			card_h: Rc::new(Cell::new(0.)),
			glass: None,
			_glass_watch: None,
			surface: Popup::Card,
			_sub: Sub,
		}
	})

}

fn window_hwnd(Window: &Window) -> Option<isize> {

	use raw_window_handle::{HasWindowHandle, RawWindowHandle};
	match HasWindowHandle::window_handle(Window).map(|H| H.as_raw()) {
		Ok(RawWindowHandle::Win32(H)) => Some(H.hwnd.get()),
		_ => None,
	}

}

pub fn current(Window: &Window, Cx: &App) -> Option<AnyElement> {

	let (Handle, View, _, popup) = Cx.try_global::<Host>()?.0.as_ref()?;
	if *Handle != Window.window_handle() {
		return None;
	}
	Some(match popup {
		None => View.clone().into_any_element(),
		Some(popup) => veil(*popup),
	})

}

pub(crate) fn veil(popup: AnyWindowHandle) -> AnyElement {
	div()
		.id("dialog-veil")
		.absolute()
		.inset_0()
		.bg(hsla(0., 0., 0., 0.25))
		.occlude()
		.on_mouse_down(MouseButton::Left, move |_, _, Cx| {
			Cx.stop_propagation();
			let _ = popup.update(Cx, |_, W, _| W.activate_window());
		})
		.into_any_element()
}

#[cfg(windows)]
pub(crate) fn active_id(Cx: &App) -> Option<EntityId> {
	Some(Cx.try_global::<Host>()?.0.as_ref()?.1.entity_id())
}

pub fn close(Window: &mut Window, Cx: &mut App) {

	let Some(Some((Owner, _, Restore, popup))) = Cx.try_global::<Host>().map(|H| H.0.clone()) else { return };
	Cx.set_global(Host(None));
	let Here = Window.window_handle();
	if let Some(popup) = popup {
		if popup == Here {
			Window.remove_window();
		} else {
			let _ = popup.update(Cx, |_, W, _| W.remove_window());
		}
	}
	let GiveBack = move |W: &mut Window, Cx: &mut App| {
		if let Some(F) = &Restore {
			W.focus(F, Cx);
		}
		W.refresh();
	};
	if Owner == Here {
		GiveBack(Window, Cx);
	} else {
		let _ = Owner.update(Cx, |_, W, Cx| {
			W.activate_window();
			GiveBack(W, Cx)
		});
	}

}

impl DialogView {
	fn button_row(&self, Buttons: Div, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Some(Side) = self.side.as_ref() else { return Buttons.into_any_element() };
		let Tip = Side.tip.clone();
		let icon = div()
			.id("dlg-side")
			.size(px(32.))
			.flex()
			.items_center()
			.justify_center()
			.rounded(theme::RADIUS_SM)
			.border_1()
			.border_color(P.border)
			.bg(P.hover)
			.text_color(P.text)
			.hover(|S| S.opacity(0.9))
			.active(|S| S.opacity(0.8))
			.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
			.child(Icon::new(Side.icon).size(icon::MD))
			.on_click(Cx.listener(|This, _, _, Cx| {
				let Some(Run) = This.side.as_ref().map(|S| S.run.clone()) else { return };
				if !Run(Cx) {
					This.side = None;
				}
				Cx.notify();
			}));
		h_flex().items_center().child(icon).child(div().flex_1()).child(Buttons).into_any_element()

	}

	fn value(&self, Cx: &App) -> Option<String> {

		if let Some(T) = self.textarea.as_ref() {
			return Some(T.read(Cx).value().to_string());
		}
		self.input.as_ref().map(|I| I.read(Cx).value().to_string())

	}

	fn put_away(&self, Window: &mut Window, Cx: &mut App) {

		let Last = Cx.try_global::<Host>().and_then(|H| H.0.as_ref()).and_then(|H| H.3);
		if self.owner.is_some() && Last != Some(Window.window_handle()) {
			Window.remove_window();
		} else {
			close(Window, Cx);
		}

	}

	fn press(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(B) = self.buttons.get(Ix) else { return };
		let (Run, Value) = (B.run.clone(), self.value(Cx));
		let R = match self.owner {
			Some(Owner) => Owner.update(Cx, |_, W, Cx| Run(Value, W, Cx)).unwrap_or(Ok(())),
			None => Run(Value, Window, Cx),
		};
		match R {
			Ok(()) => self.put_away(Window, Cx),
			Err(E) => {
				self.error = (!E.is_empty()).then(|| E.into());
				Cx.notify();
			}
		}

	}

	fn step(&mut self, Step: isize, Window: &mut Window, Cx: &mut Context<Self>) {

		let N = self.buttons.len();
		if N == 0 {
			return;
		}
		if let (Some(Body), Some(Ix)) = (self.body.as_ref(), self.keyed)
			&& ((Step > 0 && Ix + 1 == N) || (Step < 0 && Ix == 0))
		{
			let Enter = Body.enter.clone();
			self.keyed = None;
			Enter(Step > 0, Window, Cx);
			Cx.notify();
			return;
		}
		self.keyed = Some(next_button(self.keyed, Step, N));
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	fn press_primary(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {
		if let Some(Ix) = self.default.or_else(|| main_button(&self.buttons.iter().map(|B| B.kind).collect::<Vec<_>>())) {
			self.press(Ix, Window, Cx);
		}
	}
}

impl DialogView {
	fn check_list(&self, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let mut List = v_flex().id("dlg-checks").max_h(px(300.)).overflow_y_scroll().rounded(theme::RADIUS_SM).border_1().border_color(P.border).bg(P.content_bg);
		for (I, C) in self.checks.iter().enumerate() {
			let On = C.on.get();
			let cell = C.on.clone();
			let Mark = div()
				.size(px(16.))
				.flex_shrink_0()
				.rounded(px(4.))
				.border_1()
				.border_color(if On { P.accent } else { P.border })
				.when(On, |D| D.bg(P.accent).flex().items_center().justify_center().child(Icon::new(IconName::Check).size(icon::XS).text_color(P.accent_text)));
			List = List.child(
				h_flex()
					.id(("dlg-check", I))
					.h(px(30.))
					.px_2()
					.gap_2()
					.items_center()
					.flex_shrink_0()
					.cursor_pointer()
					.hover(|S| S.bg(P.hover))
					.child(Mark)
					.child(div().flex_1().min_w_0().truncate().text_sm().child(C.label.clone()))
					.child(div().flex_shrink_0().text_xs().text_color(P.text_secondary).child(C.note.clone()))
					.on_click(Cx.listener(move |_, _, _, Cx| {
						cell.set(!cell.get());
						Cx.notify();
					})),
			);
		}
		List.into_any_element()

	}
}

impl Render for DialogView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let NormalHover = P.dialog_button_hover();
		let NormalPressed = P.dialog_button_pressed();
		let Windowed = self.owner.is_some();
		let mut Buttons = h_flex().gap_2().justify_end();
		for (Ix, B) in self.buttons.iter().enumerate() {
			let (Bg, Fg) = match B.kind {
				Kind::Primary => (P.accent, P.accent_text),
				Kind::Danger => (P.danger, P.accent_text),
				Kind::Normal => (P.hover, P.text),
			};
			let Keyed = self.keyed == Some(Ix);
			let Probe = (self.snap_ix == Some(Ix)).then(|| {
				let At = self.snap_at.clone();
				canvas(move |B, _, _| At.set(Some(B)), |_, _, _, _| {}).absolute().size_full()
			});
			Buttons = Buttons.child(
				div()
					.id(("dlg-btn", Ix))
					.relative()
					.children(Probe)
					.when(Keyed, |D| D.border_2().border_color(P.text))
					.min_w(px(96.))
					.h(px(32.))
					.px_4()
					.flex()
					.items_center()
					.justify_center()
					.rounded(theme::RADIUS_SM)
					.text_sm()
					.cursor_pointer()
					.bg(Bg)
					.text_color(Fg)
					.when(B.kind == Kind::Normal && !Keyed, |D| D.border_1().border_color(P.border))
					.when(B.kind != Kind::Normal && !Keyed, |D| D.border_2().border_color(transparent_black()))
					.when(B.kind == Kind::Normal, |D| D.hover(|S| S.bg(NormalHover)).active(|S| S.bg(NormalPressed)))
					.when(B.kind != Kind::Normal, |D| D.hover(|S| {
						if B.kind == Kind::Primary {
							P.dialog_primary_hover(S)
						} else {
							let S = S.bg(P.dialog_colored_button(Bg, false));
							if Keyed { S } else { S.border_color(P.dialog_colored_border()) }
						}
					}).active(|S| S.bg(P.dialog_colored_button(Bg, true))))
					.child(B.label.clone())
					.on_click(Cx.listener(move |This, _, Window, Cx| This.press(Ix, Window, Cx))),
			);
		}
		let mut ChoiceRows = Vec::new();
		for (Ci, C) in self.choices.iter().enumerate() {
			let cell = C.selected.clone();
			let Pick = Cx.listener(move |_, Oi: &usize, _, Cx| {
				cell.set(*Oi);
				Cx.notify();
			});
			let Seg = segmented(format!("dlg-ch-{Ci}"), &C.options, C.selected.get(), &P, move |Oi, Window, Cx| Pick(&Oi, Window, Cx));
			ChoiceRows.push(
				v_flex()
					.gap_1()
					.child(div().text_xs().text_color(P.text_secondary).child(C.label.clone()))
					.child(Seg),
			);
		}
		let Held = !Windowed && self.body.is_some();
		let Top = Held.then(|| self.anchor.get()).flatten().map(|A| A.min(f32::from(Window.viewport_size().height) - self.card_h.get() - 12.).max(12.));
		let Measure = Held.then(|| {
			let (Anchor, CardH) = (self.anchor.clone(), self.card_h.clone());
			canvas(
				move |B, Window, _| {
					let H = f32::from(B.size.height);
					if Anchor.get().is_none() {
						Anchor.set(Some((f32::from(Window.viewport_size().height) - H) / 2.));
					}
					if (CardH.get() - H).abs() > 0.5 {
						CardH.set(H);
						Window.request_animation_frame();
					}
				},
				|_, _, _, _| {},
			)
			.absolute()
			.size_full()
		});
		let Room = if Windowed && cfg!(windows) { Window.display(Cx).map(|D| D.visible_bounds().size.height) } else { None };
		let (Settled, KeepTop) = (self.anchor.clone(), self.body.is_some());
		div()
			.id("dialog-layer")
			.absolute()
			.inset_0()
			.flex()
			.items_center()
			.justify_center()
			.occlude()
			.when(!Windowed, |D| D.bg(hsla(0., 0., 0., 0.35)))
			.when(Windowed, |D| D.items_start())
			.when_some(Top, |D, T| D.items_start().pt(px(T)))
			.track_focus(&self.focus)
			.key_context(crate::actions::DIALOG_CTX)
			.on_action(Cx.listener(|This, _: &crate::actions::DialogNext, Window, Cx| This.step(1, Window, Cx)))
			.on_action(Cx.listener(|This, _: &crate::actions::DialogPrev, Window, Cx| This.step(-1, Window, Cx)))
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
				let InBox = This.input.as_ref().is_some_and(|I| I.read(Cx).focus_handle(Cx).is_focused(Window))
					|| This.textarea.as_ref().is_some_and(|T| T.read(Cx).focus_handle(Cx).is_focused(Window))
					|| This.body.as_ref().is_some_and(|B| (B.has_keys)(Window, Cx));
				match Ev.keystroke.key.as_str() {
					"escape" => {
						This.put_away(Window, Cx);
						Cx.stop_propagation();
					}
					"left" | "up" if !InBox => {
						This.step(-1, Window, Cx);
						Cx.stop_propagation();
					}
					"right" | "down" if !InBox => {
						This.step(1, Window, Cx);
						Cx.stop_propagation();
					}
					"enter" | "space" if !InBox && !Ev.is_held => {
						match This.keyed {
							Some(Ix) => This.press(Ix, Window, Cx),
							None if Ev.keystroke.key == "enter" => This.press_primary(Window, Cx),
							None => {}
						}
						Cx.stop_propagation();
					}
					_ => {}
				}
			}))
			.child(
				v_flex()
					.relative()
					.w(px(if self.rich.is_some() { RICH_W } else { 440.0f32 }))
					.when(Held, |D| D.max_h(Window.viewport_size().height - px(CARD_MARGIN)))
					.when_some(Room, |D, H| D.max_h(H))
					.bg(P.popup_fill(self.surface, self.glass.as_ref()))
					.when(!Windowed, |D| fw_ui::tokens::raised(D).border_color(P.border))
					.when(Windowed, |D| {
						let Fit = move |B: Bounds<Pixels>, Window: &mut Window, Cx: &mut App| {
							if fit_window(B, KeepTop && Settled.get().is_some(), Window, Cx) {
								Settled.set(Some(0.));
							}
						};
						D.child(canvas(Fit, |_, _, _, _| {}).absolute().size_full())
					})
					.children(Measure)
					.overflow_hidden()
					.text_color(P.text)
					.children(self.rich.as_ref().map(|R| {
						div()
							.id("dlg-rich")
							.when(Room.is_some(), |D| D.min_h_0().overflow_y_scroll())
							.child(rich_body(&self.title, self.message.clone(), R, &P))
					}))
					.when(self.rich.is_none(), |D| D.child(
						v_flex()
							.id("dlg-content")
							.when(Held || Room.is_some(), |D| D.min_h_0().overflow_y_scroll())
							.p_6()
							.gap_3()
							.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(self.title.clone()))
							.children(self.message.clone().map(|M| div().text_sm().text_color(P.text_secondary).child(M)))
							.children(self.input.as_ref().map(|I| text_box(I, self.masked, None, if self.error.is_some() { P.danger } else { P.accent }, &P)))
							.children(self.textarea.as_ref().map(|T| {
								let Border = if self.error.is_some() { P.danger } else { P.accent };
								crate::text_menu::textarea(T, &P, Some(Border))
							}))
							.children(self.body.as_ref().map(|B| B.view.clone()))
							.children(self.error.clone().map(|E| div().text_xs().text_color(P.danger).child(E)))
							.children(ChoiceRows)
							.when(!self.checks.is_empty(), |D| D.child(self.check_list(&P, Cx))),
					))
					.child(div().flex_shrink_0().px_6().py_4().bg(P.hover).border_t_1().border_color(P.divider).child(self.button_row(Buttons, &P, Cx)))
					.with_animation("dialog-in", Animation::new(std::time::Duration::from_millis(160)).with_easing(ease_out_quint()), move |El, T| {
						if Windowed { El.opacity(T) } else { El.opacity(T).mt(px(10. * (1. - T))) }
					}),
			)

	}
}

pub(crate) fn segmented(Id: impl Into<SharedString>, Options: &[SharedString], Selected: usize, P: &Palette, Pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Div {

	let Id: SharedString = Id.into();
	let Pick = Rc::new(Pick);
	let (Hover, Pressed) = (P.dialog_button_hover(), P.dialog_button_pressed());
	let mut Seg = h_flex().p(px(2.)).gap(px(2.)).rounded(theme::RADIUS_SM).bg(P.content_bg).border_1().border_color(P.border);
	for (Oi, O) in Options.iter().enumerate() {
		let On = Oi == Selected;
		let Pick = Pick.clone();
		Seg = Seg.child(
			div()
				.id(SharedString::from(format!("{Id}-{Oi}")))
				.flex_1()
				.h(px(28.))
				.flex()
				.items_center()
				.justify_center()
				.rounded(px(4.))
				.text_sm()
				.cursor_pointer()
				.border_1().border_color(transparent_black())
				.when(On, |D| D.bg(P.card_bg).shadow_sm().font_weight(FontWeight::MEDIUM).hover(|S| S.border_color(P.text)))
				.when(!On, |D| D.text_color(P.text_secondary).hover(|S| S.bg(Hover)).active(|S| S.bg(Pressed)))
				.child(O.clone())
				.on_click(move |_, Window, Cx| Pick(Oi, Window, Cx)),
		);
	}
	Seg

}

const LOCK_AMBER: Hsla = Hsla { h: 38. / 360., s: 0.95, l: 0.52, a: 1. };

pub(crate) fn fit_window(Card: Bounds<Pixels>, KeepTop: bool, Window: &mut Window, Cx: &mut App) -> bool {

	let Hwnd = crate::look::window::hwnd_of(Window);
	let K = Window.scale_factor();
	let Want = (f32::from(Card.size.height) * K).round() as i32;
	let Some((R, _)) = fw_win::window::rect(Hwnd) else { return false };
	let Have = R[3] - R[1];
	if Want > 0 && (Want - Have).abs() > 1 {
		let mut Top = if KeepTop { R[1] } else { R[1] + (Have - Want) / 2 };
		if let Some(Area) = Window.display(Cx).map(|D| D.visible_bounds()).filter(|_| cfg!(windows)) {
			Top = kept_in(Top as f32, Want as f32, f32::from(Area.top()) * K, f32::from(Area.bottom()) * K).round() as i32;
		}
		Cx.spawn(async move |_| fw_win::window::place_quietly(Hwnd, [R[0], Top, R[2], Top + Want])).detach();
		return false;
	}
	true

}

pub(crate) fn text_box(I: &Entity<InputState>, Masked: bool, Suffix: Option<AnyElement>, Border: Hsla, P: &Palette) -> fw_ui::input::Input {
	crate::text_menu::input(I).dialog(P.content_bg, Border)
		.when(Masked, |D| D.mask_toggle(crate::t!("Parolayı göster"), crate::t!("Parolayı gizle")))
		.when_some(Suffix, |D, S| D.suffix(S))
}

fn rich_body(Title: &SharedString, Message: Option<SharedString>, R: &Rich, P: &Palette) -> impl IntoElement {

	let (icon, Name, Place) = R.item.clone();
	h_flex()
		.p_6()
		.gap_5()
		.items_start()
		.child(
			div()
				.size(px(64.))
				.flex_shrink_0()
				.flex()
				.items_center()
				.justify_center()
				.rounded(px(16.))
				.bg(Hsla { a: 0.14, ..LOCK_AMBER })
				.child(Icon::new(R.symbol).size(px(34.)).text_color(LOCK_AMBER)),
		)
		.child(
			v_flex()
				.flex_1()
				.min_w_0()
				.gap_3()
				.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(Title.clone()))
				.child(
					h_flex()
						.gap_3()
						.items_center()
						.px_3()
						.py_2()
						.rounded(theme::RADIUS_SM)
						.bg(P.hover)
						.child(Icon::new(icon).size(px(28.)).text_color(P.accent))
						.child(
							v_flex()
								.min_w_0()
								.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_ellipsis().overflow_hidden().whitespace_nowrap().child(Name))
								.children(Place.map(|Pl| div().text_xs().text_color(P.text_secondary).text_ellipsis().overflow_hidden().whitespace_nowrap().child(Pl))),
						),
				)
				.children(Message.map(|M| div().text_sm().text_color(P.text_secondary).child(M)))
				.children(R.list.clone().map(|(Heading, Rows)| {
					v_flex()
						.gap_1()
						.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(P.text_secondary).child(Heading))
						.child(v_flex().id("dlg-rich-list").max_h(px(300.)).overflow_y_scroll().children(Rows.into_iter().map(|(Ic, Text, End)| {
							h_flex()
								.gap_2()
								.items_center()
								.py_1()
								.child(Icon::new(Ic).size(icon::MD).text_color(P.text_secondary))
								.child(div().flex_1().min_w_0().text_sm().text_ellipsis().overflow_hidden().whitespace_nowrap().child(Text))
								.child(div().flex_shrink_0().text_xs().text_color(P.text_tertiary).child(End))
						})))
				})),
		)

}

fn next_button(From: Option<usize>, Step: isize, N: usize) -> usize {
	match From {
		None if Step >= 0 => 0,
		None => N - 1,
		Some(I) => (I as isize + Step).rem_euclid(N as isize) as usize,
	}
}

fn main_button(Kinds: &[Kind]) -> Option<usize> {
	Kinds.iter().position(|K| *K == Kind::Primary).or_else(|| Kinds.iter().position(|K| *K == Kind::Danger))
}

#[cfg(test)]
mod main_button_tests {
	use super::{Kind, main_button};

	#[test]
	fn the_keyboard_goes_round_the_buttons() {

		use super::next_button;
		assert_eq!((next_button(Some(0), 1, 2), next_button(Some(1), 1, 2)), (1, 0));
		assert_eq!((next_button(Some(0), -1, 2), next_button(None, 1, 3), next_button(None, -1, 3)), (1, 0, 2));

	}

	#[test]
	fn enter_presses_the_primary_button_else_the_danger_one() {

		assert_eq!(main_button(&[Kind::Normal, Kind::Primary]), Some(1));
		assert_eq!(main_button(&[Kind::Danger, Kind::Normal]), Some(0), "a permanent delete: Enter confirms it (issue 42)");
		assert_eq!(main_button(&[Kind::Danger, Kind::Primary]), Some(1), "a primary button wins over a danger one");
		assert_eq!(main_button(&[Kind::Normal]), None);

	}
}

#[cfg(test)]
mod placement_tests {
	use super::{CARD_MARGIN, RICH_W, card_fits, kept_in};
	use gpui::{Bounds, point, px, size};

	#[test]
	fn a_card_past_the_screens_free_area_does_not_fit() {

		let Area = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1032.)));
		let Fits = |X, Y, W, H| card_fits(Bounds::new(point(px(X), px(Y)), size(px(W), px(H))), size(px(RICH_W), px(H - CARD_MARGIN)), Area);
		assert!(Fits(300., 100., 1280., 800.));
		assert!(Fits(-8., -8., 1936., 1048.), "maximized: the frame lies past the edges, the card does not");
		assert!(!Fits(300., 300., 1280., 800.), "the window's foot is behind the taskbar: a tall card's buttons would be too");
		assert!(!Fits(300., 750., 1280., 800.), "only the top of the window is above the taskbar");
		assert!(!Fits(-900., 100., 1280., 800.) && !Fits(1500., 100., 1280., 800.), "past the left and the right edge");
		assert!(Fits(1500., 780., 400., 250.), "a small window in the corner cuts the card, the screen does not");

	}

	#[test]
	fn a_dialogs_window_is_moved_into_the_free_area() {

		assert_eq!(kept_in(400., 220., 0., 1032.), 400.);
		assert_eq!(kept_in(1040., 220., 0., 1032.), 812.);
		assert_eq!(kept_in(-300., 440., -200., 1720.), -200.);
		assert_eq!(kept_in(500., 1200., 0., 1032.), 0., "taller than the screen: its top stays in sight");

	}
}

#[cfg(test)]
mod dialog_material_tests {
	use crate::settings::MenuMaterial::{Acrylic, Automatic, Glass, Mica, Solid};
	use gpui::WindowBackgroundAppearance::{Blurred, MicaBackdrop, Opaque, Transparent};
	use fw_ui::look::Popup;

	#[test]
	fn a_chosen_popup_material_wins_over_the_glass_behind_the_dialog() {

		let DialogMaterial = |Choice, Materials, glass| {
			let Surface = crate::settings::popup_material(Choice).resolve(true, false, Materials, glass);
			(Surface.glass(), Surface.background(false), Surface == Popup::Card)
		};
		assert_eq!(DialogMaterial(Automatic, true, true), (true, Transparent, false), "Automatic keeps the glass");
		assert_eq!(DialogMaterial(Solid, true, true), (false, Opaque, true), "issue 3660: Solid, not HyperGlass");
		assert_eq!(DialogMaterial(Mica, true, true), (false, MicaBackdrop, false), "issue 3660: Mica, not HyperGlass");
		assert_eq!(DialogMaterial(Acrylic, true, true), (false, Blurred, false));
		assert_eq!(DialogMaterial(Glass, true, true), (true, Transparent, false));
		assert_eq!(DialogMaterial(Mica, false, true), (false, Opaque, true), "no materials on this Windows: plain");
		assert_eq!(DialogMaterial(Glass, true, false), (false, Opaque, true), "no glass here: plain");

	}
}
