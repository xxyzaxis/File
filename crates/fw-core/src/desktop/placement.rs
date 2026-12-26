use serde::{Deserialize, Serialize};

use super::geom::{Rect, Size};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Position {
	Center,
	Tile,
	Stretch,
	Fit,
	Fill,
	Span,
}

impl Position {
	pub const fn from_dwpos(v: i32) -> Option<Position> {
		Some(match v {
			0 => Position::Center,
			1 => Position::Tile,
			2 => Position::Stretch,
			3 => Position::Fit,
			4 => Position::Fill,
			5 => Position::Span,
			_ => return None,
		})
	}
	pub const fn to_dwpos(self) -> i32 {
		match self {
			Position::Center => 0,
			Position::Tile => 1,
			Position::Stretch => 2,
			Position::Fit => 3,
			Position::Fill => 4,
			Position::Span => 5,
		}
	}
	pub fn from_registry(Style: &str, Tile: &str) -> Option<Position> {

		if Tile.trim() == "1" && matches!(Style.trim(), "0" | "") {
			return Some(Position::Tile);
		}
		match Style.trim() {
			"0" => Some(Position::Center),
			"2" => Some(Position::Stretch),
			"6" => Some(Position::Fit),
			"10" => Some(Position::Fill),
			"22" => Some(Position::Span),
			_ => None,
		}

	}
	pub const fn name(self) -> &'static str {
		match self {
			Position::Center => "center",
			Position::Tile => "tile",
			Position::Stretch => "stretch",
			Position::Fit => "fit",
			Position::Fill => "fill",
			Position::Span => "span",
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TileAnchor {
	#[default]
	VirtualScreen,
	Monitor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
	pub target: Size,
	pub src: Rect,
	pub dst: Rect,
	pub bars: Vec<Rect>,
	pub tile: Option<(i32, i32)>,
}

impl Plan {
	pub fn solid(Target: Size) -> Plan {

		let All = Rect::from_size(0, 0, Target.w, Target.h);
		Plan { target: Target, src: Rect::default(), dst: Rect::default(), bars: if All.is_empty() { Vec::new() } else { vec![All] }, tile: None }

	}
	pub fn has_picture(&self) -> bool {
		!self.dst.is_empty() || self.tile.is_some()
	}
	pub fn scaled_size(&self) -> Size {
		self.dst.size()
	}
}

fn mul_div_round(A: i64, B: i64, C: i64) -> i64 {
	(2 * A * B + C) / (2 * C)
}

fn bars_around(Outer: Size, Inner: Rect) -> Vec<Rect> {

	let (W, H) = (Outer.w as i32, Outer.h as i32);
	let All = Rect::new(0, 0, W, H);
	if Inner.is_empty() {
		return if All.is_empty() { Vec::new() } else { vec![All] };
	}
	[
		Rect::new(0, 0, W, Inner.top),
		Rect::new(0, Inner.bottom, W, H),
		Rect::new(0, Inner.top, Inner.left, Inner.bottom),
		Rect::new(Inner.right, Inner.top, W, Inner.bottom),
	]
	.into_iter()
	.filter(|R| !R.is_empty())
	.collect()

}

pub const FILL_TOP: (i64, i64) = (1, 3);

const SPAN_TOP: (i64, i64) = FILL_TOP;

fn cover_crop(Pw: i64, Ph: i64, Tw: i64, Th: i64, Top: (i64, i64)) -> Rect {
	if Tw * Ph >= Th * Pw {
		let Sh = mul_div_round(Th, Pw, Tw).clamp(1, Ph);
		let Y = (Ph - Sh) * Top.0 / Top.1.max(1);
		Rect::new(0, Y as i32, Pw as i32, (Y + Sh) as i32)
	} else {
		let Sw = mul_div_round(Tw, Ph, Th).clamp(1, Pw);
		let X = (Pw - Sw) / 2;
		Rect::new(X as i32, 0, (X + Sw) as i32, Ph as i32)
	}
}

pub fn plan(Position: Position, Picture: Size, Monitor: Rect, VirtualScreen: Rect, Anchor: TileAnchor) -> Plan {

	let Target = Monitor.size();
	if Picture.is_empty() || Target.is_empty() {
		return Plan::solid(Target);
	}
	let (Pw, Ph) = (Picture.w as i64, Picture.h as i64);
	let (Mw, Mh) = (Target.w as i64, Target.h as i64);
	let WholeSrc = Rect::new(0, 0, Pw as i32, Ph as i32);
	let WholeDst = Rect::new(0, 0, Mw as i32, Mh as i32);
	match Position {
		Position::Stretch => Plan { target: Target, src: WholeSrc, dst: WholeDst, bars: Vec::new(), tile: None },
		Position::Center => {
			let (Ox, Oy) = ((Mw - Pw).div_euclid(2), (Mh - Ph).div_euclid(2));
			let (Sx, Dx, W) = if Ox >= 0 { (0, Ox, Pw) } else { (-Ox, 0, Mw) };
			let (Sy, Dy, H) = if Oy >= 0 { (0, Oy, Ph) } else { (-Oy, 0, Mh) };
			let Src = Rect::new(Sx as i32, Sy as i32, (Sx + W) as i32, (Sy + H) as i32);
			let Dst = Rect::new(Dx as i32, Dy as i32, (Dx + W) as i32, (Dy + H) as i32);
			Plan { target: Target, src: Src, dst: Dst, bars: bars_around(Target, Dst), tile: None }
		}
		Position::Fit => {
			let (Dw, Dh) = if Mw * Ph <= Mh * Pw {
				(Mw, mul_div_round(Ph, Mw, Pw).clamp(1, Mh))
			} else {
				(mul_div_round(Pw, Mh, Ph).clamp(1, Mw), Mh)
			};
			let (X, Y) = ((Mw - Dw) / 2, (Mh - Dh) / 2);
			let Dst = Rect::new(X as i32, Y as i32, (X + Dw) as i32, (Y + Dh) as i32);
			Plan { target: Target, src: WholeSrc, dst: Dst, bars: bars_around(Target, Dst), tile: None }
		}
		Position::Fill => Plan { target: Target, src: cover_crop(Pw, Ph, Mw, Mh, FILL_TOP), dst: WholeDst, bars: Vec::new(), tile: None },
		Position::Tile => {
			let Origin = |AnchorAt: i32, Pic: i64| -> i32 {
				let R = (AnchorAt as i64).rem_euclid(Pic);
				if R == 0 { 0 } else { (R - Pic) as i32 }
			};
			let Tile = match Anchor {
				TileAnchor::Monitor => (0, 0),
				TileAnchor::VirtualScreen => (Origin(VirtualScreen.left - Monitor.left, Pw), Origin(VirtualScreen.top - Monitor.top, Ph)),
			};
			Plan { target: Target, src: WholeSrc, dst: WholeDst, bars: Vec::new(), tile: Some(Tile) }
		}
		Position::Span => {
			let (Vw, Vh) = (VirtualScreen.width() as i64, VirtualScreen.height() as i64);
			if Vw <= 0 || Vh <= 0 || VirtualScreen.intersect(&Monitor) != Monitor {
				return plan(Position::Fill, Picture, Monitor, VirtualScreen, Anchor);
			}
			let Crop = cover_crop(Pw, Ph, Vw, Vh, SPAN_TOP);
			let (Cw, Ch) = (Crop.width() as i64, Crop.height() as i64);
			let Edge = |Rel: i32, Total: i64, Len: i64, Start: i32| Start + mul_div_round(Rel as i64, Len, Total) as i32;
			let (Rx0, Rx1) = (Monitor.left - VirtualScreen.left, Monitor.right - VirtualScreen.left);
			let (Ry0, Ry1) = (Monitor.top - VirtualScreen.top, Monitor.bottom - VirtualScreen.top);
			let (X0, X1) = (Edge(Rx0, Vw, Cw, Crop.left), Edge(Rx1, Vw, Cw, Crop.left));
			let (Y0, Y1) = (Edge(Ry0, Vh, Ch, Crop.top), Edge(Ry1, Vh, Ch, Crop.top));
			let Src = Rect::new(X0, Y0, X1.max(X0 + 1), Y1.max(Y0 + 1));
			Plan { target: Target, src: Src, dst: WholeDst, bars: Vec::new(), tile: None }
		}
	}

}

pub fn plan_all(Position: Position, Picture: Size, Monitors: &[Rect], Anchor: TileAnchor) -> Vec<Plan> {

	let v = super::geom::virtual_screen(Monitors);
	Monitors.iter().map(|M| plan(Position, Picture, *M, v, Anchor)).collect()

}

#[cfg(test)]
mod tests {
	use super::*;

	const LANDSCAPE: Rect = Rect::new(0, 0, 1920, 1080);
	const PORTRAIT: Rect = Rect::new(-1440, -560, 0, 2000);
	const V: Rect = Rect::new(-1440, -560, 1920, 2000);

	fn one(Position: Position, Pw: u32, Ph: u32, Monitor: Rect) -> Plan {
		plan(Position, Size::new(Pw, Ph), Monitor, Monitor, TileAnchor::VirtualScreen)
	}

	#[test]
	fn dwpos_numbers_and_registry_styles() {

		for (N, P) in [(0, Position::Center), (1, Position::Tile), (2, Position::Stretch), (3, Position::Fit), (4, Position::Fill), (5, Position::Span)] {
			assert_eq!(Position::from_dwpos(N), Some(P));
			assert_eq!(P.to_dwpos(), N);
		}
		assert_eq!(Position::from_dwpos(6), None);
		assert_eq!(Position::from_dwpos(-1), None);
		assert_eq!(Position::from_registry("10", "0"), Some(Position::Fill));
		assert_eq!(Position::from_registry("0", "0"), Some(Position::Center));
		assert_eq!(Position::from_registry("0", "1"), Some(Position::Tile));
		assert_eq!(Position::from_registry("10", "1"), Some(Position::Fill));
		assert_eq!(Position::from_registry("6", "1"), Some(Position::Fit));
		assert_eq!(Position::from_registry("22", "1"), Some(Position::Span));
		assert_eq!(Position::from_registry("2", "1"), Some(Position::Stretch));
		assert_eq!(Position::from_registry("7", "1"), None);
		assert_eq!(Position::from_registry("2", "0"), Some(Position::Stretch));
		assert_eq!(Position::from_registry("6", "0"), Some(Position::Fit));
		assert_eq!(Position::from_registry("22", "0"), Some(Position::Span));
		assert_eq!(Position::from_registry("7", "0"), None);
		assert_eq!(Position::from_registry("", ""), None);

	}

	#[test]
	fn center_a_small_picture_leaves_four_bars() {

		let P = one(Position::Center, 800, 600, LANDSCAPE);
		assert_eq!(P.src, Rect::new(0, 0, 800, 600));
		assert_eq!(P.dst, Rect::new(560, 240, 1360, 840));
		assert_eq!(
			P.bars,
			vec![Rect::new(0, 0, 1920, 240), Rect::new(0, 840, 1920, 1080), Rect::new(0, 240, 560, 840), Rect::new(1360, 240, 1920, 840)]
		);
		assert_eq!(P.scaled_size(), Size::new(800, 600), "centre does not scale");

	}

	#[test]
	fn center_a_large_picture_is_cropped_equally() {

		let P = one(Position::Center, 3000, 2000, LANDSCAPE);
		assert_eq!(P.src, Rect::new(540, 460, 2460, 1540));
		assert_eq!(P.dst, Rect::new(0, 0, 1920, 1080));
		assert!(P.bars.is_empty());
		let Q = one(Position::Center, 3000, 600, LANDSCAPE);
		assert_eq!(Q.src, Rect::new(540, 0, 2460, 600));
		assert_eq!(Q.dst, Rect::new(0, 240, 1920, 840));
		assert_eq!(Q.bars, vec![Rect::new(0, 0, 1920, 240), Rect::new(0, 840, 1920, 1080)]);

	}

	#[test]
	fn center_with_an_odd_difference_puts_the_spare_pixel_right_and_below() {

		let P = one(Position::Center, 100, 100, Rect::new(0, 0, 101, 101));
		assert_eq!(P.dst, Rect::new(0, 0, 100, 100));
		assert_eq!(P.bars, vec![Rect::new(0, 100, 101, 101), Rect::new(100, 0, 101, 100)]);

	}

	#[test]
	fn stretch_uses_everything() {

		let P = one(Position::Stretch, 4000, 3000, LANDSCAPE);
		assert_eq!((P.src, P.dst), (Rect::new(0, 0, 4000, 3000), Rect::new(0, 0, 1920, 1080)));
		assert!(P.bars.is_empty() && P.tile.is_none());

	}

	#[test]
	fn fit_letterboxes_and_pillarboxes() {

		let P = one(Position::Fit, 4000, 3000, LANDSCAPE);
		assert_eq!(P.src, Rect::new(0, 0, 4000, 3000));
		assert_eq!(P.dst, Rect::new(240, 0, 1680, 1080));
		assert_eq!(P.bars, vec![Rect::new(0, 0, 240, 1080), Rect::new(1680, 0, 1920, 1080)]);
		let Q = one(Position::Fit, 3000, 1000, LANDSCAPE);
		assert_eq!(Q.dst, Rect::new(0, 220, 1920, 860));
		assert_eq!(Q.bars, vec![Rect::new(0, 0, 1920, 220), Rect::new(0, 860, 1920, 1080)]);
		let R = one(Position::Fit, 100, 100, Rect::new(0, 0, 200, 100));
		assert_eq!(R.dst, Rect::new(50, 0, 150, 100));
		let S = one(Position::Fit, 1920, 1080, LANDSCAPE);
		assert_eq!(S.dst, Rect::new(0, 0, 1920, 1080));
		assert!(S.bars.is_empty());

	}

	#[test]
	fn fill_crops_the_overflow() {

		let P = one(Position::Fill, 4000, 3000, LANDSCAPE);
		assert_eq!(P.src, Rect::new(0, 250, 4000, 2500));
		assert_eq!(P.dst, Rect::new(0, 0, 1920, 1080));
		let U = plan(Position::Fill, Size::new(6016, 6016), Rect::new(0, 0, 2560, 1440), Rect::new(0, 0, 2560, 1440), TileAnchor::VirtualScreen);
		assert_eq!(U.src, Rect::new(0, 877, 6016, 4261));
		assert_eq!((U.src.top as f64 * 2560.0 / 6016.0).round() as i32, 373);
		let Q = one(Position::Fill, 4000, 3000, PORTRAIT);
		assert_eq!(Q.src, Rect::new(1156, 0, 2844, 3000));
		assert_eq!(Q.target, Size::new(1440, 2560));
		let R = one(Position::Fill, 1920, 1080, LANDSCAPE);
		assert_eq!(R.src, Rect::new(0, 0, 1920, 1080));

	}

	#[test]
	fn tile_origin_follows_the_virtual_screen_or_the_monitor() {

		let Pic = Size::new(100, 100);
		let A = plan(Position::Tile, Pic, LANDSCAPE, V, TileAnchor::VirtualScreen);
		assert_eq!(A.tile, Some((-40, -60)));
		assert_eq!(A.src, Rect::new(0, 0, 100, 100));
		assert_eq!(A.dst, Rect::new(0, 0, 1920, 1080));
		let B = plan(Position::Tile, Pic, PORTRAIT, V, TileAnchor::VirtualScreen);
		assert_eq!(B.tile, Some((0, 0)));
		let C = plan(Position::Tile, Pic, LANDSCAPE, V, TileAnchor::Monitor);
		assert_eq!(C.tile, Some((0, 0)));
		for Left in [-1441, -1440, -7, 0, 99, 100, 101] {
			let M = Rect::new(Left, 0, Left + 500, 500);
			let v = Rect::new(-1440, 0, 1000, 500);
			let (Ox, _) = plan(Position::Tile, Pic, M, v, TileAnchor::VirtualScreen).tile.unwrap();
			assert!((-99..=0).contains(&Ox), "{Left}: {Ox}");
			assert_eq!((M.left + Ox - v.left).rem_euclid(100), 0, "tile edges line up with the virtual screen: {Left}");
		}

	}

	#[test]
	fn span_cuts_each_monitor_out_of_one_picture() {

		let Pic = Size::new(6720, 5120);
		let Land = plan(Position::Span, Pic, LANDSCAPE, V, TileAnchor::VirtualScreen);
		assert_eq!(Land.src, Rect::new(2880, 1120, 6720, 3280));
		assert_eq!(Land.src.size(), Size::new(3840, 2160));
		assert_eq!(Land.dst, Rect::new(0, 0, 1920, 1080));
		let Port = plan(Position::Span, Pic, PORTRAIT, V, TileAnchor::VirtualScreen);
		assert_eq!(Port.src, Rect::new(0, 0, 2880, 5120));
		assert_eq!(Port.dst, Rect::new(0, 0, 1440, 2560));
		assert_eq!(Port.src.right, Land.src.left);

	}

	#[test]
	fn span_of_a_wide_picture_crops_the_middle_first() {

		let Pic = Size::new(8000, 2560);
		let Port = plan(Position::Span, Pic, PORTRAIT, V, TileAnchor::VirtualScreen);
		let Land = plan(Position::Span, Pic, LANDSCAPE, V, TileAnchor::VirtualScreen);
		assert_eq!(Port.src, Rect::new(2320, 0, 3760, 2560));
		assert_eq!(Land.src, Rect::new(3760, 560, 5680, 1640));

	}

	#[test]
	fn span_on_a_single_monitor_is_fill() {

		let Pic = Size::new(4000, 3000);
		let S = plan(Position::Span, Pic, LANDSCAPE, LANDSCAPE, TileAnchor::VirtualScreen);
		let F = plan(Position::Fill, Pic, LANDSCAPE, LANDSCAPE, TileAnchor::VirtualScreen);
		assert_eq!(S, F);

	}

	#[test]
	fn plan_all_shares_the_virtual_screen() {

		let Ps = plan_all(Position::Span, Size::new(6720, 5120), &[LANDSCAPE, PORTRAIT], TileAnchor::VirtualScreen);
		assert_eq!(Ps[0].src, Rect::new(2880, 1120, 6720, 3280));
		assert_eq!(Ps[1].src, Rect::new(0, 0, 2880, 5120));

	}

	#[test]
	fn no_picture_or_no_monitor_is_a_solid_colour() {

		let P = one(Position::Fill, 0, 0, LANDSCAPE);
		assert!(!P.has_picture());
		assert_eq!(P.bars, vec![Rect::new(0, 0, 1920, 1080)]);
		let Q = plan(Position::Fill, Size::new(10, 10), Rect::default(), V, TileAnchor::Monitor);
		assert!(Q.bars.is_empty() && !Q.has_picture());
		for Pos in [Position::Center, Position::Tile, Position::Stretch, Position::Fit, Position::Fill, Position::Span] {
			let P = plan(Pos, Size::new(1, 1), LANDSCAPE, V, TileAnchor::VirtualScreen);
			assert!(P.has_picture(), "{Pos:?}");
		}

	}
}
