use crate::settings::SettingsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const ID: &str = "hyperdownload";

pub const FOLLOW_PREFIX: &str = "hd-follow:";

const EXTENSION_IDS: &[&str] = &["pbnficneolckhnkmpagjimjbhjahcepa", "leelanjmdoobhhnljlciednenkgkbjjd"];
const HOST_NAME: &str = "app.foldwick.hyperdownload";

#[cfg(windows)]
const HOST_KEYS: &[&str] = &[
	r"Software\Google\Chrome\NativeMessagingHosts",
	r"Software\Microsoft\Edge\NativeMessagingHosts",
	r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts",
	r"Software\Chromium\NativeMessagingHosts",
];

pub fn register_host() {
	register_host_with(&crate::settings::Settings::load_readonly().unwrap_or_default())
}

fn host_file(Settings: &crate::settings::Settings, Data: &Path, Me: Option<&Path>) -> Value {

	let Downloads = download_folder(Settings).unwrap_or_else(|| Data.to_path_buf());
	json!({ "data": Data, "downloads": Downloads, "foldwick": Me })

}

pub fn register_host_with(Settings: &crate::settings::Settings) {

	let (Some(Exe), Some(Data)) = (crate::addons::program(ID), data_dir()) else { return };
	let Some(Dir) = Exe.parent() else { return };
	let Me = std::env::current_exe().ok().map(|E| fw_win::package::launch_path(&E));
	let Host = host_file(Settings, &Data, Me.as_deref());
	let _ = std::fs::write(Dir.join("host.json"), serde_json::to_vec_pretty(&Host).unwrap_or_default());
	let Origins: Vec<String> = EXTENSION_IDS.iter().map(|Id| format!("chrome-extension://{Id}/")).collect();
	let Manifest = json!({ "name": HOST_NAME, "description": "hyperdownload, the download manager of foldwick", "path": Exe, "type": "stdio", "allowed_origins": Origins });
	let ManifestPath = Dir.join("native-host.json");
	let TestCopy = std::env::var_os("FOLDWICK_CONFIG_DIR").is_some_and(|D| !D.is_empty());
	if !TestCopy {
		let mut Cmd = std::process::Command::new(&Exe);
		Cmd.arg("--register");
		#[cfg(windows)]
		{
			use std::os::windows::process::CommandExt;
			const CREATE_NO_WINDOW: u32 = 0x0800_0000;
			Cmd.creation_flags(CREATE_NO_WINDOW);
		}
		if let Ok(mut Child) = Cmd.spawn() {
			let Until = Instant::now() + Duration::from_secs(3);
			while Instant::now() < Until && matches!(Child.try_wait(), Ok(None)) {
				std::thread::sleep(Duration::from_millis(30));
			}
		}
	}
	if std::fs::write(&ManifestPath, serde_json::to_vec_pretty(&Manifest).unwrap_or_default()).is_err() || TestCopy {
		return;
	}
	#[cfg(windows)]
	for Key in HOST_KEYS {
		if let Ok(K) = windows_registry::CURRENT_USER.create(format!("{Key}\\{HOST_NAME}")) {
			let _ = K.set_string("", ManifestPath.to_string_lossy().as_ref());
		}
	}

}

fn manifest_allows_all(Manifest: &Value) -> bool {

	let Allowed: Vec<&str> = Manifest["allowed_origins"].as_array().map(|A| A.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
	EXTENSION_IDS.iter().all(|Id| Allowed.iter().any(|O| O.trim_end_matches('/') == format!("chrome-extension://{Id}")))

}

pub fn refresh_host_if_stale() {

	let Some(Exe) = crate::addons::program(ID) else { return };
	let Some(Dir) = Exe.parent() else { return };
	let Current = std::fs::read(Dir.join("native-host.json")).ok().and_then(|B| serde_json::from_slice::<Value>(&B).ok());
	if !Current.is_some_and(|M| manifest_allows_all(&M)) {
		register_host();
	}

}

pub fn unregister_host() {

	if std::env::var_os("FOLDWICK_CONFIG_DIR").is_some_and(|D| !D.is_empty()) {
		return;
	}
	if let Some(Exe) = crate::addons::program(ID) {
		let mut Cmd = std::process::Command::new(&Exe);
		Cmd.arg("--unregister");
		#[cfg(windows)]
		{
			use std::os::windows::process::CommandExt;
			const CREATE_NO_WINDOW: u32 = 0x0800_0000;
			Cmd.creation_flags(CREATE_NO_WINDOW);
		}
		if let Ok(mut Child) = Cmd.spawn() {
			let Until = std::time::Instant::now() + std::time::Duration::from_secs(3);
			while std::time::Instant::now() < Until && matches!(Child.try_wait(), Ok(None)) {
				std::thread::sleep(std::time::Duration::from_millis(50));
			}
		}
	}
	#[cfg(windows)]
	for Key in HOST_KEYS {
		if let Ok(K) = windows_registry::CURRENT_USER.options().read().write().open(Key) {
			let _ = K.remove_tree(HOST_NAME);
		}
	}

}

pub struct Browser {
	pub name: &'static str,
	pub exe: PathBuf,
}

pub fn browsers() -> Vec<Browser> {

	const KNOWN: [(&str, &str, Option<&str>); 6] = [
		("Chrome", "chrome.exe", None),
		("Edge", "msedge.exe", None),
		("Brave", "brave.exe", None),
		("Yandex Browser", "browser.exe", Some("yandex")),
		("Vivaldi", "vivaldi.exe", None),
		("Opera", "opera.exe", None),
	];
	KNOWN
		.iter()
		.filter_map(|&(Name, Exe, Folder)| app_path(Exe).filter(|p| in_folder(p, Folder)).map(|Exe| Browser { name: opera_name(Name, &Exe), exe: Exe }))
		.collect()

}

fn opera_name(Name: &'static str, Exe: &Path) -> &'static str {
	if Name == "Opera" && (in_folder(Exe, Some("opera gx")) || in_folder(Exe, Some("operagx"))) { "Opera GX" } else { Name }
}

fn in_folder(path: &Path, Folder: Option<&str>) -> bool {
	Folder.is_none_or(|F| path.components().any(|c| c.as_os_str().to_string_lossy().to_lowercase().starts_with(F)))
}

#[cfg(windows)]
fn app_path(Exe: &str) -> Option<PathBuf> {

	let Key = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{Exe}");
	[windows_registry::CURRENT_USER, windows_registry::LOCAL_MACHINE]
		.iter()
		.find_map(|Root| Root.open(&Key).ok()?.get_string("").ok())
		.map(|p| PathBuf::from(p.trim().trim_matches('"')))
		.filter(|p| p.is_file())

}

#[cfg(not(windows))]
fn app_path(_exe: &str) -> Option<PathBuf> {
	None
}

pub fn window_exe() -> Option<PathBuf> {
	crate::addons::program(ID).map(|E| E.with_file_name("hyperdownload-window.exe")).filter(|p| p.is_file())
}

pub fn open_window(Args: Vec<String>, Cx: &mut gpui::App) -> bool {

	let Some(Exe) = window_exe() else { return false };
	crate::addons_page::start_program_with(Exe, Args, Cx);
	true

}

pub fn watch(Gid: &str, File: usize, Stream: PathBuf, Cx: &mut gpui::App) {

	if open_window(vec!["--watch".into(), Gid.to_string(), File.to_string()], Cx) {
		return;
	}
	crate::look::ipc::send(crate::look::ipc::Msg::Show(Stream, crate::look::ShowOpts::default()), true);

}

#[cfg(windows)]
fn torrent_notice(Gid: &str, Title: &str, Name: &str, Watch: Option<(PathBuf, String, usize)>, Done: Option<PathBuf>) {

	let Tag = format!("hd-{Gid}");
	let mut Buttons = Vec::new();
	if Watch.is_some() {
		Buttons.push(fw_win::toast_post::Button { label: crate::t!("İzle").to_string(), argument: "watch".into() });
	}
	if Done.is_some() {
		Buttons.push(fw_win::toast_post::Button { label: crate::t!("Klasörde göster").to_string(), argument: "show".into() });
	}
	let Launch = if Watch.is_some() { "watch" } else if Done.is_some() { "show" } else { "" };
	let Toast = fw_win::toast_post::Toast { tag: &Tag, title: Title, lines: &[Name], launch: Launch, buttons: &Buttons, stays: false };
	let R = fw_win::toast_post::show(crate::installer::APP_ID, &Toast, move |Arg| match Arg.as_str() {
		"watch" => {
			if let Some((p, Live, File)) = &Watch {
				match window_exe() {
					Some(Exe) => {
						let _ = std::process::Command::new(Exe).arg("--watch").arg(Live).arg(File.to_string()).spawn();
					}
					None => crate::look::ipc::send(crate::look::ipc::Msg::Show(p.clone(), crate::look::ShowOpts::default()), true),
				}
			}
		}
		"show" => {
			if let Some(p) = &Done {
				crate::dock::actions::run_foldwick(crate::dock::actions::show_in_folder_args(p));
			}
		}
		_ => {}
	});
	if let Err(E) = R {
		log::debug!("hyperdownload: the torrent notification was not shown: {E}");
	}

}

#[cfg(not(windows))]
fn torrent_notice(_gid: &str, _title: &str, _name: &str, _watch: Option<(PathBuf, String, usize)>, _done: Option<PathBuf>) {}

pub fn follow(Gid: String, Cx: &mut gpui::App) {

	let Dir = download_folder(Cx.global::<crate::settings::Settings>()).unwrap_or_default();
	download_source(Source::Follow(Gid), Dir, Cx)

}

pub fn download_folder(S: &crate::settings::Settings) -> Option<PathBuf> {

	let Chosen = S.hd_downloads.trim();
	if !Chosen.is_empty() {
		return Some(PathBuf::from(Chosen));
	}
	dirs::download_dir()

}

fn data_dir() -> Option<PathBuf> {
	crate::settings::local_data_dir().map(|D| D.join("hyperdownload"))
}

#[derive(Clone)]
pub struct Rpc {
	port: u16,
	token: String,
}

#[derive(Debug)]
pub enum Unavailable {
	NotInstalled,
	NoAnswer(String),
}

impl Rpc {
	pub fn call(&self, Method: &str, Params: Vec<Value>) -> Result<Value, String> {

		let mut p = vec![json!(format!("token:{}", self.token))];
		p.extend(Params);
		let Body = json!({ "jsonrpc": "2.0", "id": 1, "method": Method, "params": p });
		let Agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into();
		let Resp = Agent
			.post(&format!("http://127.0.0.1:{}/jsonrpc", self.port))
			.header("Content-Type", "application/json")
			.send(Body.to_string())
			.map_err(|E| E.to_string())?;
		let Text = Resp.into_body().read_to_string().map_err(|E| E.to_string())?;
		let v: Value = serde_json::from_str(&Text).map_err(|E| E.to_string())?;
		match v.get("error") {
			Some(E) => Err(E.get("message").and_then(Value::as_str).unwrap_or("error").to_string()),
			None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
		}

	}
}

fn read_rpc(Dir: &Path) -> Option<Rpc> {

	let v: Value = serde_json::from_slice(&std::fs::read(Dir.join("rpc.json")).ok()?).ok()?;
	Some(Rpc { port: u16::try_from(v.get("port")?.as_u64()?).ok()?, token: v.get("token")?.as_str()?.to_string() })

}

fn answers(R: &Rpc) -> bool {
	R.call("aria2.getVersion", vec![]).is_ok()
}

pub fn running() -> Option<Rpc> {
	read_rpc(&data_dir()?).filter(answers)
}

pub fn ask_link(Dir: PathBuf, Window: &mut gpui::Window, Cx: &mut gpui::App) {

	use crate::prompt::{Button, Kind};
	let Initial = Cx.read_from_clipboard().and_then(|c| c.text()).map(|t| t.trim().to_string()).filter(|t| is_link(t)).unwrap_or_default();
	crate::prompt::show(
		crate::t!("Bağlantıdan indir"),
		Some(format!("{} {}", crate::t!("Dosya bu klasöre indirilir:"), Dir.display())),
		Some((Initial, "https://… / magnet:?…".to_string())),
		vec![
			Button::new(crate::t!("İndir"), Kind::Primary, move |text, _, Cx| {
				let url = text.unwrap_or_default().trim().to_string();
				if !is_link(&url) {
					return Err(crate::t!("Bir http, https ya da magnet bağlantısı yazın").to_string());
				}
				download(url, Dir.clone(), Cx);
				Ok(())
			}),
			Button::cancel(),
		],
		Window,
		Cx,
	);

}

pub fn connect() -> Result<Rpc, Unavailable> {

	let Dir = data_dir().ok_or(Unavailable::NoAnswer("no data folder".into()))?;
	if let Some(R) = read_rpc(&Dir).filter(answers) {
		return Ok(R);
	}
	let Exe = crate::addons::program(ID).ok_or(Unavailable::NotInstalled)?;
	register_host();
	let _ = std::fs::create_dir_all(&Dir);
	let _ = std::fs::remove_file(Dir.join("rpc.json"));
	let Downloads = download_folder(&crate::settings::Settings::load_readonly().unwrap_or_default()).unwrap_or_else(|| Dir.clone());
	let mut Cmd = std::process::Command::new(&Exe);
	Cmd.arg("serve").arg("--data").arg(&Dir).arg("--downloads").arg(&Downloads);
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt;
		const CREATE_NO_WINDOW: u32 = 0x0800_0000;

		Cmd.creation_flags(CREATE_NO_WINDOW | 0x0000_0008u32);
	}
	Cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
	Cmd.env_remove("FOLDWICK_CONFIG_DIR");
	Cmd.spawn().map_err(|E| Unavailable::NoAnswer(format!("{}: {E}", Exe.display())))?;
	let Until = Instant::now() + Duration::from_secs(15);
	while Instant::now() < Until {
		std::thread::sleep(Duration::from_millis(150));
		if let Some(R) = read_rpc(&Dir).filter(answers) {
			return Ok(R);
		}
	}
	Err(Unavailable::NoAnswer("hyperdownload did not start".into()))

}

static PART_PROGRESS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, f32>>> = std::sync::LazyLock::new(Default::default);

pub fn part_progress(Part: &Path) -> Option<f32> {

	#[cfg(debug_assertions)]
	if let Some((p, F)) = std::env::var("FOLDWICK_TRY_PART").ok().as_deref().and_then(|v| v.rsplit_once('|'))
		&& Path::new(p) == Part
	{
		return F.parse().ok();
	}
	PART_PROGRESS.lock().ok()?.get(Part).copied()

}

struct PartMark(Option<PathBuf>);

impl PartMark {
	fn set(&mut self, File: &Path, Done: u64, Total: u64) {

		let mut Part = File.as_os_str().to_os_string();
		Part.push(".hdpart");
		let Part = PathBuf::from(Part);
		if let Ok(mut M) = PART_PROGRESS.lock() {
			M.insert(Part.clone(), (Done as f64 / Total.max(1) as f64).clamp(0., 1.) as f32);
		}
		self.0 = Some(Part);

	}
}

impl Drop for PartMark {
	fn drop(&mut self) {
		if let (Some(p), Ok(mut M)) = (self.0.take(), PART_PROGRESS.lock()) {
			M.remove(&p);
		}
	}
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
	pub status: String,
	pub total: u64,
	pub done: u64,
	pub speed: u64,
	pub error: String,
	pub path: Option<PathBuf>,
}

pub fn seen(v: &Value) -> Seen {

	let Num = |K: &str| v.get(K).and_then(Value::as_str).and_then(|S| S.parse().ok()).unwrap_or(0);
	let path = v.get("files").and_then(Value::as_array).and_then(|F| F.first()).and_then(|F| F.get("path")).and_then(Value::as_str).filter(|p| !p.is_empty()).map(PathBuf::from);
	Seen {
		status: v.get("status").and_then(Value::as_str).unwrap_or_default().to_string(),
		total: Num("totalLength"),
		done: Num("completedLength"),
		speed: Num("downloadSpeed"),
		error: v.get("errorMessage").and_then(Value::as_str).unwrap_or_default().to_string(),
		path,
	}

}

pub fn label_of(Url: &str) -> String {

	if Url.starts_with("magnet:") {
		if let Some(Dn) = Url.split(['?', '&']).find_map(|Kv| Kv.strip_prefix("dn=")) {
			return Dn.replace('+', " ");
		}
		return "magnet".into();
	}
	let NoQuery = Url.split(['?', '#']).next().unwrap_or(Url);
	NoQuery.rsplit('/').find(|S| !S.is_empty()).unwrap_or(Url).to_string()

}

pub fn is_link(Text: &str) -> bool {

	let t = Text.trim().to_ascii_lowercase();
	(t.starts_with("http://") || t.starts_with("https://") || t.starts_with("magnet:?")) && !t.contains(char::is_whitespace)

}

type Ask = (String, Vec<(String, u64)>, Vec<usize>, std::sync::mpsc::Sender<Option<Vec<usize>>>);

fn ask_files(Name: String, Files: Vec<(String, u64)>, Suggested: Vec<usize>, Reply: std::sync::mpsc::Sender<Option<Vec<usize>>>, Cx: &mut gpui::App) {

	let Mains = crate::workspace::main_windows(Cx);
	let Win = Cx.active_window().filter(|W| Mains.iter().any(|M| M.window_id() == W.window_id())).or_else(|| Mains.first().copied());
	let Some(Win) = Win else {
		let _ = Reply.send(Some(Suggested));
		return;
	};
	let Fallback = Reply.clone();
	let Shown = Win.update(Cx, move |_, Window, Cx| crate::torrent_choice::open(Name, Files, Suggested, Reply, Window, Cx));
	if Shown.is_err() {
		let _ = Fallback.send(None);
	}

}

#[derive(Clone, Debug)]
pub enum Source {
	Link(String),
	TorrentFile(PathBuf),
	Follow(String),
}

fn history_source(Source: &Source, Url: &str, Status: &Value) -> String {
	match Source {
		Source::Follow(_) => Status.pointer("/files/0/uris/0/uri").and_then(Value::as_str).unwrap_or_default().to_string(),
		_ => Url.to_string(),
	}
}

pub fn base64(Data: &[u8]) -> String {

	const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	let mut Out = String::with_capacity(Data.len().div_ceil(3) * 4);
	for c in Data.chunks(3) {
		let N = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
		Out.push(T[(N >> 18) as usize & 63] as char);
		Out.push(T[(N >> 12) as usize & 63] as char);
		Out.push(if c.len() > 1 { T[(N >> 6) as usize & 63] as char } else { '=' });
		Out.push(if c.len() > 2 { T[N as usize & 63] as char } else { '=' });
	}
	Out

}

pub fn offer_pasted_link(Url: String, Dir: PathBuf, Cx: &mut gpui::App) {

	use crate::prompt::{Button, Kind};
	let Some(Win) = Cx.active_window() else { return };
	let _ = Win.update(Cx, move |_, Window, Cx| {
		crate::prompt::show(
			crate::t!("Bağlantı bu klasöre indirilsin mi?"),
			Some(Url.clone()),
			None,
			vec![
				Button::new(crate::t!("İndir"), Kind::Primary, move |_, _, Cx| {
					download(Url.clone(), Dir.clone(), Cx);
					Ok(())
				}),
				Button::cancel(),
			],
			Window,
			Cx,
		);
	});

}

pub fn download(Url: String, Dir: PathBuf, Cx: &mut gpui::App) {
	download_source(Source::Link(Url), Dir, Cx)
}

pub fn download_torrent(File: PathBuf, Dir: PathBuf, Cx: &mut gpui::App) {
	download_source(Source::TorrentFile(File), Dir, Cx)
}

pub fn download_source(Source: Source, Dir: PathBuf, Cx: &mut gpui::App) {

	let Label = match &Source {
		Source::Link(U) => label_of(U),
		Source::TorrentFile(p) => p.file_stem().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default(),
		Source::Follow(_) => crate::t!("tarayıcıdan").to_string(),
	};
	let Url = match &Source {
		Source::Link(U) => U.clone(),
		Source::TorrentFile(p) => p.display().to_string(),
		Source::Follow(G) => G.clone(),
	};
	let Title = format!("{} {}", crate::t!("İndiriliyor:"), Label);
	let ShownDir = Dir.clone();
	let (AskTx, mut AskRx) = futures::channel::mpsc::unbounded::<Ask>();
	let Card = Arc::new(std::sync::atomic::AtomicU64::new(0));
	let (WatchTx, mut WatchRx) = futures::channel::mpsc::unbounded::<(PathBuf, String, usize)>();
	{
		let Card = Card.clone();
		Cx.spawn(async move |Cx| {
			use futures::StreamExt;
			while let Some((path, Live, File)) = WatchRx.next().await {
				let Id = Card.load(std::sync::atomic::Ordering::Relaxed);
				let _ = Cx.update(|Cx| {
					let p = path.clone();
					let Run: std::rc::Rc<dyn Fn(&mut gpui::App)> = std::rc::Rc::new(move |Cx| watch(&Live, File, p.clone(), Cx));
					crate::status_center::set_live_action(Cx, Id, (crate::t!("İzle").to_string(), Run));
				});
			}
		})
		.detach();
	}
	Cx.spawn(async move |Cx| {
		use futures::StreamExt;
		while let Some((Name, Files, Suggested, Reply)) = AskRx.next().await {
			let _ = Cx.update(|Cx| ask_files(Name, Files, Suggested, Reply, Cx));
		}
	})
	.detach();
	let CardOfThread = Card.clone();
	let Notices = Cx.global::<crate::settings::Settings>().hd_torrent_notices;
	let Id = crate::status_center::start_with_id(
		Cx,
		Title,
		move |t: Arc<fw_win::fileops::Tracker>| {
			let Card = CardOfThread;
			let Rpc = match connect() {
				Ok(R) => R,
				Err(Unavailable::NotInstalled) => anyhow::bail!("{}", crate::t!("hyperdownload kurulu değil: Ayarlar › Eklentiler'den kurabilirsiniz")),
				Err(Unavailable::NoAnswer(E)) => anyhow::bail!("{E}"),
			};
			let Options = json!({ "dir": Dir.display().to_string() });
			let Gid = match &Source {
				Source::Link(U) => Rpc.call("aria2.addUri", vec![json!([U]), Options]),
				Source::TorrentFile(p) => {
					let Bytes = std::fs::read(p).map_err(|E| anyhow::anyhow!("{}: {E}", p.display()))?;
					Rpc.call("aria2.addTorrent", vec![json!(base64(&Bytes)), json!([]), Options])
				}
				Source::Follow(G) => Ok(json!(G)),
			}
			.map_err(anyhow::Error::msg)?;
			let Gid = Gid.as_str().unwrap_or_default().to_string();
			let mut Paused = false;
			let mut Asked = false;
			let mut Offered = false;
			let mut ToldStart = false;
			let mut WatchPath: Option<(PathBuf, String, usize)> = None;
			let mut Mark = PartMark(None);
			loop {
				std::thread::sleep(Duration::from_millis(300));
				if t.cancel.load(std::sync::atomic::Ordering::Relaxed) {
					let _ = Rpc.call("aria2.remove", vec![json!(Gid)]);
					let _ = Rpc.call("aria2.removeDownloadResult", vec![json!(Gid)]);
					return Ok(false);
				}
				let WantPause = t.paused.load(std::sync::atomic::Ordering::Relaxed);
				if WantPause != Paused {
					let _ = Rpc.call(if WantPause { "aria2.pause" } else { "aria2.unpause" }, vec![json!(Gid)]);
					Paused = WantPause;
				}
				let Ok(v) = Rpc.call("aria2.tellStatus", vec![json!(Gid)]) else { continue };
				let S = seen(&v);
				t.bytes.set(S.done, S.total.max(S.done));
				t.bytes.report_speed(S.speed);
				if let Some(p) = S.path.as_ref().filter(|_| S.total > 0 && v.get("hdKind").and_then(Value::as_str) != Some("torrent")) {
					Mark.set(p, S.done, S.total);
				}
				let CardId = Card.load(std::sync::atomic::Ordering::Relaxed);
				if CardId != 0 {
					let Shape = (S.status == "active" || S.status == "paused").then(|| crate::downloads_view::shape_of(&v));
					crate::downloads_view::set_shape(CardId, Shape);
				}
				let Name = S
					.path
					.as_ref()
					.filter(|_| v.get("hdKind").and_then(Value::as_str) != Some("torrent"))
					.and_then(|p| p.file_name())
					.map(|N| N.to_string_lossy().into_owned())
					.or_else(|| v.pointer("/bittorrent/info/name").and_then(Value::as_str).map(str::to_string));
				let Name = if crate::downloads_view::is_searching(&v) {
					Some(match Name {
						Some(N) if !N.is_empty() => format!("{N} · {}", crate::t!("Eşler aranıyor…")),
						_ => crate::t!("Eşler aranıyor…").to_string(),
					})
				} else {
					Name
				};
				(t.on_progress)(1, 0, Name);
				if S.status == "waiting" && v.get("hdChoice").and_then(Value::as_bool) == Some(true) && !Asked {
					Asked = true;
					let Choices = Rpc.call("hd.choices", vec![]).unwrap_or(Value::Null);
					let Mine = Choices.as_array().and_then(|A| A.iter().find(|c| c.get("gid").and_then(Value::as_str) == Some(Gid.as_str()))).cloned();
					if let Some(c) = Mine {
						let N = |v: &Value| v.as_str().and_then(|S| S.parse::<u64>().ok()).unwrap_or(0);
						let Files: Vec<(String, u64)> = c["files"].as_array().map(|A| A.iter().map(|F| (F["path"].as_str().unwrap_or_default().to_string(), N(&F["length"]))).collect()).unwrap_or_default();
						let Suggested: Vec<usize> = c["suggested"].as_array().map(|A| A.iter().map(|I| N(I) as usize).filter(|I| *I > 0).map(|I| I - 1).collect()).unwrap_or_default();
						let (Tx, Rx) = std::sync::mpsc::channel();
						let Name = c["name"].as_str().unwrap_or_default().to_string();
						let _ = AskTx.unbounded_send((Name, Files, Suggested, Tx));
						let Answer = loop {
							if t.cancel.load(std::sync::atomic::Ordering::Relaxed) {
								break None;
							}
							match Rx.recv_timeout(Duration::from_millis(300)) {
								Ok(A) => break A,
								Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
								Err(_) => break None,
							}
						};
						match Answer {
							Some(Files) => {
								let List: Vec<Value> = Files.iter().map(|I| json!((I + 1).to_string())).collect();
								Rpc.call("hd.choose", vec![json!(Gid), json!(List)]).map_err(anyhow::Error::msg)?;
							}
							None => {
								let _ = Rpc.call("aria2.remove", vec![json!(Gid)]);
								return Ok(false);
							}
						}
					}
					continue;
				}
				if !Offered && S.status == "active" && v.get("hdKind").and_then(Value::as_str) == Some("torrent") {
					let Main = v.get("hdMainFile").and_then(Value::as_str).and_then(|M| M.parse::<usize>().ok());
					let File = Main.and_then(|M| v["files"].as_array().and_then(|F| F.get(M - 1)).and_then(|F| F["path"].as_str()).map(str::to_string));
					let Live = v.get("gid").and_then(Value::as_str).unwrap_or(Gid.as_str());
					if let (Some(M), Some(File)) = (Main, File)
						&& fw_player::can_open(Path::new(&File))
						&& let Ok(Url) = Rpc.call("hd.streamUrl", vec![json!(Live), json!(M.to_string())])
						&& let Some(Url) = Url.as_str()
					{
						let Name = Path::new(&File).file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
						let _ = WatchTx.unbounded_send((crate::look::stream::path(Url, &Name), Live.to_string(), M));
						Offered = true;
						WatchPath = Some((crate::look::stream::path(Url, &Name), Live.to_string(), M));
					}
				}
				if Notices && !ToldStart && S.status == "active" && v.get("hdKind").and_then(Value::as_str) == Some("torrent") && !crate::downloads_view::is_searching(&v) {
					ToldStart = true;
					let Tname = v.get("hdTitle").and_then(Value::as_str).filter(|N| !N.is_empty()).or_else(|| v.pointer("/bittorrent/info/name").and_then(Value::as_str)).unwrap_or_default().to_string();
					torrent_notice(&Gid, crate::t!("Torrent indiriliyor"), &Tname, WatchPath.clone(), None);
				}
				match S.status.as_str() {
					"complete" => {
						let Torrent = v.get("hdKind").and_then(Value::as_str) == Some("torrent");
						let Tname = v.pointer("/bittorrent/info/name").and_then(Value::as_str).map(str::to_string);
						let Tdir = v.get("dir").and_then(Value::as_str).map(PathBuf::from);
						let Place = match (Torrent, &Tname, &Tdir) {
							(true, Some(N), Some(D)) => Some(D.join(N)),
							_ => S.path.clone(),
						};
						if Notices && Torrent && let Some(Place) = &Place {
							torrent_notice(&Gid, crate::t!("Torrent indirildi"), Tname.as_deref().unwrap_or_default(), None, Some(Place.clone()));
						}
						if let Some(Place) = Place {
							let Name = if Torrent { Tname.unwrap_or_default() } else { Place.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default() };
							crate::hd_history::record(crate::hd_history::Entry {
								name: Name,
								path: Place,
								size: S.total.max(S.done),
								source: history_source(&Source, &Url, &v),
								torrent: Torrent,
								finished_ms: crate::hd_history::now_ms(),
							});
						}
						let _ = Rpc.call("aria2.removeDownloadResult", vec![json!(Gid)]);
						if let Some(p) = S.path {
							t.results.lock().unwrap().push((PathBuf::from(&Url), p));
						}
						(t.on_progress)(1, 1, None);
						return Ok(true);
					}
					"error" => anyhow::bail!("{}", S.error),
					"removed" => return Ok(false),
					_ => {}
				}
			}
		},
		Some(Box::new(move |_ok, Cx| {
			let _ = (&ShownDir, Cx);
		})),
	);
	Card.store(Id, std::sync::atomic::Ordering::Relaxed);

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_download_from_the_browser_keeps_its_address_not_its_id() {

		let Status = json!({ "files": [{ "uris": [{ "uri": "https://example.com/a/photo.jpg", "status": "used" }] }] });
		let Follow = Source::Follow("0000000000000006".into());
		assert_eq!(history_source(&Follow, "0000000000000006", &Status), "https://example.com/a/photo.jpg");
		assert_eq!(history_source(&Follow, "0000000000000006", &json!({ "hdKind": "torrent" })), "");
		let Link = Source::Link("https://example.com/b.zip".into());
		assert_eq!(history_source(&Link, "https://example.com/b.zip", &Status), "https://example.com/b.zip");

	}

	#[test]
	fn a_manifest_without_a_known_extension_id_is_written_again() {

		let Old = json!({ "allowed_origins": ["chrome-extension://pbnficneolckhnkmpagjimjbhjahcepa/"] });
		assert!(!manifest_allows_all(&Old));
		let All: Vec<String> = EXTENSION_IDS.iter().map(|Id| format!("chrome-extension://{Id}/")).collect();
		assert!(manifest_allows_all(&json!({ "allowed_origins": All })));
		assert!(!manifest_allows_all(&json!({})));
		assert!(EXTENSION_IDS.iter().all(|Id| Id.len() == 32 && Id.bytes().all(|b| (b'a'..=b'p').contains(&b))), "an extension id is 32 letters a to p");

	}

	#[test]
	fn the_host_file_names_the_folder_chosen_in_settings() {

		let Data = Path::new("data-folder");
		let mut S = crate::settings::Settings::default();
		S.hd_downloads = "chosen-folder".into();
		let Host = host_file(&S, Data, Some(Path::new("foldwick.exe")));
		assert_eq!(Host["downloads"], json!("chosen-folder"));
		assert_eq!(Host["data"], json!("data-folder"));
		assert_eq!(Host["foldwick"], json!("foldwick.exe"));
		S.hd_downloads = "  ".into();
		let Host = host_file(&S, Data, None);
		assert!(Host["downloads"].as_str().is_some_and(|d| !d.trim().is_empty()));
		assert_ne!(Host["downloads"], json!("chosen-folder"));

	}

	#[test]
	fn a_status_is_read_from_arias_strings() {

		let v = json!({ "status": "active", "totalLength": "1000", "completedLength": "250", "downloadSpeed": "50",
						"files": [{ "path": "C:\\d\\a.zip" }], "errorMessage": "" });
		let S = seen(&v);
		assert_eq!((S.status.as_str(), S.total, S.done, S.speed), ("active", 1000, 250, 50));
		assert_eq!(S.path, Some(PathBuf::from("C:\\d\\a.zip")));
		assert_eq!(seen(&json!({ "files": [{ "path": "" }] })).path, None);

	}

	#[test]
	fn base64_is_the_standard_one() {

		assert_eq!(base64(b""), "");
		assert_eq!(base64(b"f"), "Zg==");
		assert_eq!(base64(b"fo"), "Zm8=");
		assert_eq!(base64(b"foo"), "Zm9v");
		assert_eq!(base64(b"foobar"), "Zm9vYmFy");
		assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");

	}

	#[test]
	fn a_plain_browser_exe_counts_only_from_yandex_s_folder() {

		use std::path::Path;
		assert!(super::in_folder(Path::new(r"C:\Program Files\Yandex\YandexBrowser\Application\browser.exe"), Some("yandex")));
		assert!(super::in_folder(Path::new(r"C:\Users\a\AppData\Local\Yandex\YandexBrowser\Application\browser.exe"), Some("yandex")));
		assert!(!super::in_folder(Path::new(r"C:\Program Files\Other\browser.exe"), Some("yandex")), "another program called browser.exe");
		assert!(super::in_folder(Path::new(r"C:\Program Files\Google\Chrome\Application\chrome.exe"), None));

	}

	#[test]
	fn opera_gx_is_told_from_opera_by_its_folder() {

		use std::path::Path;
		assert_eq!(super::opera_name("Opera", Path::new(r"C:\Users\a\AppData\Local\Programs\Opera GX\opera.exe")), "Opera GX");
		assert_eq!(super::opera_name("Opera", Path::new(r"D:\Browsers\OperaGX\opera.exe")), "Opera GX");
		assert_eq!(super::opera_name("Opera", Path::new(r"C:\Users\a\AppData\Local\Programs\Opera\opera.exe")), "Opera");
		assert_eq!(super::opera_name("Vivaldi", Path::new(r"D:\Opera GX\vivaldi.exe")), "Vivaldi");

	}

	#[test]
	fn links_and_their_names() {

		assert!(is_link("https://example.com/a.zip"));
		assert!(is_link(" magnet:?xt=urn:btih:abc&dn=Big+Buck+Bunny "));
		assert!(!is_link("C:\\folder"));
		assert!(!is_link("https://a b"));
		assert_eq!(label_of("https://example.com/files/a.zip?x=1"), "a.zip");
		assert_eq!(label_of("magnet:?xt=urn:btih:abc&dn=Big+Buck+Bunny"), "Big Buck Bunny");

	}
}

#[cfg(test)]
mod e2e {
	use super::*;
	use std::io::{BufRead, BufReader, Write};

	#[test]
	#[ignore]
	fn a_link_is_downloaded_through_the_installed_add_on() {

		let Zip = PathBuf::from(std::env::var("HD_TEST_ZIP").expect("HD_TEST_ZIP"));
		let Tmp = std::env::temp_dir().join(format!("fw-hd-e2e-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Tmp);
		std::fs::create_dir_all(Tmp.join("out")).unwrap();
		unsafe { std::env::set_var("FOLDWICK_CONFIG_DIR", Tmp.join("cfg")) };
		use sha2::Digest;
		let Sha: String = sha2::Sha256::digest(std::fs::read(&Zip).unwrap()).iter().map(|B| format!("{B:02x}")).collect();
		let mut Info = crate::addons::AddonInfo { id: ID.into(), name: "hyperdownload".into(), version: "0.1.0".into(), license: "MIT".into(), source: String::new(), extension: None, files: Default::default(), experimental: false, by: None, author: None, icon: None, summary: None, description: None, usage: None, screenshots: Vec::new(), uninstall: None };
		Info.files.insert(crate::addons::arch().into(), crate::addons::FileRef { url: Zip.display().to_string(), sha256: Sha, size: 0 });
		crate::addons::install(&Info, &|_, _| {}, &|| false).unwrap();
		let Body: Vec<u8> = (0..3_000_000u32).map(|I| (I.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
		let Listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let Port = Listener.local_addr().unwrap().port();
		let Served = std::sync::Arc::new(Body.clone());
		std::thread::spawn(move || {
			for c in Listener.incoming().flatten() {
				let B = Served.clone();
				std::thread::spawn(move || {
					let mut R = BufReader::new(c.try_clone().unwrap());
					let (mut Range, mut Line) = (None, String::new());
					loop {
						Line.clear();
						if R.read_line(&mut Line).unwrap_or(0) == 0 || Line.trim().is_empty() {
							break;
						}
						if let Some(v) = Line.to_ascii_lowercase().strip_prefix("range: bytes=") {
							let (A, Z) = v.trim().split_once('-').unwrap();
							Range = Some((A.parse::<usize>().unwrap(), Z.parse::<usize>().ok()));
						}
					}
					let mut c = c;
					let N = B.len();
					let (A, Z) = Range.map_or((0, N - 1), |(A, Z)| (A, Z.unwrap_or(N - 1).min(N - 1)));
					let Head = if Range.is_some() {
						format!("HTTP/1.1 206 P\r\nContent-Length: {}\r\nContent-Range: bytes {A}-{Z}/{N}\r\nConnection: close\r\n\r\n", Z + 1 - A)
					} else {
						format!("HTTP/1.1 200 OK\r\nContent-Length: {N}\r\nConnection: close\r\n\r\n")
					};
					let _ = c.write_all(Head.as_bytes());
					let _ = c.write_all(&B[A..=Z]);
				});
			}
		});
		let Started = Instant::now();
		let Rpc = connect().unwrap_or_else(|E| panic!("{E:?}"));
		eprintln!("the add-on answered after {:?}", Started.elapsed());
		let Gid = Rpc.call("aria2.addUri", vec![json!([format!("http://127.0.0.1:{Port}/e2e.bin")]), json!({ "dir": Tmp.join("out").display().to_string() })]).unwrap();
		let mut Last = Seen::default();
		for _ in 0..200 {
			std::thread::sleep(Duration::from_millis(100));
			Last = seen(&Rpc.call("aria2.tellStatus", vec![Gid.clone()]).unwrap());
			if Last.status == "complete" || Last.status == "error" {
				break;
			}
		}
		assert_eq!(Last.status, "complete", "{Last:?}");
		assert_eq!(std::fs::read(Tmp.join("out").join("e2e.bin")).unwrap(), Body);
		assert!(connect().is_ok());
		let _ = Rpc.call("aria2.shutdown", vec![]);
		std::thread::sleep(Duration::from_millis(800));
		unsafe { std::env::remove_var("FOLDWICK_CONFIG_DIR") };
		let _ = std::fs::remove_dir_all(&Tmp);

	}
}
