use fw_win::engine_guard::{EngineStalled, NoShellEngine, Op, PartlyDone};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartKind {
	NoShell,
	ClassMissing,
	Gone,
	Busy,
	Other,
}

pub fn classify_start(ErrorText: &str, ShellPresent: bool) -> StartKind {

	let L = ErrorText.to_ascii_lowercase();
	if L.contains("0x80040154") {
		return if ShellPresent { StartKind::ClassMissing } else { StartKind::NoShell };
	}
	if L.contains("0x80070002") || L.contains("0x80070003") || L.contains("0x8007007b") {
		return StartKind::Gone;
	}
	if L.contains("did not answer") {
		return StartKind::Busy;
	}
	StartKind::Other

}

pub fn start_failure_text(Failure: &anyhow::Error) -> String {

	let Text = format!("{Failure:#}");
	match classify_start(&Text, fw_win::engine_guard::shell_present()) {
		StartKind::NoShell => crate::t!("Başlatılamadı: Windows kabuğu (Explorer) çalışmıyor ve Windows bu girdiyi kabuksuz açamadı.").to_string(),
		StartKind::ClassMissing => crate::t!("Başlatılamadı: Windows bu girdi için gereken bileşeni bulamadı (sınıf kayıtlı değil).").to_string(),
		StartKind::Gone => crate::t!("Başlatılamadı. Kaldırılmış ya da taşınmış olabilir.").to_string(),
		StartKind::Busy => crate::t!("Başlatılamadı: Windows kabuğu zamanında yanıt vermedi.").to_string(),
		StartKind::Other => format!("{} {}", crate::t!("Başlatılamadı:"), brief(&Text)),
	}

}

fn brief(Text: &str) -> String {

	let Last = Text.rsplit("; ").next().unwrap_or(Text);
	let Last = ["the shell: ", "directly: "].iter().find_map(|P| Last.strip_prefix(P)).unwrap_or(Last);
	let OneLine: String = Last.split_whitespace().collect::<Vec<_>>().join(" ");
	if OneLine.chars().count() > 90 { format!("{}…", OneLine.chars().take(89).collect::<String>()) } else { OneLine }

}

pub fn op_failure_text(Failure: &anyhow::Error) -> String {

	if let Some(N) = Failure.downcast_ref::<NoShellEngine>() {
		return match N.op {
			Op::RecycleDelete => crate::t!("Geri Dönüşüm Kutusu'na taşıma Windows kabuğunu (Explorer) gerektiriyor ve kabuk çalışmıyor. Hiçbir şey silinmedi; kalıcı silme kullanılabilir.").to_string(),
			Op::Copy | Op::Move => crate::t!("Bu kopyalama ya da taşıma Windows kabuğunu (Explorer) gerektiriyor ve kabuk çalışmıyor. Hiçbir şey değiştirilmedi.").to_string(),
			Op::RestoreFromBin | Op::DeleteFromBin => crate::t!("Geri Dönüşüm Kutusu işlemi Windows kabuğunu (Explorer) gerektiriyor ve kabuk çalışmıyor. Hiçbir şey değiştirilmedi.").to_string(),
			Op::PermanentDelete | Op::Rename => crate::t!("Bazı öğeler silinemedi (kilitli, salt okunur ya da izin yok) ve ayrıntıyı gösterecek Windows kabuğu (Explorer) çalışmıyor.").to_string(),
		};
	}
	if let Some(P) = Failure.downcast_ref::<PartlyDone>() {
		let N = P.left.unwrap_or(0).to_string();
		return match P.op {
			Op::Copy => crate::t!("{n} öğe kopyalanamadı: bunun için Windows kabuğu (Explorer) gerekiyor ve kabuk çalışmıyor. Geri kalan her şey yapıldı.").replace("{n}", &N),
			Op::Move => crate::t!("{n} öğe taşınamadı: bunun için Windows kabuğu (Explorer) gerekiyor ve kabuk çalışmıyor. Geri kalan her şey yapıldı.").replace("{n}", &N),
			_ => crate::t!("Bazı öğeler silinemedi (kilitli, salt okunur ya da izin yok); geri kalanı silindi. Ayrıntıyı gösterecek Windows kabuğu (Explorer) çalışmıyor.").to_string(),
		};
	}
	if let Some(S) = Failure.downcast_ref::<fw_win::fileops::HeldSkipped>() {
		return held_skipped_text(S);
	}
	if let Some(N) = Failure.downcast_ref::<fw_win::fileops::IntoOwnFolder>() {
		let Name = N.folder.file_name().map(|F| F.to_string_lossy().into_owned()).unwrap_or_else(|| N.folder.display().to_string());
		return crate::t!("{name} kendi içine ya da kendi alt klasörüne kopyalanamaz ya da taşınamaz. Hiçbir şey değiştirilmedi.").replace("{name}", &Name);
	}
	if Failure.is::<fw_win::protected::Blocked>() {
		return crate::t!("Windows'un fidye yazılımı koruması (Denetimli klasör erişimi) foldwick'in bu klasörü değiştirmesini engelledi. İzin vermek için: Windows Güvenliği > Virüs ve tehdit koruması > Fidye yazılımı korumasını yönet > Denetimli klasör erişimi üzerinden bir uygulamaya izin ver.").to_string();
	}
	if let Some(S) = Failure.downcast_ref::<EngineStalled>() {
		return crate::t!("Windows'un dosya motoru {n} saniyede başlamadı; Explorer kapanmış ya da takılmış olabilir. İşlem yine de bitebilir: Windows'un kendi penceresine bakın.").replace("{n}", &S.waited.as_secs().to_string());
	}
	format!("{Failure:#}")

}

fn held_skipped_text(S: &fw_win::fileops::HeldSkipped) -> String {

	let Delete = S.held == fw_win::fileops::Held::Delete;
	match S.left.as_slice() {
		[One] => {
			let Name = One.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| One.display().to_string());
			let T = if Delete {
				crate::t!("{name} başka bir programda açık olduğu için atlandı; geri kalanı silindi.")
			} else {
				crate::t!("{name} başka bir programda açık olduğu için atlandı; geri kalanı taşındı.")
			};
			T.replace("{name}", &Name)
		}
		Many => {
			let T = if Delete {
				crate::t!("{n} öğe başka bir programda açık olduğu için atlandı; geri kalanı silindi.")
			} else {
				crate::t!("{n} öğe başka bir programda açık olduğu için atlandı; geri kalanı taşındı.")
			};
			T.replace("{n}", &Many.len().to_string())
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn skipping_held_items_says_what_was_left_and_that_the_rest_was_done() {

		use fw_win::fileops::{Held, HeldSkipped};
		let One: anyhow::Error = HeldSkipped { held: Held::Delete, left: vec![std::path::PathBuf::from("a.log")] }.into();
		let Text = op_failure_text(&One);
		assert!(Text.contains("a.log") && Text.contains(crate::t!("{name} başka bir programda açık olduğu için atlandı; geri kalanı silindi.").split("{name}").nth(1).unwrap()), "{Text}");
		let Two: anyhow::Error = HeldSkipped { held: Held::Move, left: vec!["a".into(), "b".into()] }.into();
		assert_eq!(op_failure_text(&Two), crate::t!("{n} öğe başka bir programda açık olduğu için atlandı; geri kalanı taşındı.").replace("{n}", "2"));

	}

	#[test]
	fn the_trials_error_with_no_shell_is_a_missing_shell_and_not_a_moved_app() {

		let Text = "Sınıf kaydedilmemiş. (0x80040154); directly: activation: Sınıf kaydedilmemiş. (0x80040154)";
		assert_eq!(classify_start(Text, false), StartKind::NoShell);
		assert_eq!(classify_start(Text, true), StartKind::ClassMissing);

	}

	#[test]
	fn a_missing_file_is_the_only_start_that_says_moved_or_removed() {

		assert_eq!(classify_start("Sistem belirtilen dosyayı bulamıyor. (0x80070002)", true), StartKind::Gone);
		assert_eq!(classify_start("The system cannot find the path specified. (0x80070003)", false), StartKind::Gone);
		assert_eq!(classify_start("Erişim engellendi. (0x80070005)", true), StartKind::Other);
		assert_eq!(classify_start("the shell did not answer in 15s", true), StartKind::Busy);

	}

	#[test]
	fn an_unknown_failure_shows_its_own_last_reason_in_one_short_line() {

		assert_eq!(brief("first attempt failed; the shell: Erişim engellendi. (0x80070005)"), "Erişim engellendi. (0x80070005)");
		let Long = "x ".repeat(200);
		assert!(brief(&Long).chars().count() <= 90);
		assert_eq!(brief("a\n  b"), "a b");

	}

	#[test]
	fn the_file_engine_errors_have_their_own_sentences() {

		let E: anyhow::Error = NoShellEngine { op: Op::RecycleDelete }.into();
		assert_ne!(op_failure_text(&E), format!("{E:#}"), "the raw English text is not shown as it is");
		let S: anyhow::Error = EngineStalled { op: Op::Copy, waited: std::time::Duration::from_secs(60) }.into();
		assert!(op_failure_text(&S).contains("60"));
		let P: anyhow::Error = PartlyDone { op: Op::Move, left: Some(3) }.into();
		let Text = op_failure_text(&P);
		assert!(Text.contains('3') && !Text.contains("{n}") && Text.contains("Geri kalan"), "{Text}");
		assert!(!Text.contains("Hiçbir şey değiştirilmedi"), "{Text}");
		let D: anyhow::Error = PartlyDone { op: Op::PermanentDelete, left: None }.into();
		assert!(op_failure_text(&D).contains("geri kalanı silindi"));
		let B: anyhow::Error = fw_win::protected::Blocked.into();
		assert_ne!(op_failure_text(&B), format!("{B:#}"));
		assert_eq!(op_failure_text(&anyhow::anyhow!("disk full")), "disk full");

	}
}
