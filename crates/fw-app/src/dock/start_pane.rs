use fw_win::dock::startpane::{self as pane, Act, Facts, Kind};

use super::*;
use fw_ui::tokens::icon;
use crate::dock::jump_source::{self, JumpApp};

const REST: Duration = Duration::from_millis(90);

#[derive(Default)]
pub(super) struct Detail {
	pub key: String,
	pub loaded: bool,
	pub program: Option<PathBuf>,
	pub can_pin_dock: bool,
	pub pinned_dock: bool,
	pub company: Option<String>,
	pub version: Option<String>,
	pub jump_app: Option<JumpApp>,
	pub jump: Vec<jump_source::Section>,
	pub size: Option<u64>,
	pub modified_ms: Option<i64>,
}

#[derive(Default)]
struct Read {
	program: Option<PathBuf>,
	can_pin_dock: bool,
	pinned_dock: bool,
	company: Option<String>,
	version: Option<String>,
	jump_app: Option<JumpApp>,
	jump: Vec<jump_source::Section>,
	size: Option<u64>,
	modified_ms: Option<i64>,
}

fn is_program(P: &std::path::Path) -> bool {
	P.extension().is_some_and(|E| E.eq_ignore_ascii_case("exe")) && P.is_file()
}

fn read(entry: &Entry) -> Read {
	match entry {
		Entry::Item(Item { target: Target::App { id: Id, name: Name }, .. }) => {
			let App = AppEntry { id: Id.clone(), name: Name.clone() };
			let Program = startapps::location(&App);
			let Exe = Program.clone().filter(|P| is_program(P));
			let Info = Exe.as_deref().and_then(fw_win::pe::info);
			let (CanPinDock, PinnedDock) = crate::dock::own_pins::start_app_dock_state(&App);
			let JumpApp = JumpApp { key: Id.to_lowercase(), name: Name.clone(), pinned: true, aumid: Some(Id.clone()), exe: Exe };
			let Jump = jump_source::sections(&JumpApp);
			Read {
				program: Program,
				can_pin_dock: CanPinDock,
				pinned_dock: PinnedDock,
				company: Info.as_ref().and_then(|I| I.company.clone()).filter(|S| !S.trim().is_empty()),
				version: Info.and_then(|I| I.product_version.or(I.version)).filter(|S| !S.trim().is_empty()),
				jump_app: Some(JumpApp),
				jump: Jump,
				..Default::default()
			}
		}
		Entry::Item(Item { target: Target::Path { path: Path, dir: Dir }, .. }) => {
			let Meta = std::fs::metadata(Path).ok();
			let ModifiedMs = Meta.as_ref().and_then(|M| M.modified().ok()).and_then(|T| T.duration_since(std::time::UNIX_EPOCH).ok()).map(|D| D.as_millis() as i64);
			let Info = (!Dir && is_program(Path)).then(|| fw_win::pe::info(Path)).flatten();
			Read {
				size: Meta.filter(|_| !Dir).map(|M| M.len()),
				modified_ms: ModifiedMs,
				company: Info.as_ref().and_then(|I| I.company.clone()).filter(|S| !S.trim().is_empty()),
				version: Info.and_then(|I| I.product_version.or(I.version)).filter(|S| !S.trim().is_empty()),
				..Default::default()
			}
		}
		_ => Read::default(),
	}
}

pub(super) fn kind_of(entry: &Entry) -> Kind {
	match entry {
		Entry::StartMain => Kind::StartMain,
		Entry::Item(item) => match &item.target {
			Target::App { .. } => Kind::App,
			Target::Path { dir: true, .. } => Kind::Folder,
			Target::Path { path: Path, .. } if Path.extension().is_some_and(|E| pane::is_program_ext(&E.to_string_lossy().to_lowercase())) => Kind::Program,
			Target::Path { .. } => Kind::File,
			Target::Url { .. } => Kind::Link,
			Target::Web { .. } => Kind::Web,
			Target::RecycleBin => Kind::Folder,
			Target::Setting { .. } => Kind::Setting,
			Target::Calc { .. } => Kind::Answer,
		},
	}
}

fn face(act: Act, kind: Kind) -> (L, &'static str) {
	match act {
		Act::Open => match kind {
			Kind::Web => (L::Search, t!("Webde ara")),
			Kind::StartMain => (L::Play, t!("Başlat")),
			Kind::Answer => (L::Copy, t!("Panoya kopyala")),
			_ => (L::SquareArrowOutUpRight, t!("Aç")),
		},
		Act::Admin => (L::ShieldCheck, t!("Yönetici olarak çalıştır")),
		Act::Location => (L::FolderOpen, t!("Dosya konumunu aç")),
		Act::PinStart => (L::Pin, t!("Başlat'a sabitle")),
		Act::UnpinStart => (L::PinOff, t!("Başlat'tan kaldır")),
		Act::PinDock => (L::Pin, t!("Dock'a sabitle")),
		Act::UnpinDock => (L::PinOff, t!("Dock'tan kaldır")),
		Act::Uninstall => (L::Trash, t!("Uygulamayı kaldır…")),
		Act::OpenWith => (L::AppWindow, t!("Birlikte aç…")),
		Act::CopyPath => (L::Copy, t!("Yolu kopyala")),
		Act::CopyLink => (L::Link, t!("Bağlantıyı kopyala")),
	}
}

fn web_engine_name(Engine: crate::settings::WebSearch) -> &'static str {

	use crate::settings::WebSearch;
	match Engine {
		WebSearch::Google => "Google",
		WebSearch::Bing => "Bing",
		WebSearch::DuckDuckGo => "DuckDuckGo",
		WebSearch::Brave => "Brave Search",
		WebSearch::Yandex => "Yandex",
	}

}

#[derive(Clone)]
enum PaneRow {
	Act(Act),
	Jump(jump_source::Action),
}

impl StartView {
	fn sync_detail(&mut self, Cx: &mut Context<Self>) {

		let entry = self.entries.get(self.sel_ix).cloned();
		let Key = entry.as_ref().map(Entry::key).unwrap_or_default();
		if Key == self.detail.key {
			return;
		}
		self.detail = Detail { key: Key.clone(), ..Default::default() };
		self.pane_cursor = None;
		self._detail = None;
		let Some(entry) = entry else { return };
		if !matches!(kind_of(&entry), Kind::App | Kind::Program | Kind::File | Kind::Folder) {
			self.detail.loaded = true;
			return;
		}
		self._detail = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(REST).await;
			let Got = Cx.background_executor().spawn(async move { read(&entry) }).await;
			let _ = This.update(Cx, |Me, Cx| {
				if Me.detail.key != Key {
					return;
				}
				Me.detail = Detail { key: Key, loaded: true, program: Got.program, can_pin_dock: Got.can_pin_dock, pinned_dock: Got.pinned_dock, company: Got.company, version: Got.version, jump_app: Got.jump_app, jump: Got.jump, size: Got.size, modified_ms: Got.modified_ms };
				Cx.notify();
			});
		}));

	}

	fn pane_facts(&self, entry: &Entry) -> Facts {
		match entry {
			Entry::Item(Item { target: Target::App { id: Id, .. }, .. }) => Facts {
				has_program: !self.detail.loaded || self.detail.program.is_some(),
				pinned_start: self.pins.is_pinned(Id),
				pinned_dock: self.detail.pinned_dock,
				no_dock_pin: self.detail.loaded && !self.detail.can_pin_dock,
				..Default::default()
			},
			Entry::Item(Item { target: Target::Path { path: Path, .. }, .. }) => {
				let ByName = matches!(kind_of(entry), Kind::Program);
				match startpins::app_for_path(Path, ByName, &self.apps) {
					Some(I) => Facts { pinned_start: self.pins.is_pinned(&self.apps[I].id), pin_start: true, ..Default::default() },
					None => Facts::default(),
				}
			}
			_ => Facts::default(),
		}
	}

	fn pane_jump(&self) -> Vec<(Option<String>, jump_source::Entry)> {

		let Tasks = t!("Görevler");
		let TasksFrom = self.detail.jump.iter().position(|S| S.title.as_deref() == Some(Tasks));
		let Sections: Vec<&jump_source::Section> = pane::jump_order(self.detail.jump.len(), TasksFrom).into_iter().map(|I| &self.detail.jump[I]).collect();
		let Lens: Vec<usize> = Sections.iter().map(|S| S.entries.len()).collect();
		let mut Out = Vec::new();
		for (Section, Take) in Sections.into_iter().zip(pane::jump_shown(&Lens, pane::JUMP_MAX)) {
			for (I, E) in Section.entries.iter().take(Take).enumerate() {
				Out.push((if I == 0 { Section.title.clone() } else { None }, E.clone()));
			}
		}
		Out

	}

	fn pane_rows(&self) -> Vec<PaneRow> {

		let Some(entry) = self.entries.get(self.sel_ix) else { return Vec::new() };
		let mut Rows: Vec<PaneRow> = pane::actions(kind_of(entry), self.pane_facts(entry)).into_iter().map(PaneRow::Act).collect();
		Rows.extend(self.pane_jump().into_iter().map(|(_, E)| PaneRow::Jump(E.action)));
		Rows

	}

	pub(super) fn pane_key(&mut self, Key: &str, M: Modifiers, InField: bool, Cx: &mut Context<Self>) -> bool {
		match self.pane_cursor {
			None => match Key {
				"tab" if !M.shift && InField && !self.pane_rows().is_empty() => {
					self.pane_cursor = Some(0);
					Cx.notify();
					true
				}
				"enter" if pane::enter_act(M.control, M.shift) == Act::Admin => {
					self.pane_do(Act::Admin, Cx);
					true
				}
				_ => false,
			},
			Some(At) => match Key {
				"up" | "down" => {
					self.pane_cursor = Some(pane::step(At, Key == "up", self.pane_rows().len()));
					Cx.notify();
					true
				}
				"enter" => {
					let Rows = self.pane_rows();
					match Rows.get(At.min(Rows.len().saturating_sub(1))).cloned() {
						Some(PaneRow::Act(act)) => self.pane_do(act, Cx),
						Some(PaneRow::Jump(action)) => self.pane_run_jump(action, Cx),
						None => {}
					}
					true
				}
				"escape" | "left" => {
					self.pane_cursor = None;
					Cx.notify();
					true
				}
				"tab" => {
					self.pane_cursor = None;
					Cx.notify();
					M.shift
				}
				_ => false,
			},
		}
	}

	pub(super) fn pane_do(&mut self, act: Act, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let Some(entry) = self.entries.get(self.sel_ix).cloned() else { return };
		if !pane::actions(kind_of(&entry), self.pane_facts(&entry)).contains(&act) {
			return;
		}
		let App = match &entry {
			Entry::Item(Item { target: Target::App { id: Id, name: Name }, .. }) => Some(AppEntry { id: Id.clone(), name: Name.clone() }),
			_ => None,
		};
		let Path = match &entry {
			Entry::Item(Item { target: Target::Path { path: Path, .. }, .. }) => Some(Path.clone()),
			_ => None,
		};
		match act {
			Act::Open => self.activate(How::Open, Cx),
			Act::Location => self.activate(How::ShowInFolder, Cx),
			Act::Admin => {
				if let Some(App) = App {
					self.launch_app_as_admin(App, Cx);
				} else if let Some(Path) = Path {
					self.run_then_close(crate::shellless::start_failure_text, move || startapps::launch_file_as_admin(&Path), Cx);
				}
			}
			Act::PinStart | Act::UnpinStart => {
				if let Some(App) = App {
					self.toggle_pin(&App, Cx);
				} else if let Some(Path) = Path {
					let ByName = matches!(kind_of(&entry), Kind::Program);
					if let Some(I) = startpins::app_for_path(&Path, ByName, &self.apps) {
						let App = self.apps[I].clone();
						self.toggle_pin(&App, Cx);
					}
				}
			}
			Act::PinDock => {
				if let Some(App) = App {
					let Id = App.id.clone();
					let This = Cx.entity().downgrade();
					crate::dock::own_pins::pin_start_app_then(App, Cx, move |Pinned, Cx| {
						if !Pinned {
							return;
						}
						let _ = This.update(Cx, |Me, Cx| {
							if let Some(Entry::Item(Item { target: Target::App { id: Sel, .. }, .. })) = Me.entries.get(Me.sel_ix)
								&& Sel.eq_ignore_ascii_case(&Id)
							{
								Me.detail.pinned_dock = true;
							}
							Me.say(t!("Dock'a sabitlendi"), Cx);
							Cx.notify();
						});
					});
				}
			}
			Act::UnpinDock => {
				if let Some(App) = App {
					crate::dock::own_pins::unpin_start_app(App, Cx);
					self.detail.pinned_dock = false;
				}
			}
			Act::Uninstall => {
				crate::dock::panel_parts::open_uri("ms-settings:appsfeatures");
				self.finish(Cx);
			}
			Act::OpenWith => {
				if let Some(Path) = Path {
					Self::let_it_come_forward();
					std::thread::spawn(move || {
						crate::dock::panel_parts::open_now("start: the open-with dialog could not be shown", move || fw_win::shell::open_with(&Path));
					});
					self.finish(Cx);
				}
			}
			Act::CopyPath => {
				if let Some(Path) = Path {
					Cx.write_to_clipboard(ClipboardItem::new_string(Path.display().to_string()));
					self.say(t!("Yol kopyalandı"), Cx);
				}
			}
			Act::CopyLink => {
				if let Entry::Item(Item { target: Target::Url { url: Url }, .. }) = &entry {
					Cx.write_to_clipboard(ClipboardItem::new_string(Url.clone()));
					self.say(t!("Bağlantı kopyalandı"), Cx);
				}
			}
		}
		Cx.notify();

	}

	fn pane_run_jump(&mut self, action: jump_source::Action, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let Some(App) = self.detail.jump_app.clone() else { return };
		self.run_then_close(crate::shellless::start_failure_text, move || jump_source::run(&App, &action), Cx);

	}

	fn pane_head(&mut self, entry: &Entry, Pal: Palette, Cx: &mut Context<Self>) -> (SharedString, AnyElement, Option<String>) {

		let Secondary = Pal.text_secondary().hsla();
		let Glyph = |Icon: L| {
			div().size(px(pane::ICON)).rounded(px(14.)).bg(Pal.placeholder_fill().hsla()).flex().items_center().justify_center().child(Icon::new(Icon).size(px(26.)).text_color(Secondary)).into_any_element()
		};
		match entry {
			Entry::StartMain => (
				t!("Dosyaları aramak için foldwick'i arka planda başlat").into(),
				Glyph(L::HardDrive),
				Some(t!("Dosya dizini ana uygulamada tutulur; 10 dakika aranmazsa kendiliğinden kapanır").to_string()),
			),
			Entry::Item(item) => match &item.target {
				Target::App { id: Id, name: Name } => {
					let Picture = self.app_picture(&AppEntry { id: Id.clone(), name: Name.clone() }, pane::ICON, Pal, Cx);
					let mut Sub = vec![t!("Uygulama").to_string()];
					Sub.extend(self.detail.company.clone());
					Sub.extend(self.detail.version.clone());
					(item.title.clone().into(), Picture, Some(Sub.join(" · ")))
				}
				Target::Path { path: Path, dir: Dir } => {
					let Picture = self.picture(format!("file:{}", Path.to_string_lossy().to_lowercase()), IconSource::File(Path.clone()), &item.title, pane::ICON, Pal, Cx);
					let Ext = Path.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
					let mut Sub = vec![crate::icons::type_label_of(*Dir, &Ext)];
					Sub.extend(self.detail.company.clone());
					Sub.extend(self.detail.version.clone());
					(item.title.clone().into(), Picture, Some(Sub.join(" · ")))
				}
				Target::Url { url: Url } => (item.title.clone().into(), Glyph(L::Globe), Some(Url.clone())),
				Target::Web { query: Query } => (
					format!("\u{201c}{Query}\u{201d} {}", t!("için webde ara")).into(),
					Glyph(L::Search),
					Some(web_engine_name(Cx.global::<Settings>().web_search).to_string()),
				),
				Target::RecycleBin => (item.title.clone().into(), Glyph(L::Trash), (!item.detail.is_empty()).then(|| item.detail.clone())),
				Target::Calc { .. } => (item.title.clone().into(), Glyph(L::Copy), Some(self.query.trim().to_string())),
				Target::Setting { .. } => (item.title.clone().into(), Glyph(L::Settings), (!item.detail.is_empty()).then(|| item.detail.clone())),
			},
		}

	}

	fn pane_info(&self, entry: &Entry) -> Vec<(&'static str, String)> {

		let Entry::Item(Item { target: Target::Path { path: Path, dir: Dir }, .. }) = entry else { return Vec::new() };
		let Pending = |V: Option<String>| V.unwrap_or_else(|| "\u{2013}".to_string());
		let mut Rows = vec![(t!("Konum"), Path.parent().map(|p| p.display().to_string()).unwrap_or_default())];
		if !Dir {
			Rows.push((t!("Boyut"), Pending(self.detail.size.map(fw_core::format::size))));
		}
		Rows.push((t!("Değiştirme tarihi"), Pending(self.detail.modified_ms.map(fw_core::format::datetime))));
		Rows

	}

	pub(super) fn render_pane(&mut self, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>) -> AnyElement {

		self.sync_detail(Cx);
		let Some(entry) = self.entries.get(self.sel_ix).cloned() else { return div().into_any_element() };
		let kind = kind_of(&entry);
		let (Secondary, Hover, Sep, SelFill) = (Pal.text_secondary().hsla(), Pal.hover_fill().hsla(), Pal.separator().hsla(), Theme.selection);
		let (Title, Picture, Sub) = self.pane_head(&entry, Pal, Cx);
		let Acts = pane::actions(kind, self.pane_facts(&entry));
		let Cursor = self.pane_cursor;

		let mut Col = v_flex().w_full().px(px(14.)).pt(px(20.)).pb(px(12.));
		Col = Col.child(
			v_flex()
				.items_center()
				.gap(px(4.))
				.pb(px(14.))
				.child(div().size(px(pane::ICON)).mb(px(6.)).flex().items_center().justify_center().child(Picture))
				.child(div().w_full().px(px(6.)).text_center().text_base().font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(Title))
				.when_some(Sub, |D, S| D.child(div().w_full().px(px(6.)).text_center().text_xs().text_color(Secondary).line_clamp(3).child(S))),
		);
		let Info = self.pane_info(&entry);
		if !Info.is_empty() {
			let mut Block = v_flex().w_full().px(px(10.)).pb(px(10.)).gap(px(3.));
			for (Label, Value) in Info {
				Block = Block.child(
					h_flex()
						.w_full()
						.gap(px(8.))
						.items_start()
						.text_xs()
						.child(div().w(px(104.)).flex_shrink_0().text_color(Secondary).child(Label))
						.child(div().flex_1().min_w_0().line_clamp(2).child(Value)),
				);
			}
			Col = Col.child(Block);
		}
		for (I, act) in Acts.iter().copied().enumerate() {
			if pane::starts_group(&Acts, I) {
				Col = Col.child(div().mx(px(10.)).my(px(5.)).h(px(1.)).bg(Sep));
			}
			let (Icon, Label) = face(act, kind);
			let On = Cursor == Some(I);
			Col = Col.child(
				h_flex()
					.id(("start-pane-act", I))
					.h(px(pane::ROW_H))
					.px(px(10.))
					.gap(px(10.))
					.items_center()
					.rounded(px(8.))
					.cursor_pointer()
					.when(On, |D| D.bg(SelFill))
					.when(!On && I == 0, |D| D.bg(Hover))
					.when(!On, |D| D.hover(move |S| S.bg(SelFill)))
					.child(Icon::new(Icon).size(icon::MD).text_color(if I == 0 { Pal.text().hsla() } else { Secondary }))
					.child(div().flex_1().min_w_0().text_sm().truncate().when(I == 0, |D| D.font_weight(FontWeight::MEDIUM)).child(Label))
					.when_some(pane::shortcut(act), |D, Keys| D.child(div().flex_shrink_0().text_xs().text_color(Secondary).child(Keys)))
					.on_click(Cx.listener(move |This, _: &ClickEvent, _, Cx| This.pane_do(act, Cx))),
			);
		}
		let mut Row = Acts.len();
		for (Heading, E) in self.pane_jump() {
			if let Some(H) = Heading {
				Col = Col.child(div().px(px(10.)).pt(px(14.)).pb(px(4.)).text_xs().text_color(Secondary).child(H));
			}
			let On = Cursor == Some(Row);
			let Picture = match &E.icon {
				Some(Src) => self.picture(format!("jump:{}", E.action.0.to_lowercase()), Src.clone(), &E.title, 18.0, Pal, Cx),
				None => Icon::new(L::File).size(icon::MD).text_color(Secondary).into_any_element(),
			};
			let action = E.action.clone();
			Col = Col.child(
				h_flex()
					.id(("start-pane-jump", Row))
					.h(px(pane::ROW_H - 2.0))
					.px(px(10.))
					.gap(px(10.))
					.items_center()
					.rounded(px(8.))
					.cursor_pointer()
					.when(On, |D| D.bg(SelFill))
					.when(!On, |D| D.hover(move |S| S.bg(Hover)))
					.child(div().size(px(18.)).flex_shrink_0().flex().items_center().justify_center().child(Picture))
					.child(div().flex_1().min_w_0().text_sm().truncate().child(E.title.clone()))
					.on_click(Cx.listener(move |This, _: &ClickEvent, _, Cx| This.pane_run_jump(action.clone(), Cx))),
			);
			Row += 1;
		}
		div().id("start-pane").size_full().overflow_y_scroll().child(Col).into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{Entry, Item, Kind, Section, Target, face, kind_of, pane};
	use std::path::PathBuf;

	fn item(Target: Target) -> Entry {
		Entry::Item(Item { target: Target, title: "x".into(), detail: String::new(), section: Section::Apps, score: 0 })
	}

	#[test]
	fn every_result_has_its_kind() {

		assert_eq!(kind_of(&item(Target::App { id: "a".into(), name: "A".into() })), Kind::App);
		assert_eq!(kind_of(&item(Target::Path { path: PathBuf::from(r"C:\x\y.txt"), dir: false })), Kind::File);
		assert_eq!(kind_of(&item(Target::Path { path: PathBuf::from(r"C:\Windows\System32\CMD.EXE"), dir: false })), Kind::Program);
		assert_eq!(kind_of(&item(Target::Path { path: PathBuf::from(r"C:\x\tool.exe"), dir: true })), Kind::Folder, "a folder named like a program");
		assert_eq!(kind_of(&item(Target::Path { path: PathBuf::from(r"C:\x"), dir: true })), Kind::Folder);
		assert_eq!(kind_of(&item(Target::Url { url: "https://example.com".into() })), Kind::Link);
		assert_eq!(kind_of(&item(Target::Web { query: "q".into() })), Kind::Web);
		assert_eq!(kind_of(&item(Target::Setting { launch: "ms-settings:display".into(), name: "Ekran".into() })), Kind::Setting);
		assert_eq!(kind_of(&Entry::StartMain), Kind::StartMain);

	}

	#[test]
	fn the_actions_of_a_kind_can_be_told_apart() {
		crate::dock_page::while_turkish(|| {
			for kind in [Kind::App, Kind::Program, Kind::File, Kind::Folder, Kind::Link, Kind::Web, Kind::Setting, Kind::Answer, Kind::StartMain] {
				for F in [pane::Facts::default(), pane::Facts { has_program: true, pinned_start: true, pinned_dock: true, no_dock_pin: false, pin_start: true }] {
					let Acts = pane::actions(kind, F);
					let Labels: std::collections::HashSet<&str> = Acts.iter().map(|A| face(*A, kind).1).collect();
					assert_eq!(Labels.len(), Acts.len(), "{kind:?}");
					assert!(Labels.iter().all(|l| !l.trim().is_empty()));
				}
			}
			assert_ne!(face(pane::Act::Open, Kind::Web).1, face(pane::Act::Open, Kind::App).1);
			assert_ne!(face(pane::Act::Open, Kind::StartMain).1, face(pane::Act::Open, Kind::App).1);
		});
	}
}
