use crate::machine::Message;

pub const REPAIR_LINE: &str = r#"reg delete "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /f"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
	Tr,
	En,
}

pub const TITLE: &str = "foldwick";

pub fn body(M: Message, Lang: Lang) -> String {

	let Value = match Lang {
		Lang::En => format!(
			"foldwick could not remove its Shell setting, so the next sign-in would start it again. To switch it off, open a command prompt and run:\n\n{REPAIR_LINE}\n\nthen sign out."
		),
		Lang::Tr => format!(
			"foldwick Kabuk ayarını kaldıramadı; bir sonraki oturum açışta yeniden başlatılır. Kapatmak için bir komut istemi açıp şunu çalıştırın:\n\n{REPAIR_LINE}\n\nSonra oturumu kapatın."
		),
	};
	let Explorer = match Lang {
		Lang::En => "Explorer did not start. Press Ctrl+Shift+Esc, choose Run new task and run explorer.exe.",
		Lang::Tr => "Gezgin (Explorer) başlamadı. Ctrl+Shift+Esc tuşlarına basın, Yeni görev çalıştır'ı seçin ve explorer.exe çalıştırın.",
	};
	match (M.value_left, M.explorer_down) {
		(true, true) => format!("{Explorer}\n\n{Value}"),
		(true, false) => Value,
		(false, true) => Explorer.to_string(),
		(false, false) => String::new(),
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_repair_line_is_in_every_text_that_leaves_the_value_set() {
		for Lang in [Lang::Tr, Lang::En] {
			for Down in [false, true] {
				let T = body(Message { value_left: true, explorer_down: Down }, Lang);
				assert!(T.contains(REPAIR_LINE), "{Lang:?} {Down}");
			}
			let OnlyExplorer = body(Message { value_left: false, explorer_down: true }, Lang);
			assert!(!OnlyExplorer.contains("reg delete") && OnlyExplorer.contains("explorer.exe"));
		}
	}

	#[test]
	fn the_two_languages_differ_and_nothing_is_empty_when_a_box_is_shown() {

		let M = Message { value_left: true, explorer_down: true };
		assert_ne!(body(M, Lang::Tr), body(M, Lang::En));
		assert!(body(Message { value_left: false, explorer_down: false }, Lang::En).is_empty());

	}

	#[test]
	fn the_repair_line_is_what_the_plan_prints() {
		assert_eq!(REPAIR_LINE, "reg delete \"HKCU\\Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon\" /v Shell /f");
	}
}
