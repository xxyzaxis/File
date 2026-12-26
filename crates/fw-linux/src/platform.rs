#![allow(dead_code, unused_variables)]

pub mod accent {
	use std::sync::atomic::{AtomicU32, Ordering};

	pub const DEFAULT_ACCENT: u32 = 0x0078D4;
	static OVERRIDE: AtomicU32 = AtomicU32::new(u32::MAX);

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub struct AccentPalette {
		pub shades: [u32; 7],
	}

	impl AccentPalette {
		pub fn light2(&self) -> u32 { self.shades[1] }
		pub fn dark1(&self) -> u32 { self.shades[4] }
		pub fn base(&self) -> u32 { self.shades[3] }
	}

	pub fn parse_palette(Raw: &[u8]) -> Option<AccentPalette> {

		if Raw.len() < 28 { return None; }
		let mut Shades = [0u32; 7];
		for (I, Chunk) in Raw.chunks_exact(4).take(7).enumerate() {
			Shades[I] = ((Chunk[0] as u32) << 16) | ((Chunk[1] as u32) << 8) | (Chunk[2] as u32);
		}
		Some(AccentPalette { shades: Shades })

	}

	static GNOME: std::sync::OnceLock<(Option<u32>, Option<bool>)> = std::sync::OnceLock::new();
	static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

	fn home() -> std::path::PathBuf { std::env::var_os("HOME").map(Into::into).unwrap_or_default() }

	fn rgb_of(Text: &str) -> Option<u32> {

		let P: Vec<u32> = Text.split(',').filter_map(|X| X.trim().parse().ok()).collect();
		(P.len() >= 3).then(|| (P[0].min(255) << 16) | (P[1].min(255) << 8) | P[2].min(255))

	}

	fn kde_value(Section: &str, Key: &str) -> Option<String> {
		kde_value_in(&std::fs::read_to_string(dirs::config_dir()?.join("kdeglobals")).ok()?, Section, Key)
	}

	fn kde_value_in(Text: &str, Section: &str, Key: &str) -> Option<String> {

		let mut Inside = false;
		for Line in Text.lines() {
			let Line = Line.trim();
			if Line.starts_with('[') {
				Inside = Line == format!("[{Section}]");
			} else if Inside {
				if let Some(V) = Line.strip_prefix(Key).and_then(|R| R.strip_prefix('=')) {
					return Some(V.to_string());
				}
			}
		}
		None

	}

	fn pywal() -> Option<(u32, bool)> {
		pywal_in(&std::fs::read_to_string(home().join(".cache/wal/colors.json")).ok()?)
	}

	fn pywal_in(Text: &str) -> Option<(u32, bool)> {

		let V: serde_json::Value = serde_json::from_str(Text).ok()?;
		let Accent = parse_hex(V["colors"]["color4"].as_str()?)?;
		let Bg = parse_hex(V["special"]["background"].as_str()?)?;
		Some((Accent, luminance(Bg) < 0.5))

	}

	pub fn gnome_named(Name: &str) -> Option<u32> {
		Some(match Name.trim().trim_matches('\'') {
			"blue" => 0x3584E4,
			"teal" => 0x2190A4,
			"green" => 0x3A944A,
			"yellow" => 0xC88800,
			"orange" => 0xED5B00,
			"red" => 0xE62D42,
			"pink" => 0xD56199,
			"purple" => 0x9141AC,
			"slate" => 0x6F8396,
			_ => return None,
		})
	}

	fn gnome() -> (Option<u32>, Option<bool>) {

		if let Some(V) = GNOME.get() {
			return *V;
		}
		if !ASKED.swap(true, Ordering::Relaxed) {
			std::thread::spawn(|| {
				let ask = |Key: &str| {
					std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", Key]).stderr(std::process::Stdio::null()).output().ok()
						.filter(|O| O.status.success()).map(|O| String::from_utf8_lossy(&O.stdout).trim().to_string())
				};
				let Accent = ask("accent-color").and_then(|N| gnome_named(&N));
				let Dark = ask("color-scheme").map(|S| S.contains("dark"));
				let _ = GNOME.set((Accent, Dark));
			});
		}
		(None, None)

	}

	fn luminance(C: u32) -> f32 {

		let (R, G, B) = ((C >> 16) & 255, (C >> 8) & 255, C & 255);
		(0.2126 * R as f32 + 0.7152 * G as f32 + 0.0722 * B as f32) / 255.0

	}

	static LAST: parking_lot::Mutex<Option<(std::time::Instant, Option<u32>, bool, bool)>> = parking_lot::Mutex::new(None);

	pub fn forget() { *LAST.lock() = None; }

	fn desktop() -> (Option<u32>, bool) {

		let mut Last = LAST.lock();
		let GnomeNow = GNOME.get().is_some();
		if let Some((At, A, D, HadGnome)) = *Last {
			if At.elapsed() < std::time::Duration::from_secs(3) && HadGnome == GnomeNow {
				return (A, D);
			}
		}
		let Accent = kde_value("General", "AccentColor").and_then(|V| rgb_of(&V)).or_else(|| pywal().map(|P| P.0)).or_else(|| gnome().0);
		let Dark = read_dark();
		*Last = Some((std::time::Instant::now(), Accent, Dark, GNOME.get().is_some()));
		(Accent, Dark)

	}

	pub fn desktop_accent() -> Option<u32> { desktop().0 }

	fn mix(C: u32, With: u32, t: f32) -> u32 {

		let Ch = |S: u32| -> u32 {
			let (A, B) = (((C >> S) & 255) as f32, ((With >> S) & 255) as f32);
			((A + (B - A) * t).round() as u32).min(255) << S
		};
		Ch(16) | Ch(8) | Ch(0)

	}

	pub fn system_palette() -> Option<AccentPalette> { Some(from_color(desktop_accent().unwrap_or(DEFAULT_ACCENT))) }

	pub fn set_override(Color: Option<u32>) {
		OVERRIDE.store(Color.unwrap_or(u32::MAX), Ordering::Relaxed);
	}

	pub fn override_color() -> Option<u32> {

		let V = OVERRIDE.load(Ordering::Relaxed);
		(V != u32::MAX).then_some(V)

	}

	pub fn palette() -> Option<AccentPalette> {
		Some(from_color(color()))
	}

	pub fn from_color(Base: u32) -> AccentPalette {

		let W = 0xFFFFFF;
		AccentPalette { shades: [mix(Base, W, 0.60), mix(Base, W, 0.40), mix(Base, W, 0.20), Base, mix(Base, 0, 0.20), mix(Base, 0, 0.40), mix(Base, 0, 0.60)] }

	}

	pub fn parse_hex(Text: &str) -> Option<u32> {

		let S = Text.trim().trim_start_matches('#');
		if S.len() != 6 { return None; }
		u32::from_str_radix(S, 16).ok()

	}

	pub fn to_hex(Color: u32) -> String { format!("#{:06X}", Color & 0x00FF_FFFF) }
	pub fn color() -> u32 { override_color().or_else(desktop_accent).unwrap_or(DEFAULT_ACCENT) }
	pub fn dark_from_value(LightTheme: Option<u32>) -> bool { LightTheme == Some(0) }
	pub fn system_is_dark() -> bool { desktop().1 }
	fn read_dark() -> bool {

		if let Some(Bg) = kde_value("Colors:Window", "BackgroundNormal").and_then(|V| rgb_of(&V)) {
			return luminance(Bg) < 0.5;
		}
		if let Some((_, Dark)) = pywal() {
			return Dark;
		}
		if let Some(Dark) = gnome().1 {
			return Dark;
		}
		std::env::var("GTK_THEME").map_or(true, |t| t.to_ascii_lowercase().contains("dark"))

	}
	pub fn apps_use_dark() -> bool { system_is_dark() }

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn kde_accent_and_window_colour_are_read() {

			let Text = "[General]\nAccentColor=61,174,233\n\n[Colors:Window]\nBackgroundNormal=32,35,38\n";
			assert_eq!(kde_value_in(Text, "General", "AccentColor").and_then(|V| rgb_of(&V)), Some(0x3DAEE9));
			let Bg = kde_value_in(Text, "Colors:Window", "BackgroundNormal").and_then(|V| rgb_of(&V)).unwrap();
			assert!(luminance(Bg) < 0.5);
			assert_eq!(kde_value_in(Text, "Colors:View", "BackgroundNormal"), None);

		}

		#[test]
		fn a_pywal_palette_gives_the_accent_and_dark() {

			let Text = r##"{"special": {"background": "#0b0d10", "foreground": "#c2c2c3"}, "colors": {"color0": "#0b0d10", "color4": "#3D5E85"}}"##;
			assert_eq!(pywal_in(Text), Some((0x3D5E85, true)));
			assert_eq!(pywal_in("{}"), None);

		}

		#[test]
		fn gnome_names_and_shades() {

			assert_eq!(gnome_named("'purple'"), Some(0x9141AC));
			assert_eq!(gnome_named("'nope'"), None);
			let P = from_color(0x3D5E85);
			assert_eq!(P.base(), 0x3D5E85);
			assert!(luminance(P.light2()) > luminance(P.base()) && luminance(P.dark1()) < luminance(P.base()));

		}
	}
}

pub mod apppkg {
	use std::path::Path;

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Kind { Msix, MsixBundle, Apk, Ipa, Nuget }

	#[derive(Debug, Clone, Default)]
	pub struct AppInfo {
		pub name: Option<String>,
		pub id: Option<String>,
		pub version: Option<String>,
		pub publisher: Option<String>,
		pub arch: Vec<String>,
		pub min_os: Option<String>,
		pub permissions: usize,
		pub description: Option<String>,
		pub icon_png: Option<Vec<u8>>,
	}

	pub fn icon(_bytes: &[u8], _max: u32) -> Option<crate::thumbs::Bgra> { None }
	pub fn kind_of(_path: &Path) -> Option<Kind> { None }
	pub fn info(_path: &Path) -> Option<(Kind, AppInfo)> { None }
}

pub mod apps {
	use std::path::{Path, PathBuf};

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub struct App {
		pub name: String,
		pub id: String,
	}

	impl App {
		pub fn parsing(&self) -> String { self.id.clone() }
	}

	#[derive(Debug, Clone)]
	pub enum Direct {
		Shortcut(PathBuf),
		Packaged(String),
		Nothing,
	}

	pub fn direct_way(_id: &str, _target: Option<PathBuf>, _args: Option<String>, _shortcut: Option<PathBuf>) -> Direct {
		Direct::Nothing
	}
	pub fn direct_way_of(_app: &App) -> Direct { Direct::Nothing }
	pub fn launch_directly_for_probe(_app: &App) -> anyhow::Result<()> { anyhow::bail!("not implemented on Linux yet") }

	fn data_dirs() -> Vec<PathBuf> {

		let mut V = Vec::new();
		if let Some(D) = dirs::data_dir() {
			V.push(D);
		}
		let Sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
		V.extend(Sys.split(':').filter(|S| !S.is_empty()).map(PathBuf::from));
		V

	}

	#[derive(Debug, Clone, PartialEq, Eq)]
	struct Entry {
		id: String,
		name: String,
		exec: String,
		icon: String,
	}

	fn entry_of(Id: &str, Text: &str) -> Option<Entry> {

		let mut Section = false;
		let (mut Name, mut Exec, mut Icon, mut Kind) = (String::new(), String::new(), String::new(), String::new());
		let (mut TryExec, mut Hidden, mut NoDisplay) = (None, false, false);
		for Line in Text.lines() {
			let Line = Line.trim();
			if Line.starts_with('[') {
				Section = Line == "[Desktop Entry]";
				continue;
			}
			if !Section || Line.starts_with('#') {
				continue;
			}
			let Some((K, V)) = Line.split_once('=') else { continue };
			let V = V.trim();
			match K.trim() {
				"Name" => Name = V.to_string(),
				"Exec" => Exec = V.to_string(),
				"Icon" => Icon = V.to_string(),
				"TryExec" => TryExec = Some(V.to_string()),
				"Type" => Kind = V.to_string(),
				"NoDisplay" => NoDisplay = V.eq_ignore_ascii_case("true"),
				"Hidden" => Hidden = V.eq_ignore_ascii_case("true"),
				_ => {}
			}
		}
		if Kind != "Application" || Hidden || NoDisplay || Name.is_empty() || Exec.is_empty() {
			return None;
		}
		if let Some(t) = TryExec.filter(|t| !t.is_empty()) {
			let There = if t.contains('/') { Path::new(&t).is_file() } else { crate::on_path(&t) };
			if !There {
				return None;
			}
		}
		Some(Entry { id: Id.to_string(), name: Name, exec: Exec, icon: Icon })

	}

	fn entries_in(Dirs: &[PathBuf]) -> Vec<Entry> {

		let mut ById: std::collections::BTreeMap<String, Entry> = std::collections::BTreeMap::new();
		for D in Dirs {
			let Ok(Rd) = std::fs::read_dir(D.join("applications")) else { continue };
			for E in Rd.flatten() {
				let path = E.path();
				if path.extension().and_then(|X| X.to_str()) != Some("desktop") {
					continue;
				}
				let Some(Id) = path.file_name().and_then(|N| N.to_str()).map(str::to_string) else { continue };
				if ById.contains_key(&Id) {
					continue;
				}
				let Ok(Text) = std::fs::read_to_string(&path) else { continue };
				if let Some(entry) = entry_of(&Id, &Text) {
					ById.insert(Id, entry);
				}
			}
		}
		let mut V: Vec<Entry> = ById.into_values().collect();
		V.sort_by(|A, B| A.name.to_lowercase().cmp(&B.name.to_lowercase()).then_with(|| A.id.cmp(&B.id)));
		V

	}

	pub fn list() -> anyhow::Result<Vec<App>> {
		Ok(entries_in(&data_dirs()).into_iter().map(|E| App { name: E.name, id: E.id }).collect())
	}

	fn exec_argv(Exec: &str, Icon: &str, Name: &str, DesktopFile: &str) -> Option<Vec<String>> {

		let mut Out = Vec::new();
		for W in crate::thumbnails::split_args(Exec) {
			let mut Word = String::new();
			let mut Chars = W.chars();
			while let Some(C) = Chars.next() {
				if C != '%' {
					Word.push(C);
					continue;
				}
				match Chars.next() {
					Some('f' | 'F' | 'u' | 'U') => {}
					Some('i') if W == "%i" => {
						if !Icon.is_empty() {
							Out.push("--icon".into());
							Out.push(Icon.into());
						}
					}
					Some('c') => Word.push_str(Name),
					Some('k') => Word.push_str(DesktopFile),
					Some('%') => Word.push('%'),
					Some('d' | 'D' | 'n' | 'N' | 'v' | 'm') => {}
					Some(Other) => {
						Word.push('%');
						Word.push(Other);
					}
					None => Word.push('%'),
				}
			}
			if !Word.is_empty() {
				Out.push(Word);
			}
		}
		(!Out.is_empty()).then_some(Out)

	}

	fn spawn(Argv: &[String]) -> anyhow::Result<()> {

		let mut Child = std::process::Command::new(&Argv[0])
			.args(&Argv[1..])
			.stdin(std::process::Stdio::null())
			.stdout(std::process::Stdio::null())
			.stderr(std::process::Stdio::null())
			.spawn()
			.map_err(|E| anyhow::anyhow!("{}: {E}", Argv[0]))?;
		std::thread::spawn(move || {
			let _ = Child.wait();
		});
		Ok(())

	}

	pub fn launch(App: &App) -> anyhow::Result<()> {

		let Dirs = data_dirs();
		let entry = entries_in(&Dirs).into_iter().find(|E| E.id == App.id).ok_or_else(|| anyhow::anyhow!("{}: no application entry", App.id))?;
		let File = Dirs.iter().map(|D| D.join("applications").join(&entry.id)).find(|P| P.is_file()).unwrap_or_default();
		let Argv = exec_argv(&entry.exec, &entry.icon, &entry.name, &File.to_string_lossy())
			.ok_or_else(|| anyhow::anyhow!("{}: empty Exec=", entry.id))?;
		spawn(&Argv)

	}

	#[cfg(test)]
	mod tests {
		use super::*;

		fn scratch(Name: &str) -> PathBuf {

			let D = std::env::temp_dir().join(format!("fw-apps-{Name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&D);
			std::fs::create_dir_all(&D).unwrap();
			D

		}

		fn desktop(Name: &str, Exec: &str) -> String {
			format!("[Desktop Entry]\nType=Application\nName={Name}\nExec={Exec}\n")
		}

		#[test]
		fn the_installed_applications_are_listed() {

			let D = scratch("xdg");
			let Apps = D.join("applications");
			std::fs::create_dir_all(&Apps).unwrap();
			std::fs::write(Apps.join("firefox.desktop"), desktop("Firefox", "/usr/bin/firefox %u")).unwrap();
			std::fs::write(Apps.join("hidden.desktop"), "[Desktop Entry]\nType=Application\nName=Hidden\nExec=x\nNoDisplay=true\n").unwrap();
			unsafe {
				std::env::set_var("XDG_DATA_HOME", &D);
				std::env::set_var("XDG_DATA_DIRS", D.join("system"));
			}
			let Got = list();
			unsafe {
				std::env::remove_var("XDG_DATA_HOME");
				std::env::remove_var("XDG_DATA_DIRS");
			}
			let Names: Vec<String> = Got.unwrap().into_iter().map(|A| A.name).collect();
			assert_eq!(Names, ["Firefox"]);
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn the_application_list_is_read_once_per_id_and_sorted() {

			let D = scratch("list");
			let (User, System) = (D.join("user").join("applications"), D.join("system").join("applications"));
			std::fs::create_dir_all(&User).unwrap();
			std::fs::create_dir_all(&System).unwrap();
			std::fs::write(User.join("firefox.desktop"), desktop("Firefox", "/usr/bin/firefox %u")).unwrap();
			std::fs::write(System.join("firefox.desktop"), desktop("Firefox (system)", "/usr/bin/firefox")).unwrap();
			std::fs::write(System.join("gimp.desktop"), desktop("GIMP", "gimp %U")).unwrap();
			std::fs::write(System.join("hidden.desktop"), "[Desktop Entry]\nType=Application\nName=Hidden\nExec=x\nNoDisplay=true\n").unwrap();
			std::fs::write(System.join("gone.desktop"), "[Desktop Entry]\nType=Application\nName=Gone\nExec=x\nHidden=true\n").unwrap();
			std::fs::write(System.join("link.desktop"), "[Desktop Entry]\nType=Link\nName=A link\nURL=https://example.com\n").unwrap();
			std::fs::write(System.join("nothere.desktop"), "[Desktop Entry]\nType=Application\nName=Not here\nExec=x\nTryExec=/nonexistent/program\n").unwrap();
			std::fs::write(System.join("notes.txt"), "not a desktop entry").unwrap();
			let Got: Vec<String> = entries_in(&[D.join("user"), D.join("system")]).into_iter().map(|E| E.name).collect();
			assert_eq!(Got, ["Firefox", "GIMP"]);
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn an_exec_line_becomes_the_program_and_its_arguments() {

			let argv = |Exec, Icon, Name, File| exec_argv(Exec, Icon, Name, File).unwrap();
			assert_eq!(argv("/usr/bin/firefox --new-window %u", "firefox", "Firefox", "/x/f.desktop"), ["/usr/bin/firefox", "--new-window"]);
			assert_eq!(argv("gimp %i %c %k %%", "gimp", "GIMP", "/x/g.desktop"), ["gimp", "--icon", "gimp", "GIMP", "/x/g.desktop", "%"]);
			assert_eq!(argv("app %i", "", "App", ""), ["app"]);
			assert_eq!(exec_argv("%f", "", "", ""), None, "nothing to start");

		}

		#[test]
		fn field_codes_inside_an_argument_are_expanded() {

			let argv = |Exec, Icon, Name, File| exec_argv(Exec, Icon, Name, File).unwrap();
			assert_eq!(
				argv("app --title=%c --icon=%k %d", "appicon", "My App", "/x/a.desktop"),
				["app", "--title=My App", "--icon=/x/a.desktop"]
			);
			assert_eq!(argv("app %%f", "", "", ""), ["app", "%f"], "%% is a percent, not a code");
			assert_eq!(argv("app --icon=%i", "appicon", "", ""), ["app", "--icon=%i"], "a two-argument code only whole");

		}

		#[test]
		fn an_application_starts_from_its_entry() {

			let D = scratch("launch");
			let Apps = D.join("applications");
			std::fs::create_dir_all(&Apps).unwrap();
			let Mark = D.join("started");
			std::fs::write(Apps.join("probe.desktop"), desktop("Probe", &format!("/bin/sh -c \"echo hi > {}\" %U", Mark.display()))).unwrap();
			let entry = entries_in(&[D.clone()]).into_iter().find(|E| E.id == "probe.desktop").unwrap();
			let Argv = exec_argv(&entry.exec, &entry.icon, &entry.name, "").unwrap();
			spawn(&Argv).unwrap();
			for _ in 0..100 {
				if std::fs::read_to_string(&Mark).is_ok_and(|Contents| Contents == "hi\n") {
					break;
				}
				std::thread::sleep(std::time::Duration::from_millis(20));
			}
			assert_eq!(std::fs::read_to_string(&Mark).unwrap(), "hi\n");
			let _ = std::fs::remove_dir_all(&D);

		}
	}
}

pub mod emoji {
	pub fn mapped(_characters: impl Iterator<Item = char>) -> Option<std::collections::HashSet<char>> {
		None
	}
}

pub mod clipboard {
	use std::path::PathBuf;
	use crate::fileops::Transfer;

	pub enum Content {
		Png(Vec<u8>),
		Rgba { w: u32, h: u32, rgba: Vec<u8> },
		Text(String),
	}

	static FILES: std::sync::Mutex<Option<(Vec<PathBuf>, Transfer)>> = std::sync::Mutex::new(None);
	static SEQUENCE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

	fn files() -> std::sync::MutexGuard<'static, Option<(Vec<PathBuf>, Transfer)>> {
		FILES.lock().unwrap_or_else(|P| P.into_inner())
	}

	pub fn clear(_owner: isize) -> anyhow::Result<()> {

		*files() = None;
		SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
		Ok(())

	}
	pub fn sequence() -> u32 { SEQUENCE.load(std::sync::atomic::Ordering::Relaxed) }
	pub fn set_files(_owner: isize, Paths: &[PathBuf], Kind: Transfer) -> anyhow::Result<()> {

		*files() = (!Paths.is_empty()).then(|| (Paths.to_vec(), Kind));
		SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
		Ok(())

	}
	pub fn flush_on_exit() {}
	pub fn has_files() -> bool { files().is_some() }
	pub fn can_paste() -> bool { has_files() }
	pub fn get_files(_owner: isize) -> anyhow::Result<Option<(Vec<PathBuf>, Transfer)>> { Ok(files().clone()) }
	pub fn get_content(_owner: isize) -> anyhow::Result<Option<Content>> { Ok(None) }
	pub fn set_image(_owner: isize, _w: u32, _h: u32, _rgba: &[u8], _png: &[u8]) -> anyhow::Result<()> { Ok(()) }

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn files_put_on_the_clipboard_come_back_with_how_they_go() {

			let Before = sequence();
			set_files(0, &[PathBuf::from("/a"), PathBuf::from("/b c")], Transfer::Move).unwrap();
			assert!(sequence() != Before && has_files() && can_paste());
			assert_eq!(get_files(0).unwrap(), Some((vec![PathBuf::from("/a"), PathBuf::from("/b c")], Transfer::Move)));
			set_files(0, &[], Transfer::Copy).unwrap();
			assert!(!has_files(), "nothing copied is an empty clipboard");
			set_files(0, &[PathBuf::from("/a")], Transfer::Copy).unwrap();
			clear(0).unwrap();
			assert_eq!(get_files(0).unwrap(), None);

		}
	}
}

pub mod complete {
	use std::path::PathBuf;

	pub fn complete_dirs(Input: &str, Limit: usize, IncludeHidden: bool) -> Vec<PathBuf> {

		if Limit == 0 {
			return Vec::new();
		}
		let Input = Input.trim().trim_matches('"');
		let Home = std::env::var("HOME").unwrap_or_default();
		let Input = expand_home(Input, &Home);
		let Some(Cut) = Input.rfind('/') else { return Vec::new() };
		let (Dir, Prefix) = (&Input[..=Cut], Input[Cut + 1..].to_lowercase());
		if !Dir.starts_with('/') {
			return Vec::new();
		}
		let mut Out = Vec::new();
		let Ok(Entries) = std::fs::read_dir(Dir) else { return Out };
		for entry in Entries.flatten() {
			let Name = entry.file_name();
			let Name = Name.to_string_lossy();
			if !IncludeHidden && Name.starts_with('.') && !Prefix.starts_with('.') {
				continue;
			}
			if !Name.to_lowercase().starts_with(&Prefix) {
				continue;
			}
			let path = PathBuf::from(Dir).join(entry.file_name());
			if !path.is_dir() {
				continue;
			}
			Out.push(path);
		}
		Out.sort_by(|A, B| {
			fw_core::sort::natural_cmp(&A.file_name().unwrap_or_default().to_string_lossy(), &B.file_name().unwrap_or_default().to_string_lossy())
		});
		Out.truncate(Limit);
		Out

	}

	fn expand_home(Input: &str, Home: &str) -> String {

		let Home = Home.trim_end_matches('/');
		if Home.is_empty() {
			return Input.to_string();
		}
		match Input.strip_prefix('~') {
			Some("") => Home.to_string(),
			Some(Rest) if Rest.starts_with('/') => format!("{Home}{Rest}"),
			_ => Input.to_string(),
		}

	}
	pub fn completable(P: &str) -> bool { P.starts_with('/') || P.starts_with('~') }

	#[cfg(test)]
	mod tests {
		use super::*;

		fn scratch(Name: &str) -> PathBuf {

			let D = std::env::temp_dir().join(format!("fw-complete-{Name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&D);
			std::fs::create_dir_all(&D).unwrap();
			D

		}

		#[test]
		fn typed_paths_complete_to_their_folders() {

			let Base = scratch("dirs");
			for Dir in ["Alpha", "alphabet", "Beta", ".hidden"] {
				std::fs::create_dir_all(Base.join(Dir)).unwrap();
			}
			std::fs::write(Base.join("Alpha.txt"), b"x").unwrap();

			let Names = |Input: &str, Limit: usize, Hidden: bool| -> Vec<String> {
				complete_dirs(Input, Limit, Hidden).iter().map(|P| P.file_name().unwrap().to_string_lossy().into_owned()).collect()
			};
			assert_eq!(Names(&format!("{}/Al", Base.display()), 10, false), ["Alpha", "alphabet"], "prefix in any case, files left out");
			assert_eq!(Names(&format!("{}/", Base.display()), 10, false), ["Alpha", "alphabet", "Beta"], "hidden folders only when asked");
			assert!(Names(&format!("{}/", Base.display()), 10, true).contains(&".hidden".to_string()));
			assert_eq!(Names(&format!("{}/", Base.display()), 2, true).len(), 2, "the limit is kept");
			std::os::unix::fs::symlink(Base.join("Alpha"), Base.join("link")).unwrap();
			assert!(Names(&format!("{}/li", Base.display()), 10, false).contains(&"link".to_string()), "a link to a folder completes too");
			assert!(complete_dirs("relative/Al", 5, false).is_empty());
			assert!(complete_dirs(&format!("{}/missing/", Base.display()), 5, false).is_empty());
			assert!(complete_dirs(&format!("{}/Al", Base.display()), 0, false).is_empty(), "no limit, nothing");
			std::fs::remove_dir_all(&Base).unwrap();

		}

		#[test]
		fn a_typed_dot_completes_hidden_folders() {

			let Base = scratch("hidden-prefix");
			std::fs::create_dir_all(Base.join(".config")).unwrap();
			std::fs::create_dir_all(Base.join("config")).unwrap();
			let Names = |Input: &str| -> Vec<String> {
				complete_dirs(Input, 10, false).iter().map(|P| P.file_name().unwrap().to_string_lossy().into_owned()).collect()
			};
			assert_eq!(Names(&format!("{}/.con", Base.display())), [".config"], "the dot asks for the hidden one");
			assert_eq!(Names(&format!("{}/con", Base.display())), ["config"], "without it hidden folders stay out");
			std::fs::remove_dir_all(&Base).unwrap();

		}

		#[test]
		fn a_tilde_is_the_home_folder() {

			assert_eq!(expand_home("~/Pictures", "/home/ada"), "/home/ada/Pictures");
			assert_eq!(expand_home("~", "/home/ada"), "/home/ada");
			assert_eq!(expand_home("~", "/home/ada/"), "/home/ada");
			assert_eq!(expand_home("/tmp/x", "/home/ada"), "/tmp/x");
			assert_eq!(expand_home("~other/x", "/home/ada"), "~other/x");
			assert_eq!(expand_home("~/x", ""), "~/x", "no home known: as typed");

		}
	}
}

pub mod datefmt {
	use chrono::format::{Item, StrftimeItems};
	use chrono::{DateTime, Local};
	use std::sync::OnceLock;

	struct Formats {
		date: String,
		time: String,
	}

	pub fn short_date_time(Dt: &DateTime<Local>) -> Option<String> {
		Some(match formats() {
			Some(F) => format!("{} {}", Dt.format(&F.date), Dt.format(&F.time)),
			None => Dt.format("%Y-%m-%d %H:%M").to_string(),
		})
	}
	pub fn short_date(Dt: &DateTime<Local>) -> Option<String> {
		Some(match formats() {
			Some(F) => Dt.format(&F.date).to_string(),
			None => Dt.format("%Y-%m-%d").to_string(),
		})
	}

	fn formats() -> Option<&'static Formats> {

		static FORMATS: OnceLock<Option<Formats>> = OnceLock::new();
		FORMATS.get_or_init(|| locale_formats().and_then(|(D, t)| usable(&D, &t))).as_ref()

	}

	fn locale_formats() -> Option<(String, String)> {
		unsafe {
			let Loc = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
			if Loc.is_null() {
				return None;
			}
			let item = |What| {
				let P = libc::nl_langinfo_l(What, Loc);
				(!P.is_null()).then(|| std::ffi::CStr::from_ptr(P).to_string_lossy().into_owned())
			};
			let Formats = item(libc::D_FMT).zip(item(libc::T_FMT));
			libc::freelocale(Loc);
			Formats
		}
	}

	fn usable(Date: &str, Time: &str) -> Option<Formats> {

		if Date == "%m/%d/%y" && Time == "%H:%M:%S" {
			return None;
		}
		let Writable = |F: &str| !F.trim().is_empty() && StrftimeItems::new(F).all(|I| !matches!(I, Item::Error));
		let Names = ["%a", "%A", "%b", "%B", "%h"].iter().any(|N| Date.contains(N));
		if Names || !Writable(Date) {
			return None;
		}
		let Time = without_seconds(Time);
		let Time = if Writable(&Time) { Time } else { "%H:%M".into() };
		Some(Formats { date: Date.to_string(), time: Time })

	}

	fn without_seconds(Time: &str) -> String {

		let mut t = Time.replace("%T", "%H:%M").replace("%r", "%I:%M %p").replace(" %Z", "").replace("%Z", "");
		for S in [":%S", ".%S", " %S초", "%S秒", "%S초", "%S"] {
			t = t.replace(S, "");
		}
		t.trim().to_string()

	}

	#[cfg(test)]
	mod tests {
		use super::*;

		fn written(Date: &str, Time: &str) -> Option<(String, String)> {

			let F = usable(Date, Time)?;
			let Dt = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap().and_hms_opt(13, 45, 9).unwrap();
			Some((Dt.format(&F.date).to_string(), Dt.format(&F.time).to_string()))

		}

		#[test]
		fn locale_formats_are_written_without_seconds() {

			assert_eq!(written("%d.%m.%Y", "%H:%M:%S"), Some(("05.11.2026".into(), "13:45".into())));
			assert_eq!(written("%m/%d/%Y", "%r"), Some(("11/05/2026".into(), "01:45 PM".into())));
			assert_eq!(written("%d/%m/%y", "%T"), Some(("05/11/26".into(), "13:45".into())));
			assert_eq!(written("%d-%m-%Y", "%H:%M:%S"), Some(("05-11-2026".into(), "13:45".into())));

		}

		#[test]
		fn seconds_and_zones_are_dropped_in_other_forms_too() {

			assert_eq!(without_seconds("%H時%M分%S秒"), "%H時%M分");
			assert_eq!(without_seconds("%p %I시 %M분 %S초"), "%p %I시 %M분");
			assert_eq!(without_seconds("%T %Z"), "%H:%M");
			assert_eq!(without_seconds("%I:%M:%S %p %Z"), "%I:%M %p");
			assert_eq!(without_seconds("%H.%M.%S"), "%H.%M");

		}

		#[test]
		fn the_c_locale_names_and_unknown_dates_stay_iso() {

			assert!(usable("%m/%d/%y", "%H:%M:%S").is_none());
			assert!(usable("", "%H:%M:%S").is_none());
			assert!(usable("%Ey", "%H:%M:%S").is_none());
			assert!(usable("%A %d %B %Y", "%I:%M:%S %p %Z").is_none());
			assert_eq!(written("%d.%m.%Y", "%OH:%OM:%OS"), Some(("05.11.2026".into(), "13:45".into())));

		}
	}
}

pub mod design {
	use std::path::Path;

	pub const EXTENSIONS: &[&str] = &[
		"cdr", "cdrt", "ai", "eps", "epsf", "fig", "kra", "ora", "sketch", "xd", "xmind", "pdn", "pip", "pix", "procreate",
	];
	pub fn is_design_ext(Ext: &str) -> bool {
		EXTENSIONS.iter().any(|E| E.eq_ignore_ascii_case(Ext))
	}
	pub fn sniff(_ext: &str, _head: &[u8]) -> bool { false }
	pub fn preview(_path: &Path) -> Option<image::RgbaImage> { None }
}

pub mod dialogs {
	use std::path::{Path, PathBuf};

	pub enum Pick<'a> {
		Folder,
		File { filters: &'a [(&'a str, &'a str)] },
		Save { filters: &'a [(&'a str, &'a str)], default_name: &'a str },
	}

	pub fn pick(_owner: isize, Title: &str, Kind: Pick<'_>) -> Option<PathBuf> {

		let Out = if crate::on_path("zenity") {
			let mut C = std::process::Command::new("zenity");
			C.args(["--file-selection", &format!("--title={Title}")]);
			match &Kind {
				Pick::Folder => {
					C.arg("--directory");
				}
				Pick::File { filters: Filters } => {
					C.args(zenity_filters(Filters));
				}
				Pick::Save { filters: Filters, default_name: DefaultName } => {
					C.args(["--save", "--confirm-overwrite", &format!("--filename={DefaultName}")]).args(zenity_filters(Filters));
				}
			}
			C.output().ok()?
		} else if crate::on_path("kdialog") {
			let mut C = std::process::Command::new("kdialog");
			C.args(["--title", Title]);
			match &Kind {
				Pick::Folder => C.args(["--getexistingdirectory", "."]),
				Pick::File { .. } => C.args(["--getopenfilename", "."]),
				Pick::Save { default_name: DefaultName, .. } => C.args(["--getsavefilename", DefaultName]),
			};
			C.output().ok()?
		} else {
			log::warn!("pick: neither zenity nor kdialog is installed");
			return None;
		};
		let path = String::from_utf8_lossy(&Out.stdout).trim_end_matches(['\r', '\n']).to_string();
		(Out.status.success() && !path.is_empty()).then(|| PathBuf::from(path))

	}
	fn zenity_filters(Filters: &[(&str, &str)]) -> Vec<String> {
		Filters.iter().map(|(Name, Pattern)| format!("--file-filter={Name} | {}", Pattern.replace(';', " "))).collect()
	}
	#[cfg(test)]
	#[test]
	fn filters_are_written_the_zenity_way() {
		assert_eq!(zenity_filters(&[("Pictures", "*.png;*.jpg")]), vec!["--file-filter=Pictures | *.png *.jpg".to_string()]);
	}
	const AUTOSTART_FILE: &str = "com.foldwick.linux.desktop";

	fn autostart_path() -> Option<PathBuf> {
		dirs::config_dir().map(|D| D.join("autostart").join(AUTOSTART_FILE))
	}

	fn autostart_is_on(Text: &str) -> bool {

		let Value = |Key: &str| {
			Text.lines().find_map(|L| L.split_once('=').filter(|(K, _)| K.trim() == Key).map(|(_, V)| V.trim().to_ascii_lowercase()))
		};
		Value("Hidden").as_deref() != Some("true") && Value("X-GNOME-Autostart-enabled").as_deref() != Some("false")

	}

	fn exec_arg(path: &Path) -> Option<String> {

		let S = path.to_str().filter(|S| !S.chars().any(char::is_control))?;
		let mut Quoted = String::from("\"");
		for C in S.chars() {
			if matches!(C, '"' | '`' | '$' | '\\') {
				Quoted.push('\\');
			}
			Quoted.push(C);
		}
		Quoted.push('"');
		Some(Quoted.replace('\\', "\\\\").replace('%', "%%"))

	}

	fn autostart_entry(Exe: &Path) -> anyhow::Result<String> {

		let Exec = exec_arg(Exe).ok_or_else(|| anyhow::anyhow!("the program's path cannot go in an autostart entry: {}", Exe.display()))?;
		Ok(format!(
			"[Desktop Entry]\nType=Application\nName=foldwick\nExec={Exec}\nIcon=foldwick\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
		))

	}

	pub fn starts_with_windows() -> bool {
		autostart_path().and_then(|P| std::fs::read_to_string(P).ok()).is_some_and(|t| autostart_is_on(&t))
	}
	pub fn starts_with_windows_as(_name: &str) -> bool { false }
	pub fn set_start_with_windows(Exe: &Path, On: bool) -> anyhow::Result<()> {

		let path = autostart_path().ok_or_else(|| anyhow::anyhow!("no configuration folder"))?;
		if !On {
			return match std::fs::remove_file(&path) {
				Err(E) if E.kind() != std::io::ErrorKind::NotFound => Err(anyhow::anyhow!("{}: {E}", path.display())),
				_ => Ok(()),
			};
		}
		let Text = autostart_entry(Exe)?;
		let Dir = path.parent().ok_or_else(|| anyhow::anyhow!("no autostart folder"))?;
		std::fs::create_dir_all(Dir).map_err(|E| anyhow::anyhow!("{}: {E}", Dir.display()))?;
		let Part = Dir.join(format!(".{AUTOSTART_FILE}.part"));
		std::fs::write(&Part, Text).and_then(|()| std::fs::rename(&Part, &path)).map_err(|E| {
			let _ = std::fs::remove_file(&Part);
			anyhow::anyhow!("{}: {E}", path.display())
		})

	}

	#[cfg(test)]
	mod autostart_tests {
		use super::*;

		#[test]
		fn a_path_goes_in_exec_quoted_and_escaped() {

			assert_eq!(exec_arg(Path::new("/usr/bin/foldwick")).unwrap(), "\"/usr/bin/foldwick\"");
			assert_eq!(exec_arg(Path::new("/home/u/My Apps/fold wick.AppImage")).unwrap(), "\"/home/u/My Apps/fold wick.AppImage\"");
			assert_eq!(exec_arg(Path::new("/a\"b$c\\d%e")).unwrap(), "\"/a\\\\\"b\\\\$c\\\\\\\\d%%e\"");
			assert_eq!(exec_arg(Path::new("/a\nb")), None);

		}

		#[test]
		fn the_entry_says_whether_it_starts_the_app() {

			let entry = autostart_entry(Path::new("/opt/foldwick/foldwick")).unwrap();
			assert!(entry.starts_with("[Desktop Entry]\n") && entry.contains("\nExec=\"/opt/foldwick/foldwick\"\n"));
			assert!(autostart_is_on(&entry));
			assert!(!autostart_is_on(&entry.replace("X-GNOME-Autostart-enabled=true", "X-GNOME-Autostart-enabled=false")));
			assert!(!autostart_is_on(&format!("{entry}Hidden=true\n")));
			assert!(!autostart_is_on(&format!("{entry}Hidden = true\n")));

		}
	}
	pub fn set_sign_in_task(_exe: &Path, _on: bool) -> std::io::Result<()> { Ok(()) }
	pub fn set_start_with_windows_as(_name: &str, _exe: &Path, _args: &[&str], _on: bool) -> anyhow::Result<()> { Ok(()) }
}

pub mod diskusage;

pub mod duplicates;

#[path = "../../fw-win/src/docs/mod.rs"]
pub mod docs;

pub mod drives {
	use std::path::{Path, PathBuf};
	use std::sync::atomic::{AtomicU32, Ordering};

	static HIDDEN_MASK: AtomicU32 = AtomicU32::new(0);

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum DriveKind { Fixed, Removable, Network, Optical, RamDisk, Unknown }

	#[derive(Debug, Clone)]
	pub struct Drive {
		pub root: PathBuf,
		pub letter: char,
		pub label: String,
		pub kind: DriveKind,
		pub total: u64,
		pub free: u64,
		pub fs: String,
		pub external: bool,
		pub no_media: bool,
	}

	impl Drive {
		pub fn display_name(&self) -> String {
			if self.label.is_empty() {
				self.root.display().to_string()
			} else {
				self.label.clone()
			}
		}
		pub fn used_fraction(&self) -> f32 {

			if self.total == 0 { return 0.0; }
			(self.total.saturating_sub(self.free) as f64 / self.total as f64) as f32

		}
	}

	pub fn letter_bit(Letter: char) -> Option<u32> {

		let Up = Letter.to_ascii_uppercase();
		if Up.is_ascii_uppercase() { Some(1u32 << (Up as u32 - 'A' as u32)) } else { None }

	}
	pub fn mask_of_letters<S: AsRef<str>>(Letters: &[S]) -> u32 {
		Letters.iter().filter_map(|S| S.as_ref().chars().next().and_then(letter_bit)).fold(0, |A, B| A | B)
	}
	pub fn letters_of_mask(Mask: u32) -> Vec<char> {
		(0..26).filter(|I| Mask & (1 << I) != 0).map(|I| (b'A' + I) as char).collect()
	}
	pub fn set_hidden(Mask: u32) { HIDDEN_MASK.store(Mask, Ordering::Relaxed); }
	pub fn hidden() -> u32 { HIDDEN_MASK.load(Ordering::Relaxed) }
	pub fn policy_hidden() -> u32 { 0 }
	pub fn visible_drives() -> Vec<Drive> {

		let hidden = hidden();
		list_drives().into_iter().filter(|D| letter_bit(D.letter).is_none_or(|B| hidden & B == 0)).collect()

	}
	pub fn letter_present(Letter: char) -> bool { list_drives().iter().any(|D| D.letter.eq_ignore_ascii_case(&Letter)) }

	pub fn list_drives() -> Vec<Drive> { crate::devices::drives().into_iter().map(|(D, _)| D).collect() }

	pub fn share_label(_share: &str) -> Option<String> { None }
	pub fn mapped_label(_share: &str) -> Option<String> { None }
	pub fn set_mapped_label(_share: &str, _label: &str) -> std::io::Result<()> { Ok(()) }
	pub fn share_of(_letter: char) -> Option<String> { None }
	pub fn mapped_drives() -> Vec<(char, String)> { Vec::new() }
	fn volume_of(P: &Path) -> Option<crate::devices::Volume> {
		crate::devices::scan().into_iter().filter(|V| V.mount.as_ref().is_some_and(|M| P.starts_with(M))).max_by_key(|V| V.mount.as_ref().map_or(0, |M| M.as_os_str().len()))
	}
	pub fn is_network_path(P: &Path) -> bool { crate::gvfs::is_mounted_path(P) || volume_of(P).is_some_and(|V| V.network) }
	pub fn external_bus(Letter: char) -> bool { list_drives().iter().any(|D| D.letter.eq_ignore_ascii_case(&Letter) && D.external) }
	pub fn is_removable(path: &Path) -> bool { volume_of(path).is_some_and(|V| V.removable) }
	pub fn slow_to_read(path: &Path) -> bool { crate::gvfs::is_mounted_path(path) || volume_of(path).is_some_and(|V| V.network || V.rotational) }
	pub fn drive_mask() -> u32 { crate::devices::mask() }
	pub fn seek_penalty(path: &Path) -> Option<bool> { volume_of(path).filter(|V| !V.network).map(|V| V.rotational) }

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Bus { Nvme, Sata, Usb, Sd, Raid, Spaces, Scsi, Virtual, Other(u32) }

	#[derive(Debug, Clone, Default)]
	pub struct DiskInfo {
		pub bus: Option<Bus>,
		pub model: Option<String>,
		pub seek_penalty: Option<bool>,
		pub removable: bool,
		pub host_memory_buffer_kib: Option<(u32, u32)>,
	}

	impl DiskInfo {
		pub fn dramless(&self) -> Option<bool> { None }
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
	pub enum DiskKind { Hdd, SataSsd, NvmeSsd, DramlessSsd, UsbStick, Network, Unknown }

	impl DiskKind {
		pub const CHOICES: [DiskKind; 6] = [
			DiskKind::Hdd, DiskKind::SataSsd, DiskKind::NvmeSsd, DiskKind::DramlessSsd, DiskKind::UsbStick, DiskKind::Network,
		];
	}

	pub fn disk_info(path: &Path) -> DiskInfo {

		let Some(V) = volume_of(path) else { return DiskInfo::default() };
		let Bus = if V.network { None } else if V.usb { Some(Bus::Usb) } else if V.disk.starts_with("nvme") { Some(Bus::Nvme) } else if V.disk.starts_with("mmcblk") { Some(Bus::Sd) } else if V.disk.starts_with("sd") { Some(Bus::Sata) } else { Some(Bus::Other(0)) };
		DiskInfo { bus: Bus, model: (!V.model.is_empty()).then(|| V.model.clone()), seek_penalty: (!V.network).then_some(V.rotational), removable: V.removable, host_memory_buffer_kib: None }

	}
	pub fn disk_kind(path: &Path) -> DiskKind {

		if volume_of(path).is_some_and(|V| V.network) { return DiskKind::Network; }
		kind_from(&disk_info(path))

	}
	pub fn kind_from(I: &DiskInfo) -> DiskKind {
		match (I.bus, I.seek_penalty) {
			(Some(Bus::Usb | Bus::Sd), Some(false)) if I.removable => DiskKind::UsbStick,
			(_, Some(true)) => DiskKind::Hdd,
			(Some(Bus::Nvme), _) => DiskKind::NvmeSsd,
			(Some(_), Some(false)) => DiskKind::SataSsd,
			_ => DiskKind::Unknown,
		}
	}
	pub fn space_of(Root: &Path) -> Option<(u64, u64)> {

		let mut St: libc::statvfs = unsafe { std::mem::zeroed() };
		let C = std::ffi::CString::new(Root.as_os_str().as_encoded_bytes()).ok()?;
		if unsafe { libc::statvfs(C.as_ptr(), &mut St) } != 0 {
			return None;
		}
		let Unit = if St.f_frsize > 0 { St.f_frsize as u64 } else { St.f_bsize as u64 };
		Some((St.f_bavail as u64 * Unit, St.f_blocks as u64 * Unit))

	}
	pub fn label_and_fs_of(_root: &Path) -> Option<(String, String)> {
		None
	}
}

pub mod editors {
	use std::path::{Path, PathBuf};

	#[derive(Debug, Clone)]
	pub struct Editor {
		pub name: &'static str,
		pub exe: PathBuf,
	}

	pub fn peek() -> (Vec<Editor>, bool) { (Vec::new(), true) }
	pub fn refresh() -> bool { false }
	pub fn installed() -> Vec<Editor> { Vec::new() }
	pub fn name_of(List: &[Editor], Exe: &Path) -> Option<&'static str> {
		List.iter().find(|E| E.exe == Exe).map(|E| E.name)
	}
	pub fn registered_program(_name: &str, _exe: &str) -> Option<PathBuf> { None }
}

pub mod elf {
	use std::path::Path;

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Kind { Unknown, Relocatable, Executable, Shared, Core }

	#[derive(Debug, Clone)]
	pub struct ElfInfo {
		pub bits: u8,
		pub little_endian: bool,
		pub machine: String,
		pub kind: Kind,
		pub os: Option<&'static str>,
		pub interpreter: Option<String>,
		pub soname: Option<String>,
		pub needed: Vec<String>,
	}

	pub fn is_elf(_path: &Path) -> bool { false }
	pub fn info(_path: &Path) -> Option<ElfInfo> { None }
	pub fn parse(_b: &[u8]) -> Option<ElfInfo> { None }
}

pub mod encoding {
	pub fn legacy_ansi_codepage() -> u32 { 65001 }
	pub fn decode_text(Raw: &[u8]) -> String { String::from_utf8_lossy(Raw).into_owned() }
	pub fn user_locale_is_turkish() -> bool {
		["LC_ALL", "LC_COLLATE", "LANG"]
			.iter()
			.filter_map(|K| std::env::var(K).ok())
			.find(|V| !V.is_empty())
			.is_some_and(|V| V.to_ascii_lowercase().starts_with("tr"))
	}
}

pub mod fastcopy {
	use std::path::{Path, PathBuf};
	use std::sync::Arc;
	use std::sync::atomic::AtomicBool;
	use std::time::SystemTime;
	use crate::drives::DiskKind;
	use crate::fileops::{Tracker, Transfer};

	pub static DROP_WSL_ZONE: AtomicBool = AtomicBool::new(false);
	pub const NOT_VERIFIED: &str = "Unverified files";
	pub const VERIFYING: &str = "Verifying…";

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Verify { Off, Quick, Full }

	#[derive(Debug, Clone)]
	pub struct Conflict {
		pub src: PathBuf,
		pub dst: PathBuf,
		pub src_dir: bool,
		pub dst_dir: bool,
		pub src_size: u64,
		pub dst_size: u64,
		pub src_time: Option<SystemTime>,
		pub dst_time: Option<SystemTime>,
	}

	impl Conflict {
		pub fn mismatched(&self) -> bool { self.src_dir != self.dst_dir }
	}

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub enum Resolve { Replace, Skip, KeepBoth, As(String) }

	#[derive(Debug, Clone, Default)]
	pub struct Outcome {
		pub undo: Vec<(PathBuf, PathBuf)>,
		pub failed: Vec<(PathBuf, PathBuf)>,
		pub whole: Vec<PathBuf>,
	}

	#[derive(Debug, Clone)]
	pub struct Interrupted {
		pub journal: PathBuf,
		pub kind: Transfer,
		pub verify: Verify,
		pub sources: Vec<PathBuf>,
		pub dest: PathBuf,
		pub files: usize,
		pub done: usize,
	}

	pub fn on_wsl(_p: &Path) -> bool { false }
	pub fn set_journal_dir(_dir: PathBuf) {}
	pub fn interrupted() -> Vec<Interrupted> { Vec::new() }
	pub fn discard(_journal: &Path) {}
	pub fn resume(_journal: &Path, _tracker: Arc<Tracker>) -> anyhow::Result<bool> { Ok(false) }
	pub fn set_disk_overrides(_list: Vec<(String, DiskKind)>) {}
	pub fn kind_for(_p: &Path) -> DiskKind { DiskKind::Unknown }
	pub fn threads_for_kind(_kind: DiskKind, _cores: usize) -> usize { 1 }
	pub fn copy(Sources: &[PathBuf], DestDir: &Path, Tracker: &Tracker, _threads: usize) -> Outcome {

		let Before = Tracker.results.lock().unwrap().len();
		let IsOk = crate::ops::transfer(Transfer::Copy, Sources, DestDir, Tracker).is_ok();
		let Undo = Tracker.results.lock().unwrap()[Before..].to_vec();
		let Failed = if IsOk { Vec::new() } else { Tracker.failures.lock().unwrap().iter().filter_map(|(_, P)| P.clone().map(|P| (P, DestDir.to_path_buf()))).collect() };
		Outcome { undo: Undo, failed: Failed, whole: Vec::new() }

	}
	pub fn transfer(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path, Tracker: Arc<Tracker>) -> anyhow::Result<bool> {
		crate::ops::transfer(Kind, Sources, DestDir, &Tracker)
	}
}

pub mod fastdelete {
	use std::path::PathBuf;
	use std::sync::Arc;
	use crate::fileops::Tracker;

	pub fn delete_permanent(Paths: &[PathBuf], Tracker: Arc<Tracker>, _threads: usize) -> anyhow::Result<bool> {
		crate::ops::delete_permanent(Paths, &Tracker)
	}
	pub fn delete_without_shell(Paths: &[PathBuf], Tracker: Arc<Tracker>, _threads: usize) -> anyhow::Result<bool> {
		crate::ops::delete_permanent(Paths, &Tracker)
	}
	pub fn remove_verified(_files: &[PathBuf], _dirs: &[PathBuf]) -> bool { false }
	pub fn threads_for(_paths: &[PathBuf]) -> usize { 1 }
}

pub mod fastrecycle {
	use std::path::{Path, PathBuf};
	use std::sync::Arc;
	use crate::fileops::Tracker;

	pub fn info_bytes(_size: u64, _deleted: u64, _original: &str) -> Vec<u8> { Vec::new() }
	pub fn bin_names(_item: &Path, _six: &str) -> (String, String) { (String::new(), String::new()) }
	pub fn recycle(Paths: &[PathBuf], _tracker: &Arc<Tracker>) -> Vec<PathBuf> { Paths.to_vec() }
	pub fn bin_refuses_any(_paths: &[PathBuf]) -> bool { false }
	pub fn set_cache_file(_path: PathBuf) {}
}

pub mod fileactions {
	use std::path::{Path, PathBuf};

	pub fn is_image(P: &Path) -> bool {
		P.extension().and_then(|E| E.to_str()).is_some_and(|E| {
			matches!(E.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif")
		})
	}
	pub fn is_font(P: &Path) -> bool {
		P.extension().and_then(|E| E.to_str()).is_some_and(|E| {
			matches!(E.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc" | "woff" | "woff2")
		})
	}
	pub fn is_runnable(_p: &Path) -> bool { false }
	pub fn is_msi(_p: &Path) -> bool { false }
	pub fn is_disk_image(P: &Path) -> bool {
		P.extension().and_then(|E| E.to_str()).is_some_and(|E| E.eq_ignore_ascii_case("iso"))
	}
	pub fn has_verb(_p: &Path, _verb: &str) -> bool { false }
	pub fn can_print(_p: &Path) -> bool { false }
	pub fn print(_owner: isize, _files: Vec<PathBuf>, _screen: (i32, i32)) -> anyhow::Result<()> { Ok(()) }
	pub fn has_drop_handler(_p: &Path) -> bool { false }

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub struct WallpaperCommand {
		pub program: String,
		pub args: Vec<String>,
	}

	pub fn desktop_names(Current: Option<&str>, Session: Option<&str>, DesktopSession: Option<&str>) -> Vec<String> {

		let mut Out: Vec<String> = Vec::new();
		for Text in [Current, Session, DesktopSession].into_iter().flatten() {
			for Name in Text.split([':', ';']) {
				let Name = Name.rsplit('/').next().unwrap_or(Name).trim().to_lowercase();
				if !Name.is_empty() && !Out.contains(&Name) {
					Out.push(Name);
				}
			}
		}
		Out

	}

	pub fn file_uri(path: &Path) -> String {

		let mut Out = String::from("file://");
		for &B in path.as_os_str().as_encoded_bytes() {
			if B.is_ascii_alphanumeric() || matches!(B, b'/' | b'-' | b'_' | b'.' | b'~') {
				Out.push(B as char);
			} else {
				Out.push_str(&format!("%{B:02X}"));
			}
		}
		Out

	}

	pub fn wallpaper_commands(path: &Path, Desktops: &[String], Has: &dyn Fn(&str) -> bool) -> Vec<WallpaperCommand> {

		let Plain = path.display().to_string();
		let Uri = file_uri(path);
		let named = |Names: &[&str]| Desktops.iter().any(|D| Names.contains(&D.as_str()));
		let Cmd = |Program: &str, Args: &[&str]| WallpaperCommand {
			program: Program.into(),
			args: Args.iter().map(|A| A.to_string()).collect(),
		};
		let mut Out: Vec<WallpaperCommand> = Vec::new();
		if named(&["gnome", "ubuntu", "unity", "budgie", "pantheon", "pop"]) && Has("gsettings") {
			Out.push(Cmd("gsettings", &["set", "org.gnome.desktop.background", "picture-uri", &Uri]));
			Out.push(Cmd("gsettings", &["set", "org.gnome.desktop.background", "picture-uri-dark", &Uri]));
		} else if named(&["cinnamon"]) && Has("gsettings") {
			Out.push(Cmd("gsettings", &["set", "org.cinnamon.desktop.background", "picture-uri", &Uri]));
		} else if named(&["mate"]) && Has("gsettings") {
			Out.push(Cmd("gsettings", &["set", "org.mate.background", "picture-filename", &Plain]));
		} else if named(&["kde", "plasma"]) && Has("qdbus") {
			let Script = format!(
				concat!(
					"var ds = desktops(); ",
					"for (i = 0; i < ds.length; i++) {{ ",
					"d = ds[i]; d.wallpaperPlugin = \"org.kde.image\"; ",
					"d.currentConfigGroup = Array(\"Wallpaper\", \"org.kde.image\", \"General\"); ",
					"d.writeConfig(\"Image\", \"{}\"); }}"
				),
				Uri
			);
			Out.push(Cmd("qdbus", &["org.kde.plasmashell", "/PlasmaShell", "org.kde.PlasmaShell.evaluateScript", &Script]));
		} else if named(&["xfce", "xfce5"]) && Has("xfconf-query") {
			Out.push(Cmd("xfconf-query", &["-c", "xfce4-desktop", "-p", "/backdrop/screen0/monitor0/workspace0/last-image", "-s", &Plain]));
		} else if named(&["sway"]) && Has("swaymsg") {
			Out.push(Cmd("swaymsg", &["output", "*", "bg", &Plain, "fill"]));
		} else if named(&["hyprland"]) && Has("hyprctl") {
			Out.push(Cmd("hyprctl", &["hyprpaper", "wallpaper", &format!(",{Plain}")]));
		} else if named(&["lxde", "lxqt"]) && Has("pcmanfm") {
			Out.push(Cmd("pcmanfm", &["--set-wallpaper", &Plain]));
		}
		if Out.is_empty() {
			if Has("feh") {
				Out.push(Cmd("feh", &["--bg-fill", &Plain]));
			} else if Has("hsetroot") {
				Out.push(Cmd("hsetroot", &["-fill", &Plain]));
			} else if Has("xwallpaper") {
				Out.push(Cmd("xwallpaper", &["--zoom", &Plain]));
			}
		}
		Out

	}

	pub fn set_wallpaper(path: &Path) -> anyhow::Result<()> {

		if !path.is_file() {
			anyhow::bail!("the picture {} is not a file", path.display());
		}
		let Desktops = desktop_names(
			std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
			std::env::var("XDG_SESSION_DESKTOP").ok().as_deref(),
			std::env::var("DESKTOP_SESSION").ok().as_deref(),
		);
		let Commands = wallpaper_commands(path, &Desktops, &crate::on_path);
		if Commands.is_empty() {
			anyhow::bail!(
				"no program here sets the wallpaper (desktop: {})",
				if Desktops.is_empty() { "unknown".to_string() } else { Desktops.join(", ") }
			);
		}
		let mut FirstError: Option<anyhow::Error> = None;
		let mut Worked = false;
		for C in &Commands {
			match std::process::Command::new(&C.program).args(&C.args).status() {
				Ok(S) if S.success() => Worked = true,
				Ok(S) => {
					FirstError.get_or_insert(anyhow::anyhow!("{} exited with {S}", C.program));
				}
				Err(E) => {
					FirstError.get_or_insert(anyhow::anyhow!("{}: {E}", C.program));
				}
			};
		}
		if Worked { Ok(()) } else { Err(FirstError.unwrap_or_else(|| anyhow::anyhow!("the wallpaper was not set"))) }

	}

	pub fn install_font_for_user(path: &Path) -> anyhow::Result<PathBuf> {

		let Dir = dirs::font_dir().ok_or_else(|| anyhow::anyhow!("no font folder for this user"))?;
		install_font_into(path, &Dir)

	}

	pub fn fonts_changed() {

		let Some(Dir) = dirs::font_dir() else { return };
		match std::process::Command::new("fc-cache").arg(&Dir).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status() {
			Ok(S) if !S.success() => log::warn!("fc-cache {}: {S}", Dir.display()),
			Err(E) => log::warn!("fc-cache: {E}"),
			Ok(_) => {}
		}

	}

	fn install_font_into(path: &Path, Dir: &Path) -> anyhow::Result<PathBuf> {

		let Name = path.file_name().ok_or_else(|| anyhow::anyhow!("{}: no file name", path.display()))?;
		std::fs::create_dir_all(Dir).map_err(|E| anyhow::anyhow!("{}: {E}", Dir.display()))?;
		let Dest = Dir.join(Name);
		match std::fs::OpenOptions::new().write(true).create_new(true).open(&Dest) {
			Ok(mut Out) => {
				let Copied = std::fs::File::open(path).and_then(|mut Src| std::io::copy(&mut Src, &mut Out));
				if let Err(E) = Copied {
					drop(Out);
					let _ = std::fs::remove_file(&Dest);
					return Err(anyhow::anyhow!("{}: {E}", path.display()));
				}
				Ok(Dest)
			}
			Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => Ok(Dest),
			Err(E) => Err(anyhow::anyhow!("{}: {E}", Dest.display())),
		}

	}

	#[cfg(test)]
	mod font_tests {
		use super::*;

		#[test]
		fn a_font_is_copied_once_and_an_existing_one_is_kept() {

			let Tmp = std::env::temp_dir().join(format!("fw-font-test-{}", std::process::id()));
			let SrcDir = Tmp.join("src");
			let Fonts = Tmp.join("fonts");
			std::fs::create_dir_all(&SrcDir).unwrap();
			let Font = SrcDir.join("Some Font.ttf");
			std::fs::write(&Font, b"first").unwrap();
			install_font_into(&Font, &Fonts).unwrap();
			assert_eq!(std::fs::read(Fonts.join("Some Font.ttf")).unwrap(), b"first");
			std::fs::write(&Font, b"second").unwrap();
			install_font_into(&Font, &Fonts).unwrap();
			assert_eq!(std::fs::read(Fonts.join("Some Font.ttf")).unwrap(), b"first");
			assert!(install_font_into(&SrcDir.join("missing.otf"), &Fonts).is_err());
			assert!(!Fonts.join("missing.otf").exists());
			let _ = std::fs::remove_dir_all(&Tmp);

		}
	}

	#[cfg(test)]
	mod wallpaper_tests {
		use super::*;

		fn tools(Names: &'static [&'static str]) -> impl Fn(&str) -> bool {
			move |P| Names.contains(&P)
		}

		fn argv(C: &WallpaperCommand) -> Vec<&str> {
			C.args.iter().map(String::as_str).collect()
		}

		#[test]
		fn the_session_names_its_desktops_once_each_in_order() {

			assert_eq!(desktop_names(Some("ubuntu:GNOME"), Some("ubuntu"), None), ["ubuntu", "gnome"]);
			assert_eq!(desktop_names(None, None, Some("/usr/share/xsessions/plasma")), ["plasma"]);
			assert_eq!(desktop_names(Some("KDE"), None, Some("plasma")), ["kde", "plasma"]);
			assert!(desktop_names(None, None, None).is_empty());

		}

		#[test]
		fn a_file_uri_encodes_what_a_shell_would_not_take() {

			assert_eq!(file_uri(Path::new("/home/ali/Pictures/cat.jpg")), "file:///home/ali/Pictures/cat.jpg");
			assert_eq!(file_uri(Path::new("/home/ali/My Pictures/cat 1.jpg")), "file:///home/ali/My%20Pictures/cat%201.jpg");
			assert_eq!(file_uri(Path::new("/tmp/göl.jpg")), "file:///tmp/g%C3%B6l.jpg");

		}

		#[test]
		fn gnome_takes_the_picture_for_both_modes() {

			let Cmds = wallpaper_commands(Path::new("/tmp/a.png"), &["gnome".into()], &tools(&["gsettings"]));
			assert_eq!(Cmds.len(), 2);
			assert_eq!(Cmds[0].program, "gsettings");
			assert_eq!(argv(&Cmds[0])[..3], ["set", "org.gnome.desktop.background", "picture-uri"]);
			assert_eq!(argv(&Cmds[0])[3], "file:///tmp/a.png");
			assert_eq!(argv(&Cmds[1])[2], "picture-uri-dark");

		}

		#[test]
		fn kde_gets_a_script_that_sets_every_desktops_picture() {

			let Cmds = wallpaper_commands(Path::new("/tmp/a b.png"), &["kde".into()], &tools(&["qdbus"]));
			assert_eq!(Cmds.len(), 1);
			assert_eq!(Cmds[0].program, "qdbus");
			let Script = Cmds[0].args.last().unwrap();
			assert!(Script.contains("org.kde.image") && Script.contains("file:///tmp/a%20b.png"), "{Script}");

		}

		#[test]
		fn the_desktops_own_tool_wins_and_a_missing_one_falls_back() {

			let P = Path::new("/tmp/a.png");
			let Own = wallpaper_commands(P, &["sway".into()], &tools(&["swaymsg", "feh"]));
			assert_eq!(Own.len(), 1);
			assert_eq!(Own[0].program, "swaymsg");
			assert_eq!(argv(&Own[0])[..3], ["output", "*", "bg"]);
			let Fallback = wallpaper_commands(P, &["sway".into()], &tools(&["feh"]));
			assert_eq!(Fallback[0].program, "feh");

		}

		#[test]
		fn the_generic_x11_tools_are_tried_in_order() {

			let P = Path::new("/tmp/a.png");
			assert_eq!(wallpaper_commands(P, &[], &tools(&["hsetroot", "feh"]))[0].program, "feh");
			assert_eq!(wallpaper_commands(P, &[], &tools(&["hsetroot"]))[0].program, "hsetroot");
			assert_eq!(wallpaper_commands(P, &[], &tools(&["xwallpaper"]))[0].program, "xwallpaper");
			assert!(wallpaper_commands(P, &[], &tools(&[])).is_empty());
			assert!(wallpaper_commands(P, &["unknown-desktop".into()], &tools(&[])).is_empty());

		}
	}

	pub fn is_inf(_p: &Path) -> bool { false }
}

pub mod fileinfo {
	use std::path::Path;

	pub const ARCHIVE: u32 = 0x20;
	pub const NOT_INDEXED: u32 = 0x2000;
	pub const COMPRESSED: u32 = 0x800;
	pub const ENCRYPTED: u32 = 0x4000;

	#[derive(Debug, Clone, Default)]
	pub struct Info {
		pub is_dir: bool,
		pub size: u64,
		pub size_on_disk: Option<u64>,
		pub created_ms: i64,
		pub modified_ms: i64,
		pub accessed_ms: i64,
		pub attrs: u32,
		pub opens_with: Option<String>,
		pub type_name: Option<String>,
	}

	pub fn info(path: &Path) -> std::io::Result<Info> {

		use std::os::unix::fs::MetadataExt;
		let Meta = std::fs::metadata(path).or_else(|_| std::fs::symlink_metadata(path))?;
		let IsDir = Meta.is_dir();
		Ok(Info {
			is_dir: IsDir,
			size: if IsDir { 0 } else { Meta.len() },
			size_on_disk: (!IsDir).then(|| Meta.blocks().saturating_mul(512)),
			created_ms: ms(Meta.created()),
			modified_ms: ms(Meta.modified()),
			accessed_ms: ms(Meta.accessed()),
			..Default::default()
		})

	}

	fn ms(t: std::io::Result<std::time::SystemTime>) -> i64 {
		match t {
			Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
				Ok(D) => i64::try_from(D.as_millis()).unwrap_or(0),
				Err(E) => i64::try_from(E.duration().as_millis()).map_or(0, |V| -V),
			},
			Err(_) => 0,
		}
	}
	pub fn size_on_disk(_path: &Path) -> Option<u64> { None }
	pub fn opens_with(_path: &Path) -> Option<String> { None }
	pub fn type_name(_path: &Path) -> Option<String> { None }
	pub fn zone_blocked(_path: &Path) -> bool { false }
	pub fn streams(_path: &Path) -> Vec<(String, u64)> { Vec::new() }
	pub fn mark_downloaded(_path: &Path, _from: &str) -> std::io::Result<()> { Ok(()) }
	pub fn unblock(_path: &Path) -> std::io::Result<()> { Ok(()) }
	pub fn set_flags(_path: &Path, _readonly: Option<bool>, _hidden: Option<bool>) -> std::io::Result<()> { Ok(()) }
	pub fn set_attrs(_path: &Path, _set: u32, _clear: u32) -> std::io::Result<()> { Ok(()) }
	pub fn set_attrs_tree(_dir: &Path, _set: u32, _clear: u32, _cancel: &dyn Fn() -> bool) -> std::io::Result<usize> { Ok(0) }
	pub fn set_compressed(_path: &Path, _on: bool) -> std::io::Result<()> { Ok(()) }
	pub fn set_encrypted(_path: &Path, _on: bool) -> std::io::Result<()> { Ok(()) }
	pub fn volume_caps(_path: &Path) -> (bool, bool) { (false, false) }
	pub fn share_of(_dir: &Path) -> Option<String> { None }
	pub fn keeping_access_time<T>(_path: &Path, read: impl FnOnce() -> T) -> T { read() }
	pub fn info_for_totals(path: &Path) -> std::io::Result<Info> { info(path) }
}

pub mod fileops {
	use std::path::{Path, PathBuf};
	use std::sync::{Arc, Mutex};
	use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Transfer { Copy, Move }

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Held { Delete, Move }

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum NoRoom { Retry, Anyway, Cancel }

	#[derive(Debug)]
	pub struct InUse;
	impl std::fmt::Display for InUse {
		fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			F.write_str("file is in use")
		}
	}
	impl std::error::Error for InUse {}

	#[derive(Default)]
	pub struct ByteProgress {
		done: AtomicU64,
		total: AtomicU64,
		speed: AtomicU64,
		speed_reported: AtomicBool,
	}

	impl ByteProgress {
		pub fn set(&self, Done: u64, Total: u64) {

			self.total.store(Total, Ordering::Relaxed);
			self.done.store(Done.min(Total), Ordering::Relaxed);

		}
		pub fn get(&self) -> (u64, u64) {

			let Done = self.done.load(Ordering::Relaxed);
			let Total = self.total.load(Ordering::Relaxed);
			(Done.min(Total), Total)

		}
		pub fn report_speed(&self, Speed: u64) {

			self.speed.store(Speed, Ordering::Relaxed);
			self.speed_reported.store(true, Ordering::Relaxed);

		}
		pub fn reported_speed(&self) -> Option<u64> {
			self.speed_reported.load(Ordering::Relaxed).then(|| self.speed.load(Ordering::Relaxed))
		}
	}

	pub type Names = std::collections::HashMap<PathBuf, std::ffi::OsString>;

	pub struct Tracker {
		pub bytes: Arc<ByteProgress>,
		pub on_progress: Box<dyn Fn(u32, u32, Option<String>) + Send + Sync>,
		pub cancel: Arc<AtomicBool>,
		pub results: Mutex<Vec<(PathBuf, PathBuf)>>,
		pub paused: Arc<AtomicBool>,
		pub limit: AtomicU64,
		pub verify: AtomicU8,
		pub ask: Option<Box<dyn Fn(&[crate::fastcopy::Conflict]) -> Option<Vec<crate::fastcopy::Resolve>> + Send + Sync>>,
		pub failures: Mutex<Vec<(i32, Option<PathBuf>)>>,
		pub in_use: Option<Box<dyn Fn(&[PathBuf], Held) -> bool + Send + Sync>>,
		pub no_room: Option<Box<dyn Fn(&Path, u64, u64) -> NoRoom + Send + Sync>>,
		pub retitle: Option<Box<dyn Fn(String) + Send + Sync>>,
		pub names: Mutex<Names>,
	}

	impl Tracker {
		pub fn set_verify(&self, V: crate::fastcopy::Verify) {

			let N = match V {
				crate::fastcopy::Verify::Off => 0,
				crate::fastcopy::Verify::Quick => 1,
				crate::fastcopy::Verify::Full => 2,
			};
			self.verify.store(N, Ordering::Relaxed);

		}
		pub fn verify_mode(&self) -> crate::fastcopy::Verify {
			match self.verify.load(Ordering::Relaxed) {
				1 => crate::fastcopy::Verify::Quick,
				2 => crate::fastcopy::Verify::Full,
				_ => crate::fastcopy::Verify::Off,
			}
		}
		pub fn arriving_name(&self, Src: &Path) -> Option<std::ffi::OsString> {
			self.names.lock().unwrap().get(Src).cloned().or_else(|| Src.file_name().map(Into::into))
		}

		pub fn new(OnProgress: Box<dyn Fn(u32, u32, Option<String>) + Send + Sync>, Cancel: Arc<AtomicBool>) -> Self {
			Self {
				bytes: Arc::new(ByteProgress::default()),
				on_progress: OnProgress,
				cancel: Cancel,
				results: Mutex::new(Vec::new()),
				paused: Arc::new(AtomicBool::new(false)),
				limit: AtomicU64::new(0),
				verify: AtomicU8::new(0),
				ask: None,
				failures: Mutex::new(Vec::new()),
				in_use: None,
				no_room: None,
				retitle: None,
				names: Default::default(),
			}
		}
	}

	pub fn set_dialog_owner(_hwnd: isize) {}
	pub fn shell_copy(_sources: &[PathBuf], _dest_dir: &Path, _flags: u32) -> anyhow::Result<()> {
		anyhow::bail!("not implemented on Linux yet")
	}
	fn quiet() -> Tracker { Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))) }
	pub fn transfer(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path) -> anyhow::Result<bool> {
		crate::ops::transfer(Kind, Sources, DestDir, &quiet())
	}
	pub fn transfer_tracked(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path, Tracker: Arc<Tracker>) -> anyhow::Result<bool> {
		crate::ops::transfer(Kind, Sources, DestDir, &Tracker)
	}
	pub fn delete(Paths: &[PathBuf], Permanent: bool) -> anyhow::Result<bool> {
		crate::ops::delete_tracked(Paths, Permanent, &quiet())
	}
	pub fn delete_tracked(Paths: &[PathBuf], Permanent: bool, Tracker: Arc<Tracker>) -> anyhow::Result<bool> {
		crate::ops::delete_tracked(Paths, Permanent, &Tracker)
	}
	pub fn device_named(_p: &Path) -> bool { false }
	pub fn rename(path: &Path, NewName: &str) -> anyhow::Result<bool> {

		anyhow::ensure!(
			!NewName.is_empty() && NewName != "." && NewName != ".." && !NewName.contains(['/', '\0']),
			"invalid name: {NewName:?}"
		);
		let To = path.with_file_name(NewName);
		match rename_no_replace(path, &To) {
			Ok(()) => {}
			Err(E) if matches!(E.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP)) => {
				if std::fs::symlink_metadata(&To).is_ok() {
					return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
				}
				std::fs::rename(path, &To)?;
			}
			Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists && same_file(path, &To) => {
				let Passing = unique_name(path.parent().unwrap_or(Path::new(".")), &format!(".fw-rename-{}", std::process::id()), "");
				std::fs::rename(path, &Passing)?;
				if let Err(E) = std::fs::rename(&Passing, &To) {
					let _ = std::fs::rename(&Passing, path);
					return Err(E.into());
				}
			}
			Err(E) => return Err(E.into()),
		}
		Ok(true)

	}
	fn same_file(A: &Path, B: &Path) -> bool {

		use std::os::unix::fs::MetadataExt as _;
		match (std::fs::symlink_metadata(A), std::fs::symlink_metadata(B)) {
			(Ok(X), Ok(Y)) => X.dev() == Y.dev() && X.ino() == Y.ino(),
			_ => false,
		}

	}
	pub fn rename_no_replace(From: &Path, To: &Path) -> std::io::Result<()> {

		use std::ffi::CString;
		use std::os::unix::ffi::OsStrExt;
		let Src = CString::new(From.as_os_str().as_bytes())
			.map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "source path contains NUL byte"))?;
		let Dst = CString::new(To.as_os_str().as_bytes())
			.map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "destination path contains NUL byte"))?;
		let Rc = unsafe {
			libc::syscall(
				libc::SYS_renameat2,
				libc::AT_FDCWD,
				Src.as_ptr(),
				libc::AT_FDCWD,
				Dst.as_ptr(),
				libc::RENAME_NOREPLACE,
			)
		};
		if Rc == 0 {
			Ok(())
		} else {
			Err(std::io::Error::last_os_error())
		}

	}
	pub fn unique_name(Dir: &Path, Stem: &str, Ext: &str) -> PathBuf {

		let Base = if Ext.is_empty() { Stem.to_string() } else { format!("{Stem}.{Ext}") };
		let First = Dir.join(&Base);
		let Free = |P: &Path| std::fs::symlink_metadata(P).is_err();
		if Free(&First) { return First; }
		for N in 2..=9999 {
			let Name = if Ext.is_empty() { format!("{Stem} ({N})") } else { format!("{Stem} ({N}).{Ext}") };
			let P = Dir.join(Name);
			if Free(&P) { return P; }
		}
		First

	}
	pub fn new_folder(Dir: &Path, Name: &str) -> anyhow::Result<PathBuf> {

		let P = unique_name(Dir, Name, "");
		std::fs::create_dir(&P)?;
		Ok(P)

	}
	pub fn new_folder_in_shell(_parsing: &str, _name: &str) -> anyhow::Result<bool> {
		anyhow::bail!("shell folders are not implemented on Linux yet")
	}
	pub fn new_text_file(Dir: &Path, Name: &str) -> anyhow::Result<PathBuf> {

		let (Stem, Ext) = Name.rsplit_once('.').unwrap_or((Name, ""));
		let P = unique_name(Dir, Stem, Ext);
		std::fs::File::create_new(&P)?;
		Ok(P)

	}

	#[cfg(test)]
	mod tests {
		use super::{ByteProgress, rename};

		fn folder(Tag: &str) -> std::path::PathBuf {

			let D = std::env::temp_dir().join(format!("fw-rename-{Tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&D);
			std::fs::create_dir_all(&D).unwrap();
			D

		}

		#[test]
		fn a_new_file_never_goes_through_a_link_that_leads_nowhere() {

			let D = folder("dangling");
			let Elsewhere = D.join("elsewhere");
			std::os::unix::fs::symlink(&Elsewhere, D.join("new.txt")).unwrap();
			assert_eq!(super::new_text_file(&D, "new.txt").unwrap(), D.join("new (2).txt"));
			assert!(!Elsewhere.exists());
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_file_and_a_folder_take_the_new_name_in_their_own_folder() {

			let D = folder("plain");
			std::fs::write(D.join("a.txt"), b"x").unwrap();
			std::fs::create_dir(D.join("sub")).unwrap();
			assert!(rename(&D.join("a.txt"), "b.txt").unwrap());
			assert!(rename(&D.join("sub"), "Sub 2").unwrap());
			assert!(!D.join("a.txt").exists() && std::fs::read(D.join("b.txt")).unwrap() == b"x");
			assert!(D.join("Sub 2").is_dir());
			assert!(rename(&D.join("b.txt"), "B.txt").unwrap());
			assert!(D.join("B.txt").exists());
			std::fs::remove_dir_all(&D).unwrap();

		}

		#[test]
		fn an_item_with_the_new_name_is_not_replaced() {

			let D = folder("clash");
			std::fs::write(D.join("a.txt"), b"a").unwrap();
			std::fs::write(D.join("b.txt"), b"b").unwrap();
			let E = rename(&D.join("a.txt"), "b.txt").unwrap_err();
			assert_eq!(E.downcast_ref::<std::io::Error>().map(|E| E.kind()), Some(std::io::ErrorKind::AlreadyExists));
			assert_eq!(std::fs::read(D.join("b.txt")).unwrap(), b"b");
			assert!(D.join("a.txt").exists());
			std::fs::remove_dir_all(&D).unwrap();

		}

		#[test]
		fn a_name_that_leads_into_another_folder_is_refused() {

			let D = folder("bad");
			std::fs::write(D.join("a.txt"), b"a").unwrap();
			std::fs::create_dir(D.join("sub")).unwrap();
			for Bad in ["", ".", "..", "sub/a.txt", "../a.txt", "a\0b"] {
				assert!(rename(&D.join("a.txt"), Bad).is_err(), "{Bad:?}");
			}
			assert!(D.join("a.txt").exists() && !D.join("sub/a.txt").exists());
			std::fs::remove_dir_all(&D).unwrap();

		}

		#[test]
		fn done_never_reads_past_the_total() {

			let P = ByteProgress::default();
			P.set(150, 100);
			assert_eq!(P.get(), (100, 100));
			P.set(40, 100);
			assert_eq!(P.get(), (40, 100));

		}
	}
}

pub mod foldersize {
	use std::collections::HashMap;
	use std::ffi::OsString;
	use std::io::Read;
	use std::os::unix::ffi::{OsStrExt, OsStringExt};
	use std::path::{Path, PathBuf};
	use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
	use std::sync::{Arc, Mutex, OnceLock};
	use std::time::{Duration, Instant};

	pub use crate::hash::Cancelled;
	pub const PERSIST_LIMIT: usize = 20_000;

	#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
	pub struct FolderSize {
		pub bytes: u64,
		pub files: u64,
		pub dirs: u64,
		pub allocated: Option<u64>,
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum SizeState {
		Partial(u64),
		Provisional(FolderSize),
		Done(FolderSize),
	}

	fn walk(Root: &Path, Stop: &dyn Fn() -> bool, Progress: &mut dyn FnMut(&FolderSize)) -> FolderSize {

		use std::os::unix::fs::MetadataExt as _;
		let (mut Bytes, mut Files, mut Dirs) = (0u64, 0u64, 0u64);
		let (mut Allocated, mut AnyAlloc) = (0u64, false);
		let mut Todo = vec![Root.to_path_buf()];
		while let Some(Dir) = Todo.pop() {
			if Stop() {
				break;
			}
			let Ok(Entries) = std::fs::read_dir(&Dir) else { continue };
			for entry in Entries.flatten() {
				if Stop() {
					break;
				}
				let Ok(Kind) = entry.file_type() else { continue };
				if Kind.is_symlink() {
					continue;
				}
				if Kind.is_dir() {
					Dirs += 1;
					Todo.push(entry.path());
				} else if Kind.is_file() {
					let Ok(Md) = entry.metadata() else { continue };
					Bytes = Bytes.saturating_add(Md.len());
					Files += 1;
					Allocated = Allocated.saturating_add(Md.blocks().saturating_mul(512));
					AnyAlloc = true;
				}
			}
			Progress(&FolderSize { bytes: Bytes, files: Files, dirs: Dirs, allocated: AnyAlloc.then_some(Allocated) });
		}
		FolderSize { bytes: Bytes, files: Files, dirs: Dirs, allocated: AnyAlloc.then_some(Allocated) }

	}

	#[derive(Default)]
	struct Slot {
		bytes: AtomicU64,
		files: AtomicU64,
		dirs: AtomicU64,
		allocated: AtomicU64,
		any_alloc: AtomicBool,
		done: AtomicBool,
		seed: Option<FolderSize>,
	}

	impl Slot {
		fn snapshot(&self) -> FolderSize {
			FolderSize {
				bytes: self.bytes.load(Ordering::Relaxed),
				files: self.files.load(Ordering::Relaxed),
				dirs: self.dirs.load(Ordering::Relaxed),
				allocated: self.any_alloc.load(Ordering::Relaxed).then(|| self.allocated.load(Ordering::Relaxed)),
			}
		}

		fn fill(&self, S: FolderSize) {

			self.bytes.store(S.bytes, Ordering::Relaxed);
			self.files.store(S.files, Ordering::Relaxed);
			self.dirs.store(S.dirs, Ordering::Relaxed);
			if let Some(A) = S.allocated {
				self.allocated.store(A, Ordering::Relaxed);
				self.any_alloc.store(true, Ordering::Relaxed);
			}

		}
	}

	pub struct SizeBatch {
		slots: Vec<Slot>,
		roots: Vec<PathBuf>,
		next: AtomicUsize,
		stop: AtomicBool,
	}

	impl SizeBatch {
		pub fn start(Dirs: Vec<PathBuf>) -> Arc<Self> {

			let Slots: Vec<Slot> = Dirs
				.iter()
				.map(|D| {
					if let Some(Hit) = shared_cache().get(D) {
						let S = Slot::default();
						S.fill(Hit);
						S.done.store(true, Ordering::Release);
						S
					} else {
						Slot { seed: shared_cache().provisional(D), ..Default::default() }
					}
				})
				.collect();
			let B = Arc::new(SizeBatch {
				slots: Slots,
				roots: Dirs,
				next: AtomicUsize::new(0),
				stop: AtomicBool::new(false),
			});
			let Workers = std::thread::available_parallelism().map_or(2, |N| N.get()).min(4).min(B.roots.len().max(1));
			for _ in 0..Workers {
				let B = B.clone();
				let _ = std::thread::Builder::new().name("fw-foldersize".into()).spawn(move || {
					loop {
						let I = B.next.fetch_add(1, Ordering::Relaxed);
						let Some(Root) = B.roots.get(I) else { break };
						let Slot = &B.slots[I];
						if Slot.done.load(Ordering::Acquire) {
							continue;
						}
						let Stop = || B.stop.load(Ordering::Relaxed);
						let Total = walk(Root, &Stop, &mut |S| {
							Slot.bytes.store(S.bytes, Ordering::Relaxed);
						});
						if !Stop() {
							Slot.fill(Total);
							shared_cache().insert(Root, Total);
							Slot.done.store(true, Ordering::Release);
						}
					}
				});
			}
			B

		}

		pub fn len(&self) -> usize {
			self.slots.len()
		}

		pub fn is_empty(&self) -> bool {
			self.slots.is_empty()
		}

		pub fn state(&self, I: usize) -> SizeState {

			let S = &self.slots[I];
			if S.done.load(Ordering::Acquire) {
				SizeState::Done(S.snapshot())
			} else if let Some(Seed) = S.seed {
				SizeState::Provisional(Seed)
			} else {
				SizeState::Partial(S.bytes.load(Ordering::Relaxed))
			}

		}

		pub fn totals(&self, I: usize) -> FolderSize {
			self.slots[I].snapshot()
		}

		pub fn finished(&self) -> bool {
			self.slots.iter().all(|S| S.done.load(Ordering::Acquire))
		}

		pub fn cancel(&self) {
			self.stop.store(true, Ordering::Relaxed);
		}
	}

	pub fn folder_size(Dir: &Path, Cancel: &dyn Fn() -> bool, OnProgress: &mut dyn FnMut(&FolderSize)) -> anyhow::Result<FolderSize> {

		anyhow::ensure!(Dir.is_dir(), fw_core::tr::tr("Klasör bulunamadı: {path}").replace("{path}", &Dir.display().to_string()));
		let mut Since = Instant::now();
		let Size = walk(Dir, Cancel, &mut |S| {
			if Since.elapsed() >= Duration::from_millis(100) {
				Since = Instant::now();
				OnProgress(S);
			}
		});
		anyhow::ensure!(!Cancel(), Cancelled);
		OnProgress(&Size);
		Ok(Size)

	}

	struct CacheEntry {
		size: FolderSize,
		seq: u64,
		provisional: bool,
	}

	#[derive(Default)]
	struct Inner {
		map: HashMap<PathBuf, CacheEntry>,
		seq: u64,
	}

	pub struct FolderSizeCache {
		capacity: usize,
		inner: Mutex<Inner>,
		dirty: Mutex<bool>,
		dirty_cv: std::sync::Condvar,
	}

	impl FolderSizeCache {
		pub fn new(Capacity: usize) -> Self {
			Self {
				capacity: Capacity.max(1),
				inner: Mutex::new(Inner::default()),
				dirty: Mutex::new(false),
				dirty_cv: std::sync::Condvar::new(),
			}
		}

		fn mark_dirty(&self) {
			if let Ok(mut D) = self.dirty.lock() {
				*D = true;
				self.dirty_cv.notify_one();
			}
		}

		fn trim(G: &mut Inner, Capacity: usize) {
			while G.map.len() > Capacity {
				let Some(Oldest) = G.map.iter().min_by_key(|(_, E)| E.seq).map(|(K, _)| K.clone()) else { break };
				G.map.remove(&Oldest);
			}
		}

		pub fn get(&self, Dir: &Path) -> Option<FolderSize> {

			let G = self.inner.lock().ok()?;
			G.map.get(Dir).filter(|E| !E.provisional).map(|E| E.size)

		}

		pub fn provisional(&self, Dir: &Path) -> Option<FolderSize> {

			let G = self.inner.lock().ok()?;
			G.map.get(Dir).filter(|E| E.provisional).map(|E| E.size)

		}

		pub fn insert(&self, Dir: &Path, Size: FolderSize) {

			let Ok(mut G) = self.inner.lock() else { return };
			G.seq += 1;
			let Seq = G.seq;
			G.map.insert(Dir.to_path_buf(), CacheEntry { size: Size, seq: Seq, provisional: false });
			Self::trim(&mut G, self.capacity);
			drop(G);
			self.mark_dirty();

		}

		pub fn invalidate(&self, Dir: &Path) {

			let Removed = self.inner.lock().ok().and_then(|mut G| G.map.remove(Dir)).is_some();
			if Removed {
				self.mark_dirty();
			}

		}

		pub fn invalidate_up(&self, Dir: &Path) {

			let mut Removed = false;
			if let Ok(mut G) = self.inner.lock() {
				for A in Dir.ancestors() {
					if G.map.remove(A).is_some() {
						Removed = true;
					}
				}
			}
			if Removed {
				self.mark_dirty();
			}

		}

		pub fn clear(&self) {
			if let Ok(mut G) = self.inner.lock() {
				if !G.map.is_empty() {
					G.map.clear();
					drop(G);
					self.mark_dirty();
				}
			}
		}

		pub fn get_or_compute(&self, Dir: &Path, Cancel: &dyn Fn() -> bool, OnProgress: &mut dyn FnMut(&FolderSize)) -> anyhow::Result<FolderSize> {

			if let Some(Size) = self.get(Dir) {
				return Ok(Size);
			}
			let Size = folder_size(Dir, Cancel, OnProgress)?;
			self.insert(Dir, Size);
			Ok(Size)

		}

		pub fn save_to(&self, path: &Path, Limit: usize) -> std::io::Result<()> {

			let Entries: Vec<(PathBuf, FolderSize)> = {
				let Ok(G) = self.inner.lock() else { return Ok(()) };
				let mut Entries: Vec<(&PathBuf, &CacheEntry)> = G.map.iter().collect();
				Entries.sort_by_key(|(_, E)| std::cmp::Reverse(E.seq));
				Entries.into_iter().take(Limit).map(|(P, E)| (P.clone(), E.size)).collect()
			};
			let mut Out = Vec::new();
			Out.extend_from_slice(b"FWFS1");
			Out.extend_from_slice(&(Entries.len() as u32).to_le_bytes());
			for (P, S) in Entries {
				Out.extend_from_slice(&S.bytes.to_le_bytes());
				Out.extend_from_slice(&S.files.to_le_bytes());
				Out.extend_from_slice(&S.dirs.to_le_bytes());
				Out.extend_from_slice(&S.allocated.unwrap_or(u64::MAX).to_le_bytes());
				let P = P.as_os_str().as_bytes();
				Out.extend_from_slice(&(P.len() as u32).to_le_bytes());
				Out.extend_from_slice(P);
			}
			if let Some(Parent) = path.parent() {
				let _ = std::fs::create_dir_all(Parent);
			}
			let Tmp = path.with_extension("bin.tmp");
			std::fs::write(&Tmp, Out)?;
			std::fs::rename(&Tmp, path)

		}

		pub fn load_from(&self, path: &Path) -> usize {

			let Ok(Bytes) = std::fs::File::open(path).and_then(|mut F| {
				let mut B = Vec::new();
				F.read_to_end(&mut B).map(|_| B)
			}) else {
				return 0;
			};
			if Bytes.get(..5) != Some(b"FWFS1") {
				return 0;
			}
			let mut At = 5;
			let mut Take = |N: usize| -> Option<&[u8]> {
				let Out = Bytes.get(At..At + N)?;
				At += N;
				Some(Out)
			};
			let Some(N) = Take(4).and_then(|B| B.try_into().ok()).map(u32::from_le_bytes) else { return 0 };
			let Ok(mut G) = self.inner.lock() else { return 0 };
			let mut Loaded = 0;
			for _ in 0..N {
				let Some(Num) = Take(32) else { break };
				let Word = |I: usize| u64::from_le_bytes(Num[I * 8..I * 8 + 8].try_into().unwrap());
				let Size = FolderSize {
					bytes: Word(0),
					files: Word(1),
					dirs: Word(2),
					allocated: (Word(3) != u64::MAX).then(|| Word(3)),
				};
				let Some(Len) = Take(4).and_then(|B| B.try_into().ok()).map(u32::from_le_bytes) else { break };
				let Some(P) = Take(Len as usize) else { break };
				let P = PathBuf::from(OsString::from_vec(P.to_vec()));
				G.seq += 1;
				let Seq = G.seq;
				G.map.entry(P).and_modify(|E| {
					if E.provisional {
						E.size = Size;
						E.seq = Seq;
					}
				}).or_insert(CacheEntry { size: Size, seq: Seq, provisional: true });
				Loaded += 1;
			}
			Self::trim(&mut G, self.capacity);
			Loaded

		}

		pub fn persist(&'static self, path: PathBuf) {
			let _ = std::thread::Builder::new().name("fw-dirsize-save".into()).spawn(move || {
				let N = self.load_from(&path);
				log::debug!("foldersize: {N} remembered sizes from {}", path.display());
				loop {
					{
						let Ok(mut D) = self.dirty.lock() else { return };
						while !*D {
							let Ok(Guard) = self.dirty_cv.wait(D) else { return };
							D = Guard;
						}
					}
					std::thread::sleep(Duration::from_secs(3));
					if let Ok(mut D) = self.dirty.lock() {
						*D = false;
					}
					if let Err(E) = self.save_to(&path, PERSIST_LIMIT) {
						log::debug!("foldersize: could not write {}: {E}", path.display());
					}
				}
			});
		}
	}

	pub fn shared_cache() -> &'static FolderSizeCache {

		static CACHE: OnceLock<FolderSizeCache> = OnceLock::new();
		CACHE.get_or_init(|| FolderSizeCache::new(PERSIST_LIMIT))

	}

	#[cfg(test)]
	mod tests {
		use super::*;

		fn tree(Tag: &str) -> PathBuf {

			let Root = std::env::temp_dir().join(format!("fw-linux-fsize-{Tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&Root);
			std::fs::create_dir_all(Root.join("a/b")).unwrap();
			std::fs::create_dir_all(Root.join("empty")).unwrap();
			std::fs::write(Root.join("x.bin"), vec![1u8; 1000]).unwrap();
			std::fs::write(Root.join("a/y.bin"), vec![2u8; 5000]).unwrap();
			std::fs::write(Root.join("a/b/z.bin"), vec![3u8; 70_000]).unwrap();
			Root

		}

		#[test]
		fn sums_a_tree_and_counts_its_folders() {

			let Root = tree("sum");
			let S = folder_size(&Root, &|| false, &mut |_| {}).unwrap();
			assert_eq!((S.bytes, S.files, S.dirs), (76_000, 3, 3));
			use std::os::unix::fs::MetadataExt as _;
			let Blocks: u64 = ["x.bin", "a/y.bin", "a/b/z.bin"]
				.iter()
				.map(|Rel| std::fs::metadata(Root.join(Rel)).unwrap().blocks().saturating_mul(512))
				.sum();
			assert_eq!(S.allocated, Some(Blocks), "block sizes: {S:?}");
			std::fs::remove_dir_all(&Root).unwrap();

		}

		#[test]
		fn cancel_and_missing() {

			let Root = tree("cancel");
			let E = folder_size(&Root, &|| true, &mut |_| {}).unwrap_err();
			assert!(E.downcast_ref::<Cancelled>().is_some(), "{E}");
			assert!(folder_size(Path::new("/definitely/not/here/rf"), &|| false, &mut |_| {}).is_err());
			std::fs::remove_dir_all(&Root).unwrap();

		}

		fn wait(B: &SizeBatch) {

			let t = Instant::now();
			while !B.finished() {
				assert!(t.elapsed() < Duration::from_secs(10), "batch did not finish");
				std::thread::sleep(Duration::from_millis(2));
			}

		}

		#[test]
		fn a_batch_sizes_each_folder() {

			let (R1, R2) = (tree("batch1"), tree("batch2"));
			std::fs::write(R2.join("extra.bin"), vec![0u8; 24_000]).unwrap();
			let Missing = PathBuf::from("/definitely/not/here/rf");
			let B = SizeBatch::start(vec![R1.clone(), R2.clone(), R1.join("empty"), Missing]);
			wait(&B);
			let Got = |I| match B.state(I) {
				SizeState::Done(S) => (S.bytes, S.files, S.dirs),
				S => panic!("{S:?}"),
			};
			assert_eq!(Got(0), (76_000, 3, 3));
			assert_eq!(Got(1), (100_000, 4, 3));
			assert_eq!(Got(2), (0, 0, 0));
			assert_eq!(Got(3), (0, 0, 0), "unreadable: empty, but finished");
			std::fs::remove_dir_all(&R1).unwrap();
			std::fs::remove_dir_all(&R2).unwrap();

		}

		#[test]
		fn the_cache_remembers_forgets_upwards_and_reads_back_provisional() {

			let Root = tree("cache");
			let C = FolderSizeCache::new(10);
			let S = C.get_or_compute(&Root, &|| false, &mut |_| {}).unwrap();
			assert_eq!(C.get(&Root), Some(S));
			assert_eq!(C.provisional(&Root), None);
			let Beside = Root.join("empty");
			C.insert(&Beside, FolderSize::default());
			C.invalidate_up(&Root.join("a/b"));
			assert_eq!(C.get(&Root), None);
			assert_eq!(C.get(&Root.join("a")), None);
			assert_eq!(C.get(&Beside), Some(FolderSize::default()));
			let File = Root.join("foldersizes.bin");
			C.insert(&Root, S);
			C.save_to(&File, 100).unwrap();
			let D = FolderSizeCache::new(10);
			assert!(D.load_from(&File) >= 1);
			assert_eq!(D.get(&Root), None);
			assert_eq!(D.provisional(&Root), Some(S));
			std::fs::remove_dir_all(&Root).unwrap();

		}

		#[test]
		fn a_batch_populates_and_reuses_shared_cache() {

			let Root = tree("batch_cache");
			shared_cache().invalidate(&Root);
			let B1 = SizeBatch::start(vec![Root.clone()]);
			wait(&B1);
			assert_eq!(shared_cache().get(&Root).map(|s| s.bytes), Some(76_000));
			let B2 = SizeBatch::start(vec![Root.clone()]);
			assert!(B2.finished());
			assert!(matches!(B2.state(0), SizeState::Done(s) if s.bytes == 76_000));
			shared_cache().invalidate(&Root);
			std::fs::remove_dir_all(&Root).unwrap();

		}
	}
}

pub mod git {
	use std::collections::HashMap;
	use std::io::Read;
	use std::path::{Path, PathBuf};
	use std::process::{Command, Output, Stdio};

	use anyhow::{Result, bail};

	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
	pub enum FileState { Modified, Added, Deleted, Renamed, Untracked, Ignored, Conflicted }

	impl FileState {
		fn rank(self) -> u8 {
			match self {
				FileState::Conflicted => 4,
				FileState::Modified | FileState::Added | FileState::Deleted | FileState::Renamed => 3,
				FileState::Untracked => 2,
				FileState::Ignored => 1,
			}
		}

		pub fn label(self) -> &'static str {
			match self {
				Self::Modified => "M",
				Self::Added => "A",
				Self::Deleted => "D",
				Self::Renamed => "R",
				Self::Untracked => "?",
				Self::Ignored => "!",
				Self::Conflicted => "U",
			}
		}
	}

	#[derive(Debug, Clone, Default)]
	pub struct GitStatus {
		pub root: PathBuf,
		pub branch: String,
		pub ahead: u32,
		pub behind: u32,
		pub files: HashMap<PathBuf, FileState>,
		pub dirs: HashMap<PathBuf, FileState>,
	}

	impl GitStatus {
		pub fn reindex(&mut self) {

			let mut Dirs: HashMap<PathBuf, FileState> = HashMap::new();
			for (P, &St) in &self.files {
				if St == FileState::Ignored {
					continue;
				}
				let Folded = match St {
					FileState::Conflicted => FileState::Conflicted,
					FileState::Untracked => FileState::Untracked,
					_ => FileState::Modified,
				};
				for A in P.ancestors().skip(1) {
					if A.as_os_str().is_empty() {
						break;
					}
					Dirs.entry(A.to_path_buf())
						.and_modify(|Cur| {
							if Folded.rank() > Cur.rank() || (Folded.rank() == Cur.rank() && Folded == FileState::Modified) {
								*Cur = Folded;
							}
						})
						.or_insert(Folded);
				}
			}
			self.dirs = Dirs;

		}

		pub fn is_clean(&self) -> bool { self.files.values().all(|&S| S == FileState::Ignored) }
	}

	pub fn repo_root(Dir: &Path) -> Option<PathBuf> {
		Dir.ancestors().find(|A| A.join(".git").exists()).map(Path::to_path_buf)
	}

	fn git_base(Root: &Path) -> std::io::Result<Command> {

		let Program = crate::git_program::program();
		crate::git_program::check(&Program)?;
		let mut C = Command::new(Program);
		C.args(["-c", "core.fsmonitor=false", "-c", "core.untrackedCache=false", "--no-optional-locks"])
			.args(["-c", "status.submoduleSummary=false", "-c", "submodule.recurse=false", "-c", "diff.ignoreSubmodules=all"])
			.current_dir(Root)
			.env("GIT_OPTIONAL_LOCKS", "0")
			.env("GIT_TERMINAL_PROMPT", "0")
			.env_remove("GIT_CONFIG")
			.stdin(Stdio::null());
		Ok(C)

	}

	fn output(C: &mut Command) -> std::io::Result<Output> { C.output() }

	fn spawn_err(E: std::io::Error) -> anyhow::Error { anyhow::Error::new(E).context("git could not be started") }

	fn git_read(Root: &Path) -> std::io::Result<Command> {

		let mut C = git_base(Root)?;
		C.args(["-c", "log.showSignature=false", "-c", "protocol.allow=never"]);
		for P in ["file", "ssh", "git", "http", "https", "ext", "fd"] {
			C.args(["-c", &format!("protocol.{P}.allow=never")]);
		}
		C.env("GIT_NO_LAZY_FETCH", "1").env("GIT_ALLOW_PROTOCOL", "none");
		Ok(C)

	}

	fn repo_filter_args(Root: &Path) -> Result<Vec<String>> {

		let Scoped = git_base(Root).map_err(spawn_err)?.args(["config", "--list", "-z", "--name-only", "--show-scope"]).output().map_err(spawn_err)?;
		let (Out, Scoped) = if Scoped.status.success() {
			(Scoped, true)
		} else {
			(git_base(Root).map_err(spawn_err)?.args(["config", "--list", "-z", "--name-only"]).output().map_err(spawn_err)?, false)
		};
		if !Out.status.success() {
			return Ok(Vec::new());
		}
		if Out.stdout.last() != Some(&0) {
			bail!("git config output was incomplete");
		}
		let mut Fields: Vec<&[u8]> = Out.stdout.split(|&B| B == 0).collect();
		Fields.pop();
		if Scoped && Fields.len() % 2 != 0 {
			bail!("git config output was not understood");
		}
		let Entries: Vec<(bool, &[u8])> = if Scoped {
			Fields.chunks_exact(2).map(|E| (!matches!(E[0], b"system" | b"global" | b"command"), E[1])).collect()
		} else {
			Fields.into_iter().map(|K| (true, K)).collect()
		};
		let mut Names = std::collections::BTreeSet::new();
		for (Repo, Key) in Entries {
			if !Repo {
				continue;
			}
			let Some(Rest) = Key.strip_prefix(b"filter.") else { continue };
			let Some(Dot) = Rest.iter().rposition(|&B| B == b'.') else { continue };
			let Name = &Rest[..Dot];
			if !Name.iter().all(|B| B.is_ascii_alphanumeric() || b"-_. ".contains(B)) {
				bail!("a filter in the repository settings cannot be switched off safely: {}", String::from_utf8_lossy(Name));
			}
			Names.insert(String::from_utf8_lossy(Name).into_owned());
		}
		let mut Args = Vec::new();
		for N in Names {
			for S in ["clean=", "smudge=", "process=", "required=false"] {
				Args.push("-c".to_string());
				Args.push(format!("filter.{N}.{S}"));
			}
		}
		Ok(Args)

	}

	fn git_cmd(Root: &Path) -> Result<Command> {

		let mut C = git_base(Root).map_err(spawn_err)?;
		C.args(repo_filter_args(Root)?);
		Ok(C)

	}

	fn run_git(Root: &Path, Args: &[&str]) -> Result<Output> {

		let mut C = git_cmd(Root)?;
		C.args(Args);
		output(&mut C).map_err(spawn_err)

	}

	fn text_of(Out: Output, What: &str) -> Result<String> {

		if !Out.status.success() {
			let Failure = String::from_utf8_lossy(&Out.stderr);
			let Failure = if Failure.trim().is_empty() { String::from_utf8_lossy(&Out.stdout).into_owned() } else { Failure.into_owned() };
			bail!("{What}: {}", Failure.trim());
		}
		Ok(String::from_utf8_lossy(&Out.stdout).into_owned())

	}

	fn git_text(Root: &Path, Args: &[&str], What: &str) -> Result<String> { text_of(run_git(Root, Args)?, What) }

	const STATUS: [&str; 7] =
		["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=normal", "--ignored=matching", "--ignore-submodules=dirty"];

	pub fn status(RepoRoot: &Path) -> Result<GitStatus> {

		let Overrides = repo_filter_args(RepoRoot)?;
		let mut C = git_read(RepoRoot).map_err(spawn_err)?;
		C.args(Overrides).args(STATUS);
		let Out = output(&mut C).map_err(spawn_err)?;
		if !Out.status.success() {
			bail!("git status failed: {}", String::from_utf8_lossy(&Out.stderr).trim());
		}
		Ok(parse_porcelain_v2(RepoRoot, &Out.stdout))

	}

	fn map_xy(Kind: char, X: char, Y: char) -> FileState {
		if Kind == '2' {
			FileState::Renamed
		} else if X == 'D' || Y == 'D' {
			FileState::Deleted
		} else if X == 'A' || Y == 'A' {
			FileState::Added
		} else {
			FileState::Modified
		}
	}

	pub fn parse_porcelain_v2(Root: &Path, Raw: &[u8]) -> GitStatus {

		let Text = String::from_utf8_lossy(Raw);
		let mut St = GitStatus { root: Root.to_path_buf(), ..Default::default() };
		let mut Oid = String::new();
		let mut Recs = Text.split('\0');
		while let Some(Rec) = Recs.next() {
			if Rec.is_empty() {
				continue;
			}
			if let Some(H) = Rec.strip_prefix("# ") {
				if let Some(V) = H.strip_prefix("branch.oid ") {
					Oid = V.to_string();
				} else if let Some(V) = H.strip_prefix("branch.head ") {
					St.branch = V.to_string();
				} else if let Some(V) = H.strip_prefix("branch.ab ") {
					for Tok in V.split_whitespace() {
						if let Some(N) = Tok.strip_prefix('+') {
							St.ahead = N.parse().unwrap_or(0);
						} else if let Some(N) = Tok.strip_prefix('-') {
							St.behind = N.parse().unwrap_or(0);
						}
					}
				}
				continue;
			}
			let mut Chars = Rec.chars();
			let Kind = Chars.next().unwrap_or(' ');
			let (State, path) = match Kind {
				'1' => {
					let F: Vec<&str> = Rec.splitn(9, ' ').collect();
					if F.len() < 9 {
						continue;
					}
					let mut Xy = F[1].chars();
					(map_xy('1', Xy.next().unwrap_or('.'), Xy.next().unwrap_or('.')), F[8])
				}
				'2' => {
					let F: Vec<&str> = Rec.splitn(10, ' ').collect();
					let _orig = Recs.next();
					if F.len() < 10 {
						continue;
					}
					(FileState::Renamed, F[9])
				}
				'u' => {
					let F: Vec<&str> = Rec.splitn(11, ' ').collect();
					if F.len() < 11 {
						continue;
					}
					(FileState::Conflicted, F[10])
				}
				'?' => match Rec.get(2..) {
					Some(P) => (FileState::Untracked, P),
					None => continue,
				},
				'!' => match Rec.get(2..) {
					Some(P) => (FileState::Ignored, P),
					None => continue,
				},
				_ => continue,
			};
			let P = path.trim_end_matches('/');
			if !P.is_empty() {
				St.files.insert(PathBuf::from(P), State);
			}
		}
		if St.branch == "(detached)" {
			let Short: String = Oid.chars().take(7).collect();
			St.branch = if Short.is_empty() { "HEAD".into() } else { format!("HEAD ({Short})") };
		}
		St.reindex();
		St

	}

	fn rel_to(Root: &Path, path: &Path) -> Option<PathBuf> { path.strip_prefix(Root).ok().map(Path::to_path_buf) }

	pub fn state_for_child(Status: &GitStatus, Dir: &Path, Name: &str) -> Option<FileState> {

		let Child = rel_to(&Status.root, Dir)?.join(Name);
		if let Some(&S) = Status.files.get(&Child) {
			return Some(S);
		}
		for A in Child.ancestors().skip(1) {
			if A.as_os_str().is_empty() {
				break;
			}
			if let Some(&S @ (FileState::Untracked | FileState::Ignored)) = Status.files.get(A) {
				return Some(S);
			}
		}
		Status.dirs.get(&Child).copied()

	}

	pub fn states_in(Status: &GitStatus, Dir: &Path) -> Vec<FileState> {

		let Some(Rel) = rel_to(&Status.root, Dir) else { return Vec::new() };
		let mut Out: Vec<FileState> = Vec::new();
		let mut Add = |S: FileState| {
			if !Out.contains(&S) {
				Out.push(S);
			}
		};
		for A in Rel.ancestors().take_while(|A| !A.as_os_str().is_empty()) {
			if let Some(&S @ (FileState::Untracked | FileState::Ignored)) = Status.files.get(A) {
				Add(S);
			}
		}
		for (P, S) in Status.files.iter().chain(Status.dirs.iter()) {
			if P.parent() == Some(Rel.as_path()) {
				Add(*S);
			}
		}
		Out

	}

	#[derive(Debug, Clone)]
	pub struct Branch {
		pub name: String,
		pub is_remote: bool,
		pub is_head: bool,
		pub upstream: Option<String>,
		pub ahead: u32,
		pub behind: u32,
	}

	pub fn branches(Root: &Path) -> Result<Vec<Branch>> {

		let Text = git_text(
			Root,
			&[
				"for-each-ref",
				"--format=%(HEAD)%00%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)",
				"refs/heads",
				"refs/remotes",
			],
			"branches could not be listed",
		)?;
		let mut local = Vec::new();
		let mut Remote = Vec::new();
		for Line in Text.lines() {
			let F: Vec<&str> = Line.split('\0').collect();
			if F.len() < 4 {
				continue;
			}
			let (IsHead, Refname, Upstream, Track) = (F[0].trim() == "*", F[1], F[2], F[3]);
			if let Some(N) = Refname.strip_prefix("refs/heads/") {
				let (mut Ahead, mut Behind) = (0, 0);
				for Part in Track.split(',') {
					let Part = Part.trim();
					if let Some(V) = Part.strip_prefix("ahead ") {
						Ahead = V.trim().parse().unwrap_or(0);
					} else if let Some(V) = Part.strip_prefix("behind ") {
						Behind = V.trim().parse().unwrap_or(0);
					}
				}
				local.push(Branch {
					name: N.to_string(),
					is_remote: false,
					is_head: IsHead,
					upstream: (!Upstream.is_empty()).then(|| Upstream.to_string()),
					ahead: Ahead,
					behind: Behind,
				});
			} else if let Some(N) = Refname.strip_prefix("refs/remotes/") {
				if N.ends_with("/HEAD") || !N.contains('/') {
					continue;
				}
				Remote.push(Branch { name: N.to_string(), is_remote: true, is_head: false, upstream: None, ahead: 0, behind: 0 });
			}
		}
		local.sort_by(|A, B| B.is_head.cmp(&A.is_head).then_with(|| A.name.cmp(&B.name)));
		Remote.sort_by(|A, B| A.name.cmp(&B.name));
		local.extend(Remote);
		Ok(local)

	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum CheckoutMode { Normal, Stash, Discard }

	enum Target {
		Local(String),
		Track(String),
	}

	fn ref_exists(Root: &Path, FullRef: &str) -> bool {
		run_git(Root, &["show-ref", "--verify", "--quiet", FullRef]).map(|O| O.status.success()).unwrap_or(false)
	}

	fn resolve_target(Root: &Path, Branch: &str) -> Result<Target> {

		if Branch.starts_with('-') || Branch.is_empty() {
			bail!("invalid branch name: {Branch}");
		}
		if ref_exists(Root, &format!("refs/heads/{Branch}")) {
			return Ok(Target::Local(Branch.to_string()));
		}
		if ref_exists(Root, &format!("refs/remotes/{Branch}")) {
			let local = Branch.split_once('/').map(|(_, N)| N).unwrap_or(Branch);
			if ref_exists(Root, &format!("refs/heads/{local}")) {
				return Ok(Target::Local(local.to_string()));
			}
			return Ok(Target::Track(Branch.to_string()));
		}
		bail!("branch not found: {Branch}")

	}

	fn switch_to(Root: &Path, Target: &Target, Force: bool) -> Result<()> {

		let mut Args: Vec<&str> = vec!["switch"];
		if Force {
			Args.push("--force");
		}
		match Target {
			Target::Local(N) => Args.push(N),
			Target::Track(R) => {
				Args.push("--track");
				Args.push(R);
			}
		}
		let Out = run_git(Root, &Args)?;
		if Out.status.success() {
			return Ok(());
		}
		let Failure = String::from_utf8_lossy(&Out.stderr);
		let Failure = Failure.trim();
		if Failure.contains("overwritten") || Failure.contains("would be lost") {
			bail!("could not switch branch: local changes conflict. Stash or discard them.\n{Failure}");
		}
		bail!("could not switch branch: {Failure}")

	}

	pub fn checkout(Root: &Path, Branch: &str, Mode: CheckoutMode) -> Result<()> {

		let Target = resolve_target(Root, Branch)?;
		match Mode {
			CheckoutMode::Normal => switch_to(Root, &Target, false),
			CheckoutMode::Discard => switch_to(Root, &Target, true),
			CheckoutMode::Stash => {
				let Dirty = !git_text(Root, &["status", "--porcelain"], "git status failed")?.trim().is_empty();
				if Dirty {
					git_text(Root, &["stash", "push", "--include-untracked", "-m", "foldwick checkout"], "changes could not be stashed")?;
				}
				if let Err(E) = switch_to(Root, &Target, false) {
					if Dirty {
						let _ = run_git(Root, &["stash", "pop"]);
					}
					return Err(E);
				}
				if Dirty {
					git_text(Root, &["stash", "pop"], "the branch switched but the stashed changes could not be put back (they are in the stash list)")?;
				}
				Ok(())
			}
		}

	}

	pub fn is_valid_branch_name(Name: &str) -> bool {

		if Name.is_empty() || Name == "@" || Name.starts_with('-') || Name.starts_with('/') {
			return false;
		}
		if Name.ends_with('/') || Name.ends_with(".lock") || Name.ends_with('.') {
			return false;
		}
		if Name.contains("..") || Name.contains("@{") || Name.contains("//") {
			return false;
		}
		if Name.chars().any(|C| C.is_whitespace() || C.is_control() || "~^:?*[\\".contains(C)) {
			return false;
		}
		Name.split('/').all(|C| !C.starts_with('.') && !C.ends_with(".lock"))

	}

	pub fn create_branch(Root: &Path, Name: &str, From: Option<&str>, Checkout: bool) -> Result<()> {

		if !is_valid_branch_name(Name) {
			bail!("invalid branch name: {Name}");
		}
		if let Some(F) = From
			&& (F.is_empty() || F.starts_with('-'))
		{
			bail!("invalid starting point: {F}");
		}
		let mut Args: Vec<&str> = if Checkout { vec!["switch", "-c", Name] } else { vec!["branch", Name] };
		if let Some(F) = From {
			Args.push(F);
		}
		git_text(Root, &Args, "the branch could not be created").map(|_| ())

	}

	pub fn delete_branch(Root: &Path, Name: &str, Force: bool) -> Result<()> {

		if Name.is_empty() || Name.starts_with('-') {
			bail!("invalid branch name: {Name}");
		}
		let Flag = if Force { "-D" } else { "-d" };
		git_text(Root, &["branch", Flag, Name], "the branch could not be deleted").map(|_| ())

	}

	fn flush_line(Cur: &mut Vec<u8>, Kept: &mut Vec<String>, Cb: &mut dyn FnMut(&str)) {

		if Cur.is_empty() {
			return;
		}
		let Line = String::from_utf8_lossy(Cur).trim().to_string();
		Cur.clear();
		if Line.is_empty() {
			return;
		}
		Cb(&Line);
		if !is_progress_line(&Line) {
			Kept.push(Line);
		}

	}

	fn is_progress_line(Line: &str) -> bool {

		let L = Line.strip_prefix("remote: ").unwrap_or(Line);
		L.contains('%')
			&& ["Receiving objects", "Resolving deltas", "Counting objects", "Compressing objects", "Writing objects", "Enumerating objects", "Updating files"]
				.iter()
				.any(|P| L.starts_with(P))

	}

	fn run_streaming(mut Cmd: Command, What: &str, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

		Cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
		let mut Child = Cmd.spawn().map_err(spawn_err)?;
		let mut Stdout = Child.stdout.take().expect("stdout piped");
		let OutThread = std::thread::spawn(move || {
			let mut V = Vec::new();
			let _ = Stdout.read_to_end(&mut V);
			V
		});
		let mut Stderr = Child.stderr.take().expect("stderr piped");
		let mut Kept: Vec<String> = Vec::new();
		let mut Cur: Vec<u8> = Vec::new();
		let mut Buf = [0u8; 4096];
		loop {
			match Stderr.read(&mut Buf) {
				Ok(0) => break,
				Ok(N) => {
					for &B in &Buf[..N] {
						if B == b'\r' || B == b'\n' {
							flush_line(&mut Cur, &mut Kept, OnProgress);
						} else {
							Cur.push(B);
						}
					}
				}
				Err(E) if E.kind() == std::io::ErrorKind::Interrupted => {}
				Err(_) => break,
			}
		}
		flush_line(&mut Cur, &mut Kept, OnProgress);
		let Status = Child.wait().map_err(spawn_err)?;
		let OutBytes = OutThread.join().unwrap_or_default();
		if Status.success() {
			return Ok(());
		}
		let Tail = |Lines: Vec<String>| -> String {
			let Skip = Lines.len().saturating_sub(6);
			Lines[Skip..].join("\n")
		};
		let mut Msg = Tail(Kept);
		if Msg.is_empty() {
			let StdoutLines: Vec<String> =
				String::from_utf8_lossy(&OutBytes).lines().map(str::trim).filter(|L| !L.is_empty()).map(String::from).collect();
			Msg = Tail(StdoutLines);
		}
		if Msg.is_empty() {
			Msg = format!("exit code {}", Status.code().unwrap_or(-1));
		}
		bail!("{What} failed: {Msg}")

	}

	fn remotes(Root: &Path) -> Result<Vec<String>> {

		let t = git_text(Root, &["remote"], "the remotes could not be read")?;
		Ok(t.lines().map(str::trim).filter(|L| !L.is_empty()).map(String::from).collect())

	}

	fn require_remote(Root: &Path) -> Result<Vec<String>> {

		let R = remotes(Root)?;
		if R.is_empty() {
			bail!("no remote is set");
		}
		Ok(R)

	}

	fn current_branch(Root: &Path) -> Option<String> {

		let Out = run_git(Root, &["symbolic-ref", "--short", "-q", "HEAD"]).ok()?;
		let S = String::from_utf8_lossy(&Out.stdout).trim().to_string();
		(Out.status.success() && !S.is_empty()).then_some(S)

	}

	fn upstream_of(Root: &Path, Branch: &str) -> Option<String> {

		let Out = run_git(Root, &["for-each-ref", "--format=%(upstream:short)", &format!("refs/heads/{Branch}")]).ok()?;
		let S = String::from_utf8_lossy(&Out.stdout).trim().to_string();
		(!S.is_empty()).then_some(S)

	}

	pub fn fetch(Root: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

		require_remote(Root)?;
		let mut C = git_cmd(Root)?;
		C.args(["fetch", "--all", "--prune", "--progress"]);
		run_streaming(C, "git fetch", OnProgress)

	}

	pub fn pull(Root: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

		require_remote(Root)?;
		let Some(Branch) = current_branch(Root) else { bail!("cannot pull on a detached HEAD") };
		if upstream_of(Root, &Branch).is_none() {
			bail!("branch '{Branch}' has no upstream");
		}
		let mut C = git_cmd(Root)?;
		let HasRebaseCfg = run_git(Root, &["config", "--get", "pull.rebase"]).map(|O| O.status.success()).unwrap_or(false);
		if !HasRebaseCfg {
			C.args(["-c", "pull.rebase=false"]);
		}
		C.args(["pull", "--no-edit", "--progress"]);
		run_streaming(C, "git pull", OnProgress)

	}

	pub fn push(Root: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

		let Remotes = require_remote(Root)?;
		let Some(Branch) = current_branch(Root) else { bail!("cannot push on a detached HEAD") };
		let mut C = git_cmd(Root)?;
		C.args(["push", "--progress"]);
		if upstream_of(Root, &Branch).is_none() {
			let Remote = Remotes.iter().find(|R| *R == "origin").unwrap_or(&Remotes[0]);
			C.args(["-u", "--", Remote, &Branch]);
		}
		run_streaming(C, "git push", OnProgress)

	}

	pub fn sync(Root: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

		require_remote(Root)?;
		if let Some(B) = current_branch(Root)
			&& upstream_of(Root, &B).is_some()
		{
			pull(Root, OnProgress)?;
		}
		push(Root, OnProgress)

	}

	pub fn remote_url(Root: &Path) -> Option<String> {

		let R = remotes(Root).ok()?;
		let Name = R.iter().find(|N| *N == "origin").or_else(|| R.first())?;
		let Out = run_git(Root, &["remote", "get-url", "--", Name]).ok()?;
		let S = String::from_utf8_lossy(&Out.stdout).trim().to_string();
		(Out.status.success() && !S.is_empty()).then_some(S)

	}

	pub fn connect_remote(Root: &Path, Url: &str) -> Result<()> {

		let Url = Url.trim();
		if Url.is_empty() {
			bail!("the repository address is empty");
		}
		if Url.starts_with('-') {
			bail!("the repository address is invalid");
		}
		let Verb = if remotes(Root)?.iter().any(|R| R == "origin") { "set-url" } else { "add" };
		git_text(Root, &["remote", Verb, "--", "origin", Url], "the remote could not be connected").map(|_| ())

	}

	pub fn has_changes(Root: &Path) -> bool {

		let Ok(mut C) = git_cmd(Root) else { return false };
		C.args(["status", "--porcelain"]);
		output(&mut C).is_ok_and(|O| O.status.success() && !String::from_utf8_lossy(&O.stdout).trim().is_empty())

	}

	pub fn commit_all(Root: &Path, Message: &str) -> Result<()> {

		let Message = Message.trim();
		if Message.is_empty() {
			bail!("the commit message is empty");
		}
		if !has_changes(Root) {
			bail!("there is nothing to commit");
		}
		let mut C = git_cmd(Root)?;
		C.args(["add", "-A"]);
		text_of(output(&mut C).map_err(spawn_err)?, "the changes could not be staged")?;
		let mut C = git_cmd(Root)?;
		C.args(["commit", "-q", "-m", Message]);
		text_of(output(&mut C).map_err(spawn_err)?, "the commit failed").map(|_| ())

	}

	pub fn init(Dir: &Path) -> Result<()> {

		std::fs::create_dir_all(Dir).map_err(|E| anyhow::Error::new(E).context("the folder could not be created"))?;
		text_of(git_base(Dir).map_err(spawn_err)?.args(["init", "-q"]).output().map_err(spawn_err)?, "the repository could not be started").map(|_| ())

	}

	pub fn clone(Url: &str, DestParent: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<PathBuf> {

		let Url = Url.trim();
		if Url.is_empty() {
			bail!("the repository address is empty");
		}
		let Last = Url.trim_end_matches(['/', '\\']).rsplit(['/', '\\', ':']).next().unwrap_or("");
		let Name = Last.strip_suffix(".git").unwrap_or(Last);
		let Name = if matches!(Name, "" | "." | "..") { "repo" } else { Name };
		std::fs::create_dir_all(DestParent).map_err(|E| anyhow::Error::new(E).context("the destination folder could not be created"))?;
		let mut C = git_base(DestParent).map_err(spawn_err)?;
		C.args(["clone", "--progress", "--", Url, Name]);
		run_streaming(C, "git clone", OnProgress)?;
		Ok(DestParent.join(Name))

	}

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub struct Commit {
		pub sha: String,
		pub message: String,
		pub author: String,
		pub time_ms: i64,
	}

	pub fn last_commit(Root: &Path, path: Option<&Path>) -> Option<Commit> {

		let mut C = git_read(Root).ok()?;
		C.args(["log", "-1", "--format=%h%x00%s%x00%an%x00%ct"]);
		if let Some(P) = path {
			C.arg("--").arg(P);
		}
		let Out = output(&mut C).ok()?;
		if !Out.status.success() {
			return None;
		}
		let Text = String::from_utf8_lossy(&Out.stdout);
		let F: Vec<&str> = Text.trim_end_matches(['\r', '\n']).split('\0').collect();
		if F.len() < 4 || F[0].is_empty() {
			return None;
		}
		Some(Commit { sha: F[0].into(), message: F[1].into(), author: F[2].into(), time_ms: F[3].trim().parse::<i64>().ok()?.saturating_mul(1000) })

	}

	fn rel_inside(Root: &Path, Dir: &Path) -> Option<String> {

		let Root = Root.canonicalize().unwrap_or_else(|_| Root.to_path_buf());
		let Dir = Dir.canonicalize().unwrap_or_else(|_| Dir.to_path_buf());
		let Rel = Dir.strip_prefix(&Root).ok()?;
		let mut S = String::new();
		for C in Rel.components() {
			if !S.is_empty() {
				S.push('/');
			}
			S.push_str(&C.as_os_str().to_string_lossy());
		}
		Some(S)

	}

	pub fn last_commits_of_children(Root: &Path, Dir: &Path, Names: &[String], MaxCommits: usize) -> HashMap<String, Commit> {

		use std::io::BufRead;
		let mut Out = HashMap::new();
		let Some(Rel) = rel_inside(Root, Dir) else { return Out };
		let Prefix = if Rel.is_empty() { String::new() } else { format!("{Rel}/") };
		let Wanted: HashMap<String, &String> = Names.iter().map(|N| (N.clone(), N)).collect();
		if Wanted.is_empty() {
			return Out;
		}
		let Ok(mut C) = git_read(Root) else { return Out };
		C.args(["-c", "core.quotepath=false", "log", "--no-renames", "--name-only", "--format=%x01%h%x1f%s%x1f%an%x1f%ct", "--"])
			.arg(if Rel.is_empty() { ".".to_string() } else { Rel.clone() })
			.stdout(Stdio::piped())
			.stderr(Stdio::null());
		let Ok(mut Child) = C.spawn() else { return Out };
		let Some(Stdout) = Child.stdout.take() else { return Out };
		let mut Current: Option<Commit> = None;
		let mut Commits = 0usize;
		for Line in std::io::BufReader::new(Stdout).split(b'\n') {
			let Ok(Line) = Line else { break };
			let Line = String::from_utf8_lossy(&Line);
			let Line = Line.trim_end_matches('\r');
			if let Some(H) = Line.strip_prefix('\u{1}') {
				Commits += 1;
				if Commits > MaxCommits {
					break;
				}
				let F: Vec<&str> = H.split('\u{1f}').collect();
				Current = (F.len() >= 4).then(|| Commit {
					sha: F[0].into(),
					message: F[1].into(),
					author: F[2].into(),
					time_ms: F[3].trim().parse::<i64>().unwrap_or(0).saturating_mul(1000),
				});
				continue;
			}
			let (Some(Cm), Some(Rest)) = (&Current, Line.strip_prefix(Prefix.as_str())) else { continue };
			let First = Rest.split('/').next().unwrap_or("");
			if First.is_empty() {
				continue;
			}
			if let Some(Name) = Wanted.get(First) {
				Out.entry((*Name).clone()).or_insert_with(|| Cm.clone());
				if Out.len() == Wanted.len() {
					break;
				}
			}
		}
		let _ = Child.kill();
		let _ = Child.wait();
		Out

	}

	#[cfg(test)]
	mod tests {
		use super::*;
		use std::process::Command;

		fn tmp(Tag: &str) -> PathBuf {

			let P = std::env::temp_dir().join(format!("fw-linux-git-{}-{Tag}", std::process::id()));
			let _ = std::fs::remove_dir_all(&P);
			std::fs::create_dir_all(&P).unwrap();
			P

		}

		fn sh(Dir: &Path, Args: &[&str]) -> String {

			let Out = Command::new("git")
				.current_dir(Dir)
				.args(Args)
				.env("GIT_TERMINAL_PROMPT", "0")
				.env("GIT_AUTHOR_NAME", "Test")
				.env("GIT_AUTHOR_EMAIL", "test@example.com")
				.env("GIT_COMMITTER_NAME", "Test")
				.env("GIT_COMMITTER_EMAIL", "test@example.com")
				.output()
				.unwrap();
			assert!(Out.status.success(), "git {Args:?}: {}", String::from_utf8_lossy(&Out.stderr));
			String::from_utf8_lossy(&Out.stdout).into_owned()

		}

		fn repo(Tag: &str) -> PathBuf {

			let D = tmp(Tag);
			sh(&D, &["init", "-q"]);
			sh(&D, &["config", "user.email", "test@example.com"]);
			sh(&D, &["config", "user.name", "Test"]);
			D

		}

		#[test]
		fn a_branch_name_is_checked() {

			for IsOk in ["main", "feature/x", "a-b_c", "v1.0"] {
				assert!(is_valid_branch_name(IsOk), "{IsOk}");
			}
			for Bad in ["", "-x", "a b", "a..b", "a.lock", "a/", "/a", "a@{b", "a~b", "a^b", "a:b", "a?b", "a*b", "a[b", "a\\b", "a//b", ".a", "a/.b", "@"] {
				assert!(!is_valid_branch_name(Bad), "{Bad}");
			}

		}

		#[test]
		fn porcelain_v2_becomes_files_and_folders() {

			let Raw = b"# branch.oid abc123\0# branch.head main\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 abc abc src/a.txt\0\
1 A. N... 100644 000000 100644 abc abc new.txt\0\
2 R. N... 100644 100644 100644 abc abc R100 renamed.txt\0old.txt\0\
? untracked/\0\
! ignored.log\0\
u UU N... 100644 100644 100644 100644 a b c conflict.txt\0";
			let St = parse_porcelain_v2(Path::new("/repo"), Raw);
			assert_eq!(St.branch, "main");
			assert_eq!((St.ahead, St.behind), (2, 1));
			assert_eq!(St.files.get(Path::new("src/a.txt")), Some(&FileState::Modified));
			assert_eq!(St.files.get(Path::new("new.txt")), Some(&FileState::Added));
			assert_eq!(St.files.get(Path::new("renamed.txt")), Some(&FileState::Renamed));
			assert_eq!(St.files.get(Path::new("untracked")), Some(&FileState::Untracked));
			assert_eq!(St.files.get(Path::new("ignored.log")), Some(&FileState::Ignored));
			assert_eq!(St.files.get(Path::new("conflict.txt")), Some(&FileState::Conflicted));
			assert_eq!(St.dirs.get(Path::new("src")), Some(&FileState::Modified));
			assert!(!St.is_clean());

		}

		#[test]
		fn a_new_repository_is_committed_and_read() {

			let D = tmp("commit");
			init(&D).unwrap();
			sh(&D, &["config", "user.email", "test@example.com"]);
			sh(&D, &["config", "user.name", "Test"]);
			assert_eq!(repo_root(&D), Some(D.clone()));
			std::fs::write(D.join("a.txt"), b"a").unwrap();
			assert!(has_changes(&D));
			commit_all(&D, "first commit").unwrap();
			assert!(!has_changes(&D));
			let St = status(&D).unwrap();
			assert!(St.is_clean(), "{St:?}");
			assert_eq!(last_commit(&D, None).map(|c| c.message), Some("first commit".into()));
			std::fs::remove_dir_all(&D).unwrap();

		}

		#[test]
		fn branches_are_listed_created_switched_and_deleted() {

			let D = repo("branches");
			std::fs::write(D.join("a"), b"a").unwrap();
			commit_all(&D, "first").unwrap();
			let Head = branches(&D).unwrap().into_iter().find(|B| B.is_head).expect("a head branch").name;
			create_branch(&D, "feature/x", None, false).unwrap();
			let List = branches(&D).unwrap();
			assert!(List.iter().any(|B| B.name == "feature/x" && !B.is_head), "{List:?}");
			checkout(&D, "feature/x", CheckoutMode::Normal).unwrap();
			assert!(branches(&D).unwrap().iter().any(|B| B.name == "feature/x" && B.is_head));
			checkout(&D, &Head, CheckoutMode::Normal).unwrap();
			delete_branch(&D, "feature/x", false).unwrap();
			assert!(!branches(&D).unwrap().iter().any(|B| B.name == "feature/x"));
			std::fs::remove_dir_all(&D).unwrap();

		}

		#[test]
		fn a_remote_is_connected_and_a_repository_cloned() {

			let D = repo("remote");
			std::fs::write(D.join("a"), b"a").unwrap();
			commit_all(&D, "first").unwrap();
			let Head = branches(&D).unwrap().into_iter().find(|B| B.is_head).expect("a head branch").name;
			let Bare = tmp("origin.git");
			sh(&Bare, &["init", "--bare", "-q"]);
			let Url = Bare.to_string_lossy().into_owned();
			connect_remote(&D, &Url).unwrap();
			assert_eq!(remote_url(&D), Some(Url.clone()));
			push(&D, &mut |_| {}).unwrap();
			sh(&Bare, &["symbolic-ref", "HEAD", &format!("refs/heads/{Head}")]);
			let Parent = tmp("clone-parent");
			let C = clone(&Url, &Parent, &mut |_| {}).unwrap();
			assert_eq!(repo_root(&C), Some(C.clone()));
			assert!(C.join("a").exists(), "the cloned file is there");
			std::fs::remove_dir_all(&D).unwrap();
			std::fs::remove_dir_all(&Bare).unwrap();
			std::fs::remove_dir_all(&Parent).unwrap();

		}
	}
}

pub mod git_program {
	use std::collections::HashMap;
	use std::io::Read;
	use std::process::{Command, Stdio};
	use std::sync::{Mutex, MutexGuard};
	use std::time::{Duration, Instant};

	const FRESH: Duration = Duration::from_secs(15);
	const LONGEST: Duration = Duration::from_secs(10);

	static CHOSEN: Mutex<String> = Mutex::new(String::new());

	pub fn set(Program: &str) {
		*CHOSEN.lock().unwrap_or_else(|E| E.into_inner()) = Program.trim().trim_matches('"').to_string();
	}

	pub(crate) fn program() -> String {
		usable(&CHOSEN.lock().unwrap_or_else(|E| E.into_inner())).to_string()
	}

	fn usable(Chosen: &str) -> &str {
		if Chosen.is_empty() || (Chosen.contains('/') && !Chosen.starts_with('/')) { "git" } else { Chosen }
	}

	pub(crate) fn check(Program: &str) -> std::io::Result<()> {

		if Program == "git" || known(Program).version.is_some() {
			return Ok(());
		}
		Err(std::io::ErrorKind::NotFound.into())

	}

	fn known(Program: &str) -> Seen {

		let Before = seen().get(Program).cloned();
		match Before {
			Some(S) if S.version.is_some() || S.hung || S.at.elapsed() < FRESH => S,
			_ => look(Program),
		}

	}

	#[derive(Clone)]
	struct Seen {
		version: Option<String>,
		hung: bool,
		at: Instant,
	}

	fn seen() -> MutexGuard<'static, HashMap<String, Seen>> {

		static SEEN: std::sync::LazyLock<Mutex<HashMap<String, Seen>>> = std::sync::LazyLock::new(Default::default);
		SEEN.lock().unwrap_or_else(|E| E.into_inner())

	}

	fn named(Setting: &str) -> &str {

		let Program = Setting.trim().trim_matches('"');
		if Program.is_empty() { "git" } else { Program }

	}

	fn version_in(Text: &str) -> Option<String> {
		Text.lines().find_map(|L| L.trim().strip_prefix("git version ")?.split_whitespace().next().map(str::to_string))
	}

	fn ask(Program: &str) -> (Option<String>, bool) {

		let Spawned = Command::new(Program)
			.arg("--version")
			.current_dir(std::env::temp_dir())
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::null())
			.spawn();
		let mut Child = match Spawned {
			Ok(Child) => Child,
			Err(E) => {
				log::info!("git: {Program}: {E}");
				return (None, false);
			}
		};
		let Some(Out) = Child.stdout.take() else { return (None, false) };
		let (Tx, Rx) = std::sync::mpsc::channel();
		std::thread::spawn(move || {
			let mut Text = Vec::new();
			let _ = Out.take(16 * 1024).read_to_end(&mut Text);
			let _ = Tx.send(Text);
		});
		let Text = Rx.recv_timeout(LONGEST);
		let _ = Child.kill();
		let _ = Child.wait();
		match Text {
			Ok(Text) => (version_in(&String::from_utf8_lossy(&Text)), false),
			Err(_) => (None, true),
		}

	}

	fn look(Program: &str) -> Seen {

		let (Version, Hung) = ask(Program);
		let Now = Seen { version: Version, hung: Hung, at: Instant::now() };
		seen().insert(Program.to_string(), Now.clone());
		Now

	}

	pub fn peek(Setting: &str) -> (Option<Option<String>>, bool) {
		match seen().get(named(Setting)) {
			Some(S) => (Some(S.version.clone()), S.hung || S.at.elapsed() < FRESH),
			None => (None, false),
		}
	}

	pub fn refresh(Setting: &str) -> bool {

		let Program = named(Setting);
		let Before = seen().get(Program).map(|S| S.version.clone());
		Before != Some(look(Program).version)

	}

	pub fn forget(Setting: &str) {
		seen().remove(named(Setting));
	}

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn the_version_is_read_from_what_git_prints() {

			assert_eq!(version_in("git version 2.48.1\n").as_deref(), Some("2.48.1"));
			assert_eq!(version_in("hello\ngit version 2.43.0").as_deref(), Some("2.43.0"));
			assert_eq!(version_in("usage: something"), None);
			assert_eq!(named(""), "git");
			assert_eq!(named(" \"/opt/git/bin/git\" "), "/opt/git/bin/git");

		}

		#[test]
		fn a_program_that_is_not_there_is_no_git() {

			let Missing = std::env::temp_dir().join(format!("fw-no-git-{}", std::process::id())).display().to_string();
			assert!(refresh(&Missing) || peek(&Missing).0 == Some(None));
			assert_eq!(peek(&Missing).0, Some(None));
			forget(&Missing);
			assert_eq!(peek(&Missing).0, None);
			assert_eq!(check(&Missing).unwrap_err().kind(), std::io::ErrorKind::NotFound);
			assert!(check("git").is_ok());

		}

		#[test]
		fn a_relative_program_path_is_not_taken() {

			assert_eq!(usable("bin/git"), "git");
			assert_eq!(usable("./git"), "git");
			assert_eq!(usable("/opt/git/bin/git"), "/opt/git/bin/git");
			assert_eq!(usable("git2"), "git2");
			assert_eq!(usable(""), "git");

		}
	}
}

pub mod handover {
	use std::sync::atomic::{AtomicBool, Ordering};
	use std::time::Duration;
	use crate::single_instance::{InstanceGuard, Role};

	pub struct Limits {
		pub connect: Duration,
		pub stall: Duration,
		pub exit_wait: Duration,
	}

	pub const LIMITS: Limits = Limits {
		connect: Duration::from_secs(2),
		stall: Duration::from_secs(5),
		exit_wait: Duration::from_secs(5),
	};

	pub struct Gate {
		leaving: AtomicBool,
	}

	impl Gate {
		pub const fn new() -> Gate { Gate { leaving: AtomicBool::new(false) } }
		pub fn admit(&self) -> bool { !self.leaving.load(Ordering::Relaxed) }
		pub fn finished(&self) -> bool { false }
		pub fn try_leave(&self) -> bool {

			self.leaving.store(true, Ordering::Relaxed);
			true

		}
		pub fn leave_now(&self) { self.leaving.store(true, Ordering::Relaxed); }
		pub fn is_leaving(&self) -> bool { self.leaving.load(Ordering::Relaxed) }
		pub fn stay(&self) { self.leaving.store(false, Ordering::Relaxed); }
	}

	pub static GATE: Gate = Gate::new();
	pub static OPEN: Gate = Gate::new();

	pub fn tracing() -> bool { std::env::var_os("FOLDWICK_TRACE_HANDOVER").is_some() }
	pub fn trace(step: &str) {
		if tracing() {
			log::info!("handover: {step}");
		}
	}

	use std::io::{BufRead, BufReader, Write};
	use std::os::unix::net::{UnixListener, UnixStream};
	use std::path::PathBuf;

	static LISTENERS: parking_lot::Mutex<Vec<(String, UnixListener)>> = parking_lot::Mutex::new(Vec::new());

	fn take_listener(App: &str) -> Option<UnixListener> {

		let mut L = LISTENERS.lock();
		let I = L.iter().position(|(A, _)| A == App)?;
		Some(L.remove(I).1)

	}

	pub(crate) fn bind(App: &str) {
		if let Some(L) = listen(App) {
			LISTENERS.lock().push((App.to_string(), L));
		}
	}
	fn listen(App: &str) -> Option<UnixListener> {

		let path = socket_path(App);
		let _ = std::fs::remove_file(&path);
		let L = UnixListener::bind(&path).map_err(|E| log::warn!("single instance socket {}: {E}", path.display())).ok()?;
		use std::os::unix::fs::PermissionsExt;
		let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
		Some(L)

	}
	#[cfg(test)]
	pub(crate) fn unbind(App: &str) { let _ = std::fs::remove_file(socket_path(App)); }
	pub(crate) fn send_line(App: &str, Message: &str, Limit: Duration) -> Option<bool> {
		send(App, Message, &Limits { connect: Limit, stall: Limit, exit_wait: Limit })
	}

	fn socket_path(App: &str) -> PathBuf {

		let Dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
		Dir.join(format!("{App}-{}.sock", unsafe { libc::getuid() }))

	}

	pub struct Ack(Option<UnixStream>);
	impl Ack {
		fn answer(&mut self, Word: &str) -> bool {
			self.0.take().is_some_and(|mut S| S.write_all(Word.as_bytes()).is_ok())
		}
		pub fn done(mut self) -> bool { self.answer("ok\n"); false }
		pub fn refuse(mut self) -> bool { trace("first: request refused, the second launch shows it itself"); self.answer("no\n"); false }
	}
	impl Drop for Ack {
		fn drop(&mut self) { let _ = self.answer("ok\n"); }
	}

	pub fn serve(OnMessage: impl Fn(String, Ack) + Send + Sync + 'static) { serve_with("foldwick", &GATE, OnMessage) }
	pub fn serve_with(App: &str, Gate: &'static Gate, OnMessage: impl Fn(String, Ack) + Send + Sync + 'static) {

		let Some(Listener) = take_listener(App).or_else(|| listen(App)) else { return };
		std::thread::spawn(move || {
			for Stream in Listener.incoming().flatten() {
				let _ = Stream.set_read_timeout(Some(LIMITS.connect));
				let mut Line = String::new();
				if BufReader::new(&Stream).read_line(&mut Line).is_err() {
					continue;
				}
				let Msg = Line.trim_end_matches(['\r', '\n']).to_string();
				let mut ack = Ack(Some(Stream));
				if !Gate.admit() {
					ack.answer("no\n");
					continue;
				}
				OnMessage(Msg, ack);
			}
		});

	}

	fn send(App: &str, Message: &str, Lim: &Limits) -> Option<bool> {

		let mut S = UnixStream::connect(socket_path(App)).ok()?;
		let _ = S.set_write_timeout(Some(Lim.connect));
		let _ = S.set_read_timeout(Some(Lim.stall));
		S.write_all(format!("{}\n", Message.replace('\n', " ")).as_bytes()).ok()?;
		let mut Reply = String::new();
		BufReader::new(&S).read_line(&mut Reply).ok()?;
		Some(Reply.trim() == "ok")

	}

	fn raise_running() {
		if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
			let _ = std::process::Command::new("hyprctl").args(["dispatch", "focuswindow", "class:com.foldwick.linux"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
		}
	}

	pub fn acquire(Message: &str) -> Role { acquire_in("foldwick", Message, &LIMITS) }
	pub fn send_followup(Message: &str) -> bool { send("foldwick", Message, &LIMITS).unwrap_or(false) }
	pub fn acquire_in(App: &str, Message: &str, Lim: &Limits) -> Role {

		let mut Answer = send(App, Message, Lim);
		let mut Tries = 0;
		while Answer == Some(false) && Tries < 6 {
			std::thread::sleep(Duration::from_millis(250));
			Tries += 1;
			Answer = send(App, Message, Lim);
		}
		match Answer {
			Some(true) => {
				trace(&format!("second: handed over (after {Tries} retries)"));
				std::thread::sleep(Duration::from_millis(150));
				raise_running();
				return Role::Forwarded;
			}
			Some(false) => {
				trace("second: refused, showing it here");
				return Role::Primary(InstanceGuard);
			}
			None => trace("second: nobody answered, this one is the first"),
		}
		bind(App);
		Role::Primary(InstanceGuard)

	}

	#[cfg(test)]
	mod tests {
		use super::*;

		static TEST_GATE: Gate = Gate::new();

		#[test]
		fn a_second_launch_is_handed_to_the_first() {

			let App = format!("fw-test-{}", std::process::id());
			let Lim = Limits { connect: Duration::from_secs(1), stall: Duration::from_secs(2), exit_wait: Duration::from_secs(1) };
			assert!(matches!(acquire_in(&App, "", &Lim), Role::Primary(_)));
			let (Tx, Rx) = std::sync::mpsc::channel();
			serve_with(&App, &TEST_GATE, move |M, ack| {
				let _ = Tx.send(M);
				ack.done();
			});
			assert!(matches!(send(&App, "/tmp/some folder", &Lim), Some(true)));
			assert_eq!(Rx.recv_timeout(Duration::from_secs(2)).unwrap(), "/tmp/some folder");
			let _ = std::fs::remove_file(socket_path(&App));

		}

		#[test]
		fn a_socket_left_by_a_crash_is_taken_over() {

			let App = format!("fw-test-stale-{}", std::process::id());
			let Lim = Limits { connect: Duration::from_secs(1), stall: Duration::from_secs(1), exit_wait: Duration::from_secs(1) };
			drop(UnixListener::bind(socket_path(&App)).unwrap());
			assert!(matches!(acquire_in(&App, "", &Lim), Role::Primary(_)));
			assert!(take_listener(&App).is_some());
			let _ = std::fs::remove_file(socket_path(&App));

		}
	}
}

pub mod hash {
	use std::io::Read;
	use std::path::Path;

	#[derive(Debug, Clone, Default)]
	pub struct Hashes {
		pub md5: String,
		pub sha1: String,
		pub sha256: String,
		pub sha384: String,
		pub sha512: String,
		pub crc32: String,
		pub size: u64,
	}

	#[derive(Debug)]
	pub struct Cancelled;

	impl std::fmt::Display for Cancelled {
		fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			F.write_str("Cancelled")
		}
	}
	impl std::error::Error for Cancelled {}

	const BUF: usize = 1 << 20;

	fn hex(Bytes: &[u8]) -> String {
		Bytes.iter().map(|B| format!("{B:02x}")).collect()
	}

	pub fn compute(
		path: &Path,
		OnProgress: &mut dyn FnMut(u64, u64),
		Cancel: &dyn Fn() -> bool,
	) -> anyhow::Result<Hashes> {

		let mut F = std::fs::File::open(path)?;
		let Total = F.metadata()?.len();
		compute_reader(&mut F, Total, OnProgress, Cancel)

	}

	pub fn compute_reader(
		Reader: &mut dyn Read,
		Total: u64,
		OnProgress: &mut dyn FnMut(u64, u64),
		Cancel: &dyn Fn() -> bool,
	) -> anyhow::Result<Hashes> {

		use md5::Md5;
		use sha1::Sha1;
		use sha2::{Digest, Sha256, Sha384, Sha512};
		let (mut Md5, mut Sha1, mut Sha256, mut Sha384, mut Sha512) =
			(Md5::new(), Sha1::new(), Sha256::new(), Sha384::new(), Sha512::new());
		let mut Crc = crc32fast::Hasher::new();
		let mut Buf = vec![0u8; BUF];
		let mut Done = 0u64;
		loop {
			if Cancel() {
				return Err(Cancelled.into());
			}
			let mut N = 0;
			while N < BUF {
				let K = Reader.read(&mut Buf[N..])?;
				if K == 0 {
					break;
				}
				N += K;
			}
			if N == 0 {
				break;
			}
			let Chunk = &Buf[..N];
			Md5.update(Chunk);
			Sha1.update(Chunk);
			Sha256.update(Chunk);
			Sha384.update(Chunk);
			Sha512.update(Chunk);
			Crc.update(Chunk);
			Done += N as u64;
			OnProgress(Done, Total.max(Done));
			if N < BUF {
				break;
			}
		}
		Ok(Hashes {
			md5: hex(&Md5.finalize()),
			sha1: hex(&Sha1.finalize()),
			sha256: hex(&Sha256.finalize()),
			sha384: hex(&Sha384.finalize()),
			sha512: hex(&Sha512.finalize()),
			crc32: format!("{:08x}", Crc.finalize()),
			size: Done,
		})

	}

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn known_vectors() {

			let mut Data: &[u8] = b"abc";
			let H = compute_reader(&mut Data, 3, &mut |_, _| {}, &|| false).unwrap();
			assert_eq!(H.md5, "900150983cd24fb0d6963f7d28e17f72");
			assert_eq!(H.sha1, "a9993e364706816aba3e25717850c26c9cd0d89d");
			assert_eq!(H.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
			assert_eq!(H.sha384, "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7");
			assert_eq!(H.sha512, "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f");
			assert_eq!(H.crc32, "352441c2");
			assert_eq!(H.size, 3);

		}

		#[test]
		fn an_empty_reader_hashes_the_empty_string() {

			let mut Data: &[u8] = b"";
			let H = compute_reader(&mut Data, 0, &mut |_, _| {}, &|| false).unwrap();
			assert_eq!(H.md5, "d41d8cd98f00b204e9800998ecf8427e");
			assert_eq!(H.sha1, "da39a3ee5e6b4b0d3255bfef95601890afd80709");
			assert_eq!(H.sha256, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
			assert_eq!(H.sha384, "38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b");
			assert_eq!(H.sha512, "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e");
			assert_eq!(H.crc32, "00000000");
			assert_eq!(H.size, 0);

		}

		#[test]
		fn progress_is_reported_per_chunk_and_a_cancel_stops() {

			let P = std::env::temp_dir().join(format!("fw-linux-hash-{}.bin", std::process::id()));
			std::fs::write(&P, vec![7u8; (1 << 20) * 2 + (1 << 19)]).unwrap();
			let mut Calls = Vec::new();
			compute(&P, &mut |D, t| Calls.push((D, t)), &|| false).unwrap();
			assert_eq!(Calls.len(), 3);
			assert_eq!(Calls.last().unwrap().0, (1 << 20) * 2 + (1 << 19));
			let E = compute(&P, &mut |_, _| {}, &|| true).unwrap_err();
			assert!(E.downcast_ref::<Cancelled>().is_some());
			let _ = std::fs::remove_file(&P);

		}
	}
}

pub mod known {
	use std::path::PathBuf;

	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
	pub enum KnownFolder { Desktop, Downloads, Documents, Pictures, Music, Videos, Profile }

	impl KnownFolder {
		pub const PINNED_DEFAULTS: [KnownFolder; 6] = [
			KnownFolder::Desktop,
			KnownFolder::Downloads,
			KnownFolder::Documents,
			KnownFolder::Pictures,
			KnownFolder::Music,
			KnownFolder::Videos,
		];

		pub fn title(self) -> &'static str {
			match self {
				Self::Desktop => "Desktop",
				Self::Downloads => "Downloads",
				Self::Documents => "Documents",
				Self::Pictures => "Pictures",
				Self::Music => "Music",
				Self::Videos => "Videos",
				Self::Profile => "Home",
			}
		}

		pub fn this_pc_name(self) -> &'static str {
			self.title()
		}

		pub fn path(self) -> Option<PathBuf> {
			match self {
				Self::Desktop => dirs::desktop_dir(),
				Self::Downloads => dirs::download_dir(),
				Self::Documents => dirs::document_dir(),
				Self::Pictures => dirs::picture_dir(),
				Self::Music => dirs::audio_dir(),
				Self::Videos => dirs::video_dir(),
				Self::Profile => dirs::home_dir(),
			}
		}
	}

	pub fn known_folders() -> Vec<(KnownFolder, PathBuf)> {
		[
			KnownFolder::Profile,
			KnownFolder::Desktop,
			KnownFolder::Downloads,
			KnownFolder::Documents,
			KnownFolder::Pictures,
			KnownFolder::Music,
			KnownFolder::Videos,
		]
		.into_iter()
		.filter_map(|K| K.path().filter(|P| P.exists()).map(|P| (K, P)))
		.collect()
	}
}

pub mod listing {
	use std::path::Path;
	use std::time::UNIX_EPOCH;
	use fw_core::{Entry, EntryKind};

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub enum ListError {
		NotFound,
		AccessDenied,
		InvalidName,
		NotReady,
		NoMedia,
		NetworkPath,
		ServerSilent,
		Os(u32),
		Cancelled,
	}

	impl ListError {
		pub fn is_no_media_text(Text: &str) -> bool {
			Text == "no media in drive"
		}
	}

	impl std::fmt::Display for ListError {
		fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			match self {
				Self::NotFound => F.write_str("not found"),
				Self::AccessDenied => F.write_str("access denied"),
				Self::InvalidName => F.write_str("invalid name"),
				Self::NotReady => F.write_str("not ready"),
				Self::NoMedia => F.write_str("no media in drive"),
				Self::NetworkPath => F.write_str("network path"),
				Self::ServerSilent => F.write_str("server did not answer"),
				Self::Os(Code) => write!(F, "OS error {Code}"),
				Self::Cancelled => F.write_str("cancelled"),
			}
		}
	}
	impl std::error::Error for ListError {}

	fn map_err(E: std::io::Error) -> ListError {
		match E.kind() {
			std::io::ErrorKind::NotFound => ListError::NotFound,
			std::io::ErrorKind::PermissionDenied => ListError::AccessDenied,
			_ => ListError::Os(E.raw_os_error().unwrap_or(0) as u32),
		}
	}

	pub(crate) fn entry_from(Name: &str, Meta: &std::fs::Metadata, Link: bool) -> Entry {

		let IsDir = Meta.is_dir();
		let Kind = if IsDir { EntryKind::Dir } else { EntryKind::File };
		let ToMs = |t: std::io::Result<std::time::SystemTime>| -> i64 {
			t.ok()
				.and_then(|S| S.duration_since(UNIX_EPOCH).ok())
				.map_or(0, |D| D.as_millis() as i64)
		};
		let mut Attrs = 0u32;
		if IsDir { Attrs |= fw_core::entry::attrs::DIRECTORY; }
		if Name.starts_with('.') { Attrs |= fw_core::entry::attrs::HIDDEN; }
		if Meta.permissions().readonly() { Attrs |= fw_core::entry::attrs::READONLY; }
		if Link { Attrs |= fw_core::entry::attrs::REPARSE_POINT; }
		let mut E = Entry::new(
			Name,
			Kind,
			if IsDir { 0 } else { Meta.len() },
			ToMs(Meta.modified()),
			ToMs(Meta.created()),
			Attrs,
		);
		E.link = Link;
		E

	}

	pub fn list_dir(
		Dir: &Path,
		BatchSize: usize,
		Cancel: &dyn Fn() -> bool,
		OnBatch: &mut dyn FnMut(Vec<Entry>),
	) -> Result<usize, ListError> {

		if !Dir.exists() {
			match crate::devices::mount_for(Dir) {
				Ok(Some(At)) if At != Dir => return list_dir(&At, BatchSize, Cancel, OnBatch),
				Ok(Some(_)) => {}
				Ok(None) => return Err(ListError::NotFound),
				Err(E) => {
					log::warn!("mount {}: {E:#}", Dir.display());
					return Err(ListError::NotReady);
				}
			}
		}
		let Rd = std::fs::read_dir(Dir).map_err(map_err)?;
		let Cap = BatchSize.max(1).min(4096);
		let mut Batch = Vec::with_capacity(Cap);
		let mut Total = 0usize;
		for item in Rd {
			if Cancel() {
				return Err(ListError::Cancelled);
			}
			let Ok(De) = item else { continue };
			let Name = De.file_name().to_string_lossy().into_owned();
			let Link = De.file_type().map_or(false, |Ft| Ft.is_symlink());
			let Ok(Meta) = (if Link { std::fs::metadata(De.path()).or_else(|_| De.metadata()) } else { De.metadata() }) else { continue };
			Batch.push(entry_from(&Name, &Meta, Link));
			Total += 1;
			if Batch.len() >= Cap {
				OnBatch(std::mem::replace(&mut Batch, Vec::with_capacity(Cap)));
			}
		}
		if !Batch.is_empty() {
			OnBatch(Batch);
		}
		Ok(Total)

	}

	pub fn stat_entry(Dir: &Path, Name: &str) -> Result<Option<Entry>, ListError> {

		let path = Dir.join(Name);
		let Link = std::fs::symlink_metadata(&path).map_or(false, |M| M.file_type().is_symlink());
		match std::fs::metadata(&path).or_else(|_| std::fs::symlink_metadata(&path)) {
			Ok(Meta) => Ok(Some(entry_from(Name, &Meta, Link))),
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => Ok(None),
			Err(E) => Err(map_err(E)),
		}

	}
}

pub mod look {
	pub mod keys {
		pub const VK_RETURN: u32 = 0x0D;
		pub const VK_ESCAPE: u32 = 0x1B;
		pub const VK_SPACE: u32 = 0x20;
		pub const VK_LEFT: u32 = 0x25;
		pub const VK_UP: u32 = 0x26;
		pub const VK_RIGHT: u32 = 0x27;
		pub const VK_DOWN: u32 = 0x28;
		pub const VK_F5: u32 = 0x74;
		pub const VK_F11: u32 = 0x7A;
		pub const HOLD_CLOSE_MS: u64 = 750;
		pub const GUARD_MS: u64 = 1000;

		#[derive(Debug, Clone, Copy, PartialEq, Eq)]
		pub enum LookKey { Space, Enter, Escape, Up, Down, Left, Right, F5, F11 }
		impl LookKey {
			pub fn from_vk(_vk: u32) -> Option<LookKey> { None }
		}

		#[derive(Debug, Clone, Copy, PartialEq, Eq)]
		pub enum LookAction { Toggle, RunAndClose, Close, Reload, Fullscreen, SelectionMoved }

		#[derive(Default)]
		pub struct KeyGate;
		impl KeyGate {
			pub fn new() -> KeyGate { KeyGate }
			pub fn foreground_changed(&mut self) {}
			pub fn space_held(&self) -> bool { false }
			pub fn pointer_used(&mut self) {}
			pub fn on_key(&mut self, _vk: u32, _down: bool, _modifiers: bool, _now_ms: u64, _target_ok: bool) -> Option<LookAction> {
				None
			}
		}
	}

	pub mod target {
		use std::path::PathBuf;

		#[derive(Debug, Clone, Copy, PartialEq, Eq)]
		pub enum TargetKind { Explorer, Desktop, Dialog, Everything, DirectoryOpus, None }

		pub enum ExplorerPlace {
			Path(PathBuf),
			Shell(String),
			None,
		}

		pub fn classify(_class: &str, _title: &str, _has_shell_view: bool, _has_dui_view: bool) -> TargetKind {
			TargetKind::None
		}
		pub fn open_explorer_folders() -> Vec<PathBuf> { Vec::new() }
		pub fn foreground_target() -> (TargetKind, isize) { (TargetKind::None, 0) }
		pub fn is_typing(_hwnd: isize) -> bool { false }
		pub fn selected_path(_kind: TargetKind, _hwnd: isize) -> Option<PathBuf> { None }
		pub fn explorer_place(_hwnd: isize) -> Option<crate::explorer_catch::Caught> { None }
		pub fn explorer_place_now(_hwnd: isize) -> ExplorerPlace { ExplorerPlace::None }
	}

	pub mod hook {
		use super::keys::LookAction;
		use super::target::TargetKind;

		pub struct LookEvent {
			pub action: LookAction,
			pub target: TargetKind,
			pub hwnd: isize,
		}

		pub struct HookHandle;
		impl HookHandle {
			pub fn stop(self) {}
		}

		pub fn set_own_windows(_hwnds: Vec<isize>) {}
		pub fn pointer_in_preview() {}
		pub fn start(_on_event: impl Fn(LookEvent) + Send + 'static) -> HookHandle { HookHandle }
	}

	pub mod win {
		pub fn work_area_at_cursor() -> [f32; 4] { [0.0, 0.0, 1920.0, 1080.0] }
		pub fn work_area_of(_hwnd: isize) -> [f32; 4] { [0.0, 0.0, 1920.0, 1080.0] }
		pub fn allow_any_foreground() {}
		pub fn set_topmost(_hwnd: isize, _on: bool) {}
		pub fn set_rect(_hwnd: isize, _rect: [f32; 4], _scale: f32) {}
		pub fn set_show_in_taskbar(_hwnd: isize, _show: bool) {}
		pub fn process_running(_exe: &str) -> bool { false }
		pub fn in_top_strip(_p: (i32, i32), _width: i32, _strip: i32) -> bool { false }
		pub fn pointer_in_top_strip(_hwnd: isize, _strip: i32) -> bool { false }
		pub fn raise_without_focus(_hwnd: isize) {}
	}

	pub mod decode {
		use std::path::Path;
		use crate::thumbs::Bgra;

		#[derive(Debug, Clone, Copy, PartialEq, Eq)]
		pub enum DecodedSource {
			Image,
			WindowsCodec,
			EmbeddedJpeg,
			ShellThumbnail,
			ShellImage,
		}

		pub struct Decoded {
			pub source: DecodedSource,
			pub frames: Vec<(Bgra, u32)>,
			pub orientation: u8,
			pub exif: Vec<(String, String)>,
			pub width: u32,
			pub height: u32,
		}

		pub fn is_raw(_ext: &str) -> bool { false }
		pub fn decode_raw_preview(_path: &Path, _max_side: u32) -> Option<Decoded> { None }
		pub fn dimensions(_path: &Path) -> Option<(u32, u32)> { None }
		pub fn decode_full(path: &Path, MaxSide: u32) -> anyhow::Result<Decoded> {
			decode(path, MaxSide)
		}
		pub fn decode_picture(path: &Path, MaxSide: u32) -> anyhow::Result<Decoded> {
			decode(path, MaxSide)
		}
		fn decode(path: &Path, MaxSide: u32) -> anyhow::Result<Decoded> {

			if crate::thumbnails::decodable(path) {
				let Img = crate::thumbnails::open_oriented(path)?;
				let (Width, Height) = Img.dimensions();
				let Frame = crate::thumbnails::to_bgra(&crate::thumbnails::fit(Img, MaxSide.max(16)));
				return Ok(Decoded { source: DecodedSource::Image, frames: vec![(Frame, 0)], orientation: 1, exif: Vec::new(), width: Width, height: Height });
			}
			let t = crate::thumbnails::thumbnail(path, MaxSide.min(1024))
				.ok_or_else(|| anyhow::anyhow!("no picture could be made for {}", path.display()))?;
			let (Width, Height) = (t.width, t.height);
			Ok(Decoded { source: DecodedSource::ShellThumbnail, frames: vec![(t, 0)], orientation: 1, exif: Vec::new(), width: Width, height: Height })

		}

		#[cfg(test)]
		mod tests {
			use super::*;

			#[test]
			fn a_linux_picture_decodes_at_its_own_size_not_the_thumbnail_size() {

				let Dir = std::env::temp_dir().join(format!("fw-look-decode-{}", std::process::id()));
				let _ = std::fs::remove_dir_all(&Dir);
				std::fs::create_dir_all(&Dir).unwrap();
				let P = Dir.join("pic.png");
				image::RgbaImage::from_pixel(800, 400, image::Rgba([10, 20, 30, 255])).save(&P).unwrap();
				let D = decode_full(&P, 8192).unwrap();
				assert_eq!((D.width, D.height), (800, 400));
				assert_eq!((D.frames[0].0.width, D.frames[0].0.height), (800, 400), "the picture itself, not a 256 px thumbnail");
				let Small = decode_full(&P, 256).unwrap();
				assert_eq!((Small.frames[0].0.width, Small.frames[0].0.height), (256, 128), "still fitted to the size asked for");
				let _ = std::fs::remove_dir_all(&Dir);

			}
		}
		pub fn decode_raw_detail(
			_path: &Path,
			_max_side: u32,
			_preview_orientation: u8,
			_preview_size: (u32, u32),
		) -> anyhow::Result<Decoded> {
			anyhow::bail!("RAW decode not implemented on Linux yet")
		}
		pub fn same_raw_aspect(_a: (u32, u32), _b: (u32, u32)) -> bool { true }
	}

	pub mod pdf {
		use std::path::{Path, PathBuf};
		use crate::thumbs::Bgra;

		pub const MAX_WIDTH: u32 = 4096;

		#[derive(Debug, PartialEq, Eq)]
		pub enum PdfError { Password, Unreadable }
		impl std::fmt::Display for PdfError {
			fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
				F.write_str(match self {
					PdfError::Password => "PDF password error",
					PdfError::Unreadable => "PDF cannot be read",
				})
			}
		}
		impl std::error::Error for PdfError {}

		pub fn end_process_after_use(_code: i32) {}

		pub struct Pdf {
			path: PathBuf,
			info: crate::convert_documents::PdfInfo,
		}

		impl Pdf {
			pub fn open(path: &Path, Password: Option<&str>) -> anyhow::Result<Pdf> {

				if Password.is_some() {
					return Err(PdfError::Password.into());
				}
				if let Err(E) = crate::convert_documents::need_poppler() {
					log::warn!("pdf: {E}");
					return Err(PdfError::Unreadable.into());
				}
				match crate::convert_documents::pdf_info(path) {
					Ok(Info) => Ok(Pdf { path: path.to_path_buf(), info: Info }),
					Err(E) => {
						let Said = format!("{E:#}");
						log::warn!("pdf: {}: {Said}", path.display());
						Err(if Said.to_lowercase().contains("password") { PdfError::Password } else { PdfError::Unreadable }.into())
					}
				}

			}

			pub fn page_count(&self) -> u32 {
				self.info.pages
			}

			pub fn page_size(&self, Index: u32) -> anyhow::Result<(f32, f32)> {

				let (W, H) = *self.info.sizes.get(Index as usize).ok_or_else(|| anyhow::anyhow!("page {Index} is not in the PDF"))?;
				Ok(((W * 96.0 / 72.0) as f32, (H * 96.0 / 72.0) as f32))

			}

			pub fn render(&self, Index: u32, Width: u32) -> anyhow::Result<Bgra> {

				anyhow::ensure!(Index < self.info.pages, "page {Index} is not in the PDF");
				let Want = Width.clamp(16, MAX_WIDTH);
				if let Some(&(W, H)) = self.info.sizes.get(Index as usize) {
					let WantH = (f64::from(Want) * H / W.max(1.0)).round();
					anyhow::ensure!(WantH <= f64::from(16_384u32), "page {Index} is too tall to draw {Want} px wide");
				}
				let mut Img = crate::convert_documents::render_page(&self.path, Index + 1, Want)?;
				if Img.width() != Want {
					let H = (f64::from(Want) * f64::from(Img.height()) / f64::from(Img.width().max(1))).round().max(1.0) as u32;
					Img = image::imageops::resize(&Img, Want, H, image::imageops::FilterType::Triangle);
				}
				Ok(crate::thumbnails::to_bgra(&Img))

			}
		}
	}
}

pub mod memory {
	pub fn trim_working_set() {}

	#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
	pub struct GpuMemory {
		pub dedicated: u64,
		pub shared: u64,
	}

	pub fn gpu_memory() -> Option<GpuMemory> { None }
}

pub mod openrules {
	use std::path::Path;
	use std::sync::{Arc, OnceLock};
	use parking_lot::RwLock;
	use fw_core::openrules::OpenRule;

	fn store() -> &'static RwLock<Arc<Vec<OpenRule>>> {

		static RULES: OnceLock<RwLock<Arc<Vec<OpenRule>>>> = OnceLock::new();
		RULES.get_or_init(|| RwLock::new(Arc::new(Vec::new())))

	}

	pub fn set(Rules: Vec<OpenRule>) { *store().write() = Arc::new(Rules); }
	pub fn set_open_alone(_on: bool) {}
	pub fn rules() -> Arc<Vec<OpenRule>> { store().read().clone() }
	pub fn programs_for(_path: &Path) -> Vec<String> { Vec::new() }
	pub fn open_many(Files: Vec<std::path::PathBuf>, _sort: fw_core::SortSpec) {
		for F in Files {
			let _ = open(&F);
		}
	}

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub enum Opened { Default, With(String) }

	pub fn default_for(_path: &Path, _rules: &[OpenRule], _is_dir: impl Fn(&Path) -> bool) -> Option<String> { None }
	pub fn open(path: &Path) -> anyhow::Result<Opened> {

		crate::shell::open(path)?;
		Ok(Opened::Default)

	}
	pub fn open_in_order(path: &Path, _key: fw_core::sort::SortKey, _ascending: bool) -> anyhow::Result<Opened> {
		open(path)
	}
	pub fn open_in(Program: &str, File: &Path) -> anyhow::Result<()> {
		crate::shell::spawn_detached(Path::new(Program), [File.as_os_str()], File.parent())
	}
}

pub mod organize {
	use std::path::{Path, PathBuf};
	use std::sync::Arc;
	use std::sync::atomic::AtomicBool;
	use fw_core::organize::{FileFact, FileKind, ProtectedPaths, Step};

	pub trait Recycler {
		fn can_recycle(&self, path: &Path) -> bool;
		fn bin_takes(&self, _path: &Path) -> bool { true }
		fn recycle(&self, Paths: &[PathBuf]) -> anyhow::Result<Vec<(PathBuf, PathBuf)>>;
	}

	pub const SETTLE_MS: i64 = 10_000;
	pub const AUTO_CAP: usize = 500;

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Why { Gone, NotAFile, Hidden, Partial, OutsideRoot, Link, InUse, TooYoung, NoRecycleBin, BinRefuses, Changed }
	impl Why {
		pub fn text(self) -> &'static str { "" }
		pub fn retry_later(self) -> bool { false }
	}

	#[derive(Debug, Clone)]
	pub struct Skip { pub path: PathBuf, pub why: Why }
	#[derive(Debug, Clone)]
	pub struct Failure { pub path: PathBuf, pub message: String }

	#[derive(Debug, Clone, Default)]
	pub struct Record {
		pub token: u64,
		pub moves: Vec<(PathBuf, PathBuf)>,
		pub recycled: Vec<(PathBuf, PathBuf)>,
		pub created_dirs: Vec<PathBuf>,
	}
	impl Record {
		pub fn count(&self) -> usize { self.moves.len() + self.recycled.len() }
	}

	#[derive(Debug, Clone, Default)]
	pub struct Report {
		pub record: Record,
		pub failed: Vec<Failure>,
		pub skipped: Vec<Skip>,
		pub deferred_by_cap: usize,
		pub cancelled: bool,
	}
	impl Report {
		pub fn retry_later(&self) -> Vec<PathBuf> { Vec::new() }
	}

	#[derive(Debug, Clone)]
	pub struct RunOptions { pub automatic: bool, pub cap: usize, pub now_ms: i64 }
	impl RunOptions {
		pub fn manual(NowMs: i64) -> Self { Self { automatic: false, cap: usize::MAX, now_ms: NowMs } }
		pub fn automatic(NowMs: i64) -> Self { Self { automatic: true, cap: AUTO_CAP, now_ms: NowMs } }
	}

	pub struct ShellRecycler { pub tracker: Arc<crate::fileops::Tracker> }
	impl Recycler for ShellRecycler {
		fn can_recycle(&self, _path: &Path) -> bool { false }
		fn recycle(&self, _paths: &[PathBuf]) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {
			anyhow::bail!("not implemented on Linux yet")
		}
	}

	#[derive(Debug, Clone, Copy, Default)]
	pub struct BinSettings { pub disabled: bool, pub max_bytes: Option<u64>, pub drive_bytes: u64 }
	pub fn bin_accepts(_s: BinSettings, _size: u64) -> bool { false }
	pub fn bin_settings(_path: &Path) -> BinSettings { BinSettings::default() }
	pub fn move_no_replace(From: &Path, To: &Path) -> std::io::Result<()> { crate::fileops::rename_no_replace(From, To) }
	pub fn run(_steps: &[Step], _opts: &RunOptions, _recycler: &dyn Recycler, _progress: &dyn Fn(usize, usize, &str), _cancel: &AtomicBool) -> Report {
		Report::default()
	}

	#[derive(Debug, Clone, Default)]
	pub struct UndoReport { pub restored: usize, pub failed: Vec<Failure> }
	pub fn undo_moves(_rec: &Record) -> UndoReport { UndoReport::default() }
	pub fn redo_moves(_rec: &Record) -> UndoReport { UndoReport::default() }
	pub fn scan(_root: &Path, _subfolders: bool, _classify: fn(&str) -> FileKind, _protected: &ProtectedPaths, _cancelled: &dyn Fn() -> bool) -> Vec<FileFact> {
		Vec::new()
	}
	pub fn facts_for_names(_dir: &Path, _names: &[String], _classify: fn(&str) -> FileKind) -> Vec<FileFact> { Vec::new() }
	pub fn facts_for_paths(_paths: &[PathBuf], _classify: fn(&str) -> FileKind) -> Vec<FileFact> { Vec::new() }
	pub fn folder_problem(_root: &Path) -> Option<String> { None }
	pub fn exists(P: &Path) -> bool { P.exists() }
}

pub mod osver {
	pub const SYSTEM_BACKDROP_BUILD: u32 = 22621;
	pub fn build() -> u32 { 0 }
	pub fn is_win11() -> bool { false }
	pub fn system_backdrops() -> bool { false }
	pub fn has_system_backdrops(_build: u32) -> bool { false }
}

pub mod ownfolder {
	use std::path::{Path, PathBuf};

	pub fn is_inside(Dir: &Path, Root: &Path) -> bool { Dir.starts_with(Root) }
	pub fn install_root(_exe: &Path) -> Option<PathBuf> { None }
	pub fn neutral(Profile: Option<PathBuf>, Temp: PathBuf) -> PathBuf { Profile.unwrap_or(Temp) }
	pub fn must_leave(_exe: &Path, _cwd: &Path) -> bool { false }
	pub fn leave() -> Option<PathBuf> { None }
}

pub mod pane_picture {
	use std::path::Path;
	use crate::thumbs::Bgra;

	pub fn handles(_path: &Path) -> bool { false }
	pub fn decode(_path: &Path, _max_side: u32) -> anyhow::Result<Bgra> {
		anyhow::bail!("not implemented on Linux yet")
	}
}

pub mod pe {
	use std::path::Path;

	#[derive(Debug, Clone, Default)]
	pub struct PeInfo {
		pub arch: &'static str,
		pub version: Option<String>,
		pub product: Option<String>,
		pub company: Option<String>,
		pub description: Option<String>,
		pub product_version: Option<String>,
		pub copyright: Option<String>,
		pub original_filename: Option<String>,
		pub language: Option<String>,
		pub trademarks: Option<String>,
		pub internal_name: Option<String>,
	}

	pub fn info(_path: &Path) -> Option<PeInfo> { None }
}

pub mod portable {
	use std::path::{Path, PathBuf};

	pub fn data_dir_for(_exe: &Path, _is_file: &dyn Fn(&Path) -> bool) -> Option<PathBuf> { None }
	pub fn data_dir() -> Option<PathBuf> { None }
	pub fn launcher() -> Option<PathBuf> { None }
	pub fn mark_window(_hwnd: isize, _app_id: &str) {}
}

pub mod props;

pub mod psd_thumb {
	use std::path::Path;
	use crate::thumbs::Bgra;

	pub fn handles(_path: &Path) -> bool { false }
	pub fn thumbnail(_path: &Path, _size: u32) -> Option<Bgra> { None }
}

pub mod recycle {
	use std::path::{Path, PathBuf};

	use fw_core::freedesktop_trash::{Trash, TrashItem};

	#[derive(Debug, Clone)]
	pub struct RecycleItem {
		pub name: String,
		pub original_location: String,
		pub deleted_ms: i64,
		pub size: u64,
		pub parsing_path: String,
		pub is_dir: bool,
	}

	#[derive(Debug, Clone, Default)]
	pub struct Restored {
		pub done: Vec<(PathBuf, PathBuf)>,
		pub gone: usize,
		pub taken: Vec<(PathBuf, PathBuf)>,
	}

	fn trash() -> Option<Trash> {
		Trash::from_env()
	}

	fn parsing_key(path: &Path) -> String {

		if let Some(Text) = path.to_str() {
			return Text.to_string();
		}
		let mut Out = String::from("\0");
		for &B in path.as_os_str().as_encoded_bytes() {
			match B {
				b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => Out.push(B as char),
				_ => Out.push_str(&format!("%{B:02X}")),
			}
		}
		Out

	}

	fn item_of(t: TrashItem) -> RecycleItem {

		let Name = t.original_path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| t.name.clone());
		RecycleItem {
			original_location: t.original_location(),
			name: Name,
			deleted_ms: t.deleted_ms,
			size: t.size,
			parsing_path: parsing_key(&t.trashed_path),
			is_dir: t.is_dir,
		}

	}

	fn in_bin_into(Trash: Option<&Trash>, path: &Path) -> bool {

		let Some(t) = Trash else { return false };
		path.starts_with(t.files_dir()) || path.starts_with(t.info_dir())

	}

	pub struct ShellBin;
	impl ShellBin {
		pub fn new(_keys: &[String]) -> Self { Self }
	}
	impl crate::organize::Recycler for ShellBin {
		fn can_recycle(&self, _path: &Path) -> bool { false }
		fn recycle(&self, _paths: &[PathBuf]) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {
			anyhow::bail!("trash not implemented on Linux yet")
		}
	}
	impl fw_core::recycle_bin::BinBackend for ShellBin {
		fn key(&self, ParsingPath: &str) -> String { ParsingPath.to_string() }
		fn list_keys(&self) -> anyhow::Result<Vec<String>> { list_keys_only() }
		fn delete_keys(&self, Keys: &[String]) -> anyhow::Result<()> { delete_by_keys(Keys) }
	}

	fn list_in(Trash: Option<&Trash>) -> anyhow::Result<Vec<RecycleItem>> {

		let Some(t) = Trash else { return Ok(Vec::new()) };
		Ok(t.list()?.into_iter().map(item_of).collect())

	}

	pub fn list() -> anyhow::Result<Vec<RecycleItem>> {
		list_in(trash().as_ref())
	}

	fn list_keys_only_in(Trash: Option<&Trash>) -> anyhow::Result<Vec<String>> {
		Ok(list_in(Trash)?.into_iter().map(|I| I.parsing_path).collect())
	}

	pub fn list_keys_only() -> anyhow::Result<Vec<String>> {
		list_keys_only_in(trash().as_ref())
	}

	fn attribute_survey_in(Trash: Option<&Trash>) -> anyhow::Result<(usize, usize, usize, usize, usize)> {

		let Items = list_in(Trash)?;
		let Folders = Items.iter().filter(|I| I.is_dir).count();
		Ok((Items.len(), Folders, 0, Folders, 0))

	}

	pub fn attribute_survey() -> anyhow::Result<(usize, usize, usize, usize, usize)> {
		attribute_survey_in(trash().as_ref())
	}

	fn restore_in(Trash: Option<&Trash>, Items: &[RecycleItem]) -> anyhow::Result<()> {

		if Items.is_empty() {
			return Ok(());
		}
		let Some(t) = Trash else { anyhow::bail!("no trash folder") };
		let Known = t.list()?;
		let Wanted: Vec<TrashItem> = Items
			.iter()
			.map(|I| {
				Known
					.iter()
					.find(|K| parsing_key(&K.trashed_path) == I.parsing_path)
					.cloned()
					.ok_or_else(|| anyhow::anyhow!("{} is not in the bin", I.parsing_path))
			})
			.collect::<anyhow::Result<_>>()?;
		for (_, R) in t.restore(&Wanted) {
			if let Err(E) = R {
				return Err(E.into());
			}
		}
		Ok(())

	}

	pub fn restore(Items: &[RecycleItem]) -> anyhow::Result<()> {
		restore_in(trash().as_ref(), Items)
	}

	fn delete_by_keys_in(Trash: Option<&Trash>, Keys: &[String]) -> anyhow::Result<()> {

		anyhow::ensure!(!Keys.is_empty(), "no items to delete");
		let Some(t) = Trash else { anyhow::bail!("no trash folder") };
		let Wanted: Vec<TrashItem> = t
			.list()?
			.into_iter()
			.filter(|K| Keys.iter().any(|Key| parsing_key(&K.trashed_path) == *Key))
			.collect();
		anyhow::ensure!(!Wanted.is_empty(), "no item of the bin has that key");
		t.delete(&Wanted)?;
		Ok(())

	}

	pub fn delete_by_keys(Keys: &[String]) -> anyhow::Result<()> {
		delete_by_keys_in(trash().as_ref(), Keys)
	}

	fn empty_in(Trash: Option<&Trash>) -> anyhow::Result<()> {
		match Trash {
			Some(t) => {
				t.empty()?;
				Ok(())
			}
			None => Ok(()),
		}
	}

	pub fn empty(_confirm: bool) -> anyhow::Result<()> {
		empty_in(trash().as_ref())
	}

	pub fn empty_verified(_confirm: bool) -> fw_core::recycle_bin::EmptyReport {

		struct LinuxTrash;
		impl fw_core::recycle_bin::EmptyBackend for LinuxTrash {
			fn count(&self) -> anyhow::Result<u64> {
				Ok(info_in(trash().as_ref())?.0)
			}
			fn empty(&self) -> anyhow::Result<()> {
				empty_in(trash().as_ref())
			}
		}
		fw_core::recycle_bin::empty_through(&LinuxTrash)

	}

	fn info_in(Trash: Option<&Trash>) -> anyhow::Result<(u64, u64)> {

		let Items = list_in(Trash)?;
		Ok((Items.len() as u64, Items.iter().map(|I| I.size).sum()))

	}

	pub fn info() -> anyhow::Result<(u64, u64)> {
		info_in(trash().as_ref())
	}

	pub fn in_bin(path: &Path) -> bool {
		in_bin_into(trash().as_ref(), path)
	}

	pub fn restore_moved(Pairs: &[(PathBuf, PathBuf)], Cancel: &dyn Fn() -> bool) -> Restored {

		let Trash = fw_core::freedesktop_trash::Trash::from_env();
		restore_moved_into(Trash.as_ref(), Pairs, Cancel)

	}

	fn restore_moved_into(Trash: Option<&fw_core::freedesktop_trash::Trash>, Pairs: &[(PathBuf, PathBuf)], Cancel: &dyn Fn() -> bool) -> Restored {

		let mut Out = Restored::default();
		for (Orig, Bin) in Pairs {
			if Cancel() {
				break;
			}
			if std::fs::symlink_metadata(Bin).is_err() {
				Out.gone += 1;
				continue;
			}
			if std::fs::symlink_metadata(Orig).is_ok() {
				Out.taken.push((Orig.clone(), Bin.clone()));
				continue;
			}
			let R = match Trash {
				Some(t) => t
					.restore(&[fw_core::freedesktop_trash::TrashItem {
						name: Bin.file_name().unwrap_or_default().to_string_lossy().into_owned(),
						original_path: Orig.clone(),
						deletion_date: String::new(),
						deleted_ms: 0,
						size: 0,
						trashed_path: Bin.clone(),
						is_dir: false,
					}])
					.pop()
					.map(|(_, R)| R)
					.unwrap_or_else(|| Err(std::io::Error::other("nothing to restore"))),
				None => crate::fileops::rename_no_replace(Bin, Orig).map(|()| Orig.clone()),
			};
			match R {
				Ok(Dest) => Out.done.push((Dest, Bin.clone())),
				Err(E) => {
					log::warn!("restore {}: {E}", Orig.display());
					Out.taken.push((Orig.clone(), Bin.clone()));
				}
			}
		}
		Out

	}

	pub fn cut(_items: &[RecycleItem]) -> anyhow::Result<()> { Ok(()) }
	pub fn drag_out(_owner: isize, _ui_thread: u32, _keys: &[String]) -> anyhow::Result<crate::dnd::DropEffect> {
		Ok(crate::dnd::DropEffect(0))
	}
	pub fn drop_into(_owner: isize, _dir: &Path, _bin_paths: &[PathBuf]) -> anyhow::Result<()> { Ok(()) }

	#[cfg(test)]
	mod tests {
		use super::*;

		fn scratch(Name: &str) -> PathBuf {

			let D = std::env::temp_dir().join(format!("fw-linux-recycle-{Name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&D);
			std::fs::create_dir_all(&D).unwrap();
			D

		}

		#[test]
		fn the_bin_lists_deletes_and_empties_what_the_trash_holds() {

			let D = scratch("bin-page");
			let Trash = Trash::new(D.join("Trash"));
			let (A, B) = (D.join("a.txt"), D.join("b.txt"));
			std::fs::write(&A, b"aaa").unwrap();
			std::fs::write(&B, b"bb").unwrap();
			let Ad = Trash.trash(std::slice::from_ref(&A)).pop().unwrap().1.unwrap();
			let Bd = Trash.trash(std::slice::from_ref(&B)).pop().unwrap().1.unwrap();

			let Listed = list_in(Some(&Trash)).unwrap();
			assert_eq!(Listed.len(), 2);
			assert!(Listed.iter().any(|I| I.parsing_path == Ad.to_string_lossy()), "the trash path is the item's key");
			let ARow = Listed.iter().find(|I| I.parsing_path == Ad.to_string_lossy()).unwrap();
			assert_eq!(ARow.original_location, D.to_string_lossy());
			assert_eq!(ARow.name, "a.txt", "the name shown is the original one, not the trash entry's");
			assert_eq!(list_keys_only_in(Some(&Trash)).unwrap().len(), 2);
			assert_eq!(attribute_survey_in(Some(&Trash)).unwrap(), (2, 0, 0, 0, 0));
			assert_eq!(info_in(Some(&Trash)).unwrap(), (2, 5));
			assert!(in_bin_into(Some(&Trash), &Ad));
			assert!(!in_bin_into(Some(&Trash), &D));

			delete_by_keys_in(Some(&Trash), &[Ad.to_string_lossy().into_owned()]).unwrap();
			assert!(!Ad.exists(), "the deleted item is gone from the trash");
			assert_eq!(list_in(Some(&Trash)).unwrap().len(), 1);

			empty_in(Some(&Trash)).unwrap();
			assert!(list_in(Some(&Trash)).unwrap().is_empty());
			assert!(!Bd.exists());
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn restoring_from_the_bin_puts_the_item_back() {

			let D = scratch("bin-restore");
			let Trash = Trash::new(D.join("Trash"));
			let F = D.join("notes.txt");
			std::fs::write(&F, b"hello").unwrap();
			Trash.trash(std::slice::from_ref(&F)).pop().unwrap().1.unwrap();
			let Listed = list_in(Some(&Trash)).unwrap();
			restore_in(Some(&Trash), &Listed).unwrap();
			assert_eq!(std::fs::read(&F).unwrap(), b"hello");
			assert!(Trash.list().unwrap().is_empty(), "the record goes with it");
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn deleting_one_case_variant_leaves_the_other() {

			let D = scratch("bin-case");
			let Trash = Trash::new(D.join("Trash"));
			let (Upper, Lower) = (D.join("Report.txt"), D.join("report.txt"));
			std::fs::write(&Upper, b"upper").unwrap();
			std::fs::write(&Lower, b"lower").unwrap();
			Trash.trash(std::slice::from_ref(&Upper)).pop().unwrap().1.unwrap();
			Trash.trash(std::slice::from_ref(&Lower)).pop().unwrap().1.unwrap();

			let Listed = list_in(Some(&Trash)).unwrap();
			assert_eq!(Listed.len(), 2);
			assert_ne!(Listed[0].parsing_path, Listed[1].parsing_path, "case variants keep different keys");
			let Keys = list_keys_only_in(Some(&Trash)).unwrap();
			assert_ne!(Keys[0], Keys[1]);
			let UpperRow = Listed.iter().find(|I| I.name == "Report.txt").unwrap().clone();
			delete_by_keys_in(Some(&Trash), std::slice::from_ref(&UpperRow.parsing_path)).unwrap();
			let Left = list_in(Some(&Trash)).unwrap();
			assert_eq!(Left.len(), 1, "only the asked item went");
			assert_eq!(Left[0].name, "report.txt");
			restore_in(Some(&Trash), &Left).unwrap();
			assert_eq!(std::fs::read(&Lower).unwrap(), b"lower");
			assert!(!Upper.exists());
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_name_that_is_not_utf8_keeps_a_key_of_its_own() {

			use std::os::unix::ffi::OsStrExt;
			let A = Path::new(std::ffi::OsStr::from_bytes(b"/Trash/files/a\xff.txt"));
			let B = Path::new(std::ffi::OsStr::from_bytes(b"/Trash/files/a\xfe.txt"));
			assert_eq!(A.to_string_lossy(), B.to_string_lossy(), "lossy text cannot tell them apart");
			assert_ne!(parsing_key(A), parsing_key(B));
			assert_eq!(parsing_key(Path::new("/Trash/files/Report.txt")), "/Trash/files/Report.txt", "a text path is its own key");

		}

		#[test]
		fn a_key_that_is_not_in_the_bin_is_an_error() {

			let D = scratch("bin-missing");
			let Trash = Trash::new(D.join("Trash"));
			assert!(delete_by_keys_in(Some(&Trash), &["/no/such/item".into()]).is_err());
			assert!(delete_by_keys_in(Some(&Trash), &[]).is_err(), "nothing to delete is not a silent success");
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn no_trash_folder_is_a_quiet_empty_bin() {

			assert!(list_in(None).unwrap().is_empty());
			assert_eq!(info_in(None).unwrap(), (0, 0));
			assert_eq!(attribute_survey_in(None).unwrap(), (0, 0, 0, 0, 0));
			assert!(!in_bin_into(None, Path::new("/x")));
			empty_in(None).unwrap();
			restore_in(None, &[]).unwrap();

		}

		#[test]
		fn undoing_a_delete_puts_the_file_back_and_clears_its_trash_record() {

			let D = scratch("undo");
			let Trash = fw_core::freedesktop_trash::Trash::new(D.join("Trash"));
			let F = D.join("notes.txt");
			std::fs::write(&F, b"hello").unwrap();
			let Dest = Trash.trash(std::slice::from_ref(&F)).pop().unwrap().1.unwrap();
			assert!(!F.exists() && Dest.exists());
			let R = restore_moved_into(Some(&Trash), &[(F.clone(), Dest.clone())], &|| false);
			assert_eq!((R.done.len(), R.gone, R.taken.len()), (1, 0, 0));
			assert_eq!(std::fs::read(&F).unwrap(), b"hello");
			assert!(!Dest.exists());
			assert!(Trash.list().unwrap().is_empty(), "the .trashinfo record goes too");
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_taken_place_is_reported_and_the_trash_entry_kept() {

			let D = scratch("undo-taken");
			let Trash = fw_core::freedesktop_trash::Trash::new(D.join("Trash"));
			let F = D.join("notes.txt");
			std::fs::write(&F, b"old").unwrap();
			let Dest = Trash.trash(std::slice::from_ref(&F)).pop().unwrap().1.unwrap();
			std::fs::write(&F, b"new").unwrap();
			let R = restore_moved_into(Some(&Trash), &[(F.clone(), Dest.clone())], &|| false);
			assert_eq!((R.done.len(), R.taken.len()), (0, 1));
			assert_eq!(std::fs::read(&F).unwrap(), b"new", "the file there is not written over");
			assert_eq!(std::fs::read(&Dest).unwrap(), b"old");
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_missing_trash_entry_is_counted_as_gone() {

			let D = scratch("undo-gone");
			let Gone = D.join("Trash/files/notes.txt");
			let R = restore_moved_into(None, &[(D.join("notes.txt"), Gone)], &|| false);
			assert_eq!((R.done.len(), R.gone, R.taken.len()), (0, 1, 0));
			let _ = std::fs::remove_dir_all(&D);

		}
	}

	#[derive(Debug, Default, Clone, Copy)]
	pub struct Listing {
		pub skipped: usize,
		pub errors: usize,
	}

	pub fn items_by_keys(Keys: &[String]) -> anyhow::Result<Vec<RecycleItem>> {

		let Items = list()?;
		Ok(Items.into_iter().filter(|I| Keys.iter().any(|K| K == &I.parsing_path)).collect())

	}

	pub fn latest_item() -> anyhow::Result<Option<RecycleItem>> {

		let Items = list()?;
		Ok(Items.into_iter().max_by_key(|I| I.deleted_ms))

	}

	pub fn is_full() -> Option<bool> {
		list().ok().map(|V| !V.is_empty())
	}

	pub fn load_records(
		Batch: usize,
		Cancel: &dyn Fn() -> bool,
		OnBatch: &mut dyn FnMut(Vec<RecycleItem>),
	) -> anyhow::Result<Listing> {

		let Items = list()?;
		let step = Batch.max(1);
		for Chunk in Items.chunks(step) {
			if Cancel() {
				break;
			}
			OnBatch(Chunk.to_vec());
		}
		Ok(Listing::default())

	}
}

pub mod rotate {
	pub use crate::rotate_image::{can_rotate, next_orientation, rotate};
}

pub mod runcmd {
	use std::path::{Path, PathBuf};
	use std::time::Duration;
	use fw_core::addrcmd::{self, CommandLine};

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub struct Found {
		pub exe: PathBuf,
		pub args: String,
	}

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub enum Started { Yes, Declined, Pending, Failed(String) }

	pub fn is_program_file(P: &Path) -> bool {

		use std::os::unix::fs::PermissionsExt as _;
		std::fs::metadata(P).is_ok_and(|M| M.is_file() && M.permissions().mode() & 0o111 != 0)

	}

	pub fn search_dirs() -> Vec<PathBuf> {
		dirs_from_path(std::env::var_os("PATH").as_deref())
	}

	fn dirs_from_path(path: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {

		let mut Dirs: Vec<PathBuf> = Vec::new();
		for D in path.map(std::env::split_paths).into_iter().flatten() {
			let D = PathBuf::from(addrcmd::expand_vars(D.to_string_lossy().trim_matches('"'), &|N| std::env::var(N).ok()));
			if !D.as_os_str().is_empty() && !Dirs.contains(&D) {
				Dirs.push(D);
			}
		}
		Dirs

	}

	pub fn find(Readings: &[CommandLine], WorkDir: &Path) -> Option<Found> {
		find_with(Readings, WorkDir, &search_dirs(), &is_program_file)
	}

	pub fn find_with(Readings: &[CommandLine], WorkDir: &Path, Dirs: &[PathBuf], exists: &dyn Fn(&Path) -> bool) -> Option<Found> {

		for R in Readings {
			let Program = addrcmd::expand_vars(R.program.trim(), &|N| std::env::var(N).ok());
			let Program = addrcmd::expand_home(&Program, &std::env::var("HOME").unwrap_or_default()).unwrap_or(Program);
			if Program.is_empty() {
				continue;
			}
			let Hit = if Program.contains('/') {
				let Base = if Path::new(&Program).is_absolute() { PathBuf::from(&Program) } else { WorkDir.join(&Program) };
				exists(&Base).then_some(Base)
			} else {
				Dirs.iter().map(|D| D.join(&Program)).find(|P| exists(P))
			};
			if let Some(Exe) = Hit {
				return Some(Found { exe: Exe, args: R.args.clone() });
			}
		}
		None

	}

	pub fn start(found: &Found, WorkDir: &Path) -> Started {

		let mut Cmd = std::process::Command::new(&found.exe);
		Cmd.args(crate::thumbnails::split_args(&found.args));
		if !WorkDir.as_os_str().is_empty() {
			Cmd.current_dir(WorkDir);
		}
		match Cmd.spawn() {
			Ok(mut Child) => {
				std::thread::spawn(move || {
					let _ = Child.wait();
				});
				Started::Yes
			}
			Err(E) => Started::Failed(E.to_string()),
		}

	}

	pub fn wait_for_start(Rx: &std::sync::mpsc::Receiver<Result<(), (u32, String)>>, Limit: Duration) -> Started {

		use std::sync::mpsc::RecvTimeoutError;
		match Rx.recv_timeout(Limit) {
			Ok(Ok(())) => Started::Yes,
			Ok(Err((_, Message))) => Started::Failed(Message),
			Err(RecvTimeoutError::Timeout) => Started::Pending,
			Err(RecvTimeoutError::Disconnected) => Started::Failed("the thread that starts programs ended without an answer".into()),
		}

	}

	#[cfg(test)]
	mod tests {
		use super::*;

		fn scratch(Name: &str) -> PathBuf {

			let D = std::env::temp_dir().join(format!("fw-runcmd-{Name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&D);
			std::fs::create_dir_all(&D).unwrap();
			D

		}

		fn cl(Program: &str, Args: &str) -> CommandLine {
			CommandLine { program: Program.into(), args: Args.into() }
		}

		fn script(Dir: &Path, Name: &str, Body: &str) -> PathBuf {

			use std::os::unix::fs::PermissionsExt as _;
			let P = Dir.join(Name);
			std::fs::write(&P, Body).unwrap();
			std::fs::set_permissions(&P, std::fs::Permissions::from_mode(0o755)).unwrap();
			P

		}

		#[test]
		fn only_an_executable_file_is_a_program() {

			let D = scratch("prog");
			let P = script(&D, "hello", "#!/bin/sh\nexit 0\n");
			assert!(is_program_file(&P), "an executable file is a program");
			let Plain = D.join("notes.txt");
			std::fs::write(&Plain, b"x").unwrap();
			assert!(!is_program_file(&Plain), "no execute bit");
			assert!(!is_program_file(&D), "a folder is not a program");
			assert!(!is_program_file(&D.join("missing")));
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn the_search_path_is_read_once_per_folder_and_without_empty_entries() {

			use std::ffi::OsStr;
			assert_eq!(dirs_from_path(Some(OsStr::new("/a:/b::/a"))), [PathBuf::from("/a"), PathBuf::from("/b")]);
			assert!(dirs_from_path(None).is_empty());
			let D = scratch("path");
			let Quoted = format!("\"{}\"", D.display());
			assert_eq!(dirs_from_path(Some(OsStr::new(&Quoted))), [D.clone()], "a quoted entry is still a folder");
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_bare_name_is_found_on_the_search_path() {

			let D = scratch("bare");
			let P = script(&D, "mytool", "#!/bin/sh\nexit 0\n");
			let found = find_with(&[cl("mytool", "-x")], Path::new("/"), &[D.clone()], &|C: &Path| C.is_file());
			let found = found.expect("mytool is on the search path");
			assert_eq!(found.exe, P);
			assert_eq!(found.args, "-x");
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_bare_name_is_not_taken_from_the_open_folder() {

			let Work = scratch("work");
			let _ = script(&Work, "planted", "#!/bin/sh\nexit 0\n");
			assert!(find_with(&[cl("planted", "")], &Work, &[], &|c: &Path| c.is_file()).is_none(), "the open folder is not searched");
			let _ = std::fs::remove_dir_all(&Work);

		}

		#[test]
		fn a_relative_program_is_taken_from_the_open_folder() {

			let D = scratch("rel");
			let Sub = D.join("sub");
			std::fs::create_dir_all(&Sub).unwrap();
			let P = script(&Sub, "tool", "#!/bin/sh\nexit 0\n");
			let found = find_with(&[cl("sub/tool", "")], &D, &[], &|C: &Path| C.is_file()).expect("sub/tool is under the open folder");
			assert_eq!(found.exe, P);
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn the_first_reading_that_names_a_program_wins() {

			let D = scratch("first");
			let _ = script(&D, "second", "#!/bin/sh\nexit 0\n");
			let found = find_with(&[cl("missing", ""), cl("second", "z")], Path::new("/"), &[D.clone()], &|C: &Path| C.is_file());
			assert_eq!(found.map(|f| f.args), Some("z".to_string()));
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_started_program_runs_with_its_arguments_in_the_folder() {

			let D = scratch("start");
			let Mark = D.join("mark.txt");
			let P = script(&D, "writer", "#!/bin/sh\nprintf %s \"$1\" > \"$2\"\n");
			let found = Found { exe: P, args: format!("hello \"{}\"", Mark.display()) };
			assert!(matches!(start(&found, &D), Started::Yes));
			let mut Waited = 0;
			while !Mark.exists() && Waited < 5_000 {
				std::thread::sleep(Duration::from_millis(20));
				Waited += 20;
			}
			assert_eq!(std::fs::read_to_string(&Mark).unwrap(), "hello");
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn the_answer_of_the_starting_thread_is_read() {

			let (tx, Rx) = std::sync::mpsc::channel();
			tx.send(Ok(())).unwrap();
			assert!(matches!(wait_for_start(&Rx, Duration::from_secs(1)), Started::Yes));

			let (tx, Rx) = std::sync::mpsc::channel();
			tx.send(Err((1, "no".to_string()))).unwrap();
			assert!(matches!(wait_for_start(&Rx, Duration::from_secs(1)), Started::Failed(m) if m == "no"));

			let (_tx, Rx) = std::sync::mpsc::channel::<Result<(), (u32, String)>>();
			assert!(matches!(wait_for_start(&Rx, Duration::from_millis(10)), Started::Pending));

		}
	}
}

pub mod runfind {
	pub use crate::runcmd::{Found, find, is_program_file, search_dirs};
}

pub mod shell {
	use std::path::{Path, PathBuf};

	pub fn ensure_com() {}
	pub fn mark_ui_thread() {}
	pub fn own_foreground_window() -> isize { 0 }
	pub fn set_open_owner(_hwnd: isize) {}
	pub fn suppress_critical_error_dialogs() {}
	pub fn notify_updated(_dir: &Path) {}
	pub fn note_recent(_path: &Path) {}
	pub fn records_recent(_path: &Path) -> bool { false }
	pub fn set_terminal(_program: &str, _profile: &str, _args: Vec<String>) {}
	pub fn wt_arguments_for(_profile: &str) -> String { String::new() }
	pub fn wt_folder_misplaced(_args: &[String]) -> bool { false }
	pub fn is_windows_terminal(_program: &str) -> bool { false }
	const OPENERS: &[&[&str]] = &[&["xdg-open"], &["gio", "open"]];

	pub fn open(path: &Path) -> anyhow::Result<()> {

		let Opener = OPENERS
			.iter()
			.find(|O| crate::on_path(O[0]))
			.ok_or_else(|| anyhow::anyhow!("nothing opens files here: neither xdg-open nor gio is installed (install xdg-utils)"))?;
		if crate::mpegts::has_shared_extension(path) {
			let (Opener, path) = (*Opener, path.to_path_buf());
			std::thread::spawn(move || {
				if crate::mpegts::is_transport_stream_file(&path) && crate::openwith::open_as("video/mp2t", &path) {
					return;
				}
				if let Err(E) = open_by(Opener, &path) {
					log::warn!("open {}: {E}", path.display());
				}
			});
			return Ok(());
		}
		open_by(Opener, path)

	}
	fn open_by(Opener: &[&str], path: &Path) -> anyhow::Result<()> {

		let Args = Opener[1..].iter().map(std::ffi::OsStr::new).chain(std::iter::once(path.as_os_str()));
		spawn_detached(Path::new(Opener[0]), Args, None)

	}
	pub fn open_with(_path: &Path) -> anyhow::Result<()> { anyhow::bail!("open_with not implemented on Linux yet") }
	pub fn open_with_dialog(_owner: isize, _path: &Path) -> anyhow::Result<()> {
		anyhow::bail!("open_with_dialog not implemented on Linux yet")
	}
	pub fn properties(_path: &Path) -> anyhow::Result<()> { Ok(()) }
	pub fn run_program(Program: &Path, Args: &str, Dir: Option<&Path>) -> anyhow::Result<()> {
		spawn_detached(Program, crate::thumbnails::split_args(Args), Dir)
	}

	pub(crate) fn spawn_detached<I, S>(Program: &Path, Args: I, Dir: Option<&Path>) -> anyhow::Result<()>
	where
		I: IntoIterator<Item = S>,
		S: AsRef<std::ffi::OsStr>,
	{

		use std::os::unix::process::CommandExt as _;
		use std::process::Stdio;
		let mut Cmd = std::process::Command::new(Program);
		Cmd.args(Args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
		if let Some(D) = Dir.filter(|D| !D.as_os_str().is_empty()) {
			Cmd.current_dir(D);
		}
		let mut Child = Cmd.spawn().map_err(|E| anyhow::anyhow!("{}: {E}", Program.display()))?;
		let Name = Program.display().to_string();
		std::thread::spawn(move || {
			if let Ok(Status) = Child.wait()
				&& !Status.success()
			{
				log::warn!("{Name} ended with {Status}");
			}
		});
		Ok(())

	}
	const TERMINALS: &[&str] = &["x-terminal-emulator", "gnome-terminal", "konsole", "xfce4-terminal", "alacritty", "kitty", "wezterm", "foot", "xterm"];

	pub fn terminal_program(Wanted: Option<&str>, installed: &dyn Fn(&str) -> bool) -> Option<String> {

		let Wanted = Wanted.map(str::trim).filter(|W| !W.is_empty());
		if let Some(W) = Wanted
			&& installed(W)
		{
			return Some(W.to_string());
		}
		TERMINALS.iter().find(|t| installed(t)).map(|t| t.to_string())

	}

	pub fn terminal_args(Program: &str, Dir: &Path) -> Vec<String> {

		let D = Dir.to_string_lossy().into_owned();
		match Path::new(Program).file_name().and_then(|N| N.to_str()).unwrap_or(Program) {
			"gnome-terminal" | "xfce4-terminal" => vec!["--working-directory".into(), D],
			"konsole" => vec!["--workdir".into(), D],
			"wezterm" => vec!["start".into(), "--cwd".into(), D],
			"kitty" => vec!["--directory".into(), D],
			"alacritty" => vec!["--working-directory".into(), D],
			"foot" => vec!["--working-directory".into(), D],
			_ => Vec::new(),
		}

	}

	pub fn open_terminal(Dir: &Path) -> anyhow::Result<()> {

		let Wanted = std::env::var("TERMINAL").ok();
		let Installed = |P: &str| if P.contains('/') { Path::new(P).is_file() } else { crate::on_path(P) };
		let Program = terminal_program(Wanted.as_deref(), &Installed).ok_or_else(|| anyhow::anyhow!("no terminal found (set $TERMINAL)"))?;
		let mut Child = std::process::Command::new(&Program)
			.args(terminal_args(&Program, Dir))
			.current_dir(Dir)
			.stdin(std::process::Stdio::null())
			.stdout(std::process::Stdio::null())
			.stderr(std::process::Stdio::null())
			.spawn()
			.map_err(|E| anyhow::anyhow!("{Program}: {E}"))?;
		std::thread::spawn(move || {
			let _ = Child.wait();
		});
		Ok(())

	}
	pub fn open_terminal_admin(_dir: &Path) -> anyhow::Result<()> {
		anyhow::bail!("open_terminal_admin not implemented on Linux yet")
	}
	pub fn resolve_shell_path(_s: &str) -> Option<PathBuf> { None }

	#[cfg(test)]
	mod tests {
		use super::*;
		use std::os::unix::fs::PermissionsExt;

		fn scratch(Name: &str) -> PathBuf {

			let D = std::env::temp_dir().join(format!("fw-shell-{Name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&D);
			std::fs::create_dir_all(&D).unwrap();
			D

		}

		fn recorder(Dir: &Path, Out: &Path) -> PathBuf {

			let P = Dir.join("recorder");
			std::fs::write(&P, format!("#!/bin/sh\n{{ pwd; for a in \"$@\"; do printf '%s\\n' \"$a\"; done; }} > '{0}.part'\nmv '{0}.part' '{0}'\n", Out.display())).unwrap();
			std::fs::set_permissions(&P, std::fs::Permissions::from_mode(0o755)).unwrap();
			P

		}

		fn wait_for(P: &Path) -> String {

			for _ in 0..250 {
				if let Ok(S) = std::fs::read_to_string(P)
					&& S.lines().count() > 1
				{
					return S;
				}
				std::thread::sleep(std::time::Duration::from_millis(20));
			}
			panic!("{} was not written", P.display());

		}

		#[test]
		fn a_program_runs_with_its_quoted_arguments_in_the_folder() {

			let D = scratch("run");
			let Out = D.join("out.txt");
			let Prog = recorder(&D, &Out);
			let Work = D.join("work dir");
			std::fs::create_dir_all(&Work).unwrap();
			run_program(&Prog, r#"one "two words" 'three'"#, Some(&Work)).unwrap();
			let Got = wait_for(&Out);
			let Lines: Vec<&str> = Got.lines().collect();
			assert_eq!(Lines, [Work.to_str().unwrap(), "one", "two words", "three"]);
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_file_with_quotes_in_its_name_reaches_the_program_whole() {

			let D = scratch("openin");
			let Out = D.join("out.txt");
			let Prog = recorder(&D, &Out);
			let File = D.join(r#"a "quoted" name's.txt"#);
			std::fs::write(&File, b"x").unwrap();
			crate::openrules::open_in(Prog.to_str().unwrap(), &File).unwrap();
			let Got = wait_for(&Out);
			let Lines: Vec<&str> = Got.lines().collect();
			assert_eq!(Lines, [D.to_str().unwrap(), File.to_str().unwrap()]);
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_missing_program_is_an_error_at_once() {

			let Failure = run_program(Path::new("/nonexistent/fw-no-such-program"), "", None).unwrap_err();
			assert!(Failure.to_string().contains("fw-no-such-program"), "{Failure}");

		}

		#[test]
		fn the_users_terminal_wins_and_then_the_desktops() {

			let There = |P: &str| ["my-term", "konsole", "xterm"].contains(&P);
			assert_eq!(terminal_program(Some("my-term"), &There).as_deref(), Some("my-term"));
			assert_eq!(terminal_program(Some("gone"), &There).as_deref(), Some("konsole"));
			assert_eq!(terminal_program(Some("  "), &There).as_deref(), Some("konsole"));
			assert_eq!(terminal_program(None, &There).as_deref(), Some("konsole"));
			assert_eq!(terminal_program(None, &|P| P == "xterm" || P == "x-terminal-emulator").as_deref(), Some("x-terminal-emulator"));
			assert_eq!(terminal_program(Some("konsole"), &|_| false), None);

		}

		#[test]
		fn the_folder_is_named_the_way_each_terminal_takes_it() {

			let D = Path::new("/tmp/a folder");
			assert_eq!(terminal_args("gnome-terminal", D), ["--working-directory", "/tmp/a folder"]);
			assert_eq!(terminal_args("/usr/bin/konsole", D), ["--workdir", "/tmp/a folder"]);
			assert_eq!(terminal_args("wezterm", D), ["start", "--cwd", "/tmp/a folder"]);
			assert_eq!(terminal_args("alacritty", D), ["--working-directory", "/tmp/a folder"]);
			assert_eq!(terminal_args("xterm", D), Vec::<String>::new());

		}

		#[test]
		fn open_terminal_starts_it_in_the_folder() {

			let D = scratch("terminal");
			let Dir = D.join("work");
			std::fs::create_dir_all(&Dir).unwrap();
			let Mark = D.join("mark");
			let Script = D.join("gnome-terminal");
			std::fs::write(&Script, format!("#!/bin/sh\nprintf \"%s|%s\\n\" \"$PWD\" \"$*\" > {}\n", Mark.display())).unwrap();
			std::fs::set_permissions(&Script, std::fs::Permissions::from_mode(0o755)).unwrap();
			let Old = std::env::var_os("TERMINAL");
			unsafe { std::env::set_var("TERMINAL", &Script) };
			open_terminal(&Dir).unwrap();
			let mut Text = String::new();
			for _ in 0..200 {
				if let Ok(t) = std::fs::read_to_string(&Mark) {
					Text = t;
					break;
				}
				std::thread::sleep(std::time::Duration::from_millis(10));
			}
			unsafe {
				match Old {
					Some(V) => std::env::set_var("TERMINAL", V),
					None => std::env::remove_var("TERMINAL"),
				}
			}
			let (Pwd, Args) = Text.trim().split_once('|').unwrap();
			assert_eq!(std::fs::canonicalize(Pwd).unwrap(), std::fs::canonicalize(&Dir).unwrap());
			assert_eq!(Args, format!("--working-directory {}", Dir.display()));
			let _ = std::fs::remove_dir_all(&D);

		}
	}

	pub fn is_inalterm(_program: &str) -> bool { false }
	pub fn is_inalterm_selected() -> bool { false }
	pub fn run_elevated(_program: &std::path::Path, _args: &[String], _dir: &std::path::Path) -> anyhow::Result<()> {
		anyhow::bail!("starting a program as administrator is not supported on Linux")
	}
}

pub mod single_instance {
	use std::time::Duration;

	pub enum Role {
		Primary(InstanceGuard),
		Forwarded,
	}

	pub struct InstanceGuard;
	pub struct Presence;

	pub fn session_id() -> u32 { 0 }
	pub fn instance_name() -> String { "foldwick".into() }
	pub fn announce(_what: &str) -> Option<Presence> { Some(Presence) }
	pub fn is_announced(_what: &str) -> bool { false }
	pub fn wait_until_gone(_what: &str) -> bool { true }
	pub fn acquire(_message: &str) -> Role { Role::Primary(InstanceGuard) }

	pub fn acquire_app(App: &str, Message: &str) -> Role {
		match crate::handover::send_line(App, Message, Duration::from_secs(2)) {
			Some(true) => Role::Forwarded,
			_ => {
				crate::handover::bind(App);
				Role::Primary(InstanceGuard)
			}
		}
	}
	pub fn send_to(App: &str, Message: &str) -> bool { crate::handover::send_line(App, Message, Duration::from_secs(2)) == Some(true) }
	pub fn serve(OnMessage: impl Fn(String) + Send + Sync + 'static) { serve_app(&instance_name(), OnMessage) }
	pub fn serve_app(App: &str, OnMessage: impl Fn(String) + Send + Sync + 'static) {
		crate::handover::serve_with(App, &crate::handover::OPEN, move |M, ack| {
			OnMessage(M);
			ack.done();
		});
	}
	pub fn runs_elevated_elsewhere(_app: &str) -> bool { false }
	pub fn elevated_copy_runs() -> bool { false }
	pub fn notice(_title: &str, _text: &str) {}

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn a_line_reaches_the_program_that_serves_it() {

			let App = format!("fw-test-look-{}", std::process::id());
			assert!(!send_to(&App, "x"), "nobody serves it yet");
			assert!(matches!(acquire_app(&App, "first"), Role::Primary(_)));
			let (Tx, Rx) = std::sync::mpsc::channel();
			serve_app(&App, move |M| {
				let _ = Tx.send(M);
			});
			assert!(send_to(&App, "hello"));
			assert_eq!(Rx.recv_timeout(Duration::from_secs(2)).unwrap(), "hello");
			assert!(matches!(acquire_app(&App, "second"), Role::Forwarded));
			assert_eq!(Rx.recv_timeout(Duration::from_secs(2)).unwrap(), "second");
			crate::handover::unbind(&App);

		}

		#[test]
		fn waiting_for_a_process_lasts_until_it_ends() {

			let mut Child = std::process::Command::new("sleep").arg("0.3").spawn().unwrap();
			let Began = std::time::Instant::now();
			assert!(wait_for_process(Child.id()));
			assert!(Began.elapsed() >= Duration::from_millis(250), "returned after {:?}", Began.elapsed());
			let _ = Child.wait();
			assert!(!wait_for_process(Child.id()));

		}
	}

	pub fn wait_for_process(Pid: u32) -> bool {

		let Ok(Pid) = libc::pid_t::try_from(Pid) else { return false };
		let Fd = unsafe { libc::syscall(libc::SYS_pidfd_open, Pid, 0) };
		if Fd >= 0 {
			let Fd = Fd as libc::c_int;
			let mut P = libc::pollfd { fd: Fd, events: libc::POLLIN, revents: 0 };
			while unsafe { libc::poll(&mut P, 1, -1) } < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {}
			unsafe { libc::close(Fd) };
			return true;
		}
		if unsafe { libc::kill(Pid, 0) } != 0 {
			return false;
		}
		while unsafe { libc::kill(Pid, 0) } == 0 {
			std::thread::sleep(Duration::from_millis(500));
		}
		true

	}
}

pub mod sta {
	pub fn run(F: impl FnOnce(isize) + Send + 'static) { std::thread::spawn(move || F(0)); }
	pub fn run_drag(F: impl FnOnce(isize) + Send + 'static) { std::thread::spawn(move || F(0)); }
	pub fn run_preview(F: impl FnOnce(isize) + Send + 'static) { std::thread::spawn(move || F(0)); }
	pub fn run_clipboard(F: impl FnOnce(isize) + Send + 'static) { std::thread::spawn(move || F(0)); }
	pub fn run_menu(F: impl FnOnce(isize) + Send + 'static) { std::thread::spawn(move || F(0)); }
	pub fn call<R: Send + 'static>(Limit: std::time::Duration, F: impl FnOnce() -> R + Send + 'static) -> Option<R> {

		let (Tx, Rx) = std::sync::mpsc::channel();
		std::thread::spawn(move || { let _ = Tx.send(F()); });
		Rx.recv_timeout(Limit).ok()

	}
}

pub mod thumbs {
	use std::path::{Path, PathBuf};
	use std::sync::Arc;
	use std::time::Duration;

	#[derive(Clone)]
	pub struct Bgra {
		pub width: u32,
		pub height: u32,
		pub data: Vec<u8>,
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Kind { Icon, Thumbnail, ThumbnailOnly, Cloud }

	pub fn has_provider(Ext: &str) -> bool { crate::thumbnails::has_provider(Ext) }
	pub fn is_transport_stream_file(path: &Path) -> bool { crate::mpegts::is_transport_stream_file(path) }
	pub fn stand_in(_is_dir: bool, _ext: &str) -> PathBuf { PathBuf::new() }
	pub fn keep_gdiplus_alive() {}
	static REFRESHED: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, u32>>> = std::sync::Mutex::new(None);
	static REFRESH_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	thread_local! {
		static REFRESH_GEN_CACHE: std::cell::RefCell<(u64, PathBuf, u32)> = const { std::cell::RefCell::new((0, PathBuf::new(), 0)) };
	}

	pub fn refresh_pictures_of(Dir: &Path) {

		let mut Map = REFRESHED.lock().unwrap_or_else(|E| E.into_inner());
		let entry = Map.get_or_insert_with(std::collections::HashMap::new).entry(Dir.to_path_buf()).or_insert(0);
		*entry = entry.wrapping_add(1).max(1);
		REFRESH_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Release);

	}

	pub fn refresh_generation(Dir: &Path) -> u32 {

		let Epoch = REFRESH_EPOCH.load(std::sync::atomic::Ordering::Acquire);
		if Epoch == 0 {
			return 0;
		}
		if let Ok(Some(Cached)) = REFRESH_GEN_CACHE.try_with(|Cell| {
			let C = Cell.borrow();
			(C.0 == Epoch && C.1.as_path() == Dir).then_some(C.2)
		}) {
			return Cached;
		}
		let (Generation, SnapEpoch) = {
			let Map = REFRESHED.lock().unwrap_or_else(|E| E.into_inner());
			let Snap = REFRESH_EPOCH.load(std::sync::atomic::Ordering::Acquire);
			let Generation = Map.as_ref().and_then(|M| M.get(Dir).copied()).unwrap_or(0);
			(Generation, Snap)
		};
		let _ = REFRESH_GEN_CACHE.try_with(|Cell| {
			let mut C = Cell.borrow_mut();
			C.0 = SnapEpoch;
			C.1.clear();
			C.1.push(Dir);
			C.2 = Generation;
		});
		Generation

	}
	pub fn has_own_picture(_name: &str) -> bool { false }
	pub fn folder_has_own_icon(_attrs: u32) -> bool { false }
	pub fn has_unique_icon(_ext: &str) -> bool { false }
	pub fn picture_only(path: &Path, Size: u32) -> Option<Bgra> { crate::thumbnails::thumbnail(path, Size) }
	pub fn get_image(path: &Path, Size: u32, Kind: Kind) -> anyhow::Result<Bgra> {

		if Kind == Kind::Icon {
			anyhow::bail!("no file icons from the system on Linux");
		}
		crate::thumbnails::thumbnail(path, Size).ok_or_else(|| anyhow::anyhow!("no thumbnail"))

	}

	#[derive(Clone)]
	pub struct Request {
		pub key: u64,
		pub path: PathBuf,
		pub size: u32,
		pub kind: Kind,
		pub urgent: bool,
		pub fit: Option<u32>,
		pub keep_icon: bool,
		pub plain_folder: bool,
	}

	impl Request {
		pub fn new(Key: u64, path: PathBuf, Size: u32, Kind: Kind) -> Self {
			Self { key: Key, path, size: Size, kind: Kind, urgent: false, fit: None, keep_icon: false, plain_folder: false }
		}
	}

	pub struct Response {
		pub key: u64,
		pub image: Option<Arc<Bgra>>,
		pub dropped: bool,
		pub waited: Duration,
		pub took: Duration,
		pub urgent: bool,
	}

	type Queue = Arc<(parking_lot::Mutex<Vec<(Request, std::time::Instant)>>, parking_lot::Condvar)>;

	pub struct ThumbPool {
		queue: Queue,
		on_done: Arc<dyn Fn(Response) + Send + Sync>,
	}

	impl ThumbPool {
		pub fn with_priority(Workers: usize, _foreground: bool, OnDone: impl Fn(Response) + Send + Sync + 'static) -> Self {
			Self::new(Workers, OnDone)
		}
		pub fn new(Workers: usize, OnDone: impl Fn(Response) + Send + Sync + 'static) -> Self {

			let Queue: Queue = Arc::new(Default::default());
			let OnDone: Arc<dyn Fn(Response) + Send + Sync> = Arc::new(OnDone);
			for I in 0..Workers.max(1) {
				let (Queue, OnDone) = (Queue.clone(), OnDone.clone());
				let _ = std::thread::Builder::new().name(format!("fw-thumb-{I}")).spawn(move || {
					unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
					loop {
						let (Req, Queued) = {
							let mut Q = Queue.0.lock();
							loop {
								if let Some(I) = Q.iter().rposition(|(R, _)| R.urgent) {
									break Q.remove(I);
								}
								if let Some(X) = Q.pop() {
									break X;
								}
								Queue.1.wait(&mut Q);
							}
						};
						let Started = std::time::Instant::now();
						let Image = get_image(&Req.path, Req.fit.unwrap_or(Req.size), Req.kind).ok().map(Arc::new);
						OnDone(Response { key: Req.key, image: Image, dropped: false, waited: Started - Queued, took: Started.elapsed(), urgent: Req.urgent });
					}
				});
			}
			Self { queue: Queue, on_done: OnDone }

		}
		pub fn request(&self, Req: Request) {

			let mut Q = self.queue.0.lock();
			let Dropped: Vec<(Request, std::time::Instant)> = if Q.len() >= 512usize { Q.drain(0..512usize / 2).collect() } else { Vec::new() };
			Q.push((Req, std::time::Instant::now()));
			drop(Q);
			self.queue.1.notify_one();
			for (D, At) in Dropped {
				(self.on_done)(Response { key: D.key, image: None, dropped: true, waited: At.elapsed(), took: Duration::ZERO, urgent: D.urgent });
			}

		}
		pub fn clear(&self) { self.queue.0.lock().clear(); }
	}

	#[cfg(test)]
	mod tests {
		use super::*;

		#[test]
		fn the_pool_answers_every_request() {

			let D = std::env::temp_dir().join(format!("fw-thumbpool-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&D);
			std::fs::create_dir_all(&D).unwrap();
			let P = D.join("a.txt-not-a-picture");
			std::fs::write(&P, b"x").unwrap();
			let (Tx, Rx) = std::sync::mpsc::channel();
			let Tx = parking_lot::Mutex::new(Tx);
			let Pool = ThumbPool::new(2, move |R| {
				let _ = Tx.lock().send(R.key);
			});
			for K in 0..5 {
				Pool.request(Request::new(K, P.clone(), 96, Kind::Thumbnail));
			}
			let mut Got: Vec<u64> = (0..5).map(|_| Rx.recv_timeout(Duration::from_secs(5)).unwrap()).collect();
			Got.sort();
			assert_eq!(Got, vec![0, 1, 2, 3, 4]);
			let _ = std::fs::remove_dir_all(&D);

		}
	}
}

pub mod toast_post {
	use std::io::{BufRead, BufReader};
	use std::process::{Command, Stdio};

	pub struct Button {
		pub label: String,
		pub argument: String,
	}

	pub struct Toast<'a> {
		pub tag: &'a str,
		pub title: &'a str,
		pub lines: &'a [&'a str],
		pub launch: &'a str,
		pub buttons: &'a [Button],
		pub stays: bool,
	}

	static SHOWN: parking_lot::Mutex<Vec<(String, u32)>> = parking_lot::Mutex::new(Vec::new());

	pub fn available() -> bool { crate::on_path("notify-send") }

	pub fn show(_app_id: &str, Toast: &Toast<'_>, OnActivate: impl Fn(String) + Send + Sync + 'static) -> anyhow::Result<()> {

		let mut Cmd = Command::new("notify-send");
		Cmd.args(["--app-name=foldwick", "--icon=foldwick", "--print-id"]);
		Cmd.arg(if Toast.stays { "--expire-time=0" } else { "--expire-time=8000" });
		if let Some(Id) = id_of(Toast.tag) {
			Cmd.arg(format!("--replace-id={Id}"));
		}
		let mut Arguments = Vec::new();
		if !Toast.launch.is_empty() {
			Cmd.arg("--action=default=Open");
			Arguments.push(("default".to_string(), Toast.launch.to_string()));
		}
		for (I, B) in Toast.buttons.iter().enumerate() {
			Cmd.arg(format!("--action=b{I}={}", B.label));
			Arguments.push((format!("b{I}"), B.argument.clone()));
		}
		Cmd.arg(Toast.title).arg(Toast.lines.join("\n"));
		let mut Child = Cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
		let Out = Child.stdout.take().ok_or_else(|| anyhow::anyhow!("notify-send: no output"))?;
		let Tag = Toast.tag.to_string();
		std::thread::spawn(move || {
			let mut Lines = BufReader::new(Out).lines();
			if let Some(Ok(Id)) = Lines.next()
				&& let Ok(Id) = Id.trim().parse::<u32>()
			{
				let mut Shown = SHOWN.lock();
				Shown.retain(|(t, _)| *t != Tag);
				Shown.push((Tag.clone(), Id));
			}
			let Chosen = Lines.next().and_then(Result::ok);
			let _ = Child.wait();
			SHOWN.lock().retain(|(t, _)| *t != Tag);
			if let Some(Argument) = Chosen.and_then(|C| Arguments.into_iter().find(|(N, _)| *N == C.trim()).map(|(_, A)| A)) {
				OnActivate(Argument);
			}
		});
		Ok(())

	}

	fn id_of(Tag: &str) -> Option<u32> { SHOWN.lock().iter().find(|(t, _)| t == Tag).map(|(_, Id)| *Id) }

	pub fn remove(_app_id: &str, Tag: &str) {

		let Some(Id) = id_of(Tag) else { return };
		let _ = Command::new("gdbus")
			.args([
				"call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path", "/org/freedesktop/Notifications",
				"--method", "org.freedesktop.Notifications.CloseNotification",
			])
			.arg(Id.to_string())
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.spawn();

	}
}

pub mod tree_watch {
	use std::path::{Path, PathBuf};
	use std::time::Duration;

	pub struct TreeWatch;
	#[derive(Debug, Clone, Default)]
	pub struct TreeChanges {
		pub paths: Vec<PathBuf>,
		pub rescan: bool,
	}

	pub fn watch_tree(_dir: &Path, _debounce: Duration, _on_change: impl Fn(TreeChanges) + Send + Sync + 'static) -> anyhow::Result<TreeWatch> {
		Ok(TreeWatch)
	}
}

pub mod volume {
	use std::path::{Path, PathBuf};

	#[derive(Debug, Clone, Default)]
	pub struct VolumeInfo {
		pub root: PathBuf,
		pub label: String,
		pub filesystem: String,
		pub serial: u32,
		pub total: u64,
		pub free: u64,
		pub drive_type: String,
	}

	impl VolumeInfo {
		pub fn serial_string(&self) -> String { format!("{:08X}", self.serial) }
	}

	pub fn drive_type_name(_t: u32) -> &'static str { "Fixed" }
	pub fn volume_info(Root: &Path) -> anyhow::Result<VolumeInfo> {

		let V = crate::devices::scan().into_iter().filter(|V| V.mount.as_ref().is_some_and(|M| Root.starts_with(M))).max_by_key(|V| V.mount.as_ref().map_or(0, |M| M.as_os_str().len()));
		let (Free, Total) = crate::devices::free_and_total(Root).unwrap_or((0, 0));
		let Serial = V.as_ref().map_or(0, |V| u32::from_str_radix(&V.uuid.replace('-', "").chars().take(8).collect::<String>(), 16).unwrap_or(0));
		let DriveType = match &V { Some(V) if V.network => "Network", Some(V) if V.removable => "Removable", _ => "Fixed" };
		Ok(VolumeInfo { root: Root.to_path_buf(), label: V.as_ref().map(|V| V.label.clone()).unwrap_or_default(), filesystem: V.map(|V| V.fs).unwrap_or_default(), serial: Serial, total: Total, free: Free, drive_type: DriveType.into() })

	}
	pub fn set_label(_root: &Path, _label: &str) -> std::io::Result<()> { Ok(()) }
	pub fn bitlocker_state(_letter: char) -> Option<u32> { None }
	pub fn bitlocker_locked(_letter: char) -> bool { false }
	pub fn bitlocker_unlock_prompt(_letter: char) -> std::io::Result<()> { Ok(()) }
	pub fn removable_drives() -> Vec<(char, String)> {
		crate::drives::list_drives().into_iter().filter(|D| D.kind == crate::drives::DriveKind::Removable).map(|D| (D.letter, D.display_name())).collect()
	}
	pub fn eject(DriveLetter: char) -> anyhow::Result<()> { crate::devices::eject(DriveLetter) }
}

pub mod watch {
	use std::path::Path;
	use std::time::Duration;

	pub struct DirWatch(#[allow(dead_code)] crate::inotify::Watch);
	#[derive(Debug, Clone, Default)]
	pub struct Changes {
		pub names: Vec<String>,
		pub rescan: bool,
	}

	pub fn watch_dir(Dir: &Path, Debounce: Duration, OnChange: impl Fn() + Send + Sync + 'static) -> anyhow::Result<DirWatch> {
		Ok(DirWatch(crate::inotify::watch(Dir, Debounce, move |_| OnChange())?))
	}
	pub fn watch_dir_tree(Dir: &Path, Debounce: Duration, OnChange: impl Fn() + Send + Sync + 'static) -> anyhow::Result<DirWatch> {
		watch_dir(Dir, Debounce, OnChange)
	}
	pub fn watch_dir_changes(Dir: &Path, Debounce: Duration, OnChange: impl Fn(Changes) + Send + Sync + 'static) -> anyhow::Result<DirWatch> {
		Ok(DirWatch(crate::inotify::watch(Dir, Debounce, move |B| OnChange(Changes { names: B.names, rescan: B.rescan }))?))
	}
}

pub mod wide {
	use std::ffi::OsStr;
	use std::path::Path;

	pub fn wide<S: AsRef<OsStr>>(S: S) -> Vec<u16> {
		S.as_ref().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect()
	}
	pub fn long_names(Paths: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
		Paths.to_vec()
	}
	pub fn from_wide(Buf: &[u16]) -> String {

		let End = Buf.iter().position(|&C| C == 0).unwrap_or(Buf.len());
		String::from_utf16_lossy(&Buf[..End])

	}
	pub fn long_path(P: &Path) -> Vec<u16> { wide(P) }
	pub fn shell_name<S: AsRef<OsStr>>(S: S) -> Vec<u16> { wide(S) }
}

pub mod window {
	pub fn hide(_hwnd: isize) {}
	pub fn close_pending(_hwnd: isize) -> bool { false }
	pub fn set_topmost(_hwnd: isize, _on: bool) -> anyhow::Result<()> { Ok(()) }
	pub fn is_topmost(_hwnd: isize) -> bool { false }
	pub fn app_in_front() -> bool { true }
	pub fn rect(_hwnd: isize) -> Option<([i32; 4], bool)> { None }
	pub fn place(_hwnd: isize, _r: [i32; 4]) {}
	pub fn place_quietly(_hwnd: isize, _r: [i32; 4]) {}
	pub fn other_window_at_cursor(_own: isize) -> bool { false }
	pub fn root_window_at(_own: isize, _x: i32, _y: i32) -> Option<(isize, (i32, i32))> { None }
	pub fn is_minimized(_hwnd: isize) -> bool { false }
	pub fn maximize(_hwnd: isize) {}
	pub fn set_min_size(_hwnd: isize, _size: Option<(u16, u16)>) {}
	pub fn set_app_id(_id: &str) {}
	pub fn set_rounded_no_border(_hwnd: isize) {}
	pub fn set_no_transitions(_hwnd: isize) {}
	pub fn set_border_color(_hwnd: isize, _colorref: u32) {}
	pub fn set_dark_mode(_hwnd: isize, _dark: bool) {}
	pub fn answer_no_activate(_hwnd: isize) {}
	pub fn set_system_corners(_hwnd: isize) {}
	pub fn set_small_corners(_hwnd: isize) {}
	pub fn set_round_corners(_hwnd: isize) {}
	pub fn set_owner(_hwnd: isize, _owner: isize) {}
	pub fn raise_above_owner(_hwnd: isize) {}
	pub fn owner_chain_topmost(_hwnd: isize) -> bool { false }
	pub fn enable(_hwnd: isize) {}
	pub fn hand_foreground(_owner: isize) {}
	pub fn bring_to_front(_hwnd: isize) {}
	pub fn bring_to_front_quietly(_hwnd: isize) {}
	pub fn is_foreground(_hwnd: isize) -> bool { true }
	pub fn screen_color(_hwnd: isize, _x: i32, _y0: i32, _y1: i32) -> Option<[u8; 3]> { None }
	pub fn describe(_hwnd: isize) -> String { String::new() }
	pub fn owner_of(_hwnd: isize) -> isize { 0 }
	pub fn is_above(_a: isize, _b: isize) -> Option<bool> { None }
	pub fn exists(_hwnd: isize) -> bool { false }
	pub fn foreground() -> isize { 0 }
	pub fn set_cloaked(_hwnd: isize, _cloaked: bool) {}
	pub fn set_click_through(_hwnd: isize) {}
	pub fn rect_of(_hwnd: isize) -> Option<[i32; 4]> { None }
	pub fn look_active(_hwnd: isize) {}
	pub fn reveal_workspace(_hwnd: isize) {}
	pub fn scale_at_screen(_x: i32, _y: i32) -> f32 { 1.0 }
	pub fn raise_no_activate(_hwnd: isize) {}
	pub fn root_window_at_screen_excluding(_x: i32, _y: i32, _skip: isize) -> isize { 0 }
}
