use std::collections::VecDeque;
use std::fs::File;
use std::path::Path;

use windows::Win32::Graphics::Direct3D11::{D3D11_DECODER_PROFILE_MPEG2_VLD, D3D11_DECODER_PROFILE_MPEG2and1_VLD};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::core::GUID;

use crate::d3d11::{Gpu, HwDecoder, Planes};
use crate::decoder::{Frame, StreamInfo};
use crate::dxva::{self};
use crate::dxva_mpeg2::{self, PicInfo};
use crate::mp4::Track;
use crate::mpeg2::{self, Matrices, PicType, Picture, Sequence};
use crate::{Error, Result};

struct Out {
	surface: usize,
	pts: i64,
}

pub struct Mpeg2Decoder {
	file: File,
	track: Track,
	gpu: Gpu,
	hw: Option<HwDecoder>,
	hw_key: (u32, u32),
	seq: Option<Sequence>,
	matrices: Matrices,
	closed_gop: bool,
	older: Option<(usize, i64)>,
	newer: Option<(usize, i64)>,
	users: [u32; 8usize],
	held: Option<usize>,
	ready: VecDeque<Out>,
	units: VecDeque<(Vec<u8>, i64)>,
	next_sample: usize,
	flushed: bool,
	counter: i32,
	info: StreamInfo,
	buf: Vec<u8>,
}

fn profiles(Mpeg2: bool) -> [GUID; 2] {
	if Mpeg2 { [D3D11_DECODER_PROFILE_MPEG2_VLD, D3D11_DECODER_PROFILE_MPEG2and1_VLD] } else { [D3D11_DECODER_PROFILE_MPEG2and1_VLD, D3D11_DECODER_PROFILE_MPEG2_VLD] }
}

fn find_sequence(D: &[u8]) -> Option<Sequence> {

	let Codes: Vec<(usize, u8)> = mpeg2::start_codes(D).collect();
	for (N, &(P, C)) in Codes.iter().enumerate() {
		if C == mpeg2::SEQUENCE_HEADER {
			let End = Codes.get(N + 1).map_or(D.len(), |X| X.0);
			let Ext = Codes.get(N + 1).filter(|X| X.1 == mpeg2::EXTENSION).map(|X| {
				let E = Codes.get(N + 2).map_or(D.len(), |Y| Y.0);
				&D[X.0 + 4..E]
			});
			return mpeg2::parse_sequence(&D[P + 3..End], Ext).ok();
		}
	}
	None

}

impl Mpeg2Decoder {
	pub fn open(path: &Path) -> Result<Self> {

		let mut file = File::open(path)?;
		let Movie = crate::container::read(&mut file)?;
		let track = Movie.video().ok_or(Error::Invalid("no video track"))?.clone();
		if &track.fourcc != b"mpg2" && &track.fourcc != b"mpg1" {
			return Err(Error::Unsupported("not an MPEG-1 / MPEG-2 video track"));
		}
		if track.samples.is_empty() {
			return Err(Error::Unsupported("MPEG video track without samples"));
		}
		let mut Seq = None;
		let mut Buf = Vec::new();
		for I in 0..track.samples.len().min(30) {
			track.read_sample(&mut file, I, &mut Buf)?;
			if let Some(S) = find_sequence(&Buf) {
				Seq = Some(S);
				break;
			}
		}
		let Seq = Seq.ok_or(Error::Invalid("no MPEG sequence header in the first samples"))?;
		check_supported(&Seq)?;
		let mut Last = Error::Gpu("no decoder profile".into());
		let mut gpu = None;
		for P in profiles(Seq.mpeg2) {
			match Gpu::open(&P, DXGI_FORMAT_NV12) {
				Ok(G) => {
					gpu = Some((G, P));
					break;
				}
				Err(E) => Last = E,
			}
		}
		let (gpu, _) = gpu.ok_or(Last)?;
		let Dar = match (Seq.mpeg2, Seq.aspect_code) {
			(true, 2) => (4, 3),
			(true, 3) => (16, 9),
			(true, 4) => (221, 100),
			_ => (0, 0),
		};
		let Sar = if Dar.0 == 0 { (0, 0) } else { (Dar.0 * Seq.height, Dar.1 * Seq.width) };
		let mut Vui = crate::hevc::Vui::default();
		Vui.matrix_coefficients = if Seq.height >= 720 { 1 } else { 6 };
		let Info = StreamInfo {
			width: Seq.width,
			height: Seq.height,
			bit_depth: 8,
			frame_count: track.samples.len(),
			frame_rate: if Seq.frame_rate() > 0.0 { Seq.frame_rate() } else { track.frame_rate() },
			timescale: track.timescale,
			rotation: 0,
			display: crate::decoder::display_size(Seq.width, Seq.height, track.par, Sar),
			vui: Vui,
		};
		Ok(Self {
			file,
			track,
			gpu,
			hw: None,
			hw_key: (0, 0),
			matrices: Seq.matrices.clone(),
			seq: Some(Seq),
			closed_gop: false,
			older: None,
			newer: None,
			users: [0; 8usize],
			held: None,
			ready: VecDeque::new(),
			units: VecDeque::new(),
			next_sample: 0,
			flushed: false,
			counter: 0,
			info: Info,
			buf: Vec::new(),
		})

	}

	pub fn info(&self) -> &StreamInfo {
		&self.info
	}

	pub fn gpu(&self) -> &Gpu {
		&self.gpu
	}

	pub fn track(&self) -> &Track {
		&self.track
	}

	pub fn adapter(&self) -> &str {
		&self.gpu.adapter_name
	}

	pub fn config_bitstream_raw(&self) -> Option<u32> {
		self.hw.as_ref().map(|H| H.config_bitstream_raw)
	}

	pub fn wait_idle(&self) -> Result<()> {
		self.gpu.wait_idle()
	}

	pub fn read_back(&mut self, F: &Frame) -> Result<Planes> {

		let Hw = self.hw.as_mut().ok_or(Error::Invalid("no decoder"))?;
		Hw.read_back(&self.gpu, F.index as usize, (F.width, F.height), F.crop)

	}

	pub fn seek_to_sample(&mut self, I: usize) {

		self.older = None;
		self.newer = None;
		self.users = [0; 8usize];
		self.held = None;
		self.ready.clear();
		self.units.clear();
		self.flushed = false;
		self.next_sample = I.min(self.track.samples.len());

	}

	fn release(&mut self, Surface: usize) {
		self.users[Surface] = self.users[Surface].saturating_sub(1);
	}

	pub fn next_frame(&mut self) -> Result<Option<Frame>> {

		if let Some(S) = self.held.take() {
			self.release(S);
		}
		loop {
			if let Some(O) = self.ready.pop_front() {
				self.held = Some(O.surface);
				let Hw = self.hw.as_ref().ok_or(Error::Invalid("frame without decoder"))?;
				self.counter += 1;
				let (W, H) = self.seq.as_ref().map_or((0, 0), |S| (S.width, S.height));
				return Ok(Some(Frame { index: O.surface as u32, texture: Hw.texture.clone(), poc: self.counter - 1, pts: O.pts, width: W, height: H, crop: (0, 0, 0, 0), bit_depth: 8 }));
			}
			if let Some((Data, Pts)) = self.units.pop_front() {
				self.decode(&Data, Pts)?;
				continue;
			}
			if self.next_sample < self.track.samples.len() {
				let I = self.next_sample;
				self.next_sample += 1;
				let Pts = self.track.samples[I].pts;
				self.track.read_sample(&mut self.file, I, &mut self.buf)?;
				for (A, B) in mpeg2::split_units(&self.buf) {
					self.units.push_back((self.buf[A..B].to_vec(), Pts));
				}
				continue;
			}
			if !self.flushed {
				self.flushed = true;
				if let Some((S, Pts)) = self.newer {
					self.users[S] += 1;
					self.ready.push_back(Out { surface: S, pts: Pts });
					continue;
				}
			}
			return Ok(None);
		}

	}

	fn alloc(&mut self) -> Result<usize> {

		let N = self.hw.as_ref().map_or(0, |H| H.surfaces()).min(8usize);
		(0..N).find(|&S| self.users[S] == 0).ok_or(Error::Invalid("no free surface"))

	}

	fn init(&mut self, Seq: &Sequence) -> Result<()> {

		let mut Last = Error::Gpu("no decoder profile".into());
		for P in profiles(Seq.mpeg2) {
			match HwDecoder::with_alignment(&self.gpu, &P, DXGI_FORMAT_NV12, Seq.width, Seq.height, 8usize, 32, 1) {
				Ok(Hw) => {
					log::debug!("MPEG-2 decoder on {}: {}x{}, ConfigBitstreamRaw {}", self.gpu.adapter_name, Seq.width, Seq.height, Hw.config_bitstream_raw);
					self.hw = Some(Hw);
					self.hw_key = (Seq.width, Seq.height);
					self.users = [0; 8usize];
					self.older = None;
					self.newer = None;
					return Ok(());
				}
				Err(E) => Last = E,
			}
		}
		Err(Last)

	}

	fn decode(&mut self, D: &[u8], Pts: i64) -> Result<()> {

		let Codes: Vec<(usize, u8)> = mpeg2::start_codes(D).collect();
		let mut Pic: Option<(Picture, usize)> = None;
		for (N, &(P, C)) in Codes.iter().enumerate() {
			let End = Codes.get(N + 1).map_or(D.len(), |X| X.0);
			let Body = &D[(P + 4).min(End)..End];
			match C {
				mpeg2::SEQUENCE_HEADER => {
					let Ext = Codes.get(N + 1).filter(|X| X.1 == mpeg2::EXTENSION).map(|X| {
						let E = Codes.get(N + 2).map_or(D.len(), |Y| Y.0);
						&D[X.0 + 4..E]
					});
					let S = mpeg2::parse_sequence(&D[P + 3..End], Ext)?;
					check_supported(&S)?;
					self.matrices = S.matrices.clone();
					let Changed = self.hw.is_none() || self.hw_key != (S.width, S.height);
					if Changed {
						if self.hw.is_some() {
							self.flush_newer();
						}
						self.seq = Some(S.clone());
						self.init(&S)?;
					} else {
						self.seq = Some(S);
					}
				}
				mpeg2::GROUP_START => self.closed_gop = mpeg2::gop_closed(Body),
				mpeg2::EXTENSION => match Body.first().map(|B| B >> 4) {
					Some(3) => mpeg2::parse_quant_ext(Body, &mut self.matrices)?,
					Some(8) => {
						if let Some((Pc, _)) = Pic.as_mut() {
							mpeg2::apply_coding_ext(Pc, Body)?;
						}
					}
					_ => {}
				},
				mpeg2::PICTURE_START => Pic = Some((mpeg2::parse_picture(Body)?, P)),
				_ => {}
			}
		}
		let Some((Pic, At)) = Pic else { return Ok(()) };
		self.decode_picture(&Pic, &D[At..], Pts)

	}

	fn flush_newer(&mut self) {

		self.ready.clear();
		self.newer = None;
		self.older = None;

	}

	fn decode_picture(&mut self, Pic: &Picture, D: &[u8], Pts: i64) -> Result<()> {

		let Seq = self.seq.clone().ok_or(Error::Invalid("MPEG picture before a sequence header"))?;
		if Pic.structure != 3 {
			return Err(Error::Unsupported("MPEG-2 field pictures (two fields into one surface) are not done yet"));
		}
		let (Forward, Backward) = match Pic.coding_type {
			PicType::I => (None, None),
			PicType::P => match self.newer {
				Some(N) => (Some(N.0), None),
				None => return Ok(()),
			},
			PicType::B => match (self.older, self.newer) {
				(Some(O), Some(N)) => (Some(O.0), Some(N.0)),
				(None, Some(N)) if self.closed_gop => (Some(N.0), Some(N.0)),
				_ => return Ok(()),
			},
		};
		let Slices = mpeg2::slices(D, Seq.height > 2800);
		if Slices.is_empty() {
			return Err(Error::Invalid("MPEG picture without slices"));
		}
		let Surface = self.alloc()?;
		let mut Bitstream = Vec::with_capacity(D.len());
		let mut Locations = Vec::with_capacity(Slices.len());
		for S in &Slices {
			Locations.push(Bitstream.len() as u32);
			Bitstream.extend_from_slice(&D[S.start..S.end]);
		}
		let Pp = dxva_mpeg2::pic_params(&PicInfo { seq: &Seq, pic: Pic, surface: Surface, forward: Forward, backward: Backward, second_field: false });
		let Qm = dxva_mpeg2::qmatrix(&self.matrices);
		let Infos = dxva_mpeg2::slice_infos(&Seq, &Slices, &Locations);
		let Hw = self.hw.as_mut().ok_or(Error::Invalid("no decoder"))?;
		Hw.decode_controls(&self.gpu, Surface, dxva::bytes_of(&Pp), Some(dxva::bytes_of(&Qm)), dxva_mpeg2::slice_bytes(&Infos), &Bitstream)?;

		if Pic.coding_type == PicType::B {
			self.users[Surface] += 1;
			self.ready.push_back(Out { surface: Surface, pts: Pts });
		} else {
			if let Some((S, P)) = self.newer {
				self.users[S] += 1;
				self.ready.push_back(Out { surface: S, pts: P });
			}
			if let Some((S, _)) = self.older.take() {
				self.release(S);
			}
			self.older = self.newer;
			self.newer = Some((Surface, Pts));
			self.users[Surface] += 1;
		}
		Ok(())

	}
}

fn check_supported(S: &Sequence) -> Result<()> {

	if !S.mpeg2 {
		return Err(Error::Unsupported("MPEG-1 video: the video engine's MPEG-1 mode did not decode correctly on the GPU tested"));
	}
	if S.chroma_format != 1 {
		return Err(Error::Unsupported("MPEG-2 4:2:2 / 4:4:4 (D3D11 has no decoder profile for it)"));
	}
	Ok(())

}
