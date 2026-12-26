use std::path::{Path, PathBuf};

use crate::{ftp, sftp};

fn is_sftp(Url: &str) -> bool {
	sftp::is_sftp(Path::new(Url))
}

pub fn delete(Url: &str, IsDir: bool) -> std::io::Result<()> {
	if is_sftp(Url) { sftp::delete(Url, IsDir) } else { ftp::delete(Url, IsDir) }
}

pub fn rename(Url: &str, NewName: &str) -> std::io::Result<()> {
	if is_sftp(Url) { sftp::rename(Url, NewName) } else { ftp::rename(Url, NewName) }
}

pub fn list(Url: &str) -> std::io::Result<Vec<fw_core::Entry>> {
	if is_sftp(Url) { sftp::list(Url) } else { ftp::list(Url) }
}

pub fn make_dir(DirUrl: &str, Name: &str) -> std::io::Result<()> {
	if is_sftp(DirUrl) { sftp::make_dir(DirUrl, Name) } else { ftp::make_dir(DirUrl, Name) }
}

pub fn new_file(DirUrl: &str, Name: &str) -> std::io::Result<()> {

	if is_sftp(DirUrl) {
		return sftp::new_file(DirUrl, Name);
	}
	if fw_core::rename::validate(Name).is_err() {
		return Err(std::io::ErrorKind::InvalidInput.into());
	}
	let Tmp = std::env::temp_dir().join(format!("foldwick-new-{}", std::process::id()));
	std::fs::create_dir_all(&Tmp)?;
	let File = Tmp.join(Name);
	std::fs::write(&File, b"")?;
	let R = ftp::upload(&File, DirUrl);
	let _ = std::fs::remove_file(&File);
	R

}

pub fn download(Url: &str, Dest: &Path) -> std::io::Result<()> {
	if is_sftp(Url) { sftp::download(Url, Dest) } else { ftp::download(Url, Dest) }
}

pub fn download_into(Url: &str, IsDir: bool, DestDir: &Path) -> std::io::Result<PathBuf> {
	if is_sftp(Url) { sftp::download_into(Url, IsDir, DestDir) } else { ftp::download_into(Url, IsDir, DestDir) }
}

pub fn download_checked(Url: &str, IsDir: bool, DestDir: &Path, Stop: &dyn Fn() -> bool) -> std::io::Result<sftp::Fetched> {
	if is_sftp(Url) {
		sftp::download_checked(Url, IsDir, DestDir, Stop)
	} else {
		ftp::download_into(Url, IsDir, DestDir).map(|path| sftp::Fetched { path, left_out: Vec::new() })
	}
}

pub fn upload(Local: &Path, DirUrl: &str) -> std::io::Result<()> {
	if is_sftp(DirUrl) { sftp::upload(Local, DirUrl) } else { ftp::upload(Local, DirUrl) }
}

pub fn upload_tree(Local: &Path, DirUrl: &str) -> std::io::Result<()> {
	if is_sftp(DirUrl) { sftp::upload_tree(Local, DirUrl) } else { ftp::upload_tree(Local, DirUrl) }
}

pub fn upload_tree_as(Local: &Path, DirUrl: &str, Name: &str) -> std::io::Result<()> {
	if is_sftp(DirUrl) { sftp::upload_tree_as(Local, DirUrl, Name) } else { ftp::upload_tree_as(Local, DirUrl, Name) }
}

pub fn same_name(DirUrl: &str, a: &str, B: &str) -> bool {
	if is_sftp(DirUrl) { a == B } else { a.to_lowercase() == B.to_lowercase() }
}

pub fn kept_name(Name: &str, IsDir: bool, Taken: &dyn Fn(&str) -> bool) -> String {

	let (Stem, Ext) = match Name.rfind('.') {
		Some(I) if I > 0 && !IsDir => (&Name[..I], &Name[I..]),
		_ => (Name, ""),
	};
	(2..).map(|N| format!("{Stem} ({N}){Ext}")).find(|C| !Taken(C)).expect("a free name")

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_kept_copy_is_numbered_before_its_extension() {

		let none = |_: &str| false;
		assert_eq!(kept_name("a.txt", false, &none), "a (2).txt");
		assert_eq!(kept_name("archive.tar.gz", false, &none), "archive.tar (2).gz");
		assert_eq!(kept_name("v1.2", true, &none), "v1.2 (2)", "a folder keeps its dot");
		assert_eq!(kept_name(".bashrc", false, &none), ".bashrc (2)");
		let Taken = |N: &str| N == "a (2).txt" || N == "a (3).txt";
		assert_eq!(kept_name("a.txt", false, &Taken), "a (4).txt");

	}

	#[test]
	fn sftp_names_differ_by_case_and_ftp_names_do_not() {

		assert!(!same_name("sftp://me@h/d", "a.txt", "A.txt"));
		assert!(same_name("sftp://me@h/d", "a.txt", "a.txt"));
		assert!(same_name("ftp://h/d", "a.txt", "A.TXT"));

	}
}
