use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::look::Popup;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_nearby::{Config, EstimateSource, LinkKind, NearbyListener, NetStatus, Nearby, Offer, Peer, SpeedResult, TransferResult, Visibility};

use crate::fluent_menu::{Item, MenuIcon};
use crate::settings::{self, FerryVisibility, Settings};
use crate::t;
use crate::theme::{self, Palette};

const QUESTION_LIFE: Duration = Duration::from_secs(185);

enum Ev {
	Peers(Vec<Peer>),
	Offer(Offer),
	Receiving(Offer),
	Progress(u64, u64, u64),
	Finished(u64, TransferResult),
	Code(String, String),
	Paired(String),
	Visibility(Visibility),
	Status(NetStatus),
	Toast(String),
	Speed(String, SpeedResult),
}

struct Listener(mpsc::UnboundedSender<Ev>);

impl NearbyListener for Listener {
	fn peers_changed(&self, peers: Vec<Peer>) {
		let _ = self.0.unbounded_send(Ev::Peers(peers));
	}
	fn offer(&self, offer: Offer) {
		let _ = self.0.unbounded_send(Ev::Offer(offer));
	}
	fn receiving(&self, offer: Offer) {
		let _ = self.0.unbounded_send(Ev::Receiving(offer));
	}
	fn progress(&self, Transfer: u64, Done: u64, Total: u64) {
		let _ = self.0.unbounded_send(Ev::Progress(Transfer, Done, Total));
	}
	fn finished(&self, Transfer: u64, Result: TransferResult) {
		let _ = self.0.unbounded_send(Ev::Finished(Transfer, Result));
	}
	fn pairing_code(&self, Peer: String, Code: String) {
		let _ = self.0.unbounded_send(Ev::Code(Peer, Code));
	}
	fn paired(&self, Peer: String, _ok: bool) {
		let _ = self.0.unbounded_send(Ev::Paired(Peer));
	}
	fn speed_measured(&self, Peer: String, Result: SpeedResult) {
		let _ = self.0.unbounded_send(Ev::Speed(Peer, Result));
	}
	fn visibility_changed(&self, visibility: Visibility) {
		let _ = self.0.unbounded_send(Ev::Visibility(visibility));
	}
	fn status(&self, Status: NetStatus) {
		let _ = self.0.unbounded_send(Ev::Status(Status));
	}
}

enum Step {
	Progress(u64, u64),
	End(TransferResult),
}

#[derive(Clone)]
enum Question {
	Offer(Offer),
	Pair { peer: String, name: String, code: String },
}

impl Question {
	fn key(&self) -> String {
		match self {
			Question::Offer(O) => format!("offer-{}", O.id),
			Question::Pair { peer: Peer, .. } => format!("pair-{Peer}"),
		}
	}
}

#[derive(Clone, PartialEq)]
struct Started {
	name: String,
	inbox: String,
	auto_accept_trusted: bool,
}

#[derive(Default)]
pub struct Ferry {
	nearby: Option<Arc<Nearby>>,
	started: Option<Started>,
	peers: Vec<Peer>,
	problem: Option<String>,
	transfers: HashMap<u64, std::sync::mpsc::Sender<Step>>,
	incoming: HashMap<u64, String>,
	questions: Vec<Question>,
	in_toast: std::collections::HashSet<String>,
	window: Option<WindowHandle<QuestionView>>,
	events: Option<mpsc::UnboundedSender<Ev>>,
	viewing: Option<Viewing>,
	measuring: std::collections::HashSet<String>,
	speeds: HashMap<String, SpeedResult>,
	asked: HashMap<String, u64>,
	next_ask: u64,
}

struct Viewing {
	window: AnyWindowHandle,
	seen: std::time::Instant,
	restore: Option<FerryVisibility>,
}

static CHOSEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const PAGE_GONE: Duration = Duration::from_secs(5);

impl Global for Ferry {}

pub fn init(Cx: &mut App) {

	let (Tx, mut Rx) = mpsc::unbounded::<Ev>();
	Cx.set_global(Ferry { events: Some(Tx), ..Default::default() });
	Cx.spawn(async move |Cx| {
		while let Some(Ev) = Rx.next().await {
			Cx.update(|Cx| on_event(Ev, Cx));
		}
	})
	.detach();
	if Cx.global::<Settings>().ferry_visibility == FerryVisibility::Everyone {
		settings::update(Cx, |S| S.ferry_visibility = FerryVisibility::Trusted);
	}
	apply(Cx);

}

pub fn apply(Cx: &mut App) {

	if Cx.try_global::<Ferry>().is_none() {
		return;
	}
	let S = Cx.global::<Settings>();
	let Want = S.ferry_enabled.then(|| Started { name: name_of(S), inbox: inbox_of(S).to_string_lossy().into_owned(), auto_accept_trusted: S.ferry_auto_accept_trusted });
	let Vis = match S.ferry_visibility {
		FerryVisibility::Off => Visibility::Off,
		FerryVisibility::Trusted => Visibility::Trusted,
		FerryVisibility::Everyone => Visibility::Everyone,
	};
	if Cx.global::<Ferry>().started != Want {
		stop(Cx);
		if let Some(W) = Want {
			start(W, Cx);
		}
		Cx.refresh_windows();
	}
	if let Some(N) = Cx.global::<Ferry>().nearby.clone()
		&& N.visibility() != Vis
	{
		N.set_visibility(Vis);
	}

}

fn start(W: Started, Cx: &mut App) {

	let Some(Tx) = Cx.global::<Ferry>().events.clone() else { return };
	let Some(Dir) = settings::app_dir().map(|D| D.join("ferry")) else { return };
	let Config = Config {
		name: W.name.clone(),
		os: "windows".into(),
		state_dir: Dir.to_string_lossy().into_owned(),
		inbox: W.inbox.clone(),
		auto_accept_trusted: W.auto_accept_trusted,
		port: 0,
		discovery: true,
		everyone_minutes: 10u32,
		local_only: false,
	};
	let F = Cx.global_mut::<Ferry>();
	F.started = Some(W);
	match Nearby::start(Config, Arc::new(Listener(Tx))) {
		Ok(N) => {
			F.nearby = Some(N);
			F.problem = None;
			watch_link(Cx);
		}
		Err(E) => {
			log::warn!("ferry: cannot start: {E}");
			F.problem = Some(E.to_string());
		}
	}

}

fn stop(Cx: &mut App) {

	let F = Cx.global_mut::<Ferry>();
	F.started = None;
	F.peers.clear();
	F.problem = None;
	F.questions.clear();
	for Key in F.in_toast.drain() {
		fw_win::toast_post::remove(crate::installer::APP_ID, &Key);
	}
	F.incoming.clear();
	F.viewing = None;
	F.transfers.clear();
	let Window = F.window.take();
	if let Some(N) = F.nearby.take() {
		std::thread::spawn(move || N.stop());
	}
	if let Some(W) = Window {
		let _ = W.update(Cx, |_, Window, _| Window.remove_window());
	}

}

fn name_of(S: &Settings) -> String {

	let Name = S.ferry_name.trim();
	if !Name.is_empty() {
		return Name.to_string();
	}
	std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".into())

}

fn inbox_of(S: &Settings) -> PathBuf {

	let Custom = S.ferry_inbox.trim();
	if !Custom.is_empty() {
		return PathBuf::from(Custom);
	}
	dirs::download_dir().or_else(|| dirs::home_dir().map(|H| H.join("Downloads"))).unwrap_or_default()

}

pub(crate) fn running(Cx: &App) -> bool {
	Cx.try_global::<Ferry>().is_some_and(|F| F.nearby.is_some())
}

fn on_event(Ev: Ev, Cx: &mut App) {
	match Ev {
		Ev::Peers(peers) => {
			Cx.global_mut::<Ferry>().peers = peers;
			Cx.refresh_windows();
		}
		Ev::Offer(offer) => ask(Question::Offer(offer), Cx),
		Ev::Receiving(offer) => {
			let Dest = inbox_of(Cx.global::<Settings>());
			Cx.global_mut::<Ferry>().incoming.insert(offer.transfer, offer.from_name.clone());
			incoming_started(&offer, Cx);
			track(Cx, offer.transfer, format!("{}: {}", t!("Ferry ile alınıyor"), offer.from_name), Some(Dest));
		}
		Ev::Progress(Transfer, Done, Total) => {
			if let Some(Tx) = Cx.global::<Ferry>().transfers.get(&Transfer) {
				let _ = Tx.send(Step::Progress(Done, Total));
			}
		}
		Ev::Finished(Transfer, Result) => {
			let From = Cx.global_mut::<Ferry>().incoming.remove(&Transfer);
			if let Some(From) = From
				&& Result.ok
			{
				arrived(Transfer, From, Result.paths.clone(), Cx);
			}
			if let Some(Tx) = Cx.global_mut::<Ferry>().transfers.remove(&Transfer) {
				let _ = Tx.send(Step::End(Result));
			}
		}
		Ev::Toast(Arg) => on_toast(&Arg, Cx),
		Ev::Speed(Peer, Result) => {
			let F = Cx.global_mut::<Ferry>();
			F.measuring.remove(&Peer);
			F.speeds.insert(Peer, Result);
			Cx.refresh_windows();
		}
		Ev::Code(Peer, Code) => {
			let F = Cx.global::<Ferry>();
			let Name = F.peers.iter().find(|P| P.id == Peer).map(|P| P.name.clone()).unwrap_or_else(|| Peer.clone());
			ask(Question::Pair { peer: Peer, name: Name, code: Code }, Cx);
		}
		Ev::Paired(Peer) => {
			forget_question(&Question::Pair { peer: Peer, name: String::new(), code: String::new() }.key(), Cx);
			let Keys: Vec<String> = Cx.global::<Ferry>().questions.iter().filter(|Q| matches!(Q, Question::Pair { .. })).map(Question::key).collect();
			for Key in Keys {
				forget_question(&Key, Cx);
			}
			Cx.refresh_windows();
		}
		Ev::Visibility(V) => {
			if let Some(View) = Cx.global_mut::<Ferry>().viewing.as_mut() {
				View.restore = None;
			}
			let Vis = match V {
				Visibility::Off => FerryVisibility::Off,
				Visibility::Trusted => FerryVisibility::Trusted,
				Visibility::Everyone => FerryVisibility::Everyone,
			};
			settings::update(Cx, |S| S.ferry_visibility = Vis);
		}
		Ev::Status(Status) => {
			Cx.global_mut::<Ferry>().problem = match Status {
				NetStatus::Ready => None,
				NetStatus::DiscoveryUnavailable { reason: Reason } => Some(Reason),
			};
			Cx.refresh_windows();
		}
	}
}

fn track(Cx: &mut App, Transfer: u64, Title: String, Dest: Option<PathBuf>) {

	let Some(Nearby) = Cx.global::<Ferry>().nearby.clone() else { return };
	let (Tx, Rx) = std::sync::mpsc::channel::<Step>();
	Cx.global_mut::<Ferry>().transfers.insert(Transfer, Tx);
	let Id = crate::status_center::start_with_id(
		Cx,
		Title,
		move |Tracker| {
			let mut Cancelled = false;
			loop {
				match Rx.recv_timeout(Duration::from_millis(150)) {
					Ok(Step::Progress(Done, Total)) => {
						Tracker.bytes.set(Done, Total);
						let Part = if Total == 0 { 0 } else { (Done.min(Total) * 1000 / Total) as u32 };
						(Tracker.on_progress)(1000, Part, None);
					}
					Ok(Step::End(R)) if R.ok => return Ok(true),
					Ok(Step::End(R)) if R.cancelled || Cancelled => return Ok(false),
					Ok(Step::End(R)) => return Err(anyhow::anyhow!("{}", failure_text(R.error.as_deref()))),
					Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
						if !Cancelled && Tracker.cancel.load(Ordering::Relaxed) {
							Cancelled = true;
							Nearby.cancel(Transfer);
						}
					}
					Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(false),
				}
			}
		},
		None,
	);
	if Dest.is_some() {
		crate::status_center::set_extras(Cx, Id, None, Dest, None);
	}

}

fn failure_text(Error: Option<&str>) -> String {

	let E = Error.unwrap_or_default();
	let Has = |S: &str| E.contains(S);
	if Has("only takes files from its trusted devices") {
		t!("O cihaz yalnızca güvenilir cihazlarından dosya alıyor. Önce eşleştirin.").to_string()
	} else if Has("declined") {
		t!("Karşı taraf reddetti.").to_string()
	} else if Has("did not answer") || Has("no answer") || Has("timed out") {
		t!("Cihaz yanıt vermedi.").to_string()
	} else if Has("busy with another speed test") {
		t!("O cihazla az önce hız ölçüldü; birkaç saniye sonra yeniden deneyin.").to_string()
	} else if Has("busy with other offers") {
		t!("O cihazda yanıt bekleyen bir teklifiniz zaten var.").to_string()
	} else if Has("arrived damaged") {
		t!("Bir dosya bozuk geldi. Yeniden gönderin: kalan kısım kaldığı yerden gelir.").to_string()
	} else if E.is_empty() {
		t!("Aktarım yarıda kaldı.").to_string()
	} else {
		E.to_string()
	}

}

fn ask(Q: Question, Cx: &mut App) {

	let Key = Q.key();
	let Toasted = toast_question(&Q, Cx);
	let F = Cx.global_mut::<Ferry>();
	F.questions.retain(|X| X.key() != Key);
	F.questions.push(Q);
	if Toasted {
		F.in_toast.insert(Key.clone());
	}
	F.next_ask += 1;
	let This = F.next_ask;
	F.asked.insert(Key.clone(), This);
	sync_window(Cx);
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(QUESTION_LIFE).await;
		Cx.update(|Cx| {
			if Cx.has_global::<Ferry>() && Cx.global::<Ferry>().asked.get(&Key) == Some(&This) {
				forget_question(&Key, Cx);
			}
		});
	})
	.detach();

}

fn answer(Q: &Question, Yes: bool, Cx: &mut App) {

	forget_question(&Q.key(), Cx);
	let Some(N) = Cx.global::<Ferry>().nearby.clone() else { return };
	match Q {
		Question::Offer(O) if Yes => {
			let Dest = inbox_of(Cx.global::<Settings>());
			N.accept(O.id, Dest.to_string_lossy().into_owned());
			Cx.global_mut::<Ferry>().incoming.insert(O.transfer, O.from_name.clone());
			track(Cx, O.transfer, format!("{}: {}", t!("Ferry ile alınıyor"), O.from_name), Some(Dest));
		}
		Question::Offer(O) => N.reject(O.id),
		Question::Pair { peer: Peer, .. } => N.confirm_pairing(Peer.clone(), Yes),
	}

}

fn forget_question(Key: &str, Cx: &mut App) {

	if !Cx.has_global::<Ferry>() {
		return;
	}
	let F = Cx.global_mut::<Ferry>();
	F.questions.retain(|X| X.key() != Key);
	F.asked.remove(Key);
	if F.in_toast.remove(Key) {
		fw_win::toast_post::remove(crate::installer::APP_ID, Key);
	}
	sync_window(Cx);

}

fn texts(Q: &Question) -> (String, Vec<String>, Option<String>, &'static str, &'static str) {
	match Q {
		Question::Offer(O) => {
			let What = match O.names.len() {
				0 => crate::i18n::items(O.file_count as usize),
				1 => O.names[0].clone(),
				N => format!("{} {} {}", O.names[0], t!("ve"), crate::i18n::items(N - 1)),
			};
			let mut Lines = vec![format!("{} · {}", What, crate::rtl::size_after_name(&fw_core::format::size(O.total_bytes)))];
			if !O.trusted {
				Lines.push(t!("Eşleşmemiş cihaz: adı doğrulanamaz").to_string());
			}
			(format!("{} {}", O.from_name, t!("dosya göndermek istiyor")), Lines, None, t!("Reddet"), t!("Kabul et"))
		}
		Question::Pair { name: Name, code: Code, .. } => (
			format!("{}: {Name}", t!("Eşleştir")),
			vec![t!("İki cihazda da aynı kodun göründüğünden emin olun. Eşleşen cihazlar birbirine sormadan dosya gönderebilir.").to_string()],
			Some(format!("{} {}", &Code[..3.min(Code.len())], &Code[3.min(Code.len())..])),
			t!("İptal"),
			t!("Eşleştir"),
		),
	}
}

fn toasts_usable() -> bool {

	#[cfg(target_os = "linux")]
	return fw_win::toast_post::available();
	#[cfg(not(target_os = "linux"))]
	dirs::data_dir().is_some_and(|D| D.join(r"Microsoft\Windows\Start Menu\Programs\foldwick.lnk").exists())

}

fn toast_question(Q: &Question, Cx: &App) -> bool {

	if !toasts_usable() {
		return false;
	}
	let Some(Tx) = Cx.global::<Ferry>().events.clone() else { return false };
	let Key = Q.key();
	let (Title, Lines, Code, No, Yes) = texts(Q);
	let mut All: Vec<String> = Code.map(|C| format!("{} {C}", t!("Kod:"))).into_iter().collect();
	All.extend(Lines);
	let Refs: Vec<&str> = All.iter().map(String::as_str).collect();
	let Buttons = [
		fw_win::toast_post::Button { label: No.to_string(), argument: format!("ferry:no:{Key}") },
		fw_win::toast_post::Button { label: Yes.to_string(), argument: format!("ferry:yes:{Key}") },
	];
	let Toast = fw_win::toast_post::Toast { tag: &Key, title: &Title, lines: &Refs, launch: &format!("ferry:show:{Key}"), buttons: &Buttons, stays: true };
	match fw_win::toast_post::show(crate::installer::APP_ID, &Toast, move |Arg| {
		let _ = Tx.unbounded_send(Ev::Toast(Arg));
	}) {
		Ok(()) => true,
		Err(E) => {
			log::info!("ferry: no toast ({E}); asking in the window");
			false
		}
	}

}

fn on_toast(Arg: &str, Cx: &mut App) {

	let mut Parts = Arg.splitn(3, ':');
	let (Some("ferry"), Some(Kind), Some(Rest)) = (Parts.next(), Parts.next(), Parts.next()) else { return };
	match Kind {
		"yes" | "no" => {
			let Q = Cx.global::<Ferry>().questions.iter().find(|Q| Q.key() == Rest).cloned();
			if let Some(Q) = Q {
				answer(&Q, Kind == "yes", Cx);
			}
		}
		"show" => {
			Cx.global_mut::<Ferry>().in_toast.remove(Rest);
			sync_window(Cx);
		}
		"open" => {
			crate::workspace::route_ipc_shown(format!("{}{Rest}", crate::workspace::SELECT_PREFIX), Cx);
		}
		_ => {}
	}

}

fn incoming_started(offer: &Offer, Cx: &mut App) {

	let What = match offer.names.len() {
		0 => crate::i18n::items(offer.file_count as usize),
		1 => offer.names[0].clone(),
		N => format!("{} {} {}", offer.names[0], t!("ve"), crate::i18n::items(N - 1)),
	};
	let Line = format!("{What} · {}", crate::rtl::size_after_name(&fw_core::format::size(offer.total_bytes)));
	let Shown = toasts_usable()
		&& Cx.global::<Ferry>().events.clone().is_some_and(|Tx| {
			let Title = format!("{} {}", offer.from_name, t!("dosya gönderiyor"));
			let Lines = [Line.as_str()];
			let Toast = fw_win::toast_post::Toast { tag: &format!("in-{}", offer.transfer), title: &Title, lines: &Lines, launch: "ferry:none:", buttons: &[], stays: false };
			fw_win::toast_post::show(crate::installer::APP_ID, &Toast, move |Arg| {
				let _ = Tx.unbounded_send(Ev::Toast(Arg));
			})
			.is_ok()
		});
	if !Shown {
		fw_win::sound::notify();
	}

}

fn arrived(Transfer: u64, From: String, Paths: Vec<String>, Cx: &mut App) {

	let Referrer = format!("ferry://{From}");
	let Marked = Paths.clone();
	std::thread::spawn(move || {
		for P in &Marked {
			mark_tree(std::path::Path::new(P), &Referrer);
		}
	});
	let Some(First) = Paths.first().cloned() else { return };
	if !toasts_usable() {
		return;
	}
	let Some(Tx) = Cx.global::<Ferry>().events.clone() else { return };
	let Name = std::path::Path::new(&First).file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	let What = if Paths.len() == 1 { Name } else { format!("{Name} {} {}", t!("ve"), crate::i18n::items(Paths.len() - 1)) };
	let Title = format!("{From} {}", t!("dosya gönderdi"));
	let Lines = [What.as_str(), t!("Görmek için tıklayın")];
	let Toast = fw_win::toast_post::Toast { tag: &format!("got-{Transfer}"), title: &Title, lines: &Lines, launch: &format!("ferry:open:{First}"), buttons: &[], stays: false };
	if let Err(E) = fw_win::toast_post::show(crate::installer::APP_ID, &Toast, move |Arg| {
		let _ = Tx.unbounded_send(Ev::Toast(Arg));
	}) {
		log::info!("ferry: no toast for an arrival: {E}");
	}

}

fn mark_tree(Path: &std::path::Path, From: &str) {

	let Ok(Meta) = std::fs::symlink_metadata(Path) else { return };
	if Meta.is_dir() {
		if let Ok(Rd) = std::fs::read_dir(Path) {
			for E in Rd.flatten() {
				mark_tree(&E.path(), From);
			}
		}
	} else if Meta.is_file()
		&& let Err(E) = fw_win::fileinfo::mark_downloaded(Path, From)
	{
		log::info!("ferry: cannot mark {}: {E}", Path.display());
	}

}

fn sync_window(Cx: &mut App) {

	let Some(F) = Cx.try_global::<Ferry>() else { return };
	let empty = F.questions.iter().all(|Q| F.in_toast.contains(&Q.key()));
	let Window = F.window;
	match (empty, Window) {
		(true, Some(W)) => {
			Cx.global_mut::<Ferry>().window = None;
			Cx.defer(move |Cx| {
				let _ = W.update(Cx, |_, Window, _| Window.remove_window());
			});
		}
		(false, Some(W)) => {
			Cx.defer(move |Cx| {
				if W.update(Cx, |_, _, Cx| Cx.notify()).is_err() && Cx.try_global::<Ferry>().is_some_and(|F| F.window == Some(W)) {
					Cx.global_mut::<Ferry>().window = None;
					open_window(Cx);
				}
			});
		}
		(false, None) => open_window(Cx),
		(true, None) => {}
	}

}

fn open_window(Cx: &mut App) {

	let Some(Display) = Cx.primary_display() else { return };
	let Area = Display.visible_bounds();
	let Origin = point(Area.origin.x + Area.size.width - px(380.0f32 + 16.), Area.origin.y + Area.size.height - px(176.0f32 + 16.));
	let Surface = crate::theme::popup(Cx, glassy(Cx), false);
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(Origin, size(px(380.0f32), px(176.0f32))))),
		display_id: Some(Display.id()),
		titlebar: None,
		focus: false,
		show: true,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: Surface.background(false),
		..Default::default()
	};
	static OPENING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
	if OPENING.swap(true, std::sync::atomic::Ordering::AcqRel) {
		return;
	}
	let Opened = Cx.open_window(Opts, move |Window, Cx| {
		let Dark = Palette::for_window(Window).dark;
		let Hwnd = crate::theme::style_popup(Window, Cx, Dark, false);
		Cx.new(|Cx| QuestionView::new(Surface, Hwnd, Dark, Cx))
	});
	Cx.spawn(async move |Cx| {
		let Result = Opened.await;
		OPENING.store(false, std::sync::atomic::Ordering::Release);
		match Result {
			Ok(W) => {
				let _ = Cx.update(|Cx| {
					Cx.global_mut::<Ferry>().window = Some(W);
					sync_window(Cx);
				});
			}
			Err(E) => log::warn!("ferry: question window: {E:#}"),
		}
	})
	.detach();

}

fn glassy(Cx: &App) -> bool {
	crate::settings::glass_available() && Cx.try_global::<Settings>().is_some_and(|S| S.backdrop_in_use() == crate::settings::BackdropPref::Glass)
}

struct QuestionView {
	surface: Popup,
	glass: Option<crate::glass_watch::PopupGlass>,
	_glass_watch: Option<Task<()>>,
}

impl QuestionView {
	fn new(Surface: Popup, Hwnd: isize, Dark: bool, Cx: &mut Context<Self>) -> Self {

		let Glass = Surface.glass().then(|| crate::glass_watch::PopupGlass::start_panel(Hwnd, Dark));
		let Watch = Glass.is_some().then(|| crate::glass_watch::watch(Cx, |This: &mut Self| This.glass.as_mut()));
		QuestionView { surface: Surface, glass: Glass, _glass_watch: Watch }

	}
}

impl Render for QuestionView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Questions: Vec<Question> = Cx
			.try_global::<Ferry>()
			.map(|F| F.questions.iter().filter(|Q| !F.in_toast.contains(&Q.key())).cloned().collect())
			.unwrap_or_default();
		let Some(Q) = Questions.first().cloned() else {
			let Me = Window.window_handle().window_id();
			if Cx.try_global::<Ferry>().is_some_and(|F| F.window.is_some_and(|W| W.window_id() == Me)) {
				Cx.global_mut::<Ferry>().window = None;
			}
			Window.remove_window();
			return div().into_any_element();
		};
		let Waiting = Questions.len() - 1;
		let (Title, Lines, Code, No, Yes) = texts(&Q);
		let (Qn, Qy, Qx) = (Q.clone(), Q.clone(), Q);
		let Content = v_flex()
			.w_full()
			.p_4()
			.gap_1()
			.child(
				h_flex()
					.gap_2()
					.items_center()
					.child(Icon::new(L::Send).size(icon::MD).text_color(P.accent))
					.child(div().text_xs().text_color(P.text_secondary).child("Ferry"))
					.children((Waiting > 0).then(|| div().ml_auto().text_xs().text_color(P.text_secondary).child(format!("+{Waiting}"))))
					.child(
						div()
							.id("ferry-close")
							.when(Waiting == 0, |D| D.ml_auto())
							.size(px(24.))
							.flex()
							.items_center()
							.justify_center()
							.rounded(crate::theme::RADIUS_SM)
							.cursor_pointer()
							.hover(|S| S.bg(P.hover))
							.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Kapat"), Cx))
							.child(Icon::new(L::X).size(icon::SM).text_color(P.text_secondary))
							.on_click(move |_, _, Cx| answer(&Qx, false, Cx)),
					),
			)
			.child(div().mt_1().text_sm().font_weight(FontWeight::SEMIBOLD).whitespace_normal().child(Title))
			.children(Lines.into_iter().map(|Line| div().text_xs().text_color(P.text_secondary).whitespace_normal().child(Line)))
			.children(Code.map(|C| div().mt_1().text_2xl().font_weight(FontWeight::BOLD).child(C)))
			.child(
				h_flex()
					.mt_3()
					.gap_2()
					.justify_end()
					.child(crate::settings_view::button("ferry-no", &P, No, move |_, Cx| answer(&Qn, false, Cx)))
					.child(primary("ferry-yes", &P, Yes, move |_, Cx| answer(&Qy, true, Cx))),
			);
		let Vh = Window.viewport_size().height;
		div()
			.size_full()
			.bg(P.popup_fill(self.surface, self.glass.as_ref()))
			.text_color(P.text)
			.child(
				div().relative().w_full().child(Content).child(
					canvas(
						move |B, Window, _| {
							let H = B.size.height.ceil();
							if (f32::from(H) - f32::from(Vh)).abs() > 1. {
								Window.on_next_frame(move |W, _| {
									let Hwnd = crate::look::window::hwnd_of(W);
									let NewH = (f32::from(H) * W.scale_factor()).round() as i32;
									if let Some((R, _)) = fw_win::window::rect(Hwnd) {
										fw_win::window::place_quietly(Hwnd, [R[0], R[3] - NewH, R[2], R[3]]);
									}
								});
							}
						},
						|_, _, _, _| {},
					)
					.absolute()
					.inset_0(),
				),
			)
			.into_any_element()

	}
}

fn primary(Id: &'static str, P: &Palette, Label: &str, Run: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
	div()
		.id(Id)
		.h(px(32.))
		.px_4()
		.flex()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.bg(P.accent)
		.text_color(P.accent_text)
		.text_sm()
		.cursor_pointer()
		.tab_index(0)
		.hover(|S| S.opacity(0.9))
		.active(|S| S.opacity(0.8))
		.child(Label.to_string())
		.on_click(move |_, Window, Cx| Run(Window, Cx))
		.into_any_element()
}

pub(crate) fn menu_items(Paths: &[PathBuf], Cx: &App) -> Vec<Item> {

	let peers = Cx.try_global::<Ferry>().map(|F| F.peers.clone()).unwrap_or_default();
	let mut V: Vec<Item> = peers
		.into_iter()
		.map(|Peer| {
			let Paths = Paths.to_vec();
			let icon = MenuIcon::Lucide(if Peer.trusted { L::ShieldCheck } else { L::Monitor });
			Item::action(Peer.name.clone(), icon, move |_, Cx| send(&Peer, Paths.clone(), Cx))
		})
		.collect();
	if V.is_empty() {
		V.push(Item::action(t!("Yakında cihaz yok"), MenuIcon::Lucide(L::Wifi), |_, _| {}).enabled(false));
	}
	V.push(Item::Separator);
	V.push(Item::action(t!("Ferry ayarları…"), MenuIcon::Lucide(L::Settings), |_, Cx| open_settings(Cx)));
	V

}

pub(crate) fn open_settings(Cx: &mut App) {

	crate::settings_view::open_page(crate::settings_view::Page::Ferry, Cx);
	crate::workspace::show_settings(Cx);

}

pub(crate) fn peers(Cx: &App) -> Vec<Peer> {
	Cx.try_global::<Ferry>().map(|F| F.peers.clone()).unwrap_or_default()
}

pub(crate) fn send(Peer: &Peer, Paths: Vec<PathBuf>, Cx: &mut App) {

	let Some(N) = Cx.global::<Ferry>().nearby.clone() else { return };
	match N.send(Peer.id.clone(), Paths.iter().map(|P| P.to_string_lossy().into_owned()).collect()) {
		Ok(Transfer) => track(Cx, Transfer, format!("{}: {}", t!("Ferry ile gönderiliyor"), Peer.name), None),
		Err(E) => log::warn!("ferry: cannot send to {}: {E}", Peer.name),
	}

}

pub(crate) fn page(P: &Palette, S: &Settings, Cx: &mut App) -> Vec<AnyElement> {

	use crate::settings_spec::note_line;
	use crate::settings_view::{button, card, card_body, dropdown, needs_on, section, shell, switch};
	let On = S.ferry_enabled;
	let mut V = vec![card(
		P,
		L::Send,
		t!("Ferry'yi kullan"),
		Some(t!("Aynı ağdaki foldwick'ler birbirini bulur; dosyalar şifreli olarak doğrudan cihazdan cihaza gider, sunucu ya da hesap yok. Açınca Windows Güvenlik Duvarı foldwick'in ağı kullanmasına izin vermenizi isteyebilir: özel ağlar için izin verin.")),
		switch("ferry-on", P, On, move |_, Cx| settings::update(Cx, |S| S.ferry_enabled = !On)),
	)];
	let N = std::cell::Cell::new(0usize);
	let Need = |Row: AnyElement| -> AnyElement {
		N.set(N.get() + 1);
		needs_on(P, ("ferry-needs", N.get()), On, t!("Ferry'yi kullan"), Row, |_, Cx| settings::update(Cx, |S| S.ferry_enabled = true))
	};
	let (Nearby, peers, Problem) = if On { Cx.try_global::<Ferry>().map(|F| (F.nearby.clone(), F.peers.clone(), F.problem.clone())).unwrap_or_default() } else { Default::default() };
	if let Some(Problem) = Problem {
		V.push(card(P, L::TriangleAlert, t!("Yakındaki cihazlar aranamıyor"), Some(Problem.as_str()), div().into_any_element()));
	}
	let SeenByAll = Nearby.is_some();
	V.push(Need(shell(P).child(card_body(
		P,
		L::Eye,
		t!("Bu bilgisayarı kimler görebilir").into(),
		Some(t!("Herkes seçeneği 10 dakika sürer, sonra yalnız güvenilir cihazlara döner. Eşleşmemiş bir cihazdan dosya almak ya da onunla eşleşmek için Herkes seçili olmalı.").into()),
		Some(dropdown(
			"ferry-vis",
			P,
			S.ferry_visibility,
			vec![
				(FerryVisibility::Off, t!("Hiç kimse").to_string()),
				(FerryVisibility::Trusted, t!("Yalnız güvenilir cihazlar").to_string()),
				(FerryVisibility::Everyone, t!("Herkes (10 dakika)").to_string()),
			],
			|S, V| {
				S.ferry_visibility = V;
				CHOSEN.store(true, Ordering::Relaxed);
			},
		)),
	))
	.when(SeenByAll, |D| D.child(note_line(P, t!("Bu sayfa açıkken bu bilgisayarı herkes görür; sayfadan çıkınca önceki seçim geri gelir. Listeden yaptığınız seçim kalır."), false)))
	.into_any_element()));
	let Name = name_of(S);
	V.push(Need(card(
		P,
		L::Pencil,
		t!("Cihaz adı"),
		Some(Name.as_str()),
		button("ferry-name", P, t!("Değiştir…"), move |Window, Cx| {
			let IsOk = crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, |Text, _, Cx| {
				let Text = Text.unwrap_or_default().trim().to_string();
				settings::update(Cx, |S| S.ferry_name = Text);
				Ok(())
			});
			let Current = Cx.global::<Settings>().ferry_name.clone();
			crate::prompt::show(
				t!("Cihaz adı"),
				Some(t!("Diğer cihazlar bu bilgisayarı bu adla görür. Boş bırakırsanız bilgisayarın adı kullanılır.").to_string()),
				Some((Current, std::env::var("COMPUTERNAME").unwrap_or_default())),
				vec![IsOk, crate::prompt::Button::cancel()],
				Window,
				Cx,
			);
		}),
	)));
	let Inbox = inbox_of(S).to_string_lossy().into_owned();
	let Custom = !S.ferry_inbox.trim().is_empty();
	V.push(Need(card(
		P,
		L::FolderDown,
		t!("Gelen dosyalar"),
		Some(Inbox.as_str()),
		h_flex()
			.gap_2()
			.children(Custom.then(|| button("ferry-inbox-reset", P, t!("Varsayılan"), |_, Cx| settings::update(Cx, |S| S.ferry_inbox.clear()))))
			.child(button("ferry-inbox", P, t!("Değiştir…"), |_, Cx| {
				let (Tx, Rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
				let Title = t!("Gelen dosyaların klasörünü seçin");
				fw_win::sta::run(move |Owner| {
					let _ = Tx.send(fw_win::dialogs::pick(Owner, Title, fw_win::dialogs::Pick::Folder));
				});
				Cx.spawn(async move |Cx| {
					if let Ok(Some(Path)) = Rx.await {
						let _ = Cx.update(|Cx| settings::update(Cx, |S| S.ferry_inbox = Path.to_string_lossy().into_owned()));
					}
				})
				.detach();
			}))
			.into_any_element(),
	)));
	let Auto = S.ferry_auto_accept_trusted;
	V.push(Need(card(
		P,
		L::ShieldCheck,
		t!("Güvenilir cihazlardan sormadan al"),
		Some(t!("Eşleştirdiğiniz cihazların gönderdikleri doğrudan Gelen dosyalar klasörüne iner; diğer cihazlar her seferinde sorulur.")),
		switch("ferry-auto", P, Auto, move |_, Cx| settings::update(Cx, |S| S.ferry_auto_accept_trusted = !Auto)),
	)));

	V.push(section(P, t!("Yakındaki cihazlar")));
	let Everyone = S.ferry_visibility == FerryVisibility::Everyone;
	V.push(Need(card(
		P,
		L::RefreshCw,
		t!("Cihazları yeniden ara"),
		Some(t!("Ağdaki cihazlar kendiliğinden bulunur; yeni açılan bir cihaz görünmüyorsa yeniden arayın.")),
		h_flex()
			.gap_2()
			.children((!Everyone).then(|| button("ferry-everyone", P, t!("10 dakika herkese görün"), |_, Cx| settings::update(Cx, |S| S.ferry_visibility = FerryVisibility::Everyone))))
			.child(button("ferry-refresh", P, t!("Yenile"), |_, Cx| {
				if let Some(N) = Cx.global::<Ferry>().nearby.clone() {
					N.refresh();
				}
			}))
			.into_any_element(),
	)));
	if On && peers.is_empty() {
		V.push(card(
			P,
			L::Wifi,
			t!("Henüz cihaz yok"),
			Some(t!("Diğer cihazda foldwick açık ve Ferry'si açık olmalı. İki cihaz henüz eşleşmediyse en az birinin görünürlüğü Herkes olmalı.")),
			div().into_any_element(),
		));
	}
	for (I, Peer) in peers.iter().enumerate() {
		let (Measuring, Last) = Cx.try_global::<Ferry>().map(|F| (F.measuring.contains(&Peer.id), F.speeds.get(&Peer.id).cloned())).unwrap_or_default();
		let mut Desc = os_name(&Peer.os).to_string();
		if Peer.trusted {
			Desc = format!("{Desc} · {}", t!("Güvenilir"));
		}
		if let Some(Speed) = speed_text(Peer, Measuring, Last.as_ref()) {
			Desc = format!("{Desc} · {Speed}");
		}
		let Id = Peer.id.clone();
		let Control = h_flex()
			.gap_2()
			.child(button(("ferry-speed", I), P, if Measuring { t!("Ölçülüyor…") } else { t!("Hızı ölç") }, move |_, Cx| measure(Id.clone(), Cx)))
			.children((!Peer.trusted).then(|| {
				let Id = Peer.id.clone();
				button(("ferry-pair", I), P, t!("Eşleştir"), move |_, Cx| pair(Id.clone(), Cx))
			}))
			.into_any_element();
		V.push(card(P, if Peer.trusted { L::ShieldCheck } else { L::Monitor }, &Peer.name, Some(Desc.as_str()), Control));
	}

	let Trusted = Nearby.map(|N| N.trusted()).unwrap_or_default();
	if !Trusted.is_empty() {
		V.push(section(P, t!("Güvenilir cihazlar")));
		for (I, Peer) in Trusted.iter().enumerate() {
			let Id = Peer.id.clone();
			V.push(card(
				P,
				L::ShieldCheck,
				&Peer.name,
				None,
				button(("ferry-forget", I), P, t!("Unut"), move |_, Cx| {
					if let Some(N) = Cx.global::<Ferry>().nearby.clone()
						&& let Err(E) = N.forget(Id.clone())
					{
						log::warn!("ferry: cannot forget a device: {E}");
					}
					Cx.refresh_windows();
				}),
			));
		}
	}
	V

}

pub(crate) fn page_seen(Window: AnyWindowHandle, Cx: &mut App) {

	if !Cx.has_global::<Ferry>() || Cx.global::<Ferry>().nearby.is_none() {
		return;
	}
	let Vis = Cx.global::<Settings>().ferry_visibility;
	let F = Cx.global_mut::<Ferry>();
	if let Some(View) = F.viewing.as_mut() {
		View.seen = std::time::Instant::now();
		View.window = Window;
		if CHOSEN.swap(false, Ordering::Relaxed) {
			View.restore = None;
		}
		return;
	}
	CHOSEN.store(false, Ordering::Relaxed);
	let Restore = (Vis != FerryVisibility::Everyone).then_some(Vis);
	F.viewing = Some(Viewing { window: Window, seen: std::time::Instant::now(), restore: Restore });
	if Restore.is_some() {
		Cx.defer(|Cx| settings::update(Cx, |S| S.ferry_visibility = FerryVisibility::Everyone));
	}
	Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(Duration::from_secs(2)).await;
			let Over = Cx.update(|Cx| {
				let Some(View) = Cx.has_global::<Ferry>().then(|| Cx.global::<Ferry>().viewing.as_ref().map(|V| (V.window, V.seen))).flatten() else {
					return true;
				};
				let Minimized = View.0.update(Cx, |_, W, _| fw_win::window::is_minimized(crate::look::window::hwnd_of(W))).unwrap_or(true);
				if Minimized || View.1.elapsed() > PAGE_GONE {
					page_gone(Cx);
					return true;
				}
				let _ = View.0.update(Cx, |_, W, _| W.refresh());
				false
			});
			if Over {
				break;
			}
		}
	})
	.detach();

}

fn page_gone(Cx: &mut App) {

	let Some(View) = Cx.global_mut::<Ferry>().viewing.take() else { return };
	let Chosen = CHOSEN.swap(false, Ordering::Relaxed);
	if let Some(Back) = View.restore
		&& !Chosen
		&& Cx.global::<Settings>().ferry_visibility == FerryVisibility::Everyone
	{
		settings::update(Cx, |S| S.ferry_visibility = Back);
	}

}

fn os_name(Os: &str) -> &str {
	match Os {
		"windows" => "Windows",
		"macos" => "macOS",
		"linux" => "Linux",
		Other => Other,
	}
}

fn speed_text(Peer: &Peer, Measuring: bool, Last: Option<&SpeedResult>) -> Option<String> {

	let PerS = |Bps: u64| format!("{}/s", fw_core::format::size(Bps));
	if Measuring {
		return Some(t!("hız ölçülüyor…").to_string());
	}
	match Last {
		Some(R) if R.ok => return Some(format!("↑ {} · ↓ {} · {} ms", PerS(R.up_bps), PerS(R.down_bps), R.rtt_ms)),
		Some(R) => return Some(format!("{}: {}", t!("Ölçülemedi"), failure_text(R.error.as_deref()))),
		None => {}
	}
	match Peer.estimate_source {
		EstimateSource::Measured | EstimateSource::Transfer => Some(format!("~{}", PerS(Peer.estimate_bps))),
		EstimateSource::Link => {
			let Link = match Peer.link_kind {
				LinkKind::Wifi => "Wi-Fi",
				LinkKind::Ethernet => "Ethernet",
				_ => t!("ağ"),
			};
			Some(format!("≈ {} ({Link})", PerS(Peer.estimate_bps)))
		}
		EstimateSource::Unknown => (Peer.rtt_ms > 0).then(|| format!("{} ms", Peer.rtt_ms)),
	}

}

fn measure(PeerId: String, Cx: &mut App) {

	let Some(N) = Cx.global::<Ferry>().nearby.clone() else { return };
	if Cx.global::<Ferry>().measuring.contains(&PeerId) {
		return;
	}
	match N.measure_speed(PeerId.clone()) {
		Ok(_) => {
			let F = Cx.global_mut::<Ferry>();
			F.speeds.remove(&PeerId);
			F.measuring.insert(PeerId);
			Cx.refresh_windows();
		}
		Err(E) => log::warn!("ferry: cannot measure: {E}"),
	}

}

fn watch_link(Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		loop {
			let Link = Cx.background_executor().spawn(async { fw_win::network::lan_link() }).await;
			let Running = Cx.update(|Cx| {
				let Some(N) = Cx.has_global::<Ferry>().then(|| Cx.global::<Ferry>().nearby.clone()).flatten() else { return false };
				let (Kind, Mbps) = match Link {
					Some((fw_win::network::LinkType::Wifi, M)) => (LinkKind::Wifi, M),
					Some((fw_win::network::LinkType::Ethernet, M)) => (LinkKind::Ethernet, M),
					Some((fw_win::network::LinkType::Other, M)) => (LinkKind::Other, M),
					None => (LinkKind::Unknown, 0),
				};
				N.set_link(Kind, Mbps);
				true
			});
			if !Running {
				break;
			}
			Cx.background_executor().timer(Duration::from_secs(30)).await;
		}
	})
	.detach();
}

fn pair(PeerId: String, Cx: &mut App) {

	let Some(N) = Cx.global::<Ferry>().nearby.clone() else { return };
	if let Err(E) = N.pair(PeerId) {
		log::warn!("ferry: cannot pair: {E}");
	}

}

#[cfg(test)]
mod tests {
	use super::{Question, failure_text, texts};
	use fw_nearby::Offer;

	fn offer(Trusted: bool, Names: &[&str]) -> Offer {
		Offer {
			id: 7,
			transfer: 8,
			from_id: "abc".into(),
			from_name: "Mac".into(),
			from_os: "macos".into(),
			trusted: Trusted,
			names: Names.iter().map(|N| N.to_string()).collect(),
			file_count: 3,
			total_bytes: 2048,
		}
	}

	#[test]
	fn an_unpaired_device_is_said_to_be_unverified() {

		let (_, Lines, Code, _, _) = texts(&Question::Offer(offer(false, &["photo.jpg"])));
		assert_eq!(Lines.len(), 2, "{Lines:?}");
		assert!(Lines[0].starts_with("photo.jpg"));
		assert!(Code.is_none());
		let (_, Lines, _, _, _) = texts(&Question::Offer(offer(true, &["photo.jpg", "docs"])));
		assert_eq!(Lines.len(), 1, "a paired device needs no warning: {Lines:?}");
		assert!(Lines[0].starts_with("photo.jpg "), "{Lines:?}");

	}

	#[test]
	fn a_pairing_shows_its_code_in_two_halves() {

		let Q = Question::Pair { peer: "p".into(), name: "Mac".into(), code: "012345".into() };
		let (_, _, Code, _, _) = texts(&Q);
		assert_eq!(Code.as_deref(), Some("012 345"));
		assert_eq!(Q.key(), "pair-p");

	}

	#[test]
	fn crate_reasons_get_interface_words() {

		for Reason in ["the device is busy with other offers", "the device only takes files from its trusted devices", "declined", "x did not answer"] {
			assert_ne!(failure_text(Some(Reason)), Reason, "{Reason}");
		}
		assert_eq!(failure_text(Some("something new")), "something new");

	}
}
