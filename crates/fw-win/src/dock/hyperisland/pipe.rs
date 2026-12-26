use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::oneshot;
use tokio::time::timeout;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::core::PCWSTR;

use super::notice::{self, LINE_LIMIT, Notice};

const READ: Duration = Duration::from_millis(200);
const DECIDE: Duration = Duration::from_millis(70);

pub struct Server {
	_stop: oneshot::Sender<()>,
}

pub struct Request {
	notice: Notice,
	until: Instant,
	shown: oneshot::Sender<()>,
}

impl Request {
	pub fn accept(self) -> Option<Notice> {

		if Instant::now() >= self.until {
			return None;
		}
		self.shown.send(()).ok()?;
		Some(self.notice)

	}
}

#[derive(Default)]
struct Rate(Vec<(String, Instant)>);

impl Rate {
	fn allow(&mut self, App: &str, Now: Instant) -> bool {

		self.0.retain(|(_, At)| Now.duration_since(*At) < Duration::from_secs(1));
		if self.0.len() >= 12 || self.0.iter().filter(|(Id, _)| Id == App).count() >= 3 {
			return false;
		}
		self.0.push((App.to_owned(), Now));
		true

	}
}

fn instances(Name: &str) -> io::Result<Vec<NamedPipeServer>> {

	let Sid = crate::dock::startuser::current_sid().ok_or(io::ErrorKind::PermissionDenied)?;
	let Text = crate::wide::wide(format!("D:P(A;;GA;;;{Sid})(A;;GA;;;SY)"));
	let mut Sd = PSECURITY_DESCRIPTOR::default();
	unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(Text.as_ptr()), SDDL_REVISION_1, &mut Sd, None) }
		.map_err(io::Error::other)?;
	let mut Attrs = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: Sd.0, bInheritHandle: false.into() };
	let mut Options = ServerOptions::new();
	Options.max_instances(4usize).reject_remote_clients(true).in_buffer_size(LINE_LIMIT as u32).out_buffer_size(64);
	let Pipes = (0..4usize).map(|I| {
		Options.first_pipe_instance(I == 0);
		unsafe { Options.create_with_security_attributes_raw(Name, std::ptr::from_mut(&mut Attrs).cast()) }
	}).collect();
	let _ = unsafe { LocalFree(Some(HLOCAL(Sd.0))) };
	Pipes

}

pub fn serve(Post: impl FnMut(Request) + Send + 'static) -> Option<Server> {

	let (Stop, mut Stopped) = oneshot::channel();
	let Thread = std::thread::Builder::new().name("fw-hyperisland-pipe".into()).spawn(move || {
		static OWNER: Mutex<()> = Mutex::new(());
		let _owner = OWNER.lock();
		if !matches!(Stopped.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
			return;
		}
		let Name = format!(r"\\.\pipe\foldwick-hyperisland-{}", crate::single_instance::session_id());
		if let Err(E) = run(&Name, Stopped, Post) {
			log::warn!("hyperisland: could not serve add-on notices: {E}");
		}
	});
	if let Err(E) = Thread {
		log::warn!("hyperisland: could not start the add-on pipe: {E}");
		return None;
	}
	Some(Server { _stop: Stop })

}

fn run(Name: &str, Stopped: oneshot::Receiver<()>, Post: impl FnMut(Request) + Send + 'static) -> io::Result<()> {

	let Runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
	Runtime.block_on(async {
		listen(Name, Post)?;
		let _ = Stopped.await;
		Ok(())
	})

}

fn listen(Name: &str, Post: impl FnMut(Request) + Send + 'static) -> io::Result<()> {

	let Shared = Arc::new(Mutex::new((Rate::default(), Post)));
	for mut Pipe in instances(Name)? {
		let Shared = Shared.clone();
		tokio::spawn(async move {
			loop {
				if Pipe.connect().await.is_ok() {
					serve_one(&mut Pipe, &Shared).await;
				}
				if Pipe.disconnect().is_err() {
					break;
				}
			}
		});
	}
	Ok(())

}

async fn read_line(Pipe: &mut NamedPipeServer) -> io::Result<Option<Notice>> {

	let mut Line = [0; LINE_LIMIT];
	let mut Used = 0;
	while Used < Line.len() {
		let N = Pipe.read(&mut Line[Used..]).await?;
		if N == 0 {
			break;
		}
		if Line[Used..Used + N].contains(&b'\n') {
			return Ok(notice::parse(&Line[..Used + N]));
		}
		Used += N;
	}
	Ok(None)

}

async fn serve_one(Pipe: &mut NamedPipeServer, Shared: &Mutex<(Rate, impl FnMut(Request))>) {

	let Notice = match timeout(READ, read_line(Pipe)).await {
		Ok(Ok(N)) => N,
		Ok(Err(_)) => return,
		Err(_) => None,
	};
	let Answer: &[u8] = if let Some(Notice) = Notice {
		let (Shown, Reply) = oneshot::channel();
		let Now = Instant::now();
		{
			let mut State = Shared.lock();
			if State.0.allow(&Notice.app, Now) {
				(State.1)(Request { notice: Notice, until: Now + DECIDE, shown: Shown });
			} else {
				drop(Shown);
			}
		}
		if matches!(timeout(DECIDE, Reply).await, Ok(Ok(()))) { b"shown\n" } else { b"off\n" }
	} else {
		b"bad\n"
	};
	if matches!(timeout(Duration::from_millis(15), Pipe.write_all(Answer)).await, Ok(Ok(()))) {
		let _ = timeout(Duration::from_millis(300), tokio::io::copy(Pipe, &mut tokio::io::sink())).await;
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use tokio::net::windows::named_pipe::ClientOptions;

	#[test]
	fn a_silent_client_does_not_hold_the_other_instances() {

		let Name = format!(r"\\.\pipe\foldwick-hyperisland-test-{}", std::process::id());
		let Runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
		Runtime.block_on(async {
			let mut Busy = false;
			listen(&Name, move |Request| {
				if !Busy {
					let _ = Request.accept();
					Busy = true;
				}
			}).unwrap();
			let _silent = ClientOptions::new().open(&Name).unwrap();
			let Valid = br#"{"v":1,"app":"x","title":"ok"}"#;
			for (Line, Answer) in [(Valid.as_slice(), "shown\n"), (Valid.as_slice(), "off\n"), (b"{}".as_slice(), "bad\n")] {
				let mut Client = ClientOptions::new().open(&Name).unwrap();
				timeout(Duration::from_secs(3), async {
					Client.write_all(Line).await.unwrap();
					Client.write_all(b"\n").await.unwrap();
					let mut Buf = vec![0; Answer.len()];
					Client.read_exact(&mut Buf).await.unwrap();
					assert_eq!(Buf, Answer.as_bytes());
				}).await.unwrap();
			}
		});

	}

	#[test]
	fn three_per_rolling_second_and_a_bound_even_with_made_up_ids() {

		let mut rate = Rate::default();
		let Start = Instant::now();
		for Ms in [0, 100, 900] {
			assert!(rate.allow("a", Start + Duration::from_millis(Ms)));
		}
		assert!(!rate.allow("a", Start + Duration::from_millis(999)));
		assert!(rate.allow("b", Start + Duration::from_millis(999)));
		let Now = Start + Duration::from_secs(1);
		assert!(rate.allow("a", Now));
		for I in 0..8 {
			assert!(rate.allow(&I.to_string(), Now));
		}
		assert!(!rate.allow("new", Now));
		assert!(rate.allow("new", Now + Duration::from_secs(1)));

	}

	#[test]
	fn a_notice_the_client_has_given_up_on_does_not_show_later() {

		let Notice = notice::parse(b"{\"v\":1,\"app\":\"x\",\"title\":\"ok\"}\n").unwrap();
		let (Shown, reply) = oneshot::channel();
		drop(reply);
		assert!(Request { notice: Notice.clone(), until: Instant::now() + DECIDE, shown: Shown }.accept().is_none());
		let (Shown, _reply) = oneshot::channel();
		assert!(Request { notice: Notice, until: Instant::now(), shown: Shown }.accept().is_none());

	}
}
