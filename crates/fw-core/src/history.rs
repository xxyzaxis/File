use std::path::{Path, PathBuf};
use crate::hyperdrive::{CloudPath, is_cloud};

pub static HOME_AS_THIS_PC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Location {
	Home,
	Path(PathBuf),
	RecycleBin,
	Search { root: PathBuf, query: String },
	Settings,
	Tag(u32),
	Library { file: PathBuf, name: String },
	Shell { parsing: String, name: String },
	DiskUsage(PathBuf),
	Downloads,
	WhatsNew,
}

impl Location {
	pub fn this_pc() -> Self {
		Self::Shell { parsing: "::{20d04fe0-3aea-1069-a2d8-08002b30309d}".into(), name: String::new() }
	}

	pub fn is_this_pc(&self) -> bool {
		matches!(self, Self::Shell { parsing, .. } if parsing.trim_end_matches('\\').eq_ignore_ascii_case("::{20d04fe0-3aea-1069-a2d8-08002b30309d}"))
	}

	pub fn from_shell_name(S: &str) -> Option<Location> {

		if let Some(Search) = Location::from_search_ms(S) {
			return Some(Search);
		}
		#[cfg(windows)]
		if !S.trim().trim_matches('"').ends_with(['\\', '/'])
			&& let Some(Place) = Self::from_saved_search_file(Path::new(S.trim().trim_matches('"')))
		{
			return Some(Place);
		}
		let S = S.trim().trim_matches('"').trim_end_matches('\\').to_ascii_lowercase();
		match S.as_str() {
			"::{20d04fe0-3aea-1069-a2d8-08002b30309d}" | "shell:mycomputerfolder" | "shell:::{20d04fe0-3aea-1069-a2d8-08002b30309d}" => Some(Self::this_pc()),
			HOME_SHELL_PARSING | "::{679f85cb-0220-4080-b29b-5540cc05aab6}" => Some(Self::Home),
			"::{645ff040-5081-101b-9f08-00aa002f954e}" | "shell:recyclebinfolder" | "shell:::{645ff040-5081-101b-9f08-00aa002f954e}" => {
				Some(Location::RecycleBin)
			}
			"foldwick:downloads" => Some(Location::Downloads),
			"foldwick:settings" => Some(Location::Settings),
			_ => None,
		}

	}

	pub fn from_saved_search_file(path: &Path) -> Option<Location> {

		if !cfg!(windows) || !path.is_absolute() || !path.extension().is_some_and(|E| E.eq_ignore_ascii_case("search-ms")) {
			return None;
		}
		let Name = path.file_stem()?.to_string_lossy().into_owned();
		Some(Self::Shell { parsing: path.to_string_lossy().into_owned(), name: Name })

	}

	pub fn from_search_ms(S: &str) -> Option<Location> {

		let S = S.trim().trim_matches('"');
		let Rest = S.get(..10).filter(|P| P.eq_ignore_ascii_case("search-ms:")).map(|_| &S[10..])?;
		let (mut Query, mut Root) = (None, None);
		for Part in Rest.split('&') {
			let (K, V) = Part.split_once('=').unwrap_or((Part, ""));
			let V = percent_decode(V);
			match K.to_ascii_lowercase().as_str() {
				"query" => Query = Some(V),
				"crumb" if Root.is_none() => {
					if let Some(Loc) = V.get(..9).filter(|P| P.eq_ignore_ascii_case("location:")).map(|_| &V[9..]) {
						Root = Some(PathBuf::from(Loc));
					}
				}
				_ => {}
			}
		}
		let Query = Query.filter(|Q| !Q.trim().is_empty())?;
		Some(Location::Search { root: Root?, query: Query.trim().to_string() })

	}

	pub fn cleaned(self) -> Location {
		match self {
			Location::Path(P) => Location::Path(clean_path(&P)),
			Location::Search { root: Root, query: Query } => Location::Search { root: clean_path(&Root), query: Query },
			Location::DiskUsage(P) => Location::DiskUsage(clean_path(&P)),
			Other => Other,
		}
	}

	pub fn cloud_address(&self) -> Option<&Path> {
		match self {
			Location::Path(P) if cfg!(windows) && is_cloud(P) => Some(P),
			_ => None,
		}
	}

	pub fn path(&self) -> Option<&Path> {
		match self {
			Location::Path(P) | Location::Search { root: P, .. } if cfg!(windows) && is_cloud(P) => None,
			Location::Path(P) => Some(P),
			Location::Search { root: Root, .. } if !Root.as_os_str().is_empty() => Some(Root),
			_ => None,
		}
	}

	pub fn parent(&self) -> Option<Location> {

		if let Some(P) = self.cloud_address() {
			return Some(CloudPath::parse(P).and_then(|C| C.parent()).map_or(Self::Home, |C| Self::Path(C.address())));
		}
		match self {
			Location::Path(P) if unc_share_root(P).is_some() => unc_share_root(P).map(Location::Path),
			Location::Path(P) if is_site_root(P) => Some(Location::Home),
			Location::Path(P) => match P.parent() {
				Some(Par) if !Par.as_os_str().is_empty() => Some(Location::Path(Par.to_path_buf())),
				_ if P.has_root() && matches!(P.components().next(), Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))) => Some(Self::this_pc()),
				_ => Some(Location::Home),
			},
			Location::Search { root: Root, .. } => Some(Location::Path(Root.clone())),
			Location::DiskUsage(P) => Some(Location::Path(P.clone())),
			Location::RecycleBin | Location::Settings | Location::Tag(_) | Location::Library { .. } | Location::Downloads | Location::WhatsNew => {
				Some(Location::Home)
			}
			Location::Shell { parsing: Parsing, .. } if Self::from_saved_search_file(Path::new(Parsing)).is_some() => {
				Path::new(Parsing).parent().map(|P| Location::Path(P.to_path_buf()))
			}
			Location::Shell { parsing: Parsing, .. } => Some(shell_parent(Parsing)),
			Location::Home => None,
		}

	}

	pub fn title(&self) -> String {
		match self {
			Location::Home if HOME_AS_THIS_PC.load(std::sync::atomic::Ordering::Relaxed) => "Bu bilgisayar".into(),
			Location::Home => "Ana Sayfa".into(),
			Location::RecycleBin => "Geri Dönüşüm Kutusu".into(),
			Location::Settings => "Ayarlar".into(),
			Location::Tag(_) => "Etiket".into(),
			Location::Search { query: Query, .. } => crate::tr::tr("Arama: {query}").replace("{query}", Query),
			Location::Library { name: Name, .. } => Name.clone(),
			Location::Shell { parsing: Parsing, name: Name } if Name.is_empty() && Parsing.eq_ignore_ascii_case("::{20d04fe0-3aea-1069-a2d8-08002b30309d}") => "Bu bilgisayar".into(),
			Location::Shell { parsing: Parsing, name: Name } if Name.is_empty() => shell_last_segment(Parsing).to_string(),
			Location::Shell { name: Name, .. } => Name.clone(),
			Location::DiskUsage(P) => crate::tr::tr("Disk kullanımı — {name}").replace("{name}", &display_name(P)),
			Location::Downloads => "HyperDownload".into(),
			Location::WhatsNew => "Yenilikler".into(),
			Location::Path(P) => display_name(P),
		}
	}
}

pub fn shell_last_segment(Parsing: &str) -> &str {

	let T = Parsing.trim_end_matches('\\');
	T.rsplit('\\').next().unwrap_or(T)

}

pub const HOME_SHELL_PARSING: &str = "::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}";

pub fn shell_parent(Parsing: &str) -> Location {

	let T = Parsing.trim_end_matches('\\');
	let Up = match T.rfind('\\') {
		None => "",
		Some(Cut) => {
			let Head = &T[..Cut];
			if Head.ends_with(r"\\?") || Head.ends_with('\\') {
				Head.trim_end_matches(['?', '\\'])
			} else {
				Head
			}
		}
	};
	if Up.is_empty() {
		return Location::Home;
	}
	if Up.eq_ignore_ascii_case("::{20d04fe0-3aea-1069-a2d8-08002b30309d}") {
		return Location::this_pc();
	}
	Location::Shell { parsing: Up.to_string(), name: String::new() }

}

fn is_site_root(P: &Path) -> bool {

	let Some(S) = P.to_str() else { return false };
	let S = S.replace('\\', "/");
	let Some((Scheme, Rest)) = S.split_once("://") else { return false };
	if !matches!(Scheme.to_ascii_lowercase().as_str(), "ftp" | "ftps" | "sftp") {
		return false;
	}
	!Rest.is_empty() && !Rest.trim_end_matches('/').contains('/')

}

fn unc_share_root(P: &Path) -> Option<PathBuf> {

	let S = P.to_str()?.trim_end_matches('\\');
	let Rest = S.strip_prefix(r"\\")?;
	if Rest.starts_with(['?', '.']) {
		return None;
	}
	let (Server, Share) = Rest.split_once('\\')?;
	if Server.eq_ignore_ascii_case("wsl$") || Server.eq_ignore_ascii_case("wsl.localhost") {
		return None;
	}
	(!Server.is_empty() && !Share.is_empty() && !Share.contains('\\')).then(|| PathBuf::from(format!(r"\\{Server}")))

}

pub fn pin_name(P: &Path) -> String {

	let Share = P.to_str().and_then(|S| {
		let Rest = S.trim_end_matches('\\').strip_prefix(r"\\")?;
		if Rest.starts_with(['?', '.']) {
			return None;
		}
		let (Server, Share) = Rest.split_once('\\')?;
		(!Server.is_empty() && !Share.is_empty() && !Share.contains('\\')).then(|| Share.to_string())
	});
	Share.unwrap_or_else(|| display_name(P))

}

pub fn display_name(P: &Path) -> String {

	if cfg!(windows) && let Some(Folder) = CloudPath::parse(P) {
		return Folder.name().to_string();
	}
	match P.file_name() {
		Some(N) => redact_credentials(&N.to_string_lossy()),
		None => {
			let Trimmed = P.to_string_lossy();
			let Trimmed = Trimmed.trim_end_matches(['\\', '/']);
			#[cfg(unix)]
			if Trimmed.is_empty() && !P.as_os_str().is_empty() {
				return "/".to_string();
			}
			redact_credentials(Trimmed)
		}
	}

}

pub fn redact_credentials(S: &str) -> String {

	let (Scheme, Rest) = match S.find("://") {
		Some(I) => (&S[..I + 3], &S[I + 3..]),
		None => ("", S),
	};
	let AuthEnd = Rest.find(['/', '\\']).unwrap_or(Rest.len());
	let Authority = &Rest[..AuthEnd];
	match Authority.rfind('@') {
		Some(At) => {
			let Userinfo = &Authority[..At];
			match Userinfo.find(':') {
				Some(Colon) => format!("{Scheme}{}{}", &Userinfo[..Colon], &Rest[At..]),
				None => S.to_string(),
			}
		}
		None => S.to_string(),
	}

}

pub fn came_from(From: &Location, To: &Location) -> Option<String> {

	if From.cloud_address().is_some() && From.parent().as_ref() == Some(To) {
		return child_toward(From, To);
	}
	let (Child, Parent) = (From.path()?, To.path()?);
	let Spelled = |P: &std::path::Path| P.to_string_lossy().trim_end_matches(['\\', '/']).to_ascii_lowercase();
	if Spelled(Child.parent()?) != Spelled(Parent) {
		return None;
	}
	Some(Child.file_name()?.to_string_lossy().into_owned())

}

pub fn child_toward(From: &Location, To: &Location) -> Option<String> {

	if let Some(Address) = From.cloud_address() {
		let From = CloudPath::parse(Address)?;
		let To = CloudPath::parse(To.cloud_address()?)?;
		if From.remote() != To.remote() {
			return None;
		}
		let Rest = if To.path().is_empty() { From.path() } else { From.path().strip_prefix(To.path())?.strip_prefix('/')? };
		return Rest.split('/').next().filter(|S| !S.is_empty()).map(str::to_owned);
	}
	let (From, To) = (From.path()?, To.path()?);
	let Spelled = |P: &std::path::Path| P.to_string_lossy().trim_end_matches(['\\', '/']).to_ascii_lowercase();
	let Target = Spelled(To);
	From.ancestors().find(|A| A.parent().is_some_and(|P| Spelled(P) == Target)).and_then(|A| Some(A.file_name()?.to_string_lossy().into_owned()))

}

#[derive(Debug, Clone)]
pub struct History {
	back: Vec<Location>,
	current: Location,
	forward: Vec<Location>,
}

impl History {
	pub fn new(Start: Location) -> Self {
		Self { back: Vec::new(), current: Start.cleaned(), forward: Vec::new() }
	}
	pub fn current(&self) -> &Location {
		&self.current
	}
	pub fn navigate(&mut self, To: Location) {

		let To = To.cleaned();
		if To == self.current {
			return;
		}
		let Prev = std::mem::replace(&mut self.current, To);
		self.back.push(Prev);
		if self.back.len() > 200 {
			self.back.remove(0);
		}
		self.forward.clear();

	}
	pub fn replace_current(&mut self, To: Location) {

		self.current = To.cleaned();
		if self.back.last() == Some(&self.current) {
			self.back.pop();
		}

	}
	pub fn can_back(&self) -> bool {
		!self.back.is_empty()
	}
	pub fn can_forward(&self) -> bool {
		!self.forward.is_empty()
	}
	pub fn back(&mut self) -> Option<&Location> {

		let Prev = self.back.pop()?;
		let Cur = std::mem::replace(&mut self.current, Prev);
		self.forward.push(Cur);
		Some(&self.current)

	}
	pub fn back_entries(&self) -> impl Iterator<Item = &Location> {
		self.back.iter().rev()
	}
	pub fn forward_entries(&self) -> impl Iterator<Item = &Location> {
		self.forward.iter().rev()
	}
	pub fn back_n(&mut self, N: usize) -> bool {

		let mut Moved = false;
		for _ in 0..N {
			Moved |= self.back().is_some();
		}
		Moved

	}
	pub fn forward_n(&mut self, N: usize) -> bool {

		let mut Moved = false;
		for _ in 0..N {
			Moved |= self.forward().is_some();
		}
		Moved

	}
	pub fn forward(&mut self) -> Option<&Location> {

		let Next = self.forward.pop()?;
		let Cur = std::mem::replace(&mut self.current, Next);
		self.back.push(Cur);
		Some(&self.current)

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn this_pc_is_only_the_folder_itself() {

		assert!(Location::this_pc().is_this_pc());
		assert!(Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\".into(), name: "Bu bilgisayar".into() }.is_this_pc());
		assert!(!Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\?\usb#phone".into(), name: String::new() }.is_this_pc());
		assert!(!Location::Home.is_this_pc());
		assert!(!Location::Path(PathBuf::from(r"C:\")).is_this_pc());

	}

	#[test]
	fn a_replaced_entry_leaves_no_trace_for_back() {

		let C = Location::Path(PathBuf::from(r"C:\"));
		let mut H = History::new(Location::Home);
		H.navigate(C.clone());
		H.navigate(Location::this_pc());
		H.replace_current(Location::Home);
		assert_eq!(H.current(), &Location::Home);
		assert!(H.back().is_some());
		assert_eq!(H.current(), &C, "Back from Home goes to the drive, not into This PC again");
		let mut H = History::new(Location::Home);
		H.navigate(Location::this_pc());
		H.replace_current(Location::Home);
		assert!(!H.can_back(), "no Home -> Home step");

	}

	#[test]
	fn desktop_icons_open_here() {

		assert_eq!(Location::from_shell_name("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), Some(Location::this_pc()));
		assert_eq!(Location::from_shell_name("\"::{645FF040-5081-101B-9F08-00AA002F954E}\""), Some(Location::RecycleBin));
		assert_eq!(Location::from_shell_name("shell:RecycleBinFolder"), Some(Location::RecycleBin));
		assert_eq!(Location::from_shell_name("shell:MyComputerFolder"), Some(Location::this_pc()));
		assert_eq!(Location::from_shell_name("::{679F85CB-0220-4080-B29B-5540CC05AAB6}"), Some(Location::Home));
		assert_eq!(Location::from_shell_name("::{26EE0668-A00A-44D7-9371-BEB064C98683}"), None);
		assert_eq!(Location::from_shell_name(r"C:\Windows"), None);

	}

	#[test]
	fn shell_locations_go_up_the_namespace() {

		let Sh = |P: &str| Location::Shell { parsing: P.into(), name: String::new() };
		let Pc = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
		assert_eq!(Sh("::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}").parent(), Some(Location::Home));
		let Dev = format!(r"{Pc}\\?\usb#vid_04e8&pid_6860#abc#{{6ac27878-a6fa-4155-ba85-f98f491d4f33}}");
		assert_eq!(Sh(&Dev).parent(), Some(Location::this_pc()));
		let Storage = format!(r"{Dev}\SID-{{10001,,128}}");
		let Dcim = format!(r"{Storage}\{{0001}}");
		assert_eq!(Sh(&Dcim).parent(), Some(Sh(&Storage)));
		assert_eq!(Sh(&Storage).parent(), Some(Sh(&Dev)));
		assert_eq!(Sh(&format!(r"{Storage}\")).parent(), Some(Sh(&Dev)));
		assert_eq!(Sh(r"::{A}\Docs").parent(), Some(Sh("::{A}")));

	}

	#[cfg(windows)]
	#[test]
	fn saved_search_files_are_shell_locations() {

		let path = r"C:\Users\x\Saved Searches\Pictures.SEARCH-MS";
		let Loc = Location::Shell { parsing: path.into(), name: "Pictures".into() };
		assert_eq!(Location::from_shell_name(path), Some(Loc.clone()));
		assert_eq!(Loc.parent(), Some(Location::Path(PathBuf::from(r"C:\Users\x\Saved Searches"))));
		assert_eq!(Location::from_shell_name(r"C:\Users\x\Pictures.search-ms.txt"), None);
		assert_eq!(Location::from_shell_name("Pictures.search-ms"), None);
		assert_eq!(Location::from_shell_name(r"C:\Users\x\Pictures.search-ms\"), None);
		assert_eq!(Location::from_shell_name(r#""C:\Users\x\Saved Searches\Pictures.SEARCH-MS""#), Some(Loc.clone()));
		assert_eq!(Location::from_shell_name(r"C:\Users\x\Pictures.library-ms"), None);

	}

	#[test]
	fn shell_titles() {

		let L = |Name: &str| Location::Shell { parsing: r"::{A}\Foo".into(), name: Name.into() };
		assert_eq!(L("Internal storage").title(), "Internal storage");
		assert_eq!(L("").title(), "Foo");
		assert_eq!(L("x").path(), None);
		assert_eq!(L("x").cleaned(), L("x"));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn non_ascii_paths_do_not_panic() {

		let Up = |S: &str| Location::Path(PathBuf::from(S)).parent();
		assert_eq!(Up(r"C:\Öğrenci\x"), Some(Location::Path(PathBuf::from(r"C:\Öğrenci"))));
		assert_eq!(Up(r"C:\aaç"), Some(Location::Path(PathBuf::from(r"C:\"))));
		assert_eq!(Up(r"\\wsl.localhost\Ubuntu"), Some(Location::Home));
		assert_eq!(Up("ftp://host"), Some(Location::Home));

	}

	#[cfg(windows)]
	#[test]
	fn cloud_history_keeps_the_root_out_of_file_operations() {

		let Root = Location::Path("rclone:Work:".into());
		let Photos = Location::Path("rclone:Work:Photos".into());
		let mut History = History::new(Root.clone());
		History.navigate(Location::Path(r"RCLONE:Work:\Photos\İzmir".into()));
		assert_eq!(History.current().parent(), Some(Photos.clone()));
		assert_eq!(Photos.parent(), Some(Root.clone()));
		assert_eq!(Root.parent(), Some(Location::Home));
		assert_eq!(child_toward(History.current(), &Root).as_deref(), Some("Photos"));
		assert_eq!(came_from(History.current(), &Photos).as_deref(), Some("İzmir"));
		assert_eq!(Photos.title(), "Photos");
		History.back();
		assert_eq!(History.current(), &Root);
		History.forward();
		assert_eq!(History.current(), &Location::Path("rclone:Work:Photos/İzmir".into()));
		assert!(History.current().path().is_none());
		assert!(Location::Path("rclone:C:foo".into()).path().is_none());

	}

	#[test]
	fn url_site_roots_go_home() {

		let Up = |S: &str| Location::Path(PathBuf::from(S)).parent();
		for Root in ["ftp://host", "ftps://host/", "sftp://user@host:22", "SFTP://HOST"] {
			assert_eq!(Up(Root), Some(Location::Home), "{Root} is the top of a site");
		}
		assert_eq!(Up("ftps://host/dir"), Some(Location::Path(PathBuf::from("ftps://host"))));
		assert_eq!(Up("sftp://host/a/b"), Some(Location::Path(PathBuf::from("sftp://host/a"))));

	}

	#[test]
	fn redacts() {

		assert_eq!(redact_credentials("ftp://u:pw@h/x"), "ftp://u@h/x");
		assert_eq!(redact_credentials("ftp://u@h/x"), "ftp://u@h/x");
		assert_eq!(redact_credentials("u:pw@h"), "u@h");
		assert_eq!(redact_credentials(r"C:\a@b:c"), r"C:\a@b:c");

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn unc_up() {

		let Up = |S: &str| Location::Path(PathBuf::from(S)).parent();
		assert_eq!(Up(r"\\nas\share"), Some(Location::Path(PathBuf::from(r"\\nas"))));
		assert_eq!(Up(r"\\nas\share\"), Some(Location::Path(PathBuf::from(r"\\nas"))));
		assert_eq!(Up(r"\\nas\share\dir"), Some(Location::Path(PathBuf::from(r"\\nas\share\"))));
		assert_eq!(Up(r"C:\x"), Some(Location::Path(PathBuf::from(r"C:\"))));

	}

	#[test]
	fn back_forward() {

		let mut H = History::new(Location::Home);
		H.navigate(Location::Path("C:\\".into()));
		H.navigate(Location::Path("C:\\Users".into()));
		assert_eq!(H.back(), Some(&Location::Path("C:\\".into())));
		assert!(H.can_forward());
		H.navigate(Location::Path("D:\\".into()));
		assert!(!H.can_forward());
		assert_eq!(H.back(), Some(&Location::Path("C:\\".into())));
		assert_eq!(H.back(), Some(&Location::Home));
		assert_eq!(H.back(), None);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn parent_of_drive_root_is_this_pc() {

		assert_eq!(Location::Path("C:\\".into()).parent(), Some(Location::this_pc()));
		assert_eq!(
			Location::Path("C:\\Users".into()).parent(),
			Some(Location::Path("C:\\".into()))
		);
		assert_eq!(display_name(Path::new("C:\\")), "C:");

	}

	#[test]
	fn a_pinned_share_root_is_called_by_its_share() {

		assert_eq!(pin_name(Path::new(r"\\DXP6800PRO-314B\docker")), "docker");
		assert_eq!(pin_name(Path::new(r"\\nas\media\")), "media");
		assert_eq!(pin_name(Path::new(r"\\nas\media\Films")), display_name(Path::new(r"\\nas\media\Films")));
		assert_eq!(pin_name(Path::new(r"\\?\C:\x")), display_name(Path::new(r"\\?\C:\x")));
		assert_eq!(pin_name(Path::new(r"\\nas")), display_name(Path::new(r"\\nas")));

	}
}

pub fn clean_path(P: &Path) -> PathBuf {

	const B: char = '\\';
	let Some(S) = P.to_str() else { return P.to_path_buf() };
	if cfg!(windows) && is_cloud(P) {
		return CloudPath::parse(P).map_or_else(|| P.to_path_buf(), |C| C.address());
	}
	let Lower = S.to_ascii_lowercase();
	let Verbatim = S.starts_with("\\\\?\\") || S.starts_with("\\\\.\\");
	if S.contains("://") || Lower.starts_with("shell:") || S.starts_with("::") || Verbatim {
		return P.to_path_buf();
	}
	#[cfg(unix)]
	if S.starts_with('/') {
		return clean_unix_path(S);
	} else if !S.starts_with("\\\\") && !(S.len() >= 2 && S.as_bytes()[1] == b':') {
		return P.to_path_buf();
	}
	let S = S.replace('/', "\\");
	let (Prefix, Rest) = if let Some(Body) = S.strip_prefix("\\\\") {
		let mut It = Body.split(B).filter(|X| !X.is_empty());
		match (It.next(), It.next()) {
			(Some(Server), Some(Share)) => {
				let AfterServer = Body.find(Server).map_or(Body.len(), |I| I + Server.len());
				let AfterShare = Body[AfterServer..].find(Share).map_or(Body.len(), |I| AfterServer + I + Share.len());
				(format!("{B}{B}{Server}{B}{Share}"), Body[AfterShare..].to_string())
			}
			(Some(Server), None) => return PathBuf::from(format!("{B}{B}{Server}")),
			_ => return P.to_path_buf(),
		}
	} else if S.len() >= 2 && S.as_bytes()[1] == b':' && S.as_bytes()[0].is_ascii_alphabetic() {
		(S[..2].to_ascii_uppercase(), S[2..].to_string())
	} else {
		return PathBuf::from(S);
	};
	let mut Parts: Vec<&str> = Vec::new();
	for C in Rest.split(B) {
		match C {
			"" | "." => {}
			".." => {
				Parts.pop();
			}
			C => Parts.push(C),
		}
	}
	let mut Out = Prefix;
	let Unc = Out.starts_with(B);
	if Parts.is_empty() && !Unc {
		Out.push(B);
	}
	for C in Parts {
		Out.push(B);
		Out.push_str(C);
	}
	PathBuf::from(Out)

}

#[cfg(unix)]
fn clean_unix_path(S: &str) -> PathBuf {

	let mut Parts: Vec<&str> = Vec::new();
	for C in S.split('/') {
		match C {
			"" | "." => {}
			".." => {
				Parts.pop();
			}
			C => Parts.push(C),
		}
	}
	if Parts.is_empty() {
		return PathBuf::from("/");
	}
	let mut Out = String::with_capacity(S.len());
	for C in Parts {
		Out.push('/');
		Out.push_str(C);
	}
	PathBuf::from(Out)

}

#[cfg(test)]
mod clean_tests {
	use super::*;

	#[test]
	fn clean_paths() {

		let C = |S: &str| clean_path(Path::new(S)).to_string_lossy().replace('\\', "|");
		assert_eq!(C("C:/Users/x/./y/../z/"), "C:|Users|x|z");
		assert_eq!(C("c:||a||b".replace('|', "\\").as_str()), "C:|a|b");
		assert_eq!(C("d:"), "D:|");
		assert_eq!(C("D:/"), "D:|");
		assert_eq!(C("C:|..|..".replace('|', "\\").as_str()), "C:|");
		assert_eq!(C("||server|share".replace('|', "\\").as_str()), "||server|share");
		assert_eq!(C("||server".replace('|', "\\").as_str()), "||server");
		assert_eq!(C("||wsl.localhost|wsl".replace('|', "\\").as_str()), "||wsl.localhost|wsl");
		assert_eq!(C("||wsl.localhost|wsl|home|dev".replace('|', "\\").as_str()), "||wsl.localhost|wsl|home|dev");
		assert_eq!(C("||wsl$|wsl|home".replace('|', "\\").as_str()), "||wsl$|wsl|home");
		assert_eq!(C("||nas|a|b".replace('|', "\\").as_str()), "||nas|a|b");
		assert_eq!(C("ftp://host/a/b"), "ftp://host/a/b");
		assert_eq!(C("shell:Downloads"), "shell:Downloads");
		assert_eq!(C("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");
		assert_eq!(C("||?|C:|a/b".replace('|', "\\").as_str()), "||?|C:|a/b");
		assert_eq!(C("C:/Fotoğraflar/Tatil"), "C:|Fotoğraflar|Tatil");

	}

	#[test]
	#[cfg(windows)]
	fn clean_paths_windows_slashes() {

		let C = |S: &str| clean_path(Path::new(S)).to_string_lossy().replace('\\', "|");
		assert_eq!(C("//server/share/a/b/"), "||server|share|a|b");
		assert_eq!(C("klasör/alt"), "klasör|alt");

	}

	#[test]
	#[cfg(unix)]
	fn clean_paths_unix() {

		let C = |S: &str| clean_path(Path::new(S)).to_string_lossy().into_owned();
		assert_eq!(C("/home/me/projects"), "/home/me/projects");
		assert_eq!(C("/home//me/./a/../b/"), "/home/me/b");
		assert_eq!(C("/"), "/");
		assert_eq!(C("//"), "/");
		assert_eq!(C("/.."), "/");
		assert_eq!(C("/home/../../etc"), "/etc");
		assert_eq!(C("//server/share/a"), "/server/share/a");
		assert_eq!(C("/tmp/a\\b"), "/tmp/a\\b");
		assert_eq!(C("/home/me/Fotoğraflar/Tatil"), "/home/me/Fotoğraflar/Tatil");
		assert_eq!(C("klasör/alt"), "klasör/alt");
		assert_eq!(C("a/../b"), "a/../b");

	}
}

fn percent_decode(S: &str) -> String {

	let b = S.as_bytes();
	let mut Out = Vec::with_capacity(b.len());
	let mut I = 0;
	while I < b.len() {
		match b[I] {
			b'%' if I + 2 < b.len() => {
				let Hex = std::str::from_utf8(&b[I + 1..I + 3]).ok().and_then(|H| u8::from_str_radix(H, 16).ok());
				match Hex {
					Some(V) => {
						Out.push(V);
						I += 3;
					}
					None => {
						Out.push(b'%');
						I += 1;
					}
				}
			}
			b'+' => {
				Out.push(b' ');
				I += 1;
			}
			C => {
				Out.push(C);
				I += 1;
			}
		}
	}
	String::from_utf8_lossy(&Out).into_owned()

}

#[cfg(test)]
mod search_ms_tests {
	use super::Location;
	use std::path::PathBuf;

	#[test]
	fn search_links_open_a_search() {

		let L = Location::from_search_ms("search-ms:query=rapor&crumb=location:C%3A%5CUsers%5Calex");
		assert_eq!(L, Some(Location::Search { root: PathBuf::from(r"C:\Users\alex"), query: "rapor".into() }));
		let L = Location::from_search_ms(r#""search-ms:displayname=Ara&crumb=location:D:\İş Klasörü&query=yıl+sonu%20raporu&crumb=location:E:\""#);
		assert_eq!(L, Some(Location::Search { root: PathBuf::from(r"D:\İş Klasörü"), query: "yıl sonu raporu".into() }));
		let L = Location::from_search_ms("search-ms:query=rapor&crumb=location:C%3A%5Cmy%2520folder");
		assert_eq!(L, Some(Location::Search { root: PathBuf::from(r"C:\my%20folder"), query: "rapor".into() }));
		let L = Location::from_search_ms("search-ms:query=rapor&crumb=location:C%3A%5Ca%2Bb");
		assert_eq!(L, Some(Location::Search { root: PathBuf::from(r"C:\a+b"), query: "rapor".into() }));
		assert!(matches!(Location::from_shell_name("SEARCH-MS:query=x&crumb=location:C:%5C"), Some(Location::Search { .. })));
		assert_eq!(Location::from_search_ms("search-ms:crumb=location:C:%5C"), None);
		assert_eq!(Location::from_search_ms("search-ms:query=x"), None);
		assert_eq!(Location::from_search_ms(r"C:\Users"), None);

	}
}

#[cfg(test)]
mod came_from_tests {
	use super::{came_from, child_toward};
	use crate::Location;
	use std::path::PathBuf;

	fn at(P: &str) -> Location {
		Location::Path(PathBuf::from(P))
	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn the_folder_one_came_out_of_is_named_in_the_folder_it_is_in() {

		assert_eq!(came_from(&at(r"C:\A\B"), &at(r"C:\A")), Some("B".to_string()));
		assert_eq!(came_from(&at(r"C:\A\B\"), &at(r"c:\a\")), Some("B".to_string()), "however the two are spelled");
		assert_eq!(came_from(&at(r"C:\A"), &at(r"C:\")), Some("A".to_string()), "out of a folder in a drive's root");
		assert_eq!(came_from(&at(r"C:\A\B"), &at(r"C:\X")), None);
		assert_eq!(came_from(&at(r"C:\A\B\C"), &at(r"C:\A")), None, "two levels up is not the folder it is in");
		assert_eq!(came_from(&at(r"C:\A"), &at(r"C:\A\B")), None, "forward into a folder");
		assert_eq!(came_from(&at(r"C:\A\B"), &Location::Home), None);
		assert_eq!(came_from(&Location::Home, &at(r"C:\A")), None);
		assert_eq!(came_from(&at(r"C:\"), &at(r"C:\")), None, "a drive's root has no name");

	}

	#[test]
	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_folder_above_names_the_one_inside_it_on_the_way() {

		assert_eq!(child_toward(&at(r"C:\A\B"), &at(r"C:\A")), Some("B".to_string()), "one level up");
		assert_eq!(child_toward(&at(r"C:\A\B\C\D"), &at(r"C:\A")), Some("B".to_string()), "several levels up");
		assert_eq!(child_toward(&at(r"C:\A\B\C"), &at(r"C:\")), Some("A".to_string()), "up to the drive's root");
		assert_eq!(child_toward(&at(r"C:\A\B\"), &at(r"c:\a")), Some("B".to_string()), "however the two are spelled");
		assert_eq!(child_toward(&at(r"C:\A\B"), &at(r"C:\A\B")), None, "the folder itself");
		assert_eq!(child_toward(&at(r"C:\A"), &at(r"C:\A\B")), None, "down");
		assert_eq!(child_toward(&at(r"C:\AB\C"), &at(r"C:\A")), None, "a name that only starts the same");
		assert_eq!(child_toward(&at(r"D:\A\B"), &at(r"C:\A")), None, "another drive");
		assert_eq!(child_toward(&at(r"C:\A\B"), &Location::Home), None);

	}
}

#[cfg(all(test, unix))]
mod unix_tests {
	use super::*;

	#[test]
	fn going_up_on_unix() {

		assert_eq!(Location::Path("/".into()).parent(), Some(Location::Home));
		assert_eq!(Location::Path("/Users".into()).parent(), Some(Location::Path("/".into())));
		assert_eq!(Location::Path("/Users/ali/Belgeler".into()).parent(), Some(Location::Path("/Users/ali".into())));

	}

	#[test]
	fn names_on_unix() {

		assert_eq!(display_name(Path::new("/")), "/");
		assert_eq!(display_name(Path::new("/Users/ali/Öğrenci")), "Öğrenci");
		assert_eq!(display_name(Path::new("/Volumes/Yedek/")), "Yedek");

	}
}
