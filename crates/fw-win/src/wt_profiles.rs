use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::thumbs::Bgra;

#[derive(Clone)]
pub struct Profile {
	pub name: String,
	pub id: String,
	pub unique_name: bool,
	pub icon: Option<Bgra>,
}

const FAMILIES: &[&str] = &["Microsoft.WindowsTerminal_8wekyb3d8bbwe", "Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe"];

const WSL_SOURCES: &[&str] = &["Windows.Terminal.Wsl", "Microsoft.WSL"];

pub fn profiles(Px: u32) -> Vec<Profile> {

	let Some((Text, Family)) = settings_text() else { return Vec::new() };
	let Package = Family.and_then(crate::dock::iconload::package_dir).or_else(|| crate::dock::iconload::package_dir(FAMILIES[0]));
	let Defaults = Package.as_ref().and_then(|D| std::fs::read_to_string(D.join("defaults.json")).ok()).map(|T| parse_list(&T).0).unwrap_or_default();
	let (mut List, Disabled) = parse_list(&Text);
	merge_fragments(&mut List, &fragments());
	let Installed = Installed::look();
	let Repeated = repeated_names(&List);
	List.into_iter()
		.filter(|P| !P.hidden && !P.name.trim().is_empty() && !Disabled.iter().any(|D| Some(D) == P.source.as_ref()) && Installed.shows(P))
		.map(|P| {
			let BuiltIn = P.guid.as_ref().and_then(|G| Defaults.iter().find(|D| D.guid.as_ref().is_some_and(|Dg| Dg.eq_ignore_ascii_case(G))));
			let Icon = P
				.icon
				.clone()
				.or_else(|| BuiltIn.and_then(|D| D.icon.clone()))
				.or_else(|| generated_icon(&P).map(str::to_string))
				.and_then(|I| icon_picture(&I, Package.as_deref(), Px))
				.or_else(|| {
					let Line = P.commandline.clone().or_else(|| BuiltIn.and_then(|D| D.commandline.clone()))?;
					program_icon(&Line, Px)
				});
			let UniqueName = !Repeated.contains(&P.name);
			Profile { id: P.guid.clone().unwrap_or_else(|| P.name.clone()), name: P.name, unique_name: UniqueName, icon: Icon }
		})
		.collect()

}

pub(crate) fn for_wsl_folder(Dir: &Path, Chosen: &str) -> Option<String> {

	let Distribution = wsl_distribution_of(Dir)?;
	let (Text, _) = settings_text()?;
	wsl_profile(&Text, &fragments(), &Distribution, Chosen)

}

fn wsl_distribution_of(Dir: &Path) -> Option<String> {

	let S = Dir.to_str()?;
	let (Host, Rest) = S.strip_prefix(r"\\")?.split_once('\\')?;
	if !Host.eq_ignore_ascii_case("wsl.localhost") && !Host.eq_ignore_ascii_case("wsl$") {
		return None;
	}
	Rest.split('\\').next().filter(|D| !D.is_empty()).map(str::to_string)

}

fn wsl_profile(Text: &str, Fragments: &[Raw], Distribution: &str, Chosen: &str) -> Option<String> {

	let (mut List, Disabled) = parse_list(Text);
	merge_fragments(&mut List, Fragments);
	let MadeForWsl = |P: &Raw| P.source.as_deref().is_some_and(|S| WSL_SOURCES.contains(&S));
	let Chosen = if Chosen.is_empty() { crate::shell::wt_default_profile(Text).unwrap_or_default() } else { Chosen };
	let Chosen = List.iter().find(|P| P.guid.as_ref().is_some_and(|G| G.eq_ignore_ascii_case(Chosen)) || P.name == Chosen);
	if Chosen.is_some_and(|P| !MadeForWsl(P) && P.commandline.as_deref().is_some_and(starts_wsl)) {
		return None;
	}
	List.iter()
		.find(|P| !P.hidden && MadeForWsl(P) && !Disabled.iter().any(|D| Some(D) == P.source.as_ref()) && P.name.eq_ignore_ascii_case(Distribution))
		.map(|P| P.guid.clone().unwrap_or_else(|| P.name.clone()))

}

fn starts_wsl(Commandline: &str) -> bool {

	let Line = Commandline.trim();
	let Program = match Line.strip_prefix('"') {
		Some(Rest) => Rest.split('"').next(),
		None => Line.split_whitespace().next(),
	};
	let Name = Program.unwrap_or_default().rsplit(['\\', '/']).next().unwrap_or_default();
	Name.eq_ignore_ascii_case("wsl.exe") || Name.eq_ignore_ascii_case("wsl")

}

fn repeated_names(List: &[Raw]) -> std::collections::HashSet<String> {

	let mut Seen = std::collections::HashSet::new();
	List.iter().filter(|P| !Seen.insert(P.name.as_str())).map(|P| P.name.clone()).collect()

}

fn settings_text() -> Option<(String, Option<&'static str>)> {

	let Local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
	for Family in FAMILIES {
		if let Ok(T) = std::fs::read_to_string(Local.join("Packages").join(Family).join(r"LocalState\settings.json")) {
			return Some((T, Some(Family)));
		}
	}
	std::fs::read_to_string(Local.join(r"Microsoft\Windows Terminal\settings.json")).ok().map(|T| (T, None))

}

#[derive(Clone, Debug, Default, PartialEq)]
struct Raw {
	name: String,
	guid: Option<String>,
	source: Option<String>,
	icon: Option<String>,
	commandline: Option<String>,
	hidden: bool,
	updates: Option<String>,
}

fn parse_list(Text: &str) -> (Vec<Raw>, Vec<String>) {

	let Ok(V) = serde_json::from_str::<Value>(&plain_json(Text)) else { return (Vec::new(), Vec::new()) };
	let List = match V.get("profiles") {
		Some(Value::Array(a)) => a.as_slice(),
		Some(Value::Object(O)) => O.get("list").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default(),
		_ => &[],
	};
	let S = |P: &Value, K: &str| P.get(K).and_then(Value::as_str).map(str::trim).filter(|S| !S.is_empty()).map(str::to_string);
	let Raws = List
		.iter()
		.map(|P| Raw {
			name: S(P, "name").unwrap_or_default(),
			guid: S(P, "guid"),
			source: S(P, "source"),
			icon: S(P, "icon"),
			commandline: S(P, "commandline"),
			hidden: P.get("hidden").and_then(Value::as_bool).unwrap_or(false),
			updates: S(P, "updates"),
		})
		.collect();
	let Disabled = V.get("disabledProfileSources").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
	(Raws, Disabled)

}

fn plain_json(Text: &str) -> String {

	let B = Text.as_bytes();
	let mut Out = Vec::with_capacity(B.len());
	let (mut I, mut InStr) = (0, false);
	while I < B.len() {
		let c = B[I];
		if InStr {
			Out.push(c);
			if c == b'\\' && I + 1 < B.len() {
				Out.push(B[I + 1]);
				I += 1;
			} else if c == b'"' {
				InStr = false;
			}
			I += 1;
			continue;
		}
		match c {
			b'"' => {
				InStr = true;
				Out.push(c);
				I += 1;
			}
			b'/' if B.get(I + 1) == Some(&b'/') => {
				while I < B.len() && B[I] != b'\n' {
					I += 1;
				}
			}
			b'/' if B.get(I + 1) == Some(&b'*') => {
				I += 2;
				while I < B.len() && !(B[I] == b'*' && B.get(I + 1) == Some(&b'/')) {
					I += 1;
				}
				I += 2;
			}
			b'}' | b']' => {
				let End = Out.iter().rposition(|X| !X.is_ascii_whitespace());
				if let Some(E) = End.filter(|&E| Out[E] == b',') {
					Out.remove(E);
				}
				Out.push(c);
				I += 1;
			}
			_ => {
				Out.push(c);
				I += 1;
			}
		}
	}
	String::from_utf8(Out).unwrap_or_default()

}

fn fragments() -> Vec<Raw> {

	let Roots = [std::env::var_os("LOCALAPPDATA"), std::env::var_os("ProgramData")];
	let mut Out = Vec::new();
	for Root in Roots.into_iter().flatten() {
		let Ok(Apps) = std::fs::read_dir(PathBuf::from(Root).join(r"Microsoft\Windows Terminal\Fragments")) else { continue };
		for App in Apps.flatten() {
			let Source = App.file_name().to_string_lossy().into_owned();
			let Ok(Files) = std::fs::read_dir(App.path()) else { continue };
			for F in Files.flatten() {
				if F.path().extension().is_some_and(|E| E.eq_ignore_ascii_case("json")) {
					let Text = std::fs::read_to_string(F.path()).unwrap_or_default();
					Out.extend(parse_list(&Text).0.into_iter().map(|mut P| {
						P.source = Some(Source.clone());
						P
					}));
				}
			}
		}
	}
	Out

}

fn merge_fragments(List: &mut Vec<Raw>, Fragments: &[Raw]) {

	let Same = |a: &Option<String>, B: &Option<String>| matches!((a, B), (Some(a), Some(B)) if a.eq_ignore_ascii_case(B));
	for F in Fragments {
		let Target = F.updates.clone().or_else(|| F.guid.clone());
		let Found = List.iter_mut().find(|P| Same(&P.guid, &Target) || (Target.is_none() && P.name == F.name && P.source == F.source));
		match Found {
			Some(P) => {
				P.icon = P.icon.take().or_else(|| F.icon.clone());
				P.commandline = P.commandline.take().or_else(|| F.commandline.clone());
			}
			None if F.updates.is_none() => List.push(F.clone()),
			None => {}
		}
	}

}

struct Installed {
	vs: Option<Vec<String>>,
	wsl: Vec<String>,
	pwsh: bool,
}

impl Installed {
	fn look() -> Self {
		Self { vs: visual_studios(), wsl: wsl_distributions(), pwsh: pwsh_installed() }
	}

	fn shows(&self, P: &Raw) -> bool {
		match P.source.as_deref() {
			Some("Windows.Terminal.VisualStudio") => self.vs.as_ref().is_none_or(|Vs| Vs.iter().any(|V| names_version(&P.name, V))),
			Some(S) if WSL_SOURCES.contains(&S) => self.wsl.iter().any(|D| D.eq_ignore_ascii_case(&P.name)),
			Some("Windows.Terminal.PowershellCore") => self.pwsh,
			_ => true,
		}
	}
}

fn names_version(Name: &str, Version: &str) -> bool {

	let Needle = format!("VS {Version}");
	Name.match_indices(&Needle).any(|(I, _)| !Name[I + Needle.len()..].starts_with(|c: char| c.is_ascii_digit()))

}

fn visual_studios() -> Option<Vec<String>> {

	let Dir = PathBuf::from(std::env::var_os("ProgramData")?).join(r"Microsoft\VisualStudio\Packages\_Instances");
	let Entries = std::fs::read_dir(Dir).ok()?;
	let mut Out = Vec::new();
	for E in Entries.flatten() {
		let Ok(Text) = std::fs::read_to_string(E.path().join("state.json")) else { continue };
		let Ok(V) = serde_json::from_str::<Value>(&Text) else { continue };
		if let Some(Line) = V.pointer("/catalogInfo/productLineVersion").and_then(Value::as_str) {
			Out.push(Line.to_string());
		}
	}
	Some(Out)

}

fn wsl_distributions() -> Vec<String> {

	let Ok(Lxss) = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Lxss") else { return Vec::new() };
	let Ok(Keys) = Lxss.keys() else { return Vec::new() };
	Keys.filter_map(|K| Lxss.open(&K).ok()?.get_string("DistributionName").ok()).collect()

}

fn pwsh_installed() -> bool {

	let Env = |K: &str| std::env::var_os(K).map(PathBuf::from);
	let InVersions = |Root: PathBuf| std::fs::read_dir(Root.join("PowerShell")).is_ok_and(|D| D.flatten().any(|V| V.path().join("pwsh.exe").is_file()));
	if ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].into_iter().filter_map(Env).any(InVersions) {
		return true;
	}
	let Alias = Env("LOCALAPPDATA").map(|L| L.join(r"Microsoft\WindowsApps\pwsh.exe"));
	let Tool = Env("USERPROFILE").map(|U| U.join(r".dotnet\tools\pwsh.exe"));
	[Alias, Tool].into_iter().flatten().any(|P| std::fs::symlink_metadata(P).is_ok())

}

fn generated_icon(P: &Raw) -> Option<&'static str> {
	Some(match P.source.as_deref()? {
		"Windows.Terminal.PowershellCore" if P.name.contains("Preview") => "ms-appx:///ProfileIcons/pwsh-preview.png",
		"Windows.Terminal.PowershellCore" => "ms-appx:///ProfileIcons/pwsh.png",
		"Windows.Terminal.Azure" => "ms-appx:///ProfileIcons/{b453ae62-4e3d-5e58-b989-0a998ec441b8}.png",
		"Windows.Terminal.VisualStudio" if P.name.contains("PowerShell") => "ms-appx:///ProfileIcons/vs-powershell.png",
		"Windows.Terminal.VisualStudio" => "ms-appx:///ProfileIcons/vs-cmd.png",
		"Windows.Terminal.Wsl" | "Microsoft.WSL" => "ms-appx:///ProfileIcons/{9acb9455-ca41-5af7-950f-6bca1bc9722f}.png",
		_ => return None,
	})
}

fn icon_location(Icon: &str, Package: Option<&Path>) -> Option<(PathBuf, i32)> {

	let Icon = Icon.trim().trim_matches('"');
	let Lower = Icon.to_ascii_lowercase();
	if let Some(Rest) = Lower.strip_prefix("ms-appx:///") {
		let Rel = &Icon[Icon.len() - Rest.len()..];
		return Some((Package?.join(Rel.replace('/', "\\")), 0));
	}
	if Lower.starts_with("ms-appdata:///local/") {
		let Rel = &Icon["ms-appdata:///local/".len()..];
		let Family = Package?.file_name()?.to_string_lossy().into_owned();
		let (Name, Publisher) = (Family.split('_').next()?, Family.rsplit('_').next()?);
		let Local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Packages").join(format!("{Name}_{Publisher}")).join("LocalState");
		return Some((Local.join(Rel.replace('/', "\\")), 0));
	}
	let Expanded = crate::localized::expand_env(Icon);
	let LooksLikePath = Expanded.contains(['\\', '/']) || Expanded.contains(':');
	if !LooksLikePath {
		return None;
	}
	let (path, Index) = match Expanded.rsplit_once(',') {
		Some((P, I)) if I.trim().parse::<i32>().is_ok() => (P.to_string(), I.trim().parse().unwrap_or(0)),
		_ => (Expanded, 0),
	};
	Some((PathBuf::from(path.replace('/', "\\")), Index))

}

fn icon_picture(Icon: &str, Package: Option<&Path>, Px: u32) -> Option<Bgra> {

	let (path, Index) = icon_location(Icon, Package)?;
	let Ext = path.extension().map(|E| E.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
	match Ext.as_str() {
		"ico" | "exe" | "dll" => crate::dock::icons::extract_resource(&path, Index, Px).map(|B| crate::dock::resample::square(&B, Px)),
		_ => scaled_files(&path, Px).into_iter().find_map(|P| picture_file(&P, Px)),
	}

}

fn scaled_files(path: &Path, Px: u32) -> Vec<PathBuf> {

	let (Some(Stem), Some(Ext)) = (path.file_stem(), path.extension()) else { return vec![path.to_path_buf()] };
	let (Stem, Ext) = (Stem.to_string_lossy(), Ext.to_string_lossy());
	let mut Scales = [100u32, 125, 150, 200, 400].to_vec();
	let Need = Px * 100 / 16;
	Scales.sort_by_key(|&S| (S < Need, if S < Need { u32::MAX - S } else { S }));
	let mut Out: Vec<PathBuf> = Scales.into_iter().map(|S| path.with_file_name(format!("{Stem}.scale-{S}.{Ext}"))).collect();
	Out.push(path.to_path_buf());
	Out

}

fn picture_file(path: &Path, Px: u32) -> Option<Bgra> {

	let Img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?.to_rgba8();
	let (Width, Height) = Img.dimensions();
	let mut Data = Img.into_raw();
	Data.as_chunks_mut::<4>().0.iter_mut().for_each(|P| P.swap(0, 2));
	Some(crate::dock::resample::square(&Bgra { width: Width, height: Height, data: Data }, Px))

}

fn program_icon(Commandline: &str, Px: u32) -> Option<Bgra> {

	let Line = crate::localized::expand_env(Commandline.trim());
	let Program = match Line.strip_prefix('"') {
		Some(Rest) => Rest.split('"').next()?.to_string(),
		None => Line.split_whitespace().next()?.to_string(),
	};
	let path = PathBuf::from(Program.replace('/', "\\"));
	(path.is_absolute() && path.is_file()).then(|| crate::dock::icons::extract_resource(&path, 0, Px).map(|B| crate::dock::resample::square(&B, Px)))?

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn comments_and_trailing_commas_are_left_out() {

		let Text = "{\n // a comment\n \"a\": \"x // not a comment\", /* block */ \"b\": [1, 2,],\n \"c\": {\"d\": \"\\\"q\\\"\",},\n}";
		let V: Value = serde_json::from_str(&plain_json(Text)).unwrap();
		assert_eq!(V["a"], "x // not a comment");
		assert_eq!(V["b"], serde_json::json!([1, 2]));
		assert_eq!(V["c"]["d"], "\"q\"");

	}

	#[test]
	fn the_list_is_read_from_both_shapes() {

		let New = r#"{"disabledProfileSources": ["Windows.Terminal.Azure"], "profiles": {"defaults": {}, "list": [{"name": "Windows PowerShell", "guid": "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}", "hidden": false}, {"name": "Old", "hidden": true}]}}"#;
		let (List, Disabled) = parse_list(New);
		assert_eq!(List.len(), 2);
		assert_eq!(List[0].guid.as_deref(), Some("{61c54bbd-c2c6-5271-96e7-009a87ff44bf}"));
		assert!(List[1].hidden);
		assert_eq!(Disabled, ["Windows.Terminal.Azure"]);
		let Twice = r#"{"profiles": [{"name": "Ubuntu", "hidden": true}, {"name": "Ubuntu"}, {"name": "cmd"}]}"#;
		assert_eq!(repeated_names(&parse_list(Twice).0), ["Ubuntu".to_string()].into(), "a hidden one takes the name too");
		let Old = r#"{"profiles": [{"name": "cmd", "icon": "ms-appx:///ProfileIcons/x.png"}]}"#;
		assert_eq!(parse_list(Old).0[0].icon.as_deref(), Some("ms-appx:///ProfileIcons/x.png"));
		assert!(parse_list("not json").0.is_empty());

	}

	#[test]
	fn a_wsl_folder_names_its_distribution() {

		let Of = |P: &str| wsl_distribution_of(Path::new(P));
		assert_eq!(Of(r"\\wsl.localhost\Ubuntu\home\me").as_deref(), Some("Ubuntu"));
		assert_eq!(Of(r"\\WSL$\Debian").as_deref(), Some("Debian"));
		assert_eq!(Of(r"\\wsl.localhost\"), None);
		assert_eq!(Of(r"\\nas\Ubuntu\home"), None);
		assert_eq!(Of(r"C:\wsl.localhost\Ubuntu"), None);

	}

	#[test]
	fn a_wsl_folder_opens_with_its_distributions_profile() {

		let Text = r#"{"defaultProfile": "{mine}", "disabledProfileSources": [], "profiles": {"list": [
            {"name": "Windows PowerShell", "guid": "{ps}", "commandline": "powershell.exe"},
            {"name": "Ubuntu", "guid": "{look-alike}", "commandline": "cmd.exe"},
            {"name": "Ubuntu", "guid": "{old}", "source": "Windows.Terminal.Wsl", "hidden": true},
            {"name": "Ubuntu", "guid": "{ubuntu}", "source": "Microsoft.WSL"},
            {"name": "Debian", "guid": "{debian}", "source": "Windows.Terminal.Wsl"},
            {"name": "Mine", "guid": "{mine}", "commandline": "\"C:\\Windows\\System32\\wsl.exe\" -d Ubuntu -- fish"},
        ]}}"#;
		let Pick = |Text: &str, Distribution: &str, Chosen: &str| wsl_profile(Text, &[], Distribution, Chosen);
		assert_eq!(Pick(Text, "ubuntu", "{PS}").as_deref(), Some("{ubuntu}"), "not the hidden one, nor another profile of the name");
		assert_eq!(Pick(Text, "Debian", "{ubuntu}").as_deref(), Some("{debian}"), "another distribution's profile gives way");
		assert_eq!(Pick(Text, "Arch", "{ps}"), None, "no profile for it");
		for Chosen in ["{mine}", "Mine", ""] {
			assert_eq!(Pick(Text, "Ubuntu", Chosen), None, "{Chosen}");
		}
		let Off = Text.replace(r#"Sources": []"#, r#"Sources": ["Windows.Terminal.Wsl"]"#);
		assert_eq!(Pick(&Off, "Debian", "{ps}"), None, "Windows Terminal does not have the profiles of a source turned off");
		let Fragment = Raw { name: "Arch".into(), guid: Some("{arch}".into()), source: Some("Microsoft.WSL".into()), ..Default::default() };
		assert_eq!(wsl_profile(Text, &[Fragment], "Arch", "{ps}").as_deref(), Some("{arch}"));

	}

	#[test]
	fn a_fragment_fills_its_stub_and_adds_what_is_missing() {

		let mut List = vec![Raw { name: "Git Bash".into(), guid: Some("{2ece5bfe-50ed-5f3a-ab87-5cd4baafed2b}".into()), source: Some("Git".into()), ..Default::default() }];
		let Fragments = [
			Raw { name: "Git Bash".into(), guid: Some("{2ECE5BFE-50ed-5f3a-ab87-5cd4baafed2b}".into()), icon: Some("C:/Git/git.ico".into()), commandline: Some("bash.exe".into()), source: Some("Git".into()), ..Default::default() },
			Raw { name: "Tool".into(), source: Some("Tool".into()), ..Default::default() },
			Raw { updates: Some("{nothing}".into()), icon: Some("x.ico".into()), ..Default::default() },
		];
		merge_fragments(&mut List, &Fragments);
		assert_eq!(List.len(), 2, "the update of a profile that is not there adds nothing");
		assert_eq!(List[0].icon.as_deref(), Some("C:/Git/git.ico"));
		assert_eq!(List[0].commandline.as_deref(), Some("bash.exe"));
		assert_eq!(List[1].name, "Tool");

	}

	#[test]
	fn visual_studio_profiles_are_matched_to_their_version() {

		assert!(names_version("Developer PowerShell for VS 18", "18"));
		assert!(names_version("Developer Command Prompt for VS 2022", "2022"));
		assert!(!names_version("Developer Command Prompt for VS 2022", "18"));
		assert!(!names_version("Developer Command Prompt for VS 180", "18"));
		assert!(names_version("Developer PowerShell for VS 18 (Preview)", "18"));
		let Installed = Installed { vs: Some(vec!["18".into()]), wsl: vec!["Ubuntu".into()], pwsh: false };
		let Vs = |Name: &str| Raw { name: Name.into(), source: Some("Windows.Terminal.VisualStudio".into()), ..Default::default() };
		assert!(Installed.shows(&Vs("Developer PowerShell for VS 18")));
		assert!(!Installed.shows(&Vs("Developer PowerShell for VS 2022")), "an orphan of a removed Visual Studio");
		assert!(Installed.shows(&Raw { name: "ubuntu".into(), source: Some("Windows.Terminal.Wsl".into()), ..Default::default() }));
		assert!(!Installed.shows(&Raw { name: "PowerShell".into(), source: Some("Windows.Terminal.PowershellCore".into()), ..Default::default() }));
		assert!(Installed.shows(&Raw { name: "Git Bash".into(), source: Some("Git".into()), ..Default::default() }));
		let Unknown = Installed { vs: None, wsl: Vec::new(), pwsh: true };
		assert!(Unknown.shows(&Vs("Developer PowerShell for VS 2022")), "kept when the installed ones cannot be read");

	}

	#[test]
	fn icons_are_found_in_the_package_or_on_disk() {

		let Pkg = Path::new(r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.25.3131.0_x64__8wekyb3d8bbwe");
		assert_eq!(icon_location("ms-appx:///ProfileIcons/pwsh.png", Some(Pkg)), Some((Pkg.join(r"ProfileIcons\pwsh.png"), 0)));
		assert_eq!(icon_location("ms-appx:///x.png", None), None);
		assert_eq!(icon_location("C:/Program Files/Git/git.ico", None), Some((PathBuf::from(r"C:\Program Files\Git\git.ico"), 0)));
		assert_eq!(icon_location(r"C:\Windows\System32\shell32.dll,3", None), Some((PathBuf::from(r"C:\Windows\System32\shell32.dll"), 3)));
		assert_eq!(icon_location("🐧", None), None);
		assert_eq!(icon_location("\u{E756}", None), None);
		assert_eq!(icon_location("none", None), None);
		let Local = icon_location("ms-appdata:///Local/me.png", Some(Pkg)).unwrap().0;
		assert!(Local.ends_with(r"Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe\LocalState\me.png"), "{Local:?}");

	}

	#[test]
	fn the_scaled_file_with_enough_pixels_comes_first() {

		let Names = |Px| scaled_files(Path::new(r"C:\p\x.png"), Px).iter().map(|P| P.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
		assert_eq!(Names(32)[..3], ["x.scale-200.png", "x.scale-400.png", "x.scale-150.png"]);
		assert_eq!(Names(16)[0], "x.scale-100.png");
		assert_eq!(Names(24)[0], "x.scale-150.png");
		assert_eq!(Names(32).last().unwrap(), "x.png");

	}

	#[test]
	fn generated_profiles_get_windows_terminals_own_icons() {

		let Raw = |Name: &str, Source: &str| Raw { name: Name.into(), source: Some(Source.into()), ..Default::default() };
		assert_eq!(generated_icon(&Raw("Developer PowerShell for VS 18", "Windows.Terminal.VisualStudio")), Some("ms-appx:///ProfileIcons/vs-powershell.png"));
		assert_eq!(generated_icon(&Raw("Developer Command Prompt for VS 18", "Windows.Terminal.VisualStudio")), Some("ms-appx:///ProfileIcons/vs-cmd.png"));
		assert_eq!(generated_icon(&Raw("PowerShell 7 Preview", "Windows.Terminal.PowershellCore")), Some("ms-appx:///ProfileIcons/pwsh-preview.png"));
		assert_eq!(generated_icon(&Raw("Git Bash", "Git")), None);

	}
}
