#[cfg(windows)]
fn main() {

	use windows::Win32::Graphics::Gdi::{CreateDCW, DeleteDC, TextOutW};
	use windows::Win32::Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoInitializeEx, CoRegisterClassObject, IClassFactory, REGCLS_MULTIPLEUSE};
	use windows::Win32::UI::Shell::FileSaveDialog;
	use windows::core::{GUID, IUnknown, Interface, PCWSTR, w};

	let Cfg = std::env::temp_dir().join("fw-print-pdf-cfg");
	let _ = std::fs::create_dir_all(&Cfg);
	unsafe { std::env::set_var("FOLDWICK_CONFIG_DIR", &Cfg) };
	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		let mut F: *mut std::ffi::c_void = std::ptr::null_mut();
		let Hr = foldwick_dialog::DllGetClassObject(&FileSaveDialog as *const GUID, &IClassFactory::IID, &mut F);
		assert!(Hr.is_ok(), "class object: {Hr:?}");
		let Factory = IClassFactory::from_raw(F);
		let Unk: IUnknown = Factory.cast().unwrap();
		let Cookie = CoRegisterClassObject(&FileSaveDialog, &Unk, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE).expect("register");
		println!("FileSaveDialog served by this build (cookie {Cookie})");

		let Dc = CreateDCW(w!("WINSPOOL"), w!("Microsoft Print to PDF"), PCWSTR::null(), None);
		assert!(!Dc.is_invalid(), "no printer DC");
		let Di = DOCINFOW { cbSize: std::mem::size_of::<DOCINFOW>() as i32, lpszDocName: w!("foldwick print test"), ..Default::default() };
		let Job = StartDocW(Dc, &Di);
		println!("StartDoc -> {Job}");
		if Job > 0 {
			StartPage(Dc);
			let Text: Vec<u16> = "foldwick print test".encode_utf16().collect();
			let _ = TextOutW(Dc, 200, 200, &Text);
			EndPage(Dc);
			println!("EndDoc -> {}", EndDoc(Dc));
		}
		let _ = DeleteDC(Dc);
	}

}

#[cfg(not(windows))]
fn main() {}
