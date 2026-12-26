use std::error::Error;
use std::fs::File;
use std::io::{BufReader, BufWriter};

use fw_win::glass::{LensShot, LookParams};

fn load(Path: &str) -> Result<(u32, u32, Vec<u8>), Box<dyn Error>> {

	let mut Dec = png::Decoder::new(BufReader::new(File::open(Path)?));
	Dec.set_transformations(png::Transformations::normalize_to_color8());
	let mut Rd = Dec.read_info()?;
	let mut Buf = vec![0u8; Rd.output_buffer_size().ok_or("png too large")?];
	let Info = Rd.next_frame(&mut Buf)?;
	let n = match Info.color_type {
		png::ColorType::Rgb => 3,
		png::ColorType::Rgba => 4,
		png::ColorType::Grayscale => 1,
		png::ColorType::GrayscaleAlpha => 2,
		C => return Err(format!("png colour type {C:?} not handled").into()),
	};
	let (w, h) = (Info.width, Info.height);
	let mut Bgra = Vec::with_capacity((w * h * 4) as usize);
	for P in Buf[..(w * h) as usize * n].chunks_exact(n) {
		let (R, G, B) = if n >= 3 { (P[0], P[1], P[2]) } else { (P[0], P[0], P[0]) };
		Bgra.extend_from_slice(&[B, G, R, 255]);
	}
	Ok((w, h, Bgra))

}

fn save(Path: &str, w: u32, h: u32, Bgra: &[u8]) -> Result<(), Box<dyn Error>> {

	if let Some(Dir) = std::path::Path::new(Path).parent() {
		let _ = std::fs::create_dir_all(Dir);
	}
	let mut Rgb = Vec::with_capacity((w * h * 3) as usize);
	for P in Bgra.as_chunks::<4>().0 {
		Rgb.extend_from_slice(&[P[2], P[1], P[0]]);
	}
	let mut Enc = png::Encoder::new(BufWriter::new(File::create(Path)?), w, h);
	Enc.set_color(png::ColorType::Rgb);
	Enc.set_depth(png::BitDepth::Eight);
	Enc.write_header()?.write_image_data(&Rgb)?;
	Ok(())

}

fn floats<const N: usize>(S: &str) -> Result<[f32; N], Box<dyn Error>> {

	let V: Vec<f32> = S.split(',').map(|X| X.trim().parse()).collect::<Result<_, _>>()?;
	V.try_into().map_err(|V: Vec<f32>| format!("{S}: needs {N} numbers, has {}", V.len()).into())

}

fn paste(Pic: &mut [u8], w: u32, h: u32, Glass: &[u8], Rect: (i32, i32, u32, u32)) {

	let (X0, Y0, Rw, Rh) = Rect;
	for Y in 0..Rh as i32 {
		for X in 0..Rw as i32 {
			let (Px, Py) = (X0 + X, Y0 + Y);
			if Px < 0 || Py < 0 || Px >= w as i32 || Py >= h as i32 {
				continue;
			}
			let Gi = ((Y as u32 * Rw + X as u32) * 4) as usize;
			let Di = ((Py as u32 * w + Px as u32) * 4) as usize;
			let Inv = 255 - Glass[Gi + 3] as u32;
			for K in 0..3 {
				Pic[Di + K] = ((Glass[Gi + K] as u32 * 255 + Pic[Di + K] as u32 * Inv + 127) / 255).min(255) as u8;
			}
		}
	}

}

struct Args {
	src: String,
	out: String,
	rect: (i32, i32, u32, u32),
	dark: bool,
	scale: f32,
	radius: Option<f32>,
	lenses: Vec<[f32; 5]>,
	params: LookParams,
	calm: bool,
	clip: Option<[f32; 4]>,
	shape: Option<[f32; 4]>,
	shadow: bool,
	slide: Option<[f32; 7]>,
	frames: usize,
	hz: f32,
	crop: (u32, u32),
}

fn parse() -> Result<Args, Box<dyn Error>> {

	let (mut Src, mut Out, mut Rect, mut Dark, mut Scale, mut Radius) = (None, None, None, false, 1.0f32, None::<f32>);
	let (mut Lenses, mut Clip, mut Slide, mut Frames, mut Hz, mut Crop) = (Vec::new(), None, None, 12usize, 120.0f32, (260u32, 240u32));
	let (mut Shape, mut Shadow) = (None, false);
	let (mut Params, mut Calm) = (LookParams::DEFAULT, true);
	let mut It = std::env::args().skip(1);
	while let Some(A) = It.next() {
		match A.as_str() {
			"--src" => Src = It.next(),
			"--out" => Out = It.next(),
			"--rect" => {
				let V: Vec<i32> = It.next().ok_or("--rect needs X,Y,W,H")?.split(',').map(|S| S.trim().parse()).collect::<Result<_, _>>()?;
				if V.len() != 4 || V[2] <= 0 || V[3] <= 0 {
					return Err("--rect needs X,Y,W,H with a positive size".into());
				}
				Rect = Some((V[0], V[1], V[2] as u32, V[3] as u32));
			}
			"--dark" => Dark = true,
			"--scale" => Scale = It.next().ok_or("--scale needs a number")?.parse()?,
			"--radius" => Radius = Some(It.next().ok_or("--radius needs a number")?.parse()?),
			"--lens" => Lenses.push(floats(&It.next().ok_or("--lens needs X,Y,W,H,R")?)?),
			"--frost" => Params.frost = It.next().ok_or("--frost needs 0 to 100")?.parse()?,
			"--tint" => Params.tint = It.next().ok_or("--tint needs 0 to 100")?.parse()?,
			"--refraction" => Params.refraction = It.next().ok_or("--refraction needs 0 to 100")?.parse()?,
			"--saturation" => Params.saturation = It.next().ok_or("--saturation needs 0 to 100")?.parse()?,
			"--no-calm" => Calm = false,
			"--shape" => Shape = Some(floats(&It.next().ok_or("--shape needs X,Y,W,H")?)?),
			"--shadow" => Shadow = true,
			"--clip" => Clip = Some(floats(&It.next().ok_or("--clip needs X,Y,W,H")?)?),
			"--slide" => Slide = Some(floats(&It.next().ok_or("--slide needs X0,Y0,X1,Y1,W,H,R")?)?),
			"--frames" => Frames = It.next().ok_or("--frames needs a number")?.parse()?,
			"--hz" => Hz = It.next().ok_or("--hz needs a number")?.parse()?,
			"--crop" => {
				let V: Vec<u32> = It.next().ok_or("--crop needs W,H")?.split(',').map(|S| S.trim().parse()).collect::<Result<_, _>>()?;
				if V.len() != 2 || V[0] == 0 || V[1] == 0 {
					return Err("--crop needs W,H with a positive size".into());
				}
				Crop = (V[0], V[1]);
			}
			O => return Err(format!("unknown argument {O}").into()),
		}
	}
	Ok(Args {
		src: Src.ok_or("--src is required")?,
		out: Out.ok_or("--out is required")?,
		rect: Rect.ok_or("--rect is required")?,
		dark: Dark,
		scale: Scale,
		radius: Radius,
		lenses: Lenses,
		params: Params,
		calm: Calm,
		clip: Clip,
		shape: Shape,
		shadow: Shadow,
		slide: Slide,
		frames: Frames,
		hz: Hz,
		crop: Crop,
	})

}

fn slide_sheet(A: &Args, w: u32, h: u32, Pic: &[u8], Sl: [f32; 7]) -> Result<(), Box<dyn Error>> {

	let T = std::time::Instant::now();
	let Radius = A.radius.unwrap_or(8.0 * A.scale);
	let (From, To) = ([Sl[0], Sl[1], Sl[4], Sl[5]], [Sl[2], Sl[3], Sl[4], Sl[5]]);
	let Sim = fw_win::glass::simulate_slide(From, To, A.hz);
	let n = A.frames.clamp(1, Sim.len());
	let Pick: Vec<usize> = (0..n).map(|K| if n == 1 { 0 } else { (K * (Sim.len() - 1) + (n - 1) / 2) / (n - 1) }).collect();
	let Shots: Vec<Vec<LensShot>> = Pick.iter().map(|&I| vec![LensShot { rect: Sim[I], clip: A.clip, radius: Sl[6], opacity: 1.0 }]).collect();
	let Glasses = fw_win::glass::render_offscreen_look((Pic, w, h), A.rect, Radius, A.scale, A.dark, &A.params, A.calm, &Shots)?;
	println!(
		"{n} frames drawn in {:.0} ms; the slide takes {} refreshes at {} Hz = {:.0} ms",
		T.elapsed().as_secs_f64() * 1000.0,
		Sim.len(),
		A.hz,
		(Sim.len() - 1) as f64 * 1000.0 / A.hz as f64
	);
	let (Ux0, Uy0) = (From[0].min(To[0]), From[1].min(To[1]));
	let (Ux1, Uy1) = ((From[0] + From[2]).max(To[0] + To[2]), (From[1] + From[3]).max(To[1] + To[3]));
	let (Cx, Cy) = (A.rect.0 as f32 + (Ux0 + Ux1) / 2.0, A.rect.1 as f32 + (Uy0 + Uy1) / 2.0);
	let (Cw, Ch) = (A.crop.0.min(w), A.crop.1.min(h));
	let Ox = ((Cx - Cw as f32 / 2.0).round() as i32).clamp(0, (w - Cw) as i32) as u32;
	let Oy = ((Cy - Ch as f32 / 2.0).round() as i32).clamp(0, (h - Ch) as i32) as u32;
	let (Cols, Gap) = (4u32, 4u32);
	let Rows = (n as u32).div_ceil(Cols);
	let (Sw, Sh) = (Cols * Cw + (Cols + 1) * Gap, Rows * Ch + (Rows + 1) * Gap);
	let mut Sheet = vec![24u8; (Sw * Sh * 4) as usize];
	for (K, Glass) in Glasses.iter().enumerate() {
		let mut Frame = Pic.to_vec();
		paste(&mut Frame, w, h, Glass, A.rect);
		let (Tx, Ty) = (Gap + (K as u32 % Cols) * (Cw + Gap), Gap + (K as u32 / Cols) * (Ch + Gap));
		for Y in 0..Ch {
			let Si = (((Oy + Y) * w + Ox) * 4) as usize;
			let Di = (((Ty + Y) * Sw + Tx) * 4) as usize;
			Sheet[Di..Di + (Cw * 4) as usize].copy_from_slice(&Frame[Si..Si + (Cw * 4) as usize]);
		}
		let R = Sim[Pick[K]];
		println!("frame {K:2}: t = {:4.0} ms  lens y {:6.1}  h {:5.1}", Pick[K] as f64 * 1000.0 / A.hz as f64, R[1], R[3]);
	}
	save(&A.out, Sw, Sh, &Sheet)?;
	println!("wrote {} (crop {Cw}x{Ch} at {Ox},{Oy})", A.out);
	Ok(())

}

fn run() -> Result<(), Box<dyn Error>> {

	let A = parse()?;
	let (w, h, mut Pic) = load(&A.src)?;
	if let Some(Sl) = A.slide {
		return slide_sheet(&A, w, h, &Pic, Sl);
	}
	let Radius = A.radius.unwrap_or(8.0 * A.scale);
	let T = std::time::Instant::now();
	if let Some(Shape) = A.shape {
		let Opts = fw_win::glass::GlassOptions {
			dark: A.dark,
			radius_px: Some(Radius),
			cut_corners: true,
			shape: Some(Shape),
			shadow: A.shadow.then_some(fw_win::glass::Shadow::SOFT),
			notch_ear: None,
		};
		let Glass = fw_win::glass::render_offscreen_shape((&Pic, w, h), A.rect, Opts, A.scale, &A.params, A.calm)?;
		println!("shape {Shape:?} in a window of {:?} drawn in {:.0} ms ({}{})", A.rect, T.elapsed().as_secs_f64() * 1000.0, if A.dark { "dark" } else { "light" }, if A.shadow { ", with the shadow" } else { "" });
		paste(&mut Pic, w, h, &Glass, A.rect);
		save(&A.out, w, h, &Pic)?;
		println!("wrote {}", A.out);
		return Ok(());
	}
	let Shots: Vec<LensShot> = A.lenses.iter().map(|L| LensShot { rect: [L[0], L[1], L[2], L[3]], clip: A.clip, radius: L[4], opacity: 1.0 }).collect();
	let Glass = fw_win::glass::render_offscreen_look((&Pic, w, h), A.rect, Radius, A.scale, A.dark, &A.params, A.calm, &[Shots])?.remove(0);
	println!(
		"glass drawn in {:.0} ms (rect {:?}, radius {Radius} px, scale {}, {}, {} lenses, frost {} tint {} refraction {} saturation {}{})",
		T.elapsed().as_secs_f64() * 1000.0,
		A.rect,
		A.scale,
		if A.dark { "dark" } else { "light" },
		A.lenses.len(),
		A.params.frost,
		A.params.tint,
		A.params.refraction,
		A.params.saturation,
		if A.calm { "" } else { ", small pieces without the bounded rim" }
	);
	paste(&mut Pic, w, h, &Glass, A.rect);
	save(&A.out, w, h, &Pic)?;
	println!("wrote {}", A.out);
	Ok(())

}

fn main() {
	if let Err(E) = run() {
		eprintln!("glass_shot: {E}");
		std::process::exit(1);
	}
}
