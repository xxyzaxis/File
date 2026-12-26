use gpui::AppContext;
use parking_lot::Mutex;
use fw_core::{Entry, EntryKind, attrs, hyperdrive::CloudPath};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

pub(crate) mod account;
pub(crate) mod mount;
pub(crate) mod transfer;

pub const ID: &str = "hyperdrive";
const STARTUP: Duration = Duration::from_secs(15);
const REQUEST: Duration = Duration::from_secs(20);
const MAX_REPLY: u64 = 4 * 1024 * 1024;
const MAX_LIST: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudError {
	Disabled,
	NotInstalled,
	Startup,
	Timeout,
	Denied,
	Missing,
	Unsupported,
	InvalidReply,
	Disconnected,
	Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
	Setting,
	Addons,
	Retry,
}

impl CloudError {
	pub fn recovery(self) -> Recovery {
		match self {
			Self::Disabled => Recovery::Setting,
			Self::NotInstalled => Recovery::Addons,
			_ => Recovery::Retry,
		}
	}

	pub fn message(self) -> &'static str {
		match self {
			Self::Disabled => crate::t!("hyperdrive hesapları kapalı"),
			Self::NotInstalled => crate::t!("hyperdrive eklentisi kurulu değil"),
			Self::Timeout => crate::t!("hyperdrive klasörü okunurken zaman aşımına uğrandı"),
			Self::Denied => crate::t!("hyperdrive klasörüne erişim reddedildi"),
			Self::Missing => crate::t!("hyperdrive hesabı veya klasörü bulunamadı"),
			Self::Busy => crate::t!("Diğer hyperdrive klasörleri yükleniyor"),
			Self::Startup | Self::Disconnected => crate::t!("hyperdrive yanıt vermedi"),
			Self::Unsupported | Self::InvalidReply => crate::t!("hyperdrive klasörü okunamadı"),
		}
	}
}

#[derive(Default)]
struct Attempt {
	ready: OnceLock<Result<RcClient, CloudError>>,
	cache_lock: OnceLock<std::fs::File>,
	jobs: Mutex<std::collections::HashSet<u64>>,
	child: Mutex<Option<OwnedChild>>,
}

impl Attempt {
	fn stop(&self) {

		if let Some(Ok(Client)) = self.ready.get() {
			let Jobs = std::mem::take(&mut *self.jobs.lock());
			let Until = Instant::now() + Duration::from_secs(5);
			for Id in Jobs {
				let Ok(Left) = remaining(Until) else { break };
				let _ = Client.post(Request::Stop(Id), Left);
			}
		}
		let child = self.child.lock().take();
		drop(child);

	}

	fn alive(&self) -> bool {
		self.child.lock().as_mut().is_some_and(OwnedChild::alive)
	}
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Accounts {
	#[default]
	Hidden,
	Loading,
	Ready(Arc<[String]>),
	Failed,
}

fn changes() -> u64 {
	crate::addons::CHANGES.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Default)]
struct Manager {
	enabled: bool,
	transfers: usize,
	configuring: bool,
	changing: bool,
	generation: u64,
	attempt: Option<Arc<Attempt>>,
	seen: Option<u64>,
	accounts: Accounts,
	drives: mount::Drives,
}

static MANAGER: Mutex<Manager> = Mutex::new(Manager {
	enabled: false, transfers: 0, configuring: false, changing: false, generation: 0, attempt: None, seen: None, accounts: Accounts::Hidden,
	drives: mount::Drives::new(),
});

impl Manager {
	fn begin(&mut self) -> Result<(u64, Arc<Attempt>), CloudError> {

		if !self.enabled || self.changing {
			return Err(CloudError::Disabled);
		}
		if self.attempt.as_ref().and_then(|A| A.ready.get()).is_some_and(Result::is_err) {
			self.invalidate();
		}
		self.seen.get_or_insert_with(changes);
		let Slot = self.attempt.get_or_insert_with(Default::default);
		Ok((self.generation, Slot.clone()))

	}

	fn invalidate(&mut self) -> Option<Arc<Attempt>> {

		self.generation = self.generation.wrapping_add(1);
		self.seen = None;
		self.accounts = Accounts::Hidden;
		self.drives = mount::Drives::new();
		self.attempt.take()

	}

	fn publish(&mut self, Generation: u64, Result: Result<Arc<[String]>, CloudError>) {
		if Generation == self.generation && self.enabled && !self.changing {
			self.accounts = match Result {
				Ok(Names) => Accounts::Ready(Names),
				Err(CloudError::NotInstalled | CloudError::Disabled) => Accounts::Hidden,
				Err(_) => Accounts::Failed,
			};
		}
	}

	fn request(&mut self, Changes: u64, Force: bool) -> Option<(u64, bool)> {

		if !self.enabled || self.changing || self.configuring || self.accounts == Accounts::Loading || Force && self.accounts == Accounts::Hidden {
			return None;
		}
		if self.seen? == Changes && !Force {
			return None;
		}
		let Connected = match &self.attempt {
			Some(A) => A.ready.get()?.is_ok(),
			None => false,
		};
		self.seen = Some(Changes);
		self.drives.probed = false;
		self.drives.available = false;
		if self.accounts != Accounts::Hidden {
			self.accounts = Accounts::Loading;
		}
		Some((self.generation, Connected))

	}
}

pub fn accounts(Cx: &mut gpui::App) -> Accounts {

	refresh(false, Cx);
	mount::probe(Cx);
	MANAGER.lock().accounts.clone()

}

pub fn refresh(Force: bool, Cx: &mut gpui::App) {

	let Version = changes();
	let Some((Generation, Connected)) = MANAGER.lock().request(Version, Force) else { return };
	if Force {
		Cx.refresh_windows();
	}
	let Task = Cx.background_spawn(async move {
		if Connected && program().is_none() {
			let Old = {
				let mut State = MANAGER.lock();
				if State.generation != Generation {
					return;
				}
				if State.drives.active() {
					State.accounts = Accounts::Failed;
					return;
				}
				let Old = State.invalidate();
				State.seen = Some(Version);
				Old
			};
			if let Some(Old) = Old {
				Old.stop();
			}
			return;
		}
		if current(Generation).is_err() {
			return;
		}
		if let Ok(Client) = connect() && Connected && Client.generation == Generation {
			let Result = Client.list_remotes(None).map(Arc::from);
			MANAGER.lock().publish(Generation, Result);
		}
	});
	Cx.spawn(async move |Cx| {
		Task.await;
		Cx.update(|Cx| {
			mount::reconcile(Generation, Cx);
			Cx.refresh_windows();
		});
	}).detach();

}

pub fn apply(Enabled: bool, Cx: &mut gpui::App) {

	let Old = {
		let mut State = MANAGER.lock();
		if State.enabled == Enabled {
			return;
		}
		State.enabled = Enabled;
		State.invalidate()
	};
	let Task = Cx.background_spawn(async move {
		if let Some(Old) = Old {
			Old.stop();
		}
		if Enabled {
			let _ = connect();
		}
	});
	Cx.spawn(async move |Cx| {
		Task.await;
		Cx.update(|Cx| Cx.refresh_windows());
	}).detach();

}

pub fn failed() -> bool {
	MANAGER.lock().attempt.as_ref().and_then(|A| A.ready.get()).is_some_and(Result::is_err)
}

pub fn change_files(F: impl FnOnce() -> Result<(), String>, Removing: bool) -> Result<(), String> {

	static FILES: Mutex<()> = Mutex::new(());
	let _files = FILES.lock();
	let Old = {
		let mut State = MANAGER.lock();
		if State.configuring {
			return Err(account::busy().into());
		}
		if State.drives.active() {
			return Err(crate::t!("Önce hyperdrive sürücülerini ayırın.").into());
		}
		if State.transfers != 0 {
			return Err(crate::t!("hyperdrive aktarımı sürüyor. Bittiğinde yeniden deneyin.").into());
		}
		State.changing = true;
		State.invalidate()
	};
	if let Some(Old) = Old {
		Old.stop();
	}
	let Result = F();
	let Restart = {
		let mut State = MANAGER.lock();
		State.changing = false;
		if Removing && Result.is_ok() {
			State.enabled = false;
		}
		State.enabled
	};
	if Restart {
		let _ = connect();
	}
	Result

}

pub fn shutdown() {

	let Old = {
		let mut State = MANAGER.lock();
		State.enabled = false;
		State.invalidate()
	};
	if let Some(Old) = Old {
		Old.stop();
	}

}

struct OwnedChild {
	process: Child,
	_job: Option<std::os::windows::io::OwnedHandle>,
}

impl OwnedChild {
	fn alive(&mut self) -> bool {
		matches!(self.process.try_wait(), Ok(None))
	}
}

impl Drop for OwnedChild {
	fn drop(&mut self) {

		let _ = self.process.kill();
		let Until = Instant::now() + Duration::from_secs(2);
		while self.alive() && Instant::now() < Until {
			std::thread::sleep(Duration::from_millis(20));
		}

	}
}

#[derive(Clone)]
pub struct RcClient {
	generation: u64,
	port: u16,
	authorization: Arc<str>,
}

fn current(Generation: u64) -> Result<(), CloudError> {
	if MANAGER.lock().generation == Generation { Ok(()) } else { Err(CloudError::Disconnected) }
}

pub fn connect() -> Result<RcClient, CloudError> {

	for Retry in 0..2 {
		let (Generation, Attempt) = MANAGER.lock().begin()?;
		let Result = Attempt.ready.get_or_init(|| {
			match launch(Generation, &Attempt) {
				Ok((Client, Names)) => {
					MANAGER.lock().publish(Generation, Ok(Names));
					Ok(Client)
				}
				Err(Error) => {
					Attempt.stop();
					MANAGER.lock().publish(Generation, Err(Error));
					Err(Error)
				}
			}
		});
		current(Generation)?;
		let Client = Result.as_ref().map_err(|E| *E)?;
		if Attempt.alive() {
			return Ok(Client.clone());
		}
		let mut State = MANAGER.lock();
		if State.generation != Generation {
			return Err(CloudError::Disconnected);
		}
		State.invalidate();
		if Retry == 1 {
			State.seen = Some(changes());
			State.accounts = Accounts::Failed;
		}
	}
	Err(CloudError::Disconnected)

}

fn command(Exe: &Path, Dir: &Path, Config: &Path, User: &str, Pass: &str) -> Command {

	use std::os::windows::process::CommandExt;
	let mut Cmd = Command::new(Exe);
	for (Name, _) in std::env::vars_os() {
		if Name.to_string_lossy().get(..7).is_some_and(|S| S.eq_ignore_ascii_case("RCLONE_")) {
			Cmd.env_remove(Name);
		}
	}
	Cmd.env("RCLONE_RC_USER", User).env("RCLONE_RC_PASS", Pass)
		.args(["rcd", "--rc-addr", "127.0.0.1:0", "--rc-no-auth=false", "--log-level", "NOTICE", "--ask-password=false"])
		.arg("--config").arg(Config)
		.arg("--cache-dir").arg(Dir.join("cache"))
		.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())
		.creation_flags(0x0800_0000);
	Cmd

}

fn notice_port(Line: &str) -> Option<u16> {

	let (_, Notice) = Line.trim_end().split_once("NOTICE")?;
	let Address = Notice.trim_start().strip_prefix(':')?.trim_start().strip_prefix("Serving remote control on ")?;
	let Address = Address.strip_prefix('[').and_then(|A| A.strip_suffix(']')).unwrap_or(Address);
	let Digits = Address.strip_suffix('/').unwrap_or(Address).strip_prefix("http://127.0.0.1:")?;
	if !Digits.bytes().all(|B| B.is_ascii_digit()) {
		return None;
	}
	Digits.parse::<u16>().ok().filter(|P| *P != 0)

}

fn read_notice(Stderr: impl Read, Tx: mpsc::Sender<u16>) {

	let mut Reader = BufReader::new(Stderr);
	let mut Line = Vec::new();
	loop {
		Line.clear();
		if !matches!(Reader.by_ref().take(8192).read_until(b'\n', &mut Line), Ok(1..)) {
			return;
		}
		if !Line.ends_with(b"\n") {
			if Reader.skip_until(b'\n').unwrap_or(0) == 0 {
				return;
			}
			continue;
		}
		if let Some(Port) = std::str::from_utf8(&Line).ok().and_then(notice_port) {
			let _ = Tx.send(Port);
			break;
		}
	}
	drop(Tx);
	let _ = std::io::copy(&mut Reader, &mut std::io::sink());

}

fn remaining(Deadline: Instant) -> Result<Duration, CloudError> {
	Deadline.checked_duration_since(Instant::now()).filter(|D| !D.is_zero()).ok_or(CloudError::Timeout)
}

fn program() -> Option<std::path::PathBuf> {
	crate::addons::program(ID)
}

fn data_dir() -> Option<std::path::PathBuf> {
	Some(crate::settings::local_data_dir()?.join("rclone"))
}

fn config_file() -> Option<std::path::PathBuf> {

	let File = crate::settings::app_dir()?.join("rclone").join("rclone.conf");
	if !File.exists() {
		if let Some(Old) = data_dir().map(|D| D.join("rclone.conf")).filter(|O| O.exists()) {
			let _ = std::fs::create_dir_all(File.parent()?);
			if std::fs::rename(&Old, &File).is_err() && std::fs::copy(&Old, &File).is_ok() {
				let _ = std::fs::remove_file(&Old);
			}
		}
	}
	Some(File)

}

fn launch(Generation: u64, Attempt: &Attempt) -> Result<(RcClient, Arc<[String]>), CloudError> {

	let Deadline = Instant::now() + STARTUP;
	let Exe = program().ok_or(CloudError::NotInstalled)?;
	{
		let mut State = MANAGER.lock();
		if State.generation != Generation {
			return Err(CloudError::Disconnected);
		}
		State.accounts = Accounts::Loading;
	}
	let Dir = data_dir().ok_or(CloudError::Startup)?;
	let Exe = std::path::absolute(Exe).map_err(|_| CloudError::Startup)?;
	let Dir = std::path::absolute(Dir).map_err(|_| CloudError::Startup)?;
	std::fs::create_dir_all(Dir.join("cache")).map_err(|_| CloudError::Startup)?;
	let Config = config_file().and_then(|c| std::path::absolute(c).ok()).ok_or(CloudError::Startup)?;
	std::fs::create_dir_all(Config.parent().ok_or(CloudError::Startup)?).map_err(|_| CloudError::Startup)?;
	let Secret = || fw_win::helper::secret().map(|Bytes| crate::hyperdownload::base64(&Bytes)).ok_or(CloudError::Startup);
	let (User, Pass) = (Secret()?, Secret()?);
	let Stderr = {
		let mut Slot = Attempt.child.lock();
		current(Generation)?;
		remaining(Deadline)?;
		let Process = command(&Exe, &Dir, &Config, &User, &Pass).spawn().map_err(|_| CloudError::Startup)?;
		let mut child = OwnedChild { process: Process, _job: None };
		child._job = Some(fw_win::helper::private_job(&child.process).map_err(|_| CloudError::Startup)?);
		let Stderr = child.process.stderr.take().ok_or(CloudError::Startup)?;
		*Slot = Some(child);
		Stderr
	};
	let (Tx, Rx) = mpsc::channel();
	std::thread::Builder::new().name("rclone-stderr".into()).spawn(move || read_notice(Stderr, Tx)).map_err(|_| CloudError::Startup)?;
	let Port = loop {
		current(Generation)?;
		if !Attempt.alive() {
			return Err(CloudError::Startup);
		}
		match Rx.recv_timeout(remaining(Deadline)?.min(Duration::from_millis(100))) {
			Ok(Port) => break Port,
			Err(mpsc::RecvTimeoutError::Disconnected) => return Err(CloudError::Startup),
			Err(mpsc::RecvTimeoutError::Timeout) => {}
		}
	};
	let Basic = crate::hyperdownload::base64(format!("{User}:{Pass}").as_bytes());
	let Client = RcClient { generation: Generation, port: Port, authorization: format!("Basic {Basic}").into() };
	current(Generation)?;
	let Names = check_access(Client.post(Request::Probe, remaining(Deadline)?), || Client.list_remotes(Some(Deadline)))?;
	remaining(Deadline)?;
	if !Attempt.alive() {
		return Err(CloudError::Startup);
	}
	Ok((Client, Names.into()))

}

fn check_access(Anonymous: Result<Vec<u8>, CloudError>, SignedIn: impl FnOnce() -> Result<Vec<String>, CloudError>) -> Result<Vec<String>, CloudError> {
	match Anonymous {
		Err(CloudError::Denied) => SignedIn(),
		Err(E) => Err(E),
		Ok(_) => Err(CloudError::Startup),
	}
}

fn http_error(Error: ureq::Error) -> CloudError {
	match Error {
		ureq::Error::Timeout(_) => CloudError::Timeout,
		ureq::Error::BodyExceedsLimit(_) => CloudError::InvalidReply,
		_ => CloudError::Disconnected,
	}
}

fn status(Code: u16) -> Result<(), CloudError> {
	match Code {
		200 => Ok(()),
		401 | 403 => Err(CloudError::Denied),
		404 => Err(CloudError::Missing),
		405 | 501 => Err(CloudError::Unsupported),
		408 | 504 => Err(CloudError::Timeout),
		_ => Err(CloudError::InvalidReply),
	}
}

fn decode_remotes(Bytes: &[u8]) -> Result<Vec<String>, CloudError> {

	let Reply: Value = serde_json::from_slice(Bytes).map_err(|_| CloudError::InvalidReply)?;
	if Reply.get("error").is_some() {
		return Err(CloudError::InvalidReply);
	}
	match Reply.get("remotes") {
		Some(Value::Null) => Ok(Vec::new()),
		Some(Value::Array(Names)) => Names.iter().map(|Name| {
			Name.as_str().filter(|S| !S.trim().is_empty() && !S.chars().any(char::is_control))
				.map(str::to_owned).ok_or(CloudError::InvalidReply)
		}).collect(),
		_ => Err(CloudError::InvalidReply),
	}

}

fn agent(timeout: Duration) -> ureq::Agent {
	ureq::Agent::config_builder()
		.proxy(None)
		.max_redirects(0)
		.http_status_as_error(false)
		.timeout_connect(Some(Duration::from_secs(2).min(timeout)))
		.timeout_global(Some(timeout))
		.build().into()
}

#[derive(Clone, Copy)]
enum Request<'a> {
	Probe,
	Accounts,
	Providers,
	Create(&'a account::Setup),
	Continue(&'a account::Setup, &'a str, &'a str),
	StopOAuth,
	Mount(&'a str, char, bool),
	Unmount(char),
	Mounts,
	VfsStats(&'a str),
	VfsQueue(&'a str),
	List(&'a CloudPath),
	Stat(&'a CloudPath),
	Tree(&'a CloudPath),
	Submit(&'a transfer::Job),
	Change(&'a transfer::edit::Change),
	Status(u64),
	Stop(u64),
	Stats(&'a str),
}

impl Request<'_> {
	fn parts(&self) -> (&'static str, Value, u64) {
		match self {
			Self::Probe | Self::Accounts => ("config/listremotes", json!({}), MAX_REPLY),
			Self::Providers => ("config/providers", json!({}), MAX_LIST),
			Self::Create(Setup) => ("config/create", Setup.body(None), MAX_REPLY),
			Self::Continue(Setup, State, Result) => ("config/update", Setup.body(Some((State, Result))), MAX_REPLY),
			Self::StopOAuth => ("config/oauthstop", json!({}), MAX_REPLY),
			Self::Mount(Name, Letter, ReadOnly) => ("mount/mount", json!({
				"fs": format!("{Name}:"), "mountPoint": format!("{Letter}:"),
				"network_mode": true, "volname": format!("hyperdrive-{Letter}"),
				"read_only": ReadOnly, "vfs_cache_mode": if *ReadOnly { "off" } else { "writes" }
			}), MAX_REPLY),
			Self::Unmount(Letter) => ("mount/unmount", json!({"mountPoint": format!("{Letter}:")}), MAX_REPLY),
			Self::Mounts => ("mount/listmounts", json!({}), MAX_REPLY),
			Self::VfsStats(Name) => ("vfs/stats", json!({"fs": format!("{Name}:")}), MAX_REPLY),
			Self::VfsQueue(Name) => ("vfs/queue", json!({"fs": format!("{Name}:")}), MAX_REPLY),
			Self::List(Folder) => ("operations/list", json!({
				"fs": format!("{}:", Folder.remote()), "remote": Folder.path(), "opt": {"recurse": false}
			}), MAX_LIST),
			Self::Stat(Item) => ("operations/stat", json!({
				"fs": format!("{}:", Item.remote()), "remote": Item.path()
			}), MAX_REPLY),
			Self::Tree(Folder) => ("operations/list", json!({
				"fs": format!("{}:{}", Folder.remote(), Folder.path()), "remote": "", "opt": {"recurse": true}
			}), MAX_LIST),
			Self::Submit(Job) => Job.parts(),
			Self::Change(Change) => Change.parts(),
			Self::Status(Id) => ("job/status", json!({"jobid": Id}), MAX_REPLY),
			Self::Stop(Id) => ("job/stop", json!({"jobid": Id}), MAX_REPLY),
			Self::Stats(Group) => ("core/stats", json!({"group": Group, "short": true}), MAX_REPLY),
		}
	}
}

impl RcClient {
	fn post(&self, Request: Request<'_>, timeout: Duration) -> Result<Vec<u8>, CloudError> {

		let (Method, Body, Limit) = Request.parts();
		let Url = format!("http://127.0.0.1:{}/{Method}", self.port);
		let mut Req = agent(timeout).post(Url).header("Content-Type", "application/json");
		if !matches!(Request, Request::Probe) {
			Req = Req.header("Authorization", self.authorization.as_ref());
		}
		let Response = Req.send(Body.to_string()).map_err(http_error)?;
		status(Response.status().as_u16())?;
		Response.into_body().into_with_config().limit(Limit).read_to_vec().map_err(http_error)

	}

	pub fn list_remotes(&self, Deadline: Option<Instant>) -> Result<Vec<String>, CloudError> {

		let Attempt = {
			let State = MANAGER.lock();
			if State.generation != self.generation {
				return Err(CloudError::Disconnected);
			}
			State.attempt.clone().ok_or(CloudError::Disconnected)?
		};
		if !Attempt.alive() {
			return Err(CloudError::Disconnected);
		}
		let timeout = Deadline.map(remaining).transpose()?.unwrap_or(REQUEST).min(REQUEST);
		let Result = self.post(Request::Accounts, timeout).and_then(|Bytes| decode_remotes(&Bytes));
		current(self.generation)?;
		Result

	}
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Listed {
	name: String,
	is_dir: bool,
	size: Option<i64>,
	mod_time: Option<String>,
}

fn decode_list(Bytes: &[u8]) -> Result<Vec<Entry>, CloudError> {
	decode_listing(Bytes, &mut Default::default())
}

fn decode_listing(Bytes: &[u8], Unknown: &mut std::collections::HashSet<String>) -> Result<Vec<Entry>, CloudError> {

	fn items<'de, D: serde::Deserializer<'de>>(D: D) -> Result<Vec<Listed>, D::Error> {

		use serde::Deserialize;
		Ok(Option::<Vec<Listed>>::deserialize(D)?.unwrap_or_default())

	}
	#[derive(serde::Deserialize)]
	struct Reply {
		#[serde(deserialize_with = "items")]
		list: Vec<Listed>,
		error: Option<serde::de::IgnoredAny>,
	}
	let Reply: Reply = serde_json::from_slice(Bytes).map_err(|_| CloudError::InvalidReply)?;
	if Reply.error.is_some() {
		return Err(CloudError::InvalidReply);
	}
	Reply.list.into_iter().map(|Item| {
		if !fw_core::hyperdrive::valid_leaf(&Item.name) {
			return Err(CloudError::InvalidReply);
		}
		let mut Flags = if Item.name.starts_with('.') { attrs::HIDDEN } else { 0 };
		let (Kind, Size) = if Item.is_dir {
			Flags |= attrs::DIRECTORY;
			(EntryKind::Dir, 0)
		} else {
			if Item.size.is_none_or(|N| N < 0) { Unknown.insert(Item.name.clone()); }
			(EntryKind::File, Item.size.unwrap_or(0).max(0) as u64)
		};
		let Modified = Item.mod_time.as_deref().filter(|S| !S.starts_with("0001-01-01T00:00:00"))
			.and_then(|S| chrono::DateTime::parse_from_rfc3339(S).ok()).map_or(0, |t| t.timestamp_millis());
		Ok(Entry::new(&Item.name, Kind, Size, Modified, 0, Flags))
	}).collect()

}

impl Manager {
	fn authorize(&self, Generation: u64, Folder: &CloudPath) -> Result<(), CloudError> {

		if !self.enabled || self.changing || self.generation != Generation {
			return Err(CloudError::Disabled);
		}
		match &self.accounts {
			Accounts::Ready(Names) if Names.iter().any(|N| N == Folder.remote()) => Ok(()),
			Accounts::Ready(_) => Err(CloudError::Missing),
			Accounts::Loading => Err(CloudError::Busy),
			_ => Err(CloudError::Disconnected),
		}

	}
}

pub fn enabled() -> bool {

	let State = MANAGER.lock();
	State.enabled && !State.changing

}

pub fn unavailable() -> CloudError {
	if program().is_none() { CloudError::NotInstalled } else { CloudError::Disabled }
}

type ReadFolder = Box<dyn FnOnce() + Send>;

fn readers() -> &'static mpsc::SyncSender<ReadFolder> {

	static READERS: OnceLock<mpsc::SyncSender<ReadFolder>> = OnceLock::new();
	READERS.get_or_init(|| {
		let (Tx, Rx) = mpsc::sync_channel::<ReadFolder>(32);
		let Rx = Arc::new(Mutex::new(Rx));
		for _ in 0..4 {
			let Rx = Rx.clone();
			let _ = std::thread::Builder::new().name("fw-hyperdrive-list".into()).spawn(move || loop {
				let Next = Rx.lock().recv();
				let Ok(read) = Next else { break };
				read();
			});
		}
		Tx
	})

}

pub fn is_current(Generation: u64) -> bool {
	current(Generation).is_ok()
}

pub async fn list<T: Send + 'static>(
	Folder: CloudPath,
	Cancel: Arc<std::sync::atomic::AtomicBool>,
	Prepare: impl FnOnce(Vec<Entry>) -> T + Send + 'static,
) -> Result<(u64, T, std::collections::HashSet<String>), CloudError> {

	use std::sync::atomic::Ordering;
	let Initial = MANAGER.lock().generation;
	let (Tx, Rx) = futures::channel::oneshot::channel();
	readers().try_send(Box::new(move || {
		let Stopped = || Cancel.load(Ordering::Relaxed) || Tx.is_canceled();
		if Stopped() || current(Initial).is_err() {
			return;
		}
		if program().is_none() {
			let _ = Tx.send(Err(CloudError::NotInstalled));
			return;
		}
		let Result = connect().and_then(|Client| {
			if matches!(MANAGER.lock().accounts, Accounts::Failed) {
				let Names = Client.list_remotes(None)?;
				MANAGER.lock().publish(Client.generation, Ok(Names.into()));
			}
			MANAGER.lock().authorize(Client.generation, &Folder)?;
			if Stopped() {
				return Err(CloudError::Disconnected);
			}
			let Bytes = Client.post(Request::List(&Folder), REQUEST)?;
			current(Client.generation)?;
			if Stopped() {
				return Err(CloudError::Disconnected);
			}
			let mut Unknown = Default::default();
			let Entries = decode_listing(&Bytes, &mut Unknown)?;
			let View = Prepare(Entries);
			MANAGER.lock().authorize(Client.generation, &Folder)?;
			Ok((Client.generation, View, Unknown))
		});
		let _ = Tx.send(Result);
	})).map_err(|_| CloudError::Busy)?;
	let Result = Rx.await.map_err(|_| CloudError::Disconnected)??;
	current(Result.0)?;
	Ok(Result)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn list_addresses_one_level_of_a_known_account() {

		let Work = CloudPath::root("Work").unwrap();
		let (Method, Body, Limit) = Request::List(&Work).parts();
		assert_eq!(Method, "operations/list");
		assert_eq!(Body, json!({"fs":"Work:", "remote":"", "opt":{"recurse":false}}));
		assert_eq!(Limit, MAX_LIST);
		let Sub = Work.child("Photos").unwrap().child("İzmir").unwrap();
		assert_eq!(Request::List(&Sub).parts().1, json!({"fs":"Work:", "remote":"Photos/İzmir", "opt":{"recurse":false}}));
		let mut State = Manager { enabled: true, ..Default::default() };
		State.publish(0, Ok(vec!["Work".to_string()].into()));
		assert_eq!(State.authorize(0, &Sub), Ok(()));
		assert_eq!(State.authorize(0, &CloudPath::root("work").unwrap()), Err(CloudError::Missing));
		State.invalidate();
		State.publish(1, Ok(vec!["Work".to_string()].into()));
		assert_eq!(State.authorize(0, &Sub), Err(CloudError::Disabled));
		State.enabled = false;
		assert_eq!(State.authorize(1, &Sub), Err(CloudError::Disabled));

	}

	#[test]
	fn listings_use_leaf_names_attributes_and_unix_milliseconds() {

		let Entries = decode_list(r#"{"list":[
            {"Name":".İzmir","IsDir":true,"Size":12,"ModTime":"0001-01-01T00:00:00Z"},
            {"Name":"A.txt","Path":"../../other","IsDir":false,"Size":42,"ModTime":"1970-01-01T03:00:01.234567+03:00"},
            {"Name":"empty","IsDir":false,"Size":-1},
            {"Name":"other","IsDir":false,"ModTime":"unknown"}
        ]}"#.as_bytes()).unwrap();
		assert_eq!(Entries.len(), 4);
		assert!(Entries[0].is_dir() && Entries[0].is_hidden());
		assert_eq!(Entries[0].attrs, attrs::DIRECTORY | attrs::HIDDEN);
		assert_eq!((Entries[0].size, Entries[0].modified_ms), (0, 0));
		assert_eq!(&*Entries[1].name, "A.txt");
		assert_eq!(Entries[1].kind, EntryKind::File);
		assert_eq!((Entries[1].size, Entries[1].modified_ms), (42, 1234));
		for E in &Entries[2..] {
			assert_eq!((E.size, E.modified_ms), (0, 0));
		}

	}

	#[test]
	fn only_an_empty_list_means_an_empty_folder() {

		for Empty in [r#"{"list":[]}"#, r#"{"list":null}"#] {
			assert!(decode_list(Empty.as_bytes()).unwrap().is_empty());
		}
		for Invalid in ["{}", "oops", r#"{"list":[],"error":"private"}"#, r#"{"list":[{}]}"#,
			r#"{"list":[{"IsDir":true,"Name":".."}]}"#, r#"{"list":[{"IsDir":false,"Name":"sub/item"}]}"#] {
			assert_eq!(decode_list(Invalid.as_bytes()).unwrap_err(), CloudError::InvalidReply);
		}

	}

	#[test]
	fn a_restored_folder_offers_the_action_that_can_reopen_it() {

		assert_eq!(CloudError::Disabled.recovery(), Recovery::Setting);
		assert_eq!(CloudError::NotInstalled.recovery(), Recovery::Addons);
		assert_eq!(CloudError::Disconnected.recovery(), Recovery::Retry);
		assert_eq!(CloudError::Timeout.recovery(), Recovery::Retry);

	}

	#[test]
	fn only_the_bound_ipv4_loopback_port_is_used() {

		let Line = "2026/12/23 08:04:12 NOTICE: Serving remote control on ";
		assert_eq!(notice_port(&format!("{Line}http://127.0.0.1:54321/\r\n")), Some(54321));
		assert_eq!(notice_port(&format!("{Line}[http://127.0.0.1:65535/]")), Some(65535));
		assert_eq!(notice_port("NOTICE : Serving remote control on http://127.0.0.1:5572/"), Some(5572));
		for Bad in ["http://localhost:1234/", "http://0.0.0.0:99", "http://127.0.0.1:0/",
			"http://127.0.0.1:65536", "http://127.0.0.1:+5", "http://127.0.0.1:4@host/",
			"http://127.0.0.1:12/path", "http://127.0.0.1:12/?extra", "[http://127.0.0.1:9/] extra"] {
			assert_eq!(notice_port(&format!("{Line}{Bad}")), None);
		}
		assert_eq!(notice_port("NOTICE: http://127.0.0.1:1234/"), None);
		assert_eq!(notice_port("ERROR : Serving remote control on http://127.0.0.1:1234/"), None);

	}

	#[test]
	fn the_pipe_discards_long_lines_and_diagnostics() {

		let (Tx, Rx) = mpsc::channel();
		let Input = format!("{}\nNOTICE: Serving remote control on http://127.0.0.1:43/\nmore\n", "x".repeat(12000));
		let mut Bytes = Input.as_bytes();
		read_notice(&mut Bytes, Tx);
		assert_eq!(Rx.into_iter().collect::<Vec<_>>(), [43]);
		assert!(Bytes.is_empty());

	}

	#[test]
	fn the_config_is_private_and_secrets_are_not_arguments() {

		let Dir = Path::new(r"C:\test data\rclone");
		let Cmd = command(Path::new(r"C:\addons\rclone.exe"), Dir, &Dir.join("rclone.conf"), "one-user", "one-pass");
		let Args: Vec<_> = Cmd.get_args().map(|S| S.to_str().unwrap()).collect();
		assert_eq!(Args, ["rcd", "--rc-addr", "127.0.0.1:0", "--rc-no-auth=false", "--log-level", "NOTICE",
			"--ask-password=false", "--config", r"C:\test data\rclone\rclone.conf", "--cache-dir", r"C:\test data\rclone\cache"]);
		for (Key, Value) in [("RCLONE_RC_USER", "one-user"), ("RCLONE_RC_PASS", "one-pass")] {
			assert!(Cmd.get_envs().any(|(k, v)| k.eq_ignore_ascii_case(std::ffi::OsStr::new(Key)) && v == Some(std::ffi::OsStr::new(Value))));
		}

	}

	#[test]
	fn send_credentials_only_after_anonymous_access_is_denied() {

		use CloudError::*;
		assert_eq!(check_access(Ok(Vec::new()), || panic!()), Err(Startup));
		assert_eq!(check_access(Err(Timeout), || panic!()), Err(Timeout));
		assert_eq!(check_access(Err(Denied), || Err(InvalidReply)), Err(InvalidReply));
		assert_eq!(check_access(Err(Denied), || Err(Denied)), Err(Denied));
		assert_eq!(check_access(Err(Denied), || Ok(vec!["work".into()])), Ok(vec!["work".into()]));

	}

	#[test]
	fn an_empty_config_is_not_a_failed_request() {

		assert_eq!(decode_remotes(r#"{"remotes":["work","İzmir","Work","A B+1"]}"#.as_bytes()).unwrap(), ["work", "İzmir", "Work", "A B+1"]);
		for Empty in [r#"{"remotes":[]}"#, r#"{"remotes":null}"#] {
			assert_eq!(decode_remotes(Empty.as_bytes()), Ok(Vec::new()));
		}
		for Bad in ["{}", "[]", "oops", r#"{"remotes":[3]}"#, r#"{"remotes":[""]}"#, r#"{"remotes":["a\nb"]}"#,
			r#"{"remotes":[" "]}"#, r#"{"remotes":[],"error":"private"}"#] {
			assert_eq!(decode_remotes(Bad.as_bytes()), Err(CloudError::InvalidReply));
		}

	}

	#[test]
	fn unknown_sizes_do_not_authorize_an_automatic_preview() {

		let mut Unknown = std::collections::HashSet::new();
		decode_listing(br#"{"list":[{"Name":"zero","IsDir":false,"Size":0},
            {"Name":"missing","IsDir":false},{"Name":"negative","IsDir":false,"Size":-1}]}"#, &mut Unknown).unwrap();
		assert_eq!(Unknown, std::collections::HashSet::from(["missing".into(), "negative".into()]));

	}

	#[test]
	fn only_installed_enabled_accounts_reach_the_sidebar() {

		let mut State = Manager::default();
		let Names: Arc<[String]> = vec!["work".into()].into();
		State.publish(0, Ok(Names.clone()));
		assert_eq!(State.accounts, Accounts::Hidden);
		State.enabled = true;
		State.publish(0, Err(CloudError::NotInstalled));
		assert_eq!(State.accounts, Accounts::Hidden);
		assert_eq!(State.request(1, true), None);
		State.publish(0, Ok(Arc::from([])));
		assert!(matches!(&State.accounts, Accounts::Ready(list) if list.is_empty()));
		State.publish(0, Err(CloudError::Timeout));
		assert_eq!(State.accounts, Accounts::Failed);
		State.publish(0, Ok(Names.clone()));
		assert_eq!(State.accounts, Accounts::Ready(Names.clone()));
		State.changing = true;
		State.invalidate();
		assert_eq!(State.accounts, Accounts::Hidden);
		State.changing = false;
		State.publish(0, Ok(Names));
		assert_eq!(State.accounts, Accounts::Hidden);

	}

	#[test]
	fn windows_share_startup_refresh_and_retry() {

		let mut State = Manager { enabled: true, ..Default::default() };
		let (Generation, Attempt) = State.begin().unwrap();
		let Version = State.seen.unwrap();
		let Next = Version.wrapping_add(1);
		assert_eq!(State.request(Next, false), None);
		let Client = RcClient { generation: Generation, port: 1, authorization: "".into() };
		assert!(Attempt.ready.set(Ok(Client)).is_ok());
		State.publish(Generation, Ok(Arc::from([])));
		assert_eq!(State.request(Version, false), None);
		assert_eq!(State.request(Next, false), Some((Generation, true)));
		assert_eq!(State.accounts, Accounts::Loading);
		assert_eq!(State.request(Next, true), None);
		State.publish(Generation, Err(CloudError::InvalidReply));
		assert_eq!(State.request(Next, false), None);
		assert_eq!(State.request(Next, true), Some((Generation, true)));
		State.invalidate();
		State.publish(Generation, Err(CloudError::Timeout));
		assert_eq!(State.accounts, Accounts::Hidden);

	}

	#[test]
	fn local_calls_do_not_follow_redirects_or_use_a_proxy() {

		let Http = agent(REQUEST);
		assert!(Http.config().proxy().is_none());
		assert_eq!(Http.config().max_redirects(), 0);
		assert_eq!(status(302), Err(CloudError::InvalidReply));
		assert_eq!(status(401), Err(CloudError::Denied));
		assert_eq!(status(504), Err(CloudError::Timeout));
		assert_eq!(status(200), Ok(()));

	}

	#[test]
	fn startup_is_shared_and_stale_clients_lose_their_generation() {

		let mut State = Manager::default();
		assert!(matches!(State.begin(), Err(CloudError::Disabled)));
		State.enabled = true;
		let (First, A) = State.begin().unwrap();
		let (_, B) = State.begin().unwrap();
		assert!(Arc::ptr_eq(&A, &B));
		State.changing = true;
		State.invalidate();
		assert!(matches!(State.begin(), Err(CloudError::Disabled)));
		State.changing = false;
		let (Second, c) = State.begin().unwrap();
		assert_ne!(First, Second);
		assert!(!Arc::ptr_eq(&A, &c));
		assert!(c.ready.set(Err(CloudError::NotInstalled)).is_ok());
		let (Retry, _) = State.begin().unwrap();
		assert_ne!(Second, Retry);

	}

	#[test]
	fn existing_settings_do_not_opt_in() {
		assert!(!crate::settings::Settings::parse_lenient_pub("").unwrap().hyperdrive_enabled);
	}
}
