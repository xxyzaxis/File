use std::path::Path;
use std::sync::{Arc, OnceLock};

use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_win::dock::magnify::ease_in_out;

use super::look::Tint;

pub const GRADIENT_FROM: u32 = 0xFFFFFF;
pub const GRADIENT_TO: u32 = 0xB9C6D8;
pub const GRADIENT_FROM_LIGHT: u32 = 0x56606E;
pub const GRADIENT_TO_LIGHT: u32 = 0x1D2229;
pub const LIFT: f32 = 0.30;

pub const SQUARE: f32 = 11.0;
pub const GAP: f32 = 1.0;
pub const CORNER: f32 = 0.75;
pub const CORNER_ROUND: f32 = 3.0;
pub const LOGO_SIDE: f32 = 2.0 * SQUARE + GAP;

pub const SPREAD_PX: f32 = 1.0;
pub const HOVER_SCALE: f32 = 1.08;
pub const HOVER_MS: u32 = 160;
pub const SPREAD_PRESSED: f32 = -1.0;
pub const SPREAD_OVERSHOOT: f32 = 1.3;
pub const SPREAD_PRESS_MS: u32 = 90;
pub const GLOW_MS: u32 = 180;
pub const STAGGER_MS: u32 = 30;

pub const PRESS_SCALE: f32 = 0.86;
pub const PRESS_MS: u32 = 90;
pub const OVERSHOOT: f32 = 1.16;
pub const RELEASE_UP_MS: u32 = 120;
pub const RELEASE_SETTLE_MS: u32 = 220;
#[cfg(test)]
pub const RELEASE_MS: u32 = RELEASE_UP_MS + RELEASE_SETTLE_MS;
pub const OUTSIDE_MS: u32 = 160;

pub const OWN_CLICK_MS: u64 = 1500;

const DIAGONALS: usize = 3;

#[cfg(test)]
pub fn gradient_at(T: f32) -> u32 {
	gradient_at_on(T, 0.0)
}

pub fn gradient_at_on(T: f32, Light: f32) -> u32 {

	let Light = Light.clamp(0.0, 1.0);
	let From = Tint::mix(Tint::new(GRADIENT_FROM, 1.0), Tint::new(GRADIENT_FROM_LIGHT, 1.0), Light);
	let To = Tint::mix(Tint::new(GRADIENT_TO, 1.0), Tint::new(GRADIENT_TO_LIGHT, 1.0), Light);
	Tint::mix(From, To, T).rgb

}

pub fn lifted(C: u32, Glow: f32, Spread: f32, Light: f32) -> u32 {

	let Amount = ((Glow.clamp(0.0, 1.0) + 0.5 * Spread.max(0.0)) * LIFT).min(1.0);
	if Amount <= 0.0 {
		return C;
	}
	let Toward = Tint::mix(Tint::new(0xFFFFFF, 1.0), Tint::new(0x000000, 1.0), Light.clamp(0.0, 1.0));
	Tint::mix(Tint::new(C, 1.0), Toward, Amount).rgb

}

pub const STOP_START: f32 = 0.5 - std::f32::consts::FRAC_1_SQRT_2;
pub const STOP_END: f32 = 0.5 + std::f32::consts::FRAC_1_SQRT_2;

#[cfg(test)]
pub fn square_stops(Row: usize, Col: usize, Square: f32, Gap: f32) -> (u32, u32) {
	square_stops_on(Row, Col, Square, Gap, 0.0)
}

pub fn square_stops_on(Row: usize, Col: usize, Square: f32, Gap: f32, Light: f32) -> (u32, u32) {

	let LogoSide = 2.0 * Square + Gap;
	let (X0, Y0) = (Col as f32 * (Square + Gap), Row as f32 * (Square + Gap));
	let TStart = (X0 + Y0) / (2.0 * LogoSide);
	let TEnd = (X0 + Y0 + 2.0 * Square) / (2.0 * LogoSide);
	(gradient_at_on(TStart, Light), gradient_at_on(TEnd, Light))

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogoGeometry {
	pub square: u32,
	pub gap: u32,
}

pub fn logo_geometry(Scale: f32, ScaleFactor: f32) -> LogoGeometry {

	let K = ScaleFactor.max(0.25) * Scale.max(0.0);
	let Side = (LOGO_SIDE * K).round().max(3.0);
	let Gap = (GAP * K).round().max(1.0);
	let Square = ((Side - Gap) / 2.0).round().max(1.0);
	LogoGeometry { square: Square as u32, gap: Gap as u32 }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
	pub x: i32,
	pub y: i32,
	pub side: u32,
}

pub fn layout(Frames: [Frame; DIAGONALS], K: f32, ScaleFactor: f32) -> (u32, [Placed; 4], LogoGeometry) {

	let Rest = logo_geometry(K, ScaleFactor);
	let Kd = K.max(0.0) * ScaleFactor.max(0.25);
	let (Sq, Gap) = (Rest.square as i32, Rest.gap as i32);
	let Pad = (SPREAD_OVERSHOOT * SPREAD_PX * Kd).round() as i32 + ((Sq as f32 * OVERSHOOT).round() as i32 - Sq).max(0);
	let Side = 2 * Pad + 2 * Sq + Gap;
	let A = Pad + Sq;
	let (NearCap, FarCap) = (Gap / 2, Gap - Gap / 2);
	let Out = |Spread: f32, Cap: i32| -> i32 {
		if Spread >= 0.0 { (Spread * SPREAD_PX * Kd).round() as i32 } else { -((-Spread).min(1.0) * Cap as f32).round() as i32 }
	};
	let mut Placed = [Placed { x: 0, y: 0, side: 0 }; 4];
	for (I, P) in Placed.iter_mut().enumerate() {
		let (Row, Col) = (I / 2, I % 2);
		let F = Frames[Row + Col];
		let F = Frame { scale: F.scale.clamp(0.0, OVERSHOOT), spread: F.spread.min(SPREAD_OVERSHOOT), glow: F.glow };
		let S = ((Sq as f32) * F.scale.max(0.0)).round().max(1.0) as i32;
		let At = |Far: bool| if Far { A + Gap + Out(F.spread, FarCap) } else { A - Out(F.spread, NearCap) - S };
		*P = Placed { x: At(Col == 1), y: At(Row == 1), side: S as u32 };
	}
	(Side as u32, Placed, Rest)

}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ease {
	Out,
	InOut,
}

impl Ease {
	fn at(self, T: f32) -> f32 {
		match self {
			Ease::Out => 1.0 - (1.0 - T.clamp(0.0, 1.0)).powi(3),
			Ease::InOut => ease_in_out(T),
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Seg {
	start: u64,
	dur: u32,
	from: f32,
	to: f32,
	ease: Ease,
}

#[derive(Clone, Debug, PartialEq)]
struct Track {
	base: f32,
	segs: Vec<Seg>,
}

impl Track {
	fn at_rest(V: f32) -> Track {
		Track { base: V, segs: Vec::new() }
	}

	fn value(&self, Now: u64) -> f32 {

		let mut V = self.base;
		for S in &self.segs {
			if Now < S.start {
				return V;
			}
			let Elapsed = Now - S.start;
			if Elapsed >= u64::from(S.dur) {
				V = S.to;
				continue;
			}
			return S.from + (S.to - S.from) * S.ease.at(Elapsed as f32 / S.dur as f32);
		}
		V

	}

	fn busy(&self, Now: u64) -> bool {
		self.segs.last().is_some_and(|S| Now < S.start + u64::from(S.dur))
	}

	fn go(&mut self, Now: u64, Steps: &[(u32, u32, f32, Ease)]) {

		let mut From = self.value(Now);
		let mut At = Now;
		let mut Segs = Vec::with_capacity(Steps.len());
		for &(Delay, Dur, To, Ease) in Steps {
			At += u64::from(Delay);
			Segs.push(Seg { start: At, dur: Dur, from: From, to: To, ease: Ease });
			At += u64::from(Dur);
			From = To;
		}
		if Steps.iter().all(|S| S.0 == 0 && S.1 == 0) {
			self.base = From;
			self.segs.clear();
			return;
		}
		self.base = self.value(Now);
		self.segs = Segs;

	}
}

fn go_wave(Tracks: &mut [Track; DIAGONALS], Now: u64, Animate: bool, Speed: u8, Steps: &[(u32, u32, f32, Ease)]) {
	for (D, Track) in Tracks.iter_mut().enumerate() {
		let mut Steps = Steps.to_vec();
		if Animate && let Some(First) = Steps.first_mut() {
			First.0 += D as u32 * STAGGER_MS;
		}
		for Step in &mut Steps {
			(Step.0, Step.1) = (super::plan::paced(Step.0, Speed), super::plan::paced(Step.1, Speed));
		}
		Track.go(Now, &Steps);
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
	pub scale: f32,
	pub spread: f32,
	pub glow: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StartButton {
	hovered: bool,
	hover_grow: bool,
	pressed: bool,
	panel_open: bool,
	scale: [Track; DIAGONALS],
	spread: [Track; DIAGONALS],
	glow: [Track; DIAGONALS],
	glow_goal: f32,
	last_press: Option<u64>,
	speed: u8,
}

impl Default for StartButton {
	fn default() -> Self {
		StartButton::new()
	}
}

impl StartButton {
	pub fn new() -> StartButton {
		StartButton {
			hovered: false,
			hover_grow: true,
			pressed: false,
			panel_open: false,
			scale: std::array::from_fn(|_| Track::at_rest(1.0)),
			spread: std::array::from_fn(|_| Track::at_rest(0.0)),
			glow: std::array::from_fn(|_| Track::at_rest(0.0)),
			glow_goal: 0.0,
			last_press: None,
			speed: 100,
		}
	}

	#[cfg(test)]
	pub fn frame(&self, Now: u64) -> Frame {
		self.frames(Now)[0]
	}

	pub fn frames(&self, Now: u64) -> [Frame; DIAGONALS] {
		std::array::from_fn(|D| Frame { scale: self.scale[D].value(Now), spread: self.spread[D].value(Now), glow: self.glow[D].value(Now) })
	}

	pub fn moving(&self, Now: u64) -> bool {
		self.scale.iter().chain(&self.spread).chain(&self.glow).any(|T| T.busy(Now))
	}

	pub fn is_pressed(&self) -> bool {
		self.pressed
	}

	pub fn is_hovered(&self) -> bool {
		self.hovered
	}

	pub fn set_speed(&mut self, Speed: u8) {
		self.speed = Speed;
	}

	pub fn set_hover_grow(&mut self, Grow: bool, Now: u64, Animate: bool) {

		if self.hover_grow == Grow {
			return;
		}
		self.hover_grow = Grow;
		if self.hovered && !self.pressed {
			let Target = self.rest();
			let Ease = if Target > 1.0 { Ease::Out } else { Ease::InOut };
			go_wave(&mut self.scale, Now, Animate, self.speed, &[(0, if Animate { HOVER_MS } else { 0 }, Target, Ease)]);
		}

	}

	fn rest(&self) -> f32 {
		if self.hovered && self.hover_grow { HOVER_SCALE } else { 1.0 }
	}

	fn retarget_glow(&mut self, Now: u64, Animate: bool) {

		let Goal = if self.panel_open { 1.0 } else { 0.0 };
		if Goal == self.glow_goal {
			return;
		}
		self.glow_goal = Goal;
		let Ease = if Goal > 0.0 { Ease::Out } else { Ease::InOut };
		go_wave(&mut self.glow, Now, Animate, self.speed, &[(0, if Animate { GLOW_MS } else { 0 }, Goal, Ease)]);

	}

	fn burst(&mut self, Now: u64) {

		let Rest = self.rest();
		go_wave(&mut self.scale, Now, true, self.speed, &[(0, RELEASE_UP_MS, OVERSHOOT, Ease::Out), (0, RELEASE_SETTLE_MS, Rest, Ease::InOut)]);
		go_wave(&mut self.spread, Now, true, self.speed, &[(0, RELEASE_UP_MS, SPREAD_OVERSHOOT, Ease::Out), (0, RELEASE_SETTLE_MS, 0.0, Ease::InOut)]);

	}

	pub fn enter(&mut self, Now: u64, Animate: bool) {

		if self.hovered {
			return;
		}
		self.hovered = true;
		if !self.pressed && self.hover_grow {
			go_wave(&mut self.scale, Now, Animate, self.speed, &[(0, if Animate { HOVER_MS } else { 0 }, HOVER_SCALE, Ease::Out)]);
		}

	}

	pub fn leave(&mut self, Now: u64, Animate: bool) {

		if !self.hovered {
			return;
		}
		self.hovered = false;
		if !self.pressed && self.hover_grow {
			go_wave(&mut self.scale, Now, Animate, self.speed, &[(0, if Animate { HOVER_MS } else { 0 }, 1.0, Ease::InOut)]);
		}

	}

	pub fn press(&mut self, Now: u64, Animate: bool) {

		if self.pressed {
			return;
		}
		self.pressed = true;
		self.last_press = Some(Now);
		go_wave(&mut self.scale, Now, Animate, self.speed, &[(0, if Animate { PRESS_MS } else { 0 }, PRESS_SCALE, Ease::Out)]);
		go_wave(&mut self.spread, Now, Animate, self.speed, &[(0, if Animate { SPREAD_PRESS_MS } else { 0 }, SPREAD_PRESSED, Ease::Out)]);

	}

	pub fn release(&mut self, Now: u64, Inside: bool, Animate: bool) {

		if !self.pressed {
			return;
		}
		self.pressed = false;
		if Animate && Inside {
			self.burst(Now);
		} else {
			let Ms = if Animate { OUTSIDE_MS } else { 0 };
			let Rest = self.rest();
			go_wave(&mut self.scale, Now, Animate, self.speed, &[(0, Ms, Rest, Ease::InOut)]);
			go_wave(&mut self.spread, Now, Animate, self.speed, &[(0, Ms, 0.0, Ease::InOut)]);
		}

	}

	pub fn panel_changed(&mut self, Open: bool, Now: u64, Animate: bool) {

		if Open == self.panel_open {
			return;
		}
		self.panel_open = Open;
		let Own = self.pressed || self.last_press.is_some_and(|T| Now.saturating_sub(T) < OWN_CLICK_MS);
		if Open && Animate && !Own {
			let Rest = self.rest();
			go_wave(
				&mut self.scale,
				Now,
				true,
				self.speed,
				&[(0, PRESS_MS, PRESS_SCALE, Ease::Out), (0, RELEASE_UP_MS, OVERSHOOT, Ease::Out), (0, RELEASE_SETTLE_MS, Rest, Ease::InOut)],
			);
			go_wave(
				&mut self.spread,
				Now,
				true,
				self.speed,
				&[
					(0, SPREAD_PRESS_MS, SPREAD_PRESSED, Ease::Out),
					(PRESS_MS.saturating_sub(SPREAD_PRESS_MS), RELEASE_UP_MS, SPREAD_OVERSHOOT, Ease::Out),
					(0, RELEASE_SETTLE_MS, 0.0, Ease::InOut),
				],
			);
		}
		self.retarget_glow(Now, Animate);

	}
}

pub fn logo(Frames: [Frame; DIAGONALS], K: f32, ScaleFactor: f32, Light: f32, Snow: bool, Round: bool) -> impl IntoElement {

	let (Side, Placed, Rest) = layout(Frames, K, ScaleFactor);
	let Logical = move |Device: f32| px(Device / ScaleFactor);
	let (Radius, Outer) = (px(CORNER * K), px(if Round { CORNER_ROUND } else { CORNER } * K));
	let mut Squares = Vec::with_capacity(4);
	for (I, P) in Placed.into_iter().enumerate() {
		let (Row, Col) = (I / 2, I % 2);
		let F = Frames[Row + Col];
		let (From, To) = square_stops_on(Row, Col, Rest.square as f32, Rest.gap as f32, Light);
		let (From, To) = (lifted(From, F.glow, F.spread, Light), lifted(To, F.glow, F.spread, Light));
		Squares.push(
			div()
				.absolute()
				.left(Logical(P.x as f32))
				.top(Logical(P.y as f32))
				.size(Logical(P.side as f32))
				.rounded(Radius)
				.when(Row == 0 && Col == 0, |D| D.rounded_tl(Outer))
				.when(Row == 0 && Col == 1, |D| D.rounded_tr(Outer))
				.when(Row == 1 && Col == 0, |D| D.rounded_bl(Outer))
				.when(Row == 1 && Col == 1, |D| D.rounded_br(Outer))
				.bg(linear_gradient(135., linear_color_stop(rgb(From), STOP_START), linear_color_stop(rgb(To), STOP_END))),
		);
	}
	let Caps = if Snow {
		Placed[..2].iter().map(|P| crate::seasonal::snow_on_square(f32::from(Logical(P.x as f32)), f32::from(Logical(P.y as f32)), f32::from(Logical(P.side as f32)), Light < 0.5)).collect()
	} else {
		Vec::new()
	};
	div().relative().flex_none().size(Logical(Side as f32)).children(Squares).children(Caps)

}

const MAX_START_ICON_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct CustomIconFrame {
	pub image: Arc<RenderImage>,
	pub delay_ms: u32,
}

#[derive(Clone)]
pub struct CustomIcon {
	pub frames: Arc<[CustomIconFrame]>,
	pub total_ms: u64,
}

impl CustomIcon {
	pub fn is_animated(&self) -> bool {
		self.frames.len() > 1 && self.total_ms > 0
	}

	pub fn frame_at(&self, ElapsedMs: u64) -> (&Arc<RenderImage>, Option<u64>) {

		if !self.is_animated() {
			return (&self.frames[0].image, None);
		}
		let Pos = ElapsedMs % self.total_ms;
		let mut Acc = 0u64;
		for F in self.frames.iter() {
			Acc += F.delay_ms as u64;
			if Pos < Acc {
				return (&F.image, Some((Acc - Pos).max(1)));
			}
		}
		(&self.frames[0].image, Some(self.frames[0].delay_ms.max(1) as u64))

	}
}

fn rgba_to_render_image(mut Buf: image::RgbaImage) -> Arc<RenderImage> {

	let (W, H) = (Buf.width(), Buf.height());
	if W > 256u32 || H > 256u32 {
		let Scale = 256u32 as f32 / W.max(H) as f32;
		let Nw = (W as f32 * Scale).round().max(1.0) as u32;
		let Nh = (H as f32 * Scale).round().max(1.0) as u32;
		Buf = image::imageops::resize(&Buf, Nw, Nh, image::imageops::FilterType::Triangle);
	}
	for P in Buf.chunks_exact_mut(4) {
		P.swap(0, 2);
	}
	Arc::new(RenderImage::new(vec![image::Frame::new(Buf)]))

}

fn collect_animated_frames<'a>(Frames: image::Frames<'a>) -> Option<CustomIcon> {

	let mut Out = Vec::new();
	let mut TotalMs = 0u64;
	for frame in Frames.take(120usize) {
		let Ok(frame) = frame else { break };
		let (N, D) = frame.delay().numer_denom_ms();
		let DelayMs = if D == 0 || N == 0 { 80 } else { (N / D).max(20) };
		TotalMs += DelayMs as u64;
		Out.push(CustomIconFrame { image: rgba_to_render_image(frame.into_buffer()), delay_ms: DelayMs });
	}
	(Out.len() > 1).then(|| CustomIcon { frames: Arc::from(Out), total_ms: TotalMs })

}

fn decode_raster_custom_icon(Bytes: &[u8]) -> Option<CustomIcon> {

	use image::AnimationDecoder as _;
	let Reader = image::ImageReader::new(std::io::Cursor::new(Bytes)).with_guessed_format().ok();
	if let Some(Format) = Reader.and_then(|R| R.format()) {
		let Anim = match Format {
			image::ImageFormat::Gif => image::codecs::gif::GifDecoder::new(std::io::Cursor::new(Bytes))
				.ok()
				.and_then(|Dec| collect_animated_frames(Dec.into_frames())),
			image::ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(Bytes))
				.ok()
				.filter(|Dec| Dec.has_animation())
				.and_then(|Dec| collect_animated_frames(Dec.into_frames())),
			image::ImageFormat::Png => image::codecs::png::PngDecoder::new(std::io::Cursor::new(Bytes))
				.ok()
				.filter(|Dec| Dec.is_apng().unwrap_or(false))
				.and_then(|Dec| Dec.apng().ok())
				.and_then(|Apng| collect_animated_frames(Apng.into_frames())),
			_ => None,
		};
		if Anim.is_some() {
			return Anim;
		}
	}
	let Decoded = image::load_from_memory(Bytes).ok()?;
	let frame = CustomIconFrame { image: rgba_to_render_image(Decoded.to_rgba8()), delay_ms: 0 };
	Some(CustomIcon { frames: Arc::from([frame]), total_ms: 0 })

}

pub fn load_custom_icon_media(path: &str, PxSize: u32) -> Option<CustomIcon> {

	let Trimmed = path.trim();
	if Trimmed.is_empty() {
		return None;
	}
	let PxSize = PxSize.clamp(24, 256);
	let FilePath = Path::new(Trimmed);
	let Meta = std::fs::metadata(FilePath).ok()?;
	if !Meta.is_file() {
		return None;
	}
	if Meta.len() > MAX_START_ICON_BYTES {
		log::warn!("dock: start button icon too large ({} bytes)", Meta.len());
		return None;
	}
	let Bytes = std::fs::read(FilePath).ok()?;
	let IsSvg = FilePath.extension().is_some_and(|E| E.eq_ignore_ascii_case("svg"));
	decode_custom_icon_media(&Bytes, IsSvg, PxSize)

}

fn decode_custom_icon_media(Bytes: &[u8], IsSvg: bool, PxSize: u32) -> Option<CustomIcon> {

	if IsSvg {
		return raster_start_svg(Bytes, PxSize).map(|Image| CustomIcon {
			frames: Arc::from([CustomIconFrame { image: Image, delay_ms: 0 }]),
			total_ms: 0,
		});
	}
	decode_raster_custom_icon(Bytes)

}

#[cfg(test)]
fn load_custom_icon(path: &str, PxSize: u32) -> Option<Arc<RenderImage>> {
	load_custom_icon_media(path, PxSize).map(|M| M.frames[0].image.clone())
}

#[cfg(test)]
fn decode_custom_icon(Bytes: &[u8], IsSvg: bool, PxSize: u32) -> Option<Arc<RenderImage>> {
	decode_custom_icon_media(Bytes, IsSvg, PxSize).map(|M| M.frames[0].image.clone())
}

fn raster_start_svg(Svg: &[u8], PxSize: u32) -> Option<Arc<RenderImage>> {

	use resvg::{tiny_skia, usvg};
	static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
	let mut Opt = usvg::Options::default();
	Opt.image_href_resolver = usvg::ImageHrefResolver {
		resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
		resolve_string: Box::new(|_, _| None),
	};
	Opt.fontdb = FONTS
		.get_or_init(|| {
			let mut Db = usvg::fontdb::Database::new();
			Db.load_system_fonts();
			Arc::new(Db)
		})
		.clone();
	let Tree = usvg::Tree::from_data(Svg, &Opt).ok()?;
	let Size = Tree.size();
	let Scale = PxSize as f32 / Size.width().max(Size.height()).max(1.0);
	let Tx = (PxSize as f32 - Size.width() * Scale) * 0.5;
	let Ty = (PxSize as f32 - Size.height() * Scale) * 0.5;
	let mut Pix = tiny_skia::Pixmap::new(PxSize, PxSize)?;
	resvg::render(&Tree, tiny_skia::Transform::from_scale(Scale, Scale).post_translate(Tx, Ty), &mut Pix.as_mut());
	let mut Bytes = Pix.take();
	for Pixel in Bytes.chunks_exact_mut(4) {
		let A = Pixel[3] as u16;
		if A == 0 {
			Pixel[0] = 0;
			Pixel[1] = 0;
			Pixel[2] = 0;
		} else {
			for C in &mut Pixel[..3] {
				*C = ((*C as u16 * 255 + A / 2) / A).min(255) as u8;
			}
			Pixel.swap(0, 2);
		}
	}
	let Buf = image::RgbaImage::from_raw(PxSize, PxSize, Bytes)?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

pub fn custom_logo(Img: Arc<RenderImage>, Frames: [Frame; DIAGONALS], K: f32, _scale_factor: f32) -> impl IntoElement {

	let BoxSide = super::plan::LOGO * K;
	let DrawSide = (BoxSide * Frames[0].scale.clamp(0.5, OVERSHOOT)).max(4.0);
	div()
		.relative()
		.flex()
		.items_center()
		.justify_center()
		.flex_none()
		.size(px(BoxSide))
		.child(gpui::img(Img).size(px(DrawSide)).object_fit(ObjectFit::Contain))

}

#[cfg(test)]
mod tests {
	use super::{
		CORNER, DIAGONALS, Frame, GAP, GLOW_MS, GRADIENT_FROM, GRADIENT_FROM_LIGHT, GRADIENT_TO, GRADIENT_TO_LIGHT, HOVER_MS,
		HOVER_SCALE, LOGO_SIDE, OUTSIDE_MS, OVERSHOOT, PRESS_MS, PRESS_SCALE, Placed, RELEASE_MS, RELEASE_UP_MS, SPREAD_OVERSHOOT,
		SPREAD_PRESS_MS, SPREAD_PRESSED, SQUARE, STAGGER_MS, STOP_END, STOP_START, StartButton, Tint, gradient_at, gradient_at_on, layout,
		lifted, logo_geometry, square_stops,
	};

	const WAVE: u64 = 2 * STAGGER_MS as u64;

	fn near(A: f32, B: f32) -> bool {
		(A - B).abs() < 1e-3
	}

	fn sample(B: &StartButton, From: u64, To: u64) -> Vec<f32> {
		(From..=To).map(|T| B.frame(T).scale).collect()
	}

	fn spreads(B: &StartButton, From: u64, To: u64) -> Vec<f32> {
		(From..=To).flat_map(|T| B.frames(T).map(|F| F.spread)).collect()
	}

	fn max(V: &[f32]) -> f32 {
		V.iter().cloned().fold(f32::MIN, f32::max)
	}

	fn f(Scale: f32, Spread: f32, Glow: f32) -> Frame {
		Frame { scale: Scale, spread: Spread, glow: Glow }
	}

	fn at_rest() -> Frame {
		f(1.0, 0.0, 0.0)
	}

	fn lit() -> Frame {
		f(1.0, 0.0, 1.0)
	}

	fn hovered() -> Frame {
		f(HOVER_SCALE, 0.0, 0.0)
	}

	fn all_near(B: &StartButton, T: u64, Want: Frame) -> bool {
		B.frames(T).iter().all(|G| near(G.scale, Want.scale) && near(G.spread, Want.spread) && near(G.glow, Want.glow))
	}

	#[test]
	fn at_rest_nothing_moves_and_the_squares_are_in_place() {

		let B = StartButton::new();
		assert_eq!(B.frames(0), [at_rest(); DIAGONALS]);
		assert_eq!(B.frame(10_000), at_rest());
		assert!(!B.moving(0));
		assert!(!B.moving(10_000));

	}

	#[test]
	fn the_pointer_coming_on_grows_the_squares_a_little_in_a_wave_and_nothing_else() {

		let mut B = StartButton::new();
		B.enter(1000, true);
		assert!(B.moving(1010));
		let G = B.frames(1000 + u64::from(STAGGER_MS));
		assert!(G[0].scale > 1.0 && G[1].scale == 1.0 && G[2].scale == 1.0, "{G:?}");
		assert!(near(B.frame(1000 + u64::from(HOVER_MS)).scale, HOVER_SCALE));
		let End = 1000 + u64::from(HOVER_MS) + WAVE;
		assert!(all_near(&B, End, hovered()), "{:?}", B.frames(End));
		assert!(!B.moving(End));
		assert!(sample(&B, 1000, 1600).iter().all(|s| *s >= 1.0 && *s <= HOVER_SCALE + 1e-4));
		assert!(spreads(&B, 1000, 1600).iter().all(|s| *s == 0.0));
		assert!((1000..1600).all(|t| B.frames(t).iter().all(|G| G.glow == 0.0)));
		B.leave(2000, true);
		let Mid = B.frame(2000 + u64::from(HOVER_MS) / 2).scale;
		assert!(Mid > 1.0 && Mid < HOVER_SCALE);
		assert!(all_near(&B, 2000 + u64::from(HOVER_MS) + WAVE, at_rest()));
		assert!(!B.moving(2000 + u64::from(HOVER_MS) + WAVE));

	}

	#[test]
	fn pressing_closes_the_gap_and_shrinks_fast_at_first() {

		let mut B = StartButton::new();
		B.enter(0, true);
		B.press(1000, true);
		assert!(B.is_pressed());
		let Half = B.frame(1000 + u64::from(PRESS_MS) / 2).scale;
		assert!(Half < (1.0 + PRESS_SCALE) / 2.0, "eased out, not linear: {Half}");
		assert!(near(B.frame(1000 + u64::from(PRESS_MS)).scale, PRESS_SCALE));
		assert!(near(B.frame(1000 + u64::from(SPREAD_PRESS_MS)).spread, SPREAD_PRESSED));
		assert!(all_near(&B, 9000, f(PRESS_SCALE, SPREAD_PRESSED, 0.0)));
		assert!(!B.moving(9000));
		assert!(sample(&B, 1000, 1200).iter().all(|s| *s >= PRESS_SCALE - 1e-4));

	}

	#[test]
	fn releasing_inside_bursts_out_a_little_and_closes_again_in_about_340_ms() {

		let mut B = StartButton::new();
		B.enter(0, true);
		B.press(1000, true);
		B.release(2000, true, true);
		assert_eq!(RELEASE_MS, 340);
		let S = sample(&B, 2000, 2600);
		assert!(near(max(&S), OVERSHOOT), "springs to {}", max(&S));
		assert!(S.iter().all(|v| *v >= PRESS_SCALE - 1e-4 && *v <= OVERSHOOT + 1e-4));
		assert!(near(max(&spreads(&B, 2000, 2600)), SPREAD_OVERSHOOT));
		assert!(near(B.frame(2000 + u64::from(RELEASE_UP_MS)).scale, OVERSHOOT));
		assert!(near(B.frame(2000 + u64::from(RELEASE_UP_MS)).spread, SPREAD_OVERSHOOT));
		let End = 2000 + u64::from(RELEASE_MS);
		assert!(near(B.frame(End).scale, HOVER_SCALE) && near(B.frame(End).spread, 0.0));
		assert!(B.moving(End + WAVE - 1));
		assert!(!B.moving(End + WAVE));
		assert!(all_near(&B, End + WAVE, hovered()));

	}

	#[test]
	fn releasing_outside_eases_back_into_place_without_the_burst() {

		let mut B = StartButton::new();
		B.enter(0, true);
		B.press(1000, true);
		B.release(1500, false, true);
		let S = sample(&B, 1500, 1900);
		assert!(S.iter().all(|v| *v <= HOVER_SCALE + 1e-4), "no overshoot");
		assert!(S.windows(2).all(|w| w[1] >= w[0] - 1e-5), "only up");
		assert!(spreads(&B, 1500, 1900).iter().all(|v| *v <= 1e-4), "never apart");
		assert!(all_near(&B, 1500 + u64::from(OUTSIDE_MS) + WAVE, hovered()));

	}

	#[test]
	fn leaving_while_held_does_not_end_the_press_and_the_release_inside_still_bursts() {

		let mut B = StartButton::new();
		B.enter(0, true);
		B.press(1000, true);
		B.leave(1300, true);
		assert!(B.is_pressed(), "still held");
		assert!(!B.is_hovered());
		assert!(all_near(&B, 2000, f(PRESS_SCALE, SPREAD_PRESSED, 0.0)), "still small and closed");
		B.enter(2100, true);
		B.release(2100, true, true);
		assert!(near(max(&sample(&B, 2100, 2600)), OVERSHOOT), "the burst plays");
		assert!(all_near(&B, 2100 + u64::from(RELEASE_MS) + WAVE, hovered()));

	}

	#[test]
	fn leaving_while_held_and_releasing_outside_eases_back_to_rest() {

		let mut B = StartButton::new();
		B.enter(0, true);
		B.press(1000, true);
		B.leave(1300, true);
		B.release(1700, false, true);
		assert!(!B.is_pressed());
		assert!(sample(&B, 1700, 2000).iter().all(|v| *v <= 1.0 + 1e-4), "no burst outside");
		assert!(all_near(&B, 1700 + u64::from(OUTSIDE_MS) + WAVE, at_rest()));
		let Before = B.clone();
		B.release(1800, false, true);
		assert_eq!(B, Before);

	}

	#[test]
	fn the_pointer_leaving_and_returning_while_held_is_still_one_press_and_one_burst() {

		let mut B = StartButton::new();
		B.enter(0, true);
		B.press(100, true);
		B.leave(150, true);
		B.enter(170, true);
		assert!(B.is_pressed() && B.is_hovered());
		assert!(all_near(&B, 1000, f(PRESS_SCALE, SPREAD_PRESSED, 0.0)), "no growing while held");
		B.release(1000, true, true);
		assert!(near(max(&sample(&B, 1000, 1400)), OVERSHOOT));

	}

	#[test]
	fn a_press_during_a_release_starts_from_where_every_square_is_without_a_jump() {

		let mut B = StartButton::new();
		B.enter(0, true);
		B.press(1000, true);
		B.release(2000, true, true);
		let At = 2000 + 45;
		let Before = B.frames(At);
		assert!(Before[0].scale != Before[2].scale);
		B.press(At, true);
		assert_eq!(B.frames(At), Before, "no jump");
		assert!(B.frame(At + 10).scale <= Before[0].scale);
		assert!(B.frames(At + u64::from(PRESS_MS) + WAVE).iter().all(|g| near(g.scale, PRESS_SCALE)));
		B.release(At + 500, true, true);
		let T = At + 500 + u64::from(RELEASE_UP_MS) + 10;
		let High = B.frames(T);
		assert!(High[0].scale > 1.0);
		B.press(T, true);
		assert_eq!(B.frames(T), High);

	}

	#[test]
	fn an_open_panel_keeps_the_logo_lit_with_the_squares_in_place_and_a_closed_one_lets_the_glow_go() {

		let mut B = StartButton::new();
		B.enter(0, true);
		B.press(1000, true);
		B.release(1100, true, true);
		B.panel_changed(true, 1200, true);
		B.leave(1300, true);
		assert!(all_near(&B, 5000, lit()), "lit while open, in place");
		B.panel_changed(false, 6000, true);
		let Back = 6000 + u64::from(GLOW_MS) + WAVE;
		assert!(all_near(&B, Back, at_rest()));
		assert!(!B.moving(Back));

	}

	#[test]
	fn a_panel_opened_by_the_logos_own_click_does_not_play_the_press_again() {

		let mut B = StartButton::new();
		B.enter(0, true);
		B.press(1000, true);
		B.release(1090, true, true);
		B.panel_changed(true, 1900, true);
		assert!(all_near(&B, 1900, hovered()));
		assert!(sample(&B, 1900, 2400).iter().all(|s| near(*s, HOVER_SCALE)));
		assert!(spreads(&B, 1900, 2400).iter().all(|s| *s == 0.0));
		assert!(all_near(&B, 1900 + u64::from(GLOW_MS) + WAVE, f(HOVER_SCALE, 0.0, 1.0)));
		let mut C = StartButton::new();
		C.press(100, true);
		C.panel_changed(true, 150, true);
		assert!(near(C.frame(5000).scale, PRESS_SCALE));

	}

	#[test]
	fn a_panel_opened_from_the_keyboard_or_the_search_field_plays_one_press_and_burst() {

		let mut B = StartButton::new();
		B.panel_changed(true, 5000, true);
		assert!(B.moving(5010));
		assert!(near(B.frame(5000 + u64::from(PRESS_MS)).scale, PRESS_SCALE));
		assert!(near(B.frame(5000 + u64::from(SPREAD_PRESS_MS)).spread, SPREAD_PRESSED));
		let S = sample(&B, 5000, 5600);
		assert!(near(max(&S), OVERSHOOT));
		assert!(S.iter().all(|v| *v >= PRESS_SCALE - 1e-4));
		assert!(near(max(&spreads(&B, 5000, 5600)), SPREAD_OVERSHOOT));
		let End = 5000 + u64::from(PRESS_MS + RELEASE_MS) + WAVE;
		assert!(all_near(&B, End, lit()));
		assert!(!B.moving(End));
		B.panel_changed(true, End + 10, true);
		assert!(!B.moving(End + 10));
		B.panel_changed(false, End + 20, true);
		B.panel_changed(true, End + 5000, true);
		assert!(B.moving(End + 5010));

	}

	#[test]
	fn the_animation_speed_stretches_the_logo_s_motions() {

		let Settle = |Speed: u8| {
			let mut B = StartButton::new();
			B.set_speed(Speed);
			B.enter(0, true);
			(0..5_000).find(|&Ms| !B.moving(Ms)).unwrap()
		};
		let Usual = Settle(100);
		assert!(Settle(50).abs_diff(2 * Usual) <= 3 && Settle(200).abs_diff(Usual / 2) <= 3);
		let mut B = StartButton::new();
		B.set_speed(50);
		B.enter(0, false);
		assert!(!B.moving(0));

	}

	#[test]
	fn with_hover_grow_off_hovering_keeps_the_squares_at_rest() {

		let mut B = StartButton::new();
		B.set_hover_grow(false, 0, true);
		B.enter(100, true);
		assert!(B.is_hovered());
		assert!(!B.moving(100));
		assert_eq!(B.frames(100), [at_rest(); DIAGONALS]);
		assert_eq!(B.frames(100 + u64::from(HOVER_MS) + u64::from(STAGGER_MS) * 2), [at_rest(); DIAGONALS]);
		B.press(400, true);
		B.release(500, true, true);
		let Settled = 500 + u64::from(RELEASE_MS) + u64::from(STAGGER_MS) * 2;
		assert_eq!(B.frames(Settled), [at_rest(); DIAGONALS]);
		B.leave(Settled + 50, true);
		assert!(!B.moving(Settled + 50));

		let mut C = StartButton::new();
		C.enter(0, false);
		assert_eq!(C.frame(0), hovered());
		C.set_hover_grow(false, 50, false);
		assert_eq!(C.frames(50), [at_rest(); DIAGONALS]);

	}

	#[test]
	fn with_animations_off_every_state_changes_at_once() {

		let mut B = StartButton::new();
		B.enter(100, false);
		assert_eq!(B.frames(100), [hovered(); DIAGONALS]);
		assert!(!B.moving(100));
		B.press(200, false);
		assert_eq!(B.frames(200), [f(PRESS_SCALE, SPREAD_PRESSED, 0.0); DIAGONALS]);
		assert!(!B.moving(200));
		B.release(300, true, false);
		assert_eq!(B.frames(300), [hovered(); DIAGONALS]);
		assert!(sample(&B, 300, 399).iter().all(|v| *v == HOVER_SCALE), "no burst");
		B.panel_changed(true, 400, false);
		B.leave(500, false);
		assert_eq!(B.frames(500), [lit(); DIAGONALS]);
		B.panel_changed(false, 600, false);
		assert_eq!(B.frames(600), [at_rest(); DIAGONALS]);
		assert!(!B.moving(600));

	}

	#[test]
	fn a_panel_opened_with_animations_off_plays_nothing() {

		let mut B = StartButton::new();
		B.panel_changed(true, 100, false);
		assert!(!B.moving(100));
		assert_eq!(B.frame(100), lit());

	}

	#[test]
	fn the_same_event_twice_changes_nothing() {

		let mut B = StartButton::new();
		B.enter(0, true);
		let Once = B.clone();
		B.enter(50, true);
		assert_eq!(B, Once);
		B.press(100, true);
		let Pressed = B.clone();
		B.press(120, true);
		assert_eq!(B, Pressed);
		B.release(300, true, true);
		let Released = B.clone();
		B.release(310, true, true);
		assert_eq!(B, Released);
		B.leave(400, true);
		let Left = B.clone();
		B.leave(410, true);
		assert_eq!(B, Left);

	}

	fn rects_overlap(A: Placed, B: Placed) -> bool {

		let (A1, B1) = (A.side as i32, B.side as i32);
		A.x < B.x + B1 && B.x < A.x + A1 && A.y < B.y + B1 && B.y < A.y + A1

	}

	#[test]
	fn at_rest_the_layout_is_the_logo_geometry_with_its_gap() {
		for Sf in [1.0, 1.25, 1.5, 2.0, 3.0] {
			for K in [0.85, 1.0, 1.2, 1.4] {
				let (Side, P, Rest) = layout([at_rest(); DIAGONALS], K, Sf);
				assert_eq!(Rest, logo_geometry(K, Sf));
				let S = Rest.square;
				assert!(P.iter().all(|q| q.side == S));
				assert_eq!(P[1].x - (P[0].x + S as i32), Rest.gap as i32);
				assert_eq!(P[2].y - (P[0].y + S as i32), Rest.gap as i32);
				assert_eq!((P[0].x, P[0].y), (P[2].x, P[1].y));
				assert_eq!(P[0].x, Side as i32 - (P[1].x + S as i32), "as much room on the left as on the right");
				assert!(Rest.gap >= 1);
				assert_eq!(layout([lit(); DIAGONALS], K, Sf).1, P);
			}
		}
	}

	#[test]
	fn at_every_moment_the_squares_stay_in_the_box_never_overlap_and_the_box_fits_the_button() {
		for Sf in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
			for K in [0.85, 1.0, 1.2, 1.4] {
				let Button = (super::super::plan::LOGO * K * Sf).floor() as u32;
				let mut BoxSide = None;
				let mut Scale = PRESS_SCALE - 0.01;
				while Scale <= OVERSHOOT + 0.05 {
					let mut Spread = SPREAD_PRESSED - 0.2;
					while Spread <= SPREAD_OVERSHOOT + 0.5 {
						for Frames in [
							[f(Scale, Spread, 0.0); DIAGONALS],
							[f(Scale, Spread, 1.0), at_rest(), f(OVERSHOOT, SPREAD_PRESSED, 0.0)],
							[f(PRESS_SCALE, SPREAD_OVERSHOOT, 0.0), f(Scale, Spread, 0.5), f(1.0, SPREAD_PRESSED, 1.0)],
						] {
							let (Side, P, _) = layout(Frames, K, Sf);
							assert_eq!(*BoxSide.get_or_insert(Side), Side, "the box never changes");
							assert!(Side <= Button, "sf {Sf} k {K}: box {Side} in a button of {Button}");
							for (I, A) in P.iter().enumerate() {
								assert!(A.side >= 1);
								assert!(
									A.x >= 0 && A.y >= 0 && A.x + A.side as i32 <= Side as i32 && A.y + A.side as i32 <= Side as i32,
									"sf {Sf} k {K} {Frames:?}: {A:?} out of {Side}"
								);
								for B in &P[I + 1..] {
									assert!(!rects_overlap(*A, *B), "sf {Sf} k {K} {Frames:?}: {A:?} {B:?}");
								}
							}
						}
						Spread += 0.05;
					}
					Scale += 0.01;
				}
			}
		}
	}

	#[test]
	fn hovering_grows_every_square_a_pixel_a_spread_moves_them_out_and_pressing_closes_the_gap() {

		for K in [0.85, 1.0] {
			let (_, Rest, _) = layout([at_rest(); DIAGONALS], K, 1.0);
			let (_, Big, _) = layout([hovered(); DIAGONALS], K, 1.0);
			assert_eq!(Big[0].side, Rest[0].side + 1, "k {K}");
			assert_eq!(Big[0].x + Big[0].side as i32, Rest[0].x + Rest[0].side as i32);
			assert_eq!(Big[3].x, Rest[3].x);
		}
		let K = 1.0;
		let (_, Rest, _) = layout([at_rest(); DIAGONALS], K, 1.0);
		let (_, Apart, _) = layout([f(1.0, 1.0, 1.0); DIAGONALS], K, 1.0);
		let (_, Closed, _) = layout([f(1.0, SPREAD_PRESSED, 1.0); DIAGONALS], K, 1.0);
		assert_eq!((Apart[0].x, Apart[0].y), (Rest[0].x - 1, Rest[0].y - 1));
		assert_eq!((Apart[3].x, Apart[3].y), (Rest[3].x + 1, Rest[3].y + 1));
		let (_, Burst, _) = layout([f(1.0, SPREAD_OVERSHOOT, 1.0); DIAGONALS], K, 1.0);
		assert!(Rest[0].x - Burst[0].x <= 2, "a burst is a pixel or two");
		assert_eq!(Closed[0].x + Closed[0].side as i32, Closed[1].x);
		assert_eq!(Closed[0].y + Closed[0].side as i32, Closed[2].y);
		let (_, Small, _) = layout([f(PRESS_SCALE, 0.0, 0.0); DIAGONALS], K, 1.0);
		assert_eq!(Small[0].x + Small[0].side as i32, Rest[0].x + Rest[0].side as i32);
		assert_eq!(Small[3].x, Rest[3].x);
		assert!(Small[0].side < Rest[0].side);

	}

	fn channels(C: u32) -> [i32; 3] {
		[((C >> 16) & 0xFF) as i32, ((C >> 8) & 0xFF) as i32, (C & 0xFF) as i32]
	}

	fn close_to(A: u32, B: u32, Tol: i32) -> bool {
		channels(A).iter().zip(channels(B)).all(|(X, Y)| (X - Y).abs() <= Tol)
	}

	fn sum(C: u32) -> i32 {
		channels(C).iter().sum()
	}

	#[test]
	fn the_four_squares_read_as_one_gradient_from_white_to_silver() {

		for (Square, Gap) in [(8.0, 1.5), (8.0, 2.0), (13.0, 2.0), (17.0, 3.0)] {
			let Side = 2.0 * Square + Gap;
			let All = [square_stops(0, 0, Square, Gap), square_stops(0, 1, Square, Gap), square_stops(1, 0, Square, Gap), square_stops(1, 1, Square, Gap)];
			assert_eq!(All[0].0, GRADIENT_FROM);
			assert_eq!(All[3].1, GRADIENT_TO);
			assert_eq!(All[1], All[2]);
			for (A, B) in All {
				assert!(channels(A)[0] > channels(B)[0], "{A:06x} {B:06x}");
			}
			let Want = |X: f32, Y: f32| gradient_at((X + Y) / (2.0 * Side));
			assert_eq!(All[1].0, Want(Square + Gap, 0.0));
			assert_eq!(All[1].1, Want(Square + Gap + Square, Square));
			let (A, B) = All[3];
			let Mid = Square + Gap + Square / 2.0;
			assert!(close_to(Tint::mix(Tint::new(A, 1.0), Tint::new(B, 1.0), 0.5).rgb, Want(Mid, Mid), 1));
		}
		assert_eq!(gradient_at(0.0), GRADIENT_FROM);
		assert_eq!(gradient_at(1.0), GRADIENT_TO);
		assert!((STOP_START - (0.5 - 1.0 / 2f32.sqrt())).abs() < 1e-6 && (STOP_END - (0.5 + 1.0 / 2f32.sqrt())).abs() < 1e-6);
		const { assert!(STOP_START < 0.0 && STOP_END > 1.0) };

	}

	#[test]
	fn on_the_light_glass_the_logo_is_graphite_and_in_between_it_is_in_between() {

		assert_eq!(gradient_at_on(0.0, 0.0), GRADIENT_FROM);
		assert_eq!(gradient_at_on(1.0, 0.0), GRADIENT_TO);
		assert_eq!(gradient_at_on(0.0, 1.0), GRADIENT_FROM_LIGHT);
		assert_eq!(gradient_at_on(1.0, 1.0), GRADIENT_TO_LIGHT);
		assert!(sum(GRADIENT_FROM_LIGHT) < sum(GRADIENT_TO) && sum(GRADIENT_TO_LIGHT) < sum(GRADIENT_FROM_LIGHT));
		let Half = sum(gradient_at_on(0.5, 0.5));
		assert!(Half < sum(gradient_at_on(0.5, 0.0)) && Half > sum(gradient_at_on(0.5, 1.0)));
		assert_eq!(gradient_at_on(0.0, 7.0), GRADIENT_FROM_LIGHT);
		assert_eq!(gradient_at_on(0.0, -1.0), GRADIENT_FROM);

	}

	#[test]
	fn a_lit_logo_is_brighter_on_the_dark_glass_and_deeper_on_the_light_one_and_a_burst_flashes() {

		assert_eq!(lifted(GRADIENT_TO, 0.0, 0.0, 0.0), GRADIENT_TO);
		assert_eq!(lifted(GRADIENT_TO, 0.0, SPREAD_PRESSED, 0.0), GRADIENT_TO);
		let Lit = lifted(GRADIENT_TO, 1.0, 0.0, 0.0);
		let Flash = lifted(GRADIENT_TO, 1.0, SPREAD_OVERSHOOT, 0.0);
		assert!(sum(GRADIENT_TO) < sum(Lit) && sum(Lit) < sum(Flash));
		assert_eq!(lifted(0xFFFFFF, 1.0, 0.0, 0.0), 0xFFFFFF, "white stays white");
		assert!(sum(lifted(GRADIENT_FROM_LIGHT, 1.0, 0.0, 1.0)) < sum(GRADIENT_FROM_LIGHT));

	}

	#[test]
	fn the_logo_is_a_little_larger_than_two_squares_and_slightly_rounded() {

		assert_eq!(LOGO_SIDE, 2.0 * SQUARE + GAP);
		const { assert!(CORNER > 0.0 && CORNER < SQUARE / 4.0, "slightly rounded") };
		const { assert!(SPREAD_PRESSED < 0.0 && SPREAD_OVERSHOOT > 0.0) };
		const { assert!(PRESS_SCALE < 1.0 && 1.0 < HOVER_SCALE && HOVER_SCALE < OVERSHOOT, "the burst goes past the size under the pointer") };

	}

	#[test]
	fn custom_icon_handles_empty_missing_svg_and_png() {

		assert!(super::load_custom_icon("", 48).is_none());
		assert!(super::load_custom_icon("   ", 48).is_none());
		assert!(super::load_custom_icon(r"Z:\nonexistent\missing_start_icon.png", 48).is_none());
		assert!(super::decode_custom_icon(b"not an image", false, 48).is_none());

		let Dir = std::env::temp_dir().join(format!("fw_start_icon_test_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();

		let SvgPath = Dir.join("test.svg");
		std::fs::write(
			&SvgPath,
			b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\"><rect width=\"24\" height=\"24\" fill=\"#ff0000\"/></svg>",
		)
		.unwrap();
		let SvgImg = super::load_custom_icon(&SvgPath.display().to_string(), 48).expect("svg should decode");
		assert_eq!(SvgImg.size(0).width.0, 48);

		let PngPath = Dir.join("test.png");
		let mut Rgba = image::RgbaImage::new(8, 8);
		for P in Rgba.pixels_mut() {
			*P = image::Rgba([0, 128, 255, 255]);
		}
		Rgba.save(&PngPath).unwrap();
		let PngImg = super::load_custom_icon(&PngPath.display().to_string(), 48).expect("png should decode");
		assert_eq!(PngImg.size(0).width.0, 8);

		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn custom_icon_media_decodes_multi_frame_gif_and_advances_frames() {

		let Dir = std::env::temp_dir().join(format!("fw_start_anim_gif_test_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let GifPath = Dir.join("anim.gif");

		let mut Bytes = Vec::new();
		{
			let mut Enc = image::codecs::gif::GifEncoder::new(&mut Bytes);
			Enc.set_repeat(image::codecs::gif::Repeat::Infinite).unwrap();
			let F1 = image::Frame::from_parts(
				image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])),
				0,
				0,
				image::Delay::from_numer_denom_ms(100, 1),
			);
			let F2 = image::Frame::from_parts(
				image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255])),
				0,
				0,
				image::Delay::from_numer_denom_ms(120, 1),
			);
			Enc.encode_frames([F1, F2]).unwrap();
		}
		std::fs::write(&GifPath, &Bytes).unwrap();

		let Media = super::load_custom_icon_media(&GifPath.display().to_string(), 48).expect("animated gif should decode");
		assert!(Media.is_animated());
		assert_eq!(Media.frames.len(), 2);
		assert_eq!(Media.total_ms, 220);

		let (Img0, Wait0) = Media.frame_at(0);
		assert_eq!(Wait0, Some(100));
		let (Img1, Wait1) = Media.frame_at(100);
		assert_eq!(Wait1, Some(120));
		assert!(!std::sync::Arc::ptr_eq(Img0, Img1));
		let (ImgWrap, WaitWrap) = Media.frame_at(220);
		assert!(std::sync::Arc::ptr_eq(ImgWrap, Img0));
		assert_eq!(WaitWrap, Some(100));

		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn custom_icon_media_static_icon_returns_no_next_delay() {

		let Dir = std::env::temp_dir().join(format!("fw_start_static_media_test_{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let PngPath = Dir.join("static.png");
		let Rgba = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 20, 30, 255]));
		Rgba.save(&PngPath).unwrap();

		let Media = super::load_custom_icon_media(&PngPath.display().to_string(), 48).expect("static png should decode");
		assert!(!Media.is_animated());
		assert_eq!(Media.frames.len(), 1);
		let (_, Wait) = Media.frame_at(500);
		assert_eq!(Wait, None);

		let _ = std::fs::remove_dir_all(&Dir);

	}
}
