use crate::{Error, Result};

pub const PICTURE_START: u8 = 0x00;
pub const SEQUENCE_HEADER: u8 = 0xB3;
pub const EXTENSION: u8 = 0xB5;
pub const GROUP_START: u8 = 0xB8;

pub const FRAME_RATES: [(u32, u32); 9] = [(0, 1), (24000, 1001), (24, 1), (25, 1), (30000, 1001), (30, 1), (50, 1), (60000, 1001), (60, 1)];

pub const ZIGZAG: [u8; 64] = [
	0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39,
	46, 53, 60, 61, 54, 47, 55, 62, 63,
];

const DEFAULT_INTRA_RASTER: [u8; 64] = [
	8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38, 22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58, 26, 27, 29, 34, 38, 46,
	56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];

pub fn default_intra() -> [u8; 64] {

	let mut M = [0u8; 64];
	for (K, V) in M.iter_mut().enumerate() {
		*V = DEFAULT_INTRA_RASTER[ZIGZAG[K] as usize];
	}
	M

}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Matrices(pub [[u8; 64]; 4]);

impl Default for Matrices {
	fn default() -> Self {

		let I = default_intra();
		Self([I, [16; 64], I, [16; 64]])

	}
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sequence {
	pub width: u32,
	pub height: u32,
	pub aspect_code: u8,
	pub frame_rate_code: u8,
	pub bit_rate: u32,
	pub mpeg2: bool,
	pub profile_level: u8,
	pub progressive: bool,
	pub chroma_format: u8,
	pub low_delay: bool,
	pub matrices: Matrices,
}

impl Sequence {
	pub fn frame_rate(&self) -> f64 {

		let (N, D) = FRAME_RATES.get(self.frame_rate_code as usize).copied().unwrap_or((0, 1));
		N as f64 / D as f64

	}

	pub fn mb_height(&self) -> u32 {
		if self.progressive { self.height.div_ceil(16) } else { self.height.div_ceil(32) * 2 }
	}

	pub fn mb_width(&self) -> u32 {
		self.width.div_ceil(16)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PicType {
	I,
	P,
	B,
}

#[derive(Clone, Debug)]
pub struct Picture {
	pub temporal_reference: u16,
	pub coding_type: PicType,
	pub f_code: [[u8; 2]; 2],
	pub intra_dc_precision: u8,
	pub structure: u8,
	pub top_field_first: bool,
	pub frame_pred_frame_dct: bool,
	pub concealment_motion_vectors: bool,
	pub q_scale_type: bool,
	pub intra_vlc_format: bool,
	pub alternate_scan: bool,
	pub repeat_first_field: bool,
	pub chroma_420_type: bool,
	pub progressive_frame: bool,
}

struct Bits<'a> {
	d: &'a [u8],
	pos: usize,
}

impl<'a> Bits<'a> {
	fn new(D: &'a [u8]) -> Self {
		Self { d: D, pos: 0 }
	}
	fn left(&self) -> usize {
		(self.d.len() * 8).saturating_sub(self.pos)
	}
	fn get(&mut self, N: usize) -> Result<u32> {

		if self.left() < N {
			return Err(Error::Invalid("MPEG video header cut short"));
		}
		let mut V = 0u32;
		for _ in 0..N {
			V = V << 1 | ((self.d[self.pos >> 3] >> (7 - (self.pos & 7))) & 1) as u32;
			self.pos += 1;
		}
		Ok(V)

	}
	fn flag(&mut self) -> Result<bool> {
		Ok(self.get(1)? == 1)
	}
}

pub fn start_codes(D: &[u8]) -> impl Iterator<Item = (usize, u8)> + '_ {

	let mut I = 0;
	std::iter::from_fn(move || {
		while I + 3 < D.len() {
			if D[I + 2] > 1 {
				I += 3;
			} else if D[I] == 0 && D[I + 1] == 0 && D[I + 2] == 1 {
				let R = (I, D[I + 3]);
				I += 3;
				return Some(R);
			} else {
				I += 1;
			}
		}
		None
	})

}

pub fn parse_sequence(D: &[u8], Ext: Option<&[u8]>) -> Result<Sequence> {

	let mut B = Bits::new(D.get(1..).ok_or(Error::Invalid("MPEG sequence header cut short"))?);
	let mut Width = B.get(12)?;
	let mut Height = B.get(12)?;
	let AspectCode = B.get(4)? as u8;
	let FrameRateCode = B.get(4)? as u8;
	let mut BitRate = B.get(18)?;
	B.get(1)?;
	B.get(10)?;
	B.get(1)?;
	let mut matrices = Matrices::default();
	if B.flag()? {
		for V in matrices.0[0].iter_mut() {
			*V = B.get(8)? as u8;
		}
	}
	if B.flag()? {
		for V in matrices.0[1].iter_mut() {
			*V = B.get(8)? as u8;
		}
	}
	matrices.0[2] = matrices.0[0];
	matrices.0[3] = matrices.0[1];
	let mut S = Sequence { width: Width, height: Height, aspect_code: AspectCode, frame_rate_code: FrameRateCode, bit_rate: 0, mpeg2: false, profile_level: 0, progressive: true, chroma_format: 1, low_delay: false, matrices };
	if let Some(E) = Ext {
		let mut B = Bits::new(E);
		if B.get(4)? == 1 {
			S.mpeg2 = true;
			S.profile_level = B.get(8)? as u8;
			S.progressive = B.flag()?;
			S.chroma_format = B.get(2)? as u8;
			Width |= B.get(2)? << 12;
			Height |= B.get(2)? << 12;
			BitRate |= B.get(12)? << 18;
			B.get(1)?;
			B.get(8)?;
			S.low_delay = B.flag()?;
			S.width = Width;
			S.height = Height;
		}
	}
	S.bit_rate = BitRate;
	if S.width == 0 || S.height == 0 {
		return Err(Error::Invalid("MPEG video of size zero"));
	}
	Ok(S)

}

pub fn parse_quant_ext(D: &[u8], M: &mut Matrices) -> Result<()> {

	let mut B = Bits::new(D);
	if B.get(4)? != 3 {
		return Ok(());
	}
	let mut New = M.clone();
	for K in 0..4 {
		if B.flag()? {
			for V in New.0[K].iter_mut() {
				*V = B.get(8)? as u8;
			}
		}
	}
	*M = New;
	Ok(())

}

pub fn parse_picture(D: &[u8]) -> Result<Picture> {

	let mut B = Bits::new(D);
	let TemporalReference = B.get(10)? as u16;
	let CodingType = match B.get(3)? {
		1 => PicType::I,
		2 => PicType::P,
		3 => PicType::B,
		_ => return Err(Error::Unsupported("MPEG picture coding type other than I, P and B (D pictures)")),
	};
	B.get(16)?;
	let mut FCode = [[15u8; 2]; 2];
	if CodingType != PicType::I {
		B.get(1)?;
		let F = B.get(3)? as u8;
		FCode[0] = [F, F];
		if CodingType == PicType::B {
			B.get(1)?;
			let F = B.get(3)? as u8;
			FCode[1] = [F, F];
		}
	}
	Ok(Picture {
		temporal_reference: TemporalReference,
		coding_type: CodingType,
		f_code: FCode,
		intra_dc_precision: 0,
		structure: 3,
		top_field_first: false,
		frame_pred_frame_dct: true,
		concealment_motion_vectors: false,
		q_scale_type: false,
		intra_vlc_format: false,
		alternate_scan: false,
		repeat_first_field: false,
		chroma_420_type: true,
		progressive_frame: true,
	})

}

pub fn apply_coding_ext(P: &mut Picture, D: &[u8]) -> Result<()> {

	let mut B = Bits::new(D);
	if B.get(4)? != 8 {
		return Ok(());
	}
	for S in 0..2 {
		for T in 0..2 {
			P.f_code[S][T] = B.get(4)? as u8;
		}
	}
	P.intra_dc_precision = B.get(2)? as u8;
	P.structure = B.get(2)? as u8;
	P.top_field_first = B.flag()?;
	P.frame_pred_frame_dct = B.flag()?;
	P.concealment_motion_vectors = B.flag()?;
	P.q_scale_type = B.flag()?;
	P.intra_vlc_format = B.flag()?;
	P.alternate_scan = B.flag()?;
	P.repeat_first_field = B.flag()?;
	P.chroma_420_type = B.flag()?;
	P.progressive_frame = B.flag()?;
	Ok(())

}

pub fn gop_closed(D: &[u8]) -> bool {
	D.len() >= 4 && D[3] & 0x40 != 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SliceInfo {
	pub start: usize,
	pub end: usize,
	pub row: u32,
	pub quant_code: u8,
	pub mb_bit_offset: u32,
}

pub fn slices(D: &[u8], Tall: bool) -> Vec<SliceInfo> {

	let Codes: Vec<(usize, u8)> = start_codes(D).collect();
	let mut Out: Vec<SliceInfo> = Vec::new();
	for (N, &(Pos, Code)) in Codes.iter().enumerate() {
		if Code == 0 || Code >= 0xB0 {
			if let Some(Last) = Out.last_mut() {
				if Last.end == usize::MAX {
					Last.end = Pos;
				}
			}
			continue;
		}
		if let Some(Last) = Out.last_mut() {
			if Last.end == usize::MAX {
				Last.end = Pos;
			}
		}
		let End = Codes.get(N + 1).map_or(D.len(), |C| C.0);
		let Body = &D[Pos + 4..End.min(D.len())];
		let mut B = Bits::new(Body);
		let mut Row = Code as u32 - 1;
		if Tall {
			let Ok(Ext) = B.get(3) else { continue };
			Row += Ext << 7;
		}
		let Ok(Q) = B.get(5) else { continue };
		loop {
			match B.get(1) {
				Ok(1) => {
					if B.get(8).is_err() {
						break;
					}
				}
				_ => break,
			}
		}
		Out.push(SliceInfo { start: Pos, end: usize::MAX, row: Row, quant_code: Q as u8, mb_bit_offset: 32 + B.pos as u32 });
	}
	for S in &mut Out {
		if S.end == usize::MAX {
			S.end = D.len();
		}
	}
	Out

}

#[derive(Clone, Debug)]
pub struct Unit {
	pub start: u64,
	pub temporal_reference: u16,
	pub coding_type: PicType,
	pub has_header: bool,
	pub pts: Option<i64>,
	pub dts: Option<i64>,
}

#[derive(Default)]
pub struct Splitter {
	tail: Vec<u8>,
	tail_pos: u64,
	pending: Option<u64>,
	pub units: Vec<Unit>,
	marks: Vec<(u64, u64, Option<i64>, Option<i64>, bool)>,
	end: u64,
}

impl Splitter {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn push(&mut self, Pos: u64, Data: &[u8], Pts: Option<i64>, Dts: Option<i64>) {

		if Pts.is_some() {
			self.marks.push((Pos, Pos + Data.len() as u64, Pts, Dts, false));
		}
		let mut Buf = std::mem::take(&mut self.tail);
		let Base = if Buf.is_empty() { Pos } else { self.tail_pos };
		Buf.extend_from_slice(Data);
		self.end = Pos + Data.len() as u64;
		let Limit = Buf.len().saturating_sub(5usize);
		let KeepFrom = self.scan(&Buf, Base, Limit);
		self.tail = Buf[KeepFrom..].to_vec();
		self.tail_pos = Base + KeepFrom as u64;

	}

	fn scan(&mut self, Buf: &[u8], Base: u64, Limit: usize) -> usize {

		for (P, Code) in start_codes(Buf) {
			if P >= Limit {
				break;
			}
			let Abs = Base + P as u64;
			match Code {
				PICTURE_START => {
					let Tr = Buf.get(P + 4..P + 6).map_or(0, |B| (B[0] as u16) << 2 | (B[1] >> 6) as u16);
					let Ty = Buf.get(P + 5).map_or(0, |B| (B >> 3) & 7);
					let CodingType = match Ty {
						1 => PicType::I,
						3 => PicType::B,
						_ => PicType::P,
					};
					let Start = self.pending.take();
					let (Pts, Dts) = self.take_mark(Abs);
					self.units.push(Unit { start: Start.unwrap_or(Abs), temporal_reference: Tr, coding_type: CodingType, has_header: Start.is_some(), pts: Pts, dts: Dts });
				}
				SEQUENCE_HEADER | GROUP_START => {
					if self.pending.is_none() {
						self.pending = Some(Abs);
					}
				}
				_ => {}
			}
		}
		Limit

	}

	fn take_mark(&mut self, Abs: u64) -> (Option<i64>, Option<i64>) {

		if let Some(M) = self.marks.iter_mut().rev().find(|M| M.0 <= Abs && Abs < M.1) {
			if !M.4 {
				M.4 = true;
				return (M.2, M.3);
			}
		}
		(None, None)

	}

	pub fn finish(&mut self) -> Vec<(Unit, u64)> {

		let Buf = std::mem::take(&mut self.tail);
		let Base = self.tail_pos;
		let N = Buf.len();
		self.scan(&Buf, Base, N);
		let mut Out = Vec::new();
		for (K, U) in self.units.iter().enumerate() {
			let End = self.units.get(K + 1).map_or(self.end, |N| N.start);
			Out.push((U.clone(), End - U.start));
		}
		Out

	}
}

pub fn sample_times(Units: &[(Unit, u64)], RateCode: u8) -> Vec<(i64, i64)> {

	let Dur = FRAME_RATES.get(RateCode as usize).filter(|R| R.0 > 0).map_or(3600, |R| (90000 * R.1 / R.0 as u32) as i64);
	let mut Out = Vec::with_capacity(Units.len());
	let mut Base: Option<i64> = None;
	let mut GroupLen = 0i64;
	let mut PrevDts: Option<i64> = None;
	for (U, _) in Units {
		if U.has_header {
			Base = Base.map(|B| B + GroupLen * Dur);
			GroupLen = 0;
		}
		GroupLen += 1;
		let Tr = U.temporal_reference as i64 * Dur;
		if let Some(P) = U.pts {
			Base = Some(P - Tr);
		}
		let Pts = U.pts.unwrap_or_else(|| Base.unwrap_or(0) + Tr);
		Base.get_or_insert(Pts - Tr);
		let Dts = U.dts.unwrap_or_else(|| PrevDts.map_or(Pts - Dur, |D| D + Dur)).min(Pts);
		PrevDts = Some(Dts);
		Out.push((Pts, Dts));
	}
	Out

}

pub fn is_elementary(Head: &[u8]) -> bool {
	Head.len() >= 4 && Head[..4] == [0, 0, 1, SEQUENCE_HEADER]
}

pub fn read_elementary<R: std::io::Read + std::io::Seek>(R: &mut R) -> Result<crate::mp4::Movie> {

	use crate::mp4::{Codec, Kind, Sample, Storage, Track};
	R.seek(std::io::SeekFrom::Start(0))?;
	let mut Sp = Splitter::new();
	let mut Buf = vec![0u8; 1 << 20];
	let mut Pos = 0u64;
	let mut First = Vec::new();
	loop {
		let N = R.read(&mut Buf)?;
		if N == 0 {
			break;
		}
		if First.len() < 4096 {
			First.extend_from_slice(&Buf[..N.min(4096)]);
		}
		Sp.push(Pos, &Buf[..N], None, None);
		Pos += N as u64;
	}
	let Units = Sp.finish();
	if Units.is_empty() {
		return Err(Error::Invalid("MPEG video stream without pictures"));
	}
	let Codes: Vec<(usize, u8)> = start_codes(&First).collect();
	let Seq = Codes.iter().position(|C| C.1 == SEQUENCE_HEADER).and_then(|N| {
		let P = Codes[N].0;
		let End = Codes.get(N + 1).map_or(First.len(), |X| X.0);
		let Ext = Codes.get(N + 1).filter(|X| X.1 == EXTENSION).map(|X| &First[X.0 + 4..Codes.get(N + 2).map_or(First.len(), |Y| Y.0)]);
		parse_sequence(&First[P + 3..End], Ext).ok()
	});
	let Seq = Seq.ok_or(Error::Invalid("no MPEG sequence header"))?;
	let Times = sample_times(&Units, Seq.frame_rate_code);
	let Samples: Vec<Sample> = Units.iter().zip(Times).map(|((U, Size), (Pts, Dts))| Sample { offset: U.start, size: *Size as u32, dts: Dts, pts: Pts, key: U.coding_type == PicType::I }).collect();
	let track = Track {
		meta: Default::default(),
		id: 1,
		kind: Kind::Video,
		fourcc: if Seq.mpeg2 { *b"mpg2" } else { *b"mpg1" },
		codec: Codec::Other,
		timescale: 90000,
		width: Seq.width,
		height: Seq.height,
		rotation: 0,
		channels: 0,
		sample_rate: 0,
		samples: Samples,
		colour: None,
		default: true,
		codec_delay_ns: 0,
		discard_padding_ns: 0,
		par: None,
		storage: Storage::Plain,
	};
	Ok(crate::ts::finish_movie(vec![track]))

}

pub fn split_units(D: &[u8]) -> Vec<(usize, usize)> {

	let mut S = Splitter::new();
	S.push(0, D, None, None);
	let V = S.finish();
	V.iter().map(|(U, N)| (U.start as usize, (U.start + N) as usize)).collect()

}

#[cfg(test)]
mod tests {
	use super::*;

	fn sc(Code: u8, Body: &[u8]) -> Vec<u8> {

		let mut V = vec![0, 0, 1, Code];
		V.extend_from_slice(Body);
		V

	}

	#[test]
	fn default_matrix_is_in_scan_order() {

		let M = default_intra();
		assert_eq!(&M[..8], &[8, 16, 16, 19, 16, 19, 22, 22]);
		assert_eq!(M[63], 83);

	}

	#[test]
	fn sequence_header_with_extension() {

		let mut D = vec![0xB3, 0x2D, 0x02, 0x40, 0x23, 0xFF, 0xFF, 0xE0, 0x00, 0x00];
		D.truncate(10);
		let Ext = [0x14, 0x82, 0x00, 0x01, 0x00, 0x00];
		let S = parse_sequence(&D, Some(&Ext)).unwrap();
		assert_eq!((S.width, S.height), (720, 576));
		assert_eq!(S.frame_rate(), 25.0);
		assert!(S.mpeg2 && !S.progressive);
		assert_eq!(S.chroma_format, 1);
		assert_eq!(S.profile_level, 0x48);
		assert_eq!(S.mb_height(), 36);
		assert_eq!(S.matrices, Matrices::default());

	}

	#[test]
	fn picture_header_and_extension() {

		let mut W = Writer::default();
		W.put(5, 10);
		W.put(3, 3);
		W.put(0xFFFF, 16);
		W.put(0, 1);
		W.put(3, 3);
		W.put(0, 1);
		W.put(2, 3);
		let P = parse_picture(&W.bytes()).unwrap();
		assert_eq!(P.temporal_reference, 5);
		assert_eq!(P.coding_type, PicType::B);
		assert_eq!(P.f_code, [[3, 3], [2, 2]]);
		let mut W = Writer::default();
		W.put(8, 4);
		for F in [3, 2, 15, 15] {
			W.put(F, 4);
		}
		W.put(2, 2);
		W.put(3, 2);
		W.put(1, 1);
		W.put(0, 1);
		W.put(0, 1);
		W.put(1, 1);
		W.put(1, 1);
		W.put(1, 1);
		W.put(0, 1);
		W.put(1, 1);
		W.put(0, 1);
		let mut P = P;
		apply_coding_ext(&mut P, &W.bytes()).unwrap();
		assert_eq!(P.f_code, [[3, 2], [15, 15]]);
		assert_eq!(P.intra_dc_precision, 2);
		assert!(P.top_field_first && P.q_scale_type && P.intra_vlc_format && P.alternate_scan);
		assert!(!P.frame_pred_frame_dct && !P.progressive_frame);

	}

	#[derive(Default)]
	struct Writer {
		v: Vec<u8>,
		n: usize,
	}

	impl Writer {
		fn put(&mut self, Val: u32, Bits: usize) {
			for I in (0..Bits).rev() {
				if self.n % 8 == 0 {
					self.v.push(0);
				}
				let Bit = ((Val >> I) & 1) as u8;
				*self.v.last_mut().unwrap() |= Bit << (7 - self.n % 8);
				self.n += 1;
			}
		}
		fn bytes(&self) -> Vec<u8> {
			self.v.clone()
		}
	}

	#[test]
	fn slice_headers() {

		let mut W = Writer::default();
		W.put(9, 5);
		W.put(0, 1);
		W.put(0xFF, 8);
		let mut D = sc(PICTURE_START, &[0, 0, 0, 0]);
		D.extend(sc(3, &W.bytes()));
		D.extend(sc(4, &W.bytes()));
		let S = slices(&D, false);
		assert_eq!(S.len(), 2);
		assert_eq!((S[0].row, S[0].quant_code, S[0].mb_bit_offset), (2, 9, 32 + 6));
		assert_eq!(S[0].end, S[1].start);
		assert_eq!(S[1].row, 3);

	}

	#[test]
	fn splitter_cuts_before_headers_and_across_pieces() {

		let mut Es = Vec::new();
		Es.extend(sc(SEQUENCE_HEADER, &[0; 8]));
		Es.extend(sc(GROUP_START, &[0; 4]));
		Es.extend(sc(PICTURE_START, &[0x00, 0x08, 0xFF, 0xF8]));
		Es.extend(sc(1, &[0xAA; 20]));
		Es.extend(sc(PICTURE_START, &[0x00, 0xD0, 0xFF, 0xF8]));
		Es.extend(sc(1, &[0xBB; 30]));
		Es.extend(sc(PICTURE_START, &[0x00, 0x18, 0xFF, 0xF8]));
		Es.extend(sc(1, &[0xCC; 7]));
		for Piece in [1usize, 2, 3, 5, 7, 4096] {
			let mut S = Splitter::new();
			let mut Pos = 0usize;
			while Pos < Es.len() {
				let N = Piece.min(Es.len() - Pos);
				S.push(Pos as u64, &Es[Pos..Pos + N], if Pos == 0 { Some(90) } else { None }, None);
				Pos += N;
			}
			let U = S.finish();
			assert_eq!(U.len(), 3, "piece {Piece}");
			assert_eq!(U[0].0.start, 0);
			assert!(U[0].0.has_header && !U[1].0.has_header);
			if Piece == 4096 {
				assert_eq!(U[0].0.pts, Some(90));
			}
			assert_eq!(U[1].0.start, 12 + 8 + 8 + 24);
			assert_eq!((U[0].0.coding_type, U[1].0.coding_type, U[2].0.coding_type), (PicType::I, PicType::P, PicType::B));
			assert_eq!(U[1].0.temporal_reference, 3);
			assert_eq!(U.iter().map(|x| x.1).sum::<u64>(), Es.len() as u64);
		}

	}
}
