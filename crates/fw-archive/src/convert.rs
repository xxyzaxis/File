use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, anyhow};

use super::{
	CHUNK, Cancelled, CompressCtx, CompressOptions, Format, Kind, Options, Part, PasswordError, Progress, SOLID_BLOCK, compress_with, create_part,
	extract, is_tar, kind_of, names, open_stream, own, own_archive, sanitize, source_len, split_name, sz_content_methods_mt, tar_mtime, unique_path,
	zipwrite, zstd_encoder,
};

pub(crate) struct Member {
	pub(crate) name: String,
	pub(crate) is_dir: bool,
	pub(crate) size: u64,
	pub(crate) mtime: Option<SystemTime>,
}

enum Msg {
	Member(Member),
	Data(Vec<u8>),
	End,
}

pub(crate) fn convert(
	Archive: &Path,
	Format: Format,
	Level: u32,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<PathBuf> {

	let Some(Src) = Source::open(Archive)? else {
		return through_folder(Archive, Format, Level, progress, cancelled);
	};
	let Level = Level.min(9);
	let Dir = Archive.parent().unwrap_or(Path::new("."));
	let Name = Archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	let (Stem, _) = split_name(&Name);
	let Stem = if Stem.is_empty() { "Arşiv" } else { Stem };
	let Dest = unique_path(&Dir.join(format!("{Stem}.{}", Format.extension())), true);
	let PartPath = {
		let mut S = Dest.clone().into_os_string();
		S.push(".part");
		PathBuf::from(S)
	};
	let (List, Total, Base) = match &Src {
		Source::Own(A) => {
			let names = names::Names::of(A);
			let List = A.entries().iter().map(|E| own_member(&names, E)).collect::<Result<Vec<_>>>()?.into_iter().flatten().collect::<Vec<_>>();
			let Total = List.iter().map(|M| M.size).sum();
			(List, Total, 0)
		}
		Source::Tar(kind) if Format == Format::SevenZ => {
			let Len = source_len(Archive)?;
			(tar_list(*kind, Archive, Len * 2, progress, cancelled)?, Len * 2, Len)
		}
		Source::Tar(_) => (Vec::new(), source_len(Archive)?, 0),
	};
	let file = create_part(&PartPath).with_context(|| crate::tr::tr("Oluşturulamadı: {path}").replace("{path}", &PartPath.display().to_string()))?;
	let mut Part = Part::One(file, PartPath.clone());
	let Packed = AtomicU64::new(0);
	let (Tx, Rx) = sync_channel::<Msg>(64usize);
	let mut S = Stream {
		rx: Some(Rx),
		chunk: Vec::new(),
		at: 0,
		left: 0,
		ended: true,
		name: String::new(),
		progress,
		cancelled,
		base: Base,
		done: 0,
		total: Total,
		packed: matches!(Src, Source::Tar(_)).then_some(&Packed),
		last_emit: 0,
		was_cancelled: false,
		error: None,
	};
	let mut Quiet = |_: Progress| {};
	let mut Ctx = CompressCtx { progress: &mut Quiet, cancelled, done: 0, total: 0, last_emit: 0, was_cancelled: false, current: String::new() };
	let (Src, Packed) = (&Src, &Packed);
	let Res = std::thread::scope(|Sc| {
		let Source = Sc.spawn(move || Src.send(Archive, Tx, Packed));
		let Written = match Format {
			Format::Zip => zipwrite::write_stream(&mut S, &mut Part, Level, &mut Ctx),
			Format::SevenZ => write_7z(&List, &mut S, &mut Part, Level),
			Format::TarZst | Format::Tar | Format::TarGz => write_tar(Format, &mut S, &mut Part, Level),
		};
		S.rx = None;
		let Sent = Source.join().unwrap_or_else(|_| Err(anyhow!(crate::tr::tr("Arşiv girdisi okunamadı: {name}").replace("{name}", &S.name))));
		match (Written, Sent) {
			(Ok(()), Ok(())) => Ok(()),
			(_, Err(E)) => Err(E),
			(Err(E), Ok(())) => Err(S.error.take().unwrap_or(E)),
		}
	});
	drop(Part);
	let Res = Res.and_then(|()| {
		fs::rename(&PartPath, &Dest).with_context(|| crate::tr::tr("Arşiv kaydedilemedi: {path}").replace("{path}", &Dest.display().to_string()))
	});
	match Res {
		Ok(()) => {
			S.done = S.total.saturating_sub(S.base);
			S.packed = None;
			S.emit(true);
			Ok(Dest)
		}
		Err(E) => {
			let _ = fs::remove_file(&PartPath);
			if S.was_cancelled || Ctx.was_cancelled || cancelled() { Err(Cancelled.into()) } else { Err(E) }
		}
	}

}

fn through_folder(
	Archive: &Path,
	Format: Format,
	Level: u32,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<PathBuf> {

	struct Gone(PathBuf);
	impl Drop for Gone {
		fn drop(&mut self) {
			let _ = fs::remove_dir_all(&self.0);
		}
	}
	let Dir = Archive.parent().unwrap_or(Path::new("."));
	let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_nanos());
	let Work = Gone(Dir.join(format!(".fw-convert-{}-{Stamp}", std::process::id())));
	let mut Half = |P: Progress, Second: bool| {
		let Total = P.total_bytes.max(1);
		progress(Progress { done_bytes: if Second { Total + P.done_bytes } else { P.done_bytes }, total_bytes: Total * 2, current: P.current });
	};
	extract(Archive, &Work.0, &mut |P| Half(P, false), cancelled)?;
	let Sources: Vec<PathBuf> = fs::read_dir(&Work.0)?.flatten().map(|E| E.path()).collect();
	let Name = Archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	let (Stem, _) = split_name(&Name);
	let Stem = if Stem.is_empty() { "Arşiv" } else { Stem };
	let Dest = unique_path(&Dir.join(format!("{Stem}.{}", Format.extension())), true);
	compress_with(&Sources, &Dest, Format, Level, &CompressOptions::default(), &mut |P| Half(P, true), cancelled)?;
	Ok(Dest)

}

enum Source {
	Own(rarchive::Archive),
	Tar(Kind),
}

impl Source {
	fn open(Archive: &Path) -> Result<Option<Source>> {

		let kind = kind_of(Archive).with_context(|| crate::tr::tr("Desteklenmeyen arşiv türü: {path}").replace("{path}", &Archive.display().to_string()))?;
		match kind {
			Kind::Zip | Kind::SevenZ | Kind::Rar => {
				let Some(A) = own_archive(Archive, &Options::default())? else { return Ok(None) };
				if A.needs_password() {
					return Err(PasswordError::Required.into());
				}
				Ok(Some(Source::Own(A)))
			}
			K if is_tar(K) => Ok(Some(Source::Tar(K))),
			_ => Ok(None),
		}

	}

	fn send(&self, Archive: &Path, Tx: SyncSender<Msg>, Packed: &AtomicU64) -> Result<()> {
		match self {
			Source::Own(A) => {
				let mut Sink = ChanSink { tx: Tx, names: names::Names::of(A), buf: Vec::new(), open: false, gone: false, error: None };
				let R = A.extract(&mut Sink);
				if Sink.gone {
					return Ok(());
				}
				if let Some(E) = Sink.error {
					return Err(E);
				}
				R.map_err(own::map_err)
			}
			Source::Tar(kind) => {
				let gone = Cell::new(false);
				let Put = |M: Msg| {
					Tx.send(M).map_err(|_| {
						gone.set(true);
						anyhow!("gone")
					})
				};
				let R = tar_walk(*kind, Archive, &mut |M, Data, read| {
					let IsDir = M.is_dir;
					Put(Msg::Member(M))?;
					while !IsDir {
						let mut Chunk = Vec::with_capacity(CHUNK);
						let n = (&mut *Data).take(CHUNK as u64).read_to_end(&mut Chunk).context(crate::tr::tr("Tar girdisi okunamadı"))?;
						Packed.store(read.get(), Ordering::Relaxed);
						if n == 0 {
							break;
						}
						Put(Msg::Data(Chunk))?;
					}
					Put(Msg::End)
				});
				if gone.get() { Ok(()) } else { R }
			}
		}
	}
}

fn own_member(names: &names::Names, E: &rarchive::Entry) -> Result<Option<Member>> {

	let Some(Rel) = sanitize(&names.of_entry(E))? else { return Ok(None) };
	if E.is_link {
		return Ok(None);
	}
	Ok(Some(Member { name: path_name(&Rel), is_dir: E.is_dir, size: if E.is_dir { 0 } else { E.size }, mtime: own::mtime(E) }))

}

fn path_name(Rel: &Path) -> String {
	Rel.iter().map(|C| C.to_string_lossy()).collect::<Vec<_>>().join("/")
}

struct ChanSink {
	tx: SyncSender<Msg>,
	names: names::Names,
	buf: Vec<u8>,
	open: bool,
	gone: bool,
	error: Option<anyhow::Error>,
}

impl ChanSink {
	fn put(&mut self, M: Msg) -> io::Result<()> {
		self.tx.send(M).map_err(|_| {
			self.gone = true;
			io::Error::other("gone")
		})
	}
}

impl rarchive::Sink for ChanSink {
	fn begin(&mut self, E: &rarchive::Entry) -> io::Result<bool> {

		let M = match own_member(&self.names, E) {
			Ok(Some(M)) => M,
			Ok(None) => return Ok(false),
			Err(X) => {
				self.error = Some(X);
				return Err(io::Error::other("stopped"));
			}
		};
		self.put(Msg::Member(M))?;
		self.open = true;
		Ok(true)

	}

	fn data(&mut self, B: &[u8]) -> io::Result<()> {

		self.buf.extend_from_slice(B);
		if self.buf.len() >= CHUNK {
			let Full = std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK));
			self.put(Msg::Data(Full))?;
		}
		Ok(())

	}

	fn end(&mut self, _: &rarchive::Entry) -> io::Result<()> {

		if !std::mem::take(&mut self.open) {
			return Ok(());
		}
		if !self.buf.is_empty() {
			let Rest = std::mem::take(&mut self.buf);
			self.put(Msg::Data(Rest))?;
		}
		self.put(Msg::End)

	}
}

fn tar_walk(kind: Kind, Archive: &Path, Each: &mut dyn FnMut(Member, &mut dyn Read, &Cell<u64>) -> Result<()>) -> Result<()> {

	let read = std::rc::Rc::new(Cell::new(0u64));
	let mut Ar = tar::Archive::new(open_stream(kind, Archive, read.clone())?);
	for E in Ar.entries().context(crate::tr::tr("Tar okunamadı"))? {
		let mut E = E.context(crate::tr::tr("Tar girdisi okunamadı"))?;
		let Name = String::from_utf8_lossy(&E.path_bytes()).into_owned();
		let T = E.header().entry_type();
		if T.is_dir() || T.is_file() || T.is_contiguous() {
			let Some(Rel) = sanitize(&Name)? else { continue };
			let Mtime = E.header().mtime().ok().and_then(tar_mtime);
			let M = Member { name: path_name(&Rel), is_dir: T.is_dir(), size: if T.is_dir() { 0 } else { E.size() }, mtime: Mtime };
			Each(M, &mut E, &read)?;
		} else if T.is_symlink() || T.is_hard_link() {
			sanitize(&Name)?;
		}
	}
	Ok(())

}

fn tar_list(kind: Kind, Archive: &Path, Total: u64, progress: &mut dyn FnMut(Progress), cancelled: &dyn Fn() -> bool) -> Result<Vec<Member>> {

	let mut List = Vec::new();
	let mut Buf = vec![0u8; CHUNK];
	let mut Last = 0u64;
	tar_walk(kind, Archive, &mut |M, Data, read| {
		loop {
			if cancelled() {
				return Err(Cancelled.into());
			}
			if read.get().saturating_sub(Last) >= 128 * 1024 {
				Last = read.get();
				progress(Progress { done_bytes: Last, total_bytes: Total, current: M.name.clone() });
			}
			if Data.read(&mut Buf).context(crate::tr::tr("Tar girdisi okunamadı"))? == 0 {
				break;
			}
		}
		List.push(M);
		Ok(())
	})?;
	Ok(List)

}

pub(crate) struct Stream<'a> {
	rx: Option<Receiver<Msg>>,
	chunk: Vec<u8>,
	at: usize,
	left: u64,
	ended: bool,
	name: String,
	progress: &'a mut dyn FnMut(Progress),
	cancelled: &'a dyn Fn() -> bool,
	base: u64,
	done: u64,
	total: u64,
	packed: Option<&'a AtomicU64>,
	last_emit: u64,
	was_cancelled: bool,
	error: Option<anyhow::Error>,
}

impl Stream<'_> {
	pub(crate) fn next_member(&mut self) -> Result<Option<Member>> {

		let mut Skip = vec![0u8; if self.left > 0 { CHUNK } else { 0 }];
		while self.left > 0 || !self.ended {
			if self.read(&mut Skip)? == 0 && self.left > 0 {
				return Err(self.fail().into());
			}
		}
		match self.recv()? {
			None => Ok(None),
			Some(Msg::Member(M)) => {
				self.name.clone_from(&M.name);
				(self.left, self.ended) = (M.size, false);
				self.emit(false);
				Ok(Some(M))
			}
			Some(_) => Err(self.fail().into()),
		}

	}

	fn recv(&mut self) -> io::Result<Option<Msg>> {
		loop {
			let Some(Rx) = &self.rx else { return Ok(None) };
			match Rx.recv_timeout(Duration::from_millis(25)) {
				Ok(M) => return Ok(Some(M)),
				Err(RecvTimeoutError::Disconnected) => return Ok(None),
				Err(RecvTimeoutError::Timeout) => {
					if (self.cancelled)() {
						self.was_cancelled = true;
						return Err(io::Error::other("iptal"));
					}
					self.emit(false);
				}
			}
		}
	}

	fn fail(&mut self) -> io::Error {

		let E = anyhow!(crate::tr::tr("Arşiv girdisi okunamadı: {name}").replace("{name}", &self.name));
		let Text = E.to_string();
		self.error.get_or_insert(E);
		io::Error::other(Text)

	}

	fn emit(&mut self, Force: bool) {

		let Done = self.base + self.packed.map_or(self.done, |P| P.load(Ordering::Relaxed));
		if Force || Done.saturating_sub(self.last_emit) >= 128 * 1024 {
			self.last_emit = Done;
			(self.progress)(Progress { done_bytes: Done.min(self.total), total_bytes: self.total, current: self.name.clone() });
		}

	}
}

impl Read for Stream<'_> {
	fn read(&mut self, Buf: &mut [u8]) -> io::Result<usize> {

		if (self.cancelled)() {
			self.was_cancelled = true;
			return Err(io::Error::other("iptal"));
		}
		if self.left == 0 {
			if !self.ended {
				match self.recv()? {
					Some(Msg::End) => self.ended = true,
					_ => return Err(self.fail()),
				}
			}
			return Ok(0);
		}
		while self.at >= self.chunk.len() {
			match self.recv()? {
				Some(Msg::Data(D)) if D.len() as u64 <= self.left => (self.chunk, self.at) = (D, 0),
				_ => return Err(self.fail()),
			}
		}
		let n = Buf.len().min(self.chunk.len() - self.at);
		Buf[..n].copy_from_slice(&self.chunk[self.at..self.at + n]);
		self.at += n;
		self.left -= n as u64;
		self.done += n as u64;
		self.emit(false);
		Ok(n)

	}
}

fn write_tar(Format: Format, S: &mut Stream, Part: &mut Part, Level: u32) -> Result<()> {

	let Out = BufWriter::with_capacity(CHUNK, Part);
	match Format {
		Format::TarZst => tar_members(zstd_encoder(Out, Level)?, S)?.finish()?.flush()?,
		Format::TarGz => tar_members(crate::pardeflate::ParGz::new(Out, Level)?, S)?.finish()?.flush()?,
		_ => tar_members(Out, S)?.flush()?,
	}
	Ok(())

}

fn tar_members<W: Write>(W: W, S: &mut Stream) -> Result<W> {

	let mut Tb = tar::Builder::new(W);
	while let Some(M) = S.next_member()? {
		let mut H = tar::Header::new_gnu();
		H.set_uid(0);
		H.set_gid(0);
		H.set_mtime(M.mtime.unwrap_or_else(SystemTime::now).duration_since(SystemTime::UNIX_EPOCH).map_or(0, |D| D.as_secs()));
		if M.is_dir {
			H.set_mode(0o755);
			H.set_entry_type(tar::EntryType::Directory);
			H.set_size(0);
			Tb.append_data(&mut H, format!("{}/", M.name), io::empty())?;
		} else {
			H.set_mode(0o644);
			H.set_entry_type(tar::EntryType::Regular);
			H.set_size(M.size);
			Tb.append_data(&mut H, &M.name, &mut *S)?;
		}
	}
	Ok(Tb.into_inner()?)

}

fn write_7z(List: &[Member], S: &mut Stream, Part: &mut Part, Level: u32) -> Result<()> {

	use sevenz_rust2::{ArchiveEntry, ArchiveWriter, NtTime, SourceReader};
	let Entry = |M: &Member| {
		let mut E = if M.is_dir { ArchiveEntry::new_directory(&M.name) } else { ArchiveEntry::new_file(&M.name) };
		if let Ok(T) = NtTime::try_from(M.mtime.unwrap_or_else(SystemTime::now)) {
			E.last_modified_date = T;
			E.has_last_modified_date = true;
		}
		E
	};
	let mut Sw = ArchiveWriter::new(Part).map_err(|E| anyhow::Error::new(E).context(crate::tr::tr("7z oluşturulamadı")))?;
	Sw.set_content_methods(sz_content_methods_mt(Level, None, true, None));
	for M in List.iter().filter(|M| M.is_dir || M.size == 0) {
		Sw.push_archive_entry::<&[u8]>(Entry(M), None).map_err(|E| anyhow::Error::new(E).context("7z'ye eklenemedi"))?;
	}
	let Files: Vec<&Member> = List.iter().filter(|M| !M.is_dir && M.size > 0).collect();
	let cell = RefCell::new(&mut *S);
	let mut Start = 0;
	while Start < Files.len() {
		let mut End = Start;
		let mut Bytes = 0u64;
		while End < Files.len() && (End == Start || Bytes + Files[End].size <= SOLID_BLOCK) {
			Bytes += Files[End].size;
			End += 1;
		}
		let Block = &Files[Start..End];
		let Entries: Vec<ArchiveEntry> = Block.iter().map(|M| Entry(M)).collect();
		let Readers: Vec<SourceReader<Next>> = Block.iter().map(|M| SourceReader::new(Next { s: &cell, m: M, started: false })).collect();
		Sw.push_archive_entries(Entries, Readers).map_err(|E| anyhow::Error::new(E).context("7z'ye eklenemedi"))?;
		Start = End;
	}
	let mut S = cell.borrow_mut();
	while let Some(M) = S.next_member()? {
		if !M.is_dir && M.size > 0 {
			return Err(S.fail().into());
		}
	}
	Sw.finish()?.flush()?;
	Ok(())

}

struct Next<'a, 'b> {
	s: &'a RefCell<&'a mut Stream<'b>>,
	m: &'a Member,
	started: bool,
}

impl Read for Next<'_, '_> {
	fn read(&mut self, Buf: &mut [u8]) -> io::Result<usize> {

		let mut S = self.s.borrow_mut();
		while !self.started {
			match S.next_member() {
				Ok(Some(M)) if !M.is_dir && M.size > 0 => {
					if M.name != self.m.name || M.size != self.m.size {
						return Err(S.fail());
					}
					self.started = true;
				}
				Ok(Some(_)) => {}
				Ok(None) => return Err(S.fail()),
				Err(E) => return Err(io::Error::other(E.to_string())),
			}
		}
		S.read(Buf)

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Cancelled, CompressOptions, PasswordError, compress, compress_with, extract, list, rar};
	use std::collections::BTreeMap;
	use std::fs::File;
	use std::sync::atomic::AtomicU32;
	use std::time::UNIX_EPOCH;

	static N: AtomicU32 = AtomicU32::new(0);

	fn tmp(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join("fw-archive-tests").join(format!("convert-{Tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		D

	}

	fn tree(Base: &Path) -> PathBuf {

		let Root = Base.join("proje");
		fs::create_dir_all(Root.join("alt/derin")).unwrap();
		fs::create_dir_all(Root.join("boş klasör")).unwrap();
		let Big: Vec<u8> = (0..700_000u32).map(|I| (I.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
		let Files: [(&str, &[u8]); 5] = [
			("a.txt", b"merhaba dunya"),
			("büyük.bin", &Big),
			("alt/b.txt", b"ikinci"),
			("alt/boş.dat", b""),
			("alt/derin/çğü.txt", "çğüşiö içerik".as_bytes()),
		];
		for (I, (Name, Data)) in Files.iter().enumerate() {
			let P = Root.join(Name);
			fs::write(&P, Data).unwrap();
			let T = UNIX_EPOCH + Duration::from_secs(1_600_000_000 + 86_402 * I as u64);
			File::options().write(true).open(&P).unwrap().set_modified(T).unwrap();
		}
		Root

	}

	fn snapshot(Root: &Path) -> BTreeMap<String, (bool, Vec<u8>, SystemTime)> {

		fn walk(Dir: &Path, Prefix: &str, Out: &mut BTreeMap<String, (bool, Vec<u8>, SystemTime)>) {
			for E in fs::read_dir(Dir).unwrap().flatten() {
				let Name = format!("{Prefix}{}", E.file_name().to_string_lossy());
				let M = E.metadata().unwrap();
				if M.is_dir() {
					Out.insert(Name.clone(), (true, Vec::new(), M.modified().unwrap()));
					walk(&E.path(), &format!("{Name}/"), Out);
				} else {
					Out.insert(Name, (false, fs::read(E.path()).unwrap(), M.modified().unwrap()));
				}
			}
		}
		let mut Out = BTreeMap::new();
		walk(Root, "", &mut Out);
		Out

	}

	fn only(Dir: &Path, Keep: &[&Path]) {

		let Left: Vec<PathBuf> = fs::read_dir(Dir).unwrap().flatten().map(|E| E.path()).filter(|P| !Keep.contains(&P.as_path())).collect();
		assert!(Left.is_empty(), "left behind: {Left:?}");

	}

	fn round_trip(Src: &Path, Format: Format) {

		let mut Last = Progress::default();
		let Made = convert(Src, Format, 5, &mut |P| Last = P, &|| false).unwrap();
		let Ext = format!(".{}", Format.extension());
		assert!(Made.to_string_lossy().ends_with(&Ext), "{}", Made.display());
		assert!(Last.done_bytes == Last.total_bytes && Last.total_bytes > 0, "{Last:?}");
		let (Want, Got) = (tmp("want"), tmp("got"));
		extract(Src, &Want, &mut |_| {}, &|| false).unwrap();
		extract(&Made, &Got, &mut |_| {}, &|| false).unwrap();
		let (WantAll, GotAll) = (snapshot(&Want), snapshot(&Got));
		assert_eq!(WantAll.keys().collect::<Vec<_>>(), GotAll.keys().collect::<Vec<_>>(), "{} -> {Ext}", Src.display());
		assert!(WantAll.keys().any(|k| k.ends_with("boş klasör")), "{WantAll:?}");
		for (Name, (Dir, Bytes, T)) in &WantAll {
			let (GotDir, GotBytes, GotT) = &GotAll[Name];
			assert_eq!(Dir, GotDir, "{Name}");
			assert!(Bytes == GotBytes, "{Name}: the bytes differ ({} -> {Ext})", Src.display());
			if !Dir {
				let Diff = T.duration_since(*GotT).unwrap_or_else(|E| E.duration());
				assert!(Diff <= Duration::from_secs(2), "{Name}: {Diff:?} ({} -> {Ext})", Src.display());
			}
		}
		let _ = fs::remove_file(&Made);
		let _ = fs::remove_dir_all(&Want);
		let _ = fs::remove_dir_all(&Got);
		only(Src.parent().unwrap(), &[Src, &Src.parent().unwrap().join("proje")]);

	}

	fn source(Base: &Path, Format: Format, Name: &str) -> PathBuf {

		let Root = tree(Base);
		let Arch = Base.join(Name);
		compress(&[Root], &Arch, Format, 5, &mut |_| {}, &|| false).unwrap();
		Arch

	}

	#[test]
	fn a_zip_converts_into_every_format() {

		let Base = tmp("zip");
		let Zip = source(&Base, Format::Zip, "kaynak.zip");
		for Format in [Format::TarZst, Format::SevenZ, Format::Zip, Format::Tar, Format::TarGz] {
			round_trip(&Zip, Format);
		}
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_7z_converts_into_zip_and_tar_zst() {

		let Base = tmp("7z");
		let Sz = source(&Base, Format::SevenZ, "kaynak.7z");
		round_trip(&Sz, Format::Zip);
		round_trip(&Sz, Format::TarZst);
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_tar_gz_converts_into_zip_and_7z() {

		let Base = tmp("targz");
		let Tgz = source(&Base, Format::TarGz, "kaynak.tar.gz");
		round_trip(&Tgz, Format::Zip);
		round_trip(&Tgz, Format::SevenZ);
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_rar_converts_into_tar_zst() {

		use rar::fixture::{Item, volume};
		let Base = tmp("rar");
		let Big: Vec<u8> = (0..300_000u32).map(|I| (I % 253) as u8).collect();
		let Items = [Item::Dir("d"), Item::File("d/a.txt", b"bir"), Item::File("b.bin", &Big), Item::Dir("bos")];
		let Rar = Base.join("kaynak.rar");
		fs::write(&Rar, volume(&Items, 0, false)).unwrap();
		let Made = convert(&Rar, Format::TarZst, 5, &mut |_| {}, &|| false).unwrap();
		let Got = tmp("rar-got");
		extract(&Made, &Got, &mut |_| {}, &|| false).unwrap();
		assert_eq!(fs::read(Got.join("d/a.txt")).unwrap(), b"bir");
		assert_eq!(fs::read(Got.join("b.bin")).unwrap(), Big);
		assert!(Got.join("bos").is_dir());
		let _ = fs::remove_dir_all(&Base);
		let _ = fs::remove_dir_all(&Got);

	}

	#[test]
	fn a_password_source_fails_and_leaves_nothing() {

		let Base = tmp("pw");
		let Root = tree(&Base);
		for (Format, Name, Into) in [(Format::Zip, "gizli.zip", Format::TarZst), (Format::SevenZ, "gizli.7z", Format::Zip)] {
			let Arch = Base.join(Name);
			let Opts = CompressOptions { password: Some("gizli-şifre".into()), ..Default::default() };
			compress_with(&[Root.clone()], &Arch, Format, 5, &Opts, &mut |_| {}, &|| false).unwrap();
			let E = convert(&Arch, Into, 5, &mut |_| {}, &|| false).unwrap_err();
			assert_eq!(E.downcast_ref::<PasswordError>(), Some(&PasswordError::Required), "{Name}: {E:#}");
			only(&Base, &[&Root, &Arch, &Base.join("gizli.zip")]);
		}
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_cancel_while_writing_leaves_nothing() {

		let Base = tmp("cancel");
		let Zip = source(&Base, Format::Zip, "kaynak.zip");
		let Tgz = Base.join("kaynak.tar.gz");
		compress(&[Base.join("proje")], &Tgz, Format::TarGz, 5, &mut |_| {}, &|| false).unwrap();
		let Writing = || fs::read_dir(&Base).unwrap().flatten().any(|E| E.file_name().to_string_lossy().ends_with(".part"));
		for (Src, Format) in [(&Zip, Format::Zip), (&Zip, Format::SevenZ), (&Zip, Format::TarZst), (&Tgz, Format::Zip), (&Tgz, Format::SevenZ)] {
			let E = convert(Src, Format, 5, &mut |_| {}, &Writing).unwrap_err();
			assert!(E.downcast_ref::<Cancelled>().is_some(), "{} -> {Format:?}: {E:#}", Src.display());
			only(&Base, &[&Zip, &Tgz, &Base.join("proje")]);
		}
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_name_that_climbs_out_stops_it_before_anything_is_written() {

		let Base = tmp("slip");
		let Arch = Base.join("kotu.zip");
		{
			let mut Zw = zip::ZipWriter::new(File::create(&Arch).unwrap());
			let O = zip::write::SimpleFileOptions::default();
			Zw.start_file("iyi.txt", O).unwrap();
			Zw.write_all(b"ok").unwrap();
			Zw.start_file("../evil.txt", O).unwrap();
			Zw.write_all(b"pwn").unwrap();
			Zw.finish().unwrap();
		}
		let E = convert(&Arch, Format::TarZst, 5, &mut |_| {}, &|| false).unwrap_err();
		assert!(E.to_string().contains("Güvensiz"), "{E:#}");
		only(&Base, &[&Arch]);
		let _ = fs::remove_dir_all(&Base);

	}

	#[test]
	fn the_members_are_listed_as_in_the_source() {

		let Base = tmp("names");
		let Zip = source(&Base, Format::Zip, "kaynak.zip");
		let names = |P: &Path| {
			let mut V: Vec<(String, bool)> = list(P).unwrap().into_iter().map(|E| (E.path.trim_end_matches('/').to_string(), E.is_dir)).collect();
			V.sort();
			V
		};
		for Format in [Format::TarZst, Format::SevenZ] {
			let Made = convert(&Zip, Format, 5, &mut |_| {}, &|| false).unwrap();
			assert_eq!(names(&Made), names(&Zip), "{Format:?}");
			let _ = fs::remove_file(&Made);
		}
		let _ = fs::remove_dir_all(&Base);

	}
}
