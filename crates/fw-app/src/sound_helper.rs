use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fw_player::{AudioSink, Player};

use crate::sound_waves::{Kept, PEAKS};

pub const ARG: &str = "--sound-helper";
pub const READERS: usize = 2;

const LONGEST: usize = 128 * 1024;
const LIMIT: Duration = Duration::from_secs(8);
const IDLE_EXIT: Duration = Duration::from_secs(2 * 60);
const TOLD_EVERY: Duration = Duration::from_millis(33);

fn write_message(W: &mut impl Write, Kind: u8, Body: &[u8]) -> io::Result<()> {

	let mut Out = Vec::with_capacity(5 + Body.len());
	Out.push(Kind);
	Out.extend_from_slice(&(Body.len() as u32).to_le_bytes());
	Out.extend_from_slice(Body);
	W.write_all(&Out)?;
	W.flush()

}

fn read_message(R: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {

	let mut Head = [0u8; 5];
	R.read_exact(&mut Head)?;
	let Len = u32::from_le_bytes([Head[1], Head[2], Head[3], Head[4]]) as usize;
	if Len > LONGEST {
		return Err(io::Error::new(io::ErrorKind::InvalidData, "message length"));
	}
	let mut Body = vec![0u8; Len];
	R.read_exact(&mut Body)?;
	Ok((Head[0], Body))

}

fn number(Body: &[u8]) -> Option<f32> {

	let Bytes: [u8; 4] = Body.get(..4)?.try_into().ok()?;
	Some(f32::from_le_bytes(Bytes)).filter(|V| V.is_finite())

}

fn wave_body(Wave: Option<&Kept>) -> Vec<u8> {

	let Some(W) = Wave else { return Vec::new() };
	let mut Body = W.seconds.to_le_bytes().to_vec();
	Body.extend_from_slice(&W.peaks);
	Body

}

fn wave_of(Body: &[u8]) -> Option<Kept> {

	let Seconds = number(Body)?;
	let Peaks = &Body[4..];
	(Peaks.len() == PEAKS).then(|| Kept { seconds: Seconds, peaks: Peaks.into() })

}

pub fn is_arg(First: Option<&str>) -> bool {
	First == Some(ARG)
}

pub fn run() -> i32 {

	let (Tx, Rx) = channel();
	let Reader = std::thread::Builder::new().name("fw-sound-helper-in".into()).spawn(move || {
		let mut Stdin = BufReader::new(io::stdin());
		while let Ok(Message) = read_message(&mut Stdin) {
			if Tx.send(Message).is_err() {
				return;
			}
		}
		std::process::exit(0);
	});
	if Reader.is_err() {
		return 1;
	}
	let mut Out = io::stdout().lock();
	let mut Player: Option<Player> = None;
	loop {
		let Told = match Rx.recv_timeout(if Player.is_some() { TOLD_EVERY } else { IDLE_EXIT }) {
			Ok((1u8, Body)) => {
				let Wave = asked_path(&Body).and_then(|path| fw_player::wave(&path, PEAKS)).map(|W| Kept::of(&W));
				write_message(&mut Out, 1u8, &wave_body(Wave.as_ref()))
			}
			Ok((2u8, Body)) => {
				drop(Player.take());
				Player = number(&Body).zip(asked_path(Body.get(4..).unwrap_or_default())).and_then(|(Volume, path)| open_player(&path, Volume));
				Ok(())
			}
			Ok((3u8, Body)) => {
				if let (Some(P), Some(Place)) = (Player.as_mut(), number(&Body)) {
					P.seek(f64::from(Place) * P.state().duration);
					P.play();
				}
				Ok(())
			}
			Ok((4u8, _)) => {
				Player = None;
				Ok(())
			}
			Ok(_) => return 1,
			Err(RecvTimeoutError::Timeout) if Player.is_some() => Player.as_ref().map_or(Ok(()), |P| tell_place(&mut Out, P)),
			Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => return 0,
		};
		if Told.is_err() {
			return 1;
		}
	}

}

fn tell_place(Out: &mut impl Write, Player: &Player) -> io::Result<()> {

	let State = Player.state();
	if State.duration <= 0.0 {
		return Ok(());
	}
	write_message(Out, 5u8, &((State.position / State.duration).clamp(0.0, 1.0) as f32).to_le_bytes())

}

fn asked_path(Body: &[u8]) -> Option<PathBuf> {

	let Text = std::str::from_utf8(Body).ok()?;
	let path = PathBuf::from(Text);
	let Fits = path.is_absolute()
		&& fw_player::can_open(&path)
		&& !Text.starts_with(r"\\.\")
		&& !Text.starts_with(r"\\?\GLOBALROOT")
		&& std::fs::metadata(&path).is_ok_and(|M| M.is_file());
	Fits.then_some(path)

}

fn open_player(path: &Path, Volume: f32) -> Option<Player> {

	let Media = fw_player::open(path).ok()?;
	let mut Player = Player::new(Media, output()?);
	Player.set_volume(Volume);
	Player.play();
	Some(Player)

}

fn output() -> Option<Box<dyn AudioSink>> {

	if std::env::var_os("FOLDWICK_MUTE").is_some() {
		return Some(Box::new(fw_player::NullSink::new(48000, 2)));
	}
	fw_player::wasapi_sink().ok()

}

#[derive(Debug, PartialEq)]
pub enum Answer {
	Wave(Kept),
	Nothing,
	NotRead,
}

struct Helper {
	child: Child,
	stdin: std::process::ChildStdin,
	told: Receiver<(u8, Vec<u8>)>,
}

impl Drop for Helper {
	fn drop(&mut self) {

		let _ = self.child.kill();
		let _ = self.child.wait();

	}
}

fn start() -> io::Result<Helper> {

	let mut command = Command::new(std::env::current_exe()?);
	command.arg(ARG).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt;

		command.creation_flags(0x0800_0000u32);
	}
	let mut child = command.spawn()?;
	let (Some(Stdin), Some(Stdout)) = (child.stdin.take(), child.stdout.take()) else {
		let _ = child.kill();
		let _ = child.wait();
		return Err(io::Error::other("no pipes"));
	};
	let (Tx, Told) = channel();
	let Helper = Helper { child, stdin: Stdin, told: Told };
	std::thread::Builder::new().name("fw-sound-helper-out".into()).spawn(move || {
		let mut Stdout = BufReader::new(Stdout);
		while let Ok(Message) = read_message(&mut Stdout) {
			if Tx.send(Message).is_err() {
				return;
			}
		}
	})?;
	Ok(Helper)

}

static AT_REST: Mutex<Vec<Helper>> = Mutex::new(Vec::new());

pub fn wave(path: &Path) -> Answer {

	let Some(Asked) = path.to_str() else { return Answer::Nothing };
	let AtRest = AT_REST.lock().unwrap_or_else(|E| E.into_inner()).pop();
	let Ready = AtRest.and_then(|mut H| matches!(H.child.try_wait(), Ok(None)).then_some(H));
	let mut Helper = match Ready.map_or_else(start, Ok) {
		Ok(H) => H,
		Err(E) => {
			log::warn!("sound helper: could not be started ({E})");
			return Answer::NotRead;
		}
	};
	if write_message(&mut Helper.stdin, 1u8, Asked.as_bytes()).is_err() {
		return Answer::NotRead;
	}
	match Helper.told.recv_timeout(LIMIT) {
		Ok((_, Body)) => {
			AT_REST.lock().unwrap_or_else(|E| E.into_inner()).push(Helper);
			wave_of(&Body).map_or(Answer::Nothing, Answer::Wave)
		}
		Err(RecvTimeoutError::Disconnected) => {
			log::warn!("sound helper: ended on {}", path.display());
			Answer::Nothing
		}
		Err(RecvTimeoutError::Timeout) => {
			log::warn!("sound helper: took over {LIMIT:?} on {}", path.display());
			Answer::NotRead
		}
	}

}

enum Ask {
	Play(PathBuf, f32, Arc<Heard>),
	Seek(f32, Arc<Heard>),
	Stop(Arc<Heard>),
}

#[derive(Default)]
struct Heard {
	place: AtomicU32,
	begun: AtomicBool,
}

pub struct Playing {
	ask: Sender<Ask>,
	heard: Arc<Heard>,
}

impl Playing {
	pub fn place(&self) -> Option<f32> {
		self.heard.begun.load(Ordering::Acquire).then(|| f32::from_bits(self.heard.place.load(Ordering::Relaxed)))
	}

	pub fn seek(&self, Place: f32) {
		let _ = self.ask.send(Ask::Seek(Place, self.heard.clone()));
	}
}

impl Drop for Playing {
	fn drop(&mut self) {
		let _ = self.ask.send(Ask::Stop(self.heard.clone()));
	}
}

pub fn play(path: PathBuf, Volume: f32) -> Option<Playing> {

	static ASK: Mutex<Option<Sender<Ask>>> = Mutex::new(None);
	let mut kept = ASK.lock().unwrap_or_else(|E| E.into_inner());
	if kept.is_none() {
		let (Tx, Rx) = channel();
		std::thread::Builder::new().name("fw-sound-player".into()).spawn(move || pass_on(&Rx)).ok()?;
		*kept = Some(Tx);
	}
	let Ask = kept.as_ref()?.clone();
	let Heard = Arc::new(Heard::default());
	Ask.send(Ask::Play(path, Volume, Heard.clone())).ok()?;
	Some(Playing { ask: Ask, heard: Heard })

}

fn pass_on(Asked: &Receiver<Ask>) {

	let mut Helper: Option<Helper> = None;
	let mut Heard: Option<Arc<Heard>> = None;
	loop {
		let Next = if Heard.is_some() {
			Asked.recv_timeout(TOLD_EVERY / 2)
		} else {
			Asked.recv().map_err(|_| RecvTimeoutError::Disconnected)
		};
		let Sent = match Next {
			Ok(Ask::Play(path, Volume, H)) => {
				Heard = Some(H);
				begin(&mut Helper, &path, Volume)
			}
			Ok(Ask::Seek(_, Of) | Ask::Stop(Of)) if !Heard.as_ref().is_some_and(|H| Arc::ptr_eq(H, &Of)) => true,
			Ok(Ask::Seek(Place, _)) => send(&mut Helper, 3u8, &Place.to_le_bytes()),
			Ok(Ask::Stop(_)) => {
				Heard = None;
				send(&mut Helper, 4u8, &[])
			}
			Err(RecvTimeoutError::Timeout) => true,
			Err(RecvTimeoutError::Disconnected) => return,
		};
		let Alive = Sent && Helper.as_ref().is_some_and(|H| keep_told(H, Heard.as_deref()));
		if !Alive {
			Helper = None;
			Heard = None;
		}
	}

}

fn begin(Helper: &mut Option<Helper>, path: &Path, Volume: f32) -> bool {

	let Some(path) = path.to_str() else { return false };
	let mut Body = Volume.to_le_bytes().to_vec();
	Body.extend_from_slice(path.as_bytes());
	if let Some(H) = Helper {
		while H.told.try_recv().is_ok() {}
		if matches!(H.child.try_wait(), Ok(None)) && send(Helper, 2u8, &Body) {
			return true;
		}
	}
	*Helper = start().map_err(|E| log::warn!("sound helper: could not be started ({E})")).ok();
	send(Helper, 2u8, &Body)

}

fn send(Helper: &mut Option<Helper>, Kind: u8, Body: &[u8]) -> bool {
	Helper.as_mut().is_some_and(|H| write_message(&mut H.stdin, Kind, Body).is_ok())
}

fn keep_told(Helper: &Helper, Heard: Option<&Heard>) -> bool {
	loop {
		match Helper.told.try_recv() {
			Ok((5u8, Body)) => {
				if let (Some(Heard), Some(Place)) = (Heard, number(&Body)) {
					Heard.place.store(Place.to_bits(), Ordering::Relaxed);
					Heard.begun.store(true, Ordering::Release);
				}
			}
			Ok(_) => {}
			Err(std::sync::mpsc::TryRecvError::Empty) => return true,
			Err(std::sync::mpsc::TryRecvError::Disconnected) => return false,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_message_comes_back_as_it_was_sent() {

		let mut Pipe = Vec::new();
		write_message(&mut Pipe, 3u8, &0.5f32.to_le_bytes()).unwrap();
		write_message(&mut Pipe, 4u8, &[]).unwrap();
		let mut R = Pipe.as_slice();
		let (Kind, Body) = read_message(&mut R).unwrap();
		assert_eq!((Kind, number(&Body)), (3u8, Some(0.5)));
		assert_eq!(read_message(&mut R).unwrap(), (4u8, Vec::new()));
		assert!(read_message(&mut R).is_err(), "the end of the pipe");

	}

	#[test]
	fn a_cut_or_a_wrong_message_is_an_error() {

		assert!(read_message(&mut [1u8, 9, 0, 0, 0, 1].as_slice()).is_err(), "cut");
		assert!(read_message(&mut [1u8, 255, 255, 255, 255].as_slice()).is_err(), "too long");
		assert_eq!(number(&f32::NAN.to_le_bytes()), None);
		assert_eq!(number(&[1, 2]), None);

	}

	#[test]
	fn a_waveform_is_told_whole_or_not_at_all() {

		let Wave = Kept { seconds: 1.5, peaks: vec![9; PEAKS].into() };
		assert_eq!(wave_of(&wave_body(Some(&Wave))), Some(Wave));
		assert_eq!(wave_of(&wave_body(None)), None);
		assert_eq!(wave_of(&[0; 10]), None);

	}

	#[test]
	fn only_a_sound_file_by_its_full_path_is_opened() {

		let File = std::env::temp_dir().join(format!("fw-sound-helper-{}.wav", std::process::id()));
		std::fs::write(&File, b"x").unwrap();
		assert_eq!(asked_path(File.to_str().unwrap().as_bytes()), Some(File.clone()));
		let _ = std::fs::remove_file(&File);
		assert_eq!(asked_path(File.to_str().unwrap().as_bytes()), None, "gone");
		assert_eq!(asked_path(b"a.wav"), None);
		assert_eq!(asked_path(br"\\.\pipe\a.wav"), None);
		assert_eq!(asked_path(&[0xff, 0xfe]), None);

	}
}
