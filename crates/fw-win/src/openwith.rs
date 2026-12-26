use std::path::{Path, PathBuf};

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{ASSOC_FILTER_NONE, ASSOC_FILTER_RECOMMENDED, IAssocHandler};

use crate::ctxmenu::ShellIcon;

#[derive(Debug, Clone)]
pub struct App {
	pub name: String,
	pub id: String,
	pub icon_location: String,
	pub icon_index: i32,
	pub icon: Option<ShellIcon>,
}

pub fn handlers(Ext: &str) -> Vec<App> {

	crate::shell::ensure_com();
	let mut Out: Vec<App> = Vec::new();
	for app in enumerate(Ext, ASSOC_FILTER_RECOMMENDED) {
		push_handler(&mut Out, app);
	}
	if Out.is_empty() {
		for app in enumerate(Ext, ASSOC_FILTER_NONE) {
			push_handler(&mut Out, app);
		}
	}
	for app in &mut Out {
		app.icon = app_icon(&app.icon_location, app.icon_index);
	}
	Out

}

fn push_handler(Out: &mut Vec<App>, app: App) {

	if app.name.is_empty() || Out.iter().any(|a| a.id == app.id) {
		return;
	}
	Out.push(app);

}

fn handler_id(H: &IAssocHandler, Name: &str) -> String {

	let Id = handler_text(H, |H| unsafe { H.GetName() });
	if Id.is_empty() { Name.to_string() } else { Id }

}

fn enumerate(Ext: &str, Filter: windows::Win32::UI::Shell::ASSOC_FILTER) -> Vec<App> {

	let Ok(En) = (unsafe { windows::Win32::UI::Shell::SHAssocEnumHandlers(&windows::core::HSTRING::from(Ext), Filter) }) else {
		return Vec::new();
	};
	let mut Out = Vec::new();
	loop {
		let mut H: [Option<IAssocHandler>; 1] = [None];
		let mut N = 0u32;
		if unsafe { En.Next(&mut H, Some(&mut N)) }.is_err() || N == 0 {
			break;
		}
		let Some(H) = H[0].take() else { break };
		let Name = handler_text(&H, |H| unsafe { H.GetUIName() });
		let Id = handler_id(&H, &Name);
		let mut Location = windows::core::PWSTR::null();
		let mut Index = 0i32;
		let IconLocation = if unsafe { H.GetIconLocation(&mut Location, &mut Index) }.is_ok() {
			take_pwstr(Location)
		} else {
			String::new()
		};
		Out.push(App { name: Name, id: Id, icon_location: IconLocation, icon_index: Index, icon: None });
	}
	Out

}

fn handler_text<F>(H: &IAssocHandler, Get: F) -> String
where
	F: FnOnce(&IAssocHandler) -> windows::core::Result<windows::core::PWSTR>,
{
	Get(H).map(take_pwstr).unwrap_or_default()
}

fn take_pwstr(P: windows::core::PWSTR) -> String {

	if P.is_null() {
		return String::new();
	}
	let S = unsafe { P.to_string() }.unwrap_or_default();
	unsafe { CoTaskMemFree(Some(P.0 as _)) };
	S

}

fn app_icon(Location: &str, _index: i32) -> Option<ShellIcon> {

	let Px = (16 * unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() }.max(96)).div_ceil(96);
	let Bgra = if let Some((Family, File)) = package_icon_file(Location) {
		crate::dock::iconload::package_unplated_file(&Family, &File, Px)
	} else {
		let (path, Idx) = split_location(Location)?;
		let path = PathBuf::from(crate::localized::expand_env(path.trim().trim_matches('"')));
		let Ext = path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
		match Ext.as_str() {
			"svg" => crate::pkgverbs::load_icon(&crate::pkgverbs::IconSpec { path, index: None }, Px),
			"png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" | "tif" | "tiff" => crate::pkgverbs::load_icon(&crate::pkgverbs::IconSpec { path, index: None }, Px),
			_ => crate::dock::icons::extract_resource(&path, Idx, Px),
		}
	}?;
	let Fitted = crate::dock::icons::fit_square(&Bgra, 16);
	Some(ShellIcon { width: Fitted.width, height: Fitted.height, bgra: Fitted.data, monochrome: false })

}

fn split_location(Location: &str) -> Option<(&str, i32)> {

	let S = Location.trim();
	if S.is_empty() {
		return None;
	}
	match S.rfind(',') {
		Some(I) if S[I + 1..].trim().parse::<i32>().is_ok() => Some((&S[..I], S[I + 1..].trim().parse().unwrap_or(0))),
		_ => Some((S, 0)),
	}

}

fn package_icon_file(Location: &str) -> Option<(String, String)> {

	let Inner = Location.strip_prefix("@{")?.strip_suffix('}')?;
	let (FullName, Resource) = Inner.split_once('?')?;
	let Parts: Vec<&str> = FullName.split('_').collect();
	let [Name, _, _, _, Publisher] = Parts[..] else { return None };
	let path = Resource.strip_prefix("ms-resource://")?;
	let At = path.to_ascii_lowercase().find("/files/")?;
	let File = &path[At + "/files/".len()..];
	(!Name.is_empty() && !Publisher.is_empty() && !File.is_empty()).then(|| (format!("{Name}_{Publisher}"), File.to_string()))

}

pub fn ext_for_items(Items: &[PathBuf]) -> Option<String> {

	let Ext = |P: &Path| fw_core::openrules::type_ext(P).map(|E| format!(".{}", E.to_lowercase()));
	let First = Ext(Items.first()?)?;
	Items.iter().all(|P| Ext(P).as_ref() == Some(&First)).then_some(First)

}

pub fn invoke(Ext: &str, Id: &str, Items: &[PathBuf]) -> anyhow::Result<()> {

	crate::shell::ensure_com();
	let Handler = find_handler(Ext, Id).ok_or_else(|| anyhow::anyhow!("no handler {Id:?} for {Ext}"))?;
	let Data = crate::ctxmenu::data_object_for(Items)?;
	unsafe { Handler.Invoke(Some(&Data)) }?;
	Ok(())

}

fn find_handler(Ext: &str, Id: &str) -> Option<IAssocHandler> {

	for Filter in [ASSOC_FILTER_RECOMMENDED, ASSOC_FILTER_NONE] {
		let Ok(En) = (unsafe { windows::Win32::UI::Shell::SHAssocEnumHandlers(&windows::core::HSTRING::from(Ext), Filter) }) else {
			continue;
		};
		loop {
			let mut H: [Option<IAssocHandler>; 1] = [None];
			let mut N = 0u32;
			if unsafe { En.Next(&mut H, Some(&mut N)) }.is_err() || N == 0 {
				break;
			}
			let Some(H) = H[0].take() else { break };
			let Name = handler_text(&H, |H| unsafe { H.GetUIName() });
			if handler_id(&H, &Name) == Id {
				return Some(H);
			}
		}
	}
	None

}

#[cfg(test)]
mod tests {
	use super::{ext_for_items, package_icon_file, push_handler, split_location, App};
	use std::path::PathBuf;

	#[test]
	fn an_extension_is_the_items_own_when_they_all_share_it() {

		assert_eq!(ext_for_items(&[PathBuf::from(r"C:\a\b.GLB")]).as_deref(), Some(".glb"));
		assert_eq!(ext_for_items(&[PathBuf::from(r"C:\a\b.glb"), PathBuf::from(r"C:\a\c.glb")]).as_deref(), Some(".glb"));
		assert_eq!(ext_for_items(&[PathBuf::from(r"C:\a\b.glb"), PathBuf::from(r"C:\a\c.mkv")]), None);
		assert_eq!(ext_for_items(&[PathBuf::from(r"C:\a\b")]), None);
		assert_eq!(ext_for_items(&[PathBuf::from(r"C:\a\.gitignore")]).as_deref(), Some(".gitignore"));
		assert_eq!(ext_for_items(&[PathBuf::from(".gitignore")]).as_deref(), Some(".gitignore"));
		assert_eq!(ext_for_items(&[]), None);

	}

	#[test]
	fn two_versions_with_one_display_name_both_stand() {

		let app = |Name: &str, Id: &str| App { name: Name.into(), id: Id.into(), icon_location: String::new(), icon_index: 0, icon: None };
		let mut Out = Vec::new();
		push_handler(&mut Out, app("TouchDesigner", r"C:\TD2023\TouchDesigner.exe"));
		push_handler(&mut Out, app("TouchDesigner", r"C:\TD2025\TouchDesigner.exe"));
		push_handler(&mut Out, app("TouchDesigner", r"C:\TD2023\TouchDesigner.exe"));
		push_handler(&mut Out, app("", r"C:\x.exe"));
		assert_eq!(Out.len(), 2);

	}

	#[test]
	fn a_location_splits_at_its_numeric_index_only() {

		assert_eq!(split_location(r"C:\app.exe,-2"), Some((r"C:\app.exe", -2)));
		assert_eq!(split_location(r"C:\app.png"), Some((r"C:\app.png", 0)));
		assert_eq!(split_location(""), None);
		assert_eq!(split_location("   "), None);

	}

	#[test]
	fn a_package_location_gives_its_family_and_logo_file() {

		let Loc = "@{Microsoft.Paint_11.2609.441.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.Paint/Files/Assets/PaintAppList.png}";
		assert_eq!(package_icon_file(Loc), Some(("Microsoft.Paint_8wekyb3d8bbwe".into(), "Assets/PaintAppList.png".into())));
		assert_eq!(package_icon_file(r"C:\Program Files\app.exe"), None);
		assert_eq!(package_icon_file("@{odd}"), None);

	}
}
