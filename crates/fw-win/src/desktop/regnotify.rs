use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Registry::{
	HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, REG_NOTIFY_THREAD_AGNOSTIC, RegCloseKey, RegNotifyChangeKeyValue,
	RegOpenKeyExW,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::PCWSTR;

pub struct RegWatch {
	stop: HANDLE,
	thread: Option<std::thread::JoinHandle<()>>,
}

unsafe impl Send for RegWatch {}

struct Armed {
	key: &'static str,
	hkey: HKEY,
	event: HANDLE,
}

pub fn watch_keys(Keys: &[&'static str], OnChange: Arc<dyn Fn(&'static str) + Send + Sync>) -> RegWatch {
	watch_keys_with(Keys, true, OnChange)
}

fn dispatch(I: usize, Arm: &mut dyn FnMut(usize) -> bool, Call: &mut dyn FnMut(usize)) -> bool {

	let ArmedAgain = Arm(I);
	Call(I);
	ArmedAgain

}

pub fn watch_keys_with(Keys: &[&'static str], Subtree: bool, OnChange: Arc<dyn Fn(&'static str) + Send + Sync>) -> RegWatch {
	watch_hive_keys(&Keys.iter().map(|K| (HKEY_CURRENT_USER, *K)).collect::<Vec<_>>(), Subtree, OnChange)
}

pub fn watch_hive_keys(Keys: &[(HKEY, &'static str)], Subtree: bool, OnChange: Arc<dyn Fn(&'static str) + Send + Sync>) -> RegWatch {

	let Stop = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.unwrap_or_default();
	let Keys: Vec<(isize, &'static str)> = Keys.iter().map(|(H, K)| (H.0 as isize, *K)).collect();
	let StopRaw = Stop.0 as isize;
	let Thread = std::thread::Builder::new()
		.name("fw-regnotify".into())
		.spawn(move || {
			let Stop = HANDLE(StopRaw as *mut _);
			let mut Armed: Vec<Armed> = Vec::new();
			for (Hive, Key) in Keys {
				let W = crate::wide::wide(Key);
				let mut Hkey = HKEY::default();
				if unsafe { RegOpenKeyExW(HKEY(Hive as *mut _), PCWSTR(W.as_ptr()), None, KEY_NOTIFY, &mut Hkey) }.is_err() {
					continue;
				}
				let Ok(Event) = (unsafe { CreateEventW(None, false, false, PCWSTR::null()) }) else {
					unsafe {
						let _ = RegCloseKey(Hkey);
					}
					continue;
				};
				Armed.push(Armed { key: Key, hkey: Hkey, event: Event });
			}
			let Arm = |a: &Armed| unsafe {
				let R = RegNotifyChangeKeyValue(a.hkey, Subtree, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC, Some(a.event), true);
				R.is_ok()
			};
			Armed.retain(|a| Arm(a));
			if !Armed.is_empty() && !Stop.is_invalid() {
				let mut Handles: Vec<HANDLE> = Armed.iter().map(|a| a.event).collect();
				Handles.push(Stop);
				loop {
					let R = unsafe { WaitForMultipleObjects(&Handles, false, INFINITE) };
					let I = R.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
					if I >= Armed.len() {
						break;
					}
					let Key = Armed[I].key;
					let Again = dispatch(I, &mut |I| Arm(&Armed[I]), &mut |_| OnChange(Key));
					if !Again {
						break;
					}
				}
			}
			for a in Armed {
				unsafe {
					let _ = RegCloseKey(a.hkey);
					let _ = CloseHandle(a.event);
				}
			}
		})
		.ok();
	RegWatch { stop: Stop, thread: Thread }

}

impl Drop for RegWatch {
	fn drop(&mut self) {

		if !self.stop.is_invalid() {
			unsafe {
				let _ = SetEvent(self.stop);
			}
		}
		if let Some(T) = self.thread.take() {
			let _ = T.join();
		}
		if !self.stop.is_invalid() {
			unsafe {
				let _ = CloseHandle(self.stop);
			}
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::atomic::{AtomicUsize, Ordering};

	#[test]
	fn starts_and_stops_without_firing() {

		let Hits = Arc::new(AtomicUsize::new(0));
		let H2 = Hits.clone();
		let W = watch_keys(
			&[r"Control Panel\Colors", r"Control Panel\Cursors", r"Software\No\Such\Key\Anywhere"],
			Arc::new(move |_| {
				H2.fetch_add(1, Ordering::Relaxed);
			}),
		);
		std::thread::sleep(std::time::Duration::from_millis(150));
		let T = std::time::Instant::now();
		drop(W);
		assert!(T.elapsed() < std::time::Duration::from_secs(2), "the thread stops promptly");
		assert_eq!(Hits.load(Ordering::Relaxed), 0);

	}

	#[test]
	fn the_key_is_armed_again_before_the_callback_runs() {

		let Log = std::cell::RefCell::new(Vec::new());
		let Again = dispatch(3, &mut |I| { Log.borrow_mut().push(format!("arm {I}")); true }, &mut |I| Log.borrow_mut().push(format!("call {I}")));
		assert!(Again);
		assert_eq!(*Log.borrow(), ["arm 3", "call 3"], "a change made while the callback runs must still be seen");
		let Called = std::cell::Cell::new(false);
		assert!(!dispatch(0, &mut |_| false, &mut |_| Called.set(true)));
		assert!(Called.get());

	}

	#[test]
	fn no_keys_at_all_is_fine() {
		drop(watch_keys(&[], Arc::new(|_| {})));
	}
}
