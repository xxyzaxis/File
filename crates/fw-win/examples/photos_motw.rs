use windows_collections::IIterable;
use windows::Storage::Search::{FolderDepth, QueryOptions};
use windows::Storage::{StorageFile, StorageFolder};
use windows::System::{Launcher, LauncherOptions};
use windows::core::HSTRING;

fn main() -> anyhow::Result<()> {

	let File = std::path::PathBuf::from(std::env::args().nth(1).expect("file"));
	let Mode = std::env::args().nth(2).unwrap_or_else(|| "launcher".into());
	unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok()? };
	if std::env::args().nth(4).as_deref() == Some("secure") {
		use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
		use windows::Win32::Security::PSECURITY_DESCRIPTOR;
		use windows::Win32::System::Com::{CoInitializeSecurity, EOAC_NONE, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IDENTIFY};
		let mut Sd = PSECURITY_DESCRIPTOR::default();
		unsafe {
			ConvertStringSecurityDescriptorToSecurityDescriptorW(
				windows::core::w!("O:BAG:BAD:(A;;0x3;;;IU)(A;;0x3;;;SY)(A;;0x3;;;BA)(A;;0x3;;;AC)(A;;0x3;;;S-1-15-2-2)"),
				SDDL_REVISION_1,
				&mut Sd,
				None,
			)?;
			use windows::Win32::Security::{GetSecurityDescriptorDacl, GetSecurityDescriptorGroup, GetSecurityDescriptorOwner, InitializeSecurityDescriptor, SECURITY_DESCRIPTOR, SetSecurityDescriptorDacl, SetSecurityDescriptorGroup, SetSecurityDescriptorOwner, ACL, PSID};
			let (mut Present, mut Defaulted) = (windows::core::BOOL(0), windows::core::BOOL(0));
			let mut Dacl: *mut ACL = std::ptr::null_mut();
			GetSecurityDescriptorDacl(Sd, &mut Present, &mut Dacl, &mut Defaulted)?;
			let (mut Owner, mut Group) = (PSID::default(), PSID::default());
			GetSecurityDescriptorOwner(Sd, &mut Owner, &mut Defaulted)?;
			GetSecurityDescriptorGroup(Sd, &mut Group, &mut Defaulted)?;
			let Abs: &'static mut SECURITY_DESCRIPTOR = Box::leak(Box::new(SECURITY_DESCRIPTOR::default()));
			let Pabs = PSECURITY_DESCRIPTOR(Abs as *mut _ as *mut _);
			InitializeSecurityDescriptor(Pabs, 1)?;
			SetSecurityDescriptorDacl(Pabs, true, Some(Dacl), false)?;
			SetSecurityDescriptorOwner(Pabs, Some(Owner), false)?;
			SetSecurityDescriptorGroup(Pabs, Some(Group), false)?;
			let R = CoInitializeSecurity(Some(Pabs), -1, None, None, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IDENTIFY, None, EOAC_NONE, None);
			println!("CoInitializeSecurity: {R:?}");
		}
	}
	match Mode.as_str() {
		"launcher" | "explicit" => {
			let Dir = File.parent().unwrap();
			let F = StorageFile::GetFileFromPathAsync(&HSTRING::from(File.as_os_str()))?.join()?;
			let Folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(Dir.as_os_str()))?.join()?;
			let NoFilter: IIterable<HSTRING> = Vec::<HSTRING>::new().into();
			let Options = QueryOptions::CreateCommonFileQuery(windows::Storage::Search::CommonFileQuery::DefaultQuery, &NoFilter)?;
			Options.SetFolderDepth(FolderDepth::Shallow)?;
			let Query = Folder.CreateFileQueryWithOptions(&Options)?;
			println!("the query finds {} file(s) here", Query.GetItemCountAsync()?.join()?);
			let Launch = LauncherOptions::new()?;
			Launch.SetNeighboringFilesQuery(&Query)?;
			println!("TreatAsUntrusted before: {:?}", Launch.TreatAsUntrusted());
			if Mode == "explicit" {
				Launch.SetTreatAsUntrusted(false)?;
			}
			println!("launched: {:?}", Launcher::LaunchFileWithOptionsAsync(&F, &Launch)?.join());
			let Wait: u64 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(3000);
			std::thread::sleep(std::time::Duration::from_millis(Wait));
		}
		"activate" => {
			use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance};
			use windows::Win32::UI::Shell::{ApplicationActivationManager, IApplicationActivationManager, SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem, IShellItem};
			let W: Vec<u16> = File.as_os_str().encode_wide_z();
			let Item: IShellItem = unsafe { SHCreateItemFromParsingName(windows::core::PCWSTR(W.as_ptr()), None)? };
			let Arr: windows::Win32::UI::Shell::IShellItemArray = unsafe { SHCreateShellItemArrayFromShellItem(&Item)? };
			let M: IApplicationActivationManager = unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)? };
			let Pid = unsafe { M.ActivateForFile(windows::core::w!("Microsoft.Windows.Photos_8wekyb3d8bbwe!App"), &Arr, windows::core::w!("open"))? };
			println!("activated: pid {Pid}");
		}
		"activate_all" => {
			use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance};
			use windows::Win32::UI::Shell::{ApplicationActivationManager, IApplicationActivationManager, SHCreateShellItemArrayFromIDLists, SHParseDisplayName};
			use windows::Win32::UI::Shell::Common::ITEMIDLIST;
			let mut Files: Vec<std::path::PathBuf> = std::fs::read_dir(File.parent().unwrap())?.flatten().map(|E| E.path()).filter(|P| P.is_file() && P != &File).collect();
			Files.sort();
			Files.insert(0, File.clone());
			let mut Pidls: Vec<*const ITEMIDLIST> = Vec::new();
			for F in &Files {
				let W = F.as_os_str().encode_wide_z();
				let mut Pidl: *mut ITEMIDLIST = std::ptr::null_mut();
				unsafe { SHParseDisplayName(windows::core::PCWSTR(W.as_ptr()), None, &mut Pidl, 0, None)? };
				Pidls.push(Pidl);
			}
			let Arr = unsafe { SHCreateShellItemArrayFromIDLists(&Pidls)? };
			let M: IApplicationActivationManager = unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)? };
			let Pid = unsafe { M.ActivateForFile(windows::core::w!("Microsoft.Windows.Photos_8wekyb3d8bbwe!App"), &Arr, windows::core::w!("open"))? };
			println!("activated {} files: pid {Pid}", Files.len());
		}
		Other => anyhow::bail!("unknown mode {Other}"),
	}
	Ok(())

}

trait WideZ {
	fn encode_wide_z(&self) -> Vec<u16>;
}
impl WideZ for std::ffi::OsStr {
	fn encode_wide_z(&self) -> Vec<u16> {

		use std::os::windows::ffi::OsStrExt;
		self.encode_wide().chain(std::iter::once(0)).collect()

	}
}
