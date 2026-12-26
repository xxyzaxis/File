use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{IExplorerCommand, IShellItemArray, ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists};
use windows::core::{GUID, PCWSTR};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
	pub clsid: GUID,
	pub types: Vec<String>,
	pub package_full: String,
	pub package_root: PathBuf,
}

fn attr<'a>(Tag: &'a str, Name: &str) -> Option<&'a str> {

	let mut Rest = Tag;
	while let Some(I) = Rest.find(Name) {
		let Before = Rest[..I].chars().last();
		let After = &Rest[I + Name.len()..];
		if Before.is_some_and(|c| c.is_whitespace()) && let Some(V) = After.trim_start().strip_prefix('=') {
			let V = V.trim_start();
			let Q = V.chars().next()?;
			if Q == '"' || Q == '\'' {
				let V = &V[1..];
				return V.find(Q).map(|End| &V[..End]);
			}
		}
		Rest = After;
	}
	None

}

fn tag_name(Tag: &str) -> (&str, bool) {

	let Closing = Tag.starts_with('/');
	let T = Tag.trim_start_matches('/');
	let Name = T.split(|c: char| c.is_whitespace() || c == '/' || c == '>').next().unwrap_or("");
	(Name.rsplit(':').next().unwrap_or(Name), Closing)

}

pub fn parse_manifest(Xml: &str) -> Vec<Declared> {

	let mut Out: Vec<Declared> = Vec::new();
	let mut InMenus = false;
	let mut ItemType: Option<String> = None;
	let mut Rest = Xml;
	while let Some(Start) = Rest.find('<') {
		let Some(Len) = Rest[Start..].find('>') else { break };
		let Tag = &Rest[Start + 1..Start + Len];
		Rest = &Rest[Start + Len + 1..];
		let (Name, Closing) = tag_name(Tag);
		match (Name, Closing) {
			("Extension", false) if attr(Tag, "Category") == Some("windows.fileExplorerContextMenus") => InMenus = true,
			("Extension", true) => {
				InMenus = false;
				ItemType = None;
			}
			("ItemType", false) if InMenus => ItemType = attr(Tag, "Type").map(str::to_string),
			("ItemType", true) => ItemType = None,
			("Verb", false) if InMenus => {
				let (Some(T), Some(Id)) = (ItemType.clone(), attr(Tag, "Clsid")) else { continue };
				let Ok(Clsid) = GUID::try_from(Id.trim_matches(|c| c == '{' || c == '}')) else { continue };
				match Out.iter_mut().find(|D| D.clsid == Clsid) {
					Some(D) if !D.types.contains(&T) => D.types.push(T),
					Some(_) => {}
					None => Out.push(Declared { clsid: Clsid, types: vec![T], package_full: String::new(), package_root: PathBuf::new() }),
				}
			}
			_ => {}
		}
	}
	Out

}

pub fn family_and_version(Full: &str) -> Option<(String, Vec<u32>)> {

	let Parts: Vec<&str> = Full.split('_').collect();
	if Parts.len() != 5 {
		return None;
	}
	let Version = Parts[1].split('.').map(|N| N.parse().unwrap_or(0)).collect();
	Some((format!("{}_{}", Parts[0], Parts[4]), Version))

}

pub fn newest_of_each(FullNames: Vec<String>) -> Vec<String> {

	let mut Best: Vec<(String, Vec<u32>, String)> = Vec::new();
	for F in FullNames {
		let Some((Family, Version)) = family_and_version(&F) else { continue };
		match Best.iter_mut().find(|(Fam, ..)| *Fam == Family) {
			Some(b) if Version > b.1 => *b = (Family, Version, F),
			Some(_) => {}
			None => Best.push((Family, Version, F)),
		}
	}
	Best.into_iter().map(|(.., F)| F).collect()

}

pub fn applies(Types: &[String], Items: &[PathBuf], Background: bool) -> bool {

	let Has = |T: &str| Types.iter().any(|X| X.eq_ignore_ascii_case(T));
	if Background {
		return Has("Directory\\Background");
	}
	!Items.is_empty()
		&& Items.iter().all(|P| {
			let Root = P.parent().is_none();
			if Root {
				return Has("Drive") || Has("Directory");
			}
			if P.is_dir() {
				return Has("Directory") || Has("Folder");
			}
			Has("*") || P.extension().is_some_and(|E| Has(&format!(".{}", E.to_string_lossy())))
		})

}

struct Cache {
	at: Instant,
	declared: Vec<Declared>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
const FRESH: Duration = Duration::from_secs(60);

pub fn declared() -> Vec<Declared> {

	let mut c = CACHE.lock().unwrap_or_else(|E| E.into_inner());
	if let Some(c) = c.as_ref().filter(|c| c.at.elapsed() < FRESH) {
		return c.declared.clone();
	}
	let declared = read_packages();
	*c = Some(Cache { at: Instant::now(), declared: declared.clone() });
	declared

}

fn read_packages() -> Vec<Declared> {

	let Ok(Key) = windows_registry::CURRENT_USER.open(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages") else { return Vec::new() };
	let Ok(Names) = Key.keys() else { return Vec::new() };
	let mut Out: Vec<Declared> = Vec::new();
	for Full in newest_of_each(Names.collect()) {
		let Ok(Root) = Key.open(&Full).and_then(|K| K.get_string("PackageRootFolder")) else { continue };
		let Manifest = std::fs::read_to_string(Path::new(&Root).join("AppxManifest.xml"))
			.ok()
			.or_else(|| crate::dock::iconload::package_path(&Full).and_then(|P| std::fs::read_to_string(P.join("AppxManifest.xml")).ok()));
		let Some(Xml) = Manifest else { continue };
		if !Xml.contains("windows.fileExplorerContextMenus") {
			continue;
		}
		for mut D in parse_manifest(&Xml) {
			if !Out.iter().any(|O| O.clsid == D.clsid) {
				D.package_full = Full.clone();
				D.package_root = PathBuf::from(&Root);
				Out.push(D);
			}
		}
	}
	Out

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconSpec {
	pub path: PathBuf,
	pub index: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct Shown {
	pub id: usize,
	pub title: String,
	pub icon: Option<IconSpec>,
	pub enabled: bool,
	pub sub: Vec<Shown>,
	pub family: String,
}

pub fn is_windows_terminal_family(Family: &str) -> bool {
	Family.to_ascii_lowercase().starts_with("microsoft.windowsterminal")
}

thread_local! {
	static SESSION: RefCell<(Vec<IExplorerCommand>, Vec<PathBuf>)> = const { RefCell::new((Vec::new(), Vec::new())) };
}

fn item_array(Items: &[PathBuf]) -> windows::core::Result<IShellItemArray> {

	let mut Ids: Vec<*mut ITEMIDLIST> = Vec::new();
	for P in Items {
		let W = crate::wide::wide(P);
		let Id = unsafe { ILCreateFromPathW(PCWSTR(W.as_ptr())) };
		if !Id.is_null() {
			Ids.push(Id);
		}
	}
	let Consts: Vec<*const ITEMIDLIST> = Ids.iter().map(|P| *P as *const _).collect();
	let R = unsafe { SHCreateShellItemArrayFromIDLists(&Consts) };
	for Id in Ids {
		unsafe { ILFree(Some(Id)) };
	}
	R

}

fn take_string(P: windows::core::PWSTR) -> Option<String> {

	if P.is_null() {
		return None;
	}
	let S = unsafe { P.to_string() }.ok();
	unsafe { CoTaskMemFree(Some(P.0 as *const _)) };
	S.filter(|S| !S.is_empty())

}

pub(crate) fn load_indirect_string(Spec: &str) -> Option<String> {

	use windows::Win32::UI::Shell::SHLoadIndirectString;
	let From = crate::wide::wide(Spec);
	let mut Buf = [0u16; 1024];
	unsafe { SHLoadIndirectString(PCWSTR(From.as_ptr()), &mut Buf, None).ok()? };
	let Out = crate::wide::from_wide(&Buf);
	(!Out.is_empty()).then_some(Out)

}

fn resolve_mrt_asset(path: &Path, WantPx: u32) -> Option<PathBuf> {

	let Dir = path.parent()?;
	let Stem = path.file_stem()?.to_str()?;
	let Ext = path.extension()?.to_str()?;
	let Entries = std::fs::read_dir(Dir).ok()?;
	let mut Files = Vec::new();
	let mut Variants = Vec::new();
	for Entry in Entries.flatten() {
		let P = Entry.path();
		let Some(Name) = P.file_name().and_then(|N| N.to_str()) else { continue };
		if let Some(V) = crate::dock::iconpick::parse_asset(Name, Stem, Ext, 44) {
			Files.push(P);
			Variants.push(V);
		}
	}
	let Best = crate::dock::iconpick::choose_asset(&Variants, WantPx)?;
	Files.into_iter().nth(Best)

}

fn parse_icon_spec(Raw: &str, PackageFull: &str, PackageRoot: Option<&Path>) -> Option<IconSpec> {

	let Trimmed = Raw.trim();
	if Trimmed.is_empty() {
		return None;
	}
	let Resolved = if Trimmed.starts_with("@{") {
		load_indirect_string(Trimmed)?
	} else if Trimmed.get(..12).is_some_and(|P| P.eq_ignore_ascii_case("ms-resource:")) {
		if PackageFull.is_empty() {
			return None;
		}
		load_indirect_string(&format!("@{{{PackageFull}?{Trimmed}}}"))?
	} else {
		Trimmed.to_string()
	};
	let S = Resolved.trim().trim_start_matches('@').trim();
	let (PathStr, Index) = match S.rfind(',') {
		Some(I) => match S[I + 1..].trim().parse::<i32>() {
			Ok(Idx) => (&S[..I], Some(Idx)),
			Err(_) => (S, None),
		},
		None => (S, None),
	};
	let Expanded = crate::localized::expand_env(PathStr.trim().trim_matches('"'));
	let Normalized = Expanded.trim().trim_matches('"').replace('/', "\\");
	if Normalized.is_empty() {
		return None;
	}
	let mut P = PathBuf::from(&Normalized);
	if !P.is_absolute() {
		let Root = PackageRoot.filter(|R| !R.as_os_str().is_empty())?;
		P = Root.join(Normalized.trim_start_matches('\\'));
	}
	if !P.exists() {
		if Index.is_none() {
			P = resolve_mrt_asset(&P, 32)?;
		} else {
			return None;
		}
	}
	Some(IconSpec { path: P, index: Index })

}

fn decode_raster(path: &Path, Size: u32) -> Option<crate::thumbs::Bgra> {

	let Img = image::open(path).ok()?.into_rgba8();
	let (Width, Height) = Img.dimensions();
	if Width == 0 || Height == 0 {
		return None;
	}
	let mut Data = Img.into_raw();
	for Px in Data.chunks_exact_mut(4) {
		Px.swap(0, 2);
	}
	Some(crate::dock::icons::fit_square(&crate::thumbs::Bgra { width: Width, height: Height, data: Data }, Size))

}

fn decode_svg(path: &Path, Size: u32) -> Option<crate::thumbs::Bgra> {

	use resvg::{tiny_skia, usvg};
	let Bytes = std::fs::read(path).ok()?;
	let mut Opt = crate::look::decode::svg_options();
	if Bytes.windows(5).any(|W| W == b"<text") {
		static FONTS: std::sync::OnceLock<std::sync::Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
		Opt.fontdb = FONTS
			.get_or_init(|| {
				let mut Db = usvg::fontdb::Database::new();
				Db.load_system_fonts();
				std::sync::Arc::new(Db)
			})
			.clone();
	}
	let Tree = usvg::Tree::from_data(&Bytes, &Opt).ok()?;
	let Tsize = Tree.size();
	let (W, H) = (Tsize.width().max(1.0), Tsize.height().max(1.0));
	let Scale = (Size as f32 / W.max(H)).max(0.01);
	let (Pw, Ph) = ((W * Scale).round().max(1.0) as u32, (H * Scale).round().max(1.0) as u32);
	let mut Pix = tiny_skia::Pixmap::new(Pw, Ph)?;
	resvg::render(&Tree, tiny_skia::Transform::from_scale(Scale, Scale), &mut Pix.as_mut());
	let mut Data = Pix.take();
	for Px in Data.chunks_exact_mut(4) {
		let a = Px[3] as u32;
		if a > 0 && a < 255 {
			for c in &mut Px[..3] {
				*c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
			}
		}
		Px.swap(0, 2);
	}
	Some(crate::dock::icons::fit_square(&crate::thumbs::Bgra { width: Pw, height: Ph, data: Data }, Size))

}

pub fn load_icon(Spec: &IconSpec, Size: u32) -> Option<crate::thumbs::Bgra> {

	let Size = Size.clamp(16, 256);
	let Ext = Spec.path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
	if let Some(Index) = Spec.index {
		if let Some(Bgra) = crate::dock::icons::extract_resource(&Spec.path, Index, Size) {
			return Some(crate::dock::icons::fit_square(&Bgra, Size));
		}
		if matches!(Ext.as_str(), "exe" | "ico") {
			if let Some(Bgra) = crate::dock::icons::extract_resource(&Spec.path, 0, Size) {
				return Some(crate::dock::icons::fit_square(&Bgra, Size));
			}
		}
		return None;
	}
	match Ext.as_str() {
		"svg" => decode_svg(&Spec.path, Size),
		"png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" | "tif" | "tiff" => decode_raster(&Spec.path, Size),
		"ico" => crate::dock::icons::extract_resource(&Spec.path, 0, Size)
			.map(|b| crate::dock::icons::fit_square(&b, Size))
			.or_else(|| decode_raster(&Spec.path, Size)),
		"dll" | "mun" => crate::dock::icons::extract_resource(&Spec.path, 0, Size)
			.map(|b| crate::dock::icons::fit_square(&b, Size)),
		"exe" => crate::dock::icons::extract_resource(&Spec.path, 0, Size)
			.map(|b| crate::dock::icons::fit_square(&b, Size))
			.or_else(|| crate::thumbs::get_image(&Spec.path, Size, crate::thumbs::Kind::Icon).ok()),
		_ => crate::thumbs::get_image(&Spec.path, Size, crate::thumbs::Kind::Icon).ok(),
	}

}

fn shown(
	Cmd: &IExplorerCommand,
	Array: &IShellItemArray,
	PackageFull: &str,
	PackageRoot: &Path,
	Keep: &mut Vec<IExplorerCommand>,
	Depth: u8,
) -> Option<Shown> {

	let State = unsafe { Cmd.GetState(Array, true) }.unwrap_or(0);
	if State & 0x2u32 != 0 {
		return None;
	}
	let Flags = unsafe { Cmd.GetFlags() }.unwrap_or(0);
	if Flags & (0x8u32 | 0x2u32) != 0 {
		return None;
	}
	let Title = take_string(unsafe { Cmd.GetTitle(Array) }.ok()?)?;
	let Root = (!PackageRoot.as_os_str().is_empty()).then_some(PackageRoot);
	let Icon = unsafe { Cmd.GetIcon(Array) }.ok().and_then(take_string).and_then(|S| parse_icon_spec(&S, PackageFull, Root));
	let mut Sub = Vec::new();
	if Flags & 0x1u32 != 0 && Depth < 2 && let Ok(E) = unsafe { Cmd.EnumSubCommands() } {
		loop {
			let mut Got = [None];
			let mut N = 0u32;
			if unsafe { E.Next(&mut Got, Some(&mut N)) }.is_err() || N == 0 {
				break;
			}
			if let Some(c) = Got[0].take() && let Some(S) = shown(&c, Array, PackageFull, PackageRoot, Keep, Depth + 1) {
				Sub.push(S);
			}
		}
		if Sub.is_empty() {
			return None;
		}
	}
	Keep.push(Cmd.clone());
	let Family = family_and_version(PackageFull).map(|(F, _)| F).unwrap_or_default();
	Some(Shown { id: Keep.len() - 1, title: Title, icon: Icon, enabled: State & 0x1u32 == 0, sub: Sub, family: Family })

}

const TERMINAL_HERE: [&str; 3] = ["9f156763-7844-4dc4-b2b1-901f640f5155", "02db545a-3e20-46de-83a5-1329b1e88b6b", "52065414-e077-47ec-a3ac-1cc5455e1b54"];

fn is_terminal_here(Clsid: &GUID) -> bool {
	TERMINAL_HERE.iter().any(|T| GUID::try_from(*T).is_ok_and(|G| G == *Clsid))
}

fn blocked() -> Vec<GUID> {
	blocked_in(&[windows_registry::CURRENT_USER, windows_registry::LOCAL_MACHINE], r"Software\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked")
}

fn blocked_in(Hives: &[&windows_registry::Key], path: &str) -> Vec<GUID> {
	Hives
		.iter()
		.filter_map(|Hive| Hive.open(path).ok())
		.flat_map(|Key| Key.values().map(|V| V.map(|(Name, _)| Name).collect::<Vec<_>>()).unwrap_or_default())
		.filter_map(|Name| parse_clsid(&Name))
		.collect()
}

fn parse_clsid(Name: &str) -> Option<GUID> {
	GUID::try_from(Name.trim().trim_matches(|c| c == '{' || c == '}')).ok()
}

pub fn for_items(Items: &[PathBuf], Background: bool) -> Vec<Shown> {

	let blocked = blocked();
	let Wanted: Vec<Declared> = declared()
		.into_iter()
		.filter(|D| applies(&D.types, Items, Background) && !is_terminal_here(&D.clsid) && !blocked.contains(&D.clsid))
		.collect();
	let mut Keep = Vec::new();
	let mut Out = Vec::new();
	if !Wanted.is_empty() && let Ok(Array) = item_array(Items) {
		for D in Wanted {
			let Made: windows::core::Result<IExplorerCommand> = unsafe { CoCreateInstance(&D.clsid, None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER) };
			match Made {
				Ok(Cmd) => Out.extend(shown(&Cmd, &Array, &D.package_full, &D.package_root, &mut Keep, 0)),
				Err(E) => log::debug!("packaged menu command {:?}: {E}", D.clsid),
			}
		}
	}
	SESSION.with(|S| *S.borrow_mut() = (Keep, Items.to_vec()));
	Out

}

pub fn invoke(Id: usize) -> anyhow::Result<()> {

	let (Cmd, Items) = SESSION.with(|S| {
		let S = S.borrow();
		(S.0.get(Id).cloned(), S.1.clone())
	});
	let Cmd = Cmd.ok_or_else(|| anyhow::anyhow!("the menu's commands are gone"))?;
	let Array = item_array(&Items)?;
	unsafe {
		let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows::Win32::UI::WindowsAndMessaging::ASFW_ANY);
	}
	unsafe { Cmd.Invoke(&Array, None) }?;
	Ok(())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_blocked_entry_names_its_class_with_or_without_braces() {

		let T = GUID::try_from("9f156763-7844-4dc4-b2b1-901f640f5155").unwrap();
		assert_eq!(parse_clsid("{9F156763-7844-4DC4-B2B1-901F640F5155}"), Some(T));
		assert_eq!(parse_clsid("9f156763-7844-4dc4-b2b1-901f640f5155"), Some(T));
		assert_eq!(parse_clsid(""), None);
		assert_eq!(parse_clsid("not a class"), None);

	}

	#[test]
	fn classes_on_the_blocked_list_are_read_from_the_registry() {

		let path = format!(r"Software\foldwick-test\blocked-{}", std::process::id());
		let Key = windows_registry::CURRENT_USER.create(&path).unwrap();
		Key.set_string("{9F156763-7844-4DC4-B2B1-901F640F5155}", "Open in Terminal").unwrap();
		Key.set_string("junk", "").unwrap();
		let Got = blocked_in(&[windows_registry::CURRENT_USER], &path);
		let _ = windows_registry::CURRENT_USER.remove_tree(r"Software\foldwick-test");
		assert_eq!(Got, [GUID::try_from("9f156763-7844-4dc4-b2b1-901f640f5155").unwrap()]);
		assert!(blocked_in(&[windows_registry::CURRENT_USER], r"Software\foldwick-test\none").is_empty());

	}

	#[test]
	fn a_manifests_menu_commands_are_read_with_the_kinds_they_are_for() {

		let D = parse_manifest(r#"<Package><Extensions>
      <desktop4:Extension Category="windows.fileExplorerContextMenus">
        <desktop4:FileExplorerContextMenus>
          <desktop5:ItemType Type="Directory">
            <desktop5:Verb Id="OpenTerminalHere" Clsid="9f156763-7844-4dc4-b2b1-901f640f5155" />
          </desktop5:ItemType>
          <desktop5:ItemType Type="Directory\Background">
            <desktop5:Verb Id="OpenTerminalHere" Clsid="9f156763-7844-4dc4-b2b1-901f640f5155" />
          </desktop5:ItemType>
        </desktop4:FileExplorerContextMenus>
      </desktop4:Extension>
      <uap:Extension Category="windows.fileTypeAssociation"><uap:FileTypeAssociation Name="x"><desktop5:Verb Id="No" Clsid="11111111-1111-1111-1111-111111111111"/></uap:FileTypeAssociation></uap:Extension>
      <desktop4:Extension Category='windows.fileExplorerContextMenus'><desktop4:FileExplorerContextMenus>
          <desktop5:ItemType Type="*"><desktop5:Verb Id="Edit" Clsid="{B298D29A-A6ED-11DE-BA8C-A68E55D89593}"/></desktop5:ItemType>
      </desktop4:FileExplorerContextMenus></desktop4:Extension>
    </Extensions></Package>"#);
		assert_eq!(D.len(), 2, "{D:?}");
		assert_eq!(D[0].clsid, GUID::try_from("9f156763-7844-4dc4-b2b1-901f640f5155").unwrap());
		assert_eq!(D[0].types, ["Directory", "Directory\\Background"]);
		assert_eq!(D[1].types, ["*"], "single quotes and braces around the class are fine");
		assert!(!D.iter().any(|x| x.clsid == GUID::try_from("11111111-1111-1111-1111-111111111111").unwrap()), "only the menu extension counts");

	}

	#[test]
	fn only_the_newest_version_of_a_package_is_read() {

		let Names = ["5319275A.WhatsAppDesktop_2.2644.101.0_x64__cv1g1gvanyjgm", "5319275A.WhatsAppDesktop_2.2645.101.0_x64__cv1g1gvanyjgm", "Microsoft.Paint_11.2609.441.0_x64__8wekyb3d8bbwe", "odd"];
		let Newest = newest_of_each(Names.map(String::from).to_vec());
		assert_eq!(Newest, ["5319275A.WhatsAppDesktop_2.2645.101.0_x64__cv1g1gvanyjgm", "Microsoft.Paint_11.2609.441.0_x64__8wekyb3d8bbwe"]);

	}

	#[test]
	fn a_command_shows_for_the_items_it_was_declared_for() {

		let Dir = std::env::temp_dir();
		let File = Dir.join("fw-pkgverbs-test.TXT");
		std::fs::write(&File, b"x").unwrap();
		let T = |V: &[&str]| V.iter().map(|S| S.to_string()).collect::<Vec<_>>();
		assert!(applies(&T(&["*"]), std::slice::from_ref(&File), false));
		assert!(applies(&T(&[".txt"]), std::slice::from_ref(&File), false), "an extension, whatever its case");
		assert!(!applies(&T(&[".md"]), std::slice::from_ref(&File), false));
		assert!(!applies(&T(&["*"]), std::slice::from_ref(&Dir), false), "a folder is not a file");
		assert!(applies(&T(&["Directory"]), std::slice::from_ref(&Dir), false));
		assert!(applies(&T(&["Directory\\Background"]), &[], true));
		assert!(!applies(&T(&["Directory"]), &[], true), "the background is its own kind");
		assert!(!applies(&T(&["*"]), &[File.clone(), Dir.clone()], false), "every item must fit");
		assert!(applies(&T(&["Drive"]), &[PathBuf::from("C:\\")], false));
		let _ = std::fs::remove_file(File);

	}

	#[test]
	fn an_icon_spec_normalizes_slashes_and_keeps_resource_index() {

		let Exe = std::env::current_exe().unwrap();
		let WithForwardSlashes = Exe.display().to_string().replace('\\', "/");
		assert_eq!(
			parse_icon_spec(&format!("{WithForwardSlashes},-2"), "", None),
			Some(IconSpec { path: Exe.clone(), index: Some(-2) })
		);
		assert_eq!(
			parse_icon_spec(&format!("\"{}\"", Exe.display()), "", None),
			Some(IconSpec { path: Exe.clone(), index: None })
		);
		assert_eq!(
			parse_icon_spec(&format!("@{},0", Exe.display()), "", None),
			Some(IconSpec { path: Exe, index: Some(0) })
		);
		assert_eq!(parse_icon_spec("ms-resource://x/y", "", None), None);
		let NonAscii = r"C:\Users\ÖÖzz\app.exe";
		assert!(!NonAscii.is_char_boundary(12));
		assert_eq!(parse_icon_spec(NonAscii, "", None), None);

	}

	#[test]
	fn relative_and_mrt_scaled_package_icon_assets_resolve_and_decode_directly() {

		let Dir = std::env::temp_dir().join(format!("fw-pkgverbs-icons-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		let Assets = Dir.join("Assets");
		std::fs::create_dir_all(&Assets).unwrap();

		let ScaledPng = Assets.join("logo.scale-200.png");
		let Img = image::RgbaImage::from_pixel(8, 8, image::Rgba([220, 30, 40, 255]));
		Img.save(&ScaledPng).unwrap();
		let Spec = parse_icon_spec("Assets/logo.png", "", Some(&Dir)).expect("relative MRT asset resolves");
		assert_eq!(Spec, IconSpec { path: ScaledPng, index: None });
		let Bgra = load_icon(&Spec, 32).expect("PNG asset decodes directly");
		assert_eq!((Bgra.width, Bgra.height), (32, 32));
		let Center = ((16 * 32 + 16) * 4) as usize;
		assert_eq!(&Bgra.data[Center..Center + 4], &[40, 30, 220, 255]);

		let SvgPath = Assets.join("clip.svg");
		std::fs::write(&SvgPath, r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#10c020"/></svg>"##).unwrap();
		let SvgSpec = parse_icon_spec(&SvgPath.display().to_string().replace('\\', "/"), "", None).expect("SVG path parses");
		let SvgBgra = load_icon(&SvgSpec, 32).expect("SVG renders directly");
		assert_eq!((SvgBgra.width, SvgBgra.height), (32, 32));
		assert_eq!(&SvgBgra.data[Center..Center + 4], &[0x20, 0xc0, 0x10, 255]);

		let Shell32 = PathBuf::from(crate::localized::expand_env(r"%SystemRoot%\System32\shell32.dll"));
		if Shell32.exists() {
			let DllSpec = parse_icon_spec(r"%SystemRoot%/System32/shell32.dll,-3", "", None).expect("DLL resource spec parses");
			assert_eq!(DllSpec.index, Some(-3));
			let DllBgra = load_icon(&DllSpec, 32).expect("DLL resource icon extracts");
			assert_eq!((DllBgra.width, DllBgra.height), (32, 32));
			assert!(DllBgra.data.chunks_exact(4).any(|p| p[3] > 0), "extracted icon is not blank");
		}

		let _ = std::fs::remove_dir_all(&Dir);

	}
}

#[cfg(test)]
mod manual {
	#[test]
	#[ignore]
	fn declared_look() {
		for D in super::declared() {
			println!("{} {:?} {:?}", D.package_full, D.types, D.clsid);
		}
	}

	#[test]
	#[ignore]
	fn manual_list_this_pcs_packaged_commands() {

		use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
		unsafe {
			let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		}
		let Dir = std::env::temp_dir().join("fw-pkgverbs-manual");
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("note.txt");
		std::fs::write(&File, b"x").unwrap();
		println!("declared: {}", super::declared().len());
		for (What, Items, Bg) in [("folder", vec![Dir.clone()], false), ("text file", vec![File.clone()], false), ("background", vec![Dir.clone()], true)] {
			let Shown = super::for_items(&Items, Bg);
			let Line: Vec<String> = Shown
				.iter()
				.map(|S| {
					let Loaded = S.icon.as_ref().and_then(|Spec| super::load_icon(Spec, 32)).is_some();
					format!("{} (spec {}, loaded {}, {} below)", S.title, S.icon.is_some(), Loaded, S.sub.len())
				})
				.collect();
			println!("{What}: {Line:?}");
		}
		let _ = std::fs::remove_dir_all(Dir);

	}

	#[test]
	fn windows_terminal_s_packages_are_known_by_family() {

		assert!(super::is_windows_terminal_family("Microsoft.WindowsTerminal_8wekyb3d8bbwe"));
		assert!(super::is_windows_terminal_family("Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe"));
		assert!(!super::is_windows_terminal_family("Microsoft.WindowsNotepad_8wekyb3d8bbwe"));
		assert!(!super::is_windows_terminal_family(""));

	}
}
