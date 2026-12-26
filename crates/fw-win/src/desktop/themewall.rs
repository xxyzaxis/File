use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ThemeWallpaper {
	pub path: String,
	pub style: Option<String>,
	pub tile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeSlideshow {
	pub pictures: Vec<PathBuf>,
	pub interval_ms: u64,
	pub shuffle: bool,
}

pub fn decode(Bytes: &[u8]) -> String {

	if Bytes.len() >= 2 && Bytes[0] == 0xFF && Bytes[1] == 0xFE {
		let Units: Vec<u16> = Bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
		return String::from_utf16_lossy(&Units);
	}
	let Bytes = Bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(Bytes);
	String::from_utf8_lossy(Bytes).into_owned()

}

pub fn wallpaper_of(Text: &str) -> Option<ThemeWallpaper> {

	let w = desktop_settings(Text);
	(!w.path.is_empty()).then_some(w)

}

fn desktop_settings(Text: &str) -> ThemeWallpaper {

	let mut Inside = false;
	let mut w = ThemeWallpaper::default();
	for Line in Text.lines() {
		let Line = Line.trim();
		if Line.starts_with('[') {
			Inside = Line.eq_ignore_ascii_case(r"[Control Panel\Desktop]");
			continue;
		}
		if !Inside || Line.starts_with(';') {
			continue;
		}
		let Some((Key, Value)) = Line.split_once('=') else { continue };
		let (Key, Value) = (Key.trim(), Value.trim().trim_matches('"').to_string());
		if Key.eq_ignore_ascii_case("Wallpaper") {
			w.path = Value;
		} else if Key.eq_ignore_ascii_case("WallpaperStyle") {
			w.style = Some(Value);
		} else if Key.eq_ignore_ascii_case("TileWallpaper") {
			w.tile = Some(Value);
		}
	}
	w

}

pub fn slideshow_of(Text: &str, Var: &dyn Fn(&str) -> Option<String>) -> Option<ThemeSlideshow> {

	let mut Inside = false;
	let mut Root = None;
	let mut IntervalMs = 1_800_000;
	let mut Shuffle = false;
	let mut Items = Vec::new();
	for Line in Text.lines() {
		let Line = Line.trim();
		if Line.starts_with('[') {
			Inside = Line.eq_ignore_ascii_case("[Slideshow]");
			continue;
		}
		if !Inside || Line.starts_with(';') {
			continue;
		}
		let Some((Key, Value)) = Line.split_once('=') else { continue };
		let (Key, Value) = (Key.trim(), Value.trim().trim_matches('"'));
		if Key.eq_ignore_ascii_case("ImagesRootPath") {
			Root = Some(PathBuf::from(expand(Value, Var)));
		} else if Key.eq_ignore_ascii_case("Interval") {
			IntervalMs = Value.parse::<u64>().ok().filter(|N| *N > 0).unwrap_or(IntervalMs);
		} else if Key.eq_ignore_ascii_case("Shuffle") {
			Shuffle = Value == "1";
		} else if Key.len() > 8
			&& Key.get(..4).is_some_and(|S| S.eq_ignore_ascii_case("Item"))
			&& Key.get(Key.len() - 4..).is_some_and(|S| S.eq_ignore_ascii_case("Path"))
			&& let Ok(Index) = Key[4..Key.len() - 4].parse::<usize>()
		{
			let path = PathBuf::from(expand(Value, Var));
			if path.is_file() && is_wallpaper_file(&path) {
				Items.push((Index, path));
			}
		}
	}
	Items.sort_by_key(|(Index, _)| *Index);
	let mut Pictures: Vec<PathBuf> = Items.into_iter().map(|(_, path)| path).collect();
	if Pictures.is_empty() {
		let Dir = Root?;
		let mut Entries: Vec<PathBuf> = std::fs::read_dir(Dir).ok()?.filter_map(Result::ok).map(|E| E.path()).filter(|P| P.is_file() && is_wallpaper_file(P)).collect();
		Entries.sort();
		Pictures = Entries;
	}
	(!Pictures.is_empty()).then_some(ThemeSlideshow { pictures: Pictures, interval_ms: IntervalMs.max(1_000), shuffle: Shuffle })

}

fn is_wallpaper_file(path: &Path) -> bool {
	path.extension()
		.and_then(|E| E.to_str())
		.is_some_and(|E| matches!(E.to_ascii_lowercase().as_str(), "bmp" | "gif" | "jpe" | "jpeg" | "jpg" | "jxr" | "png" | "tif" | "tiff" | "webp"))
}

fn same_path(A: &Path, b: &Path) -> bool {
	A.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

pub fn shows_slideshow(Slideshow: &ThemeSlideshow, Current: Option<&Path>) -> bool {
	Current.is_some_and(|c| fw_core::desktop::wallpaper::is_transcoded_copy(c) || Slideshow.pictures.iter().any(|P| same_path(P, c)))
}

pub fn next_picture(Slideshow: &ThemeSlideshow, Current: Option<&Path>, Seed: u64) -> Option<PathBuf> {

	if Slideshow.pictures.is_empty() {
		return None;
	}
	let CurrentIndex = Current.and_then(|P| Slideshow.pictures.iter().position(|Candidate| same_path(Candidate, P)));
	if Slideshow.shuffle && Slideshow.pictures.len() > 1 {
		let Index = match CurrentIndex {
			Some(I) => {
				let Offset = Seed as usize % (Slideshow.pictures.len() - 1);
				(I + 1 + Offset) % Slideshow.pictures.len()
			}
			None => Seed as usize % Slideshow.pictures.len(),
		};
		return Some(Slideshow.pictures[Index].clone());
	}
	let Next = CurrentIndex.map_or(0, |I| (I + 1) % Slideshow.pictures.len());
	Some(Slideshow.pictures[Next].clone())

}

pub fn expand(S: &str, Var: &dyn Fn(&str) -> Option<String>) -> String {

	let mut Out = String::new();
	let mut Rest = S;
	while let Some(Start) = Rest.find('%') {
		Out.push_str(&Rest[..Start]);
		let After = &Rest[Start + 1..];
		match After.find('%') {
			Some(End) if End > 0 => {
				let Name = &After[..End];
				match Var(Name) {
					Some(V) => Out.push_str(&V),
					None => {
						Out.push('%');
						Out.push_str(Name);
						Out.push('%');
					}
				}
				Rest = &After[End + 1..];
			}
			_ => {
				Out.push('%');
				Rest = After;
			}
		}
	}
	Out.push_str(Rest);
	Out

}

pub fn current_theme() -> Option<PathBuf> {
	windows_registry::CURRENT_USER
		.open(r"Software\Microsoft\Windows\CurrentVersion\Themes")
		.ok()?
		.get_string("CurrentTheme")
		.ok()
		.filter(|S| !S.trim().is_empty())
		.map(PathBuf::from)
}

pub fn apply(Theme: &Path) -> Result<PathBuf, String> {

	let Bytes = std::fs::read(Theme).map_err(|E| format!("the theme could not be read: {E}"))?;
	let Text = decode(&Bytes);
	let Some(w) = wallpaper_of(&Text) else { return Err("the theme names no single picture".into()) };
	let Picture = PathBuf::from(expand(&w.path, &|N| std::env::var(N).ok()));
	if !Picture.is_file() {
		return Err("the theme's picture is not there".into());
	}
	apply_picture(&w, &Picture)?;
	Ok(Picture)

}

pub fn slideshow(Theme: &Path) -> Result<Option<ThemeSlideshow>, String> {

	let Bytes = std::fs::read(Theme).map_err(|E| format!("the theme could not be read: {E}"))?;
	Ok(slideshow_of(&decode(&Bytes), &|N| std::env::var(N).ok()))

}

pub fn current_wallpaper() -> Option<PathBuf> {
	windows_registry::CURRENT_USER
		.open(r"Control Panel\Desktop")
		.ok()?
		.get_string("WallPaper")
		.ok()
		.filter(|S| !S.trim().is_empty())
		.map(PathBuf::from)
}

pub fn windows_slideshow_active() -> bool {

	let BackgroundType = windows_registry::CURRENT_USER
		.open(fw_core::desktop::wallpaper::KEY_WALLPAPERS)
		.ok()
		.and_then(|Key| Key.get_u32("BackgroundType").ok());
	background_type_is_slideshow(BackgroundType)

}

fn background_type_is_slideshow(BackgroundType: Option<u32>) -> bool {
	BackgroundType == Some(2)
}

pub fn apply_slideshow_picture(Theme: &Path, Picture: &Path) -> Result<PathBuf, String> {

	let Bytes = std::fs::read(Theme).map_err(|E| format!("the theme could not be read: {E}"))?;
	let w = desktop_settings(&decode(&Bytes));
	if !Picture.is_file() {
		return Err("the slideshow picture is not there".into());
	}
	apply_picture(&w, Picture)?;
	Ok(Picture.to_path_buf())

}

fn apply_picture(w: &ThemeWallpaper, Picture: &Path) -> Result<(), String> {

	if let Ok(Desk) = windows_registry::CURRENT_USER.create(r"Control Panel\Desktop") {
		if let Some(Style) = &w.style {
			let _ = Desk.set_string("WallpaperStyle", Style);
		}
		if let Some(Tile) = &w.tile {
			let _ = Desk.set_string("TileWallpaper", Tile);
		}
	}
	crate::fileactions::set_wallpaper(Picture).map_err(|E| format!("Windows did not take the picture: {E}"))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_the_windows_slideshow_background_type_enables_rotation() {

		assert!(!background_type_is_slideshow(None));
		assert!(!background_type_is_slideshow(Some(0)));
		assert!(!background_type_is_slideshow(Some(1)));
		assert!(background_type_is_slideshow(Some(2)));
		assert!(!background_type_is_slideshow(Some(3)));

	}

	#[test]
	fn the_desktop_section_gives_the_picture_and_its_style() {

		let w = wallpaper_of("; Copyright\r\n[Theme]\r\nDisplayName=@x\r\n[Control Panel\\Desktop]\r\nWallpaper=%SystemRoot%\\web\\wallpaper\\Windows\\img19.jpg\r\nTileWallpaper=0\r\nWallpaperStyle=10\r\n[VisualStyles]\r\nWallpaper=not this one\r\n").unwrap();
		assert_eq!(w.path, r"%SystemRoot%\web\wallpaper\Windows\img19.jpg");
		assert_eq!(w.style.as_deref(), Some("10"));
		assert_eq!(w.tile.as_deref(), Some("0"));

	}

	#[test]
	fn a_theme_without_a_picture_gives_none() {

		assert_eq!(wallpaper_of("[Control Panel\\Desktop]\r\nWallpaper=\r\n[Slideshow]\r\nInterval=60000\r\n"), None);
		assert_eq!(wallpaper_of("[Theme]\r\nWallpaper=x.jpg\r\n"), None, "only the desktop section counts");

	}

	#[test]
	fn utf16_and_utf8_files_read_the_same() {

		let mut Utf16 = vec![0xFF, 0xFE];
		for U in "; Copyright\r\n[Theme]\r\nDisplayName=@x\r\n[Control Panel\\Desktop]\r\nWallpaper=%SystemRoot%\\web\\wallpaper\\Windows\\img19.jpg\r\nTileWallpaper=0\r\nWallpaperStyle=10\r\n[VisualStyles]\r\nWallpaper=not this one\r\n".encode_utf16() {
			Utf16.extend_from_slice(&U.to_le_bytes());
		}
		assert_eq!(decode(&Utf16), "; Copyright\r\n[Theme]\r\nDisplayName=@x\r\n[Control Panel\\Desktop]\r\nWallpaper=%SystemRoot%\\web\\wallpaper\\Windows\\img19.jpg\r\nTileWallpaper=0\r\nWallpaperStyle=10\r\n[VisualStyles]\r\nWallpaper=not this one\r\n");
		let mut Bom = vec![0xEF, 0xBB, 0xBF];
		Bom.extend_from_slice("; Copyright\r\n[Theme]\r\nDisplayName=@x\r\n[Control Panel\\Desktop]\r\nWallpaper=%SystemRoot%\\web\\wallpaper\\Windows\\img19.jpg\r\nTileWallpaper=0\r\nWallpaperStyle=10\r\n[VisualStyles]\r\nWallpaper=not this one\r\n".as_bytes());
		assert_eq!(decode(&Bom), "; Copyright\r\n[Theme]\r\nDisplayName=@x\r\n[Control Panel\\Desktop]\r\nWallpaper=%SystemRoot%\\web\\wallpaper\\Windows\\img19.jpg\r\nTileWallpaper=0\r\nWallpaperStyle=10\r\n[VisualStyles]\r\nWallpaper=not this one\r\n");
		assert_eq!(decode("; Copyright\r\n[Theme]\r\nDisplayName=@x\r\n[Control Panel\\Desktop]\r\nWallpaper=%SystemRoot%\\web\\wallpaper\\Windows\\img19.jpg\r\nTileWallpaper=0\r\nWallpaperStyle=10\r\n[VisualStyles]\r\nWallpaper=not this one\r\n".as_bytes()), "; Copyright\r\n[Theme]\r\nDisplayName=@x\r\n[Control Panel\\Desktop]\r\nWallpaper=%SystemRoot%\\web\\wallpaper\\Windows\\img19.jpg\r\nTileWallpaper=0\r\nWallpaperStyle=10\r\n[VisualStyles]\r\nWallpaper=not this one\r\n");

	}

	#[test]
	fn variables_are_expanded_and_unknown_ones_kept() {

		let Var = |N: &str| (N.eq_ignore_ascii_case("SystemRoot")).then(|| r"C:\Windows".to_string());
		assert_eq!(expand(r"%SystemRoot%\web\a.jpg", &Var), r"C:\Windows\web\a.jpg");
		assert_eq!(expand(r"%Nope%\a.jpg", &Var), r"%Nope%\a.jpg");
		assert_eq!(expand("100% sure", &Var), "100% sure");
		assert_eq!(expand(r"C:\plain.jpg", &Var), r"C:\plain.jpg");

	}

	#[test]
	fn slideshow_reads_explicit_items_in_numeric_order_and_uses_windows_interval() {

		let Dir = std::env::temp_dir().join(format!("fw-theme-slideshow-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let First = Dir.join("first.jpg");
		let Second = Dir.join("second.png");
		std::fs::write(&First, b"").unwrap();
		std::fs::write(&Second, b"").unwrap();
		let Text = format!(
			"[Slideshow]\r\nInterval=60000\r\nShuffle=1\r\nItem10Path={}\r\nItem2Path={}\r\n[Control Panel\\Desktop]\r\nWallpaper=ignored.jpg\r\n",
			First.display(),
			Second.display()
		);
		let Slideshow = slideshow_of(&Text, &|_| None).unwrap();
		assert_eq!(Slideshow.pictures, vec![Second.clone(), First.clone()]);
		assert_eq!(Slideshow.interval_ms, 60_000);
		assert!(Slideshow.shuffle);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn slideshow_reads_sorted_files_from_its_root_and_never_turns_faster_than_a_second() {

		let Dir = std::env::temp_dir().join(format!("fw-theme-slideshow-root-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let First = Dir.join("a.jpg");
		let Second = Dir.join("b.png");
		std::fs::write(&Second, b"").unwrap();
		std::fs::write(&First, b"").unwrap();
		let Text = format!("[Slideshow]\r\nImagesRootPath={}\r\nInterval=0\r\n", Dir.display());
		let Slideshow = slideshow_of(&Text, &|_| None).unwrap();
		assert_eq!(Slideshow.pictures, vec![First, Second]);
		assert_eq!(Slideshow.interval_ms, 1_800_000, "no usable interval: Windows' half an hour");
		let Quick = slideshow_of(&Text.replace("Interval=0", "Interval=5"), &|_| None).unwrap();
		assert_eq!(Quick.interval_ms, 1_000);
		assert!(!Slideshow.shuffle);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_picture_the_user_chose_is_not_part_of_the_slideshow() {

		let S = ThemeSlideshow { pictures: vec![PathBuf::from(r"C:\w\a.jpg"), PathBuf::from(r"C:\w\b.jpg")], interval_ms: 60_000, shuffle: false };
		assert!(shows_slideshow(&S, Some(Path::new(r"c:\W\B.jpg"))));
		assert!(shows_slideshow(&S, Some(Path::new(r"C:\Users\x\AppData\Roaming\Microsoft\Windows\Themes\TranscodedWallpaper"))), "Explorer's copy");
		assert!(!shows_slideshow(&S, Some(Path::new(r"D:\mine\holiday.jpg"))));
		assert!(!shows_slideshow(&S, None));

	}

	#[test]
	fn slideshow_advance_wraps_and_shuffle_does_not_repeat_the_current_picture() {

		let Slideshow = ThemeSlideshow {
			pictures: vec![PathBuf::from("a.jpg"), PathBuf::from("b.jpg"), PathBuf::from("c.jpg")],
			interval_ms: 60_000,
			shuffle: false,
		};
		assert_eq!(next_picture(&Slideshow, Some(Path::new("c.jpg")), 0), Some(PathBuf::from("a.jpg")));
		assert_eq!(next_picture(&Slideshow, None, 0), Some(PathBuf::from("a.jpg")));
		assert_eq!(next_picture(&Slideshow, Some(Path::new("B.JPG")), 0), Some(PathBuf::from("c.jpg")));
		let Shuffled = ThemeSlideshow { shuffle: true, ..Slideshow };
		assert_ne!(next_picture(&Shuffled, Some(Path::new("b.jpg")), 0), Some(PathBuf::from("b.jpg")));
		assert_eq!(next_picture(&ThemeSlideshow { pictures: vec![], interval_ms: 1_000, shuffle: false }, None, 0), None);

	}
}
