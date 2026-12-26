pub mod caret;
pub mod listener;
pub mod paste;
pub mod read;

pub fn make_no_activate(Hwnd: isize) -> bool {

	use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
	use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
	use windows::Win32::UI::WindowsAndMessaging::{MA_NOACTIVATE, WM_MOUSEACTIVATE, WM_NCDESTROY};
	use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE};

	unsafe extern "system" fn panel_proc(H: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM, Id: usize, _: usize) -> LRESULT {

		if Msg == WM_MOUSEACTIVATE {
			return LRESULT(MA_NOACTIVATE as isize);
		}
		unsafe {
			if Msg == WM_NCDESTROY {
				let _ = RemoveWindowSubclass(H, Some(panel_proc), Id);
			}
			DefSubclassProc(H, Msg, Wp, Lp)
		}

	}

	unsafe {
		let H = HWND(Hwnd as *mut _);
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE);
		SetWindowLongPtrW(H, GWL_EXSTYLE, Ex | WS_EX_NOACTIVATE.0 as isize);
		GetWindowLongPtrW(H, GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize != 0
			&& SetWindowSubclass(H, Some(panel_proc), 1, 0).as_bool()
	}

}

pub fn panel_visible(Hwnd: isize) -> bool {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
	unsafe { IsWindowVisible(HWND(Hwnd as *mut _)).as_bool() }

}

#[cfg(test)]
mod scans {
	fn code_of(Text: &str) -> String {
		Text.split("#[cfg(test)]").next().unwrap_or(Text).lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
	}

	#[test]
	fn no_log_statement_names_clipboard_content() {

		let Banned = ["text", "kept", "Kept", "paths", "png", "dib", "content", "entry", "bytes", "units"];
		for (Name, Src) in [
			("listener.rs", include_str!("listener.rs")),
			("read.rs", include_str!("read.rs")),
			("paste.rs", include_str!("paste.rs")),
			("caret.rs", include_str!("caret.rs")),
		] {
			let Code = code_of(Src);
			let mut Rest = Code.as_str();
			while let Some(At) = Rest.find("log::") {
				let Tail = &Rest[At..];
				let End = Tail.find(");").map_or(Tail.len(), |E| E + 2);
				let Stmt = &Tail[..End];
				for B in Banned {
					let Args = Stmt.split_once('"').and_then(|(_, R)| R.rsplit_once('"')).map_or("", |(_, A)| A);
					assert!(!Args.contains(B), "{Name}: a log call formats `{B}`: {Stmt}");
					let Inline: Vec<&str> = Stmt.match_indices('{').map(|(I, _)| &Stmt[I..]).collect();
					for I in Inline {
						let NameEnd = I.find('}').unwrap_or(I.len());
						assert!(!I[..NameEnd].contains(B), "{Name}: a log call formats `{B}`: {Stmt}");
					}
				}
				Rest = &Tail[End.min(Tail.len())..];
			}
		}

	}
}
