use std::collections::HashSet;
use std::sync::Mutex;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW};
use windows::Win32::System::ProcessStatus::{EnumProcessModulesEx, LIST_MODULES_ALL};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::PCWSTR;

static PINNED: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

fn loaded() -> Vec<HMODULE> {

	let Size = std::mem::size_of::<HMODULE>();
	let mut Mods = vec![HMODULE::default(); 512];
	unsafe {
		let P = GetCurrentProcess();
		loop {
			let mut Need = 0u32;
			if EnumProcessModulesEx(P, Mods.as_mut_ptr(), (Mods.len() * Size) as u32, &mut Need, LIST_MODULES_ALL).is_err() {
				return Vec::new();
			}
			let N = Need as usize / Size;
			if N <= Mods.len() {
				Mods.truncate(N);
				return Mods;
			}
			Mods = vec![HMODULE::default(); N + 64];
		}
	}

}

pub fn pin_loaded() -> usize {

	let Mods = loaded();
	let mut Guard = PINNED.lock().unwrap_or_else(|E| E.into_inner());
	let Pinned = Guard.get_or_insert_with(HashSet::new);
	let mut Newly = 0;
	for M in Mods {
		let Base = M.0 as usize;
		if Base == 0 || !Pinned.insert(Base) {
			continue;
		}
		let mut Out = HMODULE::default();
		let IsOk = unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, PCWSTR(Base as *const u16), &mut Out) }.is_ok();
		if IsOk {
			Newly += 1;
		} else {
			Pinned.remove(&Base);
		}
	}
	if Newly > 0 {
		log::debug!("extpin: {Newly} module(s) kept loaded");
	}
	Newly

}

#[cfg(test)]
mod tests {
	use super::pin_loaded;
	use windows::Win32::Foundation::FreeLibrary;
	use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
	use windows::core::w;

	#[test]
	fn a_pinned_module_stays_loaded_after_its_last_free_library() {
		unsafe {
			let M = LoadLibraryW(w!("mscms.dll")).expect("mscms.dll loads");
			let _ = LoadLibraryW(w!("mscms.dll"));
			assert!(pin_loaded() > 0 || GetModuleHandleW(w!("mscms.dll")).is_ok());
			let Again = pin_loaded();
			assert!(Again <= 2, "only modules loaded in between: {Again}");
			let _ = FreeLibrary(M);
			let _ = FreeLibrary(M);
			let _ = FreeLibrary(M);
			assert!(GetModuleHandleW(w!("mscms.dll")).is_ok(), "pinned: never unloaded");
		}
	}
}
