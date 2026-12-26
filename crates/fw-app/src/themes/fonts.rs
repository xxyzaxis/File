use std::borrow::Cow;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use gpui::{App, AppContext};

use super::{Theme, current, dir, match_family};

fn active_family<'a>(Request: &'a Arc<Theme>, Active: Option<&Arc<Theme>>) -> Option<&'a str> {

	if !Arc::ptr_eq(Request, Active?) {
		return None;
	}
	Request.font.as_deref()

}

#[derive(Default)]
struct Embedded(Vec<String>);
impl gpui::Global for Embedded {}

pub fn personal_fonts(Cx: &App) -> Vec<String> {

	let mut Names = Cx.text_system().all_font_names();
	if let Some(embedded) = Cx.try_global::<Embedded>() {
		Names.retain(|Name| !embedded.0.contains(Name));
	}
	Names

}

pub fn prepare_font(Cx: &mut App) {

	let Some(theme) = current() else { return };
	let Some(Family) = theme.font.clone() else { return };
	if theme.font_started.set(()).is_err() {
		return;
	}
	crate::ui_font::prepare(&Family, Cx);
	if let Some(Found) = match_family(&Family, personal_fonts(Cx)) {
		let _ = theme.resolved_font.set(Some(Found));
		return;
	}
	let Some(Folder) = dir().map(|D| D.join(&theme.name)) else { return };
	let Job = Cx.background_spawn(async move { read_faces(&Folder, &Family) });
	Cx.spawn(async move |Cx| {
		let Faces = Job.await;
		Cx.update(|Cx| {
			let Some(Family) = active_family(&theme, current().as_ref()) else { return };
			let Found = register(Cx, Family, Faces);
			let Available = Found.is_some();
			let _ = theme.resolved_font.set(Found);
			if Available {
				log::info!("theme {}: loaded embedded font {Family:?}", theme.name);
				crate::settings::apply_window_theme(Cx);
				Cx.refresh_windows();
			} else {
				log::warn!("theme {}: font {Family:?} unavailable, using personal font", theme.name);
			}
		});
	}).detach();

}

fn register(Cx: &mut App, Family: &str, Faces: Vec<Cow<'static, [u8]>>) -> Option<String> {

	if Faces.is_empty() {
		return None;
	}
	let Before = Cx.text_system().all_font_names();
	if let Some(Name) = match_family(Family, Before.clone()) {
		return Some(Name);
	}
	if let Err(E) = Cx.text_system().add_fonts(Faces) {
		log::warn!("theme: cannot register {Family:?}: {E:#}");
	}
	let After = Cx.text_system().all_font_names();
	let embedded = Cx.default_global::<Embedded>();
	embedded.0.extend(After.iter().filter(|N| !Before.contains(N)).cloned());
	match_family(Family, After)

}

fn local(path: &Path, Directory: bool) -> bool {

	let Ok(Meta) = path.symlink_metadata() else { return false };
	#[cfg(windows)]
	{
		use std::os::windows::fs::MetadataExt;
		if Meta.file_attributes() & 0x400 != 0 {
			return false;
		}
	}
	if Directory { Meta.is_dir() } else { Meta.is_file() }

}

fn matches_family(Data: &[u8], Family: &str) -> bool {

	use ttf_parser::name_id::{FAMILY, TYPOGRAPHIC_FAMILY};
	let Ok(Face) = ttf_parser::Face::parse(Data, 0) else { return false };
	Face.names().into_iter().any(|Name| {
		matches!(Name.name_id, FAMILY | TYPOGRAPHIC_FAMILY)
			&& Name.to_string().is_some_and(|S| S.eq_ignore_ascii_case(Family))
	})

}

fn read_faces(Folder: &Path, Family: &str) -> Vec<Cow<'static, [u8]>> {

	let Fonts = Folder.join("fonts");
	let mut Faces = Vec::new();
	if !local(Folder, true) || !local(&Fonts, true) {
		return Faces;
	}
	let Ok(Entries) = std::fs::read_dir(Fonts) else { return Faces };
	let mut Remaining = 64 * 1024 * 1024u64;
	for Entry in Entries.take(256).flatten() {
		let path = Entry.path();
		let Some(Ext) = path.extension() else { continue };
		if !(Ext.eq_ignore_ascii_case("ttf") || Ext.eq_ignore_ascii_case("otf")) || !local(&path, false) {
			continue;
		}
		let Ok(File) = std::fs::File::open(&path) else { continue };
		if !File.metadata().is_ok_and(|M| M.len() <= Remaining) {
			continue;
		}
		let mut Data = Vec::new();
		let Limit = Remaining;
		let Result = File.take(Limit + 1).read_to_end(&mut Data);
		Remaining = Remaining.saturating_sub(Data.len() as u64);
		if Result.is_ok() && Data.len() as u64 <= Limit && !Data.starts_with(b"ttcf") && matches_family(&Data, Family) {
			Faces.push(Cow::Owned(Data));
		}
		if Remaining == 0 || Faces.len() == 32 {
			break;
		}
	}
	Faces

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs;

	#[test]
	fn a_late_read_cannot_apply_after_switching_off_or_reloading() {

		let Load = || Arc::new(Theme { name: "Sample".into(), font: Some("Sample Sans".into()), ..Default::default() });
		let Request = Load();
		assert_eq!(active_family(&Request, Some(&Request)), Some("Sample Sans"));
		assert_eq!(active_family(&Request, None), None);
		assert_eq!(active_family(&Request, Some(&Load())), None);

	}

	#[test]
	fn only_matching_faces_directly_in_fonts_are_loaded() {

		let Root = std::env::temp_dir().join(format!("fw-faces-{}-{:?}", std::process::id(), std::thread::current().id()));
		fs::create_dir(&Root).unwrap();
		assert!(read_faces(&Root, "Inal Sans").is_empty());
		let Fonts = Root.join("fonts");
		fs::create_dir_all(Fonts.join("nested")).unwrap();
		let Assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts");
		let Regular = Assets.join("InalSans-Regular.ttf");
		fs::copy(&Regular, Fonts.join("unrelated-name.TTF")).unwrap();
		fs::copy(Assets.join("InalSans-Bold.ttf"), Fonts.join("bold.ttf")).unwrap();
		fs::copy(&Regular, Fonts.join("nested/extra.ttf")).unwrap();
		fs::copy(&Regular, Fonts.join("ignored.bin")).unwrap();
		fs::copy(Assets.join("BricolageGrotesque-Regular.otf"), Fonts.join("other.OTF")).unwrap();
		fs::write(Fonts.join("invalid.ttf"), b"broken").unwrap();
		assert_eq!(read_faces(&Root, "inal sans").len(), 2);
		assert_eq!(read_faces(&Root, "Bricolage Grotesque").len(), 1);
		assert!(read_faces(&Root, "../Inal Sans").is_empty());
		fs::remove_dir_all(Root).unwrap();

	}
}
