use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_core::format;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::duplicates::{Dup, DupScan, Outcome, Phase};

use crate::disk_usage::{DiskEvent, DiskUsageView};
use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::t;
use crate::theme::{self, Palette};

fn unchanged_after_confirmation(
	Ticked: Vec<(PathBuf, u64, u64, u64)>,
	Unchanged: impl Fn(&Path, u64, u64) -> bool,
) -> (Vec<(PathBuf, u64, u64, u64)>, usize) {

	let (Same, Changed): (Vec<_>, Vec<_>) = Ticked
		.into_iter()
		.partition(|(P, Size, Modified, _)| Unchanged(P, *Size, *Modified));
	(Same, Changed.len())

}

enum State {
	Idle,
	Searching { scan: DupScan, folder: PathBuf, started: Instant },
	Done { folder: PathBuf, out: Outcome },
}

#[derive(Clone, Copy)]
enum Row {
	Head(usize),
	File(usize, usize),
}

pub struct DupesView {
	parent: WeakEntity<DiskUsageView>,
	state: State,
	ticks: Vec<Vec<bool>>,
	rows: Vec<Row>,
	scroll: UniformListScrollHandle,
	note: Option<String>,
	checking: bool,
	moved: bool,
	_poll: Option<Task<()>>,
}

impl EventEmitter<DiskEvent> for DupesView {}

impl DupesView {
	pub fn new(Parent: WeakEntity<DiskUsageView>) -> Self {
		Self { parent: Parent, state: State::Idle, ticks: Vec::new(), rows: Vec::new(), scroll: UniformListScrollHandle::new(), note: None, checking: false, moved: false, _poll: None }
	}

	fn min_bytes(Cx: &App) -> u64 {
		Cx.global::<crate::settings::Settings>().duplicates_min_mb as u64 * 1024 * 1024
	}

	fn start(&mut self, Cx: &mut Context<Self>) {

		let Some((Tree, Under, Folder)) = self.parent.upgrade().and_then(|P| P.read(Cx).search_target()) else { return };
		self.state = State::Searching { scan: DupScan::start(Tree, Under, Self::min_bytes(Cx)), folder: Folder, started: Instant::now() };
		self.note = None;
		self.moved = false;
		self.ticks.clear();
		self.rows.clear();
		self._poll = Some(Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(Duration::from_millis(100)).await;
				let Ok(Done) = This.update(Cx, |V, Cx| {
					let State::Searching { scan: Scan, folder: Folder, .. } = &V.state else { return true };
					let Some(Out) = Scan.take() else {
						Cx.notify();
						return false;
					};
					let Folder = Folder.clone();
					if Out.cancelled {
						V.state = State::Idle;
						V.note = Some(t!("Arama durduruldu.").to_string());
					} else {
						V.ticks = Out.groups.iter().map(|G| spare_system(&G.files, keep_newest(&G.files))).collect();
						V.state = State::Done { folder: Folder, out: Out };
						V.rebuild_rows();
					}
					Cx.notify();
					true
				}) else {
					return;
				};
				if Done {
					return;
				}
			}
		}));
		Cx.notify();

	}

	fn cancel(&mut self, Cx: &mut Context<Self>) {

		if let State::Searching { scan: Scan, .. } = &self.state {
			Scan.cancel();
		}
		Cx.notify();

	}

	fn rebuild_rows(&mut self) {

		self.rows.clear();
		if let State::Done { out: Out, .. } = &self.state {
			for (Gi, G) in Out.groups.iter().enumerate() {
				self.rows.push(Row::Head(Gi));
				self.rows.extend((0..G.files.len()).map(|Fi| Row::File(Gi, Fi)));
			}
		}

	}

	fn outcome(&self) -> Option<&Outcome> {
		match &self.state {
			State::Done { out: Out, .. } => Some(Out),
			_ => None,
		}
	}

	fn toggle(&mut self, Gi: usize, Fi: usize, Cx: &mut Context<Self>) {

		let Some(T) = self.ticks.get_mut(Gi) else { return };
		if T[Fi] {
			T[Fi] = false;
		} else if may_tick(T, Fi) {
			T[Fi] = true;
		} else {
			self.note = Some(t!("Her dosyanın bir kopyası kalır: sonuncusu işaretlenemez.").to_string());
		}
		Cx.notify();

	}

	fn keep_all(&mut self, Newest: bool, Cx: &mut Context<Self>) {
		if let State::Done { out: Out, .. } = &self.state {
			self.ticks = Out
				.groups
				.iter()
				.map(|G| spare_system(&G.files, if Newest { keep_newest(&G.files) } else { keep_oldest(&G.files) }))
				.collect();
			self.note = None;
			Cx.notify();
		}
	}

	fn keep_in_folder(&mut self, Folder: &Path, Cx: &mut Context<Self>) {
		if let State::Done { out: Out, .. } = &self.state {
			for (G, T) in Out.groups.iter().zip(self.ticks.iter_mut()) {
				if let Some(K) = keep_in(&G.files, Folder) {
					*T = spare_system(&G.files, K);
				}
			}
			self.note = None;
			Cx.notify();
		}
	}

	fn ticked(&self) -> Vec<(PathBuf, u64, u64, u64)> {

		let Some(Out) = self.outcome() else { return Vec::new() };
		Out.groups
			.iter()
			.zip(&self.ticks)
			.flat_map(|(G, T)| {
				G.files.iter().zip(T).filter(|(_, On)| **On).map(move |(D, _)| (D.path.clone(), G.size, D.modified, if D.links.is_empty() { G.size } else { 0 }))
			})
			.collect()

	}

	fn recycle(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Ticked = self.ticked();
		if Ticked.is_empty() || self.checking {
			return;
		}
		self.checking = true;
		self.note = None;
		Cx.notify();
		let Window = Window.window_handle();
		Cx.spawn(async move |This, Cx| {
			let Checked = Cx
				.background_spawn(async move {
					let (Same, Changed) = unchanged_after_confirmation(Ticked, fw_win::duplicates::unchanged);
					let Paths: Vec<PathBuf> = Same.iter().map(|(P, ..)| P.clone()).collect();
					let Bytes: u64 = Same.iter().map(|(.., Frees)| Frees).sum();
					let NoBin = Paths.iter().any(|P| fw_win::localized::is_network(P)) || fw_win::fastrecycle::bin_refuses_any(&Paths);
					(Same, Paths, Bytes, Changed, NoBin)
				})
				.await;
			let _ = This.update(Cx, |V, Cx| {
				V.checking = false;
				let (Same, Paths, Bytes, Changed, NoBin) = Checked;
				if Changed > 0 {
					V.note = Some(match Changed {
						1 => t!("1 dosya aramadan sonra değişti, ona dokunulmadı.").to_string(),
						N => t!("{n} dosya aramadan sonra değişti, onlara dokunulmadı.").replace("{n}", &N.to_string()),
					});
				}
				Cx.notify();
				if Paths.is_empty() {
					return;
				}
				if NoBin {
					V.note = Some(t!("Hiçbir şey taşınmadı: bu dosyaların bir sürücüsünde Geri Dönüşüm Kutusu yok ya da kutusu onları kalıcı olarak silerdi.").to_string());
					return;
				}
				let Me = Cx.entity().downgrade();
				let _ = Window.update(Cx, |_, Window, Cx| {
					let Msg = t!("{items} ({size}) Geri Dönüşüm Kutusu'na taşınacak. Her dosyanın bir kopyası yerinde kalır.")
						.replace("{items}", &crate::i18n::items(Paths.len()))
						.replace("{size}", &format::size(Bytes));
					crate::prompt::show(
						t!("Kopyalar Geri Dönüşüm Kutusu'na taşınsın mı?"),
						Some(Msg),
						None,
						vec![
							crate::prompt::Button::new(t!("Geri Dönüşüm Kutusu'na taşı"), crate::prompt::Kind::Primary, move |_, _, Cx| {
								let candidates = Same.clone();
								let Me = Me.clone();
								Cx.spawn(async move |Cx| {
									let (Same, Changed) = Cx.background_executor().spawn(async move {
										unchanged_after_confirmation(candidates, fw_win::duplicates::unchanged)
									}).await;
									let Paths: Vec<PathBuf> = Same.iter().map(|(P, ..)| P.clone()).collect();
									Cx.update(|Cx| {
										if Changed > 0 {
											let _ = Me.update(Cx, |V, Cx| {
												V.note = Some(match Changed {
													1 => t!("1 dosya aramadan sonra değişti, ona dokunulmadı.").to_string(),
													N => t!("{n} dosya aramadan sonra değişti, onlara dokunulmadı.").replace("{n}", &N.to_string()),
												});
												Cx.notify();
											});
										}
										if !Paths.is_empty() {
											crate::status_center::delete(Cx, Paths.clone(), false);
											let _ = Me.update(Cx, |V, Cx| V.forget(&Paths, Cx));
										}
									});
								}).detach();
								Ok(())
							}),
							crate::prompt::Button::cancel(),
						],
						Window,
						Cx,
					);
				});
			});
		})
		.detach();

	}

	fn forget(&mut self, Gone: &[PathBuf], Cx: &mut Context<Self>) {

		let State::Done { out: Out, .. } = &mut self.state else { return };
		let Gone: std::collections::HashSet<&Path> = Gone.iter().map(PathBuf::as_path).collect();
		let mut Ticks = std::mem::take(&mut self.ticks).into_iter();
		let mut KeptTicks = Vec::new();
		Out.groups.retain_mut(|G| {
			let T = Ticks.next().unwrap_or_default();
			let (Files, T): (Vec<Dup>, Vec<bool>) = std::mem::take(&mut G.files).into_iter().zip(T).filter(|(D, _)| !Gone.contains(D.path.as_path())).unzip();
			G.files = Files;
			if G.files.len() > 1 {
				KeptTicks.push(T);
				true
			} else {
				false
			}
		});
		self.ticks = KeptTicks;
		self.moved = true;
		self.rebuild_rows();
		Cx.notify();

	}

	fn file_menu(&mut self, Gi: usize, Fi: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(D) = self.outcome().and_then(|O| O.groups.get(Gi)).and_then(|G| G.files.get(Fi)) else { return };
		let path = D.path.clone();
		let Folder = path.parent().map(Path::to_path_buf);
		let Me = Cx.entity().downgrade();
		let mut Items = Vec::new();
		{
			let path = path.clone();
			Items.push(Item::action(t!("Aç"), MenuIcon::Lucide(L::SquareArrowOutUpRight), move |_, Cx| crate::folder_view::open_in_background(path.clone(), Cx)));
		}
		{
			let (Me, path) = (Me.clone(), path.clone());
			Items.push(Item::action(t!("Klasörde göster"), MenuIcon::Lucide(L::FolderSearch), move |_, Cx| {
				let _ = Me.update(Cx, |_, Cx| Cx.emit(DiskEvent::ShowInFolder(path.clone())));
			}));
		}
		if let Some(Folder) = Folder {
			Items.push(Item::action(t!("Bu klasördeki kopyaları sakla"), MenuIcon::Lucide(L::Check), move |_, Cx| {
				let _ = Me.update(Cx, |V, Cx| V.keep_in_folder(&Folder, Cx));
			}));
		}
		fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}
}

fn keepable(Files: &[Dup]) -> impl Iterator<Item = (usize, &Dup)> {

	let Linked = Files.iter().any(|D| !D.links.is_empty());
	Files.iter().enumerate().filter(move |(_, D)| !Linked || !D.links.is_empty())

}

pub(crate) fn keep_newest(Files: &[Dup]) -> Vec<bool> {

	let Keep = keepable(Files).max_by(|(I, A), (J, B)| A.modified.cmp(&B.modified).then(J.cmp(I))).map_or(0, |(I, _)| I);
	(0..Files.len()).map(|I| I != Keep).collect()

}

pub(crate) fn keep_oldest(Files: &[Dup]) -> Vec<bool> {

	let Keep = keepable(Files).min_by(|(I, A), (J, B)| A.modified.cmp(&B.modified).then(I.cmp(J))).map_or(0, |(I, _)| I);
	(0..Files.len()).map(|I| I != Keep).collect()

}

pub(crate) fn keep_in(Files: &[Dup], Folder: &Path) -> Option<Vec<bool>> {

	let Inside: Vec<bool> = Files.iter().map(|D| D.path.parent() == Some(Folder)).collect();
	Inside.iter().any(|&I| I).then(|| Inside.iter().map(|&I| !I).collect())

}

pub(crate) fn spare_system(Files: &[Dup], mut Ticks: Vec<bool>) -> Vec<bool> {

	for (D, T) in Files.iter().zip(Ticks.iter_mut()) {
		if D.protected {
			*T = false;
		}
	}
	Ticks

}

pub(crate) fn may_tick(Ticks: &[bool], I: usize) -> bool {
	Ticks.iter().enumerate().any(|(J, &On)| J != I && !On)
}

fn btn(Id: &'static str, P: &Palette, Label: impl Into<SharedString>, Primary: bool, Enabled: bool) -> Stateful<Div> {
	div()
		.id(Id)
		.h(px(30.))
		.px_3()
		.flex()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.text_sm()
		.whitespace_nowrap()
		.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text))
		.when(!Primary, |D| D.bg(P.hover).border_1().border_color(P.border).text_color(P.text))
		.when(Enabled, |D| D.cursor_pointer().tab_index(0).active(|S| S.opacity(0.8)).when(!Primary, |D| D.hover(|S| S.bg(P.pressed))))
		.when(!Enabled, |D| D.opacity(0.5))
		.child(Label.into())
}

impl Render for DupesView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		match &self.state {
			State::Idle => self.render_idle(&P, Cx).into_any_element(),
			State::Searching { scan: Scan, folder: Folder, started: Started } => {
				let Pr = Scan.progress();
				let (Files, FilesTotal) = (Pr.files_done.load(std::sync::atomic::Ordering::Relaxed), Pr.files_total.load(std::sync::atomic::Ordering::Relaxed));
				let (Bytes, BytesTotal) = (Pr.bytes_done.load(std::sync::atomic::Ordering::Relaxed), Pr.bytes_total.load(std::sync::atomic::Ordering::Relaxed));
				let What = match Pr.phase() {
					Phase::Sizes => t!("Boyutlar karşılaştırılıyor…").to_string(),
					Phase::Starts => t!("{n} dosyanın başı okunuyor…").replace("{n}", &FilesTotal.to_string()),
					Phase::Whole | Phase::Done => t!("{n} dosya tamamen okunuyor…").replace("{n}", &FilesTotal.to_string()),
				};
				let Frac = if BytesTotal > 0 { (Bytes as f32 / BytesTotal as f32).clamp(0., 1.) } else { 0. };
				let Detail = format!("{Files} / {FilesTotal} · {} / {} · {} s", format::size(Bytes), format::size(BytesTotal), Started.elapsed().as_secs());
				v_flex()
					.size_full()
					.items_center()
					.justify_center()
					.gap_2()
					.child(Icon::new(L::Copy).size(px(36.)).text_color(P.accent))
					.child(div().text_color(P.text).child(What))
					.child(div().text_xs().text_color(P.text_tertiary).child(Folder.to_string_lossy().into_owned()))
					.child(div().w(px(320.)).h(px(4.)).rounded_full().bg(P.pressed).child(div().h_full().rounded_full().bg(P.accent).w(px(320. * Frac))))
					.child(div().text_sm().text_color(P.text_secondary).child(Detail))
					.child(btn("dup-cancel", &P, t!("İptal"), false, true).on_click(Cx.listener(|V, _, _, Cx| V.cancel(Cx))))
					.into_any_element()
			}
			State::Done { .. } => self.render_done(&P, Cx).into_any_element(),
		}

	}
}

impl DupesView {
	fn render_idle(&self, P: &Palette, Cx: &mut Context<Self>) -> impl IntoElement {

		let Folder = self.parent.upgrade().and_then(|V| V.read(Cx).search_target()).map(|(_, _, F)| F);
		let Min = Self::min_bytes(Cx);
		let SizeLine = if Min == 0 {
			t!("Her boyuttaki dosya karşılaştırılır (Ayarlar › Dosyalar › Klasör boyutları).").to_string()
		} else {
			t!("{size} altındaki dosyalar dışarıda bırakılır (Ayarlar › Dosyalar › Klasör boyutları).").replace("{size}", &format::size(Min))
		};
		v_flex()
			.size_full()
			.items_center()
			.justify_center()
			.gap_2()
			.px_6()
			.child(Icon::new(L::Copy).size(px(36.)).text_color(P.accent))
			.child(div().text_color(P.text).child(t!("Aynı içerikteki dosyaları bul")))
			.when_some(Folder, |D, F| D.child(div().text_sm().text_color(P.text_secondary).child(F.to_string_lossy().into_owned())))
			.child(div().text_xs().text_color(P.text_tertiary).child(SizeLine))
			.child(div().text_xs().text_color(P.text_tertiary).child(t!("Karşılaştırmak için dosyalar okunur: büyük bir sürücüde bu biraz sürer.")))
			.when_some(self.note.clone(), |D, N| D.child(div().text_xs().text_color(P.text_secondary).child(N)))
			.child(div().pt_2().child(btn("dup-find", P, t!("Kopyaları bul"), true, true).on_click(Cx.listener(|V, _, _, Cx| V.start(Cx)))))

	}

	fn render_done(&self, P: &Palette, Cx: &mut Context<Self>) -> impl IntoElement {

		let State::Done { out: Out, folder: Folder } = &self.state else { unreachable!() };
		let Wasted: u64 = Out.groups.iter().map(|G| G.wasted()).sum();
		let Ticked = self.ticked();
		let TickedBytes: u64 = Ticked.iter().map(|(.., Frees)| Frees).sum();
		let mut Summary = if Out.groups.is_empty() && self.moved {
			t!("Kopyalar Geri Dönüşüm Kutusu'na taşındı.").to_string()
		} else if Out.groups.is_empty() {
			t!("Kopya bulunamadı.").to_string()
		} else {
			match Out.groups.len() {
				1 => t!("Kopyası olan 1 dosya · {size} boşaltılabilir").to_string(),
				N => t!("Kopyası olan {groups} dosya · {size} boşaltılabilir").replace("{groups}", &N.to_string()),
			}
			.replace("{size}", &format::size(Wasted))
		};
		if Out.skipped > 0 {
			let Skipped = match Out.skipped {
				1 => t!("1 dosya okunamadı (kullanımda, erişim yok, yalnızca çevrimiçi ya da değişti)").to_string(),
				N => t!("{n} dosya okunamadı (kullanımda, erişim yok, yalnızca çevrimiçi ya da değişti)").replace("{n}", &N.to_string()),
			};
			Summary.push_str(&format!("  ·  {Skipped}"));
		}
		let CanRecycle = !Ticked.is_empty() && !self.checking;
		let RecycleLabel = if Ticked.is_empty() {
			t!("Geri Dönüşüm Kutusu'na taşı").to_string()
		} else {
			t!("{n} öğeyi Geri Dönüşüm Kutusu'na taşı ({size})").replace("{n}", &Ticked.len().to_string()).replace("{size}", &format::size(TickedBytes))
		};
		let Has = !Out.groups.is_empty();
		let Bar = h_flex()
			.px_3()
			.py_2()
			.gap_2()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.child(v_flex().flex_1().min_w_0().child(div().text_sm().text_color(P.text).child(Summary)).child(
				div().text_xs().text_color(P.text_tertiary).overflow_hidden().text_ellipsis().whitespace_nowrap().child(Folder.to_string_lossy().into_owned()),
			))
			.when(Has, |D| {
				D.child(btn("dup-newest", P, t!("En yenisini sakla"), false, true).on_click(Cx.listener(|V, _, _, Cx| V.keep_all(true, Cx))))
					.child(btn("dup-oldest", P, t!("En eskisini sakla"), false, true).on_click(Cx.listener(|V, _, _, Cx| V.keep_all(false, Cx))))
			})
			.child(btn("dup-again", P, t!("Yeniden ara"), false, true).on_click(Cx.listener(|V, _, _, Cx| V.start(Cx))))
			.when(Has, |D| {
				D.child(btn("dup-recycle", P, RecycleLabel, true, CanRecycle).when(CanRecycle, |B| B.on_click(Cx.listener(|V, _, Window, Cx| V.recycle(Window, Cx)))))
			});
		let Note = self.note.clone().map(|N| div().px_3().py_1().text_xs().text_color(P.text_secondary).border_b_1().border_color(P.divider).child(N));
		let Body = if Has {
			let Pal = P;
			let Pal = *Pal;
			uniform_list("dup-rows", self.rows.len(), Cx.processor(move |V, Range: std::ops::Range<usize>, _, Cx| V.render_rows(Range, &Pal, Cx)))
				.track_scroll(&self.scroll)
				.flex_1()
				.min_h_0()
				.p_1()
				.into_any_element()
		} else {
			div().flex_1().into_any_element()
		};
		v_flex().size_full().child(Bar).children(Note).child(Body)

	}

	fn render_rows(&mut self, Range: std::ops::Range<usize>, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Some(Out) = self.outcome() else { return Vec::new() };
		Range
			.filter_map(|I| {
				let Row = *self.rows.get(I)?;
				Some(match Row {
					Row::Head(Gi) => {
						let G = &Out.groups[Gi];
						h_flex()
							.id(("dup-head", I))
							.w_full()
							.h(px(30.0f32))
							.px_2()
							.gap_2()
							.items_end()
							.pb_1()
							.text_xs()
							.child(div().font_weight(FontWeight::SEMIBOLD).text_color(P.text).child(format!("{} × {}", format::size(G.size), G.files.len())))
							.child(div().text_color(P.text_tertiary).child(t!("{size} boşaltılabilir").replace("{size}", &format::size(G.wasted()))))
							.into_any_element()
					}
					Row::File(Gi, Fi) => {
						let D = &Out.groups[Gi].files[Fi];
						let On = self.ticks.get(Gi).and_then(|T| T.get(Fi)).copied().unwrap_or(false);
						let Name = D.path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
						let Dir = D.path.parent().map(|F| F.to_string_lossy().into_owned()).unwrap_or_default();
						let When = format::datetime(format::filetime_to_unix_ms(D.modified));
						let Links = match D.links.len() {
							0 => None,
							1 => Some(t!("+1 sabit bağlantı").to_string()),
							N => Some(t!("+{n} sabit bağlantı").replace("{n}", &N.to_string())),
						};
						h_flex()
							.id(("dup-file", I))
							.w_full()
							.h(px(30.0f32))
							.px_2()
							.gap_2()
							.items_center()
							.rounded(theme::RADIUS_SM)
							.text_sm()
							.cursor_pointer()
							.hover(|S| S.bg(P.hover))
							.when(On, |D| D.bg(P.selection))
							.child(
								div()
									.size(px(16.))
									.flex_shrink_0()
									.flex()
									.items_center()
									.justify_center()
									.rounded(px(4.))
									.border_1()
									.when(On, |D| D.bg(P.accent).border_color(P.accent).child(Icon::new(L::Check).size(px(11.)).text_color(P.accent_text)))
									.when(!On, |D| D.border_color(P.text_tertiary)),
							)
							.child(div().flex_shrink_0().max_w(px(260.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(P.text).child(Name))
							.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_xs().text_color(P.text_tertiary).child(Dir))
							.children(Links.map(|L| div().flex_shrink_0().text_xs().text_color(P.text_tertiary).child(L)))
							.child(div().flex_shrink_0().text_xs().text_color(P.text_secondary).child(When))
							.on_click(Cx.listener(move |V, Ev: &ClickEvent, _, Cx| {
								if Ev.click_count() >= 2 {
									if let Some(D) = V.outcome().and_then(|O| O.groups.get(Gi)).and_then(|G| G.files.get(Fi)) {
										crate::folder_view::open_in_background(D.path.clone(), Cx);
									}
								} else {
									V.toggle(Gi, Fi, Cx);
								}
							}))
							.on_mouse_down(MouseButton::Right, Cx.listener(move |V, _: &MouseDownEvent, Window, Cx| V.file_menu(Gi, Fi, Window, Cx)))
							.into_any_element()
					}
				})
			})
			.collect()

	}
}

#[cfg(test)]
mod tests {
	use super::{keep_in, keep_newest, keep_oldest, may_tick, spare_system, unchanged_after_confirmation};
	use fw_win::duplicates::Dup;
	use std::path::{Path, PathBuf};

	fn dup(path: &str, Modified: u64) -> Dup {
		Dup { path: path.into(), modified: Modified, links: Vec::new(), protected: false }
	}

	fn guarded(path: &str, Modified: u64) -> Dup {
		Dup { protected: true, ..dup(path, Modified) }
	}

	#[test]
	fn changed_files_are_rechecked_after_confirmation_before_recycling() {

		let Ticked = vec![
			(PathBuf::from("same"), 10, 1, 10),
			(PathBuf::from("changed"), 20, 2, 20),
			(PathBuf::from("replaced"), 30, 3, 30),
		];
		let (Same, Changed) = unchanged_after_confirmation(Ticked, |P, _, _| P != Path::new("changed") && P != Path::new("replaced"));
		assert_eq!(Same, vec![(PathBuf::from("same"), 10, 1, 10)]);
		assert_eq!(Changed, 2);

	}

	#[test]
	fn protected_copies_are_never_ticked_by_themselves() {

		let G = vec![guarded(r"C:\Windows\System32\a.dll", 1), guarded(r"C:\Windows\WinSxS\x\a.dll", 3), dup(r"C:\Users\me\a.dll", 2)];
		assert_eq!(spare_system(&G, keep_newest(&G)), vec![false, false, true]);
		let All = vec![guarded(r"C:\Windows\a", 1), guarded(r"C:\ProgramData\a", 2)];
		assert_eq!(spare_system(&All, keep_newest(&All)), vec![false, false]);
		assert_eq!(spare_system(&All, keep_oldest(&All)), vec![false, false]);
		let Mixed = vec![dup(r"C:\Users\me\a", 1), guarded(r"C:\Program Files\App\a", 2)];
		assert_eq!(spare_system(&Mixed, keep_newest(&Mixed)), vec![true, false]);

	}

	#[test]
	fn the_newest_or_the_oldest_copy_stays() {

		let G = [dup(r"C:\a\x", 5), dup(r"C:\b\x", 9), dup(r"C:\c\x", 1)];
		assert_eq!(keep_newest(&G), vec![true, false, true]);
		assert_eq!(keep_oldest(&G), vec![true, true, false]);
		let Tie = [dup(r"C:\a\x", 3), dup(r"C:\b\x", 3)];
		assert_eq!(keep_newest(&Tie), vec![false, true]);
		assert_eq!(keep_oldest(&Tie), vec![false, true]);

	}

	#[test]
	fn a_copy_with_other_names_is_the_one_kept() {

		let mut G = [dup(r"C:\a\x", 5), dup(r"C:\b\x", 9), dup(r"C:\c\x", 1)];
		G[2].links.push(r"C:\d\x".into());
		assert_eq!(keep_newest(&G), vec![true, true, false]);
		assert_eq!(keep_oldest(&G), vec![true, true, false]);

	}

	#[test]
	fn the_copies_in_a_folder_stay() {

		let G = [dup(r"C:\keep\x", 1), dup(r"C:\other\x", 2), dup(r"C:\keep\y", 3)];
		assert_eq!(keep_in(&G, Path::new(r"C:\keep")), Some(vec![false, true, false]));
		assert_eq!(keep_in(&G, Path::new(r"C:\none")), None);
		assert_eq!(keep_in(&G, Path::new(r"C:\")), None);

	}

	#[test]
	fn the_last_copy_cannot_be_ticked() {

		assert!(may_tick(&[false, false], 0));
		assert!(!may_tick(&[false, true], 0));
		assert!(!may_tick(&[true, true, false], 2));
		assert!(may_tick(&[true, false, false], 2));

	}
}
