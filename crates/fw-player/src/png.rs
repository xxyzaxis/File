use std::sync::Once;

use filmcraft_codecs::{CodecError, DecodedFrame, VideoDecoder};
use filmcraft_frame::VideoFrame;
use windows::Win32::Graphics::Imaging::{
	CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
	WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};

pub(crate) fn register() {

	static ONCE: Once = Once::new();
	ONCE.call_once(|| filmcraft_codecs::register_video_decoder(|E| (E.format.0 == *b"png ").then(|| Ok(Box::new(PngDecoder) as Box<dyn VideoDecoder>))));

}

struct PngDecoder;

impl VideoDecoder for PngDecoder {
	fn decode(&mut self, Sample: &[u8], Pts: i64) -> filmcraft_codecs::Result<Vec<DecodedFrame>> {

		let (W, H, Rgba) = decode(Sample).map_err(|E| CodecError::Decode(format!("PNG: {E}")))?;
		Ok(vec![DecodedFrame { pts: Pts, frame: VideoFrame::rgba8(W, H, Rgba), draft: false }])

	}
	fn flush(&mut self) -> Vec<DecodedFrame> {
		Vec::new()
	}
	fn reset(&mut self) {}
	fn name(&self) -> &str {
		"PNG"
	}
	fn intra_only(&self) -> bool {
		true
	}
}

thread_local! {
	static FACTORY: Option<IWICImagingFactory> = unsafe {
		let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
		CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
	};
}

fn decode(Png: &[u8]) -> windows::core::Result<(u32, u32, Vec<u8>)> {

	let Some(F) = FACTORY.with(|F| F.clone()) else { return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)) };
	unsafe {
		let Stream = F.CreateStream()?;
		Stream.InitializeFromMemory(Png)?;
		let Dec = F.CreateDecoderFromStream(&Stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
		let Frame = Dec.GetFrame(0)?;
		let (mut W, mut H) = (0u32, 0u32);
		Frame.GetSize(&mut W, &mut H)?;
		let Conv = F.CreateFormatConverter()?;
		Conv.Initialize(&Frame, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
		let mut Data = vec![0u8; W as usize * H as usize * 4];
		Conv.CopyPixels(std::ptr::null(), W * 4, &mut Data)?;
		Ok((W, H, Data))
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	const TWO_PIXELS: &[u8] = &[
		0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
		0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0xF4, 0x22, 0x7F, 0x8A, 0x00, 0x00, 0x00, 0x0F, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0xF8, 0xCF,
		0xC0, 0xF0, 0x1F, 0x08, 0x1B, 0x00, 0x10, 0x79, 0x03, 0x7E, 0xC4, 0x18, 0x72, 0x90, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
		0x42, 0x60, 0x82,
	];

	#[test]
	fn decodes_a_sample_to_straight_rgba() {

		let mut D = PngDecoder;
		let Out = D.decode(TWO_PIXELS, 7).unwrap();
		assert_eq!(Out.len(), 1);
		let F = &Out[0].frame;
		assert_eq!((F.width, F.height, Out[0].pts), (2, 1, 7));
		let filmcraft_frame::PixelData::Rgba8(Px) = &F.data else { panic!("not RGBA") };
		assert_eq!(&Px[..], &[255, 0, 0, 255, 0, 255, 0, 128]);

	}

	#[test]
	fn a_broken_sample_is_an_error() {
		assert!(PngDecoder.decode(&TWO_PIXELS[..40], 0).is_err());
	}
}
