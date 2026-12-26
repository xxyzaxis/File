#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
	pub x: f32,
	pub y: f32,
	pub w: f32,
	pub h: f32,
}

fn round1(V: f32) -> f32 {
	(V * 10.0).round() / 10.0
}

pub fn fit(Preferred: (f32, f32), Work: Rect, Ratio: f32) -> (f32, f32) {

	let (W, H) = (Preferred.0.max(1.0), Preferred.1.max(1.0));
	let S = (Work.w * Ratio / W).min(Work.h * Ratio / H).min(1.0);
	(round1(W * S), round1(H * S))

}

pub fn first_rect(Size: (f32, f32), Work: Rect) -> Rect {
	clamp(Rect { x: Work.x + (Work.w - Size.0) / 2.0, y: Work.y + (Work.h - Size.1) / 2.0, w: Size.0, h: Size.1 }, Work)
}

pub fn outer_for_client(Client: (f32, f32), OldOuter: Rect, OldClient: (f32, f32)) -> (f32, f32) {

	let Frame = ((OldOuter.w - OldClient.0).clamp(0.0, 64.0), (OldOuter.h - OldClient.1).clamp(0.0, 64.0));
	(Client.0 + Frame.0, Client.1 + Frame.1)

}

pub fn relocate(Old: Rect, NewSize: (f32, f32), Work: Rect) -> Rect {

	let (W, H) = NewSize;
	let (Cx, Cy) = (Old.x + Old.w / 2.0, Old.y + Old.h / 2.0);
	let mut R = Rect { x: Cx - W / 2.0, y: Cy - H / 2.0, w: W, h: H };
	let (Sx, Sy) = (Work.w * 0.10f32, Work.h * 0.10f32);
	let (Left, Right) = (Old.x - Work.x, Work.x + Work.w - (Old.x + Old.w));
	let (Top, Bottom) = (Old.y - Work.y, Work.y + Work.h - (Old.y + Old.h));

	if Left < Sx && Left + 24.0f32 < Right {
		R.x = Work.x;
	} else if Right < Sx && Right + 24.0f32 < Left {
		R.x = Work.x + Work.w - W;
	}
	if Top < Sy && Top + 24.0f32 < Bottom {
		R.y = Work.y;
	} else if Bottom < Sy && Bottom + 24.0f32 < Top {
		R.y = Work.y + Work.h - H;
	}
	clamp(R, Work)

}

fn clamp(mut R: Rect, Work: Rect) -> Rect {

	R.x = R.x.min(Work.x + Work.w - R.w).max(Work.x);
	R.y = R.y.min(Work.y + Work.h - R.h).max(Work.y);
	R

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_next_picture_gets_its_client_size_and_the_frame_stays() {

		let Old = Rect { x: 100.0, y: 100.0, w: 2064.0, h: 307.0 };
		assert_eq!(outer_for_client((1000.0, 700.0), Old, (2048.0, 299.0)), (1016.0, 708.0));
		assert_eq!(outer_for_client((1000.0, 700.0), Old, (2100.0, 320.0)), (1000.0, 700.0));

	}

	fn rect(X: f32, Y: f32, W: f32, H: f32) -> Rect {
		Rect { x: X, y: Y, w: W, h: H }
	}

	#[test] fn fits_to_80_percent() { assert_eq!(fit((3840., 2160.), rect(0.,0.,1920.,1040.), 0.8), (1479.1, 832.0)); }
	#[test] fn small_stays_small() { assert_eq!(fit((400., 300.), rect(0.,0.,1920.,1040.), 0.8), (400., 300.)); }
	#[test] fn centered_first() { assert_eq!(first_rect((800., 600.), rect(0.,0.,1920.,1040.)), rect(560., 220., 800., 600.)); }
	#[test] fn keeps_center() { assert_eq!(relocate(rect(500.,200.,800.,600.), (400.,300.), rect(0.,0.,1920.,1040.)), rect(700.,350.,400.,300.)); }
	#[test] fn snaps_to_right_edge() { let R = relocate(rect(1100.,200.,800.,600.), (1000.,600.), rect(0.,0.,1920.,1040.)); assert_eq!(R.x + R.w, 1920.); }
	#[test] fn a_centred_tall_window_stays_centred() {

		let Work = rect(0., 0., 1920., 1040.);
		let R = relocate(rect(700., 102., 520., 834.), (700., 834.), Work);
		assert_eq!(R, rect(610., 102., 700., 834.));

	}
	#[test] fn a_window_put_at_the_top_stays_there() {

		let R = relocate(rect(500., 30., 800., 600.), (400., 300.), rect(0., 0., 1920., 1040.));
		assert_eq!(R.y, 0.);

	}
	#[test] fn clamps_inside() { let R = relocate(rect(1800.,900.,100.,100.), (900.,700.), rect(0.,0.,1920.,1040.)); assert!(R.x >= 0. && R.y >= 0. && R.x + R.w <= 1920. && R.y + R.h <= 1040.); }
}
