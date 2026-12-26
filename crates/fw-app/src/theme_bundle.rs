use std::{fs, io::{Read, Seek}, path::{Path, PathBuf}};
use anyhow::{ensure, Result};
use serde::Deserialize;
use crate::settings::{self, Settings};

pub(crate) use fw_settings::appearance::Appearance;

fn appearance(Folder: &Path) -> Result<Option<Appearance>> {

	#[derive(Deserialize)]
	struct Document { appearance: Option<Appearance> }
	let Bytes = fs::read(Folder.join("theme.toml"))?;
	let Text = crate::themes::toml_text(&Bytes).ok_or_else(|| anyhow::anyhow!("invalid theme text"))?;
	let mut Doc: Document = toml::from_str(&Text)?;
	if let Some(A) = &mut Doc.appearance {
		if let Some(Image) = &mut A.background_image {
			ensure!(Image.as_os_str() == "background.png", "expected background.png");
			*Image = Folder.join("background.png");
			ensure!(Image.is_file(), "missing background.png");
		}
		if let Some(N) = A.background_opacity {
			ensure!((0.05..=0.60).contains(&N), "invalid background opacity");
		}
	}
	Ok(Doc.appearance)

}

pub(crate) fn switch(S: &mut Settings, Name: String, Next: Option<Appearance>) {

	if let Some(Old) = S.before_bundle.take() {
		Old.apply(S);
	}
	S.before_bundle = Next.map(|A| A.apply(S));
	S.theme_folder = Name;

}

pub(crate) fn select(Name: String, Cx: &mut gpui::App) {

	use gpui::*;
	use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
	static LAST: AtomicU64 = AtomicU64::new(0);
	let Request = LAST.fetch_add(1, Relaxed) + 1;
	let Folder = crate::themes::dir().filter(|_| crate::themes_market::valid_id(&Name)).map(|D| D.join(&Name));
	Cx.spawn(async move |Cx| {
		let Next = Cx.background_spawn(async move {
			Folder.and_then(|D| appearance(&D).ok().flatten())
		}).await;
		Cx.update(|Cx| {
			if LAST.load(Relaxed) == Request {
				settings::update(Cx, |S| switch(S, Name, Next));
			}
		});
	}).detach();

}

pub(crate) const THEME_MEMBERS: usize = 1024;
pub(crate) const THEME_LIMIT: u64 = 96 << 20;

pub(crate) fn member_limit(Name: &str) -> Option<u64> {
	match Name {
		"theme.toml" | "LICENSE" | "LICENSE.txt" | "NOTICE.txt" => Some(256 << 10),
		"background.png" => Some(32 << 20),
		"preview.png" => Some(4 << 20),
		"fonts/LICENSE.txt" => Some(256 << 10),
		_ if Name.starts_with("fonts/") => {
			let Face = Name.strip_prefix("fonts/")?;
			let (_, Ext) = Face.rsplit_once('.')?;
			(fw_core::rename::validate(Face).is_ok() && matches!(Ext, "ttf" | "otf")).then_some(16 << 20)
		}
		_ => {
			let (Stem, Ext) = Name.strip_prefix("icons/")?.split_once('.')?;
			(crate::themes_market::valid_id(Stem) && matches!(Ext, "ico" | "png" | "svg")).then_some(2 << 20)
		}
	}
}

pub(crate) fn check_png(path: &Path, Name: &str) -> Result<()> {

	let Reader = image::ImageReader::open(path)?.with_guessed_format()?;
	ensure!(Reader.format() == Some(image::ImageFormat::Png), "invalid PNG");
	let (W,H) = Reader.into_dimensions()?;
	ensure!(W <= 8192 && H <= 8192 && u64::from(W)*u64::from(H) <= 36_000_000, "oversized PNG");
	ensure!(!Name.starts_with("icons/") || (W <= 1024 && H <= 1024), "oversized icon");
	Ok(())

}

pub(crate) fn unpack<R: Read + Seek>(Zip: &mut fw_archive::ZipArchive<R>, Prefix: &str, Stage: &Path, Cancelled: &dyn Fn() -> bool) -> Result<usize> {

	fs::create_dir(Stage.join("icons"))?;
	let mut Left = THEME_LIMIT;
	let mut Names = std::collections::HashSet::new();
	for Index in 0..Zip.len() {
		ensure!(!Cancelled(), "cancelled");
		let File = Zip.by_index(Index)?;
		let Full = File.name()?.into_owned();
		let Some(Name) = Full.strip_prefix(Prefix) else { continue };
		ensure!(!File.is_symlink() && File.name_raw() == Full.as_bytes(), "invalid entry");
		if (matches!(Name, "icons/" | "fonts/") || (Name.is_empty() && !Prefix.is_empty())) && File.is_dir() { continue; }
		let Limit = member_limit(Name).ok_or_else(|| anyhow::anyhow!("unexpected theme entry: {Name}"))?.min(Left);
		ensure!(File.is_file() && Names.insert(Name.to_ascii_lowercase()), "duplicate or invalid entry");
		ensure!(Names.len() <= THEME_MEMBERS, "too many entries");
		let Size = File.size();
		if Name.starts_with("fonts/") && !Stage.join("fonts").exists() {
			fs::create_dir(Stage.join("fonts"))?;
		}
		let MayBeEmpty = matches!(Name, "LICENSE" | "LICENSE.txt" | "NOTICE.txt" | "fonts/LICENSE.txt");
		ensure!((Size > 0 || MayBeEmpty) && Size <= Limit, "invalid asset size");
		let mut Out = fs::File::create_new(Stage.join(Name))?;
		ensure!(std::io::copy(&mut File.take(Size + 1), &mut Out)? == Size, "wrong asset size");
		Left -= Size;
		drop(Out);
		if Name.ends_with(".png") {
			check_png(&Stage.join(Name), Name)?;
		}
	}
	Ok(Names.len())

}

pub(crate) fn install(path: &Path, Root: &Path, Id: &str, Cancelled: &dyn Fn() -> bool) -> Result<PathBuf> {

	let Target = Root.join(Id);
	ensure!(!Target.try_exists()?, "theme folder already exists");
	let mut Zip = fw_archive::ZipArchive::new(std::io::BufReader::new(fs::File::open(path)?))?;
	ensure!(Zip.len() <= THEME_MEMBERS, "too many entries");
	let Stage = Root.join(format!(".{Id}.{}.install", std::process::id()));
	fs::create_dir(&Stage)?;
	let result = (|| -> Result<()> {
		unpack(&mut Zip, "", &Stage, Cancelled)?;
		let Bytes = fs::read(Stage.join("theme.toml"))?;
		let Text = crate::themes::toml_text(&Bytes).ok_or_else(|| anyhow::anyhow!("invalid theme text"))?;
		let Theme = crate::themes::parse(&Text).map_err(anyhow::Error::msg)?;
		ensure!(Theme.has_overrides(), "the theme changes nothing");
		appearance(&Stage)?;
		ensure!(!Cancelled(), "cancelled");
		fs::rename(&Stage, &Target)?;
		Ok(())
	})();
	if result.is_err() { let _ = fs::remove_dir_all(&Stage); }
	result.map(|_| Target)

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::settings::{BackdropPref, MenuMaterial};
	use crate::themes_market::{install_in, remove_in};

	#[test]
	fn bundle_paths_are_closed() {

		for Bad in ["../theme.toml", "icons/../x.png", "icons/a:b.png", "icons/con.ico", "icons/dir/a.svg", "icons/a.exe", "C:/file.ico", "icons/a\\b.ico"] {
			assert!(member_limit(Bad).is_none(), "{Bad}");
		}
		assert!(member_limit("icons/pdf.ico").is_some());

	}

	#[test]
	fn bundle_install_is_atomic_and_restores_preferences() {

		let Root = std::env::temp_dir().join(format!("bundle-test-{}", std::process::id()));
		fs::create_dir(&Root).unwrap();
		let Src = Root.join("theme.toml");
		let Zip = Root.join("sample.zip");
		let Pack = |Text| {
			fs::write(&Src, Text).unwrap();
			fw_archive::compress(std::slice::from_ref(&Src), &Zip, fw_archive::Format::Zip, 1, &mut |_| {}, &|| false).unwrap();
		};
		Pack("[dark]\naccent='#abcdef'\n[appearance]\nbackground_image='../x.png'");
		assert!(install(&Zip, &Root, "sample", &|| false).is_err());
		assert!(!Root.join("sample").exists());
		fs::remove_file(&Zip).unwrap();
		Pack("[dark]\naccent='#abcdef'\n[appearance]\nbackdrop='acrylic'\nmenu_material='glass'");
		let Folder = install(&Zip, &Root, "sample", &|| false).unwrap();
		assert!(install(&Zip, &Root, "sample", &|| false).is_err());
		let mut S = Settings::default();
		S.background_image = Some("old.png".into());
		S.backdrop = BackdropPref::Solid;
		switch(&mut S, "sample".into(), appearance(&Folder).unwrap());
		assert_eq!(S.backdrop, BackdropPref::Acrylic);
		assert_eq!(S.menu_material, MenuMaterial::Glass);
		assert_eq!(S.background_image, None);
		let mut Restored: Settings = toml::from_str(&toml::to_string(&S).unwrap()).unwrap();
		switch(&mut Restored, "classic".into(), None);
		assert_eq!(Restored.background_image, Some("old.png".into()));
		assert_eq!(Restored.backdrop, BackdropPref::Solid);
		fs::remove_dir_all(Root).unwrap();

	}

	#[test]
	#[ignore = "set FOLDWICK_THEMES_MANIFEST to a local bundle catalogue"]
	fn local_bundle_catalogue() {

		assert!(Path::new(&std::env::var("FOLDWICK_THEMES_MANIFEST").unwrap()).is_file());
		let List = crate::themes_market::fetch_list().unwrap();
		assert!(!List.themes.is_empty());
		let Root = std::env::temp_dir().join(format!("store-test-{}", std::process::id()));
		fs::create_dir(&Root).unwrap();
		let mut S = Settings::default();
		S.background_image = Some("before.png".into());
		for Info in &List.themes {
			let Folder = install_in(&Root, Info, &|| false).unwrap();
			let Next = appearance(&Folder).unwrap().unwrap();
			switch(&mut S, Info.id.clone(), Some(Next));
			let Wall = Folder.join("background.png");
			assert_eq!(S.background_image, Wall.is_file().then_some(Wall));
			let Icons = fs::read_dir(Folder.join("icons")).unwrap().count();
			assert!(Icons > 0);
			assert_eq!(crate::themes::load(&Folder, &Info.id).name, Info.id);
			println!("{}: {Icons} icons, image {:?}", Info.name, S.background_image);
		}
		switch(&mut S, String::new(), None);
		assert_eq!(S.background_image, Some("before.png".into()));
		for Info in List.themes { remove_in(&Root, &Info.id).unwrap(); }
		fs::remove_dir(Root).unwrap();

	}
}
