use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::dock::{parts, parts_status};
use crate::dock::size_pref::DockSizePref;
use crate::settings::{self, DockAppsWhere, DockMagnify, DockMaximizedBackdrop, Settings};
use crate::settings_spec::{Changes, Needs, RowMenu, RowState, card_for, dimmed, inert_switch, inert_value, note_line, reason_line};
use crate::settings_view::{SliderSpec, button, card_body, dropdown, dropdown_with_disabled, hg_focus, section, shell, slider_dragged, slider_for, sw};
use crate::t;
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
	Dock,
	Look,
	Glass,
	Start,
	Apps,
	AltTab,
	HyperTask,
	Keys,
	Tray,
}

impl Section {
	pub(crate) fn sub(self) -> crate::settings_nav::Sub {

		use crate::settings_nav::Sub;
		match self {
			Section::Dock => Sub::DockGeneral,
			Section::Look => Sub::DockLook,
			Section::Glass => Sub::AppearanceGlass,
			Section::Start => Sub::DockLeft,
			Section::Apps => Sub::DockMiddle,
			Section::AltTab => Sub::DockAltTab,
			Section::HyperTask => Sub::AddonHyperTask,
			Section::Keys => Sub::ShortcutsGlobal,
			Section::Tray => Sub::DockRight,
		}

	}

	pub(crate) const ALL: [Section; 9] = [Section::Dock, Section::Look, Section::Glass, Section::Start, Section::Apps, Section::AltTab, Section::HyperTask, Section::Keys, Section::Tray];

	pub(crate) fn title(self) -> &'static str {
		match self {
			Section::Dock | Section::Glass => t!("Dock"),
			Section::Look => t!("Dock'un görünüşü"),
			Section::Start => t!("Başlat ve arama"),
			Section::Apps => t!("Uygulamalar"),
			Section::AltTab => t!("Alt+Tab"),
			Section::HyperTask => t!("HyperTask"),
			Section::Keys => t!("Windows kabuğuyken"),
			Section::Tray => t!("Tepsi, saat ve denetim merkezi"),
		}
	}
}

pub fn switch_on_for_shell(Cx: &mut App) {
	crate::settings::update(Cx, |s| s.dock_enabled = true);
}

#[derive(Clone, Copy)]
pub(crate) enum Control {
	Switch(fn(&Settings) -> bool, fn(&mut Settings, bool)),
	Size(fn(&Settings) -> DockSizePref, #[cfg_attr(not(test), allow(dead_code))] fn(&mut Settings, DockSizePref)),
	Opacity(fn(&Settings) -> Option<u8>, #[cfg_attr(not(test), allow(dead_code))] fn(&mut Settings, Option<u8>)),
	Magnify(fn(&Settings) -> DockMagnify, fn(&mut Settings, DockMagnify)),
	MaximizedBackdrop(fn(&Settings) -> DockMaximizedBackdrop, #[cfg_attr(not(test), allow(dead_code))] fn(&mut Settings, DockMaximizedBackdrop)),
	AppsWhere(fn(&Settings) -> DockAppsWhere, fn(&mut Settings, DockAppsWhere)),
	Search(fn(&Settings) -> crate::settings::DockSearch, fn(&mut Settings, crate::settings::DockSearch)),
	City(fn(&Settings) -> &str, fn(&mut Settings, String)),
	Apps(fn(&Settings) -> &str, fn(&mut Settings, String)),
	Calendar(fn(&Settings) -> &str, fn(&mut Settings, String)),
	Pick(fn(&Settings) -> u8, fn(&mut Settings, u8), fn() -> Vec<(u8, String)>),
	Color(fn(&Settings) -> &str, fn(&mut Settings, String)),
	StartIcon(fn(&Settings) -> &str, fn(&mut Settings, String)),
	Program(fn(&Settings) -> &str, fn(&mut Settings, String)),
}

#[derive(Clone, Copy)]
pub(crate) struct Entry {
	pub id: &'static str,
	#[cfg_attr(not(test), allow(dead_code))]
	pub field: &'static str,
	pub section: Section,
	pub needs: Needs,
	pub icon: L,
	pub title: &'static str,
	pub desc: Option<&'static str>,
	pub control: Control,
}

impl Entry {
	pub(crate) fn state(&self, s: &Settings) -> RowState {
		if self.needs.met(s) { RowState::Live } else { RowState::Inert }
	}
}

pub(crate) fn size_desc() -> &'static str {
	t!("Dock'un tamamı kaydırıcıyla seçtiğiniz oranda büyür ya da küçülür: adalar, simgeler, arama alanı, saat, tepsi simgeleri ve aralıklar. %100, Dock'un her zamanki boyutudur. Kaydırırken çalışan Dock sizinle birlikte değişir; ekranda ayrılan şerit ve simgelerin keskinliği bıraktığınızda güncellenir.")
}

pub(crate) fn intro() -> &'static str {
	t!("Dock, ekranın altındaki üç yüzen adadır: Başlat ve arama, uygulamalar, sistem simgeleri ve saat. Tek anahtarla açılır ve gereken her şeyi birlikte getirir. Varsayılan olarak kapalıdır.")
}

pub(crate) fn entries() -> Vec<Entry> {

	let mut All = dock_rows();
	All.extend(look_rows());
	All.extend(start_rows());
	All.extend(apps_rows());
	All.extend(tray_rows());
	All.extend(alt_tab_rows());
	All.extend(glass_rows());
	All.extend(hypertask_rows());
	All.extend(keys_rows());
	All

}

#[allow(clippy::too_many_arguments)]
fn e(
	Id: &'static str,
	Field: &'static str,
	Section: Section,
	Needs: Needs,
	icon: L,
	Title: &'static str,
	Desc: Option<&'static str>,
	control: Control,
) -> Entry {
	Entry { id: Id, field: Field, section: Section, needs: Needs, icon, title: Title, desc: Desc, control }
}

fn dock_rows() -> Vec<Entry> {

	use Section::*;
	let dock = Needs::DockOn;
	vec![
		e(
			"dock-show",
			"dock_enabled",
			Dock,
			Needs::Nothing,
			L::PanelBottom,
			parts::switch_title(),
			Some(parts::switch_description()),
			Control::Switch(|s| s.dock_enabled, |s, v| s.dock_enabled = v),
		),
		e(
			"dock-size",
			"dock_size",
			Dock,
			dock,
			L::Maximize2,
			t!("Dock boyutu"),
			Some(size_desc()),
			Control::Size(|s| s.dock_size, |s, v| s.dock_size = v),
		),
		e(
			"dock-merge-left",
			"dock_merge_left",
			Dock,
			Needs::SeparateIslands,
			L::Layers,
			t!("Sol adayı orta adayla birleştir"),
			Some(t!("Başlat, arama ve diğer sol ada öğelerini uygulamaların önüne taşır. Sağ ada ayrı kalır. Başlat menüsü bu görünümde adadan büyümeden açılır. Tek çubuk tarzında etkisi yoktur.")),
			Control::Switch(|s| s.dock_merge_left, |s, v| s.dock_merge_left = v),
		),
		e(
			"dock-side-tall",
			"dock_side_tall",
			Dock,
			dock,
			L::ChevronsUpDown,
			t!("Yan adalar Dock kadar yüksek olsun"),
			Some(t!("Sol ve sağ ada orta adayla aynı yükseklikte çizilir. Kapalıyken daha alçaktırlar. Dock bir pencere büyütüldüğü için inceldiğinde üçü de ince olur.")),
			Control::Switch(|s| s.dock_side_tall, |s, v| s.dock_side_tall = v),
		),
		e(
			"dock-position",
			"dock_position",
			Dock,
			dock,
			L::PanelRight,
			t!("Dock'un yeri"),
			Some(t!("Sağda Dock ekranın sağ kenarı boyunca dik durur.")),
			Control::Pick(|s| (s.dock_position == crate::settings::DockPosition::Right) as u8, |s, v| s.dock_position = if v == 1 { crate::settings::DockPosition::Right } else { crate::settings::DockPosition::Bottom }, position_choices),
		),
		e(
			"dock-edge-gap",
			"dock_edge_gap",
			Dock,
			dock,
			L::MoveVertical,
			t!("Ekran kenarına uzaklık"),
			Some(t!("Dock'un durduğu kenardan ne kadar açıkta durduğu. 0'da kenara bitişiktir; böylece kenara dek savrulan işaretçi Dock'un üstüne düşer. Büyütülmüş pencereler için ayrılan yer de buna uyar.")),
			Control::Pick(|s| s.dock_edge_gap, |s, v| s.dock_edge_gap = v, edge_gap_choices),
		),
		e(
			"dock-all-monitors",
			"dock_all_monitors",
			Dock,
			dock,
			L::Monitor,
			t!("Dock'u her ekranda göster"),
			Some(t!("Birden çok ekranınız varsa her ekranın altında bir dock bulunur: Başlat logosu ve arama, uygulamalar, saat ve zil. Hava durumu, tepsi simgeleri, ağ ve ses düğmeleri yalnızca ana ekrandaki dock'ta kalır. Ekran dar kalırsa önce arama alanı düğmeye dönüşür, sonra zil gider. Kapalıyken ya da tek ekranda dock yalnızca ana ekrandadır.")),
			Control::Switch(|s| s.dock_all_monitors, |s, v| s.dock_all_monitors = v),
		),
		e(
			"dock-apps-where",
			"dock_apps_where",
			Dock,
			dock,
			L::AppWindow,
			t!("Uygulamalar hangi ekranda görünsün"),
			Some(t!("Her ekranda hepsi: her dock sabitlenmiş uygulamaları ve çalışan tüm uygulamaları gösterir. Pencerenin olduğu ekranda: sabitlenmiş uygulamalar her dock'ta durur; sabitlenmemiş çalışan bir uygulama yalnızca penceresinin olduğu ekranın dock'unda görünür, sabitlenmiş bir uygulamanın çalışıyor işareti de yalnızca orada olur. Bir pencere başka ekrana taşınınca uygulaması, görev listesinin bir sonraki değişiminde onunla gider. Yalnızca birden çok ekranda ve \"Dock'u her ekranda göster\" açıkken bir şey değiştirir.")),
			Control::AppsWhere(|s| s.dock_apps_where, |s, v| s.dock_apps_where = v),
		),
		e(
			"dock-pins-main-only",
			"dock_pins_main_only",
			Dock,
			dock,
			L::Pin,
			t!("Sabit uygulamalar yalnızca ana ekranda"),
			Some(t!("Her ekranda bir Dock varken sabitlenmiş ama o ekranda çalışmayan uygulamalar yalnızca ana ekranın Dock'unda durur; diğer ekranlardaki Dock'lar yalnızca çalışan uygulamaları gösterir.")),
			Control::Switch(|s| s.dock_pins_main_only, |s, v| s.dock_pins_main_only = v),
		),
		e(
			"dock-places-main-only",
			"dock_places_main_only",
			Dock,
			dock,
			L::Trash,
			t!("Geri Dönüşüm Kutusu ve İndirilenler yalnızca ana ekranda"),
			Some(t!("Her ekranda bir Dock varken Geri Dönüşüm Kutusu ve İndirilenler yalnızca ana ekranın Dock'unda gösterilir.")),
			Control::Switch(|s| s.dock_places_main_only, |s, v| s.dock_places_main_only = v),
		),
		e(
			"dock-open-on-clicked-monitor",
			"dock_open_on_clicked_monitor",
			Dock,
			dock,
			L::Monitor,
			t!("Sabit uygulamaları Dock'larının ekranında aç"),
			Some(t!("Her ekranda bir Dock varken bir uygulama, başlatıldığı Dock'un ekranında açılır; başka bir yeri hatırlasa bile.")),
			Control::Switch(|s| s.dock_open_on_clicked_monitor, |s, v| s.dock_open_on_clicked_monitor = v),
		),
		e(
			"dock-start-main-only",
			"dock_start_main_only",
			Dock,
			dock,
			L::Monitor,
			t!("Başlat yalnızca ana ekranda"),
			Some(t!("Her ekranda bir Dock varken Başlat düğmesi yalnızca ana ekranın Dock'unda durur ve Başlat her zaman orada açılır.")),
			Control::Switch(|s| s.dock_start_main_only, |s, v| s.dock_start_main_only = v),
		),
		e(
			"dock-autohide",
			"dock_autohide",
			Dock,
			dock,
			L::ArrowDownToLine,
			t!("Dock'u otomatik gizle"),
			Some(t!("Dock ekranın altında saklanır, imleç alt kenara gelince çıkar ve imleç ayrılınca yeniden saklanır. Açıkken pencereler için yer ayırmaz.")),
			Control::Switch(|s| s.dock_autohide, |s, v| s.dock_autohide = v),
		),
		e(
			"dock-autohide-windows",
			"dock_autohide_windows",
			Dock,
			Needs::AutoHide,
			L::AppWindow,
			t!("Yalnızca bir pencere Dock'un üstüne gelince gizle"),
			Some(t!("Otomatik gizleme açıkken Dock yalnızca bir pencere onun durduğu yere uzanınca saklanır; pencere küçültülünce, kapanınca ya da çekilince kendiliğinden geri gelir.")),
			Control::Switch(|s| s.dock_autohide_windows, |s, v| s.dock_autohide_windows = v),
		),
		e(
			"dock-autohide-delay",
			"dock_autohide_delay",
			Dock,
			Needs::AutoHide,
			L::Timer,
			t!("Gizlenmeden önce bekleme"),
			Some(t!("Otomatik gizleme açıkken imleç Dock'tan ayrıldıktan sonra ne kadar beklenip saklanacağı.")),
			Control::Pick(|s| s.dock_autohide_delay, |s, v| s.dock_autohide_delay = v, autohide_delay_choices),
		),
		e(
			"dock-autohide-slide",
			"dock_autohide_slide",
			Dock,
			Needs::AutoHide,
			L::MoveVertical,
			t!("Kayarak gizlen"),
			Some(t!("Otomatik gizleme açıkken Dock bir anda kaybolmak yerine ekranın kenarından aşağı kayar ve yukarı kayarak geri gelir.")),
			Control::Switch(|s| s.dock_autohide_slide, |s, v| s.dock_autohide_slide = v),
		),
		e(
			"dock-reveal-delay",
			"dock_reveal_delay",
			Dock,
			Needs::AutoHide,
			L::Clock,
			t!("Dock çıkmadan önce kenarda bekle"),
			Some(t!("Otomatik gizleme açıkken Dock, imleç ekranın kenarında bu kadar kalınca çıkar. Böylece penceresinin alt kenarında düğmeleri olan uygulamalar, imleç oradan her geçtiğinde Dock açılmadan kullanılabilir.")),
			Control::Pick(|s| s.dock_reveal_delay, |s, v| s.dock_reveal_delay = v, reveal_delay_choices),
		),
		e(
			"dock-autohide-search",
			"dock_autohide_search",
			Dock,
			Needs::AutoHide,
			L::Search,
			t!("HyperSearch açıkken Dock'u göster"),
			Some(t!("Otomatik gizleme açıkken HyperSearch açılınca Dock da aynı ekranda çıkar, arama kapanınca yeniden saklanır.")),
			Control::Switch(|s| s.dock_autohide_search, |s, v| s.dock_autohide_search = v),
		),
		e(
			"dock-reserve",
			"dock_reserve",
			Dock,
			dock,
			L::AppWindow,
			t!("Dock için ekranda yer ayır"),
			Some(t!("Büyütülmüş pencereler Dock'un üstünde durur. Tek çubuk tarzları için gerekir, otomatik gizleme açıkken de.")),
			Control::Switch(|s| s.dock_reserve, |s, v| s.dock_reserve = v),
		),
		e(
			"dock-fullscreen-ignored-apps",
			"dock_fullscreen_ignored_apps",
			Dock,
			dock,
			L::Maximize,
			t!("Dock'u tam ekran bir oyundaki gibi hiç gizletmeyen uygulamalar (örneğin FL64.exe, Lightshot.exe)"),
			None,
			Control::Apps(|s| s.dock_fullscreen_ignored_apps.as_str(), |s, v| s.dock_fullscreen_ignored_apps = v),
		),
		e(
			"dock-hide-taskbar",
			"shell_hide_taskbar",
			Dock,
			dock,
			L::PanelBottom,
			t!("Dock çalışırken Windows görev çubuğunu gizle"),
			Some(t!("Windows'un görev çubuğu Dock çalışırken gizlenir ve Dock durunca geri gelir. Kapalıyken iki çubuk birden görünür.")),
			Control::Switch(|s| s.shell_hide_taskbar, |s, v| s.shell_hide_taskbar = v),
		),
		e(
			"dock-taskbar-fully-hidden",
			"shell_taskbar_fully_hidden",
			Dock,
			Needs::Taskbar,
			L::PanelBottom,
			t!("Windows görev çubuğu hiç kayarak çıkmasın"),
			Some(t!("Windows'un otomatik gizlenen görev çubuğu yolda durmaz, ekranın alt kenarında Dock'un üstüne kayarak çıkmaz.")),
			Control::Switch(|s| s.shell_taskbar_fully_hidden, |s, v| s.shell_taskbar_fully_hidden = v),
		),
		e(
			"dock-minimize-flight",
			"dock_minimize_flight",
			Dock,
			Needs::Taskbar,
			L::Minimize2,
			t!("Küçültülen pencereler Dock'a doğru uçsun"),
			Some(t!("Açıkken Windows küçültme ve geri getirme hareketini yine yapar: pencere, gizli görev çubuğundaki düğmesinin yerine doğru uçar. Kapalıyken bu hareket yapılmaz, çünkü varacağı yer ekranda görünmez.")),
			Control::Switch(|s| s.dock_minimize_flight, |s, v| s.dock_minimize_flight = v),
		),
		e(
			"dock-gap-menu",
			"dock_gap_menu",
			Dock,
			dock,
			L::MousePointer,
			t!("Adalar arasındaki boşlukta Dock menüsü"),
			Some(t!("Dock'un adaları arasındaki boşluğa ya da Dock ile ekranın kenarı arasındaki ince şeride sağ tıklayınca masaüstünün menüsü yerine Dock'un kendi menüsü açılır. Açıkken buralardaki sol tık ve tekerlek arkadaki pencereye ya da masaüstüne ulaşmaz; sürüklenen dosyalar yine arkadakine bırakılır.")),
			Control::Switch(|s| s.dock_gap_menu, |s, v| s.dock_gap_menu = v),
		),
	]

}

fn look_rows() -> Vec<Entry> {

	use Section::*;
	let dock = Needs::DockOn;
	vec![
		e(
			"dock-backdrop-always",
			"dock_backdrop_always",
			Look,
			dock,
			L::PanelBottom,
			t!("Dock tarzı"),
			Some(t!("Üç ada ya da ekran boyunca tek bir çubuk; çubuğun görünüşü aşağıda seçilir. Tek çubuk tarzı “Dock için ekranda yer ayır”ı da açar; otomatik gizleme açık kalabilir.")),
			Control::Pick(style_of, set_style, style_choices),
		),
		e(
			"dock-maximized-backdrop",
			"dock_maximized_backdrop",
			Look,
			dock,
			L::Layers,
			t!("Tek çubuğun görünüşü"),
			Some(t!("Tek çubuk tarzlarında, bir pencere büyütülmüşken Dock'un adalarının arkasındaki tam genişlikte çubuğun görünüşü.")),
			Control::MaximizedBackdrop(|s| s.dock_maximized_backdrop, |s, v| s.dock_maximized_backdrop = v),
		),
		e(
			"dock-bar-app-theme",
			"dock_bar_app_theme",
			Look,
			dock,
			L::Palette,
			t!("Tek çubuk uygulamanın temasını izlesin"),
			Some(t!("Tek çubuk tarzında çubuk, adaları ve Dock'un panelleri foldwick'in temasının renklerini alır: Açık, Koyu, OLED siyah, tema klasörü, vurgu rengi ve malzeme.")),
			Control::Switch(|s| s.dock_bar_app_theme, |s, v| s.dock_bar_app_theme = v),
		),
		e(
			"dock-window-titles",
			"dock_window_titles",
			Look,
			dock,
			L::Type,
			t!("Tek çubukta pencere başlıklarını göster"),
			Some(t!("Tek çubuk tarzında, Dock alttayken çalışan her uygulama simgesiyle ve penceresinin başlığıyla bir düğme olur; çubuk ince kalır ve simgeler büyümez.")),
			Control::Switch(|s| s.dock_window_titles, |s, v| s.dock_window_titles = v),
		),
		e(
			"dock-window-title-size",
			"dock_window_title_size",
			Look,
			dock,
			L::CaseSensitive,
			t!("Pencere başlıklarının yazı boyutu"),
			Some(t!("Tek çubuktaki pencere başlıklarının yazı boyutu. Düğme aynı genişlikte kalır; büyük yazıda başlığın daha azı görünür.")),
			Control::Pick(|s| s.dock_window_title_size, |s, v| s.dock_window_title_size = v, window_title_size_choices),
		),
		e(
			"dock-backdrop-hide-maximized",
			"dock_backdrop_hide_maximized",
			Look,
			dock,
			L::Layers,
			t!("Pencere büyükken çubuk düz olsun"),
			Some(t!("Masaüstünde yalnızca adalar görünür (saydam); büyütülmüş bir pencere varken tam genişlikte çubuk ve adalar opak olur. Bir arka plan stili seçili ve \"Pencereler dock'un altına girmesin\" açık olmalı.")),
			Control::Switch(|s| s.dock_backdrop_hide_maximized, |s, v| s.dock_backdrop_hide_maximized = v),
		),
		e(
			"dock-corner-radius",
			"dock_corner_radius",
			Look,
			dock,
			L::Square,
			t!("Köşe yuvarlaklığı"),
			Some(t!("Dock'un adalarının köşeleri.")),
			Control::Pick(|s| s.dock_corner_radius, |s, v| s.dock_corner_radius = v, radius_choices),
		),
		e(
			"dock-icon-gap",
			"dock_icon_gap",
			Look,
			dock,
			L::MoveHorizontal,
			t!("Simgeler arasındaki boşluk"),
			Some(t!("Dock'un ortasındaki uygulama simgelerinin arasındaki boşluk. Dock'un boyutu simgeleri ve boşlukları birlikte büyütür.")),
			Control::Pick(|s| s.dock_icon_gap, |s, v| s.dock_icon_gap = v, icon_gap_choices),
		),
		e(
			"dock-labels",
			"dock_labels",
			Look,
			dock,
			L::CaseSensitive,
			t!("İkonların altında adlar"),
			Some(t!("Ortadaki adada her uygulamanın adı ikonunun altında yazar.")),
			Control::Switch(|s| s.dock_labels, |s, v| s.dock_labels = v),
		),
		e(
			"dock-text-color",
			"dock_text_color",
			Look,
			dock,
			L::Palette,
			t!("Yazı rengi"),
			Some(t!("Pencere başlıkları, saat ve adlar bu renkte, tam opak yazılır. Varsayılan: Dock'un kendi rengi.")),
			Control::Color(|s| s.dock_text_color.as_str(), |s, v| s.dock_text_color = v),
		),
		e(
			"dock-magnify",
			"dock_magnify",
			Look,
			dock,
			L::ZoomIn,
			t!("Simge büyütme"),
			Some(t!("Simgeler işaretçinin altında Mac'in Dock'undaki gibi büyür: Hafif 1,25 katına, Tam 1,55 katına kadar.")),
			Control::Magnify(|s| s.dock_magnify, |s, v| s.dock_magnify = v),
		),
		e(
			"dock-lively",
			"dock_lively",
			Look,
			dock,
			L::Sparkles,
			t!("Yaylı animasyonlar"),
			Some(t!("Simgeler büyürken ve sürüklenip bırakılınca yerine kayarken hedefini biraz geçip geri gelir, yay gibi.")),
			Control::Switch(|s| s.dock_lively, |s, v| s.dock_lively = v),
		),
		e(
			"dock-animation-speed",
			"dock_animation_speed",
			Look,
			dock,
			L::Gauge,
			t!("Animasyon hızı"),
			Some(t!("Dock'un hareketlerinin hızı: simgelerin büyümesi, yerine kayması, Dock'un incelip kalınlaşması ve gizlenirken kayması.")),
			Control::Pick(|s| s.dock_animation_speed, |s, v| s.dock_animation_speed = v, animation_speed_choices),
		),
		e(
			"dock-start-grow",
			"dock_start_grow",
			Look,
			dock,
			L::Sparkles,
			t!("Paneller adalardan büyüyerek açılsın"),
			Some(t!("Başlat, denetim merkezi, takvim, bildirimler ve gizli simgeler paneli açılırken ilgili cam ada yukarı büyüyüp panele dönüşür, kapanırken adaya geri küçülür. Sağ adanın simgeleri, saati ve zili panelin alt satırı olarak yerinde kalır ve çalışır: açık panelin düğmesine basmak onu kapatır, satırdaki başka bir düğmeye basmak o panele geçirir (önceki küçülür, yenisi büyür). Kapalıyken paneller eskisi gibi adaların üstünde ayrı pencereler olarak açılır. Animasyonlar kapalıysa tek karede açılır.")),
			Control::Switch(|s| s.dock_start_grow, |s, v| s.dock_start_grow = v),
		),
		e(
			"dock-lock-icons",
			"dock_lock_icons",
			Look,
			dock,
			L::Lock,
			t!("Simgeleri kilitle"),
			Some(t!("Dock'taki simgeler sürüklenince yer değiştirmez; yanlışlıkla bozulmaz.")),
			Control::Switch(|s| s.dock_lock_icons, |s, v| s.dock_lock_icons = v),
		),
		e(
			"dock-thin-maximized",
			"dock_thin_when_maximized",
			Look,
			dock,
			L::PanelBottom,
			t!("Pencere büyütülünce Dock küçülsün"),
			Some(t!("Simgeler işaretçinin altında yeniden tam boyuna büyür. Hep aynı boyda kalan bir Dock için bunu kapatın.")),
			Control::Switch(|s| s.dock_thin_when_maximized, |s, v| s.dock_thin_when_maximized = v),
		),
		e(
			"dock-keep-thin-hover",
			"dock_keep_thin_on_hover",
			Look,
			dock,
			L::PanelBottom,
			t!("İşaretçi üzerindeyken küçük kalsın"),
			Some(t!("Açıkken, büyütülmüş bir pencere varken fare orta adaya gelse bile dock tam yüksekliğe dönmez. Simge büyütme ayarı etkilenmez.")),
			Control::Switch(|s| s.dock_keep_thin_on_hover, |s, v| s.dock_keep_thin_on_hover = v),
		),
		e(
			"dock-thin-when-idle",
			"dock_thin_when_idle",
			Look,
			dock,
			L::PanelBottom,
			t!("Pencere yokken de ince kalsın"),
			Some(t!("Açıkken, ekranda hiç pencere açık değilken de orta ada ince kalır, büyütülmüş bir pencere varmış gibi. Fare yaklaşınca yine büyür.")),
			Control::Switch(|s| s.dock_thin_when_idle, |s, v| s.dock_thin_when_idle = v),
		),
		e(
			"dock-compact-when-thin",
			"dock_compact_when_thin",
			Look,
			dock,
			L::PanelBottom,
			t!("Daralsın da"),
			Some(t!("Dock inceleşirken simgeler arasındaki boşluğu koruyarak orta adayı yatay olarak daraltır.")),
			Control::Switch(|s| s.dock_compact_when_thin, |s, v| s.dock_compact_when_thin = v),
		),
		e(
			"dock-middle-low",
			"dock_middle_low",
			Look,
			dock,
			L::PanelBottom,
			t!("Orta ada yan adalar kadar alçak olsun"),
			Some(t!("Orta ada her zaman sol ve sağ ada kadar alçak çizilir ve fare üzerine gelince büyümez; Dock'un ayırdığı yer de incelir. Simge büyütme ayarı etkilenmez.")),
			Control::Switch(|s| s.dock_middle_low, |s, v| s.dock_middle_low = v),
		),
	]

}

fn start_rows() -> Vec<Entry> {

	use Section::*;
	let dock = Needs::DockOn;
	vec![
		e(
			"dock-apps-left",
			"dock_apps_left",
			Start,
			dock,
			L::PanelLeft,
			t!("Görev çubuğu düzeni"),
			Some(t!("Alttaki Dock'ta Başlat, arama ve uygulamaların yeri. Dock sağ kenardayken etkisi yoktur.")),
			Control::Pick(taskbar_layout_of, set_taskbar_layout, taskbar_layout_choices),
		),
		e(
			"dock-left-centre-space",
			"dock_left_centre_space",
			Start,
			Needs::StartBeside,
			L::MoveHorizontal,
			t!("Başlat ile uygulamalar arasındaki boşluk"),
			Some(t!("Başlat ve arama ile uygulamalar arasındaki boşluk; uygulamalar soldayken de, Başlat ve arama ortadayken de geçerlidir. Büyütme açıkken küçük bir boşluk, simgelerin üzerine gelince büyüyeceği yeri azaltır.")),
			Control::Pick(|s| s.dock_left_centre_space, |s, v| s.dock_left_centre_space = v, left_centre_space_choices),
		),
		e(
			"dock-own-start",
			"dock_own_start",
			Start,
			dock,
			L::Search,
			t!("foldwick Başlat menüsünü kullan"),
			Some(t!("Dock'taki logo ve arama alanı Windows'un Başlat menüsü yerine foldwick'in kendi panelini açar. Kapalıyken Windows'un Başlat menüsü ve hızlı arama açılır.")),
			Control::Switch(|s| s.dock_own_start, |s, v| s.dock_own_start = v),
		),
		e(
			"dock-start-icon",
			"dock_start_icon",
			Start,
			dock,
			L::Image,
			t!("Başlat düğmesi simgesi"),
			Some(t!("Dock'taki Başlat düğmesi için özel bir resim seçin (PNG, SVG, ICO, JPG, WebP). Varsayılan 4 kareli logoya dönmek için sıfırlayın.")),
			Control::StartIcon(|s| s.dock_start_icon.as_str(), |s, v| s.dock_start_icon = v),
		),
		e(
			"dock-start-logo-round",
			"dock_start_logo_round",
			Start,
			dock,
			L::LayoutGrid,
			t!("Daha yuvarlak Başlat logosu"),
			Some(t!("Başlat düğmesindeki logonun dış köşeleri belirgin biçimde yuvarlatılır.")),
			Control::Switch(|s| s.dock_start_logo_round, |s, v| s.dock_start_logo_round = v),
		),
		e(
			"dock-start-app-overview",
			"dock_start_app_overview",
			Start,
			dock,
			L::Search,
			t!("Başlat'ta sabitlenenleri ve tüm uygulamaları birlikte göster"),
			Some(t!("Tüm uygulamalar, önerilenler yerine sabitlenenlerin altında görünür.")),
			Control::Switch(|s| s.dock_start_app_overview, |s, v| s.dock_start_app_overview = v),
		),
		e(
			"dock-start-recommended",
			"dock_start_recommended",
			Start,
			dock,
			L::Clock,
			t!("Başlat'ta önerilenler"),
			Some(t!("Başlat panelinde sabitlenmiş uygulamaların altında en son açtığınız belgeler (ne zaman açıldığıyla birlikte) görünür. Kapalıyken bölüm çizilmez ve sabitlenenler o yeri kullanır.")),
			Control::Switch(|s| s.dock_start_recommended, |s, v| s.dock_start_recommended = v),
		),
		e(
			"dock-start-size",
			"dock_start_size",
			Start,
			dock,
			L::Maximize2,
			t!("Başlat'ın boyutu"),
			Some(t!("Başlat panelinin genişliği ve yüksekliği. Büyüdükçe yan yana ve alt alta daha çok sabitlenmiş uygulama sığar; ekranda yer yoksa panel ekrana sığdığı kadar yüksek olur.")),
			Control::Pick(|s| s.dock_start_size, |s, v| s.dock_start_size = v, start_size_choices),
		),
		e(
			"dock-power-skip-confirmation",
			"dock_power_skip_confirmation",
			Start,
			dock,
			L::Power,
			t!("Yeniden başlat ve kapat sormadan çalışsın"),
			Some(t!("Başlat panelinin ya da Dock menüsünün güç menüsünde Yeniden başlat ya da Kapat seçilince onay adımı atlanır")),
			Control::Switch(|s| s.dock_power_skip_confirmation, |s, v| s.dock_power_skip_confirmation = v),
		),
		e(
			"dock-win-key",
			"shell_win_key",
			Start,
			Needs::OwnStart,
			L::Command,
			t!("Windows tuşu foldwick Başlat'ını açsın"),
			Some(t!("Windows tuşuna tek başına basınca Windows'unki yerine foldwick'in Başlat'ı açılır; foldwick Windows kabuğuyken Win+E, Win+D ve Win+R de onundur. Kapalıyken tuş Windows'undur.")),
			Control::Switch(|s| s.shell_win_key, |s, v| s.shell_win_key = v),
		),
		e(
			"dock-win-search",
			"dock_win_search",
			Start,
			Needs::WinKey,
			L::Search,
			t!("Win+S ve Win+Q Dock'un aramasını açsın"),
			Some(t!("Bu tuşlar Windows'un araması yerine, ona tıklamak gibi Dock'un aramasını açar. Windows tuşu foldwick Başlat'ını açarken çalışır.")),
			Control::Switch(|s| s.dock_win_search, |s, v| s.dock_win_search = v),
		),
		e(
			"dock-leave-digits",
			"dock_leave_digits",
			Start,
			dock,
			L::Keyboard,
			t!("Win+sayı diğer programlara kalsın"),
			Some(t!("Açıkken Win+1 … Win+9 ve Win+0 Dock'taki uygulamaları açmaz: tuşlar diğer programların kısayollarına gider. Windows tuşunun diğer işlevleri değişmez.")),
			Control::Switch(|s| s.dock_leave_digits, |s, v| s.dock_leave_digits = v),
		),
		e(
			"dock-search",
			"dock_search",
			Start,
			dock,
			L::Search,
			t!("Dock'ta arama"),
			Some(t!("Sol adadaki arama: bir kutu, yalnızca simgesi ya da hiç. Logo Başlat'ı yine açar.")),
			Control::Search(|s| s.dock_search, |s, v| s.dock_search = v),
		),
		e(
			"dock-search-hyper",
			"dock_search_hypersearch",
			Start,
			dock,
			L::Search,
			t!("Arama HyperSearch'ü açar"),
			Some(t!("Dock'taki arama kutusuna ya da simgesine tıklamak Başlat yerine HyperSearch'ü açar. Logo Başlat'ı yine açar.")),
			Control::Switch(|s| s.dock_search_hypersearch, |s, v| s.dock_search_hypersearch = v),
		),
		e("dock-city-edit", "dock_weather_city", Start, dock, L::MapPin, t!("Hava durumu şehri"), None, Control::City(|s| s.dock_weather_city.as_str(), |s, v| s.dock_weather_city = v)),
	]

}

fn apps_rows() -> Vec<Entry> {

	use Section::*;
	let dock = Needs::DockOn;
	vec![
		e(
			"dock-hyperisland",
			"dock_hyperisland",
			Apps,
			dock,
			L::Sparkles,
			t!("HyperIsland: ses, medya ve aygıtlar için açılan ada (deneysel)"),
			Some(t!("Ses, parlaklık, kulaklık, şarj aleti, klavye dili ya da bir USB sürücü değişince orta ada büyüyüp bunu gösterir.")),
			Control::Switch(|s| s.dock_hyperisland, |s, v| s.dock_hyperisland = v),
		),
		e(
			"dock-hyperisland-lock-keys",
			"dock_hyperisland_lock_keys",
			Apps,
			Needs::HyperIsland,
			L::Lock,
			t!("HyperIsland'da Caps Lock ve Num Lock"),
			Some(t!("Caps Lock, Num Lock ya da Scroll Lock tuşuna basınca HyperIsland kilidin açık mı kapalı mı olduğunu kısa bir süre gösterir.")),
			Control::Switch(|s| s.dock_hyperisland_lock_keys, |s, v| s.dock_hyperisland_lock_keys = v),
		),
		e(
			"dock-hyperisland-hide-music-fullscreen",
			"dock_hyperisland_hide_music_fullscreen",
			Apps,
			Needs::HyperIsland,
			L::EyeOff,
			t!("Tam ekranda şarkı değişimini gizle"),
			Some(t!("Tam ekran bir oyun ya da uygulama öndeyken yeni bir şarkı başladığında HyperIsland açılmaz; tam ekrandan çıkınca şarkı bildirimleri yine görünür.")),
			Control::Switch(|s| s.dock_hyperisland_hide_music_fullscreen, |s, v| s.dock_hyperisland_hide_music_fullscreen = v),
		),
		e(
			"dock-hover-previews",
			"dock_hover_previews",
			Apps,
			dock,
			L::AppWindow,
			t!("Simge üzerinde pencere önizlemesi"),
			Some(t!("Dock'taki çalışan bir uygulamanın simgesinde fareyi bir an bekletince, o uygulamanın pencereleri canlı küçük resimlerle üstte görünür: pencereye tıklayınca öne gelir, x pencereyi kapatmasını ister.")),
			Control::Switch(|s| s.dock_hover_previews, |s, v| s.dock_hover_previews = v),
		),
		e(
			"dock-preview-size",
			"dock_preview_size",
			Apps,
			dock,
			L::Maximize,
			t!("Önizleme boyutu"),
			Some(t!("Dock'taki bir uygulamanın üzerine gelince açılan pencere önizlemeleri.")),
			Control::Pick(|s| s.dock_preview_size, |s, v| s.dock_preview_size = v, preview_choices),
		),
		e(
			"dock-preview-near",
			"dock_preview_near",
			Apps,
			dock,
			L::ArrowDownToLine,
			t!("Önizlemeyi Dock'a yaklaştır"),
			Some(t!("Pencere önizlemeleri Dock'un hemen üstünde, büyüyen simgeye değmeden açılır. Kapalıyken diğer açılır pencereler kadar yukarıda durur.")),
			Control::Switch(|s| s.dock_preview_near, |s, v| s.dock_preview_near = v),
		),
		e(
			"dock-preview-middle-close",
			"dock_preview_middle_close",
			Apps,
			dock,
			L::X,
			t!("Önizlemede orta tıkla pencereyi kapat"),
			Some(t!("Pencere önizlemesinde bir pencerenin üzerine farenin orta tuşuyla (tekerlek) tıklamak, Windows görev çubuğundaki gibi o pencereyi kapatmasını ister.")),
			Control::Switch(|s| s.dock_preview_middle_close, |s, v| s.dock_preview_middle_close = v),
		),
		e(
			"dock-middle-click-end-task",
			"dock_middle_click_end_task",
			Apps,
			dock,
			L::CircleSlash,
			t!("Simgeye orta tıkla görevi sonlandır"),
			Some(t!("Açıkken orta adada çalışan bir uygulamanın simgesine farenin orta tuşuyla (tekerlek) tıklamak, uygulama menüsündeki \"Görevi sonlandır\" gibi o uygulamanın görevini sormadan sonlandırır; kaydedilmemiş çalışma kaybolur. Kapalıyken ya da uygulama çalışmıyorken orta tıklama yeni bir örnek açar.")),
			Control::Switch(|s| s.dock_middle_click_end_task, |s, v| s.dock_middle_click_end_task = v),
		),
		e(
			"dock-app-menu",
			"dock_app_menu",
			Apps,
			dock,
			L::Pin,
			t!("Simge sağ tık menüsü"),
			Some(t!("Dock'taki bir uygulamanın simgesine sağ tıklayınca foldwick'in kendi menüsü açılır: uygulamanın adı, Dock'a sabitle / Dock'tan kaldır ve pencereleri kapat. Dock'un sabitleme listesi kendisinindir; Windows'un görev çubuğu sabitlerine yazılmaz.")),
			Control::Switch(|s| s.dock_app_menu, |s, v| s.dock_app_menu = v),
		),
		e(
			"dock-middle-click-close",
			"dock_middle_click_close",
			Apps,
			dock,
			L::X,
			t!("Dock simgesine orta tıklayınca uygulama kapansın"),
			Some(t!("Dock'taki çalışan bir uygulamanın simgesine orta tıklamak (tekerlek), uygulama menüsündeki \"Pencereyi kapat\" gibi en son kullanılan penceresinin kapanmasını ister. Kapalıyken orta tıklama eskisi gibi yeni bir kopya başlatır.")),
			Control::Switch(|s| s.dock_middle_click_close, |s, v| s.dock_middle_click_close = v),
		),
		e(
			"dock-attention-bounce",
			"dock_attention_bounce",
			Apps,
			dock,
			L::Bell,
			t!("Dikkat isteyen uygulamanın simgesi zıplasın"),
			Some(t!("Bir pencere yanıp söndüğünde (örneğin yeni bir mesajda) uygulamasının simgesi, ona geçene kadar en çok on saniye Dock'ta zıplar. Animasyonlar açık olmalı.")),
			Control::Switch(|s| s.dock_attention_bounce, |s, v| s.dock_attention_bounce = v),
		),
		e(
			"dock-ignore-attention",
			"dock_ignore_attention",
			Apps,
			dock,
			L::BellOff,
			t!("Dikkat isteyen uygulamaları gösterme"),
			Some(t!("Bir pencere yanıp söndüğünde uygulamasının simgesinde kırmızı nokta çıkmaz, simge zıplamaz ve otomatik gizlenen Dock açılmaz. Windows'un \"Görev çubuğu uygulamalarında yanıp sönmeyi göster\" ayarı kapalıysa bu zaten böyledir.")),
			Control::Switch(|s| s.dock_ignore_attention, |s, v| s.dock_ignore_attention = v),
		),
		e(
			"dock-app-badges",
			"dock_app_badges",
			Apps,
			Needs::TrayHost,
			L::Bell,
			t!("Uygulamaların düğmelerine koyduğu rozetler"),
			Some(t!("Örneğin bir sohbetin okunmamış ileti sayısı Dock'taki simgesinde görünür. Tepsi simgeleri gerekir; zaten çalışan bir uygulama rozetini yeniden başlatılınca gösterir.")),
			Control::Switch(|s| s.dock_app_badges, |s, v| s.dock_app_badges = v),
		),
		e(
			"dock-pins-left",
			"dock_pins_left",
			Apps,
			dock,
			L::PanelLeft,
			if crate::settings::dock_on_right() { t!("Çalışmayan sabit uygulamalar üstte") } else { t!("Çalışmayan sabit uygulamalar solda") },
			Some(t!("Sabitlenmiş ama açık olmayan uygulamalar sol adada başlatıcı olarak durur; ortadaki adada yalnızca çalışan uygulamalar olur.")),
			Control::Switch(|s| s.dock_pins_left, |s, v| s.dock_pins_left = v),
		),
		e(
			"dock-running-divider",
			"dock_running_divider",
			Apps,
			dock,
			L::Columns2,
			t!("Sabitlenenlerle çalışanlar arasında ayırıcı"),
			Some(t!("Sabitlenmiş uygulamalarla sabitlenmemiş çalışan uygulamalar arasına bir çizgi konur.")),
			Control::Switch(|s| s.dock_running_divider, |s, v| s.dock_running_divider = v),
		),
		e(
			"dock-all-desktops",
			"dock_all_desktops",
			Apps,
			dock,
			L::Layers,
			t!("Tüm masaüstlerindeki pencereleri göster"),
			Some(t!("Dock, diğer sanal masaüstlerinde açık olan uygulamaları da gösterir; birine tıklayınca Windows onun masaüstüne geçer. Kapalıyken yalnızca bulunduğunuz masaüstündekiler görünür.")),
			Control::Switch(|s| s.dock_all_desktops, |s, v| s.dock_all_desktops = v),
		),
		e(
			"dock-recent-apps",
			"dock_recent_apps",
			Apps,
			dock,
			L::Clock,
			t!("Son kullanılan uygulamalar"),
			Some(t!("Son kullanılıp kapatılan en çok üç uygulama, çalışan uygulamalardan sonra kendi çizgisinin ardında durur; bir tıkla yeniden açılır. Sabitlenmiş ya da çalışan uygulamalar burada tekrarlanmaz. Hangi uygulamaların çalıştığı yalnızca bu bilgisayarda, bu anahtar açıkken tutulur.")),
			Control::Switch(|s| s.dock_recent_apps, |s, v| s.dock_recent_apps = v),
		),
		e(
			"dock-hide-recycle-bin",
			"dock_hide_recycle_bin",
			Apps,
			dock,
			L::Trash,
			t!("Geri Dönüşüm Kutusu'nu gizle"),
			Some(t!("Orta adanın sonundaki Geri Dönüşüm Kutusu simgesi gösterilmez.")),
			Control::Switch(|s| s.dock_hide_recycle_bin, |s, v| s.dock_hide_recycle_bin = v),
		),
		e(
			"dock-hide-downloads",
			"dock_hide_downloads",
			Apps,
			dock,
			L::FolderDown,
			t!("İndirilenler'i gizle"),
			Some(t!("Orta adanın sonundaki İndirilenler simgesi gösterilmez.")),
			Control::Switch(|s| s.dock_hide_downloads, |s, v| s.dock_hide_downloads = v),
		),
		e(
			"dock-show-task-manager",
			"dock_show_task_manager",
			Apps,
			dock,
			L::Activity,
			t!("Dock'ta Görev Yöneticisi"),
			Some(t!("Orta adanın sonuna bir Görev Yöneticisi simgesi eklenir.")),
			Control::Switch(|s| s.dock_show_task_manager, |s, v| s.dock_show_task_manager = v),
		),
		e(
			"dock-task-manager-program",
			"dock_task_manager_program",
			Apps,
			dock,
			L::AppWindow,
			t!("Görev Yöneticisi olarak açılacak program"),
			Some(t!("Dock'taki, Dock'un sağ tık menüsündeki ve Başlat'taki Görev Yöneticisi bu programı açar. Program seçilmediyse Windows'unki açılır.")),
			Control::Program(|s| s.dock_task_manager_program.as_str(), |s, v| s.dock_task_manager_program = v),
		),
		e(
			"dock-ignored-apps",
			"dock_ignored_apps",
			Apps,
			dock,
			L::EyeOff,
			t!("Dock'ta gösterilmeyecek uygulamalar (örneğin chrome.exe, Spotify)"),
			None,
			Control::Apps(|s| s.dock_ignored_apps.as_str(), |s, v| s.dock_ignored_apps = v),
		),
		e(
			"dock-scroll-volume",
			"dock_scroll_volume",
			Apps,
			dock,
			L::Volume1,
			t!("Simge üzerinde kaydırmak şunu değiştirsin"),
			Some(t!("Dock'taki bir uygulamanın simgesi üzerinde fare tekerleğini çevirmek; düzey simgenin üzerinde kısa süre gösterilir. Henüz ses çalmamış bir uygulamanın kendi sesi yoktur.")),
			Control::Pick(scroll_volume_of, set_scroll_volume, scroll_volume_choices),
		),
		e(
			"dock-scroll-volume-step",
			"dock_scroll_volume_step",
			Apps,
			dock,
			L::Volume2,
			t!("Tekerleğin ses adımı"),
			Some(t!("Ses simgesi ya da bir uygulamanın Dock simgesi üzerinde fare tekerleğinin bir çentiği sesi bu kadar açar ya da kısar. Varsayılan, her birinin kendi adımıdır: sistemin sesi için %2, bir uygulamanınki için %5.")),
			Control::Pick(|s| s.dock_scroll_volume_step, |s, v| s.dock_scroll_volume_step = v, volume_step_choices),
		),
	]

}

fn tray_rows() -> Vec<Entry> {

	use Section::*;
	let dock = Needs::DockOn;
	vec![
		e(
			"dock-tray-host",
			"shell_tray_host",
			Tray,
			dock,
			L::Inbox,
			t!("Programların tepsi simgeleri Dock'ta"),
			Some(t!("Programların bildirim alanına koyduğu simgeler Dock'un sağ adasında durur. Kapalıyken Windows'un görev çubuğunda kalırlar; görev çubuğu gizliyse hiçbir yerde görünmezler.")),
			Control::Switch(|s| s.shell_tray_host, |s, v| s.shell_tray_host = v),
		),
		e(
			"dock-tray-all-icons",
			"dock_tray_all_icons",
			Tray,
			Needs::TrayHost,
			L::Grid2x2,
			t!("Tüm tepsi simgeleri adada (^ paneli olmadan)"),
			Some(t!("Her programın simgesi adada durur; ^ paneline hiçbiri gitmez. Windows'un kendi “Diğer sistem tepsisi simgeleri” anahtarlarına uyulmaz.")),
			Control::Switch(|s| s.dock_tray_all_icons, |s, v| s.dock_tray_all_icons = v),
		),
		e(
			"dock-tray-compact",
			"dock_tray_compact",
			Tray,
			Needs::TrayHost,
			L::LayoutGrid,
			t!("Tepsi simgeleri sık dursun"),
			Some(t!("Tepsi simgelerinin arası daralır. ^ paneli yerine her simgeyi göstermek için yukarıdaki anahtarı kullanın.")),
			Control::Switch(|s| s.dock_tray_compact, |s, v| s.dock_tray_compact = v),
		),
		e(
			"dock-tray-two-rows",
			"dock_tray_two_rows",
			Tray,
			Needs::TrayHost,
			L::Rows2,
			t!("Tepsi iki satırda"),
			Some(t!("Sağ adadaki tepsi simgeleri olağan boylarında, iki satır halinde dizilir; aynı genişliğe iki kat simge sığar. Yalnızca adada gösterilen program simgelerine uygulanır: ^ panelindekilere ve Windows'un kendi göstergelerine (ağ, ses, güvenlik) uygulanmaz.")),
			Control::Switch(|s| s.dock_tray_two_rows, |s, v| s.dock_tray_two_rows = v),
		),
		e(
			"dock-own-cc",
			"dock_own_control_centre",
			Tray,
			dock,
			L::Volume2,
			t!("foldwick denetim merkezini kullan"),
			Some(t!("Dock'taki ağ ve ses simgeleri Windows'un hızlı ayarları yerine foldwick'in panelini açar: ses, ağ, Bluetooth, şimdi çalan, parlaklık. Kapalıyken Windows'un hızlı ayarları açılır.")),
			Control::Switch(|s| s.dock_own_control_centre, |s, v| s.dock_own_control_centre = v),
		),
		e(
			"dock-monitor-brightness",
			"dock_monitor_brightness",
			Tray,
			dock,
			L::Sun,
			t!("Harici monitörlerin parlaklığı"),
			Some(t!("Denetim merkezinde her harici monitör için bir parlaklık kaydırıcısı gösterir. Panel açılınca bir monitör kararıyor ya da bağlantısı kopup geliyorsa bunu kapatın.")),
			Control::Switch(|s| s.dock_monitor_brightness, |s, v| s.dock_monitor_brightness = v),
		),
		e(
			"dock-volume-preview-sound",
			"dock_volume_preview_sound",
			Tray,
			dock,
			L::Volume1,
			t!("Ses değişince örnek ses çal"),
			Some(t!("Denetim merkezinde ses düzeyi değiştirilince Windows'un varsayılan uyarı sesi yeni düzeyde bir kez çalar.")),
			Control::Switch(|s| s.dock_volume_preview_sound, |s, v| s.dock_volume_preview_sound = v),
		),
		e(
			"dock-volume-mixer",
			"dock_volume_mixer",
			Tray,
			dock,
			L::AppWindow,
			t!("Ses simgesi uygulama seslerini açsın"),
			Some(t!("Dock'taki ses simgesine tıklayınca denetim merkezi uygulama sesleri açık gelir: her çıkış aygıtı kendi ses düzeyiyle, altında o aygıtta çalan uygulamalar simgeleri ve kendi düzeyleriyle. Simgenin üstünde fare tekerleği yine sistemin sesini değiştirir. Yalnızca foldwick denetim merkezi kullanılırken.")),
			Control::Switch(|s| s.dock_volume_mixer, |s, v| s.dock_volume_mixer = v),
		),
		e(
			"dock-volume-right-click-menu",
			"dock_volume_right_click_menu",
			Tray,
			dock,
			L::MousePointer,
			t!("Ses simgesine sağ tık menüyü açsın"),
			Some(t!("Dock'taki ses simgesine sağ tıklayınca ağ simgesindeki gibi bir menü açılır: ses ayarları, ses düzeyi karıştırıcısı, bu simgeyi gizle, dock ayarları. Kapalıyken sağ tık çıkış aygıtlarını hemen açar. Sol tık iki durumda da aynıdır.")),
			Control::Switch(|s| s.dock_volume_right_click_menu, |s, v| s.dock_volume_right_click_menu = v),
		),
		e(
			"dock-cc-windows-button",
			"dock_cc_windows_button",
			Tray,
			dock,
			L::PanelRight,
			t!("Windows'un hızlı ayarları için düğme"),
			Some(t!("foldwick denetim merkezinin alt satırına Windows'un kendi hızlı ayarlarını açan bir düğme ekler. Win+A ve Dock'taki simgeler yine foldwick'in panelini açar.")),
			Control::Switch(|s| s.dock_cc_windows_button, |s, v| s.dock_cc_windows_button = v),
		),
		e(
			"dock-volume-keys",
			"shell_volume_keys",
			Tray,
			dock,
			L::Volume2,
			t!("Ses ve medya tuşları foldwick'in açılır penceresini göstersin"),
			Some(t!("Kabuk modunda klavyenin ses ve medya tuşları foldwick'in açılır penceresiyle çalışır; onsuz bu tuşlar hiçbir şey yapmaz. Explorer'ın yanında bir şey değiştirmez.")),
			Control::Switch(|s| s.shell_volume_keys, |s, v| s.shell_volume_keys = v),
		),
		e(
			"dock-own-cal",
			"dock_own_calendar",
			Tray,
			dock,
			L::Calendar,
			t!("foldwick takvimini kullan"),
			Some(t!("Dock'taki saate tıklayınca Windows'un takvimi yerine foldwick'in paneli açılır: ay, gün tablosu, saniyeli saat. Kapalıyken Windows'un bildirim merkezi ve takvimi açılır.")),
			Control::Switch(|s| s.dock_own_calendar, |s, v| s.dock_own_calendar = v),
		),
		e(
			"dock-cal-weeks",
			"dock_calendar_weeks",
			Tray,
			dock,
			L::CalendarDays,
			t!("Takvimde ISO hafta numaralarını göster"),
			Some(t!("Her satırın başında o satırdaki perşembenin ISO 8601 hafta numarası görünür. Haftanın ilk günü değişmez.")),
			Control::Switch(|s| s.dock_calendar_weeks, |s, v| s.dock_calendar_weeks = v),
		),
		e(
			"dock-calendar-url",
			"dock_calendar_url",
			Tray,
			dock,
			L::CalendarDays,
			t!("Takvim adresleri (iCal)"),
			None,
			Control::Calendar(|s| s.dock_calendar_url.as_str(), |s, v| s.dock_calendar_url = v),
		),
		e(
			"dock-own-notif",
			"dock_own_notifications",
			Tray,
			dock,
			L::Bell,
			t!("foldwick bildirim panelini kullan"),
			Some(t!("Dock'taki zile tıklayınca Windows'un bildirim merkezi yerine foldwick'in paneli açılır: diğer uygulamaların bildirimleri uygulamaya göre gruplanır, zilde bildirim varken vurgu renginde bir rozet ve bildirim sayısı görünür. Kapalıyken Windows'un bildirim merkezi açılır.")),
			Control::Switch(|s| s.dock_own_notifications, |s, v| s.dock_own_notifications = v),
		),
		e(
			"dock-clock-seconds",
			"dock_clock_seconds",
			Tray,
			dock,
			L::Clock,
			t!("Saatte saniyeleri göster"),
			Some(t!("Dock'un saati saniyeleri de gösterir; saat o zaman dakikada bir değil, saniyede bir yeniden çizilir.")),
			Control::Switch(|s| s.dock_clock_seconds, |s, v| s.dock_clock_seconds = v),
		),
		e(
			"dock-clock-hide-date",
			"dock_clock_hide_date",
			Tray,
			dock,
			L::Clock,
			t!("Saatin altında tarih"),
			Some(t!("Kapalıyken Dock'un saati tek satırdır; tarih, saatin üzerine gelince ve takvimde görünür.")),
			Control::Switch(|s| !s.dock_clock_hide_date, |s, v| s.dock_clock_hide_date = !v),
		),
		e(
			"dock-battery-level",
			"dock_battery_level",
			Tray,
			dock,
			L::BatteryMedium,
			t!("Pil seviyesini göster"),
			Some(t!("Pil düğmesi simgesinin altında yüzdeyi yazar; şarj olurken yeşil, pil azalınca turuncu, çok azalınca kırmızı olur. Yalnızca pili olan bilgisayarlarda görünür.")),
			Control::Switch(|s| s.dock_battery_level, |s, v| s.dock_battery_level = v),
		),
		e(
			"dock-battery-block",
			"dock_battery_block",
			Tray,
			dock,
			L::BatteryFull,
			t!("Pil dolu bir blok olarak"),
			Some(t!("Pil düğmesi, doluluğu kadar dolan yuvarlak bir bloktur: içinde sayı, şarj olurken bir şimşek, bitmek üzereyken bir ünlem, pil tasarrufunda bir yaprak. Yalnızca pili olan bilgisayarlarda.")),
			Control::Switch(|s| s.dock_battery_block, |s, v| s.dock_battery_block = v),
		),
		e(
			"dock-network-speed",
			"dock_network_speed",
			Tray,
			dock,
			L::Activity,
			t!("Ağ hızını göster"),
			Some(t!("Ağ simgesinin yanında indirme ve yükleme hızını yazar. Dock ekranın yan kenarındayken hız simgenin ipucunda görünür.")),
			Control::Switch(|s| s.dock_network_speed, |s, v| s.dock_network_speed = v),
		),
		e(
			"dock-show-desktop",
			"dock_show_desktop",
			Tray,
			dock,
			L::Monitor,
			t!("Masaüstünü göster şeridi"),
			Some(t!("Sağ adanın en sağında, zilden sonra ince bir şerit: tıklayınca bütün pencereler küçülür ve masaüstü görünür, bir daha tıklayınca geri gelir.")),
			Control::Switch(|s| s.dock_show_desktop, |s, v| s.dock_show_desktop = v),
		),
		e(
			"dock-language-hint",
			"dock_language_hint",
			Tray,
			dock,
			L::Languages,
			t!("Klavye dili değişince göster"),
			Some(t!("Klavye dili değişince (Win+Boşluk, Alt+Shift ya da başka bir yolla) yeni dilin kısa adı bir anlığına yazı imlecinin yanında, imleç bulunamazsa fare işaretçisinin yanında görünür.")),
			Control::Switch(|s| s.dock_language_hint, |s, v| s.dock_language_hint = v),
		),
	]

}

fn alt_tab_rows() -> Vec<Entry> {

	use Section::*;
	let dock = Needs::DockOn;
	vec![
		e(
			"dock-own-switcher",
			"shell_own_switcher",
			AltTab,
			dock,
			L::ArrowLeftRight,
			t!("Alt+Tab foldwick'in pencere değiştiricisini açsın"),
			Some(t!("Kapalıyken Alt+Tab Windows'un kendi pencere değiştiricisini açar; Dock çalışmaya devam eder.")),
			Control::Switch(|s| s.shell_own_switcher, |s, v| s.shell_own_switcher = v),
		),
		e(
			"dock-switcher-hover-selects",
			"dock_switcher_hover_selects",
			AltTab,
			Needs::Switcher,
			L::MousePointer,
			t!("Kartı fare seçsin"),
			Some(t!("Alt+Tab açıkken fareyle üzerine gelinen kart seçilir ve Alt bırakılınca o pencereye geçilir. Kapalıyken fare kartı yalnızca aydınlatır, seçim tuşlarda kalır.")),
			Control::Switch(|s| s.dock_switcher_hover_selects, |s, v| s.dock_switcher_hover_selects = v),
		),
		e(
			"dock-switcher-glass",
			"dock_switcher_glass",
			AltTab,
			Needs::Switcher,
			L::Layers,
			t!("Değiştiricinin arkasında cam"),
			Some(t!("Açıkken Alt+Tab paneli sıvı camla açılır. Kapalıyken panel düz ve opak bir zeminle açılır: cam da yok, saydamlık da yok.")),
			Control::Switch(|s| s.dock_switcher_glass, |s, v| s.dock_switcher_glass = v),
		),
		e(
			"dock-switcher-leave-grave",
			"dock_switcher_leave_grave",
			AltTab,
			Needs::Switcher,
			L::Keyboard,
			t!("Alt+` diğer programlara kalsın"),
			Some(t!("Açıkken Alt+` (Tab'ın üstündeki tuş) yalnızca öndeki uygulamanın pencerelerini gösteren değiştiriciyi açmaz: tuş öndeki programa ve diğer kısayollara gider. Alt+Tab değişmez.")),
			Control::Switch(|s| s.dock_switcher_leave_grave, |s, v| s.dock_switcher_leave_grave = v),
		),
	]

}

fn glass_rows() -> Vec<Entry> {

	use Section::*;
	let dock = Needs::DockOn;
	vec![
		e(
			"dock-opaque",
			"dock_opaque",
			Glass,
			dock,
			L::Square,
			t!("Düz Dock (camsız)"),
			Some(t!("Adalar cam yerine düz, opak bir zeminle çizilir: hareketli bir duvar kâğıdında ya da pencerelerin önünde simgeler daha kolay seçilir.")),
			Control::Switch(|s| s.dock_opaque, |s, v| s.dock_opaque = v),
		),
		e(
			"dock-opacity",
			"dock_opacity",
			Glass,
			dock,
			L::Sun,
			t!("Dock saydamlığı"),
			Some(t!("Dock adalarının yoğunluğunu ayarlar (%0 tamamen şeffaf, %100 tam yoğun). Değiştirilmedikçe cam ve düz arka plan varsayılan görünümünü korur.")),
			Control::Opacity(|s| s.dock_opacity, |s, v| s.dock_opacity = v),
		),
		e(
			"dock-adaptive-tone",
			"dock_adaptive_tone",
			Glass,
			Needs::Glass,
			L::SunMoon,
			t!("Cam, arkasındakine uysun"),
			Some(t!("Açıkken parlak bir pencerenin ya da duvar kâğıdının önünde ada açık renk cama ve koyu yazıya geçer. Kapalıyken cam her zaman temayı izler.")),
			Control::Switch(|s| s.dock_adaptive_tone, |s, v| s.dock_adaptive_tone = v),
		),
		e(
			"dock-icon-shadow",
			"dock_icon_shadow",
			Glass,
			dock,
			L::Sparkles,
			t!("Açık camda simgelerin altında gölge"),
			Some(t!("Dock'un camı açık renge döndüğünde beyaz ve açık gri simgeler görünür kalır.")),
			Control::Switch(|s| s.dock_icon_shadow, |s, v| s.dock_icon_shadow = v),
		),
		e(
			"dock-performance",
			"dock_performance",
			Glass,
			dock,
			L::Gauge,
			t!("Dock performans kipi"),
			Some(t!("Dock hareket etmez ve cam yerine düz zeminle çizilir: bir oyun ekran kartını meşgul ederken daha az iş yapar.")),
			Control::Switch(|s| s.dock_performance, |s, v| s.dock_performance = v),
		),
	]

}

fn hypertask_rows() -> Vec<Entry> {

	use Section::*;
	let dock = Needs::DockOn;
	vec![
		e(
			"dock-hypertask",
			"dock_hypertask",
			HyperTask,
			dock,
			L::Activity,
			t!("Windows Görev Yöneticisi yerine HyperTask'ı aç"),
			Some(t!("Dock'un sağ tık menüsündeki ve Başlat'taki Görev Yöneticisi, HyperTask kuruluysa onu açar (Ayarlar › Eklentiler). Kurulu değilse Windows'un Görev Yöneticisi eskisi gibi açılır.")),
			Control::Switch(|s| s.dock_hypertask, |s, v| s.dock_hypertask = v),
		),
	]

}

fn keys_rows() -> Vec<Entry> {

	use Section::*;
	vec![
		e(
			"dock-leave-win-shift-s",
			"dock_leave_win_shift_s",
			Keys,
			Needs::AsShell,
			L::Scissors,
			t!("Win+Shift+S diğer programlara kalsın"),
			Some(t!("foldwick Explorer'ın yerine çalışırken Win+Shift+S ekran alıntısını başlatmaz; tuşu kullandığınız ekran görüntüsü programı alır. Alıntı, denetim merkezindeki düğmesinden açılmaya devam eder.")),
			Control::Switch(|s| s.dock_leave_win_shift_s, |s, v| s.dock_leave_win_shift_s = v),
		),
		e(
			"dock-leave-win-v",
			"dock_leave_win_v",
			Keys,
			Needs::AsShellNoHistory,
			L::ClipboardPaste,
			t!("Win+V diğer programlara kalsın"),
			Some(t!("foldwick Explorer'ın yerine çalışırken Win+V'yi kullandığınız pano programı alır. foldwick'in kendi pano geçmişi açıksa tuş onun olmaya devam eder.")),
			Control::Switch(|s| s.dock_leave_win_v, |s, v| s.dock_leave_win_v = v),
		),
	]

}

pub(crate) fn grouped(All: &[Entry]) -> Vec<(Section, Vec<Entry>)> {
	Section::ALL
		.iter()
		.map(|&Sec| (Sec, All.iter().copied().filter(|E| E.section == Sec).collect::<Vec<_>>()))
		.filter(|(_, v)| !v.is_empty())
		.collect()
}

pub(crate) fn group_heading(Field: &str) -> Option<&'static str> {
	Some(match Field {
		"dock_size" => t!("Konum ve boyut"),
		"dock_all_monitors" => t!("Birden çok ekran"),
		"dock_autohide" => t!("Gizleme"),
		"dock_reserve" => t!("Davranış"),
		"dock_backdrop_always" => t!("Görünüm"),
		"dock_magnify" => t!("Hareket"),
		"dock_thin_when_maximized" => t!("Büyütülmüş pencerede"),
		"dock_hyperisland" => t!("HyperIsland"),
		"dock_hover_previews" => t!("Önizlemeler"),
		"dock_app_menu" => t!("Uygulamalar ve simgeler"),
		"dock_scroll_volume" => t!("Simge üzerinde tekerlek"),
		"shell_tray_host" => t!("Tepsi"),
		"dock_own_control_centre" => t!("Denetim merkezi ve ses"),
		"dock_own_calendar" => t!("Takvim ve bildirimler"),
		"dock_battery_level" => t!("Saat ve simgeler"),
		_ => return None,
	})
}

pub(crate) fn city_line(City: &str, Location: bool) -> String {

	let City = City.trim();
	if City.is_empty() && Location {
		return t!("Ayarlanmadı: hava durumu konumunuza göre gösterilir").to_string();
	}
	if City.is_empty() { t!("Ayarlanmadı: hava durumu gösterilmez").to_string() } else { City.to_string() }

}

fn displayed_opacity_of(s: &Settings, Opacity: Option<u8>) -> u8 {
	Opacity.map_or_else(|| if s.dock_opaque || s.dock_performance { 100 } else { 50 }, |v| v.min(100))
}

fn displayed_opacity(s: &Settings) -> u8 {
	displayed_opacity_of(s, s.dock_opacity)
}

pub(crate) fn opacity_slider(P: &Palette, s: &Settings, Cx: &mut App) -> AnyElement {

	let Val = displayed_opacity(s);
	let Spec = SliderSpec {
		id: 7usize,
		max: 100,
		big: 10,
		get: std::rc::Rc::new(|Cx| displayed_opacity(Cx.global::<Settings>())),
		apply: std::rc::Rc::new(|v, Cx| {
			let v = v.min(100);
			if Cx.global::<Settings>().dock_opacity != Some(v) {
				settings::update_live(Cx, |s| s.dock_opacity = Some(v));
			}
		}),
		release: None,
	};
	let Slider = slider_for(Spec, P, Val, hg_focus(Cx, 7usize), slider_dragged(Cx, 7usize));
	h_flex()
		.gap_3()
		.items_center()
		.child(Slider)
		.child(div().w(px(44.)).flex_shrink_0().text_right().text_sm().text_color(P.text_secondary).child(format!("{Val}%")))
		.child(button("dock-opacity-reset", P, t!("Sıfırla"), |_, Cx| {
			if Cx.global::<Settings>().dock_opacity.is_some() {
				settings::update(Cx, |s| s.dock_opacity = None);
			}
		}))
		.into_any_element()

}

pub(crate) fn page(P: &Palette, s: &Settings, SizeSlider: Option<AnyElement>, SideCard: Option<AnyElement>, OpacitySlider: Option<AnyElement>) -> Vec<AnyElement> {

	let ShellHoldsDock = shell_holds_dock_on();
	let Effective;
	let s = if ShellHoldsDock && !s.dock_enabled {
		Effective = Settings { dock_enabled: true, ..s.clone() };
		&Effective
	} else {
		s
	};
	let mut Out: Vec<AnyElement> = vec![div().pb_1().text_sm().text_color(P.text_secondary).child(intro()).into_any_element()];
	let mut SizeSlider = SizeSlider;
	let mut SideCard = SideCard;
	let mut OpacitySlider = OpacitySlider;
	let changes = Changes::of(s);
	for (Sec, Rows) in grouped(&entries()).into_iter().filter(|(Sec, _)| !matches!(Sec, Section::HyperTask | Section::Keys)) {
		crate::settings_view::part_at(Out.len(), Sec.sub());
		if !Rows.first().is_some_and(|E| group_heading(E.field).is_some()) {
			Out.push(section(P, Sec.title()));
		}
		if Sec == Section::Glass {
			Out.push(div().pb_1().text_sm().text_color(P.text_secondary).child(t!("Dock'un adaları cam ya da düz olur. Akrilik, tek çubuğun bir görünüşüdür: “Tek çubuğun görünüşü” içinde “Bulanık (Akrilik)” (Dock'un görünüşü).")).into_any_element());
		}
		let mut Rows = Rows.into_iter().peekable();
		while let Some(E) = Rows.next() {
			if (E.field == "dock_keep_thin_on_hover" || E.field == "dock_thin_when_idle") && !s.dock_thin_when_maximized {
				continue;
			}
			if let Some(Heading) = group_heading(E.field) {
				Out.push(section(P, Heading));
			}
			let Slider = if matches!(E.control, Control::Size(..)) {
				SizeSlider.take()
			} else if matches!(E.control, Control::Opacity(..)) {
				OpacitySlider.take()
			} else {
				None
			};
			Out.push(row(P, s, &E, Slider, ShellHoldsDock, &changes));
			if E.field == "dock_size"
				&& let Some(Card) = SideCard.take()
			{
				Out.push(Card);
			}
			if E.field == "dock_enabled" {
				Out.extend(takes_over(P, s, ShellHoldsDock));
			}
			if E.field == "dock_weather_city" {
				Out.extend(crate::dock::weather_card::cards(P, s));
			}
			if E.field == "dock_own_control_centre" {
				let Live = Needs::DockOn.met(s) && s.dock_own_control_centre;
				Out.push(crate::dock::cc_card::card(P, s, Live).into_any_element());
			}
			if E.field == "dock_app_menu" {
				let Live = Needs::DockOn.met(s) && s.dock_app_menu;
				Out.push(crate::dock::menu_card::card(P, s, Live).into_any_element());
			}
			if E.field == "dock_language_hint" {
				let Live = Needs::DockOn.met(s);
				Out.push(crate::dock::status_card::card(P, s, Live).when(!Live, |D| D.child(reason_line(P, Needs::DockOn))).into_any_element());
			}
		}
	}
	Out

}

pub(crate) fn rows_of(P: &Palette, s: &Settings, Sec: Section) -> Vec<AnyElement> {

	let Held = shell_holds_dock_on();
	let changes = Changes::of(s);
	entries().iter().filter(|E| E.section == Sec).map(|E| row(P, s, E, None, Held, &changes)).collect()

}

pub(crate) fn draws_glass(s: &Settings) -> bool {
	Needs::Glass.met(s)
}

pub(crate) fn shell_holds_dock_on() -> bool {

	static HELD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*HELD.get_or_init(crate::dock::control::shell_session_owns_the_dock)

}

fn row_state(E: &Entry, s: &Settings, ShellHoldsDock: bool) -> RowState {
	if ShellHoldsDock && E.field == "dock_enabled" { RowState::Inert } else { E.state(s) }
}

fn row(P: &Palette, s: &Settings, E: &Entry, Slider: Option<AnyElement>, ShellHoldsDock: bool, changes: &Changes) -> AnyElement {

	let State = row_state(E, s, ShellHoldsDock);
	let Desc: Option<String> = match E.control {
		Control::City(Get, _) => Some(city_line(Get(s), s.dock_weather_location)),
		Control::Apps(Get, _) => Some(Get(s).trim().to_string()).filter(|v| !v.is_empty()),
		Control::Calendar(Get, _) => {
			let Feeds = crate::dock::cal_feed::parse_urls(Get(s)).len();
			Some(if Feeds == 0 {
				t!("Ayarlanmadı: takvimde etkinlik gösterilmez").to_string()
			} else if Feeds == 1 {
				t!("Ayarlandı: etkinlikleri saatin panelinde").to_string()
			} else {
				t!("Ayarlandı: {n} takvim, etkinlikleri saatin panelinde").replace("{n}", &Feeds.to_string())
			})
		}
		Control::StartIcon(Get, _) | Control::Program(Get, _) => {
			let P = Get(s).trim();
			if P.is_empty() {
				E.desc.map(str::to_string)
			} else {
				let Name = std::path::Path::new(P).file_name().and_then(|N| N.to_str()).unwrap_or(P);
				Some(format!("{Name} ({P})"))
			}
		}
		_ => both_on_line(E, s).or_else(|| E.desc.map(str::to_string)),
	};
	let IsSlider = matches!(E.control, Control::Size(..) | Control::Opacity(..));
	let Body = if let (Some(Preview), Control::Pick(Get, Set, Choices)) = (card_preview(E), E.control) {
		let Body = v_flex()
			.w_full()
			.child(card_body(P, E.icon, E.title.into(), Desc.map(Into::into), None))
			.child(crate::settings_cards::pick_cards(E.id, P, Get(s), Choices(), Preview, State != RowState::Inert, row_fields(E), Set));
		dimmed(Body, State)
	} else {
		let control = match Slider {
			Some(Slider) if IsSlider && State != RowState::Inert => Slider,
			_ if State == RowState::Inert || IsSlider => inert_control(P, s, E),
			_ => live_control(P, s, E),
		};
		let Body = card_body(P, E.icon, E.title.into(), Desc.map(Into::into), Some(control));
		dimmed(Body, State)
	};
	let Held = ShellHoldsDock && E.field == "dock_enabled";
	let Menu = row_menu(E, Held);
	let Changed = changes.any(&Menu.fields);
	card_for(P, Menu, Changed, Body)
		.when(E.id == "dock-side-tall", |D| D.child(note_line(P, t!("Dock'un tamamını büyütmek için Dock boyutu'nu kullanın."), false)))
		.when(E.field == "dock_reserve" && s.dock_autohide, |D| D.child(note_line(P, t!("Dock kendiliğinden gizlenirken pencereler yine altına girer; tek çubuk tarzı bunu yine de ister."), false)))
		.when(State == RowState::Inert && !(ShellHoldsDock && E.field == "dock_enabled"), |D| {
			let Why = match E.needs {
				Needs::AsShell | Needs::AsShellNoHistory if !ShellHoldsDock => Needs::AsShell,
				Needs::AsShellNoHistory => E.needs,
				Need if s.dock_enabled => Need,
				_ => Needs::DockOn,
			};
			if Why == Needs::DockOn && E.section.sub() != crate::settings_nav::Sub::DockGeneral {
				let Line = t!("Dock kapalı: bu ayar yalnızca Dock çalışırken işe yarar.");
				D.child(crate::settings_view::turn_on_line(P, SharedString::from(format!("{}-dock-on", E.id)), 50., Line, t!("Şimdi aç"), |_, Cx| settings::update(Cx, |s| s.dock_enabled = true)))
			} else if let Some(Fix) = Why.fix() {
				D.child(crate::settings_view::turn_on_line(P, SharedString::from(format!("{}-need-on", E.id)), 50., Why.reason(), t!("Şimdi aç"), move |Window, Cx| {
					let Was = Cx.global::<Settings>().shell_win_key;
					settings::update(Cx, Fix);
					crate::settings_risky::ask_if_win_key_turned_on(Was, Window, Cx);
				}))
			} else {
				D.child(reason_line(P, Why))
			}
		})
		.when(ShellHoldsDock && E.field == "dock_enabled", |D| {
			D.child(note_line(P, t!("foldwick bu oturumda Windows kabuğu. Dock açık kalır, çünkü kapatılırsa görev çubuğu kalmaz. Explorer'a dönmek için kabuk modunu kapatıp yeniden oturum açın."), false))
		})
		.when(E.field == "dock_enabled", |D| {
			let Faults = if s.dock_enabled { parts::failure_lines(&parts_status::cached()) } else { Vec::new() };
			let Open = HOW_OPEN.load(std::sync::atomic::Ordering::Relaxed);
			D.child(
				h_flex()
					.id("dock-how")
					.ml(px(50.))
					.mb_3()
					.gap_1()
					.items_center()
					.text_xs()
					.text_color(P.accent)
					.cursor_pointer()
					.child(t!("Nasıl çalışır?"))
					.child(Icon::new(if Open { L::ChevronUp } else { L::ChevronDown }).size(icon::XS))
					.on_click(|_, Window, _| {
						HOW_OPEN.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
						Window.refresh();
					}),
			)
			.when(Open, |D| D.child(note_line(P, parts::keyboard_warning(), false)).child(note_line(P, parts::taskbar_warning(), false)))
			.children(Faults.into_iter().map(|Line| note_line(P, Line, true)))
		})
		.into_any_element()

}

fn row_menu(E: &Entry, Held: bool) -> RowMenu {

	let mut Path = vec![t!("Ayarlar")];
	Path.extend(crate::settings_view::path_sources(E.section.sub()).into_iter().map(crate::i18n::t));
	Path.push(E.title);
	let entry = *E;
	RowMenu {
		id: E.id,
		fields: row_fields(E),
		path: Path,
		default: value_words(E, &Settings::default()),
		reset: (!Held).then(|| std::rc::Rc::new(move |s: &mut Settings| reset_entry(&entry, s)) as std::rc::Rc<dyn Fn(&mut Settings)>),
	}

}

pub(crate) fn changed_rows(s: &Settings) -> Vec<(&'static str, Option<String>, Option<String>, Vec<&'static str>)> {

	let changes = Changes::of(s);
	let D = Settings::default();
	let mut Listed: Vec<&'static str> = Vec::new();
	let mut Out = Vec::new();
	for E in &entries() {
		let Fields = row_menu(E, false).fields;
		if !changes.any(&Fields) || Fields.iter().all(|F| Listed.contains(F)) {
			continue;
		}
		Listed.extend(Fields.iter().copied());
		Out.push((E.title, value_words(E, s), value_words(E, &D), Fields));
	}
	Out

}

fn value_words(E: &Entry, s: &Settings) -> Option<String> {

	fn label_of<T: PartialEq>(Choices: Vec<(T, String)>, v: T) -> Option<String> {
		Choices.into_iter().find(|(C, _)| *C == v).map(|(_, L)| L)
	}
	match E.control {
		Control::Switch(Get, _) => Some(if Get(s) { t!("Açık") } else { t!("Kapalı") }.to_string()),
		Control::Size(Get, _) => Some(Get(s).percent_text(crate::i18n::is_tr())),
		Control::Opacity(Get, _) => Some(format!("{}%", displayed_opacity_of(s, Get(s)))),
		Control::Magnify(Get, _) => label_of(magnify_choices(), Get(s)),
		Control::MaximizedBackdrop(Get, _) => label_of(maximized_backdrop_choices(), Get(s)),
		Control::Pick(Get, _, Choices) => label_of(Choices(), Get(s)),
		Control::AppsWhere(Get, _) => label_of(apps_where_choices(), Get(s)),
		Control::Search(Get, _) => label_of(search_choices(), Get(s)),
		Control::Color(Get, _) => Some(fw_win::accent::parse_hex(Get(s)).map_or_else(|| t!("Varsayılan").to_string(), fw_win::accent::to_hex)),
		Control::City(..) | Control::Apps(..) | Control::Calendar(..) | Control::StartIcon(..) | Control::Program(..) => None,
	}

}

pub(crate) fn reset_field(s: &Settings, Field: &str) -> Option<Settings> {

	let All = entries();
	let E = All.iter().find(|E| E.field == Field).or_else(|| All.iter().find(|E| row_fields(E).contains(&Field)))?;
	let mut Back = s.clone();
	reset_entry(E, &mut Back);
	Some(Back)

}

pub(crate) fn words_of(Field: &str, s: &Settings) -> Option<Option<String>> {
	entries().iter().find(|E| E.field == Field).map(|E| value_words(E, s))
}

fn reset_entry(E: &Entry, s: &mut Settings) {

	let D = Settings::default();
	match E.control {
		Control::Switch(Get, Set) => Set(s, Get(&D)),
		Control::Size(Get, Set) => Set(s, Get(&D)),
		Control::Opacity(Get, Set) => Set(s, Get(&D)),
		Control::Magnify(Get, Set) => Set(s, Get(&D)),
		Control::MaximizedBackdrop(Get, _) => s.set_dock_maximized_backdrop(Get(&D)),
		Control::Pick(Get, Set, _) => Set(s, Get(&D)),
		Control::AppsWhere(Get, Set) => Set(s, Get(&D)),
		Control::Search(Get, Set) => Set(s, Get(&D)),
		Control::City(Get, Set) | Control::Apps(Get, Set) | Control::Calendar(Get, Set) | Control::Color(Get, Set) | Control::StartIcon(Get, Set) | Control::Program(Get, Set) => {
			Set(s, Get(&D).to_string())
		}
	}

}

pub(crate) const TAKES_OVER: [&str; 6] = ["shell_hide_taskbar", "shell_win_key", "shell_own_switcher", "shell_tray_host", "shell_volume_keys", "shell_desktop_cover"];

fn takes_over(P: &Palette, s: &Settings, ShellHoldsDock: bool) -> Vec<AnyElement> {

	let Rows: Vec<AnyElement> = TAKES_OVER
		.iter()
		.enumerate()
		.filter_map(|(I, &Field)| {
			let (sub, Title) = crate::settings_view::row_of_id(Field)?;
			let Title = Title?;
			let control = if Field == "shell_desktop_cover" {
				let (On, Set) = crate::desktop_page::switch_of(s, Field)?;
				if s.dock_enabled && !ShellHoldsDock {
					crate::settings_view::switch("dock-takes-desktop", P, On, move |_, Cx| settings::update(Cx, |s| Set(s, !On)))
				} else {
					dimmed(div().child(inert_switch("dock-takes-desktop", P, On)), RowState::Inert).into_any_element()
				}
			} else {
				mirror(P, s, Field)?.0
			};
			Some(
				h_flex()
					.min_h(px(48.))
					.pl_4()
					.pr_2()
					.gap_3()
					.items_center()
					.when(I > 0, |D| D.border_t_1().border_color(P.border))
					.child(div().flex_1().min_w_0().text_sm().whitespace_normal().child(Title.clone()))
					.child(div().flex_shrink_0().child(control))
					.child(crate::settings_overview::go_button(P, ("dock-takes-go", I), sub, Some(Title)))
					.into_any_element(),
			)
		})
		.collect();
	vec![section(P, t!("Dock'un devraldıkları")), shell(P).children(Rows).into_any_element()]

}

static HOW_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn apps_where_choices() -> Vec<(DockAppsWhere, String)> {
	vec![(DockAppsWhere::All, t!("Her ekranda hepsi").into()), (DockAppsWhere::Window, t!("Pencerenin olduğu ekranda").into()), (DockAppsWhere::Main, t!("Ana ekranda hepsi, diğerlerinde pencereninki").into())]
}

fn search_choices() -> Vec<(crate::settings::DockSearch, String)> {

	use crate::settings::DockSearch;
	vec![(DockSearch::Field, t!("Arama kutusu").into()), (DockSearch::Icon, t!("Yalnızca simge").into()), (DockSearch::Hidden, t!("Gizle").into())]

}

fn autohide_delay_choices() -> Vec<(u8, String)> {
	vec![(0, t!("Hemen").into()), (3, "300 ms".into()), (6, "600 ms".into()), (9, "900 ms".into()), (15, "1500 ms".into())]
}

fn animation_speed_choices() -> Vec<(u8, String)> {
	vec![(35, t!("Çok yavaş").into()), (50, t!("Yavaş").into()), (75, t!("Biraz yavaş").into()), (100, t!("Normal").into()), (150, t!("Hızlı").into()), (200, t!("Çok hızlı").into())]
}

fn left_centre_space_choices() -> Vec<(u8, String)> {

	let Default = fw_win::dock::layout::LEFT_CENTRE_SPACE as u8;
	let mut v: Vec<(u8, String)> = vec![(0, t!("Bitişik").into())];
	v.extend([8u8, 12, 16, 20, 24, 32].into_iter().map(|N| (N, format!("{N} px"))));
	v.push((Default, format!("{Default} px ({})", t!("Varsayılan"))));
	v

}

fn start_size_choices() -> Vec<(u8, String)> {
	fw_win::dock::startpage::SIZE_CHOICES.into_iter().map(|N| (N, if N == 100 { format!("{N} % ({})", t!("Varsayılan")) } else { format!("{N} %") })).collect()
}

fn window_title_size_choices() -> Vec<(u8, String)> {

	let Default = crate::settings::DOCK_WINDOW_TITLE_SIZE;
	(10u8..=16).map(|N| (N, if N == Default { format!("{N} px ({})", t!("Varsayılan")) } else { format!("{N} px") })).collect()

}

fn volume_step_choices() -> Vec<(u8, String)> {
	std::iter::once((0, t!("Varsayılan").into())).chain([1, 2, 5, 10].map(|P| (P, format!("{P} %")))).collect()
}

fn preview_choices() -> Vec<(u8, String)> {
	vec![(80, t!("Küçük").into()), (100, t!("Orta boy").into()), (130, t!("Büyük").into()), (160, t!("Çok büyük").into())]
}

fn style_of(s: &Settings) -> u8 {
	if s.dock_unified {
		3
	} else if s.dock_backdrop_always {
		2
	} else if s.dock_maximized_backdrop.is_on() {
		1
	} else {
		0
	}
}

fn set_style(s: &mut Settings, v: u8) {

	s.dock_unified = v == 3;
	if v == 3 {
		s.set_dock_backdrop_always(false);
		s.dock_maximized_backdrop = DockMaximizedBackdrop::Off;
		return;
	}
	match v {
		0 => {
			s.set_dock_backdrop_always(false);
			s.dock_maximized_backdrop = DockMaximizedBackdrop::Off;
		}
		1 => {
			s.set_dock_backdrop_always(false);
			if !s.dock_maximized_backdrop.is_on() {
				s.dock_maximized_backdrop = DockMaximizedBackdrop::MergeBar;
			}
			needs_for_one_bar(s);
		}
		_ => {
			s.set_dock_backdrop_always(true);
			needs_for_one_bar(s);
		}
	}

}

fn needs_for_one_bar(s: &mut Settings) {
	s.dock_reserve = true;
}

fn style_choices() -> Vec<(u8, String)> {
	vec![(0, t!("Üç ada").into()), (1, t!("Pencere büyükken tek çubuk").into()), (2, t!("Her zaman tek çubuk").into()), (3, t!("Tek ada").into())]
}

const MERGED: &[(&str, &[&str])] = &[
	("dock_backdrop_always", &["dock_maximized_backdrop", "dock_unified"]),
	("dock_apps_left", &["dock_left_centre"]),
	("dock_scroll_volume", &["dock_scroll_volume_overall"]),
];

pub(crate) fn row_fields(E: &Entry) -> Vec<&'static str> {

	let mut Out = vec![E.field];
	if let Some((_, More)) = MERGED.iter().find(|(F, _)| *F == E.field) {
		Out.extend(More.iter().copied());
	}
	Out

}

pub(crate) fn merged_row_of(Field: &str) -> Option<(&'static str, Vec<&'static str>)> {

	let (Main, More) = MERGED.iter().find(|(F, More)| *F == Field || More.contains(&Field))?;
	if *Main != Field && entries().iter().any(|E| E.field == Field) {
		return None;
	}
	let mut Out = vec![*Main];
	Out.extend(More.iter().copied());
	Some((*Main, Out))

}

pub(crate) fn taskbar_layout_of(s: &Settings) -> u8 {
	if s.dock_apps_left {
		2
	} else if s.dock_left_centre {
		1
	} else {
		0
	}
}

pub(crate) fn set_taskbar_layout(s: &mut Settings, v: u8) {

	s.dock_apps_left = v == 2;
	s.dock_left_centre = v == 1;

}

fn taskbar_layout_choices() -> Vec<(u8, String)> {
	vec![
		(0, t!("Başlat solda, uygulamalar ortada").into()),
		(1, t!("Başlat ve arama ortada (Windows 11 gibi)").into()),
		(2, t!("Her şey solda (Windows 10 gibi)").into()),
	]
}

pub(crate) fn scroll_volume_of(s: &Settings) -> u8 {
	if s.dock_scroll_volume_overall {
		2
	} else if s.dock_scroll_volume {
		1
	} else {
		0
	}
}

pub(crate) fn set_scroll_volume(s: &mut Settings, v: u8) {

	s.dock_scroll_volume = v == 1;
	s.dock_scroll_volume_overall = v == 2;

}

fn scroll_volume_choices() -> Vec<(u8, String)> {
	vec![(0, t!("Hiçbir şey").into()), (1, t!("Uygulamanın sesi").into()), (2, t!("Sistemin sesi").into())]
}

fn both_on_line(E: &Entry, s: &Settings) -> Option<String> {

	let (Both, Wins) = match E.field {
		"dock_apps_left" => (s.dock_apps_left && s.dock_left_centre, t!("Her şey solda (Windows 10 gibi)")),
		"dock_scroll_volume" => (s.dock_scroll_volume && s.dock_scroll_volume_overall, t!("Sistemin sesi")),
		_ => (false, ""),
	};
	Both.then(|| t!("Ayar dosyasında iki anahtar da açık: “{x}” geçerli. Bir seçim yapınca düzelir.").replace("{x}", Wins))

}

fn card_preview(E: &Entry) -> Option<fn(&Palette, u8) -> AnyElement> {
	match E.field {
		"dock_backdrop_always" => Some(crate::settings_cards::dock_style_preview),
		"dock_position" => Some(crate::settings_cards::position_preview),
		"dock_apps_left" => Some(crate::settings_cards::taskbar_preview),
		_ => None,
	}
}

fn reveal_delay_choices() -> Vec<(u8, String)> {
	vec![(0, t!("Hemen").into()), (15, "150 ms".into()), (30, "300 ms".into()), (50, "500 ms".into())]
}

fn position_choices() -> Vec<(u8, String)> {
	vec![(0, t!("Altta").into()), (1, t!("Sağda").into())]
}

fn edge_gap_choices() -> Vec<(u8, String)> {
	vec![(0, t!("Kenara bitişik").into()), (2, "2 px".into()), (4, t!("Varsayılan").into()), (8, "8 px".into()), (12, "12 px".into()), (16, "16 px".into())]
}

fn icon_gap_choices() -> Vec<(u8, String)> {
	vec![(4, t!("Dar").into()), (10, t!("Varsayılan").into()), (16, t!("Geniş").into()), (24, t!("Çok geniş").into())]
}

fn radius_choices() -> Vec<(u8, String)> {
	vec![(0, t!("Köşeli").into()), (8, t!("Az yuvarlak").into()), (16, t!("Yuvarlak").into()), (24, t!("Varsayılan").into()), (32, t!("Çok yuvarlak").into())]
}

fn magnify_choices() -> Vec<(DockMagnify, String)> {
	vec![(DockMagnify::Off, t!("Kapalı").into()), (DockMagnify::Highlight, t!("Yalnızca vurgu").into()), (DockMagnify::Subtle, t!("Hafif").into()), (DockMagnify::Full, t!("Tam").into())]
}

fn maximized_backdrop_choices() -> Vec<(DockMaximizedBackdrop, String)> {
	vec![
		(DockMaximizedBackdrop::Off, t!("Kapalı").into()),
		(DockMaximizedBackdrop::MergeBar, t!("Birleşik cam").into()),
		(DockMaximizedBackdrop::Blur, t!("Bulanık (Akrilik)").into()),
		(DockMaximizedBackdrop::Solid, t!("Düz").into()),
	]
}

fn live_control(P: &Palette, s: &Settings, E: &Entry) -> AnyElement {
	match E.control {
		Control::Switch(Get, Set) if E.field == "shell_win_key" => {
			let On = Get(s);
			let Title = E.title;
			crate::settings_view::switch(E.id, P, On, move |Window, Cx| {
				settings::update(Cx, |s| Set(s, !On));
				if !On {
					crate::settings_risky::ask(Title, move |Cx| settings::update(Cx, |s| Set(s, false)), Window, Cx);
				}
			})
		}
		Control::Switch(Get, Set) => {
			sw(E.id, P, Get(s), Set)
		}
		Control::Size(..) | Control::Opacity(..) => inert_control(P, s, E),
		Control::Magnify(Get, Set) => dropdown(E.id, P, Get(s), magnify_choices(), Set),
		Control::MaximizedBackdrop(Get, _) => {
			let Always = s.dock_backdrop_always;
			dropdown_with_disabled(
				E.id,
				P,
				Get(s),
				maximized_backdrop_choices(),
				move |v| !v.allowed_when_always(Always),
				Settings::set_dock_maximized_backdrop,
			)
		}
		Control::Pick(Get, Set, Choices) => {
			dropdown(E.id, P, Get(s), Choices(), Set)
		}
		Control::AppsWhere(Get, Set) => dropdown(E.id, P, Get(s), apps_where_choices(), Set),
		Control::Search(Get, Set) => dropdown(E.id, P, Get(s), search_choices(), Set),
		Control::Color(Get, Set) => color_picker(P, Get(s), Set),
		Control::City(Get, Set) => text_editor(
			E.id,
			P,
			Get(s),
			Set,
			"dock-city-clear",
			t!("Hava durumu şehri"),
			Some(t!("Dock'un sol adasında sıcaklık gösterilir (Open-Meteo). Boş bırakırsanız hava durumu gösterilmez ve ağa hiç istek gitmez.").to_string()),
			t!("Şehir adı, örneğin: Erzincan").to_string(),
			false,
		),
		Control::Apps(Get, Set) => {
			let (ClearId, Example) = if E.id == "dock-fullscreen-ignored-apps" { ("dock-fullscreen-ignored-apps-clear", "FL64.exe, Lightshot.exe") } else { ("dock-ignored-apps-clear", "chrome.exe, Spotify") };
			text_editor(E.id, P, Get(s), Set, ClearId, E.title, None, Example.to_string(), false)
		}
		Control::Calendar(Get, Set) => text_editor(
			E.id,
			P,
			Get(s),
			Set,
			"dock-calendar-clear",
			E.title,
			Some(format!("{}\n\n{}", t!("Google Takvim'de: takvimin ayarları › \"iCal biçimindeki gizli adres\". Outlook ve Apple takvimlerinin yayımlanmış bağlantıları da olur. Etkinlikler yalnızca okunur, oturum açılmaz; adres bu bilgisayarda kalır. Birden fazla takvim için her satıra bir adres yazın; etkinlikler aynı panelde birleştirilir."), t!("Bir takvimin rengini seçmek için adresinden sonra bir boşluk bırakıp rengi yazın, örneğin: #30D158"))),
			"https://calendar.google.com/calendar/ical/…/basic.ics".to_string(),
			true,
		),
		Control::StartIcon(Get, Set) => {
			let Has = !Get(s).trim().is_empty();
			h_flex()
				.gap_2()
				.child(button(E.id, P, t!("Gözat"), move |_, Cx| pick_start_icon(Cx, Set)))
				.children(Has.then(|| button("dock-start-icon-reset", P, t!("Sıfırla"), move |_, Cx| settings::update(Cx, |s| Set(s, String::new())))))
				.into_any_element()
		}
		Control::Program(Get, Set) => {
			let Has = !Get(s).trim().is_empty();
			h_flex()
				.gap_2()
				.child(button(E.id, P, t!("Gözat"), move |_, Cx| pick_program(Cx, Set)))
				.children(Has.then(|| button("dock-program-reset", P, t!("Sıfırla"), move |_, Cx| settings::update(Cx, |s| Set(s, String::new())))))
				.into_any_element()
		}
	}
}

fn color_picker(P: &Palette, Current: &str, Set: fn(&mut Settings, String)) -> AnyElement {

	let Chosen = fw_win::accent::parse_hex(Current);
	let mut Swatches = h_flex().flex_shrink_0().gap_2().items_center();
	for (I, C) in std::iter::once(0xFFFFFF).chain(crate::settings_view::ACCENT_CHOICES).enumerate() {
		Swatches = Swatches.child(
			div()
				.id(("dock-text-color-choice", I))
				.size(px(24.))
				.rounded_full()
				.bg(gpui::rgb(C))
				.border_2()
				.border_color(if Chosen == Some(C) { P.accent } else { P.border })
				.cursor_pointer()
				.on_click(move |_, _, Cx| settings::update(Cx, move |s| Set(s, fw_win::accent::to_hex(C)))),
		);
	}
	let Shown = Current.trim().to_string();
	h_flex()
		.flex_wrap()
		.gap_2()
		.items_center()
		.justify_end()
		.children(Chosen.is_some().then(|| button("dock-text-color-default", P, t!("Varsayılan"), move |_, Cx| settings::update(Cx, move |s| Set(s, String::new())))))
		.child(Swatches)
		.child(button("dock-text-color-own", P, t!("Kendi rengim…"), move |Window, Cx| {
			crate::prompt::show(
				t!("Yazı rengi"),
				Some(t!("Rengi #RRGGBB biçiminde yazın, örneğin #F7630C.").to_string()),
				Some((Shown.clone(), "#FFFFFF".to_string())),
				vec![
					crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |text, _, Cx| {
						let color = crate::settings_view::accent_answer(&text.unwrap_or_default())?;
						settings::update(Cx, move |s| Set(s, color));
						Ok(())
					}),
					crate::prompt::Button::cancel(),
				],
				Window,
				Cx,
			);
		}))
		.into_any_element()

}

fn pick_start_icon(Cx: &mut App, Set: fn(&mut Settings, String)) {

	let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
	let Title = t!("Başlat düğmesi simgesi").to_string();
	let FilterLabel = t!("Simge dosyaları").to_string();
	fw_win::sta::run(move |Owner| {
		use fw_win::dialogs::{Pick, pick};
		let Filters = [(FilterLabel.as_str(), "*.png;*.apng;*.svg;*.ico;*.jpg;*.jpeg;*.webp;*.bmp;*.gif")];
		let r = pick(Owner, &Title, Pick::File { filters: &Filters });
		let _ = Tx.send(r);
	});
	Cx.spawn(async move |Cx| {
		let Ok(Some(Path)) = Rx.await else { return };
		let _ = Cx.update(|Cx| settings::update(Cx, |s| Set(s, Path.display().to_string())));
	})
	.detach();

}

fn pick_program(Cx: &mut App, Set: fn(&mut Settings, String)) {

	let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
	let (Title, Programs) = (t!("Program seçin"), t!("Programlar"));
	fw_win::sta::run(move |Owner| {
		let _ = Tx.send(fw_win::dialogs::pick(Owner, Title, fw_win::dialogs::Pick::File { filters: &[(Programs, "*.exe")] }));
	});
	Cx.spawn(async move |Cx| {
		let Ok(Some(Path)) = Rx.await else { return };
		let _ = Cx.update(|Cx| settings::update(Cx, |s| Set(s, Path.display().to_string())));
	})
	.detach();

}

#[allow(clippy::too_many_arguments)]
fn text_editor(
	Id: &'static str,
	P: &Palette,
	Current: &str,
	Set: fn(&mut Settings, String),
	ClearId: &'static str,
	Title: &'static str,
	Message: Option<String>,
	Hint: String,
	Multiline: bool,
) -> AnyElement {

	let Current = Current.trim().to_string();
	h_flex()
		.gap_2()
		.child(button(Id, P, t!("Değiştir…"), {
			let Current = Current.clone();
			move |Window, Cx| {
				let IsOk = crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |Text, _, Cx| {
					let Text = Text.unwrap_or_default().trim().to_string();
					settings::update(Cx, |s| Set(s, Text));
					Ok(())
				});
				let Buttons = vec![IsOk, crate::prompt::Button::cancel()];
				let Input = Some((Current.clone(), Hint.clone()));
				if Multiline {
					crate::prompt::show_multiline(Title, Message.clone(), Input, Buttons, Window, Cx);
				} else {
					crate::prompt::show(Title, Message.clone(), Input, Buttons, Window, Cx);
				}
			}
		}))
		.children((!Current.is_empty()).then(|| button(ClearId, P, t!("Temizle"), move |_, Cx| settings::update(Cx, |s| Set(s, String::new())))))
		.into_any_element()

}

pub(crate) fn mirror(P: &Palette, s: &Settings, Field: &str) -> Option<(AnyElement, Option<String>)> {

	let E = entries().into_iter().find(|E| E.field == Field)?;
	let State = row_state(&E, s, shell_holds_dock_on());
	let control = if State == RowState::Inert || matches!(E.control, Control::Size(..) | Control::Opacity(..)) { inert_control(P, s, &E) } else { live_control(P, s, &E) };
	Some((dimmed(div().child(control), State).into_any_element(), value_words(&E, s)))

}

pub(crate) fn switch_of(s: &Settings, Field: &str) -> Option<(bool, bool, fn(&mut Settings, bool))> {

	let E = entries().into_iter().find(|E| E.field == Field)?;
	let Control::Switch(Get, Set) = E.control else { return None };
	Some((Get(s), row_state(&E, s, shell_holds_dock_on()) == RowState::Live, Set))

}

fn inert_control(P: &Palette, s: &Settings, E: &Entry) -> AnyElement {

	let Label = |Text: String| inert_value(P, Text);
	match E.control {
		Control::Switch(Get, _) => inert_switch(E.id, P, Get(s)),
		Control::Size(Get, _) => Label(Get(s).percent_text(crate::i18n::is_tr())),
		Control::Opacity(Get, _) => Label(format!("{}%", displayed_opacity_of(s, Get(s)))),
		Control::Magnify(Get, _) => Label(magnify_choices().into_iter().find(|(v, _)| *v == Get(s)).map(|(_, L)| L).unwrap_or_default()),
		Control::MaximizedBackdrop(Get, _) => Label(maximized_backdrop_choices().into_iter().find(|(v, _)| *v == Get(s)).map(|(_, L)| L).unwrap_or_default()),
		Control::Pick(Get, _, Choices) => Label(Choices().into_iter().find(|(v, _)| *v == Get(s)).map(|(_, L)| L).unwrap_or_else(|| Get(s).to_string())),
		Control::AppsWhere(Get, _) => Label(apps_where_choices().into_iter().find(|(v, _)| *v == Get(s)).map(|(_, L)| L).unwrap_or_default()),
		Control::Search(Get, _) => Label(search_choices().into_iter().find(|(v, _)| *v == Get(s)).map(|(_, L)| L).unwrap_or_default()),
		Control::Color(Get, _) => Label(fw_win::accent::parse_hex(Get(s)).map_or_else(|| t!("Varsayılan").to_string(), fw_win::accent::to_hex)),
		Control::City(..) | Control::Apps(..) | Control::Calendar(..) | Control::StartIcon(..) | Control::Program(..) => v_flex().into_any_element(),
	}

}

#[cfg(test)]
pub(crate) fn while_turkish(Body: impl Fn()) {

	for _ in 0..400 {
		if crate::i18n::is_tr() {
			let Result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&Body));
			if crate::i18n::is_tr() {
				if let Err(E) = Result {
					std::panic::resume_unwind(E);
				}
				return;
			}
		}
		std::thread::sleep(std::time::Duration::from_millis(5));
	}
	panic!("the interface language did not settle on Turkish");

}

#[cfg(test)]
mod tests {
	use std::collections::HashSet;

	use super::{Control, Entry, Needs, RowState, Section, apps_where_choices, city_line, entries, group_heading, grouped, intro, magnify_choices, maximized_backdrop_choices, page, reset_entry, row_menu, row_state, search_choices, value_words, while_turkish};
	use crate::settings_spec::{Changes, changed_tip, path_words, reset_label};
	use crate::dock::parts::{self, Part};
	use crate::dock::size_pref::DockSizePref;
	use crate::settings::Settings;
	use crate::theme::Palette;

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
				let OwnCards = ["dock_weather_location", "dock_weather_fahrenheit", "dock_status_order", "dock_status_hidden", "dock_cc_hidden", "dock_app_menu_hidden", "dock_side_same", "dock_side_size", "dock_other_same", "dock_other_size"];
				if Name == "shell_clip_panel" {
					assert!(uses_field(include_str!("settings_view.rs"), Name));
					return None;
				}
				let Ours = (Name.starts_with("dock_") || Name.starts_with("shell_")) && Name != "shell_submenu" && Name != Part::Desktop.field() && !OwnCards.contains(&Name) && Name != "dock_one_switch" && Name != "dock_hide_places";
				(Ours && Rest.contains(':') && !Rest.contains('(')).then(|| Name.to_string())
			})
			.collect()
	}

	#[test]
	fn every_dock_setting_has_one_entry_whatever_page_hosts_it() {

		let OnPage: HashSet<String> = entries().iter().flat_map(|E| super::row_fields(E)).map(str::to_string).collect();
		let InStruct = struct_fields();
		assert!(InStruct.len() >= 12, "the source scan found too little: {InStruct:?}");
		let Missing: Vec<_> = InStruct.difference(&OnPage).collect();
		let Unknown: Vec<_> = OnPage.difference(&InStruct).collect();
		assert!(Missing.is_empty(), "settings with no entry: {Missing:?}");
		assert!(Unknown.is_empty(), "entries for a setting that does not exist: {Unknown:?}");

	}

	#[test]
	fn each_part_has_one_home_and_one_mirror_and_its_default_is_on() {

		use crate::settings_spec::{Page, place_of};
		let D = Settings::default();
		let dock: Vec<&str> = entries().iter().map(|E| E.field).collect();
		let Desktop: Vec<&str> = crate::desktop_page::entries().iter().map(|E| E.field).collect();
		for P in Part::ALL {
			let F = P.field();
			let Homes = dock.iter().filter(|X| **X == F).count() + Desktop.iter().filter(|X| **X == F).count();
			assert_eq!(Homes, 1, "{P:?} has {Homes} homes");
			assert_eq!(super::TAKES_OVER.iter().filter(|X| **X == F).count(), 1, "{P:?} is mirrored once under the Dock switch");
			assert!(P.own_value(&D), "{P:?}: on by default");
			let Want = match P {
				Part::Taskbar => Page::Dock,
				Part::WinKey => Page::DockStart,
				Part::Switcher => Page::DockAltTab,
				Part::TrayHost | Part::VolumeKeys => Page::DockTray,
				Part::Desktop => Page::DockDesktop,
			};
			assert_eq!(place_of(F).and_then(|pl| pl.page), Some(Want), "{P:?} is not on the page of what it replaces");
			let Some((On, _, Set)) = super::switch_of(&Settings { dock_enabled: true, ..D.clone() }, F).or_else(|| crate::desktop_page::switch_of(&D, F).map(|(On, Set)| (On, true, Set))) else { panic!("{P:?} has no switch") };
			assert!(On);
			let mut s = Settings { dock_enabled: true, ..Default::default() };
			Set(&mut s, false);
			assert!(!P.own_value(&s) && !parts::runs(&s, P) && s.dock_enabled, "{P:?}");
		}
		assert_eq!(super::TAKES_OVER.len(), Part::ALL.len());
		let Off = Settings { dock_enabled: true, shell_own_switcher: false, ..Default::default() };
		for E in entries().iter().filter(|E| E.section == Section::AltTab && E.field != "shell_own_switcher") {
			assert_eq!(E.state(&Off), RowState::Inert, "{}", E.field);
			let mut Fixed = Off.clone();
			(E.needs.fix().expect("a Turn on"))(&mut Fixed);
			assert_eq!(E.state(&Fixed), RowState::Live, "{}", E.field);
		}

	}

	#[test]
	fn the_windows_key_row_is_inert_with_windows_start_chosen() {

		let E = entries().into_iter().find(|E| E.field == "shell_win_key").unwrap();
		let Theirs = Settings { dock_enabled: true, dock_own_start: false, ..Default::default() };
		assert_eq!(E.state(&Theirs), RowState::Inert);
		assert_eq!(E.state(&Settings { dock_enabled: true, ..Default::default() }), RowState::Live);
		let mut Fixed = Theirs.clone();
		(E.needs.fix().unwrap())(&mut Fixed);
		assert!(Fixed.dock_own_start);
		let search = entries().into_iter().find(|E| E.field == "dock_win_search").unwrap();
		for Off in [Theirs.clone(), Settings { dock_enabled: true, shell_win_key: false, ..Default::default() }] {
			assert_eq!(search.state(&Off), RowState::Inert);
			let mut Fixed = Off.clone();
			(search.needs.fix().unwrap())(&mut Fixed);
			assert_eq!(search.state(&Fixed), RowState::Live);
			#[cfg(windows)]
			assert!(crate::shell::keylayer::wanted(&Fixed).0, "the key layer takes the Windows key then");
		}
		assert_eq!(search.state(&Settings { dock_enabled: true, ..Default::default() }), RowState::Live);

	}

	#[test]
	fn no_page_but_the_dock_rows_draws_a_dock_setting_or_a_part() {

		let Other = include_str!("settings_view.rs");
		for E in entries() {
			assert!(!uses_field(Other, E.field), "settings_view.rs still uses {}", E.field);
		}
		for P in Part::ALL {
			assert!(!uses_field(Other, P.field()), "settings_view.rs still uses {}", P.field());
			assert!(P == Part::Desktop || !uses_field(include_str!("desktop_page.rs"), P.field()), "desktop_page.rs still uses {}", P.field());
		}

	}

	fn uses_field(Src: &str, Field: &str) -> bool {

		let Needle = format!(".{Field}");
		Src.match_indices(&Needle).any(|(At, _)| !Src[At + Needle.len()..].starts_with(|C: char| C.is_alphanumeric() || C == '_'))

	}

	#[test]
	fn the_field_scan_sees_any_binding_name_and_not_longer_names() {

		assert!(uses_field("let on = s.dock_size;", "dock_size"));
		assert!(uses_field("if settings.dock_size == x {}", "dock_size"));
		assert!(uses_field("st.shell_win_key=true", "shell_win_key"));
		assert!(uses_field("cx.global::<Settings>().dock_reserve.clone()", "dock_reserve"));
		assert!(!uses_field("let on = s.dock_size_extra;", "dock_size"));
		assert!(!uses_field("dock_size without a dot", "dock_size"));
		assert!(!uses_field("s.dock_enabled_x + s.hdock_enabled", "dock_enabled"));

	}

	#[test]
	fn every_entry_is_drawn_on_the_page_it_is_placed_on() {

		use crate::settings_spec::{Page, place_of};
		let PageOf = |Sec: Section| match Sec {
			Section::Dock => Page::Dock,
			Section::Look => Page::DockLook,
			Section::Glass => Page::AppearanceGlass,
			Section::Start => Page::DockStart,
			Section::Apps => Page::DockApps,
			Section::AltTab => Page::DockAltTab,
			Section::HyperTask => Page::AddonHyperTask,
			Section::Keys => Page::ShortcutsGlobal,
			Section::Tray => Page::DockTray,
		};
		for E in entries() {
			assert_eq!(place_of(E.field).and_then(|p| p.page), Some(PageOf(E.section)), "{} is drawn on {:?}", E.field, E.section);
			assert_eq!(crate::settings_nav::drawn_on(PageOf(E.section)), E.section.sub(), "{:?}", E.section);
		}

	}

	#[test]
	fn the_glass_rows_are_the_glass_pages_and_need_what_they_do() {

		use crate::settings_spec::{Page, place_of};
		for E in entries() {
			let Placed = place_of(E.field).and_then(|P| P.page);
			assert_eq!(E.section == Section::Glass, Placed == Some(Page::AppearanceGlass), "{}", E.field);
		}
		assert_eq!(Section::Glass.sub(), crate::settings_nav::Sub::AppearanceGlass);
		let Find = |F: &str| entries().into_iter().find(|E| E.field == F).unwrap();
		let On = Settings { dock_enabled: true, ..Default::default() };
		assert!(!On.dock_adaptive_tone);
		assert_eq!(Find("dock_icon_shadow").state(&On), RowState::Live, "F5: the shadow does not wait for the adaptive tone");
		assert_eq!(Find("dock_adaptive_tone").state(&On), RowState::Live);
		for Solid in [Settings { dock_opaque: true, ..On.clone() }, Settings { dock_performance: true, ..On.clone() }] {
			assert_eq!(Find("dock_adaptive_tone").state(&Solid), RowState::Inert, "no glass, nothing to adapt");
			assert_eq!(Find("dock_icon_shadow").state(&Solid), RowState::Live);
			assert_eq!(Find("dock_opacity").state(&Solid), RowState::Live, "the opacity is the solid Dock's too");
		}

	}

	#[test]
	fn every_section_has_entries_and_follows_the_order() {

		let G = grouped(&entries());
		let Secs: Vec<Section> = G.iter().map(|(s, _)| *s).collect();
		assert_eq!(Secs, Section::ALL.to_vec(), "an empty section would be a heading with nothing under it");
		let Ids = |Sec: Section| G.iter().find(|(s, _)| *s == Sec).map(|(_, v)| v.iter().map(|E| E.field).collect::<Vec<_>>()).unwrap();
		assert_eq!(Ids(Section::Dock), ["dock_enabled", "dock_size", "dock_merge_left", "dock_side_tall", "dock_position", "dock_edge_gap", "dock_all_monitors", "dock_apps_where", "dock_pins_main_only", "dock_places_main_only", "dock_open_on_clicked_monitor", "dock_start_main_only", "dock_autohide", "dock_autohide_windows", "dock_autohide_delay", "dock_autohide_slide", "dock_reveal_delay", "dock_autohide_search", "dock_reserve", "dock_fullscreen_ignored_apps", "shell_hide_taskbar", "shell_taskbar_fully_hidden", "dock_minimize_flight", "dock_gap_menu"]);
		assert_eq!(Ids(Section::Look), ["dock_backdrop_always", "dock_maximized_backdrop", "dock_bar_app_theme", "dock_window_titles", "dock_window_title_size", "dock_backdrop_hide_maximized", "dock_corner_radius", "dock_icon_gap", "dock_labels", "dock_text_color", "dock_magnify", "dock_lively", "dock_animation_speed", "dock_start_grow", "dock_lock_icons", "dock_thin_when_maximized", "dock_keep_thin_on_hover", "dock_thin_when_idle", "dock_compact_when_thin", "dock_middle_low"]);
		assert_eq!(Ids(Section::Glass), ["dock_opaque", "dock_opacity", "dock_adaptive_tone", "dock_icon_shadow", "dock_performance"]);
		assert_eq!(Ids(Section::Start), ["dock_apps_left", "dock_left_centre_space", "dock_own_start", "dock_start_icon", "dock_start_logo_round", "dock_start_app_overview", "dock_start_recommended", "dock_start_size", "dock_power_skip_confirmation", "shell_win_key", "dock_win_search", "dock_leave_digits", "dock_search", "dock_search_hypersearch", "dock_weather_city"]);
		assert_eq!(Ids(Section::Apps), ["dock_hyperisland", "dock_hyperisland_lock_keys", "dock_hyperisland_hide_music_fullscreen", "dock_hover_previews", "dock_preview_size", "dock_preview_near", "dock_preview_middle_close", "dock_middle_click_end_task", "dock_app_menu", "dock_middle_click_close", "dock_attention_bounce", "dock_ignore_attention", "dock_app_badges", "dock_pins_left", "dock_running_divider", "dock_all_desktops", "dock_recent_apps", "dock_hide_recycle_bin", "dock_hide_downloads", "dock_show_task_manager", "dock_task_manager_program", "dock_ignored_apps", "dock_scroll_volume", "dock_scroll_volume_step"]);
		assert_eq!(Ids(Section::AltTab), ["shell_own_switcher", "dock_switcher_hover_selects", "dock_switcher_glass", "dock_switcher_leave_grave"]);
		assert_eq!(Ids(Section::Keys), ["dock_leave_win_shift_s", "dock_leave_win_v"]);
		assert_eq!(Ids(Section::HyperTask), ["dock_hypertask"]);
		assert_eq!(Ids(Section::Tray), ["shell_tray_host", "dock_tray_all_icons", "dock_tray_compact", "dock_tray_two_rows", "dock_own_control_centre", "dock_monitor_brightness", "dock_volume_preview_sound", "dock_volume_mixer", "dock_volume_right_click_menu", "dock_cc_windows_button", "shell_volume_keys", "dock_own_calendar", "dock_calendar_weeks", "dock_calendar_url", "dock_own_notifications", "dock_clock_seconds", "dock_clock_hide_date", "dock_battery_level", "dock_battery_block", "dock_network_speed", "dock_show_desktop", "dock_language_hint"]);

	}

	#[test]
	fn a_row_is_reset_on_the_page_it_is_on() {
		for E in entries() {
			let On: Vec<Section> = Section::ALL.into_iter().filter(|s| crate::settings_reset::fields_on(s.sub()).contains(&E.field)).collect();
			assert!(On.is_empty() || On.contains(&E.section), "{} is on {:?} and is reset on {On:?}", E.field, E.section);
		}
	}

	#[test]
	fn the_group_headings_start_groups_of_the_page() {

		let All = entries();
		let Headed: Vec<&Entry> = All.iter().filter(|E| group_heading(E.field).is_some()).collect();
		assert_eq!(Headed.len(), 15, "a heading for a field that is not on the page is never drawn");
		let mut Titles: Vec<&str> = Headed.iter().filter_map(|E| group_heading(E.field)).collect();
		Titles.sort();
		Titles.dedup();
		assert_eq!(Titles.len(), Headed.len(), "two groups with one heading");
		for Sec in [Section::Look, Section::Apps, Section::Tray] {
			let Rows = &grouped(&All).into_iter().find(|(s, _)| *s == Sec).unwrap().1;
			assert!(group_heading(Rows[0].field).is_some(), "{Sec:?} starts with rows that belong to no group");
		}

	}

	#[test]
	fn each_switch_reads_and_writes_its_own_field_only() {

		let Switches: Vec<Entry> = entries().into_iter().filter(|E| matches!(E.control, Control::Switch(..))).collect();
		assert!(Switches.len() >= 9);
		for (I, E) in Switches.iter().enumerate() {
			let Control::Switch(Get, Set) = E.control else { unreachable!() };
			for start in [false, true] {
				let mut s = Settings::default();
				for O in &Switches {
					if let Control::Switch(_, SetO) = O.control {
						SetO(&mut s, start);
					}
				}
				Set(&mut s, !start);
				for (J, O) in Switches.iter().enumerate() {
					let Control::Switch(GetO, _) = O.control else { unreachable!() };
					assert_eq!(GetO(&s), if I == J { !start } else { start }, "{} was changed through {}", O.field, E.field);
				}
				assert_eq!(Get(&s), !start);
			}
		}

	}

	#[test]
	fn a_switch_shows_the_value_the_default_settings_have() {

		let D = Settings::default();
		let Get = |F: &str| match entries().into_iter().find(|E| E.field == F).unwrap().control {
			Control::Switch(G, _) => G(&D),
			_ => panic!("{F} is not a switch"),
		};
		assert!(!Get("dock_enabled"), "experimental: off until asked for");
		assert!(Get("dock_reserve"));
		assert!(Part::ALL.iter().all(|p| p.own_value(&D)));

	}

	#[test]
	fn everything_but_the_dock_switch_needs_the_dock() {

		let Off = Settings { dock_enabled: false, ..Default::default() };
		let On = Settings { dock_enabled: true, dock_autohide: true, dock_hyperisland: true, dock_apps_left: true, ..Default::default() };
		for E in entries() {
			if E.section == Section::Keys {
				assert!(matches!(E.needs, Needs::AsShell | Needs::AsShellNoHistory), "{}", E.field);
				assert!(!E.needs.reason().is_empty());
				let Want = if super::shell_holds_dock_on() && (E.needs == Needs::AsShell || !On.shell_clip_panel) { RowState::Live } else { RowState::Inert };
				assert_eq!(E.state(&On), Want, "{}", E.field);
				continue;
			}
			if E.field == "dock_enabled" {
				assert_eq!(E.needs, Needs::Nothing);
				assert!(E.needs.met(&Off), "the switch that starts the dock must work while the dock is off");
				assert_eq!(E.state(&Off), RowState::Live);
			} else {
				assert!(matches!(E.needs, Needs::DockOn | Needs::AutoHide | Needs::HyperIsland | Needs::Glass | Needs::Taskbar | Needs::OwnStart | Needs::WinKey | Needs::Switcher | Needs::TrayHost | Needs::StartBeside | Needs::SeparateIslands), "{}", E.field);
				assert!(!E.needs.met(&Off), "{} must not be usable while the dock is off", E.field);
				assert!(E.needs.met(&On));
				assert!(!E.needs.reason().is_empty());
				assert_eq!(E.state(&Off), RowState::Inert, "{}", E.field);
			}
			assert_eq!(E.state(&On), RowState::Live, "{}", E.field);
		}
		assert!(Needs::Nothing.reason().is_empty());
		let Shown = Settings { dock_enabled: true, dock_autohide: false, ..Default::default() };
		for F in ["dock_autohide_windows", "dock_autohide_delay", "dock_autohide_slide", "dock_reveal_delay", "dock_autohide_search"] {
			let E = entries().into_iter().find(|E| E.field == F).unwrap();
			assert_eq!(E.needs, Needs::AutoHide, "{F}");
			assert_eq!(E.state(&Shown), RowState::Inert, "{F} does nothing while the dock never hides");
		}
		assert_eq!(entries().into_iter().find(|E| E.field == "dock_autohide").unwrap().needs, Needs::DockOn);

	}

	#[test]
	fn the_space_beside_start_is_inert_while_start_and_the_apps_are_apart() {

		let E = entries().into_iter().find(|E| E.field == "dock_left_centre_space").unwrap();
		assert_eq!(E.needs, Needs::StartBeside);
		let Layout = entries().into_iter().find(|E| E.field == "dock_apps_left").unwrap();
		let Control::Pick(_, SetLayout, _) = Layout.control else { panic!("the taskbar's layout is a list") };
		let mut s = Settings { dock_enabled: true, ..Default::default() };
		for (Choice, State) in [(0, RowState::Inert), (1, RowState::Live), (2, RowState::Live), (0, RowState::Inert)] {
			SetLayout(&mut s, Choice);
			assert_eq!(E.state(&s), State, "layout {Choice}");
		}
		for Choice in 0..3 {
			let mut Off = Settings { dock_enabled: false, ..Default::default() };
			SetLayout(&mut Off, Choice);
			assert_eq!(E.state(&Off), RowState::Inert, "layout {Choice}");
			assert!(!Needs::DockOn.met(&Off));
		}
		assert!(Needs::StartBeside.fix().is_none());
		assert!(!Needs::StartBeside.reason().is_empty());
		assert_eq!(Settings::default().dock_left_centre_space, fw_win::dock::layout::LEFT_CENTRE_SPACE as u8);

	}

	fn change_once(E: &Entry, s: &mut Settings) {
		match E.control {
			Control::Switch(Get, Set) => Set(s, !Get(s)),
			Control::Size(Get, Set) => Set(s, DockSizePref::at_position((Get(s).position() + 1) % (fw_win::dock::size_live::POSITIONS + 1))),
			Control::Opacity(Get, Set) => Set(s, Some(match Get(s) { Some(v) => (v + 10) % 101, None => 70 })),
			Control::Magnify(Get, Set) => Set(s, magnify_choices().into_iter().map(|(v, _)| v).find(|v| *v != Get(s)).unwrap()),
			Control::MaximizedBackdrop(Get, Set) => Set(s, maximized_backdrop_choices().into_iter().map(|(v, _)| v).find(|v| *v != Get(s)).unwrap()),
			Control::Pick(Get, Set, Choices) => Set(s, Choices().into_iter().map(|(v, _)| v).find(|v| *v != Get(s)).unwrap()),
			Control::AppsWhere(Get, Set) => Set(s, apps_where_choices().into_iter().map(|(v, _)| v).find(|v| *v != Get(s)).unwrap()),
			Control::Search(Get, Set) => Set(s, search_choices().into_iter().map(|(v, _)| v).find(|v| *v != Get(s)).unwrap()),
			Control::Color(Get, Set) => {
				assert_ne!(Get(s), "#FFFFFF");
				Set(s, "#FFFFFF".to_string());
			}
			Control::City(Get, Set) => {
				assert_ne!(Get(s), "Erzincan");
				Set(s, "Erzincan".to_string());
			}
			Control::Apps(Get, Set) => {
				assert_ne!(Get(s), "chrome.exe");
				Set(s, "chrome.exe".to_string());
			}
			Control::Calendar(Get, Set) => {
				assert_ne!(Get(s), "https://example.com/c.ics");
				Set(s, "https://example.com/c.ics".to_string());
			}
			Control::StartIcon(Get, Set) => {
				assert_ne!(Get(s), "custom.png");
				Set(s, "custom.png".to_string());
			}
			Control::Program(Get, Set) => {
				assert_ne!(Get(s), "argus.exe");
				Set(s, "argus.exe".to_string());
			}
		}
	}

	#[test]
	fn every_control_changes_its_own_field_and_no_other() {

		let Before = serde_json::to_value(Settings::default()).unwrap();
		let Before = Before.as_object().unwrap();
		for E in entries() {
			let mut s = Settings::default();
			change_once(&E, &mut s);
			let After = serde_json::to_value(&s).unwrap();
			let After = After.as_object().unwrap();
			let All: HashSet<&String> = Before.keys().chain(After.keys()).collect();
			let Changed: Vec<&String> = All.into_iter().filter(|K| Before.get(*K) != After.get(*K)).collect();
			if E.field == "dock_backdrop_always" {
				let ItsOwn = ["dock_backdrop_always", "dock_maximized_backdrop", "dock_unified", "dock_reserve", "dock_autohide"];
				assert!(!Changed.is_empty() && Changed.iter().all(|K| ItsOwn.contains(&K.as_str())), "the style changed {Changed:?}");
				continue;
			}
			let Own = super::row_fields(&E);
			assert!(!Changed.is_empty() && Changed.iter().all(|K| Own.contains(&K.as_str())), "the control of {} changed {Changed:?}", E.field);
		}

	}

	#[test]
	fn the_merged_choices_read_and_write_their_switches_as_the_dock_does() {

		use super::{both_on_line, scroll_volume_of, set_scroll_volume, set_taskbar_layout, taskbar_layout_of};
		for v in 0..3u8 {
			let mut s = Settings::default();
			set_taskbar_layout(&mut s, v);
			assert_eq!(taskbar_layout_of(&s), v);
			assert!(!(s.dock_apps_left && s.dock_left_centre), "a choice never writes the both-on state");
			let mut s = Settings { dock_scroll_volume_overall: true, ..Default::default() };
			set_scroll_volume(&mut s, v);
			assert_eq!(scroll_volume_of(&s), v);
		}
		let mut s = Settings::default();
		set_taskbar_layout(&mut s, 2);
		assert!(s.dock_apps_left && !s.dock_left_centre, "Windows 10: the apps at the left");
		set_taskbar_layout(&mut s, 1);
		assert!(!s.dock_apps_left && s.dock_left_centre, "Windows 11: Start and search in the middle");
		let Both = Settings { dock_apps_left: true, dock_left_centre: true, ..Default::default() };
		assert_eq!(taskbar_layout_of(&Both), 2, "the apps at the left win, as dock/control.rs hands them over");
		let Loud = Settings { dock_scroll_volume: true, dock_scroll_volume_overall: true, ..Default::default() };
		assert_eq!(scroll_volume_of(&Loud), 2, "the overall volume wins (dock/middle.rs, wheel_target)");
		assert_eq!((taskbar_layout_of(&Settings::default()), scroll_volume_of(&Settings::default())), (0, 1), "the defaults read as before");
		let row = |F: &str| entries().into_iter().find(|E| E.field == F).unwrap();
		assert!(both_on_line(&row("dock_apps_left"), &Both).is_some());
		assert!(both_on_line(&row("dock_scroll_volume"), &Loud).is_some());
		assert!(both_on_line(&row("dock_apps_left"), &Settings::default()).is_none());

	}

	const STYLE_WRITES: [&str; 5] = ["dock_backdrop_always", "dock_maximized_backdrop", "dock_unified", "dock_reserve", "dock_autohide"];

	#[test]
	fn a_changed_setting_marks_its_own_row_and_its_reset_puts_back_only_that_row() {

		let All = entries();
		let Fields = |E: &Entry| row_menu(E, false).fields;
		let Unchanged = Changes::of(&Settings::default());
		assert!(All.iter().all(|E| !Unchanged.any(&Fields(E))), "no row is marked with the default settings");
		for E in &All {
			let mut s = Settings::default();
			change_once(E, &mut s);
			let Marks = Changes::of(&s);
			assert!(Marks.any(&Fields(E)), "{} is changed but its row has no bar", E.field);
			let Style = E.field == "dock_backdrop_always";
			for Other in All.iter().filter(|O| O.field != E.field) {
				let Shared = (Style && STYLE_WRITES.contains(&Other.field)) || (E.field == "dock_maximized_backdrop" && Other.field == "dock_backdrop_always");
				if Shared {
					continue;
				}
				assert!(!Marks.any(&Fields(Other)), "changing {} marks the row of {}", E.field, Other.field);
			}
			let Before = serde_json::to_value(&s).unwrap();
			reset_entry(E, &mut s);
			assert!(!Changes::of(&s).any(&Fields(E)), "the reset of {} leaves it changed", E.field);
			let After = serde_json::to_value(&s).unwrap();
			let (Before, After) = (Before.as_object().unwrap(), After.as_object().unwrap());
			let keys: HashSet<&String> = Before.keys().chain(After.keys()).collect();
			for K in keys.into_iter().filter(|K| Before.get(*K) != After.get(*K)) {
				assert!(super::row_fields(E).contains(&K.as_str()) || Style && STYLE_WRITES.contains(&K.as_str()), "the reset of {} also changed {K}", E.field);
			}
		}

	}

	#[test]
	fn every_field_is_in_the_fields_of_exactly_one_row() {

		let All = entries();
		let mut Count: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
		for E in &All {
			for F in row_menu(E, false).fields {
				*Count.entry(F).or_default() += 1;
			}
		}
		for E in &All {
			assert!(Count.contains_key(E.field), "{} is in no row's fields", E.field);
		}
		for (F, N) in Count {
			let Want = if F == "dock_maximized_backdrop" { 2 } else { 1 };
			assert_eq!(N, Want, "{F} is in the fields of {N} rows");
		}
		let s = Settings { dock_maximized_backdrop: crate::settings::DockMaximizedBackdrop::Blur, ..Default::default() };
		let Rows = super::changed_rows(&s);
		assert_eq!(Rows.len(), 1, "{:?}", Rows.iter().map(|r| r.0).collect::<Vec<_>>());
		assert_eq!(Rows[0].3, ["dock_backdrop_always", "dock_maximized_backdrop", "dock_unified"]);

	}

	#[test]
	fn the_row_menu_names_the_default_and_the_path() {
		while_turkish(|| {
			let All = entries();
			let Find = |F: &str| *All.iter().find(|E| E.field == F).unwrap();
			let Autohide = row_menu(&Find("dock_autohide"), false);
			assert_eq!(Autohide.fields, ["dock_autohide"]);
			assert_eq!(row_menu(&Find("dock_backdrop_always"), false).fields, ["dock_backdrop_always", "dock_maximized_backdrop", "dock_unified"]);
			assert_eq!(Autohide.default.as_deref(), Some("Kapalı"));
			assert_eq!(reset_label(Autohide.default.as_deref()), "Varsayılana döndür (Kapalı)");
			assert_eq!(changed_tip(Autohide.default.as_deref()), "Değiştirildi · varsayılan: Kapalı");
			assert!(Autohide.reset.is_some());
			assert!(row_menu(&Find("dock_enabled"), true).reset.is_none(), "the shell holds the Dock on: no reset turns it off");
			assert!(row_menu(&Find("dock_enabled"), false).reset.is_some());
			assert_eq!(value_words(&Find("dock_backdrop_always"), &Settings::default()).as_deref(), Some("Üç ada"));
			assert_eq!(value_words(&Find("dock_weather_city"), &Settings::default()), None);
			assert_eq!(Autohide.path.first(), Some(&"Ayarlar"));
			assert_eq!(Autohide.path.last(), Some(&Find("dock_autohide").title));
			assert!(path_words(&Autohide.path, false).starts_with("Ayarlar › "));
			let En: HashSet<&str> = crate::i18n_en::EN.iter().map(|(K, _)| *K).collect();
			for E in &All {
				for Part in row_menu(E, false).path {
					assert!(En.contains(Part), "no English for {Part:?} in the path of {}", E.field);
				}
			}
			assert!(path_words(&Autohide.path, true).starts_with("Settings › "));
			assert!(!path_words(&Autohide.path, true).contains("Ayarlar"));
		});
	}

	#[test]
	fn the_path_in_english_is_the_same_from_every_language() {

		use crate::i18n::Lang;
		let Paths = |English: bool| -> Vec<String> { entries().iter().map(|E| path_words(&row_menu(E, false).path, English)).collect() };
		crate::i18n::set(Lang::En);
		let English = Paths(false);
		assert_eq!(Paths(true), English);
		for Path in &English {
			assert!(Path.starts_with("Settings › "), "{Path}");
			assert!(Path.replace(" › ", "").is_ascii(), "a part of {Path:?} is not English");
		}
		for Lang in [Lang::Tr, Lang::from_code("de-DE")] {
			assert_ne!(Lang, Lang::System);
			crate::i18n::set(Lang);
			let Shown = Paths(false);
			assert!(Shown.iter().all(|p| p.starts_with(&format!("{} › ", crate::t!("Ayarlar")))), "{Lang:?}");
			assert_ne!(Shown, English, "{Lang:?} shows its own words");
			assert_eq!(Paths(true), English, "the English path from {Lang:?}");
		}
		crate::i18n::set(Lang::Tr);

	}

	#[test]
	fn the_dock_switch_has_its_texts_and_every_text_has_its_english_pair() {
		while_turkish(|| {
			let En: HashSet<&str> = crate::i18n_en::EN.iter().map(|(K, _)| *K).collect();
			let Has = |Text: &str| En.contains(Text);
			for E in entries() {
				if E.field == "dock_enabled" {
					assert_eq!(E.title, parts::switch_title());
					assert_eq!(E.desc, Some(parts::switch_description()));
				}
				assert!(Has(E.title), "no English for the title of {}", E.field);
				assert!(E.desc.is_none_or(Has), "no English for the description of {}", E.field);
			}
			for Sec in Section::ALL {
				assert!(Has(Sec.title()), "{Sec:?}");
			}
			for Text in [intro(), Needs::DockOn.reason()] {
				assert!(Has(Text), "{Text}");
			}
			for (_, L) in magnify_choices() {
				assert!(Has(&L), "{L}");
			}
			for (_, L) in maximized_backdrop_choices() {
				assert!(Has(&L), "{L}");
			}
			for (_, L) in apps_where_choices() {
				assert!(Has(&L), "{L}");
			}
		});
	}

	#[test]
	fn the_switch_says_what_it_does_in_a_few_short_lines_with_the_old_names_in_them() {
		while_turkish(|| {
			let Desc = entries().into_iter().find(|E| E.field == "dock_enabled").unwrap().desc.unwrap();
			assert!(Desc.lines().count() >= 4);
			for Word in ["Başlat", "arama", "denetim merkezi", "masaüstü", "tepsi simgeleri", "görev çubuğu", "Windows tuşu", "Alt+Tab"] {
				assert!(Desc.contains(Word), "the description lacks `{Word}`");
			}
		});
	}

	#[test]
	fn the_ignored_apps_row_has_a_control_of_its_own_and_not_the_weather_cities() {

		let All = entries();
		let apps = All.iter().find(|E| E.field == "dock_ignored_apps").expect("the ignored apps row");
		assert!(matches!(apps.control, Control::Apps(..)), "the row must not use the weather city's control");
		let City = All.iter().find(|E| E.field == "dock_weather_city").expect("the weather city row");
		assert!(matches!(City.control, Control::City(..)));

	}

	#[test]
	fn the_dock_switch_is_inert_while_foldwick_is_the_shell() {

		let All = entries();
		let dock = All.iter().find(|E| E.field == "dock_enabled").unwrap();
		let Reserve = All.iter().find(|E| E.field == "dock_reserve").unwrap();
		let On = Settings { dock_enabled: true, ..Default::default() };
		assert_eq!(row_state(dock, &On, true), RowState::Inert);
		assert_eq!(row_state(Reserve, &On, true), RowState::Live);
		assert_eq!(row_state(dock, &On, false), RowState::Live);

	}

	#[test]
	fn every_entry_has_texts_and_the_city_line_is_made_from_the_city() {
		while_turkish(|| {
			for E in entries() {
				assert!(!E.title.is_empty(), "{}", E.field);
				assert!(E.desc.is_some_and(|d| !d.is_empty()) || matches!(E.control, Control::City(..) | Control::Apps(..) | Control::Calendar(..)), "{} has no description", E.field);
				assert!(!E.id.is_empty());
			}
			assert!(!intro().is_empty());
			assert_eq!(city_line("  Erzincan ", false), "Erzincan");
			assert_eq!(city_line("Erzincan", true), "Erzincan");
			assert!(!city_line("   ", false).is_empty() && city_line("   ", false) != "   ");
			assert_ne!(city_line("", true), city_line("", false), "the location gives the weather without a city");
		});
	}

	#[test]
	fn the_style_is_its_own_row_and_one_bar_picks_a_backdrop() {

		let All = entries();
		let Style = All.iter().find(|E| E.field == "dock_backdrop_always").expect("the style entry");
		assert!(matches!(Style.control, Control::Pick(..)), "the style is a choice, not a switch inside the backdrop's card");
		let mut s = Settings { dock_autohide: true, ..Default::default() };
		if let Control::Pick(Get, Set, _) = Style.control {
			assert_eq!(Get(&s), 0);
			Set(&mut s, 2);
			assert_eq!(Get(&s), 2);
			assert!(s.dock_backdrop_always);
			assert_eq!(s.dock_maximized_backdrop, crate::settings::DockMaximizedBackdrop::MergeBar);
			assert!(s.dock_autohide);
			assert!(s.dock_reserve);
			Set(&mut s, 0);
			assert_eq!(Get(&s), 0);
			assert!(!s.dock_backdrop_always);
			assert!(!s.dock_maximized_backdrop.is_on());
			s.dock_maximized_backdrop = crate::settings::DockMaximizedBackdrop::Solid;
			assert_eq!(Get(&s), 1);
			Set(&mut s, 1);
			assert_eq!((s.dock_backdrop_always, s.dock_maximized_backdrop), (false, crate::settings::DockMaximizedBackdrop::Solid));
			s.dock_backdrop_always = true;
			s.dock_maximized_backdrop = crate::settings::DockMaximizedBackdrop::Solid;
			Set(&mut s, 3);
			assert_eq!(Get(&s), 3);
			assert!(s.dock_unified);
			assert!(!s.dock_backdrop_always);
			assert_eq!(s.dock_maximized_backdrop, crate::settings::DockMaximizedBackdrop::Off);
			Set(&mut s, 2);
			assert_eq!(Get(&s), 2);
			assert!(!s.dock_unified);
			assert!(s.dock_backdrop_always);
		}
		let P = Palette::light();
		let s = Settings { dock_enabled: true, ..Default::default() };
		let DockPages = |E: &Entry| !matches!(E.section, Section::HyperTask | Section::Keys);
		let Sections = grouped(&All).iter().filter(|(Sec, Rows)| !matches!(Sec, Section::HyperTask | Section::Keys) && group_heading(Rows[0].field).is_none()).count() + All.iter().filter(|E| group_heading(E.field).is_some()).count();
		let All: Vec<Entry> = All.into_iter().filter(DockPages).collect();
		let Extras = 2 + crate::dock::weather_card::cards(&P, &s).len() + 3 + 1;
		let Ungrouped = 1 + Sections + All.len() + Extras;
		assert_eq!(page(&P, &s, None, None, None).len(), Ungrouped, "every entry is a row of its own: the style is no longer drawn inside the backdrop's card");
		let Off = Settings { dock_enabled: false, ..Default::default() };
		let OffExtras = 2 + crate::dock::weather_card::cards(&P, &Off).len() + 3 + 1;
		assert_eq!(page(&P, &Off, None, None, None).len(), 1 + Sections + All.len() + OffExtras);

	}
}
