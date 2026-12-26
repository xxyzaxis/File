use std::path::Path;

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::PropertiesSystem::{
	GPS_BESTEFFORT, GPS_OPENSLOWITEM, IPropertyStore, PDFF_DEFAULT, PSFormatForDisplayAlloc,
	SHGetPropertyStoreFromParsingName,
};
use windows::core::PCWSTR;

use crate::shell::ensure_com;
use crate::wide::wide;

fn wanted() -> Vec<(&'static str, PROPERTYKEY)> {
	vec![
		("Süre", PKEY_Media_Duration),
		("Çözünürlük", PKEY_Video_FrameWidth),
		("Kare hızı", PKEY_Video_FrameRate),
		("Video bit hızı", PKEY_Video_EncodingBitrate),
		("Toplam bit hızı", PKEY_Video_TotalBitrate),
		("Ses bit hızı", PKEY_Audio_EncodingBitrate),
		("Örnekleme", PKEY_Audio_SampleRate),
		("Kanal", PKEY_Audio_ChannelCount),
		("Boyutlar", PKEY_Image_Dimensions),
		("Bit derinliği", PKEY_Image_BitDepth),
		("Kamera", PKEY_Photo_CameraModel),
		("Çekim tarihi", PKEY_Photo_DateTaken),
		("Sanatçı", PKEY_Music_Artist),
		("Albüm", PKEY_Music_AlbumTitle),
		("Yıl", PKEY_Media_Year),
		("Başlık", PKEY_Title),
		("Sayfa", PKEY_Document_PageCount),
		("Yazar", PKEY_Author),
		("Yorumlar", PKEY_Comment),
	]
}

fn display(Store: &IPropertyStore, Key: &PROPERTYKEY) -> Option<String> {
	unsafe {
		let Pv = Store.GetValue(Key).ok()?;
		let S = PSFormatForDisplayAlloc(Key, &Pv, PDFF_DEFAULT).ok()?;
		let Out = S.to_string().ok();
		CoTaskMemFree(Some(S.0 as *const _));
		Out.map(|V| V.trim().to_string()).filter(|V| !V.is_empty())
	}
}

pub fn media_props(path: &Path) -> Vec<(&'static str, String)> {

	ensure_com();
	let W = wide(path);
	let Store: IPropertyStore =
		match unsafe { SHGetPropertyStoreFromParsingName(PCWSTR(W.as_ptr()), None, GPS_BESTEFFORT | GPS_OPENSLOWITEM) } {
			Ok(S) => S,
			Err(_) => return Vec::new(),
		};
	let mut Out = Vec::new();
	for (Label, Key) in wanted() {
		if Key == PKEY_Video_FrameWidth {
			if let (Some(Wd), Some(H)) = (display(&Store, &PKEY_Video_FrameWidth), display(&Store, &PKEY_Video_FrameHeight)) {
				Out.push((Label, format!("{Wd} × {H}")));
			}
			continue;
		}
		if let Some(V) = display(&Store, &Key) {
			Out.push((Label, V));
		}
	}
	Out

}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Editable {
	pub title: String,
	pub subject: String,
	pub tags: String,
	pub comment: String,
	pub authors: String,
}

fn editable_keys() -> [PROPERTYKEY; 5] {
	[PKEY_Title, PKEY_Subject, PKEY_Keywords, PKEY_Comment, PKEY_Author]
}

pub fn editable(path: &Path) -> Option<Editable> {

	use windows::Win32::UI::Shell::PropertiesSystem::{GPS_READWRITE, IPropertyStoreCapabilities};
	use windows::core::Interface;
	ensure_com();
	let W = wide(path);
	let Store: IPropertyStore = unsafe { SHGetPropertyStoreFromParsingName(PCWSTR(W.as_ptr()), None, GPS_READWRITE) }.ok()?;
	let Caps: IPropertyStoreCapabilities = Store.cast().ok()?;
	let Writable = |K: &PROPERTYKEY| unsafe { Caps.IsPropertyWritable(K) }.is_ok();
	let Keys = editable_keys();
	if !Keys.iter().any(Writable) {
		return None;
	}
	let Get = |K: &PROPERTYKEY| display(&Store, K).unwrap_or_default();
	Some(Editable { title: Get(&Keys[0]), subject: Get(&Keys[1]), tags: Get(&Keys[2]), comment: Get(&Keys[3]), authors: Get(&Keys[4]) })

}

pub fn set_editable(path: &Path, Old: &Editable, New: &Editable) -> anyhow::Result<()> {

	use windows::Win32::System::Com::StructuredStorage::{InitPropVariantFromStringAsVector, PROPVARIANT};
	use windows::Win32::UI::Shell::PropertiesSystem::{GPS_READWRITE, PSCoerceToCanonicalValue};
	ensure_com();
	let W = wide(path);
	let Store: IPropertyStore = unsafe { SHGetPropertyStoreFromParsingName(PCWSTR(W.as_ptr()), None, GPS_READWRITE) }?;
	let Pairs = [(&Old.title, &New.title), (&Old.subject, &New.subject), (&Old.tags, &New.tags), (&Old.comment, &New.comment), (&Old.authors, &New.authors)];
	let mut Changed = false;
	for (Key, (Was, Now)) in editable_keys().iter().zip(Pairs) {
		if Was == Now {
			continue;
		}
		let Text = Now.trim();
		let mut Pv = if Text.is_empty() {
			PROPVARIANT::default()
		} else {
			let Wt = wide(Text);
			unsafe { InitPropVariantFromStringAsVector(PCWSTR(Wt.as_ptr())) }?
		};
		if !Text.is_empty() {
			unsafe { PSCoerceToCanonicalValue(Key, &mut Pv) }?;
		}
		unsafe { Store.SetValue(Key, &Pv) }?;
		Changed = true;
	}
	if Changed {
		unsafe { Store.Commit() }?;
	}
	Ok(())

}

#[cfg(test)]
mod tests {
	#[test]
	fn descriptive_fields_are_written_into_the_file() {

		use super::{Editable, editable, set_editable};
		let Dir = std::env::temp_dir().join(format!("fw-props-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Jpg = Dir.join("a.jpg");
		image::RgbImage::from_pixel(8, 8, image::Rgb([200, 80, 20])).save(&Jpg).unwrap();
		let Was = editable(&Jpg).expect("a JPEG has writable properties");
		assert_eq!(Was, Editable::default());
		let New = Editable { title: "Gün batımı".into(), tags: "tatil; deniz".into(), comment: "ilk deneme".into(), ..Default::default() };
		set_editable(&Jpg, &Was, &New).unwrap();
		let Now = editable(&Jpg).unwrap();
		assert_eq!((Now.title.as_str(), Now.tags.as_str(), Now.comment.as_str()), ("Gün batımı", "tatil; deniz", "ilk deneme"));
		set_editable(&Jpg, &Now, &Editable { title: String::new(), ..Now.clone() }).unwrap();
		let Last = editable(&Jpg).unwrap();
		assert_eq!((Last.title.as_str(), Last.tags.as_str()), ("", "tatil; deniz"));
		assert_eq!(image::image_dimensions(&Jpg).unwrap(), (8, 8));
		let Txt = Dir.join("a.txt");
		std::fs::write(&Txt, b"x").unwrap();
		assert_eq!(editable(&Txt), None);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn image_dimensions() {

		let Jpg = std::fs::read_dir(r"C:\Windows\Web\Wallpaper\Windows")
			.ok()
			.and_then(|mut D| D.find_map(|E| E.ok().map(|E| E.path()).filter(|P| P.extension().is_some_and(|X| X == "jpg"))));
		if let Some(P) = Jpg {
			let Props = super::media_props(&P);
			assert!(Props.iter().any(|(l, _)| *l == "Boyutlar"), "{Props:?}");
		}

	}
}
