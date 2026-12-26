use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::UI::Shell::{ITaskbarManagerDesktopAppSupportStatics, TaskbarManager};
use windows::core::{Interface, PCWSTR};

use crate::wide::wide;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
	Unsupported,
	NotPinned,
	Pinned,
}

pub fn state() -> Pin {

	let Look = || -> windows::core::Result<Pin> {
		windows::core::factory::<TaskbarManager, ITaskbarManagerDesktopAppSupportStatics>()?;
		let Taskbar = TaskbarManager::GetDefault()?;
		if needs_token() || !Taskbar.IsSupported()? {
			return Ok(Pin::Unsupported);
		}
		Ok(if Taskbar.IsCurrentAppPinnedAsync()?.join()? { Pin::Pinned } else { Pin::NotPinned })
	};
	Look().unwrap_or_else(|E| {
		log::info!("taskbar pin: not to be asked for here: {E}");
		Pin::Unsupported
	})

}

fn needs_token() -> bool {

	use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
	let Key = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\AppModel\LimitedAccessFeatures\com.microsoft.windows.taskbar.pin");
	let Name = wide("4096B239A7295B635C090E647E867B5707DA6AB6CB78340B01FE4E0C8F4953D4");
	let (mut Value, mut Size) = (0u32, 4u32);
	let Read = unsafe {
		RegGetValueW(HKEY_LOCAL_MACHINE, PCWSTR(Key.as_ptr()), PCWSTR(Name.as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut Value as *mut u32 as *mut _), Some(&mut Size))
	};
	Read.is_ok() && Value != 0

}

const AT_ONCE: Duration = Duration::from_secs(1);
const NEW_LINK: Duration = Duration::from_secs(15);

pub fn prepare(AppId: &str) -> anyhow::Result<bool> {

	let Taskbar = TaskbarManager::GetDefault()?;
	let Some((Link, Launcher)) = portable_link() else { return allowed_within(&Taskbar, AT_ONCE) };
	let LeftBehind = started_by(&Link).is_some_and(|There| !same_path(&There, &Launcher));
	if !LeftBehind && allowed_within(&Taskbar, AT_ONCE)? {
		return Ok(true);
	}
	write_link(&Link, &Launcher, AppId)?;
	log::info!("taskbar pin: the portable copy is in the Start menu now, as {}", Link.display());
	allowed_within(&Taskbar, NEW_LINK)

}

fn portable_link() -> Option<(PathBuf, PathBuf)> {

	let Launcher = crate::portable::launcher()?;
	let Programs = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Start Menu\Programs");
	let Link = link_in(&Programs, &Launcher, &started_by, &|Program| Program.exists());
	Some((Link, Launcher))

}

fn started_by(Link: &Path) -> Option<PathBuf> {
	Link.is_file().then(|| crate::shortcut::resolve(Link).map(|S| S.target).unwrap_or_default())
}

fn same_path(a: &Path, B: &Path) -> bool {
	a.as_os_str().eq_ignore_ascii_case(B)
}

fn allowed_within(Taskbar: &TaskbarManager, Time: Duration) -> anyhow::Result<bool> {

	let End = Instant::now() + Time;
	loop {
		if Taskbar.IsPinningAllowed()? {
			return Ok(true);
		}
		if Instant::now() >= End {
			return Ok(false);
		}
		std::thread::sleep(Duration::from_millis(200));
	}

}

fn link_in(Programs: &Path, Launcher: &Path, Target: &dyn Fn(&Path) -> Option<PathBuf>, IsThere: &dyn Fn(&Path) -> bool) -> PathBuf {

	let Link = Programs.join("foldwick.lnk");
	match Target(&Link) {
		Some(Other) if !same_path(&Other, Launcher) && (Other.as_os_str().is_empty() || IsThere(&Other)) => Programs.join("foldwick (portable).lnk"),
		_ => Link,
	}

}

fn write_link(Link: &Path, Launcher: &Path, AppId: &str) -> anyhow::Result<()> {

	use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
	use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
	use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
	use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
	crate::shell::ensure_com();
	let (Target, File) = (wide(Launcher), wide(Link));
	unsafe {
		let Shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
		Shortcut.SetPath(PCWSTR(Target.as_ptr()))?;
		if let Some(Dir) = Launcher.parent() {
			let Dir = wide(Dir);
			Shortcut.SetWorkingDirectory(PCWSTR(Dir.as_ptr()))?;
		}
		let Store: IPropertyStore = Shortcut.cast()?;
		Store.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(AppId))?;
		Store.Commit()?;
		Shortcut.cast::<IPersistFile>()?.Save(PCWSTR(File.as_ptr()), true)?;
	}
	Ok(())

}

pub fn ask() -> anyhow::Result<impl Future<Output = anyhow::Result<bool>>> {

	let Answer = TaskbarManager::GetDefault()?.RequestPinCurrentAppAsync()?;
	Ok(async move { Ok(Answer.await?) })

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_portable_copys_shortcut_leaves_the_installed_copys_alone() {

		let Programs = Path::new(r"C:\Start");
		let Launcher = Path::new(r"D:\Tools\foldwick\foldwick.exe");
		let Gone = Path::new(r"D:\Old\foldwick\foldwick.exe");
		let Named = |There: Option<&'static str>| link_in(Programs, Launcher, &move |_| There.map(PathBuf::from), &|Program| Program != Gone);
		assert_eq!(Named(None), Programs.join("foldwick.lnk"), "nothing there yet");
		assert_eq!(Named(Some(r"d:\tools\Foldwick\foldwick.exe")), Programs.join("foldwick.lnk"), "its own from before");
		assert_eq!(Named(Some(r"C:\Users\a\AppData\Local\foldwick\current\foldwick.exe")), Programs.join("foldwick (portable).lnk"));
		assert_eq!(Named(Gone.to_str()), Programs.join("foldwick.lnk"), "its own from before the folder moved");
		assert_eq!(Named(Some("")), Programs.join("foldwick (portable).lnk"), "one that cannot be read is not ours to replace");

	}
}
