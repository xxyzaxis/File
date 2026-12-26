use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
	IShellFolder, IShellIconOverlay, OI_DEFAULT, SHBindToObject, SHGetImageList, SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE, SHIL_SMALL,
	SHParseDisplayName,
};
use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
use windows::core::{Interface, PCWSTR};

use crate::thumbs::Bgra;

type Job = Box<dyn FnOnce() + Send>;

fn worker() -> &'static Mutex<mpsc::Sender<Job>> {

	static WORKER: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
	WORKER.get_or_init(|| {
		let (Tx, Rx) = mpsc::channel::<Job>();
		let _ = std::thread::Builder::new().name("overlays".into()).spawn(move || {
			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			}
			for Job in Rx {
				Job();
			}
		});
		Mutex::new(Tx)
	})

}

fn on_worker<R: Send + 'static>(F: impl FnOnce() -> R + Send + 'static) -> Option<R> {

	let (Tx, Rx) = mpsc::sync_channel(1);
	worker()
		.lock()
		.send(Box::new(move || {
			let _ = Tx.send(F());
		}))
		.ok()?;
	Rx.recv().ok()

}

fn wide(S: &std::ffi::OsStr) -> Vec<u16> {
	S.encode_wide().chain(std::iter::once(0)).collect()
}

pub(crate) struct Pidl(pub(crate) *mut ITEMIDLIST);

impl Drop for Pidl {
	fn drop(&mut self) {
		if !self.0.is_null() {
			unsafe { CoTaskMemFree(Some(self.0 as *const _)) }
		}
	}
}

fn overlay_folder(Dir: &Path) -> Option<(IShellFolder, IShellIconOverlay)> {

	let W = wide(Dir.as_os_str());
	let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
	unsafe { SHParseDisplayName(PCWSTR(W.as_ptr()), None, &mut pidl, 0, None).ok()? };
	let pidl = Pidl(pidl);
	let Folder: IShellFolder = unsafe { SHBindToObject(None, pidl.0, None).ok()? };
	let Overlay = Folder.cast::<IShellIconOverlay>().ok()?;
	Some((Folder, Overlay))

}

pub fn indexes(Dir: &Path, Names: Vec<String>, Cancel: Arc<AtomicBool>) -> Vec<(String, i32)> {

	let Dir = Dir.to_path_buf();
	on_worker(move || {
		let Some((Folder, Overlay)) = overlay_folder(&Dir) else { return Vec::new() };
		let mut Out = Vec::new();
		for Name in Names {
			if Cancel.load(Ordering::Relaxed) {
				break;
			}
			let mut W = wide(std::ffi::OsStr::new(&Name));
			let mut Child: *mut ITEMIDLIST = std::ptr::null_mut();
			if unsafe { Folder.ParseDisplayName(windows::Win32::Foundation::HWND::default(), None, windows::core::PWSTR(W.as_mut_ptr()), None, &mut Child, std::ptr::null_mut()) }.is_err() {
				continue;
			}
			let Child = Pidl(Child);
			let mut Index = OI_DEFAULT as i32;
			if unsafe { Overlay.GetOverlayIconIndex(Child.0, &mut Index) }.is_ok() && Index > 0 {
				Out.push((Name, Index));
			}
		}
		Out
	})
	.unwrap_or_default()

}

pub fn picture(Index: i32, Px: u32) -> Option<Bgra> {

	let List = match Px {
		0..=16 => SHIL_SMALL,
		17..=32 => SHIL_LARGE,
		33..=48 => SHIL_EXTRALARGE,
		_ => SHIL_JUMBO,
	};
	on_worker(move || {
		unsafe {
			let Il: IImageList = SHGetImageList(List as i32).ok()?;
			let Icon = Il.GetIcon(Index, ILD_TRANSPARENT.0).ok()?;
			let B = crate::dock::icons::hicon_to_bgra(Icon);
			let _ = DestroyIcon(Icon);
			B
		}
	})
	.flatten()

}
