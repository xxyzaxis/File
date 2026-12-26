use std::path::PathBuf;

use fw_ui::input::{InputEvent, InputState};
use fw_ui::scrollbar::{Scrollbar, ScrollbarMode};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::actions::*;
use crate::theme::{self, Palette};

struct Cmd {
	label: &'static str,
	source: &'static str,
	keys: &'static str,
	icon: L,
	action: fn() -> Box<dyn Action>,
}

macro_rules! cmd {
	($label:expr, $keys:expr, $icon:expr, $act:expr) => {
		Cmd { label: crate::i18n::t($label), source: $label, keys: $keys, icon: $icon, action: || Box::new($act) }
	};
}

fn offered(mut Cmds: Vec<Cmd>, Terminal: bool) -> Vec<Cmd> {

	if !Terminal {
		let Ours = [crate::i18n::t("Terminalde aç"), crate::i18n::t("Terminalde yönetici olarak aç")];
		Cmds.retain(|c| !Ours.contains(&c.label));
	}
	if cfg!(target_os = "linux") {
		let Admin = crate::i18n::t("Terminalde yönetici olarak aç");
		Cmds.retain(|c| c.label != Admin);
	}
	Cmds

}

fn commands() -> Vec<Cmd> {
	vec![
		cmd!("Yeni sekme", "Ctrl+T", L::Plus, NewTab),
		cmd!("Yeni pencere", "Ctrl+N", L::AppWindow, NewWindow),
		cmd!("Sekmeyi kapat", "Ctrl+W", L::X, CloseTab),
		cmd!("Sonraki sekme", "Ctrl+Tab", L::ChevronRight, NextTab),
		cmd!("Önceki sekme", "Ctrl+Shift+Tab", L::ChevronLeft, PrevTab),
		cmd!("Son kullanım sırasına göre sonraki sekme", "", L::ChevronRight, NextRecentTab),
		cmd!("Son kullanım sırasına göre önceki sekme", "", L::ChevronLeft, PrevRecentTab),
		cmd!("Sekmeyi çoğalt", "Ctrl+Shift+K", L::Copy, DuplicateTab),
		cmd!("Diğer sekmeleri kapat", "", L::X, CloseOtherTabs),
		cmd!("Tüm sekmeleri kapat", "", L::X, CloseAllTabs),
		cmd!("Sağdaki sekmeleri kapat", "", L::X, CloseTabsToRight),
		cmd!("Soldaki sekmeleri kapat", "", L::X, CloseTabsToLeft),
		cmd!("Kapatılan sekmeyi yeniden aç", "Ctrl+Shift+T", L::RotateCcw, ReopenClosedTab),
		cmd!("Yeni klasör", "Ctrl+Shift+N", L::FolderPlus, NewFolder),
		cmd!("Yeni metin belgesi", "", L::FilePlus, NewTextFile),
		cmd!("Bağlantıdan indir…", "", L::Download, DownloadFromLink),
		cmd!("Yenile", "F5", L::RotateCw, Refresh),
		cmd!("Ağ sürücüsüne bağlan…", "", L::Network, MapNetworkDrive),
		cmd!("foldwick'i yeniden başlat", "Ctrl+Alt+Shift+R", L::RotateCw, RestartApp),
		cmd!("Oturumu kaydet…", "", L::Save, SaveSession),
		cmd!("Ağ sürücüsü bağlantısını kes…", "", L::Network, DisconnectNetworkDrive),
		cmd!("Geri", "Alt+←", L::ArrowLeft, GoBack),
		cmd!("İleri", "Alt+→", L::ArrowRight, GoForward),
		cmd!("Üst klasör", "Alt+↑", L::ArrowUp, GoUp),
		cmd!("Ana sayfa", "Alt+Home", L::House, GoHome),
		cmd!("Ayarlar", "Ctrl+,", L::Settings, GoSettings),
		cmd!("Geri dönüşüm kutusu", "", L::Trash, GoRecycleBin),
		cmd!("Adres çubuğuna git", "Ctrl+L", L::TextCursorInput, FocusAddress),
		cmd!("Ara", "Ctrl+F", L::Search, FocusSearch),
		cmd!("Bu klasörü filtrele", "Ctrl+Shift+F", L::ListFilter, ToggleFilter),
		cmd!("Gizli öğeleri göster/gizle", "Ctrl+H", L::Eye, ToggleHidden),
		cmd!("Detay görünümü", "Ctrl+Shift+1", L::List, ViewDetails),
		cmd!("Izgara görünümü", "Ctrl+Shift+2", L::LayoutGrid, ViewGrid),
		cmd!("Sütun görünümü", "Ctrl+Shift+3", L::Columns3, ViewColumns),
		cmd!("Kart görünümü", "Ctrl+Shift+4", L::LayoutList, ViewCards),
		cmd!("Liste görünümü", "Ctrl+Shift+5", L::TextAlignJustify, ViewList),
		cmd!("Fotoğraf görünümü", "Ctrl+Shift+6", L::Images, ViewPhotos),
		cmd!("Simgeleri büyüt", "Ctrl+=", L::ZoomIn, ZoomIn),
		cmd!("Rafa ekle", "Ctrl+Shift+S", L::Inbox, AddToShelf),
		cmd!("Rafı göster/gizle", "", L::Inbox, ToggleShelf),
		cmd!("Yer imleri çubuğunu göster/gizle", "", L::Bookmark, ToggleBookmarksBar),
		cmd!("Tam ekran", "F11", L::Maximize, ToggleFullscreen),
		cmd!("Her zaman üstte", "", L::Pin, ToggleAlwaysOnTop),
		cmd!("Kompakt görünüm", "", L::PictureInPicture2, ToggleCompactOverlay),
		cmd!("Tek tıklama ile açmayı değiştir", "", L::MousePointer, ToggleSingleClick),
		cmd!("Klasör takma adına git", "@", L::AtSign, GoToFolderAlias),
		cmd!("Geçmiş klasörlerde ara", "Ctrl+P", L::Clock, SearchFolderHistory),
		cmd!("Sekmelerde ara", "Ctrl+Shift+A", L::PanelTop, SearchTabs),
		cmd!("Quick jump", "Ctrl+G", L::FolderOpen, QuickJump),
		cmd!("Sağa döndür", "", L::RotateCwSquare, RotateRight),
		cmd!("Sola döndür", "", L::RotateCcwSquare, RotateLeft),
		cmd!("Simgeleri küçült", "Ctrl+-", L::ZoomOut, ZoomOut),
		cmd!("Ada göre sırala, A'dan Z'ye", "", L::ArrowUpDown, SortNameAToZ),
		cmd!("Ada göre sırala, Z'den A'ya", "", L::ArrowUpDown, SortNameZToA),
		cmd!("Değiştirme tarihine göre sırala, en yeni önce", "", L::ArrowUpDown, SortModifiedNewestFirst),
		cmd!("Değiştirme tarihine göre sırala, en eski önce", "", L::ArrowUpDown, SortModifiedOldestFirst),
		cmd!("Oluşturma tarihine göre sırala, en yeni önce", "", L::ArrowUpDown, SortCreatedNewestFirst),
		cmd!("Oluşturma tarihine göre sırala, en eski önce", "", L::ArrowUpDown, SortCreatedOldestFirst),
		cmd!("Türe göre sırala, A'dan Z'ye", "", L::ArrowUpDown, SortTypeAToZ),
		cmd!("Türe göre sırala, Z'den A'ya", "", L::ArrowUpDown, SortTypeZToA),
		cmd!("Boyuta göre sırala, en büyük önce", "", L::ArrowUpDown, SortSizeLargestFirst),
		cmd!("Boyuta göre sırala, en küçük önce", "", L::ArrowUpDown, SortSizeSmallestFirst),
		cmd!("Çift panel aç/kapat", "Ctrl+Shift+D", L::Columns2, ToggleDualPane),
		cmd!("Panel değiştir", "F6", L::ArrowLeftRight, SwitchPane),
		cmd!("Panelleri karşılaştır", "Shift+F2", L::GitCompareArrows, ComparePanes),
		cmd!("Sol panelin sürücüsünü seç", "Alt+F1", L::HardDrive, DrivePickerLeft),
		cmd!("Sağ panelin sürücüsünü seç", "Alt+F2", L::HardDrive, DrivePickerRight),
		cmd!("Panellerin içeriklerini de karşılaştır", "", L::FileDiff, CompareContents),
		cmd!("Alt klasörleri de karşılaştır aç/kapat", "", L::FolderTree, CompareSubfolders),
		cmd!("Farklı olanları seç", "", L::ListChecks, SelectCompareDifferences),
		cmd!("Bölmeyi yan yana böl", "", L::Columns2, SplitPaneSideBySide),
		cmd!("Bölmeyi üst üste böl", "", L::Rows2, SplitPaneStacked),
		cmd!("Etkin bölmeyi kapat", "Ctrl+Shift+W", L::X, CloseActivePane),
		cmd!("Klasörü diğer panelde göster", "", L::Columns2, ShowInOtherPane),
		cmd!("Önizleme paneli", "Alt+P", L::PanelRight, TogglePreview),
		cmd!("Kenar çubuğu", "Ctrl+B", L::PanelLeft, ToggleSidebar),
		cmd!("Terminalde aç", "Ctrl+Shift+`", L::SquareTerminal, OpenTerminal),
		cmd!("Terminalde yönetici olarak aç", "", L::ShieldCheck, OpenTerminalAdmin),
		cmd!("Düzenleyicide aç", "", L::Code, OpenInIde),
		cmd!("Metin düzenleyicide düzenle", "F4", L::FilePen, EditFiles),
		cmd!("Klasörü düzenle", "", L::WandSparkles, OrganizeFolder),
		cmd!("Açık / koyu tema", "Ctrl+Alt+T", L::SunMoon, ToggleTheme),
		cmd!("Yeni pencerede aç", "Ctrl+Alt+Enter", L::AppWindow, OpenInNewWindow),
		cmd!("Yeni sekmede aç", "Shift+Enter", L::SquarePlus, OpenSelectedInNewTab),
		cmd!("Tümünü seç", "Ctrl+A", L::SquareCheck, SelectAll),
		cmd!("Seçimi tersine çevir", "", L::ArrowLeftRight, InvertSelection),
		cmd!("Tüm grupları daralt / genişlet", "Ctrl+Shift+G", L::ChevronsDownUp, ToggleAllGroups),
		cmd!("Öğeyi seç/bırak", "Ctrl+Space", L::SquareCheck, ToggleSelection),
		cmd!("Kopyala", "Ctrl+C", L::Copy, CopyItems),
		cmd!("Kes", "Ctrl+X", L::Scissors, CutItems),
		cmd!("Yapıştır", "Ctrl+V", L::ClipboardPaste, PasteItems),
		cmd!("Seçili klasöre yapıştır", "Ctrl+Shift+V", L::ClipboardPaste, PasteIntoSelected),
		cmd!("Kısayol olarak yapıştır", "", L::Link, PasteShortcut),
		cmd!("Geri dönüşüm kutusuna taşı", "Del", L::Trash, DeleteItems),
		cmd!("Kalıcı olarak sil", "Shift+Del", L::TrashOff, DeletePermanently),
		cmd!("Yeniden adlandır", "F2", L::Pencil, RenameItem),
		cmd!("Çoğalt", "Ctrl+Alt+D", L::CopyPlus, DuplicateItems),
		cmd!("Diğer panele kopyala", "Shift+F5", L::CopyPlus, CopyToOtherPane),
		cmd!("Diğer panele taşı", "Shift+F6", L::MoveRight, MoveToOtherPane),
		cmd!("Geri al", "Ctrl+Z", L::Undo2, Undo),
		cmd!("Yolu kopyala", "Ctrl+Shift+C", L::Link, CopyPath),
		cmd!("Adı kopyala", "", L::ClipboardCopy, CopyName),
		cmd!("Adı uzantısız kopyala", "", L::TextCursorInput, CopyNameWithoutExtension),
		cmd!("Birlikte aç…", "", L::AppWindow, OpenWith),
		cmd!("Özellikler", "Alt+Enter", L::Info, Properties),
		cmd!("Sağ tık menüsü", "Shift+F10", L::Menu, ShowContextMenu),
	]
}

pub fn shortcut_entries() -> Vec<(&'static str, &'static str, String)> {
	commands()
		.into_iter()
		.map(|c| {
			let Name = (c.action)().name().rsplit("::").next().unwrap_or_default().to_string();
			(c.label, c.keys, Name)
		})
		.collect()
}

pub fn english_name(action: &str) -> &'static str {

	static NAMES: std::sync::LazyLock<std::collections::HashMap<String, &'static str>> = std::sync::LazyLock::new(|| {
		let English: std::collections::HashMap<_, _> = fw_i18n::i18n_en::EN.iter().copied().collect();
		commands()
			.into_iter()
			.map(|c| ((c.action)().name().rsplit("::").next().unwrap_or_default().to_string(), English.get(c.source).copied().unwrap_or("")))
			.collect()
	});
	NAMES.get(action).copied().unwrap_or("")

}

pub enum PaletteEvent {
	Dismiss,
	Run(Box<dyn Action>),
	Navigate(PathBuf),
	Tab { closed: bool, id: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabEntry {
	pub label: String,
	pub detail: String,
	pub closed: bool,
	pub id: usize,
}

impl EventEmitter<PaletteEvent> for CommandPalette {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaletteMode {
	Commands { with_folders: bool },
	Folders,
	Tabs,
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
	Cmd(usize),
	Folder(PathBuf),
	Tab(usize),
}

const VISIBLE: usize = 12;

pub struct CommandPalette {
	input: Entity<InputState>,
	mode: PaletteMode,
	cmds: Vec<Cmd>,
	folders: Vec<crate::folder_history::Visit>,
	tabs: Vec<TabEntry>,
	filtered: Vec<Row>,
	path: Option<PathBuf>,
	selected: usize,
	scroll: ScrollHandle,
	_sub: Subscription,
}

fn listed(Mode: PaletteMode, Matching: usize) -> usize {
	if Mode == PaletteMode::Tabs { Matching } else { Matching.min(VISIBLE) }
}

pub(crate) fn score(Label: &str, Q: &str) -> Option<i32> {

	if Q.is_empty() {
		return Some(0);
	}
	let L = Label.to_lowercase();
	if let Some(I) = L.find(Q) {
		return Some(100 - I as i32);
	}
	let mut It = L.chars();
	let mut Gaps = 0;
	for Qc in Q.chars() {
		let mut Found = false;
		for c in It.by_ref() {
			if c == Qc {
				Found = true;
				break;
			}
			Gaps += 1;
		}
		if !Found {
			return None;
		}
	}
	Some(50 - Gaps)

}

fn as_path(Q: &str) -> Option<PathBuf> {

	let t = Q.trim().trim_matches('"');
	let Looks = t.len() >= 2 && (t.as_bytes()[1] == b':' || t.starts_with("\\\\") || t.starts_with('%'));
	Looks.then(|| PathBuf::from(t))

}

fn tab_score(Label: &str, Detail: &str, Q: &str) -> Option<i32> {

	let One = |w: &str| score(Label, w).map(|s| s + 10).into_iter().chain(score(Detail, w)).max();
	if !Q.contains(char::is_whitespace) {
		return One(Q);
	}
	Q.split_whitespace().map(One).sum::<Option<i32>>()

}

fn filter_tabs(Tabs: &[TabEntry], Q: &str) -> Vec<Row> {

	let mut By: Vec<(i32, usize)> = Tabs
		.iter()
		.enumerate()
		.filter_map(|(I, t)| {
			let s = tab_score(&t.label, &t.detail, Q)?;
			Some((s - if t.closed { 1 } else { 0 }, I))
		})
		.collect();
	By.sort_by(|A, B| B.0.cmp(&A.0).then(A.1.cmp(&B.1)));
	By.into_iter().map(|(_, I)| Row::Tab(I)).collect()

}

fn filter(Mode: PaletteMode, Cmds: &[Cmd], Folders: &[crate::folder_history::Visit], Query: &str) -> Vec<Row> {

	let Q = Query.trim().to_lowercase();
	let Cmds = if matches!(Mode, PaletteMode::Folders | PaletteMode::Tabs) { &[][..] } else { Cmds };
	let mut ByCmd: Vec<(i32, usize)> = Cmds.iter().enumerate().filter_map(|(I, c)| score(c.label, &Q).map(|s| (s, I))).collect();
	ByCmd.sort_by(|A, B| B.0.cmp(&A.0).then(A.1.cmp(&B.1)));
	let ByFolder: Vec<(i32, PathBuf)> = match Mode {
		PaletteMode::Commands { with_folders: true } if !Q.is_empty() => {
			crate::folder_history::rank(Folders, &Q).into_iter().take(5usize).map(|(s, v)| (s, v.path.clone())).collect()
		}
		PaletteMode::Commands { .. } => Vec::new(),
		PaletteMode::Folders => crate::folder_history::rank(Folders, &Q).into_iter().map(|(s, v)| (s, v.path.clone())).collect(),
		PaletteMode::Tabs => Vec::new(),
	};
	let mut Out = Vec::with_capacity(ByCmd.len() + ByFolder.len());
	let (mut c, mut F) = (ByCmd.into_iter().peekable(), ByFolder.into_iter().peekable());
	loop {
		let TakeCmd = match (c.peek(), F.peek()) {
			(Some(A), Some(B)) => A.0 >= B.0,
			(Some(_), None) => true,
			(None, Some(_)) => false,
			(None, None) => break,
		};
		if TakeCmd {
			Out.extend(c.next().map(|(_, I)| Row::Cmd(I)));
		} else {
			Out.extend(F.next().map(|(_, p)| Row::Folder(p)));
		}
	}
	Out

}

impl CommandPalette {
	pub fn new(Mode: PaletteMode, Folders: Vec<crate::folder_history::Visit>, Tabs: Vec<TabEntry>, Terminal: bool, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Hint = match Mode {
			PaletteMode::Commands { .. } => crate::t!("Komut ara veya yol yaz…"),
			PaletteMode::Folders => crate::t!("Geçmiş klasörlerde ara…"),
			PaletteMode::Tabs => crate::t!("Sekmelerde ara…"),
		};
		let Input = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(Hint));
		let Sub = Cx.subscribe_in(&Input, Window, |This, _, Ev: &InputEvent, _, Cx| match Ev {
			InputEvent::Change => This.refilter(Cx),
			InputEvent::PressEnter { .. } => This.run_selected(Cx),
			_ => {}
		});
		Input.update(Cx, |s, Cx| s.focus(Window, Cx));
		let Cmds = if matches!(Mode, PaletteMode::Folders | PaletteMode::Tabs) { Vec::new() } else { offered(commands(), Terminal) };
		let mut This = Self { input: Input, mode: Mode, cmds: Cmds, folders: Folders, tabs: Tabs, filtered: Vec::new(), path: None, selected: 0, scroll: ScrollHandle::new(), _sub: Sub };
		This.refilter(Cx);
		This

	}

	fn refilter(&mut self, Cx: &mut Context<Self>) {

		let Raw = self.input.read(Cx).value().to_string();
		self.path = as_path(&Raw).filter(|_| self.mode != PaletteMode::Tabs).map(|_| PathBuf::from(Raw.trim().trim_matches('"')));
		self.filtered = if self.mode == PaletteMode::Tabs { filter_tabs(&self.tabs, &Raw.trim().to_lowercase()) } else { filter(self.mode, &self.cmds, &self.folders, &Raw) };
		self.selected = 0;
		self.scroll.set_offset(point(px(0.), px(0.)));
		Cx.notify();

	}

	fn rows(&self) -> usize {
		listed(self.mode, self.filtered.len()) + usize::from(self.path.is_some())
	}

	fn run_selected(&mut self, Cx: &mut Context<Self>) {

		let mut Ix = self.selected;
		if let Some(p) = &self.path {
			if Ix == 0 {
				Cx.emit(PaletteEvent::Navigate(p.clone()));
				return;
			}
			Ix -= 1;
		}
		match self.filtered.get(Ix) {
			Some(Row::Cmd(Ci)) => Cx.emit(PaletteEvent::Run((self.cmds[*Ci].action)())),
			Some(Row::Folder(p)) => Cx.emit(PaletteEvent::Navigate(p.clone())),
			Some(Row::Tab(Ti)) => {
				let t = &self.tabs[*Ti];
				Cx.emit(PaletteEvent::Tab { closed: t.closed, id: t.id })
			}
			None => {}
		}

	}

	fn row(&self, Ix: usize, icon: L, Label: String, Keys: SharedString, p: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Sel = Ix == self.selected;
		h_flex()
			.id(("pal", Ix))
			.h(px(34.0f32))
			.flex_shrink_0()
			.px_3()
			.gap_3()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.text_sm()
			.when(Sel, |D| D.bg(p.selection))
			.when(!Sel, |D| D.hover(|s| s.bg(p.hover)))
			.child(Icon::new(icon).size(icon::MD).text_color(if Sel { p.accent } else { p.text_secondary }))
			.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Label))
			.when(!Keys.is_empty(), |D| {
				D.child(
					div()
						.max_w(px(320.))
						.min_w_0()
						.overflow_hidden()
						.text_ellipsis()
						.whitespace_nowrap()
						.text_xs()
						.text_color(p.text_tertiary)
						.child(Keys),
				)
			})
			.on_click(Cx.listener(move |This, _, _, Cx| {
				This.selected = Ix;
				This.run_selected(Cx);
			}))
			.into_any_element()

	}
}

impl Render for CommandPalette {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let p = Palette::for_window(Window);
		let mut List = v_flex()
			.id("palette-list")
			.gap(px(2.0f32))
			.max_h(px(VISIBLE as f32 * 34.0f32 + (VISIBLE - 1) as f32 * 2.0f32))
			.overflow_y_scroll()
			.track_scroll(&self.scroll);
		let mut Ix = 0;
		if let Some(Path) = self.path.clone() {
			List = List.child(self.row(Ix, L::FolderOpen, format!("{} {}", crate::t!("Git:"), Path.display()), "Enter".into(), &p, Cx));
			Ix += 1;
		}
		let Visible: Vec<Row> = self.filtered.iter().take(listed(self.mode, self.filtered.len())).cloned().collect();
		let Scrolls = Visible.len() > VISIBLE;
		for r in Visible {
			let (icon, Label, Keys): (L, String, SharedString) = match r {
				Row::Cmd(Ci) => {
					let c = &self.cmds[Ci];
					(c.icon, c.label.to_string(), c.keys.into())
				}
				Row::Folder(Path) => (
					L::Folder,
					fw_core::history::display_name(&Path),
					Path.to_string_lossy().into_owned().into(),
				),
				Row::Tab(Ti) => {
					let t = &self.tabs[Ti];
					let Detail = if t.closed { format!("{} · {}", crate::t!("Kapatıldı"), t.detail) } else { t.detail.clone() };
					(if t.closed { L::RotateCcw } else { L::PanelTop }, t.label.clone(), Detail.into())
				}
			};
			List = List.child(self.row(Ix, icon, Label, Keys, &p, Cx));
			Ix += 1;
		}
		div()
			.id("palette-scrim")
			.absolute()
			.top_0()
			.left_0()
			.size_full()
			.bg(hsla(0., 0., 0., 0.25))
			.occlude()
			.on_mouse_down(MouseButton::Left, Cx.listener(|_, _, _, Cx| Cx.emit(PaletteEvent::Dismiss)))
			.child(
				v_flex()
					.id("palette")
					.absolute()
					.top(px(72.))
					.left(relative(0.5))
					.ml(px(-290.))
					.w(px(580.))
					.p_2()
					.gap_2()
					.rounded(theme::RADIUS)
					.bg(p.card_bg)
					.border_1()
					.border_color(p.border)
					.shadow_lg()
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.capture_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
						let n = This.rows();
						match Ev.keystroke.key.as_str() {
							"down" if n > 0 => {
								This.selected = (This.selected + 1) % n;
								This.scroll.scroll_to_item(This.selected);
								Cx.stop_propagation();
								Cx.notify();
							}
							"up" if n > 0 => {
								This.selected = (This.selected + n - 1) % n;
								This.scroll.scroll_to_item(This.selected);
								Cx.stop_propagation();
								Cx.notify();
							}
							"escape" => {
								Cx.stop_propagation();
								Cx.emit(PaletteEvent::Dismiss);
							}
							_ => {}
						}
					}))
					.child(crate::text_menu::palette_input(&self.input, &p, if self.mode == PaletteMode::Folders { L::Clock } else { L::Command }))
					.child(div().relative().child(List).when(Scrolls, |D| {
						D.child(Scrollbar::vertical("palette-scrollbar", &self.scroll, ScrollbarMode::Always))
					}))
					.when(self.rows() == 0, |D| {
						let none = match self.mode {
							PaletteMode::Commands { .. } => crate::t!("Eşleşen komut yok"),
							PaletteMode::Folders if self.folders.is_empty() => crate::t!("Henüz gezilen klasör yok"),
							PaletteMode::Folders => crate::t!("Eşleşen klasör yok"),
							PaletteMode::Tabs => crate::t!("Eşleşen sekme yok"),
						};
						D.child(div().p_3().text_sm().text_color(p.text_secondary).child(none))
					}),
			)

	}
}

#[cfg(test)]
mod tests {
	use super::{PaletteMode, Row, as_path, commands, filter, offered, score, tab_score};

	#[test]
	fn the_tab_search_lists_every_tab() {

		use super::{VISIBLE, listed};
		assert_eq!(listed(PaletteMode::Tabs, 40), 40);
		assert_eq!(listed(PaletteMode::Tabs, 3), 3);
		assert_eq!(listed(PaletteMode::Folders, 40), VISIBLE);
		assert_eq!(listed(PaletteMode::Commands { with_folders: true }, 40), VISIBLE);

	}

	#[test]
	fn the_tab_search_finds_a_tab_by_its_name_or_place_open_ones_first() {

		use super::{TabEntry, filter_tabs};
		let t = |Label: &str, Detail: &str, Closed: bool, Id: usize| TabEntry { label: Label.into(), detail: Detail.into(), closed: Closed, id: Id };
		let Tabs = vec![t("Downloads", "C:/Users/u/Downloads", false, 0), t("Projects", "D:/Work/Projects", false, 1), t("Downloads", "E:/Old/Downloads", true, 0)];
		assert_eq!(filter_tabs(&Tabs, ""), vec![Row::Tab(0), Row::Tab(1), Row::Tab(2)], "all, open ones first");
		assert_eq!(filter_tabs(&Tabs, "down"), vec![Row::Tab(0), Row::Tab(2)], "the open one before the closed one of the same name");
		assert_eq!(filter_tabs(&Tabs, "work"), vec![Row::Tab(1)], "by its place too");
		assert!(filter_tabs(&Tabs, "zzz").is_empty());

	}
	use crate::folder_history::Visit;
	use std::path::PathBuf;

	fn visits() -> Vec<Visit> {
		[r"D:\Projeler\foldwick", r"C:\Users\me\Downloads", r"C:\Windows"]
			.iter()
			.enumerate()
			.map(|(I, p)| Visit { path: PathBuf::from(p), last_ms: 10 - I as i64, count: 1 })
			.collect()
	}

	fn folders(Rows: &[Row]) -> Vec<String> {
		Rows.iter().filter_map(|r| if let Row::Folder(p) = r { Some(p.to_string_lossy().into_owned()) } else { None }).collect()
	}

	#[test]
	fn the_terminal_commands_are_offered_only_where_a_terminal_can_start() {

		let All = commands().len();
		assert_eq!(offered(commands(), true).len(), All - usize::from(cfg!(target_os = "linux")));
		let Without = offered(commands(), false);
		assert_eq!(Without.len(), All - 2);
		for Key in ["Terminalde aç", "Terminalde yönetici olarak aç"] {
			assert!(Without.iter().all(|c| c.label != crate::i18n::t(Key)));
		}

	}

	#[test]
	fn folders_join_the_commands_only_once_typed_and_only_when_allowed() {

		let (Cmds, v) = (commands(), visits());
		let On = PaletteMode::Commands { with_folders: true };
		assert!(folders(&filter(On, &Cmds, &v, "")).is_empty(), "nothing typed: the commands as before");
		assert_eq!(folders(&filter(On, &Cmds, &v, "downl")), [r"C:\Users\me\Downloads"]);
		assert!(folders(&filter(PaletteMode::Commands { with_folders: false }, &Cmds, &v, "downl")).is_empty());

	}

	#[test]
	fn folder_mode_lists_past_folders_only_most_recent_first() {

		let (Cmds, v) = (commands(), visits());
		let All = filter(PaletteMode::Folders, &Cmds, &v, "");
		assert_eq!(folders(&All), [r"D:\Projeler\foldwick", r"C:\Users\me\Downloads", r"C:\Windows"]);
		assert_eq!(All.len(), 3, "no commands");
		assert_eq!(folders(&filter(PaletteMode::Folders, &Cmds, &v, "foldw")), [r"D:\Projeler\foldwick"]);

	}

	#[test]
	fn a_tab_is_found_by_several_words_in_any_order() {

		let Path = r"D:\foldwick\Hello World";
		assert!(tab_score("Hello World", Path, "llo rld dwi").is_some());
		assert!(tab_score("Hello World", Path, "dwi llo").is_some(), "any order");
		assert!(tab_score("Hello World", Path, "llo xyz").is_none(), "every word must match");
		assert_eq!(tab_score("Downloads", r"C:\Users\me\Downloads", "down"), Some(score("Downloads", "down").unwrap() + 10), "one word as before");

	}

	#[test]
	fn fuzzy() {

		assert!(score("Yeni klasör", "klas").unwrap() > score("Yeni klasör", "ykl").unwrap());
		assert!(score("Yeni klasör", "xyz").is_none());
		assert_eq!(as_path(r"C:\Windows"), Some(PathBuf::from(r"C:\Windows")));
		assert!(as_path("yeni").is_none());

	}
}
