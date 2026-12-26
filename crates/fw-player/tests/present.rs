use fw_player::{Frame, render_offscreen};

fn px(Rgba: &[u8], W: u32, X: u32, Y: u32) -> (u8, u8, u8) {

	let I = ((Y * W + X) * 4) as usize;
	(Rgba[I], Rgba[I + 1], Rgba[I + 2])

}

#[test]
fn converts_bt709_limited_gray() {

	let F = Frame::yuv420_solid(16, 16, 126, 128, 128);
	let Rgba = render_offscreen(&F, 16, 16).unwrap();
	let (R, G, B) = px(&Rgba, 16, 0, 0);
	assert!((R as i32 - 128).abs() <= 2 && R == G && G == B, "{R} {G} {B}");

}

#[test]
fn converts_bt709_limited_red() {

	let F = Frame::yuv420_solid(16, 16, 63, 102, 240);
	let Rgba = render_offscreen(&F, 16, 16).unwrap();
	let (R, G, B) = px(&Rgba, 16, 8, 8);
	assert!(R >= 250 && G <= 6 && B <= 6, "{R} {G} {B}");

}

#[test]
fn letterboxes_with_black() {

	let F = Frame::yuv420_solid(16, 16, 235, 128, 128);
	let Rgba = render_offscreen(&F, 32, 16).unwrap();
	assert_eq!(px(&Rgba, 32, 1, 8), (0, 0, 0));
	assert_eq!(px(&Rgba, 32, 30, 8), (0, 0, 0));
	let (R, G, B) = px(&Rgba, 32, 16, 8);
	assert!(R >= 250 && G >= 250 && B >= 250);

}

#[test]
fn decoded_frame_renders() {

	let Path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/h264.mp4");
	let M = fw_player::open(&Path).unwrap();
	let F = M.frame_at(0.2).unwrap();
	let Rgba = render_offscreen(&F, 160, 90).unwrap();
	assert_eq!(Rgba.len(), 160 * 90 * 4);
	let First = px(&Rgba, 160, 0, 0);
	assert!((0..90).step_by(10).any(|y| (0..160).step_by(10).any(|x| px(&Rgba, 160, x, y) != First)));

}
