use filmcraft_color::{Matrix, Range};
use rayon::prelude::*;

use crate::source::{Frame, Planes};

struct Coeffs {
	y_off: f32,
	y_scale: f32,
	c_off: f32,
	c_scale: f32,
	rv: f32,
	gu: f32,
	gv: f32,
	bu: f32,
}

fn coeffs(frame: &Frame, Bits: u32) -> Coeffs {

	let (Kr, Kb) = match frame.color.matrix {
		Matrix::Bt601 => Matrix::Bt601.kr_kb(),
		Matrix::Bt709 => Matrix::Bt709.kr_kb(),
		Matrix::Bt2020Ncl => Matrix::Bt2020Ncl.kr_kb(),
	};
	let Kg = 1.0 - Kr - Kb;
	let Max = ((1u32 << Bits.clamp(8, 16)) - 1) as f32;
	let Unit = (1u32 << Bits.clamp(8, 16).saturating_sub(8)) as f32 / Max;
	let (YOff, YScale, COff, CScale) = match frame.color.range {
		Range::Limited => (16.0 * Unit, 1.0 / (219.0 * Unit), 128.0 * Unit, 1.0 / (224.0 * Unit)),
		Range::Full => (0.0, 1.0, 128.0 * Unit, 1.0),
	};
	Coeffs { y_off: YOff, y_scale: YScale, c_off: COff, c_scale: CScale, rv: 2.0 * (1.0 - Kr), gu: -2.0 * Kb * (1.0 - Kb) / Kg, gv: -2.0 * Kr * (1.0 - Kr) / Kg, bu: 2.0 * (1.0 - Kb) }

}

#[inline]
fn u8c(V: f32) -> u8 {
	(V * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

trait Plane: Sync {
	fn len(&self) -> usize;
	fn at(&self, I: usize) -> f32;
}

struct P8<'a>(&'a [u8]);
struct P16<'a>(&'a [u16], f32);

impl Plane for P8<'_> {
	fn len(&self) -> usize {
		self.0.len()
	}
	#[inline(always)]
	fn at(&self, I: usize) -> f32 {
		unsafe { *self.0.get_unchecked(I) as f32 * (1.0 / 255.0) }
	}
}

impl Plane for P16<'_> {
	fn len(&self) -> usize {
		self.0.len()
	}
	#[inline(always)]
	fn at(&self, I: usize) -> f32 {
		unsafe { *self.0.get_unchecked(I) as f32 * self.1 }
	}
}

#[allow(clippy::too_many_arguments)]
fn yuv<P: Plane>(frame: &Frame, Y: &P, U: &P, V: &P, Shifts: (u32, u32), C: &Coeffs, W: u32, H: u32) -> Vec<u8> {

	let (Fw, Fh) = (frame.width as usize, frame.height as usize);
	let (Sx, Sy) = Shifts;
	let (Cw, Ch) = ((Fw + (1 << Sx) - 1) >> Sx, (Fh + (1 << Sy) - 1) >> Sy);
	let mut Out = vec![0u8; (W * H * 4) as usize];
	if Fw == 0 || Fh == 0 || Y.len() < Fw * Fh || U.len() < Cw * Ch || V.len() < Cw * Ch {
		return Out;
	}
	let (Kx, Ky) = (Fw as f32 / W as f32, Fh as f32 / H as f32);
	let Cols: Vec<(usize, usize, f32, usize)> = (0..W as usize)
		.map(|Ox| {
			let Fx = ((Ox as f32 + 0.5) * Kx - 0.5).clamp(0.0, (Fw - 1) as f32);
			let X0 = Fx as usize;
			let Cx = ((((Ox as f32 + 0.5) * Kx) as usize).min(Fw - 1)) >> Sx;
			(X0, (X0 + 1).min(Fw - 1), Fx - X0 as f32, Cx.min(Cw - 1))
		})
		.collect();
	Out.par_chunks_mut((W * 4) as usize).enumerate().for_each(|(Oy, Row)| {
		let Fy = ((Oy as f32 + 0.5) * Ky - 0.5).clamp(0.0, (Fh - 1) as f32);
		let Y0 = Fy as usize;
		let (R0, R1) = (Y0 * Fw, (Y0 + 1).min(Fh - 1) * Fw);
		let Ty = Fy - Y0 as f32;
		let Crow = (((((Oy as f32 + 0.5) * Ky) as usize).min(Fh - 1)) >> Sy).min(Ch - 1) * Cw;
		for (Px, &(X0, X1, Tx, Cx)) in Row.chunks_exact_mut(4).zip(Cols.iter()) {
			let Top = Y.at(R0 + X0) + (Y.at(R0 + X1) - Y.at(R0 + X0)) * Tx;
			let Bot = Y.at(R1 + X0) + (Y.at(R1 + X1) - Y.at(R1 + X0)) * Tx;
			let Luma = (Top + (Bot - Top) * Ty - C.y_off) * C.y_scale;
			let Cb = (U.at(Crow + Cx) - C.c_off) * C.c_scale;
			let Cr = (V.at(Crow + Cx) - C.c_off) * C.c_scale;
			Px[0] = u8c(Luma + C.bu * Cb);
			Px[1] = u8c(Luma + C.gu * Cb + C.gv * Cr);
			Px[2] = u8c(Luma + C.rv * Cr);
			Px[3] = 255;
		}
	});
	Out

}

pub fn to_bgra(frame: &Frame, W: u32, H: u32) -> Vec<u8> {

	let (W, H) = (W.max(1), H.max(1));
	let (Iw, Ih) = (frame.width.max(W), frame.height.max(H));
	if (Iw, Ih) != (W, H) {
		if let Some(Small) = shrink(&convert(frame, Iw, Ih), (Iw, Ih), (W, H)) {
			return Small;
		}
	}
	convert(frame, W, H)

}

fn shrink(Bgra: &[u8], From: (u32, u32), To: (u32, u32)) -> Option<Vec<u8>> {

	use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer, images};
	let Src = images::ImageRef::new(From.0, From.1, Bgra, PixelType::U8x4).ok()?;
	let mut Dst = images::Image::new(To.0, To.1, PixelType::U8x4);
	let Options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom)).use_alpha(false);
	Resizer::new().resize(&Src, &mut Dst, &Options).ok()?;
	Some(Dst.into_vec())

}

fn convert(frame: &Frame, W: u32, H: u32) -> Vec<u8> {
	match &frame.planes {
		Planes::Yuv8 { planes: Planes, chroma: Chroma, .. } => {
			let C = coeffs(frame, 8);
			yuv(frame, &P8(&Planes[0]), &P8(&Planes[1]), &P8(&Planes[2]), Chroma.shifts(), &C, W, H)
		}
		Planes::Yuv16 { planes: Planes, chroma: Chroma, bits: Bits, .. } => {
			let C = coeffs(frame, *Bits);
			let K = 1.0 / ((1u32 << (*Bits).clamp(8, 16)) - 1) as f32;
			yuv(frame, &P16(&Planes[0], K), &P16(&Planes[1], K), &P16(&Planes[2], K), Chroma.shifts(), &C, W, H)
		}
		Planes::Rgba8(D) => rgba(frame, W, H, |I| [D[I] as f32 / 255.0, D[I + 1] as f32 / 255.0, D[I + 2] as f32 / 255.0]),
		Planes::RgbaF32(D) => rgba(frame, W, H, |I| {
			let A = D[I + 3].max(1e-5);
			[(D[I] / A).max(0.0).powf(1.0 / 2.2), (D[I + 1] / A).max(0.0).powf(1.0 / 2.2), (D[I + 2] / A).max(0.0).powf(1.0 / 2.2)]
		}),
	}
}

fn rgba(frame: &Frame, W: u32, H: u32, At: impl Fn(usize) -> [f32; 3] + Sync) -> Vec<u8> {

	let (Fw, Fh) = (frame.width as usize, frame.height as usize);
	let mut Out = vec![0u8; (W * H * 4) as usize];
	Out.par_chunks_mut((W * 4) as usize).enumerate().for_each(|(Oy, Row)| {
		let Sy = (((Oy as f32 + 0.5) * Fh as f32 / H as f32) as usize).min(Fh - 1);
		for Ox in 0..W as usize {
			let Sx = (((Ox as f32 + 0.5) * Fw as f32 / W as f32) as usize).min(Fw - 1);
			let [R, G, B] = At((Sy * Fw + Sx) * 4);
			let O = Ox * 4;
			Row[O] = u8c(B);
			Row[O + 1] = u8c(G);
			Row[O + 2] = u8c(R);
			Row[O + 3] = 255;
		}
	});
	Out

}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use super::*;

	fn stripes(W: u32, H: u32) -> Frame {

		let mut F = Frame::yuv420_solid(W, H, 16, 128, 128);
		if let Planes::Yuv8 { planes: Planes, .. } = &mut F.planes {
			Planes[0] = Arc::new((0..W * H).map(|I| if I % W % 2 == 0 { 16 } else { 235 }).collect());
		}
		F

	}

	#[test]
	fn shrinking_averages_thin_lines_to_grey() {

		let Out = to_bgra(&stripes(400, 200), 150, 75);
		let Row = &Out[(37 * 150 * 4)..(38 * 150 * 4)];
		let (Lo, Hi) = Row.chunks_exact(4).skip(2).take(146).fold((255u8, 0u8), |(Lo, Hi), P| (Lo.min(P[1]), Hi.max(P[1])));
		assert!(Hi - Lo < 24, "uneven grey: {Lo}..{Hi}");
		assert!((100..156).contains(&Lo), "not mid grey: {Lo}");

	}

	#[test]
	fn same_size_and_larger_keep_every_column() {

		let Out = to_bgra(&stripes(64, 8), 64, 8);
		assert!(Out[1] < 10 && Out[5] > 245, "{} {}", Out[1], Out[5]);
		assert_eq!(to_bgra(&stripes(64, 8), 128, 16).len(), 128 * 16 * 4);

	}
}
