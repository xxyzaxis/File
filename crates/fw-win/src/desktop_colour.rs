use std::path::Path;

pub const COLOUR_FILE: &str = "desktop-colour.txt";
pub const ORIGINAL_FILE: &str = "desktop-colour-original.txt";

pub fn format(Rgb: (u8, u8, u8)) -> String {
	format!("{} {} {}", Rgb.0, Rgb.1, Rgb.2)
}

pub fn parse(S: &str) -> Option<(u8, u8, u8)> {

	let mut It = S.split_whitespace().map(|P| P.parse::<u8>().ok());
	let Rgb = (It.next()??, It.next()??, It.next()??);
	It.next().is_none().then_some(Rgb)

}

pub fn average(Bgra: &[u8]) -> Option<(u8, u8, u8)> {

	let Pixels = Bgra.len() / 4;
	if Pixels == 0 {
		return None;
	}
	let Step = (Pixels / 4096).max(1);
	let (mut R, mut G, mut B, mut N) = (0u64, 0u64, 0u64, 0u64);
	for Px in Bgra.chunks_exact(4).step_by(Step) {
		B += Px[0] as u64;
		G += Px[1] as u64;
		R += Px[2] as u64;
		N += 1;
	}
	Some(((R / N) as u8, (G / N) as u8, (B / N) as u8))

}

pub fn read_kept(Dir: &Path) -> Option<(u8, u8, u8)> {
	parse(&std::fs::read_to_string(Dir.join(COLOUR_FILE)).ok()?)
}

pub fn paint_session(Rgb: (u8, u8, u8)) -> bool {

	use windows::Win32::Foundation::COLORREF;
	use windows::Win32::Graphics::Gdi::{COLOR_BACKGROUND, SetSysColors};
	let Index = [COLOR_BACKGROUND.0];
	let Colour = [COLORREF(Rgb.0 as u32 | (Rgb.1 as u32) << 8 | (Rgb.2 as u32) << 16)];
	unsafe { SetSysColors(1, Index.as_ptr(), Colour.as_ptr()) }.is_ok()

}

fn wallpaper_is_a_picture() -> bool {
	windows_registry::CURRENT_USER.open(r"Control Panel\Desktop").ok().and_then(|K| K.get_string("WallPaper").ok()).is_some_and(|W| !W.trim().is_empty())
}

pub fn style_shows_background(Style: &str, Tile: &str) -> bool {
	match Style.trim() {
		"6" => true,
		"0" | "" => Tile.trim() != "1",
		_ => false,
	}
}

fn background_shows() -> bool {

	let Ok(K) = windows_registry::CURRENT_USER.open(r"Control Panel\Desktop") else { return false };
	style_shows_background(&K.get_string("WallpaperStyle").unwrap_or_default(), &K.get_string("TileWallpaper").unwrap_or_default())

}

fn registry_value() -> Option<String> {
	windows_registry::CURRENT_USER.open(r"Control Panel\Colors").ok()?.get_string("Background").ok()
}

fn set_registry_value(V: &str) -> bool {
	windows_registry::CURRENT_USER.create(r"Control Panel\Colors").and_then(|K| K.set_string("Background", V)).is_ok()
}

pub fn keep(Dir: &Path, Rgb: (u8, u8, u8)) -> bool {

	let Text = format(Rgb);
	if wallpaper_is_a_picture() && background_shows() {
		if give_back(Dir) {
			log::info!("desktop: the wallpaper leaves the background colour seen around it; the user's own colour is back");
		}
		let Theirs = registry_value().and_then(|V| parse(&V)).unwrap_or(Rgb);
		let _ = std::fs::write(Dir.join(COLOUR_FILE), format(Theirs));
		return false;
	}
	let _ = std::fs::write(Dir.join(COLOUR_FILE), &Text);
	if !wallpaper_is_a_picture() {
		return false;
	}
	let Now = registry_value().unwrap_or_default();
	if parse(&Now) == Some(Rgb) {
		return false;
	}
	let Original = Dir.join(ORIGINAL_FILE);
	if !Original.exists() && std::fs::write(&Original, &Now).is_err() {
		return false;
	}
	set_registry_value(&Text)

}

pub fn give_back(Dir: &Path) -> bool {

	let Original = Dir.join(ORIGINAL_FILE);
	let Ok(Theirs) = std::fs::read_to_string(&Original) else { return false };
	let Ours = read_kept(Dir);
	let Now = registry_value();
	let Restored = match (Now.as_deref().and_then(parse), Ours) {
		(Some(N), Some(O)) if N == O => set_registry_value(&Theirs),
		_ => false,
	};
	let _ = std::fs::remove_file(&Original);
	Restored

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn colours_are_read_and_written_as_the_registry_writes_them() {

		assert_eq!(parse("195 0 82"), Some((195, 0, 82)));
		assert_eq!(parse(" 1  2 3 "), Some((1, 2, 3)));
		assert_eq!(parse("1 2"), None);
		assert_eq!(parse("1 2 3 4"), None);
		assert_eq!(parse("256 0 0"), None);
		assert_eq!(format((195, 0, 82)), "195 0 82");

	}

	#[test]
	fn the_average_is_of_the_pixels_in_bgra_order() {

		let Px = [255, 0, 0, 255, 0, 0, 255, 255];
		assert_eq!(average(&Px), Some((127, 0, 127)));
		assert_eq!(average(&[]), None);
		let Green = [0u8, 200, 0, 255].repeat(100_000);
		assert_eq!(average(&Green), Some((0, 200, 0)));

	}

	#[test]
	fn fit_and_center_show_the_background_colour() {

		assert!(style_shows_background("6", "0"), "Fit");
		assert!(style_shows_background("0", "0"), "Center");
		assert!(style_shows_background("0", ""), "Center, no tile value");
		assert!(!style_shows_background("0", "1"), "Tile");
		for Covers in ["10", "2", "22"] {
			assert!(!style_shows_background(Covers, "0"), "{Covers}");
		}

	}
}
