use std::collections::VecDeque;
use std::fs::File;
use std::path::Path;

use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::GUID;

use crate::av1::{self, Header, Parser, Sequence};
use crate::d3d11::{Gpu, HwDecoder, Planes, av1_profile};
use crate::decoder::{Frame, StreamInfo};
use crate::dxva::{self};
use crate::dxva_av1::{self, PicInfo, Tile};
use crate::mp4::{Codec, Track};
use crate::{Error, Result};

const POOL: usize = 12;

struct Out {
	surface: usize,
	pts: i64,
	width: u32,
	height: u32,
}

struct Pending {
	header: Header,
	data: Vec<u8>,
	tiles: Vec<Tile>,
}

pub struct Av1Decoder {
	file: File,
	track: Track,
	gpu: Gpu,
	profile: GUID,
	format: DXGI_FORMAT,
	bit_depth: u8,
	hw: Option<HwDecoder>,
	hw_size: (u32, u32),
	parser: Parser,
	slots: [Option<usize>; 8],
	users: [u32; POOL],
	held: Option<usize>,
	ready: VecDeque<Out>,
	pending: Option<Pending>,
	next_sample: usize,
	feedback: u32,
	counter: i32,
	info: StreamInfo,
	buf: Vec<u8>,
}

fn vui_of(track: &Track, S: &Sequence) -> crate::hevc::Vui {

	let mut V = crate::hevc::Vui::default();
	V.full_range = S.full_range;
	V.colour_primaries = S.color_primaries;
	V.transfer_characteristics = S.transfer_characteristics;
	V.matrix_coefficients = S.matrix_coefficients;
	if let Some(C) = track.colour {
		V.full_range = C.full_range.unwrap_or(S.full_range);
		V.colour_primaries = C.primaries;
		V.transfer_characteristics = C.transfer;
		V.matrix_coefficients = C.matrix;
	}
	V

}

fn check_supported(S: &Sequence) -> Result<()> {

	if S.profile != 0 {
		return Err(Error::Unsupported("AV1 other than the main profile (4:4:4 and 4:2:2)"));
	}
	if S.mono_chrome {
		return Err(Error::Unsupported("monochrome AV1"));
	}
	if S.bit_depth != 8 && S.bit_depth != 10 {
		return Err(Error::Unsupported("AV1 bit depth other than 8 and 10"));
	}
	Ok(())

}

fn find_sequence(Data: &[u8]) -> Option<Sequence> {

	let Obus = av1::split_obus(Data).ok()?;
	Obus.iter().find(|O| O.kind == av1::OBU_SEQUENCE_HEADER).and_then(|O| av1::parse_sequence(O.payload).ok())

}

impl Av1Decoder {
	pub fn open(path: &Path) -> Result<Self> {

		let mut file = File::open(path)?;
		let Movie = crate::container::read(&mut file)?;
		let track = Movie.video().ok_or(Error::Invalid("no video track"))?.clone();
		let Codec::Av1 { config: Config } = &track.codec else {
			return Err(Error::Unsupported("not an AV1 track"));
		};
		let mut Buf = Vec::new();
		track.read_sample(&mut file, 0, &mut Buf)?;
		let Seq = Config.get(4..).and_then(find_sequence).or_else(|| find_sequence(&Buf)).ok_or(Error::Invalid("no AV1 sequence header"))?;
		check_supported(&Seq)?;
		let (Profile, Format) = av1_profile(Seq.bit_depth)?;
		let gpu = Gpu::open(&Profile, Format)?;
		let Info = StreamInfo {
			width: Seq.max_frame_width,
			height: Seq.max_frame_height,
			bit_depth: Seq.bit_depth,
			frame_count: track.samples.len(),
			frame_rate: track.frame_rate(),
			timescale: track.timescale,
			rotation: 0,
			display: crate::decoder::display_size(Seq.max_frame_width, Seq.max_frame_height, track.par, (0, 0)),
			vui: vui_of(&track, &Seq),
		};
		let mut Parser = Parser::new();
		Parser.seq = Some(Seq.clone());
		Ok(Self {
			file,
			track,
			gpu,
			profile: Profile,
			format: Format,
			bit_depth: Seq.bit_depth,
			hw: None,
			hw_size: (0, 0),
			parser: Parser,
			slots: [None; 8],
			users: [0; POOL],
			held: None,
			ready: VecDeque::new(),
			pending: None,
			next_sample: 0,
			feedback: 0,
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

	pub fn seek_to_sample(&mut self, I: usize) {

		self.parser.reset();
		self.slots = [None; 8];
		self.users = [0; POOL];
		self.held = None;
		self.ready.clear();
		self.pending = None;
		self.next_sample = I.min(self.track.samples.len());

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
				return Ok(Some(Frame { index: O.surface as u32, texture: Hw.texture.clone(), poc: self.counter - 1, pts: O.pts, width: O.width, height: O.height, crop: (0, 0, 0, 0), bit_depth: self.bit_depth }));
			}
			if self.next_sample < self.track.samples.len() {
				let I = self.next_sample;
				self.next_sample += 1;
				let Pts = self.track.samples[I].pts;
				let mut Buf = std::mem::take(&mut self.buf);
				let R = self.track.read_sample(&mut self.file, I, &mut Buf).map_err(Error::from).and_then(|_| self.unit(&Buf, Pts));
				self.buf = Buf;
				R?;
				continue;
			}
			return Ok(None);
		}

	}

	fn alloc(&mut self) -> Result<usize> {

		let N = self.hw.as_ref().map_or(0, |H| H.surfaces()).min(POOL);
		(0..N).find(|&S| self.users[S] == 0).ok_or(Error::Invalid("no free surface"))

	}

	fn init(&mut self, W: u32, H: u32) -> Result<()> {

		let Hw = HwDecoder::with_alignment(&self.gpu, &self.profile, self.format, W, H, POOL, 64, 1)?;
		log::debug!("AV1 decoder on {}: {W}x{H}, {POOL} surfaces, ConfigBitstreamRaw {}", self.gpu.adapter_name, Hw.config_bitstream_raw);
		self.hw = Some(Hw);
		self.hw_size = (W, H);
		self.slots = [None; 8];
		self.users = [0; POOL];
		Ok(())

	}

	fn unit(&mut self, Data: &[u8], Pts: i64) -> Result<()> {

		for Obu in av1::split_obus(Data)? {
			match Obu.kind {
				av1::OBU_SEQUENCE_HEADER => {
					let S = av1::parse_sequence(Obu.payload)?;
					check_supported(&S)?;
					if S.bit_depth != self.bit_depth {
						return Err(Error::Unsupported("bit depth change inside an AV1 stream"));
					}
					self.parser.seq = Some(S);
				}
				av1::OBU_TEMPORAL_DELIMITER => self.pending = None,
				av1::OBU_FRAME_HEADER | av1::OBU_FRAME | av1::OBU_REDUNDANT_FRAME_HEADER | av1::OBU_TILE_GROUP => {
					let Idc = self.parser.seq.as_ref().map_or(0, |S| S.operating_point_idc);
					if let (Some((T, S)), true) = (Obu.layer, Idc != 0) {
						if (Idc >> T) & 1 == 0 || (Idc >> (S + 8)) & 1 == 0 {
							continue;
						}
					}
					let (T, S) = Obu.layer.unwrap_or((0, 0));
					self.parser.temporal_id = T;
					self.parser.spatial_id = S;
					match Obu.kind {
						av1::OBU_TILE_GROUP => self.tile_group(Obu.payload, Pts)?,
						av1::OBU_REDUNDANT_FRAME_HEADER => {}
						Kind => {
							if self.pending.is_some() {
								continue;
							}
							let H = self.parser.parse_frame_header(Obu.payload)?;
							if H.show_existing_frame {
								self.show_existing(&H, Pts)?;
								continue;
							}
							let At = H.header_bytes;
							self.pending = Some(Pending { header: H, data: Vec::new(), tiles: Vec::new() });
							if Kind == av1::OBU_FRAME {
								let Body = Obu.payload.get(At..).ok_or(Error::Invalid("AV1 frame OBU cut short"))?;
								self.tile_group(Body, Pts)?;
							}
						}
					}
				}
				_ => {}
			}
		}
		Ok(())

	}

	fn tile_group(&mut self, Body: &[u8], Pts: i64) -> Result<()> {

		let Some(P) = self.pending.as_mut() else { return Err(Error::Invalid("AV1 tile group without a frame header")) };
		let (_start, End, DataAt, Tiles) = av1::parse_tile_group(&P.header, Body)?;
		let At = P.data.len();
		P.tiles.extend(dxva_av1::make_tiles(&Tiles, At));
		P.data.extend_from_slice(&Body[DataAt..]);
		if End == P.header.tile_cols * P.header.tile_rows - 1 {
			let P = self.pending.take().unwrap();
			self.decode(P, Pts)?;
		}
		Ok(())

	}

	fn show_existing(&mut self, H: &Header, Pts: i64) -> Result<()> {

		let S = self.slots[H.frame_to_show as usize].ok_or(Error::Invalid("AV1 show_existing_frame of an empty slot"))?;
		self.users[S] += 1;
		self.ready.push_back(Out { surface: S, pts: Pts, width: H.upscaled_width, height: H.frame_height });
		if H.frame_type == av1::KEY_FRAME {
			for I in 0..8 {
				if let Some(Old) = self.slots[I].replace(S) {
					self.users[Old] = self.users[Old].saturating_sub(1);
				}
				self.users[S] += 1;
			}
		}
		self.parser.finish(H);
		Ok(())

	}

	fn decode(&mut self, P: Pending, Pts: i64) -> Result<()> {

		let H = P.header;
		let Seq = self.parser.seq.clone().ok_or(Error::Invalid("AV1 frame before the sequence header"))?;
		let Fits = H.upscaled_width <= self.hw_size.0 && H.frame_height <= self.hw_size.1;
		if self.hw.is_none() || (H.frame_type == av1::KEY_FRAME && !Fits) {
			if self.hw.is_some() && !self.ready.is_empty() {
				return Err(Error::Invalid("picture queued across a size change"));
			}
			self.init(Seq.max_frame_width.max(H.upscaled_width), Seq.max_frame_height.max(H.frame_height))?;
		} else if !Fits {
			return Err(Error::Unsupported("AV1 frame larger than the decoder's surfaces"));
		}
		if !H.frame_is_intra {
			for I in 0..7 {
				if self.slots[H.ref_frame_idx[I] as usize].is_none() {
					return Err(Error::Invalid("AV1 frame refers to an empty slot"));
				}
			}
		}
		let Surface = self.alloc()?;
		self.feedback = 0;
		let mut Dims = [(0u32, 0u32); 8];
		for I in 0..8 {
			Dims[I] = (self.parser.slots[I].frame_width, self.parser.slots[I].frame_height);
		}
		let Pp = dxva_av1::pic_params(&PicInfo { seq: &Seq, header: &H, surface: Surface, slots: self.slots, slot_dims: Dims, feedback: self.feedback });
		let Hw = self.hw.as_mut().ok_or(Error::Invalid("no decoder"))?;
		Hw.decode_controls(&self.gpu, Surface, dxva::bytes_of(&Pp), None, dxva_av1::tile_bytes(&P.tiles), &P.data)?;

		for I in 0..8 {
			if H.refresh_frame_flags >> I & 1 != 0 {
				if let Some(Old) = self.slots[I].replace(Surface) {
					self.users[Old] = self.users[Old].saturating_sub(1);
				}
				self.users[Surface] += 1;
			}
		}
		self.parser.finish(&H);
		if H.show_frame {
			self.users[Surface] += 1;
			self.ready.push_back(Out { surface: Surface, pts: Pts, width: H.upscaled_width, height: H.frame_height });
		}
		Ok(())

	}
}
