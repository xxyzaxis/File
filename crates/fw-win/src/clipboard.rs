use std::mem::ManuallyDrop;
use std::path::PathBuf;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, POINT};
use windows::Win32::System::DataExchange::{
	CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
	OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{CF_HDROP, OleFlushClipboard, OleSetClipboard, ReleaseStgMedium};
use windows::Win32::UI::Shell::{DROPFILES, DragQueryFileW, HDROP};
use windows::core::{HRESULT, Interface, w};

use crate::fileops::Transfer;
use crate::wide::wide;

thread_local! {
	static SHELL_COPY: std::cell::RefCell<Option<IDataObject>> = const { std::cell::RefCell::new(None) };
}

pub(crate) struct Guard;
impl Drop for Guard {
	fn drop(&mut self) {
		unsafe {
			let _ = CloseClipboard();
		}
	}
}

pub(crate) fn open(Owner: HWND) -> anyhow::Result<Guard> {

	for _ in 0..10 {
		if unsafe { OpenClipboard(Some(Owner)) }.is_ok() {
			return Ok(Guard);
		}
		std::thread::sleep(std::time::Duration::from_millis(15));
	}
	anyhow::bail!(crate::tr::tr("pano açılamadı"))

}

pub(crate) unsafe fn alloc(Bytes: &[u8]) -> anyhow::Result<HGLOBAL> {
	unsafe {
		let H = GlobalAlloc(GMEM_MOVEABLE, Bytes.len())?;
		let P = GlobalLock(H) as *mut u8;
		std::ptr::copy_nonoverlapping(Bytes.as_ptr(), P, Bytes.len());
		let _ = GlobalUnlock(H);
		Ok(H)
	}
}

pub fn clear(Owner: HWND) -> anyhow::Result<()> {
	clear_with_sequence(Owner).map(|_| ())
}

pub fn clear_with_sequence(Owner: HWND) -> anyhow::Result<u32> {

	let _g = open(Owner)?;
	unsafe { EmptyClipboard()? };
	Ok(sequence())

}

pub fn sequence() -> u32 {
	unsafe { GetClipboardSequenceNumber() }
}

pub fn set_files(Owner: HWND, Paths: &[PathBuf], Kind: Transfer) -> anyhow::Result<()> {

	if Kind == Transfer::Copy && Paths.len() > 1 && crate::sta::is_clipboard_owner(Owner) && copy_shell_selection(Paths).is_ok() {
		return Ok(());
	}
	let Header = DROPFILES {
		pFiles: std::mem::size_of::<DROPFILES>() as u32,
		pt: POINT::default(),
		fNC: false.into(),
		fWide: true.into(),
	};
	let mut Bytes = Vec::new();
	Bytes.extend_from_slice(unsafe {
		std::slice::from_raw_parts(&Header as *const _ as *const u8, std::mem::size_of::<DROPFILES>())
	});
	for P in Paths {
		for C in wide(P) {
			Bytes.extend_from_slice(&C.to_le_bytes());
		}
	}
	Bytes.extend_from_slice(&[0, 0]);
	let Effect = match Kind {
		Transfer::Copy => 1u32 | 4u32,
		Transfer::Move => 2u32,
	};
	let _g = open(Owner)?;
	unsafe {
		EmptyClipboard()?;
		let H = alloc(&Bytes)?;
		SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(H.0)))?;
		let Fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
		let H2 = alloc(&Effect.to_le_bytes())?;
		SetClipboardData(Fmt, Some(HANDLE(H2.0)))?;
		if Kind == Transfer::Copy && Paths.len() == 1 {
			let Fmt = RegisterClipboardFormatW(w!("FileNameW"));
			let Filename = &Bytes[std::mem::size_of::<DROPFILES>()..Bytes.len() - 2];
			if Fmt != 0 && let Ok(Name) = alloc(Filename)
				&& SetClipboardData(Fmt, Some(HANDLE(Name.0))).is_err()
			{
				let _ = GlobalFree(Some(Name));
			}
		}
		if let Some(Cida) = shell_id_list(Paths) {
			let Fmt = RegisterClipboardFormatW(w!("Shell IDList Array"));
			if let Ok(H3) = alloc(&Cida) {
				let _ = SetClipboardData(Fmt, Some(HANDLE(H3.0)));
			}
		}
	}
	Ok(())

}

fn copy_shell_selection(Paths: &[PathBuf]) -> anyhow::Result<()> {

	let Data = crate::dnd::data_object(Paths)?;
	let DropFormat = FORMATETC {
		cfFormat: CF_HDROP.0,
		ptd: std::ptr::null_mut(),
		dwAspect: DVASPECT_CONTENT.0,
		lindex: -1,
		tymed: TYMED_HGLOBAL.0 as u32,
	};
	unsafe {
		Data.QueryGetData(&DropFormat).ok()?;
		let EffectFormat = RegisterClipboardFormatW(w!("Preferred DropEffect"));
		anyhow::ensure!(EffectFormat != 0, "could not register Preferred DropEffect");
		let Format = FORMATETC { cfFormat: EffectFormat as u16, ..DropFormat };
		let mut Medium = STGMEDIUM {
			tymed: TYMED_HGLOBAL.0 as u32,
			u: STGMEDIUM_0 { hGlobal: alloc(&(1u32 | 4u32).to_le_bytes())? },
			pUnkForRelease: ManuallyDrop::new(None),
		};
		if let Err(Error) = Data.SetData(&Format, &Medium, true) {
			ReleaseStgMedium(&mut Medium);
			return Err(Error.into());
		}
		OleSetClipboard(&Data)?;
	}
	let Pending = !flush_shell_copy(&Data);
	SHELL_COPY.with(|Copy| Copy.replace(Pending.then_some(Data)));
	Ok(())

}

fn flush_shell_copy(Data: &IDataObject) -> bool {

	use windows::Win32::Foundation::{CLIPBRD_E_CANT_OPEN, S_OK};
	windows::core::link!("ole32.dll" "system" fn OleIsCurrentClipboard(Data: *mut std::ffi::c_void) -> HRESULT);
	for _ in 0..10 {
		if unsafe { OleIsCurrentClipboard(Data.as_raw()) } != S_OK {
			return false;
		}
		match unsafe { OleFlushClipboard() } {
			Ok(()) => return true,
			Err(Error) if Error.code() == CLIPBRD_E_CANT_OPEN => {
				std::thread::sleep(std::time::Duration::from_millis(20));
			}
			Err(_) => return false,
		}
	}
	false

}

pub fn flush_on_exit() {

	let (Done, Wait) = std::sync::mpsc::channel();
	crate::sta::run_clipboard_if_started(move |_| {
		if let Some(Data) = SHELL_COPY.with(|Copy| Copy.take()) {
			flush_shell_copy(&Data);
		}
		let _ = Done.send(());
	});
	let _ = Wait.recv_timeout(std::time::Duration::from_secs(2));

}

fn shell_id_list(Paths: &[PathBuf]) -> Option<Vec<u8>> {

	use windows::Win32::UI::Shell::Common::ITEMIDLIST;
	use windows::Win32::UI::Shell::{ILClone, ILFindLastID, ILFree, ILGetSize, ILRemoveLastID, SHParseDisplayName};
	use windows::core::PCWSTR;

	let Parent = Paths.first()?.parent()?.to_path_buf();
	if Paths.iter().any(|P| P.parent() != Some(Parent.as_path())) {
		return None;
	}
	unsafe fn bytes_of(Pidl: *const ITEMIDLIST) -> Vec<u8> {
		unsafe { std::slice::from_raw_parts(Pidl as *const u8, ILGetSize(Some(Pidl)) as usize).to_vec() }
	}
	unsafe {
		let mut Folder: *mut ITEMIDLIST = std::ptr::null_mut();
		let First = wide(&Paths[0]);
		SHParseDisplayName(PCWSTR(First.as_ptr()), None, &mut Folder, 0, None).ok()?;
		if Folder.is_null() {
			return None;
		}
		let mut Parts: Vec<Vec<u8>> = Vec::new();
		let Up = ILClone(Folder);
		let mut IsOk = !Up.is_null();
		if IsOk {
			let _ = ILRemoveLastID(Some(Up));
			Parts.push(bytes_of(Up));
			ILFree(Some(Up));
		}
		ILFree(Some(Folder));
		if !IsOk {
			return None;
		}
		for P in Paths {
			let W = wide(P);
			let mut Item: *mut ITEMIDLIST = std::ptr::null_mut();
			if SHParseDisplayName(PCWSTR(W.as_ptr()), None, &mut Item, 0, None).is_err() || Item.is_null() {
				IsOk = false;
				break;
			}
			Parts.push(bytes_of(ILFindLastID(Item)));
			ILFree(Some(Item));
		}
		if !IsOk {
			return None;
		}
		let N = Paths.len() as u32;
		let Head = 4 + 4 * (N + 1);
		let mut Out = Vec::new();
		Out.extend_from_slice(&N.to_le_bytes());
		let mut At = Head;
		for Part in &Parts {
			Out.extend_from_slice(&At.to_le_bytes());
			At += Part.len() as u32;
		}
		for Part in &Parts {
			Out.extend_from_slice(Part);
		}
		Some(Out)
	}

}

pub fn has_files() -> bool {
	unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() }
}

pub fn can_paste() -> bool {
	has_files() || crate::vfiles::clipboard_has() || has_picture_or_text()
}

pub enum Content {
	Png(Vec<u8>),
	Rgba { w: u32, h: u32, rgba: Vec<u8> },
	Text(String),
}

pub(crate) fn png_format() -> u32 {
	unsafe { RegisterClipboardFormatW(w!("PNG")) }
}

pub fn has_picture_or_text() -> bool {

	use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_UNICODETEXT};
	unsafe {
		[png_format(), CF_DIB.0 as u32, CF_DIBV5.0 as u32, CF_UNICODETEXT.0 as u32].into_iter().any(|F| IsClipboardFormatAvailable(F).is_ok())
	}

}

pub fn get_content(Owner: HWND) -> anyhow::Result<Option<Content>> {

	use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_UNICODETEXT};
	unsafe fn bytes_of(H: HANDLE) -> Vec<u8> {
		unsafe {
			let Hg = HGLOBAL(H.0);
			let N = GlobalSize(Hg);
			let P = GlobalLock(Hg) as *const u8;
			if P.is_null() {
				return Vec::new();
			}
			let V = std::slice::from_raw_parts(P, N).to_vec();
			let _ = GlobalUnlock(Hg);
			V
		}
	}
	if !has_picture_or_text() {
		return Ok(None);
	}
	let _g = open(Owner)?;
	unsafe {
		if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok()
			&& let Ok(H) = GetClipboardData(CF_UNICODETEXT.0 as u32)
		{
			let B = bytes_of(H);
			let Units: Vec<u16> = B.chunks_exact(2).map(|C| u16::from_le_bytes([C[0], C[1]])).take_while(|&U| U != 0).collect();
			let Text = String::from_utf16_lossy(&Units);
			if !Text.trim().is_empty() {
				return Ok(Some(Content::Text(Text)));
			}
		}
		if IsClipboardFormatAvailable(png_format()).is_ok()
			&& let Ok(H) = GetClipboardData(png_format())
		{
			let Png = bytes_of(H);
			if !Png.is_empty() {
				return Ok(Some(Content::Png(Png)));
			}
		}
		for F in [CF_DIBV5.0 as u32, CF_DIB.0 as u32] {
			if IsClipboardFormatAvailable(F).is_ok()
				&& let Ok(H) = GetClipboardData(F)
				&& let Some((W, H, Rgba)) = dib_to_rgba(&bytes_of(H))
			{
				return Ok(Some(Content::Rgba { w: W, h: H, rgba: Rgba }));
			}
		}
	}
	Ok(None)

}

pub fn dib_to_rgba(Dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {

	let U32At = |I: usize| Dib.get(I..I + 4).map(|B| u32::from_le_bytes(B.try_into().unwrap()));
	let Size = U32At(0)? as usize;
	let Width = U32At(4)? as i32;
	let Height = U32At(8)? as i32;
	let Bits = u16::from_le_bytes(Dib.get(14..16)?.try_into().unwrap()) as usize;
	let Compression = U32At(16)?;
	let ColorsUsed = U32At(32)? as usize;
	if Size < 40 || Width <= 0 || Height == 0 || !matches!(Bits, 24 | 32) || !matches!(Compression, 0 | 3) {
		return None;
	}
	let (W, H, TopDown) = (Width as usize, Height.unsigned_abs() as usize, Height < 0);
	if W.checked_mul(H)? > (1 << 28) {
		return None;
	}
	let Start = Size + if Compression == 3 && Size == 40 { 12 } else { 0 } + ColorsUsed.min(256) * 4;
	let Stride = (W * Bits).div_ceil(32) * 4;
	let Px = Dib.get(Start..Start.checked_add(Stride.checked_mul(H)?)?)?;
	let mut Rgba = Vec::with_capacity(W * H * 4);
	for Row in 0..H {
		let Src = if TopDown { Row } else { H - 1 - Row };
		let Line = &Px[Src * Stride..Src * Stride + Stride];
		if Bits == 32 {
			Rgba.extend(Line[..W * 4].chunks_exact(4).flat_map(|P| [P[2], P[1], P[0], P[3]]));
		} else {
			Rgba.extend(Line[..W * 3].chunks_exact(3).flat_map(|P| [P[2], P[1], P[0], 255]));
		}
	}
	if Bits == 32 && Rgba.chunks_exact(4).all(|P| P[3] == 0) {
		Rgba.chunks_exact_mut(4).for_each(|P| P[3] = 255);
	}
	Some((W as u32, H as u32, Rgba))

}

pub fn get_files(Owner: HWND) -> anyhow::Result<Option<(Vec<PathBuf>, Transfer)>> {

	if !has_files() {
		return Ok(None);
	}
	let _g = open(Owner)?;
	unsafe {
		let H = GetClipboardData(CF_HDROP.0 as u32)?;
		let Hdrop = HDROP(H.0);
		let N = DragQueryFileW(Hdrop, u32::MAX, None);
		let mut Out = Vec::with_capacity(N as usize);
		for I in 0..N {
			let Len = DragQueryFileW(Hdrop, I, None) as usize;
			let mut Buf = vec![0u16; Len + 1];
			DragQueryFileW(Hdrop, I, Some(&mut Buf));
			Out.push(PathBuf::from(String::from_utf16_lossy(&Buf[..Len])));
		}
		let Fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
		let mut Kind = Transfer::Copy;
		if let Ok(He) = GetClipboardData(Fmt) {
			let Hg = HGLOBAL(He.0);
			if GlobalSize(Hg) >= 4 {
				let P = GlobalLock(Hg) as *const u32;
				if !P.is_null() {
					if *P & 2u32 != 0 {
						Kind = Transfer::Move;
					}
					let _ = GlobalUnlock(Hg);
				}
			}
		}
		if Out.iter().any(|P| fw_core::hyperdrive::is_cloud(P)) { return Ok(None); }
		Ok(Some((Out, Kind)))
	}

}

pub fn set_image(Owner: HWND, W: u32, H: u32, Rgba: &[u8], Png: &[u8]) -> anyhow::Result<()> {

	use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
	use windows::Win32::System::Ole::CF_DIB;
	let Size = W.checked_mul(H).and_then(|N| N.checked_mul(4));
	anyhow::ensure!(Size.is_some_and(|N| Rgba.len() == N as usize) && W <= i32::MAX as u32 && H <= i32::MAX as u32, "picture size");
	let Header = BITMAPINFOHEADER {
		biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
		biWidth: W as i32,
		biHeight: H as i32,
		biPlanes: 1,
		biBitCount: 32,
		biCompression: BI_RGB.0,
		biSizeImage: Size.unwrap_or(0),
		..Default::default()
	};
	let mut Dib = Vec::with_capacity(std::mem::size_of::<BITMAPINFOHEADER>() + Rgba.len());
	Dib.extend_from_slice(unsafe { std::slice::from_raw_parts(&Header as *const _ as *const u8, std::mem::size_of::<BITMAPINFOHEADER>()) });
	for Row in (0..H as usize).rev() {
		for Px in Rgba[Row * W as usize * 4..(Row + 1) * W as usize * 4].chunks_exact(4) {
			Dib.extend_from_slice(&[Px[2], Px[1], Px[0], Px[3]]);
		}
	}
	let _g = open(Owner)?;
	unsafe {
		EmptyClipboard()?;
		SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(alloc(&Dib)?.0)))?;
		let Fmt = RegisterClipboardFormatW(w!("PNG"));
		SetClipboardData(Fmt, Some(HANDLE(alloc(Png)?.0)))?;
	}
	Ok(())

}

#[cfg(test)]
mod dib_tests {
	use super::*;

	fn header(W: i32, H: i32, Bits: u16) -> Vec<u8> {

		let mut V = vec![0u8; 40];
		V[0..4].copy_from_slice(&40u32.to_le_bytes());
		V[4..8].copy_from_slice(&W.to_le_bytes());
		V[8..12].copy_from_slice(&H.to_le_bytes());
		V[12..14].copy_from_slice(&1u16.to_le_bytes());
		V[14..16].copy_from_slice(&Bits.to_le_bytes());
		V

	}

	#[test]
	fn a_bottom_up_24_bit_bitmap_comes_out_top_row_first_with_its_row_padding() {

		let mut D = header(1, 2, 24);
		D.extend_from_slice(&[255, 0, 0, 0]);
		D.extend_from_slice(&[0, 0, 255, 0]);
		let (W, H, Rgba) = dib_to_rgba(&D).unwrap();
		assert_eq!((W, H), (1, 2));
		assert_eq!(Rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);

	}

	#[test]
	fn a_top_down_32_bit_bitmap_keeps_its_alpha_or_becomes_opaque_when_it_has_none() {

		let mut D = header(2, -1, 32);
		D.extend_from_slice(&[1, 2, 3, 128, 4, 5, 6, 0]);
		assert_eq!(dib_to_rgba(&D).unwrap().2, vec![3, 2, 1, 128, 6, 5, 4, 0]);
		let mut D = header(2, -1, 32);
		D.extend_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0]);
		assert_eq!(dib_to_rgba(&D).unwrap().2, vec![3, 2, 1, 255, 6, 5, 4, 255]);

	}

	#[test]
	fn a_short_or_unsupported_block_is_none() {

		let mut D = header(2, 2, 32);
		D.extend_from_slice(&[0; 8]);
		assert!(dib_to_rgba(&D).is_none());
		assert!(dib_to_rgba(&header(2, 2, 8)).is_none());
		assert!(dib_to_rgba(&[0; 10]).is_none());

	}
}

#[cfg(test)]
mod cida_tests {
	use super::*;

	#[test]
	fn item_list_names_the_folder_then_each_item() {

		let Dir = std::env::temp_dir();
		let (a, B) = (Dir.join("fw_cida_a.txt"), Dir.join("fw_cida_b.txt"));
		std::fs::write(&a, b"a").unwrap();
		std::fs::write(&B, b"b").unwrap();
		let Cida = shell_id_list(&[a.clone(), B.clone()]).expect("two files of one folder");
		let U = |I: usize| u32::from_le_bytes(Cida[I..I + 4].try_into().unwrap());
		assert_eq!(U(0), 2);
		assert_eq!(U(4) as usize, 16, "the folder's list follows the three offsets");
		assert!(U(8) > U(4) && U(12) > U(8) && (U(12) as usize) < Cida.len());
		assert!(shell_id_list(&[a.clone(), Dir.parent().unwrap().join("x.txt")]).is_none());
		let _ = (std::fs::remove_file(a), std::fs::remove_file(B));

	}
}
