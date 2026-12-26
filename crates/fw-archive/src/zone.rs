use std::path::Path;
use std::sync::Arc;

pub(crate) type Mark = Option<Arc<[u8]>>;

#[cfg(windows)]
fn stream(P: &Path) -> std::ffi::OsString {

	let mut S = P.as_os_str().to_owned();
	S.push(":Zone.Identifier");
	S

}

#[cfg(windows)]
pub(crate) fn of(Archive: &Path, Dest: &Path) -> Mark {

	let To = Dest.to_string_lossy().to_lowercase();
	if To.contains(r"\wsl.localhost\") || To.contains(r"\wsl$\") {
		return None;
	}
	let mut Best: Option<(u32, Vec<u8>)> = None;
	for Part in crate::volume::volume_set(Archive) {
		let Some(Mark) = read(&Part) else { continue };
		let Zone = zone_id(&Mark);
		if Best.as_ref().is_none_or(|(Z, _)| Zone > *Z) {
			Best = Some((Zone, Mark));
		}
	}
	Best.map(|(_, Mark)| Mark.into())

}

#[cfg(windows)]
fn read(File: &Path) -> Option<Vec<u8>> {

	use std::io::Read;
	let mut Mark = Vec::new();
	std::fs::File::open(stream(File)).ok()?.take(64 << 10).read_to_end(&mut Mark).ok()?;
	(!Mark.is_empty()).then_some(Mark)

}

#[cfg(windows)]
fn zone_id(Mark: &[u8]) -> u32 {

	let Text = String::from_utf8_lossy(Mark);
	Text.lines().find_map(|L| L.trim().strip_prefix("ZoneId=")?.trim().parse().ok()).unwrap_or(3)

}

#[cfg(not(windows))]
pub(crate) fn of(Archive: &Path, _: &Path) -> Mark {
	crate::volume::volume_set(Archive).iter().find_map(|Part| crate::quarantine::of(Part))
}

#[cfg(windows)]
pub(crate) fn put(Mark: &Mark, File: &Path) {
	if let Some(M) = Mark {
		let _ = std::fs::write(stream(File), M);
	}
}

#[cfg(not(windows))]
pub(crate) fn put(_: &Mark, _: &Path) {}

#[cfg(all(test, windows))]
mod tests {
	use super::stream;
	use std::fs;

	#[test]
	fn what_comes_out_of_a_downloaded_archive_is_marked_too() {

		let D = std::env::temp_dir().join(format!("fw-zone-{}", std::process::id()));
		let _ = fs::remove_dir_all(&D);
		let From = D.join("from");
		fs::create_dir_all(From.join("sub")).unwrap();
		fs::write(From.join("a.txt"), b"small").unwrap();
		fs::write(From.join("sub/big.bin"), vec![7u8; 5 << 20]).unwrap();
		let Old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
		fs::File::options().write(true).open(From.join("a.txt")).unwrap().set_modified(Old).unwrap();
		for (Name, Format) in [("t.zip", crate::Format::Zip), ("t.7z", crate::Format::SevenZ), ("t.tar.gz", crate::Format::TarGz), ("t.tar.zst", crate::Format::TarZst)] {
			let Arch = D.join(Name);
			crate::compress(&[From.join("a.txt"), From.join("sub")], &Arch, Format, 3, &mut |_| {}, &|| false).unwrap();
			for Mark in [None, Some(&b"[ZoneTransfer]\r\nZoneId=3\r\n"[..])] {
				if let Some(M) = Mark {
					fs::write(stream(&Arch), M).unwrap();
				}
				let Out = D.join(format!("out-{Name}-{}", Mark.is_some()));
				fs::create_dir_all(&Out).unwrap();
				fs::write(Out.join("mine.txt"), b"x").unwrap();
				crate::extract(&Arch, &Out, &mut |_| {}, &|| false).unwrap();
				for F in ["a.txt", "sub/big.bin"] {
					assert_eq!(fs::read(stream(&Out.join(F))).ok().as_deref(), Mark, "{Name} {F}");
				}
				assert!(fs::read(stream(&Out.join("mine.txt"))).is_err(), "a file that was there before");
				let Time = fs::metadata(Out.join("a.txt")).unwrap().modified().unwrap();
				assert!(Time.duration_since(Old).unwrap_or_default().as_secs() < 3, "{Name}: the mark changed the file's time");
			}
		}
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn one_marked_volume_marks_what_comes_out_of_the_set() {

		let D = std::env::temp_dir().join(format!("fw-zone-set-{}", std::process::id()));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		let From = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/volumes");
		let Vol = |N: u32| D.join(format!("vol.part{N}.rar"));
		for N in 1..=3 {
			fs::write(Vol(N), fs::read(From.join(format!("vol.part{N}.rar"))).unwrap()).unwrap();
		}
		let Internet = &b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.com/\r\n"[..];
		let Intranet = &b"[ZoneTransfer]\r\nZoneId=1\r\n"[..];
		for (I, (Marks, Want)) in [
			(vec![], None),
			(vec![(3, Internet)], Some(Internet)),
			(vec![(1, Intranet), (2, Internet)], Some(Internet)),
			(vec![(1, Internet), (2, Intranet)], Some(Internet)),
		]
		.into_iter()
		.enumerate()
		{
			for N in 1..=3 {
				let _ = fs::remove_file(stream(&Vol(N)));
			}
			for (N, M) in Marks {
				fs::write(stream(&Vol(N)), M).unwrap();
			}
			let Out = D.join(format!("out{I}"));
			crate::extract(&Vol(1), &Out, &mut |_| {}, &|| false).unwrap();
			let mut Files = 0;
			let mut Dirs = vec![Out];
			while let Some(Dir) = Dirs.pop() {
				for E in fs::read_dir(Dir).unwrap() {
					let P = E.unwrap().path();
					if P.is_dir() {
						Dirs.push(P);
					} else {
						Files += 1;
						assert_eq!(fs::read(stream(&P)).ok().as_deref(), Want, "case {I}: {}", P.display());
					}
				}
			}
			assert!(Files > 0, "case {I}: nothing came out");
		}
		let _ = fs::remove_dir_all(&D);

	}
}
