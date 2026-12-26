use std::collections::VecDeque;
use std::fs::File;
use std::path::Path;

use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::GUID;

use crate::d3d11::{Gpu, HwDecoder, Planes, vp9_profile};
use crate::decoder::{Frame, StreamInfo};
use crate::dxva::{self, SliceShort};
use crate::dxva_vp9::{self, PicInfo};
use crate::mp4::{Codec, Track};
use crate::vp9::{self, Header, Parser};
use crate::{Error, Result};

const POOL: usize = 12;

struct Out {
	surface: usize,
	pts: i64,
	width: u32,
	height: u32,
}

pub struct Vp9Decoder {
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
	frames: VecDeque<(Vec<u8>, i64)>,
	next_sample: usize,
	last: Option<(u32, u32, bool)>,
	feedback: u32,
	counter: i32,
	info: StreamInfo,
	buf: Vec<u8>,
}

fn vui_of(track: &Track, H: &Header) -> crate::hevc::Vui {

	let mut V = crate::hevc::Vui::default();
	if let Some(C) = track.colour {
		V.full_range = C.full_range.unwrap_or(H.full_range);
		V.colour_primaries = C.primaries;
		V.transfer_characteristics = C.transfer;
		V.matrix_coefficients = C.matrix;
	} else {
		V.full_range = H.full_range;
		V.matrix_coefficients = match H.color_space {
			1 | 3 => 6,
			2 => 1,
			4 => 7,
			5 => 9,
			_ => 2,
		};
		V.colour_primaries = if H.color_space == 5 { 9 } else { 0 };
	}
	V

}

impl Vp9Decoder {
	pub fn open(path: &Path) -> Result<Self> {

		let mut file = File::open(path)?;
		let Movie = crate::container::read(&mut file)?;
		let track = Movie.video().ok_or(Error::Invalid("no video track"))?.clone();
		if !matches!(track.codec, Codec::Vp9 { .. }) {
			return Err(Error::Unsupported("not a VP9 track"));
		}
		let mut Buf = Vec::new();
		track.read_sample(&mut file, 0, &mut Buf)?;
		let Frames = vp9::split_superframe(&Buf)?;
		let First = Frames.first().ok_or(Error::Invalid("empty first VP9 packet"))?;
		let H = Parser::new().parse(First)?;
		if !H.key_frame {
			return Err(Error::Invalid("VP9 stream does not start with a key frame"));
		}
		check_supported(&H)?;
		let (Profile, Format) = vp9_profile(H.bit_depth)?;
		let gpu = Gpu::open(&Profile, Format)?;
		let Info = StreamInfo {
			width: H.width,
			height: H.height,
			bit_depth: H.bit_depth,
			frame_count: track.samples.len(),
			frame_rate: track.frame_rate(),
			timescale: track.timescale,
			rotation: 0,
			display: crate::decoder::display_size(H.width, H.height, track.par, (0, 0)),
			vui: vui_of(&track, &H),
		};
		Ok(Self {
			file,
			track,
			gpu,
			profile: Profile,
			format: Format,
			bit_depth: H.bit_depth,
			hw: None,
			hw_size: (0, 0),
			parser: Parser::new(),
			slots: [None; 8],
			users: [0; POOL],
			held: None,
			ready: VecDeque::new(),
			frames: VecDeque::new(),
			next_sample: 0,
			last: None,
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
		self.frames.clear();
		self.last = None;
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
			if let Some((Data, Pts)) = self.frames.pop_front() {
				self.decode(&Data, Pts)?;
				continue;
			}
			if self.next_sample < self.track.samples.len() {
				let I = self.next_sample;
				self.next_sample += 1;
				let Pts = self.track.samples[I].pts;
				self.track.read_sample(&mut self.file, I, &mut self.buf)?;
				for F in vp9::split_superframe(&self.buf)? {
					self.frames.push_back((F.to_vec(), Pts));
				}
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
		log::debug!("VP9 decoder on {}: {W}x{H}, {POOL} surfaces, ConfigBitstreamRaw {}", self.gpu.adapter_name, Hw.config_bitstream_raw);
		self.hw = Some(Hw);
		self.hw_size = (W, H);
		self.slots = [None; 8];
		self.users = [0; POOL];
		Ok(())

	}

	fn decode(&mut self, Data: &[u8], Pts: i64) -> Result<()> {

		let H = self.parser.parse(Data)?;
		if let Some(Idx) = H.show_existing {
			let S = self.slots[Idx as usize].ok_or(Error::Invalid("VP9 show_existing_frame of an empty slot"))?;
			self.users[S] += 1;
			self.ready.push_back(Out { surface: S, pts: Pts, width: H.width, height: H.height });
			return Ok(());
		}
		check_supported(&H)?;
		if H.bit_depth != self.bit_depth {
			return Err(Error::Unsupported("bit depth change inside a VP9 stream"));
		}
		let Fits = H.width <= self.hw_size.0 && H.height <= self.hw_size.1;
		if self.hw.is_none() || (H.key_frame && !Fits) {
			if self.hw.is_some() && !self.ready.is_empty() {
				return Err(Error::Invalid("picture queued across a size change"));
			}
			self.init(H.width, H.height)?;
		} else if !Fits {
			return Err(Error::Unsupported("VP9 inter frame larger than the first frame (the surfaces are sized by the key frame)"));
		}
		if !H.is_intra() {
			for I in 0..3 {
				if self.slots[H.ref_frame_idx[I] as usize].is_none() {
					return Err(Error::Invalid("VP9 frame refers to an empty slot"));
				}
			}
		}
		let Surface = self.alloc()?;
		self.feedback = self.feedback.wrapping_add(1).max(1);
		let UsePrev = !H.error_resilient && self.last.is_some_and(|(W, Hh, Shown)| W == H.width && Hh == H.height && Shown);
		let Pp = dxva_vp9::pic_params(&PicInfo { header: &H, surface: Surface, slots: self.slots, slot_dims: self.parser.ref_dims, use_prev_mvs: UsePrev, feedback: self.feedback });
		let mut Slices = [SliceShort { bs_nal_unit_data_location: 0, slice_bytes_in_buffer: Data.len() as u32, bad_slice_chopping: 0 }];
		let Hw = self.hw.as_mut().ok_or(Error::Invalid("no decoder"))?;
		Hw.decode(&self.gpu, Surface, dxva::bytes_of(&Pp), None, &mut Slices, Data)?;

		for I in 0..8 {
			if H.refresh_frame_flags >> I & 1 != 0 {
				if let Some(Old) = self.slots[I].replace(Surface) {
					self.users[Old] = self.users[Old].saturating_sub(1);
				}
				self.users[Surface] += 1;
			}
		}
		self.parser.refresh(H.refresh_frame_flags, H.width, H.height);
		self.last = Some((H.width, H.height, H.show_frame));
		if H.show_frame {
			self.users[Surface] += 1;
			self.ready.push_back(Out { surface: Surface, pts: Pts, width: H.width, height: H.height });
		}
		Ok(())

	}
}

fn check_supported(H: &Header) -> Result<()> {

	if !(H.subsampling_x && H.subsampling_y) {
		return Err(Error::Unsupported("VP9 other than 4:2:0 (profiles 1 and 3)"));
	}
	if H.bit_depth != 8 && H.bit_depth != 10 {
		return Err(Error::Unsupported("VP9 12-bit"));
	}
	Ok(())

}
