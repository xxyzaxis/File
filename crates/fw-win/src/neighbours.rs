use std::path::Path;

use windows::Storage::Search::{FolderDepth, QueryOptions};
use windows::Storage::{StorageFile, StorageFolder};
use windows::System::{Launcher, LauncherOptions};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::{ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_PROGID, AssocQueryStringW};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};
use windows_collections::IIterable;

use crate::wide::{from_wide, wide};

pub fn opens_in_packaged_app(path: &Path) -> bool {
	default_packaged_aumid(path).is_some_and(|Id| walks_its_neighbours(&Id))
}

fn default_packaged_aumid(path: &Path) -> Option<String> {

	let Ext = path.extension()?;
	let Ext = wide(format!(".{}", Ext.to_string_lossy()));
	let mut Buf = [0u16; 260];
	let mut Len = Buf.len() as u32;
	let IsOk = unsafe { AssocQueryStringW(ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_PROGID, PCWSTR(Ext.as_ptr()), w!("open"), Some(PWSTR(Buf.as_mut_ptr())), &mut Len) };
	let Progid = from_wide(&Buf);
	if IsOk.is_err() || !is_packaged_progid(&Progid) {
		return None;
	}
	crate::bench::reg_string(windows::Win32::System::Registry::HKEY_CLASSES_ROOT, &format!("{Progid}\\Application"), "AppUserModelID")

}

pub fn walks_its_neighbours(Aumid: &str) -> bool {

	let Family = Aumid.split('!').next().unwrap_or("").to_ascii_lowercase();
	["microsoft.windows.photos_", "microsoft.photoslegacy_", "microsoft.zunemusic_", "microsoft.zunevideo_"].iter().any(|F| Family.starts_with(F))

}

pub fn opens_in_photos(path: &Path) -> bool {
	default_packaged_aumid(path).is_some_and(|Id| follows_the_view(&Id))
}

pub fn follows_the_view(Aumid: &str) -> bool {

	let Family = Aumid.split('!').next().unwrap_or("").to_ascii_lowercase();
	["microsoft.windows.photos_", "microsoft.photoslegacy_"].iter().any(|F| Family.starts_with(F))

}

pub fn opens_in_media_player(path: &Path) -> bool {
	default_packaged_aumid(path).is_some_and(|Id| plays_a_selection(&Id))
}

pub fn plays_a_selection(Aumid: &str) -> bool {

	let Family = Aumid.split('!').next().unwrap_or("").to_ascii_lowercase();
	Family.starts_with("microsoft.zunemusic_")

}

pub fn keeps_its_query(Aumid: &str) -> bool {

	let Family = Aumid.split('!').next().unwrap_or("").to_ascii_lowercase();
	Family.starts_with("microsoft.zunevideo_")

}

const LAUNCHED: &str = "launched";

const KEEP_AT_MOST: std::time::Duration = std::time::Duration::from_secs(12 * 3600);

pub fn is_packaged_progid(Progid: &str) -> bool {

	let B = Progid.as_bytes();
	B.len() > 4 && B[..4].eq_ignore_ascii_case(b"appx")

}

pub fn sort_property(Key: fw_core::sort::SortKey) -> &'static str {

	use fw_core::sort::SortKey;
	match Key {
		SortKey::Modified => "System.DateModified",
		SortKey::Created => "System.DateCreated",
		SortKey::Size => "System.Size",
		SortKey::Type => "System.ItemTypeText",
		_ => "System.ItemNameDisplay",
	}

}

pub const ARG: &str = "--open-with-folder";

pub fn launch(path: &Path, Property: &str, Ascending: bool) -> anyhow::Result<()> {

	use std::os::windows::process::CommandExt;
	let path = crate::wide::openable_path(path)?;
	let path = path.as_path();
	let Exe = std::env::current_exe()?;
	if !Exe.file_name().is_some_and(|N| N.eq_ignore_ascii_case("foldwick.exe")) {
		anyhow::bail!("not the file manager's process");
	}

	let Stays = default_packaged_aumid(path).is_some_and(|Id| keeps_its_query(&Id));
	let mut Child = std::process::Command::new(Exe)
		.arg(ARG)
		.arg(path)
		.arg(Property)
		.arg(if Ascending { "1" } else { "0" })
		.creation_flags(0x0800_0000u32)
		.stdin(std::process::Stdio::null())
		.stdout(if Stays { std::process::Stdio::piped() } else { std::process::Stdio::null() })
		.stderr(std::process::Stdio::null())
		.spawn()?;
	let Until = std::time::Instant::now() + std::time::Duration::from_secs(20);
	if let Some(Out) = Child.stdout.take() {
		let (Tx, Rx) = std::sync::mpsc::channel();
		std::thread::spawn(move || {
			use std::io::BufRead;
			let mut Line = String::new();
			let _ = std::io::BufReader::new(Out).read_line(&mut Line);
			let _ = Tx.send(Line);
		});
		match Rx.recv_timeout(std::time::Duration::from_secs(20)) {
			Ok(Line) if Line.trim() == LAUNCHED => {
				keep_only(Child);
				return Ok(());
			}
			Ok(_) => {}
			Err(_) => {
				let _ = Child.kill();
				anyhow::bail!("the helper did not start the app");
			}
		}
	}
	loop {
		if let Some(Status) = Child.try_wait()? {
			return if Status.success() { Ok(()) } else { Err(anyhow::anyhow!("the helper ended with {Status}")) };
		}
		if std::time::Instant::now() > Until {
			let _ = Child.kill();
			anyhow::bail!("the helper did not end");
		}
		std::thread::sleep(std::time::Duration::from_millis(20));
	}

}

fn keep_only(Helper: std::process::Child) {

	static KEPT: std::sync::Mutex<Option<std::process::Child>> = std::sync::Mutex::new(None);
	let Before = KEPT.lock().unwrap_or_else(|P| P.into_inner()).replace(Helper);
	if let Some(mut Before) = Before {
		let _ = Before.kill();
	}

}

pub fn helper_main() -> i32 {

	let Args: Vec<std::ffi::OsString> = std::env::args_os().collect();
	let (Some(path), Some(Property), Some(Asc)) = (Args.get(2), Args.get(3), Args.get(4)) else { return 2 };
	let Property = Property.to_string_lossy();
	let path = Path::new(path);
	let Family = default_packaged_aumid(path).filter(|Id| keeps_its_query(Id)).map(|Id| Id.split('!').next().unwrap_or("").to_ascii_lowercase());
	match launch_and_hold(path, &Property, Asc.to_string_lossy() == "1", Family) {
		Ok(()) => 0,
		Err(_) => 1,
	}

}

pub fn launch_in_this_process(path: &Path, Property: &str, Ascending: bool) -> anyhow::Result<()> {

	let path = crate::wide::openable_path(path)?;
	launch_and_hold(&path, Property, Ascending, None)

}

fn launch_and_hold(path: &Path, Property: &str, Ascending: bool, Family: Option<String>) -> anyhow::Result<()> {

	let (path, Property) = (path.to_path_buf(), Property.to_string());
	std::thread::spawn(move || {
		let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
		let R = launch_here(&path, &Property, Ascending).map(|Held| {
			if let Some(Family) = Family {
				use std::io::Write;
				let mut Out = std::io::stdout();
				let _ = writeln!(Out, "{LAUNCHED}");
				let _ = Out.flush();
				wait_for_app(&Family);
			}
			drop(Held);
		});
		unsafe { CoUninitialize() };
		R
	})
	.join()
	.map_err(|_| anyhow::anyhow!("the launcher's thread panicked"))?

}

fn order_instead_of(Property: &str) -> Option<&'static str> {
	match Property {
		"System.DateCreated" => Some("System.DateModified"),
		"System.ItemTypeText" => Some("System.ItemNameDisplay"),
		_ => None,
	}
}

fn folder_query(Dir: &Path, Property: &str, Ascending: bool) -> anyhow::Result<windows::Storage::Search::StorageFileQueryResult> {

	let Query = query_sorted(Dir, Property, Ascending)?;
	let Some(Instead) = order_instead_of(Property) else { return Ok(Query) };
	if Query.GetFilesAsync(0, 1).and_then(|Files| Files.join()).is_ok() {
		return Ok(Query);
	}
	query_sorted(Dir, Instead, Ascending)

}

fn query_sorted(Dir: &Path, Property: &str, Ascending: bool) -> anyhow::Result<windows::Storage::Search::StorageFileQueryResult> {

	let Folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(Dir.as_os_str()))?.join()?;
	let NoFilter: IIterable<HSTRING> = Vec::<HSTRING>::new().into();
	let Options = QueryOptions::CreateCommonFileQuery(windows::Storage::Search::CommonFileQuery::DefaultQuery, &NoFilter)?;
	Options.SetFolderDepth(FolderDepth::Shallow)?;
	let Order = Options.SortOrder()?;
	Order.Clear()?;
	Order.Append(&windows::Storage::Search::SortEntry { PropertyName: HSTRING::from(Property), AscendingOrder: Ascending })?;
	Ok(Folder.CreateFileQueryWithOptions(&Options)?)

}

fn launch_here(path: &Path, Property: &str, Ascending: bool) -> anyhow::Result<(LauncherOptions, windows::Storage::Search::StorageFileQueryResult)> {

	let Dir = path.parent().ok_or_else(|| anyhow::anyhow!("no folder"))?;
	let File = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
	let Query = folder_query(Dir, Property, Ascending)?;
	let Launch = LauncherOptions::new()?;
	Launch.SetNeighboringFilesQuery(&Query)?;
	if Launcher::LaunchFileWithOptionsAsync(&File, &Launch)?.join()? {
		Ok((Launch, Query))
	} else {
		anyhow::bail!("the launcher said no")
	}

}

fn wait_for_app(Family: &str) {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
	let Find = || -> Option<u32> {
		unsafe {
			let Snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
			let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
			let mut Found = None;
			let mut More = Process32FirstW(Snap, &mut E).is_ok();
			while More {
				let Pid = E.th32ProcessID;
				if crate::dock::identity::process_aumid(Pid).is_some_and(|Id| Id.to_ascii_lowercase().starts_with(Family)) {
					Found = Some(Pid);
					break;
				}
				More = Process32NextW(Snap, &mut E).is_ok();
			}
			let _ = CloseHandle(Snap);
			Found
		}
	};
	let LookingUntil = std::time::Instant::now() + std::time::Duration::from_secs(30);
	let Pid = loop {
		if let Some(Pid) = Find() {
			break Some(Pid);
		}
		if std::time::Instant::now() > LookingUntil {
			break None;
		}
		std::thread::sleep(std::time::Duration::from_millis(500));
	};
	let Some(Pid) = Pid else {
		std::thread::sleep(std::time::Duration::from_secs(60));
		return;
	};
	unsafe {
		match OpenProcess(PROCESS_SYNCHRONIZE, false, Pid) {
			Ok(H) => {
				let _ = WaitForSingleObject(H, KEEP_AT_MOST.as_millis() as u32);
				let _ = CloseHandle(H);
			}
			Err(_) => std::thread::sleep(std::time::Duration::from_secs(60)),
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_an_appx_progid_is_a_packaged_app() {

		assert!(is_packaged_progid("AppX43hnxtbyyps62jhe9sqpdzxn1790zetc"));
		assert!(is_packaged_progid("appx6eg8h5sxqq90pv53845wmnbewywdqq5h"));
		assert!(!is_packaged_progid("jpegfile"));
		assert!(!is_packaged_progid("IrfanView.jpg"));
		assert!(!is_packaged_progid("AppX"));
		assert!(!is_packaged_progid(""));
		assert!(!is_packaged_progid("嘉立创EDA.eprj2"));
		assert!(!is_packaged_progid("a立创"));
		assert!(!is_packaged_progid("立"));
		assert!(walks_its_neighbours("Microsoft.Windows.Photos_8wekyb3d8bbwe!App"));
		assert!(walks_its_neighbours("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"));
		assert!(!walks_its_neighbours("57469Pictureflect.PictureflectPhotoViewer_xxxx!App"), "another app opens through the shell");
		assert!(!walks_its_neighbours(""));

	}

	#[test]
	fn only_media_player_plays_a_selection() {

		assert!(plays_a_selection("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"));
		assert!(!plays_a_selection("Microsoft.Windows.Photos_8wekyb3d8bbwe!App"), "Photos opens each picture with its folder");
		assert!(!plays_a_selection("Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo"));
		assert!(!plays_a_selection(""));

	}

	#[test]
	fn only_photos_follows_the_folder_view() {

		assert!(follows_the_view("Microsoft.Windows.Photos_8wekyb3d8bbwe!App"));
		assert!(follows_the_view("microsoft.photoslegacy_8wekyb3d8bbwe!App"), "the older version, in any letter case");
		assert!(!follows_the_view("Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo"), "Movies & TV needs the helper that stays alive");
		assert!(!follows_the_view("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "Media Player is left as it was");
		assert!(!follows_the_view(""));

	}

	#[test]
	fn only_movies_and_tv_keeps_the_helper_alive() {

		assert!(keeps_its_query("Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo"));
		assert!(keeps_its_query("microsoft.zunevideo_8wekyb3d8bbwe!Microsoft.ZuneVideo"), "the id's case does not matter");
		assert!(!keeps_its_query("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "Media Player is left as it was");
		assert!(!keeps_its_query("Microsoft.Windows.Photos_8wekyb3d8bbwe!App"), "Photos needs the helper gone to list the folder");
		assert!(!keeps_its_query("Microsoft.PhotosLegacy_8wekyb3d8bbwe!App"));
		assert!(!keeps_its_query("57469Pictureflect.PictureflectPhotoViewer_xxxx!App"));
		assert!(!keeps_its_query(""));
		assert!(walks_its_neighbours("Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo"));

	}

	#[test]
	fn every_sort_column_gives_a_query_with_the_whole_folder() {

		use fw_core::sort::SortKey;
		let Dir = std::env::temp_dir().join(format!("fw-neighbours-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		for N in ["a.mp4", "b.mp4", "c.mp4"] {
			std::fs::write(Dir.join(N), N).unwrap();
		}
		let At = Dir.clone();
		let Counts = std::thread::spawn(move || {
			let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
			[SortKey::Name, SortKey::Modified, SortKey::Created, SortKey::Size, SortKey::Type].map(|Key| {
				let Property = sort_property(Key);
				let Count = folder_query(&At, Property, true).and_then(|Q| Ok(Q.GetFilesAsync(0, 10)?.join()?.Size()?));
				(Property, Count.map_err(|E| format!("{E:#}")))
			})
		})
		.join()
		.unwrap();
		let _ = std::fs::remove_dir_all(&Dir);
		for (Property, Count) in Counts {
			assert_eq!(Count, Ok(3), "{Property}");
		}

	}

	#[test]
	#[ignore]
	fn open_with_folder() {

		let Ok(F) = std::env::var("FW_NEIGHBOUR_FILE") else { return };
		let P = Path::new(&F);
		println!("packaged: {}", opens_in_packaged_app(P));
		println!("{:?}", launch_in_this_process(P, sort_property(fw_core::sort::SortKey::Name), true));

	}

	#[test]
	#[ignore]
	fn which_types_walk_their_folder_here() {
		for Ext in ["jpg", "png", "heic", "mp4", "mp3", "pdf", "txt"] {
			println!("{Ext}: {}", opens_in_packaged_app(Path::new(&format!("x.{Ext}"))));
		}
	}
}
