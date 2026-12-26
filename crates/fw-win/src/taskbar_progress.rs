use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{ITaskbarList3, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
	None,
	Busy,
	Normal(f32),
	Paused(f32),
	Error(f32),
}

thread_local! {
	static LIST: Option<ITaskbarList3> = unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok().filter(|l| l.HrInit().is_ok()) };
}

pub fn set(Hwnd: isize, state: State) {
	LIST.with(|L| {
		let Some(L) = L else { return };
		let H = HWND(Hwnd as *mut _);
		unsafe {
			let (Flag, Value) = match state {
				State::None => (TBPF_NOPROGRESS, None),
				State::Busy => (TBPF_INDETERMINATE, None),
				State::Normal(V) => (TBPF_NORMAL, Some(V)),
				State::Paused(V) => (TBPF_PAUSED, Some(V)),
				State::Error(V) => (TBPF_ERROR, Some(V)),
			};
			if let Some(V) = Value {
				let _ = L.SetProgressValue(H, (V.clamp(0.0, 1.0) * 1000.0) as u64, 1000);
			}
			let _ = L.SetProgressState(H, Flag);
		}
	});
}
