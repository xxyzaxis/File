use fw_ui::IconName as L;
use gpui::*;
use fw_core::desktop::virtuals::{IconChoice, VirtualKind};

use crate::dock::parts::{self, Part};
use crate::settings::Settings;
use crate::settings_view::{card_body, dropdown, section, shell};
use crate::t;
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
	General,
	Icons,
}

impl Section {
	pub(crate) const ALL: [Section; 2] = [Section::General, Section::Icons];

	pub(crate) fn title(self) -> &'static str {
		match self {
			Section::General => t!("Genel"),
			Section::Icons => t!("Masaüstü simgeleri"),
		}
	}
}

#[derive(Clone, Copy)]
pub(crate) enum Control {
	Choice(fn(&Settings) -> IconChoice, fn(&mut Settings, IconChoice)),
	Radius(fn(&Settings) -> u8, fn(&mut Settings, u8)),
	Switch(fn(&Settings) -> bool, fn(&mut Settings, bool)),
}

pub(crate) const RADII: [u8; 5] = [0, 8, 12, 16, 24];

pub(crate) fn radius_labels() -> Vec<(u8, String)> {
	RADII.iter().map(|&R| (R, if R == 0 { t!("Kapalı").to_string() } else { format!("{R} px") })).collect()
}

#[derive(Clone, Copy)]
pub(crate) struct Entry {
	pub id: &'static str,
	#[cfg_attr(not(test), allow(dead_code))]
	pub field: &'static str,
	pub section: Section,
	pub icon: L,
	pub title: &'static str,
	pub desc: &'static str,
	#[cfg_attr(not(test), allow(dead_code))]
	pub kind: Option<VirtualKind>,
	pub control: Control,
}

pub(crate) fn choice_labels() -> Vec<(IconChoice, String)> {
	vec![
		(IconChoice::Follow, t!("Windows ayarını izle").into()),
		(IconChoice::Show, t!("Göster").into()),
		(IconChoice::Hide, t!("Gizle").into()),
	]
}

pub(crate) fn intro() -> &'static str {
	t!("Masaüstü, Explorer'ın masaüstünün üstüne foldwick'in çizdiği masaüstüdür: duvar kâğıdınız, simgeleriniz, sürükle-bırak ve menüler. Varsayılan olarak kapalıdır.")
}

pub(crate) fn whose_line() -> &'static str {
	t!("Windows'un ayarları yalnızca okunur, hiçbir zaman değiştirilmez. \"Windows ayarını izle\" seçiliyken simge Windows'un kendi ayarına göre görünür; \"Göster\" ve \"Gizle\" yalnızca foldwick masaüstünü etkiler, Explorer'ın masaüstüne dokunmaz.")
}

pub(crate) fn layout_line() -> &'static str {
	t!("Simge boyutu, simge aralığı, ızgaraya hizalama, otomatik düzenleme ve sıralama masaüstünün yerleşimine aittir: masaüstüne sağ tıklayınca açılan menüden değiştirilir.")
}

pub(crate) fn kept_line() -> &'static str {
	t!("foldwick masaüstü kapalı: seçimleriniz kaydedilir ve masaüstü açılınca uygulanır.")
}

pub(crate) fn entries() -> Vec<Entry> {

	use Section::*;
	#[allow(clippy::too_many_arguments)]
	fn e(Id: &'static str, Field: &'static str, Section: Section, Icon: L, Title: &'static str, Desc: &'static str, Kind: Option<VirtualKind>, control: Control) -> Entry {
		Entry { id: Id, field: Field, section: Section, icon: Icon, title: Title, desc: Desc, kind: Kind, control }
	}
	vec![
		e(
			"desktop-keep-windows",
			"shell_desktop_cover",
			General,
			L::Monitor,
			t!("foldwick masaüstü (duvar kâğıdı ve simgeler)"),
			t!("Dock çalışırken foldwick kendi masaüstünü çizer. Kapalıyken Windows'un masaüstü, simgeleri ve masaüstünü düzenleyen başka programlar olduğu gibi kalır ve bu sayfadaki diğer seçimler bir şey yapmaz."),
			None,
			Control::Switch(|s| s.shell_desktop_cover, |s, v| s.shell_desktop_cover = v),
		),
		e(
			"desktop-show-icons",
			"desktop_show_icons",
			General,
			L::Eye,
			t!("Masaüstü simgelerini göster"),
			t!("\"Gizle\", dosyalar dahil bütün simgeleri saklar. Masaüstüne sağ tıklayınca açılan menüde de aynı anahtar vardır; ikisinden biri gizlediyse simgeler gizlidir."),
			None,
			Control::Choice(|s| s.desktop_show_icons, |s, v| s.desktop_show_icons = v),
		),
		e(
			"desktop-corner-radius",
			"desktop_corner_radius",
			General,
			L::Square,
			t!("Duvar kâğıdının köşelerini yuvarla (deneysel)"),
			t!("Masaüstünün duvar kâğıdı yuvarlak köşelerle çizilir; köşelerin arkası siyah kalır. Büyütülmüş bir pencere köşeyi kapatır: etki yalnızca masaüstü görünürken vardır."),
			None,
			Control::Radius(|s| s.desktop_corner_radius, |s, v| s.desktop_corner_radius = v),
		),
		e(
			"desktop-live-wallpaper",
			"desktop_live_wallpaper",
			General,
			L::Layers,
			t!("Hareketli duvar kâğıtlarıyla çalış (Wallpaper Engine, Lively)"),
			t!("Wallpaper Engine, Lively ve Rainmeter için: masaüstü saydam kalır, böylece simgelerin arkasına çizebilirler."),
			None,
			Control::Switch(|s| s.desktop_live_wallpaper, |s, v| s.desktop_live_wallpaper = v),
		),
		e(
			"desktop-hide-arrows", "desktop_hide_arrows", General, L::Link,
			t!("Masaüstünde kısayol oklarını gizle"),
			t!("Klasörlerdeki okları değiştirmez. Dosyalar sayfasında gizlenen oklar burada da gizli kalır."), None,
			Control::Switch(|s| s.desktop_hide_arrows, |s, v| s.desktop_hide_arrows = v),
		),
		e(
			"desktop-copy-windows",
			"desktop_copy_windows",
			General,
			L::Copy,
			t!("Windows masaüstünün yerleşimini kopyala"),
			t!("foldwick masaüstü bir sonraki açılışında, simgelerin Windows masaüstündeki yerlerini yeniden alır; böylece simgeleriniz karışmaz. Windows'un masaüstü kullanılırken bu anahtarı ve \"foldwick masaüstü\"nü açın. Kopyalanınca kendiliğinden kapanır; foldwick masaüstündeki mevcut yerleşimin yerini alır."),
			None,
			Control::Switch(|s| s.desktop_copy_windows, |s, v| s.desktop_copy_windows = v),
		),
		e(
			"desktop-icon-this-pc",
			"desktop_icon_this_pc",
			Icons,
			L::Monitor,
			t!("Bu bilgisayar"),
			t!("Çift tıklayınca foldwick'te açılır; sağ tık menüsünde Özellikler (Sistem) vardır."),
			Some(VirtualKind::ThisPc),
			Control::Choice(|s| s.desktop_icon_this_pc, |s, v| s.desktop_icon_this_pc = v),
		),
		e(
			"desktop-icon-user-files",
			"desktop_icon_user_files",
			Icons,
			L::User,
			t!("Kullanıcı dosyaları"),
			t!("Kullanıcı klasörünüz (Belgeler, Resimler, İndirilenler ve diğerleri)."),
			Some(VirtualKind::UserFiles),
			Control::Choice(|s| s.desktop_icon_user_files, |s, v| s.desktop_icon_user_files = v),
		),
		e(
			"desktop-icon-network",
			"desktop_icon_network",
			Icons,
			L::Network,
			t!("Ağ"),
			t!("Ağdaki bilgisayarlar ve paylaşımlar."),
			Some(VirtualKind::Network),
			Control::Choice(|s| s.desktop_icon_network, |s, v| s.desktop_icon_network = v),
		),
		e(
			"desktop-icon-recycle-bin",
			"desktop_icon_recycle_bin",
			Icons,
			L::Trash,
			t!("Geri Dönüşüm Kutusu"),
			t!("Dolu ya da boş olduğunu resminden gösterir; sağ tık menüsünde kutuyu boşaltma vardır, üzerine bırakılan dosyalar geri dönüşüm kutusuna gider."),
			Some(VirtualKind::RecycleBin),
			Control::Choice(|s| s.desktop_icon_recycle_bin, |s, v| s.desktop_icon_recycle_bin = v),
		),
		e(
			"desktop-icon-control-panel",
			"desktop_icon_control_panel",
			Icons,
			L::Settings,
			t!("Denetim Masası"),
			t!("Windows'un eski ayar sayfaları; Explorer'ın kendi penceresinde açılır."),
			Some(VirtualKind::ControlPanel),
			Control::Choice(|s| s.desktop_icon_control_panel, |s, v| s.desktop_icon_control_panel = v),
		),
	]

}

pub(crate) fn grouped(All: &[Entry]) -> Vec<(Section, Vec<Entry>)> {
	Section::ALL.iter().map(|&Sec| (Sec, All.iter().copied().filter(|E| E.section == Sec).collect::<Vec<_>>())).filter(|(_, V)| !V.is_empty()).collect()
}

pub(crate) fn page(P: &Palette, S: &Settings) -> Vec<AnyElement> {

	let Text = |T: &'static str| div().pb_1().text_sm().text_color(P.text_secondary).child(T).into_any_element();
	let mut Out: Vec<AnyElement> = vec![Text(intro()), Text(parts::desktop_comes_with_the_dock()), Text(whose_line()), Text(layout_line())];
	for (Sec, Rows) in grouped(&entries()) {
		Out.push(section(P, Sec.title()));
		for E in Rows {
			Out.push(row(P, S, &E));
		}
		if Sec == Section::Icons && !parts::runs(S, Part::Desktop) {
			Out.push(div().pt_1().text_xs().text_color(P.text_secondary).child(kept_line()).into_any_element());
		}
	}
	Out

}

pub(crate) fn switch_of(S: &Settings, Field: &str) -> Option<(bool, fn(&mut Settings, bool))> {

	let E = entries().into_iter().find(|E| E.field == Field)?;
	let Control::Switch(Get, Set) = E.control else { return None };
	Some((Get(S), Set))

}

fn row(P: &Palette, S: &Settings, E: &Entry) -> AnyElement {

	let control = match E.control {
		Control::Choice(Get, Set) => dropdown(E.id, P, Get(S), choice_labels(), Set),
		Control::Radius(Get, Set) => dropdown(E.id, P, Get(S), radius_labels(), Set),
		Control::Switch(Get, Set) => crate::settings_view::sw(E.id, P, Get(S), Set),
	};
	shell(P).child(card_body(P, E.icon, E.title.into(), Some(E.desc.into()), Some(control))).into_any_element()

}

#[cfg(test)]
mod tests {
	use std::collections::HashSet;

	use fw_core::desktop::virtuals::{IconChoice, VirtualKind};

	use super::{Control, Entry, Section, choice_labels, entries, grouped, intro, kept_line, layout_line, whose_line};
	use crate::dock::parts;
	use crate::dock_page::while_turkish;
	use crate::settings::Settings;

	#[test]
	fn ids_and_fields_are_unique() {

		let All = entries();
		let Ids: HashSet<_> = All.iter().map(|E| E.id).collect();
		let Fields: HashSet<_> = All.iter().map(|E| E.field).collect();
		assert_eq!(Ids.len(), All.len(), "an element id is used twice");
		assert_eq!(Fields.len(), All.len(), "a setting is on the page twice");

	}

	fn struct_fields() -> HashSet<String> {
		include_str!("../../fw-settings/src/lib.rs")
			.lines()
			.filter_map(|L| {
				let Rest = L.trim_start().strip_prefix("pub ")?;
				let Name = Rest.split(':').next()?.trim();
				let Ours = Name.starts_with("desktop_") || Name == "shell_desktop_cover";
				(Ours && Rest.contains(':') && !Rest.contains('(')).then(|| Name.to_string())
			})
			.collect()
	}

	#[test]
	fn every_desktop_setting_is_on_the_page_and_nothing_else() {

		let OnPage: HashSet<String> = entries().iter().map(|E| E.field.to_string()).collect();
		let InStruct = struct_fields();
		assert!(InStruct.len() >= 6, "the source scan found too little: {InStruct:?}");
		let Missing: Vec<_> = InStruct.difference(&OnPage).collect();
		let Unknown: Vec<_> = OnPage.difference(&InStruct).collect();
		assert!(Missing.is_empty(), "settings with no place on the Masaüstü page: {Missing:?}");
		assert!(Unknown.is_empty(), "entries for a setting that does not exist: {Unknown:?}");

	}

	#[test]
	fn nothing_of_the_desktop_is_left_on_the_dock_the_developer_or_the_advanced_page() {

		let Others = [("settings_view.rs", include_str!("settings_view.rs")), ("dock_page.rs", include_str!("dock_page.rs"))];
		for E in entries() {
			let Needle = format!(".{}", E.field);
			for (File, Src) in Others {
				let Used = Src.match_indices(&Needle).any(|(At, _)| !Src[At + Needle.len()..].starts_with(|C: char| C.is_alphanumeric() || C == '_'));
				assert!(!Used, "{} is still used by {File}", E.field);
			}
		}

	}

	#[test]
	fn the_sections_are_in_order_and_hold_what_the_page_promises() {

		let G = grouped(&entries());
		assert_eq!(G.iter().map(|(S, _)| *S).collect::<Vec<_>>(), Section::ALL.to_vec());
		let Fields = |Sec: Section| G.iter().find(|(S, _)| *S == Sec).map(|(_, V)| V.iter().map(|E| E.field).collect::<Vec<_>>()).unwrap();
		assert_eq!(Fields(Section::General), ["shell_desktop_cover", "desktop_show_icons", "desktop_corner_radius", "desktop_live_wallpaper", "desktop_hide_arrows", "desktop_copy_windows"]);
		assert_eq!(
			Fields(Section::Icons),
			["desktop_icon_this_pc", "desktop_icon_user_files", "desktop_icon_network", "desktop_icon_recycle_bin", "desktop_icon_control_panel"]
		);

	}

	#[test]
	fn each_system_icon_has_one_entry_and_its_control_writes_that_icons_field() {

		let mut Seen = Vec::new();
		for E in entries() {
			let Some(Kind) = E.kind else { continue };
			Seen.push(Kind);
			let Control::Choice(Get, Set) = E.control else { panic!("{}: a system icon has a three-state choice", E.field) };
			let mut S = Settings::default();
			assert_eq!(Get(&S), IconChoice::Follow, "{}: the default follows Windows", E.field);
			Set(&mut S, IconChoice::Show);
			let C = crate::shell::desktop::choices::from_settings(&S);
			for K in VirtualKind::ALL {
				assert_eq!(C.of(K), if K == Kind { IconChoice::Show } else { IconChoice::Follow }, "{} changed {K:?}", E.field);
			}
			assert_eq!(C.show_icons, IconChoice::Follow);
		}
		Seen.sort();
		assert_eq!(Seen, VirtualKind::ALL.to_vec(), "one entry for each of the five");

	}

	#[test]
	fn every_control_changes_its_own_field_and_no_other() {

		let Before = serde_json::to_value(Settings::default()).unwrap();
		let Before = Before.as_object().unwrap();
		for E in entries() {
			let mut S = Settings::default();
			match E.control {
				Control::Choice(_, Set) => Set(&mut S, IconChoice::Hide),
				Control::Radius(_, Set) => Set(&mut S, 12),
				Control::Switch(Get, Set) => {
					let Now = Get(&S);
					Set(&mut S, !Now)
				}
			}
			let After = serde_json::to_value(&S).unwrap();
			let After = After.as_object().unwrap();
			let All: HashSet<&String> = Before.keys().chain(After.keys()).collect();
			let Changed: Vec<&String> = All.into_iter().filter(|K| Before.get(*K) != After.get(*K)).collect();
			assert_eq!(Changed.len(), 1, "{} changed {Changed:?}", E.field);
			assert_eq!(Changed[0], E.field, "the control of {} changed {}", E.field, Changed[0]);
		}

	}

	#[test]
	fn the_defaults_leave_the_desktop_as_it_is() {

		let D = Settings::default();
		assert!(!parts::runs(&D, parts::Part::Desktop), "experimental: off with the dock, which is off until asked for");
		for E in entries() {
			match E.control {
				Control::Choice(Get, _) => assert_eq!(Get(&D), IconChoice::Follow, "{}", E.field),
				Control::Radius(Get, _) => assert_eq!(Get(&D), 0, "{}: square corners until asked", E.field),
				Control::Switch(Get, _) if E.field == "shell_desktop_cover" => assert!(Get(&D), "{}: our desktop comes with the dock until somebody says otherwise", E.field),
				Control::Switch(Get, _) => assert!(!Get(&D), "{}: off until asked for", E.field),
			}
		}
		assert!(crate::shell::desktop::choices::from_settings(&D).is_default());

	}

	#[test]
	fn the_choices_are_written_as_lowercase_words_and_survive_a_save_and_a_wrong_word_costs_only_that_setting() {

		let S = Settings { desktop_icon_this_pc: IconChoice::Show, desktop_icon_recycle_bin: IconChoice::Hide, show_hidden: true, ..Default::default() };
		let Text = toml::to_string_pretty(&S).unwrap();
		assert!(Text.contains("desktop_icon_this_pc = \"show\"") && Text.contains("desktop_icon_recycle_bin = \"hide\""), "{Text}");
		let Back = Settings::parse_lenient_pub(&Text).unwrap();
		assert_eq!((Back.desktop_icon_this_pc, Back.desktop_icon_recycle_bin, Back.desktop_icon_network), (IconChoice::Show, IconChoice::Hide, IconChoice::Follow));
		let Old = Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap();
		assert!(crate::shell::desktop::choices::from_settings(&Old).is_default());
		let Wrong = Settings::parse_lenient_pub("desktop_icon_network = \"maybe\"\nshow_hidden = true\n").unwrap();
		assert_eq!(Wrong.desktop_icon_network, IconChoice::Follow);
		assert!(Wrong.show_hidden, "the other settings are kept");

	}

	#[test]
	fn the_desktop_comes_with_the_dock_unless_windows_own_is_kept_and_every_other_choice_is_a_dropdown() {

		let Switches: Vec<Entry> = entries().into_iter().filter(|E| matches!(E.control, Control::Switch(..))).collect();
		assert_eq!(Switches.iter().map(|E| E.field).collect::<Vec<_>>(), ["shell_desktop_cover", "desktop_live_wallpaper", "desktop_hide_arrows", "desktop_copy_windows"]);
		assert_eq!(entries()[0].field, "shell_desktop_cover", "first on the page: it decides whether the rest does anything");
		let On = Settings { dock_enabled: true, ..Default::default() };
		assert!(parts::runs(&On, parts::Part::Desktop));
		assert!(!parts::runs(&Settings { dock_enabled: false, ..On.clone() }, parts::Part::Desktop));
		let Control::Switch(Get, Set) = Switches[0].control else { unreachable!() };
		assert!(Get(&On), "on with the Dock by default");
		let mut Kept = On.clone();
		Set(&mut Kept, false);
		assert!(!Get(&Kept) && !Kept.shell_desktop_cover);
		assert!(!parts::runs(&Kept, parts::Part::Desktop));
		for P in [parts::Part::Taskbar, parts::Part::WinKey, parts::Part::Switcher, parts::Part::TrayHost] {
			assert!(parts::runs(&Kept, P), "{P:?}");
		}
		Set(&mut Kept, true);
		assert!(parts::runs(&Kept, parts::Part::Desktop), "and on again brings our desktop back");

	}

	#[test]
	fn every_text_has_its_english_pair() {
		while_turkish(|| {
			let En: HashSet<&str> = crate::i18n_en::EN.iter().map(|(K, _)| *K).collect();
			let Has = |Text: &str| En.contains(Text);
			for E in entries() {
				assert!(Has(E.title), "no English for the title of {}", E.field);
				assert!(Has(E.desc), "no English for the description of {}", E.field);
			}
			for Sec in Section::ALL {
				assert!(Has(Sec.title()), "{Sec:?}");
			}
			for Text in [intro(), whose_line(), layout_line(), kept_line(), parts::desktop_comes_with_the_dock()] {
				assert!(Has(Text), "{Text}");
			}
			for (_, L) in choice_labels() {
				assert!(Has(&L), "{L}");
			}
		});
	}

	#[test]
	fn the_page_says_what_is_not_on_it_and_where_it_is() {
		while_turkish(|| {
			assert!(layout_line().contains("sağ tıklayınca"));
			for Word in ["Simge boyutu", "simge aralığı", "ızgaraya hizalama", "otomatik düzenleme", "sıralama"] {
				assert!(layout_line().contains(Word), "{Word}");
			}
			assert!(whose_line().contains("hiçbir zaman değiştirilmez"));
		});
	}

	#[test]
	fn the_page_says_the_desktop_comes_with_the_dock_and_where_its_switch_is() {
		while_turkish(|| {
			let Line = parts::desktop_comes_with_the_dock();
			assert!(Line.contains("Dock'la birlikte gelir") && Line.contains("Dock sayfasındaki Dock anahtarı"), "{Line}");
			assert!(!Line.contains("sayfanın başındaki"), "the Dock switch is not at the top of THIS page: {Line}");
		});
	}

	#[test]
	fn every_entry_has_texts() {
		while_turkish(|| {
			for E in entries() {
				let Entry { id: Id, title: Title, desc: Desc, .. } = E;
				assert!(!Id.is_empty() && !Title.is_empty() && !Desc.is_empty(), "{}", E.field);
			}
		});
	}
}
