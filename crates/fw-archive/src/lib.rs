mod names;
mod timeconv;
mod convert;
mod collision;
mod edit;
mod iso;
mod links;
pub use links::recheck_links;
mod own;
pub mod tr;

pub use zip::ZipArchive;
pub use zip::{ZipWriter, write::SimpleFileOptions};
mod pardeflate;
mod parwrite;
mod quarantine;
mod zone;
mod rar;
mod volume;
mod winrar;
mod zipwrite;

pub use edit::{EditStats, add, add_clashes, add_with, create_dir, delete, is_editable, rename};
pub use names::set_name_guess;
pub use volume::volume_set;
pub use winrar::{compress_rar, rar_exe};
pub use collision::{CaseConflict, CollisionChoice, ConflictEntry, plan as plan_case_conflicts};
use volume::{open_source, source_len};

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use anyhow::{Context, Result, bail};

const CHUNK: usize = 256 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str("İptal edildi")
	}
}
impl std::error::Error for Cancelled {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordError {
	Required,
	Wrong,
}

impl std::fmt::Display for PasswordError {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str(match self {
			PasswordError::Required => crate::tr::tr("Bu arşiv parolalı"),
			PasswordError::Wrong => crate::tr::tr("Parola yanlış"),
		})
	}
}
impl std::error::Error for PasswordError {}

#[derive(Debug, Clone, Default)]
pub struct Options {
	pub password: Option<String>,
	pub only: Vec<String>,
	pub max_bytes: Option<u64>,
	pub taken: HashMap<PathBuf, Taken>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
	KeepBoth,
	As(String),
	Replace,
	Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clash {
	pub name: String,
	pub size: u64,
	pub modified_ms: i64,
	pub there: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
	Folder,
	Named,
	Smart,
}

thread_local! {
	static MAX_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(u64::MAX) };
	static MARK: std::cell::RefCell<zone::Mark> = const { std::cell::RefCell::new(None) };
}

fn too_big() -> anyhow::Error {
	anyhow::anyhow!(crate::tr::tr("Arşiv girdisi bildirdiğinden çok daha büyük açılıyor; durduruldu"))
}

const LIST_DECODE_MAX: u64 = 1 << 30;

#[derive(Debug, Clone, Default)]
pub(crate) struct Only(Vec<String>, HashMap<PathBuf, Taken>);

impl Only {
	pub(crate) fn new(Opts: &Options) -> Only {
		Only(Opts.only.iter().map(|S| only_norm(S)).filter(|S| !S.is_empty()).collect(), Opts.taken.clone())
	}

	pub(crate) fn settle(&self, Rel: &Path, At: PathBuf) -> (PathBuf, bool) {

		let Over = self.1.get(Rel) == Some(&Taken::Replace);
		(renamed_as(self.1.get(Rel), At), Over)

	}

	pub(crate) fn picked(&self, Rel: &Path) -> bool {
		self.0.contains(&only_norm(&Rel.to_string_lossy()))
	}

	pub(crate) fn above(&self, Rel: &Path) -> usize {

		let P = only_norm(&Rel.to_string_lossy());
		self.0.iter().filter(|S| brings(S, &P)).map(|S| S.matches('/').count()).max().unwrap_or(0)

	}

	pub(crate) fn wants(&self, Rel: &Path) -> bool {

		if self.1.get(Rel) == Some(&Taken::Skip) {
			return false;
		}
		if self.0.is_empty() {
			return true;
		}
		let P = only_norm(&Rel.to_string_lossy());
		self.0.iter().any(|S| brings(S, &P))

	}
}

fn brings(S: &str, P: &str) -> bool {
	P == S || (P.len() > S.len() && P.starts_with(S) && P.as_bytes()[S.len()] == b'/')
}

fn only_norm(S: &str) -> String {
	S.replace('\\', "/").trim_matches('/').to_lowercase()
}

impl Options {
	fn pw(&self) -> Option<&str> {
		self.password.as_deref().filter(|P| !P.is_empty())
	}
}

#[derive(Debug, Clone, Default)]
pub struct CompressOptions {
	pub password: Option<String>,
	pub dict_size: Option<u64>,
	pub volume_size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
	pub path: String,
	pub size: u64,
	pub packed: u64,
	pub is_dir: bool,
	pub modified_ms: i64,
	pub encrypted: bool,
	pub is_link: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
	pub done_bytes: u64,
	pub total_bytes: u64,
	pub current: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExtractStats {
	pub files: u64,
	pub dirs: u64,
	pub bytes: u64,
	pub renamed: u64,
	pub skipped: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
	Zip,
	SevenZ,
	TarZst,
	Tar,
	TarGz,
}

impl Format {
	pub fn extension(self) -> &'static str {
		match self {
			Format::Zip => "zip",
			Format::SevenZ => "7z",
			Format::TarZst => "tar.zst",
			Format::Tar => "tar",
			Format::TarGz => "tar.gz",
		}
	}

	pub fn encrypts(self) -> bool {
		matches!(self, Format::Zip | Format::SevenZ)
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressStats {
	pub path: PathBuf,
	pub files: u64,
	pub dirs: u64,
	pub bytes: u64,
	pub archive_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
	Zip,
	SevenZ,
	Tar,
	TarGz,
	TarZst,
	TarXz,
	TarBz2,
	Gz,
	Xz,
	Zst,
	Bz2,
	Rar,
	Iso,
}

const SUFFIXES: &[(&str, Kind)] = &[
	(".tar.gz", Kind::TarGz),
	(".tar.zst", Kind::TarZst),
	(".tar.xz", Kind::TarXz),
	(".tar.bz2", Kind::TarBz2),
	(".tbz2", Kind::TarBz2),
	(".tbz", Kind::TarBz2),
	(".tgz", Kind::TarGz),
	(".tzst", Kind::TarZst),
	(".txz", Kind::TarXz),
	(".zip", Kind::Zip),
	(".jar", Kind::Zip),
	(".apk", Kind::Zip),
	(".nupkg", Kind::Zip),
	(".vsix", Kind::Zip),
	(".rar", Kind::Rar),
	(".iso", Kind::Iso),
	(".7z", Kind::SevenZ),
	(".tar", Kind::Tar),
	(".gz", Kind::Gz),
	(".xz", Kind::Xz),
	(".zst", Kind::Zst),
	(".bz2", Kind::Bz2),
	(".cbz", Kind::Zip),
	(".cbr", Kind::Rar),
	(".cb7", Kind::SevenZ),
	(".cbt", Kind::Tar),
];

pub fn formats() -> &'static [&'static str] {
	&["zip", "jar", "apk", "nupkg", "vsix", "7z", "rar", "iso", "tar", "tar.gz", "tgz", "tar.zst", "tzst", "tar.xz", "txz", "tar.bz2", "tbz2", "tbz", "gz", "xz", "zst", "bz2", "001", "cbz", "cbr", "cb7", "cbt"]
}

pub fn is_supported(path: &Path) -> bool {
	kind_of(path).is_some()
}

fn file_name_lower(path: &Path) -> String {
	path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn numbered_tar_kind(Name: &str) -> Option<Kind> {

	let (Stem, Ext) = Name.rsplit_once('.')?;
	let (Tar, Number) = Stem.strip_suffix(')')?.rsplit_once(" (")?;
	if Tar.strip_suffix(".tar")?.is_empty() || Number.is_empty() || !Number.bytes().all(|B| B.is_ascii_digit()) {
		return None;
	}
	match Ext {
		"gz" => Some(Kind::TarGz),
		"zst" => Some(Kind::TarZst),
		"xz" => Some(Kind::TarXz),
		"bz2" => Some(Kind::TarBz2),
		_ => None,
	}

}

pub fn is_numbered_tar_name(Name: &str) -> bool {
	numbered_tar_kind(Name).is_some()
}

fn kind_of_name(n: &str) -> Option<Kind> {

	if let Some(Kind) = numbered_tar_kind(n) {
		return Some(Kind);
	}
	if let Some(K) = SUFFIXES.iter().find(|(S, _)| n.len() > S.len() && n.ends_with(S)).map(|(_, K)| *K) {
		return Some(K);
	}
	let Ext = n.rsplit_once('.').map(|(_, E)| E)?;
	let D = Ext.strip_prefix('r')?;
	(D.len() >= 2 && D.bytes().all(|B| B.is_ascii_digit())).then_some(Kind::Rar)

}

fn kind_of(path: &Path) -> Option<Kind> {

	let n = file_name_lower(path);
	if let Some((Base, Num)) = volume::split_number(&n) {
		if Num != 1 {
			return None;
		}
		return kind_of_name(Base).or_else(|| sniff_kind(path));
	}
	if [".cbz", ".cbr", ".cb7"].iter().any(|S| n.ends_with(S)) {
		if let Some(K) = sniff_kind(path) {
			return Some(K);
		}
	}
	kind_of_name(&n)

}

fn sniff_kind(path: &Path) -> Option<Kind> {

	let mut F = File::open(path).ok()?;
	let mut B = [0u8; 6];
	F.read_exact(&mut B).ok()?;
	if &B == b"7z\xBC\xAF\x27\x1C" {
		Some(Kind::SevenZ)
	} else if B[0] == b'P' && B[1] == b'K' && matches!((B[2], B[3]), (3, 4) | (5, 6)) {
		Some(Kind::Zip)
	} else if &B == b"Rar!\x1a\x07" {
		Some(Kind::Rar)
	} else {
		None
	}

}

fn split_name(Name: &str) -> (&str, &str) {

	if let Some((Base, _)) = volume::split_number(Name) {
		let (Stem, _) = split_name(Base);
		return (Stem, &Name[Stem.len()..]);
	}
	let LowerName = Name.to_ascii_lowercase();
	if let Some(Stem) = LowerName.strip_suffix(".rar") {
		if let Some(I) = Stem.rfind(".part") {
			let Digits = &Stem[I + 5..];
			if !Digits.is_empty() && Digits.bytes().all(|B| B.is_ascii_digit()) {
				return (&Name[..I], &Name[I..]);
			}
		}
	}
	let Lower = Name.to_lowercase();
	for (S, _) in SUFFIXES {
		if Lower.len() > S.len() && Lower.ends_with(S) {
			let Cut = Name.len().saturating_sub(S.len());
			if let (Some(A), Some(B)) = (Name.get(..Cut), Name.get(Cut..)) {
				return (A, B);
			}
		}
	}
	match Name.rfind('.') {
		Some(I) if I > 0 => (&Name[..I], &Name[I..]),
		_ => (Name, ""),
	}

}

fn unique_path(P: &Path, KeepExt: bool) -> PathBuf {

	if fs::symlink_metadata(P).is_err() {
		return P.to_path_buf();
	}
	numbered_path(P, KeepExt)

}

fn numbered_path(P: &Path, KeepExt: bool) -> PathBuf {

	let Name = P.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	let (Stem, Ext) = if KeepExt { split_name(&Name) } else { (Name.as_str(), "") };
	let Dir = P.parent().unwrap_or(Path::new(""));
	for n in 2..100_000u32 {
		let Cand = Dir.join(format!("{Stem} ({n}){Ext}"));
		if fs::symlink_metadata(&Cand).is_err() {
			return Cand;
		}
	}
	P.to_path_buf()

}

pub(crate) fn unlinked(Dest: &Path, Rel: &Path, Last: bool, Relinked: &mut std::collections::HashMap<PathBuf, PathBuf>) -> Result<PathBuf> {

	let Parts: Vec<_> = Rel.components().collect();
	let Checked = if Last { Parts.len() } else { Parts.len().saturating_sub(1) };
	let mut Out = PathBuf::new();
	for (I, Part) in Parts.iter().enumerate() {
		Out.push(Part);
		if I >= Checked {
			continue;
		}
		if let Some(Moved) = Relinked.get(&Out) {
			Out = Moved.clone();
			continue;
		}
		let Full = Dest.join(&Out);
		if fs::symlink_metadata(&Full).is_ok_and(|M| M.file_type().is_symlink()) {
			let Free = unique_path(&Full, false);
			let Moved = Free.strip_prefix(Dest).map(Path::to_path_buf).unwrap_or_default();
			if Free == Full || Moved.as_os_str().is_empty() {
				bail!(crate::tr::tr("Güvensiz arşiv girdisi (bağlantı): {name}").replace("{name}", &Rel.display().to_string()));
			}
			Relinked.insert(Out.clone(), Moved.clone());
			Out = Moved;
		}
	}
	Ok(Out)

}

pub fn smart_extract_dir(Archive: &Path) -> PathBuf {

	let Name = Archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	let (Stem, _) = split_name(&Name);
	let Stem = if Stem.is_empty() { "Arşiv" } else { Stem };
	let Dir = Archive.parent().unwrap_or(Path::new("")).join(Stem);
	unique_path(&Dir, false)

}

pub fn single_root(Entries: &[ArchiveEntry]) -> Option<String> {

	let mut Root: Option<&str> = None;
	let mut IsDir = false;
	for E in Entries {
		let P = E.path.trim_matches(|C| C == '/' || C == '\\');
		if P.is_empty() {
			continue;
		}
		let (Top, Rest) = match P.find(['/', '\\']) {
			Some(I) => (&P[..I], true),
			None => (P, false),
		};
		match Root {
			None => Root = Some(Top),
			Some(R) if R.eq_ignore_ascii_case(Top) => {}
			Some(_) => return None,
		}
		IsDir |= Rest || E.is_dir;
	}
	Root.filter(|_| IsDir).map(str::to_string)

}

pub fn smart_dest(Archive: &Path, Into: &Path, Entries: &[ArchiveEntry]) -> (PathBuf, PathBuf) {

	if let Some(Root) = single_root(Entries) {
		return (Into.to_path_buf(), Into.join(if cfg!(windows) { windows_safe(&Root) } else { Root }));
	}
	let Files = Entries.iter().filter(|E| !E.is_dir).count();
	if Files == 1 && Entries.iter().all(|E| !E.path.trim_matches('/').contains(['/', '\\'])) {
		return (Into.to_path_buf(), Into.to_path_buf());
	}
	let D = named_dir(Archive, Into);
	(D.clone(), D)

}

pub fn named_dir(Archive: &Path, Into: &Path) -> PathBuf {
	unique_path(&own_dir(Archive, Into), false)
}

fn own_dir(Archive: &Path, Into: &Path) -> PathBuf {

	let Name = Archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	let (Stem, _) = split_name(&Name);
	let Stem = if Stem.is_empty() { "Arşiv" } else { Stem };
	Into.join(Stem)

}

fn windows_safe(Comp: &str) -> String {

	let Base = Comp.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
	let Reserved = matches!(Base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
		|| ((Base.starts_with("COM") || Base.starts_with("LPT")) && Base.len() == 4 && matches!(Base.as_bytes()[3], b'1'..=b'9'))
		|| ((Base.starts_with("COM") || Base.starts_with("LPT")) && ["¹", "²", "³"].iter().any(|S| Base[3..] == **S));
	if !Reserved {
		return Comp.to_string();
	}
	match Comp.find('.') {
		Some(I) => format!("{}_{}", &Comp[..I], &Comp[I..]),
		None => format!("{Comp}_"),
	}

}

fn legal_chars(Comp: &str) -> String {

	let mut Out: String = Comp.chars().map(|C| if matches!(C, '<' | '>' | ':' | '"' | '|' | '?' | '*') || C.is_control() { '_' } else { C }).collect();
	let Kept = Out.trim_end_matches(['.', ' ']).len();
	if Kept < Out.len() {
		let Tail = Out.len() - Kept;
		Out.truncate(Kept);
		Out.push_str(&"_".repeat(Tail));
	}
	Out

}

fn sanitize(Name: &str) -> Result<Option<PathBuf>> {

	let n = Name.replace('\\', "/");
	if n.starts_with('/') {
		bail!(crate::tr::tr("Güvensiz arşiv girdisi (mutlak yol): {name}").replace("{name}", &Name));
	}
	let mut Out = PathBuf::new();
	for Comp in n.split('/') {
		if Comp.is_empty() || Comp == "." {
			continue;
		}
		if Comp == ".." || Comp.contains('\0') {
			bail!(crate::tr::tr("Güvensiz arşiv girdisi (yol geçişi): {name}").replace("{name}", &Name));
		}
		if cfg!(windows) && Comp.trim_end_matches(['.', ' ']).is_empty() {
			bail!(crate::tr::tr("Güvensiz arşiv girdisi (geçersiz ad): {name}").replace("{name}", &Name));
		}
		Out.push(if cfg!(windows) { windows_safe(&legal_chars(Comp)) } else { Comp.to_string() });
	}
	Ok(if Out.as_os_str().is_empty() { None } else { Some(Out) })

}

struct Counting<R> {
	inner: R,
	n: Rc<Cell<u64>>,
}

impl<R: Read> Read for Counting<R> {
	fn read(&mut self, Buf: &mut [u8]) -> io::Result<usize> {

		let K = self.inner.read(Buf)?;
		self.n.set(self.n.get() + K as u64);
		Ok(K)

	}
}

fn open_stream(Kind: Kind, path: &Path, Counter: Rc<Cell<u64>>) -> Result<Box<dyn Read>> {

	let F = open_source(path).with_context(|| crate::tr::tr("Arşiv açılamadı: {path}").replace("{path}", &path.display().to_string()))?;
	let Raw = BufReader::with_capacity(CHUNK, Counting { inner: F, n: Counter });
	Ok(match Kind {
		Kind::Tar => Box::new(Raw),
		Kind::TarGz | Kind::Gz => Box::new(BufReader::with_capacity(CHUNK, flate2::read::MultiGzDecoder::new(Raw))),
		Kind::TarZst | Kind::Zst => Box::new(BufReader::with_capacity(CHUNK, zstd::Decoder::with_buffer(Raw)?)),
		Kind::TarXz | Kind::Xz => Box::new(BufReader::with_capacity(CHUNK, lzma_rust2::XzReader::new(Raw, true))),
		Kind::TarBz2 | Kind::Bz2 => Box::new(BufReader::with_capacity(CHUNK, bzip2::read::MultiBzDecoder::new(Raw))),
		Kind::Zip | Kind::SevenZ | Kind::Rar | Kind::Iso => unreachable!("not a stream format"),
	})

}

fn is_tar(Kind: Kind) -> bool {
	matches!(Kind, Kind::Tar | Kind::TarGz | Kind::TarZst | Kind::TarXz | Kind::TarBz2)
}

fn mtime_ms(T: SystemTime) -> i64 {
	timeconv::unix_ms(T)
}

fn zip_mtime(Dt: Option<zip::DateTime>) -> Option<SystemTime> {

	let D = Dt?;
	timeconv::dos_local_to_systemtime(D.year(), D.month(), D.day(), D.hour(), D.minute(), D.second())

}

fn nt_mtime(E: &sevenz_rust2::ArchiveEntry) -> Option<SystemTime> {

	if !E.has_last_modified_date {
		return None;
	}
	let Ticks: u64 = E.last_modified_date.into();
	(1..=i64::MAX as u64).contains(&Ticks).then(|| SystemTime::from(E.last_modified_date))

}

fn tar_mtime(Secs: u64) -> Option<SystemTime> {
	(Secs != 0).then(|| timeconv::from_unix_secs(Secs as i64)).flatten()
}

fn sz_password(Opts: &Options) -> sevenz_rust2::Password {
	match Opts.pw() {
		Some(P) => sevenz_rust2::Password::new(P),
		None => sevenz_rust2::Password::empty(),
	}
}

fn open_7z_archive(path: &Path, Opts: &Options) -> Result<sevenz_rust2::Archive> {

	let mut Src = BufReader::new(open_source(path).with_context(|| crate::tr::tr("Arşiv açılamadı: {path}").replace("{path}", &path.display().to_string()))?);
	sevenz_rust2::Archive::read(&mut Src, &sz_password(Opts)).map_err(|E| map_7z_pw(E, Opts))

}

fn sz_is_encrypted(Ar: &sevenz_rust2::Archive) -> bool {
	Ar.blocks.iter().any(|B| B.coders.iter().any(|C| C.encoder_method_id() == sevenz_rust2::EncoderMethod::ID_AES256_SHA256))
}

fn map_7z_pw(E: sevenz_rust2::Error, Opts: &Options) -> anyhow::Error {

	use sevenz_rust2::Error as E;
	match E {
		E::PasswordRequired => PasswordError::Required.into(),
		E::MaybeBadPassword(_) => if Opts.pw().is_some() { PasswordError::Wrong } else { PasswordError::Required }.into(),
		E::NextHeaderCrcMismatch | E::ChecksumVerificationFailed if Opts.pw().is_some() => PasswordError::Wrong.into(),
		E => map_7z(E),
	}

}

pub fn list(path: &Path) -> Result<Vec<ArchiveEntry>> {
	list_with(path, &Options::default())
}

pub fn list_with(path: &Path, Opts: &Options) -> Result<Vec<ArchiveEntry>> {
	list_stored(path, Opts).map(|Stored| without_dot_root(Stored.into_iter().map(|(_, E)| E).collect()))
}

fn without_dot_root(Entries: Vec<ArchiveEntry>) -> Vec<ArchiveEntry> {
	Entries
		.into_iter()
		.filter_map(|mut E| {
			let mut Name = E.path.as_str();
			while let Some(Rest) = Name.strip_prefix("./").or_else(|| Name.strip_prefix(".\\")) {
				Name = Rest;
			}
			if Name.is_empty() || Name == "." {
				return None;
			}
			if Name.len() != E.path.len() {
				E.path = Name.to_string();
			}
			Some(E)
		})
		.collect()
}

fn list_stored(path: &Path, Opts: &Options) -> Result<Vec<(usize, ArchiveEntry)>> {

	let Kind = kind_of(path).with_context(|| crate::tr::tr("Desteklenmeyen arşiv türü: {path}").replace("{path}", &path.display().to_string()))?;
	let Opened = match Kind {
		Kind::Zip => rarchive::Archive::open(path).ok(),
		Kind::SevenZ => own_archive(path, Opts)?,
		_ => None,
	};
	match Kind {
		Kind::Zip if Opened.is_some() => {
			Ok(own_entries(&Opened.unwrap()).into_iter().enumerate().collect())
		}
		Kind::Zip => {
			let mut Za = zip::ZipArchive::new(BufReader::new(open_source(path)?)).context(crate::tr::tr("Zip dosyası okunamadı"))?;
			let names = names::Names::of_zip(&mut Za);
			let mut Out = Vec::with_capacity(Za.len());
			for I in 0..Za.len() {
				let F = Za.by_index_raw(I).context(crate::tr::tr("Zip girdisi okunamadı"))?;
				Out.push((
					I,
					ArchiveEntry {
						path: F.name().map(|n| names.name(F.name_raw(), n).into_owned()).unwrap_or_default(),
						size: F.size(),
						packed: F.compressed_size(),
						is_dir: F.is_dir(),
						modified_ms: zip_mtime(F.last_modified()).map_or(0, mtime_ms),
						encrypted: F.encrypted(),
						is_link: F.is_symlink(),
					},
				));
			}
			Ok(Out)
		}
		Kind::SevenZ if Opened.is_some() => Ok(own_entries(&Opened.unwrap()).into_iter().enumerate().collect()),
		Kind::SevenZ => {
			let Ar = open_7z_archive(path, Opts)?;
			Ok(Ar
				.files
				.iter()
				.enumerate()
				.filter(|(_, E)| !E.is_anti_item)
				.map(|(I, E)| {
					let Attributes = if E.has_windows_attributes { E.windows_attributes } else { 0 };
					(
						I,
						ArchiveEntry {
							path: E.name.clone(),
							size: if E.is_directory { 0 } else { E.size },
							packed: E.compressed_size,
							is_dir: E.is_directory,
							modified_ms: nt_mtime(E).map_or(0, mtime_ms),
							encrypted: false,
							is_link: Attributes & 0x400u32 != 0 || links::is_link(Attributes.into()),
						},
					)
				})
				.collect())
		}
		Kind::Rar => Ok(rar::list(path, Opts)?.into_iter().enumerate().collect()),
		Kind::Iso => Ok(iso::list(path, Opts)?.into_iter().enumerate().collect()),
		K if is_tar(K) => {
			let mut Out = Vec::new();
			let Counter = Rc::new(Cell::new(0));
			let Stream = open_stream(K, path, Counter)?;
			let mut Ar = tar::Archive::new(Stream);
			for E in Ar.entries().context(crate::tr::tr("Tar okunamadı"))? {
				let E = E.context(crate::tr::tr("Tar girdisi okunamadı"))?;
				anyhow::ensure!(Out.len() < 2_000_000usize, crate::tr::tr("Tar arşivinde çok fazla girdi var"));
				let H = E.header();
				let T = H.entry_type();
				if !(T.is_file() || T.is_dir() || T.is_contiguous()) {
					continue;
				}
				let Name = String::from_utf8_lossy(&E.path_bytes()).into_owned();
				let Name = Name.trim_start_matches("./");
				if Name.is_empty() || Name == "." {
					continue;
				}
				let I = Out.len();
				Out.push((
					I,
					ArchiveEntry {
						path: Name.to_string(),
						size: if T.is_dir() { 0 } else { H.size().unwrap_or(0) },
						packed: 0,
						is_dir: T.is_dir(),
						modified_ms: H.mtime().ok().and_then(tar_mtime).map_or(0, mtime_ms),
						encrypted: false,
						is_link: false,
					},
				));
			}
			Ok(Out)
		}
		K => {
			let Meta = fs::metadata(path)?;
			let Packed = source_len(path)?;
			let Size = match K {
				Kind::Gz => gzip_isize(path).unwrap_or(0),
				_ => {
					let S = open_stream(K, path, Rc::new(Cell::new(0)))?;
					let n = io::copy(&mut S.take(LIST_DECODE_MAX + 1), &mut io::sink()).context(crate::tr::tr("Sıkıştırılmış dosya okunamadı"))?;
					if n > LIST_DECODE_MAX { 0 } else { n }
				}
			};
			Ok(vec![(
				0,
				ArchiveEntry {
					path: single_name(path),
					size: Size,
					packed: Packed,
					is_dir: false,
					modified_ms: Meta.modified().map_or(0, mtime_ms),
					encrypted: false,
					is_link: false,
				},
			)])
		}
	}

}

pub fn needs_password(path: &Path) -> Result<bool> {

	let Kind = kind_of(path).with_context(|| crate::tr::tr("Desteklenmeyen arşiv türü: {path}").replace("{path}", &path.display().to_string()))?;
	let Opened = if Kind == Kind::Zip { own_zip(path, &Options::default()) } else { None };
	match Kind {
		Kind::Zip if Opened.is_some() => Ok(Opened.unwrap().needs_password()),
		Kind::Zip => {
			let mut Za = zip::ZipArchive::new(BufReader::new(open_source(path)?)).context(crate::tr::tr("Zip dosyası okunamadı"))?;
			for I in 0..Za.len() {
				if Za.by_index_raw(I).context(crate::tr::tr("Zip girdisi okunamadı"))?.encrypted() {
					return Ok(true);
				}
			}
			Ok(false)
		}
		Kind::SevenZ => match rarchive::Archive::open(path) {
			Err(rarchive::Error::NeedPassword) => Ok(true),
			Ok(A) if A.can_extract() => Ok(A.needs_password()),
			_ => match open_7z_archive(path, &Options::default()) {
				Ok(Ar) => Ok(sz_is_encrypted(&Ar)),
				Err(E) if E.downcast_ref::<PasswordError>().is_some() => Ok(true),
				Err(E) => Err(E),
			},
		},
		Kind::Rar => rar::needs_password(path),
		_ => Ok(false),
	}

}

pub fn check_password(path: &Path, Opts: &Options) -> Result<()> {

	let Kind = kind_of(path).with_context(|| crate::tr::tr("Desteklenmeyen arşiv türü: {path}").replace("{path}", &path.display().to_string()))?;
	match Kind {
		Kind::Zip if own_zip(path, Opts).is_some() => {
			own_zip(path, Opts).unwrap().verify_password().map_err(own::map_err)
		}
		Kind::Zip => {
			let Some(Pw) = Opts.pw() else { return Err(PasswordError::Required.into()) };
			let mut Za = zip::ZipArchive::new(BufReader::new(open_source(path)?)).context(crate::tr::tr("Zip dosyası okunamadı"))?;
			for I in 0..Za.len() {
				if !Za.by_index_raw(I).context(crate::tr::tr("Zip girdisi okunamadı"))?.encrypted() {
					continue;
				}
				let mut F = match Za.by_index_decrypt(I, Pw.as_bytes()) {
					Ok(F) => F,
					Err(zip::result::ZipError::InvalidPassword) => return Err(PasswordError::Wrong.into()),
					Err(E) => return Err(E).context(crate::tr::tr("Zip girdisi okunamadı")),
				};
				let mut Buf = [0u8; 4096];
				return match F.read(&mut Buf) {
					Ok(_) => Ok(()),
					Err(_) => Err(PasswordError::Wrong.into()),
				};
			}
			Ok(())
		}
		Kind::Rar => rar::check_password(path, Opts),
		Kind::SevenZ if own_archive(path, Opts)?.is_some() => own_archive(path, Opts)?.unwrap().verify_password().map_err(own::map_err),
		_ => list_with(path, Opts).map(|_| ()),
	}

}

fn gzip_isize(path: &Path) -> Option<u64> {

	let mut F = open_source(path).ok()?;
	F.seek(SeekFrom::End(-4)).ok()?;
	let mut B = [0u8; 4];
	F.read_exact(&mut B).ok()?;
	Some(u32::from_le_bytes(B) as u64)

}

fn single_name(path: &Path) -> String {

	let n = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	let (Stem, _) = split_name(&n);
	if Stem.is_empty() { "çıktı".to_string() } else { Stem.to_string() }

}

fn map_7z(E: sevenz_rust2::Error) -> anyhow::Error {
	anyhow::Error::new(E).context(crate::tr::tr("7z arşivi okunamadı"))
}

struct Extractor<'a> {
	dest: &'a Path,
	progress: &'a mut dyn FnMut(Progress),
	cancelled: &'a dyn Fn() -> bool,
	total: u64,
	done: u64,
	packed: Option<Rc<Cell<u64>>>,
	stats: ExtractStats,
	buf: Vec<u8>,
	last_emit: u64,
	read_failed: bool,
	only: Only,
	max: u64,
	written_all: u64,
	mark: zone::Mark,
	relinked: std::collections::HashMap<PathBuf, PathBuf>,
	links: links::Links,
	collision: collision::CollisionFilter,
}

impl<'a> Extractor<'a> {
	fn new(
		Dest: &'a Path,
		Total: u64,
		Packed: Option<Rc<Cell<u64>>>,
		Progress: &'a mut dyn FnMut(Progress),
		cancelled: &'a dyn Fn() -> bool,
	) -> Self {
		Extractor {
			dest: Dest,
			progress: Progress,
			cancelled,
			total: Total,
			done: 0,
			packed: Packed,
			stats: ExtractStats::default(),
			buf: vec![0u8; CHUNK],
			last_emit: 0,
			read_failed: false,
			only: Only::default(),
			max: MAX_BYTES.with(|M| M.get()),
			mark: MARK.with(|M| M.borrow().clone()),
			written_all: 0,
			relinked: std::collections::HashMap::new(),
			links: links::Links::default(),
			collision: collision::CollisionFilter::default(),
		}
	}

	fn unlinked(&mut self, Rel: &Path, Last: bool) -> Result<PathBuf> {
		unlinked(self.dest, Rel, Last, &mut self.relinked)
	}

	fn only(mut self, only: Only) -> Self {

		self.only = only;
		self

	}

	fn collision(mut self, Collision: collision::CollisionFilter) -> Self {

		self.collision = Collision;
		self

	}

	fn emit(&mut self, Current: &str, Force: bool) {

		let Done = self.packed.as_ref().map_or(self.done, |C| C.get());
		if Force || Done.saturating_sub(self.last_emit) >= 128 * 1024 || Done >= self.total {
			self.last_emit = Done;
			(self.progress)(Progress { done_bytes: Done, total_bytes: self.total, current: Current.to_string() });
		}

	}

	fn check_cancel(&self) -> Result<()> {
		if (self.cancelled)() { Err(Cancelled.into()) } else { Ok(()) }
	}

	fn dir(&mut self, Rel: &Path, Display: &str, Order: Option<usize>, Mode: Option<u32>) -> Result<()> {

		self.check_cancel()?;
		if !self.only.wants(Rel) || !self.collision.admits(Rel, true, Order) {
			return Ok(());
		}
		let Target = self.dest.join(self.unlinked(Rel, true)?);
		let New = Mode.is_some() && fs::symlink_metadata(&Target).is_err();
		quarantine::create_dir_all(&self.mark, &Target).with_context(|| crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &Target.display().to_string()))?;
		if New && let Ok(Made) = File::open(&Target) {
			links::set_mode(&Made, Mode);
		}
		self.stats.dirs += 1;
		self.emit(Display, false);
		Ok(())

	}

	fn link(&mut self, Rel: &Path, Display: &str, Size: u64, R: &mut dyn Read) -> Result<()> {

		self.check_cancel()?;
		if !self.only.wants(Rel) {
			return Ok(());
		}
		if !links::can_make(Size) {
			self.stats.skipped += 1;
			return Ok(());
		}
		let mut To = Vec::new();
		if let Err(E) = R.take(Size).read_to_end(&mut To) {
			self.read_failed = true;
			return Err(anyhow::Error::new(E).context(crate::tr::tr("Arşiv girdisi okunamadı: {display}").replace("{display}", Display)));
		}
		self.written_all = self.written_all.saturating_add(Size);
		if self.written_all > self.max {
			return Err(too_big());
		}
		self.links.add(Rel.to_path_buf(), To);
		Ok(())

	}

	fn finish(mut self) -> Result<ExtractStats> {

		std::mem::take(&mut self.links).make(self.dest, &self.only, &self.mark, &mut self.relinked, &mut self.stats)?;
		self.emit("", true);
		Ok(self.stats)

	}

	fn file(
		&mut self,
		Rel: &Path,
		Display: &str,
		R: &mut dyn Read,
		Mtime: Option<SystemTime>,
		Order: Option<usize>,
		Mode: Option<u32>,
	) -> Result<()> {

		self.check_cancel()?;
		if !self.only.wants(Rel) || !self.collision.admits(Rel, false, Order) {
			loop {
				self.check_cancel()?;
				let K = R.read(&mut self.buf).with_context(|| crate::tr::tr("Arşiv girdisi okunamadı: {display}").replace("{display}", &Display.to_string()))?;
				if K == 0 {
					break;
				}
			}
			return Ok(());
		}
		let At = self.dest.join(self.unlinked(Rel, false)?);
		let (Wanted, Over) = self.only.settle(Rel, At);
		if let Some(Parent) = Wanted.parent() {
			quarantine::create_dir_all(&self.mark, Parent).with_context(|| crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &Parent.display().to_string()))?;
		}
		let YieldsName = self.collision.file_yields_name(Rel);
		let NextFree = |P: &Path| if YieldsName { numbered_path(P, true) } else { unique_path(P, true) };
		let mut Target = NextFree(&Wanted);
		let mut file = loop {
			match fs::OpenOptions::new().write(true).create_new(true).open(&Target) {
				Ok(F) => break F,
				Err(E) if E.kind() == io::ErrorKind::AlreadyExists => {
					let Next = NextFree(&Wanted);
					if Next == Target {
						return Err(E).with_context(|| crate::tr::tr("Dosya oluşturulamadı: {path}").replace("{path}", &Target.display().to_string()));
					}
					Target = Next;
				}
				Err(E) => return Err(E).with_context(|| crate::tr::tr("Dosya oluşturulamadı: {path}").replace("{path}", &Target.display().to_string())),
			}
		};
		let Mode = quarantine::file(&self.mark, &file, Mode);
		let Over = Over && Target != Wanted;
		if Target != Wanted && !Over {
			self.stats.renamed += 1;
		}
		self.emit(Display, true);
		let Res = (|| -> Result<u64> {
			let mut W = BufWriter::with_capacity(CHUNK, &mut file);
			let mut n = 0u64;
			loop {
				self.check_cancel()?;
				let K = match R.read(&mut self.buf) {
					Ok(K) => K,
					Err(E) => {
						self.read_failed = true;
						return Err(anyhow::Error::new(E).context(crate::tr::tr("Arşiv girdisi okunamadı: {display}").replace("{display}", &Display.to_string())));
					}
				};
				if K == 0 {
					break;
				}
				W.write_all(&self.buf[..K]).with_context(|| crate::tr::tr("Yazılamadı: {path}").replace("{path}", &Target.display().to_string()))?;
				n += K as u64;
				self.done += K as u64;
				if self.written_all.saturating_add(n) > self.max {
					return Err(too_big());
				}
				self.emit(Display, false);
			}
			W.flush()?;
			drop(W);
			zone::put(&self.mark, &Target);
			if let Some(T) = Mtime {
				timeconv::set_created(&file, T);
				let _ = file.set_modified(T);
			}
			links::set_mode(&file, Mode);
			Ok(n)
		})();
		drop(file);
		match Res.and_then(|n| if Over { put_over(&Target, &Wanted).map(|_| n) } else { Ok(n) }) {
			Ok(n) => {
				self.written_all = self.written_all.saturating_add(n);
				self.stats.files += 1;
				self.stats.bytes += n;
				Ok(())
			}
			Err(E) => {
				let _ = fs::remove_file(&Target);
				Err(E)
			}
		}

	}
}

pub fn extract(
	Archive: &Path,
	DestDir: &Path,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {
	extract_with(Archive, DestDir, &Options::default(), Progress, cancelled)
}

pub fn extract_with(
	Archive: &Path,
	DestDir: &Path,
	Opts: &Options,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {
	extract_with_plan(Archive, DestDir, Opts, &collision::CollisionFilter::default(), Progress, cancelled)
}

fn extract_with_plan(
	Archive: &Path,
	DestDir: &Path,
	Opts: &Options,
	Collision: &collision::CollisionFilter,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {

	let Kind = kind_of(Archive).with_context(|| crate::tr::tr("Desteklenmeyen arşiv türü: {path}").replace("{path}", &Archive.display().to_string()))?;
	let Mark = zone::of(Archive, DestDir);
	quarantine::create_dir_all(&Mark, DestDir).with_context(|| crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &DestDir.display().to_string()))?;
	struct Limit(u64, zone::Mark);
	impl Drop for Limit {
		fn drop(&mut self) {

			MAX_BYTES.with(|M| M.set(self.0));
			MARK.with(|M| M.replace(self.1.take()));

		}
	}
	let _limit = Limit(MAX_BYTES.with(|M| M.replace(Opts.max_bytes.unwrap_or(u64::MAX))), MARK.with(|M| M.replace(Mark)));
	match Kind {
		Kind::Zip => extract_zip(Archive, DestDir, Opts, Collision, Progress, cancelled),
		Kind::SevenZ => extract_7z(Archive, DestDir, Opts, Collision, Progress, cancelled),
		Kind::Rar => rar::extract(Archive, DestDir, Opts, Collision, Progress, cancelled),
		Kind::Iso => iso::extract(Archive, DestDir, Opts, Collision, Progress, cancelled),
		K if is_tar(K) => extract_tar(K, Archive, DestDir, Opts, Progress, cancelled),
		K => extract_single(K, Archive, DestDir, Progress, cancelled),
	}

}

pub fn extract_smart_with(
	Archive: &Path,
	Into: &Path,
	Opts: &Options,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<(ExtractStats, PathBuf)> {
	extract_asking(Archive, Into, Place::Smart, Opts, &mut keep_both, Progress, cancelled)
}

type Ask<'a> = &'a mut dyn FnMut(&[Clash]) -> Option<Vec<Taken>>;

fn keep_both(Found: &[Clash]) -> Option<Vec<Taken>> {
	Some(vec![Taken::KeepBoth; Found.len()])
}

pub fn extract_asking(
	Archive: &Path,
	Into: &Path,
	Place: Place,
	Opts: &Options,
	Ask: Ask,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<(ExtractStats, PathBuf)> {
	extract_asking_inner(Archive, Into, Place, Opts, Ask, None, Progress, cancelled)
}

pub fn extract_asking_planned(
	Archive: &Path,
	Into: &Path,
	Place: Place,
	Opts: &Options,
	Ask: Ask,
	Resolve: &mut dyn FnMut(&[CaseConflict]) -> Option<CollisionChoice>,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<(ExtractStats, PathBuf)> {
	extract_asking_inner(Archive, Into, Place, Opts, Ask, Some(Resolve), Progress, cancelled)
}

fn extract_asking_inner(
	Archive: &Path,
	Into: &Path,
	Place: Place,
	Opts: &Options,
	Ask: Ask,
	mut Resolve: Option<&mut dyn FnMut(&[CaseConflict]) -> Option<CollisionChoice>>,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<(ExtractStats, PathBuf)> {

	let Kind = kind_of(Archive).with_context(|| crate::tr::tr("Desteklenmeyen arşiv türü: {path}").replace("{path}", &Archive.display().to_string()))?;
	let mut Listed: Option<Vec<ArchiveEntry>> = None;
	let mut Filter = collision::CollisionFilter::default();
	if let Some(Resolve) = Resolve.as_deref_mut()
		&& !is_tar(Kind)
		&& !matches!(Kind, Kind::Gz | Kind::Xz | Kind::Zst | Kind::Bz2)
		&& let Ok(Stored) = list_stored(Archive, Opts)
	{
		let only = Only::new(Opts);
		let Related: Vec<(usize, &ArchiveEntry)> = Stored
			.iter()
			.filter_map(|(Order, E)| {
				(!E.is_link && sanitize(&E.path).ok().flatten().is_some_and(|Rel| only.wants(&Rel))).then_some((*Order, E))
			})
			.collect();
		let CaseInsensitive = cfg!(windows);
		let Conflicts = collision::plan_ordered(&Related, CaseInsensitive);
		if !Conflicts.is_empty() {
			let Choice = Resolve(&Conflicts).ok_or(Cancelled)?;
			Filter = collision::CollisionFilter::for_choice(&Conflicts, Choice, CaseInsensitive);
		}
		Listed = Some(without_dot_root(Stored.into_iter().map(|(_, E)| E).collect()));
	}
	let Own = own_dir(Archive, Into);
	let OneFile = matches!(Kind, Kind::Gz | Kind::Xz | Kind::Zst | Kind::Bz2);
	let Free = match Place {
		Place::Named => fs::symlink_metadata(&Own).is_err(),
		_ if OneFile => fs::symlink_metadata(Into.join(single_name(Archive))).is_err(),
		Place::Folder => fs::read_dir(Into).map_or(true, |mut D| D.next().is_none()),
		Place::Smart => false,
	};
	if Free {
		let Dest = if Place == Place::Named { Own } else { Into.to_path_buf() };
		return Ok((extract_with_plan(Archive, &Dest, Opts, &Filter, Progress, cancelled)?, Dest));
	}
	if is_tar(Kind) || OneFile {
		return extract_aside(Archive, Into, Place, Opts, &Filter, Ask, Progress, cancelled);
	}
	let Entries = Listed.unwrap_or_else(|| list_with(Archive, Opts).unwrap_or_default());
	let (Dest, result) = match Place {
		Place::Folder => (Into.to_path_buf(), Into.to_path_buf()),
		Place::Named => (Own.clone(), Own.clone()),
		Place::Smart => match smart_dest(Archive, Into, &Entries) {
			(D, R) if D == Into => (D, R),
			_ => (Own.clone(), Own.clone()),
		},
	};
	let Found = if Dest == Own && !is_folder(&Own) { Vec::new() } else { clashes(&Dest, &Entries, &Only::new(Opts)) };
	let Taken = answers(Found, Ask)?;
	if Dest == Own && Taken.is_empty() {
		let Dest = named_dir(Archive, Into);
		return Ok((extract_with_plan(Archive, &Dest, Opts, &Filter, Progress, cancelled)?, Dest));
	}
	Ok((extract_with_plan(Archive, &Dest, &Options { taken: Taken, ..Opts.clone() }, &Filter, Progress, cancelled)?, result))

}

fn is_folder(P: &Path) -> bool {
	fs::symlink_metadata(P).is_ok_and(|M| M.is_dir())
}

fn answers(Found: Vec<(PathBuf, Clash)>, Ask: Ask) -> Result<HashMap<PathBuf, Taken>> {

	if Found.is_empty() {
		return Ok(HashMap::new());
	}
	let (Paths, Found): (Vec<PathBuf>, Vec<Clash>) = Found.into_iter().unzip();
	let Given = Ask(&Found).ok_or(Cancelled)?;
	Ok(Paths.into_iter().zip(Given).filter(|(_, A)| *A != Taken::KeepBoth).collect())

}

fn clashes(Dest: &Path, Entries: &[ArchiveEntry], only: &Only) -> Vec<(PathBuf, Clash)> {

	fn real(Dest: &Path, Dir: &Path, Seen: &mut HashMap<PathBuf, bool>) -> bool {

		if Dir.as_os_str().is_empty() {
			return true;
		}
		if let Some(&R) = Seen.get(Dir) {
			return R;
		}
		let R = real(Dest, Dir.parent().unwrap_or(Path::new("")), Seen) && is_folder(&Dest.join(Dir));
		Seen.insert(Dir.to_path_buf(), R);
		R

	}
	let mut Seen = HashMap::new();
	let mut names: HashMap<String, usize> = HashMap::new();
	for E in Entries {
		*names.entry(only_norm(&E.path)).or_default() += 1;
	}
	let mut Found = Vec::new();
	for E in Entries.iter().filter(|E| !E.is_dir && names[&only_norm(&E.path)] == 1) {
		let Ok(Some(Rel)) = sanitize(&E.path) else { continue };
		if !only.wants(&Rel) || !real(Dest, Rel.parent().unwrap_or(Path::new("")), &mut Seen) {
			continue;
		}
		let There = Dest.join(&Rel);
		if fs::symlink_metadata(&There).is_ok_and(|M| M.is_file()) {
			Found.push((Rel, Clash { name: E.path.clone(), size: E.size, modified_ms: E.modified_ms, there: There }));
		}
	}
	Found

}

fn clashes_under(From: &Path, To: &Path, Rel: &Path, Found: &mut Vec<(PathBuf, Clash)>) -> Result<()> {

	for (Src, IsDir) in children(From)? {
		let Name = Src.file_name().unwrap_or_default();
		let (Rel, There) = (Rel.join(Name), To.join(Name));
		let Ok(Old) = fs::symlink_metadata(&There) else { continue };
		if IsDir && Old.is_dir() {
			clashes_under(&Src, &There, &Rel, Found)?;
		} else if !IsDir && Old.is_file() {
			let New = fs::symlink_metadata(&Src)?;
			let Name = Rel.to_string_lossy().replace('\\', "/");
			Found.push((Rel, Clash { name: Name, size: New.len(), modified_ms: New.modified().map_or(0, mtime_ms), there: There }));
		}
	}
	Ok(())

}

fn renamed_as(Answer: Option<&Taken>, At: PathBuf) -> PathBuf {
	match Answer {
		Some(Taken::As(Name)) => match sanitize(Name) {
			Ok(Some(n)) if n.components().count() == 1 => At.with_file_name(n),
			_ => At,
		},
		_ => At,
	}
}

pub(crate) fn put_over(New: &Path, Old: &Path) -> Result<()> {

	#[cfg(windows)]
	if let Ok(M) = fs::symlink_metadata(Old)
		&& !M.is_symlink()
		&& let mut P = M.permissions()
		&& P.readonly()
	{
		P.set_readonly(false);
		let _ = fs::set_permissions(Old, P);
	}
	let mut Tries = 0;
	loop {
		match fs::rename(New, Old) {
			Err(E) if cfg!(windows) && matches!(E.raw_os_error(), Some(5 | 32)) && Tries < 10 => {
				Tries += 1;
				std::thread::sleep(std::time::Duration::from_millis(50));
			}
			R => return R.with_context(|| crate::tr::tr("Yazılamadı: {path}").replace("{path}", &Old.display().to_string())),
		}
	}

}

fn extract_aside(
	Archive: &Path,
	Into: &Path,
	Place: Place,
	Opts: &Options,
	Collision: &collision::CollisionFilter,
	Ask: Ask,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<(ExtractStats, PathBuf)> {

	fs::create_dir_all(Into).with_context(|| crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &Into.display().to_string()))?;
	let Work = loop {
		let Stamp = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_nanos());
		let W = Into.join(format!(".fw-extract-{}-{Stamp}", std::process::id()));
		match fs::create_dir(&W) {
			Ok(()) => break W,
			Err(E) if E.kind() == io::ErrorKind::AlreadyExists => continue,
			Err(E) => return Err(E).with_context(|| crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &W.display().to_string())),
		}
	};
	let Res = extract_with_plan(Archive, &Work, Opts, Collision, Progress, cancelled).and_then(|mut Stats| {
		let result = place_work(&Work, Archive, Into, Place, Ask, &mut Stats)?;
		Ok((Stats, result))
	});
	if Res.is_err() && fs::remove_dir(&Work).is_err() && Work.exists() {
		let _ = place_dir(&Work, &named_dir(Archive, Into), &mut 0);
	}
	Res

}

fn place_work(Work: &Path, Archive: &Path, Into: &Path, Place: Place, Ask: Ask, Stats: &mut ExtractStats) -> Result<PathBuf> {

	let Top = children(Work)?;
	let OneFolder = Top.len() == 1 && Top[0].1;
	let OneFile = Top.iter().filter(|(_, Dir)| !Dir).count() == 1 && Top.iter().all(|(P, Dir)| !Dir || children(P).is_ok_and(|C| C.is_empty()));
	let Named = Place == Place::Named || (Place == Place::Smart && !OneFolder && !OneFile);
	let Dest = if Named { own_dir(Archive, Into) } else { Into.to_path_buf() };
	let mut Found = Vec::new();
	if !Named || is_folder(&Dest) {
		clashes_under(Work, &Dest, Path::new(""), &mut Found)?;
	}
	let Taken: HashMap<PathBuf, Taken> = match answers(Found, Ask) {
		Ok(A) => A.into_iter().map(|(Rel, A)| (Dest.join(Rel), A)).collect(),
		Err(E) => {
			let _ = fs::remove_dir_all(Work);
			return Err(E);
		}
	};
	if Named && Taken.is_empty() {
		return place_dir(Work, &Dest, &mut Stats.renamed);
	}
	let mut Landed = Vec::new();
	let Placed = move_into(Work, &Dest, &Taken, &mut Stats.renamed, &mut Landed);
	let Out = recheck_links(&Dest, &Landed);
	Stats.files -= Out.min(Stats.files);
	Stats.skipped += Out;
	let Placed = Placed?;
	let _ = fs::remove_dir(Work);
	Ok(match Placed.as_slice() {
		[Folder] if Place == Place::Smart && OneFolder => Folder.clone(),
		_ => Dest,
	})

}

fn children(Dir: &Path) -> Result<Vec<(PathBuf, bool)>> {

	let read = || -> io::Result<Vec<(PathBuf, bool)>> { fs::read_dir(Dir)?.map(|E| E.and_then(|E| Ok((E.path(), E.file_type()?.is_dir())))).collect() };
	read().with_context(|| crate::tr::tr("Klasör okunamadı: {path}").replace("{path}", &Dir.display().to_string()))

}

fn move_into(From: &Path, To: &Path, Taken: &HashMap<PathBuf, Taken>, Renamed: &mut u64, Landed: &mut Vec<PathBuf>) -> Result<Vec<PathBuf>> {

	let mut Placed = Vec::new();
	for (Src, IsDir) in children(From)? {
		let Dst = To.join(Src.file_name().unwrap_or_default());
		let Answer = Taken.get(&Dst);
		let At = if Answer == Some(&Taken::Skip) {
			let _ = fs::remove_file(&Src);
			continue;
		} else if Answer == Some(&Taken::Replace) {
			put_over(&Src, &Dst)?;
			Dst
		} else if !IsDir {
			let Dst = renamed_as(Answer, Dst);
			let At = rename_free(&Src, &Dst, true).with_context(|| crate::tr::tr("Dosya oluşturulamadı: {path}").replace("{path}", &Dst.display().to_string()))?;
			*Renamed += u64::from(At != Dst);
			At
		} else if fs::symlink_metadata(&Dst).is_ok_and(|M| M.is_dir() && !M.file_type().is_symlink()) {
			move_into(&Src, &Dst, Taken, Renamed, Landed)?;
			let _ = fs::remove_dir(&Src);
			Placed.push(Dst);
			continue;
		} else {
			place_dir(&Src, &Dst, Renamed)?
		};
		Landed.push(At.clone());
		Placed.push(At);
	}
	Ok(Placed)

}

fn place_dir(From: &Path, To: &Path, Renamed: &mut u64) -> Result<PathBuf> {

	if let Ok(At) = rename_free(From, To, false) {
		return Ok(At);
	}
	let At = unique_path(To, false);
	fs::create_dir(&At).with_context(|| crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &At.display().to_string()))?;
	move_into(From, &At, &HashMap::new(), Renamed, &mut Vec::new())?;
	let _ = fs::remove_dir(From);
	Ok(At)

}

fn rename_free(From: &Path, To: &Path, KeepExt: bool) -> io::Result<PathBuf> {

	let mut Target = unique_path(To, KeepExt);
	loop {
		match rename_new(From, &Target) {
			Ok(()) => return Ok(Target),
			Err(E) if E.kind() == io::ErrorKind::AlreadyExists => {
				let Next = unique_path(To, KeepExt);
				if Next == Target {
					return Err(E);
				}
				Target = Next;
			}
			Err(E) => return Err(E),
		}
	}

}

#[cfg(windows)]
fn rename_new(From: &Path, To: &Path) -> io::Result<()> {

	use std::os::windows::ffi::OsStrExt;
	use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
	use windows::core::PCWSTR;
	let Wide = |P: &Path| -> Vec<u16> {
		let S: Vec<u16> = P.as_os_str().encode_wide().map(|C| if C == u16::from(b'/') { u16::from(b'\\') } else { C }).collect();
		let (Prefix, Skip) = if !P.is_absolute() || S.starts_with(&[92, 92, 63, 92]) {
			("", 0)
		} else if S.starts_with(&[92, 92]) {
			(r"\\?\UNC", 1)
		} else {
			(r"\\?\", 0)
		};
		Prefix.encode_utf16().chain(S[Skip..].iter().copied()).chain([0]).collect()
	};
	let (A, B) = (Wide(From), Wide(To));
	let mut Tries = 0;
	loop {
		match unsafe { MoveFileExW(PCWSTR(A.as_ptr()), PCWSTR(B.as_ptr()), MOVE_FILE_FLAGS(0)) } {
			Ok(()) => return Ok(()),
			Err(E) if E.code().0 & 0xFFFF == 32 && Tries < 10 => {
				Tries += 1;
				std::thread::sleep(std::time::Duration::from_millis(50));
			}
			Err(E) => return Err(io::Error::from_raw_os_error(E.code().0 & 0xFFFF)),
		}
	}

}

#[cfg(not(windows))]
fn rename_new(From: &Path, To: &Path) -> io::Result<()> {

	if fs::symlink_metadata(To).is_ok() {
		return Err(io::ErrorKind::AlreadyExists.into());
	}
	fs::rename(From, To)

}

fn extract_zip(
	Archive: &Path,
	Dest: &Path,
	Opts: &Options,
	Collision: &collision::CollisionFilter,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {

	if let Some(A) = own_zip(Archive, Opts) {
		if A.needs_password() {
			A.verify_password().map_err(own::map_err)?;
		}
		return own::extract(A, false, Dest, &Only::new(Opts), Collision, Progress, cancelled);
	}
	let mut Za = zip::ZipArchive::new(BufReader::new(open_source(Archive)?)).context(crate::tr::tr("Zip dosyası okunamadı"))?;
	let names = names::Names::of_zip(&mut Za);
	let mut Total = 0u64;
	let mut FirstEncrypted = None;
	for I in 0..Za.len() {
		let F = Za.by_index_raw(I).context(crate::tr::tr("Zip girdisi okunamadı"))?;
		sanitize(&names.name(F.name_raw(), F.name().context(crate::tr::tr("Zip girdi adı çözülemedi"))?))?;
		if F.encrypted() && !F.is_dir() && FirstEncrypted.is_none() {
			FirstEncrypted = Some(I);
		}
		Total += F.size();
	}
	let Pw = Opts.pw().map(|P| P.as_bytes());
	if let Some(I) = FirstEncrypted {
		let Some(Pw) = Pw else { return Err(PasswordError::Required.into()) };
		zip_open(&mut Za, I, Some(Pw))?;
	}
	let mut Ex = Extractor::new(Dest, Total, None, Progress, cancelled).only(Only::new(Opts)).collision(Collision.clone());
	for I in 0..Za.len() {
		let mut F = zip_open(&mut Za, I, Pw)?;
		let Name = names.name(F.name_raw(), F.name().context(crate::tr::tr("Zip girdi adı çözülemedi"))?).into_owned();
		let Some(Rel) = sanitize(&Name)? else { continue };
		let Encrypted = F.encrypted();
		let Mode = F.unix_mode().and_then(|M| links::mode_of(u64::from(M) << 16));
		let R = if F.is_symlink() {
			let Size = F.size();
			Ex.link(&Rel, &Name, Size, &mut F)
		} else if F.is_dir() {
			Ex.dir(&Rel, &Name, Some(I), Mode)
		} else {
			let Mt = zip_mtime(F.last_modified());
			Ex.file(&Rel, &Name, &mut F, Mt, Some(I), Mode)
		};
		if let Err(E) = R {
			return Err(if Encrypted && Ex.read_failed { PasswordError::Wrong.into() } else { E });
		}
	}
	Ex.finish()

}

fn own_archive(path: &Path, Opts: &Options) -> Result<Option<rarchive::Archive>> {
	match rarchive::Archive::open_with_password(path, Opts.pw()) {
		Ok(A) if A.can_extract() => Ok(Some(A)),
		Err(E @ (rarchive::Error::NeedPassword | rarchive::Error::BadPassword)) => Err(own::map_err(E)),
		_ => Ok(None),
	}
}

fn own_entries(A: &rarchive::Archive) -> Vec<ArchiveEntry> {

	let names = names::Names::of(A);
	A.entries()
		.iter()
		.map(|E| ArchiveEntry {
			path: names.of_entry(E),
			size: E.size,
			packed: E.packed_size,
			is_dir: E.is_dir,
			modified_ms: own::mtime(E).map_or(0, mtime_ms),
			encrypted: E.encrypted,
			is_link: E.is_link,
		})
		.collect()

}

fn own_zip(path: &Path, Opts: &Options) -> Option<rarchive::Archive> {
	rarchive::Archive::open_with_password(path, Opts.pw()).ok().filter(|A| A.can_extract())
}

fn zip_open<'a, R: Read + Seek>(
	Za: &'a mut zip::ZipArchive<R>,
	I: usize,
	Pw: Option<&[u8]>,
) -> Result<zip::read::ZipFile<'a, R>> {

	let Res = match Pw {
		Some(P) => Za.by_index_decrypt(I, P),
		None => Za.by_index(I),
	};
	Res.map_err(|E| match E {
		zip::result::ZipError::InvalidPassword => PasswordError::Wrong.into(),
		zip::result::ZipError::UnsupportedArchive(M) if M == zip::result::ZipError::PASSWORD_REQUIRED => {
			PasswordError::Required.into()
		}
		E => anyhow::Error::new(E).context(crate::tr::tr("Zip girdisi okunamadı")),
	})

}

fn extract_7z(
	Archive: &Path,
	Dest: &Path,
	Opts: &Options,
	Collision: &collision::CollisionFilter,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {

	if let Some(A) = own_archive(Archive, Opts)? {
		if A.needs_password() {
			A.verify_password().map_err(own::map_err)?;
		}
		return own::extract(A, false, Dest, &Only::new(Opts), Collision, Progress, cancelled);
	}
	let Ar = open_7z_archive(Archive, Opts)?;
	let Encrypted = sz_is_encrypted(&Ar);
	if Encrypted && Opts.pw().is_none() {
		return Err(PasswordError::Required.into());
	}
	let mut Reader = sevenz_rust2::ArchiveReader::from_archive(Ar, open_source(Archive)?, sz_password(Opts));
	let FileOrder: std::collections::HashMap<usize, usize> = Reader
		.archive()
		.files
		.iter()
		.enumerate()
		.map(|(I, E)| (E as *const _ as usize, I))
		.collect();
	let mut Total = 0u64;
	for E in &Reader.archive().files {
		sanitize(&E.name)?;
		if !E.is_directory {
			Total += E.size;
		}
	}
	let mut Ex = Extractor::new(Dest, Total, None, Progress, cancelled).only(Only::new(Opts)).collision(Collision.clone());
	let mut failure: Option<anyhow::Error> = None;
	let Res = Reader.for_each_entries(|E, R| {
		let mut Step = || -> Result<()> {
			if E.is_anti_item {
				return Ok(());
			}
			let Some(Rel) = sanitize(&E.name)? else { return Ok(()) };
			let Order = FileOrder.get(&(E as *const _ as usize)).copied();
			let Attributes = if E.has_windows_attributes { E.windows_attributes } else { 0 };
			let Mode = links::mode_of(Attributes.into());
			if Attributes & 0x400u32 != 0 {
				Ex.stats.skipped += 1;
			} else if cfg!(not(windows)) && links::is_link(Attributes.into()) {
				Ex.link(&Rel, &E.name, E.size, R)?;
			} else if E.is_directory {
				Ex.dir(&Rel, &E.name, Order, Mode)?;
			} else {
				Ex.file(&Rel, &E.name, R, nt_mtime(E), Order, Mode)?;
			}
			Ok(())
		};
		match Step() {
			Ok(()) => Ok(true),
			Err(err) => {
				failure = Some(err);
				Ok(false)
			}
		}
	});
	if let Some(E) = failure {
		return Err(if Encrypted && Ex.read_failed { PasswordError::Wrong.into() } else { E });
	}
	Res.map_err(|E| map_7z_pw(E, Opts))?;
	Ex.finish()

}

fn extract_tar(
	Kind: Kind,
	Archive: &Path,
	Dest: &Path,
	Opts: &Options,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {

	let Total = source_len(Archive)?;
	let Counter = Rc::new(Cell::new(0u64));
	let mut Ex = Extractor::new(Dest, Total, Some(Counter.clone()), Progress, cancelled).only(Only::new(Opts));
	let mut Ar = tar::Archive::new(open_stream(Kind, Archive, Counter)?);
	let Pw = parwrite::ParWriter::new(parwrite::threads());
	let Res = (|| -> Result<()> {
		for E in Ar.entries().context(crate::tr::tr("Tar okunamadı"))? {
			let mut E = E.context(crate::tr::tr("Tar girdisi okunamadı"))?;
			Pw.check()?;
			let Name = String::from_utf8_lossy(&E.path_bytes()).into_owned();
			let T = E.header().entry_type();
			let Mt = E.header().mtime().ok().and_then(tar_mtime);
			let Mode = E.header().mode().ok().filter(|_| cfg!(not(windows)));
			if T.is_dir() {
				if let Some(Rel) = sanitize(&Name)? {
					Ex.dir(&Rel, &Name, None, Mode)?;
				}
			} else if T.is_file() || T.is_contiguous() {
				let Some(Rel) = sanitize(&Name)? else { continue };
				let Size = E.header().size().unwrap_or(u64::MAX);
				if !Ex.only.wants(&Rel) {
					continue;
				}
				if Size <= parwrite::SMALL && !Ex.only.settle(&Rel, PathBuf::new()).1 {
					Ex.check_cancel()?;
					let mut Data = Vec::with_capacity(Size as usize);
					if let Err(Failure) = E.read_to_end(&mut Data) {
						Ex.read_failed = true;
						return Err(anyhow::Error::new(Failure).context(crate::tr::tr("Arşiv girdisi okunamadı: {name}").replace("{name}", &Name.to_string())));
					}
					Ex.written_all = Ex.written_all.saturating_add(Data.len() as u64);
					if Ex.written_all > Ex.max {
						return Err(too_big());
					}
					Ex.emit(&Name, false);
					Pw.submit(Dest.join(Ex.unlinked(&Rel, false)?), Data, Mt, Mode)?;
				} else {
					Ex.file(&Rel, &Name, &mut E, Mt, None, Mode)?;
				}
			} else if T.is_symlink() || T.is_hard_link() {
				let Some(Rel) = sanitize(&Name)? else { continue };
				let To = E.link_name_bytes().filter(|_| T.is_symlink()).unwrap_or_default();
				Ex.link(&Rel, &Name, To.len() as u64, &mut &To[..])?;
			}
		}
		Ok(())
	})();
	if Res.is_err() {
		Pw.abandon();
		drop(Pw);
		return Res.map(|_| Ex.stats);
	}
	let (Files, Bytes, Renamed) = Pw.finish()?;
	Ex.stats.files += Files;
	Ex.stats.bytes += Bytes;
	Ex.stats.renamed += Renamed;
	Ex.finish()

}

fn extract_single(
	Kind: Kind,
	Archive: &Path,
	Dest: &Path,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {

	let Meta = fs::metadata(Archive)?;
	let Counter = Rc::new(Cell::new(0u64));
	let mut Ex = Extractor::new(Dest, source_len(Archive)?, Some(Counter.clone()), Progress, cancelled);
	let mut S = open_stream(Kind, Archive, Counter)?;
	let Name = single_name(Archive);
	let Rel = sanitize(&Name)?.context(crate::tr::tr("Geçersiz dosya adı"))?;
	Ex.file(&Rel, &Name, &mut S, Meta.modified().ok(), None, None)?;
	Ex.emit("", true);
	Ok(Ex.stats)

}

struct Item {
	path: PathBuf,
	name: String,
	is_dir: bool,
	size: u64,
	mtime: Option<SystemTime>,
	mode: u32,
}

impl Item {
	fn is_link(&self) -> bool {
		self.mode & 0o170000 == 0o120000
	}

	fn open(&self) -> io::Result<Box<dyn Read>> {

		if self.is_link() {
			let To = fs::read_link(&self.path)?;
			return Ok(Box::new(io::Cursor::new(To.into_os_string().into_encoded_bytes())));
		}
		Ok(Box::new(File::open(&self.path)?))

	}
}

#[cfg(windows)]
fn is_reparse(M: &fs::Metadata) -> bool {
	M.file_attributes() & 0x400u32 != 0
}

#[cfg(not(windows))]
fn is_reparse(M: &fs::Metadata) -> bool {
	M.file_type().is_symlink()
}

#[cfg(windows)]
fn unix_mode(_: &fs::Metadata) -> u32 {
	0
}

#[cfg(not(windows))]
fn unix_mode(M: &fs::Metadata) -> u32 {
	std::os::unix::fs::MetadataExt::mode(M)
}

fn collect(Sources: &[PathBuf], Skip: &[PathBuf]) -> Result<Vec<Item>> {

	let mut items = Vec::new();
	let mut Used: HashSet<String> = HashSet::new();
	let SkipNames: Vec<_> = Skip.iter().filter_map(|P| P.file_name().map(|n| n.to_os_string())).collect();
	let SkipCanon: Vec<PathBuf> = Skip
		.iter()
		.filter_map(|P| Some(fs::canonicalize(P.parent()?).ok()?.join(P.file_name()?)))
		.collect();
	let IsSkipped = |P: &Path, M: &fs::Metadata| -> bool {
		if is_reparse(M) {
			return cfg!(windows);
		}
		let Some(n) = P.file_name() else { return false };
		if !SkipNames.iter().any(|S| S.eq_ignore_ascii_case(n)) {
			return false;
		}
		fs::canonicalize(P).map(|C| SkipCanon.iter().any(|S| S.as_os_str().eq_ignore_ascii_case(C.as_os_str()))).unwrap_or(false)
	};

	fn walk(Dir: &Path, Prefix: &str, items: &mut Vec<Item>, IsSkipped: &dyn Fn(&Path, &fs::Metadata) -> bool) -> Result<()> {

		let mut Children: Vec<_> = fs::read_dir(Dir)
			.and_then(|D| D.collect::<io::Result<_>>())
			.with_context(|| crate::tr::tr("Klasör okunamadı: {path}").replace("{path}", &Dir.display().to_string()))?;
		Children.sort_by_key(|E| E.file_name());
		for C in Children {
			let P = C.path();
			let M = match fs::symlink_metadata(&P) {
				Ok(M) => M,
				Err(E) if E.kind() == io::ErrorKind::NotFound => continue,
				Err(E) => return Err(E).with_context(|| crate::tr::tr("Okunamadı: {path}").replace("{path}", &P.display().to_string())),
			};
			if IsSkipped(&P, &M) {
				continue;
			}
			let Name = format!("{Prefix}/{}", C.file_name().to_string_lossy());
			if M.is_dir() {
				items.push(Item { path: P.clone(), name: Name.clone(), is_dir: true, size: 0, mtime: M.modified().ok(), mode: unix_mode(&M) });
				walk(&P, &Name, items, IsSkipped)?;
			} else if M.is_file() || is_reparse(&M) {
				items.push(Item { path: P, name: Name, is_dir: false, size: M.len(), mtime: M.modified().ok(), mode: unix_mode(&M) });
			}
		}
		Ok(())

	}

	for Src in Sources {
		let M = fs::symlink_metadata(Src).with_context(|| crate::tr::tr("Kaynak bulunamadı: {path}").replace("{path}", &Src.display().to_string()))?;
		if IsSkipped(Src, &M) {
			continue;
		}
		let Base = Src.file_name().map(|n| n.to_string_lossy().into_owned()).context(crate::tr::tr("Geçersiz kaynak yolu"))?;
		let mut Name = Base.clone();
		let mut n = 2;
		while !Used.insert(Name.to_lowercase()) {
			let (Stem, Ext) = split_name(&Base);
			Name = format!("{Stem} ({n}){Ext}");
			n += 1;
		}
		if M.is_dir() {
			items.push(Item { path: Src.clone(), name: Name.clone(), is_dir: true, size: 0, mtime: M.modified().ok(), mode: unix_mode(&M) });
			walk(Src, &Name, &mut items, &IsSkipped)?;
		} else if M.is_file() || is_reparse(&M) {
			items.push(Item { path: Src.clone(), name: Name, is_dir: false, size: M.len(), mtime: M.modified().ok(), mode: unix_mode(&M) });
		}
	}
	Ok(items)

}

struct CompressCtx<'a> {
	progress: &'a mut dyn FnMut(Progress),
	cancelled: &'a dyn Fn() -> bool,
	done: u64,
	total: u64,
	last_emit: u64,
	was_cancelled: bool,
	current: String,
}

impl CompressCtx<'_> {
	fn emit(&mut self, Force: bool) {
		if Force || self.done.saturating_sub(self.last_emit) >= 128 * 1024 || self.done >= self.total {
			self.last_emit = self.done;
			(self.progress)(Progress { done_bytes: self.done, total_bytes: self.total, current: self.current.clone() });
		}
	}
}

struct Feed<'a, 'b> {
	file: Box<dyn Read>,
	ctx: &'a mut CompressCtx<'b>,
}

impl Read for Feed<'_, '_> {
	fn read(&mut self, Buf: &mut [u8]) -> io::Result<usize> {

		if (self.ctx.cancelled)() {
			self.ctx.was_cancelled = true;
			return Err(io::Error::other("iptal"));
		}
		let n = self.file.read(Buf)?;
		self.ctx.done += n as u64;
		self.ctx.emit(false);
		Ok(n)

	}
}

fn zstd_level(Level: u32) -> i32 {
	[1, 3, 5, 7, 9, 11, 13, 15, 17, 19][Level.min(9) as usize]
}

fn zstd_encoder<W: Write>(Out: W, Level: u32) -> io::Result<zstd::Encoder<'static, W>> {

	let mut Enc = zstd::Encoder::new(Out, zstd_level(Level))?;
	let _ = Enc.long_distance_matching(Level >= 7);
	let _ = Enc.multithread(std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16) as u32);
	Ok(Enc)

}

pub fn compress(
	Sources: &[PathBuf],
	DestArchive: &Path,
	Format: Format,
	Level: u32,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<CompressStats> {
	compress_with(Sources, DestArchive, Format, Level, &CompressOptions::default(), Progress, cancelled)
}

pub fn convert(
	Archive: &Path,
	Format: Format,
	Level: u32,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<PathBuf> {
	convert::convert(Archive, Format, Level, Progress, cancelled)
}

pub fn compress_with(
	Sources: &[PathBuf],
	DestArchive: &Path,
	Format: Format,
	Level: u32,
	Opts: &CompressOptions,
	Progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<CompressStats> {

	if Sources.is_empty() {
		bail!(crate::tr::tr("Sıkıştırılacak öğe yok"));
	}
	let Password = Opts.password.as_deref().filter(|P| !P.is_empty());
	if Password.is_some() && !Format.encrypts() {
		bail!(crate::tr::tr("Bu biçim parolayı desteklemiyor"));
	}
	let Level = Level.min(9);
	let Volume = Opts.volume_size.filter(|V| *V > 0);
	let FinalPath = match Volume {
		Some(_) => unique_split_path(DestArchive),
		None => unique_path(DestArchive, true),
	};
	let PartPath = {
		let mut S = FinalPath.clone().into_os_string();
		S.push(".part");
		PathBuf::from(S)
	};
	if let Some(Parent) = FinalPath.parent().filter(|P| !P.as_os_str().is_empty()) {
		fs::create_dir_all(Parent)?;
	}
	if Volume.is_some() {
		volume::remove_leftover_parts(&FinalPath);
	}
	let items = collect(Sources, &[FinalPath.clone(), PartPath.clone()])?;
	let Total: u64 = items.iter().map(|I| I.size).sum();
	let mut ctx = CompressCtx { progress: Progress, cancelled, done: 0, total: Total, last_emit: 0, was_cancelled: false, current: String::new() };

	let mut Part = match Volume {
		Some(V) => Part::Split(volume::VolumeWriter::new(&FinalPath, V)?),
		None => Part::One(create_part(&PartPath).with_context(|| crate::tr::tr("Oluşturulamadı: {path}").replace("{path}", &PartPath.display().to_string()))?, PartPath.clone()),
	};
	let Res = match Format {
		Format::Zip => write_zip(&items, &mut Part, Level, Password, &mut ctx),
		Format::SevenZ => write_7z(&items, &mut Part, Level, Password, Opts.dict_size, &mut ctx),
		Format::TarZst => write_tar_zst(&items, &mut Part, Level, &mut ctx),
		Format::Tar => write_tar(&items, &mut Part, &mut ctx),
		Format::TarGz => write_tar_gz(&items, &mut Part, Level, &mut ctx),
	};
	match Res {
		Ok(()) => {
			let (path, ArchiveBytes) = match Part {
				Part::One(file, _) => {
					drop(file);
					let ArchiveBytes = fs::metadata(&PartPath).map(|M| M.len()).unwrap_or(0);
					fs::rename(&PartPath, &FinalPath).with_context(|| crate::tr::tr("Arşiv kaydedilemedi: {path}").replace("{path}", &FinalPath.display().to_string()))?;
					(FinalPath.clone(), ArchiveBytes)
				}
				Part::Split(Parts) => {
					let ArchiveBytes = Parts.len();
					(Parts.finish()?, ArchiveBytes)
				}
			};
			ctx.emit(true);
			Ok(CompressStats {
				path,
				files: items.iter().filter(|I| !I.is_dir).count() as u64,
				dirs: items.iter().filter(|I| I.is_dir).count() as u64,
				bytes: Total,
				archive_bytes: ArchiveBytes,
			})
		}
		Err(E) => {
			match Part {
				Part::One(file, _) => {
					drop(file);
					let _ = fs::remove_file(&PartPath);
				}
				Part::Split(Parts) => Parts.discard(),
			}
			if ctx.was_cancelled || (ctx.cancelled)() { Err(Cancelled.into()) } else { Err(E) }
		}
	}

}

fn unique_split_path(P: &Path) -> PathBuf {

	let First = |P: &Path| {
		let mut S = P.as_os_str().to_os_string();
		S.push(".001");
		PathBuf::from(S)
	};
	let Free = |P: &Path| fs::symlink_metadata(P).is_err() && fs::symlink_metadata(First(P)).is_err();
	if Free(P) {
		return P.to_path_buf();
	}
	let Name = P.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	let (Stem, Ext) = split_name(&Name);
	let Dir = P.parent().unwrap_or(Path::new(""));
	(2..100_000u32).map(|n| Dir.join(format!("{Stem} ({n}){Ext}"))).find(|C| Free(C)).unwrap_or_else(|| P.to_path_buf())

}

fn feed<'a, 'b>(item: &Item, ctx: &'a mut CompressCtx<'b>) -> Result<Feed<'a, 'b>> {

	ctx.current = item.name.clone();
	ctx.emit(true);
	let file = item.open().with_context(|| crate::tr::tr("Dosya açılamadı: {path}").replace("{path}", &item.path.display().to_string()))?;
	Ok(Feed { file, ctx })

}

fn zip_options(item: &Item, Level: u32) -> zip::write::SimpleFileOptions {

	use zip::write::SimpleFileOptions;
	let Level = if item.is_link() { 0 } else { Level };
	let Method = if Level == 0 { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
	let mut Opts = SimpleFileOptions::default().compression_method(Method);
	if Level > 0 {
		Opts = Opts.compression_level(Some(Level as i64));
	}
	if let Some(Dt) = item.mtime.and_then(timeconv::systemtime_to_local_fields).and_then(|(Y, Mo, D, H, Mi, S)| {
		zip::DateTime::from_date_and_time(Y, Mo, D, H, Mi, S).ok()
	}) {
		Opts = Opts.last_modified_time(Dt);
	}
	if !item.is_dir {
		Opts = Opts.large_file(item.size >= 0xFFFF_0000);
	}
	if item.mode != 0 {
		Opts = Opts.external_attributes((item.mode & 0o170777) << 16);
	}
	Opts

}

fn zip_put<W: Write + Seek>(
	Zw: &mut zip::ZipWriter<W>,
	item: &Item,
	Level: u32,
	Password: Option<&str>,
	ctx: &mut CompressCtx,
) -> Result<()> {

	if (ctx.cancelled)() {
		ctx.was_cancelled = true;
		bail!("iptal");
	}
	let Opts = zip_options(item, Level);
	if item.is_dir {
		Zw.add_directory(item.name.clone(), Opts)?;
	} else {
		if let Some(Pw) = Password {
			let Opts = Opts.with_aes_encryption(zip::AesMode::Aes256, Pw);
			Zw.start_file(item.name.clone(), Opts)?;
		} else {
			Zw.start_file(item.name.clone(), Opts)?;
		}
		let Src = feed(item, ctx)?;
		io::copy(&mut BufReader::with_capacity(CHUNK, Src), Zw)
			.with_context(|| format!("Eklenemedi: {}", item.path.display()))?;
	}
	Ok(())

}

fn write_zip(items: &[Item], Part: &mut Part, Level: u32, Password: Option<&str>, ctx: &mut CompressCtx) -> Result<()> {
	match Password {
		None => zipwrite::write(items, Part, Level, ctx, false),
		Some(Pw) => zipwrite::write_aes(items, Part, Level, Pw, ctx),
	}
}

fn sz_content_methods(Level: u32, Password: Option<&str>) -> Vec<sevenz_rust2::EncoderConfiguration> {
	sz_content_methods_mt(Level, Password, false, None)
}

fn sz_content_methods_mt(Level: u32, Password: Option<&str>, Mt: bool, Dict: Option<u64>) -> Vec<sevenz_rust2::EncoderConfiguration> {

	use sevenz_rust2::{EncoderConfiguration, EncoderMethod, encoder_options::*};
	let Cfg = if Level == 0 {
		EncoderConfiguration::new(EncoderMethod::COPY)
	} else {
		let Dict = Dict.map(|D| D.clamp(DICT_MIN, DICT_MAX));
		let mut Opts = match sz_threads(Level, Dict) {
			(T, Chunk) if Mt && T > 1 => Lzma2Options::from_level_mt(Level, T, Chunk),
			_ => Lzma2Options::from_level(Level),
		};
		if let Some(D) = Dict {
			Opts.set_dictionary_size(D as u32);
		}
		EncoderConfiguration::new(EncoderMethod::LZMA2).with_options(EncoderOptions::Lzma2(Opts))
	};
	match Password {
		Some(Pw) => vec![AesEncoderOptions::new(Pw.into()).into(), Cfg],
		None => vec![Cfg],
	}

}

fn sz_entry(item: &Item) -> sevenz_rust2::ArchiveEntry {

	use sevenz_rust2::{ArchiveEntry, NtTime};
	let mut E;
	if item.is_link() {
		E = ArchiveEntry::new_file(&item.name);
		if let Some(T) = item.mtime.and_then(|T| NtTime::try_from(T).ok()) {
			(E.last_modified_date, E.has_last_modified_date) = (T, true);
		}
	} else {
		E = ArchiveEntry::from_path(&item.path, item.name.clone());
	}
	if item.mode != 0 {
		E.has_windows_attributes = true;
		E.windows_attributes = (item.mode << 16) | 0x8000 | if item.is_dir { 0x10 } else { 0x20 };
	}
	E

}

fn sz_put<W: Write + Seek>(Sw: &mut sevenz_rust2::ArchiveWriter<W>, item: &Item, ctx: &mut CompressCtx) -> Result<()> {

	if (ctx.cancelled)() {
		ctx.was_cancelled = true;
		bail!("iptal");
	}
	let Entry = sz_entry(item);
	if item.is_dir {
		Sw.push_archive_entry::<&[u8]>(Entry, None).map_err(|E| anyhow::Error::new(E).context("7z'ye eklenemedi"))?;
	} else {
		let Src = feed(item, ctx)?;
		Sw.push_archive_entry(Entry, Some(Src))
			.map_err(|E| anyhow::Error::new(E).context(format!("7z'ye eklenemedi: {}", item.path.display())))?;
	}
	Ok(())

}

struct LazySource<'a, 'b> {
	item: &'a Item,
	file: Option<Box<dyn Read>>,
	finished: bool,
	ctx: &'a std::cell::RefCell<&'a mut CompressCtx<'b>>,
}

impl Read for LazySource<'_, '_> {
	fn read(&mut self, Buf: &mut [u8]) -> io::Result<usize> {

		if self.finished {
			return Ok(0);
		}
		{
			let mut C = self.ctx.borrow_mut();
			if (C.cancelled)() {
				C.was_cancelled = true;
				return Err(io::Error::new(io::ErrorKind::Interrupted, "iptal"));
			}
		}
		if self.file.is_none() {
			let path = &self.item.path;
			let F = self.item.open().map_err(|E| io::Error::new(E.kind(), crate::tr::tr("Dosya açılamadı: {path}: {error}").replace("{path}", &path.display().to_string()).replace("{error}", &E.to_string())))?;
			self.file = Some(F);
			self.ctx.borrow_mut().current = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
		}
		let n = self.file.as_mut().unwrap().read(Buf)?;
		if n == 0 {
			self.file = None;
			self.finished = true;
		}
		let mut C = self.ctx.borrow_mut();
		C.done += n as u64;
		C.emit(false);
		Ok(n)

	}
}

fn sz_threads(Level: u32, Dict: Option<u64>) -> (u32, u64) {

	let Dict: u64 = Dict.unwrap_or([1 << 18, 1 << 20, 1 << 21, 1 << 22, 1 << 22, 1 << 23, 1 << 23, 1 << 24, 1 << 25, 1 << 26][Level.min(9) as usize]);
	let Chunk = (Dict * 4).max(32 << 20);
	let PerThread = Dict * 11 + Chunk;
	let Cores = std::thread::available_parallelism().map_or(4, |n| n.get()) as u64;
	let Threads = Cores.min((1u64 << 30) / PerThread).clamp(1, 32);
	(Threads as u32, Chunk)

}

pub const DICT_MIN: u64 = 64 << 10;
pub const DICT_MAX: u64 = 1 << 30;

const SOLID_BLOCK: u64 = 1 << 30;

pub(crate) fn create_part(Part: &Path) -> std::io::Result<File> {

	let _ = fs::remove_file(Part);
	fs::OpenOptions::new().write(true).create_new(true).open(Part)

}

pub(crate) enum Part {
	One(File, PathBuf),
	Split(volume::VolumeWriter),
}

impl Part {
	pub(crate) fn path(&self) -> &Path {
		match self {
			Part::One(_, path) => path,
			Part::Split(V) => V.path(),
		}
	}
}

impl Write for Part {
	fn write(&mut self, Buf: &[u8]) -> io::Result<usize> {
		match self {
			Part::One(F, _) => F.write(Buf),
			Part::Split(V) => V.write(Buf),
		}
	}

	fn flush(&mut self) -> io::Result<()> {
		match self {
			Part::One(F, _) => F.flush(),
			Part::Split(V) => V.flush(),
		}
	}
}

impl Seek for Part {
	fn seek(&mut self, From: SeekFrom) -> io::Result<u64> {
		match self {
			Part::One(F, _) => F.seek(From),
			Part::Split(V) => V.seek(From),
		}
	}
}

struct CancelOnWrite<'a> {
	inner: &'a mut Part,
	cancelled: &'a dyn Fn() -> bool,
}

impl Write for CancelOnWrite<'_> {
	fn write(&mut self, Buf: &[u8]) -> io::Result<usize> {

		if (self.cancelled)() {
			return Err(io::Error::other("iptal"));
		}
		self.inner.write(Buf)

	}
	fn flush(&mut self) -> io::Result<()> {
		self.inner.flush()
	}
}

impl Seek for CancelOnWrite<'_> {
	fn seek(&mut self, Pos: io::SeekFrom) -> io::Result<u64> {
		self.inner.seek(Pos)
	}
}

fn write_7z(items: &[Item], Part: &mut Part, Level: u32, Password: Option<&str>, Dict: Option<u64>, ctx: &mut CompressCtx) -> Result<()> {

	use sevenz_rust2::{ArchiveEntry, SourceReader};
	let cancelled = ctx.cancelled;
	let Out = CancelOnWrite { inner: Part, cancelled };
	let mut Sw = sevenz_rust2::ArchiveWriter::new(Out).map_err(|E| anyhow::Error::new(E).context(crate::tr::tr("7z oluşturulamadı")))?;
	Sw.set_content_methods(sz_content_methods_mt(Level, Password, true, Dict));
	for item in items.iter().filter(|I| I.is_dir || I.size == 0 && !I.is_link()) {
		if (ctx.cancelled)() {
			ctx.was_cancelled = true;
			bail!("iptal");
		}
		Sw.push_archive_entry::<&[u8]>(sz_entry(item), None).map_err(|E| anyhow::Error::new(E).context("7z'ye eklenemedi"))?;
	}
	let Files: Vec<&Item> = items.iter().filter(|I| !I.is_dir && (I.size > 0 || I.is_link())).collect();
	let cell = std::cell::RefCell::new(ctx);
	let mut Start = 0;
	while Start < Files.len() {
		let mut End = Start;
		let mut Bytes = 0u64;
		while End < Files.len() && (End == Start || Bytes + Files[End].size <= SOLID_BLOCK) {
			Bytes += Files[End].size;
			End += 1;
		}
		let Block = &Files[Start..End];
		let Entries: Vec<ArchiveEntry> = Block.iter().map(|I| sz_entry(I)).collect();
		let Readers: Vec<SourceReader<LazySource>> =
			Block.iter().map(|I| SourceReader::new(LazySource { item: I, file: None, finished: false, ctx: &cell })).collect();
		let R = Sw.push_archive_entries(Entries, Readers);
		if cell.borrow().was_cancelled {
			bail!("iptal");
		}
		R.map_err(|E| anyhow::Error::new(E).context("7z'ye eklenemedi"))?;
		Start = End;
	}
	let Finished = Sw.finish();
	if cancelled() {
		cell.borrow_mut().was_cancelled = true;
		bail!("iptal");
	}
	Finished?.flush()?;
	Ok(())

}

fn tar_put<W: Write>(Tb: &mut tar::Builder<W>, item: &Item, ctx: &mut CompressCtx) -> Result<()> {

	if (ctx.cancelled)() {
		ctx.was_cancelled = true;
		bail!("iptal");
	}
	let Failed = || crate::tr::tr("Okunamadı: {path}").replace("{path}", &item.path.display().to_string());
	let Meta = fs::symlink_metadata(&item.path).with_context(Failed)?;
	let mut H = tar::Header::new_gnu();
	H.set_metadata(&Meta);
	if item.is_dir {
		H.set_entry_type(tar::EntryType::Directory);
		H.set_size(0);
		Tb.append_data(&mut H, format!("{}/", item.name), io::empty())?;
	} else if item.is_link() {
		Tb.append_link(&mut H, &item.name, fs::read_link(&item.path).with_context(Failed)?)?;
		ctx.done += item.size;
	} else {
		H.set_entry_type(tar::EntryType::Regular);
		H.set_size(item.size);
		let Src = feed(item, ctx)?;
		Tb.append_data(&mut H, &item.name, BufReader::with_capacity(CHUNK, Src))
			.with_context(|| format!("Eklenemedi: {}", item.path.display()))?;
	}
	Ok(())

}

fn write_tar_zst(items: &[Item], Part: &mut Part, Level: u32, ctx: &mut CompressCtx) -> Result<()> {

	let mut Tb = tar::Builder::new(zstd_encoder(BufWriter::with_capacity(CHUNK, Part), Level)?);
	for item in items {
		tar_put(&mut Tb, item, ctx)?;
	}
	let Enc = Tb.into_inner()?;
	Enc.finish()?.flush()?;
	Ok(())

}

fn write_tar(items: &[Item], Part: &mut Part, ctx: &mut CompressCtx) -> Result<()> {

	let mut Tb = tar::Builder::new(BufWriter::with_capacity(CHUNK, Part));
	for item in items {
		tar_put(&mut Tb, item, ctx)?;
	}
	Tb.into_inner()?.flush()?;
	Ok(())

}

fn write_tar_gz(items: &[Item], Part: &mut Part, Level: u32, ctx: &mut CompressCtx) -> Result<()> {

	let Enc = pardeflate::ParGz::new(BufWriter::with_capacity(CHUNK, Part), Level.min(9))?;
	let mut Tb = tar::Builder::new(Enc);
	for item in items {
		tar_put(&mut Tb, item, ctx)?;
	}
	Tb.into_inner()?.finish()?.flush()?;
	Ok(())

}

#[cfg(test)]
mod tests {
	#[test]
	fn numbered_tar_downloads_keep_the_compressed_tar_format() {

		assert_eq!(kind_of_name("project.tar (1).gz"), Some(Kind::TarGz));
		assert_eq!(kind_of_name("project.tar (12).xz"), Some(Kind::TarXz));
		assert_eq!(kind_of_name("project.tar (2).zst"), Some(Kind::TarZst));
		assert_eq!(kind_of_name("project.tar (3).bz2"), Some(Kind::TarBz2));
		assert_eq!(kind_of_name("notes (1).gz"), Some(Kind::Gz));
		assert_eq!(kind_of_name("project.tar (draft).gz"), Some(Kind::Gz));

	}

	#[test]
	fn the_part_file_never_writes_through_a_link_put_at_its_name() {

		let Dir = std::env::temp_dir().join(format!("fw-part-link-{}", std::process::id()));
		let _ = fs::remove_dir_all(&Dir);
		fs::create_dir_all(&Dir).unwrap();
		let Victim = Dir.join("victim.txt");
		fs::write(&Victim, b"keep me").unwrap();
		let Part = Dir.join("a.zip.part");
		#[cfg(windows)]
		let Linked = std::os::windows::fs::symlink_file(&Victim, &Part).is_ok();
		#[cfg(unix)]
		let Linked = std::os::unix::fs::symlink(&Victim, &Part).is_ok();
		if Linked {
			let mut F = create_part(&Part).unwrap();
			std::io::Write::write_all(&mut F, b"archive").unwrap();
			drop(F);
			assert_eq!(fs::read(&Victim).unwrap(), b"keep me", "the link's target is untouched");
			assert!(!fs::symlink_metadata(&Part).unwrap().file_type().is_symlink(), "the part file is a file of its own");
		}
		fs::write(Dir.join("taken"), b"x").unwrap();
		assert!(fs::OpenOptions::new().write(true).create_new(true).open(Dir.join("taken")).is_err());
		let _ = fs::remove_dir_all(&Dir);

	}

	fn ent(path: &str, IsDir: bool) -> ArchiveEntry {
		ArchiveEntry { path: path.into(), size: 1, packed: 0, is_dir: IsDir, modified_ms: 0, encrypted: false, is_link: false }
	}

	#[test]
	fn smart_extraction_wraps_only_loose_members() {

		let One = [ent("photos/", true), ent("photos/a.jpg", false), ent("photos/sub/b.jpg", false)];
		assert_eq!(single_root(&One).as_deref(), Some("photos"));
		assert_eq!(single_root(&[ent(r"Photos\a.jpg", false), ent(r"photos\b.jpg", false)]).as_deref(), Some("Photos"));
		assert_eq!(single_root(&[ent("a.txt", false), ent("b/c.txt", false)]), None);
		assert_eq!(single_root(&[ent("a.txt", false)]), None);
		assert_eq!(single_root(&[]), None);

		let Dir = std::env::temp_dir().join(format!("fw-smart-{}", std::process::id()));
		let _ = fs::create_dir_all(&Dir);
		let Arc = Dir.join("stuff.tar.gz");
		assert_eq!(smart_dest(&Arc, &Dir, &One), (Dir.clone(), Dir.join("photos")));
		assert_eq!(smart_dest(&Arc, &Dir, &[ent("a.txt", false)]), (Dir.clone(), Dir.clone()));
		let Loose = [ent("a.txt", false), ent("b.txt", false)];
		assert_eq!(smart_dest(&Arc, &Dir, &Loose), (Dir.join("stuff"), Dir.join("stuff")));
		fs::create_dir_all(Dir.join("stuff")).unwrap();
		assert_eq!(smart_dest(&Arc, &Dir, &Loose).0, Dir.join("stuff (2)"));
		let _ = fs::remove_dir_all(&Dir);

	}

	fn tgz(path: &Path, Members: &[&str]) {

		let mut Tb = tar::Builder::new(flate2::write::GzEncoder::new(File::create(path).unwrap(), flate2::Compression::fast()));
		for M in Members {
			let Dir = M.ends_with('/');
			let Data = if Dir { &b""[..] } else { M.as_bytes() };
			let mut H = tar::Header::new_gnu();
			H.as_old_mut().name[..M.len()].copy_from_slice(M.as_bytes());
			H.set_entry_type(if Dir { tar::EntryType::Directory } else { tar::EntryType::Regular });
			H.set_size(Data.len() as u64);
			H.set_mode(0o644);
			H.set_cksum();
			Tb.append(&H, Data).unwrap();
		}
		Tb.into_inner().unwrap().finish().unwrap();

	}

	fn tree(D: &Path) -> Vec<(String, Option<Vec<u8>>)> {

		fn walk(Root: &Path, D: &Path, Out: &mut Vec<(String, Option<Vec<u8>>)>) {
			for E in fs::read_dir(D).unwrap().flatten() {
				let P = E.path();
				let Rel = P.strip_prefix(Root).unwrap().to_string_lossy().replace('\\', "/");
				let M = fs::symlink_metadata(&P).unwrap();
				if M.file_type().is_symlink() {
					Out.push((Rel + " (link)", None));
				} else if M.is_dir() {
					Out.push((Rel.clone() + "/", None));
					walk(Root, &P, Out);
				} else {
					Out.push((Rel, Some(fs::read(&P).unwrap())));
				}
			}
		}
		let mut Out = Vec::new();
		walk(D, D, &mut Out);
		Out.sort();
		Out

	}

	fn junction(Link: &Path, Target: &Path) -> bool {

		#[cfg(windows)]
		let Made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(Link).arg(Target).output().is_ok_and(|O| O.status.success());
		#[cfg(unix)]
		let Made = std::os::unix::fs::symlink(Target, Link).is_ok();
		Made

	}

	#[test]
	fn a_smart_tar_extraction_ends_where_its_listing_put_it() {

		let Layouts: [&[&str]; 7] = [
			&["proje/", "proje/a.txt", "proje/sub/b.txt"],
			&["proje/a.txt", "proje/sub/b.txt"],
			&["a.txt", "b/c.txt"],
			&["only.txt"],
			&["e/", "only.txt"],
			&[],
			&["./", "./a.txt", "./b.txt"],
		];
		let Base = tmp("smart-tar");
		for (I, Members) in Layouts.iter().enumerate() {
			let Arch = Base.join(format!("stuff{I}.tar.gz"));
			tgz(&Arch, Members);
			for Pass in ["empty", "taken", "link"] {
				let (Old, New, Outside) = (Base.join(format!("{I}-{Pass}-old")), Base.join(format!("{I}-{Pass}-new")), Base.join(format!("{I}-{Pass}-outside")));
				fs::create_dir_all(&Outside).unwrap();
				for D in [&Old, &New] {
					fs::create_dir_all(D).unwrap();
					if Pass == "taken" {
						fs::create_dir_all(D.join("proje")).unwrap();
						fs::write(D.join("proje/a.txt"), b"old").unwrap();
						fs::create_dir_all(D.join(format!("stuff{I}"))).unwrap();
						fs::write(D.join("only.txt"), b"old").unwrap();
					} else if Pass == "link" {
						assert!(junction(&D.join("proje"), &Outside), "the link could be made");
					}
				}
				let (Dest, Was) = smart_dest(&Arch, &Old, &list(&Arch).unwrap());
				extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap();
				let (_, Is) = extract_smart_with(&Arch, &New, &Options::default(), &mut |_| {}, &|| false).unwrap();
				let What = format!("{Members:?}, {Pass}");
				assert_eq!(tree(&Old), tree(&New), "{What}");
				assert_eq!(fs::read_dir(&Outside).unwrap().count(), 0, "{What}: nothing went through the link");
				let (Was, Is) = (Was.strip_prefix(&Old).unwrap().to_path_buf(), Is.strip_prefix(&New).unwrap().to_path_buf());
				if Pass == "link" && Was == Path::new("proje") {
					assert_eq!(Is, Path::new("proje (2)"), "{What}");
				} else {
					assert_eq!(Was, Is, "{What}");
				}
			}
		}
		if cfg!(windows) {
			let Case = Base.join("case.tar.gz");
			tgz(&Case, &["Proje/a.txt", "proje/b.txt"]);
			let Into = Base.join("case");
			let (_, Is) = extract_smart_with(&Case, &Into, &Options::default(), &mut |_| {}, &|| false).unwrap();
			assert_eq!(children(&Into).unwrap().len(), 1);
			assert!(Is.join("a.txt").is_file() && Is.join("b.txt").is_file(), "{}", Is.display());
		}
		let Into = Base.join("file-in-the-way");
		fs::create_dir_all(&Into).unwrap();
		fs::write(Into.join("proje"), b"a file").unwrap();
		let (_, Is) = extract_smart_with(&Base.join("stuff0.tar.gz"), &Into, &Options::default(), &mut |_| {}, &|| false).unwrap();
		assert_eq!(Is, Into.join("proje (2)"));
		assert_eq!(fs::read(Into.join("proje (2)/sub/b.txt")).unwrap(), b"proje/sub/b.txt");
		let Zip = Base.join("z.zip");
		{
			let mut Zw = zip::ZipWriter::new(File::create(&Zip).unwrap());
			Zw.start_file("proje/a.txt", zip::write::SimpleFileOptions::default()).unwrap();
			Zw.write_all(b"z").unwrap();
			Zw.finish().unwrap();
		}
		let Gz = Base.join("not.txt.gz");
		{
			let mut E = flate2::write::GzEncoder::new(File::create(&Gz).unwrap(), flate2::Compression::default());
			E.write_all(b"gz").unwrap();
			E.finish().unwrap();
		}
		let Into = Base.join("others");
		assert_eq!(extract_smart_with(&Zip, &Into, &Options::default(), &mut |_| {}, &|| false).unwrap().1, Into.join("proje"));
		assert_eq!(extract_smart_with(&Gz, &Into, &Options::default(), &mut |_| {}, &|| false).unwrap().1, Into);
		assert_eq!(fs::read(Into.join("not.txt")).unwrap(), b"gz");
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_stopped_smart_tar_extraction_keeps_what_it_wrote_and_no_work_folder() {

		let Base = tmp("smart-tar-stop");
		let Arch = Base.join("big.tar.gz");
		let Data = vec![7u8; parwrite::SMALL as usize + 1];
		{
			let mut Tb = tar::Builder::new(flate2::write::GzEncoder::new(File::create(&Arch).unwrap(), flate2::Compression::fast()));
			for Name in ["proje/one.bin", "proje/two.bin", "proje/three.bin"] {
				let mut H = tar::Header::new_gnu();
				H.set_size(Data.len() as u64);
				H.set_mode(0o644);
				Tb.append_data(&mut H, Name, &Data[..]).unwrap();
			}
			Tb.into_inner().unwrap().finish().unwrap();
		}
		let WorkLeft = |D: &Path| fs::read_dir(D).unwrap().flatten().any(|E| E.file_name().to_string_lossy().starts_with(".fw-extract"));
		let Into = Base.join("cancel");
		let Stop = Cell::new(false);
		let Failure = extract_smart_with(&Arch, &Into, &Options::default(), &mut |P| Stop.set(Stop.get() || P.current.ends_with("two.bin")), &|| Stop.get()).unwrap_err();
		assert!(Failure.downcast_ref::<Cancelled>().is_some(), "{Failure:#}");
		assert!(!WorkLeft(&Into));
		assert_eq!(fs::read(Into.join("big/proje/one.bin")).unwrap(), Data);
		assert!(!Into.join("big/proje/two.bin").exists());
		let Into = Base.join("at-once");
		assert!(extract_smart_with(&Arch, &Into, &Options::default(), &mut |_| {}, &|| true).is_err());
		assert_eq!(fs::read_dir(&Into).unwrap().count(), 0);
		let Bytes = fs::read(&Arch).unwrap();
		let Cut = Base.join("cut.tar.gz");
		fs::write(&Cut, &Bytes[..Bytes.len() / 2]).unwrap();
		let Into = Base.join("cut");
		let Failure = extract_smart_with(&Cut, &Into, &Options::default(), &mut |_| {}, &|| false).unwrap_err();
		assert!(Failure.downcast_ref::<Cancelled>().is_none(), "{Failure:#}");
		assert!(!WorkLeft(&Into));
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn taken_names_are_asked_about_and_the_answers_hold() {

		let Base = tmp("asking");
		let Src = Base.join("proje");
		fs::create_dir_all(Src.join("sub")).unwrap();
		for F in ["a.txt", "b.txt", "c.txt", "sub/d.txt"] {
			fs::write(Src.join(F), format!("new {F}")).unwrap();
		}
		let There = |D: &Path| {
			fs::create_dir_all(D.join("proje/sub")).unwrap();
			for F in ["a.txt", "b.txt", "sub/d.txt"] {
				fs::write(D.join("proje").join(F), "old").unwrap();
			}
		};
		let Files = |D: &Path| -> Vec<String> {
			tree(D).into_iter().filter_map(|(P, Data)| Some(format!("{P}={}", String::from_utf8(Data?).unwrap()))).collect()
		};
		for (Name, Format) in [("x.zip", Format::Zip), ("x.7z", Format::SevenZ), ("x.tar.zst", Format::TarZst)] {
			let Arch = Base.join(Name);
			compress(std::slice::from_ref(&Src), &Arch, Format, 1, &mut |_| {}, &|| false).unwrap();
			let Run = |Into: &Path, Place: Place, Ask: Ask| extract_asking(&Arch, Into, Place, &Options::default(), Ask, &mut |_| {}, &|| false);

			let Into = Base.join(format!("{Name}-each"));
			There(&Into);
			let mut Asked = Vec::new();
			let mut Each = |Found: &[Clash]| {
				Asked.extend(Found.iter().map(|C| (C.name.clone(), C.size, C.there.clone())));
				Some(Found.iter().map(|C| match &*C.name {
					"proje/a.txt" => Taken::Replace,
					"proje/b.txt" => Taken::Skip,
					_ => Taken::As("e.txt".into()),
				}).collect())
			};
			let (_, At) = Run(&Into, Place::Smart, &mut Each).unwrap();
			Asked.sort();
			let Want = |F: &str, Size| (format!("proje/{F}"), Size, Into.join("proje").join(F));
			assert_eq!(Asked, [Want("a.txt", 9), Want("b.txt", 9), Want("sub/d.txt", 13)], "{Name}");
			assert_eq!(At, Into.join("proje"), "{Name}");
			let mut Is = Files(&Into);
			Is.sort();
			assert_eq!(Is, ["proje/a.txt=new a.txt", "proje/b.txt=old", "proje/c.txt=new c.txt", "proje/sub/d.txt=old", "proje/sub/e.txt=new sub/d.txt"], "{Name}");

			let Into = Base.join(format!("{Name}-stop"));
			There(&Into);
			let Before = tree(&Into);
			let Failure = Run(&Into, Place::Folder, &mut |_| None).unwrap_err();
			assert!(Failure.downcast_ref::<Cancelled>().is_some(), "{Name}: {Failure:#}");
			assert_eq!(tree(&Into), Before, "{Name}");

			Run(&Into, Place::Folder, &mut keep_both).unwrap();
			assert_eq!(fs::read(Into.join("proje/a (2).txt")).unwrap(), b"new a.txt", "{Name}");
			assert_eq!(fs::read(Into.join("proje/a.txt")).unwrap(), b"old", "{Name}");

			let Into = Base.join(format!("{Name}-named"));
			There(&Into.join("x"));
			let (_, At) = Run(&Into, Place::Named, &mut keep_both).unwrap();
			assert_eq!(At, Into.join("x (2)"), "{Name}");
			assert_eq!(fs::read(Into.join("x/proje/a.txt")).unwrap(), b"old", "{Name}");
			let (_, At) = Run(&Into, Place::Named, &mut |Found| Some(vec![Taken::Replace; Found.len()])).unwrap();
			assert_eq!(At, Into.join("x"), "{Name}");
			assert_eq!(Files(&Into.join("x")), Files(&Into.join("x (2)")), "{Name}");
			assert_eq!(fs::read_dir(&Into).unwrap().count(), 2, "{Name}: no work folder is left");

			let (Into, Outside) = (Base.join(format!("{Name}-link")), Base.join(format!("{Name}-outside")));
			fs::create_dir_all(&Into).unwrap();
			There(&Outside);
			assert!(junction(&Into.join("proje"), &Outside.join("proje")), "the link could be made");
			let Before = tree(&Outside);
			Run(&Into, Place::Folder, &mut |_| panic!("{Name}: asked")).unwrap();
			assert_eq!(tree(&Outside), Before, "{Name}");
		}
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_damaged_member_does_not_replace_the_file() {

		let Base = tmp("asking-damaged");
		let file = Base.join("a.txt");
		let Data = vec![b'n'; 200_000];
		fs::write(&file, &Data).unwrap();
		let Zip = Base.join("z.zip");
		compress(std::slice::from_ref(&file), &Zip, Format::Zip, 0, &mut |_| {}, &|| false).unwrap();
		let mut Replace = |Found: &[Clash]| Some(vec![Taken::Replace; Found.len()]);
		let Into = Base.join("into");
		fs::create_dir_all(&Into).unwrap();
		fs::write(Into.join("a.txt"), b"old").unwrap();
		let Bytes = fs::read(&Zip).unwrap();
		let mut Bad = Bytes.clone();
		Bad[100_000] ^= 1;
		fs::write(&Zip, &Bad).unwrap();
		assert!(extract_asking(&Zip, &Into, Place::Folder, &Options::default(), &mut Replace, &mut |_| {}, &|| false).is_err());
		assert_eq!(fs::read(Into.join("a.txt")).unwrap(), b"old");
		assert_eq!(fs::read_dir(&Into).unwrap().count(), 1, "no part of the new one stays");
		fs::write(&Zip, &Bytes).unwrap();
		let mut Ro = fs::metadata(Into.join("a.txt")).unwrap().permissions();
		Ro.set_readonly(true);
		fs::set_permissions(Into.join("a.txt"), Ro).unwrap();
		extract_asking(&Zip, &Into, Place::Folder, &Options::default(), &mut Replace, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Into.join("a.txt")).unwrap(), Data);
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_folder_with_a_file_open_in_it_is_still_placed() {

		let Base = tmp("place-open");
		let From = Base.join("from");
		fs::create_dir_all(From.join("sub")).unwrap();
		fs::write(From.join("sub/f.txt"), b"f").unwrap();
		fs::write(From.join("g.txt"), b"g").unwrap();
		let Open = File::open(From.join("sub/f.txt")).unwrap();
		#[cfg(windows)]
		assert!(rename_new(&From, &Base.join("plain")).is_err(), "the folder itself cannot be renamed");
		let At = place_dir(&From, &Base.join("to"), &mut 0).unwrap();
		drop(Open);
		assert_eq!(At, Base.join("to"));
		assert_eq!(fs::read(At.join("sub/f.txt")).unwrap(), b"f");
		assert_eq!(fs::read(At.join("g.txt")).unwrap(), b"g");
		assert!(!From.exists());
		let _ = fs::remove_dir_all(&Base);

	}

	use super::*;

	#[test]
	fn device_names_keep_their_data() {

		assert_eq!(windows_safe("NUL"), "NUL_");
		assert_eq!(windows_safe("con.txt"), "con_.txt");
		assert_eq!(windows_safe("COM1.tar.gz"), "COM1_.tar.gz");
		assert_eq!(windows_safe("Console.txt"), "Console.txt");
		assert_eq!(windows_safe("COM10"), "COM10");
		assert_eq!(sanitize("a/AUX/b.txt").unwrap(), Some(PathBuf::from(if cfg!(windows) { "a/AUX_/b.txt" } else { "a/AUX/b.txt" })));

	}
	use std::sync::atomic::{AtomicU32, Ordering};

	static N: AtomicU32 = AtomicU32::new(0);

	#[test]
	fn an_archive_is_converted_beside_itself_and_nothing_is_replaced_or_left() {

		let Base = tmp("convert");
		let Src = Base.join("src");
		fs::create_dir_all(Src.join("alt")).unwrap();
		fs::write(Src.join("a.txt"), b"bir").unwrap();
		fs::write(Src.join("alt").join("b.txt"), b"iki").unwrap();
		let Zip = Base.join("photos.zip");
		compress(&[Src.join("a.txt"), Src.join("alt")], &Zip, Format::Zip, 5, &mut |_| {}, &|| false).unwrap();
		fs::write(Base.join("photos.7z"), b"already here").unwrap();
		let mut Last = (0, 0);
		let Made = convert(&Zip, Format::SevenZ, 5, &mut |P| Last = (P.done_bytes, P.total_bytes), &|| false).unwrap();
		assert_eq!(Made, Base.join("photos (2).7z"), "the name that was taken is left alone");
		assert_eq!(fs::read(Base.join("photos.7z")).unwrap(), b"already here");
		let mut names: Vec<String> = list(&Made).unwrap().into_iter().map(|E| E.path.replace('\\', "/")).collect();
		names.sort();
		assert!(names.contains(&"a.txt".to_string()) && names.contains(&"alt/b.txt".to_string()), "{names:?}");
		assert!(Last.0 >= Last.1 / 2, "the progress reached the packing half: {Last:?}");
		let Left: Vec<_> = fs::read_dir(&Base).unwrap().flatten().filter(|E| E.file_name().to_string_lossy().starts_with(".fw-convert")).collect();
		assert!(Left.is_empty(), "the work folder is gone");
		let R = convert(&Zip, Format::TarZst, 3, &mut |_| {}, &|| true);
		assert!(R.is_err());
		assert!(!Base.join("photos.tar.zst").exists());
		assert!(!fs::read_dir(&Base).unwrap().flatten().any(|E| E.file_name().to_string_lossy().starts_with(".fw-convert")));

	}

	fn tmp(Tag: &str) -> PathBuf {

		static SWEEP: std::sync::Once = std::sync::Once::new();
		let Base = std::env::temp_dir().join("fw-archive-tests");
		SWEEP.call_once(|| {
			for E in fs::read_dir(&Base).into_iter().flatten().flatten() {
				let Old = E.metadata().and_then(|M| M.modified()).ok().and_then(|T| T.elapsed().ok()).is_some_and(|A| A.as_secs() > 3600);
				if Old {
					let _ = fs::remove_dir_all(E.path());
				}
			}
		});
		let D = Base.join(format!("{Tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		D

	}

	fn make_tree() -> PathBuf {

		let Root = tmp("src").join("proje");
		fs::create_dir_all(Root.join("sub/deep")).unwrap();
		fs::create_dir_all(Root.join("empty")).unwrap();
		fs::write(Root.join("a.txt"), b"merhaba dunya").unwrap();
		fs::write(Root.join("sub/b.txt"), b"ikinci").unwrap();
		fs::write(Root.join("sub/deep/c.txt"), "çğüşiö unicode içerik").unwrap();
		let Big: Vec<u8> = (0..700_000u32).map(|I| (I % 251) as u8).collect();
		fs::write(Root.join("big.bin"), Big).unwrap();
		Root

	}

	fn assert_same(A: &Path, B: &Path) {
		for E in fs::read_dir(A).unwrap() {
			let E = E.unwrap();
			let Other = B.join(E.file_name());
			assert!(Other.exists(), "eksik: {}", Other.display());
			if E.path().is_dir() {
				assert_same(&E.path(), &Other);
			} else {
				assert_eq!(fs::read(E.path()).unwrap(), fs::read(&Other).unwrap(), "{}", Other.display());
			}
		}
	}

	#[test]
	fn extracts_only_the_selected_entries() {
		for (Format, Name) in [(Format::Zip, "s.zip"), (Format::SevenZ, "s.7z"), (Format::TarZst, "s.tar.zst")] {
			let Root = make_tree();
			let Out = tmp("only");
			let Arch = Out.join(Name);
			compress(&[Root.clone()], &Arch, Format, 5, &mut |_| {}, &|| false).unwrap();

			let Dest = Out.join("tek");
			let Opts = Options { only: vec![r"Proje\SUB\b.txt".into()], ..Default::default() };
			let St = extract_with(&Arch, &Dest, &Opts, &mut |_| {}, &|| false).unwrap();
			assert_eq!(St.files, 1, "{Name}");
			assert_eq!(fs::read(Dest.join("proje/sub/b.txt")).unwrap(), b"ikinci");
			assert!(!Dest.join("proje/a.txt").exists() && !Dest.join("proje/big.bin").exists(), "{Name}");

			let Dest = Out.join("klasor");
			let Opts = Options { only: vec!["proje/sub".into()], ..Default::default() };
			let St = extract_with(&Arch, &Dest, &Opts, &mut |_| {}, &|| false).unwrap();
			assert_eq!(St.files, 2, "{Name}");
			assert_same(&Root.join("sub"), &Dest.join("proje/sub"));
			assert!(!Dest.join("proje/a.txt").exists() && !Dest.join("proje/empty").exists(), "{Name}");
		}
	}

	fn roundtrip(Format: Format, Name: &str) {

		let Root = make_tree();
		let Out = tmp("out");
		let Arch = Out.join(Name);
		let mut Last = Progress::default();
		let St = compress(&[Root.clone()], &Arch, Format, 5, &mut |P| Last = P, &|| false).unwrap();
		assert_eq!(St.path, Arch);
		assert_eq!(St.files, 4);
		assert!(St.dirs >= 4);
		assert!(Arch.exists() && !Out.join(format!("{Name}.part")).exists());
		assert_eq!(Last.done_bytes, Last.total_bytes);

		let Listed = list(&Arch).unwrap();
		assert!(Listed.iter().any(|E| E.path.trim_end_matches('/') == "proje/sub/deep/c.txt" && !E.is_dir), "{Listed:?}");
		let Big = Listed.iter().find(|E| E.path.ends_with("big.bin")).unwrap();
		assert_eq!(Big.size, 700_000);

		let Dest = smart_extract_dir(&Arch);
		assert_eq!(Dest.file_name().unwrap().to_string_lossy(), Name.split('.').next().unwrap());
		let mut Prog = Vec::new();
		let Es = extract(&Arch, &Dest, &mut |P| Prog.push(P), &|| false).unwrap();
		assert_eq!(Es.files, 4);
		assert_eq!(Es.renamed, 0);
		assert!(!Prog.is_empty());
		assert_same(&Root, &Dest.join("proje"));
		assert!(Dest.join("proje/empty").is_dir());

		let M1 = fs::metadata(Root.join("a.txt")).unwrap().modified().unwrap();
		let M2 = fs::metadata(Dest.join("proje/a.txt")).unwrap().modified().unwrap();
		let Diff = M1.duration_since(M2).or_else(|E| Ok::<_, ()>(E.duration())).unwrap();
		assert!(Diff.as_secs() <= 2, "mtime kaydı: {Diff:?}");

		let Es2 = extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap();
		assert_eq!(Es2.renamed, 4);
		assert!(Dest.join("proje/a (2).txt").exists());
		assert_eq!(fs::read(Dest.join("proje/a (2).txt")).unwrap(), b"merhaba dunya");
		assert_eq!(smart_extract_dir(&Arch).file_name().unwrap().to_string_lossy(), format!("{} (2)", Name.split('.').next().unwrap()));

		let _ = fs::remove_dir_all(Root.parent().unwrap());
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn zip_roundtrip() {
		roundtrip(Format::Zip, "proje.zip");
	}

	#[test]
	fn sevenz_roundtrip() {
		roundtrip(Format::SevenZ, "proje.7z");
	}

	#[test]
	fn tar_zst_roundtrip() {
		roundtrip(Format::TarZst, "proje.tar.zst");
	}

	#[test]
	fn tar_and_tar_gz_roundtrip() {

		roundtrip(Format::Tar, "proje.tar");
		roundtrip(Format::TarGz, "proje.tar.gz");

	}

	#[test]
	fn split_volumes_roundtrip() {
		for (Format, Name) in [(Format::Zip, "proje.zip"), (Format::SevenZ, "proje.7z")] {
			let Root = make_tree();
			let Out = tmp("split");
			fs::write(Out.join(format!("{Name}.001")), b"x").unwrap();
			let Opts = CompressOptions { volume_size: Some(100_000), dict_size: Some(1 << 20), ..Default::default() };
			let St = compress_with(&[Root.clone()], &Out.join(Name), Format, 0, &Opts, &mut |_| {}, &|| false).unwrap();
			let First = St.path.clone();
			let Fname = First.file_name().unwrap().to_string_lossy().into_owned();
			assert!(Fname.starts_with("proje (2).") && Fname.ends_with(".001"), "{Fname}");
			let Parts: Vec<_> = fs::read_dir(&Out).unwrap().flatten().filter(|E| E.file_name().to_string_lossy().starts_with("proje (2).")).collect();
			assert!(Parts.len() >= 7, "{} parts", Parts.len());
			assert!(Parts.iter().all(|E| E.metadata().unwrap().len() <= 100_000));
			assert_eq!(Parts.iter().map(|E| E.metadata().unwrap().len()).sum::<u64>(), St.archive_bytes);
			let Dest = Out.join("back");
			let Es = extract(&First, &Dest, &mut |_| {}, &|| false).unwrap();
			assert_eq!(Es.files, 4);
			assert_same(&Root, &Dest.join("proje"));

			let Big = CompressOptions { volume_size: Some(1 << 30), ..Default::default() };
			let St = compress_with(&[Root.clone()], &Out.join("tek.zip"), Format::Zip, 5, &Big, &mut |_| {}, &|| false).unwrap();
			assert_eq!(St.path, Out.join("tek.zip"));
			let _ = fs::remove_dir_all(&Out);
			let _ = fs::remove_dir_all(&Root);
		}
	}

	#[test]
	fn every_format_is_written_into_its_parts() {

		let Root = make_tree();
		let Pw = "gizli-şifre";
		let Cases = [
			(Format::Zip, "a.zip", None),
			(Format::Zip, "p.zip", Some(Pw)),
			(Format::SevenZ, "a.7z", None),
			(Format::SevenZ, "p.7z", Some(Pw)),
			(Format::Tar, "a.tar", None),
			(Format::TarGz, "a.tar.gz", None),
			(Format::TarZst, "a.tar.zst", None),
		];
		for (Format, Name, Password) in Cases {
			let Out = tmp("parts");
			let Opts = CompressOptions { password: Password.map(str::to_string), volume_size: Some(10_000), ..Default::default() };
			let St = compress_with(&[Root.clone()], &Out.join(Name), Format, 0, &Opts, &mut |_| {}, &|| false).unwrap();
			let Parts: Vec<PathBuf> = fs::read_dir(&Out).unwrap().flatten().map(|E| E.path()).collect();
			assert!(Parts.iter().all(|p| p.extension().is_none_or(|E| E != "part")), "{Name}: {Parts:?}");
			assert!(Parts.iter().all(|p| fs::metadata(p).unwrap().len() <= 10_000), "{Name}");
			assert_eq!(Parts.iter().map(|p| fs::metadata(p).unwrap().len()).sum::<u64>(), St.archive_bytes, "{Name}");
			if St.archive_bytes > 10_000 {
				assert_eq!(St.path, Out.join(format!("{Name}.001")), "{Name}");
				assert_eq!(Parts.len() as u64, St.archive_bytes.div_ceil(10_000), "{Name}");
			} else {
				assert_eq!(St.path, Out.join(Name), "{Name}");
			}
			if Format == Format::Zip && Password.is_none() {
				let Whole = Out.join("whole").join(Name);
				compress_with(&[Root.clone()], &Whole, Format, 0, &CompressOptions::default(), &mut |_| {}, &|| false).unwrap();
				let mut Joined = Vec::new();
				volume::VolumeReader::open(&volume_set(&St.path)).unwrap().read_to_end(&mut Joined).unwrap();
				assert!(Joined == fs::read(&Whole).unwrap(), "{Name}: the parts differ from the archive written whole");
			}
			let O = Options { password: Password.map(str::to_string), ..Default::default() };
			let Dest = Out.join("back");
			let Es = extract_with(&St.path, &Dest, &O, &mut |_| {}, &|| false).unwrap();
			assert_eq!(Es.files, 4, "{Name}");
			assert_same(&Root, &Dest.join("proje"));
			let _ = fs::remove_dir_all(&Out);
		}
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_cancelled_split_archive_leaves_no_part() {

		let Root = make_tree();
		let Out = tmp("parts-cancel");
		let Opts = CompressOptions { volume_size: Some(10_000), ..Default::default() };
		let PartsMade = || fs::read_dir(&Out).map_or(0, |D| D.count());
		let E = compress_with(&[Root.clone()], &Out.join("c.zip"), Format::Zip, 0, &Opts, &mut |_| {}, &|| PartsMade() >= 3).unwrap_err();
		assert!(E.downcast_ref::<Cancelled>().is_some(), "{E:#}");
		assert_eq!(fs::read_dir(&Out).unwrap().count(), 0);
		let _ = fs::remove_dir_all(&Out);
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_leftover_part_is_not_packed() {

		let Root = make_tree();
		fs::write(Root.join("proje.zip.001.part"), b"left behind").unwrap();
		let Opts = CompressOptions { volume_size: Some(10_000), ..Default::default() };
		let St = compress_with(&[Root.clone()], &Root.join("proje.zip"), Format::Zip, 0, &Opts, &mut |_| {}, &|| false).unwrap();
		let Entries = list(&St.path).unwrap();
		assert!(!Entries.iter().any(|e| e.path.contains("proje.zip")), "{:?}", Entries.iter().map(|e| &e.path).collect::<Vec<_>>());
		assert_eq!(Entries.iter().filter(|e| !e.is_dir).count(), 4);
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_limit_stops_small_tar_members_written_by_the_pool() {

		let Out = tmp("tar-bomb");
		let Arch = Out.join("bomb.tar");
		{
			let mut Tb = tar::Builder::new(File::create(&Arch).unwrap());
			for Name in ["one.bin", "two.bin"] {
				let mut H = tar::Header::new_gnu();
				H.set_size(3 << 20);
				H.set_mode(0o644);
				Tb.append_data(&mut H, Name, vec![0u8; (3 << 20) as usize].as_slice()).unwrap();
			}
			Tb.finish().unwrap();
		}
		let Dest = Out.join("capped");
		let Opts = Options { max_bytes: Some(4 << 20), ..Default::default() };
		let Failure = extract_with(&Arch, &Dest, &Opts, &mut |_| {}, &|| false).unwrap_err();
		assert!(format!("{Failure:#}").contains("büyük"), "{Failure:#}");
		let Mixed = Out.join("mixed.tar");
		let mut Tb = tar::Builder::new(File::create(&Mixed).unwrap());
		for (Name, Size) in [("small.bin", 3usize << 20), ("big.bin", parwrite::SMALL as usize + 1)] {
			let mut H = tar::Header::new_gnu();
			H.set_size(Size as u64);
			H.set_mode(0o644);
			Tb.append_data(&mut H, Name, vec![0u8; Size].as_slice()).unwrap();
		}
		Tb.finish().unwrap();
		drop(Tb);
		let Opts = Options { max_bytes: Some(parwrite::SMALL + (1 << 20)), ..Default::default() };
		let Failure = extract_with(&Mixed, &Out.join("mixed"), &Opts, &mut |_| {}, &|| false).unwrap_err();
		assert!(format!("{Failure:#}").contains("büyük"), "{Failure:#}");
		let Free = Out.join("free");
		let St = extract_with(&Arch, &Free, &Options::default(), &mut |_| {}, &|| false).unwrap();
		assert_eq!((St.files, St.bytes), (2, 6 << 20));
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_limit_on_the_bytes_written_stops_the_extraction() {

		let Out = tmp("bomb");
		let Arch = Out.join("bomb.zip");
		{
			let mut Zw = zip::ZipWriter::new(File::create(&Arch).unwrap());
			let O = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
			Zw.start_file("big.bin", O).unwrap();
			Zw.write_all(&vec![0u8; 4 << 20]).unwrap();
			Zw.finish().unwrap();
		}
		let Dest = Out.join("capped");
		let Opts = Options { max_bytes: Some(1 << 20), ..Default::default() };
		let Failure = extract_with(&Arch, &Dest, &Opts, &mut |_| {}, &|| false).unwrap_err();
		assert!(format!("{Failure:#}").contains("büyük"), "{Failure:#}");
		assert!(!Dest.join("big.bin").exists(), "no half file");
		let Free = Out.join("free");
		extract_with(&Arch, &Free, &Options::default(), &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::metadata(Free.join("big.bin")).unwrap().len(), 4 << 20);
		let _ = fs::remove_dir_all(&Out);

	}

	fn solid_7z(Out: &Path, Files: &[(String, Vec<u8>)]) -> PathBuf {

		let Src = Out.join("src");
		for (Name, Data) in Files {
			let P = Src.join(Name);
			fs::create_dir_all(P.parent().unwrap()).unwrap();
			fs::write(&P, Data).unwrap();
			File::options().write(true).open(&P).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000)).unwrap();
		}
		let Top: Vec<PathBuf> = fs::read_dir(&Src).unwrap().map(|E| E.unwrap().path()).collect();
		let Arch = Out.join("solid.7z");
		compress(&Top, &Arch, Format::SevenZ, 1, &mut |_| {}, &|| false).unwrap();
		assert!(rarchive::Archive::open(&Arch).unwrap().is_solid());
		Arch

	}

	#[test]
	fn a_solid_7z_gives_every_file_its_content_date_and_a_free_name() {

		let Out = tmp("solid-all");
		let mut Files: Vec<(String, Vec<u8>)> = (0..300).map(|I| (format!("d{}/f{I}.txt", I % 7), format!("file {I} ").repeat(I).into_bytes())).collect();
		Files.push(("d1/big.bin".into(), (0..5_000_000u32).map(|I| (I % 253) as u8).collect()));
		let Arch = solid_7z(&Out, &Files);
		let Dest = Out.join("dest");
		for Old in ["d3/f10.txt", "d1/big.bin"] {
			fs::create_dir_all(Dest.join(Old).parent().unwrap()).unwrap();
			fs::write(Dest.join(Old), b"was here").unwrap();
		}
		let St = extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap();
		assert_eq!((St.files, St.bytes, St.renamed), (301, Files.iter().map(|f| f.1.len() as u64).sum(), 2));
		for (Name, Data) in &Files {
			let Got = match Name.as_str() {
				"d3/f10.txt" => Dest.join("d3/f10 (2).txt"),
				"d1/big.bin" => Dest.join("d1/big (2).bin"),
				n => Dest.join(n),
			};
			assert!(fs::read(&Got).unwrap() == *Data, "{Name}");
			assert_eq!(fs::metadata(&Got).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1_700_000_000, "{Name}");
			#[cfg(windows)]
			assert_eq!(fs::metadata(&Got).unwrap().created().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1_700_000_000, "{Name}");
		}
		assert_eq!(fs::read(Dest.join("d3/f10.txt")).unwrap(), b"was here");
		assert_eq!(fs::read(Dest.join("d1/big.bin")).unwrap(), b"was here");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_single_file_7z_stops_soon_after_a_cancel() {

		let Out = tmp("7z-cancel-one");
		let Src = Out.join("big.bin");
		let mut Data = vec![0u8; 64 << 20];
		let mut X: u32 = 2463534242;
		for B in Data.iter_mut() {
			X ^= X << 13;
			X ^= X >> 17;
			X ^= X << 5;
			*B = X as u8;
		}
		fs::write(&Src, &Data).unwrap();
		let read = std::cell::Cell::new(0u64);
		let Begun = std::time::Instant::now();
		let R = compress(&[Src.clone()], &Out.join("big.7z"), Format::SevenZ, 5, &mut |P| read.set(P.done_bytes), &|| read.get() > 1 << 20);
		let Took = Begun.elapsed();
		read.set(0);
		let ChecksAfterFull = std::cell::Cell::new(0u32);
		let LateCancel = || {
			if read.get() < 64 << 20 {
				return false;
			}
			ChecksAfterFull.set(ChecksAfterFull.get() + 1);
			ChecksAfterFull.get() > 1
		};
		let R2 = compress(&[Src.clone()], &Out.join("late.7z"), Format::SevenZ, 5, &mut |P| read.set(P.done_bytes), &LateCancel);
		let Late = R2.expect_err("a cancel after the last read still ends the compression");
		assert!(Late.downcast_ref::<Cancelled>().is_some(), "{Late:#}");
		assert!(!Out.join("late.7z").exists(), "no archive is left");
		let Failure = R.expect_err("a cancelled compression ends with an error");
		assert!(Failure.downcast_ref::<Cancelled>().is_some() || format!("{Failure:#}").contains("iptal"), "{Failure:#}");
		assert!(Took < std::time::Duration::from_secs(10), "the cancel took {Took:?}");
		assert!(!Out.join("big.7z").exists(), "no archive is left");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_limit_a_failed_write_and_a_cancel_stop_a_solid_7z() {

		let Out = tmp("solid-stop");
		let Arch = solid_7z(&Out, &[("a/one.bin".into(), vec![0; 3 << 20]), ("b/two.bin".into(), vec![1; 3 << 20])]);
		let Opts = Options { max_bytes: Some(4 << 20), ..Default::default() };
		let Failure = extract_with(&Arch, &Out.join("capped"), &Opts, &mut |_| {}, &|| false).unwrap_err();
		assert!(format!("{Failure:#}").contains("büyük"), "{Failure:#}");
		let Blocked = Out.join("blocked");
		fs::create_dir_all(&Blocked).unwrap();
		fs::write(Blocked.join("b"), b"a file").unwrap();
		let Opts = Options { only: vec!["a/one.bin".into(), "b/two.bin".into()], ..Default::default() };
		let Failure = extract_with(&Arch, &Blocked, &Opts, &mut |_| {}, &|| false).unwrap_err();
		assert!(format!("{Failure:#}").contains("Klasör oluşturulamadı"), "{Failure:#}");
		let Dest = Out.join("cancelled");
		let Failure = extract(&Arch, &Dest, &mut |_| {}, &|| true).unwrap_err();
		assert!(Failure.downcast_ref::<Cancelled>().is_some(), "{Failure:#}");
		assert_eq!(fs::read_dir(&Dest).unwrap().count(), 0);
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn extraction_never_writes_through_a_link_already_in_the_destination() {

		let Out = tmp("link-in-dest");
		let Outside = Out.join("outside");
		let Dest = Out.join("work");
		fs::create_dir_all(&Outside).unwrap();
		fs::create_dir_all(&Dest).unwrap();
		#[cfg(windows)]
		let Linked = std::process::Command::new("cmd")
			.args(["/C", "mklink", "/J"])
			.arg(Dest.join("sub"))
			.arg(&Outside)
			.output()
			.is_ok_and(|O| O.status.success());
		#[cfg(unix)]
		let Linked = std::os::unix::fs::symlink(&Outside, Dest.join("sub")).is_ok();
		assert!(Linked, "the link could be made");
		let Arch = Out.join("a.zip");
		{
			let mut Zw = zip::ZipWriter::new(File::create(&Arch).unwrap());
			let O = zip::write::SimpleFileOptions::default();
			Zw.add_directory("sub/", O).unwrap();
			Zw.start_file("sub/x.txt", O).unwrap();
			Zw.write_all(b"data").unwrap();
			Zw.start_file("sub/deep/y.txt", O).unwrap();
			Zw.write_all(b"data2").unwrap();
			Zw.finish().unwrap();
		}
		extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read_dir(&Outside).unwrap().count(), 0, "nothing was written through the link");
		assert_eq!(fs::read(Dest.join("sub (2)").join("x.txt")).unwrap(), b"data");
		assert_eq!(fs::read(Dest.join("sub (2)").join("deep").join("y.txt")).unwrap(), b"data2");
		let Tgz = Out.join("a.tar.gz");
		{
			let Enc = flate2::write::GzEncoder::new(File::create(&Tgz).unwrap(), flate2::Compression::default());
			let mut Tb = tar::Builder::new(Enc);
			for (Name, Data) in [("sub/t.txt", &b"tar1"[..]), ("sub/deep/u.txt", &b"tar2"[..])] {
				let mut H = tar::Header::new_gnu();
				H.set_size(Data.len() as u64);
				H.set_mode(0o644);
				Tb.append_data(&mut H, Name, Data).unwrap();
			}
			Tb.into_inner().unwrap().finish().unwrap();
		}
		extract(&Tgz, &Dest, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read_dir(&Outside).unwrap().count(), 0, "nothing was written through the link (tar)");
		assert!(Dest.join("sub (3)").join("t.txt").is_file() || Dest.join("sub (2)").join("t.txt").is_file(), "the tar's members are inside the destination");
		let Sz = solid_7z(&Out, &[("sub/s.txt".into(), b"7z1".to_vec()), ("sub/deep/v.txt".into(), b"7z2".to_vec())]);
		extract(&Sz, &Dest, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read_dir(&Outside).unwrap().count(), 0, "nothing was written through the link (7z)");
		let _ = fs::remove_dir(Dest.join("sub"));
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn zip_slip_rejected() {

		let Out = tmp("slip");
		let Arch = Out.join("kotu.zip");
		{
			let mut Zw = zip::ZipWriter::new(File::create(&Arch).unwrap());
			let O = zip::write::SimpleFileOptions::default();
			Zw.start_file("iyi.txt", O).unwrap();
			Zw.write_all(b"ok").unwrap();
			Zw.start_file("../evil.txt", O).unwrap();
			Zw.write_all(b"pwn").unwrap();
			Zw.finish().unwrap();
		}
		let Dest = Out.join("hedef");
		let Failure = extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap_err();
		assert!(Failure.to_string().contains("Güvensiz"), "{Failure}");
		assert!(!Out.join("evil.txt").exists());
		assert!(!Dest.join("iyi.txt").exists(), "doğrulama yazmadan önce yapılmalı");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_zip_whose_names_begin_with_dot_slash_lists_its_items_not_a_dot_folder() {

		let Out = tmp("dotroot");
		let Arch = Out.join("nokta.zip");
		{
			let mut Zw = zip::ZipWriter::new(File::create(&Arch).unwrap());
			let O = zip::write::SimpleFileOptions::default();
			Zw.add_directory("./", O).unwrap();
			Zw.start_file("./a.txt", O).unwrap();
			Zw.write_all(b"a").unwrap();
			Zw.add_directory("./sub/", O).unwrap();
			Zw.start_file("./sub/b.txt", O).unwrap();
			Zw.write_all(b"b").unwrap();
			Zw.finish().unwrap();
		}
		let names: Vec<String> = list(&Arch).unwrap().into_iter().map(|E| E.path.trim_end_matches('/').to_string()).collect();
		assert_eq!(names, ["a.txt", "sub", "sub/b.txt"]);
		let Dest = Out.join("hedef");
		let O = Options { only: vec!["sub/b.txt".into()], ..Default::default() };
		extract_with(&Arch, &Dest, &O, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Dest.join("sub").join("b.txt")).unwrap(), b"b");
		assert!(!Dest.join("a.txt").exists());
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_zip_with_names_windows_does_not_allow_extracts_with_underscores() {

		let Out = tmp("badnames");
		let Arch = Out.join("bad.zip");
		{
			let mut Zw = zip::ZipWriter::new(File::create(&Arch).unwrap());
			let O = zip::write::SimpleFileOptions::default();
			for (Name, Data) in [("a:b.txt", "1"), ("what?.txt", "2"), ("dir<x>/q|r*.txt", "3"), ("ends.", "4")] {
				Zw.start_file(Name, O).unwrap();
				Zw.write_all(Data.as_bytes()).unwrap();
			}
			Zw.finish().unwrap();
		}
		let Dest = Out.join("dest");
		extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap();
		let Name = |Windows: &'static str, Other: &'static str| Dest.join(if cfg!(windows) { Windows } else { Other });
		assert_eq!(fs::read(Name("a_b.txt", "a:b.txt")).unwrap(), b"1");
		assert_eq!(fs::read(Name("what_.txt", "what?.txt")).unwrap(), b"2");
		assert_eq!(fs::read(Name("dir_x_/q_r_.txt", "dir<x>/q|r*.txt")).unwrap(), b"3");
		assert_eq!(fs::read(Name("ends_", "ends.")).unwrap(), b"4");
		let _ = fs::remove_dir_all(&Out);

	}

	#[cfg(not(windows))]
	#[test]
	fn a_member_is_extracted_by_the_name_it_is_listed_with() {

		let Out = tmp("listed-names");
		let Root = Out.join("NUL");
		fs::create_dir_all(&Root).unwrap();
		fs::write(Root.join("what?.txt"), b"question").unwrap();
		for (Format, file) in [(Format::Zip, "n.zip"), (Format::SevenZ, "n.7z"), (Format::Tar, "n.tar")] {
			let Arch = Out.join(file);
			compress(&[Root.clone()], &Arch, Format, 5, &mut |_| {}, &|| false).unwrap();
			let Listed = list(&Arch).unwrap().into_iter().find(|E| !E.is_dir).unwrap().path;
			let Dest = Out.join(format!("{file}-dest"));
			let Opts = Options { only: vec![Listed.clone()], ..Default::default() };
			extract_with(&Arch, &Dest, &Opts, &mut |_| {}, &|| false).unwrap();
			assert_eq!(fs::read(Dest.join(&Listed)).unwrap(), b"question", "{file}");
			let Into = Out.join(format!("{file}-smart"));
			let (_, Shown) = extract_smart_with(&Arch, &Into, &Options::default(), &mut |_| {}, &|| false).unwrap();
			assert!(Shown.join("what?.txt").is_file(), "{file}: {}", Shown.display());
		}
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn characters_windows_does_not_allow_are_written_as_underscores() {

		assert_eq!(legal_chars("a<b>c:d\"e|f?g*h"), "a_b_c_d_e_f_g_h");
		assert_eq!(legal_chars("ad\u{1}\u{1f}"), "ad__");
		assert_eq!(legal_chars("son."), "son_");
		assert_eq!(legal_chars("son . "), "son___");
		assert_eq!(legal_chars("Şirket ürün.txt"), "Şirket ürün.txt", "nothing else is touched");
		if cfg!(windows) {
			assert_eq!(sanitize("dir/ya: da?/ad*.txt.").unwrap().unwrap(), PathBuf::from("dir").join("ya_ da_").join("ad_.txt_"));
			assert_eq!(sanitize("a/NUL:x").unwrap().unwrap(), PathBuf::from("a").join("NUL_x"));
			assert!(sanitize("a/ . /b").is_err());
		} else {
			assert_eq!(sanitize("a/ . /NUL:x?").unwrap().unwrap(), PathBuf::from("a/ . /NUL:x?"));
		}
		assert!(sanitize("a/../b").is_err());
		assert!(sanitize("a\0b").is_err());

	}

	#[test]
	fn sanitize_cases() {

		assert!(sanitize("../x").is_err());
		assert!(sanitize("a/../../x").is_err());
		assert!(sanitize("/etc/passwd").is_err());
		assert!(sanitize("a\\..\\b").is_err());
		if cfg!(windows) {
			assert!(sanitize(".. /x").is_err());
			assert_eq!(sanitize("C:/Windows/x").unwrap().unwrap(), PathBuf::from("C_").join("Windows").join("x"));
			assert_eq!(sanitize("file.txt:stream").unwrap().unwrap(), PathBuf::from("file.txt_stream"));
		}
		assert_eq!(sanitize("./a//b/").unwrap().unwrap(), PathBuf::from("a").join("b"));
		assert_eq!(sanitize("./").unwrap(), None);

	}

	#[test]
	fn cancel_cleans_up() {

		let Root = make_tree();
		let Out = tmp("cancel");
		let Arch = Out.join("x.zip");
		let Failure = compress(&[Root.clone()], &Arch, Format::Zip, 5, &mut |_| {}, &|| true).unwrap_err();
		assert!(Failure.downcast_ref::<Cancelled>().is_some());
		assert_eq!(fs::read_dir(&Out).unwrap().count(), 0);
		let _ = fs::remove_dir_all(Root.parent().unwrap());
		let _ = fs::remove_dir_all(&Out);

	}

	#[cfg(unix)]
	#[test]
	fn a_file_that_cannot_be_looked_at_stops_the_archive_and_is_named() {

		use std::os::unix::fs::PermissionsExt;
		let Root = make_tree();
		let Out = tmp("unreadable");
		fs::set_permissions(Root.join("sub"), fs::Permissions::from_mode(0o444)).unwrap();
		let R = compress(&[Root.clone()], &Out.join("x.zip"), Format::Zip, 5, &mut |_| {}, &|| false);
		fs::set_permissions(Root.join("sub"), fs::Permissions::from_mode(0o755)).unwrap();
		let E = format!("{:#}", R.expect_err("a file left out is an error"));
		assert!(E.contains("proje/sub/b.txt"), "{E}");
		assert_eq!(fs::read_dir(&Out).unwrap().count(), 0, "no archive is left");
		let _ = fs::remove_dir_all(Root.parent().unwrap());
		let _ = fs::remove_dir_all(&Out);

	}

	#[cfg(unix)]
	fn stored(Arch: &Path, Pw: Option<&str>) -> Vec<(String, u32, String)> {

		let mut Out = Vec::new();
		match kind_of(Arch).unwrap() {
			Kind::Zip => {
				let mut Za = zip::ZipArchive::new(File::open(Arch).unwrap()).unwrap();
				for I in 0..Za.len() {
					let mut F = Za.by_index_decrypt(I, Pw.unwrap_or_default().as_bytes()).unwrap();
					let Name = F.name().unwrap().to_string();
					assert_eq!(F.encrypted(), Pw.is_some() && !F.is_dir(), "{Name}");
					Out.push((Name, F.unix_mode().unwrap(), io::read_to_string(&mut F).unwrap()));
				}
			}
			Kind::SevenZ => {
				let mut R = sevenz_rust2::ArchiveReader::open(Arch, sevenz_rust2::Password::empty()).unwrap();
				R.for_each_entries(|E, Data| {
					assert!(E.windows_attributes & 0x8000 != 0, "{} has no Unix mode", E.name);
					Out.push((E.name.clone(), E.windows_attributes >> 16, io::read_to_string(Data)?));
					Ok(true)
				})
				.unwrap();
			}
			Kind => {
				let mut Ar = tar::Archive::new(open_stream(Kind, Arch, Rc::default()).unwrap());
				for E in Ar.entries().unwrap() {
					let mut E = E.unwrap();
					let (Name, Mode) = (E.path().unwrap().display().to_string(), E.header().mode().unwrap());
					let To = E.link_name().unwrap().map(|L| L.display().to_string());
					Out.push((Name, Mode, To.unwrap_or_else(|| io::read_to_string(&mut E).unwrap())));
				}
			}
		}
		for M in &mut Out {
			M.0 = M.0.trim_end_matches('/').to_string();
		}
		Out.sort();
		Out

	}

	#[cfg(unix)]
	#[test]
	fn links_and_unix_permissions_are_packed() {

		use std::os::unix::fs::{PermissionsExt, symlink};
		let Out = tmp("pack-links");
		let Root = Out.join("app");
		fs::create_dir_all(Root.join("bin")).unwrap();
		fs::write(Root.join("bin/run.sh"), b"#!/bin/sh\n").unwrap();
		fs::set_permissions(Root.join("bin/run.sh"), fs::Permissions::from_mode(0o750)).unwrap();
		fs::set_permissions(Root.join("bin"), fs::Permissions::from_mode(0o700)).unwrap();
		symlink("..", Root.join("bin/up")).unwrap();
		symlink("not here", Root.join("gone")).unwrap();
		symlink("app/bin/run.sh", Out.join("run")).unwrap();
		let Members = [
			("app", ""),
			("app/bin", ""),
			("app/bin/run.sh", "#!/bin/sh\n"),
			("app/bin/up", ".."),
			("app/gone", "not here"),
			("run", "app/bin/run.sh"),
		];
		let Mode = |Name: &str| fs::symlink_metadata(Out.join(Name)).unwrap().permissions().mode();
		let Want = Members.map(|(Name, Text)| (Name.to_string(), Mode(Name), Text.to_string()));

		let Sources = [Root, Out.join("run")];
		for (Format, Pw) in [(Format::Zip, None), (Format::Zip, Some("pw")), (Format::SevenZ, None), (Format::Tar, None)] {
			let Password = Pw.map(String::from);
			let Arch = Out.join(format!("{}.{}", Pw.unwrap_or("open"), Format.extension()));
			let Co = CompressOptions { password: Password.clone(), ..Default::default() };
			let mut Last = Progress::default();
			compress_with(&Sources, &Arch, Format, 5, &Co, &mut |P| Last = P, &|| false).unwrap();
			assert_eq!(stored(&Arch, Pw), Want, "{Format:?}, password {Pw:?}");
			assert_eq!(Last.done_bytes, Last.total_bytes, "{Format:?}, password {Pw:?}");
			let Opts = Options { password: Password, ..Default::default() };
			add(&Arch, &Sources, "new", &Opts, &mut |_| {}, &|| false).unwrap();
			let Added = stored(&Arch, Pw).into_iter().filter_map(|M| Some((M.0.strip_prefix("new/")?.to_string(), M.1, M.2)));
			assert_eq!(Added.collect::<Vec<_>>(), Want, "added, {Format:?}, password {Pw:?}");
		}
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn gz_and_tar_gz_read() {

		let Out = tmp("gz");
		let Gz = Out.join("not.txt.gz");
		{
			let mut E = flate2::write::GzEncoder::new(File::create(&Gz).unwrap(), flate2::Compression::default());
			E.write_all(b"gz icerik").unwrap();
			E.finish().unwrap();
		}
		let L = list(&Gz).unwrap();
		assert_eq!((L[0].path.as_str(), L[0].size), ("not.txt", 9));
		let Dest = Out.join("d");
		extract(&Gz, &Dest, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Dest.join("not.txt")).unwrap(), b"gz icerik");

		let Tgz = Out.join("p.tar.gz");
		{
			let Enc = flate2::write::GzEncoder::new(File::create(&Tgz).unwrap(), flate2::Compression::default());
			let mut Tb = tar::Builder::new(Enc);
			let mut H = tar::Header::new_gnu();
			H.set_size(3);
			H.set_mode(0o644);
			Tb.append_data(&mut H, "k/x.txt", &b"abc"[..]).unwrap();
			Tb.into_inner().unwrap().finish().unwrap();
		}
		assert_eq!(list(&Tgz).unwrap()[0].path, "k/x.txt");
		let Dest = smart_extract_dir(&Tgz);
		assert_eq!(Dest.file_name().unwrap(), "p");
		extract(&Tgz, &Dest, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Dest.join("k/x.txt")).unwrap(), b"abc");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn dates_out_of_range_do_not_stop_an_archive() {

		let D = tmp("tardates");
		let Tgz = D.join("a.tar.gz");
		let Enc = flate2::write::GzEncoder::new(File::create(&Tgz).unwrap(), flate2::Compression::default());
		let mut Tb = tar::Builder::new(Enc);
		for (Name, Secs) in [("far.txt", i64::MAX), ("long_ago.txt", i64::MIN), ("1969.txt", -86_400), ("2020.txt", 1_600_000_000)] {
			let mut H = tar::Header::new_gnu();
			H.set_size(3);
			H.set_mode(0o644);
			H.as_old_mut().mtime[..4].fill(if Secs < 0 { 0xff } else { 0 });
			H.as_old_mut().mtime[0] |= 0x80;
			H.as_old_mut().mtime[4..].copy_from_slice(&Secs.to_be_bytes());
			Tb.append_data(&mut H, Name, &b"abc"[..]).unwrap();
		}
		Tb.into_inner().unwrap().finish().unwrap();
		let Dates: Vec<i64> = list(&Tgz).unwrap().iter().map(|E| E.modified_ms).collect();
		assert_eq!(Dates, [0, 0, -86_400_000, 1_600_000_000_000]);
		let Out = D.join("out");
		extract(&Tgz, &Out, &mut |_| {}, &|| false).unwrap();
		for E in list(&Tgz).unwrap() {
			let F = Out.join(&E.path);
			assert_eq!(fs::read(&F).unwrap(), b"abc", "{}", E.path);
			if E.modified_ms != 0 {
				assert_eq!(mtime_ms(fs::metadata(&F).unwrap().modified().unwrap()), E.modified_ms, "{}", E.path);
			}
		}

		let mut E = sevenz_rust2::ArchiveEntry::new_file("a.txt");
		E.has_last_modified_date = true;
		E.last_modified_date = u64::MAX.into();
		assert_eq!(nt_mtime(&E), None);
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn tar_listing_drops_dot_slash() {

		let D = tmp("tardot");
		let Arch = D.join("a.tar");
		let mut Tb = tar::Builder::new(File::create(&Arch).unwrap());
		let mut Put = |Name: &str, Dir: bool, Data: &[u8]| {
			let mut H = tar::Header::new_gnu();
			H.as_old_mut().name[..Name.len()].copy_from_slice(Name.as_bytes());
			H.set_entry_type(if Dir { tar::EntryType::Directory } else { tar::EntryType::Regular });
			H.set_size(Data.len() as u64);
			H.set_mode(0o644);
			H.set_cksum();
			Tb.append(&H, Data).unwrap();
		};
		Put("./", true, b"");
		Put("./a.log", false, b"abc");
		Put("./sub/b.log", false, b"de");
		Tb.finish().unwrap();
		let mut Paths: Vec<String> = list(&Arch).unwrap().into_iter().map(|E| E.path).collect();
		Paths.sort();
		assert_eq!(Paths, ["a.log", "sub/b.log"]);
		let _ = fs::remove_dir_all(&D);

	}

	fn pw_opts(P: &str) -> Options {
		Options { password: Some(P.to_string()), ..Default::default() }
	}

	fn is_pw(E: &anyhow::Error, Want: PasswordError) -> bool {
		E.downcast_ref::<PasswordError>() == Some(&Want)
	}

	fn password_roundtrip(Format: Format, Name: &str) {

		let Root = make_tree();
		let Out = tmp("pw");
		let Arch = Out.join(Name);
		let Co = CompressOptions { password: Some("gizli-şifre 1".into()), ..Default::default() };
		compress_with(&[Root.clone()], &Arch, Format, 5, &Co, &mut |_| {}, &|| false).unwrap();
		assert!(needs_password(&Arch).unwrap());

		let Dest = Out.join("d");
		let E = extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap_err();
		assert!(is_pw(&E, PasswordError::Required), "{E:?}");
		let E = extract_with(&Arch, &Dest, &pw_opts("yanlis"), &mut |_| {}, &|| false).unwrap_err();
		assert!(is_pw(&E, PasswordError::Wrong), "{E:?}");
		assert!(!Dest.join("proje/a.txt").exists());

		match Format {
			Format::Zip => {
				let L = list(&Arch).unwrap();
				assert!(L.iter().any(|E| E.path.ends_with("a.txt")));
				assert!(L.iter().filter(|E| !E.is_dir).all(|E| E.encrypted), "{L:?}");
			}
			_ => {
				let E = list(&Arch).unwrap_err();
				assert!(is_pw(&E, PasswordError::Required), "{E:?}");
				let E = list_with(&Arch, &pw_opts("yanlis")).unwrap_err();
				assert!(is_pw(&E, PasswordError::Wrong), "{E:?}");
			}
		}
		let L = list_with(&Arch, &pw_opts("gizli-şifre 1")).unwrap();
		assert!(L.iter().any(|E| E.path.trim_end_matches('/') == "proje/sub/deep/c.txt"), "{L:?}");

		let Es = extract_with(&Arch, &Dest, &pw_opts("gizli-şifre 1"), &mut |_| {}, &|| false).unwrap();
		assert_eq!(Es.files, 4);
		assert_same(&Root, &Dest.join("proje"));
		let _ = fs::remove_dir_all(Root.parent().unwrap());
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn zip_password_roundtrip() {
		password_roundtrip(Format::Zip, "p.zip");
	}

	#[test]
	fn sevenz_password_roundtrip() {
		password_roundtrip(Format::SevenZ, "p.7z");
	}

	#[test]
	fn sevenz_content_only_encrypted() {

		let Out = tmp("7zcontent");
		let Arch = Out.join("c.7z");
		let mut Sw = sevenz_rust2::ArchiveWriter::create(&Arch).unwrap();
		Sw.set_content_methods(sz_content_methods(5, Some("gizli")));
		Sw.set_encrypt_header(false);
		Sw.push_archive_entry(sevenz_rust2::ArchiveEntry::new_file("a.txt"), Some(&b"merhaba"[..])).unwrap();
		Sw.finish().unwrap();
		assert!(needs_password(&Arch).unwrap());
		let L = list(&Arch).unwrap();
		assert!(L.iter().any(|e| e.path == "a.txt" && e.encrypted), "{L:?}");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn zip_zipcrypto_read() {

		let Out = tmp("zc");
		let Arch = Out.join("z.zip");
		{
			let mut Zw = zip::ZipWriter::new(File::create(&Arch).unwrap());
			use zip::unstable::write::FileOptionsExt;
			let O = zip::write::SimpleFileOptions::default().with_deprecated_encryption(b"pw").unwrap();
			Zw.start_file("x.txt", O).unwrap();
			Zw.write_all(b"zipcrypto icerik").unwrap();
			Zw.finish().unwrap();
		}
		assert!(needs_password(&Arch).unwrap());
		let E = extract(&Arch, &Out.join("d"), &mut |_| {}, &|| false).unwrap_err();
		assert!(is_pw(&E, PasswordError::Required));
		let E = extract_with(&Arch, &Out.join("d"), &pw_opts("nope"), &mut |_| {}, &|| false).unwrap_err();
		assert!(is_pw(&E, PasswordError::Wrong), "{E:?}");
		extract_with(&Arch, &Out.join("d"), &pw_opts("pw"), &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Out.join("d/x.txt")).unwrap(), b"zipcrypto icerik");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn check_password_zip_and_7z() {

		let Root = make_tree();
		for (Fmt, Name) in [(Format::Zip, "c.zip"), (Format::SevenZ, "c.7z")] {
			let Out = tmp("chk");
			let Arch = Out.join(Name);
			let Co = CompressOptions { password: Some("doğru".into()), ..Default::default() };
			compress_with(&[Root.clone()], &Arch, Fmt, 5, &Co, &mut |_| {}, &|| false).unwrap();
			check_password(&Arch, &pw_opts("doğru")).unwrap();
			let E = check_password(&Arch, &pw_opts("yanlış")).unwrap_err();
			assert!(is_pw(&E, PasswordError::Wrong), "{Name}: {E:?}");
			let _ = fs::remove_dir_all(&Out);
		}

	}

	#[test]
	fn password_unsupported_for_tar_zst_and_plain_probe() {

		let Root = make_tree();
		let Out = tmp("pwz");
		let Co = CompressOptions { password: Some("x".into()), ..Default::default() };
		let E = compress_with(&[Root.clone()], &Out.join("a.tar.zst"), Format::TarZst, 5, &Co, &mut |_| {}, &|| false).unwrap_err();
		assert!(E.to_string().contains("parolayı desteklemiyor"));
		assert!(!Out.join("a.tar.zst").exists());
		compress(&[Root.clone()], &Out.join("a.7z"), Format::SevenZ, 3, &mut |_| {}, &|| false).unwrap();
		compress(&[Root.clone()], &Out.join("a.zip"), Format::Zip, 3, &mut |_| {}, &|| false).unwrap();
		assert!(!needs_password(&Out.join("a.7z")).unwrap() && !needs_password(&Out.join("a.zip")).unwrap());
		let _ = fs::remove_dir_all(Root.parent().unwrap());
		let _ = fs::remove_dir_all(&Out);

	}

	fn split_into(file: &Path, Dir: &Path, Stem: &str, n: usize) -> PathBuf {

		let Data = fs::read(file).unwrap();
		let Chunk = Data.len().div_ceil(n);
		for (I, C) in Data.chunks(Chunk).enumerate() {
			fs::write(Dir.join(format!("{Stem}.{:03}", I + 1)), C).unwrap();
		}
		Dir.join(format!("{Stem}.001"))

	}

	fn split_roundtrip(Format: Format, Name: &str, SplitStem: &str, Password: Option<&str>) {

		let Root = make_tree();
		let Out = tmp("split");
		let Arch = Out.join(Name);
		let Co = CompressOptions { password: Password.map(str::to_string), ..Default::default() };
		compress_with(&[Root.clone()], &Arch, Format, 0, &Co, &mut |_| {}, &|| false).unwrap();
		let Parts = Out.join("parts");
		fs::create_dir_all(&Parts).unwrap();
		let First = split_into(&Arch, &Parts, SplitStem, 3);
		assert_eq!(volume_set(&First).len(), 3);
		assert_eq!(volume_set(&Parts.join(format!("{SplitStem}.002"))).len(), 3);
		assert!(is_supported(&First), "{First:?}");
		assert!(!is_supported(&Parts.join(format!("{SplitStem}.002"))));
		let Opts = Options { password: Password.map(str::to_string), ..Default::default() };
		let L = list_with(&First, &Opts).unwrap();
		assert!(L.iter().any(|e| e.path.trim_end_matches('/') == "proje/sub/b.txt"), "{L:?}");
		let Dest = Out.join("d");
		let Es = extract_with(&First, &Dest, &Opts, &mut |_| {}, &|| false).unwrap();
		assert_eq!(Es.files, 4);
		assert_same(&Root, &Dest.join("proje"));
		assert_eq!(needs_password(&First).unwrap(), Password.is_some());
		let _ = fs::remove_dir_all(Root.parent().unwrap());
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn split_7z_volumes() {
		split_roundtrip(Format::SevenZ, "a.7z", "a.7z", None);
	}

	#[test]
	fn split_zip_volumes() {
		split_roundtrip(Format::Zip, "a.zip", "a.zip", None);
	}

	#[test]
	fn split_name_without_inner_extension_uses_magic() {

		split_roundtrip(Format::SevenZ, "a.7z", "yedek", None);
		split_roundtrip(Format::Zip, "a.zip", "yedek", None);

	}

	#[test]
	fn split_encrypted_volumes() {

		split_roundtrip(Format::SevenZ, "a.7z", "s.7z", Some("pw 1"));
		split_roundtrip(Format::Zip, "a.zip", "s.zip", Some("pw 1"));

	}

	#[test]
	fn split_tar_zst_volumes_and_extract_dir_name() {

		let Root = make_tree();
		let Out = tmp("splittar");
		let Arch = Out.join("t.tar.zst");
		compress(&[Root.clone()], &Arch, Format::TarZst, 3, &mut |_| {}, &|| false).unwrap();
		let First = split_into(&Arch, &Out, "t.tar.zst", 2);
		assert_eq!(smart_extract_dir(&First).file_name().unwrap().to_string_lossy(), "t");
		let Dest = Out.join("d");
		assert_eq!(extract(&First, &Dest, &mut |_| {}, &|| false).unwrap().files, 4);
		assert_same(&Root, &Dest.join("proje"));
		let _ = fs::remove_dir_all(Root.parent().unwrap());
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn volume_reader_seek_and_read() {

		let Out = tmp("vr");
		fs::write(Out.join("x.001"), b"0123").unwrap();
		fs::write(Out.join("x.002"), b"").unwrap();
		fs::write(Out.join("x.003"), b"456789").unwrap();
		let Set = volume_set(&Out.join("x.001"));
		assert_eq!(Set.len(), 3);
		let mut R = volume::VolumeReader::open(&Set).unwrap();
		let mut All = Vec::new();
		R.read_to_end(&mut All).unwrap();
		assert_eq!(All, b"0123456789");
		R.seek(SeekFrom::Start(3)).unwrap();
		let mut B = [0u8; 3];
		R.read_exact(&mut B).unwrap();
		assert_eq!(&B, b"345");
		assert_eq!(R.seek(SeekFrom::End(-2)).unwrap(), 8);
		let mut T = Vec::new();
		R.read_to_end(&mut T).unwrap();
		assert_eq!(T, b"89");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn rar_list_extract_single_volume() {

		use rar::fixture::{Item, volume};
		let Out = tmp("rar");
		let Arch = Out.join("proje.rar");
		let Big: Vec<u8> = (0..300_000u32).map(|I| (I % 251) as u8).collect();
		fs::write(
			&Arch,
			volume(
				&[
					Item::Dir("proje"),
					Item::File("proje/a.txt", b"merhaba rar"),
					Item::Dir("proje/sub"),
					Item::File("proje/sub/b\u{15f}.bin", &Big),
				],
				0,
				false,
			),
		)
		.unwrap();
		assert!(is_supported(&Arch));
		assert!(!needs_password(&Arch).unwrap());
		let L = list(&Arch).unwrap();
		assert_eq!(L.len(), 4, "{L:?}");
		assert!(L.iter().any(|E| E.path == "proje" && E.is_dir));
		let B = L.iter().find(|E| E.path == "proje/sub/b\u{15f}.bin").unwrap();
		assert_eq!((B.size, B.is_dir), (300_000, false));

		let Dest = smart_extract_dir(&Arch);
		assert_eq!(Dest.file_name().unwrap(), "proje");
		let Es = extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap();
		assert_eq!(Es.files, 2);
		assert_eq!(fs::read(Dest.join("proje/a.txt")).unwrap(), b"merhaba rar");
		assert_eq!(fs::read(Dest.join("proje/sub/b\u{15f}.bin")).unwrap(), Big);
		let Es = extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap();
		assert_eq!(Es.renamed, 2);
		assert!(Dest.join("proje/a (2).txt").exists());
		let C = extract(&Arch, &Out.join("c"), &mut |_| {}, &|| true).unwrap_err();
		assert!(C.downcast_ref::<Cancelled>().is_some(), "{C:?}");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn rar_winrar_archives_via_rarchive() {

		let Corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/winrar");
		if !Corpus.join("testfile.rar5.rar").exists() {
			eprintln!("skipped: tests/data/winrar is not in the repository");
			return;
		}
		for Name in [
			"testfile.rar5.rar",
			"testfile.rar5.solid.cbr",
			"testfile.rar5.rr.cbr",
			"testfile.rar3.solid.rar",
			"testfile.rar3.rr.rar",
			"testfile.rar3.locked.rar",
			"testfile.rar3.av.rar",
		] {
			let Out = tmp("rarw");
			let Es = extract(&Corpus.join(Name), &Out, &mut |_| {}, &|| false).unwrap();
			assert!(Es.files >= 1, "{Name}");
			for E in list(&Corpus.join(Name)).unwrap() {
				let Got = fs::read(Out.join(&E.path)).unwrap();
				assert_eq!(Got, fs::read(Corpus.join(&E.path)).unwrap(), "{Name}: {}", E.path);
				assert!(E.modified_ms > 946_684_800_000, "{Name}: {} has no time", E.path);
				let Mt = fs::metadata(Out.join(&E.path)).unwrap().modified().unwrap();
				assert_eq!(mtime_ms(Mt) / 1000, E.modified_ms / 1000, "{Name}: {}", E.path);
			}
			let _ = fs::remove_dir_all(&Out);
		}

	}

	#[test]
	fn rar4_encrypted_via_rarchive() {

		let Arch = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/rar4-enc.rar");
		let Pw = |P: &str| Options { password: Some(P.into()), ..Default::default() };
		assert!(needs_password(&Arch).unwrap());
		let E = check_password(&Arch, &Pw("yanlış")).unwrap_err();
		assert_eq!(E.downcast_ref::<PasswordError>(), Some(&PasswordError::Wrong), "{E:?}");
		let Out = tmp("rar4enc");
		let E = extract_with(&Arch, &Out, &Pw("yanlış"), &mut |_| {}, &|| false).unwrap_err();
		assert_eq!(E.downcast_ref::<PasswordError>(), Some(&PasswordError::Wrong), "{E:?}");
		assert!(fs::read_dir(&Out).map_or(true, |mut d| d.next().is_none()), "nothing written");
		check_password(&Arch, &Pw("parola ✓ 123")).unwrap();
		let Es = extract_with(&Arch, &Out, &Pw("parola ✓ 123"), &mut |_| {}, &|| false).unwrap();
		assert!(Es.files >= 1);
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn rar_encrypted_via_rarchive() {

		let Corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/generated");
		let Pw = |P: &str| Options { password: Some(P.into()), ..Default::default() };
		for Name in ["enc-files.rar", "enc-solid-headers.rar"] {
			let Arch = Corpus.join(Name);
			assert!(needs_password(&Arch).unwrap(), "{Name}");
			let Out = tmp("rarenc");
			let E = extract_with(&Arch, &Out, &Options::default(), &mut |_| {}, &|| false).unwrap_err();
			assert_eq!(E.downcast_ref::<PasswordError>(), Some(&PasswordError::Required), "{Name}: {E:?}");
			let E = check_password(&Arch, &Pw("yanlış")).unwrap_err();
			assert_eq!(E.downcast_ref::<PasswordError>(), Some(&PasswordError::Wrong), "{Name}: {E:?}");
			let E = extract_with(&Arch, &Out, &Pw("yanlış"), &mut |_| {}, &|| false).unwrap_err();
			assert_eq!(E.downcast_ref::<PasswordError>(), Some(&PasswordError::Wrong), "{Name}: {E:?}");
			assert!(fs::read_dir(&Out).map_or(true, |mut d| d.next().is_none()), "{Name}: wrote files with a wrong password");
			check_password(&Arch, &Pw("şifre 123")).unwrap();
			let Es = extract_with(&Arch, &Out, &Pw("şifre 123"), &mut |_| {}, &|| false).unwrap();
			assert_eq!(Es.files, 3, "{Name}");
			for F in ["a.txt", "klasör/b.bin", "klasör/boş.txt"] {
				assert_eq!(fs::read(Out.join(F)).unwrap(), fs::read(Corpus.join("src").join(F)).unwrap(), "{Name}: {F}");
			}
			let _ = fs::remove_dir_all(&Out);
		}

	}

	#[test]
	fn rar_split_volumes_via_rarchive() {

		let Vols = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/volumes");
		for (Open, Pw) in [("vol.part2.rar", None), ("vol-solid.r00", None), ("vol-enc.part3.rar", Some("parça şifresi"))] {
			let Out = tmp("rarvol");
			let Opts = Options { password: Pw.map(Into::into), ..Default::default() };
			let Es = extract_with(&Vols.join(Open), &Out, &Opts, &mut |_| {}, &|| false).unwrap();
			assert_eq!(Es.files, 3, "{Open}");
			for F in ["gürültü.bin", "metin.txt", "küçük.txt"] {
				assert_eq!(fs::read(Out.join(F)).unwrap(), fs::read(Vols.join("src").join(F)).unwrap(), "{Open}: {F}");
			}
			let _ = fs::remove_dir_all(&Out);
		}

	}

	#[test]
	fn rar_multi_volume_part_naming() {

		use rar::fixture::{Item, volume};
		let Out = tmp("rarmv");
		fs::write(Out.join("m.part1.rar"), volume(&[Item::File("bir.txt", b"1")], 0, true)).unwrap();
		fs::write(Out.join("m.part2.rar"), volume(&[Item::File("iki.txt", b"22")], 1, false)).unwrap();
		for Open in ["m.part1.rar", "m.part2.rar"] {
			let P = Out.join(Open);
			assert!(is_supported(&P));
			let names: Vec<String> = list(&P).unwrap().into_iter().map(|E| E.path).collect();
			assert_eq!(names, ["bir.txt", "iki.txt"], "{Open}");
		}
		assert_eq!(volume_set(&Out.join("m.part2.rar")).len(), 2);
		assert_eq!(smart_extract_dir(&Out.join("m.part1.rar")).file_name().unwrap(), "m");
		let Dest = Out.join("d");
		assert_eq!(extract(&Out.join("m.part2.rar"), &Dest, &mut |_| {}, &|| false).unwrap().files, 2);
		assert_eq!(fs::read(Dest.join("iki.txt")).unwrap(), b"22");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn rar_old_style_volume_names() {

		use rar::fixture::{Item, volume};
		let Out = tmp("rarold");
		fs::write(Out.join("o.rar"), volume(&[Item::File("a.txt", b"a")], 0, true)).unwrap();
		fs::write(Out.join("o.r00"), volume(&[Item::File("b.txt", b"b")], 1, false)).unwrap();
		assert_eq!(volume_set(&Out.join("o.r00")).len(), 2);
		assert_eq!(volume_set(&Out.join("o.rar")).len(), 2);
		assert!(is_supported(&Out.join("o.r00")));
		let names: Vec<String> = list(&Out.join("o.r00")).unwrap().into_iter().map(|E| E.path).collect();
		assert_eq!(names, ["a.txt", "b.txt"]);
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn rar_garbage_is_an_error_not_a_panic() {

		let Out = tmp("rarbad");
		fs::write(Out.join("kotu.rar"), b"bu bir rar degil").unwrap();
		assert!(list(&Out.join("kotu.rar")).is_err());
		let E = extract(&Out.join("kotu.rar"), &Out.join("d"), &mut |_| {}, &|| false).unwrap_err();
		assert!(E.to_string().contains("arşiv değil"), "{E}");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn rar_refusals_explain_themselves() {

		let Out = tmp("rarwhy");
		let Vols = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/volumes");
		for F in ["vol.part1.rar", "vol.part2.rar"] {
			fs::copy(Vols.join(F), Out.join(F)).unwrap();
		}
		let Dest = Out.join("d");
		let E = extract(&Out.join("vol.part1.rar"), &Dest, &mut |_| {}, &|| false).unwrap_err();
		assert!(E.to_string().contains("parçası eksik"), "{E}");
		assert!(!Dest.exists() || fs::read_dir(&Dest).unwrap().next().is_none(), "nothing written");
		assert!(!list(&Out.join("vol.part1.rar")).unwrap().is_empty());

		let mut Old = b"RE~^".to_vec();
		Old.extend_from_slice(&[0u8; 64]);
		fs::write(Out.join("eski.rar"), &Old).unwrap();
		let E = extract(&Out.join("eski.rar"), &Out.join("d2"), &mut |_| {}, &|| false).unwrap_err();
		assert!(E.to_string().contains("RAR 1.3/1.4"), "{E}");
		let _ = fs::remove_dir_all(&Out);

	}

	fn make_iso(path: &Path, Joliet: bool, RockRidge: bool) -> Vec<u8> {

		use hadris_fs::{Content, Node, Tree};
		use hadris_iso::{IsoId, IsoOptions};
		let Big: Vec<u8> = (0..100_000u32).map(|I| (I % 253) as u8).collect();
		let mut tree = Tree::new();
		tree.insert("readme.txt", Node::file(Content::bytes("merhaba iso"))).unwrap();
		tree.insert("docs/big.bin", Node::file(Content::bytes(Big.clone()))).unwrap();
		tree.insert("docs/T\u{fc}rk\u{e7}e uzun dosya ad\u{131}.txt", Node::file(Content::bytes("uzun ad"))).unwrap();
		tree.insert("bos", Node::dir()).unwrap();
		tree.insert("a/b/c/derin.txt", Node::file(Content::bytes("derin"))).unwrap();
		let mut O = IsoOptions::default().with_id(IsoId::Volume, "TEST");
		if Joliet {
			O = O.with_joliet();
		}
		if RockRidge {
			O = O.with_rock_ridge();
		}
		let file = fs::File::options().read(true).write(true).create(true).truncate(true).open(path).unwrap();
		hadris_iso::sync::write(hadris_storage::host::FileDevice::new(file).unwrap(), &tree, &O).unwrap();
		Big

	}

	fn check_iso(First: &Path, Big: &[u8], LongNames: bool) {

		let L = list(First).unwrap();
		let Find = |n: &str| L.iter().find(|E| E.path.eq_ignore_ascii_case(n));
		assert!(Find("docs").is_some_and(|E| E.is_dir), "{L:?}");
		assert!(Find("bos").is_some_and(|E| E.is_dir), "{L:?}");
		assert_eq!(Find("docs/big.bin").map(|E| (E.size, E.is_dir)), Some((100_000, false)), "{L:?}");
		assert!(Find("a/b/c/derin.txt").is_some(), "{L:?}");
		let Long = "docs/T\u{fc}rk\u{e7}e uzun dosya ad\u{131}.txt";
		assert_eq!(Find(Long).is_some(), LongNames, "{L:?}");
		assert!(L.iter().all(|E| !E.path.contains(';')), "{L:?}");

		let Out = First.parent().unwrap().join("cikti");
		let Es = extract(First, &Out, &mut |_| {}, &|| false).unwrap();
		assert_eq!(Es.files, if LongNames { 4 } else { 3 + 1 });
		let Docs = fs::read_dir(&Out).unwrap().map(|E| E.unwrap().file_name().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
		assert!(Docs.contains(&"docs".to_string()), "{Docs:?}");
		let DocsDir = fs::read_dir(&Out).unwrap().map(|E| E.unwrap().path()).find(|P| P.file_name().unwrap().to_string_lossy().eq_ignore_ascii_case("docs")).unwrap();
		let Bigf = fs::read_dir(&DocsDir).unwrap().map(|E| E.unwrap().path()).find(|P| P.file_name().unwrap().to_string_lossy().eq_ignore_ascii_case("big.bin")).unwrap();
		assert_eq!(fs::read(Bigf).unwrap(), Big);
		let Es2 = extract(First, &Out, &mut |_| {}, &|| false).unwrap();
		assert_eq!(Es2.renamed, Es.files);

	}

	#[test]
	fn iso_joliet_and_rock_ridge_and_primary() {
		for (Joliet, Rr, Long) in [(true, false, true), (true, true, true), (false, false, false)] {
			let Out = tmp("iso");
			let Iso = Out.join("disk.iso");
			let Big = make_iso(&Iso, Joliet, Rr);
			assert!(is_supported(&Iso));
			check_iso(&Iso, &Big, Long);
			if Joliet && !Rr {
				let L = list(&Iso).unwrap();
				assert!(L.iter().any(|e| e.path == "docs/T\u{fc}rk\u{e7}e uzun dosya ad\u{131}.txt"), "{L:?}");
			}
			let _ = fs::remove_dir_all(&Out);
		}
	}

	#[test]
	fn iso_split_volumes() {

		let Out = tmp("isosplit");
		let Iso = Out.join("disk.iso");
		let Big = make_iso(&Iso, true, false);
		let Parts = Out.join("p");
		fs::create_dir_all(&Parts).unwrap();
		let First = split_into(&Iso, &Parts, "disk.iso", 3);
		check_iso(&First, &Big, true);
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn udf_only_image_in_iso_file() {

		use hadris_fs::{Content, Node, Tree};
		use hadris_udf::{UdfId, UdfOptions};
		let Out = tmp("udf");
		let mut tree = Tree::new();
		tree.insert("Windows Kurulum/sources/install.wim", Node::file(Content::bytes(vec![9u8; 50_000]))).unwrap();
		tree.insert("T\u{fc}rk\u{e7}e.txt", Node::file(Content::bytes("udf"))).unwrap();
		let O = UdfOptions::default().with_id(UdfId::Volume, "UDFTEST");
		let file = fs::File::options().read(true).write(true).create(true).truncate(true).open(Out.join("w.iso")).unwrap();
		hadris_udf::sync::write(hadris_storage::host::FileDevice::new(file).unwrap(), &tree, &O).unwrap();
		let L = list(&Out.join("w.iso")).unwrap();
		assert!(L.iter().any(|e| e.path == "Windows Kurulum/sources/install.wim" && e.size == 50_000), "{L:?}");
		assert!(L.iter().any(|e| e.path == "T\u{fc}rk\u{e7}e.txt"), "{L:?}");
		let Es = extract(&Out.join("w.iso"), &Out.join("d"), &mut |_| {}, &|| false).unwrap();
		assert_eq!(Es.files, 2);
		assert_eq!(fs::read(Out.join("d/Windows Kurulum/sources/install.wim")).unwrap(), vec![9u8; 50_000]);
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn iso_garbage_is_an_error() {

		let Out = tmp("isobad");
		fs::write(Out.join("x.iso"), vec![7u8; 100_000]).unwrap();
		assert!(list(&Out.join("x.iso")).is_err());
		let _ = fs::remove_dir_all(&Out);

	}

	fn make_tar_variant(path: &Path, Kind: &str, Root: &Path) {

		let items = collect(&[Root.to_path_buf()], &[]).unwrap();
		let mut Sink = |_: Progress| {};
		let mut ctx = CompressCtx {
			progress: &mut Sink,
			cancelled: &|| false,
			done: 0,
			total: 0,
			last_emit: 0,
			was_cancelled: false,
			current: String::new(),
		};
		let F = BufWriter::new(File::create(path).unwrap());
		macro_rules! fill {
			($w:expr) => {{
				let mut tb = tar::Builder::new($w);
				for i in &items {
					tar_put(&mut tb, i, &mut ctx).unwrap();
				}
				tb.into_inner().unwrap()
			}};
		}
		match Kind {
			"tar" => fill!(F).flush().unwrap(),
			"tar.gz" => {
				fill!(flate2::write::GzEncoder::new(F, flate2::Compression::new(3))).finish().unwrap().flush().unwrap()
			}
			"tar.xz" => {
				fill!(lzma_rust2::XzWriter::new(F, lzma_rust2::XzOptions::with_preset(1)).unwrap())
					.finish()
					.unwrap()
					.flush()
					.unwrap()
			}
			_ => unreachable!(),
		}

	}

	fn paths_of(Arch: &Path, Opts: &Options) -> Vec<String> {

		let mut V: Vec<String> =
			list_with(Arch, Opts).unwrap().into_iter().map(|E| E.path.trim_end_matches('/').to_string()).collect();
		V.sort();
		V

	}

	fn edit_roundtrip(Name: &str, Make: &dyn Fn(&Path, &Path), Opts: &Options) {

		let Root = make_tree();
		fs::write(Root.join("sifir.txt"), b"").unwrap();
		let Out = tmp("edit");
		let Arch = Out.join(Name);
		Make(&Arch, &Root);
		assert!(is_editable(&Arch), "{Name}");
		let Before = paths_of(&Arch, Opts);

		let Src = tmp("editsrc");
		fs::create_dir_all(Src.join("ek")).unwrap();
		fs::write(Src.join("ek/x.txt"), "yeni x").unwrap();
		fs::write(Src.join("ek/a.txt"), "yeni a").unwrap();
		fs::write(Src.join("b.txt"), "yeni b").unwrap();

		let St = add(&Arch, &[Src.join("ek"), Src.join("b.txt")], "proje/sub", Opts, &mut |_| {}, &|| false).unwrap();
		assert_eq!((St.added_files, St.added_dirs, St.renamed), (3, 1, 1), "{St:?}");
		let After = paths_of(&Arch, Opts);
		for Want in ["proje/sub/ek", "proje/sub/ek/x.txt", "proje/sub/ek/a.txt", "proje/sub/b (2).txt", "proje/sub/b.txt", "proje/a.txt", "proje/sifir.txt"] {
			assert!(After.iter().any(|p| p == Want), "{Name}: {Want} yok: {After:?}");
		}
		assert_eq!(After.len(), Before.len() + 4, "{Name}");
		assert!(!Out.join(format!("{Name}.part")).exists());

		let St = add(&Arch, &[Src.join("ek")], "proje/sub", Opts, &mut |_| {}, &|| false).unwrap();
		assert_eq!(St.renamed, 1);
		assert!(paths_of(&Arch, Opts).iter().any(|p| p == "proje/sub/ek (2)/x.txt"));

		add(&Arch, &[Src.join("b.txt")], "", Opts, &mut |_| {}, &|| false).unwrap();
		assert!(paths_of(&Arch, Opts).iter().any(|p| p == "b.txt"));

		let Dest = Out.join("d1");
		extract_with(&Arch, &Dest, Opts, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Dest.join("proje/sub/ek/x.txt")).unwrap(), b"yeni x");
		assert_eq!(fs::read(Dest.join("proje/sub/b (2).txt")).unwrap(), b"yeni b");
		assert_eq!(fs::read(Dest.join("proje/sub/b.txt")).unwrap(), b"ikinci");
		assert_eq!(fs::read(Dest.join("proje/big.bin")).unwrap(), fs::read(Root.join("big.bin")).unwrap());
		assert_eq!(fs::read(Dest.join("proje/sifir.txt")).unwrap(), b"");
		assert_eq!(fs::read(Dest.join("proje/sub/deep/c.txt")).unwrap(), "çğüşiö unicode içerik".as_bytes());
		assert!(Dest.join("proje/empty").is_dir());

		let Clashes = add_clashes(&Arch, &[Src.join("b.txt"), Src.join("ek"), Src.join("yok.txt")], "proje/sub", Opts).unwrap();
		let names: Vec<(&str, bool)> = Clashes.iter().map(|(n, E)| (n.as_str(), E.is_dir)).collect();
		assert_eq!(names, [("b.txt", false), ("ek", true)], "{Name}");
		fs::write(Src.join("b.txt"), "yerine b").unwrap();
		fs::remove_file(Src.join("ek/a.txt")).unwrap();
		let Count = paths_of(&Arch, Opts).len();
		let St = add_with(&Arch, &[Src.join("b.txt"), Src.join("ek")], "proje/sub", Opts, &|_| Taken::Replace, &mut |_| {}, &|| false).unwrap();
		assert_eq!(St.renamed, 0, "{Name}: {St:?}");
		let Now = paths_of(&Arch, Opts);
		assert!(Now.iter().any(|p| p == "proje/sub/ek/x.txt") && !Now.iter().any(|p| p == "proje/sub/ek/a.txt"), "{Name}: {Now:?}");
		assert_eq!(Now.len(), Count - 1, "{Name}: the old ek/a.txt went, nothing was doubled: {Now:?}");
		let St = add_with(&Arch, &[Src.join("b.txt")], "proje/sub", Opts, &|_| Taken::Skip, &mut |_| {}, &|| false).unwrap();
		assert_eq!(St.added_files, 0, "{Name}");
		let Dest = Out.join("d1b");
		extract_with(&Arch, &Dest, Opts, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Dest.join("proje/sub/b.txt")).unwrap(), b"yerine b", "{Name}");
		fs::write(Src.join("ek/a.txt"), "yeni a").unwrap();

		let BytesBefore = fs::read(&Arch).unwrap();
		let St = delete(&Arch, &["proje/sub".into(), "proje/a.txt".into()], Opts, &mut |_| {}, &|| false).unwrap();
		assert!(St.removed >= 6, "{Name}: {St:?}");
		let Left = paths_of(&Arch, Opts);
		assert!(!Left.iter().any(|p| p.starts_with("proje/sub") || p == "proje/a.txt"), "{Name}: {Left:?}");
		assert!(Left.iter().any(|p| p == "proje/big.bin") && Left.iter().any(|p| p == "b.txt"), "{Name}: {Left:?}");
		let Dest = Out.join("d2");
		extract_with(&Arch, &Dest, Opts, &mut |_| {}, &|| false).unwrap();
		assert!(!Dest.join("proje/sub").exists() && !Dest.join("proje/a.txt").exists());
		assert_eq!(fs::read(Dest.join("proje/big.bin")).unwrap().len(), 700_000);
		assert_ne!(fs::read(&Arch).unwrap(), BytesBefore);

		let Same = fs::read(&Arch).unwrap();
		let St = delete(&Arch, &["yok/boyle/bir/yol".into()], Opts, &mut |_| {}, &|| false).unwrap();
		assert_eq!(St.removed, 0);
		assert_eq!(fs::read(&Arch).unwrap(), Same);

		let E = add(&Arch, &[Src.join("ek")], "", Opts, &mut |_| {}, &|| true).unwrap_err();
		assert!(E.downcast_ref::<Cancelled>().is_some(), "{Name}: {E:?}");
		let E = delete(&Arch, &["proje".into()], Opts, &mut |_| {}, &|| true).unwrap_err();
		assert!(E.downcast_ref::<Cancelled>().is_some(), "{Name}: {E:?}");
		assert_eq!(fs::read(&Arch).unwrap(), Same);
		assert!(!Out.join(format!("{Name}.part")).exists());
		assert_eq!(fs::read_dir(&Out).unwrap().filter(|E| E.as_ref().unwrap().path().is_file()).count(), 1);

		let _ = fs::remove_dir_all(Root.parent().unwrap());
		let _ = fs::remove_dir_all(&Src);
		let _ = fs::remove_dir_all(&Out);

	}

	fn make_with(Format: Format) -> impl Fn(&Path, &Path) {
		move |Arch, Root| {
			compress(&[Root.to_path_buf()], Arch, Format, 3, &mut |_| {}, &|| false).unwrap();
		}
	}

	#[test]
	fn edit_zip() {
		edit_roundtrip("e.zip", &make_with(Format::Zip), &Options::default());
	}

	#[test]
	fn edit_7z() {
		edit_roundtrip("e.7z", &make_with(Format::SevenZ), &Options::default());
	}

	#[test]
	fn edit_tar_zst() {
		edit_roundtrip("e.tar.zst", &make_with(Format::TarZst), &Options::default());
	}

	#[test]
	fn edit_tar_bz2() {

		let Make = |Arch: &Path, Root: &Path| {
			let F = fs::File::create(Arch).unwrap();
			let Enc = bzip2::write::BzEncoder::new(F, bzip2::Compression::new(6));
			let mut B = tar::Builder::new(Enc);
			let Name = Root.file_name().unwrap().to_string_lossy().into_owned();
			B.append_dir_all(&Name, Root).unwrap();
			B.into_inner().unwrap().finish().unwrap();
		};
		edit_roundtrip("e.tar.bz2", &Make, &Options::default());

	}

	#[test]
	fn single_bz2_file() {

		let D = tmp("bz2one");
		let Arch = D.join("not defteri.txt.bz2");
		let Data: Vec<u8> = (0..200_000u32).map(|I| (I % 97) as u8).collect();
		let mut Enc = bzip2::write::BzEncoder::new(fs::File::create(&Arch).unwrap(), bzip2::Compression::new(9));
		std::io::Write::write_all(&mut Enc, &Data).unwrap();
		Enc.finish().unwrap();
		assert!(is_supported(&Arch));
		let Out = D.join("çıktı");
		extract(&Arch, &Out, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Out.join("not defteri.txt")).unwrap(), Data);
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn edit_tar_family() {
		for (Name, Kind) in [("e.tar", "tar"), ("e.tar.gz", "tar.gz"), ("e.tar.xz", "tar.xz")] {
			edit_roundtrip(Name, &|Arch, Root| make_tar_variant(Arch, Kind, Root), &Options::default());
		}
	}

	#[test]
	fn edit_encrypted_archives_keep_protection() {

		let Pw = Options { password: Some("edit-pw".into()), ..Default::default() };
		for (Name, Format) in [("p.zip", Format::Zip), ("p.7z", Format::SevenZ)] {
			let Co = CompressOptions { password: Some("edit-pw".into()), ..Default::default() };
			edit_roundtrip(Name, &|Arch, Root| {
				compress_with(&[Root.to_path_buf()], Arch, Format, 3, &Co, &mut |_| {}, &|| false).unwrap();
			}, &Pw);

			let Root = make_tree();
			let Out = tmp("editpw");
			let Arch = Out.join(Name);
			compress_with(&[Root.clone()], &Arch, Format, 3, &Co, &mut |_| {}, &|| false).unwrap();
			let Src = Out.join("n.txt");
			fs::write(&Src, "gizli ek").unwrap();
			let Orig = fs::read(&Arch).unwrap();
			let Bad = Options { password: Some("yanlis".into()), ..Default::default() };
			if Format == Format::SevenZ {
				let E = add(&Arch, &[Src.clone()], "", &Bad, &mut |_| {}, &|| false).unwrap_err();
				assert!(is_pw(&E, PasswordError::Wrong), "{E:?}");
				let E = add(&Arch, &[Src.clone()], "", &Options::default(), &mut |_| {}, &|| false).unwrap_err();
				assert!(is_pw(&E, PasswordError::Required), "{E:?}");
				assert_eq!(fs::read(&Arch).unwrap(), Orig);
			}
			add(&Arch, &[Src.clone()], "proje", &Pw, &mut |_| {}, &|| false).unwrap();
			assert!(needs_password(&Arch).unwrap(), "{Name}");
			let Dest = Out.join("d");
			let E = extract(&Arch, &Dest, &mut |_| {}, &|| false).unwrap_err();
			assert!(is_pw(&E, PasswordError::Required), "{Name}: {E:?}");
			extract_with(&Arch, &Dest, &Pw, &mut |_| {}, &|| false).unwrap();
			assert_eq!(fs::read(Dest.join("proje/n.txt")).unwrap(), b"gizli ek");
			assert_eq!(fs::read(Dest.join("proje/a.txt")).unwrap(), b"merhaba dunya");
			let _ = fs::remove_dir_all(Root.parent().unwrap());
			let _ = fs::remove_dir_all(&Out);
		}

	}

	#[test]
	fn edit_unprotected_archive_stays_unprotected() {

		let Root = make_tree();
		let Out = tmp("editnopw");
		let Pw = Options { password: Some("x".into()), ..Default::default() };
		for (Name, Format) in [("a.zip", Format::Zip), ("a.7z", Format::SevenZ)] {
			let Arch = Out.join(Name);
			compress(&[Root.clone()], &Arch, Format, 3, &mut |_| {}, &|| false).unwrap();
			add(&Arch, &[Root.join("a.txt")], "", &Pw, &mut |_| {}, &|| false).unwrap();
			assert!(!needs_password(&Arch).unwrap(), "{Name}");
		}
		let _ = fs::remove_dir_all(Root.parent().unwrap());
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn edit_rejects_unsupported_formats() {

		let Out = tmp("editno");
		let Gz = Out.join("not.txt.gz");
		{
			let mut E = flate2::write::GzEncoder::new(File::create(&Gz).unwrap(), flate2::Compression::default());
			E.write_all(b"x").unwrap();
			E.finish().unwrap();
		}
		fs::write(Out.join("r.rar"), rar::fixture::volume(&[rar::fixture::Item::File("a", b"a")], 0, false)).unwrap();
		fs::write(Out.join("d.iso"), b"x").unwrap();
		fs::write(Out.join("s.zip.001"), b"PK\x03\x04").unwrap();
		let Src = Out.join("n.txt");
		fs::write(&Src, "x").unwrap();
		for F in ["not.txt.gz", "r.rar", "d.iso", "s.zip.001", "yok.docx"] {
			let P = Out.join(F);
			assert!(!is_editable(&P), "{F}");
			let E = add(&P, &[Src.clone()], "", &Options::default(), &mut |_| {}, &|| false).unwrap_err();
			assert!(E.to_string().contains("düzenlenemez"), "{F}: {E}");
			let E = delete(&P, &["a".into()], &Options::default(), &mut |_| {}, &|| false).unwrap_err();
			assert!(E.to_string().contains("düzenlenemez"), "{F}: {E}");
		}
		assert!(is_editable(Path::new("x.zip")) && is_editable(Path::new("x.TAR.XZ")) && is_editable(Path::new("x.7z")));
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn edit_never_adds_archive_to_itself() {

		let Root = make_tree();
		let Arch = Root.join("kendi.zip");
		compress(&[Root.join("a.txt")], &Arch, Format::Zip, 3, &mut |_| {}, &|| false).unwrap();
		add(&Arch, &[Root.clone()], "", &Options::default(), &mut |_| {}, &|| false).unwrap();
		let L = paths_of(&Arch, &Options::default());
		assert!(!L.iter().any(|p| p.ends_with("kendi.zip")), "{L:?}");
		assert!(L.iter().any(|p| p == "proje/sub/b.txt"), "{L:?}");
		let _ = fs::remove_dir_all(Root.parent().unwrap());

	}

	#[test]
	fn formats_listed() {

		assert!(formats().contains(&"7z") && formats().contains(&"tar.zst"));
		assert!(is_supported(Path::new("a.TAR.GZ")) && !is_supported(Path::new("a.docx")));
		for Zip in ["burp.jar", "app.APK", "pkg.1.0.nupkg", "ext.vsix"] {
			assert_eq!(kind_of(Path::new(Zip)), Some(Kind::Zip), "{Zip}");
		}

	}
}
