use super::gpu::{self, Cb, Geometry, Look, Region, Renderer, Source, prep, region_pad, region_size};
use super::*;

pub(super) fn picture(W: u32, H: u32, F: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {

	let mut V = Vec::with_capacity((W * H * 4) as usize);
	for Y in 0..H {
		for X in 0..W {
			let [R, G, B] = F(X, Y);
			V.extend_from_slice(&[B, G, R, 255]);
		}
	}
	V

}

pub(super) fn px(Img: &[u8], W: u32, X: u32, Y: u32) -> [u8; 4] {

	let I = ((Y * W + X) * 4) as usize;
	[Img[I], Img[I + 1], Img[I + 2], Img[I + 3]]

}

pub(super) fn expected_centre(Grey: u8, look: &Look) -> [f32; 3] {

	let G = Grey as f32 / 255.0;
	let C = (G * (look.lum * look.contrast) + 0.5 * (1.0 - look.contrast)).clamp(0.0, 1.0);
	let T = look.tint;
	[0, 1, 2].map(|I| (C + (T[I] - C) * T[3]) * 255.0)

}

pub(super) fn render_with(Src: &[u8], Sw: u32, Sh: u32, Rect: (i32, i32, u32, u32), Radius: f32, look: &Look, ForceWarp: bool) -> Result<Vec<u8>, String> {

	let Geo = Geometry { w: Rect.2, h: Rect.3, origin: (Rect.0, Rect.1), scale: 1.0, radius_px: Radius, cut_corners: true, shape: None, shadow: None, notch_ear: None };
	with_renderer(ForceWarp, |R| unsafe { gpu::render_on(R, Src, Sw, Sh, &Geo, look) })

}

struct Shared(Renderer);
unsafe impl Send for Shared {}
static RENDERERS: [std::sync::Mutex<Option<Shared>>; 2] = [std::sync::Mutex::new(None), std::sync::Mutex::new(None)];

pub(super) fn with_renderer<T>(ForceWarp: bool, F: impl FnOnce(&Renderer) -> T) -> T {

	let _quiet = crate::TEST_QUIET.lock().unwrap_or_else(|P| P.into_inner());
	let mut Slot = RENDERERS[ForceWarp as usize].lock().unwrap_or_else(|P| P.into_inner());
	let shared = Slot.get_or_insert_with(|| Shared(unsafe { gpu::offscreen_renderer(ForceWarp) }.expect("a D3D11 device (WARP at least)")));
	F(&shared.0)

}

pub(super) fn can_draw() -> bool {

	use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
	static YES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*YES.get_or_init(|| unsafe {
		if std::env::var_os("CI").is_some() || std::env::var_os("GITHUB_ACTIONS").is_some() {
			eprintln!("glass tests: on a CI runner, the drawing tests are skipped");
			return false;
		}
		let Ok(F) = CreateDXGIFactory1::<IDXGIFactory1>() else { return false };
		let mut I = 0;
		while let Ok(A) = F.EnumAdapters1(I) {
			if A.GetDesc1().is_ok_and(|D| D.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0) {
				return true;
			}
			I += 1;
		}
		eprintln!("glass tests: no graphics adapter here, the drawing tests are skipped");
		false
	})

}

pub(super) fn drivers() -> [bool; 2] {
	[false, true]
}

#[test]
fn uniform_grey_centre_is_grade_plus_tint() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (480u32, 360u32);
	let Rect = (60, 40, 360u32, 280u32);
	for Dark in [false, true] {
		for Warp in drivers() {
			for Grey in [60u8, 140, 220] {
				let Src = picture(Sw, Sh, |_, _| [Grey; 3]);
				let look = Look::regular(Dark, &LookParams::DEFAULT);
				let Out = render_with(&Src, Sw, Sh, Rect, 8.0, &look, Warp).expect("render");
				assert_eq!(Out.len(), (Rect.2 * Rect.3 * 4) as usize);
				let P = px(&Out, Rect.2, Rect.2 / 2, Rect.3 / 2);
				let Want = expected_centre(Grey, &look);
				assert_eq!(P[3], 255, "centre alpha (dark {Dark}, warp {Warp})");
				for (I, Ch) in [2usize, 1, 0].into_iter().enumerate() {
					assert!(
						(P[Ch] as f32 - Want[I]).abs() <= 2.0,
						"centre channel {I} is {} but the CPU says {:.1} (grey {Grey}, dark {Dark}, warp {Warp})",
						P[Ch],
						Want[I]
					);
				}
			}
		}
	}

}

#[test]
fn corner_is_cut_by_the_radius() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (300u32, 240u32);
	let Rect = (20, 20, 260u32, 200u32);
	let Src = picture(Sw, Sh, |X, Y| [(X % 251) as u8, (Y % 241) as u8, 90]);
	for Warp in drivers() {
		let look = Look::regular(false, &LookParams::DEFAULT);
		let Round = render_with(&Src, Sw, Sh, Rect, 8.0, &look, Warp).expect("render");
		assert_eq!(px(&Round, Rect.2, 0, 0)[3], 0, "corner pixel with radius 8 (warp {Warp})");
		assert_eq!(px(&Round, Rect.2, Rect.2 / 2, Rect.3 / 2)[3], 255, "centre pixel (warp {Warp})");
		assert_eq!(px(&Round, Rect.2, Rect.2 - 1, Rect.3 - 1)[3], 0, "far corner with radius 8 (warp {Warp})");
		let Square = render_with(&Src, Sw, Sh, Rect, 0.0, &look, Warp).expect("render");
		assert_eq!(px(&Square, Rect.2, 0, 0)[3], 255, "corner pixel with radius 0 (warp {Warp})");
		assert_eq!(px(&Square, Rect.2, Rect.2 - 1, Rect.3 - 1)[3], 255, "far corner with radius 0 (warp {Warp})");
		let Geo = Geometry { w: Rect.2, h: Rect.3, origin: (Rect.0, Rect.1), scale: 1.0, radius_px: 8.0, cut_corners: false, shape: None, shadow: None, notch_ear: None };
		let Window = with_renderer(Warp, |R| unsafe { gpu::render_on(R, &Src, Sw, Sh, &Geo, &look) }).expect("render");
		assert_eq!(px(&Window, Rect.2, 0, 0)[3], 255, "corner pixel of a window (warp {Warp})");
		assert_eq!(px(&Window, Rect.2, Rect.2 - 1, 0)[3], 255, "top right corner pixel of a window (warp {Warp})");
		assert_eq!(px(&Window, Rect.2, Rect.2 - 1, Rect.3 - 1)[3], 255, "far corner pixel of a window (warp {Warp})");
	}

}

pub(super) fn symmetric_stripes(W: u32, H: u32) -> Vec<u8> {
	picture(W, H, |X, Y| {
		let D = X.min(W - 1 - X);
		match ((D / 12) + (Y / 9)) % 3 {
			0 => [0, 0, 0],
			1 => [255, 255, 255],
			_ => [255, 0, 0],
		}
	})
}

#[test]
fn striped_source_has_no_non_finite_pixel() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = symmetric_stripes(Sw, Sh);
	let Rect = (160, 60, 320u32, 280u32);
	for Dark in [false, true] {
		for Warp in drivers() {
			for Radius in [8.0f32, 0.0] {
				let Out = render_with(&Src, Sw, Sh, Rect, Radius, &Look::regular(Dark, &LookParams::DEFAULT), Warp).expect("render");
				let Bad = Out.as_chunks::<4>().0.iter().filter(|P| **P == [255, 0, 255, 255]).count();
				assert_eq!(Bad, 0, "non-finite pixels (dark {Dark}, warp {Warp}, radius {Radius})");
			}
		}
	}

}

#[test]
fn symmetric_source_gives_symmetric_picture() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = symmetric_stripes(Sw, Sh);
	let Rect = (160, 60, 320u32, 280u32);
	let mut look = Look::regular(false, &LookParams::DEFAULT);
	look.rim = 0.0;
	look.shade = 0.0;
	for Warp in drivers() {
		let Out = render_with(&Src, Sw, Sh, Rect, 8.0, &look, Warp).expect("render");
		let mut Worst = (0i32, 0u32, 0u32);
		for Y in 0..Rect.3 {
			for X in 0..Rect.2 / 2 {
				let (A, B) = (px(&Out, Rect.2, X, Y), px(&Out, Rect.2, Rect.2 - 1 - X, Y));
				for C in 0..4 {
					Worst = Worst.max(((A[C] as i32 - B[C] as i32).abs(), X, Y));
				}
			}
		}
		assert!(Worst.0 <= 2, "left and right halves differ by up to {} of 255, first at x {} y {} (warp {Warp})", Worst.0, Worst.1, Worst.2);
	}

}

#[test]
fn a_failed_attach_starts_nothing() {

	assert!(!attach(0, false));
	assert!(matches!(state(0), GlassState::Off | GlassState::Failed(_)));
	assert!(!any_active());
	assert!(!engine_started(), "attach of a non-window must not start the engine thread");
	detach(0);
	detach(0);
	assert_eq!(state(0), GlassState::Off);
	assert!(!engine_started());
	assert_eq!(state(12345), GlassState::Off);

}

#[test]
fn constant_buffer_matches_the_shader() {

	assert_eq!(size_of::<Cb>() % 16, 0, "a constant buffer must be a whole number of float4");
	let Src = gpu::SHADER_SRC;
	let Start = Src.find("cbuffer CB").expect("cbuffer CB in the shader");
	let Body = &Src[Start..];
	let Body = &Body[Body.find('{').unwrap() + 1..Body.find("};").unwrap()];
	let Fields: usize = Body
		.lines()
		.map(|L| L.trim_start())
		.filter(|L| L.starts_with("float4 u"))
		.map(|L| {
			let Decl = L.split(';').next().unwrap_or("");
			match (Decl.find('['), Decl.find(']')) {
				(Some(A), Some(B)) => Decl[A + 1..B].trim().parse::<usize>().expect("an array length"),
				_ => 1,
			}
		})
		.sum();
	assert_eq!(Fields, 12 + 4 + 3 * MAX_LENSES + 4, "float4 fields of the shader's cbuffer");
	assert_eq!(size_of::<Cb>() / 16, Fields, "the Rust struct and the shader's cbuffer must have the same number of float4");
	assert!(Src.contains(&format!("static const uint MAX_LENSES = {MAX_LENSES};")), "MAX_LENSES differs between glass.hlsl and mod.rs");
	let Names: Vec<&str> = Body.lines().filter_map(|L| L.trim_start().strip_prefix("float4 ")).filter_map(|L| L.split([';', '[']).next()).collect();
	assert_eq!(Names[11], "uOpt");
	assert_eq!(&Names[12..], ["uLensA", "uLensB", "uLensC", "uLensT", "uLens", "uRimEdge", "uClip", "uEffect", "uEar"]);

}

#[test]
fn region_is_allocated_in_steps() {

	let Pad = region_pad(1.0);
	assert_eq!(Pad, 96);
	assert_eq!(region_pad(1.5), 144);
	let (W, H) = region_size(1100, 640, Pad);
	assert_eq!((W, H), (1536, 1024));
	assert_eq!(region_size(1101, 641, Pad), (W, H), "a live resize by a few px must not change the allocation");
	assert_eq!(region_size(10, 10, Pad), (256, 256));

}

#[test]
fn fingerprint_follows_the_backdrop() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (700u32, 600u32);
	let Geo = Geometry { w: 300, h: 200, origin: (100, 100), scale: 1.0, radius_px: 8.0, cut_corners: true, shape: None, shadow: None, notch_ear: None };
	let look = Look::regular(false, &LookParams::DEFAULT);
	with_renderer(true, |R| unsafe {
		let region = Region::new(&R.g, Geo.w, Geo.h, region_pad(Geo.scale)).expect("region");
		let Base = picture(Sw, Sh, |X, Y| [(X / 5 % 256) as u8, (Y / 5 % 256) as u8, 40]);
		let Fp = |Data: &[u8]| {
			let Src = Source::new(&R.g, Sw, Sh, Some(Data)).expect("source");
			prep(R, &region, &Src, &Geo, &look, false);
			region.fingerprint(&R.g, Geo.glass_rect()).expect("fingerprint")
		};
		let A = Fp(&Base);
		assert_eq!(A, Fp(&Base), "an unchanged screen must give the same fingerprint");
		let mut Moved = Base.clone();
		for Y in 150..190u32 {
			for X in 200..260u32 {
				let I = ((Y * Sw + X) * 4) as usize;
				Moved[I..I + 4].copy_from_slice(&[255, 255, 255, 255]);
			}
		}
		assert_ne!(A, Fp(&Moved), "a change behind the glass must change the fingerprint");
		let mut Outside = Base.clone();
		for Y in 420..500u32 {
			for X in 100..400u32 {
				let I = ((Y * Sw + X) * 4) as usize;
				Outside[I..I + 4].copy_from_slice(&[255, 255, 255, 255]);
			}
		}
		assert_eq!(A, Fp(&Outside), "a change in the slack of the region, beyond the glass's padding, must not change the fingerprint");
	});

}

#[test]
fn backdrop_luma_is_the_brightness_under_the_glass() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (700u32, 600u32);
	let Geo = Geometry { w: 300, h: 200, origin: (100, 100), scale: 1.0, radius_px: 8.0, cut_corners: true, shape: None, shadow: None, notch_ear: None };
	let look = Look::regular(false, &LookParams::DEFAULT);
	with_renderer(true, |R| unsafe {
		let region = Region::new(&R.g, Geo.w, Geo.h, region_pad(Geo.scale)).expect("region");
		let LumaOf = |Data: &[u8]| {
			let Src = Source::new(&R.g, Sw, Sh, Some(Data)).expect("source");
			prep(R, &region, &Src, &Geo, &look, false);
			region.read_back(&R.g, Geo.glass_rect()).expect("read back").luma.expect("a glass has texels")
		};
		let White = LumaOf(&picture(Sw, Sh, |_, _| [255, 255, 255]));
		let Black = LumaOf(&picture(Sw, Sh, |_, _| [0, 0, 0]));
		let Grey = LumaOf(&picture(Sw, Sh, |_, _| [128, 128, 128]));
		assert!(White > 0.97, "white backdrop: {White}");
		assert!(Black < 0.03, "black backdrop: {Black}");
		assert!((Grey - 128.0 / 255.0).abs() < 0.03, "mid grey backdrop: {Grey}");
		let Beside = LumaOf(&picture(Sw, Sh, |X, Y| if X < 90 && Y < 400 { [255, 255, 255] } else { [10, 10, 10] }));
		assert!(Beside < 0.06, "a bright block beside the glass, not behind it: {Beside}");
		let Half = LumaOf(&picture(Sw, Sh, |X, _| if X < 250 { [255, 255, 255] } else { [0, 0, 0] }));
		assert!((0.4..0.6).contains(&Half), "half of the glass is white: {Half}");
	});

}

fn half(V: f32) -> u16 {

	if V == 0.0 {
		return 0;
	}
	let B = V.to_bits();
	let Sign = ((B >> 16) & 0x8000) as u16;
	let Exp = ((B >> 23) & 0xff) as i32 - 127 + 15;
	let Man = ((B >> 13) & 0x3ff) as u16;
	Sign | ((Exp.clamp(1, 30) as u16) << 10) | Man

}

#[test]
fn an_hdr_backdrop_reads_as_the_sdr_picture_it_shows() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (700u32, 600u32);
	let Geo = Geometry { w: 300, h: 200, origin: (100, 100), scale: 1.0, radius_px: 8.0, cut_corners: true, shape: None, shadow: None, notch_ear: None };
	let look = Look::regular(false, &LookParams::DEFAULT);
	with_renderer(true, |R| unsafe {
		let region = Region::new(&R.g, Geo.w, Geo.h, region_pad(Geo.scale)).expect("region");
		let WhiteLevel = 2.5;
		let LumaOf = |Linear: f32| {
			let Src = Source::new_hdr(&R.g, Sw, Sh, WhiteLevel).expect("hdr source");
			let C = half(Linear * WhiteLevel);
			let One = half(1.0);
			let Px: Vec<u16> = (0..Sw * Sh).flat_map(|_| [C, C, C, One]).collect();
			R.g.ctx.UpdateSubresource(&Src.tex, 0, None, Px.as_ptr() as *const core::ffi::c_void, Sw * 8, 0);
			prep(R, &region, &Src, &Geo, &look, false);
			region.read_back(&R.g, Geo.glass_rect()).expect("read back").luma.expect("a glass has texels")
		};
		let White = LumaOf(1.0);
		let Black = LumaOf(0.0);
		let Grey = LumaOf(0.2158);
		let Brighter = LumaOf(3.0);
		assert!(White > 0.97, "SDR white of an HDR desktop: {White}");
		assert!(Black < 0.03, "black of an HDR desktop: {Black}");
		assert!((Grey - 128.0 / 255.0).abs() < 0.03, "mid grey of an HDR desktop: {Grey}");
		assert!(Brighter > 0.97, "brighter than SDR white is clipped: {Brighter}");
	});

}

#[test]
fn rotated_source_crops_into_upright_region_for_all_orientations() {

	if !can_draw() {
		return;
	}
	let (Tw, Th) = (160u32, 120u32);
	let Data = picture(Tw, Th, |X, Y| match (X < Tw / 2, Y < Th / 2) {
		(true, true) => [255, 0, 0],
		(false, true) => [0, 255, 0],
		(true, false) => [0, 0, 255],
		(false, false) => [255, 255, 255],
	});
	let look = bare_optics();
	with_renderer(true, |R| unsafe {
		let Check = |Rot: super::gpu::Rotation, SampleAt: (i32, i32), WantRgb: [u8; 3]| {
			let mut Src = Source::new(&R.g, Tw, Th, Some(&Data)).expect("source");
			Src.rotation = Rot;
			let (Dw, Dh) = Src.desktop_size();
			let Geo = Geometry { w: 40, h: 40, origin: SampleAt, scale: 1.0, radius_px: 0.0, cut_corners: false, shape: None, shadow: None, notch_ear: None };
			let region = Region::new(&R.g, Geo.w, Geo.h, 8).expect("region");
			let Prepared = prep(R, &region, &Src, &Geo, &look, false);
			let Target = super::gpu::tex2d(
				&R.g,
				Geo.w,
				Geo.h,
				1,
				windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
				(windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET.0 | windows::Win32::Graphics::Direct3D11::D3D11_BIND_SHADER_RESOURCE.0) as u32,
			)
			.expect("target");
			let Rtv = super::gpu::rtv_mip(&R.g, &Target, windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, 0).expect("rtv");
			super::gpu::glass_pass(R, &region, &Prepared, &Geo, &Rtv);
			let Out = super::gpu::readback(&R.g, &Target, Geo.w, Geo.h, 4).expect("readback");
			let Off = (20 * Geo.w as usize + 20) * 4;
			let Got = [Out[Off + 2], Out[Off + 1], Out[Off]];
			assert!(
				(Got[0] as i32 - WantRgb[0] as i32).abs() < 20
					&& (Got[1] as i32 - WantRgb[1] as i32).abs() < 20
					&& (Got[2] as i32 - WantRgb[2] as i32).abs() < 20,
				"rot={Rot:?} desktop=({Dw}x{Dh}) at={SampleAt:?} got={Got:?} want={WantRgb:?}"
			);
		};
		Check(super::gpu::Rotation::Identity, (10, 10), [255, 0, 0]);
		Check(super::gpu::Rotation::Deg90, (10, 10), [0, 0, 255]);
		Check(super::gpu::Rotation::Deg180, (10, 10), [255, 255, 255]);
		Check(super::gpu::Rotation::Deg270, (10, 10), [0, 255, 0]);
	});

}

#[test]
fn the_brightness_is_unknown_until_measured_and_goes_with_the_glass() {

	let H: isize = 0x7ffe_0b01;
	assert_eq!(backdrop_luma(H), None, "nothing measured");
	set_luma(H, 0.7);
	assert_eq!(backdrop_luma(H), None, "a window the app does not hold (detached meanwhile) keeps no value");
	states().insert(H, GlassState::Running);
	set_luma(H, 0.7);
	assert_eq!(backdrop_luma(H), Some(0.7));
	set_luma(H, 0.2);
	assert_eq!(backdrop_luma(H), Some(0.2), "the latest measurement");
	fail(H, "lost the device");
	assert_eq!(backdrop_luma(H), None, "a failed glass has no backdrop");
	states().insert(H, GlassState::Running);
	set_luma(H, 0.9);
	detach(H);
	assert_eq!(backdrop_luma(H), None, "detached");
	states().insert(H, GlassState::Running);
	set_luma(H, 0.9);
	forget(H);
	assert_eq!(backdrop_luma(H), None, "forgotten by the engine");

}

#[test]
fn bad_arguments_are_errors_not_panics() {

	let Src = picture(8, 8, |_, _| [1, 2, 3]);
	assert!(render_offscreen(&Src, 8, 8, (0, 0, 0, 4), 8.0, 1.0, false).is_err());
	assert!(render_offscreen(&Src[..10], 8, 8, (0, 0, 4, 4), 8.0, 1.0, false).is_err());
	assert!(render_offscreen(&Src, 8, 8, (0, 0, 4, 4), -1.0, 1.0, false).is_err());
	assert!(render_offscreen(&Src, 8, 8, (0, 0, 4, 4), 8.0, 0.0, false).is_err());

}

pub(super) fn bare_optics() -> Look {

	let mut L = Look::regular(false, &LookParams::DEFAULT);
	L.blur = 0.0;
	L.saturate = 1.0;
	L.lum = 1.0;
	L.contrast = 1.0;
	L.tint[3] = 0.0;
	L.rim = 0.0;
	L.shade = 0.0;
	L

}

#[test]
fn rim_bends_the_backdrop_and_the_middle_does_not() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = picture(Sw, Sh, |X, Y| [(X / 3) as u8, (Y / 2) as u8, 60]);
	let Rect = (160, 60, 320u32, 280u32);
	let Flat = Look { depth: 0.0, ..bare_optics() };
	for Warp in drivers() {
		let Bent = render_with(&Src, Sw, Sh, Rect, 8.0, &bare_optics(), Warp).expect("render");
		let Straight = render_with(&Src, Sw, Sh, Rect, 8.0, &Flat, Warp).expect("render");
		let (A, B) = (px(&Bent, Rect.2, 3, Rect.3 / 2), px(&Straight, Rect.2, 3, Rect.3 / 2));
		let Shift = (A[2] as i32 - B[2] as i32).abs();
		assert!(Shift >= 4, "the rim did not move the picture (red differs by {Shift}, warp {Warp})");
		let (A, B) = (px(&Bent, Rect.2, Rect.2 / 2, Rect.3 / 2), px(&Straight, Rect.2, Rect.2 / 2, Rect.3 / 2));
		for C in 0..3 {
			assert!((A[C] as i32 - B[C] as i32).abs() <= 1, "the middle moved (channel {C}, warp {Warp})");
		}
	}

}

pub(super) fn step_width(Out: &[u8], W: u32, Y: u32) -> u32 {

	let Row: Vec<f32> = (0..W).map(|X| px(Out, W, X, Y)[1] as f32).collect();
	let (Lo, Hi) = (Row[2], Row[W as usize - 3]);
	let At = |Frac: f32| Row.iter().position(|&V| V >= Lo + (Hi - Lo) * Frac).unwrap_or(0) as u32;
	At(0.9) - At(0.1)

}

#[test]
fn frost_blurs_an_edge_by_the_look_s_sigma() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = picture(Sw, Sh, |X, _| if X < 320 { [20; 3] } else { [230; 3] });
	let Rect = (120, 60, 400u32, 280u32);
	let mut Frosted = bare_optics();
	Frosted.blur = Look::regular(false, &LookParams::DEFAULT).blur;
	for Warp in drivers() {
		let Sharp = render_with(&Src, Sw, Sh, Rect, 8.0, &bare_optics(), Warp).expect("render");
		let Soft = render_with(&Src, Sw, Sh, Rect, 8.0, &Frosted, Warp).expect("render");
		let (Ws, Wf) = (step_width(&Sharp, Rect.2, Rect.3 / 2), step_width(&Soft, Rect.2, Rect.3 / 2));
		assert!(Ws <= 3, "no frost, yet the edge is {Ws} px wide (warp {Warp})");
		assert!((18..=38).contains(&Wf), "frost of sigma 10.35 should make the edge about 26 px wide, it is {Wf} (warp {Warp})");
	}

}

#[test]
fn the_bent_band_follows_the_true_corner() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = picture(Sw, Sh, |X, _| [X.saturating_sub(80).min(255) as u8, 0, 60]);
	let Rect = (100, 60, 320u32, 280u32);
	let Rim = Look { depth: 1.188, max_bezel: 30.629, ..bare_optics() };
	let Flat = Look { depth: 0.0, ..Rim };
	for Warp in drivers() {
		let Bent = render_with(&Src, Sw, Sh, Rect, 8.0, &Rim, Warp).expect("render");
		let Straight = render_with(&Src, Sw, Sh, Rect, 8.0, &Flat, Warp).expect("render");
		let Shift = |D: u32| px(&Bent, Rect.2, D, D)[2] as i32 - px(&Straight, Rect.2, D, D)[2] as i32;
		let (Near, Far) = (Shift(6), Shift(14));
		assert!((4..=11).contains(&Near), "6 px into the corner the bend is {Near} px (warp {Warp})");
		assert!((0..=4).contains(&Far) && Far < Near, "14 px into the corner the bend is {Far} px, 6 px in it is {Near} (warp {Warp})");
		let Side = px(&Bent, Rect.2, 20, 10)[2] as i32 - px(&Straight, Rect.2, 20, 10)[2] as i32;
		assert!((1..=4).contains(&Side), "beside the diagonal the bend moves the picture {Side} px sideways (warp {Warp})");
	}

}

#[test]
fn the_radius_is_the_apps_or_the_systems() {

	use super::engine::effective_radius;
	assert_eq!(effective_radius(None, 8.0, 300, 200), 8.0, "no radius asked: what the system does, as before");
	assert_eq!(effective_radius(None, 0.0, 300, 200), 0.0);
	assert_eq!(effective_radius(Some(24.0), 8.0, 330, 48), 24.0, "an island's own radius beats the system's");
	assert_eq!(effective_radius(Some(24.0), 0.0, 330, 48), 24.0, "also where the system does not round at all");
	assert_eq!(effective_radius(Some(0.0), 8.0, 330, 48), 0.0, "an asked-for square corner stays square");
	assert_eq!(effective_radius(Some(36.0), 8.0, 330, 48), 24.0, "no more than half of the shorter side: a capsule");
	assert_eq!(effective_radius(Some(36.0), 8.0, 48, 330), 24.0, "whichever side is shorter");
	assert_eq!(effective_radius(Some(-3.0), 8.0, 330, 48), 0.0);
	assert_eq!(effective_radius(Some(f32::NAN), 8.0, 330, 48), 8.0, "not a number: the system's");
	assert_eq!(effective_radius(Some(f32::INFINITY), 8.0, 330, 48), 8.0);

}

#[test]
fn options_are_what_attach_always_meant_unless_asked_otherwise() {

	assert_eq!(GlassOptions::window(true), GlassOptions { dark: true, radius_px: None, cut_corners: false, shape: None, shadow: None, notch_ear: None });
	let O = GlassOptions { dark: false, radius_px: Some(f32::NAN), cut_corners: true, ..GlassOptions::window(false) }.sanitized();
	assert_eq!(O.radius_px, None);
	assert!(O.cut_corners);
	assert_eq!(GlassOptions { dark: false, radius_px: Some(-4.0), cut_corners: true, ..GlassOptions::window(false) }.sanitized().radius_px, Some(0.0));
	assert_eq!(GlassOptions { dark: false, radius_px: Some(36.0), cut_corners: true, ..GlassOptions::window(false) }.sanitized().radius_px, Some(36.0));

}

#[test]
fn attach_with_a_non_window_starts_nothing_either() {

	assert!(!attach_with(0, GlassOptions { dark: true, radius_px: Some(24.0), cut_corners: true, ..GlassOptions::window(true) }));
	assert!(!any_active());
	assert!(!engine_started());
	set_options(0, GlassOptions::window(false));
	set_dark(0, true);
	assert!(!engine_started());

}

#[test]
fn an_island_with_its_own_radius_is_a_capsule() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (500u32, 200u32);
	let Rect = (80, 60, 330u32, 48u32);
	let Src = picture(Sw, Sh, |X, Y| [(X % 251) as u8, (Y % 241) as u8, 120]);
	for Warp in drivers() {
		let look = Look::regular(true, &LookParams::DEFAULT);
		let Out = render_with(&Src, Sw, Sh, Rect, 24.0, &look, Warp).expect("render");
		assert_eq!(px(&Out, Rect.2, 0, 0)[3], 0, "top left corner (warp {Warp})");
		assert_eq!(px(&Out, Rect.2, Rect.2 - 1, 0)[3], 0, "top right corner (warp {Warp})");
		assert_eq!(px(&Out, Rect.2, 0, Rect.3 - 1)[3], 0, "bottom left corner (warp {Warp})");
		assert_eq!(px(&Out, Rect.2, Rect.2 - 1, Rect.3 - 1)[3], 0, "bottom right corner (warp {Warp})");
		assert_eq!(px(&Out, Rect.2, 3, Rect.3 / 2)[3], 255, "middle of the left end (warp {Warp})");
		assert_eq!(px(&Out, Rect.2, Rect.2 / 2, Rect.3 / 2)[3], 255, "centre (warp {Warp})");
		assert_eq!(px(&Out, Rect.2, Rect.2 / 2, 0)[3], 255, "middle of the top edge (warp {Warp})");
	}

}

#[test]
fn the_shaders_made_at_build_time_are_what_a_compile_at_start_makes() {

	use gpu::{compile, embedded};
	use windows::Win32::Graphics::Direct3D::Fxc::D3DCOMPILE_IEEE_STRICTNESS;
	let Cases: [(&str, &[u8], &str, &str, u32); 5] = [
		("vs_main", embedded::VS_MAIN, "VSMain", "vs_5_0", 0),
		("ps_crop", embedded::PS_CROP, "PSCrop", "ps_5_0", 0),
		("ps_down", embedded::PS_DOWN, "PSDown", "ps_5_0", 0),
		("ps_glass", embedded::PS_GLASS, "PSGlass", "ps_5_0", 0),
		("ps_glass_strict", embedded::PS_GLASS_STRICT, "PSGlass", "ps_5_0", D3DCOMPILE_IEEE_STRICTNESS),
	];
	for (Name, Built, Entry, Target, Flags) in Cases {
		let Now = unsafe { compile(Entry, Target, Flags) }.expect("the shader compiles");
		assert!(!Built.is_empty(), "{Name}: the build made no bytecode (see the build warnings)");
		assert!(Built == Now.as_slice(), "{Name}: {} bytes from the build differ from the {} a compile now makes", Built.len(), Now.len());
	}

}

#[test]
fn a_renderer_from_build_time_shaders_draws_the_same_and_starts_much_sooner() {

	if !can_draw() {
		return;
	}
	use gpu::{Gpu, Shaders};
	use std::time::Instant;
	let Src = picture(96, 96, |X, Y| [(X * 2) as u8, (Y * 2) as u8, ((X ^ Y) * 3) as u8]);
	let Geo = Geometry { w: 48, h: 40, origin: (24, 28), scale: 1.0, radius_px: 12.0, cut_corners: true, shape: None, shadow: None, notch_ear: None };
	let look = Look::regular(false, &LookParams::DEFAULT);
	with_renderer(false, |shared| unsafe {
		let SameDevice = || Gpu { dev: shared.g.dev.clone(), ctx: shared.g.ctx.clone() };
		let T = Instant::now();
		let Built = Renderer::with_shaders(SameDevice(), true, Shaders::Embedded).expect("renderer from the build's shaders");
		let FromBuild = T.elapsed();
		let T = Instant::now();
		let Compiled = Renderer::with_shaders(SameDevice(), true, Shaders::Compile).expect("renderer with compiled shaders");
		let FromCompile = T.elapsed();
		println!("Renderer::new: build-time shaders {FromBuild:?}, compiled at start {FromCompile:?}");
		assert!(FromBuild < FromCompile, "creating the shaders from bytecode must be faster than compiling them");
		let A = gpu::render_on(&Built, &Src, 96, 96, &Geo, &look).expect("picture from build-time shaders");
		let B = gpu::render_on(&Compiled, &Src, 96, 96, &Geo, &look).expect("picture from compiled shaders");
		assert!(A == B, "the two pictures differ");
		assert!(A.iter().any(|&v| v != 0), "and are not empty");
	});

}

mod capture_backends {
	use super::super::capture::Dirty;
	use super::super::wgc::{Access, Exclusion, SizeCheck, WinProbe, is_stale, min_interval_ticks, pick_backend, size_check};
	use super::super::{CaptureMode, capture_mode, set_mode};
	use std::collections::BTreeSet;
	use windows::Win32::Foundation::RECT;

	fn rc(L: i32, T: i32, R: i32, B: i32) -> RECT {
		RECT { left: L, top: T, right: R, bottom: B }
	}

	#[test]
	fn a_window_is_dirty_only_when_a_dirty_rectangle_meets_it_or_its_padding() {

		let Touches = |D: &Dirty| D.touches(100, 100, 200, 100, 96);
		assert!(Touches(&Dirty::Rects(vec![rc(150, 120, 160, 130)])));
		assert!(Touches(&Dirty::Rects(vec![rc(390, 150, 420, 160)])));
		assert!(!Touches(&Dirty::Rects(vec![rc(396, 150, 420, 160)])), "starts at the first column past the padding");
		assert!(Touches(&Dirty::Rects(vec![rc(150, 0, 160, 5)])));
		assert!(!Touches(&Dirty::Rects(vec![rc(150, 0, 160, 4)])));
		assert!(!Touches(&Dirty::Rects(vec![rc(150, 296, 160, 400)])));
		assert!(!Touches(&Dirty::Rects(vec![rc(0, 150, 4, 160)])));
		assert!(!Touches(&Dirty::Rects(vec![rc(1000, 800, 1100, 900), rc(0, 900, 50, 1000)])));
		assert!(Touches(&Dirty::Rects(vec![rc(1000, 800, 1100, 900), rc(120, 120, 121, 121)])));
		assert!(Touches(&Dirty::All));
		assert!(!Touches(&Dirty::none()));
		assert!(Dirty::All.touches(i32::MIN + 1, i32::MAX - 1, u32::MAX, u32::MAX, u32::MAX));
		assert!(!Dirty::Rects(vec![rc(0, 0, 1, 1)]).touches(i32::MAX - 10, i32::MAX - 10, 5, 5, 1));

	}

	#[test]
	fn dirty_regions_merge_and_an_empty_report_is_not_trusted() {

		let mut D = Dirty::none();
		D.merge(Dirty::Rects(vec![rc(0, 0, 10, 10)]));
		D.merge(Dirty::Rects(vec![rc(20, 20, 30, 30)]));
		assert_eq!(D, Dirty::Rects(vec![rc(0, 0, 10, 10), rc(20, 20, 30, 30)]));
		D.merge(Dirty::All);
		assert_eq!(D, Dirty::All);
		D.merge(Dirty::Rects(vec![rc(0, 0, 1, 1)]));
		assert_eq!(D, Dirty::All, "once the whole monitor changed it stays so");
		let mut Many = Dirty::none();
		for I in 0..100 {
			Many.merge(Dirty::Rects(vec![rc(I, I, I + 1, I + 1)]));
		}
		assert_eq!(Many, Dirty::All);
		assert_eq!(Dirty::none().or_all_if_empty(), Dirty::All);
		assert_eq!(Dirty::Rects(vec![rc(0, 0, 1, 1)]).or_all_if_empty(), Dirty::Rects(vec![rc(0, 0, 1, 1)]));

	}

	#[test]
	fn frames_of_an_older_exclusion_list_are_dropped() {

		assert!(is_stale(6, 7));
		assert!(!is_stale(7, 7), "the iteration of the call itself is the new list");
		assert!(!is_stale(8, 7));
		assert!(!is_stale(0, 0), "before any list was sent nothing is stale");
		assert!(is_stale(0, 1));
		assert!(!is_stale(u64::MAX, u64::MAX));

	}

	#[test]
	fn the_exclusion_set_follows_attached_windows_and_extras() {

		let mut Ex = Exclusion::default();
		assert!(Ex.list().is_empty());
		let V0 = Ex.version();
		Ex.attach(30);
		Ex.attach(10);
		let V1 = Ex.version();
		assert_ne!(V0, V1);
		Ex.attach(10);
		assert_eq!(Ex.version(), V1, "attaching a window that is attached already sends nothing");
		assert_eq!(Ex.list(), vec![10, 30]);
		Ex.set_extras(BTreeSet::from([20, 30, 40]));
		assert_eq!(Ex.list(), vec![10, 20, 30, 40]);
		let V2 = Ex.version();
		assert_ne!(V1, V2);
		Ex.set_extras(BTreeSet::from([20, 30, 40]));
		assert_eq!(Ex.version(), V2, "the same registry again sends nothing");
		Ex.detach(30);
		assert_eq!(Ex.list(), vec![10, 20, 30, 40]);
		Ex.detach(10);
		assert_eq!(Ex.list(), vec![20, 30, 40]);
		let V3 = Ex.version();
		Ex.detach(10);
		assert_eq!(Ex.version(), V3, "detaching a window that is not attached sends nothing");
		Ex.set_extras(BTreeSet::from([20]));
		assert_eq!(Ex.list(), vec![20]);
		assert_eq!(Ex.extras(), &BTreeSet::from([20]));

	}

	#[test]
	fn taking_a_popup_out_sends_nothing_and_a_handle_that_becomes_a_window_again_is_caught() {

		use std::time::{Duration, Instant};
		let Sends = |Ex: &Exclusion, Seen: &mut u64| {
			let Changed = Ex.version() != *Seen;
			*Seen = Ex.version();
			Changed as u32
		};
		let T0 = Instant::now();
		let mut Ex = Exclusion::default();
		Ex.attach(1);
		let mut Seen = Ex.version();
		let mut Total = 0;
		for I in 0..10isize {
			let H = 100 + I;
			let Now = T0 + Duration::from_millis(300 * I as u64);
			Ex.set_extras_at_for_test(BTreeSet::from([H]), Now);
			Total += Sends(&Ex, &mut Seen);
			Ex.poll_extras_at_for_test(|_| WinProbe::Visible, Now);
			Total += Sends(&Ex, &mut Seen);
			Ex.poll_extras_at_for_test(|_| WinProbe::Gone, Now + Duration::from_millis(250));
			assert_eq!(Ex.list(), vec![1], "a closed popup is not in the list the next send carries");
			Ex.settle(Now + Duration::from_millis(260), |_| false);
			Total += Sends(&Ex, &mut Seen);
		}
		assert_eq!(Total, 20, "two sends per popup, none for the close");
		let Closed = T0 + Duration::from_millis(300 * 9 + 250);
		Ex.settle(Closed + Duration::from_millis(500), |_| true);
		assert_eq!(Sends(&Ex, &mut Seen), 0, "(it is looked at once a second: not yet)");
		Ex.settle(Closed + Duration::from_secs(1), |_| false);
		Ex.settle(Closed + Duration::from_secs(30), |_| false);
		assert_eq!(Sends(&Ex, &mut Seen), 0, "...as long as the handle belongs to no window");
		Ex.settle(Closed + Duration::from_millis(30_500), |_| true);
		assert_eq!(Sends(&Ex, &mut Seen), 0, "(a look was made half a second ago)");
		Ex.settle(Closed + Duration::from_secs(31), |H| H == 109);
		assert_eq!(Sends(&Ex, &mut Seen), 1, "a removed handle that is a window of another process now: the list goes out");
		Ex.settle(Closed + Duration::from_secs(60), |_| true);
		assert_eq!(Sends(&Ex, &mut Seen), 0, "and the send carried the removal: nothing left to look at");

	}

	#[test]
	fn a_nudge_is_one_more_send_of_the_same_list() {

		let mut Ex = Exclusion::default();
		Ex.attach(7);
		let (V, List) = (Ex.version(), Ex.list());
		Ex.nudge();
		assert_ne!(Ex.version(), V);
		assert_eq!(Ex.list(), List);

	}

	#[test]
	fn a_listed_window_that_was_hidden_and_shows_makes_the_list_go_out_again() {

		let mut Ex = Exclusion::default();
		Ex.attach(7);
		let Listed = Ex.version();
		Ex.set_visible(7, false);
		assert_eq!(Ex.version(), Listed, "hidden stays hidden: nothing to send");
		Ex.set_visible(7, true);
		let Shown = Ex.version();
		assert_ne!(Shown, Listed, "it shows: the list is sent again");
		Ex.set_visible(7, true);
		assert_eq!(Ex.version(), Shown, "still visible: nothing more");
		Ex.set_visible(7, false);
		Ex.set_visible(7, true);
		assert_ne!(Ex.version(), Shown, "hidden again, shown again");
		let V = Ex.version();
		Ex.set_visible(99, true);
		Ex.set_visible(99, false);
		assert_eq!(Ex.version(), V);
		Ex.set_extras(BTreeSet::from([50]));
		let V = Ex.version();
		Ex.set_visible(50, true);
		assert_ne!(Ex.version(), V);
		Ex.detach(7);
		Ex.attach(7);
		let V = Ex.version();
		Ex.set_visible(7, true);
		assert_ne!(Ex.version(), V);

	}

	#[test]
	fn the_backend_choice_needs_the_permission_and_a_session() {

		assert_eq!(pick_backend(Access::Allowed, || Ok::<_, String>(5)), Ok(5));
		assert_eq!(pick_backend(Access::Allowed, || Err::<u8, _>("no exclusion list".to_string())), Err("no exclusion list".to_string()));
		let mut Tried = false;
		let R = pick_backend(Access::Not("denied by the user".into()), || {
			Tried = true;
			Ok::<_, String>(1)
		});
		assert_eq!(R, Err("denied by the user".to_string()));
		assert!(!Tried, "no session may be made while the permission is not Allowed");

	}

	#[test]
	fn dead_extras_leave_the_list_and_a_shown_one_sends_it_again() {

		let mut Ex = Exclusion::default();
		Ex.set_extras(BTreeSet::from([1, 2, 3]));
		let V = Ex.version();
		Ex.poll_extras(|H| match H {
			1 => WinProbe::Hidden,
			2 => WinProbe::Visible,
			_ => WinProbe::Gone,
		});
		assert_eq!(Ex.list(), vec![1, 2], "the dead handle is not sent any more");
		assert_eq!(Ex.version(), V + 1, "one send, for 2 showing; the removal of 3 sends nothing (see `taking_a_popup_out_sends_nothing...`)");
		let V = Ex.version();
		Ex.poll_extras(|H| if H == 2 { WinProbe::Visible } else { WinProbe::Hidden });
		assert_eq!(Ex.version(), V);
		Ex.poll_extras(|_| WinProbe::Visible);
		assert_ne!(Ex.version(), V);
		assert_eq!(Ex.list(), vec![1, 2]);
		Ex.attach(2);
		Ex.poll_extras(|_| WinProbe::Gone);
		assert_eq!(Ex.list(), vec![2]);
		assert!(Ex.extras().is_empty());

	}

	#[test]
	fn attached_window_in_extras_keeps_its_visibility_from_measure() {

		let mut Ex = Exclusion::default();
		Ex.set_extras(BTreeSet::from([10]));
		Ex.attach(10);
		Ex.set_visible(10, true);
		Ex.set_visible(10, false);
		let V = Ex.version();
		Ex.poll_extras(|_| WinProbe::Visible);
		assert_eq!(Ex.version(), V);
		Ex.set_visible(10, true);
		assert_eq!(Ex.version(), V + 1);

	}

	#[test]
	fn a_frame_of_another_size_than_the_mirror_is_told_apart() {

		let ItemNever = || -> (i32, i32) { panic!("the item is not asked while the frame has the mirror's size") };
		assert_eq!(size_check((2560, 1440), (2560, 1440), (2560, 1440), ItemNever), SizeCheck::Fine);
		assert_eq!(size_check((1920, 1080), (2560, 1440), (2560, 1440), || (1920, 1080)), SizeCheck::Recreate);
		assert_eq!(size_check((1440, 2560), (2560, 1440), (2560, 1440), || (1440, 2560)), SizeCheck::Recreate);
		assert_eq!(size_check((1920, 1080), (1920, 1080), (2560, 1440), || (1920, 1080)), SizeCheck::Recreate);
		assert_eq!(size_check((2560, 1440), (2560, 1440), (1920, 1080), || (1920, 1080)), SizeCheck::Stale);
		assert_eq!(size_check((1, 1), (2, 2), (3, 3), || (0, 0)), SizeCheck::Recreate);
		assert_eq!(size_check((-1, 1080), (1920, 1080), (1920, 1080), || (1920, 1080)), SizeCheck::Stale);

	}

	#[test]
	fn a_permission_that_cannot_be_read_does_not_start_a_session_and_is_not_a_refusal() {

		let mut Tried = false;
		let R = pick_backend(Access::Unreadable("query failed".into()), || {
			Tried = true;
			Ok::<_, String>(1)
		});
		assert_eq!(R, Err("query failed".to_string()));
		assert!(!Tried);
		assert_eq!(Access::Allowed.why_not(), None);
		assert_eq!(Access::Not("no".into()).why_not(), Some("no"));
		assert_eq!(Access::Unreadable("?".into()).why_not(), Some("?"));
		assert_ne!(Access::Unreadable("?".into()), Access::Not("?".into()));

	}

	#[test]
	fn the_capture_mode_is_what_the_engine_last_set() {

		assert_eq!(capture_mode(), CaptureMode::Off, "tests never start the engine");
		set_mode(CaptureMode::Session);
		assert_eq!(capture_mode(), CaptureMode::Session);
		set_mode(CaptureMode::Affinity);
		assert_eq!(capture_mode(), CaptureMode::Affinity);
		set_mode(CaptureMode::Off);
		assert_eq!(capture_mode(), CaptureMode::Off);

	}

	#[test]
	fn the_frame_interval_is_sixty_a_second_thirty_on_battery_and_never_faster_than_the_display() {

		use super::super::wgc::{Power, refresh_period_ticks};
		let Ms = |Hz, P| min_interval_ticks(Hz, P) as f64 / 10_000.0;
		for Hz in [75, 100, 144, 165, 200, 240, 250, 360] {
			assert!((Ms(Hz, Power::Mains) - 16.6666).abs() < 0.001, "{Hz} Hz on mains is 16.67 ms, not {}", Ms(Hz, Power::Mains));
			assert!((Ms(Hz, Power::Battery) - 33.3333).abs() < 0.001, "{Hz} Hz on battery is 33.33 ms");
		}
		assert_eq!(min_interval_ticks(60, Power::Mains), 166_666, "60 Hz: 60 a second is a refresh period");
		assert!(Ms(50, Power::Mains) > 19.9 && Ms(50, Power::Mains) < 20.1, "50 Hz makes 50 a second");
		assert!(Ms(30, Power::Mains) > 33.2 && Ms(30, Power::Mains) < 33.4);
		assert!(Ms(24, Power::Battery) > 41.6 && Ms(24, Power::Battery) < 41.7, "a 24 Hz display stays at its own rate on battery too");
		assert_eq!(min_interval_ticks(0, Power::Mains), 166_666);
		assert_eq!(min_interval_ticks(1, Power::Mains), 166_666);
		assert_eq!(min_interval_ticks(0, Power::Battery), 333_333);
		assert!(min_interval_ticks(100_000, Power::Mains) >= 40_000);
		assert_eq!(refresh_period_ticks(200), 50_000);
		assert_eq!(refresh_period_ticks(1000), 40_000);
		assert_eq!(refresh_period_ticks(0), 160_000);
		assert!(1e7 / min_interval_ticks(200, Power::Mains) as f64 <= 60.01);
		assert!(1e7 / refresh_period_ticks(200) as f64 >= 199.9);

	}

	#[test]
	fn the_power_state_can_be_read() {

		let P = super::super::wgc::read_power();
		assert!(matches!(P, super::super::wgc::Power::Mains | super::super::wgc::Power::Battery));

	}

	#[test]
	fn a_session_wait_ends_at_once_for_a_command_or_a_frame_on_any_monitor() {

		use super::super::Cmd;
		use super::super::wgc::{WaitEnd, wait_end};
		use crossbeam_channel::bounded;
		use std::time::{Duration, Instant};
		const LONG: Duration = Duration::from_secs(5);
		const PROMPT: Duration = Duration::from_millis(1000);
		let (WakeTx, Wake) = bounded::<()>(1);
		let (OtherTx, Other) = bounded::<()>(1);
		let (CmdTx, Cmds) = crossbeam_channel::unbounded::<Cmd>();
		let Others = [Wake.clone(), Other.clone()];

		let T = Instant::now();
		let Sender = OtherTx.clone();
		let H = std::thread::spawn(move || {
			std::thread::sleep(Duration::from_millis(20));
			let _ = Sender.try_send(());
		});
		assert_eq!(wait_end(&Wake, &Others, Some(&Cmds), LONG), WaitEnd::Other);
		assert!(T.elapsed() < PROMPT, "a frame on the second monitor must end the wait, took {:?}", T.elapsed());
		let _ = H.join();
		assert!(Other.try_recv().is_ok(), "the wait only looks: the other monitor takes its own token");

		WakeTx.try_send(()).unwrap();
		let T = Instant::now();
		assert_eq!(wait_end(&Wake, &Others, Some(&Cmds), LONG), WaitEnd::Other);
		assert!(T.elapsed() < PROMPT);
		let _ = Wake.try_recv();

		CmdTx.send(Cmd::LookChanged).unwrap();
		let T = Instant::now();
		assert_eq!(wait_end(&Wake, &Others, Some(&Cmds), LONG), WaitEnd::Command);
		assert!(T.elapsed() < PROMPT, "a command must end the wait, took {:?}", T.elapsed());
		let _ = Cmds.try_recv();

		let T = Instant::now();
		assert_eq!(wait_end(&Wake, &Others, Some(&Cmds), Duration::from_millis(40)), WaitEnd::Other);
		assert!(T.elapsed() >= Duration::from_millis(30), "it must really wait, took {:?}", T.elapsed());

		drop(CmdTx);
		let T = Instant::now();
		assert_eq!(wait_end(&Wake, &Others, Some(&Cmds), Duration::from_millis(40)), WaitEnd::Other);
		assert!(T.elapsed() >= Duration::from_millis(30), "a closed queue must not turn the wait into a spin, took {:?}", T.elapsed());

	}
}

#[test]
fn the_part_on_another_monitor_comes_from_its_picture() {

	use gpu::other_monitor_crop;
	let (Origin, Pad, region) = ((2200, 100), 64, (1280, 768));
	let (Reg, [X0, Y0, X1, Y1]) = other_monitor_crop(Origin, Pad, region, (2560, 0), (1920, 1080)).unwrap();
	assert_eq!(Reg, [-424.0, 36.0]);
	assert_eq!((X0, X1), (424, 1280));
	assert_eq!((Y0, Y1), (0, 768));
	assert_eq!(other_monitor_crop((200, 100), Pad, region, (2560, 0), (1920, 1080)), None);
	let (_, [_, Y0, _, Y1]) = other_monitor_crop((300, 20), Pad, region, (0, -1440), (2560, 1440)).unwrap();
	assert_eq!((Y0, Y1), (0, 44), "the 44 px of padding above this monitor's top come from the one above");

}

fn render_with_effects(
	Src: &[u8],
	Sw: u32,
	Sh: u32,
	Rect: (i32, i32, u32, u32),
	Radius: f32,
	look: &Look,
	Effects: GlassEffects,
	ForceWarp: bool,
) -> Result<Vec<u8>, String> {

	let Geo = Geometry { w: Rect.2, h: Rect.3, origin: (Rect.0, Rect.1), scale: 1.0, radius_px: Radius, cut_corners: true, shape: None, shadow: None, notch_ear: None };
	let Effects = Effects.sanitized();
	with_renderer(ForceWarp, |R| unsafe {
		let E = |What: &'static str| move |Er: windows::core::Error| format!("{What}: {Er}");
		let SrcTex = Source::new(&R.g, Sw, Sh, Some(Src)).map_err(E("source texture"))?;
		let region = Region::new(&R.g, Geo.w, Geo.h, region_pad(Geo.scale)).map_err(E("region texture"))?;
		let mut Prepared = prep(R, &region, &SrcTex, &Geo, look, true);
		Prepared.set_effects(Effects, Geo.scale);
		let Fmt = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
		let Bind = (windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET.0
			| windows::Win32::Graphics::Direct3D11::D3D11_BIND_SHADER_RESOURCE.0) as u32;
		let Off = gpu::tex2d(&R.g, Geo.w, Geo.h, 1, Fmt, Bind).map_err(E("target texture"))?;
		let Rtv = gpu::rtv_mip(&R.g, &Off, Fmt, 0).map_err(E("target view"))?;
		R.g.ctx.ClearRenderTargetView(&Rtv, &[0.0; 4]);
		gpu::glass_pass(R, &region, &Prepared, &Geo, &Rtv);
		let Out = gpu::readback(&R.g, &Off, Geo.w, Geo.h, 4).map_err(E("read back"))?;
		if let Err(Er) = R.g.dev.GetDeviceRemovedReason() {
			return Err(format!("the device was removed while drawing: {Er}"));
		}
		Ok(Out)
	})

}

#[test]
fn glass_effects_sanitized_clamps_and_canonicalizes_blur_under() {

	let Def = GlassEffects::default();
	assert_eq!(Def.blur_under, 0.0);
	assert_eq!(Def.blur_under_dark, 0.0);
	assert_eq!(Def.sanitized(), Def);

	let Hi = GlassEffects { blur_under: 2.5, blur_under_dark: 3.0, ..GlassEffects::default() }.sanitized();
	assert_eq!((Hi.blur_under, Hi.blur_under_dark), (1.0, 1.0));
	let LoTone = GlassEffects { blur_under: 0.5, blur_under_dark: -0.4, ..GlassEffects::default() }.sanitized();
	assert_eq!((LoTone.blur_under, LoTone.blur_under_dark), (0.5, 0.0));
	let Mid = GlassEffects { blur_under: 0.6, blur_under_dark: 0.25, ..GlassEffects::default() }.sanitized();
	assert_eq!((Mid.blur_under, Mid.blur_under_dark), (0.6, 0.25));

	for Bu in [0.0f32, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
		let S = GlassEffects { blur_under: Bu, blur_under_dark: 1.0, ..GlassEffects::default() }.sanitized();
		assert_eq!((S.blur_under, S.blur_under_dark), (0.0, 0.0), "blur_under={Bu}");
		assert_eq!(S, Def, "canonicalized inactive blur_under must equal default (blur_under={Bu})");
	}

	for Tone in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
		let S = GlassEffects { blur_under: 0.75, blur_under_dark: Tone, ..GlassEffects::default() }.sanitized();
		assert_eq!((S.blur_under, S.blur_under_dark), (0.75, 0.0), "blur_under_dark={Tone}");
	}

}

#[test]
fn acrylic_and_blur_underlay_shader_behavior() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (480u32, 360u32);
	let Rect = (60, 40, 360u32, 280u32);
	let Stripes = symmetric_stripes(Sw, Sh);
	let MidGrey = picture(Sw, Sh, |_, _| [150, 150, 150]);
	let Black = picture(Sw, Sh, |_, _| [0, 0, 0]);
	let DarkLook = Look::regular(true, &LookParams::DEFAULT);
	let LightLook = Look::regular(false, &LookParams::DEFAULT);
	let LumaOf = |P: [u8; 4]| 0.2126 * P[2] as f32 + 0.7152 * P[1] as f32 + 0.0722 * P[0] as f32;

	for Warp in drivers() {
		let AssertNoNonFinite = |Img: &[u8], Label: &str| {
			let Bad = Img.as_chunks::<4>().0.iter().filter(|P| **P == [255, 0, 255, 255]).count();
			assert_eq!(Bad, 0, "non-finite magenta pixels in {Label} (warp {Warp})");
		};

		let Plain = render_with(&Stripes, Sw, Sh, Rect, 8.0, &DarkLook, Warp).expect("render plain");
		let DefaultFx = render_with_effects(&Stripes, Sw, Sh, Rect, 8.0, &DarkLook, GlassEffects::default(), Warp).expect("render default");
		let ZeroBu = render_with_effects(
			&Stripes,
			Sw,
			Sh,
			Rect,
			8.0,
			&DarkLook,
			GlassEffects { blur_under: 0.0, blur_under_dark: 1.0, ..GlassEffects::default() },
			Warp,
		)
		.expect("render blur_under=0");
		assert!(DefaultFx == Plain, "GlassEffects::default() must match plain render bit-for-bit (warp {Warp})");
		assert!(ZeroBu == DefaultFx, "blur_under == 0.0 must match GlassEffects::default() bit-for-bit (warp {Warp})");
		AssertNoNonFinite(&ZeroBu, "stripes blur_under=0");

		let AcDark = render_with_effects(
			&MidGrey,
			Sw,
			Sh,
			Rect,
			8.0,
			&DarkLook,
			GlassEffects { acrylic: 1.0, ..GlassEffects::default() },
			Warp,
		)
		.expect("render dark acrylic");
		AssertNoNonFinite(&AcDark, "mid-grey dark acrylic=1.0");
		let PAc = px(&AcDark, Rect.2, Rect.2 / 2, Rect.3 / 2);
		let LAc = LumaOf(PAc);
		assert_eq!(PAc[3], 255, "dark acrylic centre alpha (warp {Warp})");
		assert!(
			(88.0..=98.0).contains(&LAc),
			"dark acrylic over (150,150,150) centre luma {LAc:.2} outside 88..=98 (px={PAc:?}, warp {Warp})"
		);

		let BuDark = render_with_effects(
			&MidGrey,
			Sw,
			Sh,
			Rect,
			8.0,
			&LightLook,
			GlassEffects { blur_under: 1.0, blur_under_dark: 1.0, ..GlassEffects::default() },
			Warp,
		)
		.expect("render dark blur_under");
		AssertNoNonFinite(&BuDark, "mid-grey dark blur_under=1.0");
		let PDark = px(&BuDark, Rect.2, Rect.2 / 2, Rect.3 / 2);
		let LDark = LumaOf(PDark);
		assert_eq!(PDark[3], 255, "dark blur_under centre alpha (warp {Warp})");
		assert!(
			(80.0..=90.0).contains(&LDark),
			"dark blur_under over (150,150,150) with light look centre luma {LDark:.2} outside 80..=90 (px={PDark:?}, warp {Warp})"
		);

		let BuLight = render_with_effects(
			&Black,
			Sw,
			Sh,
			Rect,
			8.0,
			&DarkLook,
			GlassEffects { blur_under: 1.0, blur_under_dark: 0.0, ..GlassEffects::default() },
			Warp,
		)
		.expect("render light blur_under");
		AssertNoNonFinite(&BuLight, "black light blur_under=1.0");
		let PLight = px(&BuLight, Rect.2, Rect.2 / 2, Rect.3 / 2);
		let LLight = LumaOf(PLight);
		assert_eq!(PLight[3], 255, "light blur_under centre alpha (warp {Warp})");
		assert!(
			(130.0..=145.0).contains(&LLight),
			"light blur_under over (0,0,0) with dark look centre luma {LLight:.2} outside 130..=145 (px={PLight:?}, warp {Warp})"
		);

		for (Label, look, Fx) in [
			("stripes dark acrylic", &DarkLook, GlassEffects { acrylic: 1.0, ..GlassEffects::default() }),
			("stripes blur_under dark", &LightLook, GlassEffects { blur_under: 1.0, blur_under_dark: 1.0, ..GlassEffects::default() }),
			("stripes blur_under light", &DarkLook, GlassEffects { blur_under: 1.0, blur_under_dark: 0.0, ..GlassEffects::default() }),
			("stripes blur_under partial", &DarkLook, GlassEffects { blur_under: 0.5, blur_under_dark: 0.5, ..GlassEffects::default() }),
		] {
			let Out = render_with_effects(&Stripes, Sw, Sh, Rect, 8.0, look, Fx, Warp).expect("render stripes");
			AssertNoNonFinite(&Out, Label);
		}
	}

}
