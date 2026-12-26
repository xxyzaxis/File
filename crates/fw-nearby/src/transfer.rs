use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};

use crate::proto::{self, Answer, Done, FileHeader, Hello, Item, Outcome, PairConfirm, Purpose, SpeedReport};
use crate::{EstimateSource, Inner, Offer, SpeedResult, TransferResult, Visibility};

const CHUNK: usize = 1 << 20;
const BLOCK: usize = 4 << 20;
const DECISION: Duration = Duration::from_secs(180);
const CONNECT: Duration = Duration::from_secs(6);
pub const PART: &str = ".ferrying";
const SPEED_FROM_TRANSFER_MIN: u64 = 4 << 20;

pub fn collect(Paths: &[PathBuf]) -> anyhow::Result<(Vec<Item>, Vec<Option<PathBuf>>)> {

	let mut Items = Vec::new();
	let mut Sources = Vec::new();
	for P in Paths {
		let Name = P.file_name().ok_or_else(|| anyhow!("{} has no name", P.display()))?.to_string_lossy().to_string();
		walk(P, &Name, &mut Items, &mut Sources)?;
	}
	Ok((Items, Sources))

}

fn walk(path: &Path, Rel: &str, Items: &mut Vec<Item>, Sources: &mut Vec<Option<PathBuf>>) -> anyhow::Result<()> {

	use unicode_normalization::UnicodeNormalization as _;
	let Rel: String = Rel.nfc().collect();
	let Meta = std::fs::symlink_metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
	let Mtime = Meta.modified().ok().and_then(|M| M.duration_since(std::time::UNIX_EPOCH).ok()).map(|D| D.as_millis() as i64);
	if Meta.file_type().is_symlink() {
		let Target = std::fs::read_link(path)?.to_string_lossy().replace('\\', "/");
		Items.push(Item { path: Rel, link: Some(Target), mtime: Mtime, ..Default::default() });
		Sources.push(None);
	} else if Meta.is_dir() {
		let mut Children: Vec<_> = std::fs::read_dir(path)?.flatten().collect();
		Children.sort_by_key(|E| E.file_name());
		if Children.is_empty() {
			Items.push(Item { path: Rel.clone(), dir: true, mtime: Mtime, ..Default::default() });
			Sources.push(None);
		}
		for C in Children {
			let ChildRel = format!("{Rel}/{}", C.file_name().to_string_lossy());
			walk(&C.path(), &ChildRel, Items, Sources)?;
		}
	} else {
		Items.push(Item { path: Rel, size: Meta.len(), mode: mode_of(&Meta), mtime: Mtime, ..Default::default() });
		Sources.push(Some(path.to_path_buf()));
	}
	Ok(())

}

#[cfg(unix)]
fn mode_of(Meta: &std::fs::Metadata) -> Option<u32> {

	use std::os::unix::fs::PermissionsExt as _;
	Some(Meta.permissions().mode() & 0o7777)

}

#[cfg(not(unix))]
fn mode_of(_: &std::fs::Metadata) -> Option<u32> {
	None
}

const ADDRESS_WAIT: Duration = Duration::from_secs(10);

pub async fn connect(Inner: &Inner, Addrs: &[SocketAddr], PeerId: &str) -> anyhow::Result<quinn::Connection> {

	let mut Addrs = Addrs.to_vec();
	if Addrs.is_empty() && !PeerId.is_empty() {
		let Until = tokio::time::Instant::now() + ADDRESS_WAIT;
		while Addrs.is_empty() && tokio::time::Instant::now() < Until {
			tokio::time::sleep(Duration::from_millis(250)).await;
			Addrs = Inner.addrs_of(PeerId).unwrap_or_default();
		}
	}
	let mut Last = anyhow!("the device has announced no address this computer can reach");
	for Addr in &Addrs {
		let Attempt = async {
			let Connecting = Inner.endpoint.connect_with(Inner.client.clone(), *Addr, "foldwick")?;
			anyhow::Ok(Connecting.await?)
		};
		match tokio::time::timeout(CONNECT, Attempt).await {
			Ok(Ok(C)) => return Ok(C),
			Ok(Err(E)) => Last = E,
			Err(_) => Last = anyhow!("{Addr} did not answer"),
		}
	}
	Err(Last)

}

pub async fn send(Inner: Arc<Inner>, Tid: u64, Addrs: Vec<SocketAddr>, PeerId: String, Paths: Vec<PathBuf>) -> TransferResult {

	let R = send_inner(&Inner, Tid, &Addrs, &PeerId, Paths).await;
	let Result = result_of(&Inner, Tid, R.map(|_| Vec::new()));
	Inner.forget_transfer(Tid);
	Result

}

async fn send_inner(Inner: &Arc<Inner>, Tid: u64, Addrs: &[SocketAddr], PeerId: &str, Paths: Vec<PathBuf>) -> anyhow::Result<()> {

	let (Items, Sources) = tokio::task::spawn_blocking(move || collect(&Paths)).await??;
	let Conn = connect(Inner, Addrs, PeerId).await?;
	let Fp = crate::tls::peer_fingerprint(&Conn).ok_or_else(|| anyhow!("the device showed no certificate"))?;
	if !PeerId.is_empty() && crate::identity::id_of(&Fp) != PeerId {
		Conn.close(0u32.into(), b"wrong device");
		bail!("another device answered at that address");
	}
	Inner.track(Tid, Conn.clone());
	let (mut CtlSend, mut CtlRecv) = Conn.open_bi().await?;
	let Hello = Hello { proto: proto::PROTOCOL, id: Inner.me.id.clone(), name: Inner.cfg.name.clone(), os: Inner.cfg.os.clone(), purpose: Purpose::Send { items: Items.clone() } };
	proto::write_frame(&mut CtlSend, &Hello).await?;
	let answer: Answer = tokio::time::timeout(DECISION, proto::read_frame(&mut CtlRecv)).await.map_err(|_| anyhow!("no answer from the device"))??;
	if !answer.accept {
		bail!("{}", answer.reason.unwrap_or_else(|| "the device declined".into()));
	}
	let Total: u64 = Items.iter().map(|I| I.size).sum();
	let Resumed = answer.resume.iter().sum::<u64>().min(Total);
	let done = Arc::new(AtomicU64::new(Resumed));
	let Ticker = progress_ticker(Inner.clone(), Tid, done.clone(), Total);
	let Started = std::time::Instant::now();

	let Sem = Arc::new(tokio::sync::Semaphore::new(4usize));
	let mut Tasks = Vec::new();
	for (Index, (item, Source)) in Items.iter().zip(&Sources).enumerate() {
		let Some(Source) = Source.clone() else { continue };
		let Offset = answer.resume.get(Index).copied().unwrap_or(0).min(item.size);
		let (Conn, Sem, done) = (Conn.clone(), Sem.clone(), done.clone());
		Tasks.push(tokio::spawn(async move {
			let _permit = Sem.acquire_owned().await?;
			send_file(&Conn, Index as u32, &Source, Offset, &done).await
		}));
	}
	let mut Hashes = vec![String::new(); Items.len()];
	let mut FileI = Sources.iter().enumerate().filter(|(_, S)| S.is_some()).map(|(I, _)| I);
	for T in Tasks {
		let H = T.await??;
		if let Some(I) = FileI.next() {
			Hashes[I] = H;
		}
	}
	Ticker.store(true, Ordering::Relaxed);
	proto::write_frame(&mut CtlSend, &Done { hashes: Hashes }).await?;
	let Outcome: Outcome = tokio::time::timeout(Duration::from_secs(600), proto::read_frame(&mut CtlRecv)).await.map_err(|_| anyhow!("the device did not confirm"))??;
	let Moved = Total - Resumed;
	if Outcome.ok && Moved >= SPEED_FROM_TRANSFER_MIN {
		Inner.note_speed(&crate::identity::id_of(&Fp), rate(Moved, Started.elapsed().as_micros() as u64), EstimateSource::Transfer, rtt_ms(&Conn));
	}
	let _ = CtlSend.finish();
	Conn.close(0u32.into(), b"done");
	Inner.listener.progress(Tid, Total, Total);
	if Outcome.ok { Ok(()) } else { Err(anyhow!("{}", Outcome.error.unwrap_or_else(|| "the device could not keep the files".into()))) }

}

async fn send_file(Conn: &quinn::Connection, Index: u32, path: &Path, Offset: u64, done: &AtomicU64) -> anyhow::Result<String> {

	let mut Stream = Conn.open_uni().await?;
	proto::write_frame(&mut Stream, &FileHeader { index: Index, offset: Offset }).await?;
	let (Tx, mut Rx) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
	let path = path.to_path_buf();
	let Reader = tokio::task::spawn_blocking(move || -> anyhow::Result<String> {
		use std::io::Read as _;
		let mut File = std::fs::File::open(&path).with_context(|| format!("cannot open {}", path.display()))?;
		let mut Hasher = blake3::Hasher::new();
		if Offset > 0 {
			let mut Head = (&mut File).take(Offset);
			let mut Buf = vec![0u8; BLOCK];
			loop {
				let N = Head.read(&mut Buf)?;
				if N == 0 {
					break;
				}
				Hasher.update(&Buf[..N]);
			}
		}
		loop {
			let mut Buf = vec![0u8; BLOCK];
			let N = read_full(&mut File, &mut Buf)?;
			if N == 0 {
				break;
			}
			Buf.truncate(N);
			Hasher.update(&Buf);
			if Tx.blocking_send(Buf).is_err() {
				break;
			}
		}
		Ok(Hasher.finalize().to_hex().to_string())
	});
	while let Some(Buf) = Rx.recv().await {
		Stream.write_all(&Buf).await?;
		done.fetch_add(Buf.len() as u64, Ordering::Relaxed);
	}
	let Hash = Reader.await??;
	Stream.finish()?;
	Ok(Hash)

}

fn read_full(File: &mut std::fs::File, Buf: &mut [u8]) -> std::io::Result<usize> {

	use std::io::Read as _;
	let mut N = 0;
	while N < Buf.len() {
		match File.read(&mut Buf[N..])? {
			0 => break,
			K => N += K,
		}
	}
	Ok(N)

}

fn progress_ticker(Inner: Arc<Inner>, Tid: u64, done: Arc<AtomicU64>, Total: u64) -> Arc<AtomicBool> {

	let Stop = Arc::new(AtomicBool::new(false));
	let S = Stop.clone();
	tokio::spawn(async move {
		let mut Last = u64::MAX;
		while !S.load(Ordering::Relaxed) {
			let D = done.load(Ordering::Relaxed);
			if D != Last {
				Inner.listener.progress(Tid, D, Total);
				Last = D;
			}
			tokio::time::sleep(Duration::from_millis(100)).await;
		}
	});
	Stop

}

fn result_of(Inner: &Inner, Tid: u64, R: anyhow::Result<Vec<String>>) -> TransferResult {

	let Cancelled = Inner.was_cancelled(Tid);
	match R {
		Ok(Paths) => TransferResult { ok: true, cancelled: false, error: None, paths: Paths },
		Err(E) => {
			log::warn!("nearby: transfer {Tid}: {E:#}");
			TransferResult { ok: false, cancelled: Cancelled, error: (!Cancelled).then(|| format!("{E:#}")), paths: Vec::new() }
		}
	}

}

pub async fn incoming(Inner: Arc<Inner>, incoming: quinn::Incoming, BeforeHello: tokio::sync::OwnedSemaphorePermit) -> anyhow::Result<()> {

	let Conn = incoming.await?;
	let Fp = crate::tls::peer_fingerprint(&Conn).ok_or_else(|| anyhow!("no certificate"))?;
	let (mut CtlSend, mut CtlRecv) = tokio::time::timeout(Duration::from_secs(10), Conn.accept_bi()).await??;
	let Max = if Inner.trusts(&Fp) { proto::MAX_FRAME } else { proto::MAX_STRANGER_HELLO };
	let mut Hello: Hello = tokio::time::timeout(Duration::from_secs(30), proto::read_frame_within(&mut CtlRecv, Max)).await??;
	Hello.name = proto::device_name(&Hello.name);
	drop(BeforeHello);
	if Hello.proto != proto::PROTOCOL || Hello.id != crate::identity::id_of(&Fp) {
		Conn.close(1u32.into(), b"bad hello");
		bail!("a peer sent a hello that does not match its certificate");
	}
	match std::mem::replace(&mut Hello.purpose, Purpose::Speed) {
		Purpose::Send { items: Items } => {
			let Tid = Inner.next_id();
			Inner.track(Tid, Conn.clone());
			let R = receive(&Inner, Tid, &Conn, &mut CtlSend, &mut CtlRecv, &Hello, &Fp, Items).await;
			let declined = matches!(&R, Err(e) if e.downcast_ref::<Declined>().is_some());
			let Result = (!declined).then(|| result_of(&Inner, Tid, R));
			Inner.forget_transfer(Tid);
			if let Some(Result) = Result {
				Inner.listener.finished(Tid, Result);
			}
			Ok(())
		}
		Purpose::Pair => pair(&Inner, &Conn, &mut CtlSend, &mut CtlRecv, &Hello.id, &Hello.name, &Fp, false).await,
		Purpose::Speed => speed_serve(&Inner, &Conn, &mut CtlSend, &mut CtlRecv, &Hello.id, &Fp).await,
	}

}

fn top_names(Items: &[Item]) -> Vec<String> {

	let mut Seen = std::collections::HashSet::new();
	Items.iter().map(|I| I.path.split('/').next().unwrap_or_default()).filter(|Top| Seen.insert(*Top)).map(String::from).collect()

}

#[derive(Debug)]
struct Declined;
impl std::fmt::Display for Declined {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str("declined")
	}
}
impl std::error::Error for Declined {}

#[allow(clippy::too_many_arguments)]
async fn receive(
	Inner: &Arc<Inner>,
	Tid: u64,
	Conn: &quinn::Connection,
	CtlSend: &mut quinn::SendStream,
	CtlRecv: &mut quinn::RecvStream,
	Hello: &Hello,
	Fp: &str,
	Items: Vec<Item>,
) -> anyhow::Result<Vec<String>> {

	let Decline = |Reason: &str| Answer { accept: false, reason: Some(Reason.to_string()), resume: Vec::new() };
	if Items.iter().any(|I| proto::safe_parts(&I.path).is_none()) {
		proto::write_frame(CtlSend, &Decline("a file name is not allowed")).await?;
		return Err(Declined.into());
	}
	let Some(Total) = Items.iter().try_fold(0u64, |A, I| A.checked_add(I.size)) else {
		proto::write_frame(CtlSend, &Decline("the sizes do not add up")).await?;
		return Err(Declined.into());
	};
	let Trusted = Inner.trusts(Fp);
	if Inner.visibility() == Visibility::Trusted && !Trusted {
		proto::write_frame(CtlSend, &Decline("the device only takes files from its trusted devices")).await?;
		return Err(Declined.into());
	}
	let Names = top_names(&Items);
	let Dest = if Trusted && Inner.cfg.auto_accept_trusted {
		let offer = Offer {
			id: 0,
			transfer: Tid,
			from_id: Hello.id.clone(),
			from_name: Hello.name.clone(),
			from_os: Hello.os.clone(),
			trusted: Trusted,
			names: Names,
			file_count: Items.iter().filter(|I| I.is_file()).count() as u64,
			total_bytes: Total,
		};
		Inner.listener.receiving(offer);
		Some(PathBuf::from(&Inner.cfg.inbox))
	} else {
		let offer = Offer {
			id: Inner.next_id(),
			transfer: Tid,
			from_id: Hello.id.clone(),
			from_name: Hello.name.clone(),
			from_os: Hello.os.clone(),
			trusted: Trusted,
			names: Names,
			file_count: Items.iter().filter(|I| I.is_file()).count() as u64,
			total_bytes: Total,
		};
		if !Inner.begin_asking(&Hello.id) {
			proto::write_frame(CtlSend, &Decline("the device is busy with other offers")).await?;
			return Err(Declined.into());
		}
		let Rx = Inner.ask(offer);
		let answer = tokio::time::timeout(DECISION, Rx).await.ok().and_then(|R| R.ok()).flatten();
		Inner.end_asking(&Hello.id);
		answer
	};
	let Some(Dest) = Dest else {
		proto::write_frame(CtlSend, &Decline("declined")).await?;
		return Err(Declined.into());
	};
	tokio::fs::create_dir_all(&Dest).await.with_context(|| format!("cannot make {}", Dest.display()))?;
	let targets = targets(&Dest, &Items);
	let Stages: Vec<PathBuf> = targets.iter().map(|T| staging(&Dest, T)).collect();
	for T in &targets {
		let Top = staging(&Dest, &top_of(&Dest, T));
		anyhow::ensure!(!std::fs::symlink_metadata(&Top).is_ok_and(|M| M.is_symlink()), "{} is a link", Top.display());
	}
	let Resume: Vec<u64> = Items
		.iter()
		.zip(&Stages)
		.map(|(I, S)| if !I.is_file() { 0 } else { std::fs::metadata(S).map(|M| M.len()).ok().filter(|&L| L <= I.size).unwrap_or(0) })
		.collect();
	proto::write_frame(CtlSend, &Answer { accept: true, reason: None, resume: Resume.clone() }).await?;
	let Started = std::time::Instant::now();

	let done = Arc::new(AtomicU64::new(Resume.iter().sum()));
	let Ticker = progress_ticker(Inner.clone(), Tid, done.clone(), Total);
	let Files = Items.iter().filter(|I| I.is_file()).count();
	let Stages = Arc::new(Stages);
	let Sizes: Arc<Vec<u64>> = Arc::new(Items.iter().map(|I| I.size).collect());
	let Resume = Arc::new(Resume);
	let IsFile: Arc<Vec<bool>> = Arc::new(Items.iter().map(|I| I.is_file()).collect());
	let Room = Arc::new(tokio::sync::Semaphore::new(16usize));
	let mut Tasks = Vec::new();
	for _ in 0..Files {
		let place = Room.clone().acquire_owned().await?;
		let mut Stream = Conn.accept_uni().await?;
		let IsFile = IsFile.clone();
		let (Stages, Sizes, Resume, done) = (Stages.clone(), Sizes.clone(), Resume.clone(), done.clone());
		Tasks.push(tokio::spawn(async move {
			let _place = place;
			let Header: FileHeader = proto::read_frame(&mut Stream).await?;
			let Index = Header.index as usize;
			anyhow::ensure!(IsFile.get(Index) == Some(&true), "item {Index} is no file");
			let Stage = Stages.get(Index).ok_or_else(|| anyhow!("no item {Index}"))?;
			anyhow::ensure!(Header.offset <= Resume[Index] && Header.offset <= Sizes[Index], "offset past what was asked for");
			if let Some(Dir) = Stage.parent() {
				tokio::fs::create_dir_all(Dir).await?;
			}
			let Offset = Header.offset;
			let (Tx, mut Rx) = tokio::sync::mpsc::channel::<Vec<u8>>(1024);
			let path = Stage.clone();
			let Writer = tokio::task::spawn_blocking(move || -> anyhow::Result<String> {
				use std::io::{Read as _, Seek as _, Write as _};
				let mut File = std::fs::OpenOptions::new().create(true).read(true).write(true).truncate(false).open(&path)?;
				File.set_len(Offset)?;
				let mut Hasher = blake3::Hasher::new();
				if Offset > 0 {
					let mut Head = (&mut File).take(Offset);
					let mut Buf = vec![0u8; BLOCK];
					loop {
						let N = Head.read(&mut Buf)?;
						if N == 0 {
							break;
						}
						Hasher.update(&Buf[..N]);
					}
				}
				File.seek(std::io::SeekFrom::Start(Offset))?;
				let mut Out = std::io::BufWriter::with_capacity(BLOCK, File);
				while let Some(Piece) = Rx.blocking_recv() {
					Hasher.update(&Piece);
					Out.write_all(&Piece)?;
				}
				Out.flush()?;
				Ok(Hasher.finalize().to_hex().to_string())
			});
			let mut Written = Offset;
			while let Some(Chunk) = Stream.read_chunk(CHUNK, true).await? {
				Written += Chunk.bytes.len() as u64;
				anyhow::ensure!(Written <= Sizes[Index], "more bytes than offered");
				let N = Chunk.bytes.len() as u64;
				if Tx.send(Chunk.bytes.to_vec()).await.is_err() {
					break;
				}
				done.fetch_add(N, Ordering::Relaxed);
			}
			drop(Tx);
			let Hash = Writer.await??;
			anyhow::Ok((Index, Hash))
		}));
	}
	let mut GotHashes = std::collections::HashMap::new();
	for T in Tasks {
		let (Index, Hash) = T.await??;
		anyhow::ensure!(GotHashes.insert(Index, Hash).is_none(), "duplicate file index {Index}");
	}
	Ticker.store(true, Ordering::Relaxed);
	let Done { hashes: Hashes } = proto::read_frame(CtlRecv).await?;
	anyhow::ensure!(Hashes.len() == Items.len(), "hash count mismatch");
	let mut Failure = None;
	for (Index, item) in Items.iter().enumerate() {
		let Stage = &Stages[Index];
		if item.dir {
			tokio::fs::create_dir_all(Stage).await?;
			continue;
		}
		if !item.is_file() {
			continue;
		}
		let Want = &Hashes[Index];
		let Some(Got) = GotHashes.get(&Index) else {
			Failure = Some(format!("{} missing", item.path));
			continue;
		};
		if Got != Want {
			let _ = tokio::fs::remove_file(Stage).await;
			Failure = Some(format!("{} arrived damaged", item.path));
			continue;
		}
		keep_attributes(Stage, item);
	}
	let mut Tops: Vec<String> = Vec::new();
	if Failure.is_none() {
		let Links: std::collections::HashSet<String> = Items.iter().filter(|I| I.link.is_some()).map(|I| folded(&I.path)).collect();
		for (Index, item) in Items.iter().enumerate() {
			if let Some(To) = &item.link {
				if !kept_its_name(&targets[Index], &item.path) {
					log::warn!("nearby: the link {} has the name of another item; left out", item.path);
					continue;
				}
				make_link(&Stages[Index], To, &item.path, &Links);
			}
		}
		let mut Seen = std::collections::HashSet::new();
		for Target in targets.iter() {
			let Top = top_of(&Dest, Target);
			if !Seen.insert(Top.clone()) {
				continue;
			}
			let Stage = staging(&Dest, &Top);
			if std::fs::symlink_metadata(&Stage).is_err() {
				continue;
			}
			let Name = Top.file_name().map(|N| N.to_string_lossy().to_string()).unwrap_or_default();
			let To = Dest.join(free_name(&Dest, &Name));
			if let Err(E) = rename_retrying(&Stage, &To).await {
				Failure = Some(format!("cannot name {}: {E}", To.display()));
				break;
			}
			Tops.push(To.to_string_lossy().to_string());
		}
	}
	let Outcome = Outcome { ok: Failure.is_none(), error: Failure.clone() };
	proto::write_frame(CtlSend, &Outcome).await?;
	let Moved = Total.saturating_sub(Resume.iter().sum());
	if Failure.is_none() && Moved >= SPEED_FROM_TRANSFER_MIN {
		Inner.note_speed(&Hello.id, rate(Moved, Started.elapsed().as_micros() as u64), EstimateSource::Transfer, rtt_ms(Conn));
	}
	let _ = CtlSend.finish();
	let _ = tokio::time::timeout(Duration::from_secs(2), Conn.closed()).await;
	Inner.listener.progress(Tid, Total, Total);
	if let Some(F) = Failure {
		bail!(F);
	}
	Ok(Tops)

}

pub fn targets(Dest: &Path, Items: &[Item]) -> Vec<PathBuf> {

	let mut Renamed: std::collections::HashMap<String, String> = std::collections::HashMap::new();
	let mut Taken: std::collections::HashSet<String> = std::collections::HashSet::new();
	Items
		.iter()
		.map(|I| {
			let Parts: Vec<String> = proto::safe_parts(&I.path).unwrap_or_default().into_iter().map(proto::local_name).collect();
			let Top = Parts.first().cloned().unwrap_or_default();
			let TopNew = Renamed.entry(Top.to_lowercase()).or_insert_with(|| free_name(Dest, &Top)).clone();
			let mut P = Dest.join(TopNew);
			for Rest in Parts.iter().skip(1) {
				P.push(Rest);
			}
			if !Taken.insert(P.to_string_lossy().to_lowercase()) {
				let Name = P.file_name().map(|N| N.to_string_lossy().to_string()).unwrap_or_default();
				let Parent = P.parent().map(Path::to_path_buf).unwrap_or_default();
				for N in 2.. {
					let Candidate = Parent.join(numbered(&Name, N));
					if (Parts.len() > 1 || !Candidate.exists()) && Taken.insert(Candidate.to_string_lossy().to_lowercase()) {
						P = Candidate;
						break;
					}
				}
			}
			P
		})
		.collect()

}

fn numbered(Name: &str, N: u32) -> String {

	let (Stem, Ext) = match Name.rfind('.') {
		Some(I) if I > 0 => (&Name[..I], &Name[I..]),
		_ => (Name, ""),
	};
	format!("{Stem} ({N}){Ext}")

}

fn free_name(Dest: &Path, Name: &str) -> String {

	if !Dest.join(Name).exists() {
		return Name.to_string();
	}
	(2..).map(|N| numbered(Name, N)).find(|N| !Dest.join(N).exists()).unwrap_or_else(|| Name.to_string())

}

fn keep_attributes(Target: &Path, item: &Item) {

	if let Some(Ms) = item.mtime
		&& let Ok(F) = std::fs::OpenOptions::new().write(true).open(Target)
	{
		let When = std::time::UNIX_EPOCH.checked_add(Duration::from_millis(Ms.max(0) as u64));
		if let Some(Err(E)) = When.map(|W| F.set_modified(W)) {
			log::info!("nearby: cannot set the time of {}: {E}", Target.display());
		}
	}
	#[cfg(unix)]
	if let Some(Mode) = item.mode {
		use std::os::unix::fs::PermissionsExt as _;
		let _ = std::fs::set_permissions(Target, std::fs::Permissions::from_mode(Mode & 0o777));
	}

}

fn folded(path: &str) -> String {

	use unicode_normalization::UnicodeNormalization as _;
	path.nfc().collect::<String>().to_lowercase().nfc().collect()

}

fn kept_its_name(Target: &Path, Rel: &str) -> bool {

	let Sent = Rel.rsplit('/').next().unwrap_or_default();
	Target.file_name().is_some_and(|N| N.to_string_lossy() == proto::local_name(Sent))

}

fn make_link(Target: &Path, To: &str, Rel: &str, Links: &std::collections::HashSet<String>) {

	if !link_stays_inside_of(Rel, To, Links) {
		log::warn!("nearby: the link {Rel} -> {To} points outside what was sent; left out");
		return;
	}
	#[cfg(unix)]
	{
		let Folders = Rel.split('/').count().saturating_sub(1);
		if Target.ancestors().skip(1).take(Folders).any(|D| std::fs::symlink_metadata(D).is_ok_and(|M| M.file_type().is_symlink())) {
			log::warn!("nearby: the link {Rel} would be made through another link; left out");
			return;
		}
		if let Some(Dir) = Target.parent() {
			let _ = std::fs::create_dir_all(Dir);
		}
		if let Err(E) = std::os::unix::fs::symlink(To, Target) {
			log::warn!("nearby: cannot make the link {}: {E}", Target.display());
		}
	}
	#[cfg(not(unix))]
	log::info!("nearby: the link {Rel} -> {To} was left out (links are not made on this platform); target {}", Target.display());

}

#[cfg(test)]
pub fn link_stays_inside(Rel: &str, To: &str) -> bool {
	link_stays_inside_of(Rel, To, &std::collections::HashSet::new())
}

pub fn link_stays_inside_of(Rel: &str, To: &str, Links: &std::collections::HashSet<String>) -> bool {

	if To.is_empty() || To.starts_with('/') || To.contains([':', '\\']) {
		return false;
	}
	let mut At: Vec<&str> = Rel.split('/').collect();
	At.pop();
	if At.is_empty() {
		return false;
	}
	let IsLink = |path: &str| Links.contains(&folded(path));
	if (1..=At.len()).any(|N| IsLink(&At[..N].join("/"))) {
		return false;
	}
	let Parts: Vec<&str> = To.split('/').filter(|P| !P.is_empty() && *P != ".").collect();
	for (I, Part) in Parts.iter().enumerate() {
		match *Part {
			".." => {
				if At.len() <= 1 {
					return false;
				}
				At.pop();
			}
			P => {
				At.push(P);
				if I + 1 < Parts.len() {
					if IsLink(&At.join("/")) {
						return false;
					}
				}
			}
		}
	}
	true

}

fn staging(Dest: &Path, Target: &Path) -> PathBuf {

	let Rel = Target.strip_prefix(Dest).unwrap_or(Target);
	let mut Parts = Rel.components();
	let Some(Top) = Parts.next() else { return part(Target) };
	let mut Name = Top.as_os_str().to_owned();
	Name.push(PART);
	let mut P = Dest.join(Name);
	P.extend(Parts);
	P

}

fn top_of(Dest: &Path, Target: &Path) -> PathBuf {
	match Target.strip_prefix(Dest).ok().and_then(|R| R.components().next()) {
		Some(Top) => Dest.join(Top),
		None => Target.to_path_buf(),
	}
}

async fn rename_retrying(From: &Path, To: &Path) -> std::io::Result<()> {

	let mut Tries = 0;
	loop {
		match tokio::fs::rename(From, To).await {
			Err(E) if Tries < 10 && E.kind() == std::io::ErrorKind::PermissionDenied => {
				Tries += 1;
				tokio::time::sleep(Duration::from_millis(100)).await;
			}
			R => return R,
		}
	}

}

fn part(Target: &Path) -> PathBuf {
	suffixed(Target, PART)
}

fn suffixed(path: &Path, Suffix: &str) -> PathBuf {

	let mut S = path.as_os_str().to_owned();
	S.push(Suffix);
	PathBuf::from(S)

}

const SPEED_TIME: Duration = Duration::from_secs(2);
const SPEED_MAX: u64 = 512 << 20;
const SPEED_WARMUP: Duration = Duration::from_millis(750);
pub(crate) const SPEED_SPACING: Duration = Duration::from_secs(10);
pub(crate) const SPEED_AT_ONCE: usize = 2;

fn rate(Bytes: u64, Micros: u64) -> u64 {
	if Micros == 0 { 0 } else { (u128::from(Bytes) * 1_000_000 / u128::from(Micros)) as u64 }
}

fn rtt_ms(Conn: &quinn::Connection) -> u32 {
	Conn.rtt().as_millis().min(u128::from(u32::MAX)) as u32
}

pub async fn speed_test(Inner: Arc<Inner>, Addrs: Vec<SocketAddr>, PeerId: String) -> SpeedResult {

	if !Inner.begin_measuring(&PeerId) {
		return SpeedResult { error: Some("a speed test with the device is running".into()), ..Default::default() };
	}
	let R = speed_client(&Inner, &Addrs, &PeerId).await;
	Inner.end_measuring(&PeerId);
	match R {
		Ok((Up, Down, Rtt, Id)) => {
			Inner.note_speed(&Id, Up.min(Down), EstimateSource::Measured, Rtt);
			SpeedResult { ok: true, up_bps: Up, down_bps: Down, rtt_ms: Rtt, error: None }
		}
		Err(E) => {
			log::info!("nearby: speed test with {PeerId}: {E:#}");
			SpeedResult { ok: false, error: Some(format!("{E:#}")), ..Default::default() }
		}
	}

}

async fn speed_client(Inner: &Arc<Inner>, Addrs: &[SocketAddr], PeerId: &str) -> anyhow::Result<(u64, u64, u32, String)> {

	let Conn = connect(Inner, Addrs, PeerId).await?;
	let Fp = crate::tls::peer_fingerprint(&Conn).ok_or_else(|| anyhow!("the device showed no certificate"))?;
	let Id = crate::identity::id_of(&Fp);
	anyhow::ensure!(PeerId.is_empty() || Id == PeerId, "another device answered at that address");
	let (mut Send, mut Recv) = Conn.open_bi().await?;
	let Hello = Hello { proto: proto::PROTOCOL, id: Inner.me.id.clone(), name: Inner.cfg.name.clone(), os: Inner.cfg.os.clone(), purpose: Purpose::Speed };
	proto::write_frame(&mut Send, &Hello).await?;
	let answer: Answer = tokio::time::timeout(CONNECT, proto::read_frame(&mut Recv)).await.map_err(|_| anyhow!("no answer from the device"))??;
	if !answer.accept {
		bail!("{}", answer.reason.unwrap_or_else(|| "the device declined".into()));
	}
	let Rtt = rtt_ms(&Conn);
	blast(Conn.open_uni().await?).await;
	let Report: SpeedReport = tokio::time::timeout(SPEED_TIME * 3, proto::read_frame(&mut Recv)).await.map_err(|_| anyhow!("the device did not report"))??;
	let Stream = tokio::time::timeout(SPEED_TIME * 2, Conn.accept_uni()).await.map_err(|_| anyhow!("the device sent nothing"))??;
	let (Bytes, Micros) = measure(Stream).await?;
	let _ = Send.finish();
	Conn.close(0u32.into(), b"done");
	Ok((rate(Report.bytes, Report.micros), rate(Bytes, Micros), Rtt, Id))

}

async fn speed_serve(Inner: &Arc<Inner>, Conn: &quinn::Connection, Send: &mut quinn::SendStream, Recv: &mut quinn::RecvStream, PeerId: &str, Fp: &str) -> anyhow::Result<()> {

	let _ = Recv;
	let Reason = if Inner.visibility() == Visibility::Trusted && !Inner.trusts(Fp) {
		Some("the device only takes files from its trusted devices")
	} else if !Inner.begin_speed_test(PeerId) {
		Some("the device is busy with another speed test")
	} else {
		None
	};
	if let Some(Reason) = Reason {
		proto::write_frame(Send, &Answer { accept: false, reason: Some(Reason.to_string()), resume: Vec::new() }).await?;
		let _ = Send.finish();
		let _ = tokio::time::timeout(Duration::from_secs(2), Conn.closed()).await;
		return Ok(());
	}
	let R = async {
		proto::write_frame(Send, &Answer { accept: true, reason: None, resume: Vec::new() }).await?;
		Inner.note_rtt(PeerId, rtt_ms(Conn));
		let Stream = tokio::time::timeout(SPEED_TIME * 2, Conn.accept_uni()).await.map_err(|_| anyhow!("nothing came"))??;
		let (Bytes, Micros) = measure(Stream).await?;
		proto::write_frame(Send, &SpeedReport { bytes: Bytes, micros: Micros }).await?;
		blast(Conn.open_uni().await?).await;
		let _ = tokio::time::timeout(SPEED_TIME * 3, Conn.closed()).await;
		anyhow::Ok(())
	}
	.await;
	Inner.end_speed_test(PeerId);
	R

}

async fn blast(mut S: quinn::SendStream) {

	let mut Buf = vec![0u8; 64 << 10];
	let mut X: u64 = 0x9E37_79B9_7F4A_7C15;
	for B in Buf.chunks_mut(8) {
		X ^= X << 13;
		X ^= X >> 7;
		X ^= X << 17;
		B.copy_from_slice(&X.to_le_bytes()[..B.len()]);
	}
	let Start = std::time::Instant::now();
	let mut Sent = 0u64;
	while Sent < SPEED_MAX && Start.elapsed() < SPEED_WARMUP + SPEED_TIME + Duration::from_millis(500) {
		if S.write_all(&Buf).await.is_err() {
			return;
		}
		Sent += Buf.len() as u64;
	}
	let _ = S.finish();

}

async fn measure(mut S: quinn::RecvStream) -> anyhow::Result<(u64, u64)> {

	let Begun = std::time::Instant::now();
	let mut First: Option<std::time::Instant> = None;
	let mut Warm: Option<(std::time::Instant, u64)> = None;
	let mut Total = 0u64;
	loop {
		let Until = match First {
			Some(F) => F + SPEED_WARMUP + SPEED_TIME,
			None => Begun + SPEED_TIME * 2,
		};
		match tokio::time::timeout(Until.saturating_duration_since(std::time::Instant::now()), S.read_chunk(1 << 20, false)).await {
			Ok(Ok(Some(C))) => {
				let Now = std::time::Instant::now();
				let F = *First.get_or_insert(Now);
				Total += C.bytes.len() as u64;
				if Warm.is_none() && Now.duration_since(F) >= SPEED_WARMUP {
					Warm = Some((Now, Total));
				}
			}
			Ok(Ok(None)) => break,
			Ok(Err(E)) => return Err(E.into()),
			Err(_) => {
				let _ = S.stop(0u32.into());
				break;
			}
		}
	}
	let End = std::time::Instant::now();
	let Some(F) = First else { bail!("nothing arrived") };
	Ok(match Warm {
		Some((T, B)) if Total > B && End > T => (Total - B, End.duration_since(T).as_micros() as u64),
		_ => (Total, End.duration_since(F).as_micros().max(1) as u64),
	})

}

pub async fn pair_with(Inner: Arc<Inner>, Addrs: Vec<SocketAddr>, PeerId: String, PeerName: String) {

	let R = async {
		let Conn = connect(&Inner, &Addrs, &PeerId).await?;
		let Fp = crate::tls::peer_fingerprint(&Conn).ok_or_else(|| anyhow!("no certificate"))?;
		anyhow::ensure!(crate::identity::id_of(&Fp) == PeerId, "another device answered at that address");
		let (mut Send, mut Recv) = Conn.open_bi().await?;
		let Hello = Hello { proto: proto::PROTOCOL, id: Inner.me.id.clone(), name: Inner.cfg.name.clone(), os: Inner.cfg.os.clone(), purpose: Purpose::Pair };
		proto::write_frame(&mut Send, &Hello).await?;
		pair(&Inner, &Conn, &mut Send, &mut Recv, &PeerId, &PeerName, &Fp, true).await
	}
	.await;
	if let Err(E) = R {
		log::warn!("nearby: pairing with {PeerId}: {E:#}");
		Inner.listener.paired(PeerId, false);
	}

}

#[allow(clippy::too_many_arguments)]
async fn pair(
	Inner: &Arc<Inner>,
	Conn: &quinn::Connection,
	Send: &mut quinn::SendStream,
	Recv: &mut quinn::RecvStream,
	PeerId: &str,
	PeerName: &str,
	Fp: &str,
	Outgoing: bool,
) -> anyhow::Result<()> {

	if Inner.visibility() == Visibility::Off {
		Conn.close(2u32.into(), b"not visible");
		bail!("not visible");
	}
	let Code = crate::tls::pairing_code(Conn).ok_or_else(|| anyhow!("no pairing code"))?;
	let Some((Ticket, Rx)) = Inner.ask_pairing(PeerId, Outgoing) else {
		log::info!("nearby: pairing with {PeerId} is not asked: it started both ways at once, or too many are waiting");
		Conn.close(3u32.into(), b"pairing crossed");
		return Ok(());
	};
	Inner.listener.pairing_code(PeerId.to_string(), Code);
	let Mine = match tokio::time::timeout(DECISION, Rx).await {
		Ok(Ok(Yes)) => Yes,
		Ok(Err(_)) => {
			log::info!("nearby: pairing with {PeerId} gave way to another one");
			Conn.close(3u32.into(), b"pairing crossed");
			return Ok(());
		}
		Err(_) => {
			Inner.end_pairing(PeerId, Ticket);
			false
		}
	};
	proto::write_frame(Send, &PairConfirm { ok: Mine }).await?;
	let Theirs: PairConfirm = tokio::time::timeout(DECISION, proto::read_frame(Recv)).await.map_err(|_| anyhow!("no answer"))??;
	let _ = Send.finish();
	let IsOk = Mine && Theirs.ok;
	if IsOk {
		Inner.trust_device(PeerId, PeerName, Fp);
	}
	let _ = tokio::time::timeout(Duration::from_secs(2), Conn.closed()).await;
	Inner.listener.paired(PeerId.to_string(), IsOk);
	Ok(())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn taken_names_get_a_number_and_folders_keep_their_inside() {

		let Dir = tempfile::tempdir().unwrap();
		std::fs::write(Dir.path().join("a.txt"), b"x").unwrap();
		std::fs::create_dir(Dir.path().join("pics")).unwrap();
		let Items = vec![
			Item { path: "a.txt".into(), size: 1, ..Default::default() },
			Item { path: "pics/1.jpg".into(), size: 1, ..Default::default() },
			Item { path: "pics/sub/2.jpg".into(), size: 1, ..Default::default() },
			Item { path: "new.bin".into(), size: 1, ..Default::default() },
		];
		let T = targets(Dir.path(), &Items);
		assert_eq!(T[0], Dir.path().join("a (2).txt"));
		assert_eq!(T[1], Dir.path().join("pics (2)").join("1.jpg"));
		assert_eq!(T[2], Dir.path().join("pics (2)").join("sub").join("2.jpg"));
		assert_eq!(T[3], Dir.path().join("new.bin"));

	}

	#[test]
	fn paths_that_differ_only_in_case_do_not_land_on_one_file() {

		let Dir = tempfile::tempdir().unwrap();
		let Items = vec![
			Item { path: "Docs/Report.txt".into(), size: 1, ..Default::default() },
			Item { path: "Docs/report.txt".into(), size: 1, ..Default::default() },
			Item { path: "docs/other.txt".into(), size: 1, ..Default::default() },
		];
		let T = targets(Dir.path(), &Items);
		assert_eq!(T[0], Dir.path().join("Docs").join("Report.txt"));
		assert_eq!(T[1], Dir.path().join("Docs").join("report (2).txt"));
		assert_eq!(T[2], Dir.path().join("Docs").join("other.txt"));
		let Top = vec![Item { path: "A.txt".into(), ..Default::default() }, Item { path: "a.txt".into(), ..Default::default() }];
		let T = targets(Dir.path(), &Top);
		assert_eq!(T, vec![Dir.path().join("A.txt"), Dir.path().join("A (2).txt")]);

	}

	#[test]
	fn links_must_stay_inside_what_was_sent() {

		assert!(link_stays_inside("App.app/Contents/Frameworks/Lib", "Versions/Current/Lib"));
		assert!(link_stays_inside("App.app/Contents/x", "../Resources/y"));
		assert!(!link_stays_inside("App.app/x", "../../etc/passwd"));
		assert!(!link_stays_inside("App.app/x", "../Other.app"));
		assert!(!link_stays_inside("lonely-link", "target"));
		assert!(!link_stays_inside("App.app/x", "/etc/passwd"));
		assert!(!link_stays_inside("App.app/x", "C:/Windows"));
		let Accented: std::collections::HashSet<String> = [folded("App/d/caf\u{e9}")].into();
		assert!(!link_stays_inside_of("App/d/x", "cafe\u{301}/../..", &Accented), "the same name written the other way");
		assert!(kept_its_name(Path::new("in/App (2)/d/SUB"), "App/d/SUB") && !kept_its_name(Path::new("in/App/d/SUB (2)"), "App/d/SUB"));
		let Links: std::collections::HashSet<String> = [folded("App.app/a/l")].into();
		assert!(!link_stays_inside_of("App.app/x", "a/l/../../y", &Links), "through the link a/l");
		assert!(!link_stays_inside_of("App.app/x", "a/L/../../y", &Links), "case-variant through the link a/l");
		assert!(link_stays_inside_of("App.app/x", "a/l", &Links), "a link to the link itself is fine");
		assert!(link_stays_inside_of("App.app/x", "a/m/../y", &Links), "another folder on the way is fine");
		let Chain: std::collections::HashSet<String> = ["Top/x/l1", "Top/x/l1/l2"].into_iter().map(folded).collect();
		assert!(link_stays_inside_of("Top/x/l1", "..", &Chain), "the first link itself stays inside");
		assert!(!link_stays_inside_of("Top/x/l1/l2", "../..", &Chain), "made through l1");
		assert!(!link_stays_inside_of("Top/X/L1/l2/l3", "a", &Chain), "case-variant, deeper");

	}
}
