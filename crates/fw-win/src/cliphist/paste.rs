use fw_core::cliphist::Kept;

use super::listener::Listener;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteResult {
	Sent,
	NotForeground,
	KeysHeld,
	TargetElevated,
	Failed,
}

pub trait Env {
	fn foreground(&self) -> isize;
	fn target_is_higher(&self, Hwnd: isize) -> bool;
	fn write(&self, kept: &Kept) -> bool;
	fn modifiers_down(&self) -> bool;
	fn sleep_ms(&self, Ms: u64);
	fn send_ctrl_v(&self) -> bool;
}

pub fn paste_steps(Env: &dyn Env, kept: &Kept, Target: isize) -> PasteResult {
	paste_steps_with(Env, kept, Target, || {})
}

fn paste_steps_with(Env: &dyn Env, kept: &Kept, Target: isize, Written: impl FnOnce()) -> PasteResult {

	if !Env.write(kept) {
		return PasteResult::Failed;
	}
	Written();
	if Env.foreground() != Target {
		return PasteResult::NotForeground;
	}
	if Env.target_is_higher(Target) {
		return PasteResult::TargetElevated;
	}
	let mut Waited = 0;
	while Env.modifiers_down() {
		if Waited >= 500u64 {
			return PasteResult::KeysHeld;
		}
		Env.sleep_ms(10u64);
		Waited += 10u64;
	}
	if Env.foreground() != Target {
		return PasteResult::NotForeground;
	}
	if Env.send_ctrl_v() { PasteResult::Sent } else { PasteResult::Failed }

}

pub fn paste(kept: &Kept, Target: isize, Listener: &Listener) -> PasteResult {
	paste_steps(&SystemEnv { listener: Some(Listener), owner: Listener.owner() }, kept, Target)
}

pub fn paste_text(Text: String, Target: isize, Owner: isize, Listener: Option<&Listener>) -> PasteResult {
	paste_text_with(Text, Target, Owner, Listener, || {})
}

pub fn paste_text_with(Text: String, Target: isize, Owner: isize, Listener: Option<&Listener>, Written: impl FnOnce()) -> PasteResult {

	let Owner = Listener.map_or(windows::Win32::Foundation::HWND(Owner as *mut _), Listener::owner);
	if Owner.0.is_null() {
		return PasteResult::Failed;
	}
	paste_steps_with(&SystemEnv { listener: Listener, owner: Owner }, &Kept::Text(Text), Target, Written)

}

struct SystemEnv<'a> {
	listener: Option<&'a Listener>,
	owner: windows::Win32::Foundation::HWND,
}

impl Env for SystemEnv<'_> {
	fn foreground(&self) -> isize {
		unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0 as isize
	}

	fn target_is_higher(&self, Hwnd: isize) -> bool {
		target_is_higher_integrity(Hwnd)
	}

	fn write(&self, kept: &Kept) -> bool {

		struct Mark<'a>(&'a Listener);
		impl Drop for Mark<'_> {
			fn drop(&mut self) {
				self.0.end_own_write();
			}
		}
		let _mark = self.listener.map(|Listener| {
			Listener.begin_own_write();
			Mark(Listener)
		});
		write_clipboard(self.owner, kept).is_ok()

	}

	fn modifiers_down(&self) -> bool {

		use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RMENU, VK_RSHIFT, VK_RWIN};
		[VK_LWIN, VK_RWIN, VK_LMENU, VK_RMENU, VK_LSHIFT, VK_RSHIFT].into_iter().any(|K| unsafe { GetAsyncKeyState(i32::from(K.0)) } as u16 & 0x8000 != 0)

	}

	fn sleep_ms(&self, Ms: u64) {
		std::thread::sleep(std::time::Duration::from_millis(Ms));
	}

	fn send_ctrl_v(&self) -> bool {

		use windows::Win32::UI::Input::KeyboardAndMouse::{
			INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL,
		};
		let Key = |Vk: VIRTUAL_KEY, Up: bool| INPUT {
			r#type: INPUT_KEYBOARD,
			Anonymous: INPUT_0 {
				ki: KEYBDINPUT { wVk: Vk, wScan: 0, dwFlags: if Up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 },
			},
		};
		let v = VIRTUAL_KEY(0x56);
		let Inputs = [Key(VK_CONTROL, false), Key(v, false), Key(v, true), Key(VK_CONTROL, true)];
		unsafe { SendInput(&Inputs, std::mem::size_of::<INPUT>() as i32) == Inputs.len() as u32 }

	}
}

const MAX_PIXELS: u64 = 1 << 28;

pub fn png_size(Bytes: &[u8]) -> Option<(u32, u32)> {

	if Bytes.len() < 24 || Bytes[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] || &Bytes[12..16] != b"IHDR" {
		return None;
	}
	Some((u32::from_be_bytes(Bytes[16..20].try_into().ok()?), u32::from_be_bytes(Bytes[20..24].try_into().ok()?)))

}

fn add_exclude_format() -> anyhow::Result<()> {

	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::System::DataExchange::{RegisterClipboardFormatW, SetClipboardData};
	let Name = crate::wide::wide(fw_core::cliphist::privacy::FORMAT_EXCLUDE);
	unsafe {
		let Fmt = RegisterClipboardFormatW(windows::core::PCWSTR(Name.as_ptr()));
		SetClipboardData(Fmt, Some(HANDLE(crate::clipboard::alloc(&0u32.to_le_bytes())?.0)))?;
	}
	Ok(())

}

fn write_clipboard(Owner: windows::Win32::Foundation::HWND, kept: &Kept) -> anyhow::Result<()> {

	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
	use windows::Win32::System::Ole::CF_UNICODETEXT;

	match kept {
		Kept::Text(S) => {
			let Units: Vec<u8> = S.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
			let _g = crate::clipboard::open(Owner)?;
			unsafe {
				EmptyClipboard()?;
				SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(crate::clipboard::alloc(&Units)?.0)))?;
			}
			add_exclude_format()
		}
		Kept::Files { paths: Paths, move_: Move } => {
			crate::clipboard::set_files(Owner, Paths, if *Move { crate::fileops::Transfer::Move } else { crate::fileops::Transfer::Copy })?;
			let _g = crate::clipboard::open(Owner)?;
			add_exclude_format()
		}
		Kept::Image { png_or_dib: PngOrDib, is_png: IsPng } => {
			let (W, h, Rgba, Png) = if *IsPng {
				if !png_size(PngOrDib).is_some_and(|(W, h)| W > 0 && h > 0 && u64::from(W) * u64::from(h) <= MAX_PIXELS) {
					anyhow::bail!("a picture too large to paste");
				}
				let Img = image::load_from_memory_with_format(PngOrDib, image::ImageFormat::Png)?.to_rgba8();
				(Img.width(), Img.height(), Img.into_raw(), PngOrDib.clone())
			} else {
				let (W, h, Rgba) = crate::clipboard::dib_to_rgba(PngOrDib).ok_or_else(|| anyhow::anyhow!("a bitmap this program cannot read"))?;
				let mut Png = Vec::new();
				image::RgbaImage::from_raw(W, h, Rgba.clone())
					.ok_or_else(|| anyhow::anyhow!("picture size"))?
					.write_to(&mut std::io::Cursor::new(&mut Png), image::ImageFormat::Png)?;
				(W, h, Rgba, Png)
			};
			crate::clipboard::set_image(Owner, W, h, &Rgba, &Png)?;
			let _g = crate::clipboard::open(Owner)?;
			add_exclude_format()
		}
	}

}

pub fn target_is_higher_integrity(Hwnd: isize) -> bool {

	use windows::Win32::Foundation::{CloseHandle, HANDLE};
	use windows::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel};
	use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
	use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

	unsafe fn level_of_token(Token: HANDLE) -> Option<u32> {
		unsafe {
			let mut Need = 0u32;
			let _ = GetTokenInformation(Token, TokenIntegrityLevel, None, 0, &mut Need);
			if Need == 0 {
				return None;
			}
			let mut Buf = vec![0u8; Need as usize];
			GetTokenInformation(Token, TokenIntegrityLevel, Some(Buf.as_mut_ptr() as *mut _), Need, &mut Need).ok()?;
			let Label = &*(Buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
			let Sid = Label.Label.Sid;
			let Count = *GetSidSubAuthorityCount(Sid);
			if Count == 0 {
				return None;
			}
			Some(*GetSidSubAuthority(Sid, u32::from(Count) - 1))
		}
	}

	unsafe {
		let mut Pid = 0u32;
		GetWindowThreadProcessId(windows::Win32::Foundation::HWND(Hwnd as *mut _), Some(&mut Pid));
		if Pid == 0 {
			return true;
		}
		let mut Mine = HANDLE::default();
		if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut Mine).is_err() {
			return true;
		}
		let MyLevel = level_of_token(Mine);
		let _ = CloseHandle(Mine);
		let Ok(Proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return true };
		let mut Theirs = HANDLE::default();
		let TheirLevel = if OpenProcessToken(Proc, TOKEN_QUERY, &mut Theirs).is_ok() {
			let L = level_of_token(Theirs);
			let _ = CloseHandle(Theirs);
			L
		} else {
			None
		};
		let _ = CloseHandle(Proc);
		match (MyLevel, TheirLevel) {
			(Some(M), Some(T)) => T > M,
			_ => true,
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::Cell;

	#[test]
	fn a_pngs_claimed_size_is_read_from_its_header_without_decoding() {

		let mut Png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
		Png.extend_from_slice(&60_000u32.to_be_bytes());
		Png.extend_from_slice(&60_000u32.to_be_bytes());
		assert_eq!(png_size(&Png), Some((60_000, 60_000)));
		assert!(u64::from(60_000u32) * u64::from(60_000u32) > MAX_PIXELS);
		assert_eq!(png_size(&Png[..20]), None, "cut short");
		assert_eq!(png_size(b"GIF89a..................."), None);
		let mut Other = Png.clone();
		Other[12..16].copy_from_slice(b"tEXt");
		assert_eq!(png_size(&Other), None, "the first chunk is not the header");

	}

	struct Fake {
		fg: Cell<isize>,
		higher: bool,
		mods_down_for: Cell<u64>,
		slept: Cell<u64>,
		written: Cell<u32>,
		sent: Cell<u32>,
		fail_write: bool,
	}

	impl Fake {
		fn new(Fg: isize) -> Fake {
			Fake { fg: Cell::new(Fg), higher: false, mods_down_for: Cell::new(0), slept: Cell::new(0), written: Cell::new(0), sent: Cell::new(0), fail_write: false }
		}
	}

	impl Env for Fake {
		fn foreground(&self) -> isize {
			self.fg.get()
		}
		fn target_is_higher(&self, _: isize) -> bool {
			self.higher
		}
		fn write(&self, _: &Kept) -> bool {

			self.written.set(self.written.get() + 1);
			!self.fail_write

		}
		fn modifiers_down(&self) -> bool {
			self.slept.get() < self.mods_down_for.get()
		}
		fn sleep_ms(&self, Ms: u64) {
			self.slept.set(self.slept.get() + Ms);
		}
		fn send_ctrl_v(&self) -> bool {

			self.sent.set(self.sent.get() + 1);
			true

		}
	}

	fn text() -> Kept {
		Kept::Text("hello".into())
	}

	#[test]
	fn paste_sends_one_ctrl_v_when_all_is_well() {

		let F = Fake::new(7);
		assert_eq!(paste_steps(&F, &text(), 7), PasteResult::Sent);
		assert_eq!((F.written.get(), F.sent.get()), (1, 1));

	}

	#[test]
	fn paste_waits_for_keys_that_come_up_in_time() {

		let F = Fake::new(7);
		F.mods_down_for.set(200);
		assert_eq!(paste_steps(&F, &text(), 7), PasteResult::Sent);
		assert_eq!(F.slept.get(), 200);

	}

	#[test]
	fn paste_refuses_when_keys_are_held() {

		let F = Fake::new(7);
		F.mods_down_for.set(u64::MAX);
		assert_eq!(paste_steps(&F, &text(), 7), PasteResult::KeysHeld);
		assert_eq!(F.sent.get(), 0, "nothing was sent");
		assert_eq!(F.written.get(), 1, "the entry stays on the clipboard");
		assert_eq!(F.slept.get(), 500);

	}

	#[test]
	fn paste_refuses_a_target_that_changed() {

		let F = Fake::new(8);
		assert_eq!(paste_steps(&F, &text(), 7), PasteResult::NotForeground);
		assert_eq!((F.written.get(), F.sent.get()), (1, 0));

	}

	#[test]
	fn paste_refuses_a_target_that_changed_while_it_waited() {

		struct Moves(Fake);
		impl Env for Moves {
			fn foreground(&self) -> isize {
				self.0.fg.get()
			}
			fn target_is_higher(&self, h: isize) -> bool {
				self.0.target_is_higher(h)
			}
			fn write(&self, K: &Kept) -> bool {
				self.0.write(K)
			}
			fn modifiers_down(&self) -> bool {
				self.0.modifiers_down()
			}
			fn sleep_ms(&self, Ms: u64) {

				self.0.fg.set(99);
				self.0.sleep_ms(Ms)

			}
			fn send_ctrl_v(&self) -> bool {
				self.0.send_ctrl_v()
			}
		}
		let M = Moves(Fake::new(7));
		M.0.mods_down_for.set(30);
		assert_eq!(paste_steps(&M, &text(), 7), PasteResult::NotForeground);
		assert_eq!(M.0.sent.get(), 0);

	}

	#[test]
	fn paste_does_not_send_into_a_higher_integrity_target() {

		let mut F = Fake::new(7);
		F.higher = true;
		assert_eq!(paste_steps(&F, &text(), 7), PasteResult::TargetElevated);
		assert_eq!((F.written.get(), F.sent.get()), (1, 0));

	}

	#[test]
	fn a_choice_counts_once_only_if_the_clipboard_was_written() {

		let mut F = Fake::new(8);
		let Count = Cell::new(0);
		let Written = || Count.set(Count.get() + 1);
		assert_eq!(paste_steps_with(&F, &text(), 7, Written), PasteResult::NotForeground);
		F.fail_write = true;
		assert_eq!(paste_steps_with(&F, &text(), 7, Written), PasteResult::Failed);
		assert_eq!(Count.get(), 1);

	}

	#[test]
	fn a_failed_write_sends_nothing() {

		let mut F = Fake::new(7);
		F.fail_write = true;
		assert_eq!(paste_steps(&F, &text(), 7), PasteResult::Failed);
		assert_eq!(F.sent.get(), 0);

	}
}
