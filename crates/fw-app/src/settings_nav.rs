use fw_ui::IconName as L;

use crate::settings_view::Page;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cat {
	Overview,
	Windows,
	Appearance,
	Tabs,
	Files,
	ContextMenu,
	Input,
	Search,
	Shell,
	Look,
	Addons,
	Advanced,
	About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sub {
	Overview,
	GeneralLanguage,
	GeneralStartup,
	GeneralBackup,
	GeneralSeasonal,
	AppearanceTheme,
	AppearanceGlass,
	AppearanceText,
	AppearanceWindow,
	AppearanceBars,
	AppearanceSidebar,
	AppearanceHome,
	TabsOpening,
	Tabs,
	TwinPane,
	FilesView,
	FilesLayout,
	FilesBehaviour,
	FilesDelete,
	FilesCopy,
	FilesArchives,
	FilesSizes,
	FilesPreview,
	Tags,
	Aliases,
	FileTypes,
	ContextMenu,
	Shortcuts,
	ShortcutsGlobal,
	Scrolling,
	HyperMouse,
	HyperSearch,
	FileSearch,
	DockGeneral,
	DockLook,
	DockLeft,
	DockMiddle,
	DockRight,
	DockAltTab,
	Desktop,
	WindowsExplorer,
	WindowsStartup,
	WindowsDialogs,
	LookWindow,
	LookContent,
	Addons,
	AddonHyperDownload,
	AddonHyperTask,
	AddonInalterm,
	AddonHypersnip,
	AddonHyperdrive,
	Ferry,
	Organizer,
	Performance,
	Admin,
	Developer,
	Diagnostics,
	Updates,
	Privacy,
	About,
}

pub const CATS: [(Cat, L, &str); 13] = [
	(Cat::Overview, L::Grid2x2, "Genel bakış"),
	(Cat::Windows, L::AppWindow, "foldwick ve Windows"),
	(Cat::Appearance, L::Palette, "Görünüm"),
	(Cat::Tabs, L::PanelTop, "Sekmeler ve pencereler"),
	(Cat::Files, L::Folder, "Dosyalar"),
	(Cat::ContextMenu, L::Menu, "Sağ tık menüsü"),
	(Cat::Input, L::Keyboard, "Klavye ve fare"),
	(Cat::Search, L::Search, "Arama"),
	(Cat::Shell, L::PanelBottom, "Dock ve masaüstü"),
	(Cat::Look, L::Eye, "Önizlemeler"),
	(Cat::Addons, L::Package, "Eklentiler"),
	(Cat::Advanced, L::Wrench, "Sistem"),
	(Cat::About, L::Info, "Hakkında ve yardım"),
];

#[derive(Debug)]
pub struct SubInfo {
	pub sub: Sub,
	pub cat: Cat,
	pub icon: L,
	pub name: &'static str,
	pub blurb: &'static str,
	pub ready: bool,
}

impl SubInfo {
	pub fn shown_name(&self) -> &'static str {
		self.name
	}
}

const fn s(Sub: Sub, Cat: Cat, Icon: L, Name: &'static str, Blurb: &'static str, Ready: bool) -> SubInfo {
	SubInfo { sub: Sub, cat: Cat, icon: Icon, name: Name, blurb: Blurb, ready: Ready }
}

pub static SUBS: [SubInfo; 60] = [
	s(Sub::Overview, Cat::Overview, L::Grid2x2, "Genel bakış", "En çok sorulan ayarlar, son değişiklikler ve özellikler", true),
	s(Sub::WindowsExplorer, Cat::Windows, L::FolderOpen, "Dosya Gezgini'nin yerine", "Klasörler, Win+E ve Dosya Gezgini foldwick'te açılsın ya da Explorer kalsın", true),
	s(Sub::WindowsStartup, Cat::Windows, L::Power, "Açılış ve arka plan", "Windows ile başlatma, pencere kapanınca arka planda çalışma", true),
	s(Sub::WindowsDialogs, Cat::Windows, L::AppWindow, "Aç ve Kaydet pencereleri", "Diğer programların Aç, Kaydet ve klasör seçme pencereleri", true),
	s(Sub::AppearanceTheme, Cat::Appearance, L::Palette, "Tema ve renkler", "Açık ve koyu tema, vurgu rengi, arka plan, simge teması", true),
	s(Sub::AppearanceGlass, Cat::Appearance, L::Sparkles, "Cam ve saydamlık", "HyperGlass, Mica ve düz arka planlar; ekran görüntülerinde ne görünür", true),
	s(Sub::AppearanceText, Cat::Appearance, L::Type, "Yazı ve sıklık", "Yazı tipi, yazı boyutu ve ne kadar sık", true),
	s(Sub::AppearanceWindow, Cat::Appearance, L::AppWindow, "Pencere", "Animasyonlar, menüler, Dosya Gezgini görünümü, durum çubuğu, Windows simgeleri", true),
	s(Sub::AppearanceBars, Cat::Appearance, L::PanelTop, "Araç ve adres çubuğu", "Araç çubuğunun düğmeleri ve sırası, adres çubuğu", true),
	s(Sub::AppearanceSidebar, Cat::Appearance, L::PanelLeft, "Kenar çubuğu", "Bölümler, sürücüler, klasör ağacı, satır yoğunluğu", true),
	s(Sub::AppearanceHome, Cat::Appearance, L::House, "Ana Sayfa", "Ana Sayfa'nın bölümleri", true),
	s(Sub::GeneralSeasonal, Cat::Appearance, L::Snowflake, "Süsler", "Yılbaşı için kar ve buz", true),
	s(Sub::TabsOpening, Cat::Tabs, L::AppWindow, "Klasör ve pencere açma", "Yeni sekme mi yeni pencere mi, açılışta ne açılır", true),
	s(Sub::Tabs, Cat::Tabs, L::PanelTop, "Sekmeler", "Yeni sekme, son sekme kapanınca, sekme görünümü", true),
	s(Sub::TwinPane, Cat::Tabs, L::Columns2, "Çift bölme", "İki bölme, yönü ve kapanınca ne olacağı", true),
	s(Sub::FilesView, Cat::Files, L::Folder, "Listede görünenler", "Gizli öğeler, uzantılar, küçük resimler", true),
	s(Sub::FilesLayout, Cat::Files, L::LayoutGrid, "Düzen ve sıralama", "Varsayılan düzen, sıralama, gruplama, sütunlar", true),
	s(Sub::FilesBehaviour, Cat::Files, L::MousePointerClick, "Tıklama ve seçme", "Tek tıklama, klasörde yazmak, seçim", true),
	s(Sub::FilesDelete, Cat::Files, L::Trash, "Silme ve adlandırma", "Silme onayı, Geri Dönüşüm Kutusu, yeniden adlandırma", true),
	s(Sub::FilesCopy, Cat::Files, L::Copy, "Kopyalama ve taşıma", "Sürükle-bırak, kopyalama motoru, ilerleme ve bildirimler", true),
	s(Sub::FilesArchives, Cat::Files, L::FileArchive, "Arşivler", "Arşivleri açma, sıkıştırma ve çıkarma", true),
	s(Sub::FilesSizes, Cat::Files, L::HardDrive, "Klasör boyutları", "Klasörlerin toplam boyutu, üzerine gelince, önizlemede, Everything", true),
	s(Sub::Tags, Cat::Files, L::Tag, "Etiketler", "Etiketlerin adları ve renkleri", true),
	s(Sub::Aliases, Cat::Files, L::Bookmark, "Takma adlar", "Klasörlere kısa adlar", true),
	s(Sub::FileTypes, Cat::Files, L::FileType, "Dosya türleri", "Hangi dosyanın hangi programla açılacağı", true),
	s(Sub::ContextMenu, Cat::ContextMenu, L::Menu, "Sağ tık menüsü", "Menüdeki komutlar ve menünün davranışı", true),
	s(Sub::Shortcuts, Cat::Input, L::Keyboard, "foldwick'teki kısayollar", "Klavye kısayolları, komut paleti, Total Commander tuşları", true),
	s(Sub::ShortcutsGlobal, Cat::Input, L::Globe, "Her yerdeki kısayollar", "Win+V, Win+., USB kısayolu, ekran alıntısı: foldwick'in dışında da çalışan tuşlar", true),
	s(Sub::Scrolling, Cat::Input, L::Mouse, "Fare ve dokunmatik yüzey", "Akıcı kaydırma, Ctrl+tekerlek, sıkıştırma", true),
	s(Sub::HyperMouse, Cat::Input, L::MousePointer, "HyperMouse", "İmleç hareket bulanıklığı, sallayınca büyüyen imleç", true),
	s(Sub::HyperSearch, Cat::Search, L::Search, "HyperSearch", "Her yerden arama: kısayolu, web araması, yer imleri", true),
	s(Sub::FileSearch, Cat::Search, L::FileSearch, "Klasörlerde arama", "Windows Arama dizini, foldwick'in ad dizini, dizine alınan diskler ve klasörler", true),
	s(Sub::DockGeneral, Cat::Shell, L::PanelBottom, "Dock", "Dock'u açma, neleri üstlendiği, boyutu, yeri, gizlenmesi", true),
	s(Sub::DockLook, Cat::Shell, L::Palette, "Dock'un görünüşü", "Dock tarzı, simgelerin boyutu ve büyümesi, köşeler, yazılar, hareket", true),
	s(Sub::DockLeft, Cat::Shell, L::PanelLeft, "Başlat ve arama", "Başlat menüsü, arama kutusu, Windows tuşu, hava durumu", true),
	s(Sub::DockMiddle, Cat::Shell, L::LayoutGrid, "Uygulamalar", "Çalışan ve sabitlenmiş uygulamalar, önizlemeler, HyperIsland", true),
	s(Sub::DockRight, Cat::Shell, L::PanelRight, "Tepsi, saat ve denetim merkezi", "Tepsi simgeleri, ağ ve ses simgeleri, saat, takvim, bildirimler", true),
	s(Sub::DockAltTab, Cat::Shell, L::AppWindow, "Alt+Tab", "foldwick'in pencere değiştiricisi ya da Windows'unki", true),
	s(Sub::Desktop, Cat::Shell, L::Monitor, "Masaüstü", "foldwick masaüstü ve simgeleri", true),
	s(Sub::FilesPreview, Cat::Look, L::PanelRight, "Önizleme paneli", "Yeri ve gösterdiği bilgiler", true),
	s(Sub::LookWindow, Cat::Look, L::Eye, "Boşlukla önizleme (DirectLook)", "DirectLook'u açma, penceresi ve davranışı", true),
	s(Sub::LookContent, Cat::Look, L::FileText, "DirectLook'un gösterdikleri", "Resim zemini, videolar, metin, önizlenecek dosyalar", true),
	s(Sub::Addons, Cat::Addons, L::Package, "Eklenti mağazası", "Eklentileri ve temaları kurma, kaldırma", true),
	s(Sub::AddonHyperDownload, Cat::Addons, L::CloudDownload, "hyperdownload", "İndirme klasörü, kendi penceresi, tarayıcı eklentisi", true),
	s(Sub::AddonHyperTask, Cat::Addons, L::Activity, "HyperTask", "Görev Yöneticisi yerine HyperTask, Ctrl+Shift+Esc", true),
	s(Sub::AddonInalterm, Cat::Addons, L::SquareTerminal, "inalterm", "foldwick'in terminali olarak inalterm", true),
	s(Sub::AddonHypersnip, Cat::Addons, L::Scissors, "hypersnip", "Ekran alıntıları, çizim araçları, kendi ayarları", true),
	s(Sub::AddonHyperdrive, Cat::Addons, L::Cloud, "hyperdrive", "Bulut hesapları sürücü olarak", true),
	s(Sub::Ferry, Cat::Addons, L::Send, "Ferry", "Yakındaki cihazlara dosya gönderme", true),
	s(Sub::Organizer, Cat::Addons, L::WandSparkles, "Dosya düzenleyici", "Klasörleri kurallarla düzenleme", true),
	s(Sub::GeneralLanguage, Cat::Advanced, L::Languages, "Dil ve bölge", "Arayüzün dili, tarih ve boyut biçimi", true),
	s(Sub::Updates, Cat::Advanced, L::Download, "Güncellemeler", "Güncelleme denetimi, güncelleme kanalı, yenilikler", true),
	s(Sub::GeneralBackup, Cat::Advanced, L::Archive, "Yedekleme ve sıfırlama", "Ayarları dışa ve içe aktarma, ayar dosyası, tümünü sıfırlama", true),
	s(Sub::Performance, Cat::Advanced, L::Gauge, "Performans", "Çizim yöntemi, küçük resim önbelleği", true),
	s(Sub::Admin, Cat::Advanced, L::ShieldCheck, "İzinler", "Yönetici izni gereken özellikler", true),
	s(Sub::Developer, Cat::Advanced, L::Code, "Araçlar", "Terminal, metin düzenleyici, kod düzenleyici, Git", true),
	s(Sub::Diagnostics, Cat::Advanced, L::FileText, "Tanılama", "Günlük dosyası, bu bilgisayarda hız testi", true),
	s(Sub::Privacy, Cat::Advanced, L::Lock, "Gizlilik özeti", "Veri okuyan ya da gönderen her şey, bir bakışta", true),
	s(Sub::About, Cat::About, L::Info, "Hakkında", "Sürüm, bağlantılar, lisanslar", true),
	s(Sub::GeneralStartup, Cat::About, L::Lightbulb, "Yardım ve ipuçları", "Hızlı kurulum, öneriler, yenilikler, kayıt klasörü", true),
];

pub fn info(Sub: Sub) -> &'static SubInfo {
	SUBS.iter().find(|I| I.sub == Sub).expect("every Sub is in SUBS")
}

pub fn cat_of(Sub: Sub) -> Cat {
	info(Sub).cat
}

pub fn on_this_system(Sub: Sub) -> bool {

	if crate::addons_page::id_of_page(Sub).is_some() {
		return crate::addons_page::has_page(Sub);
	}
	!(cfg!(target_os = "linux") && matches!(Sub, Sub::DockGeneral | Sub::DockLook | Sub::DockLeft | Sub::DockMiddle | Sub::DockRight | Sub::DockAltTab | Sub::Desktop))

}

pub fn subs(Cat: Cat) -> Vec<&'static SubInfo> {
	SUBS.iter().filter(|I| I.cat == Cat && I.ready && on_this_system(I.sub)).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
	pub cat: Cat,
	pub sub: Option<Sub>,
}

impl Place {
	pub fn sub(Sub: Sub) -> Place {
		Place { cat: cat_of(Sub), sub: Some(Sub) }
	}
	pub fn cat(Cat: Cat) -> Place {
		Place { cat: Cat, sub: subs(Cat).first().map(|I| I.sub) }
	}
}

pub fn from_old(page: Page) -> Place {
	Place::sub(match page {
		Page::General => Sub::GeneralLanguage,
		Page::Appearance => Sub::AppearanceTheme,
		Page::Dock => Sub::DockGeneral,
		Page::Desktop => Sub::Desktop,
		Page::Layout => Sub::FilesLayout,
		Page::Files => Sub::FilesView,
		Page::FileTypes => Sub::FileTypes,
		Page::Actions => Sub::Shortcuts,
		Page::Tags => Sub::Tags,
		Page::Look => Sub::LookWindow,
		Page::Ferry => Sub::Ferry,
		Page::Search => Sub::HyperSearch,
		Page::Addons => Sub::Addons,
		Page::Advanced => Sub::Performance,
		Page::Speed => Sub::Diagnostics,
		Page::Organizer => Sub::Organizer,
		Page::About => Sub::About,
	})
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
	pub place: Option<Place>,
	pub id: Option<String>,
}

pub fn place_from_arg(Arg: &str) -> Target {

	let (Name, Id) = match Arg.split_once('#') {
		Some((Name, Id)) => (Name, Some(Id.trim()).filter(|Id| !Id.is_empty()).map(str::to_string)),
		None => (Arg, None),
	};
	let Name = Name.trim().to_ascii_lowercase();
	let Place = (!Name.is_empty()).then(|| place_of_name(&Name));
	Target { place: Place, id: Id }

}

fn place_of_name(Name: &str) -> Place {

	use crate::settings_spec::Page as New;
	if let Some(page) = New::ALL.iter().find(|p| p.address() == Name) {
		return Place::sub(drawn_on(*page));
	}
	if let Some(&(_, Sub)) = MOVED.iter().find(|M| M.0 == Name) {
		return Place::sub(Sub);
	}
	if let Some((Cat, Sub)) = Name.split_once('/') {
		if let Some(I) = SUBS.iter().find(|I| arg_of(I.sub) == Sub && arg_of_cat(I.cat) == Cat) {
			return Place::sub(I.sub);
		}
	}
	match Name {
		"speed" => Place::sub(Sub::Diagnostics),
		"general" => Place::sub(drawn_on(New::Overview)),
		"appearance" => Place::cat(Cat::Appearance),
		"dock" => Place::sub(Sub::DockGeneral),
		"filetypes" => Place::sub(Sub::FileTypes),
		"hypersearch" => Place::sub(Sub::HyperSearch),
		"advanced" => Place::cat(Cat::Advanced),
		"addons" => Place::sub(Sub::Addons),
		"about" => Place::sub(Sub::About),
		"directlook" => Place::sub(Sub::LookWindow),
		"home" => Place::sub(drawn_on(New::Overview)),
		Other => {
			if let Some(C) = CATS.iter().find(|C| arg_of_cat(C.0) == Other) {
				return Place::cat(C.0);
			}
			let Prefix = format!("{Other}/");
			New::ALL.iter().find(|p| p.address().starts_with(&Prefix)).map_or(Place::sub(Sub::LookWindow), |p| Place::sub(drawn_on(*p)))
		}
	}

}

pub(crate) const MOVED: &[(&str, Sub)] = &[
	("shell/integration", Sub::WindowsExplorer),
	("general/startup", Sub::WindowsStartup),
	("general/operations", Sub::FilesCopy),
	("files/preview", Sub::FilesPreview),
	("directlook/window", Sub::LookWindow),
	("directlook/content", Sub::LookContent),
	("directlook/files", Sub::LookContent),
	("general/language", Sub::GeneralLanguage),
	("general/backup", Sub::GeneralBackup),
	("general/seasonal", Sub::GeneralSeasonal),
	("advanced/performance", Sub::Performance),
	("advanced/admin", Sub::Admin),
	("advanced/developer", Sub::Developer),
	("advanced/diagnostics", Sub::Diagnostics),
	("advanced/speed", Sub::Diagnostics),
];

pub fn drawn_on(page: crate::settings_spec::Page) -> Sub {

	use crate::settings_spec::Page as P;
	match page {
		P::Overview => Sub::Overview,
		P::WindowsExplorer => Sub::WindowsExplorer,
		P::WindowsStartup => Sub::WindowsStartup,
		P::WindowsDialogs => Sub::WindowsDialogs,
		P::TabsOpening => Sub::TabsOpening,
		P::AppearanceTheme => Sub::AppearanceTheme,
		P::AppearanceText => Sub::AppearanceText,
		P::AppearanceGlass => Sub::AppearanceGlass,
		P::AppearanceWindow => Sub::AppearanceWindow,
		P::AppearanceBars => Sub::AppearanceBars,
		P::AppearanceSidebar => Sub::AppearanceSidebar,
		P::AppearanceHome => Sub::AppearanceHome,
		P::AppearanceDecorations => Sub::GeneralSeasonal,
		P::Dock => Sub::DockGeneral,
		P::DockLook => Sub::DockLook,
		P::DockAltTab => Sub::DockAltTab,
		P::DockStart => Sub::DockLeft,
		P::DockApps => Sub::DockMiddle,
		P::DockTray => Sub::DockRight,
		P::DockDesktop => Sub::Desktop,
		P::FilesView => Sub::FilesView,
		P::FilesLayout => Sub::FilesLayout,
		P::FilesBehaviour => Sub::FilesBehaviour,
		P::FilesDelete => Sub::FilesDelete,
		P::FilesCopy => Sub::FilesCopy,
		P::FilesArchives => Sub::FilesArchives,
		P::FilesSizes => Sub::FilesSizes,
		P::FilesTags => Sub::Tags,
		P::FilesAliases => Sub::Aliases,
		P::FilesTypes => Sub::FileTypes,
		P::Tabs => Sub::Tabs,
		P::DualPane => Sub::TwinPane,
		P::ContextMenu => Sub::ContextMenu,
		P::PreviewPane => Sub::FilesPreview,
		P::DirectLook => Sub::LookWindow,
		P::DirectLookContent => Sub::LookContent,
		P::HyperSearch => Sub::HyperSearch,
		P::SearchFiles => Sub::FileSearch,
		P::Shortcuts => Sub::Shortcuts,
		P::ShortcutsGlobal => Sub::ShortcutsGlobal,
		P::Mouse => Sub::Scrolling,
		P::HyperMouse => Sub::HyperMouse,
		P::AddonStore => Sub::Addons,
		P::AddonHyperDownload => Sub::AddonHyperDownload,
		P::AddonHyperTask => Sub::AddonHyperTask,
		P::AddonInalterm => Sub::AddonInalterm,
		P::AddonHypersnip => Sub::AddonHypersnip,
		P::AddonHyperdrive => Sub::AddonHyperdrive,
		P::Ferry => Sub::Ferry,
		P::Organizer => Sub::Organizer,
		P::Language => Sub::GeneralLanguage,
		P::Privacy => Sub::Privacy,
		P::Help => Sub::GeneralStartup,
		P::Updates => Sub::Updates,
		P::About => Sub::About,
		P::Backup => Sub::GeneralBackup,
		P::Performance => Sub::Performance,
		P::Permissions => Sub::Admin,
		P::Tools => Sub::Developer,
		P::Diagnostics => Sub::Diagnostics,
	}

}

pub fn arg_of_cat(Cat: Cat) -> &'static str {
	match Cat {
		Cat::Overview => "overview",
		Cat::Windows => "windows",
		Cat::Appearance => "appearance",
		Cat::Tabs => "tabs",
		Cat::Files => "files",
		Cat::ContextMenu => "contextmenu",
		Cat::Input => "input",
		Cat::Search => "search",
		Cat::Shell => "shell",
		Cat::Look => "preview",
		Cat::Addons => "addons",
		Cat::Advanced => "system",
		Cat::About => "about",
	}
}

pub fn arg_of(Sub: Sub) -> &'static str {
	match Sub {
		Sub::Overview => "overview",
		Sub::GeneralLanguage => "language",
		Sub::GeneralStartup => "help",
		Sub::GeneralBackup => "backup",
		Sub::GeneralSeasonal => "decorations",
		Sub::AppearanceTheme => "theme",
		Sub::AppearanceGlass => "glass",
		Sub::AppearanceText => "text",
		Sub::AppearanceWindow => "window",
		Sub::AppearanceBars => "bars",
		Sub::AppearanceSidebar => "sidebar",
		Sub::AppearanceHome => "home",
		Sub::TabsOpening => "opening",
		Sub::Tabs => "tabs",
		Sub::TwinPane => "twinpane",
		Sub::FilesView => "view",
		Sub::FilesLayout => "layout",
		Sub::FilesBehaviour => "behaviour",
		Sub::FilesDelete => "delete",
		Sub::FilesCopy => "copy",
		Sub::FilesArchives => "archives",
		Sub::FilesSizes => "sizes",
		Sub::FilesPreview => "pane",
		Sub::Tags => "tags",
		Sub::Aliases => "aliases",
		Sub::FileTypes => "filetypes",
		Sub::ContextMenu => "contextmenu",
		Sub::Shortcuts => "shortcuts",
		Sub::ShortcutsGlobal => "global",
		Sub::Scrolling => "scrolling",
		Sub::HyperMouse => "hypermouse",
		Sub::HyperSearch => "hypersearch",
		Sub::FileSearch => "files",
		Sub::DockGeneral => "dock",
		Sub::DockLook => "look",
		Sub::DockAltTab => "alttab",
		Sub::DockLeft => "dockleft",
		Sub::DockMiddle => "dockmiddle",
		Sub::DockRight => "dockright",
		Sub::Desktop => "desktop",
		Sub::WindowsExplorer => "explorer",
		Sub::WindowsStartup => "startup",
		Sub::WindowsDialogs => "dialogs",
		Sub::LookWindow => "directlook",
		Sub::LookContent => "content",
		Sub::Addons => "addons",
		Sub::AddonHyperDownload => "hyperdownload",
		Sub::AddonHyperTask => "hypertask",
		Sub::AddonInalterm => "inalterm",
		Sub::AddonHypersnip => "hypersnip",
		Sub::AddonHyperdrive => "hyperdrive",
		Sub::Ferry => "ferry",
		Sub::Organizer => "organizer",
		Sub::Performance => "performance",
		Sub::Admin => "permissions",
		Sub::Developer => "tools",
		Sub::Diagnostics => "diagnostics",
		Sub::Updates => "updates",
		Sub::Privacy => "privacy",
		Sub::About => "about",
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_sub_page_is_in_exactly_one_category() {

		let mut Seen = std::collections::HashSet::new();
		for I in &SUBS {
			assert!(Seen.insert(I.sub), "{:?} is listed twice", I.sub);
			assert!(CATS.iter().any(|c| c.0 == I.cat), "{:?}'s category is not in the list", I.sub);
			assert_eq!(cat_of(I.sub), I.cat);
			let Pair = format!("{}/{}", arg_of_cat(I.cat), arg_of(I.sub));
			let Want = MOVED.iter().find(|M| M.0 == Pair).map_or(I.sub, |M| M.1);
			assert_eq!(place_from_arg(&Pair).place, Some(Place::sub(Want)), "{:?}", I.sub);
		}
		for (Cat, _, _) in CATS {
			assert!(!subs(Cat).is_empty() || matches!(Cat, Cat::Tabs | Cat::ContextMenu) || (cfg!(target_os = "linux") && Cat == Cat::Shell), "{Cat:?} has nothing ready");
		}

	}

	#[test]
	fn the_dock_and_desktop_pages_are_left_out_on_linux_only() {

		let Shell: Vec<Sub> = subs(Cat::Shell).iter().map(|I| I.sub).collect();
		for Sub in [Sub::DockGeneral, Sub::DockLook, Sub::DockLeft, Sub::DockMiddle, Sub::DockRight, Sub::DockAltTab, Sub::Desktop] {
			assert_eq!(Shell.contains(&Sub), !cfg!(target_os = "linux"), "{Sub:?}");
		}
		let Windows: Vec<Sub> = subs(Cat::Windows).iter().map(|I| I.sub).collect();
		assert_eq!(Windows, [Sub::WindowsExplorer, Sub::WindowsStartup, Sub::WindowsDialogs]);

	}

	#[test]
	fn previews_hold_the_pane_and_directlooks_pages() {

		let Previews: Vec<Sub> = subs(Cat::Look).iter().map(|I| I.sub).collect();
		assert_eq!(Previews, [Sub::FilesPreview, Sub::LookWindow, Sub::LookContent]);
		assert!(!subs(Cat::Files).iter().any(|I| I.sub == Sub::FilesPreview));
		for (Arg, Sub) in [("preview", Sub::FilesPreview), ("files/preview", Sub::FilesPreview), ("directlook", Sub::LookWindow), ("directlook/files", Sub::LookContent), ("preview/content", Sub::LookContent)] {
			assert_eq!(place_from_arg(Arg).place, Some(Place::sub(Sub)), "--settings={Arg}");
		}

	}

	#[test]
	fn a_category_is_its_first_page() {

		for (Cat, _, _) in CATS {
			assert_eq!(Place::cat(Cat).sub, subs(Cat).first().map(|i| i.sub), "{Cat:?}");
			assert_eq!(Place::cat(Cat).cat, Cat);
		}
		assert_eq!(Place::cat(Cat::Files), Place::sub(Sub::FilesView));

	}

	#[test]
	fn old_settings_arguments_still_open_the_same_place() {

		let Open = |Arg: &str| place_from_arg(Arg).place;
		for (Arg, page) in [
			("speed", Page::Speed),
			("dock", Page::Dock),
			("filetypes", Page::FileTypes),
			("hypersearch", Page::Search),
			("addons", Page::Addons),
			("about", Page::About),
			("look", Page::Look),
		] {
			assert_eq!(Open(Arg), Some(from_old(page)), "--settings={Arg}");
		}
		assert_eq!(Open("general"), Some(Place::sub(drawn_on(crate::settings_spec::Page::Overview))));
		assert_eq!(Open("appearance"), Some(Place::cat(Cat::Appearance)));
		assert_eq!(Open("advanced"), Some(Place::cat(Cat::Advanced)));
		assert_eq!(Open("files"), Some(Place::cat(Cat::Files)));
		assert_eq!(Open("shell"), Some(Place::cat(Cat::Shell)));
		assert_eq!(Open("directlook"), Some(Place::sub(Sub::LookWindow)));
		assert_eq!(Open("shell/dockright"), Some(Place::sub(Sub::DockRight)));
		for page in [Page::General, Page::Appearance, Page::Advanced] {
			let Old = from_old(page);
			assert!(subs(Old.cat).iter().any(|i| Some(i.sub) == Old.sub));
		}

	}

	const HOLD_NOTHING_YET: [crate::settings_spec::Page; 4] = {
		use crate::settings_spec::Page as P;
		[P::Overview, P::Privacy, P::About, P::AddonInalterm]
	};

	fn holds(Sub: Sub, page: crate::settings_spec::Page) -> bool {
		drawn_on(page) == Sub || HOLD_NOTHING_YET.contains(&page)
	}

	const NEW_SUBS: [Sub; 28] = [
		Sub::Overview,
		Sub::WindowsExplorer,
		Sub::WindowsStartup,
		Sub::WindowsDialogs,
		Sub::AppearanceGlass,
		Sub::DockLook,
		Sub::DockAltTab,
		Sub::TabsOpening,
		Sub::FilesPreview,
		Sub::LookWindow,
		Sub::LookContent,
		Sub::ShortcutsGlobal,
		Sub::GeneralLanguage,
		Sub::GeneralBackup,
		Sub::GeneralStartup,
		Sub::Updates,
		Sub::Performance,
		Sub::Admin,
		Sub::Developer,
		Sub::Diagnostics,
		Sub::Privacy,
		Sub::AppearanceText,
		Sub::GeneralSeasonal,
		Sub::AddonHyperDownload,
		Sub::AddonHyperTask,
		Sub::AddonInalterm,
		Sub::AddonHypersnip,
		Sub::AddonHyperdrive,
	];
	const NEW_CATS: [Cat; 4] = [Cat::Overview, Cat::Windows, Cat::Look, Cat::Advanced];

	const OLD_ARGS: &[(&str, &str, Sub, bool)] = &[
		("general", "overview", Sub::Overview, true),
		("general/language", "system/language", Sub::GeneralLanguage, false),
		("general/startup", "windows/startup", Sub::WindowsStartup, false),
		("general/operations", "files/copy", Sub::FilesCopy, false),
		("general/backup", "system/backup", Sub::GeneralBackup, false),
		("general/seasonal", "appearance/decorations", Sub::GeneralSeasonal, false),
		("appearance", "appearance/theme", Sub::AppearanceTheme, true),
		("appearance/theme", "appearance/theme", Sub::AppearanceTheme, false),
		("appearance/window", "appearance/window", Sub::AppearanceWindow, false),
		("appearance/bars", "appearance/bars", Sub::AppearanceBars, false),
		("appearance/sidebar", "appearance/sidebar", Sub::AppearanceSidebar, false),
		("appearance/home", "appearance/home", Sub::AppearanceHome, false),
		("tabs", "tabs/opening", Sub::TabsOpening, true),
		("tabs/tabs", "tabs/tabs", Sub::Tabs, false),
		("tabs/twinpane", "tabs/dualpane", Sub::TwinPane, false),
		("files", "files/view", Sub::FilesView, true),
		("files/view", "files/view", Sub::FilesView, false),
		("files/layout", "files/layout", Sub::FilesLayout, false),
		("files/behaviour", "files/behaviour", Sub::FilesBehaviour, false),
		("files/delete", "files/delete", Sub::FilesDelete, false),
		("files/copy", "files/copy", Sub::FilesCopy, false),
		("files/archives", "files/archives", Sub::FilesArchives, false),
		("files/sizes", "files/sizes", Sub::FilesSizes, false),
		("files/tags", "files/tags", Sub::Tags, false),
		("files/aliases", "files/aliases", Sub::Aliases, false),
		("files/filetypes", "files/filetypes", Sub::FileTypes, false),
		("files/preview", "preview/pane", Sub::FilesPreview, false),
		("filetypes", "files/filetypes", Sub::FileTypes, false),
		("contextmenu", "contextmenu", Sub::ContextMenu, true),
		("contextmenu/contextmenu", "contextmenu", Sub::ContextMenu, false),
		("input", "input/shortcuts", Sub::Shortcuts, true),
		("input/shortcuts", "input/shortcuts", Sub::Shortcuts, false),
		("input/scrolling", "input/mouse", Sub::Scrolling, false),
		("input/hypermouse", "input/hypermouse", Sub::HyperMouse, false),
		("search", "search/hypersearch", Sub::HyperSearch, true),
		("search/hypersearch", "search/hypersearch", Sub::HyperSearch, false),
		("search/files", "search/files", Sub::FileSearch, false),
		("hypersearch", "search/hypersearch", Sub::HyperSearch, false),
		("shell", "dock/dock", Sub::DockGeneral, true),
		("dock", "dock/dock", Sub::DockGeneral, false),
		("shell/dock", "dock/dock", Sub::DockGeneral, false),
		("shell/dockleft", "dock/start", Sub::DockLeft, false),
		("shell/dockmiddle", "dock/apps", Sub::DockMiddle, false),
		("shell/dockright", "dock/tray", Sub::DockRight, false),
		("shell/desktop", "dock/desktop", Sub::Desktop, false),
		("shell/integration", "windows/explorer", Sub::WindowsExplorer, false),
		("directlook", "preview/directlook", Sub::LookWindow, false),
		("directlook/window", "preview/directlook", Sub::LookWindow, false),
		("directlook/content", "preview/content", Sub::LookContent, false),
		("directlook/files", "preview/content", Sub::LookContent, false),
		("addons", "addons/store", Sub::Addons, true),
		("addons/addons", "addons/store", Sub::Addons, false),
		("addons/ferry", "addons/ferry", Sub::Ferry, false),
		("addons/organizer", "addons/organizer", Sub::Organizer, false),
		("advanced", "system/language", Sub::GeneralLanguage, true),
		("advanced/performance", "system/performance", Sub::Performance, false),
		("advanced/admin", "system/permissions", Sub::Admin, false),
		("advanced/developer", "system/tools", Sub::Developer, false),
		("advanced/diagnostics", "system/diagnostics", Sub::Diagnostics, false),
		("speed", "system/diagnostics#action:speed_test", Sub::Diagnostics, false),
		("advanced/speed", "system/diagnostics#action:speed_test", Sub::Diagnostics, false),
		("about", "about/about", Sub::About, true),
		("about/about", "about/about", Sub::About, false),
	];

	#[test]
	fn every_old_argument_opens_the_page_that_holds_what_it_held() {

		use crate::settings_spec::Page as New;
		for I in SUBS.iter().filter(|I| !NEW_SUBS.contains(&I.sub)) {
			let Pair = format!("{}/{}", arg_of_cat(I.cat), arg_of(I.sub));
			assert!(OLD_ARGS.iter().any(|l| l.0 == Pair), "{Pair} is not in the table");
		}
		for (Cat, _, _) in CATS.iter().filter(|C| !NEW_CATS.contains(&C.0)) {
			assert!(OLD_ARGS.iter().any(|l| l.0 == arg_of_cat(*Cat)), "{} is not in the table", arg_of_cat(*Cat));
		}
		for Sub in NEW_SUBS {
			let page = New::ALL.iter().copied().find(|p| drawn_on(*p) == Sub).unwrap_or_else(|| panic!("{Sub:?} draws no page"));
			assert_eq!(place_from_arg(page.address()).place, Some(Place::sub(Sub)), "{}", page.address());
		}
		for (Old, new, Now, Whole) in OLD_ARGS.iter().copied() {
			if on_this_system(Now) {
				assert_eq!(place_from_arg(Old), Target { place: Some(Place::sub(Now)), id: None }, "--settings={Old}");
			}
			assert_eq!(place_from_arg(&format!(" {} ", Old.to_uppercase())).place, place_from_arg(Old).place, "{Old} in capitals");
			let Addr = new.split('#').next().unwrap();
			let page = New::ALL.iter().copied().find(|p| p.address() == Addr).unwrap_or_else(|| panic!("{new} is no address"));
			if Whole {
				let Cat = Addr.split('/').next().unwrap();
				let First = New::ALL.iter().copied().find(|p| p.address() == Cat || p.address().starts_with(&format!("{Cat}/"))).unwrap();
				assert_eq!(page, First, "{Old} named a category: {new} is to be its successor's first page");
				assert_eq!(Place::sub(Now), Place::cat(cat_of(Now)), "{Old} named a category: it opens that category's first page");
			} else {
				assert!(holds(Now, page), "{Old}: what {Now:?} holds does not go to {new}");
			}
			let Opened = place_from_arg(new).place.and_then(|p| p.sub).unwrap();
			assert!(holds(Opened, page), "{new} opens {Opened:?}, whose rows do not go to that page");
		}

	}

	#[test]
	fn every_new_address_opens_the_sub_page_that_draws_it() {

		use crate::settings_spec::Page as New;
		for page in New::ALL {
			let Sub = drawn_on(page);
			assert!(holds(Sub, page), "{page:?} is drawn on {Sub:?}, whose rows do not go to it");
			assert_eq!(place_from_arg(page.address()).place, Some(Place::sub(Sub)), "{}", page.address());
			let Caps = page.address().to_uppercase();
			assert_eq!(place_from_arg(&Caps).place, Some(Place::sub(Sub)), "{Caps}");
		}
		for (Name, First) in [("overview", New::Overview), ("home", New::Overview), ("windows", New::WindowsExplorer), ("preview", New::PreviewPane), ("system", New::Language)] {
			assert_eq!(place_from_arg(Name).place, Some(Place::sub(drawn_on(First))), "--settings={Name}");
		}
		assert_eq!(place_from_arg("search/files").place, Some(Place::sub(Sub::FileSearch)));
		assert_eq!(place_from_arg("directlook/files").place, Some(Place::sub(Sub::LookContent)));
		assert_eq!(place_from_arg("appearance/window").place, Some(Place::sub(Sub::AppearanceWindow)));
		assert_eq!(place_from_arg("directlook/window").place, Some(Place::sub(Sub::LookWindow)));
		for Name in ["window", "xyz", "addons/xyz", "files/xyz"] {
			assert_eq!(place_from_arg(Name).place, Some(Place::sub(Sub::LookWindow)), "--settings={Name}");
		}

	}

	#[test]
	fn the_id_is_split_off_first_and_kept_as_typed() {

		let T = place_from_arg("Dock/Dock#dock_autohide");
		assert_eq!(T, Target { place: Some(Place::sub(Sub::DockGeneral)), id: Some("dock_autohide".into()) });
		assert_eq!(place_from_arg(" files/view # show_hidden ").id.as_deref(), Some("show_hidden"));
		assert_eq!(place_from_arg("files/view#Show_Hidden").id.as_deref(), Some("Show_Hidden"), "the id is not lowercased");
		assert_eq!(place_from_arg("files/view#").id, None);
		assert_eq!(place_from_arg("#dock_autohide"), Target { place: None, id: Some("dock_autohide".into()) });
		assert_eq!(place_from_arg(""), Target { place: None, id: None });
		assert_eq!(place_from_arg("  "), Target { place: None, id: None });

	}
}
