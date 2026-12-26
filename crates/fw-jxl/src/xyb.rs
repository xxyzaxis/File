use std::sync::OnceLock;

const INVERSE: [f64; 9] = [
	11.031566901960783,
	-9.866943921568629,
	-0.16462299647058826,
	-3.254147380392157,
	4.418770392156863,
	-0.16462299647058826,
	-3.6588512862745097,
	2.7129230470588235,
	1.9459282392156863,
];

struct Tables {
	lin: [f32; 256],
	mat: [f32; 9],
	bias_cbrt: f32,
}

fn tables() -> &'static Tables {

	static T: OnceLock<Tables> = OnceLock::new();
	T.get_or_init(|| {
		let mut Lin = [0f32; 256];
		for (I, V) in Lin.iter_mut().enumerate() {
			let C = I as f64 / 255.0;
			*V = (if C <= 0.04045 { C / 12.92 } else { ((C + 0.055) / 1.055).powf(2.4) }) as f32;
		}
		let M = &INVERSE;
		let Det = M[0] * (M[4] * M[8] - M[5] * M[7]) - M[1] * (M[3] * M[8] - M[5] * M[6]) + M[2] * (M[3] * M[7] - M[4] * M[6]);
		let Inv = [
			(M[4] * M[8] - M[5] * M[7]) / Det,
			(M[2] * M[7] - M[1] * M[8]) / Det,
			(M[1] * M[5] - M[2] * M[4]) / Det,
			(M[5] * M[6] - M[3] * M[8]) / Det,
			(M[0] * M[8] - M[2] * M[6]) / Det,
			(M[2] * M[3] - M[0] * M[5]) / Det,
			(M[3] * M[7] - M[4] * M[6]) / Det,
			(M[1] * M[6] - M[0] * M[7]) / Det,
			(M[0] * M[4] - M[1] * M[3]) / Det,
		];
		Tables { lin: Lin, mat: Inv.map(|V| V as f32), bias_cbrt: 0.0037930732552754493f32.cbrt() }
	})

}

fn cbrt_newton(X: f32) -> f32 {

	let Bits = X.to_bits();
	let mut Y = f32::from_bits(Bits / 3 + 0x2a51_4c00);
	Y = (2.0 * Y + X / (Y * Y)) * (1.0 / 3.0);
	Y = (2.0 * Y + X / (Y * Y)) * (1.0 / 3.0);
	Y = (2.0 * Y + X / (Y * Y)) * (1.0 / 3.0);
	Y

}

const CBRT_STEPS: usize = 12 * 256;

fn cbrt_table() -> &'static [f32] {

	static T: OnceLock<Vec<f32>> = OnceLock::new();
	T.get_or_init(|| (0..=CBRT_STEPS + 1).map(|I| cbrt_newton(f32::from_bits(0x3b00_0000u32 + ((I as u32) << 15)))).collect())

}

#[inline(always)]
fn cbrt_fast(t: &[f32], X: f32) -> f32 {

	let D = X.to_bits().wrapping_sub(0x3b00_0000u32);
	let I = ((D >> 15) as usize).min(CBRT_STEPS - 1);
	let Frac = (D & 0x7fff) as f32 * (1.0 / 32768.0);
	let A = t[I];
	A + (t[I + 1] - A) * Frac

}
fn convert_rows(Rgba: &[u8], W: usize, Pw: usize, Y0: usize, Y1: usize) -> [Vec<f32>; 3] {

	let t = tables();
	let N = (Y1 - Y0) * Pw;
	let mut Planes = [vec![0f32; N], vec![0f32; N], vec![0f32; N]];
	let [M0, M1, M2, M3, M4, M5, M6, M7, M8] = t.mat;
	let Off = t.bias_cbrt.abs();
	let Ct = cbrt_table();
	for Y in Y0..Y1 {
		let Src = &Rgba[Y * W * 4..(Y + 1) * W * 4];
		let Base = (Y - Y0) * Pw;
		let [Px, Py, Pb] = &mut Planes;
		let (Px, Py, Pb) = (&mut Px[Base..Base + Pw], &mut Py[Base..Base + Pw], &mut Pb[Base..Base + Pw]);
		for X in 0..W {
			let R = t.lin[Src[X * 4] as usize];
			let G = t.lin[Src[X * 4 + 1] as usize];
			let B = t.lin[Src[X * 4 + 2] as usize];
			let Lc = cbrt_fast(Ct, M0 * R + M1 * G + M2 * B + 0.0037930732552754493f32) - Off;
			let Mc = cbrt_fast(Ct, M3 * R + M4 * G + M5 * B + 0.0037930732552754493f32) - Off;
			let Sc = cbrt_fast(Ct, M6 * R + M7 * G + M8 * B + 0.0037930732552754493f32) - Off;
			Px[X] = (Lc - Mc) * 0.5;
			Py[X] = (Lc + Mc) * 0.5;
			Pb[X] = Sc;
		}
		for X in W..Pw {
			Px[X] = Px[W - 1];
			Py[X] = Py[W - 1];
			Pb[X] = Pb[W - 1];
		}
	}
	Planes

}

pub fn to_xyb(Rgba: &[u8], W: usize, H: usize, Pw: usize, Ph: usize, Threads: usize) -> [Vec<f32>; 3] {

	let Bands = crate::par::par_map(H.div_ceil(32usize), Threads, |I| convert_rows(Rgba, W, Pw, I * 32usize, ((I + 1) * 32usize).min(H)));
	let mut Planes = [Vec::with_capacity(Pw * Ph), Vec::with_capacity(Pw * Ph), Vec::with_capacity(Pw * Ph)];
	for B in Bands {
		for (P, Part) in Planes.iter_mut().zip(B) {
			P.extend_from_slice(&Part);
		}
	}
	for P in Planes.iter_mut() {
		P.resize(Pw * Ph, 0.0);
		for Y in H..Ph {
			P.copy_within((H - 1) * Pw..H * Pw, Y * Pw);
		}
	}
	Planes

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_cube_root_is_close_enough() {
		for I in 0..2000 {
			let X = 0.0035 + I as f32 * 0.0006;
			let (A, B) = (cbrt_fast(cbrt_table(), X), X.cbrt());
			assert!((A - B).abs() < 2e-6, "{X}: {A} against {B}");
		}
	}

	#[test]
	fn grey_has_no_colour_in_it() {

		let Px = [128u8, 128, 128, 255];
		let P = to_xyb(&Px, 1, 1, 8, 8, 1);
		assert!(P[0][0].abs() < 1e-4, "X {}", P[0][0]);
		assert!((P[1][0] - P[2][0]).abs() < 1e-3, "Y {} B {}", P[1][0], P[2][0]);
		assert_eq!(P[1][63], P[1][0]);

	}
}
