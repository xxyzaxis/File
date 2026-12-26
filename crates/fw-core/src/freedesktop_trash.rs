use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashItem {
	pub name: String,
	pub original_path: PathBuf,
	pub deletion_date: String,
	pub deleted_ms: i64,
	pub size: u64,
	pub trashed_path: PathBuf,
	pub is_dir: bool,
}

impl TrashItem {
	pub fn original_location(&self) -> String {
		self.original_path.parent().map(|P| P.to_string_lossy().into_owned()).unwrap_or_default()
	}
}

pub fn escape_path(path: &Path) -> String {

	let mut Out = String::new();
	for &B in path.as_os_str().as_encoded_bytes() {
		match B {
			b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => Out.push(B as char),
			_ => Out.push_str(&format!("%{B:02X}")),
		}
	}
	Out

}

pub fn unescape_path(Escaped: &str) -> PathBuf {

	let Bytes = Escaped.as_bytes();
	let mut Out: Vec<u8> = Vec::with_capacity(Bytes.len());
	let mut I = 0;
	while I < Bytes.len() {
		if Bytes[I] == b'%' && I + 2 < Bytes.len() {
			if let (Some(Hi), Some(Lo)) = (hex_val(Bytes[I + 1]), hex_val(Bytes[I + 2])) {
				Out.push((Hi << 4) | Lo);
				I += 3;
				continue;
			}
		}
		Out.push(Bytes[I]);
		I += 1;
	}
	let path: PathBuf;
	#[cfg(unix)]
	{
		use std::os::unix::ffi::OsStrExt;
		path = PathBuf::from(std::ffi::OsStr::from_bytes(&Out));
	}
	#[cfg(not(unix))]
	{
		path = PathBuf::from(String::from_utf8_lossy(&Out).into_owned());
	}
	path

}

fn hex_val(B: u8) -> Option<u8> {
	match B {
		b'0'..=b'9' => Some(B - b'0'),
		b'a'..=b'f' => Some(B - b'a' + 10),
		b'A'..=b'F' => Some(B - b'A' + 10),
		_ => None,
	}
}

pub fn format_trashinfo(Original: &Path, DeletionDate: &str) -> String {
	format!("[Trash Info]\nPath={}\nDeletionDate={DeletionDate}\n", escape_path(Original))
}

pub fn parse_trashinfo(Text: &str) -> Option<(PathBuf, String)> {

	let mut Lines = Text.lines();
	if Lines.next()?.trim() != "[Trash Info]" {
		return None;
	}
	let mut path: Option<PathBuf> = None;
	let mut Date = String::new();
	for Line in Lines {
		let Line = Line.trim();
		if let Some(P) = Line.strip_prefix("Path=") {
			let P = unescape_path(P.trim());
			if !P.as_os_str().is_empty() {
				path = Some(P);
			}
		} else if let Some(D) = Line.strip_prefix("DeletionDate=") {
			Date = D.trim().to_string();
		}
	}
	Some((path?, Date))

}

pub fn deletion_date_now() -> String {
	chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn parse_deletion_date(Text: &str) -> Option<chrono::NaiveDateTime> {
	chrono::NaiveDateTime::parse_from_str(Text, "%Y-%m-%dT%H:%M:%S").ok()
}

pub fn deletion_date_to_unix_ms(Text: &str) -> i64 {

	use chrono::TimeZone;
	parse_deletion_date(Text)
		.and_then(|D| chrono::Local.from_local_datetime(&D).single())
		.map(|D| D.timestamp_millis())
		.unwrap_or(0)

}

pub fn unique_name(Name: &str, Exists: &dyn Fn(&str) -> bool) -> String {

	let mut N = 0u32;
	loop {
		let Candidate = numbered_name(std::ffi::OsStr::new(Name), N).to_string_lossy().into_owned();
		if !Exists(&Candidate) {
			return Candidate;
		}
		N += 1;
	}

}

fn numbered_name(Name: &std::ffi::OsStr, N: u32) -> std::ffi::OsString {

	if N == 0 {
		return Name.to_os_string();
	}
	let path = Path::new(Name);
	let mut Out = path.file_stem().map(|S| S.to_os_string()).unwrap_or_default();
	Out.push(format!(" {N}"));
	if let Some(Ext) = path.extension() {
		Out.push(".");
		Out.push(Ext);
	}
	Out

}

pub fn home_trash_dir_from(XdgDataHome: Option<&str>, Home: Option<&str>) -> Option<PathBuf> {

	if let Some(Xdg) = XdgDataHome {
		if !Xdg.is_empty() && Xdg.starts_with('/') {
			return Some(PathBuf::from(Xdg).join("Trash"));
		}
	}
	Home.filter(|H| !H.is_empty()).map(|H| PathBuf::from(H).join(".local/share/Trash"))

}

#[cfg(target_os = "linux")]
pub fn home_trash_dir() -> Option<PathBuf> {
	home_trash_dir_from(std::env::var("XDG_DATA_HOME").ok().as_deref(), std::env::var("HOME").ok().as_deref())
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub struct Trash {
	root: PathBuf,
}

#[cfg(target_os = "linux")]
impl Trash {
	pub fn new(Root: PathBuf) -> Self {
		Trash { root: Root }
	}

	pub fn from_env() -> Option<Self> {
		home_trash_dir().map(Trash::new)
	}

	pub fn root(&self) -> &Path {
		&self.root
	}

	pub fn files_dir(&self) -> PathBuf {
		self.root.join("files")
	}

	pub fn info_dir(&self) -> PathBuf {
		self.root.join("info")
	}

	pub fn ensure_dirs(&self) -> std::io::Result<()> {

		std::fs::create_dir_all(self.files_dir())?;
		std::fs::create_dir_all(self.info_dir())

	}

	pub fn trash(&self, Paths: &[PathBuf]) -> Vec<(PathBuf, std::io::Result<PathBuf>)> {

		let mut Out = Vec::with_capacity(Paths.len());
		for path in Paths {
			Out.push((path.clone(), self.trash_one(path)));
		}
		Out

	}

	fn trash_one(&self, path: &Path) -> std::io::Result<PathBuf> {

		let Original = absolute(path);
		if Original == self.root || Original.starts_with(self.files_dir()) || Original.starts_with(self.info_dir()) {
			return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "path is inside the trash already"));
		}
		self.ensure_dirs()?;
		let Name = path.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no file name"))?.to_os_string();
		let Files = self.files_dir();
		let Info = self.info_dir();
		let Text = format_trashinfo(&Original, &deletion_date_now());
		let mut N = 0u32;
		let (Unique, InfoPath) = loop {
			let Candidate = numbered_name(&Name, N);
			N += 1;
			if std::fs::symlink_metadata(Files.join(&Candidate)).is_ok() {
				continue;
			}
			let mut Record = Candidate.clone();
			Record.push(".trashinfo");
			let InfoPath = Info.join(Record);
			match std::fs::OpenOptions::new().write(true).create_new(true).open(&InfoPath) {
				Ok(mut File) => {
					use std::io::Write;
					if let Err(E) = File.write_all(Text.as_bytes()) {
						drop(File);
						let _ = std::fs::remove_file(&InfoPath);
						return Err(E);
					}
					break (Candidate, InfoPath);
				}
				Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => continue,
				Err(E) => return Err(E),
			}
		};
		let Dest = Files.join(&Unique);
		if let Err(E) = move_path(path, &Dest) {
			let _ = std::fs::remove_file(&InfoPath);
			return Err(E);
		}
		Ok(Dest)

	}

	pub fn list(&self) -> std::io::Result<Vec<TrashItem>> {

		let mut Items = Vec::new();
		let InfoDir = self.info_dir();
		let Entries = match std::fs::read_dir(&InfoDir) {
			Ok(E) => E,
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => return Ok(Items),
			Err(E) => return Err(E),
		};
		for Entry in Entries.flatten() {
			let path = Entry.path();
			if path.extension().is_none_or(|E| E != "trashinfo") {
				continue;
			}
			let Some((Original, Date)) = std::fs::read_to_string(&path).ok().and_then(|T| parse_trashinfo(&T)) else {
				continue;
			};
			let Some(RawName) = path.file_stem().map(|S| S.to_os_string()) else {
				continue;
			};
			let Name = RawName.to_string_lossy().into_owned();
			let Trashed = self.files_dir().join(&RawName);
			let Ok(Meta) = std::fs::symlink_metadata(&Trashed) else {
				continue;
			};
			Items.push(TrashItem {
				name: Name,
				original_path: Original,
				deletion_date: Date.clone(),
				deleted_ms: deletion_date_to_unix_ms(&Date),
				size: dir_size(&Trashed, &Meta),
				trashed_path: Trashed,
				is_dir: Meta.is_dir(),
			});
		}
		Items.sort_by(|A, B| B.deleted_ms.cmp(&A.deleted_ms).then(A.name.cmp(&B.name)));
		Ok(Items)

	}

	pub fn restore(&self, Items: &[TrashItem]) -> Vec<(TrashItem, std::io::Result<PathBuf>)> {

		let mut Out = Vec::with_capacity(Items.len());
		for Item in Items {
			Out.push((Item.clone(), self.restore_one(Item)));
		}
		Out

	}

	fn restore_one(&self, Item: &TrashItem) -> std::io::Result<PathBuf> {

		if !Item.trashed_path.exists() && std::fs::symlink_metadata(&Item.trashed_path).is_err() {
			return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "trashed file is gone"));
		}
		if Item.original_path.exists() || std::fs::symlink_metadata(&Item.original_path).is_ok() {
			return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a file is already at the original path"));
		}
		if let Some(Parent) = Item.original_path.parent() {
			if !Parent.as_os_str().is_empty() {
				std::fs::create_dir_all(Parent)?;
			}
		}
		move_path(&Item.trashed_path, &Item.original_path)?;
		let _ = std::fs::remove_file(self.record_path(Item));
		Ok(Item.original_path.clone())

	}

	fn record_path(&self, Item: &TrashItem) -> PathBuf {

		let mut Record = Item.trashed_path.file_name().map(|N| N.to_os_string()).unwrap_or_else(|| std::ffi::OsString::from(&Item.name));
		Record.push(".trashinfo");
		self.info_dir().join(Record)

	}

	pub fn empty(&self) -> std::io::Result<()> {

		let Payloads = match read_names(&self.files_dir()) {
			Ok(Names) => Names,
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => Vec::new(),
			Err(E) => return Err(E),
		};
		let Records = match read_names(&self.info_dir()) {
			Ok(Names) => Names,
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => Vec::new(),
			Err(E) => return Err(E),
		};
		let mut FirstErr: Option<std::io::Error> = None;
		let mut Note = |r: std::io::Result<()>| {
			if let Err(E) = r {
				if E.kind() != std::io::ErrorKind::NotFound && FirstErr.is_none() {
					FirstErr = Some(E);
				}
			}
		};
		let mut Kept: Vec<std::ffi::OsString> = Vec::new();
		for Name in &Payloads {
			let path = self.files_dir().join(Name);
			let IsDir = std::fs::symlink_metadata(&path).map(|M| M.is_dir()).unwrap_or(false);
			let Gone = if IsDir { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
			match Gone {
				Ok(()) => {
					let mut Record = Name.clone();
					Record.push(".trashinfo");
					Note(std::fs::remove_file(self.info_dir().join(Record)));
				}
				Err(E) if E.kind() == std::io::ErrorKind::NotFound => {}
				Err(E) => {
					Kept.push(Name.clone());
					Note(Err(E));
				}
			}
		}
		for Record in &Records {
			let Stem = Record.as_encoded_bytes().strip_suffix(b".trashinfo");
			if let Some(Stem) = Stem {
				if Kept.iter().any(|Name| Name.as_encoded_bytes() == Stem) {
					continue;
				}
			}
			Note(std::fs::remove_file(self.info_dir().join(Record)));
		}
		match FirstErr {
			Some(E) => Err(E),
			None => Ok(()),
		}

	}

	pub fn delete(&self, Items: &[TrashItem]) -> std::io::Result<()> {

		let mut FirstErr: Option<std::io::Error> = None;
		for Item in Items {
			let Gone = if Item.trashed_path.is_dir() {
				std::fs::remove_dir_all(&Item.trashed_path)
			} else {
				std::fs::remove_file(&Item.trashed_path)
			};
			match Gone {
				Ok(()) => {
					if let Err(E) = std::fs::remove_file(self.record_path(Item)) {
						if FirstErr.is_none() {
							FirstErr = Some(E);
						}
					}
				}
				Err(E) => {
					if FirstErr.is_none() {
						FirstErr = Some(E);
					}
				}
			}
		}
		match FirstErr {
			Some(E) => Err(E),
			None => Ok(()),
		}

	}
}

#[cfg(target_os = "linux")]
fn read_names(Dir: &Path) -> std::io::Result<Vec<std::ffi::OsString>> {

	let mut Names = Vec::new();
	for Entry in std::fs::read_dir(Dir)? {
		Names.push(Entry?.file_name());
	}
	Ok(Names)

}

#[cfg(target_os = "linux")]
fn absolute(path: &Path) -> PathBuf {
	if path.is_absolute() {
		path.to_path_buf()
	} else {
		std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(path)
	}
}

#[cfg(target_os = "linux")]
fn move_path(From: &Path, To: &Path) -> std::io::Result<()> {
	match std::fs::rename(From, To) {
		Ok(()) => Ok(()),
		Err(E) if E.kind() == std::io::ErrorKind::CrossesDevices => {
			if let Err(E) = copy_tree(From, To) {
				let IsDir = std::fs::symlink_metadata(To).map(|M| M.is_dir()).unwrap_or(false);
				if IsDir {
					let _ = std::fs::remove_dir_all(To);
				} else {
					let _ = std::fs::remove_file(To);
				}
				return Err(E);
			}
			let IsDir = std::fs::symlink_metadata(From).map(|M| M.is_dir()).unwrap_or(false);
			if IsDir { std::fs::remove_dir_all(From) } else { std::fs::remove_file(From) }
		}
		Err(E) => Err(E),
	}
}

#[cfg(target_os = "linux")]
fn copy_tree(From: &Path, To: &Path) -> std::io::Result<()> {

	let Meta = std::fs::symlink_metadata(From)?;
	if Meta.file_type().is_symlink() {
		std::os::unix::fs::symlink(std::fs::read_link(From)?, To)
	} else if Meta.is_dir() {
		std::fs::create_dir_all(To)?;
		for Entry in std::fs::read_dir(From)? {
			let Entry = Entry?;
			copy_tree(&Entry.path(), &To.join(Entry.file_name()))?;
		}
		Ok(())
	} else if Meta.is_file() {
		std::fs::copy(From, To).map(|_| ())
	} else {
		Err(std::io::Error::new(
			std::io::ErrorKind::Unsupported,
			format!("{} is not a regular file, so it cannot be copied to another device", From.display()),
		))
	}

}

#[cfg(target_os = "linux")]
fn dir_size(path: &Path, Meta: &std::fs::Metadata) -> u64 {

	if !Meta.is_dir() {
		return Meta.len();
	}
	let mut Total = 0u64;
	let mut Stack = vec![path.to_path_buf()];
	while let Some(Dir) = Stack.pop() {
		let Ok(Entries) = std::fs::read_dir(&Dir) else {
			continue;
		};
		for Entry in Entries.flatten() {
			let Ok(M) = Entry.metadata() else {
				continue;
			};
			if M.is_dir() {
				Stack.push(Entry.path());
			} else {
				Total = Total.saturating_add(M.len());
			}
		}
	}
	Total

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::path::PathBuf;

	#[test]
	fn a_path_with_spaces_and_non_ascii_round_trips_through_the_trashinfo() {

		let Original = PathBuf::from("/home/sijan/My Photos/çiçek & çay.txt");
		let Date = "2026-12-11T00:53:36";
		let Text = format_trashinfo(&Original, Date);
		assert_eq!(Text, "[Trash Info]\nPath=/home/sijan/My%20Photos/%C3%A7i%C3%A7ek%20%26%20%C3%A7ay.txt\nDeletionDate=2026-12-11T00:53:36\n");
		assert_eq!(parse_trashinfo(&Text), Some((Original, Date.to_string())));

	}

	#[test]
	fn a_percent_in_a_name_is_not_mistaken_for_an_escape() {

		let Original = PathBuf::from("/home/sijan/100% sure.txt");
		let Text = format_trashinfo(&Original, "2026-12-11T00:00:00");
		assert!(Text.contains("100%25%20sure.txt"));
		assert_eq!(parse_trashinfo(&Text).map(|(p, _)| p), Some(Original));
		assert_eq!(unescape_path("/home/100% sure"), PathBuf::from("/home/100% sure"));
		assert_eq!(unescape_path("/home/100%zz"), PathBuf::from("/home/100%zz"));

	}

	#[cfg(unix)]
	#[test]
	fn a_name_that_is_not_utf8_round_trips_through_the_trashinfo() {

		use std::os::unix::ffi::OsStrExt;
		let Original = PathBuf::from(std::ffi::OsStr::from_bytes(b"/home/sijan/bad-\xff-name.txt"));
		let Text = format_trashinfo(&Original, "2026-12-11T00:00:00");
		assert!(Text.contains("bad-%FF-name.txt"), "{Text}");
		assert_eq!(parse_trashinfo(&Text).map(|(p, _)| p), Some(Original));
		assert_eq!(unescape_path("/home/%FF.txt").as_os_str().as_bytes(), b"/home/\xff.txt");

	}

	#[test]
	fn a_trashinfo_file_that_is_not_one_is_not_parsed() {

		assert_eq!(parse_trashinfo(""), None);
		assert_eq!(parse_trashinfo("[Trash Info]\nDeletionDate=2026-12-11T00:00:00\n"), None);
		assert_eq!(parse_trashinfo("[Something Else]\nPath=/home/x\n"), None);
		assert_eq!(
			parse_trashinfo("[Trash Info]\nPath=/home/x/file.txt\n"),
			Some((PathBuf::from("/home/x/file.txt"), String::new()))
		);
		assert_eq!(
			parse_trashinfo("[Trash Info]\r\nDeletionDate=2026-12-11T00:00:00\r\nPath=/home/x/file.txt\r\n"),
			Some((PathBuf::from("/home/x/file.txt"), "2026-12-11T00:00:00".to_string()))
		);

	}

	#[test]
	fn a_taken_name_gets_a_number_before_its_extension() {

		let Taken = ["report.txt", "report 1.txt"];
		let Exists = |N: &str| Taken.contains(&N);
		assert_eq!(unique_name("report.txt", &Exists), "report 2.txt");
		assert_eq!(unique_name("fresh.txt", &Exists), "fresh.txt");
		assert_eq!(unique_name("notes", &|N: &str| N == "notes"), "notes 1");
		assert_eq!(unique_name(".bashrc", &|N: &str| N == ".bashrc"), ".bashrc 1");
		assert_eq!(unique_name("archive.tar.gz", &|N: &str| N == "archive.tar.gz"), "archive.tar 1.gz");

	}

	#[test]
	fn a_deletion_date_reads_back_as_unix_milliseconds() {

		assert!(deletion_date_to_unix_ms("2026-12-11T00:53:36") > 0);
		assert_eq!(deletion_date_to_unix_ms("not a date"), 0);
		assert_eq!(deletion_date_to_unix_ms(""), 0);
		let Now = deletion_date_now();
		assert_eq!(Now.len(), 19);
		assert!(parse_deletion_date(&Now).is_some());

	}
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
	use super::*;
	use std::fs;
	use std::path::PathBuf;

	fn test_trash(Name: &str) -> (Trash, PathBuf) {

		let Root = std::env::temp_dir().join(format!("fw-freedesktop-trash-{Name}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&Root);
		fs::create_dir_all(&Root).unwrap();
		(Trash::new(Root.join("Trash")), Root)

	}

	fn write_file(path: &Path, Text: &str) {

		fs::create_dir_all(path.parent().unwrap()).unwrap();
		fs::write(path, Text).unwrap();

	}

	fn running_as_root() -> bool {
		fs::read_to_string("/proc/self/status")
			.ok()
			.and_then(|S| {
				S.lines()
					.find(|L| L.starts_with("Uid:"))
					.and_then(|L| L.split_whitespace().nth(2))
					.and_then(|N| N.parse::<u32>().ok())
			})
			== Some(0)
	}

	#[test]
	fn trash_list_restore_and_empty_work_on_a_real_directory() {

		let (Trash, Root) = test_trash("roundtrip");
		let File = Root.join("notes.txt");
		write_file(&File, "hello");
		let Dir = Root.join("photos");
		write_file(&Dir.join("a.jpg"), "fake-jpeg");

		let Done = Trash.trash(&[File.clone(), Dir.clone()]);
		assert_eq!(Done.len(), 2);
		assert!(Done[0].1.is_ok(), "{}", Done[0].1.as_ref().unwrap_err());
		assert!(Done[1].1.is_ok());
		assert!(!File.exists() && !Dir.exists());
		assert!(Trash.files_dir().join("notes.txt").exists());
		assert!(Trash.files_dir().join("photos").join("a.jpg").exists());
		assert!(Trash.info_dir().join("notes.txt.trashinfo").exists());

		let Items = Trash.list().unwrap();
		assert_eq!(Items.len(), 2);
		let Notes = Items.iter().find(|I| I.name == "notes.txt").unwrap();
		assert_eq!(Notes.original_path, absolute(&File));
		assert_eq!(Notes.size, 5);
		assert!(!Notes.is_dir);
		assert!(Notes.deleted_ms > 0);
		let Photos = Items.iter().find(|I| I.name == "photos").unwrap();
		assert!(Photos.is_dir && Photos.size == 9);

		let Back = Trash.restore(&Items);
		assert!(Back.iter().all(|(_, r)| r.is_ok()));
		assert!(File.exists() && Dir.join("a.jpg").exists());
		assert!(Trash.list().unwrap().is_empty());

		assert!(Trash.empty().is_ok());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_second_file_with_the_same_name_gets_a_numbered_name() {

		let (Trash, Root) = test_trash("collision");
		let A = Root.join("a");
		let B = Root.join("b");
		fs::create_dir_all(&A).unwrap();
		fs::create_dir_all(&B).unwrap();
		write_file(&A.join("report.txt"), "one");
		write_file(&B.join("report.txt"), "two");
		let Done = Trash.trash(&[A.join("report.txt"), B.join("report.txt")]);
		assert!(Done.iter().all(|(_, r)| r.is_ok()));
		assert!(Trash.files_dir().join("report.txt").exists());
		assert!(Trash.files_dir().join("report 1.txt").exists());
		assert_eq!(fs::read_to_string(Trash.files_dir().join("report 1.txt")).unwrap(), "two");
		let Items = Trash.list().unwrap();
		assert_eq!(Items.len(), 2);
		let Second = Items.iter().find(|I| I.name == "report 1.txt").unwrap();
		assert_eq!(Second.original_path, absolute(&B.join("report.txt")));
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn restoring_over_an_existing_file_is_refused_and_the_item_stays_trashed() {

		let (Trash, Root) = test_trash("restore-conflict");
		let File = Root.join("keep.txt");
		write_file(&File, "original");
		assert!(Trash.trash(&[File.clone()])[0].1.is_ok());
		write_file(&File, "a newer file with the same name");
		let Items = Trash.list().unwrap();
		let Back = Trash.restore(&Items);
		assert_eq!(Back.len(), 1);
		assert!(Back[0].1.is_err());
		assert_eq!(Back[0].1.as_ref().unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
		assert_eq!(fs::read_to_string(&File).unwrap(), "a newer file with the same name");
		assert!(Trash.files_dir().join("keep.txt").exists());
		assert!(Trash.info_dir().join("keep.txt.trashinfo").exists());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_missing_or_corrupt_trashinfo_hides_only_that_item() {

		let (Trash, Root) = test_trash("corrupt");
		Trash.ensure_dirs().unwrap();
		write_file(&Trash.files_dir().join("good.txt"), "good");
		fs::write(Trash.info_dir().join("good.txt.trashinfo"), format_trashinfo(&Root.join("good.txt"), "2026-12-11T00:00:00")).unwrap();
		write_file(&Trash.files_dir().join("orphan.txt"), "orphan");
		fs::write(Trash.info_dir().join("broken.txt.trashinfo"), "this is not a trashinfo file").unwrap();
		write_file(&Trash.files_dir().join("broken.txt"), "broken");
		let Items = Trash.list().unwrap();
		assert_eq!(Items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), vec!["good.txt"]);
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn empty_removes_everything_and_delete_removes_one_item() {

		let (Trash, Root) = test_trash("empty");
		let File = Root.join("one.txt");
		let Other = Root.join("two.txt");
		write_file(&File, "1");
		write_file(&Other, "2");
		assert!(Trash.trash(&[File, Other])[0].1.is_ok());
		let Items = Trash.list().unwrap();
		assert_eq!(Items.len(), 2);
		Trash.delete(&Items[..1]).unwrap();
		assert_eq!(Trash.list().unwrap().len(), 1);
		assert!(Trash.empty().is_ok());
		assert!(Trash.list().unwrap().is_empty());
		assert!(Trash.files_dir().read_dir().unwrap().next().is_none());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_delete_that_fails_is_reported_and_the_item_stays_listed() {

		use std::os::unix::fs::PermissionsExt;
		if running_as_root() {
			return;
		}
		let (Trash, Root) = test_trash("delete-fails");
		let File = Root.join("stuck.txt");
		write_file(&File, "stuck");
		assert!(Trash.trash(&[File])[0].1.is_ok());
		let Items = Trash.list().unwrap();
		assert_eq!(Items.len(), 1);
		fs::set_permissions(Trash.files_dir(), fs::Permissions::from_mode(0o555)).unwrap();
		let Done = Trash.delete(&Items);
		fs::set_permissions(Trash.files_dir(), fs::Permissions::from_mode(0o755)).unwrap();
		assert!(Done.is_err());
		assert!(Trash.files_dir().join("stuck.txt").exists());
		assert!(Trash.info_dir().join("stuck.txt.trashinfo").exists());
		assert_eq!(Trash.list().unwrap().len(), 1);
		Trash.delete(&Items).unwrap();
		assert!(Trash.list().unwrap().is_empty());
		let _ = fs::remove_dir_all(&Root);

	}

#[test]
	fn an_empty_that_fails_is_reported_and_the_item_stays_listed() {

		use std::os::unix::fs::PermissionsExt;
		if running_as_root() {
			return;
		}
		let (Trash, Root) = test_trash("empty-fails");
		let File = Root.join("stuck.txt");
		write_file(&File, "stuck");
		assert!(Trash.trash(&[File])[0].1.is_ok());
		assert_eq!(Trash.list().unwrap().len(), 1);
		fs::set_permissions(Trash.files_dir(), fs::Permissions::from_mode(0o555)).unwrap();
		let Done = Trash.empty();
		fs::set_permissions(Trash.files_dir(), fs::Permissions::from_mode(0o755)).unwrap();
		assert!(Done.is_err());
		assert!(Trash.files_dir().join("stuck.txt").exists());
		assert!(Trash.info_dir().join("stuck.txt.trashinfo").exists());
		assert_eq!(Trash.list().unwrap().len(), 1);
		Trash.empty().unwrap();
		assert!(Trash.list().unwrap().is_empty());
		assert!(Trash.files_dir().read_dir().unwrap().next().is_none());
		assert!(Trash.info_dir().read_dir().unwrap().next().is_none());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn empty_reports_an_unreadable_files_directory_and_keeps_the_records() {

		let (Trash, Root) = test_trash("empty-unreadable");
		Trash.ensure_dirs().unwrap();
		fs::write(
			Trash.info_dir().join("stuck.txt.trashinfo"),
			format_trashinfo(&Root.join("stuck.txt"), "2026-12-11T00:00:00"),
		)
		.unwrap();
		fs::remove_dir(Trash.files_dir()).unwrap();
		fs::write(Trash.files_dir(), "not a directory").unwrap();
		assert!(Trash.empty().is_err());
		assert!(Trash.info_dir().join("stuck.txt.trashinfo").exists());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn empty_sweeps_orphans_on_both_sides() {

		let (Trash, Root) = test_trash("empty-orphans");
		Trash.ensure_dirs().unwrap();
		write_file(&Trash.files_dir().join("orphan.txt"), "orphan");
		fs::write(
			Trash.info_dir().join("gone.txt.trashinfo"),
			format_trashinfo(&Root.join("gone.txt"), "2026-12-11T00:00:00"),
		)
		.unwrap();
		let File = Root.join("listed.txt");
		write_file(&File, "listed");
		assert!(Trash.trash(&[File])[0].1.is_ok());
		Trash.empty().unwrap();
		assert!(Trash.files_dir().read_dir().unwrap().next().is_none());
		assert!(Trash.info_dir().read_dir().unwrap().next().is_none());
		assert!(Trash.list().unwrap().is_empty());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn copying_across_devices_keeps_a_symlink_a_symlink() {

		let (Trash, Root) = test_trash("symlink-copy");
		let _ = Trash;
		let Target = Root.join("target.txt");
		write_file(&Target, "the real file");
		let Link = Root.join("link.txt");
		std::os::unix::fs::symlink(&Target, &Link).unwrap();
		let Copied = Root.join("copied-link.txt");
		copy_tree(&Link, &Copied).unwrap();
		assert!(fs::symlink_metadata(&Copied).unwrap().file_type().is_symlink());
		assert_eq!(fs::read_link(&Copied).unwrap(), Target);

		let Dangling = Root.join("dangling.txt");
		std::os::unix::fs::symlink(Root.join("gone.txt"), &Dangling).unwrap();
		let Dir = Root.join("folder");
		fs::create_dir_all(&Dir).unwrap();
		std::os::unix::fs::symlink(&Target, Dir.join("inside.txt")).unwrap();
		let CopiedDir = Root.join("folder-copy");
		copy_tree(&Dir, &CopiedDir).unwrap();
		assert!(fs::symlink_metadata(CopiedDir.join("inside.txt")).unwrap().file_type().is_symlink());
		let CopiedDangling = Root.join("dangling-copy.txt");
		copy_tree(&Dangling, &CopiedDangling).unwrap();
		assert!(fs::symlink_metadata(&CopiedDangling).unwrap().file_type().is_symlink());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn copying_across_devices_refuses_a_special_file_instead_of_hanging() {

		let (Trash, Root) = test_trash("special-copy");
		let _ = Trash;
		let Fifo = Root.join("pipe");
		let Made = std::process::Command::new("mkfifo").arg(&Fifo).status().map(|S| S.success()).unwrap_or(false);
		assert!(Made, "mkfifo is needed for this test");
		let Failure = copy_tree(&Fifo, &Root.join("pipe-copy")).unwrap_err();
		assert_eq!(Failure.kind(), std::io::ErrorKind::Unsupported);
		assert!(!Root.join("pipe-copy").exists());

		let Dir = Root.join("folder");
		fs::create_dir_all(&Dir).unwrap();
		write_file(&Dir.join("real.txt"), "real");
		let Made = std::process::Command::new("mkfifo").arg(Dir.join("inside-pipe")).status().map(|S| S.success()).unwrap_or(false);
		assert!(Made, "mkfifo is needed for this test");
		let Failure = copy_tree(&Dir, &Root.join("folder-copy")).unwrap_err();
		assert_eq!(Failure.kind(), std::io::ErrorKind::Unsupported);

		let Socket = Root.join("sock");
		let _listener = std::os::unix::net::UnixListener::bind(&Socket).unwrap();
		let Failure = copy_tree(&Socket, &Root.join("sock-copy")).unwrap_err();
		assert_eq!(Failure.kind(), std::io::ErrorKind::Unsupported);
		let Failure = copy_tree(Path::new("/dev/null"), &Root.join("null-copy")).unwrap_err();
		assert_eq!(Failure.kind(), std::io::ErrorKind::Unsupported);
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_reserved_trashinfo_name_is_never_overwritten() {

		let (Trash, Root) = test_trash("reserved-name");
		Trash.ensure_dirs().unwrap();
		let Stale = Trash.info_dir().join("report.txt.trashinfo");
		fs::write(&Stale, "someone else's record").unwrap();
		let File = Root.join("report.txt");
		write_file(&File, "mine");
		let Done = Trash.trash(&[File]);
		assert!(Done[0].1.is_ok(), "{}", Done[0].1.as_ref().unwrap_err());
		assert_eq!(fs::read_to_string(&Stale).unwrap(), "someone else's record");
		assert!(Trash.files_dir().join("report 1.txt").exists());
		assert!(Trash.info_dir().join("report 1.txt.trashinfo").exists());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_file_whose_name_is_not_utf8_trashes_and_restores_with_its_own_name() {

		use std::os::unix::ffi::OsStrExt;
		let (Trash, Root) = test_trash("non-utf8");
		let Name = std::ffi::OsStr::from_bytes(b"bad-\xff-name.txt");
		let A = Root.join("a");
		let B = Root.join("b");
		fs::create_dir_all(&A).unwrap();
		fs::create_dir_all(&B).unwrap();
		write_file(&A.join(Name), "one");
		write_file(&B.join(Name), "two");
		let Done = Trash.trash(&[A.join(Name), B.join(Name)]);
		assert!(Done.iter().all(|(_, r)| r.is_ok()), "{Done:?}");
		assert!(Trash.files_dir().join(Name).exists());
		let Numbered = std::ffi::OsStr::from_bytes(b"bad-\xff-name 1.txt");
		assert_eq!(fs::read_to_string(Trash.files_dir().join(Numbered)).unwrap(), "two");
		let mut Record = Name.to_os_string();
		Record.push(".trashinfo");
		assert!(Trash.info_dir().join(Record).exists());

		let Items = Trash.list().unwrap();
		assert_eq!(Items.len(), 2);
		assert!(Items.iter().any(|i| i.original_path == absolute(&A.join(Name))));
		assert!(Items.iter().any(|i| i.original_path == absolute(&B.join(Name))));
		let Back = Trash.restore(&Items);
		assert!(Back.iter().all(|(_, r)| r.is_ok()), "{Back:?}");
		assert_eq!(fs::read_to_string(A.join(Name)).unwrap(), "one");
		assert_eq!(fs::read_to_string(B.join(Name)).unwrap(), "two");
		assert!(Trash.list().unwrap().is_empty());
		assert!(Trash.info_dir().read_dir().unwrap().next().is_none());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn the_home_trash_comes_from_xdg_data_home_or_home() {

		assert_eq!(
			home_trash_dir_from(Some("/home/sijan/.local/share"), Some("/home/sijan")),
			Some(PathBuf::from("/home/sijan/.local/share/Trash"))
		);
		assert_eq!(
			home_trash_dir_from(Some("relative/path"), Some("/home/sijan")),
			Some(PathBuf::from("/home/sijan/.local/share/Trash"))
		);
		assert_eq!(home_trash_dir_from(None, Some("/home/sijan")), Some(PathBuf::from("/home/sijan/.local/share/Trash")));
		assert_eq!(home_trash_dir_from(None, None), None);
		assert_eq!(home_trash_dir_from(Some(""), Some("")), None);

	}
}
