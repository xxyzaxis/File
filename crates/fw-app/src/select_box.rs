use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::look::Popup;
use fw_ui::tokens::{radius, space, typography};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::glass_watch::{self, PopupGlass};
#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;
use crate::liquid::{self, Glide};
use crate::t;
use crate::theme::{self, Palette};

pub const SEARCH_FROM: usize = 10;

fn icon_px() -> f32 {
	(16. * crate::settings::text_scale()).round()
}

fn search_h() -> f32 {
	(40.0f32 * crate::settings::text_scale()).round()
}

pub struct Choice {
	pub label: SharedString,
	pub selected: bool,
	pub disabled: bool,
	pub featured: Option<SharedString>,
	pub run: Rc<dyn Fn(&mut Window, &mut App)>,
}

impl Choice {
	pub fn new(Label: impl Into<SharedString>, Selected: bool, Run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
		Self { label: Label.into(), selected: Selected, disabled: false, featured: None, run: Rc::new(Run) }
	}

	pub fn featured(mut self, Face: impl Into<SharedString>) -> Self {

		self.featured = Some(Face.into());
		self

	}

	pub fn disabled(mut self, Disabled: bool) -> Self {

		self.disabled = Disabled;
		self

	}
}

struct OpenPopup {
	window: AnyWindowHandle,
	owner: AnyWindowHandle,
	key: SharedString,
	field: Bounds<Pixels>,
	owner_origin: Point<Pixels>,
	in_window: Option<(Entity<SelectView>, Bounds<Pixels>)>,
	restore: Option<FocusHandle>,
}

#[derive(Default)]
struct Host {
	open: Option<OpenPopup>,
	closed: Option<(SharedString, Instant)>,
}
impl Global for Host {}

fn anchor_moved(OpenField: Bounds<Pixels>, NowField: Bounds<Pixels>, OpenOrigin: Point<Pixels>, NowOrigin: Point<Pixels>) -> bool {
	(f32::from(OpenField.origin.x) - f32::from(NowField.origin.x)).abs() > 1.0
		|| (f32::from(OpenField.origin.y) - f32::from(NowField.origin.y)).abs() > 1.0
		|| (f32::from(OpenField.size.width) - f32::from(NowField.size.width)).abs() > 1.0
		|| (f32::from(OpenField.size.height) - f32::from(NowField.size.height)).abs() > 1.0
		|| (f32::from(OpenOrigin.x) - f32::from(NowOrigin.x)).abs() > 1.0
		|| (f32::from(OpenOrigin.y) - f32::from(NowOrigin.y)).abs() > 1.0
}

fn popup_moved_for(Key: &SharedString, Owner: AnyWindowHandle, Field: Bounds<Pixels>, OwnerOrigin: Point<Pixels>, Cx: &App) -> bool {
	Cx.try_global::<Host>().and_then(|H| H.open.as_ref()).is_some_and(|P| {
		P.owner == Owner && P.key == *Key && anchor_moved(P.field, Field, P.owner_origin, OwnerOrigin)
	})
}

pub fn select_box(Id: impl Into<SharedString>, P: &Palette, Label: impl Into<SharedString>, Choices: impl Fn(&App) -> Vec<Choice> + 'static) -> AnyElement {
	select_box_h(Id, P, Label, 32., Choices)
}

pub fn select_box_h(Id: impl Into<SharedString>, P: &Palette, Label: impl Into<SharedString>, Height: f32, Choices: impl Fn(&App) -> Vec<Choice> + 'static) -> AnyElement {
	field(Id, P, Label, Height, false, Choices)
}

pub fn select_box_fill(Id: impl Into<SharedString>, P: &Palette, Label: impl Into<SharedString>, Height: f32, Choices: impl Fn(&App) -> Vec<Choice> + 'static) -> AnyElement {
	field(Id, P, Label, Height, true, Choices)
}

pub const MIN_W: f32 = 180.0;

fn field(Id: impl Into<SharedString>, P: &Palette, Label: impl Into<SharedString>, Height: f32, Fill: bool, Choices: impl Fn(&App) -> Vec<Choice> + 'static) -> AnyElement {

	let Key: SharedString = Id.into();
	let Bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
	let Seen = Bounds.clone();
	let Base = h_flex().id(ElementId::Name(Key.clone())).relative().h(px(Height)).gap_2().items_center().text_sm().cursor_pointer()
		.tab_index(0);
	let Base = if Fill { Base.w_full().min_w_0() } else { Base.min_w(px(MIN_W)).max_w(px(320.0f32)) };
	let (field, Chevron) = if P.liquid {
		let Dark = P.dark;
		(
			Base.px(px(14.)).rounded(px(Height / 2.)).bg(liquid::dropdown_fill(Dark, false)).hover(move |S| S.bg(liquid::dropdown_fill(Dark, true))),
			L::ChevronDown,
		)
	} else {
		(Base.px_3().rounded(theme::RADIUS_SM).bg(P.hover).border_1().border_color(P.border).hover(|S| S.border_color(P.text_tertiary)), L::ChevronsUpDown)
	};
	let KeySeen = Key.clone();
	field
		.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Label.into()))
		.child(Icon::new(Chevron).size(icon::SM).text_color(P.text_secondary))
		.child(
			canvas(
				move |B, Window, Cx| {
					Seen.set(B);
					if popup_moved_for(&KeySeen, Window.window_handle(), B, Window.bounds().origin, Cx) {
						close_open(Cx);
					}
				},
				|_, _, _, _| {},
			)
			.absolute()
			.top_0()
			.left_0()
			.size_full(),
		)
		.on_click(move |_, Window, Cx| {
			let Key = Key.clone();
			let JustClosed = Cx
				.try_global::<Host>()
				.and_then(|H| H.closed.clone())
				.is_some_and(|(K, At)| K == Key && At.elapsed() < Duration::from_millis(250));
			if !JustClosed {
				open(Key, Bounds.get(), Choices(Cx), Window, Cx);
			}
		})
		.into_any_element()

}

fn fold(S: &str) -> String {
	S.chars()
		.flat_map(|C| C.to_lowercase())
		.map(|C| match C {
			'ı' | 'í' | 'ì' | 'î' | 'ï' => 'i',
			'ç' | 'ć' | 'č' => 'c',
			'ğ' => 'g',
			'ö' | 'ó' | 'ò' | 'ô' | 'õ' | 'ø' => 'o',
			'ş' | 'ś' | 'š' => 's',
			'ü' | 'ú' | 'ù' | 'û' => 'u',
			'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
			'é' | 'è' | 'ê' | 'ë' => 'e',
			'ñ' | 'ń' => 'n',
			'ž' | 'ź' | 'ż' => 'z',
			Other => Other,
		})
		.filter(|C| *C != '\u{307}')
		.collect()
}

fn filter(Labels: &[SharedString], Query: &str) -> Vec<usize> {

	let Q = fold(Query.trim());
	if Q.is_empty() {
		return (0..Labels.len()).collect();
	}
	let (mut Starts, mut Contains) = (Vec::new(), Vec::new());
	for (I, L) in Labels.iter().enumerate() {
		let F = fold(L);
		if F.starts_with(&Q) {
			Starts.push(I);
		} else if F.contains(&Q) {
			Contains.push(I);
		}
	}
	Starts.extend(Contains);
	Starts

}

fn first_enabled_index(Shown: &[usize], Choices: &[Choice]) -> usize {
	Shown.iter().position(|&Ix| !Choices[Ix].disabled).unwrap_or(0)
}

fn initial_hl(Shown: &[usize], Choices: &[Choice]) -> usize {
	Shown.iter().position(|&Ix| Choices[Ix].selected && !Choices[Ix].disabled).unwrap_or_else(|| first_enabled_index(Shown, Choices))
}

fn next_enabled(Shown: &[usize], Choices: &[Choice], From: usize, Dir: isize) -> Option<usize> {

	let N = Shown.len();
	if N == 0 || Dir == 0 {
		return None;
	}
	let Step = if Dir > 0 { 1 } else { N - 1 };
	let mut Pos = From.min(N - 1);
	for _ in 0..N {
		Pos = (Pos + Step) % N;
		if !Choices[Shown[Pos]].disabled {
			return Some(Pos);
		}
	}
	None

}

fn nearest_enabled(Shown: &[usize], Choices: &[Choice], Target: usize, Forward: bool) -> Option<usize> {

	let N = Shown.len();
	if N == 0 {
		return None;
	}
	let Target = Target.min(N - 1);
	if Forward {
		(Target..N).chain((0..Target).rev()).find(|&Pos| !Choices[Shown[Pos]].disabled)
	} else {
		(0..=Target).rev().chain((Target + 1)..N).find(|&Pos| !Choices[Shown[Pos]].disabled)
	}

}

fn label_width(Label: &str, Badge: Option<&str>) -> f32 {

	let Extra = Badge.map_or(0., |S| {
		let Padding = (space::SM.0 + 2. * space::BADGE_X.0) * 16.;
		let Caption = typography::CAPTION.size.0 / typography::BODY.size.0;
		Padding + 7.4 * Caption * S.chars().count() as f32
	});
	7.4 * Label.chars().count() as f32 + Extra

}

fn open(Key: SharedString, Field: Bounds<Pixels>, Choices: Vec<Choice>, Window: &mut Window, Cx: &mut App) {

	if Choices.is_empty() {
		return;
	}
	close_open(Cx);
	let search = Choices.len() > SEARCH_FROM;
	let Palette = Palette::for_window(Window);
	let Surface = theme::popup(Cx, Palette.liquid, false);
	let Liquid = Surface.glass();
	let M = liquid::metrics(Liquid);
	let Longest = Choices.iter().map(|C| {
		let Badge = (C.featured.is_some() && !C.disabled).then(|| t!("Yerleşik"));
		label_width(&C.label, Badge)
	}).fold(0., f32::max);
	let Column = liquid::has_tick_column(Liquid, Choices.iter().any(|C| C.selected));
	let Fw = f32::from(Field.size.width);
	let Scale = crate::settings::text_scale();
	let W = ((Longest + 64.) * Scale + if Column { liquid::TICK_COL } else { 0. }).clamp(Fw.max(180.), Fw.max(440. * Scale));
	let ListH = (Choices.len() as f32 * M.row_h).min(320.0f32);
	let H = ListH + 2. * M.pad_y + if search { search_h() } else { 0. };

	let Win = Window.bounds();
	let Area = Window.display(Cx).map(|D| D.bounds()).unwrap_or(Win);
	let (Ax, Ay) = (f32::from(Area.origin.x), f32::from(Area.origin.y));
	let (Right, Bottom) = (Ax + f32::from(Area.size.width), Ay + f32::from(Area.size.height));
	let Fx = f32::from(Win.origin.x + Field.origin.x);
	let Ftop = f32::from(Win.origin.y + Field.origin.y);
	let Fbottom = Ftop + f32::from(Field.size.height);
	let X = Fx.clamp(Ax + 8.0f32, (Right - 8.0f32 - W).max(Ax + 8.0f32));
	let Y = if Fbottom + 4. + H <= Bottom - 8.0f32 { Fbottom + 4. } else { (Ftop - 4. - H).max(Ay + 8.0f32) };

	let Dark = Palette.dark;
	let Main = Window.window_handle();
	if crate::fluent_menu::in_window_menus() {
		let (Ww, Wh) = (f32::from(Win.size.width), f32::from(Win.size.height));
		let (Fx, Ftop) = (f32::from(Field.origin.x), f32::from(Field.origin.y));
		let Fbottom = Ftop + f32::from(Field.size.height);
		let X = Fx.clamp(8.0f32, (Ww - 8.0f32 - W).max(8.0f32));
		let Y = if Fbottom + 4. + H <= Wh - 8.0f32 { Fbottom + 4. } else { (Ftop - 4. - H).max(8.0f32) };
		let Restore = Window.focused(Cx);
		let View = Cx.new(|Cx| SelectView::new(Key.clone(), Choices, search, Main, Popup::Card, Dark, true, Window, Cx));
		Cx.default_global::<Host>().open = Some(OpenPopup {
			window: Main,
			owner: Main,
			key: Key,
			field: Field,
			owner_origin: Win.origin,
			in_window: Some((View, Bounds::new(point(px(X), px(Y)), size(px(W), px(H))))),
			restore: Restore,
		});
		Window.refresh();
		return;
	}
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(X), px(Y)), size(px(W), px(H))))),
		display_id: crate::theme::popup_display(Window, Cx),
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
	let KeyOpen = Key.clone();
	gpui_platform_windows::KEEP_ACTIVE_LOOK.store(true, std::sync::atomic::Ordering::Relaxed);
	let opened = Cx.open_window_sync(Opts, move |W, Cx| {
		let Hwnd = theme::style_popup(W, Cx, Dark, Liquid);
		crate::glass::keep_out_of_capture(Hwnd);
		Cx.new(|Cx| SelectView::new(KeyOpen, Choices, search, Main, Surface, Dark, false, W, Cx))
	});
	match opened {
		Ok(H) => {
			Cx.default_global::<Host>().open = Some(OpenPopup {
				window: H.into(),
				owner: Main,
				key: Key,
				field: Field,
				owner_origin: Win.origin,
				in_window: None,
				restore: None,
			});
		}
		Err(E) => {
			gpui_platform_windows::KEEP_ACTIVE_LOOK.store(false, std::sync::atomic::Ordering::Relaxed);
			log::warn!("select popup: {E:#}");
		}
	}

}

pub(crate) fn close_open_for(Owner: AnyWindowHandle, Cx: &mut App) {
	if Cx.try_global::<Host>().and_then(|H| H.open.as_ref()).is_some_and(|P| P.owner == Owner) {
		close_open(Cx);
	}
}

pub fn overlay(Window: &Window, Cx: &App) -> Option<AnyElement> {

	let P = Cx.try_global::<Host>()?.open.as_ref()?;
	if P.owner != Window.window_handle() {
		return None;
	}
	let (View, B) = P.in_window.clone()?;
	let Close = View.clone();
	Some(
		div()
			.id("select-veil")
			.absolute()
			.top_0()
			.left_0()
			.size_full()
			.occlude()
			.on_mouse_down(MouseButton::Left, move |_, _, Cx| {
				Close.update(Cx, |V, Cx| V.dismiss(Cx));
				Cx.stop_propagation();
			})
			.child(
				div()
					.absolute()
					.left(px(f32::from(B.origin.x)))
					.top(px(f32::from(B.origin.y)))
					.w(px(f32::from(B.size.width)))
					.h(px(f32::from(B.size.height)))
					.rounded(px(8.))
					.overflow_hidden()
					.occlude()
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.child(View),
			)
			.into_any_element(),
	)

}

fn close_open(Cx: &mut App) {

	let Some(P) = Cx.default_global::<Host>().open.take() else { return };
	if P.in_window.is_some() {
		let (Owner, Restore) = (P.owner, P.restore);
		Cx.defer(move |Cx| {
			let _ = Owner.update(Cx, |_, Window, Cx| {
				if let Some(F) = Restore {
					Window.focus(&F, Cx);
				}
				Window.refresh();
			});
		});
		return;
	}
	let W = P.window;
	gpui_platform_windows::KEEP_ACTIVE_LOOK.store(false, std::sync::atomic::Ordering::Relaxed);
	Cx.defer(move |Cx| {
		let _ = W.update(Cx, |_, Window, _| Window.remove_window());
	});

}

struct SelectView {
	key: SharedString,
	choices: Rc<Vec<Choice>>,
	labels: Vec<SharedString>,
	shown: Vec<usize>,
	hl: usize,
	search: Option<Entity<InputState>>,
	focus: FocusHandle,
	scroll: ScrollHandle,
	main: AnyWindowHandle,
	done: bool,
	surface: Popup,
	glass: Option<PopupGlass>,
	glide: Glide,
	_watch: Option<Task<()>>,
	_subs: Vec<Subscription>,
}

impl SelectView {
	#[allow(clippy::too_many_arguments)]
	fn new(Key: SharedString, Choices: Vec<Choice>, search: bool, Main: AnyWindowHandle, Surface: Popup, Dark: bool, InWindow: bool, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Labels: Vec<SharedString> = Choices.iter().map(|C| C.label.clone()).collect();
		let Shown: Vec<usize> = (0..Choices.len()).collect();
		let Hl = initial_hl(&Shown, &Choices);
		let Focus = Cx.focus_handle();
		if !InWindow {
			Window.set_rem_size(px(crate::settings::text_rem()));
		}
		let mut Subs = Vec::new();
		if !InWindow {
			Subs.push(crate::fluent_menu::observe_lost(Window, Cx, |This: &mut Self, Window, Cx| {
				let Wid = Window.window_handle().window_id();
				if crate::fluent_menu::is_open_for(Wid, Cx) {
					let Weak = Cx.entity().downgrade();
					crate::fluent_menu::on_dismiss_for(
						Wid,
						move |Cx| {
							let _ = Weak.update(Cx, |This, Cx| This.dismiss(Cx));
						},
						Cx,
					);
					return;
				}
				This.dismiss(Cx);
			}));
		}
		let search = search.then(|| {
			let Input = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Ara")));
			Subs.push(Cx.subscribe_in(&Input, Window, |This: &mut Self, Input, Ev: &InputEvent, _, Cx| {
				if let InputEvent::Change = Ev {
					let Q = Input.read(Cx).value().to_string();
					This.shown = filter(&This.labels, &Q);
					This.hl = first_enabled_index(&This.shown, &This.choices);
					This.scroll.scroll_to_item(This.item_ix(This.hl));
					let M = liquid::metrics(This.surface.glass());
					This.glide.jump(liquid::highlight_top(This.hl as f32 * M.row_h, &M));
					Cx.notify();
				}
			}));
			Input
		});
		match &search {
			Some(Input) => Input.update(Cx, |S, Cx| S.focus(Window, Cx)),
			None => Window.focus(&Focus, Cx),
		}
		let Scroll = ScrollHandle::new();
		let IsLiquid = Surface.glass();
		let HasCapsule = IsLiquid && Shown.get(Hl).is_some_and(|&Ix| !Choices[Ix].disabled);
		Scroll.scroll_to_item(Hl + usize::from(HasCapsule));
		let M = liquid::metrics(IsLiquid);
		let Glide = Glide::at(liquid::highlight_top(Hl as f32 * M.row_h, &M));
		let Glass = (IsLiquid && !InWindow).then(|| PopupGlass::start(crate::look::window::hwnd_of(Window), Dark));
		let Watch = Glass.is_some().then(|| glass_watch::watch(Cx, |This: &mut Self| This.glass.as_mut()));
		Self {
			key: Key,
			shown: Shown,
			choices: Rc::new(Choices),
			labels: Labels,
			hl: Hl,
			search,
			focus: Focus,
			scroll: Scroll,
			main: Main,
			done: false,
			surface: Surface,
			glass: Glass,
			glide: Glide,
			_watch: Watch,
			_subs: Subs,
		}

	}

	fn has_capsule(&self) -> bool {
		self.surface.glass() && self.shown.get(self.hl).is_some_and(|&Ix| !self.choices[Ix].disabled)
	}

	fn item_ix(&self, Pos: usize) -> usize {
		Pos + usize::from(self.has_capsule())
	}

	fn dismiss(&mut self, Cx: &mut Context<Self>) {

		if self.done {
			return;
		}
		self.done = true;
		Cx.default_global::<Host>().closed = Some((self.key.clone(), Instant::now()));
		close_open(Cx);

	}

	fn pick(&mut self, Pos: usize, Cx: &mut Context<Self>) {

		let Some(&Ix) = self.shown.get(Pos) else { return };
		if self.choices[Ix].disabled {
			return;
		}
		let Run = self.choices[Ix].run.clone();
		let Main = self.main;
		self.dismiss(Cx);
		Cx.defer(move |Cx| {
			let _ = Main.update(Cx, |_, Window, Cx| {
				Window.activate_window();
				Run(Window, Cx);
				Window.refresh();
			});
		});

	}

	fn move_hl(&mut self, To: usize, Cx: &mut Context<Self>) {

		if self.shown.is_empty() {
			return;
		}
		self.hl = To.min(self.shown.len() - 1);
		let Ix = self.item_ix(self.hl);
		if self.surface.glass() {
			let (View, Row) = (self.scroll.bounds(), self.scroll.bounds_for_item(Ix));
			let InView = Row.is_some_and(|R| liquid::row_in_view(f32::from(View.top()), f32::from(View.bottom()), f32::from(R.top()), f32::from(R.bottom())));
			if !InView {
				let M = liquid::metrics(true);
				self.glide.jump(liquid::highlight_top(self.hl as f32 * M.row_h, &M));
			}
		}
		self.scroll.scroll_to_item(Ix);
		Cx.notify();

	}

	fn on_key(&mut self, Ev: &KeyDownEvent, Cx: &mut Context<Self>) {

		let N = self.shown.len();
		match Ev.keystroke.key.as_str() {
			"escape" => self.dismiss(Cx),
			"enter" => self.pick(self.hl, Cx),
			"down" => {
				if let Some(To) = next_enabled(&self.shown, &self.choices, self.hl, 1) {
					self.move_hl(To, Cx);
				}
			}
			"up" => {
				if let Some(To) = next_enabled(&self.shown, &self.choices, self.hl, -1) {
					self.move_hl(To, Cx);
				}
			}
			"pagedown" => {
				if let Some(To) = nearest_enabled(&self.shown, &self.choices, self.hl.saturating_add(8usize), true) {
					self.move_hl(To, Cx);
				}
			}
			"pageup" => {
				if let Some(To) = nearest_enabled(&self.shown, &self.choices, self.hl.saturating_sub(8usize), false) {
					self.move_hl(To, Cx);
				}
			}
			"home" if self.search.is_none() => {
				if let Some(To) = nearest_enabled(&self.shown, &self.choices, 0, true) {
					self.move_hl(To, Cx);
				}
			}
			"end" if self.search.is_none() => {
				if let Some(To) = nearest_enabled(&self.shown, &self.choices, N.saturating_sub(1), false) {
					self.move_hl(To, Cx);
				}
			}
			_ => return,
		}
		Cx.stop_propagation();

	}
}

impl Render for SelectView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Liquid = self.surface.glass();
		let M = liquid::metrics(Liquid);
		let mut List = v_flex().id("select-list").relative().flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll);
		if self.shown.is_empty() {
			List = List.child(div().h(px(M.row_h)).flex().items_center().justify_center().text_sm().text_color(P.text_secondary).child(t!("Eşleşen öğe yok")));
		}
		let Column = liquid::has_tick_column(Liquid, self.choices.iter().any(|C| C.selected));
		if self.has_capsule() {
			let (Now, Animate) = (Instant::now(), crate::settings::animations());
			let Top = liquid::highlight_top(self.hl.min(self.shown.len() - 1) as f32 * M.row_h, &M);
			let Y = self.glide.aim(Top, Now, Animate);
			if self.glide.running(Now, Animate) {
				Window.request_animation_frame();
			}
			List = List.child(liquid::highlight_capsule(Y, &M, P.dark, None));
		}
		for (Pos, &Ix) in self.shown.iter().enumerate() {
			let C = &self.choices[Ix];
			let Disabled = C.disabled;
			let Row = h_flex()
				.id(("opt", Ix))
				.flex_shrink_0()
				.h(px(M.row_h))
				.gap_2()
				.items_center()
				.text_sm()
				.when(!Disabled, |D| {
					D.on_hover(Cx.listener(move |This, On: &bool, _, Cx| {
						if *On && This.hl != Pos {
							This.hl = Pos;
							Cx.notify();
						}
					}))
					.on_click(Cx.listener(move |This, _, _, Cx| This.pick(Pos, Cx)))
				});
			let Label = div()
				.min_w_0()
				.overflow_hidden()
				.text_ellipsis()
				.whitespace_nowrap()
				.when(Disabled, |D| D.text_color(P.text_tertiary))
				.child(C.label.clone());
			let Label = match &C.featured {
				Some(Face) if !Disabled => h_flex()
					.flex_1()
					.min_w_0()
					.gap(space::SM)
					.child(typography::LABEL.apply(Label).font_family(Face.clone()).text_color(P.accent))
					.child(
						typography::CAPTION.apply(div())
							.flex_shrink_0()
							.px(space::BADGE_X)
							.rounded(radius::PILL)
							.bg(P.accent.opacity(0.14))
							.text_color(P.accent)
							.child(crate::t!("Yerleşik")),
					)
					.into_any_element(),
				_ => Label.flex_1().into_any_element(),
			};
			List = List.child(if Liquid {
				Row.px_3()
					.children(liquid::tick_cell(liquid::tick_slot(Column, C.selected), if Disabled { P.text_tertiary } else { P.text }))
					.child(Label)
			} else {
				Row.px_3()
					.rounded(px(4.))
					.when(!Disabled && Pos == self.hl, |D| D.bg(P.hover))
					.when(!Disabled, |D| D.active(|S| S.bg(P.pressed)))
					.child(Label)
					.child(
						div()
							.w(px(icon_px()))
							.flex_shrink_0()
							.when(C.selected, |D| D.child(Icon::new(L::Check).size(px(icon_px())).text_color(if Disabled { P.text_tertiary } else { P.accent }))),
					)
			});
		}
		v_flex()
			.size_full()
			.px(px(M.pad_x))
			.py(px(M.pad_y))
			.bg(P.popup_fill(self.surface, self.glass.as_ref()))
			.font_family(Cx.global::<fw_ui::Theme>().font_family.clone())
			.text_color(P.text)
			.track_focus(&self.focus)
			.capture_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| This.on_key(Ev, Cx)))
			.children(self.search.as_ref().map(|Input| {
				div()
					.flex_shrink_0()
					.h(px(search_h() - M.pad_y))
					.mb(px(M.pad_y))
					.child(crate::text_menu::input(Input).prefix(Icon::new(L::Search).size(px((14. * crate::settings::text_scale()).round())).text_color(P.text_secondary)))
			}))
			.child(List)

	}
}

#[cfg(test)]
mod tests {
	use super::{Choice, anchor_moved, filter, first_enabled_index, fold, initial_hl, nearest_enabled, next_enabled};
	use gpui::SharedString;

	#[test]
	fn featured_label_has_room_for_its_badge() {

		let Name = "Inal Sans (önerilen)";
		assert!(super::label_width(Name, Some("Yerleşik")) > super::label_width(Name, None) + super::label_width("Yerleşik", None));
		assert_eq!(super::label_width("İ", None), super::label_width("I", None));

	}

	#[test]
	fn search_ignores_case_and_turkish_letters() {

		assert_eq!(fold("İngilizce"), "ingilizce");
		assert_eq!(fold("Türkçe"), "turkce");
		assert_eq!(fold("Français"), "francais");
		let Labels: Vec<SharedString> = ["English", "Türkçe", "Deutsch", "Português (Brasil)"].into_iter().map(Into::into).collect();
		assert_eq!(filter(&Labels, "tur"), vec![1]);
		assert_eq!(filter(&Labels, "SC"), vec![2]);
		assert_eq!(filter(&Labels, "p"), vec![3]);
		assert_eq!(filter(&Labels, ""), vec![0, 1, 2, 3]);
		assert_eq!(filter(&Labels, "e"), vec![0, 1, 2, 3]);

	}

	#[test]
	fn disabled_choices_are_skipped_by_initial_highlight_and_navigation() {

		let choice = |Label: &'static str, Selected: bool, Disabled: bool| Choice::new(Label, Selected, |_, _| {}).disabled(Disabled);
		assert!(!Choice::new("Enabled", false, |_, _| {}).disabled);

		let Choices = vec![
			choice("Off", false, true),
			choice("MergeBar", false, false),
			choice("Blur", true, false),
			choice("Solid", false, false),
		];
		let Shown = vec![0, 1, 2, 3];

		assert_eq!(first_enabled_index(&Shown, &Choices), 1);
		assert_eq!(initial_hl(&Shown, &Choices), 2);

		let DisabledSelected = vec![
			choice("Off", true, true),
			choice("MergeBar", false, false),
			choice("Blur", false, false),
			choice("Solid", false, false),
		];
		assert_eq!(initial_hl(&Shown, &DisabledSelected), 1);

		assert_eq!(next_enabled(&Shown, &Choices, 1, 1), Some(2));
		assert_eq!(next_enabled(&Shown, &Choices, 3, 1), Some(1));
		assert_eq!(next_enabled(&Shown, &Choices, 1, -1), Some(3));
		assert_eq!(next_enabled(&Shown, &Choices, 2, -1), Some(1));

		assert_eq!(nearest_enabled(&Shown, &Choices, 0, true), Some(1));
		assert_eq!(nearest_enabled(&Shown, &Choices, 3, false), Some(3));
		let DisabledEdges = vec![
			choice("Off", false, true),
			choice("MergeBar", false, false),
			choice("Blur", false, false),
			choice("Solid", false, true),
		];
		assert_eq!(nearest_enabled(&Shown, &DisabledEdges, 0, true), Some(1));
		assert_eq!(nearest_enabled(&Shown, &DisabledEdges, 0, false), Some(1));
		assert_eq!(nearest_enabled(&Shown, &DisabledEdges, 3, false), Some(2));
		assert_eq!(nearest_enabled(&Shown, &DisabledEdges, 9, true), Some(2));

		let AllDisabled = vec![choice("Off", true, true), choice("Solid", false, true)];
		let Two = vec![0, 1];
		assert_eq!(first_enabled_index(&Two, &AllDisabled), 0);
		assert_eq!(initial_hl(&Two, &AllDisabled), 0);
		assert_eq!(next_enabled(&Two, &AllDisabled, 0, 1), None);
		assert_eq!(next_enabled(&Two, &AllDisabled, 0, -1), None);
		assert_eq!(nearest_enabled(&Two, &AllDisabled, 0, true), None);
		assert_eq!(nearest_enabled(&Two, &AllDisabled, 1, false), None);
		assert_eq!(first_enabled_index(&[], &Choices), 0);
		assert_eq!(initial_hl(&[], &Choices), 0);
		assert_eq!(next_enabled(&[], &Choices, 0, 1), None);
		assert_eq!(nearest_enabled(&[], &Choices, 0, true), None);

	}

	#[test]
	fn anchor_moved_ignores_subpixel_jitter_and_catches_scroll_or_move() {

		use gpui::{Bounds, point, px, size};
		let Field = Bounds::new(point(px(600.), px(220.)), size(px(180.), px(32.)));
		let Origin = point(px(100.), px(80.));
		assert!(!anchor_moved(Field, Field, Origin, Origin));
		assert!(!anchor_moved(
			Field,
			Bounds::new(point(px(600.5), px(220.75)), size(px(180.5), px(32.25))),
			Origin,
			point(px(100.5), px(80.5)),
		));
		assert!(anchor_moved(
			Field,
			Bounds::new(point(px(600.), px(160.)), size(px(180.), px(32.))),
			Origin,
			Origin,
		));
		assert!(anchor_moved(
			Field,
			Bounds::new(point(px(600.), px(220.)), size(px(220.), px(32.))),
			Origin,
			Origin,
		));
		assert!(anchor_moved(Field, Field, Origin, point(px(140.), px(80.))));

	}
}
