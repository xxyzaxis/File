use std::sync::OnceLock;

use crate::ans::Token;
use crate::modular::{Chan, pack_signed};

pub const GROUP_BLOCKS: usize = 32;

pub const DCT8_BANDS: [[f32; 6]; 3] = [
	[3150.0, 0.0, -0.4, -0.4, -0.4, -2.0],
	[560.0, 0.0, -0.3, -0.3, -0.3, -0.3],
	[512.0, -2.0, -1.0, 0.0, -1.0, -2.0],
];

pub const LF_QUANT: [f32; 3] = [1.0 / 4096.0, 1.0 / 512.0, 1.0 / 256.0];
const QUANT_BIAS: [f32; 3] = [1.0 - 0.05465007330715401, 1.0 - 0.07005449891748593, 1.0 - 0.049935103337343655];

pub const COEFF_FREQ_CONTEXT: [usize; 64] = [
	0xBAD, 0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 30, 32, 32, 34, 34, 36, 36, 38, 38, 40, 40, 42, 42, 44,
	44, 46, 46, 46, 46, 48, 48, 48, 48, 50, 50, 50, 50, 52, 52, 52, 52, 54, 54, 54, 54, 56, 56, 56, 56, 58, 58, 58, 58, 60, 60,
	60, 60,
];

pub const COEFF_NUM_NONZERO_CONTEXT: [usize; 64] = [
	0xBAD, 0, 62, 124, 124, 186, 186, 186, 186, 246, 246, 246, 246, 304, 304, 304, 304, 304, 304, 304, 304, 360, 360, 360, 360,
	360, 360, 360, 360, 360, 360, 360, 360, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412,
	412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412, 412,
];

pub const NUM_BLOCK_CONTEXTS: usize = 4;
pub const NUM_AC_CONTEXTS: usize = NUM_BLOCK_CONTEXTS * (37usize + 458usize);

struct Tables {
	order8: Vec<u16>,
	dct: [[f32; 8]; 8],
	order16: Vec<u16>,
	dct16: [[f32; 16]; 16],
	weight16: [[f32; 256]; 3],
}

pub fn dct8_weights(Params: &[[f32; 6]; 3]) -> [[f32; 64]; 3] {
	std::array::from_fn(|C| {
		let W = band_weights(8, &Params[C]);
		std::array::from_fn(|I| W[I])
	})
}

fn band_weights(N: usize, Params: &[f32]) -> Vec<f32> {

	let Mult = |V: f32| if V > 0.0 { 1.0 + V } else { 1.0 / (1.0 - V) };
	let mut Bands = [0f32; 17];
	Bands[0] = Params[0];
	for I in 1..Params.len() {
		Bands[I] = Bands[I - 1] * Mult(Params[I]);
	}
	let Scale = (Params.len() - 1) as f32 / (std::f32::consts::SQRT_2 + 1e-6);
	let Rcp = Scale / (N - 1) as f32;
	let mut Weight = vec![0f32; N * N];
	for Y in 0..N {
		for X in 0..N {
			let (Dx, Dy) = (X as f32 * Rcp, Y as f32 * Rcp);
			let D = (Dx * Dx + Dy * Dy).sqrt();
			let Idx = D.floor();
			let Frac = D - Idx;
			let Idx = Idx as usize;
			let (A, B) = (Bands[Idx], Bands[Idx + 1]);
			Weight[Y * N + X] = 1.0 / ((B / A).powf(Frac) * A);
		}
	}
	Weight

}

const DCT16_BANDS: [[f32; 7]; 3] = [
	[8996.8725711814115328, -1.3000777393353804, -0.49424529824571225, -0.439093774457103443, -0.6350101832695744, -0.90177264050827612, -1.6162099239887414],
	[3191.48366296844234752, -0.67424582104194355, -0.80745813428471001, -0.44925837484843441, -0.35865440981033403, -0.31322389111877305, -0.37615025315725483],
	[1157.50408145487200256, -2.0531423165804414, -1.4, -0.50687130033378396, -0.42708730624733904, -1.4856834539296244, -4.9209142884401604],
];

fn natural_order(Side: usize) -> Vec<u16> {

	let N = 8 * Side;
	let mut Order = vec![0u16; N * N];
	let mut Cur = Side * Side;
	for I in 0..N {
		for J in 0..=I {
			let (mut X, mut Y) = (J, I - J);
			if I % 2 != 0 {
				std::mem::swap(&mut X, &mut Y);
			}
			if X < Side && Y < Side {
				Order[Y * Side + X] = (Y * N + X) as u16;
			} else {
				Order[Cur] = (Y * N + X) as u16;
				Cur += 1;
			}
		}
	}
	for Ir in 1..N {
		let I = N - Ir - 1;
		for J in 0..=I {
			let (mut X, mut Y) = (N - 1 - (I - J), N - 1 - J);
			if I % 2 != 0 {
				std::mem::swap(&mut X, &mut Y);
			}
			Order[Cur] = (Y * N + X) as u16;
			Cur += 1;
		}
	}
	Order

}

fn tables() -> &'static Tables {

	static T: OnceLock<Tables> = OnceLock::new();
	T.get_or_init(|| {
		let mut Dct = [[0f32; 8]; 8];
		for (k, Row) in Dct.iter_mut().enumerate() {
			let S = if k == 0 { 1.0 } else { std::f64::consts::SQRT_2 };
			for (N, V) in Row.iter_mut().enumerate() {
				*V = (S / 8.0 * ((2 * N + 1) as f64 * k as f64 * std::f64::consts::PI / 16.0).cos()) as f32;
			}
		}
		let mut Dct16 = [[0f32; 16]; 16];
		for (k, Row) in Dct16.iter_mut().enumerate() {
			let S = if k == 0 { 1.0 } else { std::f64::consts::SQRT_2 };
			for (N, V) in Row.iter_mut().enumerate() {
				*V = (S / 16.0 * ((2 * N + 1) as f64 * k as f64 * std::f64::consts::PI / 32.0).cos()) as f32;
			}
		}
		let Weight16 = std::array::from_fn(|C| {
			let W = band_weights(16, &DCT16_BANDS[C]);
			std::array::from_fn(|I| W[I])
		});
		Tables { dct: Dct, order8: natural_order(1), order16: natural_order(2), dct16: Dct16, weight16: Weight16 }
	})

}

#[inline(always)]
fn dct8x8(M: &[[f32; 8]; 8], Src: &[f32], Stride: usize, Out: &mut [f32; 64]) {

	let mut Sum = [[0f32; 8]; 4];
	let mut Dif = [[0f32; 8]; 4];
	for Y in 0..4 {
		let (A, B) = (&Src[Y * Stride..Y * Stride + 8], &Src[(7 - Y) * Stride..(7 - Y) * Stride + 8]);
		for X in 0..8 {
			Sum[Y][X] = A[X] + B[X];
			Dif[Y][X] = A[X] - B[X];
		}
	}
	let mut t = [[0f32; 8]; 8];
	for Ky in 0..8 {
		let V = if Ky % 2 == 0 { &Sum } else { &Dif };
		for X in 0..8 {
			t[Ky][X] = M[Ky][0] * V[0][X] + M[Ky][1] * V[1][X] + M[Ky][2] * V[2][X] + M[Ky][3] * V[3][X];
		}
	}
	for Ky in 0..8 {
		let R = &t[Ky];
		let S = [R[0] + R[7], R[1] + R[6], R[2] + R[5], R[3] + R[4]];
		let D = [R[0] - R[7], R[1] - R[6], R[2] - R[5], R[3] - R[4]];
		for Kx in 0..8 {
			let V = if Kx % 2 == 0 { &S } else { &D };
			Out[Kx * 8 + Ky] = M[Kx][0] * V[0] + M[Kx][1] * V[1] + M[Kx][2] * V[2] + M[Kx][3] * V[3];
		}
	}

}

#[derive(Clone, Debug)]
pub struct Quant {
	pub global_scale: u32,
	pub quant_lf: u32,
	pub lf_quant: [f32; 3],
	pub weight: [[f32; 64]; 3],
	pub cfl: [f32; 4],
	pub round_offset: f32,
	pub x_qm_scale: u32,
	pub b_qm_scale: u32,
}

pub struct Blocks {
	pub bw: usize,
	pub bh: usize,
	pub dc: [Vec<i32>; 3],
	pub ac: Vec<[[i16; 64]; 3]>,
	pub quant: Vec<u16>,
	pub kind: Vec<u8>,
	pub idx16: Vec<u32>,
	pub ac16: Vec<Box<[[i16; 256]; 3]>>,
}

impl Blocks {
	pub fn meta(&self, X0: usize, Y0: usize, X1: usize, Y1: usize) -> (Vec<i32>, Vec<i32>) {

		let (mut Types, mut Quants) = (Vec::new(), Vec::new());
		for Y in Y0..Y1 {
			for X in X0..X1 {
				let I = Y * self.bw + X;
				if self.kind[I] != 2 {
					Types.push(if self.kind[I] == 1 { 4 } else { 0 });
					Quants.push(self.quant[I] as i32 - 1);
				}
			}
		}
		(Types, Quants)

	}
}

#[inline(always)]
fn dequant_value(Q: i32, C: usize) -> f32 {

	let Qf = Q as f32;
	if Q.abs() < 2 { Qf * QUANT_BIAS[C] } else { Qf - 0.145f32 / Qf }

}

pub fn analyze(Planes: &[Vec<f32>; 3], Bw: usize, Bh: usize, Threads: usize) -> Vec<[[f32; 64]; 3]> {

	let t = tables();
	let Stride = Bw * 8;
	let Rows = crate::par::par_map(Bh, Threads, |By| {
		let mut Row = vec![[[0f32; 64]; 3]; Bw];
		for (Bx, Blk) in Row.iter_mut().enumerate() {
			for C in 0..3 {
				dct8x8(&t.dct, &Planes[C][By * 8 * Stride + Bx * 8..], Stride, &mut Blk[C]);
			}
		}
		Row
	});
	Rows.into_iter().flatten().collect()

}

fn ac_sums(B: &[[f32; 64]; 3]) -> [f32; 3] {

	let mut Acc = [[0f32; 8]; 3];
	for k in (8..64).step_by(8) {
		for L in 0..8 {
			let Y = B[1][k + L];
			Acc[0][L] += Y * Y;
			Acc[1][L] += Y * B[0][k + L];
			Acc[2][L] += Y * B[2][k + L];
		}
	}
	for L in 1..8 {
		let Y = B[1][L];
		Acc[0][L] += Y * Y;
		Acc[1][L] += Y * B[0][L];
		Acc[2][L] += Y * B[2][L];
	}
	[Acc[0].iter().sum(), Acc[1].iter().sum(), Acc[2].iter().sum()]

}

pub fn fit_cfl(Co: &[[[f32; 64]; 3]]) -> [f32; 4] {

	let (mut Yy, mut Yx, mut Yb) = (0f64, 0f64, 0f64);
	let (mut Dyy, mut Dyx, mut Dyb) = (0f64, 0f64, 0f64);
	for B in Co {
		let S = ac_sums(B);
		Yy += S[0] as f64;
		Yx += S[1] as f64;
		Yb += S[2] as f64;
		let Y = B[1][0] as f64;
		Dyy += Y * Y;
		Dyx += Y * B[0][0] as f64;
		Dyb += Y * B[2][0] as f64;
	}
	let F = |Num: f64, Den: f64| if Den > 1e-12 { (Num / Den).clamp(-3.9, 3.9) as f32 } else { 0.0 };
	[F(Yx, Yy), F(Yb, Yy), F(Dyx, Dyy), F(Dyb, Dyy)]

}

pub fn fit_cfl_tiles(Co: &[[[f32; 64]; 3]], Bw: usize, Bh: usize, Base: [f32; 2]) -> Vec<[i32; 2]> {

	let (Tw, Th) = (Bw.div_ceil(8), Bh.div_ceil(8));
	let mut Sums = vec![[0f64; 3]; Tw * Th];
	for By in 0..Bh {
		for Bx in 0..Bw {
			let S = &mut Sums[(By / 8) * Tw + Bx / 8];
			let P = ac_sums(&Co[By * Bw + Bx]);
			for I in 0..3 {
				S[I] += P[I] as f64;
			}
		}
	}
	Sums.iter()
		.map(|S| {
			if S[0] < 1e-9 {
				return [0, 0];
			}
			let F = |Num: f64, Base: f32| (((Num / S[0]) as f32 - Base) * 84.0).round().clamp(-128.0, 127.0) as i32;
			[F(S[1], Base[0]), F(S[2], Base[1])]
		})
		.collect()

}

fn dct16x16(M: &[[f32; 16]; 16], Src: &[f32], Stride: usize, Out: &mut [f32; 256]) {

	let mut Sum = [[0f32; 16]; 8];
	let mut Dif = [[0f32; 16]; 8];
	for Y in 0..8 {
		let (A, B) = (&Src[Y * Stride..Y * Stride + 16], &Src[(15 - Y) * Stride..(15 - Y) * Stride + 16]);
		for X in 0..16 {
			Sum[Y][X] = A[X] + B[X];
			Dif[Y][X] = A[X] - B[X];
		}
	}
	let mut t = [[0f32; 16]; 16];
	for Ky in 0..16 {
		let V = if Ky % 2 == 0 { &Sum } else { &Dif };
		let Mk = &M[Ky];
		for X in 0..16 {
			let mut S = 0.0;
			for Y in 0..8 {
				S += Mk[Y] * V[Y][X];
			}
			t[Ky][X] = S;
		}
	}
	for Ky in 0..16 {
		let R = &t[Ky];
		let mut S = [0f32; 8];
		let mut D = [0f32; 8];
		for N in 0..8 {
			S[N] = R[N] + R[15 - N];
			D[N] = R[N] - R[15 - N];
		}
		for Kx in 0..16 {
			let V = if Kx % 2 == 0 { &S } else { &D };
			let Mk = &M[Kx];
			let mut Acc = 0.0;
			for N in 0..8 {
				Acc += Mk[N] * V[N];
			}
			Out[Kx * 16 + Ky] = Acc;
		}
	}

}

fn lf_from_llf(C: &[f32; 256]) -> [[f32; 2]; 2] {

	const K: f32 = 1.0 / (2.0 * 0.554469);
	let A = |Ky: usize| [C[Ky] + C[16 + Ky] * K, C[Ky] - C[16 + Ky] * K];
	let (A0, A1) = (A(0), A(1));
	let mut L = [[0f32; 2]; 2];
	for X in 0..2 {
		L[0][X] = A0[X] + A1[X] * K;
		L[1][X] = A0[X] - A1[X] * K;
	}
	L

}

#[allow(clippy::too_many_arguments)]
pub fn quantize(
	Planes: &[Vec<f32>; 3],
	Co: &[[[f32; 64]; 3]],
	Bw: usize,
	Bh: usize,
	Quant: &[u16],
	TileCfl: &[[i32; 2]],
	Q: &Quant,
	Big: Option<&BigParams>,
	Threads: usize,
) -> Blocks {

	let t = tables();
	let Tw = Bw.div_ceil(8);
	let Dm = [
		(1.0f32 / 1.25).powf(Q.x_qm_scale as f32 - 2.0),
		1.0,
		(1.0f32 / 1.25).powf(Q.b_qm_scale as f32 - 2.0),
	];
	let Unit = Q.global_scale as f32 / 65536.0;
	let mut InvStep1 = [[0f32; 64]; 3];
	let mut Step1 = [[0f32; 64]; 3];
	let mut InvStep16 = [[0f32; 256]; 3];
	let mut Step16 = [[0f32; 256]; 3];
	for C in 0..3 {
		for k in 0..64 {
			Step1[C][k] = Q.weight[C][k] * Dm[C] / Unit;
			InvStep1[C][k] = 1.0 / Step1[C][k];
		}
		for k in 0..256 {
			Step16[C][k] = t.weight16[C][k] * Dm[C] / Unit;
			InvStep16[C][k] = 1.0 / Step16[C][k];
		}
	}
	let InvQuantLf = 65536.0 / (Q.global_scale as f32 * Q.quant_lf as f32);
	let LfFac = [Q.lf_quant[0] * InvQuantLf, Q.lf_quant[1] * InvQuantLf, Q.lf_quant[2] * InvQuantLf];

	let Round = |V: f32| -> i32 {
		let A = V.abs();
		let R = (A + (1.0 - Q.round_offset)) as i32;
		if V < 0.0 { -R } else { R }
	};
	let YLut: Vec<f32> = (0..256).map(|A| dequant_value(A, 1)).collect();
	let LfQuantOf = |V: [f32; 3]| -> [i32; 3] {
		let Qy = (V[1] / LfFac[1]).round() as i32;
		let YRec = Qy as f32 * LfFac[1];
		let Qx = ((V[0] - YRec * Q.cfl[2]) / LfFac[0]).round() as i32;
		let Qb = ((V[2] - YRec * Q.cfl[3]) / LfFac[2]).round() as i32;
		[Qy, Qx, Qb]
	};
	let Price = |V: i16| if V == 0 { 0.0 } else { 6.0 + 2.0 * (V.unsigned_abs() as f32).log2().floor() };

	let Pairs = crate::par::par_map(Bh.div_ceil(2), Threads, |Pr| {
		let Rows = if (2 * Pr + 1) < Bh { 2 } else { 1 };
		let mut Dcs = vec![[0i32; 3]; Bw * Rows];
		let mut Acs = vec![[[0i16; 64]; 3]; Bw * Rows];
		let mut Kinds = vec![0u8; Bw * Rows];
		let mut Bigs: Vec<(usize, Box<[[i16; 256]; 3]>)> = Vec::new();
		let (mut CurRq, mut ScaledInv, mut ScaledStep) = (0f32, [[0f32; 64]; 3], [[0f32; 64]; 3]);
		for R in 0..Rows {
			let By = 2 * Pr + R;
			for Bx in 0..Bw {
				let Bi = By * Bw + Bx;
				let O = R * Bw + Bx;
				let Co = &Co[Bi];
				let Rq = Quant[Bi] as f32;
				if Rq != CurRq {
					CurRq = Rq;
					for C in 0..3 {
						for k in 0..64 {
							ScaledInv[C][k] = InvStep1[C][k] * Rq;
							ScaledStep[C][k] = Step1[C][k] / Rq;
						}
					}
				}
				Dcs[O] = LfQuantOf([Co[0][0], Co[1][0], Co[2][0]]);
				let mut YRecAc = [0f32; 64];
				for k in 1..64 {
					let Qq = Round(Co[1][k] * ScaledInv[1][k]);
					Acs[O][1][k] = Qq.clamp(-32000, 32000) as i16;
					let A = Qq.unsigned_abs() as usize;
					let Dq = if A < 256 { YLut[A] } else { dequant_value(A as i32, 1) };
					YRecAc[k] = if Qq < 0 { -Dq } else { Dq } * ScaledStep[1][k];
				}
				let Tile = TileCfl[(By / 8) * Tw + Bx / 8];
				let (Cx, Cb) = (Q.cfl[0] + Tile[0] as f32 / 84.0, Q.cfl[1] + Tile[1] as f32 / 84.0);
				for k in 1..64 {
					let Rx = Co[0][k] - YRecAc[k] * Cx;
					let Qq = Round(Rx * ScaledInv[0][k]);
					Acs[O][0][k] = Qq.clamp(-32000, 32000) as i16;
					let Rb = Co[2][k] - YRecAc[k] * Cb;
					let Qq = Round(Rb * ScaledInv[2][k]);
					Acs[O][2][k] = Qq.clamp(-32000, 32000) as i16;
				}
			}
		}
		if let (Some(Bp), 2) = (Big, Rows) {
			let By = 2 * Pr;
			for Bx in (0..Bw.saturating_sub(1)).step_by(2) {
				let (O0, O1) = (Bx, Bw + Bx);
				let Blocks = [O0, O0 + 1, O1, O1 + 1];
				let (mut Nz, mut Cost8) = (0usize, 0f32);
				for &O in &Blocks {
					for C in 0..3 {
						for k in 1..64 {
							let V = Acs[O][C][k];
							if V != 0 {
								Nz += 1;
								Cost8 += Price(V);
							}
						}
					}
				}
				if Nz > Bp.max_nonzero {
					continue;
				}
				Cost8 += 12.0 * 3.0;
				let Rq16 = Quant[By * Bw + Bx] as f32;
				if (0..4).any(|I| Quant[By * Bw + Bx + (I & 1) + (I >> 1) * Bw] as f32 != Rq16) {
					continue;
				}
				let mut C16 = [[0f32; 256]; 3];
				for C in 0..3 {
					dct16x16(&t.dct16, &Planes[C][By * 8 * Bw * 8 + Bx * 8..], Bw * 8, &mut C16[C]);
				}
				let Lf: [[[f32; 2]; 2]; 3] = std::array::from_fn(|C| lf_from_llf(&C16[C]));
				let mut A16 = Box::new([[0i16; 256]; 3]);
				let mut YRec = [0f32; 256];
				let Order = &t.order16;
				for &k in &Order[4..] {
					let k = k as usize;
					let Qq = Round(C16[1][k] * InvStep16[1][k] * Rq16);
					A16[1][k] = Qq.clamp(-32000, 32000) as i16;
					let A = Qq.unsigned_abs() as usize;
					let Dq = if A < 256 { YLut[A] } else { dequant_value(A as i32, 1) };
					YRec[k] = if Qq < 0 { -Dq } else { Dq } * Step16[1][k] / Rq16;
				}
				let Tile = TileCfl[(By / 8) * Tw + Bx / 8];
				let (Cx, Cb) = (Q.cfl[0] + Tile[0] as f32 / 84.0, Q.cfl[1] + Tile[1] as f32 / 84.0);
				let (mut Nz16, mut Cost16) = (0usize, 0f32);
				for &k in &Order[4..] {
					let k = k as usize;
					let Qx = Round((C16[0][k] - YRec[k] * Cx) * InvStep16[0][k] * Rq16);
					A16[0][k] = Qx.clamp(-32000, 32000) as i16;
					let Qb = Round((C16[2][k] - YRec[k] * Cb) * InvStep16[2][k] * Rq16);
					A16[2][k] = Qb.clamp(-32000, 32000) as i16;
					for C in 0..3 {
						if A16[C][k] != 0 {
							Nz16 += 1;
							Cost16 += Price(A16[C][k]);
						}
					}
				}
				let _ = Nz16;
				Cost16 += 3.0 * 3.0;
				if Cost16 * Bp.bias >= Cost8 {
					continue;
				}
				for (I, &O) in Blocks.iter().enumerate() {
					let (Yy, Xx) = (I >> 1, I & 1);
					Dcs[O] = LfQuantOf([Lf[0][Yy][Xx], Lf[1][Yy][Xx], Lf[2][Yy][Xx]]);
					Kinds[O] = 2;
					Acs[O] = [[0; 64]; 3];
				}
				Kinds[O0] = 1;
				Bigs.push((Bx, A16));
			}
		}
		(Dcs, Acs, Kinds, Bigs)
	});
	let mut Dc = [Vec::with_capacity(Bw * Bh), Vec::with_capacity(Bw * Bh), Vec::with_capacity(Bw * Bh)];
	let mut Ac = Vec::with_capacity(Bw * Bh);
	let mut Kind = Vec::with_capacity(Bw * Bh);
	let mut Idx16 = vec![u32::MAX; Bw * Bh];
	let mut Ac16 = Vec::new();
	for (Pr, (D, A, k, Bigs)) in Pairs.into_iter().enumerate() {
		for V in D {
			for C in 0..3 {
				Dc[C].push(V[C]);
			}
		}
		Ac.extend(A);
		Kind.extend(k);
		for (Bx, Blk) in Bigs {
			Idx16[2 * Pr * Bw + Bx] = Ac16.len() as u32;
			Ac16.push(Blk);
		}
	}
	Blocks { bw: Bw, bh: Bh, dc: Dc, ac: Ac, quant: Quant.to_vec(), kind: Kind, idx16: Idx16, ac16: Ac16 }

}

#[derive(Clone, Copy, Debug)]
pub struct BigParams {
	pub max_nonzero: usize,
	pub bias: f32,
}

pub fn dc_channels(B: &Blocks, X0: usize, Y0: usize, X1: usize, Y1: usize) -> Vec<Chan> {
	B.dc
		.iter()
		.map(|D| {
			let mut Data = Vec::with_capacity((X1 - X0) * (Y1 - Y0));
			for Y in Y0..Y1 {
				Data.extend_from_slice(&D[Y * B.bw + X0..Y * B.bw + X1]);
			}
			Chan { w: X1 - X0, h: Y1 - Y0, data: Data }
		})
		.collect()
}

fn nonzero_bucket(N: usize) -> usize {
	if N < 8 {
		N
	} else if N < 64 {
		4 + N / 2
	} else {
		36
	}
}

pub fn group_tokens(B: &Blocks, Gx: usize, Gy: usize, Out: &mut Vec<Token>) {

	let t = tables();
	let X0 = Gx * GROUP_BLOCKS;
	let Y0 = Gy * GROUP_BLOCKS;
	let X1 = (X0 + GROUP_BLOCKS).min(B.bw);
	let Y1 = (Y0 + GROUP_BLOCKS).min(B.bh);
	let mut NzRow = [[0u8; GROUP_BLOCKS]; 3];
	for By in Y0..Y1 {
		for Bx in X0..X1 {
			let Bi = By * B.bw + Bx;
			let Kind = B.kind[Bi];
			if Kind == 2 {
				continue;
			}
			let (Lx, Ly) = (Bx - X0, By - Y0);
			for C in [1usize, 0, 2] {
				let Predicted = if Lx == 0 {
					if Ly == 0 { 32 } else { NzRow[C][0] as usize }
				} else if Ly == 0 {
					NzRow[C][Lx - 1] as usize
				} else {
					(NzRow[C][Lx] as usize + NzRow[C][Lx - 1] as usize).div_ceil(2)
				};
				let BlockCtx = (if C == 1 { 0 } else { 1 }) + 2 * (Kind as usize);
				let (Co, Order, First, LogBlocks): (&[i16], &[u16], usize, usize) = if Kind == 1 {
					(&B.ac16[B.idx16[Bi] as usize][C], &t.order16, 4, 2)
				} else {
					(&B.ac[Bi][C], &t.order8, 1, 0)
				};
				let N = Order.len();
				let Nz = Order[First..].iter().filter(|&&k| Co[k as usize] != 0).count();
				Out.push(Token { ctx: (nonzero_bucket(Predicted) * NUM_BLOCK_CONTEXTS + BlockCtx) as u32, val: Nz as u32 });
				let Covered = 1 << (LogBlocks / 2);
				let Stored = Nz.div_ceil(1 << LogBlocks) as u8;
				for E in &mut NzRow[C][Lx..Lx + Covered] {
					*E = Stored;
				}
				if Nz == 0 {
					continue;
				}
				let HistOff = NUM_BLOCK_CONTEXTS * 37usize + 458usize * BlockCtx;
				let mut Prev = if Nz > N / 16 { 0 } else { 1 };
				let mut Left = Nz;
				for k in First..N {
					let V = Co[Order[k] as usize] as i32;
					let Ctx = HistOff + COEFF_NUM_NONZERO_CONTEXT[((Left - 1) >> LogBlocks) + 1] + COEFF_FREQ_CONTEXT[k >> LogBlocks] + Prev;
					Out.push(Token { ctx: Ctx as u32, val: pack_signed(V) });
					if V == 0 {
						Prev = 0;
					} else {
						Left -= 1;
						if Left == 0 {
							break;
						}
						Prev = 1;
					}
				}
			}
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn natural_order_matches_the_decoders() {

		let t = tables();
		let Head = [0u16, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7];
		assert_eq!(&t.order8[..Head.len()], &Head);
		let Tail = [58u16, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63];
		assert_eq!(&t.order8[48..], &Tail);

	}
}
