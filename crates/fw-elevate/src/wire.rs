use std::io::{self, Read, Write};

pub const MAGIC: [u8; 4] = *b"FWMT";
pub const WIRE_VERSION: u8 = 2;
pub const MAX_FRAME: usize = 1 << 20;
const FRAME_TARGET: usize = 256 << 10;
pub const MAX_LINKS: u64 = 64_000_000;
pub const MAX_NAME_BYTES: usize = 1020;

mod tag {
	pub const BEGIN: u8 = 1;
	pub const LINKS: u8 = 2;
	pub const END: u8 = 3;
	pub const ERROR: u8 = 4;
}

pub mod code {
	pub const NOT_NTFS: u8 = 1;
	pub const READ_FAILED: u8 = 2;
	pub const CANCELLED: u8 = 3;
	pub const TOO_BIG: u8 = 4;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WireLink<'a> {
	pub record: u32,
	pub parent: u32,
	pub dir: bool,
	pub size: u64,
	pub alloc: u64,
	pub name: &'a str,
}

#[derive(Debug)]
pub enum WireError {
	Io(io::Error),
	BadMagic,
	BadVersion(u8),
	Malformed(&'static str),
	TooBig,
	Helper(u8),
}

impl From<io::Error> for WireError {
	fn from(E: io::Error) -> Self {
		WireError::Io(E)
	}
}

impl std::fmt::Display for WireError {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			WireError::Io(E) => write!(F, "pipe: {E}"),
			WireError::BadMagic => F.write_str("not a file table stream (an old helper?)"),
			WireError::BadVersion(V) => write!(F, "stream version {V}"),
			WireError::Malformed(W) => write!(F, "malformed stream: {W}"),
			WireError::TooBig => F.write_str("too many entries"),
			WireError::Helper(C) => write!(F, "the helper gave up (code {C})"),
		}
	}
}

fn frame<W: Write>(W: &mut W, Tag: u8, Payload: &[u8]) -> io::Result<()> {

	debug_assert!(Payload.len() <= MAX_FRAME);
	let mut Head = [0u8; 5];
	Head[0] = Tag;
	Head[1..].copy_from_slice(&(Payload.len() as u32).to_le_bytes());
	W.write_all(&Head)?;
	W.write_all(Payload)

}

pub fn write_error<W: Write>(mut W: W, Code: u8) -> io::Result<()> {

	W.write_all(&MAGIC)?;
	W.write_all(&[WIRE_VERSION])?;
	frame(&mut W, tag::ERROR, &[Code])

}

pub struct Writer<W: Write> {
	w: W,
	buf: Vec<u8>,
	in_buf: u32,
	total: u64,
}

impl<W: Write> Writer<W> {
	pub fn new(W: W) -> Self {
		Writer { w: W, buf: Vec::with_capacity(FRAME_TARGET + 2048), in_buf: 0, total: 0 }
	}

	pub fn begin(&mut self, Volume: char, Records: u32) -> io::Result<()> {

		self.w.write_all(&MAGIC)?;
		self.w.write_all(&[WIRE_VERSION])?;
		let mut P = [0u8; 5];
		P[0] = Volume as u8;
		P[1..].copy_from_slice(&Records.to_le_bytes());
		frame(&mut self.w, tag::BEGIN, &P)

	}

	pub fn link(&mut self, L: &WireLink<'_>) -> io::Result<()> {

		if L.name.is_empty() || L.name.len() > MAX_NAME_BYTES {
			return Ok(());
		}
		if self.total >= MAX_LINKS {
			return Err(io::Error::other("too many entries"));
		}
		self.buf.extend_from_slice(&L.record.to_le_bytes());
		self.buf.extend_from_slice(&L.parent.to_le_bytes());
		self.buf.push(L.dir as u8);
		if !L.dir {
			self.buf.extend_from_slice(&L.size.to_le_bytes());
			self.buf.extend_from_slice(&L.alloc.to_le_bytes());
		}
		self.buf.extend_from_slice(&(L.name.len() as u16).to_le_bytes());
		self.buf.extend_from_slice(L.name.as_bytes());
		self.in_buf += 1;
		self.total += 1;
		if self.buf.len() >= FRAME_TARGET { self.flush_links() } else { Ok(()) }

	}

	fn flush_links(&mut self) -> io::Result<()> {

		if self.in_buf == 0 {
			return Ok(());
		}
		let mut P = Vec::with_capacity(4 + self.buf.len());
		P.extend_from_slice(&self.in_buf.to_le_bytes());
		P.extend_from_slice(&self.buf);
		self.buf.clear();
		self.in_buf = 0;
		frame(&mut self.w, tag::LINKS, &P)

	}

	pub fn end(mut self) -> io::Result<()> {

		self.flush_links()?;
		frame(&mut self.w, tag::END, &(self.total as u32).to_le_bytes())

	}

	pub fn abort(mut self, Code: u8) -> io::Result<()> {

		self.flush_links()?;
		frame(&mut self.w, tag::ERROR, &[Code])

	}
}

fn u32_at(B: &[u8], O: usize) -> Option<u32> {
	Some(u32::from_le_bytes(B.get(O..O + 4)?.try_into().ok()?))
}

pub fn read_stream<R: Read>(
	R: &mut R,
	mut OnLink: impl FnMut(&WireLink<'_>),
	mut Progress: impl FnMut(u64),
) -> Result<(char, u64), WireError> {

	let mut Head = [0u8; 5];
	R.read_exact(&mut Head)?;
	if Head[..4] != MAGIC {
		return Err(WireError::BadMagic);
	}
	if Head[4] != WIRE_VERSION {
		return Err(WireError::BadVersion(Head[4]));
	}
	let mut Payload = Vec::new();
	let mut Volume = None;
	let mut Seen = 0u64;
	loop {
		let mut Fh = [0u8; 5];
		R.read_exact(&mut Fh)?;
		let Len = u32::from_le_bytes([Fh[1], Fh[2], Fh[3], Fh[4]]) as usize;
		if Len > MAX_FRAME {
			return Err(WireError::Malformed("frame too long"));
		}
		Payload.clear();
		Payload.resize(Len, 0);
		R.read_exact(&mut Payload)?;
		match (Fh[0], Volume) {
			(tag::ERROR, _) => return Err(WireError::Helper(Payload.first().copied().unwrap_or(0))),
			(tag::BEGIN, None) => {
				if Payload.len() != 5 || !Payload[0].is_ascii_uppercase() {
					return Err(WireError::Malformed("begin"));
				}
				Volume = Some(Payload[0] as char);
			}
			(tag::LINKS, Some(_)) => {
				let Count = u32_at(&Payload, 0).ok_or(WireError::Malformed("links"))? as usize;
				let mut At = 4usize;
				for _ in 0..Count {
					let Record = u32_at(&Payload, At).ok_or(WireError::Malformed("link"))?;
					let Parent = u32_at(&Payload, At + 4).ok_or(WireError::Malformed("link"))?;
					let Flags = *Payload.get(At + 8).ok_or(WireError::Malformed("link"))?;
					At += 9;
					let Dir = match Flags {
						0 => false,
						1 => true,
						_ => return Err(WireError::Malformed("flags")),
					};
					let (Size, Alloc) = if Dir {
						(0, 0)
					} else {
						let B = Payload.get(At..At + 16).ok_or(WireError::Malformed("size"))?;
						At += 16;
						let Half = |O: usize| u64::from_le_bytes(B[O..O + 8].try_into().unwrap_or_default());
						(Half(0), Half(8))
					};
					let Nl = Payload.get(At..At + 2).ok_or(WireError::Malformed("name"))?;
					let Nl = u16::from_le_bytes([Nl[0], Nl[1]]) as usize;
					At += 2;
					if Nl == 0 || Nl > MAX_NAME_BYTES {
						return Err(WireError::Malformed("name length"));
					}
					let Name = Payload.get(At..At + Nl).ok_or(WireError::Malformed("name"))?;
					let Name = std::str::from_utf8(Name).map_err(|_| WireError::Malformed("name text"))?;
					At += Nl;
					Seen += 1;
					if Seen > MAX_LINKS {
						return Err(WireError::TooBig);
					}
					OnLink(&WireLink { record: Record, parent: Parent, dir: Dir, size: Size, alloc: Alloc, name: Name });
				}
				if At != Payload.len() {
					return Err(WireError::Malformed("links length"));
				}
				Progress(Seen);
			}
			(tag::END, Some(V)) => {
				if Payload.len() != 4 || u32_at(&Payload, 0) != Some(Seen as u32) || Seen > u32::MAX as u64 {
					return Err(WireError::Malformed("total"));
				}
				return Ok((V, Seen));
			}
			_ => return Err(WireError::Malformed("frame order")),
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn l(Record: u32, Parent: u32, Dir: bool, Size: u64, Name: &str) -> WireLink<'_> {
		WireLink { record: Record, parent: Parent, dir: Dir, size: Size, alloc: Size.next_multiple_of(4096), name: Name }
	}

	fn encode(Links: &[WireLink<'_>]) -> Vec<u8> {

		let mut Out = Vec::new();
		let mut W = Writer::new(&mut Out);
		W.begin('D', 77).unwrap();
		for K in Links {
			W.link(K).unwrap();
		}
		W.end().unwrap();
		Out

	}

	fn decode(B: &[u8]) -> Result<(Vec<(u32, u32, bool, u64, String)>, char, u64), WireError> {

		let mut Got = Vec::new();
		let (V, N) = read_stream(&mut &B[..], |K| {
			assert_eq!(K.alloc, if K.dir { 0 } else { K.size.next_multiple_of(4096) }, "the size on disk comes through beside the size");
			Got.push((K.record, K.parent, K.dir, K.size, K.name.to_string()))
		}, |_| {})?;
		Ok((Got, V, N))

	}

	#[test]
	fn links_survive_a_round_trip() {

		let All = [l(30, 5, true, 0, "Photos"), l(31, 30, false, 4_000_000_000_000, "big.raw"), l(32, 30, false, 0, "ünï 文件.txt")];
		let (Got, V, N) = decode(&encode(&All)).unwrap();
		assert_eq!((V, N), ('D', 3));
		assert_eq!(Got[0], (30, 5, true, 0, "Photos".to_string()));
		assert_eq!(Got[1], (31, 30, false, 4_000_000_000_000, "big.raw".to_string()));
		assert_eq!(Got[2].4, "ünï 文件.txt");

	}

	#[test]
	fn a_big_stream_comes_in_several_frames_and_reports_progress() {

		let Names: Vec<String> = (0..20_000).map(|I| format!("file-number-{I:08}.dat")).collect();
		let Links: Vec<WireLink> = Names.iter().enumerate().map(|(I, N)| l(100 + I as u32, 5, false, I as u64, N)).collect();
		let Bytes = encode(&Links);
		assert!(Bytes.len() > 2 * FRAME_TARGET);
		let mut Steps = Vec::new();
		let mut Count = 0u64;
		let (_, N) = read_stream(&mut &Bytes[..], |_| Count += 1, |P| Steps.push(P)).unwrap();
		assert_eq!((N, Count), (20_000, 20_000));
		assert!(Steps.len() >= 3 && Steps.windows(2).all(|w| w[0] < w[1]) && *Steps.last().unwrap() == 20_000);

	}

	#[test]
	fn an_empty_volume_is_a_stream() {

		let (Got, _, N) = decode(&encode(&[])).unwrap();
		assert!(Got.is_empty() && N == 0);

	}

	#[test]
	fn an_old_helpers_text_answer_is_named() {

		assert!(matches!(decode(b"refused\n"), Err(WireError::BadMagic)));
		assert!(matches!(decode(b"1 elevated\n"), Err(WireError::BadMagic)));
		assert!(matches!(decode(b""), Err(WireError::Io(_))));

	}

	#[test]
	fn a_newer_version_is_not_guessed_at() {

		let mut B = encode(&[l(30, 5, true, 0, "a")]);
		B[4] = WIRE_VERSION + 1;
		assert!(matches!(decode(&B), Err(WireError::BadVersion(v)) if v == WIRE_VERSION + 1));

	}

	#[test]
	fn the_helpers_error_comes_through_with_its_code() {

		let mut Out = Vec::new();
		write_error(&mut Out, code::NOT_NTFS).unwrap();
		assert!(matches!(decode(&Out), Err(WireError::Helper(c)) if c == code::NOT_NTFS));
		let mut Out = Vec::new();
		let mut W = Writer::new(&mut Out);
		W.begin('D', 1).unwrap();
		W.link(&l(30, 5, false, 1, "x")).unwrap();
		W.abort(code::CANCELLED).unwrap();
		assert!(matches!(decode(&Out), Err(WireError::Helper(c)) if c == code::CANCELLED));

	}

	#[test]
	fn a_cut_stream_is_an_error_at_every_length() {

		let B = encode(&[l(30, 5, true, 0, "dir"), l(31, 30, false, 9, "file")]);
		for Cut in 0..B.len() {
			assert!(decode(&B[..Cut]).is_err(), "cut at {Cut}");
		}
		assert!(decode(&B).is_ok());

	}

	#[test]
	fn a_total_that_does_not_match_is_refused() {

		let mut B = encode(&[l(30, 5, false, 1, "a"), l(31, 5, false, 1, "b")]);
		let N = B.len();
		B[N - 4] = 3;
		assert!(matches!(decode(&B), Err(WireError::Malformed("total"))));

	}

	#[test]
	fn a_frame_over_the_cap_is_refused_before_it_is_read() {

		let mut B = Vec::new();
		B.extend_from_slice(&MAGIC);
		B.push(WIRE_VERSION);
		B.push(tag::BEGIN);
		B.extend_from_slice(&((MAX_FRAME + 1) as u32).to_le_bytes());
		assert!(matches!(decode(&B), Err(WireError::Malformed("frame too long"))));

	}

	#[test]
	fn frames_out_of_order_are_refused() {

		let mut B = Vec::new();
		B.extend_from_slice(&MAGIC);
		B.push(WIRE_VERSION);
		frame(&mut B, tag::LINKS, &0u32.to_le_bytes()).unwrap();
		assert!(matches!(decode(&B), Err(WireError::Malformed("frame order"))));
		let mut B = Vec::new();
		B.extend_from_slice(&MAGIC);
		B.push(WIRE_VERSION);
		frame(&mut B, tag::BEGIN, &[b'C', 0, 0, 0, 0]).unwrap();
		frame(&mut B, tag::BEGIN, &[b'C', 0, 0, 0, 0]).unwrap();
		assert!(matches!(decode(&B), Err(WireError::Malformed("frame order"))));

	}

	#[test]
	fn bad_links_are_refused() {

		let Begin = |B: &mut Vec<u8>| {
			B.extend_from_slice(&MAGIC);
			B.push(WIRE_VERSION);
			frame(B, tag::BEGIN, &[b'C', 0, 0, 0, 0]).unwrap();
		};
		let One = |Flags: u8, Name: &[u8], NameLen: u16| {
			let mut P = 1u32.to_le_bytes().to_vec();
			P.extend_from_slice(&30u32.to_le_bytes());
			P.extend_from_slice(&5u32.to_le_bytes());
			P.push(Flags);
			if Flags == 0 {
				P.extend_from_slice(&[0u8; 16]);
			}
			P.extend_from_slice(&NameLen.to_le_bytes());
			P.extend_from_slice(Name);
			P
		};
		for (What, P) in [
			("flags", One(7, b"a", 1)),
			("name length", One(0, b"", 0)),
			("name length", One(0, &[b'a'; 1021], 1021)),
			("name", One(0, b"abc", 9)),
			("name text", One(0, &[0xFF, 0xFE], 2)),
			("links length", {
				let mut P = One(0, b"a", 1);
				P.push(0);
				P
			}),
		] {
			let mut B = Vec::new();
			Begin(&mut B);
			frame(&mut B, tag::LINKS, &P).unwrap();
			let E = decode(&B).unwrap_err();
			assert!(matches!(E, WireError::Malformed(w) if w == What), "{What}: {E}");
		}

	}

	#[test]
	fn the_writer_leaves_out_names_that_cannot_be_real() {

		let Long = "x".repeat(MAX_NAME_BYTES + 1);
		let (Got, _, N) = decode(&encode(&[l(30, 5, false, 1, ""), l(31, 5, false, 1, &Long), l(32, 5, false, 1, "ok")])).unwrap();
		assert_eq!((Got.len(), N), (1, 1));

	}

	#[test]
	fn random_bytes_never_panic_or_allocate_wildly() {

		let mut X = 0x2545_F491_4F6C_DD1Du64;
		for Round in 0..2000 {
			let mut B = if Round % 2 == 0 { MAGIC.to_vec() } else { Vec::new() };
			if Round % 2 == 0 {
				B.push(WIRE_VERSION);
			}
			for _ in 0..(Round % 90) {
				X ^= X << 13;
				X ^= X >> 7;
				X ^= X << 17;
				B.push(X as u8);
			}
			let _ = decode(&B);
		}

	}
}
