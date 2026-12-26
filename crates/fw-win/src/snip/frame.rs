use fw_core::desktop::geom::Rect;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
	pub width: u32,
	pub height: u32,
	pub bgra: Vec<u8>,
}

impl Frame {
	pub fn filled(Width: u32, Height: u32, Bgra: [u8; 4]) -> Frame {

		let mut V = Vec::with_capacity(Width as usize * Height as usize * 4);
		for _ in 0..Width as usize * Height as usize {
			V.extend_from_slice(&Bgra);
		}
		Frame { width: Width, height: Height, bgra: V }

	}

	pub fn is_consistent(&self) -> bool {
		self.bgra.len() == self.width as usize * self.height as usize * 4 && self.width > 0 && self.height > 0
	}

	pub fn pixel(&self, X: u32, Y: u32) -> [u8; 4] {

		let I = (Y as usize * self.width as usize + X as usize) * 4;
		[self.bgra[I], self.bgra[I + 1], self.bgra[I + 2], self.bgra[I + 3]]

	}
}

#[derive(Clone, Debug, Default)]
pub struct Shot {
	pub parts: Vec<(Rect, Frame)>,
}

#[derive(Clone, Copy, Debug)]
pub struct Part<'a> {
	pub rect: Rect,
	pub width: u32,
	pub height: u32,
	pub bgra: &'a [u8],
}

impl Part<'_> {
	fn is_consistent(&self) -> bool {
		self.width > 0
			&& self.height > 0
			&& self.bgra.len() == self.width as usize * self.height as usize * 4
			&& self.width as i32 == self.rect.width()
			&& self.height as i32 == self.rect.height()
	}
}

pub fn crop_parts(Parts: &[Part<'_>], Region: Rect) -> Option<Frame> {

	if Region.is_empty() || Parts.iter().any(|P| !P.is_consistent()) {
		return None;
	}
	let W = Region.width() as usize;
	let mut Out = Frame::filled(Region.width() as u32, Region.height() as u32, [0, 0, 0, 255]);
	for P in Parts {
		let Cut = P.rect.intersect(&Region);
		if Cut.is_empty() {
			continue;
		}
		let Run = Cut.width() as usize * 4;
		for Y in Cut.top..Cut.bottom {
			let Src = ((Y - P.rect.top) as usize * P.width as usize + (Cut.left - P.rect.left) as usize) * 4;
			let Dst = ((Y - Region.top) as usize * W + (Cut.left - Region.left) as usize) * 4;
			Out.bgra[Dst..Dst + Run].copy_from_slice(&P.bgra[Src..Src + Run]);
		}
	}
	Some(Out)

}

impl Shot {
	pub fn crop(&self, Region: Rect) -> Option<Frame> {

		let Parts: Vec<Part<'_>> = self.parts.iter().map(|(rect, F)| Part { rect: *rect, width: F.width, height: F.height, bgra: &F.bgra }).collect();
		crop_parts(&Parts, Region)

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn marked(W: u32, H: u32, Tag: u8) -> Frame {

		let mut V = Vec::new();
		for Y in 0..H {
			for X in 0..W {
				V.extend_from_slice(&[X as u8, Y as u8, Tag, 255]);
			}
		}
		Frame { width: W, height: H, bgra: V }

	}

	fn two() -> Shot {
		Shot { parts: vec![(Rect::new(0, 0, 200, 100), marked(200, 100, 1)), (Rect::new(-120, -50, 0, 250), marked(120, 300, 2))] }
	}

	#[test]
	fn a_region_inside_one_monitor_is_copied_pixel_for_pixel() {

		let S = two();
		let F = S.crop(Rect::new(10, 20, 60, 50)).unwrap();
		assert_eq!((F.width, F.height), (50, 30));
		assert_eq!(F.pixel(0, 0), [10, 20, 1, 255]);
		assert_eq!(F.pixel(49, 29), [59, 49, 1, 255]);

	}

	#[test]
	fn a_region_across_two_monitors_takes_each_part_from_its_own_picture() {

		let S = two();
		let F = S.crop(Rect::new(-20, 0, 30, 40)).unwrap();
		assert_eq!((F.width, F.height), (50, 40));
		assert_eq!(F.pixel(0, 0), [100, 50, 2, 255]);
		assert_eq!(F.pixel(19, 39), [119, 89, 2, 255]);
		assert_eq!(F.pixel(20, 0), [0, 0, 1, 255], "the primary's first column");
		assert_eq!(F.pixel(49, 39), [29, 39, 1, 255]);

	}

	#[test]
	fn the_corner_no_monitor_covers_is_opaque_black_and_the_sizes_are_in_device_pixels() {

		let S = two();
		let F = S.crop(Rect::new(-10, 90, 20, 130)).unwrap();
		assert_eq!((F.width, F.height), (30, 40));
		assert_eq!(F.pixel(0, 0), [110, 140, 2, 255], "left monitor, still on it");
		assert_eq!(F.pixel(10, 5), [0, 95, 1, 255], "the primary, its last rows");
		assert_eq!(F.pixel(10, 20), [0, 0, 0, 255], "below the primary: black");
		assert_eq!(F.pixel(29, 39), [0, 0, 0, 255]);

	}

	#[test]
	fn a_region_the_picture_cannot_fill_is_refused() {

		let S = two();
		assert_eq!(S.crop(Rect::new(5, 5, 5, 50)), None, "empty");
		let Broken = Shot { parts: vec![(Rect::new(0, 0, 10, 10), marked(9, 10, 0))] };
		assert_eq!(Broken.crop(Rect::new(0, 0, 5, 5)), None, "a frame that is not the size of its rectangle");
		let Short = Shot { parts: vec![(Rect::new(0, 0, 2, 2), Frame { width: 2, height: 2, bgra: vec![0; 15] })] };
		assert_eq!(Short.crop(Rect::new(0, 0, 1, 1)), None);

	}

	#[test]
	fn a_whole_monitor_is_its_frame() {

		let S = two();
		assert_eq!(S.crop(Rect::new(0, 0, 200, 100)).unwrap(), marked(200, 100, 1));

	}
}
