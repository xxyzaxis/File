use std::ffi::c_void;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, IClassFactory};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::SystemServices::SFGAO_FOLDER;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, Interface, Ref, Result, implement, w};

#[implement(IFileDialogEvents)]
struct Sink {
	renames: bool,
}

impl IFileDialogEvents_Impl for Sink_Impl {
	fn OnFileOk(&self, Pfd: Ref<IFileDialog>) -> Result<()> {

		let D = Pfd.ok()?;
		unsafe {
			let Arr = D.cast::<IFileOpenDialog>()?.GetSelectedItems()?;
			for I in 0..Arr.GetCount()? {
				let P = Arr.GetItemAt(I)?.GetDisplayName(SIGDN_FILESYSPATH)?;
				println!("SINK OnFileOk selected {}", P.to_string().unwrap_or_default());
				CoTaskMemFree(Some(P.0 as *const c_void));
			}
		}
		Ok(())

	}
	fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> {
		Ok(())
	}
	fn OnFolderChange(&self, _: Ref<IFileDialog>) -> Result<()> {

		println!("SINK OnFolderChange");
		Ok(())

	}
	fn OnSelectionChange(&self, Pfd: Ref<IFileDialog>) -> Result<()> {

		if !self.renames {
			return Ok(());
		}
		let D = Pfd.ok()?;
		unsafe {
			let Folder = D.GetCurrentSelection()?.GetAttributes(SFGAO_FOLDER).is_ok_and(|A| A.0 & SFGAO_FOLDER.0 != 0);
			D.SetOkButtonLabel(if Folder { w!("Select Folder") } else { w!("Open") })?;
		}
		Ok(())

	}
	fn OnShareViolation(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
		Ok(FDESVR_DEFAULT)
	}
	fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
		Ok(())
	}
	fn OnOverwrite(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_OVERWRITE_RESPONSE> {
		Ok(FDEOR_DEFAULT)
	}
}

fn stand_in_picker(Pipe: &str) {

	use foldwick_dialog::proto::{Request, Response, read_msg, write_msg};
	let mut F = std::fs::OpenOptions::new().read(true).write(true).open(Pipe).expect("the request's pipe");
	let Req: Request = read_msg(&mut F).expect("a request");
	println!("PICKER mode {:?}, ok label {:?}, folder label {:?}", Req.mode, Req.ok_label, Req.folder_label);
	let Answer = std::env::var("FW_PROBE_ANSWER").unwrap_or_default();
	let Resp = match Answer.as_str() {
		"folder" => Response { ok: true, paths: Req.folder.clone().into_iter().collect(), filter_index: Req.filter_index, windows: false },
		A if A.starts_with("file:") => Response { ok: true, paths: vec![A["file:".len()..].to_string()], filter_index: Req.filter_index, windows: false },
		_ => Response { ok: false, paths: Vec::new(), filter_index: Req.filter_index, windows: false },
	};
	write_msg(&mut F, &Resp).expect("the answer");

}

fn main() -> Result<()> {

	let Args: Vec<String> = std::env::args().collect();
	if Args.get(1).map(String::as_str) == Some("--pick") {
		stand_in_picker(Args.get(2).map(String::as_str).unwrap_or_default());
		return Ok(());
	}
	let Mode = Args.get(1).map(String::as_str).unwrap_or("open");
	let Start = Args.get(2).cloned().unwrap_or_else(|| std::env::temp_dir().to_string_lossy().into_owned());
	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		let Dll = std::env::var_os("FW_PROBE_DLL")
			.map(std::path::PathBuf::from)
			.unwrap_or_else(|| std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("foldwick_dialog.dll"));
		let Lib = LoadLibraryW(&HSTRING::from(Dll.as_os_str()))?;
		let F: unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT =
			std::mem::transmute(GetProcAddress(Lib, windows::core::s!("DllGetClassObject")).unwrap());
		let Clsid = if Mode == "save" { FileSaveDialog } else { FileOpenDialog };
		let mut Cf: *mut c_void = std::ptr::null_mut();
		F(&Clsid, &IClassFactory::IID, &mut Cf).ok()?;
		let Cf = IClassFactory::from_raw(Cf);
		let D: IFileDialog = Cf.CreateInstance::<Option<&IUnknown>, IFileDialog>(None)?;
		D.SetTitle(w!("Probe"))?;
		let Specs = [
			COMDLG_FILTERSPEC { pszName: w!("Text"), pszSpec: w!("*.txt;*.md") },
			COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") },
		];
		if Mode != "folder" {
			D.SetFileTypes(&Specs)?;
			D.SetFileTypeIndex(1)?;
		}
		let mut Opts = D.GetOptions()?;
		if Mode == "folder" {
			Opts |= FOS_PICKFOLDERS;
		}
		if Mode == "multi" {
			Opts |= FOS_ALLOWMULTISELECT;
		}
		if Mode == "save" {
			D.SetFileName(w!("notlar"))?;
			D.SetDefaultExtension(w!("txt"))?;
		}
		D.SetOptions(Opts)?;
		let Folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(Start.as_str()), None)?;
		D.SetFolder(&Folder)?;
		if Mode == "both" || Mode == "plainsink" {
			let Sink: IFileDialogEvents = Sink { renames: Mode == "both" }.into();
			D.Advise(&Sink)?;
		}
		match D.Show(None) {
			Ok(()) if Mode == "multi" => {
				let Arr = D.cast::<IFileOpenDialog>()?.GetResults()?;
				for I in 0..Arr.GetCount()? {
					let P = Arr.GetItemAt(I)?.GetDisplayName(SIGDN_FILESYSPATH)?;
					println!("RESULT {}", P.to_string().unwrap_or_default());
					CoTaskMemFree(Some(P.0 as *const c_void));
				}
			}
			Ok(()) => {
				let Item = D.GetResult()?;
				let P = Item.GetDisplayName(SIGDN_FILESYSPATH)?;
				println!("RESULT {} (type {})", P.to_string().unwrap_or_default(), D.GetFileTypeIndex().unwrap_or(0));
				CoTaskMemFree(Some(P.0 as *const c_void));
			}
			Err(E) => println!("CANCELLED {:?}", E.code()),
		}
	}
	Ok(())

}
