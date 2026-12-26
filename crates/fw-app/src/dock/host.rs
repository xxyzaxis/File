use crate::settings::SettingsExt as _;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_win::dock::hit;
use fw_win::dock::island;
use fw_win::dock::layout::{self, DockEdge, Islands, Placement, Placements, radius, Rect, Widths};
use fw_win::dock::monitors::{self, Change, Content, Search, Wants};
use fw_win::dock::size_live::{self, Act, File as SizeFile, Live as SizeLive, Msg as SizeMsg, Redo, Step};
use fw_win::dock::thin::Squeeze;
use fw_win::dock::{DockSystem, MonitorInfo, SystemEvent};

use super::backdrop::{self, IslandGlass};
use super::control::{self, Command};
use super::left::LeftIsland;
use super::look::{Env, Palette};
use super::middle::MiddleIsland;
use super::plan;
use super::right::RightIsland;
use crate::settings::Settings;

const TONE_EVERY: Duration = Duration::from_millis(250);

const SECONDARY_FULLSCREEN_EVERY: Duration = Duration::from_millis(500);
const FULLSCREEN_SETTLES: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	Left,
	Middle,
	Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MonId(pub u32);

impl MonId {
	pub const HOME: MonId = MonId(0);

	pub fn is_home(self) -> bool {
		self == MonId::HOME
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
	pub reserve: bool,
	pub maximized_backdrop: crate::settings::DockMaximizedBackdrop,
	pub backdrop_always: bool,
	pub hide_maximized: bool,
	pub position: DockEdge,
	pub city: String,
	pub location: bool,
	pub fahrenheit: bool,
	pub size: super::size_pref::DockSizePref,
	pub all_monitors: bool,
	pub apps_where: crate::settings::DockAppsWhere,
	pub pins_left: bool,
	pub all_desktops: bool,
	pub pins_main_only: bool,
	pub apps_left: bool,
	pub left_centre: Option<u8>,
	pub unified: bool,
	pub merge_left: bool,
	pub side_tall: bool,
	pub side_same: bool,
	pub side_size: u8,
	pub other_same: bool,
	pub other_size: u8,
	pub status: [Vec<String>; 2],
	pub search: crate::settings::DockSearch,
	pub start_main_only: bool,
	pub autohide: bool,
	pub opaque: bool,
	pub window_titles: bool,
	pub opacity: Option<u8>,
	pub app_theme: bool,
	pub theme_solid: bool,
	pub popup_no_glass: bool,
	pub radius: u8,
	pub edge_gap: u8,
	pub icon_gap: u8,
	pub magnify: crate::settings::DockMagnify,
	pub text_color: Option<u32>,
	pub app_icon: Option<String>,
}

pub fn follows_app_theme(s: &Settings) -> bool {
	s.dock_bar_app_theme && !s.dock_unified && s.dock_backdrop_always && s.dock_maximized_backdrop.is_on()
}

impl Prefs {
	pub fn of(s: &Settings) -> Prefs {

		let AppTheme = follows_app_theme(s);
		fw_win::dock::preview::set_magnify_peak(s.dock_hover().strength().peak());
		Prefs {
			reserve: s.dock_reserve,
			maximized_backdrop: if s.dock_unified { crate::settings::DockMaximizedBackdrop::Off } else { s.dock_maximized_backdrop },
			backdrop_always: s.dock_backdrop_always && !s.dock_unified,
			hide_maximized: s.dock_backdrop_hide_maximized,
			position: s.dock_position.edge(),
			city: s.dock_weather_city.trim().to_string(),
			location: s.dock_weather_location,
			fahrenheit: s.dock_weather_fahrenheit,
			size: s.dock_size,
			all_monitors: s.dock_all_monitors,
			apps_where: s.dock_apps_where,
			pins_left: s.dock_pins_left,
			pins_main_only: s.dock_pins_main_only,
			all_desktops: s.dock_all_desktops,
			apps_left: s.dock_apps_left,
			left_centre: (s.dock_left_centre || s.dock_apps_left).then_some(s.dock_left_centre_space),
			unified: s.dock_unified,
			merge_left: (s.dock_merge_left || s.dock_unified) && !(s.dock_backdrop_always && !s.dock_unified),
			side_tall: s.dock_side_tall,
			side_same: s.dock_side_same,
			side_size: s.dock_side_size,
			other_same: s.dock_other_same,
			other_size: s.dock_other_size,
			status: [s.dock_status_order.clone(), s.dock_status_hidden.clone()],
			search: s.dock_search,
			start_main_only: s.dock_start_main_only,
			autohide: s.dock_autohide,
			opaque: s.dock_opaque || s.dock_performance,
			window_titles: super::thin::titles_wanted(s),
			opacity: s.dock_opacity.map(|v| v.min(100)),
			app_theme: AppTheme,
			theme_solid: AppTheme
				&& (s.theme == crate::settings::ThemePref::Black
					|| s.backdrop == crate::settings::BackdropPref::Solid
					|| s.dock_maximized_backdrop == crate::settings::DockMaximizedBackdrop::Solid),
			popup_no_glass: AppTheme && s.backdrop != crate::settings::BackdropPref::Glass,
			radius: s.dock_corner_radius,
			edge_gap: s.dock_edge_gap,
			icon_gap: s.dock_icon_gap,
			magnify: s.dock_hover(),
			text_color: fw_win::accent::parse_hex(&s.dock_text_color),
			app_icon: s.app_icon.clone(),
		}

	}

	pub fn effective_plain(&self) -> bool {
		self.opaque || self.theme_solid
	}

	pub fn reserves(&self) -> bool {
		self.reserve && !self.autohide
	}

	fn size_for(&self, Home: bool) -> super::size_pref::DockSizePref {
		super::size_pref::monitor_size(self.size, self.other_same, self.other_size, Home)
	}

	fn one_bar(&self) -> bool {
		self.reserve && self.backdrop_always && !self.hide_maximized && !self.theme_solid && self.maximized_backdrop == crate::settings::DockMaximizedBackdrop::MergeBar
	}

	fn start_space(&self, Unit: f32, SideUnit: f32) -> Option<f32> {

		let Space = f32::from(self.left_centre?);
		Some(if Space == 0.0 && self.one_bar() { -(touch_overlap_px(Unit, SideUnit) as f32) / Unit.max(0.01) } else { Space })

	}
}

fn touch_overlap_px(Unit: f32, SideUnit: f32) -> i32 {
	((plan::SIDE_PAD * SideUnit).min(layout::DOCK_PADDING * Unit).floor() as i32 - 2).max(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Changes {
	pub reserve: bool,
	pub city: bool,
	pub weather_unit: bool,
	pub size: bool,
	pub monitors: bool,
	pub apps: bool,
	pub side: bool,
	pub side_size: bool,
	pub status: bool,
	pub search: bool,
	pub autohide: bool,
	pub opaque: bool,
	pub magnify: bool,
	pub opacity: bool,
	pub position: bool,
	pub app_icon: bool,
	pub unified: bool,
}

pub fn changes(Old: &Prefs, New: &Prefs) -> Changes {
	Changes {
		reserve: Old.reserve != New.reserve || Old.position != New.position || Old.edge_gap != New.edge_gap,
		city: Old.city != New.city || Old.location != New.location,
		weather_unit: Old.fahrenheit != New.fahrenheit,
		size: Old.size != New.size || Old.position != New.position || Old.other_same != New.other_same || Old.other_size != New.other_size,
		monitors: Old.all_monitors != New.all_monitors,
		apps: Old.apps_where != New.apps_where || Old.pins_left != New.pins_left || Old.pins_main_only != New.pins_main_only || Old.all_desktops != New.all_desktops || Old.window_titles != New.window_titles || Old.icon_gap != New.icon_gap,
		side: Old.side_tall != New.side_tall || Old.radius != New.radius || Old.edge_gap != New.edge_gap || Old.position != New.position || Old.apps_left != New.apps_left || Old.left_centre != New.left_centre || Old.one_bar() != New.one_bar(),
		side_size: Old.side_same != New.side_same || Old.side_size != New.side_size,
		status: Old.status != New.status || Old.position != New.position,
		search: Old.search != New.search || Old.start_main_only != New.start_main_only || Old.position != New.position,
		autohide: Old.autohide != New.autohide,
		opaque: Old.effective_plain() != New.effective_plain(),
		magnify: Old.magnify != New.magnify,
		opacity: Old.opacity != New.opacity,
		position: Old.position != New.position,
		app_icon: Old.app_icon != New.app_icon,
		unified: Old.unified != New.unified,
	}
}

pub fn file_changed(Before: Option<SystemTime>, Now: Option<SystemTime>) -> bool {
	Before != Now
}

struct Placed {
	kind: Kind,
	handle: AnyWindowHandle,
	hwnd: isize,
	glass: Rc<RefCell<IslandGlass>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geo {
	pub scale: f32,
	pub unit: f32,
	pub side_unit: f32,
	pub islands: Islands,
	pub placements: Placements,
	pub growth_px: i32,
	pub merged: bool,
	pub area_width: i32,
}

impl Geo {
	pub fn placement(&self, kind: Kind) -> Placement {
		match kind {
			Kind::Left => self.placements.left,
			Kind::Middle => self.placements.middle,
			Kind::Right => self.placements.right,
		}
	}

	pub fn glass(&self, kind: Kind) -> Rect {
		self.placement(kind).glass
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Insets {
	pub margins: [f32; 4],
	pub growth: f32,
}

impl Insets {
	pub fn of(Geo: &Geo, kind: Kind) -> Insets {

		let M = Geo.placement(kind).margins();
		Insets { margins: M.map(|v| v as f32 / Geo.scale), growth: Geo.growth_px as f32 / Geo.scale }

	}

	pub fn assumed(kind: Kind, Size: f32) -> Insets {

		let Shadow = layout::shadow_on();
		let (Edge, Head) = (if Shadow { layout::SHADOW_MARGIN } else { layout::EDGE_MARGIN }, layout::window_headroom(Shadow));
		let (Side, Top) = match kind {
			Kind::Middle => (Edge + layout::MIDDLE_RESERVE, Head),
			_ => (Edge, Edge),
		};
		let Grow = if kind == Kind::Middle { layout::MIDDLE_RESERVE } else { 0.0 };
		Insets { margins: [Side * Size, Top * Size, Side * Size, Edge * Size], growth: Grow * Size }

	}
}

pub fn insets_on(Mon: MonId, kind: Kind, Cx: &App) -> Insets {

	let Some((Geo, drop)) = Cx.try_global::<Host>().and_then(|H| H.dock(Mon)).and_then(|D| D.geo.map(|G| (G, D.side_drop))) else {
		return Insets::assumed(kind, if kind == Kind::Middle { size_on(Mon, Cx) } else { side_size_on(Mon, Cx) });
	};
	let mut Insets = Insets::of(&Geo, kind);
	if kind != Kind::Middle {
		Insets.margins[if vertical(Cx) { 0 } else { 1 }] += drop as f32 / Geo.scale;
	}
	Insets

}

struct Dock {
	id: MonId,
	name: Option<String>,
	monitor: MonitorInfo,
	placed: Vec<Placed>,
	left: Option<Entity<LeftIsland>>,
	middle: Option<Entity<MiddleIsland>>,
	right: Option<Entity<RightIsland>>,
	widths: Widths,
	geo: Option<Geo>,
	content: Content,
	left_pins: usize,
	fullscreen: bool,
	fullscreen_since: Option<Instant>,
	peek_until: Option<Instant>,
	region: Option<Vec<hit::Part>>,
	side_drop: i32,
	told_bands: Vec<i32>,
	tucked: bool,
	inside_at: Option<Instant>,
	slide_gen: u32,
	sliding: bool,
	slide_each: Vec<(isize, f32)>,
	edge_since: Option<Instant>,
	live_middle_glass: Option<Rect>,
	right_shift: (i32, i32),
	slide_offset: (i32, i32),
}

impl Dock {
	fn placed_of(&self, kind: Kind) -> Option<&Placed> {
		self.placed.iter().find(|P| P.kind == kind)
	}
}

pub struct Host {
	system: Option<DockSystem>,
	docks: Vec<Dock>,
	next_id: u32,
	active: MonId,
	clock_width: f32,
	prefs: Prefs,
	settings_stamp: Option<SystemTime>,
	switch_on: bool,
	started: Instant,
	live: SizeLive,
	secondary_watch: Option<Task<()>>,
	autohide_watch: Option<Task<()>>,
	last_primary: Option<MonitorInfo>,
	wake_gen: u64,
	tone_watch: Option<Task<()>>,
}

impl Global for Host {}

impl Host {
	fn now_ms(&self) -> u64 {
		self.started.elapsed().as_millis() as u64
	}

	fn dock(&self, Mon: MonId) -> Option<&Dock> {
		self.docks.iter().find(|D| D.id == Mon)
	}

	fn dock_mut(&mut self, Mon: MonId) -> Option<&mut Dock> {
		self.docks.iter_mut().find(|D| D.id == Mon)
	}

	fn home(&self) -> &Dock {
		&self.docks[0]
	}

	fn active_dock(&self) -> &Dock {
		self.dock(self.active).unwrap_or_else(|| self.home())
	}

	fn area_of(&self, Dock: &Dock) -> Option<(MonitorInfo, Rect)> {
		if Dock.id.is_home() {
			self.system.as_ref().and_then(|s| s.placement_area()).or_else(|| fw_win::dock::primary_monitor().map(|M| (M, M.work)))
		} else {
			Some(secondary_area(Dock.monitor, self.prefs.position, &Dock.told_bands))
		}
	}

	fn area(&self) -> Option<(MonitorInfo, Rect)> {
		self.area_of(self.home())
	}

	fn compute_geo(&self, Dock: &Dock) -> Option<Geo> {
		self.compute_geo_for(Dock, Dock.geo.map_or(self.prefs.merge_left, |G| G.merged))
	}

	fn compute_geo_for(&self, Dock: &Dock, Merged: bool) -> Option<Geo> {

		let (Mon, Area) = self.area_of(Dock)?;
		let Size = fitted_factor(&self.prefs, &Mon, Dock.id.is_home());
		let SideSize = fitted_side_factor(&self.prefs, &Mon, Dock.id.is_home());
		Some(geo_for(&Mon, Area, Dock.widths, Size, SideSize, self.prefs.side_tall, self.prefs.apps_left, self.prefs.start_space(fw_win::dock::size::unit(Mon.scale(), Size), fw_win::dock::size::unit(Mon.scale(), SideSize)), self.prefs.position, self.prefs.unified, Merged))

	}

	fn scale_size_of(&self, Dock: &Dock) -> Option<(f32, f32)> {

		let (Mon, _) = self.area_of(Dock)?;
		Some((Mon.scale(), fitted_factor(&self.prefs, &Mon, Dock.id.is_home())))

	}

	fn scale_side_size_of(&self, Dock: &Dock) -> Option<(f32, f32)> {

		let (Mon, _) = self.area_of(Dock)?;
		Some((Mon.scale(), fitted_side_factor(&self.prefs, &Mon, Dock.id.is_home())))

	}

	fn content_of(&self, Dock: &Dock) -> Content {

		if Dock.id.is_home() {
			return Content::HOME;
		}
		let Some((Mon, Area)) = self.area_of(Dock) else { return Dock.content };
		let Unit = fw_win::dock::size::unit(Mon.scale(), fitted_factor(&self.prefs, &Mon, false)).max(0.01);
		let SideUnit = fw_win::dock::size::unit(Mon.scale(), fitted_side_factor(&self.prefs, &Mon, false)).max(0.01);
		let Vertical = self.prefs.position == DockEdge::Right;
		let (LeftField, RightWithBell) = plan::secondary_lengths(Vertical, Search::Field, self.clock_width, true);
		let (LeftButton, _) = plan::secondary_lengths(Vertical, Search::Button, self.clock_width, true);
		let Pins = super::left::pins_extra(Dock.left_pins);
		let (LeftField, LeftButton) = (LeftField + Pins, LeftButton + Pins);
		monitors::content(
			false,
			&Wants {
				area: layout::edge_axes(Area, self.prefs.position).width() as f32 / SideUnit,
				left_field: LeftField,
				left_button: LeftButton,
				right_with_bell: RightWithBell,
				middle: Dock.widths.middle * (Unit / SideUnit),
			},
		)

	}

	fn has_secondary(&self) -> bool {
		self.docks.len() > 1
	}
}

fn secondary_area(Monitor: MonitorInfo, Edge: DockEdge, Told: &[i32]) -> (MonitorInfo, Rect) {

	let Area = monitors::placement_area(layout::edge_axes(Monitor.rect, Edge), layout::edge_axes(Monitor.work, Edge), Told);
	(Monitor, layout::edge_axes(Area, Edge))

}

fn geo_for(Mon: &MonitorInfo, Area: Rect, Widths: Widths, Size: f32, SideSize: f32, SideTall: bool, AppsLeft: bool, LeftCentre: Option<f32>, Edge: DockEdge, Unified: bool, Merged: bool) -> Geo {

	let Scale = Mon.scale();
	let Unit = fw_win::dock::size::unit(Scale, Size);
	let SideUnit = fw_win::dock::size::unit(Scale, SideSize);
	let SideTall = SideTall || Unified || Edge == DockEdge::Right;
	let islands = if Merged { layout::two_islands_on_edge(Area, Unit, SideUnit, Widths, SideTall, Edge, AppsLeft) }
		else { layout::islands_sized_on_edge(Area, Unit, SideUnit, Widths, SideTall, Edge, AppsLeft, LeftCentre) };
	let islands = if Unified { layout::joined_centred(islands, Area, Unit, Edge) } else { islands };
	Geo {
		scale: Scale,
		unit: Unit,
		side_unit: SideUnit,
		islands,
		placements: layout::placements_on_edge(&islands, Mon.rect, Unit, layout::shadow_on(), Edge),
		growth_px: layout::growth_room_on_edge(&islands, Unit, Edge),
		merged: Merged,
		area_width: layout::edge_axes(Area, Edge).width(),
	}

}

fn fitted_factor(Prefs: &Prefs, Mon: &MonitorInfo, Home: bool) -> f32 {
	size_live::factor(size_live::fit_to_width(Prefs.size_for(Home).permille(), layout::edge_axes(Mon.work, Prefs.position).width() as f32 / Mon.scale()))
}

fn fitted_side_factor(Prefs: &Prefs, Mon: &MonitorInfo, Home: bool) -> f32 {

	if Prefs.unified {
		return fitted_factor(Prefs, Mon, Home);
	}
	let Permille = super::size_pref::side_permille(Prefs.side_same, Prefs.side_size, Prefs.size_for(Home));
	size_live::factor(size_live::fit_to_width(Permille, layout::edge_axes(Mon.work, Prefs.position).width() as f32 / Mon.scale()))

}

pub fn dock_edge(Cx: &App) -> DockEdge {
	Cx.try_global::<Host>().map_or_else(|| Cx.try_global::<Settings>().map_or(DockEdge::Bottom, |s| s.dock_position.edge()), |H| H.prefs.position)
}

pub(crate) fn secondary_dock_monitors(Cx: &App) -> Vec<String> {
	Cx.try_global::<Host>()
		.map(|H| H.docks.iter().filter_map(|D| D.name.clone()).collect())
		.unwrap_or_default()
}

pub fn start_in_middle(Cx: &App) -> bool {
	Cx.try_global::<Host>().is_some_and(|H| H.prefs.left_centre.is_some() && !H.prefs.apps_left && H.prefs.position == DockEdge::Bottom)
}

pub fn vertical(Cx: &App) -> bool {
	dock_edge(Cx) == DockEdge::Right
}

pub fn size_drag_active(Cx: &App) -> bool {
	Cx.try_global::<Host>().is_some_and(|H| H.live.dragging())
}

fn host_mut(Cx: &mut App) -> Option<&mut Host> {
	if Cx.has_global::<Host>() { Some(Cx.global_mut::<Host>()) } else { None }
}

pub fn visible_glass_rect(kind: Kind, Cx: &App) -> Option<Rect> {

	let H = Cx.try_global::<Host>()?;
	visible_glass_rect_on(H.active_dock().id, kind, Cx)

}

fn shift_rect(R: Rect, D: (i32, i32)) -> Rect {
	Rect::new(R.left + D.0, R.top + D.1, R.right + D.0, R.bottom + D.1)
}

pub fn unified_solid(Cx: &App) -> bool {
	Cx.try_global::<Host>().is_some_and(|H| H.prefs.unified && (H.prefs.effective_plain() || !crate::settings::glass_available()))
}

pub fn visible_glass_rect_on(Mon: MonId, kind: Kind, Cx: &App) -> Option<Rect> {

	let D = Cx.try_global::<Host>()?.dock(Mon)?;
	let G = D.geo?;
	(kind != Kind::Left || !G.merged).then(|| {
		let R = G.glass(kind);
		if kind == Kind::Right && D.right_shift != (0, 0) {
			shift_rect(R, D.right_shift)
		} else {
			R
		}
	})

}

pub fn popup_glass_rect_on(Mon: MonId, Cx: &App) -> Option<Rect> {

	let (Glass, Unit, Edge) = (visible_glass_rect_on(Mon, Kind::Middle, Cx)?, dock_unit_on(Mon, Cx)?, dock_edge(Cx));
	let Titles = super::thin::window_titles();
	let Sq = if Titles { Squeeze::at(0.0) } else { super::thin::squeeze(Mon, Cx) };
	let StaysLow = Titles || super::thin::keep_thin_on_hover(Mon, Cx);
	Some(layout::edge_axes(fw_win::dock::thin::popup_glass(layout::edge_axes(Glass, Edge), StaysLow, &Sq, Unit), Edge))

}

pub fn dock_away_on(Mon: MonId, Cx: &App) -> bool {
	Cx.try_global::<Host>().and_then(|H| H.dock(Mon)).is_some_and(|D| D.tucked || D.fullscreen)
}

pub fn dock_frame_visible_on(Mon: MonId, Cx: &App) -> bool {
	Cx.try_global::<Host>().and_then(|H| H.dock(Mon)).is_none_or(|D| dock_frame_visible(D.tucked, D.fullscreen, D.sliding))
}

fn dock_frame_visible(Tucked: bool, Fullscreen: bool, Sliding: bool) -> bool {
	Sliding || (!Tucked && !Fullscreen)
}

fn notify_right_island(Mon: MonId, Cx: &mut App) {
	if let Some(Right) = right_island_on(Mon, Cx) {
		Right.update(Cx, |_, Cx| Cx.notify());
	}
}

pub fn current_glass_rect_on(Mon: MonId, kind: Kind, Cx: &App) -> Option<Rect> {

	let Dock = Cx.try_global::<Host>()?.dock(Mon)?;
	let Glass = visible_glass_rect_on(Mon, kind, Cx)?;
	Some(if kind == Kind::Middle { Glass } else { layout::edge_axes(lowered_rect(layout::edge_axes(Glass, dock_edge(Cx)), Dock.side_drop), dock_edge(Cx)) })

}

pub fn current_glass_rect(kind: Kind, Cx: &App) -> Option<Rect> {
	current_glass_rect_on(active(Cx), kind, Cx)
}

pub(super) fn leading_is_merged(Mon: MonId, Cx: &App) -> bool {
	Cx.try_global::<Host>().and_then(|H| H.dock(Mon)).and_then(|D| D.geo).is_some_and(|G| G.merged)
}

pub(super) fn leading_kind(Cx: &App) -> Kind {
	if leading_is_merged(active(Cx), Cx) { Kind::Middle } else { Kind::Left }
}

pub(super) fn left_width_on(Mon: MonId, Cx: &App) -> Option<f32> {
	Cx.try_global::<Host>().and_then(|H| H.dock(Mon)).map(|D| D.widths.left)
}

pub(super) fn leading_width_on(Mon: MonId, Cx: &App) -> f32 {

	let Some(D) = Cx.try_global::<Host>().and_then(|H| H.dock(Mon)) else { return 0.0 };
	let Some(G) = D.geo.filter(|G| G.merged) else { return 0.0 };
	let Width = layout::edge_axes(G.glass(Kind::Middle), dock_edge(Cx)).width() as f32 / G.unit;
	plan::leading_width(D.widths.left, D.widths.middle, Width)

}

pub(super) fn start_anchor(Cx: &App) -> Option<Rect> {

	let Mon = active(Cx);
	let kind = leading_kind(Cx);
	let Glass = visible_glass_rect_on(Mon, kind, Cx)?;
	if kind == Kind::Left { return Some(Glass); }
	Some(plan::leading_rect(Glass, dock_edge(Cx), leading_width_on(Mon, Cx), dock_unit_on(Mon, Cx)?))

}

pub fn full_glass_span_on(Mon: MonId, Cx: &App) -> Option<Rect> {

	let host = Cx.try_global::<Host>()?;
	let Geo = host.dock(Mon)?.geo?;
	let Edge = host.prefs.position;
	let Axes = |R| layout::edge_axes(R, Edge);
	let Logical = Islands { left: Axes(Geo.islands.left), middle: Axes(Geo.islands.middle), right: Axes(Geo.islands.right) };
	Some(Axes(full_glass_span(&Logical, host.prefs.side_tall || Edge == DockEdge::Right)))

}

fn full_glass_span(islands: &Islands, SideTall: bool) -> Rect {
	if SideTall {
		let Left = if islands.left.width() == 0 && islands.left.height() == 0 { islands.middle.left } else { islands.left.left };
		Rect { left: Left, right: islands.right.right, ..islands.middle }
	} else { islands.middle }
}

pub fn side_height_on(Mon: MonId, Cx: &App) -> f32 {

	let Some(host) = Cx.try_global::<Host>() else { return layout::SIDE_HEIGHT };
	match host.dock(Mon).and_then(|D| D.geo.map(|G| (G, D.side_drop))) {
		Some((G, drop)) => (layout::edge_axes(G.glass(Kind::Right), host.prefs.position).height() - drop) as f32 / G.side_unit.max(0.01),
		None => layout::side_height(host.prefs.side_tall),
	}

}

pub fn monitor_work(Cx: &App) -> Option<(f32, Rect)> {

	let H = Cx.try_global::<Host>()?;
	let (Mon, _) = H.area_of(H.active_dock())?;
	Some((Mon.scale(), Mon.work))

}

pub fn home_work(Cx: &App) -> Option<(f32, Rect)> {

	let (Mon, _) = Cx.try_global::<Host>()?.area()?;
	Some((Mon.scale(), Mon.work))

}

pub fn dock_unit_on(Mon: MonId, Cx: &App) -> Option<f32> {
	Cx.try_global::<Host>()?.dock(Mon)?.geo.map(|G| G.unit)
}

pub fn side_unit(Cx: &App) -> Option<f32> {

	let H = Cx.try_global::<Host>()?;
	H.active_dock().geo.map(|G| G.side_unit)

}

pub fn side_unit_on(Mon: MonId, Cx: &App) -> Option<f32> {
	Cx.try_global::<Host>()?.dock(Mon)?.geo.map(|G| G.side_unit)
}

pub fn weather_room(Cx: &App) -> Option<(f32, f32, f32)> {

	let host = Cx.try_global::<Host>()?;
	let Home = host.home();
	let Geo = Home.geo?;
	let U = if Geo.merged { Geo.unit } else { Geo.side_unit }.max(0.01);
	Some((Geo.area_width as f32 / U, Home.widths.right * Geo.side_unit / U, Home.widths.middle * Geo.unit / U))

}

pub fn home_island_window(kind: Kind, Cx: &App) -> Option<(AnyWindowHandle, isize)> {
	Cx.try_global::<Host>()?.home().placed_of(kind).map(|P| (P.handle, P.hwnd))
}

pub fn island_window_on(Mon: MonId, kind: Kind, Cx: &App) -> Option<(AnyWindowHandle, isize)> {
	Cx.try_global::<Host>()?.dock(Mon)?.placed_of(kind).map(|P| (P.handle, P.hwnd))
}

pub fn active_left_glass(Cx: &App) -> Option<(MonId, Rc<RefCell<IslandGlass>>)> {

	let H = Cx.try_global::<Host>()?;
	let D = H.active_dock();
	Some((D.id, D.placed_of(Kind::Left)?.glass.clone()))

}

pub fn island_glass(kind: Kind, Cx: &App) -> Option<Rc<RefCell<IslandGlass>>> {

	let H = Cx.try_global::<Host>()?;
	H.active_dock().placed_of(kind).map(|P| P.glass.clone())

}

pub fn right_island_on(Mon: MonId, Cx: &App) -> Option<Entity<RightIsland>> {
	Cx.try_global::<Host>()?.dock(Mon)?.right.clone()
}

pub fn right_islands(Cx: &App) -> Vec<Entity<RightIsland>> {
	Cx.try_global::<Host>().map(|H| H.docks.iter().filter_map(|D| D.right.clone()).collect()).unwrap_or_default()
}

pub fn left_islands(Cx: &App) -> Vec<Entity<LeftIsland>> {
	Cx.try_global::<Host>().map(|H| H.docks.iter().filter_map(|D| D.left.clone()).collect()).unwrap_or_default()
}

pub fn left_island_on(Mon: MonId, Cx: &App) -> Option<Entity<LeftIsland>> {
	Cx.try_global::<Host>()?.dock(Mon)?.left.clone()
}

pub fn is_island_window(Hwnd: isize, Cx: &App) -> bool {
	Cx.try_global::<Host>().is_some_and(|H| H.docks.iter().any(|D| D.placed.iter().any(|P| P.hwnd == Hwnd)))
}

pub(super) fn middle_island_on(Mon: MonId, Cx: &App) -> Option<Entity<MiddleIsland>> {
	Cx.try_global::<Host>()?.dock(Mon)?.middle.clone()
}

pub(super) fn monitor_name_on(Mon: MonId, Cx: &App) -> Option<String> {
	Cx.try_global::<Host>()?.dock(Mon)?.name.clone()
}

pub(super) fn middle_islands(Cx: &App) -> Vec<(MonId, Entity<MiddleIsland>)> {
	Cx.try_global::<Host>().map(|H| H.docks.iter().filter_map(|D| D.middle.clone().map(|M| (D.id, M))).collect()).unwrap_or_default()
}

pub fn is_fullscreen(Cx: &App) -> bool {
	Cx.try_global::<Host>().is_some_and(|H| H.active_dock().fullscreen)
}

pub fn is_peeking(Cx: &App) -> bool {
	Cx.try_global::<Host>().is_some_and(|H| H.active_dock().peek_until.is_some())
}

pub fn any_fullscreen(Cx: &App) -> bool {
	Cx.try_global::<Host>().is_some_and(|H| H.docks.iter().any(|D| D.fullscreen))
}

pub fn content_on(Mon: MonId, Cx: &App) -> Content {
	Cx.try_global::<Host>().and_then(|H| H.dock(Mon)).map_or(Content::HOME, |D| D.content)
}

pub fn size_on(Mon: MonId, Cx: &App) -> f32 {
	env_on(Mon, Cx).size
}

pub fn side_size_on(Mon: MonId, Cx: &App) -> f32 {

	let Some(H) = Cx.try_global::<Host>() else { return size_on(Mon, Cx) };
	if H.prefs.side_same || H.prefs.unified {
		return size_on(Mon, Cx);
	}
	H.dock(Mon)
		.and_then(|D| H.scale_side_size_of(D))
		.map_or_else(|| fw_win::dock::size::sane(size_live::factor(super::size_pref::side_permille(H.prefs.side_same, H.prefs.side_size, H.prefs.size_for(Mon.is_home())))), |(_, s)| fw_win::dock::size::sane(s))

}

pub fn env_on(Mon: MonId, Cx: &App) -> Env {

	let Env = Cx.try_global::<Env>().copied().unwrap_or_else(|| Env::read_sized(1.0, 1.0));
	if Mon.is_home() {
		return Env;
	}
	let Some(H) = Cx.try_global::<Host>() else { return Env };
	match H.dock(Mon).and_then(|D| H.scale_size_of(D)) {
		Some((Scale, Size)) => Env { scale: if Scale > 0.0 { Scale } else { 1.0 }, size: fw_win::dock::size::sane(Size), ..Env },
		None => Env,
	}

}

pub fn dock_monitors(Cx: &App) -> Vec<(MonId, MonitorInfo)> {

	let Some(H) = Cx.try_global::<Host>() else { return Vec::new() };
	H.docks.iter().filter_map(|D| H.area_of(D).map(|(M, _)| (D.id, M))).collect()

}

pub fn apps_rule(Mon: MonId, Cx: &App) -> (monitors::AppsWhere, isize) {

	let Some(H) = Cx.try_global::<Host>() else { return (monitors::AppsWhere::Everywhere, 0) };
	let Handle = H.dock(Mon).and_then(|D| H.area_of(D)).map_or(0, |(M, _)| M.handle);
	monitors::rule_for(H.docks.len(), H.prefs.apps_where.rule_on(Mon == MonId::HOME), Handle)

}

pub fn dock_count(Cx: &App) -> usize {
	Cx.try_global::<Host>().map_or(1, |H| H.docks.len())
}

pub fn monitor_at_pointer(Cx: &App) -> MonId {

	let Pointer = fw_win::dock::zoomwatch::pointer().map(|(X, Y, _)| (X, Y));
	let Rects: Vec<(MonId, Rect)> = dock_monitors(Cx).into_iter().map(|(Id, M)| (Id, M.rect)).collect();
	monitors::panel_target(None, Pointer, &Rects, &MonId::HOME)

}

pub fn active(Cx: &App) -> MonId {
	Cx.try_global::<Host>().map_or(MonId::HOME, |H| H.active_dock().id)
}

pub fn set_active(Mon: MonId, Cx: &mut App) {

	if super::panel::is_open(Cx) {
		return;
	}
	force_active(Mon, Cx);

}

pub fn claim_active(Mon: MonId, Cx: &mut App) -> bool {

	set_active(Mon, Cx);
	active(Cx) == Mon

}

pub(super) fn is_fullscreen_on(Mon: MonId, Cx: &App) -> bool {
	Cx.try_global::<Host>().and_then(|H| H.dock(Mon)).is_some_and(|D| D.fullscreen)
}

pub(super) fn force_active(Mon: MonId, Cx: &mut App) {
	if let Some(H) = host_mut(Cx)
		&& H.dock(Mon).is_some()
	{
		H.active = Mon;
	}
}

pub fn island_box(Pal: Palette, Fallback: bool, Size: f32) -> Div {
	div()
		.size_full()
		.text_size(px(13. * Size))
		.text_color(Pal.text().hsla())
		.when(Fallback, |D| D.bg(Pal.fallback_fill().hsla()).rounded(px(radius() * Size)))
}

pub fn frame_palette(Glass: &RefCell<IslandGlass>, Window: &mut Window) -> (Palette, bool) {

	let Now = backdrop::now_ms();
	let (Pal, Settled, Fallback) = {
		let G = Glass.borrow();
		(G.palette(Now), G.tone_settled(Now), !G.merged() && !G.opacity_zero() && (G.fallback() || G.plain()))
	};
	if !Settled {
		Window.request_animation_frame();
	}
	(Pal, Fallback)

}

struct Frame<V: Render + 'static> {
	inner: Entity<V>,
	mon: MonId,
	kind: Kind,
	inset: bool,
}

impl<V: Render + 'static> Render for Frame<V> {
	fn render(&mut self, _window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let [L, T, R, B] = if self.inset { insets_on(self.mon, self.kind, Cx).margins } else { [0.0; 4] };
		div().size_full().pl(px(L)).pt(px(T)).pr(px(R)).pb(px(B)).child(self.inner.clone())

	}
}

pub(super) fn on_message_loop(Cx: &App, Job: impl FnOnce() + 'static) {
	Cx.foreground_executor()
		.spawn(async move {
			Job();
		})
		.detach();
}

pub fn set_width(Mon: MonId, kind: Kind, Width: f32, Cx: &mut App) -> bool {

	let Some(host) = host_mut(Cx) else { return false };
	let Some(Dock) = host.dock_mut(Mon) else { return false };
	let Slot = match kind {
		Kind::Left => &mut Dock.widths.left,
		Kind::Middle => &mut Dock.widths.middle,
		Kind::Right => &mut Dock.widths.right,
	};
	if (*Slot - Width).abs() < 0.5 {
		return true;
	}
	*Slot = Width;
	request_layout(Cx);
	true

}

pub fn set_left_pins(Mon: MonId, N: usize, Cx: &mut App) -> bool {

	let Some(host) = host_mut(Cx) else { return false };
	let Some(Dock) = host.dock_mut(Mon) else { return false };
	if Dock.left_pins == N {
		return true;
	}
	Dock.left_pins = N;
	request_layout(Cx);
	true

}

struct Job {
	hwnd: isize,
	window: Rect,
	parts: Option<Vec<hit::Part>>,
}

fn rest_parts(Pl: &Placement, Unit: f32) -> Vec<hit::Part> {
	side_parts(Pl, Unit, 0, DockEdge::Bottom)
}

fn side_parts(Pl: &Placement, Unit: f32, drop: i32, Edge: DockEdge) -> Vec<hit::Part> {
	side_parts_for(Pl, Unit, drop, Edge, false)
}

fn side_parts_for(Pl: &Placement, Unit: f32, drop: i32, Edge: DockEdge, SquareLeading: bool) -> Vec<hit::Part> {

	let G = lowered_on_edge(Pl.glass_in_window(), drop, Edge);
	let R = layout::px(radius(), Unit) as f32;
	let Extra: Vec<[f32; 4]> = if SquareLeading {
		let Strip = if Edge == DockEdge::Right {
			[G[0], G[1], G[2], R.min(G[3] * 0.5)]
		} else {
			[G[0], G[1], R.min(G[2] * 0.5), G[3]]
		};
		vec![Strip]
	} else {
		Vec::new()
	};
	hit::parts(G, R, &Extra, Pl.window.width(), Pl.window.height())

}

fn lowered(Glass: [f32; 4], drop: i32) -> [f32; 4] {

	let D = (drop as f32).clamp(0.0, Glass[3].max(0.0));
	[Glass[0], Glass[1] + D, Glass[2], Glass[3] - D]

}

fn lowered_on_edge(Glass: [f32; 4], drop: i32, Edge: DockEdge) -> [f32; 4] {

	if Edge == DockEdge::Bottom { return lowered(Glass, drop); }
	let B = lowered([Glass[1], Glass[0], Glass[3], Glass[2]], drop);
	[B[1], B[0], B[3], B[2]]

}

fn lowered_rect(Glass: Rect, drop: i32) -> Rect {
	Rect { top: Glass.top + drop.clamp(0, Glass.height().max(0)), ..Glass }
}

#[cfg(test)]
pub fn side_drop(Tall: bool, FullPx: i32, Unit: f32, Sq: &Squeeze) -> i32 {
	side_drop_for(Tall, FullPx, Unit, Unit, Sq)
}

pub fn side_drop_for(Tall: bool, FullPx: i32, Unit: f32, SideUnit: f32, Sq: &Squeeze) -> i32 {

	if !Tall || Sq.is_full() {
		return 0;
	}
	let MinSide = layout::px(layout::SIDE_HEIGHT, SideUnit);
	let Now = (fw_win::dock::thin::glass_height_px(Sq, Unit, FullPx as f32).round() as i32).max(MinSide);
	(FullPx - Now).clamp(0, FullPx.max(0))

}

pub fn set_side_squeeze(Mon: MonId, Sq: &Squeeze, Cx: &mut App) {

	let SquareRight = unified_solid(Cx);
	let Some(host) = host_mut(Cx) else { return };
	let Edge = host.prefs.position;
	let Unified = host.prefs.unified;
	let Tall = Unified || (host.prefs.side_tall && Edge != DockEdge::Right);
	let Some(Dock) = host.dock_mut(Mon) else { return };
	let Some(Geo) = Dock.geo else { return };
	let drop = side_drop_for(Tall, layout::edge_axes(Geo.glass(Kind::Right), Edge).height(), Geo.unit, Geo.side_unit, Sq);
	if drop == Dock.side_drop {
		return;
	}
	Dock.side_drop = drop;
	let Jobs: Vec<(isize, Rc<RefCell<IslandGlass>>, [f32; 4], Vec<hit::Part>)> = Dock
		.placed
		.iter()
		.filter(|P| P.kind != Kind::Middle)
		.map(|P| {
			let Pl = Geo.placement(P.kind);
			(P.hwnd, P.glass.clone(), lowered_on_edge(Pl.glass_in_window(), drop, Edge), side_parts_for(&Pl, Geo.side_unit, drop, Edge, SquareRight && P.kind == Kind::Right))
		})
		.collect();
	let (Left, Right) = (Dock.left.clone(), Dock.right.clone());
	Cx.spawn(async move |Cx| {
		for (Hwnd, Glass, Shape, Parts) in Jobs {
			hit::set_region(Hwnd, &Parts);
			Glass.borrow_mut().set_shape(Shape);
		}
		Cx.update(|Cx| {
			if let Some(v) = &Left {
				v.update(Cx, |_, Cx| Cx.notify());
			}
			if let Some(v) = &Right {
				v.update(Cx, |_, Cx| Cx.notify());
			}
		});
	})
	.detach();
	super::corners::refresh(Cx);
	super::gaps::refresh(Cx);
	super::panel::side_glass_moved(Mon, Cx);
	if Cx.try_global::<Host>().is_some_and(|H| H.prefs.unified && !H.prefs.effective_plain()) {
		Cx.defer(super::band_backdrop::refresh);
	}

}

pub fn request_layout(Cx: &mut App) {

	let Squeezes: Vec<(MonId, Squeeze)> = Cx.try_global::<Host>().map(|H| H.docks.iter().map(|D| (D.id, super::thin::squeeze(D.id, Cx))).collect()).unwrap_or_default();
	let SquareRight = unified_solid(Cx);
	let Some(host) = host_mut(Cx) else { return };
	let Edge = host.prefs.position;
	let Unified = host.prefs.unified;
	let Tall = Unified || (host.prefs.side_tall && Edge != DockEdge::Right);
	let mut Jobs: Vec<(Job, bool)> = Vec::new();
	for (Id, Sq) in Squeezes {
		let Content = host.dock(Id).map(|D| host.content_of(D));
		let Some(Dock) = host.dock(Id) else { continue };
		let Some(Geo) = host.compute_geo(Dock) else { continue };
		if let Some(Dock) = host.dock_mut(Id) {
			if let Some(c) = Content {
				Dock.content = c;
			}
			Dock.geo = Some(Geo);
			let drop = side_drop_for(Tall, layout::edge_axes(Geo.glass(Kind::Right), Edge).height(), Geo.unit, Geo.side_unit, &Sq);
			Dock.side_drop = drop;
			if !Unified || Sq.is_full() {
				Dock.right_shift = (0, 0);
			}
			let Rshift = Dock.right_shift;
			let Place = !Dock.sliding;
			for P in &Dock.placed {
				let Pl = Geo.placement(P.kind);
				let Own = P.kind != Kind::Middle;
				if Own {
					P.glass.borrow_mut().set_shape(lowered_on_edge(Pl.glass_in_window(), drop, Edge));
				}
				let Win = if P.kind == Kind::Right && Rshift != (0, 0) { shift_rect(Pl.window, Rshift) } else { Pl.window };
				Jobs.push((Job { hwnd: P.hwnd, window: Win, parts: Own.then(|| side_parts_for(&Pl, Geo.side_unit, drop, Edge, SquareRight && P.kind == Kind::Right)) }, Place));
			}
			Dock.region = None;
			if Place {
				Dock.live_middle_glass = None;
			}
		}
	}
	on_message_loop(Cx, move || {
		for (J, Place) in Jobs {
			if Place {
				island::place(J.hwnd, J.window);
			}
			if let Some(Parts) = &J.parts {
				hit::set_region(J.hwnd, Parts);
			}
		}
	});
	Cx.refresh_windows();
	super::panel::layout_applied(Cx);
	super::thin::layout_applied(Cx);
	super::corners::refresh(Cx);
	super::gaps::refresh(Cx);
	super::band_backdrop::refresh(Cx);

}

pub fn set_middle_frame(Mon: MonId, Glass: &Rc<RefCell<IslandGlass>>, Shape: [f32; 4], Parts: Vec<hit::Part>, Cx: &mut App) {

	let (Hwnd, ShapeMoved) = {
		let G = Glass.borrow();
		(G.hwnd(), G.shape() != Shape)
	};
	if Hwnd == 0 {
		return;
	}
	let (RegionMoved, PillMoved, MoveRight) = {
		let Some(host) = host_mut(Cx) else { return };
		let Unified = host.prefs.unified;
		let UseGlassPill = Unified && !host.prefs.effective_plain() && crate::settings::glass_available();
		let Edge = host.prefs.position;
		let Some(Dock) = host.dock_mut(Mon) else { return };
		let Live = Dock.geo.map(|G| {
			let W = G.placement(Kind::Middle).window;
			Rect::new(
				W.left + Shape[0].round() as i32,
				W.top + Shape[1].round() as i32,
				W.left + (Shape[0] + Shape[2]).round() as i32,
				W.top + (Shape[1] + Shape[3]).round() as i32,
			)
		});
		let mut MoveRight: Option<(isize, Rect)> = None;
		if Unified {
			if let (Some(G), Some(LiveR)) = (Dock.geo, Live) {
				let RestM = layout::edge_axes(G.glass(Kind::Middle), Edge);
				let LiveM = layout::edge_axes(LiveR, Edge);
				let Delta = LiveM.right - RestM.right;
				let NextShift = if Edge == DockEdge::Right { (0, Delta) } else { (Delta, 0) };
				if NextShift != Dock.right_shift {
					Dock.right_shift = NextShift;
					if !Dock.sliding && !Dock.tucked && !Dock.fullscreen {
						if let Some(Rp) = Dock.placed_of(Kind::Right) {
							MoveRight = Some((Rp.hwnd, shift_rect(G.placement(Kind::Right).window, NextShift)));
						}
					}
				}
			}
		} else if Dock.right_shift != (0, 0) {
			Dock.right_shift = (0, 0);
			if !Dock.sliding && !Dock.tucked && !Dock.fullscreen {
				if let (Some(G), Some(Rp)) = (Dock.geo, Dock.placed_of(Kind::Right)) {
					MoveRight = Some((Rp.hwnd, G.placement(Kind::Right).window));
				}
			}
		}
		let PillMoved = UseGlassPill && Live.is_some() && (Dock.live_middle_glass != Live || MoveRight.is_some());
		if Live.is_some() {
			Dock.live_middle_glass = Live;
		}
		let RegionMoved = region_differs(Dock.region.as_deref(), &Parts);
		if RegionMoved {
			Dock.region = Some(Parts.clone());
		}
		(RegionMoved, PillMoved, MoveRight)
	};
	if !RegionMoved && !ShapeMoved && !PillMoved && MoveRight.is_none() {
		return;
	}
	let Glass = Glass.clone();
	on_message_loop(Cx, move || {
		if let Some((Rhwnd, Rwin)) = MoveRight {
			island::place(Rhwnd, Rwin);
		}
		if RegionMoved {
			hit::set_region(Hwnd, &Parts);
		}
		Glass.borrow_mut().set_shape(Shape);
	});
	if PillMoved {
		Cx.defer(super::band_backdrop::refresh);
	}

}

fn region_differs(Last: Option<&[hit::Part]>, Parts: &[hit::Part]) -> bool {
	Last != Some(Parts)
}

fn apply_visibility(Mon: MonId, Cx: &mut App) {

	let Leaving = host_mut(Cx).and_then(|H| H.dock_mut(Mon)).is_some_and(|D| slide_ends_hidden(D.sliding, D.tucked));
	let Stopped = if Leaving {
		None
	} else {
		host_mut(Cx).and_then(|H| H.dock_mut(Mon)).map(|D| {
			D.slide_gen = D.slide_gen.wrapping_add(1);
			std::mem::replace(&mut D.sliding, false)
		})
	};
	let Middle = host_mut(Cx).and_then(|H| H.dock_mut(Mon)).and_then(|D| D.middle.take());
	if let Some(Middle) = &Middle {
		Middle.update(Cx, |v, Cx| v.visibility_changed(Cx));
	}
	if let Some(Middle) = Middle
		&& let Some(H) = host_mut(Cx)
		&& let Some(D) = H.dock_mut(Mon)
	{
		D.middle = Some(Middle);
	}
	let Some(host) = Cx.try_global::<Host>() else { return };
	let Some(Dock) = host.dock(Mon) else { return };
	let Visible = !Dock.fullscreen && !Dock.tucked;
	let ForFullscreen = Dock.fullscreen;
	if log::log_enabled!(log::Level::Info) {
		let Seen = if ForFullscreen { fw_win::dock::fullscreen::seen_on(Dock.monitor.rect) } else { String::new() };
		log::info!("dock: {} on {}: full screen {ForFullscreen}, auto-hidden {} {Seen}", if Visible { "shown" } else { "hidden" }, Dock.name.as_deref().unwrap_or("the main monitor"), Dock.tucked);
	}
	let Hwnds: Vec<isize> = if Leaving { Vec::new() } else { Dock.placed.iter().map(|P| P.hwnd).collect() };
	let Home: Vec<(isize, Rect)> = if Stopped == Some(true) { island_windows(Dock) } else { Vec::new() };
	let PanelHere = host.active_dock().id == Mon;
	on_message_loop(Cx, move || {
		if !Visible {
			for H in &Hwnds {
				island::set_visible(*H, false);
			}
		}
		for (H, R) in Home {
			island::place(H, R);
		}
		if Visible {
			for H in Hwnds {
				island::set_visible(H, true);
			}
		}
	});
	if Visible {
		notify_right_island(Mon, Cx);
	}
	if ForFullscreen && PanelHere {
		super::panel::close(fw_win::dock::panel::CloseCause::FullScreen, Cx);
	}
	super::corners::refresh(Cx);
	super::gaps::refresh(Cx);
	super::band_backdrop::refresh(Cx);
	super::thin::sync_poller(Cx);

}

pub(super) fn backdrop_inputs(Cx: &App) -> Option<Vec<super::band_backdrop::MonInput>> {

	let host = Cx.try_global::<Host>()?;
	let Plain = host.prefs.effective_plain();
	let Unified = host.prefs.unified;
	let Style = if Unified {
		if Plain || !crate::settings::glass_available() {
			return None;
		}
		fw_win::dock::band_backdrop::Style::MergeBar
	} else {
		match host.prefs.maximized_backdrop {
			crate::settings::DockMaximizedBackdrop::Off => return None,
			_ if host.prefs.theme_solid => fw_win::dock::band_backdrop::Style::Solid,
			crate::settings::DockMaximizedBackdrop::MergeBar => fw_win::dock::band_backdrop::Style::MergeBar,
			crate::settings::DockMaximizedBackdrop::Blur => fw_win::dock::band_backdrop::Style::Blur,
			crate::settings::DockMaximizedBackdrop::Solid => fw_win::dock::band_backdrop::Style::Solid,
		}
	};
	let Always = host.prefs.backdrop_always;
	let HideMaximized = host.prefs.hide_maximized;
	let ReadPending = !Unified && (!Always || HideMaximized) && super::thin::is_read_pending(Cx);
	let SysDark = Cx.try_global::<Env>().is_none_or(|E| E.dark);
	let AppPal = host.prefs.app_theme.then(|| super::look::app_theme(SysDark));
	let Dark = AppPal.as_ref().map_or(SysDark, |P| P.dark);
	let SolidTheme = AppPal.as_ref().map(super::look::solid_bar_rgb);
	let Edge = host.prefs.position;
	let GlassAvail = crate::settings::glass_available();
	let UseGlass = match Style {
		fw_win::dock::band_backdrop::Style::MergeBar => !Plain && GlassAvail,
		fw_win::dock::band_backdrop::Style::Blur => GlassAvail,
		fw_win::dock::band_backdrop::Style::Solid => false,
	};
	let Mons = host.docks
		.iter()
		.filter_map(|D| {
			let Hwnds: Vec<isize> = D.placed.iter().map(|P| P.hwnd).collect();
			let BehindHwnd = fw_win::dock::band_backdrop::lowest_island(&Hwnds);
			let MiddleHwnd = D.placed_of(Kind::Middle).map_or(0, |P| P.hwnd);
			let (Mon, Area) = host.area_of(D).unwrap_or((D.monitor, D.monitor.rect));
			let (Scale, Size) = host.scale_size_of(D)?;
			let Unit = fw_win::dock::size::unit(Scale, Size);
			let Fallback = fw_win::dock::thin::reserved_thickness(Unit, super::thin::band_is_thin_on(D.id, Cx));
			let Band = fw_win::dock::band_backdrop::band_rect(Area, Mon.work, Edge, Fallback);
			let Maximized = (!Always || HideMaximized) && super::thin::is_maximized_on(D.id, Cx);
			let Stands = if HideMaximized { super::thin::is_zoomed_on(D.id, Cx) } else { Maximized };
			let Wanted = if Unified {
				fw_win::dock::band_backdrop::wanted_unified(D.fullscreen, D.tucked && !D.sliding)
			} else {
				fw_win::dock::band_backdrop::wanted(host.prefs.reserve, D.fullscreen, D.tucked, Stands, Always, HideMaximized)
			};
			let RestSide = |kind: Kind| {
				let G = D.geo?.glass(kind);
				Some(layout::edge_axes(lowered_rect(layout::edge_axes(G, Edge), D.side_drop), Edge))
			};
			let LeftGlass = D.placed_of(Kind::Left).and_then(|_| RestSide(Kind::Left));
			let Sq = super::thin::squeeze(D.id, Cx);
			let RestMiddle = D.geo.map(|G| {
				let Raw = layout::edge_axes(G.glass(Kind::Middle), Edge);
				let CurH = if Sq.is_full() {
					Raw.height()
				} else {
					fw_win::dock::thin::glass_height_px(&Sq, Unit, Raw.height() as f32).round() as i32
				};
				let drop = (Raw.height() - CurH).max(0);
				layout::edge_axes(lowered_rect(Raw, drop), Edge)
			});
			let MiddleGlass = if Unified { D.live_middle_glass.or(RestMiddle) } else { RestMiddle };
			let RightGlass = RestSide(Kind::Right).map(|R| if Unified && D.right_shift != (0, 0) { shift_rect(R, D.right_shift) } else { R });
			let Pill = if Unified {
				fw_win::dock::band_backdrop::union_rects(&[LeftGlass, MiddleGlass, RightGlass].into_iter().flatten().collect::<Vec<_>>()).map(|R| {
					if D.sliding && D.slide_offset != (0, 0) { shift_rect(R, D.slide_offset) } else { R }
				})
			} else {
				None
			};
			let LeftWin = D.placed_of(Kind::Left).and(D.geo).map(|G| G.placement(Kind::Left).window);
			let MiddleWin = D.geo.map(|G| G.placement(Kind::Middle).window);
			let RightWin = D.geo.map(|G| G.placement(Kind::Right).window);
			let RadiusPx = super::backdrop::radius_px(Unit);
			let EffectiveDark = if AppPal.is_none() && UseGlass && Style == fw_win::dock::band_backdrop::Style::MergeBar {
				D.placed_of(Kind::Middle).map_or(Dark, |P| P.glass.borrow().dark())
			} else {
				Dark
			};
			Some(super::band_backdrop::MonInput {
				mon: D.id,
				wanted: Wanted,
				fullscreen: D.fullscreen,
				tucked: D.tucked,
				monitor_rect: Area,
				read_pending: ReadPending,
				style: Style,
				dark: EffectiveDark,
				use_glass: UseGlass,
				edge: Edge,
				band: Band,
				left_glass: LeftGlass,
				middle_glass: MiddleGlass,
				right_glass: RightGlass,
				left_win: LeftWin,
				middle_win: MiddleWin,
				right_win: RightWin,
				radius_px: RadiusPx,
				solid_theme: SolidTheme,
				behind_hwnd: BehindHwnd,
				middle_hwnd: MiddleHwnd,
				unified: Unified,
				pill: Pill,
			})
		})
		.collect();
	Some(Mons)

}

pub(super) fn sync_island_effects(
	States: &[(
		MonId,
		fw_win::glass::GlassEffects,
		fw_win::glass::GlassEffects,
		fw_win::glass::GlassEffects,
		[Option<bool>; 3],
	)],
	Cx: &mut App,
) {

	let mut ToneChanged = false;
	if let Some(host) = Cx.try_global::<Host>() {
		let Now = backdrop::now_ms();
		for D in &host.docks {
			let (LFx, MFx, RFx, ToneLocks) = States
				.iter()
				.find(|(Id, ..)| *Id == D.id)
				.map_or(
					(Default::default(), Default::default(), Default::default(), [None; 3]),
					|&(_, L, M, R, Locks)| (L, M, R, Locks),
				);
			for P in &D.placed {
				let (Fx, Lock) = match P.kind {
					Kind::Left => (LFx, ToneLocks[0]),
					Kind::Middle => (MFx, ToneLocks[1]),
					Kind::Right => (RFx, ToneLocks[2]),
				};
				let mut G = P.glass.borrow_mut();
				G.set_effects(Fx);
				ToneChanged |= G.set_backdrop_dark(Lock, Now);
			}
		}
	}
	if ToneChanged {
		crate::shell::cover::refresh_dock_windows(Cx);
	}

}

pub(super) fn open_backdrop_menu(Mon: MonId, ScreenX: i32, ScreenY: i32, Cx: &mut App) {

	let Some((kind, Glass)) = Cx.try_global::<Host>().and_then(|host| {
		let D = host.dock(Mon)?;
		let P = D.placed_of(Kind::Middle).or_else(|| D.placed.first())?;
		Some((P.kind, P.glass.clone()))
	}) else {
		return;
	};
	let Anchor = if vertical(Cx) { ScreenY } else { ScreenX };
	super::island_menu::open(
		super::island_menu::MenuRequest {
			kind,
			spot: super::island_menu::Spot::Glass,
			mon: Mon,
			offered: Vec::new(),
			tray: false,
			anchor_x: Anchor as f32,
			glass: Glass,
			ime: None,
		},
		Cx,
	);

}

pub(super) fn sync_merged_islands(States: &[(MonId, bool, bool, bool)], Cx: &mut App) {

	let mut Changed = false;
	if let Some(host) = Cx.try_global::<Host>() {
		for D in &host.docks {
			let (Hl, Hm, Hr) = States.iter().find(|(Id, ..)| *Id == D.id).map_or((false, false, false), |&(_, L, M, R)| (L, M, R));
			for P in &D.placed {
				let Want = match P.kind {
					Kind::Left => Hl,
					Kind::Middle => Hm,
					Kind::Right => Hr,
				};
				Changed |= P.glass.borrow_mut().set_merged(Want);
			}
		}
	}
	if Changed {
		Cx.refresh_windows();
	}

}

pub(super) fn poll_tones_now(Cx: &mut App) {

	let Some(host) = Cx.try_global::<Host>() else { return };
	let Now = backdrop::now_ms();
	let mut Changed = false;
	for P in host.docks.iter().flat_map(|D| &D.placed) {
		Changed |= P.glass.borrow_mut().poll_tone(Now);
	}
	if Changed {
		crate::shell::cover::refresh_dock_windows(Cx);
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToneWatchAct {
	Keep,
	Start,
	StopAndRevert,
}

fn tone_watch_action(AdaptiveOn: bool, Running: bool) -> ToneWatchAct {
	match (AdaptiveOn, Running) {
		(true, false) => ToneWatchAct::Start,
		(false, true) => ToneWatchAct::StopAndRevert,
		_ => ToneWatchAct::Keep,
	}
}

fn sync_tone_watch(Cx: &mut App) {

	let AdaptiveOn = Cx.try_global::<Settings>().is_some_and(|s| s.dock_adaptive_tone);
	let Some(host) = Cx.try_global::<Host>() else { return };
	match tone_watch_action(AdaptiveOn, host.tone_watch.is_some()) {
		ToneWatchAct::Keep => {}
		ToneWatchAct::StopAndRevert => {
			if let Some(H) = host_mut(Cx) {
				H.tone_watch = None;
			}
			poll_tones_now(Cx);
		}
		ToneWatchAct::Start => {
			let Task = Cx.spawn(async move |Cx| {
				loop {
					Cx.background_executor().timer(TONE_EVERY).await;
					let Alive = Cx.update(|Cx| {
						if !Cx.has_global::<Host>() {
							return false;
						}
						poll_tones_now(Cx);
						true
					});
					if !Alive {
						break;
					}
				}
			});
			if let Some(H) = host_mut(Cx) {
				H.tone_watch = Some(Task);
			}
		}
	}

}

pub(super) fn corner_monitors(Cx: &App) -> Vec<fw_win::dock::corners::Want> {

	let Some(host) = Cx.try_global::<Host>() else { return Vec::new() };
	let Hidden = crate::shell::taskbar_hide::in_force(Cx) || crate::shell::live::holds_edges();
	let Strip = super::right::show_desktop_on(Cx);
	host.docks
		.iter()
		.filter(|D| fw_win::dock::corners::wanted(Hidden, D.fullscreen))
		.map(|D| {
			let Mon = host.area_of(D).map_or(D.monitor, |(M, _)| M);
			let Beside = Strip && D.id.is_home() && host.prefs.reserve && !D.tucked && !D.sliding;
			fw_win::dock::corners::Want {
				mon: D.id.0,
				monitor: Mon.rect,
				scale: Mon.scale(),
				strip: Beside
					.then(|| current_glass_rect_on(D.id, Kind::Right, Cx))
					.flatten()
					.and_then(|Glass| fw_win::dock::corners::beside_strip(Glass, Mon.rect, host.prefs.position)),
			}
		})
		.collect()

}

pub(super) fn gaps(Cx: &App) -> Vec<fw_win::dock::gaps::Gap> {

	let Some(host) = Cx.try_global::<Host>() else { return Vec::new() };
	let Edge = host.prefs.position;
	let mut Out = Vec::new();
	for D in host.docks.iter().filter(|D| !D.fullscreen && !D.tucked && !D.sliding) {
		let Some(Geo) = D.geo else { continue };
		let Glass: Vec<Rect> = D
			.placed
			.iter()
			.map(|P| {
				let Rest = Geo.glass(P.kind);
				if P.kind == Kind::Middle { Rest } else { layout::edge_axes(lowered_rect(layout::edge_axes(Rest, Edge), D.side_drop), Edge) }
			})
			.collect();
		let Hwnds: Vec<isize> = D.placed.iter().map(|P| P.hwnd).collect();
		let Behind = fw_win::dock::band_backdrop::lowest_island(&Hwnds);
		let mut Rects = fw_win::dock::gaps::between(&Glass, Edge);
		Rects.extend(host.area_of(D).and_then(|(_, Area)| fw_win::dock::gaps::under(&Glass, Area, Edge)));
		Out.extend(Rects.into_iter().enumerate().map(|(Slot, rect)| fw_win::dock::gaps::Gap { mon: D.id.0, slot: Slot, rect, behind: Behind }));
	}
	Out

}

pub(super) fn bring_up(Mon: MonId, Cx: &mut App) {

	let Some(Dock) = host_mut(Cx).and_then(|H| H.dock_mut(Mon)) else { return };
	if !Dock.tucked {
		return;
	}
	Dock.tucked = false;
	Dock.inside_at = Some(Instant::now());
	apply_visibility(Mon, Cx);

}

fn publish_env(Scale: f32, Cx: &mut App) {

	let Size = Cx.try_global::<Host>().map_or(1.0, |H| H.area().map_or_else(|| H.prefs.size.factor(), |(M, _)| fitted_factor(&H.prefs, &M, true)));
	let Env = Env::read_sized(Scale, Size);
	let Changed = Cx.try_global::<Env>().is_none_or(|Old| *Old != Env);
	Cx.set_global(Env);
	if let Some(host) = Cx.try_global::<Host>() {
		for D in &host.docks {
			let Unit = if D.id.is_home() { Env.unit() } else { host.scale_size_of(D).map_or(Env.unit(), |(s, Z)| fw_win::dock::size::unit(s, Z)) };
			let SideUnit = host.scale_side_size_of(D).map_or(Unit, |(s, Z)| fw_win::dock::size::unit(s, Z));
			for P in &D.placed {
				let U = if P.kind == Kind::Middle { Unit } else { SideUnit };
				P.glass.borrow_mut().sync(Env.dark, U, backdrop::now_ms());
			}
		}
	}
	if Changed {
		Cx.refresh_windows();
		super::band_backdrop::refresh(Cx);
	}

}

pub fn band_thickness_for(Unit: f32, SideUnit: f32, Vertical: bool, Thin: bool) -> i32 {
	super::size_pref::band_thickness_for(Unit, SideUnit, Vertical, Thin)
}

pub(super) fn apply_reserve(Cx: &mut App) {

	apply_home_reserve(Cx);
	apply_secondary_bands(Cx);

}

pub(super) fn apply_secondary_bands(Cx: &mut App) {

	let List: Vec<(String, i32)> = {
		let Some(host) = Cx.try_global::<Host>() else { return };
		if !host.prefs.reserves() {
			Vec::new()
		} else {
			host.docks
				.iter()
				.filter_map(|D| {
					let Name = D.name.clone()?;
					let (Scale, Size) = host.scale_size_of(D)?;
					let Unit = fw_win::dock::size::unit(Scale, Size);
					let SideUnit = host.scale_side_size_of(D).map_or(Unit, |(s, Z)| fw_win::dock::size::unit(s, Z));
					Some((Name, band_thickness_for(Unit, SideUnit, host.prefs.position == DockEdge::Right, super::thin::band_is_thin_on(D.id, Cx))))
				})
				.collect()
		}
	};
	if let Some(host) = host_mut(Cx) {
		for D in &mut host.docks {
			if let Some(Name) = &D.name {
				match List.iter().find(|(N, _)| N == Name) {
					Some((_, Band)) => monitors::remember_band(&mut D.told_bands, *Band),
					None => D.told_bands.clear(),
				}
			}
		}
	}
	fw_win::dock::system::set_other_bands(List.clone());
	crate::shell::taskbar_hide::other_bands_changed(List, Cx);
	crate::shell::live::layout_changed(Cx);

}

fn apply_home_reserve(Cx: &mut App) {

	let Some(host) = Cx.try_global::<Host>() else { return };
	let Some(System) = host.system.as_ref() else { return };
	let Band = if host.prefs.reserves() {
		let (Unit, SideUnit) = host.area().map_or((1.0, 1.0), |(M, _)| {
			(
				fw_win::dock::size::unit(M.scale(), fitted_factor(&host.prefs, &M, true)),
				fw_win::dock::size::unit(M.scale(), fitted_side_factor(&host.prefs, &M, true)),
			)
		});
		let Thickness = band_thickness_for(Unit, SideUnit, host.prefs.position == DockEdge::Right, super::thin::band_is_thin(Cx));
		System.reserve_on(Some(Thickness), host.prefs.position);
		Some(Thickness)
	} else {
		System.reserve_on(None, host.prefs.position);
		None
	};
	crate::shell::taskbar_hide::band_changed(Band, Cx);
	crate::shell::live::layout_changed(Cx);

}

fn on_system_event(Ev: SystemEvent, Cx: &mut App) {
	match Ev {
		SystemEvent::LayoutChanged => {
			let Scale = Cx.try_global::<Host>().and_then(|H| H.area()).map_or(1.0, |(M, _)| M.scale());
			let ScaleChanged = Cx.try_global::<Env>().is_none_or(|E| (E.scale - Scale).abs() > 0.001);
			publish_env(Scale, Cx);
			if ScaleChanged {
				apply_reserve(Cx);
				if let Some(Middle) = Cx.try_global::<Host>().and_then(|H| H.home().middle.clone()) {
					Middle.update(Cx, |v, Cx| v.size_changed(Cx));
				}
			}
			let Moved = sync_docks(Cx);
			let HomeMoved = host_mut(Cx).is_none_or(|H| {
				let Now = fw_win::dock::primary_monitor();
				std::mem::replace(&mut H.last_primary, Now) != Now
			});
			if panel_is_hit(active(Cx), HomeMoved, &Moved) {
				super::panel::close(fw_win::dock::panel::CloseCause::LayoutChanged, Cx);
			}
			super::tray_strip::layout_changed(Cx);
			request_layout(Cx);
			crate::shell::cover::layout_changed(Cx);
			crate::shell::live::layout_changed(Cx);
		}
		SystemEvent::ThemeChanged => {
			let Scale = Cx.try_global::<Env>().map_or(1.0, |E| E.scale);
			publish_env(Scale, Cx);
		}
		SystemEvent::Fullscreen(On) => {
			let Hold = On && ours_open(Cx);
			if let Some(host) = host_mut(Cx)
				&& let Some(D) = host.dock_mut(MonId::HOME)
			{
				if Hold {
					D.peek_until = Some(Instant::now() + PEEK_FOR);
				}
				D.fullscreen = hidden_for_fullscreen(On, D.peek_until, Instant::now());
			}
			if Hold {
				look_at_peek_end(MonId::HOME, Cx);
			}
			apply_visibility(MonId::HOME, Cx);
			look_for_fullscreen(Cx);
		}
		SystemEvent::FullscreenHint => {
			look_for_fullscreen(Cx);
		}
		SystemEvent::WindowChangedMonitor => super::task_feed::window_changed_monitor(),
		SystemEvent::ShellChanged(Mode) => crate::shell::live::on_shell_changed(Mode, Cx),
		SystemEvent::TimeChanged => {
			for Right in right_islands(Cx) {
				Right.update(Cx, |v, Cx| v.refresh_clock(Cx));
			}
		}
		SystemEvent::DisplayWake => recover_glass_after_wake(Cx),
	}
}

const WAKE_RETRY_DELAY: Duration = Duration::from_secs(3);

fn recover_glass_after_wake(Cx: &mut App) {

	let Some((Now, WakeGen)) = host_mut(Cx).map(|H| {
		H.wake_gen = H.wake_gen.wrapping_add(1);
		(H.now_ms(), H.wake_gen)
	}) else {
		return;
	};
	let mut Recovered = false;
	if let Some(host) = Cx.try_global::<Host>() {
		for P in host.docks.iter().flat_map(|D| &D.placed) {
			Recovered |= P.glass.borrow_mut().recover_after_wake(Now);
		}
	}
	if Recovered {
		crate::shell::cover::refresh_dock_windows(Cx);
	}
	on_message_loop(Cx, || {
		let _ = fw_win::dock::band_backdrop::recover_after_wake();
	});
	super::band_backdrop::refresh(Cx);
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(WAKE_RETRY_DELAY).await;
		Cx.update(|Cx| {
			if Cx.try_global::<Host>().is_none_or(|H| H.wake_gen != WakeGen) {
				return;
			}
			if fw_win::dock::band_backdrop::needs_wake_retry() {
				on_message_loop(Cx, || {
					let _ = fw_win::dock::band_backdrop::recover_after_wake();
				});
				super::band_backdrop::refresh(Cx);
			}
		});
	})
	.detach();

}

fn sync_docks(Cx: &mut App) -> Vec<MonId> {
	sync_docks_inner(Cx, false)
}

fn sync_docks_at_new_edge(Cx: &mut App) {
	sync_docks_inner(Cx, true);
}

fn sync_docks_inner(Cx: &mut App, ForceRefresh: bool) -> Vec<MonId> {

	let Some(host) = Cx.try_global::<Host>() else { return Vec::new() };
	let Switch = host.prefs.all_monitors;
	let HaveAny = host.has_secondary();
	if !Switch && !HaveAny {
		fw_win::dock::system::watch_all_monitors(false);
		return Vec::new();
	}
	let Displays = if Switch { monitors::displays() } else { Vec::new() };
	fw_win::dock::system::watch_all_monitors(monitors::watch_ticks(Switch, HaveAny, &Displays));
	let Current: Vec<(String, MonitorInfo)> = host.docks.iter().filter_map(|D| D.name.clone().map(|N| (N, D.monitor))).collect();
	let mut changes = monitors::reconcile(&Current, &Displays, Switch);
	if ForceRefresh {
		let mut Seen: Vec<String> = changes.iter().filter_map(|c| match c { Change::Close(N) | Change::Refresh(N) | Change::Open(N) => Some(N.clone()), }).collect();
		for (Name, _) in &Current {
			if Displays.iter().any(|D| &D.name == Name) && !Seen.contains(Name) {
				changes.push(Change::Refresh(Name.clone()));
				Seen.push(Name.clone());
			}
		}
		if let Some(host) = host_mut(Cx) {
			for D in &mut host.docks {
				D.told_bands.clear();
			}
		}
	}
	if changes.is_empty() {
		return Vec::new();
	}
	let mut Moved = Vec::new();
	for change in changes {
		match change {
			Change::Close(Name) => close_dock(&Name, Cx),
			Change::Refresh(Name) => {
				let Some(D) = Displays.iter().find(|D| D.name == Name) else { continue };
				let mut DpiChanged = false;
				let mut Middle = None;
				let mut Id = None;
				if let Some(Dock) = host_mut(Cx).and_then(|H| H.docks.iter_mut().find(|K| K.name.as_deref() == Some(&Name))) {
					DpiChanged = Dock.monitor.dpi != D.info.dpi;
					Dock.monitor = D.info;
					Middle = Dock.middle.clone();
					Id = Some(Dock.id);
				}
				if let Some(Id) = Id {
					Moved.push(Id);
					resync_glass_of(Id, Cx);
				}
				if DpiChanged && let Some(Middle) = Middle {
					Middle.update(Cx, |v, Cx| v.size_changed(Cx));
				}
			}
			Change::Open(Name) => {
				if let Some(D) = Displays.iter().find(|D| D.name == Name) {
					open_dock(D, Cx);
				}
			}
		}
	}
	sync_secondary_watch(Cx);
	sync_autohide(Cx);
	super::thin::docks_changed(Cx);
	apply_secondary_bands(Cx);
	refresh_apps(Cx);
	if let Some(Home) = middle_island_on(MonId::HOME, Cx) {
		Home.update(Cx, |M, Cx| M.docks_changed(Cx));
	}
	super::corners::refresh(Cx);
	super::gaps::refresh(Cx);
	super::band_backdrop::refresh(Cx);
	Moved

}

fn resync_glass_of(Id: MonId, Cx: &mut App) {

	let Dark = Cx.try_global::<Env>().is_some_and(|E| E.dark);
	let Some(host) = Cx.try_global::<Host>() else { return };
	let Some(Dock) = host.dock(Id) else { return };
	let Some((Scale, Size)) = host.scale_size_of(Dock) else { return };
	let Unit = fw_win::dock::size::unit(Scale, Size);
	let SideUnit = host.scale_side_size_of(Dock).map_or(Unit, |(s, Z)| fw_win::dock::size::unit(s, Z));
	for P in &Dock.placed {
		let U = if P.kind == Kind::Middle { Unit } else { SideUnit };
		P.glass.borrow_mut().sync(Dark, U, backdrop::now_ms());
	}

}

fn panel_is_hit(PanelOn: MonId, HomeMoved: bool, Moved: &[MonId]) -> bool {
	if PanelOn.is_home() { HomeMoved } else { Moved.contains(&PanelOn) }
}

fn open_dock(D: &monitors::Display, Cx: &mut App) {

	let Some(host) = Cx.try_global::<Host>() else { return };
	let Id = MonId(host.next_id);
	let Lines = super::right::clock_lines(super::right::clock_seconds_on(Cx), Cx);
	let Widths = Widths { left: plan::left_width_secondary(Search::Field), middle: plan::middle_width_at_rest(2, 0), right: plan::right_width_secondary(plan::clock_width(&Lines), true) };
	let mut Dock = Dock {
		id: Id,
		name: Some(D.name.clone()),
		monitor: D.info,
		placed: Vec::new(),
		left: None,
		middle: None,
		right: None,
		widths: Widths,
		geo: None,
		content: Content { primary: false, search: Search::Field, bell: true },
		left_pins: 0,
		fullscreen: fw_win::dock::fullscreen::on_monitor(D.info.rect),
		fullscreen_since: None,
		peek_until: None,
		tucked: false,
		slide_gen: 0,
		sliding: false,
		slide_each: Vec::new(),
		inside_at: None,
		edge_since: None,
		live_middle_glass: None,
		right_shift: (0, 0),
		slide_offset: (0, 0),
		region: None,
		side_drop: 0,
		told_bands: Vec::new(),
	};
	Dock.content = host.content_of(&Dock);
	let Vertical = host.prefs.position == DockEdge::Right;
	Dock.widths.left = plan::left_length(false, Dock.content.search, Vertical, host.prefs.merge_left, None, None);
	Dock.widths.right = plan::secondary_lengths(Vertical, Dock.content.search, plan::clock_width(&Lines), Dock.content.bell).1;
	let Some(Geo) = host.compute_geo(&Dock) else { return };
	let Scale = D.info.scale();
	Dock.geo = Some(Geo);
	if !make_islands(&mut Dock, &Geo, Scale, &Lines, "", false, Cx) || Dock.placed.len() < if Geo.merged { 2 } else { 3 } {
		log::error!("dock: the islands could not be opened on {}", D.name);
		close_windows(&mut Dock, Cx);
		reopen_later(Cx);
		return;
	}
	REOPEN_TRIES.store(0, std::sync::atomic::Ordering::Relaxed);
	log::info!("dock: a dock on {} ({}x{} at {} %)", D.name, D.info.rect.width(), D.info.rect.height(), D.info.dpi * 100 / 96);
	let Setup = setup_jobs(&Dock, &Geo);
	if let Some(H) = host_mut(Cx) {
		H.next_id += 1;
		H.docks.push(Dock);
	}
	let Dark = Cx.try_global::<Env>().is_some_and(|E| E.dark);
	on_message_loop(Cx, move || start_windows(Setup, Dark));
	Cx.refresh_windows();

}

static REOPEN_TRIES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn reopen_later(Cx: &mut App) {

	let Attempt = REOPEN_TRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	let Some(Ms) = monitors::reopen_delay_ms(Attempt) else {
		log::error!("dock: giving up on the dock that could not be opened, until the monitors change");
		return;
	};
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(Ms)).await;
		Cx.update(|Cx| {
			sync_docks(Cx);
		});
	})
	.detach();

}

fn close_dock(Name: &str, Cx: &mut App) {

	let Some(host) = host_mut(Cx) else { return };
	let Some(Ix) = host.docks.iter().position(|D| D.name.as_deref() == Some(Name)) else { return };
	if Ix == 0 {
		return;
	}
	let Id = host.docks[Ix].id;
	if host.active == Id {
		super::panel::close(fw_win::dock::panel::CloseCause::LayoutChanged, Cx);
	}
	let Some(host) = host_mut(Cx) else { return };
	let Some(Ix) = host.docks.iter().position(|D| D.id == Id) else { return };
	let mut Dock = host.docks.remove(Ix);
	if host.active == Dock.id {
		host.active = MonId::HOME;
	}
	log::info!("dock: the dock on {Name} is closed");
	close_windows(&mut Dock, Cx);

}

fn close_windows(Dock: &mut Dock, Cx: &mut App) {
	for P in Dock.placed.drain(..) {
		P.glass.borrow_mut().release();
		let _ = P.handle.update(Cx, |_, Window, _| Window.remove_window());
	}
}

struct Setup {
	job: Job,
	glass: Rc<RefCell<IslandGlass>>,
	unit: f32,
}

fn setup_jobs(Dock: &Dock, Geo: &Geo) -> Vec<Setup> {
	Dock.placed
		.iter()
		.map(|P| {
			let Pl = Geo.placement(P.kind);
			let Unit = if P.kind == Kind::Middle { Geo.unit } else { Geo.side_unit };
			P.glass.borrow_mut().set_shape(Pl.glass_in_window());
			Setup { job: Job { hwnd: P.hwnd, window: Pl.window, parts: Some(rest_parts(&Pl, Unit)) }, glass: P.glass.clone(), unit: Unit }
		})
		.collect()
}

fn start_windows(Setup: Vec<Setup>, Dark: bool) {

	for s in &Setup {
		if let Err(E) = island::make_island(s.job.hwnd) {
			log::warn!("dock: island style: {E:#}");
		}
		island::place(s.job.hwnd, s.job.window);
		if let Some(Parts) = &s.job.parts {
			hit::set_region(s.job.hwnd, Parts);
		}
	}
	for s in &Setup {
		s.glass.borrow_mut().start(s.job.hwnd, Dark, s.unit, 0);
	}

}

fn make_islands(Dock: &mut Dock, Geo: &Geo, Scale: f32, Lines: &fw_win::dock::clock::ClockLines, City: &str, Locate: bool, Cx: &mut App) -> bool {

	let Mon = Dock.id;
	let Content = Dock.content;
	let Display = Cx.primary_display().map(|D| D.id());
	let (MiddleGlass, RightGlass) = (Rc::new(RefCell::new(IslandGlass::new())), Rc::new(RefCell::new(IslandGlass::new())));
	let LeftGlass = if Geo.merged { MiddleGlass.clone() } else { Rc::new(RefCell::new(IslandGlass::new())) };
	let Left = Cx.new(|Cx| LeftIsland::new(LeftGlass.clone(), Mon, City, Locate, Content, Cx));
	if Geo.merged {
		Dock.left = Some(Left);
	} else if let Some(Placed) = open_left_window(Mon, Geo, LeftGlass, Left.clone(), Cx) {
		Dock.placed.push(Placed);
		Dock.left = Some(Left);
	}
	let Mg = MiddleGlass.clone();
	let Middle = open_island(Geo.placements.middle.window, Scale, Display, Mon, Kind::Middle, false, move |_, Cx| Cx.new(|Cx| MiddleIsland::new(Mg, Mon, Cx)), Cx);
	let (Rg, RightLines) = (RightGlass.clone(), Lines.clone());
	let Right = open_island(Geo.placements.right.window, Scale, Display, Mon, Kind::Right, true, move |_, Cx| Cx.new(|Cx| RightIsland::new(Rg, Mon, RightLines, Content, Cx)), Cx);
	if let Some((Handle, Hwnd, Entity)) = Middle {
		Dock.placed.push(Placed { kind: Kind::Middle, handle: Handle, hwnd: Hwnd, glass: MiddleGlass });
		Dock.middle = Some(Entity);
	}
	if let Some((Handle, Hwnd, Entity)) = Right {
		Dock.placed.push(Placed { kind: Kind::Right, handle: Handle, hwnd: Hwnd, glass: RightGlass });
		Dock.right = Some(Entity);
	}
	!Dock.placed.is_empty()

}

fn open_left_window(Mon: MonId, Geo: &Geo, Glass: Rc<RefCell<IslandGlass>>, View: Entity<LeftIsland>, Cx: &mut App) -> Option<Placed> {

	let Display = Cx.primary_display().map(|D| D.id());
	let (Handle, Hwnd, _) = open_island(Geo.placements.left.window, Geo.scale, Display, Mon, Kind::Left, true, move |_, _| View, Cx)?;
	Some(Placed { kind: Kind::Left, handle: Handle, hwnd: Hwnd, glass: Glass })

}

fn rehost_left(Cx: &mut App) {

	super::panel::leading_layout_changed(Cx);
	let Some(host) = Cx.try_global::<Host>() else { return };
	let Merged = host.prefs.merge_left;
	let Jobs: Vec<_> = host.docks.iter()
		.filter(|D| D.geo.is_some_and(|G| G.merged != Merged))
		.filter_map(|D| Some((D.id, host.compute_geo_for(D, Merged)?, D.left.clone()?)))
		.collect();
	let Dark = Cx.try_global::<Env>().is_some_and(|E| E.dark);
	let mut Setup = Vec::new();
	for (Mon, Geo, View) in Jobs {
		if Geo.merged {
			let Some(Dock) = host_mut(Cx).and_then(|H| H.dock_mut(Mon)) else { continue };
			let Some(Glass) = Dock.placed_of(Kind::Middle).map(|P| P.glass.clone()) else { continue };
			Dock.geo = Some(Geo);
			let Old = Dock.placed.iter().position(|P| P.kind == Kind::Left).map(|Ix| Dock.placed.remove(Ix));
			View.update(Cx, |v, Cx| v.rehost(Glass, Cx));
			if let Some(P) = Old {
				Cx.spawn(async move |Cx| {
					island::set_visible(P.hwnd, false);
					P.glass.borrow_mut().release();
					Cx.update(|Cx| {
						let _ = P.handle.update(Cx, |_, Window, _| Window.remove_window());
					});
				}).detach();
			}
		} else {
			let Glass = Rc::new(RefCell::new(IslandGlass::new()));
			let Some(Placed) = open_left_window(Mon, &Geo, Glass.clone(), View.clone(), Cx) else { continue };
			let Pl = Geo.placements.left;
			Glass.borrow_mut().set_shape(Pl.glass_in_window());
			Setup.push(Setup { job: Job { hwnd: Placed.hwnd, window: Pl.window, parts: Some(rest_parts(&Pl, Geo.side_unit)) }, glass: Glass.clone(), unit: Geo.side_unit });
			if let Some(Dock) = host_mut(Cx).and_then(|H| H.dock_mut(Mon)) {
				Dock.geo = Some(Geo);
				Dock.placed.push(Placed);
			}
			View.update(Cx, |v, Cx| v.rehost(Glass, Cx));
		}
	}
	on_message_loop(Cx, move || start_windows(Setup, Dark));
	request_layout(Cx);
	apply_opaque(Cx);
	let Ids: Vec<_> = Cx.try_global::<Host>().map(|H| H.docks.iter().map(|D| D.id).collect()).unwrap_or_default();
	for Mon in Ids {
		apply_visibility(Mon, Cx);
	}

}

fn refresh_apps(Cx: &mut App) {
	for (_, Middle) in middle_islands(Cx) {
		Middle.update(Cx, |v, Cx| v.refresh(Cx));
	}
}

fn sync_secondary_watch(Cx: &mut App) {

	let Some(host) = Cx.try_global::<Host>() else { return };
	let Want = host.has_secondary();
	if Want == host.secondary_watch.is_some() {
		return;
	}
	if !Want {
		if let Some(H) = host_mut(Cx) {
			H.secondary_watch = None;
		}
		return;
	}
	let Task = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(SECONDARY_FULLSCREEN_EVERY).await;
			let Alive = Cx.update(look_for_fullscreen);
			if !Alive {
				break;
			}
		}
	});
	if let Some(H) = host_mut(Cx) {
		H.secondary_watch = Some(Task);
	}

}

const PEEK_FOR: Duration = Duration::from_millis(1500);

const AUTOHIDE_AFTER: Duration = Duration::from_millis(900);
const AUTOHIDE_EVERY: Duration = Duration::from_millis(80);

fn sync_autohide(Cx: &mut App) {

	let Some(host) = Cx.try_global::<Host>() else { return };
	let Want = host.prefs.autohide;
	if Want == host.autohide_watch.is_some() {
		return;
	}
	if !Want {
		let Tucked: Vec<MonId> = host.docks.iter().filter(|D| D.tucked).map(|D| D.id).collect();
		if let Some(H) = host_mut(Cx) {
			H.autohide_watch = None;
			for D in &mut H.docks {
				D.tucked = false;
				D.inside_at = None;
				D.edge_since = None;
			}
		}
		for Id in Tucked {
			apply_visibility(Id, Cx);
		}
		return;
	}
	let Now = Instant::now();
	if let Some(H) = host_mut(Cx) {
		for D in &mut H.docks {
			D.inside_at = Some(Now);
		}
	}
	let Task = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(AUTOHIDE_EVERY).await;
			if !Cx.update(autohide_step) {
				break;
			}
		}
	});
	if let Some(H) = host_mut(Cx) {
		H.autohide_watch = Some(Task);
	}

}

fn autohide_decision(Tucked: bool, AtEdge: bool, Near: bool, Kept: bool, Covered: bool, AwaySince: Instant, Now: Instant, After: Duration) -> Option<bool> {

	if Tucked {
		return (AtEdge || Kept || !Covered).then_some(false);
	}
	if Near || Kept || !Covered {
		return None;
	}
	(Now.duration_since(AwaySince) >= After).then_some(true)

}

const HIDE_FOR: f32 = 0.30;
const SHOW_FOR: f32 = fw_ui::tokens::motion::REVEAL.as_secs_f32();
const STAGGER: f32 = 0.04;
const SLIDE_FRAME: Duration = Duration::from_millis(15);
const INSTANT_FLUSH: Duration = Duration::from_micros(500);

fn island_windows(Dock: &Dock) -> Vec<(isize, Rect)> {

	let Some(Geo) = Dock.geo else { return Vec::new() };
	Dock.placed
		.iter()
		.map(|P| {
			let R = Geo.placement(P.kind).window;
			let R = if P.kind == Kind::Right && Dock.right_shift != (0, 0) { shift_rect(R, Dock.right_shift) } else { R };
			(P.hwnd, R)
		})
		.collect()

}

fn slide_offset(Edge: DockEdge, Screen: Rect, Wins: &[(isize, Rect)], P: f32) -> (i32, i32) {

	let Far = Wins
		.iter()
		.map(|(_, R)| if Edge == DockEdge::Right { Screen.right - R.left } else { Screen.bottom - R.top })
		.max()
		.unwrap_or(0)
		.max(0);
	let D = (Far as f32 * P.clamp(-0.2, 1.0)).round() as i32;
	if Edge == DockEdge::Right { (D, 0) } else { (0, D) }

}

fn slide_enters_other(Edge: DockEdge, Screen: Rect, Wins: &[(isize, Rect)], Others: &[Rect]) -> bool {

	let (Dx, Dy) = slide_offset(Edge, Screen, Wins, 1.0);
	Wins.iter().any(|(_, R)| {
		let Moved = Rect::new(R.left + Dx, R.top + Dy, R.right + Dx, R.bottom + Dy);
		Others.iter().any(|O| Moved.left < O.right && Moved.right > O.left && Moved.top < O.bottom && Moved.bottom > O.top)
	})

}

fn slide_at(Down: bool, From: f32, T: f32) -> f32 {

	if T <= 0.0 {
		return From;
	}
	if Down {
		let U = (T / HIDE_FOR).min(1.0);
		From + (1.0 - From) * (2.0 * U * U * U - U * U)
	} else {
		From * spring(T)
	}

}

fn spring(T: f32) -> f32 {
	fw_ui::motion::reveal_remaining(T, true)
}

fn slide_delay(Down: bool, kind: Kind) -> f32 {
	if (kind == Kind::Middle) != Down { 0.0 } else { STAGGER }
}

fn slide_tuck(Mon: MonId, Cx: &mut App) {

	let On = Cx.try_global::<Settings>().is_some_and(|s| s.dock_autohide_slide);
	let Speed = f32::from(super::plan::animation_speed(Cx.try_global::<Settings>())) / 100.0;
	let Active = Cx.try_global::<Host>().map(|H| H.active_dock().id);
	let Some(host) = host_mut(Cx) else { return };
	let Edge = host.prefs.position;
	let Unified = host.prefs.unified;
	let Screen = host.dock(Mon).map(|D| host.area_of(D).map_or(D.monitor.rect, |(M, _)| M.rect));
	let Wins = host.dock(Mon).map(island_windows).unwrap_or_default();
	let Others: Vec<Rect> = if On { monitors::displays().iter().map(|D| D.info.rect).filter(|R| Some(*R) != Screen).collect() } else { Vec::new() };
	let Blocked = On && Screen.is_some_and(|s| slide_enters_other(Edge, s, &Wins, &Others));
	let Some(Dock) = host.dock_mut(Mon) else { return };
	let (Some(Screen), true, false, false, false) = (Screen, On, Wins.is_empty(), Dock.fullscreen, Blocked) else {
		apply_visibility(Mon, Cx);
		return;
	};
	let Down = Dock.tucked;
	let Start = if Down { 0.0 } else { 1.0 };
	let From: Vec<(isize, f32)> = Wins
		.iter()
		.map(|(H, _)| (*H, if Dock.sliding { Dock.slide_each.iter().find(|(W, _)| W == H).map_or(Start, |(_, P)| *P) } else { Start }))
		.collect();
	let Delays: Vec<(isize, f32)> = Dock.placed.iter().map(|P| (P.hwnd, if Unified { 0.0 } else { slide_delay(Down, P.kind) })).collect();
	let Began = Instant::now();
	Dock.slide_gen = Dock.slide_gen.wrapping_add(1);
	Dock.sliding = true;
	let ThisSlide = Dock.slide_gen;
	let InitP = From.first().map_or(Start, |(_, P)| *P);
	Dock.slide_offset = if Unified { slide_offset(Edge, Screen, &Wins, InitP) } else { (0, 0) };
	if !Down {
		let At: Vec<(isize, Rect)> = Wins
			.iter()
			.map(|(H, R)| {
				let P = From.iter().find(|(W, _)| W == H).map_or(Start, |(_, P)| *P);
				let (Dx, Dy) = slide_offset(Edge, Screen, &Wins, P);
				(*H, Rect::new(R.left + Dx, R.top + Dy, R.right + Dx, R.bottom + Dy))
			})
			.collect();
		on_message_loop(Cx, move || {
			for (H, R) in At {
				island::place(H, R);
				island::set_visible(H, true);
			}
		});
		notify_right_island(Mon, Cx);
	} else if Active == Some(Mon) {
		super::panel::close(fw_win::dock::panel::CloseCause::FullScreen, Cx);
	}
	super::gaps::refresh(Cx);
	super::band_backdrop::refresh(Cx);
	let Middle = host_mut(Cx).and_then(|H| H.dock_mut(Mon)).and_then(|D| D.middle.take());
	if let Some(Middle) = Middle {
		Middle.update(Cx, |v, Cx| v.visibility_changed(Cx));
		if let Some(H) = host_mut(Cx)
			&& let Some(D) = H.dock_mut(Mon)
		{
			D.middle = Some(Middle);
		}
	}
	Cx.spawn(async move |Cx| {
		loop {
			let Waited = Cx.background_spawn(async {
				let At = Instant::now();
				fw_win::dock::band_backdrop::wait_vsync();
				At.elapsed()
			})
			.await;
			if Waited < INSTANT_FLUSH {
				Cx.background_executor().timer(SLIDE_FRAME).await;
			}
			let T = Began.elapsed().as_secs_f32() * Speed;
			let Going = Cx.update(|Cx| {
				let Some(host) = host_mut(Cx) else { return false };
				let UnifiedNow = host.prefs.unified;
				let UseGlassPill = UnifiedNow && !host.prefs.effective_plain() && crate::settings::glass_available();
				let Some(Dock) = host.dock_mut(Mon) else { return false };
				if Dock.slide_gen != ThisSlide {
					return false;
				}
				let Wins = island_windows(Dock);
				let Done = T >= (if Down { HIDE_FOR } else { SHOW_FOR }) + if UnifiedNow { 0.0 } else { STAGGER };
				if Done {
					Dock.sliding = false;
				}
				let Each: Vec<(isize, f32)> = Wins
					.iter()
					.map(|(H, _)| {
						let P0 = From.iter().find(|(W, _)| W == H).map_or(Start, |(_, P)| *P);
						let Late = Delays.iter().find(|(W, _)| W == H).map_or(0.0, |(_, D)| *D);
						(*H, if Done { 1.0 - Start } else { slide_at(Down, P0, T - Late) })
					})
					.collect();
				let To: Vec<(isize, Rect, Rect)> = Wins
					.iter()
					.map(|(H, R)| {
						let P = Each.iter().find(|(W, _)| W == H).map_or(0.0, |(_, P)| *P);
						let (Dx, Dy) = slide_offset(Edge, Screen, &Wins, P);
						(*H, *R, Rect::new(R.left + Dx, R.top + Dy, R.right + Dx, R.bottom + Dy))
					})
					.collect();
				let PillPos = if UseGlassPill && !Done {
					let P = Each.first().map_or(0.0, |(_, P)| *P);
					let (Dx, Dy) = slide_offset(Edge, Screen, &Wins, P);
					Dock.slide_offset = (Dx, Dy);
					let RightG = Dock.geo.map(|G| {
						let R = layout::edge_axes(lowered_rect(layout::edge_axes(G.glass(Kind::Right), Edge), Dock.side_drop), Edge);
						if Dock.right_shift != (0, 0) { shift_rect(R, Dock.right_shift) } else { R }
					});
					let MidG = Dock.live_middle_glass.or_else(|| Dock.geo.map(|G| G.glass(Kind::Middle)));
					fw_win::dock::band_backdrop::union_rects(&[MidG, RightG].into_iter().flatten().collect::<Vec<_>>())
						.map(|R| (R.left + Dx, R.top + Dy))
				} else {
					Dock.slide_offset = (0, 0);
					None
				};
				Dock.slide_each = Each;
				on_message_loop(Cx, move || {
					for (H, R, Moved) in To {
						if Done && Down {
							island::set_visible(H, false);
							island::place(H, R);
						} else {
							island::place(H, Moved);
						}
					}
					if let Some((Px, Py)) = PillPos {
						fw_win::dock::band_backdrop::move_monitor_pos(Mon.0, Px, Py);
					}
				});
				if Done {
					super::corners::refresh(Cx);
					super::gaps::refresh(Cx);
					if UseGlassPill {
						super::band_backdrop::refresh(Cx);
					}
				}
				!Done
			});
			if !Going {
				break;
			}
		}
	})
	.detach();

}

fn edge_held(Since: Option<Instant>, Now: Instant, Wait: Duration) -> bool {
	Since.is_some_and(|T| Now.duration_since(T) >= Wait)
}

fn cursor_px() -> Option<(i32, i32)> {

	let mut P = windows::Win32::Foundation::POINT::default();
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut P) }.ok()?;
	Some((P.x, P.y))

}

fn autohide_step(Cx: &mut App) -> bool {

	let Some(host) = Cx.try_global::<Host>() else { return false };
	if !host.prefs.autohide {
		return false;
	}
	let Some((X, Y)) = cursor_px() else { return true };
	let Active = host.active_dock().id;
	let Busy = super::panel::is_open(Cx)
		|| super::app_menu::is_open(Cx)
		|| super::island_menu::is_open(Cx)
		|| super::sys_menu::is_open(Cx)
		|| super::hover_preview::is_shown(Cx);
	let Wanting = fw_win::dock::attention::any_wanting();
	let ForWindows = Cx.try_global::<Settings>().is_some_and(|s| s.dock_autohide_windows);
	let WithSearch = Cx.try_global::<Settings>().is_some_and(|s| s.dock_autohide_search);
	let search = if WithSearch { fw_win::dock::searchmark::open_at() } else { None };
	let After = Cx.try_global::<Settings>().map_or(AUTOHIDE_AFTER, |s| Duration::from_millis(u64::from(s.dock_autohide_delay) * 100));
	let RevealAfter = Duration::from_millis(Cx.try_global::<Settings>().map_or(0, |s| s.dock_reveal_delay as u64 * 10));
	let Looks: Vec<(MonId, fw_win::dock::layout::Rect, i32, bool, bool)> = host
		.docks
		.iter()
		.map(|D| {
			let Unit = host.scale_size_of(D).map_or(1.0, |(s, Z)| fw_win::dock::size::unit(s, Z));
			let SideUnit = host.scale_side_size_of(D).map_or(Unit, |(s, Z)| fw_win::dock::size::unit(s, Z));
			let rect = host.area_of(D).map_or(D.monitor.rect, |(M, _)| M.rect);
			let Covered = !ForWindows
				|| D.geo.as_ref().is_some_and(|G| {
					let islands = [G.islands.left, G.islands.middle, G.islands.right];
					fw_win::dock::covered::window_over(&islands[G.merged as usize..])
				});
			let Searching = search.is_some_and(|(X, Y)| X >= rect.left && X < rect.right && Y >= rect.top && Y < rect.bottom);
			(D.id, rect, band_thickness_for(Unit, SideUnit, host.prefs.position == DockEdge::Right, false), Covered, Searching)
		})
		.collect();
	let Now = Instant::now();
	let mut Changed = Vec::new();
	let Some(H) = host_mut(Cx) else { return false };
	for (Id, R, Band, Covered, Searching) in Looks {
		let Some(D) = H.docks.iter_mut().find(|D| D.id == Id) else { continue };
		let Edge = H.prefs.position;
		let R = layout::edge_axes(R, Edge);
		let (X, Y) = if Edge == DockEdge::Right { (Y, X) } else { (X, Y) };
		let InX = X >= R.left && X < R.right;
		let InY = Y < R.bottom;
		let (AtEdge, Near, Kept) = (
			InX && InY && Y >= R.bottom - 2,
			InX && InY && Y >= R.bottom - Band - 16,
			(Busy && Id == Active) || Wanting || Searching,
		);
		D.edge_since = if AtEdge { Some(D.edge_since.unwrap_or(Now)) } else { None };
		let AtEdge = edge_held(D.edge_since, Now, RevealAfter);
		if !D.tucked && (Near || Kept) {
			D.inside_at = Some(Now);
		}
		match autohide_decision(D.tucked, AtEdge, Near, Kept, Covered, *D.inside_at.get_or_insert(Now), Now, After) {
			Some(Down) => {
				D.tucked = Down;
				D.inside_at = Some(Now);
				Changed.push(Id);
			}
			None => {}
		}
	}
	for Id in Changed {
		slide_tuck(Id, Cx);
	}
	true

}

fn wake_glass_poll(Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		for _ in 0..40 {
			Cx.background_executor().timer(Duration::from_millis(30)).await;
			let KeepGoing = Cx.update(|Cx| {
				let Some(host) = Cx.try_global::<Host>() else { return false };
				let Now = host.now_ms();
				let mut Changed = false;
				let mut AllSettled = true;
				for P in host.docks.iter().flat_map(|D| &D.placed) {
					let mut G = P.glass.borrow_mut();
					Changed |= G.tick(Now);
					AllSettled &= G.settled();
				}
				if Changed {
					crate::shell::cover::refresh_dock_windows(Cx);
				}
				!AllSettled
			});
			if !KeepGoing {
				break;
			}
		}
	})
	.detach();
}

fn apply_opaque(Cx: &mut App) {

	let Some(On) = Cx.try_global::<Host>().map(|H| H.prefs.effective_plain()) else { return };
	set_plain(Cx, On);

}

pub(super) fn sync_plain(Cx: &mut App) {

	let Some((Opaque, Hide, Zoomed)) = Cx.try_global::<Host>().map(|H| {
		(H.prefs.effective_plain(), H.prefs.hide_maximized, H.docks.iter().any(|D| super::thin::is_zoomed_on(D.id, Cx)))
	}) else {
		return;
	};
	let On = Opaque || (Hide && Zoomed);
	if super::look::plain() == On {
		return;
	}
	set_plain(Cx, On);

}

fn set_plain(Cx: &mut App, On: bool) {

	let Some(host) = Cx.try_global::<Host>() else { return };
	super::look::set_plain(On);
	let Glasses: Vec<Rc<RefCell<IslandGlass>>> = host.docks.iter().flat_map(|D| D.placed.iter().map(|P| P.glass.clone())).collect();
	Cx.spawn(async move |Cx| {
		for G in Glasses {
			G.borrow_mut().set_plain(On);
		}
		let _ = Cx.update(|Cx| {
			crate::shell::cover::refresh_dock_windows(Cx);
			super::band_backdrop::refresh(Cx);
			if !On {
				wake_glass_poll(Cx);
			}
		});
	})
	.detach();

}

fn apply_opacity(Cx: &mut App) {

	let Some(host) = Cx.try_global::<Host>() else { return };
	let Op = host.prefs.opacity;
	let Plain = host.prefs.opaque;
	super::look::set_opacity(Op);
	fw_win::glass::set_tint_opacity_override(Op.map(|v| f32::from(v) / 100.0));
	let Glasses: Vec<Rc<RefCell<IslandGlass>>> = host.docks.iter().flat_map(|D| D.placed.iter().map(|P| P.glass.clone())).collect();
	Cx.spawn(async move |Cx| {
		let mut LeavingZero = false;
		for G in Glasses {
			let mut G = G.borrow_mut();
			LeavingZero |= G.opacity_zero() && Op != Some(0);
			G.set_opacity_zero(Op == Some(0));
		}
		let _ = Cx.update(|Cx| {
			crate::shell::cover::refresh_dock_windows(Cx);
			if !Plain && LeavingZero {
				wake_glass_poll(Cx);
			}
		});
	})
	.detach();

}

fn keep_peek(Pointer: Option<(i32, i32)>, islands: Option<&layout::Islands>, OursOpen: bool) -> bool {

	if OursOpen {
		return true;
	}
	let (Some((X, Y)), Some(I)) = (Pointer, islands) else { return false };
	[I.left, I.middle, I.right]
		.iter()
		.any(|R| R.right > R.left && X >= R.left - 8i32 && X < R.right + 8i32 && Y >= R.top - 8i32 && Y < R.bottom + 8i32)

}

fn slide_ends_hidden(Sliding: bool, Tucked: bool) -> bool {
	Sliding && Tucked
}

fn ours_open(Cx: &App) -> bool {
	super::panel::is_open(Cx) || super::app_menu::is_open(Cx) || super::island_menu::is_open(Cx) || super::sys_menu::is_open(Cx) || super::hover_preview::is_shown(Cx)
}

fn hidden_for_fullscreen(Told: bool, PeekUntil: Option<Instant>, Now: Instant) -> bool {
	Told && !PeekUntil.is_some_and(|Until| Now < Until)
}

pub fn peek_over_fullscreen(Cx: &mut App) {

	let Some(host) = host_mut(Cx) else { return };
	let Id = host.active;
	let Some(D) = host.dock_mut(Id) else { return };
	D.fullscreen = false;
	D.peek_until = Some(Instant::now() + PEEK_FOR);
	apply_visibility(Id, Cx);
	look_at_peek_end(Id, Cx);

}

fn look_at_peek_end(Id: MonId, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(PEEK_FOR + Duration::from_millis(60)).await;
		Cx.update(|Cx| end_peek(Id, Cx));
	})
	.detach();
}

fn end_peek(Id: MonId, Cx: &mut App) {

	let Now = Instant::now();
	let Some(host) = host_mut(Cx) else { return };
	let Some(D) = host.dock_mut(Id) else { return };
	if D.peek_until.is_none_or(|Until| Now < Until) {
		return;
	}
	let rect = D.monitor.rect;
	if fw_win::dock::fullscreen::foreground().is_some_and(|F| F.own && !F.rect.covers(&rect)) {
		D.peek_until = Some(Now + PEEK_FOR);
		look_at_peek_end(Id, Cx);
		return;
	}
	let islands = D.geo.as_ref().map(|G| G.islands);
	if keep_peek(cursor_px(), islands.as_ref(), ours_open(Cx)) {
		let Some(host) = host_mut(Cx) else { return };
		let Some(D) = host.dock_mut(Id) else { return };
		D.peek_until = Some(Now + PEEK_FOR);
		look_at_peek_end(Id, Cx);
		return;
	}
	let Some(host) = host_mut(Cx) else { return };
	let Some(D) = host.dock_mut(Id) else { return };
	D.peek_until = None;
	let On = fw_win::dock::fullscreen::on_monitor(D.monitor.rect);
	if On != D.fullscreen {
		D.fullscreen = On;
		apply_visibility(Id, Cx);
	}

}

fn look_for_fullscreen(Cx: &mut App) -> bool {

	let Some(host) = Cx.try_global::<Host>() else { return false };
	if !host.has_secondary() {
		return true;
	}
	let Now = Instant::now();
	let Verdicts: Vec<(MonId, bool)> =
		host.docks.iter().filter(|D| !D.id.is_home()).map(|D| (D.id, hidden_for_fullscreen(fw_win::dock::fullscreen::on_monitor(D.monitor.rect), D.peek_until, Now))).collect();
	let mut Changed = Vec::new();
	let mut Again = false;
	if let Some(H) = host_mut(Cx) {
		for (Id, On) in Verdicts {
			let Some(D) = H.dock_mut(Id) else { continue };
			let SeenBefore = D.fullscreen_since.is_some();
			let On = settled_fullscreen(On, D.fullscreen, &mut D.fullscreen_since, Now);
			if !SeenBefore && !On && D.fullscreen_since.is_some() {
				Again = true;
				if log::log_enabled!(log::Level::Info) {
					log::info!("dock: full screen for now on {}: {}", D.name.as_deref().unwrap_or("the main monitor"), fw_win::dock::fullscreen::seen_on(D.monitor.rect));
				}
			}
			if D.fullscreen != On {
				D.fullscreen = On;
				Changed.push(Id);
			}
		}
	}
	for Id in Changed {
		apply_visibility(Id, Cx);
	}
	if Again {
		Cx.spawn(async move |Cx| {
			Cx.background_executor().timer(FULLSCREEN_SETTLES + Duration::from_millis(10)).await;
			Cx.update(look_for_fullscreen);
		})
		.detach();
	}
	true

}

fn settled_fullscreen(Seen: bool, Hidden: bool, Since: &mut Option<Instant>, Now: Instant) -> bool {

	if !Seen {
		*Since = None;
		return false;
	}
	let First = *Since.get_or_insert(Now);
	Hidden || Now.duration_since(First) >= FULLSCREEN_SETTLES

}

fn reload(Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let (Stamp, Fresh) = Cx.background_executor().spawn(async { (file_stamp(), Settings::load_followed()) }).await;
		Cx.update(|Cx| {
			let Fresh = Fresh.map(|(settings, File)| {
				Settings::follow_file(File);
				settings
			});
			apply_reloaded(Fresh, Stamp, Cx)
		});
	})
	.detach();
}

pub fn switch_stops(WasOn: bool, NowOn: bool) -> bool {
	WasOn && !NowOn
}

fn apply_reloaded(Fresh: Option<Settings>, Stamp: Option<SystemTime>, Cx: &mut App) {

	let Fresh = Fresh.map(|mut s| {
		super::parts::hold_on_as_shell(&mut s);
		s
	});
	let Some(Fresh) = Fresh else {
		if let Some(host) = host_mut(Cx) {
			host.settings_stamp = Stamp;
		}
		return;
	};
	let WasOn = host_mut(Cx).map(|H| std::mem::replace(&mut H.switch_on, Fresh.dock_enabled));
	if WasOn.is_some_and(|WasOn| switch_stops(WasOn, Fresh.dock_enabled)) {
		log::info!("dock: the switch is off in the settings file; stopping");
		crate::shell::exits::log_exit(crate::shell::exits::Exit::SwitchOff, "");
		crate::shell::taskbar_hide::release_autohide_now();
		shutdown(Cx);
		return;
	}
	let mut Fresh = Fresh;
	super::tray_strip::apply_compact(Fresh.dock_tray_compact, Fresh.dock_tray_two_rows, Cx);
	super::tray_strip::apply_all_icons(Fresh.dock_tray_all_icons, Cx);
	let SizeVerdict = host_mut(Cx).map(|H| H.live.file(Instant::now(), Fresh.dock_size.permille()));
	if let Some(SizeFile::Keep { recheck: Recheck }) = SizeVerdict
		&& let Some(host) = Cx.try_global::<Host>()
	{
		Fresh.dock_size = host.prefs.size;
		if let Some(After) = Recheck {
			Cx.spawn(async move |Cx| {
				Cx.background_executor().timer(After).await;
				Cx.update(|Cx| {
					if let Some(host) = host_mut(Cx) {
						host.live.recheck_fired();
					}
					reload(Cx);
				});
			})
			.detach();
		}
	}
	Fresh.apply_side_effects();
	let New = Prefs::of(&Fresh);
	fw_win::dock::attention::set_ignored(Fresh.dock_ignore_attention);
	Cx.set_global(Fresh);
	if super::parts::runs(Cx.global::<Settings>(), super::parts::Part::Desktop) {
		crate::settings::refresh_interface_font(Cx);
	}
	if let Some(Env) = Cx.try_global::<Env>()
		&& Env.accent != fw_win::accent::color()
	{
		let Scale = Env.scale;
		publish_env(Scale, Cx);
	}
	super::notif_state::sync(Cx);
	super::backdrop::set_adaptive(Cx.global::<Settings>().dock_adaptive_tone);
	sync_tone_watch(Cx);
	super::cal_feed::sync(&Cx.global::<Settings>().dock_calendar_url);
	fw_win::dock::preview::set_size(Cx.global::<Settings>().dock_preview_size.max(1) as f32 / 100.0);
	let Some(host) = host_mut(Cx) else { return };
	host.settings_stamp = Stamp;
	let Ch = changes(&host.prefs, &New);
	let PopupChanged = host.prefs.popup_no_glass != New.popup_no_glass;
	let Repaint = host.prefs.app_theme
		|| New.app_theme
		|| host.prefs.text_color != New.text_color
		|| host.prefs.other_same != New.other_same
		|| host.prefs.other_size != New.other_size;
	let Rehost = host.prefs.merge_left != New.merge_left;
	fw_win::dock::layout::set_radius(New.radius as f32);
	fw_win::dock::layout::set_edge_gap(New.edge_gap as f32);
	fw_win::dock::layout::set_icon_gap(New.icon_gap as f32);
	super::thin::set_window_titles(New.window_titles);
	super::task_feed::set_all_desktops(New.all_desktops);
	super::look::set_follows_app_theme(New.app_theme);
	super::look::set_popup_no_glass(New.popup_no_glass);
	super::look::set_text_color(New.text_color);
	host.prefs = New.clone();
	let Left = host.home().left.clone();
	crate::settings::apply_window_theme(Cx);
	if PopupChanged {
		let Cause = fw_win::dock::panel::CloseCause::LayoutChanged;
		super::panel::close(Cause, Cx);
		super::app_menu::close(Cause, Cx);
		super::island_menu::close(Cause, Cx);
	}
	if Ch.position {
		sync_docks_at_new_edge(Cx);
		apply_reserve(Cx);
	}
	if Rehost {
		rehost_left(Cx);
	}
	if Ch.size {
		perform(size_live::FROM_FILE, Cx);
	} else if SizeVerdict == Some(SizeFile::Take { settle: true }) {
		perform(size_live::AT_REST, Cx);
	}
	if (Ch.reserve || Ch.autohide) && !Ch.size {
		apply_reserve(Cx);
	}
	if Ch.autohide {
		sync_autohide(Cx);
	}
	if Ch.opaque {
		apply_opaque(Cx);
		super::band_backdrop::on_settings(Cx);
		if Cx.try_global::<Host>().is_some_and(|H| H.prefs.unified) {
			request_layout(Cx);
		}
	}
	if Ch.magnify {
		for (_, Middle) in middle_islands(Cx) {
			Middle.update(Cx, |_, Cx| Cx.notify());
		}
		for Island in left_islands(Cx) {
			Island.update(Cx, |_, Cx| Cx.notify());
		}
	}
	if Ch.opacity {
		apply_opacity(Cx);
	}
	if Ch.city
		&& let Some(Left) = &Left
	{
		Left.update(Cx, |v, Cx| v.set_weather_source(&New.city, New.location, Cx));
	}
	if Ch.weather_unit
		&& let Some(Left) = &Left
	{
		Left.update(Cx, |v, Cx| v.set_weather_fahrenheit(New.fahrenheit, Cx));
	}
	if Ch.search {
		super::plan::set_search_mode(New.search);
		super::plan::set_start_main_only(New.start_main_only);
		for Island in left_islands(Cx) {
			Island.update(Cx, |v, Cx| v.search_setting_changed(Cx));
		}
	}
	if Ch.monitors {
		sync_docks(Cx);
		request_layout(Cx);
	} else if Ch.apps {
		refresh_apps(Cx);
	}
	if Ch.app_icon {
		let Wanted = New.app_icon.clone();
		Cx.spawn(async move |Cx| {
			Cx.background_executor()
				.spawn(async move {
					fw_win::dock::linkicon::set_own_app_icon(Wanted.as_deref(), true);
					fw_win::dock::linkicon::refresh_now();
				})
				.await;
			let _ = Cx.update(refresh_apps);
		})
		.detach();
	}
	if Ch.side_size && !Ch.size {
		super::panel::close(fw_win::dock::panel::CloseCause::LayoutChanged, Cx);
		super::tray_strip::layout_changed(Cx);
		for Island in left_islands(Cx) {
			Island.update(Cx, |v, Cx| v.search_setting_changed(Cx));
		}
		for Right in right_islands(Cx) {
			Right.update(Cx, |v, Cx| v.drives_changed(Cx));
		}
		request_layout(Cx);
		apply_reserve(Cx);
		super::thin::task_changed();
		let Ids: Vec<MonId> = Cx.try_global::<Host>().map(|H| H.docks.iter().map(|D| D.id).collect()).unwrap_or_default();
		for Id in Ids {
			resync_glass_of(Id, Cx);
		}
	}
	if Ch.side && !Ch.side_size {
		request_layout(Cx);
		super::thin::task_changed();
		let Ids: Vec<MonId> = Cx.try_global::<Host>().map(|H| H.docks.iter().map(|D| D.id).collect()).unwrap_or_default();
		for Id in Ids {
			resync_glass_of(Id, Cx);
		}
	}
	if Ch.unified {
		super::panel::close(fw_win::dock::panel::CloseCause::LayoutChanged, Cx);
		for Right in right_islands(Cx) {
			Right.update(Cx, |_, Cx| Cx.notify());
		}
		request_layout(Cx);
	}
	if Ch.status {
		for Right in right_islands(Cx) {
			Right.update(Cx, |v, Cx| v.drives_changed(Cx));
		}
	}
	for Right in right_islands(Cx) {
		Right.update(Cx, |v, Cx| {
			v.clock_setting_changed(Cx);
			v.network_speed_changed(Cx);
		});
	}
	let TaskbarFirst = crate::shell::taskbar_hide::goes_first(Cx);
	if TaskbarFirst {
		crate::shell::taskbar_hide::on_settings(Cx);
	}
	crate::shell::cover::on_settings(Cx);
	crate::shell::keylayer::on_settings(Cx);
	crate::shell::trayhost::on_settings(Cx);
	if !TaskbarFirst {
		crate::shell::taskbar_hide::on_settings(Cx);
	}
	super::thin::on_settings(Cx);
	super::lang_hint::on_settings(Cx);
	crate::shell::cover::refresh_dock_windows(Cx);
	super::corners::refresh(Cx);
	super::gaps::on_settings(Cx);
	super::bin_feed::on_settings(Cx);
	super::band_backdrop::on_settings(Cx);
	super::hyperisland::on_settings(Cx);
	if Repaint {
		Cx.refresh_windows();
	}

}

fn perform(redo: Redo, Cx: &mut App) {
	for step in redo.steps() {
		match step {
			Step::Environment => {
				let Scale = Cx.try_global::<Env>().map_or(1.0, |E| E.scale);
				publish_env(Scale, Cx);
			}
			Step::ClosePanels => super::panel::close(fw_win::dock::panel::CloseCause::LayoutChanged, Cx),
			Step::TrayStrip => super::tray_strip::layout_changed(Cx),
			Step::Windows => request_layout(Cx),
			Step::ReservedBand => apply_reserve(Cx),
			Step::Icons => {
				for (_, Middle) in middle_islands(Cx) {
					Middle.update(Cx, |v, Cx| v.size_changed(Cx));
				}
			}
		}
	}
}

fn on_size_message(M: SizeMsg, Cx: &mut App) {

	let Out = match host_mut(Cx) {
		Some(host) => host.live.message(Instant::now(), M),
		None => return,
	};
	run_size_out(Out, Cx);

}

fn run_size_out(Out: size_live::Out, Cx: &mut App) {

	for act in Out.acts {
		if let Act::Layout(Permille) = act
			&& let Some(host) = host_mut(Cx)
		{
			host.prefs.size = super::size_pref::DockSizePref::from_permille(Permille);
		}
		perform(act.redo(), Cx);
	}
	if let Some(Wait) = Out.wake {
		Cx.spawn(async move |Cx| {
			Cx.background_executor().timer(Wait).await;
			Cx.update(|Cx| {
				let Next = match host_mut(Cx) {
					Some(host) => host.live.tick(Instant::now()),
					None => return,
				};
				run_size_out(Next, Cx);
			});
		})
		.detach();
	}

}

fn file_stamp() -> Option<SystemTime> {
	crate::settings::path().and_then(|P| std::fs::metadata(P).ok()).and_then(|M| M.modified().ok())
}

static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn restart_requested() -> bool {
	RESTART.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn shutdown(Cx: &mut App) {

	if !Cx.has_global::<Host>() {
		return;
	}
	super::corners::stop(Cx);
	super::gaps::stop(Cx);
	super::bin_feed::stop(Cx);
	super::band_backdrop::stop(Cx);
	super::hyperisland::stop(Cx);
	let mut host = Cx.remove_global::<Host>();
	super::parts_status::stop();
	crate::shell::keylayer::stop(Cx);
	crate::shell::taskbar_hide::stop(Cx);
	crate::shell::live::stop(Cx);
	crate::shell::trayhost::stop(Cx);
	crate::shell::cover::stop(Cx);
	super::thin::shutdown(Cx);
	super::lang_hint::shutdown(Cx);
	super::panel::shutdown(Cx);
	fw_win::dock::system::watch_all_monitors(false);
	host.secondary_watch = None;
	host.tone_watch = None;
	for Dock in &mut host.docks {
		close_windows(Dock, Cx);
	}
	drop(host);
	log::info!("dock: stopped");
	Cx.quit();

}

#[allow(clippy::too_many_arguments)]
fn open_island<V: Render + 'static>(
	rect: Rect,
	Scale: f32,
	Display: Option<DisplayId>,
	Mon: MonId,
	kind: Kind,
	Framed: bool,
	Build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
	Cx: &mut App,
) -> Option<(AnyWindowHandle, isize, Entity<V>)> {

	let (X, Y, W, H) = plan::logical(rect, Scale);
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(X), px(Y)), size(px(W), px(H))))),
		window_min_size: Some(size(px(1.0), px(1.0))),
		display_id: Display,
		titlebar: None,
		focus: false,
		show: true,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: WindowBackgroundAppearance::Transparent,
		inactive_frame_interval: None,
		..Default::default()
	};
	let Inner: Rc<RefCell<Option<Entity<V>>>> = Rc::new(RefCell::new(None));
	let Slot = Inner.clone();
	let Handle = match Cx.open_window_sync(Opts, move |Window, Cx| {
		let View = Build(Window, Cx);
		*Slot.borrow_mut() = Some(View.clone());
		Cx.new(|_| Frame { inner: View, mon: Mon, kind, inset: Framed })
	}) {
		Ok(H) => H,
		Err(E) => {
			log::error!("dock: cannot open an island: {E:#}");
			return None;
		}
	};
	let Hwnd = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).ok()?;
	let Entity = Inner.borrow_mut().take()?;
	Some((Handle.into(), Hwnd, Entity))

}

pub fn run(Messages: Option<UnboundedReceiver<String>>, Cx: &mut App) {

	#[cfg(windows)]
	fw_win::stdhandles::drop_null_std_handles();
	let Prefs = Prefs::of(Cx.global::<Settings>());
	super::look::set_follows_app_theme(Prefs.app_theme);
	super::look::set_popup_no_glass(Prefs.popup_no_glass);
	super::look::set_text_color(Prefs.text_color);
	super::look::set_plain(Prefs.effective_plain());
	super::thin::set_window_titles(Prefs.window_titles);
	fw_win::dock::attention::set_ignored(Cx.global::<Settings>().dock_ignore_attention);
	super::task_feed::set_all_desktops(Prefs.all_desktops);
	super::look::set_opacity(Prefs.opacity);
	fw_win::glass::set_tint_opacity_override(Prefs.opacity.map(|v| f32::from(v) / 100.0));
	super::backdrop::set_adaptive(Cx.global::<Settings>().dock_adaptive_tone);
	super::cal_feed::sync(&Cx.global::<Settings>().dock_calendar_url);
	super::plan::set_search_mode(Prefs.search);
	super::plan::set_start_main_only(Prefs.start_main_only);
	let (Tx, mut Events) = futures::channel::mpsc::unbounded::<SystemEvent>();
	let System = match DockSystem::start(move |E| {
		let _ = Tx.unbounded_send(E);
	}) {
		Ok(s) => Some(s),
		Err(E) => {
			log::error!("dock: the system watcher did not start: {E:#}");
			None
		}
	};
	let Area = System.as_ref().and_then(|s| s.placement_area()).or_else(|| fw_win::dock::primary_monitor().map(|M| (M, M.work)));
	let Some((Monitor, Area)) = Area else {
		log::error!("dock: this session has no monitor to put the dock on");
		crate::shell::exits::log_exit(crate::shell::exits::Exit::NoMonitor, "");
		Cx.quit();
		return;
	};
	let Scale = Monitor.scale();
	let Size = fitted_factor(&Prefs, &Monitor, true);
	let SideSize = fitted_side_factor(&Prefs, &Monitor, true);
	let Env = Env::read_sized(Scale, Size);
	Cx.set_global(Env);

	let Lines = super::right::clock_lines(super::right::clock_seconds_on(Cx), Cx);
	let Left = plan::left_length(true, Content::HOME.search, Prefs.position == DockEdge::Right, Prefs.merge_left, None, None);
	let Widths = Widths { left: Left, middle: plan::middle_width_at_rest(2, 0), right: plan::right_width(&Lines) };
	let Geo = geo_for(&Monitor, Area, Widths, Size, SideSize, Prefs.side_tall, Prefs.apps_left, Prefs.start_space(fw_win::dock::size::unit(Scale, Size), fw_win::dock::size::unit(Scale, SideSize)), Prefs.position, Prefs.unified, Prefs.merge_left);

	let mut Home = Dock {
		id: MonId::HOME,
		name: None,
		monitor: Monitor,
		placed: Vec::new(),
		left: None,
		middle: None,
		right: None,
		widths: Widths,
		geo: Some(Geo),
		content: Content::HOME,
		left_pins: 0,
		fullscreen: false,
		fullscreen_since: None,
		peek_until: None,
		tucked: false,
		slide_gen: 0,
		sliding: false,
		slide_each: Vec::new(),
		inside_at: None,
		edge_since: None,
		live_middle_glass: None,
		right_shift: (0, 0),
		slide_offset: (0, 0),
		region: None,
		side_drop: 0,
		told_bands: Vec::new(),
	};
	let (City, Locate) = (Prefs.city.clone(), Prefs.location);
	if !make_islands(&mut Home, &Geo, Scale, &Lines, &City, Locate, Cx) || (Geo.merged && Home.placed.len() != 2) {
		close_windows(&mut Home, Cx);
		log::error!("dock: could not open its islands");
		crate::shell::exits::log_exit(crate::shell::exits::Exit::NoIsland, "");
		drop(System);
		Cx.quit();
		return;
	}
	log::info!(
		target: "foldwick::start",
		"dock: its islands were opened {} ms after its process was created{}",
		fw_win::process_age_ms(),
		fw_win::explorer_age_ms().map_or(String::new(), |ms| format!(", {ms} ms after Explorer's"))
	);
	let PanelLeft = Home.left.clone();
	let SysRight = Home.right.clone();
	let TrayRight = Home.right.clone();
	let PanelGlass = Home.placed_of(if Geo.merged { Kind::Middle } else { Kind::Left }).map(|P| P.glass.clone());
	let PanelRightGlass = Home.placed_of(Kind::Right).map(|P| P.glass.clone());
	let Fullscreen = System.as_ref().is_some_and(|s| s.fullscreen());
	Home.fullscreen = Fullscreen;
	let host = Host {
		system: System,
		docks: vec![Home],
		next_id: 1,
		active: MonId::HOME,
		clock_width: plan::clock_width(&Lines),
		prefs: Prefs.clone(),
		settings_stamp: file_stamp(),
		switch_on: Cx.try_global::<Settings>().is_some_and(|s| s.dock_enabled),
		started: Instant::now(),
		live: SizeLive::new(Prefs.size.permille()),
		secondary_watch: None,
		autohide_watch: None,
		last_primary: fw_win::dock::primary_monitor(),
		wake_gen: 0,
		tone_watch: None,
	};
	let Setup = setup_jobs(host.home(), &Geo);
	Cx.set_global(host);
	if let Some(Wanted) = Prefs.app_icon.clone() {
		Cx.spawn(async move |Cx| {
			Cx.background_executor()
				.spawn(async move { fw_win::dock::linkicon::set_own_app_icon(Some(&Wanted), false) })
				.await;
			let _ = Cx.update(refresh_apps);
		})
		.detach();
	}
	Cx.refresh_windows();
	let Display = Cx.primary_display().map(|D| D.id());
	if let (Some(Left), Some(Glass)) = (PanelLeft, PanelGlass) {
		super::panel::init(Glass, Left, Display, Scale, Geo.placements.left.glass, Cx);
	}
	if let Some(Glass) = PanelRightGlass {
		super::panel::init_control_centre(Glass, Display, Scale, Geo.placements.right.glass, Cx);
	}
	super::panel::init_extra(Cx);
	if let Some(Right) = SysRight {
		super::notif_state::init(Right.clone(), Cx);
		super::sysstate::start(Right, Cx);
	}
	let Dark = Env.dark;
	on_message_loop(Cx, move || start_windows(Setup, Dark));
	if Fullscreen {
		apply_visibility(MonId::HOME, Cx);
	}
	apply_reserve(Cx);
	sync_autohide(Cx);
	sync_tone_watch(Cx);
	super::corners::start(Cx);
	super::gaps::on_settings(Cx);
	super::hyperisland::on_settings(Cx);
	super::bin_feed::on_settings(Cx);
	super::thin::start(Cx);
	super::band_backdrop::start(Cx);
	super::lang_hint::start(Cx);
	if let Some(Right) = TrayRight {
		super::tray_strip::start(Right, Cx);
	}
	crate::shell::cover::on_settings(Cx);
	crate::shell::keylayer::on_settings(Cx);
	crate::shell::keylayer::watch(Cx, crate::shell::keylayer::Role::Dock);
	crate::shell::trayhost::on_settings(Cx);
	crate::shell::taskbar_hide::on_settings(Cx);
	super::parts_status::start(Cx);
	crate::shell::live::start(Cx);
	let (StartupReadyTx, StartupReadyRx) = std::sync::mpsc::channel::<()>();
	if std::env::var_os(fw_win::shellhost::ready::VAR).is_some() {
		crate::shell::startup::run_once_per_sign_in(Some(StartupReadyRx));
		crate::shell::theme::watch();
		let _ = std::thread::Builder::new().name("restore network drives".into()).spawn(|| {
			for (Letter, Answer) in fw_win::network::restore_remembered_drives() {
				if Answer == 0 {
					log::info!("shell: network drive {Letter}: connected again");
				} else {
					log::warn!("shell: network drive {Letter}: not connected again (error {Answer})");
				}
			}
		});
	}
	on_message_loop(Cx, move || {
		let _ = StartupReadyTx.send(());
		match fw_win::shellhost::ready::signal_if_asked() {
			Ok(true) => {
				crate::shell::timing::mark("the guard was told the desktop is ready");
				log::info!("shell: the guard was told the desktop is ready")
			}
			Ok(false) => {}
			Err(E) => log::warn!("shell: the guard could not be told the desktop is ready: {E}"),
		}
	});
	sync_docks(Cx);

	Cx.spawn(async move |Cx| {
		while let Some(Ev) = Events.next().await {
			Cx.update(|Cx| on_system_event(Ev, Cx));
		}
	})
	.detach();

	if let Some(mut Messages) = Messages {
		Cx.spawn(async move |Cx| {
			while let Some(Line) = Messages.next().await {
				if crate::search_pipe::is_reply(&Line) {
					Cx.update(|Cx| super::start::on_files_reply(&Line, Cx));
					continue;
				}
				match control::parse_command(&Line) {
					Command::Restart => {
						let Age = fw_win::process_age_ms();
						if Age < 4_000u64 {
							Cx.background_executor().timer(Duration::from_millis(4_000u64 - Age)).await;
						}
						crate::shell::exits::log_exit(crate::shell::exits::Exit::RestartMessage, "");
						RESTART.store(true, std::sync::atomic::Ordering::Relaxed);
						crate::shell::taskbar_hide::release_autohide_now();
						Cx.update(shutdown);
						break;
					}
					Command::Stop => {
						crate::shell::exits::log_exit(crate::shell::exits::Exit::StopMessage, "");
						crate::shell::taskbar_hide::release_autohide_now();
						Cx.update(shutdown);
						break;
					}
					Command::Reload => Cx.update(reload),
					Command::Snip => Cx.update(crate::snip::start),
					Command::ToggleNotifications => Cx.update(|Cx| super::panel::toggle_notifications_on(MonId::HOME, Cx)),
					Command::ToggleCalendar => Cx.update(|Cx| super::panel::toggle_calendar_on(MonId::HOME, Cx)),
					Command::Size(M) => Cx.update(|Cx| on_size_message(M, Cx)),
					Command::Nothing => {}
				}
			}
		})
		.detach();
	}

	Cx.spawn(async move |Cx| {
		loop {
			let Wait = Cx.update(|Cx| {
				let host = Cx.try_global::<Host>()?;
				let Now = host.now_ms();
				let mut Changed = false;
				let mut AllSettled = true;
				for P in host.docks.iter().flat_map(|D| &D.placed) {
					let mut G = P.glass.borrow_mut();
					Changed |= G.tick(Now);
					AllSettled &= G.settled();
				}
				if Changed {
					crate::shell::cover::refresh_dock_windows(Cx);
				}
				Some(Duration::from_millis(if AllSettled { 1000 } else { 100 }))
			});
			let Some(Wait) = Wait else { break };
			Cx.background_executor().timer(Wait).await;
		}
	})
	.detach();

	Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(Duration::from_secs(5)).await;
			let Alive = Cx.update(|Cx| {
				let Some(host) = Cx.try_global::<Host>() else { return false };
				if file_changed(host.settings_stamp, file_stamp()) {
					reload(Cx);
				}
				true
			});
			if !Alive {
				break;
			}
		}
	})
	.detach();

	Cx.on_window_closed(|Cx, _| {
		if super::panel::only_panels_left(Cx) {
			crate::shell::exits::log_exit(crate::shell::exits::Exit::IslandsClosed, "");
			shutdown(Cx);
		}
	})
	.detach();

}

#[cfg(test)]
mod tests {
	use super::{Changes, Geo, Kind, MonId, Prefs, Settings, changes, file_changed, lowered, lowered_rect, panel_is_hit, region_differs, side_drop, slide_at, slide_delay, slide_enters_other, slide_offset, spring, switch_stops, HIDE_FOR, SHOW_FOR, STAGGER};
	use super::DockEdge;

	#[test]
	fn a_dock_brought_up_for_start_stays_up_for_its_moment() {

		use std::time::{Duration, Instant};
		let Now = Instant::now();
		assert!(super::hidden_for_fullscreen(true, None, Now), "a full-screen program in front hides the dock");
		assert!(!super::hidden_for_fullscreen(false, None, Now));
		let Until = Now + Duration::from_millis(1500);
		assert!(!super::hidden_for_fullscreen(true, Some(Until), Now), "the Windows key was just tapped over the program: the dock stays up");
		assert!(!super::hidden_for_fullscreen(true, Some(Until), Now + Duration::from_millis(1499)));
		assert!(super::hidden_for_fullscreen(true, Some(Until), Until), "the moment is over");
		assert!(!super::hidden_for_fullscreen(false, Some(Until), Now), "nothing full-screen in front: shown either way");

	}

	#[test]
	fn a_moment_of_full_screen_does_not_hide_a_secondary_dock() {

		use super::{FULLSCREEN_SETTLES, settled_fullscreen};
		use std::time::{Duration, Instant};
		let (T, Ms) = (Instant::now(), Duration::from_millis);
		let mut Since = None;
		assert!(!settled_fullscreen(true, false, &mut Since, T), "just seen: not yet");
		assert!(!settled_fullscreen(true, false, &mut Since, T + Ms(150)));
		assert!(!settled_fullscreen(false, false, &mut Since, T + Ms(160)), "it was gone again");
		assert!(!settled_fullscreen(true, false, &mut Since, T + Ms(300)), "the next one waits its own time");
		assert!(settled_fullscreen(true, false, &mut Since, T + Ms(300) + FULLSCREEN_SETTLES), "a game stays");
		assert!(settled_fullscreen(true, true, &mut Since, T + Ms(600)));
		assert!(!settled_fullscreen(false, true, &mut Since, T + Ms(610)), "the dock comes back at once");
		assert!(settled_fullscreen(true, true, &mut None, T), "a dock that is hidden already stays so");

	}

	#[test]
	fn the_space_beside_start_is_the_chosen_one_and_touching_overlaps_only_in_the_one_bar() {

		use fw_win::dock::layout::{self, Rect, Widths};
		let OneBar = crate::settings::DockMaximizedBackdrop::MergeBar;
		let BarOf = |Space: u8, Bar: bool| Settings { dock_apps_left: true, dock_left_centre_space: Space, dock_reserve: true, dock_backdrop_always: Bar, dock_backdrop_hide_maximized: false, dock_maximized_backdrop: OneBar, ..Default::default() };
		let With = |Space: u8, Bar: bool| Prefs::of(&BarOf(Space, Bar));
		assert_eq!(Prefs::of(&Settings { dock_left_centre_space: 0, ..Default::default() }).start_space(1.0, 1.0), None);
		assert_eq!(Prefs::of(&Settings { dock_left_centre: true, dock_left_centre_space: 20, ..Default::default() }).start_space(1.0, 1.0), Some(20.0));
		for Bar in [false, true] {
			assert_eq!(With(8, Bar).start_space(1.0, 1.0), Some(8.0));
			assert_eq!(With(48, Bar).start_space(1.0, 1.0), Some(48.0));
		}
		assert_eq!(With(0, false).start_space(1.0, 1.0), Some(0.0));
		assert_eq!(With(0, true).start_space(1.0, 1.0), Some(-6.0));
		assert_eq!(With(0, true).start_space(2.0, 1.0), Some(-3.0));
		assert_eq!(With(0, true).start_space(0.5, 1.5), Some(-8.0), "small Dock, big side islands: the apps' padding is the smaller one");
		assert_eq!(Prefs::of(&Settings { dock_reserve: false, ..BarOf(0, true) }).start_space(1.0, 1.0), Some(0.0));
		assert_eq!(Prefs::of(&Settings { dock_backdrop_hide_maximized: true, ..BarOf(0, true) }).start_space(1.0, 1.0), Some(0.0));
		assert!(changes(&With(0, true), &Prefs::of(&Settings { dock_backdrop_hide_maximized: true, ..BarOf(0, true) })).side, "the islands are laid out again");
		let Work = Rect::from_xywh(0, 0, 1920, 1080);
		let W = Widths { left: 330.0, middle: 600.0, right: 280.0 };
		let Right = |Space| layout::islands_sized_on_edge(Work, 1.0, 1.0, W, false, DockEdge::Right, true, Space);
		assert_eq!(Right(With(0, true).start_space(1.0, 1.0)), Right(None));

	}

	#[test]
	fn every_step_of_the_space_beside_start_holds_in_every_combination() {

		use crate::settings::{DockMaximizedBackdrop as Bar, DockPosition};
		use fw_win::dock::layout::{self, DOCK_PADDING, ICON_GAP, MARGIN_SIDE, MIDDLE_HEIGHT, MIDDLE_RESERVE, MIN_GAP, Rect, SIDE_HEIGHT, Widths, edge_axes, px};
		const STEPS: [u8; 8] = [0, 8, 12, 16, 20, 24, 32, 48];
		const SIZES: [f32; 4] = [0.5, 0.85, 1.0, 1.5];
		const PLATE: f32 = ICON_GAP * 0.8;
		let W = Widths { left: 330.0, middle: 600.0, right: 280.0 };
		let Base = Settings { dock_reserve: true, dock_backdrop_hide_maximized: false, ..Default::default() };
		let Always = |Bar| Settings { dock_backdrop_always: true, dock_maximized_backdrop: Bar, ..Base.clone() };
		let Styles = [
			("one bar, merged glass", true, Always(Bar::MergeBar)),
			("one bar, blur", false, Always(Bar::Blur)),
			("one bar, solid", false, Always(Bar::Solid)),
			("one bar, merged glass, a followed theme without glass", false, Settings { dock_bar_app_theme: true, theme: crate::settings::ThemePref::Black, ..Always(Bar::MergeBar) }),
			("one bar, merged glass, no room kept for the Dock", false, Settings { dock_reserve: false, ..Always(Bar::MergeBar) }),
			("one bar, merged glass, away while a window is maximised", false, Settings { dock_backdrop_hide_maximized: true, ..Always(Bar::MergeBar) }),
			("a bar only while a window is maximised", false, Settings { dock_maximized_backdrop: Bar::MergeBar, ..Base.clone() }),
			("separate islands", false, Settings { dock_maximized_backdrop: Bar::Off, ..Base.clone() }),
		];
		let OnMain = |Work: Rect, U: f32, Su: f32, AppsLeft: bool, Centre: bool| {
			let (Lw, Mw, Rw) = (px(W.left, Su), px(W.middle, U), px(W.right, Su));
			let (Side, Gap) = (px(MARGIN_SIDE, U), px(MIN_GAP, U));
			let (Left, Right) = (Work.left + Side, Work.right - Side - Rw);
			let (RoomL, RoomR) = (Left + Lw + Gap, Right - Gap);
			let Mw = Mw.min((RoomR - RoomL).max(0));
			let Centred = Work.left + (Work.width() - Mw) / 2;
			let X = if AppsLeft { RoomL + px(MIDDLE_RESERVE, U).min((RoomR - Mw - RoomL).max(0)) } else { Centred.clamp(RoomL, (RoomR - Mw).max(RoomL)) };
			let (Left, X) = if Centre && !AppsLeft {
				let Extra = px(MIDDLE_RESERVE, U).min((RoomR - RoomL - Mw).max(0));
				let Group = Lw + Gap + Extra + Mw;
				let Start = (Work.left + (Work.width() - Group) / 2).clamp(Left, (RoomR - Group).max(Left));
				(Start, Start + Lw + Gap + Extra)
			} else {
				(Left, X)
			};
			[(Left, Lw, px(SIDE_HEIGHT, Su)), (X, Mw, px(MIDDLE_HEIGHT, U)), (Right, Rw, px(SIDE_HEIGHT, Su))]
		};
		let mut Seen = 0;
		for (Work, EverySize) in [(Rect::from_xywh(0, 0, 3840, 2160), true), (Rect::from_xywh(0, 0, 1100, 1100), false)] {
		for (Style, Merged, settings) in &Styles {
			for (AppsLeft, Centre, Position) in [(true, false, DockPosition::Bottom), (false, true, DockPosition::Bottom), (false, false, DockPosition::Bottom), (true, false, DockPosition::Right)] {
				for step in STEPS {
					let Prefs = Prefs::of(&Settings { dock_apps_left: AppsLeft, dock_left_centre: Centre, dock_left_centre_space: step, dock_position: Position, ..settings.clone() });
					let Edge = Prefs.position;
					for Scale in [1.0f32, 1.25, 1.5, 2.0] {
						for (Size, SideSize) in SIZES.into_iter().flat_map(|A| SIZES.map(|B| (A, B))) {
							if !EverySize && (Scale, Size, SideSize) != (1.0, 1.0, 1.0) {
								continue;
							}
							let (U, Su) = (Scale * Size, Scale * SideSize);
							let Place = |Space| layout::islands_sized_on_edge(Work, U, Su, W, Edge == DockEdge::Right, Edge, Prefs.apps_left, Space);
							let I = Place(Prefs.start_space(U, Su));
							let At = format!("{Style}, apps left {AppsLeft}, centred together {Centre}, {Position:?}, step {step}, {} px wide, scaling {Scale}, Dock {Size}, sides {SideSize}: {I:?}", Work.width());
							let (L, M, R) = (edge_axes(I.left, Edge), edge_axes(I.middle, Edge), edge_axes(I.right, Edge));
							assert!([L, M, R].iter().all(|X| X.width() > 0 && X.height() > 0), "{At}");
							assert!(layout::growth_room_on_edge(&I, U, Edge) >= 0 && M.right <= R.left && L.left >= 0, "{At}");
							let ButtonEnd = L.right - px(super::plan::SIDE_PAD, Su);
							assert!(ButtonEnd <= M.left - 1, "{At}");
							assert!(M.left + px(DOCK_PADDING, U) >= L.right + 2, "{At}");
							let Beside = (AppsLeft || Centre) && Edge == DockEdge::Bottom;
							if step == 0 && Beside {
								assert_eq!(L.right - M.left, if *Merged { super::touch_overlap_px(U, Su) } else { 0 }, "{At}");
							}
							let Plate = M.left + px(DOCK_PADDING - PLATE, U);
							assert!(Plate >= L.right + 2 || (step == 0 && *Merged && Beside && Plate >= ButtonEnd), "{At}");
							if step == 48 {
								if Edge == DockEdge::Bottom {
									assert_eq!([L, M, R].map(|X| (X.left, X.width(), X.height())), OnMain(Work, U, Su, AppsLeft, Centre), "{At}");
								} else {
									assert_eq!(I, layout::islands_sized_on_edge(Work, U, Su, W, true, Edge, false, None), "{At}");
								}
							}
							Seen += 1;
						}
					}
				}
			}
		}
		}
		assert_eq!(Seen, 8 * 4 * 8 * (4 * 16 + 1));

	}

	#[test]
	fn a_slide_away_is_not_cut_short() {

		assert!(super::slide_ends_hidden(true, true), "sliding away: it hides the islands at its end");
		assert!(!super::slide_ends_hidden(true, false), "sliding up: stopped, the islands are hidden at once");
		assert!(!super::slide_ends_hidden(false, true), "already away, no slide");
		assert!(!super::slide_ends_hidden(false, false));

	}

	#[test]
	fn tray_redraws_stop_only_after_the_dock_is_hidden() {

		assert!(super::dock_frame_visible(false, false, false), "an ordinary visible dock");
		assert!(super::dock_frame_visible(true, false, true), "keep drawing while it slides away");
		assert!(super::dock_frame_visible(false, false, true), "keep drawing while it slides back");
		assert!(super::dock_frame_visible(false, true, true), "a full-screen transition still in progress");
		assert!(!super::dock_frame_visible(true, false, false), "a tucked dock");
		assert!(!super::dock_frame_visible(false, true, false), "a dock hidden for a full-screen program");

	}

	#[test]
	fn a_dock_over_a_game_stays_while_the_pointer_is_on_it() {

		use fw_win::dock::layout::{Islands, Rect};
		let I = Islands { left: Rect::new(10, 1000, 110, 1060), middle: Rect::new(800, 1000, 1100, 1060), right: Rect::new(1800, 1000, 1900, 1060) };
		assert!(super::keep_peek(Some((900, 1030)), Some(&I), false), "on the middle island");
		assert!(super::keep_peek(Some((105, 995)), Some(&I), false), "a few px off an island's edge counts");
		assert!(!super::keep_peek(Some((900, 500)), Some(&I), false), "the pointer is back in the game");
		assert!(super::keep_peek(Some((900, 500)), Some(&I), true), "a menu or preview of the dock is open");
		assert!(!super::keep_peek(None, Some(&I), false), "no pointer read");
		assert!(!super::keep_peek(Some((900, 1030)), None, false), "a dock without geometry");
		let Empty = Islands { left: Rect::new(0, 0, 0, 0), middle: Rect::new(800, 1000, 1100, 1060), right: Rect::new(0, 0, 0, 0) };
		assert!(!super::keep_peek(Some((3, 3)), Some(&Empty), false), "an empty island has no area");

	}
	use fw_win::dock::hit::{self, Part};
	use fw_win::dock::layout::{self, Rect, Widths};
	use fw_win::dock::panel::{self as panel_geo, Side};
	use std::time::{Duration, UNIX_EPOCH};

	#[test]
	fn a_host_stops_when_the_switch_it_has_seen_on_is_off_in_the_file_and_only_then() {

		assert!(switch_stops(true, false), "switched off under a running dock: it stops by itself (issue 18)");
		assert!(!switch_stops(true, true), "still on");
		assert!(!switch_stops(false, true), "switched on under a dock that was started by hand: it stays");
		assert!(!switch_stops(false, false), "started by hand with the switch off: a file that still says off does not stop it");
		assert!(!Settings::default().dock_enabled);
		assert!(Settings::parse_lenient_pub("dock_enabled = true
").unwrap().dock_enabled);

	}
	#[test]
	fn a_region_given_again_after_a_layout_is_sent_even_when_its_pieces_are_the_same() {

		let Grown = hit::parts([44.0, 12.0, 600.0, 72.0], 24.0, &[[200.0, 4.0, 68.0, 68.0]], 700, 100);
		let Rest = hit::parts([44.0, 12.0, 600.0, 72.0], 24.0, &[], 700, 100);
		assert!(matches!(Grown.last(), Some(Part::Rect(r)) if *r == Rect::new(199, 3, 269, 73)));
		assert!(region_differs(None, &Grown));
		assert!(!region_differs(Some(&Grown), &Grown));
		assert!(region_differs(Some(&Grown), &Rest));
		assert!(region_differs(Some(&Rest), &Grown));
		assert!(region_differs(None, &[]));
		assert!(!region_differs(Some(&[]), &[]));

	}

	fn prefs(Reserve: bool, City: &str) -> Prefs {
		Prefs { reserve: Reserve, maximized_backdrop: Default::default(), backdrop_always: false, hide_maximized: false, position: fw_win::dock::layout::DockEdge::Bottom, city: City.into(), location: false, fahrenheit: false, size: Default::default(), all_monitors: true, apps_where: crate::settings::DockAppsWhere::All, pins_left: false, apps_left: false, left_centre: None, side_tall: false, side_same: true, side_size: 100, other_same: true, other_size: 100, status: Default::default(), search: Default::default(), start_main_only: false, autohide: false, opaque: false, window_titles: false, opacity: None, app_theme: false, theme_solid: false, popup_no_glass: false, radius: 24, edge_gap: 4, icon_gap: 10, magnify: crate::settings::DockMagnify::Full, text_color: None, pins_main_only: false, app_icon: None, all_desktops: false, unified: false, merge_left: false }
	}

	fn monitor(rect: Rect, Work: Rect) -> fw_win::dock::MonitorInfo {
		fw_win::dock::MonitorInfo { handle: 0, rect, work: Work, dpi: 96 }
	}

	#[test]
	fn a_second_monitors_dock_stands_inside_the_band_it_kept() {

		let Both = monitor(Rect::new(1920, 0, 3840, 1080), Rect::new(1920, 0, 3840, 952));
		assert_eq!(super::secondary_area(Both, DockEdge::Bottom, &[80]).1, Both.work);
		let Other = monitor(Rect::new(1920, 0, 3840, 1080), Rect::new(1920, 0, 3840, 1000));
		assert_eq!(super::secondary_area(Other, DockEdge::Bottom, &[80]).1, Other.rect);
		let Alone = monitor(Rect::new(0, 0, 1920, 1080), Rect::new(0, 0, 1920, 1032));
		assert_eq!(super::secondary_area(Alone, DockEdge::Bottom, &[]).1, Alone.work);
		let Right = monitor(Rect::new(1920, 0, 3840, 1080), Rect::new(1920, 0, 3792, 1080));
		assert_eq!(super::secondary_area(Right, DockEdge::Right, &[48]).1, Right.rect);

	}

	#[test]
	fn auto_hides_slide_moves_past_the_edge_and_turns_round_where_it_is() {

		let Screen = Rect::new(0, 0, 2560, 1440);
		let Wins = [(1, Rect::new(10, 1347, 300, 1430)), (2, Rect::new(900, 1393, 1600, 1436))];
		assert_eq!(slide_offset(DockEdge::Bottom, Screen, &Wins, 1.0), (0, 93));
		assert_eq!(slide_offset(DockEdge::Bottom, Screen, &Wins, 0.0), (0, 0));
		assert_eq!(slide_offset(DockEdge::Right, Screen, &Wins, 1.0), (2550, 0));
		assert_eq!(slide_offset(DockEdge::Bottom, Screen, &Wins, -0.1), (0, -9));

	}

	#[test]
	fn auto_hide_slide_rises_before_going_and_settles_on_a_spring_coming_up() {

		assert_eq!(slide_at(true, 0.0, 0.0), 0.0);
		assert!(slide_at(true, 0.0, HIDE_FOR / 3.0) < 0.0 && slide_at(true, 0.0, HIDE_FOR / 3.0) > -0.04);
		assert_eq!(slide_at(true, 0.0, HIDE_FOR), 1.0);
		let (mut Last, mut Low) = (0.0f32, 0.0f32);
		for I in 0..=60 {
			let P = slide_at(true, 0.0, HIDE_FOR * I as f32 / 60.0);
			Low = Low.min(P);
			if P > 0.0 {
				assert!(P >= Last, "once going, it only goes");
			}
			Last = P;
		}
		assert!(Low < -0.03);
		assert_eq!(slide_at(false, 1.0, 0.0), 1.0);
		assert!(slide_at(false, 1.0, 0.15) < 0.2);
		let mut Last = 1.0f32;
		for I in 0..=80 {
			let P = slide_at(false, 1.0, I as f32 * 0.005);
			assert!(P >= 0.0 && P <= Last, "{I}: {P} after {Last}");
			Last = P;
		}
		assert!(spring(SHOW_FOR - 0.01) < 0.01);
		assert_eq!(slide_at(false, 1.0, SHOW_FOR), 0.0);
		assert_eq!(slide_at(false, 0.5, 0.0), 0.5);
		assert!((slide_at(false, 0.5, 0.05) - 0.5 * spring(0.05)).abs() < 1e-6);
		assert!((slide_at(true, 0.4, HIDE_FOR) - 1.0).abs() < 1e-6);
		assert_eq!((slide_delay(false, Kind::Middle), slide_delay(false, Kind::Left)), (0.0, STAGGER));
		assert_eq!((slide_delay(true, Kind::Middle), slide_delay(true, Kind::Right)), (STAGGER, 0.0));

	}

	#[test]
	fn auto_hide_slide_does_not_cross_into_a_stacked_monitor() {

		let Upper = Rect::new(0, -1440, 3440, 0);
		let Wins = [(1, Rect::new(1, -80, 661, 8)), (2, Rect::new(1408, -110, 2034, 8)), (3, Rect::new(3287, -80, 3441, 8))];
		let Below = Rect::new(0, 0, 3440, 1440);
		assert!(slide_enters_other(DockEdge::Bottom, Upper, &Wins, &[Below]));
		assert!(!slide_enters_other(DockEdge::Bottom, Upper, &Wins, &[]));
		assert!(!slide_enters_other(DockEdge::Bottom, Upper, &Wins, &[Rect::new(0, -2880, 3440, -1440)]));
		assert!(!slide_enters_other(DockEdge::Bottom, Upper, &Wins, &[Rect::new(5000, 0, 8000, 1440)]));
		let Left = Rect::new(0, 0, 2560, 1440);
		let Side = [(1, Rect::new(2470, 10, 2552, 300))];
		assert!(slide_enters_other(DockEdge::Right, Left, &Side, &[Rect::new(2560, 0, 5120, 1440)]));
		assert!(!slide_enters_other(DockEdge::Right, Left, &Side, &[Rect::new(0, 1440, 2560, 2880)]));

	}

	#[test]
	fn auto_hide_comes_up_at_the_edge_and_goes_down_after_the_pointer_left() {

		use super::{AUTOHIDE_AFTER, autohide_decision};
		use std::time::Instant;
		let T0 = Instant::now();
		assert_eq!(autohide_decision(true, true, true, false, true, T0, T0, AUTOHIDE_AFTER), Some(false));
		assert_eq!(autohide_decision(true, false, false, true, true, T0, T0, AUTOHIDE_AFTER), Some(false), "the Start panel opened by the Windows key");
		assert_eq!(autohide_decision(true, false, true, false, true, T0, T0 + AUTOHIDE_AFTER * 3, AUTOHIDE_AFTER), None, "over the band, not at the edge");
		assert_eq!(autohide_decision(false, false, true, false, true, T0, T0 + AUTOHIDE_AFTER * 3, AUTOHIDE_AFTER), None);
		assert_eq!(autohide_decision(false, false, false, true, true, T0, T0 + AUTOHIDE_AFTER * 3, AUTOHIDE_AFTER), None);
		assert_eq!(autohide_decision(false, false, false, false, true, T0, T0 + AUTOHIDE_AFTER / 2, AUTOHIDE_AFTER), None);
		assert_eq!(autohide_decision(false, false, false, false, true, T0, T0 + AUTOHIDE_AFTER, AUTOHIDE_AFTER), Some(true));
		assert_eq!(autohide_decision(false, false, false, false, true, T0, T0, Duration::ZERO), Some(true));
		assert_eq!(autohide_decision(false, false, false, false, false, T0, T0 + AUTOHIDE_AFTER * 3, AUTOHIDE_AFTER), None, "nothing covers it");
		assert_eq!(autohide_decision(true, false, false, false, false, T0, T0, AUTOHIDE_AFTER), Some(false), "the window was closed or minimised");
		let mut P = prefs(true, "");
		assert!(P.reserves());
		P.autohide = true;
		assert!(!P.reserves());

	}

	#[test]
	fn auto_hide_waits_for_the_pointer_to_stay_at_the_edge() {

		use super::edge_held;
		use std::time::{Duration, Instant};
		let T0 = Instant::now();
		let Wait = Duration::from_millis(300);
		assert!(edge_held(Some(T0), T0, Duration::ZERO));
		assert!(!edge_held(Some(T0), T0 + Duration::from_millis(160), Wait), "passing the edge on the way to a window's buttons");
		assert!(edge_held(Some(T0), T0 + Wait, Wait));
		assert!(!edge_held(None, T0 + Wait * 10, Wait));
		assert!(!edge_held(None, T0, Duration::ZERO));

	}

	#[test]
	fn preferences_come_from_the_settings_trimmed() {

		let s = Settings { dock_reserve: false, dock_weather_city: "  Erzincan ".into(), ..Default::default() };
		assert_eq!(Prefs::of(&s), prefs(false, "Erzincan"));
		let D = Prefs::of(&Settings::default());
		assert!(D.reserve);
		assert!(D.city.is_empty());

	}

	#[test]
	fn the_switch_for_the_position_changes_the_weather_source_like_the_city_does() {

		let Base = prefs(true, "Ankara");
		let Located = Prefs { location: true, ..Base.clone() };
		assert_eq!(changes(&Base, &Located), Changes { reserve: false, city: true, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		assert_eq!(changes(&Located, &Located), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		assert!(!Prefs::of(&Settings::default()).location);
		assert!(Prefs::of(&Settings { dock_weather_location: true, ..Default::default() }).location);

	}

	#[test]
	fn only_what_changed_is_applied() {

		let Base = prefs(true, "Ankara");
		assert_eq!(changes(&Base, &Base), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		assert_eq!(changes(&Base, &prefs(false, "Ankara")), Changes { reserve: true, city: false, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		assert_eq!(changes(&Base, &prefs(true, "İzmir")), Changes { reserve: false, city: true, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		assert_eq!(changes(&Base, &prefs(false, "")), Changes { reserve: true, city: true, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		let Still = Prefs { magnify: crate::settings::DockMagnify::Off, ..Base.clone() };
		assert!(changes(&Base, &Still).magnify, "issue 2431: the running dock redraws the icons when magnification changes");
		let Bigger = Prefs { size: crate::dock::size_pref::DockSizePref::from_permille(1200), ..Base.clone() };
		assert_eq!(changes(&Base, &Bigger), Changes { reserve: false, city: false, weather_unit: false, size: true, monitors: false, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		let CustomIcon = Prefs { app_icon: Some(r"C:\icons\rf.ico".into()), ..Base.clone() };
		assert_eq!(changes(&Base, &CustomIcon), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: true, unified: false });
		assert!(changes(&CustomIcon, &Base).app_icon, "clearing back to Default also reloads the dock icon");

	}

	#[test]
	fn the_assumed_margins_follow_the_size() {

		use super::Insets;
		let M = Insets::assumed(Kind::Middle, 1.0);
		assert_eq!((M.margins, M.growth), ([44.0, 34.0, 44.0, 4.0], 40.0), "the default size is the dock as it was (34 above: `layout::WINDOW_HEADROOM`)");
		assert_eq!(Insets::assumed(Kind::Left, 1.0).margins, [4.0; 4]);
		let Big = Insets::assumed(Kind::Middle, 1.4);
		assert!((Big.margins[0] - 61.6).abs() < 1e-4 && (Big.margins[1] - 47.6).abs() < 1e-4 && (Big.growth - 56.0).abs() < 1e-4, "{Big:?}");

	}

	#[test]
	fn a_dock_on_every_monitor_is_on_by_default_and_the_apps_are_on_every_dock() {

		let D = Prefs::of(&Settings::default());
		assert!(D.all_monitors, "on by default");
		assert_eq!(D.apps_where, crate::settings::DockAppsWhere::All);
		assert_eq!(D.apps_where.rule(), fw_win::dock::monitors::AppsWhere::Everywhere);
		assert_eq!(crate::settings::DockAppsWhere::Window.rule(), fw_win::dock::monitors::AppsWhere::WindowMonitor);
		assert_eq!(crate::settings::DockAppsWhere::Main.rule_on(true), fw_win::dock::monitors::AppsWhere::Everywhere);
		assert_eq!(crate::settings::DockAppsWhere::Main.rule_on(false), fw_win::dock::monitors::AppsWhere::WindowMonitor);
		assert_eq!(crate::settings::DockAppsWhere::Window.rule_on(true), fw_win::dock::monitors::AppsWhere::WindowMonitor);

	}

	#[test]
	fn the_switch_and_the_apps_rule_are_changes_the_running_dock_acts_on() {

		let Base = prefs(true, "Ankara");
		let Off = Prefs { all_monitors: false, ..Base.clone() };
		assert_eq!(changes(&Base, &Off), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: true, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		let ByWindow = Prefs { apps_where: crate::settings::DockAppsWhere::Window, ..Base.clone() };
		assert_eq!(changes(&Base, &ByWindow), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: false, apps: true, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		let MainPins = Prefs { pins_main_only: true, ..Base.clone() };
		assert_eq!(changes(&Base, &MainPins), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: false, apps: true, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		assert_eq!(changes(&Base, &Base), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		assert!(!Prefs::of(&Settings::default()).all_desktops);
		assert_eq!(changes(&Base, &Prefs { all_desktops: true, ..Base.clone() }), changes(&Base, &MainPins));

	}

	#[test]
	fn the_side_islands_height_and_the_right_islands_buttons_are_changes_the_running_dock_acts_on() {

		let Base = prefs(true, "Ankara");
		assert!(changes(&Base, &Prefs { window_titles: true, ..Base.clone() }).apps, "task buttons lay the middle island out again");
		let Tall = Prefs { side_tall: true, ..Base.clone() };
		assert_eq!(changes(&Base, &Tall), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: false, apps: false, side: true, side_size: false, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		for Other in [Prefs { other_same: false, ..Base.clone() }, Prefs { other_size: 125, ..Base.clone() }] {
			assert!(changes(&Base, &Other).size, "the other monitors' docks are laid out again");
		}
		let BiggerSides = Prefs { side_size: 125, ..Base.clone() };
		assert_eq!(changes(&Base, &BiggerSides), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: true, status: false, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		let Reordered = Prefs { status: [vec!["volume".into()], Vec::new()], ..Base.clone() };
		assert_eq!(changes(&Base, &Reordered), Changes { reserve: false, city: false, weather_unit: false, size: false, monitors: false, apps: false, side: false, side_size: false, status: true, search: false, autohide: false, opaque: false, magnify: false, opacity: false, position: false, app_icon: false, unified: false });
		let Hidden = Prefs { status: [Vec::new(), vec!["security".into()]], ..Base.clone() };
		assert!(changes(&Base, &Hidden).status);
		assert!(changes(&Base, &Prefs { unified: true, ..Base.clone() }).unified);
		let D = Prefs::of(&Settings::default());
		assert!(!D.side_tall && D.status == [Vec::<String>::new(), Vec::new()]);
		let s = Settings { dock_side_tall: true, dock_status_order: vec!["volume".into()], dock_status_hidden: vec!["eject".into()], ..Default::default() };
		assert_eq!((Prefs::of(&s).side_tall, Prefs::of(&s).status), (true, [vec!["volume".to_string()], vec!["eject".to_string()]]));

	}

	#[test]
	fn tall_side_islands_are_as_low_as_the_middle_one_while_the_dock_is_thin() {

		use fw_win::dock::thin::{self, Squeeze};
		for Unit in [1.0f32, 1.25, 1.5, 1.75, 2.0, 0.9, 1.4] {
			let Full = layout::px(layout::MIDDLE_HEIGHT, Unit);
			let ThinPx = layout::px(layout::SIDE_HEIGHT, Unit);
			assert_eq!(side_drop(true, Full, Unit, &Squeeze::FULL), 0, "unit {Unit}");
			assert_eq!(side_drop(true, Full, Unit, &Squeeze::at(0.0)), Full - ThinPx, "the thin dock: the side islands' usual pixels, unit {Unit}");
			let mut Last = side_drop(true, Full, Unit, &Squeeze::at(0.0));
			for step in 1..=20 {
				let Sq = Squeeze::at(step as f32 / 20.0);
				let drop = side_drop(true, Full, Unit, &Sq);
				assert!(drop <= Last && drop >= 0, "growing never lowers the glass: {drop} after {Last}");
				assert_eq!(Full - drop, thin::glass_height_px(&Sq, Unit, Full as f32).round() as i32);
				Last = drop;
			}
			assert_eq!(Last, 0);
			for G in [0.0, 0.3, 1.0] {
				assert_eq!(side_drop(false, ThinPx, Unit, &Squeeze::at(G)), 0, "the usual side islands stay where they are");
			}
		}

	}

	#[test]
	fn a_panel_stands_on_the_glass_of_a_thin_dock_as_it_is_drawn() {

		use fw_win::dock::panel::{self, Side};
		use fw_win::dock::{grow, thin::Squeeze};
		let Work = Rect::new(0, 0, 2560, 1392);
		for Unit in [0.75f32, 0.85, 1.0, 1.25, 1.5, 2.0] {
			for SideUnit in [Unit, Unit * 1.25] {
				let Full = layout::px(layout::MIDDLE_HEIGHT, Unit);
				let Rest = Rect::new(2200, 1386 - Full, 2548, 1386);
				for step in 0..=20 {
					let drop = super::side_drop_for(true, Full, Unit, SideUnit, &Squeeze::at(step as f32 / 20.0));
					let Glass = lowered_rect(Rest, drop);
					let At = panel::place(Glass, (232.0, 80.0), 1.0, Side::Right, Work);
					let Grown = grow::grown_rect(Glass, At);
					assert_eq!(Glass.top - At.bottom, layout::px(panel::GAP, 1.0), "only the usual gap, unit {Unit} side {SideUnit} step {step}");
					assert_eq!(Grown.bottom, Rest.bottom, "the bottom edge stays");
					assert_eq!(Grown.bottom - Glass.top, Full - drop, "the row under the line is the glass's height");
				}
			}
		}

	}

	#[test]
	fn band_thickness_and_side_drop_protect_enlarged_side_islands() {

		use fw_win::dock::thin::Squeeze;
		assert_eq!(super::band_thickness_for(1.0, 1.0, false, false), 80);
		assert_eq!(super::band_thickness_for(1.0, 1.0, false, true), 56);
		assert_eq!(super::band_thickness_for(1.0, 1.0, true, false), 80);
		assert_eq!(super::band_thickness_for(0.75, 1.5, false, false), 78);
		assert_eq!(super::band_thickness_for(0.75, 1.5, false, true), 78);
		assert_eq!(super::band_thickness_for(0.75, 1.25, true, false), 96);
		assert_eq!(super::band_thickness_for(0.75, 1.25, true, true), 96);
		let drop = super::side_drop_for(true, 72, 1.0, 1.25, &Squeeze::at(0.0));
		assert_eq!(72 - drop, 60);

	}

	#[test]
	fn with_tall_side_islands_a_window_beside_the_middle_island_is_under_the_full_glass_too() {

		use fw_win::dock::thin::docked_under;
		let Work = Rect::new(0, 0, 2560, 1392);
		let Widths = Widths { left: 330.0, middle: 600.0, right: 280.0 };
		let Usual = layout::islands(Work, 1.0, Widths);
		let Tall = layout::islands_with(Work, 1.0, Widths, layout::side_height(true));
		let LeftThird = Rect::new(0, 0, 853, 1392);
		assert!(!docked_under(LeftThird, Work.bottom, super::full_glass_span(&Usual, false), 12), "beside the usual dock: nothing lies on it");
		assert!(docked_under(LeftThird, Work.bottom, super::full_glass_span(&Tall, true), 12), "the tall left island would lie on its lowest rows");
		let Span = super::full_glass_span(&Tall, true);
		assert_eq!((Span.left, Span.right, Span.top, Span.bottom), (Tall.left.left, Tall.right.right, Tall.middle.top, Tall.middle.bottom));
		assert_eq!(super::full_glass_span(&Tall, false), Tall.middle);

	}

	#[test]
	fn a_lowered_glass_keeps_its_bottom_edge_and_never_turns_inside_out() {

		assert_eq!(lowered([4.0, 4.0, 300.0, 72.0], 0), [4.0, 4.0, 300.0, 72.0]);
		assert_eq!(lowered([4.0, 4.0, 300.0, 72.0], 24), [4.0, 28.0, 300.0, 48.0]);
		assert_eq!(lowered([4.0, 4.0, 300.0, 72.0], 500), [4.0, 76.0, 300.0, 0.0]);
		assert_eq!(lowered([4.0, 4.0, 300.0, 72.0], -3), [4.0, 4.0, 300.0, 72.0]);
		let R = Rect::new(10, 900, 310, 972);
		assert_eq!(lowered_rect(R, 24), Rect::new(10, 924, 310, 972));
		assert_eq!(lowered_rect(R, 0), R);
		assert_eq!(lowered_rect(R, 999).top, R.bottom);

	}

	#[test]
	fn a_layout_change_puts_away_the_panel_of_the_dock_that_moved_and_no_other() {

		let Second = MonId(1);
		let Third = MonId(2);
		assert!(panel_is_hit(MonId::HOME, true, &[]));
		assert!(!panel_is_hit(MonId::HOME, false, &[Second]), "another monitor's change leaves the home dock's panel where it is");
		assert!(panel_is_hit(Second, false, &[Second]));
		assert!(!panel_is_hit(Second, true, &[Third]), "the primary monitor's change leaves a panel on the second monitor");
		assert!(!panel_is_hit(Second, false, &[]));

	}

	#[test]
	fn the_home_dock_is_number_zero_and_is_the_only_one_that_is() {

		use super::MonId;
		assert!(MonId::HOME.is_home());
		assert!(!MonId(1).is_home());
		assert_eq!(MonId::HOME, MonId(0));

	}

	#[test]
	fn a_secondary_monitors_islands_stand_on_its_own_bottom_inside_it() {

		use fw_win::dock::monitors::Search;
		let Monitor = Rect::new(2560, -618, 4000, 1942);
		let Work = Monitor;
		let Widths = Widths { left: crate::dock::plan::left_width_secondary(Search::Field), middle: 600.0, right: crate::dock::plan::right_width_secondary(80.0, true) };
		let G = geo(Monitor, Work, 1.0);
		let islands = layout::islands(Work, 1.0, Widths);
		assert_eq!(islands.left.bottom, 1942 - 4, "4 px above the monitor's bottom edge");
		assert_eq!(islands.left.left, 2560 + 12);
		assert_eq!(islands.right.right, 4000 - 12);
		let Placements = layout::placements(&islands, Monitor, 1.0, false);
		for P in [Placements.left, Placements.middle, Placements.right] {
			assert!(Monitor.covers(&P.window), "a window reaches into the next monitor: {P:?}");
			assert!(P.window.covers(&P.glass));
		}
		let Primary = Rect::new(0, 0, 2560, 1440);
		let Home = geo(Primary, Primary, 1.0);
		assert_eq!(Home.glass(Kind::Left).left, 12);
		assert_eq!(G.glass(Kind::Left).left, 2560 + 12);

	}

	#[test]
	fn a_new_modification_time_means_read_again() {

		let T = UNIX_EPOCH + Duration::from_secs(100);
		assert!(!file_changed(Some(T), Some(T)));
		assert!(file_changed(Some(T), Some(T + Duration::from_secs(1))));
		assert!(file_changed(None, Some(T)), "the file appeared");
		assert!(file_changed(Some(T), None), "the file went");
		assert!(!file_changed(None, None));

	}

	fn geo(Monitor: Rect, Work: Rect, Scale: f32) -> Geo {

		let Widths = Widths { left: 330.0, middle: 600.0, right: 280.0 };
		let islands = layout::islands(Work, Scale, Widths);
		Geo { scale: Scale, unit: Scale, side_unit: Scale, islands, placements: layout::placements(&islands, Monitor, Scale, false), growth_px: layout::growth_room(&islands, Scale), merged: false, area_width: Work.width() }

	}

	fn panels(G: &Geo, Work: Rect) -> (Rect, Rect) {
		(
			panel_geo::place(G.glass(Kind::Left), crate::dock::panel::START_SIZE, G.scale, Side::Left, Work),
			panel_geo::place(G.glass(Kind::Right), (360.0, 400.0), G.scale, Side::Right, Work),
		)
	}

	#[test]
	fn a_panel_is_placed_from_the_glass_and_not_from_the_larger_window_at_100_percent() {

		let (Monitor, Work) = (Rect::new(0, 0, 1920, 1080), Rect::new(0, 0, 1920, 1032));
		let G = geo(Monitor, Work, 1.0);
		assert_eq!(G.glass(Kind::Left), Rect::new(12, 980, 342, 1028));
		assert_eq!(G.placement(Kind::Left).window, Rect::new(8, 976, 346, 1032), "the window is 4 px larger on every side");
		let (Start, Cc) = panels(&G, Work);
		assert_eq!(Start, Rect::new(12, 252, 654, 972));
		assert_eq!(Start.bottom, G.glass(Kind::Left).top - 8);
		assert_eq!(G.glass(Kind::Right), Rect::new(1628, 980, 1908, 1028));
		assert_eq!(Cc, Rect::new(1548, 572, 1908, 972));
		let Wrong = panel_geo::place(G.placement(Kind::Left).window, crate::dock::panel::START_SIZE, 1.0, Side::Left, Work);
		assert_ne!(Wrong, Start);
		assert_eq!((Wrong.left, Wrong.bottom), (8, 968));

	}

	#[test]
	fn a_panel_is_placed_from_the_glass_and_not_from_the_larger_window_at_150_percent() {

		let (Monitor, Work) = (Rect::new(0, 0, 2880, 1620), Rect::new(0, 0, 2880, 1548));
		let G = geo(Monitor, Work, 1.5);
		assert_eq!(G.glass(Kind::Left), Rect::new(18, 1470, 513, 1542));
		assert_eq!(G.placement(Kind::Left).window, Rect::new(12, 1464, 519, 1548), "the window is 6 px (4 logical) larger on every side");
		let (Start, Cc) = panels(&G, Work);
		assert_eq!(Start, Rect::new(18, 378, 981, 1458));
		assert_eq!(Start.bottom, G.glass(Kind::Left).top - 12);
		assert_eq!(G.glass(Kind::Right), Rect::new(2442, 1470, 2862, 1542));
		assert_eq!(Cc, Rect::new(2322, 858, 2862, 1458));
		assert_eq!(Cc.right, G.glass(Kind::Right).right, "lined up with the glass's right edge");
		let Wrong = panel_geo::place(G.placement(Kind::Right).window, (360.0, 400.0), 1.5, Side::Right, Work);
		assert_ne!(Wrong, Cc);

	}

	#[test]
	fn a_panel_is_placed_from_the_glass_on_a_2560_by_1440_monitor() {

		let Monitor = Rect::new(0, 0, 2560, 1440);
		let Work = Rect::new(0, 0, 2560, 1392);
		let G = geo(Monitor, Work, 1.0);
		assert_eq!(G.glass(Kind::Left), Rect::new(12, 1340, 342, 1388));
		assert_eq!(G.placement(Kind::Left).window, Rect::new(8, 1336, 346, 1392));
		let (Start, Cc) = panels(&G, Work);
		assert_eq!(Start, Rect::new(12, 612, 654, 1332));
		assert_eq!(G.glass(Kind::Right), Rect::new(2268, 1340, 2548, 1388));
		assert_eq!(Cc, Rect::new(2188, 932, 2548, 1332), "lined up with the right glass's right edge");

		let G = geo(Monitor, Monitor, 1.0);
		assert_eq!(G.glass(Kind::Left), Rect::new(12, 1388, 342, 1436));
		assert_eq!(G.placement(Kind::Left).window, Rect::new(8, 1384, 346, 1440));
		let (Start, Cc) = panels(&G, Monitor);
		assert_eq!(Start, Rect::new(12, 660, 654, 1380));
		assert_eq!(Cc, Rect::new(2188, 980, 2548, 1380));

	}

	#[test]
	fn the_shared_island_is_opt_in() {

		assert!(!Prefs::of(&Settings::default()).merge_left);
		assert!(!Prefs::of(&Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap()).merge_left);
		assert!(Prefs::of(&Settings::parse_lenient_pub("dock_merge_left = true\n").unwrap()).merge_left);
		let OneBar = Settings { dock_merge_left: true, dock_backdrop_always: true, ..Default::default() };
		assert!(!Prefs::of(&OneBar).merge_left);

	}

	#[test]
	fn the_shared_start_anchor_uses_the_leading_row_on_a_scaled_secondary_monitor() {

		let Work = Rect::new(-1800, -200, 0, 800);
		let Mon = fw_win::dock::MonitorInfo { handle: 2, rect: Work, work: Work, dpi: 144 };
		let Widths = Widths { left: 280.0, middle: 200.0, right: 130.0 };
		for Edge in [layout::DockEdge::Bottom, layout::DockEdge::Right] {
			let G = super::geo_for(&Mon, Work, Widths, 1.0, 0.9, false, false, None, Edge, false, true);
			let Glass = G.glass(Kind::Middle);
			let Gap = layout::px(panel_geo::GAP, G.scale);
			let Row = crate::dock::plan::leading_rect(Glass, Edge, Widths.left, G.unit);
			let Popup = panel_geo::place_on_edge(Row, (320.0, 300.0), G.scale, Side::Left, Work, Edge);
			if Edge == layout::DockEdge::Right {
				assert_eq!(Row.height(), 420);
				assert_eq!(Popup.top, Glass.top);
				assert_eq!(Popup.right, Glass.left - Gap);
				assert!(!Row.contains(Glass.left + 10, Row.bottom + 5));
			} else {
				assert_eq!(Row.width(), 420);
				assert_eq!(Popup.left, Glass.left);
				assert_eq!(Popup.bottom, Glass.top - Gap);
				assert!(!Row.contains(Row.right + 5, Glass.top + 10));
			}
			assert_eq!(Row.left, Glass.left);
			assert_eq!(Row.top, Glass.top);
			assert!(Glass.covers(&Row));
			assert_eq!((G.islands.left.width(), G.islands.left.height()), (0, 0));
		}

	}

	#[test]
	fn a_click_on_the_glass_is_the_islands_own_and_one_on_its_margin_is_outside() {

		let (Monitor, Work) = (Rect::new(0, 0, 1920, 1080), Rect::new(0, 0, 1920, 1032));
		let G = geo(Monitor, Work, 1.0);
		let (Start, _) = panels(&G, Work);
		let Keep = G.glass(Kind::Left);
		let Outside = |X, Y| panel_geo::outside_click(false, true, (X, Y), Start, Keep);
		assert!(!Outside(100, 1000), "on the logo or the field: the island's button toggles the panel itself");
		assert!(Outside(9, 1000), "on the margin, outside the glass (the window is there, the glass is not)");
		assert!(Outside(1500, 100), "elsewhere");
		assert!(!Outside(300, 500), "on the panel");

	}

	#[test]
	fn adaptive_tone_timer_runs_only_while_setting_is_enabled() {

		use super::{ToneWatchAct, tone_watch_action};
		assert!(!Settings::default().dock_adaptive_tone, "adaptive tone is off by default");
		assert_eq!(tone_watch_action(false, false), ToneWatchAct::Keep, "stays stopped while off");
		assert_eq!(tone_watch_action(true, false), ToneWatchAct::Start, "starts when turned on");
		assert_eq!(tone_watch_action(true, true), ToneWatchAct::Keep, "keeps running while on");
		assert_eq!(tone_watch_action(false, true), ToneWatchAct::StopAndRevert, "stops and reverts when turned off");

	}
}
