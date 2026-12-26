use std::fs::File;
use std::path::Path;

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::core::GUID;

use crate::bits::BitReader;
use crate::d3d11::{Gpu, HwDecoder, Planes, hevc_profile};
use crate::dpb::{Dpb, PicKind, Started};
use crate::dxva::{self, PicInfo, SliceShort};
use crate::hevc::{self, Pps, Sps, nal_type};
use crate::mp4::{Codec, Track};
use crate::slice::{SliceHeader, slice_header};
use crate::{Error, Result, nal};

#[derive(Debug, Clone)]
pub struct Frame {
	pub index: u32,
	pub texture: ID3D11Texture2D,
	pub poc: i32,
	pub pts: i64,
	pub width: u32,
	pub height: u32,
	pub crop: (u32, u32, u32, u32),
	pub bit_depth: u8,
}

#[derive(Debug, Clone)]
pub struct StreamInfo {
	pub width: u32,
	pub height: u32,
	pub bit_depth: u8,
	pub frame_count: usize,
	pub frame_rate: f64,
	pub timescale: u32,
	pub rotation: u16,
	pub vui: crate::hevc::Vui,
	pub display: (u32, u32),
}

pub fn display_size(Width: u32, Height: u32, Container: Option<(u32, u32)>, Sar: (u32, u32)) -> (u32, u32) {

	let (N, D) = match Container {
		Some((N, D)) if N > 0 && D > 0 => (N, D),
		_ if Sar.0 > 0 && Sar.1 > 0 => Sar,
		_ => (1, 1),
	};
	(((Width as u64 * N as u64 + D as u64 / 2) / D as u64).max(1) as u32, Height)

}

struct Pending {
	kind: PicKind,
	sh: SliceHeader,
	pts: i64,
	slices: Vec<Vec<u8>>,
	started: Option<Started>,
}

struct Active {
	hw: HwDecoder,
	sps: Sps,
}

pub struct HevcDecoder {
	file: File,
	track: Track,
	len_size: usize,
	sps: Vec<Option<Sps>>,
	pps: Vec<Option<Pps>>,
	gpu: Gpu,
	profile: GUID,
	format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
	active: Option<Active>,
	dpb: Dpb,
	next_sample: usize,
	pending: Option<Pending>,
	flushed: bool,
	feedback: u32,
	info: StreamInfo,
	buf: Vec<u8>,
}

impl HevcDecoder {
	pub fn open(path: &Path) -> Result<Self> {

		let mut file = File::open(path)?;
		let Movie = crate::container::read(&mut file)?;
		let track = Movie.video().ok_or(Error::Invalid("no video track"))?.clone();
		let Codec::Hevc { config: Config } = &track.codec else { return Err(Error::Unsupported("not an HEVC track")) };
		let Cfg = nal::hvcc(Config)?;
		let mut D = Self::params_from(&Cfg)?;
		if D.0.iter().flatten().next().is_none() {
			let mut Sample = Vec::new();
			track.read_sample(&mut file, track.samples.iter().position(|S| S.key).unwrap_or(0), &mut Sample)?;
			for U in nal::units(&Sample, Cfg.len_size) {
				Self::param_set(&mut D.0, &mut D.1, U?)?;
			}
		}
		let First = D.0.iter().flatten().next().ok_or(Error::Invalid("no SPS in hvcC or the first sync sample"))?.clone();
		if First.chroma_format_idc != 1 {
			return Err(Error::Unsupported("HEVC other than 4:2:0"));
		}
		let (Profile, Format) = hevc_profile(First.bit_depth_luma)?;
		let gpu = Gpu::open(&Profile, Format)?;
		let (W, H) = First.display_size();
		let Info = StreamInfo { width: W, height: H, bit_depth: First.bit_depth_luma, frame_count: track.samples.len(), frame_rate: track.frame_rate(), timescale: track.timescale, rotation: track.rotation, display: display_size(W, H, track.par, (First.vui.sar.0 as u32, First.vui.sar.1 as u32)), vui: First.vui.clone() };
		Ok(Self {
			file,
			len_size: Cfg.len_size,
			track,
			sps: std::mem::take(&mut D.0),
			pps: std::mem::take(&mut D.1),
			gpu,
			profile: Profile,
			format: Format,
			active: None,
			dpb: Dpb::new(0),
			next_sample: 0,
			pending: None,
			flushed: false,
			feedback: 0,
			info: Info,
			buf: Vec::new(),
		})

	}

	fn params_from(Cfg: &nal::Config) -> Result<(Vec<Option<Sps>>, Vec<Option<Pps>>)> {

		let mut Sps = vec![None; 16];
		let mut Pps = vec![None; 64];
		for U in &Cfg.units {
			Self::param_set(&mut Sps, &mut Pps, U)?;
		}
		Ok((Sps, Pps))

	}

	fn param_set(Sps: &mut [Option<Sps>], Pps: &mut [Option<Pps>], Unit: &[u8]) -> Result<()> {

		let Some(T) = hevc::nal_unit_type(Unit) else { return Ok(()) };
		if T != nal_type::SPS && T != nal_type::PPS {
			return Ok(());
		}
		let Rbsp = nal::unescape(Unit);
		let mut B = BitReader::new(&Rbsp);
		let H = hevc::nal_header(&mut B)?;
		if H.nuh_layer_id != 0 {
			return Ok(());
		}
		if T == nal_type::SPS {
			let S = hevc::sps(&mut B)?;
			let Id = S.id as usize;
			Sps[Id] = Some(S);
		} else {
			let P = hevc::pps(&mut B)?;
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

		let Pool = self.active.as_ref().map_or(0, |A| A.hw.surfaces());
		self.dpb = Dpb::new(Pool);
		self.next_sample = I.min(self.track.samples.len());
		self.pending = None;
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
				let (W, H) = A.sps.display_size();
				return Ok(Some(Frame { index: F.surface as u32, texture: A.hw.texture.clone(), poc: F.poc, pts: F.pts, width: W, height: H, crop: A.sps.crop, bit_depth: A.sps.bit_depth_luma }));
			}
			if let Some(mut P) = self.pending.take() {
				if P.started.is_none() {
					let Pps = self.pps[P.sh.pps_id as usize].clone().ok_or(Error::Invalid("missing PPS"))?;
					let Sps = self.sps[Pps.sps_id as usize].clone().ok_or(Error::Invalid("missing SPS"))?;
					if !self.matches(&Sps) {
						if self.active.is_some() {
							self.dpb.flush();
							if self.dpb.has_output() {
								self.pending = Some(P);
								continue;
							}
						}
						self.init(&Sps)?;
					}
					match self.dpb.start_picture(P.kind, &P.sh, &Sps)? {
						None => continue,
						Some(S) => {
							P.started = Some(S);
							self.pending = Some(P);
							continue;
						}
					}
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
		let Coded = (A.sps.width, A.sps.height);
		A.hw.read_back(&self.gpu, F.index as usize, Coded, F.crop)

	}

	fn matches(&self, Sps: &Sps) -> bool {
		self.active.as_ref().is_some_and(|A| {
			A.sps.width == Sps.width
				&& A.sps.height == Sps.height
				&& A.sps.bit_depth_luma == Sps.bit_depth_luma
				&& A.sps.chroma_format_idc == Sps.chroma_format_idc
				&& A.sps.max_dec_pic_buffering_minus1 >= Sps.max_dec_pic_buffering_minus1
		})
	}

	fn init(&mut self, Sps: &Sps) -> Result<()> {

		if Sps.chroma_format_idc != 1 || Sps.bit_depth_luma != Sps.bit_depth_chroma {
			return Err(Error::Unsupported("HEVC other than 4:2:0 with equal luma and chroma depth"));
		}
		let (Profile, Format) = hevc_profile(Sps.bit_depth_luma)?;
		if Profile != self.profile || Format != self.format {
			return Err(Error::Unsupported("bit depth change inside a stream"));
		}
		let Pool = (Sps.max_dec_pic_buffering_minus1 as usize + 1 + 3).min(16);
		let Hw = HwDecoder::new(&self.gpu, &Profile, Format, Sps.width, Sps.height, Pool)?;
		log::debug!("HEVC decoder on {}: {}x{}, {} surfaces, ConfigBitstreamRaw {}", self.gpu.adapter_name, Sps.width, Sps.height, Pool, Hw.config_bitstream_raw);
		self.dpb = Dpb::new(Pool);
		self.active = Some(Active { hw: Hw, sps: Sps.clone() });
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
		R

	}

	fn parse_sample(&mut self, Sample: &[u8], Pts: i64) -> Result<()> {

		for U in nal::units(Sample, self.len_size) {
			let U = U?;
			if U.len() < 3 {
				continue;
			}
			let Some(T) = hevc::nal_unit_type(U) else { continue };
			match T {
				nal_type::SPS | nal_type::PPS => Self::param_set(&mut self.sps, &mut self.pps, U)?,
				nal_type::EOS | nal_type::EOB => self.dpb.end_of_sequence(),
				0..=9 | 16..=21 => {
					let Head = nal::unescape(&U[..U.len().min(256)]);
					let mut B = BitReader::new(&Head);
					let Nh = hevc::nal_header(&mut B)?;
					if Nh.nuh_layer_id != 0 {
						continue;
					}
					let Sh = {
						let (Pps, Sps) = (&self.pps, &self.sps);
						slice_header(
							&mut B,
							&Nh,
							|Id| Pps.get(Id as usize).and_then(|P| P.as_ref()),
							|Id| Sps.get(Id as usize).and_then(|S| S.as_ref()),
						)?
					};
					if Sh.first_slice_segment_in_pic {
						if self.pending.is_some() {
							return Err(Error::Invalid("a picture was not decoded before the next one began"));
						}
						self.pending = Some(Pending { kind: PicKind::new(&Nh), sh: Sh, pts: Pts, slices: vec![U.to_vec()], started: None });
					} else if let Some(P) = &mut self.pending {
						P.slices.push(U.to_vec());
					}
				}
				_ => {}
			}
		}
		Ok(())

	}

	fn decode(&mut self, P: Pending) -> Result<()> {

		let started = P.started.as_ref().ok_or(Error::Invalid("picture not started"))?;
		let Pps = self.pps[P.sh.pps_id as usize].as_ref().ok_or(Error::Invalid("missing PPS"))?;
		let Sps = self.sps[Pps.sps_id as usize].as_ref().ok_or(Error::Invalid("missing SPS"))?;
		let Surface = self.dpb.alloc().ok_or(Error::Invalid("no free surface"))?;
		self.feedback = self.feedback.wrapping_add(1).max(1);
		let Refs = self.dpb.ref_pics();
		let Pp = dxva::pic_params(&PicInfo { sps: Sps, pps: Pps, kind: P.kind, sh: &P.sh, poc: started.poc, surface: Surface, refs: &Refs, sets: &started.sets, feedback: self.feedback });
		let Qm = dxva::qmatrix(Sps, Pps);

		let mut Bitstream = Vec::with_capacity(P.slices.iter().map(|S| S.len() + 3).sum());
		let mut Slices = Vec::with_capacity(P.slices.len());
		for S in &P.slices {
			Slices.push(SliceShort { bs_nal_unit_data_location: Bitstream.len() as u32, slice_bytes_in_buffer: S.len() as u32 + 3, bad_slice_chopping: 0 });
			Bitstream.extend_from_slice(&[0, 0, 1]);
			Bitstream.extend_from_slice(S);
		}
		let A = self.active.as_mut().ok_or(Error::Invalid("no decoder"))?;
		A.hw.decode(&self.gpu, Surface, dxva::bytes_of(&Pp), Qm.as_ref().map(dxva::bytes_of), &mut Slices, &Bitstream)?;
		let Sps = Sps.clone();
		self.dpb.finish_picture(Surface, started.poc, P.pts, P.sh.pic_output, &Sps);
		Ok(())

	}
}
