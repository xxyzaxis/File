use std::collections::HashSet;
use windows::core::w;
use windows::Win32::Graphics::DirectWrite::{
	DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
	DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
};

pub fn mapped(Characters: impl Iterator<Item = char>) -> Option<HashSet<char>> {

	let mut Points: Vec<u32> = Characters.map(u32::from).collect();
	Points.sort_unstable();
	Points.dedup();
	let mut Glyphs = vec![0u16; Points.len()];
	unsafe {
		let Factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
		let mut Collection = None;
		Factory.GetSystemFontCollection(&mut Collection, false).ok()?;
		let Collection = Collection?;
		let mut Index = 0;
		let mut Exists = Default::default();
		Collection.FindFamilyName(w!("Segoe UI Emoji"), &mut Index, &mut Exists).ok()?;
		if !Exists.as_bool() { return None; }
		let Family = Collection.GetFontFamily(Index).ok()?;
		let Font = Family.GetFirstMatchingFont(
			DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
		).ok()?;
		let Face = Font.CreateFontFace().ok()?;
		Face.GetGlyphIndices(Points.as_ptr(), Points.len() as u32, Glyphs.as_mut_ptr()).ok()?;
	}
	Some(Points.into_iter().zip(Glyphs).filter(|&(_, Glyph)| Glyph != 0)
		.filter_map(|(Point, _)| char::from_u32(Point)).collect())

}
