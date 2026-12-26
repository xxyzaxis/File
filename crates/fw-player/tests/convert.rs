use fw_player::{Frame, to_bgra};

fn px(B: &[u8], W: u32, X: u32, Y: u32) -> (u8, u8, u8, u8) {

	let I = ((Y * W + X) * 4) as usize;
	(B[I + 2], B[I + 1], B[I], B[I + 3])

}

#[test]
fn gray_limited_bt709() {

	let B = to_bgra(&Frame::yuv420_solid(16, 16, 126, 128, 128), 8, 8);
	assert_eq!(B.len(), 8 * 8 * 4);
	let (R, G, Bl, A) = px(&B, 8, 3, 3);
	assert!((R as i32 - 128).abs() <= 1 && R == G && G == Bl && A == 255, "{R} {G} {Bl}");

}

#[test]
fn red_limited_bt709() {

	let B = to_bgra(&Frame::yuv420_solid(16, 16, 63, 102, 240), 16, 16);
	let (R, G, Bl, _) = px(&B, 16, 5, 5);
	assert!(R >= 250 && G <= 6 && Bl <= 6, "{R} {G} {Bl}");

}

#[test]
fn ten_bit_white() {

	let F = Frame::yuv420_solid_16(16, 16, 10, 940, 512, 512);
	let (R, G, B, _) = px(&to_bgra(&F, 4, 4), 4, 1, 1);
	assert!(R >= 253 && G >= 253 && B >= 253, "{R} {G} {B}");

}

#[test]
fn decoded_frame_scales() {

	let Path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/h264.mp4");
	let M = fw_player::open(&Path).unwrap();
	let F = M.frame_at(0.2).unwrap();
	let B = to_bgra(&F, 80, 45);
	assert_eq!(B.len(), 80 * 45 * 4);
	let First = px(&B, 80, 0, 0);
	assert!((0..45).step_by(5).any(|y| (0..80).step_by(5).any(|x| px(&B, 80, x, y) != First)));

}
