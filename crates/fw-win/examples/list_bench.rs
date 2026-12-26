use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use windows::Win32::Foundation::{CloseHandle, GENERIC_READ};
use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FULL_DIR_INFO, FILE_SHARE_DELETE,
	FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo, FileFullDirectoryRestartInfo, FindClose, FindExInfoBasic, FindExSearchNameMatch,
	FindFirstFileExW, FindNextFileW, FIND_FIRST_EX_LARGE_FETCH, GetFileInformationByHandleEx, OPEN_EXISTING, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

fn wide(P: &Path) -> Vec<u16> {
	P.as_os_str().encode_wide().chain([0]).collect()
}

#[derive(Default, Debug)]
struct T {
	dirs: u64,
	files: u64,
	bytes: u64,
}

fn find_walk(Dir: &Path, t: &mut T) {

	let mut Pat = wide(&Dir.join("*"));
	let mut D = WIN32_FIND_DATAW::default();
	let Ok(H) = (unsafe { FindFirstFileExW(PCWSTR(Pat.as_mut_ptr()), FindExInfoBasic, &mut D as *mut _ as *mut _, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH) }) else {
		return;
	};
	let mut Subs = Vec::new();
	loop {
		let N = &D.cFileName;
		let Dot = N[0] == 46 && (N[1] == 0 || (N[1] == 46 && N[2] == 0));
		if !Dot && D.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
			if D.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
				let Len = N.iter().position(|&C| C == 0).unwrap_or(N.len());
				Subs.push(Dir.join(String::from_utf16_lossy(&N[..Len])));
			} else {
				t.files += 1;
				t.bytes += ((D.nFileSizeHigh as u64) << 32) | D.nFileSizeLow as u64;
			}
		}
		if unsafe { FindNextFileW(H, &mut D) }.is_err() {
			break;
		}
	}
	let _ = unsafe { FindClose(H) };
	for S in Subs {
		t.dirs += 1;
		find_walk(&S, t);
	}

}

fn info_walk(Dir: &Path, t: &mut T, Buf: &mut Vec<u64>) {

	let P = wide(Dir);
	let Ok(H) = (unsafe {
		CreateFileW(PCWSTR(P.as_ptr()), GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None)
	}) else {
		return;
	};
	let mut Subs = Vec::new();
	let mut First = true;
	loop {
		let Class = if First { FileFullDirectoryRestartInfo } else { FileFullDirectoryInfo };
		First = false;
		if unsafe { GetFileInformationByHandleEx(H, Class, Buf.as_mut_ptr() as *mut _, (Buf.len() * 8) as u32) }.is_err() {
			break;
		}
		let Base = Buf.as_ptr() as *const u8;
		let mut Off = 0usize;
		loop {
			let E = unsafe { &*(Base.add(Off) as *const FILE_FULL_DIR_INFO) };
			let Name = unsafe { std::slice::from_raw_parts(E.FileName.as_ptr(), E.FileNameLength as usize / 2) };
			let Dot = Name == [46] || Name == [46, 46];
			if !Dot && E.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
				if E.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
					Subs.push(Dir.join(String::from_utf16_lossy(Name)));
				} else {
					t.files += 1;
					t.bytes += E.EndOfFile as u64;
				}
			}
			if E.NextEntryOffset == 0 {
				break;
			}
			Off += E.NextEntryOffset as usize;
		}
	}
	let _ = unsafe { CloseHandle(H) };
	for S in Subs {
		t.dirs += 1;
		info_walk(&S, t, Buf);
	}

}

fn main() {

	let Dir = PathBuf::from(std::env::args().nth(1).expect("dir"));
	for Round in 0..2 {
		let T0 = Instant::now();
		let mut A = T::default();
		find_walk(&Dir, &mut A);
		println!("round {Round} FindFirstFileExW        {:>8.0?} {A:?}", T0.elapsed());
		for Kb in [64usize, 256, 1024] {
			let mut Buf = vec![0u64; Kb * 1024 / 8];
			let T0 = Instant::now();
			let mut B = T::default();
			info_walk(&Dir, &mut B, &mut Buf);
			println!("round {Round} FileFullDirInfo {Kb:>4} KB {:>8.0?} {B:?}", T0.elapsed());
		}
	}

}
