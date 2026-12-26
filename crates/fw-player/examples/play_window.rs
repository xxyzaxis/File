use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
	CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, MSG, PM_REMOVE,
	PeekMessageW, PostQuitMessage, RegisterClassW, SW_SHOW, ShowWindow, TranslateMessage, WM_DESTROY, WM_QUIT, WNDCLASSW,
	WS_OVERLAPPEDWINDOW,
};
use windows::core::w;

fn shot(Hwnd: HWND, Path: &str) {

	use windows::Win32::Graphics::Gdi::*;
	use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
	use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
	unsafe {
		let mut R = RECT::default();
		let _ = GetWindowRect(Hwnd, &mut R);
		let (W, H) = (R.right - R.left, R.bottom - R.top);
		let Screen = GetDC(None);
		let Mem = CreateCompatibleDC(Some(Screen));
		let Bmp = CreateCompatibleBitmap(Screen, W, H);
		let Old = SelectObject(Mem, Bmp.into());
		let _ = PrintWindow(Hwnd, Mem, PRINT_WINDOW_FLAGS(2));
		let mut Bi = BITMAPINFO::default();
		Bi.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: W, biHeight: H, biPlanes: 1, biBitCount: 24, ..Default::default() };
		let Stride = ((W * 3 + 3) & !3) as usize;
		let mut Px = vec![0u8; Stride * H as usize];
		GetDIBits(Mem, Bmp, 0, H as u32, Some(Px.as_mut_ptr() as *mut _), &mut Bi, DIB_RGB_COLORS);
		SelectObject(Mem, Old);
		let _ = DeleteObject(Bmp.into());
		let _ = DeleteDC(Mem);
		ReleaseDC(None, Screen);
		let mut F = Vec::new();
		let Size = 54 + Px.len() as u32;
		F.extend_from_slice(b"BM");
		F.extend_from_slice(&Size.to_le_bytes());
		F.extend_from_slice(&0u32.to_le_bytes());
		F.extend_from_slice(&54u32.to_le_bytes());
		F.extend_from_slice(&40u32.to_le_bytes());
		F.extend_from_slice(&W.to_le_bytes());
		F.extend_from_slice(&H.to_le_bytes());
		F.extend_from_slice(&1u16.to_le_bytes());
		F.extend_from_slice(&24u16.to_le_bytes());
		F.extend_from_slice(&[0u8; 24]);
		F.extend_from_slice(&Px);
		let _ = std::fs::write(Path, F);
	}

}

unsafe extern "system" fn proc(H: HWND, M: u32, W: WPARAM, L: LPARAM) -> LRESULT {

	if M == WM_DESTROY {
		unsafe { PostQuitMessage(0) };
		return LRESULT(0);
	}
	unsafe { DefWindowProcW(H, M, W, L) }

}

fn main() -> anyhow::Result<()> {

	let Path = std::env::args().nth(1).expect("video yolu");
	let Sound = std::env::args().any(|A| A == "--sound");
	let ShotPath = std::env::args().skip_while(|A| A != "--shot").nth(1);
	let Started = std::time::Instant::now();
	let mut ShotDone = false;
	let Media = fw_player::open(std::path::Path::new(&Path))?;
	unsafe {
		let Inst = GetModuleHandleW(None)?;
		let Wc = WNDCLASSW {
			style: CS_HREDRAW | CS_VREDRAW,
			lpfnWndProc: Some(proc),
			hInstance: Inst.into(),
			lpszClassName: w!("fw_player_trial"),
			..Default::default()
		};
		RegisterClassW(&Wc);
		let Hwnd = CreateWindowExW(
			Default::default(),
			w!("fw_player_trial"),
			w!("fw-player deneme"),
			WS_OVERLAPPEDWINDOW,
			CW_USEDEFAULT,
			CW_USEDEFAULT,
			660,
			400,
			None,
			None,
			Some(Inst.into()),
			None,
		)?;
		let _ = ShowWindow(Hwnd, SW_SHOW);
		let mut presenter = fw_player::Presenter::new(Hwnd.0 as isize)?;
		let Sink: Box<dyn fw_player::AudioSink> = if Sound { fw_player::wasapi_sink()? } else { Box::new(fw_player::NullSink::new(48000, 2)) };
		let mut Player = fw_player::Player::new(Media, Sink);
		Player.play();
		let mut Shown = f64::NAN;
		let mut Frames = 0u32;
		loop {
			let mut Msg = MSG::default();
			while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
				if Msg.message == WM_QUIT {
					println!("{Frames} kare gösterildi");
					return Ok(());
				}
				let _ = TranslateMessage(&Msg);
				DispatchMessageW(&Msg);
			}
			let mut Rc = RECT::default();
			let _ = GetClientRect(Hwnd, &mut Rc);
			presenter.resize((Rc.right - Rc.left) as u32, (Rc.bottom - Rc.top) as u32);
			if let Some(F) = Player.current_frame() {
				if F.pts != Shown {
					Shown = F.pts;
					Frames += 1;
					presenter.present(&F);
				}
			}
			if let Some(P) = ShotPath.as_deref().filter(|_| !ShotDone && Started.elapsed() > Duration::from_millis(1500)) {
				shot(Hwnd, P);
				ShotDone = true;
			}
			if Player.state().ended {
				println!("{Frames} kare gösterildi, {:?}", Player.state());
				return Ok(());
			}
			std::thread::sleep(Duration::from_millis(4));
		}
	}

}
