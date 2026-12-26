use std::collections::HashMap;
use std::io::{BufReader, Read, Seek, SeekFrom};

use crate::mp4::{Codec, Kind, Movie, Sample, Storage, Track};
use crate::ts::{Es, Format, PmtEntry, build_tracks, finish_movie};
use crate::{Error, Result};

pub fn is_ps(Head: &[u8]) -> bool {
	Head.len() >= 4 && Head[..4] == [0, 0, 1, 0xBA]
}

fn time(B: &[u8]) -> i64 {
	(((B[0] >> 1) & 7) as i64) << 30 | (B[1] as i64) << 22 | ((B[2] >> 1) as i64) << 15 | (B[3] as i64) << 7 | (B[4] >> 1) as i64
}

pub(crate) fn pes_header(Pkt: &[u8]) -> Option<(usize, Option<i64>, Option<i64>)> {

	if Pkt.len() < 7 || Pkt[..3] != [0, 0, 1] {
		return None;
	}
	if Pkt[6] & 0xC0 == 0x80 {
		return crate::ts::pes_header(Pkt);
	}
	let mut P = 6;
	while Pkt.get(P) == Some(&0xFF) {
		P += 1;
	}
	if Pkt.get(P).is_some_and(|B| B & 0xC0 == 0x40) {
		P += 2;
	}
	let B = *Pkt.get(P)?;
	match B & 0xF0 {
		0x20 if Pkt.len() >= P + 5 => Some((P + 5, Some(time(&Pkt[P..])), Some(time(&Pkt[P..])))),
		0x30 if Pkt.len() >= P + 10 => Some((P + 10, Some(time(&Pkt[P..])), Some(time(&Pkt[P + 5..])))),
		_ => Some((P + 1, None, None)),
	}

}

fn sequence_header(B: &[u8]) -> Option<(u32, u32, bool, u8)> {

	let mut I = 0;
	while I + 12 < B.len() {
		if B[I..I + 4] == [0, 0, 1, 0xB3] {
			let W = ((B[I + 4] as u32) << 4) | (B[I + 5] >> 4) as u32;
			let h = (((B[I + 5] & 0xf) as u32) << 8) | B[I + 6] as u32;
			let Mpeg2 = B[I + 7..].windows(4).take(120).any(|X| X == [0, 0, 1, 0xB5]);
			return Some((W, h, Mpeg2, B[I + 7] & 0xf));
		}
		I += 1;
	}
	None

}

struct VideoState {
	w: u32,
	h: u32,
	mpeg2: bool,
	rate_code: u8,
	split: crate::mpeg2::Splitter,
	es_pos: u64,
	map: Vec<(u64, u64)>,
}

enum Stream {
	Audio(usize),
	Video(Box<VideoState>),
}

fn video_samples(V: &mut VideoState, Key: u16) -> (Vec<Sample>, std::sync::Arc<crate::ts::Layout>) {

	use crate::mpeg2::PicType;
	let Units = V.split.finish();
	let Times = crate::mpeg2::sample_times(&Units, V.rate_code);
	let mut Samples = Vec::with_capacity(Units.len());
	let (mut Skip, mut Raw) = (Vec::new(), Vec::new());
	for ((U, Size), (Pts, Dts)) in Units.iter().zip(Times) {
		let K = V.map.partition_point(|M| M.0 <= U.start).saturating_sub(1);
		let (Es0, Off) = V.map.get(K).copied().unwrap_or((0, 0));
		Samples.push(Sample { offset: Off, size: *Size as u32, dts: Dts, pts: Pts, key: U.coding_type == PicType::I });
		Skip.push((U.start - Es0) as u32);
		Raw.push(*Size as u32);
	}
	(Samples, std::sync::Arc::new(crate::ts::Layout { packet: 0, pid: Key, annexb: None, skip: Skip, raw: Raw }))

}

pub fn read<R: Read + Seek>(R: &mut R) -> Result<Movie> {

	let Len = R.seek(SeekFrom::End(0))?;
	R.seek(SeekFrom::Start(0))?;
	let mut Br = BufReader::with_capacity(1 << 20, R);
	let mut Pos = 0u64;
	let mut es: Vec<Es> = Vec::new();
	let mut Streams: HashMap<u16, Stream> = HashMap::new();
	let mut VideoOrder: Vec<u16> = Vec::new();
	let mut Code = [0u8; 4];
	'file: while Pos + 4 <= Len {
		if Br.read_exact(&mut Code).is_err() {
			break;
		}
		if Code[..3] != [0, 0, 1] {
			let mut W = Code;
			loop {
				let mut B = [0u8; 1];
				Pos += 1;
				if Br.read_exact(&mut B).is_err() {
					break 'file;
				}
				W = [W[1], W[2], W[3], B[0]];
				if W[..3] == [0, 0, 1] {
					Code = W;
					break;
				}
			}
		}
		let Start = Pos;
		Pos += 4;
		let Id = Code[3];
		match Id {
			0xBA => {
				let mut h = [0u8; 10];
				if Br.read_exact(&mut h[..8]).is_err() {
					break;
				}
				Pos += 8;
				if h[0] >> 6 == 1 {
					if Br.read_exact(&mut h[8..10]).is_err() {
						break;
					}
					Pos += 2;
					let Stuffing = (h[9] & 7) as i64;
					Br.seek_relative(Stuffing)?;
					Pos += Stuffing as u64;
				}
			}
			0xB9 => {}
			0xBB..=0xBF | 0xC0..=0xEF | 0xF0..=0xFF => {
				let mut L = [0u8; 2];
				if Br.read_exact(&mut L).is_err() {
					break;
				}
				let Plen = u16::from_be_bytes(L) as usize;
				Pos += 2;
				let Wanted = Id == 0xBD || (0xC0..=0xEF).contains(&Id);
				if !Wanted || Pos + Plen as u64 > Len {
					Br.seek_relative(Plen as i64)?;
					Pos += Plen as u64;
					if Pos > Len {
						break;
					}
					continue;
				}
				let mut Pkt = vec![0u8; 6 + Plen];
				Pkt[..4].copy_from_slice(&Code);
				Pkt[4..6].copy_from_slice(&L);
				Br.read_exact(&mut Pkt[6..])?;
				Pos += Plen as u64;
				let Some((Hl, Pts, Dts)) = pes_header(&Pkt) else { continue };
				let Body = Pkt.get(Hl..).unwrap_or(&[]);
				let (Key, Strip) = if Id == 0xBD {
					match Body.first() {
						Some(&Sub) if (0x80..=0x87).contains(&Sub) => (Id as u16 | (Sub as u16) << 8, 4),
						_ => continue,
					}
				} else {
					(Id as u16, 0)
				};
				if !Streams.contains_key(&Key) {
					let kind = if Id >= 0xE0 {
						VideoOrder.push(Key);
						Stream::Video(Box::new(VideoState { w: 0, h: 0, mpeg2: false, rate_code: 0, split: crate::mpeg2::Splitter::new(), es_pos: 0, map: Vec::new() }))
					} else {
						let Format = if Id == 0xBD { Format::Ac3 } else { Format::Mpa };
						es.push(Es::new(&PmtEntry { pid: Key, stype: 0, format: Format }));
						Stream::Audio(es.len() - 1)
					};
					Streams.insert(Key, kind);
				}
				match Streams.get_mut(&Key) {
					Some(Stream::Audio(I)) => es[*I].pes(Start, Pts, Dts, Body.get(Strip..).unwrap_or(&[])),
					Some(Stream::Video(V)) => {
						if V.w == 0 {
							if let Some((Sw, Sh, M2, Rc)) = sequence_header(Body) {
								(V.w, V.h, V.mpeg2, V.rate_code) = (Sw, Sh, M2, Rc);
							}
						}
						V.map.push((V.es_pos, Start));
						V.split.push(V.es_pos, Body, Pts, Dts);
						V.es_pos += Body.len() as u64;
					}
					_ => {}
				}
				continue;
			}
			_ => {}
		}
	}
	for E in &mut es {
		E.finish_unit();
	}
	let mut Tracks = build_tracks(es, 0);
	for Key in VideoOrder {
		let Some(Stream::Video(V)) = Streams.get_mut(&Key) else { continue };
		let (Samples, Layout) = video_samples(V, Key);
		Tracks.insert(
			0,
			Track {
				id: Key as u32,
				kind: Kind::Video,
				fourcc: if V.mpeg2 { *b"mpg2" } else { *b"mpg1" },
				codec: Codec::Other,
				timescale: 90000,
				width: V.w,
				height: V.h,
				rotation: 0,
				channels: 0,
				sample_rate: 0,
				samples: Samples,
				colour: None,
				default: true,
				codec_delay_ns: 0,
				discard_padding_ns: 0,
				par: None,
				storage: Storage::Ts(Layout),
				meta: Default::default(),
			},
		);
	}
	if Tracks.is_empty() {
		return Err(Error::Invalid("program stream without audio or video"));
	}
	Ok(finish_movie(Tracks))

}
