use crate::theme_bundle::{check_png, member_limit, unpack, THEME_LIMIT, THEME_MEMBERS};
use anyhow::{Context as _, Result, ensure};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const SETTINGS: &str = "settings.toml";
const THEMES: &str = "themes/";
const MAX_SETTINGS: u64 = 8 << 20;

pub struct Exported {
	pub settings: String,
	pub new_themes: Vec<String>,
}

pub fn is_bundle(path: &Path) -> bool {
	path.extension().is_some_and(|E| E.eq_ignore_ascii_case("zip"))
}

fn theme_name(Name: &str) -> bool {
	!Name.starts_with('.') && fw_core::rename::validate(Name).is_ok()
}

fn member_name(folder: &str, File: &str) -> Option<String> {

	let Name = match folder {
		"" => ["theme.toml", "background.png", "preview.png", "LICENSE", "LICENSE.txt", "NOTICE.txt"].into_iter().find(|N| N.eq_ignore_ascii_case(File))?.to_string(),
		"icons" => format!("icons/{}", File.to_lowercase()),
		_ if File.eq_ignore_ascii_case("LICENSE.txt") => "fonts/LICENSE.txt".into(),
		_ => {
			let (Stem, Ext) = File.rsplit_once('.')?;
			format!("fonts/{Stem}.{}", Ext.to_ascii_lowercase())
		}
	};
	member_limit(&Name).is_some().then_some(Name)

}

fn theme_files(Dir: &Path, Theme: &str, LeftOut: &mut Vec<String>) -> Vec<(PathBuf, String)> {

	let mut Files = Vec::new();
	for folder in ["", "icons", "fonts"] {
		let mut Entries: Vec<_> = std::fs::read_dir(Dir.join(folder)).into_iter().flatten().flatten().collect();
		Entries.sort_by_key(|E| E.file_name());
		for E in Entries {
			let File = E.file_name().to_string_lossy().into_owned();
			let IsDir = E.file_type().is_ok_and(|T| T.is_dir());
			if (folder.is_empty() && IsDir && (File.eq_ignore_ascii_case("icons") || File.eq_ignore_ascii_case("fonts")))
				|| File.eq_ignore_ascii_case("desktop.ini")
				|| File.eq_ignore_ascii_case("thumbs.db")
			{
				continue;
			}
			let Name = member_name(folder, &File).filter(|_| E.file_type().is_ok_and(|T| T.is_file()));
			match Name.filter(|N| Files.len() < THEME_MEMBERS && Files.iter().all(|(_, Had): &(PathBuf, String)| Had != N)) {
				Some(Name) => Files.push((E.path(), Name)),
				None => LeftOut.push([Theme, folder, &File].into_iter().filter(|S| !S.is_empty()).collect::<Vec<_>>().join("\\")),
			}
		}
	}
	Files

}

pub fn write(Dest: &Path, Settings: &str, Root: &Path, Names: &[String]) -> Result<Vec<String>> {

	let mut Part = Dest.as_os_str().to_owned();
	Part.push(format!(".{}.part", std::process::id()));
	let Part = PathBuf::from(Part);
	let mut LeftOut = Vec::new();
	let result = (|| -> Result<()> {
		let mut Zip = fw_archive::ZipWriter::new(std::fs::File::create_new(&Part)?);
		let Options = fw_archive::SimpleFileOptions::default();
		Zip.start_file(SETTINGS, Options)?;
		Zip.write_all(Settings.as_bytes())?;
		for (N, Theme) in Names.iter().enumerate() {
			if N >= 128usize || !theme_name(Theme) {
				LeftOut.push(Theme.clone());
				continue;
			}
			let mut Left = THEME_LIMIT;
			for (path, Name) in theme_files(&Root.join(Theme), Theme, &mut LeftOut) {
				let Limit = member_limit(&Name).unwrap_or(0).min(Left);
				let mut Bytes = Vec::new();
				std::fs::File::open(&path).and_then(|F| F.take(Limit + 1).read_to_end(&mut Bytes)).with_context(|| path.display().to_string())?;
				let Size = Bytes.len() as u64;
				if Size > Limit || (Size == 0 && !Name.contains("LICENSE") && Name != "NOTICE.txt") || (Name.ends_with(".png") && check_png(&path, &Name).is_err()) {
					LeftOut.push(format!("{Theme}\\{}", Name.replace('/', "\\")));
					continue;
				}
				Left -= Size;
				Zip.start_file(format!("{THEMES}{Theme}/{Name}"), Options)?;
				Zip.write_all(&Bytes)?;
			}
		}
		Zip.finish()?.sync_all()?;
		std::fs::rename(&Part, Dest)?;
		Ok(())
	})();
	if result.is_err() {
		let _ = std::fs::remove_file(&Part);
	}
	result.map(|_| LeftOut)

}

pub fn read(path: &Path, Root: Option<&Path>) -> Result<Exported> {

	let mut Head = Vec::new();
	std::fs::File::open(path)?.take(4).read_to_end(&mut Head)?;
	if Head != b"PK\x03\x04" {
		return Ok(Exported { settings: std::fs::read_to_string(path)?, new_themes: Vec::new() });
	}
	let mut Zip = fw_archive::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(path)?))?;
	ensure!(Zip.len() <= 128usize * THEME_MEMBERS + 1, "too many entries");
	let mut Settings = String::new();
	let Entry = Zip.by_name(SETTINGS)?;
	ensure!(Entry.size() <= MAX_SETTINGS, "{SETTINGS} is too large");
	Entry.take(MAX_SETTINGS).read_to_string(&mut Settings)?;
	let mut Seen = HashSet::new();
	let mut NewThemes = Vec::new();
	for Name in Zip.file_names() {
		let Name = Name?;
		let Some((Theme, _)) = Name.strip_prefix(THEMES).and_then(|N| N.split_once('/')) else { continue };
		if theme_name(Theme) && Seen.insert(Theme.to_lowercase()) && Root.is_some_and(|R| !R.join(Theme).exists()) {
			ensure!(NewThemes.len() < 128usize, "too many themes");
			NewThemes.push(Theme.to_string());
		}
	}
	NewThemes.sort_by_key(|N| N.to_lowercase());
	Ok(Exported { settings: Settings, new_themes: NewThemes })

}

pub fn install_themes(path: &Path, Root: &Path, Names: &[String]) -> Vec<String> {

	let One = |Name: &String| -> Result<()> {
		ensure!(theme_name(Name), "no folder name");
		let Target = Root.join(Name);
		ensure!(!Target.try_exists()?, "theme folder already exists");
		std::fs::create_dir_all(Root)?;
		let mut Zip = fw_archive::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(path)?))?;
		let Stage = Root.join(format!(".{Name}.{}.install", std::process::id()));
		std::fs::create_dir(&Stage)?;
		let result = unpack(&mut Zip, &format!("{THEMES}{Name}/"), &Stage, &|| false).and_then(|Files| {
			ensure!(Files > 0, "an empty theme");
			Ok(std::fs::rename(&Stage, &Target)?)
		});
		if result.is_err() {
			let _ = std::fs::remove_dir_all(&Stage);
		}
		result
	};
	Names
		.iter()
		.filter(|N| match One(N) {
			Ok(()) => false,
			Err(E) => {
				log::warn!("import settings: the theme {N} could not be taken: {E:#}");
				true
			}
		})
		.cloned()
		.collect()

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs;

	fn folder(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-settings-bundle-{Name}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		D

	}

	fn zip_of(path: &Path, Files: &[(&str, &[u8])]) {

		let mut Zip = fw_archive::ZipWriter::new(fs::File::create(path).unwrap());
		for (Name, Bytes) in Files {
			Zip.start_file(*Name, fw_archive::SimpleFileOptions::default()).unwrap();
			Zip.write_all(Bytes).unwrap();
		}
		Zip.finish().unwrap();

	}

	#[test]
	fn themes_travel_with_the_settings() {

		let D = folder("travel");
		let (From, To, File) = (D.join("from"), D.join("to"), D.join("out.zip"));
		fs::create_dir_all(From.join("Gün batımı/icons")).unwrap();
		fs::create_dir_all(From.join("Gün batımı/notes")).unwrap();
		fs::write(From.join("Gün batımı/theme.toml"), "[dark]\naccent = '#abcdef'").unwrap();
		fs::write(From.join("Gün batımı/icons/Folder.SVG"), "<svg/>").unwrap();
		fs::write(From.join("Gün batımı/readme.md"), "x").unwrap();
		fs::create_dir_all(From.join("Icons only/icons")).unwrap();
		fs::write(From.join("Icons only/icons/pdf.svg"), "<svg/>").unwrap();
		let Names = ["Gün batımı".to_string(), "Icons only".to_string()];

		fs::write(&File, "an older export").unwrap();
		assert_eq!(write(&File, "show_hidden = true\n", &From, &Names).unwrap(), ["Gün batımı\\notes", "Gün batımı\\readme.md"]);
		assert_eq!(fs::read_dir(&D).unwrap().count(), 2, "nothing half written stays (the themes folder and the file)");

		let Got = read(&File, Some(&To)).unwrap();
		assert_eq!(Got.settings, "show_hidden = true\n");
		assert_eq!(Got.new_themes, Names);
		assert!(install_themes(&File, &To, &Got.new_themes).is_empty());
		assert_eq!(fs::read_to_string(To.join("Gün batımı/theme.toml")).unwrap(), "[dark]\naccent = '#abcdef'");
		assert!(To.join("Gün batımı/icons/folder.svg").is_file() && To.join("Icons only/icons/pdf.svg").is_file());

		fs::write(To.join("Gün batımı/theme.toml"), "mine").unwrap();
		assert!(read(&File, Some(&To)).unwrap().new_themes.is_empty());
		assert_eq!(install_themes(&File, &To, &Names[..1]), Names[..1]);
		assert_eq!(fs::read_to_string(To.join("Gün batımı/theme.toml")).unwrap(), "mine");
		fs::remove_dir_all(D).unwrap();

	}

	#[test]
	fn a_plain_settings_file_is_still_read() {

		let D = folder("plain");
		fs::write(D.join("s.toml"), "show_hidden = true\n").unwrap();
		let Got = read(&D.join("s.toml"), Some(&D)).unwrap();
		assert!(Got.settings == "show_hidden = true\n" && Got.new_themes.is_empty());
		assert!(!is_bundle(Path::new("a.toml")) && !is_bundle(Path::new("a")) && is_bundle(Path::new("a.ZIP")));
		fs::remove_dir_all(D).unwrap();

	}

	#[test]
	fn a_file_from_someone_else_writes_only_themes_and_only_in_the_themes_folder() {

		let D = folder("hostile");
		let (Root, File) = (D.join("themes"), D.join("in.zip"));
		zip_of(
			&File,
			&[
				("settings.toml", b"a = 1"),
				("themes/../evil/theme.toml", b"x"),
				("themes/C:/theme.toml", b"x"),
				("themes/.hidden/theme.toml", b"x"),
				("themes/Program/theme.toml", b"x"),
				("themes/Program/run.exe", b"MZ"),
				("themes/Climber/icons/../../../out.svg", b"x"),
				("themes/Picture/icons/a.png", b"no picture"),
				("themes/Good/theme.toml", b"[dark]"),
			],
		);
		let Names = read(&File, Some(&Root)).unwrap().new_themes;
		assert_eq!(Names, ["Climber", "Good", "Picture", "Program"]);
		assert_eq!(install_themes(&File, &Root, &Names), ["Climber", "Picture", "Program"]);
		let There: Vec<_> = fs::read_dir(&Root).unwrap().flatten().map(|E| E.file_name()).collect();
		assert_eq!(There, ["Good"], "the refused ones leave nothing behind");
		assert_eq!(fs::read_dir(&D).unwrap().count(), 2);
		assert_eq!(install_themes(&File, &Root, &["../evil".into()]), ["../evil"]);
		zip_of(&File, &[("themes/Good/theme.toml", b"[dark]")]);
		assert!(read(&File, Some(&Root)).is_err(), "a zip without settings is no export");
		fs::remove_dir_all(D).unwrap();

	}
}
