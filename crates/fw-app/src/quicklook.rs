use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const STORE_AUMID: &str = "21090PaddyXu.QuickLook_egxr34yet59cg!Main";

const START_WAIT: Duration = Duration::from_secs(6);

fn pipe() -> Option<&'static str> {

	static PIPE: OnceLock<Option<String>> = OnceLock::new();
	PIPE.get_or_init(|| fw_win::dock::startuser::current_sid().map(|Sid| format!(r"\\.\pipe\QuickLook.App.Pipe.{Sid}"))).as_deref()

}

fn line(Message: &str, path: &Path) -> String {
	format!("{Message}|{}|\r\n", path.display())
}

fn send(Message: &str, path: &Path) -> bool {

	let Some(pipe) = pipe() else { return false };
	let Until = Instant::now() + Duration::from_millis(400);
	loop {
		match std::fs::OpenOptions::new().write(true).open(pipe) {
			Ok(mut F) => return F.write_all(line(Message, path).as_bytes()).and_then(|_| F.flush()).is_ok(),
			Err(E) if E.raw_os_error() == Some(231) && Instant::now() < Until => std::thread::sleep(Duration::from_millis(20)),
			Err(_) => return false,
		}
	}

}

fn desktop_exe() -> Option<PathBuf> {

	let mut Places = Vec::new();
	if let Some(D) = std::env::var_os("LOCALAPPDATA") {
		Places.push(PathBuf::from(D).join(r"Programs\QuickLook\QuickLook.exe"));
	}
	for Var in ["ProgramFiles", "ProgramFiles(x86)"] {
		if let Some(D) = std::env::var_os(Var) {
			Places.push(PathBuf::from(D).join(r"QuickLook\QuickLook.exe"));
		}
	}
	Places.into_iter().find(|P| P.is_file()).or_else(|| fw_win::editors::registered_program("QuickLook", "QuickLook.exe"))

}

pub fn valid_override(Exe: &Path) -> bool {
	Exe.is_absolute()
		&& Exe.to_str().is_some_and(|Text| !Text.contains(['|', '\0', '\r', '\n']))
		&& Exe.file_name().is_some_and(|Name| Name.eq_ignore_ascii_case("QuickLook.exe"))
}

fn start(Exe: &Path) -> bool {

	if !Exe.as_os_str().is_empty() {
		let Some(Dir) = Exe.parent().filter(|_| valid_override(Exe)) else { return false };
		return std::process::Command::new(Exe).current_dir(Dir).spawn().is_ok();
	}
	if let Some(Exe) = desktop_exe() {
		return std::process::Command::new(Exe).spawn().is_ok();
	}
	store_installed() && std::process::Command::new("explorer.exe").arg(format!(r"shell:AppsFolder\{STORE_AUMID}")).spawn().is_ok()

}

#[cfg(windows)]
fn store_installed() -> bool {

	let Family = STORE_AUMID.split('!').next().unwrap_or_default();
	let (Name, Publisher) = Family.split_once('_').unwrap_or((Family, ""));
	let Ok(Packages) = windows_registry::CURRENT_USER.open(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages")
	else {
		return false;
	};
	Packages.keys().is_ok_and(|mut Keys| Keys.any(|K| K.starts_with(Name) && K.ends_with(Publisher)))

}

#[cfg(not(windows))]
fn store_installed() -> bool {
	false
}

fn toggle(path: &Path, Exe: &Path) -> bool {

	if send("QuickLook.App.PipeMessages.Toggle", path) {
		return true;
	}
	if !start(Exe) {
		log::warn!("quicklook: not running and could not be started");
		return false;
	}
	let Until = Instant::now() + START_WAIT;
	while Instant::now() < Until {
		std::thread::sleep(Duration::from_millis(150));
		if send("QuickLook.App.PipeMessages.Toggle", path) {
			return true;
		}
	}
	log::warn!("quicklook: started, but its pipe did not open");
	false

}

pub fn follow(path: &Path) {
	let _ = send("QuickLook.App.PipeMessages.Switch", path);
}

static USED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FOLLOWED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

fn real_path(path: PathBuf) -> Option<PathBuf> {

	if path.exists() || crate::archive_view::split_inside(&path).is_none() {
		return Some(path);
	}
	crate::archive_view::real_copy(&path)

}

fn follow_worth_extracting(path: &Path, Size: u64) -> bool {
	crate::archive_view::split_inside(path).is_none() || Size <= crate::archive_view::PREVIEW_EXTRACT_MAX
}

pub fn space(path: PathBuf, Exe: PathBuf) {

	*FOLLOWED.lock().unwrap_or_else(|E| E.into_inner()) = Some(path.clone());
	std::thread::spawn(move || {
		let Some(path) = real_path(path) else {
			log::warn!("quicklook: Space on an archive item that could not be extracted");
			return;
		};
		let IsOk = toggle(&path, &Exe);
		log::info!("quicklook: Space on {} -> {}", path.display(), if IsOk { "sent" } else { "not reached" });
		if IsOk {
			USED.store(true, std::sync::atomic::Ordering::Relaxed);
		}
	});

}

pub fn selection_is(path: &Path, Size: u64) {

	if !USED.load(std::sync::atomic::Ordering::Relaxed) {
		return;
	}
	let mut Last = FOLLOWED.lock().unwrap_or_else(|E| E.into_inner());
	if Last.as_deref() == Some(path) {
		return;
	}
	*Last = Some(path.to_path_buf());
	if !follow_worth_extracting(path, Size) {
		return;
	}
	let path = path.to_path_buf();
	std::thread::spawn(move || {
		if let Some(Real) = real_path(path) {
			follow(&Real);
		}
	});

}

pub fn installed() -> bool {

	static FOUND: OnceLock<bool> = OnceLock::new();
	*FOUND.get_or_init(|| desktop_exe().is_some() || store_installed())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_line_is_message_path_and_empty_options() {
		assert_eq!(line("QuickLook.App.PipeMessages.Toggle", Path::new(r"C:\A folder\photo.jpg")), "QuickLook.App.PipeMessages.Toggle|C:\\A folder\\photo.jpg|\r\n");
	}

	#[test]
	fn an_override_names_classic_quicklook_at_an_absolute_path() {

		assert!(valid_override(Path::new(r"C:\Portable Apps\QUICKLOOK.EXE")));
		for path in ["", "QuickLook.exe", r"C:QuickLook.exe", r"C:\Portable\QuickLook.Next.App.exe", r"C:\Portable|Other\QuickLook.exe"] {
			assert!(!valid_override(Path::new(path)), "{path:?}");
		}

	}

	#[test]
	#[ignore]
	fn manual_toggle() {

		let P = PathBuf::from(std::env::var("FW_QL_PATH").unwrap());
		println!("pipe {:?}", pipe());
		println!("send -> {}", send("QuickLook.App.PipeMessages.Toggle", &P));

	}

	#[test]
	fn looking_for_the_store_package_does_not_fail() {
		let _ = store_installed();
	}

	#[test]
	fn an_archive_itself_goes_to_quicklook_as_it_is() {

		let Dir = std::env::temp_dir().join(format!("fw-ql-2998-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Zip = Dir.join("paket.zip");
		let mut Eocd = b"PK\x05\x06".to_vec();
		Eocd.resize(22, 0);
		std::fs::write(&Zip, Eocd).unwrap();
		assert_eq!(real_path(Zip.clone()), Some(Zip.clone()));
		assert_eq!(real_path(Zip.join("a.txt")), None);
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn following_skips_a_big_archive_member() {

		let Dir = std::env::temp_dir().join(format!("fw-ql-follow-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Zip = Dir.join("paket.zip");
		std::fs::write(&Zip, b"PK").unwrap();
		assert!(follow_worth_extracting(&Zip.join("a.txt"), crate::archive_view::PREVIEW_EXTRACT_MAX));
		assert!(!follow_worth_extracting(&Zip.join("a.txt"), crate::archive_view::PREVIEW_EXTRACT_MAX + 1));
		assert!(follow_worth_extracting(&Dir.join("big.bin"), u64::MAX));
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn the_pipe_is_named_after_the_user() {

		let P = pipe().expect("the user's SID");
		assert!(P.starts_with(r"\\.\pipe\QuickLook.App.Pipe.S-1-5-"), "{P}");

	}
}
