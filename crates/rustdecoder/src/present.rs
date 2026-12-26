use std::collections::HashMap;
use std::ffi::c_void;

use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_TEXTURE2DARRAY};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM, DXGI_SAMPLE_DESC};
use windows::core::{BOOL, Interface, PCSTR, s};

use crate::hevc::Vui;
use crate::{Error, Result};

fn gpu<T>(What: &str, R: windows::core::Result<T>) -> Result<T> {
	R.map_err(|E| Error::Gpu(format!("{What}: {E}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matrix {
	Bt601,
	Bt709,
	Bt2020,
	Smpte240,
}

impl Matrix {
	fn k(self) -> (f64, f64) {
		match self {
			Matrix::Bt601 => (0.299, 0.114),
			Matrix::Bt709 => (0.2126, 0.0722),
			Matrix::Bt2020 => (0.2627, 0.0593),
			Matrix::Smpte240 => (0.212, 0.087),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
	Sdr,
	Pq,
	Hlg,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colorimetry {
	pub matrix: Matrix,
	pub full_range: bool,
	pub transfer: Transfer,
	pub bt2020_primaries: bool,
}

impl Colorimetry {
	pub fn from_vui(Vui: &Vui, Width: u32, Height: u32) -> Self {

		let Hd = Width >= 1280 || Height > 576;
		let BySize = if Hd { Matrix::Bt709 } else { Matrix::Bt601 };
		let Matrix = match Vui.matrix_coefficients {
			1 => Matrix::Bt709,
			5 | 6 => Matrix::Bt601,
			7 => Matrix::Smpte240,
			9 | 10 => Matrix::Bt2020,
			_ if Vui.colour_primaries == 9 => Matrix::Bt2020,
			_ => BySize,
		};
		let Transfer = match Vui.transfer_characteristics {
			16 => Transfer::Pq,
			18 => Transfer::Hlg,
			_ => Transfer::Sdr,
		};
		Colorimetry { matrix: Matrix, full_range: Vui.full_range, transfer: Transfer, bt2020_primaries: Vui.colour_primaries == 9 }

	}

	pub fn bt709() -> Self {
		Colorimetry { matrix: Matrix::Bt709, full_range: false, transfer: Transfer::Sdr, bt2020_primaries: false }
	}
}

#[derive(Debug, Clone)]
pub struct Source {
	pub texture: ID3D11Texture2D,
	pub slice: u32,
	pub left: u32,
	pub top: u32,
	pub width: u32,
	pub height: u32,
	pub bit_depth: u8,
}

impl Source {
	pub fn from_frame(F: &crate::decoder::Frame) -> Self {
		Source { texture: F.texture.clone(), slice: F.index, left: F.crop.0, top: F.crop.2, width: F.width, height: F.height, bit_depth: F.bit_depth }
	}
}

#[derive(Debug, Clone, Copy)]
pub struct Params {
	pub colour: Colorimetry,
	pub rotation: u16,
	pub flip: bool,
}

pub fn rotated_size(W: u32, H: u32, Rotation: u16) -> (u32, u32) {
	if Rotation == 90 || Rotation == 270 { (H, W) } else { (W, H) }
}

pub fn fit(W: u32, H: u32, MaxW: u32, MaxH: u32) -> (u32, u32) {

	let Scale = (MaxW as f64 / W as f64).min(MaxH as f64 / H as f64).min(1.0);
	(((W as f64 * Scale).round() as u32).max(1), ((H as f64 * Scale).round() as u32).max(1))

}

#[derive(Debug, Clone)]
pub struct Target {
	pub texture: ID3D11Texture2D,
	rtv: ID3D11RenderTargetView,
	pub width: u32,
	pub height: u32,
}

fn compile(Entry: PCSTR, Target: PCSTR) -> Result<Vec<u8>> {
	unsafe {
		let mut Code = None;
		let mut Failure = None;
		let R = D3DCompile(r#"
cbuffer P : register(b0) {
    float4 surf;   // surface width, height
    float4 crop;   // visible left, top, width, height (luma samples)
    float4 yp;     // black level, luma gain, chroma middle, chroma gain (in units of the sample range)
    float4 coef;   // R from Cr, G from Cb, G from Cr, B from Cb
    float4 misc;   // sample scale, rotation (0..3), flip, transfer (0 SDR, 1 PQ, 2 HLG)
    float4 gamut;  // x: convert BT.2020 primaries to BT.709, y: blend neighbouring lines (deinterlace)
    float4 planar; // planar CPU pictures: chroma halved in x, Y rows, chroma plane width
    float4 vorg;   // planar CPU pictures: where the V plane starts relative to the U plane
};
Texture2DArray<float>  TY : register(t0);
Texture2DArray<float2> TC : register(t1);
SamplerState S : register(s0);

struct VOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

VOut vs(uint id : SV_VertexID) {
    float2 p = float2((id << 1) & 2, id & 2);
    VOut o;
    o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1);
    o.uv = p;
    return o;
}

static const float M1 = 0.1593017578125;
static const float M2 = 78.84375;
static const float C1 = 0.8359375;
static const float C2 = 18.8515625;
static const float C3 = 18.6875;

float3 pq_eotf(float3 e) {   // signal -> 0..1 (10000 nits)
    float3 p = pow(max(e, 0), 1.0 / M2);
    return pow(max(p - C1, 0) / (C2 - C3 * p), 1.0 / M1);
}
float3 pq_oetf(float3 y) {
    float3 p = pow(max(y, 0), M1);
    return pow((C1 + C2 * p) / (1 + C3 * p), M2);
}

// BT.2390 EETF with a 1000 nit source and a 203 nit target (the HDR reference white, shown as
// SDR white), black level 0. Works on PQ signals.
float3 eetf(float3 e) {
    float lw = pq_oetf(float3(0.1, 0.1, 0.1)).x;
    float lt = pq_oetf(float3(203.0 / 10000.0, 0, 0)).x;
    float3 e1 = min(e / lw, 1.0);
    float maxl = lt / lw;
    float ks = 1.5 * maxl - 0.5;
    float3 t = (e1 - ks) / (1 - ks);
    float3 t2 = t * t;
    float3 t3 = t2 * t;
    float3 p = (2 * t3 - 3 * t2 + 1) * ks + (t3 - 2 * t2 + t) * (1 - ks) + (-2 * t3 + 3 * t2) * maxl;
    return ((e1 < ks) ? e1 : p) * lw;
}

float3 hlg_inverse(float3 e) {
    const float a = 0.17883277, b = 0.28466892, c = 0.55991073;
    return (e <= 0.5) ? e * e / 3.0 : (exp((e - c) / a) + b) / 12.0;
}

float3 srgb_oetf(float3 x) {
    x = saturate(x);
    return (x <= 0.0031308) ? 12.92 * x : 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

// where in the picture (luma samples) this output pixel comes from
float2 srcpos(VOut i) {
    float2 o = i.uv;
    if (misc.z > 0.5) o.x = 1.0 - o.x;
    int rot = (int)(misc.y + 0.5);
    float2 s = o;
    if (rot == 1) s = float2(o.y, 1.0 - o.x);
    else if (rot == 2) s = float2(1.0 - o.x, 1.0 - o.y);
    else if (rot == 3) s = float2(1.0 - o.y, o.x);

    float2 p = crop.xy + s * crop.zw;
    return clamp(p, crop.xy + 0.5, crop.xy + crop.zw - 0.5);
}

float4 shade(float y, float2 c) {
    float Y = (y - yp.x) * yp.y;
    float cb = (c.x - yp.z) * yp.w;
    float cr = (c.y - yp.z) * yp.w;
    float3 rgb = float3(Y + coef.x * cr, Y - coef.y * cb - coef.z * cr, Y + coef.w * cb);

    int tf = (int)(misc.w + 0.5);
    if (tf == 0) return float4(saturate(rgb), 1);

    float3 pq;
    if (tf == 1) {
        pq = saturate(rgb);
    } else {
        float3 sc = hlg_inverse(saturate(rgb));
        float ys = dot(sc, float3(0.2627, 0.6780, 0.0593));
        float3 nits = 1000.0 * pow(max(ys, 1e-6), 0.2) * sc;   // 1000 nit display, system gamma 1.2
        pq = pq_oetf(nits / 10000.0);
    }
    float3 lin = pq_eotf(eetf(pq)) * (10000.0 / 203.0);          // 1.0 = SDR white
    if (gamut.x > 0.5) {
        lin = float3(1.6605 * lin.r - 0.5876 * lin.g - 0.0728 * lin.b,
                     -0.1246 * lin.r + 1.1329 * lin.g - 0.0083 * lin.b,
                     -0.0182 * lin.r - 0.1006 * lin.g + 1.1187 * lin.b);
    }
    return float4(srgb_oetf(lin), 1);
}

float4 ps(VOut i) : SV_Target {
    float2 p = srcpos(i);
    float3 uv = float3(p / surf.xy, 0);
    float y = TY.SampleLevel(S, uv, 0) * misc.x;
    float2 c = TC.SampleLevel(S, uv, 0) * misc.x;
    if (gamut.y > 0.5) {
        // Linear blend of the fields: the line with its two neighbours, 1 2 1 (luma), and the
        // chroma row with the rows above and below (one chroma row is two luma lines). Moving
        // edges lose their comb, still edges lose a little vertical sharpness.
        float lo = crop.y + 0.5, hi = crop.y + crop.w - 0.5;
        float3 up = float3(float2(p.x, clamp(p.y - 1.0, lo, hi)) / surf.xy, 0);
        float3 dn = float3(float2(p.x, clamp(p.y + 1.0, lo, hi)) / surf.xy, 0);
        y = 0.5 * y + 0.25 * (TY.SampleLevel(S, up, 0) + TY.SampleLevel(S, dn, 0)) * misc.x;
        float3 cu = float3(float2(p.x, clamp(p.y - 2.0, lo, hi)) / surf.xy, 0);
        float3 cd = float3(float2(p.x, clamp(p.y + 2.0, lo, hi)) / surf.xy, 0);
        c = 0.5 * c + 0.25 * (TC.SampleLevel(S, cu, 0) + TC.SampleLevel(S, cd, 0)) * misc.x;
    }
    return shade(y, c);
}

// Planar 4:2:2 / 4:4:4 pictures decoded on the CPU, in one R16 texture: Y on top, then U and V
// (side by side for 4:2:2, below one another for 4:4:4). planar: chroma halved in x (1 / 0),
// rows of the Y plane, width of a chroma plane; vorg: where the V plane starts.
float4 ps_planar(VOut i) : SV_Target {
    float2 p = srcpos(i);
    float y = TY.SampleLevel(S, float3(p / surf.xy, 0), 0) * misc.x;
    float cx = clamp(p.x * (planar.x > 0.5 ? 0.5 : 1.0), 0.5, planar.z - 0.5);
    float2 up = float2(cx, planar.y + p.y);
    float2 vp = up + vorg.xy;
    float u = TY.SampleLevel(S, float3(up / surf.xy, 0), 0) * misc.x;
    float v = TY.SampleLevel(S, float3(vp / surf.xy, 0), 0) * misc.x;
    return shade(y, float2(u, v));
}
"#.as_ptr() as *const c_void, r#"
cbuffer P : register(b0) {
    float4 surf;   // surface width, height
    float4 crop;   // visible left, top, width, height (luma samples)
    float4 yp;     // black level, luma gain, chroma middle, chroma gain (in units of the sample range)
    float4 coef;   // R from Cr, G from Cb, G from Cr, B from Cb
    float4 misc;   // sample scale, rotation (0..3), flip, transfer (0 SDR, 1 PQ, 2 HLG)
    float4 gamut;  // x: convert BT.2020 primaries to BT.709, y: blend neighbouring lines (deinterlace)
    float4 planar; // planar CPU pictures: chroma halved in x, Y rows, chroma plane width
    float4 vorg;   // planar CPU pictures: where the V plane starts relative to the U plane
};
Texture2DArray<float>  TY : register(t0);
Texture2DArray<float2> TC : register(t1);
SamplerState S : register(s0);

struct VOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

VOut vs(uint id : SV_VertexID) {
    float2 p = float2((id << 1) & 2, id & 2);
    VOut o;
    o.pos = float4(p * float2(2, -2) + float2(-1, 1), 0, 1);
    o.uv = p;
    return o;
}

static const float M1 = 0.1593017578125;
static const float M2 = 78.84375;
static const float C1 = 0.8359375;
static const float C2 = 18.8515625;
static const float C3 = 18.6875;

float3 pq_eotf(float3 e) {   // signal -> 0..1 (10000 nits)
    float3 p = pow(max(e, 0), 1.0 / M2);
    return pow(max(p - C1, 0) / (C2 - C3 * p), 1.0 / M1);
}
float3 pq_oetf(float3 y) {
    float3 p = pow(max(y, 0), M1);
    return pow((C1 + C2 * p) / (1 + C3 * p), M2);
}

// BT.2390 EETF with a 1000 nit source and a 203 nit target (the HDR reference white, shown as
// SDR white), black level 0. Works on PQ signals.
float3 eetf(float3 e) {
    float lw = pq_oetf(float3(0.1, 0.1, 0.1)).x;
    float lt = pq_oetf(float3(203.0 / 10000.0, 0, 0)).x;
    float3 e1 = min(e / lw, 1.0);
    float maxl = lt / lw;
    float ks = 1.5 * maxl - 0.5;
    float3 t = (e1 - ks) / (1 - ks);
    float3 t2 = t * t;
    float3 t3 = t2 * t;
    float3 p = (2 * t3 - 3 * t2 + 1) * ks + (t3 - 2 * t2 + t) * (1 - ks) + (-2 * t3 + 3 * t2) * maxl;
    return ((e1 < ks) ? e1 : p) * lw;
}

float3 hlg_inverse(float3 e) {
    const float a = 0.17883277, b = 0.28466892, c = 0.55991073;
    return (e <= 0.5) ? e * e / 3.0 : (exp((e - c) / a) + b) / 12.0;
}

float3 srgb_oetf(float3 x) {
    x = saturate(x);
    return (x <= 0.0031308) ? 12.92 * x : 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

// where in the picture (luma samples) this output pixel comes from
float2 srcpos(VOut i) {
    float2 o = i.uv;
    if (misc.z > 0.5) o.x = 1.0 - o.x;
    int rot = (int)(misc.y + 0.5);
    float2 s = o;
    if (rot == 1) s = float2(o.y, 1.0 - o.x);
    else if (rot == 2) s = float2(1.0 - o.x, 1.0 - o.y);
    else if (rot == 3) s = float2(1.0 - o.y, o.x);

    float2 p = crop.xy + s * crop.zw;
    return clamp(p, crop.xy + 0.5, crop.xy + crop.zw - 0.5);
}

float4 shade(float y, float2 c) {
    float Y = (y - yp.x) * yp.y;
    float cb = (c.x - yp.z) * yp.w;
    float cr = (c.y - yp.z) * yp.w;
    float3 rgb = float3(Y + coef.x * cr, Y - coef.y * cb - coef.z * cr, Y + coef.w * cb);

    int tf = (int)(misc.w + 0.5);
    if (tf == 0) return float4(saturate(rgb), 1);

    float3 pq;
    if (tf == 1) {
        pq = saturate(rgb);
    } else {
        float3 sc = hlg_inverse(saturate(rgb));
        float ys = dot(sc, float3(0.2627, 0.6780, 0.0593));
        float3 nits = 1000.0 * pow(max(ys, 1e-6), 0.2) * sc;   // 1000 nit display, system gamma 1.2
        pq = pq_oetf(nits / 10000.0);
    }
    float3 lin = pq_eotf(eetf(pq)) * (10000.0 / 203.0);          // 1.0 = SDR white
    if (gamut.x > 0.5) {
        lin = float3(1.6605 * lin.r - 0.5876 * lin.g - 0.0728 * lin.b,
                     -0.1246 * lin.r + 1.1329 * lin.g - 0.0083 * lin.b,
                     -0.0182 * lin.r - 0.1006 * lin.g + 1.1187 * lin.b);
    }
    return float4(srgb_oetf(lin), 1);
}

float4 ps(VOut i) : SV_Target {
    float2 p = srcpos(i);
    float3 uv = float3(p / surf.xy, 0);
    float y = TY.SampleLevel(S, uv, 0) * misc.x;
    float2 c = TC.SampleLevel(S, uv, 0) * misc.x;
    if (gamut.y > 0.5) {
        // Linear blend of the fields: the line with its two neighbours, 1 2 1 (luma), and the
        // chroma row with the rows above and below (one chroma row is two luma lines). Moving
        // edges lose their comb, still edges lose a little vertical sharpness.
        float lo = crop.y + 0.5, hi = crop.y + crop.w - 0.5;
        float3 up = float3(float2(p.x, clamp(p.y - 1.0, lo, hi)) / surf.xy, 0);
        float3 dn = float3(float2(p.x, clamp(p.y + 1.0, lo, hi)) / surf.xy, 0);
        y = 0.5 * y + 0.25 * (TY.SampleLevel(S, up, 0) + TY.SampleLevel(S, dn, 0)) * misc.x;
        float3 cu = float3(float2(p.x, clamp(p.y - 2.0, lo, hi)) / surf.xy, 0);
        float3 cd = float3(float2(p.x, clamp(p.y + 2.0, lo, hi)) / surf.xy, 0);
        c = 0.5 * c + 0.25 * (TC.SampleLevel(S, cu, 0) + TC.SampleLevel(S, cd, 0)) * misc.x;
    }
    return shade(y, c);
}

// Planar 4:2:2 / 4:4:4 pictures decoded on the CPU, in one R16 texture: Y on top, then U and V
// (side by side for 4:2:2, below one another for 4:4:4). planar: chroma halved in x (1 / 0),
// rows of the Y plane, width of a chroma plane; vorg: where the V plane starts.
float4 ps_planar(VOut i) : SV_Target {
    float2 p = srcpos(i);
    float y = TY.SampleLevel(S, float3(p / surf.xy, 0), 0) * misc.x;
    float cx = clamp(p.x * (planar.x > 0.5 ? 0.5 : 1.0), 0.5, planar.z - 0.5);
    float2 up = float2(cx, planar.y + p.y);
    float2 vp = up + vorg.xy;
    float u = TY.SampleLevel(S, float3(up / surf.xy, 0), 0) * misc.x;
    float v = TY.SampleLevel(S, float3(vp / surf.xy, 0), 0) * misc.x;
    return shade(y, float2(u, v));
}
"#.len(), PCSTR::null(), None, None, Entry, Target, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut Code, Some(&mut Failure));
		if let Err(E) = R {
			let Msg = Failure.map(|B| String::from_utf8_lossy(std::slice::from_raw_parts(B.GetBufferPointer() as *const u8, B.GetBufferSize())).into_owned()).unwrap_or_default();
			return Err(Error::Gpu(format!("shader compile: {E} {Msg}")));
		}
		let B = Code.ok_or(Error::Gpu("no shader code".into()))?;
		Ok(std::slice::from_raw_parts(B.GetBufferPointer() as *const u8, B.GetBufferSize()).to_vec())
	}
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Constants {
	surf: [f32; 4],
	crop: [f32; 4],
	yp: [f32; 4],
	coef: [f32; 4],
	misc: [f32; 4],
	gamut: [f32; 4],
	planar: [f32; 4],
	vorg: [f32; 4],
}

struct TimerSet {
	disjoint: ID3D11Query,
	begin: ID3D11Query,
	end: ID3D11Query,
	busy: bool,
}

pub struct Converter {
	device: ID3D11Device,
	context: ID3D11DeviceContext,
	vs: ID3D11VertexShader,
	ps: ID3D11PixelShader,
	ps_planar: ID3D11PixelShader,
	sampler: ID3D11SamplerState,
	raster: ID3D11RasterizerState,
	cbuf: ID3D11Buffer,
	views: HashMap<(usize, u32), (ID3D11Texture2D, ID3D11ShaderResourceView, ID3D11ShaderResourceView)>,
	timers: Vec<TimerSet>,
	next_timer: usize,
	gpu_ns: f64,
	gpu_samples: u64,
	staging: Option<(ID3D11Texture2D, u32, u32)>,
	deinterlace: bool,
	thumb: Option<ThumbTextures>,
}

struct ThumbTextures {
	size: (u32, u32, u32),
	target: Target,
	srv: Option<ID3D11ShaderResourceView>,
	staging: ID3D11Texture2D,
}

impl Converter {
	pub fn new(Device: &ID3D11Device, Context: &ID3D11DeviceContext) -> Result<Self> {

		static CODE: std::sync::OnceLock<std::result::Result<[Vec<u8>; 3], String>> = std::sync::OnceLock::new();
		let Code = CODE.get_or_init(|| {
			let All = || -> Result<[Vec<u8>; 3]> { Ok([compile(s!("vs"), s!("vs_5_0"))?, compile(s!("ps"), s!("ps_5_0"))?, compile(s!("ps_planar"), s!("ps_5_0"))?]) };
			All().map_err(|E| E.to_string())
		});
		let [VsCode, PsCode, PsPlanarCode] = Code.as_ref().map_err(|E| Error::Gpu(E.clone()))?;
		unsafe {
			let mut PsPlanar = None;
			gpu("CreatePixelShader (planar)", Device.CreatePixelShader(PsPlanarCode, None, Some(&mut PsPlanar)))?;
			let mut Vs = None;
			gpu("CreateVertexShader", Device.CreateVertexShader(VsCode, None, Some(&mut Vs)))?;
			let mut Ps = None;
			gpu("CreatePixelShader", Device.CreatePixelShader(PsCode, None, Some(&mut Ps)))?;
			let Sd = D3D11_SAMPLER_DESC {
				Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
				AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
				AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
				AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
				MaxLOD: f32::MAX,
				ComparisonFunc: D3D11_COMPARISON_NEVER,
				..Default::default()
			};
			let mut Sampler = None;
			gpu("CreateSamplerState", Device.CreateSamplerState(&Sd, Some(&mut Sampler)))?;
			let Rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: BOOL(1), ..Default::default() };
			let mut Raster = None;
			gpu("CreateRasterizerState", Device.CreateRasterizerState(&Rd, Some(&mut Raster)))?;
			let Bd = D3D11_BUFFER_DESC {
				ByteWidth: std::mem::size_of::<Constants>() as u32,
				Usage: D3D11_USAGE_DYNAMIC,
				BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
				CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
				..Default::default()
			};
			let mut Cbuf = None;
			gpu("CreateBuffer", Device.CreateBuffer(&Bd, None, Some(&mut Cbuf)))?;
			let none = || Error::Gpu("device returned nothing".into());
			Ok(Self {
				device: Device.clone(),
				context: Context.clone(),
				vs: Vs.ok_or_else(none)?,
				ps: Ps.ok_or_else(none)?,
				ps_planar: PsPlanar.ok_or_else(none)?,
				sampler: Sampler.ok_or_else(none)?,
				raster: Raster.ok_or_else(none)?,
				cbuf: Cbuf.ok_or_else(none)?,
				views: HashMap::new(),
				timers: Vec::new(),
				next_timer: 0,
				gpu_ns: 0.0,
				gpu_samples: 0,
				staging: None,
				deinterlace: false,
				thumb: None,
			})
		}

	}

	pub fn create_target(&self, Width: u32, Height: u32) -> Result<Target> {
		unsafe {
			let D = D3D11_TEXTURE2D_DESC {
				Width: Width,
				Height: Height,
				MipLevels: 1,
				ArraySize: 1,
				Format: DXGI_FORMAT_B8G8R8A8_UNORM,
				SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
				Usage: D3D11_USAGE_DEFAULT,
				BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
				..Default::default()
			};
			let mut t = None;
			gpu("CreateTexture2D (target)", self.device.CreateTexture2D(&D, None, Some(&mut t)))?;
			let Texture = t.ok_or(Error::Gpu("no texture".into()))?;
			let mut Rtv = None;
			gpu("CreateRenderTargetView", self.device.CreateRenderTargetView(&Texture, None, Some(&mut Rtv)))?;
			Ok(Target { texture: Texture, rtv: Rtv.ok_or(Error::Gpu("no view".into()))?, width: Width, height: Height })
		}
	}

	fn planes(&mut self, Tex: &ID3D11Texture2D, Slice: u32) -> Result<(ID3D11ShaderResourceView, ID3D11ShaderResourceView, u32, u32, DXGI_FORMAT)> {

		let mut Desc = D3D11_TEXTURE2D_DESC::default();
		unsafe { Tex.GetDesc(&mut Desc) };
		let (Fy, Fc) = match Desc.Format {
			DXGI_FORMAT_NV12 => (DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM),
			DXGI_FORMAT_P010 => (DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM),
			DXGI_FORMAT_R16_UNORM => (DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16_UNORM),
			_ => return Err(Error::Unsupported("surface format other than NV12, P010 and planar R16")),
		};
		let Key = (Tex.as_raw() as usize, Slice);
		if let Some((_, Y, C)) = self.views.get(&Key) {
			return Ok((Y.clone(), C.clone(), Desc.Width, Desc.Height, Desc.Format));
		}
		if self.views.len() > 64 {
			self.views.clear();
		}
		let Make = |F: DXGI_FORMAT| -> Result<ID3D11ShaderResourceView> {
			let mut Vd = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: F, ViewDimension: D3D_SRV_DIMENSION_TEXTURE2DARRAY, ..Default::default() };
			Vd.Anonymous.Texture2DArray = D3D11_TEX2D_ARRAY_SRV { MostDetailedMip: 0, MipLevels: 1, FirstArraySlice: Slice, ArraySize: 1 };
			let mut v = None;
			gpu("CreateShaderResourceView", unsafe { self.device.CreateShaderResourceView(Tex, Some(&Vd), Some(&mut v)) })?;
			v.ok_or(Error::Gpu("no view".into()))
		};
		let (Y, C) = (Make(Fy)?, Make(Fc)?);
		self.views.insert(Key, (Tex.clone(), Y.clone(), C.clone()));
		Ok((Y, C, Desc.Width, Desc.Height, Desc.Format))

	}

	fn constants(Src: &Source, P: &Params, Surf: (u32, u32)) -> Constants {

		let Bd = Src.bit_depth as i32;
		let Maxv = ((1u32 << Bd) - 1) as f64;
		let K = (1u32 << (Bd - 8)) as f64;
		let (Yoff, Ygain, Cgain) = if P.colour.full_range { (0.0, 1.0, 1.0) } else { (16.0 * K / Maxv, Maxv / (219.0 * K), Maxv / (224.0 * K)) };
		let Cmid = 128.0 * K / Maxv;
		let (Kr, Kb) = P.colour.matrix.k();
		let Kg = 1.0 - Kr - Kb;
		let SampleScale = if Bd > 8 { 65535.0 / (((1u32 << (16 - Bd)) as f64) * Maxv) } else { 1.0 };
		let Rot = match P.rotation % 360 {
			90 => 1.0,
			180 => 2.0,
			270 => 3.0,
			_ => 0.0,
		};
		let Tf = match P.colour.transfer {
			Transfer::Sdr => 0.0,
			Transfer::Pq => 1.0,
			Transfer::Hlg => 2.0,
		};
		Constants {
			surf: [Surf.0 as f32, Surf.1 as f32, 0.0, 0.0],
			crop: [Src.left as f32, Src.top as f32, Src.width as f32, Src.height as f32],
			yp: [Yoff as f32, Ygain as f32, Cmid as f32, Cgain as f32],
			coef: [(2.0 * (1.0 - Kr)) as f32, (2.0 * Kb * (1.0 - Kb) / Kg) as f32, (2.0 * Kr * (1.0 - Kr) / Kg) as f32, (2.0 * (1.0 - Kb)) as f32],
			misc: [SampleScale as f32, Rot, if P.flip { 1.0 } else { 0.0 }, Tf],
			gamut: [if P.colour.bt2020_primaries && P.colour.transfer != Transfer::Sdr { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
			planar: [0.0; 4],
			vorg: [0.0; 4],
		}

	}

	pub fn set_deinterlace(&mut self, On: bool) {
		self.deinterlace = On;
	}

	pub fn target_for(&self, Texture: &ID3D11Texture2D) -> Result<Target> {
		unsafe {
			let mut D = D3D11_TEXTURE2D_DESC::default();
			Texture.GetDesc(&mut D);
			if D.Format != DXGI_FORMAT_B8G8R8A8_UNORM || D.BindFlags & D3D11_BIND_RENDER_TARGET.0 as u32 == 0 {
				return Err(Error::Unsupported("target texture other than a BGRA8 render target"));
			}
			let mut Rtv = None;
			gpu("CreateRenderTargetView", self.device.CreateRenderTargetView(Texture, None, Some(&mut Rtv)))?;
			Ok(Target { texture: Texture.clone(), rtv: Rtv.ok_or(Error::Gpu("no view".into()))?, width: D.Width, height: D.Height })
		}
	}

	pub fn clear(&self, Dst: &Target, Rgba: [f32; 4]) {
		unsafe { self.context.ClearRenderTargetView(&Dst.rtv, &Rgba) };
	}

	pub fn convert(&mut self, Src: &Source, Params: &Params, Dst: &Target) -> Result<()> {
		self.convert_rect(Src, Params, Dst, (0, 0, Dst.width, Dst.height))
	}

	pub fn convert_rect(&mut self, Src: &Source, Params: &Params, Dst: &Target, Rect: (i32, i32, u32, u32)) -> Result<()> {

		let (Ysrv, Csrv, Sw, Sh, Format) = self.planes(&Src.texture, Src.slice)?;
		if Src.left + Src.width > Sw || Src.top + Src.height > Sh {
			return Err(Error::Invalid("visible rectangle outside the surface"));
		}
		let mut C = Self::constants(Src, Params, (Sw, Sh));
		C.gamut[1] = if self.deinterlace { 1.0 } else { 0.0 };
		let Planar = Format == DXGI_FORMAT_R16_UNORM;
		if Planar {
			let Hy = Src.top + Src.height;
			if Sh == 2 * Hy {
				let Cw = (Sw / 2) as f32;
				C.planar = [1.0, Hy as f32, Cw, 0.0];
				C.vorg = [Cw, 0.0, 0.0, 0.0];
			} else if Sh == 3 * Hy {
				C.planar = [0.0, Hy as f32, Sw as f32, 0.0];
				C.vorg = [0.0, Hy as f32, 0.0, 0.0];
			} else {
				return Err(Error::Invalid("planar picture: texture height is neither 2 nor 3 times the picture height"));
			}
		}
		unsafe {
			let Ctx = self.context.clone();
			let mut M = D3D11_MAPPED_SUBRESOURCE::default();
			gpu("Map (constants)", Ctx.Map(&self.cbuf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut M)))?;
			std::ptr::copy_nonoverlapping(&C as *const Constants as *const u8, M.pData as *mut u8, std::mem::size_of::<Constants>());
			Ctx.Unmap(&self.cbuf, 0);

			let Timer = self.timer_begin();
			Ctx.OMSetRenderTargets(Some(&[Some(Dst.rtv.clone())]), None);
			Ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: Rect.0 as f32, TopLeftY: Rect.1 as f32, Width: Rect.2 as f32, Height: Rect.3 as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
			Ctx.RSSetState(&self.raster);
			Ctx.IASetInputLayout(None);
			Ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
			Ctx.VSSetShader(&self.vs, None);
			Ctx.PSSetShader(if Planar { &self.ps_planar } else { &self.ps }, None);
			Ctx.PSSetConstantBuffers(0, Some(&[Some(self.cbuf.clone())]));
			Ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
			Ctx.PSSetShaderResources(0, Some(&[Some(Ysrv), Some(Csrv)]));
			Ctx.Draw(3, 0);
			Ctx.PSSetShaderResources(0, Some(&[None, None]));
			Ctx.OMSetRenderTargets(None, None);
			self.timer_end(Timer);
		}
		Ok(())

	}

	fn timer_begin(&mut self) -> Option<usize> {

		self.collect_timers();
		unsafe {
			if self.timers.len() < 4 {
				let Mk = |Q: D3D11_QUERY| -> Option<ID3D11Query> {
					let mut O = None;
					self.device.CreateQuery(&D3D11_QUERY_DESC { Query: Q, MiscFlags: 0 }, Some(&mut O)).ok()?;
					O
				};
				let (D, B, E) = (Mk(D3D11_QUERY_TIMESTAMP_DISJOINT)?, Mk(D3D11_QUERY_TIMESTAMP)?, Mk(D3D11_QUERY_TIMESTAMP)?);
				self.timers.push(TimerSet { disjoint: D, begin: B, end: E, busy: false });
			}
			let N = self.timers.len();
			let I = (0..N).map(|K| (self.next_timer + K) % N).find(|&I| !self.timers[I].busy)?;
			self.next_timer = I + 1;
			let t = &self.timers[I];
			self.context.Begin(&t.disjoint);
			self.context.End(&t.begin);
			Some(I)
		}

	}

	fn timer_end(&mut self, t: Option<usize>) {

		let Some(I) = t else { return };
		unsafe {
			self.context.End(&self.timers[I].end);
			self.context.End(&self.timers[I].disjoint);
		}
		self.timers[I].busy = true;

	}

	fn collect_timers(&mut self) {
		for t in &mut self.timers {
			if !t.busy {
				continue;
			}
			unsafe {
				let mut Dj = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT { Frequency: 0, Disjoint: BOOL(0) };
				let _ = self.context.GetData(&t.disjoint, Some(&mut Dj as *mut _ as *mut c_void), std::mem::size_of_val(&Dj) as u32, 0);
				if Dj.Frequency == 0 {
					continue;
				}
				let (mut A, mut B) = (u64::MAX, u64::MAX);
				let _ = self.context.GetData(&t.begin, Some(&mut A as *mut _ as *mut c_void), 8, 0);
				let _ = self.context.GetData(&t.end, Some(&mut B as *mut _ as *mut c_void), 8, 0);
				t.busy = false;
				if !Dj.Disjoint.as_bool() && A != u64::MAX && B != u64::MAX && B >= A {
					self.gpu_ns += (B - A) as f64 * 1e9 / Dj.Frequency as f64;
					self.gpu_samples += 1;
				}
			}
		}
	}

	pub fn gpu_time(&mut self) -> (f64, u64) {

		self.collect_timers();
		if self.gpu_samples == 0 { (0.0, 0) } else { (self.gpu_ns / self.gpu_samples as f64 / 1e6, self.gpu_samples) }

	}

	pub fn thumbnail(&mut self, Src: &Source, Params: &Params, MaxSide: u32) -> Result<(u32, u32, Vec<u8>)> {

		let (W, H) = rotated_size(Src.width, Src.height, Params.rotation);
		let (Tw, Th) = fit(W, H, MaxSide.max(1), MaxSide.max(1));
		let (Tw, Th) = (Tw.max(1), Th.max(1));
		let mut Levels = 0u32;
		while Levels < 6 && (Tw << Levels) * 2 < W {
			Levels += 1;
		}
		let (Bw, Bh) = (Tw << Levels, Th << Levels);
		unsafe {
			if self.thumb.as_ref().is_none_or(|t| t.size != (Tw, Th, Levels)) {
				self.thumb = Some(self.thumb_textures(Tw, Th, Levels)?);
			}
			let t = self.thumb.as_ref().unwrap();
			let (Target, Srv, Staging) = (Target { texture: t.target.texture.clone(), rtv: t.target.rtv.clone(), width: Bw, height: Bh }, t.srv.clone(), t.staging.clone());
			self.convert(Src, Params, &Target)?;
			if let Some(Srv) = &Srv {
				self.context.GenerateMips(Srv);
			}
			self.context.CopySubresourceRegion(&Staging, 0, 0, 0, 0, &Target.texture, Levels, None);
			let mut M = D3D11_MAPPED_SUBRESOURCE::default();
			gpu("Map", self.context.Map(&Staging, 0, D3D11_MAP_READ, 0, Some(&mut M)))?;
			let mut Out = Vec::with_capacity((Tw * Th * 4) as usize);
			for Row in 0..Th as usize {
				Out.extend_from_slice(std::slice::from_raw_parts((M.pData as *const u8).add(Row * M.RowPitch as usize), Tw as usize * 4));
			}
			self.context.Unmap(&Staging, 0);
			Ok((Tw, Th, Out))
		}

	}

	fn thumb_textures(&self, Tw: u32, Th: u32, Levels: u32) -> Result<ThumbTextures> {

		let (Bw, Bh) = (Tw << Levels, Th << Levels);
		unsafe {
			let D = D3D11_TEXTURE2D_DESC {
				Width: Bw,
				Height: Bh,
				MipLevels: Levels + 1,
				ArraySize: 1,
				Format: DXGI_FORMAT_B8G8R8A8_UNORM,
				SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
				Usage: D3D11_USAGE_DEFAULT,
				BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
				MiscFlags: if Levels > 0 { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 },
				..Default::default()
			};
			let mut t = None;
			gpu("CreateTexture2D (thumbnail)", self.device.CreateTexture2D(&D, None, Some(&mut t)))?;
			let Texture = t.ok_or(Error::Gpu("no texture".into()))?;
			let mut Rtv = None;
			gpu("CreateRenderTargetView", self.device.CreateRenderTargetView(&Texture, None, Some(&mut Rtv)))?;
			let mut Srv = None;
			if Levels > 0 {
				gpu("CreateShaderResourceView (thumbnail)", self.device.CreateShaderResourceView(&Texture, None, Some(&mut Srv)))?;
			}
			let Sd = D3D11_TEXTURE2D_DESC {
				Width: Tw,
				Height: Th,
				MipLevels: 1,
				ArraySize: 1,
				Format: DXGI_FORMAT_B8G8R8A8_UNORM,
				SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
				Usage: D3D11_USAGE_STAGING,
				CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
				..Default::default()
			};
			let mut St = None;
			gpu("CreateTexture2D (thumbnail staging)", self.device.CreateTexture2D(&Sd, None, Some(&mut St)))?;
			Ok(ThumbTextures {
				size: (Tw, Th, Levels),
				target: Target { texture: Texture, rtv: Rtv.ok_or(Error::Gpu("no view".into()))?, width: Bw, height: Bh },
				srv: Srv,
				staging: St.ok_or(Error::Gpu("no texture".into()))?,
			})
		}

	}

	pub fn read_rgba(&mut self, t: &Target) -> Result<Vec<u8>> {
		unsafe {
			if self.staging.as_ref().is_none_or(|(_, W, H)| (*W, *H) != (t.width, t.height)) {
				let D = D3D11_TEXTURE2D_DESC {
					Width: t.width,
					Height: t.height,
					MipLevels: 1,
					ArraySize: 1,
					Format: DXGI_FORMAT_B8G8R8A8_UNORM,
					SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
					Usage: D3D11_USAGE_STAGING,
					CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
					..Default::default()
				};
				let mut S = None;
				gpu("CreateTexture2D (staging)", self.device.CreateTexture2D(&D, None, Some(&mut S)))?;
				self.staging = Some((S.ok_or(Error::Gpu("no texture".into()))?, t.width, t.height));
			}
			let Staging = &self.staging.as_ref().unwrap().0;
			self.context.CopyResource(Staging, &t.texture);
			let mut M = D3D11_MAPPED_SUBRESOURCE::default();
			gpu("Map", self.context.Map(Staging, 0, D3D11_MAP_READ, 0, Some(&mut M)))?;
			let mut Out = Vec::with_capacity((t.width * t.height * 4) as usize);
			for Row in 0..t.height as usize {
				let Line = std::slice::from_raw_parts((M.pData as *const u8).add(Row * M.RowPitch as usize), t.width as usize * 4);
				for Px in Line.chunks_exact(4) {
					Out.extend_from_slice(&[Px[2], Px[1], Px[0], Px[3]]);
				}
			}
			self.context.Unmap(Staging, 0);
			Ok(Out)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn colour_from_vui() {

		let mut v = Vui { colour_primaries: 2, transfer_characteristics: 2, matrix_coefficients: 2, ..Default::default() };
		assert_eq!(Colorimetry::from_vui(&v, 1920, 1080).matrix, Matrix::Bt709);
		assert_eq!(Colorimetry::from_vui(&v, 640, 360).matrix, Matrix::Bt601);
		v.matrix_coefficients = 9;
		v.colour_primaries = 9;
		v.transfer_characteristics = 16;
		let C = Colorimetry::from_vui(&v, 3840, 2160);
		assert_eq!((C.matrix, C.transfer, C.bt2020_primaries), (Matrix::Bt2020, Transfer::Pq, true));

	}

	#[test]
	fn sizes() {

		assert_eq!(rotated_size(1920, 1080, 90), (1080, 1920));
		assert_eq!(rotated_size(1920, 1080, 180), (1920, 1080));
		assert_eq!(fit(3840, 2160, 1920, 1080), (1920, 1080));
		assert_eq!(fit(1080, 1920, 1920, 1080), (608, 1080));
		assert_eq!(fit(640, 360, 1920, 1080), (640, 360));

	}
}
