#![no_main]

use libfuzzer_sys::fuzz_target;
use std::path::PathBuf;

const EXTS: &[&str] = &[
	"zip", "7z", "rar", "iso", "tar", "tar.gz", "tar.zst", "tar.xz", "tar.bz2", "gz", "xz", "zst", "bz2",
];

fn work_dir() -> PathBuf {

	let Dir = std::env::temp_dir().join(format!("fw-fuzz-archive-{}", std::process::id()));
	std::fs::create_dir_all(&Dir).unwrap();
	Dir

}

fuzz_target!(|data: &[u8]| {
	let Some((&pick, body)) = data.split_first() else { return };
	let ext = EXTS[pick as usize % EXTS.len()];
	let dir = work_dir();
	let file = dir.join(format!("input.{ext}"));
	let out = dir.join("out");
	let _ = std::fs::remove_dir_all(&out);
	if std::fs::write(&file, body).is_ok() {
		let _ = fw_archive::list(&file);
		let opts = fw_archive::Options { max_bytes: Some(8 << 20), ..Default::default() };
		let _ = fw_archive::extract_with(&file, &out, &opts, &mut |_| {}, &|| false);
	}
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&file);
});
