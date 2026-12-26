#[cfg(windows)]
use image::ImageEncoder;

#[cfg(windows)]
fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	if Args.len() < 3 {
		eprintln!("usage: thumb_probe <size px> <files per folder> <folder>...");
		std::process::exit(2);
	}
	let Size: u32 = Args[0].parse().expect("size");
	let Per: usize = Args[1].parse().expect("count");
	if let Some(P) = std::env::var_os("PROBE_HELPER_EXE").map(std::path::PathBuf::from).or_else(|| std::env::current_exe().ok()?.parent()?.parent().map(|D| D.join("foldwick.exe"))) {
		fw_app::video_thumb::set_helper_exe(P);
	}
	unsafe {
		let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
	}
	for Dir in &Args[2..] {
		probe_folder(std::path::Path::new(&Dir.replace('/', "\\")), Size, Per);
	}

}

#[cfg(windows)]
const KINDS: [&str; 16] = ["cache", "forced", "factory", "embedded", "wic", "full", "video", "stream", "psd", "dc-1", "dc-16", "dc-skip", "inflate", "video-gpu", "dc-real", "video-real"];

#[cfg(windows)]
fn probe_folder(Dir: &std::path::Path, Size: u32, Per: usize) {

	use std::time::Instant;
	let mut Files: Vec<_> = std::fs::read_dir(Dir)
		.expect("folder")
		.flatten()
		.map(|E| E.path())
		.filter(|P| P.is_file() && kind_of(P).is_some())
		.filter(|P| std::env::var("PROBE_MIN_MB").ok().and_then(|M| M.parse::<u64>().ok()).is_none_or(|M| std::fs::metadata(P).map_or(0, |X| X.len()) >= M << 20))
		.filter(|P| std::env::var("PROBE_ONLY").map_or(true, |O| kind_name(P) == Some(O.as_str())))
		.filter(|P| std::env::var("PROBE_ONLY_OLD").map_or(true, |O| O != "video" || kind_of(P) == Some(Kind::Video)))
		.collect();
	Files.sort();
	Files.truncate(Per);
	if std::env::var("PROBE_CACHE").is_ok() {
		cache_bench(&Files, Size);
		return;
	}
	let mut Times: Vec<Vec<f64>> = vec![Vec::new(); KINDS.len()];
	let mut Hits = 0usize;
	let mut Fails = vec![0usize; KINDS.len()];
	let mut Bytes = 0u64;
	for P in &Files {
		let K = kind_of(P).unwrap();
		let Len = std::fs::metadata(P).map(|M| M.len()).unwrap_or(0);
		Bytes += Len;
		if Len < 200 << 20 {
			let _ = std::fs::read(P);
		} else {
			let _ = video(P);
		}
		let mut Time = |I: usize, F: &mut dyn FnMut() -> bool| {
			let T = Instant::now();
			let IsOk = F();
			let Ms = T.elapsed().as_secs_f64() * 1000.0;
			if IsOk { Times[I].push(Ms) } else { Fails[I] += 1 }
		};
		let mut Hit = false;
		Time(0, &mut || {
			Hit = shell_cache(P, Size, false);
			true
		});
		Hits += Hit as usize;
		Time(1, &mut || shell_cache(P, Size, true));
		Time(2, &mut || match fw_win::thumbs::get_image(P, Size, fw_win::thumbs::Kind::ThumbnailOnly) {
			Ok(_) => true,
			Err(E) => {
				if std::env::var("PROBE_DEBUG").is_ok() {
					eprintln!("factory {}: {E}", P.display());
				}
				false
			}
		});
		if K == Kind::Video {
			Time(6, &mut || video(P));
			Time(13, &mut || video_gpu(P, Size));
			Time(15, &mut || fw_app::video_thumb::thumbnail(P, Size).is_some());
		} else if K == Kind::Psd {
			Time(8, &mut || fw_win::psd_thumb::thumbnail(P, Size).is_some());
		} else {
			if K == Kind::Png {
				Time(7, &mut || png_stream(P, Size));
			}
			if K != Kind::Png {
				Time(3, &mut || embedded(P, Size));
			}
			if K == Kind::Jpeg {
				Time(9, &mut || dc_thumb(P, Size, 1, false));
				Time(10, &mut || dc_thumb(P, Size, 16, false));
				Time(11, &mut || dc_thumb(P, Size, 16, true));
				Time(14, &mut || fw_win::dc_thumb::thumbnail(P, Size).is_some());
				if std::env::var("PROBE_DEBUG").is_ok() {
					dc_check(P, Size);
				}
			}
			if K == Kind::Png {
				Time(12, &mut || inflate_only(P));
			}
			Time(4, &mut || wic_scaled(P, Size));
			if K != Kind::Raw {
				Time(5, &mut || full(P, Size));
			}
		}
	}
	println!("\n{} — {} files, {:.0} MB, {Size}px; already in Windows' cache: {Hits}/{}", Dir.display(), Files.len(), Bytes as f64 / 1e6, Files.len());
	println!("  {:<9} {:>8} {:>8} {:>8} {:>6}", "way", "median", "p90", "max", "fail");
	for (I, Name) in KINDS.iter().enumerate() {
		let T = &mut Times[I];
		if T.is_empty() && Fails[I] == 0 {
			continue;
		}
		T.sort_by(|A, B| A.partial_cmp(B).unwrap());
		let At = |Q: f64| if T.is_empty() { f64::NAN } else { T[((T.len() - 1) as f64 * Q).round() as usize] };
		if Name == &"cache" {
			println!("  {:<9} {:>7.2}ms {:>7.2}ms {:>7.2}ms {:>6}   (hit or miss)", Name, At(0.5), At(0.9), At(1.0), Fails[I]);
		} else {
			println!("  {:<9} {:>7.2}ms {:>7.2}ms {:>7.2}ms {:>6}", Name, At(0.5), At(0.9), At(1.0), Fails[I]);
		}
	}
	if let Some(Workers) = std::env::var("PROBE_BATCH").ok().and_then(|W| W.parse::<usize>().ok()) {
		let Batch = |Ours: bool| {
			let Next = std::sync::atomic::AtomicUsize::new(0);
			let T = Instant::now();
			std::thread::scope(|Sc| {
				for _ in 0..Workers {
					Sc.spawn(|| {
						unsafe {
							let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
						}
						loop {
							let I = Next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
							let Some(P) = Files.get(I) else { break };
							if !Ours {
								shell_cache(P, Size, true);
								continue;
							}
							let _ = match kind_of(P).unwrap() {
								Kind::Jpeg => embedded(P, Size) || fw_win::dc_thumb::thumbnail(P, Size).is_some() || wic_scaled(P, Size),
								Kind::Raw => embedded(P, Size),
								Kind::Png => png_stream(P, Size),
								Kind::Psd => fw_win::psd_thumb::thumbnail(P, Size).is_some(),
								Kind::Video => fw_app::video_thumb::thumbnail(P, Size).is_some(),
							};
						}
					});
				}
			});
			T.elapsed().as_secs_f64() * 1000.0
		};
		let (W, O) = (Batch(false), Batch(true));
		println!("  whole folder with {Workers} workers: Windows afresh {W:.0} ms, ours {O:.0} ms ({:.1}x)", W / O);
	}

}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
	Jpeg,
	Png,
	Raw,
	Video,
	Psd,
}

#[cfg(windows)]
fn kind_name(P: &std::path::Path) -> Option<&'static str> {
	Some(match kind_of(P)? {
		Kind::Jpeg => "jpeg",
		Kind::Png => "png",
		Kind::Raw => "raw",
		Kind::Video => "video",
		Kind::Psd => "psd",
	})
}

#[cfg(windows)]
fn kind_of(P: &std::path::Path) -> Option<Kind> {
	match P.extension()?.to_str()?.to_ascii_lowercase().as_str() {
		"jpg" | "jpeg" => Some(Kind::Jpeg),
		"png" => Some(Kind::Png),
		"arw" | "cr2" | "cr3" | "nef" | "dng" => Some(Kind::Raw),
		"mp4" | "mov" | "mkv" => Some(Kind::Video),
		"psd" | "psb" => Some(Kind::Psd),
		_ => None,
	}
}

#[cfg(windows)]
fn shell_cache(P: &std::path::Path, Size: u32, Forced: bool) -> bool {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
	use windows::Win32::UI::Shell::*;
	use windows::core::PCWSTR;
	let W: Vec<u16> = P.as_os_str().encode_wide_z();
	unsafe {
		let Ok(Cache) = CoCreateInstance::<_, IThumbnailCache>(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER) else { return false };
		let Ok(Item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(W.as_ptr()), None) else { return false };
		let mut Bmp: Option<ISharedBitmap> = None;
		let Flags = if Forced { WTS_FORCEEXTRACTION } else { WTS_INCACHEONLY };
		if let Err(E) = Cache.GetThumbnail(&Item, Size, Flags, Some(&mut Bmp), None, None) {
			if Forced && std::env::var("PROBE_DEBUG").is_ok() {
				eprintln!("forced {}: {E}", P.display());
			}
			return false;
		}
		Bmp.is_some_and(|B| B.GetSharedBitmap().is_ok())
	}

}

#[cfg(windows)]
trait WideZ {
	fn encode_wide_z(&self) -> Vec<u16>;
}
#[cfg(windows)]
impl WideZ for std::ffi::OsStr {
	fn encode_wide_z(&self) -> Vec<u16> {

		use std::os::windows::ffi::OsStrExt;
		self.encode_wide().chain(Some(0)).collect()

	}
}

#[cfg(windows)]
fn embedded(P: &std::path::Path, Size: u32) -> bool {

	use std::io::{Read, Seek, SeekFrom};
	let Ok(mut File) = std::fs::File::open(P) else { return false };
	let mut Head = vec![0u8; 256 * 1024];
	let Ok(Got) = File.read(&mut Head) else { return false };
	Head.truncate(Got);
	let mut Mpf: Vec<(usize, usize)> = Vec::new();
	let (TiffAt, Tiff): (usize, &[u8]) = if Head.starts_with(&[0xFF, 0xD8]) {
		let mut I = 2;
		let mut Found = None;
		while I + 4 < Head.len() && Head[I] == 0xFF {
			let Marker = Head[I + 1];
			let Len = u16::from_be_bytes([Head[I + 2], Head[I + 3]]) as usize;
			if Marker == 0xE2 && Head.get(I + 4..I + 8) == Some(b"MPF ") {
				let Base = I + 8;
				if let Some(T) = Head.get(Base..(I + 2 + Len).min(Head.len())) {
					Mpf = mp_entries(T).into_iter().map(|(O, L)| (Base + O, L)).collect();
				}
			}
			if Marker == 0xE1 && Found.is_none() && Head.get(I + 4..I + 10) == Some(b"Exif  ") {
				Found = Head.get(I + 10..(I + 2 + Len).min(Head.len())).map(|T| (I + 10, T));
			}
			if Marker == 0xDA {
				break;
			}
			I += 2 + Len;
		}
		match Found {
			Some(T) => T,
			None => return false,
		}
	} else {
		(0, &Head[..])
	};
	let mut Best: Option<(u32, usize, usize)> = None;
	let Named: Vec<(usize, usize)> = tiff_jpegs(Tiff).into_iter().map(|(O, L)| (TiffAt + O, L)).chain(Mpf).collect();
	for (At, Len) in Named {
		let mut Start = vec![0u8; Len.min(64 * 1024)];
		if File.seek(SeekFrom::Start(At as u64)).is_err() || File.read_exact(&mut Start).is_err() {
			continue;
		}
		let Ok((W, H)) = image::ImageReader::with_format(std::io::Cursor::new(&Start), image::ImageFormat::Jpeg).into_dimensions() else { continue };
		let Side = W.max(H);
		if std::env::var("PROBE_DEBUG").is_ok() {
			eprintln!("embedded {}: {W}x{H} at {At}, {Len} bytes", P.display());
		}
		if Side >= Size && Best.is_none_or(|(B, _, _)| Side < B) {
			Best = Some((Side, At, Len));
		}
	}
	let Some((Side, At, Len)) = Best else { return false };
	if Side < Size {
		return false;
	}
	let mut J = vec![0u8; Len];
	if File.seek(SeekFrom::Start(At as u64)).is_err() || File.read_exact(&mut J).is_err() {
		return false;
	}
	image::load_from_memory_with_format(&J, image::ImageFormat::Jpeg).map(|I| I.thumbnail(Size, Size)).is_ok()

}

#[cfg(windows)]
fn mp_entries(T: &[u8]) -> Vec<(usize, usize)> {

	let Le = match T.get(0..2) {
		Some(b"II") => true,
		Some(b"MM") => false,
		_ => return Vec::new(),
	};
	let U16At = |O: usize| T.get(O..O + 2).map(|B| if Le { u16::from_le_bytes([B[0], B[1]]) } else { u16::from_be_bytes([B[0], B[1]]) });
	let U32At = |O: usize| T.get(O..O + 4).map(|B| if Le { u32::from_le_bytes([B[0], B[1], B[2], B[3]]) } else { u32::from_be_bytes([B[0], B[1], B[2], B[3]]) });
	let Some(Ifd) = U32At(4).map(|V| V as usize) else { return Vec::new() };
	let Some(N) = U16At(Ifd) else { return Vec::new() };
	let mut Out = Vec::new();
	for E in 0..N as usize {
		let At = Ifd + 2 + E * 12;
		if U16At(At) == Some(0xB002) {
			let (Count, Off) = (U32At(At + 4).unwrap_or(0) as usize, U32At(At + 8).unwrap_or(0) as usize);
			for K in 0..Count / 16 {
				let (Size, Offset) = (U32At(Off + K * 16 + 4).unwrap_or(0) as usize, U32At(Off + K * 16 + 8).unwrap_or(0) as usize);
				if Offset != 0 && Size != 0 {
					Out.push((Offset, Size));
				}
			}
		}
	}
	Out

}

#[cfg(windows)]
fn tiff_jpegs(T: &[u8]) -> Vec<(usize, usize)> {

	let Le = match T.get(0..2) {
		Some(b"II") => true,
		Some(b"MM") => false,
		_ => return Vec::new(),
	};
	let U16At = |O: usize| T.get(O..O + 2).map(|B| if Le { u16::from_le_bytes([B[0], B[1]]) } else { u16::from_be_bytes([B[0], B[1]]) });
	let U32At = |O: usize| T.get(O..O + 4).map(|B| if Le { u32::from_le_bytes([B[0], B[1], B[2], B[3]]) } else { u32::from_be_bytes([B[0], B[1], B[2], B[3]]) });
	let mut Out = Vec::new();
	let mut Ifd = U32At(4).unwrap_or(0) as usize;
	let mut Seen = 0;
	while Ifd != 0 && Seen < 8 {
		Seen += 1;
		let Some(N) = U16At(Ifd) else { break };
		let (mut Off, mut Len) = (None, None);
		for E in 0..N as usize {
			let At = Ifd + 2 + E * 12;
			match U16At(At) {
				Some(0x201) => Off = U32At(At + 8),
				Some(0x202) => Len = U32At(At + 8),
				_ => {}
			}
		}
		if let (Some(O), Some(L)) = (Off, Len) {
			Out.push((O as usize, L as usize));
		}
		Ifd = U32At(Ifd + 2 + N as usize * 12).unwrap_or(0) as usize;
	}
	Out

}

#[cfg(windows)]
fn wic_scaled(P: &std::path::Path, Size: u32) -> bool {

	use windows::Win32::Foundation::GENERIC_READ;
	use windows::Win32::Graphics::Imaging::*;
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
	use windows::core::{Interface, PCWSTR};
	let W = P.as_os_str().encode_wide_z();
	unsafe {
		let Run = || -> windows::core::Result<()> {
			let F: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
			let Dec = F.CreateDecoderFromFilename(PCWSTR(W.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
			let Frame = Dec.GetFrame(0)?;
			let (mut Fw, mut Fh) = (0u32, 0u32);
			Frame.GetSize(&mut Fw, &mut Fh)?;
			let K = Size as f64 / Fw.max(Fh) as f64;
			let (mut Tw, mut Th) = (((Fw as f64 * K).round() as u32).max(1), ((Fh as f64 * K).round() as u32).max(1));
			let Src: IWICBitmapSource = match Frame.cast::<IWICBitmapSourceTransform>() {
				Ok(Tr) => {
					Tr.GetClosestSize(&mut Tw, &mut Th)?;
					if std::env::var("PROBE_DEBUG").is_ok() {
						eprintln!("wic {}: {Fw}x{Fh} -> closest {Tw}x{Th}", P.display());
					}
					let mut Fmt = GUID_WICPixelFormat32bppBGRA;
					Tr.GetClosestPixelFormat(&mut Fmt)?;
					let Bpp = 4;
					let mut Buf = vec![0u8; (Tw * Th * Bpp) as usize];
					Tr.CopyPixels(std::ptr::null(), Tw, Th, &Fmt, WICBitmapTransformRotate0, Tw * Bpp, &mut Buf)?;
					let Bmp = F.CreateBitmapFromMemory(Tw, Th, &Fmt, Tw * Bpp, &Buf)?;
					Bmp.cast()?
				}
				Err(_) => Frame.cast()?,
			};
			let Sc = F.CreateBitmapScaler()?;
			let (Nw, Nh) = (((Fw as f64 * K).round() as u32).max(1), ((Fh as f64 * K).round() as u32).max(1));
			Sc.Initialize(&Src, Nw, Nh, WICBitmapInterpolationModeFant)?;
			let Conv = F.CreateFormatConverter()?;
			Conv.Initialize(&Sc, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
			let mut Data = vec![0u8; (Nw * Nh * 4) as usize];
			Conv.CopyPixels(std::ptr::null(), Nw * 4, &mut Data)?;
			Ok(())
		};
		Run().is_ok()
	}

}

#[cfg(windows)]
fn full(P: &std::path::Path, Size: u32) -> bool {
	image::open(P).map(|I| I.thumbnail(Size, Size)).is_ok()
}

#[cfg(windows)]
fn png_stream(P: &std::path::Path, Size: u32) -> bool {

	let Run = || -> Option<()> {
		let File = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(P).ok()?);
		let mut Dec = png::Decoder::new(File);
		Dec.set_transformations(png::Transformations::normalize_to_color8());
		let mut Reader = Dec.read_info().ok()?;
		let (W, H) = (Reader.info().width as usize, Reader.info().height as usize);
		let Ch = Reader.output_color_type().0.samples();
		let K = W.max(H).div_ceil(Size as usize).max(1);
		let (Ow, Oh) = (W.div_ceil(K), H.div_ceil(K));
		let mut Acc = vec![0u32; Ow * Ch];
		let mut Out = vec![0u8; Ow * Oh * Ch];
		let mut RowsIn = 0usize;
		let mut Y = 0usize;
		while let Some(Row) = Reader.next_row().ok()? {
			let D = Row.data();
			for (X, Px) in D.chunks_exact(Ch).enumerate() {
				let O = (X / K) * Ch;
				for C in 0..Ch {
					Acc[O + C] += Px[C] as u32;
				}
			}
			RowsIn += 1;
			Y += 1;
			if RowsIn == K || Y == H {
				let Oy = (Y - 1) / K;
				for Ox in 0..Ow {
					let Cols = (W - Ox * K).min(K) as u32;
					let N = Cols * RowsIn as u32;
					for C in 0..Ch {
						Out[(Oy * Ow + Ox) * Ch + C] = (Acc[Ox * Ch + C] / N) as u8;
					}
				}
				Acc.iter_mut().for_each(|A| *A = 0);
				RowsIn = 0;
			}
		}
		std::hint::black_box(&Out);
		Some(())
	};
	Run().is_some()

}

#[cfg(windows)]
fn dc_pixels(P: &std::path::Path, Size: u32, Threads: usize, Skip: bool) -> Option<(usize, usize, Vec<u8>, usize, usize)> {

	let T = std::time::Instant::now();
	let Bytes = std::fs::read(P).ok()?;
	if std::env::var("PROBE_PHASES").is_ok() {
		eprintln!("  read {:.1} ms", T.elapsed().as_secs_f64() * 1000.0);
	}
	let D = fw_core::dcjpeg::decode(&Bytes, Size, Threads, Skip, &|| {})?;
	let (SegmentsDecoded, SegmentsTotal) = (D.segments_decoded, D.segments_total);
	let (Ow, Oh, Out) = fw_core::dcjpeg::to_rgb(&D);
	Some((Ow, Oh, Out, SegmentsDecoded, SegmentsTotal))

}

#[cfg(windows)]
fn dc_thumb(P: &std::path::Path, Size: u32, Threads: usize, Skip: bool) -> bool {
	dc_pixels(P, Size, Threads, Skip).is_some()
}

#[cfg(windows)]
fn dc_check(P: &std::path::Path, Size: u32) {

	let Some((Ow, Oh, Dc, Used, Total)) = dc_pixels(P, Size, 16, true) else {
		eprintln!("dc {}: not decoded", P.display());
		return;
	};
	let Some(W) = wic_exact(P, Ow as u32, Oh as u32) else { return };
	let Diff: u64 = (0..Ow * Oh).map(|I| (0..3).map(|C| (Dc[I * 3 + C] as i32 - W[I * 4 + 2 - C] as i32).unsigned_abs() as u64).sum::<u64>()).sum();
	eprintln!("dc {}: {Ow}x{Oh}, {Used}/{Total} intervals decoded, mean difference from WIC {:.2}", P.display(), Diff as f64 / (Ow * Oh * 3) as f64);
	if let Ok(Dir) = std::env::var("PROBE_SAVE") {
		let Name = P.file_stem().unwrap().to_string_lossy().to_string();
		let _ = image::RgbImage::from_raw(Ow as u32, Oh as u32, Dc).map(|I| I.save(format!("{Dir}/{Name}-dc.png")));
		let Rgb: Vec<u8> = W.chunks_exact(4).flat_map(|B| [B[2], B[1], B[0]]).collect();
		let _ = image::RgbImage::from_raw(Ow as u32, Oh as u32, Rgb).map(|I| I.save(format!("{Dir}/{Name}-wic.png")));
	}

}

#[cfg(windows)]
fn wic_exact(P: &std::path::Path, W: u32, H: u32) -> Option<Vec<u8>> {

	use windows::Win32::Foundation::GENERIC_READ;
	use windows::Win32::Graphics::Imaging::*;
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
	use windows::core::PCWSTR;
	let Wz = P.as_os_str().encode_wide_z();
	unsafe {
		let F: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
		let Dec = F.CreateDecoderFromFilename(PCWSTR(Wz.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
		let Frame = Dec.GetFrame(0).ok()?;
		let Sc = F.CreateBitmapScaler().ok()?;
		Sc.Initialize(&Frame, W, H, WICBitmapInterpolationModeFant).ok()?;
		let Conv = F.CreateFormatConverter().ok()?;
		Conv.Initialize(&Sc, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
		let mut Data = vec![0u8; (W * H * 4) as usize];
		Conv.CopyPixels(std::ptr::null(), W * 4, &mut Data).ok()?;
		Some(Data)
	}

}

#[cfg(windows)]
fn inflate_only(P: &std::path::Path) -> bool {

	let Ok(B) = std::fs::read(P) else { return false };
	let mut Z = Vec::new();
	let (mut I, mut Raw) = (8usize, 0usize);
	while I + 8 <= B.len() {
		let L = u32::from_be_bytes([B[I], B[I + 1], B[I + 2], B[I + 3]]) as usize;
		let T = &B[I + 4..I + 8];
		if T == b"IHDR" {
			let W = u32::from_be_bytes([B[I + 8], B[I + 9], B[I + 10], B[I + 11]]) as usize;
			let H = u32::from_be_bytes([B[I + 12], B[I + 13], B[I + 14], B[I + 15]]) as usize;
			let Bpp = match B[I + 17] {
				6 => 4,
				2 => 3,
				4 => 2,
				_ => 1,
			} * (B[I + 16] as usize / 8).max(1);
			Raw = (W * Bpp + 1) * H;
		}
		if T == b"IDAT" {
			Z.extend_from_slice(&B[I + 8..I + 8 + L]);
		}
		I += 12 + L;
	}
	let mut Out = Vec::with_capacity(Raw);
	let mut D = flate2::Decompress::new(true);
	D.decompress_vec(&Z, &mut Out, flate2::FlushDecompress::Finish).is_ok() && Out.len() == Raw

}

#[cfg(windows)]
fn cache_bench(Files: &[std::path::PathBuf], Size: u32) {

	use std::time::Instant;
	let Thumbs: Vec<(u32, u32, Vec<u8>, bool)> = Files
		.iter()
		.filter(|P| matches!(kind_of(P), Some(Kind::Jpeg | Kind::Png | Kind::Raw)))
		.filter_map(|P| {
			let (W, H) = wic_size(P)?;
			let K = Size as f64 / W.max(H) as f64;
			let (Tw, Th) = (((W as f64 * K).round() as u32).max(1), ((H as f64 * K).round() as u32).max(1));
			let Px = wic_exact(P, Tw, Th)?;
			let Alpha = Px.chunks_exact(4).any(|B| B[3] != 255);
			Some((Tw, Th, Px, Alpha))
		})
		.collect();
	let N = Thumbs.len();
	let AlphaN = Thumbs.iter().filter(|T| T.3).count();
	println!("\n{} thumbnails of {Size}px ({AlphaN} with transparency)", N);
	println!("  {:<16} {:>9} {:>10} {:>10}", "kept as", "avg KB", "store ms", "read ms");
	type Enc = fn(u32, u32, &[u8]) -> Vec<u8>;
	type Dec = fn(&[u8], u32, u32) -> Option<Vec<u8>>;
	let Ways: Vec<(&str, Enc, Dec)> = vec![
		("raw BGRA", |_, _, Px| Px.to_vec(), |B, _, _| Some(B.to_vec())),
		("raw + zstd 1", |_, _, Px| zstd::bulk::compress(Px, 1).unwrap(), |B, W, H| zstd::bulk::decompress(B, (W * H * 4) as usize).ok()),
		("raw + zstd 3", |_, _, Px| zstd::bulk::compress(Px, 3).unwrap(), |B, W, H| zstd::bulk::decompress(B, (W * H * 4) as usize).ok()),
		("QOI", |W, H, Px| {
			let mut out = Vec::new();
			image::codecs::qoi::QoiEncoder::new(&mut out).write_image(&to_rgba(Px), W, H, image::ExtendedColorType::Rgba8).unwrap();
			out
		}, |B, _, _| image::load_from_memory_with_format(B, image::ImageFormat::Qoi).ok().map(|i| i.to_rgba8().into_raw())),
		("PNG fast", |W, H, Px| {
			let mut out = Vec::new();
			image::codecs::png::PngEncoder::new_with_quality(&mut out, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive)
				.write_image(&to_rgba(Px), W, H, image::ExtendedColorType::Rgba8)
				.unwrap();
			out
		}, |B, _, _| image::load_from_memory_with_format(B, image::ImageFormat::Png).ok().map(|i| i.to_rgba8().into_raw())),
		("WebP lossless", |W, H, Px| {
			let mut out = Vec::new();
			image::codecs::webp::WebPEncoder::new_lossless(&mut out).write_image(&to_rgba(Px), W, H, image::ExtendedColorType::Rgba8).unwrap();
			out
		}, |B, _, _| image::load_from_memory_with_format(B, image::ImageFormat::WebP).ok().map(|i| i.to_rgba8().into_raw())),
		("JPEG q85", |W, H, Px| {
			let mut out = Vec::new();
			image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).write_image(&to_rgb(Px), W, H, image::ExtendedColorType::Rgb8).unwrap();
			out
		}, |B, _, _| image::load_from_memory_with_format(B, image::ImageFormat::Jpeg).ok().map(|i| i.to_rgba8().into_raw())),
		("JPEG q75", |W, H, Px| {
			let mut out = Vec::new();
			image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 75).write_image(&to_rgb(Px), W, H, image::ExtendedColorType::Rgb8).unwrap();
			out
		}, |B, _, _| image::load_from_memory_with_format(B, image::ImageFormat::Jpeg).ok().map(|i| i.to_rgba8().into_raw())),
	];
	for (Name, Enc, Dec) in Ways {
		let mut Bytes = 0usize;
		let mut Kept = Vec::new();
		let T = Instant::now();
		for (W, H, Px, _) in &Thumbs {
			let E = Enc(*W, *H, Px);
			Bytes += E.len();
			Kept.push(E);
		}
		let Store = T.elapsed().as_secs_f64() * 1000.0 / N as f64;
		let T = Instant::now();
		let mut IsOk = 0;
		for ((W, H, _, _), E) in Thumbs.iter().zip(&Kept) {
			IsOk += Dec(E, *W, *H).is_some() as usize;
		}
		let read = T.elapsed().as_secs_f64() * 1000.0 / N as f64;
		println!("  {:<16} {:>9.1} {:>10.2} {:>10.3}{}", Name, Bytes as f64 / N as f64 / 1024.0, Store, read, if IsOk == N { "" } else { "  (failed some)" });
	}

}

#[cfg(windows)]
fn to_rgba(Px: &[u8]) -> Vec<u8> {
	Px.chunks_exact(4).flat_map(|B| [B[2], B[1], B[0], B[3]]).collect()
}

#[cfg(windows)]
fn to_rgb(Px: &[u8]) -> Vec<u8> {
	Px.chunks_exact(4).flat_map(|B| [B[2], B[1], B[0]]).collect()
}

#[cfg(windows)]
fn wic_size(P: &std::path::Path) -> Option<(u32, u32)> {

	use windows::Win32::Foundation::GENERIC_READ;
	use windows::Win32::Graphics::Imaging::*;
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
	use windows::core::PCWSTR;
	let Wz = P.as_os_str().encode_wide_z();
	unsafe {
		let F: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
		let Dec = F.CreateDecoderFromFilename(PCWSTR(Wz.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
		let Frame = Dec.GetFrame(0).ok()?;
		let (mut W, mut H) = (0u32, 0u32);
		Frame.GetSize(&mut W, &mut H).ok()?;
		Some((W, H))
	}

}

#[cfg(windows)]
fn video_gpu(P: &std::path::Path, Size: u32) -> bool {

	use rustdecoder::present::{Colorimetry, Converter, Params, Source};
	thread_local! {
		static CONV: std::cell::RefCell<Option<(usize, Converter)>> = const { std::cell::RefCell::new(None) };
	}
	let T = std::time::Instant::now();
	let Ok(mut Dec) = rustdecoder::VideoDecoder::open(P) else { return false };
	let Opened = T.elapsed().as_secs_f64() * 1000.0;
	let Ok(Some(Frame)) = Dec.next_frame() else { return false };
	let Decoded = T.elapsed().as_secs_f64() * 1000.0;
	let Info = Dec.info().clone();
	let Params = Params { colour: Colorimetry::from_vui(&Info.vui, Info.width, Info.height), rotation: Info.rotation, flip: false };
	let Gpu = Dec.gpu();
	let Key = windows::core::Interface::as_raw(&Gpu.device) as usize;
	let R = CONV.with(|C| {
		let mut C = C.borrow_mut();
		if C.as_ref().is_none_or(|(K, _)| *K != Key) {
			*C = Converter::new(&Gpu.device, &Gpu.context).ok().map(|V| (Key, V));
		}
		let Conv = &mut C.as_mut()?.1;
		let Made = T.elapsed().as_secs_f64() * 1000.0;
		let R = Conv.thumbnail(&Source::from_frame(&Frame), &Params, Size).ok();
		Some((Made, R))
	});
	let Some((Made, Some((W, H, Px)))) = R else { return false };
	if std::env::var("PROBE_PHASES").is_ok() {
		eprintln!("  video-gpu: open {Opened:.1} ms, first frame {:.1} ms, converter {:.1} ms, thumbnail {:.1} ms ({W}x{H})", Decoded - Opened, Made - Decoded, T.elapsed().as_secs_f64() * 1000.0 - Made);
	}
	if let Ok(Dir) = std::env::var("PROBE_SAVE") {
		let Rgb: Vec<u8> = Px.chunks_exact(4).flat_map(|B| [B[2], B[1], B[0]]).collect();
		let Name = P.file_stem().unwrap().to_string_lossy().to_string();
		let _ = image::RgbImage::from_raw(W, H, Rgb).map(|I| I.save(format!("{Dir}/{Name}-gpu.png")));
	}
	true

}

#[cfg(windows)]
fn video(P: &std::path::Path) -> bool {

	let T = std::time::Instant::now();
	let Ok(mut Dec) = rustdecoder::VideoDecoder::open(P) else { return false };
	let Opened = T.elapsed().as_secs_f64() * 1000.0;
	let Ok(Some(Frame)) = Dec.next_frame() else { return false };
	let Decoded = T.elapsed().as_secs_f64() * 1000.0;
	let IsOk = Dec.read_back(&Frame).is_ok();
	if std::env::var("PROBE_PHASES").is_ok() {
		eprintln!("  video: open {Opened:.1} ms, first frame {:.1} ms, read back {:.1} ms", Decoded - Opened, T.elapsed().as_secs_f64() * 1000.0 - Decoded);
	}
	IsOk

}

#[cfg(not(windows))]
fn main() {}
