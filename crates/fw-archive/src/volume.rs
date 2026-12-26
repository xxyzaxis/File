use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

pub fn split_number(Name: &str) -> Option<(&str, u32)> {

	let Dot = Name.rfind('.')?;
	let (Base, Digits) = (&Name[..Dot], &Name[Dot + 1..]);
	if Dot == 0 || Digits.len() < 3 || !Digits.bytes().all(|B| B.is_ascii_digit()) {
		return None;
	}
	Some((Base, Digits.parse().ok()?))

}

pub fn is_first_part(path: &Path) -> bool {
	path.file_name().and_then(|n| n.to_str()).and_then(split_number).is_some_and(|(_, n)| n == 1)
}

fn rar_part_name(Name: &str) -> Option<(&str, u32, usize)> {

	let Lower = Name.to_ascii_lowercase();
	let Stem = Lower.strip_suffix(".rar")?;
	let I = Stem.rfind(".part")?;
	let Digits = &Stem[I + 5..];
	if Digits.is_empty() || !Digits.bytes().all(|B| B.is_ascii_digit()) {
		return None;
	}
	Some((&Name[..I], Digits.parse().ok()?, Digits.len()))

}

fn rar_old_base(Name: &str) -> Option<&str> {

	let Dot = Name.rfind('.')?;
	let Ext = Name[Dot + 1..].to_ascii_lowercase();
	let D = Ext.strip_prefix('r')?;
	(D.len() >= 2 && D.bytes().all(|B| B.is_ascii_digit())).then(|| &Name[..Dot])

}

pub fn volume_set(First: &Path) -> Vec<PathBuf> {

	let Some(Name) = First.file_name().and_then(|n| n.to_str()) else { return vec![First.to_path_buf()] };
	let Dir = First.parent().unwrap_or(Path::new(""));
	if let Some((Base, _, Width)) = rar_part_name(Name) {
		let mut Out = Vec::new();
		for I in 1..100_000u32 {
			let P = Dir.join(format!("{Base}.part{I:0Width$}.rar"));
			if !P.is_file() {
				break;
			}
			Out.push(P);
		}
		return if Out.is_empty() { vec![First.to_path_buf()] } else { Out };
	}
	let OldBase = rar_old_base(Name).or_else(|| Name.to_ascii_lowercase().ends_with(".rar").then(|| &Name[..Name.len() - 4]));
	if let Some(Base) = OldBase {
		let mut Out = vec![Dir.join(format!("{Base}.rar"))];
		'outer: for Letter in ['r', 's'] {
			for I in 0..100u32 {
				let P = Dir.join(format!("{Base}.{Letter}{I:02}"));
				if !P.is_file() {
					break 'outer;
				}
				Out.push(P);
			}
		}
		return Out;
	}
	let Some((Base, Num)) = split_number(Name) else {
		return vec![First.to_path_buf()];
	};
	let Width = Name.len() - Base.len() - 1;
	let mut Out = Vec::new();
	for I in 1..100_000u32 {
		let P = Dir.join(format!("{Base}.{I:0Width$}"));
		if P.is_file() {
			Out.push(P);
		} else {
			break;
		}
	}
	if Out.is_empty() {
		let _ = Num;
		Out.push(First.to_path_buf());
	}
	Out

}

pub struct VolumeReader {
	parts: Vec<(File, u64)>,
	starts: Vec<u64>,
	total: u64,
	pos: u64,
}

impl VolumeReader {
	pub fn open(Paths: &[PathBuf]) -> io::Result<Self> {

		let mut Parts = Vec::with_capacity(Paths.len());
		let mut Starts = Vec::with_capacity(Paths.len());
		let mut Total = 0u64;
		for P in Paths {
			let F = File::open(P)?;
			let Len = F.metadata()?.len();
			Starts.push(Total);
			Total += Len;
			Parts.push((F, Len));
		}
		Ok(VolumeReader { parts: Parts, starts: Starts, total: Total, pos: 0 })

	}
}

impl Read for VolumeReader {
	fn read(&mut self, Buf: &mut [u8]) -> io::Result<usize> {

		if Buf.is_empty() || self.pos >= self.total {
			return Ok(0);
		}
		let Idx = self.starts.partition_point(|&S| S <= self.pos) - 1;
		let (file, Len) = &mut self.parts[Idx];
		let Off = self.pos - self.starts[Idx];
		let Want = Buf.len().min((*Len - Off) as usize);
		if Want == 0 {
			return Ok(0);
		}
		file.seek(SeekFrom::Start(Off))?;
		let n = file.read(&mut Buf[..Want])?;
		self.pos += n as u64;
		Ok(n)

	}
}

impl Seek for VolumeReader {
	fn seek(&mut self, From: SeekFrom) -> io::Result<u64> {

		let New = match From {
			SeekFrom::Start(n) => n as i128,
			SeekFrom::End(D) => self.total as i128 + D as i128,
			SeekFrom::Current(D) => self.pos as i128 + D as i128,
		};
		if New < 0 {
			return Err(io::Error::new(io::ErrorKind::InvalidInput, "negatif konum"));
		}
		self.pos = New as u64;
		Ok(self.pos)

	}
}

pub fn open_source(path: &Path) -> io::Result<Box<dyn ReadSeek>> {

	if is_first_part(path) {
		let Set = volume_set(path);
		return Ok(Box::new(VolumeReader::open(&Set)?));
	}
	Ok(Box::new(File::open(path)?))

}

pub fn source_len(path: &Path) -> io::Result<u64> {

	if is_first_part(path) {
		let mut T = 0;
		for P in volume_set(path) {
			T += std::fs::metadata(P)?.len();
		}
		return Ok(T);
	}
	Ok(std::fs::metadata(path)?.len())

}

pub(crate) struct VolumeWriter {
	path: PathBuf,
	size: u64,
	parts: Vec<Written>,
	pos: u64,
	len: u64,
	open_max: usize,
	clock: u64,
}

struct Written {
	file: Option<File>,
	cursor: u64,
	used: u64,
	id: (u64, u64),
}

const ZEROS: [u8; 4096] = [0; 4096];

impl VolumeWriter {
	pub(crate) fn new(path: &Path, Size: u64) -> io::Result<Self> {
		Self::with_open_max(path, Size, 64usize)
	}

	fn with_open_max(path: &Path, Size: u64, OpenMax: usize) -> io::Result<Self> {

		let mut W = VolumeWriter { path: path.to_path_buf(), size: Size.max(1), parts: Vec::new(), pos: 0, len: 0, open_max: OpenMax.max(1), clock: 0 };
		W.part(0)?;
		Ok(W)

	}

	pub(crate) fn len(&self) -> u64 {
		self.len
	}

	pub(crate) fn path(&self) -> &Path {
		&self.path
	}

	fn part(&mut self, I: usize) -> io::Result<&mut Written> {

		self.clock += 1;
		if self.parts.get(I).is_none_or(|P| P.file.is_none()) {
			if self.parts.iter().filter(|P| P.file.is_some()).count() >= self.open_max {
				if let Some(Oldest) = self.parts.iter_mut().filter(|P| P.file.is_some()).min_by_key(|P| P.used) {
					Oldest.file = None;
				}
			}
			let path = part_name(&self.path, I, true);
			if I == self.parts.len() {
				let file = crate::create_part(&path).map_err(|E| at_path(E, &path))?;
				let Id = file_id(&file)?;
				self.parts.push(Written { file: Some(file), cursor: 0, used: 0, id: Id });
			} else {
				let file = File::options().write(true).open(&path).map_err(|E| at_path(E, &path))?;
				if file_id(&file)? != self.parts[I].id {
					return Err(io::Error::other(cannot_save(&path)));
				}
				self.parts[I].file = Some(file);
				self.parts[I].cursor = 0;
			}
		}
		let P = &mut self.parts[I];
		P.used = self.clock;
		Ok(P)

	}

	fn put(&mut self, At: u64, Buf: &[u8]) -> io::Result<usize> {

		let Off = At % self.size;
		let n = (Buf.len() as u64).min(self.size - Off) as usize;
		let P = self.part((At / self.size) as usize)?;
		let file = P.file.as_mut().expect("part() leaves it open");
		if P.cursor != Off {
			file.seek(SeekFrom::Start(Off))?;
		}
		file.write_all(&Buf[..n])?;
		P.cursor = Off + n as u64;
		self.len = self.len.max(At + n as u64);
		Ok(n)

	}

	pub(crate) fn finish(mut self) -> io::Result<PathBuf> {

		for P in &mut self.parts {
			P.file = None;
		}
		let Names: Vec<(PathBuf, PathBuf)> = match self.parts.len() {
			1 => vec![(part_name(&self.path, 0, true), self.path.clone())],
			n => (0..n).map(|I| (part_name(&self.path, I, true), part_name(&self.path, I, false))).collect(),
		};
		let mut Renamed = 0;
		let mut RenameAll = || -> io::Result<()> {
			if Names.len() > 1 {
				if let Some((_, Taken)) = Names.iter().find(|(_, To)| fs::symlink_metadata(To).is_ok()) {
					return Err(io::Error::new(io::ErrorKind::AlreadyExists, cannot_save(Taken)));
				}
			}
			for (From, To) in &Names {
				fs::rename(From, To).map_err(|E| at_path(E, To))?;
				Renamed += 1;
			}
			Ok(())
		};
		if let Err(E) = RenameAll() {
			for (I, (From, To)) in Names.iter().enumerate() {
				let _ = fs::remove_file(if I < Renamed { To } else { From });
			}
			return Err(E);
		}
		Ok(Names[0].1.clone())

	}

	pub(crate) fn discard(mut self) {

		for P in &mut self.parts {
			P.file = None;
		}
		for I in 0..self.parts.len() {
			let _ = fs::remove_file(part_name(&self.path, I, true));
		}

	}
}

impl Write for VolumeWriter {
	fn write(&mut self, Buf: &[u8]) -> io::Result<usize> {

		if Buf.is_empty() {
			return Ok(0);
		}
		while self.len < self.pos {
			let Gap = (self.pos - self.len).min(ZEROS.len() as u64) as usize;
			self.put(self.len, &ZEROS[..Gap])?;
		}
		let n = self.put(self.pos, Buf)?;
		self.pos += n as u64;
		Ok(n)

	}

	fn flush(&mut self) -> io::Result<()> {

		for P in &mut self.parts {
			if let Some(F) = &mut P.file {
				F.flush()?;
			}
		}
		Ok(())

	}
}

impl Seek for VolumeWriter {
	fn seek(&mut self, From: SeekFrom) -> io::Result<u64> {

		let New = match From {
			SeekFrom::Start(n) => n as i128,
			SeekFrom::End(D) => self.len as i128 + D as i128,
			SeekFrom::Current(D) => self.pos as i128 + D as i128,
		};
		if New < 0 {
			return Err(io::Error::new(io::ErrorKind::InvalidInput, "negatif konum"));
		}
		self.pos = New as u64;
		Ok(self.pos)

	}
}

fn part_name(path: &Path, I: usize, Writing: bool) -> PathBuf {

	let mut S = path.as_os_str().to_os_string();
	S.push(format!(".{:03}", I + 1));
	if Writing {
		S.push(".part");
	}
	PathBuf::from(S)

}

pub(crate) fn remove_leftover_parts(path: &Path) {
	for I in 0.. {
		if fs::remove_file(part_name(path, I, true)).is_err() {
			break;
		}
	}
}

fn cannot_save(path: &Path) -> String {
	crate::tr::tr("Arşiv kaydedilemedi: {path}").replace("{path}", &path.display().to_string())
}

fn at_path(E: io::Error, path: &Path) -> io::Error {
	io::Error::new(E.kind(), format!("{}: {E}", cannot_save(path)))
}

#[cfg(unix)]
fn file_id(F: &File) -> io::Result<(u64, u64)> {

	use std::os::unix::fs::MetadataExt;
	let M = F.metadata()?;
	Ok((M.dev(), M.ino()))

}

#[cfg(windows)]
fn file_id(F: &File) -> io::Result<(u64, u64)> {

	use std::os::windows::io::AsRawHandle;
	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
	let mut Info = BY_HANDLE_FILE_INFORMATION::default();
	unsafe { GetFileInformationByHandle(HANDLE(F.as_raw_handle()), &mut Info) }?;
	Ok((u64::from(Info.dwVolumeSerialNumber), u64::from(Info.nFileIndexHigh) << 32 | u64::from(Info.nFileIndexLow)))

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::atomic::{AtomicUsize, Ordering};

	fn tmp(Tag: &str) -> PathBuf {

		static N: AtomicUsize = AtomicUsize::new(0);
		let D = std::env::temp_dir().join(format!("fw-volume-{Tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		D

	}

	fn names_in(Dir: &Path) -> Vec<String> {

		let mut V: Vec<String> = fs::read_dir(Dir).unwrap().flatten().map(|E| E.file_name().to_string_lossy().into_owned()).collect();
		V.sort();
		V

	}

	#[test]
	fn the_parts_hold_what_one_file_would() {

		let Dir = tmp("parts");
		let path = Dir.join("a.zip");
		let mut W = VolumeWriter::with_open_max(&path, 10, 2).unwrap();
		W.seek(SeekFrom::Start(4)).unwrap();
		let Body: Vec<u8> = (1..=33u8).collect();
		for Chunk in Body.chunks(7) {
			W.write_all(Chunk).unwrap();
		}
		let mut Want = vec![0u8; 4];
		Want.extend_from_slice(&Body);
		W.seek(SeekFrom::Start(8)).unwrap();
		W.write_all(b"HEADER").unwrap();
		Want[8..14].copy_from_slice(b"HEADER");
		W.seek(SeekFrom::Start(0)).unwrap();
		W.write_all(b"7z").unwrap();
		Want[..2].copy_from_slice(b"7z");
		assert_eq!(W.seek(SeekFrom::End(0)).unwrap(), 37);
		W.write_all(b"!").unwrap();
		Want.push(b'!');
		assert_eq!(W.len(), 38);
		assert_eq!(names_in(&Dir), ["a.zip.001.part", "a.zip.002.part", "a.zip.003.part", "a.zip.004.part"]);
		let First = W.finish().unwrap();
		assert_eq!(First, Dir.join("a.zip.001"));
		assert_eq!(names_in(&Dir), ["a.zip.001", "a.zip.002", "a.zip.003", "a.zip.004"]);
		assert_eq!(fs::metadata(Dir.join("a.zip.004")).unwrap().len(), 8);
		let mut Got = Vec::new();
		VolumeReader::open(&volume_set(&First)).unwrap().read_to_end(&mut Got).unwrap();
		assert_eq!(Got, Want);
		let _ = fs::remove_dir_all(&Dir);

	}

	#[test]
	fn one_part_is_the_archive() {

		let Dir = tmp("one");
		let path = Dir.join("a.7z");
		let mut W = VolumeWriter::new(&path, 100).unwrap();
		W.write_all(&[7; 100]).unwrap();
		assert_eq!(W.finish().unwrap(), path);
		assert_eq!(names_in(&Dir), ["a.7z"]);
		assert_eq!(fs::read(&path).unwrap(), [7; 100]);
		let _ = fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_part_replaced_by_someone_else_is_left_alone() {

		let Dir = tmp("swap");
		let path = Dir.join("a.zip");
		let mut W = VolumeWriter::with_open_max(&path, 10, 1).unwrap();
		W.write_all(&[1; 25]).unwrap();
		let First = Dir.join("a.zip.001.part");
		fs::write(Dir.join("other"), b"not the archive's").unwrap();
		fs::rename(Dir.join("other"), &First).unwrap();
		W.seek(SeekFrom::Start(0)).unwrap();
		let E = W.write_all(b"PK").unwrap_err();
		assert!(E.to_string().contains("a.zip.001.part"), "{E}");
		assert_eq!(fs::read(&First).unwrap(), b"not the archive's");
		W.discard();
		assert!(names_in(&Dir).is_empty());
		let _ = fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_taken_name_is_not_written_over() {

		let Dir = tmp("taken");
		let path = Dir.join("a.zip");
		let mut W = VolumeWriter::new(&path, 4).unwrap();
		W.write_all(b"0123456789").unwrap();
		fs::write(Dir.join("a.zip.002"), b"older set").unwrap();
		assert!(W.finish().is_err());
		assert_eq!(names_in(&Dir), ["a.zip.002"]);
		assert_eq!(fs::read(Dir.join("a.zip.002")).unwrap(), b"older set");
		let _ = fs::remove_dir_all(&Dir);

	}

	#[test]
	fn discarded_and_leftover_parts_are_removed() {

		let Dir = tmp("left");
		let path = Dir.join("a.tar");
		let mut W = VolumeWriter::new(&path, 4).unwrap();
		W.write_all(b"0123456789").unwrap();
		assert_eq!(names_in(&Dir).len(), 3);
		W.discard();
		assert!(names_in(&Dir).is_empty());
		for n in ["a.tar.001.part", "a.tar.002.part", "a.tar.001", "a.tar.004.part", "b.tar.001.part"] {
			fs::write(Dir.join(n), b"x").unwrap();
		}
		remove_leftover_parts(&path);
		assert_eq!(names_in(&Dir), ["a.tar.001", "a.tar.004.part", "b.tar.001.part"]);
		let _ = fs::remove_dir_all(&Dir);

	}
}
