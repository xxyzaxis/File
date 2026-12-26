use super::layout::Rect;

pub const EDGE_SLACK: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoundRect {
	pub rect: Rect,
	pub radius: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
	Round(RoundRect),
	Rect(Rect),
}

pub fn parts(Glass: [f32; 4], Radius: f32, Icons: &[[f32; 4]], WindowW: i32, WindowH: i32) -> Vec<Part> {

	let Window = Rect::new(0, 0, WindowW.max(0), WindowH.max(0));
	let Grown = |R: [f32; 4]| -> Option<Rect> {
		if !R.iter().all(|V| V.is_finite()) || R[2] <= 0.0 || R[3] <= 0.0 {
			return None;
		}
		let G = Rect::new(
			R[0].floor() as i32 - EDGE_SLACK,
			R[1].floor() as i32 - EDGE_SLACK,
			(R[0] + R[2]).ceil() as i32 + EDGE_SLACK,
			(R[1] + R[3]).ceil() as i32 + EDGE_SLACK,
		);
		let C = Rect::new(G.left.max(Window.left), G.top.max(Window.top), G.right.min(Window.right), G.bottom.min(Window.bottom));
		(C.width() > 0 && C.height() > 0).then_some(C)
	};
	let mut Out = Vec::with_capacity(1 + Icons.len());
	if let Some(R) = Grown(Glass) {
		let Max = (R.width().min(R.height()) / 2).max(0);
		let Radius = if Radius.is_finite() { (Radius.max(0.0).round() as i32 + EDGE_SLACK).min(Max) } else { 0 };
		Out.push(Part::Round(RoundRect { rect: R, radius: Radius }));
	}
	Out.extend(Icons.iter().filter_map(|&I| Grown(I)).map(Part::Rect));
	Out

}

pub fn takes_pointer(Parts: &[Part], X: i32, Y: i32) -> bool {
	Parts.iter().any(|P| match P {
		Part::Rect(R) => R.contains(X, Y),
		Part::Round(Rr) => {
			let R = Rr.rect;
			if !R.contains(X, Y) {
				return false;
			}
			let K = Rr.radius;
			let (Px, Py) = (X as f32 + 0.5, Y as f32 + 0.5);
			let Cx = if Px < (R.left + K) as f32 { Some((R.left + K) as f32) } else if Px > (R.right - K) as f32 { Some((R.right - K) as f32) } else { None };
			let Cy = if Py < (R.top + K) as f32 { Some((R.top + K) as f32) } else if Py > (R.bottom - K) as f32 { Some((R.bottom - K) as f32) } else { None };
			match (Cx, Cy) {
				(Some(Cx), Some(Cy)) => (Px - Cx).powi(2) + (Py - Cy).powi(2) <= (K as f32).powi(2),
				_ => true,
			}
		}
	})
}

pub fn bounds(Parts: &[Part]) -> Option<Rect> {
	Parts
		.iter()
		.map(|P| match P {
			Part::Rect(R) => *R,
			Part::Round(Rr) => Rr.rect,
		})
		.reduce(|a, B| Rect::new(a.left.min(B.left), a.top.min(B.top), a.right.max(B.right), a.bottom.max(B.bottom)))
}

pub fn set_region(Hwnd: isize, Parts: &[Part]) -> bool {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, HRGN, OffsetRgn, RGN_OR, SetWindowRgn};
	let (Dx, Dy) = client_origin_in_window(Hwnd);
	unsafe {
		let mut Acc: Option<HRGN> = None;
		for P in Parts {
			let Piece = match P {
				Part::Rect(R) => CreateRectRgn(R.left, R.top, R.right, R.bottom),
				Part::Round(Rr) => CreateRoundRectRgn(Rr.rect.left, Rr.rect.top, Rr.rect.right + 1, Rr.rect.bottom + 1, Rr.radius * 2, Rr.radius * 2),
			};
			if Piece.is_invalid() {
				continue;
			}
			match Acc {
				None => Acc = Some(Piece),
				Some(a) => {
					CombineRgn(Some(a), Some(a), Some(Piece), RGN_OR);
					let _ = DeleteObject(Piece.into());
				}
			}
		}
		let Region = match Acc {
			Some(R) => R,
			None => CreateRectRgn(0, 0, 0, 0),
		};
		if Dx != 0 || Dy != 0 {
			OffsetRgn(Region, Dx, Dy);
		}
		if SetWindowRgn(HWND(Hwnd as *mut _), Some(Region), false) == 0 {
			let _ = DeleteObject(Region.into());
			return false;
		}
		true
	}

}

pub fn client_origin_in_window(Hwnd: isize) -> (i32, i32) {

	use windows::Win32::Foundation::{HWND, POINT, RECT};
	use windows::Win32::Graphics::Gdi::ClientToScreen;
	use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
	let H = HWND(Hwnd as *mut _);
	let mut Wr = RECT::default();
	let mut Pt = POINT::default();
	unsafe {
		if GetWindowRect(H, &mut Wr).is_err() || !ClientToScreen(H, &mut Pt).as_bool() {
			return (0, 0);
		}
	}
	(Pt.x - Wr.left, Pt.y - Wr.top)

}

#[cfg(test)]
mod tests {
	use super::*;

	const GLASS: [f32; 4] = [68.0, 28.0, 720.0, 72.0];

	#[test]
	fn the_glass_alone_is_a_rounded_rectangle_a_pixel_larger_than_it() {

		let P = parts(GLASS, 24.0, &[], 856, 128);
		assert_eq!(P, vec![Part::Round(RoundRect { rect: Rect::new(67, 27, 789, 101), radius: 25 })]);
		for (X, Y) in [(60, 60), (400, 10), (400, 110), (400, 127), (0, 0), (855, 127), (855, 0)] {
			assert!(!takes_pointer(&P, X, Y), "({X}, {Y}) is margin");
		}
		for (X, Y) in [(400, 60), (68, 64), (787, 64), (400, 28), (400, 99)] {
			assert!(takes_pointer(&P, X, Y), "({X}, {Y}) is glass");
		}
		assert!(!takes_pointer(&P, 68, 28));
		assert!(!takes_pointer(&P, 787, 99));
		assert!(takes_pointer(&P, 68 + 24, 28 + 1));

	}

	#[test]
	fn an_icon_standing_out_of_the_glass_takes_the_pointer_over_its_box() {

		let Icon = [300.0, 20.0, 68.0, 68.0];
		let P = parts(GLASS, 24.0, &[Icon], 856, 128);
		assert_eq!(P.len(), 2);
		assert!(takes_pointer(&P, 330, 22), "over the glass's top edge, on the icon");
		assert!(takes_pointer(&P, 300, 20) && takes_pointer(&P, 367, 87));
		assert!(!takes_pointer(&P, 330, 17), "above the icon: the margin");
		assert!(!takes_pointer(&P, 290, 22), "beside the icon, above the glass: the margin");
		assert!(!takes_pointer(&P, 372, 22));
		assert!(takes_pointer(&P, 380, 40));
		assert_eq!(bounds(&P), Some(Rect::new(67, 19, 789, 101)));

	}

	#[test]
	fn the_margin_stays_open_at_every_moment_of_the_growth() {
		for Step in 0..=20 {
			let Grow = Step as f32 / 20.0;
			let Size = 44.0 + 24.2 * Grow;
			let Icon = [300.0, 100.0 - 12.0 - Size, Size, Size];
			let P = parts(GLASS, 24.0, &[Icon], 856, 128);
			for Y in 0..128 {
				for X in 0..856 {
					let InGlassBbox = (66..=789).contains(&X) && (26..=101).contains(&Y);
					let InIcon = (X as f32) >= Icon[0] - 2.0 && (X as f32) <= Icon[0] + Icon[2] + 2.0 && (Y as f32) >= Icon[1] - 2.0 && (Y as f32) <= Icon[1] + Icon[3] + 2.0;
					if takes_pointer(&P, X, Y) {
						assert!(InGlassBbox || InIcon, "({X}, {Y}) takes the pointer but is margin (growth {Grow})");
					}
				}
			}
			assert!(takes_pointer(&P, (Icon[0] + 1.0) as i32, (Icon[1] + 1.0) as i32), "the top left of the icon (growth {Grow})");
			assert!(takes_pointer(&P, (Icon[0] + Icon[2] - 2.0) as i32, (Icon[1] + 1.0) as i32), "the top right of the icon (growth {Grow})");
		}
	}

	#[test]
	fn pieces_are_cut_to_the_window_and_bad_ones_dropped() {

		let P = parts([-10.0, -10.0, 50.0, 50.0], 8.0, &[], 100, 100);
		match P[0] {
			Part::Round(R) => assert_eq!((R.rect.left, R.rect.top, R.rect.right, R.rect.bottom), (0, 0, 41, 41)),
			_ => panic!("a rounded piece"),
		}
		assert!(parts([0.0, 0.0, 0.0, 10.0], 8.0, &[], 100, 100).is_empty());
		assert!(parts([f32::NAN, 0.0, 10.0, 10.0], 8.0, &[[0.0, 0.0, f32::INFINITY, 4.0], [5.0, 5.0, -3.0, 3.0], [500.0, 500.0, 10.0, 10.0]], 100, 100).is_empty());
		assert!(parts(GLASS, 24.0, &[], 0, 0).is_empty());
		assert_eq!(bounds(&[]), None);
		assert!(!takes_pointer(&[], 5, 5));
		let Capsule = parts([0.0, 0.0, 100.0, 40.0], 90.0, &[], 200, 200);
		assert!(matches!(Capsule[0], Part::Round(RoundRect { radius: 20, .. })), "{Capsule:?}");
		let Square = parts([10.0, 10.0, 100.0, 40.0], f32::NAN, &[], 200, 200);
		assert!(matches!(Square[0], Part::Round(RoundRect { radius: 0, .. })));
		assert!(takes_pointer(&Square, 9, 9), "no rounding: the corner is taken");

	}

	#[test]
	fn a_side_island_in_a_small_window_is_all_glass_but_its_margin() {

		let P = parts([12.0, 28.0, 330.0, 48.0], 24.0, &[], 370, 104);
		assert!(takes_pointer(&P, 12 + 24, 28 + 24), "the middle of the left end");
		assert!(!takes_pointer(&P, 12, 28), "the capsule's corner");
		assert!(!takes_pointer(&P, 5, 52), "left of the glass, in the margin");
		assert!(!takes_pointer(&P, 100, 90), "below it");
		assert!(takes_pointer(&P, 100, 52));

	}

	#[test]
	fn a_non_window_is_refused_without_a_crash() {

		assert!(!set_region(0, &parts(GLASS, 24.0, &[], 856, 128)));
		assert!(!set_region(0, &[]));

	}
}
