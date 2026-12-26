use super::{Attempt, CloudError, CloudPath, MANAGER, MAX_REPLY, REQUEST, RcClient, Request, connect, current, decode_list, program};
use crate::t;
use anyhow::{Result, anyhow, bail, ensure};
use fw_core::hyperdrive::{is_cloud, valid_leaf};
use fw_win::fastcopy::{Conflict, Resolve};
use fw_win::fileops::{Tracker, Transfer};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

pub(crate) mod edit;
pub(crate) mod temp;

fn unsafe_path() -> anyhow::Error {
	anyhow!(t!("Bu ad veya konum hyperdrive aktarımı için kullanılamaz."))
}

fn lost() -> anyhow::Error {
	anyhow!(t!("hyperdrive işleminin sonucu doğrulanamadı. Yeniden denemeden önce ilgili klasörleri kontrol edin."))
}

fn message(E: CloudError) -> anyhow::Error {
	anyhow!(E.message())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Endpoint {
	Local(PathBuf),
	Cloud(CloudPath),
}

impl Endpoint {
	fn parse(path: &Path) -> Result<Self> {

		if is_cloud(path) {
			return CloudPath::parse(path).map(Self::Cloud).ok_or_else(unsafe_path);
		}
		let mut Parts = path.components();
		if !path.is_absolute() || !matches!(Parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::UNC(_, _)))
			|| path.to_str().is_none() || Parts.any(|Part| match Part {
				Component::Normal(N) => !N.to_str().is_some_and(fw_win::sftp::local_name_ok),
				Component::RootDir => false,
				_ => true,
			})
		{
			return Err(unsafe_path());
		}
		Ok(Self::Local(path.to_owned()))

	}

	fn child(&self, Name: &str) -> Result<Self> {
		match self {
			Self::Cloud(P) => P.child(Name).map(Self::Cloud).ok_or_else(unsafe_path),
			Self::Local(P) if fw_win::sftp::local_name_ok(Name) => Ok(Self::Local(P.join(Name))),
			_ => Err(unsafe_path()),
		}
	}

	fn name(&self) -> Result<&str> {
		match self {
			Self::Cloud(P) if !P.path().is_empty() => Ok(P.name()),
			Self::Local(P) => P.file_name().and_then(|S| S.to_str()).ok_or_else(unsafe_path),
			_ => Err(unsafe_path()),
		}
	}

	fn address(&self) -> PathBuf {
		match self {
			Self::Cloud(P) => P.address(),
			Self::Local(P) => P.clone(),
		}
	}

	fn folder(&self) -> String {
		match self {
			Self::Cloud(P) => format!("{}:{}", P.remote(), P.path()),
			Self::Local(P) => P.to_string_lossy().into_owned(),
		}
	}

	fn file(&self) -> (String, &str) {
		match self {
			Self::Cloud(P) => (format!("{}:", P.remote()), P.path()),
			Self::Local(P) => (P.parent().unwrap().to_string_lossy().into_owned(), P.file_name().unwrap().to_str().unwrap()),
		}
	}

	fn contains(&self, Other: &Self) -> bool {

		let (Self::Cloud(A), Self::Cloud(B)) = (self, Other) else { return false };
		if A.remote() != B.remote() { return false; }
		let (A, B) = (A.path().to_uppercase(), B.path().to_uppercase());
		A == B || B.strip_prefix(&A).is_some_and(|S| S.starts_with('/'))

	}

	fn account(&self) -> Option<&str> {
		match self { Self::Cloud(P) => Some(P.remote()), _ => None }
	}
}

#[derive(Debug)]
pub(super) struct Job {
	src: Endpoint,
	dst: Endpoint,
	kind: Transfer,
	dir: bool,
	size: Option<u64>,
	replace: bool,
}

impl Job {
	pub(super) fn parts(&self) -> (&'static str, Value, u64) {

		let Moving = self.kind == Transfer::Move;
		let (Method, mut Args) = if self.dir {
			let mut Args = json!({"srcFs": self.src.folder(), "dstFs": self.dst.folder(), "createEmptySrcDirs": true});
			if Moving {
				Args["deleteEmptySrcDirs"] = json!(true);
			}
			(if Moving { "sync/move" } else { "sync/copy" }, Args)
		} else {
			let (Src, From) = self.src.file();
			let (Dst, To) = self.dst.file();
			(if Moving { "operations/movefile" } else { "operations/copyfile" },
				json!({"srcFs": Src, "srcRemote": From, "dstFs": Dst, "dstRemote": To}))
		};
		Args["_async"] = json!(true);
		Args["_config"] = json!({"IgnoreTimes": true, "Immutable": !self.replace});
		(Method, Args, MAX_REPLY)

	}
}

struct Session {
	client: RcClient,
	attempt: Arc<Attempt>,
}

struct Active {
	src: PathBuf,
	dst: PathBuf,
	moving: bool,
}

static ACTIVE: parking_lot::Mutex<Vec<Active>> = parking_lot::Mutex::new(Vec::new());

struct Reservation(PathBuf);

impl Active {
	fn key(Item: &Endpoint) -> PathBuf {
		match Item {
			Endpoint::Local(P) => PathBuf::from(P.to_string_lossy().to_uppercase()),
			Endpoint::Cloud(P) => PathBuf::from(format!("rclone:{}:/{}", P.remote(), P.path().to_uppercase())),
		}
	}

	fn overlaps(&self, Other: &Self) -> bool {

		let Touches = |A: &Path, B: &Path| A.starts_with(B) || B.starts_with(A);
		Touches(&self.dst, &Other.dst) || Touches(&self.dst, &Other.src) || Touches(&self.src, &Other.dst)
			|| (self.moving || Other.moving) && Touches(&self.src, &Other.src)

	}

	fn reserve(Src: &Endpoint, Dst: &Endpoint, Moving: bool) -> Result<Reservation> {

		let Item = Self { src: Self::key(Src), dst: Self::key(Dst), moving: Moving };
		let mut Active = ACTIVE.lock();
		ensure!(!Active.iter().any(|other| Item.overlaps(other)), "{}", t!("hyperdrive aktarımı sürüyor. Bittiğinde yeniden deneyin."));
		let Guard = Reservation(Item.dst.clone());
		Active.push(Item);
		Ok(Guard)

	}
}

impl Drop for Reservation {
	fn drop(&mut self) {
		ACTIVE.lock().retain(|Item| Item.dst != self.0);
	}
}

impl Drop for Session {
	fn drop(&mut self) {
		MANAGER.lock().transfers -= 1;
	}
}

impl Session {
	fn open(Generation: u64, Sources: &[Endpoint], Dest: &Endpoint) -> Result<Self> {

		current(Generation).map_err(message)?;
		ensure!(program().is_some(), "{}", CloudError::NotInstalled.message());
		let Client = connect().map_err(message)?;
		let mut State = MANAGER.lock();
		ensure!(Client.generation == Generation, "{}", CloudError::Disconnected.message());
		for Endpoint in Sources.iter().chain([Dest]) {
			if let Endpoint::Cloud(P) = Endpoint {
				State.authorize(Generation, P).map_err(message)?;
			}
		}
		ensure!(State.transfers < 4, "{}", t!("hyperdrive aktarımı sürüyor. Bittiğinde yeniden deneyin."));
		let Attempt = State.attempt.clone().ok_or_else(lost)?;
		State.transfers += 1;
		Ok(Self { client: Client, attempt: Attempt })

	}

	fn call(&self, Request: Request<'_>) -> Result<Value, CloudError> {

		current(self.client.generation)?;
		let Control = matches!(Request, Request::Status(_) | Request::Stats(_) | Request::Stop(_));
		if let Request::Stop(Id) = &Request && !self.attempt.jobs.lock().remove(Id) {
			return Err(CloudError::Disconnected);
		}
		let Bytes = self.client.post(Request, if Control { Duration::from_secs(5) } else { REQUEST })?;
		current(self.client.generation)?;
		serde_json::from_slice(&Bytes).map_err(|_| CloudError::InvalidReply)

	}

	fn names(&self, Dest: &Endpoint) -> Result<HashMap<String, String>> {

		let mut Names = HashMap::new();
		let mut Add = |Name: String| {
			Names.entry(Name.to_uppercase()).and_modify(|N: &mut String| N.clear()).or_insert(Name);
		};
		match Dest {
			Endpoint::Cloud(P) => {
				current(self.client.generation).map_err(message)?;
				let Data = self.client.post(Request::List(P), REQUEST).map_err(message)?;
				for Entry in decode_list(&Data).map_err(message)? {
					Add(Entry.name.to_string());
				}
			}
			Endpoint::Local(P) => {
				for E in std::fs::read_dir(P)? {
					Add(E?.file_name().into_string().map_err(|_| unsafe_path())?);
				}
			}
		}
		Ok(Names)

	}

	fn inspect(&self, Item: &Endpoint) -> Result<Option<Info>> {
		match Item {
			Endpoint::Local(P) => match std::fs::symlink_metadata(P) {
				Ok(Meta) => local_info(Meta).map(Some),
				Err(E) if E.kind() == std::io::ErrorKind::NotFound => Ok(None),
				Err(E) => Err(E.into()),
			},
			Endpoint::Cloud(P) => stat(&self.call(Request::Stat(P)).map_err(message)?),
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Info {
	dir: bool,
	size: Option<u64>,
	time: Option<SystemTime>,
}

fn local_info(Meta: std::fs::Metadata) -> Result<Info> {

	use std::os::windows::fs::MetadataExt;
	if Meta.file_attributes() & 0x400 != 0 || !(Meta.is_dir() || Meta.is_file()) {
		return Err(unsafe_path());
	}
	Ok(Info { dir: Meta.is_dir(), size: Meta.is_file().then_some(Meta.len()), time: Meta.modified().ok() })

}

fn stat(Reply: &Value) -> Result<Option<Info>> {

	let Invalid = || message(CloudError::InvalidReply);
	if Reply.get("error").is_some() { return Err(Invalid()); }
	let Item = Reply.get("item").ok_or_else(Invalid)?;
	if Item.is_null() { return Ok(None); }
	let Dir = Item["IsDir"].as_bool().ok_or_else(Invalid)?;
	let Time = Item["ModTime"].as_str().filter(|S| !S.starts_with("0001-"))
		.and_then(|S| chrono::DateTime::parse_from_rfc3339(S).ok()).map(SystemTime::from);
	Ok(Some(Info { dir: Dir, size: Item["Size"].as_u64(), time: Time }))

}

fn tree_size(Reply: &Value, Windows: bool) -> Result<Option<u64>> {

	let Invalid = || message(CloudError::InvalidReply);
	if Reply.get("error").is_some() { return Err(Invalid()); }
	let List = Reply.get("list").ok_or_else(Invalid)?;
	if List.is_null() { return Ok(Some(0)); }
	let mut Seen = HashSet::new();
	let mut Bytes = Some(0u64);
	for Entry in List.as_array().ok_or_else(Invalid)? {
		let path = Entry["Path"].as_str().ok_or_else(Invalid)?;
		if !path.split('/').all(|N| valid_leaf(N) && (!Windows || fw_win::sftp::local_name_ok(N)))
			|| Entry["Name"].as_str() != path.rsplit('/').next()
			|| !Seen.insert(path.to_uppercase())
		{
			return Err(unsafe_path());
		}
		if !Entry["IsDir"].as_bool().ok_or_else(Invalid)? {
			Bytes = Bytes.and_then(|N| N.checked_add(Entry["Size"].as_u64()?));
		}
	}
	Ok(Bytes)

}

fn local_tree_size(Root: &Path, Tracker: &Tracker) -> Result<Option<u64>> {

	let mut Dirs = vec![Root.to_owned()];
	let mut Size = 0u64;
	while let Some(Dir) = Dirs.pop() {
		let mut Names = HashSet::new();
		for Child in std::fs::read_dir(Dir)? {
			if Tracker.cancel.load(Ordering::Relaxed) { return Ok(None); }
			let Child = Child?;
			let Name = Child.file_name().into_string().map_err(|_| unsafe_path())?;
			if !fw_win::sftp::local_name_ok(&Name) || !Names.insert(Name.to_uppercase()) { return Err(unsafe_path()); }
			let Info = local_info(Child.metadata()?)?;
			if Info.dir {
				Dirs.push(Child.path());
			} else {
				Size = Size.saturating_add(Info.size.unwrap_or(0));
			}
		}
	}
	Ok(Some(Size))

}

fn plan(session: &Session, Kind: Transfer, Sources: Vec<Endpoint>, Dest: &Endpoint, Tracker: &Tracker) -> Result<Option<Vec<Job>>> {

	let mut Names = session.names(Dest)?;
	let mut Jobs = Vec::new();
	let mut Conflicts = Vec::new();
	let mut Indices = Vec::new();
	let mut Incoming = HashSet::new();
	for Src in Sources {
		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(None); }
		let Name = Src.name()?;
		let Key = Name.to_uppercase();
		if !Incoming.insert(Key.clone()) || Src.contains(Dest) { return Err(unsafe_path()); }
		let mut Dst = Dest.child(Name)?;
		let Info = session.inspect(&Src)?.ok_or_else(|| message(CloudError::Missing))?;
		if let Some(Existing) = Names.get(&Key) {
			Dst = Dest.child(Existing)?;
			if Src.contains(&Dst) {
				if Kind == Transfer::Move { return Err(unsafe_path()); }
				Dst = Dest.child(&fw_win::remote::kept_name(Name, Info.dir, &|S| Names.contains_key(&S.to_uppercase())))?;
			} else {
				let Old = session.inspect(&Dst)?.ok_or_else(|| message(CloudError::Missing))?;
				Indices.push(Jobs.len());
				Conflicts.push(Conflict {
					src: Src.address(), dst: Dst.address(), src_dir: Info.dir, dst_dir: Old.dir,
					src_size: Info.size.unwrap_or(0), dst_size: Old.size.unwrap_or(0), src_time: Info.time, dst_time: Old.time,
				});
			}
		}
		Names.insert(Dst.name()?.to_uppercase(), Dst.name()?.to_owned());
		Jobs.push(Job { src: Src, dst: Dst, kind: Kind, dir: Info.dir, size: Info.size, replace: false });
	}
	if !Conflicts.is_empty() {
		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(None); }
		current(session.client.generation).map_err(message)?;
		let Some(Answers) = Tracker.ask.as_ref().and_then(|Ask| Ask(&Conflicts)) else { return Ok(None) };
		if Answers.len() != Conflicts.len() { return Ok(None); }
		let mut Skip = HashSet::new();
		for ((Index, Clash), Answer) in Indices.into_iter().zip(Conflicts).zip(Answers) {
			let Job = &mut Jobs[Index];
			match Answer {
				Resolve::Skip => { Skip.insert(Index); }
				Resolve::Replace if !Clash.src_dir && !Clash.dst_dir => Job.replace = true,
				Resolve::Replace => bail!("{}", t!("Bir klasörün üzerine yazılamaz. Atla veya İkisini de tut seçeneğini kullanın.")),
				Resolve::KeepBoth | Resolve::As(_) => {
					let Wanted = match &Answer {
						Resolve::As(N) if valid_leaf(N) => N.as_str(),
						_ => Job.src.name()?,
					};
					let Taken = |S: &str| Names.contains_key(&S.to_uppercase());
					let New = if Taken(Wanted) { fw_win::remote::kept_name(Wanted, Job.dir, &Taken) } else { Wanted.to_owned() };
					Job.dst = Dest.child(&New)?;
					Names.insert(New.to_uppercase(), New);
				}
			}
		}
		Jobs = Jobs.into_iter().enumerate().filter_map(|(I, Job)| (!Skip.contains(&I)).then_some(Job)).collect();
	}
	for Job in &mut Jobs {
		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(None); }
		if Job.src.contains(&Job.dst) { return Err(unsafe_path()); }
		if Job.dir {
			Job.size = match &Job.src {
				Endpoint::Local(P) => local_tree_size(P, Tracker)?,
				Endpoint::Cloud(P) => tree_size(&session.call(Request::Tree(P)).map_err(message)?, matches!(Dest, Endpoint::Local(_)))?,
			};
		}
	}
	Ok(Some(Jobs))

}

#[derive(Debug, PartialEq)]
pub(super) enum State {
	Running,
	Finished(bool),
}

pub(super) fn status(Reply: &Value, Id: u64, Instance: Option<&str>) -> Option<State> {

	if Reply["id"].as_u64()? != Id || Instance.is_some_and(|S| Reply["executeId"].as_str() != Some(S)) {
		return None;
	}
	if !Reply["finished"].as_bool()? { return Some(State::Running); }
	Some(State::Finished(Reply["success"].as_bool()?))

}

fn progress(Before: u64, Stats: &Value, After: Option<u64>) -> Option<(u64, u64)> {

	let Total = Stats["totalBytes"].as_u64().filter(|N| *N > 0)?;
	let Done = Stats["bytes"].as_u64()?.min(Total);
	Some((Before.saturating_add(Done), Before.saturating_add(Total).saturating_add(After?)))

}

fn follow(
	Id: u64, Instance: Option<&str>, Tracker: &Tracker,
	mut Call: impl FnMut(Request<'_>) -> Result<Value, CloudError>,
	mut Report: impl FnMut(&Value), mut Wait: impl FnMut(),
) -> Result<bool> {

	let Group = format!("job/{Id}");
	let mut Failures = 0;
	let mut Stopping = None;
	let mut Acknowledged = false;
	loop {
		if Stopping.is_none() && Tracker.cancel.load(Ordering::Relaxed) {
			Stopping = Some(Instant::now());
			Acknowledged = Call(Request::Stop(Id)).is_ok_and(|V| V.is_object() && V.get("error").is_none());
		}
		let Reply = Call(Request::Status(Id));
		let State = Reply.as_ref().ok().and_then(|R| status(R, Id, Instance));
		match State {
			Some(State::Finished(true)) => return Ok(true),
			Some(State::Finished(false)) if Acknowledged => return Ok(false),
			Some(State::Finished(false)) => bail!("{}", t!("hyperdrive işlemi başarısız oldu. Bazı değişiklikler uygulanmış olabilir.")),
			Some(State::Running) => {
				Failures = 0;
				if Stopping.is_none() && !Tracker.cancel.load(Ordering::Relaxed) && let Ok(Stats) = Call(Request::Stats(&Group)) {
					Report(&Stats);
				}
			}
			None => {
				Failures += 1;
				if Failures >= 3 {
					if Stopping.is_none() && Reply.is_err() {
						let _ = Call(Request::Stop(Id));
					}
					return Err(lost());
				}
			}
		}
		if Stopping.is_some_and(|At| At.elapsed() >= Duration::from_secs(15)) { return Err(lost()); }
		Wait();
	}

}

impl Session {
	fn submit(&self, Request: Request<'_>, Tracker: &Tracker, Report: impl FnMut(&Value)) -> Result<bool> {

		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
		let Submitted = self.call(Request).map_err(|_| lost())?;
		let Id = Submitted["jobid"].as_u64().filter(|N| *N > 0).ok_or_else(lost)?;
		self.attempt.jobs.lock().insert(Id);
		let Done = follow(Id, Submitted["executeId"].as_str(), Tracker, |Req| self.call(Req), Report,
			|| {
				let Stopping = Tracker.cancel.load(Ordering::Relaxed);
				for _ in 0..10 {
					std::thread::sleep(Duration::from_millis(50));
					if !Stopping && Tracker.cancel.load(Ordering::Relaxed) { break; }
				}
			});
		self.attempt.jobs.lock().remove(&Id);
		Done

	}
}

pub(crate) fn generation() -> Option<u64> {

	let State = MANAGER.lock();
	(State.enabled && !State.changing).then_some(State.generation)

}

pub(crate) fn run(
	Generation: u64, Kind: Transfer, Sources: &[PathBuf], Dest: &Path, Tracker: &Tracker,
	mut Arrived: impl FnMut(PathBuf),
) -> Result<bool> {

	let Dest = Endpoint::parse(Dest)?;
	let Sources = Sources.iter().map(|P| Endpoint::parse(P)).collect::<Result<Vec<_>>>()?;
	if Sources.is_empty() || Sources.iter().any(|S| S.account() != Sources[0].account())
		|| Dest.account().is_none() && Sources[0].account().is_none()
	{
		return Err(unsafe_path());
	}
	if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
	let session = Session::open(Generation, &Sources, &Dest)?;
	let Some(Jobs) = plan(&session, Kind, Sources, &Dest, Tracker)? else { return Ok(false) };
	let Count = Jobs.len() as u32;
	let mut Before = 0u64;
	let mut Remaining = Jobs.iter().rev().scan(Some(0u64), |Sum, Job| {
		let After = *Sum;
		*Sum = After.and_then(|S| S.checked_add(Job.size?));
		Some(After)
	}).collect::<Vec<_>>();
	for (I, Job) in Jobs.iter().enumerate() {
		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
		let After = Remaining.pop().flatten();
		Tracker.bytes.set(0, 0);
		(Tracker.on_progress)(Count, I as u32, Some(Job.src.name()?.to_owned()));
		let _reservation = Active::reserve(&Job.src, &Job.dst, Kind == Transfer::Move)?;
		let Existing = session.inspect(&Job.dst)?;
		if Existing.is_some() != Job.replace || Existing.is_some_and(|Info| Info.dir) { return Err(unsafe_path()); }
		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
		if !session.inspect(&Job.src)?.is_some_and(|Info| Info.dir == Job.dir) { return Err(unsafe_path()); }
		{
			let State = MANAGER.lock();
			for Endpoint in [&Job.src, &Job.dst] {
				if let Endpoint::Cloud(P) = Endpoint {
					State.authorize(Generation, P).map_err(message)?;
				}
			}
		}
		let mut Size = Job.size.unwrap_or(0);
		let Done = session.submit(Request::Submit(Job), Tracker, |Stats| {
			if let Some(N) = Stats["totalBytes"].as_u64().filter(|N| *N > 0) { Size = N; }
			let (D, T) = progress(Before, Stats, After).unwrap_or_default();
			Tracker.bytes.set(D, T);
			(Tracker.on_progress)(Count, I as u32, None);
		});
		if !Done? { return Ok(false); }
		Before = Before.saturating_add(Size);
		Arrived(Job.dst.address());
		let Total = After.map(|N| Before.saturating_add(N)).unwrap_or(0);
		Tracker.bytes.set(Before, Total);
		(Tracker.on_progress)(Count, I as u32 + 1, None);
	}
	Ok(true)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn endpoint(path: &str) -> Endpoint {
		Endpoint::parse(Path::new(path)).unwrap()
	}

	#[test]
	fn files_use_relative_names_and_folder_jobs_include_the_leaf() {

		let mut Job = Job {
			src: endpoint(r"C:\Trips\İzmir.jpg"), dst: endpoint("rclone:home:Photos/İzmir.jpg"),
			kind: Transfer::Copy, dir: false, size: Some(12), replace: false,
		};
		let (Method, Args, _) = Request::Submit(&Job).parts();
		assert_eq!(Method, "operations/copyfile");
		assert_eq!(Args, json!({"srcFs":r"C:\Trips", "srcRemote":"İzmir.jpg", "dstFs":"home:", "dstRemote":"Photos/İzmir.jpg",
			"_async":true, "_config":{"IgnoreTimes":true, "Immutable":true}}));
		std::mem::swap(&mut Job.src, &mut Job.dst);
		Job.kind = Transfer::Move;
		Job.replace = true;
		let (Method, Args, _) = Job.parts();
		assert_eq!(Method, "operations/movefile");
		assert_eq!(Args["srcFs"], "home:");
		assert_eq!(Args["dstRemote"], "İzmir.jpg");
		assert_eq!(Args["_config"]["Immutable"], false);
		assert_eq!(Args["_config"]["IgnoreTimes"], true);
		Job.src = endpoint("rclone:work:May");
		Job.dst = endpoint("rclone:home:Trips/May (2)");
		Job.dir = true;
		Job.replace = false;
		let (Method, Args, _) = Job.parts();
		assert_eq!(Method, "sync/move");
		assert_eq!(Args["srcFs"], "work:May");
		assert_eq!(Args["dstFs"], "home:Trips/May (2)");
		assert_eq!(Args["deleteEmptySrcDirs"], true);
		Job.kind = Transfer::Copy;
		let (Method, Args, _) = Job.parts();
		assert_eq!(Method, "sync/copy");
		assert!(Args.get("deleteEmptySrcDirs").is_none());
		assert_eq!(Args["createEmptySrcDirs"], true);

	}

	#[test]
	fn endpoints_reject_ambiguous_addresses_and_unsafe_download_names() {

		for Bad in ["rclone:C:Windows", "rclone:work:../a", "ftp://host/a", "sftp://host/a",
			"C:relative", "local:foo", r"\\.\PhysicalDrive0", r"C:\a\..\b", r"C:\a:b"] {
			assert!(Endpoint::parse(Path::new(Bad)).is_err(), "{Bad}");
		}
		assert!(endpoint("rclone:work:").name().is_err());
		let Src = endpoint("rclone:work:May");
		assert!(Src.contains(&Src));
		assert!(Src.contains(&endpoint("rclone:work:may/1")));
		assert!(!Src.contains(&endpoint("rclone:work:maybe")));
		assert!(!Src.contains(&endpoint("rclone:home:May")));
		for Bad in ["..", "a/b", "NUL.txt", "a:b", "a.", "x\\y", ""] {
			assert!(endpoint(r"C:\here").child(Bad).is_err());
		}

	}

	#[test]
	fn concurrent_copies_can_read_the_same_file_but_not_move_it_or_share_a_destination() {

		let Active = |Src, Dst, Moving| Active { src: Active::key(&endpoint(Src)), dst: Active::key(&endpoint(Dst)), moving: Moving };
		let First = Active("rclone:work:May", r"C:\Photos\May", false);
		assert!(!First.overlaps(&Active("rclone:work:May", r"C:\Photos\May2", false)));
		assert!(First.overlaps(&Active("rclone:work:May/1.jpg", r"D:\1.jpg", true)));
		assert!(First.overlaps(&Active("rclone:home:May", r"C:\photos\may", false)));
		assert!(First.overlaps(&Active(r"C:\Photos\May\1.jpg", "rclone:other:1.jpg", false)));

	}

	#[test]
	fn cloud_folders_have_no_replace_choice_but_files_still_do() {

		let mut Clash = Conflict {
			src: "rclone:work:May".into(), dst: r"C:\May".into(),
			src_dir: false, dst_dir: false, src_size: 1, dst_size: 1, src_time: None, dst_time: None,
		};
		assert!(!crate::conflict_dialog::cloud_folder(&Clash));
		Clash.dst_dir = true;
		assert!(crate::conflict_dialog::cloud_folder(&Clash));
		Clash.src_dir = true;
		assert!(crate::conflict_dialog::cloud_folder(&Clash));
		Clash.src = r"D:\May".into();
		assert!(!crate::conflict_dialog::cloud_folder(&Clash));

	}

	#[test]
	fn only_an_explicit_null_is_missing_and_nested_collisions_stop_a_move() {

		assert_eq!(stat(&json!({"item": null})).unwrap(), None);
		for Bad in [json!({}), json!({"error":"denied","item":null}), json!({"item":{}})] {
			assert!(stat(&Bad).is_err());
		}
		let First = json!({"Name":"A", "Path":"dir/A","IsDir":false,"Size":44});
		assert_eq!(tree_size(&json!({"list":[First]}), true).unwrap(), Some(44));
		assert_eq!(stat(&json!({"item":{"IsDir":false,"Size":-1}})).unwrap().unwrap().size, None);
		for path in ["dir/a", "../a", "dir/CON/a", "dir//a", "dir/a."] {
			let Other = json!({"Name":path.rsplit('/').next(), "Path":path,"IsDir":false,"Size":9});
			assert!(tree_size(&json!({"list":[First, Other]}), true).is_err(), "{path}");
		}

	}

	#[test]
	fn repeated_samples_count_previous_jobs_once_and_allow_changing_totals() {

		let Sample = |Done: i64, Total: i64| json!({"bytes":Done,"totalBytes":Total});
		assert_eq!(progress(20, &Sample(1, 4), Some(10)), Some((21, 34)));
		assert_eq!(progress(20, &Sample(2, 8), Some(10)), Some((22, 38)));
		assert_eq!(progress(20, &Sample(12, 8), Some(0)), Some((28, 28)));
		assert_eq!(progress(20, &Sample(1, 0), Some(0)), None);
		assert_eq!(progress(20, &Sample(1, -1), Some(0)), None);
		assert_eq!(progress(20, &Sample(1, 2), None), None);
		assert_eq!(progress(u64::MAX, &Sample(1, 2), Some(1)), Some((u64::MAX, u64::MAX)));

	}

	fn tracker() -> Tracker {
		Tracker::new(Box::new(|_, _, _| {}), Arc::default())
	}

	#[test]
	fn a_job_never_uses_another_jobs_stats_or_a_restarted_helpers_result() {

		let Done = json!({"id":7, "executeId":"first", "finished":true, "success":true});
		assert_eq!(status(&Done, 8, Some("first")), None);
		assert_eq!(status(&Done, 7, Some("second")), None);
		assert_eq!(status(&json!({"id":7,"finished":true}), 7, None), None);
		let mut Polls = 0;
		let mut Samples = 0;
		let result = follow(7, Some("first"), &tracker(), |Req| {
			let (Method, Args, _) = Req.parts();
			match Method {
				"job/status" => {
					assert_eq!(Args, json!({"jobid":7}));
					Polls += 1;
					if Polls == 2 { return Ok(Done.clone()); }
					Ok(json!({"id":7,"executeId":"first","finished":false}))
				}
				"core/stats" => {
					assert_eq!(Args["group"], "job/7");
					Ok(json!({"bytes":7,"totalBytes":7}))
				}
				_ => panic!("unexpected request"),
			}
		}, |_| Samples += 1, || {});
		assert!(result.unwrap());
		assert_eq!((Polls, Samples), (2, 1));

	}

	#[test]
	fn cancel_stops_once_and_a_completed_move_wins_the_race() {
		for Success in [true, false] {
			let tracker = tracker();
			tracker.cancel.store(true, Ordering::Relaxed);
			let mut Stops = 0;
			let mut Polls = 0;
			let result = follow(3, None, &tracker, |Req| match Req {
				Request::Stop(3) => { Stops += 1; Ok(json!({})) }
				Request::Status(3) => {
					Polls += 1;
					Ok(json!({"id":3, "finished":Polls == 2, "success":Success}))
				}
				_ => panic!("unexpected request"),
			}, |_| panic!(), || {});
			assert_eq!(result.unwrap(), Success);
			assert_eq!((Stops, Polls), (1, 2));
		}
	}

	#[test]
	fn a_failed_stop_does_not_confirm_cancellation_or_expose_raw_errors() {

		let tracker = tracker();
		tracker.cancel.store(true, Ordering::Relaxed);
		let result = follow(8, None, &tracker, |Req| match Req {
			Request::Stop(8) => Err(CloudError::Timeout),
			Request::Status(8) => Ok(json!({"id":8, "finished":true, "success":false, "error":"provider details"})),
			_ => panic!("unexpected request"),
		}, |_| panic!(), || {});
		assert!(!result.unwrap_err().to_string().contains("provider details"));

	}

	#[test]
	fn lost_replies_are_bounded_and_never_resubmit_a_write() {

		let mut Calls = Vec::new();
		let result = follow(2, None, &tracker(), |Req| {
			Calls.push(Req.parts().0);
			Err(CloudError::Timeout)
		}, |_| panic!(), || {});
		assert!(result.is_err());
		assert_eq!(Calls, ["job/status", "job/status", "job/status", "job/stop"]);

	}
}
