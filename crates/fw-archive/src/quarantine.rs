use std::fs::{self, File};
use std::io;
use std::path::Path;

use super::zone::Mark;

pub(crate) fn of(Archive: &Path) -> Mark {
	sys::get(Archive).filter(|V| !V.is_empty()).map(Into::into)
}

pub(crate) fn file(mark: &Mark, Made: &File, Mode: Option<u32>) -> Option<u32> {
	match mark {
		Some(V) if !sys::set_open(Made, V) => Mode.map(|M| M & !0o111),
		_ => Mode,
	}
}

pub(crate) fn path(mark: &Mark, Made: &Path) {
	if let Some(V) = mark {
		sys::set(Made, V);
	}
}

pub(crate) fn create_dir_all(mark: &Mark, Dir: &Path) -> io::Result<()> {

	if cfg!(not(target_os = "macos")) || mark.is_none() || Dir.as_os_str().is_empty() || Dir.is_dir() {
		return fs::create_dir_all(Dir);
	}
	if let Some(Up) = Dir.parent() {
		create_dir_all(mark, Up)?;
	}
	match fs::create_dir(Dir) {
		Ok(()) => {
			path(mark, Dir);
			Ok(())
		}
		Err(_) if Dir.is_dir() => Ok(()),
		Err(E) => Err(E),
	}

}

#[cfg(target_os = "macos")]
mod sys {
	use std::ffi::{CStr, CString, c_char, c_int, c_void};
	use std::fs::File;
	use std::os::fd::AsRawFd;
	use std::os::unix::ffi::OsStrExt;
	use std::path::Path;

	const NAME: &CStr = c"com.apple.quarantine";
	const XATTR_NOFOLLOW: c_int = 1;

	unsafe extern "C" {
		fn getxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize, position: u32, options: c_int) -> isize;
		fn setxattr(path: *const c_char, name: *const c_char, value: *const c_void, size: usize, position: u32, options: c_int) -> c_int;
		fn fsetxattr(fd: c_int, name: *const c_char, value: *const c_void, size: usize, position: u32, options: c_int) -> c_int;
	}

	pub(super) fn get(path: &Path) -> Option<Vec<u8>> {

		let path = CString::new(path.as_os_str().as_bytes()).ok()?;
		unsafe {
			let Size = getxattr(path.as_ptr(), NAME.as_ptr(), std::ptr::null_mut(), 0, 0, 0);
			let mut Value = vec![0u8; usize::try_from(Size).ok()?];
			let Size = getxattr(path.as_ptr(), NAME.as_ptr(), Value.as_mut_ptr().cast(), Value.len(), 0, 0);
			Value.truncate(usize::try_from(Size).ok()?);
			Some(Value)
		}

	}

	pub(super) fn set(path: &Path, Value: &[u8]) -> bool {

		let Ok(path) = CString::new(path.as_os_str().as_bytes()) else { return false };
		unsafe { setxattr(path.as_ptr(), NAME.as_ptr(), Value.as_ptr().cast(), Value.len(), 0, XATTR_NOFOLLOW) == 0 }

	}

	pub(super) fn set_open(file: &File, Value: &[u8]) -> bool {
		unsafe { fsetxattr(file.as_raw_fd(), NAME.as_ptr(), Value.as_ptr().cast(), Value.len(), 0, 0) == 0 }
	}
}

#[cfg(not(target_os = "macos"))]
mod sys {
	use std::fs::File;
	use std::path::Path;

	pub(super) fn get(_: &Path) -> Option<Vec<u8>> {
		None
	}

	pub(super) fn set(_: &Path, _: &[u8]) -> bool {
		true
	}

	pub(super) fn set_open(_: &File, _: &[u8]) -> bool {
		true
	}
}
