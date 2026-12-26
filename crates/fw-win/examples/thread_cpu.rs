use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next};
use windows::Win32::System::Threading::{GetThreadDescription, GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};

fn modules(Pid: u32) -> Vec<(usize, usize, String)> {

	use windows::Win32::System::ProcessStatus::{EnumProcessModulesEx, GetModuleBaseNameW, GetModuleInformation, LIST_MODULES_ALL, MODULEINFO};
	use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};
	let mut Out = Vec::new();
	unsafe {
		let Ok(P) = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, Pid) else { return Out };
		let mut Mods = vec![windows::Win32::Foundation::HMODULE::default(); 1024];
		let mut Need = 0u32;
		if EnumProcessModulesEx(P, Mods.as_mut_ptr(), (Mods.len() * 8) as u32, &mut Need, LIST_MODULES_ALL).is_ok() {
			for M in Mods.iter().take(Need as usize / 8) {
				let mut Info = MODULEINFO::default();
				let _ = GetModuleInformation(P, *M, &mut Info, std::mem::size_of::<MODULEINFO>() as u32);
				let mut Name = [0u16; 260];
				let N = GetModuleBaseNameW(P, Some(*M), &mut Name);
				Out.push((Info.lpBaseOfDll as usize, Info.SizeOfImage as usize, String::from_utf16_lossy(&Name[..N as usize])));
			}
		}
		let _ = CloseHandle(P);
	}
	Out

}

fn start_address(H: windows::Win32::Foundation::HANDLE) -> usize {

	use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
	type Nqit = unsafe extern "system" fn(windows::Win32::Foundation::HANDLE, u32, *mut usize, u32, *mut u32) -> i32;
	unsafe {
		let Ok(Nt) = GetModuleHandleW(windows::core::w!("ntdll.dll")) else { return 0 };
		let Some(F) = GetProcAddress(Nt, windows::core::s!("NtQueryInformationThread")) else { return 0 };
		let F: Nqit = std::mem::transmute(F);
		let mut A = 0usize;
		F(H, 9, &mut A, 8, std::ptr::null_mut());
		A
	}

}

fn main() {

	let Pid: u32 = std::env::args().nth(1).expect("pid").parse().unwrap();
	let Mods = modules(Pid);
	let mut Rows = Vec::new();
	unsafe {
		let Snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).unwrap();
		let mut E = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
		let mut IsOk = Thread32First(Snap, &mut E).is_ok();
		while IsOk {
			if E.th32OwnerProcessID == Pid {
				if let Ok(H) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION | windows::Win32::System::Threading::THREAD_QUERY_INFORMATION, false, E.th32ThreadID) {
					let (mut C, mut X, mut K, mut U) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
					let _ = GetThreadTimes(H, &mut C, &mut X, &mut K, &mut U);
					let T = |F: FILETIME| (((F.dwHighDateTime as u64) << 32) | F.dwLowDateTime as u64) as f64 / 10_000.0;
					let mut Name = GetThreadDescription(H).ok().and_then(|P| P.to_string().ok()).unwrap_or_default();
					let A = start_address(H);
					if let Some(M) = Mods.iter().find(|M| A >= M.0 && A < M.0 + M.1) {
						Name = format!("{Name} [{}]", M.2);
					}
					Rows.push((T(K) + T(U), E.th32ThreadID, Name));
					let _ = CloseHandle(H);
				}
			}
			IsOk = Thread32Next(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
	}
	Rows.sort_by(|A, B| B.0.total_cmp(&A.0));
	let Total: f64 = Rows.iter().map(|R| R.0).sum();
	println!("{} threads, {Total:.0} ms CPU", Rows.len());
	for (Ms, Id, Name) in Rows.iter().take(25) {
		println!("{Ms:>8.0} ms  {Id:>6}  {Name}");
	}

}
