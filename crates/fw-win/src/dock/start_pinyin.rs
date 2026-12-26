use std::ffi::c_void;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{s, w};

type Open = unsafe extern "C" fn(*const u16, i32, i32, *const u16, i32, *mut c_void, *mut i32) -> *mut c_void;
type Convert = unsafe extern "C" fn(*const c_void, *mut u16, *mut i32, i32, i32, *mut i32, *mut i32);
type Close = unsafe extern "C" fn(*mut c_void);

struct Library(HMODULE);

impl Drop for Library {
	fn drop(&mut self) {
		let _ = unsafe { FreeLibrary(self.0) };
	}
}

pub(super) struct Pinyin {
	handle: *mut c_void,
	convert: Convert,
	close: Close,
	_library: Library,
}

impl Pinyin {
	pub(super) fn new() -> Option<Self> {
		[w!("icu.dll"), w!("icuin.dll")].into_iter().find_map(|Dll| unsafe {
			let library = Library(LoadLibraryExW(Dll, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?);
			let open: Open = std::mem::transmute(GetProcAddress(library.0, s!("utrans_openU"))?);
			let Convert: Convert = std::mem::transmute(GetProcAddress(library.0, s!("utrans_transUChars"))?);
			let Close: Close = std::mem::transmute(GetProcAddress(library.0, s!("utrans_close"))?);
			let Id: Vec<u16> = "Han-Latin; Latin-ASCII".encode_utf16().collect();
			let mut Error = 0;
			let Handle = open(Id.as_ptr(), Id.len() as i32, 0, std::ptr::null(), 0, std::ptr::null_mut(), &mut Error);
			if Handle.is_null() {
				return None;
			}
			let Pinyin = Self { handle: Handle, convert: Convert, close: Close, _library: library };
			(Error <= 0).then_some(Pinyin)
		})
	}

	pub(super) fn name(&self, Name: &str) -> Option<String> {

		let Name = Name.trim();
		if !Name.chars().next().is_some_and(is_han) {
			return None;
		}
		let mut Buf: Vec<u16> = Name.encode_utf16().collect();
		let mut Len = i32::try_from(Buf.len()).ok()?;
		let Cap = Len.checked_mul(12)?.checked_add(1)?;
		Buf.resize(Cap as usize, 0);
		let (mut Limit, mut Error) = (Len, 0);
		unsafe { (self.convert)(self.handle, Buf.as_mut_ptr(), &mut Len, Cap, 0, &mut Limit, &mut Error) };
		if Error > 0 || !(0..Cap).contains(&Len) {
			return None;
		}
		let Key = String::from_utf16(&Buf[..Len as usize]).ok()?;
		Key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic).then_some(Key)

	}
}

impl Drop for Pinyin {
	fn drop(&mut self) {
		unsafe { (self.close)(self.handle) };
	}
}

fn is_han(c: char) -> bool {
	matches!(c as u32, 0x3007 | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x2fa1f | 0x30000..=0x323af)
}
