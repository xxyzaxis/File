use std::rc::Rc;

use fw_ui::IconName as L;
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::size_live as live;

use crate::settings::{self, Settings};
use crate::settings_view::{SliderSpec, button, card as setting_card, hg_focus, slider_dragged, slider_for, slider_frozen, switch};
use crate::t;
use crate::theme::Palette;

const ID_SIDE_SIZE: usize = 6;
const ID_OTHER_SIZE: usize = 8;

const MIN_PCT: u8 = (live::MIN / 10) as u8;
const MAX_PCT: u8 = (live::MAX / 10) as u8;
const STEP_PCT: u8 = (live::STEP / 10) as u8;

fn pct_to_pos(Val: u8) -> u8 {

	let Clamped = Val.clamp(MIN_PCT, MAX_PCT);
	((Clamped - MIN_PCT) + STEP_PCT / 2) / STEP_PCT

}

fn pos_to_pct(Pos: u8) -> u8 {
	(MIN_PCT + Pos.saturating_mul(STEP_PCT)).min(MAX_PCT)
}

#[derive(Clone, Copy)]
struct Follower {
	slider: usize,
	reset_id: &'static str,
	switch_id: &'static str,
	title: &'static str,
	desc: &'static str,
	same_label: &'static str,
	same: fn(&Settings) -> bool,
	set_same: fn(&mut Settings, bool),
	size: fn(&Settings) -> u8,
	set_size: fn(&mut Settings, u8),
}

fn side() -> Follower {
	Follower {
		slider: ID_SIDE_SIZE,
		reset_id: "dock-side-size-reset",
		switch_id: "dock-side-same",
		title: t!("Yan ada boyutu"),
		desc: t!("Sol ve sağ adaların boyutunu Dock'tan bağımsız olarak ayarlayın."),
		same_label: t!("Dock ile aynı"),
		same: |S| S.dock_side_same,
		set_same: |S, V| S.dock_side_same = V,
		size: |S| S.dock_side_size,
		set_size: |S, V| S.dock_side_size = V,
	}
}

fn other_monitors() -> Follower {
	Follower {
		slider: ID_OTHER_SIZE,
		reset_id: "dock-other-size-reset",
		switch_id: "dock-other-same",
		title: t!("Diğer ekranlarda Dock boyutu"),
		desc: t!("Ana ekran dışındaki ekranlardaki Dock'un boyutunu ayrıca ayarlayın."),
		same_label: t!("Ana ekranla aynı"),
		same: |S| S.dock_other_same,
		set_same: |S, V| S.dock_other_same = V,
		size: |S| S.dock_other_size,
		set_size: |S, V| S.dock_other_size = V,
	}
}

fn shown_pct(S: &Settings, F: Follower) -> u8 {
	if (F.same)(S) {
		((u32::from(S.dock_size.permille()) + 5) / 10).clamp(u32::from(MIN_PCT), u32::from(MAX_PCT)) as u8
	} else {
		(F.size)(S).clamp(MIN_PCT, MAX_PCT)
	}
}

pub(crate) fn card(P: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let side = follower_card(P, S, side(), Cx);
	let Other = follower_card(P, S, other_monitors(), Cx);
	v_flex().w_full().gap_2().child(side).child(Other).into_any_element()

}

fn follower_card(P: &Palette, S: &Settings, F: Follower, Cx: &mut App) -> AnyElement {

	let LiveDock = S.dock_enabled;
	let Same = (F.same)(S);
	let SliderLive = LiveDock && !Same;
	let Pct = shown_pct(S, F);
	let Pos = pct_to_pos(Pct);

	let Track = if SliderLive {
		let Focus = hg_focus(Cx, F.slider);
		let Dragging = slider_dragged(Cx, F.slider);
		let Spec = SliderSpec {
			id: F.slider,
			max: live::POSITIONS,
			big: 4,
			get: Rc::new(move |Cx| pct_to_pos((F.size)(Cx.global::<Settings>()))),
			apply: Rc::new(move |Pos, Cx| {
				let Next = pos_to_pct(Pos);
				if (F.size)(Cx.global::<Settings>()) != Next {
					settings::update_live(Cx, move |S| (F.set_size)(S, Next));
				}
			}),
			release: Some(Rc::new(|Cx| settings::update(Cx, |_| {}))),
		};
		slider_for(Spec, P, Pos, Focus, Dragging)
	} else {
		slider_frozen(P, Pos, live::POSITIONS)
	};

	let ResetBtn: AnyElement = if SliderLive {
		button(F.reset_id, P, t!("Sıfırla"), move |_, Cx| {
			if (F.size)(Cx.global::<Settings>()) != 100 {
				settings::update(Cx, move |S| (F.set_size)(S, 100));
			}
		})
	} else {
		div()
			.h(px(30.))
			.px_3()
			.flex()
			.items_center()
			.rounded(crate::theme::RADIUS_SM)
			.border_1()
			.border_color(P.border)
			.text_sm()
			.text_color(P.text_secondary)
			.opacity(0.45)
			.child(t!("Sıfırla"))
			.into_any_element()
	};

	let NextSame = !Same;
	let SameToggle: AnyElement = if LiveDock {
		switch(F.switch_id, P, Same, move |_, Cx| settings::update(Cx, move |S| (F.set_same)(S, NextSame)))
	} else {
		div().opacity(0.45).child(switch(F.switch_id, P, Same, |_, _| {})).into_any_element()
	};

	let Control = v_flex()
		.gap_1p5()
		.items_end()
		.child(
			h_flex()
				.gap_3()
				.items_center()
				.child(Track)
				.child(
					div()
						.w(px(44.))
						.flex_shrink_0()
						.text_right()
						.text_sm()
						.text_color(P.text_secondary)
						.when(!SliderLive, |D| D.opacity(0.5))
						.child(crate::i18n::pct(f32::from(Pct))),
				)
				.child(ResetBtn),
		)
		.child(
			h_flex()
				.gap_2()
				.items_center()
				.child(div().text_xs().text_color(P.text_secondary).child(F.same_label))
				.child(SameToggle),
		)
		.into_any_element();

	let El = setting_card(P, L::Maximize, F.title, Some(F.desc), Control);
	if LiveDock {
		El
	} else {
		div().opacity(0.55).child(El).into_any_element()
	}

}

#[cfg(test)]
mod tests {
	use super::{ID_OTHER_SIZE, ID_SIDE_SIZE, pct_to_pos, pos_to_pct};

	#[test]
	fn slider_id_is_after_dock_size() {

		assert!(ID_SIDE_SIZE > super::super::size_slider::SLIDER_ID);
		assert!(ID_OTHER_SIZE > super::super::size_slider::SLIDER_ID && ID_OTHER_SIZE != ID_SIDE_SIZE);

	}

	#[test]
	fn side_size_slider_positions_round_trip() {

		for Pct in (super::MIN_PCT..=super::MAX_PCT).step_by(usize::from(super::STEP_PCT)) {
			let Pos = pct_to_pos(Pct);
			assert_eq!(pos_to_pct(Pos), Pct);
		}
		assert_eq!(pct_to_pos(super::MAX_PCT), super::live::POSITIONS);

	}
}
