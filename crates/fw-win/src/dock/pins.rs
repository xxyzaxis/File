use std::path::{Path, PathBuf};

use super::model::{IconSource, Launch, PinnedApp, looks_packaged};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
	pub texts: Vec<String>,
}

pub fn parse_taskband(Blob: &[u8]) -> Vec<Record> {

	let mut Out = Vec::new();
	let mut Pos = 0usize;
	while Pos < Blob.len() {
		match Blob[Pos] {
			0x00 => {
				let Some(Len) = Blob.get(Pos + 1..Pos + 5).map(|B| u32::from_le_bytes([B[0], B[1], B[2], B[3]]) as usize) else { break };
				let Some(Rec) = Blob.get(Pos + 5..Pos + 5 + Len) else { break };
				Out.push(Record { texts: utf16_runs(Rec, 4) });
				Pos += 5 + Len;
			}
			_ => break,
		}
	}
	Out

}

fn utf16_runs(Bytes: &[u8], Min: usize) -> Vec<String> {

	let mut Runs = Vec::new();
	for Align in 0..2 {
		let mut Cur: Vec<u16> = Vec::new();
		let mut Flush = |Cur: &mut Vec<u16>| {
			if Cur.len() >= Min {
				Runs.push(String::from_utf16_lossy(Cur));
			}
			Cur.clear();
		};
		let mut I = Align;
		while I + 1 < Bytes.len() {
			let U = u16::from_le_bytes([Bytes[I], Bytes[I + 1]]);
			if U >= 0x20 && !(0xD800..0xE000).contains(&U) && U < 0xFFFE {
				Cur.push(U);
			} else {
				Flush(&mut Cur);
			}
			I += 2;
		}
		Flush(&mut Cur);
	}
	Runs

}

pub fn find_aumid(Text: &str) -> Option<String> {

	let Bang = Text.find('!')?;
	let (Head, Tail) = (&Text[..Bang], &Text[Bang + 1..]);
	let App: String = Tail.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).collect();
	if App.is_empty() {
		return None;
	}
	let HeadChars: Vec<char> = Head.chars().collect();
	if HeadChars.len() < 15 {
		return None;
	}
	let Publisher: String = HeadChars[HeadChars.len() - 13..].iter().collect();
	if !Publisher.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) || HeadChars[HeadChars.len() - 14] != '_' {
		return None;
	}
	let mut Start = HeadChars.len() - 14;
	while Start > 0 && (HeadChars[Start - 1].is_ascii_alphanumeric() || matches!(HeadChars[Start - 1], '.' | '-')) {
		Start -= 1;
	}
	if Start == HeadChars.len() - 14 {
		return None;
	}
	let Id: String = HeadChars[Start..].iter().collect::<String>() + "!" + &App;
	looks_packaged(&Id).then_some(Id)

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot {
	Link(usize),
	Packaged(String),
}

pub fn order_pins(LinkNames: &[String], Records: &[Record]) -> Vec<Slot> {

	let Lower: Vec<String> = LinkNames.iter().map(|N| N.to_lowercase()).collect();
	let mut Used = vec![false; LinkNames.len()];
	let mut Out = Vec::new();
	for Rec in Records {
		let Texts: Vec<String> = Rec.texts.iter().map(|T| T.to_lowercase()).collect();
		let Best = (0..Lower.len()).filter(|&I| !Used[I] && Texts.iter().any(|T| T.ends_with(&Lower[I]))).max_by_key(|&I| Lower[I].len());
		if let Some(I) = Best {
			Used[I] = true;
			Out.push(Slot::Link(I));
		} else if let Some(Id) = Rec.texts.iter().find_map(|T| find_aumid(T)) {
			let Again = Out.iter().any(|S| matches!(S, Slot::Packaged(p) if p.eq_ignore_ascii_case(&Id)));
			if !Again {
				Out.push(Slot::Packaged(Id));
			}
		}
	}
	let mut Rest: Vec<usize> = (0..Lower.len()).filter(|&I| !Used[I]).collect();
	Rest.sort_by(|&a, &B| Lower[a].cmp(&Lower[B]));
	Out.extend(Rest.into_iter().map(Slot::Link));
	Out

}

pub fn pin_folder() -> Option<PathBuf> {
	std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"))
}

fn read_favorites() -> Option<Vec<u8>> {

	let Key = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband").ok()?;
	let V = Key.get_value("Favorites").ok()?;
	Some(V.to_vec())

}

fn link_app_id(Link: &windows::Win32::UI::Shell::IShellLinkW) -> Option<String> {

	use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
	use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
	use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
	use windows::core::Interface;
	unsafe {
		let Store: IPropertyStore = Link.cast().ok()?;
		let V = Store.GetValue(&PKEY_AppUserModel_ID).ok()?;
		let p = PropVariantToStringAlloc(&V).ok()?;
		let S = p.to_string().ok();
		windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
		S.filter(|S| !S.is_empty())
	}

}

pub fn expand_vars(S: &str, Lookup: impl Fn(&str) -> Option<String>) -> String {

	let mut Out = String::with_capacity(S.len());
	let mut Rest = S;
	while let Some(I) = Rest.find('%') {
		Out.push_str(&Rest[..I]);
		let After = &Rest[I + 1..];
		match After.find('%') {
			Some(J) if J > 0 && !After[..J].contains(char::is_whitespace) => match Lookup(&After[..J]) {
				Some(V) => {
					Out.push_str(&V);
					Rest = &After[J + 1..];
				}
				None => {
					Out.push('%');
					Rest = After;
				}
			},
			_ => {
				Out.push('%');
				Rest = After;
			}
		}
	}
	Out.push_str(Rest);
	Out

}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LinkFacts {
	pub target: PathBuf,
	pub aumid: Option<String>,
	pub args: String,
	pub icon_file: String,
	pub icon_index: i32,
}

pub(crate) fn read_link(path: &Path) -> Option<LinkFacts> {

	use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
	use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
	use windows::core::{Interface, PCWSTR};
	crate::shell::ensure_com();
	unsafe {
		let Link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
		let File: IPersistFile = Link.cast().ok()?;
		let W = crate::wide::wide(path);
		File.Load(PCWSTR(W.as_ptr()), STGM_READ).ok()?;
		let mut Buf = vec![0u16; 32768];
		let mut Fd = WIN32_FIND_DATAW::default();
		let _ = Link.GetPath(&mut Buf, &mut Fd, 0);
		let Target = PathBuf::from(crate::wide::from_wide(&Buf));
		Buf.fill(0);
		let _ = Link.GetArguments(&mut Buf);
		let Args = crate::wide::from_wide(&Buf);
		Buf.fill(0);
		let mut IconIndex = 0i32;
		let _ = Link.GetIconLocation(&mut Buf, &mut IconIndex);
		let IconFile = expand_vars(&crate::wide::from_wide(&Buf), |N| std::env::var(N).ok());
		Some(LinkFacts { target: Target, aumid: link_app_id(&Link), args: Args, icon_file: IconFile, icon_index: IconIndex })
	}

}

pub fn packaged_name(Aumid: &str) -> Option<String> {

	let Aumid = Aumid.to_string();
	crate::sta::call(std::time::Duration::from_secs(4), move || packaged_name_here(&Aumid)).flatten()

}

fn packaged_name_here(Aumid: &str) -> Option<String> {

	use windows::Win32::System::Com::CoTaskMemFree;
	use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
	use windows::core::PCWSTR;
	crate::shell::ensure_com();
	let W = crate::wide::wide(format!("shell:AppsFolder\\{Aumid}"));
	unsafe {
		let Item: IShellItem = SHCreateItemFromParsingName(PCWSTR(W.as_ptr()), None).ok()?;
		let p = Item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
		let S = p.to_string().ok();
		CoTaskMemFree(Some(p.0 as *const _));
		S.filter(|S| !S.is_empty())
	}

}

pub trait Disk {
	fn exists(&self, p: &Path) -> bool;
	fn folders(&self, Dir: &Path) -> Vec<String>;
	fn registered(&self, ExeName: &str) -> Option<PathBuf>;
	fn start_menu(&self, ExeName: &str) -> Vec<PathBuf>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dead {
	NoTarget,
	TargetGone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fate {
	Alive,
	Moved(PathBuf),
	Dead(Dead),
}

fn skeleton(Name: &str) -> String {

	let mut Out = String::with_capacity(Name.len());
	let mut InDigits = false;
	for c in Name.chars() {
		if c.is_ascii_digit() {
			if !InDigits {
				Out.push('#');
			}
			InDigits = true;
		} else {
			InDigits = false;
			Out.extend(c.to_lowercase());
		}
	}
	Out

}

fn version_key(Name: &str) -> Vec<u64> {

	let mut V = Vec::new();
	let mut Cur: Option<u64> = None;
	for c in Name.chars() {
		match (c.to_digit(10), Cur) {
			(Some(d), C0) => Cur = Some(C0.unwrap_or(0).saturating_mul(10).saturating_add(u64::from(d))),
			(None, Some(N)) => {
				V.push(N);
				Cur = None;
			}
			(None, None) => {}
		}
	}
	V.extend(Cur);
	V

}

pub fn newer_install(Target: &Path, Disk: &dyn Disk) -> Option<PathBuf> {

	let Comps: Vec<_> = Target.components().collect();
	for Idx in (2..Comps.len().saturating_sub(1)).rev() {
		let Name = Comps[Idx].as_os_str().to_string_lossy().into_owned();
		if !Name.chars().any(|c| c.is_ascii_digit()) {
			continue;
		}
		let Parent: PathBuf = Comps[..Idx].iter().collect();
		let Rest: PathBuf = Comps[Idx + 1..].iter().collect();
		let mut Siblings: Vec<String> = Disk.folders(&Parent).into_iter().filter(|S| !S.eq_ignore_ascii_case(&Name) && skeleton(S) == skeleton(&Name)).collect();
		Siblings.sort_by_key(|S| std::cmp::Reverse(version_key(S)));
		for S in Siblings {
			let Candidate = Parent.join(&S).join(&Rest);
			if Disk.exists(&Candidate) {
				return Some(Candidate);
			}
		}
	}
	None

}

fn shared_prefix(a: &Path, B: &Path) -> usize {
	a.components().zip(B.components()).take_while(|(X, Y)| X.as_os_str().eq_ignore_ascii_case(Y.as_os_str())).count()
}

pub fn find_replacement(Target: &Path, Disk: &dyn Disk) -> Option<PathBuf> {

	if let Some(p) = newer_install(Target, Disk) {
		return Some(p);
	}
	let Name = Target.file_name()?.to_string_lossy().into_owned();
	if let Some(p) = Disk.registered(&Name).filter(|p| Disk.exists(p)) {
		return Some(p);
	}
	let Shape = |p: &Path| p.parent().and_then(Path::file_name).map(|N| skeleton(&N.to_string_lossy()));
	let OldShape = Shape(Target);
	let mut Starts: Vec<PathBuf> = Disk.start_menu(&Name).into_iter().filter(|p| Disk.exists(p) && Shape(p) == OldShape).collect();
	Starts.sort_by_key(|p| std::cmp::Reverse(shared_prefix(p, Target)));
	Starts.into_iter().next()

}

pub fn fate_of_target(F: &LinkFacts, Disk: &dyn Disk) -> Fate {

	if Disk.exists(&F.target) {
		return Fate::Alive;
	}
	match find_replacement(&F.target, Disk) {
		Some(p) => Fate::Moved(p),
		None => Fate::Dead(Dead::TargetGone),
	}

}

pub fn fate_of(F: &LinkFacts, Disk: &dyn Disk) -> Fate {

	if F.target.as_os_str().is_empty() {
		return if F.aumid.is_some() { Fate::Alive } else { Fate::Dead(Dead::NoTarget) };
	}
	fate_of_target(F, Disk)

}

pub struct RealDisk;

impl Disk for RealDisk {
	fn exists(&self, p: &Path) -> bool {
		p.exists()
	}

	fn folders(&self, Dir: &Path) -> Vec<String> {

		let Ok(Rd) = std::fs::read_dir(Dir) else { return Vec::new() };
		Rd.flatten().filter(|e| e.file_type().is_ok_and(|T| T.is_dir())).map(|e| e.file_name().to_string_lossy().into_owned()).collect()

	}

	fn registered(&self, ExeName: &str) -> Option<PathBuf> {

		let Sub = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{ExeName}");
		let Wow = format!(r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths\{ExeName}");
		for (Root, path) in [(windows_registry::CURRENT_USER, &Sub), (windows_registry::LOCAL_MACHINE, &Sub), (windows_registry::LOCAL_MACHINE, &Wow)] {
			let Ok(Key) = Root.open(path) else { continue };
			let Exe = Key.get_string("").ok().map(|S| PathBuf::from(S.trim_matches('"'))).filter(|p| p.exists());
			let InDir = || Key.get_string("Path").ok().and_then(|S| S.split(';').map(|d| Path::new(d.trim().trim_matches('"')).join(ExeName)).find(|p| p.exists()));
			if let Some(p) = Exe.or_else(InDir) {
				return Some(p);
			}
		}
		None

	}

	fn start_menu(&self, ExeName: &str) -> Vec<PathBuf> {
		start_menu_targets().iter().filter(|T| T.file_name().is_some_and(|N| N.eq_ignore_ascii_case(ExeName))).cloned().collect()
	}
}

fn start_menu_targets() -> Vec<PathBuf> {

	use std::sync::Mutex;
	use std::time::{Duration, Instant};
	static CACHE: Mutex<Option<(Instant, Vec<PathBuf>)>> = Mutex::new(None);
	let mut c = CACHE.lock().unwrap_or_else(|p| p.into_inner());
	if let Some((At, V)) = c.as_ref()
		&& At.elapsed() < Duration::from_secs(600)
	{
		return V.clone();
	}
	let mut Out = Vec::new();
	for Var in ["ProgramData", "APPDATA"] {
		if let Some(d) = std::env::var_os(Var) {
			collect_link_targets(&PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs"), 3, &mut Out);
		}
	}
	*c = Some((Instant::now(), Out.clone()));
	Out

}

fn collect_link_targets(Dir: &Path, Depth: u32, Out: &mut Vec<PathBuf>) {

	let Ok(Rd) = std::fs::read_dir(Dir) else { return };
	for e in Rd.flatten() {
		let p = e.path();
		match e.file_type() {
			Ok(T) if T.is_dir() && Depth > 0 => collect_link_targets(&p, Depth - 1, Out),
			Ok(T) if T.is_file() && p.extension().is_some_and(|X| X.eq_ignore_ascii_case("lnk")) => {
				if let Some(F) = read_link(&p).filter(|F| !F.target.as_os_str().is_empty()) {
					Out.push(F.target);
				}
			}
			_ => {}
		}
	}

}

#[derive(Clone, Debug)]
pub struct PinReport {
	pub file: String,
	pub facts: Option<LinkFacts>,
	pub fate: Fate,
	pub app: Option<PinnedApp>,
}

impl PinReport {
	pub fn unreadable(&self) -> bool {
		self.facts.is_none() && self.fate == Fate::Dead(Dead::NoTarget)
	}
}

fn pinned_from_link(path: &Path, Name: &str, F: &LinkFacts, Fate: &Fate) -> PinnedApp {

	let Aumid = F.aumid.as_deref().map(str::to_lowercase);
	let PackagedId = F.aumid.as_deref().filter(|Id| looks_packaged(Id) && F.target.as_os_str().is_empty());
	let Target = match Fate {
		Fate::Moved(p) => p.clone(),
		_ => F.target.clone(),
	};
	let IconThere = !F.icon_file.is_empty() && Path::new(&F.icon_file).exists();
	let OwnIcon = IconThere && (F.icon_index != 0 || !F.icon_file.eq_ignore_ascii_case(&F.target.to_string_lossy()));
	let Icon = if let Some(Id) = PackagedId {
		IconSource::Packaged(Id.to_string())
	} else if OwnIcon {
		IconSource::Resource { file: PathBuf::from(&F.icon_file), index: F.icon_index }
	} else if !Target.as_os_str().is_empty() {
		IconSource::File(Target.clone())
	} else {
		IconSource::File(path.to_path_buf())
	};
	let Exe = (!Target.as_os_str().is_empty()).then(|| Target.to_string_lossy().to_lowercase());
	let launch = match Fate {
		Fate::Moved(p) => Launch::Exe { path: p.clone(), args: F.args.clone() },
		_ => Launch::Link(path.to_path_buf()),
	};
	PinnedApp { name: Name.to_string(), aumid: Aumid, exe: Exe, launch, icon: Icon }

}

fn parse_url_shortcut(Text: &str) -> Option<(String, LinkFacts)> {

	let mut InSection = false;
	let mut Url: Option<String> = None;
	let mut IconFile = String::new();
	let mut IconIndex = 0i32;
	for Raw in Text.lines() {
		let Line = Raw.trim().trim_start_matches('\u{feff}');
		if Line.is_empty() || Line.starts_with(';') || Line.starts_with('#') {
			continue;
		}
		if Line.starts_with('[') && Line.ends_with(']') {
			InSection = Line[1..Line.len() - 1].trim().eq_ignore_ascii_case("InternetShortcut");
			continue;
		}
		if !InSection {
			continue;
		}
		let Some((K, V)) = Line.split_once('=') else { continue };
		let Key = K.trim();
		let Val = V.trim();
		if Key.eq_ignore_ascii_case("URL") {
			if !Val.is_empty() {
				Url = Some(Val.to_string());
			}
		} else if Key.eq_ignore_ascii_case("IconFile") {
			IconFile = expand_vars(Val, |N| std::env::var(N).ok());
		} else if Key.eq_ignore_ascii_case("IconIndex")
			&& let Ok(Idx) = Val.parse::<i32>()
		{
			IconIndex = Idx;
		}
	}
	let Url = Url?;
	let Facts = LinkFacts {
		target: PathBuf::new(),
		aumid: Some(format!("foldwick:url:{}", Url.to_lowercase())),
		args: String::new(),
		icon_file: IconFile,
		icon_index: IconIndex,
	};
	Some((Url, Facts))

}

fn decode_ini_bytes(Bytes: &[u8]) -> String {
	if Bytes.starts_with(&[0xFF, 0xFE]) {
		let Words: Vec<u16> = Bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
		String::from_utf16_lossy(&Words)
	} else if Bytes.starts_with(&[0xFE, 0xFF]) {
		let Words: Vec<u16> = Bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
		String::from_utf16_lossy(&Words)
	} else {
		String::from_utf8_lossy(Bytes).into_owned()
	}
}

pub(crate) fn read_url_shortcut(path: &Path) -> Option<(String, LinkFacts)> {

	let Bytes = std::fs::read(path).ok()?;
	parse_url_shortcut(&decode_ini_bytes(&Bytes))

}

pub fn pinned_from_shortcut(path: &Path, Name: &str) -> Option<PinnedApp> {

	if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("url")) {
		let (_, Facts) = read_url_shortcut(path)?;
		return Some(pinned_from_link(path, Name, &Facts, &Fate::Alive));
	}
	let Facts = read_link(path)?;
	if Facts.target.as_os_str().is_empty() && Facts.aumid.is_none() {
		return None;
	}
	Some(pinned_from_link(path, Name, &Facts, &Fate::Alive))

}

pub fn inspect_pins(Disk: &dyn Disk) -> Vec<PinReport> {

	let Some(Dir) = pin_folder() else { return Vec::new() };
	let mut Links: Vec<(String, PathBuf)> = Vec::new();
	if let Ok(Rd) = std::fs::read_dir(&Dir) {
		for e in Rd.flatten() {
			let p = e.path();
			let IsLnk = p.extension().is_some_and(|X| X.eq_ignore_ascii_case("lnk"));
			if IsLnk && p.is_file() && let Some(N) = p.file_name() {
				Links.push((N.to_string_lossy().into_owned(), p));
			}
		}
	}
	let Names: Vec<String> = Links.iter().map(|(N, _)| N.clone()).collect();
	let Records = read_favorites().map(|B| parse_taskband(&B)).unwrap_or_default();
	let mut Out = Vec::new();
	for Slot in order_pins(&Names, &Records) {
		match Slot {
			Slot::Link(I) => {
				let (File, path) = &Links[I];
				let Stem = Path::new(File).file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_else(|| File.clone());
				let Some(Facts) = read_link(path) else {
					Out.push(PinReport { file: File.clone(), facts: None, fate: Fate::Dead(Dead::NoTarget), app: None });
					continue;
				};
				let Fate = fate_of(&Facts, Disk);
				let App = (!matches!(Fate, Fate::Dead(_))).then(|| pinned_from_link(path, &Stem, &Facts, &Fate));
				match &Fate {
					Fate::Dead(Why) => log::debug!("dock: pin {File} left out: {Why:?}"),
					Fate::Moved(p) => log::debug!("dock: pin {File} stands for {} now", p.display()),
					Fate::Alive => {}
				}
				Out.push(PinReport { file: File.clone(), facts: Some(Facts), fate: Fate, app: App });
			}
			Slot::Packaged(Id) => {
				let App = packaged_name(&Id).map(|Name| PinnedApp {
					name: Name,
					aumid: Some(Id.to_lowercase()),
					exe: None,
					launch: Launch::Packaged(Id.clone()),
					icon: IconSource::Packaged(Id.clone()),
				});
				let Fate = if App.is_some() { Fate::Alive } else { Fate::Dead(Dead::TargetGone) };
				Out.push(PinReport { file: Id, facts: None, fate: Fate, app: App });
			}
		}
	}
	Out

}

pub fn read_pins() -> Vec<PinnedApp> {
	read_pins_checked().unwrap_or_default()
}

pub fn read_pins_checked() -> Option<Vec<PinnedApp>> {
	crate::sta::call(std::time::Duration::from_secs(15), || inspect_pins(&RealDisk).into_iter().filter_map(|R| R.app).collect())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn record_with(Texts: &[&str]) -> Vec<u8> {

		let mut Body = vec![0x14, 0x00, 0x1F, 0x80, 0x9B, 0xD4, 0x34, 0x42, 0x45];
		for T in Texts {
			Body.extend_from_slice(&[0x31, 0x00, 0x00, 0x00]);
			for U in T.encode_utf16() {
				Body.extend_from_slice(&U.to_le_bytes());
			}
			Body.extend_from_slice(&[0, 0, 0x11, 0, 0, 0]);
		}
		let mut V = vec![0x00];
		V.extend_from_slice(&(Body.len() as u32).to_le_bytes());
		V.extend(Body);
		V

	}

	fn blob(Records: &[&[&str]]) -> Vec<u8> {

		let mut V: Vec<u8> = Records.iter().flat_map(|R| record_with(R)).collect();
		V.push(0xFF);
		V

	}

	#[test]
	fn records_are_split_and_their_text_is_found() {

		let B = blob(&[&["foldwick.lnk"], &["Microsoft.WindowsStore_8wekyb3d8bbwe!App"], &["Google Chrome.lnk"]]);
		let Recs = parse_taskband(&B);
		assert_eq!(Recs.len(), 3);
		assert!(Recs[0].texts.iter().any(|t| t.ends_with("foldwick.lnk")));
		assert!(Recs[1].texts.iter().any(|t| t.contains("WindowsStore_8wekyb3d8bbwe!App")));
		assert!(Recs[2].texts.iter().any(|t| t.ends_with("Google Chrome.lnk")));

	}

	#[test]
	fn a_damaged_value_gives_what_came_before_the_damage() {

		let mut B = blob(&[&["a.lnk"], &["b.lnk"]]);
		B.truncate(B.len() - 12);
		assert_eq!(parse_taskband(&B).len(), 1);
		assert!(parse_taskband(&[]).is_empty());
		assert!(parse_taskband(&[0x07, 1, 2, 3]).is_empty(), "an unknown layout");
		assert!(parse_taskband(&[0x00, 0xFF, 0xFF, 0xFF, 0x7F]).is_empty(), "a length beyond the value");

	}

	#[test]
	fn aumids_are_cut_out_of_noisy_text() {

		assert_eq!(find_aumid("Microsoft.WindowsStore_8wekyb3d8bbwe!App").as_deref(), Some("Microsoft.WindowsStore_8wekyb3d8bbwe!App"));
		assert_eq!(find_aumid("%Microsoft.Windows.Photos_8wekyb3d8bbwe!App").as_deref(), Some("Microsoft.Windows.Photos_8wekyb3d8bbwe!App"));
		assert_eq!(find_aumid("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify").as_deref(), Some("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
		assert_eq!(
			find_aumid("TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store").as_deref(),
			Some("TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store")
		);
		assert_eq!(find_aumid("Chrome"), None);
		assert_eq!(find_aumid("Hello! World"), None);
		assert_eq!(find_aumid("Pkg_short!App"), None, "the publisher id is 13 characters");
		assert_eq!(find_aumid("!App"), None);

	}

	fn names(V: &[&str]) -> Vec<String> {
		V.iter().map(|S| S.to_string()).collect()
	}

	#[test]
	fn order_follows_the_records() {

		let Links = names(&["Firefox.lnk", "Google Chrome.lnk", "foldwick.lnk", "Task Manager.lnk"]);
		let B = blob(&[&["foldwick.lnk"], &["Microsoft.WindowsStore_8wekyb3d8bbwe!App"], &["Google Chrome.lnk"], &["Task Manager.lnk"], &["Firefox.lnk"]]);
		let Slots = order_pins(&Links, &parse_taskband(&B));
		assert_eq!(Slots, vec![Slot::Link(2), Slot::Packaged("Microsoft.WindowsStore_8wekyb3d8bbwe!App".into()), Slot::Link(1), Slot::Link(3), Slot::Link(0)]);

	}

	#[test]
	fn the_longest_name_wins_and_a_shortcut_is_used_once() {

		let Links = names(&["Chrome.lnk", "Google Chrome.lnk"]);
		let B = blob(&[&["Google Chrome.lnk"], &["Chrome.lnk"]]);
		assert_eq!(order_pins(&Links, &parse_taskband(&B)), vec![Slot::Link(1), Slot::Link(0)]);
		let B = blob(&[&["Chrome.lnk"], &["Chrome.lnk"]]);
		assert_eq!(order_pins(&Links, &parse_taskband(&B)), vec![Slot::Link(0), Slot::Link(1)], "the second record has nothing left to name; the rest comes last by name");

	}

	#[test]
	fn shortcuts_no_record_names_come_last_by_name_and_without_a_value_all_are_by_name() {

		let Links = names(&["b.lnk", "a.lnk", "c.lnk"]);
		let B = blob(&[&["c.lnk"]]);
		assert_eq!(order_pins(&Links, &parse_taskband(&B)), vec![Slot::Link(2), Slot::Link(1), Slot::Link(0)]);
		assert_eq!(order_pins(&Links, &[]), vec![Slot::Link(1), Slot::Link(0), Slot::Link(2)]);

	}

	#[test]
	fn matching_ignores_case_and_a_package_pinned_twice_counts_once() {

		let Links = names(&["Notepad++.lnk"]);
		let B = blob(&[&["notepad++.LNK"], &["Pkg.Name_abcdefghijklm!App"], &["Pkg.Name_abcdefghijklm!App"]]);
		assert_eq!(order_pins(&Links, &parse_taskband(&B)), vec![Slot::Link(0), Slot::Packaged("Pkg.Name_abcdefghijklm!App".into())]);

	}

	#[test]
	fn variables_in_an_icon_location_are_expanded() {

		let Look = |N: &str| match N.to_ascii_lowercase().as_str() {
			"windir" => Some(r"C:\WINDOWS".to_string()),
			_ => None,
		};
		assert_eq!(expand_vars(r"%windir%\system32\Taskmgr.exe", Look), r"C:\WINDOWS\system32\Taskmgr.exe");
		assert_eq!(expand_vars(r"%nothing%\x.exe", Look), r"%nothing%\x.exe", "unknown: as written");
		assert_eq!(expand_vars("100% sure", Look), "100% sure");
		assert_eq!(expand_vars("a%%b", Look), "a%%b");
		assert_eq!(expand_vars("%windir%%windir%", Look), r"C:\WINDOWSC:\WINDOWS");
		assert_eq!(expand_vars("", Look), "");

	}

	use std::collections::{BTreeMap, BTreeSet};

	#[derive(Default)]
	struct FakeDisk {
		files: BTreeSet<String>,
		registered: BTreeMap<String, String>,
		start: Vec<String>,
	}

	impl FakeDisk {
		fn with(Files: &[&str]) -> FakeDisk {
			FakeDisk { files: Files.iter().map(|F| F.to_string()).collect(), ..Default::default() }
		}
	}

	impl Disk for FakeDisk {
		fn exists(&self, p: &Path) -> bool {

			let S = p.to_string_lossy().to_lowercase();
			self.files.iter().any(|F| {
				let F = F.to_lowercase();
				F == S || F.starts_with(&format!("{S}\\"))
			})

		}

		fn folders(&self, Dir: &Path) -> Vec<String> {

			let Prefix = format!("{}\\", Dir.to_string_lossy().trim_end_matches('\\')).to_lowercase();
			let mut V: Vec<String> = Vec::new();
			for F in &self.files {
				if F.to_lowercase().starts_with(&Prefix)
					&& let Some((First, _)) = F[Prefix.len()..].split_once('\\')
					&& !V.iter().any(|X: &String| X == First)
				{
					V.push(First.to_string());
				}
			}
			V

		}

		fn registered(&self, ExeName: &str) -> Option<PathBuf> {
			self.registered.get(&ExeName.to_lowercase()).map(PathBuf::from)
		}

		fn start_menu(&self, ExeName: &str) -> Vec<PathBuf> {
			self.start.iter().filter(|S| S.to_lowercase().ends_with(&format!("\\{}", ExeName.to_lowercase()))).map(PathBuf::from).collect()
		}
	}

	fn facts(Target: &str) -> LinkFacts {
		LinkFacts { target: PathBuf::from(Target), ..Default::default() }
	}

	#[test]
	fn a_removed_store_apps_pin_is_not_an_unreadable_shortcut() {

		let Report = |File: &str, facts: Option<LinkFacts>, Fate: Fate| PinReport { file: File.into(), facts, fate: Fate, app: None };
		assert!(Report("Broken.lnk", None, Fate::Dead(Dead::NoTarget)).unreadable(), "a shortcut that could not be read");
		assert!(!Report("Gone.App_8wekyb3d8bbwe!App", None, Fate::Dead(Dead::TargetGone)).unreadable(), "a Store app that was removed was read: it is gone");
		assert!(!Report("Old.lnk", Some(facts(r"C:\Gone\old.exe")), Fate::Dead(Dead::TargetGone)).unreadable(), "a shortcut to a removed program was read");

	}

	#[test]
	fn a_program_that_moved_to_the_next_years_folder_is_found_there() {

		let Disk = FakeDisk::with(&[r"C:\Program Files\Adobe\Adobe Photoshop 2027\Photoshop.exe", r"C:\Program Files\Adobe\Adobe Illustrator 2027\Support Files\Contents\Windows\Illustrator.exe", r"C:\Program Files\Adobe\Adobe After Effects 2027\Support Files\AfterFX.exe", r"C:\Program Files\Adobe\Adobe After Effects 2026\Support Files\readme.txt", r"C:\Program Files\Adobe\Adobe Lightroom CC\lightroom.exe"]);
		assert_eq!(fate_of(&facts(r"C:\Program Files\Adobe\Adobe Photoshop 2026\Photoshop.exe"), &Disk), Fate::Moved(PathBuf::from(r"C:\Program Files\Adobe\Adobe Photoshop 2027\Photoshop.exe")));
		assert_eq!(fate_of(&facts(r"C:\Program Files\Adobe\Adobe Illustrator 2026\Support Files\Contents\Windows\Illustrator.exe"), &Disk), Fate::Moved(PathBuf::from(r"C:\Program Files\Adobe\Adobe Illustrator 2027\Support Files\Contents\Windows\Illustrator.exe")), "the folder that changes is above a deeper path");
		assert_eq!(fate_of(&facts(r"C:\Program Files\Adobe\Adobe After Effects 2026\Support Files\AfterFX.exe"), &Disk), Fate::Moved(PathBuf::from(r"C:\Program Files\Adobe\Adobe After Effects 2027\Support Files\AfterFX.exe")), "an old folder that is still there without the program does not hold the pin back");
		assert_eq!(fate_of(&facts(r"C:\Program Files\Adobe\Adobe Lightroom CC\lightroom.exe"), &Disk), Fate::Alive);

	}

	#[test]
	fn the_newest_version_wins_and_its_path_must_exist() {

		let Disk = FakeDisk::with(&[r"C:\Program Files\Adobe\Adobe Photoshop 2027\Photoshop.exe", r"C:\Program Files\Adobe\Adobe Photoshop 2025\Photoshop.exe", r"C:\Program Files\Adobe\Adobe Photoshop 2028\Other.exe"]);
		assert_eq!(newer_install(Path::new(r"C:\Program Files\Adobe\Adobe Photoshop 2026\Photoshop.exe"), &Disk), Some(PathBuf::from(r"C:\Program Files\Adobe\Adobe Photoshop 2027\Photoshop.exe")), "2028 has no Photoshop.exe, 2025 is older");
		let none = FakeDisk::with(&[r"C:\Program Files\Adobe\Adobe Lightroom CC\lightroom.exe"]);
		assert_eq!(newer_install(Path::new(r"C:\Program Files\Adobe\Adobe Photoshop 2026\Photoshop.exe"), &none), None);
		assert_eq!(newer_install(Path::new(r"C:\Tools\x64\tool.exe"), &FakeDisk::with(&[r"C:\Tools\tool32\tool.exe"])), None);
		let d = FakeDisk::with(&[r"C:\a\App 9\x.exe", r"C:\a\App 10\x.exe"]);
		assert_eq!(newer_install(Path::new(r"C:\a\App 8\x.exe"), &d), Some(PathBuf::from(r"C:\a\App 10\x.exe")));

	}

	#[test]
	fn a_program_registered_with_windows_or_in_the_start_menu_is_found_when_no_folder_has_it() {

		let mut Disk = FakeDisk::with(&[r"D:\Apps\Photo Tool\ptool.exe", r"E:\Other\Photo Tool\ptool.exe"]);
		Disk.registered.insert("ptool.exe".into(), r"D:\Apps\Photo Tool\ptool.exe".into());
		assert_eq!(fate_of(&facts(r"C:\Old\Photo Tool\ptool.exe"), &Disk), Fate::Moved(PathBuf::from(r"D:\Apps\Photo Tool\ptool.exe")), "App Paths first");
		Disk.registered.clear();
		Disk.start = vec![r"D:\Apps\Photo Tool\ptool.exe".into(), r"E:\Other\Photo Tool\ptool.exe".into(), r"E:\Other\Photo Tool\another.exe".into()];
		assert_eq!(fate_of(&facts(r"E:\Gone\Photo Tool\ptool.exe"), &Disk), Fate::Moved(PathBuf::from(r"E:\Other\Photo Tool\ptool.exe")), "the Start menu entry closest to the old place");
		Disk.start.clear();
		Disk.registered.insert("ptool.exe".into(), r"Z:\nowhere\ptool.exe".into());
		assert_eq!(fate_of(&facts(r"C:\Old\Photo Tool\ptool.exe"), &Disk), Fate::Dead(Dead::TargetGone));

	}

	#[test]
	fn a_program_of_the_same_file_name_in_another_folder_is_another_program() {

		let mut Disk = FakeDisk::with(&[r"C:\Users\x\AppData\Local\Slack\Update.exe"]);
		Disk.start = vec![r"C:\Users\x\AppData\Local\Slack\Update.exe".into()];
		assert_eq!(fate_of(&facts(r"C:\Users\x\AppData\Local\Discord\Update.exe"), &Disk), Fate::Dead(Dead::TargetGone));
		let mut Disk = FakeDisk::with(&[r"D:\Apps\Discord\Update.exe"]);
		Disk.start = vec![r"D:\Apps\Discord\Update.exe".into()];
		assert_eq!(fate_of(&facts(r"C:\Users\x\AppData\Local\Discord\Update.exe"), &Disk), Fate::Moved(PathBuf::from(r"D:\Apps\Discord\Update.exe")));

	}

	#[test]
	fn a_program_that_is_gone_without_a_trace_is_dead() {
		assert_eq!(fate_of(&facts(r"C:\Program Files\Adobe\Adobe Photoshop 2026\Photoshop.exe"), &FakeDisk::default()), Fate::Dead(Dead::TargetGone));
	}

	#[test]
	fn a_program_whose_icon_file_is_gone_stays_pinned_with_its_own_icon() {

		let Target = r"C:\Program Files\Blackmagic Design\DaVinci Resolve\Resolve.exe";
		let Icon = r"C:\WINDOWS\Installer\{B304CB42-340D-45FA-9769-2F229011B682}\ResolveIcon.exe";
		let Davinci = LinkFacts { target: PathBuf::from(Target), icon_file: Icon.into(), ..Default::default() };
		assert_eq!(fate_of(&Davinci, &FakeDisk::with(&[Target])), Fate::Alive);
		assert_eq!(fate_of(&Davinci, &FakeDisk::with(&[Target, Icon])), Fate::Alive);
		let p = pinned_from_link(Path::new(r"C:\pins\DaVinci Resolve.lnk"), "DaVinci Resolve", &Davinci, &Fate::Alive);
		assert_eq!(p.icon, IconSource::File(PathBuf::from(Target)));
		for Loc in ["", r"%windir%\system32\Taskmgr.exe", "shell32.dll"] {
			let F = LinkFacts { icon_file: Loc.into(), ..Davinci.clone() };
			assert_eq!(fate_of(&F, &FakeDisk::with(&[Target])), Fate::Alive, "{Loc:?}");
		}
		let Tm = LinkFacts { target: PathBuf::from(r"C:\WINDOWS\system32\taskmgr.exe"), icon_file: r"C:\WINDOWS\system32\Taskmgr.exe".into(), icon_index: -30651, ..Default::default() };
		assert_eq!(fate_of(&Tm, &FakeDisk::with(&[r"C:\WINDOWS\system32\taskmgr.exe"])), Fate::Alive);

	}

	#[test]
	fn a_shortcut_without_a_target_lives_by_its_app_id() {

		let Packaged = LinkFacts { aumid: Some("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".into()), ..Default::default() };
		assert_eq!(fate_of(&Packaged, &FakeDisk::default()), Fate::Alive);
		assert_eq!(fate_of(&LinkFacts::default(), &FakeDisk::default()), Fate::Dead(Dead::NoTarget));

	}

	#[test]
	fn a_moved_pin_is_started_where_it_is_and_matches_the_running_program() {

		let F = LinkFacts { target: PathBuf::from(r"C:\Program Files\Adobe\Adobe Photoshop 2026\Photoshop.exe"), args: "--safe".into(), ..Default::default() };
		let Fate = Fate::Moved(PathBuf::from(r"C:\Program Files\Adobe\Adobe Photoshop 2027\Photoshop.exe"));
		let p = pinned_from_link(Path::new(r"C:\pins\Adobe Photoshop 2026.lnk"), "Adobe Photoshop 2026", &F, &Fate);
		assert_eq!(p.exe.as_deref(), Some(r"C:\Program Files\Adobe\Adobe Photoshop 2027\Photoshop.exe".to_lowercase().as_str()), "the running Photoshop 2027 is this pin's window");
		assert_eq!(p.launch, Launch::Exe { path: PathBuf::from(r"C:\Program Files\Adobe\Adobe Photoshop 2027\Photoshop.exe"), args: "--safe".into() });
		assert_eq!(p.icon, IconSource::File(PathBuf::from(r"C:\Program Files\Adobe\Adobe Photoshop 2027\Photoshop.exe")));
		let F = LinkFacts { target: PathBuf::from(r"C:\Program Files\Adobe\Adobe Photoshop 2027\Photoshop.exe"), ..Default::default() };
		let p = pinned_from_link(Path::new(r"C:\pins\p.lnk"), "P", &F, &Fate::Alive);
		assert_eq!(p.launch, Launch::Link(PathBuf::from(r"C:\pins\p.lnk")));

	}

	#[test]
	fn url_shortcut_is_parsed_with_identity_and_icon() {

		let Raw = "\u{feff}[Other]\r\nURL=https://ignored.example\r\n[InternetShortcut]\r\nURL=steam://rungameid/2694490\r\nIconFile=C:\\Steam\\poe2.ico\r\nIconIndex=2\r\n";
		let (Url, Facts) = parse_url_shortcut(Raw).unwrap();
		assert_eq!(Url, "steam://rungameid/2694490");
		assert_eq!(Facts.aumid.as_deref(), Some("foldwick:url:steam://rungameid/2694490"));
		assert_eq!(Facts.icon_file, r"C:\Steam\poe2.ico");
		assert_eq!(Facts.icon_index, 2);
		assert!(parse_url_shortcut("[InternetShortcut]\r\nIconIndex=0\r\n").is_none());
		assert!(parse_url_shortcut("[Other]\r\nURL=steam://rungameid/1\r\n").is_none());

	}

	#[test]
	fn versions_are_numbers_and_shapes_ignore_case() {

		assert_eq!(skeleton("Adobe Photoshop 2026"), skeleton("adobe photoshop 2027"));
		assert_ne!(skeleton("Adobe Photoshop 2026"), skeleton("Adobe Illustrator 2026"));
		assert_eq!(version_key("Adobe Photoshop 2027"), vec![2027]);
		assert_eq!(version_key("App 1.10.2"), vec![1, 10, 2]);
		assert!(version_key("App 10") > version_key("App 9"));

	}

	#[test]
	fn the_real_pins_each_have_a_fate() {
		for R in inspect_pins(&RealDisk) {
			assert_eq!(R.app.is_some(), !matches!(R.fate, Fate::Dead(_)), "{}: {:?}", R.file, R.fate);
		}
	}

	#[test]
	fn reads_the_real_pins() {

		let Pins = read_pins();
		eprintln!("{} pins: {:?}", Pins.len(), Pins.iter().map(|p| p.name.as_str()).collect::<Vec<_>>());
		for p in &Pins {
			assert!(!p.name.is_empty());
			if let Launch::Link(L) = &p.launch {
				assert!(L.exists());
			}
		}

	}
}
