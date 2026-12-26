use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

use crate::thumbs::Bgra;

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
	pub text: String,
	pub x: f32,
	pub y: f32,
	pub w: f32,
	pub h: f32,
}

impl Word {
	fn distance(&self, X: f32, Y: f32) -> f32 {

		let Dx = (self.x - X).max(X - (self.x + self.w)).max(0.0);
		let Dy = (self.y - Y).max(Y - (self.y + self.h)).max(0.0);
		(Dx * Dx + Dy * Dy).sqrt()

	}
}

pub type At = (usize, usize);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
	pub lines: Vec<Vec<Word>>,
	pub spaced: bool,
}

impl Text {
	pub fn is_empty(&self) -> bool {
		self.lines.iter().all(Vec::is_empty)
	}

	pub fn words(&self) -> impl Iterator<Item = (At, &Word)> {
		self.lines.iter().enumerate().flat_map(|(L, Words)| Words.iter().enumerate().map(move |(W, Word)| ((L, W), Word)))
	}

	pub fn bounds(&self) -> Option<(At, At)> {

		let First = self.words().next()?.0;
		let Last = self.words().last()?.0;
		Some((First, Last))

	}

	pub fn all(&self) -> String {
		self.bounds().map(|(a, b)| self.between(a, b)).unwrap_or_default()
	}

	pub fn between(&self, a: At, b: At) -> String {

		let (From, To) = if a <= b { (a, b) } else { (b, a) };
		let Gap = if self.spaced { " " } else { "" };
		let mut Out = Vec::new();
		for (L, Words) in self.lines.iter().enumerate().take(To.0 + 1).skip(From.0) {
			let Start = if L == From.0 { From.1 } else { 0 };
			let End = if L == To.0 { (To.1 + 1).min(Words.len()) } else { Words.len() };
			if Start < End {
				Out.push(Words[Start..End].iter().map(|W| W.text.as_str()).collect::<Vec<_>>().join(Gap));
			}
		}
		Out.join("\r\n")

	}

	pub fn is_between(At: At, a: At, b: At) -> bool {

		let (From, To) = if a <= b { (a, b) } else { (b, a) };
		From <= At && At <= To

	}

	pub fn word_under(&self, X: f32, Y: f32, Margin: f32) -> Option<At> {
		self.words().filter(|(_, W)| W.distance(X, Y) <= Margin).min_by(|a, b| a.1.distance(X, Y).total_cmp(&b.1.distance(X, Y))).map(|(At, _)| At)
	}

	pub fn nearest(&self, X: f32, Y: f32) -> Option<At> {

		let OffLine = |Words: &[Word]| {
			let Top = Words.iter().map(|W| W.y).fold(f32::INFINITY, f32::min);
			let Bottom = Words.iter().map(|W| W.y + W.h).fold(f32::NEG_INFINITY, f32::max);
			(Top - Y).max(Y - Bottom).max(0.0)
		};
		let (L, Words) = self.lines.iter().enumerate().filter(|(_, W)| !W.is_empty()).min_by(|a, b| OffLine(a.1).total_cmp(&OffLine(b.1)))?;
		let W = Words.iter().enumerate().min_by(|a, b| a.1.distance(X, Y).total_cmp(&b.1.distance(X, Y)))?.0;
		Some((L, W))

	}
}

#[derive(Debug, PartialEq, Eq)]
pub enum OcrError {
	NoLanguage,
	Failed(String),
}

impl std::fmt::Display for OcrError {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			OcrError::NoLanguage => F.write_str("no OCR language is installed"),
			OcrError::Failed(E) => write!(F, "OCR failed: {E}"),
		}
	}
}

impl std::error::Error for OcrError {}

impl From<windows::core::Error> for OcrError {
	fn from(E: windows::core::Error) -> Self {
		OcrError::Failed(E.message().to_string())
	}
}

fn spaced_language(Tag: &str) -> bool {

	let Primary = Tag.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
	!matches!(Primary.as_str(), "ja" | "zh" | "th" | "lo" | "km" | "my")

}

fn ensure_apartment() {

	use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
	let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

}

fn engine() -> Result<OcrEngine, OcrError> {

	if let Ok(E) = OcrEngine::TryCreateFromUserProfileLanguages() {
		return Ok(E);
	}
	let Languages = OcrEngine::AvailableRecognizerLanguages()?;
	let First: Option<Language> = Languages.into_iter().next();
	let First = First.ok_or(OcrError::NoLanguage)?;
	OcrEngine::TryCreateFromLanguage(&First).map_err(|_| OcrError::NoLanguage)

}

fn read_scale(Width: u32, Height: u32, MaxSide: u32) -> f32 {

	let Longest = Width.max(Height).max(1) as f32;
	let MaxSide = MaxSide.max(1) as f32;
	if Longest > MaxSide {
		return MaxSide / Longest;
	}
	(4000.0f32.min(MaxSide) / Longest).clamp(1.0, 2.5f32)

}

fn prepared(Img: &Bgra, Scale: f32) -> Option<Bgra> {

	let mut Data = Img.data.clone();
	for Px in Data.chunks_exact_mut(4) {
		let a = Px[3] as u32;
		if a < 255 {
			for C in &mut Px[..3] {
				*C = ((*C as u32 * a + 255 * (255 - a)) / 255) as u8;
			}
			Px[3] = 255;
		}
	}
	if (Scale - 1.0).abs() < f32::EPSILON {
		return Some(Bgra { width: Img.width, height: Img.height, data: Data });
	}
	use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer, images};
	let Nw = ((Img.width as f32 * Scale).round() as u32).max(1);
	let Nh = ((Img.height as f32 * Scale).round() as u32).max(1);
	let Src = images::ImageRef::new(Img.width, Img.height, &Data, PixelType::U8x4).ok()?;
	let mut Dst = images::Image::new(Nw, Nh, PixelType::U8x4);
	let Options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)).use_alpha(false);
	Resizer::new().resize(&Src, &mut Dst, &Options).ok()?;
	Some(Bgra { width: Nw, height: Nh, data: Dst.into_vec() })

}

pub fn recognize(Img: &Bgra) -> Result<Text, OcrError> {

	if Img.width == 0 || Img.height == 0 || Img.data.len() != Img.width as usize * Img.height as usize * 4 {
		return Err(OcrError::Failed("the picture is not the size it says".into()));
	}
	ensure_apartment();
	let Scale = read_scale(Img.width, Img.height, OcrEngine::MaxImageDimension().unwrap_or(2600));
	read_at(Img, Scale)

}

fn read_at(Img: &Bgra, Scale: f32) -> Result<Text, OcrError> {

	let engine = engine()?;
	let Spaced = engine.RecognizerLanguage().and_then(|L| L.LanguageTag()).map(|T| spaced_language(&T.to_string())).unwrap_or(true);
	let Pixels = prepared(Img, Scale).ok_or_else(|| OcrError::Failed("the picture could not be resized".into()))?;
	let Writer = DataWriter::new()?;
	Writer.WriteBytes(&Pixels.data)?;
	let Buffer = Writer.DetachBuffer()?;
	let Bitmap = SoftwareBitmap::CreateCopyFromBuffer(&Buffer, BitmapPixelFormat::Bgra8, Pixels.width as i32, Pixels.height as i32)?;
	drop(Pixels);
	let Result = engine.RecognizeAsync(&Bitmap)?.join()?;
	let mut Lines = Vec::new();
	for Line in Result.Lines()? {
		let mut Words = Vec::new();
		for Word in Line.Words()? {
			let R = Word.BoundingRect()?;
			Words.push(Word { text: Word.Text()?.to_string(), x: R.X / Scale, y: R.Y / Scale, w: R.Width / Scale, h: R.Height / Scale });
		}
		if !Words.is_empty() {
			Lines.push(Words);
		}
	}
	Ok(Text { lines: Lines, spaced: Spaced })

}

pub fn recognize_encoded(Bytes: &[u8]) -> Result<Text, OcrError> {

	let Img = image::load_from_memory(Bytes).map_err(|E| OcrError::Failed(E.to_string()))?.into_rgba8();
	let (Width, Height) = Img.dimensions();
	let mut Data = Img.into_raw();
	for Px in Data.chunks_exact_mut(4) {
		Px.swap(0, 2);
	}
	recognize(&Bgra { width: Width, height: Height, data: Data })

}

#[cfg(test)]
mod tests {
	use super::*;

	fn word(Text: &str, X: f32, Y: f32) -> Word {
		Word { text: Text.into(), x: X, y: Y, w: 40.0, h: 12.0 }
	}

	fn sample(Spaced: bool) -> Text {
		Text {
			lines: vec![
				vec![word("Bonjour", 10.0, 10.0), word("le", 60.0, 10.0), word("monde", 110.0, 10.0)],
				vec![word("Deuxième", 10.0, 30.0), word("ligne", 60.0, 30.0)],
			],
			spaced: Spaced,
		}
	}

	#[test]
	fn a_selection_reads_in_order_whichever_way_it_was_dragged_with_one_line_per_line() {

		let T = sample(true);
		assert_eq!(T.between((0, 1), (1, 0)), "le monde\r\nDeuxième");
		assert_eq!(T.between((1, 0), (0, 1)), "le monde\r\nDeuxième");
		assert_eq!(T.between((0, 2), (0, 2)), "monde");
		assert_eq!(T.all(), "Bonjour le monde\r\nDeuxième ligne");
		assert_eq!(T.bounds(), Some(((0, 0), (1, 1))));
		assert!(Text::is_between((0, 2), (1, 0), (0, 1)));
		assert!(!Text::is_between((1, 1), (0, 1), (1, 0)));

	}

	#[test]
	fn words_of_languages_without_spaces_are_joined_without_them() {

		let T = Text { lines: vec![vec![word("日", 0.0, 0.0), word("本", 40.0, 0.0), word("語", 80.0, 0.0)]], spaced: false };
		assert_eq!(T.all(), "日本語");
		assert!(!spaced_language("ja"));
		assert!(!spaced_language("zh-Hans-CN"));
		assert!(spaced_language("fr-FR"));
		assert!(spaced_language("tr"));
		assert!(spaced_language(""));

	}

	#[test]
	fn nothing_read_is_empty_and_selects_nothing() {

		let T = Text { lines: vec![], spaced: true };
		assert!(T.is_empty());
		assert_eq!(T.bounds(), None);
		assert_eq!(T.all(), "");
		assert_eq!(T.nearest(0.0, 0.0), None);

	}

	#[test]
	fn the_word_under_the_pointer_and_the_nearest_one() {

		let T = sample(true);
		assert_eq!(T.word_under(70.0, 15.0, 0.0), Some((0, 1)));
		assert_eq!(T.word_under(70.0, 25.0, 0.0), None);
		assert_eq!(T.word_under(70.0, 25.0, 4.0), Some((0, 1)));
		assert_eq!(T.nearest(400.0, 36.0), Some((1, 1)));
		assert_eq!(T.nearest(70.0, 25.0), Some((0, 1)));
		assert_eq!(T.nearest(70.0, 28.0), Some((1, 1)));
		assert_eq!(T.nearest(0.0, -50.0), Some((0, 0)));
		assert_eq!(T.word_under(400.0, 36.0, 4.0), None);

	}

	#[test]
	fn small_pictures_are_read_larger_and_large_ones_smaller() {

		assert_eq!(read_scale(600, 200, 10_000), 2.5);
		assert_eq!(read_scale(1600, 300, 10_000), 2.5);
		assert_eq!(read_scale(2000, 1000, 10_000), 2.0);
		assert_eq!(read_scale(4000, 3000, 10_000), 1.0);
		assert_eq!(read_scale(6000, 3000, 10_000), 1.0);
		assert_eq!(read_scale(5200, 1000, 2600), 0.5);
		assert_eq!(read_scale(1000, 100, 1500), 1.5);
		assert_eq!(read_scale(1500, 100, 1500), 1.0);
		assert_eq!(read_scale(0, 0, 0), 1.0);

	}

	#[test]
	fn see_through_pixels_are_laid_on_white() {

		let Img = Bgra { width: 2, height: 1, data: vec![0, 0, 0, 0, 10, 20, 30, 255] };
		let P = prepared(&Img, 1.0).unwrap();
		assert_eq!(P.data, vec![255, 255, 255, 255, 10, 20, 30, 255]);
		let Half = Bgra { width: 1, height: 1, data: vec![0, 0, 0, 128] };
		assert_eq!(prepared(&Half, 1.0).unwrap().data, vec![127, 127, 127, 255]);
		let Big = prepared(&Img, 2.0).unwrap();
		assert_eq!((Big.width, Big.height, Big.data.len()), (4, 2, 32));

	}

	fn drawn(Lines: &[&str], Size: f32) -> Bgra {

		use resvg::{tiny_skia, usvg};
		let (W, LineH) = (900u32, Size * 1.6);
		let H = (LineH * Lines.len() as f32 + Size).ceil() as u32;
		let Texts: String = Lines
			.iter()
			.enumerate()
			.map(|(I, L)| format!(r#"<text x="12" y="{}" font-family="Segoe UI" font-size="{Size}">{L}</text>"#, Size + LineH * I as f32))
			.collect();
		let Svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}"><rect width="100%" height="100%" fill="white"/>{Texts}</svg>"#);
		let mut Opt = usvg::Options::default();
		Opt.fontdb_mut().load_system_fonts();
		let Tree = usvg::Tree::from_str(&Svg, &Opt).unwrap();
		let mut Pix = tiny_skia::Pixmap::new(W, H).unwrap();
		resvg::render(&Tree, tiny_skia::Transform::identity(), &mut Pix.as_mut());
		let mut Data = Pix.take();
		for Px in Data.chunks_exact_mut(4) {
			Px.swap(0, 2);
		}
		Bgra { width: W, height: H, data: Data }

	}

	#[test]
	#[ignore = "needs an OCR language installed in Windows"]
	fn reads_screen_sized_text() {

		let Lines = ["Copy the text of a snip", "Invoice 2026-12-06 sum 1234.50"];
		let Text = recognize(&drawn(&Lines, 15.0)).unwrap();
		assert_eq!(Text.lines.len(), 2, "{Text:?}");
		assert_eq!(Text.all(), Lines.join("\r\n"));
		let First = &Text.lines[0][0];
		assert!(First.x >= 8.0 && First.x <= 16.0 && First.y >= 2.0 && First.y <= 15.0, "{First:?}");

	}
}
