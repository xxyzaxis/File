use crate::settings_nav::Sub;

const START_WITH_SYSTEM: &str =
	if cfg!(target_os = "linux") { "Oturum açıldığında foldwick'i aç" } else { "Windows başladığında foldwick'i aç" };

pub fn related(sub: Sub) -> &'static [(Sub, &'static str)] {
	match sub {
		Sub::FilesCopy => &[(Sub::ContextMenu, "Tüm komutları göster")],
		Sub::ContextMenu => &[(Sub::FilesArchives, "Sıkıştır'a tıklayınca"), (Sub::FilesArchives, "Çıkar'a tıklayınca"), (Sub::AppearanceWindow, "Windows'un simgeleri: menülerde")],
		Sub::FilesArchives => &[(Sub::ContextMenu, "Tüm komutları göster")],
		Sub::FilesPreview => &[(Sub::LookWindow, "DirectLook: Boşlukla önizleme"), (Sub::FilesSizes, "Klasör boyutu yalnızca istenince")],
		Sub::FilesBehaviour => &[(Sub::FilesSizes, "Üzerine gelince klasör boyutlarını hesapla")],
		Sub::FileSearch => &[(Sub::HyperSearch, "Web araması"), (Sub::FilesSizes, "Klasör boyutlarını Everything'den al")],
		Sub::FilesSizes => &[(Sub::FileSearch, "foldwick'in ad dizini (hızlı)")],
		Sub::AppearanceWindow => &[(Sub::AppearanceGlass, "Düz Dock (camsız)")],
		Sub::AppearanceText => &[(Sub::FilesView, "Sıkışık öğeler"), (Sub::AppearanceWindow, "Kompakt menüler"), (Sub::DockRight, "Tepsi simgeleri sık dursun")],
		Sub::AppearanceGlass => &[(Sub::DockAltTab, "Değiştiricinin arkasında cam"), (Sub::WindowsDialogs, "Aç / Kaydet penceresinde de HyperGlass")],
		Sub::DockGeneral => &[(Sub::Desktop, "Masaüstü simgelerini göster")],
		Sub::WindowsExplorer => &[(Sub::WindowsStartup, START_WITH_SYSTEM)],
		Sub::Tabs => &[(Sub::TwinPane, "Yeni sekmeleri çift bölmeyle aç")],
		Sub::TwinPane => &[(Sub::Tabs, "Yeni sekme şunu açar")],
		Sub::Scrolling => &[(Sub::FilesBehaviour, "Öğeleri tek tıklamayla aç"), (Sub::FilesBehaviour, "Üzerine gelince seç")],
		Sub::About => &[(Sub::Updates, "Güncelleme kanalı")],
		Sub::Performance => &[(Sub::AppearanceGlass, "Dock performans kipi")],
		Sub::ShortcutsGlobal => &[
			(Sub::HyperSearch, "HyperSearch kısayolu"),
			(Sub::DockLeft, "Windows tuşu foldwick Başlat'ını açsın"),
			(Sub::DockAltTab, "Alt+Tab foldwick'in pencere değiştiricisini açsın"),
			(Sub::AddonHyperTask, "Ctrl+Shift+Esc HyperTask'i açsın"),
			(Sub::LookContent, "Metinde satır numaraları"),
			(Sub::LookContent, "Metinde sözcük kaydırma"),
		],
		_ => &[],
	}
}

#[cfg(all(test, windows))]
mod tests {
	use super::related;
	use crate::settings_nav::{SUBS, Sub};

	fn sub_of_title(Title: &str) -> Option<Sub> {

		if let Some(E) = crate::dock_page::entries().into_iter().find(|E| E.title == Title) {
			return Some(E.section.sub());
		}
		if crate::desktop_page::entries().iter().any(|E| E.title == Title) {
			return Some(Sub::Desktop);
		}
		let Src = include_str!("settings_view.rs");
		if let Some(sub) = sub_in_appearance(Src, Title) {
			return Some(sub);
		}
		if let Some(sub) = sub_in_addon_settings(Title) {
			return Some(sub);
		}
		let Names: Vec<(String, Sub)> = SUBS.iter().map(|I| (format!("{:?}", I.sub), I.sub)).collect();
		let ByName = |N: &str| Names.iter().find(|(S, _)| S == N).map(|X| X.1);
		for (Func, Home) in [
			("general", Sub::GeneralLanguage),
			("files", Sub::FilesView),
			("advanced", Sub::GeneralBackup),
			("look", Sub::LookWindow),
			("layout", Sub::FilesLayout),
			("quick_search_cards", Sub::HyperSearch),
			("actions", Sub::Shortcuts),
			("about", Sub::About),
		] {
			let Start = Src.find(&format!("\nfn {Func}(")).unwrap_or_else(|| panic!("fn {Func}"));
			let End = Src[Start + 1..].find("\nfn ").map_or(Src.len(), |E| Start + 1 + E);
			let Body = &Src[Start..End];
			let Some(At) = Body.find(&format!("t!(\"{Title}\")")) else { continue };
			let Before = &Body[..At];
			let Mark = ["part_at(", "note_as("].iter().filter_map(|M| Before.rfind(M)).max();
			return Some(match Mark {
				Some(M) => {
					let Line = &Before[M..];
					let S = Line.find("Sub::").expect("a mark names a sub") + 5;
					ByName(&Line[S..].chars().take_while(|C| C.is_alphanumeric()).collect::<String>()).expect("a known sub")
				}
				None => Home,
			});
		}
		None

	}

	fn sub_in_addon_settings(Title: &str) -> Option<Sub> {

		let Src = include_str!("addons_page.rs");
		let Start = Src.find("\nfn addon_settings(")?;
		let End = Src[Start + 1..].find("\nfn ").map_or(Src.len(), |E| Start + 1 + E);
		let Body = &Src[Start..End];
		let At = Body.find(&format!("t!(\"{Title}\")"))?;
		let Before = &Body[..At];
		[
			("crate::hyperdownload::ID =>", Sub::AddonHyperDownload),
			("\"hypertask\" =>", Sub::AddonHyperTask),
			("crate::ctx_menu::INALTERM =>", Sub::AddonInalterm),
			("\"hypersnip\" =>", Sub::AddonHypersnip),
			("crate::hyperdrive::ID =>", Sub::AddonHyperdrive),
		]
		.iter()
		.filter_map(|(Arm, sub)| Before.rfind(Arm).map(|I| (I, *sub)))
		.max_by_key(|X| X.0)
		.map(|X| X.1)

	}

	fn sub_in_appearance(Src: &str, Title: &str) -> Option<Sub> {

		let Start = Src.find("\nfn appearance(")?;
		let End = Src[Start + 1..].find("\nfn ").map_or(Src.len(), |E| Start + 1 + E);
		let Body = &Src[Start..End];
		let At = Body.find(&format!("t!(\"{Title}\")"))?;
		group_before(&Body[..At])

	}

	fn group_before(Before: &str) -> Option<Sub> {

		let G = Before.rfind("ag(AppearanceGroup::")? + "ag(AppearanceGroup::".len();
		Some(match Before[G..].split(')').next()? {
			"Theme" => Sub::AppearanceTheme,
			"Glass" => Sub::AppearanceGlass,
			"Text" => Sub::AppearanceText,
			"Window" | "WinIcons" => Sub::AppearanceWindow,
			"Tabs" => Sub::Tabs,
			"Toolbar" => Sub::AppearanceBars,
			"Sidebar" => Sub::AppearanceSidebar,
			"Files" => Sub::FilesView,
			"Preview" => Sub::FilesPreview,
			"Home" => Sub::AppearanceHome,
			_ => return None,
		})

	}

	#[test]
	fn every_related_setting_exists_where_it_points() {
		for Info in &SUBS {
			for &(To, Title) in related(Info.sub) {
				assert_ne!(To, Info.sub, "{:?} links to itself", Info.sub);
				assert!(crate::settings_nav::info(To).ready, "{Title} (linked from {:?}) is on a page that is not ready", Info.sub);
				assert_eq!(sub_of_title(Title), Some(To), "{Title} (linked from {:?}) is not on {To:?}", Info.sub);
				assert!(crate::i18n_en::EN.iter().any(|(k, _)| *k == Title), "{Title} has no English");
			}
		}
	}

	fn subs_of_title(Title: &str) -> Vec<Sub> {

		let Src = include_str!("settings_view.rs");
		let Key = format!("t!(\"{Title}\")");
		let BodyOf = |Func: &str| {
			let Start = Src.find(&format!("\nfn {Func}(")).unwrap_or_else(|| panic!("fn {Func}"));
			let End = Src[Start + 1..].find("\nfn ").map_or(Src.len(), |E| Start + 1 + E);
			&Src[Start..End]
		};
		let Names: Vec<(String, Sub)> = SUBS.iter().map(|I| (format!("{:?}", I.sub), I.sub)).collect();
		let ByName = |N: &str| Names.iter().find(|(S, _)| S == N).map(|X| X.1);
		let mut Out: Vec<Sub> = sub_in_addon_settings(Title).into_iter().collect();
		let Body = BodyOf("appearance");
		for (At, _) in Body.match_indices(&Key) {
			if let Some(sub) = group_before(&Body[..At]) {
				Out.push(sub);
			}
		}
		for (Func, Home) in [
			("general", Sub::GeneralLanguage),
			("files", Sub::FilesView),
			("advanced", Sub::GeneralBackup),
			("look", Sub::LookWindow),
			("layout", Sub::FilesLayout),
			("quick_search_cards", Sub::HyperSearch),
			("actions", Sub::Shortcuts),
			("about", Sub::About),
		] {
			let Body = BodyOf(Func);
			for (At, _) in Body.match_indices(&Key) {
				let Before = &Body[..At];
				let Mark = ["part_at(", "note_as("].iter().filter_map(|M| Before.rfind(M)).max();
				Out.push(match Mark {
					Some(M) => {
						let Line = &Before[M..];
						let S = Line.find("Sub::").expect("a mark names a sub") + 5;
						ByName(&Line[S..].chars().take_while(|C| C.is_alphanumeric()).collect::<String>()).expect("a known sub")
					}
					None => Home,
				});
			}
		}
		Out

	}

	#[test]
	fn every_labelled_setting_is_drawn_on_its_home() {

		let Dock = crate::dock_page::entries();
		let Desktop = crate::desktop_page::entries();
		let mut Checked = 0;
		let mut Wrong = Vec::new();
		for &(Field, Title, _) in crate::settings_spec::LABELS {
			if Dock.iter().any(|E| E.field == Field) || Desktop.iter().any(|E| E.field == Field) {
				continue;
			}
			let Some(Home) = crate::settings_reset::sub_of_field(Field) else { continue };
			let Drawn = subs_of_title(Title);
			if Drawn.is_empty() {
				continue;
			}
			Checked += 1;
			if !Drawn.contains(&Home) {
				Wrong.push(format!("{Field} (\"{Title}\"): drawn on {Drawn:?}, its home is {Home:?}"));
			}
		}
		assert!(Wrong.is_empty(), "settings drawn away from their home:\n{}", Wrong.join("\n"));
		assert!(Checked > 150, "only {Checked} labelled settings were found in the sources");

	}

	#[test]
	fn the_shortcuts_everywhere_links_are_not_copies() {

		use crate::settings_reset::fields_on;
		let Here = fields_on(Sub::ShortcutsGlobal);
		assert!(!Here.is_empty(), "the page resets its fields");
		for sub in crate::settings_nav::SUBS.iter().map(|I| I.sub).filter(|S| *S != Sub::ShortcutsGlobal) {
			let Fields = fields_on(sub);
			for F in &Here {
				assert!(!Fields.contains(F), "{F} is on Shortcuts everywhere and is reset by {sub:?} too");
			}
		}
		assert!(!Here.contains(&"quick_search_keys"), "HyperSearch's key has its home on HyperSearch's page");
		for &(To, Title) in related(Sub::ShortcutsGlobal) {
			assert_ne!(sub_of_title(Title), Some(Sub::ShortcutsGlobal), "{Title} is drawn on Shortcuts everywhere: a copy");
			assert_ne!(To, Sub::ShortcutsGlobal);
		}

	}
}
