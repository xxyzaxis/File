use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, PeekNamedPipe};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::{HRESULT, PCWSTR};

use crate::single_instance::{InstanceGuard, Role, instance_name, names_for};
use crate::wide::wide;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
	pub connect: Duration,
	pub stall: Duration,
	pub exit_wait: Duration,
}

pub const LIMITS: Limits = Limits {
	connect: Duration::from_millis(3_000),
	stall: Duration::from_millis(30_000),
	exit_wait: Duration::from_millis(6_000),
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
	pub accepted: bool,
	pub done: bool,
	pub leaving: bool,
	pub refused: bool,
	pub closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
	Accepted,
	Done,
	Leaving,
	Refused,
}

pub fn parse_reply(Line: &str) -> Option<Reply> {
	match Line.trim() {
		"q" => Some(Reply::Accepted),
		"ok" => Some(Reply::Done),
		"leaving" => Some(Reply::Leaving),
		"failed" => Some(Reply::Refused),
		_ => None,
	}
}

impl Seen {
	pub fn note(&mut self, R: Reply) {
		match R {
			Reply::Accepted => self.accepted = true,
			Reply::Done => self.done = true,
			Reply::Leaving => self.leaving = true,
			Reply::Refused => self.refused = true,
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
	Leaving,
	Dropped,
	Silent,
	Slow,
	Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
	Wait,
	Handed,
	Failed(Why),
}

pub fn judge(Seen: Seen, SinceSent: Duration, Lim: &Limits) -> Verdict {

	if Seen.done {
		return Verdict::Handed;
	}
	if Seen.leaving {
		return Verdict::Failed(Why::Leaving);
	}
	if Seen.refused {
		return Verdict::Failed(Why::Refused);
	}
	if Seen.closed {
		return Verdict::Failed(Why::Dropped);
	}
	if SinceSent >= Lim.stall {
		return Verdict::Failed(if Seen.accepted { Why::Slow } else { Why::Silent });
	}
	Verdict::Wait

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
	Gone,
	Answering,
	Old,
	Leaving,
	Unresponsive,
	Stalled,
	Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
	pub first_shows: bool,
	pub wait_for_exit: bool,
}

pub fn decide(First: First) -> Decision {
	match First {
		First::Answering | First::Old | First::Stalled => Decision { first_shows: true, wait_for_exit: false },
		First::Gone | First::Unresponsive | First::Refused => Decision { first_shows: false, wait_for_exit: false },
		First::Leaving => Decision { first_shows: false, wait_for_exit: true },
	}
}

impl From<Why> for First {
	fn from(W: Why) -> First {
		match W {
			Why::Leaving | Why::Dropped => First::Leaving,
			Why::Silent | Why::Slow => First::Stalled,
			Why::Refused => First::Refused,
		}
	}
}

#[derive(Default)]
struct GateState {
	leaving: bool,
	inflight: u32,
	deferred: bool,
}

pub struct Gate(Mutex<GateState>);

impl Gate {
	pub const fn new() -> Gate {
		Gate(Mutex::new(GateState { leaving: false, inflight: 0, deferred: false }))
	}

	fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
		self.0.lock().unwrap_or_else(|E| E.into_inner())
	}

	pub fn admit(&self) -> bool {

		let mut S = self.lock();
		if S.leaving {
			return false;
		}
		S.inflight += 1;
		true

	}

	pub fn finished(&self) -> bool {

		let mut S = self.lock();
		S.inflight = S.inflight.saturating_sub(1);
		let Again = S.inflight == 0 && S.deferred;
		if Again {
			S.deferred = false;
		}
		Again

	}

	pub fn try_leave(&self) -> bool {

		let mut S = self.lock();
		if S.leaving {
			return true;
		}
		if S.inflight > 0 {
			S.deferred = true;
			return false;
		}
		S.leaving = true;
		true

	}

	pub fn leave_now(&self) {
		self.lock().leaving = true;
	}

	pub fn is_leaving(&self) -> bool {
		self.lock().leaving
	}

	pub fn stay(&self) {
		self.lock().leaving = false;
	}
}

impl Default for Gate {
	fn default() -> Self {
		Gate::new()
	}
}

pub static GATE: Gate = Gate::new();

fn trace_sink() -> Option<&'static std::path::PathBuf> {

	static SINK: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
	SINK.get_or_init(|| {
		let V = std::env::var_os("FOLDWICK_TRACE_HANDOVER").filter(|V| !V.is_empty())?;
		Some(if V == "1" { std::env::temp_dir().join("foldwick-handover.log") } else { V.into() })
	})
	.as_ref()

}

pub fn tracing() -> bool {
	trace_sink().is_some()
}

pub fn trace(Step: &str) {

	let Some(Path) = trace_sink() else { return };
	use std::io::Write;
	let Ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis());
	let Day = Ms % 86_400_000;
	let Line = format!(
		"{:02}:{:02}:{:02}.{:03} pid {:>6} age {:>6} ms  {Step}\n",
		Day / 3_600_000,
		Day / 60_000 % 60,
		Day / 1000 % 60,
		Day % 1000,
		std::process::id(),
		crate::process_age_ms()
	);
	if let Ok(mut F) = std::fs::OpenOptions::new().create(true).append(true).open(Path) {
		let _ = F.write_all(Line.as_bytes());
	}

}

pub struct Ack {
	pipe: isize,
	counted: bool,
	gate: &'static Gate,
}

impl Ack {
	pub fn done(mut self) -> bool {

		trace("first: request acted on, telling the second launch");
		if self.pipe != -1 {
			say(self.pipe, "ok\n");
		}
		self.release()

	}

	pub fn refuse(mut self) -> bool {

		trace("first: request could not be shown, telling the second launch");
		if self.pipe != -1 {
			say(self.pipe, "failed\n");
		}
		self.release()

	}

	fn release(&mut self) -> bool {

		if self.pipe != -1 {
			unsafe {
				let _ = CloseHandle(HANDLE(self.pipe as *mut _));
			}
			self.pipe = -1;
		}
		std::mem::take(&mut self.counted) && self.gate.finished()

	}
}

impl Drop for Ack {
	fn drop(&mut self) {
		if self.counted {
			trace("first: request dropped without being acted on");
			self.release();
		}
	}
}

fn say(Pipe: isize, Text: &str) {
	unsafe {
		let _ = WriteFile(HANDLE(Pipe as *mut _), Some(Text.as_bytes()), None, None);
	}
}

pub fn serve(OnMessage: impl Fn(String, Ack) + Send + Sync + 'static) {
	serve_with(&instance_name(), &GATE, OnMessage)
}

pub fn serve_with(App: &str, gate: &'static Gate, OnMessage: impl Fn(String, Ack) + Send + Sync + 'static) {

	let OnMessage: Arc<dyn Fn(String, Ack) + Send + Sync> = Arc::new(OnMessage);
	let (_, PipeName) = names_for(App);
	std::thread::Builder::new()
		.name("fw-handover-pipe".into())
		.spawn(move || {
			let W = wide(&PipeName);
			let mut Refused = 0u32;
			loop {
				let Pipe = unsafe {
					CreateNamedPipeW(
						PCWSTR(W.as_ptr()),
						PIPE_ACCESS_DUPLEX,
						PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
						PIPE_UNLIMITED_INSTANCES,
						4096,
						64 * 1024,
						0,
						None,
					)
				};
				if Pipe.is_invalid() {
					Refused += 1;
					if Refused > 60 {
						log::warn!("single instance pipe failed");
						return;
					}
					std::thread::sleep(Duration::from_millis(50));
					continue;
				}
				Refused = 0;
				unsafe {
					let _ = ConnectNamedPipe(Pipe, None);
				}
				let Raw = Pipe.0 as isize;
				let Cb = OnMessage.clone();
				std::thread::spawn(move || serve_client(Raw, gate, Cb));
			}
		})
		.ok();

}

fn serve_client(Raw: isize, gate: &'static Gate, Cb: Arc<dyn Fn(String, Ack) + Send + Sync>) {

	let Pipe = HANDLE(Raw as *mut _);
	let mut Buf = vec![0u8; 16 * 1024];
	let mut Total: Vec<u8> = Vec::new();
	loop {
		let mut N = 0u32;
		if unsafe { ReadFile(Pipe, Some(&mut Buf), Some(&mut N), None) }.is_err() || N == 0 {
			break;
		}
		Total.extend_from_slice(&Buf[..N as usize]);
		if Total.contains(&b'\n') || Total.len() > 64 * 1024 {
			break;
		}
	}
	let Text = String::from_utf8_lossy(&Total).into_owned();
	let mut Lines: Vec<&str> = Text.lines().collect();
	let Some(Last) = Lines.pop() else {
		unsafe {
			let _ = CloseHandle(Pipe);
		}
		return;
	};
	trace("first: request read from the pipe");
	if !gate.admit() {
		trace("first: leaving, refusing the request");
		say(Raw, "leaving\n");
		unsafe {
			let _ = CloseHandle(Pipe);
		}
		return;
	}
	say(Raw, "q\n");
	trace("first: request taken");
	for Line in Lines {
		if gate.admit() {
			Cb(Line.to_string(), Ack { pipe: -1, counted: true, gate });
		}
	}
	Cb(Last.to_string(), Ack { pipe: Raw, counted: true, gate });

}

#[derive(Debug, PartialEq, Eq)]
enum Sent {
	Handed,
	Old,
	Failed(Why),
	NoPipe,
}

fn open_pipe(W: &[u16], Access: u32) -> Result<HANDLE, HRESULT> {

	let H = unsafe {
		CreateFileW(PCWSTR(W.as_ptr()), Access, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).map_err(|E| E.code())
	}?;
	if !crate::single_instance::server_is_this_user(H) {
		let _ = unsafe { CloseHandle(H) };
		return Err(windows::Win32::Foundation::E_FAIL);
	}
	Ok(H)

}

fn grant_foreground(H: HANDLE) {

	use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
	use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
	let mut Pid = 0u32;
	let Granted = unsafe { GetNamedPipeServerProcessId(H, &mut Pid) }.is_ok() && Pid != 0 && unsafe { AllowSetForegroundWindow(Pid) }.is_ok();
	trace(if Granted { "second: foreground right passed to the first instance" } else { "second: foreground right could not be passed" });

}

fn request(PipeName: &str, Message: &str, Lim: &Limits) -> Sent {

	let W = wide(PipeName);
	let Denied = HRESULT::from_win32(ERROR_ACCESS_DENIED.0);
	let (H, TwoWay) = match open_pipe(&W, GENERIC_READ.0 | GENERIC_WRITE.0) {
		Ok(H) => (H, true),
		Err(E) if E == Denied => match open_pipe(&W, GENERIC_WRITE.0) {
			Ok(H) => (H, false),
			Err(_) => return Sent::NoPipe,
		},
		Err(_) => return Sent::NoPipe,
	};
	grant_foreground(H);
	let mut Bytes = Message.as_bytes().to_vec();
	Bytes.push(b'\n');
	let SentAt = Instant::now();
	let Wrote = unsafe { WriteFile(H, Some(&Bytes), None, None) }.is_ok();
	let Close = |H: HANDLE| unsafe {
		let _ = CloseHandle(H);
	};
	if !Wrote {
		Close(H);
		return Sent::Failed(Why::Dropped);
	}
	if !TwoWay {
		Close(H);
		return Sent::Old;
	}
	let mut Seen = Seen::default();
	let mut Pending = Vec::<u8>::new();
	loop {
		loop {
			let mut Avail = 0u32;
			match unsafe { PeekNamedPipe(H, None, 0, None, Some(&mut Avail), None) } {
				Ok(()) if Avail > 0 => {
					let mut Buf = vec![0u8; Avail as usize];
					let mut N = 0u32;
					if unsafe { ReadFile(H, Some(&mut Buf), Some(&mut N), None) }.is_err() || N == 0 {
						Seen.closed = true;
						break;
					}
					Pending.extend_from_slice(&Buf[..N as usize]);
				}
				Ok(()) => break,
				Err(_) => {
					Seen.closed = true;
					break;
				}
			}
		}
		while let Some(I) = Pending.iter().position(|&B| B == b'\n') {
			let Line: Vec<u8> = Pending.drain(..=I).collect();
			if let Some(R) = parse_reply(&String::from_utf8_lossy(&Line)) {
				Seen.note(R);
			}
		}
		match judge(Seen, SentAt.elapsed(), Lim) {
			Verdict::Wait => std::thread::sleep(Duration::from_millis(3)),
			Verdict::Handed => {
				Close(H);
				return Sent::Handed;
			}
			Verdict::Failed(W) => {
				Close(H);
				return Sent::Failed(W);
			}
		}
	}

}

enum Taken {
	Fresh(HANDLE),
	Exists,
	Error,
}

fn take_mutex(W: &[u16]) -> Taken {
	unsafe {
		let H = CreateMutexW(None, false, PCWSTR(W.as_ptr()));
		let Exists = GetLastError() == ERROR_ALREADY_EXISTS;
		match H {
			Ok(H) if !Exists => Taken::Fresh(H),
			Ok(H) => {
				let _ = CloseHandle(H);
				Taken::Exists
			}
			Err(_) => Taken::Error,
		}
	}
}

pub fn acquire(Message: &str) -> Role {
	acquire_in(&instance_name(), Message, &LIMITS)
}

pub fn send_followup(Message: &str) -> bool {

	let (_, PipeName) = names_for(&instance_name());
	let Begun = Instant::now();
	loop {
		match request(&PipeName, Message, &LIMITS) {
			Sent::Handed | Sent::Old => return true,
			Sent::NoPipe if Begun.elapsed() < Duration::from_millis(1_000) => std::thread::sleep(Duration::from_millis(20)),
			Other => {
				trace(&format!("second: the follow-up was not taken ({Other:?})"));
				return false;
			}
		}
	}

}

pub fn acquire_in(App: &str, Message: &str, Lim: &Limits) -> Role {

	let (MutexName, PipeName) = names_for(App);
	let W = wide(&MutexName);
	let Begun = Instant::now();
	let mut NoPipeSince: Option<Instant> = None;
	let mut LeavingSince: Option<Instant> = None;
	trace("second: launch, looking for a first instance");
	loop {
		match take_mutex(&W) {
			Taken::Fresh(H) => {
				trace(&format!("second: no first instance, this process is it (after {} ms)", Begun.elapsed().as_millis()));
				return Role::Primary(InstanceGuard(H));
			}
			Taken::Error => return Role::Primary(InstanceGuard(HANDLE::default())),
			Taken::Exists => {}
		}
		let First = match request(&PipeName, Message, Lim) {
			Sent::Handed => {
				trace(&format!("second: first instance acted on it after {} ms, this process ends", Begun.elapsed().as_millis()));
				First::Answering
			}
			Sent::Old => {
				trace("second: first instance is of the old kind, written without an answer");
				First::Old
			}
			Sent::Failed(Why) => {
				trace(&format!("second: first instance did not take it ({Why:?}) after {} ms", Begun.elapsed().as_millis()));
				NoPipeSince = None;
				Why.into()
			}
			Sent::NoPipe => {
				if NoPipeSince.get_or_insert_with(Instant::now).elapsed() < Lim.connect {
					std::thread::sleep(Duration::from_millis(25));
					continue;
				}
				trace("second: the first instance has no pipe, showing the folder beside it");
				First::Unresponsive
			}
		};
		let D = decide(First);
		if D.first_shows {
			return Role::Forwarded;
		}
		if D.wait_for_exit {
			if LeavingSince.get_or_insert_with(Instant::now).elapsed() < Lim.exit_wait {
				std::thread::sleep(Duration::from_millis(20));
				continue;
			}
			trace("second: the first instance is still there, showing the folder beside it");
		}
		return match take_mutex(&W) {
			Taken::Fresh(H) => Role::Primary(InstanceGuard(H)),
			_ => Role::Primary(InstanceGuard(unsafe { CreateMutexW(None, false, PCWSTR(W.as_ptr())) }.unwrap_or_default())),
		};
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::atomic::{AtomicUsize, Ordering};
	use std::sync::mpsc;

	fn ms(N: u64) -> Duration {
		Duration::from_millis(N)
	}

	#[test]
	fn replies_are_read_and_only_the_known_ones() {

		assert_eq!(parse_reply("q"), Some(Reply::Accepted));
		assert_eq!(parse_reply("ok\r"), Some(Reply::Done));
		assert_eq!(parse_reply("leaving"), Some(Reply::Leaving));
		assert_eq!(parse_reply("failed"), Some(Reply::Refused));
		assert_eq!(parse_reply("hello"), None);
		assert_eq!(parse_reply(""), None);

	}

	#[test]
	fn the_judge_waits_then_names_the_reason() {

		let L = LIMITS;
		let none = Seen::default();
		assert_eq!(judge(none, ms(0), &L), Verdict::Wait);
		assert_eq!(judge(none, ms(2_000), &L), Verdict::Wait);
		assert_eq!(judge(none, L.stall - ms(1), &L), Verdict::Wait);
		assert_eq!(judge(none, L.stall, &L), Verdict::Failed(Why::Silent));
		let Taken = Seen { accepted: true, ..none };
		assert_eq!(judge(Taken, ms(10_000), &L), Verdict::Wait);
		assert_eq!(judge(Taken, L.stall, &L), Verdict::Failed(Why::Slow));
		assert_eq!(judge(Seen { accepted: true, done: true, ..none }, ms(5), &L), Verdict::Handed);
		assert_eq!(judge(Seen { leaving: true, ..none }, ms(5), &L), Verdict::Failed(Why::Leaving));
		assert_eq!(judge(Seen { accepted: true, refused: true, ..none }, ms(5), &L), Verdict::Failed(Why::Refused));
		assert_eq!(judge(Seen { accepted: true, done: true, closed: true, ..none }, ms(5), &L), Verdict::Handed);
		assert_eq!(judge(Seen { accepted: true, closed: true, ..none }, ms(5), &L), Verdict::Failed(Why::Dropped));
		assert_eq!(judge(Seen { leaving: true, closed: true, ..none }, ms(5), &L), Verdict::Failed(Why::Leaving));
		assert_eq!(judge(Seen { accepted: true, refused: true, closed: true, ..none }, ms(5), &L), Verdict::Failed(Why::Refused));

	}

	#[test]
	fn exactly_one_process_shows_the_folder_in_every_state() {

		for First in [First::Gone, First::Answering, First::Old, First::Leaving, First::Unresponsive, First::Stalled, First::Refused] {
			let D = decide(First);
			let Me = !D.first_shows;
			assert_eq!(D.first_shows as u8 + Me as u8, 1, "{First:?}");
			if D.wait_for_exit {
				assert!(Me, "{First:?}: waiting for the first to go only makes sense when this process shows it");
			}
		}
		assert_eq!(decide(First::Answering), Decision { first_shows: true, wait_for_exit: false });
		assert_eq!(decide(First::Old), Decision { first_shows: true, wait_for_exit: false });
		assert_eq!(decide(First::Gone), Decision { first_shows: false, wait_for_exit: false });
		assert_eq!(decide(First::Leaving), Decision { first_shows: false, wait_for_exit: true });
		assert_eq!(decide(First::Unresponsive), Decision { first_shows: false, wait_for_exit: false });
		assert_eq!(decide(First::Stalled), Decision { first_shows: true, wait_for_exit: false });
		assert_eq!(decide(First::Refused), Decision { first_shows: false, wait_for_exit: false });
		assert_eq!(First::from(Why::Leaving), First::Leaving);
		assert_eq!(First::from(Why::Dropped), First::Leaving);
		assert_eq!(First::from(Why::Silent), First::Stalled);
		assert_eq!(First::from(Why::Slow), First::Stalled);
		assert_eq!(First::from(Why::Refused), First::Refused);

	}

	#[test]
	fn the_limits_are_ordered_so_a_slow_start_is_not_taken_for_a_dead_one() {

		let L = LIMITS;
		assert!(L.stall >= ms(20_000), "a first instance still opening its first window (a cold start on a loaded PC) must not be given up on");
		assert!(L.connect >= ms(2_000), "never shorter than the 2 s the old retry loop gave a starting first instance");
		assert!(L.exit_wait <= ms(10_000));

	}

	#[test]
	fn a_quit_and_a_request_cannot_pass_each_other() {

		let G = Gate::new();
		assert!(G.admit());
		assert!(!G.try_leave());
		assert!(!G.is_leaving());
		assert!(G.finished());
		assert!(!G.finished(), "the quit is asked again once, not for every request");
		assert!(G.try_leave());
		assert!(!G.admit());
		assert!(G.try_leave(), "asking again while leaving is fine (the 500 ms poll)");
		G.stay();
		assert!(G.admit());
		assert!(G.admit());
		assert!(!G.try_leave());
		assert!(!G.finished());
		assert!(G.finished());
		let G = Gate::new();
		assert!(G.admit());
		G.leave_now();
		assert!(!G.admit());
		assert!(G.is_leaving());

	}

	fn app(Tag: &str) -> String {
		format!("fw-handover-{Tag}-{}", std::process::id())
	}

	fn fresh_gate() -> &'static Gate {
		Box::leak(Box::new(Gate::new()))
	}

	fn quick() -> Limits {
		Limits { connect: ms(600), stall: ms(700), exit_wait: ms(1_500) }
	}

	#[test]
	fn a_running_first_instance_answers_and_the_second_ends() {

		let Name = app("answers");
		let Role::Primary(_guard) = acquire_in(&Name, "first", &quick()) else { panic!("nobody ran: this one is the first") };
		let (Tx, Rx) = mpsc::channel();
		let Tx = Mutex::new(Tx);
		serve_with(&Name, fresh_gate(), move |M, Ack| {
			Tx.lock().unwrap().send(M).unwrap();
			std::thread::spawn(move || {
				std::thread::sleep(ms(60));
				Ack.done();
			});
		});
		let T = Instant::now();
		let Role = acquire_in(&Name, "folder-a", &quick());
		assert!(matches!(Role, Role::Forwarded));
		assert!(T.elapsed() >= ms(55), "the second launch must have waited for the answer, not left on the write: {:?}", T.elapsed());
		assert_eq!(Rx.recv_timeout(ms(500)).unwrap(), "folder-a");

	}

	#[test]
	fn a_first_instance_that_is_leaving_does_not_swallow_the_request() {

		let Name = app("leaving");
		let Guard = match acquire_in(&Name, "x", &quick()) {
			Role::Primary(G) => G,
			Role::Forwarded => panic!("nobody ran"),
		};
		let Handled = Arc::new(AtomicUsize::new(0));
		let H = Handled.clone();
		let gate = fresh_gate();
		serve_with(&Name, gate, move |_, Ack| {
			H.fetch_add(1, Ordering::SeqCst);
			Ack.done();
		});
		gate.leave_now();
		let (Tx, Rx) = mpsc::channel();
		let N = Name.clone();
		let T = std::thread::spawn(move || {
			let Started = Instant::now();
			let role = acquire_in(&N, "folder-b", &quick());
			Tx.send((matches!(role, Role::Primary(_)), Started.elapsed())).unwrap();
			role
		});
		std::thread::sleep(ms(300));
		drop(Guard);
		let (BecameFirst, Took) = Rx.recv_timeout(ms(3_000)).expect("the second launch must come to a decision");
		let _role = T.join().unwrap();
		assert!(BecameFirst, "told it is leaving, the second launch must show the folder itself");
		assert_eq!(Handled.load(Ordering::SeqCst), 0, "the leaving process must not have been given the request");
		assert!(Took >= ms(250), "it waited for the first instance to go instead of racing it: {Took:?}");

	}

	#[test]
	fn the_wire_tells_leaving_dropped_and_done_apart() {

		let Name = app("wire");
		let (_, PipeName) = names_for(&Name);
		let gate = fresh_gate();
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		let Mode = Arc::new(AtomicUsize::new(0));
		let M = Mode.clone();
		serve_with(&Name, gate, move |_, Ack| match M.load(Ordering::SeqCst) {
			0 => {
				Ack.done();
			}
			_ => drop(Ack),
		});
		let T = Instant::now();
		while request(&PipeName, "warm-up", &quick()) == Sent::NoPipe {
			assert!(T.elapsed() < ms(3_000), "pipe never came up");
			std::thread::sleep(ms(10));
		}
		assert_eq!(request(&PipeName, "a", &quick()), Sent::Handed);
		Mode.store(1, Ordering::SeqCst);
		assert_eq!(request(&PipeName, "b", &quick()), Sent::Failed(Why::Dropped));
		gate.leave_now();
		assert_eq!(request(&PipeName, "c", &quick()), Sent::Failed(Why::Leaving));

	}

	#[test]
	fn a_first_instance_that_took_the_request_and_is_slow_is_not_given_a_rival() {

		let Name = app("slow");
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		let Held: Arc<Mutex<Vec<Ack>>> = Arc::new(Mutex::new(Vec::new()));
		let Acts = Arc::new(AtomicUsize::new(0));
		let (H, a) = (Held.clone(), Acts.clone());
		serve_with(&Name, fresh_gate(), move |_, Ack| {
			a.fetch_add(1, Ordering::SeqCst);
			H.lock().unwrap().push(Ack);
		});
		let T = Instant::now();
		let Role = acquire_in(&Name, "folder-g", &quick());
		assert!(matches!(Role, Role::Forwarded), "the first instance has the request queued: this process must not show it as well");
		assert!(T.elapsed() >= quick().stall, "it waited for the first instance's word for the whole limit: {:?}", T.elapsed());
		assert_eq!(Acts.load(Ordering::SeqCst), 1, "one request, one act");
		for Ack in Held.lock().unwrap().drain(..) {
			Ack.done();
		}

	}

	#[test]
	fn a_slow_first_instance_that_answers_before_the_limit_ends_the_wait_at_once() {

		let Name = app("late");
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		serve_with(&Name, fresh_gate(), move |_, Ack| {
			std::thread::spawn(move || {
				std::thread::sleep(ms(400));
				Ack.done();
			});
		});
		let T = Instant::now();
		assert!(matches!(acquire_in(&Name, "folder-h", &quick()), Role::Forwarded));
		assert!(T.elapsed() >= ms(390) && T.elapsed() < quick().stall, "{:?}", T.elapsed());

	}

	#[test]
	fn a_first_instance_that_could_not_make_a_window_is_not_trusted_with_the_request() {

		let Name = app("refused");
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		let Refused = Arc::new(AtomicUsize::new(0));
		let R = Refused.clone();
		serve_with(&Name, fresh_gate(), move |_, Ack| {
			R.fetch_add(1, Ordering::SeqCst);
			Ack.refuse();
		});
		let T = Instant::now();
		let Role = acquire_in(&Name, "folder-i", &quick());
		assert!(matches!(Role, Role::Primary(_)), "told it could not be shown, the second launch shows it");
		assert_eq!(Refused.load(Ordering::SeqCst), 1);
		assert!(T.elapsed() < ms(400), "no waiting for a process that said it cannot: {:?}", T.elapsed());

	}

	#[test]
	fn a_refused_request_lets_the_held_back_quit_go_ahead() {

		let gate = fresh_gate();
		let Name = app("refused-gate");
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		let (Tx, Rx) = mpsc::channel();
		let Tx = Mutex::new(Tx);
		serve_with(&Name, gate, move |_, Ack| {
			Tx.lock().unwrap().send(Ack).unwrap();
		});
		let N = Name.clone();
		let T = std::thread::spawn(move || acquire_in(&N, "folder-j", &quick()));
		let Ack = Rx.recv_timeout(ms(2_000)).expect("the request must arrive");
		assert!(!gate.try_leave(), "a request in flight stops the quit");
		assert!(Ack.refuse(), "the last request finished while a quit was held back: ask again");
		assert!(matches!(T.join().unwrap(), Role::Primary(_)));
		assert!(gate.try_leave(), "nothing in flight now");

	}

	#[test]
	fn a_first_instance_that_stays_leaving_past_the_wait_gets_the_folder_shown_beside_it() {

		let Name = app("stuck");
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		let gate = fresh_gate();
		serve_with(&Name, gate, move |_, Ack| {
			Ack.done();
		});
		gate.leave_now();
		let T = Instant::now();
		let Role = acquire_in(&Name, "folder-k", &quick());
		assert!(matches!(Role, Role::Primary(_)));
		let Took = T.elapsed();
		assert!(Took >= quick().exit_wait && Took < quick().exit_wait + ms(1_500), "{Took:?}");

	}

	#[test]
	fn two_launches_waiting_for_a_leaving_first_instance_make_one_window_between_them() {

		let Name = app("two-waiters");
		let Guard = match acquire_in(&Name, "x", &quick()) {
			Role::Primary(G) => G,
			Role::Forwarded => panic!("nobody ran"),
		};
		let gate = fresh_gate();
		serve_with(&Name, gate, |_, Ack| {
			Ack.done();
		});
		gate.leave_now();
		let Firsts = Arc::new(AtomicUsize::new(0));
		let Forwarded = Arc::new(AtomicUsize::new(0));
		let Taken = Arc::new(Mutex::new(Vec::<String>::new()));
		let Guards = Arc::new(Mutex::new(Vec::new()));
		let mut Threads = vec![];
		for I in 0..2 {
			let (Name, Firsts, Forwarded, Taken, Guards) = (Name.clone(), Firsts.clone(), Forwarded.clone(), Taken.clone(), Guards.clone());
			Threads.push(std::thread::spawn(move || match acquire_in(&Name, &format!("folder-{I}"), &quick()) {
				Role::Primary(G) => {
					Firsts.fetch_add(1, Ordering::SeqCst);
					Taken.lock().unwrap().push(format!("folder-{I}"));
					let T2 = Taken.clone();
					serve_with(&Name, fresh_gate(), move |M, Ack| {
						T2.lock().unwrap().push(M);
						Ack.done();
					});
					Guards.lock().unwrap().push(G);
				}
				Role::Forwarded => {
					Forwarded.fetch_add(1, Ordering::SeqCst);
				}
			}));
		}
		std::thread::sleep(ms(250));
		drop(Guard);
		for T in Threads {
			T.join().unwrap();
		}
		assert_eq!((Firsts.load(Ordering::SeqCst), Forwarded.load(Ordering::SeqCst)), (1, 1));
		let mut Shown = Taken.lock().unwrap().clone();
		Shown.sort();
		assert_eq!(Shown, ["folder-0", "folder-1"], "each folder is shown exactly once, by the one that took over");

	}

	#[test]
	fn a_request_taken_and_never_acted_on_is_not_lost_either() {

		let Name = app("dropped");
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		serve_with(&Name, fresh_gate(), move |_, Ack| drop(Ack));
		let Role = acquire_in(&Name, "folder-c", &quick());
		assert!(matches!(Role, Role::Primary(_)), "the pipe closed with no last word: the second launch shows the folder itself");

	}

	#[test]
	fn a_first_instance_without_a_pipe_gets_the_folder_shown_beside_it() {

		let Name = app("mute");
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		let T = Instant::now();
		let Role = acquire_in(&Name, "folder-d", &quick());
		assert!(matches!(Role, Role::Primary(_)));
		assert!(T.elapsed() >= quick().connect && T.elapsed() < ms(2_000), "{:?}", T.elapsed());

	}

	#[test]
	fn the_old_kind_of_pipe_is_still_written_to() {

		let Name = app("old");
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		let (_, PipeName) = names_for(&Name);
		let (Tx, Rx) = mpsc::channel();
		let W = wide(&PipeName);
		let Ready = Arc::new(std::sync::Barrier::new(2));
		let R2 = Ready.clone();
		std::thread::spawn(move || unsafe {
			use windows::Win32::Storage::FileSystem::PIPE_ACCESS_INBOUND;
			let P = CreateNamedPipeW(PCWSTR(W.as_ptr()), PIPE_ACCESS_INBOUND, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT, PIPE_UNLIMITED_INSTANCES, 0, 64 * 1024, 0, None);
			R2.wait();
			let _ = ConnectNamedPipe(P, None);
			let mut Buf = vec![0u8; 1024];
			let mut N = 0u32;
			let _ = ReadFile(P, Some(&mut Buf), Some(&mut N), None);
			Tx.send(String::from_utf8_lossy(&Buf[..N as usize]).into_owned()).unwrap();
		});
		Ready.wait();
		let T = Instant::now();
		assert!(matches!(acquire_in(&Name, "folder-e", &quick()), Role::Forwarded));
		assert!(T.elapsed() < ms(250), "an old pipe cannot answer, so nothing is waited for: {:?}", T.elapsed());
		assert_eq!(Rx.recv_timeout(ms(500)).unwrap().trim(), "folder-e");

	}

	#[test]
	fn a_write_only_client_of_the_old_kind_reaches_a_new_first_instance() {

		let Name = app("oldclient");
		let Role::Primary(_guard) = acquire_in(&Name, "x", &quick()) else { panic!("nobody ran") };
		let (Tx, Rx) = mpsc::channel();
		let Tx = Mutex::new(Tx);
		serve_with(&Name, fresh_gate(), move |M, Ack| {
			Tx.lock().unwrap().send(M).unwrap();
			Ack.done();
		});
		let (_, PipeName) = names_for(&Name);
		let T = Instant::now();
		loop {
			let W = wide(&PipeName);
			if let Ok(H) = open_pipe(&W, GENERIC_WRITE.0) {
				unsafe {
					let _ = WriteFile(H, Some(b"folder-f\n"), None, None);
					let _ = CloseHandle(H);
				}
				break;
			}
			assert!(T.elapsed() < ms(3_000), "pipe never came up");
			std::thread::sleep(ms(10));
		}
		assert_eq!(Rx.recv_timeout(ms(1_000)).unwrap(), "folder-f");

	}

	#[test]
	fn two_launches_at_the_same_moment_make_one_first_instance_and_one_forward() {

		let Name = app("same");
		let Firsts = Arc::new(AtomicUsize::new(0));
		let Forwarded = Arc::new(AtomicUsize::new(0));
		let (GuardsTx, GuardsRx) = mpsc::channel();
		let gate = Arc::new(std::sync::Barrier::new(2));
		let mut Threads = vec![];
		for I in 0..2 {
			let (Name, Firsts, Forwarded, gate, GuardsTx) = (Name.clone(), Firsts.clone(), Forwarded.clone(), gate.clone(), GuardsTx.clone());
			Threads.push(std::thread::spawn(move || {
				gate.wait();
				match acquire_in(&Name, &format!("folder-{I}"), &quick()) {
					Role::Primary(g) => {
						Firsts.fetch_add(1, Ordering::SeqCst);
						serve_with(&Name, fresh_gate(), |_, Ack| {
							Ack.done();
						});
						GuardsTx.send(g).unwrap();
					}
					Role::Forwarded => {
						Forwarded.fetch_add(1, Ordering::SeqCst);
					}
				}
			}));
		}
		for T in Threads {
			T.join().unwrap();
		}
		let _g = GuardsRx.try_recv().ok();
		assert_eq!((Firsts.load(Ordering::SeqCst), Forwarded.load(Ordering::SeqCst)), (1, 1));

	}

	#[test]
	fn trace_is_silent_without_the_variable() {
		trace("test step");
	}
}
