use std::time::Instant;

use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
	FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{FSCTL_ENUM_USN_DATA, MFT_ENUM_DATA_V0, USN_RECORD_V2};
use windows::core::PCWSTR;

fn try_enum(Label: &str, Path: &str, Access: u32) {

	let W: Vec<u16> = Path.encode_utf16().chain(Some(0)).collect();
	let H = unsafe {
		CreateFileW(
			PCWSTR(W.as_ptr()),
			Access,
			FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
			None,
			OPEN_EXISTING,
			FILE_FLAG_BACKUP_SEMANTICS,
			None,
		)
	};
	let H = match H {
		Ok(H) => H,
		Err(E) => {
			println!("{Label}: open failed: {E}");
			return;
		}
	};
	let mut Med = MFT_ENUM_DATA_V0 {
		StartFileReferenceNumber: 0,
		LowUsn: 0,
		HighUsn: i64::MAX,
	};
	let mut Buf = vec![0u8; 1 << 20];
	let (mut Records, mut Dirs, mut Calls) = (0u64, 0u64, 0u32);
	let T = Instant::now();
	loop {
		let mut Got = 0u32;
		let R = unsafe {
			DeviceIoControl(
				H,
				FSCTL_ENUM_USN_DATA,
				Some(&Med as *const _ as *const _),
				std::mem::size_of_val(&Med) as u32,
				Some(Buf.as_mut_ptr() as *mut _),
				Buf.len() as u32,
				Some(&mut Got),
				None,
			)
		};
		if let Err(E) = R {
			if Calls == 0 {
				println!("{Label}: FSCTL_ENUM_USN_DATA failed: {E}");
			}
			break;
		}
		Calls += 1;
		if Got <= 8 {
			break;
		}
		Med.StartFileReferenceNumber = u64::from_le_bytes(Buf[0..8].try_into().unwrap());
		let mut Off = 8usize;
		while Off + std::mem::size_of::<USN_RECORD_V2>() <= Got as usize {
			let Rec = unsafe { &*(Buf.as_ptr().add(Off) as *const USN_RECORD_V2) };
			if Rec.RecordLength == 0 {
				break;
			}
			Records += 1;
			if Rec.FileAttributes & 0x10 != 0 {
				Dirs += 1;
			}
			Off += Rec.RecordLength as usize;
		}
	}
	if Calls > 0 {
		let S = T.elapsed().as_secs_f64();
		println!(
			"{Label}: {Records} records ({Dirs} folders) in {S:.2} s, {:.0} records/s, {Calls} calls",
			Records as f64 / S.max(0.001)
		);
	}

}

fn main() {

	let Vol = std::env::args().nth(1).unwrap_or_else(|| "C:".into());
	try_enum(
		"root folder handle",
		&format!("{Vol}\\"),
		FILE_READ_ATTRIBUTES.0,
	);
	try_enum(
		"volume handle (attributes)",
		&format!("\\\\.\\{Vol}"),
		FILE_READ_ATTRIBUTES.0,
	);
	try_enum(
		"volume handle (read)",
		&format!("\\\\.\\{Vol}"),
		0x8000_0000,
	);

}
