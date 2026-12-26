use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Threading::{
	CreateEventW, CreateMutexW, GetCurrentProcessId, INFINITE, OpenEventW, ReleaseMutex, ResetEvent, SetEvent,
	SYNCHRONIZATION_SYNCHRONIZE, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::PCWSTR;

pub(super) const REVEAL_TIMEOUT: Duration = Duration::from_millis(500);

fn wide_z(S: &str) -> Vec<u16> {
	S.encode_utf16().chain(std::iter::once(0)).collect()
}

fn ack_event_name(Pid: u32) -> Vec<u16> {
	wide_z(&format!("Local\\foldwick.glass.revealed.v1.{Pid}"))
}

#[derive(Clone, Copy)]
struct RawHandle(isize);

unsafe impl Send for RawHandle {}
unsafe impl Sync for RawHandle {}

impl RawHandle {
	fn from_handle(H: HANDLE) -> Self {
		Self(H.0 as isize)
	}

	fn as_handle(self) -> HANDLE {
		HANDLE(self.0 as *mut c_void)
	}

	fn close(self) {
		if self.0 != 0 {
			unsafe {
				let _ = CloseHandle(self.as_handle());
			}
		}
	}
}

pub(super) struct AffinityReveal {
	reveal: RawHandle,
	done: RawHandle,
	ack: RawHandle,
	stop: RawHandle,
	watcher: Option<std::thread::JoinHandle<()>>,
}

impl AffinityReveal {
	pub(super) fn start() -> Option<Self> {

		let RevealName = wide_z("Local\\foldwick.glass.reveal.v1");
		let DoneName = wide_z("Local\\foldwick.glass.reveal.done.v1");
		let AckName = ack_event_name(unsafe { GetCurrentProcessId() });
		Self::start_with_names(&RevealName, &DoneName, &AckName, REVEAL_TIMEOUT, |Start| {
			let Cmd = if Start { super::Cmd::RevealStart } else { super::Cmd::RevealEnd };
			super::send_if_running(Cmd);
		})

	}

	fn start_with_names(
		RevealName: &[u16],
		DoneName: &[u16],
		AckName: &[u16],
		Timeout: Duration,
		OnEvent: impl Fn(bool) + Send + 'static,
	) -> Option<Self> {

		let Reveal = match unsafe { CreateEventW(None, true, false, PCWSTR(RevealName.as_ptr())) } {
			Ok(H) => RawHandle::from_handle(H),
			Err(E) => {
				log::warn!("glass: cannot create reveal event: {E}");
				return None;
			}
		};
		let Done = match unsafe { CreateEventW(None, true, false, PCWSTR(DoneName.as_ptr())) } {
			Ok(H) => RawHandle::from_handle(H),
			Err(E) => {
				log::warn!("glass: cannot create reveal done event: {E}");
				Reveal.close();
				return None;
			}
		};
		let Ack = match unsafe { CreateEventW(None, true, false, PCWSTR(AckName.as_ptr())) } {
			Ok(H) => RawHandle::from_handle(H),
			Err(E) => {
				log::warn!("glass: cannot create reveal ack event: {E}");
				Done.close();
				Reveal.close();
				return None;
			}
		};
		let Stop = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
			Ok(H) => RawHandle::from_handle(H),
			Err(E) => {
				log::warn!("glass: cannot create reveal stop event: {E}");
				Ack.close();
				Done.close();
				Reveal.close();
				return None;
			}
		};

		let TimeoutMs = Timeout.as_millis().min(u32::MAX as u128) as u32;
		let Watcher = std::thread::Builder::new()
			.name("fw-glass-reveal-watch".into())
			.spawn(move || {
				let WaitReq = [Stop.as_handle(), Reveal.as_handle()];
				let WaitDone = [Stop.as_handle(), Done.as_handle()];
				loop {
					let R = unsafe { WaitForMultipleObjects(&WaitReq, false, INFINITE) };
					if R == WAIT_OBJECT_0 || R.0 != WAIT_OBJECT_0.0 + 1 {
						break;
					}
					OnEvent(true);
					let Fin = unsafe { WaitForMultipleObjects(&WaitDone, false, TimeoutMs) };
					if Fin == WAIT_OBJECT_0 {
						OnEvent(false);
						break;
					}
					if Fin.0 != WAIT_OBJECT_0.0 + 1 {
						unsafe {
							let _ = ResetEvent(Reveal.as_handle());
						}
					}
					OnEvent(false);
				}
			})
			.ok()?;

		Some(Self { reveal: Reveal, done: Done, ack: Ack, stop: Stop, watcher: Some(Watcher) })

	}

	pub(super) fn set_acknowledged(&self, On: bool) {
		unsafe {
			let _ = if On { SetEvent(self.ack.as_handle()) } else { ResetEvent(self.ack.as_handle()) };
		}
	}
}

impl Drop for AffinityReveal {
	fn drop(&mut self) {

		unsafe {
			let _ = SetEvent(self.stop.as_handle());
		}
		if let Some(Watcher) = self.watcher.take() {
			let _ = Watcher.join();
		}
		unsafe {
			let _ = ResetEvent(self.ack.as_handle());
		}
		self.stop.close();
		self.ack.close();
		self.done.close();
		self.reveal.close();

	}
}

pub struct RevealGuard {
	reveal: Option<RawHandle>,
	done: Option<RawHandle>,
	mutex: Option<RawHandle>,
}

impl RevealGuard {
	fn noop() -> Self {
		Self { reveal: None, done: None, mutex: None }
	}
}

impl Drop for RevealGuard {
	fn drop(&mut self) {

		if let Some(Reveal) = self.reveal.take() {
			unsafe {
				let _ = ResetEvent(Reveal.as_handle());
			}
			Reveal.close();
		}
		if let Some(Done) = self.done.take() {
			unsafe {
				let _ = SetEvent(Done.as_handle());
			}
			Done.close();
			super::send_if_running(super::Cmd::RevealEnd);
		}
		if let Some(Mutex) = self.mutex.take() {
			unsafe {
				let _ = ReleaseMutex(Mutex.as_handle());
			}
			Mutex.close();
		}

	}
}

fn open_ack_handles(Pids: impl IntoIterator<Item = u32>) -> Vec<RawHandle> {

	let mut Out = Vec::new();
	for Pid in Pids {
		if Out.len() >= 64usize {
			break;
		}
		let Name = ack_event_name(Pid);
		if let Ok(H) = unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(Name.as_ptr())) } {
			Out.push(RawHandle::from_handle(H));
		}
	}
	Out

}

fn close_handles(Handles: Vec<RawHandle>) {
	for H in Handles {
		H.close();
	}
}

pub fn reveal_for_capture() -> RevealGuard {

	let InitialPids = super::crossproc::marked_pids();
	if InitialPids.is_empty() {
		return RevealGuard::noop();
	}
	let Probe = open_ack_handles(InitialPids);
	let AnyAffinity = !Probe.is_empty();
	close_handles(Probe);
	if !AnyAffinity {
		return RevealGuard::noop();
	}

	let LockName = wide_z("Local\\foldwick.glass.reveal.lock.v1");
	let Ok(MutexH) = (unsafe { CreateMutexW(None, false, PCWSTR(LockName.as_ptr())) }) else {
		return RevealGuard::noop();
	};
	let Mutex = RawHandle::from_handle(MutexH);
	let LockWait = unsafe { WaitForSingleObject(Mutex.as_handle(), 500) };
	if LockWait != WAIT_OBJECT_0 && LockWait != WAIT_ABANDONED {
		Mutex.close();
		return RevealGuard::noop();
	}

	let AckHandles = open_ack_handles(super::crossproc::marked_pids());
	if AckHandles.is_empty() {
		unsafe {
			let _ = ReleaseMutex(Mutex.as_handle());
		}
		Mutex.close();
		return RevealGuard::noop();
	}

	let SettleStart = Instant::now();
	while SettleStart.elapsed() < Duration::from_millis(100) {
		let StillSet = AckHandles.iter().any(|H| unsafe { WaitForSingleObject(H.as_handle(), 0) == WAIT_OBJECT_0 });
		if !StillSet {
			break;
		}
		std::thread::sleep(Duration::from_millis(5));
	}

	let DoneName = wide_z("Local\\foldwick.glass.reveal.done.v1");
	let Ok(DoneH) = (unsafe { CreateEventW(None, true, false, PCWSTR(DoneName.as_ptr())) }) else {
		close_handles(AckHandles);
		unsafe {
			let _ = ReleaseMutex(Mutex.as_handle());
		}
		Mutex.close();
		return RevealGuard::noop();
	};
	let Done = RawHandle::from_handle(DoneH);

	let RevealName = wide_z("Local\\foldwick.glass.reveal.v1");
	let Ok(RevealH) = (unsafe { CreateEventW(None, true, false, PCWSTR(RevealName.as_ptr())) }) else {
		close_handles(AckHandles);
		Done.close();
		unsafe {
			let _ = ReleaseMutex(Mutex.as_handle());
		}
		Mutex.close();
		return RevealGuard::noop();
	};
	let Reveal = RawHandle::from_handle(RevealH);

	unsafe {
		let _ = ResetEvent(Done.as_handle());
	}
	if unsafe { SetEvent(Reveal.as_handle()) }.is_err() {
		close_handles(AckHandles);
		Reveal.close();
		Done.close();
		unsafe {
			let _ = ReleaseMutex(Mutex.as_handle());
		}
		Mutex.close();
		return RevealGuard::noop();
	}
	super::send_if_running(super::Cmd::RevealStart);

	let RawAcks: Vec<HANDLE> = AckHandles.iter().map(|H| H.as_handle()).collect();
	let _ = unsafe { WaitForMultipleObjects(&RawAcks, true, 250) };
	close_handles(AckHandles);

	unsafe {
		let _ = DwmFlush();
		let _ = DwmFlush();
	}

	RevealGuard { reveal: Some(Reveal), done: Some(Done), mutex: Some(Mutex) }

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::mpsc;

	fn unique_names(Tag: &str) -> (Vec<u16>, Vec<u16>, Vec<u16>) {

		let Pid = unsafe { GetCurrentProcessId() };
		let Suffix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_nanos()).unwrap_or(1);
		(
			wide_z(&format!("Local\\foldwick.glass.test.{Tag}.reveal.{Pid}.{Suffix}")),
			wide_z(&format!("Local\\foldwick.glass.test.{Tag}.done.{Pid}.{Suffix}")),
			wide_z(&format!("Local\\foldwick.glass.test.{Tag}.ack.{Pid}.{Suffix}")),
		)

	}

	#[test]
	fn watcher_wakes_on_reveal_and_ends_immediately_on_done() {

		let (RevealName, DoneName, AckName) = unique_names("ok");
		let (Tx, Rx) = mpsc::channel();
		let State = AffinityReveal::start_with_names(&RevealName, &DoneName, &AckName, Duration::from_secs(2), move |Start| {
			let _ = Tx.send(Start);
		})
		.expect("start affinity reveal");

		assert!(Rx.recv_timeout(Duration::from_millis(40)).is_err());

		let Req = RawHandle::from_handle(unsafe { CreateEventW(None, true, false, PCWSTR(RevealName.as_ptr())) }.expect("reveal"));
		let Done = RawHandle::from_handle(unsafe { CreateEventW(None, true, false, PCWSTR(DoneName.as_ptr())) }.expect("done"));
		let Ack = RawHandle::from_handle(unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(AckName.as_ptr())) }.expect("ack"));

		unsafe {
			let _ = ResetEvent(Done.as_handle());
			SetEvent(Req.as_handle()).expect("signal reveal");
		}
		assert_eq!(Rx.recv_timeout(Duration::from_millis(200)), Ok(true));

		State.set_acknowledged(true);
		assert_eq!(unsafe { WaitForSingleObject(Ack.as_handle(), 100) }, WAIT_OBJECT_0);

		let T0 = Instant::now();
		unsafe {
			ResetEvent(Req.as_handle()).expect("reset reveal");
			SetEvent(Done.as_handle()).expect("signal done");
		}
		assert_eq!(Rx.recv_timeout(Duration::from_millis(200)), Ok(false));
		assert!(T0.elapsed() < Duration::from_millis(150), "end notification must wake immediately, not wait for timeout");

		State.set_acknowledged(false);
		assert_ne!(unsafe { WaitForSingleObject(Ack.as_handle(), 0) }, WAIT_OBJECT_0);

		Ack.close();
		Done.close();
		Req.close();

	}

	#[test]
	fn watcher_times_out_and_clears_stuck_request() {

		let (RevealName, DoneName, AckName) = unique_names("timeout");
		let (Tx, Rx) = mpsc::channel();
		let _state = AffinityReveal::start_with_names(&RevealName, &DoneName, &AckName, Duration::from_millis(80), move |Start| {
			let _ = Tx.send(Start);
		})
		.expect("start affinity reveal");

		let Req = RawHandle::from_handle(unsafe { CreateEventW(None, true, false, PCWSTR(RevealName.as_ptr())) }.expect("reveal"));
		unsafe {
			SetEvent(Req.as_handle()).expect("signal reveal");
		}
		assert_eq!(Rx.recv_timeout(Duration::from_millis(200)), Ok(true));
		assert_eq!(Rx.recv_timeout(Duration::from_millis(300)), Ok(false));
		assert_ne!(unsafe { WaitForSingleObject(Req.as_handle(), 0) }, WAIT_OBJECT_0, "timed-out reveal event must be cleared");
		assert!(Rx.recv_timeout(Duration::from_millis(50)).is_err());

		Req.close();

	}

	#[test]
	fn reveal_for_capture_completes_without_blocking() {

		let Guard = reveal_for_capture();
		drop(Guard);

	}
}
