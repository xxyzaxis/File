use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

use crate::annexb;
use crate::mp4::{Codec, Kind, Movie, Sample, Track};
use crate::{Error, Result};

const KLV: [u8; 4] = [0x06, 0x0e, 0x2b, 0x34];

const SET_MAX: u64 = 256 << 20;
const CHUNK: usize = 1 << 16;

pub fn is_mxf(Head: &[u8]) -> bool {

	const PACK: [u8; 11] = [0x06, 0x0e, 0x2b, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0d, 0x01, 0x02];
	if Head.len() < PACK.len() {
		return false;
	}
	if Head.starts_with(&PACK) {
		return true;
	}
	if Head.len() >= 8 && matches!(&Head[4..8], b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide" | b"skip" | b"pnot") {
		return false;
	}
	Head.windows(PACK.len()).take(65535usize + 1).any(|W| W == PACK)

}

pub fn sniff<R: Read + Seek>(R: &mut R) -> Result<bool> {

	let mut Head = Vec::with_capacity(65535usize + 16);
	R.seek(SeekFrom::Start(0))?;
	R.take((65535usize + 16) as u64).read_to_end(&mut Head)?;
	R.seek(SeekFrom::Start(0))?;
	Ok(is_mxf(&Head))

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartitionKind {
	Header,
	Body,
	Footer,
}

#[derive(Debug, Clone)]
pub struct Partition {
	pub pos: u64,
	pub kind: PartitionKind,
	pub closed: bool,
	pub complete: bool,
	pub kag_size: u32,
	pub previous_partition: u64,
	pub footer_partition: u64,
	pub header_byte_count: u64,
	pub index_byte_count: u64,
	pub index_sid: u32,
	pub body_offset: u64,
	pub body_sid: u32,
	pub operational_pattern: [u8; 16],
	pub essence_containers: Vec<[u8; 16]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationalPattern {
	Generic { item: u8, package: u8 },
	Atom,
	Other,
}

impl OperationalPattern {
	pub fn from_label(Ul: &[u8; 16]) -> Self {

		if Ul[8..12] != [0x0d, 0x01, 0x02, 0x01] {
			return Self::Other;
		}
		match Ul[12] {
			0x10 => Self::Atom,
			Item @ 1..=3 if (1..=3).contains(&Ul[13]) => Self::Generic { item: Item, package: Ul[13] },
			_ => Self::Other,
		}

	}
	pub fn is_op1a(&self) -> bool {
		*self == Self::Generic { item: 1, package: 1 }
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrapping {
	Frame,
	Clip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureCodec {
	Avc,
	Hevc,
	Vc3,
	ProRes(u8),
	Mpeg2,
	Jpeg2000,
	Uncompressed,
	Other,
}

#[derive(Debug, Clone, Default)]
pub struct PictureDesc {
	pub stored_width: u32,
	pub stored_height: u32,
	pub display_width: Option<u32>,
	pub display_height: Option<u32>,
	pub aspect: Option<(i32, i32)>,
	pub frame_layout: u8,
	pub component_depth: u32,
	pub h_subsampling: u32,
	pub v_subsampling: u32,
	pub rgba: bool,
	pub coding: [u8; 16],
}

#[derive(Debug, Clone, Default)]
pub struct SoundDesc {
	pub sample_rate: (i32, i32),
	pub channels: u32,
	pub bits: u32,
	pub block_align: u32,
	pub coding: [u8; 16],
	pub aes3: bool,
}

#[derive(Debug, Clone)]
pub struct MxfTrack {
	pub track_id: u32,
	pub track_number: u32,
	pub kind: Kind,
	pub edit_rate: (i32, i32),
	pub origin: i64,
	pub duration: i64,
	pub essence_container: [u8; 16],
	pub picture: Option<PictureDesc>,
	pub sound: Option<SoundDesc>,
	pub codec: Option<PictureCodec>,
	pub wrapping: Wrapping,
	pub samples: usize,
}

#[derive(Debug, Clone)]
pub struct Mxf {
	pub run_in: u64,
	pub partitions: Vec<Partition>,
	pub pattern: OperationalPattern,
	pub essence_containers: Vec<[u8; 16]>,
	pub primer: Vec<(u16, [u8; 16])>,
	pub tracks: Vec<MxfTrack>,
	pub index_segments: usize,
	pub index_entries: (usize, usize, usize),
	pub edit_unit_byte_count: u32,
	pub file_package: Option<[u8; 32]>,
	pub material_package: Option<[u8; 32]>,
	pub related_packages: Vec<[u8; 32]>,
	pub incomplete: bool,
	pub movie: Movie,
}

struct Src<R> {
	r: R,
	len: u64,
	buf: Vec<u8>,
	start: u64,
}

impl<R: Read + Seek> Src<R> {
	fn new(mut R: R) -> Result<Self> {

		let Len = R.seek(SeekFrom::End(0))?;
		Ok(Self { r: R, len: Len, buf: Vec::new(), start: 0 })

	}

	fn get(&mut self, Pos: u64, N: usize) -> Result<&[u8]> {

		if Pos >= self.len {
			return Ok(&[]);
		}
		let End = Pos.saturating_add(N as u64).min(self.len);
		let Want = (End - Pos) as usize;
		if !(Pos >= self.start && End <= self.start + self.buf.len() as u64) {
			let Chunk = Want.max(CHUNK).min((self.len - Pos) as usize);
			self.r.seek(SeekFrom::Start(Pos))?;
			self.buf.resize(Chunk, 0);
			self.r.read_exact(&mut self.buf)?;
			self.start = Pos;
		}
		let O = (Pos - self.start) as usize;
		Ok(&self.buf[O..O + Want])

	}
}

fn u16be(B: &[u8], P: usize) -> Option<u16> {
	Some(u16::from_be_bytes(B.get(P..P + 2)?.try_into().ok()?))
}
fn u32be(B: &[u8], P: usize) -> Option<u32> {
	Some(u32::from_be_bytes(B.get(P..P + 4)?.try_into().ok()?))
}
fn u64be(B: &[u8], P: usize) -> Option<u64> {
	Some(u64::from_be_bytes(B.get(P..P + 8)?.try_into().ok()?))
}

fn ber(B: &[u8]) -> Option<(u64, usize)> {

	let F = *B.first()?;
	if F < 0x80 {
		return Some((F as u64, 1));
	}
	let N = (F & 0x7f) as usize;
	if N == 0 || N > 8 || B.len() < 1 + N {
		return None;
	}
	Some((B[1..=N].iter().fold(0u64, |A, &X| (A << 8) | X as u64), 1 + N))

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyKind {
	Partition(PartitionKind, u8),
	Primer,
	Rip,
	Index,
	Set(u8),
	Essence,
	Fill,
	Other,
}

fn classify(K: &[u8]) -> KeyKind {

	if K[..4] != KLV {
		return KeyKind::Other;
	}
	if K[4..13] == [0x02, 0x05, 0x01, 0x01, 0x0d, 0x01, 0x02, 0x01, 0x01] {
		match K[13] {
			0x02 => return KeyKind::Partition(PartitionKind::Header, K[14]),
			0x03 => return KeyKind::Partition(PartitionKind::Body, K[14]),
			0x04 => return KeyKind::Partition(PartitionKind::Footer, K[14]),
			0x05 => return KeyKind::Primer,
			0x11 => return KeyKind::Rip,
			_ => {}
		}
	}
	if K[4..8] == [0x02, 0x53, 0x01, 0x01] && K[8..13] == [0x0d, 0x01, 0x02, 0x01, 0x01] && K[13] == 0x10 {
		return KeyKind::Index;
	}
	if K[4] == 0x02 && K[5] == 0x53 && K[8..14] == [0x0d, 0x01, 0x01, 0x01, 0x01, 0x01] {
		return KeyKind::Set(K[14]);
	}
	if K[4] == 0x01 && K[5] == 0x02 && K[8..12] == [0x0d, 0x01, 0x03, 0x01] {
		return KeyKind::Essence;
	}
	if K[4] == 0x01 && K[5] == 0x01 && K[6] == 0x01 && K[8..12] == [0x03, 0x01, 0x02, 0x10] {
		return KeyKind::Fill;
	}
	KeyKind::Other

}

fn parse_partition(Pos: u64, kind: PartitionKind, Status: u8, V: &[u8]) -> Option<Partition> {

	let N = u32be(V, 80)? as usize;
	let Item = u32be(V, 84)? as usize;
	let mut EssenceContainers = Vec::new();
	if Item == 16 {
		for I in 0..N.min((V.len().saturating_sub(88)) / 16) {
			EssenceContainers.push(V[88 + I * 16..88 + I * 16 + 16].try_into().ok()?);
		}
	}
	Some(Partition {
		pos: Pos,
		kind,
		closed: Status == 2 || Status == 4,
		complete: Status == 3 || Status == 4,
		kag_size: u32be(V, 4)?,
		previous_partition: u64be(V, 16)?,
		footer_partition: u64be(V, 24)?,
		header_byte_count: u64be(V, 32)?,
		index_byte_count: u64be(V, 40)?,
		index_sid: u32be(V, 48)?,
		body_offset: u64be(V, 52)?,
		body_sid: u32be(V, 60)?,
		operational_pattern: V.get(64..80)?.try_into().ok()?,
		essence_containers: EssenceContainers,
	})

}

#[derive(Debug, Clone, Default)]
struct Set {
	kind: u8,
	props: Vec<(u16, Vec<u8>)>,
}

impl Set {
	fn get(&self, Tag: u16) -> Option<&[u8]> {
		self.props.iter().find(|P| P.0 == Tag).map(|P| P.1.as_slice())
	}
	fn u8(&self, Tag: u16) -> Option<u8> {
		self.get(Tag)?.first().copied()
	}
	fn u16(&self, Tag: u16) -> Option<u16> {
		u16be(self.get(Tag)?, 0)
	}
	fn u32(&self, Tag: u16) -> Option<u32> {
		u32be(self.get(Tag)?, 0)
	}
	fn i64(&self, Tag: u16) -> Option<i64> {
		Some(u64be(self.get(Tag)?, 0)? as i64)
	}
	fn rational(&self, Tag: u16) -> Option<(i32, i32)> {

		let B = self.get(Tag)?;
		Some((u32be(B, 0)? as i32, u32be(B, 4)? as i32))

	}
	fn ul(&self, Tag: u16) -> Option<[u8; 16]> {
		self.get(Tag)?.get(..16)?.try_into().ok()
	}
	fn uid(&self, Tag: u16) -> Option<[u8; 16]> {
		self.ul(Tag)
	}
	fn umid(&self, Tag: u16) -> Option<[u8; 32]> {
		self.get(Tag)?.get(..32)?.try_into().ok()
	}
	fn refs(&self, Tag: u16) -> Vec<[u8; 16]> {

		let Some(B) = self.get(Tag) else { return Vec::new() };
		let (Some(N), Some(Sz)) = (u32be(B, 0), u32be(B, 4)) else { return Vec::new() };
		if Sz != 16 {
			return Vec::new();
		}
		(0..N as usize).map_while(|I| B.get(8 + I * 16..8 + I * 16 + 16)?.try_into().ok()).collect()

	}
}

fn parse_set(V: &[u8], kind: u8) -> Option<([u8; 16], Set)> {

	let mut Props = Vec::new();
	let mut P = 0usize;
	let mut Uid = None;
	while P + 4 <= V.len() {
		let Tag = u16be(V, P)?;
		let Len = u16be(V, P + 2)? as usize;
		let Val = V.get(P + 4..P + 4 + Len)?;
		if Tag == 0x3c0a && Len == 16 {
			Uid = Val.try_into().ok();
		}
		Props.push((Tag, Val.to_vec()));
		P += 4 + Len;
	}
	Some((Uid?, Set { kind, props: Props }))

}

#[derive(Default)]
struct Meta {
	primer: Vec<(u16, [u8; 16])>,
	sets: HashMap<[u8; 16], Set>,
}

fn parse_primer(V: &[u8]) -> Vec<(u16, [u8; 16])> {

	let (Some(N), Some(Sz)) = (u32be(V, 0), u32be(V, 4)) else { return Vec::new() };
	if Sz != 18 {
		return Vec::new();
	}
	(0..N as usize).map_while(|I| Some((u16be(V, 8 + I * 18)?, V.get(10 + I * 18..26 + I * 18)?.try_into().ok()?))).collect()

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Def {
	Picture,
	Sound,
	Data,
	Timecode,
	Other,
}

fn data_def(Ul: &[u8; 16]) -> Def {
	match (&Ul[8..12], Ul[12]) {
		([0x01, 0x03, 0x02, 0x02], 1) => Def::Picture,
		([0x01, 0x03, 0x02, 0x02], 2) => Def::Sound,
		([0x01, 0x03, 0x02, 0x02], 3) => Def::Data,
		([0x01, 0x03, 0x02, 0x01], _) => Def::Timecode,
		_ => Def::Other,
	}
}

struct Resolved {
	tracks: Vec<MxfTrack>,
	file_package: Option<[u8; 32]>,
	material_package: Option<[u8; 32]>,
	related: Vec<[u8; 32]>,
	#[allow(dead_code)]
	containers: Vec<(u32, u32)>,
}

fn picture_desc(S: &Set) -> Option<PictureDesc> {

	let W = S.u32(0x3203)?;
	let h = S.u32(0x3202)?;
	Some(PictureDesc {
		stored_width: W,
		stored_height: h,
		display_width: S.u32(0x3209),
		display_height: S.u32(0x3208),
		aspect: S.rational(0x320e),
		frame_layout: S.u8(0x320c).unwrap_or(0),
		component_depth: S.u32(0x3301).unwrap_or(0),
		h_subsampling: S.u32(0x3302).unwrap_or(0),
		v_subsampling: S.u32(0x3308).unwrap_or(0),
		rgba: S.kind == 0x29,
		coding: S.ul(0x3201).unwrap_or([0; 16]),
	})

}

fn sound_desc(S: &Set) -> Option<SoundDesc> {

	let Channels = S.u32(0x3d07)?;
	Some(SoundDesc {
		sample_rate: S.rational(0x3d03).unwrap_or((0, 1)),
		channels: Channels,
		bits: S.u32(0x3d01).unwrap_or(0),
		block_align: S.u16(0x3d0a).map_or(0, |V| V as u32),
		coding: S.ul(0x3d06).unwrap_or([0; 16]),
		aes3: S.kind == 0x47,
	})

}

fn resolve(M: &Meta) -> Option<Resolved> {

	let Preface = M.sets.values().find(|S| S.kind == 0x2f)?;
	let Storage = M.sets.get(&Preface.uid(0x3b03)?)?;
	let Packages: Vec<&Set> = Storage.refs(0x1901).iter().filter_map(|U| M.sets.get(U)).collect();
	let mut Containers = Vec::new();
	let mut Linked: Vec<[u8; 32]> = Vec::new();
	for U in Storage.refs(0x1902) {
		if let Some(C) = M.sets.get(&U) {
			Containers.push((C.u32(0x3f06).unwrap_or(0), C.u32(0x3f07).unwrap_or(0)));
			if let Some(Id) = C.umid(0x2701) {
				Linked.push(Id);
			}
		}
	}
	let Material = Packages.iter().find(|P| P.kind == 0x36);
	let mut Cands: Vec<(&Set, Vec<&Set>)> = Vec::new();
	for P in Packages.iter().filter(|P| P.kind == 0x37) {
		let Some(D) = P.uid(0x4701).and_then(|U| M.sets.get(&U)) else { continue };
		let Descs: Vec<&Set> = if D.kind == 0x44 { D.refs(0x3f01).iter().filter_map(|U| M.sets.get(U)).collect() } else { vec![D] };
		let Descs: Vec<&Set> = Descs.into_iter().filter(|D| D.get(0x3203).is_some() || D.get(0x3d07).is_some()).collect();
		if !Descs.is_empty() {
			Cands.push((P, Descs));
		}
	}
	let Pick = Cands.iter().position(|(P, _)| P.umid(0x4401).is_some_and(|Id| Linked.contains(&Id))).or(if Cands.is_empty() { None } else { Some(0) });
	let (Pkg, Descs) = Pick.map(|I| Cands.swap_remove(I))?;
	let mut Tracks = Vec::new();
	for Tu in Pkg.refs(0x4403) {
		let Some(T) = M.sets.get(&Tu) else { continue };
		if T.kind != 0x3b {
			continue;
		}
		let Some(Seq) = T.uid(0x4803).and_then(|U| M.sets.get(&U)) else { continue };
		let Def = Seq.ul(0x0201).map_or(Def::Other, |U| data_def(&U));
		if !matches!(Def, Def::Picture | Def::Sound) {
			continue;
		}
		let TrackId = T.u32(0x4801).unwrap_or(0);
		let WantPic = Def == Def::Picture;
		let Desc = Descs
			.iter()
			.find(|D| D.u32(0x3006) == Some(TrackId) && (D.get(0x3203).is_some() == WantPic))
			.or_else(|| Descs.iter().find(|D| D.get(0x3203).is_some() == WantPic))?;
		let Picture = if WantPic { picture_desc(Desc) } else { None };
		let Sound = if WantPic { None } else { sound_desc(Desc) };
		if Picture.is_none() && Sound.is_none() {
			continue;
		}
		let Ec = Desc.ul(0x3004).unwrap_or([0; 16]);
		Tracks.push(MxfTrack {
			track_id: TrackId,
			track_number: T.u32(0x4804).unwrap_or(0),
			kind: if WantPic { Kind::Video } else { Kind::Audio },
			edit_rate: T.rational(0x4b01).filter(|R| R.0 > 0 && R.1 > 0).or_else(|| Desc.rational(0x3001)).unwrap_or((25, 1)),
			origin: T.i64(0x4b02).unwrap_or(0),
			duration: Seq.i64(0x0202).unwrap_or(0),
			essence_container: Ec,
			codec: Picture.as_ref().map(|P| classify_picture(&P.coding, &Ec)),
			picture: Picture,
			sound: Sound,
			wrapping: Wrapping::Frame,
			samples: 0,
		});
	}
	if Tracks.is_empty() {
		return None;
	}
	let mut Related = Vec::new();
	if let Some(Mp) = Material {
		for Tu in Mp.refs(0x4403) {
			let Some(Seq) = M.sets.get(&Tu).and_then(|T| T.uid(0x4803)).and_then(|U| M.sets.get(&U)) else { continue };
			for Cu in Seq.refs(0x1001) {
				if let Some(Id) = M.sets.get(&Cu).and_then(|C| C.umid(0x1101)) {
					if Id != [0; 32] && !Related.contains(&Id) {
						Related.push(Id);
					}
				}
			}
		}
	}
	Some(Resolved { tracks: Tracks, file_package: Pkg.umid(0x4401), material_package: Material.and_then(|P| P.umid(0x4401)), related: Related, containers: Containers })

}

pub fn classify_picture(Coding: &[u8; 16], Container: &[u8; 16]) -> PictureCodec {

	if Container[8..14] == [0x0d, 0x01, 0x03, 0x01, 0x02, 0x10] {
		return PictureCodec::Avc;
	}
	if Coding[8..12] == [0x04, 0x01, 0x02, 0x02] {
		match (Coding[12], Coding[13]) {
			(0x01, 0x31 | 0x32) => return PictureCodec::Avc,
			(0x01, 0x33..=0x3f) => return PictureCodec::Hevc,
			(0x01, _) => return PictureCodec::Mpeg2,
			(0x71, _) => return PictureCodec::Vc3,
			(0x03, 0x06) => return PictureCodec::ProRes(Coding[14]),
			(0x03, _) => return PictureCodec::Jpeg2000,
			_ => {}
		}
	}
	if Coding[8..11] == [0x04, 0x01, 0x02] && Coding[11] == 0x01 {
		return PictureCodec::Uncompressed;
	}
	if Container[8..13] == [0x0d, 0x01, 0x03, 0x01, 0x02] {
		match Container[13] {
			0x04 => return PictureCodec::Mpeg2,
			0x05 => return PictureCodec::Uncompressed,
			0x0c => return PictureCodec::Jpeg2000,
			0x10 => return PictureCodec::Avc,
			0x11 => return PictureCodec::Vc3,
			_ => {}
		}
	}
	PictureCodec::Other

}

#[derive(Debug, Clone, Copy)]
struct IdxEntry {
	temporal_offset: i8,
	key_frame_offset: i8,
	flags: u8,
	stream_offset: u64,
}

#[derive(Debug, Clone, Default)]
struct IndexSeg {
	sid: u32,
	rate: (i32, i32),
	start: i64,
	edit_unit_byte_count: u32,
	entries: Vec<IdxEntry>,
}

fn parse_index(V: &[u8]) -> Option<IndexSeg> {

	let mut Seg = IndexSeg::default();
	let mut Slices = 0usize;
	let mut PosTables = 0usize;
	let mut EntriesRaw: Option<&[u8]> = None;
	let mut P = 0usize;
	while P + 4 <= V.len() {
		let Tag = u16be(V, P)?;
		let Len = u16be(V, P + 2)? as usize;
		let Val = V.get(P + 4..P + 4 + Len)?;
		match Tag {
			0x3f0b => Seg.rate = (u32be(Val, 0)? as i32, u32be(Val, 4)? as i32),
			0x3f0c => Seg.start = u64be(Val, 0)? as i64,
			0x3f05 => Seg.edit_unit_byte_count = u32be(Val, 0)?,
			0x3f06 => Seg.sid = u32be(Val, 0)?,
			0x3f08 => Slices = *Val.first()? as usize,
			0x3f0e => PosTables = *Val.first()? as usize,
			0x3f0a => EntriesRaw = Some(Val),
			_ => {}
		}
		P += 4 + Len;
	}
	if let Some(B) = EntriesRaw {
		let N = u32be(B, 0)? as usize;
		let Sz = u32be(B, 4)? as usize;
		let Min = 11 + 4 * Slices + 8 * PosTables;
		if Sz < Min {
			return None;
		}
		for I in 0..N.min(B.len().saturating_sub(8) / Sz) {
			let E = &B[8 + I * Sz..];
			Seg.entries.push(IdxEntry { temporal_offset: E[0] as i8, key_frame_offset: E[1] as i8, flags: E[2], stream_offset: u64be(E, 3)? });
		}
	}
	Some(Seg)

}

#[derive(Debug, Clone, Copy)]
struct Elem {
	off: u64,
	len: u64,
}

struct Group {
	key: [u8; 4],
	elems: Vec<Elem>,
}

struct Stream<'a> {
	elems: &'a [Elem],
	starts: Vec<u64>,
	total: u64,
}

impl<'a> Stream<'a> {
	fn new(Elems: &'a [Elem]) -> Self {

		let mut Starts = Vec::with_capacity(Elems.len());
		let mut T = 0u64;
		for E in Elems {
			Starts.push(T);
			T += E.len;
		}
		Self { elems: Elems, starts: Starts, total: T }

	}
	fn at(&self, S: u64) -> Option<(u64, u64)> {

		let I = self.starts.partition_point(|&X| X <= S).checked_sub(1)?;
		let E = self.elems[I];
		let D = S - self.starts[I];
		(D < E.len).then(|| (E.off + D, E.len - D))

	}
}

fn gcd(A: u64, B: u64) -> u64 {
	if B == 0 { A } else { gcd(B, A % B) }
}

fn sniff_key(Codec: PictureCodec, Data: &[u8]) -> bool {
	match Codec {
		PictureCodec::Avc => annexb::nal_ranges(Data).iter().any(|&(S, _)| matches!(annexb::h264_type(&Data[S..]), 5)),
		PictureCodec::Hevc => annexb::nal_ranges(Data).iter().any(|&(S, _)| (16..=21).contains(&annexb::hevc_type(&Data[S..]))),
		PictureCodec::Mpeg2 => Data.windows(4).any(|W| W == [0, 0, 1, 0xb3] || W == [0, 0, 1, 0xb8]),
		_ => true,
	}
}

pub fn parse<R: Read + Seek>(R: &mut R) -> Result<Mxf> {

	let mut Src = Src::new(&mut *R)?;
	let Head = Src.get(0, 65535usize + 16)?.to_vec();
	let RunIn = if Head.len() >= 4 && Head[..4] == KLV {
		0
	} else {
		const PACK: [u8; 11] = [0x06, 0x0e, 0x2b, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0d, 0x01, 0x02];
		Head.windows(PACK.len()).position(|W| W == PACK).ok_or(Error::Invalid("no MXF partition pack"))? as u64
	};
	drop(Head);

	let mut Partitions: Vec<Partition> = Vec::new();
	let mut Gens: Vec<Meta> = vec![Meta::default()];
	let mut Groups: Vec<Group> = Vec::new();
	let mut GroupAt: HashMap<[u8; 4], usize> = HashMap::new();
	let mut Index: Vec<IndexSeg> = Vec::new();
	let mut Incomplete = false;
	let mut Pos = RunIn;
	loop {
		let (Key, Vstart, Len) = {
			let h = Src.get(Pos, 25)?;
			if h.len() < 17 || h[..4] != KLV {
				break;
			}
			let Some((Len, N)) = ber(&h[16..]) else { break };
			let mut Key = [0u8; 16];
			Key.copy_from_slice(&h[..16]);
			(Key, Pos + 16 + N as u64, Len)
		};
		let Vend = Vstart.saturating_add(Len);
		let Cut = Vend > Src.len;
		let kind = classify(&Key);
		match kind {
			KeyKind::Rip => break,
			KeyKind::Essence => {
				if Cut {
					Incomplete = true;
					break;
				}
				if !matches!(Key[12], 0x04 | 0x14) {
					let K: [u8; 4] = Key[12..16].try_into().unwrap();
					let Gi = *GroupAt.entry(K).or_insert_with(|| {
						Groups.push(Group { key: K, elems: Vec::new() });
						Groups.len() - 1
					});
					if Groups[Gi].elems.len() < 50_000_000usize {
						Groups[Gi].elems.push(Elem { off: Vstart, len: Len });
					}
				}
			}
			KeyKind::Partition(Pk, Status) => {
				if Cut || Len > SET_MAX {
					break;
				}
				let V = Src.get(Vstart, Len as usize)?;
				if let Some(P) = parse_partition(Pos - 0, Pk, Status, V) {
					if matches!(Pk, PartitionKind::Header) || Partitions.is_empty() {
						Incomplete |= !P.closed || !P.complete;
					}
					Partitions.push(P);
				}
			}
			KeyKind::Primer | KeyKind::Set(_) | KeyKind::Index => {
				if Cut || Len > SET_MAX {
					Incomplete = true;
					break;
				}
				let V = Src.get(Vstart, Len as usize)?.to_vec();
				match kind {
					KeyKind::Primer => {
						if !Gens.last().is_some_and(|G| G.sets.is_empty() && G.primer.is_empty()) {
							Gens.push(Meta::default());
						}
						Gens.last_mut().unwrap().primer = parse_primer(&V);
					}
					KeyKind::Set(K) => {
						if let Some((Uid, S)) = parse_set(&V, K) {
							Gens.last_mut().unwrap().sets.insert(Uid, S);
						}
					}
					_ => {
						if let Some(Seg) = parse_index(&V) {
							Index.push(Seg);
						}
					}
				}
			}
			KeyKind::Fill | KeyKind::Other => {}
		}
		Pos = Vend;
		if Pos >= Src.len {
			break;
		}
	}

	let mut Resolved = None;
	let mut Primer = Vec::new();
	for G in Gens.iter().rev() {
		if let Some(R) = resolve(G) {
			Primer = G.primer.clone();
			Resolved = Some(R);
			break;
		}
	}
	let Some(Res) = Resolved else { return Err(Error::Invalid("MXF: no track with an essence descriptor")) };

	let Pattern = Partitions.first().map_or(OperationalPattern::Other, |P| OperationalPattern::from_label(&P.operational_pattern));
	let EssenceContainers = Partitions.first().map(|P| P.essence_containers.clone()).unwrap_or_default();

	let mut BySid: HashMap<u32, usize> = HashMap::new();
	for S in &Index {
		*BySid.entry(S.sid).or_default() += S.entries.len().max(1);
	}
	let Sid = BySid.iter().max_by_key(|(_, N)| **N).map(|(S, _)| *S);
	let mut Segs: Vec<&IndexSeg> = Index.iter().filter(|S| Some(S.sid) == Sid).collect();
	Segs.sort_by_key(|S| S.start);
	let IndexRate = Segs.first().map(|S| S.rate).unwrap_or((0, 0));
	let Ebc = Segs.iter().map(|S| S.edit_unit_byte_count).find(|&E| E > 0).unwrap_or(0);
	let mut Entries: std::collections::BTreeMap<usize, IdxEntry> = Default::default();
	for S in &Segs {
		for (I, E) in S.entries.iter().enumerate() {
			let At = S.start.saturating_add(I as i64);
			if (0..50_000_000usize as i64).contains(&At) {
				Entries.insert(At as usize, *E);
			}
		}
	}
	let HaveEntries = Entries.len();
	let EntryKey = |E: &IdxEntry| E.key_frame_offset == 0 && E.flags & 0x33 == 0;

	let mut Tracks = Res.tracks;
	let mut Used = vec![false; Groups.len()];
	let mut Assigned: Vec<Option<usize>> = vec![None; Tracks.len()];
	for (Ti, T) in Tracks.iter().enumerate() {
		if T.track_number != 0 {
			if let Some(Gi) = Groups.iter().enumerate().position(|(Gi, G)| !Used[Gi] && u32::from_be_bytes(G.key) == T.track_number) {
				Used[Gi] = true;
				Assigned[Ti] = Some(Gi);
			}
		}
	}
	for (Ti, T) in Tracks.iter().enumerate() {
		if Assigned[Ti].is_some() {
			continue;
		}
		let Items: &[u8] = if T.kind == Kind::Video { &[0x05, 0x15] } else { &[0x06, 0x16] };
		if let Some(Gi) = Groups.iter().enumerate().position(|(Gi, G)| !Used[Gi] && Items.contains(&G.key[0])) {
			Used[Gi] = true;
			Assigned[Ti] = Some(Gi);
		}
	}

	let VideoRate = Tracks.iter().find(|T| T.kind == Kind::Video).map(|T| T.edit_rate);
	let mut OutTracks: Vec<Track> = Vec::new();
	let mut MovieTimescale = 0u32;
	let mut MovieDuration = 0u64;
	for (Ti, T) in Tracks.iter_mut().enumerate() {
		let Some(Gi) = Assigned[Ti] else { continue };
		let G = &Groups[Gi];
		let Rate = (T.edit_rate.0.max(1) as u64, T.edit_rate.1.max(1) as u64);
		let IndexMatches = HaveEntries > 0 && IndexRate.0 as i64 * Rate.1 as i64 == Rate.0 as i64 * IndexRate.1 as i64;
		let (Samples, Codec, Fourcc, Timescale) = if T.kind == Kind::Video {
			let Pd = T.picture.clone().unwrap_or_default();
			let Pc = T.codec.unwrap_or(PictureCodec::Other);
			let LabelClip = T.essence_container[8..13] == [0x0d, 0x01, 0x03, 0x01, 0x02] && matches!(T.essence_container[13], 0x0c | 0x11) && T.essence_container[14] == 2;
			let Single = G.elems.len() == 1 && (Ebc > 0 || HaveEntries >= 2);
			let Clip = (LabelClip || Single) && !G.elems.is_empty();
			T.wrapping = if Clip { Wrapping::Clip } else { Wrapping::Frame };
			let Den = Rate.1 as i64;
			let Intra = matches!(Pc, PictureCodec::Vc3 | PictureCodec::ProRes(_) | PictureCodec::Uncompressed | PictureCodec::Jpeg2000);
			let mut Frames: Vec<(u64, u32, bool)> = Vec::new();
			if Clip {
				let St = Stream::new(&G.elems);
				if Ebc > 0 {
					let N = (St.total / Ebc as u64) as usize;
					for I in 0..N.min(50_000_000usize) {
						let Some((Off, _)) = St.at(I as u64 * Ebc as u64) else { break };
						Frames.push((Off, Ebc, true));
					}
				} else {
					let List: Vec<&IdxEntry> = Entries.values().collect();
					for (I, E) in List.iter().enumerate() {
						let O = E.stream_offset;
						let End = List.get(I + 1).map_or(St.total, |N| N.stream_offset);
						let Some((Off, _)) = St.at(O) else { break };
						if End <= O || End > St.total || End - O > u32::MAX as u64 {
							break;
						}
						Frames.push((Off, (End - O) as u32, Intra || EntryKey(E)));
					}
				}
			} else {
				for (N, E) in G.elems.iter().enumerate() {
					if E.len > u32::MAX as u64 {
						break;
					}
					let Entry = if IndexMatches { Entries.get(&N).copied() } else { None };
					let Key = match Entry {
						Some(X) => Intra || EntryKey(&X),
						None => match Pc {
							PictureCodec::Avc | PictureCodec::Hevc | PictureCodec::Mpeg2 => {
								let D = Src.get(E.off, (E.len as usize).min(16384))?;
								sniff_key(Pc, D)
							}
							_ => true,
						},
					};
					Frames.push((E.off, E.len as u32, Key));
				}
			}
			let Total = Frames.len();
			let mut Shown: Vec<i64> = (0..Total as i64).collect();
			let mut Delay = 0i64;
			if (IndexMatches || Clip) && HaveEntries > 0 && !Intra {
				let mut Inv: Vec<Option<i64>> = vec![None; Total];
				for (&X, E) in &Entries {
					Delay = Delay.max(E.temporal_offset as i64);
					let S = X as i64 + E.temporal_offset as i64;
					if (0..Total as i64).contains(&S) {
						Inv[S as usize] = Some(X as i64);
					}
				}
				if Inv.iter().all(|V| V.is_some()) {
					for (S, V) in Inv.iter().enumerate() {
						Shown[S] = V.unwrap();
					}
				} else {
					Delay = 0;
				}
			}
			let Samples: Vec<Sample> = Frames.iter().enumerate().map(|(N, F)| Sample { offset: F.0, size: F.1, dts: (N as i64 - Delay) * Den, pts: Shown[N] * Den, key: F.2 }).collect();
			let (Codec, Fourcc) = video_codec(&mut Src, Pc, &Pd, &Samples)?;
			(Samples, Codec, Fourcc, Rate.0 as u32)
		} else {
			let Sd = T.sound.clone().unwrap_or_default();
			let Sr = if Sd.sample_rate.0 > 0 && Sd.sample_rate.1 > 0 { (Sd.sample_rate.0 as f64 / Sd.sample_rate.1 as f64).round() as u32 } else { 48000 };
			let Ch = Sd.channels.max(1) as usize;
			let Bytes = if Sd.block_align >= Sd.channels && Sd.channels > 0 { (Sd.block_align / Sd.channels).clamp(1, 4) } else { Sd.bits.div_ceil(8).clamp(1, 4) } as usize;
			let KeyType = G.key[2];
			let ClipKey = matches!(KeyType, 2 | 4);
			let mut Aes3 = !ClipKey && !G.elems.is_empty();
			for E in G.elems.iter().take(3) {
				let h = Src.get(E.off, 3)?;
				Aes3 &= h.len() == 3 && aes3_count(E.len as usize, u16::from_le_bytes([h[1], h[2]])).is_some();
			}
			let PcmOk = Sd.coding[..8] == [0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x01] && Sd.coding[8..12] != [0x04, 0x02, 0x02, 0x02] || Sd.coding == [0; 16];
			let Clip = ClipKey;
			T.wrapping = if Clip { Wrapping::Clip } else { Wrapping::Frame };
			let mut Samples = Vec::new();
			let mut Codec = Codec::Other;
			let mut Fourcc = *b"mxfs";
			let mut Aes3Fourcc = false;
			let mut OutChannels = Ch;
			if PcmOk {
				let Bits = (Bytes * 8) as u16;
				if Aes3 {
					let mut Sub = 0usize;
					let mut SamplePos = 0i64;
					for E in &G.elems {
						if E.len < 8 || E.len > u32::MAX as u64 {
							continue;
						}
						let Head = Src.get(E.off, 3)?;
						let Some((N, S)) = aes3_count(E.len as usize, u16::from_le_bytes([Head[1], Head[2]])) else { continue };
						if Sub == 0 {
							Sub = S;
						}
						Samples.push(Sample { offset: E.off, size: E.len as u32, dts: SamplePos, pts: SamplePos, key: true });
						SamplePos += N as i64;
					}
					OutChannels = Ch.min(Sub.max(1));
					Codec = Codec::Pcm { bits: Bits, float: false, big_endian: false };
					Aes3Fourcc = true;
				} else if Clip {
					let St = Stream::new(&G.elems);
					let FrameBytes = (Bytes * Ch) as u64;
					let Total = St.total / FrameBytes;
					let Per = if T.edit_rate.0 > 0 && (T.edit_rate.0 as u64) <= 1000 * T.edit_rate.1.max(1) as u64 {
						(Sr as u64 * Rate.1 / Rate.0).max(1)
					} else if let Some(Vr) = VideoRate {
						(Sr as u64 * Vr.1.max(1) as u64 / Vr.0.max(1) as u64).max(1)
					} else {
						1024
					};
					let mut At = 0u64;
					while At < Total && Samples.len() < 50_000_000usize {
						let N = Per.min(Total - At);
						let Some((Off, Run)) = St.at(At * FrameBytes) else { break };
						let N = N.min(Run / FrameBytes);
						if N == 0 {
							break;
						}
						Samples.push(Sample { offset: Off, size: (N * FrameBytes) as u32, dts: At as i64, pts: At as i64, key: true });
						At += N;
					}
					Codec = Codec::Pcm { bits: Bits, float: false, big_endian: false };
				} else {
					let Fb = (Bytes * Ch) as u64;
					let mut At = 0i64;
					for E in &G.elems {
						let N = E.len / Fb;
						if N == 0 || E.len > u32::MAX as u64 {
							continue;
						}
						Samples.push(Sample { offset: E.off, size: (N * Fb) as u32, dts: At, pts: At, key: true });
						At += N as i64;
					}
					Codec = Codec::Pcm { bits: Bits, float: false, big_endian: false };
				}
				Fourcc = if Aes3Fourcc { crate::mp4::AES3 } else { *b"lpcm" };
			} else {
				for (N, E) in G.elems.iter().enumerate() {
					Samples.push(Sample { offset: E.off, size: E.len.min(u32::MAX as u64) as u32, dts: N as i64, pts: N as i64, key: true });
				}
			}
			T.sound = Some(SoundDesc { channels: OutChannels as u32, ..Sd });
			(Samples, Codec, Fourcc, Sr)
		};
		T.samples = Samples.len();
		if T.kind == Kind::Video && MovieTimescale == 0 {
			MovieTimescale = Timescale;
			let Last = Samples.iter().map(|S| S.pts).max().unwrap_or(0);
			MovieDuration = (Last + Rate.1 as i64).max(0) as u64;
		}
		let (Width, Height, Par) = match &T.picture {
			Some(P) => picture_size(P),
			None => (0, 0, None),
		};
		let (Channels, SampleRate) = match &T.sound {
			Some(S) => (S.channels.min(u16::MAX as u32) as u16, Timescale),
			None => (0, 0),
		};
		OutTracks.push(Track {
			storage: Default::default(),
			meta: Default::default(),
			id: T.track_id,
			kind: T.kind,
			fourcc: Fourcc,
			codec: Codec,
			timescale: Timescale,
			width: Width,
			height: Height,
			rotation: 0,
			channels: Channels,
			sample_rate: SampleRate,
			samples: Samples,
			colour: None,
			default: true,
			codec_delay_ns: 0,
			discard_padding_ns: 0,
			par: Par,
		});
	}
	if OutTracks.is_empty() {
		return Err(Error::Invalid("MXF: no essence found for the tracks"));
	}
	if MovieTimescale == 0 {
		MovieTimescale = OutTracks[0].timescale;
		MovieDuration = OutTracks[0].samples.last().map_or(0, |S| (S.pts + 1).max(0) as u64);
	}
	let Kept: Vec<MxfTrack> = Tracks.into_iter().zip(Assigned).filter(|(_, A)| A.is_some()).map(|(T, _)| T).collect();
	Ok(Mxf {
		run_in: RunIn,
		partitions: Partitions,
		pattern: Pattern,
		essence_containers: EssenceContainers,
		primer: Primer,
		tracks: Kept,
		index_segments: Index.len(),
		index_entries: (HaveEntries, Entries.values().filter(|E| E.temporal_offset != 0).count(), Entries.values().filter(|E| E.flags & 0x80 != 0).count()),
		edit_unit_byte_count: Ebc,
		file_package: Res.file_package,
		material_package: Res.material_package,
		related_packages: Res.related,
		incomplete: Incomplete,
		movie: Movie { timescale: MovieTimescale, duration: MovieDuration, tracks: OutTracks },
	})

}

fn picture_size(P: &PictureDesc) -> (u32, u32, Option<(u32, u32)>) {

	let W = P.display_width.filter(|&V| V > 0 && V <= P.stored_width).unwrap_or(P.stored_width);
	let Fields = if P.frame_layout == 1 { 2 } else { 1 };
	let h = P.display_height.filter(|&V| V > 0 && V <= P.stored_height).unwrap_or(P.stored_height) * Fields;
	let Par = P.aspect.filter(|A| A.0 > 0 && A.1 > 0).and_then(|(An, Ad)| {
		if W == 0 || h == 0 {
			return None;
		}
		let (N, D) = (An as u64 * h as u64, Ad as u64 * W as u64);
		let G = gcd(N, D).max(1);
		Some(((N / G) as u32, (D / G) as u32))
	});
	(W, h, Par)

}

fn video_codec<R: Read + Seek>(Src: &mut Src<R>, Pc: PictureCodec, Pd: &PictureDesc, Samples: &[Sample]) -> Result<(Codec, [u8; 4])> {

	let Pcoding = Pd.coding;
	Ok(match Pc {
		PictureCodec::Avc | PictureCodec::Hevc => {
			let mut Found = None;
			let mut kind = Pc;
			let mut Acc: Vec<u8> = Vec::new();
			for S in Samples.iter().take(64) {
				let D = Src.get(S.offset, (S.size as usize).min(1 << 20))?;
				if kind == PictureCodec::Avc && annexb::nal_ranges(D).iter().any(|&(A, _)| annexb::hevc_type(&D[A..]) == 32 && D[A] & 0x81 == 0 && D.get(A + 1).is_some_and(|B| B & 7 == 1) && annexb::h264_type(&D[A..]) != 7) {
					kind = PictureCodec::Hevc;
				}
				Acc.extend_from_slice(D);
				let Cfg = if kind == PictureCodec::Avc { annexb::avcc_from(&Acc) } else { annexb::hvcc_from(&Acc) };
				if Cfg.is_some() {
					Found = Cfg;
					break;
				}
				if Acc.len() > (4 << 20) {
					break;
				}
			}
			match (Found, kind) {
				(Some(Config), PictureCodec::Avc) => (Codec::H264 { config: Config }, *b"avc1"),
				(Some(Config), _) => (Codec::Hevc { config: Config }, *b"hvc1"),
				(None, PictureCodec::Avc) => (Codec::Other, *b"avc1"),
				(None, _) => (Codec::Other, *b"hvc1"),
			}
		}
		PictureCodec::Vc3 => {
			let Cid = 1235 + Pcoding[13] as u32;
			(Codec::Other, if Cid >= 1270 { *b"AVdh" } else { *b"AVdn" })
		}
		PictureCodec::ProRes(P) => {
			let F = match P {
				1 => *b"apco",
				2 => *b"apcs",
				3 => *b"apcn",
				4 => *b"apch",
				5 => *b"ap4h",
				6 => *b"ap4x",
				_ => {
					if Pd.h_subsampling == 1 { *b"ap4h" } else { *b"apch" }
				}
			};
			(Codec::Other, F)
		}
		PictureCodec::Mpeg2 => (Codec::Other, *b"mpg2"),
		PictureCodec::Jpeg2000 => (Codec::Other, *b"mjp2"),
		PictureCodec::Uncompressed => (Codec::Other, *b"raw "),
		PictureCodec::Other => (Codec::Other, *b"mxfv"),
	})

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ber_lengths() {

		assert_eq!(ber(&[0x7f]), Some((127, 1)));
		assert_eq!(ber(&[0x81, 0xc8]), Some((200, 2)));
		assert_eq!(ber(&[0x83, 1, 0, 0]), Some((65536, 4)));
		assert_eq!(ber(&[0x88, 0, 0, 0, 1, 0, 0, 0, 0]), Some((1 << 32, 9)));
		assert_eq!(ber(&[0x80]), None);
		assert_eq!(ber(&[0x83, 1]), None);

	}

	#[test]
	fn detection_with_and_without_run_in() {

		let mut Pack = vec![0x06, 0x0e, 0x2b, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0d, 0x01, 0x02, 0x01, 0x01, 0x02, 0x04, 0x00];
		assert!(is_mxf(&Pack));
		let mut Run = vec![0xaa; 300];
		Run.append(&mut Pack);
		assert!(is_mxf(&Run));
		assert!(!is_mxf(&[0, 0, 0, 0x18, b'f', b't', b'y', b'p', 0x06, 0x0e, 0x2b, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0d, 0x01, 0x02]));
		assert!(!is_mxf(&[0x1a, 0x45, 0xdf, 0xa3, 0, 0, 0, 0, 0, 0, 0, 0]));
		assert!(!is_mxf(&[1, 2, 3]));

	}

	#[test]
	fn labels() {

		let Atom = [0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x01, 0x0d, 0x01, 0x02, 0x01, 0x10, 0, 0, 0];
		assert_eq!(OperationalPattern::from_label(&Atom), OperationalPattern::Atom);
		let Op1a = [0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x01, 0x0d, 0x01, 0x02, 0x01, 0x01, 0x01, 0x09, 0];
		assert!(OperationalPattern::from_label(&Op1a).is_op1a());
		let Vc3 = [0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x0a, 0x04, 0x01, 0x02, 0x02, 0x71, 0x26, 0, 0];
		assert_eq!(classify_picture(&Vc3, &[0; 16]), PictureCodec::Vc3);
		let Prores = [0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x0d, 0x04, 0x01, 0x02, 0x02, 0x03, 0x06, 0x04, 0];
		assert_eq!(classify_picture(&Prores, &[0; 16]), PictureCodec::ProRes(4));
		let Mpeg2 = [0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x03, 0x04, 0x01, 0x02, 0x02, 0x01, 0x01, 0x11, 0];
		assert_eq!(classify_picture(&Mpeg2, &[0; 16]), PictureCodec::Mpeg2);
		let AvcContainer = [0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x0a, 0x0d, 0x01, 0x03, 0x01, 0x02, 0x10, 0x60, 0x01];
		assert_eq!(classify_picture(&Mpeg2, &AvcContainer), PictureCodec::Avc);

	}

	#[test]
	fn aes3_to_plain_pcm() {

		let Sub = |V: i32, Ch: u32| (((V & 0xff_ffff) as u32) << 4 | Ch).to_le_bytes();
		let mut Raw = vec![0, 2, 0, 0x0f];
		for S in 0..2 {
			for Ch in 0..4u32 {
				Raw.extend_from_slice(&Sub(if Ch < 2 { (S + 1) * 256 * (Ch as i32 + 1) * if S == 1 { -1 } else { 1 } } else { 0 }, Ch));
			}
		}
		assert_eq!(aes3_count(Raw.len(), 2), Some((2, 4)));
		let mut Out = Vec::new();
		aes3_to_pcm(&Raw, 2, 24, &mut Out);
		let V = |I: usize| i32::from_le_bytes([0, Out[I * 3], Out[I * 3 + 1], Out[I * 3 + 2]]) >> 8;
		assert_eq!(Out.len(), 12);
		assert_eq!([V(0), V(1), V(2), V(3)], [256, 512, -512, -1024]);
		let mut Out16 = Vec::new();
		aes3_to_pcm(&Raw, 2, 16, &mut Out16);
		assert_eq!(i16::from_le_bytes([Out16[0], Out16[1]]), 1);

	}
}

fn aes3_count(Len: usize, N: u16) -> Option<(usize, usize)> {

	let N = N as usize;
	if N == 0 || Len < 8 || (Len - 4) % (4 * N) != 0 {
		return None;
	}
	let Sub = (Len - 4) / (4 * N);
	(1..=16).contains(&Sub).then_some((N, Sub))

}

pub fn read<R: Read + Seek>(R: &mut R) -> Result<Movie> {
	parse(R).map(|M| M.movie)
}

pub fn aes3_to_pcm(Raw: &[u8], Channels: usize, Bits: u16, Out: &mut Vec<u8>) {

	if Raw.len() < 8 || Channels == 0 {
		return;
	}
	let N = u16::from_le_bytes([Raw[1], Raw[2]]) as usize;
	let Body = &Raw[4..];
	let Sub = if N > 0 { (Body.len() / 4 / N).max(1) } else { Channels };
	let Keep = Channels.min(Sub);
	for Frame in Body.chunks_exact(4 * Sub) {
		for C in 0..Channels {
			let V = if C < Keep { u32::from_le_bytes([Frame[C * 4], Frame[C * 4 + 1], Frame[C * 4 + 2], Frame[C * 4 + 3]]) } else { 0 };
			let S24 = (V >> 4) & 0xff_ffff;
			if Bits <= 16 {
				Out.extend_from_slice(&((S24 >> 8) as u16).to_le_bytes());
			} else if Bits <= 24 {
				Out.extend_from_slice(&S24.to_le_bytes()[..3]);
			} else {
				Out.extend_from_slice(&(S24 << 8).to_le_bytes());
			}
		}
	}

}
