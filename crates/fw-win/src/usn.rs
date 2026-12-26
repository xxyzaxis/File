use std::collections::HashSet;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, READ_USN_JOURNAL_DATA_V1, USN_JOURNAL_DATA_V0, USN_RECORD_V2};
use windows::core::PCWSTR;

use crate::wide::wide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Journal {
	pub id: u64,
	pub first: i64,
	pub next: i64,
}

struct Handle(HANDLE);

impl Drop for Handle {
	fn drop(&mut self) {
		unsafe {
			let _ = CloseHandle(self.0);
		}
	}
}

fn open(path: &Path) -> Option<Handle> {

	let W = wide(path);
	unsafe { CreateFileW(PCWSTR(W.as_ptr()), FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None) }.ok().map(Handle)

}

pub fn query(path: &Path) -> Option<Journal> {

	let H = open(path)?;
	let mut Jd = USN_JOURNAL_DATA_V0::default();
	let mut Got = 0u32;
	unsafe { DeviceIoControl(H.0, FSCTL_QUERY_USN_JOURNAL, None, 0, Some(&mut Jd as *mut _ as *mut _), std::mem::size_of_val(&Jd) as u32, Some(&mut Got), None) }.ok()?;
	Some(Journal { id: Jd.UsnJournalID, first: Jd.FirstUsn, next: Jd.NextUsn })

}

#[derive(Debug, PartialEq, Eq)]
pub enum Gap {
	Lost,
	Unreadable,
}

pub fn changed_folders(path: &Path, Id: u64, From: i64, Max: usize) -> Result<(HashSet<u64>, i64), Gap> {

	let H = open(path).ok_or(Gap::Unreadable)?;
	let J = {
		let mut Jd = USN_JOURNAL_DATA_V0::default();
		let mut Got = 0u32;
		unsafe { DeviceIoControl(H.0, FSCTL_QUERY_USN_JOURNAL, None, 0, Some(&mut Jd as *mut _ as *mut _), std::mem::size_of_val(&Jd) as u32, Some(&mut Got), None) }.map_err(|_| Gap::Unreadable)?;
		Journal { id: Jd.UsnJournalID, first: Jd.FirstUsn, next: Jd.NextUsn }
	};
	if J.id != Id || From < J.first || From > J.next {
		return Err(Gap::Lost);
	}
	let mut Req = READ_USN_JOURNAL_DATA_V1 { StartUsn: From, ReasonMask: u32::MAX, ReturnOnlyOnClose: 0, Timeout: 0, BytesToWaitFor: 0, UsnJournalID: Id, MinMajorVersion: 2, MaxMajorVersion: 2 };
	let mut Buf = vec![0u8; 1 << 16];
	let mut Folders = HashSet::new();
	let mut At = From;
	while At < J.next {
		let mut Got = 0u32;
		let R = unsafe {
			DeviceIoControl(H.0, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, Some(&Req as *const _ as *const _), std::mem::size_of_val(&Req) as u32, Some(Buf.as_mut_ptr() as *mut _), Buf.len() as u32, Some(&mut Got), None)
		};
		if R.is_err() {
			return Err(match query(path) {
				Some(Now) if Now.id == Id && At >= Now.first => Gap::Unreadable,
				_ => Gap::Lost,
			});
		}
		if Got < 8 {
			break;
		}
		let Next = i64::from_le_bytes(Buf[..8].try_into().unwrap());
		let mut Off = 8usize;
		while Off + std::mem::size_of::<USN_RECORD_V2>() <= Got as usize {
			let Rec: USN_RECORD_V2 = unsafe { std::ptr::read_unaligned(Buf.as_ptr().add(Off) as *const USN_RECORD_V2) };
			if Rec.RecordLength == 0 {
				break;
			}
			if Rec.MajorVersion == 2 {
				Folders.insert(Rec.ParentFileReferenceNumber);
				if Folders.len() > Max {
					return Err(Gap::Lost);
				}
			}
			Off += Rec.RecordLength as usize;
		}
		if Next <= At {
			break;
		}
		At = Next;
		Req.StartUsn = Next;
	}
	Ok((Folders, At))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_new_file_shows_up_as_a_changed_folder() {

		let Dir = std::env::temp_dir().join(format!("fw-usn-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Some(J) = query(&Dir) else {
			eprintln!("no change journal on this volume, skipped");
			return;
		};
		std::fs::write(Dir.join("a.txt"), b"x").unwrap();
		let (Folders, Next) = changed_folders(&Dir, J.id, J.next, 100_000).unwrap();
		assert!(Next >= J.next);
		assert!(Folders.contains(&crate::usn::file_id(&Dir).unwrap()), "the temp folder is among the changed ones");
		assert_eq!(changed_folders(&Dir, J.id ^ 1, J.next, 10).unwrap_err(), Gap::Lost);
		std::fs::remove_dir_all(&Dir).unwrap();

	}
}

pub fn file_id(path: &Path) -> Option<u64> {

	use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
	let H = open(path)?;
	let mut Info = BY_HANDLE_FILE_INFORMATION::default();
	unsafe { GetFileInformationByHandle(H.0, &mut Info) }.ok()?;
	Some(((Info.nFileIndexHigh as u64) << 32) | Info.nFileIndexLow as u64)

}
