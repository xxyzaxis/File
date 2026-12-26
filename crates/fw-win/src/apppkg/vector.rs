use std::collections::HashMap;
use std::fmt::Write as _;

use super::{Zip, arsc_values, axml_events, is_picture, member, res_id};

struct Node {
	tag: String,
	attrs: HashMap<String, String>,
	kids: Vec<Node>,
}

impl Node {
	fn get(&self, K: &str) -> Option<&str> {
		self.attrs.get(K).map(String::as_str)
	}
	fn num(&self, K: &str) -> Option<f32> {
		self.get(K).and_then(number)
	}
}

fn tree(Bytes: &[u8]) -> Option<Node> {

	let mut Stack: Vec<Node> = Vec::new();
	let mut Root = None;
	axml_events(Bytes, &mut |Ev| match Ev {
		Some((Tag, Attrs)) => Stack.push(Node { tag: Tag.to_string(), attrs: Attrs.clone(), kids: Vec::new() }),
		None => {
			if let Some(N) = Stack.pop() {
				match Stack.last_mut() {
					Some(Parent) => Parent.kids.push(N),
					None => Root = Some(N),
				}
			}
		}
	})?;
	Root

}

fn number(S: &str) -> Option<f32> {

	let End = S.find(|C: char| !(C.is_ascii_digit() || C == '.' || C == '-' || C == '+' || C == 'e' || C == 'E')).unwrap_or(S.len());
	S[..End].parse().ok()

}

fn length(S: &str, Full: f32) -> Option<f32> {

	let V = number(S)?;
	Some(if S.contains('%') { V / 100.0 * Full } else { V })

}

fn color(S: &str) -> Option<(u8, u8, u8, f32)> {

	let H = S.strip_prefix('#')?;
	let V = u32::from_str_radix(H, 16).ok()?;
	let Nib = |X: u32| ((X & 0xf) * 17) as u8;
	Some(match H.len() {
		8 => ((V >> 16) as u8, (V >> 8) as u8, V as u8, (V >> 24) as f32 / 255.0),
		6 => ((V >> 16) as u8, (V >> 8) as u8, V as u8, 1.0),
		4 => (Nib(V >> 8), Nib(V >> 4), Nib(V), Nib(V >> 12) as f32 / 255.0),
		3 => (Nib(V >> 8), Nib(V >> 4), Nib(V), 1.0),
		_ => return None,
	})

}

fn hex(C: (u8, u8, u8, f32)) -> String {
	format!("#{:02x}{:02x}{:02x}", C.0, C.1, C.2)
}

enum Paint {
	Color((u8, u8, u8, f32)),
	Url(String),
}

impl Paint {
	fn attrs(&self, What: &str, Alpha: f32) -> String {
		match self {
			Paint::Color(C) => format!(r#" {What}="{}" {What}-opacity="{}""#, hex(*C), C.3 * Alpha),
			Paint::Url(Id) => format!(r#" {What}="url(#{Id})" {What}-opacity="{Alpha}""#),
		}
	}
}

#[derive(Clone, Copy)]
struct Rect {
	x: f32,
	y: f32,
	w: f32,
	h: f32,
}

struct Ctx<'a> {
	zip: &'a mut Zip,
	arsc: &'a [u8],
	defs: String,
	next: u32,
}

impl Ctx<'_> {
	fn id(&mut self, Prefix: &str) -> String {

		self.next += 1;
		format!("{Prefix}{}", self.next)

	}

	fn values(&self, Id: u32) -> Vec<super::ResValue> {

		let mut V = arsc_values(self.arsc, Id);
		V.sort_by_key(|R| {
			let Xml = R.string.as_deref().is_some_and(|S| S.ends_with(".xml"));
			(Xml, std::cmp::Reverse(if R.density >= 0xfffe { 0 } else { R.density }))
		});
		V

	}

	fn drawable(&mut self, Value: &str, R: Rect, Stretch: bool, Depth: u8) -> Option<String> {

		if Depth > 8u8 {
			return None;
		}
		if let Some(C) = color(Value) {
			return Some(rect_el(R, &Paint::Color(C), 0.0));
		}
		for V in self.values(res_id(Value)?) {
			let Found = match (V.dtype, V.string) {
				(0x1c..=0x1f, _) => Some(rect_el(R, &Paint::Color(argb(V.data)), 0.0)),
				(0x01, _) => self.drawable(&format!("@0x{:08x}", V.data), R, Stretch, Depth + 1),
				(_, Some(F)) if F.ends_with(".xml") => member(self.zip, &F).and_then(|B| tree(&B)).and_then(|N| self.node(&N, R, Stretch, Depth + 1)),
				(_, Some(F)) => member(self.zip, &F).filter(|B| is_picture(B)).and_then(|B| image_el(&B, R)),
				_ => None,
			};
			if Found.is_some() {
				return Found;
			}
		}
		None

	}

	fn node(&mut self, N: &Node, R: Rect, Stretch: bool, Depth: u8) -> Option<String> {

		if Depth > 8u8 {
			return None;
		}
		match N.tag.as_str() {
			"vector" => self.vector(N, R, Stretch),
			"adaptive-icon" => {
				let Clip = self.id("m");
				let Full = Rect { x: 0.0, y: 0.0, w: 108.0, h: 108.0 };
				let mut S = format!(
					r#"<svg x="{}" y="{}" width="{}" height="{}" viewBox="18 18 72 72"><clipPath id="{Clip}"><rect x="18" y="18" width="72" height="72" rx="17"/></clipPath><g clip-path="url(#{Clip})">"#,
					R.x, R.y, R.w, R.h
				);
				for Layer in ["background", "foreground"] {
					let Some(L) = N.kids.iter().find(|K| K.tag == Layer) else { continue };
					let Drawn = match L.get("drawable") {
						Some(D) => self.drawable(D, Full, true, Depth + 1),
						None => L.kids.first().and_then(|K| self.node(K, Full, true, Depth + 1)),
					};
					S += &Drawn.unwrap_or_default();
				}
				S += "</g></svg>";
				Some(S)
			}
			"inset" => {
				let All = N.get("inset");
				let Side = |K: &str, Full: f32| N.get(K).or(All).and_then(|V| length(V, Full)).unwrap_or(0.0);
				let (L, t, Rt, B) = (Side("insetLeft", R.w), Side("insetTop", R.h), Side("insetRight", R.w), Side("insetBottom", R.h));
				let Inner = Rect { x: R.x + L, y: R.y + t, w: (R.w - L - Rt).max(0.0), h: (R.h - t - B).max(0.0) };
				match N.get("drawable") {
					Some(D) => self.drawable(D, Inner, Stretch, Depth + 1),
					None => N.kids.first().and_then(|K| self.node(K, Inner, Stretch, Depth + 1)),
				}
			}
			"layer-list" => {
				let mut S = String::new();
				for Item in N.kids.iter().filter(|K| K.tag == "item") {
					let Side = |K: &str, Full: f32| Item.get(K).and_then(|V| length(V, Full)).unwrap_or(0.0);
					let (L, t, Rt, B) = (Side("left", R.w), Side("top", R.h), Side("right", R.w), Side("bottom", R.h));
					let Inner = Rect { x: R.x + L, y: R.y + t, w: (R.w - L - Rt).max(0.0), h: (R.h - t - B).max(0.0) };
					let Drawn = match Item.get("drawable") {
						Some(D) => self.drawable(D, Inner, Stretch, Depth + 1),
						None => Item.kids.first().and_then(|K| self.node(K, Inner, Stretch, Depth + 1)),
					};
					S += &Drawn.unwrap_or_default();
				}
				Some(S)
			}
			"shape" => self.shape(N, R),
			"bitmap" | "nine-patch" => self.drawable(N.get("src")?, R, Stretch, Depth + 1),
			"selector" | "level-list" | "animated-selector" => {
				let Item = N.kids.iter().rev().find(|K| K.tag == "item")?;
				match Item.get("drawable") {
					Some(D) => self.drawable(D, R, Stretch, Depth + 1),
					None => Item.kids.first().and_then(|K| self.node(K, R, Stretch, Depth + 1)),
				}
			}
			"color" => {
				let P = self.paint(N.get("color")?, R, Depth + 1)?;
				Some(rect_el(R, &P, 0.0))
			}
			_ => None,
		}

	}

	fn paint(&mut self, Value: &str, Space: Rect, Depth: u8) -> Option<Paint> {

		if Depth > 8u8 {
			return None;
		}
		if let Some(C) = color(Value) {
			return Some(Paint::Color(C));
		}
		for V in self.values(res_id(Value)?) {
			let Found = match (V.dtype, V.string) {
				(0x1c..=0x1f, _) => Some(Paint::Color(argb(V.data))),
				(0x01, _) => self.paint(&format!("@0x{:08x}", V.data), Space, Depth + 1),
				(_, Some(F)) if F.ends_with(".xml") => {
					let N = member(self.zip, &F).and_then(|B| tree(&B));
					match N {
						Some(N) if N.tag == "gradient" => self.gradient(&N, None),
						Some(N) if N.tag == "selector" => {
							let Item = N.kids.iter().rev().find(|K| K.tag == "item")?;
							let Alpha = Item.num("alpha").unwrap_or(1.0);
							match self.paint(Item.get("color")?, Space, Depth + 1)? {
								Paint::Color(C) => Some(Paint::Color((C.0, C.1, C.2, C.3 * Alpha))),
								P => Some(P),
							}
						}
						_ => None,
					}
				}
				_ => None,
			};
			if Found.is_some() {
				return Found;
			}
		}
		None

	}

	fn gradient(&mut self, N: &Node, Shape: Option<Rect>) -> Option<Paint> {

		let Col = |K: &str| N.get(K).and_then(color);
		let mut Stops: Vec<(f32, (u8, u8, u8, f32))> = N
			.kids
			.iter()
			.filter(|K| K.tag == "item")
			.filter_map(|K| Some((K.num("offset").unwrap_or(0.0), K.get("color").and_then(color)?)))
			.collect();
		if Stops.is_empty() {
			Stops.push((0.0, Col("startColor")?));
			if let Some(C) = Col("centerColor") {
				Stops.push((0.5, C));
			}
			Stops.push((1.0, Col("endColor").unwrap_or(Stops[0].1)));
		}
		let Id = self.id("g");
		let Kind = N.num("type").unwrap_or(0.0) as i32;
		let Spread = match N.get("tileMode") {
			Some("2") => "reflect",
			Some("1") => "repeat",
			_ => "pad",
		};
		let mut S = match (Kind, Shape) {
			(1, _) => {
				let (Cx, Cy) = match Shape {
					Some(R) => (R.x + R.w * N.num("centerX").unwrap_or(0.5), R.y + R.h * N.num("centerY").unwrap_or(0.5)),
					None => (N.num("centerX").unwrap_or(0.0), N.num("centerY").unwrap_or(0.0)),
				};
				let Rad = N.get("gradientRadius").and_then(|V| length(V, Shape.map_or(1.0, |R| R.w.min(R.h)))).unwrap_or(1.0);
				format!(r#"<radialGradient id="{Id}" gradientUnits="userSpaceOnUse" cx="{Cx}" cy="{Cy}" r="{Rad}" spreadMethod="{Spread}">"#)
			}
			(_, Some(R)) => {
				let a = N.num("angle").unwrap_or(0.0).to_radians();
				let (Dx, Dy) = (a.cos() * R.w / 2.0, -a.sin() * R.h / 2.0);
				let (Cx, Cy) = (R.x + R.w / 2.0, R.y + R.h / 2.0);
				format!(r#"<linearGradient id="{Id}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}" spreadMethod="{Spread}">"#, Cx - Dx, Cy - Dy, Cx + Dx, Cy + Dy)
			}
			(_, None) => {
				let G = |K: &str| N.num(K).unwrap_or(0.0);
				format!(
					r#"<linearGradient id="{Id}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}" spreadMethod="{Spread}">"#,
					G("startX"),
					G("startY"),
					G("endX"),
					G("endY")
				)
			}
		};
		for (O, C) in Stops {
			let _ = write!(S, r#"<stop offset="{}" stop-color="{}" stop-opacity="{}"/>"#, O.clamp(0.0, 1.0), hex(C), C.3);
		}
		S += if Kind == 1 { "</radialGradient>" } else { "</linearGradient>" };
		self.defs += &S;
		Some(Paint::Url(Id))

	}

	fn shape(&mut self, N: &Node, R: Rect) -> Option<String> {

		let Oval = N.get("shape") == Some("1");
		let Corners = N.kids.iter().find(|K| K.tag == "corners").and_then(|K| K.get("radius")).and_then(number).unwrap_or(0.0);
		let Fill = match N.kids.iter().find(|K| K.tag == "solid" || K.tag == "gradient") {
			Some(K) if K.tag == "gradient" => self.gradient(K, Some(R)),
			Some(K) => K.get("color").and_then(|C| self.paint(C, R, 1)),
			None => None,
		};
		let Stroke = N.kids.iter().find(|K| K.tag == "stroke").and_then(|K| {
			let W = K.get("width").and_then(number).unwrap_or(1.0);
			let P = self.paint(K.get("color")?, R, 1)?;
			Some(format!(r#"{} stroke-width="{W}""#, P.attrs("stroke", 1.0)))
		});
		let Fill = Fill.map_or(r#" fill="none""#.to_string(), |P| P.attrs("fill", 1.0));
		let Stroke = Stroke.unwrap_or_default();
		Some(if Oval {
			format!(r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}"{Fill}{Stroke}/>"#, R.x + R.w / 2.0, R.y + R.h / 2.0, R.w / 2.0, R.h / 2.0)
		} else {
			format!(r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{Corners}"{Fill}{Stroke}/>"#, R.x, R.y, R.w, R.h)
		})

	}

	fn vector(&mut self, N: &Node, R: Rect, Stretch: bool) -> Option<String> {

		let Vw = N.num("viewportWidth").filter(|V| *V > 0.0)?;
		let Vh = N.num("viewportHeight").filter(|V| *V > 0.0)?;
		let Tint = N.get("tint").and_then(|t| self.paint(t, R, 1));
		let Alpha = N.num("alpha").unwrap_or(1.0);
		let mut S = format!(
			r#"<svg x="{}" y="{}" width="{}" height="{}" viewBox="0 0 {Vw} {Vh}" preserveAspectRatio="{}" opacity="{Alpha}">"#,
			R.x,
			R.y,
			R.w,
			R.h,
			if Stretch { "none" } else { "xMidYMid meet" }
		);
		let Space = Rect { x: 0.0, y: 0.0, w: Vw, h: Vh };
		self.children(N, &mut S, Space, Tint.as_ref());
		S += "</svg>";
		Some(S)

	}

	fn children(&mut self, N: &Node, S: &mut String, Space: Rect, Tint: Option<&Paint>) {

		let mut Open = 0;
		for K in &N.kids {
			match K.tag.as_str() {
				"group" => {
					let G = |a: &str, D: f32| K.num(a).unwrap_or(D);
					let (Px, Py) = (G("pivotX", 0.0), G("pivotY", 0.0));
					let _ = write!(
						S,
						r#"<g transform="translate({} {}) rotate({}) scale({} {}) translate({} {})">"#,
						G("translateX", 0.0) + Px,
						G("translateY", 0.0) + Py,
						G("rotation", 0.0),
						G("scaleX", 1.0),
						G("scaleY", 1.0),
						-Px,
						-Py
					);
					self.children(K, S, Space, Tint);
					S.push_str("</g>");
				}
				"clip-path" => {
					if let Some(D) = K.get("pathData") {
						let Id = self.id("c");
						let _ = write!(self.defs, r#"<clipPath id="{Id}"><path d="{}"/></clipPath>"#, esc(D));
						let _ = write!(S, r#"<g clip-path="url(#{Id})">"#);
						Open += 1;
					}
				}
				"path" => {
					let Some(D) = K.get("pathData") else { continue };
					let mut El = format!(r#"<path d="{}""#, esc(D));
					let Fill = K.get("fillColor").and_then(|C| self.paint(C, Space, 1));
					match (Fill, Tint) {
						(Some(_), Some(t)) => El += &t.attrs("fill", K.num("fillAlpha").unwrap_or(1.0)),
						(Some(P), None) => El += &P.attrs("fill", K.num("fillAlpha").unwrap_or(1.0)),
						(None, _) => El += r#" fill="none""#,
					}
					if K.get("fillType").is_some_and(|t| t == "1" || t == "evenOdd") {
						El += r#" fill-rule="evenodd""#;
					}
					let Stroke = K.get("strokeColor").and_then(|C| self.paint(C, Space, 1));
					let Width = K.num("strokeWidth").unwrap_or(0.0);
					if let (Some(P), true) = (Stroke, Width > 0.0) {
						El += &Tint.unwrap_or(&P).attrs("stroke", K.num("strokeAlpha").unwrap_or(1.0));
						let Cap = match K.get("strokeLineCap") {
							Some("1" | "round") => "round",
							Some("2" | "square") => "square",
							_ => "butt",
						};
						let Join = match K.get("strokeLineJoin") {
							Some("1" | "round") => "round",
							Some("2" | "bevel") => "bevel",
							_ => "miter",
						};
						let _ = write!(
							El,
							r#" stroke-width="{Width}" stroke-linecap="{Cap}" stroke-linejoin="{Join}" stroke-miterlimit="{}""#,
							K.num("strokeMiterLimit").unwrap_or(4.0)
						);
					}
					El += "/>";
					S.push_str(&El);
				}
				_ => {}
			}
		}
		for _ in 0..Open {
			S.push_str("</g>");
		}

	}
}

fn argb(V: u32) -> (u8, u8, u8, f32) {
	((V >> 16) as u8, (V >> 8) as u8, V as u8, (V >> 24) as f32 / 255.0)
}

fn esc(S: &str) -> String {
	S.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

fn rect_el(R: Rect, P: &Paint, Rx: f32) -> String {
	format!(r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{Rx}"{}/>"#, R.x, R.y, R.w, R.h, P.attrs("fill", 1.0))
}

fn image_el(Bytes: &[u8], R: Rect) -> Option<String> {

	let Png = if Bytes.starts_with(b"\x89PNG") {
		Bytes.to_vec()
	} else {
		let Img = image::load_from_memory(Bytes).ok()?;
		let mut Out = std::io::Cursor::new(Vec::new());
		Img.write_to(&mut Out, image::ImageFormat::Png).ok()?;
		Out.into_inner()
	};
	Some(format!(
		r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" href="data:image/png;base64,{}"/>"#,
		R.x,
		R.y,
		R.w,
		R.h,
		base64(&Png)
	))

}

fn base64(B: &[u8]) -> String {

	const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	let mut S = String::with_capacity(B.len().div_ceil(3) * 4);
	for C in B.chunks(3) {
		let N = (C[0] as u32) << 16 | (*C.get(1).unwrap_or(&0) as u32) << 8 | *C.get(2).unwrap_or(&0) as u32;
		for K in 0..4 {
			if K <= C.len() {
				S.push(T[(N >> (18 - 6 * K) & 63) as usize] as char);
			} else {
				S.push('=');
			}
		}
	}
	S

}

fn svg_of(zip: &mut Zip, Arsc: &[u8], Xml: &[u8], Size: u32) -> Option<String> {

	let Root = tree(Xml)?;
	let mut C = Ctx { zip, arsc: Arsc, defs: String::new(), next: 0 };
	let S = Size as f32;
	let Body = C.node(&Root, Rect { x: 0.0, y: 0.0, w: S, h: S }, false, 0)?;
	if Body.is_empty() {
		return None;
	}
	Some(format!(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="{Size}" height="{Size}" viewBox="0 0 {Size} {Size}"><defs>{}</defs>{Body}</svg>"#,
		C.defs
	))

}

pub(super) fn render(zip: &mut Zip, Arsc: &[u8], Xml: &[u8], Size: u32) -> Option<Vec<u8>> {

	let Svg = svg_of(zip, Arsc, Xml, Size)?;
	rasterize(&Svg, Size)

}

fn rasterize(Svg: &str, Size: u32) -> Option<Vec<u8>> {

	use resvg::{tiny_skia, usvg};
	let Tree = usvg::Tree::from_str(Svg, &crate::look::decode::svg_options()).ok()?;
	let mut Pix = tiny_skia::Pixmap::new(Size, Size)?;
	resvg::render(&Tree, tiny_skia::Transform::identity(), &mut Pix.as_mut());
	let mut Data = Pix.take();
	if Data.chunks_exact(4).all(|P| P[3] == 0) {
		return None;
	}
	for Px in Data.chunks_exact_mut(4) {
		let a = Px[3] as u32;
		if a > 0 && a < 255 {
			for C in &mut Px[..3] {
				*C = ((*C as u32 * 255 + a / 2) / a).min(255) as u8;
			}
		}
	}
	let Img = image::RgbaImage::from_raw(Size, Size, Data)?;
	let mut Out = std::io::Cursor::new(Vec::new());
	Img.write_to(&mut Out, image::ImageFormat::Png).ok()?;
	Some(Out.into_inner())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn colours_lengths_and_base64() {

		assert_eq!(color("#80ff0000"), Some((255, 0, 0, 128.0 / 255.0)));
		assert_eq!(color("#3ddc84"), Some((0x3d, 0xdc, 0x84, 1.0)));
		assert_eq!(color("#f0a"), Some((255, 0, 170, 1.0)));
		assert_eq!(length("16%", 108.0), Some(16.0 / 100.0 * 108.0));
		assert_eq!(length("12dp", 108.0), Some(12.0));
		assert_eq!(number("-1.5px"), Some(-1.5));
		assert_eq!(base64(b"Man"), "TWFu");
		assert_eq!(base64(b"Ma"), "TWE=");
		assert_eq!(base64(b"M"), "TQ==");

	}

	#[test]
	fn draws_a_vector() {

		let Xml = super::super::tests::axml_doc(&[
			("vector", &[("viewportWidth", 0x04, 24f32.to_bits()), ("viewportHeight", 0x04, 24f32.to_bits())][..]),
			("path", &[("pathData", 0x03, u32::MAX), ("fillColor", 0x1c, 0xff0000ff)][..]),
		], "M0,0h24v24h-24z");
		let N = tree(&Xml).unwrap();
		assert_eq!(N.tag, "vector");
		assert_eq!(N.kids[0].get("fillColor"), Some("#ff0000ff"));
		let Dir = std::env::temp_dir().join(format!("fw-vec-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("x.zip");
		super::super::tests::zip_of(&P, &[("a", b"a")]);
		let mut zip = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(&P).unwrap())).unwrap();
		let Svg = svg_of(&mut zip, &[], &Xml, 48).unwrap();
		assert!(Svg.contains(r##"fill="#0000ff""##), "{Svg}");
		let Png = rasterize(&Svg, 48).unwrap();
		let Img = image::load_from_memory(&Png).unwrap().into_rgba8();
		assert_eq!(Img.get_pixel(24, 24).0, [0, 0, 255, 255]);
		std::fs::remove_dir_all(&Dir).unwrap();

	}
}
