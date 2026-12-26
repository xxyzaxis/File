use std::path::{Path, PathBuf};

use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Imaging::{
	CLSID_WICImagingFactory, IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapEncoderNoCache, WICBitmapTransformRotate90,
	WICBitmapTransformRotate270, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::Storage::EnhancedStorage::PKEY_Photo_Orientation;
use windows::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::PropertiesSystem::{GPS_READWRITE, IPropertyStore, SHGetPropertyStoreFromParsingName};
use windows::core::PCWSTR;

use crate::shell::ensure_com;
use crate::wide::wide;

pub fn can_rotate(P: &Path) -> bool {

	let E = P.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(E.as_str(), "jpg" | "jpeg" | "jfif" | "jpe" | "png" | "bmp" | "tif" | "tiff" | "gif" | "ico" | "heic" | "webp")

}

fn uses_orientation_tag(P: &Path) -> bool {

	let E = P.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(E.as_str(), "jpg" | "jpeg" | "jfif" | "jpe" | "heic")

}

pub fn next_orientation(Cur: u16, Clockwise: bool) -> u16 {

	const CW: [(u16, u16); 8] = [(1, 6), (6, 3), (3, 8), (8, 1), (2, 7), (7, 4), (4, 5), (5, 2)];
	let Cur = if (1..=8).contains(&Cur) { Cur } else { 1 };
	if Clockwise {
		CW.iter().find(|(a, _)| *a == Cur).map_or(6, |(_, B)| *B)
	} else {
		CW.iter().find(|(_, B)| *B == Cur).map_or(8, |(a, _)| *a)
	}

}

pub fn rotate(path: &Path, Clockwise: bool) -> anyhow::Result<()> {

	anyhow::ensure!(can_rotate(path), crate::tr::tr("Bu dosya türü döndürülemez"));
	ensure_com();
	if uses_orientation_tag(path) {
		match rotate_by_tag(path, Clockwise) {
			Ok(()) => return Ok(()),
			Err(E) if is_jpeg(path) => return Err(E),
			Err(_) => {}
		}
	}
	rotate_pixels(path, Clockwise)

}

fn is_jpeg(P: &Path) -> bool {

	let E = P.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(E.as_str(), "jpg" | "jpeg" | "jfif" | "jpe")

}

fn rotate_by_tag(path: &Path, Clockwise: bool) -> anyhow::Result<()> {

	let W = wide(path);
	unsafe {
		let Store: IPropertyStore = SHGetPropertyStoreFromParsingName(PCWSTR(W.as_ptr()), None, GPS_READWRITE)?;
		let Cur = Store.GetValue(&PKEY_Photo_Orientation).ok().and_then(|V| u16::try_from(&V).ok()).unwrap_or(1);
		let Next = next_orientation(Cur, Clockwise);
		Store.SetValue(&PKEY_Photo_Orientation, &PROPVARIANT::from(Next))?;
		Store.Commit()?;
	}
	Ok(())

}

fn rotate_pixels(path: &Path, Clockwise: bool) -> anyhow::Result<()> {

	let Tmp: PathBuf = {
		let mut Name = path.file_name().unwrap_or_default().to_os_string();
		Name.push(".fw-rotate.tmp");
		path.with_file_name(Name)
	};
	let Res = (|| -> anyhow::Result<()> {
		unsafe {
			let F: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
			let Src = wide(path);
			let Dec = F.CreateDecoderFromFilename(PCWSTR(Src.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnLoad)?;
			anyhow::ensure!(Dec.GetFrameCount()? == 1, crate::tr::tr("Çok kareli (animasyonlu) resimler döndürülemez"));
			let Container = Dec.GetContainerFormat()?;
			let Frame = Dec.GetFrame(0)?;
			let Pixels = F.CreateBitmapFromSource(&Frame, WICBitmapCacheOnLoad)?;
			let Rot = F.CreateBitmapFlipRotator()?;
			Rot.Initialize(&Pixels, if Clockwise { WICBitmapTransformRotate90 } else { WICBitmapTransformRotate270 })?;
			let (mut W, mut H) = (0u32, 0u32);
			Rot.GetSize(&mut W, &mut H)?;
			let mut Fmt = Frame.GetPixelFormat()?;
			let (mut Dx, mut Dy) = (0f64, 0f64);
			let _ = Frame.GetResolution(&mut Dx, &mut Dy);

			let Stream = F.CreateStream()?;
			let Tw = wide(&Tmp);
			Stream.InitializeFromFilename(PCWSTR(Tw.as_ptr()), GENERIC_WRITE.0)?;
			let Enc = F.CreateEncoder(&Container, std::ptr::null())?;
			Enc.Initialize(&Stream, WICBitmapEncoderNoCache)?;
			let mut Fe = None;
			let mut Props = None;
			Enc.CreateNewFrame(&mut Fe, &mut Props)?;
			let Fe = Fe.ok_or_else(|| anyhow::anyhow!("encoder frame"))?;
			Fe.Initialize(Props.as_ref())?;
			Fe.SetSize(W, H)?;
			if Dx > 0. && Dy > 0. {
				let _ = Fe.SetResolution(Dy, Dx);
			}
			Fe.SetPixelFormat(&mut Fmt)?;
			Fe.WriteSource(&Rot, std::ptr::null())?;
			Fe.Commit()?;
			Enc.Commit()?;
		}
		Ok(())
	})();
	if let Err(E) = Res {
		let _ = std::fs::remove_file(&Tmp);
		return Err(E);
	}
	let (Pw, Tw) = (wide(path), wide(&Tmp));
	let R = unsafe { ReplaceFileW(PCWSTR(Pw.as_ptr()), PCWSTR(Tw.as_ptr()), PCWSTR::null(), REPLACEFILE_IGNORE_MERGE_ERRORS, None, None) };
	if let Err(E) = R {
		let _ = std::fs::remove_file(&Tmp);
		anyhow::bail!(crate::tr::tr("Resim değiştirilemedi: {error}").replace("{error}", &E.to_string()));
	}
	Ok(())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn orientation_cycle() {

		let mut O = 1;
		for _ in 0..4 {
			O = next_orientation(O, true);
		}
		assert_eq!(O, 1);
		assert_eq!(next_orientation(1, true), 6);
		assert_eq!(next_orientation(1, false), 8);
		assert_eq!(next_orientation(next_orientation(5, true), false), 5);

	}

	#[test]
	fn rotates_jpeg_by_tag() {

		use windows::Win32::Graphics::Imaging::{GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR, WICBitmapCacheOnLoad};
		ensure_com();
		let Dir = std::env::temp_dir().join(format!("fw-rotate-jpg-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("t.jpg");
		unsafe {
			let F: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
			let Bmp = F.CreateBitmap(16, 8, &GUID_WICPixelFormat24bppBGR, WICBitmapCacheOnLoad).unwrap();
			let Stream = F.CreateStream().unwrap();
			let Pw = wide(&P);
			Stream.InitializeFromFilename(PCWSTR(Pw.as_ptr()), GENERIC_WRITE.0).unwrap();
			let Enc = F.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null()).unwrap();
			Enc.Initialize(&Stream, WICBitmapEncoderNoCache).unwrap();
			let (mut Fe, mut Props) = (None, None);
			Enc.CreateNewFrame(&mut Fe, &mut Props).unwrap();
			let Fe = Fe.unwrap();
			Fe.Initialize(Props.as_ref()).unwrap();
			Fe.SetSize(16, 8).unwrap();
			let mut Fmt = GUID_WICPixelFormat24bppBGR;
			Fe.SetPixelFormat(&mut Fmt).unwrap();
			Fe.WriteSource(&Bmp, std::ptr::null()).unwrap();
			Fe.Commit().unwrap();
			Enc.Commit().unwrap();
		}
		let Orient = || unsafe {
			let W = wide(&P);
			let S: IPropertyStore =
				SHGetPropertyStoreFromParsingName(PCWSTR(W.as_ptr()), None, windows::Win32::UI::Shell::PropertiesSystem::GPS_DEFAULT).unwrap();
			S.GetValue(&PKEY_Photo_Orientation).ok().and_then(|V| u16::try_from(&V).ok()).unwrap_or(1)
		};
		rotate(&P, true).unwrap();
		assert_eq!(Orient(), 6);
		rotate(&P, false).unwrap();
		rotate(&P, false).unwrap();
		assert_eq!(Orient(), 8);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn rotates_bmp_pixels() {

		let Dir = std::env::temp_dir().join(format!("fw-rotate-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("t.bmp");
		let (W, H) = (3u32, 2u32);
		let Row = ((W * 3 + 3) / 4) * 4;
		let mut Px = vec![255u8; (Row * H) as usize];
		let Top = (Row * (H - 1)) as usize;
		Px[Top..Top + 3].copy_from_slice(&[0, 0, 255]);
		let mut F = Vec::new();
		F.extend_from_slice(b"BM");
		F.extend_from_slice(&(54 + Px.len() as u32).to_le_bytes());
		F.extend_from_slice(&[0; 4]);
		F.extend_from_slice(&54u32.to_le_bytes());
		F.extend_from_slice(&40u32.to_le_bytes());
		F.extend_from_slice(&(W as i32).to_le_bytes());
		F.extend_from_slice(&(H as i32).to_le_bytes());
		F.extend_from_slice(&1u16.to_le_bytes());
		F.extend_from_slice(&24u16.to_le_bytes());
		F.extend_from_slice(&[0; 24]);
		F.extend_from_slice(&Px);
		std::fs::write(&P, &F).unwrap();

		rotate(&P, true).unwrap();
		let Out = std::fs::read(&P).unwrap();
		let Ow = i32::from_le_bytes(Out[18..22].try_into().unwrap());
		let Oh = i32::from_le_bytes(Out[22..26].try_into().unwrap()).abs();
		assert_eq!((Ow, Oh), (2, 3));
		assert!(!Dir.join("t.bmp.fw-rotate.tmp").exists());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
