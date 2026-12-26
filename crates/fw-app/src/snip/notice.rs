use std::sync::Arc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use super::finish::{self, Made};
use super::plan::{self, Headline, Outcome, TextRead};
use crate::dock::look::Palette;
use crate::dock::panel_parts::Look;
use crate::glass_watch::{self, PopupGlass};
use crate::t;

pub struct NoticeView {
	outcome: Outcome,
	png: Option<Arc<Vec<u8>>>,
	hwnd: isize,
	dark: bool,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	started: Instant,
	hovered: bool,
	saving: bool,
	text: Option<TextRead>,
	_tasks: Vec<Task<()>>,
}

fn headline_text(H: Headline) -> &'static str {
	match H {
		Headline::Copied => t!("Panoya kopyalandı"),
		Headline::CopiedAndSaved => t!("Panoya kopyalandı ve kaydedildi"),
		Headline::SavedOnly => t!("Kaydedildi"),
		Headline::NotCopied => t!("Panoya kopyalanamadı"),
		Headline::Failed => t!("Alıntı alınamadı"),
	}
}

fn text_headline(T: &TextRead) -> Option<&'static str> {
	match T {
		TextRead::Reading => None,
		TextRead::Copied { .. } => Some(t!("Metin panoya kopyalandı")),
		TextRead::Empty => Some(t!("Alıntıda metin bulunamadı")),
		TextRead::NoLanguage | TextRead::Failed => Some(t!("Metin okunamadı")),
	}
}

fn subtitle(O: &Outcome, Saving: bool, Text: Option<&TextRead>) -> String {

	if Saving {
		return t!("Kaydediliyor…").to_string();
	}
	match Text {
		Some(TextRead::Reading) => return t!("Metin okunuyor…").to_string(),
		Some(TextRead::Copied { first_line: FirstLine }) => return FirstLine.clone(),
		Some(TextRead::NoLanguage) => return t!("Windows'ta OCR dili yüklü değil").to_string(),
		_ => {}
	}
	match (&O.saved, O.size) {
		(Some(Ok(Path)), _) => Path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default(),
		(Some(Err(_)), _) => t!("Dosya kaydedilemedi").to_string(),
		(None, Some((W, H))) => plan::size_text(W as i32, H as i32),
		(None, None) => String::new(),
	}

}

impl NoticeView {
	pub fn new(Made: Made, Window: &mut Window, _cx: &mut Context<Self>) -> Self {
		NoticeView {
			outcome: Made.outcome,
			png: Made.png,
			hwnd: crate::look::window::hwnd_of(Window),
			dark: fw_win::accent::system_is_dark(),
			popup: None,
			_watch: None,
			started: Instant::now(),
			hovered: false,
			saving: false,
			text: None,
			_tasks: Vec::new(),
		}
	}

	pub fn begin(&mut self, Cx: &mut Context<Self>) {

		self.started = Instant::now();
		if self.popup.is_none() && self.hwnd != 0 {
			if !crate::dock::look::plain() {
				crate::glass::keep_out_of_capture(self.hwnd);
			}
			self.popup = Some(PopupGlass::start_dock_panel(self.hwnd, self.dark));
			self._watch = Some(glass_watch::watch(Cx, |T: &mut NoticeView| T.popup.as_mut()));
		}
		let Timer = Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(Duration::from_millis(200)).await;
				let Ok(Over) = This.update(Cx, |T, _| {
					let Hovered = T.hovered && fw_win::snip::place::cursor_over(T.hwnd);
					plan::notice_expired(T.started.elapsed().as_millis() as u64, Hovered, T.saving || T.reading())
				}) else {
					break;
				};
				if Over {
					Cx.update(super::close_notice);
					break;
				}
			}
		});
		self._tasks.push(Timer);
		Cx.notify();

	}

	pub fn release_glass(&mut self) {

		self._watch = None;
		if let Some(mut G) = self.popup.take() {
			G.release();
		}

	}

	fn reading(&self) -> bool {
		self.text == Some(TextRead::Reading)
	}

	fn copy_text(&mut self, Cx: &mut Context<Self>) {

		let Some(Png) = self.png.clone() else { return };
		if self.reading() {
			return;
		}
		self.text = Some(TextRead::Reading);
		Cx.notify();
		super::work_begin();
		let (Tx, Rx) = futures::channel::oneshot::channel();
		let Spawned = std::thread::Builder::new().name("fw-snip-ocr".into()).spawn(move || {
			let _ = Tx.send(fw_win::ocr::recognize_encoded(&Png));
		});
		if Spawned.is_err() {
			self.text = Some(TextRead::Failed);
			Cx.defer(super::work_end);
			return;
		}
		Cx.spawn(async move |This, Cx| {
			let Read = Rx.await.unwrap_or_else(|_| Err(fw_win::ocr::OcrError::Failed("the OCR thread ended".into())));
			let Answer = match Read {
				Ok(Text) if Text.is_empty() => TextRead::Empty,
				Ok(Text) => {
					let All = Text.all();
					let FirstLine = All.lines().next().unwrap_or_default().to_string();
					Cx.update(|Cx| Cx.write_to_clipboard(ClipboardItem::new_string(All)));
					TextRead::Copied { first_line: FirstLine }
				}
				Err(fw_win::ocr::OcrError::NoLanguage) => TextRead::NoLanguage,
				Err(E) => {
					log::warn!("snip: {E}");
					TextRead::Failed
				}
			};
			let _ = This.update(Cx, |T, Cx| {
				T.text = Some(Answer);
				T.started = Instant::now();
				Cx.notify();
			});
			Cx.update(super::work_end);
		})
		.detach();

	}

	fn save(&mut self, Cx: &mut Context<Self>) {

		let Some(Png) = self.png.clone() else { return };
		if self.saving {
			return;
		}
		self.saving = true;
		Cx.notify();
		super::work_begin();
		let (Tx, Rx) = futures::channel::oneshot::channel();
		let Spawned = std::thread::Builder::new().name("fw-snip-save".into()).spawn(move || {
			let _ = Tx.send(finish::save_now(&Png));
		});
		if Spawned.is_err() {
			self.saving = false;
			self.outcome.saved = Some(Err("the save thread could not be started".into()));
			Cx.defer(super::work_end);
			return;
		}
		Cx.spawn(async move |This, Cx| {
			let Result = Rx.await.unwrap_or_else(|_| Err("the save thread ended".to_string()));
			if let Err(E) = &Result {
				log::warn!("snip: the file could not be saved: {E}");
			}
			let _ = This.update(Cx, |T, Cx| {
				T.saving = false;
				T.started = Instant::now();
				T.outcome.saved = Some(Result);
				Cx.notify();
			});
			Cx.update(super::work_end);
		})
		.detach();

	}
}

impl Render for NoticeView {
	fn render(&mut self, _window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let look = Look::of(Palette { mix: if self.dark { 0.0 } else { 1.0 } });
		let Fill = glass_watch::dock_panel_fill(self.dark, self.popup.as_ref().is_none_or(|G| G.fallback()));
		let (Hover, Pressed) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla());
		let Headline = plan::headline(&self.outcome);
		let TextLine = self.text.as_ref().and_then(text_headline);
		let Good = !matches!(Headline, Headline::NotCopied | Headline::Failed) && !matches!(self.text, Some(TextRead::NoLanguage | TextRead::Failed));
		let Offer = plan::offers_save(&self.outcome) && !self.saving;
		let OfferText = plan::offers_text(&self.outcome, self.text.as_ref()) && !self.saving;
		let Mark = if Good { L::Check } else { L::X };
		h_flex()
			.id("snip-notice")
			.font_family(super::ui_font(Cx))
			.size_full()
			.bg(Fill)
			.px(px(12.))
			.gap(px(10.))
			.items_center()
			.text_color(look.pal.text().hsla())
			.on_hover(Cx.listener(|This, On: &bool, _, _| This.hovered = *On))
			.child(
				div()
					.size(px(30.))
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.rounded_full()
					.bg(if Good { look.accent } else { look.pal.field_fill().hsla() })
					.child(Icon::new(Mark).size(icon::MD).text_color(if Good { look.on_accent } else { look.pal.text().hsla() })),
			)
			.child(
				v_flex()
					.flex_1()
					.min_w_0()
					.child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).child(TextLine.unwrap_or(headline_text(Headline))))
					.child(div().truncate().text_size(px(12.)).text_color(look.pal.text_secondary().hsla()).child(subtitle(&self.outcome, self.saving, self.text.as_ref()))),
			)
			.when(OfferText, |D| {
				D.child(
					div()
						.id("snip-copy-text")
						.h(px(30.))
						.px(px(12.))
						.flex()
						.flex_shrink_0()
						.items_center()
						.rounded(px(7.))
						.bg(look.pal.field_fill().hsla())
						.cursor_pointer()
						.hover(move |S| S.bg(Hover))
						.active(move |S| S.bg(Pressed))
						.text_size(px(13.))
						.child(t!("Metni kopyala"))
						.on_click(Cx.listener(|This, _, _, Cx| This.copy_text(Cx))),
				)
			})
			.when(Offer, |D| {
				D.child(
					div()
						.id("snip-save")
						.h(px(30.))
						.px(px(12.))
						.flex()
						.items_center()
						.rounded(px(7.))
						.bg(look.pal.field_fill().hsla())
						.cursor_pointer()
						.hover(move |S| S.bg(Hover))
						.active(move |S| S.bg(Pressed))
						.text_size(px(13.))
						.child(t!("Kaydet"))
						.on_click(Cx.listener(|This, _, _, Cx| This.save(Cx))),
				)
			})
			.child(
				div()
					.id("snip-notice-close")
					.size(px(28.))
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.rounded_full()
					.cursor_pointer()
					.hover(move |S| S.bg(Hover))
					.active(move |S| S.bg(Pressed))
					.child(Icon::new(L::X).size(icon::SM).text_color(look.pal.text_secondary().hsla()))
					.on_click(Cx.listener(|_, _, _, Cx| Cx.defer(super::close_notice))),
			)

	}
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use fw_win::snip::clip::Written;

	use super::{Headline, Outcome, TextRead, headline_text, subtitle, text_headline};

	fn outcome(Saved: Option<Result<PathBuf, String>>) -> Outcome {
		Outcome { size: Some((1280, 720)), copied: Ok(Written::All), saved: Saved, has_png: true }
	}

	#[test]
	fn the_second_line_is_the_size_then_the_file_name_and_says_when_a_save_failed_or_is_going_on() {
		crate::dock_page::while_turkish(|| {
			assert_eq!(subtitle(&outcome(None), false, None), "1280 \u{d7} 720");
			let Saved = outcome(Some(Ok(PathBuf::from("C:\\x\\Ekran alıntısı 2026-11-13 030405.png"))));
			assert_eq!(subtitle(&Saved, false, None), "Ekran alıntısı 2026-11-13 030405.png");
			assert_eq!(subtitle(&outcome(Some(Err("disk".into()))), false, None), "Dosya kaydedilemedi");
			assert_eq!(subtitle(&outcome(None), true, None), "Kaydediliyor…");
			let none = Outcome { size: None, copied: Err("x".into()), saved: None, has_png: false };
			assert_eq!(subtitle(&none, false, None), "");
		});
	}

	#[test]
	fn metni_kopyala_says_what_it_is_doing_and_what_it_found() {
		crate::dock_page::while_turkish(|| {
			let O = outcome(None);
			assert_eq!(subtitle(&O, false, Some(&TextRead::Reading)), "Metin okunuyor…");
			assert_eq!(subtitle(&O, false, Some(&TextRead::Copied { first_line: "Hata 0x80070005".into() })), "Hata 0x80070005");
			assert_eq!(subtitle(&O, false, Some(&TextRead::NoLanguage)), "Windows'ta OCR dili yüklü değil");
			assert_eq!(subtitle(&O, false, Some(&TextRead::Empty)), "1280 \u{d7} 720");
			assert_eq!(text_headline(&TextRead::Reading), None, "the first line stays while the text is read");
			assert_eq!(text_headline(&TextRead::Copied { first_line: String::new() }), Some("Metin panoya kopyalandı"));
			assert_eq!(text_headline(&TextRead::Empty), Some("Alıntıda metin bulunamadı"));
			assert_eq!(text_headline(&TextRead::NoLanguage), Some("Metin okunamadı"));
			assert_eq!(text_headline(&TextRead::Failed), Some("Metin okunamadı"));
		});
	}

	#[test]
	fn every_headline_has_its_words() {
		crate::dock_page::while_turkish(|| {
			assert_eq!(headline_text(Headline::Copied), "Panoya kopyalandı");
			assert_eq!(headline_text(Headline::CopiedAndSaved), "Panoya kopyalandı ve kaydedildi");
			assert_eq!(headline_text(Headline::SavedOnly), "Kaydedildi");
			assert_eq!(headline_text(Headline::NotCopied), "Panoya kopyalanamadı");
			assert_eq!(headline_text(Headline::Failed), "Alıntı alınamadı");
		});
	}
}
