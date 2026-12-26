use std::cell::Cell;
use std::rc::Rc;

use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::hyperisland::{self as rules, Activity, Form, TransferState};

use super::super::panel_parts::Look;
use super::Event;
use crate::glass_watch::{self, PopupGlass};
use crate::t;

pub struct HyperView {
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	focus: FocusHandle,
	pending_click: Option<Task<()>>,
	_activation: Option<Subscription>,
	sent: Option<[f32; 4]>,
	cover: Option<(u64, std::sync::Arc<RenderImage>)>,
	last_music: Option<(Activity, Option<std::sync::Arc<RenderImage>>)>,
	swap: Option<TrackSwap>,
	app_icon: Option<(u64, std::sync::Arc<RenderImage>)>,
	replaced: Vec<std::sync::Arc<RenderImage>>,
	ticker: Option<Task<()>>,
	scrub: Option<f32>,
	bar: Rc<Cell<Bounds<Pixels>>>,
}

struct TrackSwap {
	old: Activity,
	old_cover: Option<std::sync::Arc<RenderImage>>,
	started: std::time::Instant,
}

const BAR_W: f32 = rules::EXPANDED_W - 2.0 * (18.0f32 + 48.0f32 + 8.0f32);

fn bar_fraction(X: f32, Left: f32, Width: f32) -> f32 {
	if Width <= 0.0 { 0.0 } else { ((X - Left) / Width).clamp(0.0, 1.0) }
}

fn is_new_track(Prev: &Activity, Next: &Activity) -> bool {
	match (Prev, Next) {
		(Activity::Music { title: A, artist: B, .. }, Activity::Music { title: C, artist: D, .. }) => A != C || B != D,
		_ => false,
	}
}

fn swap_at(t: f32) -> (f32, f32) {

	let t = t.clamp(0.0, 1.0);
	let (Moved, Speed) = if t < 0.5 { (4.0 * t * t * t, 12.0 * t * t) } else { (1.0 - (2.0 - 2.0 * t).powi(3) / 2.0, 3.0 * (2.0 - 2.0 * t).powi(2)) };
	(Moved, Speed / 3.0)

}

fn capsule_background(Fill: Hsla, GlassTint: Hsla, Solid: bool) -> Hsla {
	if Solid { Fill } else { GlassTint }
}

impl HyperView {
	pub fn new(Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Activation = Cx.observe_window_activation(Window, |_, Window, Cx| {
			if !Window.is_window_active() && super::model(Cx).is_some_and(|M| M.form() == Form::Expanded) {
				Cx.defer(|Cx| super::apply(Event::Collapse, Cx));
			}
		});
		HyperView {
			hwnd: crate::look::window::hwnd_of(Window),
			popup: None,
			_watch: None,
			shown: false,
			focus: Cx.focus_handle(),
			pending_click: None,
			_activation: Some(Activation),
			sent: None,
			cover: None,
			last_music: None,
			swap: None,
			app_icon: None,
			replaced: Vec::new(),
			ticker: None,
			scrub: None,
			bar: Rc::default(),
		}

	}

	fn app_icon_of(&mut self, Aumid: &str) -> Option<std::sync::Arc<RenderImage>> {

		let Art = super::sources::app_icon(Aumid)?;
		if self.app_icon.as_ref().map(|C| C.0) != Some(Art.id) {
			let Old = std::mem::replace(&mut self.app_icon, super::super::control_centre::art_image(&Art).map(|I| (Art.id, I)));
			self.replaced.extend(Old.map(|(_, I)| I));
		}
		self.app_icon.as_ref().map(|C| C.1.clone())

	}

	fn tick(&mut self, Wanted: bool, Cx: &mut Context<Self>) {
		if !Wanted {
			self.ticker = None;
		} else if self.ticker.is_none() {
			self.ticker = Some(Cx.spawn(async move |This, Cx| {
				loop {
					Cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
					if This.update(Cx, |_, Cx| Cx.notify()).is_err() {
						break;
					}
				}
			}));
		}
	}

	fn scrub_to(&mut self, X: Pixels, Cx: &mut Context<Self>) {

		let B = self.bar.get();
		self.scrub = Some(bar_fraction(f32::from(X), f32::from(B.origin.x), f32::from(B.size.width)));
		Cx.notify();

	}

	fn scrub_end(&mut self, Cx: &mut Context<Self>) {

		let Some(At) = self.scrub.take() else { return };
		if let Some(t) = super::sources::player().and_then(|P| P.timeline) {
			let Ms = (t.duration_ms as f64 * f64::from(At)) as u64;
			super::seek(Ms, Cx);
			super::sources::sought(Ms);
		}
		Cx.notify();

	}

	pub fn hwnd(&self) -> isize {
		self.hwnd
	}

	pub fn on_shown(&mut self, Dark: bool, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.sent = None;
		if self.popup.is_none() {
			let (Shape, Radius) = super::capsule_now(Cx).map_or(([0.0, 0.0, 1.0, 1.0], 0.5), |(R, _, S)| ([R[0] * S, R[1] * S, R[2] * S, R[3] * S], R[3] * S / 2.0));
			self.popup = Some(PopupGlass::start_dock_panel_shaped(self.hwnd, Dark, Shape, Radius));
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.popup.as_mut()));
		}
		Cx.notify();

	}

	fn follow(&mut self, Shape: [f32; 4], Radius: f32, Dark: bool, Cx: &mut Context<Self>) {

		if self.sent == Some(Shape) {
			return;
		}
		self.sent = Some(Shape);
		let Hwnd = self.hwnd;
		let Radius = Radius.max(0.0);
		Cx.spawn(async move |_, _| {
			fw_win::glass::set_options(Hwnd, fw_win::glass::GlassOptions { dark: Dark, radius_px: Some(Radius), cut_corners: true, shape: Some(Shape), shadow: None, notch_ear: None });
			let mut Rc = windows::Win32::Foundation::RECT::default();
			let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(windows::Win32::Foundation::HWND(Hwnd as *mut _), &mut Rc) };
			fw_win::dock::hit::set_region(Hwnd, &fw_win::dock::hit::parts(Shape, Radius, &[], Rc.right - Rc.left, Rc.bottom - Rc.top));
		})
		.detach();

	}

	fn cover_of(&mut self, A: &Activity) -> Option<std::sync::Arc<RenderImage>> {

		let Activity::Music { title: Title, .. } = A else { return None };
		let Art = super::sources::cover_for(Title)?;
		if self.cover.as_ref().map(|C| C.0) != Some(Art.id) {
			let Old = std::mem::replace(&mut self.cover, super::super::control_centre::art_image(&Art).map(|I| (Art.id, I)));
			self.replaced.extend(Old.map(|(_, I)| I));
		}
		self.cover.as_ref().map(|C| C.1.clone())

	}

	fn release_replaced(&mut self, Cx: &mut Context<Self>) {
		super::super::tray_strip::retire(take_unheld(&mut self.replaced), Cx);
	}

	fn note_track(&mut self, A: &Activity, Cover: Option<std::sync::Arc<RenderImage>>) {

		if !matches!(A, Activity::Music { .. }) {
			self.last_music = None;
			self.swap = None;
			return;
		}
		if let Some((Prev, PrevCover)) = self.last_music.take()
			&& is_new_track(&Prev, A)
			&& fw_win::sysparams::client_area_animation()
		{
			self.swap = Some(TrackSwap { old: Prev, old_cover: PrevCover, started: std::time::Instant::now() });
		}
		self.last_music = Some((A.clone(), Cover));

	}

	pub fn on_hidden(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.last_music = None;
		self.swap = None;
		self.release_replaced(Cx);
		self.ticker = None;
		self.scrub = None;
		self.shown = false;
		self.popup = None;
		self._watch = None;
		Cx.notify();

	}
}

fn icon_of(A: &Activity) -> L {

	use rules::notice::Icon as NoticeIcon;
	match A {
		Activity::Volume { muted: true, .. } => L::VolumeX,
		Activity::Volume { level: Level, .. } if *Level < 0.5 => L::Volume,
		Activity::Volume { .. } => L::Volume2,
		Activity::Brightness { .. } => L::Sun,
		Activity::Headset { .. } => L::Headphones,
		Activity::Power { plugged: true, .. } => L::BatteryCharging,
		Activity::Power { .. } => L::BatteryLow,
		Activity::Language { .. } => L::Keyboard,
		Activity::SafeToRemove { .. } => L::Usb,
		Activity::Music { .. } => L::Music,
		Activity::Transfer { state: TransferState::Running, .. } => L::Copy,
		Activity::Transfer { state: TransferState::Done, .. } => L::CircleCheck,
		Activity::Transfer { state: TransferState::Failed(_), .. } => L::CircleAlert,
		Activity::LockKey { on: true, .. } => L::Lock,
		Activity::LockKey { .. } => L::LockOpen,
		Activity::AddOn(N) => match N.icon {
			NoticeIcon::Check => L::CircleCheck,
			NoticeIcon::Copy => L::Copy,
			NoticeIcon::Image => L::Image,
			NoticeIcon::Video => L::Video,
			NoticeIcon::Download => L::Download,
			NoticeIcon::Info => L::Info,
			NoticeIcon::Warning => L::TriangleAlert,
			NoticeIcon::Error => L::CircleX,
		},
	}

}

fn words_of(A: &Activity) -> (String, Option<String>, Option<f32>) {

	let Pct = |V: f32| format!("{}%", (V.clamp(0.0, 1.0) * 100.0).round() as i32);
	match A {
		Activity::Volume { muted: true, .. } => (t!("Sessiz").to_string(), None, Some(0.0)),
		Activity::Volume { level: Level, .. } => (Pct(*Level), None, Some(*Level)),
		Activity::Brightness { level: Level } => (Pct(*Level), None, Some(*Level)),
		Activity::Headset { name: Name, battery: Battery } => (Name.clone(), Battery.map(|B| format!("{B}%")), None),
		Activity::Power { plugged: true, percent: Percent, .. } => (t!("Şarj oluyor").to_string(), Percent.map(|P| format!("{P}%")), None),
		Activity::Power { low: true, percent: Percent, .. } => (t!("Pil azaldı").to_string(), Percent.map(|P| format!("{P}%")), None),
		Activity::Power { percent: Percent, .. } => (t!("Pilde").to_string(), Percent.map(|P| format!("{P}%")), None),
		Activity::Language { code: Code } => (Code.clone(), None, None),
		Activity::SafeToRemove { letter: Letter, label: Label } => (t!("Çıkarılabilir").to_string(), Some(format!("{Label} ({Letter}:)")), None),
		Activity::Music { title: Title, artist: Artist, .. } => (Title.clone(), (!Artist.is_empty()).then(|| Artist.clone()), None),
		Activity::Transfer { state: TransferState::Running, fraction: Some(F), .. } => (Pct(*F), None, Some(*F)),
		Activity::Transfer { title: Title, state: TransferState::Running, fraction: None } => (Title.clone(), None, None),
		Activity::Transfer { title: Title, state: TransferState::Done, .. } => (t!("Bitti").to_string(), Some(Title.clone()), None),
		Activity::Transfer { title: Title, state: TransferState::Failed(Why), .. } => (Title.clone(), Some(Why.clone()), None),
		Activity::LockKey { key: Key, on: On } => (Key.name().to_string(), Some(if *On { t!("Açık") } else { t!("Kapalı") }.to_string()), None),
		Activity::AddOn(N) => (N.title.clone(), N.subtitle.clone(), None),
	}

}

#[derive(Clone, Copy)]
struct Ink {
	text: Hsla,
	quiet: Hsla,
	accent: Hsla,
	capsule: Hsla,
	track: Hsla,
}

impl Render for HyperView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		Window.keep_left_to_right(true);
		let Some((Cap, Moving, Scale)) = super::capsule_now(Cx).filter(|_| self.shown) else {
			return div().size_full().into_any_element();
		};
		if Moving {
			Window.request_animation_frame();
		}
		let Some(Island) = super::super::host::island_glass(super::super::host::Kind::Middle, Cx) else {
			return div().size_full().into_any_element();
		};
		let (Pal, _) = super::super::host::frame_palette(&Island, Window);
		let look = Look::of(Pal);
		let Kind = super::model(Cx).and_then(|M| M.compact().map(Activity::kind));
		let Radius = Kind.map_or(Cap[3] / 2.0, |K| rules::corner_radius(K, Cap[3]));
		self.follow([Cap[0] * Scale, Cap[1] * Scale, Cap[2] * Scale, Cap[3] * Scale], Radius * Scale, look.dark, Cx);
		let Fallback = self.popup.as_ref().is_none_or(|G| G.fallback());
		let Fill = glass_watch::dock_panel_fill(look.dark, Fallback);
		let Ink = Ink {
			text: look.pal.text().hsla(),
			quiet: look.pal.text_secondary().hsla(),
			accent: look.accent,
			capsule: if look.dark { gpui::black().opacity(0.28) } else { gpui::white().opacity(0.35) },
			track: look.pal.text_secondary().hsla().opacity(0.25),
		};
		let (Form, Compact, Minimal) = super::model(Cx).map_or((Form::Hidden, None, None), |M| (M.form(), M.compact().cloned(), M.minimal().cloned()));
		let Some(A) = Compact else {
			return div().size_full().into_any_element();
		};
		let Cover = self.cover_of(&A);
		let Player = super::sources::player().filter(|_| Form == Form::Expanded && matches!(A, Activity::Music { .. }));
		self.tick(Player.as_ref().is_some_and(|P| P.playing && P.timeline.is_some()), Cx);
		if Player.is_none() {
			self.scrub = None;
		}
		let AppIcon = Player.as_ref().and_then(|P| self.app_icon_of(&P.aumid));
		let NoticeId = match &A {
			Activity::AddOn(N) if N.v == 2 && Form != Form::Hidden => Cx.global::<super::Hyper>().notice_id,
			_ => 0,
		};
		let Body = if let Activity::AddOn(N) = &A && !N.actions.is_empty() && NoticeId != 0 && Cap[3] >= 96.0 {
			self.note_track(&A, None);
			let Head = capsule(&A, None, Minimal.as_ref(), Ink);
			notice_card(Head, NoticeId, &N.actions, &look, Cx)
		} else if Form == Form::Expanded {
			expanded(&A, Cover, Player, AppIcon, self.scrub, self.bar.clone(), Ink, Cx)
		} else {
			self.note_track(&A, Cover.clone());
			let t = self.swap.as_ref().map(|S| S.started.elapsed().as_secs_f32() * 1000.0 / 460.0f32);
			match (self.swap.as_ref(), t) {
				(Some(S), Some(t)) if t < 1.0 => {
					Window.request_animation_frame();
					let (Old, OldCover) = (S.old.clone(), S.old_cover.clone());
					sliding(|| capsule(&Old, OldCover.clone(), None, Ink), || capsule(&A, Cover.clone(), Minimal.as_ref(), Ink), t, Cap[2])
				}
				_ => {
					self.swap = None;
					capsule(&A, Cover, Minimal.as_ref(), Ink)
				}
			}
		};
		self.release_replaced(Cx);
		div()
			.id("hyperisland")
			.relative()
			.size_full()
			.child(div().absolute().left(px(Cap[0])).top(px(Cap[1])).w(px(Cap[2])).h(px(Cap[3])).rounded(px(Radius)).bg(capsule_background(Fill, Ink.capsule, super::super::look::plain() || super::super::look::popup_no_glass())))
			.text_size(px(13.))
			.text_color(Ink.text)
			.track_focus(&self.focus)
			.on_mouse_move(Cx.listener(|This, Ev: &MouseMoveEvent, _, Cx| {
				if This.scrub.is_some() {
					if Ev.pressed_button == Some(MouseButton::Left) { This.scrub_to(Ev.position.x, Cx) } else { This.scrub_end(Cx) }
				}
			}))
			.on_mouse_up(MouseButton::Left, Cx.listener(|This, _, _, Cx| This.scrub_end(Cx)))
			.on_mouse_up_out(MouseButton::Left, Cx.listener(|This, _, _, Cx| This.scrub_end(Cx)))
			.on_key_down(Cx.listener(|_, Ev: &KeyDownEvent, _, Cx| {
				if Ev.keystroke.key == "escape" {
					Cx.stop_propagation();
					Cx.defer(|Cx| super::apply(Event::Collapse, Cx));
				}
			}))
			.child(
				div().absolute().left(px(Cap[0])).top(px(Cap[1])).w(px(Cap[2])).h(px(Cap[3])).overflow_hidden().opacity(if Cap[3] < 20.0 { 0.0 } else { 1.0 }).child(Body)
				.id(("hyperisland-body", NoticeId))
				.cursor_pointer()
				.when(NoticeId != 0, |D| D.on_hover(move |Over, _, Cx| super::hover_notice(NoticeId, *Over, Cx)))
				.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| {
					Cx.stop_propagation();
					if Ev.click_count >= 2 {
						This.pending_click = None;
						Cx.defer(|Cx| super::apply(Event::Cycle, Cx));
						return;
					}
					let Notice = match &A {
						Activity::AddOn(N) if Form != Form::Hidden && Cap[3] >= 20.0 && N.open.is_some() => Some(N.clone()),
						Activity::AddOn(_) => return,
						_ => None,
					};
					if Notice.is_none() && Form == Form::Expanded {
						Cx.defer(|Cx| super::apply(Event::Collapse, Cx));
						return;
					}
					let Wait = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
					This.pending_click = Some(Cx.spawn_in(Window, async move |This, Cx| {
						Cx.background_executor().timer(std::time::Duration::from_millis(u64::from(Wait))).await;
						let _ = This.update_in(Cx, |This, Window, Cx| {
							This.pending_click = None;
							if let Some(N) = Notice {
								Cx.background_executor().spawn(async move { super::open::follow(N, None) }).detach();
								return;
							}
							if matches!(super::model(Cx).and_then(|M| M.compact()), Some(Activity::AddOn(_))) {
								return;
							}
							fw_win::window::bring_to_front_quietly(This.hwnd);
							Window.focus(&This.focus, Cx);
							Cx.defer(|Cx| super::apply(Event::Expand, Cx));
						});
					}));
				})),
			)
			.into_any_element()

	}
}

fn notice_card(Head: AnyElement, Id: usize, Actions: &[rules::notice::Action], look: &Look, Cx: &mut Context<HyperView>) -> AnyElement {

	let (Hover, Pressed) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla());
	let mut Buttons = h_flex().w_full().gap(px(8.)).justify_center();
	for (I, action) in Actions.iter().enumerate() {
		let action = action.clone();
		let Button = div()
			.id(("hi-action", Actions.len() * 2 + I))
			.min_w_0()
			.max_w(relative(if Actions.len() == 2 { 0.48 } else { 1.0 }))
			.h(px(28.))
			.px(px(12.))
			.flex()
			.items_center()
			.justify_center()
			.rounded_full()
			.cursor_pointer()
			.bg(look.pal.field_fill().hsla())
			.hover(move |S| S.bg(Hover))
			.active(move |S| S.bg(Pressed))
			.child(div().min_w_0().truncate().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(action.label.clone()))
			.on_mouse_down(MouseButton::Left, Cx.listener(|This, _, _, Cx| {
				Cx.stop_propagation();
				This.pending_click = None;
			}))
			.on_click(Cx.listener(move |_, _, _, Cx| {
				Cx.stop_propagation();
				let action = action.clone();
				Cx.defer(move |Cx| super::press_notice(Id, action, Cx));
			}));
		Buttons = Buttons.child(Button);
	}
	v_flex().size_full().px(px(28.)).justify_center().gap(px(10.))
		.child(div().w_full().h(px(rules::COMPACT_H)).flex_shrink_0().child(Head))
		.child(Buttons)
		.into_any_element()

}

fn level_line(Level: f32, Width: Option<f32>, Ink: Ink) -> Div {

	let Fill = div().h_full().rounded_full().bg(Ink.accent);
	let Line = div().h(px(5.)).rounded_full().bg(Ink.track);
	match Width {
		Some(W) => Line.w(px(W)).child(Fill.w(px(W * Level.clamp(0.0, 1.0)))),
		None => Line.flex_1().min_w(px(40.)).child(Fill.w(relative(Level.clamp(0.0, 1.0)))),
	}

}

fn take_unheld<T>(List: &mut Vec<std::sync::Arc<T>>) -> Vec<std::sync::Arc<T>> {

	let (Unheld, Held) = std::mem::take(List).into_iter().partition(|P| std::sync::Arc::strong_count(P) == 1);
	*List = Held;
	Unheld

}

fn capsule(A: &Activity, Cover: Option<std::sync::Arc<RenderImage>>, Minimal: Option<&Activity>, Ink: Ink) -> AnyElement {

	let (Main, Second, Level) = words_of(A);
	let Plate = match Cover {
		Some(C) => gpui::img(C).size(px(24.)).flex_shrink_0().rounded(px(6.)).into_any_element(),
		None => div().size(px(24.)).flex_shrink_0().rounded_full().bg(Ink.accent.opacity(0.20)).flex().items_center().justify_center().child(Icon::new(icon_of(A)).size(px(13.)).text_color(Ink.accent)).into_any_element(),
	};
	let mut Row = h_flex().size_full().pl(px(6.)).pr(px(14.)).gap(px(10.)).items_center().justify_center().child(Plate);
	if let Activity::Transfer { title: Title, state: TransferState::Running, fraction: Some(_) } = A {
		Row = Row.child(div().max_w(px(165.)).min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(Title.clone()));
	}
	Row = match (A, Level) {
		(_, Some(L)) => Row.child(level_line(L, None, Ink)).child(div().min_w(px(36.)).flex_shrink_0().whitespace_nowrap().text_right().font_weight(FontWeight::SEMIBOLD).child(Main)),
		(Activity::AddOn(N), None) => {
			let Detail = Second.map_or_else(|| N.app.clone(), |S| format!("{} · {S}", N.app));
			Row.child(
				v_flex().flex_1().min_w_0()
					.child(div().w_full().truncate().line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child(Main))
					.child(div().w_full().truncate().text_size(px(11.)).line_height(px(13.)).text_color(Ink.quiet).child(Detail)),
			)
		}
		(_, None) => Row.child(
			h_flex()
				.flex_1()
				.min_w_0()
				.justify_center()
				.gap(px(6.))
				.items_baseline()
				.child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(Main))
				.children(Second.map(|S| div().truncate().text_size(px(11.)).text_color(Ink.quiet).child(S))),
		),
	};
	Row.children(Minimal.map(|M| {
		div().size(px(22.)).flex_shrink_0().rounded_full().bg(Ink.track).flex().items_center().justify_center().child(Icon::new(icon_of(M)).size(px(11.)).text_color(Ink.quiet))
			.id("hi-minimal")
			.when(matches!(A, Activity::AddOn(_)) || matches!(M, Activity::AddOn(_)), |D| D.on_mouse_down(MouseButton::Left, |Ev, _, Cx| {
				if Ev.click_count == 1 {
					Cx.stop_propagation();
				}
			}))
	}))
	.into_any_element()

}

fn sliding(Old: impl Fn() -> AnyElement, New: impl Fn() -> AnyElement, t: f32, Width: f32) -> AnyElement {

	let (Moved, Speed) = swap_at(t);
	let At = |X: f32, Row: AnyElement, Opacity: f32| div().absolute().top_0().left(px(X)).w(px(Width)).h_full().opacity(Opacity.clamp(0.0, 1.0)).child(Row);
	let (OldX, NewX) = (-Moved * Width, (1.0 - Moved) * Width);
	let (OldO, NewO) = (1.0 - Moved, 0.35 + 0.65 * Moved);
	let mut Strip = div().relative().size_full();
	for K in 1..=3 {
		let Behind = Speed * 14.0f32 * K as f32 / 3.0;
		let Faint = 0.30 * Speed * (1.0 - K as f32 / 4.0);
		Strip = Strip.child(At(OldX + Behind, Old(), Faint * OldO)).child(At(NewX + Behind, New(), Faint * NewO));
	}
	Strip.child(At(OldX, Old(), OldO)).child(At(NewX, New(), NewO)).into_any_element()

}

fn seek_bar(P: &super::sources::Player, Scrub: Option<f32>, Bar: Rc<Cell<Bounds<Pixels>>>, Ink: Ink, Cx: &mut Context<HyperView>) -> Option<Div> {

	use fw_win::sysstatus::media::clock;
	let t = P.timeline?;
	let Now = std::time::Instant::now();
	let At = Scrub.unwrap_or_else(|| t.fraction_at(Now, P.playing));
	let Gone = Scrub.map_or_else(|| t.position_at(Now, P.playing), |S| (t.duration_ms as f64 * f64::from(S)) as u64);
	let Time = |Ms: u64| div().w(px(48.0f32)).flex_shrink_0().text_size(px(11.)).text_color(Ink.quiet).whitespace_nowrap().child(clock(Ms));
	let Can = P.can_seek;
	let Line = div()
		.id("hi-seek")
		.relative()
		.w(px(BAR_W))
		.h(px(16.))
		.flex()
		.items_center()
		.when(Can, |D| D.cursor_pointer())
		.child(canvas(move |Bounds, _, _| Bar.set(Bounds), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
		.child(level_line(At, Some(BAR_W), Ink))
		.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
			Cx.stop_propagation();
			if Can {
				This.scrub_to(Ev.position.x, Cx);
			}
		}));
	Some(h_flex().gap(px(8.0f32)).items_center().child(Time(Gone).text_right()).child(Line).child(Time(t.duration_ms)))

}

fn expanded(
	A: &Activity,
	Cover: Option<std::sync::Arc<RenderImage>>,
	Player: Option<super::sources::Player>,
	AppIcon: Option<std::sync::Arc<RenderImage>>,
	Scrub: Option<f32>,
	Bar: Rc<Cell<Bounds<Pixels>>>,
	Ink: Ink,
	Cx: &mut Context<HyperView>,
) -> AnyElement {

	let (Main, Second, Level) = words_of(A);
	let Symbol = match Cover {
		Some(C) => gpui::img(C).size(px(44.)).flex_shrink_0().rounded(px(9.)).into_any_element(),
		None => div().size(px(32.)).flex_shrink_0().rounded_full().bg(Ink.accent.opacity(0.18)).flex().items_center().justify_center().child(Icon::new(icon_of(A)).size(px(17.)).text_color(Ink.accent)).into_any_element(),
	};
	let App = Player.as_ref().filter(|P| !P.app.is_empty()).map(|P| {
		let Line = h_flex()
			.gap(px(5.))
			.items_center()
			.text_size(px(11.))
			.text_color(Ink.quiet)
			.children(AppIcon.map(|I| gpui::img(I).size(px(13.)).flex_shrink_0()))
			.child(div().truncate().child(super::super::cc_model::media_source_line(&P.app, P.source, P.sources)));
		if P.sources < 2 {
			return Line.into_any_element();
		}
		Line.id("hi-source")
			.cursor_pointer()
			.hover(move |S| S.text_color(Ink.text))
			.child(Icon::new(L::Repeat).size(px(11.)))
			.on_mouse_down(MouseButton::Left, Cx.listener(|_, _, _, Cx| {
				Cx.stop_propagation();
				super::next_source(Cx);
			}))
			.into_any_element()
	});
	let App = match A {
		Activity::AddOn(N) => Some(div().truncate().text_size(px(11.)).text_color(Ink.quiet).child(N.app.clone()).into_any_element()),
		_ => App,
	};
	let Head = h_flex()
		.gap(px(10.))
		.items_center()
		.justify_center()
		.when(matches!(A, Activity::AddOn(_)), |D| D.max_w_full())
		.child(Symbol)
		.child(
			v_flex()
				.min_w_0()
				.child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(Main))
				.children(Second.map(|S| div().truncate().text_size(px(12.)).text_color(Ink.quiet).child(S)))
				.children(App),
		);
	let Head = match Player.as_ref().is_some_and(|P| !P.aumid.is_empty()) {
		true => Head
			.id("hi-player")
			.max_w_full()
			.cursor_pointer()
			.on_mouse_down(MouseButton::Left, Cx.listener(|_, _, _, Cx| {
				Cx.stop_propagation();
				super::sources::open_player();
				Cx.defer(|Cx| super::apply(Event::Collapse, Cx));
			}))
			.into_any_element(),
		false => Head.into_any_element(),
	};
	let Track = Player.as_ref().and_then(|P| seek_bar(P, Scrub, Bar, Ink, Cx));
	let Button = |Id: &'static str, icon: L, t: fw_win::sysstatus::media::Transport, Big: bool, On: bool| {
		let D = if Big { 36.0 } else { 30.0 };
		div()
			.id(Id)
			.size(px(D))
			.rounded_full()
			.flex()
			.items_center()
			.justify_center()
			.when(Big, |B| B.bg(gpui::white()))
			.when(!On, |B| B.opacity(0.35).cursor_default())
			.when(On, |B| B.hover(move |S| S.bg(if Big { gpui::white().opacity(0.85) } else { Ink.track })))
			.child(Icon::new(icon).size(px(if Big { 17. } else { 15. })).text_color(if Big { Hsla::black() } else { Ink.text }))
			.on_mouse_down(MouseButton::Left, Cx.listener(move |_, _, _, Cx| {
				Cx.stop_propagation();
				if On {
					super::transport(t, Cx);
				}
			}))
	};
	let Gap = if matches!(A, Activity::Music { .. }) { 8. } else { 12. };
	let mut Col = v_flex().size_full().items_center().justify_center().gap(px(Gap)).px(px(18.0f32)).child(Head).children(Track);
	if let Activity::Music { playing: Playing, .. } = A {
		use fw_win::sysstatus::media::Transport;
		let Can = Player.unwrap_or_default();
		Col = Col.child(
			h_flex()
				.gap(px(14.))
				.items_center()
				.child(Button("hi-prev", L::SkipBack, Transport::Previous, false, Can.can_previous))
				.child(Button("hi-toggle", if *Playing { L::Pause } else { L::Play }, Transport::PlayPause, true, Can.can_toggle))
				.child(Button("hi-next", L::SkipForward, Transport::Next, false, Can.can_next)),
		);
	}
	if let Some(L) = Level {
		Col = Col.child(level_line(L, Some(280.0), Ink));
	}
	Col.into_any_element()

}

#[cfg(test)]
mod tests {
	use super::{Activity, bar_fraction, capsule_background, is_new_track, swap_at, take_unheld};

	#[test]
	fn a_replaced_cover_is_given_back_once_nothing_draws_it() {

		let (Gone, Sliding) = (std::sync::Arc::new(1), std::sync::Arc::new(2));
		let mut List = vec![Gone, Sliding.clone()];
		assert_eq!(take_unheld(&mut List).iter().map(|p| **p).collect::<Vec<_>>(), [1]);
		assert_eq!(List.len(), 1, "the one that slides out waits");
		drop(Sliding);
		assert_eq!(take_unheld(&mut List).len(), 1);
		assert!(List.is_empty());

	}

	#[test]
	fn the_pointer_on_the_bar_is_a_place_in_the_track() {

		assert_eq!(bar_fraction(150.0, 100.0, 200.0), 0.25);
		assert_eq!(bar_fraction(20.0, 100.0, 200.0), 0.0, "left of it: the start");
		assert_eq!(bar_fraction(900.0, 100.0, 200.0), 1.0);
		assert_eq!(bar_fraction(150.0, 100.0, 0.0), 0.0, "not drawn yet");

	}

	fn song(Title: &str, Artist: &str, Playing: bool) -> Activity {
		Activity::Music { title: Title.into(), artist: Artist.into(), app: "Spotify".into(), playing: Playing }
	}

	#[test]
	fn only_another_title_or_artist_is_a_new_track() {

		assert!(is_new_track(&song("A", "X", true), &song("B", "X", true)));
		assert!(is_new_track(&song("A", "X", true), &song("A", "Y", true)));
		assert!(!is_new_track(&song("A", "X", true), &song("A", "X", false)), "a pause is the same track");
		assert!(!is_new_track(&Activity::Brightness { level: 0.5 }, &song("A", "X", true)));

	}

	#[test]
	fn the_rows_start_and_end_at_rest_and_move_fastest_midway() {

		assert_eq!(swap_at(0.0), (0.0, 0.0));
		let (End, Still) = swap_at(1.0);
		assert!((End - 1.0).abs() < 1e-6 && Still.abs() < 1e-6);
		let (Mid, Fastest) = swap_at(0.5);
		assert!((Mid - 0.5).abs() < 1e-6 && (Fastest - 1.0).abs() < 1e-6);
		assert!(swap_at(0.25).1 < Fastest && swap_at(0.75).1 < Fastest);
		let mut Last = -1.0;
		for I in 0..=20 {
			let (M, _) = swap_at(I as f32 / 20.0);
			assert!(M >= Last, "the rows never move back");
			Last = M;
		}

	}

	#[test]
	fn the_capsule_is_solid_only_when_the_dock_is_set_to_have_no_glass() {

		let Fill = gpui::white();
		let GlassTint = gpui::black().opacity(0.28);

		assert_eq!(capsule_background(Fill, GlassTint, true), Fill, "the Dock's solid background");
		assert_eq!(capsule_background(Fill, GlassTint, false), GlassTint);

	}
}
