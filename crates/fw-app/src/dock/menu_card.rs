use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::appmenu::{self as model, Fixed, Hideable};

use super::app_menu::fixed_label;
use crate::settings::{self, Settings};
use crate::settings_view::{card_body, shell};
use crate::t;
use crate::theme::Palette;

fn title() -> &'static str {
	t!("Sağ tık menüsünde gösterilenler")
}

fn desc() -> &'static str {
	t!("İşaretli satırlar simgelerin sağ tık menüsünde görünür; gizlemek ya da geri getirmek için üzerine tıklayın. Bir uygulamaya uymayan satır zaten gösterilmez.")
}

fn name(Row: Hideable) -> String {

	let Text = |F: Fixed| fixed_label(F, "").1;
	match Row {
		Hideable::RunAsAdmin => Text(Fixed::RunAsAdmin),
		Hideable::OpenLocation => Text(Fixed::OpenLocation),
		Hideable::DockPin => format!("{} / {}", Text(Fixed::Pin), Text(Fixed::Unpin)),
		Hideable::StartPin => format!("{} / {}", Text(Fixed::PinStart), Text(Fixed::UnpinStart)),
		Hideable::Properties => Text(Fixed::Properties),
		Hideable::Monitor => t!("Monitörde aç").to_string(),
		Hideable::Fit => Text(Fixed::FitToScreen),
		Hideable::Close => Text(Fixed::CloseWindow),
		Hideable::EndTask => Text(Fixed::EndTask),
	}

}

pub(crate) fn card(P: &Palette, S: &Settings, Live: bool) -> Div {

	let (Accent, Border, Hover, Pressed, Secondary) = (P.accent, P.border, P.hover, P.pressed, P.text_secondary);
	let Chips = Hideable::ALL.into_iter().map(|Row| {
		let Shown = !S.dock_app_menu_hidden.iter().any(|H| H == Row.key());
		h_flex()
			.id(SharedString::from(format!("dock-menu-row-{}", Row.key())))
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
			.child(name(Row))
			.when(Live, |D| {
				D.cursor_pointer()
					.hover(move |D| D.bg(Pressed))
					.on_click(move |_, _, Cx| settings::update(Cx, move |S| S.dock_app_menu_hidden = model::with_hidden(&S.dock_app_menu_hidden, Row, Shown)))
			})
	});
	let Inner = v_flex()
		.child(card_body(P, L::ListChecks, title().into(), Some(desc().into()), None))
		.child(h_flex().pl(px(50.)).pr_4().pb_3().flex_wrap().gap_2().children(Chips));
	shell(P).child(if Live { Inner } else { Inner.opacity(0.55) })

}

#[cfg(test)]
mod tests {
	use super::{Hideable, desc, name, title};
	use crate::dock_page::while_turkish;

	#[test]
	fn the_card_has_its_texts_in_english_and_every_row_a_name_of_its_own() {
		while_turkish(|| {
			let Has = |Text: &str| crate::i18n_en::EN.iter().any(|(K, _)| *K == Text);
			assert!(Has(title()) && Has(desc()));
			let Names: std::collections::HashSet<String> = Hideable::ALL.into_iter().map(name).collect();
			assert_eq!(Names.len(), Hideable::ALL.len(), "two rows read the same: {Names:?}");
			assert_eq!(name(Hideable::DockPin), "Dock'a sabitle / Dock'tan kaldır");
			assert_eq!(name(Hideable::Monitor), "Monitörde aç");
		});
	}
}
