use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fs;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use anyhow::{Context, Result, bail};

use super::{
	Cancelled, CompressCtx, Item, Kind, Options, PasswordError, Progress, collect, kind_of, names,
	open_7z_archive, open_source, open_stream, sanitize, split_name, sz_content_methods, sz_content_methods_mt,
	sz_is_encrypted, sz_password, sz_put, tar_put, volume, zip_put, zstd_level, CHUNK,
};
use volume::ReadSeek;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditStats {
	pub added_files: u64,
	pub added_dirs: u64,
	pub renamed: u64,
	pub removed: u64,
	pub archive_bytes: u64,
}

pub fn is_editable(path: &Path) -> bool {

	let Name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
	if volume::split_number(&Name).is_some() {
		return false;
	}
	matches!(kind_of(path), Some(Kind::Zip | Kind::SevenZ | Kind::Tar | Kind::TarGz | Kind::TarZst | Kind::TarXz | Kind::TarBz2))

}

fn norm(Name: &str) -> String {
	Name.replace('\\', "/").split('/').filter(|C| !C.is_empty() && *C != ".").collect::<Vec<_>>().join("/")
}

fn join(Dir: &str, Name: &str) -> String {
	if Dir.is_empty() { Name.to_string() } else { format!("{Dir}/{Name}") }
}

pub fn add(
	Archive: &Path,
	Sources: &[PathBuf],
	InnerDir: &str,
	Opts: &Options,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<EditStats> {
	add_with(Archive, Sources, InnerDir, Opts, &|_| crate::Taken::KeepBoth, progress, cancelled)
}

pub fn add_clashes(Archive: &Path, Sources: &[PathBuf], InnerDir: &str, Opts: &Options) -> Result<Vec<(String, crate::ArchiveEntry)>> {

	let Inner = norm(InnerDir);
	let Entries = super::list_with(Archive, Opts)?;
	let mut Out = Vec::new();
	for Src in Sources {
		let Some(Top) = Src.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
		let At = join(&Inner, &Top).to_lowercase();
		let Below = format!("{At}/");
		let mut Found: Option<crate::ArchiveEntry> = None;
		for E in &Entries {
			let n = norm(&E.path).to_lowercase();
			if n == At {
				Found = Some(crate::ArchiveEntry { path: join(&Inner, &Top), ..E.clone() });
				break;
			}
			if Found.is_none() && n.starts_with(&Below) {
				Found = Some(crate::ArchiveEntry { path: join(&Inner, &Top), size: 0, packed: 0, is_dir: true, modified_ms: 0, encrypted: false, is_link: false });
			}
		}
		if let Some(E) = Found {
			Out.push((Top, E));
		}
	}
	Ok(Out)

}

pub fn add_with(
	Archive: &Path,
	Sources: &[PathBuf],
	InnerDir: &str,
	Opts: &Options,
	TakenAs: &dyn Fn(&str) -> crate::Taken,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<EditStats> {

	ensure_editable(Archive)?;
	let _editing = Editing::wait(Archive, cancelled)?;
	if Sources.is_empty() {
		bail!(crate::tr::tr("Eklenecek öğe yok"));
	}
	let Inner = norm(InnerDir);
	if !Inner.is_empty() {
		sanitize(&Inner)?;
	}
	let Part = part_path(Archive);
	let mut Items = collect(Sources, &[Archive.to_path_buf(), Part])?;

	let mut Taken: HashSet<String> = HashSet::new();
	for E in super::list_with(Archive, Opts)? {
		let n = norm(&E.path);
		let mut Acc = String::new();
		for Comp in n.split('/') {
			Acc = join(&Acc, Comp);
			Taken.insert(Acc.to_lowercase());
		}
	}

	let mut Tops: Vec<(String, String)> = Vec::new();
	let mut Renamed = 0u64;
	let mut Replaced: Vec<String> = Vec::new();
	let mut Skipped: HashSet<String> = HashSet::new();
	for It in &Items {
		let Top = It.name.split('/').next().unwrap_or("").to_string();
		if Tops.iter().any(|(O, _)| *O == Top) || Skipped.contains(&Top) {
			continue;
		}
		let IsDir = It.is_dir && !It.name.contains('/');
		let mut New = Top.clone();
		if Taken.contains(&join(&Inner, &Top).to_lowercase()) {
			match TakenAs(&Top) {
				crate::Taken::Skip => {
					Skipped.insert(Top);
					continue;
				}
				crate::Taken::Replace => {
					Replaced.push(join(&Inner, &Top).to_lowercase());
					Tops.push((Top, New));
					continue;
				}
				crate::Taken::As(Name) if !Name.is_empty() && valid_name(&Name).is_ok() => New = Name,
				_ => {}
			}
		}
		let Base = New.clone();
		let mut n = 2;
		while Taken.contains(&join(&Inner, &New).to_lowercase()) {
			let (Stem, Ext) = if IsDir { (Base.as_str(), "") } else { split_name(&Base) };
			New = format!("{Stem} ({n}){Ext}");
			n += 1;
		}
		if New != Top {
			Renamed += 1;
		}
		Taken.insert(join(&Inner, &New).to_lowercase());
		Tops.push((Top, New));
	}
	Items.retain(|It| !Skipped.contains(It.name.split('/').next().unwrap_or("")));
	if Items.is_empty() {
		return Ok(EditStats::default());
	}
	for It in &mut Items {
		let (Top, Rest) = match It.name.split_once('/') {
			Some((T, R)) => (T.to_string(), Some(R.to_string())),
			None => (It.name.clone(), None),
		};
		let New = &Tops.iter().find(|(O, _)| *O == Top).expect("top registered above").1;
		let Name = match Rest {
			Some(R) => format!("{New}/{R}"),
			None => New.clone(),
		};
		It.name = join(&Inner, &Name);
	}

	let AddedFiles = Items.iter().filter(|I| !I.is_dir).count() as u64;
	let AddedDirs = Items.iter().filter(|I| I.is_dir).count() as u64;
	let Below: Vec<String> = Replaced.iter().map(|R| format!("{R}/")).collect();
	let Removed = |Name: &str| {
		let n = norm(Name).to_lowercase();
		Replaced.iter().zip(&Below).any(|(R, B)| n == *R || n.starts_with(B.as_str()))
	};
	let Info = rewrite(Archive, Opts, &Removed, &|_| None, Items, progress, cancelled)?;
	Ok(EditStats { added_files: AddedFiles, added_dirs: AddedDirs, renamed: Renamed, removed: Info.removed, archive_bytes: Info.archive_bytes })

}

pub fn delete(
	Archive: &Path,
	InnerPaths: &[String],
	Opts: &Options,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<EditStats> {

	ensure_editable(Archive)?;
	let _editing = Editing::wait(Archive, cancelled)?;
	let Paths: Vec<String> = InnerPaths.iter().map(|P| norm(P)).filter(|P| !P.is_empty()).collect();
	if Paths.is_empty() {
		bail!(crate::tr::tr("Silinecek öğe yok"));
	}
	let Prefixes: Vec<String> = Paths.iter().map(|P| format!("{P}/")).collect();
	let Removed = |Name: &str| {
		let n = norm(Name);
		Paths.iter().zip(&Prefixes).any(|(P, Pre)| n == *P || n.starts_with(Pre.as_str()))
	};
	let Info = rewrite(Archive, Opts, &Removed, &|_| None, Vec::new(), progress, cancelled)?;
	Ok(EditStats { removed: Info.removed, archive_bytes: Info.archive_bytes, ..Default::default() })

}

fn valid_name(Name: &str) -> Result<()> {

	let Bad = Name.is_empty()
		|| Name == "."
		|| Name == ".."
		|| Name.trim_end_matches(['.', ' ']).is_empty()
		|| Name.chars().any(|C| matches!(C, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || C.is_control());
	if Bad {
		bail!(crate::tr::tr("Geçersiz ad"));
	}
	Ok(())

}

fn existing_names(Archive: &Path, Opts: &Options) -> Result<(HashSet<String>, Vec<String>)> {

	let mut Taken = HashSet::new();
	let mut Raw = Vec::new();
	for E in super::list_with(Archive, Opts)? {
		let n = norm(&E.path);
		let mut Acc = String::new();
		for Comp in n.split('/') {
			Acc = join(&Acc, Comp);
			Taken.insert(Acc.to_lowercase());
		}
		Raw.push(n);
	}
	Ok((Taken, Raw))

}

pub fn rename(
	Archive: &Path,
	From: &str,
	ToName: &str,
	Opts: &Options,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<EditStats> {

	ensure_editable(Archive)?;
	let _editing = Editing::wait(Archive, cancelled)?;
	valid_name(ToName)?;
	let From = norm(From);
	if From.is_empty() {
		bail!(crate::tr::tr("Öğe bulunamadı"));
	}
	let Prefix = format!("{From}/");
	let (Taken, Raw) = existing_names(Archive, Opts)?;
	if !Raw.iter().any(|n| *n == From || n.starts_with(&Prefix)) {
		bail!(crate::tr::tr("Öğe bulunamadı"));
	}
	let Parent = From.rsplit_once('/').map(|(P, _)| P).unwrap_or("");
	let NewFrom = join(Parent, ToName);
	if NewFrom == From {
		return Ok(EditStats { archive_bytes: fs::metadata(Archive).map(|M| M.len()).unwrap_or(0), ..Default::default() });
	}
	if NewFrom.to_lowercase() != From.to_lowercase() && Taken.contains(&NewFrom.to_lowercase()) {
		bail!(crate::tr::tr("Bu adda bir öğe zaten var"));
	}
	let Mapper = |Name: &str| -> Option<String> {
		let n = norm(Name);
		let Slash = if Name.ends_with('/') { "/" } else { "" };
		if n == From {
			Some(format!("{NewFrom}{Slash}"))
		} else {
			n.strip_prefix(&Prefix).map(|Rest| format!("{NewFrom}/{Rest}{Slash}"))
		}
	};
	let Info = rewrite(Archive, Opts, &|_| false, &Mapper, Vec::new(), progress, cancelled)?;
	Ok(EditStats { renamed: Info.mapped, archive_bytes: Info.archive_bytes, ..Default::default() })

}

pub fn create_dir(
	Archive: &Path,
	InnerDir: &str,
	Name: &str,
	Opts: &Options,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<EditStats> {

	ensure_editable(Archive)?;
	let _editing = Editing::wait(Archive, cancelled)?;
	valid_name(Name)?;
	let Inner = norm(InnerDir);
	if !Inner.is_empty() {
		sanitize(&Inner)?;
	}
	let Full = join(&Inner, Name);
	let (Taken, _) = existing_names(Archive, Opts)?;
	if Taken.contains(&Full.to_lowercase()) {
		bail!(crate::tr::tr("Bu adda bir öğe zaten var"));
	}
	static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
	let Scratch = std::env::temp_dir().join(format!(
		"fw-archive-mkdir-{}-{}",
		std::process::id(),
		SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
	));
	fs::create_dir_all(&Scratch)?;
	let Mtime = fs::metadata(&Scratch).and_then(|M| M.modified()).ok();
	let item = Item { path: Scratch.clone(), name: Full, is_dir: true, size: 0, mtime: Mtime, mode: 0 };
	let Res = rewrite(Archive, Opts, &|_| false, &|_| None, vec![item], progress, cancelled);
	let _ = fs::remove_dir(&Scratch);
	let Info = Res?;
	Ok(EditStats { added_dirs: 1, archive_bytes: Info.archive_bytes, ..Default::default() })

}

fn ensure_editable(Archive: &Path) -> Result<()> {

	if !is_editable(Archive) {
		bail!(crate::tr::tr("Bu arşiv biçimi düzenlenemez"));
	}
	Ok(())

}

struct Editing(u64);

static EDITING: std::sync::Mutex<Vec<(PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());
static NEXT_TICKET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Editing {
	fn wait(Archive: &Path, cancelled: &dyn Fn() -> bool) -> Result<Editing> {

		let Key = fs::canonicalize(Archive).unwrap_or_else(|_| Archive.to_path_buf());
		#[cfg(windows)]
		let Key = PathBuf::from(Key.to_string_lossy().to_lowercase());
		let Ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
		EDITING.lock().unwrap_or_else(|E| E.into_inner()).push((Key.clone(), Ticket));
		loop {
			{
				let Queue = EDITING.lock().unwrap_or_else(|E| E.into_inner());
				let First = Queue.iter().find(|(path, _)| *path == Key).map(|(_, T)| *T);
				if First == Some(Ticket) {
					return Ok(Editing(Ticket));
				}
			}
			if cancelled() {
				EDITING.lock().unwrap_or_else(|E| E.into_inner()).retain(|(_, T)| *T != Ticket);
				return Err(Cancelled.into());
			}
			std::thread::sleep(std::time::Duration::from_millis(50));
		}

	}
}

impl Drop for Editing {
	fn drop(&mut self) {
		EDITING.lock().unwrap_or_else(|E| E.into_inner()).retain(|(_, T)| *T != self.0);
	}
}

fn part_path(Archive: &Path) -> PathBuf {

	let mut S = Archive.to_path_buf().into_os_string();
	S.push(".part");
	PathBuf::from(S)

}

struct Info {
	removed: u64,
	mapped: u64,
	archive_bytes: u64,
}

fn check(Ctx: &mut CompressCtx) -> Result<()> {

	if (Ctx.cancelled)() {
		Ctx.was_cancelled = true;
		bail!("iptal");
	}
	Ok(())

}

fn rewrite(
	Archive: &Path,
	Opts: &Options,
	Removed: &dyn Fn(&str) -> bool,
	Mapper: &dyn Fn(&str) -> Option<String>,
	Items: Vec<Item>,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<Info> {

	let kind = kind_of(Archive).context(crate::tr::tr("Desteklenmeyen arşiv türü"))?;
	let Part = part_path(Archive);
	let _ = fs::remove_file(&Part);
	let NewTotal: u64 = Items.iter().map(|I| I.size).sum();
	let mut Ctx = CompressCtx {
		progress,
		cancelled,
		done: 0,
		total: NewTotal,
		last_emit: 0,
		was_cancelled: false,
		current: String::new(),
	};
	let Mapped = Cell::new(0u64);
	let Map = |n: &str| {
		let R = Mapper(n);
		if R.is_some() {
			Mapped.set(Mapped.get() + 1);
		}
		R
	};
	let Res = match kind {
		Kind::Zip => rewrite_zip(Archive, &Part, Opts, Removed, &Map, &Items, &mut Ctx),
		Kind::SevenZ => rewrite_7z(Archive, &Part, Opts, Removed, &Map, &Items, &mut Ctx),
		_ => rewrite_tar(kind, Archive, &Part, Removed, &Map, &Items, &mut Ctx),
	};
	match Res {
		Ok(n) if n == 0 && Items.is_empty() && Mapped.get() == 0 => {
			let _ = fs::remove_file(&Part);
			Ok(Info { removed: 0, mapped: 0, archive_bytes: fs::metadata(Archive).map(|M| M.len()).unwrap_or(0) })
		}
		Ok(n) => {
			super::quarantine::path(&super::quarantine::of(Archive), &Part);
			if let Err(E) = fs::rename(&Part, Archive) {
				let _ = fs::remove_file(&Part);
				return Err(anyhow::Error::new(E).context(crate::tr::tr("Arşiv güncellenemedi: {path}").replace("{path}", &Archive.display().to_string())));
			}
			Ctx.emit(true);
			Ok(Info { removed: n, mapped: Mapped.get(), archive_bytes: fs::metadata(Archive).map(|M| M.len()).unwrap_or(0) })
		}
		Err(E) => {
			let _ = fs::remove_file(&Part);
			if Ctx.was_cancelled || (Ctx.cancelled)() { Err(Cancelled.into()) } else { Err(E) }
		}
	}

}

fn rewrite_zip(
	Archive: &Path,
	Part: &Path,
	Opts: &Options,
	Removed: &dyn Fn(&str) -> bool,
	Map: &dyn Fn(&str) -> Option<String>,
	Items: &[Item],
	Ctx: &mut CompressCtx,
) -> Result<u64> {

	let mut Za = zip::ZipArchive::new(BufReader::new(open_source(Archive)?)).context(crate::tr::tr("Zip dosyası okunamadı"))?;
	let names = names::Names::of_zip(&mut Za);
	let mut Encrypted = false;
	let mut KeepBytes = 0u64;
	for I in 0..Za.len() {
		let F = Za.by_index_raw(I).context(crate::tr::tr("Zip girdisi okunamadı"))?;
		Encrypted |= F.encrypted();
		let Name = names.name(F.name_raw(), F.name().context(crate::tr::tr("Zip girdi adı çözülemedi"))?).into_owned();
		if !Removed(&Name) {
			KeepBytes += F.compressed_size();
		}
	}
	Ctx.total += KeepBytes;
	if Encrypted && Items.iter().any(|I| !I.is_dir) {
		super::check_password(Archive, Opts)?;
	}
	let Pw = if Encrypted { Opts.pw() } else { None };
	let mut Zw = zip::ZipWriter::new(BufWriter::with_capacity(CHUNK, crate::create_part(Part)?));
	let mut NRemoved = 0u64;
	for I in 0..Za.len() {
		check(Ctx)?;
		let F = Za.by_index_raw(I).context(crate::tr::tr("Zip girdisi okunamadı"))?;
		let Name = names.name(F.name_raw(), F.name().context(crate::tr::tr("Zip girdi adı çözülemedi"))?).into_owned();
		if Removed(&Name) {
			NRemoved += 1;
			continue;
		}
		let Csize = F.compressed_size();
		match Map(&Name) {
			Some(New) => Zw.raw_copy_file_rename(F, New.as_str()).context(crate::tr::tr("Zip girdisi kopyalanamadı"))?,
			None if names.guessed(F.name_raw(), &F.name().unwrap_or_default()) => {
				Zw.raw_copy_file_rename(F, Name.as_str()).context(crate::tr::tr("Zip girdisi kopyalanamadı"))?
			}
			None => Zw.raw_copy_file(F).context(crate::tr::tr("Zip girdisi kopyalanamadı"))?,
		}
		Ctx.current = Name;
		Ctx.done += Csize;
		Ctx.emit(false);
	}
	for item in Items {
		zip_put(&mut Zw, item, 5, Pw, Ctx)?;
	}
	Zw.finish()?.flush()?;
	Ok(NRemoved)

}

struct Packed {
	r: BufReader<Box<dyn ReadSeek>>,
	at: Option<u64>,
}

struct Copying<'a, 'b> {
	src: &'a mut Packed,
	ctx: &'a mut CompressCtx<'b>,
}

impl Read for Copying<'_, '_> {
	fn read(&mut self, Buf: &mut [u8]) -> io::Result<usize> {

		if (self.ctx.cancelled)() {
			self.ctx.was_cancelled = true;
			return Err(io::Error::other("iptal"));
		}
		let n = self.src.r.read(Buf)?;
		self.src.at = self.src.at.map(|P| P + n as u64);
		self.ctx.done += n as u64;
		self.ctx.emit(false);
		Ok(n)

	}
}

impl Seek for Copying<'_, '_> {
	fn seek(&mut self, To: SeekFrom) -> io::Result<u64> {

		if let SeekFrom::Start(P) = To {
			if self.src.at == Some(P) {
				return Ok(P);
			}
		}
		let P = self.src.r.seek(To)?;
		self.src.at = Some(P);
		Ok(P)

	}
}

enum Piece {
	Data(Vec<u8>),
	End,
	Failed(sevenz_rust2::Error),
}

struct Piped<'a, 'b> {
	rx: &'a mpsc::Receiver<Piece>,
	ctx: &'a RefCell<&'a mut CompressCtx<'b>>,
	buf: Vec<u8>,
	at: usize,
	end: bool,
}

impl Read for Piped<'_, '_> {
	fn read(&mut self, Out: &mut [u8]) -> io::Result<usize> {

		if self.end {
			return Ok(0);
		}
		{
			let mut C = self.ctx.borrow_mut();
			if (C.cancelled)() {
				C.was_cancelled = true;
				return Err(io::Error::other("iptal"));
			}
		}
		if self.at == self.buf.len() {
			match self.rx.recv() {
				Ok(Piece::Data(V)) => (self.buf, self.at) = (V, 0),
				Ok(Piece::End) => {
					self.end = true;
					return Ok(0);
				}
				Ok(Piece::Failed(E)) => return Err(io::Error::other(E)),
				Err(_) => return Err(io::Error::other("7z block decoder stopped")),
			}
		}
		let n = Out.len().min(self.buf.len() - self.at);
		Out[..n].copy_from_slice(&self.buf[self.at..self.at + n]);
		self.at += n;
		let mut C = self.ctx.borrow_mut();
		C.done += n as u64;
		C.emit(false);
		Ok(n)

	}
}

struct Stoppable<'a> {
	r: BufReader<Box<dyn ReadSeek>>,
	stop: &'a AtomicBool,
}

impl Read for Stoppable<'_> {
	fn read(&mut self, Buf: &mut [u8]) -> io::Result<usize> {

		if self.stop.load(Ordering::Relaxed) {
			return Err(io::Error::other("iptal"));
		}
		self.r.read(Buf)

	}
}

impl Seek for Stoppable<'_> {
	fn seek(&mut self, To: SeekFrom) -> io::Result<u64> {
		self.r.seek(To)
	}
}

fn sz_check_password(Archive: &Path, Ar: &sevenz_rust2::Archive, Opts: &Options) -> Result<()> {

	let Aes = |B: &sevenz_rust2::Block| B.coders.iter().any(|C| C.encoder_method_id() == sevenz_rust2::EncoderMethod::ID_AES256_SHA256);
	let Pick = (0..Ar.blocks.len())
		.filter(|&B| Aes(&Ar.blocks[B]) && Ar.blocks[B].get_unpack_size() > 0)
		.map(|B| {
			let Block = &Ar.blocks[B];
			let First = Ar.stream_map.block_first_file_index.get(B).copied();
			let First = First.filter(|&I| Ar.stream_map.file_block_index.get(I) == Some(&Some(B))).and_then(|I| Ar.files.get(I));
			match First {
				Some(E) if E.size > 0 && (E.has_crc || Block.has_crc && E.size == Block.get_unpack_size()) => (false, E.size, B),
				_ => (true, Block.get_unpack_size(), B),
			}
		})
		.min();
	let Some((Whole, _, B)) = Pick else { return Ok(()) };
	let Pw = sz_password(Opts);
	let mut Src = BufReader::with_capacity(CHUNK, open_source(Archive)?);
	let (mut Want, mut read) = (0, 0);
	sevenz_rust2::BlockDecoder::new(1, B, Ar, &Pw, &mut Src)
		.for_each_entries(&mut |E, R| {
			Want += E.size;
			read += io::copy(R, &mut io::sink())?;
			Ok(Whole)
		})
		.map_err(|E| super::map_7z_pw(E, Opts))?;
	if read != Want {
		return Err(PasswordError::Wrong.into());
	}
	Ok(())

}

#[allow(clippy::too_many_arguments)]
fn sz_reencode<W: Write + Seek>(
	Sw: &mut sevenz_rust2::ArchiveWriter<W>,
	Archive: &Path,
	Ar: &sevenz_rust2::Archive,
	B: usize,
	Removed: &dyn Fn(&str) -> bool,
	Map: &dyn Fn(&str) -> Option<String>,
	Opts: &Options,
	Ctx: &mut CompressCtx,
) -> std::result::Result<(), sevenz_rust2::Error> {

	let First = Ar.stream_map.block_first_file_index[B];
	let Span = Ar.stream_map.file_block_index[First..].iter().take_while(|X| **X == Some(B)).count();
	let Members = &Ar.files[First..First + Span];
	let Keep: Vec<bool> = Members.iter().map(|E| E.has_stream && !Removed(&E.name)).collect();
	let mut Entries = Vec::new();
	for E in Members.iter().zip(&Keep).filter(|(_, K)| **K).map(|(E, _)| E) {
		let mut Entry = E.clone();
		if let Some(New) = Map(&E.name) {
			Entry.name = New;
		}
		Entries.push(Entry);
	}
	let Pw = sz_password(Opts);
	let Stop = AtomicBool::new(false);
	std::thread::scope(|S| {
		let (Tx, Rx) = mpsc::sync_channel::<Piece>(4);
		let Stop = &Stop;
		S.spawn(move || {
			let mut K = 0;
			let Res = open_source(Archive).map_err(sevenz_rust2::Error::from).and_then(|F| {
				let mut Src = Stoppable { r: BufReader::with_capacity(CHUNK, F), stop: Stop };
				sevenz_rust2::BlockDecoder::new(1, B, Ar, &Pw, &mut Src).for_each_entries(&mut |E, R| {
					let I = K;
					K += 1;
					if Members.get(I).is_none_or(|M| !std::ptr::eq(E, M)) {
						return Err(sevenz_rust2::Error::Other("7z block entries out of order".into()));
					}
					if !Keep[I] {
						return Ok(true);
					}
					let mut Left = E.size;
					while Left > 0 {
						let mut Buf = vec![0u8; Left.min(CHUNK as u64) as usize];
						let n = R.read(&mut Buf)?;
						if n == 0 {
							return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
						}
						Buf.truncate(n);
						Left -= n as u64;
						if Tx.send(Piece::Data(Buf)).is_err() {
							return Ok(false);
						}
					}
					Ok(Tx.send(Piece::End).is_ok())
				})
			});
			if let Err(E) = Res {
				let _ = Tx.send(Piece::Failed(E));
			}
		});
		let cell = RefCell::new(&mut *Ctx);
		let Readers = (0..Entries.len())
			.map(|_| sevenz_rust2::SourceReader::new(Piped { rx: &Rx, ctx: &cell, buf: Vec::new(), at: 0, end: false }))
			.collect();
		let Res = Sw.push_archive_entries(Entries, Readers).map(|_| ());
		Stop.store(true, Ordering::Relaxed);
		drop(Rx);
		Res
	})

}

fn rewrite_7z(
	Archive: &Path,
	Part: &Path,
	Opts: &Options,
	Removed: &dyn Fn(&str) -> bool,
	Map: &dyn Fn(&str) -> Option<String>,
	Items: &[Item],
	Ctx: &mut CompressCtx,
) -> Result<u64> {

	let (Ar, HeaderEncrypted) = match open_7z_archive(Archive, &Options::default()) {
		Ok(A) => (A, false),
		Err(E) if E.downcast_ref::<PasswordError>() == Some(&PasswordError::Required) => {
			(open_7z_archive(Archive, Opts)?, true)
		}
		Err(E) => return Err(E),
	};
	let Encrypted = HeaderEncrypted || sz_is_encrypted(&Ar);
	if Encrypted && Opts.pw().is_none() {
		return Err(PasswordError::Required.into());
	}
	if Encrypted && !HeaderEncrypted {
		sz_check_password(Archive, &Ar, Opts)?;
	}
	let Pw = if Encrypted { Opts.pw() } else { None };

	let Blocks = Ar.blocks.len();
	let (mut Files, mut Gone, mut Crcs, mut Kept) = (vec![0usize; Blocks], vec![0usize; Blocks], vec![true; Blocks], vec![0u64; Blocks]);
	for (E, B) in Ar.files.iter().zip(&Ar.stream_map.file_block_index) {
		let Some(B) = B.filter(|_| E.has_stream) else { continue };
		Files[B] += 1;
		Crcs[B] &= E.has_crc;
		if Removed(&E.name) {
			Gone[B] += 1;
		} else {
			Kept[B] += E.size;
		}
	}
	let Raw: Vec<bool> = (0..Blocks).map(|B| Gone[B] == 0 && (Crcs[B] || Files[B] == 1 && Ar.blocks[B].has_crc)).collect();
	let (Firsts, Sizes) = (Ar.stream_map.block_first_pack_stream_index(), Ar.pack_sizes());
	for B in (0..Blocks).filter(|&B| Files[B] > 0) {
		Ctx.total += if Raw[B] {
			let End = Firsts.get(B + 1).copied().unwrap_or(Sizes.len());
			Sizes.get(Firsts[B]..End).map_or(0, |S| S.iter().sum())
		} else {
			Kept[B]
		};
	}

	let file = crate::create_part(Part).with_context(|| crate::tr::tr("7z oluşturulamadı"))?;
	let mut Sw = sevenz_rust2::ArchiveWriter::new(BufWriter::with_capacity(CHUNK, file))
		.map_err(|E| anyhow::Error::new(E).context(crate::tr::tr("7z oluşturulamadı")))?;
	Sw.set_content_methods(sz_content_methods_mt(5, Pw, true, None));
	let mut Src = Packed { r: BufReader::with_capacity(CHUNK, open_source(Archive)?), at: None };
	let mut NRemoved = 0u64;
	let mut Written = vec![false; Blocks];
	for (E, B) in Ar.files.iter().zip(&Ar.stream_map.file_block_index) {
		if E.is_anti_item {
			continue;
		}
		if Removed(&E.name) {
			NRemoved += 1;
			continue;
		}
		check(Ctx)?;
		let Failed = |Failure: sevenz_rust2::Error| {
			anyhow::Error::new(Failure).context(crate::tr::tr("7z'ye yazılamadı: {name}").replace("{name}", &E.name))
		};
		let Some(B) = B.filter(|_| E.has_stream) else {
			let mut Entry = E.clone();
			if let Some(New) = Map(&E.name) {
				Entry.name = New;
			}
			Sw.push_archive_entry::<&[u8]>(Entry, None).map_err(Failed)?;
			continue;
		};
		if std::mem::replace(&mut Written[B], true) {
			continue;
		}
		Ctx.current = E.name.clone();
		if Raw[B] {
			let mut From = Copying { src: &mut Src, ctx: &mut *Ctx };
			Sw.push_raw_block(&Ar, B, &mut From, |E| Map(&E.name).unwrap_or_else(|| E.name.clone())).map_err(Failed)?;
		} else {
			sz_reencode(&mut Sw, Archive, &Ar, B, Removed, Map, Opts, Ctx).map_err(Failed)?;
		}
	}
	Sw.set_content_methods(sz_content_methods(5, Pw));
	for item in Items {
		sz_put(&mut Sw, item, Ctx)?;
	}
	Sw.finish()?.flush()?;
	Ok(NRemoved)

}

fn rewrite_tar(
	kind: Kind,
	Archive: &Path,
	Part: &Path,
	Removed: &dyn Fn(&str) -> bool,
	Map: &dyn Fn(&str) -> Option<String>,
	Items: &[Item],
	Ctx: &mut CompressCtx,
) -> Result<u64> {

	let OldLen = super::source_len(Archive)?;
	Ctx.total += OldLen;
	let Counter = Rc::new(Cell::new(0u64));
	let mut Ar = tar::Archive::new(open_stream(kind, Archive, Counter.clone())?);
	let Out = BufWriter::with_capacity(CHUNK, crate::create_part(Part)?);
	let n: u64;
	let Finish: Box<dyn FnOnce() -> io::Result<()>>;
	match kind {
		Kind::Tar => {
			let (K, Out) = tar_copy(Out, &mut Ar, &Counter, OldLen, Removed, Map, Items, Ctx)?;
			n = K;
			Finish = Box::new(move || Out.into_inner().map_err(|E| E.into_error())?.flush());
		}
		Kind::TarGz => {
			let Enc = flate2::write::GzEncoder::new(Out, flate2::Compression::new(6));
			let (K, Enc) = tar_copy(Enc, &mut Ar, &Counter, OldLen, Removed, Map, Items, Ctx)?;
			n = K;
			Finish = Box::new(move || Enc.finish()?.flush());
		}
		Kind::TarZst => {
			let Enc = zstd::Encoder::new(Out, zstd_level(5))?;
			let (K, Enc) = tar_copy(Enc, &mut Ar, &Counter, OldLen, Removed, Map, Items, Ctx)?;
			n = K;
			Finish = Box::new(move || Enc.finish()?.flush());
		}
		Kind::TarXz => {
			let Enc = lzma_rust2::XzWriter::new(Out, lzma_rust2::XzOptions::with_preset(5))?;
			let (K, Enc) = tar_copy(Enc, &mut Ar, &Counter, OldLen, Removed, Map, Items, Ctx)?;
			n = K;
			Finish = Box::new(move || Enc.finish()?.flush());
		}
		Kind::TarBz2 => {
			let Enc = bzip2::write::BzEncoder::new(Out, bzip2::Compression::new(6));
			let (K, Enc) = tar_copy(Enc, &mut Ar, &Counter, OldLen, Removed, Map, Items, Ctx)?;
			n = K;
			Finish = Box::new(move || Enc.finish()?.flush());
		}
		_ => bail!(crate::tr::tr("Bu arşiv biçimi düzenlenemez")),
	}
	Finish().context(crate::tr::tr("Arşiv yazılamadı"))?;
	Ok(n)

}

fn tar_copy<W: Write, R: Read>(
	W: W,
	Ar: &mut tar::Archive<R>,
	Counter: &Rc<Cell<u64>>,
	OldLen: u64,
	Removed: &dyn Fn(&str) -> bool,
	Map: &dyn Fn(&str) -> Option<String>,
	Items: &[Item],
	Ctx: &mut CompressCtx,
) -> Result<(u64, W)> {

	let mut Tb = tar::Builder::new(W);
	let mut NRemoved = 0u64;
	for E in Ar.entries().context(crate::tr::tr("Tar okunamadı"))? {
		check(Ctx)?;
		let mut E = E.context(crate::tr::tr("Tar girdisi okunamadı"))?;
		let T = E.header().entry_type();
		if !(T.is_file() || T.is_dir() || T.is_contiguous() || T.is_symlink() || T.is_hard_link()) {
			continue;
		}
		let Name = String::from_utf8_lossy(&E.path_bytes()).into_owned();
		if Removed(&Name) {
			NRemoved += 1;
			continue;
		}
		let NewName = Map(&Name).unwrap_or_else(|| Name.clone());
		let mut H = E.header().clone();
		if T.is_symlink() || T.is_hard_link() {
			let Target = E.link_name().context(crate::tr::tr("Tar bağlantısı okunamadı"))?.map(|L| L.into_owned());
			match Target {
				Some(L) => Tb.append_link(&mut H, &NewName, L)?,
				None => continue,
			}
		} else {
			Tb.append_data(&mut H, &NewName, &mut E).with_context(|| crate::tr::tr("Kopyalanamadı: {name}").replace("{name}", &Name.to_string()))?;
		}
		Ctx.current = Name;
		Ctx.done = Counter.get();
		Ctx.emit(false);
	}
	Ctx.done = OldLen;
	for item in Items {
		tar_put(&mut Tb, item, Ctx)?;
	}
	Ok((NRemoved, Tb.into_inner()?))

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs::File;
	use crate::{CompressOptions, Format, compress_with, extract_with, list_with};
	use std::sync::atomic::{AtomicU32, Ordering};

	static N: AtomicU32 = AtomicU32::new(0);

	fn tmp(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-edit2-{Tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		D

	}

	fn opts(P: Option<&str>) -> Options {
		Options { password: P.map(String::from), ..Default::default() }
	}

	fn build(Format: Option<Format>, Name: &str, Pw: Option<&str>) -> (PathBuf, PathBuf) {

		let Out = tmp("b");
		let Root = Out.join("proje");
		fs::create_dir_all(Root.join("sub/deep")).unwrap();
		fs::create_dir_all(Root.join("empty")).unwrap();
		fs::write(Root.join("a.txt"), b"merhaba").unwrap();
		fs::write(Root.join("sub/b.txt"), b"ikinci").unwrap();
		fs::write(Root.join("sub/deep/c.txt"), b"ucuncu").unwrap();
		let Arch = Out.join(Name);
		match Format {
			Some(Format) => {
				let Co = CompressOptions { password: Pw.map(String::from), ..Default::default() };
				compress_with(&[Root], &Arch, Format, 5, &Co, &mut |_| {}, &|| false).unwrap();
			}
			None => {
				let Enc = flate2::write::GzEncoder::new(File::create(&Arch).unwrap(), flate2::Compression::new(6));
				let mut Tb = tar::Builder::new(Enc);
				Tb.append_dir_all("proje", &Root).unwrap();
				Tb.into_inner().unwrap().finish().unwrap();
			}
		}
		(Out, Arch)

	}

	fn names(Arch: &Path, O: &Options) -> Vec<String> {

		let mut V: Vec<String> = list_with(Arch, O).unwrap().iter().map(|E| norm(&E.path)).collect();
		V.sort();
		V

	}

	fn run_rename(Arch: &Path, From: &str, To: &str, O: &Options) -> Result<EditStats> {
		rename(Arch, From, To, O, &mut |_| {}, &|| false)
	}

	fn err(R: Result<EditStats>) -> String {
		format!("{:#}", R.unwrap_err())
	}

	#[test]
	fn two_edits_of_one_archive_do_not_mix() {

		let (Out, Arch) = build(Some(Format::Zip), "two.zip", None);
		let Part = part_path(&Arch);
		let Edit = |Name: &'static str, Cancel: bool| {
			let file = Out.join(Name);
			fs::write(&file, vec![b'x'; 200_000]).unwrap();
			let (Arch, Part) = (Arch.clone(), Part.clone());
			let ((Started, HasStarted), (Go, MayGo)) = (mpsc::channel(), mpsc::channel::<()>());
			let T = std::thread::spawn(move || {
				let Stopped = Cell::new(false);
				add(&Arch, &[file], "", &opts(None), &mut |_| {}, &|| {
					if !Stopped.get() && Part.exists() {
						Stopped.set(true);
						let _ = Started.send(());
						let _ = MayGo.recv();
					}
					Cancel && Stopped.get()
				})
				.map(|_| ())
				.map_err(|E| format!("{E:#}"))
			});
			(HasStarted, Go, T)
		};
		let (AStarted, AGo, A) = Edit("a.bin", false);
		AStarted.recv().unwrap();
		let (BStarted, BGo, B) = Edit("b.bin", true);
		let _ = BStarted.recv_timeout(std::time::Duration::from_secs(3));
		AGo.send(()).unwrap();
		let A = A.join().unwrap();
		let _ = BGo.send(());
		let B = B.join().unwrap();
		assert_eq!(A, Ok(()));
		assert!(B.is_err(), "{B:?}");
		let n = names(&Arch, &opts(None));
		assert!(n.contains(&"a.bin".to_string()), "{n:?}");
		assert!(n.contains(&"proje/a.txt".to_string()), "{n:?}");
		assert!(!n.contains(&"b.bin".to_string()), "{n:?}");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn waiting_edits_of_one_archive_keep_their_order() {

		let Out = tmp("order");
		let Arch = Out.join("order.zip");
		fs::write(&Arch, b"zip").unwrap();
		let Key = fs::canonicalize(&Arch).unwrap();
		#[cfg(windows)]
		let Key = PathBuf::from(Key.to_string_lossy().to_lowercase());
		let Queued = |Want: usize| {
			for _ in 0..200 {
				let Queue = EDITING.lock().unwrap_or_else(|E| E.into_inner());
				let Count = Queue.iter().filter(|(path, _)| *path == Key).count();
				drop(Queue);
				if Count == Want {
					return;
				}
				std::thread::sleep(std::time::Duration::from_millis(10));
			}
			panic!("queue did not reach {Want}");
		};
		let Holder = Editing::wait(&Arch, &|| false).unwrap();
		let (OrderTx, OrderRx) = mpsc::channel::<&'static str>();
		let Waiter = |Name: &'static str, Cancel: std::sync::Arc<AtomicBool>| {
			let Arch = Arch.clone();
			let OrderTx = OrderTx.clone();
			std::thread::spawn(move || {
				let Edit = Editing::wait(&Arch, &move || Cancel.load(Ordering::Relaxed));
				if Edit.is_ok() {
					let _ = OrderTx.send(Name);
				}
				Edit.map(|_| ()).map_err(|E| format!("{E:#}"))
			})
		};
		let Never = || std::sync::Arc::new(AtomicBool::new(false));
		let Second = Waiter("second", Never());
		Queued(2);
		let Third = Waiter("third", Never());
		Queued(3);
		drop(Holder);
		assert_eq!(OrderRx.recv().unwrap(), "second");
		assert_eq!(OrderRx.recv().unwrap(), "third");
		assert_eq!(Second.join().unwrap(), Ok(()));
		assert_eq!(Third.join().unwrap(), Ok(()));

		let Holder = Editing::wait(&Arch, &|| false).unwrap();
		let Cancel = Never();
		let cancelled = Waiter("cancelled", Cancel.clone());
		Queued(2);
		let Next = Waiter("next", Never());
		Queued(3);
		Cancel.store(true, Ordering::Relaxed);
		Queued(2);
		drop(Holder);
		assert_eq!(OrderRx.recv().unwrap(), "next");
		assert!(cancelled.join().unwrap().is_err());
		assert_eq!(Next.join().unwrap(), Ok(()));
		let _ = fs::remove_dir_all(&Out);

	}

	fn check_format(Format: Option<Format>, Name: &str) {

		let (Out, Arch) = build(Format, Name, None);
		let O = opts(None);
		let St = run_rename(&Arch, "proje/a.txt", "z.txt", &O).unwrap();
		assert_eq!(St.renamed, 1);
		let n = names(&Arch, &O);
		assert!(n.contains(&"proje/z.txt".to_string()) && !n.contains(&"proje/a.txt".to_string()), "{n:?}");
		let St = run_rename(&Arch, "proje/sub", "yeni", &O).unwrap();
		assert!(St.renamed >= 3, "{St:?}");
		let n = names(&Arch, &O);
		assert!(n.contains(&"proje/yeni/deep/c.txt".to_string()), "{n:?}");
		assert!(!n.iter().any(|x| x.starts_with("proje/sub")), "{n:?}");
		let Dest = Out.join("x");
		extract_with(&Arch, &Dest, &O, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Dest.join("proje/yeni/deep/c.txt")).unwrap(), b"ucuncu");
		assert_eq!(fs::read(Dest.join("proje/z.txt")).unwrap(), b"merhaba");
		assert!(err(run_rename(&Arch, "proje/z.txt", "YENI", &O)).contains("zaten var"));
		assert!(err(run_rename(&Arch, "proje/yok.txt", "q", &O)).contains("Öğe bulunamadı"));
		for Bad in ["", ".", "..", "a/b", r"a\b", "a:b", "a*", "a?", "a\"", "a<", "a>", "a|"] {
			assert!(err(run_rename(&Arch, "proje/z.txt", Bad, &O)).contains("Geçersiz ad"), "{Bad}");
		}
		run_rename(&Arch, "proje/z.txt", "Z.txt", &O).unwrap();
		assert!(names(&Arch, &O).contains(&"proje/Z.txt".to_string()));
		assert!(!part_path(&Arch).exists());

		create_dir(&Arch, "proje", "klasor", &O, &mut |_| {}, &|| false).unwrap();
		create_dir(&Arch, "proje/klasor", "ic", &O, &mut |_| {}, &|| false).unwrap();
		let n = names(&Arch, &O);
		assert!(n.contains(&"proje/klasor".to_string()) && n.contains(&"proje/klasor/ic".to_string()), "{n:?}");
		let E = err(create_dir(&Arch, "proje", "KLASOR", &O, &mut |_| {}, &|| false));
		assert!(E.contains("zaten var"), "{E}");
		let E = err(create_dir(&Arch, "proje", "a/b", &O, &mut |_| {}, &|| false));
		assert!(E.contains("Geçersiz ad"), "{E}");
		let Dest = Out.join("y");
		extract_with(&Arch, &Dest, &O, &mut |_| {}, &|| false).unwrap();
		assert!(Dest.join("proje/klasor/ic").is_dir());
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn edit_zip() {
		check_format(Some(Format::Zip), "t.zip");
	}
	#[test]
	fn edit_7z() {
		check_format(Some(Format::SevenZ), "t.7z");
	}
	#[test]
	fn edit_tar_zst() {
		check_format(Some(Format::TarZst), "t.tar.zst");
	}
	#[test]
	fn edit_tar_gz() {
		check_format(None, "t.tar.gz");
	}

	fn check_encrypted(Format: Option<Format>, Name: &str) {

		let (Out, Arch) = build(Format, Name, Some("gizli"));
		let O = opts(Some("gizli"));
		run_rename(&Arch, "proje/sub", "yeni", &O).unwrap();
		create_dir(&Arch, "proje", "kl", &O, &mut |_| {}, &|| false).unwrap();
		assert!(crate::needs_password(&Arch).unwrap());
		let Dest = Out.join("d");
		let E = extract_with(&Arch, &Dest, &opts(None), &mut |_| {}, &|| false).unwrap_err();
		assert_eq!(E.downcast_ref::<PasswordError>(), Some(&PasswordError::Required), "{E:?}");
		extract_with(&Arch, &Dest, &O, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Dest.join("proje/yeni/b.txt")).unwrap(), b"ikinci");
		assert!(Dest.join("proje/kl").is_dir());
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_file_goes_into_a_protected_zip_with_its_password_only() {

		let (Out, Arch) = build(Some(Format::Zip), "locked.zip", Some("gizli"));
		let New = Out.join("yeni.txt");
		fs::write(&New, b"yeni").unwrap();
		let Before = fs::read(&Arch).unwrap();
		for (Pw, Want) in [(None, PasswordError::Required), (Some(""), PasswordError::Required), (Some("baska"), PasswordError::Wrong)] {
			let E = add(&Arch, &[New.clone()], "", &opts(Pw), &mut |_| {}, &|| false).unwrap_err();
			assert_eq!(E.downcast_ref::<PasswordError>(), Some(&Want), "{Pw:?}: {E:#}");
		}
		assert_eq!(fs::read(&Arch).unwrap(), Before, "a refused add leaves the archive as it was");
		create_dir(&Arch, "", "bos", &opts(None), &mut |_| {}, &|| false).unwrap();
		add(&Arch, &[New], "", &opts(Some("gizli")), &mut |_| {}, &|| false).unwrap();
		let List = crate::list_with(&Arch, &opts(None)).unwrap();
		assert!(List.iter().any(|E| E.path == "yeni.txt" && E.encrypted), "{List:?}");
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn a_name_of_dots_and_spaces_is_refused() {

		for Bad in ["", ".", "..", ".. ", ". ", "...", " "] {
			assert!(valid_name(Bad).is_err(), "{Bad:?}");
		}
		for IsOk in ["a", ".git", "..a", "a b"] {
			assert!(valid_name(IsOk).is_ok(), "{IsOk:?}");
		}

	}

	#[test]
	fn rename_keeps_zip_encryption() {
		check_encrypted(Some(Format::Zip), "e.zip");
	}
	#[test]
	fn rename_keeps_7z_encryption() {
		check_encrypted(Some(Format::SevenZ), "e.7z");
	}

	#[test]
	fn cancel_keeps_original() {

		let (Out, Arch) = build(Some(Format::Zip), "c.zip", None);
		let Before = fs::read(&Arch).unwrap();
		let E = rename(&Arch, "proje/a.txt", "q.txt", &opts(None), &mut |_| {}, &|| true).unwrap_err();
		assert!(E.downcast_ref::<Cancelled>().is_some());
		assert_eq!(fs::read(&Arch).unwrap(), Before);
		assert!(!part_path(&Arch).exists());
		let _ = fs::remove_dir_all(&Out);

	}

	use sevenz_rust2::{ArchiveEntry as SzEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, SourceReader};
	use std::collections::BTreeMap;

	#[derive(Clone, Copy, Debug)]
	enum Blocks {
		Solid,
		NonSolid,
		Two,
	}

	const SZ_FILES: [(&str, &str); 3] = [("a.txt", "merhaba "), ("sub/b.txt", "ikinci "), ("sub/deep/c.txt", "ucuncu ")];

	fn build_7z(Blocks: Blocks, Pw: Option<&str>, EncryptHeader: bool) -> (PathBuf, PathBuf) {

		let Out = tmp("sz");
		let Root = Out.join("proje");
		fs::create_dir_all(Root.join("sub/deep")).unwrap();
		fs::create_dir_all(Root.join("empty")).unwrap();
		for (n, Text) in SZ_FILES {
			fs::write(Root.join(n), Text.repeat(300)).unwrap();
		}
		fs::write(Root.join("bos.txt"), b"").unwrap();
		let Arch = Out.join("t.7z");
		let mut W = ArchiveWriter::create(&Arch).unwrap();
		W.set_content_methods(match Pw {
			Some(P) => vec![sevenz_rust2::encoder_options::AesEncoderOptions::new(P.into()).into(), EncoderConfiguration::new(EncoderMethod::LZMA)],
			None => vec![EncoderConfiguration::new(EncoderMethod::LZMA), EncoderConfiguration::new(EncoderMethod::BCJ_X86_FILTER)],
		});
		W.set_encrypt_header(EncryptHeader);
		for n in ["", "/sub", "/sub/deep", "/empty", "/bos.txt"] {
			W.push_archive_entry::<&[u8]>(SzEntry::from_path(Out.join(format!("proje{n}")), format!("proje{n}")), None).unwrap();
		}
		let Entry = |n: &str| SzEntry::from_path(Root.join(n), format!("proje/{n}"));
		let Group = |R: std::ops::Range<usize>| -> (Vec<SzEntry>, Vec<SourceReader<File>>) {
			SZ_FILES[R].iter().map(|(n, _)| (Entry(n), SourceReader::new(File::open(Root.join(n)).unwrap()))).unzip()
		};
		match Blocks {
			Blocks::Solid => {
				let (E, R) = Group(0..3);
				W.push_archive_entries(E, R).unwrap();
			}
			Blocks::Two => {
				for Range in [0..2, 2..3] {
					let (E, R) = Group(Range);
					W.push_archive_entries(E, R).unwrap();
				}
			}
			Blocks::NonSolid => {
				for (n, _) in SZ_FILES {
					W.push_archive_entry(Entry(n), Some(File::open(Root.join(n)).unwrap())).unwrap();
				}
			}
		}
		W.finish().unwrap();
		(Out, Arch)

	}

	fn sz_read(Arch: &Path, Pw: Option<&str>) -> sevenz_rust2::Archive {

		let Pass = Pw.map(sevenz_rust2::Password::from).unwrap_or_else(sevenz_rust2::Password::empty);
		sevenz_rust2::Archive::read(&mut BufReader::new(File::open(Arch).unwrap()), &Pass).unwrap()

	}

	fn blocks_of(Arch: &Path, Pw: Option<&str>) -> Vec<(Vec<Vec<u8>>, Vec<u8>)> {

		let Ar = sz_read(Arch, Pw);
		let Bytes = fs::read(Arch).unwrap();
		let (Firsts, Sizes) = (Ar.stream_map.block_first_pack_stream_index(), Ar.pack_sizes());
		(0..Ar.blocks.len())
			.map(|B| {
				let mut Packed = Vec::new();
				for S in Firsts[B]..Firsts.get(B + 1).copied().unwrap_or(Sizes.len()) {
					let At = (32 + Ar.pack_pos() + Ar.stream_map.pack_stream_offsets()[S]) as usize;
					Packed.extend_from_slice(&Bytes[At..At + Sizes[S] as usize]);
				}
				(Ar.blocks[B].coders.iter().map(|C| C.encoder_method_id().to_vec()).collect(), Packed)
			})
			.collect()

	}

	fn metas(Arch: &Path, Pw: Option<&str>) -> BTreeMap<String, String> {

		let T = |Has: bool, V: sevenz_rust2::NtTime| Has.then(|| u64::from(V));
		sz_read(Arch, Pw)
			.files
			.iter()
			.map(|E| {
				let Crc = E.has_crc.then_some(E.crc);
				let Attrs = E.has_windows_attributes.then_some(E.windows_attributes);
				let Times = (T(E.has_last_modified_date, E.last_modified_date), T(E.has_creation_date, E.creation_date), T(E.has_access_date, E.access_date));
				(E.name.clone(), format!("data {} dir {} size {} crc {Crc:?} attrs {Attrs:?} times {Times:?}", E.has_stream, E.is_directory, E.size))
			})
			.collect()

	}

	fn contents(Arch: &Path, Pw: Option<&str>) -> BTreeMap<String, Vec<u8>> {

		let Pass = Pw.map(sevenz_rust2::Password::from).unwrap_or_else(sevenz_rust2::Password::empty);
		let mut Sz = BTreeMap::new();
		let mut R = sevenz_rust2::ArchiveReader::new(File::open(Arch).unwrap(), Pass).unwrap();
		R.for_each_entries(|E, Rd| {
			if !E.is_directory {
				let mut V = Vec::new();
				Rd.read_to_end(&mut V)?;
				Sz.insert(E.name.clone(), V);
			}
			Ok(true)
		})
		.unwrap();
		let Dest = tmp("szx");
		extract_with(Arch, &Dest, &opts(Pw), &mut |_| {}, &|| false).unwrap();
		fn walk(D: &Path, Base: &Path, M: &mut BTreeMap<String, Vec<u8>>) {
			for E in fs::read_dir(D).unwrap().flatten() {
				if E.path().is_dir() {
					walk(&E.path(), Base, M);
				} else {
					M.insert(E.path().strip_prefix(Base).unwrap().to_string_lossy().replace('\\', "/"), fs::read(E.path()).unwrap());
				}
			}
		}
		let mut App = BTreeMap::new();
		walk(&Dest, &Dest, &mut App);
		assert!(Dest.join("proje/empty").is_dir(), "empty folder extracted");
		let _ = fs::remove_dir_all(&Dest);
		assert_eq!(Sz, App, "sevenz-rust2 and the app's reader agree");
		Sz

	}

	fn renamed_keys<V: Clone>(M: &BTreeMap<String, V>, From: &str, To: &str) -> BTreeMap<String, V> {
		M.iter()
			.map(|(K, V)| match K.strip_prefix(From).filter(|R| R.is_empty() || R.starts_with('/')) {
				Some(Rest) => (format!("{To}{Rest}"), V.clone()),
				None => (K.clone(), V.clone()),
			})
			.collect()
	}

	#[test]
	fn sz_rename_copies_every_block_as_it_is() {
		for Blocks in [Blocks::Solid, Blocks::NonSolid, Blocks::Two] {
			let (Out, Arch) = build_7z(Blocks, None, false);
			let (Before, Meta, Data) = (blocks_of(&Arch, None), metas(&Arch, None), contents(&Arch, None));
			let St = run_rename(&Arch, "proje/sub", "yeni", &opts(None)).unwrap();
			assert_eq!(St.renamed, 4, "{Blocks:?}");
			assert_eq!(blocks_of(&Arch, None), Before, "{Blocks:?}: blocks copied byte for byte, coders kept");
			assert_eq!(metas(&Arch, None), renamed_keys(&Meta, "proje/sub", "proje/yeni"), "{Blocks:?}");
			assert_eq!(contents(&Arch, None), renamed_keys(&Data, "proje/sub", "proje/yeni"), "{Blocks:?}");
			assert_eq!(Data["proje/bos.txt"], b"");
			let _ = fs::remove_dir_all(&Out);
		}
	}

	#[test]
	fn sz_delete_encodes_again_only_the_blocks_it_cuts() {

		let Lzma2 = vec![EncoderMethod::ID_LZMA2.to_vec()];
		let Del = |Arch: &Path, P: &[&str]| delete(Arch, &P.iter().map(|S| S.to_string()).collect::<Vec<_>>(), &opts(None), &mut |_| {}, &|| false).unwrap();
		for (Blocks, Gone, KeptBlocks) in [
			(Blocks::NonSolid, vec!["proje/sub/b.txt"], vec![0, 2]),
			(Blocks::Two, vec!["proje/sub/b.txt"], vec![1]),
			(Blocks::Two, vec!["proje/a.txt", "proje/sub/b.txt"], vec![1]),
			(Blocks::Solid, vec!["proje/sub/deep/c.txt"], vec![]),
		] {
			let (Out, Arch) = build_7z(Blocks, None, false);
			let (Before, mut Meta, mut Data) = (blocks_of(&Arch, None), metas(&Arch, None), contents(&Arch, None));
			let St = Del(&Arch, &Gone);
			assert_eq!(St.removed, Gone.len() as u64);
			for G in &Gone {
				Meta.remove(*G);
				Data.remove(*G);
			}
			let After = blocks_of(&Arch, None);
			let Copied: Vec<_> = After.iter().filter(|B| B.0 != Lzma2).cloned().collect();
			assert_eq!(Copied, KeptBlocks.iter().map(|&i| Before[i].clone()).collect::<Vec<_>>(), "{Blocks:?} {Gone:?}");
			let Encoded = After.len() - Copied.len();
			assert_eq!(Encoded, matches!((Blocks, Gone.len()), (Blocks::Two, 1) | (Blocks::Solid, _)) as usize, "{Blocks:?} {Gone:?}");
			assert_eq!(metas(&Arch, None), Meta, "{Blocks:?} {Gone:?}");
			assert_eq!(contents(&Arch, None), Data, "{Blocks:?} {Gone:?}");
			let _ = fs::remove_dir_all(&Out);
		}
		let (Out, Arch) = build(Some(Format::SevenZ), "s.7z", None);
		Del(&Arch, &["proje/a.txt"]);
		let Ar = sz_read(&Arch, None);
		assert!(Ar.blocks.len() == 1 && Ar.is_solid, "{} blocks", Ar.blocks.len());
		let _ = fs::remove_dir_all(&Out);

	}

	#[test]
	fn sz_add_appends_blocks_after_the_copied_ones() {
		for Blocks in [Blocks::Solid, Blocks::NonSolid] {
			let (Out, Arch) = build_7z(Blocks, None, false);
			let (Before, Meta, mut Data) = (blocks_of(&Arch, None), metas(&Arch, None), contents(&Arch, None));
			let Src = Out.join("src");
			fs::create_dir_all(Src.join("klasor")).unwrap();
			fs::write(Src.join("yeni.txt"), b"yeni dosya").unwrap();
			fs::write(Src.join("klasor/bos"), b"").unwrap();
			let St = add(&Arch, &[Src.join("yeni.txt"), Src.join("klasor")], "proje/sub", &opts(None), &mut |_| {}, &|| false).unwrap();
			assert_eq!((St.added_files, St.added_dirs), (2, 1));
			let After = blocks_of(&Arch, None);
			assert_eq!(After[..Before.len()], Before[..], "{Blocks:?}: old blocks copied first");
			let MetaAfter = metas(&Arch, None);
			assert!(Meta.iter().all(|(k, v)| MetaAfter.get(k) == Some(v)), "{Blocks:?}");
			Data.insert("proje/sub/yeni.txt".into(), b"yeni dosya".to_vec());
			Data.insert("proje/sub/klasor/bos".into(), Vec::new());
			assert_eq!(contents(&Arch, None), Data, "{Blocks:?}");
			let _ = fs::remove_dir_all(&Out);
		}
	}

	#[test]
	fn sz_edits_keep_the_password() {

		let Aes = EncoderMethod::ID_AES256_SHA256.to_vec();
		for (Blocks, Header) in [(Blocks::Solid, true), (Blocks::Two, false)] {
			let (Out, Arch) = build_7z(Blocks, Some("gizli"), Header);
			let O = opts(Some("gizli"));
			let Bytes = fs::read(&Arch).unwrap();
			let E = run_rename(&Arch, "proje/a.txt", "z.txt", &opts(Some("yanlis"))).unwrap_err();
			assert_eq!(E.downcast_ref::<PasswordError>(), Some(&PasswordError::Wrong), "{Blocks:?}: {E:#}");
			assert_eq!(fs::read(&Arch).unwrap(), Bytes);
			assert!(!part_path(&Arch).exists());

			let (Before, mut Data) = (blocks_of(&Arch, Some("gizli")), contents(&Arch, Some("gizli")));
			run_rename(&Arch, "proje/a.txt", "z.txt", &O).unwrap();
			assert_eq!(blocks_of(&Arch, Some("gizli")), Before, "{Blocks:?}");
			let E = list_with(&Arch, &opts(None)).unwrap_err();
			assert_eq!(E.downcast_ref::<PasswordError>(), Some(&PasswordError::Required), "{Blocks:?}: {E:#}");
			Data = renamed_keys(&Data, "proje/a.txt", "proje/z.txt");
			assert_eq!(contents(&Arch, Some("gizli")), Data, "{Blocks:?}");

			delete(&Arch, &["proje/sub/b.txt".to_string()], &O, &mut |_| {}, &|| false).unwrap();
			Data.remove("proje/sub/b.txt");
			assert!(blocks_of(&Arch, Some("gizli")).iter().all(|b| b.0.contains(&Aes)), "{Blocks:?}");
			assert_eq!(contents(&Arch, Some("gizli")), Data, "{Blocks:?}");
			assert!(crate::needs_password(&Arch).unwrap());
			let _ = fs::remove_dir_all(&Out);
		}

	}

	#[test]
	fn sz_cancel_keeps_original() {

		let (Out, Arch) = build_7z(Blocks::Two, None, false);
		let Before = fs::read(&Arch).unwrap();
		let E = rename(&Arch, "proje/a.txt", "q.txt", &opts(None), &mut |_| {}, &|| true).unwrap_err();
		assert!(E.downcast_ref::<Cancelled>().is_some());
		let E = delete(&Arch, &["proje/a.txt".to_string()], &opts(None), &mut |_| {}, &|| true).unwrap_err();
		assert!(E.downcast_ref::<Cancelled>().is_some());
		assert_eq!(fs::read(&Arch).unwrap(), Before);
		assert!(!part_path(&Arch).exists());
		let _ = fs::remove_dir_all(&Out);

	}
}
