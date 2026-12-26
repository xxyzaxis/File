use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};

use anyhow::Result;

use super::{ExtractStats, Only, quarantine, unique_path, unlinked, zone::Mark};

#[cfg(not(windows))]
use std::os::unix::fs::symlink;

#[cfg(windows)]
fn symlink(_: &Path, _: &Path) -> std::io::Result<()> {
	Err(std::io::ErrorKind::Unsupported.into())
}

pub(crate) fn attributes_of_rar(E: &rarchive::Entry) -> u64 {

	let Kind = match (E.is_dir, E.is_link) {
		(true, _) => 0o040000,
		(_, true) if E.algo >= 15 => 0o120000,
		(_, true) => return 0,
		_ => 0o100000,
	};
	let Unix = E.attributes <= 0xFFFF && E.attributes & 0o170000 == Kind && E.attributes & 0o400 != 0;
	if Unix { E.attributes << 16 } else { 0 }

}

pub(crate) fn is_link(Attributes: u64) -> bool {
	(Attributes >> 16) & 0o170000 == 0o120000
}

pub(crate) fn can_make(Size: u64) -> bool {
	cfg!(not(windows)) && (1..=4096u64).contains(&Size)
}

pub(crate) fn mode_of(Attributes: u64) -> Option<u32> {

	let Mode = (Attributes >> 16) as u32 & 0xFFFF;
	let Known = match Mode & 0o170000 {
		0o100000 | 0o040000 => true,
		0 => Mode & 0o400 != 0,
		_ => false,
	};
	(cfg!(not(windows)) && Known).then_some(Mode)

}

pub(crate) fn set_mode(Made: &File, Mode: Option<u32>) {

	#[cfg(not(windows))]
	if let (Some(Mode), Ok(M)) = (Mode, Made.metadata()) {
		use std::os::unix::fs::PermissionsExt;
		let New = M.permissions().mode();
		let Left = New | (New & 0o444) >> 2;
		let Owner = if M.is_dir() { 0o700 } else { 0o600 };
		let _ = Made.set_permissions(fs::Permissions::from_mode(Mode & Left & 0o777 | Owner));
	}
	#[cfg(windows)]
	let _ = (Made, Mode);

}

#[derive(Default)]
pub(crate) struct Links(Vec<(PathBuf, PathBuf)>);

impl Links {
	pub(crate) fn add(&mut self, Rel: PathBuf, To: Vec<u8>) {

		#[cfg(not(windows))]
		let To = <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(To);
		#[cfg(windows)]
		let To = String::from_utf8_lossy(&To).into_owned();
		self.0.push((Rel, To.into()));

	}

	pub(crate) fn make(self, Dest: &Path, only: &Only, mark: &Mark, Relinked: &mut HashMap<PathBuf, PathBuf>, Stats: &mut ExtractStats) -> Result<()> {

		let mut Made = Vec::new();
		for (Rel, To) in self.0 {
			let At = unlinked(Dest, &Rel, false, Relinked)?;
			let Dir = At.parent().unwrap_or(Path::new(""));
			let Above = only.above(&Rel);
			let (Top, Dir): (PathBuf, PathBuf) = (Dest.join(Dir.iter().take(Above).collect::<PathBuf>()), Dir.iter().skip(Above).collect());
			let Wanted = only.settle(&Rel, Dest.join(&At)).0;
			let path = unique_path(&Wanted, true);
			if inside(&Top, &Dir, &To, false) && quarantine::create_dir_all(mark, &Top.join(&Dir)).is_ok() && symlink(&To, &path).is_ok() {
				quarantine::path(mark, &path);
				Stats.renamed += u64::from(path != Wanted);
				Made.push((path, Top, Dir, To, only.picked(&Rel)));
			} else {
				Stats.skipped += 1;
			}
		}
		for (path, Top, Dir, To, Picked) in Made {
			if inside(&Top, &Dir, &To, true) && (!Picked || path.exists()) {
				Stats.files += 1;
			} else {
				let _ = fs::remove_file(&path);
				Stats.skipped += 1;
			}
		}
		Ok(())

	}
}

pub fn recheck_links(Dest: &Path, Items: &[PathBuf]) -> u64 {

	let (mut Gone, mut Left) = (0, if cfg!(windows) { Vec::new() } else { Items.to_vec() });
	while let Some(P) = Left.pop() {
		let Ok(Kind) = fs::symlink_metadata(&P).map(|M| M.file_type()) else { continue };
		if Kind.is_dir() {
			Left.extend(fs::read_dir(&P).into_iter().flatten().flatten().map(|E| E.path()));
		} else if Kind.is_symlink()
			&& let (Ok(To), Some(Ok(Dir))) = (fs::read_link(&P), P.parent().map(|D| D.strip_prefix(Dest)))
			&& !inside(Dest, Dir, &To, true)
		{
			Gone += u64::from(fs::remove_file(&P).is_ok());
		}
	}
	Gone

}

fn inside(Dest: &Path, Dir: &Path, To: &Path, All: bool) -> bool {

	let mut Hops = 32u32;
	lands(Dest, Dir.to_path_buf(), To, All, &mut Hops).is_some()

}

fn lands(Dest: &Path, mut At: PathBuf, To: &Path, All: bool, Hops: &mut u32) -> Option<PathBuf> {

	for Part in To.components() {
		match Part {
			Component::CurDir => {}
			Component::ParentDir if All && fs::symlink_metadata(Dest.join(&At)).is_err() => return None,
			Component::ParentDir if At.pop() => {}
			Component::Normal(Name) => {
				At.push(Name);
				if let Ok(Next) = fs::read_link(Dest.join(&At)) {
					*Hops = Hops.checked_sub(1)?;
					At.pop();
					At = lands(Dest, At, &Next, All, Hops)?;
				}
			}
			Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
		}
	}
	Some(At)

}

#[cfg(all(test, unix))]
mod tests {
	use std::fs::{self, File};
	use std::io::{Cursor, Write};
	use std::os::unix::fs::{PermissionsExt, symlink};
	use std::path::{Path, PathBuf};

	use crate::{ExtractStats, Options, extract, extract_with, parwrite};

	type Member<'a> = (&'a str, u32, &'a str);

	fn tmp(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-links-{Tag}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		D

	}

	fn make_zip(path: &Path, Members: &[Member]) {

		let mut Zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
		let O = zip::write::SimpleFileOptions::default();
		for (Name, Mode, Data) in Members {
			if *Mode & 0o040000u32 == 0o040000u32 {
				Zw.add_directory(*Name, O).unwrap();
			} else {
				Zw.start_file(*Name, O).unwrap();
				Zw.write_all(Data.as_bytes()).unwrap();
			}
		}
		let mut Z = Zw.finish().unwrap().into_inner();
		let mut At = u32::from_le_bytes(Z[Z.len() - 6..Z.len() - 2].try_into().unwrap()) as usize;
		for (_, Mode, _) in Members {
			assert_eq!(&Z[At..At + 4], b"PK\x01\x02");
			Z[At + 5] = 3;
			Z[At + 38..At + 42].copy_from_slice(&(Mode << 16).to_le_bytes());
			let Len = |O: usize| u16::from_le_bytes([Z[At + O], Z[At + O + 1]]) as usize;
			At += 46 + Len(28) + Len(30) + Len(32);
		}
		fs::write(path, Z).unwrap();

	}

	fn make_7z(path: &Path, Members: &[Member]) {

		use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};
		let mut Sw = ArchiveWriter::create(path).unwrap();
		let (mut Entries, mut Data) = (Vec::new(), Vec::new());
		for (Name, Mode, Bytes) in Members {
			let Dir = *Mode & 0o040000u32 == 0o040000u32;
			let mut E = if Dir { ArchiveEntry::new_directory(Name) } else { ArchiveEntry::new_file(Name) };
			E.has_windows_attributes = true;
			E.windows_attributes = (Mode << 16) | 0x8000 | if Dir { 0x10 } else { 0x20 };
			if Dir {
				Sw.push_archive_entry::<&[u8]>(E, None).unwrap();
			} else {
				Entries.push(E);
				Data.push(SourceReader::new(Bytes.as_bytes()));
			}
		}
		if !Entries.is_empty() {
			Sw.push_archive_entries(Entries, Data).unwrap();
		}
		Sw.finish().unwrap();

	}

	fn make_tar(path: &Path, Members: &[Member]) {

		let mut Tb = tar::Builder::new(File::create(path).unwrap());
		for (Name, Mode, Data) in Members {
			let mut H = tar::Header::new_gnu();
			H.set_mode(Mode & 0o7777);
			H.set_size(0);
			if *Mode & 0o120000u32 == 0o120000u32 {
				H.set_entry_type(tar::EntryType::Symlink);
				Tb.append_link(&mut H, Name, Data).unwrap();
			} else if *Mode & 0o040000u32 == 0o040000u32 {
				H.set_entry_type(tar::EntryType::Directory);
				Tb.append_data(&mut H, Name, &b""[..]).unwrap();
			} else {
				H.set_size(Data.len() as u64);
				Tb.append_data(&mut H, Name, Data.as_bytes()).unwrap();
			}
		}
		Tb.into_inner().unwrap();

	}

	fn make_rar(path: &Path, Members: &[Member]) {

		let Members: Vec<Member> = Members.iter().map(|&(Name, Mode, Data)| (Name.trim_end_matches('/'), Mode, Data)).collect();
		fs::write(path, crate::rar::fixture::rar4(&Members)).unwrap();

	}

	fn archives(Dir: &Path, Members: &[Member]) -> Vec<PathBuf> {

		let At = ["a.zip", "a.7z", "a.tar", "a.rar"].map(|N| Dir.join(N));
		make_zip(&At[0], Members);
		make_7z(&At[1], Members);
		make_tar(&At[2], Members);
		make_rar(&At[3], Members);
		At.to_vec()

	}

	fn beside(Arch: &Path, Tag: &str) -> PathBuf {
		Arch.with_file_name(format!("{}-{Tag}", Arch.file_name().unwrap().display()))
	}

	fn unpack(Arch: &Path, Dest: &Path) -> ExtractStats {
		extract(Arch, Dest, &mut |_| {}, &|| false).unwrap()
	}

	fn mode(P: &Path) -> u32 {
		fs::symlink_metadata(P).unwrap().permissions().mode() & 0o7777
	}

	fn umask(Dir: &Path) -> u32 {

		let D = Dir.join("umask");
		fs::create_dir(&D).unwrap();
		0o777 & !mode(&D)

	}

	#[test]
	fn links_are_made_and_permissions_set() {

		let Out = tmp("made");
		let umask = umask(&Out);
		let Big = "b".repeat(parwrite::SMALL as usize + 1);
		let Members = [
			("app/run", 0o120000u32 | 0o755, "bin/run.sh"),
			("app/Lib", 0o120000u32 | 0o755, "Versions/Current/Lib"),
			("app/Versions/Current", 0o120000u32 | 0o755, "A"),
			("app/gone", 0o120000u32 | 0o755, "not here"),
			("app/", 0o040000u32 | 0o755, ""),
			("app/bin/", 0o040000u32 | 0o555, ""),
			("app/bin/up", 0o120000u32 | 0o755, ".."),
			("app/bin/run.sh", 0o100000u32 | 0o755, "#!/bin/sh\n"),
			("app/shared/", 0o040000u32 | 0o1777, ""),
			("app/Versions/A/Lib", 0o100000u32 | 0o755, "lib"),
			("app/secret.txt", 0o100000u32 | 0o600, "s"),
			("app/read-only.txt", 0o100000u32 | 0o444, "r"),
			("app/nobody.txt", 0o100000u32, "n"),
			("app/set-ids.sh", 0o100000u32 | 0o6755, "i"),
			("app/anyone.txt", 0o100000u32 | 0o666, "a"),
			("app/big.bin", 0o100000u32 | 0o750, Big.as_str()),
		];
		for Arch in archives(&Out, &Members) {
			let Dest = beside(&Arch, "out");
			let St = unpack(&Arch, &Dest);
			let What = Arch.display();
			assert_eq!((St.files, St.dirs, St.skipped, St.renamed), (13, 3, 0, 0), "{What}");
			for (Name, _, To) in Members.iter().filter(|M| M.1 & 0o120000u32 == 0o120000u32) {
				assert_eq!(fs::read_link(Dest.join(Name)).unwrap(), Path::new(To), "{What}: {Name}");
			}
			assert_eq!(fs::read(Dest.join("app/run")).unwrap(), b"#!/bin/sh\n", "{What}");
			assert_eq!(fs::read(Dest.join("app/Lib")).unwrap(), b"lib", "{What}");
			for (Name, Want) in [
				("app", 0o755),
				("app/bin", 0o755),
				("app/bin/run.sh", 0o755),
				("app/shared", 0o777),
				("app/secret.txt", 0o600),
				("app/read-only.txt", 0o644),
				("app/nobody.txt", 0o600),
				("app/set-ids.sh", 0o755),
				("app/anyone.txt", 0o666),
				("app/big.bin", 0o750),
			] {
				let Want = if Name == "app/nobody.txt" && Arch.extension().unwrap() == "rar" { 0o666 } else { Want };
				assert_eq!(mode(&Dest.join(Name)), Want & !umask, "{What}: {Name}");
			}
		}
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_rar_5_from_unix_keeps_its_permissions() {

		use crate::rar::fixture::{Item, volume};
		let Out = tmp("rar5");
		let umask = umask(&Out);
		let Arch = Out.join("a.rar");
		let Big = vec![b'b'; parwrite::SMALL as usize + 1];
		let Items = [
			Item::Unix("bin", 0o040000u32 | 0o700, b""),
			Item::Unix("bin/run.sh", 0o100000u32 | 0o4755, b"#!/bin/sh\n"),
			Item::Unix("bin/big", 0o100000u32 | 0o750, &Big),
			Item::Unix("secret.txt", 0o100000u32 | 0o600, b"s"),
			Item::Unix("server.txt", 0x8020, b"w"),
			Item::Unix("vault", 0x4010, b""),
			Item::Unix("plain.txt", 0x20, b"w"),
			Item::File("old.txt", b"o"),
		];
		fs::write(&Arch, volume(&Items, 0, false)).unwrap();
		let Dest = Out.join("out");
		let St = unpack(&Arch, &Dest);
		assert_eq!((St.files, St.dirs, St.skipped), (6, 2, 0));
		for (Name, Want) in [("bin", 0o700), ("bin/run.sh", 0o755), ("bin/big", 0o750), ("secret.txt", 0o600), ("server.txt", 0o666), ("vault", 0o777), ("plain.txt", 0o666), ("old.txt", 0o666)] {
			assert_eq!(mode(&Dest.join(Name)), Want & !umask, "{Name}");
		}
		let _ = fs::remove_dir_all(&Out);

	}

	fn lead_to(Dir: &Path, Found: &mut Vec<(PathBuf, PathBuf)>) {
		for E in fs::read_dir(Dir).unwrap() {
			let P = E.unwrap().path();
			let M = fs::symlink_metadata(&P).unwrap();
			if M.is_dir() {
				lead_to(&P, Found);
			} else if M.file_type().is_symlink()
				&& let Ok(To) = fs::canonicalize(&P)
			{
				Found.push((P, To));
			}
		}
	}

	fn attack(Tag: &str, Members: &[Member], Check: &dyn Fn(&Path, ExtractStats, &str)) {

		let Back: Vec<Member> = Members.iter().rev().copied().collect();
		for (Order, Members) in [("given", Members), ("reversed", &Back[..])] {
			let Out = tmp(&format!("{Tag}-{Order}"));
			for Arch in archives(&Out, Members) {
				let What = format!("{Tag}, {Order} order, {}", Arch.extension().unwrap().display());
				let Box = beside(&Arch, "box");
				let (Dest, Outside) = (Box.join("dest"), Box.join("outside"));
				fs::create_dir_all(&Dest).unwrap();
				fs::create_dir_all(&Outside).unwrap();
				fs::write(Outside.join("victim.txt"), b"keep me").unwrap();
				symlink("../outside", Dest.join("here")).unwrap();
				let St = unpack(&Arch, &Dest);
				fs::remove_file(Dest.join("here")).unwrap();
				assert_eq!(fs::read(Outside.join("victim.txt")).unwrap(), b"keep me", "{What}");
				assert_eq!(fs::read_dir(&Outside).unwrap().count(), 1, "{What}: something was written outside");
				let mut links = Vec::new();
				lead_to(&Dest, &mut links);
				let Inside = fs::canonicalize(&Dest).unwrap();
				assert!(links.iter().all(|(_, to)| to.starts_with(&Inside)), "{What}: {links:?}");
				Check(&Dest, St, &What);
			}
			let _ = fs::remove_dir_all(&Out);
		}

	}

	fn missing(P: PathBuf) -> bool {
		fs::symlink_metadata(P).is_err()
	}

	#[test]
	fn a_link_to_an_absolute_path_is_left_out() {
		attack("absolute", &[("abs", 0o120000u32 | 0o777, "/etc/hosts"), ("ok.txt", 0o100000u32 | 0o644, "ok")], &|Dest, St, What| {
			assert_eq!((St.files, St.skipped), (1, 1), "{What}");
			assert!(missing(Dest.join("abs")), "{What}");
		});
	}

	#[test]
	fn a_link_up_out_of_the_destination_is_left_out() {

		let Members = [
			("up", 0o120000u32 | 0o777, "../outside"),
			("a/b/up", 0o120000u32 | 0o777, "../../../outside/victim.txt"),
			("a/down-and-up", 0o120000u32 | 0o777, "b/../../../outside"),
			("a/b/top", 0o120000u32 | 0o777, "../.."),
		];
		attack("up", &Members, &|Dest, St, What| {
			assert_eq!((St.files, St.skipped), (1, 3), "{What}");
			assert_eq!(fs::read_link(Dest.join("a/b/top")).unwrap(), Path::new("../.."), "{What}");
		});

	}

	#[test]
	fn a_file_inside_a_link_is_never_written_through_it() {

		attack("through-out", &[("sub", 0o120000u32 | 0o777, "../outside"), ("sub/x.txt", 0o100000u32 | 0o644, "x")], &|Dest, St, What| {
			assert_eq!((St.files, St.skipped), (1, 1), "{What}");
			assert!(fs::symlink_metadata(Dest.join("sub")).unwrap().is_dir(), "{What}");
			assert_eq!(fs::read(Dest.join("sub/x.txt")).unwrap(), b"x", "{What}");
		});
		let Members = [("real/", 0o040000u32 | 0o755, ""), ("sub", 0o120000u32 | 0o777, "real"), ("sub/x.txt", 0o100000u32 | 0o644, "x")];
		attack("through-in", &Members, &|Dest, St, What| {
			assert_eq!((St.files, St.skipped, St.renamed), (2, 0, 1), "{What}");
			assert!(missing(Dest.join("real/x.txt")), "{What}");
			assert_eq!(fs::read(Dest.join("sub/x.txt")).unwrap(), b"x", "{What}");
			assert_eq!(fs::read_link(Dest.join("sub (2)")).unwrap(), Path::new("real"), "{What}");
		});
		attack("link-in-link", &[("d", 0o120000u32 | 0o777, "."), ("d/e", 0o120000u32 | 0o777, "..")], &|_, St, What| assert_eq!((St.files, St.skipped), (2, 0), "{What}"));

	}

	#[test]
	fn a_link_out_through_another_link_is_left_out() {

		let Members = [("a/b/c/top", 0o120000u32 | 0o777, "../../.."), ("out", 0o120000u32 | 0o777, "a/b/c/top/../outside")];
		attack("chain", &Members, &|Dest, St, What| {
			assert_eq!((St.files, St.skipped), (1, 1), "{What}");
			assert!(missing(Dest.join("out")), "{What}");
		});
		let Members = [("a/b/c/top", 0o120000u32 | 0o777, "../../.."), ("out", 0o120000u32 | 0o777, "A/B/C/TOP/../outside")];
		attack("chain-letters", &Members, &|_, _, _| {});
		attack("chain-there", &[("through", 0o120000u32 | 0o777, "here/victim.txt")], &|Dest, St, What| {
			assert_eq!((St.files, St.skipped), (0, 1), "{What}");
			assert!(missing(Dest.join("through")), "{What}");
		});

	}

	#[test]
	fn a_link_that_a_second_archive_would_turn_outwards_is_left_out() {

		let (Out, Other) = (tmp("turn-first"), tmp("turn-second"));
		let First = archives(&Out, &[("turn", 0o120000u32 | 0o777, "gone/.."), ("later", 0o120000u32 | 0o777, "gone/x.txt")]);
		let Second = archives(&Other, &[("gone", 0o120000u32 | 0o777, "."), ("x.txt", 0o100000u32 | 0o644, "x")]);
		for (One, Two) in First.iter().zip(&Second) {
			let Dest = beside(One, "out");
			let St = unpack(One, &Dest);
			assert_eq!((St.files, St.skipped), (1, 1), "{}", One.display());
			unpack(Two, &Dest);
			let mut links = Vec::new();
			lead_to(&Dest, &mut links);
			let Inside = fs::canonicalize(&Dest).unwrap();
			assert!(links.iter().all(|(_, to)| to.starts_with(&Inside)), "{}: {links:?}", One.display());
			assert_eq!(fs::read(Dest.join("later")).unwrap(), b"x", "{}", One.display());
		}
		let _ = fs::remove_dir_all(&Out);
		let _ = fs::remove_dir_all(&Other);

	}

	#[test]
	fn links_round_in_a_circle_do_not_hang() {
		attack("circle", &[("one", 0o120000u32 | 0o777, "two"), ("two", 0o120000u32 | 0o777, "one"), ("self", 0o120000u32 | 0o777, "self/x")], &|_, St, What| {
			assert_eq!(St.files + St.skipped, 3, "{What}");
		});
	}

	#[test]
	fn a_folder_that_was_there_keeps_its_permissions() {

		let Out = tmp("there");
		let umask = umask(&Out);
		for Arch in archives(&Out, &[("app/", 0o040000u32 | 0o777, ""), ("app/new/", 0o040000u32 | 0o750, ""), ("app/new/x.txt", 0o100000u32 | 0o640, "x")]) {
			let Dest = beside(&Arch, "out");
			fs::create_dir_all(Dest.join("app")).unwrap();
			fs::set_permissions(Dest.join("app"), fs::Permissions::from_mode(0o700)).unwrap();
			unpack(&Arch, &Dest);
			assert_eq!(mode(&Dest.join("app")), 0o700, "{}", Arch.display());
			assert_eq!(mode(&Dest.join("app/new")), 0o750 & !umask, "{}", Arch.display());
			assert_eq!(mode(&Dest.join("app/new/x.txt")), 0o640 & !umask, "{}", Arch.display());
		}
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn only_links_of_the_selection_are_made_and_counted() {

		let Out = tmp("selection");
		let Members = [("a.txt", 0o100000u32 | 0o644, "a"), ("in", 0o120000u32 | 0o777, "a.txt"), ("out", 0o120000u32 | 0o777, "/etc/hosts")];
		for Arch in archives(&Out, &Members) {
			for (Name, Files, Skipped) in [("a.txt", 1, 0), ("in", 0, 1), ("out", 0, 1)] {
				let Dest = beside(&Arch, Name);
				let Opts = Options { only: vec![Name.into()], ..Default::default() };
				let St = extract_with(&Arch, &Dest, &Opts, &mut |_| {}, &|| false).unwrap();
				assert_eq!((St.files, St.skipped), (Files, Skipped), "{}: {Name}", Arch.display());
				assert_eq!(fs::read_dir(&Dest).unwrap().count() as u64, Files, "{}: {Name}", Arch.display());
			}
		}
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_link_selected_without_what_it_leads_to_is_left_out() {

		let Out = tmp("alone");
		for Arch in archives(&Out, &[("d/real.txt", 0o100000u32 | 0o644, "r"), ("d/link", 0o120000u32 | 0o777, "real.txt")]) {
			for (Tag, only, Want) in [("link", vec!["d/link"], (0, 1)), ("both", vec!["d/link", "d/real.txt"], (2, 0)), ("folder", vec!["d"], (2, 0))] {
				let Opts = Options { only: only.into_iter().map(String::from).collect(), ..Default::default() };
				let Dest = beside(&Arch, Tag);
				let St = extract_with(&Arch, &Dest, &Opts, &mut |_| {}, &|| false).unwrap();
				assert_eq!((St.files, St.skipped), Want, "{}: {Tag}", Arch.display());
				assert_eq!(fs::read(Dest.join("d/link")).ok(), (Want.0 == 2).then(|| b"r".to_vec()), "{}: {Tag}", Arch.display());
				assert_eq!(missing(Dest.join("d/link")), Want.0 == 0, "{}: {Tag}", Arch.display());
			}
		}
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn links_of_a_member_moved_out_of_its_folder_stay_inside() {

		let Out = tmp("moved");
		let Members = [
			("a/b/evil/readme.txt", 0o100000u32 | 0o644, "r"),
			("a/b/evil/pictures", 0o120000u32 | 0o777, "../../.ssh"),
			("a/b/evil/round", 0o120000u32 | 0o777, "../../b/evil/readme.txt"),
			("a/b/evil/in", 0o120000u32 | 0o777, "readme.txt"),
			("a/b/evil/beside", 0o120000u32 | 0o777, "../next.txt"),
			("a/b/next.txt", 0o100000u32 | 0o644, "n"),
		];
		for Arch in archives(&Out, &Members) {
			let (Scratch, Home, What) = (beside(&Arch, "scratch"), beside(&Arch, "home"), Arch.display());
			fs::create_dir_all(Home.join(".ssh")).unwrap();
			fs::create_dir_all(Home.join("Desktop")).unwrap();
			fs::write(Home.join(".ssh/key"), b"key").unwrap();
			let Opts = Options { only: vec!["a/b/evil".into()], ..Default::default() };
			let St = extract_with(&Arch, &Scratch, &Opts, &mut |_| {}, &|| false).unwrap();
			assert_eq!((St.files, St.skipped), (3, 2), "{What}");
			let Evil = Home.join("Desktop/evil");
			fs::rename(Scratch.join("a/b/evil"), &Evil).unwrap();
			assert!(fs::read(Evil.join("pictures/key")).is_err(), "{What}: a link leads out of the Desktop");
			assert!(missing(Evil.join("pictures")) && missing(Evil.join("round")), "{What}");
			assert_eq!(fs::read(Evil.join("in")).unwrap(), b"r", "{What}");
			assert_eq!(fs::read_link(Evil.join("beside")).unwrap(), Path::new("../next.txt"), "{What}");
		}
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_link_that_was_there_does_not_lead_moved_ones_outside() {

		let Out = tmp("moved");
		let Away = Out.join("away");
		fs::create_dir_all(&Away).unwrap();
		fs::write(Away.join("s.txt"), "secret").unwrap();
		let Folder = |Name: &str| {
			let D = Out.join(Name);
			fs::create_dir_all(D.join("p")).unwrap();
			symlink(&Away, D.join("own")).unwrap();
			symlink(&Away, D.join("p/own")).unwrap();
			D
		};
		let Members = [
			("p/deep", 0o120000u32 | 0o755, "own/s.txt"),
			("p/up", 0o120000u32 | 0o755, "../own/s.txt"),
			("p/ok", 0o120000u32 | 0o755, "f.txt"),
			("p/gone", 0o120000u32 | 0o755, "nothing"),
			("p/f.txt", 0o100000u32 | 0o644, "f"),
			("top", 0o120000u32 | 0o755, "own/s.txt"),
			("fine", 0o120000u32 | 0o755, "p/f.txt"),
		];
		let Check = |D: &Path, P: &str| {
			for Name in ["own".to_string(), "p/own".into()] {
				assert_eq!(fs::read_link(D.join(&Name)).unwrap(), Away, "{}: {Name}", D.display());
			}
			for Name in [format!("{P}/deep"), format!("{P}/up"), "top".into()] {
				let There = fs::symlink_metadata(D.join(&Name)).is_ok();
				assert!(!There || P != "p" && Name.ends_with("/deep"), "{}: {Name}", D.display());
			}
			for (Name, To) in [(format!("{P}/ok"), "f.txt"), (format!("{P}/gone"), "nothing"), ("fine".into(), "p/f.txt")] {
				assert_eq!(fs::read_link(D.join(&Name)).unwrap(), Path::new(To), "{}: {Name}", D.display());
			}
		};
		let Tar = Out.join("a.tar");
		make_tar(&Tar, &Members);
		let D = Folder("tar");
		let mut Keep = |Found: &[crate::Clash]| Some(vec![crate::Taken::KeepBoth; Found.len()]);
		let (St, _) = crate::extract_asking(&Tar, &D, crate::Place::Folder, &Options::default(), &mut Keep, &mut |_| {}, &|| false).unwrap();
		Check(&D, "p");
		assert_eq!((St.files, St.skipped), (4, 3));
		let (D, Aside) = (Folder("copied"), Out.join("aside"));
		unpack(&Tar, &Aside);
		let Items = [("p", "p 2"), ("top", "top"), ("fine", "fine")].map(|(From, To)| {
			fs::rename(Aside.join(From), D.join(To)).unwrap();
			D.join(To)
		});
		assert_eq!(super::recheck_links(&D, &Items), 2);
		Check(&D, "p 2");
		let _ = fs::remove_dir_all(&Out);

	}

	#[cfg(target_os = "macos")]
	fn marked(Dir: &Path) -> std::collections::BTreeSet<String> {

		let O = std::process::Command::new("/usr/bin/xattr").args(["-r", "-s", "-p", "com.apple.quarantine"]).arg(Dir).output().unwrap();
		let All = String::from_utf8(O.stdout).unwrap();
		let Here = format!("{}/", Dir.display());
		All.lines().filter_map(|L| L.strip_suffix(&format!(": {MARK}"))?.strip_prefix(&Here)).map(str::to_string).collect()

	}

	#[cfg(target_os = "macos")]
	const MARK: &str = "0081;00000000;Safari;";

	#[cfg(target_os = "macos")]
	fn mark(P: &Path) {
		assert!(std::process::Command::new("/usr/bin/xattr").args(["-w", "com.apple.quarantine", MARK]).arg(P).status().unwrap().success());
	}

	#[cfg(target_os = "macos")]
	#[test]
	fn what_comes_out_of_a_marked_archive_is_marked() {

		let Out = tmp("marked");
		let umask = umask(&Out);
		let Big = "b".repeat(parwrite::SMALL as usize + 1);
		let Members = [
			("app/", 0o040000u32 | 0o755, ""),
			("app/run", 0o100000u32 | 0o755, "#!/bin/sh\n"),
			("app/made/on/the/way.txt", 0o100000u32 | 0o644, "w"),
			("app/big.bin", 0o100000u32 | 0o755, Big.as_str()),
			("app/mine.txt", 0o100000u32 | 0o644, "theirs"),
			("app/link", 0o120000u32 | 0o777, "run"),
		];
		let mut All = archives(&Out, &Members);
		let Gz = Out.join("one.txt.gz");
		let mut E = flate2::write::GzEncoder::new(File::create(&Gz).unwrap(), flate2::Compression::default());
		E.write_all(b"one").unwrap();
		E.finish().unwrap();
		All.push(Gz);
		for Arch in All {
			let One = Arch.extension().unwrap() == "gz";
			let Want: Vec<&str> = if One {
				vec!["one.txt"]
			} else {
				vec!["app/big.bin", "app/link", "app/made", "app/made/on", "app/made/on/the", "app/made/on/the/way.txt", "app/mine (2).txt", "app/run"]
			};
			for IsMarked in [false, true] {
				let Dest = beside(&Arch, if IsMarked { "marked" } else { "plain" });
				fs::create_dir_all(Dest.join("app")).unwrap();
				fs::write(Dest.join("app/mine.txt"), b"mine").unwrap();
				if IsMarked {
					mark(&Arch);
				}
				unpack(&Arch, &Dest);
				let Want = if IsMarked { Want.clone() } else { Vec::new() };
				assert_eq!(marked(&Dest), Want.into_iter().map(str::to_string).collect(), "{}, marked: {IsMarked}", Arch.display());
				if !One {
					assert_eq!(mode(&Dest.join("app/run")) & 0o111, 0o111 & !umask, "{}", Arch.display());
				}
			}
			let New = beside(&Arch, "new/Some.app");
			unpack(&Arch, &New);
			assert!(marked(New.parent().unwrap()).contains("Some.app"), "{}", Arch.display());
		}
		let _ = fs::remove_dir_all(&Out);

	}

	#[cfg(target_os = "macos")]
	#[test]
	fn a_program_that_cannot_be_marked_cannot_run() {

		let Out = tmp("unmarkable");
		let Big = "b".repeat(parwrite::SMALL as usize + 1);
		for Arch in archives(&Out, &[("run", 0o100000u32 | 0o755, "#!/bin/sh\n"), ("big", 0o100000u32 | 0o755, Big.as_str()), ("a.txt", 0o100000u32 | 0o644, "a")]) {
			for IsMarked in [false, true] {
				if IsMarked {
					mark(&Arch);
				}
				let Dest = beside(&Arch, if IsMarked { "marked" } else { "plain" });
				fs::create_dir(&Dest).unwrap();
				let Deny = "everyone deny writeextattr,file_inherit,directory_inherit";
				assert!(std::process::Command::new("/bin/chmod").args(["+a", Deny]).arg(&Dest).status().unwrap().success());
				unpack(&Arch, &Dest);
				assert!(marked(&Dest).is_empty(), "{}", Arch.display());
				assert_eq!(fs::read(Dest.join("a.txt")).unwrap(), b"a", "{}", Arch.display());
				for Name in ["run", "big"] {
					assert_eq!(mode(&Dest.join(Name)) & 0o111 != 0, !IsMarked, "{}: {Name}, marked: {IsMarked}", Arch.display());
				}
			}
		}
		let _ = fs::remove_dir_all(&Out);

	}

	#[cfg(target_os = "macos")]
	#[test]
	fn a_marked_archive_stays_marked_when_it_is_changed() {

		let Out = tmp("edited");
		for Arch in archives(&Out, &[("run", 0o100000u32 | 0o755, "#!/bin/sh\n"), ("a.txt", 0o100000u32 | 0o644, "a")]).into_iter().filter(|A| crate::is_editable(A)) {
			mark(&Arch);
			crate::rename(&Arch, "a.txt", "b.txt", &Options::default(), &mut |_| {}, &|| false).unwrap();
			let Dest = beside(&Arch, "out");
			unpack(&Arch, &Dest);
			assert_eq!(marked(&Dest), ["b.txt", "run"].map(str::to_string).into(), "{}", Arch.display());
		}
		let _ = fs::remove_dir_all(&Out);

	}
}
