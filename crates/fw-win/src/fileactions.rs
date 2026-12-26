use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::AddFontResourceW;
use windows::Win32::UI::WindowsAndMessaging::{
	HWND_BROADCAST, SMTO_ABORTIFHUNG, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SendMessageTimeoutW,
	SystemParametersInfoW, WM_FONTCHANGE,
};
use windows::core::PCWSTR;

use crate::wide::wide;

pub fn is_image(P: &Path) -> bool {

	let E = P.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(E.as_str(), "jpg" | "jpeg" | "png" | "bmp" | "gif" | "tif" | "tiff" | "webp" | "jfif" | "heic" | "avif" | "jxl")

}

pub fn is_font(P: &Path) -> bool {

	let E = P.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(E.as_str(), "ttf" | "otf" | "ttc" | "fon")

}

pub fn is_runnable(P: &Path) -> bool {

	let E = P.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(E.as_str(), "exe" | "bat" | "cmd" | "ps1" | "com")

}

pub fn is_msi(P: &Path) -> bool {
	P.extension().is_some_and(|E| E.eq_ignore_ascii_case("msi"))
}

pub fn is_inf(P: &Path) -> bool {
	P.extension().is_some_and(|E| E.eq_ignore_ascii_case("inf"))
}

pub fn is_disk_image(P: &Path) -> bool {

	let E = P.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(E.as_str(), "iso" | "img" | "vhd" | "vhdx")

}

pub fn has_verb(P: &Path, Verb: &str) -> bool {

	use windows::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR_COMMAND, ASSOCSTR_DELEGATEEXECUTE, AssocQueryStringW};
	let Some(Ext) = P.extension().map(|E| format!(".{}", E.to_string_lossy())) else { return false };
	let (Ext, Verb) = (wide(&Ext), wide(Verb));
	[ASSOCSTR_COMMAND, ASSOCSTR_DELEGATEEXECUTE].into_iter().any(|What| {
		let mut Buf = [0u16; 1024];
		let mut Len = Buf.len() as u32;
		let Hr = unsafe { AssocQueryStringW(ASSOCF_NONE, What, PCWSTR(Ext.as_ptr()), PCWSTR(Verb.as_ptr()), Some(windows::core::PWSTR(Buf.as_mut_ptr())), &mut Len) };
		Hr == windows::Win32::Foundation::S_OK && Buf[0] != 0
	})

}

const PRINT_FRESH: Duration = Duration::from_secs(60);

type PrintAnswers = HashMap<String, (Instant, bool)>;

pub fn can_print(P: &Path) -> bool {

	static ANSWERS: LazyLock<Mutex<PrintAnswers>> = LazyLock::new(Default::default);
	let Some(Ext) = P.extension() else { return false };
	let mut Answers = ANSWERS.lock().unwrap_or_else(|E| E.into_inner());
	print_answer(&mut Answers, Ext.to_string_lossy().to_lowercase(), Instant::now(), || has_verb(P, "print") || other_print_class(P).is_some())

}

fn print_answer(Answers: &mut PrintAnswers, Ext: String, Now: Instant, LookUp: impl FnOnce() -> bool) -> bool {

	if let Some(&(At, Yes)) = Answers.get(&Ext)
		&& Now.duration_since(At) < PRINT_FRESH
	{
		return Yes;
	}
	let Yes = LookUp();
	Answers.insert(Ext, (Now, Yes));
	Yes

}

pub fn print(Owner: windows::Win32::Foundation::HWND, Files: Vec<PathBuf>, Screen: (i32, i32)) -> anyhow::Result<()> {

	let (Own, Others): (Vec<_>, Vec<_>) = Files.into_iter().partition(|P| has_verb(P, "print"));
	let mut Result = Ok(());
	if !Own.is_empty() {
		Result = crate::ctxmenu::invoke_verb(Owner, &crate::ctxmenu::ShellTarget::Items(Own), "print", Screen);
	}
	for P in Others {
		let Printed = other_print_class(&P).ok_or_else(|| anyhow::anyhow!("no program prints this type")).and_then(|Class| print_as(Owner, &P, &Class));
		Result = Result.and(Printed);
	}
	Result

}

fn other_print_class(P: &Path) -> Option<String> {

	use windows_registry::{CLASSES_ROOT, CURRENT_USER};
	let Ext = format!(".{}", P.extension()?.to_string_lossy());
	let User = CURRENT_USER.open(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{Ext}\OpenWithProgids"));
	let Machine = CLASSES_ROOT.open(format!(r"{Ext}\OpenWithProgids"));
	let Classes = [User, Machine].into_iter().flatten().flat_map(|K| K.values().into_iter().flatten().map(|(Name, _)| Name).collect::<Vec<_>>());
	first_that_prints(Classes)

}

fn first_that_prints(Classes: impl IntoIterator<Item = String>) -> Option<String> {

	use windows::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW};
	let Verb = wide("print");
	Classes.into_iter().filter(|c| !c.is_empty()).find(|c| {
		let Class = wide(c);
		let mut Buf = [0u16; 1024];
		let mut Len = Buf.len() as u32;
		let Hr = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, PCWSTR(Class.as_ptr()), PCWSTR(Verb.as_ptr()), Some(windows::core::PWSTR(Buf.as_mut_ptr())), &mut Len) };
		let End = Buf.iter().position(|&U| U == 0).unwrap_or(Buf.len());
		Hr == windows::Win32::Foundation::S_OK && Path::new(&String::from_utf16_lossy(&Buf[..End])).is_file()
	})

}

fn print_as(Owner: windows::Win32::Foundation::HWND, P: &Path, Class: &str) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::{SEE_MASK_CLASSNAME, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
	let (File, Class) = (wide(P), wide(Class));
	let Dir = P.parent().map(wide);
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: SEE_MASK_CLASSNAME | SEE_MASK_NOASYNC,
		hwnd: Owner,
		lpVerb: windows::core::w!("print"),
		lpFile: PCWSTR(File.as_ptr()),
		lpDirectory: Dir.as_ref().map_or(PCWSTR::null(), |D| PCWSTR(D.as_ptr())),
		lpClass: PCWSTR(Class.as_ptr()),
		nShow: windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL.0,
		..Default::default()
	};
	unsafe { ShellExecuteExW(&mut Info)? };
	Ok(())

}

pub fn has_drop_handler(P: &Path) -> bool {

	use windows::Win32::System::Registry::{HKEY, KEY_READ, RegCloseKey, RegOpenKeyExW};
	use windows::Win32::UI::Shell::{ASSOCF_NONE, ASSOCKEY_SHELLEXECCLASS, AssocQueryKeyW};
	let Some(Ext) = P.extension().map(|E| format!(".{}", E.to_string_lossy())) else { return false };
	let Ext = wide(&Ext);
	unsafe {
		let Ok(Class) = AssocQueryKeyW(ASSOCF_NONE, ASSOCKEY_SHELLEXECCLASS, PCWSTR(Ext.as_ptr()), PCWSTR::null()) else { return false };
		let Sub = wide(r"shellex\DropHandler");
		let mut Handler = HKEY::default();
		let Found = RegOpenKeyExW(Class, PCWSTR(Sub.as_ptr()), None, KEY_READ, &mut Handler).is_ok();
		if Found {
			let _ = RegCloseKey(Handler);
		}
		let _ = RegCloseKey(Class);
		Found
	}

}

pub fn set_wallpaper(path: &Path) -> anyhow::Result<()> {

	let mut W = wide(path);
	unsafe {
		SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(W.as_mut_ptr() as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE)?;
	}
	Ok(())

}

pub fn install_font_for_user(path: &Path) -> anyhow::Result<PathBuf> {

	let Base = std::env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow::anyhow!("LOCALAPPDATA yok"))?;
	let Dir = PathBuf::from(Base).join("Microsoft").join("Windows").join("Fonts");
	std::fs::create_dir_all(&Dir)?;
	let Name = path.file_name().ok_or_else(|| anyhow::anyhow!(crate::tr::tr("geçersiz ad")))?;
	let Dest = Dir.join(Name);
	if !Dest.exists() {
		std::fs::copy(path, &Dest)?;
	}
	let Stem = path.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default();
	let Kind = match path.extension().map(|E| E.to_string_lossy().to_lowercase()).as_deref() {
		Some("otf") => "(OpenType)",
		_ => "(TrueType)",
	};
	let Key = windows_registry::CURRENT_USER.create(r"Software\Microsoft\Windows NT\CurrentVersion\Fonts")?;
	Key.set_string(&format!("{Stem} {Kind}"), Dest.to_string_lossy().as_ref())?;
	let W = wide(&Dest);
	unsafe {
		AddFontResourceW(PCWSTR(W.as_ptr()));
	}
	Ok(Dest)

}

pub fn fonts_changed() {
	unsafe {
		let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_FONTCHANGE, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_a_type_with_a_drop_handler_takes_files_dropped_on_it() {

		assert!(has_drop_handler(Path::new(r"C:\x\tool.exe")));
		assert!(has_drop_handler(Path::new(r"C:\x\job.BAT")));
		assert!(!has_drop_handler(Path::new(r"C:\x\notes.fw-no-such-type")));
		assert!(!has_drop_handler(Path::new(r"C:\x\no-extension")));

	}

	#[test]
	fn an_inf_file_is_told_by_its_extension() {

		assert!(is_inf(Path::new("cursor.inf")));
		assert!(is_inf(Path::new("cursor.INF")));
		assert!(!is_inf(Path::new("cursor.ini")));
		assert!(!is_inf(Path::new("no-extension")));

	}

	#[test]
	fn printing_falls_back_to_the_first_program_that_can() {

		let Classes = ["", "foldwick-no-such-class", "exefile", "regfile"].map(String::from);
		assert_eq!(first_that_prints(Classes).as_deref(), Some("regfile"));
		assert_eq!(first_that_prints(["exefile".to_string()]), None);
		assert!(!can_print(Path::new("a.fw-no-such-type")));
		assert!(!can_print(Path::new("no-extension")));
		println!("print for .pdf: own {}, other {:?}", has_verb(Path::new("a.pdf"), "print"), other_print_class(Path::new("a.pdf")));

	}

	#[test]
	fn a_type_is_asked_for_printing_once_until_its_answer_is_old() {

		let (mut Kept, Start) = (PrintAnswers::new(), Instant::now());
		assert!(print_answer(&mut Kept, "pdf".into(), Start, || true));
		for _ in 0..31 {
			assert!(print_answer(&mut Kept, "pdf".into(), Start, || panic!("asked again")));
		}
		assert!(!print_answer(&mut Kept, "xyz".into(), Start, || false));
		assert!(!print_answer(&mut Kept, "xyz".into(), Start, || panic!("asked again")));
		assert!(!print_answer(&mut Kept, "pdf".into(), Start + PRINT_FRESH, || false));

	}

	#[test]
	fn a_verb_is_found_only_when_the_type_has_it() {

		assert!(has_verb(Path::new("a.exe"), "runas"));
		assert!(!has_verb(Path::new("a.exe"), "foldwick-no-such-verb"));
		assert!(!has_verb(Path::new("no-extension"), "open"));
		println!("mount for .iso: {}, .vhdx: {}", has_verb(Path::new("a.iso"), "mount"), has_verb(Path::new("a.vhdx"), "mount"));

	}
}
