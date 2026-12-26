use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex};

use crate::settings::{self, Settings};
use crate::settings_nav::{Place, Sub};
use crate::t;
use crate::theme::{self, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
	Seasonal,
	Background,
	LiveWallpaper,
	HelperUpdate,
}

const OFFER_SEASONAL: bool = false;

fn season_stamp() -> Option<String> {
	crate::seasonal::season_now().map(|S| format!("{}-{:02}-{:02}", S.first.0, S.first.1, S.first.2))
}

pub fn due(S: &Settings, HelperOutdated: bool) -> Option<Notice> {

	if HelperOutdated {
		return Some(Notice::HelperUpdate);
	}
	if S.live_wallpaper_notice_due {
		return Some(Notice::LiveWallpaper);
	}
	if S.background_notice_due {
		return Some(Notice::Background);
	}
	if OFFER_SEASONAL && !S.seasonal_decor && season_stamp().is_some_and(|Stamp| S.seasonal_strip_seen != Stamp) {
		return Some(Notice::Seasonal);
	}
	None

}

impl Notice {
	fn texts(self) -> (L, &'static str, &'static str) {
		match self {
			Notice::HelperUpdate => (
				L::ShieldCheck,
				t!("Yönetici yardımcısı için bir güvenlik güncellemesi var. Güncellemek için Windows bir kez izin soracak."),
				t!("Yardımcıyı kapat"),
			),
			Notice::Seasonal => (L::Sparkles, t!("Yılbaşı süsleri hazır: Dock'ta kar, arama kutularında buz. Açmak ister misin?"), t!("Süsleri aç")),
			Notice::Background => (
				L::Zap,
				t!("foldwick artık pencere kapanınca arka planda hazır bekliyor, böylece klasörler birkaç kat hızlı açılıyor. Bildirim alanında simgesi durur."),
				t!("Arka planı kapat"),
			),
			Notice::LiveWallpaper => (
				L::Layers,
				t!("Hareketli bir duvar kâğıdı programı çalıştığı için “Hareketli duvar kâğıtlarıyla çalış” açıldı: duvar kâğıdı simgelerin arkasında görünür."),
				t!("Desteği kapat"),
			),
		}
	}

	fn place(self) -> Place {
		Place::sub(match self {
			Notice::Seasonal => Sub::GeneralSeasonal,
			Notice::Background => Sub::WindowsStartup,
			Notice::LiveWallpaper => Sub::Desktop,
			Notice::HelperUpdate => Sub::Admin,
		})
	}

	fn answer(self, Off: bool, S: &mut Settings) {
		match self {
			Notice::Seasonal => {
				if let Some(Stamp) = season_stamp() {
					S.seasonal_strip_seen = Stamp;
				}
				if Off {
					S.seasonal_decor = true;
				}
			}
			Notice::Background => {
				S.background_notice_due = false;
				if Off {
					S.run_in_background = false;
					if !S.tips_done.iter().any(|T| T == "background") {
						S.tips_done.push("background".into());
					}
				}
			}
			Notice::LiveWallpaper => {
				S.live_wallpaper_notice_due = false;
				if Off {
					S.desktop_live_wallpaper = false;
				}
			}
			Notice::HelperUpdate => {}
		}
	}
}

fn act_on_helper(Update: bool, Cx: &mut App) {

	crate::admin_helper::OUTDATED.store(false, std::sync::atomic::Ordering::Relaxed);
	if !crate::admin_helper::busy() {
		crate::admin_helper::toggle(Update, Cx);
	}

}

pub fn strip(P: &Palette, Cx: &mut App) -> Option<AnyElement> {

	let P = *P;
	let Notice = due(Cx.global::<Settings>(), crate::admin_helper::OUTDATED.load(std::sync::atomic::Ordering::Relaxed))?;
	let (icon, Text, OffLabel) = Notice.texts();
	if Notice == Notice::HelperUpdate {
		return Some(
			h_flex()
				.flex_shrink_0()
				.px_3()
				.py_1()
				.gap_2()
				.items_center()
				.border_t_1()
				.border_color(P.divider)
				.text_xs()
				.text_color(P.text_secondary)
				.child(Icon::new(icon).size(icon::XS).text_color(P.accent))
				.child(div().flex_1().min_w_0().child(Text))
				.child(notice_button("helper-update", t!("Güncelle"), true, P).on_click(|_, _, Cx| act_on_helper(true, Cx)))
				.child(notice_button("helper-off", OffLabel, false, P).on_click(|_, _, Cx| act_on_helper(false, Cx)))
				.into_any_element(),
		);
	}
	let Button = move |Id: &'static str, Label: &'static str, Accent: bool| notice_button(Id, Label, Accent, P);
	Some(
		h_flex()
			.flex_shrink_0()
			.px_3()
			.py_1()
			.gap_2()
			.items_center()
			.border_t_1()
			.border_color(P.divider)
			.text_xs()
			.text_color(P.text_secondary)
			.child(Icon::new(icon).size(icon::XS).text_color(P.accent))
			.child(div().flex_1().min_w_0().child(Text))
			.when(Notice == Notice::Seasonal, |D| D.child(Button("notice-offer", OffLabel, true).on_click(move |_, _, Cx| settings::update(Cx, |S| Notice.answer(true, S)))))
			.child(Button("notice-ok", t!("Tamam"), Notice != Notice::Seasonal).on_click(move |_, _, Cx| settings::update(Cx, |S| Notice.answer(false, S))))
			.child(Button("notice-settings", t!("Ayarlar"), false).on_click(move |_, _, Cx| {
				settings::update(Cx, |S| Notice.answer(false, S));
				crate::settings_view::open_place(Notice.place(), Cx);
			}))
			.when(Notice != Notice::Seasonal, |D| D.child(Button("notice-off", OffLabel, false).on_click(move |_, _, Cx| settings::update(Cx, |S| Notice.answer(true, S)))))
			.into_any_element(),
	)

}

fn notice_button(Id: &'static str, Label: &'static str, Accent: bool, P: Palette) -> Stateful<Div> {
	div()
		.id(Id)
		.px_2()
		.py_0p5()
		.flex_shrink_0()
		.rounded(theme::RADIUS_SM)
		.cursor_pointer()
		.when(Accent, |D| D.text_color(P.accent))
		.hover(|St| St.bg(P.hover))
		.child(Label)
}

#[cfg(test)]
mod tests {
	use super::{Notice, due};
	use crate::settings::Settings;

	#[test]
	fn a_notice_waits_until_it_is_answered_and_the_live_wallpaper_one_comes_first() {

		let mut S = Settings::default();
		S.seasonal_strip_seen = super::season_stamp().unwrap_or_default();
		assert_eq!(due(&S, false), None);
		S.background_notice_due = true;
		S.live_wallpaper_notice_due = true;
		assert_eq!(due(&S, false), Some(Notice::LiveWallpaper));
		Notice::LiveWallpaper.answer(true, &mut S);
		assert!(!S.desktop_live_wallpaper, "its off button turns the support off");
		assert_eq!(due(&S, false), Some(Notice::Background));
		Notice::Background.answer(false, &mut S);
		assert_eq!(due(&S, false), None);
		assert!(S.run_in_background, "Tamam keeps what was turned on");

	}

	#[test]
	fn turning_the_background_off_from_its_notice_settles_the_tip_too() {

		let mut S = Settings::default();
		S.background_notice_due = true;
		Notice::Background.answer(true, &mut S);
		assert!(!S.run_in_background);
		assert!(S.tips_done.iter().any(|t| t == "background"));

	}

	#[test]
	fn the_seasonal_strip_offers_the_decorations_once() {

		let mut S = Settings::default();
		assert!(!S.seasonal_decor);
		if !super::OFFER_SEASONAL || super::season_stamp().is_none() {
			assert_eq!(due(&S, false), None, "no offer");
			return;
		}
		assert_eq!(due(&S, false), Some(Notice::Seasonal));
		Notice::Seasonal.answer(true, &mut S);
		assert!(S.seasonal_decor);
		assert_eq!(due(&S, false), None);
		let mut S = Settings::default();
		Notice::Seasonal.answer(false, &mut S);
		assert!(!S.seasonal_decor, "Tamam leaves them off");
		assert_eq!(due(&S, false), None);

	}

	#[test]
	fn an_outdated_helper_comes_before_every_other_notice() {

		let mut S = Settings::default();
		S.live_wallpaper_notice_due = true;
		assert_eq!(due(&S, true), Some(Notice::HelperUpdate));
		assert_eq!(due(&S, false), Some(Notice::LiveWallpaper));

	}
}
