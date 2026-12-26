use std::ffi::c_void;

use super::{LookParams, MAX_LENSES, Shadow, luma};

use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_IEEE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
	D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
	D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_TEXTURE2D, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
use windows::core::{Interface, PCSTR};

type R<T> = windows::core::Result<T>;

pub(super) const SHADER_SRC: &str = include_str!("glass.hlsl");

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Look {
	pub depth: f32,
	pub bezel: f32,
	pub max_bezel: f32,
	pub zoom: f32,
	pub dispersion: f32,
	pub blur: f32,
	pub saturate: f32,
	pub lum: f32,
	pub contrast: f32,
	pub tint: [f32; 4],
	pub rim: f32,
	pub rim_width: f32,
	pub shade: f32,
	pub light: f32,
	pub rim_frost: f32,
	pub lens: LensLook,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LensLook {
	pub frost: f32,
	pub rim_max: f32,
	pub rim_frac: f32,
	pub depth: f32,
	pub zoom: f32,
	pub bright: f32,
	pub tint: [f32; 4],
	pub highlight: f32,
	pub dark_line: f32,
	pub shadow: f32,
	pub shadow_dy: f32,
	pub shadow_blur: f32,
}

impl LensLook {
	pub(super) fn regular(Dark: bool, PaneTint: f32) -> LensLook {
		LensLook {
			frost: 4.0,
			rim_max: 10.0,
			rim_frac: 0.45,
			depth: 0.9,
			zoom: 1.04,
			bright: 1.08,
			tint: [1.0, 1.0, 1.0, if Dark { 0.10 } else { PaneTint + (1.0 - PaneTint) * 0.4 }],
			highlight: 0.6,
			dark_line: 0.2,
			shadow: 0.22,
			shadow_dy: 1.5,
			shadow_blur: 8.0,
		}
	}
}

fn piece(V: f32, At: f32, Lo: f32, Def: f32, Hi: f32) -> f32 {
	if V <= At { Def + (Def - Lo) * (V / At - 1.0) } else { Def + (Hi - Def) * ((V - At) / (100.0 - At)) }
}

pub(super) const RIM_BOUND_BELOW: f32 = 160.0;
pub(super) const RIM_SHARE_MAX: f32 = 1.0 / 3.0;

#[cfg(test)]
pub(super) fn rim_width(Look: &Look, ShortSideCss: f32) -> f32 {
	4.0f32.max(Look.max_bezel.min(ShortSideCss * Look.bezel))
}

impl Look {
	pub(super) fn sized(self, ShortSideCss: f32) -> Look {

		if ShortSideCss.is_nan() || ShortSideCss >= RIM_BOUND_BELOW {
			return self;
		}
		Look { bezel: self.bezel.min(RIM_SHARE_MAX), ..self }

	}

	pub(super) fn rim_capped(self, Cap: Option<f32>) -> Look {
		match Cap {
			Some(C) if C.is_finite() => Look { max_bezel: self.max_bezel.min(C.max(4.0)), ..self },
			_ => self,
		}
	}

	pub(super) fn regular(Dark: bool, P: &LookParams) -> Look {

		let P = P.clamped();
		let D = LookParams::DEFAULT;
		let (TintAlpha, Lum) = if Dark {
			(piece(P.tint, D.tint, 0.0, 0.10, 0.20), piece(P.tint, D.tint, 1.0, 0.80, 0.60))
		} else {
			(piece(P.tint, D.tint, 0.0, 0.70, 0.92), 1.0)
		};
		Look {
			depth: piece(P.refraction, D.refraction, 0.0, 1.6, 2.4),
			bezel: 0.421,
			max_bezel: 44.0,
			zoom: 1.0,
			dispersion: 0.0,
			blur: piece(P.frost, D.frost, 0.0, 10.351, 20.0),
			saturate: piece(P.saturation, D.saturation, 1.0, 2.252, 3.0),
			lum: Lum,
			contrast: if Dark { 1.0 } else { 0.9 },
			tint: if Dark { [20.0 / 255.0, 20.0 / 255.0, 24.0 / 255.0, TintAlpha] } else { [1.0, 1.0, 1.0, TintAlpha] },
			rim: 0.25,
			rim_width: 0.3,
			shade: 0.03,
			light: -135.0,
			rim_frost: 0.12,
			lens: LensLook::regular(Dark, TintAlpha),
		}

	}
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Cb {
	pub win: [f32; 4],
	pub reg: [f32; 4],
	pub shape: [f32; 4],
	pub a: [f32; 4],
	pub b: [f32; 4],
	pub c: [f32; 4],
	pub d: [f32; 4],
	pub tint: [f32; 4],
	pub pass: [f32; 4],
	pub ext: [f32; 4],
	pub sub: [f32; 4],
	pub opt: [f32; 4],
	pub lens_a: [f32; 4],
	pub lens_b: [f32; 4],
	pub lens_c: [f32; 4],
	pub lens_t: [f32; 4],
	pub lens: [[f32; 4]; 3 * MAX_LENSES],
	pub rim_edge: [f32; 4],
	pub clip: [f32; 4],
	pub effect: [f32; 4],
	pub ear: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(super) struct LensDraw {
	pub rect: [f32; 4],
	pub clip: [f32; 4],
	pub radius: f32,
	pub opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(super) struct LensList {
	pub n: usize,
	pub l: [LensDraw; MAX_LENSES],
}

impl LensList {
	pub(super) fn from_draws(It: impl IntoIterator<Item = LensDraw>) -> LensList {

		let mut Out = LensList::default();
		for D in It {
			let Finite = D.rect.iter().chain(&D.clip).chain([&D.radius, &D.opacity]).all(|V| V.is_finite());
			if Finite && D.rect[2] > 0.0 && D.rect[3] > 0.0 && D.opacity > 0.0 && Out.n < MAX_LENSES {
				Out.l[Out.n] = LensDraw { opacity: D.opacity.min(1.0), ..D };
				Out.n += 1;
			}
		}
		Out

	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Geometry {
	pub w: u32,
	pub h: u32,
	pub origin: (i32, i32),
	pub scale: f32,
	pub radius_px: f32,
	pub cut_corners: bool,
	pub shape: Option<[f32; 4]>,
	pub shadow: Option<Shadow>,
	pub notch_ear: Option<[f32; 2]>,
}

impl Geometry {
	pub(super) fn glass_rect(&self) -> [f32; 4] {
		match self.shape {
			None => [0.0, 0.0, self.w as f32, self.h as f32],
			Some(S) => clamp_rect(S, self.w as f32, self.h as f32),
		}
	}

	pub(super) fn centre_shift(&self) -> [f32; 2] {

		let [X, Y, W, H] = self.glass_rect();
		[X + W / 2.0 - self.w as f32 / 2.0, Y + H / 2.0 - self.h as f32 / 2.0]

	}
}

pub(super) fn clamp_rect(R: [f32; 4], W: f32, H: f32) -> [f32; 4] {

	if !R.iter().all(|V| V.is_finite()) {
		return [0.0; 4];
	}
	let (X0, Y0) = (R[0].clamp(0.0, W), R[1].clamp(0.0, H));
	let (X1, Y1) = ((R[0] + R[2].max(0.0)).clamp(0.0, W), (R[1] + R[3].max(0.0)).clamp(0.0, H));
	[X0, Y0, (X1 - X0).max(0.0), (Y1 - Y0).max(0.0)]

}

pub(super) fn region_pad(Scale: f32) -> u32 {
	(96.0 * Scale).round().max(1.0) as u32
}

fn make_cb(G: &Geometry, Look: &Look, Src: (u32, u32), Region: &Region, Check: bool) -> Cb {

	let S = G.scale;
	let Pad = Region.pad;
	let [_, Gy, Gw, Gh] = G.glass_rect();
	let Sub = G.centre_shift();
	let Sh = G.shadow.map_or([0.0; 3], |Sh| [Sh.opacity, Sh.dy, Sh.blur]);
	let Ear = match (G.shape, G.notch_ear) {
		(Some(_), Some([Size, Top])) if Size > 1.0 => [Size / S, (Top - (Gy + Gh / 2.0)) / S, 0.0, 0.0],
		_ => [0.0; 4],
	};
	Cb {
		win: [G.w as f32, G.h as f32, Region.w as f32, Region.h as f32],
		reg: [(G.origin.0 - Pad as i32) as f32, (G.origin.1 - Pad as i32) as f32, Src.0 as f32, Src.1 as f32],
		shape: [(Gw / (2.0 * S)).max(1e-3), (Gh / (2.0 * S)).max(1e-3), G.radius_px / S, S],
		a: [Look.depth, Look.bezel, Look.max_bezel, Look.zoom],
		b: [Look.dispersion, Look.blur, Look.saturate, Look.lum],
		c: [Look.contrast, Look.rim, Look.rim_width, Look.shade],
		d: [Look.light, Sh[0], Sh[1], Sh[2]],
		tint: Look.tint,
		pass: [0.0; 4],
		ext: [Check as u8 as f32, 0.0, Pad as f32, 0.0],
		sub: [Sub[0], Sub[1], 0.0, 0.0],
		opt: [(!(G.cut_corners || G.shape.is_some())) as u8 as f32, Look.rim_frost, 0.0, 0.0],
		rim_edge: [1.0; 4],
		clip: [-1.0; 4],
		effect: [1.0, 0.0, 0.0, 0.0],
		ear: Ear,
		..Cb::default()
	}

}

pub(super) struct Gpu {
	pub dev: ID3D11Device,
	pub ctx: ID3D11DeviceContext,
}

impl Gpu {
	pub(super) unsafe fn on_adapter(Ad: &windows::Win32::Graphics::Dxgi::IDXGIAdapter1) -> R<Gpu> {

		let Adapter: IDXGIAdapter = Ad.cast()?;
		Gpu::create(Some(&Adapter), D3D_DRIVER_TYPE_UNKNOWN)

	}

	pub(super) unsafe fn offscreen(ForceWarp: bool) -> R<Gpu> {

		if !ForceWarp {
			match Gpu::create(None, D3D_DRIVER_TYPE_HARDWARE) {
				Ok(G) => return Ok(G),
				Err(E) => log::debug!("glass: no hardware device for the offscreen picture ({E}); using WARP"),
			}
		}
		Gpu::create(None, D3D_DRIVER_TYPE_WARP)

	}

	unsafe fn create(Adapter: Option<&IDXGIAdapter>, Kind: D3D_DRIVER_TYPE) -> R<Gpu> {

		let (mut Dev, mut Ctx) = (None, None);
		D3D11CreateDevice(
			Adapter,
			Kind,
			HMODULE::default(),
			D3D11_CREATE_DEVICE_BGRA_SUPPORT,
			Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
			D3D11_SDK_VERSION,
			Some(&mut Dev),
			None,
			Some(&mut Ctx),
		)?;
		match (Dev, Ctx) {
			(Some(Dev), Some(Ctx)) => Ok(Gpu { dev: Dev, ctx: Ctx }),
			_ => Err(fail()),
		}

	}
}

pub(super) unsafe fn compile(Entry: &str, Target: &str, ExtraFlags: u32) -> Result<Vec<u8>, String> {

	let (mut Blob, mut Failure): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
	let (N, E, T) = ("glass.hlsl\0", format!("{Entry}\0"), format!("{Target}\0"));
	let R = D3DCompile(
		SHADER_SRC.as_ptr() as *const c_void,
		SHADER_SRC.len(),
		PCSTR(N.as_ptr()),
		None,
		None,
		PCSTR(E.as_ptr()),
		PCSTR(T.as_ptr()),
		D3DCOMPILE_OPTIMIZATION_LEVEL3 | ExtraFlags,
		0,
		&mut Blob,
		Some(&mut Failure),
	);
	if let Err(Er) = R {
		let M = Failure
			.map(|B| String::from_utf8_lossy(std::slice::from_raw_parts(B.GetBufferPointer() as *const u8, B.GetBufferSize())).into_owned())
			.unwrap_or_default();
		return Err(format!("shader {Entry}: {Er}: {M}"));
	}
	let B = Blob.ok_or_else(|| format!("shader {Entry}: no output"))?;
	Ok(std::slice::from_raw_parts(B.GetBufferPointer() as *const u8, B.GetBufferSize()).to_vec())

}

pub(super) struct Renderer {
	pub g: Gpu,
	vs: ID3D11VertexShader,
	ps_crop: ID3D11PixelShader,
	ps_down: ID3D11PixelShader,
	ps_glass: ID3D11PixelShader,
	cb: ID3D11Buffer,
	smp: ID3D11SamplerState,
	smp_ani: ID3D11SamplerState,
	scissor: ID3D11RasterizerState,
}

pub(super) mod embedded {
	pub const VS_MAIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/vs_main.dxbc"));
	pub const PS_CROP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ps_crop.dxbc"));
	pub const PS_DOWN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ps_down.dxbc"));
	pub const PS_GLASS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ps_glass.dxbc"));
	pub const PS_GLASS_STRICT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ps_glass_strict.dxbc"));
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Shaders {
	Embedded,
	#[cfg(test)]
	Compile,
}

unsafe fn create_vs(Dev: &ID3D11Device, Bytes: &[u8]) -> Result<ID3D11VertexShader, String> {

	let mut Vs = None;
	Dev.CreateVertexShader(Bytes, None::<&ID3D11ClassLinkage>, Some(&mut Vs)).map_err(|E| format!("CreateVertexShader: {E}"))?;
	Vs.ok_or_else(|| "CreateVertexShader: no shader".to_string())

}

unsafe fn create_ps(Dev: &ID3D11Device, Bytes: &[u8], Entry: &str) -> Result<ID3D11PixelShader, String> {

	let mut Ps = None;
	Dev.CreatePixelShader(Bytes, None::<&ID3D11ClassLinkage>, Some(&mut Ps)).map_err(|E| format!("CreatePixelShader {Entry}: {E}"))?;
	Ps.ok_or_else(|| format!("CreatePixelShader {Entry}: no shader"))

}

impl Renderer {
	pub(super) unsafe fn new(G: Gpu, Strict: bool) -> Result<Renderer, String> {
		Renderer::with_shaders(G, Strict, Shaders::Embedded)
	}

	pub(super) unsafe fn with_shaders(G: Gpu, Strict: bool, From: Shaders) -> Result<Renderer, String> {

		let Prebuilt = |Bytes: &'static [u8]| if From == Shaders::Embedded { Bytes } else { &[] };
		let Mkps = |Bytes: &'static [u8], Entry: &str, Flags: u32| -> Result<ID3D11PixelShader, String> {
			let Bytes = Prebuilt(Bytes);
			if !Bytes.is_empty() {
				match create_ps(&G.dev, Bytes, Entry) {
					Ok(Ps) => return Ok(Ps),
					Err(E) => log::warn!("glass: the device refused a shader made at build time ({E}); compiling it"),
				}
			}
			create_ps(&G.dev, &compile(Entry, "ps_5_0", Flags)?, Entry)
		};
		let Vs = match Prebuilt(embedded::VS_MAIN) {
			B if !B.is_empty() => create_vs(&G.dev, B).or_else(|E| {
				log::warn!("glass: the device refused the vertex shader made at build time ({E}); compiling it");
				create_vs(&G.dev, &compile("VSMain", "vs_5_0", 0)?)
			})?,
			_ => create_vs(&G.dev, &compile("VSMain", "vs_5_0", 0)?)?,
		};
		let PsCrop = Mkps(embedded::PS_CROP, "PSCrop", 0)?;
		let PsDown = Mkps(embedded::PS_DOWN, "PSDown", 0)?;
		let PsGlass =
			if Strict { Mkps(embedded::PS_GLASS_STRICT, "PSGlass", D3DCOMPILE_IEEE_STRICTNESS)? } else { Mkps(embedded::PS_GLASS, "PSGlass", 0)? };
		let (mut Cbuf, mut Smp, mut SmpAni) = (None, None, None);
		G.dev
			.CreateBuffer(
				&D3D11_BUFFER_DESC {
					ByteWidth: size_of::<Cb>() as u32,
					Usage: D3D11_USAGE_DEFAULT,
					BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
					CPUAccessFlags: 0,
					MiscFlags: 0,
					StructureByteStride: 0,
				},
				None,
				Some(&mut Cbuf),
			)
			.map_err(|E| format!("CreateBuffer: {E}"))?;
		let Sampler = |Filter: D3D11_FILTER, Aniso: u32| D3D11_SAMPLER_DESC {
			Filter: Filter,
			AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
			AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
			AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
			MaxAnisotropy: Aniso,
			ComparisonFunc: D3D11_COMPARISON_NEVER,
			MaxLOD: f32::MAX,
			..Default::default()
		};
		G.dev.CreateSamplerState(&Sampler(D3D11_FILTER_MIN_MAG_MIP_LINEAR, 1), Some(&mut Smp)).map_err(|E| format!("CreateSamplerState: {E}"))?;
		G.dev.CreateSamplerState(&Sampler(D3D11_FILTER_ANISOTROPIC, 16), Some(&mut SmpAni)).map_err(|E| format!("CreateSamplerState: {E}"))?;
		let mut Scissor = None;
		G.dev
			.CreateRasterizerState(
				&D3D11_RASTERIZER_DESC {
					FillMode: D3D11_FILL_SOLID,
					CullMode: D3D11_CULL_NONE,
					DepthClipEnable: true.into(),
					ScissorEnable: true.into(),
					..Default::default()
				},
				Some(&mut Scissor),
			)
			.map_err(|E| format!("CreateRasterizerState: {E}"))?;
		match (Cbuf, Smp, SmpAni, Scissor) {
			(Some(Cb), Some(Smp), Some(SmpAni), Some(Scissor)) => Ok(Renderer { g: G, vs: Vs, ps_crop: PsCrop, ps_down: PsDown, ps_glass: PsGlass, cb: Cb, smp: Smp, smp_ani: SmpAni, scissor: Scissor }),
			_ => Err("D3D11 returned no object".into()),
		}

	}

	unsafe fn pass(&self, Ps: &ID3D11PixelShader, Rtv: &ID3D11RenderTargetView, W: u32, H: u32, Srv: &ID3D11ShaderResourceView, Cb: &Cb) {

		let C = &self.g.ctx;
		C.PSSetShaderResources(0, Some(&[None]));
		C.UpdateSubresource(&self.cb, 0, None, Cb as *const Cb as *const c_void, 0, 0);
		C.OMSetRenderTargets(Some(&[Some(Rtv.clone())]), None::<&ID3D11DepthStencilView>);
		C.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: W as f32, Height: H as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
		C.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
		C.VSSetShader(&self.vs, None);
		C.PSSetShader(Ps, None);
		C.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
		C.PSSetShaderResources(0, Some(&[Some(Srv.clone())]));
		C.PSSetSamplers(0, Some(&[Some(self.smp.clone()), Some(self.smp_ani.clone())]));
		C.Draw(3, 0);

	}

	pub(super) unsafe fn unbind(&self) {

		self.g.ctx.PSSetShaderResources(0, Some(&[None]));
		self.g.ctx.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);

	}
}

pub(super) unsafe fn tex2d(G: &Gpu, W: u32, H: u32, Mips: u32, Fmt: DXGI_FORMAT, Bind: u32) -> R<ID3D11Texture2D> {

	let mut T = None;
	G.dev.CreateTexture2D(
		&D3D11_TEXTURE2D_DESC {
			Width: W,
			Height: H,
			MipLevels: Mips,
			ArraySize: 1,
			Format: Fmt,
			SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
			Usage: D3D11_USAGE_DEFAULT,
			BindFlags: Bind,
			CPUAccessFlags: 0,
			MiscFlags: 0,
		},
		None,
		Some(&mut T),
	)?;
	T.ok_or_else(fail)

}

pub(super) unsafe fn rtv_mip(G: &Gpu, T: &ID3D11Texture2D, Fmt: DXGI_FORMAT, Mip: u32) -> R<ID3D11RenderTargetView> {

	let mut V = None;
	G.dev.CreateRenderTargetView(
		T,
		Some(&D3D11_RENDER_TARGET_VIEW_DESC {
			Format: Fmt,
			ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
			Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: Mip } },
		}),
		Some(&mut V),
	)?;
	V.ok_or_else(fail)

}

pub(super) unsafe fn offscreen_target(G: &Gpu, W: u32, H: u32) -> R<ID3D11RenderTargetView> {

	let T = tex2d(G, W, H, 1, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET.0 as u32)?;
	rtv_mip(G, &T, DXGI_FORMAT_B8G8R8A8_UNORM, 0)

}

unsafe fn srv_mip(G: &Gpu, T: &ID3D11Texture2D, Fmt: DXGI_FORMAT, Mip: u32, Count: u32) -> R<ID3D11ShaderResourceView> {

	let mut V = None;
	G.dev.CreateShaderResourceView(
		T,
		Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
			Format: Fmt,
			ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
			Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: Mip, MipLevels: Count } },
		}),
		Some(&mut V),
	)?;
	V.ok_or_else(fail)

}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Rotation {
	#[default]
	Identity,
	Deg90,
	Deg180,
	Deg270,
}

impl Rotation {
	pub(super) fn code(self) -> f32 {
		match self {
			Rotation::Identity => 0.0,
			Rotation::Deg90 => 1.0,
			Rotation::Deg180 => 2.0,
			Rotation::Deg270 => 3.0,
		}
	}

	pub(super) fn swaps_axes(self) -> bool {
		matches!(self, Rotation::Deg90 | Rotation::Deg270)
	}
}

pub(super) struct Source {
	pub tex: ID3D11Texture2D,
	pub srv: ID3D11ShaderResourceView,
	pub w: u32,
	pub h: u32,
	pub hdr: Option<f32>,
	pub rotation: Rotation,
}

impl Source {
	pub(super) unsafe fn new(G: &Gpu, W: u32, H: u32, Data: Option<&[u8]>) -> R<Source> {

		let Tex = tex2d(G, W, H, 1, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_SHADER_RESOURCE.0 as u32)?;
		if let Some(D) = Data {
			G.ctx.UpdateSubresource(&Tex, 0, None, D.as_ptr() as *const c_void, W * 4, 0);
		}
		let Srv = srv_mip(G, &Tex, DXGI_FORMAT_B8G8R8A8_UNORM, 0, 1)?;
		Ok(Source { tex: Tex, srv: Srv, w: W, h: H, hdr: None, rotation: Rotation::Identity })

	}

	pub(super) unsafe fn new_hdr(G: &Gpu, W: u32, H: u32, SdrWhite: f32) -> R<Source> {

		let Tex = tex2d(G, W, H, 1, DXGI_FORMAT_R16G16B16A16_FLOAT, D3D11_BIND_SHADER_RESOURCE.0 as u32)?;
		let Srv = srv_mip(G, &Tex, DXGI_FORMAT_R16G16B16A16_FLOAT, 0, 1)?;
		Ok(Source { tex: Tex, srv: Srv, w: W, h: H, hdr: Some(SdrWhite), rotation: Rotation::Identity })

	}

	pub(super) fn desktop_size(&self) -> (u32, u32) {
		if self.rotation.swaps_axes() { (self.h, self.w) } else { (self.w, self.h) }
	}
}

fn mark_source(Cb: &mut Cb, Src: &Source) {

	match Src.hdr {
		Some(White) => {
			Cb.opt[2] = 1.0;
			Cb.opt[3] = White;
		}
		None => {
			Cb.opt[2] = 0.0;
			Cb.opt[3] = 1.0;
		}
	}
	Cb.pass[0] = Src.rotation.code();

}

pub(super) struct Region {
	pub w: u32,
	pub h: u32,
	pub pad: u32,
	levels: u32,
	tex: ID3D11Texture2D,
	rtv: Vec<ID3D11RenderTargetView>,
	srv: Vec<ID3D11ShaderResourceView>,
	full_srv: ID3D11ShaderResourceView,
	guard_level: u32,
	staging: ID3D11Texture2D,
}

pub(super) fn region_size(W: u32, H: u32, Pad: u32) -> (u32, u32) {

	let Up = |N: u32| N.div_ceil(256u32).max(1) * 256u32;
	(Up(W + 2 * Pad), Up(H + 2 * Pad))

}

impl Region {
	pub(super) unsafe fn new(G: &Gpu, W: u32, H: u32, Pad: u32) -> R<Region> {

		let Fmt = DXGI_FORMAT_R10G10B10A2_UNORM;
		let (Rw, Rh) = region_size(W, H, Pad);
		let Levels = 9u32.min(32 - Rw.min(Rh).leading_zeros());
		let Tex = tex2d(G, Rw, Rh, Levels, Fmt, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32)?;
		let (mut Rtv, mut Srv) = (vec![], vec![]);
		for M in 0..Levels {
			Rtv.push(rtv_mip(G, &Tex, Fmt, M)?);
			Srv.push(srv_mip(G, &Tex, Fmt, M, 1)?);
		}
		let FullSrv = srv_mip(G, &Tex, Fmt, 0, Levels)?;
		let GuardLevel = (0..Levels).find(|&L| (Rw >> L) <= 160u32).unwrap_or(Levels - 1);
		let mut D = D3D11_TEXTURE2D_DESC::default();
		Tex.GetDesc(&mut D);
		D.Width = (Rw >> GuardLevel).max(1);
		D.Height = (Rh >> GuardLevel).max(1);
		D.MipLevels = 1;
		D.Usage = D3D11_USAGE_STAGING;
		D.BindFlags = 0;
		D.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
		D.MiscFlags = 0;
		let mut St = None;
		G.dev.CreateTexture2D(&D, None, Some(&mut St))?;
		let Staging = St.ok_or_else(fail)?;
		Ok(Region { w: Rw, h: Rh, pad: Pad, levels: Levels, tex: Tex, rtv: Rtv, srv: Srv, full_srv: FullSrv, guard_level: GuardLevel, staging: Staging })

	}

	pub(super) fn fits(&self, W: u32, H: u32, Pad: u32) -> bool {
		self.pad == Pad && (self.w, self.h) == region_size(W, H, Pad)
	}

	pub(super) unsafe fn read_back(&self, G: &Gpu, Glass: [f32; 4]) -> R<Readback> {

		let L = self.guard_level;
		G.ctx.CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &self.tex, L, None);
		let mut M = D3D11_MAPPED_SUBRESOURCE::default();
		G.ctx.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut M))?;
		let (Lw, Lh) = ((self.w >> L).max(1), (self.h >> L).max(1));
		let (X0, X1, Y0, Y1) = fingerprint_texels(Glass, self.pad, L, (Lw, Lh));
		let mut H: u64 = 0xcbf2_9ce4_8422_2325;
		for Y in Y0..Y1 {
			let Row = std::slice::from_raw_parts((M.pData as *const u8).add((Y * M.RowPitch) as usize + (X0 * 4) as usize), ((X1 - X0) * 4) as usize);
			let (Words, _) = Row.as_chunks::<4>();
			for Px in Words {
				H = (H ^ u32::from_le_bytes(*Px) as u64).wrapping_mul(0x0100_0000_01b3);
			}
		}
		let Rect = luma::glass_texels(L, self.pad, Glass, Lw, Lh);
		let Pitch = M.RowPitch as usize;
		let Luma = if Rect.2 > Rect.0 && Rect.3 > Rect.1 {
			let Len = Pitch * (Rect.3 as usize - 1) + Rect.2 as usize * 4;
			luma::mean_luma(std::slice::from_raw_parts(M.pData as *const u8, Len), Pitch, Rect)
		} else {
			None
		};
		G.ctx.Unmap(&self.staging, 0);
		Ok(Readback { hash: H, luma: Luma })

	}

	#[cfg(test)]
	pub(super) unsafe fn fingerprint(&self, G: &Gpu, Glass: [f32; 4]) -> R<u64> {
		Ok(self.read_back(G, Glass)?.hash)
	}
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Readback {
	pub hash: u64,
	pub luma: Option<f32>,
}

pub(super) fn fingerprint_texels(Glass: [f32; 4], Pad: u32, Level: u32, Size: (u32, u32)) -> (u32, u32, u32, u32) {

	let Step = (1u32 << Level) as f32;
	let Span = |Start: f32, Len: f32, Full: u32| {
		let Lo = ((Start.max(0.0) / Step).floor() as u32).min(Full);
		let Hi = (((Start.max(0.0) + Len + 2.0 * Pad as f32) / Step).ceil() as u32).min(Full);
		(Lo, Hi.max(Lo))
	};
	let (X0, X1) = Span(Glass[0], Glass[2], Size.0);
	let (Y0, Y1) = Span(Glass[1], Glass[3], Size.1);
	(X0, X1, Y0, Y1)

}

fn fail() -> windows::core::Error {
	windows::Win32::Foundation::E_FAIL.into()
}

#[derive(Clone)]
pub(super) struct Prepared {
	cb: Cb,
}

impl Prepared {
	pub(super) fn set_lenses(&mut self, Look: &Look, Lenses: &LensList) {

		let (L, Cb) = (&Look.lens, &mut self.cb);
		Cb.lens_a = [Lenses.n as f32, L.frost, L.zoom, L.depth];
		Cb.lens_b = [L.rim_max, L.rim_frac, L.bright, L.highlight];
		Cb.lens_c = [L.dark_line, L.shadow, L.shadow_dy, L.shadow_blur];
		Cb.lens_t = L.tint;
		Cb.lens = Default::default();
		for (I, D) in Lenses.l[..Lenses.n].iter().enumerate() {
			let [X, Y, W, H] = D.rect;
			let [Cx, Cy, Cw, Ch] = D.clip;
			Cb.lens[I] = [X + W * 0.5, Y + H * 0.5, W * 0.5, H * 0.5];
			Cb.lens[MAX_LENSES + I] = [Cx, Cy, Cx + Cw, Cy + Ch];
			Cb.lens[2 * MAX_LENSES + I] = [D.radius, D.opacity, 0.0, 0.0];
		}

	}

	pub(super) fn set_effects(&mut self, Effects: super::GlassEffects, _scale: f32) {

		self.cb.rim_edge = Effects.rim_edges;
		self.cb.clip = Effects.clip_rect.unwrap_or([-1.0; 4]);
		self.cb.effect = [Effects.opacity, Effects.acrylic, Effects.blur_under, Effects.blur_under_dark];

	}
}

pub(super) fn reuse(Region: &Region, Src: &Source, Geo: &Geometry, Look: &Look) -> Prepared {
	Prepared { cb: make_cb(Geo, Look, Src.desktop_size(), Region, false) }
}

pub(super) unsafe fn prep(R: &Renderer, Region: &Region, Src: &Source, Geo: &Geometry, Look: &Look, Check: bool) -> Prepared {
	prep_with(R, Region, Src, &[], Geo, Look, Check)
}

pub(super) fn other_monitor_crop(Origin: (i32, i32), Pad: u32, Region: (u32, u32), Delta: (i32, i32), Src: (u32, u32)) -> Option<([f32; 2], [u32; 4])> {

	let (Ox, Oy) = (Origin.0 - Pad as i32 - Delta.0, Origin.1 - Pad as i32 - Delta.1);
	let X0 = (-Ox).clamp(0, Region.0 as i32);
	let Y0 = (-Oy).clamp(0, Region.1 as i32);
	let X1 = (Src.0 as i32 - Ox).clamp(0, Region.0 as i32);
	let Y1 = (Src.1 as i32 - Oy).clamp(0, Region.1 as i32);
	(X1 > X0 && Y1 > Y0).then_some(([Ox as f32, Oy as f32], [X0 as u32, Y0 as u32, X1 as u32, Y1 as u32]))

}

pub(super) unsafe fn prep_with(R: &Renderer, Region: &Region, Src: &Source, Extra: &[(&Source, (i32, i32))], Geo: &Geometry, Look: &Look, Check: bool) -> Prepared {

	let mut Cb = make_cb(Geo, Look, Src.desktop_size(), Region, Check);
	mark_source(&mut Cb, Src);
	R.pass(&R.ps_crop, &Region.rtv[0], Region.w, Region.h, &Src.srv, &Cb);
	if !Extra.is_empty() {
		let C = &R.g.ctx;
		for (Other, Delta) in Extra {
			let (Ow, Oh) = Other.desktop_size();
			let Some((Reg, [X0, Y0, X1, Y1])) = other_monitor_crop(Geo.origin, Region.pad, (Region.w, Region.h), *Delta, (Ow, Oh)) else { continue };
			let mut Ocb = Cb;
			Ocb.reg = [Reg[0], Reg[1], Ow as f32, Oh as f32];
			mark_source(&mut Ocb, Other);
			C.RSSetState(&R.scissor);
			C.RSSetScissorRects(Some(&[RECT { left: X0 as i32, top: Y0 as i32, right: X1 as i32, bottom: Y1 as i32 }]));
			R.pass(&R.ps_crop, &Region.rtv[0], Region.w, Region.h, &Other.srv, &Ocb);
		}
		C.RSSetState(None);
	}
	for M in 1..Region.levels as usize {
		let (Sw, Sh) = ((Region.w >> (M - 1)).max(1), (Region.h >> (M - 1)).max(1));
		let (Dw, Dh) = ((Region.w >> M).max(1), (Region.h >> M).max(1));
		Cb.pass = [1.0 / Sw as f32, 1.0 / Sh as f32, Dw as f32, Dh as f32];
		R.pass(&R.ps_down, &Region.rtv[M], Dw, Dh, &Region.srv[M - 1], &Cb);
	}
	Prepared { cb: Cb }

}

pub(super) unsafe fn glass_pass(R: &Renderer, Region: &Region, P: &Prepared, Geo: &Geometry, Rtv: &ID3D11RenderTargetView) {

	R.pass(&R.ps_glass, Rtv, Geo.w, Geo.h, &Region.full_srv, &P.cb);
	R.unbind();

}

pub(super) unsafe fn readback(G: &Gpu, Tex: &ID3D11Texture2D, W: u32, H: u32, Bpp: u32) -> R<Vec<u8>> {

	let mut D = D3D11_TEXTURE2D_DESC::default();
	Tex.GetDesc(&mut D);
	D.Usage = D3D11_USAGE_STAGING;
	D.BindFlags = 0;
	D.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
	D.MiscFlags = 0;
	let mut St = None;
	G.dev.CreateTexture2D(&D, None, Some(&mut St))?;
	let St = St.ok_or_else(fail)?;
	G.ctx.CopyResource(&St, Tex);
	let mut M = D3D11_MAPPED_SUBRESOURCE::default();
	G.ctx.Map(&St, 0, D3D11_MAP_READ, 0, Some(&mut M))?;
	let mut Out = Vec::with_capacity((W * H * Bpp) as usize);
	for Y in 0..H {
		Out.extend_from_slice(std::slice::from_raw_parts((M.pData as *const u8).add((Y * M.RowPitch) as usize), (W * Bpp) as usize));
	}
	G.ctx.Unmap(&St, 0);
	Ok(Out)

}

pub(super) struct Opts {
	pub look: Look,
	pub force_warp: bool,
}

pub(super) fn render(SrcBgra: &[u8], SrcW: u32, SrcH: u32, Rect: (i32, i32, u32, u32), RadiusPx: f32, Scale: f32, Opts: &Opts) -> Result<Vec<u8>, String> {

	let mut V = render_frames(SrcBgra, (SrcW, SrcH), &free_standing(Rect, RadiusPx, Scale), Opts, &[LensList::default()])?;
	V.pop().ok_or_else(|| "no picture".to_string())

}

pub(super) fn free_standing(Rect: (i32, i32, u32, u32), RadiusPx: f32, Scale: f32) -> Geometry {
	Geometry { w: Rect.2, h: Rect.3, origin: (Rect.0, Rect.1), scale: Scale, radius_px: RadiusPx, cut_corners: true, shape: None, shadow: None, notch_ear: None }
}

pub(super) fn render_frames(SrcBgra: &[u8], Src: (u32, u32), Geo: &Geometry, Opts: &Opts, Frames: &[LensList]) -> Result<Vec<Vec<u8>>, String> {

	let (Look, ForceWarp) = (&Opts.look, Opts.force_warp);
	let ((SrcW, SrcH), (W, H)) = (Src, (Geo.w, Geo.h));
	if SrcW == 0 || SrcH == 0 || W == 0 || H == 0 || SrcW > 16384u32 || SrcH > 16384u32 || W > 16384u32 || H > 16384u32 {
		return Err(format!("picture {SrcW}x{SrcH} or rectangle {W}x{H} is empty or too large"));
	}
	if SrcBgra.len() as u64 != SrcW as u64 * SrcH as u64 * 4 {
		return Err(format!("the picture has {} bytes, {SrcW}x{SrcH} BGRA needs {}", SrcBgra.len(), SrcW as u64 * SrcH as u64 * 4));
	}
	if !(Geo.scale.is_finite() && Geo.scale > 0.0 && Geo.radius_px.is_finite() && Geo.radius_px >= 0.0) {
		return Err("scale must be positive and the radius not negative".into());
	}
	unsafe {
		let R = offscreen_renderer(ForceWarp)?;
		render_on_frames(&R, SrcBgra, SrcW, SrcH, Geo, Look, Frames)
	}

}

pub(super) unsafe fn offscreen_renderer(ForceWarp: bool) -> Result<Renderer, String> {

	let Gpu = Gpu::offscreen(ForceWarp).map_err(|E| format!("no D3D11 device, not even WARP: {E}"))?;
	Renderer::new(Gpu, true)

}

#[cfg(test)]
pub(super) unsafe fn render_on(R: &Renderer, SrcBgra: &[u8], SrcW: u32, SrcH: u32, Geo: &Geometry, Look: &Look) -> Result<Vec<u8>, String> {
	render_on_lenses(R, SrcBgra, SrcW, SrcH, Geo, Look, &LensList::default())
}

#[cfg(test)]
pub(super) unsafe fn render_on_lenses(R: &Renderer, SrcBgra: &[u8], SrcW: u32, SrcH: u32, Geo: &Geometry, Look: &Look, Lenses: &LensList) -> Result<Vec<u8>, String> {

	let mut V = render_on_frames(R, SrcBgra, SrcW, SrcH, Geo, Look, std::slice::from_ref(Lenses))?;
	V.pop().ok_or_else(|| "no picture".to_string())

}

pub(super) unsafe fn render_on_frames(R: &Renderer, SrcBgra: &[u8], SrcW: u32, SrcH: u32, Geo: &Geometry, Look: &Look, Frames: &[LensList]) -> Result<Vec<Vec<u8>>, String> {

	let (W, H, Scale) = (Geo.w, Geo.h, Geo.scale);
	{
		let E = |What: &'static str| move |Er: windows::core::Error| format!("{What}: {Er}");
		let Src = Source::new(&R.g, SrcW, SrcH, Some(SrcBgra)).map_err(E("source texture"))?;
		let Region = Region::new(&R.g, W, H, region_pad(Scale)).map_err(E("region texture"))?;
		let Prepared = prep(R, &Region, &Src, Geo, Look, true);
		let Off = tex2d(&R.g, W, H, 1, DXGI_FORMAT_B8G8R8A8_UNORM, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32)
			.map_err(E("target texture"))?;
		let Rtv = rtv_mip(&R.g, &Off, DXGI_FORMAT_B8G8R8A8_UNORM, 0).map_err(E("target view"))?;
		let mut Pictures = Vec::with_capacity(Frames.len());
		for Lenses in Frames {
			let mut P = Prepared.clone();
			P.set_lenses(Look, Lenses);
			R.g.ctx.ClearRenderTargetView(&Rtv, &[0.0; 4]);
			glass_pass(R, &Region, &P, Geo, &Rtv);
			Pictures.push(readback(&R.g, &Off, W, H, 4).map_err(E("read back"))?);
			if let Err(Er) = R.g.dev.GetDeviceRemovedReason() {
				return Err(format!("the device was removed while drawing: {Er}"));
			}
		}
		Ok(Pictures)
	}

}
