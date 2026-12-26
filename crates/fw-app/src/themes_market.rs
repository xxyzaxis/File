use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::addons::{FileRef, Maker};

pub const MANIFEST_URL: &str = "";

const MAX_FILE: u64 = 256 * 1024;
const MAX_LIST: u64 = 8 << 20;

#[derive(Clone, Debug, Deserialize)]
pub struct ThemeList {
	pub themes: Vec<ThemeInfo>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ThemeInfo {
	pub id: String,
	pub name: String,
	#[serde(default)]
	pub author: Option<String>,
	#[serde(default)]
	pub by: Option<String>,
	#[serde(default)]
	pub appearance: Option<String>,
	pub version: String,
	#[serde(default)]
	pub description: String,
	#[serde(default)]
	pub colors: Vec<String>,
	#[serde(default)]
	pub preview: Option<String>,
	pub file: FileRef,
}

impl ThemeInfo {
	pub fn maker(&self) -> Maker {
		Maker::parse(self.by.as_deref())
	}
}

pub fn fetch_list() -> Result<ThemeList, String> {

	let From = std::env::var("FOLDWICK_THEMES_MANIFEST").ok().filter(|S| !S.is_empty()).unwrap_or_else(|| MANIFEST_URL.to_string());
	if From.is_empty() {
		return Err("no theme list is set".into());
	}
	serde_json::from_slice(&crate::addons::read_source_max(&From, MAX_LIST)?).map_err(|E| E.to_string())

}

pub(crate) fn valid_id(Id: &str) -> bool {
	Id.len() <= 64 && Id.chars().all(|C| C.is_ascii_alphanumeric() || C == '-' || C == '_') && fw_core::rename::validate(Id).is_ok()
}

pub fn installed_in(Root: &Path, Id: &str) -> bool {
	valid_id(Id) && Root.join(Id).join("theme.toml").is_file()
}

pub fn installed(Id: &str) -> bool {
	crate::themes::dir().is_some_and(|D| installed_in(&D, Id))
}

pub fn install_in(Root: &Path, Info: &ThemeInfo, Cancelled: &dyn Fn() -> bool) -> Result<PathBuf, String> {

	if !valid_id(&Info.id) {
		return Err(format!("the list names a theme id that is no plain name: {:?}", Info.id));
	}
	std::fs::create_dir_all(Root).map_err(|E| format!("{}: {E}", Root.display()))?;
	let Tmp = Root.join(format!(".{}.download", Info.id));
	let Seen = std::cell::Cell::new(0u64);
	let Bundle = Info.file.url.to_ascii_lowercase().split(['?', '#']).next().is_some_and(|S| S.ends_with(".zip"));
	let Limit = if Bundle { 64 << 20 } else { MAX_FILE };
	let Got = crate::addons::download(&Info.file.url, &Tmp, 0, &|N| Seen.set(N), &|| Cancelled() || Seen.get() > Limit);
	let Result = Got.and_then(|Sha| {
		if Seen.get() > Limit {
			return Err("the file is far larger than a theme file: it was not installed".to_string());
		}
		if !Sha.eq_ignore_ascii_case(Info.file.sha256.trim()) {
			return Err("the download is not the file the list names (its SHA-256 differs): it was not installed".to_string());
		}
		if Bundle {
			return crate::theme_bundle::install(&Tmp, Root, &Info.id, Cancelled).map_err(|E| E.to_string());
		}
		let Bytes = std::fs::read(&Tmp).map_err(|E| E.to_string())?;
		let Text = crate::themes::toml_text(&Bytes).ok_or("theme.toml is not text")?;
		if !crate::themes::parse(&Text)?.has_overrides() {
			return Err("theme.toml has no valid colour or font setting".to_string());
		}
		let Folder = Root.join(&Info.id);
		std::fs::create_dir_all(&Folder).map_err(|E| E.to_string())?;
		std::fs::write(Folder.join("theme.toml"), &Bytes).map_err(|E| E.to_string())?;
		Ok(Folder)
	});
	let _ = std::fs::remove_file(&Tmp);
	Result.map_err(|E| if E == "cancelled" && Seen.get() > Limit { "the file is far larger than a theme file: it was not installed".to_string() } else { E })

}

pub fn remove_in(Root: &Path, Id: &str) -> Result<(), String> {

	if !valid_id(Id) {
		return Err("no such theme".into());
	}
	let Folder = Root.join(Id);
	if !Folder.exists() {
		return Ok(());
	}
	std::fs::remove_dir_all(&Folder).map_err(|E| format!("{}: {E}", Folder.display()))

}

#[cfg(test)]
mod tests {
	use super::*;
	use sha2::{Digest, Sha256};

	fn sha_of(Bytes: &[u8]) -> String {
		Sha256::digest(Bytes).iter().map(|B| format!("{B:02x}")).collect()
	}

	fn repo_root() -> PathBuf {
		PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
	}

	fn scratch(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-themes-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn who_made_a_theme_defaults_to_foldwick() {

		let List: ThemeList = serde_json::from_str(
			r##"{"themes":[{"id":"a","name":"A","version":"1","file":{"url":"u","sha256":"s"}},
                          {"id":"b","name":"B","version":"1","by":"community","author":"chip","colors":["#000000","#ffffff"],"file":{"url":"u","sha256":"s"}}]}"##,
		)
		.unwrap();
		assert_eq!(List.themes[0].maker(), Maker::Foldwick);
		assert_eq!(List.themes[1].maker(), Maker::Community);
		assert_eq!(List.themes[1].author.as_deref(), Some("chip"));
		assert_eq!(List.themes[1].colors.len(), 2);

	}

	#[test]
	fn every_listed_theme_is_in_the_repository_with_its_sha256() {

		let Bytes = std::fs::read(repo_root().join("themes.json")).unwrap();
		assert!((Bytes.len() as u64) < MAX_LIST / 2, "the list nears the size the app reads: raise MAX_LIST");
		let List: ThemeList = serde_json::from_slice(&Bytes).unwrap();
		assert!(!List.themes.is_empty());
		for T in &List.themes {
			assert!(valid_id(&T.id), "{}", T.id);
			let Rel = if T.maker() == Maker::Community { format!("zed/{}", T.id) } else { T.id.clone() };
			let Base = format!("https://raw.githubusercontent.com/example/foldwick/main/themes/{Rel}");
			assert!(T.appearance.as_deref().is_none_or(|a| a == "dark" || a == "light"), "{}: appearance", T.id);
			let Theme = if T.file.url.ends_with(".zip") {
				let Prefix = format!("{Base}/");
				let Name = T.file.url.strip_prefix(Prefix.as_str()).unwrap_or_else(|| panic!("{}: bundle outside its theme folder", T.id));
				assert!(!Name.contains('/') && Name.ends_with(".zip") && Name.len() > 4, "{}: bundle name", T.id);
				let File = repo_root().join("themes").join(&Rel).join(Name);
				let Bytes = std::fs::read(&File).unwrap_or_else(|E| panic!("{}: {E}", T.id));
				assert_eq!(sha_of(&Bytes), T.file.sha256, "{}: the list's SHA-256 is not the file's", T.id);
				let Root = scratch(&format!("listed-{}", T.id));
				let Folder = crate::theme_bundle::install(&File, &Root, &T.id, &|| false).unwrap_or_else(|E| panic!("{}: the bundle does not install: {E}", T.id));
				let Text = crate::themes::toml_text(&std::fs::read(Folder.join("theme.toml")).unwrap()).unwrap();
				let Theme = crate::themes::parse(&Text).unwrap();
				let _ = std::fs::remove_dir_all(&Root);
				Theme
			} else {
				assert_eq!(T.file.url, format!("{Base}/theme.toml"));
				let Bytes = std::fs::read(repo_root().join("themes").join(&Rel).join("theme.toml")).unwrap_or_else(|E| panic!("{}: {E}", T.id));
				assert_eq!(sha_of(&Bytes), T.file.sha256, "{}: the list's SHA-256 is not the file's", T.id);
				crate::themes::parse(&crate::themes::toml_text(&Bytes).unwrap()).unwrap()
			};
			assert!(Theme.has_both_palettes(), "{}: both tables", T.id);
			assert!((2..=3).contains(&T.colors.len()), "{}: the preview strip", T.id);
			assert!(T.colors.iter().all(|c| crate::themes::parse_hex(c).is_some()), "{}", T.id);
		}

	}

	#[test]
	fn every_community_theme_has_its_licence_and_source_next_to_it() {

		let List: ThemeList = serde_json::from_slice(&std::fs::read(repo_root().join("themes.json")).unwrap()).unwrap();
		for T in List.themes.iter().filter(|T| T.maker() == Maker::Community) {
			let Dir = repo_root().join("themes").join("zed").join(&T.id);
			let Lic = std::fs::read_to_string(Dir.join("LICENSE")).unwrap_or_else(|E| panic!("{}: no LICENSE: {E}", T.id));
			assert!(Lic.to_lowercase().contains("permission is hereby granted"), "{}: LICENSE is not the MIT text", T.id);
			assert!(Dir.join("SOURCE.txt").is_file(), "{}: no SOURCE.txt", T.id);
			assert!(T.author.as_deref().is_some_and(|a| !a.trim().is_empty()), "{}: no author", T.id);
		}

	}

	#[test]
	fn a_theme_is_installed_only_when_its_sha256_is_right_and_removed_whole() {

		let Base = scratch("install");
		let Src = Base.join("src.toml");
		std::fs::write(&Src, "[dark]\naccent = \"#3DD6C6\"\n").unwrap();
		let Bytes = std::fs::read(&Src).unwrap();
		let Root = Base.join("themes");
		let mut Info = ThemeInfo {
			id: "demo".into(),
			name: "Demo".into(),
			author: None,
			by: None,
			appearance: None,
			version: "1".into(),
			description: String::new(),
			colors: vec![],
			preview: None,
			file: FileRef { url: Src.display().to_string(), sha256: "00".repeat(32), size: 0 },
		};
		let Failure = install_in(&Root, &Info, &|| false).unwrap_err();
		assert!(Failure.contains("SHA-256"), "{Failure}");
		assert!(!installed_in(&Root, "demo"), "nothing is written from a wrong file");
		assert!(!Root.join(".demo.download").exists(), "and nothing is left over");
		Info.file.sha256 = sha_of(&Bytes).to_uppercase();
		let Folder = install_in(&Root, &Info, &|| false).unwrap();
		assert_eq!(std::fs::read(Folder.join("theme.toml")).unwrap(), Bytes);
		assert!(installed_in(&Root, "demo"));
		remove_in(&Root, "demo").unwrap();
		assert!(!installed_in(&Root, "demo"));
		let Typography = b"font = 'Inal Sans'\ntext_percent = 112\n";
		std::fs::write(&Src, Typography).unwrap();
		Info.file.sha256 = sha_of(Typography);
		let Folder = install_in(&Root, &Info, &|| false).unwrap();
		assert!(crate::themes::load(&Folder, "demo").has_overrides());
		remove_in(&Root, "demo").unwrap();
		std::fs::write(&Src, "this is not toml [").unwrap();
		Info.file.sha256 = sha_of(&std::fs::read(&Src).unwrap());
		assert!(install_in(&Root, &Info, &|| false).is_err());
		assert!(!installed_in(&Root, "demo"));
		Info.id = "..".into();
		assert!(install_in(&Root, &Info, &|| false).is_err());
		assert!(remove_in(&Root, r"..\x").is_err());
		let _ = std::fs::remove_dir_all(&Base);

	}
}
