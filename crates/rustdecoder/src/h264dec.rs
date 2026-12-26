use std::collections::VecDeque;
use std::fs::File;
use std::path::Path;

use windows::core::GUID;

use crate::bits::BitReader;
use crate::d3d11::{Gpu, HwDecoder, Planes, h264_profile};
use crate::decoder::{Frame, StreamInfo};
use crate::dxva::{self, SliceShort};
use crate::dxva_h264::{self, PicInfo};
use crate::h264::{self, Pps, SliceHeader, Sps, nal_type};
use crate::h264_dpb::{Dpb, Started};
use crate::mp4::{Codec, Track};
use crate::{Error, Result, nal};

struct Pending {
	sh: SliceHeader,
	sps: Sps,
	pps: Pps,
	pts: i64,
	intra: bool,
	slices: Vec<Vec<u8>>,
}

struct Active {
	hw: HwDecoder,
	sps: Sps,
	pool: usize,
}

pub struct H264Decoder {
	file: File,
	track: Track,
	len_size: usize,
	sps: Vec<Option<Sps>>,
	pps: Vec<Option<Pps>>,
	gpu: Gpu,
	#[allow(dead_code)]
	profile: GUID,
	active: Option<Active>,
	dpb: Dpb,
	next_sample: usize,
	building: Option<Pending>,
	queue: VecDeque<Pending>,
	flushed: bool,
	feedback: u32,
	info: StreamInfo,
	buf: Vec<u8>,
}

fn check_supported(Sps: &Sps) -> Result<()> {

	if Sps.chroma_format_idc != 1 || Sps.separate_colour_plane {
		return Err(Error::Unsupported("H.264 other than 4:2:0"));
	}
	if Sps.bit_depth_luma != 8 || Sps.bit_depth_chroma != 8 {
		return Err(Error::Unsupported("H.264 other than 8-bit"));
	}
	if Sps.transform_bypass {
		return Err(Error::Unsupported("H.264 lossless (qpprime_y_zero_transform_bypass)"));
	}
	Ok(())

}

impl H264Decoder {
	pub fn open(path: &Path) -> Result<Self> {

		let mut file = File::open(path)?;
		let Movie = crate::container::read(&mut file)?;
		let track = Movie.video().ok_or(Error::Invalid("no video track"))?.clone();
		let Codec::H264 { config: Config } = &track.codec else { return Err(Error::Unsupported("not an H.264 track")) };
		let Cfg = nal::avcc(Config)?;
		let mut Sps = vec![None; 32];
		let mut Pps = vec![None; 256];
		for U in &Cfg.units {
			Self::param_set(&mut Sps, &mut Pps, U)?;
		}
		let First = Sps.iter().flatten().next().ok_or(Error::Invalid("no SPS in avcC"))?.clone();
		check_supported(&First)?;
		let (Profile, Format) = h264_profile();
		let gpu = Gpu::open(&Profile, Format)?;
		let (W, h) = First.display_size();
		let Info = StreamInfo { width: W, height: h, bit_depth: 8, frame_count: track.samples.len(), frame_rate: track.frame_rate(), timescale: track.timescale, rotation: track.rotation, display: crate::decoder::display_size(W, h, track.par, (First.sar.0 as u32, First.sar.1 as u32)), vui: Default::default() };
		Ok(Self {
			file,
			len_size: Cfg.len_size,
			track,
			sps: Sps,
			pps: Pps,
			gpu,
			profile: Profile,
			active: None,
			dpb: Dpb::new(0),
			next_sample: 0,
			building: None,
			queue: VecDeque::new(),
			flushed: false,
			feedback: 0,
			info: Info,
			buf: Vec::new(),
		})

	}

	fn param_set(Sps: &mut [Option<Sps>], Pps: &mut [Option<Pps>], Unit: &[u8]) -> Result<()> {

		let Some(T) = h264::nal_unit_type(Unit) else { return Ok(()) };
		if T != nal_type::SPS && T != nal_type::PPS {
			return Ok(());
		}
		let Rbsp = nal::unescape(&Unit[1..]);
		let mut B = BitReader::new(&Rbsp);
		if T == nal_type::SPS {
			let S = h264::sps(&mut B)?;
			let Id = S.id as usize;
			Sps[Id] = Some(S);
		} else {
			let P = h264::pps(&mut B, |Id| Sps.get(Id as usize).and_then(|S| S.as_ref()).map_or(1, |S| S.chroma_format_idc))?;
			let Id = P.id as usize;
			Pps[Id] = Some(P);
		}
		Ok(())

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

		let Pool = self.active.as_ref().map_or(0, |A| A.pool);
		self.dpb = Dpb::new(Pool);
		self.next_sample = I.min(self.track.samples.len());
		self.building = None;
		self.queue.clear();
		self.flushed = false;

	}

	pub fn adapter(&self) -> &str {
		&self.gpu.adapter_name
	}

	pub fn config_bitstream_raw(&self) -> Option<u32> {
		self.active.as_ref().map(|A| A.hw.config_bitstream_raw)
	}

	pub fn wait_idle(&self) -> Result<()> {
		self.gpu.wait_idle()
	}

	pub fn next_frame(&mut self) -> Result<Option<Frame>> {

		self.dpb.release_held();
		loop {
			if let Some(F) = self.dpb.next_output() {
				let A = self.active.as_ref().ok_or(Error::Invalid("frame without decoder"))?;
				let (W, h) = A.sps.display_size();
				return Ok(Some(Frame { index: F.surface as u32, texture: A.hw.texture.clone(), poc: F.poc, pts: F.pts, width: W, height: h, crop: A.sps.crop, bit_depth: 8 }));
			}
			if let Some(P) = self.queue.pop_front() {
				if !self.matches(&P.sps) {
					if self.active.is_some() {
						self.dpb.flush();
						if self.dpb.has_output() {
							self.queue.push_front(P);
							continue;
						}
					}
					self.init(&P.sps)?;
				}
				self.decode(P)?;
				continue;
			}
			if self.next_sample < self.track.samples.len() {
				self.read_sample()?;
				continue;
			}
			if !self.flushed {
				self.flushed = true;
				self.dpb.flush();
				continue;
			}
			return Ok(None);
		}

	}

	pub fn read_back(&mut self, F: &Frame) -> Result<Planes> {

		let A = self.active.as_mut().ok_or(Error::Invalid("no decoder"))?;
		let Coded = A.sps.coded_size();
		A.hw.read_back(&self.gpu, F.index as usize, Coded, F.crop)

	}

	fn matches(&self, Sps: &Sps) -> bool {
		self.active.as_ref().is_some_and(|A| A.sps.coded_size() == Sps.coded_size() && A.sps.crop == Sps.crop && Sps.dpb_size() + 3 <= A.pool)
	}

	fn init(&mut self, Sps: &Sps) -> Result<()> {

		check_supported(Sps)?;
		let (Profile, Format) = h264_profile();
		let Pool = Sps.dpb_size() + 3;
		let (W, h) = Sps.coded_size();
		let Hw = HwDecoder::with_alignment(&self.gpu, &Profile, Format, W, h, Pool, 16, 2)?;
		log::debug!("H.264 decoder on {}: {}x{}, {} surfaces, ConfigBitstreamRaw {}", self.gpu.adapter_name, W, h, Pool, Hw.config_bitstream_raw);
		self.dpb = Dpb::new(Pool);
		self.active = Some(Active { hw: Hw, sps: Sps.clone(), pool: Pool });
		Ok(())

	}

	fn read_sample(&mut self) -> Result<()> {

		let I = self.next_sample;
		self.next_sample += 1;
		let Pts = self.track.samples[I].pts;
		self.track.read_sample(&mut self.file, I, &mut self.buf)?;
		let Buf = std::mem::take(&mut self.buf);
		let R = self.parse_sample(&Buf, Pts);
		self.buf = Buf;
		if let Some(P) = self.building.take() {
			self.queue.push_back(P);
		}
		R

	}

	fn parse_sample(&mut self, Sample: &[u8], Pts: i64) -> Result<()> {

		for U in nal::units(Sample, self.len_size) {
			let U = U?;
			if U.is_empty() {
				continue;
			}
			let Some(T) = h264::nal_unit_type(U) else { continue };
			match T {
				nal_type::SPS | nal_type::PPS => Self::param_set(&mut self.sps, &mut self.pps, U)?,
				nal_type::END_OF_SEQUENCE => self.dpb.end_of_sequence(),
				nal_type::DPA..=nal_type::DPC => return Err(Error::Unsupported("H.264 data partitioning")),
				nal_type::SLICE | nal_type::IDR => {
					let Head = nal::unescape(&U[1..U.len().min(2048)]);
					let mut B = BitReader::new(&Head);
					let Sh = {
						let (Pps, Sps) = (&self.pps, &self.sps);
						h264::slice_header(&mut B, T, h264::nal_ref_idc(U), |Id| Pps.get(Id as usize).and_then(|P| P.as_ref()), |Id| Sps.get(Id as usize).and_then(|S| S.as_ref()))?
					};
					if Sh.redundant_pic_cnt > 0 {
						continue;
					}
					if let Some(P) = &mut self.building {
						if !h264::is_new_picture(&P.sh, &Sh) {
							P.intra &= Sh.is_intra();
							P.slices.push(U.to_vec());
							continue;
						}
						let Done = self.building.take().unwrap();
						self.queue.push_back(Done);
					}
					let Pps = self.pps[Sh.pps_id as usize].clone().ok_or(Error::Invalid("missing PPS"))?;
					let Sps = self.sps[Pps.sps_id as usize].clone().ok_or(Error::Invalid("missing SPS"))?;
					let Intra = Sh.is_intra();
					self.building = Some(Pending { sh: Sh, sps: Sps, pps: Pps, pts: Pts, intra: Intra, slices: vec![U.to_vec()] });
				}
				_ => {}
			}
		}
		Ok(())

	}

	fn decode(&mut self, P: Pending) -> Result<()> {

		let Some(started): Option<Started> = self.dpb.start_picture(&P.sh, &P.sps)? else { return Ok(()) };
		let Surface = match started.second_of {
			Some(S) => S,
			None => self.dpb.alloc().ok_or(Error::Invalid("no free surface"))?,
		};
		self.feedback = self.feedback.wrapping_add(1).max(1);
		let Refs = self.dpb.ref_pics();
		let Pp = dxva_h264::pic_params(&PicInfo { sps: &P.sps, pps: &P.pps, sh: &P.sh, started: &started, intra: P.intra, surface: Surface, refs: &Refs, feedback: self.feedback });
		let Qm = dxva_h264::qmatrix(&h264::matrices(&P.sps, &P.pps));

		let mut Bitstream = Vec::with_capacity(P.slices.iter().map(|S| S.len() + 3).sum());
		let mut Slices = Vec::with_capacity(P.slices.len());
		for S in &P.slices {
			Slices.push(SliceShort { bs_nal_unit_data_location: Bitstream.len() as u32, slice_bytes_in_buffer: S.len() as u32 + 3, bad_slice_chopping: 0 });
			Bitstream.extend_from_slice(&[0, 0, 1]);
			Bitstream.extend_from_slice(S);
		}
		let A = self.active.as_mut().ok_or(Error::Invalid("no decoder"))?;
		A.hw.decode(&self.gpu, Surface, dxva::bytes_of(&Pp), Some(dxva::bytes_of(&Qm)), &mut Slices, &Bitstream)?;
		self.dpb.finish_picture(Surface, &started, &P.sh, &P.sps, P.pts)

	}
}
