use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, div, px};
use fw_ui::{Icon, IconName as L, h_flex, v_flex};
use fw_win::sysstatus::netspeed::Rate;

use super::look::Palette;
use super::plan;
use crate::transfer_view::speed_text;

const KB: u64 = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texts {
	pub down: String,
	pub up: String,
}

impl Texts {
	pub fn of(Rate: Rate) -> Texts {
		Texts { down: text(Rate.down), up: text(Rate.up) }
	}

	pub fn tip(&self) -> String {
		crate::t!("İndirme {down}, yükleme {up}").replace("{down}", &self.down).replace("{up}", &self.up)
	}
}

fn text(Bytes: u64) -> String {

	let Shown = speed_text(Bytes.max(KB) as f64);
	match Shown.split_once(' ') {
		Some((_, Unit)) if Bytes < KB => format!("0 {Unit}"),
		_ => Shown,
	}

}

pub fn on(Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_network_speed)
}

pub fn button_width() -> f32 {
	plan::network_speed_button(&text(1000 * KB))
}

pub fn lines(Speed: &Texts, Pal: Palette, K: f32) -> AnyElement {

	let Line = |icon: L, Text: &str| {
		h_flex()
			.justify_between()
			.child(Icon::new(icon).size(px(plan::SPEED_ARROW * K)).text_color(Pal.text_secondary().hsla()))
			.child(div().whitespace_nowrap().text_size(px(plan::SPEED_SIZE * K)).line_height(px(plan::SPEED_LINE * K)).child(Text.to_string()))
	};
	v_flex().flex_1().text_color(Pal.text().hsla()).child(Line(L::ArrowDown, &Speed.down)).child(Line(L::ArrowUp, &Speed.up)).into_any_element()

}

#[cfg(test)]
mod tests {
	use super::{KB, Rate, Texts, text};

	#[test]
	fn a_speed_below_a_kilobyte_is_nought_and_others_are_in_the_apps_sizes() {

		for Idle in [0, 1, 512, KB - 1] {
			assert!(text(Idle).starts_with("0 "), "{}", text(Idle));
		}
		assert!(text(KB).starts_with('1'), "{}", text(KB));
		assert!(text(340 * KB).starts_with("34"), "{}", text(340 * KB));
		assert!(text(0).contains('/'), "a speed, not a size: {}", text(0));

	}

	#[test]
	fn no_speed_is_longer_than_the_one_the_button_is_measured_for() {
		crate::dock_page::while_turkish(|| {
			let Widest = text(1000 * KB).chars().count();
			for Bytes in (0..40).flat_map(|P| [1u64 << P, (1 << P) * 10 - 1, (1 << P) * 1000 - 1]) {
				assert!(text(Bytes).chars().count() <= Widest, "{}", text(Bytes));
			}
		});
	}

	#[test]
	fn the_tooltip_names_both_directions() {
		crate::dock_page::while_turkish(|| {
			let Tip = Texts::of(Rate { down: 5 * KB * KB, up: 0 }).tip();
			assert_eq!(Tip.replace("5.00", "5,00"), "İndirme 5,00 MB/sn, yükleme 0 KB/sn");
		});
	}
}
