use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

use crate::bits::BitReader;
use crate::mp4::{AnnexB, Codec, Kind, Movie, Sample, Storage, Track};
use crate::ts::{Params, avcc_from, hvcc_from, scan_au};
use crate::{Error, Result, h264, nal};

pub fn is_avi(Head: &[u8]) -> bool {
	Head.len() >= 12 && &Head[..4] == b"RIFF" && &Head[8..12] == b"AVI "
}

fn u16le(B: &[u8], O: usize) -> u16 {
	B.get(O..O + 2).map_or(0, |X| u16::from_le_bytes([X[0], X[1]]))
}
fn u32le(B: &[u8], O: usize) -> u32 {
	B.get(O..O + 4).map_or(0, |X| u32::from_le_bytes([X[0], X[1], X[2], X[3]]))
}
fn u64le(B: &[u8], O: usize) -> u64 {
	B.get(O..O + 8).map_or(0, |X| u64::from_le_bytes(X.try_into().unwrap()))
}

fn chunk_at<R: Read + Seek>(R: &mut R, Pos: u64) -> Result<([u8; 4], u32)> {

	let mut h = [0u8; 8];
	R.seek(SeekFrom::Start(Pos))?;
	R.read_exact(&mut h)?;
	Ok(([h[0], h[1], h[2], h[3]], u32le(&h, 4)))

}

fn read_at<R: Read + Seek>(R: &mut R, Pos: u64, Len: usize) -> Result<Vec<u8>> {

	let mut V = vec![0u8; Len];
	R.seek(SeekFrom::Start(Pos))?;
	R.read_exact(&mut V)?;
	Ok(V)

}

#[derive(Default)]
struct Stream {
	kind_tag: [u8; 4],
	handler: [u8; 4],
	scale: u32,
	rate: u32,
	sample_size: u32,
	format: Vec<u8>,
	indx: Vec<u8>,
	chunks: Vec<(u64, u32, bool)>,
}

struct Movi {
	fourcc_pos: u64,
	end: u64,
}

fn walk<R: Read + Seek>(R: &mut R, mut Pos: u64, End: u64, F: &mut dyn FnMut(&mut R, [u8; 4], u64, u32) -> Result<()>) -> Result<()> {

	while Pos + 8 <= End {
		let (Id, Size) = chunk_at(R, Pos)?;
		let mut BodyEnd = Pos + 8 + Size as u64;
		if &Id == b"LIST" || &Id == b"RIFF" {
			let mut T = [0u8; 4];
			R.read_exact(&mut T)?;
			F(R, T, Pos, Size)?;
		} else {
			F(R, Id, Pos, Size)?;
		}
		if BodyEnd & 1 == 1 {
			BodyEnd += 1;
		}
		if BodyEnd <= Pos {
			break;
		}
		Pos = BodyEnd;
	}
	Ok(())

}

fn parse_strl<R: Read + Seek>(R: &mut R, Start: u64, End: u64) -> Result<Stream> {

	let mut S = Stream { scale: 1, rate: 1, ..Default::default() };
	walk(R, Start, End, &mut |R, Id, Pos, Size| {
		let Body = Pos + 8;
		match &Id {
			b"strh" if Size >= 48 => {
				let B = read_at(R, Body, 48)?;
				S.kind_tag = [B[0], B[1], B[2], B[3]];
				S.handler = [B[4], B[5], B[6], B[7]];
				S.scale = u32le(&B, 20).max(1);
				S.rate = u32le(&B, 24).max(1);
				S.sample_size = u32le(&B, 44);
			}
			b"strf" => S.format = read_at(R, Body, (Size as usize).min(1 << 20))?,
			b"indx" => S.indx = read_at(R, Body, (Size as usize).min(64 << 20))?,
			_ => {}
		}
		Ok(())
	})?;
	Ok(S)

}

fn chunk_index(B: &[u8], Out: &mut Vec<(u64, u32, bool)>) {

	let N = u32le(B, 4) as usize;
	let Base = u64le(B, 12);
	let Per = (u16le(B, 0) as usize).max(2) * 4;
	for K in 0..N {
		let O = 24 + K * Per;
		if O + 8 > B.len() {
			break;
		}
		let Off = u32le(B, O) as u64;
		let Size = u32le(B, O + 4);
		Out.push((Base + Off, Size & 0x7FFF_FFFF, Size & 0x8000_0000 == 0));
	}

}

fn fourcc_lower(F: [u8; 4]) -> [u8; 4] {
	F.map(|C| C.to_ascii_lowercase())
}

pub fn read<R: Read + Seek>(R: &mut R) -> Result<Movie> {

	let Len = R.seek(SeekFrom::End(0))?;
	let (Id, RiffSize) = chunk_at(R, 0)?;
	if &Id != b"RIFF" {
		return Err(Error::Invalid("not a RIFF file"));
	}
	let mut Ty = [0u8; 4];
	R.read_exact(&mut Ty)?;
	if &Ty != b"AVI " {
		return Err(Error::Invalid("not an AVI file"));
	}
	let FirstEnd = (8 + RiffSize as u64).min(Len);

	let mut Streams: Vec<Stream> = Vec::new();
	let mut Movis: Vec<Movi> = Vec::new();
	let mut Idx1: Option<(u64, u32)> = None;
	let mut MicroPerFrame = 0u32;
	let mut WalkErr = None;
	let Res = walk(R, 12, FirstEnd, &mut |R, Id, Pos, Size| {
		match &Id {
			b"hdrl" => {
				walk(R, Pos + 12, Pos + 8 + Size as u64, &mut |R, Id, Pos, Size| {
					match &Id {
						b"avih" if Size >= 4 => MicroPerFrame = u32le(&read_at(R, Pos + 8, 4)?, 0),
						b"strl" => Streams.push(parse_strl(R, Pos + 12, Pos + 8 + Size as u64)?),
						_ => {}
					}
					Ok(())
				})?;
			}
			b"movi" => Movis.push(Movi { fourcc_pos: Pos + 8, end: (Pos + 8 + Size as u64).min(Len) }),
			b"idx1" => Idx1 = Some((Pos + 8, Size)),
			_ => {}
		}
		Ok(())
	});
	if let Err(E) = Res {
		WalkErr = Some(E);
	}
	if Streams.is_empty() {
		return Err(WalkErr.unwrap_or(Error::Invalid("AVI without streams")));
	}
	let mut Pos = FirstEnd + (FirstEnd & 1);
	while Pos + 12 <= Len {
		let Ok((Id, Size)) = chunk_at(R, Pos) else { break };
		if &Id != b"RIFF" {
			break;
		}
		let End = (Pos + 8 + Size as u64).min(Len);
		let _ = walk(R, Pos + 12, End, &mut |_, Id, P, Size| {
			if &Id == b"movi" {
				Movis.push(Movi { fourcc_pos: P + 8, end: (P + 8 + Size as u64).min(Len) });
			}
			Ok(())
		});
		Pos = End + (End & 1);
	}

	let HaveSuper = Streams.iter().all(|S| S.indx.len() >= 24 && S.indx[3] <= 1);
	if HaveSuper {
		for S in &mut Streams {
			let Ix = std::mem::take(&mut S.indx);
			if Ix[3] == 1 {
				chunk_index(&Ix, &mut S.chunks);
				continue;
			}
			let N = u32le(&Ix, 4) as usize;
			let Per = (u16le(&Ix, 0) as usize).max(4) * 4;
			for K in 0..N {
				let O = 24 + K * Per;
				if O + 16 > Ix.len() {
					break;
				}
				let Off = u64le(&Ix, O);
				let Ok((_, Size)) = chunk_at(R, Off) else { continue };
				let Ok(B) = read_at(R, Off + 8, (Size as usize).min(256 << 20)) else { continue };
				chunk_index(&B, &mut S.chunks);
			}
		}
	} else if let Some((Pos, Size)) = Idx1 {
		read_idx1(R, Pos, Size, &Movis, &mut Streams)?;
	} else {
		scan_movi(R, &Movis, &mut Streams)?;
	}

	for S in &mut Streams {
		S.chunks.retain(|C| C.0 + C.1 as u64 <= Len);
	}

	let mut Tracks = Vec::new();
	let (mut SeenV, mut SeenA) = (false, false);
	for (N, S) in Streams.iter().enumerate() {
		let mut T = Track {
			id: N as u32,
			kind: Kind::Other,
			fourcc: *b"    ",
			codec: Codec::Other,
			timescale: S.rate,
			width: 0,
			height: 0,
			rotation: 0,
			channels: 0,
			sample_rate: 0,
			samples: Vec::new(),
			colour: None,
			default: true,
			codec_delay_ns: 0,
			discard_padding_ns: 0,
			par: None,
			storage: Storage::Plain,
			meta: Default::default(),
		};
		match &S.kind_tag {
			b"vids" => build_video(R, S, &mut T)?,
			b"auds" => build_audio(S, &mut T),
			_ => {}
		}
		T.default = match T.kind {
			Kind::Video => !std::mem::replace(&mut SeenV, true),
			Kind::Audio => !std::mem::replace(&mut SeenA, true),
			Kind::Other => true,
		};
		Tracks.push(T);
	}
	let Dur = Tracks
		.iter()
		.filter(|T| T.timescale > 0)
		.filter_map(|T| {
			let End = T.samples.iter().map(|S| S.pts).max()?;
			let Step = T.samples.windows(2).map(|W| W[1].pts - W[0].pts).filter(|&D| D > 0).min().unwrap_or(0);
			Some((End + Step) as f64 / T.timescale as f64)
		})
		.fold(0.0, f64::max);
	Ok(Movie { timescale: 1000, duration: (Dur * 1000.0) as u64, tracks: Tracks })

}

fn chunk_stream(Id: &[u8; 4]) -> Option<(usize, [u8; 2])> {

	if !Id[0].is_ascii_digit() || !Id[1].is_ascii_digit() {
		return None;
	}
	Some((((Id[0] - b'0') * 10 + (Id[1] - b'0')) as usize, [Id[2].to_ascii_lowercase(), Id[3].to_ascii_lowercase()]))

}

fn wanted(KindTag: &[u8; 4], Suffix: [u8; 2]) -> bool {
	match KindTag {
		b"vids" => matches!(&Suffix, b"dc" | b"db"),
		b"auds" => &Suffix == b"wb",
		_ => false,
	}
}

fn read_idx1<R: Read + Seek>(R: &mut R, Pos: u64, Size: u32, Movis: &[Movi], Streams: &mut [Stream]) -> Result<()> {

	let N = (Size / 16) as usize;
	let Data = read_at(R, Pos, N * 16)?;
	let Some(FirstMovi) = Movis.first() else { return Err(Error::Invalid("AVI without a movi list")) };
	let mut Base = FirstMovi.fourcc_pos;
	if N > 0 {
		let Off = u32le(&Data, 8) as u64;
		let Id = &Data[0..4];
		let mut IsOk = |B: u64| chunk_at(R, B + Off).is_ok_and(|(I, _)| I == Id);
		if !IsOk(Base) && IsOk(0) {
			Base = 0;
		}
	}
	for E in Data.chunks_exact(16) {
		let Id = [E[0], E[1], E[2], E[3]];
		let Some((Sn, Suffix)) = chunk_stream(&Id) else { continue };
		let Some(S) = Streams.get_mut(Sn) else { continue };
		if !wanted(&S.kind_tag, Suffix) {
			continue;
		}
		let Flags = u32le(E, 4);
		let Off = Base + u32le(E, 8) as u64;
		S.chunks.push((Off + 8, u32le(E, 12), Flags & 0x10 != 0));
	}
	Ok(())

}

fn scan_movi<R: Read + Seek>(R: &mut R, Movis: &[Movi], Streams: &mut [Stream]) -> Result<()> {

	for M in Movis {
		scan_list(R, M.fourcc_pos + 4, M.end, Streams)?;
	}
	Ok(())

}

fn scan_list<R: Read + Seek>(R: &mut R, Start: u64, End: u64, Streams: &mut [Stream]) -> Result<()> {

	let mut Pos = Start;
	while Pos + 8 <= End {
		let Ok((Id, Size)) = chunk_at(R, Pos) else { break };
		let Data = Pos + 8;
		if &Id == b"LIST" {
			scan_list(R, Data + 4, (Data + Size as u64).min(End), Streams)?;
		} else if let Some((Sn, Suffix)) = chunk_stream(&Id)
			&& let Some(S) = Streams.get_mut(Sn)
			&& wanted(&S.kind_tag, Suffix)
			&& Data + Size as u64 <= End
		{
			S.chunks.push((Data, Size, true));
		}
		Pos = Data + Size as u64;
		Pos += Pos & 1;
	}
	Ok(())

}

fn build_video<R: Read + Seek>(R: &mut R, S: &Stream, T: &mut Track) -> Result<()> {

	T.kind = Kind::Video;
	T.timescale = S.rate;
	let F = &S.format;
	T.width = u32le(F, 4);
	T.height = (u32le(F, 8) as i32).unsigned_abs();
	let Comp = if F.len() >= 20 { [F[16], F[17], F[18], F[19]] } else { S.handler };
	let Comp = if Comp == [0; 4] { S.handler } else { Comp };
	T.fourcc = Comp;
	let Lower = fourcc_lower(Comp);
	let h264 = matches!(&Lower, b"h264" | b"x264" | b"avc1" | b"davc");
	let Hevc = matches!(&Lower, b"hevc" | b"hvc1" | b"h265" | b"x265");
	let Step = S.scale as i64;
	let mut Slot = 0i64;
	let mut Samples = Vec::new();
	let mut Raw = Vec::new();
	for &(Off, Size, Key) in &S.chunks {
		if Size > 0 && Samples.len() < 50_000_000usize {
			Samples.push(Sample { offset: Off, size: Size, dts: Slot * Step, pts: Slot * Step, key: Key });
			Raw.push(Size);
		}
		Slot += 1;
	}
	if !(h264 || Hevc) || Samples.is_empty() {
		T.samples = Samples;
		return Ok(());
	}

	let Extra = F.get(40..).unwrap_or(&[]);
	let Head = read_at(R, Samples[0].offset, (Raw[0] as usize).min(8))?;
	let Annexb = Head.starts_with(&[0, 0, 1]) || Head.starts_with(&[0, 0, 0, 1]);
	if !Annexb {
		if nal::avcc(Extra).is_ok() || nal::hvcc(Extra).is_ok() {
			T.codec = if Hevc { Codec::Hevc { config: Extra.to_vec() } } else { Codec::H264 { config: Extra.to_vec() } };
			T.samples = Samples;
		}
		return Ok(());
	}
	let FromContent = Samples.iter().all(|S| S.key);
	let mut Params = Params::default();
	let mut AnyKey = false;
	for (I, Smp) in Samples.iter_mut().enumerate() {
		let Data = read_at(R, Smp.offset, Raw[I] as usize)?;
		let Info = scan_au(&Data, Hevc, &mut Params);
		Smp.size = Info.size;
		if FromContent {
			Smp.key = Info.key;
			AnyKey |= Info.key;
		}
	}
	if FromContent && !AnyKey {
		Samples.iter_mut().for_each(|S| S.key = true);
	}
	let Made = if Hevc { hvcc_from(&Params) } else { avcc_from(&Params) };
	let Some((Config, W, h)) = Made else {
		log::warn!("AVI: no parameter sets found in the pictures");
		T.samples = Samples;
		return Ok(());
	};
	T.codec = if Hevc { Codec::Hevc { config: Config } } else { Codec::H264 { config: Config } };
	if T.width == 0 || T.height == 0 {
		(T.width, T.height) = (W, h);
	}
	if h264 {
		reorder_h264(R, &mut Samples, &Raw, Step);
	}
	T.samples = Samples;
	T.storage = Storage::AnnexB(Arc::new(AnnexB { hevc: Hevc, raw: Raw }));
	Ok(())

}

fn reorder_h264<R: Read + Seek>(R: &mut R, Samples: &mut [Sample], Raw: &[u32], Step: i64) {

	let mut SpsMap: Vec<Option<h264::Sps>> = vec![None; 32];
	let mut PpsMap: Vec<Option<h264::Pps>> = vec![None; 256];
	let (mut PrevMsb, mut PrevLsb) = (0i32, 0i32);
	let mut Pocs: Vec<(usize, i32)> = Vec::with_capacity(Samples.len());
	let mut Period = 0usize;
	let mut Started = false;
	for (I, Smp) in Samples.iter().enumerate() {
		let mut Found = None;
		let mut Want = Raw[I].min(4096usize as u32) as usize;
		loop {
			let Ok(Data) = read_at(R, Smp.offset, Want) else { return };
			for U in nal::annexb_units(&Data) {
				let Some(Ty) = h264::nal_unit_type(U) else { continue };
				match Ty {
					7 | 8 => {
						let Rbsp = nal::unescape(&U[1..]);
						let mut B = BitReader::new(&Rbsp);
						if Ty == 7 {
							if let Ok(S) = h264::sps(&mut B) {
								let Id = S.id as usize;
								SpsMap[Id] = Some(S);
							}
						} else if let Ok(P) = h264::pps(&mut B, |Id| SpsMap.get(Id as usize).and_then(|S| S.as_ref()).map_or(1, |S| S.chroma_format_idc)) {
							let Id = P.id as usize;
							PpsMap[Id] = Some(P);
						}
					}
					1 | 5 if Found.is_none() => {
						let Rbsp = nal::unescape(&U[1..U.len().min(256)]);
						let mut B = BitReader::new(&Rbsp);
						let Sh = h264::slice_header(&mut B, Ty, h264::nal_ref_idc(U), |Id| PpsMap.get(Id as usize).and_then(|P| P.as_ref()), |Id| SpsMap.get(Id as usize).and_then(|S| S.as_ref()));
						if let Ok(Sh) = Sh {
							let Sps = PpsMap[Sh.pps_id as usize].as_ref().and_then(|P| SpsMap[P.sps_id as usize].as_ref());
							Found = Sps.map(|S| (Sh, S.poc_type, S.log2_max_poc_lsb));
						}
					}
					_ => {}
				}
			}
			if Found.is_some() || Want >= Raw[I] as usize {
				break;
			}
			Want = Raw[I] as usize;
		}
		let Some((Sh, PocType, Log2Lsb)) = Found else { return };
		if PocType != 0 {
			return;
		}
		let Idr = Sh.is_idr();
		if Idr {
			Period += 1;
			(PrevMsb, PrevLsb) = (0, 0);
		} else if !Started {
			Period += 1;
		}
		Started = true;
		let MaxLsb = 1i32 << Log2Lsb;
		let Lsb = Sh.poc_lsb as i32;
		let Msb = if Lsb < PrevLsb && PrevLsb - Lsb >= MaxLsb / 2 {
			PrevMsb + MaxLsb
		} else if Lsb > PrevLsb && Lsb - PrevLsb > MaxLsb / 2 {
			PrevMsb - MaxLsb
		} else {
			PrevMsb
		};
		let Top = Msb + Lsb;
		let Poc = Top.min(Top + Sh.delta_poc_bottom);
		if Sh.nal_ref_idc != 0 {
			(PrevMsb, PrevLsb) = (Msb, Lsb);
		}
		Pocs.push((Period, Poc));
	}
	let mut Rank = vec![0usize; Samples.len()];
	let mut I = 0;
	while I < Pocs.len() {
		let mut J = I;
		while J < Pocs.len() && Pocs[J].0 == Pocs[I].0 {
			J += 1;
		}
		let mut Order: Vec<usize> = (I..J).collect();
		Order.sort_by_key(|&K| Pocs[K].1);
		for (N, &K) in Order.iter().enumerate() {
			Rank[K] = I + N;
		}
		I = J;
	}
	let Delay = Rank.iter().enumerate().map(|(K, &Rk)| K as i64 - Rk as i64).max().unwrap_or(0).max(0);
	for (K, S) in Samples.iter_mut().enumerate() {
		S.pts = Rank[K] as i64 * Step;
		S.dts = (K as i64 - Delay) * Step;
	}

}

fn build_audio(S: &Stream, T: &mut Track) {

	T.kind = Kind::Audio;
	let F = &S.format;
	let mut Tag = u16le(F, 0);
	T.channels = u16le(F, 2);
	T.sample_rate = u32le(F, 4);
	let Block = u16le(F, 12).max(1) as u32;
	let Bits = u16le(F, 14);
	let Extra = F.get(18..).map(|E| &E[..(u16le(F, 16) as usize).min(E.len())]).unwrap_or(&[]);
	if Tag == 0xFFFE && Extra.len() >= 22 {
		Tag = u16le(Extra, 8);
	}
	T.fourcc = [b'[', (Tag & 0xff) as u8, (Tag >> 8) as u8, b']'];
	T.codec = match Tag {
		1 if matches!(Bits, 8 | 16 | 24 | 32) => Codec::Pcm { bits: Bits, float: false, big_endian: false },
		3 if matches!(Bits, 32 | 64) => Codec::Pcm { bits: Bits, float: true, big_endian: false },
		0x55 => Codec::Mp3,
		0xFF | 0x00FF if !Extra.is_empty() => Codec::Aac { config: Extra.to_vec() },
		0x2000 => Codec::Ac3 { config: Vec::new() },
		_ => Codec::Other,
	};
	if matches!(T.codec, Codec::Other) {
		return;
	}
	let Pcm = matches!(T.codec, Codec::Pcm { .. });
	let (mut Tick, mut Samples) = (0i64, Vec::with_capacity(S.chunks.len()));
	let PerSample = if S.sample_size > 0 { S.sample_size } else { Block };
	for &(Off, Size, _) in &S.chunks {
		if Size == 0 || Samples.len() >= 50_000_000usize {
			continue;
		}
		Samples.push(Sample { offset: Off, size: Size, dts: Tick, pts: Tick, key: true });
		Tick += if Pcm || S.sample_size > 0 { (Size / PerSample.max(1)) as i64 * S.scale as i64 } else { S.scale as i64 };
	}
	T.timescale = S.rate;
	T.samples = Samples;

}
