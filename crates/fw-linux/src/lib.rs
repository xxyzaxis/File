#![cfg(target_os = "linux")]

mod ops;
pub mod collate;
pub mod convert_documents;
pub mod dbus;
mod devices;
pub mod rotate_image;
pub mod ffmpeg_audio;
pub mod ffmpeg_video;
mod inotify;
pub mod indexer;
pub mod lockers;
pub mod gvfs;
#[path = "../../fw-win/src/embedded_thumb.rs"]
pub mod embedded_thumb;
#[path = "../../fw-win/src/sftp.rs"]
pub mod sftp;
#[path = "../../fw-win/src/tr.rs"]
pub mod tr;
pub mod mpegts;
pub mod openwith;
pub mod platform;
pub mod propcols;
pub mod recent;
pub mod search;
mod stubs;
pub mod thumbnails;

pub use platform::*;
pub use stubs::*;
pub use dbus::filemanager1;

pub use platform::drives::{Drive, DriveKind, list_drives};
pub use platform::known::{KnownFolder, known_folders};
pub use platform::listing::{ListError, list_dir, stat_entry};

pub(crate) fn on_path(Program: &str) -> bool {
	std::env::var_os("PATH").is_some_and(|P| std::env::split_paths(&P).any(|D| D.join(Program).is_file()))
}

pub fn has_subfolder(Dir: &std::path::Path) -> Option<bool> {

	let Entries = std::fs::read_dir(Dir).ok()?;
	for Entry in Entries.flatten() {
		if Entry.file_type().is_ok_and(|T| T.is_dir() || (T.is_symlink() && Entry.path().is_dir())) {
			return Some(true);
		}
	}
	Some(false)

}

pub fn explorer_age_ms() -> Option<u64> {
	None
}

pub fn process_age_ms() -> u64 {

	static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
	START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn lockers_reject_invalid_and_protected_pids() {

		let Forbidden = [
			0u32,
			1,
			std::process::id(),
			(i32::MAX as u32).saturating_add(1),
			u32::MAX,
		];
		for Pid in Forbidden {
			let Locker = lockers::Locker { pid: Pid, name: "test".into() };
			assert!(!lockers::can_close(&Locker), "can_close should reject pid {Pid}");
			assert_eq!(lockers::ask_to_close(Pid), 0, "ask_to_close should reject pid {Pid}");
			assert!(lockers::end(Pid).is_err(), "end should reject pid {Pid}");
			assert!(!lockers::running(Pid), "running should reject pid {Pid}");
		}

	}

	#[test]
	fn rename_no_replace_is_atomic_and_preserves_existing() {

		let Base = std::env::temp_dir().join(format!("fw-linux-rename-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Base).unwrap();

		let Src = Base.join("src.txt");
		let Dst = Base.join("dst.txt");
		let Fresh = Base.join("fresh.txt");
		let BrokenLink = Base.join("broken_link");

		std::fs::write(&Src, b"source").unwrap();
		std::fs::write(&Dst, b"existing").unwrap();

		let Failure = fileops::rename_no_replace(&Src, &Dst).unwrap_err();
		assert_eq!(Failure.kind(), std::io::ErrorKind::AlreadyExists);
		assert_eq!(std::fs::read(&Src).unwrap(), b"source");
		assert_eq!(std::fs::read(&Dst).unwrap(), b"existing");

		std::os::unix::fs::symlink(Base.join("nonexistent-target"), &BrokenLink).unwrap();
		let Failure = fileops::rename_no_replace(&Src, &BrokenLink).unwrap_err();
		assert_eq!(Failure.kind(), std::io::ErrorKind::AlreadyExists);
		assert!(Src.exists());

		fileops::rename_no_replace(&Src, &Fresh).unwrap();
		assert!(!Src.exists());
		assert_eq!(std::fs::read(&Fresh).unwrap(), b"source");

		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn default_fm_off_removes_only_our_name() {

		let Ours = "[Default Applications]\ninode/directory=com.foldwick.linux.desktop\ntext/plain=nvim.desktop\n";
		assert_eq!(default_fm::without_us(Ours), "[Default Applications]\ntext/plain=nvim.desktop\n");
		let Shared = "[Default Applications]\ninode/directory=com.foldwick.linux.desktop;thunar.desktop;\n";
		assert_eq!(default_fm::without_us(Shared), "[Default Applications]\ninode/directory=thunar.desktop;\n");
		let Other = "[Default Applications]\ninode/directory=thunar.desktop\n";
		assert_eq!(default_fm::without_us(Other), Other);
		let Entry = default_fm::entry_text("/usr/bin/foldwick");
		assert!(Entry.contains("MimeType=inode/directory;") && Entry.contains("Exec=\"/usr/bin/foldwick\" %U"));

	}

	#[test]
	fn list_dir_and_has_subfolder_classify_directory_symlinks_as_dirs() {

		let Base = std::env::temp_dir().join(format!("fw-symlink-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let TargetDir = Base.join("real_dir");
		let TargetFile = Base.join("real_file.txt");
		let ListingDir = Base.join("listing");
		std::fs::create_dir_all(&TargetDir).unwrap();
		std::fs::create_dir_all(&ListingDir).unwrap();
		std::fs::write(&TargetFile, b"hello").unwrap();
		std::os::unix::fs::symlink(&TargetDir, ListingDir.join("dir_link")).unwrap();
		std::os::unix::fs::symlink(&TargetFile, ListingDir.join("file_link")).unwrap();
		std::os::unix::fs::symlink(Base.join("does_not_exist"), ListingDir.join("broken_link")).unwrap();

		let mut Entries = Vec::new();
		listing::list_dir(&ListingDir, 64, &|| false, &mut |B| Entries.extend(B)).unwrap();

		let DirLink = Entries.iter().find(|E| &*E.name == "dir_link").expect("dir_link listed");
		assert!(DirLink.is_dir(), "symlink to directory should be EntryKind::Dir");
		assert!(DirLink.link, "dir_link should retain link flag");

		let FileLink = Entries.iter().find(|E| &*E.name == "file_link").expect("file_link listed");
		assert!(!FileLink.is_dir(), "symlink to file should be EntryKind::File");
		assert!(FileLink.link, "file_link should retain link flag");
		assert_eq!(FileLink.size, 5);

		let BrokenLink = Entries.iter().find(|E| &*E.name == "broken_link").expect("broken_link listed");
		assert!(!BrokenLink.is_dir());
		assert!(BrokenLink.link);

		assert_eq!(has_subfolder(&ListingDir), Some(true));
		assert!(fileinfo::info(&ListingDir.join("dir_link")).unwrap().is_dir);
		let _ = std::fs::remove_dir_all(&Base);

	}
}
