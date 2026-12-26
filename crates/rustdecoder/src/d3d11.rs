use std::ffi::c_void;

use windows::Win32::Foundation::HMODULE;
const E_PENDING: windows::core::HRESULT = windows::core::HRESULT(0x8000000Au32 as i32);
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_WAS_STILL_DRAWING, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter, IDXGIAdapter1, IDXGIFactory6};
use windows::core::{BOOL, GUID, Interface};

use crate::{Error, Result};

fn gpu<T>(What: &str, R: windows::core::Result<T>) -> Result<T> {
	R.map_err(|E| Error::Gpu(format!("{What}: {E}")))
}

pub fn hevc_profile(BitDepth: u8) -> Result<(GUID, DXGI_FORMAT)> {
	match BitDepth {
		8 => Ok((D3D11_DECODER_PROFILE_HEVC_VLD_MAIN, DXGI_FORMAT_NV12)),
		10 => Ok((D3D11_DECODER_PROFILE_HEVC_VLD_MAIN10, DXGI_FORMAT_P010)),
		_ => Err(Error::Unsupported("HEVC bit depth other than 8 and 10")),
	}
}

const DXVA_NO_ENCRYPT: GUID = GUID::from_u128(0x1b81bed0_a0c7_11d3_b984_00c04f2e73c5);

pub fn h264_profile() -> (GUID, DXGI_FORMAT) {
	(D3D11_DECODER_PROFILE_H264_VLD_NOFGT, DXGI_FORMAT_NV12)
}

#[derive(Clone)]
pub struct Gpu {
	lease: Option<std::sync::Arc<Lease>>,
	pub device: ID3D11Device,
	pub context: ID3D11DeviceContext,
	pub video_device: ID3D11VideoDevice,
	pub video_context: ID3D11VideoContext,
	pub adapter_name: String,
}

struct Idle(Vec<Gpu>);
unsafe impl Send for Idle {}
static IDLE: std::sync::Mutex<Idle> = std::sync::Mutex::new(Idle(Vec::new()));

struct Lease(Option<Gpu>);

impl Drop for Lease {
	fn drop(&mut self) {
		if let Some(G) = self.0.take() {
			unsafe { G.context.Flush() };
			IDLE.lock().unwrap_or_else(|E| E.into_inner()).0.push(G);
		}
	}
}

unsafe impl Send for Lease {}
unsafe impl Sync for Lease {}

impl Gpu {
	pub fn open(Profile: &GUID, Format: DXGI_FORMAT) -> Result<Gpu> {

		let Reused = {
			let mut idle = IDLE.lock().unwrap_or_else(|E| E.into_inner());
			idle.0.iter().position(|G| G.decodes(Profile, Format)).map(|I| idle.0.swap_remove(I))
		};
		let Core = match Reused {
			Some(G) => G,
			None => {
				let G = Self::open_new(Profile, Format)?;
				if let Ok(Mt) = G.context.cast::<windows::Win32::Graphics::Direct3D11::ID3D11Multithread>() {
					unsafe {
						let _ = Mt.SetMultithreadProtected(true);
					}
				}
				G
			}
		};
		let mut Leased = Core.clone();
		Leased.lease = Some(std::sync::Arc::new(Lease(Some(Core))));
		Ok(Leased)

	}

	pub fn open_any() -> Result<Gpu> {

		let Reused = IDLE.lock().unwrap_or_else(|E| E.into_inner()).0.pop();
		let Core = match Reused {
			Some(G) => G,
			None => {
				let G = Self::open_new_any()?;
				if let Ok(Mt) = G.context.cast::<windows::Win32::Graphics::Direct3D11::ID3D11Multithread>() {
					unsafe {
						let _ = Mt.SetMultithreadProtected(true);
					}
				}
				G
			}
		};
		let mut Leased = Core.clone();
		Leased.lease = Some(std::sync::Arc::new(Lease(Some(Core))));
		Ok(Leased)

	}

	fn open_new_any() -> Result<Gpu> {
		unsafe {
			let Factory: IDXGIFactory6 = gpu("CreateDXGIFactory1", CreateDXGIFactory1())?;
			let mut Why = String::from("no adapter");
			for I in 0.. {
				let Ok(Adapter) = Factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(I, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) else { break };
				let Desc = gpu("GetDesc1", Adapter.GetDesc1())?;
				if Desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
					continue;
				}
				let Name = String::from_utf16_lossy(&Desc.Description).trim_end_matches('\0').to_string();
				let mut Device = None;
				let mut Context = None;
				let Made = D3D11CreateDevice(
					&Adapter.cast::<IDXGIAdapter>().map_err(|E| Error::Gpu(E.to_string()))?,
					D3D_DRIVER_TYPE_UNKNOWN,
					HMODULE::default(),
					D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
					Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
					D3D11_SDK_VERSION,
					Some(&mut Device),
					None,
					Some(&mut Context),
				);
				if let Err(E) = Made {
					Why = format!("{Name}: {E}");
					continue;
				}
				let (Some(Device), Some(Context)) = (Device, Context) else { continue };
				let VideoDevice: ID3D11VideoDevice = match Device.cast() {
					Ok(v) => v,
					Err(E) => {
						Why = format!("{Name}: {E}");
						continue;
					}
				};
				let VideoContext: ID3D11VideoContext = match Context.cast() {
					Ok(v) => v,
					Err(E) => {
						Why = format!("{Name}: {E}");
						continue;
					}
				};
				return Ok(Gpu { lease: None, device: Device, context: Context, video_device: VideoDevice, video_context: VideoContext, adapter_name: Name });
			}
			Err(Error::Gpu(format!("no hardware adapter ({Why})")))
		}
	}

	fn decodes(&self, Profile: &GUID, Format: DXGI_FORMAT) -> bool {
		unsafe {
			let N = self.video_device.GetVideoDecoderProfileCount();
			(0..N).any(|I| self.video_device.GetVideoDecoderProfile(I).is_ok_and(|G| G == *Profile))
				&& self.video_device.CheckVideoDecoderFormat(Profile, Format).is_ok_and(|B| B.as_bool())
		}
	}

	fn open_new(Profile: &GUID, Format: DXGI_FORMAT) -> Result<Gpu> {
		unsafe {
			let Factory: IDXGIFactory6 = gpu("CreateDXGIFactory1", CreateDXGIFactory1())?;
			let mut Why = String::from("no adapter");
			for I in 0.. {
				let Ok(Adapter) = Factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(I, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) else { break };
				let Desc = gpu("GetDesc1", Adapter.GetDesc1())?;
				if Desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
					continue;
				}
				let Name = String::from_utf16_lossy(&Desc.Description).trim_end_matches('\0').to_string();
				match Self::on_adapter(&Adapter.cast::<IDXGIAdapter>().map_err(|E| Error::Gpu(E.to_string()))?, Profile, Format, Name.clone()) {
					Ok(G) => return Ok(G),
					Err(E) => Why = format!("{Name}: {E}"),
				}
			}
			Err(Error::Gpu(format!("no adapter decodes this stream ({Why})")))
		}
	}

	unsafe fn on_adapter(Adapter: &IDXGIAdapter, Profile: &GUID, Format: DXGI_FORMAT, Name: String) -> Result<Gpu> {

		let mut Device = None;
		let mut Context = None;
		gpu(
			"D3D11CreateDevice",
			unsafe {
				D3D11CreateDevice(
					Adapter,
					D3D_DRIVER_TYPE_UNKNOWN,
					HMODULE::default(),
					D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
					Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
					D3D11_SDK_VERSION,
					Some(&mut Device),
					None,
					Some(&mut Context),
				)
			},
		)?;
		let (Device, Context) = (Device.ok_or(Error::Gpu("no device".into()))?, Context.ok_or(Error::Gpu("no context".into()))?);
		let VideoDevice: ID3D11VideoDevice = gpu("ID3D11VideoDevice", Device.cast())?;
		let VideoContext: ID3D11VideoContext = gpu("ID3D11VideoContext", Context.cast())?;
		let N = unsafe { VideoDevice.GetVideoDecoderProfileCount() };
		let mut Found = false;
		for I in 0..N {
			if unsafe { VideoDevice.GetVideoDecoderProfile(I) }.is_ok_and(|G| G == *Profile) {
				Found = true;
			}
		}
		if !Found {
			return Err(Error::Gpu("decoder profile not offered".into()));
		}
		if !gpu("CheckVideoDecoderFormat", unsafe { VideoDevice.CheckVideoDecoderFormat(Profile, Format) })?.as_bool() {
			return Err(Error::Gpu("output format not supported by the decoder".into()));
		}
		Ok(Gpu { lease: None, device: Device, context: Context, video_device: VideoDevice, video_context: VideoContext, adapter_name: Name })

	}

	pub fn wait_idle(&self) -> Result<()> {

		unsafe {
			let Desc = D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 };
			let mut Q = None;
			gpu("CreateQuery", self.device.CreateQuery(&Desc, Some(&mut Q)))?;
			let Q = Q.ok_or(Error::Gpu("no query".into()))?;
			self.context.End(&Q);
			self.context.Flush();
			let mut Done = BOOL(0);
			while !Done.as_bool() {
				gpu("GetData", self.context.GetData(&Q, Some(&mut Done as *mut BOOL as *mut c_void), 4, 0))?;
				if !Done.as_bool() {
					std::thread::sleep(std::time::Duration::from_micros(200));
				}
			}
		}
		Ok(())

	}
}

pub struct HwDecoder {
	pub gpu_adapter: String,
	decoder: ID3D11VideoDecoder,
	views: Vec<ID3D11VideoDecoderOutputView>,
	pub texture: ID3D11Texture2D,
	pub format: DXGI_FORMAT,
	pub width: u32,
	pub height: u32,
	staging: Option<ID3D11Texture2D>,
	pub config_bitstream_raw: u32,
}

pub fn surface_size(Coded: u32) -> u32 {
	Coded.div_ceil(128) * 128
}

impl HwDecoder {
	pub fn new(G: &Gpu, Profile: &GUID, Format: DXGI_FORMAT, CodedWidth: u32, CodedHeight: u32, Surfaces: usize) -> Result<Self> {

		unsafe { G.context.Flush() };
		Self::with_alignment(G, Profile, Format, CodedWidth, CodedHeight, Surfaces, 128, 1)

	}

	#[allow(clippy::too_many_arguments)]
	pub fn with_alignment(G: &Gpu, Profile: &GUID, Format: DXGI_FORMAT, CodedWidth: u32, CodedHeight: u32, Surfaces: usize, Align: u32, ShortRaw: u32) -> Result<Self> {

		let Width = CodedWidth.div_ceil(Align) * Align;
		let Height = CodedHeight.div_ceil(Align) * Align;
		let Desc = D3D11_VIDEO_DECODER_DESC { Guid: *Profile, SampleWidth: Width, SampleHeight: Height, OutputFormat: Format };
		unsafe {
			let N = gpu("GetVideoDecoderConfigCount", G.video_device.GetVideoDecoderConfigCount(&Desc))?;
			let mut Chosen = None;
			for I in 0..N {
				let mut Cfg = D3D11_VIDEO_DECODER_CONFIG::default();
				gpu("GetVideoDecoderConfig", G.video_device.GetVideoDecoderConfig(&Desc, I, &mut Cfg))?;
				log::debug!("decoder config {I}: ConfigBitstreamRaw {}, min render targets {}", Cfg.ConfigBitstreamRaw, Cfg.ConfigMinRenderTargetBuffCount);
				if Cfg.ConfigBitstreamRaw == ShortRaw && Cfg.guidConfigBitstreamEncryption == DXVA_NO_ENCRYPT && Chosen.is_none() {
					Chosen = Some(Cfg);
				}
			}
			let Cfg = Chosen.ok_or(Error::Unsupported("this GPU decodes this codec only with the long slice format"))?;
			let Decoder = gpu("CreateVideoDecoder", G.video_device.CreateVideoDecoder(&Desc, &Cfg))?;

			let Tdesc = D3D11_TEXTURE2D_DESC {
				Width: Width,
				Height: Height,
				MipLevels: 1,
				ArraySize: Surfaces as u32,
				Format: Format,
				SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
				Usage: D3D11_USAGE_DEFAULT,
				BindFlags: (D3D11_BIND_DECODER.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
				CPUAccessFlags: 0,
				MiscFlags: 0,
			};
			let mut Tex = None;
			if G.device.CreateTexture2D(&Tdesc, None, Some(&mut Tex)).is_err() {
				let T2 = D3D11_TEXTURE2D_DESC { BindFlags: D3D11_BIND_DECODER.0 as u32, ..Tdesc };
				gpu("CreateTexture2D", G.device.CreateTexture2D(&T2, None, Some(&mut Tex)))?;
			}
			let Texture = Tex.ok_or(Error::Gpu("no texture".into()))?;
			let mut Views = Vec::with_capacity(Surfaces);
			for I in 0..Surfaces {
				let mut Vd = D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC { DecodeProfile: *Profile, ViewDimension: D3D11_VDOV_DIMENSION_TEXTURE2D, ..Default::default() };
				Vd.Anonymous.Texture2D = D3D11_TEX2D_VDOV { ArraySlice: I as u32 };
				let mut v = None;
				gpu("CreateVideoDecoderOutputView", G.video_device.CreateVideoDecoderOutputView(&Texture, &Vd, Some(&mut v)))?;
				Views.push(v.ok_or(Error::Gpu("no output view".into()))?);
			}
			Ok(Self { gpu_adapter: G.adapter_name.clone(), decoder: Decoder, views: Views, texture: Texture, format: Format, width: Width, height: Height, staging: None, config_bitstream_raw: Cfg.ConfigBitstreamRaw })
		}

	}

	pub fn surfaces(&self) -> usize {
		self.views.len()
	}

	unsafe fn put(G: &Gpu, Dec: &ID3D11VideoDecoder, Ty: D3D11_VIDEO_DECODER_BUFFER_TYPE, Data: &[u8], PadTo: usize) -> Result<usize> {

		let mut Size = 0u32;
		let mut Ptr: *mut c_void = std::ptr::null_mut();
		gpu("GetDecoderBuffer", unsafe { G.video_context.GetDecoderBuffer(Dec, Ty, &mut Size, &mut Ptr) })?;
		let Total = if PadTo > 1 { Data.len().next_multiple_of(PadTo) } else { Data.len() };
		if Total > Size as usize || Ptr.is_null() {
			let _ = unsafe { G.video_context.ReleaseDecoderBuffer(Dec, Ty) };
			return Err(Error::Gpu(format!("decoder buffer type {} holds {Size} bytes, need {Total}", Ty.0)));
		}
		unsafe {
			std::ptr::copy_nonoverlapping(Data.as_ptr(), Ptr as *mut u8, Data.len());
			std::ptr::write_bytes((Ptr as *mut u8).add(Data.len()), 0, Total - Data.len());
		}
		gpu("ReleaseDecoderBuffer", unsafe { G.video_context.ReleaseDecoderBuffer(Dec, Ty) })?;
		Ok(Total)

	}

	pub fn decode(&mut self, G: &Gpu, Surface: usize, PicParams: &[u8], Qmatrix: Option<&[u8]>, Slices: &mut [crate::dxva::SliceShort], Bitstream: &[u8]) -> Result<()> {

		let Padded = Bitstream.len().next_multiple_of(128);
		if let Some(Last) = Slices.last_mut() {
			Last.slice_bytes_in_buffer += (Padded - Bitstream.len()) as u32;
		}
		self.decode_controls(G, Surface, PicParams, Qmatrix, crate::dxva::slice_bytes(Slices), Bitstream)

	}

	pub fn decode_controls(&mut self, G: &Gpu, Surface: usize, PicParams: &[u8], Qmatrix: Option<&[u8]>, Controls: &[u8], Bitstream: &[u8]) -> Result<()> {

		let View = self.views.get(Surface).ok_or(Error::Invalid("surface index"))?;
		let Ctx = &G.video_context;
		unsafe {
			let mut Tries = 0;
			loop {
				match Ctx.DecoderBeginFrame(&self.decoder, View, 0, None) {
					Ok(()) => break,
					Err(E) if (E.code() == DXGI_ERROR_WAS_STILL_DRAWING || E.code() == E_PENDING) && Tries < 2000 => {
						Tries += 1;
						std::thread::sleep(std::time::Duration::from_micros(500));
					}
					Err(E) => return Err(Error::Gpu(format!("DecoderBeginFrame: {E}"))),
				}
			}
			let result = (|| -> Result<()> {
				let mut Descs: Vec<D3D11_VIDEO_DECODER_BUFFER_DESC> = Vec::new();
				let MbCount = (self.width.div_ceil(16) * self.height.div_ceil(16)) as u32;
				let N = Self::put(G, &self.decoder, D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS, PicParams, 1)?;
				Descs.push(D3D11_VIDEO_DECODER_BUFFER_DESC { BufferType: D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS, DataSize: N as u32, ..Default::default() });
				if let Some(Q) = Qmatrix {
					let N = Self::put(G, &self.decoder, D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX, Q, 1)?;
					Descs.push(D3D11_VIDEO_DECODER_BUFFER_DESC { BufferType: D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX, DataSize: N as u32, ..Default::default() });
				}
				let N = Self::put(G, &self.decoder, D3D11_VIDEO_DECODER_BUFFER_BITSTREAM, Bitstream, 128)?;
				let M = Self::put(G, &self.decoder, D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL, Controls, 1)?;
				Descs.push(D3D11_VIDEO_DECODER_BUFFER_DESC { BufferType: D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL, DataSize: M as u32, NumMBsInBuffer: MbCount, ..Default::default() });
				Descs.push(D3D11_VIDEO_DECODER_BUFFER_DESC { BufferType: D3D11_VIDEO_DECODER_BUFFER_BITSTREAM, DataSize: N as u32, NumMBsInBuffer: MbCount, ..Default::default() });
				gpu("SubmitDecoderBuffers", Ctx.SubmitDecoderBuffers(&self.decoder, &Descs))
			})();
			let End = Ctx.DecoderEndFrame(&self.decoder);
			result?;
			gpu("DecoderEndFrame", End)
		}

	}

	pub fn read_back(&mut self, G: &Gpu, Surface: usize, Coded: (u32, u32), Crop: (u32, u32, u32, u32)) -> Result<Planes> {
		unsafe {
			if self.staging.is_none() {
				let D = D3D11_TEXTURE2D_DESC {
					Width: self.width,
					Height: self.height,
					MipLevels: 1,
					ArraySize: 1,
					Format: self.format,
					SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
					Usage: D3D11_USAGE_STAGING,
					BindFlags: 0,
					CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
					MiscFlags: 0,
				};
				let mut t = None;
				gpu("CreateTexture2D (staging)", G.device.CreateTexture2D(&D, None, Some(&mut t)))?;
				self.staging = t;
			}
			let Staging = self.staging.as_ref().unwrap();
			G.context.CopySubresourceRegion(Staging, 0, 0, 0, 0, &self.texture, Surface as u32, None);
			let mut M = D3D11_MAPPED_SUBRESOURCE::default();
			gpu("Map", G.context.Map(Staging, 0, D3D11_MAP_READ, 0, Some(&mut M)))?;
			let High = self.format == DXGI_FORMAT_P010;
			let (L, R, t, B) = Crop;
			let (W, h) = (Coded.0 - L - R, Coded.1 - t - B);
			let Base = M.pData as *const u8;
			let Pitch = M.RowPitch as usize;
			let Sample = |Row: usize, Col: usize, PlaneRow0: usize| -> u16 {
				let P = Base.add((PlaneRow0 + Row) * Pitch + Col * if High { 2 } else { 1 });
				if High { u16::from_le_bytes([*P, *P.add(1)]) >> 6 } else { *P as u16 }
			};
			let mut Y = Vec::with_capacity((W * h) as usize);
			for Row in 0..h as usize {
				for Col in 0..W as usize {
					Y.push(Sample(Row + t as usize, Col + L as usize, 0));
				}
			}
			let (Cw, Ch) = (W.div_ceil(2), h.div_ceil(2));
			let mut Uv = Vec::with_capacity((Cw * Ch * 2) as usize);
			for Row in 0..Ch as usize {
				for Col in 0..(Cw * 2) as usize {
					Uv.push(Sample(Row + t as usize / 2, Col + L as usize, self.height as usize));
				}
			}
			G.context.Unmap(Staging, 0);
			Ok(Planes { width: W, height: h, bit_depth: if High { 10 } else { 8 }, y: Y, uv: Uv })
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planes {
	pub width: u32,
	pub height: u32,
	pub bit_depth: u8,
	pub y: Vec<u16>,
	pub uv: Vec<u16>,
}

pub fn av1_profile(BitDepth: u8) -> Result<(GUID, DXGI_FORMAT)> {
	match BitDepth {
		8 => Ok((D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0, DXGI_FORMAT_NV12)),
		10 => Ok((D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0, DXGI_FORMAT_P010)),
		_ => Err(Error::Unsupported("AV1 bit depth other than 8 and 10")),
	}
}

pub fn vp9_profile(BitDepth: u8) -> Result<(GUID, DXGI_FORMAT)> {
	match BitDepth {
		8 => Ok((D3D11_DECODER_PROFILE_VP9_VLD_PROFILE0, DXGI_FORMAT_NV12)),
		10 => Ok((D3D11_DECODER_PROFILE_VP9_VLD_10BIT_PROFILE2, DXGI_FORMAT_P010)),
		_ => Err(Error::Unsupported("VP9 bit depth other than 8 and 10")),
	}
}
