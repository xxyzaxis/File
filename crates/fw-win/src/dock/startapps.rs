use std::path::PathBuf;
use std::time::Duration;

use crate::apps::App;

const START_LIMIT: Duration = Duration::from_secs(15);
const LOOK_LIMIT: Duration = Duration::from_secs(4);

pub fn launch(app: &App) -> anyhow::Result<()> {

	let app = app.clone();
	crate::sta::call_first(START_LIMIT, move || crate::apps::launch(&app)).unwrap_or_else(|| anyhow::bail!("the shell did not answer in {START_LIMIT:?}"))

}

pub fn location(app: &App) -> Option<PathBuf> {

	let Parsing = app.parsing();
	crate::sta::call(LOOK_LIMIT, move || target_of(&Parsing)).flatten()

}

pub(crate) fn target_of(Parsing: &str) -> Option<PathBuf> {

	use windows::Win32::Foundation::PROPERTYKEY;
	use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
	use windows::Win32::UI::Shell::PropertiesSystem::{GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreFromParsingName};
	crate::shell::ensure_com();
	let W = crate::wide::wide(Parsing);
	unsafe {
		let Store: IPropertyStore = SHGetPropertyStoreFromParsingName(windows::core::PCWSTR(W.as_ptr()), None, GPS_DEFAULT).ok()?;
		let Key = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0xB9B4B3FC_2B51_4A42_B5D8_324146AFCF25), pid: 2 };
		let V = Store.GetValue(&Key).ok()?;
		let S = PropVariantToStringAlloc(&V).ok()?;
		let Out = S.to_string().ok();
		windows::Win32::System::Com::CoTaskMemFree(Some(S.0 as *const _));
		Out.filter(|T| !T.trim().is_empty()).map(PathBuf::from)
	}

}

pub fn launch_as_admin(app: &App) -> anyhow::Result<()> {

	let app = app.clone();
	crate::sta::call_first(START_LIMIT, move || run_as_admin(&app)).unwrap_or_else(|| anyhow::bail!("the shell did not answer in {START_LIMIT:?}"))

}

pub fn launch_file_as_admin(Path: &std::path::Path) -> anyhow::Result<()> {

	let Path = Path.to_path_buf();
	crate::sta::call_first(START_LIMIT, move || run_file_as_admin(&Path)).unwrap_or_else(|| anyhow::bail!("the shell did not answer in {START_LIMIT:?}"))

}

fn run_file_as_admin(Path: &std::path::Path) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
	use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
	use windows::core::{PCWSTR, w};
	crate::shell::ensure_com();
	let File = crate::wide::wide(Path.as_os_str());
	let Dir = Path.parent().map(crate::wide::wide);
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: SEE_MASK_NOASYNC,
		lpVerb: w!("runas"),
		lpFile: PCWSTR(File.as_ptr()),
		lpDirectory: Dir.as_ref().map_or(PCWSTR::null(), |D| PCWSTR(D.as_ptr())),
		nShow: SW_SHOWNORMAL.0,
		..Default::default()
	};
	unsafe { ShellExecuteExW(&mut Info)? };
	Ok(())

}

pub fn is_cancelled(E: &anyhow::Error) -> bool {

	use windows::core::HRESULT;
	E.chain().any(|C| C.downcast_ref::<windows::core::Error>().is_some_and(|W| W.code() == HRESULT::from_win32(1223)))

}

fn run_as_admin(app: &App) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
	use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
	use windows::core::{PCWSTR, w};
	crate::shell::ensure_com();
	let Target = target_of(&app.parsing()).filter(|P| P.extension().is_some_and(|E| E.eq_ignore_ascii_case("exe")) && P.is_file());
	let File = match &Target {
		Some(P) => crate::wide::wide(P.as_os_str()),
		None => crate::wide::wide(app.parsing()),
	};
	let Dir = Target.as_ref().and_then(|P| P.parent()).map(crate::wide::wide);
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: SEE_MASK_NOASYNC,
		lpVerb: w!("runas"),
		lpFile: PCWSTR(File.as_ptr()),
		lpDirectory: Dir.as_ref().map_or(PCWSTR::null(), |D| PCWSTR(D.as_ptr())),
		nShow: SW_SHOWNORMAL.0,
		..Default::default()
	};
	unsafe { ShellExecuteExW(&mut Info)? };
	Ok(())

}

#[cfg(test)]
mod tests {
	use super::*;
	use windows::core::HRESULT;

	#[test]
	fn declining_the_consent_prompt_is_recognised_through_added_context_and_nothing_else_is() {

		let Declined = anyhow::Error::from(windows::core::Error::from_hresult(HRESULT::from_win32(1223)));
		assert!(is_cancelled(&Declined));
		assert!(is_cancelled(&Declined.context("starting Paint as administrator")));
		let Other = anyhow::Error::from(windows::core::Error::from_hresult(HRESULT::from_win32(2)));
		assert!(!is_cancelled(&Other));
		assert!(!is_cancelled(&anyhow::anyhow!("the shell did not answer")));

	}
}
