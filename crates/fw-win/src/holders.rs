use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{FILE_NAME_NORMALIZED, FILE_TYPE_DISK, GetFileType, GetFinalPathNameByHandleW, QueryDosDeviceW};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};

#[link(name = "ntdll")]
unsafe extern "system" {
	fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, returned: *mut u32) -> i32;
	fn NtQueryObject(handle: *mut c_void, class: u32, info: *mut c_void, len: u32, returned: *mut u32) -> i32;
}

const TOO_SMALL: i32 = 0xC000_0004u32 as i32;

#[repr(C)]
struct Entry {
	object: *mut c_void,
	process: usize,
	handle: usize,
	access: u32,
	trace: u16,
	kind: u16,
	attributes: u32,
	reserved: u32,
}

const OURS: [&str; 4] = ["foldwick.exe", "directlook.exe", "foldwick-shellguard.exe", "hyperdownload.exe"];

fn skipped(Access: u32) -> bool {
	matches!(Access, 0x0012_019f | 0x001a_019f | 0x0012_0189 | 0x0010_0000)
}

pub fn own_handles_on(Letter: char) -> Vec<String> {

	let Prefix = format!(r"\\?\{}:", Letter.to_ascii_uppercase());
	handles_of(&processes(true), &Prefix, volume_device(Letter).as_deref()).0

}

pub fn all_handles_on(Letter: char) -> (Vec<String>, Vec<String>) {

	let Prefix = format!(r"\\?\{}:", Letter.to_ascii_uppercase());
	handles_of(&processes(false), &Prefix, volume_device(Letter).as_deref())

}

fn volume_device(Letter: char) -> Option<String> {

	let Name = crate::wide::wide(format!("{}:", Letter.to_ascii_uppercase()));
	let mut Buf = [0u16; 512];
	let N = unsafe { QueryDosDeviceW(windows::core::PCWSTR(Name.as_ptr()), Some(&mut Buf)) } as usize;
	(N > 0).then(|| crate::wide::from_wide(&Buf))

}

fn object_name(H: HANDLE) -> Option<String> {

	let mut Buf = vec![0u16; 2048];
	let mut Got = 0u32;
	let Status = unsafe { NtQueryObject(H.0, 1u32, Buf.as_mut_ptr() as *mut c_void, (Buf.len() * 2) as u32, &mut Got) };
	if Status < 0 {
		return None;
	}
	let Bytes = Buf[0] as usize;
	let First = 16 / 2;
	(Bytes > 0 && First + Bytes / 2 <= Buf.len()).then(|| String::from_utf16_lossy(&Buf[First..First + Bytes / 2]))

}

fn processes(Ours: bool) -> Vec<(u32, String)> {

	let mut Out = Vec::new();
	unsafe {
		let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Out };
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More {
			let Name = crate::wide::from_wide(&E.szExeFile);
			if !Ours || OURS.iter().any(|O| Name.eq_ignore_ascii_case(O)) {
				Out.push((E.th32ProcessID, Name));
			}
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
	}
	Out

}

pub(crate) fn handles_of(Processes: &[(u32, String)], Prefix: &str, Device: Option<&str>) -> (Vec<String>, Vec<String>) {

	let mut Lines = Vec::new();
	let mut Closed = Vec::new();
	if Processes.is_empty() {
		return (Lines, Closed);
	}
	let Some(Table) = handle_table() else { return (Lines, Closed) };
	let Count = unsafe { *(Table.as_ptr() as *const usize) };
	let First = 2 * std::mem::size_of::<usize>();
	let Size = std::mem::size_of::<Entry>();
	let Count = Count.min((Table.len().saturating_sub(First)) / Size);
	let Prefix = Prefix.to_lowercase();
	let Me = unsafe { GetCurrentProcess() };
	for (Pid, Name) in Processes {
		let Ok(Process) = (unsafe { OpenProcess(PROCESS_DUP_HANDLE, false, *Pid) }) else {
			Closed.push(format!("{Name} ({Pid})"));
			continue;
		};
		for I in 0..Count {
			let E = unsafe { std::ptr::read_unaligned(Table.as_ptr().add(First + I * Size) as *const Entry) };
			if E.process != *Pid as usize || skipped(E.access) {
				continue;
			}
			let mut Copy = HANDLE::default();
			if unsafe { DuplicateHandle(Process, HANDLE(E.handle as *mut c_void), Me, &mut Copy, 0, false, DUPLICATE_SAME_ACCESS) }.is_err() {
				continue;
			}
			unsafe {
				if GetFileType(Copy) == FILE_TYPE_DISK {
					let mut Buf = [0u16; 1024];
					let N = GetFinalPathNameByHandleW(Copy, &mut Buf, FILE_NAME_NORMALIZED) as usize;
					if N > 0 && N < Buf.len() {
						let Path = String::from_utf16_lossy(&Buf[..N]);
						if Path.to_lowercase().starts_with(&Prefix) {
							Lines.push(format!("{Name} ({Pid}): {Path} [{}]", what(E.access)));
						}
					} else if N == 0
						&& let Some(Device) = Device
						&& object_name(Copy).is_some_and(|O| O.eq_ignore_ascii_case(Device))
					{
						Lines.push(format!("{Name} ({Pid}): the volume itself, opened as a device [access {:#010x}]", E.access));
					}
				}
				let _ = CloseHandle(Copy);
			}
		}
		unsafe {
			let _ = CloseHandle(Process);
		}
	}
	(Lines, Closed)

}

fn what(Access: u32) -> String {

	let Kind = match Access {
		0x0010_0020 => "a working directory or a folder passed through",
		0x0010_0081 => "a folder being watched or listed",
		0x0010_0080 => "attributes only (the removal watch, or the index's hold on a drive)",
		a if a & 0x0000_0002 != 0 || a & 0x4000_0000 != 0 => "a file open for writing",
		a if a & 0x0000_0001 != 0 || a & 0x8000_0000 != 0 => "a file or folder open for reading",
		_ => "open",
	};
	format!("{Kind}, access {Access:#010x}")

}

fn handle_table() -> Option<Vec<u8>> {

	let mut Len = 4usize << 20;
	for _ in 0..8 {
		let mut Buf = vec![0u8; Len];
		let mut Needed = 0u32;
		let Status = unsafe { NtQuerySystemInformation(64u32, Buf.as_mut_ptr() as *mut c_void, Len as u32, &mut Needed) };
		if Status == TOO_SMALL {
			Len = (Needed as usize + (1 << 20)).max(Len * 2);
			continue;
		}
		return (Status >= 0).then_some(Buf);
	}
	None

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_folder_this_process_holds_open_is_listed() {

		let Dir = std::env::temp_dir().join(format!("fw-holders-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("held.txt");
		std::fs::write(&File, b"x").unwrap();
		let Held = std::fs::File::open(&File).unwrap();
		let Me = [(std::process::id(), "this test".to_string())];
		let Prefix = format!(r"\\?\{}", std::fs::canonicalize(&Dir).unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
		let (Lines, _) = handles_of(&Me, &Prefix, None);
		assert!(Lines.iter().any(|l| l.starts_with("this test (") && l.to_lowercase().contains("held.txt")), "{Lines:?}");
		drop(Held);
		let (Lines, _) = handles_of(&Me, &Prefix, None);
		assert!(!Lines.iter().any(|l| l.to_lowercase().contains("held.txt")), "{Lines:?}");
		assert!(handles_of(&Me, r"\\?\Q:\no such place", None).0.is_empty());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_volume_opened_as_a_device_is_listed_too() {

		let Letter = std::env::temp_dir().to_string_lossy().chars().next().unwrap();
		let Device = volume_device(Letter).expect("the temp folder's drive has a device name");
		assert!(Device.starts_with(r"\Device\"), "{Device}");
		use std::os::windows::fs::OpenOptionsExt;
		let Ok(Volume) = std::fs::OpenOptions::new().access_mode(0).share_mode(7).open(format!(r"\\.\{Letter}:")) else { return };
		let Me = [(std::process::id(), "this test".to_string())];
		let (Lines, _) = handles_of(&Me, &format!(r"\\?\{Letter}:"), Some(&Device));
		assert!(Lines.iter().any(|l| l.contains("the volume itself")), "{Lines:?}");
		drop(Volume);
		let (Lines, _) = handles_of(&Me, &format!(r"\\?\{Letter}:"), Some(&Device));
		assert!(!Lines.iter().any(|l| l.contains("the volume itself")), "{Lines:?}");

	}

	#[test]
	fn pipes_access_masks_are_left_alone_and_file_ones_are_named() {

		assert!(skipped(0x0012_019f));
		assert!(!skipped(0x0010_0081));
		assert!(what(0x0010_0020).starts_with("a working directory"));
		assert!(what(0x0010_0081).starts_with("a folder being watched"));
		assert!(what(0x0012_0089).contains("reading"));
		assert!(what(0x0012_0116).contains("writing"));

	}
}
