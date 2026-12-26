use fw_core::desktop::geom::{Rect, Size};
use fw_win::thumbs::Bgra;

pub const TEXT_ALPHA: f32 = 1.0;

pub(super) const SELECTION_ALPHA: f32 = 0.34;

pub const GLOW_ALPHA: f32 = 0.42;

pub fn glow_drop(Font: f32) -> f32 {
	Font * 0.08f32
}

pub fn glow(Font: f32) -> (f32, f32, f32) {
	(Font * 0.6f32, Font * 0.08f32, Font * 0.2f32)
}

pub fn drop_offset(Enabled: bool, WindowScale: f32) -> Option<f32> {
	Enabled.then(|| 1.0 / WindowScale)
}

fn linear(C: f32) -> f32 {
	if C <= 0.04045 { C / 12.92 } else { ((C + 0.055) / 1.055).powf(2.4) }
}

pub fn luminance(Rgb: (f32, f32, f32)) -> f32 {
	relative(linear(Rgb.0), linear(Rgb.1), linear(Rgb.2))
}

fn relative(R: f32, G: f32, B: f32) -> f32 {
	0.2126 * R + 0.7152 * G + 0.0722 * B
}

fn bgra_light([B, G, R, _]: [u8; 4]) -> f64 {

	static LINEAR: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| std::array::from_fn(|I| linear(I as f32 / 255.0)));
	let Table = &*LINEAR;
	relative(Table[R as usize], Table[G as usize], Table[B as usize]) as f64

}

pub(super) struct LightGrid {
	size: Size,
	blocks: Vec<(f64, f64)>,
}

impl LightGrid {
	pub(super) fn new(Bitmap: &Bgra) -> Self {

		let size = Size::new(Bitmap.width, Bitmap.height);
		let Stride = size.w.div_ceil(8u32) as usize;
		let mut Blocks = vec![(0.0, 0.0); Stride * size.h.div_ceil(8u32) as usize];
		for (Y, Row) in Bitmap.data.as_chunks::<4>().0.chunks(size.w.max(1) as usize).enumerate() {
			let Start = Y / 8u32 as usize * Stride;
			for (X, Pixels) in Row.chunks(8u32 as usize).enumerate() {
				let (Sum, Squares) = &mut Blocks[Start + X];
				for &Pixel in Pixels {
					let L = bgra_light(Pixel);
					*Sum += L;
					*Squares += L * L;
				}
			}
		}
		Self { size, blocks: Blocks }

	}

	fn sample(&self, rect: Rect) -> Option<(f32, f32)> {

		let Bounds = Rect::from_size(0, 0, self.size.w, self.size.h);
		let R = rect.intersect(&Bounds);
		if R.is_empty() {
			return None;
		}
		let Stride = self.size.w.div_ceil(8u32);
		let (mut Sum, mut Squares) = (0.0, 0.0);
		for Y in R.top as u32 / 8u32..(R.bottom as u32).div_ceil(8u32) {
			for X in R.left as u32 / 8u32..(R.right as u32).div_ceil(8u32) {
				let Block = Rect::from_size((X * 8u32) as i32, (Y * 8u32) as i32, 8u32, 8u32).intersect(&Bounds);
				let Weight = Block.intersect(&R).area() as f64 / Block.area() as f64;
				let (S, Q) = self.blocks[(Y * Stride + X) as usize];
				Sum += S * Weight;
				Squares += Q * Weight;
			}
		}
		let Mean = Sum / R.area() as f64;
		let Variance = Squares / R.area() as f64 - Mean * Mean;
		Some((Mean as f32, Variance.max(0.0).sqrt() as f32))

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Area {
	pub canvas: Size,
	pub text: Rect,
	pub font: u32,
}

impl Area {
	fn on_picture(self, size: Size) -> Rect {

		let (Blur, Spread, Pad) = glow(self.font as f32);
		let drop = glow_drop(self.font as f32);
		let Reach = Blur + Spread;
		let Sx = size.w as f32 / self.canvas.w.max(1) as f32;
		let Sy = size.h as f32 / self.canvas.h.max(1) as f32;
		Rect::new(
			((self.text.left as f32 - Pad - Reach) * Sx).floor() as i32,
			((self.text.top as f32 + drop - Reach) * Sy).floor() as i32,
			((self.text.right as f32 + Pad + Reach) * Sx).ceil() as i32,
			((self.text.bottom as f32 + drop + Reach) * Sy).ceil() as i32,
		)

	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Strength {
	pub glow: f32,
	pub copy: f32,
}

impl Strength {
	fn choose(Mean: f32, Spread: f32) -> Self {

		let Needed = 1.0 - 0.183f32 / Mean.max(0.183f32);
		Self::quantised(Needed + Spread)

	}

	fn quantised(Alpha: f32) -> Self {

		let Glow = (Alpha * 20.0).ceil().clamp(0.0, 0.6f32 * 20.0) / 20.0;
		Self { glow: Glow, copy: 0.26f32 * (0.5 + 0.5 * Glow / 0.6f32) }

	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shadow {
	pub normal: Strength,
	pub selected: Strength,
}

impl Shadow {
	const FALLBACK: Strength = Strength { glow: GLOW_ALPHA, copy: 0.26f32 };
	pub const FIXED: Self = Self { normal: Self::FALLBACK, selected: Self::FALLBACK };

	pub fn for_area(Grid: &LightGrid, Area: Area) -> Self {

		let Some((Mean, Spread)) = Grid.sample(Area.on_picture(Grid.size)) else { return Self::FIXED };
		Self::choose(Mean, Spread)

	}

	fn choose(Mean: f32, Spread: f32) -> Self {

		let Normal = Strength::choose(Mean, Spread);
		let Encoded = |L: f32| if L <= 0.0031308 { 12.92 * L } else { 1.055 * L.powf(1.0 / 2.4) - 0.055 };
		let Fill = Encoded(Mean) * (1.0 - SELECTION_ALPHA) + SELECTION_ALPHA;
		let Selected = Strength::quantised(Normal.glow.max(1.0 - Encoded(0.183f32) / Fill));
		Self { normal: Normal, selected: Selected }

	}
}

pub fn contrast(A: f32, B: f32) -> f32 {

	let (Hi, Lo) = if A > B { (A, B) } else { (B, A) };
	(Hi + 0.05) / (Lo + 0.05)

}

pub fn contrast_encoded_blend(Bg: (f32, f32, f32)) -> f32 {
	contrast_under_glow(Bg, Strength::choose(luminance(Bg), 0.0).glow)
}

fn contrast_under_glow(Bg: (f32, f32, f32), Glow: f32) -> f32 {

	let Keep = 1.0 - Glow;
	contrast(luminance((TEXT_ALPHA, TEXT_ALPHA, TEXT_ALPHA)), luminance((Bg.0 * Keep, Bg.1 * Keep, Bg.2 * Keep)))

}

pub fn selected_over(Bg: (f32, f32, f32), Accent: (f32, f32, f32), Alpha: f32) -> (f32, f32, f32) {

	let Mix = |B: f32, A: f32| B * (1.0 - Alpha) + A * Alpha;
	(Mix(Bg.0, Accent.0), Mix(Bg.1, Accent.1), Mix(Bg.2, Accent.2))

}

#[cfg(test)]
mod tests {
	use super::*;

	const WHITE: (f32, f32, f32) = (1.0, 1.0, 1.0);
	const MID: (f32, f32, f32) = (0.5, 0.5, 0.5);
	const BLACK: (f32, f32, f32) = (0.0, 0.0, 0.0);

	#[test]
	fn the_wallpaper_is_bgra_and_light_is_linear() {
		for (Pixel, Expected) in [
			([0, 0, 0, 255], 0.0),
			([255, 255, 255, 255], 1.0),
			([0, 0, 255, 255], 0.2126),
			([0, 255, 0, 255], 0.7152),
			([255, 0, 0, 255], 0.0722),
			([10, 10, 10, 255], 0.00303527),
			([128, 128, 128, 255], 0.2158605),
		] {
			assert!((bgra_light(Pixel) - Expected).abs() < 1e-6, "{Pixel:?}");
		}
	}

	#[test]
	fn a_rectangle_counts_only_its_part_of_the_picture_even_at_the_last_short_block() {

		let mut Data = Vec::new();
		for Y in 0..11 {
			for X in 0..13 {
				let C = if X >= 8 && Y >= 8 { 255 } else { 0 };
				Data.extend([C, C, C, 255]);
			}
		}
		let Grid = LightGrid::new(&Bgra { width: 13, height: 11, data: Data });
		assert_eq!(Grid.sample(Rect::new(-5, -2, 8, 11)), Some((0.0, 0.0)));
		assert_eq!(Grid.sample(Rect::new(8, 8, 20, 20)), Some((1.0, 0.0)));
		assert_eq!(Grid.sample(Rect::new(3, 8, 13, 11)), Some((0.5, 0.5)));
		assert_eq!(Grid.sample(Rect::new(13, 0, 16, 10)), None);
		let (Mean, Spread) = Grid.sample(Rect::new(6, 6, 10, 10)).unwrap();
		assert_eq!(Mean, 0.25);
		assert!((Spread - 0.1875f32.sqrt()).abs() < 1e-6);

	}

	#[test]
	fn fine_texture_needs_more_glow_than_a_flat_patch_of_the_same_brightness() {

		let Data = (0..64).flat_map(|I| {
			let C = if I % 8 == 0 { 255 } else { 0 };
			[C, C, C, 255]
		}).collect();
		let Grid = LightGrid::new(&Bgra { width: 8, height: 8, data: Data });
		let Text = Rect::new(0, 0, 8, 8);
		let (Mean, Spread) = Grid.sample(Text).unwrap();
		assert_eq!(Mean, 0.125);
		assert!((Spread - (Mean * (1.0 - Mean)).sqrt()).abs() < 1e-6);
		let Busy = Shadow::for_area(&Grid, Area { canvas: Grid.size, text: Text, font: 12 }).normal;
		let Calm = Strength::choose(Mean, 0.0);
		assert!(Busy.glow > Calm.glow && Busy.copy > Calm.copy);

	}

	#[test]
	fn the_preview_scales_the_words_and_the_glow_together() {

		let Area = Area { canvas: Size::new(200, 100), text: Rect::new(40, 30, 80, 60), font: 12 };
		assert_eq!(Area.on_picture(Area.canvas), Rect::new(29, 22, 91, 70));
		assert_eq!(Area.on_picture(Size::new(100, 50)), Rect::new(14, 11, 46, 35));

	}

	#[test]
	fn glow_rounds_up_to_twentieths_and_the_copy_keeps_at_least_half_its_strength() {

		assert_eq!(Strength::choose(0.0, 0.0), Strength { glow: 0.0, copy: 0.13 });
		assert_eq!(Strength::choose(1.0, 0.0), Strength { glow: 0.6, copy: 0.26 });
		assert_eq!(Strength::choose(luminance(MID), 0.0).glow, 0.15);
		assert_eq!(Strength::choose(0.2, 0.0).glow, 0.10);
		assert_eq!(Strength::choose(0.201, 0.0).glow, 0.10);
		for I in 0..=1000 {
			let Mean = I as f32 / 1000.0;
			for Spread in [0.0, 0.1, 0.5] {
				let S = Strength::choose(Mean, Spread);
				assert!((0.0..=0.6).contains(&S.glow) && (0.13..=0.26).contains(&S.copy));
				assert!((S.glow * 20.0).fract().abs() < 1e-5);
				if Mean * 0.4 <= 0.183 {
					assert!(contrast(1.0, Mean * (1.0 - S.glow)) >= 4.5, "{Mean} {S:?}");
				}
			}
		}

	}

	#[test]
	fn the_name_reads_on_white_on_a_mid_tone_and_on_black() {

		assert!(contrast_encoded_blend(WHITE) >= 4.5, "{}", contrast_encoded_blend(WHITE));
		assert!(contrast_encoded_blend(MID) >= 4.5, "{}", contrast_encoded_blend(MID));
		assert!(contrast_encoded_blend(BLACK) >= 15.0, "{}", contrast_encoded_blend(BLACK));
		for G in 0..=20 {
			let V = G as f32 / 20.0;
			assert!(contrast_encoded_blend((V, V, V)) >= 4.5, "grey {V}");
		}
		for Bg in [(1.0, 1.0, 0.0), (0.0, 1.0, 1.0), (1.0, 0.9, 0.2)] {
			assert!(contrast_encoded_blend(Bg) >= 4.5, "{Bg:?}");
		}

	}

	#[test]
	fn the_linear_model_is_the_cautious_one() {
		for G in 0..=20 {
			let V = G as f32 / 20.0;
			let Mean = luminance((V, V, V));
			let Under = Mean * (1.0 - Strength::choose(Mean, 0.0).glow);
			assert!(contrast_encoded_blend((V, V, V)) >= contrast(1.0, Under) - 1e-4, "grey {V}");
		}
	}

	#[test]
	fn the_ink_does_not_depend_on_the_theme_and_the_selection_fill_keeps_it_readable() {
		for Accent in [(0.0, 0.47, 0.83), (0.38, 0.80, 1.0), (0.85, 0.2, 0.2), WHITE] {
			for G in 0..=100 {
				let V = G as f32 / 100.0;
				let Bg = (V, V, V);
				let Fill = selected_over(Bg, Accent, SELECTION_ALPHA);
				let Shadow = Shadow::choose(luminance(Bg), 0.0);
				assert!(contrast_under_glow(Fill, Shadow.selected.glow) >= 4.5, "accent {Accent:?} over {Bg:?}");
			}
		}
	}

	#[test]
	fn the_single_copy_is_one_device_pixel_below_the_letters_at_every_scale() {
		for Scale in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
			let Dy = drop_offset(true, Scale).unwrap();
			assert_eq!((Dy * Scale - 0.5).ceil(), 1.0);
		}
	}

	#[test]
	fn the_glow_is_soft_and_follows_the_text_size() {

		let (Blur, Spread, Pad) = glow(12.0);
		assert!(Blur >= 6.0 && Blur <= 9.0, "soft enough to read as a halo, not a box: {Blur}");
		assert!(Spread < Blur / 4.0, "mostly blur, hardly any solid edge");
		assert!(Pad > 0.0 && Pad < 4.0);
		assert_eq!(glow(24.0).0, 2.0 * Blur, "twice the text, twice the blur");
		assert!(GLOW_ALPHA > 0.3 && GLOW_ALPHA < 0.55, "darkens the picture under the words without hiding it");

	}

	#[test]
	fn turning_off_listview_shadow_leaves_only_the_white_text() {

		assert!(drop_offset(false, 1.0).is_none());
		assert_eq!(TEXT_ALPHA, 1.0);

	}
}
