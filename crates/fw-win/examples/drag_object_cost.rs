fn main() {

	let n: usize = std::env::args().nth(1).and_then(|A| A.parse().ok()).unwrap_or(20_000);
	let Dir = std::env::temp_dir().join(format!("fw-drag-cost-{}", std::process::id()));
	std::fs::create_dir_all(&Dir).unwrap();
	let Items: Vec<_> = (0..n).map(|I| Dir.join(format!("picture {I:05}.jpg"))).collect();
	for P in &Items {
		std::fs::write(P, b"").unwrap();
	}
	fw_win::shell::ensure_com();
	let T = std::time::Instant::now();
	let R = fw_win::dnd::data_object(&Items);
	println!("{n} items: data object {} in {:.2} s", if R.is_ok() { "made" } else { "failed" }, T.elapsed().as_secs_f64());
	if let Ok(O) = &R {
		use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
		use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
		let F = FORMATETC { cfFormat: 15, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
		match unsafe { O.GetData(&F) } {
			Ok(M) => unsafe {
				let H = HDROP(M.u.hGlobal.0);
				let Count = DragQueryFileW(H, u32::MAX, None);
				let mut Buf = [0u16; 520];
				let Len = DragQueryFileW(H, Count - 1, Some(&mut Buf)) as usize;
				let Last = String::from_utf16_lossy(&Buf[..Len]);
				println!("file list: {Count} files, last {Last}");
				assert_eq!(Count as usize, n);
				assert_eq!(std::path::Path::new(&Last), Items[n - 1].as_path());
			},
			Err(E) => println!("no file list: {E}"),
		}
	}
	drop(R);
	let _ = std::fs::remove_dir_all(&Dir);

}
