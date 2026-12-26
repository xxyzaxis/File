use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use fw_win::thumbs::Bgra;

const LIMIT: Duration = Duration::from_secs(5);

const GIVE_UP_AFTER: u32 = 3;
const RECYCLE_AFTER: Duration = Duration::from_secs(4 * 60);

pub const MAX_PATH_UNITS: usize = 32_768;
pub const MAX_SIDE: u32 = 2048;
const REQUEST_MAGIC: &[u8; 4] = b"FWT1";
const FRAME_MAGIC: &[u8; 4] = b"FWT2";
const REPLY_MAGIC: &[u8; 4] = b"FWA1";

pub fn handles(path: &Path) -> bool {
	path.extension().and_then(|E| E.to_str()).is_some_and(|E| rustdecoder::container::EXTENSIONS.iter().any(|K| E.eq_ignore_ascii_case(K)))
}

pub fn is_video_file(path: &Path) -> bool {

	if !handles(path) {
		return false;
	}
	let Ext = path.extension().and_then(|E| E.to_str()).unwrap_or_default().to_ascii_lowercase();
	if Ext != "ts" && Ext != "mts" {
		return true;
	}
	use std::io::Read;
	let mut Head = [0u8; 600];
	let Ok(mut F) = std::fs::File::open(path) else { return false };
	let N = F.read(&mut Head).unwrap_or(0);
	crate::look::viewers::video::is_transport_stream(&Head[..N])

}

fn bad(Msg: &str) -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, Msg.to_string())
}

fn read_u32(R: &mut impl Read) -> io::Result<u32> {

	let mut B = [0u8; 4];
	R.read_exact(&mut B)?;
	Ok(u32::from_le_bytes(B))

}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
	pub path: PathBuf,
	pub size: u32,
	pub place: Option<f32>,
}

pub fn write_request(W: &mut impl Write, path: &Path, Size: u32, Place: Option<f32>) -> io::Result<()> {

	use std::os::windows::ffi::OsStrExt;
	let Wide: Vec<u16> = path.as_os_str().encode_wide().collect();
	if Wide.is_empty() || Wide.len() > MAX_PATH_UNITS {
		return Err(bad("path length"));
	}
	let mut Buf = Vec::with_capacity(12 + Wide.len() * 2);
	Buf.extend_from_slice(if Place.is_some() { FRAME_MAGIC } else { REQUEST_MAGIC });
	Buf.extend_from_slice(&Size.to_le_bytes());
	if let Some(Place) = Place {
		Buf.extend_from_slice(&Place.to_le_bytes());
	}
	Buf.extend_from_slice(&(Wide.len() as u32).to_le_bytes());
	for U in &Wide {
		Buf.extend_from_slice(&U.to_le_bytes());
	}
	W.write_all(&Buf)?;
	W.flush()

}

pub fn read_request(R: &mut impl Read) -> io::Result<Option<Request>> {

	use std::os::windows::ffi::OsStringExt;
	let mut Magic = [0u8; 4];
	let mut Got = 0;
	while Got < 4 {
		match R.read(&mut Magic[Got..])? {
			0 if Got == 0 => return Ok(None),
			0 => return Err(io::ErrorKind::UnexpectedEof.into()),
			N => Got += N,
		}
	}
	if &Magic != REQUEST_MAGIC && &Magic != FRAME_MAGIC {
		return Err(bad("request magic"));
	}
	let Size = read_u32(R)?;
	let Place = if &Magic == FRAME_MAGIC { Some(f32::from_bits(read_u32(R)?)) } else { None };
	if Place.is_some_and(|p| !(0.0..=1.0).contains(&p)) {
		return Err(bad("place"));
	}
	let N = read_u32(R)? as usize;
	if N == 0 || N > MAX_PATH_UNITS {
		return Err(bad("path length"));
	}
	let mut Raw = Vec::new();
	R.take(N as u64 * 2).read_to_end(&mut Raw)?;
	if Raw.len() != N * 2 {
		return Err(io::ErrorKind::UnexpectedEof.into());
	}
	let Wide: Vec<u16> = Raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
	Ok(Some(Request { path: PathBuf::from(std::ffi::OsString::from_wide(&Wide)), size: Size, place: Place }))

}

pub fn write_reply(W: &mut impl Write, Pic: Option<&Bgra>) -> io::Result<()> {

	let mut Buf = Vec::with_capacity(5 + Pic.map_or(0, |p| 8 + p.data.len()));
	Buf.extend_from_slice(REPLY_MAGIC);
	match Pic {
		None => Buf.push(1),
		Some(p) => {
			if p.width == 0 || p.height == 0 || p.width > MAX_SIDE || p.height > MAX_SIDE || p.data.len() != p.width as usize * p.height as usize * 4 {
				return Err(bad("picture"));
			}
			Buf.push(0);
			Buf.extend_from_slice(&p.width.to_le_bytes());
			Buf.extend_from_slice(&p.height.to_le_bytes());
			Buf.extend_from_slice(&p.data);
		}
	}
	W.write_all(&Buf)?;
	W.flush()

}

pub fn read_reply(R: &mut impl Read) -> io::Result<Option<Bgra>> {

	let mut Magic = [0u8; 4];
	R.read_exact(&mut Magic)?;
	if &Magic != REPLY_MAGIC {
		return Err(bad("answer magic"));
	}
	let mut Status = [0u8; 1];
	R.read_exact(&mut Status)?;
	match Status[0] {
		1 => Ok(None),
		0 => {
			let (Width, Height) = (read_u32(R)?, read_u32(R)?);
			if Width == 0 || Height == 0 || Width > MAX_SIDE || Height > MAX_SIDE {
				return Err(bad("picture size"));
			}
			let Want = Width as usize * Height as usize * 4;
			let mut Data = Vec::new();
			R.take(Want as u64).read_to_end(&mut Data)?;
			if Data.len() != Want {
				return Err(io::ErrorKind::UnexpectedEof.into());
			}
			Ok(Some(Bgra { width: Width, height: Height, data: Data }))
		}
		_ => Err(bad("answer status")),
	}

}

struct Conn {
	tx: Box<dyn Write + Send>,
	rx: Receiver<io::Result<Option<Bgra>>>,
	kill: Box<dyn FnMut() + Send>,
	last_used: Instant,
}

impl Conn {
	fn end(mut self) {
		(self.kill)();
	}
}

type Spawner = dyn Fn() -> io::Result<Conn> + Send + Sync;

struct Pool {
	what: &'static str,
	takes: fn(&Path) -> bool,
	spawn: Box<Spawner>,
	free: Mutex<Vec<Option<Conn>>>,
	turn: Condvar,
	failures: AtomicU32,
	limit: Duration,
	recycle_after: Duration,
	bad_files: Mutex<HashSet<PathBuf>>,
}

impl Pool {
	fn new(Spawn: Box<Spawner>, Permits: usize, Limit: Duration, RecycleAfter: Duration) -> Pool {
		Pool {
			what: "video",
			takes: is_for_video,
			spawn: Spawn,
			free: Mutex::new((0..Permits).map(|_| None).collect()),
			turn: Condvar::new(),
			failures: AtomicU32::new(0),
			limit: Limit,
			recycle_after: RecycleAfter,
			bad_files: Mutex::new(HashSet::new()),
		}
	}

	fn off(&self) -> bool {
		self.failures.load(Ordering::Relaxed) >= GIVE_UP_AFTER
	}

	fn take(&self) -> Option<Option<Conn>> {

		let List = self.free.lock().unwrap_or_else(|E| E.into_inner());
		let (mut List, T) = self.turn.wait_timeout_while(List, self.limit, |L| L.is_empty()).unwrap_or_else(|E| E.into_inner());
		if T.timed_out() && List.is_empty() {
			return None;
		}
		List.pop()

	}

	fn give_back(&self, c: Option<Conn>) {

		self.free.lock().unwrap_or_else(|E| E.into_inner()).push(c);
		self.turn.notify_one();

	}

	fn fail(&self, path: &Path, Why: &str, FileAtFault: bool) {

		let N = self.failures.fetch_add(1, Ordering::Relaxed) + 1;
		log::warn!("{} thumbnail helper: {Why} on {} ({N} in a row)", self.what, path.display());
		if N == GIVE_UP_AFTER {
			log::warn!("{} thumbnail helper: {GIVE_UP_AFTER} failures in a row, it is off until the next start", self.what);
		}
		if FileAtFault {
			let mut Bad = self.bad_files.lock().unwrap_or_else(|E| E.into_inner());
			if Bad.len() < 256usize {
				Bad.insert(path.to_path_buf());
			}
		}

	}

	fn make(&self, path: &Path, Size: u32) -> Option<Bgra> {
		self.ask(path, Size, None)
	}

	fn ask(&self, path: &Path, Size: u32, Place: Option<f32>) -> Option<Bgra> {

		if !(self.takes)(path) || self.off() || self.bad_files.lock().unwrap_or_else(|E| E.into_inner()).contains(path) {
			return None;
		}
		let mut Conn = match self.take()? {
			Some(c) if c.last_used.elapsed() < self.recycle_after => Some(c),
			Some(c) => {
				c.end();
				None
			}
			None => None,
		};
		if Conn.is_none() {
			match (self.spawn)() {
				Ok(c) => Conn = Some(c),
				Err(E) => {
					self.fail(path, &format!("could not be started ({E})"), false);
					self.give_back(None);
					return None;
				}
			}
		}
		let mut c = Conn?;
		if let Err(E) = write_request(&mut c.tx, path, Size.max(16), Place) {
			c.end();
			self.fail(path, &format!("could not be written to ({E})"), false);
			self.give_back(None);
			return None;
		}
		match c.rx.recv_timeout(self.limit) {
			Ok(Ok(Answer)) => {
				self.failures.store(0, Ordering::Relaxed);
				c.last_used = Instant::now();
				self.give_back(Some(c));
				Answer
			}
			Ok(Err(E)) => {
				c.end();
				self.fail(path, &format!("died or answered wrongly ({E})"), true);
				self.give_back(None);
				None
			}
			Err(RecvTimeoutError::Timeout) => {
				c.end();
				self.fail(path, &format!("took over {:?}", self.limit), true);
				self.give_back(None);
				None
			}
			Err(RecvTimeoutError::Disconnected) => {
				c.end();
				self.fail(path, "ended without an answer", true);
				self.give_back(None);
				None
			}
		}

	}
}

impl Drop for Pool {
	fn drop(&mut self) {
		for c in self.free.get_mut().unwrap_or_else(|E| E.into_inner()).drain(..).flatten() {
			c.end();
		}
	}
}

static HELPER_EXE: OnceLock<PathBuf> = OnceLock::new();

pub fn set_helper_exe(path: PathBuf) {
	let _ = HELPER_EXE.set(path);
}

fn spawn_helper() -> io::Result<Conn> {

	use std::os::windows::process::CommandExt;
	use std::process::{Command, Stdio};

	let Exe = match HELPER_EXE.get() {
		Some(p) => p.clone(),
		None => std::env::current_exe()?,
	};
	let mut Child = Command::new(Exe)
		.arg(crate::video_thumb_helper::ARG)
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.creation_flags(0x0800_0000u32)
		.spawn()?;
	let (Stdin, Stdout) = match (Child.stdin.take(), Child.stdout.take()) {
		(Some(I), Some(O)) => (I, O),
		_ => {
			let _ = Child.kill();
			let _ = Child.wait();
			return Err(io::Error::other("no pipes"));
		}
	};
	let (Tx, Rx) = std::sync::mpsc::channel();
	std::thread::Builder::new().name("fw-video-thumb-reader".into()).spawn(move || {
		let mut Out = io::BufReader::new(Stdout);
		loop {
			let R = read_reply(&mut Out);
			let Stop = R.is_err();
			if Tx.send(R).is_err() || Stop {
				break;
			}
		}
	})?;
	Ok(Conn {
		tx: Box::new(Stdin),
		rx: Rx,
		kill: Box::new(move || {
			let _ = Child.kill();
			let _ = Child.wait();
		}),
		last_used: Instant::now(),
	})

}

fn pool() -> &'static Pool {

	static P: OnceLock<Pool> = OnceLock::new();
	P.get_or_init(|| Pool::new(Box::new(spawn_helper), helpers(), LIMIT, RECYCLE_AFTER))

}

pub fn frame(path: &Path, Size: u32, Place: f32) -> Option<Bgra> {

	static P: OnceLock<Pool> = OnceLock::new();
	if !is_video_file(path) {
		return None;
	}
	P.get_or_init(|| Pool::new(Box::new(spawn_helper), 1, LIMIT, RECYCLE_AFTER)).ask(path, Size, Some(Place.clamp(0.0, 1.0)))

}

fn helpers() -> usize {
	std::env::var("FOLDWICK_VIDEO_HELPERS").ok().and_then(|V| V.trim().parse::<usize>().ok()).map_or(1usize, |N| N.clamp(1, 4))
}

fn trace(IsOk: bool) {

	static ON: OnceLock<bool> = OnceLock::new();
	if *ON.get_or_init(|| std::env::var_os("FOLDWICK_VIDEO_TRACE").is_some()) {
		eprintln!("vthumb {} at {} ms", if IsOk { "made" } else { "none" }, fw_win::process_age_ms());
	}

}

pub fn register() {

	fw_win::thumbs::set_video_thumbnail(thumbnail);
	fw_win::thumbs::set_outside_shell(shell_picture);

}

fn is_for_video(path: &Path) -> bool {
	handles(path) && !path.is_dir()
}

pub fn is_for_shell(path: &Path) -> bool {
	path.is_dir() || path.extension().is_some_and(|E| E.eq_ignore_ascii_case("pdf"))
}

pub fn shell_picture(path: &Path, Size: u32) -> Option<Bgra> {

	static P: OnceLock<Pool> = OnceLock::new();
	P.get_or_init(|| {
		let mut Pool = Pool::new(Box::new(spawn_helper), 1, LIMIT, RECYCLE_AFTER);
		(Pool.what, Pool.takes) = ("shell", is_for_shell);
		Pool
	})
	.make(path, Size)

}

pub fn thumbnail(path: &Path, Size: u32) -> Option<Bgra> {

	if !is_video_file(path) {
		return None;
	}
	let R = pool().make(path, Size);
	trace(R.is_some());
	R

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_folder_whose_provider_ends_the_helper_keeps_its_icon_and_the_next_is_drawn() {

		let Dir = std::env::temp_dir().join(format!("fw-shell-helper-{}", std::process::id()));
		let (Bad, Good) = (Dir.join("bad"), Dir.join("good.mp4"));
		std::fs::create_dir_all(&Bad).unwrap();
		std::fs::create_dir_all(&Good).unwrap();
		let Started = std::sync::Arc::new(AtomicU32::new(0));
		let N = Started.clone();
		let mut Pool = Pool::new(
			Box::new(move || {
				let (Tx, Rx) = std::sync::mpsc::channel();
				if N.fetch_add(1, Ordering::SeqCst) > 0 {
					Tx.send(Ok(Some(Bgra { width: 1, height: 1, data: vec![0; 4] }))).unwrap();
				}
				Ok(Conn { tx: Box::new(io::sink()), rx: Rx, kill: Box::new(|| ()), last_used: Instant::now() })
			}),
			1,
			Duration::from_secs(2),
			RECYCLE_AFTER,
		);
		assert!(Pool.make(&Good, 64).is_none() && Started.load(Ordering::SeqCst) == 0, "the video helper takes no folder, whatever its name");
		Pool.takes = is_for_shell;
		assert!(Pool.make(&Bad, 64).is_none());
		assert!(Pool.make(&Good, 64).is_some());
		assert!(Pool.make(&Bad, 64).is_none(), "not asked about again");
		assert_eq!(Started.load(Ordering::SeqCst), 2);
		assert!(!is_for_shell(&Dir.join("a.txt")) && is_for_shell(&Dir.join("a.PDF")));
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_typescript_file_is_not_sent_to_the_video_helper() {

		let Dir = std::env::temp_dir().join(format!("fw-ts-guard-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Code = Dir.join("app.ts");
		std::fs::write(&Code, b"export const answer: number = 42;\n").unwrap();
		let Stream = Dir.join("clip.ts");
		let mut Packets = vec![0u8; 188 * 3];
		for K in 0..3 {
			Packets[K * 188] = 0x47;
		}
		std::fs::write(&Stream, &Packets).unwrap();
		assert!(!is_video_file(&Code), "TypeScript source");
		assert!(is_video_file(&Stream), "MPEG transport stream");
		assert!(is_video_file(Path::new(r"C:\nowhere\clip.mp4")), "other containers by their extension only");
		let _ = std::fs::remove_dir_all(&Dir);

	}
	use std::sync::atomic::AtomicUsize;
	use std::sync::mpsc::{channel, Sender};
	use std::sync::Arc;

	fn pic(W: u32, H: u32) -> Bgra {
		Bgra { width: W, height: H, data: (0..W * H * 4).map(|I| I as u8).collect() }
	}

	#[test]
	fn only_the_containers_of_the_engine_are_taken() {

		for Name in ["a.mp4", "A.MOV", "a.mkv", "a.webm", "a.m4v", "a.ts", "a.m2ts", "a.mts", "a.avi", "a.mpg", "a.mpeg", "a.vob", "a.m2v", "a.mxf", "a.3gp"] {
			assert!(handles(Path::new(Name)), "{Name}");
		}
		for Name in ["a.wmv", "a.flv", "a.png", "mp4", "a.mp4.txt", "a.tsx"] {
			assert!(!handles(Path::new(Name)), "{Name}");
		}
		for Ext in rustdecoder::container::EXTENSIONS {
			assert!(handles(Path::new(&format!("a.{Ext}"))), "{Ext}");
		}

	}

	#[test]
	fn a_request_and_an_answer_make_the_round_trip() {

		let mut Buf = Vec::new();
		let p = PathBuf::from("C:\\Videos\\clip \u{1F3AC} 1.mp4");
		write_request(&mut Buf, &p, 256, None).unwrap();
		write_request(&mut Buf, &p, 320, Some(0.25)).unwrap();
		let mut R = &Buf[..];
		assert_eq!(read_request(&mut R).unwrap(), Some(Request { path: p.clone(), size: 256, place: None }));
		assert_eq!(read_request(&mut R).unwrap(), Some(Request { path: p, size: 320, place: Some(0.25) }));
		assert_eq!(read_request(&mut R).unwrap(), None, "a clean end");

		let mut Buf = Vec::new();
		write_reply(&mut Buf, Some(&pic(5, 3))).unwrap();
		write_reply(&mut Buf, None).unwrap();
		let mut R = &Buf[..];
		let Got = read_reply(&mut R).unwrap().unwrap();
		assert_eq!((Got.width, Got.height, Got.data), (5, 3, pic(5, 3).data));
		assert!(read_reply(&mut R).unwrap().is_none());

	}

	#[test]
	fn cut_and_garbage_input_is_an_error() {

		let mut Req = Vec::new();
		for Place in [None, Some(0.5)] {
			Req.clear();
			write_request(&mut Req, Path::new("C:\\a\\b.mp4"), 128, Place).unwrap();
			for N in 1..Req.len() {
				assert!(read_request(&mut &Req[..N]).is_err(), "request cut at {N}");
			}
		}
		for Place in [f32::NAN, -1.0, 2.0] {
			Req.clear();
			write_request(&mut Req, Path::new("C:\\a\\b.mp4"), 128, Some(Place)).unwrap();
			assert!(read_request(&mut &Req[..]).is_err(), "place {Place}");
		}
		let mut Rep = Vec::new();
		write_reply(&mut Rep, Some(&pic(4, 4))).unwrap();
		for N in 0..Rep.len() {
			assert!(read_reply(&mut &Rep[..N]).is_err(), "answer cut at {N}");
		}
		assert!(read_request(&mut &b"XXXX\0\0\0\0\0\0\0\0"[..]).is_err());
		let mut Z = REQUEST_MAGIC.to_vec();
		Z.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]);
		assert!(read_request(&mut &Z[..]).is_err(), "no path");
		let mut Huge = REQUEST_MAGIC.to_vec();
		Huge.extend_from_slice(&256u32.to_le_bytes());
		Huge.extend_from_slice(&u32::MAX.to_le_bytes());
		assert!(read_request(&mut &Huge[..]).is_err(), "path too long");
		assert!(read_reply(&mut &b"FWA1\x07"[..]).is_err());
		let mut Big = REPLY_MAGIC.to_vec();
		Big.push(0);
		Big.extend_from_slice(&u32::MAX.to_le_bytes());
		Big.extend_from_slice(&u32::MAX.to_le_bytes());
		assert!(read_reply(&mut &Big[..]).is_err(), "picture too big");
		let mut Zero = REPLY_MAGIC.to_vec();
		Zero.push(0);
		Zero.extend_from_slice(&[0; 8]);
		assert!(read_reply(&mut &Zero[..]).is_err(), "empty picture");
		let mut X = 0x2545F491u32;
		for _ in 0..500 {
			let Junk: Vec<u8> = (0..64)
				.map(|_| {
					X ^= X << 13;
					X ^= X >> 17;
					X ^= X << 5;
					X as u8
				})
				.collect();
			let _ = read_request(&mut &Junk[..]);
			let _ = read_reply(&mut &Junk[..]);
		}
		assert!(write_reply(&mut Vec::new(), Some(&Bgra { width: 2, height: 2, data: vec![0; 3] })).is_err());
		assert!(write_request(&mut Vec::new(), Path::new(""), 1, None).is_err());

	}

	#[derive(Clone, Copy)]
	enum Does {
		Picture,
		Nothing,
		Die,
		Hang,
	}

	struct Fake {
		does: Arc<Mutex<Does>>,
		answers: Sender<io::Result<Option<Bgra>>>,
	}

	impl Write for Fake {
		fn write(&mut self, B: &[u8]) -> io::Result<usize> {
			Ok(B.len())
		}
		fn flush(&mut self) -> io::Result<()> {

			let D = *self.does.lock().unwrap();
			match D {
				Does::Picture => self.answers.send(Ok(Some(pic(2, 2)))).ok(),
				Does::Nothing => self.answers.send(Ok(None)).ok(),
				Does::Die => self.answers.send(Err(io::ErrorKind::UnexpectedEof.into())).ok(),
				Does::Hang => None,
			};
			Ok(())

		}
	}

	struct Rig {
		pool: Pool,
		does: Arc<Mutex<Does>>,
		spawned: Arc<AtomicUsize>,
		killed: Arc<AtomicUsize>,
		cannot_start: Arc<Mutex<bool>>,
	}

	fn rig(LimitMs: u64, RecycleMs: u64) -> Rig {

		let Does = Arc::new(Mutex::new(Does::Picture));
		let (Spawned, Killed) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
		let CannotStart = Arc::new(Mutex::new(false));
		let (D, s, K, c) = (Does.clone(), Spawned.clone(), Killed.clone(), CannotStart.clone());
		let Spawn = move || {
			if *c.lock().unwrap() {
				return Err(io::Error::other("no such exe"));
			}
			s.fetch_add(1, Ordering::Relaxed);
			let (Tx, Rx) = channel();
			let K = K.clone();
			Ok(Conn {
				tx: Box::new(Fake { does: D.clone(), answers: Tx }),
				rx: Rx,
				kill: Box::new(move || {
					K.fetch_add(1, Ordering::Relaxed);
				}),
				last_used: Instant::now(),
			})
		};
		Rig { pool: Pool::new(Box::new(Spawn), 2, Duration::from_millis(LimitMs), Duration::from_millis(RecycleMs)), does: Does, spawned: Spawned, killed: Killed, cannot_start: CannotStart }

	}

	fn set(R: &Rig, D: Does) {
		*R.does.lock().unwrap() = D;
	}

	#[test]
	fn a_helper_is_started_once_and_kept() {

		let R = rig(500, 60_000);
		for _ in 0..4 {
			assert!(R.pool.make(Path::new("C:\\v\\a.mp4"), 256).is_some());
		}
		assert_eq!(R.spawned.load(Ordering::Relaxed), 1);

	}

	#[test]
	fn no_helper_is_started_for_a_file_that_is_no_video() {

		let R = rig(500, 60_000);
		assert!(R.pool.make(Path::new("C:\\v\\a.png"), 256).is_none());
		assert!(R.pool.make(Path::new("C:\\v\\a.wmv"), 256).is_none());
		assert_eq!(R.spawned.load(Ordering::Relaxed), 0);
		assert!(thumbnail(Path::new("C:\\v\\a.png"), 256).is_none());

	}

	#[test]
	fn nothing_as_the_answer_is_no_failure() {

		let R = rig(500, 60_000);
		set(&R, Does::Nothing);
		for I in 0..10 {
			assert!(R.pool.make(Path::new(&format!("C:\\v\\{I}.mp4")), 256).is_none());
		}
		assert!(!R.pool.off());
		set(&R, Does::Picture);
		assert!(R.pool.make(Path::new("C:\\v\\x.mp4"), 256).is_some(), "still working after ten no's");
		assert_eq!(R.spawned.load(Ordering::Relaxed), 1);

	}

	#[test]
	fn a_dying_helper_costs_that_file_and_the_next_one_starts_afresh() {

		let R = rig(500, 60_000);
		assert!(R.pool.make(Path::new("C:\\v\\a.mp4"), 256).is_some());
		set(&R, Does::Die);
		assert!(R.pool.make(Path::new("C:\\v\\b.mp4"), 256).is_none());
		assert_eq!(R.killed.load(Ordering::Relaxed), 1);
		set(&R, Does::Picture);
		assert!(R.pool.make(Path::new("C:\\v\\c.mp4"), 256).is_some());
		assert_eq!(R.spawned.load(Ordering::Relaxed), 2);
		assert!(R.pool.make(Path::new("C:\\v\\b.mp4"), 256).is_none(), "the file that took a helper down is left to the shell");

	}

	#[test]
	fn three_failures_in_a_row_switch_the_video_path_off_but_a_success_in_between_does_not() {

		let R = rig(500, 60_000);
		set(&R, Does::Die);
		assert!(R.pool.make(Path::new("C:\\v\\1.mp4"), 256).is_none());
		assert!(R.pool.make(Path::new("C:\\v\\2.mp4"), 256).is_none());
		set(&R, Does::Picture);
		assert!(R.pool.make(Path::new("C:\\v\\3.mp4"), 256).is_some());
		set(&R, Does::Die);
		assert!(R.pool.make(Path::new("C:\\v\\4.mp4"), 256).is_none());
		assert!(R.pool.make(Path::new("C:\\v\\5.mp4"), 256).is_none());
		assert!(!R.pool.off(), "the success reset the count");
		assert!(R.pool.make(Path::new("C:\\v\\6.mp4"), 256).is_none());
		assert!(R.pool.off());
		let Spawned = R.spawned.load(Ordering::Relaxed);
		set(&R, Does::Picture);
		assert!(R.pool.make(Path::new("C:\\v\\7.mp4"), 256).is_none(), "off for the run");
		assert_eq!(R.spawned.load(Ordering::Relaxed), Spawned, "and no helper is started for it");

	}

	#[test]
	fn a_hanging_helper_is_killed_at_the_limit() {

		let R = rig(80, 60_000);
		set(&R, Does::Hang);
		let T = Instant::now();
		assert!(R.pool.make(Path::new("C:\\v\\a.mp4"), 256).is_none());
		assert!(T.elapsed() < Duration::from_millis(1500));
		assert_eq!(R.killed.load(Ordering::Relaxed), 1);
		set(&R, Does::Picture);
		assert!(R.pool.make(Path::new("C:\\v\\b.mp4"), 256).is_some());

	}

	#[test]
	fn a_helper_that_cannot_be_started_is_a_failure_too() {

		let R = rig(500, 60_000);
		*R.cannot_start.lock().unwrap() = true;
		for I in 0..3 {
			assert!(R.pool.make(Path::new(&format!("C:\\v\\{I}.mp4")), 256).is_none());
		}
		assert!(R.pool.off());

	}

	#[test]
	fn a_helper_idle_for_long_is_closed_and_replaced() {

		let R = rig(500, 30);
		assert!(R.pool.make(Path::new("C:\\v\\a.mp4"), 256).is_some());
		std::thread::sleep(Duration::from_millis(80));
		assert!(R.pool.make(Path::new("C:\\v\\b.mp4"), 256).is_some());
		assert_eq!(R.spawned.load(Ordering::Relaxed), 2);
		assert_eq!(R.killed.load(Ordering::Relaxed), 1);

	}

	#[test]
	fn two_run_at_once_and_the_others_wait_for_their_turn() {

		let R = Arc::new(rig(2000, 60_000));
		let Hs: Vec<_> = (0..6)
			.map(|I| {
				let R = R.clone();
				std::thread::spawn(move || R.pool.make(Path::new(&format!("C:\\v\\{I}.mp4")), 256).is_some())
			})
			.collect();
		for H in Hs {
			assert!(H.join().unwrap());
		}
		assert!(R.spawned.load(Ordering::Relaxed) <= 2);

	}
}
