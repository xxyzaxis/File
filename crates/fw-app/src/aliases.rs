use std::path::{Path, PathBuf};
use std::sync::RwLock;

pub const PREFIX: char = '@';

static ALIASES: RwLock<Vec<(String, PathBuf)>> = RwLock::new(Vec::new());

pub fn set(List: impl IntoIterator<Item = (String, PathBuf)>) {

	let mut V: Vec<(String, PathBuf)> = List.into_iter().collect();
	V.sort_by_key(|(N, _)| N.to_lowercase());
	if let Ok(mut A) = ALIASES.write() {
		*A = V;
	}

}

pub fn all() -> Vec<(String, PathBuf)> {
	ALIASES.read().map(|A| A.clone()).unwrap_or_default()
}

pub fn is_valid_name(Name: &str) -> bool {

	let N = Name.trim();
	!N.is_empty() && !N.contains(['\\', '/']) && !N.starts_with(PREFIX)

}

fn split(Text: &str) -> Option<(&str, &str)> {

	let Rest = Text.trim().strip_prefix(PREFIX)?;
	Some(match Rest.find(['\\', '/']) {
		Some(I) => (Rest[..I].trim(), &Rest[I..]),
		None => (Rest.trim(), ""),
	})

}

pub fn resolve(Text: &str) -> Option<String> {
	resolve_in(Text, &all())
}

fn resolve_in(Text: &str, List: &[(String, PathBuf)]) -> Option<String> {

	let (Name, Sub) = split(Text)?;
	let (_, path) = List.iter().find(|(N, _)| N.eq_ignore_ascii_case(Name) || N.to_lowercase() == Name.to_lowercase())?;
	let Base = path.to_string_lossy();
	let Base = Base.trim_end_matches(['\\', '/']);
	Some(if Sub.is_empty() { format!("{Base}\\") } else { format!("{Base}{}", Sub.replace('/', "\\")) })

}

pub fn matches(Text: &str) -> Vec<(String, PathBuf)> {
	match split(Text) {
		Some((Q, "")) => {
			let Q = Q.to_lowercase();
			all().into_iter().filter(|(N, _)| N.to_lowercase().starts_with(&Q)).collect()
		}
		_ => Vec::new(),
	}
}

pub fn name_of(Dir: &Path) -> Option<String> {
	all().into_iter().find(|(_, P)| P == Dir).map(|(N, _)| N)
}

pub fn edit_dialog(Dir: PathBuf, Window: &mut gpui::Window, Cx: &mut gpui::App) {

	use crate::prompt::{Button, Kind};
	use crate::t;
	let Current = name_of(&Dir);
	let folder = Dir.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| Dir.to_string_lossy().into_owned());
	let Initial = Current.clone().unwrap_or_else(|| folder.to_lowercase().replace(' ', "-"));
	let Message = format!("{} @{}", t!("Adres çubuğuna yazarak bu klasöre gidin:"), Initial);
	let mut Buttons = vec![Button::new(t!("Kaydet"), Kind::Primary, {
		let Dir = Dir.clone();
		let Current = Current.clone();
		move |text, _, Cx| {
			let name = text.unwrap_or_default().trim().trim_start_matches(PREFIX).trim().to_string();
			if !is_valid_name(&name) {
				return Err(t!("Ad boş olamaz ve \\ ya da / içeremez").to_string());
			}
			let taken = all().into_iter().any(|(N, p)| N.to_lowercase() == name.to_lowercase() && p != Dir);
			if taken {
				return Err(t!("Bu ad başka bir klasörde kullanılıyor").to_string());
			}
			let (Dir, Current) = (Dir.clone(), Current.clone());
			crate::settings::update(Cx, move |S| {
				if let Some(Old) = &Current {
					S.folder_aliases.remove(Old);
				}
				S.folder_aliases.insert(name, Dir);
			});
			Ok(())
		}
	})];
	if let Some(Old) = Current {
		Buttons.push(Button::new(t!("Kaldır"), Kind::Danger, move |_, _, Cx| {
			let Old = Old.clone();
			crate::settings::update(Cx, move |S| {
				S.folder_aliases.remove(&Old);
			});
			Ok(())
		}));
	}
	Buttons.push(Button::cancel());
	crate::prompt::show(
		format!("{} — {folder}", t!("Klasör takma adı")),
		Some(Message),
		Some((Initial, t!("ad").to_string())),
		Buttons,
		Window,
		Cx,
	);

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn resolves_names_and_sub_paths() {

		let List = vec![("proje".to_string(), PathBuf::from(r"D:\İşler\Proje")), ("Ölçüm".to_string(), PathBuf::from(r"E:\data\"))];
		assert_eq!(resolve_in("@proje", &List).as_deref(), Some(r"D:\İşler\Proje\"));
		assert_eq!(resolve_in("@PROJE\\src/lib", &List).as_deref(), Some(r"D:\İşler\Proje\src\lib"));
		assert_eq!(resolve_in(" @ölçüm\\", &List).as_deref(), Some(r"E:\data\"));
		assert_eq!(resolve_in("@yok", &List), None);
		assert_eq!(resolve_in(r"C:\proje", &List), None);
		assert!(is_valid_name("iş"));
		assert!(!is_valid_name("a\\b"));
		assert!(!is_valid_name("  "));

	}
}
