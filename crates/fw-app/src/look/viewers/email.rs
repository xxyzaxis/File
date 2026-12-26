use gpui::*;
use fw_ui::selection::SelectableText;
use fw_ui::tokens::{space, typography};
use fw_ui::{h_flex, v_flex};

use crate::look::viewer::{Prepared, Probe, Viewer};
use crate::t;

const READ_MAX: u64 = 32 << 20;

#[derive(Default)]
pub struct EmailViewer {
	mail: Option<Mail>,
	paragraphs: Vec<std::sync::Arc<fw_ui::text::Rich>>,
	error: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Mail {
	pub subject: SharedString,
	pub from: SharedString,
	pub to: SharedString,
	pub date: SharedString,
	pub body: SharedString,
	pub attachments: Vec<(String, usize)>,
}

fn addresses(A: Option<mail_parser::AddressList>) -> String {

	let Some(A) = A else { return String::new() };
	A.mailboxes()
		.map(|X| match (X.name(), X.address()) {
			(Some(N), Some(E)) if !N.is_empty() => format!("{N} <{E}>"),
			(_, Some(E)) => E.to_string(),
			(Some(N), None) => N.to_string(),
			_ => String::new(),
		})
		.filter(|S| !S.is_empty())
		.collect::<Vec<_>>()
		.join(", ")

}

pub(crate) fn parse(Bytes: &[u8]) -> Option<Mail> {

	let M = mail_parser::MessageParser::default().parse(Bytes)?;
	let Date = M.date().map(|D| {
		let Ms = D.to_timestamp() * 1000;
		fw_core::format::datetime_full(Ms)
	});
	Some(Mail {
		subject: M.subject().unwrap_or_default().into(),
		from: addresses(M.from()).into(),
		to: addresses(M.to()).into(),
		date: Date.unwrap_or_default().into(),
		body: M.body_text(0).map(|B| SharedString::new(B.trim())).unwrap_or_default(),
		attachments: M.attachments().map(|A| (A.attachment_name().unwrap_or("?").to_string(), A.decoded_len())).collect(),
	})

}

impl Viewer for EmailViewer {
	fn name(&self) -> &'static str {
		"email"
	}
	fn priority(&self) -> i32 {
		-4
	}
	fn can_handle(&self, F: &Probe) -> bool {
		F.is_file() && F.ext == "eml"
	}
	fn prepare(&mut self, F: &Probe, _cx: &mut App) -> Prepared {

		use std::io::Read;
		let mut Buf = Vec::new();
		match std::fs::File::open(&F.path).and_then(|File| File.take(READ_MAX).read_to_end(&mut Buf)) {
			Ok(_) => match parse(&Buf) {
				Some(M) => {
					self.paragraphs = if M.body.len() <= 2 << 20 && crate::rtl::has_rtl(&M.body) {
						fw_ui::text::mail_paragraphs(&M.body)
					} else { Vec::new() };
					self.mail = Some(M);
				}
				None => self.error = Some(t!("E-posta okunamadı").to_string()),
			},
			Err(E) => self.error = Some(E.to_string()),
		}
		Prepared::new((860.0, 760.0), super::file_name(&F.path))

	}
	fn render(&mut self, Window: &mut Window, Cx: &mut App) -> AnyElement {

		let P = crate::theme::Palette::for_window(Window);
		let Some(M) = &self.mail else {
			return div().size_full().p_4().text_color(P.danger).child(self.error.clone().unwrap_or_default()).into_any_element();
		};
		let Field = |Id: &'static str, Label: &'static str, Value: &SharedString| {
			typography::BODY.apply(h_flex()).gap(space::MD)
				.child(div().w(px(64.)).flex_shrink_0().text_color(P.text_tertiary).child(Label))
				.child(div().min_w_0().text_color(P.text_secondary).child(SelectableText::new(Id, Value.clone())))
		};
		let mut Head = v_flex()
			.gap_1p5()
			.px_6()
			.pt_5()
			.pb_4()
			.border_b_1()
			.border_color(P.divider)
			.child(typography::TITLE.apply(div()).text_color(P.text).child(if M.subject.is_empty() {
				t!("(konu yok)").into_any_element()
			} else {
				SelectableText::new("dl-email-subject", M.subject.clone()).into_any_element()
			}))
			.child(div().h(px(4.)))
			.child(Field("dl-email-from", t!("Kimden"), &M.from))
			.child(Field("dl-email-to", t!("Kime"), &M.to));
		if !M.date.is_empty() {
			Head = Head.child(Field("dl-email-date", t!("Tarih"), &M.date));
		}
		if !M.attachments.is_empty() {
			let mut Chips = h_flex().gap_2().flex_wrap().pt_2();
			for (Name, Size) in &M.attachments {
				Chips = Chips.child(
					h_flex()
						.gap_2()
						.px_3()
						.py_1()
						.rounded(crate::theme::RADIUS_SM)
						.bg(P.hover)
						.text_sm()
						.child(div().text_color(P.text).child(Name.clone()))
						.child(div().text_color(P.text_tertiary).child(fw_core::format::size(*Size as u64))),
				);
			}
			Head = Head.child(Chips);
		}
		v_flex()
			.size_full()
			.bg(P.content_bg)
			.child(Head)
			.child(
				div()
					.id("dl-email-body")
					.flex_1()
					.min_h_0()
					.overflow_y_scroll()
					.px_6()
					.py_4()
					.text_color(P.text)
					.text_sm()
					.line_height(px(22.))
					.whitespace_normal()
					.child(if self.paragraphs.is_empty() {
						SelectableText::new("dl-email-text", M.body.clone()).into_any_element()
					} else {
						fw_ui::text::mail_body(&self.paragraphs, Window, Cx)
					}),
			)
			.into_any_element()

	}
	fn cleanup(&mut self) {

		self.mail = None;
		self.paragraphs.clear();
		self.error = None;

	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn mixed_direction_mail_keeps_literal_punctuation_and_indentation() {

		let Source = "שלום רות,\r\n\r\n# not a heading\r\n- a *b* [c](d)\r\n  indented\r\n\r\nתודה,\r\nדני";
		let Paragraphs = fw_ui::text::mail_paragraphs(Source);
		assert_eq!(Paragraphs.len(), 3);
		assert_eq!(Paragraphs.iter().map(|p| p.literal()).collect::<Vec<_>>().join("\n"), Source.replace("\r\n", "\n"));

	}

	#[test]
	fn parses_a_multipart_mail_with_an_attachment() {

		let Raw = "From: =?UTF-8?Q?=C3=96mer_K=C3=BC=C3=A7=C3=BCk?= <ozer@example.com>\r\n\
To: Ali <ali@example.com>, veli@example.com\r\n\
Subject: =?UTF-8?B?VGVzdCDDp8O2emfDvA==?=\r\n\
Date: Sun, 08 Nov 2026 10:30:00 +0300\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"b1\"\r\n\
\r\n\
--b1\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Merhaba, ekte rapor var.\r\n\
--b1\r\n\
Content-Type: application/pdf; name=\"rapor.pdf\"\r\n\
Content-Disposition: attachment; filename=\"rapor.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
JVBERi0xLjQK\r\n\
--b1--\r\n";
		let M = super::parse(Raw.as_bytes()).expect("parses");
		assert_eq!(M.subject, "Test çözgü");
		assert_eq!(M.from, "Ömer Küçük <ozer@example.com>");
		assert_eq!(M.to, "Ali <ali@example.com>, veli@example.com");
		assert!(M.body.starts_with("Merhaba, ekte rapor var."));
		assert_eq!(M.attachments, vec![("rapor.pdf".to_string(), 9)]);
		assert!(!M.date.is_empty());

	}
}
