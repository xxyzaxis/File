use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdType,
	GetFinalPathNameByHandleW, OPEN_EXISTING, OpenFileById, FILE_NAME_NORMALIZED,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, READ_USN_JOURNAL_DATA_V1, USN_JOURNAL_DATA_V0, USN_RECORD_V2};
use windows::core::PCWSTR;

fn wide(S: &str) -> Vec<u16> {
	S.encode_utf16().chain([0]).collect()
}

fn main() {

	let Root = std::env::args().nth(1).unwrap_or_else(|| "C:\\".into());
	let W = wide(&Root);
	let H = unsafe { CreateFileW(PCWSTR(W.as_ptr()), FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None) };
	let H = match H {
		Ok(H) => H,
		Err(E) => return println!("open root: {E}"),
	};
	let mut Jd = USN_JOURNAL_DATA_V0::default();
	let mut Got = 0u32;
	let Q = unsafe { DeviceIoControl(H, FSCTL_QUERY_USN_JOURNAL, None, 0, Some(&mut Jd as *mut _ as *mut _), std::mem::size_of_val(&Jd) as u32, Some(&mut Got), None) };
	match Q {
		Ok(()) => println!("journal id {:x}, first usn {}, next usn {}", Jd.UsnJournalID, Jd.FirstUsn, Jd.NextUsn),
		Err(E) => return println!("query journal: {E}"),
	}
	let Start = (Jd.NextUsn - (1 << 20)).max(Jd.FirstUsn);
	let Start = if std::env::args().nth(2).is_some() { Jd.FirstUsn } else { Start };
	let mut Rd = READ_USN_JOURNAL_DATA_V1 { StartUsn: Start, ReasonMask: 0xFFFF_FFFF, ReturnOnlyOnClose: 0, Timeout: 0, BytesToWaitFor: 0, UsnJournalID: Jd.UsnJournalID, MinMajorVersion: 2, MaxMajorVersion: 2 };
	let mut Buf = vec![0u8; 1 << 16];
	let T = std::time::Instant::now();
	let (mut Records, mut Parents) = (0usize, std::collections::HashSet::new());
	let mut Sample = None;
	loop {
		let R = unsafe {
			DeviceIoControl(H, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, Some(&Rd as *const _ as *const _), std::mem::size_of_val(&Rd) as u32, Some(Buf.as_mut_ptr() as *mut _), Buf.len() as u32, Some(&mut Got), None)
		};
		if let Err(E) = R {
			println!("read journal: {E}");
			break;
		}
		if Got <= 8 {
			break;
		}
		let Next = i64::from_le_bytes(Buf[..8].try_into().unwrap());
		let mut Off = 8usize;
		while Off < Got as usize {
			let Rec = unsafe { &*(Buf.as_ptr().add(Off) as *const USN_RECORD_V2) };
			if Rec.RecordLength == 0 {
				break;
			}
			if Rec.MajorVersion == 2 {
				Records += 1;
				Parents.insert(Rec.ParentFileReferenceNumber);
				if Sample.is_none() {
					let Name = unsafe { std::slice::from_raw_parts(Buf.as_ptr().add(Off + Rec.FileNameOffset as usize) as *const u16, Rec.FileNameLength as usize / 2) };
					Sample = Some((String::from_utf16_lossy(Name), Rec.ParentFileReferenceNumber));
				}
			}
			Off += Rec.RecordLength as usize;
		}
		Rd.StartUsn = Next;
		if Next >= Jd.NextUsn {
			break;
		}
	}
	println!("{Records} records, {} folders touched, read in {:.1} ms", Parents.len(), T.elapsed().as_secs_f64() * 1000.0);
	if let Some((Name, Parent)) = Sample {
		let Desc = FILE_ID_DESCRIPTOR { dwSize: std::mem::size_of::<FILE_ID_DESCRIPTOR>() as u32, Type: FileIdType, Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: Parent as i64 } };
		match unsafe { OpenFileById(H, &Desc, FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, FILE_FLAG_BACKUP_SEMANTICS) } {
			Ok(Ph) => {
				let mut P = [0u16; 1024];
				let N = unsafe { GetFinalPathNameByHandleW(Ph, &mut P, FILE_NAME_NORMALIZED) };
				println!("sample: {Name} in {}", String::from_utf16_lossy(&P[..N as usize]));
				unsafe {
					let _ = CloseHandle(Ph);
				}
			}
			Err(E) => println!("sample: {Name}, parent not resolved: {E}"),
		}
	}
	unsafe {
		let _ = CloseHandle(HANDLE(H.0));
	}

}
