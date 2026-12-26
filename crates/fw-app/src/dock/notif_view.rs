use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::apps::App as AppEntry;
use fw_win::dock::IconSource;
use fw_win::dock::clock;
use fw_win::dock::panel::{self as geo, CloseCause};
use fw_win::dock::startapps;
use fw_win::toasts::listener::{self, Watch};
use fw_win::toasts::{self, Access, Group, Snapshot, Toast};

use super::cc_model::Words;
use super::icons::{self, IconCache};
use super::look::Env;
use super::notif_model::{self, Content, GROUP_H};
use super::notif_state;
use super::panel_parts::{self, Look};
use crate::glass_watch::{self, PopupGlass};
use crate::t;

pub const WIDTH: f32 = notif_model::WIDTH;

const AGE_EVERY: Duration = Duration::from_secs(20);

fn icon_key(AppId: &str, PxSize: u32) -> String {
	format!("n:{AppId}@{PxSize}")
}

pub struct NotifView {
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	closing: bool,
	anim: Option<(Instant, bool)>,
	focus: FocusHandle,
	stops: RefCell<HashMap<(&'static str, usize), FocusHandle>>,

	live: Option<Watch>,
	_tasks: Vec<Task<()>>,
	snapshot: Option<Snapshot>,
	groups: Vec<Group>,
	order: Vec<u32>,
	cursor: Option<u32>,
	scroll: ScrollHandle,
	icons: IconCache,
	date_pattern: String,
	am: String,
	pm: String,
	reported: f32,
	leaving: Vec<(u32, Instant, u64)>,
	leave_gen: u64,
	muted: bool,
	mute_gen: u64,
	mute_busy: bool,
}

#[derive(Clone)]
enum Gone {
	One(u32),
	Group(Vec<u32>),
	All,
}

impl NotifView {
	pub fn new(Window: &mut Window, Cx: &mut Context<Self>) -> Self {
		NotifView {
			hwnd: crate::look::window::hwnd_of(Window),
			popup: None,
			_watch: None,
			shown: false,
			closing: false,
			anim: None,
			focus: Cx.focus_handle(),
			stops: RefCell::new(HashMap::new()),
			live: None,
			_tasks: Vec::new(),
			snapshot: None,
			groups: Vec::new(),
			order: Vec::new(),
			cursor: None,
			scroll: ScrollHandle::new(),
			icons: IconCache::default(),
			date_pattern: "dd.MM.yyyy".into(),
			am: "AM".into(),
			pm: "PM".into(),
			reported: 0.0,
			leaving: Vec::new(),
			leave_gen: 0,
			muted: false,
			mute_gen: 0,
			mute_busy: false,
		}
	}

	fn stop(&self, Key: &'static str, I: usize, Cx: &mut Context<Self>) -> FocusHandle {
		self.stops.borrow_mut().entry((Key, I)).or_insert_with(|| Cx.focus_handle().tab_stop(true)).clone()
	}

	fn content(&self, Cx: &App) -> Content {
		match &self.snapshot {
			None => Content::Loading { items: notif_state::last_count(Cx) },
			Some(S) if !S.access.may_read() => Content::NoAccess,
			Some(S) if S.toasts.is_empty() => Content::Empty,
			Some(S) => Content::List { groups: self.groups.len(), items: S.toasts.len() },
		}
	}

	pub fn height(&self, Cx: &App) -> f32 {
		notif_model::height(self.content(Cx))
	}

	fn refit(&mut self, Cx: &mut Context<Self>) {

		if !self.shown {
			return;
		}
		let H = self.height(Cx);
		if (H - self.reported).abs() > 0.5 {
			self.reported = H;
			super::panel::relayout_sized(super::panel::NOTIFICATIONS, (WIDTH, H), Cx);
		}

	}

	fn can_remove(&self) -> bool {
		self.snapshot.as_ref().is_some_and(Snapshot::removal_offered)
	}

	pub fn on_open(&mut self, _dark: bool, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.anim = Some((Instant::now(), true));
		self.snapshot = None;
		self.groups.clear();
		self.order.clear();
		self.cursor = None;
		self.mute_busy = false;
		self.mute_gen = self.mute_gen.wrapping_add(1);
		let MuteGen = self.mute_gen;
		Cx.spawn(async move |This, Cx| {
			let Muted = Cx.background_executor().spawn(async { !fw_win::toasts::mute::banners_enabled() }).await;
			let _ = This.update(Cx, |Me, Cx| {
				if Me.shown && Me.mute_gen == MuteGen && !Me.mute_busy {
					Me.muted = Muted;
					Cx.notify();
				}
			});
		})
		.detach();
		let F = clock::system_formats();
		(self.date_pattern, self.am, self.pm) = (F.date, F.am, F.pm);
		self.reported = self.height(Cx);
		self.start_live(Cx);
		notif_state::panel_open(true, Cx);
		Cx.notify();

	}

	pub fn on_reopen(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.anim = None;
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	pub fn on_shown(&mut self, Dark: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.popup.is_none() && self.shown {
			self.popup = Some(match super::grow_host::shape_for_attach(super::panel::NOTIFICATIONS, Cx) {
				Some((Shape, Radius)) => PopupGlass::start_dock_panel_shaped(self.hwnd, Dark, Shape, Radius),
				None => PopupGlass::start_dock_panel(self.hwnd, Dark),
			});
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.popup.as_mut()));
		}
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	pub fn on_close(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.closing = true;
		self.anim = Some((Instant::now(), false));
		Cx.notify();

	}

	pub fn on_hidden(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		let Scale = Cx.try_global::<Env>().map_or(1.0, |E| E.scale);
		let PxSize = (22.0f32 * Scale.max(1.0)).ceil() as u32;
		let Keep: HashSet<String> = self
			.groups
			.iter()
			.filter(|G| !G.app_id.is_empty())
			.map(|G| icon_key(&G.app_id, PxSize))
			.collect();
		self.shown = false;
		self.anim = None;
		self.popup = None;
		self._watch = None;
		self.live = None;
		self._tasks.clear();
		self.snapshot = None;
		self.groups = Vec::new();
		self.order = Vec::new();
		self.cursor = None;
		self.leaving.clear();
		self.mute_busy = false;
		self.mute_gen = self.mute_gen.wrapping_add(1);
		let Evicted = self.icons.prune_returning(64usize, |K| Keep.contains(K));
		super::tray_strip::retire(Evicted, Cx);
		notif_state::panel_open(false, Cx);
		Cx.notify();

	}

	fn start_live(&mut self, Cx: &mut Context<Self>) {

		let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<Snapshot>();
		self.live = Some(listener::watch(toasts::POLL_EVERY, move |S| {
			let _ = Tx.unbounded_send(S.clone());
		}));
		let Events = Cx.spawn(async move |This, Cx| {
			while let Some(S) = Rx.next().await {
				if This.update(Cx, |Me, Cx| Me.apply(S, Cx)).is_err() {
					break;
				}
			}
		});
		let Ages = Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(AGE_EVERY).await;
				if This.update(Cx, |Me, Cx| if Me.shown { Cx.notify() }).is_err() {
					break;
				}
			}
		});
		self._tasks = vec![Events, Ages];

	}

	fn apply(&mut self, Snap: Snapshot, Cx: &mut Context<Self>) {

		if !self.shown {
			return;
		}
		let Same = self.snapshot.as_ref().is_some_and(|Old| Old.access == Snap.access && Old.remove_refused == Snap.remove_refused && toasts::diff(&Old.toasts, &Snap.toasts).is_empty());
		if Same {
			return;
		}
		let PrevKeys: Vec<String> = self
			.snapshot
			.as_ref()
			.map(|Old| self.groups.iter().filter_map(|G| G.items.first().map(|&I| toasts::group_key(&Old.toasts[I]))).collect())
			.unwrap_or_default();
		let PrevIds: HashSet<u32> = self.snapshot.as_ref().map(|Old| Old.toasts.iter().map(|T| T.id).collect()).unwrap_or_default();
		let RawGroups = toasts::group(&Snap.toasts);
		let Groups = notif_model::keep_group_order(&PrevKeys, &PrevIds, &Snap.toasts, RawGroups);
		let Order = toasts::draw_order(&Snap.toasts, &Groups);
		self.cursor = toasts::keep_cursor(&self.order, self.cursor, &Order);
		notif_state::told_by_panel(Snap.access, Snap.toasts.len(), Cx);
		self.leaving.retain(|(Id, _, _)| Snap.toasts.iter().any(|T| T.id == *Id));
		self.groups = Groups;
		self.order = Order;
		self.snapshot = Some(Snap);
		self.refit(Cx);
		Cx.notify();

	}

	fn live_now(&self) -> bool {
		self.shown && !self.closing
	}

	fn open_app(&mut self, Id: u32, Cx: &mut Context<Self>) {

		if !self.live_now() {
			return;
		}
		if self.is_leaving(Id) {
			return;
		}
		let Some(T) = self.snapshot.as_ref().and_then(|S| S.toasts.iter().find(|T| T.id == Id)) else { return };
		if T.app_id.trim().is_empty() {
			return;
		}
		let App = AppEntry { name: T.app.clone(), id: T.app_id.clone() };
		self.closing = true;
		Cx.background_executor()
			.spawn(async move {
				let Groups = fw_win::dock::identity::running_groups();
				if let Some(Hwnd) = window_of(&Groups, &App.id) {
					fw_win::dock::launch::activate(Hwnd);
				} else if let Err(E) = startapps::launch(&App) {
					log::debug!("notifications: a program could not be started: {E:#}");
				}
			})
			.detach();
		Cx.defer(|Cx| super::panel::close(CloseCause::Chosen, Cx));

	}

	fn remove(&mut self, Id: u32, Cx: &mut Context<Self>) {
		if self.live_now() && self.can_remove() && !self.is_leaving(Id) {
			self.leave(vec![Id], Gone::One(Id), Cx);
		}
	}

	fn toggle_mute(&mut self, Cx: &mut Context<Self>) {

		if !self.live_now() || self.mute_busy {
			return;
		}
		self.mute_busy = true;
		self.mute_gen = self.mute_gen.wrapping_add(1);
		let MuteGen = self.mute_gen;
		let BannersOn = self.muted;
		Cx.spawn(async move |This, Cx| {
			let Muted = Cx
				.background_executor()
				.spawn(async move {
					if !fw_win::toasts::mute::set_banners_enabled(BannersOn) {
						log::warn!("notifications: the \"do not disturb\" value could not be changed");
					}
					!fw_win::toasts::mute::banners_enabled()
				})
				.await;
			let _ = This.update(Cx, |Me, Cx| {
				if Me.mute_gen == MuteGen {
					Me.mute_busy = false;
					Me.muted = Muted;
					Cx.notify();
				}
			});
		})
		.detach();

	}

	fn clear_all(&mut self, Cx: &mut Context<Self>) {
		if self.live_now() && self.can_remove() {
			let Ids: Vec<u32> = self.order.iter().copied().filter(|Id| !self.is_leaving(*Id)).collect();
			self.leave(Ids, Gone::All, Cx);
		}
	}

	fn remove_group(&mut self, Ids: Vec<u32>, Cx: &mut Context<Self>) {

		if !self.live_now() || !self.can_remove() {
			return;
		}
		let Ids: Vec<u32> = Ids.into_iter().filter(|Id| !self.is_leaving(*Id)).collect();
		if !Ids.is_empty() {
			self.leave(Ids.clone(), Gone::Group(Ids), Cx);
		}

	}

	fn is_leaving(&self, Id: u32) -> bool {
		self.leaving.iter().any(|(L, _, _)| *L == Id)
	}

	fn leave(&mut self, Ids: Vec<u32>, What: Gone, Cx: &mut Context<Self>) {

		let Ask = move |Me: &Self| {
			if let Some(L) = &Me.live {
				match What {
					Gone::One(Id) => L.remove(Id),
					Gone::Group(ref Ids) => L.remove_many(Ids.clone()),
					Gone::All => L.clear(),
				}
			}
		};
		if !crate::settings::animations() || Ids.is_empty() {
			Ask(self);
			return;
		}
		self.leave_gen = self.leave_gen.wrapping_add(1);
		let LeaveGen = self.leave_gen;
		let (Now, N) = (Instant::now(), Ids.len());
		for (I, Id) in Ids.iter().enumerate() {
			self.leaving.push((*Id, Now + Duration::from_millis(u64::from(notif_model::leave_delay(I, N))), LeaveGen));
		}
		Ask(self);
		let Hold = Duration::from_millis(u64::from(notif_model::leave_total(N) + notif_model::LEAVE_HOLD_MS));
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Hold).await;
			let _ = This.update(Cx, |Me, Cx| {
				let Before = Me.leaving.len();
				Me.leaving.retain(|(Id, _, G)| !(*G == LeaveGen && Ids.contains(Id)));
				if Me.leaving.len() != Before {
					Cx.notify();
				}
			});
		})
		.detach();
		Cx.notify();

	}

	fn leave_state(&self, Id: u32, Now: Instant) -> (f32, f32, bool, bool) {

		let Some((_, Start, _)) = self.leaving.iter().find(|(L, _, _)| *L == Id) else { return (1.0, 0.0, false, false) };
		let Since = if Now >= *Start { Now.duration_since(*Start).as_millis() as i64 } else { -(Start.duration_since(Now).as_millis() as i64) };
		let (Alpha, Slide) = notif_model::leave_frame(Since);
		(Alpha, Slide, Since < i64::from(notif_model::LEAVE_MS), notif_model::is_hidden_leaving(Since))

	}

	fn open_privacy(&mut self, Cx: &mut Context<Self>) {

		if !self.live_now() {
			return;
		}
		self.closing = true;
		panel_parts::open_uri(toasts::PRIVACY_PAGE);
		Cx.defer(|Cx| super::panel::close(CloseCause::Chosen, Cx));

	}

	fn move_cursor(&mut self, Down: bool, Cx: &mut Context<Self>) {

		let Some(Next) = notif_model::step_cursor(&self.order, self.cursor, Down) else { return };
		self.cursor = Some(Next);
		if let Some(S) = &self.snapshot
			&& let Some(Child) = notif_model::child_index(&self.groups, &S.toasts, Next)
		{
			self.scroll.scroll_to_item(Child);
		}
		Cx.notify();

	}

	fn picture(&mut self, AppId: &str, Name: &str, look: &Look, Cx: &mut Context<Self>) -> AnyElement {

		let Scale = Cx.try_global::<Env>().map_or(1.0, |E| E.scale);
		let PxSize = (22.0f32 * Scale.max(1.0)).ceil() as u32;
		let Key = icon_key(AppId, PxSize);
		if !AppId.is_empty() {
			if let Some(Img) = self.icons.get(&Key) {
				return gpui::img(Img).size(px(22.0f32)).into_any_element();
			}
			if self.icons.start_loading(&Key, Instant::now()) {
				let (K, Src) = (Key.clone(), IconSource::Packaged(AppId.to_string()));
				Cx.spawn(async move |This, Cx| {
					let Srcs = vec![Src];
					let Bgra = Cx.background_executor().spawn(async move { icons::load_bgra(&Srcs, PxSize) }).await;
					let Retry = This.update(Cx, |Me, Cx| {
						let Retry = Me.icons.finish(&K, Bgra.and_then(icons::to_image), Instant::now());
						Cx.notify();
						Retry
					});
					if matches!(Retry, Ok(true)) {
						Cx.background_executor().timer(icons::RETRY_AFTER).await;
						let _ = This.update(Cx, |_, Cx| Cx.notify());
					}
				})
				.detach();
			}
		}
		div()
			.size(px(22.0f32))
			.flex_shrink_0()
			.rounded(px(22.0f32 * 0.24))
			.bg(look.pal.placeholder_fill().hsla())
			.flex()
			.items_center()
			.justify_center()
			.text_size(px(22.0f32 * 0.5))
			.child(super::plan::initial(Name))
			.into_any_element()

	}

	fn date_text(&self, Created: i64) -> String {
		toasts::local_clock(Created).map(|T| clock::format_pattern(&self.date_pattern, &T, &self.am, &self.pm)).unwrap_or_default()
	}

	fn render_item(&self, T: &Toast, Removable: bool, (Now, Today): (i64, i64), look: &Look, words: Words, Cx: &mut Context<Self>) -> AnyElement {

		let Id = T.id;
		let Selected = self.cursor == Some(Id);
		let (Hover, Pressed, Ring) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla(), look.accent);
		let Secondary = look.pal.text_secondary().hsla();
		let When = toasts::age_of(T.created, Now, Today, || toasts::local_day(T.created)).map(|Age| notif_model::time_text(Age, &self.date_text(T.created), words)).unwrap_or_default();
		let X = panel_parts::round_button(("notif-x", Id as usize), L::X, 28.0f32, look, None, Some(t!("Bu bildirimi kaldır")), true)
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_click(Cx.listener(move |This, _, _, Cx| {
				Cx.stop_propagation();
				This.remove(Id, Cx);
			}));
		let Body = toasts::body_lines(&T.body);
		let (Alpha, Slide, _, _) = self.leave_state(Id, Instant::now());
		h_flex()
			.id(("notif", Id as usize))
			.group("notif-row")
			.w_full()
			.flex_shrink_0()
			.when(Alpha < 1.0 || Slide > 0.0, |D| D.relative().left(px(Slide)).opacity(Alpha))
			.px(px(10.))
			.py(px(8.))
			.gap(px(8.))
			.items_start()
			.rounded(px(10.))
			.border_2()
			.border_color(if Selected { Ring } else { transparent_black() })
			.bg(look.pal.field_fill().hsla())
			.cursor_pointer()
			.hover(move |S| S.bg(Hover))
			.active(move |S| S.bg(Pressed))
			.child(
				v_flex()
					.flex_1()
					.min_w_0()
					.gap(px(2.))
					.child(
						h_flex()
							.gap(px(8.))
							.items_baseline()
							.child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(T.title.clone()))
							.child(div().flex_shrink_0().text_xs().text_color(Secondary).child(When)),
					)
					.when(!Body.is_empty(), |D| D.child(div().w_full().line_clamp(3).text_ellipsis().text_xs().text_color(Secondary).child(Body))),
			)
			.when(Removable, |D| D.child(div().flex_shrink_0().opacity(if Selected { 1.0 } else { 0.0 }).group_hover("notif-row", |S| S.opacity(1.0)).child(X)))
			.on_click(Cx.listener(move |This, _, _, Cx| This.open_app(Id, Cx)))
			.into_any_element()

	}

	fn render_list(&mut self, Snap: &Snapshot, Removable: bool, look: &Look, words: Words, Cx: &mut Context<Self>) -> AnyElement {

		let (Now, Secondary) = (toasts::now_unix(), look.pal.text_secondary().hsla());
		let Today = toasts::local_day(Now);
		let Groups = self.groups.clone();
		let mut Column = v_flex().id("notif-list").w_full().flex_1().min_h_0().gap(px(notif_model::GAP)).overflow_y_scroll().track_scroll(&self.scroll);
		let At = Instant::now();
		for (Gi, G) in Groups.iter().enumerate() {
			let VisibleItems: Vec<usize> = G.items.iter().copied().filter(|&I| !self.leave_state(Snap.toasts[I].id, At).3).collect();
			if VisibleItems.is_empty() {
				continue;
			}
			let Name = if G.app.trim().is_empty() { notif_model::unknown_app(words).to_string() } else { G.app.clone() };
			let Picture = self.picture(&G.app_id, &Name, look, Cx);
			let GroupIds: Vec<u32> = G.items.iter().map(|&I| Snap.toasts[I].id).collect();
			let Heading = VisibleItems.iter().map(|&I| self.leave_state(Snap.toasts[I].id, At).0).fold(0.0f32, f32::max);
			let GroupX = panel_parts::round_button(("notif-group-x", Gi), L::X, 28.0f32, look, None, Some(t!("Bu uygulamanın bildirimlerini temizle")), true)
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_click(Cx.listener(move |This, _, _, Cx| {
					Cx.stop_propagation();
					This.remove_group(GroupIds.clone(), Cx);
				}));
			Column = Column.child(
				h_flex()
					.id(("notif-group", Gi))
					.group("notif-group-head")
					.h(px(GROUP_H))
					.flex_shrink_0()
					.when(Heading < 1.0, |D| D.opacity(Heading))
					.px(px(6.))
					.gap(px(8.))
					.items_center()
					.child(Picture)
					.child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(Secondary).child(Name))
					.when(Removable, |D| D.child(div().flex_shrink_0().opacity(0.0).group_hover("notif-group-head", |S| S.opacity(1.0)).child(GroupX))),
			);
			for I in VisibleItems {
				Column = Column.child(self.render_item(&Snap.toasts[I], Removable, (Now, Today), look, words, Cx));
			}
		}
		Column.into_any_element()

	}

	fn render_header(&self, look: &Look, ShowClear: bool, Cx: &mut Context<Self>) -> AnyElement {

		let Focus = self.stop("notif-clear", 0, Cx);
		let MuteFocus = self.stop("notif-mute", 0, Cx);
		let Muted = self.muted;
		let (Hover, Pressed, Ring) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla(), look.accent);
		h_flex()
			.h(px(notif_model::HEADER_H))
			.flex_shrink_0()
			.items_center()
			.px(px(4.))
			.child(div().flex_1().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(t!("Bildirimler")))
			.child(
				div()
					.id("notif-mute")
					.h(px(30.))
					.px(px(10.))
					.mr(px(4.))
					.flex()
					.items_center()
					.rounded(px(8.))
					.border_2()
					.border_color(transparent_black())
					.cursor_pointer()
					.text_sm()
					.track_focus(&MuteFocus)
					.focus_visible(move |S| S.border_color(Ring))
					.hover(move |S| S.bg(Hover))
					.active(move |S| S.bg(Pressed))
					.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Rahatsız etmeyin"), Cx))
					.child(Icon::new(if Muted { L::BellOff } else { L::Bell }).size(icon::MD))
					.on_click(Cx.listener(|This, _, _, Cx| This.toggle_mute(Cx))),
			)
			.when(ShowClear, |D| {
				D.child(
					div()
						.id("notif-clear")
						.h(px(30.))
						.px(px(10.))
						.flex()
						.items_center()
						.rounded(px(8.))
						.border_2()
						.border_color(transparent_black())
						.cursor_pointer()
						.text_sm()
						.track_focus(&Focus)
						.focus_visible(move |S| S.border_color(Ring))
						.hover(move |S| S.bg(Hover))
						.active(move |S| S.bg(Pressed))
						.child(t!("Tümünü temizle"))
						.on_click(Cx.listener(|This, _, _, Cx| This.clear_all(Cx))),
				)
			})
			.into_any_element()

	}

	fn render_message(&self, look: &Look, words: Words, Access: Option<Access>, Cx: &mut Context<Self>) -> AnyElement {

		let Secondary = look.pal.text_secondary().hsla();
		let Some(A) = Access else {
			return v_flex()
				.flex_1()
				.items_center()
				.justify_center()
				.gap(px(8.))
				.child(Icon::new(L::Bell).size(px(28.)).text_color(Secondary))
				.child(div().text_sm().text_color(Secondary).child(t!("Bildirim yok")))
				.into_any_element();
		};
		let Focus = self.stop("notif-privacy", 0, Cx);
		let (Hover, Pressed, Ring) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla(), look.accent);
		v_flex()
			.flex_1()
			.items_center()
			.justify_center()
			.gap(px(12.))
			.px(px(12.))
			.child(div().text_sm().text_center().text_color(Secondary).child(notif_model::access_line(A, words)))
			.child(
				div()
					.id("notif-privacy")
					.h(px(34.))
					.px(px(14.))
					.flex()
					.items_center()
					.rounded(px(10.))
					.border_2()
					.border_color(transparent_black())
					.bg(look.pal.field_fill().hsla())
					.cursor_pointer()
					.text_sm()
					.track_focus(&Focus)
					.focus_visible(move |S| S.border_color(Ring))
					.hover(move |S| S.bg(Hover))
					.active(move |S| S.bg(Pressed))
					.child(t!("Bildirim ayarlarını aç"))
					.on_click(Cx.listener(|This, _, _, Cx| This.open_privacy(Cx))),
			)
			.into_any_element()

	}
}

impl Render for NotifView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown {
			return div().size_full().into_any_element();
		}
		let Pal = super::panel::palette(Cx);
		let look = Look::of(Pal);
		let words = Words::current();
		let Grown = super::grow_host::view_frame(super::panel::NOTIFICATIONS, Window, Cx);
		let Fill = glass_watch::dock_panel_fill(look.dark, Grown.map_or_else(|| self.popup.as_ref().is_none_or(|G| G.fallback()), |G| G.plain));
		let Frame = match (self.anim, Grown) {
			(_, Some(_)) | (None, None) => geo::Frame { opacity: 1.0, drop_px: 0.0, done: true },
			(Some((T, opening)), None) => geo::frame(T.elapsed().as_millis() as u32, opening, crate::settings::animations()),
		};
		let Now = Instant::now();
		let Leaving = self.leaving.iter().any(|(Id, _, _)| self.leave_state(*Id, Now).2);
		if !Frame.done || Grown.is_some_and(|G| G.moving) || Leaving {
			Window.request_animation_frame();
		}

		let Snap = self.snapshot.take();
		let Removable = Snap.as_ref().is_some_and(Snapshot::removal_offered);
		let Header = self.render_header(&look, Removable, Cx);
		let Content = match &Snap {
			None => {
				let Secondary = look.pal.text_secondary().hsla();
				v_flex()
					.flex_1()
					.items_center()
					.justify_center()
					.gap(px(8.))
					.child(Icon::new(L::Bell).size(px(28.)).text_color(Secondary))
					.child(div().text_sm().text_color(Secondary).child(t!("Yükleniyor…")))
					.into_any_element()
			}
			Some(S) if !S.access.may_read() => self.render_message(&look, words, Some(S.access), Cx),
			Some(S) if S.toasts.is_empty() => self.render_message(&look, words, None, Cx),
			Some(S) => self.render_list(S, Removable, &look, words, Cx),
		};
		self.snapshot = Snap;

		let Body = v_flex().size_full().p(px(notif_model::PAD)).gap(px(notif_model::GAP)).opacity(Frame.opacity).mt(px(Frame.drop_px)).child(Header).child(Content);
		div()
			.id("notifications-panel")
			.relative()
			.size_full()
			.when(Grown.is_none(), |D| D.bg(Fill))
			.children(Grown.map(|G| super::grow_view::wash(&G, Fill)))
			.children(Grown.and_then(|G| super::grow_view::hairline(&G, look.pal)))
			.text_color(look.pal.text().hsla())
			.text_size(px(13.))
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| match Ev.keystroke.key.as_str() {
				"escape" => {
					Cx.stop_propagation();
					Cx.defer(|Cx| super::panel::close(CloseCause::Escape, Cx));
				}
				"tab" => {
					Cx.stop_propagation();
					if Ev.keystroke.modifiers.shift {
						Window.focus_prev(Cx);
					} else {
						Window.focus_next(Cx);
					}
				}
				"down" | "up" => {
					Cx.stop_propagation();
					This.move_cursor(Ev.keystroke.key == "down", Cx);
				}
				"enter" => {
					if let Some(Id) = This.cursor {
						Cx.stop_propagation();
						This.open_app(Id, Cx);
					}
				}
				"delete" | "backspace" => {
					if let Some(Id) = This.cursor {
						Cx.stop_propagation();
						This.remove(Id, Cx);
					}
				}
				_ => {}
			}))
			.child(match Grown {
				Some(G) => super::grow_view::body(&G, Body).into_any_element(),
				None => Body.into_any_element(),
			})
			.into_any_element()

	}
}

fn window_of(Groups: &[(String, Vec<fw_win::tasklist::Task>)], AppId: &str) -> Option<isize> {

	let Id = AppId.trim();
	Groups.iter().find(|(G, _)| G.eq_ignore_ascii_case(Id)).and_then(|(_, Tasks)| Tasks.first()).map(|T| T.hwnd)

}

#[cfg(test)]
mod open_tests {
	use super::window_of;
	use fw_win::tasklist::Task;

	fn task(Hwnd: isize) -> Task {
		Task { hwnd: Hwnd, title: String::new(), pid: 1, exe: None, app_id: None, minimized: false, relaunch: None }
	}

	#[test]
	fn a_notification_brings_its_running_app_forward_and_starts_it_only_when_none_runs() {

		let Groups = vec![("Chrome".to_string(), vec![task(7), task(8)]), ("Discord".to_string(), vec![task(9)])];
		assert_eq!(window_of(&Groups, "chrome"), Some(7), "the frontmost window of the app, id in any case");
		assert_eq!(window_of(&Groups, "Spotify"), None, "not running: started");
		assert_eq!(window_of(&[("Chrome".to_string(), Vec::new())], "Chrome"), None);

	}
}
