#[cfg(windows)]
fn main() {

	use windows::Win32::Graphics::Direct3D11::*;
	let G = rustdecoder::d3d11::Gpu::open_any().expect("gpu");
	println!("adapter: {}", G.adapter_name);
	unsafe {
		let N = G.video_device.GetVideoDecoderProfileCount();
		for I in 0..N {
			let P = G.video_device.GetVideoDecoderProfile(I).unwrap();
			let Name = if P == D3D11_DECODER_PROFILE_MPEG2_VLD {
				"MPEG2_VLD"
			} else if P == D3D11_DECODER_PROFILE_MPEG2and1_VLD {
				"MPEG2and1_VLD"
			} else if P == D3D11_DECODER_PROFILE_MPEG2_IDCT {
				"MPEG2_IDCT"
			} else if P == D3D11_DECODER_PROFILE_MPEG2_MOCOMP {
				"MPEG2_MOCOMP"
			} else {
				""
			};
			println!("{P:?} {Name}");
		}
	}

}

#[cfg(not(windows))]
fn main() {}
