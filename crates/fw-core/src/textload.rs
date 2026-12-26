use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use parking_lot::{Mutex, RwLock};

const SNIFF: usize = 64 * 1024;
const CHUNK: usize = 4 << 20;

static LOCALE_TLD: RwLock<Option<&'static [u8]>> = RwLock::new(Some(b"tr"));

pub fn set_locale_hint(Tld: Option<&'static [u8]>) {
	*LOCALE_TLD.write() = Tld;
}

fn utf8_valid_prefix(B: &[u8]) -> bool {
	match std::str::from_utf8(B) {
		Ok(_) => true,
		Err(E) => E.error_len().is_none() && B.len() - E.valid_up_to() < 4,
	}
}

pub fn detect(Head: &[u8]) -> (&'static Encoding, usize) {

	if let Some((Enc, Bom)) = Encoding::for_bom(Head) {
		return (Enc, Bom);
	}
	if Head.len() >= 4 {
		let Pairs = Head.len() / 2;
		let Odd0 = Head.chunks_exact(2).filter(|P| P[1] == 0 && P[0] != 0).count();
		let Even0 = Head.chunks_exact(2).filter(|P| P[0] == 0 && P[1] != 0).count();
		if Odd0 * 10 > Pairs * 4 && Even0 * 10 < Pairs {
			return (UTF_16LE, 0);
		}
		if Even0 * 10 > Pairs * 4 && Odd0 * 10 < Pairs {
			return (UTF_16BE, 0);
		}
	}
	if utf8_valid_prefix(Head) {
		return (UTF_8, 0);
	}
	let mut D = chardetng::EncodingDetector::new();
	D.feed(Head, true);
	(D.guess(*LOCALE_TLD.read(), true), 0)

}

pub fn detect_and_decode(Bytes: &[u8]) -> (String, &'static str) {

	let (Enc, Bom) = detect(&Bytes[..Bytes.len().min(SNIFF)]);
	let (S, _) = Enc.decode_without_bom_handling(&Bytes[Bom..]);
	(S.into_owned(), Enc.name())

}

pub struct TextFile {
	path: PathBuf,
	file: File,
	cache: Mutex<std::collections::HashMap<usize, String>>,
	enc: &'static Encoding,
	start: u64,
	len: u64,
	starts: RwLock<Vec<u64>>,
	scanned: AtomicU64,
	done: AtomicBool,
}

impl TextFile {
	pub fn open(path: &Path) -> std::io::Result<TextFile> {

		let mut file = File::open(path)?;
		let Len = file.metadata()?.len();
		let mut Head = vec![0u8; SNIFF.min(Len as usize)];
		file.read_exact(&mut Head)?;
		let (Enc, Bom) = detect(&Head);
		Ok(TextFile {
			path: path.to_path_buf(),
			file,
			cache: Mutex::new(std::collections::HashMap::new()),
			enc: Enc,
			start: Bom as u64,
			len: Len,
			starts: RwLock::new(vec![Bom as u64]),
			scanned: AtomicU64::new(Bom as u64),
			done: AtomicBool::new(Len <= Bom as u64),
		})

	}

	pub fn path(&self) -> &Path {
		&self.path
	}

	pub fn encoding_name(&self) -> &'static str {
		self.enc.name()
	}

	pub fn len(&self) -> u64 {
		self.len
	}

	pub fn is_empty(&self) -> bool {
		self.len <= self.start
	}

	pub fn is_indexed(&self) -> bool {
		self.done.load(Ordering::Acquire)
	}

	fn wide(&self) -> Option<bool> {
		if self.enc == UTF_16LE {
			Some(true)
		} else if self.enc == UTF_16BE {
			Some(false)
		} else {
			None
		}
	}

	pub fn index_chunk(&self) -> bool {

		if self.is_indexed() {
			return false;
		}
		let From = self.scanned.load(Ordering::Acquire);
		let mut Buf = vec![0u8; CHUNK.min((self.len - From) as usize)];
		if read_at(&self.file, &mut Buf, From).is_err() {
			self.done.store(true, Ordering::Release);
			return false;
		}
		let mut Found = Vec::new();
		match self.wide() {
			None => Found.extend(memchr::memchr_iter(b'\n', &Buf).map(|I| From + I as u64 + 1)),
			Some(Le) => {
				for I in memchr::memchr_iter(b'\n', &Buf) {
					let Pos = From + I as u64;
					let (Lo, Other) = if Le { (Pos, I + 1) } else { (Pos - 1, I.wrapping_sub(1)) };
					if (Lo - self.start) % 2 == 0 && Buf.get(Other) == Some(&0) {
						Found.push(Lo + 2);
					}
				}
			}
		}
		let Next = From + Buf.len() as u64;
		self.starts.write().extend(Found);
		self.scanned.store(Next, Ordering::Release);
		if Next >= self.len {
			self.done.store(true, Ordering::Release);
			return false;
		}
		true

	}

	pub fn index_all(&self) {
		while self.index_chunk() {}
	}

	pub fn line_count(&self) -> usize {

		let S = self.starts.read();
		let N = S.len();
		if self.is_indexed() && N > 1 && *S.last().unwrap() >= self.len { N - 1 } else { N }

	}

	pub fn line(&self, I: usize) -> Option<String> {

		if let Some(S) = self.cache.lock().get(&I) {
			return Some(S.clone());
		}
		let (A, B) = {
			let S = self.starts.read();
			let A = *S.get(I)?;
			let B = match S.get(I + 1) {
				Some(B) => *B,
				None if self.is_indexed() => self.len,
				None => return None,
			};
			(A, B)
		};
		let mut Buf = vec![0u8; (B - A).min(1 << 20) as usize];
		read_at(&self.file, &mut Buf, A).ok()?;
		let (S, _) = self.enc.decode_without_bom_handling(&Buf);
		let Line = S.trim_end_matches(['\n', '\r']).to_string();
		let mut C = self.cache.lock();
		if C.len() >= 1024 {
			C.clear();
		}
		C.insert(I, Line.clone());
		Some(Line)

	}
}

fn read_at(file: &File, mut Buf: &mut [u8], mut Pos: u64) -> std::io::Result<()> {

	while !Buf.is_empty() {
		#[cfg(windows)]
		let N = std::os::windows::fs::FileExt::seek_read(file, Buf, Pos)?;
		#[cfg(unix)]
		let N = std::os::unix::fs::FileExt::read_at(file, Buf, Pos)?;
		if N == 0 {
			return Err(std::io::ErrorKind::UnexpectedEof.into());
		}
		Buf = &mut Buf[N..];
		Pos += N as u64;
	}
	Ok(())

}

pub fn break_long_lines(Text: String, Max: usize) -> String {

	if Text.lines().all(|Line| Line.len() <= Max) {
		return Text;
	}
	let mut Out = String::with_capacity(Text.len() + Text.len() / Max);
	for (I, Line) in Text.lines().enumerate() {
		if I > 0 {
			Out.push('\n');
		}
		for (N, C) in Line.chars().enumerate() {
			if N > 0 && N % Max == 0 {
				Out.push('\n');
			}
			Out.push(C);
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	fn utf16le_bom(S: &str) -> Vec<u8> {

		let mut V = vec![0xFF, 0xFE];
		for U in S.encode_utf16() {
			V.extend_from_slice(&U.to_le_bytes());
		}
		V

	}

	#[test]
	fn utf8_bom_and_utf16() {

		assert_eq!(detect_and_decode(b"\xEF\xBB\xBFmerhaba").0, "merhaba");
		assert_eq!(detect_and_decode(&utf16le_bom("şöğ")).0, "şöğ");

	}

	#[test]
	fn windows_1254_turkish() {

		let (S, Enc) = detect_and_decode(&[0xFE, 0xFD, 0xF0, 0x20, 0x61]);
		assert_eq!(S, "şığ a");
		assert_eq!(Enc, "windows-1254");

	}

	#[test]
	fn plain_utf8() {
		assert_eq!(detect_and_decode("çay ve şeker".as_bytes()), ("çay ve şeker".to_string(), "UTF-8"));
	}

	#[test]
	fn line_index_reads_lines_by_number() {

		let path = std::env::temp_dir().join(format!("fw-textload-{}.txt", std::process::id()));
		let mut Body = String::new();
		for I in 0..10_000 {
			Body.push_str(&format!("satır {I}\r\n"));
		}
		std::fs::write(&path, Body.as_bytes()).unwrap();
		let F = TextFile::open(&path).unwrap();
		F.index_all();
		assert_eq!(F.line_count(), 10_000);
		assert_eq!(F.line(0).unwrap(), "satır 0");
		assert_eq!(F.line(9_999).unwrap(), "satır 9999");
		assert_eq!(F.encoding_name(), "UTF-8");
		let _ = std::fs::remove_file(&path);

	}

	#[test]
	fn line_index_utf16() {

		let path = std::env::temp_dir().join(format!("fw-textload16-{}.txt", std::process::id()));
		std::fs::write(&path, utf16le_bom("bir\niki\nüç")).unwrap();
		let F = TextFile::open(&path).unwrap();
		F.index_all();
		assert_eq!(F.line_count(), 3);
		assert_eq!(F.line(2).unwrap(), "üç");
		let _ = std::fs::remove_file(&path);

	}

	#[test]
	fn long_lines_are_broken_between_characters() {

		assert_eq!(break_long_lines("abcdefg\nhi".into(), 3), "abc\ndef\ng\nhi");
		assert_eq!(break_long_lines("abc\n\nde".into(), 3), "abc\n\nde");
		assert_eq!(break_long_lines("这是一个很长".into(), 3), "这是一\n个很长");

	}
}
