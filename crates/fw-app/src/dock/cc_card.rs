use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use super::cc_model::{self, Quick, Words};
use crate::settings::{self, Settings};
use crate::settings_view::{card_body, shell};
use crate::t;
use crate::theme::Palette;

fn desc() -> &'static str {
	t!("İşaretli olanlar panelde görünür; gizlemek ya da geri getirmek için üzerine tıklayın. Bilgisayarda olmayan bir şey (pil, Wi-Fi) zaten gösterilmez.")
}

pub(crate) fn card(P: &Palette, S: &Settings, Live: bool) -> Div {

	let words = Words::current();
	let (Accent, Border, Hover, Pressed, Secondary) = (P.accent, P.border, P.hover, P.pressed, P.text_secondary);
	let Chip = |Key: &'static str, Label: &'static str| -> AnyElement {
		let Shown = !S.dock_cc_hidden.iter().any(|H| H == Key);
		h_flex()
			.id(SharedString::from(format!("dock-cc-part-{Key}")))
			.h(px(28.))
			.px_2p5()
			.gap_1p5()
			.items_center()
			.rounded(crate::theme::RADIUS_SM)
			.border_1()
			.border_color(if Shown { Accent } else { Border })
			.bg(Hover)
			.text_sm()
			.when(!Shown, |D| D.text_color(Secondary))
			.child(Icon::new(if Shown { L::Check } else { L::EyeOff }).size(icon::SM))
			.child(Label)
			.when(Live, |D| {
				D.cursor_pointer().hover(move |D| D.bg(Pressed)).on_click(move |_, _, Cx| settings::update(Cx, move |S| S.dock_cc_hidden = cc_model::with_hidden(&S.dock_cc_hidden, Key, Shown)))
			})
			.into_any_element()
	};
	let Group = |Title: &'static str, Chips: Vec<AnyElement>| {
		v_flex().pl(px(50.)).pr_4().pb_3().gap_2().child(div().text_xs().text_color(Secondary).child(Title)).child(h_flex().flex_wrap().gap_2().children(Chips))
	};
	let Parts: Vec<AnyElement> = cc_model::PARTS.into_iter().map(|Key| Chip(Key, cc_model::part_name(Key, words))).collect();
	let quick: Vec<AnyElement> = Quick::ALL.into_iter().map(|Q| Chip(Q.key(), Q.name(words))).collect();
	let Inner = v_flex()
		.child(card_body(P, L::SlidersHorizontal, t!("Denetim merkezinde gösterilenler").into(), Some(desc().into()), None))
		.child(Group(t!("Kartlar ve döşemeler"), Parts))
		.child(Group(t!("Hızlı düğmeler"), quick));
	shell(P).child(if Live { Inner } else { Inner.opacity(0.55) })

}
