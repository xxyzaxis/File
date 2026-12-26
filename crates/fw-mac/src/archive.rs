use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fw_core::entry::{Entry, EntryKind, attrs};

use crate::{Folder, SortColumn};

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ArchiveError {
	#[error("password needed")]
	PasswordNeeded,
	#[error("{message}")]
	Failed { message: String },
}

impl ArchiveError {
	fn from_anyhow(e: anyhow::Error) -> Self {
		if e.downcast_ref::<fw_archive::PasswordError>().is_some() {
			ArchiveError::PasswordNeeded
		} else {
			ArchiveError::Failed { message: format!("{e:#}") }
		}
	}
}

#[uniffi::export(with_foreign)]
pub trait LeftOutListener: Send + Sync {
	fn links_left_out(&self, place: String, count: u64);
}

static LEFT_OUT: std::sync::RwLock<Option<Arc<dyn LeftOutListener>>> = std::sync::RwLock::new(None);

#[uniffi::export]
pub fn set_left_out_listener(listener: Arc<dyn LeftOutListener>) {
	*LEFT_OUT.write().unwrap() = Some(listener);
}

fn left_out(place: &Path, count: u64) {
	let listener = LEFT_OUT.read().unwrap().clone();
	if let Some(l) = listener.filter(|_| count > 0) {
		l.links_left_out(place.file_name().unwrap_or_default().to_string_lossy().into_owned(), count);
	}
}

#[uniffi::export]
pub fn is_archive(path: String) -> bool {
	fw_archive::is_supported(Path::new(&path))
}

#[derive(uniffi::Object)]
pub struct Archive {
	path: PathBuf,
	password: Option<String>,
	tree: BTreeMap<String, Vec<Entry>>,
}

fn norm(p: &str) -> String {
	p.replace('\\', "/").trim_matches('/').to_string()
}

#[uniffi::export]
impl Archive {
	#[uniffi::constructor]
	pub fn open(path: String, password: Option<String>) -> Result<Arc<Self>, ArchiveError> {
		let p = PathBuf::from(&path);
		let opts = fw_archive::Options { password: password.clone(), only: Vec::new(), max_bytes: None, taken: Default::default() };
		let entries = fw_archive::list_with(&p, &opts).map_err(ArchiveError::from_anyhow)?;
		let mut tree: BTreeMap<String, BTreeMap<String, Entry>> = BTreeMap::new();
		tree.entry(String::new()).or_default();
		for e in &entries {
			let full = norm(&e.path);
			if full.is_empty() {
				continue;
			}
			let parts: Vec<&str> = full.split('/').filter(|s| !s.is_empty() && *s != "." && *s != "..").collect();
			for depth in 0..parts.len() {
				let parent = parts[..depth].join("/");
				let name = parts[depth];
				let last = depth + 1 == parts.len();
				let children = tree.entry(parent).or_default();
				if last && !e.is_dir {
					let mut entry = Entry::new(name, EntryKind::File, e.size, e.modified_ms, 0, 0);
					if name.starts_with('.') {
						entry.attrs |= attrs::HIDDEN;
					}
					children.insert(name.to_string(), entry);
				} else {
					let ms = if last { e.modified_ms } else { 0 };
					let dir = children
						.entry(name.to_string())
						.or_insert_with(|| Entry::new(name, EntryKind::Dir, 0, ms, 0, attrs::DIRECTORY));
					if last && ms != 0 {
						dir.modified_ms = ms;
					}
					tree.entry(parts[..=depth].join("/")).or_default();
				}
			}
		}
		let tree = tree.into_iter().map(|(k, v)| (k, v.into_values().collect())).collect();
		Ok(Arc::new(Archive { path: p, password, tree }))
	}

	pub fn has_folder(&self, inner: String) -> bool {
		self.tree.contains_key(&norm(&inner))
	}

	pub fn folder(&self, inner: String, column: SortColumn, ascending: bool, folders_first: bool, show_hidden: bool) -> Option<Arc<Folder>> {
		let inner = norm(&inner);
		let entries = self.tree.get(&inner)?.clone();
		let path = if inner.is_empty() { self.path.clone() } else { self.path.join(&inner) };
		let folder = Folder::from_entries(path, entries);
		folder.arrange(column, ascending, folders_first, show_hidden, String::new(), None, true);
		Some(Arc::new(folder))
	}

	pub fn extract(&self, inner_paths: Vec<String>, dest: String) -> Result<u64, ArchiveError> {
		self.extract_max(inner_paths, dest, None)
	}

	pub fn extract_for_preview(&self, inner_paths: Vec<String>, dest: String) -> Result<u64, ArchiveError> {
		self.extract_max(inner_paths, dest, Some((1 << 30) + (64 << 20)))
	}

	pub fn extract_all(&self, dest: String) -> Result<u64, ArchiveError> {
		self.extract(Vec::new(), dest)
	}

	pub fn needs_password(&self) -> bool {
		self.password.is_none() && fw_archive::needs_password(&self.path).unwrap_or(false)
	}

	pub fn is_editable(&self) -> bool {
		fw_archive::is_editable(&self.path)
	}

	pub fn add(&self, sources: Vec<String>, inner_dir: String) -> Result<u64, ArchiveError> {
		let sources: Vec<PathBuf> = sources.into_iter().map(PathBuf::from).collect();
		let stats = fw_archive::add(&self.path, &sources, &norm(&inner_dir), &self.options(), &mut |_| {}, &|| false)
			.map_err(ArchiveError::from_anyhow)?;
		Ok(stats.added_files)
	}

	pub fn delete(&self, inner_paths: Vec<String>) -> Result<u64, ArchiveError> {
		let stats = fw_archive::delete(&self.path, &inner_paths, &self.options(), &mut |_| {}, &|| false)
			.map_err(ArchiveError::from_anyhow)?;
		Ok(stats.removed)
	}

	pub fn rename(&self, from: String, to_name: String) -> Result<(), ArchiveError> {
		fw_archive::rename(&self.path, &from, &to_name, &self.options(), &mut |_| {}, &|| false)
			.map(|_| ())
			.map_err(ArchiveError::from_anyhow)
	}
}

impl Archive {
	fn extract_max(&self, inner_paths: Vec<String>, dest: String, max_bytes: Option<u64>) -> Result<u64, ArchiveError> {
		let only = inner_paths.iter().map(|p| norm(p)).collect();
		let opts = fw_archive::Options { password: self.password.clone(), only, max_bytes, taken: Default::default() };
		let stats = fw_archive::extract_with(&self.path, Path::new(&dest), &opts, &mut |_| {}, &|| false)
			.map_err(ArchiveError::from_anyhow)?;
		if !opts.only.is_empty() && stats.files + stats.dirs == 0 {
			return Err(ArchiveError::Failed { message: fw_archive::tr::tr("Öğe bulunamadı").into() });
		}
		if max_bytes.is_none() {
			left_out(&self.path, stats.skipped);
		}
		Ok(stats.files)
	}

	fn options(&self) -> fw_archive::Options {
		fw_archive::Options { password: self.password.clone(), only: Vec::new(), max_bytes: None, taken: Default::default() }
	}
}

#[uniffi::export]
pub fn smart_extract_target(archive: String, into: String) -> Vec<String> {
	let a = Path::new(&archive);
	let entries = fw_archive::list(a).unwrap_or_default();
	let (dest, shown) = fw_archive::smart_dest(a, Path::new(&into), &entries);
	vec![dest.display().to_string(), shown.display().to_string()]
}

#[uniffi::export]
pub fn recheck_links(dest: String, items: Vec<String>) -> u64 {
	let items: Vec<PathBuf> = items.into_iter().map(PathBuf::from).collect();
	let gone = fw_archive::recheck_links(Path::new(&dest), &items);
	left_out(Path::new(&dest), gone);
	gone
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Write;

	#[test]
	fn links_that_are_left_out_are_told_but_not_for_a_preview() {
		struct Told(std::sync::Mutex<Vec<(String, u64)>>);
		impl LeftOutListener for Told {
			fn links_left_out(&self, place: String, count: u64) {
				self.0.lock().unwrap().push((place, count));
			}
		}
		let d = std::env::temp_dir().join(format!("fw-mac-left-out-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(d.join("there")).unwrap();
		let path = d.join("left-out.zip");
		let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
		let o = zip::write::SimpleFileOptions::default();
		z.start_file("p/a.txt", o).unwrap();
		z.write_all(b"a").unwrap();
		for (name, to) in [("p/in", "a.txt"), ("p/out", "/etc/hosts"), ("p/up", "../../x"), ("p/via", "../own/x")] {
			z.add_symlink(name, to, o).unwrap();
		}
		z.finish().unwrap();
		let told = Arc::new(Told(Default::default()));
		set_left_out_listener(told.clone());
		let take = || -> Vec<(String, u64)> {
			told.0.lock().unwrap().extract_if(.., |t| ["left-out.zip", "there"].contains(&t.0.as_str())).collect()
		};
		let a = Archive::open(path.display().to_string(), None).unwrap();
		let to = |name: &str| d.join(name).display().to_string();
		a.extract_all(to("all")).unwrap();
		assert_eq!(take(), [("left-out.zip".to_string(), 2)]);
		a.extract(vec!["p/a.txt".into()], to("one")).unwrap();
		a.extract_for_preview(vec!["p".into()], to("preview")).unwrap();
		assert_eq!(take(), []);
		std::os::unix::fs::symlink("/etc", d.join("there/own")).unwrap();
		std::fs::rename(d.join("all/p"), d.join("there/p")).unwrap();
		assert_eq!(recheck_links(to("there"), vec![to("there/p")]), 1);
		assert_eq!(take(), [("there".to_string(), 1)]);
		assert_eq!(recheck_links(to("there"), vec![to("there/p")]), 0);
		assert_eq!(take(), []);
		let _ = std::fs::remove_dir_all(&d);
	}

	#[test]
	fn files_are_added_renamed_and_deleted_inside_a_zip() {
		let d = std::env::temp_dir().join(format!("fw-mac-zip-edit-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(&d).unwrap();
		let zip_path = d.join("e.zip");
		{
			let mut z = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
			z.start_file("keep.txt", zip::write::SimpleFileOptions::default()).unwrap();
			z.write_all(b"keep").unwrap();
			z.finish().unwrap();
		}
		let new = d.join("new.txt");
		std::fs::write(&new, b"new").unwrap();
		let names = |a: &Archive, dir: &str| -> Vec<String> {
			let f = a.folder(dir.into(), SortColumn::Name, true, true, false).unwrap();
			(0..f.count()).map(|r| f.item(r).unwrap().name).collect()
		};
		let a = Archive::open(zip_path.display().to_string(), None).unwrap();
		assert!(a.is_editable());
		assert_eq!(a.add(vec![new.display().to_string()], "docs".into()).unwrap(), 1);
		let a = Archive::open(zip_path.display().to_string(), None).unwrap();
		assert_eq!(names(&a, "docs"), ["new.txt"]);
		a.rename("docs/new.txt".into(), "renamed.txt".into()).unwrap();
		let a = Archive::open(zip_path.display().to_string(), None).unwrap();
		assert_eq!(names(&a, "docs"), ["renamed.txt"]);
		assert!(a.delete(vec!["keep.txt".into()]).unwrap() >= 1);
		let a = Archive::open(zip_path.display().to_string(), None).unwrap();
		assert_eq!(names(&a, ""), ["docs"]);
		let _ = std::fs::remove_dir_all(&d);
	}

	#[test]
	fn an_app_out_of_a_downloaded_zip_is_marked_like_the_zip() {
		use std::os::unix::fs::PermissionsExt;
		let d = std::env::temp_dir().join(format!("fw-mac-zip-marked-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		let run = |tool: &str, args: &[&str]| {
			let o = std::process::Command::new(tool).args(args).current_dir(&d).output().unwrap();
			(o.status.success(), String::from_utf8(o.stdout).unwrap().trim_end().to_string())
		};
		std::fs::create_dir_all(d.join("Some.app/Contents/MacOS")).unwrap();
		std::fs::copy("/usr/bin/true", d.join("Some.app/Contents/MacOS/Some")).unwrap();
		assert!(run("/usr/bin/zip", &["-qry", "dl.zip", "Some.app"]).0);
		let mark = "0081;00000000;Safari;";
		assert!(run("/usr/bin/xattr", &["-w", "com.apple.quarantine", mark, "dl.zip"]).0);
		let a = Archive::open(d.join("dl.zip").display().to_string(), None).unwrap();
		let app = || vec!["Some.app".to_string()];
		for (to, r) in [
			("all", a.extract_all(d.join("all").display().to_string())),
			("selected", a.extract(app(), d.join("selected").display().to_string())),
			("preview", a.extract_for_preview(app(), d.join("preview").display().to_string())),
		] {
			assert_eq!(r.unwrap(), 1, "{to}");
			for part in ["Some.app", "Some.app/Contents", "Some.app/Contents/MacOS", "Some.app/Contents/MacOS/Some"] {
				let at = format!("{to}/{part}");
				assert_eq!(run("/usr/bin/xattr", &["-p", "com.apple.quarantine", &at]).1, mark, "{at}");
			}
			let mode = std::fs::metadata(d.join(to).join("Some.app/Contents/MacOS/Some")).unwrap().permissions().mode();
			assert_eq!(mode & 0o100, 0o100, "{to}");
		}
		std::fs::remove_dir_all(&d).unwrap();
	}

	#[test]
	fn a_selection_that_writes_nothing_is_an_error() {
		let d = std::env::temp_dir().join(format!("fw-mac-zip-nothing-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(&d).unwrap();
		let zip_path = d.join("e.zip");
		let mut z = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
		z.add_directory("empty", zip::write::SimpleFileOptions::default()).unwrap();
		z.finish().unwrap();
		let a = Archive::open(zip_path.display().to_string(), None).unwrap();
		let out = d.join("out").display().to_string();
		assert!(matches!(a.extract(vec!["gone.txt".into()], out.clone()), Err(ArchiveError::Failed { .. })));
		assert_eq!(a.extract(vec!["empty".into()], out).unwrap(), 0);
		std::fs::remove_dir_all(&d).unwrap();
	}

	#[test]
	fn a_zip_is_browsed_like_folders() {
		let d = std::env::temp_dir().join(format!("fw-mac-zip-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(&d).unwrap();
		let zip_path = d.join("t.zip");
		{
			let f = std::fs::File::create(&zip_path).unwrap();
			let mut z = zip::ZipWriter::new(f);
			let o = zip::write::SimpleFileOptions::default();
			z.start_file("top.txt", o).unwrap();
			z.write_all(b"hello").unwrap();
			z.start_file("photos/2024/a.jpg", o).unwrap();
			z.write_all(b"12345678").unwrap();
			z.finish().unwrap();
		}
		let a = Archive::open(zip_path.display().to_string(), None).unwrap();
		let top = a.folder(String::new(), SortColumn::Name, true, true, false).unwrap();
		let names: Vec<String> = (0..top.count()).map(|r| top.item(r).unwrap().name).collect();
		assert_eq!(names, ["photos", "top.txt"]);
		assert!(a.has_folder("photos/2024".into()));
		let inner = a.folder("photos/2024".into(), SortColumn::Name, true, true, false).unwrap();
		assert_eq!(inner.item(0).unwrap().size, 8);
		assert!(inner.child_path(0).unwrap().ends_with("t.zip/photos/2024/a.jpg"));
		let out = d.join("out");
		assert_eq!(a.extract(vec!["photos/2024/a.jpg".into()], out.display().to_string()).unwrap(), 1);
		assert_eq!(std::fs::read(out.join("photos/2024/a.jpg")).unwrap(), b"12345678");
		assert!(!out.join("top.txt").exists());
		let packed = d.join("again.7z");
		compress(vec![out.join("photos").display().to_string()], packed.display().to_string(), ArchiveFormat::SevenZ).unwrap();
		let again = Archive::open(packed.display().to_string(), None).unwrap();
		assert!(again.has_folder("photos/2024".into()));
		std::fs::remove_dir_all(&d).unwrap();
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ArchiveFormat {
	Zip,
	SevenZ,
	Rar,
	TarZst,
	TarGz,
	Tar,
}

impl ArchiveFormat {
	fn core(self) -> Option<fw_archive::Format> {
		match self {
			ArchiveFormat::Zip => Some(fw_archive::Format::Zip),
			ArchiveFormat::SevenZ => Some(fw_archive::Format::SevenZ),
			ArchiveFormat::TarZst => Some(fw_archive::Format::TarZst),
			ArchiveFormat::TarGz => Some(fw_archive::Format::TarGz),
			ArchiveFormat::Tar => Some(fw_archive::Format::Tar),
			ArchiveFormat::Rar => None,
		}
	}
}

#[uniffi::export]
pub fn archive_extension(format: ArchiveFormat) -> String {
	format.core().map_or("rar", |f| f.extension()).to_string()
}

#[uniffi::export]
pub fn archive_encrypts(format: ArchiveFormat) -> bool {
	format.core().is_none_or(|f| f.encrypts())
}

#[uniffi::export]
pub fn compress_archive(
	sources: Vec<String>,
	dest: String,
	format: ArchiveFormat,
	level: u32,
	password: Option<String>,
	volume_size: Option<u64>,
	dict_size: Option<u64>,
) -> Result<String, ArchiveError> {
	let sources: Vec<PathBuf> = sources.into_iter().map(PathBuf::from).collect();
	let dest = Path::new(&dest);
	let result = match format.core() {
		Some(f) => {
			let opts = fw_archive::CompressOptions { password, dict_size, volume_size };
			fw_archive::compress_with(&sources, dest, f, level, &opts, &mut |_| {}, &|| false)
		}
		None => fw_archive::compress_rar(&sources, dest, level, password.as_deref(), &mut |_| {}, &|| false),
	};
	result.map(|s| s.path.display().to_string()).map_err(ArchiveError::from_anyhow)
}

#[uniffi::export]
pub fn compress(sources: Vec<String>, dest: String, format: ArchiveFormat) -> Result<(), ArchiveError> {
	let sources: Vec<PathBuf> = sources.into_iter().map(PathBuf::from).collect();
	let dest = Path::new(&dest);
	let level = 5;
	let result = match format.core() {
		Some(f) => fw_archive::compress(&sources, dest, f, level, &mut |_| {}, &|| false),
		None => fw_archive::compress_rar(&sources, dest, level, None, &mut |_| {}, &|| false),
	};
	result.map(|_| ()).map_err(ArchiveError::from_anyhow)
}

#[uniffi::export]
pub fn can_make_rar() -> bool {
	fw_archive::rar_exe().is_some()
}

#[cfg(test)]
mod create_tests {
	use super::*;

	#[test]
	fn create_archive_makes_tar_zst_and_a_locked_zip() {
		let d = std::env::temp_dir().join(format!("fw-mac-create-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(d.join("src")).unwrap();
		std::fs::write(d.join("src/a.txt"), b"hello").unwrap();
		let src = vec![d.join("src").display().to_string()];
		assert_eq!(archive_extension(ArchiveFormat::TarZst), "tar.zst");
		let made = compress_archive(src.clone(), d.join("x.tar.zst").display().to_string(), ArchiveFormat::TarZst, 9, None, None, None).unwrap();
		assert!(Archive::open(made, None).unwrap().has_folder("src".into()));
		let locked = compress_archive(src, d.join("l.zip").display().to_string(), ArchiveFormat::Zip, 5, Some("pw".into()), None, None).unwrap();
		let a = Archive::open(locked, Some("pw".into())).unwrap();
		let out = d.join("out");
		assert_eq!(a.extract(vec!["src/a.txt".into()], out.display().to_string()).unwrap(), 1);
		assert_eq!(std::fs::read(out.join("src/a.txt")).unwrap(), b"hello");
		std::fs::remove_dir_all(&d).unwrap();
	}
}
