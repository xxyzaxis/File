use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::{
	Win32::{
		Foundation::HMODULE,
		Graphics::{
			Direct3D::{
				D3D_DRIVER_TYPE_UNKNOWN, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
				Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile},
				ID3DBlob,
			},
			Direct3D11::*,
			Dxgi::{Common::*, *},
		},
		System::{
			Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler},
			Performance::{
				PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
				PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
				PdhOpenQueryW,
			},
		},
	},
	core::{BOOL, PCSTR, PCWSTR, s, w},
};

static STOP: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn ctrl_handler(Kind: u32) -> BOOL {

	if Kind == CTRL_C_EVENT || Kind == CTRL_BREAK_EVENT {
		STOP.store(true, Ordering::SeqCst);
		return BOOL(1);
	}
	BOOL(0)

}

fn compile(Src: &str, Loops: u32, Entry: PCSTR, Target: PCSTR) -> windows::core::Result<Vec<u8>> {

	let Src = Src.replace("LOOPS", &Loops.to_string());
	let mut Blob: Option<ID3DBlob> = None;
	let mut Failure: Option<ID3DBlob> = None;
	let R = unsafe {
		D3DCompile(
			Src.as_ptr() as _,
			Src.len(),
			None,
			None,
			None,
			Entry,
			Target,
			D3DCOMPILE_OPTIMIZATION_LEVEL3,
			0,
			&mut Blob,
			Some(&mut Failure),
		)
	};
	if let Err(E) = R {
		if let Some(Failure) = Failure {
			let Msg = unsafe {
				std::slice::from_raw_parts(Failure.GetBufferPointer() as *const u8, Failure.GetBufferSize())
			};
			eprintln!("shader error: {}", String::from_utf8_lossy(Msg));
		}
		return Err(E);
	}
	let Blob = Blob.unwrap();
	Ok(unsafe { std::slice::from_raw_parts(Blob.GetBufferPointer() as *const u8, Blob.GetBufferSize()) }.to_vec())

}

struct Args {
	seconds: f64,
	intensity: f64,
	mode: String,
	pdh: bool,
	loops: u32,
	chunk_ms: f64,
}

fn parse_args() -> Args {

	let mut A = Args { seconds: 20.0, intensity: 100.0, mode: "ps".into(), pdh: true, loops: 256, chunk_ms: 4.0 };
	let mut It = std::env::args().skip(1);
	while let Some(K) = It.next() {
		let mut Val = || It.next().unwrap_or_else(|| usage(&format!("{K} needs a value")));
		match K.as_str() {
			"--seconds" => A.seconds = Val().parse().unwrap_or_else(|_| usage("bad --seconds")),
			"--intensity" => A.intensity = Val().parse().unwrap_or_else(|_| usage("bad --intensity")),
			"--mode" => A.mode = Val(),
			"--loops" => A.loops = Val().parse().unwrap_or_else(|_| usage("bad --loops")),
			"--chunk-ms" => A.chunk_ms = Val().parse().unwrap_or_else(|_| usage("bad --chunk-ms")),
			"--no-pdh" => A.pdh = false,
			"-h" | "--help" => usage(""),
			Other => usage(&format!("unknown argument {Other}")),
		}
	}
	A.seconds = A.seconds.clamp(0.5, 120.0);
	A.intensity = A.intensity.clamp(0.0, 100.0);
	if A.mode != "ps" && A.mode != "cs" {
		usage("--mode must be ps or cs");
	}
	A

}

fn usage(Msg: &str) -> ! {

	if !Msg.is_empty() {
		eprintln!("error: {Msg}");
	}
	eprintln!("usage: gpustress [--seconds N (0.5..120, default 20)] [--intensity 0..100] [--mode ps|cs] [--loops N] [--chunk-ms F] [--no-pdh]");
	std::process::exit(if Msg.is_empty() { 0 } else { 2 });

}

struct Pdh {
	query: PDH_HQUERY,
	counter: PDH_HCOUNTER,
	buf: Vec<u64>,
}

impl Pdh {
	fn open() -> Option<Self> {
		unsafe {
			let mut Query = PDH_HQUERY::default();
			if PdhOpenQueryW(PCWSTR::null(), 0, &mut Query) != 0 {
				return None;
			}
			let mut Counter = PDH_HCOUNTER::default();
			if PdhAddEnglishCounterW(Query, w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut Counter) != 0 {
				return None;
			}
			PdhCollectQueryData(Query);
			Some(Self { query: Query, counter: Counter, buf: Vec::new() })
		}
	}

	fn sample(&mut self) -> Option<Vec<(String, f64)>> {
		unsafe {
			if PdhCollectQueryData(self.query) != 0 {
				return None;
			}
			let (mut Size, mut Count) = (0u32, 0u32);
			if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut Size, &mut Count, None)
				!= PDH_MORE_DATA
			{
				return None;
			}
			self.buf.resize((Size as usize).div_ceil(8) + 1, 0);
			let Items = self.buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
			if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut Size, &mut Count, Some(Items)) != 0 {
				return None;
			}
			let Items = std::slice::from_raw_parts(Items, Count as usize);
			let mut Engines: Vec<(String, String, f64)> = Vec::new();
			for It in Items {
				if It.FmtValue.CStatus != 0 {
					continue;
				}
				let Ok(Name) = It.szName.to_string() else { continue };
				let Some((_, Rest)) = Name.split_once("luid_") else { continue };
				let Some((Key, Ty)) = Rest.split_once("_engtype_") else { continue };
				let V = It.FmtValue.Anonymous.doubleValue;
				match Engines.iter_mut().find(|(K, T, _)| K == Key && T == Ty) {
					Some((_, _, Acc)) => *Acc += V,
					None => Engines.push((Key.to_owned(), Ty.to_owned(), V)),
				}
			}
			let mut Out: Vec<(String, f64)> = Vec::new();
			for (_, Ty, V) in Engines {
				let V = V.min(100.0);
				match Out.iter_mut().find(|(T, _)| *T == Ty) {
					Some((_, M)) => *M = M.max(V),
					None => Out.push((Ty, V)),
				}
			}
			Out.sort_by(|A, B| A.0.cmp(&B.0));
			Some(Out)
		}
	}
}

impl Drop for Pdh {
	fn drop(&mut self) {
		unsafe { PdhCloseQuery(self.query) };
	}
}

fn pick_adapter() -> windows::core::Result<IDXGIAdapter1> {
	unsafe {
		let Factory: IDXGIFactory1 = CreateDXGIFactory1()?;
		let mut Best: Option<(usize, IDXGIAdapter1)> = None;
		let mut I = 0;
		while let Ok(A) = Factory.EnumAdapters1(I) {
			I += 1;
			let D = A.GetDesc1()?;
			if D.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
				continue;
			}
			let Name = String::from_utf16_lossy(&D.Description).trim_end_matches('\0').to_owned();
			println!("adapter {}: {} ({} MiB dedicated)", I - 1, Name, D.DedicatedVideoMemory >> 20);
			if Best.as_ref().is_none_or(|(M, _)| D.DedicatedVideoMemory > *M) {
				Best = Some((D.DedicatedVideoMemory, A));
			}
		}
		Best.map(|B| B.1).ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(-1)))
	}
}

fn main() {

	let Args = parse_args();
	unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), true).ok() };
	if let Err(E) = run(&Args) {
		eprintln!("gpustress failed: {E}");
		std::process::exit(1);
	}

}

fn run(Args: &Args) -> windows::core::Result<()> {

	unsafe {
		let Adapter = pick_adapter()?;
		let (mut Dev, mut Ctx): (Option<ID3D11Device>, Option<ID3D11DeviceContext>) = (None, None);
		D3D11CreateDevice(
			&Adapter,
			D3D_DRIVER_TYPE_UNKNOWN,
			HMODULE::default(),
			D3D11_CREATE_DEVICE_FLAG(0),
			None,
			D3D11_SDK_VERSION,
			Some(&mut Dev),
			None,
			Some(&mut Ctx),
		)?;
		let (Dev, Ctx) = (Dev.unwrap(), Ctx.unwrap());
		println!("mode={} intensity={}% seconds={} loops={}", Args.mode, Args.intensity, Args.seconds, Args.loops);

		let IsPs = Args.mode == "ps";
		let mut Rtv: Option<ID3D11RenderTargetView> = None;
		let mut Uav: Option<ID3D11UnorderedAccessView> = None;
		let Groups: u32 = 8192;
		if IsPs {
			let Vs = compile("float4 main(uint id:SV_VertexID):SV_Position{\
 float2 uv=float2(id&2, (id<<1)&2); return float4(uv*2.0-1.0,0,1);}", 0, s!("main"), s!("vs_5_0"))?;
			let Ps = compile("float4 main(float4 p:SV_Position):SV_Target{\
 float x=p.x*0.001, y=p.y*0.001;\
 [loop] for(int i=0;i<LOOPS;i++){ x=sin(x*1.0001+y)+cos(y*0.999-x); y=x*y*0.5+sin(y);}\
 return float4(x,y,x*y,1);}", Args.loops, s!("main"), s!("ps_5_0"))?;
			let mut Vso = None;
			Dev.CreateVertexShader(&Vs, None, Some(&mut Vso))?;
			let mut Pso = None;
			Dev.CreatePixelShader(&Ps, None, Some(&mut Pso))?;
			let Desc = D3D11_TEXTURE2D_DESC {
				Width: 2560u32,
				Height: 1440u32,
				MipLevels: 1,
				ArraySize: 1,
				Format: DXGI_FORMAT_R8G8B8A8_UNORM,
				SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
				Usage: D3D11_USAGE_DEFAULT,
				BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
				..Default::default()
			};
			let mut Tex = None;
			Dev.CreateTexture2D(&Desc, None, Some(&mut Tex))?;
			Dev.CreateRenderTargetView(&Tex.unwrap(), None, Some(&mut Rtv))?;
			Ctx.VSSetShader(Vso.as_ref(), None);
			Ctx.PSSetShader(Pso.as_ref(), None);
			Ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
			Ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
				Width: 2560u32 as f32,
				Height: 1440u32 as f32,
				MaxDepth: 1.0,
				..Default::default()
			}]));
			Ctx.OMSetRenderTargets(Some(&[Rtv.clone()]), None);
		} else {
			let Cs = compile("RWStructuredBuffer<float> o:register(u0);\
 [numthreads(256,1,1)] void main(uint3 id:SV_DispatchThreadID){\
 float x=id.x*0.001, y=id.x*0.002;\
 [loop] for(int i=0;i<LOOPS;i++){ x=sin(x*1.0001+y)+cos(y*0.999-x); y=x*y*0.5+sin(y);}\
 o[id.x]=x+y;}", Args.loops, s!("main"), s!("cs_5_0"))?;
			let mut Cso = None;
			Dev.CreateComputeShader(&Cs, None, Some(&mut Cso))?;
			let Bdesc = D3D11_BUFFER_DESC {
				ByteWidth: Groups * 256 * 4,
				Usage: D3D11_USAGE_DEFAULT,
				BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
				MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
				StructureByteStride: 4,
				..Default::default()
			};
			let mut Buf = None;
			Dev.CreateBuffer(&Bdesc, None, Some(&mut Buf))?;
			let Udesc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
				Format: DXGI_FORMAT_UNKNOWN,
				ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
				Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
					Buffer: D3D11_BUFFER_UAV { FirstElement: 0, NumElements: Groups * 256, Flags: 0 },
				},
			};
			Dev.CreateUnorderedAccessView(&Buf.unwrap(), Some(&Udesc), Some(&mut Uav))?;
			let Uavs = [Uav.clone()];
			Ctx.CSSetShader(Cso.as_ref(), None);
			Ctx.CSSetUnorderedAccessViews(0, 1, Some(Uavs.as_ptr()), None);
		}

		let Submit = |N: u32| {
			for _ in 0..N {
				if IsPs {
					Ctx.Draw(3, 0);
				} else {
					Ctx.Dispatch(Groups, 1, 1);
				}
			}
		};
		let MkQuery = || -> windows::core::Result<ID3D11Query> {
			let mut Q = None;
			Dev.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut Q))?;
			Ok(Q.unwrap())
		};
		let Wait = |Q: &ID3D11Query| {
			let mut Done = BOOL(0);
			while Ctx.GetData(Q, Some(&mut Done as *mut _ as *mut _), 4, 0).is_err() || !Done.as_bool() {
				if STOP.load(Ordering::Relaxed) {
					break;
				}
				std::thread::sleep(Duration::from_micros(100));
			}
		};

		let Q0 = MkQuery()?;
		let mut PerChunk = 1u32;
		for _ in 0..6 {
			let T = Instant::now();
			Submit(PerChunk);
			Ctx.End(&Q0);
			Ctx.Flush();
			Wait(&Q0);
			let Ms = T.elapsed().as_secs_f64() * 1000.0;
			let Next = ((PerChunk as f64) * Args.chunk_ms / Ms.max(0.05)).round().clamp(1.0, 65536.0) as u32;
			println!("calibrate: {PerChunk} units took {Ms:.2} ms");
			PerChunk = Next;
		}
		println!("chunk = {PerChunk} units (~4 ms)");

		let mut Pdh = if Args.pdh { Pdh::open() } else { None };
		if Args.pdh && Pdh.is_none() {
			eprintln!("warning: PDH GPU Engine counters unavailable");
		}

		let Start = Instant::now();
		let Limit = Duration::from_secs_f64(Args.seconds);
		let Period = Duration::from_millis(100);
		let Busy = Period.mul_f64(Args.intensity / 100.0);
		let mut Chunks: u64 = 0;
		let mut LastPrint = Instant::now();
		let mut ChunksAtPrint = 0u64;
		let mut Stats: Vec<(String, f64, f64, u32)> = Vec::new();
		let Queries = [MkQuery()?, MkQuery()?];
		let mut InFlight = [false; 2];
		let mut Qi = 0usize;

		while !STOP.load(Ordering::Relaxed) && Start.elapsed() < Limit {
			let Win = Instant::now();
			while Win.elapsed() < Busy && !STOP.load(Ordering::Relaxed) {
				if InFlight[Qi] {
					Wait(&Queries[Qi]);
					InFlight[Qi] = false;
				}
				Submit(PerChunk);
				Ctx.End(&Queries[Qi]);
				Ctx.Flush();
				InFlight[Qi] = true;
				Qi ^= 1;
				Chunks += 1;
			}
			for I in 0..2 {
				if InFlight[I] {
					Wait(&Queries[I]);
					InFlight[I] = false;
				}
			}
			let Rest = Period.saturating_sub(Win.elapsed());
			if !Rest.is_zero() {
				std::thread::sleep(Rest);
			}

			if LastPrint.elapsed() >= Duration::from_secs(1) {
				let Dt = LastPrint.elapsed().as_secs_f64();
				let Rate = (Chunks - ChunksAtPrint) as f64 / Dt;
				ChunksAtPrint = Chunks;
				LastPrint = Instant::now();
				let mut Line = format!("t={:5.1}s  dispatches/s={:7.1}", Start.elapsed().as_secs_f64(), Rate);
				if let Some(P) = Pdh.as_mut() {
					if let Some(S) = P.sample() {
						for (Ty, V) in &S {
							Line.push_str(&format!("  {Ty}={V:5.1}%"));
							match Stats.iter_mut().find(|M| M.0 == *Ty) {
								Some(M) => {
									M.1 = M.1.max(*V);
									M.2 += V;
									M.3 += 1;
								}
								None => Stats.push((Ty.clone(), *V, *V, 1)),
							}
						}
					}
				}
				println!("{Line}");
			}
		}
		for I in 0..2 {
			if InFlight[I] {
				Wait(&Queries[I]);
			}
		}
		Ctx.ClearState();
		Ctx.Flush();
		let Secs = Start.elapsed().as_secs_f64();
		println!(
			"done: {:.1}s, {} chunks ({} units each), average {:.1} dispatches/s{}",
			Secs,
			Chunks,
			PerChunk,
			Chunks as f64 / Secs,
			if STOP.load(Ordering::Relaxed) { " (stopped by Ctrl+C)" } else { "" }
		);
		for (Ty, Max, Sum, N) in Stats {
			println!("PDH engtype_{Ty}: max {Max:.1}%  avg {:.1}%", Sum / N as f64);
		}
	}
	Ok(())

}
