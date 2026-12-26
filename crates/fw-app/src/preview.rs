use crate::t;
use std::path::{Path, PathBuf};

use fw_ui::scrollbar::Scrollbar;
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::{Entry, format};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::icons::{self, Category};
use crate::image_cache::ImageCache;
use crate::look::viewers::rd_video::RdVideo;
use crate::theme::{self, Palette};

#[path = "preview_wide.rs"]
mod wide;

const TEXT_LIMIT: usize = 48 * 1024;

const PREVIEW_PX: u32 = 384;

fn pane_picture_px(DevicePx: f32) -> u32 {

	const STEPS: [u32; 5] = [PREVIEW_PX, 640, 960, 1440, 2048];
	STEPS.into_iter().find(|&S| S as f32 >= DevicePx).unwrap_or(2048)

}

#[cfg(test)]
mod pane_picture_tests {
	use super::{PREVIEW_PX, pane_picture_px};

	#[test]
	fn the_picture_is_as_wide_as_the_pane_in_steps() {

		assert_eq!(pane_picture_px(300.), PREVIEW_PX);
		assert_eq!(pane_picture_px(384.), PREVIEW_PX);
		assert_eq!(pane_picture_px(400. * 1.5), 640, "a 400 px pane at 150 %");
		assert_eq!(pane_picture_px(700.), 960);
		assert_eq!(pane_picture_px(5000.), 2048);

	}
}

pub fn size_cache() -> &'static fw_win::foldersize::FolderSizeCache {
	fw_win::foldersize::shared_cache()
}

#[derive(Clone)]
enum PreviewText {
	Plain(SharedString),
	Markdown(fw_ui::text::Markdown),
}

pub struct Preview {
	target: Option<(PathBuf, Entry)>,
	text: Option<(PathBuf, PreviewText)>,
	spans: Option<(PathBuf, std::sync::Arc<crate::look::viewers::text::Spans>)>,
	folder_size: Option<(PathBuf, Option<fw_win::foldersize::FolderSize>)>,
	refreshed: bool,
	media: Option<(PathBuf, Vec<(&'static str, String)>)>,
	_media_task: Option<Task<()>>,
	size_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
	images: Entity<ImageCache>,
	_task: Option<Task<()>>,
	handlers: std::collections::HashMap<String, Option<fw_win::preview_host::HandlerLookup>>,
	scroll: ScrollHandle,
	pdf: Option<(PathBuf, OwnPdf)>,
	host: Option<(PathBuf, [i32; 4])>,
	occluded: bool,
	window_hidden: bool,
	_visibility_sub: Option<Subscription>,
	large: bool,
	ql_box: std::cell::Cell<(f32, f32)>,
	extra: Option<(PathBuf, Extra)>,
	_extra_task: Option<Task<()>>,
	player: Option<PlayerUi>,
	resume: Option<(PathBuf, f64, f64)>,
	last_thumb: Option<(std::sync::Arc<RenderImage>, u32)>,
	archive_copy: Option<(PathBuf, PathBuf)>,
	_archive_task: Option<Task<()>>,
	in_archive: bool,
	archive_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
	contents_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
	fetching: bool,
	play_wait: Option<(bool, isize)>,
	changed_at: std::time::Instant,
	_hold_task: Option<Task<()>>,
	_autoplay_task: Option<Task<()>>,
	_picture_save: Option<Task<()>>,
	wide: Option<(f32, f32)>,
	trace: crate::preview_trace::PaneTrace,
	ts_video: Option<(PathBuf, bool)>,
	pair: Option<(PathBuf, PathBuf)>,
	diff: Option<((PathBuf, PathBuf), Entity<crate::look::viewers::compare::CompareView>)>,
}

enum OwnPdf {
	Opening { _task: Task<()> },
	Shown(Entity<crate::look::viewers::pdf::PdfView>),
	Refused,
}

fn own_pdf_for(On: bool, E: &Entry) -> bool {
	On && !E.is_dir() && !E.is_cloud_placeholder() && E.ext.eq_ignore_ascii_case("pdf")
}

const HOLD: std::time::Duration = std::time::Duration::from_millis(300);

#[derive(Clone)]
struct ResizePicture;

struct PictureResizeGhost;
impl Render for PictureResizeGhost {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		div()
	}
}

fn picture_resize_handle(p: &Palette) -> impl IntoElement {
	div()
		.id("preview-picture-resize")
		.absolute()
		.left_0()
		.right_0()
		.bottom(px(-fw_core::previewpane::SPLITTER / 2.))
		.h(px(fw_core::previewpane::SPLITTER))
		.cursor_row_resize()
		.flex()
		.items_center()
		.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
		.on_drag(ResizePicture, |_, _, _, Cx| Cx.new(|_| PictureResizeGhost))
		.child(div().w_full().h(px(1.)).bg(p.divider))
}

struct PlayerUi {
	path: PathBuf,
	started: bool,
	video: Option<RdVideo>,
	mf: bool,
	failed: bool,
	rect: Option<[i32; 4]>,
	state: Option<fw_win::preview_host::MediaState>,
	bar: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
	resume_at: Option<f64>,
	_poll: Option<Task<()>>,
}

impl PlayerUi {
	fn in_host(&self) -> bool {
		self.started && (self.rect.is_none() || self.mf)
	}

	fn fall_back(&mut self, Reason: &str) {

		log::info!("video preview: rustdecoder cannot play this file: {Reason}; falling back");
		self.video = None;
		self.mf = true;
		self.rect = None;
		self.state = None;
		self._poll = None;

	}

	fn video_error(&mut self, Reason: &str) {

		log::warn!("video preview: {Reason}");
		self.video = None;
		self.rect = None;
		self.started = false;
		self.state = None;
		self.failed = true;
		self._poll = None;

	}
}

#[cfg(windows)]
fn host_rect(R: [i32; 4]) -> windows::Win32::Foundation::RECT {
	windows::Win32::Foundation::RECT { left: R[0], top: R[1], right: R[2], bottom: R[3] }
}
#[cfg(not(windows))]
fn host_rect(R: [i32; 4]) -> [i32; 4] {
	R
}

fn left_at(Position: f64, Duration: f64) -> Option<f64> {

	(Duration > 0.0 && Position >= 2.0f64 && Position < Duration - 2.0f64).then_some(Position)

}

impl Drop for Preview {
	fn drop(&mut self) {
		if self.host.take().is_some() || self.player.as_ref().is_some_and(|p| p.in_host()) {
			fw_win::preview_host::detach_for_hide();
			fw_win::sta::run_preview(|_| fw_win::preview_host::hide());
		}
	}
}

enum Extra {
	Archive(Vec<(String, bool, u64)>, usize),
	Folder(Vec<(String, bool, u64)>, usize),
	Shortcut { target: String, args: String, dir: String },
}

fn folder_rows(mut All: Vec<Entry>, Shown: &fw_core::entry::Filter) -> (Vec<(String, bool, u64)>, usize) {

	let Shown = Shown.prepare();
	All.retain(|E| Shown.accepts(E));
	All.sort_by(|A, B| B.is_dir().cmp(&A.is_dir()).then_with(|| fw_core::sort::natural_cmp(A.shown(), B.shown())));
	let Total = All.len();
	(All.into_iter().take(LISTED).map(|E| (E.shown().to_string(), E.is_dir(), E.size)).collect(), Total)

}

const LISTED: usize = 200;

fn is_markdown(E: &Entry) -> bool {
	matches!(&*E.ext, "md" | "markdown" | "mdx")
}

fn preview_properties(path: &Path) -> Vec<(&'static str, String)> {

	let mut Props = fw_win::props::media_props(path);
	#[cfg(windows)]
	if let Some(Colour) = fw_win::pane_picture::source_colour(path) {
		let At = Props.iter().rposition(|(K, _)| matches!(*K, "Boyutlar" | "Bit derinliği")).map_or(Props.len(), |I| I + 1);
		Props.insert(At, ("Renk uzayı", Colour));
	}
	Props

}

fn is_rich(E: &Entry) -> bool {
	matches!(icons::category(E), Category::Image | Category::Video | Category::Audio | Category::Pdf | Category::Document | Category::Spreadsheet)
}

fn category_for_ts(path: &Path, E: &Entry, TsVideo: Option<&(PathBuf, bool)>) -> Category {

	if !E.is_dir() && !E.is_cloud_placeholder() && E.ext.eq_ignore_ascii_case("ts") {
		if TsVideo.is_some_and(|(Tp, IsVid)| Tp == path && *IsVid) {
			return Category::Video;
		}
		return Category::Code;
	}
	icons::category(E)

}

fn is_playable_entry(path: &Path, E: &Entry, TsVideo: Option<&(PathBuf, bool)>) -> bool {
	!E.is_dir()
		&& !E.is_cloud_placeholder()
		&& matches!(category_for_ts(path, E, TsVideo), Category::Video | Category::Audio)
		&& fw_win::preview_host::is_playable(path)
}

fn is_text_like(E: &Entry) -> bool {
	matches!(icons::category(E), Category::Code | Category::Text) || is_table(E) || crate::look::viewers::text::EXTENSIONS.contains(&&*E.ext)
}

fn is_table(E: &Entry) -> bool {
	matches!(&*E.ext, "csv" | "tsv" | "tab" | "psv")
}

fn table_preview(Id: &'static str, Text: &str, Ext: &str, p: &Palette) -> AnyElement {

	use crate::look::viewers::csv::{detect, parse};

	let Text = Text.trim_start_matches('\u{feff}');
	let Sep = if Ext == "tsv" || Ext == "tab" { '\t' } else { detect(Text) };
	let (Rows, _) = parse(Text, Sep, 60usize);
	let Cut = |S: &str| -> String {
		let S = S.trim();
		if S.chars().count() > 24usize { format!("{}…", S.chars().take(24usize - 1).collect::<String>()) } else { S.to_string() }
	};
	let Cols = Rows.iter().map(Vec::len).max().unwrap_or(0).min(12usize);
	let Widths: Vec<f32> = (0..Cols)
		.map(|c| {
			let Chars = Rows.iter().filter_map(|R| R.get(c)).map(|F| Cut(F).chars().count()).max().unwrap_or(1).max(2);
			Chars as f32 * 7.0 + 16.0
		})
		.collect();
	let mut Table = v_flex();
	for (Ri, Row) in Rows.iter().enumerate() {
		let Head = Ri == 0;
		let mut Line = h_flex()
			.when(Head, |D| D.border_b_1().border_color(p.border).font_weight(FontWeight::SEMIBOLD).text_color(p.text))
			.when(!Head, |D| D.text_color(p.text_secondary))
			.when(!Head && Ri % 2 == 0, |D| D.bg(p.hover));
		for (c, W) in Widths.iter().enumerate() {
			let Cell = Row.get(c).map(|F| Cut(F)).unwrap_or_default();
			Line = Line.child(div().w(px(*W)).flex_shrink_0().px(px(8.)).py(px(3.)).whitespace_nowrap().overflow_hidden().child(Cell));
		}
		Table = Table.child(Line);
	}
	div().id(Id).w_full().overflow_x_scroll().child(Table).into_any_element()

}

fn has_picture_to_ask(E: &Entry) -> bool {
	icons::has_thumbnail(E) || icons::has_own_icon(E)
}

fn pane_ask_px(E: &Entry, Want: u32) -> u32 {
	if icons::has_own_icon(E) { Want.min(256) } else { Want }
}

fn hold_between_same_kind(Shown: &Option<(PathBuf, Entry)>, Next: &Option<(PathBuf, Entry)>) -> bool {
	match (Shown, Next) {
		(Some((Old, A)), Some((New, B))) => {
			let Kind = icons::category(A);
			Kind == icons::category(B) && (Kind != Category::Image || Old != New
				|| (A.size == B.size && A.modified_ms == B.modified_ms && A.created_ms == B.created_ms))
		}
		_ => false,
	}
}

fn hold_generation(Dir: &Path, E: &Entry) -> u32 {
	if icons::category(E) == Category::Image { crate::image_cache::picture_generation(Dir, &E.name) } else { 0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TargetDecision {
	Same,
	Renamed,
	New,
}

fn target_decision(Shown: &Option<(PathBuf, Entry)>, Next: &Option<(PathBuf, Entry)>) -> TargetDecision {
	match (Shown, Next) {
		(Some((A, Ea)), Some((B, Eb))) if A == B && Ea.modified_ms == Eb.modified_ms && Ea.size == Eb.size
			&& (Ea.created_ms == Eb.created_ms || icons::category(Eb) != Category::Image) => {
			if Ea.shown() == Eb.shown() { TargetDecision::Same } else { TargetDecision::Renamed }
		}
		(None, None) => TargetDecision::Same,
		_ => TargetDecision::New,
	}
}

fn measured_again(Refreshed: bool, Decision: TargetDecision, Size: &Option<(PathBuf, Option<fw_win::foldersize::FolderSize>)>) -> Option<PathBuf> {

	if !Refreshed || Decision == TargetDecision::New {
		return None;
	}
	Size.as_ref().map(|(path, _)| path.clone())

}

impl Preview {
	pub fn new(Images: Entity<ImageCache>, Cx: &mut Context<Self>) -> Self {

		Cx.observe(&Images, |_, _, Cx| Cx.notify()).detach();
		Self {
			target: None,
			text: None,
			pdf: None,
			spans: None,
			folder_size: None,
			refreshed: false,
			media: None,
			_media_task: None,
			size_cancel: Default::default(),
			images: Images,
			_task: None,
			handlers: Default::default(),
			scroll: ScrollHandle::new(),
			host: None,
			occluded: false,
			window_hidden: false,
			_visibility_sub: None,
			large: false,
			ql_box: Default::default(),
			extra: None,
			_extra_task: None,
			player: None,
			resume: None,
			last_thumb: None,
			archive_copy: None,
			_archive_task: None,
			in_archive: false,
			archive_cancel: Default::default(),
			contents_cancel: Default::default(),
			fetching: false,
			play_wait: None,
			changed_at: std::time::Instant::now(),
			_hold_task: None,
			_autoplay_task: None,
			_picture_save: None,
			wide: None,
			trace: Default::default(),
			ts_video: None,
			pair: None,
			diff: None,
		}

	}

	pub fn set_pair(&mut self, Pair: Option<(PathBuf, PathBuf)>, Cx: &mut Context<Self>) {

		let Pair = Pair.filter(|_| Cx.global::<crate::settings::Settings>().preview_compare);
		if self.pair == Pair {
			return;
		}
		if self.diff.as_ref().is_some_and(|(Shown, _)| Some(Shown) != Pair.as_ref()) {
			self.diff = None;
		}
		self.pair = Pair;
		Cx.notify();

	}

	fn thumb_or_hold(&mut self, Dir: &Path, E: &Entry, Size: u32, Cx: &mut Context<Self>) -> Option<std::sync::Arc<RenderImage>> {

		let CopyDir = self
			.archive_copy
			.as_ref()
			.filter(|(p, _)| p.parent() == Some(Dir) && p.file_name().is_some_and(|N| N.to_string_lossy() == *E.name))
			.and_then(|(_, Real)| Real.parent().map(Path::to_path_buf));
		let Dir = CopyDir.as_deref().unwrap_or(Dir);
		let Wants = has_picture_to_ask(E);
		let Want = pane_ask_px(E, Size);
		if Wants {
			self.trace.asked(Want, true, self.last_thumb.is_some());
		}
		let Thumb = if Wants { self.images.update(Cx, |c, Cx| c.pane_picture(Dir, E, Want, Cx)) } else { None };
		match Thumb {
			Some(Im) => {
				self.trace.shown();
				self.last_thumb = Some((Im.clone(), hold_generation(Dir, E)));
				Some(Im)
			}
			None if Wants && self.changed_at.elapsed() < HOLD => {
				let (Picture, Generation) = self.last_thumb.as_ref()?;
				(*Generation == hold_generation(Dir, E)).then(|| Picture.clone())
			}
			None => None,
		}

	}

	fn render_large(&mut self, path: PathBuf, E: Entry, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		let p = Palette::for_window(Window);
		let Cat = self.effective_category(&path, &E);
		let Dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
		let Real = self.real_of(&path);
		let Pdf = self.own_pdf(Real.as_ref(), &E, p.hover, Cx);
		let Handler = Pdf.is_none() && !self.is_hidden() && Real.is_some() && self.wants_handler(&path, &E, Cx);
		let Text = self.text.as_ref().filter(|(Tp, _)| *Tp == path).map(|(_, T)| T.clone());
		let Playable = !Handler && self.playable(&path, &E);
		let Video = matches!(Cat, Category::Video);
		self.maybe_autoplay(&path, Cat, Playable, Real.as_ref(), Window, Cx);
		let VideoOn = Playable && Video && !self.is_hidden() && self.player.as_ref().is_some_and(|Pl| Pl.path == path && Pl.started);
		let Visual: AnyElement = if VideoOn {
			let Me = Cx.entity().downgrade();
			let Hp = path.clone();
			div()
				.size_full()
				.bg(gpui::black())
				.child(
					canvas(
						move |Bounds, Window, Cx| {
							let _ = Me.update(Cx, |Pv, Cx| Pv.place_video(Hp.clone(), Bounds, Window, Cx));
						},
						|_, _, _, _| {},
					)
					.size_full(),
				)
				.into_any_element()
		} else if let Some(Pages) = Pdf {
			Pages
		} else if Handler {
			let Me = Cx.entity().downgrade();
			let Hp = Real.unwrap_or_else(|| path.clone());
			div()
				.size_full()
				.child(
					canvas(
						move |Bounds, Window, Cx| {
							let _ = Me.update(Cx, |Pv, _| Pv.place_host(Hp.clone(), Bounds, Window));
						},
						|_, _, _, _| {},
					)
					.size_full(),
				)
				.into_any_element()
		} else if let Some(Text) = Text {
			self.hide_host();
			div()
				.id("ql-text")
				.size_full()
				.overflow_y_scroll()
				.p_4()
				.rounded(theme::RADIUS_SM)
				.bg(p.content_bg)
				.text_sm()
				.map(|D| match Text {
					PreviewText::Markdown(Doc) => Doc.in_pane(D, Window),
					PreviewText::Plain(T) if is_table(&E) => D.child(table_preview("ql-table", &T, &E.ext, &p)),
					PreviewText::Plain(T) => D.font_family("Cascadia Mono")
						.child(code_text(&T, self.spans.as_ref().filter(|(Sp, _)| *Sp == path).map(|(_, S)| S.as_ref()), Window, Cx)),
				})
				.into_any_element()
		} else {
			self.hide_host();
			let Thumb = self.thumb_or_hold(&Dir, &E, 1280, Cx);
			match Thumb {
				Some(Im) => {
					let S = Im.size(0);
					let (Iw, Ih) = ((S.width.0 as f32).max(1.), (S.height.0 as f32).max(1.));
					let (Bw, Bh) = self.ql_box.get();
					let K = (Bw / Iw).min(Bh / Ih);
					let K = if icons::has_own_icon(&E) { K.min(Window.scale_factor()) } else { K };
					let Me = Cx.entity().downgrade();
					div()
						.size_full()
						.flex()
						.items_center()
						.justify_center()
						.child(
							canvas(
								move |Bounds, _, Cx| {
									let B = (f32::from(Bounds.size.width), f32::from(Bounds.size.height));
									let _ = Me.update(Cx, |Pv, Cx| {
										if Pv.ql_box.get() != B {
											Pv.ql_box.set(B);
											Cx.notify();
										}
									});
								},
								|_, _, _, _| {},
							)
							.absolute()
							.size_full(),
						)
						.children((Bw > 0.).then(|| img(Im).w(px(Iw * K)).h(px(Ih * K))))
						.into_any_element()
				}
				None => div()
					.size_full()
					.flex()
					.items_center()
					.justify_center()
					.child(Icon::new(icons::icon_for(Cat)).size(px(160.)).text_color(theme::kind_color(Cat, p.dark)))
					.into_any_element(),
			}
		};
		let mut Facts = vec![icons::type_label(&E).to_string()];
		if !E.is_dir() {
			Facts.push(format::size(E.size));
		}
		if let Some((Mp, List)) = &self.media {
			if *Mp == path {
				Facts.extend(List.iter().take(2).map(|(_, V)| V.clone()));
			}
		}
		Facts.push(format::datetime(E.modified_ms));
		v_flex()
			.size_full()
			.gap_3()
			.child(div().flex_1().min_h_0().w_full().relative().overflow_hidden().child(div().absolute().inset_0().child(Visual)))
			.when(Playable, |c| c.child(self.render_player_bar(&p, Video, Cx)))
			.child(
				h_flex()
					.w_full()
					.gap_3()
					.items_baseline()
					.child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(crate::rtl::display_text(&E.name)))
					.child(div().text_sm().text_color(p.text_secondary).child(Facts.join(" · "))),
			)
			.into_any_element()

	}

	pub(super) fn is_hidden(&self) -> bool {
		host_hidden(self.occluded, self.window_hidden)
	}

	pub fn set_occluded(&mut self, Occluded: bool) {

		if Occluded && !self.occluded {
			self.hide_host();
			self._autoplay_task = None;
			if self.player.as_ref().is_some_and(|Pl| Pl.rect.is_some()) {
				self.stop_player();
			}
		}
		self.occluded = Occluded;

	}

	fn set_window_visible(&mut self, Visible: bool, Owner: Option<isize>, Cx: &mut Context<Self>) {

		let Hidden = !Visible;
		if self.window_hidden == Hidden {
			return;
		}
		self.window_hidden = Hidden;
		if Hidden {
			let HadHost = self.host.take().is_some();
			self._autoplay_task = None;
			if self.player.as_ref().is_some_and(|Pl| Pl.rect.is_some()) {
				self.stop_player_for(Owner);
			}
			if let Some(Owner) = Owner {
				fw_win::preview_host::hide_for_owner(Owner);
			} else if HadHost {
				fw_win::preview_host::detach_for_hide();
				fw_win::sta::run_preview(|_| fw_win::preview_host::hide());
			}
		} else {
			self.invalidate_host();
			Cx.notify();
		}

	}

	fn maybe_autoplay(&mut self, path: &Path, Cat: Category, Playable: bool, Real: Option<&PathBuf>, Window: &Window, Cx: &mut Context<Self>) {

		if !Playable
			|| !matches!(Cat, Category::Video)
			|| self.is_hidden()
			|| self.player.is_some()
			|| self._autoplay_task.is_some()
			|| Real.is_none()
			|| !Cx.global::<crate::settings::Settings>().preview_autoplay_video
		{
			return;
		}
		let Some(Owner) = Self::owner(Window) else { return };
		let TargetPath = path.to_path_buf();
		self._autoplay_task = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(80)).await;
			let _ = This.update(Cx, |Pv, Cx| {
				Pv._autoplay_task = None;
				if Pv.is_hidden() || Pv.player.is_some() {
					return;
				}
				if Pv.target.as_ref().is_some_and(|(p, _)| *p == TargetPath) && Pv.real_of(&TargetPath).is_some() {
					Pv.player_start(true, Owner, Cx);
				}
			});
		}));

	}

	pub fn invalidate_host(&mut self) {
		if let Some((_, R)) = &mut self.host {
			*R = [i32::MIN; 4];
		}
	}

	pub fn release_drive(&mut self, Letter: char, Cx: &mut Context<Self>) {
		if self.target.as_ref().is_some_and(|(p, _)| crate::workspace::on_drive(p, Letter)) {
			self.hide_host();
			self.set_target(None, Cx);
			Cx.notify();
		}
	}

	fn hide_host(&mut self) {
		if self.host.take().is_some() {
			fw_win::preview_host::detach_for_hide();
			fw_win::sta::run_preview(|_| fw_win::preview_host::hide());
		}
	}

	fn hide_host_for(&mut self, Owner: Option<isize>) {
		if self.host.take().is_some() {
			if let Some(Owner) = Owner {
				fw_win::preview_host::hide_for_owner(Owner);
			} else {
				fw_win::preview_host::detach_for_hide();
				fw_win::sta::run_preview(|_| fw_win::preview_host::hide());
			}
		}
	}

	fn stop_player(&mut self) {
		self.stop_player_for(None);
	}

	fn stop_player_for(&mut self, Owner: Option<isize>) {

		let Some(Pl) = self.player.take() else { return };
		if !Pl.started {
			return;
		}
		let InHost = Pl.in_host();
		if let Some(St) = Pl.state {
			match left_at(St.position, St.duration) {
				Some(At) => self.resume = Some((Pl.path, At, St.duration)),
				None if self.resume.as_ref().is_some_and(|R| R.0 == Pl.path) => self.resume = None,
				None => {}
			}
		}
		if !InHost {
			return;
		}
		if let Some(Owner) = Owner {
			fw_win::preview_host::hide_for_owner(Owner);
		} else {
			fw_win::preview_host::detach_for_hide();
			fw_win::sta::run_preview(|_| fw_win::preview_host::hide());
		}

	}

	fn real_of(&self, path: &Path) -> Option<PathBuf> {

		if !self.in_archive {
			return Some(path.to_path_buf());
		}
		self.archive_copy.as_ref().filter(|(V, _)| V == path).map(|(_, Real)| Real.clone())

	}

	fn fetch_copy(&mut self, path: PathBuf, Rest: Option<std::time::Duration>, Cx: &mut Context<Self>) {

		let Cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
		self.archive_cancel = Cancel.clone();
		self.fetching = true;
		self._archive_task = Some(Cx.spawn(async move |This, Cx| {
			if let Some(Rest) = Rest {
				Cx.background_executor().timer(Rest).await;
			}
			let P2 = path.clone();
			let Work = Cx.background_spawn(async move { crate::archive_view::real_copy_with(&P2, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed)) });
			let Real = Work.await;
			let _ = This.update(Cx, |V, Cx| V.copy_arrived(path, Real, Cx));
		}));

	}

	fn copy_arrived(&mut self, path: PathBuf, Real: Option<PathBuf>, Cx: &mut Context<Self>) {

		let Some(E) = self.target.as_ref().filter(|(T, _)| *T == path).map(|(_, E)| E.clone()) else { return };
		self.fetching = false;
		let Play = self.play_wait.take();
		Cx.notify();
		let Some(Real) = Real else { return };
		self.archive_copy = Some((path.clone(), Real.clone()));
		if is_rich(&E) {
			let Work = Cx.background_spawn(async move { preview_properties(&Real) });
			let p = path.clone();
			self._media_task = Some(Cx.spawn(async move |This, Cx| {
				let Props = Work.await;
				let _ = This.update(Cx, |V, Cx| {
					if V.target.as_ref().is_some_and(|(Tp, _)| *Tp == p) {
						V.media = Some((p, Props));
						Cx.notify();
					}
				});
			}));
		}
		if let Some((Video, Owner)) = Play {
			if self.is_hidden() || !self.wants_handler(&path, &E, Cx) {
				self.player_start(Video, Owner, Cx);
			}
		}

	}

	fn effective_category(&self, path: &Path, E: &Entry) -> Category {
		category_for_ts(path, E, self.ts_video.as_ref())
	}

	fn playable(&self, path: &Path, E: &Entry) -> bool {
		is_playable_entry(path, E, self.ts_video.as_ref())
	}

	fn owner(Window: &Window) -> Option<isize> {

		use raw_window_handle::{HasWindowHandle, RawWindowHandle};
		match HasWindowHandle::window_handle(Window).map(|H| H.as_raw()) {
			Ok(RawWindowHandle::Win32(H)) => Some(H.hwnd.get()),
			_ => None,
		}

	}

	fn screen_rect(Bounds: Bounds<Pixels>, Window: &Window) -> [i32; 4] {

		let Scale = Window.scale_factor();
		let Origin = Window.bounds().origin;
		[
			((f32::from(Origin.x) + f32::from(Bounds.origin.x)) * Scale).round() as i32,
			((f32::from(Origin.y) + f32::from(Bounds.origin.y)) * Scale).round() as i32,
			((f32::from(Origin.x) + f32::from(Bounds.origin.x + Bounds.size.width)) * Scale).round() as i32,
			((f32::from(Origin.y) + f32::from(Bounds.origin.y + Bounds.size.height)) * Scale).round() as i32,
		]

	}

	fn visible_screen_rect(Bounds: Bounds<Pixels>, Window: &Window) -> Option<[i32; 4]> {

		let Shown = visible_part(Bounds, Window)?;
		let R = Self::screen_rect(Shown, Window);
		(R[2] > R[0] && R[3] > R[1]).then_some(R)

	}

	fn player_toggle(&mut self, Video: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some((path, _)) = self.target.clone() else { return };
		let Some(Owner) = Self::owner(Window) else { return };
		if self.real_of(&path).is_none() {
			self.play_wait = Some((Video, Owner));
			if !self.fetching {
				self.fetch_copy(path, None, Cx);
			}
			Cx.notify();
			return;
		}
		self.player_start(Video, Owner, Cx);

	}

	fn player_start(&mut self, Video: bool, Owner: isize, Cx: &mut Context<Self>) {

		let Some((path, _)) = self.target.clone() else { return };
		let Some(Media) = self.real_of(&path) else { return };
		let ResumeAt = self.resume.as_ref().filter(|R| R.0 == path).map(|R| R.1);
		let Pl = self.player.get_or_insert_with(|| PlayerUi { path: path.clone(), started: false, video: None, mf: false, failed: false, rect: None, state: None, bar: Default::default(), resume_at: ResumeAt, _poll: None });
		if Video && !Pl.mf {
			if let Some(Player) = &Pl.video {
				Player.toggle();
			} else if !Pl.started {
				Pl.started = true;
				Pl.failed = false;
			}
			Cx.notify();
			return;
		}
		if Pl.state.is_some_and(|S| S.playing) {
			fw_win::sta::run_preview(|_| fw_win::preview_host::media_pause());
		} else if Pl.mf {
			let Rect = Pl.rect.map(host_rect);
			fw_win::preview_host::begin_show(Owner);
			fw_win::sta::run_preview(move |_| fw_win::preview_host::media_play(Owner, &Media, Rect));
		} else {
			Pl.started = true;
			let From = Pl.resume_at.take();
			fw_win::preview_host::begin_show(Owner);
			fw_win::sta::run_preview(move |_| fw_win::preview_host::media_play_from(Owner, &Media, None, From));
		}
		self.poll_host(Cx);
		Cx.notify();

	}

	fn poll_host(&mut self, Cx: &mut Context<Self>) {

		let Some(Pl) = self.player.as_mut() else { return };
		if Pl._poll.is_none() {
			Pl._poll = Some(Cx.spawn(async move |This, Cx| {
				let mut Idle = 0u32;
				loop {
					Cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
					let (Tx, Rx) = futures::channel::oneshot::channel();
					fw_win::sta::run_preview(move |_| {
						let _ = Tx.send(fw_win::preview_host::media_state());
					});
					let St = Rx.await.ok().flatten();
					Idle = if St.is_some_and(|S| S.playing) { 0 } else { Idle + 1 };
					let Alive = This.update(Cx, |Pv, Cx| {
						let Some(Pl) = Pv.player.as_mut() else { return false };
						if Pl.state != St {
							Pl.state = St;
							Cx.notify();
						}
						if Idle >= 8 {
							Pl._poll = None;
							return false;
						}
						true
					});
					if !matches!(Alive, Ok(true)) {
						break;
					}
				}
			}));
		}

	}

	fn place_video(&mut self, path: PathBuf, Bounds: Bounds<Pixels>, Window: &Window, Cx: &mut Context<Self>) {

		if self.is_hidden() || !Window.is_visible() {
			return;
		}
		let Some(R) = Self::visible_screen_rect(Bounds, Window) else {
			if self.player.as_ref().is_some_and(|p| p.path == path && p.started && p.rect.is_some()) {
				self.stop_player_for(Self::owner(Window));
			}
			return;
		};
		let Some(Owner) = Self::owner(Window) else { return };
		let Some(Media) = self.real_of(&path) else { return };
		let Some(Pl) = self.player.as_mut().filter(|p| p.path == path && p.started) else { return };
		let Before = Pl.rect.replace(R);
		if Before == Some(R) {
			return;
		}
		if Pl.mf {
			let Rect = host_rect(R);
			if Before.is_some() {
				fw_win::sta::run_preview(move |_| fw_win::preview_host::media_reposition(Rect));
				return;
			}
			let From = Pl.resume_at.take();
			fw_win::preview_host::begin_show(Owner);
			fw_win::sta::run_preview(move |_| fw_win::preview_host::media_play_from(Owner, &Media, Some(Rect), From));
			self.poll_host(Cx);
			return;
		}
		if let Some(Player) = &Pl.video {
			Player.reposition(R);
			return;
		}
		if Pl._poll.is_some() {
			return;
		}
		let Job = Cx.background_spawn(async move { RdVideo::prepare_preview(&Media, Owner, R) });
		Pl._poll = Some(Cx.spawn(async move |This, Cx| {
			let Result = Job.await;
			let Started = This.update(Cx, |Pv, Cx| {
				let Some(Pl) = Pv.player.as_mut().filter(|p| p.path == path && p.started) else { return false };
				let Some(Rect) = Pl.rect else { return false };
				let Player = match Result {
					Ok(Player) => Player,
					Err(E) => {
						Pl.fall_back(&E);
						Cx.notify();
						return false;
					}
				};
				Player.show_preview(Rect, Pl.resume_at.take());
				Pl.video = Some(Player);
				Cx.notify();
				true
			});
			if !matches!(Started, Ok(true)) {
				return;
			}
			loop {
				Cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
				let Alive = This.update(Cx, |Pv, Cx| {
					let Some(Pl) = Pv.player.as_mut().filter(|p| p.path == path) else { return false };
					let Some(Player) = &Pl.video else { return false };
					let State = Player.state();
					if let Some(E) = &State.error {
						Pl.resume_at = Some(State.position).filter(|At| *At > 0.0).or(Pl.resume_at);
						Pl.fall_back(E);
						Cx.notify();
						return false;
					}
					if State.closed {
						Pl.video_error("video window closed");
						Cx.notify();
						return false;
					}
					for Event in Player.take_events() {
						if matches!(Event, crate::look::viewers::rd_video::WindowEvent::Click) {
							Player.toggle();
						}
					}
					let St = fw_win::preview_host::MediaState { playing: State.playing, position: State.position, duration: State.duration };
					if Pl.state != Some(St) {
						Pl.state = Some(St);
						Cx.notify();
					}
					true
				});
				if !matches!(Alive, Ok(true)) {
					break;
				}
			}
		}));

	}

	fn render_player_bar(&self, p: &Palette, Video: bool, Cx: &mut Context<Self>) -> AnyElement {

		if Video && self.player.as_ref().is_some_and(|Pl| Pl.failed) {
			return div().text_sm().text_color(p.text_secondary).child(t!("Bu dosya oynatılamıyor")).into_any_element();
		}
		let Left = || {
			let (path, At, Len) = self.resume.as_ref()?;
			self.target.as_ref().is_some_and(|(T, _)| T == path).then_some(fw_win::preview_host::MediaState { playing: false, position: *At, duration: *Len })
		};
		let St = self.player.as_ref().and_then(|Pl| Pl.state).or_else(Left);
		let Playing = St.is_some_and(|S| S.playing);
		let (Pos, Dur) = St.map_or((0.0, 0.0), |S| (S.position, S.duration));
		let Frac = if Dur > 0.0 { (Pos / Dur).clamp(0.0, 1.0) as f32 } else { 0.0 };
		let Clock = |T: f64| {
			let T = T.max(0.0) as u64;
			if T >= 3600 { format!("{}:{:02}:{:02}", T / 3600, T / 60 % 60, T % 60) } else { format!("{}:{:02}", T / 60, T % 60) }
		};
		let KnownLen = self
			.media
			.as_ref()
			.filter(|(Mp, _)| self.target.as_ref().is_some_and(|(T, _)| T == Mp))
			.and_then(|(_, List)| List.iter().find(|(K, _)| *K == "Süre"))
			.and_then(|(_, V)| V.split(':').try_fold(0u64, |Acc, Part| Part.trim().parse::<u64>().ok().map(|N| Acc * 60 + N)))
			.map(|Secs| Secs as f64);
		let BarCell = self.player.as_ref().map(|Pl| Pl.bar.clone()).unwrap_or_default();
		let BarForClick = BarCell.clone();
		h_flex()
			.w_full()
			.h(px(36.))
			.gap_2()
			.items_center()
			.child(
				div()
					.id("pl-toggle")
					.size(px(32.))
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.rounded_full()
					.bg(p.accent)
					.cursor_pointer()
					.hover(|S| S.opacity(0.85))
					.child(Icon::new(if self.play_wait.is_some() { L::LoaderCircle } else if Playing { L::Pause } else { L::Play }).size(icon::MD).text_color(Hsla::white()))
					.on_click(Cx.listener(move |This, _, Window, Cx| This.player_toggle(Video, Window, Cx))),
			)
			.child(
				div()
					.id("pl-seek")
					.flex_1()
					.h(px(16.))
					.flex()
					.items_center()
					.cursor_pointer()
					.child(
						div()
							.w_full()
							.h(px(4.))
							.rounded_full()
							.bg(p.pressed)
							.child(div().h_full().rounded_full().bg(p.accent).w(relative(Frac))),
					)
					.child(
						canvas(
							move |Bounds, _, _| BarCell.set(Some(Bounds)),
							|_, _, _, _| {},
						)
						.absolute()
						.size_full(),
					)
					.on_mouse_down(
						MouseButton::Left,
						Cx.listener(move |This, E: &MouseDownEvent, _, Cx| {
							let Some(B) = BarForClick.get() else { return };
							let W = f32::from(B.size.width).max(1.0);
							let F = ((f32::from(E.position.x) - f32::from(B.origin.x)) / W).clamp(0.0, 1.0) as f64;
							if let Some(Pl) = This.player.as_mut().filter(|Pl| Pl.started) {
								if let Some(Player) = &Pl.video {
									Player.seek_fraction(F);
								} else if !Video || Pl.mf {
									fw_win::sta::run_preview(move |_| fw_win::preview_host::media_seek(F));
								}
								if let Some(St) = Pl.state.as_mut() {
									St.position = St.duration * F;
								}
								Cx.notify();
							}
						}),
					),
			)
			.child(
				div()
					.flex_shrink_0()
					.text_xs()
					.text_color(p.text_secondary)
					.child(format!("{} / {}", Clock(Pos), if Dur > 0.0 { Clock(Dur) } else { KnownLen.map_or_else(|| "–".to_string(), Clock) })),
			)
			.into_any_element()

	}

	fn own_pdf(&mut self, Real: Option<&PathBuf>, E: &Entry, Bg: Hsla, Cx: &mut Context<Self>) -> Option<AnyElement> {

		let Real = Real.filter(|_| own_pdf_for(Cx.global::<crate::settings::Settings>().preview_pdf_own, E))?;
		if self.pdf.as_ref().is_none_or(|(p, _)| p != Real) {
			let path = Real.clone();
			let Open = Cx.background_spawn(async move { crate::look::viewers::pdf::open_pdf(path, std::time::Duration::from_secs(120)) });
			let path = Real.clone();
			let _task = Cx.spawn(async move |This, Cx| {
				let Opened = Open.await;
				let _ = This.update(Cx, |V, Cx| {
					let Pages = crate::look::viewers::pdf::pane_view(Opened, Bg, Cx);
					V.pdf = Some((path, Pages.map_or(OwnPdf::Refused, OwnPdf::Shown)));
					Cx.notify();
				});
			});
			self.pdf = Some((Real.clone(), OwnPdf::Opening { _task }));
		}
		let Pages = match &self.pdf.as_ref()?.1 {
			OwnPdf::Refused => return None,
			OwnPdf::Opening { .. } => None,
			OwnPdf::Shown(Pages) => Some(Pages.clone()),
		};
		self.hide_host();
		Some(div().size_full().overflow_hidden().rounded(theme::RADIUS).bg(Bg).children(Pages).into_any_element())

	}

	fn wants_handler(&mut self, path: &Path, E: &Entry, Cx: &mut Context<Self>) -> bool {

		if E.is_dir() || E.is_cloud_placeholder() || matches!(icons::category(E), Category::Image) || is_text_like(E) {
			return false;
		}
		let Ext = E.ext.to_string();
		if Ext.is_empty() {
			return false;
		}
		if fw_win::design::is_design_ext(&Ext) && !matches!(Ext.as_str(), "ai" | "eps" | "epsf") {
			return false;
		}
		let Playable = self.playable(path, E);
		match self.handlers.get(&Ext) {
			Some(Some(fw_win::preview_host::HandlerLookup::Found(_))) => true,
			Some(_) => false,
			None => {
				self.handlers.insert(Ext.clone(), None);
				let p = path.to_path_buf();
				let Task = Cx.background_spawn(async move { fw_win::preview_host::lookup_handler(&p) });
				Cx.spawn(async move |This, Cx| {
					let Lookup = Task.await;
					let _ = This.update(Cx, |Pv, Cx| {
						let IsOk = matches!(Lookup, fw_win::preview_host::HandlerLookup::Found(_));
						let Notice = (!Playable)
							.then(|| REPORTED_BROKEN_HANDLERS.with(|R| broken_handler_notice(&Lookup, &mut R.borrow_mut())))
							.flatten();
						Pv.handlers.insert(Ext, Some(Lookup));
						if let Some((Title, Body)) = Notice {
							crate::status_center::start(Cx, Title, move |_| Err(anyhow::anyhow!(Body)));
						}
						if IsOk {
							Cx.notify();
						}
					});
				})
				.detach();
				false
			}
		}

	}

	fn place_host(&mut self, path: PathBuf, Bounds: Bounds<Pixels>, Window: &Window) {

		if self.is_hidden() || !Window.is_visible() {
			return;
		}
		let Some(R) = Self::visible_screen_rect(Bounds, Window) else {
			self.hide_host_for(Self::owner(Window));
			return;
		};
		if self.host.as_ref().is_some_and(|(p, Rr)| *p == path && *Rr == R) {
			return;
		}
		let Some(Owner) = Self::owner(Window) else { return };
		let SameFile = self.host.as_ref().is_some_and(|(p, _)| *p == path);
		self.host = Some((path.clone(), R));
		let Dark = Palette::for_window(Window).dark;
		#[cfg(windows)]
		let Rect = windows::Win32::Foundation::RECT { left: R[0], top: R[1], right: R[2], bottom: R[3] };
		#[cfg(not(windows))]
		let Rect = R;
		if SameFile {
			fw_win::sta::run_preview(move |_| fw_win::preview_host::reposition(Rect));
		} else {
			let Epoch = fw_win::preview_host::begin_show(Owner);
			fw_win::sta::run_preview(move |_| {
				let Colors = if Dark {
					fw_win::preview_host::Colors { background: 0x2B2B2B, text: 0xF0F0F0 }
				} else {
					fw_win::preview_host::Colors { background: 0xF9F9F9, text: 0x1B1B1B }
				};
				fw_win::preview_host::show_gen(Epoch, Owner, &path, Rect, &Colors);
			});
		}

	}

	fn property_rows(&self, path: &Path, E: &Entry, Cx: &App) -> Vec<(&'static str, String)> {

		let Waits = Cx.global::<crate::settings::Settings>().preview_folder_size_on_request && self.folder_size.as_ref().is_none_or(|(Fp, _)| Fp != path);
		let FolderSize = if E.is_dir() && !crate::archive_view::is_browsable_path(path) && !Waits {
			let OnDisk = Cx.global::<crate::settings::Settings>().folder_size_on_disk;
			Some(match &self.folder_size {
				Some((Fp, Some(Fs))) if Fp == path => {
					let Shown = if OnDisk { Fs.allocated.unwrap_or(Fs.bytes) } else { Fs.bytes };
					format!("{} · {} {}, {} {}", format::size(Shown), group(Fs.files), t!("dosya"), group(Fs.dirs), t!("klasör"))
				}
				_ => t!("Hesaplanıyor…").to_string(),
			})
		} else {
			None
		};
		let Media = self.media.as_ref().filter(|(Mp, _)| Mp == path).map_or(&[][..], |(_, List)| List.as_slice());
		item_property_rows(path, E, FolderSize, Media)

	}

	pub fn set_wide(&mut self, Wide: Option<(f32, f32)>, Cx: &mut Context<Self>) {
		if self.wide != Wide {
			self.wide = Wide;
			Cx.notify();
		}
	}

	pub fn listing_refreshed(&mut self) {
		self.refreshed = true;
	}

	pub fn set_target(&mut self, Target: Option<(PathBuf, Entry)>, Cx: &mut Context<Self>) {

		let Decision = target_decision(&self.target, &Target);
		if let Some(path) = measured_again(std::mem::take(&mut self.refreshed), Decision, &self.folder_size) {
			self.size_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
			self.start_folder_size(path, Cx);
		}
		match Decision {
			TargetDecision::Same => return,
			TargetDecision::Renamed => {
				if let (Some((_, Eb)), Some((_, Stored))) = (&Target, &mut self.target) {
					*Stored = Eb.clone();
				}
				Cx.notify();
				return;
			}
			TargetDecision::New => {}
		}
		if !hold_between_same_kind(&self.target, &Target) {
			self.last_thumb = None;
		} else if let (Some((_, Generation)), Some((path, entry))) = (&mut self.last_thumb, &Target)
			&& self.target.as_ref().is_some_and(|(Old, _)| Old != path)
			&& let Some(Dir) = path.parent()
		{
			*Generation = hold_generation(Dir, entry);
		}
		if should_reset_scroll(&self.target, &Target) {
			self.scroll.set_offset(point(px(0.), px(0.)));
		}
		self.target = Target;
		self.changed_at = std::time::Instant::now();
		if let Some((_, E)) = &self.target {
			self.trace.selected(&E.ext, E.size);
		}
		self._hold_task = self.last_thumb.as_ref().map(|_| Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(HOLD).await;
			let _ = This.update(Cx, |_, Cx| Cx.notify());
		}));
		self.stop_player();
		self.pdf = None;
		self._autoplay_task = None;
		self._task = None;
		self.ts_video = None;
		self.spans = None;
		self.media = None;
		self._media_task = None;
		self.extra = None;
		self._extra_task = None;
		self.contents_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
		self.archive_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
		self._archive_task = None;
		self.fetching = false;
		self.play_wait = None;
		let InArchive = self.target.as_ref().is_some_and(|(path, _)| path.ancestors().skip(1).any(|A| A.as_os_str().len() > 3 && crate::archive_view::is_browsable(A)));
		self.in_archive = InArchive;
		if let Some((path, E)) = &self.target {
			let p = path.clone();
			let Work: Option<Task<Option<Extra>>> = if E.is_cloud_placeholder() {
				None
			} else if E.is_dir() {
				let S = Cx.global::<crate::settings::Settings>();
				S.preview_folder_contents.then(|| {
					let Shown = fw_core::entry::Filter {
						show_hidden: S.show_hidden,
						show_system: S.show_system_files,
						dot_hidden: !S.show_dot_files,
						hide_names: crate::settings::hide_names(S),
						..Default::default()
					};
					let Stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
					self.contents_cancel = Stop.clone();
					Cx.background_spawn(async move {
						let Stopped = || Stop.load(std::sync::atomic::Ordering::Relaxed);
						let mut All = Vec::new();
						match crate::archive_view::split_inside(&p) {
							Some((Archive, _)) if crate::archive_view::password_gate(&Archive).is_some() => return None,
							Some((Archive, Inner)) => All = crate::archive_view::list_inside(&Archive, &Inner).ok()?,
							None if !p.is_dir() => return None,
							None => {
								fw_win::list_dir(&p, 512, &Stopped, &mut |B| All.extend(B)).ok()?;
							}
						}
						if Stopped() {
							return None;
						}
						let (Rows, Total) = folder_rows(All, &Shown);
						Some(Extra::Folder(Rows, Total))
					})
				})
			} else if crate::archive_view::is_browsable(path) {
				Some(Cx.background_spawn(async move {
					let All = crate::archive_view::list_inside(&p, Path::new("")).ok()?;
					let Total = All.len();
					let mut V: Vec<(String, bool, u64)> = All.into_iter().map(|E| (E.name.to_string(), E.is_dir(), E.size)).collect();
					V.sort_by(|A, B| B.1.cmp(&A.1).then_with(|| A.0.to_lowercase().cmp(&B.0.to_lowercase())));
					V.truncate(LISTED);
					Some(Extra::Archive(V, Total))
				}))
			} else if &*E.ext == "lnk" {
				Some(Cx.background_spawn(async move {
					let S = fw_win::shortcut::resolve(&p).ok()?;
					Some(Extra::Shortcut {
						target: S.target.to_string_lossy().into_owned(),
						args: S.args,
						dir: S.working_dir.to_string_lossy().into_owned(),
					})
				}))
			} else {
				None
			};
			if let Some(Work) = Work {
				let p = path.clone();
				self._extra_task = Some(Cx.spawn(async move |This, Cx| {
					let R = Work.await;
					let _ = This.update(Cx, |V, Cx| {
						if let Some(X) = R {
							V.extra = Some((p, X));
							Cx.notify();
						}
					});
				}));
			}
		}
		if let Some((path, E)) = &self.target {
			if is_rich(E) && !E.is_dir() && !E.is_cloud_placeholder() && !InArchive {
				let p = path.clone();
				let P2 = path.clone();
				let Work = Cx.background_spawn(async move { preview_properties(&P2) });
				self._media_task = Some(Cx.spawn(async move |This, Cx| {
					let Props = Work.await;
					let _ = This.update(Cx, |V, Cx| {
						if V.target.as_ref().is_some_and(|(Tp, _)| *Tp == p) {
							V.media = Some((p, Props));
							Cx.notify();
						}
					});
				}));
			}
		}
		self.size_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
		self.folder_size = None;
		if let Some((path, E)) = &self.target {
			let OnRequest = Cx.global::<crate::settings::Settings>().preview_folder_size_on_request;
			if E.is_dir() && !crate::archive_view::is_browsable_path(path) && !OnRequest {
				self.start_folder_size(path.clone(), Cx);
			}
		}
		if let Some((path, E)) = self.target.clone() {
			let Shown = icons::has_thumbnail(&E) || matches!(icons::category(&E), Category::Video | Category::Audio);
			if InArchive && !E.is_dir() && Shown {
				use crate::archive_view::PaneCopy;
				match crate::archive_view::pane_copy(E.size) {
					PaneCopy::AtOnce => self.fetch_copy(path.clone(), None, Cx),
					PaneCopy::Rested => self.fetch_copy(path.clone(), Some(crate::archive_view::PREVIEW_REST), Cx),
					PaneCopy::Asked => {}
				}
			}
		}
		let Dark = match crate::settings::theme_override() {
			crate::settings::ThemePref::Light => false,
			crate::settings::ThemePref::Dark | crate::settings::ThemePref::Black => true,
			crate::settings::ThemePref::System => matches!(Cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
		};
		if let Some((path, E)) = &self.target {
			if !E.is_dir() && E.ext.eq_ignore_ascii_case("ts") && E.size > 0 && !E.is_cloud_placeholder() && (!InArchive || E.size <= crate::archive_view::PREVIEW_EXTRACT_MAX) {
				let path = path.clone();
				let P2 = path.clone();
				let read = Cx.background_spawn(async move {
					let Real = if P2.exists() { Some(P2.clone()) } else { crate::archive_view::real_copy(&P2) };
					match Real {
						Some(R) if crate::video_thumb::is_video_file(&R) => (true, None, None),
						Some(R) => {
							let Text = read_text_head(&R).map(|T| fw_core::textload::break_long_lines(T, 1000usize));
							let Spans = Text.as_deref().and_then(|T| crate::look::viewers::text::syntax_highlight(&P2, T, Dark));
							(false, Text, Spans)
						}
						None => (false, None, None),
					}
				});
				self._task = Some(Cx.spawn(async move |This, Cx| {
					let (IsVideo, Text, Spans) = read.await;
					let _ = This.update(Cx, |V, Cx| {
						V.ts_video = Some((path.clone(), IsVideo));
						V.text = Text.map(|T| (path.clone(), PreviewText::Plain(T.into())));
						V.spans = Spans.map(|S| (path, std::sync::Arc::new(S)));
						Cx.notify();
					});
				}));
			} else if !E.is_dir() && is_text_like(E) && E.size > 0 && !E.is_cloud_placeholder() && (!InArchive || E.size <= crate::archive_view::PREVIEW_EXTRACT_MAX) {
				let path = path.clone();
				let P2 = path.clone();
				let Md = is_markdown(E);
				let read = Cx.background_spawn(async move {
					let Real = if P2.exists() { Some(P2.clone()) } else { crate::archive_view::real_copy(&P2) };
					Real.and_then(|R| read_text_head(&R)).map(|T| {
						if Md {
							(PreviewText::Markdown(crate::look::viewers::markdown::parse(&T)), None)
						} else {
							let T = fw_core::textload::break_long_lines(T, 1000usize);
							let Spans = crate::look::viewers::text::syntax_highlight(&P2, &T, Dark);
							(PreviewText::Plain(T.into()), Spans)
						}
					})
				});
				self._task = Some(Cx.spawn(async move |This, Cx| {
					let Text = read.await;
					let _ = This.update(Cx, |V, Cx| {
						let (Text, Spans) = match Text {
							Some((T, S)) => (Some(T), S),
							None => (None, None),
						};
						V.text = Text.map(|T| (path.clone(), T));
						V.spans = Spans.map(|S| (path, std::sync::Arc::new(S)));
						Cx.notify();
					});
				}));
			}
		}
		Cx.notify();

	}
}

impl Preview {
	fn start_folder_size(&mut self, path: PathBuf, Cx: &mut Context<Self>) {

		let Cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
		self.size_cancel = Cancel.clone();
		self.folder_size = Some((path.clone(), None));
		let p = path.clone();
		let Work = Cx.background_spawn(async move {
			let Cache = size_cache();
			Cache.get_or_compute(&p, &|| Cancel.load(std::sync::atomic::Ordering::Relaxed), &mut |_| {}).ok()
		});
		Cx.spawn(async move |This, Cx| {
			let R = Work.await;
			let _ = This.update(Cx, |V, Cx| {
				if let (Some((Cur, Slot)), Some(R)) = (V.folder_size.as_mut(), R) {
					if *Cur == path {
						*Slot = Some(R);
						Cx.notify();
					}
				}
			});
		})
		.detach();
		Cx.notify();

	}
}

fn media_value_is_machine_graph(Value: &str) -> bool {

	let Value = Value.trim_start();
	if Value.starts_with("Workflow:") || Value.starts_with("Prompt:") {
		return true;
	}
	Value.chars().count() > 200
		&& serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(Value).is_ok()

}

pub(crate) fn item_property_rows(
	path: &Path,
	E: &Entry,
	FolderSize: Option<String>,
	Media: &[(&'static str, String)],
) -> Vec<(&'static str, String)> {

	let Dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
	let mut Rows: Vec<(&'static str, String)> = vec![(t!("Tür"), icons::type_label(E).to_string())];
	if E.is_dir() && !crate::archive_view::is_browsable_path(path) {
		if let Some(Size) = FolderSize {
			Rows.push((t!("Boyut"), Size));
		}
	} else if !E.is_dir() {
		Rows.push((t!("Boyut"), size_and_bytes(E.size)));
	}
	for (Label, Value) in Media {
		if !media_value_is_machine_graph(Value) {
			Rows.push((crate::i18n::t(Label), Value.clone()));
		}
	}
	Rows.push((t!("Değiştirilme"), format::datetime(E.modified_ms)));
	Rows.push((t!("Oluşturulma"), format::datetime(E.created_ms)));
	Rows.push((t!("Konum"), Dir.to_string_lossy().replace('\\', "\\\u{200B}")));
	let mut Flags = Vec::new();
	if E.is_hidden() {
		Flags.push(t!("Gizli"));
	}
	if E.is_system() {
		Flags.push(t!("Sistem"));
	}
	if E.attrs & fw_core::attrs::READONLY != 0 {
		Flags.push(t!("Salt okunur"));
	}
	if E.is_cloud_placeholder() {
		Flags.push(t!("Yalnızca çevrimiçi"));
	}
	if E.is_symlink() {
		Flags.push(t!("Bağlantı"));
	}
	if !Flags.is_empty() {
		Rows.push((t!("Öznitelikler"), Flags.join(", ")));
	}
	Rows

}

fn code_text(Text: &SharedString, Spans: Option<&crate::look::viewers::text::Spans>, Window: &Window, Cx: &App) -> AnyElement {

	let Some(Spans) = Spans.filter(|S| !S.is_empty()) else {
		return fw_ui::text::plain_text(Text, Window, Cx);
	};
	if crate::rtl::has_rtl(Text) {
		return fw_ui::text::plain_text(Text, Window, Cx);
	}
	div()
		.w_full()
		.flex()
		.flex_col()
		.children(Text.lines().enumerate().map(|(I, Line)| {
			let Raw = Spans.get(I).cloned().unwrap_or_default();
			let (Line, Raw) = crate::look::viewers::text::expand_tabs(Line, &Raw);
			let Highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Raw
				.into_iter()
				.filter(|(R, _)| R.end <= Line.len() && Line.is_char_boundary(R.start) && Line.is_char_boundary(R.end))
				.map(|(R, c)| (R, HighlightStyle { color: Some(rgb(c).into()), ..Default::default() }))
				.collect();
			let Shown = if Line.is_empty() { " ".to_string() } else { Line };
			div().child(StyledText::new(Shown).with_highlights(Highlights)).into_any_element()
		}))
		.into_any_element()

}

fn read_text_head(path: &Path) -> Option<String> {

	use std::io::Read;
	let mut F = std::fs::File::open(path).ok()?;
	let mut Buf = vec![0u8; TEXT_LIMIT];
	let N = F.read(&mut Buf).ok()?;
	Buf.truncate(N);
	let S = if Buf.starts_with(&[0xFF, 0xFE]) {
		let U: Vec<u16> = Buf[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
		String::from_utf16_lossy(&U)
	} else if Buf.iter().take(4096).filter(|&&B| B == 0).count() > 2 {
		return None;
	} else {
		fw_win::encoding::decode_text(Buf.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&Buf))
	};
	Some(S.lines().take(400).collect::<Vec<_>>().join("\n"))

}

fn render_extra(p: &Palette, X: &Extra) -> AnyElement {
	render_extra_sized(p, X, false)
}

fn render_extra_sized(p: &Palette, X: &Extra, Tall: bool) -> AnyElement {
	match X {
		Extra::Archive(List, Total) | Extra::Folder(List, Total) => {
			let Title = if matches!(X, Extra::Folder(..)) { t!("Klasör içeriği") } else { t!("Arşiv içeriği") };
			let Rows = List.iter().map(|(Name, Dir, Size)| {
				h_flex()
					.gap_2()
					.items_center()
					.text_xs()
					.child(Icon::new(if *Dir { L::Folder } else { L::File }).size(icon::XS).text_color(p.text_secondary))
					.child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(crate::rtl::display_text(&Name)))
					.children((!*Dir).then(|| div().text_color(p.text_tertiary).child(format::size(*Size))))
			});
			v_flex()
				.id("pv-archive")
				.w_full()
				.when(!Tall, |D| D.max_h(px(300.)).flex_shrink_0())
				.when(Tall, |D| D.h_full())
				.overflow_y_scroll()
				.p_2()
				.gap_1()
				.rounded(theme::RADIUS_SM)
				.bg(p.tile_bg)
				.border_1()
				.border_color(p.border)
				.child(div().text_xs().text_color(p.text_secondary).child(format!("{Title} — {}", crate::i18n::items(*Total))))
				.children(Rows)
				.into_any_element()
		}
		Extra::Shortcut { target: Target, args: Args, dir: Dir } => v_flex()
			.w_full()
			.gap_1p5()
			.child(prop_row(p, t!("Hedef"), Target.replace('\\', "\\\u{200B}")))
			.when(!Args.is_empty(), |D| D.child(prop_row(p, t!("Bağımsız değişkenler"), Args.clone())))
			.when(!Dir.is_empty(), |D| D.child(prop_row(p, t!("Başlangıç yeri"), Dir.replace('\\', "\\\u{200B}"))))
			.into_any_element(),
	}
}

fn prop_row(p: &Palette, K: &'static str, V: String) -> impl IntoElement {
	h_flex()
		.w_full()
		.gap_2()
		.items_start()
		.text_xs()
		.child(div().w(px(92.)).flex_shrink_0().text_color(p.text_secondary).child(K))
		.child(div().flex_1().min_w_0().overflow_hidden().child(V))
}

impl Render for Preview {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if self._visibility_sub.is_none() {
			self.window_hidden = !Window.is_visible();
			self._visibility_sub = Some(Cx.observe_window_visibility(Window, |Pv, Visibility, Window, Cx| {
				Pv.set_window_visible(Visibility.is_visible(), Self::owner(Window), Cx);
			}));
		} else if Window.is_visible() {
			self.window_hidden = false;
		} else {
			self.set_window_visible(false, Self::owner(Window), Cx);
		}
		tips_frame(Window, Cx);
		let Some(Pair) = self.pair.clone() else { return self.render_pane(Window, Cx) };
		let p = Palette::for_window(Window);
		let Diff = self.diff.as_ref().map(|(_, V)| V.clone());
		let Body = match &Diff {
			Some(V) => {
				self.hide_host();
				V.clone().into_any_element()
			}
			None => {
				let Wide = self.wide;
				self.wide = Wide.map(|(W, H)| (W, (H - 36.0f32).max(0.)));
				let Body = self.render_pane(Window, Cx);
				self.wide = Wide;
				Body
			}
		};
		v_flex()
			.size_full()
			.child(self.pair_bar(Pair, Diff.is_some(), &p, Cx))
			.child(div().flex_1().min_h_0().child(Body))
			.into_any_element()

	}
}

impl Preview {
	fn pair_bar(&self, Pair: (PathBuf, PathBuf), Shown: bool, p: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Name = |X: &Path| X.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		let (Label, Words) =
			if Shown { (format!("{}  ↔  {}", Name(&Pair.0), Name(&Pair.1)), t!("Önizlemeye dön")) } else { (t!("2 dosya seçili").to_string(), t!("Karşılaştır")) };
		h_flex()
			.w_full()
			.flex_shrink_0()
			.h(px(36.0f32))
			.px_3()
			.gap_2()
			.items_center()
			.border_b_1()
			.border_color(p.divider)
			.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_sm().text_color(p.text_secondary).child(Label))
			.child(
				div()
					.id("pair-compare")
					.flex_shrink_0()
					.px_3()
					.py_1()
					.rounded(theme::RADIUS_SM)
					.bg(p.hover)
					.hover(|S| S.bg(p.pressed))
					.cursor_pointer()
					.text_sm()
					.child(Words)
					.on_click(Cx.listener(move |This, _, _, Cx| {
						if This.diff.take().is_none() {
							This.stop_player();
							let (Left, Right) = Pair.clone();
							let View = Cx.new(|Cx| crate::look::viewers::compare::CompareView::new(Left, Right, Cx));
							This.diff = Some((Pair.clone(), View));
						}
						Cx.notify();
					})),
			)
			.into_any_element()

	}

	fn set_picture_height(&mut self, H: f32, Cx: &mut Context<Self>) {

		let H = fw_core::previewpane::stored_picture_height(Some(H), fw_core::previewpane::PICTURE_DEFAULT_H);
		if Cx.global::<crate::settings::Settings>().preview_picture_height.is_some_and(|Cur| (Cur - H).abs() < 0.5) {
			return;
		}
		Cx.update_global::<crate::settings::Settings, _>(|S, _| S.preview_picture_height = Some(H));
		self._picture_save = Some(Cx.spawn(async move |_, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
			let _ = Cx.update(|Cx| {
				let Snapshot = Cx.global::<crate::settings::Settings>().clone();
				std::thread::spawn(move || Snapshot.save());
			});
		}));
		Cx.notify();

	}

	fn render_pane(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		let p = Palette::for_window(Window);
		let mut Col = v_flex().id("preview").size_full().p_3().gap_3().overflow_y_scroll().track_scroll(&self.scroll);
		let Some((path, E)) = self.target.clone() else {
			self.hide_host();
			return Col
				.items_center()
				.justify_center()
				.child(Icon::new(if self.wide.is_some() { L::PanelBottom } else { L::PanelRight }).size(px(32.)).text_color(p.text_tertiary))
				.child(div().text_sm().text_color(p.text_secondary).child(t!("Önizleme için bir öğe seçin")))
				.into_any_element();
		};
		if self.large {
			return self.render_large(path, E, Window, Cx);
		}
		if let Some(Size) = self.wide {
			return self.render_wide(path, E, Size, Window, Cx);
		}
		let Cat = self.effective_category(&path, &E);
		let Dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
		let Real = self.real_of(&path);
		let Pdf = self.own_pdf(Real.as_ref(), &E, p.hover, Cx);
		let Handler = Pdf.is_none() && !self.is_hidden() && Real.is_some() && self.wants_handler(&path, &E, Cx);
		let Playable = !Handler && self.playable(&path, &E);
		let Video = matches!(Cat, Category::Video);
		self.maybe_autoplay(&path, Cat, Playable, Real.as_ref(), Window, Cx);
		let VideoOn = Playable && Video && !self.is_hidden() && self.player.as_ref().is_some_and(|Pl| Pl.path == path && Pl.started);
		let Fill = !Cx.global::<crate::settings::Settings>().preview_details
			&& !self.text.as_ref().is_some_and(|(Tp, _)| *Tp == path)
			&& !self.extra.as_ref().is_some_and(|(Xp, _)| *Xp == path);
		let PictureDefault = if Handler || Pdf.is_some() { fw_core::previewpane::PICTURE_HANDLER_DEFAULT_H } else { fw_core::previewpane::PICTURE_DEFAULT_H };
		let PictureH = fw_core::previewpane::stored_picture_height(Cx.global::<crate::settings::Settings>().preview_picture_height, PictureDefault);
		let VisualBox: AnyElement = if VideoOn {
			let Me = Cx.entity().downgrade();
			let Hp = path.clone();
			div()
				.w_full()
				.h(px(if Fill { 232. } else { PictureH }))
				.flex_shrink_0()
				.rounded(theme::RADIUS)
				.bg(gpui::black())
				.child(
					canvas(
						move |Bounds, Window, Cx| {
							let _ = Me.update(Cx, |Pv, Cx| Pv.place_video(Hp.clone(), Bounds, Window, Cx));
						},
						|_, _, _, _| {},
					)
					.size_full(),
				)
				.into_any_element()
		} else if let Some(Pages) = Pdf {
			div().w_full().map(|D| if Fill { D.flex_1().min_h(px(232.)) } else { D.h(px(PictureH)).flex_shrink_0() }).child(Pages).into_any_element()
		} else if Handler {
			let Me = Cx.entity().downgrade();
			let Hp = Real.unwrap_or_else(|| path.clone());
			div()
				.w_full()
				.map(|D| if Fill { D.flex_1().min_h(px(232.)) } else { D.h(px(PictureH)) })
				.rounded(theme::RADIUS)
				.bg(p.hover)
				.child(
					canvas(
						move |Bounds, Window, Cx| {
							let _ = Me.update(Cx, |Pv, _| Pv.place_host(Hp.clone(), Bounds, Window));
						},
						|_, _, _, _| {},
					)
					.size_full(),
				)
				.into_any_element()
		} else {
			self.hide_host();
			let Want = {
				let St = Cx.global::<crate::settings::Settings>();
				let Logical = if St.preview_position.is_right() {
					St.preview_width.max(PictureH)
				} else {
					St.preview_height.max(St.preview_width)
				};
				pane_picture_px(Logical * Window.scale_factor())
			};
			let Thumb = self.thumb_or_hold(&Dir, &E, Want, Cx);
			let PreviewWinIcons = Cx.global::<crate::settings::Settings>().effective_windows_preview_icons().applies(E.is_dir());
			let WindowsIcon = if Thumb.is_none() && PreviewWinIcons && !icons::has_own_icon(&E) {
				self.images.update(Cx, |c, Cx| c.windows_icon(&Dir, &E, 256, Cx))
			} else {
				None
			};
			let ImageH = (PictureH - 12.).max(0.);
			let Visual: AnyElement = match (Thumb, WindowsIcon) {
				(Some(Im), _) => img(Im).w_full().map(|I| if Fill { I.h_full() } else { I.h(px(ImageH)) }).object_fit(ObjectFit::Contain).into_any_element(),
				(None, Some(icon)) => img(icon).size(px(128.)).object_fit(ObjectFit::Contain).into_any_element(),
				(None, None) if PreviewWinIcons => div().size(px(96.)).flex_shrink_0().into_any_element(),
				(None, None) => Icon::new(icons::icon_for(Cat)).size(px(96.)).text_color(theme::kind_color(Cat, p.dark)).into_any_element(),
			};
			div()
				.w_full()
				.map(|D| if Fill { D.flex_1().min_h(px(232.)) } else { D.h(px(PictureH)) })
				.flex()
				.items_center()
				.justify_center()
				.rounded(theme::RADIUS)
				.bg(p.hover)
				.child(Visual)
				.into_any_element()
		};
		let TextOnly = !Playable && !icons::has_thumbnail(&E) && self.text.as_ref().is_some_and(|(Tp, _)| *Tp == path);
		let ResizablePicture = !Fill && !TextOnly;
		Col = Col
			.when(!TextOnly, |c| {
				if !ResizablePicture {
					c.child(VisualBox)
				} else {
					c.child(
						div()
							.relative()
							.w_full()
							.flex_shrink_0()
							.on_drag_move(Cx.listener(|This, E: &DragMoveEvent<ResizePicture>, _, Cx| {
								let H = fw_core::previewpane::picture_height_from_drag(f32::from(E.event.position.y), f32::from(E.bounds.top()));
								This.set_picture_height(H, Cx);
							}))
							.child(VisualBox)
							.child(picture_resize_handle(&p)),
					)
				}
			})
			.when(Playable, |c| c.child(self.render_player_bar(&p, Video, Cx)))
			.child(
				div()
					.text_sm()
					.font_weight(FontWeight::SEMIBOLD)
					.child(crate::rtl::display_text(&E.name)),
			);

		if let Some((Tp, Text)) = &self.text {
			if *Tp == path {
				Col = Col.child(
					div()
						.id("preview-text")
						.w_full()
						.max_h(px(if TextOnly { 640. } else { 360. }))
						.overflow_y_scroll()
						.p_2()
						.rounded(theme::RADIUS_SM)
						.bg(p.tile_bg)
						.border_1()
						.border_color(p.border)
						.text_xs()
						.map(|D| match Text {
							PreviewText::Markdown(Doc) => Doc.in_pane(D, Window),
							PreviewText::Plain(T) if is_table(&E) => D.p_0().child(table_preview("pv-table", T, &E.ext, &p)),
							PreviewText::Plain(T) => D.font_family("Cascadia Mono").text_color(p.text_secondary)
								.child(code_text(T, self.spans.as_ref().filter(|(Sp, _)| *Sp == path).map(|(_, S)| S.as_ref()), Window, Cx)),
						}),
				);
			}
		}
		if let Some((Xp, X)) = &self.extra {
			if *Xp == path {
				Col = Col.child(render_extra(&p, X));
			}
		}

		let mut Props = v_flex().w_full().gap_1p5();
		for (K, V) in self.property_rows(&path, &E, Cx) {
			Props = Props.child(prop_row(&p, K, V));
		}
		let HashSection: Option<AnyElement> = if E.is_dir() {
			let Asked = self.folder_size.as_ref().is_some_and(|(Fp, _)| *Fp == path);
			(Cx.global::<crate::settings::Settings>().preview_folder_size_on_request && !Asked && !crate::archive_view::is_browsable_path(&path)).then(|| {
				let Path2 = path.clone();
				div()
					.id("folder-size-btn")
					.px_3()
					.py_1p5()
					.rounded(theme::RADIUS_SM)
					.bg(p.hover)
					.hover(|S| S.bg(p.pressed))
					.cursor_pointer()
					.text_sm()
					.child(t!("Boyutu hesapla"))
					.on_click(Cx.listener(move |This, _, _, Cx| This.start_folder_size(Path2.clone(), Cx)))
					.into_any_element()
			})
		} else if fw_win::sftp::is_sftp(&path) {
			None
		} else {
			let Path2 = path.clone();
			Some(
				div()
					.id("hash-btn")
					.px_3()
					.py_1p5()
					.rounded(theme::RADIUS_SM)
					.bg(p.hover)
					.hover(|S| S.bg(p.pressed))
					.cursor_pointer()
					.text_sm()
					.child(t!("Hash hesapla (MD5, SHA…)"))
					.on_click(Cx.listener(move |This, _, _, Cx| crate::properties_view::open_hashes(Path2.clone(), This.images.clone(), Cx)))
					.into_any_element(),
			)
		};
		if !Cx.global::<crate::settings::Settings>().preview_details {
			return self.with_scrollbar(Col.into_any_element());
		}
		self.with_scrollbar(Col.child(div().w_full().h(px(1.)).flex_shrink_0().bg(p.divider)).child(Props).children(HashSection).into_any_element())

	}
}

impl Preview {
	fn with_scrollbar(&self, Body: AnyElement) -> AnyElement {
		div()
			.relative()
			.size_full()
			.child(Body)
			.child(Scrollbar::vertical("preview-scrollbar", &self.scroll, crate::folder_view::scrollbar_mode()))
			.into_any_element()
	}
}

pub(crate) fn size_and_bytes(N: u64) -> String {

	let Short = format::size(N);
	if Short.starts_with(&format!("{N} ")) { Short } else { format!("{Short} ({} {})", group(N), t!("bayt")) }

}

pub(crate) fn group(N: u64) -> String {

	let Sep = if crate::i18n::is_tr() { '.' } else { ',' };
	let S = N.to_string();
	let mut Out = String::new();
	for (I, c) in S.chars().enumerate() {
		if I > 0 && (S.len() - I) % 3 == 0 {
			Out.push(Sep);
		}
		Out.push(c);
	}
	Out

}

thread_local! {
	static REPORTED_BROKEN_HANDLERS: std::cell::RefCell<std::collections::HashSet<String>> = std::cell::RefCell::new(std::collections::HashSet::new());
}

fn broken_handler_notice(
	Lookup: &fw_win::preview_host::HandlerLookup,
	Reported: &mut std::collections::HashSet<String>,
) -> Option<(String, String)> {

	use fw_win::preview_host::HandlerLookup;
	let (Ext, BodyTmpl) = match Lookup {
		HandlerLookup::EmptyKey { ext: Ext } => (
			Ext,
			t!("Windows'ta {ext} dosyaları için bir önizleme işleyicisi kaydı var ama içi boş. Bu dosyaları önizleyen programı onarmak veya yeniden yüklemek genellikle sorunu çözer."),
		),
		HandlerLookup::Unregistered { ext: Ext, .. } => (
			Ext,
			t!("Windows'ta {ext} dosyaları için bir önizleme işleyicisi kaydı var ama yüklü olmayan bir işleyiciyi gösteriyor. Bu dosyaları önizleyen programı onarmak veya yeniden yüklemek genellikle sorunu çözer."),
		),
		HandlerLookup::Found(_) | HandlerLookup::None => return None,
	};
	let Lower = Ext.trim_start_matches('.').to_ascii_lowercase();
	if Lower.is_empty() || !Reported.insert(Lower.clone()) {
		return None;
	}
	let Upper = Lower.to_ascii_uppercase();
	let Dotted = format!(".{Lower}");
	let Title = t!("{ext} önizlemesi kullanılamıyor").replace("{ext}", &Upper);
	let Body = BodyTmpl.replace("{ext}", &Dotted);
	Some((Title, Body))

}

#[cfg(windows)]
static NEXT_TIP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[cfg(windows)]
thread_local! {
	static CLEAR_TIPS: std::cell::RefCell<ClearTips> = std::cell::RefCell::new(ClearTips::default());
}

#[cfg(windows)]
pub fn clear_of_preview(Tip: AnyView, Cx: &mut App) -> AnyView {

	let Id = NEXT_TIP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	Cx.new(|_| ClearTip { tip: Tip, id: Id }).into()

}

#[cfg(not(windows))]
pub fn clear_of_preview(Tip: AnyView, _cx: &mut App) -> AnyView {
	Tip
}

#[cfg(windows)]
struct ClearTip {
	tip: AnyView,
	id: u64,
}

#[cfg(windows)]
impl Render for ClearTip {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {

		use fw_ui::tokens::tooltip::INSET;
		let Id = self.id;
		div().relative().child(self.tip.clone()).child(
			canvas(|_, _, _| (), move |Bounds, _, Window, _| {
				let (Win, At) = (Window.window_handle().window_id().as_u64(), screen_rect(Bounds, Window));
				with_tips(|T| T.painted(Id, Win, At));
			})
			.absolute()
			.top(INSET)
			.left(INSET)
			.right(INSET)
			.bottom(INSET),
		)

	}
}

#[cfg(windows)]
impl Drop for ClearTip {
	fn drop(&mut self) {

		let Id = self.id;
		with_tips(|T| T.gone(Id));

	}
}

#[cfg(windows)]
fn tips_frame(Window: &Window, Cx: &mut App) {

	let Win = Window.window_handle().window_id().as_u64();
	let Some(Frame) = CLEAR_TIPS.with(|T| T.borrow_mut().frame(Win)) else { return };
	Cx.defer(move |_| with_tips(|T| T.sweep(Win, Frame)));

}

#[cfg(not(windows))]
fn tips_frame(_window: &Window, _cx: &mut App) {}

#[cfg(windows)]
fn screen_rect(Bounds: Bounds<Pixels>, Window: &Window) -> windows::Win32::Foundation::RECT {

	let Scale = Window.scale_factor();
	let Origin = Window.bounds().origin;
	let X = |V: Pixels| ((f32::from(Origin.x) + f32::from(V)) * Scale).round() as i32;
	let Y = |V: Pixels| ((f32::from(Origin.y) + f32::from(V)) * Scale).round() as i32;
	windows::Win32::Foundation::RECT { left: X(Bounds.origin.x), top: Y(Bounds.origin.y), right: X(Bounds.right()), bottom: Y(Bounds.bottom()) }

}

#[cfg(windows)]
fn with_tips(F: impl FnOnce(&mut ClearTips)) {

	let Some(Holes) = CLEAR_TIPS.with(|T| {
		let mut T = T.borrow_mut();
		F(&mut T);
		T.changed()
	}) else {
		return;
	};
	if fw_win::preview_host::host_exists() {
		fw_win::sta::run_preview(move |_| fw_win::preview_host::set_holes(Holes));
	}

}

#[cfg(windows)]
#[derive(Default)]
struct ClearTips {
	tips: Vec<(u64, u64, u64, windows::Win32::Foundation::RECT)>,
	frames: Vec<(u64, u64)>,
	sent: Vec<windows::Win32::Foundation::RECT>,
}

#[cfg(windows)]
impl ClearTips {
	fn painted(&mut self, Id: u64, Win: u64, At: windows::Win32::Foundation::RECT) {

		let Frame = self.frames.iter().find(|(W, _)| *W == Win).map_or(0, |(_, F)| *F);
		self.tips.retain(|T| T.0 != Id);
		self.tips.push((Id, Win, Frame, At));

	}

	fn gone(&mut self, Id: u64) {
		self.tips.retain(|T| T.0 != Id);
	}

	fn frame(&mut self, Win: u64) -> Option<u64> {

		let I = match self.frames.iter().position(|(W, _)| *W == Win) {
			Some(I) => I,
			None => {
				self.frames.push((Win, 0));
				self.frames.len() - 1
			}
		};
		self.frames[I].1 += 1;
		self.tips.iter().any(|T| T.1 == Win).then_some(self.frames[I].1)

	}

	fn sweep(&mut self, Win: u64, Frame: u64) {
		self.tips.retain(|T| T.1 != Win || T.2 == Frame);
	}

	fn changed(&mut self) -> Option<Vec<windows::Win32::Foundation::RECT>> {

		let Holes: Vec<_> = self.tips.iter().map(|T| T.3).collect();
		(Holes != self.sent).then(|| {
			self.sent = Holes.clone();
			Holes
		})

	}
}

#[cfg(all(test, windows))]
mod clear_tip_tests {
	use super::ClearTips;
	use windows::Win32::Foundation::RECT;

	#[test]
	fn a_hole_closes_after_the_first_frame_without_its_tooltip() {

		let R = RECT { left: 10, top: 20, right: 110, bottom: 50 };
		let mut T = ClearTips::default();
		assert_eq!(T.frame(1), None, "no tooltip: nothing to look after");
		T.painted(7, 1, R);
		assert_eq!(T.changed(), Some(vec![R]));
		let F = T.frame(1).unwrap();
		T.painted(7, 1, R);
		T.sweep(1, F);
		assert_eq!(T.changed(), None);
		let G = T.frame(2);
		assert_eq!(G, None);
		let F = T.frame(1).unwrap();
		T.sweep(1, F);
		assert_eq!(T.changed(), Some(vec![]));
		T.painted(8, 1, R);
		T.gone(8);
		assert_eq!(T.changed(), None);

	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn a_pdf_is_drawn_here_only_with_the_setting() {

		let entry = |Name: &str| fw_core::Entry::new(Name, fw_core::EntryKind::File, 4096, 0, 0, 0);
		assert!(super::own_pdf_for(true, &entry("a.pdf")) && super::own_pdf_for(true, &entry("A.PDF")));
		assert!(!super::own_pdf_for(false, &entry("a.pdf")));
		assert!(!super::own_pdf_for(true, &entry("a.docx")));
		let Cloud = fw_core::Entry { attrs: 0x0040_0000, ..entry("a.pdf") };
		assert!(Cloud.is_cloud_placeholder() && !super::own_pdf_for(true, &Cloud));

	}

	#[test]
	fn a_folders_contents_are_listed_as_the_file_list_shows_them() {

		use fw_core::entry::Filter;
		use fw_core::{Entry, EntryKind};
		let File = |Name: &str, Attrs: u32| Entry { attrs: Attrs, ..Entry::new(Name, EntryKind::File, 7, 0, 0, 0) };
		let All = vec![File("file10.txt", 0), File("file9.txt", 0), File("secret.txt", 0x2), Entry::new("Work", EntryKind::Dir, 0, 0, 0, 0x10), Entry::new("archive", EntryKind::Dir, 0, 0, 0, 0x10)];
		let Names = |F: &Filter| super::folder_rows(All.clone(), F).0.into_iter().map(|R| R.0).collect::<Vec<_>>();
		assert_eq!(Names(&Filter::default()), ["archive", "Work", "file9.txt", "file10.txt"]);
		assert_eq!(Names(&Filter { show_hidden: true, ..Filter::default() }), ["archive", "Work", "file9.txt", "file10.txt", "secret.txt"]);
		let (Rows, Total) = super::folder_rows((0..500).map(|I| File(&format!("{I}"), 0)).collect(), &Filter::default());
		assert_eq!((Rows.len(), Total), (super::LISTED, 500), "the count is of all of them");
		assert_eq!(super::folder_rows(Vec::new(), &Filter::default()).1, 0);
		assert!(!crate::settings::Settings::default().preview_folder_contents, "off by default");

	}

	#[test]
	fn a_small_size_is_not_said_twice() {

		let Small = super::size_and_bytes(14);
		assert!(!Small.contains('('), "{Small}");
		let Big = super::size_and_bytes(2_516_582);
		assert!(Big.contains('(') && Big.contains(&super::group(2_516_582)), "{Big}");

	}

	use super::{item_property_rows, left_at};
	use fw_core::{Entry, EntryKind};
	use std::path::Path;

	#[test]
	fn a_file_stopped_part_way_goes_on_from_there_and_one_at_either_end_starts_over() {

		assert_eq!(left_at(95.5, 240.0), Some(95.5));
		assert_eq!(left_at(1.0, 240.0), None, "it had hardly begun");
		assert_eq!(left_at(239.0, 240.0), None, "it was at its end");
		assert_eq!(left_at(240.0, 240.0), None);
		assert_eq!(left_at(30.0, 0.0), None, "a length that is not known yet");

	}

	#[test]
	fn the_pane_shows_every_type_directlook_shows_as_text() {

		let entry = |Ext: &str| Entry::new(format!("a.{Ext}").as_str(), EntryKind::File, 10, 0, 0, 0);
		for Ext in crate::look::viewers::text::EXTENSIONS {
			assert!(super::is_text_like(&entry(Ext)), "{Ext}");
		}
		for Ext in ["exe", "docx", "png", "zip", "mp4"] {
			assert!(!super::is_text_like(&entry(Ext)), "{Ext}");
		}

	}

	#[test]
	fn folder_properties_include_size_only_when_already_known() {

		let entry = Entry::new("folder", EntryKind::Dir, 0, 0, 0, 0);
		let path = Path::new(r"C:\parent\folder");
		let Rows = item_property_rows(path, &entry, None, &[]);
		assert_eq!(Rows.len(), 4);

		let Rows = item_property_rows(path, &entry, Some("measured size".into()), &[]);
		assert_eq!(Rows.len(), 5);
		assert!(Rows.iter().any(|(_, value)| value == "measured size"));

	}

	#[test]
	fn file_properties_include_size_and_media_facts() {

		let entry = Entry::new("photo.jpg", EntryKind::File, 1024, 0, 0, 0);
		let Media = [("Dimensions", "1920 x 1080".to_string())];
		let Rows = item_property_rows(Path::new(r"C:\parent\photo.jpg"), &entry, None, &Media);
		assert_eq!(Rows.len(), 6);
		assert!(Rows.iter().any(|(_, value)| value == "1920 x 1080"));

	}

	#[test]
	fn machine_graph_metadata_stays_out_of_the_preview_pane() {

		let entry = Entry::new("picture.png", EntryKind::File, 1024, 0, 0, 0);
		let LongGraph = format!("{{\"node\":\"{}\"}}", "x".repeat(220));
		let Media = [
			("Title", "Workflow: {\"1\":{}}".to_string()),
			("Comment", "Prompt: {\"2\":{}}".to_string()),
			("Title", LongGraph),
			("Title", "A quiet evening".to_string()),
		];
		let Rows = item_property_rows(Path::new(r"C:\parent\picture.png"), &entry, None, &Media);
		assert!(Rows.iter().any(|(_, value)| value == "A quiet evening"));
		assert!(!Rows.iter().any(|(_, value)| value.starts_with("Workflow:")));
		assert!(!Rows.iter().any(|(_, value)| value.starts_with("Prompt:")));
		assert!(!Rows.iter().any(|(_, value)| value.chars().count() > 200));

	}

	#[test]
	fn broken_handler_notice_reports_each_broken_extension_once() {

		use fw_win::preview_host::HandlerLookup;
		use std::collections::HashSet;

		let mut Reported = HashSet::new();
		assert_eq!(super::broken_handler_notice(&HandlerLookup::None, &mut Reported), None);
		assert!(Reported.is_empty());

		let EmptyPdf = HandlerLookup::EmptyKey { ext: "pdf".into() };
		let First = super::broken_handler_notice(&EmptyPdf, &mut Reported);
		assert!(First.is_some());
		let (Title, Body) = First.unwrap();
		assert!(Title.contains("PDF"), "{Title}");
		assert!(Body.contains(".pdf"), "{Body}");

		assert_eq!(super::broken_handler_notice(&HandlerLookup::EmptyKey { ext: "PDF".into() }, &mut Reported), None);
		assert_eq!(
			super::broken_handler_notice(
				&HandlerLookup::Unregistered { ext: "pdf".into(), clsid: "{00000000-0000-0000-0000-000000000000}".into() },
				&mut Reported,
			),
			None
		);

		let UnregDocx = HandlerLookup::Unregistered { ext: "docx".into(), clsid: "{00000000-0000-0000-0000-000000000000}".into() };
		let Second = super::broken_handler_notice(&UnregDocx, &mut Reported);
		assert!(Second.is_some());
		let (Title, Body) = Second.unwrap();
		assert!(Title.contains("DOCX"), "{Title}");
		assert!(Body.contains(".docx"), "{Body}");
		assert_eq!(super::broken_handler_notice(&UnregDocx, &mut Reported), None);

	}

	#[test]
	fn a_picture_stands_in_only_for_the_next_file_of_its_kind() {

		use std::path::PathBuf;
		let File = |Name: &str| Some((PathBuf::from(Name), Entry::new(Name, EntryKind::File, 64, 0, 0, 0)));
		let Video = File("clip.mp4");
		let Photo = File("one.jpg");
		let Pdf = File("page.pdf");
		assert!(!super::hold_between_same_kind(&Video, &Pdf));
		assert!(!super::hold_between_same_kind(&Video, &Photo));
		assert!(!super::hold_between_same_kind(&Photo, &Video));
		assert!(!super::hold_between_same_kind(&Photo, &Pdf));
		assert!(!super::hold_between_same_kind(&Photo, &None));
		assert!(super::hold_between_same_kind(&Photo, &File("two.png")));
		assert!(super::hold_between_same_kind(&Photo, &File("two.jpg")));
		assert!(super::hold_between_same_kind(&Photo, &File("other/one.jpg")));
		assert!(super::hold_between_same_kind(&Photo, &Photo));
		let Changed = |Size, Time| Some((PathBuf::from("one.jpg"), Entry::new("one.jpg", EntryKind::File, Size, Time, 0, 0)));
		assert!(!super::hold_between_same_kind(&Photo, &Changed(65, 0)));
		assert!(!super::hold_between_same_kind(&Photo, &Changed(64, 1)));
		let mut Replaced = Photo.clone();
		Replaced.as_mut().unwrap().1.created_ms = 1;
		assert!(!super::hold_between_same_kind(&Photo, &Replaced));
		assert_eq!(super::target_decision(&Photo, &Replaced), super::TargetDecision::New);
		assert!(super::hold_between_same_kind(&Video, &File("other.mkv")));

	}

	#[test]
	fn refreshing_a_photo_expires_its_hold() {

		let Dir = std::path::PathBuf::from("preview-hold-refresh");
		let File = |Name: &str| Some((Dir.join(Name), Entry::new(Name, EntryKind::File, 64, 0, 0, 0)));
		let Photo = File("one.jpg");
		let Video = File("clip.mp4");
		let Generation = |Item: &Option<(std::path::PathBuf, Entry)>| super::hold_generation(&Dir, &Item.as_ref().unwrap().1);
		#[cfg(windows)]
		{
			let Other = File("two.jpg");
			let Previous = Generation(&Other);
			fw_win::thumbs::refresh_named_pictures(&Dir, &["one.jpg".into()]);
			assert_ne!(Generation(&Photo), Previous);
			assert_eq!(Generation(&Other), Previous);
			assert!(super::hold_between_same_kind(&Photo, &Other));
		}
		let Before = Generation(&Photo);
		fw_win::thumbs::refresh_pictures_of(&Dir);
		assert_ne!(Before, Generation(&Photo));
		assert_eq!(Generation(&Video), 0);

	}

	#[test]
	fn ts_preview_distinguishes_typescript_from_mpeg_stream() {

		let Code = Entry::new("app.ts", EntryKind::File, 64, 0, 0, 0);
		let CodePath = Path::new(r"C:\src\app.ts");
		assert_eq!(super::category_for_ts(CodePath, &Code, None), super::Category::Code);
		assert!(!super::is_playable_entry(CodePath, &Code, None));
		let TsCode = (CodePath.to_path_buf(), false);
		assert_eq!(super::category_for_ts(CodePath, &Code, Some(&TsCode)), super::Category::Code);
		assert!(!super::is_playable_entry(CodePath, &Code, Some(&TsCode)));

		let Stream = Entry::new("clip.ts", EntryKind::File, 188 * 3, 0, 0, 0);
		let StreamPath = Path::new(r"C:\video\clip.ts");
		let TsVid = (StreamPath.to_path_buf(), true);
		assert_eq!(super::category_for_ts(StreamPath, &Stream, Some(&TsVid)), super::Category::Video);
		assert!(super::is_playable_entry(StreamPath, &Stream, Some(&TsVid)));

	}

	#[test]
	fn the_pane_asks_for_a_programs_and_shortcuts_own_icon_at_256_px() {

		use super::{has_picture_to_ask, pane_ask_px};
		let File = |Name: &str| Entry::new(Name, EntryKind::File, 0, 0, 0, 0);
		for Name in ["setup.exe", "tool.scr", "Game.lnk", "docs.url"] {
			let E = File(Name);
			assert!(has_picture_to_ask(&E), "{Name}: its icon is its own picture");
			assert_eq!(pane_ask_px(&E, 1280), 256, "{Name}: asked at Windows' largest icon, not at the box");
		}
		let Photo = File("photo.jpg");
		assert!(has_picture_to_ask(&Photo));
		assert_eq!(pane_ask_px(&Photo, 384), 384);
		for E in [File("lib.dll"), File("data.msi"), File("notes.txt"), Entry::new("setup.exe", EntryKind::Dir, 0, 0, 0, 0x10)] {
			assert!(!has_picture_to_ask(&E), "{}", E.name);
			assert_eq!(pane_ask_px(&E, 384), 384, "{}", E.name);
		}

	}

	#[test]
	fn a_renamed_entry_at_the_same_path_refreshes_instead_of_reloading() {

		use super::{TargetDecision, target_decision};
		use std::path::PathBuf;
		let path = PathBuf::from(r"C:\media\name1.mp4");
		let Shown = Some((path.clone(), Entry::new("name0.mp4", EntryKind::File, 4096, 100, 0, 0)));
		let Renamed = Some((path.clone(), Entry::new("name1.mp4", EntryKind::File, 4096, 100, 0, 0)));
		assert_eq!(target_decision(&Shown, &Renamed), TargetDecision::Renamed);
		let mut Stored = Shown.clone();
		if let (Some((_, Eb)), Some((_, Slot))) = (&Renamed, &mut Stored) {
			*Slot = Eb.clone();
		}
		assert_eq!(Stored.unwrap().1.name.as_ref(), "name1.mp4");
		let Again = Some((path.clone(), Entry::new("name2.mp4", EntryKind::File, 4096, 100, 0, 0)));
		let mut Stored = Some((path.clone(), Entry::new("name1.mp4", EntryKind::File, 4096, 100, 0, 0)));
		assert_eq!(target_decision(&Stored, &Again), TargetDecision::Renamed);
		if let (Some((_, Eb)), Some((_, Slot))) = (&Again, &mut Stored) {
			*Slot = Eb.clone();
		}
		assert_eq!(Stored.unwrap().1.name.as_ref(), "name2.mp4");
		let Same = Some((path.clone(), Entry::new("name1.mp4", EntryKind::File, 4096, 100, 0, 0)));
		assert_eq!(target_decision(&Same, &Same), TargetDecision::Same);
		let Grown = Some((path.clone(), Entry::new("name1.mp4", EntryKind::File, 8192, 100, 0, 0)));
		assert_eq!(target_decision(&Same, &Grown), TargetDecision::New);
		let Other = Some((PathBuf::from(r"C:\media\other.mp4"), Entry::new("other.mp4", EntryKind::File, 4096, 100, 0, 0)));
		assert_eq!(target_decision(&Same, &Other), TargetDecision::New);
		assert_eq!(target_decision(&None, &None), TargetDecision::Same);

	}

	#[test]
	fn a_refresh_measures_the_shown_folder_again_though_the_item_is_the_same() {

		use super::{TargetDecision, measured_again};
		use fw_win::foldersize::FolderSize;
		use std::path::PathBuf;
		let Dir = PathBuf::from(r"C:\work\data");
		let Measured = Some((Dir.clone(), Some(FolderSize { bytes: 1000, files: 1, dirs: 1, allocated: None })));
		assert_eq!(measured_again(true, TargetDecision::Same, &Measured), Some(Dir.clone()));
		assert_eq!(measured_again(true, TargetDecision::Renamed, &Measured), Some(Dir.clone()));
		assert_eq!(measured_again(true, TargetDecision::Same, &Some((Dir.clone(), None))), Some(Dir));
		assert_eq!(measured_again(false, TargetDecision::Same, &Measured), None);
		assert_eq!(measured_again(true, TargetDecision::New, &Measured), None);
		assert_eq!(measured_again(true, TargetDecision::Same, &None), None);

	}

	#[test]
	fn host_stays_hidden_while_window_is_minimized_even_when_pane_is_uncovered() {

		assert!(!super::host_hidden(false, false));
		assert!(super::host_hidden(true, false));
		assert!(super::host_hidden(false, true));
		assert!(super::host_hidden(true, true));

	}

	#[test]
	fn clipped_bounds_hides_scrolled_off_previews_and_clips_partial_overflow() {

		use gpui::{Bounds, point, px, size};
		let Pane = Bounds::new(point(px(688.), px(142.)), size(px(243.), px(474.)));

		let Inside = Bounds::new(point(px(700.), px(154.)), size(px(219.), px(420.)));
		assert_eq!(super::clipped_bounds(Inside, Pane), Some(Inside));

		let ScrolledUp = Bounds::new(point(px(700.), px(20.)), size(px(219.), px(420.)));
		assert_eq!(
			super::clipped_bounds(ScrolledUp, Pane),
			Some(Bounds::new(point(px(700.), px(142.)), size(px(219.), px(298.)))),
		);

		let PastBottom = Bounds::new(point(px(700.), px(500.)), size(px(219.), px(232.)));
		assert_eq!(
			super::clipped_bounds(PastBottom, Pane),
			Some(Bounds::new(point(px(700.), px(500.)), size(px(219.), px(116.)))),
		);

		let AbovePane = Bounds::new(point(px(700.), px(-300.)), size(px(219.), px(420.)));
		assert_eq!(super::clipped_bounds(AbovePane, Pane), None);

		let TouchingTop = Bounds::new(point(px(700.), px(-278.)), size(px(219.), px(420.)));
		assert_eq!(super::clipped_bounds(TouchingTop, Pane), None);
		let BelowPane = Bounds::new(point(px(700.), px(620.)), size(px(219.), px(232.)));
		assert_eq!(super::clipped_bounds(BelowPane, Pane), None);
		let Empty = Bounds::new(point(px(700.), px(200.)), size(px(0.), px(100.)));
		assert_eq!(super::clipped_bounds(Empty, Pane), None);

	}

	#[test]
	fn switching_to_another_file_resets_preview_scroll_while_refreshing_the_same_path_keeps_it() {

		use std::path::PathBuf;
		let A = Some((PathBuf::from(r"C:\docs\a.pdf"), Entry::new("a.pdf", EntryKind::File, 100, 1, 0, 0)));
		let AGrown = Some((PathBuf::from(r"C:\docs\a.pdf"), Entry::new("a.pdf", EntryKind::File, 200, 2, 0, 0)));
		let B = Some((PathBuf::from(r"C:\docs\b.pdf"), Entry::new("b.pdf", EntryKind::File, 100, 1, 0, 0)));
		assert!(super::should_reset_scroll(&A, &B));
		assert!(super::should_reset_scroll(&A, &None));
		assert!(super::should_reset_scroll(&None, &B));
		assert!(!super::should_reset_scroll(&A, &AGrown));
		assert!(!super::should_reset_scroll(&None, &None));

	}

	#[test]
	fn read_text_head_decodes_utf16_le_and_caps_lines() {

		let Dir = std::env::temp_dir().join(format!("fw-preview-utf16-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Text: String = (0..500).map(|I| format!("line {I}\n")).collect();
		let mut Bytes = vec![0xFFu8, 0xFE];
		for Unit in Text.encode_utf16() {
			Bytes.extend_from_slice(&Unit.to_le_bytes());
		}
		let path = Dir.join("sample.txt");
		std::fs::write(&path, &Bytes).unwrap();
		let Out = super::read_text_head(&path).expect("UTF-16 LE text should not be treated as binary");
		assert_eq!(Out.lines().count(), 400);
		assert!(Out.starts_with("line 0\n"));

		let Bin = Dir.join("sample.bin");
		std::fs::write(&Bin, [0u8, 1, 0, 2, 0, 3, 4]).unwrap();
		assert_eq!(super::read_text_head(&Bin), None);
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

fn host_hidden(Occluded: bool, WindowHidden: bool) -> bool {
	Occluded || WindowHidden
}

fn should_reset_scroll(Shown: &Option<(PathBuf, Entry)>, Next: &Option<(PathBuf, Entry)>) -> bool {
	Shown.as_ref().map(|(p, _)| p) != Next.as_ref().map(|(p, _)| p)
}

fn clipped_bounds(Bounds: Bounds<Pixels>, Mask: Bounds<Pixels>) -> Option<Bounds<Pixels>> {

	let Shown = Bounds.intersect(&Mask);
	(Shown.size.width > px(0.) && Shown.size.height > px(0.)).then_some(Shown)

}

fn visible_part(Bounds: Bounds<Pixels>, Window: &Window) -> Option<Bounds<Pixels>> {
	clipped_bounds(Bounds, Window.content_mask().bounds)
}
