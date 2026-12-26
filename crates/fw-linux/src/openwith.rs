use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::ctxmenu::ShellIcon;

#[derive(Clone)]
pub struct App {
	pub name: String,
	pub id: String,
	pub icon_location: String,
	pub icon_index: i32,
	pub icon: Option<ShellIcon>,
}

pub fn handlers(Ext: &str) -> Vec<App> {

	let Dirs = Dirs::from_env();
	apps_for(Ext, &Dirs)
		.into_iter()
		.map(|E| {
			let Icon = find_icon(&E.icon, &Dirs.data);
			App { name: E.name, id: E.id, icon_location: E.icon, icon_index: 0, icon: Icon }
		})
		.collect()

}

pub fn other_apps(Ext: &str) -> Vec<App> {

	let Dirs = Dirs::from_env();
	let Offered: Vec<String> = apps_for(Ext, &Dirs).into_iter().map(|E| E.name).collect();
	others(&Offered, all_apps(&Dirs))
		.into_iter()
		.map(|E| {
			let Icon = find_icon(&E.icon, &Dirs.data);
			App { name: E.name, id: E.id, icon_location: E.icon, icon_index: 0, icon: Icon }
		})
		.collect()

}

fn others(Offered: &[String], All: Vec<Entry>) -> Vec<Entry> {

	let mut Out: Vec<Entry> = All.into_iter().filter(|E| !E.no_display && takes_files(&E.exec) && !Offered.contains(&E.name)).collect();
	Out.sort_by_key(|E| E.name.to_lowercase());
	Out.dedup_by(|A, B| A.name == B.name);
	Out

}

fn takes_files(Exec: &str) -> bool {
	split_exec(Exec).iter().any(|W| ["%f", "%F", "%u", "%U"].iter().any(|C| W.contains(C)))
}

fn all_apps(Dirs: &Dirs) -> Vec<Entry> {

	let Lang = std::env::var("LC_ALL").or_else(|_| std::env::var("LC_MESSAGES")).or_else(|_| std::env::var("LANG")).unwrap_or_default();
	let mut Seen: Vec<String> = Vec::new();
	let mut Out = Vec::new();
	for D in &Dirs.data {
		let Apps = D.join("applications");
		let mut Stack = vec![Apps.clone()];
		while let Some(Dir) = Stack.pop() {
			let Ok(Rd) = std::fs::read_dir(&Dir) else { continue };
			for E in Rd.flatten() {
				let path = E.path();
				if E.file_type().is_ok_and(|T| T.is_dir()) {
					Stack.push(path);
					continue;
				}
				if path.extension().is_none_or(|X| X != "desktop") {
					continue;
				}
				let Ok(Rel) = path.strip_prefix(&Apps) else { continue };
				let Id = Rel.to_string_lossy().replace('/', "-");
				if Seen.contains(&Id) {
					continue;
				}
				Seen.push(Id.clone());
				if let Ok(Text) = std::fs::read_to_string(&path)
					&& let Some(Entry) = parse_entry(&Id, &path, &Text, &Lang)
				{
					Out.push(Entry);
				}
			}
		}
	}
	Out

}

pub fn ext_for_items(Items: &[PathBuf]) -> Option<String> {

	let Ext = |P: &Path| P.extension().map(|E| format!(".{}", E.to_string_lossy()));
	let First = Ext(Items.first()?)?;
	Items.iter().all(|P| Ext(P).is_some_and(|E| E.to_lowercase() == First.to_lowercase())).then_some(First)

}

pub fn invoke(Ext: &str, Id: &str, Items: &[PathBuf]) -> anyhow::Result<()> {

	let Dirs = Dirs::from_env();
	let Entry = apps_for(Ext, &Dirs)
		.into_iter()
		.find(|E| E.id == Id)
		.or_else(|| all_apps(&Dirs).into_iter().find(|E| E.id == Id))
		.ok_or_else(|| anyhow::anyhow!("no program {Id:?} for {Ext}"))?;
	let Dir = Items.first().and_then(|P| P.parent()).map(Path::to_path_buf);
	for Argv in command_lines(&Entry, Items) {
		let (Program, Args) = Argv.split_first().ok_or_else(|| anyhow::anyhow!("{}: empty Exec line", Entry.id))?;
		crate::shell::spawn_detached(Path::new(Program), Args, Dir.as_deref())?;
	}
	Ok(())

}

pub fn text_editor_name() -> Option<String> {
	text_editor_in(&Dirs::from_env()).map(|E| E.name)
}

pub fn open_in_text_editor(Items: &[PathBuf]) -> anyhow::Result<()> {

	let Entry = text_editor_in(&Dirs::from_env()).ok_or_else(|| anyhow::anyhow!("no program for plain text"))?;
	let OneEach = !(Entry.exec.contains("%F") || Entry.exec.contains("%U"));
	let Items = if OneEach { &Items[..Items.len().min(20)] } else { Items };
	invoke(".txt", &Entry.id, Items)

}

fn text_editor_in(Dirs: &Dirs) -> Option<Entry> {
	apps_for(".txt", Dirs).into_iter().next()
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Dirs {
	pub config: Vec<PathBuf>,
	pub data: Vec<PathBuf>,
}

impl Dirs {
	fn from_env() -> Dirs {

		let Home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
		let Var = |Name: &str| std::env::var_os(Name).filter(|V| !V.is_empty());
		let List = |Name: &str, Default: &str| -> Vec<PathBuf> {
			let V = Var(Name).unwrap_or_else(|| Default.into());
			std::env::split_paths(&V).filter(|P| P.is_absolute()).collect()
		};
		let mut Config = vec![Var("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| Home.join(".config"))];
		Config.extend(List("XDG_CONFIG_DIRS", "/etc/xdg"));
		let mut Data = vec![Var("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| Home.join(".local/share"))];
		Data.extend(List("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
		Dirs { config: Config, data: Data }

	}
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
	pub id: String,
	pub path: PathBuf,
	pub name: String,
	pub exec: String,
	pub icon: String,
	pub no_display: bool,
}

pub(crate) fn apps_for(Ext: &str, Dirs: &Dirs) -> Vec<Entry> {

	let Ext = Ext.trim_start_matches('.');
	if Ext.is_empty() {
		return Vec::new();
	}
	let Some(Mime) = mime_of(Ext, &Dirs.data) else { return Vec::new() };
	apps_for_mime(&Mime, Dirs)

}

pub(crate) fn open_as(Mime: &str, path: &Path) -> bool {

	let Dirs = Dirs::from_env();
	let Some(Entry) = apps_for_mime(Mime, &Dirs).into_iter().next() else { return false };
	let Dir = path.parent();
	command_lines(&Entry, std::slice::from_ref(&path.to_path_buf()))
		.iter()
		.all(|Argv| Argv.split_first().is_some_and(|(Program, Args)| crate::shell::spawn_detached(Path::new(Program), Args, Dir).is_ok()))

}

fn apps_for_mime(Mime: &str, Dirs: &Dirs) -> Vec<Entry> {

	let Types = with_parents(Mime, &Dirs.data);
	let Lists = MimeApps::read(Dirs);
	let Lang = std::env::var("LC_ALL").or_else(|_| std::env::var("LC_MESSAGES")).or_else(|_| std::env::var("LANG")).unwrap_or_default();

	let mut Ids: Vec<String> = Vec::new();
	let Push = |Id: &str, Ids: &mut Vec<String>| {
		if !Ids.iter().any(|I| I == Id) {
			Ids.push(Id.to_string());
		}
	};
	for T in &Types {
		for Id in Lists.default.get(T).into_iter().flatten() {
			Push(Id, &mut Ids);
		}
	}
	for T in &Types {
		for Id in Lists.added.get(T).into_iter().flatten() {
			Push(Id, &mut Ids);
		}
	}
	for T in &Types {
		for Id in cached_ids(T, &Dirs.data) {
			Push(&Id, &mut Ids);
		}
	}
	let Removed = |Id: &str| Types.iter().any(|T| Lists.removed.get(T).is_some_and(|R| R.iter().any(|X| X == Id)));
	let mut Out: Vec<Entry> = Vec::new();
	for Id in Ids {
		if Removed(&Id) {
			continue;
		}
		if let Some(E) = find_entry(&Id, &Dirs.data, &Lang)
			&& !Out.iter().any(|O| O.name == E.name)
		{
			Out.push(E);
		}
	}
	Out

}

fn mime_of(Ext: &str, Data: &[PathBuf]) -> Option<String> {

	let Want = format!("*.{Ext}");
	let mut Best: Option<((u32, bool), String)> = None;
	for D in Data {
		let Ok(Text) = std::fs::read_to_string(D.join("mime/globs2")) else { continue };
		for Line in Text.lines().filter(|L| !L.starts_with('#')) {
			let mut Parts = Line.splitn(4, ':');
			let (Some(Weight), Some(Mime), Some(Glob)) = (Parts.next(), Parts.next(), Parts.next()) else { continue };
			let CaseSensitive = Parts.next().is_some_and(|F| F.split(',').any(|F| F == "cs"));
			let Hit = if CaseSensitive { Glob == Want } else { Glob.eq_ignore_ascii_case(&Want) };
			let Rank = (Weight.parse::<u32>().unwrap_or(50), CaseSensitive);
			if Hit && Best.as_ref().is_none_or(|(R, _)| Rank > *R) {
				Best = Some((Rank, Mime.to_string()));
			}
		}
	}
	Best.map(|(_, M)| M)

}

fn with_parents(Mime: &str, Data: &[PathBuf]) -> Vec<String> {

	let mut Parents: HashMap<String, Vec<String>> = HashMap::new();
	for D in Data {
		let Ok(Text) = std::fs::read_to_string(D.join("mime/subclasses")) else { continue };
		for Line in Text.lines() {
			if let Some((Child, Parent)) = Line.split_once(' ') {
				Parents.entry(Child.to_string()).or_default().push(Parent.to_string());
			}
		}
	}
	let mut Out = vec![Mime.to_string()];
	let mut I = 0;
	while I < Out.len() && Out.len() < 16 {
		for P in Parents.get(&Out[I]).cloned().unwrap_or_default() {
			if !Out.contains(&P) {
				Out.push(P);
			}
		}
		I += 1;
	}
	if Mime.starts_with("text/") && !Out.iter().any(|T| T == "text/plain") {
		Out.push("text/plain".into());
	}
	Out

}

#[derive(Debug, Default)]
pub(crate) struct MimeApps {
	pub default: HashMap<String, Vec<String>>,
	pub added: HashMap<String, Vec<String>>,
	pub removed: HashMap<String, Vec<String>>,
}

impl MimeApps {
	fn read(Dirs: &Dirs) -> MimeApps {

		let Desktops: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().split(':').filter(|D| !D.is_empty()).map(str::to_lowercase).collect();
		let mut Files: Vec<PathBuf> = Vec::new();
		for D in &Dirs.config {
			Files.extend(Desktops.iter().map(|De| D.join(format!("{De}-mimeapps.list"))));
			Files.push(D.join("mimeapps.list"));
		}
		for D in &Dirs.data {
			let Apps = D.join("applications");
			Files.extend(Desktops.iter().map(|De| Apps.join(format!("{De}-mimeapps.list"))));
			Files.push(Apps.join("mimeapps.list"));
			Files.push(Apps.join("defaults.list"));
		}
		let mut Out = MimeApps::default();
		for F in Files {
			if let Ok(Text) = std::fs::read_to_string(&F) {
				Out.merge(&Text);
			}
		}
		Out

	}

	pub(crate) fn merge(&mut self, Text: &str) {

		let mut Section = "";
		for Line in Text.lines().map(str::trim) {
			if Line.starts_with('[') {
				Section = Line;
				continue;
			}
			let Some((Mime, Ids)) = Line.split_once('=') else { continue };
			let Ids = Ids.split(';').map(str::trim).filter(|I| !I.is_empty()).map(String::from);
			let List = match Section {
				"[Default Applications]" => &mut self.default,
				"[Added Associations]" => &mut self.added,
				"[Removed Associations]" => &mut self.removed,
				_ => continue,
			};
			let Have = List.entry(Mime.trim().to_string()).or_default();
			for Id in Ids {
				if !Have.contains(&Id) {
					Have.push(Id);
				}
			}
		}

	}
}

fn cached_ids(Mime: &str, Data: &[PathBuf]) -> Vec<String> {

	let mut Out = Vec::new();
	for D in Data {
		let Ok(Text) = std::fs::read_to_string(D.join("applications/mimeinfo.cache")) else { continue };
		for Line in Text.lines() {
			if let Some((M, Ids)) = Line.split_once('=')
				&& M == Mime
			{
				Out.extend(Ids.split(';').filter(|I| !I.is_empty()).map(String::from));
			}
		}
	}
	Out

}

fn find_entry(Id: &str, Data: &[PathBuf], Lang: &str) -> Option<Entry> {

	for D in Data {
		let Apps = D.join("applications");
		let mut Candidates = vec![Apps.join(Id)];
		if Id.contains('-') {
			Candidates.push(Apps.join(Id.replacen('-', "/", 1)));
		}
		for P in Candidates {
			if let Ok(Text) = std::fs::read_to_string(&P) {
				return parse_entry(Id, &P, &Text, Lang);
			}
		}
	}
	None

}

pub(crate) fn parse_entry(Id: &str, path: &Path, Text: &str, Lang: &str) -> Option<Entry> {

	let mut InMain = false;
	let mut Keys: HashMap<String, String> = HashMap::new();
	for Line in Text.lines().map(str::trim) {
		if Line.starts_with('[') {
			InMain = Line == "[Desktop Entry]";
			continue;
		}
		if !InMain || Line.starts_with('#') {
			continue;
		}
		if let Some((K, V)) = Line.split_once('=') {
			Keys.entry(K.trim().to_string()).or_insert_with(|| V.trim().to_string());
		}
	}
	let Yes = |K: &str| Keys.get(K).is_some_and(|V| V == "true");
	if Yes("Hidden") || Keys.get("Type").is_some_and(|T| T != "Application") {
		return None;
	}
	let Exec = Keys.get("Exec").filter(|E| !E.is_empty())?.clone();
	if let Some(T) = Keys.get("TryExec").filter(|T| !T.is_empty())
		&& !(if T.contains('/') { Path::new(T).is_file() } else { crate::on_path(T) })
	{
		return None;
	}
	let Code = Lang.split(['.', '@']).next().unwrap_or("");
	let Short = Code.split('_').next().unwrap_or("");
	let Name = [format!("Name[{Code}]"), format!("Name[{Short}]"), "Name".to_string()]
		.iter()
		.filter(|K| K.as_str() != "Name[]")
		.find_map(|K| Keys.get(K).filter(|V| !V.is_empty()).cloned())?;
	Some(Entry { id: Id.to_string(), path: path.to_path_buf(), name: Name, exec: Exec, icon: Keys.get("Icon").cloned().unwrap_or_default(), no_display: Yes("NoDisplay") })

}

pub(crate) fn command_lines(Entry: &Entry, Items: &[PathBuf]) -> Vec<Vec<String>> {

	let Words = split_exec(&Entry.exec);
	let TakesList = Words.iter().any(|W| W == "%F" || W == "%U");
	let TakesOne = Words.iter().any(|W| W.contains("%f") || W.contains("%u"));
	let Build = |Files: &[PathBuf]| -> Vec<String> {
		let mut Out = Vec::new();
		let mut Placed = false;
		for W in &Words {
			match W.as_str() {
				"%F" | "%U" => {
					Out.extend(Files.iter().map(|F| F.to_string_lossy().into_owned()));
					Placed = true;
				}
				"%i" => {
					if !Entry.icon.is_empty() {
						Out.push("--icon".into());
						Out.push(Entry.icon.clone());
					}
				}
				_ => {
					let mut S = String::new();
					let mut Chars = W.chars().peekable();
					while let Some(C) = Chars.next() {
						if C != '%' {
							S.push(C);
							continue;
						}
						match Chars.next() {
							Some('%') => S.push('%'),
							Some('f') | Some('u') => {
								if let Some(F) = Files.first() {
									S.push_str(&F.to_string_lossy());
								}
								Placed = true;
							}
							Some('c') => S.push_str(&Entry.name),
							Some('k') => S.push_str(&Entry.path.to_string_lossy()),
							_ => {}
						}
					}
					if !S.is_empty() || !W.contains('%') {
						Out.push(S);
					}
				}
			}
		}
		if !Placed {
			Out.extend(Files.iter().map(|F| F.to_string_lossy().into_owned()));
		}
		Out
	};
	if TakesList || !TakesOne || Items.len() <= 1 {
		vec![Build(Items)]
	} else {
		Items.iter().map(|I| Build(std::slice::from_ref(I))).collect()
	}

}

pub(crate) fn split_exec(Exec: &str) -> Vec<String> {

	let mut Out = Vec::new();
	let mut Cur = String::new();
	let mut Quoted = false;
	let mut Any = false;
	let mut Chars = Exec.chars();
	while let Some(C) = Chars.next() {
		match C {
			'"' => {
				Quoted = !Quoted;
				Any = true;
			}
			'\\' if Quoted => {
				if let Some(N) = Chars.next() {
					Cur.push(N);
				}
			}
			C if C.is_whitespace() && !Quoted => {
				if Any || !Cur.is_empty() {
					Out.push(std::mem::take(&mut Cur));
					Any = false;
				}
			}
			C => Cur.push(C),
		}
	}
	if Any || !Cur.is_empty() {
		Out.push(Cur);
	}
	Out

}

fn find_icon(Icon: &str, Data: &[PathBuf]) -> Option<ShellIcon> {

	if Icon.is_empty() {
		return None;
	}
	let mut Candidates: Vec<PathBuf> = Vec::new();
	if Icon.starts_with('/') {
		Candidates.push(PathBuf::from(Icon));
	} else {
		for Size in ["32x32", "48x48", "24x24", "64x64", "128x128", "256x256"] {
			Candidates.extend(Data.iter().map(|D| D.join(format!("icons/hicolor/{Size}/apps/{Icon}.png"))));
		}
		Candidates.extend(Data.iter().map(|D| D.join(format!("pixmaps/{Icon}.png"))));
	}
	let path = Candidates.into_iter().find(|P| P.extension().is_some_and(|E| E == "png") && P.is_file())?;
	let Img = image::open(&path).ok()?.resize(32, 32, image::imageops::FilterType::Triangle).to_rgba8();
	let (Width, Height) = Img.dimensions();
	let mut Bgra = Img.into_raw();
	for Px in Bgra.chunks_exact_mut(4) {
		Px.swap(0, 2);
	}
	Some(ShellIcon { width: Width, height: Height, bgra: Bgra, monochrome: false })

}

#[cfg(test)]
mod tests {
	use super::*;

	fn scratch(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-openwith-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn entry(Exec: &str) -> Entry {
		Entry { id: "t.desktop".into(), path: "/usr/share/applications/t.desktop".into(), name: "Tool".into(), exec: Exec.into(), icon: "tool".into(), no_display: false }
	}

	fn files(Names: &[&str]) -> Vec<PathBuf> {
		Names.iter().map(PathBuf::from).collect()
	}

	#[test]
	fn exec_words_keep_their_quotes_together() {

		assert_eq!(split_exec(r#"env "A B" tool %f"#), ["env", "A B", "tool", "%f"]);
		assert_eq!(split_exec(r#"sh -c "echo \"hi\" \$HOME""#), ["sh", "-c", r#"echo "hi" $HOME"#]);
		assert_eq!(split_exec(r#"a "" b"#), ["a", "", "b"]);

	}

	#[test]
	fn a_list_code_takes_every_file_in_one_command() {

		let Lines = command_lines(&entry("tool --new %F"), &files(&["/a b.txt", "/c.txt"]));
		assert_eq!(Lines, [vec!["tool", "--new", "/a b.txt", "/c.txt"]]);

	}

	#[test]
	fn a_single_file_code_starts_one_command_per_file() {

		let Lines = command_lines(&entry("tool %u"), &files(&["/a.txt", "/b.txt"]));
		assert_eq!(Lines, [vec!["tool", "/a.txt"], vec!["tool", "/b.txt"]]);

	}

	#[test]
	fn the_other_codes_are_filled_or_dropped() {

		let Lines = command_lines(&entry("tool %i --title=%c %k %d %% %f"), &files(&["/a.txt"]));
		assert_eq!(Lines, [vec!["tool", "--icon", "tool", "--title=Tool", "/usr/share/applications/t.desktop", "%", "/a.txt"]]);

	}

	#[test]
	fn a_command_without_a_file_code_gets_the_files_at_its_end() {

		let Lines = command_lines(&entry("tool --open"), &files(&["/a.txt", "/b.txt"]));
		assert_eq!(Lines, [vec!["tool", "--open", "/a.txt", "/b.txt"]]);

	}

	#[test]
	fn hidden_and_non_applications_are_not_offered_and_the_name_follows_the_language() {

		let P = Path::new("/x.desktop");
		let Text = "[Desktop Entry]\nType=Application\nName=Text Editor\nName[ru]=Текстовый редактор\nExec=ed %f\n[Desktop Action new]\nName=New\nExec=other\n";
		let E = parse_entry("x.desktop", P, Text, "ru_RU.UTF-8").unwrap();
		assert_eq!((E.name.as_str(), E.exec.as_str()), ("Текстовый редактор", "ed %f"));
		assert_eq!(parse_entry("x.desktop", P, Text, "de_DE.UTF-8").unwrap().name, "Text Editor");
		assert!(parse_entry("x.desktop", P, "[Desktop Entry]\nType=Application\nName=A\nExec=a\nHidden=true\n", "").is_none());
		assert!(parse_entry("x.desktop", P, "[Desktop Entry]\nType=Link\nName=A\nURL=http://x\n", "").is_none());
		assert!(parse_entry("x.desktop", P, "[Desktop Entry]\nType=Application\nName=A\nExec=a\nTryExec=/nonexistent/fw-tool\n", "").is_none());

	}

	#[test]
	fn the_default_comes_first_then_the_added_then_the_rest_and_removed_ones_go() {

		let Root = scratch("order");
		let (Cfg, Data) = (Root.join("config"), Root.join("data"));
		let Apps = Data.join("applications");
		std::fs::create_dir_all(Data.join("mime")).unwrap();
		std::fs::create_dir_all(&Apps).unwrap();
		std::fs::create_dir_all(&Cfg).unwrap();
		std::fs::write(Data.join("mime/globs2"), "50:text/plain:*.txt\n50:text/x-rust:*.rs\n").unwrap();
		std::fs::write(Data.join("mime/subclasses"), "text/x-rust text/plain\n").unwrap();
		for (Id, Name) in [("ed.desktop", "Editor"), ("view.desktop", "Viewer"), ("ide.desktop", "IDE"), ("gone.desktop", "Gone"), ("pad.desktop", "Pad")] {
			std::fs::write(Apps.join(Id), format!("[Desktop Entry]\nType=Application\nName={Name}\nExec={Id} %f\n")).unwrap();
		}
		std::fs::write(Apps.join("mimeinfo.cache"), "[MIME Cache]\ntext/plain=view.desktop;gone.desktop;pad.desktop;\ntext/x-rust=ide.desktop;\n").unwrap();
		std::fs::write(Cfg.join("mimeapps.list"), "[Default Applications]\ntext/x-rust=ed.desktop\n[Added Associations]\ntext/plain=pad.desktop;\n[Removed Associations]\ntext/plain=gone.desktop;\n").unwrap();
		let Dirs = Dirs { config: vec![Cfg], data: vec![Data] };
		let Names: Vec<String> = apps_for(".RS", &Dirs).into_iter().map(|E| E.name).collect();
		assert_eq!(Names, ["Editor", "Pad", "IDE", "Viewer"]);
		assert!(apps_for(".unknown", &Dirs).is_empty());
		assert_eq!(text_editor_in(&Dirs).map(|E| E.name).as_deref(), Some("Pad"));
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn the_heaviest_glob_names_the_type_and_case_counts_only_when_asked() {

		let Root = scratch("glob");
		std::fs::create_dir_all(Root.join("mime")).unwrap();
		std::fs::write(Root.join("mime/globs2"), "#comment\n40:text/x-generic:*.c\n50:text/x-csrc:*.c\n50:text/x-c++src:*.C:cs\n").unwrap();
		assert_eq!(mime_of("c", std::slice::from_ref(&Root)).as_deref(), Some("text/x-csrc"));
		assert_eq!(mime_of("C", std::slice::from_ref(&Root)).as_deref(), Some("text/x-c++src"));
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_case_sensitive_extension_keeps_its_case_on_the_way_to_the_programs() {

		let Root = scratch("case-ext");
		let Data = Root.join("data");
		let Apps = Data.join("applications");
		std::fs::create_dir_all(Data.join("mime")).unwrap();
		std::fs::create_dir_all(&Apps).unwrap();
		std::fs::write(Data.join("mime/globs2"), "50:text/x-csrc:*.c\n50:text/x-c++src:*.C:cs\n").unwrap();
		for (Id, Name) in [("c.desktop", "C Tool"), ("cpp.desktop", "C++ Tool")] {
			std::fs::write(Apps.join(Id), format!("[Desktop Entry]\nType=Application\nName={Name}\nExec={Id} %f\n")).unwrap();
		}
		std::fs::write(Apps.join("mimeinfo.cache"), "[MIME Cache]\ntext/x-csrc=c.desktop;\ntext/x-c++src=cpp.desktop;\n").unwrap();
		let Dirs = Dirs { config: vec![], data: vec![Data] };
		let Offered = |File: &str| {
			let Ext = ext_for_items(&files(&[File])).unwrap();
			apps_for(&Ext, &Dirs).into_iter().map(|E| E.name).collect::<Vec<_>>()
		};
		assert_eq!(Offered("/x/main.C"), ["C++ Tool"]);
		assert_eq!(Offered("/x/main.c"), ["C Tool"]);
		assert_eq!(ext_for_items(&files(&["/x/a.JPG", "/x/b.jpg"])).as_deref(), Some(".JPG"));
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn another_app_is_any_listed_program_that_opens_files_but_the_offered_ones() {

		let Root = scratch("others");
		let Apps = Root.join("applications");
		std::fs::create_dir_all(Apps.join("sub")).unwrap();
		let W = |P: &str, Body: &str| std::fs::write(Apps.join(P), format!("[Desktop Entry]\nType=Application\n{Body}\n")).unwrap();
		W("ed.desktop", "Name=Editor\nExec=ed %f");
		W("paint.desktop", "Name=paint\nExec=paint %U");
		W("sub/viewer.desktop", "Name=Viewer\nExec=viewer %F");
		W("clock.desktop", "Name=Clock\nExec=clock");
		W("helper.desktop", "Name=Helper\nExec=helper %f\nNoDisplay=true");
		let Dirs = Dirs { config: vec![], data: vec![Root.clone()] };
		let All = all_apps(&Dirs);
		assert!(All.iter().any(|E| E.id == "sub-viewer.desktop"), "a program in a subfolder has the folder in its id");
		let Names: Vec<String> = others(&["Editor".to_string()], All).into_iter().map(|E| E.name).collect();
		assert_eq!(Names, ["paint", "Viewer"]);
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_program_starts_with_the_file() {

		let Root = scratch("invoke");
		let Out = Root.join("out.txt");
		let Script = Root.join("tool.sh");
		std::fs::write(&Script, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", Out.display())).unwrap();
		use std::os::unix::fs::PermissionsExt as _;
		std::fs::set_permissions(&Script, std::fs::Permissions::from_mode(0o755)).unwrap();
		let E = Entry { exec: format!("{} --x %f", Script.display()), ..entry("") };
		let File = Root.join("a b.txt");
		for Argv in command_lines(&E, std::slice::from_ref(&File)) {
			let (P, A) = Argv.split_first().unwrap();
			crate::shell::spawn_detached(Path::new(P), A, None).unwrap();
		}
		for _ in 0..250 {
			if std::fs::read_to_string(&Out).is_ok_and(|S| S.lines().count() == 2) {
				break;
			}
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		assert_eq!(std::fs::read_to_string(&Out).unwrap(), format!("--x\n{}\n", File.display()));
		let _ = std::fs::remove_dir_all(&Root);

	}
}
