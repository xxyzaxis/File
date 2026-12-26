use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::organize::summary::show_path;
use fw_core::organize::{Dest, Plan, Rule};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use super::{RunSpec, Source};
use crate::t;
use crate::theme::{self, Palette};

enum State {
	Scanning,
	Ready { plan: Plan, checked: Vec<bool>, folder_problem: Option<String> },
}

pub struct PreviewView {
	title: String,
	state: State,
	focus: FocusHandle,
	cursor: usize,
	scroll: UniformListScrollHandle,
	cancel: Arc<AtomicBool>,
	_task: Option<Task<()>>,
}

impl Drop for PreviewView {
	fn drop(&mut self) {
		self.cancel.store(true, Ordering::Relaxed);
	}
}

impl PreviewView {
	pub fn new(Title: String, Rules: Vec<Rule>, Source: Source, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Cancel = Arc::new(AtomicBool::new(false));
		let Flag = Cancel.clone();
		let Protected = super::protected();
		let plan = Cx.background_spawn(async move {
			let FolderProblem = match &Source {
				Source::Scan { root: Root, .. } => fw_win::organize::folder_problem(Root),
				Source::Paths(_) => None,
			};
			(super::make_plan(&Rules, &Source, &HashSet::new(), &Protected, &|| Flag.load(Ordering::Relaxed)), FolderProblem)
		});
		let Task = Cx.spawn(async move |This, Cx| {
			let (plan, FolderProblem) = plan.await;
			let _ = This.update(Cx, |V, Cx| {
				let N = plan.steps.len();
				V.state = State::Ready { plan, checked: vec![true; N], folder_problem: FolderProblem };
				Cx.notify();
			});
		});
		let Focus = Cx.focus_handle();
		Window.focus(&Focus, Cx);
		Self { title: Title, state: State::Scanning, focus: Focus, cursor: 0, scroll: UniformListScrollHandle::new(), cancel: Cancel, _task: Some(Task) }

	}

	fn selected(&self) -> usize {
		match &self.state {
			State::Ready { checked: Checked, .. } => Checked.iter().filter(|C| **C).count(),
			State::Scanning => 0,
		}
	}

	fn toggle(&mut self, I: usize, Cx: &mut Context<Self>) {
		if let State::Ready { checked: Checked, .. } = &mut self.state
			&& let Some(C) = Checked.get_mut(I)
		{
			*C = !*C;
			Cx.notify();
		}
	}

	fn set_all(&mut self, On: bool, Cx: &mut Context<Self>) {
		if let State::Ready { checked: Checked, .. } = &mut self.state {
			Checked.iter_mut().for_each(|C| *C = On);
			Cx.notify();
		}
	}

	fn apply(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let State::Ready { plan, checked: Checked, .. } = &self.state else { return };
		let Steps: Vec<_> = plan.steps.iter().zip(Checked).filter(|(_, On)| **On).map(|(S, _)| S.clone()).collect();
		if Steps.is_empty() {
			return;
		}
		let Label = self.title.clone();
		super::close(Window, Cx);
		super::start_run(RunSpec { steps: Steps, automatic: false, label: Label, on_finished: None }, Cx);

	}

	fn move_cursor(&mut self, By: isize, Cx: &mut Context<Self>) {

		let State::Ready { plan, .. } = &self.state else { return };
		let N = plan.steps.len();
		if N == 0 {
			return;
		}
		self.cursor = (self.cursor as isize + By).clamp(0, N as isize - 1) as usize;
		self.scroll.scroll_to_item(self.cursor, ScrollStrategy::Nearest);
		Cx.notify();

	}

	fn on_key(&mut self, Ev: &KeyDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		match Ev.keystroke.key.as_str() {
			"escape" => super::close(Window, Cx),
			"enter" if self.focus.is_focused(Window) => self.apply(Window, Cx),
			"down" => self.move_cursor(1, Cx),
			"up" => self.move_cursor(-1, Cx),
			"pagedown" => self.move_cursor(10, Cx),
			"pageup" => self.move_cursor(-10, Cx),
			"space" if self.focus.is_focused(Window) => self.toggle(self.cursor, Cx),
			_ => return,
		}
		Cx.stop_propagation();

	}
}

fn checkbox_box(On: bool, P: &Palette) -> Div {
	div()
		.size(px(16.))
		.flex_shrink_0()
		.flex()
		.items_center()
		.justify_center()
		.rounded(px(4.))
		.border_1()
		.border_color(if On { P.accent } else { P.text_tertiary })
		.when(On, |D| D.bg(P.accent))
		.when(On, |D| D.child(Icon::new(L::Check).size(icon::XS).text_color(P.accent_text)))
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
		.tab_index(0)
		.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text).border_2().border_color(transparent_black()))
		.when(!Primary, |D| D.bg(P.hover).border_1().border_color(P.border))
		.when(Enabled && Primary, |D| D.cursor_pointer().hover(|S| P.dialog_primary_hover(S)).active(|S| S.bg(P.dialog_colored_button(P.accent, true))))
		.when(Enabled && !Primary, |D| D.cursor_pointer().hover(|S| S.bg(P.dialog_button_hover())).active(|S| S.bg(P.dialog_button_pressed())))
		.when(!Enabled, |D| D.opacity(0.45))
		.child(Label)
}

fn notes(plan: &Plan) -> Vec<String> {

	let mut V = Vec::new();
	for (_, Name) in &plan.loops {
		V.push(format!("«{Name}»: {}", t!("kural kendi sonucunu yeniden yakalıyor; atlandı. Koşulu, yeni ad artık uymayacak şekilde daraltın (örneğin ad \"IMG\" ile başlasın) ya da dosyaları başka bir klasöre gönderin.")));
	}
	for (_, Name, Why) in &plan.unusable {
		let Why = match Why {
			fw_core::organize::Unusable::Problem(P) => crate::i18n::td(P.text()),
			fw_core::organize::Unusable::Refused(R) => crate::i18n::td(R.text()),
		};
		V.push(format!("«{Name}»: {Why}"));
	}
	let mut Groups: Vec<(fw_core::organize::SkipReason, Vec<String>)> = Vec::new();
	for S in &plan.skipped {
		let Name = S.source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		match Groups.iter_mut().find(|(R, _)| *R == S.reason) {
			Some((_, Names)) => Names.push(Name),
			None => Groups.push((S.reason, vec![Name])),
		}
	}
	for (Reason, Names) in Groups {
		let mut Shown = Names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
		if Names.len() > 3 {
			Shown.push_str(&format!(" +{}", Names.len() - 3));
		}
		V.push(format!("{} ({}): {Shown}", super::plural(Names.len(), t!("1 dosya atlandı"), t!("{n} dosya atlandı")), crate::i18n::td(Reason.text())));
	}
	V

}

impl Render for PreviewView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Home = super::home();

		let (Total, Selected) = match &self.state {
			State::Ready { plan, .. } => (plan.steps.len(), self.selected()),
			State::Scanning => (0, 0),
		};
		let Subtitle: String = match &self.state {
			State::Scanning => t!("Dosyalar taranıyor…").to_string(),
			State::Ready { plan, .. } if plan.steps.is_empty() => t!("Düzenlenecek dosya yok").to_string(),
			State::Ready { .. } => crate::i18n::items(Total),
		};

		let Header = h_flex()
			.px_4()
			.py_3()
			.gap_2()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.child(Icon::new(L::WandSparkles).size(icon::LG).text_color(P.text_secondary))
			.child(
				v_flex()
					.flex_1()
					.min_w_0()
					.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).overflow_hidden().text_ellipsis().whitespace_nowrap().child(format!("{}: {}", t!("Klasörü düzenle"), self.title)))
					.child(div().text_xs().text_color(P.text_secondary).child(Subtitle)),
			)
			.child(
				div()
					.id("pv-close")
					.size(px(28.))
					.flex()
					.items_center()
					.justify_center()
					.rounded(theme::RADIUS_SM)
					.cursor_pointer()
					.hover(|S| S.bg(P.hover))
					.tab_index(0)
					.child(Icon::new(L::X).size(icon::SM))
					.on_click(Cx.listener(|_, _, Window, Cx| super::close(Window, Cx))),
			);

		let Body: AnyElement = match &self.state {
			State::Scanning => div().flex_1().flex().items_center().justify_center().text_sm().text_color(P.text_secondary).child(t!("Dosyalar taranıyor…")).into_any_element(),
			State::Ready { folder_problem: Some(Why), .. } => v_flex()
				.flex_1()
				.items_center()
				.justify_center()
				.gap_1()
				.px_6()
				.text_sm()
				.text_color(P.danger)
				.child(div().child(t!("Klasör bulunamadı ya da açılamadı.")))
				.child(div().text_xs().child(Why.clone()))
				.into_any_element(),
			State::Ready { plan, .. } if plan.steps.is_empty() => {
				let mut Lines = vec![t!("Kurallara uyan, yerinden oynatılacak bir dosya yok.").to_string()];
				if plan.in_place > 0 {
					Lines.push(super::plural(plan.in_place, t!("1 dosya zaten olması gereken yerde"), t!("{n} dosya zaten olması gereken yerde")));
				}
				v_flex().flex_1().items_center().justify_center().gap_1().text_sm().text_color(P.text_secondary).children(Lines.into_iter().map(|L| div().child(L))).into_any_element()
			}
			State::Ready { plan, .. } => {
				let Head = h_flex()
					.px_4()
					.py_1()
					.gap_3()
					.text_xs()
					.text_color(P.text_secondary)
					.border_b_1()
					.border_color(P.divider)
					.child(div().w(px(16.)))
					.child(div().flex_1().child(t!("Dosya")))
					.child(div().w(px(14.)))
					.child(div().flex_1().child(t!("Hedef")))
					.child(div().w(px(120.)).child(t!("Kural")));
				let _ = plan;
				let List = uniform_list(
					"pv-rows",
					Total,
					Cx.processor(move |This, Range: std::ops::Range<usize>, Window, Cx| {
						let P = Palette::for_window(Window);
						let Home = super::home();
						let State::Ready { plan, checked: Checked, .. } = &This.state else { return Vec::new() };
						Range
							.map(|I| {
								let Step = &plan.steps[I];
								let On = Checked[I];
								let Name = Step.source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
								let FromDir = Step.source.parent().map(|D| show_path(D, Home.as_deref())).unwrap_or_default();
								let (ToName, ToDir, Recycle) = match &Step.dest {
									Dest::Move(D) => (
										D.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default(),
										D.parent().map(|D| show_path(D, Home.as_deref())).unwrap_or_default(),
										false,
									),
									Dest::Recycle => (t!("Geri Dönüşüm Kutusu").to_string(), String::new(), true),
								};
								let Full = match &Step.dest {
									Dest::Move(D) => D.display().to_string(),
									Dest::Recycle => String::new(),
								};
								h_flex()
									.id(("pv-row", I))
									.w_full()
									.h(px(44.))
									.when(!Full.is_empty(), |D| D.tooltip(move |_, Cx| fw_ui::tooltip::text(&Full, Cx)))
									.px_3()
									.gap_3()
									.items_center()
									.rounded(theme::RADIUS_SM)
									.cursor_pointer()
									.when(I == This.cursor, |D| D.bg(P.hover))
									.when(!On, |D| D.opacity(0.5))
									.child(checkbox_box(On, &P))
									.child(
										v_flex()
											.flex_1()
											.min_w_0()
											.child(div().text_sm().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Name))
											.child(div().text_xs().text_color(P.text_tertiary).overflow_hidden().text_ellipsis().whitespace_nowrap().child(FromDir)),
									)
									.child(Icon::new(L::ArrowRight).size(icon::SM).text_color(P.text_tertiary))
									.child(
										v_flex()
											.flex_1()
											.min_w_0()
											.child(
												h_flex()
													.gap_1()
													.items_center()
													.text_sm()
													.when(Recycle, |D| D.text_color(P.danger))
													.when(Recycle, |D| D.child(Icon::new(L::Trash).size(px(13.))))
													.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(ToName)),
											)
											.child(div().text_xs().text_color(P.text_tertiary).overflow_hidden().text_ellipsis().whitespace_nowrap().child(ToDir)),
									)
									.child(div().id(("pv-rule", I)).w(px(120.)).flex_shrink_0().text_xs().text_color(P.text_secondary).overflow_hidden().text_ellipsis().whitespace_nowrap().child(Step.rule_name.clone()))
									.on_click(Cx.listener(move |This, _, _, Cx| {
										This.cursor = I;
										This.toggle(I, Cx);
									}))
									.into_any_element()
							})
							.collect::<Vec<_>>()
					}),
				)
				.track_scroll(&self.scroll)
				.flex_1()
				.p_1p5();
				v_flex().flex_1().min_h_0().child(Head).child(List).into_any_element()
			}
		};

		let NoteLines = match &self.state {
			State::Ready { plan, .. } => notes(plan),
			State::Scanning => Vec::new(),
		};
		let NotesBox = (!NoteLines.is_empty()).then(|| {
			v_flex()
				.max_h(px(96.))
				.overflow_hidden()
				.px_4()
				.py_2()
				.gap_0p5()
				.bg(P.danger.opacity(0.10))
				.text_xs()
				.text_color(P.danger)
				.children(NoteLines.into_iter().take(5).map(|N| h_flex().gap_1().items_start().child(Icon::new(L::TriangleAlert).size(icon::XS)).child(div().child(N))))
		});

		let Ready = matches!(self.state, State::Ready { .. });
		let NothingToDo = Ready && Total == 0;
		let Status = if Ready { format!("{Selected} / {Total} {}", t!("seçili")) } else { String::new() };
		let AllOn = Total > 0 && Selected == Total;
		let Footer = h_flex()
			.px_4()
			.py_3()
			.gap_2()
			.items_center()
			.border_t_1()
			.border_color(P.divider)
			.child(div().text_sm().text_color(P.text_secondary).child(Status))
			.when(Total > 1, |D| {
				D.child(
					div()
						.id("pv-all")
						.px_2()
						.py_1()
						.rounded(theme::RADIUS_SM)
						.text_sm()
						.text_color(P.accent)
						.cursor_pointer()
						.hover(|S| S.bg(P.hover))
						.tab_index(0)
						.child(if AllOn { t!("Hiçbirini seçme") } else { t!("Tümünü seç") })
						.on_click(Cx.listener(move |This, _, _, Cx| This.set_all(!AllOn, Cx))),
				)
			})
			.child(div().flex_1())
			.child(button("pv-cancel", if NothingToDo { t!("Kapat") } else { t!("İptal") }, false, true, &P).on_click(Cx.listener(|_, _, Window, Cx| super::close(Window, Cx))))
			.child(button("pv-apply", t!("Uygula"), true, Selected > 0, &P).on_click(Cx.listener(|This, _, Window, Cx| This.apply(Window, Cx))));

		let _ = Home;
		div()
			.id("organizer-preview")
			.absolute()
			.inset_0()
			.flex()
			.items_center()
			.justify_center()
			.bg(hsla(0., 0., 0., 0.35))
			.track_focus(&self.focus)
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| This.on_key(Ev, Window, Cx)))
			.child(
				v_flex()
					.w(px(820.))
					.max_w(relative(0.95))
					.h(px(560.))
					.max_h(relative(0.9))
					.rounded(theme::RADIUS)
					.bg(P.card_bg)
					.border_1()
					.border_color(P.border)
					.shadow_lg()
					.overflow_hidden()
					.text_color(P.text)
					.child(Header)
					.child(Body)
					.children(NotesBox)
					.child(Footer)
					.with_animation("organizer-preview-in", Animation::new(std::time::Duration::from_millis(160)).with_easing(ease_out_quint()), |El, T| El.opacity(T).mt(px(10. * (1. - T)))),
			)

	}
}
