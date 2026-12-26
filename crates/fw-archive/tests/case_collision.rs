use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use fw_archive::{
	CaseConflict, CollisionChoice, ExtractStats, Options, Place, Taken, extract,
	extract_asking_planned,
};

fn tmp(Tag: &str) -> PathBuf {

	let D = std::env::temp_dir().join(format!("fw-case-collision-{Tag}-{}", std::process::id()));
	let _ = fs::remove_dir_all(&D);
	fs::create_dir_all(&D).unwrap();
	D

}

fn tree(Root: &Path) -> Vec<(String, Option<Vec<u8>>)> {

	fn walk(Root: &Path, Dir: &Path, Out: &mut Vec<(String, Option<Vec<u8>>)>) {
		if let Ok(Read) = fs::read_dir(Dir) {
			for E in Read.flatten() {
				let P = E.path();
				let Rel = P
					.strip_prefix(Root)
					.unwrap()
					.to_string_lossy()
					.replace('\\', "/");
				if P.is_dir() {
					Out.push((format!("{Rel}/"), None));
					walk(Root, &P, Out);
				} else {
					Out.push((Rel, Some(fs::read(&P).unwrap())));
				}
			}
		}
	}
	let mut Out = Vec::new();
	walk(Root, Root, &mut Out);
	Out.sort_by(|A, B| A.0.cmp(&B.0));
	Out

}

fn files(Root: &Path) -> Vec<(String, Vec<u8>)> {
	tree(Root)
		.into_iter()
		.filter_map(|(P, B)| B.map(|B| (P, B)))
		.collect()
}

fn write_zip(path: &Path, Entries: &[(&str, &[u8])]) {

	let mut Zw = zip::ZipWriter::new(File::create(path).unwrap());
	let O = zip::write::SimpleFileOptions::default();
	for (Name, Data) in Entries {
		if Name.ends_with('/') {
			Zw.add_directory(*Name, O).unwrap();
		} else {
			Zw.start_file(*Name, O).unwrap();
			Zw.write_all(Data).unwrap();
		}
	}
	Zw.finish().unwrap();

}

fn planned(
	Zip: &Path,
	Dest: &Path,
	Choice: Option<CollisionChoice>,
) -> (
	anyhow::Result<(ExtractStats, PathBuf)>,
	Vec<CaseConflict>,
	usize,
) {

	let mut Seen = Vec::new();
	let mut Asked = 0usize;
	let mut Resolve = |Found: &[CaseConflict]| -> Option<CollisionChoice> {
		Asked += 1;
		Seen = Found.to_vec();
		Choice
	};
	let mut Ask = |Found: &[fw_archive::Clash]| Some(vec![Taken::KeepBoth; Found.len()]);
	let Res = extract_asking_planned(
		Zip,
		Dest,
		Place::Folder,
		&Options::default(),
		&mut Ask,
		&mut Resolve,
		&mut |_| {},
		&|| false,
	);
	(Res, Seen, Asked)

}

const FOLDS_CASE: bool = cfg!(windows);

fn assert_kept_both(Got: &[(String, Vec<u8>)], Renamed: u64) {

	assert_eq!(Got.len(), 2, "{Got:?}");
	let mut Contents: Vec<&[u8]> = Got.iter().map(|(_, B)| B.as_slice()).collect();
	Contents.sort();
	assert_eq!(
		Contents,
		[&b"FIRST"[..], &b"SECOND"[..]],
		"no entry is lost: {Got:?}"
	);
	let Names: Vec<&str> = Got.iter().map(|(P, _)| P.as_str()).collect();
	if FOLDS_CASE {
		assert_eq!(Renamed, 1, "one of the two keeps the bare name: {Names:?}");
		let Bare: Vec<&str> = Names
			.iter()
			.copied()
			.filter(|P| !P.contains(" (2)"))
			.collect();
		let Numbered: Vec<&str> = Names
			.iter()
			.copied()
			.filter(|P| P.contains(" (2)"))
			.collect();
		assert_eq!(Bare.len(), 1, "{Names:?}");
		assert!(
			matches!(Bare[0], "icons/appimage.ico" | "icons/Appimage.ico"),
			"{Names:?}"
		);
		assert_eq!(Numbered.len(), 1, "{Names:?}");
		assert!(
			matches!(
				Numbered[0],
				"icons/appimage (2).ico" | "icons/Appimage (2).ico"
			),
			"{Names:?}"
		);
	} else {
		assert_eq!(
			Renamed, 0,
			"no clash on a case-sensitive destination: {Names:?}"
		);
		let mut Names = Names;
		Names.sort();
		assert_eq!(
			Names,
			["icons/Appimage.ico", "icons/appimage.ico"],
			"{Got:?}"
		);
	}

}

#[test]
fn plain_extraction_still_keeps_both_entries_the_old_way() {

	let Base = tmp("plain");
	let Zip = Base.join("case.zip");
	write_zip(
		&Zip,
		&[
			("icons/appimage.ico", b"FIRST"),
			("icons/Appimage.ico", b"SECOND"),
		],
	);
	let Out = Base.join("out");
	let St = extract(&Zip, &Out, &mut |_| {}, &|| false).unwrap();
	assert_eq!((St.files, St.skipped), (2, 0));
	assert_eq!(St.renamed, u64::from(FOLDS_CASE));
	let Got = files(&Out);
	assert_eq!(Got.len(), 2, "{Got:?}");
	let mut Contents: Vec<Vec<u8>> = Got.into_iter().map(|(_, B)| B).collect();
	Contents.sort();
	assert_eq!(
		Contents,
		[b"FIRST".to_vec(), b"SECOND".to_vec()],
		"no entry is lost"
	);
	let _ = fs::remove_dir_all(&Base);

}

#[test]
fn case_only_zip_entries_are_asked_about_before_anything_is_written() {
	for (Choice, Want, Bytes) in [
		(
			CollisionChoice::KeepFirst,
			vec![("icons/appimage.ico".to_string(), b"FIRST".to_vec())],
			5,
		),
		(
			CollisionChoice::KeepLast,
			vec![("icons/Appimage.ico".to_string(), b"SECOND".to_vec())],
			6,
		),
	] {
		let Base = tmp("case-choice");
		let Zip = Base.join("case.zip");
		write_zip(
			&Zip,
			&[
				("icons/appimage.ico", b"FIRST"),
				("icons/Appimage.ico", b"SECOND"),
			],
		);
		let Out = Base.join("out");
		let (Res, Seen, Asked) = planned(&Zip, &Out, Some(Choice));
		let (St, Result) = Res.unwrap();
		assert_eq!(Result, Out);
		if FOLDS_CASE {
			assert_eq!(Asked, 1, "asked once for the whole archive");
			assert_eq!(Seen.len(), 1);
			assert_eq!(Seen[0].entries.len(), 2);
			assert!(
				Seen[0]
					.entries
					.iter()
					.any(|e| e.path == "icons/appimage.ico")
			);
			assert!(
				Seen[0]
					.entries
					.iter()
					.any(|e| e.path == "icons/Appimage.ico")
			);
			assert_eq!(files(&Out), Want, "{Choice:?}");
			assert_eq!(
				(St.files, St.bytes, St.renamed),
				(1, Bytes, 0),
				"{Choice:?}"
			);
		} else {
			assert_eq!(
				(Asked, Seen.len(), St.files, St.bytes, St.renamed),
				(0, 0, 2, 11, 0),
				"{Choice:?}"
			);
			let Got = files(&Out);
			let mut Names: Vec<&str> = Got.iter().map(|(P, _)| P.as_str()).collect();
			Names.sort();
			assert_eq!(
				Names,
				["icons/Appimage.ico", "icons/appimage.ico"],
				"{Choice:?}"
			);
			let mut Contents: Vec<Vec<u8>> = Got.into_iter().map(|(_, B)| B).collect();
			Contents.sort();
			assert_eq!(
				Contents,
				[b"FIRST".to_vec(), b"SECOND".to_vec()],
				"{Choice:?}"
			);
		}
		let _ = fs::remove_dir_all(&Base);
	}
}

#[test]
fn keep_both_asks_and_keeps_both_entries() {
	for Round in 0..5 {
		let Base = tmp(&format!("both-{Round}"));
		let Zip = Base.join("case.zip");
		write_zip(
			&Zip,
			&[
				("icons/appimage.ico", b"FIRST"),
				("icons/Appimage.ico", b"SECOND"),
			],
		);
		let Out = Base.join("out");
		let (Res, Seen, Asked) = planned(&Zip, &Out, Some(CollisionChoice::KeepBoth));
		let (St, _) = Res.unwrap();
		assert_eq!(
			(St.files, St.renamed),
			if FOLDS_CASE { (2, 1) } else { (2, 0) },
			"round {Round}"
		);
		assert_eq!(
			(Asked, Seen.len()),
			if FOLDS_CASE { (1, 1) } else { (0, 0) },
			"round {Round}"
		);
		if FOLDS_CASE {
			assert_eq!(Seen[0].entries.len(), 2, "round {Round}");
		}
		assert_kept_both(&files(&Out), St.renamed);
		let _ = fs::remove_dir_all(&Base);
	}
}

#[test]
fn cancelling_the_name_question_writes_nothing() {

	let Base = tmp("cancel");
	let Zip = Base.join("case.zip");
	write_zip(
		&Zip,
		&[
			("icons/appimage.ico", b"FIRST"),
			("icons/Appimage.ico", b"SECOND"),
		],
	);
	let Out = Base.join("out");
	let (Res, Seen, Asked) = planned(&Zip, &Out, None);
	if FOLDS_CASE {
		let Failure = Res.unwrap_err();
		assert!(
			Failure.downcast_ref::<fw_archive::Cancelled>().is_some(),
			"{Failure:#}"
		);
		assert_eq!(Asked, 1);
		assert_eq!(Seen.len(), 1);
		assert!(!Out.exists() || tree(&Out).is_empty(), "{:?}", tree(&Out));
	} else {
		let (St, _) = Res.unwrap();
		assert_eq!((Asked, Seen.len(), St.files, St.renamed), (0, 0, 2, 0));
		assert_kept_both(&files(&Out), St.renamed);
	}
	let _ = fs::remove_dir_all(&Base);

}

#[test]
fn file_against_folder_in_an_archive_keeps_both_or_the_chosen_side() {
	for (Choice, Want) in [
		(
			CollisionChoice::KeepBoth,
			if FOLDS_CASE {
				vec![
					("icons/Appimage (2).ico".to_string(), b"FILE".to_vec()),
					("icons/appimage.ico/x.txt".to_string(), b"CHILD".to_vec()),
				]
			} else {
				vec![]
			},
		),
		(
			CollisionChoice::KeepFirst,
			vec![("icons/Appimage.ico".to_string(), b"FILE".to_vec())],
		),
		(
			CollisionChoice::KeepLast,
			vec![("icons/appimage.ico/x.txt".to_string(), b"CHILD".to_vec())],
		),
	] {
		let Base = tmp("file-folder");
		let Zip = Base.join("case.zip");
		write_zip(
			&Zip,
			&[
				("icons/Appimage.ico", b"FILE"),
				("icons/appimage.ico/", b""),
				("icons/appimage.ico/x.txt", b"CHILD"),
			],
		);
		let Out = Base.join("out");
		let (Res, Seen, Asked) = planned(&Zip, &Out, Some(Choice));
		let (St, _) = Res.unwrap();
		if FOLDS_CASE {
			assert_eq!(Asked, 1);
			assert_eq!(Seen.len(), 1, "{Seen:?}");
			assert_eq!(files(&Out), Want, "{Choice:?}");
			if Choice == CollisionChoice::KeepBoth {
				assert_eq!((St.files, St.renamed), (2, 1), "the file yields the bare name to the folder");
				assert!(Out.join("icons/appimage.ico").is_dir());
			} else {
				assert_eq!(St.files, 1, "{Choice:?}");
			}
		} else {
			assert_eq!(
				(Asked, Seen.len(), St.files, St.renamed),
				(0, 0, 2, 0),
				"{Choice:?}"
			);
			assert_eq!(
				files(&Out),
				vec![
					("icons/Appimage.ico".to_string(), b"FILE".to_vec()),
					("icons/appimage.ico/x.txt".to_string(), b"CHILD".to_vec()),
				],
				"{Choice:?}"
			);
		}
		let _ = fs::remove_dir_all(&Base);
	}
}

#[test]
fn keep_both_renames_the_file_when_a_file_and_folder_have_the_same_name() {

	let Base = tmp("exact-file-folder");
	let Zip = Base.join("case.zip");
	write_zip(
		&Zip,
		&[
			("icons/appimage.ico", b"FILE"),
			("icons/appimage.ico/", b""),
			("icons/appimage.ico/x.txt", b"CHILD"),
		],
	);
	let Out = Base.join("out");
	let (Res, Seen, Asked) = planned(&Zip, &Out, Some(CollisionChoice::KeepBoth));
	let (St, _) = Res.unwrap();
	assert_eq!((Asked, Seen.len()), (1, 1), "{Seen:?}");
	assert_eq!(
		files(&Out),
		vec![
			("icons/appimage (2).ico".to_string(), b"FILE".to_vec()),
			("icons/appimage.ico/x.txt".to_string(), b"CHILD".to_vec()),
		]
	);
	assert_eq!((St.files, St.renamed), (2, 1));
	assert!(Out.join("icons/appimage.ico").is_dir());
	let _ = fs::remove_dir_all(&Base);

}

#[test]
fn implicit_folder_from_a_child_is_compared_with_a_file() {
	for (Entries, Choice, Want) in [
		(
			vec![("foo", &b"OUTER"[..]), ("foo/bar.txt", &b"INNER"[..])],
			CollisionChoice::KeepFirst,
			vec![("foo".to_string(), b"OUTER".to_vec())],
		),
		(
			vec![("foo/bar.txt", &b"INNER"[..]), ("foo", &b"OUTER"[..])],
			CollisionChoice::KeepFirst,
			vec![("foo/bar.txt".to_string(), b"INNER".to_vec())],
		),
		(
			vec![("foo", &b"OUTER"[..]), ("foo/bar.txt", &b"INNER"[..])],
			CollisionChoice::KeepLast,
			vec![("foo/bar.txt".to_string(), b"INNER".to_vec())],
		),
	] {
		let Base = tmp("implicit-folder");
		let Zip = Base.join("case.zip");
		write_zip(&Zip, &Entries);
		let Out = Base.join("out");
		let (Res, Seen, Asked) = planned(&Zip, &Out, Some(Choice));
		Res.unwrap();
		assert_eq!(Asked, 1, "{Entries:?} {Choice:?}");
		assert!(Seen.iter().any(|c| c.name == "foo"), "{Seen:?}");
		assert_eq!(files(&Out), Want, "{Entries:?} {Choice:?}");
		let _ = fs::remove_dir_all(&Base);
	}
}

#[test]
fn unique_archive_does_not_ask_and_extracts_everything() {

	let Base = tmp("unique");
	let Zip = Base.join("unique.zip");
	write_zip(
		&Zip,
		&[("a.txt", b"A"), ("sub/B.txt", b"B"), ("Sub/c.txt", b"C")],
	);
	let Out = Base.join("out");
	let (Res, Seen, Asked) = planned(&Zip, &Out, Some(CollisionChoice::KeepLast));
	let (St, _) = Res.unwrap();
	assert_eq!((Asked, Seen.len(), St.files, St.renamed), (0, 0, 3, 0));
	let Got = files(&Out);
	assert_eq!(Got.len(), 3, "{Got:?}");
	let _ = fs::remove_dir_all(&Base);

}

#[test]
fn link_entries_are_extracted_when_supported_and_counted_when_skipped() {

	let Base = tmp("links");
	let Zip = Base.join("links.zip");
	{
		let mut Zw = zip::ZipWriter::new(File::create(&Zip).unwrap());
		let O = zip::write::SimpleFileOptions::default();
		Zw.add_symlink("link", "target.txt", O).unwrap();
		Zw.start_file("target.txt", O).unwrap();
		Zw.write_all(b"DATA").unwrap();
		Zw.finish().unwrap();
	}
	let Listed = fw_archive::list(&Zip).unwrap();
	let Link = Listed
		.iter()
		.find(|E| E.path == "link")
		.expect("link listed");
	assert!(
		Link.is_link,
		"the listing identifies the link entry: {Listed:?}"
	);

	let Out = Base.join("out");
	let (Res, Seen, Asked) = planned(&Zip, &Out, Some(CollisionChoice::KeepFirst));
	let (St, _) = Res.unwrap();
	assert_eq!((Asked, Seen.len()), (0, 0));
	if cfg!(windows) {
		assert_eq!((St.files, St.skipped), (1, 1));
		assert_eq!(files(&Out), [("target.txt".to_string(), b"DATA".to_vec())]);
		assert!(!Out.join("link").exists(), "a link is not written as a regular file");
	} else {
		assert_eq!((St.files, St.skipped), (2, 0));
		assert_eq!(fs::read_link(Out.join("link")).unwrap(), std::path::Path::new("target.txt"));
		assert_eq!(fs::read(Out.join("link")).unwrap(), b"DATA");
		assert_eq!(fs::symlink_metadata(Out.join("link")).unwrap().file_type().is_symlink(), true);
	}
	let _ = fs::remove_dir_all(&Base);

}
