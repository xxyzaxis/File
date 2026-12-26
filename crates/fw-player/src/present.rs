use std::sync::OnceLock;

use anyhow::{Context, anyhow};
use filmcraft_color::{Matrix, Range};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
	D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
	D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ,
	D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
	D3D11_SAMPLER_DESC, D3D11_SDK_VERSION, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
	D3D11_USAGE_STAGING, D3D11_VIEWPORT, D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
	ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
	DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
	DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
	DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
	DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2, IDXGISwapChain1,
};
use windows::core::{Interface, PCSTR, s};

use crate::source::{Frame, Planes};

fn compile(Entry: PCSTR, Target: PCSTR) -> anyhow::Result<Vec<u8>> {

	let mut Code: Option<ID3DBlob> = None;
	let mut Errors: Option<ID3DBlob> = None;
	let R = unsafe {
		D3DCompile(r#"
cbuffer P : register(b0) {
    float4 m0; float4 m1; float4 m2;
    float4 off;   // y ofset, y ölçek, c ofset, c ölçek
    float4 misc;  // x: 0 YUV, 1 RGBA, 2 doğrusal RGBA; y: örnek ölçeği
};
Texture2D ty : register(t0);
Texture2D tu : register(t1);
Texture2D tv : register(t2);
SamplerState sm : register(s0);
struct VO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VO vs(uint id : SV_VertexID) {
    VO o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}
float4 ps(VO i) : SV_Target {
    if (misc.x > 1.5) {
        float4 c = ty.Sample(sm, i.uv);
        return float4(pow(saturate(c.rgb / max(c.a, 1e-5)), 1.0 / 2.2), 1);
    }
    if (misc.x > 0.5) { return float4(ty.Sample(sm, i.uv).rgb, 1); }
    float y = (ty.Sample(sm, i.uv).r * misc.y - off.x) * off.y;
    float cb = (tu.Sample(sm, i.uv).r * misc.y - off.z) * off.w;
    float cr = (tv.Sample(sm, i.uv).r * misc.y - off.z) * off.w;
    float3 v = float3(y, cb, cr);
    return float4(saturate(float3(dot(m0.xyz, v), dot(m1.xyz, v), dot(m2.xyz, v))), 1);
}
"#.as_ptr() as *const _, r#"
cbuffer P : register(b0) {
    float4 m0; float4 m1; float4 m2;
    float4 off;   // y ofset, y ölçek, c ofset, c ölçek
    float4 misc;  // x: 0 YUV, 1 RGBA, 2 doğrusal RGBA; y: örnek ölçeği
};
Texture2D ty : register(t0);
Texture2D tu : register(t1);
Texture2D tv : register(t2);
SamplerState sm : register(s0);
struct VO { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
VO vs(uint id : SV_VertexID) {
    VO o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}
float4 ps(VO i) : SV_Target {
    if (misc.x > 1.5) {
        float4 c = ty.Sample(sm, i.uv);
        return float4(pow(saturate(c.rgb / max(c.a, 1e-5)), 1.0 / 2.2), 1);
    }
    if (misc.x > 0.5) { return float4(ty.Sample(sm, i.uv).rgb, 1); }
    float y = (ty.Sample(sm, i.uv).r * misc.y - off.x) * off.y;
    float cb = (tu.Sample(sm, i.uv).r * misc.y - off.z) * off.w;
    float cr = (tv.Sample(sm, i.uv).r * misc.y - off.z) * off.w;
    float3 v = float3(y, cb, cr);
    return float4(saturate(float3(dot(m0.xyz, v), dot(m1.xyz, v), dot(m2.xyz, v))), 1);
}
"#.len(), PCSTR::null(), None, None, Entry, Target, 0, 0, &mut Code, Some(&mut Errors))
	};
	if let Err(E) = R {
		let Msg = Errors
			.map(|B| unsafe { String::from_utf8_lossy(std::slice::from_raw_parts(B.GetBufferPointer() as *const u8, B.GetBufferSize())).into_owned() })
			.unwrap_or_default();
		return Err(anyhow!("shader: {E} {Msg}"));
	}
	let B = Code.context("shader blob")?;
	Ok(unsafe { std::slice::from_raw_parts(B.GetBufferPointer() as *const u8, B.GetBufferSize()) }.to_vec())

}

fn shaders() -> anyhow::Result<&'static (Vec<u8>, Vec<u8>)> {

	static S: OnceLock<Result<(Vec<u8>, Vec<u8>), String>> = OnceLock::new();
	S.get_or_init(|| Ok((compile(s!("vs"), s!("vs_4_0")).map_err(|E| E.to_string())?, compile(s!("ps"), s!("ps_4_0")).map_err(|E| E.to_string())?)))
		.as_ref()
		.map_err(|E| anyhow!("{E}"))

}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Params {
	m: [[f32; 4]; 3],
	off: [f32; 4],
	misc: [f32; 4],
}

fn params(frame: &Frame) -> Params {

	let (Mode, Bits) = match &frame.planes {
		Planes::Yuv8 { .. } => (0.0, 8),
		Planes::Yuv16 { bits: Bits, .. } => (0.0, *Bits),
		Planes::Rgba8(_) => (1.0, 8),
		Planes::RgbaF32(_) => (2.0, 8),
	};
	let (Kr, Kb) = match frame.color.matrix {
		Matrix::Bt601 => Matrix::Bt601.kr_kb(),
		Matrix::Bt709 => Matrix::Bt709.kr_kb(),
		Matrix::Bt2020Ncl => Matrix::Bt2020Ncl.kr_kb(),
	};
	let Kg = 1.0 - Kr - Kb;
	let M = [
		[1.0, 0.0, 2.0 * (1.0 - Kr), 0.0],
		[1.0, -2.0 * Kb * (1.0 - Kb) / Kg, -2.0 * Kr * (1.0 - Kr) / Kg, 0.0],
		[1.0, 2.0 * (1.0 - Kb), 0.0, 0.0],
	];
	let Max = ((1u32 << Bits.min(16)) - 1) as f32;
	let SampleScale = if matches!(frame.planes, Planes::Yuv16 { .. }) { 65535.0 / Max } else { 1.0 };
	let Unit = (1u32 << Bits.saturating_sub(8)) as f32 / Max;
	let Off = match frame.color.range {
		Range::Limited => [16.0 * Unit, 1.0 / (219.0 * Unit), 128.0 * Unit, 1.0 / (224.0 * Unit)],
		Range::Full => [0.0, 1.0, 128.0 * Unit, 1.0],
	};
	Params { m: M, off: Off, misc: [Mode, SampleScale, 0.0, 0.0] }

}

fn fit(frame: &Frame, W: u32, H: u32) -> D3D11_VIEWPORT {

	let Fw = frame.width.max(1) as f32;
	let Fh = frame.height.max(1) as f32;
	let s = (W as f32 / Fw).min(H as f32 / Fh);
	let (Vw, Vh) = ((Fw * s).round(), (Fh * s).round());
	D3D11_VIEWPORT { TopLeftX: ((W as f32 - Vw) / 2.0).floor(), TopLeftY: ((H as f32 - Vh) / 2.0).floor(), Width: Vw, Height: Vh, MinDepth: 0.0, MaxDepth: 1.0 }

}

struct Textures {
	key: (u32, u32, u8),
	tex: Vec<ID3D11Texture2D>,
	views: Vec<Option<ID3D11ShaderResourceView>>,
}

struct Gpu {
	device: ID3D11Device,
	ctx: ID3D11DeviceContext,
	vs: ID3D11VertexShader,
	ps: ID3D11PixelShader,
	cb: ID3D11Buffer,
	sampler: ID3D11SamplerState,
	textures: Option<Textures>,
}

fn create_device(Kind: D3D_DRIVER_TYPE) -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {

	let mut Device = None;
	let mut Ctx = None;
	unsafe {
		D3D11CreateDevice(None, Kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut Device), None, Some(&mut Ctx))?;
	}
	Ok((Device.unwrap(), Ctx.unwrap()))

}

impl Gpu {
	fn new() -> anyhow::Result<Gpu> {

		let (Device, Ctx) = create_device(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create_device(D3D_DRIVER_TYPE_WARP)).context("D3D11 device")?;
		let (Vsb, Psb) = shaders()?;
		unsafe {
			let mut Vs = None;
			Device.CreateVertexShader(Vsb, None, Some(&mut Vs))?;
			let mut Ps = None;
			Device.CreatePixelShader(Psb, None, Some(&mut Ps))?;
			let Desc = D3D11_BUFFER_DESC {
				ByteWidth: std::mem::size_of::<Params>() as u32,
				Usage: D3D11_USAGE_DEFAULT,
				BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
				..Default::default()
			};
			let mut Cb = None;
			Device.CreateBuffer(&Desc, None, Some(&mut Cb))?;
			let Sd = D3D11_SAMPLER_DESC {
				Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
				AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
				AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
				AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
				MaxLOD: f32::MAX,
				..Default::default()
			};
			let mut Sampler = None;
			Device.CreateSamplerState(&Sd, Some(&mut Sampler))?;
			Ok(Gpu { device: Device, ctx: Ctx, vs: Vs.unwrap(), ps: Ps.unwrap(), cb: Cb.unwrap(), sampler: Sampler.unwrap(), textures: None })
		}

	}

	fn texture(&self, W: u32, H: u32, Format: DXGI_FORMAT) -> anyhow::Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {

		let Desc = D3D11_TEXTURE2D_DESC {
			Width: W.max(1),
			Height: H.max(1),
			MipLevels: 1,
			ArraySize: 1,
			Format: Format,
			SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
			Usage: D3D11_USAGE_DEFAULT,
			BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
			..Default::default()
		};
		unsafe {
			let mut T = None;
			self.device.CreateTexture2D(&Desc, None, Some(&mut T))?;
			let T = T.unwrap();
			let mut V = None;
			self.device.CreateShaderResourceView(&T, None, Some(&mut V))?;
			Ok((T, V.unwrap()))
		}

	}

	fn upload(&mut self, frame: &Frame) -> anyhow::Result<()> {

		let (W, H) = (frame.width, frame.height);
		let Planes: Vec<(u32, u32, DXGI_FORMAT, u32, *const u8, usize)> = match &frame.planes {
			Planes::Yuv8 { planes: Planes, chroma: Chroma, .. } => {
				let (Sx, Sy) = Chroma.shifts();
				let (Cw, Ch) = ((W + (1 << Sx) - 1) >> Sx, (H + (1 << Sy) - 1) >> Sy);
				vec![
					(W, H, DXGI_FORMAT_R8_UNORM, 1, Planes[0].as_ptr(), Planes[0].len()),
					(Cw, Ch, DXGI_FORMAT_R8_UNORM, 1, Planes[1].as_ptr(), Planes[1].len()),
					(Cw, Ch, DXGI_FORMAT_R8_UNORM, 1, Planes[2].as_ptr(), Planes[2].len()),
				]
			}
			Planes::Yuv16 { planes: Planes, chroma: Chroma, .. } => {
				let (Sx, Sy) = Chroma.shifts();
				let (Cw, Ch) = ((W + (1 << Sx) - 1) >> Sx, (H + (1 << Sy) - 1) >> Sy);
				vec![
					(W, H, DXGI_FORMAT_R16_UNORM, 2, Planes[0].as_ptr() as *const u8, Planes[0].len() * 2),
					(Cw, Ch, DXGI_FORMAT_R16_UNORM, 2, Planes[1].as_ptr() as *const u8, Planes[1].len() * 2),
					(Cw, Ch, DXGI_FORMAT_R16_UNORM, 2, Planes[2].as_ptr() as *const u8, Planes[2].len() * 2),
				]
			}
			Planes::Rgba8(D) => vec![(W, H, DXGI_FORMAT_R8G8B8A8_UNORM, 4, D.as_ptr(), D.len())],
			Planes::RgbaF32(D) => vec![(W, H, DXGI_FORMAT_R32G32B32A32_FLOAT, 16, D.as_ptr() as *const u8, D.len() * 4)],
		};
		let Kind = match &frame.planes {
			Planes::Yuv8 { .. } => 0,
			Planes::Yuv16 { .. } => 1,
			Planes::Rgba8(_) => 2,
			Planes::RgbaF32(_) => 3,
		};
		let Key = (W, H, Kind);
		if self.textures.as_ref().is_none_or(|T| T.key != Key) {
			let mut Tex = Vec::new();
			let mut Views = Vec::new();
			for (Pw, Ph, F, ..) in &Planes {
				let (T, V) = self.texture(*Pw, *Ph, *F)?;
				Tex.push(T);
				Views.push(Some(V));
			}
			self.textures = Some(Textures { key: Key, tex: Tex, views: Views });
		}
		let T = self.textures.as_ref().unwrap();
		for (I, (Pw, Ph, _, Bps, Ptr, Len)) in Planes.iter().enumerate() {
			let Pitch = Pw * Bps;
			if (*Len as u64) < Pitch as u64 * *Ph as u64 {
				return Err(anyhow!("plane {I}: {Len} bytes < {Pitch}x{Ph}"));
			}
			unsafe { self.ctx.UpdateSubresource(&T.tex[I], 0, None, *Ptr as *const _, Pitch, 0) };
		}
		Ok(())

	}

	fn draw(&mut self, frame: &Frame, Rtv: &ID3D11RenderTargetView, W: u32, H: u32) -> anyhow::Result<()> {

		self.upload(frame)?;
		let P = params(frame);
		unsafe {
			let Ctx = &self.ctx;
			Ctx.UpdateSubresource(&self.cb, 0, None, &P as *const Params as *const _, 0, 0);
			Ctx.ClearRenderTargetView(Rtv, &[0.0, 0.0, 0.0, 1.0]);
			Ctx.OMSetRenderTargets(Some(&[Some(Rtv.clone())]), None);
			Ctx.RSSetViewports(Some(&[fit(frame, W, H)]));
			Ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
			Ctx.VSSetShader(&self.vs, None);
			Ctx.PSSetShader(&self.ps, None);
			Ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
			Ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
			let Views = &self.textures.as_ref().unwrap().views;
			let mut Srv: [Option<ID3D11ShaderResourceView>; 3] = [None, None, None];
			for (I, V) in Views.iter().enumerate().take(3) {
				Srv[I] = V.clone();
			}
			Ctx.PSSetShaderResources(0, Some(&Srv));
			Ctx.Draw(3, 0);
		}
		Ok(())

	}
}

pub struct Presenter {
	gpu: Gpu,
	swap: IDXGISwapChain1,
	size: (u32, u32),
	last: Option<Frame>,
}

impl Presenter {
	pub fn new(Hwnd: isize) -> anyhow::Result<Presenter> {

		let Gpu = Gpu::new()?;
		let Factory: IDXGIFactory2 = unsafe { Gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()? };
		let Desc = DXGI_SWAP_CHAIN_DESC1 {
			Width: 0,
			Height: 0,
			Format: DXGI_FORMAT_B8G8R8A8_UNORM,
			SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
			BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
			BufferCount: 2,
			Scaling: DXGI_SCALING_STRETCH,
			SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
			AlphaMode: DXGI_ALPHA_MODE_IGNORE,
			..Default::default()
		};
		let Swap = unsafe { Factory.CreateSwapChainForHwnd(&Gpu.device, HWND(Hwnd as *mut _), &Desc, None, None)? };
		let D = unsafe { Swap.GetDesc1()? };
		Ok(Presenter { gpu: Gpu, swap: Swap, size: (D.Width, D.Height), last: None })

	}

	pub fn resize(&mut self, W: u32, H: u32) {

		let (W, H) = (W.max(1), H.max(1));
		if (W, H) == self.size {
			return;
		}
		unsafe {
			self.gpu.ctx.OMSetRenderTargets(None, None);
			self.gpu.ctx.ClearState();
			if self.swap.ResizeBuffers(0, W, H, DXGI_FORMAT(0), DXGI_SWAP_CHAIN_FLAG(0)).is_ok() {
				self.size = (W, H);
			}
		}
		self.redraw();

	}

	pub fn present(&mut self, frame: &Frame) {

		self.last = Some(frame.clone());
		self.redraw();

	}

	pub fn redraw(&mut self) {

		let Some(frame) = self.last.clone() else { return };
		let R: anyhow::Result<()> = (|| unsafe {
			let Back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
			let mut Rtv = None;
			self.gpu.device.CreateRenderTargetView(&Back, None, Some(&mut Rtv))?;
			self.gpu.draw(&frame, &Rtv.unwrap(), self.size.0, self.size.1)?;
			let _ = self.swap.Present(1, DXGI_PRESENT(0));
			Ok(())
		})();
		if let Err(E) = R {
			eprintln!("present: {E}");
		}

	}
}

pub fn render_offscreen(frame: &Frame, W: u32, H: u32) -> anyhow::Result<Vec<u8>> {

	let mut Gpu = Gpu::new()?;
	let Desc = D3D11_TEXTURE2D_DESC {
		Width: W,
		Height: H,
		MipLevels: 1,
		ArraySize: 1,
		Format: DXGI_FORMAT_R8G8B8A8_UNORM,
		SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
		Usage: D3D11_USAGE_DEFAULT,
		BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
		..Default::default()
	};
	unsafe {
		let mut Target = None;
		Gpu.device.CreateTexture2D(&Desc, None, Some(&mut Target))?;
		let Target = Target.unwrap();
		let mut Rtv = None;
		Gpu.device.CreateRenderTargetView(&Target, None, Some(&mut Rtv))?;
		Gpu.draw(frame, &Rtv.unwrap(), W, H)?;
		let Sdesc = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Desc };
		let mut Staging = None;
		Gpu.device.CreateTexture2D(&Sdesc, None, Some(&mut Staging))?;
		let Staging = Staging.unwrap();
		Gpu.ctx.CopyResource(&Staging, &Target);
		let mut Map = D3D11_MAPPED_SUBRESOURCE::default();
		Gpu.ctx.Map(&Staging, 0, D3D11_MAP_READ, 0, Some(&mut Map))?;
		let mut Out = Vec::with_capacity((W * H * 4) as usize);
		for Y in 0..H {
			let Row = std::slice::from_raw_parts((Map.pData as *const u8).add((Y * Map.RowPitch) as usize), (W * 4) as usize);
			Out.extend_from_slice(Row);
		}
		Gpu.ctx.Unmap(&Staging, 0);
		Ok(Out)
	}

}
