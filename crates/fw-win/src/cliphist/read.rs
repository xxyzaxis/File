use std::path::PathBuf;

use fw_core::cliphist::privacy::{self, FORMAT_CAN_INCLUDE, Present, SkipReason, Verdict};
use fw_core::cliphist::Kept;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
	EnumClipboardFormats, GetClipboardData, GetClipboardFormatNameW, IsClipboardFormatAvailable, RegisterClipboardFormatW,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::w;

use crate::clipboard::{open, png_format};

const MAX_BLOCK: usize = 8 << 20;

pub enum Outcome {
	Skipped(SkipReason),
	Nothing,
	Item(Kept),
}

unsafe fn block(H: HANDLE) -> Option<Vec<u8>> {
	unsafe {
		let Hg = HGLOBAL(H.0);
		let N = GlobalSize(Hg);
		if N == 0 || N > MAX_BLOCK {
			return None;
		}
		let P = GlobalLock(Hg) as *const u8;
		if P.is_null() {
			return None;
		}
		let V = std::slice::from_raw_parts(P, N).to_vec();
		let _ = GlobalUnlock(Hg);
		Some(V)
	}
}

unsafe fn registered_names() -> Vec<String> {

	let mut Out = Vec::new();
	let mut F = 0u32;
	for _ in 0..512 {
		F = unsafe { EnumClipboardFormats(F) };
		if F == 0 {
			break;
		}
		let mut Buf = [0u16; 128];
		let N = unsafe { GetClipboardFormatNameW(F, &mut Buf) };
		if N > 0 {
			Out.push(String::from_utf16_lossy(&Buf[..N as usize]));
		}
	}
	Out

}

pub fn snapshot(Owner: HWND, OwnWrite: bool) -> anyhow::Result<Outcome> {

	let _g = open(Owner)?;
	unsafe {
		let Names = registered_names();
		let CanInclude = if Names.iter().any(|N| N.eq_ignore_ascii_case(FORMAT_CAN_INCLUDE)) {
			let Fmt = RegisterClipboardFormatW(windows::core::PCWSTR(crate::wide::wide(FORMAT_CAN_INCLUDE).as_ptr()));
			GetClipboardData(Fmt).ok().and_then(|H| block(H)).and_then(|B| B.get(..4).map(|D| u32::from_le_bytes([D[0], D[1], D[2], D[3]])))
		} else {
			None
		};
		let Refs: Vec<&str> = Names.iter().map(String::as_str).collect();
		if let Verdict::Skip(Why) = privacy::decide(&Present { names: &Refs, can_include_dword: CanInclude }, OwnWrite) {
			return Ok(Outcome::Skipped(Why));
		}

		if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok()
			&& let Ok(H) = GetClipboardData(CF_HDROP.0 as u32)
		{
			let Hdrop = HDROP(H.0);
			let N = DragQueryFileW(Hdrop, u32::MAX, None) as usize;
			let mut Paths = Vec::with_capacity(N.min(500usize));
			for I in 0..N.min(500usize) {
				let Len = DragQueryFileW(Hdrop, I as u32, None) as usize;
				let mut Buf = vec![0u16; Len + 1];
				DragQueryFileW(Hdrop, I as u32, Some(&mut Buf));
				Paths.push(PathBuf::from(String::from_utf16_lossy(&Buf[..Len])));
			}
			let Fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
			let Move = GetClipboardData(Fmt).ok().and_then(|H| block(H)).is_some_and(|B| B.len() >= 4 && u32::from_le_bytes([B[0], B[1], B[2], B[3]]) & 2 != 0);
			if !Paths.is_empty() {
				return Ok(Outcome::Item(Kept::Files { paths: Paths, move_: Move }));
			}
		}
		if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok()
			&& let Ok(H) = GetClipboardData(CF_UNICODETEXT.0 as u32)
			&& let Some(B) = block(H)
		{
			let Units: Vec<u16> = B.chunks_exact(2).map(|C| u16::from_le_bytes([C[0], C[1]])).take_while(|&U| U != 0).collect();
			let Text = String::from_utf16_lossy(&Units);
			if !Text.trim().is_empty() {
				return Ok(Outcome::Item(Kept::Text(Text)));
			}
		}
		if IsClipboardFormatAvailable(png_format()).is_ok()
			&& let Ok(H) = GetClipboardData(png_format())
			&& let Some(Png) = block(H)
		{
			return Ok(Outcome::Item(Kept::Image { png_or_dib: Png, is_png: true }));
		}
		if IsClipboardFormatAvailable(CF_DIB.0 as u32).is_ok()
			&& let Ok(H) = GetClipboardData(CF_DIB.0 as u32)
			&& let Some(Dib) = block(H)
		{
			return Ok(Outcome::Item(Kept::Image { png_or_dib: Dib, is_png: false }));
		}
	}
	Ok(Outcome::Nothing)

}
