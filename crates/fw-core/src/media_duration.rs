#![forbid(unsafe_code)]

use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MediaProbe {
	pub duration_100ns: Option<u64>,
	pub width: Option<u32>,
	pub height: Option<u32>,
	pub frame_rate_milli: Option<u32>,
}

impl MediaProbe {
	pub fn is_empty(&self) -> bool {
		*self == MediaProbe::default()
	}
}

pub fn duration_100ns(path: &Path) -> Option<u64> {
	probe(path).duration_100ns
}

pub fn duration_100ns_reader<R: Read + Seek>(r: &mut R, FileLen: u64) -> Option<u64> {
	probe_reader(r, FileLen).duration_100ns
}

pub fn probe(path: &Path) -> MediaProbe {

	let Ok(mut F) = File::open(path) else { return MediaProbe::default() };
	let Ok(Md) = F.metadata() else { return MediaProbe::default() };
	probe_reader(&mut F, Md.len())

}

pub fn probe_reader<R: Read + Seek>(r: &mut R, FileLen: u64) -> MediaProbe {

	if FileLen < 16 {
		return MediaProbe::default();
	}
	let mut Head = [0u8; 16];
	if r.seek(SeekFrom::Start(0)).is_err() || r.read_exact(&mut Head).is_err() {
		return MediaProbe::default();
	}
	if Head[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
		return parse_matroska(r, FileLen);
	}
	if matches!(&Head[4..8], b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide" | b"pnot" | b"uuid") {
		return parse_isobmff(r, FileLen);
	}
	MediaProbe::default()

}

fn frame_rate_milli(Num: u128, Den: u128) -> Option<u32> {

	if Num == 0 || Den == 0 {
		return None;
	}
	let Milli = (Num + Den / 2) / Den;
	(1..=1_000_000u128).contains(&Milli).then(|| Milli as u32)

}

fn read_at<R: Read + Seek>(r: &mut R, Pos: u64, Buf: &mut [u8]) -> Option<()> {

	r.seek(SeekFrom::Start(Pos)).ok()?;
	r.read_exact(Buf).ok()

}

fn u32_at<R: Read + Seek>(r: &mut R, Pos: u64) -> Option<u32> {

	let mut B = [0u8; 4];
	read_at(r, Pos, &mut B)?;
	Some(u32::from_be_bytes(B))

}

#[inline]
fn ratio_to_ticks(Num: u128, Den: u128) -> Option<u64> {

	if Num == 0 || Den == 0 {
		return None;
	}
	let Ticks = Num / Den;
	(Ticks > 0).then(|| u64::try_from(Ticks).ok()).flatten()

}

fn read_iso_box<R: Read + Seek>(r: &mut R, Pos: u64, Limit: u64) -> Option<([u8; 4], u64, u64)> {

	if Pos.checked_add(8)? > Limit {
		return None;
	}
	r.seek(SeekFrom::Start(Pos)).ok()?;
	let mut Hdr = [0u8; 8];
	r.read_exact(&mut Hdr).ok()?;
	let Size32 = u32::from_be_bytes([Hdr[0], Hdr[1], Hdr[2], Hdr[3]]);
	let Kind = [Hdr[4], Hdr[5], Hdr[6], Hdr[7]];

	let (Payload, End) = match Size32 {
		0 => (Pos.checked_add(8)?, Limit),
		1 => {
			if Pos.checked_add(16)? > Limit {
				return None;
			}
			let mut Ext = [0u8; 8];
			r.read_exact(&mut Ext).ok()?;
			let Size64 = u64::from_be_bytes(Ext);
			if Size64 < 16 {
				return None;
			}
			let End = Pos.checked_add(Size64)?;
			(Pos.checked_add(16)?, End)
		}
		2..=7 => return None,
		N => (Pos.checked_add(8)?, Pos.checked_add(u64::from(N))?),
	};
	(End <= Limit && End > Pos && Payload <= End).then_some((Kind, Payload, End))

}

fn parse_isobmff<R: Read + Seek>(r: &mut R, FileLen: u64) -> MediaProbe {

	let mut Pos = 0u64;
	for _ in 0..128 {
		if Pos >= FileLen {
			break;
		}
		let Some((Kind, Payload, End)) = read_iso_box(r, Pos, FileLen) else { break };
		if &Kind == b"moov" {
			return parse_moov(r, Payload, End);
		}
		Pos = End;
	}
	MediaProbe::default()

}

fn find_iso_box<R: Read + Seek>(r: &mut R, Start: u64, End: u64, Want: &[u8; 4]) -> Option<(u64, u64)> {

	let mut Pos = Start;
	for _ in 0..64 {
		if Pos >= End {
			break;
		}
		let (Kind, Payload, BoxEnd) = read_iso_box(r, Pos, End)?;
		if &Kind == Want {
			return Some((Payload, BoxEnd));
		}
		Pos = BoxEnd;
	}
	None

}

fn parse_moov<R: Read + Seek>(r: &mut R, Start: u64, End: u64) -> MediaProbe {

	let mut Probe = MediaProbe::default();
	let mut Timescale: Option<u32> = None;
	let mut ZeroMvhd = false;
	let mut MehdDur: Option<u64> = None;

	let mut Pos = Start;
	for _ in 0..256 {
		if Pos >= End {
			break;
		}
		let Some((Kind, Payload, BoxEnd)) = read_iso_box(r, Pos, End) else { break };
		match &Kind {
			b"mvhd" => {
				if let Some((Ts, Dur)) = parse_mvhd(r, Payload, BoxEnd) {
					if Dur > 0 {
						Probe.duration_100ns = ratio_to_ticks(u128::from(Dur) * 10_000_000u128, u128::from(Ts));
					} else {
						Timescale = Some(Ts);
						ZeroMvhd = true;
					}
				}
			}
			b"mvex" if MehdDur.is_none() => {
				MehdDur = parse_mvex_mehd(r, Payload, BoxEnd);
			}
			b"trak" => {
				let T = parse_trak(r, Payload, BoxEnd);
				if T.is_video {
					if Probe.width.is_none() {
						Probe.width = T.width;
					}
					if Probe.height.is_none() {
						Probe.height = T.height;
					}
					if Probe.frame_rate_milli.is_none() {
						Probe.frame_rate_milli = T.frame_rate_milli;
					}
				}
			}
			_ => {}
		}
		Pos = BoxEnd;
	}
	if Probe.duration_100ns.is_none() && ZeroMvhd && let (Some(Ts), Some(Dur)) = (Timescale, MehdDur) {
		Probe.duration_100ns = ratio_to_ticks(u128::from(Dur) * 10_000_000u128, u128::from(Ts));
	}
	Probe

}

fn parse_mvhd<R: Read + Seek>(r: &mut R, Payload: u64, End: u64) -> Option<(u32, u64)> {

	let Len = End - Payload;
	if Len < 20 {
		return None;
	}
	let mut V = [0u8; 1];
	read_at(r, Payload, &mut V)?;
	let (Ts, Dur) = match V[0] {
		0 => {
			let Ts = u32_at(r, Payload + 12)?;
			let D = u32_at(r, Payload + 16)?;
			if D == u32::MAX {
				return None;
			}
			(Ts, u64::from(D))
		}
		1 => {
			if Len < 32 {
				return None;
			}
			let Ts = u32_at(r, Payload + 20)?;
			let mut B = [0u8; 8];
			read_at(r, Payload + 24, &mut B)?;
			let D = u64::from_be_bytes(B);
			if D == u64::MAX {
				return None;
			}
			(Ts, D)
		}
		_ => return None,
	};
	(Ts > 0).then_some((Ts, Dur))

}

#[derive(Default)]
struct TrackInfo {
	is_video: bool,
	width: Option<u32>,
	height: Option<u32>,
	frame_rate_milli: Option<u32>,
}

fn parse_trak<R: Read + Seek>(r: &mut R, Start: u64, End: u64) -> TrackInfo {

	let mut T = TrackInfo::default();
	let mut Pos = Start;
	for _ in 0..64 {
		if Pos >= End {
			break;
		}
		let Some((Kind, Payload, BoxEnd)) = read_iso_box(r, Pos, End) else { break };
		match &Kind {
			b"tkhd" if BoxEnd - Payload >= 8 => {
				T.width = u32_at(r, BoxEnd - 8).map(|V| V >> 16).filter(|&V| V > 0);
				T.height = u32_at(r, BoxEnd - 4).map(|V| V >> 16).filter(|&V| V > 0);
			}
			b"mdia" => parse_mdia(r, Payload, BoxEnd, &mut T),
			_ => {}
		}
		Pos = BoxEnd;
	}
	T

}

fn parse_mdia<R: Read + Seek>(r: &mut R, Start: u64, End: u64, T: &mut TrackInfo) {

	let mut Timescale: Option<u32> = None;
	let mut FirstDelta: Option<u32> = None;
	let mut Pos = Start;
	for _ in 0..64 {
		if Pos >= End {
			break;
		}
		let Some((Kind, Payload, BoxEnd)) = read_iso_box(r, Pos, End) else { break };
		match &Kind {
			b"hdlr" if BoxEnd - Payload >= 12 => {
				let mut H = [0u8; 4];
				if read_at(r, Payload + 8, &mut H).is_some() {
					T.is_video = &H == b"vide";
				}
			}
			b"mdhd" => Timescale = parse_mdhd_timescale(r, Payload, BoxEnd),
			b"minf" => FirstDelta = parse_minf_first_delta(r, Payload, BoxEnd),
			_ => {}
		}
		Pos = BoxEnd;
	}
	if let (Some(Ts), Some(Delta)) = (Timescale, FirstDelta) {
		T.frame_rate_milli = frame_rate_milli(u128::from(Ts) * 1000, u128::from(Delta));
	}

}

fn parse_mdhd_timescale<R: Read + Seek>(r: &mut R, Payload: u64, End: u64) -> Option<u32> {

	let Len = End - Payload;
	let mut V = [0u8; 1];
	read_at(r, Payload, &mut V)?;
	let Ts = match V[0] {
		0 if Len >= 16 => u32_at(r, Payload + 12)?,
		1 if Len >= 24 => u32_at(r, Payload + 20)?,
		_ => return None,
	};
	(Ts > 0).then_some(Ts)

}

fn parse_minf_first_delta<R: Read + Seek>(r: &mut R, Start: u64, End: u64) -> Option<u32> {

	let (Stbl, StblEnd) = find_iso_box(r, Start, End, b"stbl")?;
	let (Stts, SttsEnd) = find_iso_box(r, Stbl, StblEnd, b"stts")?;
	if SttsEnd - Stts < 16 || u32_at(r, Stts + 4)? == 0 {
		return None;
	}
	let Delta = u32_at(r, Stts + 12)?;
	(Delta > 0).then_some(Delta)

}

fn parse_mvex_mehd<R: Read + Seek>(r: &mut R, Start: u64, End: u64) -> Option<u64> {

	let mut Pos = Start;
	for _ in 0..64 {
		if Pos >= End {
			break;
		}
		let (Kind, Payload, BoxEnd) = read_iso_box(r, Pos, End)?;
		if &Kind == b"mehd" {
			let Len = BoxEnd - Payload;
			if Len < 8 {
				return None;
			}
			r.seek(SeekFrom::Start(Payload)).ok()?;
			let mut Hdr = [0u8; 4];
			r.read_exact(&mut Hdr).ok()?;
			return match Hdr[0] {
				0 => {
					let mut D = [0u8; 4];
					r.read_exact(&mut D).ok()?;
					let V = u32::from_be_bytes(D);
					(V > 0 && V != u32::MAX).then_some(u64::from(V))
				}
				1 if Len >= 12 => {
					let mut D = [0u8; 8];
					r.read_exact(&mut D).ok()?;
					let V = u64::from_be_bytes(D);
					(V > 0 && V != u64::MAX).then_some(V)
				}
				_ => None,
			};
		}
		Pos = BoxEnd;
	}
	None

}

const EBML_ID_HEADER: u32 = 0x1A45_DFA3;
const EBML_ID_SEGMENT: u32 = 0x1853_8067;
const EBML_ID_INFO: u32 = 0x1549_A966;
const EBML_ID_TIMESTAMP_SCALE: u32 = 0x2AD7_B1;
const EBML_ID_DURATION: u32 = 0x4489;
const EBML_ID_CLUSTER: u32 = 0x1F43_B675;
const EBML_ID_TRACKS: u32 = 0x1654_AE6B;
const EBML_ID_TRACK_ENTRY: u32 = 0xAE;
const EBML_ID_TRACK_TYPE: u32 = 0x83;
const EBML_ID_DEFAULT_DURATION: u32 = 0x23E3_83;
const EBML_ID_VIDEO: u32 = 0xE0;
const EBML_ID_PIXEL_WIDTH: u32 = 0xB0;
const EBML_ID_PIXEL_HEIGHT: u32 = 0xBA;

fn read_ebml_id<R: Read>(r: &mut R) -> Option<(u32, u64)> {

	let mut B0 = [0u8; 1];
	r.read_exact(&mut B0).ok()?;
	let Lz = B0[0].leading_zeros() as usize;
	if B0[0] == 0 || Lz > 3 {
		return None;
	}
	let mut Id = u32::from(B0[0]);
	if Lz > 0 {
		let mut Rest = [0u8; 3];
		r.read_exact(&mut Rest[..Lz]).ok()?;
		for &B in &Rest[..Lz] {
			Id = (Id << 8) | u32::from(B);
		}
	}
	Some((Id, (Lz + 1) as u64))

}

fn read_ebml_size<R: Read>(r: &mut R) -> Option<(Option<u64>, u64)> {

	let mut B0 = [0u8; 1];
	r.read_exact(&mut B0).ok()?;
	if B0[0] == 0 {
		return None;
	}
	let Lz = B0[0].leading_zeros() as usize;
	let Len = Lz + 1;
	let mut Val = u64::from(B0[0] & (0x7Fu8 >> Lz));
	if Lz > 0 {
		let mut Rest = [0u8; 7];
		r.read_exact(&mut Rest[..Lz]).ok()?;
		for &B in &Rest[..Lz] {
			Val = (Val << 8) | u64::from(B);
		}
	}
	let AllOnes = (1u64 << (7 * Len)) - 1;
	Some(((Val != AllOnes).then_some(Val), Len as u64))

}

fn read_ebml_uint<R: Read>(r: &mut R, Size: u64) -> Option<u64> {

	if Size > 8 {
		return None;
	}
	let mut Buf = [0u8; 8];
	let N = Size as usize;
	if N > 0 {
		r.read_exact(&mut Buf[..N]).ok()?;
	}
	Some(Buf[..N].iter().fold(0u64, |Acc, &B| (Acc << 8) | u64::from(B)))

}

fn read_ebml_float<R: Read>(r: &mut R, Size: u64) -> Option<f64> {
	match Size {
		4 => {
			let mut B = [0u8; 4];
			r.read_exact(&mut B).ok()?;
			Some(f64::from(f32::from_be_bytes(B)))
		}
		8 => {
			let mut B = [0u8; 8];
			r.read_exact(&mut B).ok()?;
			Some(f64::from_be_bytes(B))
		}
		_ => None,
	}
}

fn ebml_elem_at<R: Read + Seek>(r: &mut R, Pos: u64, Limit: u64) -> Option<(u32, u64, u64)> {

	if Pos >= Limit {
		return None;
	}
	r.seek(SeekFrom::Start(Pos)).ok()?;
	let (Id, Il) = read_ebml_id(r)?;
	let (SzOpt, Sl) = read_ebml_size(r)?;
	let Data = Pos.checked_add(Il)?.checked_add(Sl)?;
	let ElemEnd = Data.checked_add(SzOpt?)?;
	(Data <= Limit && ElemEnd <= Limit && ElemEnd > Pos).then_some((Id, Data, ElemEnd))

}

fn ebml_uint_at<R: Read + Seek>(r: &mut R, Data: u64, ElemEnd: u64) -> Option<u64> {

	r.seek(SeekFrom::Start(Data)).ok()?;
	read_ebml_uint(r, ElemEnd - Data)

}

fn parse_matroska<R: Read + Seek>(r: &mut R, FileLen: u64) -> MediaProbe {

	let mut Probe = MediaProbe::default();
	if r.seek(SeekFrom::Start(0)).is_err() {
		return Probe;
	}
	let Some((Id, Il)) = read_ebml_id(r) else { return Probe };
	if Id != EBML_ID_HEADER {
		return Probe;
	}
	let Some((Sz, Sl)) = read_ebml_size(r) else { return Probe };
	let Some(mut Pos) = Il.checked_add(Sl).and_then(|P| Sz.and_then(|Sz| P.checked_add(Sz))) else { return Probe };

	let mut SegStart = None;
	let mut SegEnd = FileLen;
	for _ in 0..8 {
		if Pos >= FileLen {
			break;
		}
		if r.seek(SeekFrom::Start(Pos)).is_err() {
			return Probe;
		}
		let Some((Id, Il)) = read_ebml_id(r) else { return Probe };
		let Some((SzOpt, Sl)) = read_ebml_size(r) else { return Probe };
		let Some(Data) = Pos.checked_add(Il).and_then(|P| P.checked_add(Sl)) else { return Probe };
		if Data > FileLen {
			return Probe;
		}
		if Id == EBML_ID_SEGMENT {
			SegStart = Some(Data);
			if let Some(Sz) = SzOpt {
				SegEnd = Data.saturating_add(Sz).min(FileLen);
			}
			break;
		}
		let Some(Next) = SzOpt.and_then(|Sz| Data.checked_add(Sz)) else { return Probe };
		Pos = Next;
	}

	let Some(mut Pos) = SegStart else { return Probe };
	for _ in 0..64 {
		if Pos >= SegEnd {
			break;
		}
		let Some((Id, Data, ElemEnd)) = ebml_elem_at(r, Pos, SegEnd) else { break };
		if Id == EBML_ID_CLUSTER {
			break;
		}
		match Id {
			EBML_ID_INFO if Probe.duration_100ns.is_none() => {
				let Sz = ElemEnd - Data;
				Probe.duration_100ns = if Sz <= 256 * 1024 {
					let mut Buf = vec![0u8; Sz as usize];
					read_at(r, Data, &mut Buf).and_then(|()| parse_mkv_info(&mut Cursor::new(Buf.as_slice()), 0, Sz))
				} else {
					parse_mkv_info(r, Data, ElemEnd)
				};
			}
			EBML_ID_TRACKS if Probe.width.is_none() && Probe.height.is_none() && Probe.frame_rate_milli.is_none() => {
				let (W, H, Fps) = parse_mkv_tracks(r, Data, ElemEnd);
				Probe.width = W;
				Probe.height = H;
				Probe.frame_rate_milli = Fps;
			}
			_ => {}
		}
		if Probe.duration_100ns.is_some() && Probe.width.is_some() && Probe.height.is_some() && Probe.frame_rate_milli.is_some() {
			break;
		}
		Pos = ElemEnd;
	}
	Probe

}

fn parse_mkv_tracks<R: Read + Seek>(r: &mut R, Start: u64, End: u64) -> (Option<u32>, Option<u32>, Option<u32>) {

	let mut Pos = Start;
	for _ in 0..64 {
		let Some((Id, Data, ElemEnd)) = ebml_elem_at(r, Pos, End) else { break };
		if Id == EBML_ID_TRACK_ENTRY && let Some(Found) = parse_mkv_track(r, Data, ElemEnd) {
			return Found;
		}
		Pos = ElemEnd;
	}
	(None, None, None)

}

fn parse_mkv_track<R: Read + Seek>(r: &mut R, Start: u64, End: u64) -> Option<(Option<u32>, Option<u32>, Option<u32>)> {

	let mut TrackType: Option<u64> = None;
	let mut DefaultDuration: Option<u64> = None;
	let mut Width: Option<u32> = None;
	let mut Height: Option<u32> = None;
	let mut HasVideo = false;
	let mut Pos = Start;
	for _ in 0..128 {
		let Some((Id, Data, ElemEnd)) = ebml_elem_at(r, Pos, End) else { break };
		match Id {
			EBML_ID_TRACK_TYPE => TrackType = ebml_uint_at(r, Data, ElemEnd),
			EBML_ID_DEFAULT_DURATION => DefaultDuration = ebml_uint_at(r, Data, ElemEnd),
			EBML_ID_VIDEO => {
				HasVideo = true;
				let mut Vpos = Data;
				for _ in 0..64 {
					let Some((Vid, Vdata, Vend)) = ebml_elem_at(r, Vpos, ElemEnd) else { break };
					let Px = ebml_uint_at(r, Vdata, Vend).and_then(|V| u32::try_from(V).ok()).filter(|&V| V > 0);
					match Vid {
						EBML_ID_PIXEL_WIDTH => Width = Px,
						EBML_ID_PIXEL_HEIGHT => Height = Px,
						_ => {}
					}
					Vpos = Vend;
				}
			}
			_ => {}
		}
		Pos = ElemEnd;
	}
	if TrackType != Some(1) && !(TrackType.is_none() && HasVideo) {
		return None;
	}
	let Fps = DefaultDuration.and_then(|Ns| frame_rate_milli(1_000_000_000_000, u128::from(Ns)));
	Some((Width, Height, Fps))

}

fn parse_mkv_info<R: Read + Seek>(r: &mut R, Start: u64, End: u64) -> Option<u64> {

	let mut Scale: u64 = 1_000_000;
	let mut Duration: Option<f64> = None;
	let mut Pos = Start;

	for _ in 0..256 {
		if Pos >= End {
			break;
		}
		r.seek(SeekFrom::Start(Pos)).ok()?;
		let (Id, Il) = read_ebml_id(r)?;
		let (SzOpt, Sl) = read_ebml_size(r)?;
		let Data = Pos.checked_add(Il)?.checked_add(Sl)?;
		let ElemEnd = Data.checked_add(SzOpt?)?;
		if ElemEnd > End || ElemEnd <= Pos {
			break;
		}
		match Id {
			EBML_ID_TIMESTAMP_SCALE => Scale = read_ebml_uint(r, ElemEnd - Data)?,
			EBML_ID_DURATION => Duration = read_ebml_float(r, ElemEnd - Data),
			_ => {}
		}
		Pos = ElemEnd;
	}

	let Dur = Duration?;
	if !Dur.is_finite() || Dur <= 0.0 || Scale == 0 {
		return None;
	}
	let Ticks = (Dur * (Scale as f64) / 100.0).round();
	(Ticks.is_finite() && Ticks > 0.0 && Ticks < u64::MAX as f64).then_some(Ticks as u64)

}

#[cfg(test)]
mod tests {
	use std::io::Cursor;

	use super::{
		EBML_ID_CLUSTER, EBML_ID_DEFAULT_DURATION, EBML_ID_DURATION, EBML_ID_HEADER, EBML_ID_INFO, EBML_ID_PIXEL_HEIGHT,
		EBML_ID_PIXEL_WIDTH, EBML_ID_SEGMENT, EBML_ID_TIMESTAMP_SCALE, EBML_ID_TRACKS, EBML_ID_TRACK_ENTRY, EBML_ID_TRACK_TYPE,
		EBML_ID_VIDEO, MediaProbe, duration_100ns_reader, probe_reader,
	};

	fn parse(Bytes: &[u8]) -> Option<u64> {

		let mut Cur = Cursor::new(Bytes);
		duration_100ns_reader(&mut Cur, Bytes.len() as u64)

	}

	fn probe_of(Bytes: &[u8]) -> MediaProbe {

		let mut Cur = Cursor::new(Bytes);
		probe_reader(&mut Cur, Bytes.len() as u64)

	}

	fn iso_box(Kind: &[u8; 4], Payload: &[u8]) -> Vec<u8> {

		let mut Out = Vec::with_capacity(8 + Payload.len());
		Out.extend_from_slice(&((8 + Payload.len()) as u32).to_be_bytes());
		Out.extend_from_slice(Kind);
		Out.extend_from_slice(Payload);
		Out

	}

	fn iso_box64(Kind: &[u8; 4], Payload: &[u8]) -> Vec<u8> {

		let mut Out = Vec::with_capacity(16 + Payload.len());
		Out.extend_from_slice(&1u32.to_be_bytes());
		Out.extend_from_slice(Kind);
		Out.extend_from_slice(&((16 + Payload.len()) as u64).to_be_bytes());
		Out.extend_from_slice(Payload);
		Out

	}

	fn mvhd_v0(Timescale: u32, Duration: u32) -> Vec<u8> {

		let mut P = vec![0u8; 20];
		P[12..16].copy_from_slice(&Timescale.to_be_bytes());
		P[16..20].copy_from_slice(&Duration.to_be_bytes());
		iso_box(b"mvhd", &P)

	}

	fn mvhd_v1(Timescale: u32, Duration: u64) -> Vec<u8> {

		let mut P = vec![0u8; 32];
		P[0] = 1;
		P[20..24].copy_from_slice(&Timescale.to_be_bytes());
		P[24..32].copy_from_slice(&Duration.to_be_bytes());
		iso_box(b"mvhd", &P)

	}

	fn ebml_elem(Id: u32, Payload: &[u8]) -> Vec<u8> {

		let mut Out = Vec::new();
		let IdBytes = Id.to_be_bytes();
		let Start = IdBytes.iter().position(|&B| B != 0).unwrap_or(3);
		Out.extend_from_slice(&IdBytes[Start..]);
		let Sz = Payload.len() as u64;
		if Sz < 0x7F {
			Out.push((0x80 | Sz) as u8);
		} else {
			Out.push((0x40 | ((Sz >> 8) & 0x3F)) as u8);
			Out.push((Sz & 0xFF) as u8);
		}
		Out.extend_from_slice(Payload);
		Out

	}

	fn mkv_file(SegChildren: &[Vec<u8>]) -> Vec<u8> {

		let mut Body = Vec::new();
		for C in SegChildren {
			Body.extend_from_slice(C);
		}
		let mut Out = ebml_elem(EBML_ID_HEADER, &[0x42, 0x86, 0x81, 0x01]);
		Out.extend_from_slice(&ebml_elem(EBML_ID_SEGMENT, &Body));
		Out

	}

	#[test]
	fn isobmff_v0_v1_trailing_moov_mehd_and_unknown_sentinels() {

		let mut Mp4 = iso_box(b"ftyp", b"isom\0\0\0\0");
		Mp4.extend_from_slice(&iso_box(b"moov", &mvhd_v0(1_000, 90_000)));
		assert_eq!(parse(&Mp4), Some(900_000_000));

		let mut Mov = iso_box(b"ftyp", b"qt  \0\0\0\0");
		Mov.extend_from_slice(&iso_box64(b"mdat", &[0xAA; 64]));
		Mov.extend_from_slice(&iso_box(b"moov", &mvhd_v1(48_000, 48_000 * 5_000)));
		assert_eq!(parse(&Mov), Some(5_000 * 10_000_000));

		let mut MehdP = vec![0u8; 8];
		MehdP[4..8].copy_from_slice(&12_500u32.to_be_bytes());
		let mut MoovP = mvhd_v0(1_000, 0);
		MoovP.extend_from_slice(&iso_box(b"mvex", &iso_box(b"mehd", &MehdP)));
		let mut Fmp4 = iso_box(b"ftyp", b"iso5\0\0\0\0");
		Fmp4.extend_from_slice(&iso_box(b"moov", &MoovP));
		assert_eq!(parse(&Fmp4), Some(125_000_000));

		let mut Unk = iso_box(b"ftyp", b"isom\0\0\0\0");
		Unk.extend_from_slice(&iso_box(b"moov", &mvhd_v0(1_000, u32::MAX)));
		assert_eq!(parse(&Unk), None);
		let mut Unk64 = iso_box(b"ftyp", b"isom\0\0\0\0");
		Unk64.extend_from_slice(&iso_box(b"moov", &mvhd_v1(1_000, u64::MAX)));
		assert_eq!(parse(&Unk64), None);

	}

	#[test]
	fn matroska_f64_f32_custom_scale_and_cluster_bailout() {

		let mut Info = ebml_elem(EBML_ID_TIMESTAMP_SCALE, &500_000u32.to_be_bytes()[1..]);
		Info.extend_from_slice(&ebml_elem(EBML_ID_DURATION, &12_000.0f64.to_be_bytes()));
		let Mkv = mkv_file(&[ebml_elem(EBML_ID_INFO, &Info)]);
		assert_eq!(parse(&Mkv), Some(60_000_000));

		let Webm = mkv_file(&[ebml_elem(EBML_ID_INFO, &ebml_elem(EBML_ID_DURATION, &3_500.0f32.to_be_bytes()))]);
		assert_eq!(parse(&Webm), Some(35_000_000));

		let AfterCluster = mkv_file(&[
			ebml_elem(EBML_ID_CLUSTER, &[0u8; 16]),
			ebml_elem(EBML_ID_INFO, &ebml_elem(EBML_ID_DURATION, &5_000.0f64.to_be_bytes())),
		]);
		assert_eq!(parse(&AfterCluster), None);

	}

	#[test]
	fn non_target_containers_and_corrupt_inputs_return_none() {

		assert_eq!(parse(&[]), None);
		assert_eq!(parse(&[0u8; 64]), None);
		assert_eq!(parse(b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0"), None);
		assert_eq!(parse(b"fLaC\0\0\0\x220123456789012345678901234567890123"), None);
		let mut LoopBox = iso_box(b"ftyp", b"isom\0\0\0\0");
		LoopBox.extend_from_slice(&[0, 0, 0, 0, b'f', b'r', b'e', b'e']);
		assert_eq!(parse(&LoopBox), None);
		let mut Bad = iso_box(b"ftyp", b"isom\0\0\0\0");
		Bad.extend_from_slice(&[0, 0, 0, 4, b'm', b'o', b'o', b'v']);
		assert_eq!(parse(&Bad), None);

	}

	fn tkhd(Width: u32, Height: u32) -> Vec<u8> {

		let mut P = vec![0u8; 84];
		P[76..80].copy_from_slice(&(Width << 16).to_be_bytes());
		P[80..84].copy_from_slice(&(Height << 16).to_be_bytes());
		iso_box(b"tkhd", &P)

	}

	fn trak(Handler: &[u8; 4], Width: u32, Height: u32, Timescale: u32, Delta: u32) -> Vec<u8> {

		let mut HdlrP = vec![0u8; 24];
		HdlrP[8..12].copy_from_slice(Handler);
		let mut MdhdP = vec![0u8; 24];
		MdhdP[12..16].copy_from_slice(&Timescale.to_be_bytes());
		let mut SttsP = vec![0u8; 16];
		SttsP[4..8].copy_from_slice(&1u32.to_be_bytes());
		SttsP[8..12].copy_from_slice(&100u32.to_be_bytes());
		SttsP[12..16].copy_from_slice(&Delta.to_be_bytes());
		let Stbl = iso_box(b"stbl", &iso_box(b"stts", &SttsP));
		let mut MdiaP = iso_box(b"hdlr", &HdlrP);
		MdiaP.extend_from_slice(&iso_box(b"mdhd", &MdhdP));
		MdiaP.extend_from_slice(&iso_box(b"minf", &Stbl));
		let mut TrakP = tkhd(Width, Height);
		TrakP.extend_from_slice(&iso_box(b"mdia", &MdiaP));
		iso_box(b"trak", &TrakP)

	}

	fn ebml_uint_elem(Id: u32, Value: u64) -> Vec<u8> {

		let Bytes = Value.to_be_bytes();
		let Start = Bytes.iter().position(|&B| B != 0).unwrap_or(7);
		ebml_elem(Id, &Bytes[Start..])

	}

	#[test]
	fn isobmff_probe_reads_the_video_tracks_size_and_rate() {

		let mut MoovP = mvhd_v0(1_000, 90_000);
		MoovP.extend_from_slice(&trak(b"soun", 0, 0, 48_000, 1_024));
		MoovP.extend_from_slice(&trak(b"vide", 1_920, 1_080, 30_000, 1_001));
		let mut Mp4 = iso_box(b"ftyp", b"isom\0\0\0\0");
		Mp4.extend_from_slice(&iso_box(b"moov", &MoovP));
		assert_eq!(
			probe_of(&Mp4),
			MediaProbe { duration_100ns: Some(900_000_000), width: Some(1_920), height: Some(1_080), frame_rate_milli: Some(29_970) }
		);

		let mut MoovP = mvhd_v0(1_000, 5_000);
		MoovP.extend_from_slice(&trak(b"vide", 0, 0, 25, 0));
		let mut Bad = iso_box(b"ftyp", b"isom\0\0\0\0");
		Bad.extend_from_slice(&iso_box(b"moov", &MoovP));
		assert_eq!(probe_of(&Bad), MediaProbe { duration_100ns: Some(50_000_000), ..MediaProbe::default() });

		assert_eq!(probe_of(&Mp4[..Mp4.len() / 2]), MediaProbe::default());
		assert_eq!(probe_of(&[0u8; 64]), MediaProbe::default());

	}

	#[test]
	fn matroska_probe_reads_the_video_tracks_size_and_rate() {

		let Audio = ebml_elem(EBML_ID_TRACK_ENTRY, &ebml_uint_elem(EBML_ID_TRACK_TYPE, 2));
		let mut VideoP = ebml_uint_elem(EBML_ID_TRACK_TYPE, 1);
		VideoP.extend_from_slice(&ebml_uint_elem(EBML_ID_DEFAULT_DURATION, 33_333_333));
		let mut VideoElemP = ebml_uint_elem(EBML_ID_PIXEL_WIDTH, 1_280);
		VideoElemP.extend_from_slice(&ebml_uint_elem(EBML_ID_PIXEL_HEIGHT, 720));
		VideoP.extend_from_slice(&ebml_elem(EBML_ID_VIDEO, &VideoElemP));
		let mut TracksP = Audio;
		TracksP.extend_from_slice(&ebml_elem(EBML_ID_TRACK_ENTRY, &VideoP));
		let Info = ebml_elem(EBML_ID_INFO, &ebml_elem(EBML_ID_DURATION, &5_000.0f64.to_be_bytes()));
		let Mkv = mkv_file(&[Info.clone(), ebml_elem(EBML_ID_TRACKS, &TracksP)]);
		assert_eq!(
			probe_of(&Mkv),
			MediaProbe { duration_100ns: Some(50_000_000), width: Some(1_280), height: Some(720), frame_rate_milli: Some(30_000) }
		);

		let Behind = mkv_file(&[Info, ebml_elem(EBML_ID_CLUSTER, &[0u8; 16]), ebml_elem(EBML_ID_TRACKS, &TracksP)]);
		assert_eq!(probe_of(&Behind), MediaProbe { duration_100ns: Some(50_000_000), ..MediaProbe::default() });

		assert_eq!(probe_of(&Mkv[..Mkv.len() / 2]).width, None);

	}
}
