#![allow(dead_code)]

use crate::t;
use std::collections::HashSet;
use std::path::PathBuf;

use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::rename::{self, CaseKind, Mode, RenameError, RenameItem, RenameSpec};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::theme::{self, Palette};

pub enum BulkRenameEvent {
	Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
	Find,
	Pattern,
	Case,
	Affix,
}

pub struct BulkRename {
	dir: PathBuf,
	names: Vec<String>,
	items: Vec<RenameItem>,
	siblings: Vec<String>,
	tab: Tab,
	find: Entity<InputState>,
	replace: Entity<InputState>,
	pattern: Entity<InputState>,
	start: Entity<InputState>,
	step: Entity<InputState>,
	prefix: Entity<InputState>,
	suffix: Entity<InputState>,
	case_insensitive: bool,
	regex: bool,
	include_ext: bool,
	case_kind: CaseKind,
	results: Vec<Result<String, RenameError>>,
	meta_ready: bool,
	applying: bool,
	errors: Vec<String>,
	_subs: Vec<Subscription>,
	_task: Option<Task<()>>,
}

impl EventEmitter<BulkRenameEvent> for BulkRename {}

pub(crate) fn can_bulk_rename(Paths: &[PathBuf]) -> bool {

	let Some(Dir) = Paths.first().and_then(|P| P.parent()).filter(|D| !D.as_os_str().is_empty()) else {
		return false;
	};
	Paths.len() >= 2
		&& !fw_win::ftp::is_remote(Dir)
		&& !crate::archive_view::is_browsable_path_by_name(Dir)
		&& Paths.iter().all(|P| P.parent() == Some(Dir))

}

pub fn new(Paths: Vec<PathBuf>, Window: &mut Window, Cx: &mut Context<BulkRename>) -> BulkRename {
	BulkRename::new(Paths, Window, Cx)
}

impl BulkRename {
	pub fn new(Paths: Vec<PathBuf>, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Dir = Paths.first().and_then(|P| P.parent()).map(|P| P.to_path_buf()).unwrap_or_default();
		let Names: Vec<String> =
			Paths.iter().map(|P| P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default()).collect();
		let Items: Vec<RenameItem> = Names.iter().map(|N| RenameItem::new(N.clone(), false, 0)).collect();
		let Siblings: Vec<String> = Vec::new();
		let (Paths2, Dir2, Names2) = (Paths.clone(), Dir.clone(), Names.clone());
		let Meta = Cx.background_spawn(async move {
			let Items: Vec<RenameItem> = Paths2
				.iter()
				.zip(&Names2)
				.map(|(P, Name)| {
					let MsOf = |T: std::io::Result<std::time::SystemTime>| {
						T.ok().and_then(|T| T.duration_since(std::time::UNIX_EPOCH).ok()).map(|D| D.as_millis() as i64).unwrap_or(0)
					};
					let (IsDir, Ms, Created) = std::fs::metadata(P).map(|M| (M.is_dir(), MsOf(M.modified()), MsOf(M.created()))).unwrap_or((false, 0, 0));
					RenameItem::new(Name.clone(), IsDir, Ms).with_created(Created)
				})
				.collect();
			let Batch: HashSet<String> = Names2.iter().map(|N| N.to_lowercase()).collect();
			let Siblings: Vec<String> = std::fs::read_dir(&Dir2)
				.map(|Rd| {
					Rd.flatten()
						.map(|E| E.file_name().to_string_lossy().into_owned())
						.filter(|N| !Batch.contains(&N.to_lowercase()))
						.collect()
				})
				.unwrap_or_default();
			(Items, Siblings)
		});
		Cx.spawn(async move |This, Cx| {
			let (Items, Siblings) = Meta.await;
			let _ = This.update(Cx, |B, Cx| {
				B.items = Items;
				B.siblings = Siblings;
				B.meta_ready = true;
				B.recompute(Cx);
			});
		})
		.detach();

		let Mk = |Window: &mut Window, Cx: &mut Context<Self>, Ph: &'static str, Val: &'static str| {
			Cx.new(|Cx| InputState::new(Window, Cx).placeholder(Ph).default_value(Val))
		};
		let Find = Mk(Window, Cx, t!("Aranacak metin"), "");
		let Replace = Mk(Window, Cx, t!("Yerine yazılacak"), "");
		let Pattern = Mk(Window, Cx, t!("Tatil_{n:03}"), "{name}_{n:02}");
		let Start = Mk(Window, Cx, "1", "1");
		let Step = Mk(Window, Cx, "1", "1");
		let Prefix = Mk(Window, Cx, t!("Önek"), "");
		let Suffix = Mk(Window, Cx, t!("Sonek"), "");

		let mut Subs = Vec::new();
		for Input in [&Find, &Replace, &Pattern, &Start, &Step, &Prefix, &Suffix] {
			Subs.push(Cx.subscribe_in(Input, Window, |This, _, Ev: &InputEvent, _, Cx| match Ev {
				InputEvent::Change => This.recompute(Cx),
				InputEvent::PressEnter { .. } => This.apply(Cx),
				_ => {}
			}));
		}
		Find.update(Cx, |S, Cx| S.focus(Window, Cx));

		let mut This = Self {
			dir: Dir,
			names: Names,
			items: Items,
			siblings: Siblings,
			tab: Tab::Find,
			find: Find,
			replace: Replace,
			pattern: Pattern,
			start: Start,
			step: Step,
			prefix: Prefix,
			suffix: Suffix,
			case_insensitive: true,
			regex: false,
			include_ext: false,
			case_kind: CaseKind::Lower,
			results: Vec::new(),
			meta_ready: false,
			applying: false,
			errors: Vec::new(),
			_subs: Subs,
			_task: None,
		};
		This.recompute(Cx);
		This

	}

	fn spec(&self, Cx: &App) -> RenameSpec {

		let Text = |E: &Entity<InputState>| E.read(Cx).value().to_string();
		let Num = |E: &Entity<InputState>| Text(E).trim().parse::<i64>().unwrap_or(1);
		let Mode = match self.tab {
			Tab::Find => Mode::FindReplace {
				find: Text(&self.find),
				replace: Text(&self.replace),
				case_insensitive: self.case_insensitive,
				regex: self.regex,
			},
			Tab::Pattern => Mode::Pattern { pattern: Text(&self.pattern), start: Num(&self.start), step: Num(&self.step) },
			Tab::Case => Mode::Case(self.case_kind),
			Tab::Affix => Mode::PrefixSuffix { prefix: Text(&self.prefix), suffix: Text(&self.suffix) },
		};
		RenameSpec { mode: Mode, include_ext: self.include_ext, existing: self.siblings.clone() }

	}

	fn recompute(&mut self, Cx: &mut Context<Self>) {

		let Spec = self.spec(Cx);
		self.results = rename::compute(&self.items, &Spec);
		Cx.notify();

	}

	fn conflicts(&self) -> usize {
		self.results.iter().filter(|R| R.is_err()).count()
	}

	fn changed(&self) -> usize {
		self.results.iter().zip(&self.names).filter(|(R, N)| matches!(R, Ok(new) if new != *N)).count()
	}

	fn can_apply(&self) -> bool {
		self.meta_ready && !self.applying && self.errors.is_empty() && self.conflicts() == 0 && self.changed() > 0
	}

	fn apply(&mut self, Cx: &mut Context<Self>) {

		if !self.can_apply() {
			return;
		}
		let Pairs: Vec<(String, String)> = self
			.names
			.iter()
			.zip(&self.results)
			.filter_map(|(O, R)| R.as_ref().ok().map(|N| (O.clone(), N.clone())))
			.collect();
		let Dir = self.dir.clone();
		self.applying = true;
		let Work = Cx.background_spawn(async move { run_plan(&Dir, &Pairs) });
		self._task = Some(Cx.spawn(async move |This, Cx| {
			let Errors = Work.await;
			let _ = This.update(Cx, |V, Cx| {
				V.applying = false;
				if Errors.is_empty() {
					Cx.emit(BulkRenameEvent::Close);
				} else {
					V.errors = Errors;
				}
				Cx.notify();
			});
		}));
		Cx.notify();

	}
}

pub(crate) fn run_plan(Dir: &std::path::Path, Pairs: &[(String, String)]) -> Vec<String> {

	let (Done, Errors) = rename_all(Dir, Pairs);
	if !Done.is_empty() {
		crate::undo::push(crate::undo::UndoOp::RenamedAll { dir: Dir.to_path_buf(), pairs: Done });
	}
	Errors

}

pub(crate) fn rename_all(Dir: &std::path::Path, Pairs: &[(String, String)]) -> (Vec<(String, String)>, Vec<String>) {

	let Pid = std::process::id();
	let Tmp = |I: usize| {
		let mut N = 0;
		loop {
			let Name = format!("~rf{Pid}_{I}_{N}.tmp");
			if !Dir.join(&Name).exists() {
				return Name;
			}
			N += 1;
		}
	};
	let Temps = std::cell::RefCell::new(std::collections::HashMap::<usize, String>::new());
	let Steps = rename::plan(Pairs, |I| Temps.borrow_mut().entry(I).or_insert_with(|| Tmp(I)).clone());
	let TempNames: HashSet<String> = Temps.borrow().values().cloned().collect();
	let mut OrigOfTmp = std::collections::HashMap::<String, String>::new();
	for S in &Steps {
		if TempNames.contains(&S.to) {
			OrigOfTmp.insert(S.to.clone(), S.from.clone());
		}
	}
	let (mut Done, mut Errors) = (Vec::new(), Vec::new());
	let mut Dead: HashSet<String> = HashSet::new();
	for S in Steps {
		if Dead.contains(&S.from) {
			continue;
		}
		if let Err(E) = fw_win::fileops::rename_no_replace(&Dir.join(&S.from), &Dir.join(&S.to)) {
			let Shown = OrigOfTmp.get(&S.from).unwrap_or(&S.from);
			Errors.push(format!("{Shown} → {}: {E}", S.to));
			if OrigOfTmp.contains_key(&S.to) {
				Dead.insert(S.to.clone());
			} else if let Some(Orig) = OrigOfTmp.get(&S.from) {
				if let Err(Re) = fw_win::fileops::rename_no_replace(&Dir.join(&S.from), &Dir.join(Orig)) {
					Errors.push(format!("{Orig} (kept as {}): {Re}", S.from));
				}
			}
		} else if !TempNames.contains(&S.to) {
			let From = OrigOfTmp.get(&S.from).cloned().unwrap_or_else(|| S.from.clone());
			Done.push((From, S.to));
		}
	}
	(Done, Errors)

}

fn checkbox(Id: &'static str, Label: &'static str, On: bool, P: &Palette) -> Stateful<Div> {
	h_flex()
		.id(Id)
		.gap_2()
		.items_center()
		.cursor_pointer()
		.text_sm()
		.child(
			div()
				.size(px(16.))
				.flex()
				.items_center()
				.justify_center()
				.rounded(px(4.))
				.border_1()
				.border_color(if On { P.accent } else { P.text_tertiary })
				.when(On, |D| D.bg(P.accent))
				.when(On, |D| D.child(Icon::new(L::Check).size(icon::XS).text_color(P.accent_text))),
		)
		.child(Label)
}

fn chip(Id: impl Into<ElementId>, Label: &'static str, On: bool, P: &Palette) -> Stateful<Div> {
	div()
		.id(Id)
		.px_3()
		.py_1()
		.rounded(theme::RADIUS_SM)
		.text_sm()
		.cursor_pointer()
		.when(On, |D| D.bg(P.card_bg).text_color(P.text).shadow_sm())
		.when(!On, |D| D.text_color(P.text_secondary).hover(|S| S.text_color(P.text)))
		.child(Label)
}

fn button(Id: &'static str, Label: &'static str, Primary: bool, Enabled: bool, P: &Palette) -> Stateful<Div> {
	div()
		.id(Id)
		.h(px(32.))
		.px_4()
		.flex()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.text_sm()
		.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text).border_2().border_color(transparent_black()))
		.when(!Primary, |D| D.bg(P.hover))
		.when(Enabled && Primary, |D| D.cursor_pointer().hover(|S| P.dialog_primary_hover(S)).active(|S| S.bg(P.dialog_colored_button(P.accent, true))))
		.when(Enabled && !Primary, |D| D.cursor_pointer().hover(|S| S.bg(P.dialog_button_hover())).active(|S| S.bg(P.dialog_button_pressed())))
		.when(!Enabled, |D| D.opacity(0.45))
		.child(Label)
}

fn field(Label: &'static str, Input: &Entity<InputState>, P: &Palette) -> Div {
	v_flex()
		.gap_1()
		.flex_1()
		.min_w_0()
		.child(div().text_xs().text_color(P.text_secondary).child(Label))
		.child(crate::text_menu::input(Input))
}

impl Render for BulkRename {
	fn render(&mut self, Window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Conflicts = self.conflicts();
		let Changed = self.changed();
		let CanApply = self.can_apply();
		let HasErrors = !self.errors.is_empty();

		let Header = h_flex()
			.px_4()
			.py_3()
			.gap_2()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.child(Icon::new(L::List).size(icon::LG).text_color(P.text_secondary))
			.child(
				v_flex()
					.flex_1()
					.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t!("Toplu yeniden adlandır")))
					.child(div().text_xs().text_color(P.text_secondary).child(crate::i18n::items(self.names.len()))),
			)
			.child(
				div()
					.id("br-close")
					.size(px(28.))
					.flex()
					.items_center()
					.justify_center()
					.rounded(theme::RADIUS_SM)
					.cursor_pointer()
					.hover(|S| S.bg(P.hover))
					.child(Icon::new(L::X).size(icon::SM))
					.on_click(cx.listener(|_, _, _, cx| cx.emit(BulkRenameEvent::Close))),
			);

		let Tabs = [(Tab::Find, t!("Bul ve değiştir")), (Tab::Pattern, t!("Desen")), (Tab::Case, t!("Büyük/küçük harf")), (Tab::Affix, t!("Önek/sonek"))];
		let mut Seg = h_flex().p_0p5().gap_0p5().rounded(theme::RADIUS).bg(P.hover);
		for (I, (T, Label)) in Tabs.into_iter().enumerate() {
			Seg = Seg.child(chip(("br-tab", I), Label, self.tab == T, &P).on_click(cx.listener(move |This, _, _, cx| {
				This.tab = T;
				This.recompute(cx);
			})));
		}

		let Controls: AnyElement = match self.tab {
			Tab::Find => v_flex()
				.gap_2()
				.child(h_flex().gap_3().child(field(t!("Bul"), &self.find, &P)).child(field(t!("Değiştir"), &self.replace, &P)))
				.child(
					h_flex()
						.gap_4()
						.child(checkbox("br-ci", t!("Büyük/küçük harfe duyarsız"), self.case_insensitive, &P).on_click(
							cx.listener(|This, _, _, cx| {
								This.case_insensitive = !This.case_insensitive;
								This.recompute(cx);
							}),
						))
						.child(checkbox("br-re", t!("Düzenli ifade (regex, $1 grupları)"), self.regex, &P).on_click(cx.listener(
							|This, _, _, cx| {
								This.regex = !This.regex;
								This.recompute(cx);
							},
						))),
				)
				.into_any_element(),
			Tab::Pattern => v_flex()
				.gap_2()
				.child(
					h_flex()
						.gap_3()
						.child(field(t!("Desen"), &self.pattern, &P))
						.child(div().w(px(80.)).child(field(t!("Başlangıç"), &self.start, &P)))
						.child(div().w(px(80.)).child(field(t!("Adım"), &self.step, &P))),
				)
				.child({
					let mut Row = h_flex().gap_1().flex_wrap().items_center().child(div().text_xs().text_color(P.text_secondary).mr_1().child(t!("Ekle:")));
					for (I, (Label, Token)) in [
						(t!("Sıra numarası"), "{n:02}"),
						(t!("Özgün ad"), "{name}"),
						(t!("Bugünün tarihi"), "{today}"),
						(t!("Oluşturma tarihi"), "{created}"),
						(t!("Değiştirme tarihi"), "{date}"),
					]
					.into_iter()
					.enumerate()
					{
						Row = Row.child(chip(("br-ins", I), Label, false, &P).on_click(cx.listener(move |This, _, Window, cx| {
							This.pattern.update(cx, |S, cx| {
								let Now = S.value().to_string();
								let Sep = if Now.is_empty() || Now.ends_with(['_', '-', ' ', '.', '(', '[']) { "" } else { "_" };
								let V = format!("{Now}{Sep}{Token}");
								S.set_value(V, Window, cx);
							});
							This.recompute(cx);
						})));
					}
					Row
				})
				.child(
					div()
						.text_xs()
						.text_color(P.text_secondary)
						.child(t!("{n} sayaç ({n:03} sıfırla doldurur) · {name} özgün ad · {ext} uzantı · {date} değiştirme, {created} oluşturma, {today} bugünün tarihi (YYYY-AA-GG)")),
				)
				.into_any_element(),
			Tab::Case => {
				let mut Row = h_flex().p_0p5().gap_0p5().rounded(theme::RADIUS).bg(P.hover).w_auto();
				for (I, (K, Label)) in [(CaseKind::Lower, t!("küçük harf")), (CaseKind::Upper, t!("BÜYÜK HARF")), (CaseKind::Title, t!("Başlık Düzeni"))]
					.into_iter()
					.enumerate()
				{
					Row = Row.child(chip(("br-case", I), Label, self.case_kind == K, &P).on_click(cx.listener(move |This, _, _, cx| {
						This.case_kind = K;
						This.recompute(cx);
					})));
				}
				h_flex().child(Row).into_any_element()
			}
			Tab::Affix => h_flex()
				.gap_3()
				.child(field(t!("Önek"), &self.prefix, &P))
				.child(field(t!("Sonek (uzantıdan önce)"), &self.suffix, &P))
				.into_any_element(),
		};

		let Options = h_flex().items_center().child(
			checkbox("br-ext", t!("Uzantıyı da değiştir"), self.include_ext, &P).on_click(cx.listener(|This, _, _, cx| {
				This.include_ext = !This.include_ext;
				This.recompute(cx);
			})),
		);

		let Top = v_flex().px_4().py_3().gap_3().child(h_flex().child(Seg)).child(Controls).child(Options);

		let ListHead = h_flex()
			.px_4()
			.py_1()
			.gap_2()
			.text_xs()
			.text_color(P.text_secondary)
			.border_t_1()
			.border_b_1()
			.border_color(P.divider)
			.child(div().flex_1().child(t!("Eski ad")))
			.child(div().w(px(16.)))
			.child(div().flex_1().child(t!("Yeni ad")));

		let N = self.names.len();
		let List = uniform_list(
			"br-rows",
			N,
			cx.processor(move |This, Range: std::ops::Range<usize>, Window, _cx| {
				let P = Palette::for_window(Window);
				Range
					.map(|I| {
						let Old = This.names[I].clone();
						let (NewText, Failure, Changed) = match &This.results[I] {
							Ok(Nn) => (Nn.clone(), None, *Nn != Old),
							Err(E) => (String::new(), Some(crate::i18n::td(&E.to_string())), false),
						};
						let Bad = Failure.is_some();
						h_flex()
							.id(("br-row", I))
							.w_full()
							.h(px(28.))
							.px_3()
							.gap_2()
							.items_center()
							.rounded(theme::RADIUS_SM)
							.text_sm()
							.when(Bad, |D| D.bg(P.danger.opacity(0.10)))
							.child(
								div()
									.flex_1()
									.min_w_0()
									.overflow_hidden()
									.text_ellipsis()
									.whitespace_nowrap()
									.text_color(P.text_secondary)
									.child(Old),
							)
							.child(Icon::new(L::ArrowRight).size(icon::SM).text_color(P.text_tertiary))
							.child(match Failure {
								Some(E) => h_flex()
									.flex_1()
									.min_w_0()
									.gap_1()
									.items_center()
									.text_color(P.danger)
									.child(Icon::new(L::TriangleAlert).size(px(13.)))
									.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(E))
									.into_any_element(),
								None => div()
									.flex_1()
									.min_w_0()
									.overflow_hidden()
									.text_ellipsis()
									.whitespace_nowrap()
									.when(Changed, |D| D.text_color(P.text).font_weight(FontWeight::MEDIUM))
									.when(!Changed, |D| D.text_color(P.text_tertiary))
									.child(NewText)
									.into_any_element(),
							})
							.into_any_element()
					})
					.collect::<Vec<_>>()
			}),
		)
		.flex_1()
		.p_1p5();

		let Status = if HasErrors {
			format!("{} {}", crate::i18n::items(self.errors.len()), t!("yeniden adlandırılamadı"))
		} else if self.applying {
			t!("Uygulanıyor…").to_string()
		} else if Conflicts > 0 {
			format!("{Conflicts} {}", t!("çakışma var, düzeltmeden uygulanamaz"))
		} else {
			format!("{} {}", crate::i18n::items(Changed), t!("değişecek"))
		};

		let Footer = h_flex()
			.px_4()
			.py_3()
			.gap_2()
			.items_center()
			.border_t_1()
			.border_color(P.divider)
			.child(
				div()
					.flex_1()
					.text_sm()
					.text_color(if Conflicts > 0 || HasErrors { P.danger } else { P.text_secondary })
					.child(Status),
			)
			.child(
				button("br-cancel", if HasErrors { t!("Kapat") } else { t!("İptal") }, false, true, &P)
					.on_click(cx.listener(|_, _, _, cx| cx.emit(BulkRenameEvent::Close))),
			)
			.child(button("br-apply", t!("Uygula"), true, CanApply, &P).on_click(cx.listener(|This, _, _, cx| This.apply(cx))));

		let ErrorsBox = HasErrors.then(|| {
			v_flex()
				.max_h(px(90.))
				.overflow_hidden()
				.px_4()
				.py_2()
				.gap_0p5()
				.bg(P.danger.opacity(0.10))
				.text_xs()
				.text_color(P.danger)
				.children(self.errors.iter().take(6).map(|E| div().child(crate::i18n::td(E))))
		});

		v_flex()
			.w(px(720.))
			.h(px(520.))
			.rounded(px(12.))
			.overflow_hidden()
			.bg(P.card_bg)
			.border_1()
			.border_color(P.border)
			.shadow_lg()
			.text_color(P.text)
			.capture_key_down(cx.listener(|_, Ev: &KeyDownEvent, _, cx| {
				if Ev.keystroke.key == "escape" && !Ev.keystroke.modifiers.modified() && !crate::fluent_menu::is_open(cx) {
					cx.stop_propagation();
					cx.emit(BulkRenameEvent::Close);
				}
			}))
			.child(Header)
			.child(Top)
			.child(ListHead)
			.child(List)
			.children(ErrorsBox)
			.child(Footer)

	}
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::{can_bulk_rename, rename_all};

	#[test]
	fn can_bulk_rename_requires_at_least_two_same_plain_parent_items() {

		assert!(!can_bulk_rename(&[]));
		assert!(!can_bulk_rename(&[PathBuf::from(r"C:\a\one.txt")]));
		assert!(can_bulk_rename(&[PathBuf::from(r"C:\a\one.txt"), PathBuf::from(r"C:\a\two.txt")]));
		assert!(!can_bulk_rename(&[PathBuf::from(r"C:\a\one.txt"), PathBuf::from(r"C:\b\two.txt")]));
		assert!(!can_bulk_rename(&[PathBuf::from("ftp://host/a/one.txt"), PathBuf::from("ftp://host/a/two.txt")]));
		assert!(!can_bulk_rename(&[PathBuf::from(r"C:\a\pack.zip\one.txt"), PathBuf::from(r"C:\a\pack.zip\two.txt")]));

	}

	#[test]
	fn a_batch_of_shifted_numbers_goes_back_and_forth_whole() {

		let Dir = std::env::temp_dir().join(format!("fw-bulkrename-undo-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Name = |I: usize| format!("img {I:03}.jpg");
		for I in 1..=80 {
			std::fs::write(Dir.join(Name(I)), I.to_string()).unwrap();
		}
		let Holds = |Shift: usize| (1..=80).all(|I| std::fs::read_to_string(Dir.join(Name(I + Shift))).is_ok_and(|T| T == I.to_string()));
		let Pairs: Vec<_> = (1..=80).map(|I| (Name(I), Name(I + 1))).collect();

		let (Done, Errors) = rename_all(&Dir, &Pairs);
		assert!(Errors.is_empty(), "{Errors:?}");
		assert_eq!(Done.len(), 80);
		assert!(Holds(1));

		let (Undone, Errors) = rename_all(&Dir, &crate::undo::reversed(&Done));
		assert!(Errors.is_empty(), "{Errors:?}");
		assert_eq!(Undone.len(), 80);
		assert!(Holds(0));

		let (_, Errors) = rename_all(&Dir, &Done);
		assert!(Errors.is_empty(), "{Errors:?}");
		assert!(Holds(1));
		assert_eq!(std::fs::read_dir(&Dir).unwrap().count(), 80, "no temporary name is left");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[cfg(windows)]
	#[test]
	fn run_plan_rollback_preserves_files_when_swap_step_fails() {

		use super::run_plan;
		use std::os::windows::fs::OpenOptionsExt;
		let Dir = std::env::temp_dir().join(format!("fw-bulkrename-rollback-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(Dir.join("a.txt"), b"alpha").unwrap();
		std::fs::write(Dir.join("b.txt"), b"beta").unwrap();
		let _lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(Dir.join("a.txt")).unwrap();
		let Errs = run_plan(&Dir, &[("a.txt".into(), "b.txt".into()), ("b.txt".into(), "a.txt".into())]);
		drop(_lock);
		assert!(!Errs.is_empty(), "locked swap must report errors");
		assert_eq!(std::fs::read(Dir.join("a.txt")).unwrap(), b"alpha");
		assert_eq!(std::fs::read(Dir.join("b.txt")).unwrap(), b"beta");
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
