mod ans;
mod bits;
mod modular;
mod par;
mod vardct;
mod xyb;

use bits::{BitWriter, U32Form, ceil_log2, put_u32};
use modular::{Chan, T, Tree};

pub const MAX_SIDE: u32 = 1 << 30;

const EPF_SIGMA_DEFAULT: [f32; 4] = [0.46, 0.9, 6.5, 2.0 / 3.0];

const GROUP: usize = 256;

#[derive(Clone, Debug)]
pub struct Tuning {
	pub distance: f32,
	pub strength: f32,
	pub dc_mult: f32,
	pub round_threshold: f32,
	pub epf_iters: u32,
	pub gaborish: bool,
	pub epf_sharpness: u8,
	pub epf_sigma: [f32; 4],
	pub verbose: bool,
	pub x_qm_scale: u32,
	pub b_qm_scale: u32,
	pub dc_scale: [f32; 3],
	pub band_delta: [[f32; 6]; 3],
	pub cfl: bool,
	pub cfl_tiles: bool,
	pub threads: usize,
	pub big_blocks: bool,
	pub big_max_nonzero: usize,
	pub big_bias: f32,
	pub big_min_pixels: usize,
	pub skip_lf_smoothing: bool,
}

impl Tuning {
	pub fn from_quality(Quality: f32) -> Tuning {

		let Q = Quality.clamp(0.0, 100.0);
		let Distance = if Q >= 100.0 {
			0.01
		} else if Q >= 30.0 {
			0.1 + (100.0 - Q) * 0.09
		} else {
			6.4 + 2.5f32.powf((30.0 - Q) / 5.0) * 0.1 - 0.1
		};
		Tuning {
			distance: Distance,
			strength: 1.0,
			dc_mult: 0.45,
			round_threshold: 0.5,
			epf_iters: 1,
			gaborish: false,
			epf_sharpness: 7,
			epf_sigma: [0.7, 0.9, 6.5, 2.0 / 3.0],
			verbose: false,
			x_qm_scale: 2,
			b_qm_scale: 2,
			dc_scale: [1.0; 3],
			band_delta: [[0.0; 6]; 3],
			cfl: true,
			cfl_tiles: true,
			threads: 0,
			big_blocks: true,
			big_max_nonzero: 120,
			big_bias: 0.9,
			big_min_pixels: 300_000,
			skip_lf_smoothing: true,
		}

	}

	pub fn set(&mut self, Key: &str, V: f32) -> bool {

		match Key {
			"q" => *self = Tuning::from_quality(V),
			"strength" => self.strength = V,
			"dc" => self.dc_mult = V,
			"round" => self.round_threshold = V,
			"epf" => self.epf_iters = V as u32,
			"gab" => self.gaborish = V > 0.0,
			"sharp" => self.epf_sharpness = V as u8,
			"verbose" => self.verbose = V > 0.0,
			"eq" => self.epf_sigma[0] = V,
			"e0" => self.epf_sigma[1] = V,
			"e2" => self.epf_sigma[2] = V,
			"eb" => self.epf_sigma[3] = V,
			"xqm" => self.x_qm_scale = V as u32,
			"bqm" => self.b_qm_scale = V as u32,
			"cfl" => self.cfl = V > 0.0,
			"tiles" => self.cfl_tiles = V > 0.0,
			"threads" => self.threads = V as usize,
			"big" => self.big_blocks = V > 0.0,
			"bigmax" => self.big_max_nonzero = V as usize,
			"bigbias" => self.big_bias = V,
			"bigmin" => self.big_min_pixels = V as usize,
			"lfsmooth" => self.skip_lf_smoothing = V == 0.0,
			"dcx" => self.dc_scale[0] = V,
			"dcy" => self.dc_scale[1] = V,
			"dcb" => self.dc_scale[2] = V,
			K if K.len() == 3 && K.starts_with('w') => {
				let C = match &K[1..2] {
					"x" => 0,
					"y" => 1,
					"b" => 2,
					_ => return false,
				};
				let I: usize = K[2..3].parse().unwrap_or(9);
				if I > 5 {
					return false;
				}
				self.band_delta[C][I] = V;
			}
			_ => return false,
		}
		true

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
	EmptyPicture,
	BufferTooShort { needed: usize, got: usize },
	TooLarge,
}

impl std::fmt::Display for Error {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Error::EmptyPicture => write!(F, "the picture has no pixels"),
			Error::BufferTooShort { needed: Needed, got: Got } => write!(F, "the pixel buffer holds {Got} bytes, {Needed} are needed"),
			Error::TooLarge => write!(F, "the picture is too big for JPEG XL"),
		}
	}
}

impl std::error::Error for Error {}

pub fn encode(Width: u32, Height: u32, Rgba: &[u8], HasAlpha: bool, Quality: f32) -> Result<Vec<u8>, Error> {
	encode_tuned(Width, Height, Rgba, HasAlpha, &Tuning::from_quality(Quality))
}

pub fn encode_tuned(Width: u32, Height: u32, Rgba: &[u8], HasAlpha: bool, Tuning: &Tuning) -> Result<Vec<u8>, Error> {

	if Width == 0 || Height == 0 {
		return Err(Error::EmptyPicture);
	}
	if Width > MAX_SIDE || Height > MAX_SIDE {
		return Err(Error::TooLarge);
	}
	let (W, H) = (Width as usize, Height as usize);
	let Needed = W.checked_mul(H).and_then(|P| P.checked_mul(4)).ok_or(Error::TooLarge)?;
	if Rgba.len() < Needed {
		return Err(Error::BufferTooShort { needed: Needed, got: Rgba.len() });
	}
	let Threads = par::thread_count(Tuning.threads, W * H);
	let Started = std::time::Instant::now();
	let Lap =|What: &str| {
		if Tuning.verbose {
			eprintln!("  {What:<12} {:>8.3} ms", Started.elapsed().as_secs_f64() * 1000.0);
		}
	};
	let (Bw, Bh) = (W.div_ceil(8), H.div_ceil(8));
	let Planes = if HasAlpha {
		xyb::to_xyb(&fill_transparent(Rgba, W, H), W, H, Bw * 8, Bh * 8, Threads)
	} else {
		xyb::to_xyb(Rgba, W, H, Bw * 8, Bh * 8, Threads)
	};
	Lap("colour");

	let Strength = Tuning.strength / Tuning.distance.max(0.01);
	let RawQuant = 16u32;
	let GlobalScale = ((Strength * 65536.0 / RawQuant as f32).round() as u32).clamp(1, 8193 + 65535);
	let QuantLf = ((RawQuant as f32 * 1.09 / Tuning.dc_mult).round() as u32).clamp(1, 65536);
	let CustomLf = Tuning.dc_scale != [1.0; 3];
	let LfBits: [u16; 3] = std::array::from_fn(|C| bits::f16_bits(vardct::LF_QUANT[C] * Tuning.dc_scale[C] * 128.0));
	let LfQuant: [f32; 3] = if CustomLf {
		std::array::from_fn(|C| bits::f16_value(LfBits[C]) / 128.0)
	} else {
		vardct::LF_QUANT
	};
	let CustomBands = Tuning.band_delta != [[0.0; 6]; 3];
	let BandBits: [[u16; 6]; 3] = std::array::from_fn(|C| {
		std::array::from_fn(|I| {
			let D = vardct::DCT8_BANDS[C][I];
			if I == 0 { bits::f16_bits(D / 64.0 * (1.0 + Tuning.band_delta[C][0])) } else { bits::f16_bits(D + Tuning.band_delta[C][I]) }
		})
	});
	let Bands: [[f32; 6]; 3] = std::array::from_fn(|C| {
		std::array::from_fn(|I| {
			let V = bits::f16_value(BandBits[C][I]);
			if I == 0 { V * 64.0 } else { V }
		})
	});
	let Weight = vardct::dct8_weights(&if CustomBands { Bands } else { vardct::DCT8_BANDS });
	let Coefs = vardct::analyze(&Planes, Bw, Bh, Threads);
	Lap("dct");
	let Fit = if Tuning.cfl { vardct::fit_cfl(&Coefs) } else { [0.0, 1.0, 0.0, 1.0] };
	let Small = |V: f32| if V.abs() < 1e-3 { 0.0 } else { V };
	let BaseBits = [bits::f16_bits(Small(Fit[0])), bits::f16_bits(Small(Fit[1]))];
	let Base = [bits::f16_value(BaseBits[0]), bits::f16_value(BaseBits[1])];
	let LfOff: [i32; 2] = [((Fit[2] - Base[0]) * 84.0).round().clamp(-128.0, 127.0) as i32, ((Fit[3] - Base[1]) * 84.0).round().clamp(-128.0, 127.0) as i32];
	let Cfl = [Base[0], Base[1], Base[0] + LfOff[0] as f32 / 84.0, Base[1] + LfOff[1] as f32 / 84.0];
	let Q = vardct::Quant {
		global_scale: GlobalScale,
		quant_lf: QuantLf,
		lf_quant: LfQuant,
		weight: Weight,
		cfl: Cfl,
		round_offset: Tuning.round_threshold,
		x_qm_scale: Tuning.x_qm_scale,
		b_qm_scale: Tuning.b_qm_scale,
	};
	let QuantMap = vec![RawQuant as u16; Bw * Bh];
	let Tiles = (Bw.div_ceil(8), Bh.div_ceil(8));
	let TileCfl = if Tuning.cfl_tiles { vardct::fit_cfl_tiles(&Coefs, Bw, Bh, [Cfl[0], Cfl[1]]) } else { vec![[0, 0]; Tiles.0 * Tiles.1] };
	let Big = (Tuning.big_blocks && W * H >= Tuning.big_min_pixels).then_some(vardct::BigParams { max_nonzero: Tuning.big_max_nonzero, bias: Tuning.big_bias });
	let Blocks = vardct::quantize(&Planes, &Coefs, Bw, Bh, &QuantMap, &TileCfl, &Q, Big.as_ref(), Threads);
	drop((Planes, Coefs));
	Lap("quantize");

	let (Lfw, Lfh) = (Bw.div_ceil(256usize), Bh.div_ceil(256usize));
	let NLf = Lfw * Lfh;
	let (Gw, Gh) = (W.div_ceil(GROUP), H.div_ceil(GROUP));
	let NGroups = Gw * Gh;
	let N = NLf as i32;
	let tree = Tree::new(T::Split(
		1,
		3 * N + 17,
		grad(),
		Box::new(T::Split(
			1,
			2 * N,
			Box::new(T::Split(
				0,
				2,
				grad(),
				Box::new(T::Split(0, 1, Box::new(T::Split(2, 0, grad(), grad())), grad())),
			)),
			Box::new(T::Split(
				1,
				0,
				Box::new(T::Split(0, 1, grad(), Box::new(T::Split(0, 0, grad(), grad())))),
				grad(),
			)),
		)),
	));
	let LfRect = |Lg: usize| {
		let (X0, Y0) = (Lg % Lfw * 256usize, Lg / Lfw * 256usize);
		(X0, Y0, (X0 + 256usize).min(Bw), (Y0 + 256usize).min(Bh))
	};
	let LfTokens: Vec<(Vec<ans::Token>, Vec<ans::Token>, usize)> = par::par_map(NLf, Threads, |Lg| {
		let (X0, Y0, X1, Y1) = LfRect(Lg);
		let mut DcTokens = Vec::new();
		modular::encode_channels(&vardct::dc_channels(&Blocks, X0, Y0, X1, Y1), 1 + Lg as u32, &tree, &mut DcTokens);
		let (Lw, Lh) = (X1 - X0, Y1 - Y0);
		let Nb = Lw * Lh;
		let (Tw, Th) = (Lw.div_ceil(8), Lh.div_ceil(8));
		let mut Tile = [Vec::with_capacity(Tw * Th), Vec::with_capacity(Tw * Th)];
		for Ty in 0..Th {
			for Tx in 0..Tw {
				let t = TileCfl[(Y0 / 8 + Ty) * Tiles.0 + X0 / 8 + Tx];
				Tile[0].push(t[0]);
				Tile[1].push(t[1]);
			}
		}
		let [T0, T1] = Tile;
		let (mut Qdata, Quants) = Blocks.meta(X0, Y0, X1, Y1);
		let Count = Qdata.len();
		Qdata.extend(Quants);
		let Meta = [
			Chan { w: Tw, h: Th, data: T0 },
			Chan { w: Tw, h: Th, data: T1 },
			Chan { w: Count, h: 2, data: Qdata },
			Chan { w: Lw, h: Lh, data: vec![Tuning.epf_sharpness as i32; Nb] },
		];
		let mut MetaTokens = Vec::new();
		modular::encode_channels(&Meta, 1 + 2 * NLf as u32 + Lg as u32, &tree, &mut MetaTokens);
		(DcTokens, MetaTokens, Count)
	});

	let mut AlphaGlobal: Vec<ans::Token> = Vec::new();
	let mut AlphaGroups: Vec<Vec<ans::Token>> = Vec::new();
	if HasAlpha {
		if NGroups == 1 {
			let Alpha: Vec<i32> = Rgba.chunks_exact(4).take(W * H).map(|P| P[3] as i32).collect();
			let (Pred, Id) = tree.leaf_of(0, 0);
			modular::encode_gradient(&Chan { w: W, h: H, data: Alpha }, Pred, Id, &mut AlphaGlobal);
		} else {
			AlphaGroups = par::par_map(NGroups, Threads, |G| {
				let (X0, Y0) = (G % Gw * GROUP, G / Gw * GROUP);
				let (X1, Y1) = ((X0 + GROUP).min(W), (Y0 + GROUP).min(H));
				let mut Data = Vec::with_capacity((X1 - X0) * (Y1 - Y0));
				for Y in Y0..Y1 {
					Data.extend(Rgba[(Y * W + X0) * 4..(Y * W + X1) * 4].chunks_exact(4).map(|P| P[3] as i32));
				}
				let (Pred, Id) = tree.leaf_of(3 * NLf as u32 + 18 + G as u32, 0);
				let mut t = Vec::new();
				modular::encode_gradient(&Chan { w: X1 - X0, h: Y1 - Y0, data: Data }, Pred, Id, &mut t);
				t
			});
		}
	}
	let mut LeafStreams: Vec<&[ans::Token]> = vec![&AlphaGlobal];
	for (A, B, _) in &LfTokens {
		LeafStreams.push(A);
		LeafStreams.push(B);
	}
	LeafStreams.extend(AlphaGroups.iter().map(|t| t.as_slice()));
	let LeafCodes = ans::build_codes(tree.num_leaves, &LeafStreams);
	Lap("lf+alpha");

	let GroupTokens: Vec<Vec<ans::Token>> = par::par_map(NGroups, Threads, |G| {
		let mut t = Vec::new();
		vardct::group_tokens(&Blocks, G % Gw, G / Gw, &mut t);
		t
	});
	Lap("tokens");
	let AcCodes = ans::build_codes(vardct::NUM_AC_CONTEXTS, &GroupTokens.iter().map(|t| t.as_slice()).collect::<Vec<_>>());
	Lap("clusters");

	let mut LfGlobal = BitWriter::new();
	if CustomLf {
		LfGlobal.put(0, 1);
		for B in LfBits {
			LfGlobal.put(B as u64, 16);
		}
	} else {
		LfGlobal.put(1, 1);
	}
	put_global_scale(&mut LfGlobal, GlobalScale);
	put_quant_lf(&mut LfGlobal, QuantLf);
	LfGlobal.put(0, 1);
	LfGlobal.put(0, 12);
	LfGlobal.put(0, 4);
	let CtxMap: Vec<u8> = (0..3 * 13).map(|I| (I / 13).min(1) as u8 + 2 * (I % 13 == 2) as u8).collect();
	ans::write_context_map(&mut LfGlobal, &CtxMap, 4);
	if Tuning.cfl {
		LfGlobal.put(0, 1);
		LfGlobal.put(0, 2);
		LfGlobal.put(BaseBits[0] as u64, 16);
		LfGlobal.put(BaseBits[1] as u64, 16);
		LfGlobal.put((LfOff[0] + 128) as u64, 8);
		LfGlobal.put((LfOff[1] + 128) as u64, 8);
	} else {
		LfGlobal.put(1, 1);
	}
	LfGlobal.put(1, 1);
	tree.write(&mut LfGlobal);
	LeafCodes.write_header(&mut LfGlobal);
	if HasAlpha {
		modular::write_stream_header(&mut LfGlobal);
		if NGroups == 1 {
			LeafCodes.write_stream(&mut LfGlobal, &AlphaGlobal);
		} else {
			LeafCodes.write_stream(&mut LfGlobal, &[]);
		}
	}

	let LfGroups: Vec<BitWriter> = par::par_map(NLf, Threads, |Lg| {
		let (X0, Y0, X1, Y1) = LfRect(Lg);
		let Nb = (X1 - X0) * (Y1 - Y0);
		let mut B = BitWriter::new();
		B.put(0, 2);
		modular::write_stream(&mut B, &LeafCodes, &LfTokens[Lg].0);
		B.put((LfTokens[Lg].2 - 1) as u64, ceil_log2(Nb));
		modular::write_stream(&mut B, &LeafCodes, &LfTokens[Lg].1);
		B
	});

	let mut HfGlobal = BitWriter::new();
	if CustomBands {
		HfGlobal.put(0, 1);
		HfGlobal.put(6, 3);
		HfGlobal.put(5, 4);
		for C in 0..3 {
			for I in 0..6 {
				HfGlobal.put(BandBits[C][I] as u64, 16);
			}
		}
		for _ in 1..17 {
			HfGlobal.put(0, 3);
		}
	} else {
		HfGlobal.put(1, 1);
	}
	HfGlobal.put(0, ceil_log2(NGroups));
	HfGlobal.put(2, 2);
	AcCodes.write_header(&mut HfGlobal);

	let HfGroups: Vec<BitWriter> = par::par_map(NGroups, Threads, |G| {
		let mut B = BitWriter::new();
		AcCodes.write_stream(&mut B, &GroupTokens[G]);
		if HasAlpha && NGroups > 1 {
			modular::write_stream(&mut B, &LeafCodes, &AlphaGroups[G]);
		}
		B
	});
	Lap("streams");

	if Tuning.verbose {
		eprintln!(
			"lf_global {} B, lf groups {} B, hf_global {} B, ac {} B in {} tokens",
			LfGlobal.bit_len() / 8,
			LfGroups.iter().map(|G| G.bit_len() / 8).sum::<usize>(),
			HfGlobal.bit_len() / 8,
			HfGroups.iter().map(|G| G.bit_len() / 8).sum::<usize>(),
			GroupTokens.iter().map(|G| G.len()).sum::<usize>()
		);
	}

	let mut Out = BitWriter::new();
	Out.put(0xff, 8);
	Out.put(0x0a, 8);
	Out.put(0, 1);
	put_u32(&mut Out, Height - 1, [U32Form::Bits(9), U32Form::Bits(13), U32Form::Bits(18), U32Form::Bits(30)]);
	Out.put(0, 3);
	put_u32(&mut Out, Width - 1, [U32Form::Bits(9), U32Form::Bits(13), U32Form::Bits(18), U32Form::Bits(30)]);
	if HasAlpha {
		Out.put(0, 1);
		Out.put(0, 1);
		Out.put(0, 1);
		Out.put(0, 2);
		Out.put(1, 1);
		Out.put(1, 2);
		Out.put(1, 1);
		Out.put(1, 1);
		Out.put(1, 1);
		Out.put(0, 2);
	} else {
		Out.put(1, 1);
	}
	Out.put(1, 1);
	Out.align();

	Out.put(0, 1);
	Out.put(0, 2);
	Out.put(0, 1);
	if Tuning.skip_lf_smoothing {
		Out.put(2, 2);
		Out.put(128 - 17, 8);
	} else {
		Out.put(0, 2);
	}
	Out.put(0, 2);
	if HasAlpha {
		Out.put(0, 2);
	}
	Out.put(Q.x_qm_scale as u64, 3);
	Out.put(Q.b_qm_scale as u64, 3);
	Out.put(0, 2);
	Out.put(0, 1);
	Out.put(0, 2);
	if HasAlpha {
		Out.put(0, 2);
	}
	Out.put(1, 1);
	Out.put(0, 2);
	Out.put(0, 1);
	Out.put(Tuning.gaborish as u64, 1);
	if Tuning.gaborish {
		Out.put(0, 1);
	}
	Out.put(Tuning.epf_iters as u64, 2);
	if Tuning.epf_iters > 0 {
		Out.put(0, 1);
		Out.put(0, 1);
		if Tuning.epf_sigma == EPF_SIGMA_DEFAULT {
			Out.put(0, 1);
		} else {
			Out.put(1, 1);
			for V in Tuning.epf_sigma {
				Out.put(bits::f16_bits(V) as u64, 16);
			}
		}
	}
	Out.put(0, 2);
	Out.put(0, 2);

	Out.put(0, 1);
	Out.align();
	let mut Sections: Vec<Vec<u8>> = Vec::new();
	if NLf == 1 && NGroups == 1 {
		let mut All = LfGlobal;
		All.append(&LfGroups[0]);
		All.append(&HfGlobal);
		All.append(&HfGroups[0]);
		Sections.push(All.finish());
	} else {
		Sections.push(LfGlobal.finish());
		for G in LfGroups {
			Sections.push(G.finish());
		}
		Sections.push(HfGlobal.finish());
		for G in HfGroups {
			Sections.push(G.finish());
		}
	}
	for S in &Sections {
		put_u32(
			&mut Out,
			S.len() as u32,
			[U32Form::Bits(10), U32Form::BitsOffset(14, 1024), U32Form::BitsOffset(22, 17408), U32Form::BitsOffset(30, 4211712)],
		);
	}
	Out.align();
	let mut Bytes = Out.finish();
	Bytes.reserve(Sections.iter().map(|S| S.len()).sum());
	for S in Sections {
		Bytes.extend_from_slice(&S);
	}
	Lap("done");
	Ok(Bytes)

}

fn grad() -> Box<T> {
	Box::new(T::Leaf(modular::PRED_GRADIENT))
}

fn fill_transparent(Rgba: &[u8], W: usize, H: usize) -> std::borrow::Cow<'_, [u8]> {

	if !Rgba.chunks_exact(4).take(W * H).any(|P| P[3] == 0) {
		return std::borrow::Cow::Borrowed(Rgba);
	}
	let mut Px = Rgba[..W * H * 4].to_vec();
	for Y in 0..H {
		let FirstVisible = (0..W).find(|&X| Px[(Y * W + X) * 4 + 3] != 0);
		for X in 0..W {
			let I = (Y * W + X) * 4;
			if Px[I + 3] == 0 {
				let From = if X > 0 {
					Some(I - 4)
				} else if Y > 0 {
					Some(I - W * 4)
				} else {
					FirstVisible.map(|F| (Y * W + F) * 4)
				};
				if let Some(F) = From {
					Px.copy_within(F..F + 3, I);
				}
			}
		}
	}
	std::borrow::Cow::Owned(Px)

}

fn put_global_scale(Bw: &mut BitWriter, V: u32) {
	match V {
		1..=2048 => {
			Bw.put(0, 2);
			Bw.put((V - 1) as u64, 11);
		}
		2049..=4096 => {
			Bw.put(1, 2);
			Bw.put((V - 2049) as u64, 11);
		}
		4097..=8192 => {
			Bw.put(2, 2);
			Bw.put((V - 4097) as u64, 12);
		}
		_ => {
			Bw.put(3, 2);
			Bw.put((V - 8193) as u64, 16);
		}
	}
}

fn put_quant_lf(Bw: &mut BitWriter, V: u32) {
	match V {
		16 => Bw.put(0, 2),
		1..=32 => {
			Bw.put(1, 2);
			Bw.put((V - 1) as u64, 5);
		}
		33..=256 => {
			Bw.put(2, 2);
			Bw.put((V - 1) as u64, 8);
		}
		_ => {
			Bw.put(3, 2);
			Bw.put((V - 1) as u64, 16);
		}
	}
}
