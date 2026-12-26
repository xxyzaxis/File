use std::path::PathBuf;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, TRUE, WPARAM};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, HBITMAP};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{DROPEFFECT_COPY, OleInitialize};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{CLSID_DragDropHelper, IDragSourceHelper, IDropTargetHelper, SHDRAGIMAGE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

unsafe extern "system" fn proc_(H: HWND, M: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
	unsafe { DefWindowProcW(H, M, Wp, Lp) }
}

fn pump(Ms: u64) {

	let Until = std::time::Instant::now() + std::time::Duration::from_millis(Ms);
	unsafe {
		let mut Msg = MSG::default();
		while std::time::Instant::now() < Until {
			while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
				let _ = TranslateMessage(&Msg);
				DispatchMessageW(&Msg);
			}
			std::thread::sleep(std::time::Duration::from_millis(10));
		}
	}

}

fn pictures() -> (usize, Option<(i32, i32)>) {

	unsafe extern "system" fn each(Hwnd: HWND, Lp: LPARAM) -> BOOL {

		unsafe {
			let mut Pid = 0u32;
			GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
			if Pid == GetCurrentProcessId() && IsWindowVisible(Hwnd).as_bool() {
				let mut Buf = [0u16; 32];
				let N = GetClassNameW(Hwnd, &mut Buf) as usize;
				if String::from_utf16_lossy(&Buf[..N]) == "SysDragImage" {
					let Out = &mut *(Lp.0 as *mut (usize, Option<(i32, i32)>));
					Out.0 += 1;
					let mut R = windows::Win32::Foundation::RECT::default();
					let _ = GetWindowRect(Hwnd, &mut R);
					Out.1.get_or_insert((R.left, R.top));
				}
			}
		}
		TRUE

	}
	let mut Out = (0usize, None);
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Out as *mut _ as isize));
	}
	Out

}

unsafe fn square() -> HBITMAP {

	let Info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: 48, biHeight: -48, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
	let mut Bits = std::ptr::null_mut();
	let Bmp = unsafe { CreateDIBSection(None, &Info, DIB_RGB_COLORS, &mut Bits, None, 0).unwrap() };
	let Px = unsafe { std::slice::from_raw_parts_mut(Bits as *mut u32, 48 * 48) };
	Px.fill(0xFFFF_6A1A);
	Bmp

}

fn main() -> anyhow::Result<()> {

	let Args: Vec<i32> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
	let (X, Y) = (Args.first().copied().unwrap_or(200), Args.get(1).copied().unwrap_or(200));
	let Dir = std::env::temp_dir().join(format!("fw-dragimage-{}", std::process::id()));
	std::fs::create_dir_all(&Dir)?;
	let File: PathBuf = Dir.join("a.txt");
	std::fs::write(&File, b"x")?;
	unsafe {
		OleInitialize(None)?;
		let Hinst = GetModuleHandleW(None)?;
		let Wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: Hinst.into(), lpszClassName: w!("foldwick.DragImageProbe"), ..Default::default() };
		RegisterClassW(&Wc);
		let Make = || {
			let H = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("foldwick.DragImageProbe"), w!(""), WS_POPUP, X, Y, 300, 200, None, None, Some(Hinst.into()), None).unwrap();
			let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
			H
		};
		for LeaveFirst in [false, true] {
			let Data = fw_win::dnd::data_object(std::slice::from_ref(&File))?;
			let Source: IDragSourceHelper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
			let Image = SHDRAGIMAGE { sizeDragImage: SIZE { cx: 48, cy: 48 }, ptOffset: POINT { x: 24, y: 24 }, hbmpDragImage: square(), crColorKey: COLORREF(0xFFFF_FFFF) };
			Source.InitializeFromBitmap(&Image, &Data)?;
			let Helper: IDropTargetHelper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
			let Hwnd = Make();
			pump(100);
			println!("--- the window is destroyed {}", if LeaveFirst { "after DragLeave" } else { "with nothing said to the helper" });
			println!("before the drag enters:      {:?}", pictures());
			let Pt = POINT { x: X + 150, y: Y + 100 };
			println!("DragEnter -> {:?}", Helper.DragEnter(Hwnd, &Data, &Pt, DROPEFFECT_COPY));
			pump(400);
			println!("over the window:             {:?}", pictures());
			if LeaveFirst {
				println!("DragLeave -> {:?}", Helper.DragLeave());
			}
			let _ = DestroyWindow(Hwnd);
			pump(600);
			println!("after the window is gone:    {:?}", pictures());
			drop(Helper);
			drop(Source);
			drop(Data);
			pump(600);
			println!("after the drag's objects go: {:?}", pictures());
			let Hidden = fw_win::dnd::hide_drag_images();
			println!("the sweep hid {Hidden}");
		}
	}
	let _ = std::fs::remove_dir_all(&Dir);
	Ok(())

}
