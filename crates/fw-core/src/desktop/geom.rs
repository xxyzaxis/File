use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Rect {
	pub left: i32,
	pub top: i32,
	pub right: i32,
	pub bottom: i32,
}

impl Rect {
	pub const fn new(Left: i32, Top: i32, Right: i32, Bottom: i32) -> Self {
		Self { left: Left, top: Top, right: Right, bottom: Bottom }
	}
	pub const fn from_size(Left: i32, Top: i32, W: u32, H: u32) -> Self {
		Self { left: Left, top: Top, right: Left + W as i32, bottom: Top + H as i32 }
	}
	pub const fn width(&self) -> i32 {
		self.right - self.left
	}
	pub const fn height(&self) -> i32 {
		self.bottom - self.top
	}
	pub const fn is_empty(&self) -> bool {
		self.right <= self.left || self.bottom <= self.top
	}
	pub fn size(&self) -> Size {
		Size { w: self.width().max(0) as u32, h: self.height().max(0) as u32 }
	}
	pub fn area(&self) -> i64 {
		if self.is_empty() { 0 } else { self.width() as i64 * self.height() as i64 }
	}
	pub const fn offset(&self, Dx: i32, Dy: i32) -> Self {
		Self { left: self.left + Dx, top: self.top + Dy, right: self.right + Dx, bottom: self.bottom + Dy }
	}
	pub fn union(&self, O: &Rect) -> Rect {

		if self.is_empty() {
			return *O;
		}
		if O.is_empty() {
			return *self;
		}
		Rect { left: self.left.min(O.left), top: self.top.min(O.top), right: self.right.max(O.right), bottom: self.bottom.max(O.bottom) }

	}
	pub fn intersect(&self, O: &Rect) -> Rect {

		let r = Rect { left: self.left.max(O.left), top: self.top.max(O.top), right: self.right.min(O.right), bottom: self.bottom.min(O.bottom) };
		if r.is_empty() { Rect::default() } else { r }

	}
	pub const fn contains(&self, X: i32, Y: i32) -> bool {
		X >= self.left && X < self.right && Y >= self.top && Y < self.bottom
	}
}

pub fn virtual_screen(Monitors: &[Rect]) -> Rect {
	Monitors.iter().fold(Rect::default(), |Acc, r| Acc.union(r))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Size {
	pub w: u32,
	pub h: u32,
}

impl Size {
	pub const fn new(W: u32, H: u32) -> Self {
		Self { w: W, h: H }
	}
	pub const fn is_empty(&self) -> bool {
		self.w == 0 || self.h == 0
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
	pub const fn from_colorref(C: u32) -> Self {
		Rgb((C & 0xFF) as u8, ((C >> 8) & 0xFF) as u8, ((C >> 16) & 0xFF) as u8)
	}
	pub const fn to_colorref(self) -> u32 {
		self.0 as u32 | (self.1 as u32) << 8 | (self.2 as u32) << 16
	}
	pub fn parse_triple(S: &str) -> Option<Self> {

		let mut It = S.split_whitespace();
		let mut Next = || It.next()?.parse::<u8>().ok();
		let (r, G, b) = (Next()?, Next()?, Next()?);
		if It.next().is_some() {
			return None;
		}
		Some(Rgb(r, G, b))

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rect_basics_with_negative_origin() {

		let Portrait = Rect::new(-1440, -560, 0, 2000);
		let Landscape = Rect::new(0, 0, 1920, 1080);
		let V = virtual_screen(&[Landscape, Portrait]);
		assert_eq!(V, Rect::new(-1440, -560, 1920, 2000));
		assert_eq!((V.width(), V.height()), (3360, 2560));
		assert!(V.contains(-1440, -560) && !V.contains(1920, 0));
		assert_eq!(Portrait.intersect(&Landscape), Rect::default(), "touching edges do not overlap");
		assert_eq!(Landscape.offset(-1440, -560), Rect::new(-1440, -560, 480, 520));
		assert_eq!(Rect::default().union(&Landscape), Landscape);
		assert_eq!(Landscape.area(), 1920 * 1080);

	}

	#[test]
	fn colour_parsing() {

		assert_eq!(Rgb::parse_triple("195 0 82"), Some(Rgb(195, 0, 82)));
		assert_eq!(Rgb::parse_triple("  0   0  0 "), Some(Rgb(0, 0, 0)));
		for Bad in ["", "1 2", "1 2 3 4", "256 0 0", "-1 0 0", "a b c", "1,2,3"] {
			assert_eq!(Rgb::parse_triple(Bad), None, "{Bad:?}");
		}
		assert_eq!(Rgb::from_colorref(0x0052_00C3), Rgb(195, 0, 82));
		assert_eq!(Rgb(195, 0, 82).to_colorref(), 0x0052_00C3);

	}
}
