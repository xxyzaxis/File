use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fw_ui::IconName as L;
use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_win::dock::icons::icon_bgra_chain;
use fw_win::dock::panel as geo;
use fw_win::dock::winmove::Screen;
use fw_win::switcher::chord::{Chord, Effect};
use fw_win::switcher::layout::Layout;
use fw_win::switcher::session::{Session, Step};
use fw_win::switcher::thumbs::{Dwm, Picture, ThumbSet};
use fw_win::switcher::watch;

use super::{Closing, keys};
use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::glass_watch::{self, PopupGlass};
use crate::t;
use crate::theme::Palette as ThemePalette;

thread_local! {
	static ICONS: RefCell<HashMap<String, Arc<RenderImage>>> = RefCell::new(HashMap::new());
}

pub fn forget_icons() {
	ICONS.with(|C| C.borrow_mut().clear());
}

fn cached_icon(Key: &str) -> Option<Arc<RenderImage>> {
	ICONS.with(|C| C.borrow().get(Key).cloned())
}

fn remember_icon(Key: String, Img: Arc<RenderImage>) {
	ICONS.with(|C| {
		let mut C = C.borrow_mut();
		if C.len() >= 96usize {
			C.clear();
		}
		C.insert(Key, Img);
	});
}

fn to_image(B: fw_win::thumbs::Bgra) -> Option<Arc<RenderImage>> {

	let Buf = image::RgbaImage::from_raw(B.width, B.height, B.data)?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

const WATCH_EVERY: std::time::Duration = std::time::Duration::from_millis(50);

pub struct SwitcherView {
	hwnd: isize,
	wid: WindowId,
	window_handle: AnyWindowHandle,
	session: Session,
	layout: Layout,
	work: fw_win::dock::Rect,
	chord: Chord,
	dark: bool,
	previous: isize,
	pictures: Vec<Option<Picture>>,
	thumbs: Option<ThumbSet<Dwm>>,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	_guard: Option<Task<()>>,
	hooked: bool,
	moving_until: Option<Instant>,
	icon_px: u32,
	icons: HashMap<String, Arc<RenderImage>>,
	_tasks: Vec<Task<()>>,
	focus: FocusHandle,
	been_active: bool,
	hover_selects: bool,
	glass: bool,
	pointer_rest: Option<(i32, i32)>,
	pointer_free: bool,
	closing: bool,
	_subs: Vec<gpui::Subscription>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardMenuRow {
	MoveToMonitor { number: u32, primary: bool, current: bool },
	Separator,
	CloseWindow,
}

fn card_menu_plan(Screens: &[Screen], CurrentMonitor: Option<isize>) -> Vec<CardMenuRow> {

	let mut Rows = Vec::new();
	if Screens.len() >= 2 {
		for S in Screens {
			Rows.push(CardMenuRow::MoveToMonitor {
				number: S.number,
				primary: S.primary,
				current: Some(S.handle) == CurrentMonitor,
			});
		}
		Rows.push(CardMenuRow::Separator);
	}
	Rows.push(CardMenuRow::CloseWindow);
	Rows

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuChordAction {
	ReleaseToSticky,
	CloseMenu,
	Ignore,
}

fn effect_while_menu_open(Effect: Effect) -> MenuChordAction {
	match Effect {
		Effect::Choose => MenuChordAction::ReleaseToSticky,
		Effect::Cancel => MenuChordAction::CloseMenu,
		Effect::Open { .. } | Effect::Step { .. } | Effect::Move(_) | Effect::Close => MenuChordAction::Ignore,
	}
}

fn should_dismiss_on_deactivation(Hooked: bool, BeenActive: bool, HeldOpen: bool) -> bool {
	!Hooked && BeenActive && !HeldOpen
}

impl SwitcherView {
	#[allow(clippy::too_many_arguments)]
	pub fn new(session: Session, layout: Layout, Work: fw_win::dock::Rect, Previous: isize, Dark: bool, Hooked: bool, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let mut chord = Chord::new();
		chord.open_by_command();
		let Sub = Cx.observe_window_activation(Window, |This, Window, Cx| {
			if Window.is_window_active() {
				This.been_active = true;
			} else if should_dismiss_on_deactivation(This.hooked, This.been_active, This.hold_open(Cx)) {
				This.finish(Closing::LostForeground, Cx);
			}
		});
		Window.on_window_should_close(Cx, |_, Cx| {
			Cx.defer(|Cx| super::close(Closing::Cancelled, Cx));
			false
		});
		let Count = session.items().len();
		let IconPx = layout.large_icon().max(32) as u32;
		let WindowHandle = Window.window_handle();
		SwitcherView {
			hwnd: crate::look::window::hwnd_of(Window),
			wid: WindowHandle.window_id(),
			window_handle: WindowHandle,
			session,
			layout,
			work: Work,
			chord,
			dark: Dark,
			previous: Previous,
			pictures: vec![None; Count],
			thumbs: None,
			popup: None,
			_watch: None,
			_guard: None,
			hooked: Hooked,
			moving_until: None,
			icon_px: IconPx,
			icons: HashMap::new(),
			_tasks: Vec::new(),
			focus: Cx.focus_handle(),
			been_active: false,
			closing: false,
			hover_selects: Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_switcher_hover_selects),
			glass: Cx.try_global::<crate::settings::Settings>().is_none_or(|S| S.dock_switcher_glass),
			pointer_rest: fw_win::dock::panel::cursor(),
			pointer_free: false,
			_subs: vec![Sub],
		}

	}

	fn hold_open(&self, Cx: &App) -> bool {
		fluent_menu::is_open_for(self.wid, Cx) || self.moving_until.is_some_and(|T| Instant::now() < T)
	}

	pub fn hwnd(&self) -> isize {
		self.hwnd
	}

	pub fn previous(&self) -> isize {
		self.previous
	}

	pub fn counts(&self) -> (usize, usize) {
		(self.session.items().len(), self.pictures.iter().filter(|P| matches!(P, Some(Picture::Live(_)))).count())
	}

	pub fn on_shown(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.closing {
			return;
		}
		if self.glass {
			self.popup = Some(PopupGlass::start_dock_panel(self.hwnd, self.dark));
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.popup.as_mut()));
		}
		self.show_pictures();
		if !self.hooked {
			Window.focus(&self.focus, Cx);
		}
		self.load_icons(Cx);
		self.start_guard(Cx);
		Cx.notify();

	}

	fn show_pictures(&mut self) {

		self.thumbs = None;
		let Cards: Vec<(isize, bool, fw_win::dock::Rect)> =
			self.session.items().iter().enumerate().map(|(I, It)| (It.hwnd, It.no_live_picture(), self.layout.picture(I))).collect();
		let mut Set = ThumbSet::new(Dwm, self.hwnd);
		self.pictures = Set.show(&Cards).into_iter().map(Some).collect();
		self.thumbs = Some(Set);

	}

	fn start_guard(&mut self, Cx: &mut Context<Self>) {

		let mut GraceSince = std::time::Instant::now();
		let (Hwnd, rect) = (self.hwnd, self.layout.window);
		self._guard = Some(Cx.spawn(async move |This, Cx| {
			let mut WasDown = geo::any_button_down();
			let mut BeenFront = false;
			loop {
				Cx.background_executor().timer(WATCH_EVERY).await;
				let Ok((Hooked, Held)) = This.update(Cx, |This, Cx| (This.hooked, This.hold_open(Cx))) else {
					break;
				};
				if Held {
					BeenFront = false;
					GraceSince = std::time::Instant::now();
				}
				let Foreground = fw_win::dock::foreground_root();
				BeenFront |= !Held && Foreground == Hwnd;
				let Down = geo::any_button_down();
				let Look = watch::Look {
					hwnd: Hwnd,
					foreground: Foreground,
					been_front: BeenFront,
					since_open_ms: GraceSince.elapsed().as_millis() as u64,
					was_down: WasDown,
					down: Down,
					cursor: geo::cursor(),
					rect,
				};
				WasDown = Down;
				if watch::should_dismiss_for(&Look, Hooked, Held) {
					let _ = This.update(Cx, |This, Cx| This.finish(Closing::LostForeground, Cx));
					break;
				}
			}
		}));

	}

	fn load_icons(&mut self, Cx: &mut Context<Self>) {

		let Side = self.icon_px;
		let mut Wanted: Vec<(String, bool, Vec<fw_win::dock::IconSource>)> = Vec::new();
		for item in self.session.items() {
			let Key = item.icon_key(Side);
			if self.icons.contains_key(&Key) || Wanted.iter().any(|(K, _, _)| *K == Key) {
				continue;
			}
			let Stable = item.icon_key_is_stable();
			if let Some(Img) = Stable.then(|| cached_icon(&Key)).flatten() {
				self.icons.insert(Key, Img);
				continue;
			}
			Wanted.push((Key, Stable, item.icon_chain()));
		}
		for (Key, Stable, Chain) in Wanted {
			let Task = Cx.spawn(async move |This, Cx| {
				let Bgra = Cx.background_executor().spawn(async move { icon_bgra_chain(&Chain, Side).ok() }).await;
				if let Some(Img) = Bgra.and_then(to_image) {
					if Stable {
						remember_icon(Key.clone(), Img.clone());
					}
					let _ = This.update(Cx, |This, Cx| {
						This.icons.insert(Key, Img);
						Cx.notify();
					});
				}
			});
			self._tasks.push(Task);
		}

	}

	pub fn teardown(&mut self, _cx: &mut Context<Self>) {

		self.thumbs = None;
		self.popup = None;
		self._watch = None;
		self._guard = None;
		self._tasks.clear();
		fw_win::switcher::unmark_shell_window(self.hwnd);

	}

	pub fn apply(&mut self, Effect: Effect, Cx: &mut Context<Self>) {

		if self.closing {
			return;
		}
		if fluent_menu::is_open_for(self.wid, Cx) {
			match effect_while_menu_open(Effect) {
				MenuChordAction::ReleaseToSticky => self.hooked = false,
				MenuChordAction::CloseMenu => {
					self.hooked = false;
					let Wh = self.window_handle;
					Cx.defer(move |Cx| {
						let _ = Wh.update(Cx, |_, Window, Cx| fluent_menu::close(Window, Cx));
					});
				}
				MenuChordAction::Ignore => {}
			}
			return;
		}
		match self.session.apply(Effect) {
			Step::Nothing => {}
			Step::Redraw => {
				self.pointer_rest = fw_win::dock::panel::cursor();
				self.pointer_free = false;
				Cx.notify();
			}
			Step::Choose(Hwnd) => self.finish(Closing::Chosen(Hwnd), Cx),
			Step::Cancel => self.finish(Closing::Cancelled, Cx),
			Step::Close(Hwnd, Pid) => self.after_close(Hwnd, Pid, Cx),
		}

	}

	fn close_card(&mut self, I: usize, Cx: &mut Context<Self>) {

		if self.closing {
			return;
		}
		if let Step::Close(Hwnd, Pid) = self.session.close_at(I) {
			self.after_close(Hwnd, Pid, Cx);
		}

	}

	fn close_hwnd(&mut self, Hwnd: isize, Cx: &mut Context<Self>) {
		if let Some(I) = self.session.items().iter().position(|It| It.hwnd == Hwnd) {
			self.close_card(I, Cx);
		}
	}

	fn move_window_to_monitor(&mut self, Hwnd: isize, Number: u32, Cx: &mut Context<Self>) {

		if self.closing {
			return;
		}
		let Some(Win) = fw_win::dock::winops::WinRef::of(Hwnd) else { return };
		let Me = self.hwnd;
		self.moving_until = Some(Instant::now() + Duration::from_millis(600));
		let Task = Cx.spawn(async move |This, Cx| {
			let Moved = Cx.background_executor().spawn(async move { fw_win::dock::winmove::move_to_screen(Win, Number) }).await;
			let _ = This.update(Cx, |This, Cx| {
				This.moving_until = None;
				if This.closing {
					return;
				}
				if !This.hooked {
					fw_win::window::bring_to_front_quietly(Me);
				} else {
					fw_win::dock::panel::show_at(Me, This.layout.window);
				}
				if Moved {
					This.show_pictures();
					Cx.notify();
				} else {
					log::info!("switcher: could not move window {Hwnd:#x} to display {Number}");
				}
			});
		});
		self._tasks.push(Task);

	}

	fn right_click(&mut self, I: usize, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.closing {
			return;
		}
		let Some(Hwnd) = self.session.items().get(I).map(|It| It.hwnd) else { return };
		let Screens = fw_win::dock::winmove::screens();
		let Current = fw_win::dock::monitors::monitor_of_window(Hwnd);
		let Me = Cx.entity().downgrade();
		let Items: Vec<Item> = card_menu_plan(&Screens, Current)
			.into_iter()
			.map(|Row| match Row {
				CardMenuRow::MoveToMonitor { number: Number, primary: Primary, current: Current } => {
					let Me2 = Me.clone();
					let Label = t!("{n}. ekrana taşı").replace("{n}", &Number.to_string());
					let item = Item::action(Label, MenuIcon::Lucide(L::Monitor), move |_, Cx| {
						let _ = Me2.update(Cx, |This, Cx| This.move_window_to_monitor(Hwnd, Number, Cx));
					})
					.checked(Current)
					.enabled(!Current);
					if Primary { item.hint(t!("Ana ekran")) } else { item }
				}
				CardMenuRow::Separator => Item::Separator,
				CardMenuRow::CloseWindow => {
					let Me2 = Me.clone();
					Item::action(t!("Pencereyi kapat"), MenuIcon::Lucide(L::X), move |_, Cx| {
						let _ = Me2.update(Cx, |This, Cx| This.close_hwnd(Hwnd, Cx));
					})
				}
			})
			.collect();
		if self.hooked {
			fluent_menu::show_on_glass_passive(Menu { quick: Vec::new(), items: Items }, Pos, Window, Cx);
		} else {
			fluent_menu::show_on_glass(Menu { quick: Vec::new(), items: Items }, Pos, Window, Cx);
		}
		let Me2 = Me;
		fluent_menu::on_dismiss_for(
			self.wid,
			move |Cx| {
				let _ = Me2.update(Cx, |This, Cx| This.finish(Closing::LostForeground, Cx));
			},
			Cx,
		);

	}

	fn after_close(&mut self, Hwnd: isize, Pid: u32, Cx: &mut Context<Self>) {

		if std::env::var_os("FOLDWICK_SWITCHER_DRY_CLOSE").is_none() {
			fw_win::dock::winops::close_window(fw_win::dock::winops::WinRef { hwnd: Hwnd, pid: Pid });
		}
		if self.session.is_empty() {
			return self.finish(Closing::Cancelled, Cx);
		}
		let Plan = fw_win::switcher::layout::plan(self.session.items().len(), self.work, self.layout.scale);
		self.session.fit(&Plan);
		self.layout = Plan;
		self.show_pictures();
		let Me = self.hwnd;
		Cx.spawn(async move |_, _| {
			geo::show_at(Me, Plan.window);
		})
		.detach();
		Cx.notify();

	}

	fn finish(&mut self, How: Closing, Cx: &mut Context<Self>) {

		if self.closing {
			return;
		}
		self.closing = true;
		self.chord.closed_elsewhere();
		Cx.defer(move |Cx| super::close(How, Cx));

	}

	fn key_down(&mut self, Ev: &KeyDownEvent, Cx: &mut Context<Self>) {

		let M = &Ev.keystroke.modifiers;
		let Reaction = self.chord.feed(keys::key_down(Ev.keystroke.key.as_str(), M.shift, M.alt));
		if let Some(Effect) = Reaction.effect {
			self.apply(Effect, Cx);
		}
		if Reaction.swallow {
			Cx.stop_propagation();
		}

	}

	fn hover(&mut self, I: usize, Cx: &mut Context<Self>) {

		if !self.hover_selects || self.closing {
			return;
		}
		if !self.pointer_free {
			let Slack = (12.0f32 * self.layout.scale).round() as i32;
			if pointer_rests(self.pointer_rest, fw_win::dock::panel::cursor(), Slack) {
				return;
			}
			self.pointer_free = true;
		}
		if self.session.hover(I) == Step::Redraw {
			Cx.notify();
		}

	}

	fn click(&mut self, I: usize, Cx: &mut Context<Self>) {

		if self.closing || fluent_menu::is_open_for(self.wid, Cx) {
			return;
		}
		if let Step::Choose(Hwnd) = self.session.click(I) {
			self.finish(Closing::Chosen(Hwnd), Cx);
		}

	}
}

fn with_alpha(mut C: Hsla, A: f32) -> Hsla {

	C.a = A;
	C

}

impl Render for SwitcherView {
	fn render(&mut self, _window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let Theme = if self.dark { ThemePalette::dark() } else { ThemePalette::light() };
		let Fill = if self.glass {
			glass_watch::panel_fill(self.dark, self.popup.as_ref().is_none_or(|G| G.fallback()))
		} else {
			with_alpha(glass_watch::panel_fill(self.dark, true), 1.0)
		};
		let Scale = self.layout.scale;
		let Lg = move |V: i32| px(V as f32 / Scale);
		let Wash = if self.dark { with_alpha(rgb(0xFFFFFF).into(), 0.07) } else { with_alpha(rgb(0x000000).into(), 0.06) };
		let Letterbox = if self.dark { with_alpha(rgb(0x000000).into(), 0.28) } else { with_alpha(rgb(0x000000).into(), 0.10) };
		let Selected = self.session.selected();
		let Font = (12.0 * self.layout.factor).max(10.0);

		let mut Root = div()
			.id("switcher")
			.relative()
			.size_full()
			.bg(Fill)
			.text_color(Theme.text)
			.text_size(px(13.))
			.track_focus(&self.focus)
			.key_context("Switcher")
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| This.key_down(Ev, Cx)));

		if self.session.is_empty() {
			return Root
				.flex()
				.items_center()
				.justify_center()
				.child(div().text_color(Theme.text_secondary).child(t!("Açık pencere yok")))
				.into_any_element();
		}

		for (I, item) in self.session.items().iter().enumerate() {
			let Card = self.layout.card(I);
			let Pic = self.layout.picture(I);
			let Label = self.layout.label(I);
			let IsSelected = Selected == Some(I);
			let Icon = self.icons.get(&item.icon_key(self.icon_px)).cloned();
			let Live = matches!(self.pictures.get(I), Some(Some(Picture::Live(_))));
			let IconSide = self.layout.small_icon();
			let Big = self.layout.large_icon();
			let Title: SharedString = if item.title.trim().is_empty() { t!("(adsız)").into() } else { item.title.clone().into() };
			let PictureBox = div()
				.absolute()
				.left(Lg(Pic.left - Card.left))
				.top(Lg(Pic.top - Card.top))
				.w(Lg(Pic.width()))
				.h(Lg(Pic.height()))
				.rounded(px(6.))
				.bg(Letterbox)
				.flex()
				.items_center()
				.justify_center()
				.when(!Live, |D| D.when_some(Icon.clone(), |D, Img| D.child(gpui::img(Img).size(Lg(Big)))));
			let Row = div()
				.absolute()
				.left(Lg(Label.left - Card.left))
				.top(Lg(Label.top - Card.top))
				.w(Lg(Label.width()))
				.h(Lg(Label.height()))
				.flex()
				.items_center()
				.gap(px(6.))
				.child(div().size(Lg(IconSide)).flex_shrink_0().when_some(Icon, |D, Img| D.child(gpui::img(Img).size(Lg(IconSide)))))
				.child(div().flex_1().min_w_0().truncate().text_size(px(Font)).child(Title))
				.child(
					div()
						.id(("switcher-x", I))
						.size(Lg(IconSide))
						.flex_shrink_0()
						.rounded(px(4.))
						.flex()
						.items_center()
						.justify_center()
						.opacity(if IsSelected { 1.0 } else { 0.0 })
						.group_hover("switcher-card", |S| S.opacity(1.0))
						.text_color(Theme.text_secondary)
						.hover(|S| S.bg(Theme.danger).text_color(gpui::white()))
						.child(fw_ui::Icon::new(L::X).size(Lg((IconSide * 7 / 10).max(8))))
						.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
						.on_click(Cx.listener(move |This, _, _, Cx| {
							Cx.stop_propagation();
							This.close_card(I, Cx);
						})),
				);
			Root = Root.child(
				div()
					.id(("switcher-card", I))
					.absolute()
					.left(Lg(Card.left))
					.top(Lg(Card.top))
					.w(Lg(Card.width()))
					.h(Lg(Card.height()))
					.rounded(px(12.))
					.bg(if IsSelected { with_alpha(Theme.accent, 0.22) } else { Wash })
					.group("switcher-card")
					.when(!IsSelected, |D| D.hover(|S| S.bg(with_alpha(Theme.accent, 0.10))))
					.on_mouse_move(Cx.listener(move |This, _: &MouseMoveEvent, _, Cx| This.hover(I, Cx)))
					.cursor_pointer()
					.on_click(Cx.listener(move |This, _, _, Cx| This.click(I, Cx)))
					.on_mouse_down(MouseButton::Middle, Cx.listener(move |This, _, _, Cx| This.close_card(I, Cx)))
					.on_mouse_down(MouseButton::Right, Cx.listener(move |This, Ev: &MouseDownEvent, window, Cx| {
						Cx.stop_propagation();
						This.right_click(I, Ev.position, window, Cx);
					}))
					.child(PictureBox)
					.child(Row)
					.child(div().absolute().top_0().left_0().size_full().rounded(px(12.)).border_2().border_color(if IsSelected { Theme.accent } else { transparent_black() })),
			);
		}
		Root.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use fw_win::dock::Rect;
	use fw_win::dock::winmove::Screen;
	use fw_win::switcher::chord::{Dir, Effect, Scope};

	use super::{CardMenuRow, MenuChordAction, card_menu_plan, effect_while_menu_open, should_dismiss_on_deactivation};

	#[test]
	fn card_menu_lists_monitors_only_with_two_or_more_and_marks_current() {

		let S = |Number, Handle, Primary| Screen {
			number: Number,
			handle: Handle,
			rect: Rect::new(0, 0, 1920, 1080),
			work: Rect::new(0, 0, 1920, 1032),
			primary: Primary,
		};
		assert_eq!(card_menu_plan(&[S(1, 10, true)], Some(10)), vec![CardMenuRow::CloseWindow]);
		assert_eq!(
			card_menu_plan(&[S(1, 10, true), S(2, 20, false)], Some(20)),
			vec![
				CardMenuRow::MoveToMonitor { number: 1, primary: true, current: false },
				CardMenuRow::MoveToMonitor { number: 2, primary: false, current: true },
				CardMenuRow::Separator,
				CardMenuRow::CloseWindow,
			]
		);

	}

	#[test]
	fn releasing_alt_while_menu_is_open_transitions_to_sticky_without_choosing() {

		assert_eq!(effect_while_menu_open(Effect::Choose), MenuChordAction::ReleaseToSticky);
		assert_eq!(effect_while_menu_open(Effect::Cancel), MenuChordAction::CloseMenu);
		assert_eq!(effect_while_menu_open(Effect::Step { backwards: false }), MenuChordAction::Ignore);
		assert_eq!(effect_while_menu_open(Effect::Move(Dir::Right)), MenuChordAction::Ignore);
		assert_eq!(effect_while_menu_open(Effect::Close), MenuChordAction::Ignore);
		assert_eq!(effect_while_menu_open(Effect::Open { scope: Scope::AllWindows, backwards: false }), MenuChordAction::Ignore);

	}

	#[test]
	fn deactivation_does_not_dismiss_a_hooked_switcher() {

		assert!(!should_dismiss_on_deactivation(true, true, false));
		assert!(!should_dismiss_on_deactivation(true, false, false));
		assert!(should_dismiss_on_deactivation(false, true, false));
		assert!(!should_dismiss_on_deactivation(false, false, false));
		assert!(!should_dismiss_on_deactivation(false, true, true));

	}
}

fn pointer_rests(Rest: Option<(i32, i32)>, Now: Option<(i32, i32)>, Slack: i32) -> bool {
	matches!((Rest, Now), (Some(a), Some(b)) if (a.0 - b.0).abs() <= Slack && (a.1 - b.1).abs() <= Slack)
}

#[cfg(test)]
mod pointer_tests {
	use super::pointer_rests;

	#[test]
	fn a_card_under_a_pointer_that_never_moved_is_not_chosen_by_hovering() {

		assert!(pointer_rests(Some((800, 500)), Some((800, 500)), 12), "the window appeared under a still pointer");
		assert!(!pointer_rests(None, Some((800, 500)), 12), "unknown at the start: hovering works as before");
		assert!(!pointer_rests(Some((800, 500)), None, 12));

	}

	#[test]
	fn a_pointer_that_only_trembles_is_resting_and_one_that_goes_somewhere_is_not() {

		assert!(pointer_rests(Some((800, 500)), Some((803, 498)), 12), "a pixel or two");
		assert!(pointer_rests(Some((800, 500)), Some((788, 512)), 12), "up to the slack, either way");
		assert!(!pointer_rests(Some((800, 500)), Some((813, 500)), 12), "past the slack, across");
		assert!(!pointer_rests(Some((800, 500)), Some((800, 487)), 12), "past the slack, up");
		assert!(!pointer_rests(Some((800, 500)), Some((801, 500)), 0), "with no slack any move counts");

	}
}
