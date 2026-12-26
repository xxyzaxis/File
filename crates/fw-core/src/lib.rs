pub mod cliphist;
pub mod ical;
pub mod addrcmd;
pub mod entry;
pub mod filediff;
pub mod format;
pub mod history;
pub mod hotkey;
pub mod media_duration;
pub mod tr;
pub mod namefilter;
pub mod emoji;
pub mod navtree;
pub mod openrules;
pub mod organize;
pub mod panecompare;
pub mod treecompare;
pub mod previewpane;
pub mod freedesktop_trash;
pub mod recycle_bin;
pub mod hyperdrive;
pub mod launchguard;
pub mod propcols;
pub mod rename;
pub mod shelf;
pub mod sort;
pub mod sortkeys;
pub mod syncstate;
pub mod dcjpeg;
pub mod thumbcache;
pub mod tags;
pub mod touched;
pub mod transfer;
pub mod treemap;

pub use entry::{Entry, EntryKind, attrs};
pub use history::{History, Location};
pub use sort::{SortDir, SortKey, SortSpec, SortThen};

pub fn backup_corrupt(Path: &std::path::Path) {

	let Ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_millis()).unwrap_or(0);
	let mut Name = Path.file_name().map(|N| N.to_os_string()).unwrap_or_default();
	Name.push(format!(".bozuk-{Ms}"));
	let _ = std::fs::rename(Path, Path.with_file_name(Name));

}

pub fn read_config(Path: &std::path::Path) -> std::io::Result<String> {

	let mut Last = None;
	for Attempt in 0..3 {
		match std::fs::read_to_string(Path) {
			Ok(T) => return Ok(T),
			Err(E) if E.kind() == std::io::ErrorKind::NotFound || E.kind() == std::io::ErrorKind::InvalidData => return Err(E),
			Err(E) => {
				Last = Some(E);
				if Attempt < 2 {
					std::thread::sleep(std::time::Duration::from_millis(80));
				}
			}
		}
	}
	Err(Last.unwrap_or_else(|| std::io::Error::other("read failed")))

}
pub mod desktop;
pub mod textload;
pub mod legacynames;
pub mod wintags;
#[cfg(kani)]
mod proofs;
