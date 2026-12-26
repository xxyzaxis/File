use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use gpui::Hsla;

use crate::theme::Palette;

mod fonts;
pub use fonts::{personal_fonts, prepare_font};

pub const COLOR_KEYS: &[&str] = &[
	"window_bg", "titlebar_bg", "sidebar_bg", "content_bg", "address_bar_bg", "card_bg", "bar_bg", "tile_bg", "tile_hover", "border", "divider", "text",
	"text_secondary", "text_tertiary", "accent", "accent_text", "hover", "menu_hover_bg", "menu_hover_text", "pressed", "selection", "selection_border", "tab_active",
	"danger",
];

const ICON_EXTS: &[&str] = &["png", "svg", "ico"];

#[derive(Default, Debug)]
pub struct Theme {
	pub name: String,
	dark: Vec<(String, Hsla)>,
	light: Vec<(String, Hsla)>,
	cards: [Option<Hsla>; 2],
	font: Option<String>,
	text_percent: Option<u16>,
	font_started: std::sync::OnceLock<()>,
	resolved_font: std::sync::OnceLock<Option<String>>,
	icons: HashMap<String, PathBuf>,
	file_colors: FileColors,
}

#[derive(Default, Debug, PartialEq)]
pub struct FileColors {
	dark: HashMap<String, Hsla>,
	light: HashMap<String, Hsla>,
}

impl FileColors {
	fn len(&self) -> usize {
		self.dark.len().max(self.light.len())
	}
}

static CURRENT: RwLock<Option<Arc<Theme>>> = RwLock::new(None);

pub fn dir() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("themes"))
}

pub fn list() -> Vec<String> {

	let Some(D) = dir() else { return Vec::new() };
	let mut V: Vec<String> = std::fs::read_dir(D)
		.into_iter()
		.flatten()
		.flatten()
		.filter(|E| E.file_type().is_ok_and(|T| T.is_dir()))
		.map(|E| E.file_name().to_string_lossy().into_owned())
		.filter(|N| !N.starts_with('.'))
		.collect();
	V.sort_by_key(|S| S.to_lowercase());
	V

}

pub fn set(Name: &str) {

	let Now = CURRENT.read().ok().and_then(|C| C.as_ref().map(|T| T.name.clone())).unwrap_or_default();
	if Now == Name && !Name.is_empty() {
		return;
	}
	let OneName = !Name.is_empty() && !Name.contains(['/', '\\', ':']) && Name != "." && Name != "..";
	let Theme = OneName.then(|| dir().map(|D| load(&D.join(Name), Name))).flatten().map(Arc::new);
	if let Ok(mut C) = CURRENT.write() {
		*C = Theme;
	}

}

fn current() -> Option<Arc<Theme>> {
	CURRENT.read().ok()?.clone()
}

pub fn font() -> Option<String> {
	current()?.resolved_font.get()?.clone()
}

fn match_family(Family: &str, Names: Vec<String>) -> Option<String> {
	Names.into_iter().find(|Name| Name.eq_ignore_ascii_case(Family))
}

pub fn text_percent() -> Option<u16> {
	current()?.text_percent
}

pub fn load(Folder: &Path, Name: &str) -> Theme {

	let mut T = Theme { name: Name.to_string(), ..Default::default() };
	let File = Folder.join("theme.toml");
	match std::fs::read(&File) {
		Ok(Bytes) => match toml_text(&Bytes) {
			Some(Text) => match parse(&Text) {
				Ok(Parsed) => T = Theme { name: T.name, ..Parsed },
				Err(E) => log::warn!("theme {Name}: theme.toml: {E}"),
			},
			None => log::warn!("theme {Name}: theme.toml is not UTF-8 or UTF-16 text; its colours are not used"),
		},
		Err(E) if E.kind() == std::io::ErrorKind::NotFound => {}
		Err(E) => log::warn!("theme {Name}: theme.toml: {E}"),
	}
	for E in std::fs::read_dir(Folder.join("icons")).into_iter().flatten().flatten() {
		let P = E.path();
		let Ext = P.extension().map(|X| X.to_string_lossy().to_lowercase()).unwrap_or_default();
		let Some(Stem) = P.file_stem().map(|S| S.to_string_lossy().to_lowercase()) else { continue };
		if ICON_EXTS.contains(&Ext.as_str()) {
			let Better = |Old: &PathBuf| rank(&Ext) < rank(&Old.extension().map(|X| X.to_string_lossy().to_lowercase()).unwrap_or_default());
			if T.icons.get(&Stem).is_none_or(Better) {
				T.icons.insert(Stem, P);
			}
		}
	}
	log::info!(target: "foldwick::start", "theme {Name}: {} dark and {} light colours, {} icons, {} file name colours", T.dark.len(), T.light.len(), T.icons.len(), T.file_colors.len());
	T

}

pub(crate) fn toml_text(Bytes: &[u8]) -> Option<String> {

	let Units = |Be: bool| Bytes[2..].chunks_exact(2).map(|C| if Be { u16::from_be_bytes([C[0], C[1]]) } else { u16::from_le_bytes([C[0], C[1]]) }).collect::<Vec<u16>>();
	match Bytes {
		[0xFF, 0xFE, ..] => String::from_utf16(&Units(false)).ok(),
		[0xFE, 0xFF, ..] => String::from_utf16(&Units(true)).ok(),
		[0xEF, 0xBB, 0xBF, Rest @ ..] => String::from_utf8(Rest.to_vec()).ok(),
		_ => String::from_utf8(Bytes.to_vec()).ok(),
	}

}

fn rank(Ext: &str) -> usize {
	ICON_EXTS.iter().position(|E| *E == Ext).map_or(usize::MAX, |I| [1, 0, 2][I])
}

impl Theme {
	#[cfg(test)]
	pub fn has_both_palettes(&self) -> bool {
		!self.dark.is_empty() && !self.light.is_empty()
	}

	pub fn has_overrides(&self) -> bool {
		!self.dark.is_empty() || !self.light.is_empty() || self.font.is_some() || self.text_percent.is_some() || self.file_colors.len() > 0
	}
}

pub fn parse(Text: &str) -> Result<Theme, String> {

	let Table: toml::Table = Text.parse().map_err(|E: toml::de::Error| E.to_string())?;
	let Part = |Key: &str| -> Vec<(String, Hsla)> {
		let Some(toml::Value::Table(T)) = Table.get(Key) else { return Vec::new() };
		T.iter()
			.filter(|(K, _)| {
				let Known = COLOR_KEYS.contains(&K.as_str());
				if !Known {
					log::warn!("theme: {Key}.{K} is no colour key of the palette (docs/themes.md lists them)");
				}
				Known
			})
			.filter_map(|(K, V)| match V.as_str().and_then(parse_hex) {
				Some(C) => Some((K.clone(), C)),
				None => {
					log::warn!("theme: {Key}.{K} is no #RRGGBB colour");
					None
				}
			})
			.collect()
	};
	let Font = Table.get("font").and_then(|V| {
		let Name = V.as_str().map(str::trim).filter(|S| !S.is_empty() && !S.contains(char::is_control));
		if Name.is_none() {
			log::warn!("theme: font must be a non-empty family name");
		}
		Name.map(str::to_owned)
	});
	let TextPercent = Table.get("text_percent").and_then(|V| {
		let Size = V.as_integer().filter(|N| (75..=125).contains(N));
		if Size.is_none() {
			log::warn!("theme: text_percent must be an integer from 75 to 125");
		}
		Size.map(|N| N as u16)
	});
	let (Light, Dark) = (Part("light"), Part("dark"));
	let Cards = [&Light, &Dark].map(|Set| Set.iter().find(|(Key, _)| Key == "card_bg").map(|(_, C)| *C));
	Ok(Theme { dark: Dark, light: Light, cards: Cards, font: Font, text_percent: TextPercent, file_colors: parse_file_colors(Text), ..Default::default() })

}

pub fn parse_file_colors(Text: &str) -> FileColors {

	let mut Out = FileColors::default();
	let Ok(Table) = Text.parse::<toml::Table>() else { return Out };
	let Some(Entries) = Table.get("file_colors") else { return Out };
	let Some(Entries) = Entries.as_array() else {
		log::warn!("theme: file_colors is a list of [[file_colors]] entries (docs/themes.md)");
		return Out;
	};
	for (I, Entry) in Entries.iter().enumerate() {
		let Some(Entry) = Entry.as_table() else { continue };
		let Colour = |Key: &str| -> Option<Hsla> {
			let V = Entry.get(Key)?;
			let C = V.as_str().and_then(parse_hex);
			if C.is_none() {
				log::warn!("theme: file_colors[{I}].{Key} is no #RRGGBB colour");
			}
			C
		};
		let Both = Colour("color");
		let (Dark, Light) = (Colour("dark").or(Both), Colour("light").or(Both));
		let Exts: Vec<String> = Entry
			.get("extensions")
			.and_then(|V| V.as_array())
			.into_iter()
			.flatten()
			.filter_map(|V| V.as_str())
			.map(|S| S.trim().trim_start_matches('.').to_lowercase())
			.filter(|S| !S.is_empty())
			.collect();
		if Exts.is_empty() || (Dark.is_none() && Light.is_none()) {
			log::warn!("theme: file_colors[{I}] needs extensions and a colour (color, dark or light)");
			continue;
		}
		for Ext in Exts {
			if let Some(C) = Dark {
				Out.dark.entry(Ext.clone()).or_insert(C);
			}
			if let Some(C) = Light {
				Out.light.entry(Ext).or_insert(C);
			}
		}
	}
	Out

}

pub fn name_colors(On: bool, Dark: bool) -> Option<NameColors> {

	let Theme = current().filter(|_| On)?;
	let Has = if Dark { !Theme.file_colors.dark.is_empty() } else { !Theme.file_colors.light.is_empty() };
	Has.then_some(NameColors { theme: Theme, dark: Dark })

}

pub struct NameColors {
	theme: Arc<Theme>,
	dark: bool,
}

impl NameColors {
	pub fn of(&self, E: &fw_core::Entry) -> Option<Hsla> {

		if E.is_dir() {
			return None;
		}
		let Set = if self.dark { &self.theme.file_colors.dark } else { &self.theme.file_colors.light };
		Set.get(crate::icons::icon_ext(E)).copied()

	}
}

pub fn parse_hex(S: &str) -> Option<Hsla> {

	let H = S.trim().strip_prefix('#')?;
	let V = u32::from_str_radix(H, 16).ok()?;
	match H.len() {
		6 => Some(gpui::rgb(V).into()),
		8 => Some(gpui::rgba(V).into()),
		_ => None,
	}

}

#[cfg(windows)]
pub fn popup_card(Dark: bool) -> Option<Hsla> {
	CURRENT.read().ok()?.as_ref()?.cards[usize::from(Dark)]
}

pub fn apply(P: &mut Palette) {

	let Some(T) = current() else { return };
	apply_colours(P, &T);

}

fn apply_colours(P: &mut Palette, T: &Theme) {

	P.custom_card = T.cards[usize::from(P.dark)].is_some();
	let Set = if P.dark { &T.dark } else { &T.light };
	put(P, Set);

}

fn put(P: &mut Palette, Set: &[(String, Hsla)]) {
	for (K, C) in Set {
		match K.as_str() {
			"address_bar_bg" => P.address_bar_bg = Some(*C),
			"menu_hover_bg" => P.menu_hover_bg = Some(*C),
			"menu_hover_text" => P.menu_hover_text = Some(*C),
			_ => {
				if let Some(Slot) = field(P, K) {
					*Slot = *C;
				}
			}
		}
	}
}

fn field<'a>(P: &'a mut Palette, Key: &str) -> Option<&'a mut Hsla> {
	Some(match Key {
		"window_bg" => &mut P.window_bg,
		"titlebar_bg" => &mut P.titlebar_bg,
		"sidebar_bg" => &mut P.sidebar_bg,
		"content_bg" => &mut P.content_bg,
		"card_bg" => &mut P.card_bg,
		"bar_bg" => &mut P.bar_bg,
		"tile_bg" => &mut P.tile_bg,
		"tile_hover" => &mut P.tile_hover,
		"border" => &mut P.border,
		"divider" => &mut P.divider,
		"text" => &mut P.text,
		"text_secondary" => &mut P.text_secondary,
		"text_tertiary" => &mut P.text_tertiary,
		"accent" => &mut P.accent,
		"accent_text" => &mut P.accent_text,
		"hover" => &mut P.hover,
		"pressed" => &mut P.pressed,
		"selection" => &mut P.selection,
		"selection_border" => &mut P.selection_border,
		"tab_active" => &mut P.tab_active,
		"danger" => &mut P.danger,
		_ => return None,
	})
}

pub fn icon_file(IsDir: bool, Ext: &str, OwnPicture: bool) -> Option<PathBuf> {

	let T = current()?;
	pick_icon(&T.icons, IsDir, Ext, OwnPicture)

}

pub fn has_empty_folder_icon() -> bool {
	current().is_some_and(|T| T.icons.contains_key("folder-empty"))
}

pub fn folder_icon_file(Empty: bool) -> Option<PathBuf> {

	let T = current()?;
	pick_folder_icon(&T.icons, Empty)

}

fn pick_folder_icon(Icons: &HashMap<String, PathBuf>, Empty: bool) -> Option<PathBuf> {
	if Empty {
		Icons.get("folder-empty").or_else(|| Icons.get("folder")).cloned()
	} else {
		Icons.get("folder").cloned()
	}
}

fn pick_icon(Icons: &HashMap<String, PathBuf>, IsDir: bool, Ext: &str, OwnPicture: bool) -> Option<PathBuf> {

	if IsDir {
		return pick_folder_icon(Icons, false);
	}
	let Ext = Ext.to_lowercase();
	if let Some(P) = Icons.get(&Ext).filter(|_| !Ext.is_empty()) {
		return Some(P.clone());
	}
	(!OwnPicture).then(|| Icons.get("file").cloned()).flatten()

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn font_and_size_are_independent_of_the_palette() {

		let T = parse("font = '  Inal Sans  '\ntext_percent = 112\n[dark]\ntext = '#FFFFFF'").unwrap();
		assert_eq!(T.font.as_deref(), Some("Inal Sans"));
		assert_eq!(T.text_percent, Some(112));
		assert_eq!(T.dark.len(), 1);
		assert!(parse("font = 'Segoe UI'").unwrap().has_overrides());
		for Size in [75, 100, 125] {
			let T = parse(&format!("text_percent = {Size}")).unwrap();
			assert_eq!(T.text_percent, Some(Size));
			assert!(T.font.is_none() && T.has_overrides());
		}

	}

	#[test]
	fn invalid_type_settings_do_not_discard_valid_overrides() {

		for Size in ["74", "126", "-1", "65536", "100.5", "'112'"] {
			let T = parse(&format!("font = 'Arial'\ntext_percent = {Size}")).unwrap();
			assert_eq!(T.font.as_deref(), Some("Arial"));
			assert_eq!(T.text_percent, None);
		}
		for Font in ["'  '", "false", "42", r#""a\nb""#] {
			let T = parse(&format!("font = {Font}\ntext_percent = 93\n[light]\ntext = '#101010'")).unwrap();
			assert!(T.font.is_none());
			assert_eq!(T.text_percent, Some(93));
			assert_eq!(T.light.len(), 1);
		}
		assert!(!parse("font = ''\ntext_percent = 0").unwrap().has_overrides());
		let Plain = parse("[dark]\ntext = '#FFFFFF'").unwrap();
		assert!(Plain.font.is_none() && Plain.text_percent.is_none());

	}

	#[test]
	fn a_missing_theme_font_leaves_the_personal_font_in_use() {

		let Names = vec![String::from("Segoe UI")];
		assert_eq!(match_family("segoe ui", Names.clone()).as_deref(), Some("Segoe UI"));
		assert_eq!(match_family("Missing", Names), None);

	}

	#[test]
	fn a_theme_file_in_utf16_or_with_a_byte_order_mark_is_read() {

		let Text = "[dark]
accent = \"#4CC3FF\"
";
		let mut Le = vec![0xFF, 0xFE];
		Le.extend(Text.encode_utf16().flat_map(u16::to_le_bytes));
		let mut Be = vec![0xFE, 0xFF];
		Be.extend(Text.encode_utf16().flat_map(u16::to_be_bytes));
		let mut Bom = vec![0xEF, 0xBB, 0xBF];
		Bom.extend(Text.as_bytes());
		for Bytes in [Le, Be, Bom, Text.as_bytes().to_vec()] {
			let Read = toml_text(&Bytes).expect("read");
			assert_eq!(Read, Text);
			let Dark = parse(&Read).unwrap().dark;
			assert_eq!(Dark.len(), 1);
		}
		assert!(toml_text(&[0xC3, 0x28]).is_none(), "bytes that are no text are refused, not read as an empty file");

	}

	#[test]
	fn only_an_explicit_card_tints_popup_glass() {

		use fw_ui::look::Popup;
		let Theme = parse("[dark]\ncard_bg = '#2C2C2C'\n[light]\ncard_bg = '#EDDDD204'").unwrap();
		for mut P in [Palette::light(), Palette::dark()] {
			apply_colours(&mut P, &Theme);
			let Card = Theme.cards[usize::from(P.dark)].unwrap();
			assert_eq!(P.popup_fill(Popup::Glass, None), Hsla { a: if P.dark { 0.82 } else { 0.86 }, ..Card });
			assert_eq!(P.popup_fill(Popup::Card, None), Hsla { a: 1., ..Card });
			assert_eq!(P.popup_fill(Popup::Mica, None), Hsla { a: 0.8, ..Card });
		}
		let mut P = Palette::dark();
		let Neutral = P.popup_fill(Popup::Glass, None);
		apply_colours(&mut P, &parse("[dark]\ntext = '#C0FFFF'").unwrap());
		assert_eq!(P.popup_fill(Popup::Glass, None), Neutral);

	}

	#[test]
	fn colours_are_read_by_the_palettes_names() {

		let Theme { dark: Dark, light: Light, .. } = parse("[dark]\naccent = \"#88C0D0\"\nwindow_bg = \"#2E3440CC\"\nnot_a_colour = \"#FFFFFF\"\ntext = \"blue\"\n[light]\naccent = \"#5E81AC\"\n").unwrap();
		let Keys: Vec<&str> = Dark.iter().map(|(K, _)| K.as_str()).collect();
		assert_eq!(Keys, ["accent", "window_bg"], "unknown keys and colours that are no #RRGGBB are left out");
		assert_eq!(Light.len(), 1);
		assert!((Dark[1].1.a - 0.8).abs() < 0.01, "#RRGGBBAA keeps its alpha");
		assert!(parse("[dark\n").is_err());

	}

	#[test]
	fn file_colours_are_read_by_extension_for_each_theme() {

		let Text = "[dark]\naccent = \"#88C0D0\"\n\n\
            [[file_colors]]\nextensions = [\"png\", \".JPG\"]\ndark = \"#C792EA\"\nlight = \"#8E44AD\"\n\n\
            [[file_colors]]\nextensions = [\"rs\", \"png\"]\ncolor = \"#30B0C7\"\n\n\
            [[file_colors]]\nextensions = [\"md\"]\ncolor = \"#7D8FB3\"\nlight = \"#506080\"\n\n\
            [[file_colors]]\nextensions = [\"txt\"]\ncolor = \"blue\"\n\n\
            [[file_colors]]\ncolor = \"#FFFFFF\"\n";
		let F = parse_file_colors(Text);
		let Hex = |S: &str| parse_hex(S).unwrap();
		assert_eq!(F.dark.get("png"), Some(&Hex("#C792EA")), "the first entry that names an extension wins");
		assert_eq!(F.light.get("jpg"), Some(&Hex("#8E44AD")), "extensions are read without their dot, in lower case");
		assert_eq!(F.dark.get("rs"), Some(&Hex("#30B0C7")), "color is for both themes");
		assert_eq!(F.light.get("rs"), Some(&Hex("#30B0C7")));
		assert_eq!(F.dark.get("md"), Some(&Hex("#7D8FB3")));
		assert_eq!(F.light.get("md"), Some(&Hex("#506080")), "light wins over color");
		assert!(!F.dark.contains_key("txt"), "a colour that is no #RRGGBB is left out");
		assert_eq!(F.len(), 4);
		assert_eq!(parse(Text).unwrap().dark.len(), 1);
		assert_eq!(parse_file_colors("[dark]\naccent = \"#88C0D0\"\n"), FileColors::default(), "a theme without file_colors has none");
		assert_eq!(parse_file_colors("file_colors = 3\n"), FileColors::default());

	}

	#[test]
	fn a_program_keeps_its_own_icon_unless_its_extension_has_a_picture() {

		let Icons: HashMap<String, PathBuf> =
			[("folder", "f.svg"), ("file", "x.svg"), ("pdf", "pdf.png"), ("lnk", "lnk.svg")].into_iter().map(|(K, V)| (K.to_string(), PathBuf::from(V))).collect();
		assert_eq!(pick_icon(&Icons, true, "", true), Some(PathBuf::from("f.svg")));
		assert_eq!(pick_icon(&Icons, false, "PDF", false), Some(PathBuf::from("pdf.png")));
		assert_eq!(pick_icon(&Icons, false, "txt", false), Some(PathBuf::from("x.svg")), "any other file");
		assert_eq!(pick_icon(&Icons, false, "exe", true), None, "a program's own icon stays");
		assert_eq!(pick_icon(&Icons, false, "lnk", true), Some(PathBuf::from("lnk.svg")), "unless its extension has a picture");

	}

	#[test]
	fn empty_folder_theme_icon_prefers_folder_empty_and_falls_back_to_folder() {

		let Both: HashMap<String, PathBuf> =
			[("folder", "folder.ico"), ("folder-empty", "folder-empty.ico")].into_iter().map(|(K, V)| (K.to_string(), PathBuf::from(V))).collect();
		assert_eq!(pick_folder_icon(&Both, true), Some(PathBuf::from("folder-empty.ico")));
		assert_eq!(pick_folder_icon(&Both, false), Some(PathBuf::from("folder.ico")));

		let OnlyFolder: HashMap<String, PathBuf> = [("folder", "folder.svg")].into_iter().map(|(K, V)| (K.to_string(), PathBuf::from(V))).collect();
		assert_eq!(pick_folder_icon(&OnlyFolder, true), Some(PathBuf::from("folder.svg")));
		assert_eq!(pick_folder_icon(&OnlyFolder, false), Some(PathBuf::from("folder.svg")));

		let OnlyEmpty: HashMap<String, PathBuf> = [("folder-empty", "empty.png")].into_iter().map(|(K, V)| (K.to_string(), PathBuf::from(V))).collect();
		assert_eq!(pick_folder_icon(&OnlyEmpty, true), Some(PathBuf::from("empty.png")));
		assert_eq!(pick_folder_icon(&OnlyEmpty, false), None);

		let Root = std::env::temp_dir().join(format!("fw-theme-empty-{}", std::process::id()));
		let IconsDir = Root.join("icons");
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&IconsDir).unwrap();
		std::fs::write(IconsDir.join("folder.ico"), b"ico").unwrap();
		std::fs::write(IconsDir.join("folder-empty.ico"), b"ico").unwrap();
		std::fs::write(IconsDir.join("folder-empty.svg"), b"<svg/>").unwrap();
		let Theme = load(&Root, "empty-test");
		assert_eq!(Theme.icons.get("folder"), Some(&IconsDir.join("folder.ico")));
		assert_eq!(Theme.icons.get("folder-empty"), Some(&IconsDir.join("folder-empty.svg")));
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn address_bar_bg_parses_and_falls_back_to_content_bg() {

		let Theme { dark: Dark, .. } = parse("[dark]\ncontent_bg = \"#140C1BB3\"\naddress_bar_bg = \"#0C0910\"\n").unwrap();
		assert!(Dark.iter().any(|(k, _)| k == "address_bar_bg"));
		let mut P = Palette::dark();
		assert_eq!(P.address_bar_fill(), P.content_bg);
		let Custom = parse_hex("#0C0910").unwrap();
		P.address_bar_bg = Some(Custom);
		assert_eq!(P.address_bar_fill(), Custom);

	}

	#[test]
	fn a_menus_highlighted_row_can_have_its_own_colours() {

		let set = |Text: &str| {
			let mut P = Palette::dark();
			put(&mut P, &parse(Text).unwrap().dark);
			P
		};
		let (Hover, Fill) = (parse_hex("#334455").unwrap(), parse_hex("#FFFFFF12").unwrap());
		assert_eq!(set("[dark]\nhover = \"#334455\"\n").menu_hover_fill(), Hover);
		let P = set("[dark]\nhover = \"#334455\"\nmenu_hover_bg = \"#FFFFFF12\"\n");
		assert_eq!((P.menu_hover_fill(), P.hover), (Fill, Hover), "the other lists keep `hover`");
		assert_eq!(P.menu_hover_ink(), P.text, "one key does not need the other");
		let Ink = parse_hex("#DA8530").unwrap();
		let Q = set("[dark]\nmenu_hover_text = \"#DA8530\"\n");
		assert_eq!((Q.menu_hover_ink(), Q.text, Q.menu_hover_fill()), (Ink, P.text, Q.hover), "the other rows keep `text`");

	}
}
