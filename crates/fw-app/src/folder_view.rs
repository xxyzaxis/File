#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;
use crate::t;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use fw_ui::scrollbar::{Scrollbar, ScrollbarMode};
use fw_ui::{Icon, IconName as L, tokens::icon};
use fw_ui::input::InputState;
use gpui::*;
use fw_core::entry::Filter;
use fw_core::{Entry, History, Location, SortDir, SortKey, SortSpec, SortThen, format};
use fw_ui::size::{RenameSize, rename_frame, row_rename_frame};
use fw_ui::tokens::input::RENAME_SLOT;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::actions::*;
use crate::icons::{self, Category};
use crate::image_cache::ImageCache;
use crate::places::{self, Places};
use crate::theme::{self, Palette};

mod auto_cols;
mod file_age;
mod fold_memory;
pub(crate) mod prop_cols;
mod list_ime;
mod photos;
mod sel_duration;
mod swipe;
pub(crate) use sel_duration::SelectionDuration;
pub(crate) mod sort_ext;
mod sync_ext;
pub(crate) mod compare;
mod shell_merge;

#[derive(Clone)]
pub(crate) enum RenameInput {
	Single(Entity<InputState>),
	Multi(Entity<InputState>),
}

impl RenameInput {
	fn state(&self) -> &Entity<InputState> {
		match self { Self::Single(S) | Self::Multi(S) => S }
	}

	pub(crate) fn focus(&self, Window: &mut Window, Cx: &mut App) {
		self.state().update(Cx, |S, Cx| S.focus(Window, Cx));
	}

	pub(crate) fn value(&self, Cx: &App) -> SharedString {
		self.state().read(Cx).value()
	}

	pub(crate) fn replaced(&self, Cx: &App) -> Option<SharedString> {
		self.state().read(Cx).replaced()
	}

	pub(crate) fn insert(&self, Text: String, Window: &mut Window, Cx: &mut App) {
		self.state().update(Cx, |S, Cx| S.insert(Text, Window, Cx));
	}

	pub(crate) fn set_selected_range(&self, Range: std::ops::Range<usize>, Cx: &mut App) {
		self.state().update(Cx, |S, Cx| S.set_selected_range(Range, Cx));
	}

	pub(crate) fn set_context_menu_enabled(&self, Enabled: bool, Cx: &mut App) {
		self.state().update(Cx, |S, _| S.set_context_menu_enabled(Enabled));
	}

	fn render_single(&self, Size: RenameSize, Lift: Pixels) -> AnyElement {
		match self {
			Self::Single(Inp) => {
				let Field = Size.single(crate::text_menu::input(Inp).appearance(false)).mt(-Lift);
				Field.into_any_element()
			}
			Self::Multi(Inp) => fw_ui::input::Textarea::rename(Inp, crate::text_menu::show_at, Size, None, Lift).into_any_element(),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
	Details,
	Grid,
	Columns,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridStyle {
	#[default]
	Tiles,
	Cards,
	List,
	Photos,
}

type PhotoKey = (u64, i32, i32, u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RecentWhen {
	#[default]
	Any,
	Day,
	Week,
	Month,
}

impl RecentWhen {
	pub(crate) const ALL: [Self; 4] = [Self::Any, Self::Day, Self::Week, Self::Month];

	pub(crate) fn span_ms(self) -> Option<i64> {
		match self {
			Self::Any => None,
			Self::Day => Some(86_400_000),
			Self::Week => Some(7 * 86_400_000),
			Self::Month => Some(30 * 86_400_000),
		}
	}

	pub(crate) fn label(self) -> &'static str {
		match self {
			Self::Any => t!("Tümü"),
			Self::Day => t!("Son 24 saat"),
			Self::Week => t!("Son 7 gün"),
			Self::Month => t!("Son 30 gün"),
		}
	}

	fn keeps(self, CreatedMs: Option<i64>, NowMs: i64) -> bool {

		let Some(At) = CreatedMs else { return true };
		self.span_ms().is_none_or(|Span| NowMs.saturating_sub(At) <= Span)

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RecentSize {
	#[default]
	Any,
	Small,
	Medium,
	Large,
}

impl RecentSize {
	pub(crate) const ALL: [Self; 4] = [Self::Any, Self::Small, Self::Medium, Self::Large];
	const MB: u64 = 1024 * 1024;

	pub(crate) fn range(self) -> Option<(u64, u64)> {
		match self {
			Self::Any => None,
			Self::Small => Some((0, Self::MB - 1)),
			Self::Medium => Some((Self::MB, 100 * Self::MB)),
			Self::Large => Some((100 * Self::MB + 1, u64::MAX)),
		}
	}

	pub(crate) fn label(self) -> &'static str {
		match self {
			Self::Any => t!("Tümü"),
			Self::Small => t!("1 MB'tan küçük"),
			Self::Medium => t!("1-100 MB"),
			Self::Large => t!("100 MB'tan büyük"),
		}
	}

	fn keeps(self, Size: Option<u64>, IsDir: bool) -> bool {

		if IsDir {
			return true;
		}
		let Some(Bytes) = Size else { return true };
		self.range().is_none_or(|(Least, Most)| (Least..=Most).contains(&Bytes))

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum RecentSort {
	#[default]
	Opened,
	SizeAsc,
	SizeDesc,
}

fn sort_recent(Items: &mut [places::Recent], Sort: RecentSort) {
	match Sort {
		RecentSort::Opened => {}
		RecentSort::SizeAsc => Items.sort_by_key(|r| r.size.unwrap_or(0)),
		RecentSort::SizeDesc => Items.sort_by_key(|r| std::cmp::Reverse(r.size.unwrap_or(0))),
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
	None,
	Type,
	Modified,
	Size,
	Name,
	Created,
	Year,
	Month,
	Day,
	Tag,
	Folder,
	Property,
}

impl GroupBy {
	pub const ALL: [(GroupBy, &'static str); 11] = [
		(GroupBy::None, "none"),
		(GroupBy::Name, "name"),
		(GroupBy::Type, "type"),
		(GroupBy::Modified, "modified"),
		(GroupBy::Size, "size"),
		(GroupBy::Created, "created"),
		(GroupBy::Year, "year"),
		(GroupBy::Month, "month"),
		(GroupBy::Day, "day"),
		(GroupBy::Tag, "tag"),
		(GroupBy::Folder, "folder"),
	];

	pub fn index(self) -> u8 {
		Self::ALL.iter().position(|(G, _)| *G == self).unwrap_or(0) as u8
	}

	pub fn from_index(I: u8) -> GroupBy {
		Self::ALL.get(I as usize).map_or(GroupBy::None, |(G, _)| *G)
	}

	fn needs_extra(self) -> bool {
		matches!(self, GroupBy::Tag | GroupBy::Folder | GroupBy::Property)
	}
}

const MONTHS: [&str; 12] = ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"];

type HoverMedia = Vec<(&'static str, String)>;

type HoverStamp = (i64, u64);
type HoverMediaMap = HashMap<PathBuf, (HoverStamp, Arc<HoverMedia>)>;

fn hover_media_cache() -> &'static parking_lot::Mutex<HoverMediaMap> {

	static CACHE: std::sync::OnceLock<parking_lot::Mutex<HoverMediaMap>> = std::sync::OnceLock::new();
	CACHE.get_or_init(Default::default)

}

fn hover_media_kept(Map: &HoverMediaMap, path: &Path, Stamp: HoverStamp) -> Option<Arc<HoverMedia>> {
	Map.get(path).filter(|(ReadFor, _)| *ReadFor == Stamp).map(|(_, Media)| Media.clone())
}

fn hover_media_pending() -> &'static parking_lot::Mutex<HashSet<PathBuf>> {

	static PENDING: std::sync::OnceLock<parking_lot::Mutex<HashSet<PathBuf>>> = std::sync::OnceLock::new();
	PENDING.get_or_init(Default::default)

}

fn read_hover_media(path: &Path) -> HoverMedia {

	if !crate::look::viewers::info::is_pe_ext(path) {
		return fw_win::props::media_props(path);
	}
	fw_win::pe::info(path).and_then(|I| I.version).map(|V| ("Dosya sürümü", V)).into_iter().collect()

}

const PAGE_STEP: isize = 20;

const TYPEAHEAD_PAUSE: Duration = Duration::from_millis(900);

pub(crate) const ITEM_TIP_DELAY: std::time::Duration = std::time::Duration::from_millis(1000);

pub(crate) fn item_tip_card(
	entry: &Entry,
	path: Option<&PathBuf>,
	FolderSize: Option<String>,
	Media: &[(&'static str, String)],
	Git: Option<fw_win::git::FileState>,
	P: &Palette,
	Window: &Window,
	CardW: f32,
) -> AnyElement {

	let Name = entry.shown();
	let TitleText = if crate::rtl::has_rtl(Name) {
		let Style = Window.text_style();
		let Width = |S: &str| {
			let Text: SharedString = S.to_string().into();
			let Run = Style.to_run(Text.len());
			Window.text_system().shape_line(Text, px(14.), &[Run], None).width
		};
		let Lines = rtl_lines(Name, px(CardW - 38.), 3, &Width);
		div()
			.flex_1()
			.min_w_0()
			.text_sm()
			.font_weight(FontWeight::SEMIBOLD)
			.text_color(P.text)
			.text_right()
			.children(Lines.into_iter().map(|Line| {
				div().w_full().whitespace_nowrap().overflow_hidden().text_ellipsis().child(crate::rtl::display_text(&Line))
			}))
			.into_any_element()
	} else {
		div().flex_1().min_w_0().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(P.text).child(crate::rtl::display_text(Name)).into_any_element()
	};
	let Title = h_flex()
		.items_start()
		.gap_2()
		.child(div().mt(px(6.)).size(px(8.)).flex_shrink_0().rounded_full().bg(theme::kind_color(icons::category(entry), P.dark)))
		.child(TitleText);
	let Some(path) = path else {
		return Title.into_any_element();
	};
	let Line = |Label: SharedString, Value: AnyElement| {
		h_flex()
			.items_start()
			.gap_3()
			.child(div().w(px(96.0f32)).flex_shrink_0().text_color(P.text_tertiary).child(Label))
			.child(div().flex_1().min_w_0().text_color(P.text_secondary).child(Value))
	};
	let mut table = v_flex().gap(px(4.)).text_xs().line_height(px(16.));
	for (Label, Value) in crate::preview::item_property_rows(path, entry, FolderSize, Media) {
		table = table.child(Line(Label.into(), div().child(Value).into_any_element()));
	}
	if let Some(State) = Git {
		let (Letter, Color) = git_style(State);
		let Badge = div().px(px(5.)).rounded(px(3.)).bg(Color.opacity(0.16)).text_color(Color).font_weight(FontWeight::SEMIBOLD).child(Letter);
		table = table.child(Line("Git".into(), h_flex().gap_2().child(Badge).child(git_label(State)).into_any_element()));
	}
	v_flex().w_full().py(px(2.)).gap(px(8.)).child(Title).child(div().h(px(1.)).bg(P.divider)).child(table).into_any_element()

}

fn tip_size_text(Size: Option<DirSize>, OnDisk: bool, Live: bool) -> Option<String> {

	if !Live {
		return Size.and_then(|Z| Z.measured_text(OnDisk));
	}
	Some(match Size {
		Some(Z @ (DirSize::Done(_) | DirSize::Partial(1..))) => Z.text(OnDisk),
		_ => t!("Boyut hesaplanıyor…").to_string(),
	})

}

fn hover_wants_size(Size: Option<DirSize>) -> bool {
	Size.is_none_or(|Z| Z == DirSize::Unknown)
}

struct DayCtx {
	now: chrono::DateTime<chrono::Local>,
	today: chrono::NaiveDate,
	today_week: chrono::IsoWeek,
	last_week: chrono::IsoWeek,
	last_month: (i32, u32),
}

impl DayCtx {
	fn new(Now: chrono::DateTime<chrono::Local>) -> Self {

		use chrono::Datelike;
		let Today = Now.date_naive();
		let LastMonth = if Now.month() == 1 { (Now.year() - 1, 12) } else { (Now.year(), Now.month() - 1) };
		DayCtx { now: Now, today: Today, today_week: Today.iso_week(), last_week: (Today - chrono::Duration::days(7)).iso_week(), last_month: LastMonth }

	}

	fn local(&self, Ms: i64) -> Option<chrono::NaiveDateTime> {

		use chrono::TimeZone;
		chrono::Local.timestamp_millis_opt(Ms).single().filter(|_| Ms != 0).map(|t| t.naive_local())

	}
}

#[cfg(test)]
fn relative_day(Ms: i64, Now: chrono::DateTime<chrono::Local>) -> (u32, &'static str) {
	relative_day_in(Ms, &DayCtx::new(Now))
}

fn relative_day_in(Ms: i64, Ctx: &DayCtx) -> (u32, &'static str) {

	use chrono::Datelike;
	let Some(t) = Ctx.local(Ms) else {
		return (10, "Bilinmiyor");
	};
	let (Day, Now) = (t.date(), &Ctx.now);
	let Days = (Ctx.today - Day).num_days();
	match Days {
		D if D < 0 => (0, "Gelecekte"),
		0 => (1, "Bugün"),
		1 => (2, "Dün"),
		D if D < 7 && Day.iso_week() == Ctx.today_week => (3, "Bu hafta"),
		D if D < 14 && Day.iso_week() == Ctx.last_week => (4, "Geçen hafta"),
		_ if t.year() == Now.year() && t.month() == Now.month() => (5, "Bu ay"),
		_ if (t.year(), t.month()) == Ctx.last_month => (6, "Geçen ay"),
		_ if t.year() == Now.year() => (7, "Bu yıl"),
		_ if t.year() == Now.year() - 1 => (8, "Geçen yıl"),
		_ => (9, "Daha eski"),
	}

}

fn calendar_parts(Ctx: &DayCtx, Ms: i64) -> Option<(u32, u32, u32)> {

	use chrono::Datelike;
	let t = Ctx.local(Ms)?;
	Some((t.year().clamp(0, 9999) as u32, t.month(), t.day()))

}

fn calendar_rank(G: GroupBy, (Y, M, D): (u32, u32, u32)) -> u32 {
	match G {
		GroupBy::Year => 10_000 - Y,
		GroupBy::Month => (10_000 - Y) * 12 + (12 - M),
		_ => (10_000 - Y) * 372 + (12 - M) * 31 + (31 - D),
	}
}

fn calendar_label(G: GroupBy, (Y, M, _): (u32, u32, u32), Ms: i64) -> String {
	match G {
		GroupBy::Year => Y.to_string(),
		GroupBy::Month => format!("{} {Y}", crate::i18n::t(MONTHS[(M as usize - 1).min(11)])),
		_ => format::date(Ms),
	}
}

fn archive_destination(Choice: crate::settings::ArchiveOpen, IsDir: bool) -> crate::settings::ArchiveOpen {
	if IsDir { crate::settings::ArchiveOpen::Here } else { Choice }
}

fn split_for_ellipsis(Name: &str, IsDir: bool) -> (&str, &str) {

	if IsDir || crate::rtl::has_rtl(Name) {
		return (Name, "");
	}
	match Name.rfind('.') {
		Some(I) if I > 0 && Name.len() - I <= 16 && !Name[I..].contains(' ') => (&Name[..I], &Name[I..]),
		_ => (Name, ""),
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ExtDisplay {
	pub show: bool,
	pub hide_shortcuts: bool,
}

impl ExtDisplay {
	pub(crate) fn from_settings(S: &crate::settings::Settings) -> Self {
		Self { show: S.show_extensions, hide_shortcuts: S.hide_shortcut_extensions }
	}

	pub(crate) fn hides(self, Ext: &str) -> bool {
		!Ext.is_empty() && (!self.show || (self.hide_shortcuts && fw_core::rename::is_shortcut_ext(Ext)))
	}
}

struct GridCellCtx {
	hover_select: bool,
	p: Palette,
	tile_w: Pixels,
	row_h: Pixels,
	thumb_px: u32,
	style: GridStyle,
	visual_px: Pixels,
	ext: ExtDisplay,
	renamed: Option<(Arc<str>, Arc<str>)>,
	hover: Hsla,
	compare_marks: Option<std::rc::Rc<fw_core::panecompare::Marks>>,
	heat_now: Option<i64>,
	a11y: bool,
}

fn list_stripe(P: &Palette, RowH: Pixels) -> Div {
	div().absolute().h(RowH - px(4.)).rounded(theme::RADIUS_SM).bg(P.stripe())
}

fn list_line(P: &Palette, Alternating: bool, Striped: bool) -> (bool, Hsla) {
	match (Alternating, Striped) {
		(false, _) => (false, P.hover),
		(true, true) => (true, P.hover),
		(true, false) => (false, P.stripe_hover()),
	}
}

const HEAT_SCALE: [(f32, f32, f32, f32); 15] = [
	(0., 0., 0.83, 0.79),
	(70., 20., 0.83, 0.79),
	(1440., 52., 0.83, 0.79),
	(3. * 1440., 70., 0.83, 0.79),
	(20. * 1440., 162., 0.83, 0.79),
	(31. * 1440., 181., 0.83, 0.79),
	(60. * 1440., 190., 0.83, 0.79),
	(90. * 1440., 198., 0.83, 0.79),
	(180. * 1440., 225., 0.83, 0.79),
	(245. * 1440., 236., 0.81, 0.84),
	(300. * 1440., 244., 0.78, 0.87),
	(365. * 1440., 254., 0.80, 0.91),
	(2. * 365. * 1440., 264., 0.64, 0.91),
	(3. * 365. * 1440., 269., 0.45, 0.92),
	(10. * 365. * 1440., 275., 0.25, 0.92),
];

fn heat_color(Minutes: f32) -> (f32, f32, f32) {

	let at = |M: f32| (1. + M).ln();
	let X = at(Minutes.max(0.));
	for w in HEAT_SCALE.windows(2) {
		let ((M0, H0, S0, L0), (M1, H1, S1, L1)) = (w[0], w[1]);
		if Minutes <= M1 {
			let t = ((X - at(M0)) / (at(M1) - at(M0))).clamp(0., 1.);
			return (H0 + (H1 - H0) * t, S0 + (S1 - S0) * t, L0 + (L1 - L0) * t);
		}
	}
	let (_, H, S, L) = HEAT_SCALE[HEAT_SCALE.len() - 1];
	(H, S, L)

}

fn heat_minutes(ChangedMs: i64, NowMs: i64) -> Option<f32> {
	(ChangedMs > 0).then(|| (NowMs - ChangedMs).max(0) as f32 / 60_000.)
}

pub(crate) fn heat_fill(ChangedMs: i64, NowMs: i64, Dark: bool) -> Option<Hsla> {

	let (H, S, _) = heat_color(heat_minutes(ChangedMs, NowMs)?);
	Some(hsla(H / 360., S, if Dark { 0.6 } else { 0.55 }, if Dark { 0.22 } else { 0.2 }))

}

#[derive(Debug, Clone, Copy, PartialEq)]
struct HeatBadge {
	fill: Hsla,
	text: Hsla,
	edge: Option<Hsla>,
}

fn heat_badge(ChangedMs: i64, NowMs: i64, Dark: bool, Liquid: bool) -> Option<HeatBadge> {

	let (H, S, L) = heat_color(heat_minutes(ChangedMs, NowMs)?);
	let (S, L) = if Dark { (S * 0.78, 0.40 - (L - 0.79) * 0.8) } else { (S, L) };
	let Alpha = if Liquid { 0.72 } else { 1. };
	Some(HeatBadge {
		fill: hsla(H / 360., S, L, Alpha),
		text: if Dark { hsla(0., 0., 0.95, 1.) } else { rgb(0x1b2230).into() },
		edge: Liquid.then(|| hsla(H / 360., S, if Dark { 0.6 } else { 0.55 }, 0.55)),
	})

}

fn now_ms() -> i64 {
	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as i64)
}

fn entry_heat(E: &Entry, Now: i64, Dark: bool) -> Option<Hsla> {
	heat_fill(E.modified_ms.max(E.created_ms), Now, Dark)
}

#[derive(Clone, Debug, PartialEq)]
enum GridUnit {
	Header(SharedString, usize),
	Tiles { start: usize, len: usize, part: usize },
}

fn grid_hover_step(Now: Option<(usize, u32)>, Vi: usize, On: bool) -> Option<(usize, u32)> {
	match (On, Now) {
		(true, Some((H, n))) if H == Vi => Some((Vi, n + 1)),
		(true, _) => Some((Vi, 1)),
		(false, Some((H, n))) if H == Vi => (n > 1).then(|| (Vi, n - 1)),
		(false, Other) => Other,
	}
}

fn grid_units(Rows: &[Row], Cols: usize, Slices: usize) -> (Vec<GridUnit>, Vec<usize>) {

	let (Cols, Slices) = (Cols.max(1), Slices.max(1));
	let (mut Units, mut FirstOfVi) = (Vec::new(), Vec::new());
	let Flush = |Units: &mut Vec<GridUnit>, FirstOfVi: &mut Vec<usize>, Start: usize, End: usize| {
		let mut S = Start;
		while S < End {
			let Len = Cols.min(End - S);
			let first = Units.len();
			FirstOfVi.extend(std::iter::repeat_n(first, Len));
			Units.extend((0..Slices).map(|Part| GridUnit::Tiles { start: S, len: Len, part: Part }));
			S += Len;
		}
	};
	let mut Run: Option<(usize, usize)> = None;
	for r in Rows {
		match r {
			Row::Header(Label, n) => {
				if let Some((A, B)) = Run.take() {
					Flush(&mut Units, &mut FirstOfVi, A, B);
				}
				Units.push(GridUnit::Header(Label.clone(), *n));
			}
			Row::Item(Vi) => {
				Run = Some(match Run {
					Some((A, _)) => (A, Vi + 1),
					None => (*Vi, Vi + 1),
				});
			}
		}
	}
	if let Some((A, B)) = Run {
		Flush(&mut Units, &mut FirstOfVi, A, B);
	}
	(Units, FirstOfVi)

}

#[derive(Clone)]
enum Row {
	Header(SharedString, usize),
	Item(usize),
}

fn group_span(Rows: &[Row], Label: &str) -> Option<(usize, usize)> {

	let Header = Rows.iter().position(|row| matches!(row, Row::Header(name, _) if name.as_ref() == Label))?;
	match &Rows[Header..] {
		[Row::Header(_, Count), Row::Item(first), ..] if *Count > 0 => Some((*first, first + Count - 1)),
		_ => None,
	}

}

fn display_row_selected(Rows: &[Row], Visible: &[u32], Selected: &std::collections::HashSet<u32>, Grouped: bool, r: usize) -> bool {

	let Vi = if Grouped {
		match Rows.get(r) {
			Some(Row::Item(Vi)) => *Vi,
			_ => return false,
		}
	} else {
		r
	};
	Visible.get(Vi).is_some_and(|E| Selected.contains(E))

}

fn name_initial(c: char, Turkish: bool) -> String {
	match (c, Turkish) {
		('i', true) => "İ".into(),
		('ı', true) => "I".into(),
		_ => c.to_uppercase().collect(),
	}
}

fn size_group(Size: u64) -> (u32, &'static str) {
	match Size {
		0 => (1, "Boş"),
		S if S < 16 * 1024 => (2, "Çok küçük (< 16 KB)"),
		S if S <= 1024 * 1024 => (3, "Küçük (≤ 1 MB)"),
		S if S <= 128 * 1024 * 1024 => (4, "Orta (≤ 128 MB)"),
		S if S <= 1024 * 1024 * 1024 => (5, "Büyük (≤ 1 GB)"),
		S if S <= 4 * 1024 * 1024 * 1024 => (6, "Çok büyük (≤ 4 GB)"),
		_ => (7, "Devasa (> 4 GB)"),
	}
}

struct GroupTable<'a> {
	groups: Vec<(u32, std::borrow::Cow<'static, str>)>,
	first_by_rank: std::collections::HashMap<u32, u32>,
	by_label: std::collections::HashMap<u32, std::collections::HashMap<std::borrow::Cow<'static, str>, u32>>,
	name_ids: std::collections::HashMap<char, u32>,
	type_ids: std::collections::HashMap<(u8, &'a str), u32>,
}

impl GroupTable<'_> {
	fn id(&mut self, Rank: u32, Unique: bool, Label: impl FnOnce() -> std::borrow::Cow<'static, str>) -> u32 {

		if Unique {
			if let Some(&Id) = self.first_by_rank.get(&Rank) {
				return Id;
			}
			return self.push(Rank, Label());
		}
		let Label = Label();
		if let Some(&Id) = self.by_label.get(&Rank).and_then(|M| M.get(&Label)) {
			return Id;
		}
		self.push(Rank, Label)

	}

	fn push(&mut self, Rank: u32, Label: std::borrow::Cow<'static, str>) -> u32 {

		let Id = self.groups.len() as u32;
		self.first_by_rank.entry(Rank).or_insert(Id);
		self.by_label.entry(Rank).or_default().insert(Label.clone(), Id);
		self.groups.push((Rank, Label));
		Id

	}
}

fn group_id<'a>(G: GroupBy, E: &'a Entry, Ctx: &DayCtx, table: &mut GroupTable<'a>) -> u32 {

	use std::borrow::Cow::{Borrowed, Owned};
	let Day = |table: &mut GroupTable<'a>, Ms| {
		let (Rank, Label) = relative_day_in(Ms, Ctx);
		table.id(Rank, true, || Borrowed(Label))
	};
	match G {
		GroupBy::None | GroupBy::Tag | GroupBy::Folder | GroupBy::Property => table.id(0, true, || Borrowed("")),
		GroupBy::Created => Day(table, E.created_ms),
		GroupBy::Modified => Day(table, E.modified_ms),
		GroupBy::Year | GroupBy::Month | GroupBy::Day => match calendar_parts(Ctx, E.modified_ms) {
			Some(Parts) => table.id(calendar_rank(G, Parts), true, || Owned(calendar_label(G, Parts, E.modified_ms))),
			None => table.id(u32::MAX, true, || Borrowed("Bilinmiyor")),
		},
		GroupBy::Type => {
			if E.is_dir() {
				return table.id(0, true, || Borrowed("Klasörler"));
			}
			let (Kind, Key) = match icons::part_of_archive(E) {
				Some(Ext) => (1u8, Ext),
				None => (0u8, &*E.ext),
			};
			if let Some(&Id) = table.type_ids.get(&(Kind, Key)) {
				return Id;
			}
			let Label = if Kind == 1 { icons::part_label(Key) } else { icons::type_label_of(false, Key) };
			let Id = table.id(1, false, || Owned(Label));
			table.type_ids.insert((Kind, Key), Id);
			Id
		}
		GroupBy::Size => {
			if E.is_dir() {
				return table.id(0, true, || Borrowed("Klasörler"));
			}
			let (Rank, Label) = size_group(E.size);
			table.id(Rank, true, || Borrowed(Label))
		}
		GroupBy::Name => {
			let c = E.name.chars().next().unwrap_or('#');
			if c.is_alphabetic() {
				if let Some(&Id) = table.name_ids.get(&c) {
					return Id;
				}
				let Id = table.id(1, false, || Owned(name_initial(c, crate::i18n::is_tr())));
				table.name_ids.insert(c, Id);
				Id
			} else {
				table.id(0, true, || Borrowed("#"))
			}
		}
	}

}

#[derive(Default)]
struct NameTargets {
	icon: Option<Bounds<Pixels>>,
	label: Option<Bounds<Pixels>>,
}

impl NameTargets {
	fn touches(&self, Area: Bounds<Pixels>) -> bool {
		self.icon.is_some_and(|B| B.intersects(&Area)) || self.label.is_some_and(|B| B.intersects(&Area))
	}
}

struct Marquee {
	start: Point<Pixels>,
	cur: Point<Pixels>,
	base: HashSet<u32>,
	toggle: bool,
}

fn marquee_cols(X0: f32, X1: f32, Pad: f32, Width: f32, Cw: f32, Cols: usize, Rtl: bool) -> Option<(usize, usize)> {

	let (From, To) = if Rtl { (Width - Pad - X1, Width - Pad - X0) } else { (X0 - Pad, X1 - Pad) };
	if To < 0. || Cw <= 0. || Cols == 0 {
		return None;
	}
	let first = (From.max(0.) / Cw) as usize;
	let last = ((To / Cw) as usize).min(Cols - 1);
	(first <= last).then_some((first, last))

}

fn marquee_selection(Base: &HashSet<u32>, Band: HashSet<u32>, Toggle: bool) -> HashSet<u32> {

	if Base.is_empty() {
		return Band;
	}
	if Toggle { Base.symmetric_difference(&Band).copied().collect() } else { Base.union(&Band).copied().collect() }

}

fn tail_lines(Lines: usize, Line: f32, last: f32, View: f32) -> usize {
	if Line <= 0. || Lines as f32 * Line <= View { 0 } else { ((View - last).max(0.) / Line) as usize }
}

fn marquee_pitch(ContentsH: Option<f32>, Lines: usize, Nominal: f32) -> f32 {
	ContentsH.map(|H| H / Lines.max(1) as f32).filter(|H| *H > 1.0 && (*H - Nominal).abs() <= 1.0).unwrap_or(Nominal)
}

#[cfg(test)]
mod marquee_ctrl_tests {
	use super::{marquee_pitch, marquee_selection, tail_lines};
	use std::collections::HashSet;

	#[test]
	fn a_selection_box_takes_the_columns_under_it_in_a_mirrored_grid_too() {

		let Cols = |X0, X1, Rtl| super::marquee_cols(X0, X1, 6., 500., 104., 4, Rtl);
		assert_eq!(Cols(10., 90., false), Some((0, 0)));
		assert_eq!(Cols(100., 120., false), Some((0, 1)));
		assert_eq!(Cols(0., 4., false), None, "in the room before the first column");
		assert_eq!(Cols(430., 480., false), None, "in the empty space after the last one");
		assert_eq!(Cols(400., 480., true), Some((0, 0)), "the first column is the one on the right");
		assert_eq!(Cols(350., 420., true), Some((0, 1)));
		assert_eq!(Cols(90., 170., true), Some((3, 3)));
		assert_eq!(Cols(20., 70., true), None);
		assert_eq!(Cols(495., 500., true), None);
		assert_eq!((Cols(0., 500., false), Cols(0., 500., true)), (Some((0, 3)), Some((0, 3))));

	}

	#[test]
	fn a_box_with_no_initial_selection_keeps_just_the_items_it_touches() {

		let Base = HashSet::new();
		for Band in [HashSet::new(), [4, 17, 99, u32::MAX].into(), (0..10_000).map(|I| I * 3).collect()] {
			assert_eq!(marquee_selection(&Base, Band.clone(), false), Band);
			assert_eq!(marquee_selection(&Base, Band.clone(), true), Band);
		}
		assert!(Base.is_empty());

	}

	#[test]
	fn a_ctrl_box_over_selected_items_takes_them_off() {

		let Base: HashSet<u32> = [1, 2, 3, 4].into();
		let Band: HashSet<u32> = [3, 4, 5].into();
		assert_eq!(marquee_selection(&Base, Band.clone(), true), [1, 2, 5].into());
		assert_eq!(marquee_selection(&Base, Band, false), [1, 2, 3, 4, 5].into(), "without Ctrl the box adds");
		assert_eq!(marquee_selection(&Base, HashSet::new(), true), Base, "a box over nothing changes nothing");

	}

	#[test]
	fn the_grid_box_uses_the_list_pitch_at_125_percent() {

		let Pitch = marquee_pitch(Some(750.0 * 209.6), 750, 210.0);
		assert!((Pitch - 209.6).abs() < 0.01);
		assert_eq!((749.0 * Pitch / Pitch) as usize, 749, "a box over the last row names the last row");
		assert_eq!(marquee_pitch(None, 750, 210.0), 210.0, "no measure yet: the nominal height");
		assert_eq!(marquee_pitch(Some(750.0 * 30.0), 750, 210.0), 210.0, "a stale measure from Details is refused");

	}

	#[test]
	fn a_long_list_scrolls_until_its_last_item_is_at_the_top() {

		let Tail = tail_lines(100, 30., 30., 600.);
		assert_eq!(Tail, 19);
		assert_eq!((100 + Tail) as f32 * 30. - 600., 99. * 30., "the last row's top is the view's top");
		assert_eq!(tail_lines(100, 30., 210., 600.), 13);
		assert_eq!(tail_lines(20, 30., 30., 600.), 0, "a list that just fits does not scroll");
		assert_eq!(tail_lines(3, 30., 30., 600.), 0);
		assert_eq!(tail_lines(100, 30., 30., 0.), 0, "before the first layout");
		assert_eq!(tail_lines(100, 210., 210., 150.), 0, "a view lower than one tile");

	}
}

pub enum FolderEvent {
	OpenInNewTab(Location),
	OpenInNewTabSelecting(Location, String),
	OpenInBackgroundTab(Location),
	OpenInFrontTab(Location),
	SidebarMenu(PathBuf),
	NetworkMenu,
	BulkRename(Vec<PathBuf>),
	AddToShelf(Vec<PathBuf>),
	ToOtherPane(fw_win::fileops::Transfer, Vec<PathBuf>),
	OpenInOtherPane(Location),
	OpenArchiveInOtherPane(Location),
	OpenInNewWindow(Location),
	QuickLook,
	#[cfg(windows)]
	CloudDirectLook,
	#[cfg(windows)]
	CloudFollow,
	CloseDirectLook,
	Escape,
	ClearFilter,
	NeedPassword(PathBuf, bool),
	SftpQuestion(fw_win::sftp::Question),
	FtpQuestion(fw_win::ftp::Question),
	Picked(Vec<PathBuf>),
	PickerText(String),
	StartFilter(String),
	StartSearch(String),
	Refreshed,
}

fn a11y_item_description(E: &fw_core::Entry, DirSize: Option<&str>) -> String {

	let Size = if E.is_dir() { DirSize.map(str::to_string) } else { Some(format::size(E.size)) };
	join_description(&[Some(icons::type_label(E)), Size, Some(format::datetime(E.modified_ms))])

}

fn join_description(Parts: &[Option<String>]) -> String {
	Parts.iter().flatten().filter(|S| !S.is_empty()).map(String::as_str).collect::<Vec<_>>().join(", ")
}

#[derive(Clone, Copy)]
struct Cols {
	modified: bool,
	modified_age: bool,
	created: bool,
	kind: bool,
	size: bool,
	duration: bool,
	tags: bool,
	git: bool,
	sync: bool,
	commit: [bool; 4],
}

struct DrawnWidths {
	cols: [f32; 13],
	kind: Pixels,
	props: Vec<f32>,
	cut: Option<usize>,
}

fn heat_column(S: &crate::settings::Settings) -> bool {
	S.heatmap && S.heatmap_style == crate::settings::HeatStyle::Column
}

fn location_width_now(Live: Option<f32>, Stored: u16, Automatic: f32) -> f32 {
	Live.or_else(|| (Stored > 0).then(|| f32::from(Stored))).unwrap_or(Automatic)
}

fn location_fit_width(Widest: f32) -> u16 {
	(Widest + 16. + 12.).round().clamp(70., 1000.) as u16
}

#[derive(Clone)]
struct ColumnResize(EntityId);
struct ColumnGhost;

#[derive(Clone)]
struct FolderDivider(PathBuf);
#[derive(Clone, Copy)]
struct ColumnMove(ColPlace);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColPlace {
	Fixed(ColKey),
	Prop(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColKey {
	Tags,
	Git,
	Sync,
	GitMessage,
	GitAuthor,
	GitDate,
	GitHash,
	ModifiedAge,
	Modified,
	Created,
	Kind,
	Size,
	Duration,
}

impl ColKey {
	pub(crate) const DEFAULT: [ColKey; 13] = [
		ColKey::Tags,
		ColKey::Git,
		ColKey::Sync,
		ColKey::GitMessage,
		ColKey::GitAuthor,
		ColKey::GitDate,
		ColKey::GitHash,
		ColKey::ModifiedAge,
		ColKey::Modified,
		ColKey::Created,
		ColKey::Kind,
		ColKey::Size,
		ColKey::Duration,
	];

	pub(crate) fn name(self) -> &'static str {
		match self {
			ColKey::Tags => "tags",
			ColKey::Git => "git",
			ColKey::Sync => "sync",
			ColKey::GitMessage => "git_message",
			ColKey::GitAuthor => "git_author",
			ColKey::GitDate => "git_date",
			ColKey::GitHash => "git_hash",
			ColKey::ModifiedAge => "modified_age",
			ColKey::Modified => "modified",
			ColKey::Created => "created",
			ColKey::Kind => "type",
			ColKey::Size => "size",
			ColKey::Duration => "duration",
		}
	}

	fn of_name(Name: &str) -> Option<ColKey> {
		ColKey::DEFAULT.into_iter().find(|K| K.name() == Name)
	}

	fn commit(I: usize) -> ColKey {
		[ColKey::GitMessage, ColKey::GitAuthor, ColKey::GitDate, ColKey::GitHash][I.min(3)]
	}
}

pub(crate) fn col_order(Saved: &[String]) -> Vec<ColKey> {

	let mut Out: Vec<ColKey> = Vec::with_capacity(ColKey::DEFAULT.len());
	for K in Saved.iter().filter_map(|n| ColKey::of_name(n)) {
		if !Out.contains(&K) {
			Out.push(K);
		}
	}
	if !Out.contains(&ColKey::ModifiedAge) && let Some(I) = Out.iter().position(|K| *K == ColKey::Modified) {
		Out.insert(I, ColKey::ModifiedAge);
	}
	for K in ColKey::DEFAULT {
		if !Out.contains(&K) {
			Out.push(K);
		}
	}
	Out

}

fn col_moved<T: Copy + PartialEq>(Order: &[T], From: T, To: T) -> Vec<T> {

	let mut V = Order.to_vec();
	let (Some(A), Some(B)) = (V.iter().position(|K| *K == From), V.iter().position(|K| *K == To)) else { return V };
	let K = V.remove(A);
	V.insert(B, K);
	V

}

fn col_places(Saved: &[String], Props: &[&str]) -> Vec<ColPlace> {

	let mut Out: Vec<ColPlace> = col_order(Saved).into_iter().map(ColPlace::Fixed).collect();
	let mut Next: Option<ColPlace> = None;
	let mut last = Vec::new();
	for Name in Saved.iter().rev() {
		if let Some(K) = ColKey::of_name(Name) {
			Next = Some(ColPlace::Fixed(K));
		} else if let Some(I) = Props.iter().position(|P| P == Name) {
			let Place = ColPlace::Prop(I);
			if Out.contains(&Place) || last.contains(&Place) {
				continue;
			}
			match Next.and_then(|n| Out.iter().position(|P| *P == n)) {
				Some(At) => {
					Out.insert(At, Place);
					Next = Some(Place);
				}
				None => last.push(Place),
			}
		}
	}
	Out.extend(last.into_iter().rev());
	for I in 0..Props.len() {
		if !Out.contains(&ColPlace::Prop(I)) {
			Out.push(ColPlace::Prop(I));
		}
	}
	Out

}

fn cut_at(Widths: &[f32], Edge: f32) -> Vec<f32> {

	let mut left = 0.;
	Widths
		.iter()
		.map(|&w| {
			let Before = Edge - left;
			left += w;
			if Before > 0. && Before < w { Before } else { w }
		})
		.collect()

}

const GRIP_W: f32 = 5.;

fn header_col_ix(Key: ColKey) -> usize {
	match Key {
		ColKey::Modified => 0,
		ColKey::Created => 1,
		ColKey::Kind => 2,
		ColKey::Size => 3,
		ColKey::Tags => 4,
		ColKey::Git => 5,
		ColKey::Sync => 6,
		ColKey::ModifiedAge => 11usize,
		ColKey::Duration => 12usize,
		Key => 7 + (0..4).find(|I| ColKey::commit(*I) == Key).unwrap_or(0),
	}
}

fn in_col_order(Order: &[ColPlace], Cells: Vec<(ColKey, AnyElement)>, Props: Vec<AnyElement>) -> Vec<AnyElement> {

	let mut Out = Vec::with_capacity(Cells.len() + Props.len());
	let Props = Props.into_iter().enumerate().map(|(I, c)| (ColPlace::Prop(I), c));
	let mut Cells: Vec<(ColPlace, AnyElement)> = Cells.into_iter().map(|(K, c)| (ColPlace::Fixed(K), c)).chain(Props).collect();
	for K in Order {
		if let Some(I) = Cells.iter().position(|(c, _)| c == K) {
			Out.push(Cells.swap_remove(I).1);
		}
	}
	Out

}

#[cfg(test)]
mod header_col_tests {
	use super::{ColKey, header_col_ix};

	#[test]
	fn every_column_has_a_place_of_its_own_among_the_widths() {

		let mut places: Vec<usize> = ColKey::DEFAULT.iter().map(|K| header_col_ix(*K)).collect();
		places.sort();
		assert_eq!(places, (0..13).collect::<Vec<_>>());
		assert_eq!((0..4).map(|i| header_col_ix(ColKey::commit(i))).collect::<Vec<_>>(), [7, 8, 9, 10]);

	}
}

#[cfg(test)]
mod photo_wash_tests {
	use super::photo_wash;
	use gpui::Hsla;

	#[test]
	fn a_solid_theme_selection_lets_the_picture_show_and_a_light_one_is_kept() {

		let Solid = Hsla { h: 0.6, s: 0.2, l: 0.2, a: 1.0 };
		assert_eq!(photo_wash(Solid), Hsla { a: 0.45, ..Solid });
		let Light = Hsla { h: 0.0, s: 0.0, l: 1.0, a: 0.085 };
		assert_eq!(photo_wash(Light), Light);

	}
}

#[cfg(test)]
mod name_group_tests {
	use super::name_initial;

	#[test]
	fn the_dotted_capital_i_is_turkish_only() {

		assert_eq!(name_initial('i', false), "I");
		assert_eq!(name_initial('I', false), "I");
		assert_eq!(name_initial('i', true), "İ");
		assert_eq!(name_initial('ı', true), "I");
		assert_eq!(name_initial('ñ', false), "Ñ");

	}
}

#[cfg(test)]
mod size_group_tests {
	use super::size_group;

	#[test]
	fn the_exact_limits_stay_in_the_group_below() {

		const MB: u64 = 1024 * 1024u64;
		const GB: u64 = 1024 * MB;
		assert_eq!(size_group(0).0, 1);
		assert_eq!(size_group(16 * 1024u64 - 1).0, 2);
		assert_eq!(size_group(16 * 1024u64).0, 3);
		assert_eq!(size_group(MB).0, 3);
		assert_eq!(size_group(MB + 1).0, 4);
		assert_eq!(size_group(128 * MB).0, 4);
		assert_eq!(size_group(128 * MB + 1).0, 5);
		assert_eq!(size_group(GB).0, 5);
		assert_eq!(size_group(GB + 1).0, 6);
		assert_eq!(size_group(4 * GB).0, 6);
		assert_eq!(size_group(4 * GB + 1).0, 7);

	}
}

#[cfg(test)]
mod col_order_tests {
	use super::{ColKey, ColPlace, col_moved, col_order, col_places};

	#[test]
	fn the_saved_order_comes_first_and_the_rest_keep_their_places() {

		assert_eq!(col_order(&[]), ColKey::DEFAULT.to_vec());
		let Saved: Vec<String> = ["size", "type", "nonsense", "size"].iter().map(|S| S.to_string()).collect();
		let O = col_order(&Saved);
		assert_eq!(&O[..2], &[ColKey::Size, ColKey::Kind]);
		assert_eq!(O.len(), ColKey::DEFAULT.len(), "every column once");
		assert_eq!(O[2], ColKey::Tags, "then the default order");

	}

	#[test]
	fn a_saved_layout_without_age_puts_it_before_the_modified_date() {

		let Saved = ["type".to_string(), "modified".to_string(), "size".to_string()];
		let Order = col_order(&Saved);
		assert_eq!(&Order[..4], &[ColKey::Kind, ColKey::ModifiedAge, ColKey::Modified, ColKey::Size]);

	}

	#[test]
	fn the_duration_column_has_its_name_and_takes_part_in_order_and_drag() {

		assert!(ColKey::DEFAULT.contains(&ColKey::Duration));
		assert_eq!(ColKey::Duration.name(), "duration");
		assert_eq!(ColKey::of_name("duration"), Some(ColKey::Duration));
		let Saved = vec!["duration".to_string(), "size".to_string()];
		let O = col_order(&Saved);
		assert_eq!(&O[..2], &[ColKey::Duration, ColKey::Size]);
		assert_eq!(O.len(), ColKey::DEFAULT.len(), "every column once");
		let Moved = col_moved(&ColKey::DEFAULT, ColKey::Duration, ColKey::Modified);
		assert_eq!(Moved.iter().position(|k| *k == ColKey::Duration), ColKey::DEFAULT.iter().position(|k| *k == ColKey::Modified));
		assert_eq!(Moved.len(), ColKey::DEFAULT.len());

	}

	#[test]
	fn a_dropped_header_takes_the_place_of_the_one_it_was_dropped_on() {

		let O = [ColKey::Modified, ColKey::Created, ColKey::Kind, ColKey::Size];
		assert_eq!(col_moved(&O, ColKey::Size, ColKey::Modified), vec![ColKey::Size, ColKey::Modified, ColKey::Created, ColKey::Kind]);
		assert_eq!(col_moved(&O, ColKey::Modified, ColKey::Size), vec![ColKey::Created, ColKey::Kind, ColKey::Size, ColKey::Modified]);
		assert_eq!(col_moved(&O, ColKey::Kind, ColKey::Kind), O.to_vec(), "on itself: nothing");

	}

	#[test]
	fn an_added_column_can_stand_among_the_built_in_ones() {

		let Props = ["System.FileExtension", "System.Author"];
		let Fixed = |O: &[ColPlace]| O.iter().filter_map(|P| if let ColPlace::Fixed(K) = P { Some(*K) } else { None }).collect::<Vec<_>>();
		let Names = |O: &[ColPlace]| -> Vec<String> {
			O.iter().map(|P| match *P { ColPlace::Fixed(K) => K.name().to_string(), ColPlace::Prop(I) => Props[I].to_string() }).collect()
		};
		let at = |O: &[ColPlace], P: ColPlace| O.iter().position(|X| *X == P).unwrap();
		let Old = col_places(&["size".to_string(), "type".to_string()], &Props);
		assert_eq!(Fixed(&Old), col_order(&["size".to_string(), "type".to_string()]));
		assert_eq!(&Old[Old.len() - 2..], &[ColPlace::Prop(0), ColPlace::Prop(1)]);
		let Moved = col_moved(&col_places(&[], &Props), ColPlace::Prop(0), ColPlace::Fixed(ColKey::Size));
		assert_eq!(at(&Moved, ColPlace::Prop(0)) + 1, at(&Moved, ColPlace::Fixed(ColKey::Size)));
		assert_eq!(col_places(&Names(&Moved), &Props), Moved);
		let Both = col_moved(&Moved, ColPlace::Prop(1), ColPlace::Prop(0));
		assert_eq!(col_places(&Names(&Both), &Props), Both);
		let Behind = col_moved(&col_places(&[], &Props), ColPlace::Fixed(ColKey::Modified), ColPlace::Prop(1));
		assert_eq!(Behind.last(), Some(&ColPlace::Fixed(ColKey::Modified)));
		assert_eq!(col_places(&Names(&Behind), &Props), Behind);
		assert_eq!(col_places(&Names(&Both), &[]), Fixed(&Both).into_iter().map(ColPlace::Fixed).collect::<Vec<_>>());

	}

	#[test]
	fn a_column_the_edge_cuts_through_is_drawn_as_wide_as_what_shows_of_it() {

		assert_eq!(super::cut_at(&[150., 120., 100.], 200.), vec![150., 50., 100.]);
		assert_eq!(super::cut_at(&[150., 120., 100.], 260.), vec![150., 110., 100.]);
		assert_eq!(super::cut_at(&[150., 120., 100.], 270.), vec![150., 120., 100.]);
		assert_eq!(super::cut_at(&[150., 120., 100.], 500.), vec![150., 120., 100.]);
		assert_eq!(super::cut_at(&[], 100.), Vec::<f32>::new());

	}
}
struct SidewaysDrag;
impl Render for ColumnGhost {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		div()
	}
}

pub static QUICK_LOOK_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct View {
	visible: Vec<u32>,
	sorted: Arc<Vec<u32>>,
	rows: Vec<Row>,
	row_of_vi: Vec<usize>,
	spec: (Filter, SortSpec, GroupBy, SortThen),
	len: usize,
}

fn compute_view(Entries: &[Entry], Filter: &Filter, Sort: SortSpec, Then: SortThen, Group: GroupBy, Extra: Extra) -> View {
	compute_view_ranked(Entries, Filter, Sort, Then, Group, Extra, None)
}

fn compute_view_ranked(Entries: &[Entry], Filter: &Filter, Sort: SortSpec, Then: SortThen, Group: GroupBy, Extra: Extra, Ranks: Option<&[u32]>) -> View {

	let mut All: Vec<u32> = (0..Entries.len() as u32).collect();
	let Sort = if Sort.key.needs_ranks() && Ranks.is_none() { SortSpec { key: SortKey::Name, ..Sort } } else { Sort };
	match Ranks {
		Some(r) => Sort.sort_indices_ranked(Entries, r, &mut All),
		None => Sort.sort_indices_then(&Then, Entries, &mut All),
	}
	view_from_sorted(Entries, Arc::new(All), Filter, Sort, Then, Group, Extra)

}

struct EntryPatch {
	overwritten: Vec<Arc<str>>,
	fresh: Vec<Entry>,
	remap: Vec<u32>,
	kept: usize,
	gone_ranks: std::collections::HashMap<String, u32>,
}

fn folded<'a>(S: &'a str, Buf: &'a mut String) -> &'a str {

	if S.bytes().all(|B| B.is_ascii() && !B.is_ascii_uppercase()) {
		return S;
	}
	if S.is_ascii() {
		Buf.clear();
		Buf.push_str(S);
		Buf.make_ascii_lowercase();
	} else {
		*Buf = S.to_lowercase();
	}
	Buf

}

fn patch_entries(Old: &[Entry], Found: Vec<(String, Option<Entry>)>, OldRanks: Option<&[u32]>) -> EntryPatch {

	let mut Buf = String::new();
	let mut Gone: HashSet<String> = Found.iter().map(|(n, _)| folded(n, &mut Buf).to_string()).collect();
	Gone.extend(Found.iter().filter_map(|(_, E)| E.as_ref()).map(|E| folded(&E.name, &mut Buf).to_string()));
	let Few: Option<Vec<&str>> = (Gone.len() <= 8).then(|| Gone.iter().map(String::as_str).collect());
	let mut GoneRanks: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
	let mut Remap = vec![u32::MAX; Old.len()];
	let mut Pictures = std::collections::HashMap::new();
	let mut Fresh = Vec::with_capacity(Old.len() + Found.len());
	for (I, E) in Old.iter().enumerate() {
		let IsGone = match &Few {
			Some(Few) if E.name.is_ascii() => Few.iter().any(|G| G.eq_ignore_ascii_case(&E.name)),
			Some(Few) => {
				let Name = folded(&E.name, &mut Buf);
				Few.iter().any(|&G| G == Name)
			}
			None => Gone.contains(folded(&E.name, &mut Buf)),
		};
		if IsGone {
			if !E.is_dir() && !E.is_cloud_placeholder() && !E.link && !E.is_symlink()
				&& matches!(&*E.ext, "jpg" | "jpeg" | "jfif" | "tif" | "tiff")
			{
				Pictures.insert(&E.name, (E.size, E.modified_ms));
			}
			if let Some(r) = OldRanks {
				GoneRanks.insert(folded(&E.name, &mut Buf).to_string(), r[I]);
			}
			continue;
		}
		Remap[I] = Fresh.len() as u32;
		Fresh.push(E.clone());
	}
	let Kept = Fresh.len();
	let mut added = HashSet::new();
	for E in Found.into_iter().filter_map(|(_, E)| E) {
		if added.insert(E.name.clone()) {
			Fresh.push(E);
		}
	}
	for E in &Fresh[Kept..] {
		if let Some(Old) = Pictures.get(&E.name)
			&& (*Old != (E.size, E.modified_ms) || E.is_dir() || E.is_cloud_placeholder() || E.link || E.is_symlink())
		{
			Pictures.remove(&E.name);
		}
	}
	let Overwritten = Pictures.into_keys().cloned().collect();
	EntryPatch { fresh: Fresh, remap: Remap, kept: Kept, gone_ranks: GoneRanks, overwritten: Overwritten }

}

fn sorts_off_thread(Len: usize, Group: GroupBy, Sort: SortSpec) -> bool {
	Len >= 20_000usize && !Group.needs_extra() && !Sort.key.needs_ranks()
}

fn sort_click_off_thread(Loading: bool, Len: usize, Group: GroupBy, Sort: SortSpec) -> bool {
	!Loading && sorts_off_thread(Len, Group, Sort)
}

fn sort_reads_size(Sort: SortSpec, Then: SortThen, Group: GroupBy) -> bool {
	Sort.key == SortKey::Size || Group == GroupBy::Size || Then.to_list().iter().any(|&(K, _)| K == SortKey::Size)
}

pub(crate) fn groups_of(Entries: &[Entry], Group: GroupBy) -> Vec<(String, Vec<usize>)> {

	let AsTheyCome = Arc::new((0..Entries.len() as u32).collect());
	let View = view_from_sorted(Entries, AsTheyCome, &Filter::default(), SortSpec::default(), SortThen::default(), Group, None);
	let mut Out: Vec<(String, Vec<usize>)> = Vec::new();
	for row in &View.rows {
		match row {
			Row::Header(Label, n) => Out.push((Label.to_string(), Vec::with_capacity(*n))),
			Row::Item(At) => {
				if let Some((_, Items)) = Out.last_mut() {
					Items.push(View.visible[*At] as usize);
				}
			}
		}
	}
	Out

}

type Extra<'a> = Option<&'a dyn Fn(u32) -> (u32, String)>;

fn view_from_sorted(Entries: &[Entry], Sorted: Arc<Vec<u32>>, Filter: &Filter, Sort: SortSpec, Then: SortThen, Group: GroupBy, Extra: Extra) -> View {
	view_of_kept(Entries, Sorted, None, Filter, Sort, Then, Group, Extra)
}

#[allow(clippy::too_many_arguments)]
fn view_of_kept(Entries: &[Entry], Sorted: Arc<Vec<u32>>, Keep: Option<&dyn Fn(u32) -> bool>, Filter: &Filter, Sort: SortSpec, Then: SortThen, Group: GroupBy, Extra: Extra) -> View {

	let mut V: Vec<u32> = Filter.filter_indices(Entries, &Sorted);
	if let Some(Keep) = Keep {
		V.retain(|&I| Keep(I));
	}
	let mut Rows = Vec::new();
	let mut RowOfVi = Vec::new();
	if Group != GroupBy::None {
		let Ctx = DayCtx::new(chrono::Local::now());
		let mut table = GroupTable {
			groups: Vec::new(),
			first_by_rank: Default::default(),
			by_label: Default::default(),
			name_ids: Default::default(),
			type_ids: Default::default(),
		};
		let Ids: Vec<u32> = V
			.iter()
			.map(|&I| match Extra {
				Some(F) if Group.needs_extra() => {
					let (Rank, Label) = F(I);
					table.id(Rank, false, || Label.into())
				}
				_ => group_id(Group, &Entries[I as usize], &Ctx, &mut table),
			})
			.collect();
		let mut Order: Vec<u32> = (0..table.groups.len() as u32).collect();
		let Cmp = |A: &(u32, std::borrow::Cow<'static, str>), B: &(u32, std::borrow::Cow<'static, str>)| {
			if Group == GroupBy::Name {
				A.0.cmp(&B.0).then_with(|| fw_win::collate::compare_strs(&A.1, &B.1))
			} else {
				A.cmp(B)
			}
		};
		Order.sort_by(|&A, &B| Cmp(&table.groups[A as usize], &table.groups[B as usize]));
		let mut Place = vec![0usize; Order.len()];
		let mut places = 0;
		for (K, &G) in Order.iter().enumerate() {
			if K > 0 && Cmp(&table.groups[Order[K - 1] as usize], &table.groups[G as usize]) != std::cmp::Ordering::Equal {
				places += 1;
			}
			Place[G as usize] = places;
		}
		let mut Start = vec![0usize; places + 2];
		for &G in &Ids {
			Start[Place[G as usize] + 1] += 1;
		}
		for K in 1..Start.len() {
			Start[K] += Start[K - 1];
		}
		let mut Grouped = vec![0u32; V.len()];
		let mut GroupOf = vec![0u32; V.len()];
		for (&I, &G) in V.iter().zip(&Ids) {
			let At = &mut Start[Place[G as usize]];
			Grouped[*At] = I;
			GroupOf[*At] = G;
			*At += 1;
		}
		V = Grouped;
		let mut Current: Option<u32> = None;
		let mut HeaderIx = 0;
		Rows.reserve(V.len() + table.groups.len());
		RowOfVi = Vec::with_capacity(V.len());
		for (Vi, &G) in GroupOf.iter().enumerate() {
			if Current != Some(G) {
				Current = Some(G);
				HeaderIx = Rows.len();
				Rows.push(Row::Header(table.groups[G as usize].1.to_string().into(), 0));
			}
			if let Row::Header(_, n) = &mut Rows[HeaderIx] {
				*n += 1;
			}
			RowOfVi.push(Rows.len());
			Rows.push(Row::Item(Vi));
		}
	}
	View { visible: V, sorted: Sorted, rows: Rows, row_of_vi: RowOfVi, spec: (Filter.clone(), Sort, Group, Then), len: Entries.len() }

}

enum Msg {
	Batch(Vec<Entry>),
	View(View),
	Hits(Vec<Entry>, Vec<Arc<std::path::Path>>),
	Shell(Vec<Entry>, Vec<fw_win::shellfolder::ShellChild>),
	ShellKept(Vec<Entry>, Vec<fw_win::shellfolder::ShellChild>),
	ShellName(String),
	ShellTrail(Vec<(String, String)>),
	ShellAddress(String),
	Stage(SearchStage),
	LibrarySave(PathBuf, PathBuf),
	Done(Result<usize, String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SearchStage {
	Index,
	Windows,
	WindowsSilent,
	Walk,
}

impl SearchStage {
	pub(crate) fn text(self) -> &'static str {
		match self {
			SearchStage::Index => crate::t!("Dizinde aranıyor…"),
			SearchStage::Windows => crate::t!("Windows Search'e soruluyor…"),
			SearchStage::WindowsSilent => crate::t!("Windows Search cevap vermedi, disk taranıyor…"),
			SearchStage::Walk => crate::t!("Disk taranıyor…"),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirSize {
	Partial(u64),
	Done(fw_win::foldersize::FolderSize),
	Unknown,
}

impl From<fw_win::foldersize::SizeState> for DirSize {
	fn from(S: fw_win::foldersize::SizeState) -> Self {
		match S {
			fw_win::foldersize::SizeState::Partial(B) => DirSize::Partial(B),
			fw_win::foldersize::SizeState::Provisional(S) | fw_win::foldersize::SizeState::Done(S) => DirSize::Done(S),
		}
	}
}

impl DirSize {
	pub(crate) fn text(self, OnDisk: bool) -> String {
		self.text_in(OnDisk, None)
	}

	fn text_in(self, OnDisk: bool, Step: Option<usize>) -> String {
		match self {
			DirSize::Partial(0) => "…".into(),
			DirSize::Partial(B) => format!("{}…", format::size_in_step(B, Step)),
			DirSize::Done(S) => format::size_in_step(Self::bytes(S, OnDisk), Step),
			DirSize::Unknown => String::new(),
		}
	}

	pub(crate) fn shown(self, OnDisk: bool, Step: Option<usize>) -> Option<String> {
		(self != DirSize::Unknown).then(|| self.text_in(OnDisk, Step))
	}

	fn measured_text(self, OnDisk: bool) -> Option<String> {
		match self {
			DirSize::Partial(_) | DirSize::Unknown => None,
			DirSize::Done(Size) => Some(format::size(Self::bytes(Size, OnDisk))),
		}
	}

	fn bytes(S: fw_win::foldersize::FolderSize, OnDisk: bool) -> u64 {
		if OnDisk { S.allocated.unwrap_or(S.bytes) } else { S.bytes }
	}
}

#[cfg(test)]
mod folder_tooltip_size_tests {
	use super::{DirSize, hover_wants_size, tip_size_text};
	use fw_core::format;

	fn done(Bytes: u64, Allocated: u64) -> DirSize {
		DirSize::Done(fw_win::foldersize::FolderSize { bytes: Bytes, allocated: Some(Allocated), ..Default::default() })
	}

	#[test]
	fn hover_card_without_hover_sizes_shows_finished_sizes_only() {

		assert_eq!(tip_size_text(None, false, false), None);
		assert_eq!(tip_size_text(Some(DirSize::Partial(0)), false, false), None);
		assert_eq!(tip_size_text(Some(DirSize::Partial(5000)), false, false), None);
		assert_eq!(tip_size_text(Some(DirSize::Unknown), false, false), None);
		assert_eq!(tip_size_text(Some(done(1000, 4096)), false, false), Some(format::size(1000)));
		assert_eq!(tip_size_text(Some(done(1000, 4096)), true, false), Some(format::size(4096)));

	}

	#[test]
	fn hover_card_with_hover_sizes_always_has_a_size_line() {

		let Calculating = Some(crate::i18n::t("Boyut hesaplanıyor…").to_string());
		assert_eq!(tip_size_text(None, false, true), Calculating);
		assert_eq!(tip_size_text(Some(DirSize::Partial(0)), false, true), Calculating);
		assert_eq!(tip_size_text(Some(DirSize::Unknown), false, true), Calculating);
		assert_eq!(tip_size_text(Some(DirSize::Partial(5000)), false, true), Some(format!("{}…", format::size(5000))));
		assert_eq!(tip_size_text(Some(done(1000, 4096)), false, true), Some(format::size(1000)));
		assert_eq!(tip_size_text(Some(done(1000, 4096)), true, true), Some(format::size(4096)));

	}

	#[test]
	fn hover_measures_folders_the_link_would() {

		assert!(hover_wants_size(None));
		assert!(hover_wants_size(Some(DirSize::Unknown)));
		assert!(!hover_wants_size(Some(DirSize::Partial(0))));
		assert!(!hover_wants_size(Some(DirSize::Partial(5000))));
		assert!(!hover_wants_size(Some(done(1000, 4096))));

	}

	#[test]
	fn hover_measuring_is_off_until_asked_for() {
		assert!(!crate::settings::Settings::default().folder_size_on_hover);
	}

	#[test]
	fn folder_tooltip_uses_completed_sizes_only() {

		assert_eq!(DirSize::Partial(1024).measured_text(false), None);
		let Known = DirSize::Done(fw_win::foldersize::FolderSize { bytes: 1000, allocated: Some(4096), ..Default::default() });
		assert_eq!(Known.measured_text(false), Some(format::size(1000)));
		assert_eq!(Known.measured_text(true), Some(format::size(4096)));

	}
}

fn extend_range(Anchor: usize, To: usize) -> std::ops::RangeInclusive<usize> {
	if Anchor <= To {
		Anchor..=To
	} else {
		To..=Anchor
	}
}

fn selected_picture_row(Visible: &[u32], Selected: &HashSet<u32>, Entries: &[Entry]) -> Option<usize> {

	if Selected.len() < 2 { return None; }
	Visible.iter().position(|I| {
		Selected.contains(I) && Entries.get(*I as usize).is_some_and(|E| matches!(icons::category(E), Category::Image))
	})

}

fn select_between(Selected: &mut HashSet<u32>, Visible: &[u32], From: usize, To: usize) -> usize {

	Selected.clear();
	add_between(Selected, Visible, From, To)

}

fn add_between(Selected: &mut HashSet<u32>, Visible: &[u32], From: usize, To: usize) -> usize {

	let last = Visible.len().saturating_sub(1);
	for Vi in extend_range(From, To).take_while(|&Vi| Vi < Visible.len()) {
		Selected.insert(Visible[Vi]);
	}
	To.min(last)

}

fn retain_visible_selection(Selected: &mut HashSet<u32>, Visible: &[u32]) {

	if Selected.is_empty() {
		return;
	}
	if Selected.len() <= 8 {
		Selected.retain(|E| Visible.contains(E));
		return;
	}
	let Some(&Max) = Visible.iter().max() else {
		Selected.clear();
		return;
	};
	if Max > 16_000_000 {
		let Vis: HashSet<u32> = Visible.iter().copied().collect();
		Selected.retain(|E| Vis.contains(E));
		return;
	}
	let Words = (Max as usize >> 6) + 1;
	thread_local! {
		static SEEN: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
	}
	SEEN.with(|Bits| {
		let mut Bits = Bits.borrow_mut();
		Bits.clear();
		Bits.resize(Words, 0);
		for &I in Visible {
			let I = I as usize;
			Bits[I >> 6] |= 1u64 << (I & 63);
		}
		Selected.retain(|&E| {
			let I = E as usize;
			I >> 6 < Bits.len() && Bits[I >> 6] & (1u64 << (I & 63)) != 0
		});
	});

}

#[cfg(test)]
mod visible_selection_tests {
	use super::retain_visible_selection;
	use std::collections::HashSet;

	#[test]
	fn a_single_selected_entry_is_kept_only_when_visible() {

		for Visible in [&[][..], &[1, 3, 9][..], &[9, 5, 3, 5][..], &[5][..]] {
			let mut Selected = HashSet::from([5]);
			retain_visible_selection(&mut Selected, Visible);
			assert_eq!(Selected, Visible.iter().copied().filter(|&i| i == 5).collect());
		}
		let mut Selected = HashSet::from([u32::MAX]);
		retain_visible_selection(&mut Selected, &[0, 5, 7]);
		assert!(Selected.is_empty());

	}

	#[test]
	fn no_selection_and_multiple_selections_keep_the_old_intersection() {

		let mut Selected = HashSet::new();
		retain_visible_selection(&mut Selected, &[1, 2]);
		assert!(Selected.is_empty());
		let mut Selected = HashSet::from([1, 5, 7, u32::MAX]);
		retain_visible_selection(&mut Selected, &[9, 5, 1, 5]);
		assert_eq!(Selected, HashSet::from([1, 5]));

	}

	#[test]
	fn a_large_selection_keeps_only_what_is_visible() {

		let Visible: Vec<u32> = (0..20_000).map(|I| I * 2).collect();
		let mut Selected: HashSet<u32> = (0..30_000).filter(|I| I % 3 == 0).collect();
		let Expected: HashSet<u32> = Selected.iter().copied().filter(|E| Visible.contains(E)).collect();
		retain_visible_selection(&mut Selected, &Visible);
		assert_eq!(Selected, Expected);
		let mut Selected = HashSet::from([1, 2, 3, 4, 5, 6, 7, 8, 9, u32::MAX]);
		retain_visible_selection(&mut Selected, &[1, 3, 5, 7, 9]);
		assert_eq!(Selected, HashSet::from([1, 3, 5, 7, 9]));
		let mut Selected: HashSet<u32> = (0..20).collect();
		retain_visible_selection(&mut Selected, &[]);
		assert!(Selected.is_empty());

	}
}

fn remapped_place(At: Option<(usize, Option<u32>)>, Visible: &[u32]) -> Option<usize> {

	let (Index, entry) = At?;
	let last = Visible.len().checked_sub(1)?;
	Some(entry.and_then(|Ei| Visible.iter().position(|&I| I == Ei)).unwrap_or_else(|| Index.min(last)))

}

fn restored_place(Name: Option<&str>, OldIndex: Option<usize>, Entries: &[Entry], Visible: &[u32]) -> Option<usize> {
	Name.and_then(|n| Visible.iter().position(|&I| &*Entries[I as usize].name == n))
		.or_else(|| OldIndex.filter(|_| !Visible.is_empty()).map(|I| I.min(Visible.len() - 1)))
}

#[derive(Debug, PartialEq, Eq)]
enum FilterEnter {
	SelectFirst,
	OpenFirst(u32),
	OpenSelected(u32),
}

impl FilterEnter {
	fn opens(&self) -> bool {
		matches!(self, Self::OpenFirst(_) | Self::OpenSelected(_))
	}
}

fn filter_enter_target(Visible: &[u32], Selected: &HashSet<u32>, ArrowUsed: bool, OpensOnSingleClick: impl FnOnce(u32) -> bool) -> Option<FilterEnter> {

	let &first = Visible.first()?;
	if ArrowUsed && Selected.len() == 1 {
		if let Some(Ei) = Selected.iter().next().copied().filter(|Ei| Visible.contains(Ei)) {
			return Some(FilterEnter::OpenSelected(Ei));
		}
	}
	Some(if OpensOnSingleClick(first) { FilterEnter::OpenFirst(first) } else { FilterEnter::SelectFirst })

}

fn hand_cursor(Pref: crate::settings::ClickPref, IsDir: bool) -> bool {
	match Pref {
		crate::settings::ClickPref::Never | crate::settings::ClickPref::Home => false,
		crate::settings::ClickPref::Folders => IsDir,
		crate::settings::ClickPref::Always => true,
	}
}

fn home_tile_opens_on_single_click(Pref: crate::settings::ClickPref) -> bool {
	!matches!(Pref, crate::settings::ClickPref::Never)
}

pub struct FolderView {
	pub history: History,
	pub(crate) dual: bool,
	pub(crate) compare: Option<compare::CompareLink>,
	pub(crate) lens_owner: bool,
	pub(crate) library_save: Option<(PathBuf, PathBuf)>,
	places: Entity<Places>,
	pub(crate) images: Entity<ImageCache>,
	pub view_mode: ViewMode,
	grid_cols: usize,
	list_rows: usize,
	parts_shown: std::cell::Cell<bool>,
	part_tick: bool,
	list_cols: Vec<(f32, f32)>,
	list_widths: Option<(u64, Vec<f32>)>,
	list_size: u8,
	list_tile_w: f32,
	list_fit: Option<(u64, f32)>,
	grid_size: u8,
	name_line: f32,
	rename_rows: usize,
	row_size: u8,
	col_drag: Option<(usize, f32, f32)>,
	col_live: Option<[f32; 13]>,
	age_refresh: Option<Task<()>>,
	grid_units: std::rc::Rc<(Vec<GridUnit>, Vec<usize>)>,
	grid_units_for: (usize, usize, usize, usize),
	tail: usize,
	photo_layout: Option<(PhotoKey, std::rc::Rc<photos::Layout>)>,
	view_gen: u64,
	photo_aspects: HashMap<Arc<str>, f32>,
	photo_aspect_gen: u32,
	photo_group: bool,
	photo_group_off: bool,
	name_live: Option<f32>,
	location_live: Option<f32>,
	h_off: f32,
	hbar_track: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
	hbar_grab: std::rc::Rc<std::cell::Cell<f32>>,
	drag_room: (f32, f32),
	col_dragged: u16,
	col_save_gen: u64,
	auto_cols: auto_cols::AutoCols,
	auto_key: Option<auto_cols::Key>,
	pub(crate) grid_style: GridStyle,
	content_width: Pixels,
	content_height: Pixels,
	viewport: Size<Pixels>,
	content_origin: Point<Pixels>,
	pub(crate) entries: Arc<Vec<Entry>>,
	parents: Vec<Arc<std::path::Path>>,
	tag_paths: Vec<PathBuf>,
	pub(crate) shell_items: Vec<fw_win::shellfolder::ShellChild>,
	shell_kept: std::collections::HashSet<String>,
	shell_kept_ix: HashMap<String, usize>,
	shell_merge_wait: Option<Task<()>>,
	shell_merge_task: Option<Task<()>>,
	shell_merges: u64,
	shell_title: Option<String>,
	pub(crate) shell_trail: Vec<(String, String)>,
	pub(crate) shell_address: Option<String>,
	pub(crate) address_asks: u32,
	pub(crate) search_stage: Option<SearchStage>,
	pub(crate) visible: Vec<u32>,
	sorted_cache: Option<(SortSpec, u64, Arc<Vec<u32>>)>,
	entries_gen: u64,
	view_task: Option<Task<()>>,
	view_job: u64,
	grouped_at: usize,
	cloud_cache: std::cell::Cell<Option<(u64, bool)>>,
	pub sort: SortSpec,
	pub sort_then: SortThen,
	pub group: GroupBy,
	collapsed: HashSet<String>,
	tag_snap: Arc<std::collections::HashMap<PathBuf, (u32, String)>>,
	win_tags: Arc<std::collections::HashMap<PathBuf, String>>,
	rows: Vec<Row>,
	row_of_vi: Vec<usize>,
	pub filter: Filter,
	pub(crate) selected: HashSet<u32>,
	props: prop_cols::PropState,
	sel_dur: sel_duration::SelDurationState,
	sortx: sort_ext::SortxState,
	sync_ext: sync_ext::SyncExt,
	cursor: Option<usize>,
	anchor: Option<usize>,
	focus_walk: bool,
	parent_focus: bool,
	parent_row_h: Pixels,
	pub(crate) tc_on: bool,
	tc_unmark: bool,
	pub loading: bool,
	pub error: Option<String>,
	granting: bool,
	pub load_ms: Option<u128>,
	cancel: Arc<AtomicBool>,
	generation: u64,
	#[cfg(windows)]
	cloud_generation: Option<u64>,
	#[cfg(windows)]
	cloud_unknown_sizes: HashSet<String>,
	#[cfg(windows)]
	cloud_recovery: Option<crate::hyperdrive::Recovery>,
	watch_gen: u64,
	load_started: Instant,
	_load_task: Option<Task<()>>,
	scroll: UniformListScrollHandle,
	settings_scroll: ScrollHandle,
	settings_shown: bool,
	autoscroll: Option<AutoScroll>,
	drag_edge: Option<(f32, Instant)>,
	ring: crate::convert_ring::RingState,
	own_cols: Option<crate::settings::ColumnPrefs>,
	using_pinned_layout: bool,
	pub focus: FocusHandle,
	reselect: Option<String>,
	reselect_renamed: bool,
	open_after_load: Option<PathBuf>,
	list_reveal: Option<String>,
	renamed: Option<(Arc<str>, Arc<str>)>,
	rename_after_load: bool,
	menu_after_load: Option<AnyWindowHandle>,
	bg_menu_after_load: Option<(PathBuf, AnyWindowHandle)>,
	reselect_many: Option<(Vec<String>, Instant)>,
	pending_rename: bool,
	picking: bool,
	pub(crate) query_by_filter: bool,
	pub(crate) choices: crate::workspace::filter_strip::Choices,
	pub(crate) picks_made_for: Option<(crate::workspace::filter_strip::Choices, Location)>,
	home_press: Option<(PathBuf, Point<Pixels>)>,
	right_press: Option<(Point<Pixels>, u32)>,
	home_selected: Option<PathBuf>,
	home_groups: Vec<HomeGroup>,
	home_at: Option<(usize, usize)>,
	home_tile: Option<(u8, usize)>,
	home_scroll: ScrollHandle,
	home_reveal: Option<bool>,
	home_tile_h: f32,
	recent_when: RecentWhen,
	recent_size: RecentSize,
	recent_sort: RecentSort,
	recent_selected: HashSet<PathBuf>,
	recent_chk_at: Option<Instant>,
	zoom_acc: f32,
	pinch_acc: f32,
	history_swipe: swipe::Swipe,
	name_hit: bool,
	icon_hit: bool,
	text_hit: bool,
	row_space_hit: bool,
	middle_item_hit: bool,
	slow_click: Option<(u32, u64)>,
	slow_click_serial: u64,
	hover_pick: Option<(u32, u64)>,
	hover_detail_target: Option<(PathBuf, u64)>,
	hover_walk: Option<PathBuf>,
	hover_detail_serial: u64,
	grid_hover: Option<(usize, u32)>,
	col_pick: Option<ColPick>,
	col_carry: Option<Pixels>,
	place_back: Option<(PathBuf, Pixels)>,
	col_no_autoselect: Option<PathBuf>,
	scroll_memory: Vec<(PathBuf, Pixels)>,
	row_memory: Vec<(PathBuf, String, Pixels)>,
	fold_memory: fold_memory::FoldMemory,
	fold_back: Option<(PathBuf, GroupBy, HashSet<String>)>,
	place_row: Option<(String, Pixels)>,
	back_row: Option<String>,
	center_reselect: bool,
	first_click: Option<FirstClick>,
	load_serial: u64,
	soft_pending: Option<Vec<Entry>>,
	space_hold: Option<Instant>,
	soft_started: Instant,
	_watch: Option<fw_win::watch::DirWatch>,
	_watch_task: Option<Task<()>>,
	pub renaming: Option<(u32, RenameInput)>,
	pub(crate) multi: Option<crate::multi_rename::Multi>,
	net_place: std::cell::RefCell<Option<(PathBuf, bool)>>,
	recycle: Option<Entity<crate::recycle_view::RecycleView>>,
	_bin_sub: Option<Subscription>,
	disk_usage: Option<Entity<crate::disk_usage::DiskUsageView>>,
	pub(crate) downloads: Option<Entity<crate::downloads_view::DownloadsView>>,
	pub git: Option<Arc<fw_win::git::GitStatus>>,
	git_commits: Option<Arc<std::collections::HashMap<String, fw_win::git::Commit>>>,
	column_cache: std::collections::HashMap<PathBuf, Arc<Vec<Entry>>>,
	column_spec: Option<(String, bool, SortSpec)>,
	column_reads: ColumnReads,
	folder_sizes: std::collections::HashMap<PathBuf, DirSize>,
	adaptive_pending: bool,
	pending_layout_properties: Option<(Option<String>, Option<String>)>,
	layout_seeded: bool,
	layout_dir: Option<PathBuf>,
	size_queue: Vec<PathBuf>,
	size_batches: Vec<(Arc<fw_win::foldersize::SizeBatch>, Vec<PathBuf>)>,
	size_polling: bool,
	pub(crate) size_walk_only: std::collections::HashSet<PathBuf>,
	col_scroll: ScrollHandle,
	col_reveal: bool,
	col_view_w: Pixels,
	col_key: Option<(PathBuf, Option<PathBuf>)>,
	col_start: ColumnsStart,
	folder_widths: std::collections::HashMap<PathBuf, Pixels>,
	divider_start: Option<(Pixels, Pixels)>,
	col_scrolls: std::collections::HashMap<PathBuf, UniformListScrollHandle>,
	col_scrolled: HashSet<(PathBuf, String)>,
	_git_task: Option<Task<()>>,
	overlays: Option<Arc<std::collections::HashMap<Arc<str>, i32>>>,
	overlay_cancel: Arc<AtomicBool>,
	overlay_dir: Option<PathBuf>,
	overlay_asked: HashSet<Arc<str>>,
	overlay_want: Vec<Arc<str>>,
	_overlay_task: Option<Task<()>>,
	overlay_soon: Option<Task<()>>,
	git_last: Option<Instant>,
	git_path: String,
	git_soon: Option<Task<()>>,
	_slow_task: Option<Task<()>>,
	drag_origin: Option<RowPress>,
	pub(crate) native_menu: bool,
	pub(crate) prepared_menu: Option<crate::ctx_menu::PreparedMenu>,
	pub(crate) prefetch_serial: u64,
	pointer_away: bool,
	marquee: Option<Marquee>,
	name_targets: HashMap<u32, NameTargets>,
	marquee_at: Point<Pixels>,
	marquee_over: f32,
	marquee_scrolling: bool,
	typeahead: (String, Instant),
	composition: list_ime::Composition,
	_rename_sub: Option<Subscription>,
	pending_nav_anim: Option<crate::nav_anim::NavTransition>,
	nav_anim: Option<(crate::nav_anim::NavTransition, usize, Instant)>,
	nav_anim_serial: usize,
	selection_gen: u64,
	selection_summary_cache: SelectionSummaryCache,
}

#[derive(Default)]
struct SelectionSummaryCache {
	cached: std::cell::Cell<Option<(u64, u64, (usize, u64, bool))>>,
}

impl SelectionSummaryCache {
	fn get_or_compute(&self, SelectionGen: u64, EntriesGen: u64, Selected: &HashSet<u32>, Entries: &[Entry]) -> (usize, u64, bool) {

		if Selected.is_empty() {
			return (0, 0, false);
		}
		if let Some((Sg, Eg, Summary)) = self.cached.get()
			&& Sg == SelectionGen
			&& Eg == EntriesGen
			&& Summary.0 == Selected.len()
		{
			return Summary;
		}
		let mut Size = 0;
		let mut HasDir = false;
		for &I in Selected {
			let E = &Entries[I as usize];
			Size += E.size;
			HasDir |= E.is_dir();
		}
		let Summary = (Selected.len(), Size, HasDir);
		self.cached.set(Some((SelectionGen, EntriesGen, Summary)));
		Summary

	}
}

impl EventEmitter<FolderEvent> for FolderView {}

impl Focusable for FolderView {
	fn focus_handle(&self, _: &App) -> FocusHandle {
		self.focus.clone()
	}
}

type ScanResult = Option<Arc<fw_win::git::GitStatus>>;
type ScanWaiters = HashMap<PathBuf, Vec<futures::channel::oneshot::Sender<ScanResult>>>;

struct RunningScan(PathBuf);

static SCANS: std::sync::LazyLock<std::sync::Mutex<ScanWaiters>> = std::sync::LazyLock::new(Default::default);

impl RunningScan {
	fn join(Root: &Path) -> Result<Self, futures::channel::oneshot::Receiver<ScanResult>> {

		let mut Scans = SCANS.lock().unwrap_or_else(|E| E.into_inner());
		if let Some(Waiters) = Scans.get_mut(Root) {
			let (Tx, Rx) = futures::channel::oneshot::channel();
			Waiters.retain(|w| !w.is_canceled());
			Waiters.push(Tx);
			return Err(Rx);
		}
		Scans.insert(Root.to_owned(), Vec::new());
		Ok(Self(Root.to_owned()))

	}

	fn finish(mut self, Result: ScanResult) -> ScanResult {

		let Waiters = SCANS.lock().unwrap_or_else(|E| E.into_inner()).remove(&self.0).unwrap_or_default();
		self.0.clear();
		for w in Waiters {
			let _ = w.send(Result.clone());
		}
		Result

	}
}

impl Drop for RunningScan {
	fn drop(&mut self) {
		if !self.0.as_os_str().is_empty() {
			SCANS.lock().unwrap_or_else(|E| E.into_inner()).remove(&self.0);
		}
	}
}

#[cfg(test)]
mod running_scan_tests {
	use super::RunningScan;
	use std::path::Path;
	use std::sync::Arc;

	#[test]
	fn concurrent_views_share_a_scan_and_a_later_refresh_starts_another() {

		let Root = Path::new("scan-test-a");
		let first = RunningScan::join(Root).ok().unwrap();
		let mut Other = RunningScan::join(Root).err().unwrap();
		let Independent = RunningScan::join(Path::new("scan-test-b")).ok().unwrap();
		let Result = Arc::new(fw_win::git::GitStatus::default());
		first.finish(Some(Result.clone()));
		assert!(Arc::ptr_eq(&Other.try_recv().unwrap().unwrap().unwrap(), &Result));
		assert!(RunningScan::join(Root).is_ok());
		drop(Independent);

	}

	#[test]
	fn failed_or_abandoned_scans_release_waiters() {

		let Root = Path::new("scan-test-c");
		let first = RunningScan::join(Root).ok().unwrap();
		let mut Other = RunningScan::join(Root).err().unwrap();
		first.finish(None);
		assert!(Other.try_recv().unwrap().unwrap().is_none());
		let Next = RunningScan::join(Root).ok().unwrap();
		let mut last = RunningScan::join(Root).err().unwrap();
		drop(Next);
		assert!(last.try_recv().is_err());
		assert!(RunningScan::join(Root).is_ok());

	}
}

fn refresh_keeps_place(location: &Location, Loading: bool, HasError: bool) -> bool {
	!Loading && !HasError && location.cloud_address().is_none()
		&& matches!(location, Location::Path(p) if !fw_win::ftp::is_remote(p) && !crate::archive_view::is_browsable_path(p))
}

fn reread_is_hard(location: &Location, HasError: bool) -> bool {
	HasError && location.path().is_some_and(|P| fw_win::ftp::is_remote(P))
}

impl FolderView {
	pub fn new(location: Location, places: Entity<Places>, Images: Entity<ImageCache>, Cx: &mut Context<Self>) -> Self {

		Cx.observe(&places, |_, _, Cx| Cx.notify()).detach();
		Cx.observe(&Images, |_, _, Cx| Cx.notify()).detach();
		Cx.observe_global::<crate::tags::Tags>(|This, Cx| {
			This.sortx_tags_changed(Cx);
			This.picks_made_for = None;
			if let Location::Tag(Id) = This.location().clone() {
				let tags = &Cx.global::<crate::tags::Tags>().0;
				if tags.def(Id).is_none() || tags.paths_with(Id) != This.tag_paths {
					This.load(Cx);
					return;
				}
			}
			if This.group == GroupBy::Tag {
				This.refresh_tag_snap(Cx);
				This.rebuild_visible();
			}
			Cx.notify();
		})
		.detach();
		let mut DefaultSizes = {
			let S = Cx.global::<crate::settings::Settings>();
			(S.default_row_size, S.default_grid_size)
		};
		let mut OrderSeen = {
			let S = Cx.global::<crate::settings::Settings>();
			(folder_order(S, false), S.folders_follow_sort)
		};
		let mut MixedSeen = Cx.global::<crate::settings::Settings>().folders_first_by_name_only;
		#[cfg(windows)]
		let mut CloudEnabled = Cx.global::<crate::settings::Settings>().hyperdrive_enabled;
		Cx.observe_global::<crate::settings::Settings>(move |This, Cx| {
			#[cfg(windows)]
			{
				let On = Cx.global::<crate::settings::Settings>().hyperdrive_enabled;
				if std::mem::replace(&mut CloudEnabled, On) != On && This.location().cloud_address().is_some() {
					This.load(Cx);
				}
			}
			let S = Cx.global::<crate::settings::Settings>();
			let Sizes = (S.default_row_size, S.default_grid_size);
			let Before = std::mem::replace(&mut DefaultSizes, Sizes);
			if Sizes != Before {
				This.default_sizes_changed(Before, Sizes, Cx);
			}
			let S = Cx.global::<crate::settings::Settings>();
			let Order = (folder_order(S, false), S.folders_follow_sort);
			if std::mem::replace(&mut OrderSeen, Order) != Order {
				This.folder_order_changed(Cx);
			}
			let Mixed = Cx.global::<crate::settings::Settings>().folders_first_by_name_only;
			if std::mem::replace(&mut MixedSeen, Mixed) != Mixed {
				This.folder_mixing_changed(Cx);
			}
			This.follow_settings_columns(Cx);
			let S = Cx.global::<crate::settings::Settings>();
			let (Hidden, System, Dot, Names) = (S.show_hidden, S.show_system_files, !S.show_dot_files, crate::settings::hide_names(S));
			if (This.filter.show_hidden, This.filter.show_system, This.filter.dot_hidden) != (Hidden, System, Dot) || This.filter.hide_names != Names {
				This.filter.show_hidden = Hidden;
				This.filter.show_system = System;
				This.filter.dot_hidden = Dot;
				This.filter.hide_names = Names;
				This.invalidate_columns();
				This.rebuild_visible();
			}
			This.resort_for_sizes(Cx);
			if This.git.is_some() && This.git_commits.is_none() && This.commit_cols_on(Cx) {
				This.refresh_git(Cx);
			}
			let GitPath = &Cx.global::<crate::settings::Settings>().git_path;
			if This.git_path != *GitPath {
				This.git_path = GitPath.clone();
				This.refresh_git(Cx);
			}
			Cx.notify();
		})
		.detach();
		let Prefs = Cx.global::<crate::settings::Settings>().clone();
		let mut This = Self {
			history: History::new(location),
			dual: false,
			compare: None,
			lens_owner: false,
			library_save: None,
			places,
			images: Images,
			view_mode: match Prefs.default_view {
				crate::settings::DefaultView::Details | crate::settings::DefaultView::Adaptive => ViewMode::Details,
				crate::settings::DefaultView::Grid | crate::settings::DefaultView::List | crate::settings::DefaultView::Cards => ViewMode::Grid,
				crate::settings::DefaultView::Columns => ViewMode::Columns,
			},
			grid_cols: 1,
			list_rows: 0,
			parts_shown: std::cell::Cell::new(false),
			part_tick: false,
			list_cols: Vec::new(),
			list_widths: None,
			list_size: 1,
			list_tile_w: LIST_WIDTHS[1],
			list_fit: None,
			grid_size: 2u8,
			name_line: TILE_NAME_LINE,
			rename_rows: 0,
			row_size: 1u8,
			col_drag: None,
			grid_units: Default::default(),
			grid_units_for: (0, 0, 0, 0),
			tail: 0,
			photo_layout: None,
			view_gen: 0,
			photo_aspects: HashMap::new(),
			photo_aspect_gen: 0,
			photo_group: false,
			photo_group_off: false,
			name_live: None,
			location_live: None,
			h_off: 0.,
			hbar_track: std::rc::Rc::new(std::cell::Cell::new((0., 0.))),
			hbar_grab: std::rc::Rc::new(std::cell::Cell::new(0.)),
			drag_room: (0., 0.),
			col_live: None,
			age_refresh: None,
			col_dragged: 0,
			col_save_gen: 0,
			auto_cols: Default::default(),
			auto_key: None,
			grid_style: GridStyle::Tiles,
			content_width: LAST_CONTENT_WIDTH.with(|w| w.get()),
			content_height: px(0.),
			viewport: Size::default(),
			content_origin: Point::default(),
			entries: Arc::new(Vec::new()),
			sorted_cache: None,
			entries_gen: 0,
			view_task: None,
			view_job: 0,
			grouped_at: 0,
			cloud_cache: Default::default(),
			parents: Vec::new(),
			tag_paths: Vec::new(),
			shell_items: Vec::new(),
			shell_kept: std::collections::HashSet::new(),
			shell_kept_ix: HashMap::new(),
			shell_merge_wait: None,
			shell_merge_task: None,
			shell_merges: 0,
			shell_title: None,
			shell_trail: Vec::new(),
			shell_address: None,
			address_asks: 0,
			search_stage: None,
			visible: Vec::new(),
			sort: SortSpec {
				key: Prefs.default_sort,
				dir: if Prefs.default_sort_desc { SortDir::Desc } else { SortDir::Asc },
				dirs_first: folder_order(&Prefs, Prefs.default_sort_desc).0,
				files_first: folder_order(&Prefs, Prefs.default_sort_desc).1,
			},
			sort_then: SortThen::from_list(Prefs.default_sort, &Prefs.default_sort_then),
			group: GroupBy::None,
			collapsed: HashSet::new(),
			tag_snap: Default::default(),
			win_tags: Default::default(),
			rows: Vec::new(),
			row_of_vi: Vec::new(),
			filter: Filter {
				show_hidden: Prefs.show_hidden,
				show_system: Prefs.show_system_files,
				dot_hidden: !Prefs.show_dot_files,
				hide_names: crate::settings::hide_names(&Prefs),
				..Filter::default()
			},
			selected: HashSet::new(),
			props: prop_cols::PropState::default(),
			sel_dur: sel_duration::SelDurationState::default(),
			sortx: Default::default(),
			sync_ext: Default::default(),
			cursor: None,
			anchor: None,
			focus_walk: false,
			parent_focus: false,
			parent_row_h: px(0.),
			tc_on: false,
			tc_unmark: false,
			loading: false,
			error: None,
			granting: false,
			load_ms: None,
			cancel: Arc::new(AtomicBool::new(false)),
			generation: 0,
			#[cfg(windows)]
			cloud_generation: None,
			#[cfg(windows)]
			cloud_unknown_sizes: HashSet::new(),
			#[cfg(windows)]
			cloud_recovery: None,
			watch_gen: 0,
			load_started: Instant::now(),
			_load_task: None,
			scroll: UniformListScrollHandle::new(),
			settings_scroll: ScrollHandle::new(),
			settings_shown: false,
			autoscroll: None,
			drag_edge: None,
			ring: Default::default(),
			own_cols: None,
			using_pinned_layout: false,
			focus: Cx.focus_handle(),
			reselect: None,
			open_after_load: None,
			reselect_renamed: false,
			list_reveal: None,
			menu_after_load: None,
			bg_menu_after_load: None,
			renamed: None,
			rename_after_load: false,
			reselect_many: None,
			pending_rename: false,
			picking: false,
			query_by_filter: false,
			choices: Default::default(),
			picks_made_for: None,
			home_press: None,
			right_press: None,
			home_selected: None,
			home_groups: Vec::new(),
			home_at: None,
			home_tile: None,
			home_scroll: ScrollHandle::new(),
			home_reveal: None,
			home_tile_h: 0.,
			recent_when: RecentWhen::Any,
			recent_size: RecentSize::Any,
			recent_sort: RecentSort::Opened,
			recent_selected: HashSet::new(),
			recent_chk_at: None,
			zoom_acc: 0.0,
			pinch_acc: 0.0,
			history_swipe: swipe::Swipe::Idle,
			name_hit: false,
			icon_hit: false,
			text_hit: false,
			row_space_hit: false,
			middle_item_hit: false,
			slow_click: None,
			slow_click_serial: 0,
			hover_pick: None,
			hover_detail_target: None,
			hover_walk: None,
			hover_detail_serial: 0,
			grid_hover: None,
			col_pick: None,
			col_carry: None,
			place_back: None,
			col_no_autoselect: None,
			scroll_memory: Vec::new(),
			fold_memory: Default::default(),
			fold_back: None,
			row_memory: Vec::new(),
			place_row: None,
			back_row: None,
			center_reselect: false,
			first_click: None,
			load_serial: 0,
			soft_pending: None,
			space_hold: None,
			soft_started: Instant::now(),
			_watch: None,
			_watch_task: None,
			renaming: None,
			multi: None,
			net_place: Default::default(),
			_rename_sub: None,
			drag_origin: None,
			native_menu: false,
			prepared_menu: None,
			prefetch_serial: 0,
			pointer_away: false,
			marquee: None,
			name_targets: HashMap::new(),
			marquee_at: Point::default(),
			marquee_over: 0.,
			marquee_scrolling: false,
			typeahead: (String::new(), Instant::now()),
			composition: Default::default(),
			recycle: None,
			_bin_sub: None,
			disk_usage: None,
			downloads: None,
			git: None,
			git_commits: None,
			column_cache: Default::default(),
			column_spec: None,
			column_reads: ColumnReads::default(),
			folder_sizes: Default::default(),
			adaptive_pending: false,
			pending_layout_properties: None,
			layout_seeded: false,
			layout_dir: None,
			size_queue: Default::default(),
			size_batches: Default::default(),
			size_polling: false,
			size_walk_only: Default::default(),
			col_scroll: ScrollHandle::new(),
			col_reveal: false,
			col_view_w: px(0.),
			col_key: None,
			col_start: ColumnsStart::default(),
			folder_widths: Default::default(),
			divider_start: None,
			col_scrolls: Default::default(),
			col_scrolled: HashSet::new(),
			_git_task: None,
			overlays: None,
			overlay_cancel: Arc::new(AtomicBool::new(false)),
			overlay_dir: None,
			overlay_asked: HashSet::new(),
			overlay_want: Vec::new(),
			_overlay_task: None,
			overlay_soon: None,
			git_last: None,
			git_path: Prefs.git_path.clone(),
			git_soon: None,
			_slow_task: None,
			pending_nav_anim: Some(crate::nav_anim::NavTransition::BottomToTop),
			nav_anim: None,
			nav_anim_serial: 0,
			selection_gen: 0,
			selection_summary_cache: SelectionSummaryCache::default(),
		};
		This.load(Cx);
		This

	}

	pub fn download_from_link(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.location().cloud_address().is_some() { return }
		let Location::Path(Dir) = self.location().clone() else { return };
		crate::hyperdownload::ask_link(Dir, Window, Cx);

	}

	pub fn location(&self) -> &Location {
		self.history.current()
	}

	pub fn title(&self, Cx: &App) -> String {

		if let Location::Tag(Id) = self.location() {
			if let Some(D) = Cx.global::<crate::tags::Tags>().0.def(*Id) {
				return format!("{} {}", crate::t!("Etiket:"), crate::i18n::td(&D.name));
			}
		}
		if let Location::Shell { name: Name, .. } = self.location() {
			if Name.is_empty() {
				if let Some(t) = &self.shell_title {
					return t.clone();
				}
			}
		}
		if let Location::Path(P) = self.location() {
			if let Some(Name) = self.places.read(Cx).drives.iter().find(|D| same_root(&D.root, P)).map(crate::places::drive_name) {
				return Name;
			}
			if let Some(L) = fw_win::localized::label_if_known(P) {
				return L.to_string();
			}
		}
		if let Location::DiskUsage(P) = self.location() {
			return crate::disk_usage::title(P);
		}
		crate::i18n::td(&self.location().title())

	}

	pub fn tab_icon(&self) -> L {
		match self.location() {
			Location::Home if fw_core::history::HOME_AS_THIS_PC.load(std::sync::atomic::Ordering::Relaxed) => L::Monitor,
			Location::Home => L::House,
			Location::Settings => L::Settings,
			Location::RecycleBin => L::Trash,
			Location::Search { .. } => L::Search,
			Location::Tag(_) => L::Tag,
			Location::Library { .. } => L::Library,
			Location::Shell { parsing: Parsing, .. } if Parsing.eq_ignore_ascii_case(fw_win::shellfolder::THIS_PC) => L::Monitor,
			Location::Shell { .. } => L::Usb,
			Location::DiskUsage(_) => L::ChartPie,
			Location::Downloads => L::ArrowDownToLine,
			Location::WhatsNew => L::Sparkles,
			Location::Path(P) if fw_core::hyperdrive::is_cloud(P) => L::Cloud,
			Location::Path(P) if fw_win::network::server_root(P).is_some() => L::Server,
			Location::Path(P) if crate::archive_view::is_browsable_path_by_name(P) => L::FileArchive,
			Location::Path(P) => {
				if P.parent().is_none() {
					L::HardDrive
				} else {
					L::Folder
				}
			}
		}
	}

	fn arm_nav_anim(&mut self, Kind: Option<crate::nav_anim::NavTransition>) {
		if crate::settings::folder_animations().is_on() {
			self.pending_nav_anim = Kind;
		} else {
			self.pending_nav_anim = None;
			self.nav_anim = None;
		}
	}

	fn commit_nav_anim(&mut self) {

		let Some(RawKind) = self.pending_nav_anim.take() else { return };
		let Some(Kind) = RawKind.apply_pref(crate::settings::folder_animations()) else {
			self.nav_anim = None;
			return;
		};
		self.nav_anim_serial = self.nav_anim_serial.wrapping_add(1);
		self.nav_anim = Some((Kind, self.nav_anim_serial, Instant::now()));

	}

	pub fn play_tab_entrance(&mut self, Cx: &mut Context<Self>) {

		if !Cx.global::<crate::settings::Settings>().folder_animations_on_tabs {
			self.nav_anim = None;
			return;
		}
		let Some(Kind) = crate::nav_anim::NavTransition::BottomToTop.apply_pref(crate::settings::folder_animations()) else {
			self.nav_anim = None;
			return;
		};
		self.pending_nav_anim = None;
		self.nav_anim_serial = self.nav_anim_serial.wrapping_add(1);
		self.nav_anim = Some((Kind, self.nav_anim_serial, Instant::now()));
		Cx.notify();

	}

	fn wrap_nav_anim(&mut self, El: AnyElement, AllowHorizontal: bool) -> AnyElement {

		if !crate::settings::folder_animations().is_on() {
			self.nav_anim = None;
			return El;
		}
		let Some((Kind, Serial, Started)) = self.nav_anim else {
			return El;
		};
		if !AllowHorizontal && Kind.is_horizontal() {
			self.nav_anim = None;
			return El;
		}
		let Ms = Kind.duration_ms();
		if Started.elapsed() >= Duration::from_millis(Ms + 120) {
			self.nav_anim = None;
			return El;
		}
		div()
			.flex_1()
			.min_h_0()
			.size_full()
			.overflow_hidden()
			.flex()
			.flex_col()
			.child(
				div()
					.flex_1()
					.min_h_0()
					.size_full()
					.flex()
					.flex_col()
					.relative()
					.child(El)
					.with_animation(
						("folder-nav", Serial),
						Animation::new(Duration::from_millis(Ms)).with_easing(|t| t),
						move |El, t| {
							let F = crate::nav_anim::frame(Kind, t);
							El.when(F.dx.abs() > 0.05, |D| D.left(px(F.dx)))
								.when(F.dy.abs() > 0.05, |D| D.top(px(F.dy)))
								.when(F.opacity < 0.999, |D| D.opacity(F.opacity))
						},
					),
			)
			.into_any_element()

	}

	pub fn navigate(&mut self, To: Location, Cx: &mut Context<Self>) {

		let To = if this_pc_to_home(Cx.global::<crate::settings::Settings>().this_pc_opens_home, &To) { Location::Home } else { To };
		if let Some((Other, There)) = self.compare_follow(&To, Cx) {
			Cx.defer(move |Cx| {
				let _ = Other.update(Cx, |V, Cx| V.navigate(There, Cx));
			});
		}
		let AnimKind = crate::nav_anim::classify_navigation(self.location(), &To);
		self.remember_scroll();
		if To == Location::RecycleBin {
			self.recycle = None;
			self._bin_sub = None;
		}
		if let Location::Path(path) = &To {
			if !fw_core::hyperdrive::is_cloud(path) && crate::archive_view::may_be_archive_name(path) {
				crate::suggest::wanted(crate::suggest::Tip::Archives, Cx);
			}
		}
		if To.path().is_none() {
			self.col_start.opened();
		}
		self.arm_nav_anim(AnimKind);
		self.history.navigate(To);
		self.filter.query.clear();
		self.load(Cx);

	}

	pub fn replace_location(&mut self, To: Location, Cx: &mut Context<Self>) {

		self.remember_scroll();
		self.history.replace_current(To);
		self.filter.query.clear();
		self.load(Cx);

	}

	pub fn open_place(&mut self, To: Location, Cx: &mut Context<Self>) {

		self.col_start.opened();
		self.navigate(To, Cx);

	}

	pub fn back(&mut self, Cx: &mut Context<Self>) {

		if *self.location() == Location::Settings && crate::settings_view::go_up(Cx) {
			self.arm_nav_anim(Some(crate::nav_anim::NavTransition::LeftToRight));
			self.commit_nav_anim();
			Cx.notify();
			return;
		}
		if let (Location::DiskUsage(_), Some(Dv)) = (self.location(), self.disk_usage.clone()) {
			if Dv.read(Cx).can_back() {
				Dv.update(Cx, |D, Cx| D.back(Cx));
				Cx.notify();
				return;
			}
		}
		let From = self.location().clone();
		self.remember_scroll();
		if self.history.back().is_some() {
			self.arm_nav_anim(Some(crate::nav_anim::NavTransition::LeftToRight));
			self.select_where_i_came_from(&From, Cx);
			let To = self.location().clone();
			self.return_to_place(&To);
			self.col_start.went_back_to(To.path());
			self.load(Cx);
		}

	}

	fn remember_scroll(&mut self) {

		const KEPT: usize = 64;
		let Some(path) = self.location().path().map(Path::to_path_buf) else { return };
		self.fold_memory.keep(&path, self.group, &self.collapsed);
		let Y = self.scroll.0.borrow().base_handle.offset().y;
		self.scroll_memory.retain(|(P, _)| *P != path);
		self.scroll_memory.push((path.clone(), Y));
		if self.scroll_memory.len() > KEPT {
			self.scroll_memory.remove(0);
		}
		self.row_memory.retain(|(P, ..)| *P != path);
		let Rh = self.row_h();
		let row = self
			.cursor
			.filter(|&Vi| self.visible.get(Vi).is_some_and(|Ei| self.selected.contains(Ei)))
			.or_else(|| (Y < px(-0.5)).then(|| (-Y / Rh).ceil() as usize));
		if self.view_mode == ViewMode::Details
			&& !self.grouped()
			&& let Some(Vi) = row
			&& let Some(&Ei) = self.visible.get(Vi)
		{
			let FromTop = Rh * Vi as f32 + Y;
			self.row_memory.push((path, self.entries[Ei as usize].name.to_string(), FromTop));
			if self.row_memory.len() > KEPT {
				self.row_memory.remove(0);
			}
		}

	}

	fn return_to_place(&mut self, To: &Location) {

		if self.view_mode == ViewMode::Columns {
			return;
		}
		self.fold_back = To.path().and_then(|P| self.fold_memory.of(P).map(|(Group, Folded)| (P.to_path_buf(), Group, Folded)));
		let Remembered = To.path().and_then(|P| self.scroll_memory.iter().rev().find(|(q, _)| q == P)).map(|(_, Y)| *Y);
		self.place_row = To.path().and_then(|P| self.row_memory.iter().rev().find(|(q, ..)| q == P)).map(|(_, Name, At)| (Name.clone(), *At));
		if self.reselect.is_some() {
			self.col_carry = Remembered;
		} else {
			self.place_back = To.path().map(Path::to_path_buf).zip(Remembered);
		}
		self.center_reselect = self.reselect.is_some() && Remembered.is_none();

	}

	fn select_where_i_came_from(&mut self, From: &Location, Cx: &mut Context<Self>) {
		if Cx.global::<crate::settings::Settings>().select_previous_on_up
			&& let Some(Name) = fw_core::history::came_from(From, self.location())
		{
			self.reselect = Some(Name);
		}
	}

	pub fn forward(&mut self, Cx: &mut Context<Self>) {

		if let (Location::DiskUsage(_), Some(Dv)) = (self.location(), self.disk_usage.clone()) {
			if Dv.read(Cx).can_forward() {
				Dv.update(Cx, |D, Cx| D.forward(Cx));
				Cx.notify();
				return;
			}
		}
		self.remember_scroll();
		if self.history.forward().is_some() {
			self.arm_nav_anim(Some(crate::nav_anim::NavTransition::RightToLeft));
			let To = self.location().clone();
			self.return_to_place(&To);
			self.col_start.went_back_to(To.path());
			self.load(Cx);
		}

	}

	pub fn jump(&mut self, Back: bool, n: usize, Cx: &mut Context<Self>) {

		let From = self.location().clone();
		self.remember_scroll();
		let Moved = if Back { self.history.back_n(n) } else { self.history.forward_n(n) };
		if Moved {
			self.arm_nav_anim(Some(if Back { crate::nav_anim::NavTransition::LeftToRight } else { crate::nav_anim::NavTransition::RightToLeft }));
			if Back {
				self.select_where_i_came_from(&From, Cx);
			}
			let To = self.location().clone();
			self.return_to_place(&To);
			self.col_start.went_back_to(To.path());
			self.load(Cx);
		}

	}

	pub fn up(&mut self, Cx: &mut Context<Self>) {

		let Cur = self.location().clone();
		if let Some(Parent) = Cur.parent() {
			if self.view_mode == ViewMode::Columns || Cx.global::<crate::settings::Settings>().select_previous_on_up {
				self.reselect = up_reselect_name(&Cur, &Parent, self.shell_title.as_deref());
			}
			self.return_to_place(&Parent);
			self.navigate(Parent, Cx);
		}

	}

	pub(crate) fn has_parent_row(&self, Cx: &App) -> bool {
		self.view_mode != ViewMode::Columns && shows_parent_row(Cx.global::<crate::settings::Settings>().parent_row, self.location())
	}

	fn parent_row_focused(&self, Cx: &App) -> bool {
		parent_row_holds_keyboard(self.parent_focus, self.cursor.is_none(), self.selected.is_empty(), self.tc_on, self.renaming.is_none())
			&& self.has_parent_row(Cx)
	}

	fn focus_parent_row(&mut self, Cx: &mut Context<Self>) {

		if !self.tc_on || self.tc_unmark {
			self.selected.clear();
			self.bump_selection();
		}
		self.cursor = None;
		self.focus_walk = false;
		self.parent_focus = true;
		Cx.notify();

	}

	pub(crate) fn content_origin(&self) -> Point<Pixels> {
		self.content_origin
	}

	pub fn go_up_to(&mut self, To: Location, Cx: &mut Context<Self>) {

		let Some(Name) = fw_core::history::child_toward(self.location(), &To) else {
			self.navigate(To, Cx);
			return;
		};
		if self.view_mode == ViewMode::Columns || Cx.global::<crate::settings::Settings>().select_previous_on_up {
			self.reselect = Some(Name);
		}
		self.return_to_place(&To);
		self.navigate(To, Cx);

	}

	fn invalidate_columns(&mut self) {

		self.column_cache.clear();
		self.column_reads.invalidate();

	}

	fn forget_column(&mut self, Dir: &Path) {

		self.column_cache.remove(Dir);
		self.column_reads.forget(Dir);

	}

	fn ensure_column(&mut self, Dir: PathBuf, Cx: &mut Context<Self>) {

		let Now = (self.filter.patterns.clone(), self.filter.folders_only, self.sort);
		if self.column_spec.as_ref() != Some(&Now) {
			self.invalidate_columns();
			self.column_spec = Some(Now);
		}
		if self.column_cache.contains_key(&Dir) {
			return;
		}
		let Some(Generation) = self.column_reads.start(&Dir) else { return };
		if self.column_cache.len() > 48 {
			self.column_cache.clear();
		}
		let Shown = Filter {
			show_hidden: self.filter.show_hidden,
			show_system: self.filter.show_system,
			dot_hidden: self.filter.dot_hidden,
			hide_names: self.filter.hide_names.clone(),
			patterns: self.filter.patterns.clone(),
			folders_only: self.filter.folders_only,
			..Default::default()
		};
		let Spec = self.column_sort(&Dir, Cx);
		let D2 = Dir.clone();
		let Work = Cx.background_spawn(async move {
			let mut V = Vec::new();
			match crate::archive_view::split(&D2) {
				Some((Archive, Inner)) => {
					if crate::archive_view::password_gate(&Archive).is_none() {
						V = crate::archive_view::list_inside(&Archive, &Inner).unwrap_or_default();
					}
				}
				None => {
					let _ = fw_win::list_dir(&D2, 4096, &|| false, &mut |B| V.extend(B));
				}
			}
			let Shown = Shown.prepare();
			V.retain(|E| Shown.accepts(E));
			V.sort_by(|A, B| Spec.compare(A, B));
			V
		});
		Cx.spawn(async move |This, Cx| {
			let V = Work.await;
			let _ = This.update(Cx, |t, Cx| {
				if t.column_reads.finish(&Dir, Generation) {
					t.column_cache.insert(Dir, Arc::new(V));
					Cx.notify();
				}
			});
		})
		.detach();

	}

	fn render_col_rows(&mut self, Range: std::ops::Range<usize>, Window: &mut Window, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let ListText = crate::settings::list_text_px(Window);
		let HoverSelect = Cx.global::<crate::settings::Settings>().select_on_hover;
		let Ext = ExtDisplay::from_settings(Cx.global::<crate::settings::Settings>());
		let Alternating = Cx.global::<crate::settings::Settings>().alternating_rows;
		let HeatNow = Cx.global::<crate::settings::Settings>().heatmap.then(now_ms);
		let P = Palette::for_window(Window);
		let RowIcons = icons::RowIcons::new(Cx.global::<crate::settings::Settings>(), P.dark, px(28.0f32));
		let NameColors = crate::themes::name_colors(Cx.global::<crate::settings::Settings>().file_type_colors, P.dark);
		let CompareMarks = self.compare_marks(Cx);
		let A11y = Window.is_a11y_active();
		let mut Out = Vec::with_capacity(Range.len());
		for Vi in Range {
			let Some(&Ei) = self.visible.get(Vi) else { break };
			let E = &self.entries[Ei as usize];
			let Selected = self.selected.contains(&Ei);
			let Heat = HeatNow.and_then(|Now| entry_heat(E, Now, P.dark));
			let Picture = self.row_picture(&RowIcons, Ei, None, Cx);
			let Overlay = self.overlay_of(Ei, RowIcons.side, Cx);
			let E = &self.entries[Ei as usize];
			let IsDir = E.is_dir();
			let Dim = E.is_hidden() || E.is_cloud_placeholder() || (crate::cut_marks::any() && self.path_of(Ei).is_some_and(|P| crate::cut_marks::is_cut(&P)));
			let RenameInput = self.renaming.as_ref().filter(|(I, _)| *I == Ei).map(|(_, Inp)| Inp.clone());
			let NameEl: AnyElement = match RenameInput {
				Some(Inp) => row_rename_frame(P.card_bg, P.accent)
					.flex_1()
					.min_w_0()
					.h(RENAME_SLOT)
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.capture_any_mouse_down(Cx.listener(|This, Ev: &MouseDownEvent, _, Cx| {
						if This.multi.is_some() && Ev.button == MouseButton::Right {
							Cx.stop_propagation();
						}
					}))
					.capture_any_mouse_up(Cx.listener(|This, Ev: &MouseUpEvent, Window, Cx| {
						if This.multi.is_some() && Ev.button == MouseButton::Right {
							Cx.stop_propagation();
							This.multi_rename_menu(Window, Cx);
						}
					}))
					.on_mouse_down_out(Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.commit_rename_if_open(Window, Cx)))
					.child(Inp.render_single(RenameSize::label(ListText), px(2.0f32)))
					.into_any_element(),
				None => div()
					.flex_1()
					.min_w_0()
					.overflow_hidden()
					.text_ellipsis()
					.whitespace_nowrap()
					.when_some(NameColors.as_ref().and_then(|c| c.of(E)), |D, c| D.text_color(c))
					.when(Dim, |D| D.opacity(0.6))
					.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.name_hit = true))
					.child(crate::rtl::display_text(&self.row_label(E, Ext, self.renamed.as_ref())))
					.into_any_element(),
			};
			Out.push(
				h_flex()
					.id(("crow", Vi))
					.role(Role::ListBoxOption)
					.aria_label(crate::rtl::display_text(&self.row_label(E, Ext, self.renamed.as_ref())))
					.when(A11y, |D| D.aria_description(a11y_item_description(E, None)))
					.aria_selected(Selected)
					.when(self.cursor == Some(Vi), |D| D.aria_active_descendant())
					.w_full()
					.h(px(28.0f32))
					.px_2()
					.gap_2()
					.items_center()
					.rounded(theme::RADIUS_SM)
					.text_size(ListText)
					.relative()
					.when(hand_cursor(Cx.global::<crate::settings::Settings>().single_click, IsDir), |D| D.cursor_pointer())
					.when(Selected, |D| D.bg(theme::selected_item(&P, Cx)).child(theme::selection_pill(&P)))
					.when(!Selected && Alternating && Vi % 2 == 1, |D| D.bg(P.stripe()))
					.when_some(Heat.filter(|_| !Selected), |D, H| D.bg(H))
					.when(!Selected, |D| D.hover(|S| S.bg(if Alternating { P.stripe_hover() } else { P.hover })))
					.child(div().flex_shrink_0().relative().on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.icon_hit = true)).child(download_marked(link_marked(
						faded(Picture, Dim, RowIcons.side),
						RowIcons.side,
						E.link,
						Overlay,
					), self.part_frac(Ei))).when_some(self.path_of(Ei).and_then(|P| crate::tags::first_color(&P, Cx)), |D, c| D.child(crate::tags::corner_dot(c, P.card_bg))))
					.child(NameEl)
					.children(CompareMarks.as_ref().and_then(|M| self.compare_mark_of(M, Ei)).map(|M| compare::badge(M, Vi)))
					.when(IsDir, |D| D.child(Icon::new(L::ChevronRight).size(icon::XS).text_color(P.text_tertiary)))
					.on_mouse_down(
						MouseButton::Left,
						Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| This.on_row_mouse_down(Vi, Ev, Window, Cx)),
					)
					.on_mouse_up(MouseButton::Left, Cx.listener(move |This, Ev: &MouseUpEvent, _, Cx| This.on_row_mouse_up(Vi, Ev, Cx)))
					.on_mouse_down(
						MouseButton::Right,
						Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| This.on_row_right_down(Vi, Ev.position, Window, Cx)),
					)
					.on_mouse_down(MouseButton::Middle, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| This.middle_open(Vi, Ev.modifiers.shift, Ev.position, Cx)))
					.when_some(self.path_of(Ei), |D, path| file_drop_target(D, path, IsDir, &P, Some(Cx.entity().downgrade())))
					.on_hover(Cx.listener(move |This, On: &bool, Window, Cx| {
						This.item_hover(Vi, *On, Window, Cx);
						if HoverSelect {
							This.hover_row(Vi, *On, Cx);
						}
					}))
					.into_any_element(),
			);
		}
		Out

	}

	fn active_column_width(&self) -> Pixels {
		self.current_dir().as_deref().map_or(COL_W, |Dir| self.side_width(Dir))
	}

	fn side_width(&self, Dir: &Path) -> Pixels {
		self.folder_widths.get(Dir).copied().unwrap_or(COL_W)
	}

	fn fit_folder_column(&mut self, Dir: &Path, Window: &mut Window, Cx: &mut Context<Self>) {

		let Ext = ExtDisplay::from_settings(Cx.global::<crate::settings::Settings>());
		let Current = self.current_dir().as_deref() == Some(Dir);
		let Names: Box<dyn Iterator<Item = &Entry> + '_> = if Current {
			Box::new(self.visible.iter().filter_map(|&I| self.entries.get(I as usize)))
		} else if let Some(Col) = self.column_cache.get(Dir) {
			Box::new(Col.iter())
		} else { return };
		let mut Candidates: Vec<_> = Names.map(|E| (E.shown().chars().count(), E)).collect();
		if Candidates.len() > 400 {
			Candidates.select_nth_unstable_by_key(400, |(n, _)| std::cmp::Reverse(*n));
			Candidates.truncate(400);
		}
		let Style = Window.text_style();
		let Size = crate::settings::list_text_px(Window);
		let Width = Candidates.into_iter().map(|(_, E)| {
			let Name = if Current { self.row_label(E, Ext, self.renamed.as_ref()) }
				else { shown_name(E, Ext) };
			let Line = Window.text_system().layout_line(&Name, Size, &[Style.to_run(Name.len())], None);
			Line.width + px(if E.is_dir() { 82. } else { 62. })
		}).fold(px(140.), Pixels::max);
		self.folder_widths.insert(Dir.to_owned(), folder_width(Width));
		Cx.notify();

	}

	fn folder_divider(&self, Dir: PathBuf, Width: Pixels, I: usize, P: &Palette, Cx: &Context<Self>) -> impl IntoElement {

		let Accent = P.accent;
		let Payload = FolderDivider(Dir.clone());
		div().id(("folder-divider", I)).w(DIVIDER_W).h_full().flex_shrink_0().cursor_col_resize()
			.hover(move |S| S.bg(Accent))
			.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| {
				Cx.stop_propagation();
				if Ev.click_count >= 2 {
					This.divider_start = None;
					This.fit_folder_column(&Dir, Window, Cx);
				} else {
					This.divider_start = Some((Ev.position.x, Width));
				}
			}))
			.on_drag(Payload, |_, _, _, Cx| Cx.new(|_| ColumnGhost))

	}

	fn render_columns(&mut self, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Cur = self.current_dir();
		let AtFolder = Cx.global::<crate::settings::Settings>().column_view_start_at_folder;
		let Dirs = Cur.as_deref().map(|c| self.col_start.ancestors(c, AtFolder)).unwrap_or_default();
		let Ancestors: Vec<(PathBuf, String)> = Dirs
			.iter()
			.enumerate()
			.filter_map(|(I, D)| {
				let Child = Dirs.get(I + 1).map(PathBuf::as_path).or(Cur.as_deref())?;
				Some((D.clone(), fw_core::history::display_name(Child)))
			})
			.collect();
		let NextDir = self.cursor_entry().filter(|&Ei| self.entries[Ei as usize].is_dir()).and_then(|Ei| self.path_of(Ei));
		for (D, _) in &Ancestors {
			self.ensure_column(D.clone(), Cx);
		}
		if let Some(n) = &NextDir {
			self.ensure_column(n.clone(), Cx);
		}
		let Key = (Cur.clone().unwrap_or_default(), NextDir.clone());
		if self.col_key.as_ref() != Some(&Key) {
			self.col_key = Some(Key);
			self.col_reveal = true;
		}
		if self.col_view_w != self.content_width {
			self.col_view_w = self.content_width;
			self.col_reveal = true;
		}
		if std::mem::take(&mut self.col_reveal) {
			let Total = Ancestors.iter().fold(self.active_column_width(), |w, (D, _)| w + self.side_width(D))
				+ NextDir.as_deref().map_or(px(0.), |D| self.side_width(D));
			let Over = (Total - self.content_width).max(px(0.));
			self.col_scroll.set_offset(point(-Over, px(0.)));
		}

		let Entity = Cx.entity();
		let mut Strip = h_flex().id("columns").size_full().overflow_x_scroll().track_scroll(&self.col_scroll);
		Strip.style().restrict_scroll_to_axis = Some(true);
		let CurrentIndex = Ancestors.len();
		for (K, (Dir, OnPath)) in Ancestors.into_iter().enumerate() {
			let Width = self.side_width(&Dir);
			let List = self.column_cache.get(&Dir).cloned();
			let Handle = self.col_scrolls.entry(Dir.clone()).or_insert_with(UniformListScrollHandle::new).clone();
			if let Some(L) = &List {
				if self.col_scrolled.insert((Dir.clone(), OnPath.clone())) {
					if let Some(I) = L.iter().position(|E| *E.name == *OnPath) {
						Handle.scroll_to_item(I, ScrollStrategy::Center);
					}
				}
			}
			Strip = Strip.child(static_column(("col-anc", K).into(), Dir.clone(), List, Width, Some(OnPath), Some(Handle), P, Entity.clone()))
				.child(self.folder_divider(Dir, Width, K, P, Cx));
		}
		let Count = self.visible.len();
		Strip = Strip.child(
			div()
				.w(self.active_column_width() - if Cur.is_some() { DIVIDER_W } else { px(0.) })
				.flex_shrink_0()
				.h_full()
				.border_r_1()
				.border_color(P.divider)
				.relative()
				.child(
					restrict_column_scroll(uniform_list("col-cur", Count, Cx.processor(|This, Range, Window, Cx| This.render_col_rows(Range, Window, Cx))))
						.track_scroll(&self.scroll)
						.size_full()
						.p_1(),
				)
				.when(Count > 0, |D| D.child(Scrollbar::list("col-cur-scrollbar", &self.scroll, scrollbar_mode()))),
		);
		if let Some(Dir) = Cur {
			Strip = Strip.child(self.folder_divider(Dir, self.active_column_width(), CurrentIndex, P, Cx));
		}
		if let Some(Nd) = NextDir {
			let Width = self.side_width(&Nd);
			let List = self.column_cache.get(&Nd).cloned();
			let Handle = self.col_scrolls.entry(Nd.clone()).or_insert_with(UniformListScrollHandle::new).clone();
			Strip = Strip.child(static_column("col-next".into(), Nd.clone(), List, Width, None, Some(Handle), P, Entity))
				.child(self.folder_divider(Nd, Width, CurrentIndex + 1, P, Cx));
		}
		div()
			.relative()
			.size_full()
			.on_drag_move(Cx.listener(|This, E: &DragMoveEvent<FolderDivider>, _, Cx| {
				let Some((X, Original)) = This.divider_start else { return };
				let Dir = E.drag(Cx).0.clone();
				This.folder_widths.insert(Dir, folder_width(Original + E.event.position.x - X));
				Cx.notify();
			}))
			.on_mouse_up(MouseButton::Left, Cx.listener(|This, _, _, _| This.divider_start = None))
			.on_mouse_up_out(MouseButton::Left, Cx.listener(|This, _, _, _| This.divider_start = None))
			.child(Strip)
			.child(
				Scrollbar::horizontal("columns-hscrollbar", &self.col_scroll, match scrollbar_mode() {
					ScrollbarMode::Always => ScrollbarMode::Always,
					_ => ScrollbarMode::Hover,
				}),
			)
			.into_any_element()

	}

	pub(crate) fn bin_view(&mut self, Cx: &mut Context<Self>) -> Entity<crate::recycle_view::RecycleView> {

		if let Some(Rv) = &self.recycle {
			return Rv.clone();
		}
		let Images = self.images.clone();
		let Rv = Cx.new(|Cx| crate::recycle_view::RecycleView::new(Images, Cx));
		self._bin_sub = Some(Cx.observe(&Rv, |_, _, Cx| Cx.notify()));
		self.recycle = Some(Rv.clone());
		Rv

	}

	fn bin_key_move(&mut self, Delta: isize, Extend: bool, Cx: &mut Context<Self>) -> bool {
		match (self.location(), self.recycle.clone()) {
			(Location::RecycleBin, Some(Rv)) => {
				Rv.update(Cx, |r, Cx| r.key_move(Delta, Extend, Cx));
				true
			}
			_ => false,
		}
	}

	fn bin_delete(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> bool {
		match (self.location(), self.recycle.clone()) {
			(Location::RecycleBin, Some(Rv)) => {
				Rv.update(Cx, |r, Cx| r.delete_selected(Window, Cx));
				true
			}
			_ => false,
		}
	}

	pub(crate) fn can_back(&self, Cx: &App) -> bool {
		self.history.can_back()
			|| self.disk_usage_shown(Cx).is_some_and(|D| D.can_back())
			|| *self.location() == Location::Settings && crate::settings_view::can_go_back(Cx)
	}

	pub(crate) fn can_forward(&self, Cx: &App) -> bool {
		self.history.can_forward() || self.disk_usage_shown(Cx).is_some_and(|D| D.can_forward())
	}

	fn disk_usage_shown<'a>(&'a self, Cx: &'a App) -> Option<&'a crate::disk_usage::DiskUsageView> {
		match (self.location(), &self.disk_usage) {
			(Location::DiskUsage(_), Some(Dv)) => Some(Dv.read(Cx)),
			_ => None,
		}
	}

	pub(crate) fn analysis(&self) -> Option<Entity<crate::disk_usage::DiskUsageView>> {
		self.disk_usage.clone()
	}

	pub(crate) fn reload_bin(&mut self, Cx: &mut Context<Self>) {
		if let (Location::RecycleBin, Some(Rv)) = (self.location(), self.recycle.clone()) {
			Rv.update(Cx, |r, Cx| r.reload(Cx));
		}
	}

	fn offer_bitlocker_unlock(&mut self, Cx: &mut Context<Self>) {

		let Some(Letter) = self.location().path().and_then(|P| P.to_str()).and_then(|P| P.chars().next()).filter(|c| c.is_ascii_alphabetic())
		else {
			return;
		};
		Cx.spawn(async move |This, Cx| {
			let Locked = Cx.background_spawn(async move { fw_win::volume::bitlocker_locked(Letter) }).await;
			if !Locked {
				return;
			}
			let _ = This.update(Cx, |V, Cx| {
				V.error = Some(t!("Bu sürücü BitLocker ile kilitli. Kilidini açmak için Windows'un parola penceresi açıldı.").to_string());
				Cx.notify();
			});
			let Open = Cx
				.background_spawn(async move {
					let _ = fw_win::volume::bitlocker_unlock_prompt(Letter);
					!fw_win::volume::bitlocker_locked(Letter)
				})
				.await;
			if Open {
				let _ = This.update(Cx, |V, Cx| V.refresh(Cx));
			}
		})
		.detach();

	}

	fn access_denied_state(&self, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Granting = self.granting;
		let Button = div()
			.id("grant-access")
			.mt_2()
			.h(px(28.))
			.px_3()
			.flex()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.text_sm()
			.when(!Granting, |D| D.cursor_pointer().bg(P.accent).text_color(P.accent_text).hover(|S| S.opacity(0.9)))
			.when(Granting, |D| D.text_color(P.text_secondary).border_1().border_color(P.border))
			.child(if Granting { t!("Windows'un izin penceresi bekleniyor…") } else { t!("Erişimi aç") })
			.on_click(Cx.listener(|This, _, _, Cx| {
				Cx.stop_propagation();
				This.grant_access(Cx);
			}));
		v_flex()
			.flex_1()
			.size_full()
			.items_center()
			.justify_center()
			.gap_2()
			.child(Icon::new(L::TriangleAlert).size(px(40.)).text_color(P.text_tertiary))
			.child(div().text_color(P.text_secondary).child(t!("Erişim reddedildi")))
			.child(
				div()
					.max_w(px(360.))
					.text_xs()
					.text_center()
					.text_color(P.text_tertiary)
					.child(t!("Bu klasörü açma izniniz yok. Devam ederseniz Windows yönetici izni ister ve hesabınız bu klasörü kalıcı olarak okuyabilir.")),
			)
			.child(Button)
			.into_any_element()

	}

	fn grant_access(&mut self, Cx: &mut Context<Self>) {

		if self.granting {
			return;
		}
		let Some(Dir) = self.location().path().map(Path::to_path_buf).filter(|D| fw_win::grant_access::offered_for(D)) else { return };
		self.granting = true;
		Cx.notify();
		Cx.spawn(async move |This, Cx| {
			let Outcome = Cx.background_spawn(async move { fw_win::grant_access::grant_read(&Dir) }).await;
			let _ = This.update(Cx, |V, Cx| {
				V.granting = false;
				match Outcome {
					fw_win::grant_access::Outcome::Done => V.refresh(Cx),
					fw_win::grant_access::Outcome::Declined => Cx.notify(),
					fw_win::grant_access::Outcome::Failed => V.show_error(t!("Bu klasöre erişim verilemedi").to_string(), Cx),
				}
			});
		})
		.detach();

	}

	pub(crate) fn show_error(&mut self, Text: String, Cx: &mut Context<Self>) {

		self.error = Some(Text);
		Cx.notify();

	}

	pub fn refresh(&mut self, Cx: &mut Context<Self>) {

		crate::image_cache::refresh_folder_icons();
		if let Some(P) = self.location().path() {
			fw_win::thumbs::refresh_pictures_of(P);
		}
		if self.shell_merge_applies() {
			self.shell_merge_soon(Cx);
			return;
		}
		self.photo_aspects.clear();
		self.images.update(Cx, |_, Cx| Cx.notify());
		self.invalidate_columns();
		if let Some(P) = self.location().path() {
			fw_win::foldersize::shared_cache().invalidate(P);
			fw_win::everything::forget(P);
		}
		Cx.emit(FolderEvent::Refreshed);
		if matches!(self.location(), Location::Home) {
			self.places.update(Cx, |P, Cx| P.refresh(Cx));
		}
		if let (Location::RecycleBin, Some(Rv)) = (self.location(), self.recycle.clone()) {
			Rv.update(Cx, |r, Cx| r.reload(Cx));
		}
		if let (Location::DiskUsage(_), Some(Dv)) = (self.location(), self.disk_usage.clone()) {
			Dv.update(Cx, |D, Cx| D.rescan(Cx));
		}
		let Measured: Vec<PathBuf> = self.folder_sizes.keys().cloned().collect();
		if refresh_keeps_place(self.location(), self.loading, self.error.is_some()) {
			self.folder_sizes.clear();
			self.size_queue.clear();
			for (B, _) in self.size_batches.drain(..) {
				B.cancel();
			}
			self.refresh_git(Cx);
			self.refresh_overlays(Cx);
			self.sync_refresh(Cx);
			self.load_inner(true, Cx);
		} else {
			self.load(Cx);
		}
		for P in Measured {
			self.folder_size(P, Cx);
		}

	}

	fn refresh_git_soon(&mut self, Cx: &mut Context<Self>) {

		const GAP: std::time::Duration = std::time::Duration::from_secs(2);
		if self.git_soon.is_some() {
			return;
		}
		let Wait = self.git_last.map_or(std::time::Duration::ZERO, |t| GAP.saturating_sub(t.elapsed()));
		if Wait.is_zero() {
			self.refresh_git(Cx);
			return;
		}
		self.git_soon = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Wait).await;
			let _ = This.update(Cx, |V, Cx| {
				V.git_soon = None;
				if V.git.is_some() {
					V.refresh_git(Cx);
				}
			});
		}));

	}

	fn refresh_git(&mut self, Cx: &mut Context<Self>) {

		self.git_last = Some(Instant::now());
		let Some(Dir) = self.location().path().map(|P| P.to_path_buf()).filter(|_| !self.is_search() && Cx.global::<crate::settings::Settings>().git_integration) else {
			self.git = None;
			return;
		};
		let Commits = self.commit_cols_on(Cx);
		let D = Dir.clone();
		let Work = Cx.background_spawn(async move {
			let Root = fw_win::git::repo_root(&D)?;
			let Status = match RunningScan::join(&Root) {
				Ok(Scan) => Scan.finish(fw_win::git::status(&Root).ok().map(Arc::new)),
				Err(Wait) => Wait.await.ok().flatten(),
			};
			Some((Status?, Root))
		});
		self._git_task = Some(Cx.spawn(async move |This, Cx| {
			let Got = Work.await;
			let Ok(Some(Log)) = This.update(Cx, |V, Cx| {
				let (St, Root) = Got.map_or((None, None), |(S, r)| (Some(S), Some(r)));
				V.git = St.clone();
				Cx.notify();
				let (St, Root) = (St?, Root?);
				Commits.then(|| {
					Cx.background_spawn(async move {
						let Names: Vec<String> = std::fs::read_dir(&Dir)
							.map(|Rd| {
								Rd.flatten()
									.map(|E| E.file_name().to_string_lossy().into_owned())
									.filter(|n| n != ".git")
									.filter(|n| {
										!matches!(
											fw_win::git::state_for_child(&St, &Dir, n),
											Some(fw_win::git::FileState::Untracked | fw_win::git::FileState::Ignored)
										)
									})
									.collect()
							})
							.unwrap_or_default();
						Arc::new(fw_win::git::last_commits_of_children(&Root, &Dir, &Names, 5_000))
					})
				})
			}) else {
				return;
			};
			let Log = Log.await;
			let _ = This.update(Cx, |V, Cx| {
				V.git_commits = Some(Log);
				Cx.notify();
			});
		}));

	}

	fn refresh_overlays(&mut self, Cx: &mut Context<Self>) {

		self.overlay_cancel.store(true, Ordering::Relaxed);
		self.overlay_cancel = Arc::new(AtomicBool::new(false));
		self._overlay_task = None;
		self.overlay_asked.clear();
		self.overlay_want.clear();
		self.overlay_dir = self.location().path().map(|P| P.to_path_buf()).filter(|D| {
			let S = D.to_string_lossy();
			let Plain = (S.len() >= 2 && S.as_bytes()[1] == b':') || (S.starts_with(r"\\") && !S.starts_with(r"\\?\"));
			Plain && !self.is_search() && !crate::nav_touch::may_hold_archive(D)
		}).filter(|_| Cx.global::<crate::settings::Settings>().show_overlays);
		if self.overlay_dir.is_none() {
			self.overlays = None;
		}
		Cx.notify();

	}

	fn ask_overlays(&mut self, Cx: &mut Context<Self>) {

		if self._overlay_task.is_some() {
			return;
		}
		self._overlay_task = Some(Cx.spawn(async move |This, Cx| {
			loop {
				let Ok(Some((Dir, Names, Cancel))) = This.update(Cx, |V, _| {
					let Names = std::mem::take(&mut V.overlay_want);
					if Names.is_empty() {
						return None;
					}
					Some((V.overlay_dir.clone()?, Names, V.overlay_cancel.clone()))
				}) else {
					break;
				};
				let Asked = Names.clone();
				let Strings: Vec<String> = Names.iter().map(|n| n.to_string()).collect();
				let Stop = Cancel.clone();
				let Got = Cx.background_spawn(async move { fw_win::overlays::indexes(&Dir, Strings, Stop) }).await;
				if Cancel.load(Ordering::Relaxed) {
					return;
				}
				let _ = This.update(Cx, |V, Cx| {
					let mut Map: std::collections::HashMap<Arc<str>, i32> = V.overlays.as_deref().cloned().unwrap_or_default();
					for n in &Asked {
						Map.remove(n);
					}
					let Found: std::collections::HashMap<&str, i32> = Got.iter().map(|(n, I)| (n.as_str(), *I)).collect();
					for n in &Asked {
						if let Some(I) = Found.get(&**n) {
							Map.insert(n.clone(), *I);
						}
					}
					if V.overlays.as_ref().is_none_or(|O| **O != Map) {
						V.overlays = Some(Arc::new(Map));
						Cx.notify();
					}
				});
			}
			let _ = This.update(Cx, |V, _| V._overlay_task = None);
		}));

	}

	fn refresh_overlays_soon(&mut self, Cx: &mut Context<Self>) {

		if self.overlay_soon.is_some() {
			return;
		}
		self.overlay_soon = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
			let _ = This.update(Cx, |V, Cx| {
				V.overlay_soon = None;
				V.refresh_overlays(Cx);
			});
		}));

	}

	fn overlay_of(&mut self, Ei: u32, Size: Pixels, Cx: &mut Context<Self>) -> Option<Arc<gpui::RenderImage>> {

		if !Cx.global::<crate::settings::Settings>().show_overlays {
			return None;
		}
		self.overlay_dir.as_ref()?;
		if self.parent_of(Ei)? != self.location().path()? {
			return None;
		}
		let E = self.entries.get(Ei as usize)?;
		if !E.link && !self.overlay_asked.contains(&E.name) {
			let Name = E.name.clone();
			self.overlay_asked.insert(Name.clone());
			self.overlay_want.push(Name);
			self.ask_overlays(Cx);
		}
		let Index = *self.overlays.as_ref()?.get(&*self.entries.get(Ei as usize)?.name)?;
		let Device = ((f32::from(overlay_box(Size)) * 2.0) as u32).max(32);
		self.images.update(Cx, |c, Cx| c.overlay(Index, Device, Cx))

	}

	fn commit_cols_on(&self, Cx: &App) -> bool {

		let c = self.col_prefs(Cx);
		c.git_message || c.git_author || c.git_date || c.git_hash

	}

	fn load(&mut self, Cx: &mut Context<Self>) {

		if this_pc_to_home(Cx.global::<crate::settings::Settings>().this_pc_opens_home, self.location()) {
			self.history.replace_current(Location::Home);
		}
		if let Location::Tag(Id) = self.location()
			&& Cx.global::<crate::tags::Tags>().0.def(*Id).is_none()
		{
			self.history.replace_current(Location::Home);
		}
		if !downloads_kept(self.location()) {
			self.downloads = None;
		}
		self.load_serial += 1;
		self.parent_focus = false;
		self.typeahead.0.clear();
		crate::hover_tip::dismiss(Cx);
		if self.location().cloud_address().is_none() {
			crate::folder_history::record(self.location());
		}
		if matches!(self.location(), Location::Home) {
			self.places.update(Cx, |P, Cx| P.ensure_recent(Cx));
		}
		self.apply_folder_layout(Cx);
		let Back = self.fold_back.take();
		if Cx.global::<crate::settings::Settings>().remember_folded_groups {
			self.collapsed = match own_layout_key(self.location()) {
				Some(P) => crate::layouts::folds(&P, self.group.index(), Cx),
				None => HashSet::new(),
			};
		} else if let Some((path, Group, Folded)) = Back
			&& self.location().path() == Some(path.as_path())
			&& self.group == Group
		{
			self.collapsed = Folded;
		}
		self.images.update(Cx, |c, _| c.cancel_pending());
		self.git = None;
		self.git_commits = None;
		self.refresh_git(Cx);
		self.overlay_cancel.store(true, Ordering::Relaxed);
		self.overlays = None;
		self._overlay_task = None;
		self.overlay_dir = None;
		self.overlay_asked.clear();
		self.overlay_want.clear();
		self.overlay_soon = None;
		self.sync_forget();
		self.renaming = None;
		self.tag_paths.clear();
		self._rename_sub = None;
		self.multi = None;
		self.renamed = None;
		self.load_inner(false, Cx);
		self.start_watch(Cx);
		self.warm_labels(Cx);

	}

	fn warm_labels(&self, Cx: &mut Context<Self>) {

		let (Location::Path(path) | Location::Search { root: path, .. }) = self.location() else { return };
		if fw_core::hyperdrive::is_cloud(path) { return }
		let Paths = crate::nav_touch::label_paths(path);
		if Paths.iter().all(|P| fw_win::localized::is_known(P)) {
			return;
		}
		Cx.spawn(async move |This, Cx| {
			let Found = Cx.background_spawn(async move { fw_win::localized::warm(Paths) }).await;
			if Found > 0 {
				let _ = This.update(Cx, |_, Cx| Cx.notify());
			}
		})
		.detach();

	}

	pub fn soft_reload(&mut self, Cx: &mut Context<Self>) {

		if self.loading || self.location().path().is_none() || self.is_search() {
			return;
		}
		if let Some(Dir) = self.location().path().map(Path::to_path_buf) {
			self.forget_column(&Dir);
		}
		if self.git.is_some() {
			self.refresh_git_soon(Cx);
		}
		self.load_inner(true, Cx);

	}

	pub(crate) fn reread_touched(&mut self, Touched: &fw_core::touched::Touched, Cx: &mut Context<Self>) {

		if self.is_search() {
			self.drop_gone_results(Touched, Cx);
			return;
		}
		let Stale: Vec<PathBuf> = self.folder_sizes.keys().filter(|D| Touched.inside(D)).cloned().collect();
		if !Stale.is_empty() {
			for D in Stale {
				self.folder_sizes.remove(&D);
				fw_win::foldersize::shared_cache().invalidate(&D);
				self.folder_size(D, Cx);
			}
			Cx.notify();
		}
		let Columns = self.column_cache.len();
		self.column_cache.retain(|Dir, _| Touched.changed(Dir).is_none());
		if self.column_cache.len() != Columns {
			Cx.notify();
		}
		let Some(path) = self.location().path() else { return };
		let Some(Remote) = Touched.changed(path) else { return };
		if !Remote && self._watch.is_some() {
			return;
		}
		if !self.loading {
			self.reread(Cx);
			return;
		}
		let Serial = self.load_serial;
		Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
				let Over = This.update(Cx, |V, Cx| {
					let Over = V.load_serial != Serial || !V.loading;
					if V.load_serial == Serial && !V.loading {
						V.reread(Cx);
					}
					Over
				});
				if Over.unwrap_or(true) {
					break;
				}
			}
		})
		.detach();

	}

	fn reread(&mut self, Cx: &mut Context<Self>) {
		if reread_is_hard(self.location(), self.error.is_some()) { self.load(Cx) } else { self.soft_reload(Cx) }
	}

	fn drop_gone_results(&mut self, Touched: &fw_core::touched::Touched, Cx: &mut Context<Self>) {

		let Maybe: Vec<(Arc<std::path::Path>, Arc<str>)> = self
			.entries
			.iter()
			.zip(&self.parents)
			.filter(|(_, Dir)| Touched.changed(Dir).is_some())
			.map(|(E, Dir)| (Dir.clone(), E.name.clone()))
			.collect();
		if Maybe.is_empty() {
			return;
		}
		let Generation = self.generation;
		Cx.spawn(async move |This, Cx| {
			let Gone: HashSet<(Arc<std::path::Path>, Arc<str>)> = Cx
				.background_executor()
				.spawn(async move { Maybe.into_iter().filter(|(Dir, Name)| std::fs::symlink_metadata(Dir.join(&**Name)).is_err()).collect() })
				.await;
			if Gone.is_empty() {
				return;
			}
			let _ = This.update(Cx, |V, Cx| {
				if V.generation != Generation || V.parents.len() != V.entries.len() {
					return;
				}
				let mut Entries = Vec::with_capacity(V.entries.len());
				let mut Parents = Vec::with_capacity(V.parents.len());
				for (E, Dir) in V.entries.iter().zip(&V.parents) {
					if !Gone.contains(&(Dir.clone(), E.name.clone())) {
						Entries.push(E.clone());
						Parents.push(Dir.clone());
					}
				}
				if Entries.len() == V.entries.len() {
					return;
				}
				V.parents = Parents;
				V.swap_in(Entries, None, None, None, Cx);
			});
		})
		.detach();

	}

	pub(crate) fn reread_archive(&mut self, Archive: &Path, Cx: &mut Context<Self>) {

		let Some(Dir) = self.location().path().map(Path::to_path_buf) else { return };
		if !crate::archive_view::holds(Archive, &Dir) {
			return;
		}
		let Columns = self.column_cache.len();
		self.column_cache.retain(|D, _| !crate::archive_view::holds(Archive, D));
		if self.column_cache.len() != Columns {
			Cx.notify();
		}
		if !self.loading {
			self.soft_reload(Cx);
			return;
		}
		let Serial = self.load_serial;
		Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(Duration::from_millis(200)).await;
				let Over = This.update(Cx, |V, Cx| {
					let Over = V.load_serial != Serial || !V.loading;
					if V.load_serial == Serial && !V.loading {
						V.soft_reload(Cx);
					}
					Over
				});
				if Over.unwrap_or(true) {
					break;
				}
			}
		})
		.detach();

	}

	fn start_watch(&mut self, Cx: &mut Context<Self>) {

		self._watch = None;
		self._watch_task = None;
		if self.is_search() {
			return;
		}
		let Some(path) = self.location().path().map(|P| P.to_path_buf()) else { return };
		if fw_win::ftp::is_remote(&path) {
			return;
		}
		let (Tx, mut Rx) = mpsc::unbounded::<Option<Vec<(String, Option<Entry>)>>>();
		let Patchable = !crate::nav_touch::may_hold_archive(&path);
		let Setup = Cx.background_spawn(async move {
			if let Some((Dir, Archive)) = crate::archive_view::watch_plan(&path) {
				let Watched = fw_win::watch::watch_dir_changes(&Dir, std::time::Duration::from_millis(150), move |Ch| {
					let Changed = Ch.rescan || Ch.names.iter().any(|n| crate::archive_view::is_change_of(&Archive, n));
					if Changed && !crate::archive_view::is_writing(&Archive) {
						crate::archive_view::forget(&Archive);
						let _ = Tx.unbounded_send(None);
					}
				});
				return Watched.map_err(|E| watch_failed(&Dir, &E)).ok();
			}
			let Dir = path.clone();
			fw_win::watch::watch_dir_changes(&path, std::time::Duration::from_millis(150), move |Ch| {
				let Patch = (Patchable && !Ch.rescan && !Ch.names.is_empty())
					.then(|| Ch.names.into_iter().map(|n| fw_win::stat_entry(&Dir, &n).map(|E| (n, E))).collect::<Result<Vec<_>, _>>().ok())
					.flatten();
				let _ = Tx.unbounded_send(Patch);
			})
			.map_err(|E| watch_failed(&path, &E))
			.ok()
		});
		self.watch_gen += 1;
		let Generation = self.watch_gen;
		self._watch_task = Some(Cx.spawn(async move |This, Cx| {
			let Some(w) = Setup.await else { return };
			let Keep = This
				.update(Cx, |V, _| {
					if V.watch_gen == Generation {
						V._watch = Some(w);
						true
					} else {
						false
					}
				})
				.unwrap_or(false);
			if !Keep {
				return;
			}
			while let Some(Patch) = Rx.next().await {
				let r = This.update(Cx, |V, Cx| match Patch {
					Some(P) if !V.loading && V.soft_pending.is_none() && !V.is_search() => V.apply_patch(P, Cx),
					_ => V.soft_reload(Cx),
				});
				if r.is_err() {
					break;
				}
			}
		}));

	}

	pub(crate) fn selected_is_single_dir(&self) -> bool {

		if let Some(P) = self.home_target() {
			return P.is_dir();
		}
		self.selected.len() == 1 && self.selected.iter().all(|&I| self.entries.get(I as usize).is_some_and(|E| E.is_dir()))

	}

	pub(crate) fn home_target(&self) -> Option<PathBuf> {

		if !matches!(self.location(), Location::Home) || !crate::settings::home_recent_own_menu() {
			return None;
		}
		self.home_selected.clone()

	}

	fn load_inner(&mut self, Soft: bool, Cx: &mut Context<Self>) {

		#[cfg(windows)]
		{
			if self.cloud_generation.is_some() {
				self.set_renaming(None, None);
				self.pending_rename = false;
			}
			self.cloud_generation = None;
			self.cloud_unknown_sizes.clear();
			self.cloud_recovery = None;
		}
		self.cancel.store(true, Ordering::Relaxed);
		self.cancel = Arc::new(AtomicBool::new(false));
		self.generation += 1;
		self._load_task = None;
		if !Soft {
			self.hover_detail_target = None;
			self.hover_detail_serial += 1;
			self.props_reset();
			self.sel_duration_reset();
			self.sortx_reset();
			self.folder_sizes.clear();
			self.size_queue.clear();
			for (B, _) in self.size_batches.drain(..) {
				B.cancel();
			}
		}
		if Soft {
			self.soft_pending = Some(Vec::new());
			self.soft_started = Instant::now();
		} else {
			self.nav_anim = None;
			self.soft_pending = None;
			Arc::make_mut(&mut self.entries).clear();
			self.entries_gen += 1;
			self.grouped_at = 0;
			self.photo_aspects.clear();
			self.parents.clear();
			self.shell_items.clear();
			self.shell_kept.clear();
			self.shell_kept_ix.clear();
			self.shell_merge_wait = None;
			self.shell_merge_task = None;
			self.shell_title = None;
			self.shell_trail.clear();
			self.shell_address = None;
			self.search_stage = None;
			self.visible.clear();
			self.rows.clear();
			self.row_of_vi.clear();
			self.photo_layout = None;
			self.selected.clear();
			self.bump_selection();
			self.cursor = None;
			self.anchor = None;
			self.focus_walk = false;
			self.error = None;
			self.load_ms = None;
			self.back_row = None;
			self.scroll.scroll_to_item(0, ScrollStrategy::Top);
			self._slow_task = Some(Cx.spawn(async move |This, Cx| {
				Cx.background_executor().timer(SLOW_LOAD).await;
				let _ = This.update(Cx, |V, Cx| {
					if V.loading {
						Cx.notify();
					}
				});
			}));
		}

		if let Location::Library { file: File, .. } = self.location().clone() {
			self.library_save = self
				.places
				.read(Cx)
				.libraries
				.iter()
				.find(|L| L.file == File)
				.and_then(|L| L.default_save.clone().or_else(|| L.folders.first().cloned()))
				.map(|D| (File.clone(), D));
			self.loading = true;
			self.load_started = Instant::now();
			let Generation = self.generation;
			let Cancel = self.cancel.clone();
			let (Tx, mut Rx) = mpsc::unbounded::<Msg>();
			std::thread::Builder::new()
				.name("fw-library".into())
				.spawn(move || {
					let Some(Lib) = fw_win::libraries::load(&File) else {
						let _ = Tx.unbounded_send(Msg::Done(Err("Kütüphane açılamadı".into())));
						return;
					};
					if let Some(Dir) = Lib.default_save.clone().or_else(|| Lib.folders.first().cloned()) {
						let _ = Tx.unbounded_send(Msg::LibrarySave(File.clone(), Dir));
					}
					let mut Total = 0usize;
					let mut LastErr = None;
					for Dir in &Lib.folders {
						let Parent: Arc<std::path::Path> = Dir.as_path().into();
						let r = fw_win::list_dir(Dir, 512, &|| Cancel.load(Ordering::Relaxed), &mut |B| {
							let Ps = vec![Parent.clone(); B.len()];
							let _ = Tx.unbounded_send(Msg::Hits(B, Ps));
						});
						match r {
							Ok(n) => Total += n,
							Err(E) => LastErr = Some(E.to_string()),
						}
					}
					let Res = if Total == 0 { LastErr.map_or(Ok(0), Err) } else { Ok(Total) };
					let _ = Tx.unbounded_send(Msg::Done(Res));
				})
				.ok();
			self._load_task = Some(Cx.spawn(async move |This, Cx| {
				let mut Msgs = Vec::new();
				while let Some(M) = Rx.next().await {
					Msgs.push(M);
				}
				let _ = This.update(Cx, |V, Cx| V.apply(Generation, Msgs, Cx));
			}));
			Cx.notify();
			return;
		}
		if let Location::Shell { parsing: Parsing, .. } = self.location().clone() {
			self.loading = true;
			self.load_started = Instant::now();
			let Generation = self.generation;
			let Cancel = self.cancel.clone();
			let (Tx, mut Rx) = mpsc::unbounded::<Msg>();
			std::thread::Builder::new()
				.name("fw-shell-list".into())
				.spawn(move || {
					use fw_win::shellfolder as sf;
					let OwnName = sf::display_name(&Parsing);
					if let Some(n) = &OwnName {
						let _ = Tx.unbounded_send(Msg::ShellName(n.clone()));
					}
					let mut Trail = Vec::new();
					let mut At = Parsing.clone();
					let mut ThisPc = None;
					while Trail.len() < 12 && let Some(up) = sf::parent(&At) {
						if up.parsing.eq_ignore_ascii_case(sf::THIS_PC) {
							ThisPc = Some((up.name, up.parsing));
							break;
						}
						if up.fs_path.is_some() || !up.parsing.starts_with("::") {
							break;
						}
						At = up.parsing.clone();
						Trail.push((up.name, up.parsing));
					}
					Trail.reverse();
					if let Some(Own) = OwnName {
						let places: Vec<_> = ThisPc.into_iter().chain(Trail.iter().cloned()).chain([(Own, Parsing.clone())]).collect();
						if let Some(Address) = crate::shell_address::address(&places) {
							let _ = Tx.unbounded_send(Msg::ShellAddress(Address));
						}
					}
					if !Trail.is_empty() {
						let _ = Tx.unbounded_send(Msg::ShellTrail(Trail));
					}
					#[cfg(windows)]
					let SavedSearch = Location::from_saved_search_file(Path::new(&Parsing)).is_some();
					let EntriesOf = |Batch: &[sf::ShellChild]| -> Vec<Entry> {
						Batch
							.iter()
							.map(|c| {
								let Kind = if c.is_folder { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File };
								#[cfg(windows)]
								if SavedSearch
									&& let Some(path) = &c.fs_path
								{
									let Attrs = sf::file_attributes(path).unwrap_or(fw_core::entry::attrs::OFFLINE);
									let Name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_else(|| c.name.as_str().into());
									let mut E = Entry::new(&Name, Kind, c.size.unwrap_or(0), c.modified_ms.unwrap_or(0), c.created_ms.unwrap_or(0), Attrs);
									if Name != c.name {
										E.label = Some(c.name.as_str().into());
									}
									return E;
								}
								Entry::new(&c.name, Kind, c.size.unwrap_or(0), c.modified_ms.unwrap_or(0), c.created_ms.unwrap_or(0), 0)
							})
							.collect()
					};
					let KeptFile = Parsing.eq_ignore_ascii_case(sf::NETWORK).then(|| crate::settings::local_data_dir().map(|D| D.join("network-last.txt"))).flatten();
					if let Some(Kept) = KeptFile.as_ref().and_then(|F| std::fs::read_to_string(F).ok()).map(|t| sf::from_lines(&t)).filter(|K| !K.is_empty()) {
						let _ = Tx.unbounded_send(Msg::ShellKept(EntriesOf(&Kept), Kept));
					}
					if KeptFile.is_none() && let Some(Kept) = shell_merge::kept_listing(&Parsing).filter(|K| !K.is_empty()) {
						log::debug!("shell list: {} items of {Parsing} shown from the last listing while it is read again", Kept.len());
						let _ = Tx.unbounded_send(Msg::ShellKept(Kept.iter().map(shell_merge::entry_of).collect(), Kept.to_vec()));
					}
					log::debug!("shell list: reading {Parsing} (a full listing)");
					let mut Found = Vec::new();
					let r = sf::list(&Parsing, &|| Cancel.load(Ordering::Relaxed), &mut |Batch| {
						if KeptFile.is_some() {
							Found.extend(Batch.iter().cloned());
						}
						let _ = Tx.unbounded_send(Msg::Shell(EntriesOf(&Batch), Batch));
					});
					if let Some(F) = KeptFile.filter(|_| r.is_ok() && !Cancel.load(Ordering::Relaxed)) {
						let _ = std::fs::write(F, sf::to_lines(&Found));
					}
					let _ = Tx.unbounded_send(Msg::Done(r.map_err(|E| format!("{E:#}"))));
				})
				.ok();
			self._load_task = Some(Cx.spawn(async move |This, Cx| {
				while let Some(first) = Rx.next().await {
					let mut Msgs = vec![first];
					while let Ok(M) = Rx.try_recv() {
						Msgs.push(M);
					}
					if This.update(Cx, |V, Cx| V.apply(Generation, Msgs, Cx)).is_err() {
						break;
					}
				}
			}));
			Cx.notify();
			return;
		}
		if let Location::Tag(Id) = self.location().clone() {
			let Paths = Cx.global::<crate::tags::Tags>().0.paths_with(Id);
			self.tag_paths = Paths.clone();
			self.loading = true;
			self.load_started = Instant::now();
			let Generation = self.generation;
			let (Tx, mut Rx) = mpsc::unbounded::<Msg>();
			std::thread::spawn(move || {
				#[cfg(windows)]
				use std::os::windows::fs::MetadataExt;
				let mut Es = Vec::new();
				let mut Ps: Vec<Arc<std::path::Path>> = Vec::new();
				for P in Paths {
					let Ok(Lmeta) = std::fs::symlink_metadata(&P) else { continue };
					let IsLink = Lmeta.file_type().is_symlink();
					#[cfg(not(windows))]
					let M = if IsLink { std::fs::metadata(&P).unwrap_or(Lmeta) } else { Lmeta };
					#[cfg(windows)]
					let M = Lmeta;
					let Kind = if M.is_dir() { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File };
					#[cfg(windows)]
					let (Size, ModMs, CreMs, Attrs) = (
						M.file_size(),
						format::filetime_to_unix_ms(M.last_write_time()),
						format::filetime_to_unix_ms(M.creation_time()),
						M.file_attributes(),
					);
					#[cfg(not(windows))]
					let (Size, ModMs, CreMs, Attrs) = {
						let Ms = |t: std::io::Result<std::time::SystemTime>| {
							t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |D| D.as_millis() as i64)
						};
						let mut A = 0u32;
						if M.is_dir() { A |= fw_core::entry::attrs::DIRECTORY; }
						if IsLink { A |= fw_core::entry::attrs::REPARSE_POINT; }
						(if M.is_dir() { 0 } else { M.len() }, Ms(M.modified()), Ms(M.created()), A)
					};
					let (mut entry, Parent) = tagged_hit(&P, Kind, Size, ModMs, CreMs, Attrs);
					entry.link = IsLink;
					Es.push(entry);
					Ps.push(Parent);
				}
				let n = Es.len();
				let _ = Tx.unbounded_send(Msg::Hits(Es, Ps));
				let _ = Tx.unbounded_send(Msg::Done(Ok(n)));
			});
			self._load_task = Some(Cx.spawn(async move |This, Cx| {
				let mut Msgs = Vec::new();
				while let Some(M) = Rx.next().await {
					Msgs.push(M);
				}
				let _ = This.update(Cx, |V, Cx| V.apply(Generation, Msgs, Cx));
			}));
			Cx.notify();
			return;
		}
		#[cfg(windows)]
		if let Location::Path(Address) | Location::Search { root: Address, .. } = self.location()
			&& fw_core::hyperdrive::is_cloud(Address)
		{
			use crate::hyperdrive::CloudError;
			let folder = self.location().cloud_address().and_then(fw_core::hyperdrive::CloudPath::parse);
			let Rename = std::mem::take(&mut self.rename_after_load);
			let Created = if Rename { self.reselect.take() } else { None };
			let Spec = (self.filter.clone(), self.sort, self.group, self.sort_then);
			self.loading = true;
			self.load_started = Instant::now();
			let Generation = self.generation;
			let Cancel = self.cancel.clone();
			self._load_task = Some(Cx.spawn(async move |This, Cx| {
				let Result = if !crate::hyperdrive::enabled() {
					Err(Cx.background_spawn(async { crate::hyperdrive::unavailable() }).await)
				} else if let Some(folder) = folder {
					crate::hyperdrive::list(folder, Cancel.clone(), move |Entries| {
						let Count = Entries.len();
						let View = compute_view(&Entries, &Spec.0, Spec.1, Spec.3, Spec.2, None);
						vec![Msg::Batch(Entries), Msg::View(View), Msg::Done(Ok(Count))]
					}).await
				} else {
					Err(CloudError::Missing)
				};
				let _ = This.update(Cx, |V, Cx| {
					if Cancel.load(Ordering::Relaxed) || V.generation != Generation {
						return;
					}
					let Msgs = match Result {
						Ok((Service, Msgs, Unknown)) => {
							V.cloud_unknown_sizes = Unknown;
							V.cloud_generation = Some(Service);
							if let Some(Name) = Created {
								V.expect_new_item_listed(Name, true);
							}
							Msgs
						}
						Err(Error) => {
							V.cloud_recovery = Some(Error.recovery());
							vec![Msg::Done(Err(Error.message().to_string()))]
						}
					};
					V.apply(Generation, Msgs, Cx);
					if V.rename_after_load { V.clear_reselect(); }
				});
			}));
			Cx.notify();
			return;
		}
		let path = match self.location() {
			Location::Search { root: Root, .. } => Root.clone(),
			L => match L.path() {
				Some(P) => P.to_path_buf(),
				None => {
					self.loading = false;
					self.commit_nav_anim();
					Cx.notify();
					return;
				}
			},
		};
		if !Soft {
			self.loading = true;
			self.load_started = Instant::now();
		}
		let Generation = self.generation;
		let Cancel = self.cancel.clone();
		let (Tx, mut Rx) = mpsc::unbounded::<Msg>();
		if fw_win::ftp::is_ftp(&path) {
			let Url = path.to_string_lossy().into_owned();
			std::thread::Builder::new()
				.name("fw-ftp".into())
				.spawn(move || {
					let r = fw_win::ftp::list_or_ask(&Url).map(|Es| {
						let n = Es.len();
						let _ = Tx.unbounded_send(Msg::Batch(Es));
						n
					});
					let _ = Tx.unbounded_send(Msg::Done(r.map_err(|E| E.to_string())));
				})
				.ok();
		} else if fw_win::sftp::is_sftp(&path) {
			let Url = path.to_string_lossy().into_owned();
			std::thread::Builder::new()
				.name("fw-sftp-list".into())
				.spawn(move || {
					let r = fw_win::sftp::list(&Url).map(|Es| {
						let n = Es.len();
						let _ = Tx.unbounded_send(Msg::Batch(Es));
						n
					});
					let _ = Tx.unbounded_send(Msg::Done(r.map_err(|E| E.to_string())));
				})
				.ok();
		} else if let Some(Server) = fw_win::network::server_root(&path) {
			std::thread::Builder::new()
				.name("fw-shares".into())
				.spawn(move || {
					let r = fw_win::network::shares(&Server).map(|List| {
						let Es: Vec<Entry> = List
							.iter()
							.map(|S| Entry::new(&S.name, if S.printer { fw_core::EntryKind::File } else { fw_core::EntryKind::Dir }, 0, 0, 0, if S.printer { 0 } else { 0x10 }))
							.collect();
						let n = Es.len();
						let _ = Tx.unbounded_send(Msg::Batch(Es));
						n
					});
					let _ = Tx.unbounded_send(Msg::Done(r.map_err(|E| E.to_string())));
				})
				.ok();
		} else if let Location::Search { root: Root, query: Query } = self.location().clone() {
			let IncludeHidden = self.filter.show_hidden;
			let UseIndex = Cx.global::<crate::settings::Settings>().search_index;
			let MaxResults = Cx.global::<crate::settings::Settings>().search_max_results.max(1);
			let TagPaths: Option<Vec<PathBuf>> = {
				let Lower = fw_core::entry::fold_case(&Query);
				Lower.strip_prefix("tag:").or_else(|| Lower.strip_prefix("etiket:")).map(|Expr| {
					let Store = &Cx.global::<crate::tags::Tags>().0;
					let With = |Name: &str| -> Vec<PathBuf> {
						Store
							.defs
							.iter()
							.filter(|D| fw_core::entry::fold_case(&D.name) == Name || fw_core::entry::fold_case(&crate::i18n::td(&D.name)) == Name)
							.flat_map(|D| Store.paths_with(D.id))
							.filter(|P| P.starts_with(&Root))
							.collect()
					};
					let All = || -> Vec<PathBuf> { Store.defs.iter().flat_map(|D| Store.paths_with(D.id)).filter(|P| P.starts_with(&Root)).collect() };
					crate::tags::eval_query(&crate::tags::parse_query(Expr), &With, &All)
				})
			};
			std::thread::Builder::new()
				.name("fw-search".into())
				.spawn(move || {
					if let Some(Paths) = TagPaths {
						let mut Es = Vec::new();
						let mut Ps: Vec<Arc<std::path::Path>> = Vec::new();
						for P in Paths {
							#[cfg(windows)]
							use std::os::windows::fs::MetadataExt;
							let Ok(M) = std::fs::metadata(&P) else { continue };
							let Ms = |t: std::io::Result<std::time::SystemTime>| {
								t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |D| D.as_millis() as i64)
							};
							let Kind = if M.is_dir() { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File };
							#[cfg(windows)]
							let Attrs = M.file_attributes();
							#[cfg(not(windows))]
							let Attrs = 0u32;
							let (entry, Parent) = tagged_hit(&P, Kind, if M.is_dir() { 0 } else { M.len() }, Ms(M.modified()), Ms(M.created()), Attrs);
							Es.push(entry);
							Ps.push(Parent);
						}
						let n = Es.len();
						let _ = Tx.unbounded_send(Msg::Hits(Es, Ps));
						let _ = Tx.unbounded_send(Msg::Done(Ok(n)));
						return;
					}
					if let Some((Archive, Inner)) = crate::archive_view::split(&Root) {
						let (Archive, Inner) = crate::archive_view::resolved(Archive, Inner);
						let Matcher = fw_win::search::Matcher::new(&crate::search_kinds::expand(&Query));
						let r = crate::archive_view::search_inside(&Archive, &Inner, &Root, &|n| Matcher.is_match(n), MaxResults).map(|Hits| {
							let n = Hits.len();
							let (Es, Ps): (Vec<_>, Vec<Arc<std::path::Path>>) = Hits.into_iter().map(|(E, P)| (E, P.into())).unzip();
							let _ = Tx.unbounded_send(Msg::Hits(Es, Ps));
							n
						});
						let _ = Tx.unbounded_send(Msg::Done(r.map_err(|E| format!("{E:#}"))));
						return;
					}
					let Glob = Query.contains(['*', '?']);
					let Own = crate::search_kinds::expand(&Query);
					let mut Seen: Option<std::collections::HashSet<String>> = None;
					let mut Found = 0usize;
					let TIndex = std::time::Instant::now();
					let _ = Tx.unbounded_send(Msg::Stage(SearchStage::Index));
					if Root.as_os_str().is_empty() {
						let mut Paths = Vec::new();
						for (Drive, State, _, _) in fw_win::indexer::status() {
							if State == fw_win::indexer::State::Ready
								&& let Some(Found) = fw_win::indexer::search(&Own, &Drive, IncludeHidden, MaxResults.saturating_sub(Paths.len()))
							{
								Paths.extend(Found);
							}
						}
						let n = send_index_hits(&Paths, &Tx, &Cancel);
						log::info!("search: \"{Query}\" on every indexed drive: {n} hits in {:?}", TIndex.elapsed());
						let _ = Tx.unbounded_send(Msg::Done(Ok(n)));
						return;
					}
					let mut WindowsSilent = false;
					if let Some(Paths) = fw_win::indexer::search(&Own, &Root, IncludeHidden, MaxResults) {
						let LookedUp = TIndex.elapsed();
						Found = send_index_hits(&Paths, &Tx, &Cancel);
						log::info!("search: the index answered \"{Query}\" in {} with {} hits ({LookedUp:?} to find, {:?} with details)", Root.display(), Found, TIndex.elapsed());
						Seen = Some(Paths.iter().map(|P| P.to_string_lossy().to_lowercase()).collect());
					}
					let Indexed = UseIndex && !Glob && {
						let r = Root.clone();
						within(Duration::from_secs(3), move || fw_win::wsearch::is_indexed(&r)).unwrap_or_else(|| {
							log::warn!("search: Windows Search did not say in 3 s whether {} is indexed; walking instead", Root.display());
							false
						})
					};
					if Indexed {
						let _ = Tx.unbounded_send(Msg::Stage(SearchStage::Windows));
						let Tx2 = Tx.clone();
						let Seen2 = Seen.clone();
						let (Root2, Query2, Cancel2) = (Root.clone(), Query.clone(), Cancel.clone());
						let GivenUp = Arc::new(AtomicBool::new(false));
						let GivenUp2 = GivenUp.clone();
						let Delivered = Arc::new(std::sync::atomic::AtomicUsize::new(0));
						let Delivered2 = Delivered.clone();
						let (DoneTx, DoneRx) = std::sync::mpsc::channel();
						let _ = std::thread::Builder::new().name("fw-wsearch".into()).spawn(move || {
							let Stop = || Cancel2.load(Ordering::Relaxed) || GivenUp2.load(Ordering::Relaxed);
							let r = fw_win::wsearch::search(&Root2, &Query2, MaxResults, &Stop, &mut |Hits| {
								Delivered2.fetch_add(Hits.len().max(1), Ordering::Relaxed);
								let mut Es = Vec::with_capacity(Hits.len());
								let mut Ps = Vec::with_capacity(Hits.len());
								for H in Hits {
									if !IncludeHidden && H.entry.is_hidden() {
										continue;
									}
									if Seen2.as_ref().is_some_and(|S| S.contains(&H.path.to_string_lossy().to_lowercase())) {
										continue;
									}
									let Parent: Arc<std::path::Path> = H.path.parent().unwrap_or(&H.path).into();
									Ps.push(Parent);
									Es.push(H.entry);
								}
								let _ = Tx2.unbounded_send(Msg::Hits(Es, Ps));
							});
							let _ = DoneTx.send(r.map(|n| n as usize).map_err(|E| format!("{E:#}")));
						});
						let Started = std::time::Instant::now();
						let r = loop {
							match DoneRx.recv_timeout(Duration::from_millis(250)) {
								Ok(r) => break Some(r),
								Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Some(Err("the Windows Search thread ended".into())),
								Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
							}
							if Cancel.load(Ordering::Relaxed) {
								return;
							}
							if Delivered.load(Ordering::Relaxed) == 0 && Started.elapsed() >= WSEARCH_SILENCE {
								GivenUp.store(true, Ordering::Relaxed);
								let _ = Tx.unbounded_send(Msg::Stage(SearchStage::WindowsSilent));
								WindowsSilent = true;
								log::warn!("search: Windows Search gave nothing for \"{Query}\" in {} s; walking instead", WSEARCH_SILENCE.as_secs());
								break None;
							}
						};
						match r {
							Some(Ok(n)) => {
								let _ = Tx.unbounded_send(Msg::Done(Ok(n + Found)));
								return;
							}
							Some(Err(E)) if Seen.is_none() => log::warn!("index search failed, walking instead: {E}"),
							Some(Err(E)) => log::warn!("Windows Search failed: {E}"),
							None => {}
						}
					}
					if Seen.is_some() {
						let _ = Tx.unbounded_send(Msg::Done(Ok(Found)));
						return;
					}
					if !WindowsSilent {
						let _ = Tx.unbounded_send(Msg::Stage(SearchStage::Walk));
					}
					let q = fw_win::search::SearchQuery { root: Root, pattern: Own, include_hidden: IncludeHidden, max_results: MaxResults };
					let Tx2 = Tx.clone();
					let r = fw_win::search::search(&q, &|| Cancel.load(Ordering::Relaxed), &mut |Hits| {
						let mut Es = Vec::with_capacity(Hits.len());
						let mut Ps = Vec::with_capacity(Hits.len());
						for H in Hits {
							let Parent: Arc<std::path::Path> = H.path.parent().unwrap_or(&H.path).into();
							Ps.push(Parent);
							Es.push(H.entry);
						}
						let _ = Tx2.unbounded_send(Msg::Hits(Es, Ps));
					});
					let _ = Tx.unbounded_send(Msg::Done(r.map(|S| S.hits as usize).map_err(|E| E.to_string())));
				})
				.ok();
		} else {
		let Spec = (self.filter.clone(), self.sort, self.group, self.sort_then);
		let Ahead = if Soft { None } else { crate::launch_prefetch::take(&path) };
		std::thread::Builder::new()
			.name("fw-list".into())
			.spawn(move || {
				let Tx2 = Tx.clone();
				let mut All: Vec<Entry> = Vec::new();
				let mut Deferred = false;
				let r = match crate::archive_view::split(&path) {
					Some((Archive, Inner)) => match crate::archive_view::password_gate(&Archive) {
						Some(Wrong) => Err(format!("{}{}{}", crate::archive_view::PASSWORD_MARK, Wrong as u8, Archive.display())),
						None => {
							let (Archive, Inner) = crate::archive_view::resolved(Archive, Inner);
							match crate::archive_view::password_gate(&Archive) {
								Some(Wrong) => Err(format!("{}{}{}", crate::archive_view::PASSWORD_MARK, Wrong as u8, Archive.display())),
								None => crate::archive_view::list_inside(&Archive, &Inner)
									.map(|Es| {
										let n = Es.len();
										All.extend(Es.iter().cloned());
										let _ = Tx2.unbounded_send(Msg::Batch(Es));
										n
									})
									.map_err(|E| match crate::archive_view::password_problem(&E) {
										Some(Wrong) => format!("{}{}{}", crate::archive_view::PASSWORD_MARK, Wrong as u8, Archive.display()),
										None => format!("{E:#}"),
									}),
							}
						}
					},
					None => match Ahead {
						Some((Rx, AheadCancel)) => crate::launch_prefetch::relay(Rx, AheadCancel, &|| Cancel.load(Ordering::Relaxed), &mut |B| {
							All.extend(B.iter().cloned());
							let _ = Tx2.unbounded_send(Msg::Batch(B));
						}),
						None => fw_win::list_dir(&path, 512, &|| Cancel.load(Ordering::Relaxed), &mut |B| {
							if Soft {
								Deferred = true;
								All.extend(B);
							} else {
								All.extend(B.iter().cloned());
								let _ = Tx2.unbounded_send(Msg::Batch(B));
							}
						})
						.map_err(|E| E.to_string()),
					},
				};
				let r = match r {
					Err(E)
						if !Soft && !Cancel.load(Ordering::Relaxed) && fw_win::network::sign_in_wanted(&path, &E) && fw_win::localized::is_network(&path) =>
					{
						match fw_win::network::sign_in_place(&path) {
							Some(Place) if fw_win::network::sign_in(&Place) => fw_win::list_dir(&path, 512, &|| Cancel.load(Ordering::Relaxed), &mut |B| {
								All.extend(B.iter().cloned());
								let _ = Tx2.unbounded_send(Msg::Batch(B));
							})
							.map_err(|E| E.to_string()),
							_ => Err(E),
						}
					}
					r => r,
				};
				let View = (r.is_ok() && !Cancel.load(Ordering::Relaxed) && !Spec.1.key.needs_ranks())
					.then(|| compute_view(&All, &Spec.0, Spec.1, Spec.3, Spec.2, None));
				if Deferred {
					let _ = Tx.unbounded_send(Msg::Batch(All));
				}
				if let Some(View) = View {
					let _ = Tx.unbounded_send(Msg::View(View));
				}
				let _ = Tx.unbounded_send(Msg::Done(r.map_err(|E| E.to_string())));
			})
			.ok();
		}

		self._load_task = Some(Cx.spawn(async move |This, Cx| {
			while let Some(first) = Rx.next().await {
				let mut Msgs = vec![first];
				while let Ok(M) = Rx.try_recv() {
					Msgs.push(M);
				}
				let Alive = This.update(Cx, |V, Cx| V.apply(Generation, Msgs, Cx)).is_ok();
				if !Alive {
					break;
				}
			}
		}));
		Cx.notify();

	}

	fn apply(&mut self, Generation: u64, Msgs: Vec<Msg>, Cx: &mut Context<Self>) {

		if Generation != self.generation {
			return;
		}
		if self.soft_pending.is_some() {
			self.apply_soft(Msgs, Cx);
			return;
		}
		let mut Done = false;
		let mut View = None;
		for M in Msgs {
			match M {
				Msg::View(V) => View = Some(V),
				Msg::Batch(B) => {
					Arc::make_mut(&mut self.entries).extend(B);
					self.entries_gen += 1;
				}
				Msg::Hits(Es, Ps) => {
					Arc::make_mut(&mut self.entries).extend(Es);
					self.entries_gen += 1;
					self.parents.extend(Ps);
				}
				Msg::Shell(Es, Items) => {
					let Entries = Arc::make_mut(&mut self.entries);
					for (E, item) in Es.into_iter().zip(Items) {
						if self.shell_kept.remove(&item.parsing) {
							if let Some(&I) = self.shell_kept_ix.get(&item.parsing)
								&& self.shell_items.get(I).is_some_and(|Old| *Old != item)
								&& I < Entries.len()
							{
								Entries[I] = E;
								self.shell_items[I] = item;
							}
							continue;
						}
						Entries.push(E);
						self.shell_items.push(item);
					}
					self.entries_gen += 1;
				}
				Msg::ShellKept(Es, Items) => {
					self.shell_kept.extend(Items.iter().map(|c| c.parsing.clone()));
					let At = self.shell_items.len();
					self.shell_kept_ix.extend(Items.iter().enumerate().map(|(I, c)| (c.parsing.clone(), At + I)));
					Arc::make_mut(&mut self.entries).extend(Es);
					self.entries_gen += 1;
					self.shell_items.extend(Items);
				}
				Msg::ShellName(n) => self.shell_title = Some(n),
				Msg::ShellTrail(t) => self.shell_trail = t,
				Msg::ShellAddress(A) => self.shell_address = Some(A),
				Msg::Stage(S) => self.search_stage = Some(S),
				Msg::LibrarySave(File, Dir) => self.library_save = Some((File, Dir)),
				Msg::Done(r) => {
					Done = true;
					self.loading = false;
					self.read_windows_tags(Cx);
					if r.is_ok() && !self.shell_kept.is_empty() && !self.cancel.load(Ordering::Relaxed) {
						let Gone = std::mem::take(&mut self.shell_kept);
						let Keep: Vec<bool> = self.shell_items.iter().map(|c| !Gone.contains(&c.parsing)).collect();
						let mut K = Keep.iter();
						self.shell_items.retain(|_| *K.next().unwrap_or(&true));
						let mut K = Keep.iter();
						Arc::make_mut(&mut self.entries).retain(|_| *K.next().unwrap_or(&true));
						self.entries_gen += 1;
					}
					self.shell_kept_ix.clear();
					if r.is_ok() && !self.cancel.load(Ordering::Relaxed) && let Location::Shell { parsing: Parsing, .. } = self.location() {
						shell_merge::remember_listing(Parsing, &self.shell_items);
					}
					self.measure_all_for_size_sort(Cx);
					self.search_stage = None;
					self.apply_adaptive();
					self.load_ms = Some(self.load_started.elapsed().as_millis());
					if trace_live() {
						log::info!("live: listed {} entries in {} ms", self.entries.len(), self.load_started.elapsed().as_millis());
					}
					if let Err(E) = r {
						if self.location().cloud_address().is_some() {
							self.error = Some(E);
						} else if let Some(Rest) = E.strip_prefix(crate::archive_view::PASSWORD_MARK) {
							let Wrong = Rest.starts_with('1');
							let Archive = PathBuf::from(&Rest[1..]);
							self.error = Some(t!("Bu arşiv parola ile korunuyor").to_string());
							Cx.emit(FolderEvent::NeedPassword(Archive, Wrong));
						} else if let Some(q) = fw_win::sftp::Question::decode(&E) {
							self.error = Some(t!("SFTP server is waiting for an answer").to_string());
							Cx.emit(FolderEvent::SftpQuestion(q));
						} else if let Some(q) = self.location().path().and_then(|P| fw_win::ftp::Question::decode(&E, &P.to_string_lossy())) {
							self.error = Some(t!("FTP server is waiting for an answer").to_string());
							Cx.emit(FolderEvent::FtpQuestion(q));
						} else if E != "İptal edildi" {
							let NoMedia = fw_win::ListError::is_no_media_text(&E);
							self.error = Some(E);
							if !NoMedia {
								self.offer_bitlocker_unlock(Cx);
							}
						}
					}
				}
			}
		}
		if Done && self.try_install_view(View) {
		} else if Done || self.entries.len() <= 20_000 {
			self.rebuild_visible();
		} else if self.group != GroupBy::None {
			if self.entries.len() >= self.grouped_at * 2 {
				self.grouped_at = self.entries.len();
				self.rebuild_visible();
			}
		} else {
			let Start = self.visible.len() as u32;
			self.visible.extend(Start..self.entries.len() as u32);
		}
		if Done {
			self.resort_for_sizes(Cx);
			self.refresh_overlays(Cx);
			self.sync_refresh(Cx);
			self.apply_reselect(Cx);
			self.sortx_ensure(Cx);
			self.restore_layout_properties(Cx);
		}
		if self.pending_nav_anim.is_some() && (Done || !self.visible.is_empty()) {
			self.commit_nav_anim();
		}
		Cx.notify();

	}

	fn apply_reselect(&mut self, Cx: &mut Context<Self>) {

		if self.bg_menu_after_load.as_ref().is_some_and(|(D, _)| *self.location() == Location::Path(D.clone()))
			&& let Some((_, H)) = self.bg_menu_after_load.take()
		{
			self.selected.clear();
			self.bump_selection();
			let Me = Cx.entity().downgrade();
			Cx.defer(move |Cx| {
				let _ = H.update(Cx, |_, Window, Cx| Me.update(Cx, |V, Cx| V.show_context_menu(true, Window, Cx)));
			});
		}
		if let Some((Names, Until)) = self.reselect_many.take() {
			let Want: HashSet<&str> = Names.iter().map(String::as_str).collect();
			let Found: Vec<usize> = self.visible.iter().enumerate().filter(|&(_, &I)| Want.contains(&*self.entries[I as usize].name)).map(|(Vi, _)| Vi).collect();
			if !Found.is_empty() {
				self.selected.clear();
				for &Vi in &Found {
					self.selected.insert(self.visible[Vi]);
				}
				self.bump_selection();
				self.cursor = Found.first().copied();
				self.anchor = Found.first().copied();
				self.focus_walk = false;
				let Line = self.scroll_line(Found[0]);
				self.scroll.scroll_to_item(Line, ScrollStrategy::Center);
				Cx.notify();
			}
			if Found.len() < Want.len() && Instant::now() < Until {
				self.reselect_many = Some((Names, Until));
			}
		}
		if let Some((Old, _)) = &self.renamed
			&& !self.entries.iter().any(|E| *E.name == **Old)
		{
			self.renamed = None;
		}
		if std::mem::take(&mut self.reselect_renamed)
			&& let Some(Name) = self.reselect.as_deref()
			&& (self.renaming.is_some() || (!self.selected.is_empty() && !self.selected.iter().any(|&I| self.entries.get(I as usize).is_some_and(|E| &*E.name == Name))))
		{
			self.reselect = None;
		}
		if let Some(Name) = self.reselect.take() {
			let Drive = self.location().is_this_pc() && Path::new(&Name).is_absolute();
			if let Some(Vi) = self.visible.iter().position(|&I| {
				if Drive {
					self.shell_items.get(I as usize).and_then(|item| item.fs_path.as_deref()) == Some(Path::new(&Name))
				} else {
					&*self.entries[I as usize].name == Name
				}
			}) {
				self.select_only(Vi);
				let Place = self.place_row.take().filter(|(n, _)| *n == Name && self.view_mode == ViewMode::Details && !self.grouped());
				if let Some((_, FromTop)) = Place {
					self.col_carry = None;
					self.center_reselect = false;
					self.back_row = Some(Name.clone());
					self.scroll.0.borrow_mut().deferred_scroll_to_item = None;
					self.put_row_at(self.visible[Vi], FromTop);
				} else {
					if let Some(Y) = self.col_carry.take() {
						let Base = self.scroll.0.borrow().base_handle.clone();
						let mut O = Base.offset();
						O.y = Y;
						Base.set_offset(O);
					}
					let Strategy = if std::mem::take(&mut self.center_reselect) { ScrollStrategy::Center } else { ScrollStrategy::Nearest };
					if self.view_mode == ViewMode::Grid && matches!(self.grid_style, GridStyle::Tiles | GridStyle::Cards) {
						self.grid_cols = self.grid_cols_now();
					}
					let Line = self.scroll_line(Vi);
					self.scroll.scroll_to_item(Line, Strategy);
					if self.view_mode == ViewMode::Grid && self.grid_style == GridStyle::List {
						self.list_reveal = Some(Name.clone());
					}
				}
				if std::mem::take(&mut self.rename_after_load) {
					self.pending_rename = true;
				}
				if let Some(H) = self.menu_after_load.take() {
					let Me = Cx.entity().downgrade();
					Cx.defer(move |Cx| {
						let _ = H.update(Cx, |_, Window, Cx| Me.update(Cx, |V, Cx| V.show_context_menu(false, Window, Cx)));
					});
				}
			} else if self.rename_after_load {
				self.reselect = Some(Name);
			} else {
				self.center_reselect = false;
			}
		} else if !self.visible.is_empty()
			&& let Some((Dir, Y)) = self.place_back.take()
			&& self.location().path() == Some(Dir.as_path())
		{
			let row = self
				.place_row
				.take()
				.filter(|_| self.view_mode == ViewMode::Details && !self.grouped())
				.and_then(|(Name, At)| self.visible.iter().copied().find(|&Ei| *self.entries[Ei as usize].name == *Name).map(|Ei| (Ei, At)));
			if let Some((Ei, At)) = row {
				self.back_row = Some(self.entries[Ei as usize].name.to_string());
				self.scroll.0.borrow_mut().deferred_scroll_to_item = None;
				self.put_row_at(Ei, At);
			} else {
				self.scroll.0.borrow_mut().deferred_scroll_to_item = None;
				let Base = self.scroll.0.borrow().base_handle.clone();
				let mut O = Base.offset();
				O.y = Y;
				Base.set_offset(O);
			}
		}
		if let Some(File) = self.open_after_load.take() {
			let Name = File.file_name().map(|n| n.to_string_lossy().into_owned());
			if self.location().path() == File.parent() && let Some(Name) = Name {
				match self.visible.iter().position(|&I| *self.entries[I as usize].name == *Name) {
					Some(Vi) => {
						self.select_only(Vi);
						let Line = self.scroll_line(Vi);
						self.scroll.scroll_to_item(Line, ScrollStrategy::Center);
						let Ei = self.visible[Vi];
						self.open_entry(Ei, Cx);
					}
					None => open_in_background(File, Cx),
				}
			}
		}
		if self.view_mode == ViewMode::Columns && self.cursor.is_none() && self.reselect.is_none() && !self.loading {
			let Skip = self.col_no_autoselect.take().is_some_and(|D| self.location().path() == Some(D.as_path()));
			if !Skip && !self.visible.is_empty() {
				self.select_only(0);
			}
		}
		let _ = Cx;

	}

	fn apply_soft(&mut self, Msgs: Vec<Msg>, Cx: &mut Context<Self>) {

		let mut Done = false;
		let mut View = None;
		for M in Msgs {
			match M {
				Msg::View(V) => View = Some(V),
				Msg::Batch(B) => {
					if let Some(P) = self.soft_pending.as_mut() {
						if P.is_empty() { *P = B; } else { P.extend(B); }
					}
				}
				Msg::Hits(..) | Msg::Shell(..) | Msg::ShellKept(..) | Msg::ShellName(_) | Msg::ShellTrail(_) | Msg::ShellAddress(_) | Msg::Stage(_) | Msg::LibrarySave(..) => {}
				Msg::Done(Err(_)) if self.location().path().is_some_and(|P| fw_win::ftp::is_remote(P)) => {
					self.load(Cx);
					return;
				}
				Msg::Done(Err(E)) if E.contains("bulunamadı") => {
					self.soft_pending = None;
					if let Some(Parent) = self.location().parent() {
						self.navigate(Parent, Cx);
					}
					return;
				}
				Msg::Done(_) => Done = true,
			}
		}
		if !Done {
			return;
		}
		let Some(NewEntries) = self.soft_pending.take() else { return };
		self.swap_in(NewEntries, View, None, None, Cx);

	}

	fn apply_patch(&mut self, Found: Vec<(String, Option<Entry>)>, Cx: &mut Context<Self>) {

		if self.git.is_some() {
			self.refresh_git_soon(Cx);
		}
		let OldRanks = self.sortx_fresh_ranks();
		let OldN = self.entries.len();
		let EntryPatch { fresh: Fresh, remap: Remap, kept: Kept, gone_ranks: GoneRanks, overwritten: Overwritten } = patch_entries(&self.entries, Found, OldRanks.as_deref().map(|r| r.as_slice()));
		#[cfg(not(windows))]
		let _ = Overwritten;
		#[cfg(windows)]
		if !Overwritten.is_empty() && let Some(Dir) = self.location().path() {
			fw_win::thumbs::refresh_named_pictures(Dir, &Overwritten);
		}
		let Sorted = match &self.sorted_cache {
			Some((Sort, Generation, S)) if *Sort == self.sort && *Generation == self.entries_gen && S.len() == OldN && !Sort.key.needs_ranks() => {
				let mut V: Vec<u32> = S.iter().filter_map(|&I| Some(Remap[I as usize]).filter(|&J| J != u32::MAX)).collect();
				for J in Kept..Fresh.len() {
					let Pos = V.partition_point(|&X| self.sort.compare_then(&self.sort_then, &Fresh[X as usize], &Fresh[J]) == std::cmp::Ordering::Less);
					V.insert(Pos, J as u32);
				}
				Some(V)
			}
			Some((Sort, Generation, S)) if *Sort == self.sort && *Generation == self.entries_gen && S.len() == OldN && Sort.key.needs_ranks() => {
				OldRanks.as_ref().map(|r| {
					fw_core::sortkeys::patch_ranked(&self.sort, &Fresh, Kept, S, &Remap, r, |E| {
						GoneRanks.get(folded(&E.name, &mut String::new())).copied().unwrap_or(fw_core::sortkeys::NO_RANK)
					})
				})
			}
			_ => None,
		};
		self.soft_started = Instant::now();
		self.swap_in(Fresh, None, Sorted, Some((&Remap, Kept)), Cx);

	}

	fn swap_in(&mut self, NewEntries: Vec<Entry>, View: Option<View>, Sorted: Option<Vec<u32>>, Patched: Option<(&[u32], usize)>, Cx: &mut Context<Self>) {

		let (WasSelected, Applying) = (self.selected.len(), Instant::now());
		let OldSelected: Vec<u32> = if Patched.is_some() { self.selected.iter().copied().collect() } else { Vec::new() };
		let SelectedNames: HashSet<Arc<str>> =
			self.selected.iter().map(|&I| self.entries[I as usize].name.clone()).collect();
		let OldCursor = self.cursor;
		let OldAnchor = self.anchor;
		let CursorName = self.cursor.and_then(|c| self.visible.get(c)).map(|&I| self.entries[I as usize].name.clone());
		let AnchorName = self.anchor.and_then(|A| self.visible.get(A)).map(|&I| self.entries[I as usize].name.clone());
		let RenamingName = self.renaming.as_ref().map(|(I, _)| self.entries[*I as usize].name.clone());
		self.props_before_swap();
		if Sorted.is_none() {
			self.sortx_before_swap();
		}
		self.entries = Arc::new(NewEntries);
		self.entries_gen += 1;
		if let Some(Dir) = self.location().path().map(Path::to_path_buf) {
			self.forget_column(&Dir);
		}
		self.refresh_overlays_soon(Cx);
		self.sync_refresh_soon(Cx);
		if let Some(S) = Sorted {
			self.sorted_cache = Some((self.sort, self.entries_gen, Arc::new(S)));
		}
		if !self.try_install_view(View) {
			self.rebuild_visible();
		}
		self.resort_for_sizes(Cx);
		self.selected = match Patched {
			Some((Remap, Kept)) => OldSelected
				.iter()
				.filter_map(|&I| Remap.get(I as usize).copied().filter(|&J| J != u32::MAX))
				.chain((Kept..self.entries.len()).filter(|&J| SelectedNames.contains(&self.entries[J].name)).map(|J| J as u32))
				.collect(),
			None => self
				.entries
				.iter()
				.enumerate()
				.filter(|(_, E)| SelectedNames.contains(&E.name))
				.map(|(I, _)| I as u32)
				.collect(),
		};
		self.bump_selection();
		self.focus_walk = false;
		self.cursor = restored_place(CursorName.as_deref(), OldCursor, &self.entries, &self.visible);
		self.anchor = restored_place(AnchorName.as_deref(), OldAnchor, &self.entries, &self.visible);
		if trace_live() {
			log::info!(
				"live: update of {} entries, relisted in {} ms, applied in {} ms; selected {} of {}, cursor {:?}",
				self.entries.len(),
				self.soft_started.elapsed().as_millis(),
				Applying.elapsed().as_millis(),
				self.selected.len(),
				WasSelected,
				self.cursor
			);
		}
		if let Some(n) = RenamingName {
			match self.entries.iter().position(|E| E.name == n) {
				Some(I) => {
					if let Some(r) = self.renaming.as_mut() {
						r.0 = I as u32
					}
				}
				None => {
					self.renaming = None;
					self._rename_sub = None;
				}
			}
		}
		self.rebind_multi_after_swap();
		self.apply_reselect(Cx);
		self.props_entries_changed(Cx);
		self.sortx_ensure(Cx);
		Cx.notify();

	}

	fn rebuild_after_sort(&mut self, Cx: &mut Context<Self>) {

		let Cached = matches!(&self.sorted_cache, Some((Sort, generation, s)) if *Sort == self.sort && *generation == self.entries_gen && s.len() == self.entries.len());
		if !sort_click_off_thread(self.loading, self.entries.len(), self.group, self.sort) || Cached {
			self.rebuild_visible();
			return;
		}
		self.view_job += 1;
		let (Job, EntriesGen) = (self.view_job, self.entries_gen);
		let (Entries, Filter, Sort, Then, Group) = (self.entries.clone(), self.filter.clone(), self.sort, self.sort_then, self.group);
		self.view_task = Some(Cx.spawn(async move |This, Cx| {
			let View = Cx.background_spawn(async move { compute_view(&Entries, &Filter, Sort, Then, Group, None) }).await;
			let _ = This.update(Cx, |V, Cx| {
				if V.view_job != Job {
					return;
				}
				let Same = V.entries_gen == EntriesGen || !sort_reads_size(Sort, Then, Group);
				if !(Same && V.try_install_view(Some(View))) {
					V.rebuild_visible();
				}
				Cx.notify();
			});
		}));

	}

	fn rebuild_visible(&mut self) {

		let View = {
			let tags = self.tag_snap.clone();
			let Win = self.win_tags.clone();
			let Group = self.group;
			let Key = |I: u32| -> (u32, String) {
				match Group {
					GroupBy::Tag => self
						.path_of(I)
						.and_then(|P| tags.get(&P).cloned().or_else(|| Win.get(&P).map(|t| (u32::MAX - 1, t.clone()))))
						.unwrap_or((u32::MAX, "Etiketsiz".into())),
					GroupBy::Property => self.props_group_key(I),
					_ => (
						0,
						self.parent_of(I)
							.map(|P| P.to_string_lossy().into_owned())
							.unwrap_or_else(|| self.shell_title.clone().unwrap_or_else(|| self.location().title())),
					),
				}
			};
			let Extra: Extra = if Group.needs_extra() { Some(&Key) } else { None };
			let View = match &self.sorted_cache {
				Some((Sort, Generation, Sorted)) if *Sort == self.sort && *Generation == self.entries_gen && Sorted.len() == self.entries.len() => {
					view_from_sorted(&self.entries, Sorted.clone(), &self.filter, self.sort, self.sort_then, self.group, Extra)
				}
				_ => {
					let Ranks = self.sortx_ranks();
					compute_view_ranked(&self.entries, &self.filter, self.sort, self.sort_then, self.group, Extra, Ranks.as_deref().map(|r| r.as_slice()))
				}
			};
			match self.filter.picks.tagged_paths() {
				Some(Paths) => {
					let Tagged = |I: u32| self.entries[I as usize].is_dir() || self.path_of(I).is_some_and(|P| Paths.contains(&fw_core::navtree::norm(&P)));
					view_of_kept(&self.entries, View.sorted, Some(&Tagged), &self.filter, self.sort, self.sort_then, self.group, Extra)
				}
				None => View,
			}
		};
		self.install_view(View);

	}

	fn read_windows_tags(&mut self, Cx: &mut Context<Self>) {

		const SYSTEM: u32 = 0x4;
		if self.group != GroupBy::Tag {
			return;
		}
		let Dirs: Vec<PathBuf> = (0..self.entries.len() as u32)
			.filter(|&I| self.entries[I as usize].is_dir() && self.entries[I as usize].attrs & (0x1u32 | SYSTEM) != 0)
			.filter_map(|I| self.path_of(I))
			.take(5_000)
			.collect();
		if Dirs.is_empty() {
			if !self.win_tags.is_empty() {
				self.win_tags = Default::default();
			}
			return;
		}
		let Task = Cx.background_spawn(async move {
			Dirs.into_iter()
				.filter_map(|D| {
					let Bytes = std::fs::read(D.join("desktop.ini")).ok()?;
					let first = fw_core::wintags::folder_tags(&fw_core::wintags::ini_text(&Bytes)).into_iter().next()?;
					Some((D, first))
				})
				.collect::<std::collections::HashMap<_, _>>()
		});
		Cx.spawn(async move |This, Cx| {
			let Found = Task.await;
			let _ = This.update(Cx, |V, Cx| {
				if V.group == GroupBy::Tag && *V.win_tags != Found {
					V.win_tags = Arc::new(Found);
					V.rebuild_visible();
					Cx.notify();
				}
			});
		})
		.detach();

	}

	fn refresh_tag_snap(&mut self, Cx: &App) {

		let Store = &Cx.global::<crate::tags::Tags>().0;
		let mut Map = std::collections::HashMap::new();
		for (Order, D) in Store.defs.iter().enumerate() {
			for P in Store.paths_with(D.id) {
				Map.entry(P).or_insert((Order as u32, D.name.clone()));
			}
		}
		self.tag_snap = Arc::new(Map);

	}

	fn part_frac(&self, Ei: u32) -> Option<f32> {

		let Name = &self.entries.get(Ei as usize)?.name;
		if !is_hyperdownload_part(Name) {
			return None;
		}
		let F = crate::hyperdownload::part_progress(&self.path_of(Ei)?)?;
		self.parts_shown.set(true);
		Some(F)

	}

	pub fn has_groups(&self) -> bool {
		matches!(self.view_mode, ViewMode::Details | ViewMode::Grid) && self.rows.iter().any(|r| matches!(r, Row::Header(..)))
	}

	pub fn all_groups_folded(&self) -> bool {

		let mut Headers = self.rows.iter().filter_map(|r| if let Row::Header(Label, _) = r { Some(Label) } else { None }).peekable();
		Headers.peek().is_some() && Headers.all(|L| self.collapsed.contains(L.as_ref()))

	}

	pub fn toggle_all_groups(&mut self, Cx: &mut Context<Self>) {

		if !self.has_groups() {
			return;
		}
		if self.all_groups_folded() {
			self.collapsed.clear();
		} else {
			let Labels: Vec<String> = self.rows.iter().filter_map(|r| if let Row::Header(Label, _) = r { Some(Label.to_string()) } else { None }).collect();
			self.collapsed.extend(Labels);
		}
		self.keep_folds(Cx);
		self.rebuild_visible();
		Cx.notify();

	}

	fn keep_folds(&self, Cx: &mut Context<Self>) {

		if !Cx.global::<crate::settings::Settings>().remember_folded_groups || matches!(self.group, GroupBy::None | GroupBy::Property) {
			return;
		}
		if let Some(P) = own_layout_key(self.location()) {
			crate::layouts::set_folds(&P, self.group.index(), &self.collapsed, Cx);
		}

	}

	fn select_group(&mut self, Label: &str, Cx: &mut Context<Self>) {

		if self.collapsed.remove(Label) {
			self.keep_folds(Cx);
			self.rebuild_visible();
		}
		if let Some((first, last)) = group_span(&self.rows, Label) {
			self.cursor = Some(select_between(&mut self.selected, &self.visible, first, last));
			self.bump_selection();
			self.anchor = Some(first);
			self.focus_walk = false;
		}
		Cx.notify();

	}

	fn group_arrow(&self, Label: &SharedString, Cx: &mut Context<Self>) -> Stateful<Div> {

		let Folded = self.collapsed.contains(Label.as_ref());
		let Key = Label.clone();
		div().id("fold-group")
			.on_click(Cx.listener(move |This, _, _, Cx| {
				Cx.stop_propagation();
				This.toggle_group(Key.as_ref(), Cx);
			}))
			.child(Icon::new(if Folded { L::ChevronRight } else { L::ChevronDown }).size(icon::XS))

	}

	fn toggle_group(&mut self, Label: &str, Cx: &mut Context<Self>) {

		if !self.collapsed.remove(Label) {
			self.collapsed.insert(Label.to_string());
		}
		self.keep_folds(Cx);
		self.rebuild_visible();
		Cx.notify();

	}

	fn try_install_view(&mut self, View: Option<View>) -> bool {
		match View {
			Some(V)
				if V.len == self.entries.len()
					&& V.spec == (self.filter.clone(), self.sort, self.group, self.sort_then)
					&& !self.group.needs_extra()
					&& self.filter.picks.tagged_paths().is_none() =>
			{
				self.install_view(V);
				true
			}
			_ => false,
		}
	}

	fn install_view(&mut self, View: View) {

		let CursorAt = self.cursor.map(|c| (c, self.visible.get(c).copied()));
		let AnchorAt = self.anchor.map(|A| (A, self.visible.get(A).copied()));
		self.sorted_cache = Some((View.spec.1, self.entries_gen, View.sorted));
		self.view_job += 1;
		self.view_task = None;
		self.view_gen += 1;
		self.rows = View.rows;
		self.row_of_vi = View.row_of_vi;
		self.visible = View.visible;
		if !self.collapsed.is_empty() && !self.rows.is_empty() && matches!(self.view_mode, ViewMode::Details | ViewMode::Grid) {
			let (mut Rows, mut RowOfVi, mut Visible) = (Vec::with_capacity(self.rows.len()), Vec::new(), Vec::new());
			let mut Hide = false;
			for r in std::mem::take(&mut self.rows) {
				match r {
					Row::Header(Label, n) => {
						Hide = self.collapsed.contains(Label.as_ref());
						Rows.push(Row::Header(Label, n));
					}
					Row::Item(Vi) if !Hide => {
						RowOfVi.push(Rows.len());
						Rows.push(Row::Item(Visible.len()));
						Visible.push(self.visible[Vi]);
					}
					Row::Item(_) => {}
				}
			}
			(self.rows, self.row_of_vi, self.visible) = (Rows, RowOfVi, Visible);
		}
		retain_visible_selection(&mut self.selected, &self.visible);
		self.bump_selection();
		self.cursor = remapped_place(CursorAt, &self.visible);
		self.anchor = remapped_place(AnchorAt, &self.visible);
		if self.cursor.is_none() {
			self.focus_walk = false;
		}

	}

	pub fn set_group(&mut self, G: GroupBy, Cx: &mut Context<Self>) {

		self.props_drop_group();
		self.group = G;
		if self.photos() {
			self.photo_group_off = G == GroupBy::None;
			if G != GroupBy::None {
				self.photo_group = false;
			}
		}
		self.collapsed.clear();
		if G == GroupBy::Tag {
			self.refresh_tag_snap(Cx);
			self.read_windows_tags(Cx);
		}
		self.rebuild_visible();
		self.remember_layout(Cx);
		Cx.notify();

	}

	fn layout_now(&self) -> crate::layouts::FolderLayout {

		let PropertySort = self.props.stored_sort();
		crate::layouts::FolderLayout {
			view: match self.view_mode {
				ViewMode::Details => 0,
				ViewMode::Grid => match self.grid_style {
					GridStyle::Tiles => 1,
					GridStyle::Cards => 3,
					GridStyle::List => 4,
					GridStyle::Photos => 5,
				},
				ViewMode::Columns => 2,
			},
			sort: self.sort.key,
			desc: PropertySort.as_ref().map_or(self.sort.dir, |(_, Dir)| *Dir) == SortDir::Desc,
			dirs_first: self.sort.dirs_first,
			files_first: self.sort.files_first,
			row_size: self.row_size,
			grid_size: self.grid_size,
			group: self.group.index(),
			then: self.sort_then,
			sort_property: PropertySort.map(|(Name, _)| Name).or_else(|| self.pending_layout_properties.as_ref().and_then(|(Sort, _)| Sort.clone())),
			group_property: self.props.stored_group().or_else(|| self.pending_layout_properties.as_ref().and_then(|(_, Group)| Group.clone())),
			photo_group_off: self.photo_group_off,
			pinned: false,
		}

	}

	pub fn can_pin_folder_layout(&self, Cx: &App) -> bool {
		Cx.global::<crate::settings::Settings>().sync_layout && own_layout_key(self.location()).is_some()
	}

	pub fn is_folder_layout_pinned(&self, Cx: &mut App) -> bool {
		own_layout_key(self.location()).is_some_and(|P| crate::layouts::is_pinned(&P, Cx))
	}

	pub fn toggle_pin_folder_layout(&mut self, Cx: &mut Context<Self>) {

		let Some(P) = own_layout_key(self.location()) else { return };
		if crate::layouts::is_pinned(&P, Cx) {
			if let Some(mut L) = crate::layouts::get(&P, Cx) {
				L.pinned = false;
				crate::layouts::set(&P, L, Cx);
			}
			self.using_pinned_layout = false;
			self.own_cols = None;
			let S = Cx.global::<crate::settings::Settings>().clone();
			let Shared = crate::layouts::get(std::path::Path::new("<all folders>"), Cx).unwrap_or_else(|| default_shared_layout(&S));
			self.apply_layout_values(Shared, false, Cx);
			self.restore_layout_properties(Cx);
			self.sortx_ensure(Cx);
			if !self.sortx_must_wait() {
				self.rebuild_after_sort(Cx);
			}
		} else {
			let mut L = self.layout_now();
			L.pinned = true;
			crate::layouts::set(&P, L, Cx);
			self.using_pinned_layout = true;
		}
		Cx.notify();

	}

	pub fn make_layout_default(&mut self, Cx: &mut Context<Self>) {

		use crate::settings::DefaultView;
		let L = self.layout_now();
		let Group = GroupBy::ALL[GroupBy::from_index(L.group).index() as usize].1.to_string();
		crate::settings::update(Cx, move |S| {
			S.default_view = match L.view {
				1 => DefaultView::Grid,
				3 => DefaultView::Cards,
				4 => DefaultView::List,
				2 => DefaultView::Columns,
				_ => DefaultView::Details,
			};
			if !L.sort.is_extra() {
				S.default_sort = L.sort;
				S.default_sort_desc = L.desc;
				S.default_sort_then = L.then.to_list();
			}
			let Turned = S.folders_follow_sort && L.desc;
			(S.folders_first, S.files_first) = if Turned { (L.files_first, L.dirs_first) } else { (L.dirs_first, L.files_first) };
			S.default_group = Group;
		});

	}

	pub fn make_folder_default(&mut self, Cx: &mut Context<Self>) {

		let Some(P) = own_layout_key(self.location()) else { return };
		let Columns = if self.own_cols.is_some() { self.own_cols.clone() } else { crate::layouts::columns(&P, Cx) };
		crate::layouts::set_default(&P, crate::layouts::FolderDefault { layout: self.layout_now(), columns: Columns }, Cx);

	}

	pub fn remove_folder_default(&mut self, Cx: &mut Context<Self>) {

		let Some(P) = own_layout_key(self.location()) else { return };
		crate::layouts::remove_default(&P, Cx);

	}

	fn default_sizes_changed(&mut self, Before: (u8, u8), Now: (u8, u8), Cx: &mut Context<Self>) {

		let (row, Grid) = (Now.0.min(ROW_SIZES.len() as u8 - 1), Now.1.min(GRID_SIZES.len() as u8 - 1));
		if Cx.global::<crate::settings::Settings>().sync_layout {
			if !self.using_pinned_layout {
				if Before.0 != Now.0 {
					self.row_size = row;
				}
				if Before.1 != Now.1 {
					self.grid_size = Grid;
				}
			}
			let Key = std::path::Path::new("<all folders>");
			let mut Shared = crate::layouts::get(Key, Cx).unwrap_or_else(|| self.layout_now());
			let Sizes = shared_sizes_after((Shared.row_size, Shared.grid_size), Before, (row, Grid));
			if Sizes != (Shared.row_size, Shared.grid_size) {
				(Shared.row_size, Shared.grid_size) = Sizes;
				crate::layouts::set(Key, Shared, Cx);
			}
			return;
		}
		let Some(P) = own_layout_key(self.location()) else { return };
		if crate::layouts::get(&P, Cx).is_some() {
			return;
		}
		self.row_size = row;
		self.grid_size = Grid;

	}

	fn folder_order_changed(&mut self, Cx: &mut Context<Self>) {

		let S = Cx.global::<crate::settings::Settings>();
		let (up, down) = (folder_order(S, false), folder_order(S, true));
		crate::layouts::set_order_everywhere(up, down, Cx);
		let Order = if self.sort.dir == SortDir::Desc { down } else { up };
		let Spec = SortSpec { dirs_first: Order.0, files_first: Order.1, ..self.sort };
		if Spec == self.sort {
			return;
		}
		if self.props_sort_spec_changed(Spec, Cx) {
			return;
		}
		self.sort = Spec;
		self.sortx_ensure(Cx);
		if !self.sortx_must_wait() {
			self.rebuild_after_sort(Cx);
		}

	}

	fn folder_mixing_changed(&mut self, Cx: &mut Context<Self>) {

		self.sorted_cache = None;
		self.invalidate_columns();
		if !self.props_sort_again(Cx) {
			self.rebuild_after_sort(Cx);
		}
		Cx.notify();

	}

	fn remember_layout(&mut self, Cx: &mut Context<Self>) {

		self.adaptive_pending = false;
		self.pending_layout_properties = None;
		if Cx.global::<crate::settings::Settings>().sync_layout {
			if let Some(P) = own_layout_key(self.location()).filter(|P| crate::layouts::is_pinned(P, Cx)) {
				let mut L = self.layout_now();
				L.pinned = true;
				crate::layouts::set(&P, L, Cx);
				return;
			}
			let L = self.layout_now();
			crate::layouts::set(std::path::Path::new("<all folders>"), L, Cx);
			return;
		}
		match self.location().clone() {
			Location::Path(P) => {
				let mut L = self.layout_now();
				L.pinned = crate::layouts::is_pinned(&P, Cx);
				crate::layouts::set(&P, L, Cx);
			}
			Location::Shell { parsing: Parsing, .. } if !Parsing.is_empty() => {
				let P = std::path::Path::new(&Parsing);
				let mut L = self.layout_now();
				L.pinned = crate::layouts::is_pinned(P, Cx);
				crate::layouts::set(P, L, Cx);
			}
			Location::Search { .. } => {
				let L = self.layout_now();
				crate::layouts::set(std::path::Path::new("<search results>"), L, Cx);
			}
			Location::Library { file: File, .. } => {
				let L = self.layout_now();
				crate::layouts::set(&File, L, Cx);
			}
			Location::Tag(Id) => {
				let L = self.layout_now();
				crate::layouts::set(&tag_layout_key(Id), L, Cx);
			}
			_ => {}
		}

	}

	fn apply_folder_layout(&mut self, Cx: &mut Context<Self>) {

		let WasColumns = self.view_mode == ViewMode::Columns;
		self.apply_folder_layout_inner(Cx);
		let Here = own_layout_key(self.location());
		let Walking = columns_walk_continues(self.layout_dir.as_deref(), Here.as_deref());
		self.layout_dir = Here;
		if WasColumns && Walking {
			self.view_mode = ViewMode::Columns;
			self.adaptive_pending = false;
		}

	}

	fn apply_folder_layout_inner(&mut self, Cx: &mut Context<Self>) {

		self.pending_layout_properties = None;
		let S = Cx.global::<crate::settings::Settings>().clone();
		let Here = own_layout_key(self.location());
		let PinnedLayout = if S.sync_layout {
			Here.as_deref().and_then(|P| crate::layouts::pinned(P, Cx))
		} else {
			None
		};
		self.own_cols = (!S.sync_layout || PinnedLayout.is_some())
			.then_some(Here)
			.flatten()
			.and_then(|P| match crate::layouts::columns(&P, Cx) {
				Some(c) => Some(c),
				None if S.sync_layout => None,
				None => crate::layouts::covering_default_columns(&P, Cx),
			})
			.map(|mut c| {
				c.follow_settings(&S.columns);
				c
			});
		let first = !std::mem::replace(&mut self.layout_seeded, true);
		if S.sync_layout {
			if let Some(L) = PinnedLayout {
				self.using_pinned_layout = true;
				self.apply_layout_values(L, false, Cx);
				return;
			}
			let LeavingPinned = std::mem::replace(&mut self.using_pinned_layout, false);
			if first || LeavingPinned {
				let L = crate::layouts::get(std::path::Path::new("<all folders>"), Cx).unwrap_or_else(|| default_shared_layout(&S));
				self.apply_layout_values(L, false, Cx);
			} else {
				self.pending_layout_properties = Some((self.props.stored_sort().map(|(Name, _)| Name), self.props.stored_group()));
			}
			return;
		}
		self.using_pinned_layout = false;
		if matches!(self.location(), Location::Search { .. }) {
			if let Some(L) = crate::layouts::get(std::path::Path::new("<search results>"), Cx) {
				self.apply_layout_values(L, false, Cx);
			}
			return;
		}
		if let Location::Tag(Id) = self.location() {
			if let Some(L) = crate::layouts::get(&tag_layout_key(*Id), Cx) {
				self.apply_layout_values(L, false, Cx);
			}
			return;
		}
		let Some(P) = own_layout_key(self.location()) else { return };
		let (L, Adaptive) = folder_layout_for(&P, &S, Cx);
		self.apply_layout_values(L, Adaptive, Cx);

	}

	fn column_sort(&self, Dir: &Path, Cx: &mut App) -> SortSpec {

		let S = Cx.global::<crate::settings::Settings>().clone();
		if S.sync_layout {
			if let Some(L) = crate::layouts::pinned(Dir, Cx) {
				return SortSpec { key: L.sort, dir: if L.desc { SortDir::Desc } else { SortDir::Asc }, dirs_first: L.dirs_first, files_first: L.files_first };
			}
			return self.sort;
		}
		let (L, _) = folder_layout_for(Dir, &S, Cx);
		SortSpec { key: L.sort, dir: if L.desc { SortDir::Desc } else { SortDir::Asc }, dirs_first: L.dirs_first, files_first: L.files_first }

	}

	fn apply_layout_values(&mut self, L: crate::layouts::FolderLayout, Adaptive: bool, Cx: &mut Context<Self>) {

		self.pending_layout_properties = Some((L.sort_property, L.group_property));
		self.view_mode = match L.view {
			1 | 3 | 4 | 5 => ViewMode::Grid,
			2 => ViewMode::Columns,
			_ => ViewMode::Details,
		};
		self.grid_style = match L.view {
			3 => GridStyle::Cards,
			4 => GridStyle::List,
			5 => GridStyle::Photos,
			_ => GridStyle::Tiles,
		};
		self.sort = SortSpec { key: L.sort, dir: if L.desc { SortDir::Desc } else { SortDir::Asc }, dirs_first: L.dirs_first, files_first: L.files_first };
		self.sort_then = if L.sort.needs_ranks() { SortThen::NONE } else { L.then };
		self.sorted_cache = None;
		self.row_size = L.row_size.min(ROW_SIZES.len() as u8 - 1);
		self.grid_size = L.grid_size.min(GRID_SIZES.len() as u8 - 1);
		self.group = GroupBy::from_index(L.group);
		self.photo_group = false;
		self.photo_group_off = L.photo_group_off;
		self.collapsed.clear();
		if self.group == GroupBy::Tag {
			self.refresh_tag_snap(Cx);
		}
		self.adaptive_pending = Adaptive;

	}

	fn restore_layout_properties(&mut self, Cx: &mut Context<Self>) {

		let Some((Sort, Group)) = self.pending_layout_properties.take() else { return };
		if let Some(Name) = Sort {
			self.props_sort_by(Arc::from(Name), Cx);
		}
		if let Some(Name) = Group {
			self.props_group_by(Arc::from(Name), Cx);
		}

	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KnownKind {
	Pictures,
	Downloads,
}

fn folder_layout_for(P: &Path, S: &crate::settings::Settings, Cx: &mut App) -> (crate::layouts::FolderLayout, bool) {
	match crate::layouts::get(P, Cx) {
			Some(L) => (L, false),
			None => match crate::layouts::covering_default(P, Cx) {
				Some((_, D)) => (D.layout, false),
				None => folder_layout_from_settings(P, S),
			},
		}
}

fn folder_layout_from_settings(P: &Path, S: &crate::settings::Settings) -> (crate::layouts::FolderLayout, bool) {
	match S.default_view {
		crate::settings::DefaultView::Adaptive if known_kind(P).is_some() => {
				let Grid = known_kind(P) != Some(KnownKind::Downloads);
				(
					crate::layouts::FolderLayout {
						view: if Grid { 1 } else { 0 },
						sort: if Grid { S.default_sort } else { fw_core::SortKey::Modified },
						desc: if Grid { S.default_sort_desc } else { true },
						dirs_first: folder_order(S, !Grid || S.default_sort_desc).0,
						files_first: folder_order(S, !Grid || S.default_sort_desc).1,
						row_size: S.default_row_size.min(ROW_SIZES.len() as u8 - 1),
						grid_size: S.default_grid_size.min(GRID_SIZES.len() as u8 - 1),
						group: if Grid { crate::settings_view::group_ix(&S.default_group) as u8 } else { 3 },
						then: if Grid { SortThen::from_list(S.default_sort, &S.default_sort_then) } else { SortThen::NONE },
						sort_property: None,
						group_property: None,
						photo_group_off: false,
						pinned: false,
					},
					false,
				)
			}
			_ => (
				default_shared_layout(S),
				S.default_view == crate::settings::DefaultView::Adaptive,
			),
		}
}

fn default_shared_layout(S: &crate::settings::Settings) -> crate::layouts::FolderLayout {
	crate::layouts::FolderLayout {
		view: match S.default_view {
			crate::settings::DefaultView::Grid => 1,
			crate::settings::DefaultView::Columns => 2,
			crate::settings::DefaultView::List => 4,
			crate::settings::DefaultView::Cards => 3,
			_ => 0,
		},
		sort: S.default_sort,
		desc: S.default_sort_desc,
		dirs_first: folder_order(S, S.default_sort_desc).0,
		files_first: folder_order(S, S.default_sort_desc).1,
		row_size: S.default_row_size.min(ROW_SIZES.len() as u8 - 1),
		grid_size: S.default_grid_size.min(GRID_SIZES.len() as u8 - 1),
		group: crate::settings_view::group_ix(&S.default_group) as u8,
		then: SortThen::from_list(S.default_sort, &S.default_sort_then),
		sort_property: None,
		group_property: None,
		photo_group_off: false,
		pinned: false,
	}
}

fn known_kind(P: &std::path::Path) -> Option<KnownKind> {

	use fw_win::known::KnownFolder;
	static PATHS: std::sync::OnceLock<Vec<(std::path::PathBuf, KnownKind)>> = std::sync::OnceLock::new();
	let Paths = PATHS.get_or_init(|| {
		[(KnownFolder::Pictures, KnownKind::Pictures), (KnownFolder::Videos, KnownKind::Pictures), (KnownFolder::Downloads, KnownKind::Downloads)]
			.into_iter()
			.filter_map(|(K, Kind)| K.path().map(|P| (P, Kind)))
			.collect()
	});
	let Lower = |q: &std::path::Path| q.to_string_lossy().to_lowercase();
	let Here = Lower(P);
	Paths.iter().find_map(|(Root, Kind)| {
		let r = Lower(Root);
		match Kind {
			KnownKind::Downloads => (Here == r).then_some(*Kind),
			KnownKind::Pictures => (Here == r || Here.starts_with(&format!("{r}\\"))).then_some(*Kind),
		}
	})

}

impl FolderView {
	fn apply_adaptive(&mut self) {

		if !self.adaptive_pending {
			return;
		}
		self.adaptive_pending = false;
		let Files: Vec<&Entry> = self.entries.iter().filter(|E| !E.is_dir()).collect();
		let Media = Files
			.iter()
			.filter(|E| matches!(icons::category(E), icons::Category::Image | icons::Category::Video))
			.count();
		if Files.len() >= 4 && Media * 2 >= Files.len() {
			self.view_mode = ViewMode::Grid;
			self.grid_style = GridStyle::Tiles;
		}

	}

	fn grouped(&self) -> bool {
		self.view_mode == ViewMode::Details && !self.rows.is_empty()
	}

	fn git_state_of(&self, Ei: u32) -> Option<fw_win::git::FileState> {

		let Git = self.git.as_ref()?;
		let E = self.entries.get(Ei as usize)?;
		fw_win::git::state_for_child(Git, self.parent_of(Ei)?, &E.name)

	}

	fn grid_grouped(&self) -> bool {
		self.view_mode == ViewMode::Grid && !self.rows.is_empty()
	}

	fn photos(&self) -> bool {
		self.view_mode == ViewMode::Grid && self.grid_style == GridStyle::Photos
	}

	fn photo_target_h(&self) -> f32 {
		(GRID_SIZES[self.grid_size as usize].0 * 1.4).round()
	}

	fn photo_layout_now(&mut self) -> std::rc::Rc<photos::Layout> {

		let Width = (f32::from(self.content_width) - 12.).max(1.);
		let Target = self.photo_target_h();
		let Key: PhotoKey = (self.view_gen, Width as i32, Target as i32, self.photo_aspect_gen);
		if let Some((K, L)) = &self.photo_layout
			&& *K == Key
		{
			return L.clone();
		}
		let Sections = photos::sections(&self.rows, self.visible.len());
		let (Entries, Visible, Aspects) = (&self.entries, &self.visible, &self.photo_aspects);
		let IsPic = |Vi: usize| {
			let E = &Entries[Visible[Vi] as usize];
			!E.is_dir() && matches!(icons::category(E), icons::Category::Image | icons::Category::Video)
		};
		let Aspect = |Vi: usize| Aspects.get(&Entries[Visible[Vi] as usize].name).copied().unwrap_or(1.);
		let L = std::rc::Rc::new(photos::layout(&Sections, self.visible.len(), IsPic, Aspect, Width.floor(), Target));
		self.photo_layout = Some((Key, L.clone()));
		L

	}

	fn note_photo_aspect(&mut self, Ei: u32, Aspect: f32) {

		let Name = self.entries[Ei as usize].name.clone();
		if self.photo_aspects.get(&Name).is_none_or(|A| (A / Aspect - 1.).abs() > 0.01) {
			self.photo_aspects.insert(Name, Aspect);
			self.photo_aspect_gen += 1;
		}

	}

	fn grid_slices(&self) -> (usize, Pixels) {

		let Rh = f32::from(self.grid_row_h());
		let M = (Rh / 30.).round().max(2.) as usize;
		(M, px(Rh / M as f32))

	}

	fn grid_units_now(&mut self) -> std::rc::Rc<(Vec<GridUnit>, Vec<usize>)> {

		let Key = (self.rows.len(), self.visible.len(), self.grid_cols.max(1), self.grid_slices().0);
		if Key != self.grid_units_for || self.grid_units.0.is_empty() {
			self.grid_units = std::rc::Rc::new(grid_units(&self.rows, Key.2, Key.3));
			self.grid_units_for = Key;
		}
		self.grid_units.clone()

	}

	fn list_tail(&mut self, Lines: usize, Line: Pixels, last: Pixels, Cx: &App) -> usize {

		let On = Cx.global::<crate::settings::Settings>().scroll_past_end;
		let View = self.scroll.0.borrow().last_item_size.filter(|_| On).map(|S| f32::from(S.item.height));
		self.tail = View.map_or(0, |View| tail_lines(Lines, f32::from(Line), f32::from(last), View));
		self.tail

	}

	fn grid_line_of(&mut self, Vi: usize) -> usize {

		if self.photos() {
			let Layout = self.photo_layout_now();
			let Some(Line) = Layout.line_of.get(Vi).and_then(|&Li| Layout.lines.get(Li)) else { return 0 };
			let Top = (-f32::from(self.scroll.0.borrow().base_handle.offset().y) / photos::UNIT).max(0.) as usize;
			return if Line.first < Top { Line.first } else { Line.first + Line.units - 1 };
		}
		if !self.grid_grouped() {
			return Vi / self.grid_cols.max(1);
		}
		let Units = self.grid_units_now();
		let first = Units.1.get(Vi).copied().unwrap_or(0);
		let (M, Unit) = self.grid_slices();
		let Top = (-f32::from(self.scroll.0.borrow().base_handle.offset().y) / f32::from(Unit)).max(0.) as usize;
		if first < Top { first } else { first + M - 1 }

	}

	fn grid_vertical(&mut self, Vi: usize, down: bool) -> usize {

		let Units = self.grid_units_now();
		let M = self.grid_slices().0;
		let Some(&first) = Units.1.get(Vi) else { return Vi };
		let GridUnit::Tiles { start: Start, .. } = Units.0[first] else { return Vi };
		let Col = Vi - Start;
		let mut u = first as isize;
		loop {
			u += if down { M as isize } else { -1 };
			match usize::try_from(u).ok().and_then(|u| Units.0.get(u)) {
				None => return Vi,
				Some(GridUnit::Header(..)) => {
					if down {
						u -= M as isize - 1;
					}
				}
				Some(GridUnit::Tiles { start: Start, len: Len, .. }) => return Start + Col.min(Len - 1),
			}
		}

	}

	fn scroll_line(&mut self, Vi: usize) -> usize {
		if self.view_mode == ViewMode::Grid { self.grid_line_of(Vi) } else { self.list_row(Vi) }
	}

	fn list_row(&self, Vi: usize) -> usize {
		if self.grouped() { self.row_of_vi.get(Vi).copied().unwrap_or(Vi) } else { Vi }
	}

	pub(crate) fn set_filter_query(&mut self, q: String, Cx: &mut Context<Self>) {

		self.set_query(q, Cx);
		self.query_by_filter = true;

	}

	pub(crate) fn set_picks(&mut self, Picks: fw_core::entry::Picks, Cx: &mut Context<Self>) {
		if self.filter.picks != Picks {
			self.filter.picks = Picks;
			self.rebuild_visible();
			Cx.notify();
		}
	}

	pub fn set_query(&mut self, q: String, Cx: &mut Context<Self>) {

		self.query_by_filter = false;
		let q = crate::search_kinds::expand(&q);
		if self.filter.query != q {
			self.filter.query = q;
			self.rebuild_visible();
			Cx.notify();
		}

	}

	pub fn live_search(&mut self, Root: PathBuf, q: String, Cx: &mut Context<Self>) {

		let Searching = matches!(self.location(), Location::Search { .. });
		let To = match q.is_empty() {
			false => Location::Search { root: Root, query: q },
			true if Searching && !Root.as_os_str().is_empty() => Location::Path(Root),
			true => return,
		};
		if *self.location() == To {
			return;
		}
		if Searching {
			self.remember_scroll();
			self.history.replace_current(To);
			self.filter.query.clear();
			self.load(Cx);
		} else {
			self.navigate(To, Cx);
		}

	}

	pub fn toggle_hidden(&mut self, Cx: &mut Context<Self>) {

		let V = !self.filter.show_hidden;
		crate::settings::update(Cx, |S| S.show_hidden = V);

	}

	pub fn set_sort_spec(&mut self, Spec: SortSpec, Cx: &mut Context<Self>) {

		let Spec = if (Spec.key, Spec.dir) == (self.sort.key, self.sort.dir) { Spec } else { folders_follow(Spec, Cx.global()) };
		if self.props_sort_spec_changed(Spec, Cx) {
			Cx.notify();
			return;
		}
		self.props_drop_sort();
		self.sort = Spec;
		self.drop_sort_then();
		self.measure_all_for_size_sort(Cx);
		self.sortx_ensure(Cx);
		if !self.sortx_must_wait() {
			self.rebuild_after_sort(Cx);
		}
		self.remember_layout(Cx);
		Cx.notify();

	}

	pub fn sort_fixed(&mut self, Key: SortKey, Dir: SortDir, Cx: &mut Context<Self>) {

		let Spec = SortSpec { key: Key, dir: Dir, ..self.sort };
		self.props_drop_sort();
		self.set_sort_spec(Spec, Cx);

	}

	fn drop_sort_then(&mut self) {
		if !self.sort_then.is_empty() {
			self.sort_then = SortThen::NONE;
			self.sorted_cache = None;
		}
	}

	pub fn set_sort(&mut self, Key: SortKey, Cx: &mut Context<Self>) {

		let Spec = if self.props.sort_active() { self.props_fixed_sort(Key) } else { self.sort.toggled(Key) };
		self.sort = folders_follow(Spec, Cx.global());
		self.drop_sort_then();
		self.props_drop_sort();
		self.measure_all_for_size_sort(Cx);
		self.sortx_ensure(Cx);
		if !self.sortx_must_wait() {
			self.rebuild_after_sort(Cx);
		}
		self.remember_layout(Cx);
		Cx.notify();

	}

	pub fn set_sort_added(&mut self, Key: SortKey, Cx: &mut Context<Self>) {

		if self.props.sort_active() || self.sort.key.needs_ranks() || Key.needs_ranks() {
			return self.set_sort(Key, Cx);
		}
		let Before = self.sort;
		(self.sort, self.sort_then) = self.sort.shift_toggled(self.sort_then, Key);
		if self.sort != Before {
			self.sort = folders_follow(self.sort, Cx.global());
		}
		self.sorted_cache = None;
		self.measure_all_for_size_sort(Cx);
		self.rebuild_after_sort(Cx);
		self.remember_layout(Cx);
		Cx.notify();

	}

	pub(crate) fn rename_step(&mut self, Forward: bool, Window: &mut Window, Cx: &mut Context<Self>) -> bool {

		let Some(Ei) = self.renaming.as_ref().map(|(I, _)| *I) else { return false };
		let Some(Vi) = self.visible.iter().position(|&I| I == Ei) else { return false };
		let Len = self.visible.len();
		let Next = (Len > 1).then(|| if Forward { (Vi + 1) % Len } else { (Vi + Len - 1) % Len });
		let NextEi = Next.map(|n| self.visible[n]);
		let Quiet = self.commit_rename_quietly(Window, Cx);
		let Some(NextEi) = NextEi.filter(|_| Quiet) else { return true };
		self.clear_reselect();
		if let Some(Nvi) = self.visible.iter().position(|&I| I == NextEi) {
			self.select_only(Nvi);
			let Line = self.scroll_line(Nvi);
			self.scroll.scroll_to_item(Line, ScrollStrategy::Nearest);
			self.begin_rename(Window, Cx);
		}
		true

	}

	fn rename_arrow(&mut self, Forward: bool, Window: &mut Window, Cx: &mut Context<Self>) -> bool {

		if !Cx.global::<crate::settings::Settings>().rename_arrows || self.multi.is_some() {
			return false;
		}
		let Some(Ei) = self.renaming.as_ref().map(|(I, _)| *I) else { return false };
		let At = self.visible.iter().position(|&I| I == Ei);
		if At.is_some_and(|Vi| arrow_has_neighbour(Vi, self.visible.len(), self.row_step(), Forward)) {
			self.rename_step(Forward, Window, Cx);
		}
		true

	}

	fn select_only(&mut self, Vi: usize) {

		self.selected.clear();
		self.focus_walk = false;
		if let Some(&Ei) = self.visible.get(Vi) {
			self.selected.insert(Ei);
			self.cursor = Some(Vi);
			self.anchor = Some(Vi);
		}
		self.bump_selection();

	}

	fn select_range(&mut self, From: usize, To: usize) {

		self.focus_walk = false;
		self.cursor = Some(select_between(&mut self.selected, &self.visible, From, To));
		self.bump_selection();

	}

	pub(crate) fn keyboard_entered(&mut self, Cx: &mut Context<Self>) {

		if matches!(self.location(), Location::RecycleBin) {
			let Rv = self.bin_view(Cx);
			Rv.update(Cx, |r, Cx| r.keyboard_entered(Cx));
			return;
		}
		if self.visible.is_empty() || self.view_mode == ViewMode::Columns {
			return;
		}
		let Vi = self.cursor.filter(|&c| c < self.visible.len()).or_else(|| self.visible.iter().position(|Ei| self.selected.contains(Ei)));
		let Vi = match Vi {
			Some(Vi) => Vi,
			None => {
				self.select_only(0);
				0
			}
		};
		self.cursor = Some(Vi);
		self.focus_walk = false;
		self.reveal_item(Vi);
		Cx.notify();

	}

	pub(crate) fn step_selection(&mut self, Forward: bool, Cx: &mut Context<Self>) {

		if self.renaming.is_none() && self.cursor_entry().is_none()
			&& let Some(row) = selected_picture_row(&self.visible, &self.selected, &self.entries)
		{
			self.cursor = Some(row);
		}
		self.move_cursor(if Forward { 1 } else { -1 }, false, Cx);

	}

	pub(crate) fn look_delete_next(&self, Shown: &std::path::Path) -> Option<Option<PathBuf>> {

		if !matches!(self.location(), Location::Path(_) | Location::Search { .. }) || self.renaming.is_some() || self.picking {
			return None;
		}
		let Ei = self.cursor_entry()?;
		let At = self.visible.iter().position(|&X| X == Ei)?;
		let path = self.path_of(Ei)?;
		if fw_win::ftp::is_remote(&path) || crate::archive_view::split_inside(&path).is_some() {
			return None;
		}
		let Rows: Vec<(Option<PathBuf>, bool)> =
			self.visible.iter().map(|&X| (self.path_of(X), self.entries[X as usize].is_dir())).collect();
		look_delete_plan(&Rows, At, Shown)

	}

	pub(crate) fn cursor_to_shown(&mut self, Shown: Option<&std::path::Path>, Cx: &mut Context<Self>) {

		let Some(Shown) = Shown else { return };
		if self.renaming.is_some() {
			return;
		}
		if let Some(Vi) = row_of_path(Shown, self.visible.iter().map(|&Ei| self.path_of(Ei))) {
			self.select_only(Vi);
			self.reveal_item(Vi);
			Cx.notify();
		}

	}

	pub(crate) fn step_filter_selection(&mut self, Forward: bool, Cx: &mut Context<Self>) -> bool {

		if self.visible.is_empty() || self.renaming.is_some() {
			return false;
		}
		if !self.cursor.and_then(|I| self.visible.get(I)).is_some_and(|Ei| self.selected.contains(Ei)) {
			self.cursor = self.visible.iter().position(|Ei| self.selected.contains(Ei));
		}
		self.move_cursor(if Forward { self.row_step() } else { -self.row_step() }, false, Cx);
		self.selected.len() == 1 && self.cursor_entry().is_some()

	}

	pub(crate) fn accept_filter_result(&mut self, ArrowUsed: bool, Cx: &mut Context<Self>) -> Option<bool> {

		if self.renaming.is_some() {
			return None;
		}
		let action = filter_enter_target(&self.visible, &self.selected, ArrowUsed, |Ei| self.opens_on_single_click(Ei, Cx))?;
		let Opens = action.opens();
		match action {
			FilterEnter::OpenSelected(Ei) => self.open_entry(Ei, Cx),
			FilterEnter::SelectFirst => {
				self.select_only(0);
				self.reveal_item(0);
				Cx.notify();
			}
			FilterEnter::OpenFirst(Ei) => {
				self.select_only(0);
				self.reveal_item(0);
				self.open_entry(Ei, Cx);
				Cx.notify();
			}
		}
		Some(Opens)

	}

	fn extend_anchor(&self, Delta: isize, last: usize) -> usize {
		self.anchor.or(self.cursor).unwrap_or(if Delta >= 0 { 0 } else { last })
	}

	fn next_index(&mut self, Delta: isize) -> Option<usize> {

		let last = self.visible.len().checked_sub(1)? as isize;
		Some(match self.cursor {
			None => {
				if Delta == isize::MIN / 2 {
					0
				} else if Delta == isize::MAX / 2 {
					last
				} else if Delta >= 0 {
					0
				} else {
					last
				}
			}
			Some(c) if self.photos() && self.photo_layout.is_some() => {
				let Layout = &self.photo_layout.as_ref()?.1;
				match Layout.pos_of.get(c).copied().filter(|&P| P != usize::MAX) {
					None => c as isize,
					Some(_) if Delta.unsigned_abs() == PHOTO_ROW_STEP as usize => Layout.vertical(c, Delta > 0) as isize,
					Some(Pos) => Layout.order[(Pos as isize + Delta).clamp(0, Layout.order.len() as isize - 1) as usize] as isize,
				}
			}
			Some(c) if self.grid_grouped() && self.grid_cols > 1 && Delta.unsigned_abs() == self.grid_cols => self.grid_vertical(c, Delta > 0) as isize,
			Some(c) => (c as isize + Delta).clamp(0, last),
		} as usize)

	}

	fn move_cursor(&mut self, Delta: isize, Extend: bool, Cx: &mut Context<Self>) {

		if self.visible.is_empty() || self.renaming.is_some() {
			return;
		}
		let Some(Next) = self.next_index(Delta) else { return };
		let last = self.visible.len() - 1;
		if Extend {
			let Anchor = self.extend_anchor(Delta, last);
			self.anchor = Some(Anchor);
			self.select_range(Anchor, Next);
		} else {
			self.select_only(Next);
		}
		self.reveal_item(Next);
		Cx.notify();

	}

	fn key_move_with(&mut self, Delta: isize, Ctrl: bool, Cx: &mut Context<Self>) {
		match move_selection(Ctrl, self.tc_on && self.view_mode != ViewMode::Columns, self.tc_unmark) {
			MoveSelection::Follow => self.move_cursor(Delta, false, Cx),
			MoveSelection::Keep => self.move_focus(Delta, Cx),
			MoveSelection::Clear => {
				if !self.visible.is_empty() && self.renaming.is_none() {
					self.selected.clear();
					self.bump_selection();
				}
				self.move_focus(Delta, Cx);
			}
		}
	}

	fn key_move(&mut self, Delta: isize, Cx: &mut Context<Self>) {
		self.key_move_with(Delta, false, Cx)
	}

	pub(crate) fn tc_space(&mut self, Cx: &mut Context<Self>) -> bool {

		if self.renaming.is_some() || self.visible.is_empty() {
			return false;
		}
		if !self.typeahead.0.is_empty() && self.typeahead.1.elapsed() <= std::time::Duration::from_millis(900) {
			return false;
		}
		let Some(Vi) = space_target(self.cursor, self.visible.len()) else { return false };
		toggle_mark(&mut self.selected, self.visible[Vi]);
		self.bump_selection();
		self.cursor = Some(Vi);
		self.anchor = Some(Vi);
		self.focus_walk = true;
		self.reveal_item(Vi);
		Cx.notify();
		true

	}

	pub(crate) fn tc_mark_all(&mut self, Cx: &mut Context<Self>) -> bool {

		if self.renaming.is_some() || self.visible.is_empty() {
			return false;
		}
		toggle_all(&self.visible, &mut self.selected);
		self.bump_selection();
		self.focus_walk = true;
		Cx.notify();
		true

	}

	pub(crate) fn tc_preview(&mut self, Cx: &mut Context<Self>) -> bool {

		if self.renaming.is_some() {
			return false;
		}
		if self.can_preview() || QUICK_LOOK_OPEN.load(Ordering::Relaxed) {
			Cx.emit(FolderEvent::QuickLook);
			return true;
		}
		false

	}

	fn acted_on(&self) -> Vec<u32> {

		let UnderCursor = self.cursor.and_then(|c| self.visible.get(c)).copied();
		acted_on_of(&self.selected, self.tc_on, UnderCursor, &self.visible)

	}

	fn move_focus(&mut self, Delta: isize, Cx: &mut Context<Self>) {

		if self.visible.is_empty() || self.renaming.is_some() {
			return;
		}
		let Some(Next) = self.next_index(Delta) else { return };
		self.cursor = Some(Next);
		self.focus_walk = true;
		self.reveal_item(Next);
		Cx.notify();

	}

	pub(crate) fn mark_and_step(&mut self, Cx: &mut Context<Self>) {

		if self.renaming.is_some() {
			return;
		}
		let Some((Mark, Next)) = insert_step(self.cursor, self.visible.len()) else { return };
		if let Some(&Ei) = Mark.and_then(|Vi| self.visible.get(Vi)) {
			toggle_mark(&mut self.selected, Ei);
			self.bump_selection();
		}
		self.cursor = Some(Next);
		self.anchor = Some(Next);
		self.focus_walk = true;
		self.reveal_item(Next);
		Cx.notify();

	}

	fn grid_tile_w(&self) -> Pixels {
		match self.grid_style {
			GridStyle::Tiles => px(GRID_SIZES[self.grid_size as usize].0),
			GridStyle::Cards => px(300.),
			GridStyle::List => px(self.list_tile_w),
			GridStyle::Photos => px(photos::OTHER_W),
		}
	}
	fn grid_cell_w(&self, Cx: &App) -> Pixels {

		let w = self.grid_tile_w();
		let Fill = matches!(self.grid_style, GridStyle::Tiles | GridStyle::Cards) && Cx.global::<crate::settings::Settings>().grid_fill_width;
		if Fill { px(filled_tile_w(f32::from(w), f32::from(self.content_width) - 12., self.grid_cols.max(1), f32::from(GRID_GAP))) } else { w }

	}
	fn grid_cols_now(&self) -> usize {
		(((self.content_width - px(12.)) / (self.grid_tile_w() + GRID_GAP)).floor() as usize).max(1)
	}
	fn grid_row_h(&self) -> Pixels {
		match self.grid_style {
			GridStyle::Photos => px(photos::OTHER_PITCH),
			GridStyle::Tiles => px(tile_row_h(
				GRID_SIZES[self.grid_size as usize].1 - if crate::settings::compact_items() { 12.0f32 } else { 0. },
				extra_name_lines() + usize::from(crate::settings::tile_size_line()),
				self.name_line,
			)),
			GridStyle::Cards => px(88.0f32),
			GridStyle::List => px(if crate::settings::compact_items() { 26.0f32 } else { 32.0f32 }),
		}
	}
	fn grid_thumb_px(&self) -> u32 {
		match self.grid_style {
			GridStyle::Tiles => GRID_SIZES[self.grid_size as usize].2,
			GridStyle::Cards => 96,
			GridStyle::List => 32,
			GridStyle::Photos => GRID_SIZES[0].2,
		}
	}

	pub(crate) fn gutter(&self) -> f32 {
		details_gutter(f32::from(self.content_width))
	}

	pub fn row_h(&self) -> Pixels {

		let Sizes = if crate::settings::compact_items() {
			&COMPACT_ROW_SIZES
		} else if crate::settings::explorer_metrics() {
			&EXPLORER_ROW_SIZES
		} else {
			&ROW_SIZES
		};
		px(Sizes[(self.row_size as usize).min(Sizes.len() - 1)])

	}

	pub(crate) fn size_stops(Mode: ViewMode, Style: GridStyle) -> usize {
		match (Mode, Style) {
			(ViewMode::Details, _) => ROW_SIZES.len(),
			(ViewMode::Grid, GridStyle::Tiles | GridStyle::Photos) => GRID_SIZES.len(),
			_ => 5,
		}
	}

	pub fn layout_size(&self) -> Option<u8> {
		match (self.view_mode, self.grid_style) {
			(ViewMode::Details, _) => Some(self.row_size),
			(ViewMode::Grid, GridStyle::Tiles | GridStyle::Photos) => Some(self.grid_size),
			(ViewMode::Grid, GridStyle::List) if self.list_rows == 0 => Some(self.list_size),
			_ => None,
		}
	}

	const WHEEL_LAYOUTS: [(ViewMode, GridStyle); 6] = [
		(ViewMode::Details, GridStyle::Tiles),
		(ViewMode::Grid, GridStyle::List),
		(ViewMode::Grid, GridStyle::Cards),
		(ViewMode::Grid, GridStyle::Tiles),
		(ViewMode::Grid, GridStyle::Photos),
		(ViewMode::Columns, GridStyle::Tiles),
	];

	fn step_layout(&mut self, Delta: i32, Cx: &mut Context<Self>) {

		let Now = match self.view_mode {
			ViewMode::Details => 0,
			ViewMode::Columns => Self::WHEEL_LAYOUTS.len() - 1,
			ViewMode::Grid => Self::WHEEL_LAYOUTS.iter().position(|(M, S)| *M == ViewMode::Grid && *S == self.grid_style).unwrap_or(3),
		};
		let Next = (Now as i32 + Delta).clamp(0, Self::WHEEL_LAYOUTS.len() as i32 - 1) as usize;
		if Next != Now {
			let (Mode, Style) = Self::WHEEL_LAYOUTS[Next];
			self.set_layout(Mode, Style, Cx);
		}

	}

	fn step_size(&mut self, Delta: i32, Cx: &mut Context<Self>) {

		let Some(Now) = self.layout_size() else { return };
		let Max = match (self.view_mode, self.grid_style) {
			(ViewMode::Details, _) => ROW_SIZES.len(),
			(_, GridStyle::List) => LIST_WIDTHS.len() + 1,
			_ => GRID_SIZES.len(),
		} as i32 - 1;
		let Next = (Now as i32 + Delta).clamp(0, Max) as u8;
		if Next != Now {
			self.set_layout_size(Next, Cx);
		}

	}

	pub fn set_layout_size(&mut self, n: u8, Cx: &mut Context<Self>) {

		match (self.view_mode, self.grid_style) {
			(ViewMode::Details, _) => self.row_size = n.min(ROW_SIZES.len() as u8 - 1),
			(ViewMode::Grid, GridStyle::Tiles | GridStyle::Photos) => self.grid_size = n.min(GRID_SIZES.len() as u8 - 1),
			(ViewMode::Grid, GridStyle::List) => {
				let n = n.min(LIST_WIDTHS.len() as u8);
				self.list_size = n;
				crate::settings::update(Cx, |S| S.list_item_width = n);
				Cx.notify();
				return;
			}
			_ => return,
		}
		self.remember_layout(Cx);
		Cx.notify();

	}

	pub fn zoom(&mut self, Delta: i32, Cx: &mut Context<Self>) {

		let List = self.view_mode == ViewMode::Grid && self.grid_style == GridStyle::List;
		if self.photos() {
			let n = (self.grid_size as i32 + Delta).clamp(0, GRID_SIZES.len() as i32 - 1) as u8;
			if n != self.grid_size {
				self.grid_size = n;
				self.remember_layout(Cx);
				Cx.notify();
			}
			return;
		}
		if self.view_mode != ViewMode::Grid || self.grid_style != GridStyle::Tiles {
			if Delta > 0 {
				if self.view_mode == ViewMode::Details {
					self.set_layout(ViewMode::Grid, GridStyle::List, Cx);
				} else {
					self.grid_size = 0;
					self.set_view_mode(ViewMode::Grid, Cx);
				}
			} else if List {
				self.set_view_mode(ViewMode::Details, Cx);
			}
			return;
		}
		if Delta < 0 && self.grid_size == 0 {
			self.set_layout(ViewMode::Grid, GridStyle::List, Cx);
			return;
		}
		let n = (self.grid_size as i32 + Delta).clamp(0, GRID_SIZES.len() as i32 - 1) as u8;
		if n != self.grid_size {
			self.grid_size = n;
			self.remember_layout(Cx);
			Cx.notify();
		}

	}

	fn row_step(&self) -> isize {
		if self.photos() {
			PHOTO_ROW_STEP
		} else if self.view_mode == ViewMode::Grid && self.list_rows == 0 {
			self.grid_cols.max(1) as isize
		} else {
			1
		}
	}

	fn side_step(&self) -> isize {
		if self.list_rows > 0 { self.list_rows as isize } else { 1 }
	}

	fn arrow_step(&self, Dir: isize) -> isize {

		let Mirrored = gpui::layout_rtl() && self.list_rows == 0 && !self.photos();
		if Mirrored { -Dir } else { Dir * self.side_step() }

	}

	fn column_list(&self, Cx: &App) -> bool {
		self.view_mode == ViewMode::Grid
			&& self.grid_style == GridStyle::List
			&& !self.grid_grouped()
			&& Cx.global::<crate::settings::Settings>().list_columns_first
	}

	fn render_column_list(&mut self, Before: usize, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		let Count = self.visible.len();
		let Base = self.scroll.0.borrow().base_handle.clone();
		let View = Base.bounds();
		let RowH = self.grid_row_h();
		let ViewH = if View.size.height > px(1.) { f32::from(View.size.height) } else { 480. };
		let Rows = (((ViewH - 8.0f32 * 2.) / f32::from(RowH)).floor() as usize).max(1);
		self.list_rows = Rows;
		self.grid_cols = 1;
		if Rows != Before || View.size.height <= px(1.) {
			Window.request_animation_frame();
		}
		let Ext = ExtDisplay::from_settings(Cx.global::<crate::settings::Settings>());
		let Renaming = self.renaming.as_ref().map(|(Ei, Inp)| (*Ei, crate::rtl::strip_edit_marks(&Inp.value(Cx))));
		let Widths = self.list_column_widths(Rows, Ext, list_chrome(Cx), Renaming, Window);
		let mut X = 6.0f32;
		self.list_cols = Widths
			.iter()
			.map(|&w| {
				let c = (X, w);
				X += w + f32::from(GRID_GAP);
				c
			})
			.collect();
		if let Some(Name) = self.list_reveal.take()
			&& let Some(Vi) = self.visible.iter().position(|&I| *self.entries[I as usize].name == *Name)
		{
			self.reveal_list_column(Vi);
		}
		let Total = X + 6.0f32;
		let Off = -f32::from(Base.offset().x);
		let Width = if View.size.width > px(1.) { f32::from(View.size.width) } else { f32::from(self.content_width) };
		let first = self.list_cols.partition_point(|&(X, w)| X + w < Off);
		let last = self.list_cols.partition_point(|&(X, _)| X <= Off + Width);
		let mut G = GridCellCtx {
			hover_select: Cx.global::<crate::settings::Settings>().select_on_hover,
			p: Palette::for_window(Window),
			tile_w: px(LIST_COL_MIN),
			row_h: RowH,
			thumb_px: picture_px(self.grid_thumb_px(), px(20.), Window.scale_factor()),
			style: GridStyle::List,
			visual_px: px(20.),
			ext: Ext,
			renamed: self.renamed.clone(),
			hover: Palette::for_window(Window).hover,
			compare_marks: self.compare_marks(Cx),
			heat_now: Cx.global::<crate::settings::Settings>().heatmap.then(now_ms),
			a11y: Window.is_a11y_active(),
		};
		let Alternating = Cx.global::<crate::settings::Settings>().alternating_rows;
		let StripeW = px(Total.max(Width) - 2. * 6.0f32);
		let Stripes: Vec<Div> = (1..Rows.min(Count))
			.step_by(2)
			.filter(|_| Alternating)
			.map(|Line| list_stripe(&G.p, RowH).top(px(8.0f32) + RowH * Line as f32).left(px(6.0f32)).w(StripeW))
			.collect();
		let mut Columns = Vec::with_capacity(last.saturating_sub(first));
		for c in first..last {
			let (Cx0, Cw) = self.list_cols[c];
			G.tile_w = px(Cw);
			let mut Col = v_flex().absolute().top(px(8.0f32)).left(px(Cx0)).w(px(Cw));
			for Vi in c * Rows..((c + 1) * Rows).min(Count) {
				G.hover = list_line(&G.p, Alternating, (Vi % Rows) % 2 == 1).1;
				if let Some(Cell) = self.grid_cell(Vi, None, &G, Window, Cx) {
					Col = Col.child(div().h(RowH).child(Cell));
				}
			}
			Columns.push(Col);
		}
		div()
			.id("list-columns")
			.flex_1()
			.min_h_0()
			.overflow_x_scroll()
			.track_scroll(&Base)
			.on_scroll(Cx.listener(|This, Ev: &ScrollEvent, Window, Cx| {
				let D = Ev.delta.pixel_delta(Window.line_height());
				if D.x.abs() > px(0.5) || D.y.abs() < px(0.5) {
					return;
				}
				let Base = This.scroll.0.borrow().base_handle.clone();
				let Most = Base.max_offset().x;
				let mut O = Base.offset();
				O.x = (O.x + D.y).clamp(-Most, px(0.));
				Base.set_offset(O);
				Cx.stop_propagation();
				Cx.notify();
			}))
			.child(div().relative().h_full().w(px(Total)).children(Stripes).children(Columns))
			.into_any_element()

	}

	fn list_column_widths(&mut self, Rows: usize, Ext: ExtDisplay, Chrome: f32, Renaming: Option<(u32, String)>, Window: &mut Window) -> Vec<f32> {

		let Count = self.visible.len();
		let Cols = Count.div_ceil(Rows.max(1));
		if Count > 4000usize {
			let Widths = vec![f32::from(self.grid_tile_w()); Cols];
			return self.widen_for_rename(Widths, Rows, Chrome, Renaming, Window);
		}
		let FontPx = crate::settings::list_text_px(Window);
		let Key = {
			use std::hash::{Hash, Hasher};
			let mut H = std::collections::hash_map::DefaultHasher::new();
			(self.entries_gen, Rows, Ext, f32::from(FontPx).to_bits(), Chrome.to_bits(), &self.visible).hash(&mut H);
			self.renamed.as_ref().map(|(A, B)| (A.to_string(), B.to_string())).hash(&mut H);
			H.finish()
		};
		if let Some((K, w)) = &self.list_widths
			&& *K == Key
		{
			let Widths = w.clone();
			return self.widen_for_rename(Widths, Rows, Chrome, Renaming, Window);
		}
		let Style = Window.text_style();
		let mut Widths = Vec::with_capacity(Cols);
		for c in 0..Cols {
			let mut Most = 0f32;
			for Vi in c * Rows..((c + 1) * Rows).min(Count) {
				let Some(&Ei) = self.visible.get(Vi) else { break };
				let Name = self.row_label(&self.entries[Ei as usize], Ext, self.renamed.as_ref());
				let w = Window.text_system().layout_line(&Name, FontPx, &[Style.to_run(Name.len())], None).width;
				Most = Most.max(f32::from(w));
			}
			Widths.push((Most + Chrome).clamp(LIST_COL_MIN, LIST_COL_MAX));
		}
		self.list_widths = Some((Key, Widths.clone()));
		self.widen_for_rename(Widths, Rows, Chrome, Renaming, Window)

	}

	fn widen_for_rename(&self, mut Widths: Vec<f32>, Rows: usize, Chrome: f32, Renaming: Option<(u32, String)>, Window: &mut Window) -> Vec<f32> {

		let Some((Ei, Typed)) = Renaming else { return Widths };
		let Some(Vi) = self.visible.iter().position(|&I| I == Ei) else { return Widths };
		let FontPx = crate::settings::list_text_px(Window);
		let Style = Window.text_style();
		let w = Window.text_system().layout_line(&Typed, FontPx, &[Style.to_run(Typed.len())], None).width;
		if let Some(Col) = Widths.get_mut(Vi / Rows.max(1)) {
			*Col = rename_column_width(*Col, f32::from(w), Chrome);
		}
		Widths

	}

	fn list_cell_width(&mut self, Room: f32, Ext: ExtDisplay, Chrome: f32, Window: &mut Window) -> f32 {
		match LIST_WIDTHS.get(self.list_size as usize) {
			Some(&w) => w,
			None => self.list_fit_width(Ext, Chrome, Window).min(Room.max(LIST_COL_MIN)),
		}
	}

	fn list_fit_width(&mut self, Ext: ExtDisplay, Chrome: f32, Window: &mut Window) -> f32 {

		if self.visible.len() > 4000usize {
			return LIST_COL_MAX;
		}
		let FontPx = crate::settings::list_text_px(Window);
		let Key = {
			use std::hash::{Hash, Hasher};
			let mut H = std::collections::hash_map::DefaultHasher::new();
			(self.entries_gen, Ext, f32::from(FontPx).to_bits(), Chrome.to_bits(), &self.visible).hash(&mut H);
			self.renamed.as_ref().map(|(A, B)| (A.to_string(), B.to_string())).hash(&mut H);
			H.finish()
		};
		if let Some((K, w)) = self.list_fit
			&& K == Key
		{
			return w;
		}
		let Style = Window.text_style();
		let mut Most = 0f32;
		for &Ei in &self.visible {
			let Name = self.row_label(&self.entries[Ei as usize], Ext, self.renamed.as_ref());
			let w = Window.text_system().layout_line(&Name, FontPx, &[Style.to_run(Name.len())], None).width;
			Most = Most.max(f32::from(w));
		}
		let w = (Most + Chrome).max(LIST_COL_MIN);
		self.list_fit = Some((Key, w));
		w

	}

	fn list_col_at(&self, X: f32) -> usize {
		self.list_cols.partition_point(|&(Cx0, w)| Cx0 + w < X).min(self.list_cols.len().saturating_sub(1))
	}

	fn reveal_item(&mut self, Vi: usize) {
		if self.list_rows > 0 {
			self.reveal_list_column(Vi);
		} else {
			let row = if self.view_mode == ViewMode::Grid { self.grid_line_of(Vi) } else { self.list_row(Vi) };
			self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
		}
	}

	fn reveal_list_column(&mut self, Vi: usize) {

		let Rows = self.list_rows.max(1);
		let Base = self.scroll.0.borrow().base_handle.clone();
		let Width = f32::from(Base.bounds().size.width);
		let Some(&(left, Cw)) = self.list_cols.get(Vi / Rows) else { return };
		let right = left + Cw + f32::from(GRID_GAP) + 6.0f32;
		let mut O = Base.offset();
		let Off = -f32::from(O.x);
		if left - 6.0f32 < Off {
			O.x = px(-(left - 6.0f32).max(0.));
		} else if Width > 1. && right > Off + Width {
			O.x = px(-(right - Width));
		} else {
			return;
		}
		Base.set_offset(O);

	}

	pub fn set_view_mode(&mut self, M: ViewMode, Cx: &mut Context<Self>) {
		self.set_layout(M, GridStyle::Tiles, Cx)
	}

	pub fn set_layout(&mut self, M: ViewMode, Style: GridStyle, Cx: &mut Context<Self>) {

		let Style = if M == ViewMode::Grid { Style } else { self.grid_style };
		if self.view_mode != M || self.grid_style != Style {
			let WasPhotos = self.photos();
			self.view_mode = M;
			self.grid_style = Style;
			if self.photos() && self.group == GroupBy::None && !self.photo_group_off {
				self.group = GroupBy::Month;
				self.photo_group = true;
				self.rebuild_visible();
			} else if WasPhotos && !self.photos() && std::mem::take(&mut self.photo_group) && self.group == GroupBy::Month {
				self.group = GroupBy::None;
				self.rebuild_visible();
			}
			if !self.collapsed.is_empty() {
				self.collapsed.clear();
				self.rebuild_visible();
			}
			self.scroll.scroll_to_item(0, ScrollStrategy::Top);
			self.remember_layout(Cx);
			Cx.notify();
		}

	}

	fn grid_header(&self, Label: &SharedString, n: usize, row: usize, Height: Pixels, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Key = Label.to_string();
		let P = *P;
		h_flex()
			.id(("ggrp", row))
			.w_full()
			.h(Height)
			.px_2()
			.gap_2()
			.items_end()
			.pb_1()
			.text_xs()
			.font_weight(FontWeight::SEMIBOLD)
			.text_color(P.text_secondary)
			.cursor_pointer()
			.hover(|S| S.text_color(P.text))
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_click(Cx.listener(move |This, _, _, Cx| This.select_group(&Key, Cx)))
			.child(self.group_arrow(Label, Cx))
			.child(crate::i18n::td(Label))
			.child(div().text_color(P.text_tertiary).child(format!("{n}")))
			.child(div().flex_1().mb(px(6.)).h(px(1.)).bg(P.divider))
			.into_any_element()

	}

	fn render_photo_units(&mut self, Range: std::ops::Range<usize>, Window: &mut Window, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Layout = self.photo_layout_now();
		let P = Palette::for_window(Window);
		let HoverSelect = Cx.global::<crate::settings::Settings>().select_on_hover;
		let Scale = Window.scale_factor();
		let Step = GRID_SIZES[self.grid_size as usize].2;
		let Unit = px(photos::UNIT);
		let mut Out = Vec::with_capacity(Range.len());
		let mut Drawn = None;
		let mut G = GridCellCtx {
			hover_select: HoverSelect,
			p: P,
			tile_w: px(photos::OTHER_W),
			row_h: px(photos::OTHER_PITCH),
			thumb_px: GRID_SIZES[0].2,
			style: GridStyle::Photos,
			visual_px: px(GRID_SIZES[0].2 as f32 * 0.75f32),
			ext: ExtDisplay::from_settings(Cx.global::<crate::settings::Settings>()),
			renamed: self.renamed.clone(),
			hover: P.hover,
			compare_marks: self.compare_marks(Cx),
			heat_now: Cx.global::<crate::settings::Settings>().heatmap.then(now_ms),
			a11y: Window.is_a11y_active(),
		};
		for u in Range {
			if u >= Layout.total {
				break;
			}
			let Li = Layout.line_at(u);
			let Line = &Layout.lines[Li];
			if Drawn == Some(Li) {
				Out.push(div().w_full().h(Unit).into_any_element());
				continue;
			}
			Drawn = Some(Li);
			let Above = Unit * (u - Line.first) as f32;
			let Whole: AnyElement = match &Line.kind {
				photos::LineKind::Header(Label, n) => self.grid_header(Label, *n, Li, Unit * Line.units as f32, &P, Cx),
				photos::LineKind::Pics { items: Items, height: Height } => {
					let mut r = div().relative().w_full().h(Unit * Line.units as f32);
					for &(Vi, X, w) in Items {
						let Long = (w.max(*Height) / 64.).ceil().max(1.) * 64.;
						(G.tile_w, G.row_h, G.style) = (px(w), px(*Height + 4.), GridStyle::Photos);
						(G.visual_px, G.thumb_px) = (px(Long), picture_px(Step, px(Long), Scale));
						if let Some(Cell) = self.grid_cell(Vi, Some(0), &G, Window, Cx) {
							r = r.child(div().absolute().left(px(X)).top_0().child(Cell));
						}
					}
					r.into_any_element()
				}
				photos::LineKind::Others { items: Items } => {
					let mut r = div().relative().w_full().h(Unit * Line.units as f32);
					for &(Vi, X) in Items {
						(G.tile_w, G.row_h, G.style) = (px(photos::OTHER_W), px(photos::OTHER_PITCH), GridStyle::Tiles);
						(G.visual_px, G.thumb_px) = (px(GRID_SIZES[0].2 as f32 * 0.75f32), GRID_SIZES[0].2);
						if let Some(Cell) = self.grid_cell(Vi, Some(0), &G, Window, Cx) {
							r = r.child(div().absolute().left(px(X)).top_0().child(Cell));
						}
					}
					r.into_any_element()
				}
			};
			Out.push(div().w_full().h(Unit).child(div().relative().top(-Above).w_full().child(Whole)).into_any_element());
		}
		Out

	}

	fn render_grid_rows(&mut self, Range: std::ops::Range<usize>, Window: &mut Window, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		if Range == (0..1) && !self.grid_grouped() && self.visible.len() > self.grid_cols.max(1) {
			let Height = self.grid_row_h();
			if self.scroll.0.borrow().last_item_size.is_some_and(|S| S.item.height >= Height * 2.) {
				return vec![div().w_full().h(Height).into_any_element()];
			}
		}
		let HoverSelect = Cx.global::<crate::settings::Settings>().select_on_hover;
		let Alternating = Cx.global::<crate::settings::Settings>().alternating_rows;
		let P = Palette::for_window(Window);
		let Cols = self.grid_cols.max(1);
		let (TileW, RowH, ThumbPx) = (self.grid_cell_w(Cx), self.grid_row_h(), self.grid_thumb_px());
		let Style = self.grid_style;
		let VisualPx = match Style {
			GridStyle::Tiles | GridStyle::Photos => px(ThumbPx as f32 * 0.75f32),
			GridStyle::Cards => px(60.),
			GridStyle::List => px(20.),
		};
		let ThumbPx = picture_px(ThumbPx, VisualPx, Window.scale_factor());
		let Ext = ExtDisplay::from_settings(Cx.global::<crate::settings::Settings>());
		let renamed = self.renamed.clone();
		let Units = self.grid_grouped().then(|| self.grid_units_now());
		let Lines = Units.as_ref().map_or_else(|| self.visible.len().div_ceil(Cols), |u| u.0.len());
		let Range = Range.start.min(Lines)..Range.end.min(Lines);
		let mut Out = Vec::with_capacity(Range.len());
		let (_, SliceH) = self.grid_slices();
		let CompareMarks = self.compare_marks(Cx);
		let mut G = GridCellCtx { hover_select: HoverSelect, p: P, tile_w: TileW, row_h: RowH, thumb_px: ThumbPx, style: Style, visual_px: VisualPx, ext: Ext, renamed, hover: P.hover, compare_marks: CompareMarks, heat_now: Cx.global::<crate::settings::Settings>().heatmap.then(now_ms), a11y: Window.is_a11y_active() };
		let mut Drawn = None;
		for row in Range {
			let (Start, Len, Part) = match Units.as_ref().map(|u| u.0.get(row).cloned()) {
				None => (row * Cols, Cols, None),
				Some(Some(GridUnit::Tiles { start: Start, len: Len, part: Part })) => (Start, Len, Some(Part)),
				Some(Some(GridUnit::Header(Label, n))) => {
					Out.push(self.grid_header(&Label, n, row, SliceH, &P, Cx));
					continue;
				}
				Some(None) => break,
			};
			if Part.is_some() && Drawn == Some(Start) {
				Out.push(div().w_full().h(SliceH).into_any_element());
				continue;
			}
			Drawn = Some(Start);
			let (Striped, Hover) = list_line(&P, Style == GridStyle::List && Alternating, (Start / Cols) % 2 == 1);
			G.hover = Hover;
			let mut r = h_flex()
				.relative()
				.w_full()
				.h(self.grid_row_h())
				.gap(GRID_GAP)
				.items_start()
				.when(Striped, |D| D.child(list_stripe(&P, RowH).top_0().left_0().right_0()));
			for c in 0..Len {
				let Some(Cell) = self.grid_cell(Start + c, Part, &G, Window, Cx) else { break };
				r = r.child(Cell);
			}
			match Part {
				None => Out.push(r.into_any_element()),
				Some(Part) => Out.push(div().w_full().h(SliceH).child(div().relative().top(-(SliceH * Part as f32)).w_full().child(r)).into_any_element()),
			}
		}
		Out

	}

	fn grid_cell(&mut self, Vi: usize, Part: Option<usize>, G: &GridCellCtx, Window: &mut Window, Cx: &mut Context<Self>) -> Option<Stateful<Div>> {

		let GridCellCtx { p: P, tile_w: TileW, thumb_px: ThumbPx, style: Style, visual_px: VisualPx, ext: ExtDisplay, .. } = *G;
		let ListText = crate::settings::list_text_px(Window);
		let renamed = &G.renamed;
		let &Ei = self.visible.get(Vi)?;
		let CardDirSize: Option<String> = ((Style == GridStyle::Cards || (Style == GridStyle::Tiles && crate::settings::tile_size_line()))
			&& self.entries[Ei as usize].is_dir()
			&& !self.location().path().is_some_and(crate::archive_view::is_browsable_path))
		.then(|| self.path_of(Ei))
		.flatten()
		.and_then(|path| {
			let Calc = self.folder_sizes_here(Cx) || Cx.global::<crate::settings::Settings>().folder_sizes_everything;
			let OnDisk = Cx.global::<crate::settings::Settings>().folder_size_on_disk;
			if Calc { self.folder_size(path, Cx).shown(OnDisk, None) } else { self.folder_sizes.get(&path).and_then(|Z| Z.shown(OnDisk, None)) }
		});
		let E = &self.entries[Ei as usize];
		let Selected = self.selected.contains(&Ei);
		let Parent = self.parent_of(Ei);
		let Cat = Parent.map_or_else(|| icons::category(E), |D| self.images.update(Cx, |c, Cx| c.entry_category(D, E, Cx)));
		let Dim = E.is_hidden() || E.is_cloud_placeholder() || (crate::cut_marks::any() && self.path_of(Ei).is_some_and(|P| crate::cut_marks::is_cut(&P)));
		let ThumbsOn = {
			let S = Cx.global::<crate::settings::Settings>();
			S.thumbnails_for(E.is_dir()) && (Style != GridStyle::List || S.list_thumbnails)
		};
		let BoxPx = (f32::from(VisualPx) * Window.scale_factor()).ceil() as u32;
		let Sound = (ThumbsOn && Style != GridStyle::List && Cx.global::<crate::settings::Settings>().sound_waves && crate::sound_tiles::is_sound(E))
			.then(|| self.path_of(Ei))
			.flatten()
			.filter(|path| !fw_win::ftp::is_remote(path) && !crate::archive_view::is_browsable_path(path));
		let Thumb = Parent.and_then(|D| {
			self.images.update(Cx, |c, Cx| {
				if ThumbsOn && Sound.is_none() {
					c.thumbnail_fit(D, E, ThumbPx, BoxPx, Cx)
				} else {
					c.icon_sized(D, E, ThumbPx, Cx)
				}
			})
		});
		let Thumb = Thumb.or_else(|| {
			let Root = self.drive_root(Ei)?.to_string_lossy();
			self.images.update(Cx, |c, Cx| c.shell_icon(&Root, ThumbPx, Cx))
		});
		let Thumb = Thumb.or_else(|| {
			if !ThumbsOn || !matches!(self.location(), Location::Shell { .. }) || !matches!(Cat, Category::Image | Category::Video) {
				return None;
			}
			let item = self.shell_items.get(Ei as usize).filter(|It| It.fs_path.is_none())?;
			let (Parsing, Size, modified) = (item.parsing.clone(), item.size.unwrap_or(0), item.modified_ms.unwrap_or(0));
			self.images.update(Cx, |c, Cx| c.device_thumb(&Parsing, Size, modified, crate::image_cache::ui_px(ThumbPx), Cx))
		});
		let Placeholder = Thumb.is_none() && Parent.is_some() && Cx.global::<crate::settings::Settings>().windows_placeholder_icons.applies(E.is_dir());
		let Thumb = if Placeholder {
			Parent.and_then(|D| self.images.update(Cx, |c, Cx| c.windows_icon(D, E, ThumbPx, Cx)))
		} else {
			Thumb
		};
		let Dim = Dim
			&& !(!Placeholder && (icons::has_cloud_thumbnail(E) || icons::has_cached_thumbnail(E)) && !E.is_hidden() && !(crate::cut_marks::any() && self.path_of(Ei).is_some_and(|P| crate::cut_marks::is_cut(&P))));
		if Style == GridStyle::Photos && !E.is_dir() && matches!(Cat, Category::Image | Category::Video) {
			return Some(self.photo_cell(Vi, Ei, Part, Thumb, Placeholder, Cat, Dim, G, Cx));
		}
		let IsThumb = !Placeholder && icons::has_thumbnail(E);
		let TagDot = self.path_of(Ei).and_then(|P| crate::tags::first_color(&P, Cx));
		let (Visual, DrawnPx, Pic): (AnyElement, Pixels, (Pixels, Pixels)) = match Thumb {
			Some(Im) => {
				let Size = Im.size(0);
				let (Iw, Ih) = ((Size.width.0 as f32).max(1.0), (Size.height.0 as f32).max(1.0));
				let (Fw, Fh) = if Iw >= Ih { (VisualPx, VisualPx * (Ih / Iw)) } else { (VisualPx * (Iw / Ih), VisualPx) };
				let Animated = Im.frame_count() > 1;
				let Pic = img(Im).w(Fw).h(Fh).flex_shrink_0().object_fit(ObjectFit::Contain).when(IsThumb, |I| I.rounded(px(4.)));
				let Pic = if Animated { Pic.id(("anim-icon", Ei as usize)).into_any_element() } else { Pic.into_any_element() };
				(Pic, VisualPx, (Fw, Fh))
			}
			None => {
				let Side = VisualPx * icon::TILE_FALLBACK;
				(icons::loading_icon(Side, P.dark, (!Placeholder).then_some(Cat)), Side, (VisualPx, VisualPx))
			}
		};
		let Wave = Sound.and_then(|path| crate::sound_tiles::tile(path, E, VisualPx, &P, Cx.entity_id(), Cx));
		let (Visual, DrawnPx, Pic) = match Wave {
			Some(Wave) => (Wave, VisualPx, (VisualPx, VisualPx)),
			None => (Visual, DrawnPx, Pic),
		};
		let Visual = faded(Visual, Dim, DrawnPx);
		let (Badge, Corner) = {
			let S = Cx.global::<crate::settings::Settings>();
			(S.video_badge, S.video_badge_corner)
		};
		let Visual = if IsThumb && Cat == icons::Category::Video && Style != GridStyle::List && Badge {
			let (Mark, At) = if Corner {
				let Mark = (VisualPx * 0.16).max(px(14.));
				let Inset = (Mark * 0.3).max(px(3.));
				let left = (VisualPx - Pic.0) / 2. + Inset;
				let Top = (VisualPx + Pic.1) / 2. - Mark - Inset;
				(Mark, Some((left, Top)))
			} else {
				((VisualPx * 0.28).max(px(16.)), None)
			};
			let Play = div()
				.size(Mark)
				.rounded_full()
				.bg(gpui::black().opacity(0.55))
				.flex()
				.items_center()
				.justify_center()
				.child(Icon::new(L::Play).size(Mark * 0.55).text_color(Hsla::white()));
			div()
				.relative()
				.size(VisualPx)
				.flex()
				.flex_shrink_0()
				.items_center()
				.justify_center()
				.overflow_hidden()
				.child(Visual)
				.child(match At {
					Some((left, Top)) => div().absolute().left(left).top(Top).child(Play),
					None => div().absolute().inset_0().flex().items_center().justify_center().child(Play),
				})
				.into_any_element()
		} else {
			Visual
		};
		let Visual = match self.path_of(Ei).filter(|_| Style != GridStyle::List) {
			Some(path) => crate::flip_tiles::over(&path, Visual, VisualPx, VisualPx, &P, Cx),
			None => Visual,
		};
		let AppBadge = IsThumb && Style != GridStyle::List && Cx.global::<crate::settings::Settings>().thumb_app_badge;
		let Visual = match AppBadge.then(|| self.parent_of(Ei).map(|D| D.to_path_buf())).flatten() {
			Some(Dir) => {
				let Ent = self.entries[Ei as usize].clone();
				match self.images.update(Cx, |c, Cx| c.windows_icon(&Dir, &Ent, 32, Cx)) {
					Some(icon) => {
						let Mark = (VisualPx * 0.2).max(px(16.));
						let Inset = (Mark * 0.2).max(px(2.));
						let left = (VisualPx + Pic.0) / 2. - Mark - Inset;
						let Top = (VisualPx + Pic.1) / 2. - Mark - Inset;
						div()
							.relative()
							.size(VisualPx)
							.flex()
							.flex_shrink_0()
							.items_center()
							.justify_center()
							.overflow_hidden()
							.child(Visual)
							.child(div().absolute().left(left).top(Top).child(img(icon).size(Mark).object_fit(ObjectFit::Contain)))
							.into_any_element()
					}
					None => Visual,
				}
			}
			None => Visual,
		};
		let Overlay = self.overlay_of(Ei, VisualPx, Cx);
		let E = &self.entries[Ei as usize];
		let Visual = download_marked(link_marked(Visual, VisualPx, E.link, Overlay), self.part_frac(Ei));
		let NameColor = crate::themes::name_colors(Cx.global::<crate::settings::Settings>().file_type_colors, P.dark).and_then(|c| c.of(E));
		let RenameInput = self.renaming.as_ref().filter(|(I, _)| *I == Ei).map(|(_, Inp)| Inp.clone());
		let RenamingHere = RenameInput.is_some();
		let Label: AnyElement = match RenameInput {
			Some(RenameInput::Multi(Inp)) => {
				let BoxEl = rename_frame(P.card_bg, P.accent)
					.absolute()
					.top(px(-2.))
					.left_0()
					.right_0()
					.occlude()
					.capture_key_down(Cx.listener(move |This, Ev: &KeyDownEvent, Window, Cx| {
						let K = &Ev.keystroke;
						if K.modifiers.control || K.modifiers.alt || K.modifiers.platform { return; }
						if K.key == "tab" {
							Cx.stop_propagation();
							This.rename_step(!K.modifiers.shift, Window, Cx);
						} else if K.key == "enter" && K.modifiers.shift {
							Cx.stop_propagation();
							This.commit_rename(Window, Cx);
						}
					}))
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.capture_any_mouse_down(Cx.listener(|This, Ev: &MouseDownEvent, _, Cx| {
						if This.multi.is_some() && Ev.button == MouseButton::Right {
							Cx.stop_propagation();
						}
					}))
					.capture_any_mouse_up(Cx.listener(|This, Ev: &MouseUpEvent, Window, Cx| {
						if This.multi.is_some() && Ev.button == MouseButton::Right {
							Cx.stop_propagation();
							This.multi_rename_menu(Window, Cx);
						}
					}))
					.on_mouse_down_out(Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.commit_rename_if_open(Window, Cx)))
					.child(fw_ui::input::Textarea::rename(&Inp, crate::text_menu::show_at, RenameSize::label(ListText), Some(px(self.name_line)), px(0.)));
				let Probe = {
					let (This, Inp, Line, Extra) = (Cx.entity(), Inp.clone(), self.name_line, extra_name_lines());
					canvas(
						move |B, Window, Cx| {
							This.update(Cx, |V, Cx| {
								let List = V.scroll.0.borrow().base_handle.bounds();
								let Rows = grid_rename_rows_at(Extra, f32::from(B.origin.y), f32::from(List.bottom()), Line);
								if V.rename_rows != Rows {
									V.rename_rows = Rows;
									Inp.update(Cx, |S, Cx| S.set_name_rows(Rows, Cx));
									Window.request_animation_frame();
								}
							})
						},
						|_, _, _, _| {},
					)
					.absolute()
					.size_full()
				};
				div().w_full().min_h(px(self.name_line)).relative().child(Probe).child(deferred(BoxEl).with_priority(1)).into_any_element()
			}
			Some(RenameInput::Single(Inp)) => rename_frame(P.card_bg, P.accent)
				.w_full()
				.h(RENAME_SLOT)
				.mt(px(-4.))
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.capture_any_mouse_down(Cx.listener(|This, Ev: &MouseDownEvent, _, Cx| {
					if This.multi.is_some() && Ev.button == MouseButton::Right {
						Cx.stop_propagation();
					}
				}))
				.capture_any_mouse_up(Cx.listener(|This, Ev: &MouseUpEvent, Window, Cx| {
					if This.multi.is_some() && Ev.button == MouseButton::Right {
						Cx.stop_propagation();
						This.multi_rename_menu(Window, Cx);
					}
				}))
				.on_mouse_down_out(Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.commit_rename_if_open(Window, Cx)))
				.child(RenameSize::label(ListText).single(crate::text_menu::input(&Inp).appearance(false))
					.px(fw_ui::tokens::space::XS).text_center().mt(px(-1.0f32)))
				.into_any_element(),
			None if crate::rtl::has_rtl(&E.name) => div()
				.w_full()
				.text_size(ListText)
				.line_height(px(self.name_line))
				.text_center()
				.when_some(NameColor, |D, c| D.text_color(c))
				.when(Dim, |D| D.opacity(0.6))
				.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.name_hit = true))
				.children(rtl_grid_lines(&self.row_label(E, ExtDisplay, renamed.as_ref()), TileW - px(12.), Window).into_iter().map(|Line| {
					div().w_full().whitespace_nowrap().overflow_hidden().text_ellipsis().child(crate::rtl::display_text(&Line))
				}))
				.into_any_element(),
			None => div()
				.w_full()
				.text_size(ListText)
				.line_height(px(self.name_line))
				.text_center()
				.line_clamp(2 + extra_name_lines())
				.text_ellipsis()
				.when_some(NameColor, |D, c| D.text_color(c))
				.when(Dim, |D| D.opacity(0.6))
				.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.name_hit = true))
				.child(crate::rtl::display_text(&self.row_label(E, ExtDisplay, renamed.as_ref())))
				.into_any_element(),
		};
		let Facts = (Style == GridStyle::Cards).then(|| {
			let mut F = vec![icons::type_label(E).to_string()];
			if !E.is_dir() {
				F.push(format::size(E.size));
			} else if let Some(Size) = CardDirSize.clone() {
				F.push(Size);
			}
			F.push(format::datetime(E.modified_ms));
			F
		});
		let FactLine = |t: String| div().text_xs().line_height(px(16.0f32)).text_color(P.text_secondary).whitespace_nowrap().overflow_hidden().text_ellipsis().child(t);
		let SizeLine = (Style == GridStyle::Tiles && !RenamingHere && crate::settings::tile_size_line())
			.then(|| if E.is_dir() { CardDirSize.clone() } else { Some(format::size(E.size)) })
			.flatten()
			.map(|S| div().w_full().text_xs().line_height(px(self.name_line)).text_center().text_color(P.text_tertiary).whitespace_nowrap().child(S));
		let NameText = crate::rtl::display_text(&self.row_label(E, ExtDisplay, renamed.as_ref()));
		let Mark = G.compare_marks.as_ref().and_then(|M| self.compare_mark_of(M, Ei)).map(|M| compare::badge(M, Vi));
		let BesideName = |Label: AnyElement, Mark: Option<Stateful<Div>>| -> AnyElement {
			match Mark {
				Some(M) => h_flex().w_full().justify_center().items_start().child(M.mt(px(1.))).child(div().flex_shrink_1().min_w_0().child(Label)).into_any_element(),
				None => Label,
			}
		};
		let ShowCheckboxes = Cx.global::<crate::settings::Settings>().show_checkboxes;
		let ListCheck = (ShowCheckboxes && Style == GridStyle::List).then(|| self.selection_check(Vi, Selected, "cellgrp", &P, Cx));
		let CornerCheck = (ShowCheckboxes && !RenamingHere && Style != GridStyle::List).then(|| self.selection_check(Vi, Selected, "cellgrp", &P, Cx));
		let Base = if Style != GridStyle::Tiles && RenamingHere {
			let Inp = self.renaming.as_ref().map(|(_, I)| I.clone()).unwrap();
			let IconBox = if Style == GridStyle::Cards { VisualPx + px(4.) } else { VisualPx };
			h_flex()
				.px_2()
				.map(|D| if Style == GridStyle::Cards { D.gap_3() } else { D.gap_2() })
				.items_center()
				.children(ListCheck)
				.child(div().size(IconBox).flex_shrink_0().relative().flex().items_center().justify_center().child(Visual).when_some(TagDot, |D, c| D.child(crate::tags::corner_dot(c, P.card_bg))))
				.child({
				let Cards = Style == GridStyle::Cards;
				let NameBox = row_rename_frame(P.card_bg, P.accent)
					.map(|D| if Cards { D.flex_none().my((px(20.0f32) - RENAME_SLOT) / 2.) } else { D.flex_1() })
					.h(RENAME_SLOT)
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.capture_any_mouse_down(Cx.listener(|This, Ev: &MouseDownEvent, _, Cx| {
						if This.multi.is_some() && Ev.button == MouseButton::Right {
							Cx.stop_propagation();
						}
					}))
					.capture_any_mouse_up(Cx.listener(|This, Ev: &MouseUpEvent, Window, Cx| {
						if This.multi.is_some() && Ev.button == MouseButton::Right {
							Cx.stop_propagation();
							This.multi_rename_menu(Window, Cx);
						}
					}))
					.on_mouse_down_out(Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.commit_rename_if_open(Window, Cx)))
					.child(Inp.render_single(RenameSize::label(ListText), px(if Cards { 2.0f32 - 1. } else { 2.0f32 })));
				if Cards {
					v_flex().flex_1().min_w_0().gap(px(CARD_LINE_GAP)).child(NameBox).children(Facts.unwrap_or_default().into_iter().map(FactLine))
				} else {
					NameBox
				}
			})
		} else {
			match Style {
			GridStyle::Tiles if crate::settings::compact_items() => {
				v_flex().px_1().py(px(2.)).items_center().child(div().size(VisualPx).relative().flex().items_center().justify_center().child(Visual).when_some(TagDot, |D, c| D.child(crate::tags::corner_dot(c, P.card_bg)))).child(BesideName(Label, Mark)).children(SizeLine)
			}
			GridStyle::Tiles | GridStyle::Photos => v_flex()
				.p_1()
				.gap_1()
				.items_center()
				.child(div().size(VisualPx + px(4.)).relative().flex().items_center().justify_center().child(Visual).when_some(TagDot, |D, c| D.child(crate::tags::corner_dot(c, P.card_bg))))
				.child(BesideName(Label, Mark))
				.children(SizeLine),
			GridStyle::Cards => h_flex()
				.px_2()
				.gap_3()
				.items_center()
				.child(div().size(VisualPx + px(4.)).flex_shrink_0().relative().flex().items_center().justify_center().child(Visual).when_some(TagDot, |D, c| D.child(crate::tags::corner_dot(c, P.card_bg))))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.gap(px(CARD_LINE_GAP))
						.child(div().map(|D| if crate::settings::explorer_metrics() { D.text_size(px(12.)) } else { D.text_sm().font_weight(FontWeight::MEDIUM) }).line_height(px(20.0f32)).whitespace_nowrap().overflow_hidden().text_ellipsis().when_some(NameColor, |D, c| D.text_color(c)).when(Dim, |D| D.opacity(0.6)).on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.name_hit = true)).child(NameText.clone()))
						.children(Facts.unwrap_or_default().into_iter().map(FactLine)),
				)
				.children(Mark),
			GridStyle::List => h_flex()
				.px_2()
				.gap_2()
				.items_center()
				.children(ListCheck)
				.child(div().size(VisualPx).flex_shrink_0().relative().flex().items_center().justify_center().child(Visual).when_some(TagDot, |D, c| D.child(crate::tags::corner_dot(c, P.card_bg))))
				.child({
					let Shown = self.row_label(E, ExtDisplay, renamed.as_ref());
					let (Stem, Ext) = split_for_ellipsis(&Shown, E.is_dir());
					h_flex()
						.flex_1()
						.min_w_0()
						.text_size(ListText)
						.whitespace_nowrap()
						.when_some(NameColor, |D, c| D.text_color(c))
						.when(Dim, |D| D.opacity(0.6))
						.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.name_hit = true))
						.child(div().min_w_0().overflow_hidden().text_ellipsis().child(crate::rtl::display_text(Stem)))
						.when(!Ext.is_empty(), |D| D.child(div().flex_shrink_0().child(Ext.to_string())))
				})
				.children(Mark),
		}
		};
		let A11y = (NameText.to_string(), G.a11y.then(|| a11y_item_description(E, CardDirSize.as_deref())));
		Some(self.finish_cell(Base, Vi, Ei, Part, G, CornerCheck, false, RenamingHere, A11y, Cx))

	}

	#[allow(clippy::too_many_arguments)]
	fn photo_cell(&mut self, Vi: usize, Ei: u32, Part: Option<usize>, Thumb: Option<Arc<RenderImage>>, Placeholder: bool, Cat: Category, Dim: bool, G: &GridCellCtx, Cx: &mut Context<Self>) -> Stateful<Div> {

		let P = G.p;
		let (w, H) = (G.tile_w, G.row_h - px(4.));
		let Selected = self.selected.contains(&Ei);
		let RenamingHere = self.renaming.as_ref().is_some_and(|(I, _)| *I == Ei);
		let Centered = |Inner: AnyElement| div().size_full().flex().items_center().justify_center().rounded(px(4.)).bg(P.tile_bg).child(Inner).into_any_element();
		let Visual: AnyElement = match Thumb {
			Some(Im) if !Placeholder && icons::has_thumbnail(&self.entries[Ei as usize]) => {
				let Size = Im.size(0);
				self.note_photo_aspect(Ei, (Size.width.0 as f32).max(1.) / (Size.height.0 as f32).max(1.));
				img(Im).size_full().object_fit(ObjectFit::Cover).rounded(px(4.)).into_any_element()
			}
			Some(Im) => Centered(img(Im).size(icon::PHOTO_PLACEHOLDER).object_fit(ObjectFit::Contain).into_any_element()),
			None => Centered(icons::loading_icon(w.min(H) * icon::PHOTO_FALLBACK, P.dark, (!Placeholder).then_some(Cat))),
		};
		let Visual = match self.path_of(Ei) {
			Some(path) => crate::flip_tiles::over(&path, Visual, w, H, &P, Cx),
			None => Visual,
		};
		let ShowCheckboxes = Cx.global::<crate::settings::Settings>().show_checkboxes;
		let CornerCheck = (ShowCheckboxes && !RenamingHere).then(|| self.selection_check(Vi, Selected, "cellgrp", &P, Cx));
		let RenameInput = self.renaming.as_ref().filter(|(I, _)| *I == Ei).map(|(_, Inp)| Inp.clone());
		let Base = div()
			.relative()
			.overflow_hidden()
			.rounded(px(4.))
			.child(div().size_full().when(Dim, |D| D.opacity(0.6)).child(Visual))
			.when(Cat == Category::Video, |D| {
				D.child(
					div()
						.absolute()
						.left(px(6.))
						.bottom(px(6.))
						.size(px(22.))
						.rounded_full()
						.bg(gpui::black().opacity(0.55))
						.flex()
						.items_center()
						.justify_center()
						.child(Icon::new(L::Play).size(icon::XS).text_color(Hsla::white())),
				)
			})
			.when(Selected && !RenamingHere, |D| D.child(div().absolute().inset_0().rounded(px(4.)).border_2().border_color(P.accent).bg(photo_wash(theme::selected_item(&P, Cx)))))
			.when_some(RenameInput, |D, Inp| {
				D.child(
					rename_frame(P.card_bg, P.accent)
						.absolute()
						.left_0()
						.right_0()
						.bottom_0()
						.h(RENAME_SLOT)
						.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
						.on_mouse_down_out(Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.commit_rename_if_open(Window, Cx)))
						.child(Inp.render_single(RenameSize::caption(), px(0.))),
				)
			});
		let A11y = {
			let E = &self.entries[Ei as usize];
			let Ext = ExtDisplay::from_settings(Cx.global::<crate::settings::Settings>());
			(crate::rtl::display_text(&self.row_label(E, Ext, self.renamed.as_ref())), G.a11y.then(|| a11y_item_description(E, None)))
		};
		self.finish_cell(Base, Vi, Ei, Part, G, CornerCheck, true, RenamingHere, A11y, Cx).flex_shrink_0()

	}

	#[allow(clippy::too_many_arguments)]
	fn finish_cell(&self, Base: Div, Vi: usize, Ei: u32, Part: Option<usize>, G: &GridCellCtx, CornerCheck: Option<Stateful<Div>>, MarkInCorner: bool, RenamingHere: bool, A11y: (String, Option<String>), Cx: &mut Context<Self>) -> Stateful<Div> {

		let GridCellCtx { hover_select: HoverSelect, p: P, tile_w: TileW, row_h: RowH, hover: Hover, .. } = *G;
		let E = &self.entries[Ei as usize];
		let Selected = self.selected.contains(&Ei);
		let IsCursor = self.cursor == Some(Vi);
		let CompareMark = MarkInCorner.then(|| G.compare_marks.as_ref().and_then(|M| self.compare_mark_of(M, Ei)).map(|M| compare::badge(M, Vi))).flatten();
		let Cell = Base
			.id(("cell", Vi))
			.role(Role::ListBoxOption)
			.aria_label(A11y.0)
			.when_some(A11y.1, |D, Description| D.aria_description(Description))
			.aria_selected(Selected)
			.when(IsCursor, |D| D.aria_active_descendant())
			.group("cellgrp")
			.when(hand_cursor(Cx.global::<crate::settings::Settings>().single_click, E.is_dir()), |D| D.cursor_pointer())
			.w(TileW)
			.h(RowH - px(4.))
			.when_some(CornerCheck, |D, c| D.relative().child(div().absolute().top(px(5.)).left(px(5.)).child(c)))
			.when_some(CompareMark, |D, M| D.relative().child(div().absolute().top(px(5.)).right(px(5.)).child(M)))
			.rounded(theme::RADIUS)
			.when(Selected && !RenamingHere, |D| D.bg(theme::selected_item(&P, Cx)).border_1().border_color(P.selection_border))
			.when(Selected && RenamingHere, |D| D.bg(theme::selected_item(&P, Cx)).border_1().border_color(transparent_black()))
			.when(!Selected, |D| D.border_1().border_color(transparent_black()))
			.when(IsCursor && self.focus_walk && !RenamingHere, |D| {
				D.when(Selected, |D| D.bg(focus_walk_fill(&P))).relative().child(focus_ring(&P, theme::RADIUS))
			})
			.when_some(G.heat_now.filter(|_| !Selected).and_then(|Now| entry_heat(E, Now, P.dark)), |D, H| D.bg(H))
			.when(!Selected && Part.is_none(), |D| D.hover(|S| S.bg(Hover)))
			.when(!Selected && Part.is_some() && self.grid_hover.is_some_and(|(H, _)| H == Vi), |D| D.bg(Hover))
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| This.on_row_mouse_down(Vi, Ev, Window, Cx)),
			)
			.on_mouse_up(MouseButton::Left, Cx.listener(move |This, Ev: &MouseUpEvent, _, Cx| This.on_row_mouse_up(Vi, Ev, Cx)))
			.on_mouse_down(
				MouseButton::Right,
				Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| This.on_row_right_down(Vi, Ev.position, Window, Cx)),
			)
			.on_mouse_down(MouseButton::Middle, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| This.middle_open(Vi, Ev.modifiers.shift, Ev.position, Cx)))
			.when_some(self.path_of(Ei), |D, path| file_drop_target(D, path, E.is_dir(), &P, Some(Cx.entity().downgrade())))
			.on_hover(Cx.listener(move |This, On: &bool, Window, Cx| {
				let Sliced = Part.is_some();
				This.cell_hover(Vi, *On, Sliced, HoverSelect, Window, Cx);
			}));
		Cell

	}

	fn select_all_check(&self, P: &Palette, Cx: &mut Context<Self>) -> Stateful<Div> {

		let All = !self.visible.is_empty() && self.selected.len() >= self.visible.len() && self.visible.iter().all(|I| self.selected.contains(I));
		let some = !All && !self.selected.is_empty();
		div()
			.id("chk-all")
			.size(px(16.))
			.flex_shrink_0()
			.flex()
			.items_center()
			.justify_center()
			.rounded(px(4.))
			.border_1()
			.when(All || some, |D| D.bg(P.accent).border_color(P.accent))
			.when(!All && !some, |D| D.bg(P.card_bg).border_color(P.text_tertiary))
			.when(All, |D| D.child(Icon::new(L::Check).size(px(11.)).text_color(P.accent_text)))
			.when(some, |D| D.child(Icon::new(L::Minus).size(px(11.)).text_color(P.accent_text)))
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(move |This, _: &MouseDownEvent, _, Cx| {
					Cx.stop_propagation();
					if All {
						This.select_no_items(Cx);
					} else {
						This.select_all_items(Cx);
					}
				}),
			)
			.on_mouse_up(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())

	}

	fn selection_check(&self, Vi: usize, Selected: bool, Group: &'static str, P: &Palette, Cx: &mut Context<Self>) -> Stateful<Div> {
		div()
			.id(("chk", Vi))
			.size(px(16.))
			.flex_shrink_0()
			.flex()
			.items_center()
			.justify_center()
			.rounded(px(4.))
			.border_1()
			.when(Selected, |D| D.bg(P.accent).border_color(P.accent))
			.when(!Selected, |D| D.bg(P.card_bg).border_color(P.text_tertiary).invisible().group_hover(Group, |S| S.visible()))
			.when(Selected, |D| D.child(Icon::new(L::Check).size(px(11.)).text_color(P.accent_text)))
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(move |This, _: &MouseDownEvent, _, Cx| {
					Cx.stop_propagation();
					let Some(&Ei) = This.visible.get(Vi) else { return };
					if !This.selected.remove(&Ei) {
						This.selected.insert(Ei);
					}
					This.bump_selection();
					This.cursor = Some(Vi);
					This.anchor = Some(Vi);
					This.drag_origin = None;
					This.first_click = None;
					Cx.notify();
				}),
			)
			.on_mouse_up(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
	}

	fn on_row_mouse_down(&mut self, Vi: usize, Ev: &MouseDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		Cx.stop_propagation();
		crate::hover_tip::press(Cx);
		crate::flip_tiles::stop(Cx);
		crate::sound_tiles::stop(Cx);
		fw_win::press_activate::press_on_item();
		let OnName = std::mem::take(&mut self.name_hit);
		let OnIcon = std::mem::take(&mut self.icon_hit);
		let OnText = std::mem::take(&mut self.text_hit);
		let WasRenaming = self.renaming.is_some();
		let HadFocus = Window.is_window_active() && self.focus.is_focused(Window);
		let WasOnly = self.visible.get(Vi).is_some_and(|Ei| self.selected.len() == 1 && self.selected.contains(Ei));
		let WasSelected = self.visible.get(Vi).is_some_and(|Ei| self.selected.contains(Ei));
		self.slow_click = None;
		self.hover_pick = None;
		self.commit_rename_if_open(Window, Cx);
		Window.focus(&self.focus, Cx);
		let Some(&Ei) = self.visible.get(Vi) else { return };
		let Plain = !Ev.modifiers.control && !Ev.modifiers.shift;
		let Single = self.opens_on_single_click(Ei, Cx);
		let Name = self.entries[Ei as usize].name.clone();
		let Second = is_second_click(Ev.click_count);
		let Double = Second && completes_double(self.first_click.as_ref(), self.load_serial, Some(&Name));
		self.first_click = (!Second).then(|| FirstClick { load: self.load_serial, name: Some(Name) });
		if !Second {
			self.col_pick = None;
		}
		if Second && !Double {
			self.finish_col_pick(Cx);
			return;
		}
		if Plain && Double && Ev.modifiers.alt {
			self.select_only(Vi);
			self.properties(Cx);
			return;
		}
		let Folderish = self.path_of(Ei).is_some_and(|P| self.entries[Ei as usize].is_dir() || is_lnk(&P));
		match ctrl_double_action(Cx.global::<crate::settings::Settings>().ctrl_double_new_tab, Ev.modifiers.control, Double, self.picking, Folderish) {
			CtrlDouble::NewTab => {
				self.middle_open(Vi, Ev.modifiers.shift, Ev.position, Cx);
				return;
			}
			CtrlDouble::OpenEntry => {
				self.select_only(Vi);
				self.open_entry(Ei, Cx);
				return;
			}
			CtrlDouble::Ordinary => {}
		}
		if Plain && Double {
			if !Single {
				self.select_only(Vi);
				self.open_entry(Ei, Cx);
			}
			return;
		}
		if Ev.modifiers.shift && Ev.modifiers.control {
			let Anchor = self.anchor.unwrap_or(Vi);
			self.focus_walk = false;
			self.cursor = Some(add_between(&mut self.selected, &self.visible, Anchor, Vi));
			self.bump_selection();
			self.anchor = Some(Anchor);
			self.reveal_item(Vi);
		} else if Ev.modifiers.shift {
			let Anchor = self.anchor.unwrap_or(Vi);
			self.select_range(Anchor, Vi);
			self.anchor = Some(Anchor);
			self.reveal_item(Vi);
		}
		let mut OnRelease = Release::Nothing;
		if Ev.modifiers.shift {
		} else if Ev.modifiers.control {
			if self.selected.contains(&Ei) {
				OnRelease = Release::Deselect(Ei);
			} else {
				self.selected.insert(Ei);
				self.bump_selection();
			}
			self.cursor = Some(Vi);
			self.anchor = Some(Vi);
			self.focus_walk = false;
			self.reveal_item(Vi);
		} else if !self.selected.contains(&Ei) {
			self.select_only(Vi);
			self.reveal_item(Vi);
		} else {
			self.cursor = Some(Vi);
			self.focus_walk = false;
			self.reveal_item(Vi);
			if self.selected.len() > 1 {
				OnRelease = Release::SelectOnly;
			}
		}
		let Band = row_press_band(self.view_mode, OnName || OnIcon || OnText, WasSelected, Cx.global::<crate::settings::Settings>().row_selection_box, Plain);
		self.drag_origin = Some(RowPress { origin: Ev.position, item: Ei, open_on_release: Plain && Single && !Second, on_release: OnRelease, band: Band });
		if Plain && !Single && Ev.click_count == 1 && OnName && WasOnly && HadFocus && !WasRenaming {
			self.arm_slow_click(Ei, Cx);
		}
		Cx.notify();

	}

	fn opens_on_single_click(&self, Ei: u32, Cx: &App) -> bool {
		hand_cursor(Cx.global::<crate::settings::Settings>().single_click, self.entries[Ei as usize].is_dir())
	}

	fn on_row_mouse_up(&mut self, Vi: usize, Ev: &MouseUpEvent, Cx: &mut Context<Self>) {

		let Some(&Ei) = self.visible.get(Vi) else { return };
		if let Some(Release) = self.drag_origin.as_ref().map(|Press| Press.on_release) {
			match Release {
				Release::Deselect(E) if E == Ei => {
					self.selected.remove(&Ei);
					self.bump_selection();
					Cx.notify();
				}
				Release::SelectOnly if self.cursor == Some(Vi) => {
					self.select_only(Vi);
					Cx.notify();
				}
				_ => {}
			}
		}
		if self.drag_origin.as_ref().is_some_and(|Press| Press.open_on_release)
			&& !Ev.modifiers.control && !Ev.modifiers.shift
			&& completes_double(self.first_click.as_ref(), self.load_serial, Some(&self.entries[Ei as usize].name))
		{
			self.drag_origin = None;
			self.select_only(Vi);
			self.open_entry(Ei, Cx);
		}

	}

	fn item_hover(&mut self, Vi: usize, On: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		self.menu_prefetch_hover(Vi, On, Cx);
		if !On {
			self.sync_row_left(Vi);
			match self.visible.get(Vi).map(|&Ei| (self.path_of(Ei), self.entries[Ei as usize].name.to_string())) {
				Some((path, Name)) => {
					let KeyName = path.as_ref().map(|P| P.to_string_lossy().into_owned()).unwrap_or(Name);
					crate::hover_tip::hover_leave((crate::look::window::hwnd_of(Window), KeyName), Cx);
				}
				None => crate::hover_tip::hover(None, Cx),
			}
			if let Some(&Ei) = self.visible.get(Vi)
				&& let Some(path) = self.path_of(Ei)
				&& self.hover_detail_target.as_ref().is_some_and(|(Target, _)| Target == &path)
			{
				self.hover_detail_target = None;
				self.hover_detail_serial += 1;
				self.stop_hover_walk(&path);
			}
			return;
		}
		let Some(&Ei) = self.visible.get(Vi) else { return };
		let path = self.path_of(Ei);
		let S = Cx.global::<crate::settings::Settings>();
		if S.item_hover_details && !crate::fluent_menu::is_open(Cx) && !self.native_menu && !self.pointer_away && self.renaming.is_none() && !self.sync_icon_pointed(Vi) {
			let entry = self.entries[Ei as usize].clone();
			let FolderSize = path.as_ref().filter(|_| entry.is_dir()).and_then(|P| self.hover_size_text(P, Cx));
			let Media: HoverMedia = path
				.as_ref()
				.and_then(|P| hover_media_kept(&hover_media_cache().lock(), P, (entry.modified_ms, entry.size)))
				.map(|M| (*M).clone())
				.unwrap_or_default();
			let Git = self.git_state_of(Ei);
			let OwnerHwnd = crate::look::window::hwnd_of(Window);
			let Scale = Window.scale_factor();
			let Display = Window.display(Cx).map(|D| D.id());
			let Work = Window
				.display(Cx)
				.map(|D| {
					let B = D.bounds();
					fw_win::dock::layout::Rect {
						left: (f32::from(B.origin.x) * Scale).round() as i32,
						top: (f32::from(B.origin.y) * Scale).round() as i32,
						right: ((f32::from(B.origin.x) + f32::from(B.size.width)) * Scale).round() as i32,
						bottom: ((f32::from(B.origin.y) + f32::from(B.size.height)) * Scale).round() as i32,
					}
				})
				.unwrap_or_else(|| fw_win::dock::layout::Rect { left: 0, top: 0, right: 1920, bottom: 1080 });
			let Dark = Palette::for_window(Window).dark;
			let KeyName = path.as_ref().map(|P| P.to_string_lossy().into_owned()).unwrap_or_else(|| entry.name.to_string());
			let Key = (OwnerHwnd, KeyName);
			let Measure = (entry.is_dir() && self.hover_measures(Cx)).then(|| Cx.entity().downgrade());
			let Data = crate::hover_tip::ItemTipData {
				measure: Measure,
				entry,
				path: path.clone(),
				folder_size: FolderSize,
				media: Media,
				git: Git,
				dark: Dark,
				owner_hwnd: OwnerHwnd,
				scale: Scale,
				work: Work,
				display: Display,
			};
			crate::hover_tip::hover(Some((Key, Data)), Cx);
		}
		let Some(path) = path else { return };
		if self.hover_detail_target.as_ref().is_some_and(|(Target, _)| Target == &path) {
			return;
		}
		self.hover_detail_serial += 1;
		let Serial = self.hover_detail_serial;
		if let Some(Prev) = self.hover_walk.clone() {
			self.stop_hover_walk(&Prev);
		}
		self.hover_detail_target = Some((path.clone(), Serial));
		if self.entries[Ei as usize].is_dir() {
			return;
		}
		let entry = &self.entries[Ei as usize];
		let Stamp: HoverStamp = (entry.modified_ms, entry.size);
		if entry.is_cloud_placeholder()
			|| !(matches!(
				icons::category(entry),
				Category::Image | Category::Video | Category::Audio | Category::Pdf | Category::Document | Category::Spreadsheet
			) || crate::look::viewers::info::is_pe_ext(&path))
			|| hover_media_kept(&hover_media_cache().lock(), &path, Stamp).is_some()
		{
			return;
		}
		{
			let mut pending = hover_media_pending().lock();
			if pending.len() >= 4 || !pending.insert(path.clone()) {
				return;
			}
		}
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Duration::from_millis(160)).await;
			let Active = This
				.update(Cx, |View, _| View.hover_detail_target.as_ref().is_some_and(|(Target, Current)| Target == &path && *Current == Serial))
				.unwrap_or(false);
			if !Active {
				hover_media_pending().lock().remove(&path);
				return;
			}
			let QueryPath = path.clone();
			let Media = Cx.background_spawn(async move { read_hover_media(&QueryPath) }).await;
			let MediaForTip = Media.clone();
			{
				let mut Cache = hover_media_cache().lock();
				if Cache.len() >= 512 {
					Cache.clear();
				}
				Cache.insert(path.clone(), (Stamp, Arc::new(Media)));
			}
			hover_media_pending().lock().remove(&path);
			let _ = This.update(Cx, |View, Cx| {
				crate::hover_tip::update_media(&path, MediaForTip, Cx);
				if View.hover_detail_target.as_ref().is_some_and(|(Target, Current)| Target == &path && *Current == Serial) {
					Cx.notify();
				}
			});
		})
		.detach();

	}

	pub(crate) fn hover_card_opened(&mut self, path: &Path, Cx: &mut Context<Self>) {

		let On = self.hover_detail_target.as_ref().is_some_and(|(t, _)| t == path);
		if !On || !self.hover_measures(Cx) || !hover_wants_size(self.folder_sizes.get(path).copied()) {
			return;
		}
		if crate::archive_view::is_browsable_path_by_name(path) {
			return;
		}
		self.folder_sizes.remove(path);
		self.hover_walk = Some(path.to_path_buf());
		self.folder_size(path.to_path_buf(), Cx);
		Cx.notify();

	}

	pub(crate) fn hover_card_closed(&mut self, path: &Path, _cx: &mut Context<Self>) {
		self.stop_hover_walk(path);
	}

	fn stop_hover_walk(&mut self, path: &Path) {

		if self.hover_walk.as_deref() != Some(path) {
			return;
		}
		self.hover_walk = None;
		if !matches!(self.folder_sizes.get(path), Some(DirSize::Partial(_))) {
			return;
		}
		self.size_queue.retain(|D| D != path);
		let Alone = self.size_batches.iter().position(|(_, Dirs)| Dirs.len() == 1 && Dirs[0] == path);
		if let Some(I) = Alone {
			self.size_batches.remove(I).0.cancel();
		} else if self.size_batches.iter().any(|(_, Dirs)| Dirs.iter().any(|D| D == path)) {
			return;
		}
		self.folder_sizes.remove(path);

	}

	fn cell_hover(&mut self, Vi: usize, On: bool, Sliced: bool, HoverSelect: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		self.flip_hover(Vi, On, Window, Cx);
		self.sound_hover(Vi, On, Window, Cx);
		if !Sliced {
			self.item_hover(Vi, On, Window, Cx);
			if HoverSelect {
				self.hover_row(Vi, On, Cx);
			}
			return;
		}
		let Before = self.grid_hover.map(|H| H.0);
		self.grid_hover = grid_hover_step(self.grid_hover, Vi, On);
		let After = self.grid_hover.map(|H| H.0);
		if Before != After {
			if let Some(B) = Before {
				self.item_hover(B, false, Window, Cx);
			}
			if let Some(A) = After {
				self.item_hover(A, true, Window, Cx);
			}
			if HoverSelect {
				if let Some(B) = Before {
					self.hover_row(B, false, Cx);
				}
				if let Some(A) = After {
					self.hover_row(A, true, Cx);
				}
			}
			Cx.notify();
		}

	}

	fn flip_hover(&self, Vi: usize, On: bool, Window: &Window, Cx: &mut Context<Self>) {

		if !Cx.global::<crate::settings::Settings>().tile_flip || self.grid_style == GridStyle::List {
			return;
		}
		let Some(&Ei) = self.visible.get(Vi) else { return };
		if !crate::flip_tiles::is_video(&self.entries[Ei as usize]) {
			return;
		}
		let Some(path) = self.path_of(Ei).filter(|P| !fw_win::ftp::is_remote(P) && !crate::archive_view::is_browsable_path(P)) else { return };
		if !On {
			crate::flip_tiles::leave(&path, Cx);
		} else if Window.is_window_active() && self.renaming.is_none() {
			crate::flip_tiles::enter(path, f32::from(Window.mouse_position().x), Cx.entity_id(), Cx);
		}

	}

	fn sound_hover(&self, Vi: usize, On: bool, Window: &Window, Cx: &mut Context<Self>) {

		let S = Cx.global::<crate::settings::Settings>();
		if !S.sound_waves || !S.sound_hover_play || self.grid_style == GridStyle::List {
			return;
		}
		let Some(&Ei) = self.visible.get(Vi) else { return };
		if !crate::sound_tiles::is_sound(&self.entries[Ei as usize]) {
			return;
		}
		let Some(path) = self.path_of(Ei) else { return };
		if !On {
			crate::sound_tiles::leave(&path, Cx);
		} else if Window.is_window_active() && self.renaming.is_none() && !QUICK_LOOK_OPEN.load(Ordering::Relaxed) {
			crate::sound_tiles::enter(path, Cx.entity_id(), Cx);
		}

	}

	fn hover_row(&mut self, Vi: usize, On: bool, Cx: &mut Context<Self>) {

		let Some(&Ei) = self.visible.get(Vi) else { return };
		if !On {
			if self.hover_pick.is_some_and(|(E, _)| E == Ei) {
				self.hover_pick = None;
			}
			return;
		}
		if crate::fluent_menu::is_open(Cx) || self.native_menu {
			return;
		}
		self.slow_click_serial += 1;
		let Serial = self.slow_click_serial;
		self.hover_pick = Some((Ei, Serial));
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(hover_time()).await;
			let _ = This.update(Cx, |V, Cx| {
				if V.hover_pick != Some((Ei, Serial)) {
					return;
				}
				V.hover_pick = None;
				let Some(Now) = V.visible.iter().position(|&E| E == Ei) else { return };
				#[cfg(windows)]
				let (Ctrl, Shift, MouseDown) = unsafe {
					use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_LBUTTON, VK_RBUTTON, VK_SHIFT};
					(
						GetKeyState(VK_CONTROL.0 as i32) < 0,
						GetKeyState(VK_SHIFT.0 as i32) < 0,
						GetKeyState(VK_LBUTTON.0 as i32) < 0 || GetKeyState(VK_RBUTTON.0 as i32) < 0,
					)
				};
				#[cfg(not(windows))]
				let (Ctrl, Shift, MouseDown) = (false, false, false);
				let Busy = V.drag_origin.is_some()
					|| V.right_press.is_some()
					|| V.marquee.is_some()
					|| V.renaming.is_some()
					|| V.multi.is_some()
					|| V.native_menu
					|| crate::fluent_menu::is_open(Cx)
					|| MouseDown;
				match hover_select_action(V.selected.contains(&Ei), Busy, Ctrl, Shift) {
					HoverSelect::None => {}
					HoverSelect::Range => {
						let Anchor = V.anchor.unwrap_or(Now);
						V.select_range(Anchor, Now);
						V.anchor = Some(Anchor);
						Cx.notify();
					}
					HoverSelect::Add => {
						if V.selected.insert(Ei) {
							V.bump_selection();
							V.cursor = Some(Now);
							V.anchor = Some(Now);
							Cx.notify();
						}
					}
					HoverSelect::SelectOnly => {
						V.select_only(Now);
						Cx.notify();
					}
				}
			});
		})
		.detach();

	}

	fn pick_in_column(&mut self, Dir: PathBuf, Name: String, IsDir: bool, Cx: &mut Context<Self>) {

		self.col_pick = Some(ColPick { target: Dir.join(&Name), is_dir: IsDir, at: Instant::now() });
		self.first_click = None;
		self.col_carry = self.col_scrolls.get(&Dir).map(|H| H.0.borrow().base_handle.offset().y);
		self.set_reselect(Name);
		self.navigate(Location::Path(Dir), Cx);

	}

	fn finish_col_pick(&mut self, Cx: &mut Context<Self>) -> bool {

		#[cfg(windows)]
		let Wait = std::time::Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u64);
		#[cfg(not(windows))]
		let Wait = std::time::Duration::from_millis(500);
		let Some(Pick) = self.col_pick.take().filter(|P| P.at.elapsed() <= Wait) else { return false };
		if Pick.is_dir {
			self.clear_reselect();
			self.col_carry = None;
			self.navigate(Location::Path(Pick.target), Cx);
		} else if !is_lnk(&Pick.target) && Location::from_saved_search_file(&Pick.target).is_none() {
			open_in_background_sorted(Pick.target, self.sort.key, self.sort.dir == SortDir::Asc, Cx);
		} else {
			let View = Cx.entity();
			open_file_or_link(Pick.target, Cx, move |Loc, Cx| View.update(Cx, |V, Cx| V.navigate(Loc, Cx)));
		}
		true

	}

	fn column_row_click(&mut self, Dir: PathBuf, Name: String, IsDir: bool, Second: bool, Ctrl: bool, Cx: &mut Context<Self>) {
		if Second && Ctrl && IsDir {
			self.col_pick = None;
			Cx.emit(FolderEvent::OpenInNewTab(Location::Path(Dir.join(Name))));
		} else if Second {
			self.finish_col_pick(Cx);
		} else if hand_cursor(Cx.global::<crate::settings::Settings>().single_click, IsDir) {
			self.col_pick = None;
			self.navigate(Location::Path(Dir.join(Name)), Cx);
		} else {
			self.pick_in_column(Dir, Name, IsDir, Cx);
		}
	}

	fn column_empty_press(&mut self, Dir: PathBuf, Ev: &MouseDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		Window.focus(&self.focus, Cx);
		let Second = is_second_click(Ev.click_count);
		let Double = Second && completes_double(self.first_click.as_ref(), self.load_serial, None);
		self.first_click = (!Second).then(|| FirstClick { load: self.load_serial, name: None });
		if !Second {
			self.col_pick = None;
			if Cx.global::<crate::settings::Settings>().column_view_keep_open && is_earlier_column(self.location().path(), &Dir) {
				return;
			}
			self.clear_reselect();
			self.place_back = self.col_scrolls.get(&Dir).map(|H| (Dir.clone(), H.0.borrow().base_handle.offset().y));
			self.col_no_autoselect = Some(Dir.clone());
			self.navigate(Location::Path(Dir), Cx);
		} else if !Double {
			self.finish_col_pick(Cx);
		} else if Cx.global::<crate::settings::Settings>().double_click_up && !(Ev.modifiers.control && Cx.global::<crate::settings::Settings>().ctrl_double_new_tab) {
			self.up(Cx);
		}

	}

	fn arm_slow_click(&mut self, Ei: u32, Cx: &mut Context<Self>) {

		self.slow_click_serial += 1;
		let Serial = self.slow_click_serial;
		self.slow_click = Some((Ei, Serial));
		#[cfg(windows)]
		let Wait = std::time::Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u64);
		#[cfg(not(windows))]
		let Wait = std::time::Duration::from_millis(500);
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Wait).await;
			let _ = This.update(Cx, |V, Cx| {
				if V.slow_click != Some((Ei, Serial)) {
					return;
				}
				V.slow_click = None;
				let Still = V.selected.len() == 1 && V.selected.contains(&Ei) && V.cursor_entry() == Some(Ei);
				if Still && V.renaming.is_none() {
					V.request_rename();
					Cx.notify();
				}
			});
		})
		.detach();

	}

	pub(crate) fn held_text(Text: impl Into<SharedString>, Cx: &Context<Self>) -> Div {
		div()
			.min_w_0()
			.flex_shrink(1.)
			.overflow_hidden()
			.whitespace_nowrap()
			.text_ellipsis()
			.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.text_hit = true))
			.child(Text.into())
	}

	fn on_drag_motion(&mut self, Ev: &MouseMoveEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Press) = &self.drag_origin else { return };
		if Ev.pressed_button != Some(MouseButton::Left) {
			if fw_win::keys::left_button_down() {
				log::warn!("drag: a press on an item was given up: a mouse move came without the left button ({:?}) while the button is down", Ev.pressed_button);
			}
			self.drag_origin = None;
			return;
		}
		let D = Ev.position - Press.origin;
		if let Some(Add) = Press.band.filter(|_| D.x.abs() + D.y.abs() > px(4.)) {
			if !can_marquee(self.error.is_some(), self.visible.len()) {
				self.drag_origin = None;
				return;
			}
			let Start = self.content_point(Press.origin);
			let Base = if Add { self.selected.clone() } else { HashSet::new() };
			let Toggle = Add && Ev.modifiers.control && !Ev.modifiers.shift;
			self.drag_origin = None;
			self.slow_click = None;
			self.hover_pick = None;
			self.marquee = Some(Marquee { start: Start, cur: Start, base: Base, toggle: Toggle });
			self.update_marquee(Ev.position, Cx);
			return;
		}
		if D.x.abs() + D.y.abs() > px(8.) {
			let Grabbed = Press.item;
			self.drag_origin = None;
			self.slow_click = None;
			self.hover_pick = None;
			self.start_drag_out(Grabbed, Window, Cx);
		}

	}

	fn content_point(&self, Pos: Point<Pixels>) -> Point<Pixels> {

		let St = self.scroll.0.borrow();
		let B = St.base_handle.bounds();
		let Off = St.base_handle.offset();
		point(Pos.x - B.origin.x - Off.x, Pos.y - B.origin.y - Off.y)

	}

	fn begin_marquee(&mut self, Ev: &MouseDownEvent, InRow: bool, Cx: &App) {

		if !can_marquee(self.error.is_some(), self.visible.len()) {
			return;
		}
		if !empty_space_starts_box(self.view_mode, InRow, Cx.global::<crate::settings::Settings>().details_box_in_columns) {
			return;
		}
		let P = self.content_point(Ev.position);
		let Base = if Ev.modifiers.control || Ev.modifiers.shift { self.selected.clone() } else { HashSet::new() };
		let Toggle = Ev.modifiers.control && !Ev.modifiers.shift;
		self.marquee = Some(Marquee { start: P, cur: P, base: Base, toggle: Toggle });

	}

	fn marquee_moved(&mut self, Pos: Point<Pixels>, Area: Bounds<Pixels>, Cx: &mut Context<Self>) {

		let (L, t) = (f32::from(Area.origin.x), f32::from(Area.origin.y));
		let (r, B) = (L + f32::from(Area.size.width), t + f32::from(Area.size.height));
		let ((X, Y), Over) = marquee_reach((f32::from(Pos.x), f32::from(Pos.y)), (L, t, r, B));
		self.marquee_at = point(px(X), px(Y));
		self.marquee_over = Over;
		self.update_marquee(self.marquee_at, Cx);
		if Over != 0. && !self.marquee_scrolling {
			self.marquee_scrolling = true;
			const STEP: std::time::Duration = std::time::Duration::from_millis(16);
			Cx.spawn(async move |This, Cx| {
				loop {
					Cx.background_executor().timer(STEP).await;
					if !This.update(Cx, |V, Cx| V.marquee_scroll_step(STEP.as_secs_f32(), Cx)).unwrap_or(false) {
						break;
					}
				}
			})
			.detach();
		}

	}

	fn marquee_scroll_step(&mut self, Secs: f32, Cx: &mut Context<Self>) -> bool {

		if self.marquee.is_none() || self.marquee_over == 0. {
			self.marquee_scrolling = false;
			return false;
		}
		let Base = self.scroll.0.borrow().base_handle.clone();
		let mut O = Base.offset();
		let Y = (O.y - px(marquee_scroll_speed(self.marquee_over) * Secs)).clamp(-Base.max_offset().y, px(0.));
		if Y != O.y {
			O.y = Y;
			Base.set_offset(O);
			self.update_marquee(self.marquee_at, Cx);
		}
		true

	}

	fn update_marquee(&mut self, Pos: Point<Pixels>, Cx: &mut Context<Self>) {

		let Cur = self.content_point(Pos);
		let Some(M) = self.marquee.as_mut() else { return };
		M.cur = Cur;
		let (X0, X1) = (f32::from(M.start.x.min(Cur.x)), f32::from(M.start.x.max(Cur.x)));
		let (Y0, Y1) = (f32::from(M.start.y.min(Cur.y)), f32::from(M.start.y.max(Cur.y)));
		let mut Sel = HashSet::new();
		let n = self.visible.len();
		if n > 0 && (Y1 - Y0 > 2.0 || X1 - X0 > 2.0) {
			match self.view_mode {
				ViewMode::Details => {
					let Pad = 4.0;
					let NamesOnly = Cx.global::<crate::settings::Settings>().details_name_only;
					let Area = Bounds::from_corners(point(px(X0), px(Y0)), point(px(X1), px(Y1)));
					let Rows = if self.grouped() { self.rows.len() } else { n };
					let H = self
						.scroll
						.0
						.borrow()
						.last_item_size
						.map(|S| f32::from(S.contents.height) / (Rows + self.tail).max(1) as f32)
						.filter(|H| *H > 1.0)
						.unwrap_or_else(|| f32::from(self.row_h()));
					if Y1 >= Pad {
						let first = ((Y0 - Pad).max(0.0) / H) as usize;
						let last = (((Y1 - Pad) / H) as usize).min(Rows - 1);
						for r in first..=last.max(first).min(Rows - 1) {
							let Vi = if self.grouped() {
								match self.rows[r] {
									Row::Item(Vi) => Vi,
									Row::Header(..) => continue,
								}
							} else {
								r
							};
							if let Some(&Ei) = self.visible.get(Vi) {
								if !NamesOnly || self.name_targets.get(&Ei).is_some_and(|t| t.touches(Area)) {
									Sel.insert(Ei);
								}
							}
						}
					}
				}
				ViewMode::Columns => {
					let (Pad, H) = (4.0, 28.0);
					if Y1 >= Pad && X1 >= 0.0 && X0 <= f32::from(self.active_column_width()) {
						let first = ((Y0 - Pad).max(0.0) / H) as usize;
						let last = (((Y1 - Pad) / H) as usize).min(n - 1);
						for Vi in first..=last.max(first).min(n - 1) {
							Sel.insert(self.visible[Vi]);
						}
					}
				}
				ViewMode::Grid => {
					let (Pt, Pl) = (8.0, 6.0);
					let Cw = f32::from(self.grid_cell_w(Cx) + GRID_GAP);
					let Rh = f32::from(self.grid_row_h());
					let Cols = self.grid_cols.max(1);
					let ContentsH = self.scroll.0.borrow().last_item_size.map(|S| f32::from(S.contents.height));
					if self.list_rows > 0 {
						let Rows = self.list_rows;
						let Rh = marquee_pitch(ContentsH, Rows, Rh);
						let (Pt, Pl) = (8.0f32, 6.0f32);
						if Y1 >= Pt && X1 >= Pl {
							let R0 = ((Y0 - Pt).max(0.0) / Rh) as usize;
							let R1 = (((Y1 - Pt) / Rh) as usize).min(Rows - 1);
							let (C0, C1) = (self.list_col_at(X0), self.list_col_at(X1));
							for c in C0..=C1 {
								for r in R0..=R1.max(R0) {
									if let Some(&Ei) = self.visible.get(c * Rows + r) {
										Sel.insert(Ei);
									}
								}
							}
						}
					} else if self.photos() && Y1 >= Pt && X1 >= Pl {
						let Layout = self.photo_layout_now();
						for Vi in Layout.hit((Y0 - Pt).max(0.)..(Y1 - Pt), (X0 - Pl).max(0.)..(X1 - Pl)) {
							if let Some(&Ei) = self.visible.get(Vi) {
								Sel.insert(Ei);
							}
						}
					} else if self.grid_grouped() && Y1 >= Pt {
						let Units = self.grid_units_now();
						let Unit = marquee_pitch(ContentsH, Units.0.len() + self.tail, f32::from(self.grid_slices().1));
						let U0 = ((Y0 - Pt).max(0.0) / Unit) as usize;
						let U1 = (((Y1 - Pt) / Unit) as usize).min(Units.0.len().saturating_sub(1));
						let Touched = marquee_cols(X0, X1, Pl, f32::from(self.content_width), Cw, Cols, gpui::layout_rtl());
						for u in U0..=U1 {
							let Some((C0, C1)) = Touched else { break };
							if let Some(GridUnit::Tiles { start: Start, len: Len, .. }) = Units.0.get(u) {
								for c in C0..=C1.min(Len - 1) {
									if let Some(&Ei) = self.visible.get(Start + c) {
										Sel.insert(Ei);
									}
								}
							}
						}
					} else if Y1 >= Pt {
						let Rh = marquee_pitch(ContentsH, n.div_ceil(Cols) + self.tail, Rh);
						let R0 = ((Y0 - Pt).max(0.0) / Rh) as usize;
						let R1 = ((Y1 - Pt) / Rh) as usize;
						let Touched = marquee_cols(X0, X1, Pl, f32::from(self.content_width), Cw, Cols, gpui::layout_rtl());
						for r in R0..=R1 {
							let Some((C0, C1)) = Touched else { break };
							for c in C0..=C1 {
								let Vi = r * Cols + c;
								if Vi < n {
									Sel.insert(self.visible[Vi]);
								}
							}
						}
					}
				}
			}
		}
		if let Some(M) = self.marquee.as_ref() {
			self.selected = marquee_selection(&M.base, Sel, M.toggle);
			self.bump_selection();
		}
		self.focus_walk = false;
		Cx.notify();

	}

	fn render_marquee(&self, P: &Palette) -> Option<AnyElement> {

		let M = self.marquee.as_ref()?;
		let (Off, ListOrigin) = {
			let St = self.scroll.0.borrow();
			(St.base_handle.offset(), St.base_handle.bounds().origin)
		};
		let Shift = if self.view_mode == ViewMode::Columns { ListOrigin - self.content_origin } else { point(px(0.), self.parent_row_h) };
		let X0 = M.start.x.min(M.cur.x) + Off.x + Shift.x;
		let Y0 = M.start.y.min(M.cur.y) + Off.y + Shift.y;
		let w = (M.start.x - M.cur.x).abs();
		let H = (M.start.y - M.cur.y).abs();
		if w < px(3.) && H < px(3.) {
			return None;
		}
		Some(
			div()
				.absolute()
				.top_0()
				.left_0()
				.size_full()
				.overflow_hidden()
				.child(div().absolute().left(X0).top(Y0).w(w).h(H).bg(P.selection).border_1().border_color(P.selection_border))
				.into_any_element(),
		)

	}

	fn render_parent_row(&mut self, P: &Palette, Window: &mut Window, Cx: &mut Context<Self>) -> Option<AnyElement> {

		if !self.has_parent_row(Cx) {
			self.parent_row_h = px(0.);
			return None;
		}
		let H = if self.view_mode == ViewMode::Details { self.row_h() } else { px(28.) };
		self.parent_row_h = H;
		let Focused = self.parent_row_focused(Cx);
		Some(
			h_flex()
				.id("parent-row")
				.flex_shrink_0()
				.h(H)
				.mx(px(6.))
				.px(px(4.))
				.gap_2()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.text_size(crate::settings::list_text_px(Window))
				.text_color(P.text)
				.cursor_pointer()
				.aria_label("..")
				.when(Focused, |D| D.bg(P.selection).border_1().border_color(P.selection_border))
				.when(!Focused, |D| D.hover(|S| S.bg(P.hover)))
				.on_mouse_down(
					MouseButton::Left,
					Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| {
						Cx.stop_propagation();
						Window.focus(&This.focus, Cx);
						This.commit_rename_if_open(Window, Cx);
						let Second = is_second_click(Ev.click_count);
						let Double = Second && completes_double(This.first_click.as_ref(), This.load_serial, Some(".."));
						This.first_click = (!Second).then(|| FirstClick { load: This.load_serial, name: Some(Arc::from("..")) });
						if Double || (!Second && hand_cursor(Cx.global::<crate::settings::Settings>().single_click, true)) {
							This.up(Cx);
						} else {
							This.focus_parent_row(Cx);
						}
					}),
				)
				.on_mouse_down(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
				.child(Icon::new(L::FolderUp).size(icon::MD).text_color(P.accent))
				.child("..")
				.into_any_element(),
		)

	}

	fn on_key_up(&mut self, Ev: &KeyUpEvent, Cx: &mut Context<Self>) {

		if Ev.keystroke.key != "space" {
			return;
		}
		let Some(Pressed) = self.space_hold.take() else { return };
		if Pressed.elapsed() >= std::time::Duration::from_millis(400)
			&& QUICK_LOOK_OPEN.load(Ordering::Relaxed)
			&& crate::look::config::LookSettings::load().look_hold_to_close
		{
			Cx.emit(FolderEvent::QuickLook);
		}

	}

	fn on_typeahead(&mut self, Ev: &KeyDownEvent, Cx: &mut Context<Self>) {

		let M = &Ev.keystroke.modifiers;
		let Altgr = M.control && M.alt;
		if self.view_mode != ViewMode::Columns && M.control && !M.alt && !M.platform && self.renaming.is_none() {
			let Delta = match Ev.keystroke.key.as_str() {
				"down" => Some(self.row_step()),
				"up" => Some(-self.row_step()),
				"left" if self.view_mode == ViewMode::Grid => Some(self.arrow_step(-1)),
				"right" if self.view_mode == ViewMode::Grid => Some(self.arrow_step(1)),
				"home" => Some(isize::MIN / 2),
				"end" => Some(isize::MAX / 2),
				"pagedown" => Some(PAGE_STEP),
				"pageup" => Some(-PAGE_STEP),
				_ => None,
			};
			if let Some(Delta) = Delta {
				self.key_move_with(Delta, true, Cx);
				Cx.stop_propagation();
				return;
			}
		}
		if ((M.control || M.alt) && !Altgr) || M.platform || self.renaming.is_some() {
			return;
		}
		let Now = Instant::now();
		let TcList = self.tc_on && !matches!(self.location(), Location::Home | Location::Settings | Location::DiskUsage(_) | Location::Downloads | Location::WhatsNew);
		if TcList && self.renaming.is_none() && !M.control && !M.alt && !M.platform {
			let Typing = !self.typeahead.0.is_empty() && Now.duration_since(self.typeahead.1) <= std::time::Duration::from_millis(900);
			let Star = Ev.keystroke.key_char.as_deref() == Some("*");
			if !Typing && (Star || (Ev.keystroke.key == "space" && !M.shift) || (Ev.keystroke.key == "f3" && !M.shift)) {
				let Done = Ev.is_held
					|| if Star {
						self.tc_mark_all(Cx)
					} else if Ev.keystroke.key == "space" {
						self.tc_space(Cx)
					} else {
						self.tc_preview(Cx)
					};
				if Done {
					Cx.stop_propagation();
					return;
				}
			}
		}
		if Ev.keystroke.key == "space" && !M.shift && !TcList {
			let Typing = !self.typeahead.0.is_empty() && Now.duration_since(self.typeahead.1) <= std::time::Duration::from_millis(900);
			if !Typing {
				if Ev.is_held {
					Cx.stop_propagation();
					return;
				}
				if self.can_preview() || QUICK_LOOK_OPEN.load(Ordering::Relaxed) {
					self.space_hold = (!QUICK_LOOK_OPEN.load(Ordering::Relaxed)).then_some(Now);
					Cx.emit(FolderEvent::QuickLook);
					Cx.stop_propagation();
				}
				return;
			}
		}
		let Some(Ch) = Ev.keystroke.key_char.as_ref().filter(|c| !c.chars().any(|c| c.is_control())) else { return };
		if self.typed_text(Ch, Now, Cx) {
			Cx.stop_propagation();
		}

	}

	fn typed_text(&mut self, Ch: &str, Now: Instant, Cx: &mut Context<Self>) -> bool {

		let (ToSearch, ToFilter) = {
			let S = Cx.global::<crate::settings::Settings>();
			(S.type_to_search, S.type_to_filter)
		};
		let InShell = matches!(self.location(), Location::Shell { .. });
		if !Ch.is_empty()
			&& let Some(search) = typing_starts_search(ToSearch, ToFilter, self.location().path().is_some(), InShell, self.picking)
		{
			Cx.emit(if search { FolderEvent::StartSearch(Ch.to_string()) } else { FolderEvent::StartFilter(Ch.to_string()) });
			return true;
		}
		if matches!(self.location(), Location::Home) {
			return !Ch.is_empty() && self.home_typeahead(Ch, Now, Cx);
		}
		if Ch.is_empty() || self.visible.is_empty() {
			return false;
		}
		let Fresh = Now.duration_since(self.typeahead.1) > TYPEAHEAD_PAUSE;
		if Fresh {
			self.typeahead.0.clear();
		}
		self.typeahead.0.push_str(&fw_core::entry::fold_case(Ch));
		self.typeahead.1 = Now;
		let Needle = self.typeahead.0.clone();
		let SingleRepeat = Ch.chars().count() == 1 && Needle.chars().count() > 1 && Needle.chars().all(|c| Some(c) == Needle.chars().next());
		let Needle = if SingleRepeat { Needle.chars().next().unwrap().to_string() } else { Needle };
		let n = self.visible.len();
		let Start = match self.cursor {
			Some(c) if Fresh || SingleRepeat => c + 1,
			Some(c) => c,
			None => 0,
		};
		for K in 0..n {
			let Vi = (Start + K) % n;
			let Name = fw_core::entry::fold_case(self.entries[self.visible[Vi] as usize].shown());
			if Name.starts_with(&Needle) {
				self.select_only(Vi);
				self.reveal_item(Vi);
				Cx.notify();
				return true;
			}
		}
		false

	}

	pub fn selection_paths(&self) -> Vec<PathBuf> {

		if matches!(self.location(), Location::Home) && !self.recent_selected.is_empty() {
			return sorted_recent_paths(&self.recent_selected);
		}
		if let Some(P) = self.home_target() {
			return vec![P];
		}
		self.acted_on().into_iter().filter_map(|I| self.path_of(I)).collect()

	}

	#[cfg(windows)]
	pub(crate) fn cloud_target(&self) -> Option<(u64, fw_core::hyperdrive::CloudPath)> {

		let Generation = self.cloud_generation?;
		if self.loading || self.error.is_some() || crate::hyperdrive::transfer::generation() != Some(Generation) {
			return None;
		}
		Some((Generation, fw_core::hyperdrive::CloudPath::parse(self.location().cloud_address()?)?))

	}

	#[cfg(windows)]
	pub(crate) fn cloud_selection(&self) -> Vec<(String, bool)> {
		self.acted_on().into_iter().map(|I| {
			let E = self.entry(I);
			(E.name.to_string(), E.is_dir())
		}).collect()
	}

	pub fn transfer_sources(&self) -> Vec<PathBuf> {

		if let Some(Address) = self.location().cloud_address() {
			let Some(folder) = fw_core::hyperdrive::CloudPath::parse(Address) else { return Vec::new() };
			return self.acted_on().into_iter().filter_map(|I| {
				Some(folder.child(&self.entries.get(I as usize)?.name)?.address())
			}).collect();
		}
		if matches!(self.location(), Location::Shell { .. }) {
			return self
				.acted_on()
				.into_iter()
				.filter_map(|I| self.shell_items.get(I as usize))
				.map(|c| c.fs_path.clone().unwrap_or_else(|| PathBuf::from(&c.parsing)))
				.collect();
		}
		self.selection_paths()

	}

	pub fn marked_paths(&self) -> Vec<PathBuf> {

		let mut V: Vec<u32> = self.selected.iter().copied().collect();
		V.sort_unstable();
		V.into_iter().filter_map(|I| self.path_of(I)).collect()

	}

	pub fn cursor_path(&self) -> Option<PathBuf> {
		self.cursor.and_then(|c| self.visible.get(c)).and_then(|&Ei| self.path_of(Ei))
	}

	pub fn selection_with_kind(&self) -> Vec<(PathBuf, bool)> {
		self.acted_on().into_iter().filter_map(|I| self.path_of(I).map(|P| (P, self.entries[I as usize].is_dir()))).collect()
	}

	#[cfg(windows)]
	pub fn picker_selection_with_kind(&self, Cx: &App) -> Vec<(PathBuf, bool)> {

		if matches!(self.location(), Location::Home) && !self.recent_selected.is_empty() {
			let Items = recent_items_with_kind(&self.places.read(Cx).recent, &self.recent_selected);
			if !Items.is_empty() {
				return Items;
			}
		}
		self.selection_with_kind()

	}

	pub(crate) fn name_selection(&self, Cx: &App) -> Vec<(PathBuf, bool)> {

		if matches!(self.location(), Location::Home) {
			let Some(path) = self.home_selected.clone() else { return Vec::new() };
			let recent = self.places.read(Cx).recent.iter().find(|r| r.target == path);
			return vec![(path, recent.is_none_or(|r| r.is_dir))];
		}
		self.selection_with_kind()

	}

	pub fn selection_shown_with_kind(&self) -> Vec<(PathBuf, bool)> {
		self.visible.iter().filter(|Ei| self.selected.contains(Ei)).filter_map(|&Ei| self.path_of(Ei).map(|P| (P, self.entries[Ei as usize].is_dir()))).collect()
	}

	pub fn item_count(&self) -> usize {
		self.visible.len()
	}

	pub fn selection_summary(&self) -> (usize, u64, bool) {
		self.selection_summary_cache.get_or_compute(self.selection_gen, self.entries_gen, &self.selected, &self.entries)
	}

	pub(super) fn bump_selection(&mut self) {
		self.selection_gen = self.selection_gen.wrapping_add(1);
	}

	fn apply_dir_sizes(&mut self, OnDisk: bool) -> bool {

		if self.folder_sizes.is_empty() {
			return false;
		}
		let mut Changed = false;
		for I in 0..self.entries.len() {
			if !self.entries[I].is_dir() {
				continue;
			}
			let Some(P) = self.path_of(I as u32) else { continue };
			if let Some(DirSize::Done(S)) = self.folder_sizes.get(&P) {
				let B = DirSize::bytes(*S, OnDisk);
				if self.entries[I].size != B {
					Arc::make_mut(&mut self.entries)[I].size = B;
					self.entries_gen += 1;
					Changed = true;
				}
			}
		}
		Changed

	}

	fn resort_for_sizes(&mut self, Cx: &App) {

		let OnDisk = Cx.global::<crate::settings::Settings>().folder_size_on_disk;
		let Anchor = (self.sort.key == SortKey::Size).then(|| self.size_resort_anchor(OnDisk)).flatten();
		if self.apply_dir_sizes(OnDisk) && self.sort.key == SortKey::Size {
			let CursorEi = self.cursor.and_then(|c| self.visible.get(c).copied());
			self.rebuild_visible();
			if let Some(Ei) = CursorEi {
				self.cursor = self.visible.iter().position(|&I| I == Ei);
			}
			if let Some((Ei, FromTop)) = Anchor {
				self.put_row_at(Ei, FromTop);
			}
		}

	}

	fn size_resort_anchor(&self, OnDisk: bool) -> Option<(u32, Pixels)> {

		if self.view_mode != ViewMode::Details || self.grouped() {
			return None;
		}
		let (Y, H) = {
			let St = self.scroll.0.borrow();
			(-St.base_handle.offset().y, St.base_handle.bounds().size.height)
		};
		if Y <= px(0.5) {
			return None;
		}
		let Rh = self.row_h();
		let first = (Y / Rh).ceil() as usize;
		let last = ((Y + H) / Rh).floor() as usize;
		let Settled = |Vi: usize| {
			self.visible.get(Vi).is_some_and(|&Ei| {
				let E = &self.entries[Ei as usize];
				!E.is_dir()
					|| self
						.path_of(Ei)
						.is_some_and(|P| matches!(self.folder_sizes.get(&P), Some(DirSize::Done(s)) if DirSize::bytes(*s, OnDisk) == E.size))
			})
		};
		let Vi = self
			.cursor
			.filter(|&c| c >= first && c < last && self.visible.get(c).is_some_and(|Ei| self.selected.contains(Ei)))
			.or_else(|| {
				let Name = self.back_row.as_deref()?;
				(first..last.min(self.visible.len())).find(|&Vi| *self.entries[self.visible[Vi] as usize].name == *Name)
			})
			.or_else(|| (first..last.min(self.visible.len())).find(|&Vi| Settled(Vi)))
			.unwrap_or(first);
		let Ei = *self.visible.get(Vi)?;
		Some((Ei, Rh * Vi as f32 - Y))

	}

	fn put_row_at(&mut self, Ei: u32, FromTop: Pixels) {

		let Some(Vi) = self.visible.iter().position(|&I| I == Ei) else { return };
		let Y = (self.row_h() * Vi as f32 - FromTop).max(px(0.));
		let Base = self.scroll.0.borrow().base_handle.clone();
		let mut O = Base.offset();
		O.y = -Y;
		Base.set_offset(O);

	}

	fn folder_size(&mut self, P: PathBuf, Cx: &mut Context<Self>) -> DirSize {

		if let Some(V) = self.folder_sizes.get(&P) {
			return *V;
		}
		self.folder_sizes.insert(P.clone(), DirSize::Partial(0));
		if self.size_queue.is_empty() {
			let This = Cx.entity().downgrade();
			Cx.defer(move |Cx| {
				let _ = This.update(Cx, |V, Cx| V.start_size_batch(Cx));
			});
		}
		self.size_queue.push(P);
		DirSize::Partial(0)

	}

	fn measure_all_for_size_sort(&mut self, Cx: &mut Context<Self>) {

		if self.sort.key != SortKey::Size || !(self.folder_sizes_here(Cx) || Cx.global::<crate::settings::Settings>().folder_sizes_everything) {
			return;
		}
		if self.location().path().is_some_and(crate::archive_view::is_browsable_path) {
			return;
		}
		let Dirs: Vec<PathBuf> = (0..self.entries.len()).filter(|&I| self.entries[I].is_dir()).filter_map(|I| self.path_of(I as u32)).collect();
		for D in Dirs {
			self.folder_size(D, Cx);
		}

	}

	pub(crate) fn folder_sizes_here(&self, Cx: &App) -> bool {
		Cx.global::<crate::settings::Settings>().calculate_folder_sizes && self.sizes_allowed_on_this_place(Cx)
	}

	fn sizes_allowed_on_this_place(&self, Cx: &App) -> bool {

		let S = Cx.global::<crate::settings::Settings>();
		if S.folder_sizes_on_network {
			return true;
		}
		let Some(Dir) = self.location().path() else { return true };
		let mut Memo = self.net_place.borrow_mut();
		match &*Memo {
			Some((D, Net)) if D.as_path() == Dir => !*Net,
			_ => {
				let Net = fw_win::drives::is_network_path(Dir);
				*Memo = Some((Dir.to_path_buf(), Net));
				!Net
			}
		}

	}

	fn hover_measures(&self, Cx: &App) -> bool {
		Cx.global::<crate::settings::Settings>().folder_size_on_hover && self.sizes_allowed_on_this_place(Cx)
	}

	fn hover_size_text(&self, path: &Path, Cx: &App) -> Option<String> {

		let S = Cx.global::<crate::settings::Settings>();
		tip_size_text(self.folder_sizes.get(path).copied(), S.folder_size_on_disk, self.hover_measures(Cx))

	}

	fn push_hover_size(&self, Cx: &mut Context<Self>) {

		if !self.hover_measures(Cx) {
			return;
		}
		let Some((path, _)) = self.hover_detail_target.clone() else { return };
		if !self.folder_sizes.contains_key(&path) {
			return;
		}
		let Text = self.hover_size_text(&path, Cx);
		crate::hover_tip::update_folder_size(&path, Text, Cx);

	}

	fn measure_by_hand(&mut self, Dir: PathBuf, Cx: &mut Context<Self>) {

		self.size_walk_only.insert(Dir.clone());
		self.folder_sizes.remove(&Dir);
		self.folder_size(Dir, Cx);
		Cx.notify();

	}

	pub(crate) fn measure_all_folders(&mut self, Cx: &mut Context<Self>) {

		let Dirs: Vec<PathBuf> = (0..self.entries.len()).filter(|&I| self.entries[I].is_dir()).filter_map(|I| self.path_of(I as u32)).collect();
		for Dir in Dirs {
			self.measure_by_hand(Dir, Cx);
		}

	}

	fn start_size_batch(&mut self, Cx: &mut Context<Self>) {

		let Dirs = std::mem::take(&mut self.size_queue);
		if Dirs.is_empty() {
			return;
		}
		let (Everything, WalkUnknown) = (Cx.global::<crate::settings::Settings>().folder_sizes_everything, self.folder_sizes_here(Cx));
		if !Everything {
			self.walk_sizes(Dirs, Cx);
			return;
		}
		let (Walk, Ask): (Vec<PathBuf>, Vec<PathBuf>) = Dirs.into_iter().partition(|D| self.size_walk_only.contains(D));
		if !Walk.is_empty() {
			self.walk_sizes(Walk, Cx);
		}
		if Ask.is_empty() {
			return;
		}
		let Task = Cx.background_executor().spawn(async move {
			let Sizes = fw_win::everything::folder_sizes(&Ask);
			(Ask, Sizes)
		});
		Cx.spawn(async move |This, Cx| {
			let (Ask, Sizes) = Task.await;
			let _ = This.update(Cx, |V, Cx| {
				let mut Unknown = Vec::new();
				for D in Ask {
					if !matches!(V.folder_sizes.get(&D), Some(DirSize::Partial(0))) {
						continue;
					}
					match Sizes.get(&D) {
						Some(&Bytes) => {
							V.folder_sizes.insert(D, DirSize::Done(fw_win::foldersize::FolderSize { bytes: Bytes, ..Default::default() }));
						}
						None if WalkUnknown || V.hover_walk.as_deref() == Some(D.as_path()) => Unknown.push(D),
						None => {
							V.folder_sizes.insert(D, DirSize::Unknown);
						}
					}
				}
				if !Unknown.is_empty() {
					V.walk_sizes(Unknown, Cx);
				}
				V.resort_for_sizes(Cx);
				Cx.notify();
			});
		})
		.detach();

	}

	fn walk_sizes(&mut self, Dirs: Vec<PathBuf>, Cx: &mut Context<Self>) {

		self.size_batches.push((fw_win::foldersize::SizeBatch::start(Dirs.clone()), Dirs));
		if self.size_polling {
			return;
		}
		self.size_polling = true;
		Cx.spawn(async move |This, Cx| {
			let mut Wait = std::time::Duration::from_millis(15);
			loop {
				Cx.background_executor().timer(Wait).await;
				Wait = std::time::Duration::from_millis(100);
				let More = This
					.update(Cx, |V, Cx| {
						let (mut Changed, mut Finished) = (false, false);
						for (B, Dirs) in &V.size_batches {
							for (I, D) in Dirs.iter().enumerate() {
								let Now = DirSize::from(B.state(I));
								if V.folder_sizes.get(D) != Some(&Now) {
									Finished |= matches!(Now, DirSize::Done(_));
									V.folder_sizes.insert(D.clone(), Now);
									Changed = true;
								}
							}
						}
						V.size_batches.retain(|(B, _)| !B.finished());
						if Changed {
							V.push_hover_size(Cx);
							if Finished {
								V.resort_for_sizes(Cx);
							}
							Cx.notify();
						}
						let More = !V.size_batches.is_empty();
						V.size_polling = More;
						More
					})
					.unwrap_or(false);
				if !More {
					break;
				}
			}
		})
		.detach();

	}

	fn type_col_w(&self, Cx: &App) -> Pixels {
		if self.is_search() {
			let Free = f32::from(self.content_width) - 150. - 100. - 40. - self.gutter();
			px(location_width_now(self.location_live, self.col_prefs(Cx).location_width, (Free * 0.45).clamp(160., 460.)))
		} else {
			px(self.col_widths(Cx)[2])
		}
	}

	pub fn is_search(&self) -> bool {
		matches!(self.location(), Location::Search { .. } | Location::Tag(_) | Location::Library { .. })
	}

	pub(crate) fn items_have_paths(&self) -> bool {
		self.is_search() || self.location().path().is_some() || shell_items_have_paths(&self.shell_items)
	}

	pub(crate) fn parent_of(&self, Ei: u32) -> Option<&std::path::Path> {

		if matches!(self.location(), Location::Shell { .. }) {
			return self.shell_items.get(Ei as usize)?.fs_path.as_deref()?.parent();
		}
		match self.parents.get(Ei as usize) {
			Some(P) => Some(P),
			None => self.location().path(),
		}

	}

	pub(crate) fn path_of(&self, Ei: u32) -> Option<PathBuf> {

		if matches!(self.location(), Location::Shell { .. }) {
			return self.shell_items.get(Ei as usize)?.fs_path.clone();
		}
		let Name = &*self.entries.get(Ei as usize)?.name;
		let Dir = self.parent_of(Ei)?;
		if let Some((Old, New)) = &self.renamed
			&& **Old == *Name
		{
			let renamed = Dir.join(&**New);
			if renamed.exists() {
				return Some(renamed);
			}
		}
		Some(Dir.join(Name))

	}

	pub(crate) fn places_pinned_paths(&self, Cx: &App) -> Vec<PathBuf> {
		self.places.read(Cx).pinned.iter().map(|P| P.path.clone()).collect()
	}

	#[cfg(windows)]
	pub(crate) fn has_local_drive(&self, Letter: char, Cx: &App) -> bool {

		use fw_win::drives::DriveKind;
		self.places.read(Cx).drives.iter().any(|D| D.letter.eq_ignore_ascii_case(&Letter)
			&& matches!(D.kind, DriveKind::Fixed | DriveKind::Removable | DriveKind::RamDisk)
			&& !crate::places::is_google_drive_mount(D))

	}

	pub(crate) fn send_to_drives(&self, Cx: &App) -> Vec<(PathBuf, String, fw_ui::IconName)> {

		use fw_win::drives::DriveKind;
		self.places
			.read(Cx)
			.drives
			.iter()
			.filter(|D| matches!(D.kind, DriveKind::Removable | DriveKind::Network))
			.map(|D| (D.root.clone(), places::drive_name(D), places::drive_icon(D)))
			.collect()

	}

	pub(crate) fn refresh_places(&self, Cx: &mut Context<Self>) {
		self.places.update(Cx, |P, Cx| P.refresh(Cx));
	}

	fn drive_root(&self, Ei: u32) -> Option<&Path> {

		if !matches!(self.location(), Location::Shell { .. }) {
			return None;
		}
		let path = self.shell_items.get(Ei as usize)?.fs_path.as_deref()?;
		is_drive_root(path).then_some(path)

	}

	fn row_picture(&self, Icons: &icons::RowIcons, Ei: u32, AnimatedRow: Option<usize>, Cx: &mut Context<Self>) -> AnyElement {
		self.drive_root(Ei)
			.and_then(|Root| Icons.drive(&self.images, Root, Cx))
			.unwrap_or_else(|| Icons.render(&self.images, self.parent_of(Ei), &self.entries[Ei as usize], AnimatedRow, Cx))
	}

	pub(crate) fn row_icon_of(&self, path: &Path, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Ei = self.selected.iter().copied().find(|&I| self.path_of(I).as_deref() == Some(path))?;
		let E = self.entries.get(Ei as usize)?;
		let D = self.parent_of(Ei)?.to_path_buf();
		self.images.update(Cx, |c, Cx| c.icon(&D, E, Cx))

	}

	#[cfg(windows)]
	pub(crate) fn cloud_file(&self) -> Option<(u64, u64, fw_core::hyperdrive::CloudPath, Option<u64>, Entry)> {

		if self.picking { return None; }
		let (Service, folder) = self.cloud_target()?;
		let E = self.entries.get(self.cursor_entry()? as usize).filter(|E| !E.is_dir())?;
		let Size = (!self.cloud_unknown_sizes.contains(E.name.as_ref())).then_some(E.size);
		Some((Service, self.generation, folder.child(&E.name)?, Size, E.clone()))

	}

	pub(crate) fn device_file(&self) -> Option<(String, Option<u64>, Entry)> {

		if self.picking || !matches!(self.location(), Location::Shell { .. }) { return None; }
		let Ei = self.cursor_entry()?;
		let item = self.shell_items.get(Ei as usize).filter(|c| !c.is_folder && c.fs_path.is_none())?;
		Some((item.parsing.clone(), item.size, self.entries.get(Ei as usize)?.clone()))

	}

	pub(crate) fn can_preview(&self) -> bool {

		#[cfg(windows)]
		if self.location().cloud_address().is_some() { return self.cloud_file().is_some(); }
		self.preview_target().is_some()

	}

	pub fn preview_target(&self) -> Option<(PathBuf, Entry)> {

		if matches!(self.location(), Location::Home) {
			let path = self.home_selected.clone()?;
			let Name = path.file_name()?.to_string_lossy().into_owned();
			return Some((path, Entry::new(&Name, fw_core::EntryKind::File, 0, 0, 0, 0)));
		}
		let Ei = self.cursor_entry().or_else(|| {
			let row = selected_picture_row(&self.visible, &self.selected, &self.entries)?;
			self.visible.get(row).copied()
		})?;
		let E = self.entries.get(Ei as usize)?;
		let mut E = E.clone();
		if let Some((Old, New)) = &self.renamed
			&& *E.name == **Old
		{
			E.name = New.clone();
		}
		Some((self.path_of(Ei)?, E))

	}

	pub(crate) fn entry(&self, Ei: u32) -> &Entry {
		&self.entries[Ei as usize]
	}

	pub(crate) fn cursor_entry(&self) -> Option<u32> {
		self.cursor
			.and_then(|c| self.visible.get(c).copied())
			.filter(|Ei| self.focus_walk || self.selected.contains(Ei))
			.or_else(|| (self.selected.len() == 1).then(|| *self.selected.iter().next().unwrap()))
	}

	pub(crate) fn uses_multiline_rename(&self) -> bool {
		self.view_mode == ViewMode::Grid && self.grid_style == GridStyle::Tiles
	}

	pub(crate) fn grid_rename_max_rows(&mut self) -> usize {

		self.rename_rows = grid_rename_max_rows_for(extra_name_lines(), 0., self.name_line);
		self.rename_rows

	}

	pub(crate) fn set_renaming(
		&mut self,
		r: Option<(u32, RenameInput)>,
		Sub: Option<Subscription>,
	) {

		self.renaming = r;
		self._rename_sub = Sub;

	}

	pub(crate) fn select_when_listed(&mut self, Names: Vec<String>, Cx: &mut Context<Self>) {

		if Names.is_empty() {
			return;
		}
		self.reselect_many = Some((Names, Instant::now() + std::time::Duration::from_secs(6)));
		self.soft_reload(Cx);

	}

	pub(crate) fn show_location(&mut self, Target: &std::path::Path, Cx: &mut Context<Self>) {

		let (Some(Parent), Some(Name)) = (Target.parent(), Target.file_name()) else { return };
		let (Name, Loc) = (Name.to_string_lossy().into_owned(), Location::Path(Parent.to_path_buf()));
		match location_way(key_held(VK_CONTROL), key_held(VK_SHIFT)) {
			LocationWay::Here => {
				self.set_reselect(Name);
				self.navigate(Loc, Cx);
			}
			LocationWay::NewTab => Cx.emit(FolderEvent::OpenInNewTabSelecting(Loc, Name)),
			LocationWay::NewWindow => crate::dock::actions::run_foldwick(crate::dock::actions::show_in_folder_args(Target)),
		}

	}

	pub(crate) fn set_reselect(&mut self, Name: String) {

		if matches!(self.location(), Location::Home) && Path::new(&Name).is_absolute() {
			self.home_tile = None;
			self.home_selected = Some(PathBuf::from(Name));
			return;
		}
		self.reselect = Some(Name);
		self.reselect_renamed = false;

	}

	pub(crate) fn set_reselect_renamed(&mut self, Name: String) {

		self.reselect = Some(Name);
		self.reselect_renamed = true;

	}

	pub(crate) fn select_now(&mut self, Name: String, Cx: &mut Context<Self>) {

		self.set_reselect(Name);
		if !self.loading {
			self.apply_reselect(Cx);
		}
		Cx.notify();

	}

	pub(crate) fn clear_reselect(&mut self) {

		self.reselect = None;
		self.rename_after_load = false;
		self.menu_after_load = None;

	}

	fn menu_in_column(&mut self, Dir: PathBuf, Name: String, Window: &mut Window, Cx: &mut Context<Self>) {

		self.col_pick = None;
		self.col_carry = self.col_scrolls.get(&Dir).map(|H| H.0.borrow().base_handle.offset().y);
		self.menu_after_load = Some(Window.window_handle());
		self.set_reselect(Name);
		self.navigate(Location::Path(Dir), Cx);

	}

	fn background_menu_in_column(&mut self, Dir: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		Window.focus(&self.focus, Cx);
		self.col_pick = None;
		self.clear_reselect();
		self.place_back = self.col_scrolls.get(&Dir).map(|H| (Dir.clone(), H.0.borrow().base_handle.offset().y));
		self.col_no_autoselect = Some(Dir.clone());
		self.bg_menu_after_load = Some((Dir.clone(), Window.window_handle()));
		self.navigate(Location::Path(Dir), Cx);

	}

	pub(crate) fn show_renamed(&mut self, Old: &str, New: &str) {
		self.renamed = Some((Old.into(), New.into()));
	}

	pub(crate) fn rename_failed(&mut self, Cx: &mut Context<Self>) {

		self.clear_reselect();
		if self.renamed.take().is_some() {
			Cx.notify();
		}

	}

	pub(crate) fn is_picking(&self) -> bool {
		self.picking
	}

	pub(crate) fn set_picking(&mut self, Patterns: String, FoldersOnly: bool, Cx: &mut Context<Self>) {

		self.picking = true;
		if self.filter.patterns != Patterns || self.filter.folders_only != FoldersOnly {
			self.filter.patterns = Patterns;
			self.filter.folders_only = FoldersOnly;
			self.rebuild_visible();
			Cx.notify();
		}

	}

	pub(crate) fn request_rename(&mut self) {
		self.pending_rename = true;
	}

	pub(crate) fn expect_new_item(&mut self, Name: Option<String>, OpenRename: bool, Cx: &mut Context<Self>) {
		if let Some(n) = Name {
			self.reselect = Some(n);
			self.rename_after_load = OpenRename;
			self.soft_reload(Cx);
		}
	}

	pub(crate) fn expect_new_item_listed(&mut self, Name: String, OpenRename: bool) {

		self.set_reselect(Name);
		self.rename_after_load = OpenRename;

	}

	fn begin_autoscroll(&mut self, At: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.autoscroll.take().is_some() {
			Cx.notify();
			return;
		}
		let Handle = match self.location() {
			Location::Settings | Location::WhatsNew => self.settings_scroll.clone(),
			Location::Home | Location::DiskUsage(_) | Location::Downloads | Location::RecycleBin => return,
			_ if self.view_mode == ViewMode::Columns => return,
			_ => self.scroll.0.borrow().base_handle.clone(),
		};
		if Handle.max_offset().y <= px(0.) {
			return;
		}
		Cx.stop_propagation();
		self.autoscroll = Some(AutoScroll { anchor: At, handle: Handle, began: Instant::now(), last: Instant::now() });
		Cx.notify();
		self.autoscroll_next_frame(Window, Cx);

	}

	fn autoscroll_next_frame(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {
		Cx.on_next_frame(Window, |This, Window, Cx| {
			if This.autoscroll_tick(Window, Cx) {
				This.autoscroll_next_frame(Window, Cx);
			}
		});
	}

	fn ring_drag_move(&mut self, At: Point<Pixels>, Paths: &[PathBuf], Enabled: bool) -> (bool, bool, Option<u64>) {

		use crate::convert_ring as cr;
		let Dir = self.current_dir();
		let r = &mut self.ring;
		r.seen = Some(Instant::now());
		if let Some(Ring) = r.open.as_mut() {
			let D = At - Ring.center;
			match cr::hit(f32::from(D.x), f32::from(D.y), Ring.targets.len()) {
				None => {
					r.end();
					r.seen = Some(Instant::now());
					return (false, true, None);
				}
				Some(H) => {
					let Changed = Ring.hot != H;
					if Changed {
						Ring.hot = H;
						Ring.hot_since = Instant::now();
					}
					gpui_platform_windows::dnd_hint::set(if H.is_some() { gpui_platform_windows::dnd_hint::COPY } else { gpui_platform_windows::dnd_hint::NONE });
					return (true, Changed, None);
				}
			}
		}
		if !Enabled {
			return (false, false, None);
		}
		let Same = r.paths.as_ref().is_some_and(|(P, _)| P.len() == Paths.len() && P.first() == Paths.first());
		if !Same {
			let Here = Dir.as_deref().is_some_and(|D| !Paths.is_empty() && Paths.iter().all(|P| P.parent() == Some(D)))
				&& !crate::archive_view::dropped_from_inside(Paths);
			r.paths = Some((std::rc::Rc::new(Paths.to_vec()), Here));
			r.rest = None;
		}
		if !r.paths.as_ref().is_some_and(|(_, Here)| *Here) || r.rest.is_some_and(|(P, _)| cr::still(P, At)) {
			return (false, false, None);
		}
		r.serial += 1;
		r.rest = Some((At, r.serial));
		(false, false, Some(r.serial))

	}

	fn ring_open(&mut self, Serial: u64, Cx: &mut Context<Self>) {

		use crate::convert_ring as cr;
		let r = &mut self.ring;
		let Some((Center, S)) = r.rest else { return };
		if S != Serial || r.open.is_some() || !Cx.has_active_drag() || r.seen.is_none_or(|t| t.elapsed() > cr::QUIET) {
			return;
		}
		if r.target_blocks_open(Instant::now()) {
			r.rest = None;
			return;
		}
		let Some((Paths, true)) = r.paths.clone() else { return };
		let mut Targets = cr::targets_of(crate::ctx_menu::convert_rows(&Paths).unwrap_or_default());
		Targets.truncate(cr::MAX_TARGETS);
		if Targets.is_empty() {
			return;
		}
		let Center = cr::fit_center(Center + self.content_origin, self.viewport, Targets.len()) - self.content_origin;
		let r = &mut self.ring;
		r.show(cr::Ring::new(Center, Targets, Serial, cr::Mode::Drag));
		gpui_platform_windows::dnd_hint::set(gpui_platform_windows::dnd_hint::NONE);
		Cx.notify();
		Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(Duration::from_millis(120)).await;
				let Go = This
					.update(Cx, |V, Cx| {
						if V.ring.open.as_ref().map(|r| r.serial) != Some(Serial) {
							return false;
						}
						if !Cx.has_active_drag() || V.ring.seen.is_none_or(|t| t.elapsed() > cr::QUIET) {
							V.ring.end();
							Cx.notify();
							return false;
						}
						true
					})
					.unwrap_or(false);
				if !Go {
					break;
				}
			}
		})
		.detach();

	}

	fn ring_drop(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.drag_edge = None;
		let Some(Ring) = self.ring.end() else { return };
		Cx.notify();
		let Options = Ring.options_armed();
		if let Some(t) = Ring.hot.and_then(|I| Ring.targets.get(I)) {
			let Run = t.run.clone();
			Window.defer(Cx, move |Window, Cx| {
				if Options {
					crate::ctx_menu::with_options(|| Run(Window, Cx));
				} else {
					Run(Window, Cx);
				}
			});
		}

	}

	fn open_ring_by_click(&mut self, Ei: u32, At: Point<Pixels>, Cx: &mut Context<Self>) -> bool {

		use crate::convert_ring as cr;
		let menu = &Cx.global::<crate::settings::Settings>().menu;
		if !menu.convert_ring || self.ring.open.is_some() {
			return false;
		}
		let Paths = if self.selected.contains(&Ei) { self.selection_paths() } else { self.path_of(Ei).into_iter().collect() };
		let mut Targets = cr::targets_of(crate::ctx_menu::convert_rows(&Paths).unwrap_or_default());
		Targets.truncate(cr::MAX_TARGETS);
		if Targets.is_empty() {
			return false;
		}
		self.ring.serial += 1;
		let Center = cr::fit_center(At, self.viewport, Targets.len()) - self.content_origin;
		self.ring.show(cr::Ring::new(Center, Targets, self.ring.serial, cr::Mode::Click));
		Cx.notify();
		true

	}

	fn drag_near_edge(&mut self, Speed: f32, Window: &mut Window, Cx: &mut Context<Self>) {

		if Speed == 0. {
			self.drag_edge = None;
			return;
		}
		let Running = self.drag_edge.is_some();
		self.drag_edge = Some((Speed, Instant::now()));
		if Running || self.view_mode == ViewMode::Columns {
			return;
		}
		Cx.spawn_in(Window, async move |This, Cx| {
			loop {
				Cx.background_executor().timer(Duration::from_millis(16)).await;
				let Go = This
					.update(Cx, |V, Cx| {
						let Some((Speed, Seen)) = V.drag_edge else { return false };
						if Seen.elapsed() > Duration::from_millis(300) {
							V.drag_edge = None;
							return false;
						}
						let Handle = V.scroll.0.borrow().base_handle.clone();
						let (Off, Max) = (Handle.offset(), Handle.max_offset());
						let Y = (f32::from(Off.y) - Speed).clamp(-f32::from(Max.y), 0.);
						if (Y - f32::from(Off.y)).abs() > f32::EPSILON {
							Handle.set_offset(point(Off.x, px(Y)));
							Cx.notify();
						}
						true
					})
					.unwrap_or(false);
				if !Go {
					break;
				}
			}
		})
		.detach();

	}

	fn autoscroll_tick(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> bool {

		let Some(A) = self.autoscroll.as_mut() else { return false };
		let Now = Instant::now();
		let Dt = Now.saturating_duration_since(A.last);
		A.last = Now;
		let Step = autoscroll_frame_step(f32::from(Window.mouse_position().y - A.anchor.y), Dt);
		if Step != 0. {
			let (Off, Max) = (A.handle.offset(), A.handle.max_offset());
			let Y = (f32::from(Off.y) - Step).clamp(-f32::from(Max.y), 0.);
			if (Y - f32::from(Off.y)).abs() > f32::EPSILON {
				A.handle.set_offset(point(Off.x, px(Y)));
				Cx.notify();
			}
		}
		true

	}

	fn end_autoscroll(&mut self, Cx: &mut Context<Self>) {
		if self.autoscroll.take().is_some() {
			Cx.notify();
		}
	}

	fn middle_open(&mut self, Vi: usize, Shift: bool, At: Point<Pixels>, Cx: &mut Context<Self>) {

		let Some(&Ei) = self.visible.get(Vi) else {
			self.middle_item_hit = true;
			return;
		};
		let Some(P) = self.cloud_child(Ei).or_else(|| self.path_of(Ei)) else {
			self.middle_item_hit = true;
			return;
		};
		let Front = Cx.global::<crate::settings::Settings>().focus_new_tab != Shift;
		let Tab = move |Loc: Location| if Front { FolderEvent::OpenInFrontTab(Loc) } else { FolderEvent::OpenInBackgroundTab(Loc) };
		if self.entries[Ei as usize].is_dir() {
			Cx.stop_propagation();
			Cx.emit(Tab(Location::Path(P)));
		} else if let Some(Loc) = Location::from_saved_search_file(&P) {
			Cx.stop_propagation();
			Cx.emit(Tab(Loc));
		} else if is_lnk(&P) {
			Cx.stop_propagation();
			Cx.spawn(async move |This, Cx| {
				let Place = Cx.background_executor().spawn(async move { shortcut_navigation(&P) }).await;
				if let Some(Loc) = Place {
					let _ = This.update(Cx, |_, Cx| Cx.emit(Tab(Loc)));
				}
			})
			.detach();
		} else if self.open_ring_by_click(Ei, At, Cx) {
			Cx.stop_propagation();
		} else {
			self.middle_item_hit = true;
		}

	}

	fn on_background_right_down(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		Cx.stop_propagation();
		crate::hover_tip::press(Cx);
		self.hover_pick = None;
		self.right_press = None;
		Window.focus(&self.focus, Cx);
		self.selected.clear();
		self.bump_selection();
		self.focus_walk = false;
		Cx.notify();
		self.show_context_menu(true, Window, Cx);

	}

	fn on_row_right_down(&mut self, Vi: usize, At: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		Cx.stop_propagation();
		crate::hover_tip::press(Cx);
		self.hover_pick = None;
		if self.renaming.as_ref().is_some_and(|(Ei, _)| self.visible.get(Vi) == Some(Ei)) {
			return;
		}
		Window.focus(&self.focus, Cx);
		let On = self.visible.get(Vi).copied();
		if let Some(Ei) = On {
			if !self.selected.contains(&Ei) {
				self.select_only(Vi);
				self.reveal_item(Vi);
			}
		}
		Cx.notify();
		self.right_press = On.map(|Ei| (At, Ei));

	}

	fn open_shell_entry(&mut self, Ei: u32, Cx: &mut Context<Self>) -> bool {

		let Some(Child) = self.shell_items.get(Ei as usize).cloned() else { return true };
		let Loc = if Child.is_folder {
			match &Child.fs_path {
				Some(P) if P.extension().is_some_and(|X| X.eq_ignore_ascii_case("library-ms")) => {
					Location::Library { file: P.clone(), name: Child.name.clone() }
				}
				Some(_) => return false,
				None if Child.parsing.starts_with(r"\\") => Location::Path(PathBuf::from(&Child.parsing)),
				None => Location::Shell { parsing: Child.parsing.clone(), name: Child.name.clone() },
			}
		} else {
			if Child.fs_path.is_some() {
				return false;
			}
			if !self.picking {
				let Parsing = Child.parsing;
				std::thread::spawn(move || {
					if let Err(E) = fw_win::shellfolder::open(&Parsing) {
						log::warn!("open {Parsing}: {E:#}");
					}
				});
			}
			return true;
		};
		if Cx.global::<crate::settings::Settings>().open_folders_in_new_tab {
			Cx.emit(FolderEvent::OpenInNewTab(Loc));
		} else {
			self.navigate(Loc, Cx);
		}
		true

	}

	pub(crate) fn open_in_directlook(&mut self, Cx: &mut Context<Self>) -> bool {

		if self.renaming.is_some() || self.picking || !Cx.global::<crate::settings::Settings>().directlook_enabled {
			return false;
		}
		if matches!(self.location(), Location::Home | Location::Shell { .. }) || self.parent_row_focused(Cx) {
			return false;
		}
		#[cfg(windows)]
		if self.cloud_file().is_some() {
			Cx.emit(FolderEvent::CloudDirectLook);
			return true;
		}
		let Some((path, E)) = self.preview_target() else { return false };
		if E.is_dir() {
			return false;
		}
		crate::sound_tiles::stop(Cx);
		crate::workspace::show_in_quick_look(path, E.size);
		Cx.notify();
		true

	}

	pub(crate) fn selection_shell(&self) -> Vec<fw_win::shellfolder::ShellChild> {
		self.acted_on().into_iter().filter_map(|I| self.shell_items.get(I as usize).cloned()).collect()
	}

	fn pending_rename(&self, Ei: u32) -> Option<PathBuf> {

		let (Old, New) = self.renamed.as_ref()?;
		if **Old != *self.entries.get(Ei as usize)?.name {
			return None;
		}
		let Target = self.parent_of(Ei)?.join(&**New);
		(!Target.exists()).then_some(Target)

	}

	pub(crate) fn open_file_after_load(&mut self, File: PathBuf, _cx: &mut Context<Self>) {
		self.open_after_load = Some(File);
	}

	fn cloud_child(&self, Ei: u32) -> Option<PathBuf> {

		let folder = fw_core::hyperdrive::CloudPath::parse(self.location().cloud_address()?)?;
		let item = self.entries.get(Ei as usize).filter(|E| E.is_dir())?;
		Some(folder.child(&item.name)?.address())

	}

	fn open_entry(&mut self, Ei: u32, Cx: &mut Context<Self>) {

		if self.location().cloud_address().is_some() {
			#[cfg(windows)]
			if !self.picking && let Some(E) = self.entries.get(Ei as usize).filter(|E| !E.is_dir()) {
				if self.cursor_entry() == Some(Ei) && crate::workspace::opens_in_look(Path::new(&*E.name), Cx) {
					Cx.emit(FolderEvent::CloudDirectLook);
				} else {
					self.open_cloud_files(&[Ei], Cx);
				}
				return;
			}
			if let Some(path) = self.cloud_child(Ei) {
				if Cx.global::<crate::settings::Settings>().open_folders_in_new_tab {
					Cx.emit(FolderEvent::OpenInNewTab(Location::Path(path)));
				} else {
					self.navigate(Location::Path(path), Cx);
				}
			}
			return;
		}
		if matches!(self.location(), Location::Shell { .. }) && self.open_shell_entry(Ei, Cx) {
			return;
		}
		if let Some(Target) = self.pending_rename(Ei) {
			let Old = self.entries[Ei as usize].name.clone();
			Cx.spawn(async move |This, Cx| {
				for _ in 0..150 {
					if Target.exists() {
						break;
					}
					Cx.background_executor().timer(std::time::Duration::from_millis(20)).await;
				}
				if !Target.exists() {
					return;
				}
				let New = Target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
				let _ = This.update(Cx, |V, Cx| {
					let At = V.entries.iter().position(|E| *E.name == *New).or_else(|| V.entries.iter().position(|E| *E.name == *Old));
					if let Some(At) = At {
						V.open_entry(At as u32, Cx);
					}
				});
			})
			.detach();
			return;
		}
		let Some(path) = self.path_of(Ei) else { return };
		let E = &self.entries[Ei as usize];
		let first = crate::archive_view::first_part(&path)
			.filter(|F| F.file_name().and_then(|n| n.to_str()).is_some_and(|n| self.entries.iter().any(|X| *X.name == *n)));
		let Archive = !E.is_dir()
			&& !self.picking
			&& crate::archive_view::is_browsable(first.as_deref().unwrap_or(&path))
			&& !crate::archive_view::runs_as_program(&path);
		let S = Cx.global::<crate::settings::Settings>();
		if Archive && S.extract_on_open && crate::archive_view::split_inside(&path).is_none() {
			let To = crate::ctx_menu::quick_extract_to(S.quick_extract).unwrap_or(crate::status_center::ExtractTo::Named);
			crate::status_center::extract_to(Cx, vec![first.unwrap_or(path)], To);
			return;
		}
		let Browse = Archive && S.browse_archives;
		let path = if Browse { first.unwrap_or(path) } else { path };
		let ArchiveTo = archive_destination(Cx.global::<crate::settings::Settings>().archives_open_in, E.is_dir());
		if Browse && ArchiveTo == crate::settings::ArchiveOpen::NewWindow {
			Cx.emit(FolderEvent::OpenInNewWindow(Location::Path(path)));
		} else if Browse && ArchiveTo == crate::settings::ArchiveOpen::NewTab {
			Cx.emit(FolderEvent::OpenInNewTab(Location::Path(path)));
		} else if Browse && ArchiveTo == crate::settings::ArchiveOpen::OtherPane {
			Cx.emit(FolderEvent::OpenArchiveInOtherPane(Location::Path(path)));
		} else if E.is_dir() || Browse {
			if Cx.global::<crate::settings::Settings>().open_folders_in_new_tab {
				Cx.emit(FolderEvent::OpenInNewTab(Location::Path(path)));
			} else {
				self.navigate(Location::Path(path), Cx);
			}
		} else if !self.picking && let Some(At) = Location::from_saved_search_file(&path) {
			if Cx.global::<crate::settings::Settings>().open_folders_in_new_tab {
				Cx.emit(FolderEvent::OpenInNewTab(At));
			} else {
				self.navigate(At, Cx);
			}
		} else if !self.picking && is_library_file(&path) {
			let Name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
			let At = Location::Library { file: path, name: Name };
			if Cx.global::<crate::settings::Settings>().open_folders_in_new_tab {
				Cx.emit(FolderEvent::OpenInNewTab(At));
			} else {
				self.navigate(At, Cx);
			}
		} else if self.picking && is_lnk(&path) {
			self.open_shortcut(path, Cx);
		} else if self.picking {
			Cx.emit(FolderEvent::Picked(vec![path]));
		} else if is_lnk(&path) {
			self.open_shortcut(path, Cx);
		} else if crate::workspace::opens_in_look(&path, Cx) {
			crate::workspace::open_in_quick_look(path, E.size);
		} else {
			open_in_background_sorted(path, self.sort.key, self.sort.dir == SortDir::Asc, Cx);
		}

	}

	fn open_shortcut(&mut self, path: PathBuf, Cx: &mut Context<Self>) {

		let Picking = self.picking;
		Cx.spawn(async move |This, Cx| {
			let Link = path.clone();
			let folder = Cx.background_executor().spawn(async move {
				if Picking { shortcut_folder(&Link).map(Location::Path) } else { shortcut_navigation(&Link) }
			}).await;
			let _ = This.update(Cx, |This, Cx| match folder {
				Some(Loc) if Cx.global::<crate::settings::Settings>().open_folders_in_new_tab && !This.picking => {
					Cx.emit(FolderEvent::OpenInNewTab(Loc))
				}
				Some(Loc) => This.navigate(Loc, Cx),
				None if This.picking => Cx.emit(FolderEvent::Picked(vec![path])),
				None => open_in_background(path, Cx),
			});
		})
		.detach();

	}

	pub fn open_from_menu(&mut self, Cx: &mut Context<Self>) {

		if !self.picking || self.home_target().is_some() || matches!(self.location(), Location::Shell { .. }) {
			return self.open_selected(Cx);
		}
		let Sel = self.acted_on();
		let Files: Vec<PathBuf> = Sel.iter().filter(|&&I| !self.entries[I as usize].is_dir()).filter_map(|&I| self.path_of(I)).collect();
		if Sel.is_empty() || Files.len() != Sel.len() {
			return self.open_selected(Cx);
		}
		let (Key, Asc) = (self.sort.key, self.sort.dir == SortDir::Asc);
		for path in Files {
			open_in_background_sorted(path, Key, Asc, Cx);
		}

	}

	pub fn open_selected(&mut self, Cx: &mut Context<Self>) {

		crate::sound_tiles::stop(Cx);
		if let Some(path) = self.home_target() {
			if path.is_dir() {
				self.navigate(Location::Path(path), Cx);
			} else {
				open_in_background(path, Cx);
			}
			return;
		}
		if self.home_enter(Cx) {
			return;
		}
		let Sel: Vec<u32> = match self.cursor.and_then(|c| self.visible.get(c)).copied() {
			Some(c) if self.selected.len() <= 1 => vec![c],
			_ => self.acted_on(),
		};
		if Sel.is_empty() {
			if self.picking {
				Cx.emit(FolderEvent::Picked(Vec::new()));
			}
			return;
		}
		if Sel.len() == 1 {
			self.open_entry(Sel[0], Cx);
		} else if self.picking {
			let Files: Vec<PathBuf> = Sel.iter().filter(|&&I| !self.entries[I as usize].is_dir()).filter_map(|&I| self.path_of(I)).collect();
			if !Files.is_empty() {
				Cx.emit(FolderEvent::Picked(Files));
			}
		} else {
			#[cfg(windows)]
			if self.location().cloud_address().is_some() {
				self.open_cloud_files(&Sel, Cx);
				for I in Sel {
					if let Some(path) = self.cloud_child(I) {
						Cx.emit(FolderEvent::OpenInBackgroundTab(Location::Path(path)));
					}
				}
				return;
			}
			let mut InArchive = Vec::new();
			let mut Plain = Vec::new();
			let mut Folders = Vec::new();
			for I in Sel {
				if self.entries[I as usize].is_dir() {
					Folders.extend(self.cloud_child(I).or_else(|| self.path_of(I)));
				} else {
					if let Some(P) = self.path_of(I) {
						if crate::nav_touch::may_hold_archive(&P) && !P.exists() && crate::archive_view::split(&P).is_some() {
							InArchive.push(P);
						} else if fw_win::ftp::is_remote(&P) {
							open_in_background(P, Cx);
						} else {
							Plain.push(P);
						}
					}
				}
			}
			if !Plain.is_empty() {
				let Sort = self.sort;
				std::thread::spawn(move || fw_win::openrules::open_many(Plain, Sort));
			}
			crate::archive_view::open_items(Cx, InArchive);
			for Dir in Folders {
				Cx.emit(FolderEvent::OpenInBackgroundTab(Location::Path(Dir)));
			}
		}

	}

	fn col_widths(&self, Cx: &App) -> [f32; 13] {
		self.col_live.unwrap_or_else(|| {
			let c = self.col_prefs(Cx);
			let (A, B, G) = (c.widths, c.extra_widths, c.git_widths);
			self.auto_cols
				.apply([A[0], A[1], A[2], A[3], B[0], B[1], B[2], G[0], G[1], G[2], G[3], c.modified_age_width, c.duration_width].map(f32::from))
		})
	}

	fn name_fixed(&self, Cx: &App) -> Option<f32> {

		let S = Cx.global::<crate::settings::Settings>();
		let w = name_own_width(self.name_live, S.name_column_fills, self.col_prefs(Cx).name_width, S.windows_file_explorer_theme, f32::from(self.content_width))?;
		let Most = f32::from(self.content_width) - 20. - self.gutter() - 60.;
		Some(if self.content_width > px(0.) { w.min(Most.max(120.)) } else { w })

	}

	fn name_now(&self, Cx: &App) -> f32 {
		self.name_fixed(Cx).unwrap_or_else(|| {
			let Spare = self.spare_width(Cx);
			if Spare > 0. { 184. + Spare } else { 180. }
		})
	}

	fn details_rename_grow(&self, Typed: &str, icon: f32, Window: &Window, Cx: &App) -> f32 {

		let S = Cx.global::<crate::settings::Settings>();
		let mut Chrome = icon + if S.windows_file_explorer_theme { 22. + 8. + 6. } else { 16. + 8. };
		if S.show_checkboxes {
			Chrome += 16. + 8.;
		}
		let Run = Window.text_style().to_run(Typed.len());
		let TypedW = f32::from(Window.text_system().layout_line(Typed, crate::settings::list_text_px(Window), &[Run], None).width);
		rename_grow(self.name_now(Cx), TypedW + Chrome, f32::from(self.content_width) - 20. - self.gutter())

	}

	fn visible_cols(&self, Cx: &App) -> Cols {

		let c = self.col_prefs(Cx);
		let Cloud = c.sync && self.location().path().is_some() && {
			match self.cloud_cache.get() {
				Some((G, Any)) if G == self.entries_gen => Any,
				_ => {
					let Any = self.entries.iter().any(|E| fw_core::sortkeys::sync_rank(E) != fw_core::sortkeys::SYNC_NONE);
					self.cloud_cache.set(Some((self.entries_gen, Any)));
					Any
				}
			}
		};
		let w = self.col_widths(Cx);
		let Take = |Want: bool, _width: f32| -> bool { Want };
		let Size = Take(c.size, w[3]);
		let modified = Take(c.modified, w[0]);
		let Kind = Take(c.kind, f32::from(self.type_col_w(Cx)));
		let Git = Take(c.git && self.git.is_some(), w[5]);
		let tags = Take(tags_col_shown(c.tags, self.is_search(), self.location().path().is_some(), self.auto_cols.tags_any), w[4]);
		let Sync = Take(Cloud, w[6]);
		let Created = Take(c.created && !self.is_search(), w[1]);
		let Repo = self.git.is_some() && !self.is_search();
		let Message = Take(c.git_message && Repo, w[7]);
		let Date = Take(c.git_date && Repo, w[9]);
		let Author = Take(c.git_author && Repo, w[8]);
		let hash = Take(c.git_hash && Repo, w[10]);
		let ModifiedAge = heat_column(Cx.global::<crate::settings::Settings>()) && self.view_mode == ViewMode::Details;
		let duration = Take(c.duration && self.view_mode == ViewMode::Details && self.props_local(), w[12usize]);
		Cols { modified, modified_age: ModifiedAge, created: Created, kind: Kind, size: Size, duration, tags, git: Git, sync: Sync, commit: [Message, Author, Date, hash] }

	}

	fn sideways_room(&self, Cx: &App) -> (f32, f32) {

		let Used = self.used_width(Cx);
		let Avail = f32::from(self.content_width) - 20. - self.gutter();
		(Used, (Avail - self.name_now(Cx)).max(0.).min(Used))

	}

	fn drawn_widths(&self, Cx: &App) -> DrawnWidths {

		let Props = self.props_visible(Cx).iter().map(|(_, c)| f32::from(c.width)).collect();
		let mut Drawn = DrawnWidths { cols: self.col_widths(Cx), kind: self.type_col_w(Cx), props: Props, cut: None };
		let (Used, Shown) = self.sideways_room(Cx);
		if Used <= Shown {
			return Drawn;
		}
		let Vis = self.visible_cols(Cx);
		let Order: Vec<(ColPlace, usize)> = self
			.col_places(Cx)
			.into_iter()
			.filter_map(|Place| {
				let K = match Place {
					ColPlace::Fixed(K) => K,
					ColPlace::Prop(I) => return (I < Drawn.props.len()).then_some((Place, I)),
				};
				let (On, I) = match K {
					ColKey::Tags => (Vis.tags, 4),
					ColKey::Git => (Vis.git, 5),
					ColKey::Sync => (Vis.sync, 6),
					ColKey::GitMessage => (Vis.commit[0], 7),
					ColKey::GitAuthor => (Vis.commit[1], 8),
					ColKey::GitDate => (Vis.commit[2], 9),
					ColKey::GitHash => (Vis.commit[3], 10),
					ColKey::Modified => (Vis.modified, 0),
					ColKey::ModifiedAge => (Vis.modified_age, 11usize),
					ColKey::Created => (Vis.created, 1),
					ColKey::Kind => (Vis.kind, 2),
					ColKey::Size => (Vis.size, 3),
					ColKey::Duration => (Vis.duration, 12usize),
				};
				On.then_some((Place, I))
			})
			.collect();
		let Widths: Vec<f32> = Order
			.iter()
			.map(|&(Place, I)| match Place {
				ColPlace::Prop(_) => Drawn.props[I],
				ColPlace::Fixed(ColKey::Kind) => f32::from(Drawn.kind),
				ColPlace::Fixed(_) => Drawn.cols[I],
			})
			.collect();
		let Cut = cut_at(&Widths, self.h_off + Shown);
		for (n, &(Place, I)) in Order.iter().enumerate() {
			if let ColPlace::Prop(_) = Place {
				Drawn.props[I] = Cut[n];
				continue;
			}
			if Cut[n] < Widths[n] {
				Drawn.cut = Some(I);
			}
			if I == 2 {
				Drawn.kind = px(Cut[n]);
			} else {
				Drawn.cols[I] = Cut[n];
			}
		}
		Drawn

	}

	fn sideways_most(&self, Cx: &App) -> f32 {

		let (Used, Shown) = self.sideways_room(Cx);
		(Used - Shown).max(0.)

	}

	fn scroll_sideways_to(&mut self, X: f32, Cx: &mut Context<Self>) {

		let X = X.clamp(0., self.sideways_most(Cx)).round();
		if (X - self.h_off).abs() >= 0.5 {
			self.h_off = X;
			Cx.notify();
		}

	}

	fn used_width(&self, Cx: &App) -> f32 {

		let Vis = self.visible_cols(Cx);
		let w = self.col_widths(Cx);
		let mut Used = 0.;
		for (On, Width) in [(Vis.modified, w[0]), (Vis.modified_age, w[11usize]), (Vis.created, w[1]), (Vis.size, w[3]), (Vis.duration, w[12usize]), (Vis.tags, w[4]), (Vis.git, w[5]), (Vis.sync, w[6])] {
			if On {
				Used += Width;
			}
		}
		if Vis.kind {
			Used += f32::from(self.type_col_w(Cx));
		}
		Used += self.props_used_width(Cx);
		for (I, On) in Vis.commit.iter().enumerate() {
			if *On {
				Used += w[7 + I];
			}
		}
		Used

	}

	fn sideways_bar(&self, P: &Palette, Cx: &mut Context<Self>) -> Option<AnyElement> {

		use crate::workspace::sidebar_tree::{BAR_H, bar_thumb};
		let (Used, Shown) = self.sideways_room(Cx);
		let Most = (Used - Shown).max(0.);
		if Most < 1. {
			return None;
		}
		let (Start, Share) = bar_thumb(self.h_off.clamp(0., Most), Most, Shown);
		let (Track, Grab) = (self.hbar_track.clone(), self.hbar_grab.clone());
		let Probe = canvas(
			{
				let Track = Track.clone();
				move |B, _, _| Track.set((f32::from(B.origin.x), f32::from(B.size.width)))
			},
			|_, _, _, _| {},
		)
		.absolute()
		.size_full();
		let (Thumb, ThumbHover) = (P.text_tertiary.opacity(0.55), P.text_secondary.opacity(0.8));
		let ThumbEl = div()
			.id("list-sideways-thumb")
			.group("list-sideways-thumb")
			.absolute()
			.top_0()
			.h_full()
			.left(relative(Start))
			.w(relative(Share))
			.flex()
			.items_center()
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_drag(SidewaysDrag, move |_, At: Point<Pixels>, _, Cx| {
				Grab.set(f32::from(At.x));
				Cx.new(|_| ColumnGhost)
			})
			.child(div().w_full().h(px(4.)).rounded_full().bg(Thumb).group_hover("list-sideways-thumb", move |S| S.h(px(6.)).bg(ThumbHover)));
		Some(
			div()
				.id("list-sideways-bar")
				.absolute()
				.left(px(10. + self.name_now(Cx)))
				.right(px(10. + self.gutter()))
				.bottom_0()
				.h(px(BAR_H))
				.occlude()
				.child(Probe)
				.on_mouse_down(
					MouseButton::Left,
					Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
						Cx.stop_propagation();
						let (left, Wide) = Track.get();
						if Wide > 1. {
							let At = f32::from(Ev.position.x) - left - Wide * Share / 2.;
							This.slide_sideways_bar(At, Wide, Cx);
						}
					}),
				)
				.on_drag_move(Cx.listener(|This, Ev: &DragMoveEvent<SidewaysDrag>, _, Cx| {
					let (left, Wide) = (f32::from(Ev.bounds.origin.x), f32::from(Ev.bounds.size.width));
					let At = f32::from(Ev.event.position.x) - left - This.hbar_grab.get();
					This.slide_sideways_bar(At, Wide, Cx);
				}))
				.child(ThumbEl)
				.into_any_element(),
		)

	}

	fn slide_sideways_bar(&mut self, left: f32, Track: f32, Cx: &mut Context<Self>) {

		let (Used, Shown) = self.sideways_room(Cx);
		let Most = (Used - Shown).max(0.);
		let To = crate::workspace::sidebar_tree::bar_slide(left, Track, Most, Shown);
		self.scroll_sideways_to(To, Cx);

	}

	fn spare_width(&self, Cx: &App) -> f32 {

		let Vis = self.visible_cols(Cx);
		let w = self.col_widths(Cx);
		let mut Used = 0.;
		for (On, Width) in [(Vis.modified, w[0]), (Vis.modified_age, w[11usize]), (Vis.created, w[1]), (Vis.size, w[3]), (Vis.duration, w[12usize]), (Vis.tags, w[4]), (Vis.git, w[5]), (Vis.sync, w[6])] {
			if On {
				Used += Width;
			}
		}
		if Vis.kind {
			Used += f32::from(self.type_col_w(Cx));
		}
		Used += self.props_used_width(Cx);
		for (I, On) in Vis.commit.iter().enumerate() {
			if *On {
				Used += w[7 + I];
			}
		}
		(f32::from(self.content_width) - self.name_fixed(Cx).unwrap_or(180.) - 24. - self.gutter() - Used).max(0.)

	}

	fn col_edge_pressed(&mut self, Ix: usize, Ev: &MouseDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		Cx.stop_propagation();
		if Ev.click_count >= 2 {
			if Ix == 13usize {
				self.fit_name_col(Window, Cx);
			} else {
				self.reset_col_width(Ix, Window, Cx);
			}
			return;
		}
		let Name = self.name_now(Cx).round();
		let Cur = if Ix == 13usize {
			Name
		} else if Ix == 14usize {
			f32::from(self.type_col_w(Cx))
		} else {
			self.col_widths(Cx)[Ix]
		};
		self.col_drag = Some((Ix, f32::from(Ev.position.x), Cur));

	}

	fn render_header(&self, P: &Palette, Cx: &mut Context<Self>) -> impl IntoElement + use<> {

		let Drawn = self.drawn_widths(Cx);
		let (w, Cut) = (Drawn.cols, Drawn.cut);
		let search = self.is_search();
		let Handle = |Ix: usize, Cx: &mut Context<Self>| {
			crate::rtl::at_trailing_edge(div().id(("col-resize", Ix)), gpui::layout_rtl())
				.when(Cut == Some(Ix), |D| D.invisible())
				.absolute()
				.top_0()
				.h_full()
				.w(px(8.))
				.flex()
				.justify_end()
				.cursor_col_resize()
				.child(div().w(px(1.)).h_full().bg(P.divider))
				.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| This.col_edge_pressed(Ix, Ev, Window, Cx)))
				.on_drag(ColumnResize(Cx.entity_id()), |_, _, _, Cx| Cx.new(|_| ColumnGhost))
		};
		let Grip = |Ix: usize, Cx: &mut Context<Self>| {
			div()
				.id(("col-grip", Ix))
				.absolute()
				.top_0()
				.h_full()
				.w(px(GRIP_W))
				.cursor_col_resize()
				.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| This.col_edge_pressed(Ix, Ev, Window, Cx)))
				.on_drag(ColumnResize(Cx.entity_id()), |_, _, _, Cx| Cx.new(|_| ColumnGhost))
		};
		let NameGrip = (!Cx.global::<crate::settings::Settings>().name_column_fills && Cut != Some(13usize))
			.then(|| crate::rtl::at_leading_edge(Grip(13usize, Cx), gpui::layout_rtl()));
		let Vis = self.visible_cols(Cx);
		let (ShowTags, ShowGit, ShowSync) = (Vis.tags, Vis.git, Vis.sync);
		let Plain = |Id: &'static str, Label: &'static str, Width: f32| {
			h_flex()
				.id(Id)
				.h_full()
				.px_2()
				.items_center()
				.w(px(Width))
				.flex_shrink_0()
				.overflow_hidden()
				.text_color(P.text_secondary)
				.child(div().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(Label))
				.relative()
		};
		let Col = |Id: &'static str, Label: &'static str, Key: SortKey, w: Option<Pixels>, right: bool, Cx: &mut Context<Self>| {
			let Place = self.header_sort_place(Key);
			let Active = Place.is_some();
			let mut D = h_flex()
				.id(Id)
				.h_full()
				.when(Cx.global::<crate::settings::Settings>().windows_file_explorer_theme, |D| D.pl(px(4.)).pr_2().gap_1())
				.when(!Cx.global::<crate::settings::Settings>().windows_file_explorer_theme, |D| D.px_2().gap_2())
				.items_center()
				.cursor_pointer()
				.hover(|S| S.bg(P.hover))
				.text_color(if Active { P.text } else { P.text_secondary })
				.when(right, |D| D.justify_end())
				.overflow_hidden()
				.child(div().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(Label))
				.when_some(Place, |D, Place| D.child(self.sort_mark(Place, P)))
				.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| {
					if Ev.modifiers().shift { This.set_sort_added(Key, Cx) } else { This.set_sort(Key, Cx) }
				}));
			D = match w {
				Some(w) => D.w(w).flex_shrink_0(),
				None => D.flex_1().min_w(px(120.)),
			};
			D
		};
		h_flex()
			.h(px(if Cx.global::<crate::settings::Settings>().windows_file_explorer_theme { 32. } else { 30. }))
			.pl(px(10.))
			.pr(px(10. + self.gutter()))
			.overflow_hidden()
			.text_xs()
			.border_b_1()
			.border_color(P.divider)
			.on_drag_move(Cx.listener(|This, E: &DragMoveEvent<ColumnResize>, _, Cx| {
				let Some((Ix, Sx, Sw)) = This.col_drag else { return };
				if E.drag(Cx).0 != Cx.entity_id() {
					return;
				}
				let Dx = crate::rtl::widened(Sx, f32::from(E.event.position.x), gpui::layout_rtl());
				if Ix != 13usize && This.name_fixed(Cx).is_none() {
					let Name = This.name_now(Cx);
					This.name_live = Some(if Cx.global::<crate::settings::Settings>().name_column_fills { Name } else { Name.round() });
				}
				if Ix == 13usize {
					let Most = f32::from(This.content_width) - 20. - This.gutter() - 60.;
					This.name_live = Some((Sw + Dx).clamp(120., Most.max(120.)).round());
				} else if Ix == 14usize {
					This.location_live = Some((Sw + Dx).clamp(70., 1000.).round());
					This.col_dragged |= 1 << Ix;
				} else {
					let mut w = This.col_widths(Cx);
					w[Ix] = (Sw + Dx).clamp(70., 1000.).round();
					This.col_live = Some(w);
					This.col_dragged |= 1 << Ix;
				}
				This.schedule_col_save(Cx);
				Cx.notify();
			}))
			.on_drag_move(Cx.listener(|This, E: &DragMoveEvent<prop_cols::PropResize>, _, Cx| This.props_drag_move(E, Cx)))
			.on_mouse_down(MouseButton::Right, Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| This.show_header_menu(Ev.position, Window, Cx)))
			.child(
				Col("h-name", t!("Ad"), SortKey::Name, self.name_fixed(Cx).map(px), false, Cx)
					.when(self.name_fixed(Cx).is_none(), |D| D.min_w(px(180.)))
					.when(Cx.global::<crate::settings::Settings>().windows_file_explorer_theme, |D| D.pl(px(38.)))
					.relative()
					.child(if Cx.global::<crate::settings::Settings>().name_column_fills {
						crate::rtl::at_trailing_edge(div(), gpui::layout_rtl()).absolute().top_0().h_full().w(px(1.)).bg(P.divider).into_any_element()
					} else {
						Handle(13usize, Cx).into_any_element()
					})
					.when(Cx.global::<crate::settings::Settings>().show_checkboxes, |D| {
						let Explorer = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
						let (left, Label) = if Explorer { (22., 46.) } else { (8., 32.) };
						D.pl(px(Label)).child(div().absolute().left(px(left)).top_0().h_full().flex().items_center().child(self.select_all_check(P, Cx)))
					}),
			)
			.child(div().h_full().flex().flex_shrink(1.).min_w_0().relative().overflow_hidden().child(h_flex().h_full().flex_shrink_0().relative().left(px(-self.h_off))
			.children({
				let mut Cells: Vec<(ColKey, Stateful<Div>)> = Vec::new();
				if ShowTags {
					Cells.push((ColKey::Tags, self.sortx_header("h-tags", t!("Dosya etiketi"), w[4], SortKey::Tag, P, Cx).child(Handle(4, Cx))));
				}
				if ShowGit {
					Cells.push((ColKey::Git, Plain("h-git", t!("Git durumu"), w[5]).child(Handle(5, Cx))));
				}
				if ShowSync {
					Cells.push((ColKey::Sync, self.sortx_header("h-sync", t!("Eşitleme durumu"), w[6], SortKey::Sync, P, Cx).child(Handle(6, Cx))));
				}
				for (I, (Id, Label)) in [("h-gmsg", t!("Son commit mesajı")), ("h-gauth", t!("Commit yazarı")), ("h-gdate", t!("Commit tarihi")), ("h-ghash", t!("Commit kimliği"))].into_iter().enumerate() {
					if Vis.commit[I] {
						Cells.push((ColKey::commit(I), Plain(Id, Label, w[7 + I]).child(Handle(7 + I, Cx))));
					}
				}
				if Vis.modified_age {
					Cells.push((ColKey::ModifiedAge, Col("h-age", t!("Dosya yaşı"), SortKey::Modified, Some(px(w[11usize])), false, Cx).justify_center().relative().child(Handle(11usize, Cx))));
				}
				if Vis.modified {
					Cells.push((ColKey::Modified, Col("h-mod", t!("Değiştirme tarihi"), SortKey::Modified, Some(px(w[0])), false, Cx).relative().child(Handle(0, Cx))));
				}
				if Vis.created {
					Cells.push((ColKey::Created, Col("h-created", t!("Oluşturma tarihi"), SortKey::Created, Some(px(w[1])), false, Cx).relative().child(Handle(1, Cx))));
				}
				if Vis.kind {
					let c = Col("h-type", if search { t!("Konum") } else { t!("Tür") }, if search { SortKey::Path } else { SortKey::Type }, Some(Drawn.kind), false, Cx).relative();
					Cells.push((ColKey::Kind, c.child(Handle(if search { 14usize } else { 2 }, Cx))));
				}
				if Vis.size {
					let right = !Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
					Cells.push((ColKey::Size, Col("h-size", t!("Boyut"), SortKey::Size, Some(px(w[3])), right, Cx).relative().child(Handle(3, Cx))));
				}
				if Vis.duration {
					Cells.push((ColKey::Duration, Plain("h-duration", t!("Süre"), w[12usize]).child(Handle(12usize, Cx))));
				}
				let Accent = P.accent;
				let Grips: Vec<(ColKey, AnyElement)> = Cells
					.iter()
					.map(|(Key, _)| {
						let (Ix, Width) = match *Key {
							ColKey::Kind => (if search { 14usize } else { 2 }, f32::from(Drawn.kind)),
							Key => {
								let Ix = header_col_ix(Key);
								(Ix, w[Ix])
							}
						};
						let Place = div().h_full().w(px(Width)).flex_shrink_0().relative();
						(*Key, Place.when(Cut != Some(Ix), |D| D.child(crate::rtl::past_trailing_edge(Grip(Ix, Cx), GRIP_W, gpui::layout_rtl()))).into_any_element())
					})
					.collect();
				let Cells: Vec<(ColKey, AnyElement)> = Cells
					.into_iter()
					.map(|(Key, Cell)| {
						let Cell = Cell
							.on_drag(ColumnMove(ColPlace::Fixed(Key)), |_, _, _, Cx| Cx.new(|_| ColumnGhost))
							.drag_over::<ColumnMove>(move |S, _, _, _| S.border_l_2().border_color(Accent))
							.on_drop(Cx.listener(move |This, M: &ColumnMove, _, Cx| This.move_column(M.0, ColPlace::Fixed(Key), Cx)));
						(Key, Cell.into_any_element())
					})
					.collect();
				let Props = self.props_header_cells(P, Cx);
				let places = self.col_places(Cx);
				let mut Out = in_col_order(&places, Cells, Props);
				let Grips = in_col_order(&places, Grips, self.props_header_grips(Cx));
				Out.push(h_flex().absolute().top_0().left_0().h_full().children(Grips).into_any_element());
				Out
			}))
			.children(NameGrip))
			.when(self.name_fixed(Cx).is_some(), |D| D.child(div().flex_1()))

	}

	pub(crate) fn col_prefs<'a>(&'a self, Cx: &'a App) -> &'a crate::settings::ColumnPrefs {

		let S = Cx.global::<crate::settings::Settings>();
		if S.sync_layout && !self.using_pinned_layout {
			return &S.columns;
		}
		self.own_cols.as_ref().unwrap_or(&S.columns)

	}

	fn follow_settings_columns(&mut self, Cx: &mut Context<Self>) {
		if let Some(c) = &mut self.own_cols {
			c.follow_settings(&Cx.global::<crate::settings::Settings>().columns);
		}
	}

	pub(crate) fn update_cols(&mut self, Cx: &mut Context<Self>, F: impl FnOnce(&mut crate::settings::ColumnPrefs)) {

		let Own = (!Cx.global::<crate::settings::Settings>().sync_layout || self.using_pinned_layout).then(|| own_layout_key(self.location())).flatten();
		match Own {
			Some(Dir) => {
				let Before = self.col_prefs(Cx).clone();
				let mut c = Before.clone();
				F(&mut c);
				c.note_folder_choice(&Before);
				crate::layouts::set_columns(&Dir, c.clone(), Cx);
				self.own_cols = Some(c);
			}
			None => crate::settings::update(Cx, |S| F(&mut S.columns)),
		}
		Cx.notify();

	}

	fn col_places(&self, Cx: &App) -> Vec<ColPlace> {

		let Prefs = self.col_prefs(Cx);
		let Props = fw_core::propcols::ChosenColumns::from_setting(&Prefs.properties);
		col_places(&Prefs.order, &Props.iter().map(|c| c.name.as_str()).collect::<Vec<_>>())

	}

	fn move_column(&mut self, From: ColPlace, To: ColPlace, Cx: &mut Context<Self>) {

		if From == To {
			return;
		}
		let Order = col_moved(&self.col_places(Cx), From, To);
		self.update_cols(Cx, |c| {
			let Props = fw_core::propcols::ChosenColumns::from_setting(&c.properties);
			c.order = Order
				.iter()
				.filter_map(|P| match *P {
					ColPlace::Fixed(K) => Some(K.name().to_string()),
					ColPlace::Prop(I) => Props.get(I).map(|c| c.name.clone()),
				})
				.collect();
		});
		Cx.notify();

	}

	fn store_col_width(c: &mut crate::settings::ColumnPrefs, Ix: usize, Width: u16) {
		match Ix {
			0..=3 => c.widths[Ix] = Width,
			4..=6 => c.extra_widths[Ix - 4] = Width,
			11usize => c.modified_age_width = Width,
			12usize => c.duration_width = Width,
			_ => c.git_widths[(Ix - 7).min(3)] = Width,
		}
	}

	fn fit_name_col(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.col_drag = None;
		if Cx.global::<crate::settings::Settings>().name_column_fills {
			return;
		}
		let Style = Window.text_style();
		let Size = Style.font_size.to_pixels(Window.rem_size());
		let mut Names: Vec<&str> = self.visible.iter().filter_map(|&I| self.entries.get(I as usize)).map(|E| E.name.as_ref()).collect();
		Names.sort_by_key(|n| std::cmp::Reverse(n.chars().count()));
		let Widest = Names
			.iter()
			.take(400)
			.map(|n| f32::from(Window.text_system().layout_line(*n, Size, &[Style.to_run(n.len())], None).width))
			.fold(0., f32::max);
		let Checkbox = if Cx.global::<crate::settings::Settings>().show_checkboxes { 24. } else { 0. };
		let Want = (Widest + f32::from(icons::row_icon_side(self.row_h())) + 8. + 16. + Checkbox + 12.).round();
		let Most = f32::from(self.content_width) - 20. - self.gutter() - 60.;
		let w = Want.clamp(120., Most.max(120.));
		self.name_live = None;
		self.update_cols(Cx, |c| c.name_width = w as u16);
		Cx.notify();

	}

	fn fit_location_col(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.col_drag = None;
		self.location_live = None;
		let Style = Window.text_style();
		let Size = Style.font_size.to_pixels(Window.rem_size());
		let mut Paths: Vec<String> = self.visible.iter().filter_map(|&I| self.parent_of(I)).map(|D| D.to_string_lossy().into_owned()).collect();
		Paths.push(t!("Konum").to_string());
		Paths.sort();
		Paths.dedup();
		Paths.sort_by_key(|n| std::cmp::Reverse(n.chars().count()));
		let Widest = Paths
			.iter()
			.take(400)
			.map(|n| f32::from(Window.text_system().layout_line(n.as_str(), Size, &[Style.to_run(n.len())], None).width))
			.fold(0., f32::max);
		self.update_cols(Cx, |c| c.location_width = location_fit_width(Widest));
		Cx.notify();

	}

	fn fit_all_cols(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.col_live = None;
		self.location_live = None;
		self.col_dragged = 0;
		self.col_save_gen += 1;
		let search = self.is_search();
		let D = crate::settings::ColumnPrefs::default();
		self.update_cols(Cx, |c| {
			c.widths = D.widths;
			c.extra_widths = D.extra_widths;
			c.git_widths = D.git_widths;
			if !search {
				c.location_width = D.location_width;
			}
			c.modified_age_width = D.modified_age_width;
			c.duration_width = D.duration_width;
		});
		self.fit_name_col(Window, Cx);
		if search {
			self.fit_location_col(Window, Cx);
		}

	}

	fn reset_col_width(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		self.col_drag = None;
		self.col_live = None;
		self.col_dragged = 0;
		self.col_save_gen += 1;
		if Ix == 14usize {
			if self.is_search() {
				self.fit_location_col(Window, Cx);
			} else {
				self.location_live = None;
				self.update_cols(Cx, |c| c.location_width = 0);
				Cx.notify();
			}
			return;
		}
		let D = crate::settings::ColumnPrefs::default();
		let Stock = match Ix {
			0..=3 => D.widths[Ix],
			4..=6 => D.extra_widths[Ix - 4],
			11usize => D.modified_age_width,
			12usize => D.duration_width,
			_ => D.git_widths[(Ix - 7).min(3)],
		};
		self.update_cols(Cx, |c| Self::store_col_width(c, Ix, Stock));
		Cx.notify();

	}

	fn schedule_col_save(&mut self, Cx: &mut Context<Self>) {

		self.col_save_gen += 1;
		let Generation = self.col_save_gen;
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
			let _ = This.update(Cx, |V, Cx| {
				if V.col_save_gen != Generation {
					return;
				}
				if V.name_live.is_some() && Cx.has_active_drag() && Cx.global::<crate::settings::Settings>().name_column_fills {
					V.schedule_col_save(Cx);
					return;
				}
				if let Some(n) = V.name_live.take() {
					if !Cx.global::<crate::settings::Settings>().name_column_fills {
						V.update_cols(Cx, |c| c.name_width = n.round().clamp(120., 4000.) as u16);
					}
				}
				if let Some(n) = V.location_live.take() {
					V.col_dragged &= !(1 << 14usize);
					V.update_cols(Cx, |c| c.location_width = n.round().clamp(70., 1000.) as u16);
				}
				if let Some(w) = V.col_live.take() {
					let Dragged = std::mem::take(&mut V.col_dragged);
					V.update_cols(Cx, |c| {
						for Ix in (0..w.len()).filter(|Ix| Dragged & (1 << Ix) != 0) {
							Self::store_col_width(c, Ix, auto_cols::kept(Ix, w[Ix]));
						}
					});
				}
			});
		})
		.detach();

	}

	fn name_target(D: Div, Vi: usize, Ei: u32, icon: bool, Hover: bool, Hand: bool, Cx: &Context<Self>) -> AnyElement {

		let View = Cx.entity();
		D.relative().child(canvas(move |mut Bounds, _, Cx| {
			View.update(Cx, |This, _| {
				Bounds.origin = This.content_point(Bounds.origin);
				let Targets = This.name_targets.entry(Ei).or_default();
				if icon { Targets.icon = Some(Bounds); } else { Targets.label = Some(Bounds); }
			});
		}, |_, _, _, _| {}).absolute().inset_0().size_full())
		.id((if icon { "details-icon" } else { "details-label" }, Vi))
		.when(Hand, |D| D.cursor_pointer())
		.when(Hover, |D| D.on_hover(Cx.listener(move |This, On: &bool, _, Cx| This.hover_row(Vi, *On, Cx))))
		.into_any_element()

	}

	fn hits_name(&self, Ei: u32, Pos: Point<Pixels>) -> bool {

		let At = self.content_point(Pos);
		self.name_targets.get(&Ei).is_some_and(|t| t.touches(Bounds::from_corners(At, At)))

	}

	fn render_rows(&mut self, Range: std::ops::Range<usize>, Window: &mut Window, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Total = if self.grouped() { self.rows.len() } else { self.visible.len() };
		if Range.len() == 1 && Range.start == 0 && Total > 1 {
			let RowH = self.row_h();
			if self.scroll.0.borrow().base_handle.bounds().size.height >= RowH * 2. {
				return vec![div().h(RowH).w_full().into_any_element()];
			}
		}
		let Range = Range.start.min(Total)..Range.end.min(Total);
		let P = Palette::for_window(Window);
		let Arriving = self.location().path().map(crate::status_center::arriving_names_in).unwrap_or_default();
		let ListText = crate::settings::list_text_px(Window);
		let SearchMode = self.is_search();
		let Prefs = Cx.global::<crate::settings::Settings>();
		let RowIcons = icons::RowIcons::new(Prefs, P.dark, self.row_h());
		let Ext = ExtDisplay::from_settings(Prefs);
		let NameColors = crate::themes::name_colors(Prefs.file_type_colors, P.dark);
		let renamed = self.renamed.clone();
		let Checkboxes = Prefs.show_checkboxes;
		let HoverSelect = Prefs.select_on_hover;
		let NamesOnly = Prefs.details_name_only;
		if self.marquee.is_none() {
			self.name_targets.clear();
		}
		let Alternating = Prefs.alternating_rows;
		let GridLines = Prefs.grid_lines;
		let SizeStep = Prefs.size_column_unit.step();
		let SingleClick = Prefs.single_click;
		let A11y = Window.is_a11y_active();
		let HeatNow = (Prefs.heatmap && !heat_column(Prefs)).then(now_ms);
		let Measurable = !self.location().path().is_some_and(crate::archive_view::is_browsable_path);
		let FolderSizes = self.folder_sizes_here(Cx) || Prefs.folder_sizes_everything;
		let OnDisk = Prefs.folder_size_on_disk;
		let Vis = self.visible_cols(Cx);
		let ShowDate = Vis.modified;
		let AgeNow = Vis.modified_age.then(now_ms);
		let ShowCreated = Vis.created;
		let ShowType = Vis.kind;
		let ShowSize = Vis.size;
		let ShowDuration = Vis.duration;
		let ColPlaces = self.col_places(Cx);
		let Drawn = self.drawn_widths(Cx);
		let (TypeW, Cw) = (Drawn.kind, Drawn.cols);
		let NameW = self.name_fixed(Cx);
		let HOff = self.h_off;
		let Grouped = self.grouped();
		let RowH = self.row_h();
		let AgeBadgeH = (f32::from(RowH) - 4.).min(22.);
		let AgeBadgeText = px(f32::from(ListText).min(AgeBadgeH - 4.));
		let AgeBadgeW = px((f32::from(AgeBadgeText) * 4.2).max(56.));
		let (ColTags, ColGit, ColSync) = (Vis.tags, Vis.git, Vis.sync);
		let PropCtx = self.props_row_ctx(Cx);
		let CompareMarks = self.compare_marks(Cx);
		let mut Shown: Option<(usize, usize)> = None;
		let mut Out = Vec::with_capacity(Range.len());
		for r in Range {
			let Vi = if Grouped {
				match self.rows.get(r).cloned() {
					Some(Row::Item(Vi)) => Vi,
					Some(Row::Header(Label, n)) => {
						let Key = Label.to_string();
						Out.push(
							h_flex()
								.id(("grp", r))
								.w_full()
								.h(RowH)
								.px_2()
								.pt_2()
								.gap_2()
								.items_center()
								.text_xs()
								.font_weight(FontWeight::SEMIBOLD)
								.text_color(P.text_secondary)
								.cursor_pointer()
								.hover(|S| S.text_color(P.text))
								.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
								.on_click(Cx.listener(move |This, _, _, Cx| This.select_group(&Key, Cx)))
								.child(self.group_arrow(&Label, Cx))
								.child(crate::i18n::td(&Label))
								.child(div().text_color(P.text_tertiary).child(format!("{n}")))
								.child(div().flex_1().h(px(1.)).bg(P.divider))
								.into_any_element(),
						);
						continue;
					}
					None => break,
				}
			} else {
				r
			};
			let Some(&Ei) = self.visible.get(Vi) else { break };
			if PropCtx.is_some() || ShowDuration {
				Shown = Some(Shown.map_or((Vi, Vi), |(A, B)| (A.min(Vi), B.max(Vi))));
			}
			let PropCells = match &PropCtx {
				Some(c) => self.props_cells(c, Ei, &P, Cx),
				None => Vec::new(),
			};
			let DirPath = (ShowSize && Measurable && self.entries[Ei as usize].is_dir()).then(|| self.path_of(Ei)).flatten();
			let DirSize: Option<String> = DirPath.clone().and_then(|P| {
				if FolderSizes {
					self.folder_size(P, Cx).shown(OnDisk, SizeStep)
				} else {
					self.folder_sizes.get(&P).and_then(|S| S.shown(OnDisk, SizeStep))
				}
			});
			let CalcLink = DirPath.filter(|_| DirSize.is_none());
			let E = &self.entries[Ei as usize];
			let Selected = self.selected.contains(&Ei);
			let Heat = HeatNow.and_then(|Now| entry_heat(E, Now, P.dark));
			let SelAbove = Selected && r > 0 && display_row_selected(&self.rows, &self.visible, &self.selected, Grouped, r - 1);
			let SelBelow = Selected && display_row_selected(&self.rows, &self.visible, &self.selected, Grouped, r + 1);
			let IsCursor = self.cursor == Some(Vi);
			let Dim = E.is_hidden() || E.is_cloud_placeholder() || (crate::cut_marks::any() && self.path_of(Ei).is_some_and(|P| crate::cut_marks::is_cut(&P)));
			let Name: SharedString = crate::rtl::display_text(&self.row_label(E, Ext, renamed.as_ref())).into();
			let Picture = self.row_picture(&RowIcons, Ei, Some(Ei as usize), Cx);
			let Overlay = self.overlay_of(Ei, RowIcons.side, Cx);
			let mut SyncIcons = self.sync_icons(Ei, Vi, ColSync, &P, Cx);
			let E = &self.entries[Ei as usize];
			let GitState = self.git.as_ref().and_then(|G| fw_win::git::state_for_child(G, self.parent_of(Ei)?, &E.name));
			let GitCell = ColGit.then(|| {
				let (Label, Color) = match GitState {
					Some(St) => (git_label(St), git_style(St).1),
					None => ("", P.text_secondary),
				};
				div().w(px(Cw[5])).flex_shrink_0().px_2().flex().text_color(Color).whitespace_nowrap().overflow_hidden().text_ellipsis().child(Self::held_text(Label, Cx))
			});
			let GitBadge = (!ColGit).then_some(()).and(self.git.as_ref()).and_then(|G| {
				let Dir = self.parent_of(Ei)?;
				let St = fw_win::git::state_for_child(G, Dir, &E.name)?;
				let (Letter, Color) = git_style(St);
				Some(
					div()
						.flex_shrink_0()
						.px_1()
						.rounded(px(3.))
						.text_xs()
						.font_weight(FontWeight::SEMIBOLD)
						.text_color(Color)
						.child(Letter),
				)
			});
			let Commit = Vis
				.commit
				.iter()
				.any(|&B| B)
				.then_some(self.git_commits.as_ref())
				.flatten()
				.filter(|_| self.parent_of(Ei) == self.location().path())
				.and_then(|M| M.get(&*E.name));
			let CommitCells: Vec<(ColKey, AnyElement)> = (0..4)
				.filter(|&I| Vis.commit[I])
				.map(|I| {
					let Text: String = match (I, Commit) {
						(_, None) => String::new(),
						(0, Some(c)) => c.message.clone(),
						(1, Some(c)) => c.author.clone(),
						(2, Some(c)) => format::datetime(c.time_ms),
						(_, Some(c)) => c.sha.clone(),
					};
					let Cell = div()
						.w(px(Cw[7 + I]))
						.flex_shrink_0()
						.px_2()
						.flex()
						.text_color(P.text_secondary)
						.whitespace_nowrap()
						.overflow_hidden()
						.text_ellipsis()
						.child(Self::held_text(Text, Cx))
						.into_any_element();
					(ColKey::commit(I), Cell)
				})
				.collect();
			let TagCell = ColTags.then(|| {
				let Store = &Cx.global::<crate::tags::Tags>().0;
				let Ids: Vec<u32> = self.path_of(Ei).map(|path| Store.tags_of(&path).to_vec()).unwrap_or_default();
				let mut Cell = h_flex().w(px(Cw[4])).flex_shrink_0().px_2().gap_1().items_center().overflow_hidden().text_color(P.text_secondary);
				for Id in &Ids {
					if let Some(D) = Store.def(*Id) {
						Cell = Cell.child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(crate::tags::color(D.color)));
						Cell = Cell.child(Self::held_text(crate::i18n::td(&D.name), Cx));
					}
				}
				Cell
			});
			let TagDots = (!ColTags).then_some(()).and(self.path_of(Ei)).and_then(|path| {
				let Store = &Cx.global::<crate::tags::Tags>().0;
				let Ids = Store.tags_of(&path);
				(!Ids.is_empty()).then(|| {
					let mut row = h_flex().gap_0p5().flex_shrink_0();
					for Id in Ids {
						if let Some(D) = Store.def(*Id) {
							row = row.child(div().size(px(8.)).rounded_full().bg(crate::tags::color(D.color)));
						}
					}
					row
				})
			});
			let SyncCell = ColSync.then(|| {
				h_flex().w(px(Cw[6])).flex_shrink_0().px_2().gap_1p5().items_center().overflow_hidden().children(std::mem::take(&mut SyncIcons))
			});
			let CloudBadge = (!SyncIcons.is_empty()).then(|| h_flex().flex_shrink_0().px_1().children(SyncIcons));
			let RenameInput = self.renaming.as_ref().filter(|(I, _)| *I == Ei).map(|(_, Inp)| Inp.clone());
			let RenamingRow = RenameInput.is_some();
			let Grow = RenameInput.as_ref().map_or(0., |Inp| self.details_rename_grow(&Inp.value(Cx), f32::from(RowIcons.side), Window, Cx));
			let Hand = hand_cursor(SingleClick, E.is_dir());
			let NameEl: AnyElement = match RenameInput {
				Some(Inp) => row_rename_frame(P.card_bg, P.accent)
					.flex_1()
					.h(RowH.min(RENAME_SLOT))
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.capture_any_mouse_down(Cx.listener(|This, Ev: &MouseDownEvent, _, Cx| {
						if This.multi.is_some() && Ev.button == MouseButton::Right {
							Cx.stop_propagation();
						}
					}))
					.capture_any_mouse_up(Cx.listener(|This, Ev: &MouseUpEvent, Window, Cx| {
						if This.multi.is_some() && Ev.button == MouseButton::Right {
							Cx.stop_propagation();
							This.multi_rename_menu(Window, Cx);
						}
					}))
					.on_mouse_down_out(Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.commit_rename_if_open(Window, Cx)))
					.child(Inp.render_single(RenameSize::label(ListText), px(2.0f32)))
					.into_any_element(),
				None => {
					let Plain = div()
						.min_w_0()
						.flex_shrink(1.)
						.overflow_hidden()
						.whitespace_nowrap()
						.text_ellipsis()
						.when_some(NameColors.as_ref().and_then(|c| c.of(E)), |D, c| D.text_color(c))
						.when(Dim, |D| D.opacity(0.6))
						.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.name_hit = true))
						.child(Name.clone());
					let Plain = if NamesOnly {
						Self::name_target(Plain, Vi, Ei, false, HoverSelect, Hand, Cx)
					} else { Plain.into_any_element() };
					if Arriving.iter().any(|n| n.eq_ignore_ascii_case(&E.name)) {
						h_flex()
							.min_w_0()
							.flex_shrink(1.)
							.gap_1p5()
							.items_center()
							.child(Plain)
							.child(Icon::pulsing(L::ArrowDownToLine, icon::SM, P.accent))
							.into_any_element()
					} else {
						Plain
					}
				}
			};
			let row = h_flex()
				.id(("row", Vi))
				.role(Role::ListBoxOption)
				.aria_label(Name.clone())
				.when(A11y, |D| D.aria_description(a11y_item_description(E, DirSize.as_deref())))
				.aria_selected(Selected)
				.when(IsCursor, |D| D.aria_active_descendant())
				.group("rowgrp")
				.h(RowH)
				.map(|D| if NameW.is_some() { D.self_start().max_w_full() } else { D.w_full() })
				.px(px(4.))
				.when(!Selected || !SelAbove, |D| D.rounded_tl(theme::RADIUS_SM).rounded_tr(theme::RADIUS_SM))
				.when(!Selected || !SelBelow, |D| D.rounded_bl(theme::RADIUS_SM).rounded_br(theme::RADIUS_SM))
				.items_center()
				.text_size(ListText)
				.relative()
				.when(!NamesOnly && Hand, |D| D.cursor_pointer())
				.when(Selected, |D| D.bg(theme::selected_item(&P, Cx)).child(theme::selection_pill_joined(&P, SelAbove, SelBelow)))
				.when(!Selected && Alternating && Vi % 2 == 1, |D| D.bg(P.stripe()))
				.when_some(Heat.filter(|_| !Selected), |D, H| D.bg(H))
				.when(!Selected, |D| D.hover(|S| S.bg(if Alternating { P.stripe_hover() } else { P.hover })))
				.when(IsCursor && self.focus_walk, |D| {
					D.when(Selected, |D| D.bg(focus_walk_fill(&P))).child(focus_ring(&P, theme::RADIUS_SM))
				})
				.when(!self.focus_walk && cursor_outline(IsCursor, Selected, self.selected.len(), false, self.tc_on), |D| {
					D.child(div().absolute().inset_0().rounded(theme::RADIUS_SM).border_1().border_color(P.selection_border))
				})
				.on_mouse_down(
					MouseButton::Left,
					Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| {
						if NamesOnly && !This.hits_name(Ei, Ev.position) {
							This.text_hit = false;
							This.name_hit = false;
							This.icon_hit = false;
							This.slow_click = None;
							This.hover_pick = None;
							This.row_space_hit = true;
							return;
						}
						This.on_row_mouse_down(Vi, Ev, Window, Cx);
					}),
				)
				.on_mouse_up(MouseButton::Left, Cx.listener(move |This, Ev: &MouseUpEvent, _, Cx| {
					if !NamesOnly || This.hits_name(Ei, Ev.position) {
						This.on_row_mouse_up(Vi, Ev, Cx);
					}
				}))
				.on_mouse_down(
					MouseButton::Right,
					Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| {
						if details_right_click_hits_item(NamesOnly, RenamingRow, This.hits_name(Ei, Ev.position)) {
							This.on_row_right_down(Vi, Ev.position, Window, Cx);
						}
					}),
				)
				.when_some(self.path_of(Ei), |D, path| file_drop_target(D, path, E.is_dir(), &P, Some(Cx.entity().downgrade())))
				.on_mouse_down(MouseButton::Middle, Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| {
					let HitName = This.hits_name(Ei, Ev.position);
					let MiddleUp = Cx.global::<crate::settings::Settings>().middle_click_up;
					if details_middle_click_goes_up(NamesOnly, HitName, MiddleUp) {
						Cx.stop_propagation();
						Window.focus(&This.focus, Cx);
						This.up(Cx);
					} else if !NamesOnly || HitName {
						This.middle_open(Vi, Ev.modifiers.shift, Ev.position, Cx);
					}
				}))
				.child(
					h_flex()
						.h_full()
						.map(|D| match NameW {
							_ if Grow > 0. => D.w(px(self.name_now(Cx) + Grow)).flex_shrink_0(),
							Some(w) => D.w(px(w)).flex_shrink_0(),
							None => D.flex_1().min_w(px(180.)),
						})
						.when(Cx.global::<crate::settings::Settings>().windows_file_explorer_theme, |D| D.pl(px(22.)).pr_2().gap_1p5())
						.when(!Cx.global::<crate::settings::Settings>().windows_file_explorer_theme, |D| D.px_2().gap_2())
						.items_center()
						.overflow_hidden()
						.when(GridLines.columns(), |D| D.relative().child(column_line(&P)))
						.when(Checkboxes, |D| D.child(self.selection_check(Vi, Selected, "rowgrp", &P, Cx)))
						.child(div().flex_shrink_0().on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.icon_hit = true)).child(download_marked(link_marked(
							faded(Picture, Dim, RowIcons.side),
							RowIcons.side,
							E.link,
							Overlay,
						), self.part_frac(Ei))).map(|D| if NamesOnly {
							Self::name_target(D, Vi, Ei, true, HoverSelect, Hand, Cx)
						} else { D.into_any_element() }))
						.child(NameEl)
						.children((Grow == 0. && E.attrs & fw_core::attrs::ENCRYPTED != 0).then(|| Icon::new(L::Lock).size(icon::XS).text_color(P.text_secondary)))
						.children(TagDots.filter(|_| Grow == 0.))
						.children(GitBadge.filter(|_| Grow == 0.))
						.children(CompareMarks.as_ref().filter(|_| Grow == 0.).and_then(|M| self.compare_mark_of(M, Ei)).map(|M| compare::badge(M, Vi)))
						.when(!RenamingRow, |D| {
							D.child(
								div()
									.flex_1()
									.h_full()
									.when(NamesOnly, |D| {
										D.on_mouse_down(
											MouseButton::Right,
											Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.on_background_right_down(Window, Cx)),
										)
									}),
							)
						})
						.children(CloudBadge.filter(|_| Grow == 0.)),
				)
				.child(div().h_full().flex().items_center().flex_shrink(1.).min_w_0().mr(px(-Grow)).overflow_hidden().child(h_flex().h_full().items_center().flex_shrink_0().relative().left(px(-HOff - Grow))
				.children({
					let mut Cells: Vec<(ColKey, AnyElement)> = Vec::new();
					Cells.extend(TagCell.map(|c| (ColKey::Tags, c.into_any_element())));
					Cells.extend(GitCell.map(|c| (ColKey::Git, c.into_any_element())));
					Cells.extend(SyncCell.map(|c| (ColKey::Sync, c.into_any_element())));
					Cells.extend(CommitCells);
					Cells.extend(AgeNow.map(|Now| {
						let Changed = E.modified_ms.max(E.created_ms);
						let Badge = heat_minutes(Changed, Now).zip(heat_badge(Changed, Now, P.dark, P.liquid)).map(|(M, Badge)| {
							h_flex()
								.w(AgeBadgeW)
								.max_w_full()
								.h(px(AgeBadgeH))
								.px(px(5.))
								.items_center()
								.justify_end()
								.rounded(theme::RADIUS_SM)
								.bg(Badge.fill)
								.when_some(Badge.edge, |D, Edge| D.border_1().border_color(Edge))
								.text_color(Badge.text)
								.text_size(AgeBadgeText)
								.line_height(px(AgeBadgeH - 2.))
								.child(div().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(file_age::label(M.round() as u64)))
						});
						let Cell = h_flex().w(px(Cw[11usize])).flex_shrink_0().px_2().items_center().justify_center().overflow_hidden().children(Badge);
						(ColKey::ModifiedAge, Cell.into_any_element())
					}));
					Cells.extend(ShowDate.then(|| (ColKey::Modified, {
					div()
						.w(px(Cw[0]))
						.flex_shrink_0()
						.px_2()
						.flex()
						.text_color(P.text_secondary)
						.whitespace_nowrap()
						.overflow_hidden()
						.text_ellipsis()
						.child(Self::held_text(format::datetime(E.modified_ms), Cx))
						.into_any_element()
					})));
					Cells.extend(ShowCreated.then(|| (ColKey::Created, {
					div()
						.w(px(Cw[1]))
						.flex_shrink_0()
						.px_2()
						.flex()
						.text_color(P.text_secondary)
						.whitespace_nowrap()
						.overflow_hidden()
						.text_ellipsis()
						.child(Self::held_text(format::datetime(E.created_ms), Cx))
						.into_any_element()
					})));
					Cells.extend(ShowType.then(|| (ColKey::Kind,
					div()
						.w(TypeW)
						.flex_shrink_0()
						.px_2()
						.flex()
						.text_color(P.text_secondary)
						.whitespace_nowrap()
						.overflow_hidden()
						.text_ellipsis()
						.child(Self::held_text(
							if SearchMode { self.parent_of(Ei).map(|D| D.to_string_lossy().into_owned()).unwrap_or_default() } else { icons::type_label(E) },
							Cx,
						))
						.into_any_element(),
					)));
					if ShowSize {
					let Cell = div().w(px(Cw[3])).flex_shrink_0().px_2().flex().justify_end().whitespace_nowrap().overflow_hidden();
					let Cell = match CalcLink {
						Some(Dir) => Cell.child(
							div()
								.id(("calc-size", Vi))
								.text_xs()
								.text_color(P.text_tertiary)
								.cursor_pointer()
								.hover(|S| S.text_color(P.accent).underline())
								.overflow_hidden()
								.text_ellipsis()
								.child(t!("Boyutu hesapla"))
								.on_mouse_down(
									MouseButton::Left,
									Cx.listener(move |This, _: &MouseDownEvent, _, Cx| {
										Cx.stop_propagation();
										This.measure_by_hand(Dir.clone(), Cx);
									}),
								),
						),
						None => {
							let Text = if !E.is_dir() { format::size_in_step(E.size, SizeStep) } else { DirSize.clone().unwrap_or_default() };
							Cell.text_color(P.text_secondary).text_ellipsis().child(Self::held_text(Text, Cx))
						}
					};
					Cells.push((ColKey::Size, Cell.into_any_element()));
					}
					Cells.extend(ShowDuration.then(|| (ColKey::Duration, self.duration_cell(Ei, Cw[12usize], &P, Cx))));
					let Cells = in_col_order(&ColPlaces, Cells, PropCells);
					if GridLines.columns() {
						Cells.into_iter().map(|c| h_flex().h_full().flex_shrink_0().relative().child(c).child(column_line(&P)).into_any_element()).collect()
					} else {
						Cells
					}
				})))
				.when(GridLines.rows(), |D| D.child(div().absolute().bottom_0().left_0().right_0().h(px(1.)).bg(P.divider)))
				.on_hover(Cx.listener(move |This, On: &bool, Window, Cx| {
					This.item_hover(Vi, *On, Window, Cx);
					if HoverSelect && !NamesOnly {
						This.hover_row(Vi, *On, Cx);
					}
				}));
			Out.push(row.into_any_element());
		}
		self.props_after_rows(Shown, PropCtx.is_some() || ShowDuration, Cx);
		Out

	}

	fn render_details(&mut self, P: &Palette, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		let Count = self.visible.len();
		if !can_marquee(self.error.is_some(), Count) {
			self.marquee = None;
			self.drag_origin = None;
			self.marquee_over = 0.;
		}
		let ListRowsBefore = std::mem::take(&mut self.list_rows);
		let Shown = Count.max(self.rows.len());
		if self.view_mode == ViewMode::Details && heat_column(Cx.global::<crate::settings::Settings>()) && Count > 0 {
			if self.age_refresh.is_none() {
				self.age_refresh = Some(Cx.spawn(async move |This, Cx| {
					Cx.background_executor().timer(Duration::from_secs(30)).await;
					let _ = This.update(Cx, |View, Cx| {
						View.age_refresh = None;
						Cx.notify();
					});
				}));
			}
		} else {
			self.age_refresh = None;
		}
		let mut SideBar = false;
		let mut ListBody = false;
		let Body: AnyElement = if let Some(Failure) = &self.error {
			if self.location().cloud_address().is_some() {
				#[cfg(windows)]
				let Label = match self.cloud_recovery {
					Some(crate::hyperdrive::Recovery::Setting) => t!("hyperdrive hesabı ayarını aç"),
					Some(crate::hyperdrive::Recovery::Addons) => t!("Eklenti listesini aç"),
					_ => t!("Yeniden dene"),
				};
				#[cfg(not(windows))]
				let Label = t!("Yeniden dene");
				v_flex().size_full().items_center().justify_center().gap_2()
					.child(Icon::new(L::Cloud).size(px(40.)).text_color(P.text_tertiary))
					.child(div().text_color(P.text_secondary).child(Failure.clone()))
					.child(div().id("retry-cloud").role(Role::Button).cursor_pointer().text_color(P.accent)
						.child(Label).on_click(Cx.listener(|This, _, Window, Cx| {
							#[cfg(not(windows))]
							let _ = Window;
							#[cfg(windows)]
							if let Some(action @ (crate::hyperdrive::Recovery::Setting | crate::hyperdrive::Recovery::Addons)) = This.cloud_recovery {
								crate::addons_page::show_cloud_settings(action == crate::hyperdrive::Recovery::Setting, Window, Cx);
								Cx.emit(FolderEvent::OpenInFrontTab(Location::Settings));
								return;
							}
							This.refresh(Cx);
						})))
					.into_any_element()
			} else if Failure == "Erişim reddedildi" && self.location().path().is_some_and(fw_win::grant_access::offered_for) {
				self.access_denied_state(P, Cx)
			} else if fw_win::ListError::is_no_media_text(Failure) {
				let IsOptical = self.location().path().and_then(|path| path.to_str()).and_then(|S| {
					let S = S.strip_prefix(r"\\?\").unwrap_or(S);
					let mut Chars = S.chars();
					let L = Chars.next()?;
					(Chars.next() == Some(':')).then_some(L)
				}).is_some_and(|L| {
					self.places.read(Cx).drives.iter().any(|D| D.kind == fw_win::DriveKind::Optical && D.letter.eq_ignore_ascii_case(&L))
				});
				let icon = if IsOptical { L::Disc3 } else { L::Usb };
				let Sub = if IsOptical { t!("Bir disk takın") } else { t!("Bir disk veya bellek kartı takın") };
				empty_state(P, icon, crate::i18n::td(Failure), Sub).into_any_element()
			} else {
				empty_state(P, L::TriangleAlert, crate::i18n::td(Failure), t!("Klasör açılamadı")).into_any_element()
			}
		} else if Shown == 0 && self.loading && self.load_started.elapsed() >= SLOW_LOAD {
			let Text = self.search_stage.map_or_else(|| t!("Yükleniyor…").to_string(), |S| S.text().to_string());
			empty_state(P, L::LoaderCircle, Text, "").into_any_element()
		} else if Shown == 0 && !self.loading {
			let Msg = if self.filter.query.is_empty() && self.filter.picks.is_empty() && !matches!(self.location(), Location::Search { .. }) { t!("Bu klasör boş") } else { t!("Eşleşen öğe yok") };
			empty_state(P, L::FolderOpen, Msg.to_string(), "").into_any_element()
		} else if self.view_mode == ViewMode::Columns {
			self.render_columns(P, Cx)
		} else if self.column_list(Cx) {
			SideBar = true;
			self.render_column_list(ListRowsBefore, Window, Cx)
		} else if self.view_mode == ViewMode::Grid {
			let Avail = self.content_width - px(12.);
			if self.grid_style == GridStyle::List {
				let S = Cx.global::<crate::settings::Settings>();
				let (Size, Ext) = (S.list_item_width.min(LIST_WIDTHS.len() as u8), ExtDisplay::from_settings(S));
				self.list_size = Size;
				self.list_tile_w = self.list_cell_width(f32::from(Avail), Ext, list_chrome(Cx), Window);
			}
			let Cols = self.grid_cols_now();
			self.grid_cols = Cols;
			ListBody = true;
			if self.photos() {
				let Layout = self.photo_layout_now();
				let last = px(Layout.lines.last().map_or(0, |L| L.units) as f32 * photos::UNIT);
				let Tail = self.list_tail(Layout.total, px(photos::UNIT), last, Cx);
				uniform_list("photos", Layout.total + Tail, Cx.processor(|This, Range, Window, Cx| This.render_photo_units(Range, Window, Cx)))
					.track_scroll(&self.scroll)
					.flex_1()
					.py_2()
					.px(px(6.))
					.into_any_element()
			} else {
				let Rows = if self.grid_grouped() { self.grid_units_now().0.len() } else { Count.div_ceil(Cols) };
				let Line = if self.grid_grouped() { self.grid_slices().1 } else { self.grid_row_h() };
				let Tail = self.list_tail(Rows, Line, self.grid_row_h(), Cx);
				uniform_list("grid", Rows + Tail, Cx.processor(|This, Range, Window, Cx| This.render_grid_rows(Range, Window, Cx)))
					.track_scroll(&self.scroll)
					.flex_1()
					.py_2()
					.px(px(6.))
					.into_any_element()
			}
		} else {
			let NRows = if self.grouped() { self.rows.len() } else { Count };
			ListBody = true;
			let Tail = self.list_tail(NRows, self.row_h(), self.row_h(), Cx);
			uniform_list("rows", NRows + Tail, Cx.processor(|This, Range, Window, Cx| This.render_rows(Range, Window, Cx)))
				.track_scroll(&self.scroll)
				.flex_1()
				.py_1()
				.pl(px(6.))
				.pr(px(6. + self.gutter()))
				.into_any_element()
		};
		let Body = self.wrap_nav_anim(Body, self.view_mode != ViewMode::Columns);
		let PhotoPill = (ListBody && self.photos())
			.then(|| {
				let Off = -f32::from(self.scroll.0.borrow().base_handle.offset().y);
				let Layout = self.photo_layout_now();
				let Label = (Off > 8. + photos::UNIT * 9.).then(|| Layout.header_at(((Off - 8.) / photos::UNIT) as usize).cloned()).flatten()?;
				Some(
					div()
						.absolute()
						.top(px(10.))
						.right(px(22.))
						.px_3()
						.py_1()
						.rounded_full()
						.bg(P.card_bg)
						.border_1()
						.border_color(P.border)
						.text_xs()
						.font_weight(FontWeight::SEMIBOLD)
						.text_color(P.text)
						.child(crate::i18n::td(&Label)),
				)
			})
			.flatten();
		let This = Cx.entity();
		let WidthProbe = canvas(
			move |Bounds, Window, Cx| {
				let Changed = This.update(Cx, |V, Cx| {
					V.content_origin = Bounds.origin;
					V.content_height = Bounds.size.height;
					V.viewport = Window.viewport_size();
					let Changed = V.content_width != Bounds.size.width;
					if Changed {
						V.content_width = Bounds.size.width;
						LAST_CONTENT_WIDTH.with(|w| w.set(Bounds.size.width));
						Cx.notify();
					}
					Changed
				});
				if Changed {
					Window.request_animation_frame();
				}
			},
			|_, _, _, _| {},
		)
		.absolute()
		.size_full();
		let Details = self.view_mode == ViewMode::Details && ListBody;
		self.h_off = if Details { self.h_off.clamp(0., self.sideways_most(Cx)) } else { 0. };
		let Sideways = if Details { self.sideways_bar(P, Cx) } else { None };
		let Header = (self.view_mode == ViewMode::Details).then(|| self.render_header(P, Cx));
		let ParentRow = self.render_parent_row(P, Window, Cx);
		v_flex()
			.size_full()
			.relative()
			.child(WidthProbe)
			.children(Header)
			.child(
				div()
					.id("rows-bg")
					.role(Role::ListBox)
					.aria_label(t!("Dosya listesi"))
					.flex_1()
					.flex()
					.flex_col()
					.on_mouse_down(
						MouseButton::Left,
						Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| {
							Window.focus(&This.focus, Cx);
							let InRow = std::mem::take(&mut This.row_space_hit);
							let Second = is_second_click(Ev.click_count);
							let Double = Second && completes_double(This.first_click.as_ref(), This.load_serial, None);
							This.first_click = (!Second).then(|| FirstClick { load: This.load_serial, name: None });
							if !Second {
								This.col_pick = None;
							} else if !Double && This.finish_col_pick(Cx) {
								return;
							}
							if Double && Cx.global::<crate::settings::Settings>().double_click_up && !(Ev.modifiers.control && Cx.global::<crate::settings::Settings>().ctrl_double_new_tab) {
								This.up(Cx);
								return;
							}
							if !(Ev.modifiers.control || Ev.modifiers.shift) && !This.selected.is_empty() {
								This.selected.clear();
								This.bump_selection();
								This.focus_walk = false;
								Cx.notify();
							}
							This.begin_marquee(Ev, InRow, Cx);
						}),
					)
					.on_mouse_down(
						MouseButton::Middle,
						Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
							if std::mem::take(&mut This.middle_item_hit) {
								return;
							}
							if Cx.global::<crate::settings::Settings>().middle_click_up {
								Cx.stop_propagation();
								Window.focus(&This.focus, Cx);
								This.up(Cx);
							}
						}),
					)
					.on_mouse_down(
						MouseButton::Right,
						Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
							This.on_background_right_down(Window, Cx);
						}),
					)
					.on_mouse_up(
						MouseButton::Right,
						Cx.listener(|This, _: &MouseUpEvent, Window, Cx| {
							if This.right_press.take().is_some() {
								This.show_context_menu(false, Window, Cx);
							}
						}),
					)
					.on_mouse_up(
						MouseButton::Left,
						Cx.listener(|This, _: &MouseUpEvent, _, Cx| {
							This.drag_origin = None;
							if This.marquee.take().is_some() {
								Cx.notify();
							}
						}),
					)
					.on_mouse_up_out(
						MouseButton::Left,
						Cx.listener(|This, _: &MouseUpEvent, _, Cx| {
							This.drag_origin = None;
							if This.marquee.take().is_some() {
								Cx.notify();
							}
						}),
					)
					.relative()
					.child({
						let Me = Cx.entity().downgrade();
						canvas(
							|_, _, _| {},
							move |Bounds, _, Window, Cx| {
								let View = Me.clone();
								Window.on_mouse_event(move |Ev: &MouseMoveEvent, Phase, Window, Cx| {
									if Phase != DispatchPhase::Capture {
										return;
									}
									let _ = View.update(Cx, |V, Cx| {
										if std::mem::take(&mut V.pointer_away) {
											Cx.notify();
										}
										if let Some((At, Grabbed)) = V.right_press {
											if Ev.pressed_button != Some(MouseButton::Right) {
												V.right_press = None;
											} else if (Ev.position - At).x.abs() + (Ev.position - At).y.abs() > px(8.) {
												V.right_press = None;
												V.start_drag_out(Grabbed, Window, Cx);
											}
											return;
										}
										if V.marquee.is_none() {
											V.on_drag_motion(Ev, Window, Cx);
										}
										if V.marquee.is_none() {
											return;
										}
										if Ev.pressed_button == Some(MouseButton::Left) {
											V.marquee_moved(Ev.position, Bounds, Cx);
										} else {
											V.marquee = None;
											Cx.notify();
										}
									});
								});
								let View = Me.clone();
								Window.on_mouse_event(move |_: &MouseExitEvent, _, _, Cx| {
									let _ = View.update(Cx, |V, Cx| {
										if !V.pointer_away {
											V.pointer_away = true;
											crate::hover_tip::dismiss(Cx);
											Cx.notify();
										}
									});
								});
								let Pinch = Me.clone();
								Window.on_mouse_event(move |Ev: &PinchEvent, Phase, _, Cx| {
									if Phase != DispatchPhase::Capture || !Bounds.contains(&Ev.position) {
										return;
									}
									if !Cx.global::<crate::settings::Settings>().pinch_zoom {
										return;
									}
									let _ = Pinch.update(Cx, |V, Cx| {
										let (Steps, Rest) = pinch_steps(V.pinch_acc, Ev.delta);
										V.pinch_acc = Rest;
										for Step in Steps {
											V.zoom(Step, Cx);
										}
									});
									Cx.stop_propagation();
								});
								if Cx.global::<crate::settings::Settings>().swipe_history {
									let Pane = Me.clone();
									Window.on_mouse_event(move |Ev: &ScrollEvent, Phase, _, Cx| {
										use gpui::TouchPhase;
										use swipe::{Action, Swipe};
										if Phase != DispatchPhase::Capture {
											return;
										}
										let ScrollDelta::Pixels(D) = Ev.delta else { return };
										let Used = Pane.update(Cx, |V, Cx| {
											let M = &Ev.modifiers;
											if !Bounds.contains(&Ev.position) || M.control || M.alt || M.shift || M.platform
												|| matches!(Ev.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled)
											{
												V.history_swipe = Swipe::Idle;
												return false;
											}
											let Start = Ev.touch_phase == TouchPhase::Started;
											if Start && (V.view_mode == ViewMode::Columns || V.column_list(Cx)
												|| (V.view_mode == ViewMode::Details && V.sideways_most(Cx) >= 1.))
											{
												V.history_swipe = Swipe::Idle;
												return false;
											}
											match V.history_swipe.update(Start, D.x.into(), D.y.into()) {
												Action::Scroll => return false,
												Action::Back if V.can_back(Cx) => V.back(Cx),
												Action::Forward if V.can_forward(Cx) => V.forward(Cx),
												_ => {}
											}
											true
										}).unwrap_or(false);
										if Used {
											Cx.stop_propagation();
										}
									});
								}
								let Side = Me.clone();
								Window.on_mouse_event(move |Ev: &ScrollEvent, Phase, _, Cx| {
									if Phase != DispatchPhase::Capture || Ev.modifiers.control || !Bounds.contains(&Ev.position) {
										return;
									}
									let (X, Y) = match Ev.delta {
										ScrollDelta::Lines(P) => (P.x * 40., P.y * 40.),
										ScrollDelta::Pixels(P) => (f32::from(P.x), f32::from(P.y)),
									};
									let Dx = if X != 0. { X } else if Ev.modifiers.shift { Y } else { 0. };
									if Dx == 0. {
										return;
									}
									let Used = Side
										.update(Cx, |V, Cx| {
											if V.view_mode != ViewMode::Details || V.sideways_most(Cx) < 1. {
												return false;
											}
											let To = V.h_off - Dx;
											V.scroll_sideways_to(To, Cx);
											true
										})
										.unwrap_or(false);
									if Used {
										Cx.stop_propagation();
									}
								});
								let Me = Me.clone();
								Window.on_mouse_event(move |Ev: &ScrollEvent, Phase, _, Cx| {
									if Phase != DispatchPhase::Capture || !Ev.modifiers.control || !Bounds.contains(&Ev.position) {
										return;
									}
									if Cx.global::<crate::settings::Settings>().ctrl_wheel_scrolls {
										return;
									}
									let Dy = match Ev.delta {
										ScrollDelta::Lines(P) => {
											fw_win::appvolume::notches_of_lines(if P.y != 0. { P.y } else { P.x }, fw_win::appvolume::wheel_lines()) * 40.0f32
										}
										ScrollDelta::Pixels(P) => f32::from(if P.y != px(0.) { P.y } else { P.x }),
									};
									let Shift = Ev.modifiers.shift;
									let _ = Me.update(Cx, |V, Cx| {
										let Layouts = Cx.global::<crate::settings::Settings>().ctrl_wheel_layouts;
										V.zoom_acc += Dy;
										while V.zoom_acc >= 40.0f32 || V.zoom_acc <= -40.0f32 {
											let Step = if V.zoom_acc > 0. { 1 } else { -1 };
											V.zoom_acc -= Step as f32 * 40.0f32;
											match (Layouts, Shift) {
												(true, false) => V.step_layout(Step, Cx),
												(true, true) => V.step_size(Step, Cx),
												(false, _) => V.zoom(Step, Cx),
											}
										}
									});
									Cx.stop_propagation();
								});
							},
						)
						.absolute()
						.size_full()
					})
					.on_scroll(Cx.listener(|This, _: &ScrollEvent, _, Cx| {
						crate::flip_tiles::stop(Cx);
						crate::sound_tiles::stop(Cx);
						if This.grid_hover.take().is_some() {
							Cx.notify();
						}
					}))
					.on_hover(Cx.listener(|This, On: &bool, _, Cx| {
						if !*On && This.grid_hover.take().is_some() {
							Cx.notify();
						}
					}))
					.on_drag_move::<ExternalPaths>(Cx.listener(|This, Ev: &DragMoveEvent<ExternalPaths>, Window, Cx| {
						let Inside = Ev.bounds.contains(&Ev.event.position);
						let menu = &Cx.global::<crate::settings::Settings>().menu;
						let RingOn = menu.convert_ring;
						let (RingOwns, Notify, Wait) = if Inside || This.ring.open.is_some() {
							This.ring_drag_move(Ev.event.position - Ev.bounds.origin, Ev.drag(Cx).paths(), RingOn)
						} else {
							(false, false, None)
						};
						if Notify {
							Cx.notify();
						}
						if let Some(Serial) = Wait {
							Cx.spawn(async move |This, Cx| {
								Cx.background_executor().timer(crate::convert_ring::DWELL).await;
								let _ = This.update(Cx, |V, Cx| V.ring_open(Serial, Cx));
							})
							.detach();
						}
						if !RingOwns
							&& Inside
							&& let Some(Dir) = This.current_dir().or_else(|| This.shell_dest())
						{
							show_drop_effect(Ev.drag(Cx).paths(), &Dir);
						}
						let Speed = if Inside && !RingOwns {
							drag_edge_speed(f32::from(Ev.event.position.y - Ev.bounds.top()), f32::from(Ev.bounds.size.height))
						} else {
							0.
						};
						This.drag_near_edge(Speed, Window, Cx);
					}))
					.on_drop(Cx.listener(|This, Paths: &ExternalPaths, _, Cx| {
						This.drag_edge = None;
						This.ring.end();
						if let Some(Dir) = This.current_dir() {
							drop_and_select(Cx.entity().downgrade(), Paths, Dir, Cx);
						} else if let Some(Dest) = This.shell_dest() {
							let View = Cx.entity().downgrade();
							crate::workspace::drop_files_then(Paths, Dest, Cx, move |_, Cx| {
								let _ = View.update(Cx, |V, Cx| V.refresh(Cx));
							});
						}
					}))
					.children(ParentRow)
					.child(Body)
					.children(self.render_marquee(P))
					.children(PhotoPill)
					.children(self.ring.open.as_ref().map(|r| {
						if crate::settings::animations() {
							Window.request_animation_frame();
						}
						let Click = r.mode == crate::convert_ring::Mode::Click;
						let Half = crate::convert_ring::box_half(r.targets.len());
						let Corner = self.content_origin + r.center - point(px(Half), px(Half));
						deferred(anchored().position(Corner).child(
						div()
							.id("convert-ring")
							.size(px(Half * 2.))
							.occlude()
							.on_drop(Cx.listener(|This, _: &ExternalPaths, Window, Cx| This.ring_drop(Window, Cx)))
							.when(Click, |D| {
								D.on_mouse_move(Cx.listener(|This, Ev: &MouseMoveEvent, _, Cx| {
									let Origin = This.content_origin;
									if let Some(Ring) = This.ring.open.as_mut() {
										let At = Ev.position - Origin - Ring.center;
										if Ring.point_at(f32::from(At.x), f32::from(At.y)) {
											Cx.notify();
										}
									}
								}))
								.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
									Cx.stop_propagation();
									This.ring_drop(Window, Cx);
								}))
								.on_mouse_down(MouseButton::Middle, Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
									Cx.stop_propagation();
									This.ring_drop(Window, Cx);
								}))
								.on_mouse_down(MouseButton::Right, Cx.listener(|This, _: &MouseDownEvent, _, Cx| {
									Cx.stop_propagation();
									This.ring.end();
									Cx.notify();
								}))
								.on_mouse_down_out(Cx.listener(|This, _: &MouseDownEvent, _, Cx| {
									This.ring.end();
									Cx.notify();
								}))
							})
							.child(r.render(P, point(px(Half), px(Half)))),
						))
						.with_priority(2)
					}))
					.when(ListBody && Cx.global::<crate::settings::Settings>().show_scrollbar, |D| {
						D.child(
							Scrollbar::list("list-scrollbar", &self.scroll, match scrollbar_mode() {
								ScrollbarMode::Always => ScrollbarMode::Always,
								_ => ScrollbarMode::Hover,
							}),
						)
					})
					.when(SideBar && Cx.global::<crate::settings::Settings>().show_scrollbar, |D| {
						D.child(Scrollbar::horizontal("list-hscrollbar", &self.scroll.0.borrow().base_handle, scrollbar_mode()))
					})
					.children(Sideways),
			)
			.into_any_element()

	}

	fn home_tile_click(&mut self, path: PathBuf, Ev: &ClickEvent, Cx: &mut Context<Self>) {

		let Single = home_tile_opens_on_single_click(Cx.global::<crate::settings::Settings>().single_click);
		self.home_reveal = None;
		self.home_tile = None;
		if !self.picking && !Single && Ev.click_count() < 2 {
			self.home_selected = Some(path);
			Cx.notify();
			return;
		}
		self.navigate(Location::Path(path), Cx);

	}

	fn home_arrow(&mut self, Step: HomeMove, Cx: &mut Context<Self>) -> bool {

		if !matches!(self.location(), Location::Home) {
			return false;
		}
		let item = |G: &[HomeGroup], (Gi, I): (usize, usize)| G.get(Gi).and_then(|G| G.items.get(I)).map(|(P, _)| P.clone());
		let At = self.home_at.filter(|&At| self.home_selected.is_some() && item(&self.home_groups, At) == self.home_selected).or_else(|| {
			let Sel = self.home_selected.as_ref()?;
			self.home_groups.iter().enumerate().find_map(|(Gi, G)| G.items.iter().position(|(P, _)| P == Sel).map(|I| (Gi, I)))
		});
		let Shape: Vec<(usize, usize)> = self.home_groups.iter().map(|G| (G.cols, G.items.len())).collect();
		let Rows = home_page_rows(f32::from(self.home_scroll.bounds().size.height), self.home_tile_h);
		let Step = match (gpui::layout_rtl(), Step) {
			(true, HomeMove::Left) => HomeMove::Right,
			(true, HomeMove::Right) => HomeMove::Left,
			_ => Step,
		};
		if let Some(Next) = home_jump(&Shape, At, Step, Rows) {
			self.home_select(Next, Cx);
		}
		true

	}

	fn home_select(&mut self, At: (usize, usize), Cx: &mut Context<Self>) {

		self.home_at = Some(At);
		self.home_tile = self.home_groups.get(At.0).map(|G| (G.kind, At.1));
		self.home_selected = self.home_groups.get(At.0).and_then(|G| G.items.get(At.1)).map(|(P, _)| P.clone());
		let first = self.home_groups.iter().position(|G| !G.items.is_empty());
		self.home_reveal = Some(first == Some(At.0) && At.1 < self.home_groups[At.0].cols.max(1));
		Cx.notify();

	}

	fn home_typeahead(&mut self, Typed: &str, Now: Instant, Cx: &mut Context<Self>) -> bool {

		if !matches!(self.location(), Location::Home) {
			return false;
		}
		let Fresh = Now.duration_since(self.typeahead.1) > std::time::Duration::from_millis(900);
		if Fresh {
			self.typeahead.0.clear();
		}
		self.typeahead.0.push_str(&fw_core::entry::fold_case(Typed));
		self.typeahead.1 = Now;
		let Names: Vec<Vec<String>> = self.home_groups.iter().map(|G| G.names.iter().map(|n| fw_core::entry::fold_case(n)).collect()).collect();
		let At = self.home_at.filter(|&(G, I)| self.home_groups.get(G).and_then(|G| G.items.get(I)).map(|(P, _)| P) == self.home_selected.as_ref());
		let Some(Found) = home_find(&Names, At, &self.typeahead.0, Fresh) else { return false };
		self.home_select(Found, Cx);
		true

	}

	fn home_enter(&mut self, Cx: &mut Context<Self>) -> bool {

		if !matches!(self.location(), Location::Home) {
			return false;
		}
		let Some(path) = self.home_selected.clone() else { return false };
		let Some(&(_, IsDir)) = self.home_groups.iter().flat_map(|G| &G.items).find(|(P, _)| *P == path) else { return false };
		if IsDir {
			self.navigate(Location::Path(path), Cx);
		} else if self.picking {
			Cx.emit(FolderEvent::Picked(vec![path]));
		} else {
			open_in_background(path, Cx);
		}
		true

	}

	fn show_home_context_menu(&mut self, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon};

		let Me = Cx.entity().downgrade();
		let HomeHidden = Cx.global::<crate::settings::Settings>().home_hidden.clone();
		let mut Items = Vec::new();

		{
			let Me = Me.clone();
			Items.push(
				Item::action(t!("Yenile"), MenuIcon::Lucide(L::RotateCw), move |_, Cx| {
					let _ = Me.update(Cx, |V, Cx| V.refresh(Cx));
				})
				.hint("F5"),
			);
		}

		if !self.picking {
			Items.push(Item::Separator);
			Items.push(
				Item::action(t!("Yeni sekme"), MenuIcon::Lucide(L::Plus), move |Window, Cx| {
					Window.dispatch_action(Box::new(crate::actions::NewTab), Cx);
				})
				.hint("Ctrl+T"),
			);
			Items.push(
				Item::action(t!("Yeni pencere"), MenuIcon::Lucide(L::AppWindow), move |Window, Cx| {
					Window.dispatch_action(Box::new(crate::actions::NewWindow), Cx);
				})
				.hint("Ctrl+N"),
			);
		}

		const SECTIONS: [(&str, &str); 6] = [
			("quick", "Hızlı Erişim"),
			("drives", "Sürücüler"),
			("devices", "Cihazlar"),
			("network", "Ağ konumları"),
			("tags", "Etiketler"),
			("recent", "Son kullanılanlar"),
		];
		let SectionItems: Vec<Item> = SECTIONS
			.iter()
			.map(|&(Key, Label)| {
				let On = !HomeHidden.iter().any(|H| H == Key);
				Item::action(crate::i18n::t(Label), MenuIcon::None, move |_, Cx| {
					crate::settings::update(Cx, |S| {
						S.home_hidden.retain(|H| H != Key);
						if On {
							S.home_hidden.push(Key.to_string());
						}
					});
				})
				.checked(On)
			})
			.collect();

		Items.push(Item::Separator);
		Items.push(Item::sub(t!("Ana sayfa bölümleri"), MenuIcon::Lucide(L::House), SectionItems));

		if !self.picking {
			Items.push(
				Item::action(t!("Ayarlar"), MenuIcon::Lucide(L::Settings), move |Window, Cx| {
					Window.dispatch_action(Box::new(crate::actions::GoSettings), Cx);
				})
				.hint("Ctrl+,"),
			);
		}

		crate::fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Pos, Window, Cx);

	}

	fn render_home(&mut self, P: &Palette, Window: &Window, Cx: &mut Context<Self>) -> AnyElement {

		let places = self.places.read(Cx);
		let Pinned = places.pinned.clone();
		let Drives = places.drives.clone();
		let WindowsFileExplorerTheme = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let SidebarWindowsIcons = Cx.global::<crate::settings::Settings>().sidebar_windows_icons;
		let Devices = places.devices.clone();
		let Network = places.network.clone();
		let (Hidden, Cleared, Removed) = {
			let S = Cx.global::<crate::settings::Settings>();
			(S.home_hidden.clone(), S.recent_cleared_ms, S.recent_removed.clone())
		};
		let Shown = |K: &str| !Hidden.iter().any(|H| H == K);
		let HiddenRecent = Cx.global::<crate::settings::Settings>().recent_hidden.clone();
		let mut AllRecent = places::recent_without_pub(places.recent.iter().filter(|r| r.used_ms > Cleared).cloned().collect(), &Removed);
		AllRecent.retain(|r| {
			let path = r.target.to_string_lossy();
			!HiddenRecent.iter().any(|H| H.hides(&path, r.used_ms))
		});
		let NowMs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as i64);
		let mut recent: Vec<places::Recent> = AllRecent
			.iter()
			.filter(|r| self.recent_when.keeps(r.created_ms, NowMs) && self.recent_size.keeps(r.size, r.is_dir))
			.cloned()
			.collect();
		sort_recent(&mut recent, self.recent_sort);
		let SelectedRemovals: Vec<(String, i64)> = AllRecent
			.iter()
			.filter(|r| self.recent_selected.contains(&r.target))
			.map(|r| (r.target.to_string_lossy().into_owned(), r.used_ms))
			.collect();
		let RecentOff = places.recent_off;
		let tags: Vec<(u32, String, u32, usize)> = {
			let Store = &Cx.global::<crate::tags::Tags>().0;
			Store.defs.iter().map(|D| (D.id, D.name.clone(), D.color, Store.paths_with(D.id).len())).collect()
		};
		let HomeSelected = self.home_selected.clone();
		let HomeProbeView = Cx.entity();
		let SelTile = self.home_tile.filter(|&(Kind, I)| {
			self.home_groups.iter().find(|G| G.kind == Kind).and_then(|G| G.items.get(I)).map(|(P, _)| P) == self.home_selected.as_ref()
		});
		let Picked = move |Kind: u8, I: usize, path: &Path| HomeSelected.as_deref() == Some(path) && SelTile.is_none_or(|t| t == (Kind, I));
		let Card = |Id: ElementId| {
			v_flex()
				.id(Id)
				.p_3()
				.gap_2()
				.min_w_0()
				.rounded(theme::RADIUS)
				.bg(P.tile_bg)
				.border_1()
				.border_color(P.border)
				.cursor_pointer()
				.hover(|S| S.bg(P.tile_hover))
		};
		let Section = |Title: &'static str| div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(P.text).when(crate::i18n::active().is_rtl(), |D| D.flex()).child(Title);
		let Freedesktop = matches!(crate::settings::icon_theme(), crate::settings::IconThemePref::Freedesktop);
		let Pack = crate::settings::icon_theme_pack();
		let PackIcon = |Cx: &mut Context<Self>, Names: &[&'static str], Size: f32| -> Option<Arc<RenderImage>> {
			if !Freedesktop || Pack.is_empty() || Names.is_empty() {
				return None;
			}
			let px = (Size as u32).max(crate::image_cache::ICON_PX);
			match self.images.update(Cx, |c, Cx| c.pack_picture_for_names(&Pack, Names, px, Cx)) {
				crate::image_cache::PackPicture::Ready(Im) => Some(Im),
				_ => None,
			}
		};
		let ItemIcon = |Cx: &mut Context<Self>, path: &std::path::Path, Names: &[&'static str], Cat: crate::icons::Category, Ext: &str, IsDir: bool, Size: f32| -> Option<Arc<RenderImage>> {
			if !Freedesktop || Pack.is_empty() {
				return None;
			}
			let px = (Size as u32).max(crate::image_cache::ICON_PX);
			let Own = matches!(Ext.to_ascii_lowercase().as_str(), "exe" | "lnk");
			let Kind = if IsDir { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File };
			let Name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
			let entry = fw_core::Entry::new(&Name, Kind, 0, 0, 0, if IsDir { 0x10 | 0x1 } else { 0x20 });
			let Dir = path.parent().unwrap_or_else(|| std::path::Path::new(""));
			let Names: Vec<&'static str> = if Own { Vec::new() } else { Names.to_vec() };
			let _ = Cat;
			match self.images.update(Cx, |c, Cx| c.themed_or_native_picture(Dir, &entry, &Names, px, true, Cx)) {
				crate::image_cache::PackPicture::Ready(Im) => Some(Im),
				_ => None,
			}
		};
		let AnimSeq = std::cell::Cell::new(0usize);
		let HomeIcon = |Picture: Option<Arc<RenderImage>>, Fallback: L, Size: f32, Color: Option<Hsla>| -> AnyElement {
			match Picture {
				Some(Pic) if Pic.frame_count() > 1 => {
					AnimSeq.set(AnimSeq.get() + 1);
					img(Pic).size(px(Size)).object_fit(ObjectFit::Contain).id(("home-anim-icon", AnimSeq.get())).into_any_element()
				}
				Some(Pic) => img(Pic).size(px(Size)).object_fit(ObjectFit::Contain).into_any_element(),
				None => {
					let icon = Icon::new(Fallback).size(px(Size));
					match Color {
						Some(Color) => icon.text_color(Color).into_any_element(),
						None => icon.into_any_element(),
					}
				}
			}
		};

		let Avail = f32::from(self.content_width) - 48.;
		let mut Nav: Vec<HomeGroup> = Vec::new();
		if Shown("quick") {
			Nav.push(HomeGroup { cols: tile_cols(Avail, 140., 220., 12.) as usize, items: Pinned.iter().map(|F| (F.path.clone(), true)).collect(), names: Pinned.iter().map(|F| crate::places::pin_title(F, &Cx.global::<crate::settings::Settings>().pinned_names)).collect(), kind: 0 });
		}
		let mut PinnedGrid = div().grid().grid_cols(tile_cols(Avail, 140., 220., 12.)).gap_3();
		let Labels = {
			let Names = &Cx.global::<crate::settings::Settings>().pinned_names;
			let Named: Vec<(String, &std::path::Path)> = Pinned.iter().map(|F| (crate::places::pin_title(F, Names), F.path.as_path())).collect();
			crate::places::pin_labels(&Named)
		};
		for (I, F) in Pinned.into_iter().enumerate() {
			let path = F.path.clone();
			let MenuPath = F.path.clone();
			let ShellIcon = if WindowsFileExplorerTheme || SidebarWindowsIcons {
				self.images.update(Cx, |Images, Cx| {
					Images.shell_icon_ui(&path.to_string_lossy(), 28, Cx)
				})
			} else {
				self.images.update(Cx, |Images, Cx| {
					Images.custom_folder_icon_ui(&path, 28, Cx)
				})
			};
			let mut Names = crate::icon_theme::special_folder_names(&F.path).to_vec();
			Names.extend_from_slice(crate::icon_theme::FOLDER_NAMES);
			let Picture = ItemIcon(Cx, &F.path, &Names, Category::Folder, "", true, 28.);
			PinnedGrid = PinnedGrid.child(
				Card(("pin", I).into())
					.child(HomeIcon(Picture.or(ShellIcon), F.icon, 28., (!WindowsFileExplorerTheme).then_some(P.accent)))
					.child(div().text_sm().when(crate::i18n::active().is_rtl(), |D| D.flex()).child(Labels[I].clone()))
					.when(Picked(0, I, &path), |D| D.bg(P.selection).border_color(P.accent).child(home_reveal_probe(HomeProbeView.clone())))
					.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| This.home_tile_click(path.clone(), Ev, Cx)))
					.on_mouse_down(
						MouseButton::Right,
						Cx.listener(move |_, _: &MouseDownEvent, _, Cx| {
							Cx.stop_propagation();
							Cx.emit(FolderEvent::SidebarMenu(MenuPath.clone()));
						}),
					),
			);
		}

		let SplitDrives = Cx.global::<crate::settings::Settings>().home_split_drives;
		let DrivesList = Cx.global::<crate::settings::Settings>().home_drives_list;

		let mut DriveCards: [Vec<AnyElement>; 3] = Default::default();
		let mut DriveRoots: [Vec<(PathBuf, bool)>; 3] = Default::default();
		let mut DriveNames: [Vec<String>; 3] = Default::default();
		for (I, D) in Drives.into_iter().enumerate() {
			let slot = if !SplitDrives {
				0
			} else {
				match D.kind {
					fw_win::DriveKind::Removable | fw_win::DriveKind::Optical => 1,
					fw_win::DriveKind::Network => 2,
					_ => 0,
				}
			};
			let Root = D.root.clone();
			let UsageRoot = D.root.clone();
			let ShellIcon = if WindowsFileExplorerTheme {
				self.images.update(Cx, |Images, Cx| {
					Images.shell_icon_ui(&Root.to_string_lossy(), 28, Cx)
				})
			} else {
				None
			};
			let CloudMount = crate::places::is_google_drive_mount(&D);
			let Frac = D.used_fraction();
			let BarColor = if Frac > 0.9 { P.danger } else { P.accent };
			let MenuRoot = Root.clone();
			DriveRoots[slot].push((Root.clone(), true));
			DriveNames[slot].push(crate::places::drive_name(&D));
			let DriveTile = (slot as u8 + 1, DriveRoots[slot].len() - 1);
			if DrivesList {
				let Full: SharedString = crate::places::drive_name(&D).into();
				let Tip = Full.clone();
				let Sized = |Text: String| h_flex().w(px(100.0f32)).flex_shrink_0().justify_end().whitespace_nowrap().child(Text);
				DriveCards[slot].push(
					h_flex()
						.id(("drive", I))
						.h(px(36.))
						.px_2()
						.gap_3()
						.items_center()
						.text_sm()
						.rounded(theme::RADIUS_SM)
						.border_1()
						.border_color(transparent_black())
						.cursor_pointer()
						.hover(|S| S.bg(P.hover))
						.child(
							h_flex()
								.w(px(280.0f32))
								.min_w_0()
								.gap_2()
								.items_center()
								.child(HomeIcon(PackIcon(Cx, places::drive_icon_names(D.kind), 20.).or(ShellIcon), places::drive_icon(&D), 20., (!WindowsFileExplorerTheme).then_some(P.text_secondary)))
								.child(
									div()
										.id(("drive-name", I))
										.min_w_0()
										.overflow_hidden()
										.text_ellipsis()
										.whitespace_nowrap()
										.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
										.when(crate::i18n::active().is_rtl(), |D| D.flex()).child(Full),
								),
						)
						.child(
							div()
								.w(px(220.0f32))
								.flex_shrink_0()
								.h(px(if CloudMount { 24. } else { 14. }))
								.when(!CloudMount, |Bar| Bar.bg(P.pressed).child(div().h_full().bg(BarColor).w(relative(Frac))))
								.when(CloudMount, |Bar| Bar.text_color(P.text_secondary).child(t!("Bulut kotası için Google One’a bakın"))),
						)
						.child(Sized(if !CloudMount && D.total > 0 { format::size(D.total) } else { String::new() }))
						.child(Sized(if !CloudMount && D.total > 0 { format::size(D.free) } else { String::new() }).text_color(P.text_secondary))
						.child(div().w(px(80.0f32)).flex_shrink_0().pl_2().whitespace_nowrap().text_color(P.text_secondary).child(D.fs.clone()))
						.child(
							div()
								.id(("drive-usage", I))
								.size(px(24.))
								.flex_shrink_0()
								.flex()
								.items_center()
								.justify_center()
								.rounded(theme::RADIUS_SM)
								.hover(|S| S.bg(P.hover))
								.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Disk kullanımını göster"), Cx))
								.on_click(Cx.listener(move |_, _, _, Cx| {
									Cx.stop_propagation();
									Cx.emit(FolderEvent::OpenInNewTab(Location::DiskUsage(UsageRoot.clone())))
								}))
								.child(Icon::new(L::ChartPie).size(icon::SM).text_color(P.text_secondary)),
						)
						.when(Picked(DriveTile.0, DriveTile.1, &Root), |D| D.bg(P.selection).border_color(P.accent).child(home_reveal_probe(HomeProbeView.clone())))
						.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| This.home_tile_click(Root.clone(), Ev, Cx)))
						.on_mouse_down(
							MouseButton::Right,
							Cx.listener(move |_, _: &MouseDownEvent, _, Cx| {
								Cx.stop_propagation();
								Cx.emit(FolderEvent::SidebarMenu(MenuRoot.clone()));
							}),
						)
						.into_any_element(),
				);
				continue;
			}
			DriveCards[slot].push(
				Card(("drive", I).into())
					.min_w_0()
					.child(
						h_flex()
							.gap_3()
							.items_center()
							.child(HomeIcon(PackIcon(Cx, places::drive_icon_names(D.kind), 28.).or(ShellIcon), places::drive_icon(&D), 28., (!WindowsFileExplorerTheme).then_some(P.text_secondary)))
							.child(
								v_flex()
									.flex_1()
									.min_w_0()
									.gap_1()
									.child({
										let Full: SharedString = crate::places::drive_name(&D).into();
										let Tip = Full.clone();
										div()
											.id(("drive-name", I))
											.text_sm()
											.min_w_0()
											.overflow_hidden()
											.text_ellipsis()
											.whitespace_nowrap()
											.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
											.when(crate::i18n::active().is_rtl(), |D| D.flex()).child(Full)
									})
									.when(!CloudMount, |Tile| Tile.child(
										div()
											.h(px(6.))
											.w_full()
											.rounded_full()
											.bg(P.pressed)
											.child(div().h_full().rounded_full().bg(BarColor).w(relative(Frac))),
									))
									.child(
										h_flex()
											.justify_between()
											.gap_2()
											.min_w_0()
											.overflow_hidden()
											.whitespace_nowrap()
											.text_xs()
											.text_color(P.text_secondary)
											.child(div().min_w_0().overflow_hidden().text_ellipsis().child(if CloudMount { t!("Bulut kotası için Google One’a bakın").to_string() } else if D.total > 0 { crate::rtl::capacity_line(&format::size(D.free), t!("boş"), &format::size(D.total)) } else { String::new() }))
											.when(!CloudMount && D.total > 0, |r| r.child(div().flex_shrink_0().child(format!("{}%", (Frac * 100.).round() as u32)))),
									),
							)
							.child(
								div()
									.id(("drive-usage", I))
									.size(px(28.))
									.flex_shrink_0()
									.flex()
									.items_center()
									.justify_center()
									.rounded(theme::RADIUS_SM)
									.hover(|S| S.bg(P.hover))
									.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Disk kullanımını göster"), Cx))
									.on_click(Cx.listener(move |_, _, _, Cx| {
										Cx.stop_propagation();
										Cx.emit(FolderEvent::OpenInNewTab(Location::DiskUsage(UsageRoot.clone())))
									}))
									.child(Icon::new(L::ChartPie).size(icon::MD).text_color(P.text_secondary)),
							),
					)
					.when(Picked(DriveTile.0, DriveTile.1, &Root), |D| D.bg(P.selection).border_color(P.accent).child(home_reveal_probe(HomeProbeView.clone())))
					.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| This.home_tile_click(Root.clone(), Ev, Cx)))
					.on_mouse_down(
						MouseButton::Right,
						Cx.listener(move |_, _: &MouseDownEvent, _, Cx| {
							Cx.stop_propagation();
							Cx.emit(FolderEvent::SidebarMenu(MenuRoot.clone()));
						}),
					)
					.into_any_element(),
			);
		}
		let mut DriveSections: Vec<AnyElement> = Vec::new();
		if Shown("drives") {
			let [Local, Removable, NetworkDrives] = DriveCards;
			let Groups: [(&str, &'static str, Vec<AnyElement>); 3] = if SplitDrives {
				[("drives_local", t!("Yerel diskler"), Local), ("drives_removable", t!("Çıkarılabilir sürücüler"), Removable), ("drives_network", t!("Ağ sürücüleri"), NetworkDrives)]
			} else {
				[("drives", t!("Sürücüler"), Local), ("drives_removable", "", Removable), ("drives_network", "", NetworkDrives)]
			};
			for (((Key, Title, Cards), Roots), Names) in Groups.into_iter().zip(DriveRoots).zip(DriveNames) {
				if Cards.is_empty() || !Shown(Key) {
					continue;
				}
				if DrivesList {
					Nav.push(HomeGroup { cols: 1, items: Roots, names: Names, kind: drive_kind(Key) });
					let Head = |Text: &'static str, w: f32, End: bool| h_flex().w(px(w)).flex_shrink_0().when(End, |D| D.justify_end()).whitespace_nowrap().child(Text);
					let Header = h_flex()
						.h(px(28.))
						.px_2()
						.gap_3()
						.items_center()
						.text_xs()
						.text_color(P.text_secondary)
						.border_b_1()
						.border_color(P.border)
						.child(h_flex().w(px(280.0f32)).min_w_0().when(crate::i18n::active().is_rtl(), |D| D.flex()).child(t!("Ad")))
						.child(Head(t!("Doluluk"), 220.0f32, false))
						.child(Head(t!("Toplam boyut"), 100.0f32, true))
						.child(Head(t!("Boş alan"), 100.0f32, true))
						.child(Head(t!("Dosya sistemi"), 80.0f32, false).pl_2());
					let TableW = 280.0f32 + 220.0f32 + 2. * 100.0f32 + 80.0f32 + 24. + 5. * 12. + 16.;
					DriveSections.push(v_flex().gap_2().child(Section(Title)).child(v_flex().max_w(px(TableW)).gap_0p5().child(Header).children(Cards)).into_any_element());
					continue;
				}
				Nav.push(HomeGroup { cols: tile_cols(Avail, 240., 340., 12.) as usize, items: Roots, names: Names, kind: drive_kind(Key) });
				DriveSections.push(
					v_flex().gap_4().child(Section(Title)).child(div().grid().grid_cols(tile_cols(Avail, 240., 340., 12.)).gap_3().children(Cards)).into_any_element(),
				);
			}
		}

		let HasDevices = !Devices.is_empty();
		let mut DeviceGrid = div().grid().grid_cols(tile_cols(Avail, 240., 340., 12.)).gap_3();
		for (I, D) in Devices.into_iter().enumerate() {
			let Loc = Location::Shell { parsing: D.parsing.clone(), name: D.name.clone() };
			DeviceGrid = DeviceGrid.child(
				Card(("device", I).into())
					.child(
						h_flex()
							.gap_3()
							.items_center()
							.child(HomeIcon(PackIcon(Cx, &["multimedia-player", "drive-removable-media"], 28.), L::Usb, 28., Some(P.text_secondary)))
							.child(div().flex_1().min_w_0().text_sm().overflow_hidden().text_ellipsis().whitespace_nowrap().when(crate::i18n::active().is_rtl(), |D| D.flex()).child(D.name)),
					)
					.on_click(Cx.listener(move |This, _, _, Cx| This.navigate(Loc.clone(), Cx))),
			);
		}

		let mut TagGrid = div().grid().grid_cols(tile_cols(Avail, 140., 220., 12.)).gap_3();
		let HasTags = !tags.is_empty() && Shown("tags");
		for (Id, Name, Color, Count) in tags {
			TagGrid = TagGrid.child(
				Card(("home-tag", Id as usize).into())
					.child(
						h_flex()
							.gap_2()
							.items_center()
							.child(div().size(px(10.)).flex_shrink_0().rounded_full().bg(crate::tags::color(Color)))
							.child(div().flex_1().min_w_0().text_sm().overflow_hidden().text_ellipsis().whitespace_nowrap().when(crate::i18n::active().is_rtl(), |D| D.flex()).child(crate::i18n::td(&Name))),
					)
					.child(div().text_xs().text_color(P.text_secondary).when(crate::i18n::active().is_rtl(), |D| D.flex()).child(crate::i18n::items(Count)))
					.on_click(Cx.listener(move |This, _, _, Cx| This.navigate(Location::Tag(Id), Cx))),
			);
		}

		let mut NetworkGrid = div().grid().grid_cols(tile_cols(Avail, 240., 340., 12.)).gap_3();
		let HasNetwork = !Network.is_empty() && Shown("network");
		if HasNetwork {
			Nav.push(HomeGroup { cols: tile_cols(Avail, 240., 340., 12.) as usize, items: Network.iter().map(|(_, t)| (t.clone(), true)).collect(), names: Network.iter().map(|(n, _)| n.clone()).collect(), kind: 4 });
		}
		for (I, (Name, Target)) in Network.into_iter().enumerate() {
			let ShownTarget = Target.to_string_lossy().into_owned();
			NetworkGrid = NetworkGrid.child(
				Card(("home-net", I).into())
					.child(
						h_flex()
							.gap_3()
							.items_center()
							.child(HomeIcon(PackIcon(Cx, &["folder-network", "network-workgroup"], 28.), L::Network, 28., Some(P.text_secondary)))
							.child(
								v_flex()
									.flex_1()
									.min_w_0()
									.child(div().text_sm().overflow_hidden().text_ellipsis().whitespace_nowrap().when(crate::i18n::active().is_rtl(), |D| D.flex()).child(crate::rtl::display_text(&Name)))
									.child(div().text_xs().text_color(P.text_secondary).overflow_hidden().text_ellipsis().whitespace_nowrap().child(ShownTarget)),
							),
					)
					.when(Picked(4, I, &Target), |D| D.bg(P.selection).border_color(P.accent).child(home_reveal_probe(HomeProbeView.clone())))
					.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| This.home_tile_click(Target.clone(), Ev, Cx))),
			);
		}

		let HasAnyRecent = !AllRecent.is_empty() && Shown("recent");
		let HasRecent = !recent.is_empty() && Shown("recent");
		let RecentOffNote = AllRecent.is_empty() && RecentOff && Shown("recent");
		let RecentFilteredOut = HasAnyRecent && recent.is_empty();
		let HasDevices = HasDevices && Shown("devices");
		if HasRecent {
			Nav.push(HomeGroup { cols: 1, items: recent.iter().map(|r| (r.target.clone(), r.is_dir)).collect(), names: recent.iter().map(|r| r.name.clone()).collect(), kind: 5 });
		}
		self.home_groups = Nav;
		let mut RecentList = v_flex().gap_0p5().when(!crate::i18n::active().is_rtl(), |D| D.max_w(px(900.)));
		let RecentTimes: Vec<String> = if HasRecent { recent.iter().map(|r| format::datetime(r.used_ms)).collect() } else { Vec::new() };
		let TimeW = if HasRecent {
			let Sm = px(f32::from(Window.rem_size()) * 0.875);
			let Font = Window.text_style().font();
			let Ts = Window.text_system();
			let Widest = RecentTimes
				.iter()
				.filter(|S| !S.is_empty())
				.map(|S| {
					let Run = TextRun { len: S.len(), font: Font.clone(), color: Hsla::default(), background_color: None, underline: None, strikethrough: None };
					f32::from(Ts.layout_line(S, Sm, &[Run], None).width)
				})
				.fold(0., f32::max);
			recent_time_width(Widest)
		} else {
			130.
		};
		let WindowsIcons = Cx.global::<crate::settings::Settings>().windows_placeholder_icons;
		for (I, (r, Time)) in recent.into_iter().zip(RecentTimes).enumerate() {
			let E = fw_core::Entry::new(&r.name, if r.is_dir { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File }, 0, 0, 0, if r.is_dir { 0x10 | 0x1 } else { 0x20 });
			let Cat = icons::category(&E);
			let Parent = r.target.parent().map(|P| P.to_string_lossy().into_owned()).unwrap_or_default();
			let Target = r.target.clone();
			let IsDir = r.is_dir;
			let Ext = r.target.extension().and_then(|E| E.to_str()).unwrap_or_default();
			let Names: Vec<&'static str> = if IsDir {
				let mut n = crate::icon_theme::special_folder_names(&r.target).to_vec();
				n.extend_from_slice(crate::icon_theme::FOLDER_NAMES);
				n
			} else if matches!(Ext.to_ascii_lowercase().as_str(), "exe" | "lnk") {
				Vec::new()
			} else {
				crate::icon_theme::image_names(Cat, Ext)
			};
			let Picture = ItemIcon(Cx, &r.target, &Names, Cat, Ext, IsDir, 16.);
			let UseWin = WindowsIcons.applies(IsDir);
			let Picture = match (Picture, r.target.parent()) {
				(None, Some(Dir)) if !Freedesktop || Pack.is_empty() => self.images.update(Cx, |c, Cx| c.icon(Dir, &E, Cx)),
				(None, Some(Dir)) if UseWin => self.images.update(Cx, |c, Cx| c.windows_icon(Dir, &E, crate::image_cache::row_icon_px(), Cx)),
				(Picture, _) => Picture,
			};
			let Shown: String = if IsDir { fw_win::localized::label_if_known(&Target).map_or_else(|| r.name.clone(), |L| L.to_string()) } else { r.name.clone() };
			let SizeText: String = if IsDir { "—".into() } else { r.size.map(format::size).unwrap_or_default() };
			let Selected = self.home_selected.as_deref() == Some(Target.as_path()) && SelTile.is_none_or(|t| t == (5, I));
			let Checked = self.recent_selected.contains(&Target);
			RecentList = RecentList.child(
				h_flex()
					.id(("recent", I))
					.group("rowgrp")
					.h(theme::ROW_H)
					.px_2()
					.gap_3()
					.items_center()
					.rounded(theme::RADIUS_SM)
					.text_sm()
					.when(Selected || Checked, |D| D.bg(theme::selected_item(&P, Cx)))
					.when(Selected, |D| D.child(home_reveal_probe(HomeProbeView.clone())))
					.hover(|S| S.bg(P.hover))
					.cursor_pointer()
					.child(
						div()
							.id(("recent-chk", I))
							.size(px(16.))
							.flex_shrink_0()
							.occlude()
							.flex()
							.items_center()
							.justify_center()
							.rounded(px(4.))
							.border_1()
							.when(Checked, |D| D.bg(P.accent).border_color(P.accent))
							.when(!Checked, |D| D.border_color(P.text_tertiary))
							.when(Checked, |D| D.child(Icon::new(L::Check).size(px(11.)).text_color(P.accent_text)))
							.on_mouse_down(MouseButton::Left, {
								let Target = Target.clone();
								Cx.listener(move |This, _: &MouseDownEvent, _, Cx| {
									Cx.stop_propagation();
									This.recent_chk_at = Some(Instant::now());
									if This.recent_selected.remove(&Target) {
										if This.home_selected.as_deref() == Some(Target.as_path()) {
											This.home_selected = This.recent_selected.iter().next().cloned();
										}
									} else {
										This.recent_selected.insert(Target.clone());
										This.home_selected = Some(Target.clone());
									}
									Cx.notify();
								})
							}),
					)
					.child(match Picture {
						None if UseWin => div().size(px(16.)).flex_shrink_0().into_any_element(),
						Picture => HomeIcon(Picture, icons::icon_for(Cat), 16., Some(theme::kind_color(Cat, P.dark))),
					})
					.child(div().w(px(260.)).flex_shrink_0().overflow_hidden().text_ellipsis().whitespace_nowrap().when(crate::i18n::active().is_rtl(), |D| D.flex()).child(crate::rtl::display_text(&Shown)))
					.child(
						div()
							.flex_1()
							.min_w_0()
							.overflow_hidden()
							.text_ellipsis()
							.whitespace_nowrap()
							.text_color(P.text_tertiary)
							.when(crate::i18n::active().is_rtl(), |D| D.flex()).child(crate::rtl::display_path(&Parent)),
					)
					.child(
						div()
							.min_w(px(80.))
							.flex_shrink_0()
							.when_else(crate::i18n::active().is_rtl(), |D| D.flex(), |D| D.text_right())
							.whitespace_nowrap()
							.text_color(P.text_secondary)
							.child(SizeText),
					)
					.child(
						div()
							.w(px(TimeW))
							.flex_shrink_0()
							.overflow_hidden()
							.text_ellipsis()
							.whitespace_nowrap()
							.text_color(P.text_secondary)
							.when(crate::i18n::active().is_rtl(), |D| D.flex()).child(Time),
					)
					.on_mouse_down(MouseButton::Left, {
						let Target = Target.clone();
						Cx.listener(move |This, Ev: &MouseDownEvent, _, _| This.home_press = Some((Target.clone(), Ev.position)))
					})
					.on_mouse_move(Cx.listener(|This, Ev: &MouseMoveEvent, _, _| {
						let Some((path, At)) = This.home_press.as_ref() else { return };
						if Ev.pressed_button != Some(MouseButton::Left) {
							This.home_press = None;
							return;
						}
						let (Dx, Dy) = (f32::from(Ev.position.x - At.x), f32::from(Ev.position.y - At.y));
						if Dx * Dx + Dy * Dy > 36.0 {
							let path = path.clone();
							This.home_press = None;
							let Shown = This.home_groups.iter().find(|G| G.kind == 5).map(|G| G.items.as_slice()).unwrap_or(&[]);
							crate::ops::drag_paths_out(recent_drag_paths(&path, &This.recent_selected, Shown));
						}
					}))
					.on_mouse_down(MouseButton::Right, {
						let Target = Target.clone();
						Cx.listener(move |This, _: &MouseDownEvent, Window, Cx| {
							Cx.stop_propagation();
							This.home_selected = Some(Target.clone());
							This.home_tile = None;
							Cx.notify();
							if crate::settings::home_recent_own_menu() {
								This.show_context_menu(false, Window, Cx);
								return;
							}
							let path = Target.clone();
							#[cfg(windows)]
							let Shift = unsafe {
								windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0 as i32) < 0
							};
							#[cfg(not(windows))]
							let Shift = false;
							let Extra = vec![
								fw_win::ctxmenu::ExtraItem { id: 2, label: t!("Dosya konumunu aç").to_string(), enabled: true },
								fw_win::ctxmenu::ExtraItem { id: 1, label: t!("Son kullanılanlardan kaldır").to_string(), enabled: true },
							];
							let RemovePath = path.clone();
							let (Tx, Rx) = futures::channel::oneshot::channel::<fw_win::ctxmenu::MenuOutcome>();
							fw_win::sta::run(move |Owner| {
								#[cfg(windows)]
								let Pos = {
									let mut Pt = windows::Win32::Foundation::POINT::default();
									unsafe {
										let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut Pt);
									}
									(Pt.x, Pt.y)
								};
								#[cfg(not(windows))]
								let Pos = (0, 0);
								let Outcome = fw_win::ctxmenu::show_for_one(Owner, &path, Pos, Shift, &Extra).unwrap_or_else(|E| {
									log::warn!("recent item menu: {E:#}");
									fw_win::ctxmenu::MenuOutcome::Dismissed
								});
								let _ = Tx.send(Outcome);
							});
							Cx.spawn(async move |This, Cx| {
								let Outcome = Rx.await.unwrap_or(fw_win::ctxmenu::MenuOutcome::Dismissed);
								if Outcome == fw_win::ctxmenu::MenuOutcome::Custom(2) {
									let _ = This.update(Cx, |V, Cx| V.show_location(&RemovePath, Cx));
								} else if Outcome == fw_win::ctxmenu::MenuOutcome::Custom(1) {
									let At = crate::places::now_ms_pub();
									Cx.update(|Cx| crate::settings::update(Cx, |S| {
										if let Some(E) = S.recent_removed.iter_mut().find(|(q, _)| *q == RemovePath) {
											E.1 = At;
										} else {
											S.recent_removed.push((RemovePath.clone(), At));
										}
									}));
								}
							})
							.detach();
						})
					})
					.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| {
						This.home_press = None;
						if This.recent_chk_at.take().is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
							return;
						}
						let Single = match Cx.global::<crate::settings::Settings>().single_click {
							crate::settings::ClickPref::Never | crate::settings::ClickPref::Home => false,
							crate::settings::ClickPref::Folders => IsDir,
							crate::settings::ClickPref::Always => true,
						};
						if !This.picking && !Single && Ev.click_count() < 2 {
							This.home_selected = Some(Target.clone());
							This.home_tile = None;
							Cx.notify();
							return;
						}
						if IsDir {
							This.navigate(Location::Path(Target.clone()), Cx);
						} else if This.picking {
							if Ev.click_count() >= 2 {
								Cx.emit(FolderEvent::Picked(vec![Target.clone()]));
							} else if let (Some(Dir), Some(Name)) = (Target.parent(), Target.file_name()) {
								This.set_reselect(Name.to_string_lossy().into_owned());
								This.navigate(Location::Path(Dir.to_path_buf()), Cx);
							}
						} else {
							open_in_background(Target.clone(), Cx);
						}
					})),
			);
		}

		let mut WhenChips = h_flex().gap_1().items_center().child(div().text_xs().text_color(P.text_secondary).child(t!("Tarih:")));
		for (Ix, When) in RecentWhen::ALL.into_iter().enumerate() {
			let On = self.recent_when == When;
			WhenChips = WhenChips.child(
				div()
					.id(("recent-when", Ix))
					.px_2()
					.py_0p5()
					.rounded_full()
					.text_xs()
					.cursor_pointer()
					.text_color(if On { P.text } else { P.text_secondary })
					.when(On, |D| D.bg(P.selection))
					.hover(|S| S.bg(P.hover))
					.child(When.label())
					.on_click(Cx.listener(move |This, _, _, Cx| {
						This.recent_when = When;
						This.recent_selected.clear();
						Cx.notify();
					})),
			);
		}
		let mut SizeChips = h_flex().gap_1().items_center().child(div().text_xs().text_color(P.text_secondary).child(t!("Boyut:")));
		for (Ix, Size) in RecentSize::ALL.into_iter().enumerate() {
			let On = self.recent_size == Size;
			SizeChips = SizeChips.child(
				div()
					.id(("recent-size", Ix))
					.px_2()
					.py_0p5()
					.rounded_full()
					.text_xs()
					.cursor_pointer()
					.text_color(if On { P.text } else { P.text_secondary })
					.when(On, |D| D.bg(P.selection))
					.hover(|S| S.bg(P.hover))
					.child(Size.label())
					.on_click(Cx.listener(move |This, _, _, Cx| {
						This.recent_size = Size;
						This.recent_selected.clear();
						Cx.notify();
					})),
			);
		}

		let SizeLabel = match self.recent_sort {
			RecentSort::SizeAsc => format!("{} \u{2191}", t!("Boyut")),
			RecentSort::SizeDesc => format!("{} \u{2193}", t!("Boyut")),
			RecentSort::Opened => t!("Boyut").to_string(),
		};
		let RecentHeader = h_flex()
			.when(!crate::i18n::active().is_rtl(), |D| D.max_w(px(900.)))
			.px_2()
			.gap_3()
			.items_center()
			.text_xs()
			.text_color(P.text_secondary)
			.child(div().w(px(16.)))
			.child(div().w(px(16.)))
			.child(div().w(px(260.)).when(crate::i18n::active().is_rtl(), |D| D.flex()).child(t!("Ad")))
			.child(div().flex_1().min_w_0().when(crate::i18n::active().is_rtl(), |D| D.flex()).child(t!("Yol")))
			.child(
				div()
					.id("recent-size-sort")
					.w(px(80.))
					.flex_shrink_0()
					.when_else(crate::i18n::active().is_rtl(), |D| D.flex(), |D| D.text_right())
					.cursor_pointer()
					.hover(|S| S.text_color(P.text))
					.child(SizeLabel)
					.on_click(Cx.listener(|This, _, _, Cx| {
						This.recent_sort = match This.recent_sort {
							RecentSort::Opened => RecentSort::SizeAsc,
							RecentSort::SizeAsc => RecentSort::SizeDesc,
							RecentSort::SizeDesc => RecentSort::Opened,
						};
						Cx.notify();
					})),
			)
			.child(div().w(px(TimeW)).flex_shrink_0().when(crate::i18n::active().is_rtl(), |D| D.flex()).child(t!("Açılma")));

		let This = Cx.entity();
		let WidthProbe = canvas(
			move |Bounds, Window, Cx| {
				let Changed = This.update(Cx, |V, Cx| {
					V.content_origin = Bounds.origin;
					let Changed = V.content_width != Bounds.size.width;
					if Changed {
						V.content_width = Bounds.size.width;
						LAST_CONTENT_WIDTH.with(|w| w.set(Bounds.size.width));
						Cx.notify();
					}
					Changed
				});
				if Changed {
					Window.request_animation_frame();
				}
			},
			|_, _, _, _| {},
		)
		.absolute()
		.size_full();
		let Scrollbar = Cx.global::<crate::settings::Settings>().show_scrollbar.then(|| Scrollbar::vertical("home-scrollbar", &self.home_scroll, ScrollbarMode::Always));
		div().id("home-page").size_full().relative().child(
		div()
			.id("home")
			.size_full()
			.relative()
			.overflow_y_scroll()
			.track_scroll(&self.home_scroll)
			.on_mouse_down(
				MouseButton::Right,
				Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| {
					Cx.stop_propagation();
					This.show_home_context_menu(Ev.position, Window, Cx);
				}),
			)
			.child(WidthProbe)
			.child(
				v_flex()
					.p_6()
					.gap_4()
					.when(!self.picking, |D| D.children(crate::suggest::invitation(P, NowMs, Cx)))
					.when(crate::suggest::quick_setup_shown(Cx), |D| D.child(crate::suggest::quick_setup(P, Avail, Cx)).child(div().h_2()))
					.when(Shown("quick"), |D| D.child(Section(t!("Hızlı Erişim"))).child(PinnedGrid).child(div().h_2()))
					.children(DriveSections)
					.when(HasDevices, |D| D.child(div().h_2()).child(Section(t!("Cihazlar"))).child(DeviceGrid))
					.when(HasNetwork, |D| D.child(div().h_2()).child(Section(t!("Ağ konumları")).on_mouse_down(MouseButton::Right, Cx.listener(|_, _: &MouseDownEvent, _, Cx| {
						Cx.stop_propagation();
						Cx.emit(FolderEvent::NetworkMenu);
					}))).child(NetworkGrid))
					.when(HasTags, |D| D.child(div().h_2()).child(Section(t!("Etiketler"))).child(TagGrid))
					.when(RecentOffNote, |D| {
						D.child(div().h_2()).child(Section(t!("Son kullanılanlar"))).child(
							div().when(!crate::i18n::active().is_rtl(), |D| D.max_w(px(900.))).text_sm().text_color(P.text_secondary).child(t!(
								"Windows son açılan öğeleri tutmuyor. Burada görmek için Windows Ayarları › Kişiselleştirme › Başlat'ta \"Son açılan öğeleri Başlat'ta, Atlama Listelerinde ve Dosya Gezgini'nde göster\" seçeneğini açın."
							)),
						)
					})
					.when(HasAnyRecent, |D| {
						D.child(div().h_2())
							.child(
								h_flex().when(!crate::i18n::active().is_rtl(), |D| D.max_w(px(900.))).items_center().gap_3().child(
									h_flex()
										.flex_1()
										.min_w_0()
										.flex_wrap()
										.gap_3()
										.items_center()
										.child(Section(t!("Son kullanılanlar")))
										.child(WhenChips)
										.child(SizeChips),
								)
								.child(
									div()
										.id("recent-clear")
										.flex_shrink_0()
										.px_2()
										.py_0p5()
										.rounded(theme::RADIUS_SM)
										.text_xs()
										.text_color(P.text_secondary)
										.cursor_pointer()
										.hover(|S| S.bg(P.hover).text_color(P.text))
										.tooltip(|_, Cx| {
											fw_ui::tooltip::label(t!("Listeyi boşaltır; Windows'un kendi son kullanılanlar listesine dokunulmaz"), Cx)
										})
										.child(t!("Temizle"))
										.on_click(Cx.listener(|This, _, _, Cx| {
											let Now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as i64);
											crate::settings::update(Cx, |S| {
												S.recent_cleared_ms = Now;
												S.recent_hidden.clear();
											});
											This.recent_selected.clear();
											Cx.notify();
										})),
								),
							)
							.when(!self.recent_selected.is_empty(), |D| {
								D.child(
									h_flex().when(!crate::i18n::active().is_rtl(), |D| D.max_w(px(900.))).gap_3().items_center()
										.child(
											div()
												.id("recent-remove")
												.px_2()
												.py_0p5()
												.rounded(theme::RADIUS_SM)
												.text_xs()
												.bg(P.accent)
												.text_color(P.accent_text)
												.cursor_pointer()
												.hover(|S| S.bg(P.hover).text_color(P.text))
												.child(t!("Listeden kaldır"))
												.on_click(Cx.listener(move |This, _, _, Cx| {
													let Items = SelectedRemovals.clone();
													crate::settings::update(Cx, |S| {
														for (path, UsedMs) in Items {
															S.recent_hidden
																.retain(|H| !(H.path.eq_ignore_ascii_case(&path) && H.used_ms == UsedMs));
															S.recent_hidden.push(crate::settings::HiddenRecent { path, used_ms: UsedMs });
														}
														if S.recent_hidden.len() > 2000 {
															let Extra = S.recent_hidden.len() - 2000;
															S.recent_hidden.drain(0..Extra);
														}
													});
													This.recent_selected.clear();
													Cx.notify();
												})),
										)
										.child(
											div()
												.id("recent-sel-clear")
												.px_2()
												.py_0p5()
												.rounded(theme::RADIUS_SM)
												.text_xs()
												.text_color(P.text_secondary)
												.cursor_pointer()
												.hover(|S| S.bg(P.hover).text_color(P.text))
												.child(t!("Seçimi temizle"))
												.on_click(Cx.listener(|This, _, _, Cx| {
													This.recent_selected.clear();
													Cx.notify();
												})),
										),
								)
							})
							.child(RecentHeader)
							.when(RecentFilteredOut, |D| {
								D.child(div().when(!crate::i18n::active().is_rtl(), |D| D.max_w(px(900.))).text_sm().text_color(P.text_secondary).child(t!("Filtreye uyan öğe yok.")))
							})
							.when(HasRecent, |D| D.child(RecentList))
					}),
			),
		)
		.children(Scrollbar)
		.into_any_element()

	}
}

fn is_hyperdownload_part(Name: &str) -> bool {

	let Suffix = ".hdpart";
	Name.get(Name.len().saturating_sub(Suffix.len())..)
		.is_some_and(|Tail| Tail.eq_ignore_ascii_case(Suffix))

}

fn recent_time_width(Widest: f32) -> f32 {

	if !Widest.is_finite() {
		return 130.;
	}
	(Widest.ceil() + 4.).clamp(130., 260.)

}

fn sorted_recent_paths(Selected: &HashSet<PathBuf>) -> Vec<PathBuf> {

	let mut Paths: Vec<PathBuf> = Selected.iter().cloned().collect();
	Paths.sort();
	Paths

}

fn recent_drag_paths(Pressed: &Path, Selected: &HashSet<PathBuf>, Shown: &[(PathBuf, bool)]) -> Vec<PathBuf> {

	if Selected.is_empty() || !Selected.contains(Pressed) {
		return vec![Pressed.to_path_buf()];
	}
	let mut Seen = HashSet::new();
	let mut Out: Vec<PathBuf> = Shown
		.iter()
		.filter(|(P, _)| Selected.contains(P) && Seen.insert(P.clone()))
		.map(|(P, _)| P.clone())
		.collect();
	if Out.len() < Selected.len() {
		let mut Rest: Vec<PathBuf> = Selected.iter().filter(|P| !Seen.contains(*P)).cloned().collect();
		Rest.sort();
		Out.extend(Rest);
	}
	let Pressed = Pressed.to_path_buf();
	crate::ops::from_grabbed(Out, Some(&Pressed))

}

#[cfg(any(windows, test))]
fn recent_items_with_kind(recent: &[places::Recent], Selected: &HashSet<PathBuf>) -> Vec<(PathBuf, bool)> {

	let mut Seen = HashSet::new();
	let mut Out = Vec::new();
	for r in recent {
		if Selected.contains(&r.target) && Seen.insert(r.target.clone()) {
			Out.push((r.target.clone(), r.is_dir));
		}
	}
	Out

}

thread_local! {
	static LAST_CONTENT_WIDTH: std::cell::Cell<Pixels> = const { std::cell::Cell::new(px(900.)) };
}

fn tile_cols(Avail: f32, Min: f32, Max: f32, Gap: f32) -> u16 {

	let Fit = ((Avail + Gap) / (Min + Gap)).floor().max(1.);
	let Need = ((Avail + Gap) / (Max + Gap)).ceil().max(1.);
	Need.min(Fit) as u16

}

fn filled_tile_w(w: f32, Avail: f32, Cols: usize, Gap: f32) -> f32 {
	((Avail - Gap * (Cols as f32 - 1.)) / Cols as f32).floor().max(w)
}

struct HomeGroup {
	cols: usize,
	items: Vec<(PathBuf, bool)>,
	names: Vec<String>,
	kind: u8,
}

fn drive_kind(Key: &str) -> u8 {
	match Key {
		"drives" | "drives_local" => 1,
		"drives_removable" => 2,
		_ => 3,
	}
}

fn reveal_shift(ViewTop: f32, ViewBottom: f32, Top: f32, Bottom: f32, Margin: f32) -> f32 {
	if Bottom - Top + 2. * Margin > ViewBottom - ViewTop || Top < ViewTop + Margin {
		ViewTop + Margin - Top
	} else if Bottom > ViewBottom - Margin {
		ViewBottom - Margin - Bottom
	} else {
		0.
	}
}

fn home_reveal_probe(View: Entity<FolderView>) -> impl IntoElement {
	canvas(
		move |Bounds, Window, Cx| {
			let Moved = View.update(Cx, |V, _| {
				V.home_tile_h = f32::from(Bounds.size.height);
				let Some(ToTop) = V.home_reveal.take() else { return false };
				let (Offset, Area) = (V.home_scroll.offset(), V.home_scroll.bounds());
				let Y = if ToTop {
					0.
				} else {
					f32::from(Offset.y)
						+ reveal_shift(f32::from(Area.top()), f32::from(Area.bottom()), f32::from(Bounds.top()), f32::from(Bounds.bottom()), 8.)
				};
				let Moved = (Y - f32::from(Offset.y)).abs() > 0.5;
				log::debug!(
					"home reveal: tile y {:.0}..{:.0}, view y {:.0}..{:.0}, scroll {:.0} -> {:.0}",
					f32::from(Bounds.top()), f32::from(Bounds.bottom()), f32::from(Area.top()), f32::from(Area.bottom()), f32::from(Offset.y), Y
				);
				if Moved {
					V.home_scroll.set_offset(point(Offset.x, px(Y)));
				}
				Moved
			});
			if Moved {
				Window.request_animation_frame();
			}
		},
		|_, _, _, _| {},
	)
	.absolute()
	.size_full()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeMove {
	Left,
	Right,
	Up,
	Down,
	First,
	Last,
	PageUp,
	PageDown,
}

fn home_jump(Groups: &[(usize, usize)], At: Option<(usize, usize)>, Step: HomeMove, Rows: usize) -> Option<(usize, usize)> {

	let Filled = |G: usize| Groups.get(G).is_some_and(|&(_, Len)| Len > 0);
	match Step {
		HomeMove::First => (0..Groups.len()).find(|&G| Filled(G)).map(|G| (G, 0)),
		HomeMove::Last => (0..Groups.len()).rev().find(|&G| Filled(G)).map(|G| (G, Groups[G].1 - 1)),
		HomeMove::PageDown | HomeMove::PageUp => {
			let One = if Step == HomeMove::PageDown { HomeMove::Down } else { HomeMove::Up };
			let mut At = At;
			for _ in 0..Rows.max(1) {
				let Next = home_step(Groups, At, One)?;
				if Some(Next) == At {
					break;
				}
				At = Some(Next);
			}
			At
		}
		_ => home_step(Groups, At, Step),
	}

}

fn home_page_rows(ViewH: f32, TileH: f32) -> usize {

	let Pitch = if TileH > 1. { TileH } else { 56. } + 8.;
	((ViewH / Pitch).floor() as usize).saturating_sub(1).max(1)

}

fn home_find(Names: &[Vec<String>], At: Option<(usize, usize)>, Needle: &str, Fresh: bool) -> Option<(usize, usize)> {

	let Flat: Vec<(usize, usize)> = Names.iter().enumerate().flat_map(|(G, n)| (0..n.len()).map(move |I| (G, I))).collect();
	let first = Needle.chars().next()?;
	let SingleRepeat = Needle.chars().count() > 1 && Needle.chars().all(|c| c == first);
	let Needle = if SingleRepeat { first.to_string() } else { Needle.to_string() };
	let Here = At.and_then(|A| Flat.iter().position(|&F| F == A));
	let Start = match Here {
		Some(H) if Fresh || SingleRepeat => H + 1,
		Some(H) => H,
		None => 0,
	};
	(0..Flat.len()).map(|K| Flat[(Start + K) % Flat.len()]).find(|&(G, I)| Names[G][I].starts_with(&Needle))

}

fn home_step(Groups: &[(usize, usize)], At: Option<(usize, usize)>, Step: HomeMove) -> Option<(usize, usize)> {

	let Filled = |G: usize| Groups.get(G).is_some_and(|&(_, Len)| Len > 0);
	let Cols = |G: usize| Groups[G].0.max(1);
	let Some((G, I)) = At.filter(|&(G, I)| Filled(G) && I < Groups[G].1) else {
		return match Step {
			HomeMove::Right | HomeMove::Down | HomeMove::First | HomeMove::PageDown => (0..Groups.len()).find(|&G| Filled(G)).map(|G| (G, 0)),
			HomeMove::Left | HomeMove::Up | HomeMove::Last | HomeMove::PageUp => (0..Groups.len()).rev().find(|&G| Filled(G)).map(|G| (G, Groups[G].1 - 1)),
		};
	};
	let (Len, Col) = (Groups[G].1, I % Cols(G));
	Some(match Step {
		HomeMove::Right if I + 1 < Len => (G, I + 1),
		HomeMove::Right => (G + 1..Groups.len()).find(|&n| Filled(n)).map_or((G, I), |n| (n, 0)),
		HomeMove::Left if I > 0 => (G, I - 1),
		HomeMove::Left => (0..G).rev().find(|&n| Filled(n)).map_or((G, I), |n| (n, Groups[n].1 - 1)),
		HomeMove::Down if (I / Cols(G) + 1) * Cols(G) < Len => (G, (I + Cols(G)).min(Len - 1)),
		HomeMove::Down => (G + 1..Groups.len()).find(|&n| Filled(n)).map_or((G, I), |n| (n, Col.min(Cols(n).min(Groups[n].1) - 1))),
		HomeMove::Up if I >= Cols(G) => (G, I - Cols(G)),
		HomeMove::Up => (0..G).rev().find(|&n| Filled(n)).map_or((G, I), |n| {
			let Start = (Groups[n].1 - 1) / Cols(n) * Cols(n);
			(n, Start + Col.min(Groups[n].1 - Start - 1))
		}),
		HomeMove::First | HomeMove::Last | HomeMove::PageUp | HomeMove::PageDown => (G, I),
	})

}

#[cfg(test)]
mod tile_tests {
	use std::collections::HashSet;
	use std::path::{Path, PathBuf};

	fn recent_entry(Target: &str, IsDir: bool) -> crate::places::Recent {
		crate::places::Recent {
			name: Target.to_string(),
			target: PathBuf::from(Target),
			used_ms: 0,
			is_dir: IsDir,
			size: None,
			created_ms: None,
		}
	}

	#[test]
	fn sorted_recent_paths_is_deterministic() {

		let mut Selected = HashSet::new();
		Selected.insert(PathBuf::from("c.txt"));
		Selected.insert(PathBuf::from("a.txt"));
		Selected.insert(PathBuf::from("b.txt"));
		assert_eq!(
			super::sorted_recent_paths(&Selected),
			vec![PathBuf::from("a.txt"), PathBuf::from("b.txt"), PathBuf::from("c.txt")]
		);

	}

	#[test]
	fn recent_drag_paths_uses_checked_group_only_when_pressed_is_checked() {

		let Shown = vec![
			(PathBuf::from("1.txt"), false),
			(PathBuf::from("2.txt"), false),
			(PathBuf::from("3.txt"), false),
			(PathBuf::from("2.txt"), false),
			(PathBuf::from("10.txt"), false),
			(PathBuf::from("11.txt"), false),
		];
		let Selected: HashSet<PathBuf> = ["1.txt", "2.txt", "3.txt", "10.txt", "11.txt"]
			.into_iter()
			.map(PathBuf::from)
			.collect();

		assert_eq!(
			super::recent_drag_paths(Path::new("1.txt"), &Selected, &Shown),
			vec![
				PathBuf::from("1.txt"),
				PathBuf::from("2.txt"),
				PathBuf::from("3.txt"),
				PathBuf::from("10.txt"),
				PathBuf::from("11.txt"),
			]
		);
		assert_eq!(
			super::recent_drag_paths(Path::new("3.txt"), &Selected, &Shown),
			vec![
				PathBuf::from("3.txt"),
				PathBuf::from("10.txt"),
				PathBuf::from("11.txt"),
				PathBuf::from("1.txt"),
				PathBuf::from("2.txt"),
			]
		);
		assert_eq!(
			super::recent_drag_paths(Path::new("c.txt"), &Selected, &Shown),
			vec![PathBuf::from("c.txt")]
		);
		assert_eq!(
			super::recent_drag_paths(Path::new("a.txt"), &HashSet::new(), &Shown),
			vec![PathBuf::from("a.txt")]
		);
		let mut WithHidden = Selected;
		WithHidden.insert(PathBuf::from("99.txt"));
		assert_eq!(
			super::recent_drag_paths(Path::new("1.txt"), &WithHidden, &Shown),
			vec![
				PathBuf::from("1.txt"),
				PathBuf::from("2.txt"),
				PathBuf::from("3.txt"),
				PathBuf::from("10.txt"),
				PathBuf::from("11.txt"),
				PathBuf::from("99.txt"),
			]
		);

	}

	#[test]
	fn recent_items_with_kind_preserves_order_and_deduplicates() {

		let recent = vec![
			recent_entry("b.txt", false),
			recent_entry("folder", true),
			recent_entry("b.txt", false),
			recent_entry("skip.txt", false),
			recent_entry("a.txt", false),
		];
		let Selected: HashSet<PathBuf> = [PathBuf::from("a.txt"), PathBuf::from("b.txt"), PathBuf::from("folder")]
			.into_iter()
			.collect();

		assert_eq!(
			super::recent_items_with_kind(&recent, &Selected),
			vec![
				(PathBuf::from("b.txt"), false),
				(PathBuf::from("folder"), true),
				(PathBuf::from("a.txt"), false),
			]
		);

	}

	#[test]
	fn reveal_shift_scrolls_the_least() {

		use super::reveal_shift as shift;
		assert_eq!(shift(100., 500., 200., 250., 8.), 0., "already inside: stays");
		assert_eq!(shift(100., 500., 440., 498., 8.), -6., "below the edge: its bottom comes to the margin");
		assert_eq!(shift(100., 500., 520., 570., 8.), -78., "below the view");
		assert_eq!(shift(100., 500., 90., 140., 8.), 18., "above the edge: its top comes to the margin");
		assert_eq!(shift(100., 500., 20., 70., 8.), 88., "above the view");
		assert_eq!(shift(100., 500., 108., 160., 8.), 0., "exactly on the margin");
		assert_eq!(shift(100., 150., 300., 400., 8.), -192., "taller than the view: lined up by its top");

	}

	#[test]
	fn the_arrow_keys_walk_homes_tiles() {

		use super::{HomeMove::*, home_step as step};
		let G = [(3, 5), (2, 3), (1, 2)];
		assert_eq!(step(&G, None, Down), Some((0, 0)), "nothing selected yet: the first tile");
		assert_eq!(step(&G, None, Up), Some((2, 1)), "or the last");
		assert_eq!(step(&G, Some((0, 0)), Right), Some((0, 1)));
		assert_eq!(step(&G, Some((0, 4)), Right), Some((1, 0)), "past a group's last tile: the next group's first");
		assert_eq!(step(&G, Some((1, 0)), Left), Some((0, 4)));
		assert_eq!(step(&G, Some((0, 0)), Left), Some((0, 0)), "the first tile stays");
		assert_eq!(step(&G, Some((2, 1)), Right), Some((2, 1)), "the last too");
		assert_eq!(step(&G, Some((0, 1)), Down), Some((0, 4)), "the same column of the row below");
		assert_eq!(step(&G, Some((0, 2)), Down), Some((0, 4)), "or its last tile when it is shorter");
		assert_eq!(step(&G, Some((0, 4)), Down), Some((1, 1)), "across a group's title");
		assert_eq!(step(&G, Some((0, 3)), Down), Some((1, 0)));
		assert_eq!(step(&G, Some((1, 2)), Up), Some((1, 0)));
		assert_eq!(step(&G, Some((1, 1)), Up), Some((0, 4)), "into the previous group's last row");
		assert_eq!(step(&G, Some((1, 0)), Up), Some((0, 3)));
		assert_eq!(step(&G, Some((1, 2)), Down), Some((2, 0)), "the recent list is one column");
		assert_eq!(step(&G, Some((2, 0)), Down), Some((2, 1)));
		assert_eq!(step(&G, Some((2, 0)), Up), Some((1, 2)));
		assert_eq!(step(&G, Some((0, 1)), Up), Some((0, 1)), "the top row stays");
		assert_eq!(step(&[(3, 0), (1, 2)], None, Down), Some((1, 0)), "an empty group is passed over");
		assert_eq!(step(&[], None, Down), None, "Home without tiles");

	}

	#[test]
	fn home_end_and_the_pages_on_home() {

		use super::{HomeMove::*, home_jump as jump, home_page_rows};
		let G = [(3, 5), (2, 3), (1, 2)];
		assert_eq!(jump(&G, Some((1, 1)), First, 4), Some((0, 0)));
		assert_eq!(jump(&G, Some((0, 0)), Last, 4), Some((2, 1)));
		assert_eq!(jump(&[(3, 0), (1, 2), (1, 0)], None, Last, 4), Some((1, 1)), "empty groups are passed over");
		assert_eq!(jump(&[(3, 0)], None, First, 4), None, "no tiles");
		assert_eq!(jump(&G, Some((0, 0)), PageDown, 2), Some((1, 0)), "(0,0) down is (0,3), then the next group");
		assert_eq!(jump(&G, Some((0, 1)), PageDown, 1), Some((0, 4)));
		assert_eq!(jump(&G, Some((0, 0)), PageDown, 99), Some((2, 1)), "stops on the last row");
		assert_eq!(jump(&G, Some((2, 1)), PageDown, 3), Some((2, 1)), "and stays there");
		assert_eq!(jump(&G, Some((2, 1)), PageUp, 3), Some((1, 0)));
		assert_eq!(jump(&G, Some((0, 4)), PageUp, 99), Some((0, 1)), "the first row, in its column");
		assert_eq!(jump(&G, None, PageDown, 1), Some((0, 0)), "nothing selected: the first tile");
		assert_eq!(jump(&G, Some((0, 0)), Down, 5), Some((0, 3)), "the plain moves are the arrows'");
		assert_eq!(home_page_rows(345., 56.), 4);
		assert_eq!(home_page_rows(345., 0.), 4, "a tile not drawn yet: the usual height");
		assert_eq!(home_page_rows(40., 56.), 1, "never less than a row");

	}

	#[test]
	fn typed_letters_find_a_tile_on_home() {

		use super::home_find;
		let Names: Vec<Vec<String>> = [vec!["desktop", "downloads", "documents"], vec!["windows (c:)", "data (d:)"], vec!["draft.txt"]]
			.iter()
			.map(|G| G.iter().map(|S| S.to_string()).collect())
			.collect();
		assert_eq!(home_find(&Names, None, "d", true), Some((0, 0)), "nothing selected: the first");
		assert_eq!(home_find(&Names, Some((0, 0)), "d", true), Some((0, 1)), "a new search goes on after the selected tile");
		assert_eq!(home_find(&Names, Some((0, 0)), "do", false), Some((0, 1)), "typing on narrows from the selected one");
		assert_eq!(home_find(&Names, Some((0, 1)), "dd", true), Some((0, 2)), "one letter again: the next with it");
		assert_eq!(home_find(&Names, Some((2, 0)), "d", true), Some((0, 0)), "wraps round the end");
		assert_eq!(home_find(&Names, Some((0, 0)), "w", true), Some((1, 0)));
		assert_eq!(home_find(&Names, Some((0, 0)), "x", true), None);
		assert_eq!(home_find(&[], None, "d", true), None);

	}

	#[test]
	fn a_cut_name_keeps_its_extension() {

		use super::split_for_ellipsis as split;
		assert_eq!(split("model v1.2 final.safetensors", false), ("model v1.2 final", ".safetensors"));
		assert_eq!(split("README", false), ("README", ""));
		assert_eq!(split(".gitignore", false), (".gitignore", ""));
		assert_eq!(split("backup.2024", true), ("backup.2024", ""), "a folder");
		assert_eq!(split("Notes. And more words here", false), ("Notes. And more words here", ""), "a dot in a sentence");

	}

	#[test]
	fn a_tiles_picture_is_asked_for_at_the_boxs_own_pixels() {

		use super::picture_px;
		use gpui::px;
		assert_eq!(picture_px(128, px(96.), 1.0), 128, "100 %: the step's own");
		assert_eq!(picture_px(128, px(96.), 1.25), 128, "125 %: the box is 120 px, the step's 128 cover it");
		assert_eq!(picture_px(128, px(96.), 1.5), 144);
		assert_eq!(picture_px(128, px(96.), 1.75), 168, "175 %: 168, not 176");
		assert_eq!(picture_px(96, px(60.), 1.75), 105, "a card");
		assert_eq!(picture_px(32, px(20.), 1.75), 35, "the List layout");

	}

	#[test]
	fn a_cards_four_lines_fit_and_stand_apart_from_the_next_cards() {

		use super::{CARD_LINE_GAP, GRID_GAP, card_text_margin};
		let Margin = card_text_margin();
		assert!(Margin >= 4., "{Margin} px above and below a card's text");
		let BetweenCards = 2. * Margin + f32::from(GRID_GAP);
		assert!(BetweenCards >= 4. * CARD_LINE_GAP, "{BetweenCards} px between two cards' texts, {CARD_LINE_GAP} between two lines");

	}

	#[test]
	fn tiles_that_fill_the_row_share_it_and_never_get_smaller() {

		use super::filled_tile_w;
		assert_eq!(filled_tile_w(300., 1208., 3, 4.), 400.);
		assert_eq!(filled_tile_w(300., 912., 3, 4.), 301., "three just fit: nearly the size chosen");
		assert_eq!(filled_tile_w(300., 200., 1, 4.), 300., "a list narrower than one tile: as before");
		for Cols in 1..20usize {
			let Avail = 104. * Cols as f32 + 77.;
			let row = (filled_tile_w(100., Avail, Cols, 4.) + 4.) * Cols as f32 - 4.;
			assert!(row <= Avail && Avail - row < Cols as f32, "{Cols} tiles: {row} of {Avail} px");
		}

	}

	#[test]
	fn a_tiles_name_is_as_large_as_the_lists_and_the_tile_grows_with_it() {

		use super::{TILE_NAME_LINE, tile_name_line, tile_row_h};
		assert_eq!(tile_name_line(12.), TILE_NAME_LINE, "File Explorer's measures: as before");
		assert_eq!(tile_name_line(14.), 19., "the list's 14 px");
		assert_eq!(tile_name_line(15.68), 21., "the larger text size");
		assert_eq!(tile_name_line(10.5), TILE_NAME_LINE, "never lower than before");
		assert_eq!(tile_row_h(150., 0, TILE_NAME_LINE), 150., "lines of 16 px: the row as measured");
		assert_eq!(tile_row_h(150., 0, 19.), 156., "two lines 3 px higher each");
		assert_eq!(tile_row_h(150., 1, 19.), 175., "and a third line of 19 px");

	}

	#[test]
	fn a_tile_has_room_for_two_whole_lines_of_its_name_at_every_size() {

		use super::{GRID_SIZES, TILE_NAME_LINE, tile_name_room};
		for Size in 0..GRID_SIZES.len() {
			for Compact in [false, true] {
				let Room = tile_name_room(Size, Compact);
				assert!(Room >= 2. * TILE_NAME_LINE, "size {Size}, compact {Compact}: {Room} px for the name");
			}
		}

	}

	use super::{grid_hover_step, tile_cols};

	#[test]
	fn a_sliced_tile_stays_lit_whichever_order_its_slices_are_told_in() {

		let One = grid_hover_step(None, 3, true);
		assert_eq!(grid_hover_step(grid_hover_step(One, 3, true), 3, false), Some((3, 1)));
		assert_eq!(grid_hover_step(grid_hover_step(One, 3, false), 3, true), Some((3, 1)));
		assert_eq!(grid_hover_step(grid_hover_step(One, 4, true), 3, false), Some((4, 1)));
		assert_eq!(grid_hover_step(One, 3, false), None);

	}

	#[test]
	fn cards_stay_between_min_and_max_and_equal() {

		for Avail in [300f32, 600., 893., 1000., 1400., 2000.] {
			for (Min, Max) in [(140f32, 220f32), (240., 340.)] {
				let n = tile_cols(Avail, Min, Max, 12.) as f32;
				let w = (Avail - 12. * (n - 1.)) / n;
				assert!(w <= Max + 0.01 || n == 1., "{Avail}: {n} cols of {w}");
				assert!(w >= Min - 0.01 || n == 1., "{Avail}: {n} cols of {w}");
			}
		}
		assert_eq!(tile_cols(100., 140., 220., 12.), 1);

	}

	#[test]
	fn calendar_and_extra_groups() {

		use super::{GroupBy, Row, compute_view};
		use chrono::TimeZone;
		use fw_core::{Entry, EntryKind, entry::Filter, sort::SortSpec};
		let at = |Y: i32, M: u32, D: u32| chrono::Local.with_ymd_and_hms(Y, M, D, 12, 0, 0).unwrap().timestamp_millis();
		let Entries = vec![
			Entry::new("eski.txt", EntryKind::File, 1, at(2024, 3, 5), 0, 0),
			Entry::new("yeni.txt", EntryKind::File, 1, at(2026, 11, 11), 0, 0),
			Entry::new("ekim.txt", EntryKind::File, 1, at(2026, 10, 2), 0, 0),
		];
		let headers = |G: GroupBy, Extra: super::Extra| -> Vec<(String, usize)> {
			compute_view(&Entries, &Filter::default(), SortSpec::default(), fw_core::SortThen::NONE, G, Extra)
				.rows
				.iter()
				.filter_map(|r| match r {
					Row::Header(L, n) => Some((L.to_string(), *n)),
					Row::Item(_) => None,
				})
				.collect()
		};
		assert_eq!(headers(GroupBy::Year, None), vec![("2026".to_string(), 2), ("2024".to_string(), 1)]);
		let Months = headers(GroupBy::Month, None);
		assert_eq!(Months.len(), 3);
		assert!(Months[0].0.ends_with("2026") && Months[1].0.ends_with("2026") && Months[2].0.ends_with("2024"), "{Months:?}");
		assert_ne!(Months[0].0, Months[1].0);
		assert_eq!(headers(GroupBy::Day, None).len(), 3);
		let Tag = |I: u32| if I == 0 { (0, "Kırmızı".to_string()) } else { (u32::MAX, "Etiketsiz".to_string()) };
		assert_eq!(headers(GroupBy::Tag, Some(&Tag)), vec![("Kırmızı".to_string(), 1), ("Etiketsiz".to_string(), 2)]);
		assert_eq!(headers(GroupBy::Tag, None).len(), 1);
		for (I, (G, _)) in GroupBy::ALL.iter().enumerate() {
			assert_eq!((G.index() as usize, GroupBy::from_index(I as u8)), (I, *G));
		}
		assert_eq!(GroupBy::from_index(200), GroupBy::None);

	}

	#[test]
	fn filtering_the_sorted_order_matches_a_full_sort() {

		use super::{GroupBy, compute_view, view_from_sorted};
		use fw_core::{Entry, EntryKind, entry::Filter, sort::{SortKey, SortSpec}};
		let Names = ["Rapor 10.pdf", "rapor 2.pdf", "Çizim.png", "notlar.txt", ".gizli", "Proje", "ışık.svg", "RAPOR eski.docx", "a", "b10", "b9"];
		let Entries: Vec<Entry> = Names
			.iter()
			.enumerate()
			.map(|(I, n)| Entry::new(n, if *n == "Proje" { EntryKind::Dir } else { EntryKind::File }, (I as u64 * 37) % 11, I as i64, 0, 0))
			.collect();
		for Key in [SortKey::Name, SortKey::Size, SortKey::Modified] {
			let Sort = SortSpec { key: Key, ..Default::default() };
			let Base = compute_view(&Entries, &Filter::default(), Sort, fw_core::SortThen::NONE, GroupBy::None, None);
			for q in ["", "rapor", "R", "ı", "zzz"] {
				for DotHidden in [false, true] {
					let F = Filter { query: q.into(), dot_hidden: DotHidden, ..Default::default() };
					let Full = compute_view(&Entries, &F, Sort, fw_core::SortThen::NONE, GroupBy::None, None);
					let Fast = view_from_sorted(&Entries, Base.sorted.clone(), &F, Sort, fw_core::SortThen::NONE, GroupBy::None, None);
					assert_eq!(Full.visible, Fast.visible, "{Key:?} {q:?}");
				}
			}
		}

	}

	#[test]
	fn shell_entries_sort_group_and_filter_with_creation_dates() {

		use super::{GroupBy, Row, compute_view};
		use chrono::TimeZone;
		use fw_core::{Entry, EntryKind, entry::Filter, sort::{SortDir, SortKey, SortSpec}};
		let at = |Y: i32, M: u32, D: u32| chrono::Local.with_ymd_and_hms(Y, M, D, 12, 0, 0).unwrap().timestamp_millis();
		let Today = chrono::Local::now().timestamp_millis();
		let Entries = vec![
			Entry::new("Camera", EntryKind::Dir, 0, at(2025, 1, 10), 0, 0),
			Entry::new("IMG_0002.jpg", EntryKind::File, 4_200_000, at(2026, 5, 2), Today, 0),
			Entry::new("IMG_0001.jpg", EntryKind::File, 1_800_000, at(2026, 6, 1), at(2024, 2, 1), 0),
			Entry::new("VID_0003.mp4", EntryKind::File, 9_500_000, at(2026, 4, 1), 0, 0),
		];
		let ByCreated = SortSpec { key: SortKey::Created, dir: SortDir::Desc, ..Default::default() };
		let Ungrouped = compute_view(&Entries, &Filter::default(), ByCreated, fw_core::SortThen::NONE, GroupBy::None, None);
		let UngroupedNames: Vec<&str> = Ungrouped.visible.iter().map(|&I| &*Entries[I as usize].name).collect();
		assert_eq!(UngroupedNames, ["Camera", "IMG_0002.jpg", "IMG_0001.jpg", "VID_0003.mp4"]);

		let View = compute_view(&Entries, &Filter::default(), ByCreated, fw_core::SortThen::NONE, GroupBy::Created, None);
		let Ordered: Vec<&str> = View.visible.iter().map(|&I| &*Entries[I as usize].name).collect();
		assert_eq!(Ordered, ["IMG_0002.jpg", "IMG_0001.jpg", "Camera", "VID_0003.mp4"]);
		let Groups: Vec<(String, usize)> = View
			.rows
			.iter()
			.filter_map(|r| match r {
				Row::Header(L, n) => Some((L.to_string(), *n)),
				Row::Item(_) => None,
			})
			.collect();
		assert_eq!(Groups.len(), 3, "{Groups:?}");
		assert_eq!(Groups[0].1, 1);
		assert_eq!(Groups[1].1, 1);
		assert_eq!(Groups[2].1, 2);

		let Filter = Filter { query: "img".into(), ..Default::default() };
		let ByMod = SortSpec { key: SortKey::Modified, dir: SortDir::Desc, ..Default::default() };
		let Filtered = compute_view(&Entries, &Filter, ByMod, fw_core::SortThen::NONE, GroupBy::None, None);
		let Names: Vec<&str> = Filtered.visible.iter().map(|&I| &*Entries[I as usize].name).collect();
		assert_eq!(Names, ["IMG_0001.jpg", "IMG_0002.jpg"]);

	}

	#[test]
	fn the_location_column_keeps_the_width_it_was_dragged_to() {

		use super::{location_fit_width, location_width_now};
		assert_eq!(location_width_now(None, 0, 300.), 300.);
		assert_eq!(location_width_now(None, 420, 300.), 420.);
		assert_eq!(location_width_now(Some(250.), 420, 300.), 250.);
		assert_eq!(location_fit_width(200.), 228);
		assert_eq!(location_fit_width(0.), 70);
		assert_eq!(location_fit_width(2000.), 1000);

	}

	#[test]
	fn a_phone_item_under_the_cursor_is_acted_on_when_nothing_is_marked() {

		use std::collections::HashSet;
		let none: HashSet<u32> = HashSet::new();
		let Marked: HashSet<u32> = [5, 2].into_iter().collect();
		let Shown = [5, 3, 2];
		assert_eq!(super::acted_on_of(&none, true, Some(3), &Shown), vec![3]);
		assert_eq!(super::acted_on_of(&none, false, Some(3), &Shown), Vec::<u32>::new());
		assert_eq!(super::acted_on_of(&none, true, None, &Shown), Vec::<u32>::new());
		assert_eq!(super::acted_on_of(&Marked, true, Some(3), &Shown), vec![5, 2], "in the list's order");
		assert_eq!(super::acted_on_of(&Marked, false, Some(3), &Shown), vec![5, 2]);
		let ReadOrder: HashSet<u32> = [0, 1, 2, 3, 4].into_iter().collect();
		assert_eq!(super::acted_on_of(&ReadOrder, false, None, &[0, 4, 1, 3, 2]), vec![0, 4, 1, 3, 2]);
		let WithHidden: HashSet<u32> = [7, 2, 9].into_iter().collect();
		assert_eq!(super::acted_on_of(&WithHidden, false, None, &[9, 1, 2]), vec![9, 2, 7]);

	}

	#[test]
	fn numbered_files_drag_in_view_order_and_rotate_from_grabbed() {

		use std::collections::HashSet;
		let ReadNames = ["1.txt", "10.txt", "11.txt", "2.txt", "3.txt"];
		let Selected: HashSet<u32> = (0..5).collect();
		let Visible = [0, 3, 4, 1, 2];
		let paths = |Order: Vec<u32>| -> Vec<&'static str> { Order.into_iter().map(|I| ReadNames[I as usize]).collect() };

		let Base = super::acted_on_of(&Selected, false, None, &Visible);
		assert_eq!(paths(crate::ops::from_grabbed(Base.clone(), Some(&0))), vec!["1.txt", "2.txt", "3.txt", "10.txt", "11.txt"]);
		assert_eq!(paths(crate::ops::from_grabbed(Base, Some(&4))), vec!["3.txt", "10.txt", "11.txt", "1.txt", "2.txt"]);

	}

	#[test]
	fn shell_layout_keys_and_item_paths() {

		use super::{Location, columns_walk_continues, own_layout_key, shell_items_have_paths, tags_col_shown, typing_starts_search, up_reselect_name};
		use fw_win::shellfolder::ShellChild;
		use std::path::PathBuf;

		let Dcim = Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#phone\SID-1\{0009}".into(), name: "DCIM".into() };
		let Cam = Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#phone\SID-1\{0009}\{003B}".into(), name: "Camera".into() };
		assert_eq!(own_layout_key(&Cam), Some(PathBuf::from(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#phone\SID-1\{0009}\{003B}")));
		assert_eq!(own_layout_key(&Location::Shell { parsing: String::new(), name: String::new() }), None);
		assert_eq!(own_layout_key(&Location::Path(PathBuf::from(r"C:\Photos"))), Some(PathBuf::from(r"C:\Photos")));
		assert_eq!(own_layout_key(&Location::Home), None);
		let Library = PathBuf::from(r"C:\Libraries\Pictures.library-ms");
		assert_eq!(own_layout_key(&Location::Library { file: Library.clone(), name: "Pictures".into() }), Some(Library));
		assert_eq!(own_layout_key(&Location::Search { root: PathBuf::from(r"C:\Photos"), query: "jpg".into() }), None);

		let (DcimK, CamK) = (own_layout_key(&Dcim), own_layout_key(&Cam));
		assert!(columns_walk_continues(DcimK.as_deref(), CamK.as_deref()));
		assert!(columns_walk_continues(CamK.as_deref(), DcimK.as_deref()));
		assert!(!columns_walk_continues(CamK.as_deref(), Some(std::path::Path::new(r"C:\Photos"))));
		assert!(!columns_walk_continues(CamK.as_deref(), None));

		let UnnamedDcim = Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#phone\SID-1\{0009}".into(), name: String::new() };
		let Storage = Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#phone\SID-1".into(), name: String::new() };
		assert_eq!(up_reselect_name(&Cam, &UnnamedDcim, Some("Camera")), Some("Camera".into()));
		assert_eq!(up_reselect_name(&Cam, &UnnamedDcim, None), Some("Camera".into()));
		assert_eq!(up_reselect_name(&UnnamedDcim, &Storage, Some("DCIM")), Some("DCIM".into()));
		assert_eq!(up_reselect_name(&Storage, &Location::Home, Some("Internal shared storage")), None);

		assert_eq!(typing_starts_search(true, false, true, false, false), Some(true));
		assert_eq!(typing_starts_search(false, true, true, false, false), Some(false));
		assert_eq!(typing_starts_search(true, false, false, true, false), Some(false));
		assert_eq!(typing_starts_search(false, true, false, true, false), Some(false));
		assert_eq!(typing_starts_search(false, false, false, true, false), None);
		assert_eq!(typing_starts_search(true, true, false, true, true), None);
		assert_eq!(typing_starts_search(true, true, false, false, false), None);

		let MtpItem = ShellChild { name: "IMG_1.jpg".into(), parsing: "::{x}\\1".into(), is_folder: false, fs_path: None, size: Some(1), modified_ms: Some(1), created_ms: None };
		for (path, Drive) in [("C:\\", true), ("d:", true), (r"C:\Users", false), (r"\\server\share", false), ("", false)] {
			assert_eq!(super::is_drive_root(std::path::Path::new(path)), Drive, "{path}");
		}
		assert!(!shell_items_have_paths(&[]));
		assert!(!shell_items_have_paths(std::slice::from_ref(&MtpItem)));
		let DiskBacked = ShellChild { fs_path: Some(PathBuf::from(r"C:\Users\me\Pictures\IMG_1.jpg")), ..MtpItem.clone() };
		assert!(shell_items_have_paths(&[MtpItem, DiskBacked]));

		assert!(!tags_col_shown(true, false, Cam.path().is_some(), true));
		assert!(tags_col_shown(true, false, true, true));
		assert!(!tags_col_shown(true, false, true, false));
		assert!(!tags_col_shown(true, true, true, true));

	}

	#[test]
	fn escape_in_the_list_clears_a_filter_once_nothing_is_selected() {

		use super::escape_clears_filter;

		assert!(escape_clears_filter(0, "AB"));
		assert!(!escape_clears_filter(2, "AB"));
		assert!(!escape_clears_filter(0, ""));

	}
}

fn own_layout_key(Loc: &Location) -> Option<PathBuf> {
	match Loc {
		Location::Path(P) => Some(P.clone()),
		Location::Shell { parsing: Parsing, .. } if !Parsing.is_empty() => Some(PathBuf::from(Parsing)),
		Location::Library { file: File, .. } => Some(File.clone()),
		_ => None,
	}
}

fn columns_walk_continues(Was: Option<&Path>, Now: Option<&Path>) -> bool {
	match (Was, Now) {
		(Some(Was), Some(Now)) => Was.starts_with(Now) || Now.starts_with(Was),
		_ => false,
	}
}

fn this_pc_to_home(Setting: bool, To: &Location) -> bool {
	Setting && To.is_this_pc()
}

fn up_reselect_name(Cur: &Location, Parent: &Location, ShellTitle: Option<&str>) -> Option<String> {

	if Cur.cloud_address().is_some() {
		return fw_core::history::child_toward(Cur, Parent);
	}
	if let Some(P) = Cur.path() {
		return P.file_name().map(|n| n.to_string_lossy().into_owned());
	}
	match (Cur, Parent) {
		(Location::Shell { name: Name, .. }, Location::Shell { .. }) => {
			ShellTitle.filter(|S| !S.is_empty()).map(str::to_owned).or_else(|| (!Name.is_empty()).then(|| Name.clone()))
		}
		_ => None,
	}

}

fn typing_starts_search(ToSearch: bool, ToFilter: bool, HasPath: bool, InShell: bool, Picking: bool) -> Option<bool> {

	if Picking || (!ToSearch && !ToFilter) || (!HasPath && !InShell) {
		return None;
	}
	Some(ToSearch && !InShell)

}

fn escape_clears_filter(Selected: usize, Query: &str) -> bool {
	Selected == 0 && !Query.is_empty()
}

fn acted_on_of(Selected: &HashSet<u32>, CursorActs: bool, UnderCursor: Option<u32>, Visible: &[u32]) -> Vec<u32> {

	if Selected.is_empty() {
		return if CursorActs { UnderCursor.into_iter().collect() } else { Vec::new() };
	}
	let mut V: Vec<u32> = Visible.iter().copied().filter(|I| Selected.contains(I)).collect();
	if V.len() < Selected.len() {
		let Shown: HashSet<u32> = V.iter().copied().collect();
		let mut Rest: Vec<u32> = Selected.iter().copied().filter(|I| !Shown.contains(I)).collect();
		Rest.sort_unstable();
		V.extend(Rest);
	}
	V

}

fn is_drive_root(path: &Path) -> bool {

	let S = path.to_string_lossy();
	let B = S.as_bytes();
	B.first().is_some_and(u8::is_ascii_alphabetic) && matches!(&B[1..], b":" | b":\\")

}

fn shell_items_have_paths(Items: &[fw_win::shellfolder::ShellChild]) -> bool {
	Items.iter().any(|c| c.fs_path.is_some())
}

fn tags_col_shown(PrefOn: bool, IsSearch: bool, HasPath: bool, TagsAny: bool) -> bool {
	PrefOn && !IsSearch && HasPath && TagsAny
}

#[cfg(test)]
mod this_pc_home_tests {
	use super::this_pc_to_home;
	use fw_core::Location;

	#[test]
	fn only_this_pc_itself_goes_home_and_only_when_asked() {

		assert!(this_pc_to_home(true, &Location::this_pc()));
		assert!(!this_pc_to_home(false, &Location::this_pc()), "off by default");
		let Phone = Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\?\usb#phone".into(), name: "Phone".into() };
		assert!(!this_pc_to_home(true, &Phone), "a phone under This PC stays");
		assert!(!this_pc_to_home(true, &Location::Home), "Home is not redirected: no loop");
		assert!(!this_pc_to_home(true, &Location::Path(r"C:\".into())));

	}

	#[test]
	fn up_from_a_drive_root_is_a_redirect_to_home_that_ends_there() {

		let up = Location::Path(r"C:\".into()).parent().unwrap();
		assert!(this_pc_to_home(true, &up));
		assert_eq!(Location::Home.parent(), None, "Up on Home goes nowhere");

	}
}

#[cfg(test)]
mod hyperdownload_name_tests {
	use super::is_hyperdownload_part;

	#[test]
	fn unicode_names_are_safe_and_hyperdownload_suffix_is_case_insensitive() {

		assert!(!is_hyperdownload_part("شارع 28"));
		assert!(!is_hyperdownload_part("الصالون"));
		assert!(is_hyperdownload_part("segment.hdpart"));
		assert!(is_hyperdownload_part("الصالون.HDPART"));
		assert!(!is_hyperdownload_part("x"));

	}
}

fn git_label(S: fw_win::git::FileState) -> &'static str {

	use fw_win::git::FileState::*;
	match S {
		Modified => t!("Değiştirildi"),
		Added => t!("Eklendi"),
		Deleted => t!("Silindi"),
		Renamed => t!("Yeniden adlandırıldı"),
		Untracked => t!("İzlenmiyor"),
		Ignored => t!("Yok sayıldı"),
		Conflicted => t!("Çakışma"),
	}

}

fn git_style(S: fw_win::git::FileState) -> (&'static str, Hsla) {

	use fw_win::git::FileState::*;
	let c = |X: u32| -> Hsla { rgb(X).into() };
	match S {
		Modified => ("M", c(0xFF9F0A)),
		Added => ("A", c(0x30D158)),
		Deleted => ("D", c(0xFF453A)),
		Renamed => ("R", c(0x0A84FF)),
		Untracked => ("U", c(0x8E8E93)),
		Ignored => ("I", c(0x636366)),
		Conflicted => ("!", c(0xFF453A)),
	}

}

fn shown_name(E: &Entry, Ext: ExtDisplay) -> String {
	if E.is_dir() || !Ext.hides(&E.ext) {
		E.shown().to_string()
	} else {
		E.name[..E.stem_len()].to_string()
	}
}

fn watch_failed(path: &std::path::Path, E: &impl std::fmt::Display) {
	if path.is_dir() {
		log::warn!("watch {path:?}: {E}");
	} else {
		log::debug!("watch {path:?}: not a folder ({E})");
	}
}

fn shown_new_name(Name: &str, IsDir: bool, Ext: ExtDisplay) -> String {

	if IsDir {
		return Name.to_string();
	}
	match Name.rfind('.') {
		Some(Dot) if Dot > 0 && Dot + 1 < Name.len() && Ext.hides(&Name[Dot + 1..]) => Name[..Dot].to_string(),
		_ => Name.to_string(),
	}

}

pub(crate) fn row_name(E: &Entry, Ext: ExtDisplay, renamed: Option<&(Arc<str>, Arc<str>)>) -> String {
	match renamed {
		Some((Old, New)) if *E.name == **Old => shown_new_name(New, E.is_dir(), Ext),
		_ => shown_name(E, Ext),
	}
}

fn can_marquee(Error: bool, Visible: usize) -> bool {
	!Error && Visible > 0
}

fn empty_space_starts_box(Mode: ViewMode, InRow: bool, OnlyInColumns: bool) -> bool {
	!OnlyInColumns || InRow || Mode != ViewMode::Details
}

fn marquee_reach(Pos: (f32, f32), Area: (f32, f32, f32, f32)) -> ((f32, f32), f32) {

	let (L, t, r, B) = Area;
	let Over = if Pos.1 < t {
		Pos.1 - t
	} else if Pos.1 > B {
		Pos.1 - B
	} else {
		0.
	};
	((Pos.0.clamp(L, r.max(L)), Pos.1.clamp(t, B.max(t))), Over)

}

fn marquee_scroll_speed(Over: f32) -> f32 {

	if Over == 0. {
		return 0.;
	}
	(Over.abs() * 12.).clamp(240., 3000.) * Over.signum()

}

#[derive(Default)]
struct ColumnReads {
	pending: std::collections::HashMap<PathBuf, u64>,
	generation: u64,
}

impl ColumnReads {
	fn start(&mut self, Dir: &Path) -> Option<u64> {

		if self.pending.contains_key(Dir) {
			return None;
		}
		self.generation = self.generation.wrapping_add(1);
		self.pending.insert(Dir.to_path_buf(), self.generation);
		Some(self.generation)

	}

	fn invalidate(&mut self) {
		self.pending.clear();
	}

	fn forget(&mut self, Dir: &Path) {
		self.pending.remove(Dir);
	}

	fn finish(&mut self, Dir: &Path, Generation: u64) -> bool {
		if self.pending.get(Dir) == Some(&Generation) {
			self.pending.remove(Dir);
			true
		} else {
			false
		}
	}
}

const COL_W: Pixels = px(250.);

const DIVIDER_W: Pixels = px(6.);

fn folder_width(Width: Pixels) -> Pixels {
	Width.clamp(px(140.), px(1200.))
}

fn column_ancestors(Cur: &Path, Root: Option<&Path>) -> Vec<PathBuf> {

	let Chain: Vec<&Path> = Cur.ancestors().skip(1).filter(|P| !P.as_os_str().is_empty()).collect();
	let Usual = Chain.len().min(2);
	let Keep = match Root {
		Some(r) if r == Cur => 0,
		Some(r) => Chain.iter().position(|P| *P == r).filter(|&I| I < 6usize).map_or(Usual, |I| I + 1),
		None => Usual,
	};
	Chain[..Keep].iter().rev().map(|P| P.to_path_buf()).collect()

}

fn column_walk(Cur: &Path, Root: Option<&Path>) -> Vec<PathBuf> {

	let Above = Root.and_then(|r| Cur.ancestors().position(|P| P == r)).unwrap_or(0).min(6usize);
	let mut Dirs: Vec<PathBuf> = Cur.ancestors().skip(1).take(Above).map(Path::to_path_buf).collect();
	Dirs.reverse();
	Dirs

}

#[derive(Default)]
struct ColumnsStart {
	root: Option<PathBuf>,
	at_folder: bool,
	first_of: std::collections::HashMap<PathBuf, PathBuf>,
}

impl ColumnsStart {
	fn ancestors(&mut self, Cur: &Path, AtFolder: bool) -> Vec<PathBuf> {

		if self.at_folder != AtFolder {
			*self = Self { at_folder: AtFolder, ..Self::default() };
		}
		let Root = self.root.as_deref();
		let Dirs = if AtFolder { column_walk(Cur, Root) } else { column_ancestors(Cur, Root) };
		let first = Dirs.first().map_or(Cur, PathBuf::as_path).to_path_buf();
		if AtFolder {
			self.first_of.insert(Cur.to_path_buf(), first.clone());
		}
		self.root = Some(first);
		Dirs

	}

	fn opened(&mut self) {
		if self.at_folder {
			self.root = None;
		}
	}

	fn went_back_to(&mut self, To: Option<&Path>) {
		if self.at_folder {
			self.root = To.and_then(|P| self.first_of.get(P)).cloned();
		}
	}
}

fn restrict_column_scroll(mut List: UniformList) -> UniformList {

	List.style().restrict_scroll_to_axis = Some(true);
	List

}

fn column_line(P: &Palette) -> Div {
	crate::rtl::at_trailing_edge(div().absolute().top_0().h_full().w(px(1.)).bg(P.divider), gpui::layout_rtl())
}

fn is_earlier_column(Current: Option<&Path>, Dir: &Path) -> bool {
	Current.is_some_and(|c| c != Dir && c.starts_with(Dir))
}

#[cfg(test)]
mod earlier_column_tests {
	use super::is_earlier_column;
	use std::path::Path;

	#[test]
	fn a_column_before_the_lists_own_is_an_earlier_one() {

		let Current = Some(Path::new("/a/b/c"));
		assert!(is_earlier_column(Current, Path::new("/a/b")) && is_earlier_column(Current, Path::new("/")));
		assert!(!is_earlier_column(Current, Path::new("/a/b/c")), "the list's own");
		assert!(!is_earlier_column(Current, Path::new("/a/b/c/d")), "the selected folder's, after it");
		assert!(!is_earlier_column(Current, Path::new("/a/bb")) && !is_earlier_column(None, Path::new("/a")));

	}
}

fn static_column(
	Id: ElementId,
	Dir: PathBuf,
	List: Option<Arc<Vec<Entry>>>,
	Width: Pixels,
	Highlight: Option<String>,
	Scroll: Option<UniformListScrollHandle>,
	P: &Palette,
	View: Entity<FolderView>,
) -> impl IntoElement {

	let empty_view = View.clone();
	let EmptyDir = Dir.clone();
	let (MenuView, MenuDir) = (View.clone(), Dir.clone());
	let MiddleView = View.clone();
	let DropView = View.clone();
	let (DropDir, OverDir, HintDir) = (Dir.clone(), Dir.clone(), Dir.clone());
	let (DropColor, DropBorder) = (P.selection, P.accent);
	let HasRows = List.as_ref().is_some_and(|L| !L.is_empty());
	let BarKey = {
		use std::hash::{Hash, Hasher};
		let mut H = std::collections::hash_map::DefaultHasher::new();
		Dir.hash(&mut H);
		H.finish() as usize
	};
	let Body: AnyElement = match List {
		None => div().p_3().text_xs().text_color(P.text_tertiary).child(t!("Yükleniyor…")).into_any_element(),
		Some(List) if List.is_empty() => div().p_3().text_xs().text_color(P.text_tertiary).child(t!("Boş")).into_any_element(),
		Some(List) => {
			let n = List.len();
			let Pal = *P;
			restrict_column_scroll(uniform_list(Id.clone(), n, move |Range: std::ops::Range<usize>, _, Cx: &mut App| {
				let Ext = ExtDisplay::from_settings(Cx.global::<crate::settings::Settings>());
				let Alternating = Cx.global::<crate::settings::Settings>().alternating_rows;
				let SingleClick = Cx.global::<crate::settings::Settings>().single_click;
				let Hover = if Alternating { Pal.stripe_hover() } else { Pal.hover };
				let RowIcons = icons::RowIcons::new(Cx.global::<crate::settings::Settings>(), Pal.dark, px(28.0f32));
				let Images = View.read(Cx).images.clone();
				let NameColors = crate::themes::name_colors(Cx.global::<crate::settings::Settings>().file_type_colors, Pal.dark);
				Range
					.map(|I| {
						let E = &List[I];
						let On = Highlight.as_deref() == Some(&*E.name);
						let Target = Dir.join(&*E.name);
						let DropPath = Target.clone();
						let IsDir = E.is_dir();
						let View = View.clone();
						let row = h_flex()
							.id(("scol", I))
							.w_full()
							.h(px(28.0f32))
							.px_2()
							.gap_2()
							.items_center()
							.rounded(theme::RADIUS_SM)
							.when(hand_cursor(SingleClick, IsDir), |D| D.cursor_pointer())
							.map(|D| if crate::settings::explorer_metrics() { D.text_size(px(12.)) } else { D.text_sm() })
							.when(On, |D| D.bg(Hover))
							.when(On && !crate::settings::explorer_metrics(), |D| D.font_weight(FontWeight::MEDIUM))
							.when(!On && Alternating && I % 2 == 1, |D| D.bg(Pal.stripe()))
							.when(!On, |D| D.hover(|S| S.bg(Hover)).text_color(Pal.text_secondary))
							.child(RowIcons.render(&Images, Some(&Dir), E, None, Cx))
							.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().when_some(NameColors.as_ref().and_then(|c| c.of(E)), |D, c| D.text_color(c)).child(crate::rtl::display_text(&shown_name(E, Ext))))
							.when(IsDir, |D| D.child(Icon::new(L::ChevronRight).size(icon::XS).text_color(Pal.text_tertiary)))
							.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
							.on_mouse_down(MouseButton::Right, {
								let (View, Dir, Name) = (View.clone(), Dir.clone(), E.name.to_string());
								move |_, Window, Cx| {
									Cx.stop_propagation();
									View.update(Cx, |V, Cx| V.menu_in_column(Dir.clone(), Name.clone(), Window, Cx));
								}
							})
							.on_mouse_down(MouseButton::Middle, {
								let (View, Target) = (View.clone(), Target.clone());
								move |_, _, Cx| {
									Cx.stop_propagation();
									if IsDir {
										View.update(Cx, |_, Cx| Cx.emit(FolderEvent::OpenInNewTab(Location::Path(Target.clone()))));
									}
								}
							})
							.on_click({
								let (Dir, Name) = (Dir.clone(), E.name.to_string());
								move |Ev: &ClickEvent, _, Cx| {
									let Second = is_second_click(Ev.click_count());
									let Ctrl = Ev.modifiers().control && Cx.global::<crate::settings::Settings>().ctrl_double_new_tab;
									View.update(Cx, |V, Cx| V.column_row_click(Dir.clone(), Name.clone(), IsDir, Second, Ctrl, Cx));
								}
							});
						file_drop_target(row, DropPath, IsDir, &Pal, None).into_any_element()
					})
					.collect::<Vec<_>>()
			}))
			.when_some(Scroll.clone(), |L, H| L.track_scroll(&H))
			.size_full()
			.p_1()
			.into_any_element()
		}
	};
	div()
		.w(Width - DIVIDER_W)
		.flex_shrink_0()
		.h_full()
		.border_r_1()
		.border_color(P.divider)
		.on_mouse_down(MouseButton::Left, move |Ev, Window, Cx| {
			Cx.stop_propagation();
			empty_view.update(Cx, |V, Cx| V.column_empty_press(EmptyDir.clone(), Ev, Window, Cx));
		})
		.on_mouse_down(MouseButton::Right, move |_, Window, Cx| {
			Cx.stop_propagation();
			MenuView.update(Cx, |V, Cx| V.background_menu_in_column(MenuDir.clone(), Window, Cx));
		})
		.on_mouse_down(MouseButton::Middle, move |_, Window, Cx| {
			if Cx.global::<crate::settings::Settings>().middle_click_up {
				Cx.stop_propagation();
				MiddleView.update(Cx, |V, Cx| {
					Window.focus(&V.focus, Cx);
					V.up(Cx);
				});
			}
		})
		.drag_over::<ExternalPaths>(move |S, Paths, _, _| {
			if valid_item_drop(Paths.paths(), &OverDir, true) { S.bg(DropColor).border_1().border_color(DropBorder) } else { S }
		})
		.on_drag_move::<ExternalPaths>(drop_effect_over(HintDir))
		.on_drop(move |Paths: &ExternalPaths, _, Cx| {
			if valid_item_drop(Paths.paths(), &DropDir, true) {
				drop_and_select(DropView.downgrade(), Paths, DropDir.clone(), Cx);
			}
		})
		.relative()
		.child(Body)
		.children(Scroll.filter(|_| HasRows).map(|H| Scrollbar::list(("col-bar", BarKey), &H, scrollbar_mode())))

}

const GRID_GAP: Pixels = px(4.);

const LIST_COL_MIN: f32 = 140.;
const LIST_COL_MAX: f32 = 460.;
const LIST_CELL_CHROME: f32 = 8. + 20. + 8. + 8. + 12.;

fn list_chrome(Cx: &App) -> f32 {
	LIST_CELL_CHROME + if Cx.global::<crate::settings::Settings>().show_checkboxes { 16. + 8. } else { 0. }
}
fn arrow_has_neighbour(Vi: usize, Len: usize, RowStep: isize, Forward: bool) -> bool {
	RowStep == 1 && if Forward { Vi + 1 < Len } else { Vi > 0 }
}

fn folder_order(S: &crate::settings::Settings, Desc: bool) -> (bool, bool) {

	let (Dirs, Files) = (S.folders_first, !S.folders_first && S.files_first);
	if S.folders_follow_sort && Desc { (Files, Dirs) } else { (Dirs, Files) }

}

fn folders_follow(Spec: SortSpec, S: &crate::settings::Settings) -> SortSpec {

	if !S.folders_follow_sort || !(Spec.dirs_first || Spec.files_first) {
		return Spec;
	}
	let Desc = Spec.dir == SortDir::Desc;
	let (DirsFirst, FilesFirst) = match folder_order(S, Desc) {
		(false, false) => (!Desc, Desc),
		Order => Order,
	};
	SortSpec { dirs_first: DirsFirst, files_first: FilesFirst, ..Spec }

}

fn name_own_width(Live: Option<f32>, Fills: bool, Saved: u16, Explorer: bool, Content: f32) -> Option<f32> {
	match Live {
		Some(w) => Some(w),
		None if Fills => None,
		None if Saved > 0 => Some(f32::from(Saved)),
		None => Explorer.then(|| (Content * 0.33).clamp(180., 480.)),
	}
}

fn rename_column_width(Base: f32, Typed: f32, Chrome: f32) -> f32 {
	Base.max((Typed + Chrome).clamp(LIST_COL_MIN, LIST_COL_MAX))
}

fn rename_grow(Base: f32, Wanted: f32, Most: f32) -> f32 {
	(Wanted.min(Most) - Base).ceil().max(0.)
}

const LIST_WIDTHS: [f32; 4] = [180., 240., 320., 420.];
pub(crate) const GRID_SIZES: [(f32, f32, u32); 8] = [(76., 102., 64), (92., 114., 80), (124., 150., 128), (172., 204., 192), (236., 276., 272), (412., 456., 512), (604., 648., 768), (796., 848., 1024)];
const TILE_NAME_LINE: f32 = 16.;

fn tile_name_line(Text: f32) -> f32 {
	(Text * TILE_NAME_LINE / 12.).round().max(TILE_NAME_LINE)
}

fn tile_row_h(Base: f32, Extra: usize, Line: f32) -> f32 {
	Base + 2. * (Line - TILE_NAME_LINE) + Extra as f32 * Line
}

fn extra_name_lines() -> usize {
	crate::settings::tile_name_lines().clamp(2, 4) as usize - 2
}

pub(crate) fn grid_rename_max_rows_for(ExtraLines: usize, Room: f32, Line: f32) -> usize {

	let Least = (2 + ExtraLines).max(3);
	if Line <= 0. || !Room.is_finite() || Room <= 0. {
		return Least;
	}
	((Room / Line).floor() as usize).saturating_sub(1).max(Least)

}

fn grid_rename_rows_at(ExtraLines: usize, NameTop: f32, ListBottom: f32, Line: f32) -> usize {
	grid_rename_max_rows_for(ExtraLines, ListBottom - NameTop, Line)
}

pub(crate) fn strip_rename_newlines(S: &str) -> String {
	S.replace(['\r', '\n'], "")
}

fn picture_px(Step: u32, Visual: Pixels, Scale: f32) -> u32 {
	Step.max((f32::from(Visual) * Scale).ceil() as u32)
}

const CARD_LINE_GAP: f32 = 2.;

#[cfg(test)]
fn card_text_margin() -> f32 {
	(88.0f32 - f32::from(GRID_GAP) - (20.0f32 + 3. * 16.0f32 + 3. * CARD_LINE_GAP)) / 2.
}

#[cfg(test)]
fn tile_name_room(Size: usize, Compact: bool) -> f32 {

	let (_, row, Thumb) = GRID_SIZES[Size];
	let Visual = Thumb as f32 * 0.75f32;
	let (row, Padding, Frame, Gap) = if Compact { (row - 12.0f32, 4., 0., 0.) } else { (row, 8., 4., 4.) };
	row - f32::from(GRID_GAP) - 2. - Padding - (Visual + Frame) - Gap

}

pub(crate) const ROW_SIZES: [f32; 5] = [22., 30., 36., 44., 52.];
const COMPACT_ROW_SIZES: [f32; 5] = [20., 22., 28., 34., 42.];
const EXPLORER_ROW_SIZES: [f32; 5] = [22., 28., 34., 42., 50.];

const SLOW_LOAD: std::time::Duration = std::time::Duration::from_millis(400);

fn same_root(Root: &Path, path: &Path) -> bool {

	let Norm = |P: &Path| P.to_string_lossy().trim_end_matches('\\').to_ascii_uppercase();
	let r = Norm(Root);
	r.len() == 2 && r.ends_with(':') && r == Norm(path)

}

fn empty_state(P: &Palette, icon: L, Title: String, Sub: &'static str) -> impl IntoElement {
	v_flex()
		.flex_1()
		.size_full()
		.items_center()
		.justify_center()
		.gap_2()
		.child(Icon::new(icon).size(px(40.)).text_color(P.text_tertiary))
		.child(div().text_color(P.text_secondary).child(Title))
		.when(!Sub.is_empty(), |D| D.child(div().text_xs().text_color(P.text_tertiary).child(Sub)))
}

fn focus_ring(P: &Palette, Radius: Pixels) -> Div {
	div().absolute().top(px(2.)).bottom(px(2.)).left(px(2.)).right(px(2.)).rounded(Radius - px(2.)).border_2().border_color(P.accent)
}

fn focus_walk_fill(P: &Palette) -> Hsla {
	theme::wash(P.selection, P.accent, if P.dark { 0.16 } else { 0.12 })
}

pub(crate) fn details_gutter(ListWidth: f32) -> f32 {
	(ListWidth * 0.02).clamp(20., 36.)
}

#[cfg(test)]
mod gutter_tests {
	use super::details_gutter;

	#[test]
	fn the_strip_grows_with_the_list_between_its_two_ends() {

		assert_eq!(details_gutter(0.), 20.);
		assert_eq!(details_gutter(740.), 20., "a 1300 px window with the sidebar and the preview pane");
		assert_eq!(details_gutter(1000.), 20.);
		assert_eq!(details_gutter(1200.), 24.);
		assert_eq!(details_gutter(1600.), 32., "the list of the picture in issue 25 (a 2560 px window)");
		assert_eq!(details_gutter(1800.), 36.);
		assert_eq!(details_gutter(4000.), 36.);

	}

	#[test]
	fn it_never_shrinks_while_the_list_widens() {

		let mut last = 0.;
		for w in (0..4000).step_by(10) {
			let G = details_gutter(w as f32);
			assert!(G >= last, "{w}");
			last = G;
		}

	}
}

fn is_lnk(path: &std::path::Path) -> bool {
	path.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk"))
}

fn is_library_file(path: &std::path::Path) -> bool {
	path.extension().is_some_and(|E| E.eq_ignore_ascii_case("library-ms"))
}

pub(crate) fn shortcut_folder(Link: &std::path::Path) -> Option<PathBuf> {
	fw_win::shortcut::resolve(Link).ok().map(|I| I.target).filter(|t| !t.as_os_str().is_empty() && t.is_dir())
}

fn shortcut_navigation(Link: &Path) -> Option<Location> {

	let Info = fw_win::shortcut::resolve(Link).ok()?;
	if Info.target.is_dir() {
		Some(Location::Path(Info.target))
	} else {
		Location::from_saved_search_file(&Info.target).filter(|_| Info.args.is_empty() && Info.target.is_file())
	}

}

pub(crate) fn open_file_or_link(path: PathBuf, Cx: &mut App, folder: impl FnOnce(Location, &mut App) + 'static) {

	if let Some(Loc) = Location::from_saved_search_file(&path) {
		return folder(Loc, Cx);
	}
	if !is_lnk(&path) {
		return open_in_background(path, Cx);
	}
	Cx.spawn(async move |Cx| {
		let Link = path.clone();
		let Loc = Cx.background_executor().spawn(async move { shortcut_navigation(&Link) }).await;
		let _ = Cx.update(|Cx| match Loc {
			Some(Loc) => folder(Loc, Cx),
			None => open_in_background(path, Cx),
		});
	})
	.detach();

}

fn remote_open_dir(Url: &std::path::Path) -> PathBuf {

	let folder = Url.parent().map(|P| P.to_string_lossy().replace('\\', "/")).unwrap_or_default();
	let hash = folder.bytes().fold(0xcbf2_9ce4_8422_2325u64, |H, B| (H ^ u64::from(B)).wrapping_mul(0x0100_0000_01b3));
	std::env::temp_dir().join("foldwick-ftp").join(format!("{hash:016x}"))

}

pub(crate) fn open_in_background(path: PathBuf, Cx: &mut App) {
	open_in_background_sorted(path, SortKey::Name, true, Cx)
}

pub(crate) fn open_in_background_sorted(path: PathBuf, Key: SortKey, Ascending: bool, Cx: &mut App) {

	if !fw_win::ftp::is_remote(&path) && crate::nav_touch::may_hold_archive(&path) && !path.exists() && crate::archive_view::split(&path).is_some() {
		crate::archive_view::open_items(Cx, vec![path]);
		return;
	}
	let Owner = fw_win::shell::own_foreground_window();
	std::thread::spawn(move || {
		fw_win::shell::set_open_owner(Owner);
		let Own = !fw_win::ftp::is_remote(&path);
		let path = if !Own {
			let Name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
			if fw_win::sftp::is_sftp(&path) && !fw_win::sftp::local_name_ok(&Name.to_string_lossy()) {
				log::warn!("sftp open {path:?}: the name cannot be a file's name on Windows");
				return;
			}
			let Dir = remote_open_dir(&path);
			let _ = std::fs::create_dir_all(&Dir);
			let Local = Dir.join(Name);
			if let Err(E) = fw_win::remote::download(&path.to_string_lossy(), &Local) {
				log::warn!("ftp download {path:?}: {E}");
				return;
			}
			Local
		} else {
			path
		};
		match fw_win::openrules::open_in_order(&path, Key, Ascending) {
			Ok(_) if Own && path.is_file() => fw_win::shell::note_recent(&path),
			Ok(_) => {}
			Err(E) => log::warn!("open {path:?}: {E}"),
		}
	});

}

impl Render for FolderView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		#[cfg(windows)]
		if self.cloud_generation.is_some_and(|G| !crate::hyperdrive::is_current(G)) {
			self.load_inner(false, Cx);
		}
		self.tc_on = Cx.global::<crate::settings::Settings>().tc_keys;
		self.tc_unmark = Cx.global::<crate::settings::Settings>().tc_arrows_unmark;
		self.name_line = tile_name_line(f32::from(crate::settings::list_text_px(Window)));
		if self.parts_shown.replace(false) && !self.part_tick {
			self.part_tick = true;
			Cx.spawn(async move |This, Cx| {
				Cx.background_executor().timer(std::time::Duration::from_millis(700)).await;
				let _ = This.update(Cx, |V, Cx| {
					V.part_tick = false;
					Cx.notify();
				});
			})
			.detach();
		}
		if std::mem::take(&mut self.pending_rename) {
			self.begin_rename(Window, Cx);
			Cx.on_next_frame(Window, |This, Window, Cx| {
				if let Some((_, Inp)) = This.renaming.clone() {
					Inp.focus(Window, Cx);
				}
			});
		}
		let P = Palette::for_window(Window);
		if self.view_mode == ViewMode::Details {
			self.refresh_auto_cols(Window, Cx);
		}
		let OnSettings = *self.location() == Location::Settings;
		if OnSettings && !self.settings_shown {
			crate::settings_view::entered(Cx);
		}
		self.settings_shown = OnSettings;
		let Content = match self.location() {
			Location::Home => {
				let Page = self.render_home(&P, Window, Cx);
				self.wrap_nav_anim(Page, true)
			}
			Location::Settings => {
				let Page = crate::settings_view::render(&P, Window, Cx, self.lens_owner, &self.settings_scroll);
				self.wrap_nav_anim(Page, true)
			}
			Location::DiskUsage(Root) => {
				let Root = Root.clone();
				let Dv = match &self.disk_usage {
					Some(Dv) if Dv.read(Cx).root() == Root => Dv.clone(),
					_ => {
						let Dv = Cx.new(|Cx| crate::disk_usage::DiskUsageView::new(Root, Cx));
						Cx.subscribe_in(&Dv, Window, |This, _, Ev: &crate::disk_usage::DiskEvent, Window, Cx| match Ev {
							crate::disk_usage::DiskEvent::ShowInFolder(path) => {
								if let (Some(Parent), Some(Name)) = (path.parent(), path.file_name()) {
									This.set_reselect(Name.to_string_lossy().into_owned());
									This.navigate(Location::Path(Parent.to_path_buf()), Cx);
								}
							}
							crate::disk_usage::DiskEvent::OpenInNewTab(path) => Cx.emit(FolderEvent::OpenInNewTab(Location::Path(path.clone()))),
							crate::disk_usage::DiskEvent::Delete(Paths) => This.delete_paths(Paths.clone(), false, Window, Cx),
						})
						.detach();
						self.disk_usage = Some(Dv.clone());
						Dv
					}
				};
				self.wrap_nav_anim(div().size_full().child(Dv).into_any_element(), true)
			}
			Location::Downloads => {
				let Dv = match &self.downloads {
					Some(Dv) => Dv.clone(),
					None => {
						let Dv = Cx.new(|Cx| crate::downloads_view::DownloadsView::new(false, Cx));
						self.downloads = Some(Dv.clone());
						Dv
					}
				};
				self.wrap_nav_anim(div().size_full().child(Dv).into_any_element(), true)
			}
			Location::WhatsNew => {
				crate::addons_page::watch_pages(Cx);
				crate::whats_new::render(&P, Cx, &self.settings_scroll)
			}
			Location::RecycleBin => {
				let Rv = self.bin_view(Cx);
				self.wrap_nav_anim(div().size_full().child(Rv).into_any_element(), true)
			}
			_ => self.render_details(&P, Window, Cx),
		};
		div()
			.id("folder-view")
			.key_context(FOLDER_CTX)
			.track_focus(&self.focus)
			.size_full()
			.on_action(Cx.listener(|This, _: &BackspaceBack, Window, Cx| {
				if This.focus.is_focused(Window) && This.renaming.is_none()
					&& (!Cx.global::<crate::settings::Settings>().backspace_to_parent || !parent_backspace_list(This.location()))
					&& crate::keymap_editor::capturing(Cx).is_none()
				{
					This.back(Cx);
				} else {
					Cx.propagate();
				}
			}))
			.on_action(Cx.listener(|This, _: &SelectNext, Window, Cx| {
				if This.rename_arrow(true, Window, Cx) {
				} else if This.bin_key_move(1, false, Cx) {
				} else if !This.home_arrow(HomeMove::Down, Cx) {
					This.parent_focus = false;
					This.key_move(This.row_step(), Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &SelectPrev, Window, Cx| {
				if This.rename_arrow(false, Window, Cx) {
				} else if This.bin_key_move(-1, false, Cx) {
				} else if !This.home_arrow(HomeMove::Up, Cx) {
					if This.parent_row_focused(Cx) {
						return;
					}
					if This.renaming.is_none() && This.has_parent_row(Cx) && This.cursor.is_some_and(|c| (c as isize) < This.row_step().max(1)) {
						This.focus_parent_row(Cx);
						return;
					}
					This.key_move(-This.row_step(), Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &ExtendNext, _, Cx| if !This.bin_key_move(1, true, Cx) { This.move_cursor(This.row_step(), true, Cx) }))
			.on_action(Cx.listener(|This, _: &ExtendPrev, _, Cx| if !This.bin_key_move(-1, true, Cx) { This.move_cursor(-This.row_step(), true, Cx) }))
			.on_action(Cx.listener(|This, _: &SelectLeft, _, Cx| {
				if This.bin_key_move(-1, false, Cx) {
					return;
				}
				match This.view_mode {
				_ if This.renaming.is_some() => {}
				_ if matches!(This.location(), Location::Home) => {
					This.home_arrow(HomeMove::Left, Cx);
				}
				ViewMode::Grid => This.key_move(This.arrow_step(-1), Cx),
				ViewMode::Columns => This.up(Cx),
				ViewMode::Details => {}
			}
			}))
			.on_action(Cx.listener(|This, _: &SelectRight, _, Cx| {
				if This.bin_key_move(1, false, Cx) {
					return;
				}
				match This.view_mode {
				_ if This.renaming.is_some() => {}
				_ if matches!(This.location(), Location::Home) => {
					This.home_arrow(HomeMove::Right, Cx);
				}
				ViewMode::Grid => This.key_move(This.arrow_step(1), Cx),
				ViewMode::Columns => {
					if let Some(Ei) = This.cursor_entry().filter(|&Ei| This.entries[Ei as usize].is_dir()) {
						This.open_entry(Ei, Cx);
					}
				}
				ViewMode::Details => {}
			}
			}))
			.on_action(Cx.listener(|This, _: &ExtendLeft, _, Cx| {
				if This.bin_key_move(-1, true, Cx) {
				} else if This.renaming.is_none() && This.view_mode == ViewMode::Grid {
					This.move_cursor(This.arrow_step(-1), true, Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &ExtendRight, _, Cx| {
				if This.bin_key_move(1, true, Cx) {
				} else if This.renaming.is_none() && This.view_mode == ViewMode::Grid {
					This.move_cursor(This.arrow_step(1), true, Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &PageDown, _, Cx| {
				if This.bin_key_move(PAGE_STEP, false, Cx) {
				} else if !This.home_arrow(HomeMove::PageDown, Cx) {
					This.key_move(PAGE_STEP, Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &PageUp, _, Cx| {
				if This.bin_key_move(-PAGE_STEP, false, Cx) {
				} else if !This.home_arrow(HomeMove::PageUp, Cx) {
					This.key_move(-PAGE_STEP, Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &ExtendPageDown, _, Cx| if !This.bin_key_move(PAGE_STEP, true, Cx) { This.move_cursor(PAGE_STEP, true, Cx) }))
			.on_action(Cx.listener(|This, _: &ExtendPageUp, _, Cx| if !This.bin_key_move(-PAGE_STEP, true, Cx) { This.move_cursor(-PAGE_STEP, true, Cx) }))
			.on_action(Cx.listener(|This, _: &SelectFirst, _, Cx| {
				if This.bin_key_move(isize::MIN / 2, false, Cx) {
				} else if !This.home_arrow(HomeMove::First, Cx) {
					This.key_move(isize::MIN / 2, Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &SelectLast, _, Cx| {
				if This.bin_key_move(isize::MAX / 2, false, Cx) {
				} else if !This.home_arrow(HomeMove::Last, Cx) {
					This.key_move(isize::MAX / 2, Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &ExtendFirst, _, Cx| if !This.bin_key_move(isize::MIN / 2, true, Cx) { This.move_cursor(isize::MIN / 2, true, Cx) }))
			.on_action(Cx.listener(|This, _: &ExtendLast, _, Cx| if !This.bin_key_move(isize::MAX / 2, true, Cx) { This.move_cursor(isize::MAX / 2, true, Cx) }))
			.on_action(Cx.listener(|This, _: &SelectAll, _, Cx| {
				if matches!(This.location(), Location::RecycleBin) {
					if let Some(Rv) = This.recycle.clone() {
						Rv.update(Cx, |r, Cx| r.select_all(Cx));
					}
					return;
				}
				if matches!(This.location(), Location::DiskUsage(_)) {
					if let Some(Dv) = This.analysis() {
						Dv.update(Cx, |V, Cx| V.select_all(Cx));
					}
					return;
				}
				This.selected = This.visible.iter().copied().collect();
				This.bump_selection();
				This.focus_walk = false;
				Cx.notify();
			}))
			.on_action(Cx.listener(|This, _: &ToggleAllGroups, _, Cx| This.toggle_all_groups(Cx)))
			.on_action(Cx.listener(|This, _: &InvertSelection, _, Cx| {
				if matches!(This.location(), Location::RecycleBin) {
					if let Some(Rv) = This.recycle.clone() {
						Rv.update(Cx, |r, Cx| r.invert_selection(Cx));
					}
					return;
				}
				let Next: HashSet<u32> = This.visible.iter().copied().filter(|I| !This.selected.contains(I)).collect();
				This.selected = Next;
				This.bump_selection();
				This.focus_walk = false;
				Cx.notify();
			}))
			.on_action(Cx.listener(|This, _: &ToggleSelection, _, Cx| {
				if let Some(Ei) = This.cursor.and_then(|c| This.visible.get(c)).copied() {
					if !This.selected.remove(&Ei) {
						This.selected.insert(Ei);
					}
					This.bump_selection();
					This.focus_walk = true;
					Cx.notify();
				}
			}))
			.on_action(Cx.listener(|This, _: &ClearSelection, Window, Cx| {
				if This.ring.escape() {
					Cx.notify();
					return;
				}
				if QUICK_LOOK_OPEN.load(Ordering::Relaxed) {
					Cx.emit(FolderEvent::CloseDirectLook);
					return;
				}
				if This.renaming.is_some() {
					This.cancel_rename(Window, Cx);
					return;
				}
				if crate::ops::cancel_cloud_cut() || crate::cut_marks::cancel() {
					Cx.notify();
					return;
				}
				if escape_clears_filter(This.selected.len(), &This.filter.query) {
					Cx.emit(FolderEvent::ClearFilter);
					return;
				}
				This.selected.clear();
				This.bump_selection();
				This.focus_walk = false;
				Cx.emit(FolderEvent::Escape);
				Cx.notify();
			}))
			.on_action(Cx.listener(|This, _: &OpenSelected, Window, Cx| {
				if This.renaming.is_some() {
					This.commit_rename(Window, Cx)
				} else if This.parent_row_focused(Cx) {
					This.up(Cx)
				} else {
					This.open_selected(Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &OpenInDirectLook, _, Cx| {
				if !This.open_in_directlook(Cx) {
					Cx.propagate();
				}
			}))
			.on_action(Cx.listener(|This, _: &OpenInNewWindow, _, Cx| {
				let Dirs: Vec<PathBuf> = This.selection_with_kind().into_iter().filter(|(_, D)| *D).map(|(P, _)| P).take(8).collect();
				if Dirs.is_empty() && This.selected.is_empty() {
					Cx.emit(FolderEvent::OpenInNewWindow(This.location().clone()));
				}
				for D in Dirs {
					Cx.emit(FolderEvent::OpenInNewWindow(Location::Path(D)));
				}
			}))
			.on_action(Cx.listener(|This, _: &OpenSelectedInNewTab, Window, Cx| {
				if This.renaming.is_some() {
					This.commit_rename(Window, Cx);
					return;
				}
				let Sel = This.selection_with_kind();
				let mut Dirs: Vec<PathBuf> = Sel.iter().filter(|(_, D)| *D).map(|(P, _)| P.clone()).take(8).collect();
				if Dirs.is_empty() && Sel.len() == 1 && Cx.global::<crate::settings::Settings>().browse_archives && crate::archive_view::is_browsable(&Sel[0].0) {
					Dirs.push(Sel[0].0.clone());
				}
				if Dirs.is_empty() && This.selected.is_empty() {
					Cx.emit(FolderEvent::OpenInNewTab(This.location().clone()));
				}
				for D in Dirs {
					Cx.emit(FolderEvent::OpenInNewTab(Location::Path(D)));
				}
			}))
			.on_action(Cx.listener(|This, _: &Properties, _, Cx| {
				if let Some(P) = This.home_selected.clone().filter(|_| matches!(This.location(), Location::Home) && This.selection_paths().is_empty()) {
					crate::properties_view::open(vec![P], This.images.clone(), Cx);
					return;
				}
				This.properties(Cx)
			}))
			.on_action(Cx.listener(|This, _: &OpenWith, _, Cx| This.open_with(Cx)))
			.on_action(Cx.listener(|This, _: &CopyItems, Window, Cx| This.copy_to_clipboard(fw_win::fileops::Transfer::Copy, Window, Cx)))
			.on_action(Cx.listener(|This, _: &CutItems, Window, Cx| This.copy_to_clipboard(fw_win::fileops::Transfer::Move, Window, Cx)))
			.on_action(Cx.listener(|This, _: &PasteItems, Window, Cx| This.paste(Window, Cx)))
			.on_action(Cx.listener(|This, _: &PasteIntoSelected, Window, Cx| This.paste_into_selected(Window, Cx)))
			.on_action(Cx.listener(|This, _: &PasteShortcut, Window, Cx| This.paste_shortcuts(Window, Cx)))
			.on_action(Cx.listener(|This, _: &DuplicateItems, _, Cx| {
				if This.renaming.is_some() {
					Cx.propagate();
				} else {
					This.duplicate_selected(Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &CopyToOtherPane, _, Cx| This.to_other_pane(fw_win::fileops::Transfer::Copy, Cx)))
			.on_action(Cx.listener(|This, _: &MoveToOtherPane, _, Cx| This.to_other_pane(fw_win::fileops::Transfer::Move, Cx)))
			.on_action(Cx.listener(|This, _: &DeleteItems, w, Cx| {
				if !This.bin_delete(w, Cx) {
					This.delete_selected(false, w, Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &DeletePermanently, w, Cx| {
				if !This.bin_delete(w, Cx) {
					This.delete_selected(true, w, Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &RenameItem, Window, Cx| {
				if This.location().cloud_address().is_some() {
					This.begin_rename(Window, Cx);
				} else if This.selected.len() > 1 {
					let InPlace = Cx.global::<crate::settings::Settings>().rename_several_in_place;
					if !(InPlace && This.renaming.is_none() && This.begin_multi_rename(Window, Cx)) {
						Cx.emit(FolderEvent::BulkRename(This.selection_paths()));
					}
				} else {
					This.begin_rename(Window, Cx)
				}
			}))
			.on_action(Cx.listener(|This, _: &NewFolder, Window, Cx| This.create_new(true, Window, Cx)))
			.on_action(Cx.listener(|This, _: &NewTextFile, Window, Cx| This.create_new(false, Window, Cx)))
			.on_action(Cx.listener(|This, _: &DownloadFromLink, Window, Cx| This.download_from_link(Window, Cx)))
			.on_action(Cx.listener(|This, _: &CopyPath, _, Cx| This.copy_path(Cx)))
			.on_action(Cx.listener(|This, _: &CopyPathQuoted, _, Cx| This.copy_path_with(true, Cx)))
			.on_action(Cx.listener(|This, _: &CopyName, _, Cx| This.copy_names(false, Cx)))
			.on_action(Cx.listener(|This, _: &CopyNameWithoutExtension, _, Cx| This.copy_names(true, Cx)))
			.on_action(Cx.listener(|This, _: &RotateRight, Window, Cx| This.rotate_selection(true, Window, Cx)))
			.on_action(Cx.listener(|This, _: &RotateLeft, Window, Cx| This.rotate_selection(false, Window, Cx)))
			.on_action(Cx.listener(|This, _: &Redo, _, Cx| {
				if This.renaming.is_none() {
					crate::undo::redo(Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &ZoomIn, _, Cx| This.zoom(1, Cx)))
			.on_action(Cx.listener(|This, _: &AddToShelf, _, Cx| {
				let Paths = This.selection_paths();
				if !Paths.is_empty() {
					Cx.emit(FolderEvent::AddToShelf(Paths));
				}
			}))
			.on_action(Cx.listener(|This, _: &ZoomOut, _, Cx| This.zoom(-1, Cx)))
			.on_action(Cx.listener(|This, _: &Undo, _, Cx| {
				if This.renaming.is_none() {
					crate::undo::undo(Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &ShowContextMenu, Window, Cx| {
				let Bg = This.selected.is_empty();
				This.show_context_menu(Bg, Window, Cx)
			}))
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
				This.end_autoscroll(Cx);
				This.on_typeahead(Ev, Cx)
			}))
			.on_key_up(Cx.listener(|This, Ev: &KeyUpEvent, _, Cx| This.on_key_up(Ev, Cx)))
			.on_mouse_down(MouseButton::Middle, Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| This.begin_autoscroll(Ev.position, Window, Cx)))
			.on_mouse_down(
				MouseButton::Navigate(NavigationDirection::Back),
				Cx.listener(|This, _: &MouseDownEvent, _, Cx| {
					This.back(Cx);
					Cx.stop_propagation();
				}),
			)
			.on_mouse_down(
				MouseButton::Navigate(NavigationDirection::Forward),
				Cx.listener(|This, _: &MouseDownEvent, _, Cx| {
					This.forward(Cx);
					Cx.stop_propagation();
				}),
			)
			.relative()
			.child(Content)
			.children(self.input_method_layer(&P, Window, Cx))
			.when_some(self.autoscroll.as_ref().map(|A| A.anchor), |D, Anchor| D.child(autoscroll_layer(Anchor, &P, Cx)))

	}
}

struct AutoScroll {
	anchor: Point<Pixels>,
	handle: ScrollHandle,
	began: Instant,
	last: Instant,
}

pub(crate) fn drag_edge_speed(Y: f32, Height: f32) -> f32 {

	let Band = (Height / 5.).clamp(12., 48.);

	if Y < Band {
		-18.0f32 * (1. - Y.max(0.) / Band).max(0.15)
	} else if Y > Height - Band {
		18.0f32 * (1. - (Height - Y).max(0.) / Band).max(0.15)
	} else {
		0.
	}

}

pub(crate) fn autoscroll_speed(Dy: f32) -> f32 {

	let D = Dy.abs();
	if D <= 15.0f32 { 0. } else { Dy.signum() * D.powf(2.2f32) * 0.02f32 }

}

pub(crate) fn autoscroll_frame_step(Dy: f32, Dt: Duration) -> f32 {
	autoscroll_speed(Dy) * Dt.as_secs_f32().clamp(0.001, 0.05)
}

fn downloads_kept(At: &Location) -> bool {
	matches!(At, Location::Downloads)
}

fn autoscroll_layer(Anchor: Point<Pixels>, P: &Palette, Cx: &mut Context<FolderView>) -> AnyElement {

	let Mark = deferred(
		anchored().position(point(Anchor.x - px(14.), Anchor.y - px(14.))).child(
			div()
				.size(px(28.))
				.flex()
				.items_center()
				.justify_center()
				.rounded_full()
				.bg(P.card_bg)
				.border_1()
				.border_color(P.border)
				.shadow_md()
				.child(Icon::new(L::ChevronsUpDown).size(icon::MD).text_color(P.text_secondary)),
		),
	);
	div()
		.id("autoscroll-layer")
		.absolute()
		.inset_0()
		.occlude()
		.cursor(CursorStyle::ResizeUpDown)
		.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, Cx| {
			Cx.stop_propagation();
			This.end_autoscroll(Cx)
		}))
		.on_mouse_down(MouseButton::Right, Cx.listener(|This, _: &MouseDownEvent, _, Cx| {
			Cx.stop_propagation();
			This.end_autoscroll(Cx)
		}))
		.on_mouse_down(MouseButton::Middle, Cx.listener(|This, _: &MouseDownEvent, _, Cx| {
			Cx.stop_propagation();
			This.end_autoscroll(Cx)
		}))
		.on_mouse_up(MouseButton::Middle, Cx.listener(|This, Ev: &MouseUpEvent, _, Cx| {
			if let Some(A) = &This.autoscroll {
				let Moved = (Ev.position.y - A.anchor.y).abs() > px(24.) || (Ev.position.x - A.anchor.x).abs() > px(24.);
				if Moved && A.began.elapsed() > Duration::from_millis(350) {
					This.end_autoscroll(Cx);
				}
			}
		}))
		.child(Mark)
		.into_any_element()

}

fn trace_live() -> bool {

	static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*ON.get_or_init(|| std::env::var_os("FOLDWICK_TRACE_LIVE").is_some())

}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FirstClick {
	load: u64,
	name: Option<Arc<str>>,
}

struct ColPick {
	target: PathBuf,
	is_dir: bool,
	at: Instant,
}

struct RowPress {
	origin: Point<Pixels>,
	item: u32,
	open_on_release: bool,
	on_release: Release,
	band: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Release {
	Nothing,
	Deselect(u32),
	SelectOnly,
}

pub(crate) fn scrollbar_mode() -> ScrollbarMode {

	let Always = crate::settings::SCROLLBAR_ALWAYS.load(std::sync::atomic::Ordering::Relaxed) || fw_win::scrollbars::always_shown();
	if Always { ScrollbarMode::Always } else { ScrollbarMode::Scrolling }

}

fn rtl_grid_lines(Name: &str, Avail: Pixels, Window: &Window) -> Vec<String> {

	let Style = Window.text_style();
	let Size = crate::settings::list_text_px(Window);
	let Width = |S: &str| {
		let Text: SharedString = S.to_string().into();
		let Run = Style.to_run(Text.len());
		Window.text_system().shape_line(Text, Size, &[Run], None).width
	};
	rtl_lines(Name, Avail, 2 + extra_name_lines(), &Width)

}

fn rtl_lines(Name: &str, Avail: Pixels, Max: usize, Width: &dyn Fn(&str) -> Pixels) -> Vec<String> {

	if Width(Name) <= Avail {
		return vec![Name.to_string()];
	}
	let Words: Vec<&str> = Name.split(' ').collect();
	let mut Rest = &Words[..];
	let mut Lines = Vec::new();
	while Lines.len() + 1 < Max.max(1) && Width(&Rest.join(" ")) > Avail {
		let mut Take = 0;
		for I in 1..Rest.len() {
			if Width(&Rest[..I].join(" ")) > Avail {
				break;
			}
			Take = I;
		}
		if Take == 0 {
			break;
		}
		Lines.push(Rest[..Take].join(" "));
		Rest = &Rest[Take..];
	}
	Lines.push(cut_to_width(&Rest.join(" "), Avail, Width));
	Lines

}

fn cut_to_width(Text: &str, Avail: Pixels, Width: &dyn Fn(&str) -> Pixels) -> String {

	if Width(Text) <= Avail {
		return Text.to_string();
	}
	let mut Chars: Vec<char> = Text.chars().collect();
	while !Chars.is_empty() {
		Chars.pop();
		let Cut: String = Chars.iter().collect::<String>().trim_end().to_string() + "…\u{200F}";
		if Width(&Cut) <= Avail {
			return Cut;
		}
	}
	"…".to_string()

}

fn shared_sizes_after(Shared: (u8, u8), Before: (u8, u8), Now: (u8, u8)) -> (u8, u8) {
	(if Before.0 != Now.0 { Now.0 } else { Shared.0 }, if Before.1 != Now.1 { Now.1 } else { Shared.1 })
}

#[cfg(test)]
mod shared_size_tests {
	use super::shared_sizes_after;

	#[test]
	fn the_default_size_that_changed_becomes_the_shared_layouts_and_the_other_stays() {

		assert_eq!(shared_sizes_after((1, 3), (1, 2), (4, 2)), (4, 3));
		assert_eq!(shared_sizes_after((2, 3), (1, 2), (1, 0)), (2, 0));
		assert_eq!(shared_sizes_after((2, 3), (1, 2), (4, 0)), (4, 0));
		assert_eq!(shared_sizes_after((2, 3), (1, 2), (1, 2)), (2, 3));

	}

	#[test]
	fn default_shared_layout_maps_settings_defaults() {

		let S = crate::settings::Settings {
			default_view: crate::settings::DefaultView::Grid,
			default_sort: fw_core::SortKey::Modified,
			default_sort_desc: true,
			folders_first: true,
			files_first: false,
			folders_follow_sort: false,
			default_row_size: 2,
			default_grid_size: 3,
			default_group: "none".to_string(),
			..Default::default()
		};
		let L = super::default_shared_layout(&S);
		assert_eq!(L.view, 1);
		assert_eq!(L.sort, fw_core::SortKey::Modified);
		assert!(L.desc);
		assert!(L.dirs_first && !L.files_first);
		assert_eq!(L.row_size, 2);
		assert_eq!(L.grid_size, 3);
		assert_eq!(L.group, 0);
		assert!(!L.pinned);

	}
}

fn tag_layout_key(Id: u32) -> PathBuf {
	PathBuf::from(format!("<tag {Id}>"))
}

#[cfg(windows)]
fn hover_time() -> std::time::Duration {

	use windows::Win32::UI::WindowsAndMessaging::{SPI_GETMOUSEHOVERTIME, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
	let mut Ms: u32 = 0;
	let IsOk = unsafe { SystemParametersInfoW(SPI_GETMOUSEHOVERTIME, 0, Some(&mut Ms as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok();
	std::time::Duration::from_millis(if IsOk && Ms > 0 { Ms.min(5000) as u64 } else { 400 })

}

#[cfg(not(windows))]
fn hover_time() -> std::time::Duration {
	std::time::Duration::from_millis(400)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoverSelect {
	None,
	SelectOnly,
	Add,
	Range,
}

fn hover_select_action(AlreadySelected: bool, Busy: bool, Ctrl: bool, Shift: bool) -> HoverSelect {

	if Busy {
		return HoverSelect::None;
	}
	if Shift {
		HoverSelect::Range
	} else if Ctrl {
		if AlreadySelected { HoverSelect::None } else { HoverSelect::Add }
	} else if AlreadySelected {
		HoverSelect::None
	} else {
		HoverSelect::SelectOnly
	}

}

#[cfg(test)]
mod hover_media_tests {
	use std::path::{Path, PathBuf};
	use std::sync::Arc;

	#[test]
	fn details_of_a_replaced_file_are_not_kept() {

		let mut Map = super::HoverMediaMap::new();
		let path = PathBuf::from(r"C:\x\icon.png");
		Map.insert(path.clone(), ((1000, 300), Arc::new(vec![("Boyutlar", "16 x 16".to_string())])));
		assert_eq!(super::hover_media_kept(&Map, &path, (1000, 300)).unwrap()[0].1, "16 x 16");
		assert!(super::hover_media_kept(&Map, &path, (2000, 300)).is_none(), "written again: another date");
		assert!(super::hover_media_kept(&Map, &path, (1000, 9000)).is_none(), "the same date and another size");
		assert!(super::hover_media_kept(&Map, Path::new(r"C:\x\other.png"), (1000, 300)).is_none());

	}

	#[cfg(windows)]
	#[test]
	fn a_program_shows_its_file_version() {

		let Rows = super::read_hover_media(Path::new(r"C:\Windows\System32\cmd.exe"));
		assert_eq!(Rows.len(), 1, "{Rows:?}");
		assert_eq!(Rows[0].0, "Dosya sürümü");
		assert_eq!(Rows[0].1.split('.').filter(|n| n.parse::<u16>().is_ok()).count(), 4, "{Rows:?}");

		let Fake = std::env::temp_dir().join(format!("fw-hover-version-{}.exe", std::process::id()));
		std::fs::write(&Fake, b"not a program").unwrap();
		let Rows = super::read_hover_media(&Fake);
		let _ = std::fs::remove_file(&Fake);
		assert!(Rows.is_empty(), "{Rows:?}");

	}
}

#[cfg(test)]
mod hover_select_tests {
	use super::{HoverSelect, hover_select_action};

	#[test]
	fn hovering_an_already_selected_item_preserves_selection() {

		assert_eq!(hover_select_action(true, false, false, false), HoverSelect::None);
		assert_eq!(hover_select_action(true, false, true, false), HoverSelect::None);

	}

	#[test]
	fn hovering_an_unselected_item_selects_or_extends_according_to_modifiers() {

		assert_eq!(hover_select_action(false, false, false, false), HoverSelect::SelectOnly);
		assert_eq!(hover_select_action(false, false, true, false), HoverSelect::Add);
		assert_eq!(hover_select_action(false, false, false, true), HoverSelect::Range);
		assert_eq!(hover_select_action(true, false, false, true), HoverSelect::Range);

	}

	#[test]
	fn busy_states_suppress_hover_selection() {

		assert_eq!(hover_select_action(false, true, false, false), HoverSelect::None);
		assert_eq!(hover_select_action(false, true, true, false), HoverSelect::None);
		assert_eq!(hover_select_action(false, true, false, true), HoverSelect::None);

	}
}

fn row_press_band(Mode: ViewMode, OnItem: bool, WasSelected: bool, BoxesFromRows: bool, Plain: bool) -> Option<bool> {

	let TakesItem = OnItem || WasSelected;
	(BoxesFromRows && matches!(Mode, ViewMode::Details | ViewMode::Columns) && !TakesItem).then_some(!Plain)

}

fn details_right_click_hits_item(NamesOnly: bool, RenamingRow: bool, HitsName: bool) -> bool {
	!NamesOnly || RenamingRow || HitsName
}

fn details_middle_click_goes_up(NamesOnly: bool, HitName: bool, MiddleClickUp: bool) -> bool {
	MiddleClickUp && NamesOnly && !HitName
}

#[cfg(test)]
mod row_press_tests {
	#[test]
	fn details_blank_right_click_follows_names_only() {

		use super::details_right_click_hits_item;
		for Renaming in [false, true] {
			for HitsName in [false, true] {
				assert!(
					details_right_click_hits_item(false, Renaming, HitsName),
					"with full-row selection the whole row opens the item menu",
				);
			}
		}
		assert!(!details_right_click_hits_item(true, false, false));
		assert!(details_right_click_hits_item(true, false, true));
		assert!(details_right_click_hits_item(true, true, false));
		assert!(details_right_click_hits_item(true, true, true));

	}

	#[test]
	fn details_middle_click_up_only_outside_name_when_enabled() {

		use super::details_middle_click_goes_up;
		for NamesOnly in [false, true] {
			for HitName in [false, true] {
				assert!(
					!details_middle_click_goes_up(NamesOnly, HitName, false),
					"off by default: middle click never goes up when the setting is off",
				);
			}
		}
		assert!(!details_middle_click_goes_up(false, false, true), "full-row selection targets the item");
		assert!(!details_middle_click_goes_up(false, true, true), "full-row selection targets the item");
		assert!(!details_middle_click_goes_up(true, true, true), "middle-click on the name still opens the item");
		assert!(details_middle_click_goes_up(true, false, true), "outside the name in name-only Details mode goes up");

	}

	#[test]
	fn details_box_must_reach_the_icon_or_the_visible_label() {

		use super::{Bounds, NameTargets, point, px};
		let Rect = |X, Y, r, B| Bounds::from_corners(point(px(X), px(Y)), point(px(r), px(B)));
		let Targets = NameTargets { icon: Some(Rect(18., 7., 34., 23.)), label: Some(Rect(42., 5., 93., 25.)) };
		assert!(Targets.touches(Rect(20., 10., 20., 10.)));
		assert!(Targets.touches(Rect(92., 0., 120., 90.)));
		assert!(!Targets.touches(Rect(35., 0., 41., 90.)));
		assert!(!Targets.touches(Rect(94., 0., 400., 90.)));
		assert!(!Targets.touches(Rect(0., 0., 400., 4.)));

	}

	use super::{ViewMode, row_press_band};

	#[test]
	fn the_name_column_has_no_width_of_its_own_while_it_takes_the_spare_room() {

		use super::name_own_width;
		assert!(!crate::settings::Settings::default().name_column_fills, "off by default");
		assert_eq!(name_own_width(None, false, 300, true, 1000.), Some(300.));
		assert_eq!(name_own_width(None, false, 0, true, 1000.), Some(330.));
		assert_eq!(name_own_width(None, false, 0, false, 1000.), None);
		assert_eq!(name_own_width(None, true, 300, true, 1000.), None);
		for Fills in [false, true] {
			assert_eq!(name_own_width(Some(250.), Fills, 300, true, 1000.), Some(250.));
		}

	}

	#[test]
	fn a_box_starts_outside_the_columns_unless_the_setting_keeps_it_in() {

		use super::empty_space_starts_box;
		assert!(!crate::settings::Settings::default().details_box_in_columns, "off by default");
		for InRow in [false, true] {
			assert!(empty_space_starts_box(ViewMode::Details, InRow, false), "off: from anywhere, as before");
		}
		assert!(!empty_space_starts_box(ViewMode::Details, false, true), "right of the columns, or below the last row");
		assert!(empty_space_starts_box(ViewMode::Details, true, true), "beside a name, where only names select");
		for Mode in [ViewMode::Grid, ViewMode::Columns] {
			assert!(empty_space_starts_box(Mode, false, true), "the other views keep their boxes");
		}

	}

	#[test]
	fn a_row_is_dragged_by_its_item_and_starts_a_box_from_its_empty_space() {

		for Mode in [ViewMode::Details, ViewMode::Columns] {
			assert_eq!(row_press_band(Mode, true, false, true, true), None, "a press on the name, the icon or a cell's text drags the item");
			assert_eq!(row_press_band(Mode, false, false, true, true), Some(false), "a press on an unselected row's empty space starts a box");
			assert_eq!(row_press_band(Mode, false, false, true, false), Some(true), "with Ctrl or Shift the box adds to the selection");
			assert_eq!(row_press_band(Mode, false, false, false, true), None, "with the setting off the whole row drags");
			assert_eq!(row_press_band(Mode, false, false, false, false), None);
			assert_eq!(row_press_band(Mode, false, true, true, true), None, "a selected row's empty space drags the selection");
			assert_eq!(row_press_band(Mode, false, true, true, false), None, "with Ctrl too: a Ctrl drag of the selection copies it");
		}
		assert_eq!(row_press_band(ViewMode::Grid, false, false, true, true), None);

	}
}

#[cfg(test)]
mod rename_column_tests {
	use super::{LIST_COL_MAX, LIST_COL_MIN, rename_column_width, rename_grow};

	#[test]
	fn folders_follow_the_direction_only_when_asked() {

		use super::{folder_order, folders_follow};
		use fw_core::{SortDir, SortKey, SortSpec};
		let mut S = crate::settings::Settings::default();
		let (up, down) = (SortSpec::default(), SortSpec { dir: SortDir::Desc, ..SortSpec::default() });
		assert_eq!(folders_follow(down, &S), down, "off by default: the folders stay at the top");
		S.folders_follow_sort = true;
		let Turned = folders_follow(down, &S);
		assert!(Turned.files_first && !Turned.dirs_first, "Z to A: at the end");
		assert_eq!(folders_follow(SortSpec { dir: SortDir::Asc, ..Turned }, &S), up, "and back at the top");
		assert!(folders_follow(up.with_key(SortKey::Modified), &S).files_first);
		let Mixed = SortSpec { dirs_first: false, files_first: false, ..down };
		assert_eq!(folders_follow(Mixed, &S), Mixed, "a folder that mixes them stays mixed");
		(S.folders_first, S.files_first) = (false, true);
		assert_eq!((folder_order(&S, false), folder_order(&S, true)), ((false, true), (true, false)), "files first: the other way round");
		S.files_first = false;
		assert_eq!(folder_order(&S, true), (false, false));
		assert!(folders_follow(down, &S).files_first, "mixed in Settings, folders first in this folder");

	}

	#[test]
	fn the_arrows_in_the_rename_box_stop_at_the_ends_and_leave_grids_alone() {

		let To = |Vi, Step, Forward| super::arrow_has_neighbour(Vi, 3, Step, Forward);
		assert!(To(0, 1, true) && To(1, 1, true) && To(1, 1, false) && To(2, 1, false));
		assert!(!To(2, 1, true), "no item below the last");
		assert!(!To(0, 1, false), "none above the first");
		assert!(!To(0, 4, true), "in a grid the next item is beside this one");

	}

	#[test]
	fn the_details_rename_box_grows_past_its_column_within_the_list() {

		assert_eq!(rename_grow(200., 150., 600.), 0., "a name that fits leaves the row as it is");
		assert_eq!(rename_grow(200., 320.4, 600.), 121.);
		assert_eq!(rename_grow(200., 2000., 600.), 400., "no further than the list");
		assert_eq!(rename_grow(200., 320., 0.), 0., "nothing before the list has been measured");

	}

	#[test]
	fn the_rename_column_grows_with_the_typed_name() {

		let Chrome = 56.;
		assert_eq!(rename_column_width(LIST_COL_MIN, 200., Chrome), 256.);
		assert_eq!(rename_column_width(300., 100., Chrome), 300.);
		assert_eq!(rename_column_width(LIST_COL_MIN, 900., Chrome), LIST_COL_MAX);

	}
}

#[cfg(test)]
mod filter_enter_tests {
	use super::{FilterEnter, filter_enter_target, hand_cursor, home_tile_opens_on_single_click};
	use crate::settings::ClickPref;
	use std::collections::HashSet;

	#[test]
	fn enter_without_arrows_selects_first_result_not_old_selection() {

		let Visible = [12, 4, 9];
		for Selected in [HashSet::new(), HashSet::from([4]), HashSet::from([99])] {
			assert_eq!(filter_enter_target(&Visible, &Selected, false, |_| false), Some(FilterEnter::SelectFirst));
		}

	}

	#[test]
	fn enter_after_arrows_opens_the_single_visible_selection() {

		let Visible = [12, 4, 9];
		assert_eq!(filter_enter_target(&Visible, &HashSet::from([4]), true, |_| false), Some(FilterEnter::OpenSelected(4)));
		assert_eq!(filter_enter_target(&Visible, &HashSet::from([12]), true, |_| false), Some(FilterEnter::OpenSelected(12)));

	}

	#[test]
	fn enter_after_arrows_falls_back_if_selection_is_not_single_and_visible() {

		let Visible = [12, 4, 9];
		for Selected in [HashSet::new(), HashSet::from([99]), HashSet::from([4, 9])] {
			assert_eq!(filter_enter_target(&Visible, &Selected, true, |_| false), Some(FilterEnter::SelectFirst));
			assert_eq!(filter_enter_target(&Visible, &Selected, true, |_| true), Some(FilterEnter::OpenFirst(12)));
		}

	}

	#[test]
	fn enter_with_no_results_does_nothing_even_after_arrows() {
		for ArrowUsed in [false, true] {
			assert_eq!(filter_enter_target(&[], &HashSet::new(), ArrowUsed, |_| panic!("no result")), None);
			assert_eq!(filter_enter_target(&[], &HashSet::from([4]), ArrowUsed, |_| panic!("no result")), None);
		}
	}

	#[test]
	fn enter_without_arrows_respects_single_click_for_the_first_item() {

		let Visible = [12, 4, 9];
		let Selected = HashSet::from([4]);
		assert_eq!(filter_enter_target(&Visible, &Selected, false, |ei| ei == 12), Some(FilterEnter::OpenFirst(12)));
		assert_eq!(filter_enter_target(&Visible, &Selected, false, |ei| ei == 4), Some(FilterEnter::SelectFirst));

	}

	#[test]
	fn second_enter_opens_the_first_result_the_first_enter_selected() {

		let Visible = [12, 4, 9];
		assert_eq!(filter_enter_target(&Visible, &HashSet::new(), false, |_| false), Some(FilterEnter::SelectFirst));
		assert_eq!(filter_enter_target(&Visible, &HashSet::from([12]), true, |_| false), Some(FilterEnter::OpenSelected(12)));

	}

	#[test]
	fn the_hand_shows_only_where_one_click_opens() {

		assert!(!hand_cursor(ClickPref::Never, true));
		assert!(!hand_cursor(ClickPref::Never, false));
		assert!(hand_cursor(ClickPref::Folders, true));
		assert!(!hand_cursor(ClickPref::Folders, false));
		assert!(hand_cursor(ClickPref::Always, true));
		assert!(hand_cursor(ClickPref::Always, false));
		assert!(!hand_cursor(ClickPref::Home, true));
		assert!(!hand_cursor(ClickPref::Home, false));
		assert!(home_tile_opens_on_single_click(ClickPref::Home));
		assert!(home_tile_opens_on_single_click(ClickPref::Folders));
		assert!(home_tile_opens_on_single_click(ClickPref::Always));
		assert!(!home_tile_opens_on_single_click(ClickPref::Never));

	}

	#[test]
	fn only_an_open_ends_the_filter_session() {

		assert!(!FilterEnter::SelectFirst.opens());
		assert!(FilterEnter::OpenFirst(12).opens());
		assert!(FilterEnter::OpenSelected(4).opens());

	}
}

#[cfg(test)]
mod extend_selection_tests {
	use std::collections::HashSet;

	use super::{Entry, add_between, extend_range, patch_entries, remapped_place, restored_place, select_between};

	#[test]
	fn ctrl_shift_adds_a_second_run_to_the_first() {

		let Visible: Vec<u32> = (0..20).collect();
		let mut Sel = HashSet::new();
		select_between(&mut Sel, &Visible, 1, 3);
		Sel.insert(8);
		let Cursor = add_between(&mut Sel, &Visible, 8, 11);
		let mut Out: Vec<u32> = Sel.into_iter().collect();
		Out.sort_unstable();
		assert_eq!(Out, [1, 2, 3, 8, 9, 10, 11]);
		assert_eq!(Cursor, 11);

	}

	fn selected(From: usize, To: usize, n: u32) -> (Vec<u32>, usize) {

		let Visible: Vec<u32> = (0..n).collect();
		let mut Sel = HashSet::new();
		let Cursor = select_between(&mut Sel, &Visible, From, To);
		let mut Out: Vec<u32> = Sel.into_iter().collect();
		Out.sort_unstable();
		(Out, Cursor)

	}

	#[test]
	fn shift_home_and_shift_end_take_the_anchor_to_the_start_or_the_end() {

		assert_eq!(selected(5, 0, 20), ((0..=5).collect(), 0), "the selection runs up to the current item, which keeps the keyboard");
		assert_eq!(selected(5, 19, 20), ((5..20).collect(), 19));
		assert_eq!(selected(0, 19, 20), ((0..20).collect(), 19), "everything, from the first item");

	}

	#[test]
	fn an_extending_move_with_nothing_selected_takes_the_whole_list_or_only_the_end_it_reaches() {

		assert_eq!(selected(0, 0, 20), ((0..=0).collect(), 0));
		assert_eq!(selected(19, 19, 20), ((19..=19).collect(), 19));
		assert_eq!(selected(0, 0, 1), ((0..=0).collect(), 0));
		assert_eq!(selected(0, 0, 0), (vec![], 0));

	}

	#[test]
	fn a_range_given_either_way_round_is_the_same_selection() {

		assert_eq!(extend_range(2, 6), extend_range(6, 2));
		assert_eq!(extend_range(2, 6).collect::<Vec<_>>(), vec![2, 3, 4, 5, 6]);
		assert_eq!(extend_range(3, 3).collect::<Vec<_>>(), vec![3]);

	}

	#[test]
	fn the_keyboard_place_follows_its_file_when_the_shown_order_changes() {

		assert_eq!(remapped_place(Some((2, Some(2))), &[2, 1, 0]), Some(0));
		assert_eq!(remapped_place(Some((0, Some(0))), &[2, 1, 0]), Some(2));
		assert_eq!(remapped_place(Some((2, Some(2))), &[0, 1]), Some(1));
		assert_eq!(remapped_place(Some((2, Some(2))), &[]), None);
		assert_eq!(remapped_place(None, &[0, 1]), None);

	}

	#[test]
	fn deleting_a_focused_file_keeps_the_pre_swap_row_instead_of_following_the_reused_entry_index() {

		let file = |Name| Entry::new(Name, fw_core::EntryKind::File, 1, 1, 0, 0);
		let OldEntries = vec![file("a.txt"), file("z.txt"), file("b.txt"), file("c.txt")];
		let Patch = patch_entries(&OldEntries, vec![("a.txt".into(), None)], None);
		let NewVisible = [1u32, 2, 0];
		assert_eq!(remapped_place(Some((0, Some(0))), &NewVisible), Some(2));
		assert_eq!(restored_place(Some("a.txt"), Some(0), &Patch.fresh, &NewVisible), Some(0));
		assert_eq!(restored_place(Some("removed.txt"), Some(3), &Patch.fresh, &NewVisible), Some(2));
		assert_eq!(restored_place(Some("z.txt"), Some(3), &Patch.fresh, &NewVisible), Some(2));
		assert_eq!(restored_place(Some("b.txt"), Some(1), &Patch.fresh, &NewVisible), Some(0));
		assert_eq!(restored_place(Some("a.txt"), Some(0), &Patch.fresh, &[]), None);
		assert_eq!(restored_place(None, None, &Patch.fresh, &NewVisible), None);

	}

	#[test]
	fn shift_page_down_and_shift_page_up_take_a_page_of_items() {

		use super::PAGE_STEP;
		assert_eq!(PAGE_STEP, 20);
		assert_eq!(selected(5, 5 + PAGE_STEP as usize, 100), ((5..=25).collect(), 25), "the anchor and a page down, 21 items");
		assert_eq!(selected(50, 50 - PAGE_STEP as usize, 100), ((30..=50).collect(), 30));
		assert_eq!(selected(95, 99, 100), ((95..100).collect(), 99));

	}
}

fn is_second_click(ClickCount: usize) -> bool {
	ClickCount >= 2 && ClickCount % 2 == 0
}

fn completes_double(first: Option<&FirstClick>, Load: u64, Name: Option<&str>) -> bool {
	first.is_some_and(|F| F.load == Load && F.name.as_deref() == Name)
}

fn insert_step(Cursor: Option<usize>, Len: usize) -> Option<(Option<usize>, usize)> {

	let last = Len.checked_sub(1)?;
	Some(match Cursor {
		None => (None, 0),
		Some(c) => {
			let Here = c.min(last);
			(Some(Here), (Here + 1).min(last))
		}
	})

}

fn look_delete_plan(Rows: &[(Option<PathBuf>, bool)], At: usize, Shown: &std::path::Path) -> Option<Option<PathBuf>> {

	let (path, Dir) = Rows.get(At)?;
	if *Dir || !path.as_deref().is_some_and(|P| crate::spring_load::same_path(P, Shown)) {
		return None;
	}
	let Files: Vec<bool> = Rows.iter().map(|(_, Dir)| !Dir).collect();
	Some(file_after_delete(&Files, At).and_then(|Vi| Rows[Vi].0.clone()))

}

fn row_of_path(path: &std::path::Path, Rows: impl IntoIterator<Item = Option<PathBuf>>) -> Option<usize> {
	Rows.into_iter().position(|P| P.is_some_and(|P| crate::spring_load::same_path(&P, path)))
}

fn file_after_delete(Files: &[bool], At: usize) -> Option<usize> {

	let Below = Files.iter().enumerate().skip(At + 1).find(|(_, F)| **F).map(|(I, _)| I);
	Below.or_else(|| Files.iter().enumerate().take(At.min(Files.len())).rev().find(|(_, F)| **F).map(|(I, _)| I))

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MoveSelection {
	Follow,
	Keep,
	Clear,
}

fn move_selection(Ctrl: bool, TcList: bool, Unmark: bool) -> MoveSelection {
	match (Ctrl, TcList, Unmark) {
		(true, ..) => MoveSelection::Keep,
		(false, false, _) => MoveSelection::Follow,
		(false, true, false) => MoveSelection::Keep,
		(false, true, true) => MoveSelection::Clear,
	}
}

fn space_target(Cursor: Option<usize>, Len: usize) -> Option<usize> {

	let last = Len.checked_sub(1)?;
	Some(Cursor.map_or(0, |c| c.min(last)))

}

fn toggle_mark(Selected: &mut HashSet<u32>, Ei: u32) {
	if !Selected.remove(&Ei) {
		Selected.insert(Ei);
	}
}

fn toggle_all(Visible: &[u32], Selected: &mut HashSet<u32>) {
	if !Visible.is_empty() && Visible.iter().all(|Ei| Selected.contains(Ei)) {
		Selected.clear();
	} else {
		*Selected = Visible.iter().copied().collect();
	}
}

fn cursor_outline(IsCursor: bool, Marked: bool, Marks: usize, Walking: bool, Tc: bool) -> bool {
	IsCursor && ((Marked && Marks > 1) || (Walking && (!Marked || Tc)))
}

#[cfg(test)]
mod tc_marks_tests {
	use super::{cursor_outline, space_target, toggle_all, toggle_mark};
	use std::collections::HashSet;

	#[test]
	fn star_marks_all_then_all_off() {

		let Visible = [3u32, 5, 8];
		let mut S: HashSet<u32> = HashSet::new();
		toggle_all(&Visible, &mut S);
		assert_eq!(S.len(), 3, "nothing marked: all");
		toggle_all(&Visible, &mut S);
		assert!(S.is_empty(), "all marked: none");
		S.insert(5);
		toggle_all(&Visible, &mut S);
		assert_eq!(S.len(), 3, "some marked: all");
		let mut S: HashSet<u32> = [3, 5, 8, 99].into_iter().collect();
		toggle_all(&Visible, &mut S);
		assert!(S.is_empty());
		let mut S: HashSet<u32> = HashSet::new();
		toggle_all(&[], &mut S);
		assert!(S.is_empty(), "an empty list stays empty");

	}

	#[test]
	fn space_toggles_only_the_item_under_the_cursor() {

		let mut S: HashSet<u32> = [1, 2].into_iter().collect();
		toggle_mark(&mut S, 2);
		assert_eq!(S, [1].into_iter().collect(), "the one is unmarked, the other stays");
		toggle_mark(&mut S, 4);
		assert_eq!(S.len(), 2);
		assert_eq!(space_target(Some(2), 5), Some(2));
		assert_eq!(space_target(None, 5), Some(0), "nothing under the keyboard: the first");
		assert_eq!(space_target(Some(9), 3), Some(2));
		assert_eq!(space_target(None, 0), None);

	}

	#[test]
	fn the_cursor_has_an_outline_on_a_marked_row_only_in_total_commanders_keys() {

		assert!(cursor_outline(true, true, 1, true, true), "TC: the cursor on the one marked item");
		assert!(!cursor_outline(true, true, 1, true, false), "upstream: one item selected, no outline");
		assert!(cursor_outline(true, true, 3, false, false), "several marked: as always");
		assert!(cursor_outline(true, false, 2, true, false), "a walk onto an unmarked item");
		assert!(!cursor_outline(false, true, 3, true, true), "not the cursor's row");

	}
}

#[cfg(test)]
mod look_delete_tests {
	use super::{file_after_delete, look_delete_plan, row_of_path};
	use std::path::PathBuf;

	#[test]
	fn after_a_delete_from_the_preview_the_next_file_shows() {

		let Files = [false, true, true, false, true];
		assert_eq!(file_after_delete(&Files, 1), Some(2), "the next file");
		assert_eq!(file_after_delete(&Files, 2), Some(4), "a folder between is passed over");
		assert_eq!(file_after_delete(&Files, 4), Some(2), "the last file: the one before it");
		assert_eq!(file_after_delete(&[false, true, false], 1), None, "no other file: the preview closes");
		assert_eq!(file_after_delete(&[true], 0), None);
		assert_eq!(file_after_delete(&[], 0), None);

	}

	#[test]
	fn same_named_files_in_search_results_are_told_apart_by_their_path() {

		let A1 = PathBuf::from(r"C:\one\a.jpg");
		let A2 = PathBuf::from(r"C:\two\a.jpg");
		let B = PathBuf::from(r"C:\two\b.jpg");
		let Rows = vec![(Some(A1.clone()), false), (Some(A2.clone()), false), (Some(B.clone()), false)];
		assert_eq!(look_delete_plan(&Rows, 1, &A2), Some(Some(B.clone())));
		assert_eq!(look_delete_plan(&Rows, 0, &A2), None);
		#[cfg(windows)]
		assert_eq!(look_delete_plan(&Rows, 1, std::path::Path::new("c:/TWO/A.jpg")), Some(Some(B.clone())));
		assert_eq!(look_delete_plan(&Rows, 2, &B), Some(Some(A2.clone())));
		assert_eq!(row_of_path(&A2, Rows.iter().map(|r| r.0.clone())), Some(1));
		assert_eq!(row_of_path(&A1, Rows.iter().map(|r| r.0.clone())), Some(0));
		assert_eq!(row_of_path(std::path::Path::new(r"C:\three\a.jpg"), Rows.iter().map(|r| r.0.clone())), None);
		assert_eq!(look_delete_plan(&[(Some(A1.clone()), true)], 0, &A1), None);

	}
}

#[cfg(test)]
mod move_selection_tests {
	use super::{MoveSelection, insert_step, move_selection};

	#[test]
	fn a_plain_move_takes_the_marks_off_only_with_the_setting() {

		assert_eq!(move_selection(false, false, false), MoveSelection::Follow, "upstream keys: the selection follows the cursor");
		assert_eq!(move_selection(false, false, true), MoveSelection::Follow, "the setting alone changes nothing without the keys");
		assert_eq!(move_selection(false, true, false), MoveSelection::Keep, "Total Commander: the marks stay");
		assert_eq!(move_selection(false, true, true), MoveSelection::Clear, "Total Commander with the setting: the marks go");

	}

	#[test]
	fn ctrl_moves_the_cursor_and_keeps_the_marks() {

		for (Tc, Unmark) in [(false, false), (true, false), (true, true), (false, true)] {
			assert_eq!(move_selection(true, Tc, Unmark), MoveSelection::Keep);
		}
		assert_eq!(insert_step(Some(1), 4), Some((Some(1), 2)));

	}
}

#[cfg(test)]
mod insert_key_tests {
	use super::insert_step;

	#[test]
	fn insert_marks_the_item_under_the_cursor_and_steps_on() {

		assert_eq!(insert_step(Some(2), 5), Some((Some(2), 3)));
		assert_eq!(insert_step(Some(4), 5), Some((Some(4), 4)), "the last item keeps the cursor");
		assert_eq!(insert_step(None, 5), Some((None, 0)), "nothing under the keyboard yet: it comes onto the first item, unmarked");
		assert_eq!(insert_step(Some(9), 3), Some((Some(2), 2)));
		assert_eq!(insert_step(Some(0), 1), Some((Some(0), 0)));
		assert_eq!(insert_step(None, 0), None, "an empty list has nothing to mark");

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CtrlDouble {
	NewTab,
	OpenEntry,
	Ordinary,
}

fn ctrl_double_action(Enabled: bool, Control: bool, Double: bool, Picking: bool, Folderish: bool) -> CtrlDouble {
	if !(Enabled && Control && Double && !Picking) {
		CtrlDouble::Ordinary
	} else if Folderish {
		CtrlDouble::NewTab
	} else {
		CtrlDouble::OpenEntry
	}
}

#[cfg(test)]
mod marquee_tests {
	use super::{can_marquee, marquee_reach, marquee_scroll_speed};

	#[test]
	fn an_empty_or_failed_listing_has_no_selection_box() {

		assert!(!can_marquee(false, 0));
		assert!(!can_marquee(true, 0));
		assert!(!can_marquee(true, 3));
		assert!(can_marquee(false, 1));

	}

	const AREA: (f32, f32, f32, f32) = (240., 130., 1000., 650.);

	#[test]
	fn inside_the_list_the_box_reaches_the_pointer_and_nothing_scrolls() {

		assert_eq!(marquee_reach((500., 300.), AREA), ((500., 300.), 0.));
		assert_eq!(marquee_scroll_speed(0.), 0.);

	}

	#[test]
	fn beside_the_list_the_box_stops_at_its_edge() {

		assert_eq!(marquee_reach((40., 300.), AREA), ((240., 300.), 0.));
		assert_eq!(marquee_reach((1900., 300.), AREA), ((1000., 300.), 0.));

	}

	#[test]
	fn above_and_below_the_list_it_stops_at_the_edge_and_the_list_scrolls_that_way() {

		let (At, Over) = marquee_reach((500., 100.), AREA);
		assert_eq!((At, Over), ((500., 130.), -30.));
		assert!(marquee_scroll_speed(Over) < 0., "up");
		let (At, Over) = marquee_reach((-20., 900.), AREA);
		assert_eq!((At, Over), ((240., 650.), 250.));
		assert!(marquee_scroll_speed(Over) > 0., "down");
		assert!(marquee_scroll_speed(200.) > marquee_scroll_speed(30.));
		assert_eq!(marquee_scroll_speed(1.), 240.);
		assert_eq!(marquee_scroll_speed(-5000.), -3000.);

	}
}

#[cfg(test)]
mod column_tests {
	use std::path::{Path, PathBuf};

	use super::{ColumnsStart, column_ancestors};

	#[test]
	fn divider_width_is_bounded() {

		use super::{folder_width, px};
		assert_eq!(folder_width(px(-100.)), px(140.));
		assert_eq!(folder_width(px(412.)), px(412.));
		assert_eq!(folder_width(px(4000.)), px(1200.));

	}

	fn dirs(Cur: &str, Root: Option<&str>) -> Vec<PathBuf> {
		column_ancestors(Path::new(Cur), Root.map(Path::new))
	}

	fn paths(Names: &[&str]) -> Vec<PathBuf> {
		Names.iter().map(PathBuf::from).collect()
	}

	#[test]
	fn refresh_discards_a_side_column_read_from_before_an_external_rename() {

		let Dir = std::env::temp_dir().join(format!("fw-column-{}-{}", std::process::id(),
			std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
		let Old = Dir.join("培训");
		let New = Dir.join("公众号推文");
		let Child = "20261209 思考深度和上下文怎么选";
		let Names = |path: &Path| {
			let mut Names = Vec::new();
			fw_win::list_dir(path, 4096, &|| false, &mut |Batch| {
				Names.extend(Batch.into_iter().map(|E| E.name.to_string()));
			}).unwrap();
			Names
		};
		std::fs::create_dir(&Dir).unwrap();
		std::fs::create_dir(&Old).unwrap();
		let mut Reads = super::ColumnReads::default();
		let Before = Reads.start(&Dir).unwrap();
		let Stale = Names(&Dir);
		std::fs::rename(&Old, &New).unwrap();
		std::fs::create_dir(New.join(Child)).unwrap();

		Reads.invalidate();
		let After = Reads.start(&Dir).unwrap();
		assert_eq!(Stale, ["培训"]);
		assert!(!Reads.finish(&Dir, Before));
		assert!(Reads.start(&Dir).is_none(), "the new read is still pending");
		assert!(Reads.finish(&Dir, After));
		assert_eq!(Names(&Dir), ["公众号推文"]);
		assert_eq!(Names(&New), [Child]);
		std::fs::remove_dir(New.join(Child)).unwrap();
		std::fs::remove_dir(New).unwrap();
		std::fs::remove_dir(Dir).unwrap();

	}

	#[test]
	fn column_reads_forget_only_the_updated_folder() {

		let mut Reads = super::ColumnReads::default();
		let A = PathBuf::from("a");
		let B = PathBuf::from("b");
		let StaleA = Reads.start(&A).unwrap();
		let KeepB = Reads.start(&B).unwrap();

		Reads.forget(&A);
		assert!(!Reads.finish(&A, StaleA));
		let FreshA = Reads.start(&A).unwrap();
		assert!(Reads.finish(&B, KeepB));
		assert!(Reads.finish(&A, FreshA));

	}

	#[test]
	fn two_folders_above_the_lists_own_where_no_column_stands_yet() {

		assert_eq!(dirs("C:/a/b/c/d", None), paths(&["C:/a/b", "C:/a/b/c"]));
		assert_eq!(dirs("C:/a", None), paths(&["C:/"]));
		assert_eq!(dirs("C:/", None), paths(&[]));
		assert_eq!(dirs("C:/a/b/c/d", Some("D:/x")), paths(&["C:/a/b", "C:/a/b/c"]), "another place");

	}

	#[test]
	fn the_leftmost_column_stays_while_the_list_is_in_it_or_under_it() {

		assert_eq!(dirs("C:/a/b", Some("C:/a/b")), paths(&[]));
		assert_eq!(dirs("C:/a/b/c", Some("C:/a/b")), paths(&["C:/a/b"]));
		assert_eq!(dirs("C:/a/b/c/d/e", Some("C:/a/b")), paths(&["C:/a/b", "C:/a/b/c", "C:/a/b/c/d"]));
		assert_eq!(dirs("C:/a", Some("C:/a/b")), paths(&["C:/"]));

	}

	#[test]
	fn far_under_the_leftmost_column_the_columns_start_again() {

		assert_eq!(dirs("C:/1/2/3/4/5/6", Some("C:/")).len(), 6);
		assert_eq!(dirs("C:/1/2/3/4/5/6/7", Some("C:/")), paths(&["C:/1/2/3/4/5", "C:/1/2/3/4/5/6"]));

	}

	fn at_folder(Start: &mut ColumnsStart, Cur: &str) -> Vec<PathBuf> {
		Start.ancestors(Path::new(Cur), true)
	}

	#[test]
	fn the_columns_can_start_at_the_opened_folder() {

		let mut S = ColumnsStart::default();
		assert_eq!(at_folder(&mut S, "C:/u/me/Downloads"), paths(&[]), "no parents before it");
		assert_eq!(at_folder(&mut S, "C:/u/me/Downloads/a"), paths(&["C:/u/me/Downloads"]));
		assert_eq!(at_folder(&mut S, "C:/u/me/Downloads/a/b"), paths(&["C:/u/me/Downloads", "C:/u/me/Downloads/a"]));
		assert_eq!(at_folder(&mut S, "C:/u/me/Downloads"), paths(&[]));
		assert_eq!(at_folder(&mut S, "C:/u/me"), paths(&[]));

	}

	#[test]
	fn a_folder_opened_from_outside_is_the_first_column_also_under_the_one_that_was() {

		let mut S = ColumnsStart::default();
		at_folder(&mut S, "C:/");
		S.opened();
		assert_eq!(at_folder(&mut S, "C:/u/me/Downloads"), paths(&[]));

	}

	#[test]
	fn back_and_forward_show_a_folder_with_the_columns_it_had() {

		let mut S = ColumnsStart::default();
		at_folder(&mut S, "C:/u/me/Downloads");
		at_folder(&mut S, "C:/u/me/Downloads/a");
		S.opened();
		at_folder(&mut S, "C:/u/me/Documents");
		S.went_back_to(Some(Path::new("C:/u/me/Downloads/a")));
		assert_eq!(at_folder(&mut S, "C:/u/me/Downloads/a"), paths(&["C:/u/me/Downloads"]));
		S.went_back_to(None);
		assert_eq!(at_folder(&mut S, "C:/u/me/Downloads/a"), paths(&[]));

	}

	#[test]
	fn far_under_the_opened_folder_the_nearest_columns_stay() {

		let mut S = ColumnsStart::default();
		let mut Shown = Vec::new();
		for Cur in ["C:/1", "C:/1/2", "C:/1/2/3", "C:/1/2/3/4", "C:/1/2/3/4/5", "C:/1/2/3/4/5/6", "C:/1/2/3/4/5/6/7", "C:/1/2/3/4/5/6/7/8"] {
			Shown = at_folder(&mut S, Cur);
		}
		assert_eq!((Shown.len(), Shown.first()), (6, Some(&PathBuf::from("C:/1/2"))));

	}

	#[test]
	fn switching_the_setting_starts_the_columns_again_and_off_is_as_it_was() {

		let mut S = ColumnsStart::default();
		let Downloads = Path::new("C:/u/me/Downloads");
		assert_eq!(S.ancestors(Downloads, false), paths(&["C:/u", "C:/u/me"]));
		assert_eq!(S.ancestors(Downloads, true), paths(&[]), "switched on");
		assert_eq!(S.ancestors(Downloads, false), paths(&["C:/u", "C:/u/me"]), "switched off");
		S.ancestors(Path::new("C:/"), false);
		S.opened();
		assert_eq!(S.ancestors(Downloads, false), paths(&["C:/", "C:/u", "C:/u/me"]));

	}
}

#[cfg(test)]
mod double_click_tests {
	use super::{CtrlDouble, FirstClick, completes_double, ctrl_double_action, is_second_click};

	#[test]
	fn quick_clicks_pair_up_as_windows_counts_them() {
		assert_eq!((1..=6).map(is_second_click).collect::<Vec<_>>(), [false, true, false, true, false, true]);
	}

	fn first(Load: u64, Name: Option<&str>) -> FirstClick {
		FirstClick { load: Load, name: Name.map(Into::into) }
	}

	#[test]
	fn a_double_click_is_two_clicks_on_the_same_thing_in_the_same_listing() {

		let OnMsi = first(7, Some("MSI"));
		assert!(completes_double(Some(&OnMsi), 7, Some("MSI")));
		assert!(!completes_double(Some(&OnMsi), 8, Some("MSI")));
		assert!(!completes_double(None, 8, Some("MSI")), "no first click here at all");
		assert!(!completes_double(Some(&OnMsi), 7, Some("Program Files")));
		let OnEmpty = first(7, None);
		assert!(completes_double(Some(&OnEmpty), 7, None));
		assert!(!completes_double(Some(&OnEmpty), 8, None), "the folder was just opened: it is not left again");
		assert!(!completes_double(Some(&OnMsi), 7, None) && !completes_double(Some(&OnEmpty), 7, Some("MSI")), "a row and the empty area are not the same thing");

	}

	#[test]
	fn ctrl_double_on_a_folder_opens_a_new_tab_discussion_3256() {
		assert_eq!(ctrl_double_action(true, true, true, false, true), CtrlDouble::NewTab, "discussion 3256: Ctrl+double-click on a folder opens a new tab");
	}

	#[test]
	fn ctrl_double_on_a_file_falls_through_to_the_ordinary_open_discussion_3256() {
		assert_eq!(ctrl_double_action(true, true, true, false, false), CtrlDouble::OpenEntry, "discussion 3256: Ctrl+double-click on a file is the ordinary open");
	}

	#[test]
	fn ctrl_double_in_a_picker_is_not_intercepted_discussion_3256() {

		assert_eq!(ctrl_double_action(true, true, true, true, true), CtrlDouble::Ordinary, "discussion 3256: an Open/Save picker keeps its ordinary behaviour");
		assert_eq!(ctrl_double_action(true, true, true, true, false), CtrlDouble::Ordinary, "discussion 3256: an Open/Save picker keeps its ordinary behaviour");

	}

	#[test]
	fn without_ctrl_there_is_no_ctrl_double_gesture_discussion_3256() {

		assert_eq!(ctrl_double_action(true, false, true, false, true), CtrlDouble::Ordinary, "discussion 3256: a plain double-click is not a Ctrl gesture");
		assert_eq!(ctrl_double_action(true, false, true, false, false), CtrlDouble::Ordinary, "discussion 3256: a plain double-click is not a Ctrl gesture");

	}

	#[test]
	fn ctrl_double_needs_the_second_click_a_single_ctrl_click_only_picks_discussion_3256() {

		assert_eq!(ctrl_double_action(true, true, false, false, true), CtrlDouble::Ordinary, "discussion 3256: Ctrl alone only picks items, as in Explorer");
		assert_eq!(ctrl_double_action(true, true, false, false, false), CtrlDouble::Ordinary, "discussion 3256: Ctrl alone only picks items, as in Explorer");

	}

	#[test]
	fn ctrl_double_turned_off_in_settings_is_no_gesture_discussion_3256() {

		assert_eq!(ctrl_double_action(false, true, true, false, true), CtrlDouble::Ordinary, "discussion 3256: with the gesture off, Ctrl+double-click on a folder only picks, as in Explorer");
		assert_eq!(ctrl_double_action(false, true, true, false, false), CtrlDouble::Ordinary, "discussion 3256: with the gesture off, Ctrl+double-click on a file is not intercepted either");

	}
}

#[cfg(test)]
mod known_kind_tests {
	use super::{KnownKind, known_kind};
	use fw_win::known::KnownFolder;

	#[test]
	fn pictures_and_downloads_are_recognised() {

		let (Some(Pics), Some(Dl)) = (KnownFolder::Pictures.path(), KnownFolder::Downloads.path()) else { return };
		assert_eq!(known_kind(&Pics), Some(KnownKind::Pictures));
		assert_eq!(known_kind(&Pics.join("Screenshots")), Some(KnownKind::Pictures));
		assert_eq!(known_kind(&Dl), Some(KnownKind::Downloads));
		assert_eq!(known_kind(&Dl.join("project")), None);
		let Sibling = std::path::PathBuf::from(format!("{} old", Pics.display()));
		assert_eq!(known_kind(&Sibling), None);

	}
}

fn tagged_hit(
	path: &Path,
	Kind: fw_core::EntryKind,
	Size: u64,
	ModifiedMs: i64,
	CreatedMs: i64,
	Attrs: u32,
) -> (Entry, Arc<Path>) {

	use std::path::{Component, Prefix};

	let Name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
	let Parent = path.parent();
	let mut entry = Entry::new(&Name, Kind, Size, ModifiedMs, CreatedMs, Attrs);
	if Parent.is_none()
		&& Name.is_empty()
		&& let Some(Component::Prefix(prefix)) = path.components().next()
		&& let Prefix::UNC(_, Share) | Prefix::VerbatimUNC(_, Share) = prefix.kind()
		&& !Share.is_empty()
	{
		entry.label = Some(Arc::from(Share.to_string_lossy().as_ref()));
	}
	(entry, Parent.unwrap_or(path).into())

}

#[cfg(test)]
mod tagged_hit_tests {
	use super::{Path, tagged_hit};
	use fw_core::EntryKind;

	#[test]
	fn unc_share_roots_show_the_share_without_adding_a_path_component() {
		for path in [
			r"\\server\share",
			r"\\server\share\",
			r"\\?\UNC\server\share",
			r"\\?\UNC\server\share\",
		] {
			let path = Path::new(path);
			let (entry, Parent) = tagged_hit(path, EntryKind::Dir, 0, 0, 0, 0);
			assert_eq!(entry.shown(), "share", "{path:?}");
			assert!(entry.name.is_empty(), "{path:?}");
			assert_eq!(Parent.as_os_str(), path.as_os_str());
		}
	}

	#[test]
	fn tagged_items_with_a_filename_keep_it() {
		for (path, Name) in [(r"\\server\share\reports", "reports"), (r"D:\reports", "reports")] {
			let path = Path::new(path);
			let (entry, Parent) = tagged_hit(path, EntryKind::Dir, 0, 0, 0, 0);
			assert_eq!(entry.shown(), Name);
			assert!(entry.label.is_none());
			assert_eq!(Parent.join(&*entry.name), path);
		}
	}
}

fn send_index_hits(Paths: &[PathBuf], Tx: &mpsc::UnboundedSender<Msg>, Cancel: &AtomicBool) -> usize {

	#[cfg(windows)]
	use std::os::windows::fs::MetadataExt;
	let Ms = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |D| D.as_millis() as i64);
	let row = |P: &PathBuf| -> Option<(Entry, Arc<std::path::Path>)> {
		let Lmeta = std::fs::symlink_metadata(P).ok()?;
		let IsLink = Lmeta.file_type().is_symlink();
		#[cfg(not(windows))]
		let M = if IsLink { std::fs::metadata(P).unwrap_or(Lmeta) } else { Lmeta };
		#[cfg(windows)]
		let M = Lmeta;
		let Kind = if M.is_dir() { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File };
		let Name = P.file_name()?.to_string_lossy().into_owned();
		let Parent: Arc<std::path::Path> = P.parent().unwrap_or(P).into();
		#[cfg(windows)]
		let Attrs = M.file_attributes();
		#[cfg(not(windows))]
		let Attrs = {
			let mut A = 0u32;
			if M.is_dir() { A |= fw_core::entry::attrs::DIRECTORY; }
			if IsLink { A |= fw_core::entry::attrs::REPARSE_POINT; }
			A
		};
		let mut entry = Entry::new(&Name, Kind, if M.is_dir() { 0 } else { M.len() }, Ms(M.modified()), Ms(M.created()), Attrs);
		entry.link = IsLink;
		Some((entry, Parent))
	};
	let mut Sent = 0usize;
	for Batch in Paths.chunks(2000) {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		let Per = Batch.len().div_ceil(8).max(1);
		let Parts: Vec<Vec<(Entry, Arc<std::path::Path>)>> = std::thread::scope(|S| {
			let Handles: Vec<_> = Batch.chunks(Per).map(|c| S.spawn(move || c.iter().filter_map(row).collect::<Vec<_>>())).collect();
			Handles.into_iter().map(|H| H.join().unwrap_or_default()).collect()
		});
		let (Es, Ps): (Vec<Entry>, Vec<Arc<std::path::Path>>) = Parts.into_iter().flatten().unzip();
		Sent += Es.len();
		let _ = Tx.unbounded_send(Msg::Hits(Es, Ps));
	}
	Sent

}

#[cfg(test)]
mod rename_name_tests {
	use super::{ExtDisplay, row_name, shown_name, shown_new_name};
	use fw_core::{Entry, EntryKind};
	use std::sync::Arc;

	fn file(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::File, 0, 0, 0, 0)
	}

	fn dir(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::Dir, 0, 0, 0, 0)
	}

	#[test]
	fn the_new_name_of_a_rename_is_shown_as_an_entry_of_that_name_would_be() {

		let All = ExtDisplay { show: true, hide_shortcuts: false };
		let none = ExtDisplay { show: false, hide_shortcuts: false };
		let NoLinks = ExtDisplay { show: true, hide_shortcuts: true };

		assert_eq!(shown_new_name("report.pdf", false, All), "report.pdf");
		assert_eq!(shown_new_name("report.pdf", false, none), "report");
		assert_eq!(shown_new_name("archive.tar.gz", false, none), "archive.tar");
		assert_eq!(shown_new_name(".gitignore", false, none), ".gitignore");
		assert_eq!(shown_new_name("folder.v2", true, none), "folder.v2");
		assert_eq!(shown_new_name("noext", false, none), "noext");
		assert_eq!(shown_new_name("ends.", false, none), "ends.");

		assert_eq!(shown_new_name("4-Media.lnk", false, All), "4-Media.lnk");
		assert_eq!(shown_new_name("4-Media.lnk", false, NoLinks), "4-Media");
		assert_eq!(shown_new_name("Site.URL", false, NoLinks), "Site");
		assert_eq!(shown_new_name("Tool.appref-ms", false, NoLinks), "Tool");
		assert_eq!(shown_new_name("My.App.lnk", false, NoLinks), "My.App");
		assert_eq!(shown_new_name("report.pdf", false, NoLinks), "report.pdf");
		assert_eq!(shown_new_name("folder.lnk", true, NoLinks), "folder.lnk");
		assert_eq!(shown_new_name(".lnk", false, NoLinks), ".lnk");

	}

	#[test]
	fn shortcut_extensions_hide_only_when_opted_in() {

		let All = ExtDisplay { show: true, hide_shortcuts: false };
		let NoLinks = ExtDisplay { show: true, hide_shortcuts: true };
		let none = ExtDisplay { show: false, hide_shortcuts: true };

		assert_eq!(shown_name(&file("4-Media.lnk"), All), "4-Media.lnk");
		assert_eq!(shown_name(&file("4-Media.lnk"), NoLinks), "4-Media");
		assert_eq!(shown_name(&file("Site.URL"), NoLinks), "Site");
		assert_eq!(shown_name(&file("Old.pif"), NoLinks), "Old");
		assert_eq!(shown_name(&file("Tool.appref-ms"), NoLinks), "Tool");
		assert_eq!(shown_name(&file("report.pdf"), NoLinks), "report.pdf");
		assert_eq!(shown_name(&dir("dir.lnk"), NoLinks), "dir.lnk");
		assert_eq!(shown_name(&file(".lnk"), NoLinks), ".lnk");
		assert_eq!(shown_name(&file("report.pdf"), none), "report");
		assert_eq!(shown_name(&file("4-Media.lnk"), none), "4-Media");

		let renamed: (Arc<str>, Arc<str>) = ("4-Media.lnk".into(), "5-Media.lnk".into());
		assert_eq!(row_name(&file("4-Media.lnk"), NoLinks, Some(&renamed)), "5-Media");

	}
}

fn overlay_box(Size: Pixels) -> Pixels {
	Size.min(px(48.))
}

fn photo_wash(Selection: Hsla) -> Hsla {
	Hsla { a: Selection.a.min(0.45), ..Selection }
}

fn faded(icon: AnyElement, Dim: bool, Size: Pixels) -> AnyElement {

	if !Dim {
		return icon;
	}
	div().flex().flex_shrink_0().size(Size).items_center().justify_center().overflow_hidden().opacity(0.5).child(icon).into_any_element()

}

fn download_marked(icon: AnyElement, Frac: Option<f32>) -> AnyElement {

	let Some(F) = Frac else { return icon };
	div()
		.relative()
		.flex_shrink_0()
		.child(icon)
		.child(
			div()
				.absolute()
				.left_0()
				.right_0()
				.bottom(px(-3.))
				.h(px(2.))
				.rounded_full()
				.bg(gpui::rgba(0x8080_8055))
				.child(div().h_full().rounded_full().bg(crate::downloads_view::ember()).w(relative(F.clamp(0.02, 1.)))),
		)
		.into_any_element()

}

fn link_marked(icon: AnyElement, Size: Pixels, Link: bool, Overlay: Option<Arc<gpui::RenderImage>>) -> AnyElement {

	if !Link && Overlay.is_none() {
		return icon;
	}
	let S = (Size * 0.3).max(px(8.)).min(px(22.));
	div()
		.relative()
		.flex_shrink_0()
		.size(Size)
		.flex()
		.items_center()
		.justify_center()
		.child(icon)
		.when_some(Overlay, |D, Im| D.child(img(Im).absolute().left_0().bottom_0().size(overlay_box(Size))))
		.when(Link && !crate::settings::shortcut_arrows_hidden(), |D| D.child(
			div()
				.absolute()
				.left(px(-1.))
				.bottom(px(-1.))
				.size(S)
				.rounded(px(2.))
				.bg(gpui::rgb(0xFFFFFF))
				.border_1()
				.border_color(gpui::rgba(0x0000_0040))
				.flex()
				.items_center()
				.justify_center()
				.child(Icon::new(L::ArrowUpRight).size(S * 0.85).text_color(gpui::rgb(0x1A73E8))),
		))
		.into_any_element()

}

impl FolderView {
	pub(crate) fn select_all_items(&mut self, Cx: &mut Context<Self>) {

		self.selected = self.visible.iter().copied().collect();
		self.bump_selection();
		self.focus_walk = false;
		Cx.notify();

	}

	pub(crate) fn select_no_items(&mut self, Cx: &mut Context<Self>) {

		self.selected.clear();
		self.bump_selection();
		self.focus_walk = false;
		Cx.notify();

	}

	pub(crate) fn select_same_type(&mut self, Cx: &mut Context<Self>) {

		let Key = |E: &fw_core::entry::Entry| same_type_key(&E.name, E.is_dir());
		let Kinds: HashSet<Option<String>> = self.selected.iter().filter_map(|&I| self.entries.get(I as usize)).map(Key).collect();
		if Kinds.is_empty() {
			return;
		}
		self.selected = self.visible.iter().copied().filter(|&I| self.entries.get(I as usize).is_some_and(|E| Kinds.contains(&Key(E)))).collect();
		self.bump_selection();
		self.focus_walk = false;
		Cx.notify();

	}

	pub(crate) fn invert_selected_items(&mut self, Cx: &mut Context<Self>) {

		let Next: HashSet<u32> = self.visible.iter().copied().filter(|I| !self.selected.contains(I)).collect();
		self.selected = Next;
		self.bump_selection();
		self.focus_walk = false;
		Cx.notify();

	}
}

fn same_type_key(Name: &str, IsDir: bool) -> Option<String> {

	if IsDir {
		return None;
	}
	Some(std::path::Path::new(Name).extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default())

}

#[cfg(test)]
mod same_type_tests {
	use super::same_type_key;

	#[test]
	fn the_same_type_is_the_extension_in_any_case_and_folders_are_one_kind() {

		assert_eq!(same_type_key("a.JPG", false), same_type_key("b.jpg", false));
		assert_ne!(same_type_key("a.jpg", false), same_type_key("a.jpeg", false));
		assert_eq!(same_type_key("Makefile", false), Some(String::new()));
		assert_eq!(same_type_key("photos.2024", true), None, "a folder's dot is no extension");
		assert_eq!(same_type_key("archive.tar.gz", false), Some("gz".into()));

	}
}

fn file_drop_target(row: Stateful<Div>, Target: PathBuf, IsDir: bool, P: &Palette, Spring: Option<WeakEntity<FolderView>>) -> Stateful<Div> {

	let Program = !IsDir && crate::program_launch::accepts_program(&Target);
	if !IsDir && !Program && !crate::program_launch::takes_drops(&Target) {
		return row;
	}
	let (Color, Border) = (P.selection, P.accent);
	let HoverTarget = Target.clone();
	let slot = Spring.as_ref().map(|V| crate::spring_load::Slot::List(V.entity_id()));
	row.drag_over::<ExternalPaths>(move |S, Paths, _, Cx| {
		if valid_item_drop(Paths.paths(), &HoverTarget, IsDir) {
			let Bg = match slot {
				Some(slot) => crate::spring_load::cue(slot, &HoverTarget, Color, Border, Cx),
				None => Color,
			};
			S.bg(Bg).border_1().border_color(Border)
		} else if IsDir && let Some(slot) = slot && let Some(Bg) = crate::spring_load::active_cue(slot, &HoverTarget, Border, Cx) {
			S.bg(Bg).border_1().border_color(Border)
		} else {
			S
		}
	})
	.on_drag_move::<ExternalPaths>({
		let Target = Target.clone();
		move |Ev, Window, Cx| {
			let Inside = Ev.bounds.contains(&Ev.event.position);
			if IsDir && let Some(View) = &Spring {
				let Open = {
					let (View, Dir) = (View.clone(), Target.clone());
					move |_: &mut Window, Cx: &mut App| {
						let _ = View.update(Cx, |V, Cx| V.navigate(Location::Path(Dir.clone()), Cx));
					}
				};
				crate::spring_load::hover(crate::spring_load::Slot::List(View.entity_id()), &Target, Ev, Inside, Window, Cx, &Open);
			}
			if !Inside {
				return;
			}
			if IsDir {
				show_drop_effect(Ev.drag(Cx).paths(), &Target);
			} else {
				gpui_platform_windows::dnd_hint::set(gpui_platform_windows::dnd_hint::COPY);
			}
			if let Some(View) = &Spring {
				let Paths = Ev.drag(Cx).paths();
				if valid_item_drop(Paths, &Target, IsDir)
					|| (IsDir && crate::spring_load::can_open(Paths, &Target))
				{
					let _ = View.update(Cx, |V, _| V.ring.note_target(Instant::now()));
				}
			}
		}
	})
	.on_drop(move |Paths: &ExternalPaths, Window, Cx| {
		if !valid_item_drop(Paths.paths(), &Target, IsDir) {
			return;
		}
		if IsDir {
			crate::workspace::drop_files(Paths, Target.clone(), Cx);
		} else if crate::archive_view::dropped_from_inside(Paths.paths()) {
			let (Target, Window) = (Target.clone(), Window.window_handle());
			crate::archive_view::extract_dropped(Cx, Paths.paths().to_vec(), move |Real, Cx| {
				let _ = Window.update(Cx, |_, Window, Cx| {
					if Program { crate::ops::drop_on_program(Target, Real, Window, Cx) } else { crate::ops::drop_on_handler(Target, Real, Window, Cx) }
				});
			});
		} else if Program {
			crate::ops::drop_on_program(Target.clone(), Paths.paths().to_vec(), Window, Cx);
		} else {
			crate::ops::drop_on_handler(Target.clone(), Paths.paths().to_vec(), Window, Cx);
		}
	})

}

fn drop_and_select(View: WeakEntity<FolderView>, Paths: &ExternalPaths, Dir: PathBuf, Cx: &mut App) {

	let Here = Dir.clone();
	crate::workspace::drop_files_then(Paths, Dir, Cx, move |Arrived, Cx| {
		let Names: Vec<String> = Arrived.iter().filter_map(|P| P.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
		let _ = View.update(Cx, |V, Cx| {
			if V.current_dir().as_deref() == Some(Here.as_path()) {
				V.select_when_listed(Names, Cx);
			}
		});
	});

}

fn valid_item_drop(Sources: &[PathBuf], Target: &std::path::Path, IsDir: bool) -> bool {
	!Sources.is_empty() && if IsDir {
		!fw_win::dnd::is_invalid_drop(Sources, Target)
	} else {
		!Sources.iter().any(|P| P.as_os_str().eq_ignore_ascii_case(Target.as_os_str()))
	}
}

fn parent_row_holds_keyboard(PutThere: bool, NoCursor: bool, NoMarks: bool, TcKeys: bool, NotRenaming: bool) -> bool {
	PutThere && NoCursor && (NoMarks || TcKeys) && NotRenaming
}

fn shows_parent_row(On: bool, Loc: &Location) -> bool {
	On && matches!(Loc, Location::Path(_)) && Loc.parent().is_some()
}

#[cfg(test)]
mod parent_row_tests {
	use super::{parent_row_holds_keyboard, shows_parent_row};
	use fw_core::Location;
	use std::path::PathBuf;

	#[test]
	fn the_parent_row_is_shown_only_in_a_folder_with_somewhere_to_go_up_to() {

		let folder = Location::Path(PathBuf::from(r"C:\Users\me\Documents"));
		assert!(shows_parent_row(true, &folder));
		assert!(!shows_parent_row(false, &folder), "off by default: the setting decides");
		assert!(shows_parent_row(true, &Location::Path(PathBuf::from(r"C:\"))));
		assert!(!shows_parent_row(true, &Location::Home));
		assert!(!shows_parent_row(true, &Location::RecycleBin));
		let search = Location::Search { root: PathBuf::from(r"C:\Users"), query: "x".into() };
		assert!(!shows_parent_row(true, &search), "search results are no folder");

	}

	#[test]
	fn the_parent_row_keeps_the_keyboard_over_marks_only_in_total_commanders_keys() {

		assert!(parent_row_holds_keyboard(true, true, true, false, true));
		assert!(parent_row_holds_keyboard(true, true, true, true, true));
		assert!(parent_row_holds_keyboard(true, true, false, true, true));
		assert!(!parent_row_holds_keyboard(true, true, false, false, true));
		assert!(!parent_row_holds_keyboard(true, false, false, true, true));
		assert!(!parent_row_holds_keyboard(true, true, true, true, false));
		assert!(!parent_row_holds_keyboard(false, true, true, true, true));

	}
}

#[cfg(test)]
mod file_drop_tests {
	use super::valid_item_drop;
	use std::path::{Path, PathBuf};

	#[test]
	fn a_child_folder_or_program_accepts_a_file_but_never_itself() {

		let File = PathBuf::from(r"C:\files\report.txt");
		let folder = Path::new(r"C:\files\sub");
		let Program = Path::new(r"C:\files\sign.EXE");
		assert!(valid_item_drop(std::slice::from_ref(&File), folder, true));
		assert!(valid_item_drop(&[File], Program, false));
		assert!(!valid_item_drop(&[folder.to_path_buf()], folder, true));
		assert!(!valid_item_drop(&[PathBuf::from(r"c:\files\SIGN.exe")], Program, false));

	}
}

pub(crate) fn show_drop_effect(Paths: &[PathBuf], Dir: &std::path::Path) {

	if crate::convert_ring::is_open() {
		return;
	}
	let t = fw_win::dnd::default_transfer(Paths, Dir, false, false);
	log::debug!("drag over {}: {t:?} ({} item(s), the first {:?})", Dir.display(), Paths.len(), Paths.first());
	gpui_platform_windows::dnd_hint::set(match t {
		fw_win::fileops::Transfer::Move => gpui_platform_windows::dnd_hint::MOVE,
		fw_win::fileops::Transfer::Copy => gpui_platform_windows::dnd_hint::COPY,
	});

}

pub(crate) fn drop_effect_over(Dir: PathBuf) -> impl Fn(&DragMoveEvent<ExternalPaths>, &mut Window, &mut App) + 'static {
	move |Ev, _, Cx| {
		if Ev.bounds.contains(&Ev.event.position) {
			show_drop_effect(Ev.drag(Cx).paths(), &Dir);
		}
	}
}

const PINCH_STEP: f32 = 0.12;

fn pinch_steps(Acc: f32, Delta: f32) -> (Vec<i32>, f32) {

	let Total = Acc + Delta;
	let mut Steps = Vec::new();
	let mut Rest = Total;
	while Rest >= PINCH_STEP {
		Steps.push(1);
		Rest -= PINCH_STEP;
	}
	while Rest <= -PINCH_STEP {
		Steps.push(-1);
		Rest += PINCH_STEP;
	}
	(Steps, Rest)

}

#[cfg(test)]
mod pinch_tests {
	use super::{PINCH_STEP, pinch_steps};

	#[test]
	fn a_spread_of_one_step_makes_one_size_step_and_a_small_one_banks() {

		let (Steps, Rest) = pinch_steps(0.0, PINCH_STEP);
		assert_eq!(Steps, vec![1]);
		assert!(Rest.abs() < 1e-6, "{Rest}");
		let (Steps, Rest) = pinch_steps(0.0, PINCH_STEP / 2.0);
		assert!(Steps.is_empty(), "{Steps:?}");
		assert!((Rest - PINCH_STEP / 2.0).abs() < 1e-6, "{Rest}");
		let (Steps, Rest) = pinch_steps(Rest, PINCH_STEP / 2.0);
		assert_eq!(Steps, vec![1]);
		assert!(Rest.abs() < 1e-6, "{Rest}");

	}

	#[test]
	fn a_pinch_in_is_the_mirror_image() {

		let (Steps, Rest) = pinch_steps(0.0, -PINCH_STEP * 2.5);
		assert_eq!(Steps, vec![-1, -1]);
		assert!((Rest + PINCH_STEP / 2.0).abs() < 1e-6, "{Rest}");

	}

	#[test]
	fn the_remainder_stays_under_one_step() {

		let (Steps, Rest) = pinch_steps(0.0, PINCH_STEP * 2.5);
		assert_eq!(Steps, vec![1, 1]);
		assert!(Rest.abs() < PINCH_STEP, "{Rest}");
		let (Steps, Rest) = pinch_steps(Rest, -PINCH_STEP * 0.6);
		assert!(Steps.is_empty(), "{Steps:?}");
		assert!((Rest + PINCH_STEP * 0.1).abs() < 1e-6, "{Rest}");
		let (Steps, _) = pinch_steps(Rest, -PINCH_STEP);
		assert_eq!(Steps, vec![-1]);

	}
}

const PHOTO_ROW_STEP: isize = 1 << 20;

const WSEARCH_SILENCE: Duration = Duration::from_secs(8);

fn within<T: Send + 'static>(Limit: Duration, F: impl FnOnce() -> T + Send + 'static) -> Option<T> {

	let (Tx, Rx) = std::sync::mpsc::channel();
	std::thread::Builder::new().name("fw-within".into()).spawn(move || {
		let _ = Tx.send(F());
	}).ok()?;
	Rx.recv_timeout(Limit).ok()

}

#[cfg(test)]
mod selected_picture_tests {
	use super::selected_picture_row;
	use fw_core::{Entry, EntryKind};

	#[test]
	fn directlook_steps_from_the_displayed_row_even_in_reverse_order() {

		let Entries = ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"]
			.map(|Name| Entry::new(Name, EntryKind::File, 1, 1, 1, 0));
		let Visible = [4, 3, 2, 1, 0];
		let row = selected_picture_row(&Visible, &[0, 3].into_iter().collect(), &Entries).unwrap();
		assert_eq!(Visible[row], 3);
		assert_eq!((Visible[row - 1], Visible[row + 1]), (4, 2));

	}

	#[test]
	fn a_selection_without_a_cursor_previews_the_first_visible_picture() {

		let Entries = ["first.jpg", "note.txt", "last.JPG", "hidden.jpg"].map(|Name| {
			Entry::new(Name, EntryKind::File, 1, 1, 1, 0)
		});
		let Selected = [0, 1, 2, 3].into_iter().collect();
		assert_eq!(selected_picture_row(&[1, 2, 0], &Selected, &Entries), Some(1));
		assert_eq!(selected_picture_row(&[0, 2], &Selected, &Entries), Some(0));
		assert_eq!(selected_picture_row(&[1], &Selected, &Entries), None);
		assert_eq!(selected_picture_row(&[0, 2], &[0, 3].into_iter().collect(), &Entries), Some(0));
		assert_eq!(selected_picture_row(&[0, 2], &Default::default(), &Entries), None);

	}
}

#[cfg(test)]
mod grid_units_tests {
	use super::{GridUnit, Row, grid_units};

	fn rows(Groups: &[(&str, usize)]) -> Vec<Row> {

		let mut Out = Vec::new();
		let mut Vi = 0;
		for (Label, n) in Groups {
			Out.push(Row::Header((*Label).to_string().into(), *n));
			for _ in 0..*n {
				Out.push(Row::Item(Vi));
				Vi += 1;
			}
		}
		Out

	}

	#[test]
	fn a_group_heading_selects_only_its_visible_files() {

		let mut r = rows(&[("Today", 2)]);
		r.push(Row::Header("Folded".to_string().into(), 5));
		r.extend([Row::Header("Yesterday".to_string().into(), 2), Row::Item(2), Row::Item(3)]);
		r.extend([Row::Header("Earlier".to_string().into(), 1), Row::Item(4)]);
		assert_eq!(super::group_span(&r, "Today"), Some((0, 1)));
		assert_eq!(super::group_span(&r, "Folded"), None);
		assert_eq!(super::group_span(&r, "Yesterday"), Some((2, 3)));
		assert_eq!(super::group_span(&r, "Earlier"), Some((4, 4)));
		assert_eq!(super::group_span(&r, "Missing"), None);

	}

	#[test]
	fn each_group_starts_a_row_and_a_row_spans_its_slices() {

		let (Units, first) = grid_units(&rows(&[("Today", 5), ("Earlier", 2)]), 3, 2);
		let Tiles = |Start, Len, Part| GridUnit::Tiles { start: Start, len: Len, part: Part };
		assert_eq!(
			Units,
			vec![
				GridUnit::Header("Today".into(), 5),
				Tiles(0, 3, 0),
				Tiles(0, 3, 1),
				Tiles(3, 2, 0),
				Tiles(3, 2, 1),
				GridUnit::Header("Earlier".into(), 2),
				Tiles(5, 2, 0),
				Tiles(5, 2, 1),
			]
		);
		assert_eq!(first, [1, 1, 1, 3, 3, 6, 6], "each item's row starts at its first slice");

	}

	#[test]
	fn a_folded_group_keeps_its_header_alone() {

		let mut r = rows(&[("A", 2)]);
		r.push(Row::Header("Folded".to_string().into(), 4));
		let (Units, first) = grid_units(&r, 4, 3);
		assert_eq!(Units.len(), 1 + 3 + 1);
		assert_eq!(Units[4], GridUnit::Header("Folded".into(), 4));
		assert_eq!(first, [1, 1]);

	}
}

#[cfg(test)]
mod selection_run_tests {
	use super::{Row, display_row_selected};

	#[test]
	fn a_header_breaks_a_run_of_selected_rows() {

		let Rows = vec![
			Row::Header("Today".into(), 2),
			Row::Item(0),
			Row::Item(1),
			Row::Header("Earlier".into(), 1),
			Row::Item(2),
		];
		let Visible = [10, 11, 12];
		let Selected: std::collections::HashSet<u32> = [10, 11, 12].into_iter().collect();
		assert!(!display_row_selected(&Rows, &Visible, &Selected, true, 0), "the heading is not a selected item");
		assert!(display_row_selected(&Rows, &Visible, &Selected, true, 1));
		assert!(display_row_selected(&Rows, &Visible, &Selected, true, 2));
		assert!(!display_row_selected(&Rows, &Visible, &Selected, true, 3), "the next group's heading breaks the run");
		assert!(display_row_selected(&Rows, &Visible, &Selected, true, 4));

	}

	#[test]
	fn ungrouped_rows_are_adjacent_by_visible_index() {

		let Visible = [3, 7, 9];
		let Selected: std::collections::HashSet<u32> = [3, 7].into_iter().collect();
		assert!(display_row_selected(&[], &Visible, &Selected, false, 0));
		assert!(display_row_selected(&[], &Visible, &Selected, false, 1));
		assert!(!display_row_selected(&[], &Visible, &Selected, false, 2));
		assert!(!display_row_selected(&[], &Visible, &Selected, false, 3));

	}
}

#[cfg(test)]
mod recent_time_width_tests {
	use super::recent_time_width;

	#[test]
	fn keeps_stock_minimum_for_short_or_empty_timestamps() {

		assert_eq!(recent_time_width(0.), 130.);
		assert_eq!(recent_time_width(95.4), 130.);
		assert_eq!(recent_time_width(126.), 130.);
		assert_eq!(recent_time_width(f32::NAN), 130.);

	}

	#[test]
	fn grows_for_wider_locale_timestamps_with_rounding_margin() {

		assert_eq!(recent_time_width(126.1), 131.);
		assert_eq!(recent_time_width(148.2), 153.);
		assert_eq!(recent_time_width(195.0), 199.);

	}

	#[test]
	fn caps_extreme_timestamps() {

		assert_eq!(recent_time_width(256.0), 260.);
		assert_eq!(recent_time_width(400.0), 260.);

	}
}

#[cfg(test)]
mod autoscroll_tests {
	#[test]
	fn the_list_stands_still_near_the_spot_and_runs_faster_farther_away() {

		assert_eq!(super::autoscroll_speed(0.), 0.);
		assert_eq!(super::autoscroll_speed(10.), 0.);
		assert_eq!(super::autoscroll_speed(-10.), 0.);
		assert_eq!(super::autoscroll_speed(15.), 0., "the edge of the circle");
		let (Near, Far) = (super::autoscroll_speed(40.), super::autoscroll_speed(200.));
		assert!(Near > 0. && Far > Near, "{Near} {Far}");
		assert_eq!(super::autoscroll_speed(-200.), -Far, "above: the same speed upwards");
		assert!(super::autoscroll_speed(5000.) > super::autoscroll_speed(500.) * 10.);

	}

	#[test]
	fn the_auto_scroll_keeps_its_speed_whatever_the_frame_rate() {

		use std::time::Duration;
		let Speed = |Dt: Duration| super::autoscroll_frame_step(200., Dt) / Dt.as_secs_f32();
		let (At60, At144) = (Speed(Duration::from_secs_f32(1. / 60.)), Speed(Duration::from_secs_f32(1. / 144.)));
		assert!((At60 - At144).abs() < 1., "{At60} {At144} pixels a second");
		assert_eq!(super::autoscroll_frame_step(200., Duration::from_millis(50)), super::autoscroll_frame_step(200., Duration::from_millis(500)));

	}

	#[test]
	fn downloads_are_kept_only_on_their_own_page() {

		use std::path::PathBuf;
		assert!(super::downloads_kept(&super::Location::Downloads));
		assert!(!super::downloads_kept(&super::Location::DiskUsage(PathBuf::from("C:\\"))));
		assert!(!super::downloads_kept(&super::Location::Home));
		assert!(!super::downloads_kept(&super::Location::Path(PathBuf::from("C:\\"))));

	}

	#[test]
	fn a_drag_near_an_edge_scrolls_the_list_and_the_middle_does_not() {

		let H = 600.;
		assert_eq!(super::drag_edge_speed(300., H), 0., "the middle");
		assert!(super::drag_edge_speed(2., H) < 0., "the top edge scrolls up");
		assert!(super::drag_edge_speed(598., H) > 0., "the bottom edge scrolls down");
		assert!(super::drag_edge_speed(2., H).abs() > super::drag_edge_speed(40., H).abs(), "faster nearer the edge");
		assert_eq!(super::drag_edge_speed(60., H), 0., "outside the band");
		assert_eq!(super::drag_edge_speed(50., 100.), 0.);

	}
}

#[cfg(test)]
mod date_group_tests {
	use chrono::TimeZone;

	fn at(Y: i32, M: u32, D: u32) -> chrono::DateTime<chrono::Local> {
		chrono::Local.with_ymd_and_hms(Y, M, D, 12, 0, 0).single().unwrap()
	}

	#[test]
	fn dates_fall_into_their_groups_newest_first() {

		let Now = at(2026, 12, 5);
		let Group = |t: chrono::DateTime<chrono::Local>| super::relative_day(t.timestamp_millis(), Now).1;
		assert_eq!(Group(at(2026, 12, 9)), "Gelecekte");
		assert_eq!(Group(at(2026, 12, 5)), "Bugün");
		assert_eq!(Group(at(2026, 12, 4)), "Dün");
		assert_eq!(Group(at(2026, 12, 1)), "Bu hafta", "Tuesday of the same week");
		assert_eq!(Group(at(2026, 11, 26)), "Geçen hafta");
		assert_eq!(Group(at(2026, 11, 20)), "Geçen ay");
		assert_eq!(Group(at(2026, 6, 1)), "Bu yıl");
		assert_eq!(Group(at(2025, 3, 1)), "Geçen yıl");
		assert_eq!(Group(at(2020, 3, 1)), "Daha eski");
		assert_eq!(Group(at(1965, 6, 15)), "Daha eski");
		assert_eq!(super::relative_day(0, Now).1, "Bilinmiyor");
		assert_eq!(super::relative_day(at(2026, 12, 20).timestamp_millis(), at(2027, 1, 20)).1, "Geçen ay");
		let Order: Vec<u32> = [at(2026, 12, 9), at(2026, 12, 5), at(2026, 12, 4), at(2026, 12, 1), at(2026, 11, 26), at(2026, 11, 20), at(2026, 6, 1), at(2025, 3, 1), at(2020, 3, 1)]
			.iter()
			.map(|t| super::relative_day(t.timestamp_millis(), Now).0)
			.collect();
		assert!(Order.windows(2).all(|w| w[0] < w[1]), "{Order:?}");

	}
}

#[derive(Debug, PartialEq, Eq)]
enum LocationWay {
	Here,
	NewTab,
	NewWindow,
}

fn location_way(Ctrl: bool, Shift: bool) -> LocationWay {
	if Shift {
		LocationWay::NewWindow
	} else if Ctrl {
		LocationWay::NewTab
	} else {
		LocationWay::Here
	}
}

#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_CONTROL, VK_SHIFT};

#[cfg(windows)]
fn key_held(Vk: VIRTUAL_KEY) -> bool {
	(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(Vk.0 as i32) } as u16 & 0x8000) != 0
}

#[cfg(not(windows))]
const VK_CONTROL: u16 = 0;
#[cfg(not(windows))]
const VK_SHIFT: u16 = 0;
#[cfg(not(windows))]
fn key_held(_vk: u16) -> bool {
	false
}

#[cfg(test)]
mod location_way_tests {
	use super::{LocationWay, location_way};

	#[test]
	fn ctrl_opens_a_new_tab_shift_a_new_window_and_nothing_here() {

		assert_eq!(location_way(false, false), LocationWay::Here);
		assert_eq!(location_way(true, false), LocationWay::NewTab);
		assert_eq!(location_way(false, true), LocationWay::NewWindow);
		assert_eq!(location_way(true, true), LocationWay::NewWindow, "Shift wins");

	}
}

#[cfg(test)]
mod recent_filter_tests {
	use super::{RecentSize, RecentWhen};

	#[test]
	fn the_created_filter_keeps_the_window_and_unknown_stamps() {

		let Now = 1_000_000_000_000;
		assert!(RecentWhen::Any.keeps(Some(0), Now));
		assert!(RecentWhen::Day.keeps(None, Now), "no stamp: kept");
		assert!(RecentWhen::Day.keeps(Some(Now - 3_600_000), Now));
		assert!(!RecentWhen::Day.keeps(Some(Now - 25 * 3_600_000), Now));
		assert!(RecentWhen::Week.keeps(Some(Now - 6 * 86_400_000), Now));
		assert!(!RecentWhen::Week.keeps(Some(Now - 8 * 86_400_000), Now));
		assert!(RecentWhen::Month.keeps(Some(Now - 29 * 86_400_000), Now));
		assert!(!RecentWhen::Month.keeps(Some(Now - 31 * 86_400_000), Now));

	}

	#[test]
	fn the_size_filter_buckets_files_and_keeps_folders_and_unknown_sizes() {

		let Mb = RecentSize::MB;
		assert!(RecentSize::Any.keeps(Some(10), false));
		assert!(RecentSize::Small.keeps(Some(Mb - 1), false));
		assert!(!RecentSize::Small.keeps(Some(Mb), false));
		assert!(RecentSize::Medium.keeps(Some(Mb), false));
		assert!(RecentSize::Medium.keeps(Some(10 * Mb), false));
		assert!(!RecentSize::Medium.keeps(Some(101 * Mb), false));
		assert!(RecentSize::Large.keeps(Some(101 * Mb), false));
		assert!(RecentSize::Small.keeps(Some(10 * Mb), true), "a folder has no size to judge");
		assert!(RecentSize::Small.keeps(None, false), "unknown: kept");

	}
}

#[cfg(test)]
mod drive_title_tests {
	use super::same_root;
	use std::path::Path;

	#[test]
	fn only_a_drive_root_is_named_after_its_drive() {

		assert!(same_root(Path::new(r"D:\"), Path::new(r"D:\")));
		assert!(same_root(Path::new(r"D:\"), Path::new("d:")));
		assert!(!same_root(Path::new(r"D:\"), Path::new(r"D:\Backup")));
		assert!(!same_root(Path::new(r"D:\"), Path::new(r"E:\")));

	}
}

#[cfg(test)]
mod a11y_description_tests {
	use super::join_description;

	#[test]
	fn leaves_out_what_is_missing_or_empty() {

		let D = join_description(&[Some("JPEG image".into()), Some("2 MB".into()), Some(String::new())]);
		assert_eq!(D, "JPEG image, 2 MB");
		let D = join_description(&[Some("File folder".into()), None, Some("1/2/2026".into())]);
		assert_eq!(D, "File folder, 1/2/2026");
		assert_eq!(join_description(&[None, Some(String::new())]), "");

	}
}

#[cfg(test)]
mod heatmap_tests {
	use super::{heat_badge, heat_color, heat_fill};

	#[test]
	fn the_colours_follow_one_commanders_badges() {

		let Day = 1440.;
		let Hue = |M: f32| heat_color(M).0;
		let Near = |A: f32, B: f32| (A - B).abs() < 0.5;
		assert!(Near(Hue(0.), 0.));
		assert!(Near(Hue(Day), 52.));
		assert!(Near(Hue(3. * Day), 70.));
		assert!(Near(Hue(20. * Day), 162.));
		assert!(Near(Hue(180. * Day), 225.));
		assert!(Near(Hue(365. * Day), 254.));
		assert!(Near(Hue(50. * 365. * Day), 275.));
		assert!(Hue(20. * Day) - Hue(2. * Day) > 80.);
		let Ages = [1., 5., 30., 100., 300., 600., Day, 1.5 * Day, 5. * Day, 60. * Day, 300. * Day, 3. * 365. * Day, 8. * 365. * Day];
		assert!(Ages.windows(2).all(|w| Hue(w[0]) < Hue(w[1])));
		assert!(heat_color(3. * 365. * Day).1 < heat_color(180. * Day).1);
		let Now = 1_800_000_000_000;
		let (Fresh, Old) = (heat_fill(Now - 60_000, Now, false).unwrap(), heat_fill(Now - 400 * 24 * 3_600_000, Now, false).unwrap());
		assert_eq!(Fresh.a, Old.a);
		assert_eq!(heat_fill(0, Now, false), None);
		assert_eq!(heat_badge(0, Now, false, false), None);
		let DayOld = Now - 24 * 3_600_000;
		let (Light, Dark, Glass) = (heat_badge(DayOld, Now, false, false).unwrap(), heat_badge(DayOld, Now, true, false).unwrap(), heat_badge(DayOld, Now, true, true).unwrap());
		assert_eq!((Light.fill.h, Light.fill.a, Light.edge), (Dark.fill.h, 1., None));
		assert!(Dark.fill.l < 0.5 && Light.fill.l > 0.7 && Dark.text.l > Light.text.l);
		assert!(Glass.fill.a < 1. && Glass.edge.is_some());
		assert_eq!(heat_fill(Now + 3_600_000, Now, true).map(|c| c.h), heat_fill(Now, Now, true).map(|c| c.h));

	}
}

#[cfg(test)]
mod recent_sort_tests {
	use super::{RecentSort, sort_recent};
	use crate::places::Recent;
	use std::path::PathBuf;

	fn r(Name: &str, Size: Option<u64>) -> Recent {
		Recent { name: Name.into(), target: PathBuf::from(Name), used_ms: 0, is_dir: Size.is_none(), size: Size, created_ms: None }
	}

	#[test]
	fn the_size_orders_put_the_folders_with_the_smallest_files() {

		let mut V = vec![r("big", Some(100)), r("folder", None), r("small", Some(1))];
		sort_recent(&mut V, RecentSort::SizeAsc);
		assert_eq!(V.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["folder", "small", "big"]);
		sort_recent(&mut V, RecentSort::SizeDesc);
		assert_eq!(V.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["big", "small", "folder"]);

	}

	#[test]
	fn the_feeds_own_order_is_left_alone() {

		let mut V = vec![r("b", Some(5)), r("a", Some(1))];
		sort_recent(&mut V, RecentSort::Opened);
		assert_eq!(V.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["b", "a"]);

	}
}
#[cfg(test)]
mod remote_open_dir_tests {
	use super::remote_open_dir;
	use std::path::Path;

	#[test]
	fn two_folders_of_a_server_keep_their_opened_files_apart() {

		let A = remote_open_dir(Path::new("sftp://me@h/srv/a/notes.txt"));
		assert_eq!(A, remote_open_dir(Path::new("sftp://me@h/srv/a/other.txt")), "one folder, one place");
		assert_ne!(A, remote_open_dir(Path::new("sftp://me@h/srv/b/notes.txt")), "another folder");
		assert_ne!(A, remote_open_dir(Path::new("sftp://me@other/srv/a/notes.txt")), "another server");
		assert_ne!(remote_open_dir(Path::new("sftp://me@h/x.txt")), remote_open_dir(Path::new("sftp://me@g/x.txt")), "two servers' roots");
		assert!(A.starts_with(std::env::temp_dir().join("foldwick-ftp")));
		let Ftp = remote_open_dir(Path::new("ftp://user:secret@h/a/notes.txt"));
		assert!(!Ftp.to_string_lossy().contains("secret"), "a password in the address is not written out");

	}
}
#[cfg(test)]
mod grid_rename_tests {
	use super::{archive_destination, grid_rename_max_rows_for, grid_rename_rows_at, strip_rename_newlines};

	#[test]
	fn grid_rename_grows_to_at_least_three_lines_or_tile_setting() {

		assert_eq!(grid_rename_max_rows_for(0, 0., 17.), 3);
		assert_eq!(grid_rename_max_rows_for(1, 40., 17.), 3);
		assert_eq!(grid_rename_max_rows_for(2, 40., 17.), 4);

	}

	#[test]
	fn grid_rename_box_grows_to_the_room_under_the_name() {

		assert_eq!(grid_rename_max_rows_for(0, 600., 17.), 34);
		assert_eq!(grid_rename_max_rows_for(2, 340., 20.), 16);
		assert_eq!(grid_rename_max_rows_for(0, 600., 0.), 3, "no line height: the old rows");
		assert_eq!(grid_rename_max_rows_for(0, -30., 17.), 3, "no room: the old rows");

	}

	#[test]
	fn grid_rename_box_stops_at_the_bottom_of_the_list() {

		assert_eq!(grid_rename_rows_at(0, 120., 700., 17.), 33, "a tile at the top has the whole list");
		assert_eq!(grid_rename_rows_at(0, 400., 700., 17.), 16, "a tile in the middle has the half below it");
		assert_eq!(grid_rename_rows_at(0, 640., 700., 17.), 3, "a tile at the bottom keeps the old three rows and scrolls");
		assert_eq!(grid_rename_rows_at(1, 720., 700., 17.), 3, "a name under the edge: the old rows");

	}

	#[test]
	fn strip_rename_newlines_removes_cr_and_lf() {

		assert_eq!(strip_rename_newlines("hello\nworld"), "helloworld");
		assert_eq!(strip_rename_newlines("a\r\nb\nc\r"), "abc");
		assert_eq!(strip_rename_newlines("plain.txt"), "plain.txt");

	}

	#[test]
	fn archives_follow_the_setting_and_folders_stay_here() {

		use crate::settings::ArchiveOpen as A;
		for Choice in [A::Here, A::NewTab, A::NewWindow, A::OtherPane] {
			assert_eq!(archive_destination(Choice, false), Choice);
			assert_eq!(archive_destination(Choice, true), A::Here);
		}

	}
}

#[cfg(test)]
mod view_cost_tests {
	use super::{Entry, Filter, GroupBy, Instant, SortKey, SortSpec, SortThen, a11y_item_description, compute_view, sort_click_off_thread, sort_reads_size, sorts_off_thread, view_from_sorted};
	use fw_core::EntryKind;

	fn big(n: usize) -> Vec<Entry> {

		let Now = 1_800_000_000_000i64;
		(0..n)
			.map(|I| {
				let Name = match I % 5 {
					0 => format!("Rapor Şubat {I}.PDF"),
					1 => format!("IMG_{I:06}.JPG"),
					2 => format!("notes-{}-{I}.txt", I * 7 % 997),
					3 => format!("Çalışma_{I}.docx"),
					_ => format!("Photo {I}.png"),
				};
				let Kind = if I % 400 == 0 { EntryKind::Dir } else { EntryKind::File };
				Entry::new(&Name, Kind, (I as u64 * 2654435761) % 5_000_000, Now - ((I as i64 * 40_503_977) % (5 * 365 * 86_400_000)), Now - (I as i64 * 1_000_003 % 900_000_000), 0)
			})
			.collect()

	}

	fn fingerprint(V: &super::View) -> u64 {

		use std::hash::{Hash, Hasher};
		let mut H = std::collections::hash_map::DefaultHasher::new();
		V.visible.hash(&mut H);
		V.row_of_vi.hash(&mut H);
		for r in &V.rows {
			match r {
				super::Row::Header(L, n) => (L.as_ref(), n).hash(&mut H),
				super::Row::Item(I) => I.hash(&mut H),
			}
		}
		H.finish()

	}

	fn time<R>(What: &str, F: impl FnOnce() -> R) -> R {

		let t = Instant::now();
		let r = F();
		println!("{What}: {:?}", t.elapsed());
		r

	}

	#[test]
	#[ignore]
	fn view_cost_sorts_and_groupings() {

		let Es = big(100_000);
		let F = Filter { show_hidden: true, show_system: true, ..Filter::default() };
		for Key in [SortKey::Name, SortKey::Size, SortKey::Modified] {
			let Spec = SortSpec { key: Key, ..SortSpec::default() };
			time(&format!("sort {Key:?}"), || compute_view(&Es, &F, Spec, SortThen::NONE, GroupBy::None, None));
		}
		time("a11y description of 40,000 rows", || Es.iter().take(40_000).map(|E| a11y_item_description(E, None).len()).sum::<usize>());
		time("clone of the entries", || Es.clone());
		let Spec = SortSpec::default();
		let Sorted = compute_view(&Es, &F, Spec, SortThen::NONE, GroupBy::None, None).sorted;
		for G in [GroupBy::Modified, GroupBy::Created, GroupBy::Day, GroupBy::Month, GroupBy::Year, GroupBy::Type, GroupBy::Size, GroupBy::Name] {
			let V = time(&format!("group {G:?}"), || view_from_sorted(&Es, Sorted.clone(), &F, Spec, SortThen::NONE, G, None));
			println!("   rows {} fingerprint {}", V.rows.len(), fingerprint(&V));
		}
		for q in ["ş", "rapor", "çalış", "IMG_00"] {
			let Fq = Filter { query: q.into(), ..F.clone() };
			let V = time(&format!("filter {q:?}"), || view_from_sorted(&Es, Sorted.clone(), &Fq, Spec, SortThen::NONE, GroupBy::None, None));
			println!("   kept {}", V.visible.len());
		}

	}

	#[test]
	fn only_big_folders_sort_off_the_thread_and_only_when_the_entries_alone_decide_the_order() {

		let By = |Key| SortSpec { key: Key, ..SortSpec::default() };
		assert!(!sorts_off_thread(19_999, GroupBy::None, By(SortKey::Name)));
		assert!(sorts_off_thread(20_000, GroupBy::None, By(SortKey::Name)));
		assert!(sorts_off_thread(100_000, GroupBy::Modified, By(SortKey::Size)));
		assert!(!sorts_off_thread(100_000, GroupBy::Tag, By(SortKey::Name)));
		assert!(!sorts_off_thread(100_000, GroupBy::Folder, By(SortKey::Name)));
		assert!(!sorts_off_thread(100_000, GroupBy::None, By(SortKey::Tag)));
		assert!(sort_click_off_thread(false, 100_000, GroupBy::None, By(SortKey::Name)));
		assert!(!sort_click_off_thread(true, 100_000, GroupBy::None, By(SortKey::Name)));

	}

	#[test]
	fn a_sort_that_reads_sizes_is_the_one_a_measured_folder_size_spoils() {

		let By = |Key| SortSpec { key: Key, ..SortSpec::default() };
		assert!(!sort_reads_size(By(SortKey::Name), SortThen::NONE, GroupBy::Modified));
		assert!(sort_reads_size(By(SortKey::Size), SortThen::NONE, GroupBy::None));
		assert!(sort_reads_size(By(SortKey::Name), SortThen::NONE, GroupBy::Size));
		let Then = SortThen::from_list(SortKey::Name, &[(SortKey::Size, fw_core::SortDir::Asc)]);
		assert!(sort_reads_size(By(SortKey::Name), Then, GroupBy::None));

	}

	fn headers(V: &super::View) -> Vec<(String, usize)> {
		V.rows.iter().filter_map(|r| if let super::Row::Header(L, n) = r { Some((L.to_string(), *n)) } else { None }).collect()
	}

	#[test]
	fn grouping_by_size_orders_the_groups_and_keeps_the_sort_inside_each() {

		let F = Filter { show_hidden: true, show_system: true, ..Filter::default() };
		let Es = vec![
			Entry::new("big.bin", EntryKind::File, 5_000_000, 1, 0, 0),
			Entry::new("a-dir", EntryKind::Dir, 0, 1, 0, 0),
			Entry::new("empty.txt", EntryKind::File, 0, 1, 0, 0),
			Entry::new("big2.bin", EntryKind::File, 6_000_000, 1, 0, 0),
			Entry::new("tiny.txt", EntryKind::File, 10, 1, 0, 0),
		];
		let V = compute_view(&Es, &F, SortSpec::default(), SortThen::NONE, GroupBy::Size, None);
		assert_eq!(headers(&V), [("Klasörler".into(), 1), ("Boş".into(), 1), ("Çok küçük (< 16 KB)".into(), 1), ("Orta (≤ 128 MB)".into(), 2)]);
		let Names: Vec<&str> = V.visible.iter().map(|&I| &*Es[I as usize].name).collect();
		assert_eq!(Names, ["a-dir", "empty.txt", "tiny.txt", "big.bin", "big2.bin"]);
		assert_eq!(V.row_of_vi, [1, 3, 5, 7, 8]);

	}

	#[test]
	fn grouping_by_year_puts_the_newest_first_and_unknown_dates_last() {

		let F = Filter { show_hidden: true, show_system: true, ..Filter::default() };
		let Ms = |Y: i32| chrono::TimeZone::with_ymd_and_hms(&chrono::Local, Y, 6, 15, 12, 0, 0).unwrap().timestamp_millis();
		let Es = vec![
			Entry::new("old.txt", EntryKind::File, 1, Ms(2019), 0, 0),
			Entry::new("none.txt", EntryKind::File, 1, 0, 0, 0),
			Entry::new("new.txt", EntryKind::File, 1, Ms(2024), 0, 0),
			Entry::new("new2.txt", EntryKind::File, 1, Ms(2024), 0, 0),
		];
		let V = compute_view(&Es, &F, SortSpec::default(), SortThen::NONE, GroupBy::Year, None);
		assert_eq!(headers(&V), [("2024".into(), 2), ("2019".into(), 1), ("Bilinmiyor".into(), 1)]);

	}

	fn patch_before(Old: &[Entry], Found: &[(String, Option<Entry>)], OldRanks: Option<&[u32]>) -> (Vec<Entry>, Vec<u32>, usize, std::collections::HashMap<String, u32>) {

		use std::collections::{HashMap, HashSet};
		fn fold(S: &str) -> std::borrow::Cow<'_, str> {
			if S.bytes().all(|B| B.is_ascii() && !B.is_ascii_uppercase()) { S.into() } else { S.to_lowercase().into() }
		}
		let mut Gone: HashSet<String> = Found.iter().map(|(n, _)| fold(n).into_owned()).collect();
		Gone.extend(Found.iter().filter_map(|(_, E)| E.as_ref()).map(|E| fold(&E.name).into_owned()));
		let mut GoneRanks: HashMap<String, u32> = HashMap::new();
		let mut Remap = vec![u32::MAX; Old.len()];
		let mut Fresh = Vec::with_capacity(Old.len() + Found.len());
		for (I, E) in Old.iter().enumerate() {
			if Gone.contains(fold(&E.name).as_ref()) {
				if let Some(r) = OldRanks {
					GoneRanks.insert(fold(&E.name).into_owned(), r[I]);
				}
				continue;
			}
			Remap[I] = Fresh.len() as u32;
			Fresh.push(E.clone());
		}
		let Kept = Fresh.len();
		let mut added = HashSet::new();
		for E in Found.iter().filter_map(|(_, E)| E.clone()) {
			if added.insert(E.name.clone()) {
				Fresh.push(E);
			}
		}
		(Fresh, Remap, Kept, GoneRanks)

	}

	fn file(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::File, 1, 1, 0, 0)
	}

	#[test]
	fn a_replaced_or_removed_export_retires_its_picture_key() {

		let Old = [file("a.JPG"), file("a.NEF"), file("b.tif"), file("gone.jpeg")];
		let mut Changed = file("b.tif");
		Changed.modified_ms += 1;
		let Found = vec![
			("a.jpg".into(), Some(file("a.JPG"))),
			("b.tif".into(), Some(Changed)),
			("gone.jpeg".into(), None),
			("new.jpg".into(), Some(file("new.jpg"))),
		];
		let Patch = super::patch_entries(&Old, Found, None);
		assert_eq!(Patch.overwritten.len(), 2);
		assert!(Patch.overwritten.iter().any(|n| &**n == "a.JPG"));
		assert!(Patch.overwritten.iter().any(|n| &**n == "gone.jpeg"));
		let mut Replaced = file("a.JPG");
		Replaced.created_ms += 1;
		let Recreated = super::patch_entries(&Old, vec![("a.jpg".into(), Some(Replaced))], None);
		assert_eq!(Recreated.overwritten.len(), 1);
		assert_eq!(&*Recreated.overwritten[0], "a.JPG");
		let Next = super::patch_entries(&Patch.fresh, vec![("gone.jpeg".into(), Some(file("gone.jpeg")))], None);
		assert!(Next.overwritten.is_empty());
		for Name in ["a.xmp", "a.acr"] {
			let Patch = super::patch_entries(&Old, vec![(Name.into(), Some(file(Name)))], None);
			assert!(Patch.overwritten.is_empty());
		}

	}

	#[test]
	fn a_patch_keeps_the_rest_in_order_and_follows_names_without_case() {

		let Old: Vec<Entry> = ["a.txt", "B.TXT", "İşlem.doc", "ΟΔΥΣΣΕΑΣ.txt", "keep.me", "gone.txt"].iter().map(|n| file(n)).collect();
		let Ranks: Vec<u32> = (10..16).collect();
		let Found = vec![
			("A.TXT".to_string(), Some(file("A.txt"))),
			("b.txt".to_string(), None),
			("i̇şlem.doc".to_string(), Some(file("İşlem.doc"))),
			("οδυσσεασ.txt".to_string(), Some(file("οδυσσεας.txt"))),
			("gone.txt".to_string(), None),
			("\u{212A}eep.me".to_string(), None),
			("new.txt".to_string(), Some(file("new.txt"))),
			("new.txt".to_string(), Some(file("new.txt"))),
		];
		let P = super::patch_entries(&Old, Found.clone(), Some(&Ranks));
		let (Fresh, Remap, Kept, GoneRanks) = patch_before(&Old, &Found, Some(&Ranks));
		let Names = |V: &[Entry]| V.iter().map(|E| E.name.to_string()).collect::<Vec<_>>();
		assert_eq!(Names(&P.fresh), Names(&Fresh));
		assert_eq!((P.remap.clone(), P.kept, P.gone_ranks.clone()), (Remap, Kept, GoneRanks));
		assert_eq!(Names(&P.fresh)[..P.kept], [] as [&str; 0]);
		assert_eq!(P.remap, [u32::MAX; 6]);
		assert_eq!(P.gone_ranks.get("a.txt"), Some(&10));
		assert_eq!(P.fresh.len(), 4, "A.txt, İşlem.doc, οδυσσεας.txt and new.txt once");
		let Many: Vec<(String, Option<Entry>)> = (0..20).map(|I| (format!("x{I}.dat"), None)).chain(Found.clone()).collect();
		let q = super::patch_entries(&Old, Many.clone(), Some(&Ranks));
		let (Fresh, Remap, Kept, GoneRanks) = patch_before(&Old, &Many, Some(&Ranks));
		assert_eq!((Names(&q.fresh), q.remap, q.kept, q.gone_ranks), (Names(&Fresh), Remap, Kept, GoneRanks));

	}

	#[test]
	#[ignore]
	fn view_cost_a_patch_of_100000_entries() {

		let Es = big(100_000);
		let Found = vec![("IMG_000001.JPG".to_string(), Some(file("IMG_000001.JPG"))), ("Photo 4.png".to_string(), None)];
		time("clone loop alone", || Es.iter().cloned().collect::<Vec<_>>());
		for _ in 0..3 {
			time("patch before", || patch_before(&Es, &Found, None));
			time("patch after", || super::patch_entries(&Es, Found.clone(), None));
		}
		let Before = patch_before(&Es, &Found, None);
		let After = super::patch_entries(&Es, Found.clone(), None);
		assert_eq!(Before.2, After.kept);
		assert_eq!(Before.1, After.remap);

	}
}

#[cfg(test)]
mod library_file_tests {
	use super::is_library_file;
	use std::path::Path;

	#[cfg(windows)]
	#[test]
	fn shortcut_to_a_saved_search_opens_the_shell_folder() {

		let Dir = std::env::temp_dir().join(format!("fw-saved-search-{}", std::process::id()));
		std::fs::create_dir(&Dir).unwrap();
		let Dir = fw_win::wide::long_names(&[Dir]).remove(0);
		let search = Dir.join("Pictures.search-ms");
		let Text = Dir.join("note.txt");
		let Link = Dir.join("target.lnk");
		std::fs::write(&search, b"<persistedQuery version=\"1.0\"><query/></persistedQuery>").unwrap();
		std::fs::write(&Text, b"note").unwrap();
		fw_win::shortcut::create(&Link, &search).unwrap();
		assert_eq!(super::shortcut_navigation(&Link), fw_core::Location::from_saved_search_file(&search));
		fw_win::shortcut::create(&Link, &Dir).unwrap();
		assert_eq!(super::shortcut_navigation(&Link), Some(fw_core::Location::Path(Dir.clone())));
		fw_win::shortcut::create(&Link, &Text).unwrap();
		assert_eq!(super::shortcut_navigation(&Link), None);
		for F in [&search, &Text, &Link] {
			std::fs::remove_file(F).unwrap();
		}
		std::fs::remove_dir(Dir).unwrap();

	}

	#[test]
	fn a_library_file_is_known_by_its_extension() {

		assert!(is_library_file(Path::new(r"C:\Users\x\AppData\Roaming\Microsoft\Windows\Libraries\Documents.library-ms")));
		assert!(is_library_file(Path::new("Pictures.LIBRARY-MS")));
		assert!(!is_library_file(Path::new("Documents.library-ms.txt")));
		assert!(!is_library_file(Path::new("library-ms")));

	}
}

#[cfg(test)]
mod rtl_lines_tests {
	use super::rtl_lines;
	use gpui::px;

	#[test]
	fn a_right_to_left_name_uses_every_line_the_grid_gives() {

		let Width = |S: &str| px(10. * S.chars().count() as f32);
		let Name = "اب جد هوز حطي كلمن سعفص قرشت ثخذ ضظغ";
		let Two = rtl_lines(Name, px(100.), 2, &Width);
		assert_eq!(Two.len(), 2, "{Two:?}");
		assert_eq!(Two[0], "اب جد هوز");
		assert!(Two[1].contains('…'), "what is left does not fit the second line: {Two:?}");
		let Four = rtl_lines(Name, px(100.), 4, &Width);
		assert_eq!(Four, ["اب جد هوز", "حطي كلمن", "سعفص قرشت", "ثخذ ضظغ"]);
		assert!(Four.iter().all(|l| Width(l) <= px(100.)));
		assert_eq!(rtl_lines("اب جد", px(100.), 4, &Width), ["اب جد"]);
		let Unbroken = rtl_lines("ابجدهوزحطيكلمنسعفص", px(100.), 4, &Width);
		assert_eq!(Unbroken.len(), 1);
		assert!(Unbroken[0].contains('…'));
		let Stuck = rtl_lines("اب ابجدهوزحطيكلمنسعفص جد", px(100.), 4, &Width);
		assert_eq!(Stuck.len(), 2, "{Stuck:?}");
		assert_eq!(Stuck[0], "اب");

	}

	#[test]
	fn a_hover_card_name_keeps_its_lines_in_reading_order() {

		let Width = |S: &str| px(10. * S.chars().count() as f32);
		let Name = "اب جد هوز حطي كلمن سعفص قرشت";
		assert_eq!(rtl_lines(Name, px(100.), 3, &Width), ["اب جد هوز", "حطي كلمن", "سعفص قرشت"]);

	}
}

#[cfg(test)]
mod refresh_keeps_place_tests {
	use super::{refresh_keeps_place, reread_is_hard};
	use fw_core::Location;
	use std::path::PathBuf;

	#[test]
	fn only_a_plain_folder_keeps_its_place_on_refresh() {

		let folder = Location::Path(PathBuf::from(r"C:\Users\x\Documents"));
		assert!(refresh_keeps_place(&folder, false, false));
		assert!(!refresh_keeps_place(&folder, true, false));
		assert!(!refresh_keeps_place(&folder, false, true));
		assert!(!refresh_keeps_place(&Location::Home, false, false));
		assert!(!refresh_keeps_place(&Location::RecycleBin, false, false));

	}

	#[test]
	fn only_a_servers_error_makes_the_reread_after_a_transfer_a_hard_one() {

		for Server in ["ftp://h:2121/in", r"sftp://me@h\srv"] {
			let Server = Location::Path(PathBuf::from(Server));
			assert!(!reread_is_hard(&Server, false));
			assert!(reread_is_hard(&Server, true));
		}
		assert!(!reread_is_hard(&Location::Path(PathBuf::from(r"\\nas\share")), true));
		assert!(!reread_is_hard(&Location::Home, true));

	}
}

#[cfg(test)]
mod column_scroll_tests {
	use super::restrict_column_scroll;
	use gpui::{Styled, div, uniform_list};

	#[test]
	fn column_lists_restrict_scrolling_to_their_vertical_axis() {

		let mut List = restrict_column_scroll(uniform_list("col-test", 10, |Range, _, _| {
			Range.map(|_| div()).collect::<Vec<_>>()
		}));
		assert_eq!(List.style().restrict_scroll_to_axis, Some(true));

	}
}

#[cfg(test)]
mod selection_summary_cache_tests {
	use super::SelectionSummaryCache;
	use fw_core::entry::{Entry, EntryKind};
	use std::collections::HashSet;

	fn fake_entry(Name: &str, Size: u64, IsDir: bool) -> Entry {

		let Kind = if IsDir { EntryKind::Dir } else { EntryKind::File };
		Entry::new(Name, Kind, Size, 0, 0, 0)

	}

	#[test]
	fn selection_summary_cache_reuses_and_invalidates_on_gen_changes() {

		let mut Entries = vec![
			fake_entry("a.txt", 100, false),
			fake_entry("b.txt", 250, false),
			fake_entry("dir", 0, true),
		];
		let Cache = SelectionSummaryCache::default();
		let mut Selected = HashSet::new();

		assert_eq!(Cache.get_or_compute(0, 0, &Selected, &Entries), (0, 0, false));

		Selected.insert(0);
		assert_eq!(Cache.get_or_compute(1, 0, &Selected, &Entries), (1, 100, false));

		Entries[0].size = 999;
		assert_eq!(Cache.get_or_compute(1, 0, &Selected, &Entries), (1, 100, false));

		assert_eq!(Cache.get_or_compute(1, 1, &Selected, &Entries), (1, 999, false));

		Selected.remove(&0);
		Selected.insert(2);
		assert_eq!(Cache.get_or_compute(2, 1, &Selected, &Entries), (1, 0, true));

		Selected.insert(1);
		assert_eq!(Cache.get_or_compute(3, 1, &Selected, &Entries), (2, 250, true));

	}
}

#[cfg(test)]
#[path = "folder_view/tests/group_cache_tests.rs"]
mod group_cache_tests;
