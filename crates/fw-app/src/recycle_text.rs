use crate::t;
use fw_core::format;
use fw_core::hotkey::Refusal;
use fw_core::recycle_bin::{DeleteFacts, DeleteReport, EmptyReport, Problem};

pub fn delete_title() -> &'static str {
	t!("Kalıcı olarak silinsin mi?")
}

pub fn delete_message(Facts: DeleteFacts, Name: Option<&str>) -> String {

	let Subject = match Name {
		Some(N) if Facts.count == 1 => format!("\"{N}\""),
		_ => crate::i18n::items(Facts.count),
	};
	let mut S = format!("{Subject} {}", t!("Geri Dönüşüm Kutusu'ndan kalıcı olarak silinecek."));
	let mut Detail = Vec::new();
	if Facts.count > 1 {
		Detail.push(crate::i18n::items(Facts.count));
	}
	if Facts.folders > 0 {
		Detail.push(format!("{} {}", t!("Aralarındaki klasör sayısı:"), Facts.folders));
	}
	if Facts.bytes > 0 {
		Detail.push(format::size(Facts.bytes));
	}
	if !Detail.is_empty() {
		S.push('\n');
		S.push_str(&Detail.join(" · "));
	}
	S.push('\n');
	S.push_str(t!("Bu işlem geri alınamaz."));
	S

}

pub fn delete_status(R: &DeleteReport) -> (String, bool) {

	if R.requested == 0 && R.error.is_none() {
		return (t!("Silinecek öğe Geri Dönüşüm Kutusu'nda bulunamadı").to_string(), true);
	}
	let mut Parts = Vec::new();
	if R.unknown {
		Parts.push(t!("Sonuç bilinmiyor; öğeler silinmiş olabilir").to_string());
	}
	if R.deleted > 0 {
		Parts.push(format!("{} {}", crate::i18n::items(R.deleted), t!("kalıcı olarak silindi")));
	}
	if R.left > 0 {
		Parts.push(format!("{} {}", crate::i18n::items(R.left), t!("silinemedi")));
	}
	if R.collateral > 0 {
		Parts.push(format!("{} {}", crate::i18n::items(R.collateral), t!("istenmediği halde kutudan kalktı")));
	}
	if Parts.is_empty() {
		Parts.push(t!("Hiçbir öğe silinmedi").to_string());
	}
	let mut S = Parts.join(" · ");
	if let Some(E) = &R.error {
		S.push_str(": ");
		S.push_str(E);
	}
	(S, !R.all_done())

}

pub fn empty_status(R: &EmptyReport) -> Option<(String, bool)> {

	if R.all_done() {
		return None;
	}
	let mut Parts = Vec::new();
	if R.unknown {
		Parts.push(t!("Geri Dönüşüm Kutusu boşaltıldı mı doğrulanamadı").to_string());
	} else {
		if R.deleted > 0 {
			Parts.push(format!("{} {}", crate::i18n::items(R.deleted as usize), t!("kalıcı olarak silindi")));
		}
		if R.left > 0 {
			Parts.push(format!("{} {}", crate::i18n::items(R.left as usize), t!("silinemedi")));
		}
	}
	if Parts.is_empty() {
		Parts.push(t!("Geri Dönüşüm Kutusu boşaltılamadı").to_string());
	}
	let mut S = Parts.join(" · ");
	if let Some(E) = &R.error {
		S.push_str(": ");
		S.push_str(E);
	}
	Some((S, true))

}

pub fn problem_text(P: Problem) -> String {
	match P {
		Problem::NotANumber => t!("Boyut, megabayt olarak bir tam sayı olmalı").to_string(),
		Problem::TooSmall => t!("Boyut en az 1 MB olmalı").to_string(),
		Problem::TooBig(0) => t!("Boyut çok büyük").to_string(),
		Problem::TooBig(Cap) => format!("{} {}", t!("Boyut sürücüden büyük olamaz:"), format::size(Cap * 1024 * 1024)),
	}
}

pub fn refusal_text(R: Refusal) -> &'static str {
	match R {
		Refusal::OnlyModifier => t!("Ctrl, Alt ya da Shift tek başına olmaz; bir tuşa da basın"),
		Refusal::WinKey => t!("Windows tuşu kısayol tuşunda kullanılamaz"),
		Refusal::KeyNotAllowed => t!("Bu tuş kısayol tuşu olamaz"),
		Refusal::Reserved => t!("Windows bu tuş birleşimini kendine ayırmış"),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_confirmation_names_one_item_and_counts_many() {

		let One = delete_message(DeleteFacts { count: 1, folders: 0, bytes: 0 }, Some("rapor.pdf"));
		assert!(One.starts_with("\"rapor.pdf\" "), "{One}");
		assert_eq!(One.lines().count(), 2, "{One}");
		let Many = delete_message(DeleteFacts { count: 12, folders: 3, bytes: 5 * 1024 * 1024 }, None);
		assert!(Many.starts_with("12 "), "{Many}");
		assert!(Many.contains(" · "), "{Many}");
		assert!(Many.contains('3'), "{Many}");
		assert_eq!(Many.lines().count(), 3, "{Many}");
		let Nameless = delete_message(DeleteFacts { count: 1, folders: 0, bytes: 0 }, None);
		assert!(Nameless.starts_with("1 "), "{Nameless}");
		let ManyNamed = delete_message(DeleteFacts { count: 2, folders: 0, bytes: 0 }, Some("x"));
		assert!(!ManyNamed.contains("\"x\""));

	}

	#[test]
	fn the_status_line_counts_what_happened() {

		let IsOk = DeleteReport { requested: 3, deleted: 3, left: 0, collateral: 0, error: None, unknown: false };
		let (S, problem) = delete_status(&IsOk);
		assert!(S.starts_with("3 "), "{S}");
		assert!(!problem);
		let Part = DeleteReport { requested: 3, deleted: 2, left: 1, collateral: 0, error: Some("in use".into()), unknown: false };
		let (S, problem) = delete_status(&Part);
		assert!(S.contains('2') && S.contains('1') && S.ends_with(": in use"), "{S}");
		assert!(problem);
		let none = DeleteReport::default();
		assert!(delete_status(&none).1);
		let Unknown = DeleteReport { requested: 2, deleted: 0, left: 0, collateral: 0, error: Some("timeout".into()), unknown: true };
		let (S, problem) = delete_status(&Unknown);
		assert!(problem && S.ends_with(": timeout") && !S.contains('0'), "{S}");
		let Extra = DeleteReport { requested: 1, deleted: 1, left: 0, collateral: 2, error: None, unknown: false };
		let (S, problem) = delete_status(&Extra);
		assert!(problem && S.contains('2'), "{S}");

	}

	#[test]
	fn every_problem_and_refusal_has_a_line() {

		for P in [Problem::NotANumber, Problem::TooSmall, Problem::TooBig(0), Problem::TooBig(2048)] {
			let S = problem_text(P);
			assert!(!S.is_empty() && !S.contains('\n'), "{S}");
		}
		assert!(problem_text(Problem::TooBig(2048)).contains("2"));
		for R in [Refusal::OnlyModifier, Refusal::WinKey, Refusal::KeyNotAllowed, Refusal::Reserved] {
			assert!(!refusal_text(R).is_empty() && !refusal_text(R).contains('\n'));
		}

	}

	#[test]
	fn empty_status_reports_stuck_partial_error_and_unknown_outcomes() {

		assert_eq!(empty_status(&EmptyReport { before: 5, deleted: 5, left: 0, error: None, unknown: false }), None);
		let (S, problem) = empty_status(&EmptyReport { before: 89, deleted: 0, left: 89, error: None, unknown: false }).unwrap();
		assert!(problem && S.contains("89"), "{S}");
		let (S, problem) = empty_status(&EmptyReport { before: 10, deleted: 7, left: 3, error: None, unknown: false }).unwrap();
		assert!(problem && S.contains('7') && S.contains('3'), "{S}");
		let (S, problem) = empty_status(&EmptyReport { before: 0, deleted: 0, left: 0, error: Some("denied".into()), unknown: false }).unwrap();
		assert!(problem && S.ends_with(": denied"), "{S}");
		let (S, problem) = empty_status(&EmptyReport { before: 4, deleted: 0, left: 0, error: Some("timeout".into()), unknown: true }).unwrap();
		assert!(problem && S.ends_with(": timeout"), "{S}");

	}
}
