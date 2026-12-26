use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::format;
use fw_core::transfer::{self as xfer, Outcome, Ring, Stage, Strip};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::fastcopy::Resolve;

use crate::settings::TransferProgress;
use crate::status_center::{OpPhase, OpView, Ops, RingState};
use crate::t;
use crate::theme::{self, Palette};

pub(crate) fn speed_text(BytesPerSec: f64) -> String {
	format!("{}/{}", format::size(BytesPerSec as u64), t!("sn"))
}

fn eta_text(Secs: f64) -> String {
	crate::status_center::time_left(Secs as f32)
}

fn bytes_text((Done, Total): (u64, u64)) -> String {
	format!("{} / {}", format::size(Done), format::size(Total))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
	Strip,
	Card,
	Nothing,
}

pub(crate) fn surface(Mode: TransferProgress, StatusBarOn: bool, Picker: bool) -> Surface {

	if Picker {
		return Surface::Nothing;
	}
	match Mode {
		TransferProgress::StatusBar if StatusBarOn => Surface::Strip,
		TransferProgress::StatusBar | TransferProgress::FloatingCard => Surface::Card,
		TransferProgress::StatusCenter => Surface::Nothing,
	}

}

pub(crate) fn question_in_dialog(Mode: TransferProgress, AlwaysDialog: bool, AskingWindow: bool) -> bool {
	AlwaysDialog || Mode == TransferProgress::StatusCenter || !AskingWindow
}

type RingKey = (u32, u8, u8);

#[derive(Default)]
struct RingCache {
	pictures: HashMap<RingKey, Arc<RenderImage>>,
	retired: Vec<Arc<RenderImage>>,
}

impl RingCache {
	fn get(&mut self, Key: RingKey, Max: usize, Make: impl FnOnce() -> Arc<RenderImage>) -> Arc<RenderImage> {

		if self.pictures.len() >= Max && !self.pictures.contains_key(&Key) {
			self.retired.extend(self.pictures.drain().map(|(_, V)| V));
		}
		self.pictures.entry(Key).or_insert_with(Make).clone()

	}
}

static RING_PICTURES: LazyLock<Mutex<RingCache>> = LazyLock::new(Default::default);

pub(crate) fn release_retired(Cx: &mut App) {

	let Old = std::mem::take(&mut RING_PICTURES.lock().unwrap_or_else(|E| E.into_inner()).retired);
	if Old.is_empty() {
		return;
	}
	Cx.defer(move |Cx| {
		for Img in Old {
			Cx.drop_image(Img, None);
		}
	});

}

fn ring_picture(Color: Hsla, Start: usize, Sweep: usize) -> Arc<RenderImage> {

	let c: Rgba = Color.into();
	let Ch = |V: f32| (V.clamp(0.0, 1.0) * 255.0).round() as u8;
	let (r, G, B) = (Ch(c.r), Ch(c.g), Ch(c.b));
	let Key = ((u32::from(r) << 16) | (u32::from(G) << 8) | u32::from(B), Start as u8, Sweep as u8);
	let mut Cache = RING_PICTURES.lock().unwrap_or_else(|E| E.into_inner());
	Cache.get(Key, 300usize, || {
		let Coverage = xfer::ring_coverage(64usize, 3.0, 4.0, Start, Sweep);
		let mut Px = Vec::with_capacity(64usize * 64usize * 4);
		for A in Coverage {
			Px.extend_from_slice(&[B, G, r, A]);
		}
		let Buf = image::RgbaImage::from_raw(64usize as u32, 64usize as u32, Px).expect("size matches");
		Arc::new(RenderImage::new(vec![image::Frame::new(Buf)]))
	})

}

fn ring_img(Color: Hsla, Start: usize, Sweep: usize) -> Img {
	img(ring_picture(Color, Start, Sweep)).size_full()
}

pub(crate) fn ring_layer(St: &RingState, Accent: Hsla, Track: Hsla, Animate: bool) -> Option<AnyElement> {

	let Layer = || div().absolute().inset_0();
	let TrackLayer = || Layer().opacity(0.2).child(ring_img(Track, 0, xfer::RING_STEPS));
	match xfer::ring(St.running, St.fraction, St.since_end_ms, Animate, 0) {
		Ring::None => None,
		Ring::Track => Some(TrackLayer().into_any_element()),
		Ring::Arc { steps: Steps, .. } => match St.since_end_ms {
			Some(_) => Some(
				Layer()
					.child(ring_img(Accent, 0, Steps))
					.with_animation(("sc-ring-fade", St.end_epoch as usize), Animation::new(Duration::from_millis(xfer::RING_FADE_MS)), |El, T| El.opacity(xfer::fade_alpha(T)))
					.into_any_element(),
			),
			None => Some(Layer().child(TrackLayer()).child(ring_img(Accent, 0, Steps)).into_any_element()),
		},
		Ring::Spin { .. } => Some(
			Layer()
				.child(TrackLayer())
				.child(Layer().with_animation(
					"sc-ring-spin",
					Animation::new(Duration::from_millis(xfer::SPIN_MS)).repeat().with_max_fps(xfer::SPIN_FPS),
					move |El, T| {
						let Start = ((T * xfer::RING_STEPS as f32) as usize) % xfer::RING_STEPS;
						El.child(ring_img(Accent, Start, xfer::SPIN_SWEEP))
					},
				))
				.into_any_element(),
		),
	}

}

pub(crate) fn pulse_layer(St: &RingState, Color: Hsla, Animate: bool) -> Option<AnyElement> {

	if !Animate {
		return None;
	}
	let (N, _age) = St.pulse?;
	Some(
		div()
			.absolute()
			.inset_0()
			.child(
				div()
					.absolute()
					.rounded(theme::RADIUS_SM)
					.border_2()
					.border_color(Color)
					.with_animation(("sc-pulse-ev", N as usize), Animation::new(Duration::from_millis(xfer::PULSE_MS)), move |El, T| {
						let (Grow, Alpha) = xfer::pulse_at(T);
						let Out = px(-7.0 * Grow);
						El.top(Out).left(Out).right(Out).bottom(Out).opacity(Alpha)
					}),
			)
			.into_any_element(),
	)

}

fn bar(P: &Palette, Frac: Option<f32>, Color: Hsla, W: Option<f32>) -> Div {

	let F = Frac.map_or(0.15, |F| F.max(0.02));
	div()
		.h(px(4.))
		.when_some(W, |D, W| D.w(px(W)))
		.when(W.is_none(), |D| D.w_full())
		.flex_shrink_0()
		.rounded_full()
		.bg(P.pressed)
		.child(div().h_full().rounded_full().bg(Color).w(relative(F)))

}

fn icon_button(Id: impl Into<ElementId>, P: &Palette, icon: L, Tip: &'static str, OnClick: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
	div()
		.id(Id)
		.size(px(22.))
		.flex_shrink_0()
		.flex()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.text_color(P.text_secondary)
		.cursor_pointer()
		.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx))
		.hover(|S| S.bg(P.pressed).text_color(P.text))
		.child(Icon::new(icon).size(icon::XS))
		.on_click(move |_, Window, Cx| {
			Cx.stop_propagation();
			OnClick(Window, Cx)
		})
		.into_any_element()
}

fn text_button(Id: impl Into<ElementId>, P: &Palette, Label: impl Into<SharedString>, Primary: bool, OnClick: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
	div()
		.id(Id)
		.h(px(22.))
		.px_2()
		.flex_shrink_0()
		.flex()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.text_xs()
		.cursor_pointer()
		.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text).hover(|S| S.opacity(0.9)))
		.when(!Primary, |D| D.text_color(P.text).border_1().border_color(P.border).hover(|S| S.bg(P.hover)).active(|S| S.bg(P.pressed)))
		.child(Label.into())
		.on_click(move |_, Window, Cx| {
			Cx.stop_propagation();
			OnClick(Window, Cx)
		})
		.into_any_element()
}

fn open_center(Ops: &Entity<Ops>, Window: &mut Window, Cx: &mut App) {

	let Owner = Window.window_handle();
	Ops.update(Cx, |O, Cx| O.show_center(Owner, Cx));

}

pub(crate) fn is_primary(Answer: &Resolve, Chosen: crate::settings::ConflictPrimary) -> bool {

	use crate::settings::ConflictPrimary as C;
	matches!((Answer, Chosen), (Resolve::KeepBoth, C::KeepBoth) | (Resolve::Replace, C::Replace) | (Resolve::Skip, C::Skip))

}

pub(crate) fn offered_primary(Chosen: crate::settings::ConflictPrimary, FolderConflict: bool) -> crate::settings::ConflictPrimary {

	use crate::settings::ConflictPrimary as C;
	if FolderConflict && Chosen == C::Replace { C::KeepBoth } else { Chosen }

}

pub(crate) fn primary_answer(Cx: &App) -> crate::settings::ConflictPrimary {
	Cx.try_global::<crate::settings::Settings>().map(|S| S.conflict_primary).unwrap_or_default()
}

fn answer_buttons(Ops: &Entity<Ops>, P: &Palette, V: &OpView, Chosen: crate::settings::ConflictPrimary) -> Vec<AnyElement> {

	let Id = V.id;
	let Chosen = offered_primary(Chosen, V.folder_conflict);
	let Ans = |Name: &'static str, Label: &'static str, r: Resolve| {
		let Ops = Ops.clone();
		let Primary = is_primary(&r, Chosen);
		text_button((Name, Id as usize), P, Label, Primary, move |_, Cx| Ops.update(Cx, |O, Cx| O.answer(Id, r.clone(), Cx)))
	};
	let One = V.question == Some(1);
	let mut VOut = Vec::new();
	if !V.folder_conflict {
		VOut.push(Ans("q-replace", t!("Değiştir"), Resolve::Replace));
	}
	VOut.extend([
		Ans("q-skip", t!("Atla"), Resolve::Skip),
		Ans("q-both", t!("İkisini de tut"), Resolve::KeepBoth),
	]);
	if One && !V.cloud_transfer {
		let Ops2 = Ops.clone();
		VOut.push(text_button(("q-as", Id as usize), P, t!("Başka adla…"), false, move |Window, Cx| ask_name_for(&Ops2, Id, Window, Cx)));
	}
	VOut.extend([
		text_button(("q-each", Id as usize), P, t!("Seç…"), false, {
			let Ops = Ops.clone();
			move |Window, Cx| {
				let W = Window.window_handle();
				Ops.update(Cx, |O, Cx| O.choose_each(Id, W, Cx))
			}
		}),
	]);
	VOut

}

fn ask_name_for(Ops: &Entity<Ops>, Id: u64, Window: &mut Window, Cx: &mut App) {

	let Some(There) = Ops.read(Cx).single_conflict(Id) else { return };
	let Dir = There.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
	let Name = There.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	let Ops = Ops.clone();
	crate::prompt::show(
		t!("Başka adla"),
		None,
		Some((Name, String::new())),
		vec![
			crate::prompt::Button::new(t!("Tamam"), crate::prompt::Kind::Primary, move |typed, _, Cx| {
				let typed = typed.unwrap_or_default().trim().to_string();
				fw_core::rename::validate(&typed).map_err(|e| e.to_string())?;
				if std::fs::symlink_metadata(Dir.join(&typed)).is_ok() {
					return Err(t!("Bu adda bir öğe zaten var. Başka bir ad deneyin.").to_string());
				}
				Ops.update(Cx, |o, Cx| o.answer(Id, Resolve::As(typed), Cx));
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);

}

fn waiting_text() -> &'static str {
	t!("Seçiminizi bekliyor")
}

fn asking_color() -> Hsla {
	gpui::rgb(0xFF9F0A).into()
}

fn question_text(V: &OpView) -> String {

	if V.folder_conflict {
		return crate::conflict_dialog::folder_note().to_owned();
	}
	format!("{} ({})", t!("Hedefte aynı adlı öğeler var"), V.question.unwrap_or(0))

}

fn failure_text(V: &OpView) -> String {
	match &V.phase {
		OpPhase::Failed(E) => format!("{} {}", t!("Hata:"), crate::i18n::td(E)),
		_ => String::new(),
	}
}

pub(crate) fn strip_due(Ops: &Entity<Ops>, Window: AnyWindowHandle, Cx: &App) -> bool {

	let Views = Ops.read(Cx).views_for(Window, &crate::workspace::browser_windows(Cx));
	let Briefs: Vec<xfer::Brief> = Views.iter().map(|V| V.brief).collect();
	xfer::strip_pick(&Briefs) != Strip::Nothing

}

pub(crate) fn strip(Ops: &Entity<Ops>, P: &Palette, Avail: f32, Window: AnyWindowHandle, Cx: &App) -> Option<AnyElement> {

	let Views = Ops.read(Cx).views_for(Window, &crate::workspace::browser_windows(Cx));
	let Briefs: Vec<xfer::Brief> = Views.iter().map(|V| V.brief).collect();
	let (V, Others) = match xfer::strip_pick(&Briefs) {
		Strip::Nothing => return None,
		Strip::Failed { index: Index } => (&Views[Index], 0),
		Strip::Running { index: Index, others: Others } => (&Views[Index], Others),
	};
	let Fit = xfer::strip_fit(Avail, Others);
	let Id = V.id;
	let Frame = h_flex().id("transfer-strip").h(px(24.)).flex_1().min_w_0().overflow_hidden().mx_3().gap(px(6.)).items_center().text_xs().text_color(P.text_secondary);
	let Center = {
		let Ops = Ops.clone();
		move |_: &ClickEvent, Window: &mut Window, Cx: &mut App| open_center(&Ops, Window, Cx)
	};
	let Main = |Tip: String| {
		h_flex()
			.id("transfer-strip-main")
			.h_full()
			.flex_1()
			.min_w_0()
			.px_2()
			.gap(px(10.))
			.items_center()
			.rounded(theme::RADIUS_SM)
			.cursor_pointer()
			.hover(|S| S.bg(P.hover))
			.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
			.on_click(Center.clone())
	};
	let Words = |S: String, Color: Hsla| div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(Color).child(S);

	if matches!(V.phase, OpPhase::Failed(_)) {
		let Dismiss = {
			let Ops = Ops.clone();
			icon_button(("strip-dismiss", Id as usize), P, L::X, t!("Kapat"), move |_, Cx| Ops.update(Cx, |O, Cx| O.dismiss(Id, Cx)))
		};
		return Some(
			Frame
				.child(
					Main(failure_text(V))
						.child(Icon::new(L::CircleAlert).size(icon::SM).text_color(P.danger))
						.child(Words(failure_text(V), P.text)),
				)
				.child(Dismiss)
				.into_any_element(),
		);
	}

	if V.question.is_some() {
		let Cancel = {
			let Ops = Ops.clone();
			icon_button(("strip-cancel", Id as usize), P, L::X, t!("İptal"), move |_, Cx| Ops.update(Cx, |O, Cx| O.cancel_op(Id, Cx)))
		};
		let Ask = asking_color();
		return Some(
			Frame
				.bg(Ask.opacity(0.22))
				.border_1()
				.border_color(Ask.opacity(0.8))
				.rounded(theme::RADIUS_SM)
				.child(
					Main(t!("Durum Merkezi").to_string())
						.child(Icon::new(L::TriangleAlert).size(icon::SM).text_color(Ask))
						.child(Words(format!("{} · {}", waiting_text(), question_text(V)), P.text).font_weight(FontWeight::SEMIBOLD)),
				)
				.children(answer_buttons(Ops, P, V, primary_answer(Cx)))
				.child(Cancel)
				.into_any_element(),
		);
	}

	let Accent = if V.paused { P.text_tertiary } else { P.accent };
	let Pct = V.frac.map(|F| crate::i18n::pct(F * 100.0)).unwrap_or_default();
	let Speed = V.pace.speed.filter(|S| *S >= 1.0 && Fit.speed).map(speed_text);
	let Eta = V.pace.eta_secs.filter(|_| Fit.eta).map(eta_text);
	let Text = if V.paused { format!("{} · {}", V.words, t!("Duraklatıldı")) } else { V.words.clone() };
	let Pause = {
		let Ops = Ops.clone();
		icon_button(
			("strip-pause", Id as usize),
			P,
			if V.paused { L::Play } else { L::Pause },
			if V.paused { t!("Devam et") } else { t!("Duraklat") },
			move |_, Cx| Ops.update(Cx, |O, Cx| O.toggle_pause(Id, Cx)),
		)
	};
	let Cancel = {
		let Ops = Ops.clone();
		icon_button(("strip-cancel", Id as usize), P, L::X, t!("İptal"), move |_, Cx| Ops.update(Cx, |O, Cx| O.cancel_op(Id, Cx)))
	};
	let Chip = {
		let Ops = Ops.clone();
		div()
			.id("strip-more")
			.h(px(18.))
			.min_w(px(26.))
			.px_1p5()
			.flex_shrink_0()
			.flex()
			.items_center()
			.justify_center()
			.rounded_full()
			.bg(P.accent)
			.text_color(P.accent_text)
			.font_weight(FontWeight::SEMIBOLD)
			.cursor_pointer()
			.hover(|S| S.opacity(0.9))
			.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Durum Merkezi"), Cx))
			.child(format!("+{Others}"))
			.on_click(move |_, Window, Cx| {
				Cx.stop_propagation();
				open_center(&Ops, Window, Cx)
			})
			.into_any_element()
	};
	Some(
		Frame
			.child(
				Main(t!("Durum Merkezi").to_string())
					.when(Fit.text, |D| D.child(Words(Text, P.text)))
					.child(bar(P, V.frac, Accent, Some(96.)))
					.child(div().w(px(36.)).flex_shrink_0().text_right().text_color(P.text).child(Pct))
					.children(Speed.map(|S| div().w(px(xfer::SPEED_W)).flex_shrink_0().text_right().whitespace_nowrap().child(S)))
					.children(Eta.map(|S| div().w(px(xfer::ETA_W)).flex_shrink_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(S))),
			)
			.when(Fit.buttons, |D| D.when(!V.cloud_transfer, |D| D.child(Pause)).child(Cancel))
			.when(Fit.chip, |D| D.child(Chip))
			.into_any_element(),
	)

}

pub(crate) fn cards(Ops: &Entity<Ops>, P: &Palette, Bottom: f32, Window: AnyWindowHandle, Cx: &App) -> Option<AnyElement> {

	let Views = Ops.read(Cx).views_for(Window, &crate::workspace::browser_windows(Cx));
	let Stages: Vec<(u64, Stage)> = Views.iter().map(|V| (V.id, V.stage)).collect();
	let Stack = xfer::stack(&Stages);
	if Stack.shown.is_empty() {
		return None;
	}
	let Animate = crate::settings::animations();
	let mut Col = v_flex().id("transfer-cards").absolute().right(px(16.)).bottom(px(Bottom)).w(px(340.0f32)).gap_2().items_end();
	if Stack.more > 0 {
		let Ops = Ops.clone();
		Col = Col.child(
			div()
				.id("cards-more")
				.h(px(22.))
				.px_2()
				.flex()
				.items_center()
				.rounded_full()
				.bg(P.accent)
				.text_color(P.accent_text)
				.text_xs()
				.font_weight(FontWeight::SEMIBOLD)
				.cursor_pointer()
				.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Durum Merkezi"), Cx))
				.child(format!("+{}", Stack.more))
				.on_click(move |_, Window, Cx| open_center(&Ops, Window, Cx)),
		);
	}
	for Id in &Stack.shown {
		let Some(V) = Views.iter().find(|V| V.id == *Id) else { continue };
		let card = card(Ops, P, V, primary_answer(Cx));
		Col = Col.child(if Animate {
			card.with_animation(("card-in", V.id as usize), Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()), |El, T| El.opacity(T).mb(px(-10. * (1. - T)))).into_any_element()
		} else {
			card.into_any_element()
		});
	}
	Some(Col.into_any_element())

}

fn card(Ops: &Entity<Ops>, P: &Palette, V: &OpView, Chosen: crate::settings::ConflictPrimary) -> Stateful<Div> {

	let Id = V.id as usize;
	let Shell = v_flex()
		.id(("card", Id))
		.w(px(340.0f32))
		.p_3()
		.gap_2()
		.rounded(theme::RADIUS)
		.bg(P.card_bg)
		.border_1()
		.border_color(P.border)
		.shadow_lg()
		.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
		.on_mouse_down(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
		.text_color(P.text);
	let Title = |icon: L, Color: Hsla, Text: String| {
		h_flex()
			.gap_2()
			.items_center()
			.child(Icon::new(icon).size(icon::SM).text_color(Color))
			.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_sm().font_weight(FontWeight::SEMIBOLD).child(Text))
	};
	let Dismiss = {
		let Ops = Ops.clone();
		let Vid = V.id;
		icon_button(("card-dismiss", Id), P, L::X, t!("Kapat"), move |_, Cx| Ops.update(Cx, |O, Cx| O.dismiss(Vid, Cx)))
	};
	let Cancel = {
		let Ops = Ops.clone();
		let Vid = V.id;
		icon_button(("card-cancel", Id), P, L::X, t!("İptal"), move |_, Cx| Ops.update(Cx, |O, Cx| O.cancel_op(Vid, Cx)))
	};
	let Green: Hsla = gpui::rgb(0x30D158).into();
	match V.stage {
		Stage::Result(Outcome::Failed) => {
			let Details = {
				let Ops = Ops.clone();
				text_button(("card-details", Id), P, t!("Ayrıntılar"), false, move |Window, Cx| open_center(&Ops, Window, Cx))
			};
			Shell
				.child(Title(L::CircleAlert, P.danger, V.title.clone()))
				.child(div().text_xs().text_color(P.text_secondary).child(failure_text(V)))
				.child(h_flex().gap_2().items_center().child(Details).child(div().flex_1()).child(Dismiss))
		}
		Stage::Result(Outcome::Done) => {
			let Open = V.open_dest.clone().map(|Dir| {
				text_button(("card-open", Id), P, t!("Hedefi aç"), false, move |_, Cx| {
					let Dir = Dir.clone();
					Cx.defer(move |Cx| crate::workspace::route_ipc(Dir.to_string_lossy().into_owned(), Cx));
				})
			});
			let Undo = V.can_undo.then(|| {
				let Ops = Ops.clone();
				let Vid = V.id;
				text_button(("card-undo", Id), P, t!("Geri al"), false, move |_, Cx| {
					crate::undo::undo(Cx);
					Ops.update(Cx, |O, Cx| O.dismiss(Vid, Cx));
				})
			});
			let Own = V.action.clone().map(|(Label, Run)| text_button(("card-act", Id), P, Label, false, move |_, Cx| Run(Cx)));
			Shell
				.child(Title(L::CircleCheck, Green, V.title.clone()))
				.child(div().text_xs().text_color(P.text_secondary).child(match V.took_ms {
					Some(Ms) => crate::status_center::completed_in(Ms),
					None => t!("Tamamlandı").to_string(),
				}))
				.child(h_flex().gap_2().items_center().children(Open).children(Undo).children(Own).child(div().flex_1()).child(Dismiss))
		}
		Stage::Result(Outcome::Cancelled) => Shell
			.child(h_flex().gap_2().items_center().child(div().flex_1().min_w_0().child(Title(L::CircleSlash, P.text_secondary, V.title.clone()))).child(Dismiss))
			.child(div().text_xs().text_color(P.text_secondary).child(t!("İptal edildi"))),
		Stage::Asking => Shell
			.border_color(asking_color().opacity(0.8))
			.child(h_flex().gap_2().items_center().child(div().flex_1().min_w_0().child(Title(L::TriangleAlert, asking_color(), V.title.clone()))).child(Cancel))
			.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(waiting_text()))
			.child(div().text_xs().text_color(P.text_secondary).child(question_text(V)))
			.child(h_flex().gap_2().flex_wrap().children(answer_buttons(Ops, P, V, Chosen))),
		_ => running_card(Ops, P, V, Shell, Cancel),
	}

}

fn running_card(Ops: &Entity<Ops>, P: &Palette, V: &OpView, Shell: Stateful<Div>, Cancel: AnyElement) -> Stateful<Div> {

	let Id = V.id as usize;
	let Vid = V.id;
	let Accent = if V.paused { P.text_tertiary } else { P.accent };
	let Fold = {
		let Ops = Ops.clone();
		icon_button(("card-fold", Id), P, if V.collapsed { L::ChevronUp } else { L::ChevronDown }, if V.collapsed { t!("Genişlet") } else { t!("Küçült") }, move |_, Cx| {
			Ops.update(Cx, |O, Cx| O.toggle_collapsed(Vid, Cx))
		})
	};
	let Pause = {
		let Ops = Ops.clone();
		icon_button(("card-pause", Id), P, if V.paused { L::Play } else { L::Pause }, if V.paused { t!("Devam et") } else { t!("Duraklat") }, move |_, Cx| {
			Ops.update(Cx, |O, Cx| O.toggle_pause(Vid, Cx))
		})
	};
	let Pct = V.frac.map(|F| crate::i18n::pct(F * 100.0)).unwrap_or_default();
	let Speed = V.pace.speed.filter(|S| *S >= 1.0).map(speed_text);
	let Eta = V.pace.eta_secs.map(eta_text);

	if V.collapsed {
		let Pace = [Some(Pct), Speed, Eta].into_iter().flatten().collect::<Vec<_>>().join(" · ");
		let Pace = if V.paused { t!("Duraklatıldı").to_string() } else { Pace };
		return Shell
			.p_2()
			.child(
				h_flex()
					.gap_2()
					.items_center()
					.child(Icon::new(L::LoaderCircle).size(icon::SM).text_color(Accent))
					.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_xs().text_color(P.text_secondary).child(Pace))
					.child(bar(P, V.frac, Accent, Some(56.)))
					.child(Fold)
					.child(Cancel),
			);
	}

	let Current = V.current.clone().map(|c| xfer::middle_truncate(&c, 44));
	let Totals = V.bytes.map(bytes_text);
	let Pace = [Speed, Eta].into_iter().flatten().collect::<Vec<_>>().join(" · ");
	let Bars = (!V.bars.is_empty()).then(|| {
		h_flex().h(px(20.)).gap(px(2.)).items_end().children(V.bars.iter().map(|B| {
			div().w(px(5.)).h(px(20. * B.max(0.07))).rounded(px(1.5)).bg(Accent).opacity(0.35 + 0.65 * B)
		}))
	});
	Shell
		.child(
			h_flex()
				.gap_2()
				.items_center()
				.child(Icon::new(L::LoaderCircle).size(icon::SM).text_color(Accent))
				.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_sm().font_weight(FontWeight::SEMIBOLD).child(V.title.clone()))
				.child(Fold),
		)
		.children(Current.map(|c| div().text_xs().text_color(P.text_secondary).overflow_hidden().whitespace_nowrap().child(c)))
		.child(h_flex().gap_2().items_center().child(div().flex_1().child(bar(P, V.frac, Accent, None))).child(div().w(px(36.)).text_xs().text_right().child(Pct)))
		.child(
			h_flex()
				.gap_2()
				.text_xs()
				.text_color(P.text_secondary)
				.child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(Totals.unwrap_or_default()))
				.child(div().flex_shrink_0().child(if V.paused { t!("Duraklatıldı").to_string() } else { Pace })),
		)
		.child(h_flex().gap_2().items_end().child(div().flex_1().children(Bars)).when(!V.cloud_transfer, |D| D.child(Pause)).child(Cancel))

}

#[cfg(test)]
mod tests {
	use super::{RingCache, Surface, bytes_text, is_primary, offered_primary, question_in_dialog, ring_picture, speed_text, surface};
	use crate::settings::TransferProgress;
	use gpui::rgb;
	use fw_core::{format, transfer as xfer};
	use std::sync::Arc;

	#[test]
	fn exactly_the_answer_the_setting_names_is_highlighted() {

		use crate::settings::ConflictPrimary as C;
		use fw_win::fastcopy::Resolve as R;
		for (Chosen, Want) in [(C::KeepBoth, R::KeepBoth), (C::Replace, R::Replace), (C::Skip, R::Skip)] {
			let Lit: Vec<R> = [R::Replace, R::Skip, R::KeepBoth].into_iter().filter(|r| is_primary(r, Chosen)).collect();
			assert_eq!(Lit, vec![Want], "{Chosen:?}");
		}
		assert_eq!(C::default(), C::KeepBoth, "off by default: Keep both stays the highlighted answer, as before");
		assert_eq!([C::KeepBoth, C::Replace, C::Skip].map(|c| offered_primary(c, true)), [C::KeepBoth, C::KeepBoth, C::Skip]);
		assert_eq!([C::KeepBoth, C::Replace, C::Skip].map(|c| offered_primary(c, false)), [C::KeepBoth, C::Replace, C::Skip]);

	}

	#[test]
	fn the_setting_picks_where_the_progress_goes() {

		use TransferProgress::{FloatingCard, StatusBar, StatusCenter};
		assert_eq!(surface(StatusBar, true, false), Surface::Strip);
		assert_eq!(surface(FloatingCard, true, false), Surface::Card);
		assert_eq!(surface(StatusCenter, true, false), Surface::Nothing);
		assert_eq!(surface(StatusBar, false, false), Surface::Card);
		assert_eq!(surface(FloatingCard, false, false), Surface::Card);
		assert_eq!(surface(StatusCenter, false, false), Surface::Nothing);
		for M in [StatusBar, FloatingCard, StatusCenter] {
			assert_eq!(surface(M, true, true), Surface::Nothing);
		}

	}

	#[test]
	fn a_question_opens_its_dialog_at_once_only_where_nothing_else_can_ask_it() {

		use TransferProgress::{FloatingCard, StatusBar, StatusCenter};
		assert!(question_in_dialog(StatusCenter, false, true));
		assert!(!question_in_dialog(StatusBar, false, true), "the strip asks in its own window");
		assert!(!question_in_dialog(FloatingCard, false, true));
		for Mode in [StatusBar, FloatingCard, StatusCenter] {
			assert!(question_in_dialog(Mode, false, false), "{Mode:?}");
		}

	}

	#[test]
	fn the_dialog_setting_opens_the_question_in_the_dialog_wherever_progress_shows() {

		use TransferProgress::{FloatingCard, StatusBar, StatusCenter};
		for Mode in [StatusBar, FloatingCard, StatusCenter] {
			for AskingWindow in [true, false] {
				assert!(question_in_dialog(Mode, true, AskingWindow), "{Mode:?}, asking window: {AskingWindow}");
			}
		}
		assert!(!crate::settings::Settings::default().conflict_in_dialog, "off by default");
		assert_eq!(surface(StatusBar, true, false), Surface::Strip);
		assert_eq!(surface(FloatingCard, true, false), Surface::Card);

	}

	#[test]
	fn a_full_ring_cache_hands_back_what_it_gave_up() {

		let Pic = || Arc::new(gpui::RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))]));
		let mut c = RingCache::default();
		let A = c.get((1, 0, 0), 2, Pic);
		let B = c.get((2, 0, 0), 2, Pic);
		let Again = c.get((1, 0, 0), 2, || panic!("made twice"));
		assert!(Arc::ptr_eq(&A, &Again) && c.retired.is_empty());
		let _new = c.get((3, 0, 0), 2, Pic);
		assert_eq!(c.retired.len(), 2);
		assert!(c.retired.iter().any(|r| Arc::ptr_eq(r, &A)) && c.retired.iter().any(|r| Arc::ptr_eq(r, &B)));
		assert_eq!(c.pictures.len(), 1);

	}

	#[test]
	fn speeds_are_in_the_apps_own_sizes() {

		let S = speed_text(46_137_344.0);
		assert!(S.contains("MB") && S.contains('/') && !S.ends_with('/'), "{S}");
		assert_eq!(bytes_text((0, 1024)), format!("{} / {}", format::size(0), format::size(1024)));

	}

	#[test]
	fn every_ring_picture_is_what_it_says() {

		let A = ring_picture(rgb(0x0078D4).into(), 0, xfer::RING_STEPS);
		let B = ring_picture(rgb(0x0078D4).into(), 0, xfer::RING_STEPS);
		assert!(Arc::ptr_eq(&A, &B), "made once per colour and arc");
		let c = ring_picture(rgb(0x0078D4).into(), 0, 10);
		assert!(!Arc::ptr_eq(&A, &c));
		let D = ring_picture(rgb(0xFF0000).into(), 0, xfer::RING_STEPS);
		assert!(!Arc::ptr_eq(&A, &D), "another colour is another picture");

	}
}
