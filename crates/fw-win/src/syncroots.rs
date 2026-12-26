use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncRoot {
	pub name: String,
	pub path: PathBuf,
	pub provider: String,
	pub namespace: Option<String>,
}

impl SyncRoot {
	pub fn shell_item(&self) -> Option<String> {
		self.namespace.as_ref().map(|c| format!("::{c}"))
	}
}

pub fn without_root_items(Pinned: Vec<SyncRoot>, Roots: &[SyncRoot]) -> Vec<SyncRoot> {

	let IsRootItem = |p: &SyncRoot| {
		p.namespace.as_deref().is_some_and(|c| Roots.iter().any(|R| R.namespace.as_deref().is_some_and(|N| N.eq_ignore_ascii_case(c))))
	};
	Pinned.into_iter().filter(|p| !IsRootItem(p)).collect()

}

pub fn id_parts(Id: &str) -> (&str, &str, &str) {

	let mut It = Id.splitn(3, '!');
	let Provider = It.next().unwrap_or(Id);
	(Provider, It.next().unwrap_or(""), It.next().unwrap_or(""))

}

pub fn shown_name(Display: Option<&str>, Id: &str) -> String {

	if let Some(d) = Display.map(str::trim).filter(|d| !d.is_empty()) {
		return d.to_string();
	}
	match id_parts(Id) {
		(p, _, "") => p.to_string(),
		(p, _, Account) => format!("{p} - {Account}"),
	}

}

fn resolve_resource(Reference: &str) -> Option<String> {

	use windows::Win32::UI::Shell::SHLoadIndirectString;
	use windows::core::PCWSTR;
	let From = crate::wide::wide(Reference);
	let mut Buf = [0u16; 260];
	unsafe { SHLoadIndirectString(PCWSTR(From.as_ptr()), &mut Buf, None).ok()? };
	Some(crate::wide::from_wide(&Buf)).filter(|s| !s.is_empty())

}

pub fn list() -> Vec<SyncRoot> {

	let Some(Sid) = crate::dock::startuser::current_sid() else { return Vec::new() };
	let Ok(Root) = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager") else { return Vec::new() };
	let Ok(Ids) = Root.keys() else { return Vec::new() };
	let Classes = windows_registry::CLASSES_ROOT.open("CLSID").ok();
	let mut Out: Vec<SyncRoot> = Vec::new();
	for Id in Ids {
		let Ok(Key) = Root.open(&Id) else { continue };
		let Ok(Path) = Key.open("UserSyncRoots").and_then(|U| U.get_string(&Sid)) else { continue };
		let Path = PathBuf::from(crate::localized::expand_env(&Path));
		if !Path.is_dir() || Out.iter().any(|R| R.path == Path) {
			continue;
		}
		let Display = Key.get_string("DisplayNameResource").ok().and_then(|d| if d.starts_with('@') { resolve_resource(&d) } else { Some(d) });
		let Namespace = Key
			.get_string("NamespaceCLSID")
			.ok()
			.map(|c| c.trim().to_string())
			.filter(|c| c.starts_with('{') && Classes.as_ref().is_some_and(|K| K.open(c).is_ok()));
		Out.push(SyncRoot { name: shown_name(Display.as_deref(), &Id), path: Path, provider: id_parts(&Id).0.to_string(), namespace: Namespace });
	}
	Out

}

pub fn thumbnail_provider(Path: &std::path::Path) -> Option<windows::core::GUID> {

	use parking_lot::Mutex;
	static ROOTS: Mutex<Option<(std::time::Instant, Vec<(PathBuf, windows::core::GUID)>)>> = Mutex::new(None);
	let mut Roots = ROOTS.lock();
	if Roots.as_ref().is_none_or(|(At, _)| At.elapsed() > std::time::Duration::from_secs(60)) {
		*Roots = Some((std::time::Instant::now(), roots_with_thumbnails()));
	}
	let (_, Roots) = Roots.as_ref()?;
	Roots.iter().find(|(Root, _)| is_under_any(Path, std::slice::from_ref(Root))).map(|(_, Clsid)| *Clsid)

}

fn roots_with_thumbnails() -> Vec<(PathBuf, windows::core::GUID)> {

	let Some(Sid) = crate::dock::startuser::current_sid() else { return Vec::new() };
	let Ok(Root) = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager") else { return Vec::new() };
	let Ok(Ids) = Root.keys() else { return Vec::new() };
	let mut Out = Vec::new();
	for Id in Ids {
		let Ok(Key) = Root.open(&Id) else { continue };
		let Some(Clsid) = Key.get_string("ThumbnailProvider").ok().and_then(|c| parse_clsid(&c)) else { continue };
		let Ok(Path) = Key.open("UserSyncRoots").and_then(|U| U.get_string(&Sid)) else { continue };
		Out.push((PathBuf::from(crate::localized::expand_env(&Path)), Clsid));
	}
	log::debug!("sync roots with a thumbnail provider: {Out:?}");
	Out

}

fn parse_clsid(Text: &str) -> Option<windows::core::GUID> {
	windows::core::GUID::try_from(Text.trim().trim_start_matches('{').trim_end_matches('}')).ok()
}

fn is_under_any(Path: &std::path::Path, Roots: &[PathBuf]) -> bool {

	let Norm = |p: &std::path::Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
	let p = Norm(Path);
	Roots.iter().any(|R| {
		let R = Norm(R);
		!R.is_empty() && (p == R || p.strip_prefix(&R).is_some_and(|Rest| Rest.starts_with('\\')))
	})

}

pub fn pinned_folders() -> Vec<SyncRoot> {

	let Ok(Classes) = windows_registry::CLASSES_ROOT.open("CLSID") else { return Vec::new() };
	pinned_in(windows_registry::CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace", &Classes).into_iter().filter(|R| R.path.is_dir()).collect()

}

fn pinned_in(Hive: &windows_registry::Key, Namespace: &str, Classes: &windows_registry::Key) -> Vec<SyncRoot> {

	let Ok(Ns) = Hive.open(Namespace) else { return Vec::new() };
	let Ok(Ids) = Ns.keys() else { return Vec::new() };
	let mut Out: Vec<SyncRoot> = Vec::new();
	for Id in Ids {
		let Ok(Class) = Classes.open(&Id) else { continue };
		if Class.get_u32("System.IsPinnedToNameSpaceTree").ok() != Some(1) {
			continue;
		}
		let Ok(Target) = Class.open(r"Instance\InitPropertyBag").and_then(|B| B.get_string("TargetFolderPath")) else { continue };
		let Path = PathBuf::from(crate::localized::expand_env(&Target));
		if Out.iter().any(|R| R.path == Path) {
			continue;
		}
		let Provider = Ns.open(&Id).and_then(|K| K.get_string("")).unwrap_or_default().trim().to_string();
		let Label = Class.get_string("").unwrap_or_default();
		Out.push(SyncRoot { name: pinned_name(&Provider, &Label, &Path), path: Path, provider: Provider, namespace: Some(Id) });
	}
	Out

}

fn pinned_name(Provider: &str, Label: &str, Path: &std::path::Path) -> String {

	let Folder = Path.file_name().map(|F| F.to_string_lossy().to_string()).unwrap_or_else(|| Path.display().to_string());
	let Base = [Label.trim(), Provider.trim()].into_iter().find(|s| !s.is_empty()).unwrap_or(&Folder).to_string();
	if Base.eq_ignore_ascii_case("MEGA") && !Folder.eq_ignore_ascii_case("MEGA") { format!("MEGA ({Folder})") } else { Base }

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_folder_pinned_to_the_navigation_pane_is_read_with_its_name() {

		let Base = format!(r"Software\foldwick-test\pinned-{}", std::process::id());
		let Cu = windows_registry::CURRENT_USER;
		let Ns = format!(r"{Base}\NameSpace");
		let Mega = "{11111111-2222-3333-4444-555555555555}";
		let Unpinned = "{66666666-2222-3333-4444-555555555555}";
		Cu.create(format!(r"{Ns}\{Mega}")).unwrap().set_string("", "MEGA").unwrap();
		Cu.create(format!(r"{Ns}\{Unpinned}")).unwrap().set_string("", "Other").unwrap();
		let Class = Cu.create(format!(r"{Base}\CLSID\{Mega}")).unwrap();
		Class.set_string("", "MEGA").unwrap();
		Class.set_u32("System.IsPinnedToNameSpaceTree", 1).unwrap();
		Cu.create(format!(r"{Base}\CLSID\{Mega}\Instance\InitPropertyBag")).unwrap().set_string("TargetFolderPath", r"D:\Work\Projects").unwrap();
		let Other = Cu.create(format!(r"{Base}\CLSID\{Unpinned}")).unwrap();
		Other.set_u32("System.IsPinnedToNameSpaceTree", 0).unwrap();
		Cu.create(format!(r"{Base}\CLSID\{Unpinned}\Instance\InitPropertyBag")).unwrap().set_string("TargetFolderPath", r"D:\Elsewhere").unwrap();
		let Classes = Cu.open(format!(r"{Base}\CLSID")).unwrap();
		let Got = pinned_in(Cu, &Ns, &Classes);
		let _ = Cu.remove_tree(r"Software\foldwick-test");
		assert_eq!(
			Got,
			[SyncRoot { name: "MEGA (Projects)".into(), path: PathBuf::from(r"D:\Work\Projects"), provider: "MEGA".into(), namespace: Some(Mega.into()) }]
		);
		assert_eq!(Got[0].shell_item().as_deref(), Some("::{11111111-2222-3333-4444-555555555555}"));

	}

	#[test]
	fn the_item_a_root_names_as_its_own_is_not_a_place_of_its_own() {

		let Place = |Name: &str, Path: &str, Namespace: Option<&str>| SyncRoot {
			name: Name.into(),
			path: PathBuf::from(Path),
			provider: String::new(),
			namespace: Namespace.map(Into::into),
		};
		let Proton = "{098E20FC-E4CD-4D83-A719-7F5348048FFB}";
		let Roots = [Place("Proton Drive - My files", r"C:\Users\a\Proton Drive\main\My files", Some(Proton))];
		let Pinned = vec![
			Place("Proton Drive", r"C:\Users\a\Proton Drive\main", Some(Proton.to_lowercase().as_str())),
			Place("MEGA (Projects)", r"D:\Work\Projects", Some("{11111111-2222-3333-4444-555555555555}")),
		];
		let Kept: Vec<String> = without_root_items(Pinned, &Roots).into_iter().map(|p| p.name).collect();
		assert_eq!(Kept, ["MEGA (Projects)"]);
		let Bare = [Place("pCloud", r"P:\", None)];
		assert_eq!(without_root_items(vec![Place("Box", r"C:\Users\a\Box", Some("{22222222-2222-3333-4444-555555555555}"))], &Bare).len(), 1);

	}

	#[test]
	fn a_class_is_read_as_the_registry_writes_it() {

		let Onedrive = parse_clsid("{021E4F06-9DCC-49AD-88CF-ECC2DA314C8A}").expect("OneDrive's thumbnail handler");
		assert_eq!(Onedrive.data1, 0x021E4F06);
		assert_eq!(Onedrive.data4, [0x88, 0xCF, 0xEC, 0xC2, 0xDA, 0x31, 0x4C, 0x8A]);
		assert_eq!(parse_clsid(" {021e4f06-9dcc-49ad-88cf-ecc2da314c8a} "), Some(Onedrive), "spaces and small letters");
		assert_eq!(parse_clsid(""), None);
		assert_eq!(parse_clsid("not a class"), None);

	}

	#[test]
	fn a_file_is_under_a_root_whatever_the_case_of_its_letters() {

		let Roots = [PathBuf::from(r"C:\Users\SP\OneDrive"), PathBuf::from(r"D:\Proton Drive\")];
		assert!(is_under_any(std::path::Path::new(r"c:\users\sp\onedrive\Pictures\Camera Roll\a.jpg"), &Roots));
		assert!(is_under_any(std::path::Path::new(r"C:\Users\SP\OneDrive"), &Roots));
		assert!(is_under_any(std::path::Path::new(r"D:\Proton Drive\x.png"), &Roots));
		assert!(!is_under_any(std::path::Path::new(r"C:\Users\SP\OneDrive - Firma\a.jpg"), &Roots));
		assert!(!is_under_any(std::path::Path::new(r"C:\Users\SP\Pictures\a.jpg"), &Roots));
		assert!(!is_under_any(std::path::Path::new(r"C:\a.jpg"), &[]));

	}

	#[test]
	fn a_pinned_folder_is_named_by_its_class_then_its_provider_then_itself() {

		let p = std::path::Path::new(r"C:\Users\a\Box");
		assert_eq!(pinned_name("Box", "Box Drive", p), "Box Drive");
		assert_eq!(pinned_name("Nextcloud", " ", p), "Nextcloud");
		assert_eq!(pinned_name("", "", p), "Box");
		assert_eq!(pinned_name("MEGA", "MEGA", std::path::Path::new(r"C:\Users\a\MEGA")), "MEGA");

	}

	#[test]
	fn an_id_has_a_provider_a_user_and_an_account() {

		assert_eq!(id_parts("ProtonDrive!S-1-5-21-1-2-3-1001!user@proton.me"), ("ProtonDrive", "S-1-5-21-1-2-3-1001", "user@proton.me"));
		assert_eq!(id_parts("OneDrive!S-1-5-21-1!Personal"), ("OneDrive", "S-1-5-21-1", "Personal"));
		assert_eq!(id_parts("Odd"), ("Odd", "", ""));

	}

	#[test]
	fn a_root_is_named_by_its_display_name_else_by_its_id() {

		assert_eq!(shown_name(Some("Proton Drive"), "ProtonDrive!S-1!a@b"), "Proton Drive");
		assert_eq!(shown_name(Some("  "), "ProtonDrive!S-1!a@b"), "ProtonDrive - a@b");
		assert_eq!(shown_name(None, "pCloud!S-1!"), "pCloud");

	}

	#[test]
	fn listing_this_accounts_roots_does_not_fail() {
		for R in list() {
			assert!(R.path.is_dir() && !R.name.is_empty(), "{R:?}");
		}
	}
}
