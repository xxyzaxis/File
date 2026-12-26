use std::fs::File;
use std::path::Path;

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16_UNORM, DXGI_SAMPLE_DESC};

use crate::d3d11::{Gpu, Planes};
use crate::decoder::{Frame, StreamInfo};
use crate::mp4::Track;
use crate::prores::{self, Picture, ProResDecoder};
use crate::{Error, Result};

pub struct ProResVideo {
	file: File,
	track: Track,
	gpu: Gpu,
	dec: ProResDecoder,
	bits: u8,
	pic: Picture,
	packed: Vec<u16>,
	buf: Vec<u8>,
	next_sample: usize,
	layout: Option<(u32, u32, bool, ID3D11Texture2D)>,
	slot: u32,
	info: StreamInfo,
}

fn gpu_err<T>(What: &str, R: windows::core::Result<T>) -> Result<T> {
	R.map_err(|E| Error::Gpu(format!("{What}: {E}")))
}

impl ProResVideo {
	fn threads() -> usize {
		(std::thread::available_parallelism().map_or(4, |N| N.get()) / 2).clamp(2, 8)
	}

	pub fn open(path: &Path) -> Result<Self> {

		let mut file = File::open(path)?;
		let Movie = crate::container::read(&mut file)?;
		let track = Movie.video().ok_or(Error::Invalid("no video track"))?.clone();
		if !prores::is_prores_fourcc(&track.fourcc) {
			return Err(Error::Unsupported("not a ProRes track"));
		}
		let Bits = prores::bits_for_fourcc(&track.fourcc);
		let mut Buf = Vec::new();
		track.read_sample(&mut file, 0, &mut Buf)?;
		let Hdr = prores::parse_header(&Buf)?;
		let gpu = Gpu::open_any()?;
		let mut Vui = crate::hevc::Vui::default();
		Vui.colour_primaries = Hdr.colour_primaries;
		Vui.transfer_characteristics = Hdr.transfer;
		Vui.matrix_coefficients = Hdr.matrix;
		let Info = StreamInfo {
			width: Hdr.width,
			height: Hdr.height,
			bit_depth: Bits,
			frame_count: track.samples.len(),
			frame_rate: track.frame_rate(),
			timescale: track.timescale,
			rotation: track.rotation,
			display: crate::decoder::display_size(Hdr.width, Hdr.height, track.par, (0, 0)),
			vui: Vui,
		};
		Ok(Self { file, track, gpu, dec: ProResDecoder::new(Self::threads()), bits: Bits, pic: Picture::default(), packed: Vec::new(), buf: Buf, next_sample: 0, layout: None, slot: 0, info: Info })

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
		self.next_sample = I.min(self.track.samples.len());
	}

	pub fn adapter(&self) -> &str {
		&self.gpu.adapter_name
	}

	pub fn config_bitstream_raw(&self) -> Option<u32> {
		None
	}

	pub fn wait_idle(&self) -> Result<()> {
		self.gpu.wait_idle()
	}

	pub fn read_back(&mut self, _f: &Frame) -> Result<Planes> {

		let P = &self.pic;
		let (Cw, Ch) = P.chroma_size();
		let (W, h) = (P.width as usize, P.height as usize);
		let mut Y = Vec::with_capacity(W * h);
		for R in 0..h {
			Y.extend_from_slice(&P.y[R * P.stride_y..][..W]);
		}
		let mut Uv = Vec::with_capacity(Cw as usize * Ch as usize * 2);
		for R in 0..Ch as usize {
			for X in 0..Cw as usize {
				Uv.push(P.u[R * P.stride_c + X]);
				Uv.push(P.v[R * P.stride_c + X]);
			}
		}
		Ok(Planes { width: P.width, height: P.height, bit_depth: P.bits, y: Y, uv: Uv })

	}

	fn texture(&mut self, W: u32, h: u32, C444: bool) -> Result<ID3D11Texture2D> {

		if let Some((Lw, Lh, Lc, t)) = &self.layout {
			if (*Lw, *Lh, *Lc) == (W, h, C444) {
				return Ok(t.clone());
			}
			return Err(Error::Unsupported("picture size change inside a stream"));
		}
		let D = D3D11_TEXTURE2D_DESC {
			Width: W.next_multiple_of(2),
			Height: h * if C444 { 3 } else { 2 },
			MipLevels: 1,
			ArraySize: 2u32,
			Format: DXGI_FORMAT_R16_UNORM,
			SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
			Usage: D3D11_USAGE_DEFAULT,
			BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
			CPUAccessFlags: 0,
			MiscFlags: 0,
		};
		let mut t = None;
		gpu_err("CreateTexture2D (ProRes pictures)", unsafe { self.gpu.device.CreateTexture2D(&D, None, Some(&mut t)) })?;
		let t = t.ok_or(Error::Gpu("no texture".into()))?;
		self.layout = Some((W, h, C444, t.clone()));
		Ok(t)

	}

	pub fn next_frame(&mut self) -> Result<Option<Frame>> {

		if self.next_sample >= self.track.samples.len() {
			return Ok(None);
		}
		let I = self.next_sample;
		self.next_sample += 1;
		self.track.read_sample(&mut self.file, I, &mut self.buf)?;
		self.dec.decode(&self.buf, self.bits, &mut self.pic)?;
		let (Pw, Ph, C444) = (self.pic.width, self.pic.height, self.pic.chroma_444);
		let Tex = self.texture(Pw, Ph, C444)?;
		let P = &self.pic;
		let (W, h) = (P.width as usize, P.height as usize);
		let Tw = W.next_multiple_of(2);
		let (Cw, _) = P.chroma_size();
		let Cw = Cw as usize;
		let Rows = if C444 { 3 * h } else { 2 * h };
		self.packed.clear();
		self.packed.resize(Tw * Rows, 0);
		let Sh = 16 - P.bits as u32;
		let Out = &mut self.packed;
		for R in 0..h {
			let Dst = &mut Out[R * Tw..][..W];
			for (D, S) in Dst.iter_mut().zip(&P.y[R * P.stride_y..][..W]) {
				*D = *S << Sh;
			}
		}
		for R in 0..h {
			if C444 {
				let U = &mut Out[(h + R) * Tw..][..W];
				for (D, S) in U.iter_mut().zip(&P.u[R * P.stride_c..][..W]) {
					*D = *S << Sh;
				}
				let v = &mut Out[(2 * h + R) * Tw..][..W];
				for (D, S) in v.iter_mut().zip(&P.v[R * P.stride_c..][..W]) {
					*D = *S << Sh;
				}
			} else {
				let Row = &mut Out[(h + R) * Tw..][..Tw];
				for X in 0..Cw {
					Row[X] = P.u[R * P.stride_c + X] << Sh;
					Row[Cw + X] = P.v[R * P.stride_c + X] << Sh;
				}
			}
		}
		let Slot = self.slot;
		self.slot = (self.slot + 1) % 2u32;
		unsafe {
			self.gpu.context.UpdateSubresource(&Tex, Slot, None, self.packed.as_ptr() as *const _, (Tw * 2) as u32, 0);
		}
		let S = &self.track.samples[I];
		Ok(Some(Frame { index: Slot, texture: Tex, poc: I as i32, pts: S.pts, width: P.width, height: P.height, crop: (0, 0, 0, 0), bit_depth: P.bits }))

	}
}
