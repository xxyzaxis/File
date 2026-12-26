use std::sync::Arc;

use gpui::RenderImage;

pub const WORDMARK: &str = include_str!("../assets/foldwick-wordmark.svg");

pub const SMALL_LOGO: &str = include_str!("../assets/foldwick-small.svg");

pub const WORDMARK_INK: &str = "#f2f0ec";

pub static FONTS: &[&[u8]] = &[
	include_bytes!("../assets/fonts/BricolageGrotesque96pt-SemiBold.otf"),
	include_bytes!("../assets/fonts/BricolageGrotesque-Regular.otf"),
	include_bytes!("../assets/fonts/Doto-Black.ttf"),
];

pub fn wordmark_aspect() -> f32 {
	view_box(WORDMARK).map(|(W, H)| W / H).unwrap_or(3.57)
}

fn view_box(Svg: &str) -> Option<(f32, f32)> {

	let Start = Svg.find("viewBox=\"")? + 9;
	let End = Start + Svg[Start..].find('"')?;
	let V: Vec<f32> = Svg[Start..End].split_whitespace().filter_map(|S| S.parse().ok()).collect();
	(V.len() == 4).then(|| (V[2], V[3]))

}

pub fn wordmark_nested(X: f32, Y: f32, Height: f32, Ink: &str) -> String {

	let Body = WORDMARK.find("<svg").map(|I| &WORDMARK[I..]).unwrap_or(WORDMARK);
	let Width = Height * wordmark_aspect();
	let Body = Body.replacen("<svg ", &format!("<svg x=\"{X}\" y=\"{Y}\" width=\"{Width}\" height=\"{Height}\" "), 1);
	Body.replace(WORDMARK_INK, Ink)

}

fn render_svg_image(Svg: &str, HeightPx: u32) -> Option<Arc<RenderImage>> {

	use resvg::{tiny_skia, usvg};
	let Tree = usvg::Tree::from_data(Svg.as_bytes(), &usvg::Options::default()).ok()?;
	let Size = Tree.size();
	let Scale = HeightPx.max(1) as f32 / Size.height();
	let Width = (Size.width() * Scale).ceil() as u32;
	let mut Pix = tiny_skia::Pixmap::new(Width.max(1), HeightPx.max(1))?;
	resvg::render(&Tree, tiny_skia::Transform::from_scale(Scale, Scale), &mut Pix.as_mut());
	let mut Data = Pix.take();
	for Px in Data.chunks_exact_mut(4) {
		let A = Px[3] as u32;
		if A > 0 && A < 255 {
			for C in &mut Px[..3] {
				*C = ((*C as u32 * 255 + A / 2) / A).min(255) as u8;
			}
		}
		Px.swap(0, 2);
	}
	let Buf = image::RgbaImage::from_raw(Width.max(1), HeightPx.max(1), Data)?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

pub fn wordmark_image(HeightPx: u32, Ink: &str) -> Option<Arc<RenderImage>> {

	let Svg = WORDMARK.replace(WORDMARK_INK, Ink);
	render_svg_image(&Svg, HeightPx)

}

pub fn small_logo_image(HeightPx: u32) -> Option<Arc<RenderImage>> {
	render_svg_image(SMALL_LOGO, HeightPx)
}

#[cfg(test)]
mod tests {
	#[test]
	fn the_wordmark_is_whole_and_draws() {

		assert!(super::WORDMARK.contains(super::WORDMARK_INK), "the ink the app swaps is in the file");
		let A = super::wordmark_aspect();
		assert!((3.0..4.5).contains(&A), "{A}");
		let Nested = super::wordmark_nested(10.0, 20.0, 50.0, "#000000");
		assert!(Nested.starts_with("<svg x=\"10\" y=\"20\"") && !Nested.contains(super::WORDMARK_INK));
		let Img = super::wordmark_image(40, "#000000").expect("drawn");
		let Size = Img.size(0);
		assert_eq!(Size.height.0, 40);
		let Small = super::small_logo_image(40).expect("small logo drawn");
		assert_eq!(Small.size(0).height.0, 40);

	}

	#[test]
	fn the_fonts_are_there() {
		for F in super::FONTS {
			assert!(F.len() > 10_000 && (F.starts_with(b"OTTO") || F.starts_with(&[0, 1, 0, 0])));
		}
	}
}
