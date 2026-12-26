use std::path::{Path, PathBuf};

use super::{JumpItem, JumpTarget};
use crate::dock::model::{IconSource, looks_packaged};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkFacts {
	pub target: Option<PathBuf>,
	pub arguments: String,
	pub working_dir: Option<PathBuf>,
	pub icon: Option<(PathBuf, i32)>,
	pub title: Option<String>,
	pub description: String,
	pub aumid: Option<String>,
	pub separator: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
	Task,
	Document,
}

const PROGRAM_EXTENSIONS: [&str; 7] = ["exe", "bat", "cmd", "com", "msc", "cpl", "scr"];

pub fn is_package_path(P: &Path) -> bool {
	P.components().any(|c| c.as_os_str().eq_ignore_ascii_case("WindowsApps"))
}

fn is_program(P: &Path) -> bool {
	P.extension().is_some_and(|E| PROGRAM_EXTENSIONS.iter().any(|X| E.eq_ignore_ascii_case(X)))
}

pub trait Disk {
	fn exists(&self, P: &Path) -> bool;
}

pub struct RealDisk;

impl Disk for RealDisk {
	fn exists(&self, P: &Path) -> bool {
		match drive_of(P) {
			Drive::Missing => false,
			Drive::Other => true,
			Drive::Fixed => match std::fs::metadata(P) {
				Ok(_) => true,
				Err(E) => E.kind() == std::io::ErrorKind::PermissionDenied,
			},
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drive {
	Fixed,
	Missing,
	Other,
}

fn drive_from_type(T: u32) -> Drive {
	match T {
		3 | 6 => Drive::Fixed,
		1 => Drive::Missing,
		_ => Drive::Other,
	}
}

fn drive_of(P: &Path) -> Drive {

	use windows::Win32::Storage::FileSystem::GetDriveTypeW;
	let S = P.to_string_lossy();
	let B = S.as_bytes();
	if B.len() < 3 || !B[0].is_ascii_alphabetic() || B[1] != b':' || B[2] != b'\\' {
		return Drive::Other;
	}
	let Root: Vec<u16> = format!("{}:\\", B[0] as char).encode_utf16().chain(std::iter::once(0)).collect();
	drive_from_type(unsafe { GetDriveTypeW(windows::core::PCWSTR(Root.as_ptr())) })

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dropped {
	NothingToOpen,
	TargetGone,
}

pub fn to_item(F: &LinkFacts, Role: Role, Disk: &dyn Disk) -> Option<JumpItem> {
	classify(F, Role, Disk).ok()
}

pub fn classify(F: &LinkFacts, Role: Role, Disk: &dyn Disk) -> Result<JumpItem, Dropped> {

	if F.separator {
		return Ok(JumpItem { title: String::new(), icon: None, target: JumpTarget::Separator });
	}
	let Args = F.arguments.trim();
	let Target = F.target.as_deref().filter(|P| !P.as_os_str().is_empty());
	let Runs = match (Role, Target) {
		(Role::Task, _) => true,
		(Role::Document, Some(T)) => is_program(T) || !Args.is_empty(),
		(Role::Document, None) => F.aumid.is_some(),
	};
	let OwnIcon = F
		.icon
		.as_ref()
		.filter(|(P, _)| !P.as_os_str().is_empty() && !P.to_string_lossy().starts_with('@') && !is_package_path(P) && Disk.exists(P))
		.map(|(P, I)| IconSource::Resource { file: P.clone(), index: *I });
	if Runs {
		if let Some(T) = Target
			&& !Disk.exists(T)
		{
			return Err(Dropped::TargetGone);
		}
		if Target.is_none() && F.aumid.is_none() {
			return Err(Dropped::NothingToOpen);
		}
		let Title = F
			.title
			.clone()
			.filter(|T| !T.trim().is_empty())
			.or_else(|| Some(F.description.clone()).filter(|D| !D.trim().is_empty()))
			.or_else(|| Target.and_then(|T| T.file_stem()).map(|S| S.to_string_lossy().into_owned()))
			.or_else(|| F.aumid.clone())
			.ok_or(Dropped::NothingToOpen)?;
		let PackagedIcon = F.aumid.as_deref().filter(|a| Target.is_none() && looks_packaged(a)).map(|a| IconSource::Packaged(a.to_string()));
		let Icon = OwnIcon.or(PackagedIcon).or_else(|| Target.filter(|T| !is_package_path(T)).map(|T| IconSource::File(T.to_path_buf())));
		return Ok(JumpItem {
			title: Title,
			icon: Icon,
			target: JumpTarget::Link {
				program: Target.map(Path::to_path_buf).unwrap_or_default(),
				arguments: Args.to_string(),
				working_dir: F.working_dir.clone().filter(|D| !D.as_os_str().is_empty()),
				aumid: F.aumid.clone(),
			},
		});
	}
	let T = Target.ok_or(Dropped::NothingToOpen)?;
	if !Disk.exists(T) {
		return Err(Dropped::TargetGone);
	}
	let Title = F.title.clone().filter(|T| !T.trim().is_empty()).or_else(|| T.file_name().map(|N| N.to_string_lossy().into_owned())).unwrap_or_else(|| T.to_string_lossy().into_owned());
	Ok(JumpItem { title: Title, icon: OwnIcon.or_else(|| Some(IconSource::File(T.to_path_buf()))), target: JumpTarget::File(T.to_path_buf()) })

}

fn pwstr_to_string(Buf: &[u16]) -> String {
	crate::wide::from_wide(Buf)
}

fn expand_vars(S: &str) -> String {
	crate::dock::pins::expand_vars(S, |N| std::env::var(N).ok())
}

fn prop_string(Store: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore, Key: &windows::Win32::Foundation::PROPERTYKEY) -> Option<String> {

	use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
	unsafe {
		let V = Store.GetValue(Key).ok()?;
		let P = PropVariantToStringAlloc(&V).ok()?;
		let S = P.to_string().ok();
		windows::Win32::System::Com::CoTaskMemFree(Some(P.0 as *const _));
		S.filter(|S| !S.is_empty())
	}

}

fn prop_bool(Store: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore, Key: &windows::Win32::Foundation::PROPERTYKEY) -> bool {

	use windows::Win32::System::Com::StructuredStorage::PropVariantToBooleanWithDefault;
	unsafe { Store.GetValue(Key).map(|V| PropVariantToBooleanWithDefault(&V, false).as_bool()).unwrap_or(false) }

}

fn facts_of(Link: &windows::Win32::UI::Shell::IShellLinkW) -> LinkFacts {

	use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_IsDestListSeparator, PKEY_Title};
	use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
	use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
	use windows::core::Interface;
	let mut F = LinkFacts::default();
	unsafe {
		let mut Buf = vec![0u16; 4096];
		let mut Fd = WIN32_FIND_DATAW::default();
		if Link.GetPath(&mut Buf, &mut Fd, 0).is_ok() {
			let P = pwstr_to_string(&Buf);
			if !P.is_empty() {
				F.target = Some(PathBuf::from(P));
			}
		}
		Buf.fill(0);
		let _ = Link.GetArguments(&mut Buf);
		F.arguments = pwstr_to_string(&Buf);
		Buf.fill(0);
		let _ = Link.GetWorkingDirectory(&mut Buf);
		let Wd = expand_vars(&pwstr_to_string(&Buf));
		F.working_dir = (!Wd.is_empty()).then(|| PathBuf::from(Wd));
		Buf.fill(0);
		let _ = Link.GetDescription(&mut Buf);
		F.description = pwstr_to_string(&Buf);
		Buf.fill(0);
		let mut Index = 0i32;
		let _ = Link.GetIconLocation(&mut Buf, &mut Index);
		let Icon = expand_vars(&pwstr_to_string(&Buf));
		F.icon = (!Icon.is_empty()).then(|| (PathBuf::from(Icon), Index));
		if let Ok(Store) = Link.cast::<IPropertyStore>() {
			F.title = prop_string(&Store, &PKEY_Title);
			F.aumid = prop_string(&Store, &PKEY_AppUserModel_ID);
			F.separator = prop_bool(&Store, &PKEY_AppUserModel_IsDestListSeparator);
		}
	}
	F

}

pub fn read_links(Blobs: &[Vec<u8>]) -> Vec<Option<LinkFacts>> {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistStream};
	use windows::Win32::UI::Shell::{IShellLinkW, SHCreateMemStream, ShellLink};
	use windows::core::Interface;
	crate::shell::ensure_com();
	Blobs
		.iter()
		.map(|B| unsafe {
			if B.len() < 0x4C || B[..4] != [0x4C, 0, 0, 0] || B[4..20] != super::custom::LINK_CLSID {
				return None;
			}
			let Link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
			let Persist: IPersistStream = Link.cast().ok()?;
			let Stream = SHCreateMemStream(Some(B))?;
			Persist.Load(&Stream).ok()?;
			Some(facts_of(&Link))
		})
		.collect()

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoList {
	Recent,
	Frequent,
}

pub fn read_documents(AppId: &str, Which: AutoList, Wanted: u32) -> anyhow::Result<Vec<LinkFacts>> {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
	use windows::Win32::UI::Shell::Common::IObjectArray;
	use windows::Win32::UI::Shell::{ADLT_FREQUENT, ADLT_RECENT, ApplicationDocumentLists, IApplicationDocumentLists, IShellItem, IShellLinkW, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY};
	use windows::core::PCWSTR;
	crate::shell::ensure_com();
	let mut Out = Vec::new();
	unsafe {
		let Lists: IApplicationDocumentLists = CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)?;
		let Id = crate::wide::wide(AppId);
		Lists.SetAppID(PCWSTR(Id.as_ptr()))?;
		let Array: IObjectArray = Lists.GetList(if Which == AutoList::Recent { ADLT_RECENT } else { ADLT_FREQUENT }, Wanted)?;
		let N = Array.GetCount()?;
		for I in 0..N.min(Wanted) {
			if let Ok(Link) = Array.GetAt::<IShellLinkW>(I) {
				Out.push(facts_of(&Link));
				continue;
			}
			if let Ok(Item) = Array.GetAt::<IShellItem>(I) {
				let Name = |D| {
					Item.GetDisplayName(D).ok().and_then(|P| {
						let S = P.to_string().ok();
						windows::Win32::System::Com::CoTaskMemFree(Some(P.0 as *const _));
						S
					})
				};
				Out.push(LinkFacts { target: Name(SIGDN_FILESYSPATH).map(PathBuf::from), title: Name(SIGDN_NORMALDISPLAY), ..Default::default() });
			}
		}
	}
	Ok(Out)

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::collections::HashSet;

	struct FakeDisk(HashSet<PathBuf>);
	impl Disk for FakeDisk {
		fn exists(&self, P: &Path) -> bool {
			self.0.contains(P)
		}
	}
	fn disk(Paths: &[&str]) -> FakeDisk {
		FakeDisk(Paths.iter().map(PathBuf::from).collect())
	}

	#[test]
	fn a_recent_document_is_a_file_titled_by_its_name_with_its_own_icon() {

		let F = LinkFacts { target: Some(r"C:\docs\report.docx".into()), ..Default::default() };
		let It = to_item(&F, Role::Document, &disk(&[r"C:\docs\report.docx"])).unwrap();
		assert_eq!(It.title, "report.docx");
		assert_eq!(It.target, JumpTarget::File(r"C:\docs\report.docx".into()));
		assert_eq!(It.icon, Some(IconSource::File(r"C:\docs\report.docx".into())));

	}

	#[test]
	fn a_document_whose_file_is_gone_is_dropped_and_a_folder_is_a_file_target_too() {

		let F = LinkFacts { target: Some(r"C:\gone.txt".into()), ..Default::default() };
		assert_eq!(to_item(&F, Role::Document, &disk(&[])), None);
		let D = LinkFacts { target: Some(r"C:\Users\x\Downloads".into()), title: Some("Downloads".into()), ..Default::default() };
		let It = to_item(&D, Role::Document, &disk(&[r"C:\Users\x\Downloads"])).unwrap();
		assert_eq!(It.title, "Downloads");
		assert!(matches!(It.target, JumpTarget::File(_)));

	}

	#[test]
	fn a_task_is_a_link_with_its_arguments_its_title_and_its_icon_location() {

		let F = LinkFacts {
			target: Some(r"C:\Apps\app.exe".into()),
			arguments: "  --new-window  ".into(),
			working_dir: Some(r"C:\Apps".into()),
			icon: Some((r"C:\Apps\icons.dll".into(), 3)),
			title: Some("Yeni pencere".into()),
			..Default::default()
		};
		let It = to_item(&F, Role::Task, &disk(&[r"C:\Apps\app.exe", r"C:\Apps\icons.dll"])).unwrap();
		assert_eq!(It.title, "Yeni pencere");
		assert_eq!(It.icon, Some(IconSource::Resource { file: r"C:\Apps\icons.dll".into(), index: 3 }));
		assert_eq!(It.target, JumpTarget::Link { program: r"C:\Apps\app.exe".into(), arguments: "--new-window".into(), working_dir: Some(r"C:\Apps".into()), aumid: None });
		let It = to_item(&F, Role::Task, &disk(&[r"C:\Apps\app.exe"])).unwrap();
		assert_eq!(It.icon, Some(IconSource::File(r"C:\Apps\app.exe".into())));
		assert_eq!(to_item(&F, Role::Task, &disk(&[])), None);

	}

	#[test]
	fn a_document_entry_that_is_a_program_or_has_arguments_is_still_something_to_run() {

		let Exe = LinkFacts { target: Some(r"C:\Tools\t.exe".into()), ..Default::default() };
		assert!(matches!(to_item(&Exe, Role::Document, &disk(&[r"C:\Tools\t.exe"])).unwrap().target, JumpTarget::Link { .. }));
		let WithArgs = LinkFacts { target: Some(r"C:\Tools\notes.txt".into()), arguments: "x".into(), ..Default::default() };
		assert!(matches!(to_item(&WithArgs, Role::Document, &disk(&[r"C:\Tools\notes.txt"])).unwrap().target, JumpTarget::Link { .. }));

	}

	#[test]
	fn a_packaged_app_s_task_has_no_program_and_its_package_logo_for_an_icon() {

		let Id = "Vendor.App_abc123!App";
		let F = LinkFacts { aumid: Some(Id.into()), title: Some("New chat".into()), ..Default::default() };
		let It = to_item(&F, Role::Task, &disk(&[])).unwrap();
		assert_eq!(It.icon, Some(IconSource::Packaged(Id.into())));
		assert_eq!(It.target, JumpTarget::Link { program: PathBuf::new(), arguments: String::new(), working_dir: None, aumid: Some(Id.into()) });
		assert_eq!(to_item(&LinkFacts { title: Some("x".into()), ..Default::default() }, Role::Task, &disk(&[])), None);

	}

	#[test]
	fn a_task_of_a_packaged_app_names_an_alias_or_a_package_file_and_so_has_no_icon_of_its_own() {

		let Alias = r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\wt.exe";
		let F = LinkFacts { target: Some(Alias.into()), arguments: "-w 0 nt".into(), title: Some("New tab".into()), icon: Some((r"@{Microsoft.WindowsTerminal_1.0_x64__8wekyb3d8bbwe?ms-resource://x/Files/a.png}".into(), 0)), ..Default::default() };
		let It = to_item(&F, Role::Task, &disk(&[Alias])).unwrap();
		assert_eq!(It.icon, None, "the alias would be drawn as a generic program");
		assert!(matches!(It.target, JumpTarget::Link { .. }), "and the task still runs");
		let Pkg = r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.0_x64__8wekyb3d8bbwe\WindowsTerminal.exe";
		let G = LinkFacts { target: Some(r"C:\Apps\app.exe".into()), icon: Some((Pkg.into(), 0)), ..Default::default() };
		assert_eq!(to_item(&G, Role::Task, &disk(&[r"C:\Apps\app.exe", Pkg])).unwrap().icon, Some(IconSource::File(r"C:\Apps\app.exe".into())));
		let H = LinkFacts { target: Some(r"C:\Apps\app.exe".into()), ..Default::default() };
		assert_eq!(to_item(&H, Role::Task, &disk(&[r"C:\Apps\app.exe"])).unwrap().icon, Some(IconSource::File(r"C:\Apps\app.exe".into())));

	}

	#[test]
	fn a_package_path_is_one_with_a_windowsapps_folder_in_it_in_any_case() {

		assert!(is_package_path(Path::new(r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\wt.exe")));
		assert!(is_package_path(Path::new(r"c:\program files\windowsapps\x\y.exe")));
		assert!(!is_package_path(Path::new(r"C:\Apps\WindowsAppsHelper\x.exe")), "only a whole folder name counts");
		assert!(!is_package_path(Path::new(r"C:\Apps\app.exe")));
		assert!(!is_package_path(Path::new("")));

	}

	#[test]
	fn a_separator_is_kept_whatever_else_it_says_and_a_missing_title_falls_back() {

		let S = LinkFacts { separator: true, ..Default::default() };
		let It = to_item(&S, Role::Task, &disk(&[])).unwrap();
		assert_eq!((It.title.as_str(), &It.target, &It.icon), ("", &JumpTarget::Separator, &None));
		let NoTitle = LinkFacts { target: Some(r"C:\Apps\my tool.exe".into()), description: "Open my tool".into(), ..Default::default() };
		assert_eq!(to_item(&NoTitle, Role::Task, &disk(&[r"C:\Apps\my tool.exe"])).unwrap().title, "Open my tool");
		let Bare = LinkFacts { target: Some(r"C:\Apps\my tool.exe".into()), ..Default::default() };
		assert_eq!(to_item(&Bare, Role::Task, &disk(&[r"C:\Apps\my tool.exe"])).unwrap().title, "my tool");

	}

	#[test]
	fn the_real_disk_does_not_ask_about_what_is_not_on_a_fixed_drive() {

		assert!(RealDisk.exists(Path::new(r"\\no-such-server\share\file.txt")));
		assert!(RealDisk.exists(Path::new("relative.txt")));
		let Here = std::env::current_exe().unwrap();
		assert!(RealDisk.exists(&Here));
		assert!(!RealDisk.exists(&Here.with_extension("definitely-not-here")));

	}

	#[test]
	fn a_drive_letter_that_is_not_a_drive_is_dead_but_removable_and_unknown_drives_are_not_asked() {

		assert_eq!(drive_from_type(3), Drive::Fixed);
		assert_eq!(drive_from_type(6), Drive::Fixed);
		assert_eq!(drive_from_type(1), Drive::Missing, "DRIVE_NO_ROOT_DIR");
		for T in [0, 2, 4, 5] {
			assert_eq!(drive_from_type(T), Drive::Other, "type {T}: unknown, removable, remote, optical");
		}
		let Used = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
		if let Some(Free) = (b'A'..=b'Z').rev().find(|L| Used & (1 << (L - b'A')) == 0) {
			let P = PathBuf::from(format!("{}:\\no\\such\\file.txt", Free as char));
			assert_eq!(drive_of(&P), Drive::Missing);
			assert!(!RealDisk.exists(&P));
		}

	}

	#[test]
	fn a_package_resource_string_is_not_an_icon_file_and_the_reason_for_a_drop_is_told() {

		let F = LinkFacts { target: Some(r"C:\Apps\app.exe".into()), icon: Some((r"@{Vendor.App_1.0_x64__abc?ms-resource://Vendor.App/Files/logo.png}".into(), 0)), ..Default::default() };
		struct Everything;
		impl Disk for Everything {
			fn exists(&self, _: &Path) -> bool {
				true
			}
		}
		let It = to_item(&F, Role::Task, &Everything).unwrap();
		assert_eq!(It.icon, Some(IconSource::File(r"C:\Apps\app.exe".into())));
		assert_eq!(classify(&F, Role::Task, &disk(&[])), Err(Dropped::TargetGone));
		let Page = LinkFacts { title: Some("A control panel page".into()), ..Default::default() };
		assert_eq!(classify(&Page, Role::Document, &disk(&[])), Err(Dropped::NothingToOpen));
		assert_eq!(classify(&Page, Role::Task, &disk(&[])), Err(Dropped::NothingToOpen));
		let Gone = LinkFacts { target: Some(r"C:\gone.txt".into()), ..Default::default() };
		assert_eq!(classify(&Gone, Role::Document, &disk(&[])), Err(Dropped::TargetGone));

	}
}
