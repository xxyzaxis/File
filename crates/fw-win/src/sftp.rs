use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use fw_core::{Entry, EntryKind};
use russh::MethodKind;
use russh::client::{self, AuthResult};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey};
use russh_sftp::client::SftpSession;

const CONNECT_FOR: Duration = Duration::from_secs(15);

const KEY_FILES: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];
#[cfg(windows)]
const AGENT_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpUrl {
	pub host: String,
	pub port: u16,
	pub user: Option<String>,
	pub path: String,
}

pub fn is_sftp(P: &Path) -> bool {
	P.to_str().is_some_and(|S| S.len() > 7 && S.as_bytes()[..7].eq_ignore_ascii_case(b"sftp://"))
}

impl SftpUrl {
	pub fn parse(S: &str) -> Option<SftpUrl> {

		let S = S.replace('\\', "/");
		let Rest = S.get(..7).filter(|P| P.eq_ignore_ascii_case("sftp://")).map(|_| &S[7..])?;
		let (Authority, path) = match Rest.find('/') {
			Some(I) => (&Rest[..I], &Rest[I..]),
			None => (Rest, "/"),
		};
		let (User, Hostport) = match Authority.rfind('@') {
			Some(I) => (Authority[..I].split(':').next().filter(|U| !U.is_empty()).map(str::to_string), &Authority[I + 1..]),
			None => (None, Authority),
		};
		let (Host, Port) = match Hostport.rsplit_once(':') {
			Some((H, P)) if !P.is_empty() && P.chars().all(|c| c.is_ascii_digit()) => (H, P.parse().ok()?),
			_ => (Hostport, 22),
		};
		let Host = Host.trim_start_matches('[').trim_end_matches(']');
		if Host.is_empty() {
			return None;
		}
		let mut path = path.to_string();
		while path.contains("//") {
			path = path.replace("//", "/");
		}
		while path.len() > 1 && path.ends_with('/') {
			path.pop();
		}
		Some(SftpUrl { host: Host.to_string(), port: Port, user: User, path })

	}

	pub fn user_name(&self) -> String {
		self.user.clone().or_else(|| std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).ok()).unwrap_or_default()
	}

	pub fn target(&self) -> String {
		format!("{}@{}:{}", self.user_name(), self.host, self.port)
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
	UnknownKey { target: String, algorithm: String, fingerprint: String },
	Password { target: String, wrong: bool, keys: bool },
}

const MARK: &str = "\u{1}sftp:";

impl Question {
	pub fn encode(&self) -> String {
		match self {
			Question::UnknownKey { target: Target, algorithm: Algorithm, fingerprint: Fingerprint } => format!("{MARK}key\n{Target}\n{Algorithm}\n{Fingerprint}"),
			Question::Password { target: Target, wrong: Wrong, keys: Keys } => format!("{MARK}pw{}{}\n{Target}", u8::from(*Wrong), u8::from(*Keys)),
		}
	}

	pub fn decode(error: &str) -> Option<Question> {

		let Rest = error.strip_prefix(MARK)?;
		let mut Lines = Rest.split('\n');
		match Lines.next()? {
			"key" => Some(Question::UnknownKey {
				target: Lines.next()?.to_string(),
				algorithm: Lines.next()?.to_string(),
				fingerprint: Lines.next()?.to_string(),
			}),
			Kind @ ("pw00" | "pw01" | "pw10" | "pw11") => Some(Question::Password {
				target: Lines.next()?.to_string(),
				wrong: Kind.as_bytes()[2] == b'1',
				keys: Kind.as_bytes()[3] == b'1',
			}),
			_ => None,
		}

	}
}

fn runtime() -> &'static tokio::runtime::Runtime {

	static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
	RT.get_or_init(|| {
		tokio::runtime::Builder::new_multi_thread()
			.worker_threads(1)
			.thread_name("fw-sftp")
			.enable_all()
			.build()
			.expect("SFTP runtime")
	})

}

struct Conn {
	_handle: client::Handle<Client>,
	sftp: SftpSession,
}

fn pool() -> &'static Mutex<HashMap<String, Arc<Conn>>> {

	static POOL: OnceLock<Mutex<HashMap<String, Arc<Conn>>>> = OnceLock::new();
	POOL.get_or_init(Default::default)

}

fn passwords() -> &'static Mutex<HashMap<String, String>> {

	static PW: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
	PW.get_or_init(Default::default)

}

type Pending = (String, u16, PublicKey);

fn unknown_keys() -> &'static Mutex<HashMap<String, Pending>> {

	static KEYS: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
	KEYS.get_or_init(Default::default)

}

pub fn set_password(Target: &str, Password: String) {
	passwords().lock().unwrap().insert(Target.to_string(), Password);
}

pub fn trust(Target: &str, Fingerprint: &str) -> std::io::Result<()> {

	let Gone = || std::io::Error::other(crate::tr::tr("the server's key is no longer known"));
	let (Host, Port, Key) = {
		let mut Pending = unknown_keys().lock().unwrap();
		if Pending.get(Target).ok_or_else(Gone)?.2.fingerprint(HashAlg::Sha256).to_string() != Fingerprint {
			return Err(Gone());
		}
		Pending.remove(Target).ok_or_else(Gone)?
	};
	russh::keys::known_hosts::learn_known_hosts_path(&Host, Port, &Key, known_hosts()?).map_err(std::io::Error::other)

}

fn ssh_dir() -> std::io::Result<PathBuf> {
	std::env::home_dir().map(|H| H.join(".ssh")).ok_or_else(|| std::io::Error::other("no home folder"))
}

fn known_hosts() -> std::io::Result<PathBuf> {
	Ok(ssh_dir()?.join("known_hosts"))
}

#[derive(Default)]
enum KeyCheck {
	#[default]
	NotYet,
	Known,
	Unknown(PublicKey),
	Changed,
	Unreadable(String),
}

struct Client {
	host: String,
	port: u16,
	seen: Arc<Mutex<KeyCheck>>,
}

impl client::Handler for Client {
	type Error = russh::Error;

	async fn check_server_key(&mut self, Key: &russh::keys::PublicKeyOrCertificate) -> Result<bool, Self::Error> {

		let Key = Key.public_key();
		let Check = match known_hosts() {
			Ok(path) => match russh::keys::known_hosts::check_known_hosts_path(&self.host, self.port, &Key, &path) {
				Ok(true) => KeyCheck::Known,
				Ok(false) if russh::keys::known_hosts::known_host_keys_path(&self.host, self.port, &path).is_ok_and(|K| !K.is_empty()) => {
					KeyCheck::Changed
				}
				Ok(false) => KeyCheck::Unknown(Key),
				Err(russh::keys::Error::KeyChanged { .. }) => KeyCheck::Changed,
				Err(E) => KeyCheck::Unreadable(E.to_string()),
			},
			Err(E) => KeyCheck::Unreadable(E.to_string()),
		};
		let IsOk = matches!(Check, KeyCheck::Known);
		*self.seen.lock().unwrap() = Check;
		Ok(IsOk)

	}
}

fn fail(Text: impl Into<String>) -> std::io::Error {
	std::io::Error::other(Text.into())
}

fn asked(Q: Question) -> std::io::Error {
	fail(Q.encode())
}

async fn connect(U: &SftpUrl) -> std::io::Result<Conn> {

	let Target = U.target();
	let Seen = Arc::new(Mutex::new(KeyCheck::NotYet));
	let Config = Arc::new(client::Config { inactivity_timeout: None, ..Default::default() });
	let Handler = Client { host: U.host.clone(), port: U.port, seen: Seen.clone() };
	let Connected = client::connect(Config, (U.host.as_str(), U.port), Handler).await;
	let Check = std::mem::take(&mut *Seen.lock().unwrap());
	let mut handle = match (Connected, Check) {
		(Ok(H), KeyCheck::Known) => H,
		(_, KeyCheck::Unknown(Key)) => {
			let Fingerprint = Key.fingerprint(HashAlg::Sha256).to_string();
			let Algorithm = Key.algorithm().to_string();
			unknown_keys().lock().unwrap().insert(Target.clone(), (U.host.clone(), U.port, Key));
			return Err(asked(Question::UnknownKey { target: Target, algorithm: Algorithm, fingerprint: Fingerprint }));
		}
		(_, KeyCheck::Changed) => {
			return Err(fail(
				crate::tr::tr("The key of {host} differs from the one in known_hosts; not connected").replace("{host}", &U.host),
			))
		}
		(_, KeyCheck::Unreadable(E)) => return Err(fail(format!("known_hosts: {E}"))),
		(Err(E), _) => return Err(fail(format!("{}: {E}", crate::tr::tr("SFTP connection")))),
		(Ok(_), KeyCheck::NotYet) => return Err(fail(crate::tr::tr("SFTP connection"))),
	};
	let User = U.user_name();
	let Signed = sign_in(&mut handle, &User).await;
	if !Signed.done {
		if !Signed.password {
			let Msg = if Signed.keys {
				"{host} accepts only SSH keys, and none of yours was accepted"
			} else {
				"{host} accepts only SSH keys, and none was found in the SSH agent or in .ssh"
			};
			return Err(fail(crate::tr::tr(Msg).replace("{host}", &U.host)));
		}
		let Typed = passwords().lock().unwrap().remove(&Target);
		match Typed {
			Some(Pw) => {
				let IsOk = handle.authenticate_password(User.as_str(), Pw).await.map_err(|E| fail(E.to_string()))?.success();
				if !IsOk {
					return Err(asked(Question::Password { target: Target, wrong: true, keys: Signed.keys }));
				}
			}
			None => return Err(asked(Question::Password { target: Target, wrong: false, keys: Signed.keys })),
		}
	}
	let Channel = handle.channel_open_session().await.map_err(|E| fail(E.to_string()))?;
	Channel.request_subsystem(true, "sftp").await.map_err(|E| fail(E.to_string()))?;
	let Sftp = SftpSession::new(Channel.into_stream()).await.map_err(|E| fail(E.to_string()))?;
	Sftp.set_timeout(20u64);
	Ok(Conn { _handle: handle, sftp: Sftp })

}

struct SignedIn {
	done: bool,
	keys: bool,
	password: bool,
}

impl SignedIn {
	fn take(&mut self, R: AuthResult) {
		match R {
			AuthResult::Success => self.done = true,
			AuthResult::Failure { remaining_methods: RemainingMethods, .. } => self.password = RemainingMethods.contains(&MethodKind::Password),
		}
	}
}

async fn sign_in(handle: &mut client::Handle<Client>, User: &str) -> SignedIn {

	let mut S = SignedIn { done: false, keys: false, password: true };
	if let Ok(R) = handle.authenticate_none(User).await {
		S.take(R);
		if S.done {
			return S;
		}
	}
	let RsaHash = handle.best_supported_rsa_hash().await.ok().flatten().flatten();
	#[cfg(windows)]
	let Agent = russh::keys::agent::client::AgentClient::connect_named_pipe(AGENT_PIPE).await;
	#[cfg(not(windows))]
	let Agent = russh::keys::agent::client::AgentClient::connect_env().await;
	if let Ok(mut Agent) = Agent
		&& let Ok(Ids) = Agent.request_identities().await
	{
		for Id in Ids {
			let russh::keys::agent::AgentIdentity::PublicKey { key: Key, .. } = Id else { continue };
			S.keys = true;
			if let Ok(R) = handle.authenticate_publickey_with(User, Key, RsaHash, &mut Agent).await {
				S.take(R);
				if S.done {
					return S;
				}
			}
		}
	}
	let Ok(dir) = ssh_dir() else { return S };
	for Name in KEY_FILES {
		let Ok(Key) = russh::keys::load_secret_key(dir.join(Name), None) else { continue };
		S.keys = true;
		if let Ok(R) = handle.authenticate_publickey(User, PrivateKeyWithHashAlg::new(Arc::new(Key), RsaHash)).await {
			S.take(R);
			if S.done {
				return S;
			}
		}
	}
	S

}

async fn conn(U: &SftpUrl) -> std::io::Result<Arc<Conn>> {

	let Target = U.target();
	if let Some(c) = pool().lock().unwrap().get(&Target).cloned() {
		return Ok(c);
	}
	let c = Arc::new(tokio::time::timeout(CONNECT_FOR, connect(U)).await.map_err(|_| fail(crate::tr::tr("zaman aşımı")))??);
	pool().lock().unwrap().insert(Target, c.clone());
	Ok(c)

}

fn says(E: &russh_sftp::client::error::Error) -> String {
	match E {
		russh_sftp::client::error::Error::Status(St) => {
			let Code = St.status_code.to_string();
			let Msg = St.error_message.trim();
			if Msg.is_empty() || Msg.eq_ignore_ascii_case(&Code) { Code } else { format!("{Code}: {Msg}") }
		}
		E => E.to_string(),
	}
}

async fn real_path(Sftp: &SftpSession, path: &str) -> std::io::Result<String> {

	let Some(Rest) = path.strip_prefix("/~").filter(|R| R.is_empty() || R.starts_with('/')) else { return Ok(path.to_string()) };
	let Home = Sftp.canonicalize(".").await.map_err(|E| fail(says(&E)))?;
	Ok(format!("{}{Rest}", Home.trim_end_matches('/')))

}

async fn list_on(Sftp: &SftpSession, path: &str) -> std::io::Result<Vec<Entry>> {

	let dir = real_path(Sftp, path).await?;
	let Read = Sftp.read_dir(dir.as_str()).await.map_err(|E| fail(format!("{dir}: {}", says(&E))))?;
	let mut Out = Vec::new();
	for E in Read {
		let Name = E.file_name();
		if !safe_name(&Name) {
			continue;
		}
		let mut Meta = E.metadata();
		if E.file_type().is_symlink() {
			if let Ok(M) = Sftp.metadata(join(&dir, &Name)).await {
				Meta = M;
			}
		}
		Out.push(entry(&Name, Meta.is_dir(), Meta.size.unwrap_or(0), Meta.mtime));
	}
	Ok(Out)

}

fn safe_name(Name: &str) -> bool {
	!Name.is_empty() && Name != "." && Name != ".." && !Name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

#[cfg(not(windows))]
pub fn local_name_ok(Name: &str) -> bool {
	safe_name(Name)
}

#[cfg(windows)]
pub fn local_name_ok(Name: &str) -> bool {
	safe_name(Name)
		&& !Name.ends_with(['.', ' '])
		&& !Name.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
		&& !fw_core::rename::is_device_name(Name)
}

fn entry(Name: &str, dir: bool, Size: u64, Mtime: Option<u32>) -> Entry {

	let Attrs = if dir { 0x10u32 } else { 0 } | if Name.starts_with('.') { 0x2u32 } else { 0 };
	let Modified = Mtime.map_or(0, |t| i64::from(t) * 1000);
	Entry::new(Name, if dir { EntryKind::Dir } else { EntryKind::File }, if dir { 0 } else { Size }, Modified, 0, Attrs)

}

fn join(dir: &str, Name: &str) -> String {
	if dir == "/" { format!("/{Name}") } else { format!("{dir}/{Name}") }
}

pub fn list(Url: &str) -> std::io::Result<Vec<Entry>> {

	let U = SftpUrl::parse(Url).ok_or_else(|| fail(crate::tr::tr("invalid SFTP address")))?;
	runtime().block_on(async {
		let c = conn(&U).await?;
		match list_on(&c.sftp, &U.path).await {
			Ok(V) => Ok(V),
			Err(E) => {
				if c._handle.is_closed() {
					pool().lock().unwrap().remove(&U.target());
					let c = conn(&U).await?;
					return list_on(&c.sftp, &U.path).await;
				}
				Err(E)
			}
		}
	})

}

fn on_server<T>(Url: &str, Work: impl AsyncFn(&SftpSession, String) -> std::io::Result<T>) -> std::io::Result<T> {

	let U = SftpUrl::parse(Url).ok_or_else(|| fail(crate::tr::tr("invalid SFTP address")))?;
	runtime().block_on(async {
		let mut c = conn(&U).await?;
		if c._handle.is_closed() {
			pool().lock().unwrap().remove(&U.target());
			c = conn(&U).await?;
		}
		let path = real_path(&c.sftp, &U.path).await?;
		Work(&c.sftp, path).await
	})

}

fn sftp_error(What: &'static str, path: &str, E: impl std::fmt::Display) -> std::io::Error {

	let E = E.to_string();
	let E = match E.split_once(": ") {
		Some((Name, Msg)) if Name.eq_ignore_ascii_case(Msg.trim()) => Name.to_string(),
		_ => E,
	};
	fail(format!("{}: {path}: {E}", crate::tr::tr(What)))

}

pub fn delete(Url: &str, IsDir: bool) -> std::io::Result<()> {
	on_server(Url, async |Sftp, path| delete_on(Sftp, path, IsDir, 0).await)
}

async fn delete_on(Sftp: &SftpSession, path: String, IsDir: bool, Depth: u32) -> std::io::Result<()> {

	let Own = Sftp.symlink_metadata(path.as_str()).await.map_err(|E| sftp_error("SFTP delete", &path, E))?;
	if !IsDir || Own.is_symlink() || !Own.is_dir() {
		return Sftp.remove_file(path.as_str()).await.map_err(|E| sftp_error("SFTP delete", &path, E));
	}
	if Depth > 64 {
		return Err(sftp_error("SFTP delete", &path, "folders too deep"));
	}
	let Read = Sftp.read_dir(path.as_str()).await.map_err(|E| sftp_error("SFTP delete", &path, E))?;
	for E in Read {
		let Name = E.file_name();
		if !safe_name(&Name) {
			continue;
		}
		let dir = E.file_type().is_dir();
		Box::pin(delete_on(Sftp, join(&path, &Name), dir, Depth + 1)).await?;
	}
	Sftp.remove_dir(path.as_str()).await.map_err(|E| sftp_error("SFTP delete", &path, E))

}

pub fn rename(Url: &str, NewName: &str) -> std::io::Result<()> {

	if !safe_name(NewName) {
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr("invalid name")));
	}
	on_server(Url, async |Sftp, path| {
		let Parent = path.rsplit_once('/').map_or("/", |(P, _)| if P.is_empty() { "/" } else { P }).to_string();
		Sftp.rename(path.as_str(), join(&Parent, NewName)).await.map_err(|E| sftp_error("SFTP rename", &path, E))
	})

}

pub fn same_server(a: &str, B: &str) -> bool {
	matches!((SftpUrl::parse(a), SftpUrl::parse(B)), (Some(a), Some(B)) if a.target() == B.target())
}

pub fn move_into(Urls: &[String], DirUrl: &str) -> std::io::Result<()> {

	let Target = SftpUrl::parse(DirUrl).ok_or_else(|| fail(crate::tr::tr("invalid SFTP address")))?.target();
	let mut From = Vec::new();
	for Url in Urls {
		let U = SftpUrl::parse(Url).filter(|U| U.target() == Target).ok_or_else(|| fail(crate::tr::tr("invalid SFTP address")))?;
		From.push(U.path);
	}
	on_server(DirUrl, async |Sftp, dir| {
		let mut FirstError = None;
		for path in &From {
			let path = real_path(Sftp, path).await?;
			let Name = path.rsplit('/').next().unwrap_or_default();
			if !safe_name(Name) {
				continue;
			}
			let To = join(&dir, Name);
			if To == path {
				continue;
			}
			let Moved = async {
				if dir == path || dir.starts_with(&format!("{path}/")) {
					return Err(sftp_error("SFTP move", &path, crate::tr::tr("a folder cannot go into itself")));
				}
				if Sftp.symlink_metadata(To.as_str()).await.is_ok() {
					return Err(sftp_error("SFTP move", &To, crate::tr::tr("already exists")));
				}
				if !Sftp.posix_rename(path.as_str(), To.as_str()).await.map_err(|E| sftp_error("SFTP move", &path, E))? {
					Sftp.rename(path.as_str(), To.as_str()).await.map_err(|E| sftp_error("SFTP move", &path, E))?;
				}
				Ok(())
			};
			if let Err(E) = Moved.await {
				FirstError.get_or_insert(E);
			}
		}
		FirstError.map_or(Ok(()), Err)
	})

}

pub fn make_dir(DirUrl: &str, Name: &str) -> std::io::Result<()> {

	if !safe_name(Name) {
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr("invalid name")));
	}
	on_server(DirUrl, async |Sftp, path| {
		let Made = join(&path, Name);
		Sftp.create_dir(Made.as_str()).await.map_err(|E| sftp_error("SFTP new folder", &Made, E))
	})

}

pub fn new_file(DirUrl: &str, Name: &str) -> std::io::Result<()> {

	use russh_sftp::protocol::OpenFlags;
	if !safe_name(Name) {
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr("invalid name")));
	}
	on_server(DirUrl, async |Sftp, path| {
		let Made = join(&path, Name);
		match Sftp.open_with_flags(Made.as_str(), OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE).await {
			Ok(_) => Ok(()),
			Err(_) if Sftp.symlink_metadata(Made.as_str()).await.is_ok() => {
				Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, sftp_error("SFTP new file", &Made, "already exists").to_string()))
			}
			Err(E) => Err(sftp_error("SFTP new file", &Made, E)),
		}
	})

}

pub fn download(Url: &str, Dest: &Path) -> std::io::Result<()> {
	on_server(Url, async |Sftp, path| fetch(Sftp, path, false, Dest, 0, &mut Vec::new(), &|| false).await)
}

pub fn download_into(Url: &str, IsDir: bool, DestDir: &Path) -> std::io::Result<PathBuf> {
	download_checked(Url, IsDir, DestDir, &|| false).map(|F| F.path)
}

pub struct Fetched {
	pub path: PathBuf,
	pub left_out: Vec<String>,
}

pub fn download_checked(Url: &str, IsDir: bool, DestDir: &Path, Stop: &dyn Fn() -> bool) -> std::io::Result<Fetched> {

	let Name = SftpUrl::parse(Url).and_then(|U| U.path.rsplit('/').next().map(str::to_string)).unwrap_or_default();
	if !local_name_ok(&Name) {
		let Msg = if cfg!(windows) { "{name}: this name cannot be used on Windows" } else { "invalid name" };
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr(Msg).replace("{name}", &Name)));
	}
	let Local = DestDir.join(&Name);
	if Local.symlink_metadata().is_ok() {
		let Msg = if cfg!(windows) { "{name}: an item of this name is already copied (Windows does not tell names apart by case)" } else { "already exists" };
		return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, crate::tr::tr(Msg).replace("{name}", &Name)));
	}
	let LeftOut = on_server(Url, async |Sftp, path| {
		let mut LeftOut = Vec::new();
		fetch(Sftp, path, IsDir, &Local, 0, &mut LeftOut, Stop).await.map(|()| LeftOut)
	})?;
	Ok(Fetched { path: Local, left_out: LeftOut })

}

fn comes_down(Name: &str, Taken: &mut std::collections::HashSet<String>) -> bool {
	local_name_ok(Name) && Taken.insert(if cfg!(windows) { Name.to_lowercase() } else { Name.to_string() })
}

async fn fetch(
	Sftp: &SftpSession,
	path: String,
	IsDir: bool,
	Local: &Path,
	Depth: u32,
	LeftOut: &mut Vec<String>,
	Stop: &dyn Fn() -> bool,
) -> std::io::Result<()> {

	use tokio::io::AsyncReadExt;
	let Stopped = || std::io::Error::new(std::io::ErrorKind::Interrupted, "SFTP download stopped");
	if !IsDir {
		let mut From = Sftp.open(path.as_str()).await.map_err(|E| sftp_error("SFTP download", &path, E))?;
		let Mtime = From.metadata().await.ok().and_then(|M| M.mtime);
		let mut To = if Depth == 0 { std::fs::File::create(Local)? } else { std::fs::File::create_new(Local)? };
		let mut Buf = vec![0u8; 256 * 1024];
		loop {
			if Stop() {
				return Err(Stopped());
			}
			let N = From.read(&mut Buf).await.map_err(|E| sftp_error("SFTP download", &path, E))?;
			if N == 0 {
				if let Some(t) = Mtime
					&& let Err(E) = To.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(u64::from(t)))
				{
					log::debug!("sftp download {path}: its time not kept: {E}");
				}
				return Ok(());
			}
			std::io::Write::write_all(&mut To, &Buf[..N])?;
		}
	}
	if Depth > 64 {
		return Err(sftp_error("SFTP download", &path, "folders too deep"));
	}
	std::fs::create_dir_all(Local)?;
	let Read = Sftp.read_dir(path.as_str()).await.map_err(|E| sftp_error("SFTP download", &path, E))?;
	let mut Taken = std::collections::HashSet::new();
	for E in Read {
		let Name = E.file_name();
		let Inner = join(&path, &Name);
		if !comes_down(&Name, &mut Taken) {
			LeftOut.push(Inner);
			continue;
		}
		let dir = if E.file_type().is_symlink() {
			match Sftp.metadata(Inner.as_str()).await {
				Ok(M) if M.is_dir() => {
					LeftOut.push(Inner);
					continue;
				}
				Ok(_) => false,
				Err(_) => {
					LeftOut.push(Inner);
					continue;
				}
			}
		} else {
			E.file_type().is_dir()
		};
		if Stop() {
			return Err(Stopped());
		}
		Box::pin(fetch(Sftp, Inner, dir, &Local.join(&Name), Depth + 1, LeftOut, Stop)).await?;
	}
	Ok(())

}

pub fn upload(Local: &Path, DirUrl: &str) -> std::io::Result<()> {

	let Name = local_name(Local)?;
	on_server(DirUrl, async |Sftp, path| put(Sftp, Local, join(&path, &Name)).await)

}

pub fn upload_tree(Local: &Path, DirUrl: &str) -> std::io::Result<()> {
	upload_tree_as(Local, DirUrl, &local_name(Local)?)
}

pub fn upload_tree_as(Local: &Path, DirUrl: &str, Name: &str) -> std::io::Result<()> {

	if !safe_name(Name) {
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("SFTP upload: {Name}: not a name in one folder")));
	}
	on_server(DirUrl, async |Sftp, path| put_tree(Sftp, Local, join(&path, Name), 0).await)

}

fn unix_secs(t: std::time::SystemTime) -> Option<u32> {
	t.duration_since(std::time::UNIX_EPOCH).ok().and_then(|D| u32::try_from(D.as_secs()).ok())
}

fn local_name(Local: &Path) -> std::io::Result<String> {
	Local
		.file_name()
		.map(|N| N.to_string_lossy().into_owned())
		.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr("dosya adı yok")))
}

async fn put_tree(Sftp: &SftpSession, Local: &Path, Remote: String, Depth: u32) -> std::io::Result<()> {

	if !Local.is_dir() {
		return put(Sftp, Local, Remote).await;
	}
	if Depth > 64 {
		return Err(sftp_error("SFTP upload", &Remote, "folders too deep"));
	}
	if let Err(E) = Sftp.create_dir(Remote.as_str()).await {
		log::debug!("sftp mkdir {Remote}: {E}");
	}
	for E in std::fs::read_dir(Local)? {
		let P = E?.path();
		let Name = local_name(&P)?;
		Box::pin(put_tree(Sftp, &P, join(&Remote, &Name), Depth + 1)).await?;
	}
	Ok(())

}

async fn put(Sftp: &SftpSession, Local: &Path, Remote: String) -> std::io::Result<()> {

	use tokio::io::AsyncWriteExt;
	let mut From = std::fs::File::open(Local)?;
	let mut To = Sftp.create(Remote.as_str()).await.map_err(|E| sftp_error("SFTP upload", &Remote, E))?;
	let mut Buf = vec![0u8; 256 * 1024];
	loop {
		let N = std::io::Read::read(&mut From, &mut Buf)?;
		if N == 0 {
			break;
		}
		To.write_all(&Buf[..N]).await.map_err(|E| sftp_error("SFTP upload", &Remote, E))?;
	}
	if let Some(t) = From.metadata().and_then(|M| M.modified()).ok().and_then(unix_secs) {
		let Times = russh_sftp::protocol::FileAttributes { atime: Some(t), mtime: Some(t), ..Default::default() };
		if let Err(E) = To.set_metadata(Times).await {
			log::debug!("sftp upload {Remote}: its time not kept: {E}");
		}
	}
	To.shutdown().await.map_err(|E| sftp_error("SFTP upload", &Remote, E))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_time_sftp_cannot_carry_is_not_sent() {

		let At = |S: u64| std::time::UNIX_EPOCH + Duration::from_secs(S);
		assert_eq!(unix_secs(At(1_600_000_000)), Some(1_600_000_000));
		assert_eq!(unix_secs(At(u64::from(u32::MAX))), Some(u32::MAX));
		assert_eq!(unix_secs(At(u64::from(u32::MAX) + 1)), None, "past 2106");
		assert_eq!(unix_secs(std::time::UNIX_EPOCH - Duration::from_secs(1)), None, "before 1970");

	}

	#[test]
	#[cfg(windows)]
	fn a_name_windows_would_read_otherwise_is_not_downloaded_as_it_is() {

		for IsOk in ["readme.txt", ".profile", "console.log", "COM10", "nul-ish.txt", "a b"] {
			assert!(local_name_ok(IsOk), "{IsOk}");
		}
		for Bad in ["COM¹", "lpt³.txt", "CONIN$", "conout$.log", "CON", "con.txt", "NUL", "aux.tar.gz", "COM1", "lpt9.log", "a.", "a ", "a?b", "a*", "x|y", "..."] {
			assert!(!local_name_ok(Bad), "{Bad}");
		}

	}

	#[test]
	fn a_move_stays_on_its_server_and_user() {

		assert!(same_server("sftp://me@h:22/a/x", "sftp://me@h/b"));
		assert!(!same_server("sftp://me@h/a", "sftp://you@h/a"));
		assert!(!same_server("sftp://me@h/a", "sftp://me@h:2222/a"));
		assert!(!same_server("sftp://me@h/a", "ftp://me@h/a"));
		assert!(move_into(&["sftp://me@other/x".into()], "sftp://me@h/b").is_err(), "not moved across servers");

	}

	#[test]
	fn a_name_that_would_leave_the_folder_is_left_out() {

		for IsOk in ["readme.txt", ".profile", "a b", "ünï"] {
			assert!(safe_name(IsOk), "{IsOk}");
		}
		for Bad in ["", ".", "..", "a/b", r"a\b", "C:", r"C:\Windows", "x\0y", "x\ny"] {
			assert!(!safe_name(Bad), "{Bad:?}");
		}

	}

	#[test]
	fn an_address_gives_its_server_user_and_path() {

		let U = SftpUrl::parse("sftp://me@example.com:2222/srv/www/").unwrap();
		assert_eq!((U.host.as_str(), U.port, U.user.as_deref(), U.path.as_str()), ("example.com", 2222, Some("me"), "/srv/www"));
		let U = SftpUrl::parse(r"sftp://example.com\home\me\a b").unwrap();
		assert_eq!((U.port, U.path.as_str(), U.user), (22, "/home/me/a b", None));
		assert_eq!(SftpUrl::parse("SFTP://h").unwrap().path, "/");
		assert_eq!(SftpUrl::parse("sftp://h//a///b").unwrap().path, "/a/b");
		assert_eq!(SftpUrl::parse("sftp://[::1]:22/x").unwrap().host, "::1");
		assert!(SftpUrl::parse("sftp:///x").is_none());
		assert!(SftpUrl::parse("ftp://h/x").is_none());

	}

	#[test]
	fn a_password_in_the_address_is_left_out() {

		let U = SftpUrl::parse("sftp://me:secret@h/x").unwrap();
		assert_eq!(U.user.as_deref(), Some("me"));
		assert_eq!(U.target(), "me@h:22");
		assert!(!format!("{U:?}").contains("secret"));

	}

	#[test]
	fn only_an_sftp_address_is_one() {

		assert!(is_sftp(Path::new("sftp://h/x")));
		assert!(is_sftp(Path::new(r"SFTP://h\x")));
		assert!(!is_sftp(Path::new("ftp://h/x")));
		assert!(!is_sftp(Path::new(r"C:\Öğrenci")));
		assert!(!is_sftp(Path::new("sftp://")));

	}

	#[test]
	fn a_question_survives_the_error_text_it_travels_in() {

		let Key = Question::UnknownKey { target: "me@h:22".into(), algorithm: "ssh-ed25519".into(), fingerprint: "SHA256:abc+/=".into() };
		assert_eq!(Question::decode(&Key.encode()), Some(Key));
		for (Wrong, Keys) in [(false, false), (false, true), (true, false), (true, true)] {
			let Pw = Question::Password { target: "me@h:2222".into(), wrong: Wrong, keys: Keys };
			assert_eq!(Question::decode(&Pw.encode()), Some(Pw));
		}
		assert_eq!(Question::decode("Permission denied"), None);
		assert_eq!(Question::decode(&format!("{MARK}what\nx")), None);

	}

	#[test]
	fn a_refusal_whose_message_is_its_name_says_it_once() {

		use russh_sftp::client::error::Error;
		use russh_sftp::protocol::{Status, StatusCode};
		let St = |M: &str| Error::Status(Status { id: 1, status_code: StatusCode::PermissionDenied, error_message: M.into(), language_tag: "en".into() });
		assert_eq!(says(&St("Permission denied")), "Permission denied");
		assert_eq!(says(&St("")), "Permission denied");
		assert_eq!(says(&St("quota reached")), "Permission denied: quota reached");
		assert_eq!(says(&Error::Timeout), "Timeout");

	}

	#[test]
	fn a_listed_entry_is_hidden_when_its_name_starts_with_a_dot() {

		let E = entry(".bashrc", false, 3771, Some(1_700_000_000));
		assert_eq!((E.size, E.modified_ms, E.attrs & 0x2), (3771, 1_700_000_000_000, 0x2));
		let D = entry("www", true, 4096, None);
		assert!(D.is_dir());
		assert_eq!((D.size, D.attrs & 0x2), (0, 0), "a folder's own size is the server's block, not what it holds");

	}

	#[test]
	#[cfg(not(windows))]
	fn on_linux_every_name_that_stays_in_the_folder_comes_down() {

		let mut Taken = std::collections::HashSet::new();
		for IsOk in ["CON", "aux.txt", "trailing.", "what?.txt", "File.txt", "file.txt"] {
			assert!(comes_down(IsOk, &mut Taken), "{IsOk}");
		}
		for Bad in ["", "..", "a/b", "x\0y"] {
			assert!(!comes_down(Bad, &mut Taken), "{Bad:?}");
		}

	}

	#[test]
	#[cfg(windows)]
	fn a_folder_comes_down_without_names_windows_takes_for_one() {

		let mut Taken = std::collections::HashSet::new();
		assert!(comes_down("File.txt", &mut Taken));
		assert!(!comes_down("file.txt", &mut Taken), "a name differing only in case is left out, not written over the first");
		assert!(!comes_down("FILE.TXT", &mut Taken));
		assert!(comes_down("other.txt", &mut Taken));
		for Bad in ["what?.txt", "CON", "trailing.", "aux.txt"] {
			assert!(!comes_down(Bad, &mut Taken), "{Bad}");
		}

	}

	#[test]
	#[cfg(windows)]
	fn an_item_whose_own_name_cannot_come_down_is_an_error_not_another_name() {

		let Dest = std::env::temp_dir().join(format!("fw-sftp-names-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dest);
		std::fs::create_dir_all(&Dest).unwrap();
		for Bad in ["CON", "aux.txt", "trailing."] {
			let E = download_checked(&format!("sftp://u@127.0.0.1:9/d/{Bad}"), false, &Dest, &|| false).err().expect(Bad);
			assert_eq!(E.kind(), std::io::ErrorKind::InvalidInput, "{Bad}: {E}");
		}
		std::fs::write(Dest.join("File.txt"), b"UPPER").unwrap();
		let E = download_checked("sftp://u@127.0.0.1:9/d/file.txt", false, &Dest, &|| false).err().expect("a name already there");
		assert_eq!(E.kind(), std::io::ErrorKind::AlreadyExists, "{E}");
		assert_eq!(std::fs::read(Dest.join("File.txt")).unwrap(), b"UPPER", "the copy already there is not written over");
		assert_eq!(std::fs::read_dir(&Dest).unwrap().count(), 1, "nothing is made under another name");
		let _ = std::fs::remove_dir_all(&Dest);

	}

	#[test]
	fn live_server() {

		let Ok(Base) = std::env::var("FW_SFTP_TEST") else { return };
		let Entries = list(&Base).expect("list");
		eprintln!("{:?}", Entries.iter().map(|e| e.name.to_string()).collect::<Vec<_>>());
		assert!(!Entries.is_empty());
		let Again = list(&Base).expect("list again");
		assert_eq!(Again.len(), Entries.len());

	}

	#[test]
	fn live_way_in() {

		if std::env::var("FW_SFTP_FLOW").is_err() {
			return;
		}
		let Question = |Url: &str| Question::decode(&list(Url).expect_err("a question").to_string());
		let Url = "sftp://tester@127.0.0.1:2222/";
		let Some(Question::UnknownKey { target: Target, algorithm: Algorithm, fingerprint: Fingerprint }) = Question(Url) else { panic!("asked about the key") };
		assert_eq!((Target.as_str(), Algorithm.as_str()), ("tester@127.0.0.1:2222", "ssh-ed25519"));
		assert!(Fingerprint.starts_with("SHA256:"), "{Fingerprint}");
		assert!(trust(&Target, "SHA256:not-the-one-shown").is_err(), "only the key the user was shown is trusted");
		trust(&Target, &Fingerprint).expect("trust");
		let Names: Vec<String> = list(Url).expect("list").iter().map(|E| E.name.to_string()).collect();
		assert!(Names.contains(&"readme.txt".to_string()) && Names.contains(&"docs".to_string()), "{Names:?}");
		let Inner = list("sftp://tester@127.0.0.1:2222/docs").expect("a folder inside");
		assert_eq!(Inner.iter().map(|E| (E.name.to_string(), E.size)).collect::<Vec<_>>(), vec![("data.bin".to_string(), 5000)]);
		let Url = "sftp://tester@127.0.0.1:2223/";
		let Some(Question::UnknownKey { target: Target, fingerprint: Fingerprint, .. }) = Question(Url) else { panic!("asked about the key") };
		trust(&Target, &Fingerprint).unwrap();
		assert_eq!(Question(Url), Some(Question::Password { target: Target.clone(), wrong: false, keys: true }));
		set_password(&Target, "nope".into());
		assert_eq!(Question(Url), Some(Question::Password { target: Target.clone(), wrong: true, keys: true }));
		assert_eq!(Question(Url), Some(Question::Password { target: Target.clone(), wrong: false, keys: true }), "a refused password is not kept");
		set_password(&Target, "pw-test".into());
		assert!(!list(Url).expect("list with the password").is_empty());
		assert!(passwords().lock().unwrap().is_empty(), "the password is forgotten once used");
		let Url = "sftp://tester@127.0.0.1:2225/";
		let Some(Question::UnknownKey { target: Target, fingerprint: Fingerprint, .. }) = Question(Url) else { panic!("asked about the key") };
		trust(&Target, &Fingerprint).unwrap();
		let E = list(Url).expect_err("refused").to_string();
		assert!(Question::decode(&E).is_none() && E.contains("accepts only SSH keys, and none of yours"), "{E}");
		let path = known_hosts().unwrap();
		let (_, Other) = russh::keys::known_hosts::known_host_keys_path("127.0.0.1", 2222, &path).unwrap().remove(0);
		russh::keys::known_hosts::learn_known_hosts_path("127.0.0.1", 2224, &Other, &path).unwrap();
		let E = list("sftp://tester@127.0.0.1:2224/").expect_err("refused").to_string();
		assert!(Question::decode(&E).is_none() && E.contains("known_hosts"), "{E}");

	}

	#[test]
	fn live_changes() {

		if std::env::var("FW_SFTP_RW").is_err() {
			return;
		}
		let Base = "sftp://tester@127.0.0.1:2222/";
		let Names = |Url: &str| -> Vec<String> { list(Url).expect("list").iter().map(|E| E.name.to_string()).collect() };
		if let Err(E) = list(Base)
			&& let Some(Question::UnknownKey { target: Target, fingerprint: Fingerprint, .. }) = Question::decode(&E.to_string())
		{
			trust(&Target, &Fingerprint).expect("trust");
		}
		let _ = delete(&format!("{Base}rw"), true);
		make_dir(Base, "rw").expect("new folder");
		let Rw = format!("{Base}rw");
		let Local = std::env::temp_dir().join(format!("fw-sftp-rw-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Local);
		std::fs::create_dir_all(Local.join("tree/inner")).unwrap();
		let Body: Vec<u8> = (0..700_000u32).map(|I| (I * 7) as u8).collect();
		std::fs::write(Local.join("big.bin"), &Body).unwrap();
		let Then = std::time::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
		std::fs::File::options().write(true).open(Local.join("big.bin")).unwrap().set_modified(Then).unwrap();
		std::fs::write(Local.join("tree/inner/x.txt"), b"x").unwrap();
		upload(&Local.join("big.bin"), &Rw).expect("upload");
		upload_tree(&Local.join("tree"), &Rw).expect("upload a folder");
		assert_eq!(Names(&Rw).len(), 2);
		let Back = Local.join("back.bin");
		download(&format!("{Rw}/big.bin"), &Back).expect("download");
		assert_eq!(std::fs::read(&Back).unwrap(), Body, "the file comes back as it went");
		let There = list(&Rw).unwrap().into_iter().find(|E| E.name.to_string() == "big.bin").unwrap().modified_ms;
		assert_eq!(There, 1_600_000_000_000, "the upload keeps the file's time");
		assert_eq!(std::fs::metadata(&Back).unwrap().modified().unwrap(), Then, "and the download keeps the server's");
		std::fs::create_dir_all(Local.join("stopped")).unwrap();
		let E = download_checked(&format!("{Rw}/big.bin"), false, &Local.join("stopped"), &|| true).err().expect("stopped");
		assert_eq!(E.kind(), std::io::ErrorKind::Interrupted);
		let Got = download_into(&format!("{Rw}/tree"), true, &Local.join("got")).expect("download a folder");
		assert_eq!(std::fs::read(Got.join("inner/x.txt")).unwrap(), b"x");
		new_file(&Rw, "new.txt").expect("a new file");
		upload(&Local.join("tree/inner/x.txt"), &Rw).expect("x.txt up");
		assert_eq!(new_file(&Rw, "x.txt").expect_err("taken").kind(), std::io::ErrorKind::AlreadyExists);
		assert_eq!(download(&format!("{Rw}/x.txt"), &Local.join("x-back.txt")).map(|()| std::fs::read(Local.join("x-back.txt")).unwrap()).unwrap(), b"x", "not emptied");
		delete(&format!("{Rw}/new.txt"), false).expect("delete new.txt");
		delete(&format!("{Rw}/x.txt"), false).expect("delete x.txt");
		rename(&format!("{Rw}/big.bin"), "renamed.bin").expect("rename");
		assert!(Names(&Rw).contains(&"renamed.bin".to_string()));
		assert!(rename(&format!("{Rw}/renamed.bin"), r"..\out").is_err(), "a name that leaves the folder is refused");
		move_into(&[format!("{Rw}/renamed.bin")], &format!("{Rw}/tree")).expect("move on the server");
		assert!(Names(&format!("{Rw}/tree")).contains(&"renamed.bin".to_string()) && !Names(&Rw).contains(&"renamed.bin".to_string()));
		upload(&Local.join("big.bin"), &format!("{Rw}/tree/inner")).expect("a second file");
		std::fs::write(Local.join("renamed.bin"), b"other").unwrap();
		upload(&Local.join("renamed.bin"), &Rw).expect("same name above");
		assert!(move_into(&[format!("{Rw}/renamed.bin")], &format!("{Rw}/tree")).is_err(), "a name already there is not replaced");
		assert_eq!(download(&format!("{Rw}/tree/renamed.bin"), &Local.join("kept.bin")).map(|()| std::fs::read(Local.join("kept.bin")).unwrap()).unwrap(), Body);
		assert!(move_into(&[format!("{Rw}/tree")], &format!("{Rw}/tree/inner")).is_err(), "a folder does not go into itself");
		let Link = |a: &'static str, B: &'static str| {
			on_server(&Rw, async |Sftp, path| Sftp.symlink(join(&path, a), join(&path, B)).await.map_err(|E| fail(E.to_string())))
		};
		if Link("link", "tree").is_ok() || Link("tree", "link").is_ok() {
			let Listed = list(&Rw).expect("list");
			if Listed.iter().any(|E| &*E.name == "link" && E.is_dir()) {
				delete(&format!("{Rw}/link"), true).expect("delete a link");
				let Tree = list(&format!("{Rw}/tree")).expect("the folder is still there");
				assert!(Tree.iter().any(|E| &*E.name == "inner"), "the folder a link pointed to keeps what it holds");
			}
		}
		delete(&Rw, true).expect("delete a folder with all it holds");
		assert!(!Names(Base).contains(&"rw".to_string()));
		let _ = std::fs::remove_dir_all(&Local);

	}
}
