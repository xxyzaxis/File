use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MANIFEST_URL: &str = "";

#[derive(Clone, Debug, Deserialize)]
pub struct Manifest {
	pub addons: Vec<AddonInfo>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AddonInfo {
	pub id: String,
	pub name: String,
	pub version: String,
	pub license: String,
	pub source: String,
	#[serde(default)]
	pub files: std::collections::HashMap<String, FileRef>,
	#[serde(default)]
	pub extension: Option<FileRef>,
	#[serde(default)]
	pub experimental: bool,
	#[serde(default)]
	pub by: Option<String>,
	#[serde(default)]
	pub author: Option<String>,
	#[serde(default)]
	pub icon: Option<String>,
	#[serde(default)]
	pub summary: Option<String>,
	#[serde(default)]
	pub description: Option<String>,
	#[serde(default)]
	pub usage: Option<String>,
	#[serde(default)]
	pub screenshots: Vec<String>,
	#[serde(default)]
	pub uninstall: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
	Foldwick,
	Community,
}

impl Maker {
	pub fn parse(By: Option<&str>) -> Maker {
		match By {
			Some(B) if B.trim().eq_ignore_ascii_case("community") => Maker::Community,
			_ => Maker::Foldwick,
		}
	}
}

#[derive(Clone, Debug, Deserialize)]
pub struct FileRef {
	pub url: String,
	pub sha256: String,
	#[serde(default)]
	pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Installed {
	pub version: String,
	pub exe: String,
}

pub fn arch() -> &'static str {
	if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" }
}

impl AddonInfo {
	pub fn maker(&self) -> Maker {
		Maker::parse(self.by.as_deref())
	}

	pub fn file(&self) -> Option<&FileRef> {
		self.files.get(arch())
	}

	pub fn systems(&self) -> Vec<System> {

		let mut Out: Vec<System> = Vec::new();
		for Key in self.files.keys() {
			let Sys = if Key.starts_with("macos") {
				System::MacOs
			} else if Key.starts_with("linux") {
				System::Linux
			} else {
				System::Windows
			};
			if !Out.contains(&Sys) {
				Out.push(Sys);
			}
		}
		Out.sort();
		Out

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum System {
	Windows,
	MacOs,
	Linux,
}

impl System {
	pub fn name(self) -> &'static str {
		match self {
			System::Windows => "Windows",
			System::MacOs => "macOS",
			System::Linux => "Linux",
		}
	}
}

pub fn root() -> Option<PathBuf> {

	let Base = crate::settings::local_data_dir()?;
	Some(root_for(&Base, keeps_own_folder()))

}

fn root_for(Base: &Path, OwnFolder: bool) -> PathBuf {

	if OwnFolder {
		return Base.join("addons");
	}
	match (Base.parent(), Base.file_name()) {
		(Some(Parent), Some(Name)) => Parent.join(format!("{}-addons", Name.to_string_lossy())),
		_ => Base.join("addons"),
	}

}

fn keeps_own_folder() -> bool {
	std::env::var_os("FOLDWICK_CONFIG_DIR").is_some_and(|D| !D.is_empty()) || fw_win::portable::data_dir().is_some()
}

fn old_root() -> Option<PathBuf> {
	crate::settings::local_data_dir().map(|D| D.join("addons"))
}

const INSTALLED: &str = "installed.json";

const CURRENT: &str = "current";

fn point_current(Dir: &Path, Version: &str) {

	let (Link, Target) = (Dir.join(CURRENT), Dir.join(Version));
	if Version.eq_ignore_ascii_case(CURRENT) || std::fs::read_link(&Link).is_ok_and(|T| T == Target) {
		return;
	}
	#[cfg(windows)]
	if let Err(E) = fw_win::junction::point(&Link, &Target) {
		log::warn!("add-ons: {} does not lead to {Version}: {E}", Link.display());
	}

}

pub fn sync_current() {

	if keeps_own_folder() {
		return;
	}
	let Some(Entries) = root().and_then(|R| std::fs::read_dir(R).ok()) else { return };
	for Id in Entries.flatten().map(|E| E.file_name().to_string_lossy().into_owned()) {
		if let (Some(I), Some(Dir)) = (installed(&Id), dir_of(&Id)) {
			point_current(&Dir, &I.version);
		}
	}

}

fn steady_program(Id: &str) -> Option<PathBuf> {
	Some(dir_of(Id)?.join(CURRENT).join(installed(Id)?.exe))
}

const IN_START: [(&str, &str); 3] = [
	("inalterm", "inalterm"),
	("hypertask", "HyperTask"),
	("rustywallpaper", "RustyWallpaper"),
];

fn start_menu_dir() -> Option<PathBuf> {
	std::env::var_os("APPDATA").map(|D| PathBuf::from(D).join(r"Microsoft\Windows\Start Menu\Programs")).filter(|D| D.is_dir())
}

fn in_our_folders(Target: &Path) -> bool {
	[root(), old_root()].into_iter().flatten().any(|R| Target.starts_with(R))
}

fn start_entry_action(Existing: Option<&Path>, Program: Option<&Path>, Create: bool, Ours: impl Fn(&Path) -> bool) -> Option<bool> {
	match (Existing, Program) {
		(Some(E), _) if !Ours(E) => None,
		(Some(E), Some(P)) if E == P => None,
		(Some(_), Some(_)) => Some(true),
		(None, Some(_)) => Create.then_some(true),
		(Some(_), None) => Some(false),
		(None, None) => None,
	}
}

fn desktop_link(Id: &str) -> Option<PathBuf> {

	let (_, Name) = IN_START.iter().find(|(I, _)| *I == Id)?;
	Some(dirs::desktop_dir()?.join(format!("{Name}.lnk")))

}

pub fn can_add_desktop_link(Id: &str) -> bool {
	!keeps_own_folder() && installed(Id).is_some() && desktop_link(Id).is_some_and(|L| !L.exists())
}

pub fn add_desktop_link(Id: &str) -> Result<(), String> {

	let Link = desktop_link(Id).ok_or("no desktop shortcut for this add-on")?;
	let Exe = program(Id).ok_or("the add-on is not installed")?;
	fw_win::shortcut::create(&Link, &Exe).map_err(|E| E.to_string())

}

pub fn sync_start_entries() {
	if let Some(S) = crate::settings::Settings::load_readonly() {
		sync_start_entries_with(S.addons_in_start);
	}
}

pub fn sync_start_entries_with(InStart: bool) {

	if keeps_own_folder() {
		return;
	}
	let Start = start_menu_dir();
	for (Id, Name) in IN_START {
		let program = program(Id);
		let Steady = steady_program(Id);
		let Places = [Start.as_ref().map(|D| (D.join(format!("{Name}.lnk")), true)), desktop_link(Id).map(|L| (L, false))];
		for (Link, Create) in Places.into_iter().flatten() {
			let Existing = Link.is_file().then(|| fw_win::shortcut::resolve(&Link).map(|I| I.target).unwrap_or_default());
			if Existing.is_some() && Existing == Steady {
				continue;
			}
			let Wanted = program.as_deref().filter(|_| InStart || !Create);
			match start_entry_action(Existing.as_deref(), Wanted, Create, in_our_folders) {
				Some(true) => {
					if let Some(P) = &program
						&& let Err(E) = fw_win::shortcut::create(&Link, P)
					{
						log::warn!("add-on {Id}: {} was not written: {E}", Link.display());
					}
				}
				Some(false) => {
					let _ = std::fs::remove_file(&Link);
				}
				None => {}
			}
		}
	}

}

pub(crate) fn dir_of(Id: &str) -> Option<PathBuf> {

	if Id.is_empty() || !Id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
		return None;
	}
	let New = root()?.join(Id);
	if !New.join(INSTALLED).is_file()
		&& let Some(Old) = old_root().map(|R| R.join(Id)).filter(|O| *O != New && O.join(INSTALLED).is_file())
	{
		return Some(Old);
	}
	Some(New)

}

pub fn move_out_of_the_app_folder() -> Vec<String> {

	let (Some(Old), Some(New)) = (old_root(), root()) else { return Vec::new() };
	if Old == New || !Old.is_dir() {
		return Vec::new();
	}
	let Moved = move_addons(&Old, &New);
	if !New.join("logos").exists() {
		let _ = std::fs::rename(Old.join("logos"), New.join("logos"));
	}
	if !Moved.is_empty() {
		log::info!("add-ons: moved out of foldwick's own folder to {}: {}", New.display(), Moved.join(", "));
		CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	}
	Moved

}

fn move_addons(Old: &Path, New: &Path) -> Vec<String> {

	let mut Moved = Vec::new();
	let Ok(Rd) = std::fs::read_dir(Old) else { return Moved };
	for E in Rd.flatten() {
		let From = E.path();
		let Id = E.file_name().to_string_lossy().into_owned();
		if !From.join(INSTALLED).is_file() || New.join(&Id).join(INSTALLED).is_file() {
			continue;
		}
		let To = New.join(&Id);
		if std::fs::create_dir_all(&To).is_err() {
			continue;
		}
		let Parts: Vec<_> = std::fs::read_dir(&From)
			.map(|R| R.flatten().map(|P| P.file_name()).filter(|N| N != INSTALLED && N != "extension").collect())
			.unwrap_or_default();
		let mut Done = Vec::new();
		let mut Whole = true;
		for Name in Parts {
			if std::fs::rename(From.join(&Name), To.join(&Name)).is_ok() {
				Done.push(Name);
			} else {
				Whole = false;
				break;
			}
		}
		if !Whole || std::fs::rename(From.join(INSTALLED), To.join(INSTALLED)).is_err() {
			for Name in Done {
				let _ = std::fs::rename(To.join(&Name), From.join(&Name));
			}
			let _ = std::fs::remove_dir(&To);
			log::info!("add-ons: {Id} is in use, it stays in foldwick's own folder until a later start");
			continue;
		}
		let _ = std::fs::remove_dir(&From);
		Moved.push(Id);
	}
	let _ = std::fs::remove_dir(Old);
	Moved

}

pub(crate) fn valid_version(V: &str) -> bool {
	!V.is_empty()
		&& V.len() <= 64
		&& V.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
		&& V.split('.').all(|Part| !Part.is_empty())
}

fn program_file(Dir: &Path, Id: &str, Exe: &str) -> bool {

	if Exe.contains(['/', '\\', ':']) {
		return false;
	}
	let path = Dir.join(Exe);
	if Id == "hyperdrive" {
		return Exe.eq_ignore_ascii_case("rclone.exe") && path.metadata().is_ok_and(|M| M.is_file() && M.len() > 0);
	}
	path.is_file()

}

pub fn installed(Id: &str) -> Option<Installed> {

	let D = dir_of(Id)?;
	let I: Installed = serde_json::from_slice(&std::fs::read(D.join(INSTALLED)).ok()?).ok()?;
	(valid_version(&I.version) && program_file(&D.join(&I.version), Id, &I.exe)).then_some(I)

}

pub fn any_installed() -> bool {
	[root(), old_root()].into_iter().flatten().any(|R| holds_an_addon(&R))
}

fn holds_an_addon(Root: &Path) -> bool {
	std::fs::read_dir(Root).is_ok_and(|D| D.flatten().any(|E| E.path().join(INSTALLED).is_file()))
}

pub fn extension_dir(Id: &str) -> Option<PathBuf> {

	if let Some(Old) = old_root().map(|R| R.join(Id).join("extension")).filter(|D| D.join("manifest.json").is_file())
		&& dir_of(Id).is_some()
	{
		return Some(Old);
	}
	dir_of(Id).map(|D| D.join("extension"))

}

fn extension_version_in(Dir: &Path) -> Option<String> {

	let Manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(Dir.join("extension").join("manifest.json")).ok()?).ok()?;
	Manifest.get("version")?.as_str().map(str::to_string)

}

pub fn extension_version(Id: &str) -> Option<String> {
	extension_version_in(extension_dir(Id)?.parent()?)
}

fn replace_extension(
	Staging: &Path,
	Target: &Path,
	mut Rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {

	let Backup = Target.with_file_name(".extension.old");
	if Backup.exists() {
		if Target.exists() {
			return Err(format!("{} already exists; refusing to replace the current extension", Backup.display()));
		}
		Rename(&Backup, Target).map_err(|E| format!("could not restore {}: {E}", Backup.display()))?;
	}
	let HadTarget = Target.exists();
	if HadTarget {
		Rename(Target, &Backup).map_err(|E| format!("{}: {E}", Target.display()))?;
	}
	if let Err(E) = Rename(Staging, Target) {
		if HadTarget {
			return match Rename(&Backup, Target) {
				Ok(()) => Err(E.to_string()),
				Err(Restore) => Err(format!("install failed ({E}); restoring {} also failed ({Restore})", Backup.display())),
			};
		}
		return Err(E.to_string());
	}
	if HadTarget {
		let _ = std::fs::remove_dir_all(Backup);
	}
	Ok(())

}

fn unpack_extension(Dir: &Path, File: &FileRef, Cancelled: &dyn Fn() -> bool) -> Result<PathBuf, String> {

	std::fs::create_dir_all(Dir).map_err(|E| E.to_string())?;
	let Zip = Dir.join(".extension.zip");
	let Sha = match download(&File.url, &Zip, File.size, &|_| {}, Cancelled) {
		Ok(S) => S,
		Err(E) => {
			let _ = std::fs::remove_file(&Zip);
			return Err(E);
		}
	};
	if !Sha.eq_ignore_ascii_case(File.sha256.trim()) {
		let _ = std::fs::remove_file(&Zip);
		return Err("the download is not the file the list names (its SHA-256 differs): it was not unpacked".into());
	}
	let Staging = Dir.join(".extension.tmp");
	let _ = std::fs::remove_dir_all(&Staging);
	let Unpacked = fw_archive::extract(&Zip, &Staging, &mut |_| {}, Cancelled);
	let _ = std::fs::remove_file(&Zip);
	if let Err(E) = Unpacked {
		let _ = std::fs::remove_dir_all(&Staging);
		return Err(E.to_string());
	}
	if !Staging.join("manifest.json").is_file() {
		let _ = std::fs::remove_dir_all(&Staging);
		return Err("manifest.json is not at the top of the extension's zip".into());
	}
	let Target = Dir.join("extension");
	if let Err(E) = replace_extension(&Staging, &Target, |From, To| std::fs::rename(From, To)) {
		let _ = std::fs::remove_dir_all(&Staging);
		return Err(E);
	}
	Ok(Target)

}

pub fn install_extension(Info: &AddonInfo, Cancelled: &dyn Fn() -> bool) -> Result<PathBuf, String> {

	let File = Info.extension.as_ref().ok_or_else(|| format!("{} has no browser extension in the list", Info.name))?;
	let Ext = extension_dir(&Info.id).ok_or("no folder for add-ons")?;
	let Dir = Ext.parent().ok_or("no folder for add-ons")?;
	unpack_extension(Dir, File, Cancelled)

}

pub fn program(Id: &str) -> Option<PathBuf> {

	let I = installed(Id)?;
	Some(dir_of(Id)?.join(&I.version).join(&I.exe))

}

pub fn newer(A: &str, B: &str) -> bool {

	let Parts = |V: &str| -> Vec<u64> { V.trim_start_matches('v').split(['.', '-']).take(3).map(|P| P.parse().unwrap_or(0)).collect() };
	Parts(A) > Parts(B)

}

const BODY_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

fn agent_with(BodyLimit: std::time::Duration, Url: &str) -> ureq::Agent {

	let mut Config = ureq::Agent::config_builder()
		.https_only(Url.starts_with("https://"))
		.timeout_connect(Some(std::time::Duration::from_secs(15)))
		.timeout_recv_body(Some(BodyLimit))
		.http_status_as_error(false)
		.tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build());
	if let Some(proxy) = proxy() {
		Config = Config.proxy(Some(proxy));
	}
	Config.build().into()

}

fn proxy() -> Option<ureq::Proxy> {

	if let Some(FromEnv) = ureq::Proxy::try_from_env() {
		return Some(FromEnv);
	}
	#[cfg(windows)]
	{
		windows_proxy().and_then(|Server| ureq::Proxy::new(&Server).ok())
	}
	#[cfg(not(windows))]
	{
		None
	}

}

#[cfg(windows)]
fn windows_proxy() -> Option<String> {

	let Key = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings").ok()?;
	if Key.get_u32("ProxyEnable").ok()? == 0 {
		return None;
	}
	proxy_url(&Key.get_string("ProxyServer").ok()?)

}

#[cfg(any(windows, test))]
fn proxy_url(Server: &str) -> Option<String> {

	for Part in Server.split(';') {
		let (Protocol, Address) = match Part.trim().split_once('=') {
			Some((P, A)) => (P.trim().to_ascii_lowercase(), A.trim()),
			None => ("http".to_string(), Part.trim()),
		};
		let Scheme = match Protocol.as_str() {
			"http" | "https" => "http",
			"socks" | "socks5" => "socks5",
			_ => continue,
		};
		if !Address.is_empty() {
			return Some(format!("{Scheme}://{Address}"));
		}
	}
	None

}

pub fn fetch_manifest() -> Result<Manifest, String> {

	let From = std::env::var("FOLDWICK_ADDONS_MANIFEST").ok().filter(|S| !S.is_empty()).unwrap_or_else(|| MANIFEST_URL.to_string());
	if From.is_empty() {
		return Err("no add-on list is set".into());
	}
	serde_json::from_slice(&read_source(&From)?).map_err(|E| E.to_string())

}

pub(crate) fn read_source(From: &str) -> Result<Vec<u8>, String> {
	read_source_max(From, 1 << 20)
}

pub(crate) fn read_source_max(From: &str, Max: u64) -> Result<Vec<u8>, String> {
	if From.starts_with("http://") || From.starts_with("https://") {
		let Resp = agent_with(BODY_LIMIT, From).get(From).call().map_err(|E| E.to_string())?;
		if Resp.status().as_u16() != 200 {
			return Err(format!("HTTP {}", Resp.status().as_u16()));
		}
		let mut V = Vec::new();
		Resp.into_body().into_reader().take(Max + 1).read_to_end(&mut V).map_err(|E| E.to_string())?;
		if V.len() as u64 > Max {
			return Err(format!("the list is larger than {} MB", Max >> 20));
		}
		Ok(V)
	} else {
		std::fs::read(From).map_err(|E| format!("{From}: {E}"))
	}
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stats {
	pub stars: u64,
	pub downloads: u64,
}

pub(crate) fn github_repo(Source: &str) -> Option<String> {

	let Rest = Source.trim().strip_prefix("https://github.com/")?;
	let mut Parts = Rest.trim_end_matches('/').split('/');
	let (Owner, Name) = (Parts.next()?, Parts.next()?);
	if Parts.next().is_some() {
		return None;
	}
	let Name = Name.strip_suffix(".git").unwrap_or(Name);
	let IsOk = |S: &str| !S.is_empty() && S.len() <= 100 && S != "." && S != ".." && S.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
	(IsOk(Owner) && IsOk(Name)).then(|| format!("{Owner}/{Name}"))

}

fn stars_in(Repo: &serde_json::Value) -> Option<u64> {
	Repo.get("stargazers_count")?.as_u64()
}

fn downloads_in(Releases: &serde_json::Value) -> Option<u64> {

	let Files = Releases.as_array()?.iter().flat_map(|R| R.get("assets").and_then(|A| A.as_array()).into_iter().flatten());
	Some(Files.filter_map(|A| A.get("download_count")?.as_u64()).sum())

}

fn github_json(path: &str) -> Result<serde_json::Value, String> {

	let Resp = agent_with(std::time::Duration::from_secs(20), "https://api.github.com/")
		.get(format!("https://api.github.com/{path}"))
		.header("User-Agent", concat!("foldwick/", env!("CARGO_PKG_VERSION")))
		.header("Accept", "application/vnd.github+json")
		.call()
		.map_err(|E| E.to_string())?;
	if Resp.status().as_u16() != 200 {
		return Err(format!("HTTP {}", Resp.status().as_u16()));
	}
	let mut V = Vec::new();
	Resp.into_body().into_reader().take(8 << 20).read_to_end(&mut V).map_err(|E| E.to_string())?;
	serde_json::from_slice(&V).map_err(|E| E.to_string())

}

pub fn fetch_stats(Source: &str) -> Result<Stats, String> {

	let Repo = github_repo(Source).ok_or("not a GitHub repository")?;
	let Stars = stars_in(&github_json(&format!("repos/{Repo}"))?).ok_or("no star count in the answer")?;
	let mut Downloads = 0;
	for Page in 1..=5 {
		let List = github_json(&format!("repos/{Repo}/releases?per_page=100&page={Page}"))?;
		Downloads += downloads_in(&List).ok_or("no release list in the answer")?;
		if List.as_array().map_or(0, Vec::len) < 100 {
			break;
		}
	}
	Ok(Stats { stars: Stars, downloads: Downloads })

}

pub fn kept_stats() -> (std::collections::HashMap<String, Stats>, Option<std::time::Duration>) {

	let Some(path) = root().map(|R| R.join("stats.json")) else { return Default::default() };
	let Kept = std::fs::read(&path).ok().and_then(|B| serde_json::from_slice(&B).ok()).unwrap_or_default();
	let Age = std::fs::metadata(&path).ok().and_then(|M| M.modified().ok()).map(|T| T.elapsed().unwrap_or_default());
	(Kept, Age)

}

pub fn keep_stats(Stats: &std::collections::HashMap<String, Stats>) {

	let Some(Dir) = root() else { return };
	let _ = std::fs::create_dir_all(&Dir);
	let _ = std::fs::write(Dir.join("stats.json"), serde_json::to_vec(Stats).unwrap_or_default());

}

struct Sink<'a> {
	out: std::fs::File,
	hash: Sha256,
	done: u64,
	progress: &'a dyn Fn(u64),
}

impl Sink<'_> {
	fn take(&mut self, Bytes: &[u8]) -> Result<(), String> {

		if self.done + Bytes.len() as u64 > DOWNLOAD_MAX {
			return Err("the file is too large".into());
		}
		std::io::Write::write_all(&mut self.out, Bytes).map_err(|E| E.to_string())?;
		self.hash.update(Bytes);
		self.done += Bytes.len() as u64;
		(self.progress)(self.done);
		Ok(())

	}

	fn restart(&mut self) -> Result<(), String> {

		use std::io::Seek;
		self.out.set_len(0).map_err(|E| E.to_string())?;
		self.out.rewind().map_err(|E| E.to_string())?;
		self.hash = Sha256::new();
		self.done = 0;
		(self.progress)(0);
		Ok(())

	}
}

enum Got {
	All,
	Cut(String),
}

const DOWNLOAD_MAX: u64 = 2 << 30;

fn starts_at(Range: &str, From: u64) -> bool {
	Range.trim().strip_prefix("bytes ").and_then(|R| R.trim_start().split('-').next()?.parse::<u64>().ok()) == Some(From)
}

fn fetch(Url: &str, Sink: &mut Sink, BodyLimit: std::time::Duration, Cancelled: &dyn Fn() -> bool) -> Result<Got, String> {

	let From = Sink.done;
	let mut Req = agent_with(BodyLimit, Url).get(Url);
	if From > 0 {
		Req = Req.header("Range", format!("bytes={From}-"));
	}
	let Resp = match Req.call() {
		Ok(R) => R,
		Err(E) => return Ok(Got::Cut(E.to_string())),
	};
	match (Resp.status().as_u16(), From) {
		(200, 0) => {}
		(206, _) if Resp.headers().get("Content-Range").and_then(|V| V.to_str().ok()).is_none_or(|V| starts_at(V, From)) => {}
		(206, _) => {
			Sink.restart()?;
			return Ok(Got::Cut("the server sent another part of the file".into()));
		}
		(200, _) => Sink.restart()?,
		(Status, _) => return Err(format!("HTTP {Status}")),
	}
	let mut Reader = Resp.into_body().into_reader();
	let mut Buf = vec![0u8; 256 * 1024];
	loop {
		if Cancelled() {
			return Err("cancelled".into());
		}
		match Reader.read(&mut Buf) {
			Ok(0) => return Ok(Got::All),
			Ok(N) => Sink.take(&Buf[..N])?,
			Err(E) => return Ok(Got::Cut(E.to_string())),
		}
	}

}

pub(crate) fn download(Url: &str, To: &Path, Total: u64, Progress: &dyn Fn(u64), Cancelled: &dyn Fn() -> bool) -> Result<String, String> {
	download_within(BODY_LIMIT, Url, To, Total, Progress, Cancelled)
}

fn download_within(BodyLimit: std::time::Duration, Url: &str, To: &Path, Total: u64, Progress: &dyn Fn(u64), Cancelled: &dyn Fn() -> bool) -> Result<String, String> {

	let Out = std::fs::File::create(To).map_err(|E| format!("{}: {E}", To.display()))?;
	let mut Sink = Sink { out: Out, hash: Sha256::new(), done: 0, progress: Progress };
	if !(Url.starts_with("http://") || Url.starts_with("https://")) {
		let mut Reader = std::fs::File::open(Url).map_err(|E| format!("{Url}: {E}"))?;
		let mut Buf = vec![0u8; 256 * 1024];
		loop {
			if Cancelled() {
				return Err("cancelled".into());
			}
			let N = Reader.read(&mut Buf).map_err(|E| E.to_string())?;
			if N == 0 {
				break;
			}
			Sink.take(&Buf[..N])?;
		}
	} else {
		let mut Dry = 0u32;
		while Total == 0 || Sink.done < Total {
			let Before = Sink.done;
			let Why = match fetch(Url, &mut Sink, BodyLimit, Cancelled)? {
				Got::All if Total == 0 || Sink.done >= Total => break,
				Got::All => "the connection closed before the file was complete".to_string(),
				Got::Cut(E) => E,
			};
			if Sink.done > Before {
				Dry = 0;
			} else {
				Dry += 1;
				if Dry >= 3u32 {
					return Err(Why);
				}
				std::thread::sleep(std::time::Duration::from_millis(400 * u64::from(Dry)));
			}
			log::info!("add-on download: broke off at {} of {Total} bytes ({Why}); asking for the rest", Sink.done);
		}
	}
	Ok(Sink.hash.finalize().iter().map(|B| format!("{B:02x}")).collect())

}

fn package_layout(Staging: &Path, Id: &str, Version: &str, Arch: &str) -> (PathBuf, String) {
	if Id == "hyperdrive" {
		if Staging.join("rclone.exe").is_file() {
			return (Staging.to_owned(), "rclone.exe".into());
		}
		let Cpu = if Arch == "x64" { "amd64" } else { Arch };
		(Staging.join(format!("rclone-v{Version}-windows-{Cpu}")), "rclone.exe".into())
	} else {
		(Staging.to_owned(), format!("{Id}.exe"))
	}
}

pub fn install(Info: &AddonInfo, Progress: &dyn Fn(u64, u64), Cancelled: &dyn Fn() -> bool) -> Result<Installed, String> {

	let File = Info.file().ok_or_else(|| format!("no {} build of {}", arch(), Info.name))?;
	if !valid_version(&Info.version) {
		return Err(format!("the list names a version that is no plain version: {:?}", Info.version));
	}
	let Dir = dir_of(&Info.id).ok_or("no folder for add-ons")?;
	std::fs::create_dir_all(&Dir).map_err(|E| E.to_string())?;
	let Zip = Dir.join(".download.zip");
	let Total = File.size;
	let Got = download(&File.url, &Zip, Total, &|N| Progress(N, Total), Cancelled);
	let Sha = match Got {
		Ok(S) => S,
		Err(E) => {
			let _ = std::fs::remove_file(&Zip);
			let _ = std::fs::remove_dir(&Dir);
			return Err(E);
		}
	};
	if !Sha.eq_ignore_ascii_case(File.sha256.trim()) {
		let _ = std::fs::remove_file(&Zip);
		return Err("the download is not the file the list names (its SHA-256 differs): it was not installed".into());
	}
	let Staging = Dir.join(format!(".{}.tmp", Info.version));
	let _ = std::fs::remove_dir_all(&Staging);
	let Unpacked = fw_archive::extract(&Zip, &Staging, &mut |_| {}, Cancelled);
	let _ = std::fs::remove_file(&Zip);
	if let Err(E) = Unpacked {
		let _ = std::fs::remove_dir_all(&Staging);
		return Err(E.to_string());
	}
	let (Package, Exe) = package_layout(&Staging, &Info.id, &Info.version, arch());
	if !program_file(&Package, &Info.id, &Exe) {
		let _ = std::fs::remove_dir_all(&Staging);
		if Info.id == "hyperdrive" {
			return Err(crate::t!("hyperdrive paketinde rclone.exe eksik veya boş.").into());
		}
		return Err(format!("{Exe} is not in the zip"));
	}
	let Target = Dir.join(&Info.version);
	let _ = std::fs::remove_dir_all(&Target);
	std::fs::rename(&Package, &Target).map_err(|E| E.to_string())?;
	if Package != Staging {
		let _ = std::fs::remove_dir_all(&Staging);
	}
	let Now = Installed { version: Info.version.clone(), exe: Exe };
	std::fs::write(Dir.join(INSTALLED), serde_json::to_vec_pretty(&Now).unwrap_or_default()).map_err(|E| E.to_string())?;
	if !keeps_own_folder() {
		point_current(&Dir, &Now.version);
	}
	if let Ok(Rd) = std::fs::read_dir(&Dir) {
		for E in Rd.flatten() {
			let N = E.file_name().to_string_lossy().into_owned();
			if E.path().is_dir() && N != Info.version && N != "extension" && N != CURRENT && !N.starts_with('.') {
				let _ = std::fs::remove_dir_all(E.path());
			}
		}
	}
	if extension_version(&Info.id).is_some()
		&& Info.extension.is_some()
		&& let Err(E) = install_extension(Info, Cancelled)
	{
		log::warn!("add-on {}: its browser extension was not brought up to {}: {E}", Info.id, Info.version);
	}
	CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	sync_start_entries();
	Ok(Now)

}

pub fn remove(Id: &str) -> Result<(), String> {

	let Dir = dir_of(Id).ok_or("no folder for add-ons")?;
	if let Some(Old) = old_root().map(|R| R.join(Id)).filter(|O| *O != Dir && O.is_dir()) {
		let _ = std::fs::remove_dir_all(Old);
	}
	let R = std::fs::remove_dir_all(&Dir).map_err(|E| E.to_string());
	sync_start_entries();
	CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	R

}

pub static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn hypersnip_settings_file() -> Option<PathBuf> {

	let Dir = match std::env::var_os("HYPERSNIP_CONFIG_DIR").filter(|D| !D.is_empty()) {
		Some(D) => PathBuf::from(D),
		None => PathBuf::from(std::env::var_os("APPDATA")?).join("hypersnip"),
	};
	Some(Dir.join("settings.toml"))

}

pub fn hypersnip_tools_of(Text: &str) -> bool {
	!Text.parse::<toml::Table>().ok().and_then(|T| T.get("instant").and_then(|V| V.as_bool())).unwrap_or(false)
}

pub fn with_hypersnip_tools(Text: &str, On: bool) -> Result<String, String> {

	let mut T: toml::Table = if Text.trim().is_empty() { toml::Table::new() } else { Text.parse().map_err(|E: toml::de::Error| E.to_string())? };
	T.insert("instant".into(), (!On).into());
	Ok(T.to_string())

}

pub fn hypersnip_tools() -> bool {
	hypersnip_settings_file().and_then(|F| std::fs::read_to_string(F).ok()).map(|T| hypersnip_tools_of(&T)).unwrap_or(true)
}

pub fn set_hypersnip_tools(On: bool) -> Result<(), String> {

	let File = hypersnip_settings_file().ok_or("no settings folder for hypersnip")?;
	let Old = std::fs::read_to_string(&File).unwrap_or_default();
	let Text = with_hypersnip_tools(&Old, On)?;
	if let Some(Dir) = File.parent() {
		std::fs::create_dir_all(Dir).map_err(|E| E.to_string())?;
	}
	let Tmp = File.with_extension("toml.tmp");
	std::fs::write(&Tmp, Text).map_err(|E| E.to_string())?;
	std::fs::rename(&Tmp, &File).map_err(|E| E.to_string())

}

#[cfg(test)]
mod hypersnip_tests {
	use super::*;

	#[test]
	fn hypersnip_s_tools_are_its_instant_setting_turned_around() {

		assert!(hypersnip_tools_of(""), "no file: the tools, hypersnip's default");
		assert!(!hypersnip_tools_of("instant = true"));
		assert!(hypersnip_tools_of("instant = false\nformat = \"png\""));
		assert!(hypersnip_tools_of("not toml ["), "a broken file is the default");

	}

	#[test]
	fn writing_the_tools_keeps_the_other_settings() {

		let T = with_hypersnip_tools("format = \"jpeg\"\nquality = 72\ninstant = false\n", false).unwrap();
		assert!(!hypersnip_tools_of(&T));
		let Table: toml::Table = T.parse().unwrap();
		assert_eq!(Table["format"].as_str(), Some("jpeg"));
		assert_eq!(Table["quality"].as_integer(), Some(72));
		assert!(hypersnip_tools_of(&with_hypersnip_tools("", true).unwrap()));
		assert!(with_hypersnip_tools("not toml [", true).is_err(), "a file that does not read is not written over");

	}
}

#[cfg(test)]
mod tests {
	#[test]
	#[ignore = "downloads from the network"]
	fn the_real_list_and_a_release_file_arrive() {

		let List = super::fetch_manifest().unwrap();
		let File = List.addons.iter().filter_map(|A| A.file()).filter(|F| F.size > 0).min_by_key(|F| F.size).unwrap();
		let To = std::env::temp_dir().join(format!("fw-addon-live-{}.zip", std::process::id()));
		let Sha = super::download(&File.url, &To, File.size, &|_| {}, &|| false).unwrap();
		let _ = std::fs::remove_file(&To);
		assert!(Sha.eq_ignore_ascii_case(&File.sha256), "{}", File.url);

	}

	#[test]
	fn a_part_of_a_file_is_taken_only_where_it_was_asked_for() {

		assert!(super::starts_at("bytes 100-199/200", 100));
		assert!(super::starts_at("bytes 0-9/*", 0));
		for Bad in ["bytes 0-199/200", "bytes */200", "100-199/200", ""] {
			assert!(!super::starts_at(Bad, 100), "{Bad}");
		}

	}

	#[test]
	fn the_addons_agent_builds_with_platform_certificates() {
		drop(super::agent_with(std::time::Duration::from_secs(1), "https://"));
	}

	#[test]
	fn an_addons_systems_come_from_the_names_of_its_files() {

		let Parse = |Files: &str| -> super::AddonInfo {
			serde_json::from_str(&format!(r#"{{"id":"a","name":"A","version":"1","license":"MIT","source":"","files":{{{Files}}}}}"#)).unwrap()
		};
		let F = r#"{"url":"u","sha256":"s"}"#;
		use super::System::*;
		assert_eq!(Parse(&format!(r#""x64":{F},"arm64":{F}"#)).systems(), [Windows]);
		assert_eq!(Parse(&format!(r#""macos-x64":{F},"x64":{F},"macos-arm64":{F},"arm64":{F}"#)).systems(), [Windows, MacOs]);
		assert_eq!(Parse(&format!(r#""linux-x64":{F},"macos-arm64":{F}"#)).systems(), [MacOs, Linux]);
		assert!(Parse("").systems().is_empty());

	}

	#[test]
	fn only_a_github_repository_address_is_asked_for_numbers() {

		assert_eq!(super::github_repo("https://github.com/example/hyperdownload").as_deref(), Some("example/hyperdownload"));
		assert_eq!(super::github_repo("https://github.com/MertBak/battray/").as_deref(), Some("MertBak/battray"));
		assert_eq!(super::github_repo("https://github.com/a/b.git").as_deref(), Some("a/b"));
		assert_eq!(super::github_repo(""), None, "our first add-ons' tests have no source");
		assert_eq!(super::github_repo("https://gitlab.com/a/b"), None);
		assert_eq!(super::github_repo("https://github.com/a"), None);
		assert_eq!(super::github_repo("https://github.com/a/b/tree/main"), None);
		assert_eq!(super::github_repo("https://github.com/a/b?x=1"), None, "nothing but a name goes into the API's address");
		assert_eq!(super::github_repo("https://github.com/a/.."), None);

	}

	#[test]
	fn stars_and_downloads_are_read_from_githubs_answers() {

		let Repo = serde_json::json!({"full_name": "a/b", "stargazers_count": 77});
		assert_eq!(super::stars_in(&Repo), Some(77));
		assert_eq!(super::stars_in(&serde_json::json!({"message": "API rate limit exceeded"})), None);
		let Releases = serde_json::json!([
			{"tag_name": "v2", "assets": [{"name": "x64.zip", "download_count": 100}, {"name": "arm64.zip", "download_count": 20}]},
			{"tag_name": "v1", "assets": [{"name": "x64.zip", "download_count": 3}]},
			{"tag_name": "v0", "assets": []},
		]);
		assert_eq!(super::downloads_in(&Releases), Some(123), "every file of every release");
		assert_eq!(super::downloads_in(&serde_json::json!([])), Some(0), "no release yet");
		assert_eq!(super::downloads_in(&serde_json::json!({"message": "Not Found"})), None, "an error is not a count of zero");

	}

	#[test]
	fn a_start_menu_entry_names_each_windowed_add_on_once() {

		assert!(
			super::IN_START.contains(&("rustywallpaper", "RustyWallpaper")),
			"installing RustyWallpaper from the add-ons page leaves a Start menu shortcut"
		);
		for (I, (Id, Name)) in super::IN_START.iter().enumerate() {
			assert!(!super::IN_START[I + 1..].iter().any(|(o, _)| o == Id), "duplicate id {Id}");
			assert!(
				!super::IN_START[I + 1..].iter().any(|(_, n)| n.eq_ignore_ascii_case(Name)),
				"two add-ons would rewrite one shortcut: {Name}"
			);
		}

	}

	#[cfg(windows)]
	#[test]
	fn current_leads_to_the_installed_version_and_goes_with_the_folder() {

		let Root = std::env::temp_dir().join(format!("fw-addons-current-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let Dir = Root.join("hypertask");
		for V in ["2.0.0", "2.1.0"] {
			std::fs::create_dir_all(Dir.join(V)).unwrap();
			std::fs::write(Dir.join(V).join("hypertask.exe"), V).unwrap();
		}
		let Steady = Dir.join(super::CURRENT).join("hypertask.exe");
		for V in ["2.0.0", "2.1.0", "2.1.0"] {
			super::point_current(&Dir, V);
			assert_eq!(std::fs::read_to_string(&Steady).unwrap(), V);
		}
		std::fs::remove_dir_all(Dir.join("2.0.0")).unwrap();
		assert_eq!(std::fs::read_to_string(&Steady).unwrap(), "2.1.0");
		let Outside = Root.join("outside");
		std::fs::create_dir_all(&Outside).unwrap();
		std::fs::write(Outside.join("a.txt"), "a").unwrap();
		fw_win::junction::point(&Dir.join(super::CURRENT), &Outside).unwrap();
		std::fs::remove_dir_all(&Dir).unwrap();
		assert!(!Dir.exists() && Outside.join("a.txt").is_file());
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_start_entry_follows_the_add_on_and_leaves_other_shortcuts_alone() {

		use std::path::Path;
		let Ours = |P: &Path| P.starts_with(r"C:\a\foldwick-addons");
		let V1 = Path::new(r"C:\a\foldwick-addons\inalterm\0.1.3\inalterm.exe");
		let V2 = Path::new(r"C:\a\foldwick-addons\inalterm\0.1.4\inalterm.exe");
		let Own = Path::new(r"D:\dev\inalterm\target\release\inalterm.exe");
		assert_eq!(super::start_entry_action(None, Some(V1), true, Ours), Some(true), "installed, no entry: written");
		assert_eq!(super::start_entry_action(None, Some(V1), false, Ours), None, "no desktop shortcut unless asked for");
		assert_eq!(super::start_entry_action(Some(V1), Some(V1), true, Ours), None, "already right");
		assert_eq!(super::start_entry_action(Some(V1), Some(V2), false, Ours), Some(true), "an update moves it, the desktop's too");
		assert_eq!(super::start_entry_action(Some(V1), None, false, Ours), Some(false), "removed with the add-on");
		assert_eq!(super::start_entry_action(Some(Own), Some(V1), true, Ours), None, "the user's own shortcut stays");
		assert_eq!(super::start_entry_action(Some(Own), None, true, Ours), None);
		assert_eq!(super::start_entry_action(None, None, true, Ours), None);

	}

	#[test]
	fn any_folder_with_its_installed_file_counts_as_an_installed_add_on() {

		let Root = std::env::temp_dir().join(format!("fw-addons-any-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		assert!(!super::holds_an_addon(&Root), "no folder at all");
		std::fs::create_dir_all(Root.join("hypertask")).unwrap();
		assert!(!super::holds_an_addon(&Root), "a folder without its installed file is no add-on");
		std::fs::write(Root.join("hypertask").join(super::INSTALLED), b"{}").unwrap();
		assert!(super::holds_an_addon(&Root), "HyperTask alone is enough: not only hyperdownload");
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn add_ons_live_beside_the_app_folder_and_a_test_copy_keeps_its_own() {

		use std::path::Path;
		let Base = Path::new(r"C:\Users\u\AppData\Local\foldwick");
		assert_eq!(super::root_for(Base, false), Path::new(r"C:\Users\u\AppData\Local\foldwick-addons"));
		assert_eq!(super::root_for(Base, true), Base.join("addons"));

	}

	#[test]
	fn add_ons_move_out_whole_and_the_extension_stays() {

		let T = std::env::temp_dir().join(format!("fw-addons-move-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&T);
		let (Old, New) = (T.join("foldwick").join("addons"), T.join("foldwick-addons"));
		let Term = Old.join("inalterm");
		std::fs::create_dir_all(Term.join("0.1.3")).unwrap();
		std::fs::write(Term.join("0.1.3").join("inalterm.exe"), b"x").unwrap();
		std::fs::write(Term.join("installed.json"), br#"{"version":"0.1.3","exe":"inalterm.exe"}"#).unwrap();
		let Hd = Old.join("hyperdownload");
		std::fs::create_dir_all(Hd.join("1.0.0")).unwrap();
		std::fs::create_dir_all(Hd.join("extension")).unwrap();
		std::fs::write(Hd.join("extension").join("manifest.json"), b"{}").unwrap();
		std::fs::write(Hd.join("installed.json"), b"{}").unwrap();
		std::fs::create_dir_all(Old.join("half")).unwrap();

		let mut Moved = super::move_addons(&Old, &New);
		Moved.sort();
		assert_eq!(Moved, ["hyperdownload", "inalterm"]);
		assert!(New.join("inalterm").join("0.1.3").join("inalterm.exe").is_file());
		assert!(New.join("inalterm").join("installed.json").is_file());
		assert!(!Term.exists(), "an emptied folder goes");
		assert!(New.join("hyperdownload").join("1.0.0").is_dir());
		assert!(Hd.join("extension").join("manifest.json").is_file(), "the browser knows the extension by its folder");
		assert!(!New.join("hyperdownload").join("extension").exists());
		assert!(Old.join("half").is_dir());
		assert!(super::move_addons(&Old, &New).is_empty());
		let _ = std::fs::remove_dir_all(&T);

	}

	#[cfg(windows)]
	#[test]
	fn an_add_on_in_use_stays_whole_where_it_is() {

		use std::os::windows::fs::OpenOptionsExt;
		let T = std::env::temp_dir().join(format!("fw-addons-busy-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&T);
		let (Old, New) = (T.join("foldwick").join("addons"), T.join("foldwick-addons"));
		let A = Old.join("hypertask");
		std::fs::create_dir_all(A.join("2.0.0")).unwrap();
		std::fs::write(A.join("2.0.0").join("hypertask.exe"), b"x").unwrap();
		std::fs::write(A.join("installed.json"), b"{}").unwrap();
		let Held = std::fs::OpenOptions::new().read(true).share_mode(1).open(A.join("2.0.0").join("hypertask.exe")).unwrap();
		assert!(super::move_addons(&Old, &New).is_empty());
		assert!(A.join("installed.json").is_file() && A.join("2.0.0").join("hypertask.exe").is_file());
		assert!(!New.join("hypertask").exists());
		drop(Held);
		assert_eq!(super::move_addons(&Old, &New), ["hypertask"]);
		let _ = std::fs::remove_dir_all(&T);

	}

	#[test]
	fn only_plain_versions_become_folder_names() {

		for IsOk in ["1.2.0", "0.3.0-beta.1", "2026_12"] {
			assert!(super::valid_version(IsOk), "{IsOk}");
		}
		for Bad in ["", "..", "../x", r"..\..\x", "1..2", ".hidden", "1.2.", r"C:\x", "a/b", "1.2.0 "] {
			assert!(!super::valid_version(Bad), "{Bad:?}");
		}
		assert!(!super::valid_version(&"9".repeat(65)), "a name of any length");

	}

	use super::*;

	#[test]
	fn experimental_is_read_and_off_by_default() {

		let M: Manifest = serde_json::from_str(
			r#"{"addons":[{"id":"a","name":"A","version":"1.0.0","license":"MIT","source":"s"},
                          {"id":"b","name":"B","version":"0.1.0","license":"MIT","source":"s","experimental":true}]}"#,
		)
		.unwrap();
		assert!(!M.addons[0].experimental, "an add-on that does not say so is not experimental");
		assert!(M.addons[1].experimental);

	}

	#[test]
	fn who_made_an_addon_defaults_to_foldwick() {

		let M: Manifest = serde_json::from_str(
			r#"{"addons":[{"id":"a","name":"A","version":"1.0.0","license":"MIT","source":"s"},
                          {"id":"b","name":"B","version":"1.0.0","license":"MIT","source":"s","by":"foldwick"},
                          {"id":"c","name":"C","version":"1.0.0","license":"MIT","source":"s","by":"Community","author":"chip"},
                          {"id":"d","name":"D","version":"1.0.0","license":"MIT","source":"s","by":"somebody new"}]}"#,
		)
		.unwrap();
		let Made: Vec<Maker> = M.addons.iter().map(AddonInfo::maker).collect();
		assert_eq!(Made, [Maker::Foldwick, Maker::Foldwick, Maker::Community, Maker::Foldwick]);
		assert_eq!(M.addons[2].author.as_deref(), Some("chip"));
		assert!(M.addons[0].author.is_none());
		let Real: Manifest = serde_json::from_slice(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../addons.json")).unwrap()).unwrap();
		assert!(Real.addons.iter().all(|a| a.by.as_deref() == Some("foldwick") || a.by.as_deref().is_some_and(|b| b.eq_ignore_ascii_case("community") && a.author.is_some())));

	}

	#[test]
	fn hyperdrive_takes_both_its_own_and_the_upstream_zip_layout() {

		let Root = std::path::Path::new("staging-that-does-not-exist");
		for (Arch, Cpu) in [("x64", "amd64"), ("arm64", "arm64")] {
			let (Dir, Exe) = super::package_layout(Root, "hyperdrive", "1.76.1", Arch);
			assert_eq!(Dir, Root.join(format!("rclone-v1.76.1-windows-{Cpu}")));
			assert_eq!(Exe, "rclone.exe");
		}
		let Tmp = std::env::temp_dir().join(format!("fw-hd-layout-{}", std::process::id()));
		std::fs::create_dir_all(&Tmp).unwrap();
		std::fs::write(Tmp.join("rclone.exe"), b"MZ").unwrap();
		assert_eq!(super::package_layout(&Tmp, "hyperdrive", "0.1.0", "x64"), (Tmp.clone(), "rclone.exe".into()));
		let _ = std::fs::remove_dir_all(&Tmp);
		assert_eq!(super::package_layout(Root, "demo", "1", "x64"), (Root.to_owned(), "demo.exe".into()));

	}

	#[test]
	fn versions_compare_as_numbers() {

		assert!(newer("0.10.0", "0.9.9"));
		assert!(newer("1.0.0", "0.99.0"));
		assert!(!newer("0.1.0", "0.1.0"));
		assert!(!newer("0.1.0", "0.2.0"));
		assert!(newer("v0.2.0", "0.1.9"));

	}

	fn breaking_server(Body: Vec<u8>, Chunk: usize, Continues: bool) -> (String, std::sync::Arc<std::sync::atomic::AtomicU32>) {
		stalling_server(Body, Chunk, Continues, std::time::Duration::ZERO)
	}

	fn stalling_server(Body: Vec<u8>, Chunk: usize, Continues: bool, Stall: std::time::Duration) -> (String, std::sync::Arc<std::sync::atomic::AtomicU32>) {

		use std::io::{BufRead, BufReader, Write};
		let Listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let Url = format!("http://{}/addon.zip", Listener.local_addr().unwrap());
		let Hits = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
		let Counted = Hits.clone();
		std::thread::spawn(move || {
			for Stream in Listener.incoming() {
				let Ok(mut Stream) = Stream else { break };
				Counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
				let mut Asked = 0usize;
				let mut Lines = BufReader::new(Stream.try_clone().unwrap());
				let mut Line = String::new();
				while Lines.read_line(&mut Line).is_ok_and(|N| N > 2) {
					if let Some(V) = Line.to_ascii_lowercase().strip_prefix("range: bytes=") {
						Asked = V.trim().trim_end_matches('-').parse().unwrap_or(0);
					}
					Line.clear();
				}
				let From = if Continues { Asked.min(Body.len()) } else { 0 };
				let Rest = &Body[From..];
				let Status = if From > 0 { "206 Partial Content" } else { "200 OK" };
				let _ = write!(Stream, "HTTP/1.1 {Status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", Rest.len());
				let _ = Stream.write_all(&Rest[..Rest.len().min(Chunk)]);
				let _ = Stream.flush();
				if !Stall.is_zero() && Rest.len() > Chunk {
					std::thread::spawn(move || {
						std::thread::sleep(Stall);
						drop(Stream);
					});
				}
			}
		});
		(Url, Hits)

	}

	#[test]
	fn the_extension_is_unpacked_into_a_folder_that_stays() {

		let Base = scratch_file("extension");
		let _ = std::fs::remove_dir_all(&Base);
		let Make = |Version: &str| -> FileRef {
			let Src = Base.join(format!("src-{Version}"));
			std::fs::create_dir_all(&Src).unwrap();
			std::fs::write(Src.join("manifest.json"), format!("{{\"manifest_version\": 3, \"version\": \"{Version}\"}}")).unwrap();
			std::fs::write(Src.join("background.js"), b"// nothing").unwrap();
			let Zip = Base.join(format!("ext-{Version}.zip"));
			fw_archive::compress(&[Src.join("manifest.json"), Src.join("background.js")], &Zip, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();
			let Bytes = std::fs::read(&Zip).unwrap();
			FileRef { url: Zip.to_string_lossy().into_owned(), sha256: sha_of(&Bytes), size: Bytes.len() as u64 }
		};
		let Dir = Base.join("addon");
		let First = unpack_extension(&Dir, &Make("0.1.0"), &|| false).unwrap();
		assert_eq!(First, Dir.join("extension"));
		assert!(First.join("background.js").is_file());
		assert_eq!(extension_version_in(&Dir).as_deref(), Some("0.1.0"));
		let Second = unpack_extension(&Dir, &Make("0.2.0"), &|| false).unwrap();
		assert_eq!(Second, First);
		assert_eq!(extension_version_in(&Dir).as_deref(), Some("0.2.0"));
		let mut Wrong = Make("0.3.0");
		Wrong.sha256 = "00".repeat(32);
		assert!(unpack_extension(&Dir, &Wrong, &|| false).is_err());
		assert_eq!(extension_version_in(&Dir).as_deref(), Some("0.2.0"));
		assert!(!Dir.join(".extension.zip").exists() && !Dir.join(".extension.tmp").exists());
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_failed_extension_replacement_restores_the_previous_folder() {

		let Base = scratch_file("extension-rollback");
		let _ = std::fs::remove_dir_all(&Base);
		let Target = Base.join("extension");
		let Staging = Base.join(".extension.tmp");
		std::fs::create_dir_all(&Target).unwrap();
		std::fs::write(Target.join("manifest.json"), b"old version").unwrap();
		std::fs::create_dir_all(&Staging).unwrap();
		std::fs::write(Staging.join("manifest.json"), b"new version").unwrap();

		let mut Renames = 0;
		let Result = replace_extension(&Staging, &Target, |From, To| {
			Renames += 1;
			if Renames == 2 {
				Err(std::io::Error::other("simulated install rename failure"))
			} else {
				std::fs::rename(From, To)
			}
		});

		assert!(Result.is_err());
		assert_eq!(std::fs::read(Target.join("manifest.json")).unwrap(), b"old version");
		assert!(!Base.join(".extension.old").exists());
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_previous_interrupted_extension_replacement_is_recovered_before_updating() {

		let Base = scratch_file("extension-recover");
		let _ = std::fs::remove_dir_all(&Base);
		let Target = Base.join("extension");
		let Backup = Base.join(".extension.old");
		let Staging = Base.join(".extension.tmp");
		std::fs::create_dir_all(&Backup).unwrap();
		std::fs::write(Backup.join("manifest.json"), b"old version").unwrap();
		std::fs::create_dir_all(&Staging).unwrap();
		std::fs::write(Staging.join("manifest.json"), b"new version").unwrap();

		replace_extension(&Staging, &Target, |From, To| std::fs::rename(From, To)).unwrap();

		assert_eq!(std::fs::read(Target.join("manifest.json")).unwrap(), b"new version");
		assert!(!Backup.exists());
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn the_list_may_name_an_extension_and_an_older_list_has_none() {

		let With: Manifest = serde_json::from_str(r#"{"addons":[{"id":"x","name":"X","version":"1.0.0","license":"MIT","source":"","files":{},"extension":{"url":"https://example.com/e.zip","sha256":"ab"}}]}"#).unwrap();
		assert_eq!(With.addons[0].extension.as_ref().map(|e| e.url.as_str()), Some("https://example.com/e.zip"));
		let Without: Manifest = serde_json::from_str(r#"{"addons":[{"id":"x","name":"X","version":"1.0.0","license":"MIT","source":"","files":{}}]}"#).unwrap();
		assert!(Without.addons[0].extension.is_none());

	}

	fn sha_of(Bytes: &[u8]) -> String {
		Sha256::digest(Bytes).iter().map(|B| format!("{B:02x}")).collect()
	}

	fn scratch_file(Name: &str) -> std::path::PathBuf {
		std::env::temp_dir().join(format!("fw-addon-{}-{Name}", std::process::id()))
	}

	#[test]
	fn a_download_that_breaks_off_goes_on_from_where_it_stopped() {

		let Body: Vec<u8> = (0..1_000_000u32).map(|I| (I.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
		let (Url, Hits) = breaking_server(Body.clone(), 300_000, true);
		let To = scratch_file("resume.zip");
		let Told = std::cell::Cell::new(0u64);
		let Sha = download(&Url, &To, Body.len() as u64, &|N| Told.set(N), &|| false).unwrap();
		assert_eq!(Sha, sha_of(&Body));
		assert_eq!(std::fs::read(&To).unwrap(), Body);
		assert_eq!(Told.get(), Body.len() as u64);
		assert_eq!(Hits.load(std::sync::atomic::Ordering::Relaxed), 4);
		let _ = std::fs::remove_file(&To);

	}

	#[test]
	fn a_download_whose_request_runs_out_of_time_goes_on_too() {

		let Body: Vec<u8> = (0..400_000u32).map(|I| (I.wrapping_mul(40_503) >> 8) as u8).collect();
		let (Url, Hits) = stalling_server(Body.clone(), 150_000, true, std::time::Duration::from_secs(4));
		let To = scratch_file("slow.zip");
		let Sha = download_within(std::time::Duration::from_millis(700), &Url, &To, Body.len() as u64, &|_| {}, &|| false).unwrap();
		assert_eq!(Sha, sha_of(&Body));
		assert_eq!(Hits.load(std::sync::atomic::Ordering::Relaxed), 3);
		let _ = std::fs::remove_file(&To);

	}

	#[test]
	fn a_download_that_brings_nothing_is_given_up() {

		let (Url, Hits) = breaking_server(vec![7u8; 50_000], 0, true);
		let To = scratch_file("dry.zip");
		assert!(download(&Url, &To, 50_000, &|_| {}, &|| false).is_err());
		assert_eq!(Hits.load(std::sync::atomic::Ordering::Relaxed), 3u32);
		let _ = std::fs::remove_file(&To);

	}

	#[test]
	fn a_server_that_always_starts_again_does_not_keep_the_download_going_for_ever() {

		let (Url, Hits) = breaking_server(vec![9u8; 100_000], 30_000, false);
		let To = scratch_file("again.zip");
		assert!(download(&Url, &To, 100_000, &|_| {}, &|| false).is_err());
		assert_eq!(Hits.load(std::sync::atomic::Ordering::Relaxed), 1 + 3u32);
		let _ = std::fs::remove_file(&To);

	}

	#[test]
	fn the_registry_proxy_value_turns_into_a_proxy_url() {

		assert_eq!(proxy_url("127.0.0.1:7890").as_deref(), Some("http://127.0.0.1:7890"));
		assert_eq!(proxy_url("http=10.0.0.2:8080;https=10.0.0.2:8080").as_deref(), Some("http://10.0.0.2:8080"));
		assert_eq!(proxy_url("socks=10.0.0.3:1080").as_deref(), Some("socks5://10.0.0.3:1080"));
		assert_eq!(proxy_url("ftp=10.0.0.4:21;http=10.0.0.4:8080").as_deref(), Some("http://10.0.0.4:8080"));
		assert!(proxy_url(";=;").is_none());

	}

	#[test]
	fn a_list_is_read_and_the_machines_file_is_picked() {

		let M: Manifest = serde_json::from_str(
			r#"{"addons":[{"id":"hyperdownload","name":"HyperDownload","version":"0.1.0","license":"MIT","source":"https://github.com/example/hyperdownload",
               "files":{"x64":{"url":"https://x/a-x64.zip","sha256":"ab","size":10},"arm64":{"url":"https://x/a-arm64.zip","sha256":"cd"}}}]}"#,
		)
		.unwrap();
		let A = &M.addons[0];
		assert_eq!(A.file().map(|f| f.url.ends_with(&format!("-{}.zip", arch()))), Some(true));
		let Later: Manifest = serde_json::from_str(r#"{"addons":[{"id":"x","name":"X","version":"1","license":"MIT","source":"s","new":1}],"more":true}"#).unwrap();
		assert!(Later.addons[0].file().is_none());
		assert_eq!(A.uninstall, None);
		let Undo: Manifest = serde_json::from_str(r#"{"addons":[{"id":"x","name":"X","version":"1","license":"MIT","source":"s","uninstall":"--uninstall"}]}"#).unwrap();
		assert_eq!(Undo.addons[0].uninstall.as_deref(), Some("--uninstall"));

	}

	#[test]
	fn an_install_checks_the_sha256_and_switches_only_when_it_is_right() {

		let Tmp = std::env::temp_dir().join(format!("fw-addons-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Tmp);
		std::fs::create_dir_all(&Tmp).unwrap();
		unsafe { std::env::set_var("FOLDWICK_CONFIG_DIR", Tmp.join("cfg")) };
		let Src = Tmp.join("src");
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::write(Src.join("demo.exe"), b"MZ demo").unwrap();
		let Zip = Tmp.join("demo.zip");
		fw_archive::compress(&[Src.join("demo.exe")], &Zip, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();
		let Sha: String = Sha256::digest(std::fs::read(&Zip).unwrap()).iter().map(|B| format!("{B:02x}")).collect();
		let mut Info = AddonInfo { id: "demo".into(), name: "Demo".into(), version: "0.1.0".into(), license: "MIT".into(), source: String::new(), extension: None, files: Default::default(), experimental: false, by: None, author: None, icon: None, summary: None, description: None, usage: None, screenshots: Vec::new(), uninstall: None };
		Info.files.insert(arch().into(), FileRef { url: Zip.display().to_string(), sha256: "00".into(), size: 0 });
		let Failure = install(&Info, &|_, _| {}, &|| false).unwrap_err();
		assert!(Failure.contains("SHA-256"), "{Failure}");
		assert!(installed("demo").is_none(), "nothing installed from a wrong file");
		Info.files.get_mut(arch()).unwrap().sha256 = Sha.to_uppercase();
		let Got = install(&Info, &|_, _| {}, &|| false).unwrap();
		assert_eq!(installed("demo"), Some(Got));
		assert!(program("demo").unwrap().ends_with("0.1.0/demo.exe") || program("demo").unwrap().ends_with(r"0.1.0\demo.exe"));
		Info.version = "0.2.0".into();
		install(&Info, &|_, _| {}, &|| false).unwrap();
		assert_eq!(installed("demo").unwrap().version, "0.2.0");
		assert!(!root().unwrap().join("demo").join("0.1.0").exists());
		remove("demo").unwrap();
		assert!(installed("demo").is_none());
		try_hyperdrive_package(&Tmp);
		unsafe { std::env::remove_var("FOLDWICK_CONFIG_DIR") };
		let _ = std::fs::remove_dir_all(&Tmp);

	}

	fn try_hyperdrive_package(Tmp: &Path) {

		let Config = Tmp.join("cfg/rclone/rclone.conf");
		std::fs::create_dir_all(Config.parent().unwrap()).unwrap();
		std::fs::write(&Config, b"[work]\ntype = memory\n").unwrap();
		let List: Manifest = serde_json::from_slice(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../addons.json")).unwrap()).unwrap();
		let mut Info = List.addons.into_iter().find(|I| I.id == "hyperdrive").unwrap();
		let Folder = Tmp.join("hyperdrive-package");
		std::fs::create_dir(&Folder).unwrap();
		std::fs::write(Folder.join("rclone.exe"), b"MZ sample").unwrap();
		std::fs::write(Folder.join("README.txt"), b"sample").unwrap();
		let Zip = Tmp.join("hyperdrive.zip");
		let Files: Vec<PathBuf> = ["rclone.exe", "README.txt"].iter().map(|N| Folder.join(N)).collect();
		fw_archive::compress(&Files, &Zip, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false).unwrap();
		let Bytes = std::fs::read(&Zip).unwrap();
		let File = Info.files.get_mut(arch()).unwrap();
		File.url = Zip.display().to_string();
		File.size = Bytes.len() as u64;
		File.sha256 = sha_of(&Bytes);
		let First = install(&Info, &|_, _| {}, &|| false).unwrap();
		assert_eq!(First.exe, "rclone.exe");
		let Exe = root().unwrap().join("hyperdrive").join(&First.version).join("rclone.exe");
		assert_eq!(program("hyperdrive").as_ref(), Some(&Exe));
		assert!(Exe.with_file_name("README.txt").is_file());
		assert!(!program_file(Exe.parent().unwrap(), "hyperdrive", "README.txt"));

		Info.version = "99.0.0".into();
		std::fs::write(&Zip, b"bad download").unwrap();
		assert!(install(&Info, &|_, _| {}, &|| false).unwrap_err().contains("SHA-256"));
		assert_eq!(program("hyperdrive").as_ref(), Some(&Exe));
		assert_eq!(installed("hyperdrive"), Some(First));
		assert_eq!(std::fs::read(&Exe).unwrap(), b"MZ sample");
		std::fs::write(&Exe, b"").unwrap();
		assert!(installed("hyperdrive").is_none());
		remove("hyperdrive").unwrap();
		assert!(!Exe.exists());
		assert_eq!(std::fs::read(Config).unwrap(), b"[work]\ntype = memory\n");

	}

	#[test]
	fn the_list_can_describe_an_add_on_and_an_older_list_still_reads() {

		let New: Manifest = serde_json::from_str(
			r#"{"addons":[{"id":"x","name":"X","version":"1.0.0","license":"MIT","source":"","summary":"one line","description":"long","usage":"how","screenshots":["https://example.org/a.png","http://example.org/b.png"]}]}"#,
		)
		.unwrap();
		let A = &New.addons[0];
		assert_eq!((A.summary.as_deref(), A.description.as_deref(), A.usage.as_deref()), (Some("one line"), Some("long"), Some("how")));
		assert_eq!(A.screenshots.len(), 2);
		let Old: Manifest = serde_json::from_str(r#"{"addons":[{"id":"x","name":"X","version":"1.0.0","license":"MIT","source":""}]}"#).unwrap();
		assert!(Old.addons[0].summary.is_none() && Old.addons[0].screenshots.is_empty());

	}
}
