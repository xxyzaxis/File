use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::format;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use serde_json::{Value, json};

use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::hd_history::{self, Entry};
use crate::hyperdownload::Rpc;
use crate::t;
use crate::theme::{self, Palette};

pub const LAUNCH_ARG: &str = "--downloads";

const EVERY: Duration = Duration::from_millis(600);

pub fn ember() -> Hsla {
	rgb(0x14b8a6).into()
}
fn ember_hot() -> Hsla {
	rgb(0xffc59a).into()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
	pub gid: String,
	pub torrent: bool,
	pub name: String,
	pub status: String,
	pub total: u64,
	pub done: u64,
	pub speed: u64,
	pub links: u64,
	pub segments: Vec<(u64, u64, u64, bool)>,
	pub map: String,
	pub error: String,
	pub choosing: bool,
	pub seeding: bool,
	pub uploaded: u64,
	pub eta: Option<u64>,
	pub searching: bool,
	pub watch: Option<(usize, String)>,
}

pub fn is_searching(V: &Value) -> bool {
	V.get("hdKind").and_then(Value::as_str) == Some("torrent")
		&& V.get("status").and_then(Value::as_str) == Some("waiting")
		&& num(V, "totalLength") == 0
		&& V.get("hdChoice").and_then(Value::as_bool) != Some(true)
		&& V.get("errorMessage").and_then(Value::as_str).is_none_or(str::is_empty)
}

fn num(V: &Value, K: &str) -> u64 {
	V.get(K).and_then(|X| X.as_str().and_then(|S| S.parse().ok()).or(X.as_u64())).unwrap_or(0)
}

pub fn live_of(V: &Value) -> Live {

	let Torrent = V.get("hdKind").and_then(Value::as_str) == Some("torrent");
	let File = V.pointer("/files/0/path").and_then(Value::as_str).filter(|P| !P.is_empty()).map(PathBuf::from);
	let Name = if Torrent {
		V.get("hdTitle").and_then(Value::as_str).filter(|S| !S.is_empty()).or_else(|| V.pointer("/bittorrent/info/name").and_then(Value::as_str)).unwrap_or_default().to_string()
	} else {
		File.as_ref().and_then(|F| F.file_name()).map(|N| N.to_string_lossy().into_owned()).or_else(|| V.pointer("/files/0/uris/0/uri").and_then(Value::as_str).map(crate::hyperdownload::label_of)).unwrap_or_default()
	};
	let Segments = V
		.get("hdSegments")
		.and_then(Value::as_array)
		.map(|A| A.iter().filter_map(|S| Some((S.get(0)?.as_u64()?, S.get(1)?.as_u64()?, S.get(2)?.as_u64()?, S.get(3)?.as_bool()?))).collect())
		.unwrap_or_default();
	let (Total, Done, Speed) = (num(V, "totalLength"), num(V, "completedLength"), num(V, "downloadSpeed"));
	let Eta = V.get("hdEta").and_then(Value::as_u64).or_else(|| (Speed > 0 && Total > Done).then(|| (Total - Done) / Speed));
	Live {
		gid: V.get("gid").and_then(Value::as_str).unwrap_or_default().to_string(),
		torrent: Torrent,
		name: Name,
		status: V.get("status").and_then(Value::as_str).unwrap_or_default().to_string(),
		total: Total,
		done: Done,
		speed: Speed,
		links: num(V, "connections"),
		segments: Segments,
		map: V.get("hdMap").and_then(Value::as_str).unwrap_or_default().to_string(),
		error: V.get("errorMessage").and_then(Value::as_str).unwrap_or_default().to_string(),
		choosing: V.get("hdChoice").and_then(Value::as_bool) == Some(true),
		seeding: V.get("hdSeeding").and_then(Value::as_bool) == Some(true),
		uploaded: num(V, "uploadLength"),
		eta: Eta,
		searching: is_searching(V),
		watch: watchable(V),
	}

}

pub fn watchable(V: &Value) -> Option<(usize, String)> {

	if V.get("hdKind").and_then(Value::as_str) != Some("torrent") || V.get("hdSeeding").and_then(Value::as_bool) == Some(true) {
		return None;
	}
	let Main = V.get("hdMainFile").and_then(Value::as_str).and_then(|M| M.parse::<usize>().ok()).filter(|M| *M > 0)?;
	let path = V.get("files")?.as_array()?.get(Main - 1)?.get("path")?.as_str()?;
	let path = Path::new(path);
	if !fw_player::can_open(path) {
		return None;
	}
	Some((Main, path.file_name()?.to_string_lossy().into_owned()))

}

pub fn searching_bar(Id: impl Into<ElementId>, P: &Palette) -> AnyElement {

	let Stripe = div().absolute().top_0().h_full().w(relative(0.3)).rounded_full().bg(ember().opacity(0.7));
	let Stripe = if crate::settings::animations() {
		Stripe
			.with_animation(Id, Animation::new(Duration::from_millis(1400)).repeat().with_easing(ease_in_out), |El, T| El.left(relative(T * 1.3 - 0.3)))
			.into_any_element()
	} else {
		Stripe.left(relative(0.35)).into_any_element()
	};
	div().relative().h(px(6.)).w_full().rounded_full().overflow_hidden().bg(P.divider).child(Stripe).into_any_element()

}

fn fetch(Rpc: &Option<Rpc>) -> (Option<Rpc>, Option<Vec<Live>>) {

	let Rpc = Rpc.clone().filter(|R| R.call("aria2.getVersion", vec![]).is_ok()).or_else(crate::hyperdownload::running);
	let Some(R) = Rpc else { return (None, None) };
	let mut All: Vec<Value> = Vec::new();
	for (M, P) in [("aria2.tellActive", vec![]), ("aria2.tellWaiting", vec![json!(0), json!(1000)])] {
		if let Ok(Value::Array(A)) = R.call(M, P) {
			All.extend(A);
		}
	}
	let List = All
		.iter()
		.map(|V| {
			let mut L = live_of(V);
			if L.torrent
				&& let Ok(Full) = R.call("aria2.tellStatus", vec![json!(L.gid)])
			{
				L.map = Full.get("hdMap").and_then(Value::as_str).unwrap_or_default().to_string();
			}
			L
		})
		.collect();
	(Some(R), Some(List))

}

fn look_at_disk(List: &[Entry]) -> (Vec<bool>, Option<u64>) {

	let There = List.iter().map(|E| E.path.exists()).collect();
	let Free = dirs::download_dir().and_then(|D| {
		let Root: PathBuf = D.components().take(1).collect::<PathBuf>().join("\\");
		fw_win::volume::volume_info(&Root).ok().map(|V| V.free)
	});
	(There, Free)

}

pub struct DownloadsView {
	rpc: Option<Rpc>,
	live: Option<Vec<Live>>,
	speeds: VecDeque<u64>,
	history: Vec<Entry>,
	there: Vec<bool>,
	selected: Option<PathBuf>,
	free: Option<u64>,
	history_gen: u64,
	windowed: bool,
	focus: FocusHandle,
	_watch: Task<()>,
}

impl DownloadsView {
	pub fn new(Windowed: bool, Cx: &mut Context<Self>) -> Self {

		let Focus = Cx.focus_handle();
		let Watch = Cx.spawn(async move |This, Cx| {
			loop {
				let Ok(Rpc) = This.update(Cx, |V, _| V.rpc.clone()) else { break };
				let (Rpc, Live) = Cx.background_executor().spawn(async move { fetch(&Rpc) }).await;
				let Reload = This.update(Cx, |V, Cx| {
					V.rpc = Rpc;
					let Total: u64 = Live.as_ref().map_or(0, |L| L.iter().map(|D| D.speed).sum());
					let Running = Live.as_ref().is_some_and(|L| L.iter().any(|D| D.status == "active" && !D.seeding));
					let Emptied = !Running && Total == 0 && !V.speeds.is_empty();
					if Running || Total > 0 {
						V.speeds.push_back(Total);
					} else {
						V.speeds.clear();
					}
					while V.speeds.len() > 100usize {
						V.speeds.pop_front();
					}
					if Live != V.live || Total > 0 || Emptied {
						V.live = Live;
						Cx.notify();
					}
					(V.history_gen != hd_history::generation()).then(hd_history::generation)
				});
				match Reload {
					Ok(Some(Generation)) => {
						let (List, (There, Free)) = Cx
							.background_executor()
							.spawn(async move {
								let List = hd_history::load();
								let Disk = look_at_disk(&List);
								(List, Disk)
							})
							.await;
						let _ = This.update(Cx, |V, Cx| {
							V.history = List;
							V.there = There;
							if V.selected.as_ref().is_some_and(|S| !V.history.iter().any(|E| &E.path == S)) {
								V.selected = None;
							}
							V.free = Free;
							V.history_gen = Generation;
							Cx.notify();
						});
					}
					Ok(None) => {}
					Err(_) => break,
				}
				Cx.background_executor().timer(EVERY).await;
			}
		});
		DownloadsView { rpc: None, live: None, speeds: VecDeque::new(), history: Vec::new(), there: Vec::new(), selected: None, free: None, history_gen: 0, windowed: Windowed, focus: Focus, _watch: Watch }

	}

	fn select_row(&mut self, path: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		self.selected = Some(path);
		self.focus.focus(Window, Cx);
		Cx.notify();

	}

	fn forget_entry(&mut self, path: &Path, Cx: &mut Context<Self>) {

		hd_history::forget(path);
		remove_entry(&mut self.history, &mut self.there, &mut self.selected, path);
		Cx.notify();

	}

	fn delete_entry(&mut self, path: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		let There = self.history.iter().position(|E| E.path == path).and_then(|I| self.there.get(I).copied()).unwrap_or(true);
		if !There {
			self.forget_entry(&path, Cx);
			return;
		}
		let Pref = Cx.global::<crate::settings::Settings>().confirm_delete;
		if !should_ask_recycle(Pref, fw_win::recycle_settings::windows_asks_before_recycling()) {
			crate::status_center::delete(Cx, vec![path.clone()], false);
			self.forget_when_gone(path, Cx);
			return;
		}
		let Me = Cx.entity().downgrade();
		let What = format!("\"{}\"", fw_core::history::display_name(&path));
		crate::prompt::show(
			t!("Geri dönüşüm kutusuna taşınsın mı?"),
			Some(format!("{What} {}", t!("geri dönüşüm kutusuna taşınacak."))),
			None,
			vec![
				crate::prompt::Button::new(t!("Sil"), crate::prompt::Kind::Primary, move |_, _, Cx| {
					crate::status_center::delete(Cx, vec![path.clone()], false);
					let _ = Me.update(Cx, |v, Cx| v.forget_when_gone(path.clone(), Cx));
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	fn forget_when_gone(&mut self, path: PathBuf, Cx: &mut Context<Self>) {
		Cx.spawn(async move |This, Cx| {
			for _ in 0..240 {
				Cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
				let P = path.clone();
				if !Cx.background_executor().spawn(async move { P.exists() }).await {
					let _ = This.update(Cx, |V, Cx| V.forget_entry(&path, Cx));
					return;
				}
			}
		})
		.detach();
	}

	pub(crate) fn delete_selected(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> bool {

		let Some(path) = self.selected.clone() else { return false };
		self.delete_entry(path, Window, Cx);
		true

	}

	fn done_context_menu(&mut self, path: PathBuf, There: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		self.select_row(path.clone(), Window, Cx);
		let Me = Cx.entity().downgrade();
		let mut Items = Vec::new();
		if There {
			let Open = path.clone();
			Items.push(Item::action(t!("Aç"), MenuIcon::Lucide(L::SquareArrowOutUpRight), move |_, Cx| {
				crate::folder_view::open_in_background(Open.clone(), Cx);
			}));
			let Show = path.clone();
			Items.push(Item::action(t!("Klasörde göster"), MenuIcon::Lucide(L::FolderSearch), move |Window, Cx| {
				let (From, File) = (Window.window_handle(), Show.clone());
				Cx.defer(move |Cx| crate::workspace::show_in_folder_from(From, &File, Cx));
			}));
			Items.push(Item::Separator);
		}
		let Forget = path.clone();
		let MeForget = Me.clone();
		Items.push(Item::action(t!("Listeden kaldır"), MenuIcon::Lucide(L::X), move |_, Cx| {
			if MeForget.update(Cx, |V, Cx| V.forget_entry(&Forget, Cx)).is_err() {
				hd_history::forget(&Forget);
			}
		}));
		if There {
			let Del = path;
			let Delete = Item::action(t!("Dosyayı sil"), MenuIcon::Lucide(L::Trash), move |Window, Cx| {
				let _ = Me.update(Cx, |V, Cx| V.delete_entry(Del.clone(), Window, Cx));
			});
			Items.push(Delete.hint("Del"));
		}
		fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}

	fn watch(&mut self, Gid: String, File: usize, Name: String, Cx: &mut Context<Self>) {

		let Some(Rpc) = self.rpc.clone() else { return };
		let Gid2 = Gid.clone();
		Cx.spawn(async move |_, Cx| {
			let Url = Cx
				.background_spawn(async move { Rpc.call("hd.streamUrl", vec![json!(Gid), json!(File.to_string())]).ok().and_then(|U| U.as_str().map(str::to_string)) })
				.await;
			let Some(Url) = Url else {
				log::warn!("downloads: the torrent's stream address did not come");
				return;
			};
			let _ = Cx.update(|Cx| crate::hyperdownload::watch(&Gid2, File, crate::look::stream::path(&Url, &Name), Cx));
		})
		.detach();

	}

	fn command(&mut self, Method: &'static str, Gid: String, Cx: &mut Context<Self>) {

		let Some(Rpc) = self.rpc.clone() else { return };
		Cx.background_executor()
			.spawn(async move {
				let _ = Rpc.call(Method, vec![json!(Gid)]);
			})
			.detach();

	}

	fn render_skyline(&self, P: &Palette) -> impl IntoElement {

		let Max = (self.speeds.iter().copied().max().unwrap_or(0) as f32 * 1.35).max(1_048_576.0);
		let Pad = 100usize.saturating_sub(self.speeds.len());
		let N = self.speeds.len();
		let mut Row = h_flex().size_full().items_end().gap(px(2.));
		for _ in 0..Pad {
			Row = Row.child(div().flex_1());
		}
		for (I, &S) in self.speeds.iter().enumerate() {
			let F = (S as f32 / Max).clamp(0.0, 1.0);
			let Newest = I + 1 == N;
			Row = Row.child(if S == 0 {
				div().flex_1()
			} else {
				div().flex_1().h(relative(F.max(0.03))).rounded_t(px(1.5)).bg(ember().opacity(if Newest { 0.95 } else { 0.22 + 0.38 * (I as f32 / N as f32) }))
			});
		}
		div().relative().h(px(36.)).w_full().child(div().absolute().bottom_0().left_0().right_0().h(px(1.)).bg(P.divider)).child(Row)

	}
}

fn icon_button(Id: impl Into<ElementId>, icon: L, Tip: &'static str, P: &Palette) -> Stateful<Div> {

	let Hover = P.hover;
	div()
		.id(Id.into())
		.size(px(28.))
		.flex()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.cursor_pointer()
		.hover(move |S| S.bg(Hover))
		.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx))
		.child(Icon::new(icon).size(px(15.)).text_color(P.text_secondary))

}

pub fn segment_bar(Segs: &[(u64, u64, u64, bool)], Total: u64, Done: u64, P: &Palette) -> AnyElement {

	let Track = P.divider;
	if Segs.is_empty() || Total == 0 {
		let F = if Total > 0 { Done as f32 / Total as f32 } else { 0.0 };
		return div().h(px(6.)).w_full().rounded_full().bg(Track).child(div().h_full().w(relative(F.clamp(0.0, 1.0))).rounded_full().bg(ember())).into_any_element();
	}
	let SpanAll: u64 = Segs.iter().map(|S| S.1.saturating_sub(S.0)).sum::<u64>().max(1);
	let mut Row = h_flex().h(px(6.)).w_full();
	let Last = Segs.len() - 1;
	for (I, &(Start, End, Written, Active)) in Segs.iter().enumerate() {
		let Span = End.saturating_sub(Start).max(1);
		let Share = Span as f32 / SpanAll as f32;
		let F = (Written as f32 / Span as f32).clamp(0.0, 1.0);
		let Fill = h_flex()
			.h_full()
			.w(relative(F))
			.justify_end()
			.rounded_full()
			.bg(ember())
			.when(Active && F < 1.0, |D| D.child(div().h_full().w(px(3.)).rounded_full().bg(ember_hot())));
		Row = Row.child(div().h_full().w(relative(Share)).when(I < Last, |D| D.pr(px(2.))).child(div().size_full().rounded_full().bg(Track).child(Fill)));
	}
	Row.into_any_element()

}

pub fn map_bar(Map: &str, Total: u64, Done: u64, P: &Palette) -> AnyElement {

	if Map.is_empty() {
		return segment_bar(&[], Total, Done, P);
	}
	let Cells: Vec<f32> = Map.bytes().map(|B| f32::from(B.saturating_sub(b'0').min(9)) / 9.0).collect();
	let N = Cells.len().min(120usize).max(1);
	let mut Row = h_flex().h(px(6.)).w_full().rounded_full().overflow_hidden().bg(P.divider);
	for F in Cells.into_iter().take(N) {
		Row = Row.child(div().h_full().w(relative(1.0 / N as f32)).when(F > 0.0, |D| D.bg(ember().opacity(0.2 + 0.8 * F))));
	}
	Row.into_any_element()

}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
	Segments(Vec<(u64, u64, u64, bool)>, u64, u64),
	Map(String, u64, u64),
}

static SHAPES: std::sync::Mutex<Option<std::collections::HashMap<u64, Shape>>> = std::sync::Mutex::new(None);

pub fn set_shape(Card: u64, Shape: Option<Shape>) {

	let mut G = SHAPES.lock().unwrap_or_else(|E| E.into_inner());
	let Map = G.get_or_insert_with(Default::default);
	match Shape {
		Some(S) => {
			Map.insert(Card, S);
		}
		None => {
			Map.remove(&Card);
		}
	}

}

pub fn shape_of(V: &Value) -> Shape {

	let L = live_of(V);
	if L.torrent { Shape::Map(V.get("hdMap").and_then(Value::as_str).unwrap_or_default().to_string(), L.total, L.done) } else { Shape::Segments(L.segments, L.total, L.done) }

}

pub fn card_bar(Card: u64, P: &Palette) -> Option<AnyElement> {

	let Shape = SHAPES.lock().ok()?.as_ref()?.get(&Card).cloned()?;
	Some(match Shape {
		Shape::Segments(S, Total, Done) => segment_bar(&S, Total, Done, P),
		Shape::Map(M, Total, Done) => map_bar(&M, Total, Done, P),
	})

}

fn eta_text(Secs: u64) -> String {
	crate::status_center::fmt_duration(Secs as f32)
}

impl EventEmitter<()> for DownloadsView {}

impl Render for DownloadsView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Me = Cx.entity().downgrade();
		let mut List = v_flex().id("dl-list").flex_1().min_h_0().overflow_y_scroll().px_3().pb_4();

		let (Seeding, Live): (Vec<Live>, Vec<Live>) = self.live.clone().unwrap_or_default().into_iter().partition(|D| D.seeding);
		List = List.child(section_title(t!("İndiriliyor"), Some(Live.len().to_string()), None, &P));
		if Live.is_empty() {
			let Line = if self.live.is_none() { t!("hyperdownload şu an çalışmıyor: bir indirme başlayınca kendiliğinden açılır.") } else { t!("Şu an inen bir şey yok. Bir bağlantıyı herhangi bir klasöre yapıştırın ya da buradan ekleyin.") };
			List = List.child(div().px_2().py_3().text_sm().text_color(P.text_secondary).child(Line));
		}
		for D in &Live {
			List = List.child(live_row(D, &P, Me.clone()));
		}

		let TotalSize: u64 = self.history.iter().map(|E| E.size).sum();
		let Summary = (!self.history.is_empty()).then(|| format!("{} {}, {}", self.history.len(), t!("dosya"), format::size(TotalSize)));
		let NothingFinished = self.history.is_empty() && Seeding.is_empty();
		let Free = self.free.map(|F| format!("{} {}", format::size(F), t!("boş (İndirilenler)")));
		let Clear = (!self.history.is_empty()).then(|| {
			div()
				.id("dl-clear")
				.px_2()
				.py_1()
				.rounded(theme::RADIUS_SM)
				.text_xs()
				.text_color(P.text_secondary)
				.cursor_pointer()
				.hover(|S| S.bg(P.hover).text_color(P.text))
				.child(t!("Listeyi temizle"))
				.on_click(|_, _, _| hd_history::clear())
				.into_any_element()
		});
		List = List.child(div().h(px(1.)).mx_2().mt_3().bg(P.divider));
		List = List.child(section_title(t!("Bitenler"), Summary, Some((Free, Clear)), &P));
		for D in &Seeding {
			List = List.child(seeding_row(D, &P, Me.clone()));
		}
		if NothingFinished {
			List = List.child(div().px_2().py_3().text_sm().text_color(P.text_secondary).child(t!("Biten indirmeler burada, kapladıkları yerle birlikte listelenir.")));
		}
		for (I, E) in self.history.iter().enumerate() {
			let There = self.there.get(I).copied().unwrap_or(true);
			let Selected = self.selected.as_ref() == Some(&E.path);
			List = List.child(done_row(I, E, There, Selected, &P, Me.clone()));
		}

		v_flex()
			.id("dl-view")
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
				if Ev.keystroke.key == "delete" && !Ev.keystroke.modifiers.modified() && This.delete_selected(Window, Cx) {
					Cx.stop_propagation();
				}
			}))
			.size_full()
			.text_color(P.text)
			.child(self.render_header_el(&P, Cx))
			.child(div().h(px(1.)).bg(P.divider))
			.child(List)

	}
}

impl DownloadsView {
	fn render_header_el(&self, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Total: u64 = self.live.as_ref().map_or(0, |L| L.iter().map(|D| D.speed).sum());
		let Add = crate::settings_view::button("dl-add", P, t!("Bağlantı ekle"), |Window, Cx| {
			if let Some(Dir) = dirs::download_dir() {
				crate::hyperdownload::ask_link(Dir, Window, Cx);
			}
		});
		let Pop = (!self.windowed).then(|| icon_button("dl-window", L::PictureInPicture2, t!("Ayrı pencerede aç"), P).on_click(|_, _, Cx| open_window(Cx)));
		let _ = Cx;
		v_flex()
			.gap_2()
			.px_5()
			.pt_4()
			.pb_3()
			.child(
				h_flex()
					.gap_3()
					.items_center()
					.child(div().size(px(28.)).flex().items_center().justify_center().rounded(px(7.)).bg(ember().opacity(0.14)).child(Icon::new(L::ArrowDownToLine).size(icon::MD).text_color(ember())))
					.child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("hyperdownload"))
					.child(div().flex_1())
					.when(Total > 0, |D| D.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).text_color(ember()).child(crate::transfer_view::speed_text(Total as f64))))
					.child(Add)
					.children(Pop),
			)
			.child(self.render_skyline(P))
			.into_any_element()

	}
}

fn section_title(Name: &'static str, Beside: Option<String>, Right: Option<(Option<String>, Option<AnyElement>)>, P: &Palette) -> AnyElement {

	let (Note, Action) = Right.unwrap_or((None, None));
	h_flex()
		.px_2()
		.pt_3()
		.pb_1()
		.gap_2()
		.items_center()
		.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(Name))
		.children(Beside.map(|B| div().text_xs().text_color(P.text_tertiary).child(B)))
		.child(div().flex_1())
		.children(Note.map(|N| div().text_xs().text_color(P.text_tertiary).child(N)))
		.children(Action)
		.into_any_element()

}

fn col(W: f32, Text: impl Into<SharedString>, Color: Hsla) -> Div {
	div().w(px(W)).flex_shrink_0().text_right().text_xs().text_color(Color).whitespace_nowrap().child(Text.into())
}

fn live_row(D: &Live, P: &Palette, Me: WeakEntity<DownloadsView>) -> AnyElement {

	let Paused = D.status == "paused";
	let Failed = D.status == "error";
	let Sizes = if D.searching {
		String::new()
	} else if D.total > 0 {
		format!("{} / {}", format::size(D.done), format::size(D.total))
	} else {
		format::size(D.done)
	};
	let Speed = if Paused {
		t!("Duraklatıldı").to_string()
	} else if D.seeding {
		t!("Seed ediliyor").to_string()
	} else if D.speed > 0 {
		crate::transfer_view::speed_text(D.speed as f64)
	} else {
		String::new()
	};
	let Eta = D.eta.filter(|_| !Paused && D.speed > 0).map(eta_text).unwrap_or_default();
	let Caption = if D.searching {
		t!("Eşler aranıyor…").to_string()
	} else if D.choosing {
		t!("Dosyaların seçilmesi bekleniyor").to_string()
	} else if D.seeding {
		seeding_caption(D)
	} else if Failed {
		D.error.clone()
	} else if D.torrent {
		format!("{} {}", D.links, t!("eş"))
	} else {
		format!("{} {}", D.links, t!("bağlantı"))
	};
	let Bar = if D.searching {
		searching_bar(("dl-search", hash_of(&D.gid)), P)
	} else if D.torrent {
		map_bar(&D.map, D.total, D.done, P)
	} else {
		segment_bar(&D.segments, D.total, D.done, P)
	};
	let Watch = D.watch.clone().filter(|_| !Failed && !D.searching).map(|(File, Name)| {
		let (Gid, Me) = (D.gid.clone(), Me.clone());
		icon_button(("dl-watch", hash_of(&D.gid)), L::Video, t!("İzle"), P).on_click(move |_, _, Cx| {
			let _ = Me.update(Cx, |V, Cx| V.watch(Gid.clone(), File, Name.clone(), Cx));
		})
	});
	let (G1, G2, M1, M2) = (D.gid.clone(), D.gid.clone(), Me.clone(), Me);
	let Toggle = icon_button(("dl-toggle", hash_of(&D.gid)), if Paused || Failed { L::Play } else { L::Pause }, if Paused || Failed { t!("Sürdür") } else { t!("Duraklat") }, P).on_click(move |_, _, Cx| {
		let Method = if Paused || Failed { "aria2.unpause" } else { "aria2.pause" };
		let _ = M1.update(Cx, |V, Cx| V.command(Method, G1.clone(), Cx));
	});
	let Cancel = icon_button(("dl-cancel", hash_of(&D.gid)), L::X, t!("İptal"), P).on_click(move |_, _, Cx| {
		let _ = M2.update(Cx, |V, Cx| V.command("aria2.remove", G2.clone(), Cx));
	});
	h_flex()
		.px_2()
		.py_2()
		.gap_3()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.hover(|S| S.bg(P.hover))
		.child(div().size(px(32.)).flex_shrink_0().flex().items_center().justify_center().rounded(px(8.)).bg(P.card_bg).child(Icon::new(if D.torrent { L::Magnet } else { L::FileDown }).size(icon::MD).text_color(P.text_secondary)))
		.child(
			v_flex()
				.flex_1()
				.min_w_0()
				.gap_1p5()
				.child(
					h_flex()
						.gap_3()
						.items_center()
						.child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(D.name.clone()))
						.child(col(150., Sizes, P.text_secondary))
						.child(col(90., Speed, if Paused { P.text_tertiary } else { P.text }))
						.child(col(70., Eta, P.text_secondary)),
				)
				.child(div().w_full().child(Bar))
				.child(div().w_full().truncate().text_xs().text_color(if Failed { P.danger } else { P.text_tertiary }).child(Caption)),
		)
		.child(h_flex().flex_shrink_0().gap_1().children(Watch).child(Toggle).child(Cancel))
		.into_any_element()

}

fn seeding_caption(D: &Live) -> String {

	let Ratio = if D.total > 0 { D.uploaded as f64 / D.total as f64 } else { 0.0 };
	format!("{} {} · {} {:.2} · {} {}", D.links, t!("eş"), t!("oran"), Ratio, format::size(D.uploaded), t!("gönderildi"))

}

fn seeding_row(D: &Live, P: &Palette, Me: WeakEntity<DownloadsView>) -> AnyElement {

	let Gid = D.gid.clone();
	let Stop = icon_button(("dl-seed-stop", hash_of(&D.gid)), L::X, t!("Paylaşımı durdur"), P).on_click(move |_, _, Cx| {
		let _ = Me.update(Cx, |V, Cx| V.command("aria2.remove", Gid.clone(), Cx));
	});
	h_flex()
		.px_2()
		.py_2()
		.gap_3()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.hover(|S| S.bg(P.hover))
		.child(div().size(px(32.)).flex_shrink_0().flex().items_center().justify_center().rounded(px(8.)).bg(P.card_bg).child(Icon::new(L::FolderDown).size(icon::MD).text_color(ember())))
		.child(
			v_flex()
				.flex_1()
				.min_w_0()
				.gap_1p5()
				.child(
					h_flex()
						.gap_3()
						.items_center()
						.child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(D.name.clone()))
						.child(col(90., format::size(D.total), P.text_secondary))
						.child(col(90., t!("Seed ediliyor"), ember())),
				)
				.child(div().w_full().child(map_bar("", D.total.max(1), D.total.max(1), P)))
				.child(div().w_full().truncate().text_xs().text_color(P.text_tertiary).child(seeding_caption(D))),
		)
		.child(h_flex().flex_shrink_0().child(Stop))
		.into_any_element()

}

fn source_tip(Source: &str) -> String {

	let Rest = Source.split_once("://").map_or(Source, |(_, R)| R);
	let Rest = Rest.split(['?', '#']).next().unwrap_or(Rest);
	let (Host, path) = Rest.split_once('/').map_or((Rest, ""), |(H, P)| (H, P));
	let Host = Host.rsplit('@').next().unwrap_or(Host);
	if path.is_empty() {
		return Host.to_string();
	}
	let Tip = format!("{Host}/{path}");
	if Tip.chars().count() <= 60usize {
		return Tip;
	}
	let Tail: String = path.chars().rev().take(60usize.saturating_sub(Host.chars().count() + 3)).collect::<Vec<_>>().into_iter().rev().collect();
	format!("{Host}/…{Tail}")

}

fn is_gid(Source: &str) -> bool {
	Source.len() == 16 && Source.bytes().all(|B| B.is_ascii_hexdigit())
}

fn should_ask_recycle(Pref: crate::settings::DeletePref, WindowsAsks: bool) -> bool {
	match Pref {
		crate::settings::DeletePref::Always => true,
		crate::settings::DeletePref::PermanentOnly => WindowsAsks,
		crate::settings::DeletePref::Never => false,
	}
}

fn remove_entry(History: &mut Vec<Entry>, There: &mut Vec<bool>, Selected: &mut Option<PathBuf>, path: &Path) {

	let mut I = 0;
	while I < History.len() {
		if History[I].path == path {
			History.remove(I);
			if I < There.len() {
				There.remove(I);
			}
		} else {
			I += 1;
		}
	}
	if Selected.as_deref() == Some(path) {
		*Selected = None;
	}

}

fn done_row(I: usize, E: &Entry, There: bool, Selected: bool, P: &Palette, Me: WeakEntity<DownloadsView>) -> AnyElement {

	let (Select, Open, Show, Forget, MenuPath) = (E.path.clone(), E.path.clone(), E.path.clone(), E.path.clone(), E.path.clone());
	let (MeClick, MeMenu, MeForget) = (Me.clone(), Me.clone(), Me);
	let When = format::datetime(E.finished_ms);
	h_flex()
		.id(("dl-done", I))
		.relative()
		.px_2()
		.py_1p5()
		.gap_3()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.cursor_pointer()
		.when(Selected, |D| D.bg(P.selection).child(theme::selection_pill(P)))
		.when(!Selected, |D| D.hover(|S| S.bg(P.hover)))
		.on_click(move |Ev, Window, Cx| {
			let _ = MeClick.update(Cx, |V, Cx| V.select_row(Select.clone(), Window, Cx));
			if There && Ev.click_count() >= 2 {
				crate::folder_view::open_in_background(Open.clone(), Cx);
			}
		})
		.on_mouse_down(MouseButton::Right, move |_, Window, Cx| {
			let _ = MeMenu.update(Cx, |V, Cx| V.done_context_menu(MenuPath.clone(), There, Window, Cx));
		})
		.child(div().size(px(32.)).flex_shrink_0().flex().items_center().justify_center().rounded(px(8.)).bg(P.card_bg).child(Icon::new(if E.torrent { L::FolderDown } else { L::FileCheck }).size(icon::MD).text_color(if There { ember() } else { P.text_tertiary })))
		.child(
			div()
				.id(("dl-name", I))
				.flex_1()
				.min_w_0()
				.truncate()
				.text_sm()
				.when(!There, |D| D.text_color(P.text_tertiary).line_through())
				.when(!E.source.is_empty() && !is_gid(&E.source), |D| {
					let Src: SharedString = source_tip(&E.source).into();
					D.tooltip(move |_, Cx| fw_ui::tooltip::text(&Src, Cx))
				})
				.child(E.name.clone()),
		)
		.when(!There, |D| D.child(col(80., t!("Silinmiş"), P.text_tertiary)))
		.child(col(90., format::size(E.size), P.text_secondary))
		.child(col(130., When, P.text_tertiary))
		.child(
			h_flex()
				.flex_shrink_0()
				.gap_1()
				.when(There, |D| {
					D.child(icon_button(("dl-show", I), L::FolderOpen, t!("Klasörde göster"), P).on_click(move |_, Window, Cx| {
						let (From, File) = (Window.window_handle(), Show.clone());
						Cx.defer(move |Cx| crate::workspace::show_in_folder_from(From, &File, Cx));
					}))
				})
				.child(icon_button(("dl-forget", I), L::X, t!("Listeden kaldır"), P).on_click(move |_, _, Cx| {
					if MeForget.update(Cx, |V, Cx| V.forget_entry(&Forget, Cx)).is_err() {
						hd_history::forget(&Forget);
					}
				})),
		)
		.into_any_element()

}

fn hash_of(S: &str) -> usize {

	use std::hash::{Hash, Hasher};
	let mut H = std::collections::hash_map::DefaultHasher::new();
	S.hash(&mut H);
	H.finish() as usize

}

struct DownloadsWindow {
	view: Entity<DownloadsView>,
	glass: crate::glass_watch::WindowGlass,
}

impl Render for DownloadsWindow {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		self.glass.sync(
			crate::theme::window_glass(),
			P.dark,
			crate::theme::cleartype_material(WindowBackgroundAppearance::MicaBackdrop),
			Window,
			Cx,
			|W: &mut DownloadsWindow| &mut W.glass,
		);
		v_flex()
			.relative()
			.size_full()
			.bg(P.content_bg)
			.child(
				P.title_bar(theme::TITLEBAR_H, fw_ui::tokens::typography::CAPTION.apply(
					div().text_color(P.text_secondary).child("hyperdownload"),
				)),
			)
			.child(div().flex_1().min_h_0().child(self.view.clone()))
			.children(crate::prompt::current(Window, Cx))

	}
}

pub fn open_window(Cx: &mut App) {

	if let Some(H) = Cx.try_global::<OpenWindow>().and_then(|W| W.0)
		&& H.update(Cx, |W, Window, _| {
			Window.activate_window();
			W.glass.notify_shown();
		})
		.is_ok()
	{
		return;
	}
	let Bounds = WindowBounds::centered(None, size(px(820.), px(600.)), Cx);
	let Options = gpui::WindowOptions {
		window_bounds: Some(Bounds),
		window_min_size: Some(size(px(560.), px(360.))),
		window_background: crate::theme::cleartype_material(WindowBackgroundAppearance::MicaBackdrop),
		..fw_ui::title_bar::window_options()
	};
	static OPENING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
	if OPENING.swap(true, std::sync::atomic::Ordering::AcqRel) {
		return;
	}
	let Opened = Cx.open_window(Options, |Window, Cx| {
		Window.set_window_title("hyperdownload");
		crate::glass::keep_out_of_capture(crate::look::window::hwnd_of(Window));
		let View = Cx.new(|Cx| DownloadsView::new(true, Cx));
		Cx.new(|_| DownloadsWindow { view: View, glass: Default::default() })
	});
	Cx.spawn(async move |Cx| {
		let Result = Opened.await;
		OPENING.store(false, std::sync::atomic::Ordering::Release);
		match Result {
			Ok(H) => {
				let _ = Cx.update(|Cx| Cx.set_global(OpenWindow(Some(H))));
			}
			Err(E) => log::warn!("downloads window: {E:#}"),
		}
	})
	.detach();

}

struct OpenWindow(Option<WindowHandle<DownloadsWindow>>);
impl Global for OpenWindow {}

#[cfg(test)]
mod tests {
	use super::live_of;
	use serde_json::json;

	#[test]
	fn a_torrent_video_can_be_watched_whoever_started_it() {

		let V = serde_json::json!({"hdKind": "torrent", "hdMainFile": "2", "files": [{"path": "C:/d/a.nfo"}, {"path": "C:/d/Film.mkv"}]});
		assert_eq!(super::watchable(&V), Some((2, "Film.mkv".to_string())));
		let Doc = serde_json::json!({"hdKind": "torrent", "hdMainFile": "1", "files": [{"path": "C:/d/book.pdf"}]});
		assert_eq!(super::watchable(&Doc), None);
		let Seeding = serde_json::json!({"hdKind": "torrent", "hdSeeding": true, "hdMainFile": "1", "files": [{"path": "C:/d/Film.mkv"}]});
		assert_eq!(super::watchable(&Seeding), None);
		let Http = serde_json::json!({"hdMainFile": "1", "files": [{"path": "C:/d/Film.mkv"}]});
		assert_eq!(super::watchable(&Http), None);

	}

	#[test]
	fn a_status_becomes_a_row() {

		let V = json!({ "gid": "00000000000000a1", "status": "active", "totalLength": "1000", "completedLength": "400", "downloadSpeed": "100",
						"connections": "8", "files": [{ "path": "C:\\d\\ubuntu.iso" }], "hdKind": "http",
						"hdSegments": [[0, 500, 300, true], [500, 1000, 100, false]] });
		let L = live_of(&V);
		assert_eq!(L.name, "ubuntu.iso");
		assert_eq!((L.total, L.done, L.speed, L.links), (1000, 400, 100, 8));
		assert_eq!(L.segments, vec![(0, 500, 300, true), (500, 1000, 100, false)]);
		assert_eq!(L.eta, Some(6));
		let T = live_of(&json!({ "gid": "x", "status": "paused", "hdKind": "torrent", "hdTitle": "Film (2026)", "bittorrent": { "info": { "name": "Film.2026.1080p" } }, "hdEta": 40 }));
		assert!(T.torrent);
		assert!(!T.searching);
		assert_eq!(T.name, "Film (2026)");
		assert_eq!(T.eta, Some(40));

	}

	#[test]
	fn a_seeding_torrent_is_marked_and_counts_its_upload() {

		let V = json!({ "gid": "x", "status": "active", "totalLength": "140", "completedLength": "140", "uploadLength": "70", "hdKind": "torrent", "hdSeeding": true, "connections": "0" });
		let L = live_of(&V);
		assert!(L.seeding && L.torrent);
		assert_eq!((L.total, L.done, L.uploaded), (140, 140, 70));
		assert!(!live_of(&json!({ "gid": "y", "status": "active", "hdKind": "torrent" })).seeding);

	}

	#[test]
	fn a_magnet_without_its_file_list_is_searching() {

		let Adding = json!({ "gid": "x", "status": "waiting", "totalLength": "0", "completedLength": "0", "hdKind": "torrent", "hdChoice": false, "errorMessage": "" });
		assert!(live_of(&Adding).searching);
		let Choosing = json!({ "gid": "x", "status": "waiting", "totalLength": "0", "hdKind": "torrent", "hdChoice": true });
		assert!(!live_of(&Choosing).searching);
		let Failed = json!({ "gid": "x", "status": "error", "totalLength": "0", "hdKind": "torrent", "errorMessage": "no peers" });
		assert!(!live_of(&Failed).searching);
		let Http = json!({ "gid": "x", "status": "waiting", "totalLength": "0", "hdKind": "http" });
		assert!(!live_of(&Http).searching);

	}
}

#[cfg(test)]
mod source_tip_tests {
	use super::source_tip;

	#[test]
	fn a_long_signed_link_shows_its_site_and_the_end_of_its_path() {

		assert_eq!(source_tip("https://example.com/a/file.zip?sig=123456789"), "example.com/a/file.zip");
		assert_eq!(source_tip("https://user:pw@host.net"), "host.net");
		let Long = format!("https://drive.example.com/{}/movie.mkv?token={}", "1234567890".repeat(10), "9".repeat(200));
		let Tip = source_tip(&Long);
		assert!(Tip.starts_with("drive.example.com/…") && Tip.ends_with("movie.mkv"), "{Tip}");
		assert!(Tip.chars().count() <= 62, "{Tip}");

	}

	#[test]
	fn a_kept_download_id_is_not_taken_for_an_address() {

		assert!(super::is_gid("0000000000000006"));
		assert!(super::is_gid("00000000000a1f3c"));
		assert!(!super::is_gid("https://example.com/a.jpg"));
		assert!(!super::is_gid(r"C:\Users\a\file.torrent"));
		assert!(!super::is_gid("000000000000006"));

	}

	#[test]
	fn removing_a_finished_entry_keeps_there_and_selection_in_sync() {

		use std::path::{Path, PathBuf};
		let entry = |P: &str| crate::hd_history::Entry { name: P.into(), path: PathBuf::from(P), size: 10, source: String::new(), torrent: false, finished_ms: 0 };
		let mut History = vec![entry("a.zip"), entry("b.zip"), entry("c.zip")];
		let mut There = vec![true, false, true];
		let mut Selected = Some(PathBuf::from("b.zip"));

		super::remove_entry(&mut History, &mut There, &mut Selected, Path::new("b.zip"));
		assert_eq!(History.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.zip", "c.zip"]);
		assert_eq!(There, vec![true, true]);
		assert_eq!(Selected, None);

		Selected = Some(PathBuf::from("c.zip"));
		super::remove_entry(&mut History, &mut There, &mut Selected, Path::new("a.zip"));
		assert_eq!(History.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["c.zip"]);
		assert_eq!(There, vec![true]);
		assert_eq!(Selected, Some(PathBuf::from("c.zip")));

		super::remove_entry(&mut History, &mut There, &mut Selected, Path::new("missing.zip"));
		assert_eq!(History.len(), 1);
		assert_eq!(There, vec![true]);

	}

	#[test]
	fn should_ask_recycle_matches_confirm_delete_setting() {

		use crate::settings::DeletePref;
		assert!(super::should_ask_recycle(DeletePref::Always, false));
		assert!(super::should_ask_recycle(DeletePref::Always, true));
		assert!(!super::should_ask_recycle(DeletePref::PermanentOnly, false));
		assert!(super::should_ask_recycle(DeletePref::PermanentOnly, true));
		assert!(!super::should_ask_recycle(DeletePref::Never, false));
		assert!(!super::should_ask_recycle(DeletePref::Never, true));

	}
}
