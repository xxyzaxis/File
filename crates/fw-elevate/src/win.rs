use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
	CM_Disable_DevNode, CM_Enable_DevNode, CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW, CM_DISABLE_UI_NOT_OK, CM_LOCATE_DEVNODE_NORMAL, CR_ACCESS_DENIED,
	CR_NO_SUCH_DEVNODE, CR_SUCCESS, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
	SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows::Win32::Foundation::{CloseHandle, ERROR_BROKEN_PIPE, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
	ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
	GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE, FILE_SHARE_READ, FILE_SHARE_WRITE,
	GetDriveTypeW, GetVolumeInformationW, MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
	WriteFile,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Pipes::{
	ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId, ImpersonateNamedPipeClient, PIPE_READMODE_BYTE, PeekNamedPipe,
	PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl};
use windows::Win32::System::Ioctl::{GUID_DEVINTERFACE_DISK, IOCTL_STORAGE_GET_DEVICE_NUMBER};
use windows::Win32::System::TaskScheduler::{ITaskFolder, ITaskService, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN, TaskScheduler};
use windows::Win32::System::Threading::{
	GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
	QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{BSTR, HSTRING, PCWSTR, PWSTR, w};

use crate::{EXE_NAME, INSTALL_DIR_NAME, Request, exit, wire};

pub fn user_sid() -> Option<String> {
	unsafe {
		let mut Token = HANDLE::default();
		OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut Token).ok()?;
		let mut Len = 0u32;
		let _ = GetTokenInformation(Token, TokenUser, None, 0, &mut Len);
		let mut Buf = vec![0u64; (Len as usize).div_ceil(8)];
		let IsOk = GetTokenInformation(Token, TokenUser, Some(Buf.as_mut_ptr() as *mut _), Len, &mut Len);
		let _ = CloseHandle(Token);
		IsOk.ok()?;
		let User = &*(Buf.as_ptr() as *const TOKEN_USER);
		let mut S = PWSTR::null();
		ConvertSidToStringSidW(User.User.Sid, &mut S).ok()?;
		let Out = S.to_string().ok();
		let _ = LocalFree(Some(HLOCAL(S.0 as *mut _)));
		Out.filter(|X| crate::valid_sid(X))
	}
}

pub fn is_elevated() -> bool {
	unsafe {
		let mut Token = HANDLE::default();
		if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut Token).is_err() {
			return false;
		}
		let mut E = TOKEN_ELEVATION::default();
		let mut Len = 0u32;
		let IsOk = GetTokenInformation(Token, TokenElevation, Some(&mut E as *mut _ as *mut _), size_of::<TOKEN_ELEVATION>() as u32, &mut Len);
		let _ = CloseHandle(Token);
		IsOk.is_ok() && E.TokenIsElevated != 0
	}
}

fn program_files() -> PathBuf {

	use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
	unsafe {
		let Ok(P) = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None) else { return PathBuf::from(r"C:\Program Files") };
		let path = P.to_string().ok().filter(|S| !S.is_empty());
		CoTaskMemFree(Some(P.0 as *const _));
		path.map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from)
	}

}

pub fn installed_exe() -> PathBuf {
	program_files().join(INSTALL_DIR_NAME).join(EXE_NAME)
}

fn task_service() -> windows::core::Result<ITaskService> {
	unsafe {
		let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
		let S: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
		S.Connect(&VARIANT::default(), &VARIANT::default(), &VARIANT::default(), &VARIANT::default())?;
		Ok(S)
	}
}

fn root_folder() -> windows::core::Result<ITaskFolder> {
	unsafe { task_service()?.GetFolder(&BSTR::from("\\")) }
}

pub fn register_task(Sid: &str, Exe: &Path) -> windows::core::Result<()> {

	let Xml = crate::task_xml(Sid, &Exe.to_string_lossy());
	let Sddl = crate::task_sddl(Sid);
	unsafe {
		root_folder()?.RegisterTask(
			&BSTR::from(crate::task_name(Sid)),
			&BSTR::from(Xml),
			TASK_CREATE_OR_UPDATE.0,
			&VARIANT::default(),
			&VARIANT::default(),
			TASK_LOGON_INTERACTIVE_TOKEN,
			&VARIANT::from(Sddl.as_str()),
		)?;
	}
	Ok(())

}

pub fn delete_task(Sid: &str) -> windows::core::Result<()> {
	match unsafe { root_folder()?.DeleteTask(&BSTR::from(crate::task_name(Sid)), 0) } {
		Err(E) if E.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
		R => R,
	}
}

pub fn task_exists(Sid: &str) -> bool {
	root_folder().and_then(|F| unsafe { F.GetTask(&BSTR::from(crate::task_name(Sid))) }).is_ok()
}

pub fn run_task(Sid: &str) -> windows::core::Result<()> {

	unsafe {
		let T = root_folder()?.GetTask(&BSTR::from(crate::task_name(Sid)))?;
		T.Run(&VARIANT::default())?;
	}
	Ok(())

}

pub fn install(Sid: &str) -> u32 {

	if !is_elevated() {
		return exit::NOT_ELEVATED;
	}
	let Target = installed_exe();
	let Copied = (|| -> std::io::Result<()> {
		let Src = std::env::current_exe()?;
		if same_file(&Src, &Target) {
			return Ok(());
		}
		std::fs::create_dir_all(Target.parent().expect("a folder"))?;
		if Target.exists() && std::fs::remove_file(&Target).is_err() {
			let Aside = Target.with_extension(format!("old-{}", std::process::id()));
			std::fs::rename(&Target, &Aside)?;
			delete_at_reboot(&Aside);
		}
		std::fs::copy(&Src, &Target)?;
		Ok(())
	})();
	if Copied.is_err() {
		return exit::FAILED;
	}
	match register_task(Sid, &Target) {
		Ok(()) => exit::OK,
		Err(_) => exit::FAILED,
	}

}

pub fn uninstall(Sid: &str) -> u32 {

	if !is_elevated() {
		return exit::NOT_ELEVATED;
	}
	let Task = delete_task(Sid);
	let Exe = installed_exe();
	let Others = other_tasks_left();
	if !Others && Exe.exists() && std::fs::remove_file(&Exe).is_err() {
		delete_at_reboot(&Exe);
	}
	if !Others {
		let _ = std::fs::remove_dir(Exe.parent().expect("a folder"));
	}
	if Task.is_ok() { exit::OK } else { exit::FAILED }

}

fn other_tasks_left() -> bool {

	let Ok(Folder) = root_folder() else { return true };
	let Ok(Tasks) = (unsafe { Folder.GetTasks(0) }) else { return true };
	let N = unsafe { Tasks.Count() }.unwrap_or(0);
	(1..=N).any(|I| {
		unsafe { Tasks.get_Item(&VARIANT::from(I)) }
			.and_then(|T| unsafe { T.Name() })
			.is_ok_and(|Name| Name.to_string().starts_with("foldwick helper "))
	})

}

fn delete_at_reboot(P: &Path) {
	let _ = unsafe { MoveFileExW(&HSTRING::from(P.as_os_str()), None, MOVEFILE_DELAY_UNTIL_REBOOT) };
}

fn same_file(A: &Path, B: &Path) -> bool {
	match (A.canonicalize(), B.canonicalize()) {
		(Ok(X), Ok(Y)) => X == Y,
		_ => false,
	}
}

struct Sd(PSECURITY_DESCRIPTOR);

impl Sd {
	fn new(Sddl: &str) -> Option<Sd> {

		let mut sd = PSECURITY_DESCRIPTOR::default();
		unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(Sddl), SDDL_REVISION_1, &mut sd, None) }.ok()?;
		Some(Sd(sd))

	}
}

impl Drop for Sd {
	fn drop(&mut self) {
		let _ = unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
	}
}

fn read_line(H: HANDLE) -> Option<String> {

	let mut Out = Vec::new();
	let mut B = [0u8; 512];
	while Out.len() < 65536 {
		let mut N = 0u32;
		unsafe { ReadFile(H, Some(&mut B), Some(&mut N), None) }.ok()?;
		if N == 0 {
			break;
		}
		Out.extend_from_slice(&B[..N as usize]);
		if Out.contains(&b'\n') {
			break;
		}
	}
	let End = Out.iter().position(|&C| C == b'\n')?;
	String::from_utf8(Out[..End].to_vec()).ok()

}

fn write_line(H: HANDLE, S: &str) -> bool {

	let mut Data = S.as_bytes().to_vec();
	Data.push(b'\n');
	let mut N = 0u32;
	unsafe { WriteFile(H, Some(&Data), Some(&mut N), None) }.is_ok() && N as usize == Data.len()

}

struct PipeIo {
	h: HANDLE,
	stop: Option<Arc<AtomicBool>>,
}

impl std::io::Read for PipeIo {
	fn read(&mut self, Buf: &mut [u8]) -> std::io::Result<usize> {

		if self.stop.as_ref().is_some_and(|S| S.load(Ordering::Relaxed)) {
			return Err(std::io::Error::other("stopped"));
		}
		let mut N = 0u32;
		match unsafe { ReadFile(self.h, Some(Buf), Some(&mut N), None) } {
			Ok(()) => Ok(N as usize),
			Err(E) if E.code() == ERROR_BROKEN_PIPE.to_hresult() => Ok(0),
			Err(E) => Err(E.into()),
		}

	}
}

impl std::io::Write for PipeIo {
	fn write(&mut self, Buf: &[u8]) -> std::io::Result<usize> {

		let mut N = 0u32;
		unsafe { WriteFile(self.h, Some(Buf), Some(&mut N), None) }.map_err(std::io::Error::from)?;
		Ok(N as usize)

	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

const MFT_TIME_LIMIT: Duration = Duration::from_secs(15 * 60);

fn is_fixed_ntfs(Letter: char) -> bool {

	if !Letter.is_ascii_uppercase() {
		return false;
	}
	let Root = HSTRING::from(format!("{Letter}:\\"));
	if unsafe { GetDriveTypeW(&Root) } != 3 {
		return false;
	}
	let mut Fs = [0u16; 32];
	unsafe { GetVolumeInformationW(&Root, None, None, None, None, Some(&mut Fs)) }.is_ok()
		&& String::from_utf16_lossy(&Fs[..Fs.iter().position(|&C| C == 0).unwrap_or(0)]) == "NTFS"

}

struct ClientToken(HANDLE);

impl Drop for ClientToken {
	fn drop(&mut self) {
		let _ = unsafe { CloseHandle(self.0) };
	}
}

fn client_token(Pipe: HANDLE) -> Option<ClientToken> {

	use windows::Win32::Security::RevertToSelf;
	use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};
	unsafe {
		ImpersonateNamedPipeClient(Pipe).ok()?;
		let mut Token = HANDLE::default();
		let Got = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut Token);
		let _ = RevertToSelf();
		Got.ok()?;
		Some(ClientToken(Token))
	}

}

struct VolumeRoot(HANDLE);

impl VolumeRoot {
	fn open(Letter: char) -> Option<VolumeRoot> {

		use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
		enable_backup_privilege();
		let Root = HSTRING::from(format!("{Letter}:\\"));
		let H = unsafe {
			CreateFileW(&Root, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None)
		}
		.ok()?;
		Some(VolumeRoot(H))

	}

	fn descriptor_of(&self, FileId: u64) -> Option<Vec<u8>> {

		use windows::Win32::Security::{DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetKernelObjectSecurity, OWNER_SECURITY_INFORMATION};
		use windows::Win32::Storage::FileSystem::{
			FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdType, OpenFileById, READ_CONTROL,
		};
		let Id = FILE_ID_DESCRIPTOR { dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32, Type: FileIdType, Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: FileId as i64 } };
		let H = unsafe { OpenFileById(self.0, &Id, READ_CONTROL.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, FILE_FLAG_BACKUP_SEMANTICS) }.ok()?;
		let What = (OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION).0;
		let mut Needed = 0u32;
		let _ = unsafe { GetKernelObjectSecurity(H, What, None, 0, &mut Needed) };
		let mut sd = vec![0u8; Needed as usize];
		let Got = Needed > 0
			&& unsafe { GetKernelObjectSecurity(H, What, Some(PSECURITY_DESCRIPTOR(sd.as_mut_ptr() as *mut _)), Needed, &mut Needed) }.is_ok();
		let _ = unsafe { CloseHandle(H) };
		Got.then_some(sd)

	}
}

impl Drop for VolumeRoot {
	fn drop(&mut self) {
		let _ = unsafe { CloseHandle(self.0) };
	}
}

fn enable_backup_privilege() {

	use windows::Win32::Foundation::LUID;
	use windows::Win32::Security::{AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES};
	unsafe {
		let mut Token = HANDLE::default();
		if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut Token).is_err() {
			return;
		}
		let mut Luid = LUID::default();
		if LookupPrivilegeValueW(None, w!("SeBackupPrivilege"), &mut Luid).is_ok() {
			let Tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: Luid, Attributes: SE_PRIVILEGE_ENABLED }] };
			let _ = AdjustTokenPrivileges(Token, false, Some(&Tp), 0, None, None);
		}
		let _ = CloseHandle(Token);
	}

}

fn may_list(sd: &[u8], Token: &ClientToken) -> bool {

	use windows::Win32::Security::{AccessCheck, GENERIC_MAPPING, IsValidSecurityDescriptor, PRIVILEGE_SET};
	use windows::Win32::Storage::FileSystem::{FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_LIST_DIRECTORY};
	let Psd = PSECURITY_DESCRIPTOR(sd.as_ptr() as *mut _);
	if sd.len() < 20 || !unsafe { IsValidSecurityDescriptor(Psd) }.as_bool() {
		return false;
	}
	let Mapping = GENERIC_MAPPING { GenericRead: FILE_GENERIC_READ.0, GenericWrite: FILE_GENERIC_WRITE.0, GenericExecute: FILE_GENERIC_EXECUTE.0, GenericAll: FILE_ALL_ACCESS.0 };
	let mut Privileges = [0u64; 32];
	let mut PrivilegesLen = size_of_val(&Privileges) as u32;
	let (mut Granted, mut Status) = (0u32, windows::core::BOOL(0));
	let Checked = unsafe {
		AccessCheck(Psd, Token.0, FILE_LIST_DIRECTORY.0, &Mapping, Some(Privileges.as_mut_ptr() as *mut PRIVILEGE_SET), &mut PrivilegesLen, &mut Granted, &mut Status)
	};
	Checked.is_ok() && Status.as_bool()

}

fn serve_mft(Pipe: HANDLE, Letter: char) {

	let Out = PipeIo { h: Pipe, stop: None };
	if !is_fixed_ntfs(Letter) {
		let _ = wire::write_error(Out, wire::code::NOT_NTFS);
		return;
	}
	let Some(Token) = client_token(Pipe) else {
		let _ = wire::write_error(Out, wire::code::READ_FAILED);
		return;
	};
	let Cancel = Arc::new(AtomicBool::new(false));
	let Done = Arc::new(AtomicBool::new(false));
	let Addr = Pipe.0 as usize;
	let Watcher = {
		let (Cancel, Done) = (Cancel.clone(), Done.clone());
		std::thread::spawn(move || {
			let Started = Instant::now();
			while !Done.load(Ordering::Relaxed) {
				std::thread::sleep(Duration::from_millis(200));
				let Gone = unsafe { PeekNamedPipe(HANDLE(Addr as *mut _), None, 0, None, None, None) }.is_err();
				if Gone || Started.elapsed() > MFT_TIME_LIMIT {
					Cancel.store(true, Ordering::Relaxed);
				}
			}
		})
	};
	let Read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::mft::read_volume(&format!("{Letter}:"), &Cancel)));
	Done.store(true, Ordering::Relaxed);
	let _ = Watcher.join();
	match Read {
		Ok(Ok(Table)) => {
			let Some(Volume) = VolumeRoot::open(Letter) else {
				let _ = wire::write_error(Out, wire::code::READ_FAILED);
				return;
			};
			let mut OneFolder: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
			for &(Record, Id) in &Table.dir_security {
				OneFolder.entry(Id).or_insert(Record);
			}
			let Shown = crate::listable_folders(&Table, &mut |Id| {
				OneFolder.get(&Id).and_then(|&Record| Volume.descriptor_of(Table.file_id(Record))).is_some_and(|sd| may_list(&sd, &Token))
			});
			let _ = crate::send_table(&Table, Letter, &Shown, Out);
		}
		Ok(Err(_)) => {
			let Code = if Cancel.load(Ordering::Relaxed) { wire::code::CANCELLED } else { wire::code::READ_FAILED };
			let _ = wire::write_error(Out, Code);
		}
		Err(_) => {
			let _ = wire::write_error(Out, wire::code::READ_FAILED);
		}
	}

}

fn wide(S: &std::ffi::OsStr) -> Vec<u16> {

	use std::os::windows::ffi::OsStrExt;
	S.encode_wide().chain(std::iter::once(0)).collect()

}

fn wide_str(S: &str) -> Vec<u16> {
	wide(std::ffi::OsStr::new(S))
}

fn from_wide(Buf: &[u16]) -> String {

	let End = Buf.iter().position(|&C| C == 0).unwrap_or(Buf.len());
	String::from_utf16_lossy(&Buf[..End])

}

fn allowed_shortcut_roots() -> Vec<PathBuf> {

	use windows::Win32::System::Com::CoTaskMemFree;
	use windows::Win32::UI::Shell::{FOLDERID_CommonStartMenu, FOLDERID_PublicDesktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

	let mut Roots = Vec::new();
	for Id in [FOLDERID_CommonStartMenu, FOLDERID_PublicDesktop] {
		if let Ok(P) = unsafe { SHGetKnownFolderPath(&Id, KF_FLAG_DEFAULT, None) } {
			let S = unsafe { P.to_string() }.ok();
			unsafe { CoTaskMemFree(Some(P.0 as *const _)) };
			if let Some(S) = S {
				let Raw = PathBuf::from(S);
				Roots.push(std::fs::canonicalize(&Raw).unwrap_or(Raw));
			}
		}
	}
	Roots

}

fn save_shortcut_com(path: &Path, D: &crate::ShortcutDetails) -> windows::core::Result<()> {

	use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
	use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, IPersistFile, STGM_READ};
	use windows::Win32::UI::Shell::{IShellLinkDataList, IShellLinkW, ShellLink};
	use windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD;
	use windows::core::{Interface, PCWSTR};

	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		let Link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
		let File: IPersistFile = Link.cast()?;
		let W = wide(path.as_os_str());
		File.Load(PCWSTR(W.as_ptr()), STGM_READ)?;

		let mut Buf = vec![0u16; 32768];
		let mut Fd = WIN32_FIND_DATAW::default();
		let _ = Link.GetPath(&mut Buf, &mut Fd, 0x4u32);
		let OldTarget = from_wide(&Buf);
		let mut ArgsBuf = vec![0u16; 32768];
		let _ = Link.GetArguments(&mut ArgsBuf);
		let OldArgs = from_wide(&ArgsBuf);
		let mut DirBuf = vec![0u16; 32768];
		let _ = Link.GetWorkingDirectory(&mut DirBuf);
		let OldDir = from_wide(&DirBuf);
		let NewTarget = if D.target.is_empty() { OldTarget.clone() } else { D.target.clone() };
		let mut IconBuf = vec![0u16; 32768];
		let mut OldIndex = 0i32;
		let _ = Link.GetIconLocation(&mut IconBuf, &mut OldIndex);
		let OldIcon = from_wide(&IconBuf);
		if D.icon != OldIcon && crate::is_remote_path(&D.icon) {
			return Err(windows::core::Error::new(windows::Win32::Foundation::E_ACCESSDENIED, "an icon on another computer is not set through the helper"));
		}
		let OldHotkey = Link.GetHotkey().unwrap_or(0);
		if NewTarget != OldTarget || D.args != OldArgs || D.working_dir != OldDir || (D.hotkey != OldHotkey && D.hotkey != 0) {
			if !confirm_shortcut_change(path, &OldTarget, &OldArgs, &NewTarget, &D.args, &D.working_dir) {
				return Err(windows::core::Error::new(windows::Win32::Foundation::E_ACCESSDENIED, "the change was not confirmed"));
			}
		}
		if NewTarget != OldTarget {
			Link.SetPath(PCWSTR(wide_str(&NewTarget).as_ptr()))?;
		}
		Link.SetArguments(PCWSTR(wide_str(&D.args).as_ptr()))?;
		Link.SetWorkingDirectory(PCWSTR(wide_str(&D.working_dir).as_ptr()))?;
		Link.SetDescription(PCWSTR(wide_str(&D.comment).as_ptr()))?;
		Link.SetShowCmd(SHOW_WINDOW_CMD(D.show))?;
		Link.SetHotkey(D.hotkey)?;
		Link.SetIconLocation(PCWSTR(wide_str(&D.icon).as_ptr()), D.icon_index)?;
		if let Ok(Dl) = Link.cast::<IShellLinkDataList>() {
			let Flags = Dl.GetFlags()?;
			if D.run_as_admin && Flags & 0x2000u32 == 0 {
				return Err(windows::core::Error::new(windows::Win32::Foundation::E_ACCESSDENIED, "run as administrator is not turned on through the helper"));
			}
			let Want = if D.run_as_admin { Flags | 0x2000u32 } else { Flags & !0x2000u32 };
			if Want != Flags {
				Dl.SetFlags(Want)?;
			}
		}
		File.Save(PCWSTR(W.as_ptr()), true)?;
	}
	Ok(())

}

fn confirm_shortcut_change(path: &Path, OldTarget: &str, OldArgs: &str, Target: &str, Args: &str, Dir: &str) -> bool {

	use windows::Win32::Globalization::GetUserDefaultUILanguage;
	use windows::Win32::UI::WindowsAndMessaging::{
		IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_SETFOREGROUND, MB_SYSTEMMODAL, MB_TOPMOST, MB_YESNO, MessageBoxW,
	};
	let Name = path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	let Lang = unsafe { GetUserDefaultUILanguage() } & 0x3FF;
	let Turkish = Lang == 0x1F;
	let Russian = Lang == 0x19;
	let Line = |T: &str, A: &str| if A.is_empty() { T.to_string() } else { format!("{T} {A}") };
	let (Title, Text) = if Russian {
		(
			"foldwick — помощник администратора",
			format!(
				"Программа хочет изменить общий для всех пользователей ярлык \"{Name}\".\n\nСейчас он запускает:\n{}\n\nТеперь будет запускать:\n{}\nРабочая папка: {Dir}\n\nЭто изменение сделали вы? Если не уверены, нажмите «Нет».",
				Line(OldTarget, OldArgs),
				Line(Target, Args)
			),
		)
	} else if Turkish {
		(
			"foldwick yönetici yardımcısı",
			format!(
				"Tüm kullanıcıların kısayolu \"{Name}\" değiştirilmek isteniyor.\n\nŞimdi başlattığı:\n{}\n\nBundan sonra başlatacağı:\n{}\nÇalışma klasörü: {Dir}\n\nBu değişikliği siz mi yaptınız? Emin değilseniz Hayır'a basın.",
				Line(OldTarget, OldArgs),
				Line(Target, Args)
			),
		)
	} else {
		(
			"foldwick administrator helper",
			format!(
				"A program wants to change the shortcut \"{Name}\", which all users share.\n\nIt starts now:\n{}\n\nIt would start from now on:\n{}\nStart in: {Dir}\n\nDid you make this change? If you are not sure, choose No.",
				Line(OldTarget, OldArgs),
				Line(Target, Args)
			),
		)
	};
	let Answer = unsafe {
		MessageBoxW(
			None,
			&HSTRING::from(Text),
			&HSTRING::from(Title),
			MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND | MB_SYSTEMMODAL,
		)
	};
	Answer == IDYES

}

fn public_desktop() -> Option<PathBuf> {

	use windows::Win32::System::Com::CoTaskMemFree;
	use windows::Win32::UI::Shell::{FOLDERID_PublicDesktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
	let P = unsafe { SHGetKnownFolderPath(&FOLDERID_PublicDesktop, KF_FLAG_DEFAULT, None) }.ok()?;
	let S = unsafe { P.to_string() }.ok();
	unsafe { CoTaskMemFree(Some(P.0 as *const _)) };
	let Raw = PathBuf::from(S?);
	Some(std::fs::canonicalize(&Raw).unwrap_or(Raw))

}

fn confirm_shared_delete(Names: &[String]) -> bool {

	use windows::Win32::Globalization::GetUserDefaultUILanguage;
	use windows::Win32::UI::WindowsAndMessaging::{
		IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_SETFOREGROUND, MB_SYSTEMMODAL, MB_TOPMOST, MB_YESNO, MessageBoxW,
	};
	let Lang = unsafe { GetUserDefaultUILanguage() } & 0x3FF;
	let Turkish = Lang == 0x1F;
	let Russian = Lang == 0x19;
	let List: String = Names.iter().map(|N| format!("\n  {N}")).collect();
	let (Title, Text) = if Russian {
		(
			"foldwick — помощник администратора",
			format!("Эти объекты с общего рабочего стола всех учётных записей будут удалены у всех и навсегда:\n{List}\n\nВы это запрашивали? Если не уверены, нажмите «Нет»."),
		)
	} else if Turkish {
		(
			"foldwick yönetici yardımcısı",
			format!("Bütün hesapların masaüstündeki şu öğeler herkes için kalıcı olarak silinecek:\n{List}\n\nBunu siz mi istediniz? Emin değilseniz Hayır'a basın."),
		)
	} else {
		(
			"foldwick administrator helper",
			format!("These items of the desktop every account shares will be deleted for everyone, for good:\n{List}\n\nDid you ask for this? If you are not sure, choose No."),
		)
	};
	let Answer = unsafe {
		MessageBoxW(None, &HSTRING::from(Text), &HSTRING::from(Title), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND | MB_SYSTEMMODAL)
	};
	Answer == IDYES

}

fn serve_delete_shared(Pipe: HANDLE, Paths: &[String]) {

	let Some(Public) = public_desktop() else {
		write_line(Pipe, "err refused");
		return;
	};
	let mut Items = Vec::with_capacity(Paths.len());
	for Raw in Paths {
		let P = PathBuf::from(Raw);
		let ParentOk = P.parent().and_then(|D| std::fs::canonicalize(D).ok()).is_some_and(|D| crate::norm_win_path(&D) == crate::norm_win_path(&Public));
		if !crate::is_direct_child_of(&P, &Public) || !ParentOk || std::fs::symlink_metadata(&P).is_err() {
			write_line(Pipe, "err refused");
			return;
		}
		Items.push(P);
	}
	let Names: Vec<String> = Items.iter().map(|P| P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default()).collect();
	if !Names.chunks(25).all(confirm_shared_delete) {
		write_line(Pipe, "declined");
		return;
	}
	let Left = Items.iter().filter(|P| delete_item(P).is_err()).count();
	write_line(Pipe, &if Left == 0 { "ok".to_string() } else { format!("err {Left} left") });

}

fn delete_item(P: &Path) -> std::io::Result<()> {

	let Meta = std::fs::symlink_metadata(P)?;
	if Meta.file_type().is_symlink() {
		return std::fs::remove_dir(P).or_else(|_| std::fs::remove_file(P));
	}
	if Meta.is_dir() {
		return std::fs::remove_dir_all(P);
	}
	let mut Perms = Meta.permissions();
	if Perms.readonly() {
		#[allow(clippy::permissions_set_readonly_false)]
		Perms.set_readonly(false);
		let _ = std::fs::set_permissions(P, Perms);
	}
	std::fs::remove_file(P)

}

fn serve_shortcut(Pipe: HANDLE, Req: &crate::ShortcutSave) {

	let Raw = Path::new(&Req.path);
	let OkMeta = std::fs::symlink_metadata(Raw).is_ok_and(|M| M.is_file() && !M.file_type().is_symlink());
	if !OkMeta {
		write_line(Pipe, "err not a regular file");
		return;
	}
	let Ok(Canon) = std::fs::canonicalize(Raw) else {
		write_line(Pipe, "err path not found");
		return;
	};
	if !crate::is_allowed_shortcut_path(&Canon, &allowed_shortcut_roots()) {
		write_line(Pipe, "err path outside common Start Menu or Desktop");
		return;
	}
	match save_shortcut_com(&Canon, &Req.details) {
		Ok(()) => {
			write_line(Pipe, "ok");
		}
		Err(E) => {
			let Msg = format!("{E}").replace(['\r', '\n'], " ");
			write_line(Pipe, &format!("err {Msg}"));
		}
	}

}

fn disk_number(Device: PCWSTR) -> Option<u32> {

	let mut Out = [0u32; 3];
	unsafe {
		let H = CreateFileW(Device, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
		let mut Got = 0u32;
		let IsOk = DeviceIoControl(H, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, 0, Some(Out.as_mut_ptr() as *mut _), 12, Some(&mut Got), None);
		let _ = CloseHandle(H);
		IsOk.ok()?;
	}
	(Out[0] == 7).then_some(Out[1])

}

fn disk_node(Letter: char) -> Option<u32> {

	let Volume = wide_str(&format!(r"\\.\{}:", Letter.to_ascii_uppercase()));
	let Wanted = disk_number(PCWSTR(Volume.as_ptr()))?;
	let mut Found = None;
	unsafe {
		let Set = SetupDiGetClassDevsW(Some(&GUID_DEVINTERFACE_DISK), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE).ok()?;
		for Index in 0..256u32 {
			let mut Iface = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
			if SetupDiEnumDeviceInterfaces(Set, None, &GUID_DEVINTERFACE_DISK, Index, &mut Iface).is_err() {
				break;
			}
			let mut Need = 0u32;
			let _ = SetupDiGetDeviceInterfaceDetailW(Set, &Iface, None, 0, Some(&mut Need), None);
			if Need == 0 {
				continue;
			}
			let mut Buf = vec![0u64; Need as usize / 8 + 2];
			let Detail = Buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
			(*Detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
			let mut Info = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
			if SetupDiGetDeviceInterfaceDetailW(Set, &Iface, Some(Detail), Need, None, Some(&mut Info)).is_err() {
				continue;
			}
			let path = PCWSTR(std::ptr::addr_of!((*Detail).DevicePath) as *const u16);
			if disk_number(path) == Some(Wanted) {
				Found = Some(Info.DevInst);
				break;
			}
		}
		let _ = SetupDiDestroyDeviceInfoList(Set);
	}
	Found

}

fn parent_of(Node: u32) -> Option<u32> {

	let mut Parent = 0u32;
	(unsafe { CM_Get_Parent(&mut Parent, Node, 0) } == CR_SUCCESS).then_some(Parent)

}

fn id_of(Node: u32) -> String {

	let mut Buf = [0u16; 512];
	if unsafe { CM_Get_Device_IDW(Node, &mut Buf, 0) } == CR_SUCCESS { from_wide(&Buf) } else { String::new() }

}

fn confirm_usb(Stop: Option<char>, What: &str) -> bool {

	use windows::Win32::Globalization::GetUserDefaultUILanguage;
	use windows::Win32::UI::WindowsAndMessaging::{
		IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_SETFOREGROUND, MB_SYSTEMMODAL, MB_TOPMOST, MB_YESNO, MessageBoxW,
	};
	let Lang = unsafe { GetUserDefaultUILanguage() } & 0x3FF;
	let (Title, Text) = match (Lang, Stop) {
		(0x19, Some(L)) => ("foldwick — помощник администратора", format!("Принудительно остановить USB-диск {L}:?\n\nФайлы, которые сейчас записываются на него, могут быть потеряны. Если вы этого не просили, нажмите «Нет».")),
		(0x19, None) => ("foldwick — помощник администратора", format!("Снова включить это USB-устройство?\n\n  {What}\n\nЕсли вы этого не просили, нажмите «Нет».")),
		(0x1F, Some(L)) => ("foldwick yönetici yardımcısı", format!("{L}: USB sürücüsü zorla durdurulsun mu?\n\nŞu anda ona yazılan dosyalar kaybolabilir. Bunu siz istemediyseniz Hayır'ı seçin.")),
		(0x1F, None) => ("foldwick yönetici yardımcısı", format!("Bu USB aygıtı yeniden açılsın mı?\n\n  {What}\n\nBunu siz istemediyseniz Hayır'ı seçin.")),
		(_, Some(L)) => ("foldwick administrator helper", format!("Force-stop the USB drive {L}:?\n\nFiles being written to it now can be lost. If you did not ask for this, choose No.")),
		(_, None) => ("foldwick administrator helper", format!("Turn this USB device back on?\n\n  {What}\n\nIf you did not ask for this, choose No.")),
	};
	let Answer = unsafe {
		MessageBoxW(None, &HSTRING::from(Text), &HSTRING::from(Title), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND | MB_SYSTEMMODAL)
	};
	Answer == IDYES

}

fn serve_usb_stop(Pipe: HANDLE, Letter: char) {

	let Some(Disk) = disk_node(Letter) else {
		write_line(Pipe, &format!("err {}", CR_NO_SUCH_DEVNODE.0));
		return;
	};
	let Some(Parent) = parent_of(Disk) else {
		write_line(Pipe, &format!("err {}", CR_NO_SUCH_DEVNODE.0));
		return;
	};
	let Id = id_of(Parent);
	if !Id.to_ascii_uppercase().starts_with("USB\\") {
		write_line(Pipe, &format!("err {}", CR_ACCESS_DENIED.0));
		return;
	}
	if !confirm_usb(Some(Letter.to_ascii_uppercase()), &Id) {
		write_line(Pipe, "declined");
		return;
	}
	let R = unsafe { CM_Disable_DevNode(Parent, CM_DISABLE_UI_NOT_OK) };
	if R == CR_SUCCESS {
		write_line(Pipe, &format!("ok {Id}"));
	} else {
		write_line(Pipe, &format!("err {}", R.0));
	}

}

fn serve_usb_resume(Pipe: HANDLE, Id: &str) {

	let WideId = wide_str(Id);
	let mut Node = 0u32;
	let R = unsafe { CM_Locate_DevNodeW(&mut Node, PCWSTR(WideId.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) };
	if R != CR_SUCCESS {
		write_line(Pipe, &format!("err {}", R.0));
		return;
	}
	if !id_of(Node).to_ascii_uppercase().starts_with("USB\\") {
		write_line(Pipe, &format!("err {}", CR_ACCESS_DENIED.0));
		return;
	}
	if !confirm_usb(None, Id) {
		write_line(Pipe, "declined");
		return;
	}
	let R = unsafe { CM_Enable_DevNode(Node, 0) };
	if R == CR_SUCCESS {
		write_line(Pipe, "ok");
	} else {
		write_line(Pipe, &format!("err {}", R.0));
	}

}

pub fn serve() -> u32 {

	let Some(Sid) = user_sid() else { return exit::FAILED };
	let Some(sd) = Sd::new(&crate::pipe_sddl(&Sid)) else { return exit::FAILED };
	let Sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0.0, bInheritHandle: false.into() };
	let Pipe = unsafe {
		CreateNamedPipeW(
			&HSTRING::from(crate::pipe_name(&Sid)),
			FILE_FLAGS_AND_ATTRIBUTES(PIPE_ACCESS_DUPLEX.0 | FILE_FLAG_FIRST_PIPE_INSTANCE.0),
			PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
			1,
			4096,
			4096,
			0,
			Some(&Sa),
		)
	};
	if Pipe.is_invalid() {
		return exit::FAILED;
	}
	let Last = Arc::new(AtomicU64::new(0));
	let Busy = Arc::new(AtomicBool::new(false));
	let Started = Instant::now();
	{
		let (Last, Busy) = (Last.clone(), Busy.clone());
		std::thread::spawn(move || {
			loop {
				std::thread::sleep(Duration::from_secs(5));
				let Idle = (Started.elapsed().as_millis() as u64).saturating_sub(Last.load(Ordering::Relaxed));
				if Idle > crate::IDLE_EXIT_MS && !Busy.load(Ordering::Relaxed) {
					std::process::exit(exit::OK as i32);
				}
			}
		});
	}
	let Elevated = is_elevated();
	loop {
		if let Err(E) = unsafe { ConnectNamedPipe(Pipe, None) }
			&& E.code() != windows::Win32::Foundation::ERROR_PIPE_CONNECTED.to_hresult()
		{
			std::thread::sleep(Duration::from_millis(50));
			continue;
		}
		Last.store(Started.elapsed().as_millis() as u64, Ordering::Relaxed);
		match read_line(Pipe).as_deref().and_then(Request::parse) {
			Some(Request::Version) => {
				write_line(Pipe, &crate::version_answer(Elevated));
			}
			Some(Request::Mft(Letter)) => {
				Busy.store(true, Ordering::Relaxed);
				serve_mft(Pipe, Letter);
				Busy.store(false, Ordering::Relaxed);
			}
			Some(Request::UsbStop(Letter)) => {
				Busy.store(true, Ordering::Relaxed);
				serve_usb_stop(Pipe, Letter);
				Busy.store(false, Ordering::Relaxed);
			}
			Some(Request::UsbResume(ref Id)) => {
				Busy.store(true, Ordering::Relaxed);
				serve_usb_resume(Pipe, Id);
				Busy.store(false, Ordering::Relaxed);
			}
			Some(Request::Shortcut(ref Req)) => {
				Busy.store(true, Ordering::Relaxed);
				serve_shortcut(Pipe, Req);
				Busy.store(false, Ordering::Relaxed);
			}
			Some(Request::DeleteShared(ref Paths)) => {
				Busy.store(true, Ordering::Relaxed);
				serve_delete_shared(Pipe, Paths);
				Busy.store(false, Ordering::Relaxed);
			}
			None => {
				write_line(Pipe, "refused");
			}
		}
		let _ = unsafe { DisconnectNamedPipe(Pipe) };
		Last.store(Started.elapsed().as_millis() as u64, Ordering::Relaxed);
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallError {
	NoTask,
	NotReached,
	WrongServer,
	NoAnswer,
}

fn server_image(Pipe: HANDLE) -> Option<PathBuf> {
	unsafe {
		let mut Pid = 0u32;
		GetNamedPipeServerProcessId(Pipe, &mut Pid).ok()?;
		let P = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid).ok()?;
		let mut Buf = [0u16; 1024];
		let mut Len = Buf.len() as u32;
		let R = QueryFullProcessImageNameW(P, PROCESS_NAME_WIN32, PWSTR(Buf.as_mut_ptr()), &mut Len);
		let _ = CloseHandle(P);
		R.ok()?;
		Some(PathBuf::from(String::from_utf16_lossy(&Buf[..Len as usize])))
	}
}

struct Conn(HANDLE);

impl Drop for Conn {
	fn drop(&mut self) {
		let _ = unsafe { CloseHandle(self.0) };
	}
}

fn connect() -> Result<Conn, CallError> {

	let Sid = user_sid().ok_or(CallError::NoTask)?;
	let Name = HSTRING::from(crate::pipe_name(&Sid));
	let Deadline = Instant::now() + Duration::from_secs(8);
	let mut Started = false;
	let Pipe = loop {
		let H = unsafe {
			CreateFileW(
				&Name,
				(FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
				FILE_SHARE_NONE,
				None,
				OPEN_EXISTING,
				FILE_FLAGS_AND_ATTRIBUTES(SECURITY_SQOS_PRESENT.0 | SECURITY_IDENTIFICATION.0),
				None,
			)
		};
		match H {
			Ok(H) => break Conn(H),
			Err(E) if E.code() == ERROR_PIPE_BUSY.to_hresult() => {
				let _ = unsafe { WaitNamedPipeW(&Name, 2000) };
			}
			Err(_) => {
				if !Started {
					if !task_exists(&Sid) {
						return Err(CallError::NoTask);
					}
					run_task(&Sid).map_err(|_| CallError::NotReached)?;
					Started = true;
				}
				std::thread::sleep(Duration::from_millis(100));
			}
		}
		if Instant::now() > Deadline {
			return Err(CallError::NotReached);
		}
	};
	if server_image(Pipe.0).is_some_and(|Img| same_file(&Img, &installed_exe())) { Ok(Pipe) } else { Err(CallError::WrongServer) }

}

pub fn call(Req: &Request) -> Result<String, CallError> {

	let Pipe = connect()?;
	let Answer = if write_line(Pipe.0, &Req.line()) { read_line(Pipe.0) } else { None };
	Answer.filter(|A| !A.is_empty()).ok_or(CallError::NoAnswer)

}

#[derive(Debug)]
pub enum MftError {
	Call(CallError),
	Wire(wire::WireError),
	Cancelled,
	TimedOut,
}

pub const MFT_CLIENT_TIME_LIMIT: Duration = Duration::from_secs(20 * 60);

pub fn call_mft(
	Letter: char,
	Cancel: &AtomicBool,
	OnLink: impl FnMut(&wire::WireLink<'_>),
	Progress: impl FnMut(u64),
) -> Result<u64, MftError> {

	let Pipe = connect().map_err(MftError::Call)?;
	if !write_line(Pipe.0, &Request::Mft(Letter).line()) {
		return Err(MftError::Call(CallError::NoAnswer));
	}
	let Stop = Arc::new(AtomicBool::new(false));
	let TimedOut = AtomicBool::new(false);
	let Done = AtomicBool::new(false);
	let Addr = Pipe.0.0 as usize;
	let Result = std::thread::scope(|Sc| {
		Sc.spawn(|| {
			let Deadline = Instant::now() + MFT_CLIENT_TIME_LIMIT;
			while !Done.load(Ordering::Relaxed) {
				if Cancel.load(Ordering::Relaxed) || Instant::now() > Deadline {
					TimedOut.store(!Cancel.load(Ordering::Relaxed), Ordering::Relaxed);
					Stop.store(true, Ordering::Relaxed);
					let _ = unsafe { CancelIoEx(HANDLE(Addr as *mut _), None) };
				}
				std::thread::sleep(Duration::from_millis(50));
			}
		});
		let mut Io = PipeIo { h: Pipe.0, stop: Some(Stop.clone()) };
		let R = wire::read_stream(&mut Io, OnLink, Progress);
		Done.store(true, Ordering::Relaxed);
		R
	});
	match Result {
		Ok((_, N)) => Ok(N),
		Err(_) if Cancel.load(Ordering::Relaxed) => Err(MftError::Cancelled),
		Err(_) if TimedOut.load(Ordering::Relaxed) => Err(MftError::TimedOut),
		Err(E) => Err(MftError::Wire(E)),
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptResult {
	Ran(u32),
	Declined,
	NotStarted,
}

pub fn run_elevated(Helper: &Path, Args: &str) -> PromptResult {

	let File = HSTRING::from(Helper.as_os_str());
	let Params = HSTRING::from(Args);
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
		lpVerb: w!("runas"),
		lpFile: windows::core::PCWSTR(File.as_ptr()),
		lpParameters: windows::core::PCWSTR(Params.as_ptr()),
		nShow: SW_HIDE.0,
		..Default::default()
	};
	if let Err(E) = unsafe { ShellExecuteExW(&mut Info) } {
		return if E.code() == ERROR_CANCELLED.to_hresult() { PromptResult::Declined } else { PromptResult::NotStarted };
	}
	if Info.hProcess.is_invalid() {
		return PromptResult::NotStarted;
	}
	let mut Code = exit::FAILED;
	unsafe {
		WaitForSingleObject(Info.hProcess, INFINITE);
		let _ = GetExitCodeProcess(Info.hProcess, &mut Code);
		let _ = CloseHandle(Info.hProcess);
	}
	PromptResult::Ran(Code)

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_helpers_place_does_not_come_from_the_environment() {

		let Before = super::installed_exe();
		assert!(Before.is_absolute() && Before.ends_with(std::path::Path::new(super::INSTALL_DIR_NAME).join(super::EXE_NAME)), "{Before:?}");
		unsafe {
			std::env::set_var("ProgramW6432", r"C:\Users\Public");
			std::env::set_var("ProgramFiles", r"C:\Users\Public");
		}
		assert_eq!(super::installed_exe(), Before);

	}
}
