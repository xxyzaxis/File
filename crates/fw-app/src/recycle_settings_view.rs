use std::sync::Arc;

use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::format;
use fw_core::recycle_bin::{self, BinSettings, BinSettingsEdit, BinSettingsStore, SaveError, SaveOutcome};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::t;
use crate::theme::{self, Palette};

pub type Store = Arc<dyn BinSettingsStore + Send + Sync>;

pub enum BinDialogEvent {
	Closed(Option<SaveOutcome>),
}

impl EventEmitter<BinDialogEvent> for BinSettingsDialog {}

pub struct BinSettingsDialog {
	store: Store,
	now: Option<BinSettings>,
	edit: Option<BinSettingsEdit>,
	inputs: Vec<Entity<InputState>>,
	_subs: Vec<Subscription>,
	problems: Vec<(usize, recycle_bin::Problem)>,
	error: Option<String>,
	saving: bool,
	focus: FocusHandle,
	_task: Option<Task<()>>,
}

impl BinSettingsDialog {
	pub fn new(Store: Store, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Focus = Cx.focus_handle();
		Window.focus(&Focus, Cx);
		let mut This = Self {
			store: Store.clone(),
			now: None,
			edit: None,
			inputs: Vec::new(),
			_subs: Vec::new(),
			problems: Vec::new(),
			error: None,
			saving: false,
			focus: Focus,
			_task: None,
		};
		let Work = Cx.background_spawn(async move { Store.read().map_err(|E| format!("{E:#}")) });
		This._task = Some(Cx.spawn_in(Window, async move |This, Cx| {
			let Read = Work.await;
			let _ = This.update_in(Cx, |V, Window, Cx| {
				match Read {
					Ok(S) => V.loaded(S, Window, Cx),
					Err(E) => V.error = Some(E),
				}
				Cx.notify();
			});
		}));
		This

	}

	fn loaded(&mut self, S: BinSettings, window: &mut Window, Cx: &mut Context<Self>) {

		let Edit = recycle_bin::initial_edit(&S);
		for (I, V) in Edit.volumes.iter().enumerate() {
			let Text = V.size_text.clone();
			let Input = Cx.new(|Cx| {
				let mut St = InputState::new(window, Cx).placeholder(t!("Varsayılan"));
				St.set_value(Text, window, Cx);
				St
			});
			self._subs.push(Cx.subscribe_in(&Input, window, move |This: &mut Self, Input, Ev: &InputEvent, _window, Cx| {
				if let InputEvent::Change = Ev {
					let Value = Input.read(Cx).value().to_string();
					if let Some(E) = This.edit.as_mut().and_then(|E| E.volumes.get_mut(I)) {
						E.size_text = Value;
					}
					This.problems.retain(|(J, _)| *J != I);
					Cx.notify();
				}
			}));
			self.inputs.push(Input);
		}
		self.edit = Some(Edit);
		self.now = Some(S);

	}

	fn close(&mut self, Saved: Option<SaveOutcome>, Cx: &mut Context<Self>) {
		Cx.emit(BinDialogEvent::Closed(Saved));
	}

	fn save(&mut self, Cx: &mut Context<Self>) {

		let (Some(Now), Some(Edit)) = (self.now.clone(), self.edit.clone()) else { return };
		if self.saving {
			return;
		}
		if let Err(P) = recycle_bin::plan(&Now, &Edit) {
			self.problems = P;
			Cx.notify();
			return;
		}
		self.saving = true;
		self.error = None;
		let Store = self.store.clone();
		let Work = Cx.background_spawn(async move { recycle_bin::save(&*Store, &Now, &Edit) });
		self._task = Some(Cx.spawn(async move |This, Cx| {
			let Res = Work.await;
			let _ = This.update(Cx, |V, Cx| {
				V.saving = false;
				match Res {
					Ok(Outcome) => V.close(Some(Outcome), Cx),
					Err(SaveError::Invalid(P)) => V.problems = P,
					Err(SaveError::Failed(E)) => {
						V.error = Some(E);
						V.refresh_now(Cx);
					}
				}
				Cx.notify();
			});
		}));
		Cx.notify();

	}

	fn refresh_now(&mut self, Cx: &mut Context<Self>) {

		let Store = self.store.clone();
		let Work = Cx.background_spawn(async move { Store.read() });
		Cx.spawn(async move |This, Cx| {
			if let Ok(S) = Work.await {
				let _ = This.update(Cx, |V, Cx| {
					if V.now.as_ref().is_some_and(|N| N.volumes.iter().map(|X| &X.id).eq(S.volumes.iter().map(|X| &X.id))) {
						V.now = Some(S);
						Cx.notify();
					}
				});
			}
		})
		.detach();

	}
}

fn radio(P: &Palette, On: bool) -> Div {
	div()
		.size(px(16.))
		.flex_shrink_0()
		.flex()
		.items_center()
		.justify_center()
		.rounded_full()
		.border_1()
		.border_color(if On { P.accent } else { P.text_secondary })
		.when(On, |D| D.child(div().size(px(8.)).rounded_full().bg(P.accent)))
}

impl Render for BinSettingsDialog {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let mut Body = v_flex().gap_3();
		if let (Some(Now), Some(Edit)) = (&self.now, &self.edit) {
			if Now.volumes.is_empty() {
				Body = Body.child(div().text_sm().text_color(P.text_secondary).child(t!("Geri Dönüşüm Kutusu olan sürücü bulunamadı")));
			}
			for (I, V) in Now.volumes.iter().enumerate() {
				let E = &Edit.volumes[I];
				let Nuke = E.remove_immediately;
				let Size = if V.capacity_mb > 0 { format!(" · {}", format::size(V.capacity_mb * 1024 * 1024)) } else { String::new() };
				let Problem = self.problems.iter().find(|(J, _)| *J == I).map(|(_, Pr)| crate::recycle_text::problem_text(*Pr));
				let Input = self.inputs.get(I).cloned();
				Body = Body.child(
					v_flex()
						.gap_2()
						.p_3()
						.rounded(theme::RADIUS_SM)
						.bg(P.content_bg)
						.border_1()
						.border_color(P.border)
						.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("{}{Size}", V.label)))
						.child(
							h_flex()
								.id(("bin-custom", I))
								.gap_2()
								.items_center()
								.text_sm()
								.cursor_pointer()
								.child(radio(&P, !Nuke))
								.child(div().flex_1().min_w_0().child(t!("Özel boyut (en çok, MB)")))
								.child(
									div()
										.w(px(120.))
										.h(px(30.))
										.px_2()
										.flex()
										.items_center()
										.rounded(theme::RADIUS_SM)
										.bg(P.card_bg)
										.border_1()
										.border_color(if Problem.is_some() { P.danger } else { P.border })
										.when(Nuke, |D| D.opacity(0.5))
										.children(Input.filter(|_| !Nuke).map(|I| crate::text_menu::input(&I).appearance(false)))
										.when(Nuke, |D| D.text_color(P.text_tertiary).child(E.size_text.clone())),
								)
								.on_click(Cx.listener(move |This, _, _, Cx| {
									if let Some(E) = This.edit.as_mut().and_then(|E| E.volumes.get_mut(I)) {
										E.remove_immediately = false;
									}
									Cx.notify();
								})),
						)
						.child(
							h_flex()
								.id(("bin-nuke", I))
								.gap_2()
								.items_center()
								.text_sm()
								.cursor_pointer()
								.child(radio(&P, Nuke))
								.child(div().flex_1().min_w_0().child(t!("Dosyaları Geri Dönüşüm Kutusu'na taşıma; silinir silinmez kaldır")))
								.on_click(Cx.listener(move |This, _, _, Cx| {
									if let Some(E) = This.edit.as_mut().and_then(|E| E.volumes.get_mut(I)) {
										E.remove_immediately = true;
									}
									This.problems.retain(|(J, _)| *J != I);
									Cx.notify();
								})),
						)
						.children(Problem.map(|T| div().text_xs().text_color(P.danger).child(T))),
				);
			}
			let Confirm = Edit.confirm_delete;
			let Locked = Now.confirm_locked;
			Body = Body.child(
				h_flex()
					.id("bin-confirm")
					.gap_2()
					.items_center()
					.text_sm()
					.when(!Locked, |D| D.cursor_pointer())
					.when(Locked, |D| D.opacity(0.6))
					.child(
						div()
							.size(px(18.))
							.flex_shrink_0()
							.flex()
							.items_center()
							.justify_center()
							.rounded(px(4.))
							.when(Confirm, |D| D.bg(P.accent))
							.when(!Confirm, |D| D.border_1().border_color(P.text_secondary))
							.when(Confirm, |D| D.child(Icon::new(L::Check).size(icon::XS).text_color(P.accent_text))),
					)
					.child(div().flex_1().min_w_0().child(if Locked { t!("Silme onayını göster (bir ilke tarafından belirlenmiş)") } else { t!("Silme onayını göster") }))
					.on_click(Cx.listener(move |This, _, _, Cx| {
						if !Locked && let Some(E) = This.edit.as_mut() {
							E.confirm_delete = !E.confirm_delete;
						}
						Cx.notify();
					})),
			);
		} else if let Some(E) = &self.error {
			Body = Body.child(div().text_sm().text_color(P.danger).child(E.clone()));
		} else {
			Body = Body.child(div().text_sm().text_color(P.text_secondary).child(t!("Yükleniyor…")));
		}
		let Ready = self.edit.is_some() && !self.saving;
		let Button = |Id: &'static str, Label: &'static str, Primary: bool, Enabled: bool| {
			div()
				.id(Id)
				.min_w(px(96.))
				.h(px(32.))
				.px_4()
				.flex()
				.items_center()
				.justify_center()
				.rounded(theme::RADIUS_SM)
				.text_sm()
				.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text))
				.when(!Primary, |D| D.bg(P.hover).text_color(P.text).border_1().border_color(P.border))
				.when(Enabled, |D| D.hover(|S| S.opacity(0.9)).cursor_pointer())
				.when(!Enabled, |D| D.opacity(0.5))
				.child(Label)
		};
		div()
			.id("bin-settings-layer")
			.absolute()
			.inset_0()
			.flex()
			.items_center()
			.justify_center()
			.bg(hsla(0., 0., 0., 0.35))
			.occlude()
			.track_focus(&self.focus)
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
				if Ev.keystroke.key == "escape" {
					This.close(None, Cx);
					Cx.stop_propagation();
				}
			}))
			.child(
				v_flex()
					.w(px(520.))
					.max_w(relative(0.94))
					.max_h(relative(0.92))
					.rounded(theme::RADIUS)
					.bg(P.card_bg)
					.border_1()
					.border_color(P.border)
					.shadow_lg()
					.overflow_hidden()
					.text_color(P.text)
					.child(div().flex_shrink_0().px_6().pt_6().pb_3().text_lg().font_weight(FontWeight::SEMIBOLD).child(t!("Geri Dönüşüm Kutusu ayarları")))
					.child(
						v_flex()
							.id("bin-settings-body")
							.flex_1()
							.min_h_0()
							.overflow_y_scroll()
							.px_6()
							.pb_6()
							.gap_3()
							.child(Body)
							.children(self.error.clone().filter(|_| self.edit.is_some()).map(|E| div().text_xs().text_color(P.danger).child(E))),
					)
					.child(
						h_flex()
							.flex_shrink_0()
							.px_6()
							.py_4()
							.gap_2()
							.justify_end()
							.bg(P.hover)
							.border_t_1()
							.border_color(P.divider)
							.child(Button("bin-save", t!("Kaydet"), true, Ready).on_click(Cx.listener(|This, _, _, Cx| This.save(Cx))))
							.child(Button("bin-cancel", t!("İptal"), false, true).on_click(Cx.listener(|This, _, _, Cx| This.close(None, Cx)))),
					),
			)

	}
}
