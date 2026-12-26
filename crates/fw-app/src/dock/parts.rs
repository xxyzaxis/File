use crate::settings::Settings;
use crate::t;

pub use fw_settings::dock_parts::Part;

pub fn hold_on_as_shell(s: &mut Settings) {
	hold_on(std::env::var_os(fw_win::shellhost::ready::VAR).is_some(), s);
}

fn hold_on(AsShell: bool, s: &mut Settings) {
	if AsShell {
		s.dock_enabled = true;
		s.shell_desktop_cover = true;
	}
}

pub fn runs(s: &Settings, Part: Part) -> bool {
	s.dock_enabled && Part.own_value(s)
}

pub fn run_flags(s: &Settings) -> [bool; 6] {
	Part::ALL.map(|P| runs(s, P))
}

pub fn switch_title() -> &'static str {
	t!("foldwick Dock'unu kullan")
}

pub fn switch_description() -> &'static str {
	t!("Başlat, arama ve denetim merkeziyle ekranın altında üç yüzen ada.\nKendi masaüstümüz (duvar kâğıdı ve simgeler), Explorer'ınkinin üstünde.\nProgramların tepsi simgeleri Dock'ta.\nDock çalıştığı sürece Windows görev çubuğu gizlenir; Dock durunca geri gelir.\nWindows tuşu ve Alt+Tab, Windows'unkini değil foldwick'inkini açar.")
}

pub fn keyboard_warning() -> &'static str {
	t!("Windows tuşu ve Alt+Tab için klavye, sistem genelinde bir kancayla dinlenir; yalnızca Windows tuşuna tek başına basmaya (ve Windows tuşuyla E ya da D'ye) ve Alt+Tab'a (açıkken Sekme, oklar, Enter, Esc ve Alt'ı bırakmaya da) bakılır, başka hiçbir tuşu saklamaz, kaydetmez ya da başka yere göndermez. Windows'un kendi Başlat menüsü ve öndeki programın menü çubuğu açılmasın diye tek bir görünmez, hiçbir şey yapmayan tuş gönderilir. Explorer kabuk değilken Win+E bir foldwick penceresi açar, Win+D masaüstünü gösterir; Windows tuşlu diğer kısayollara dokunulmaz. foldwick durursa ya da takılırsa Windows eski davranışına döner.")
}

pub fn taskbar_warning() -> &'static str {
	t!("Windows'un hiçbir görev çubuğu ayarı değiştirilmez. Görev çubuğu, Dock durunca geri gelir. Dock beklenmedik biçimde ölürse küçük bir yardımcı program (foldwick-shellguard.exe) onu bir iki saniye içinde geri getirir; yardımcı çalışmıyorsa görev çubuğu hiç gizlenmez.")
}

pub fn desktop_comes_with_the_dock() -> &'static str {
	t!("Masaüstü Dock'la birlikte gelir: açıp kapatmak için Dock sayfasındaki Dock anahtarı kullanılır. Burada yalnızca masaüstünün kendi seçimleri vardır.")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
	GuardMissing,
	GuardNotConfirmed,
	GuardLost,
	RecordNotSaved,
	HookRefused,
	NotStarted,
}

impl Why {
	pub fn token(self) -> &'static str {
		match self {
			Why::GuardMissing => "guard-missing",
			Why::GuardNotConfirmed => "guard-not-confirmed",
			Why::GuardLost => "guard-lost",
			Why::RecordNotSaved => "record-not-saved",
			Why::HookRefused => "hook-refused",
			Why::NotStarted => "not-started",
		}
	}

	pub fn from_token(Token: &str) -> Option<Why> {
		[Why::GuardMissing, Why::GuardNotConfirmed, Why::GuardLost, Why::RecordNotSaved, Why::HookRefused, Why::NotStarted].into_iter().find(|W| W.token() == Token)
	}

	pub fn line(self, Part: Part) -> String {

		let What = match (self, Part) {
			(Why::GuardMissing, _) => t!("Görev çubuğu gizlenemedi: foldwick-shellguard.exe program dosyasının yanında bulunamadı."),
			(Why::GuardNotConfirmed, _) => t!("Görev çubuğu gizlenemedi: yardımcı program (foldwick-shellguard.exe) çalıştığını bildirmedi."),
			(Why::GuardLost, _) => t!("Görev çubuğu geri getirildi: yardımcı program (foldwick-shellguard.exe) durdu."),
			(Why::RecordNotSaved, _) => t!("Görev çubuğu gizlenemedi: geri getirme kaydı yazılamadığı için hiçbir şey gizlenmez."),
			(Why::HookRefused, _) => t!("Windows tuşu ve Alt+Tab çalışmıyor: Windows klavye kancasını vermedi."),
			(Why::NotStarted, Part::Desktop) => t!("Masaüstü başlatılamadı."),
			(Why::NotStarted, Part::Taskbar) => t!("Görev çubuğunu gizleme başlatılamadı."),
			(Why::NotStarted, Part::WinKey | Part::Switcher) => t!("Windows tuşu ve Alt+Tab başlatılamadı."),
			(Why::NotStarted, Part::TrayHost) => t!("Tepsi simgeleri toplanamıyor: tepsi penceresi kurulamadı."),
			(Why::NotStarted, Part::VolumeKeys) => t!("Ses ve medya tuşları başlatılamadı."),
		};
		format!("{What} {}", t!("Diğer parçalar çalışmaya devam ediyor."))

	}
}

pub fn failure_lines(Failures: &[(Part, Why)]) -> Vec<String> {

	let mut Lines: Vec<String> = Vec::new();
	for &(Part, Why) in Failures {
		let Line = Why.line(Part);
		if !Lines.contains(&Line) {
			Lines.push(Line);
		}
	}
	Lines

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dock_page::while_turkish;

	#[test]
	fn as_the_shell_the_dock_and_its_desktop_run_whatever_the_file_says() {

		let mut s = Settings { dock_enabled: false, shell_desktop_cover: false, ..Default::default() };
		hold_on(false, &mut s);
		assert!(!s.dock_enabled && !s.shell_desktop_cover);
		hold_on(true, &mut s);
		assert!(s.dock_enabled && s.shell_desktop_cover);

	}

	fn on() -> Settings {
		Settings { dock_enabled: true, ..Default::default() }
	}

	fn held_off(s: &Settings) -> Vec<Part> {
		Part::ALL.into_iter().filter(|P| !P.own_value(s)).collect()
	}

	fn with(Part: Part, Value: bool) -> Settings {

		let mut s = on();
		Part.set_own_value(&mut s, Value);
		s

	}

	#[test]
	fn the_defaults_bring_every_part_with_the_dock_and_none_without_it() {

		let D = Settings::default();
		assert!(!D.dock_enabled, "the dock is opt-in");
		for P in Part::ALL {
			assert!(P.own_value(&D), "{P:?}: the own value defaults to true");
			assert!(!runs(&D, P), "{P:?} must not run while the switch is off");
			assert!(runs(&on(), P), "{P:?} runs with the switch");
		}
		assert_eq!(run_flags(&D), [false; 6]);
		assert_eq!(run_flags(&on()), [true; 6]);

	}

	#[test]
	fn a_part_runs_for_the_switch_and_its_own_value_and_each_override_holds_off_only_its_part() {

		for Held in Part::ALL {
			let s = with(Held, false);
			for P in Part::ALL {
				assert_eq!(runs(&s, P), P != Held, "{P:?} with {Held:?} held off");
			}
			let Off = Settings { dock_enabled: false, ..s };
			assert!(Part::ALL.iter().all(|&P| !runs(&Off, P)));
		}
		let s = with(Part::WinKey, false);
		assert_eq!(run_flags(&s), [true, true, false, true, true, true]);

	}

	#[test]
	fn every_part_reads_and_writes_its_own_field_only() {

		let Before = serde_json::to_value(Settings::default()).unwrap();
		for P in Part::ALL {
			let mut s = Settings::default();
			P.set_own_value(&mut s, false);
			let After = serde_json::to_value(&s).unwrap();
			let Changed: Vec<_> = After.as_object().unwrap().iter().filter(|(K, v)| Before.get(K.as_str()) != Some(*v)).map(|(K, _)| K.clone()).collect();
			assert_eq!(Changed, [P.field()], "{P:?}");
			assert!(!P.own_value(&s));
		}
		let mut Names: Vec<_> = Part::ALL.iter().map(|P| P.field()).collect();
		Names.sort_unstable();
		Names.dedup();
		assert_eq!(Names.len(), 6);

	}

	#[test]
	fn a_file_from_before_the_dock_gets_the_dock_off_and_every_part_ready_for_when_it_is_turned_on() {

		let s = Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap();
		assert!(!s.dock_enabled);
		assert!(held_off(&s).is_empty());
		assert_eq!(run_flags(&s), [false; 6], "nothing runs without the switch");

	}

	#[test]
	fn a_file_from_before_with_the_dock_on_that_names_no_part_holds_them_all_off_until_the_user_says_otherwise() {

		let s = Settings::parse_migrated("dock_enabled = true\n").unwrap();
		assert!(s.dock_enabled && s.dock_one_switch);
		assert_eq!(run_flags(&s), [false; 6]);
		assert_eq!(held_off(&s), Part::ALL.to_vec());
		let mut s = s;
		for P in Part::ALL {
			P.set_own_value(&mut s, true);
		}
		assert_eq!(run_flags(&s), [true; 6]);

	}

	#[test]
	fn only_the_parts_the_file_does_not_name_are_held_and_a_named_true_is_kept() {

		let s = Settings::parse_migrated("dock_enabled = true\nshell_win_key = true\nshell_tray_host = true\n").unwrap();
		assert_eq!(run_flags(&s), [false, false, true, false, true, false]);

	}

	#[test]
	fn a_file_with_the_marker_gives_the_parts_it_does_not_name_with_the_dock() {

		let s = Settings::parse_migrated("dock_enabled = true\ndock_one_switch = true\n").unwrap();
		assert_eq!(run_flags(&s), [true; 6]);
		assert!(held_off(&s).is_empty());

	}

	#[test]
	fn a_file_with_the_dock_off_gives_the_parts_when_the_user_turns_the_one_switch_on() {

		let s = Settings::parse_migrated("theme = \"dark\"\n").unwrap();
		assert_eq!(run_flags(&s), [false; 6]);
		let On = Settings { dock_enabled: true, ..s };
		assert_eq!(run_flags(&On), [true; 6]);
		let Saved = toml::to_string_pretty(&On).unwrap();
		assert_eq!(run_flags(&Settings::parse_migrated(&Saved).unwrap()), [true; 6]);

	}

	#[test]
	fn the_hold_survives_the_first_save_because_the_save_writes_the_held_values_with_the_marker() {

		let Text = "dock_enabled = true\n";
		let Baseline = toml::Table::try_from(Settings::parse_lenient_pub(Text).unwrap()).unwrap();
		let Mine = toml::Table::try_from(Settings::parse_migrated(Text).unwrap()).unwrap();
		let mut Changed: Vec<&str> = Mine
			.iter()
			.filter(|(K, v)| Baseline.get(K.as_str()) != Some(*v) && !["adaptive_offered", "background_offered", "flight_offered", "seasonal_reset_done", "sidebar_devices_split"].contains(&K.as_str()))
			.map(|(K, _)| K.as_str())
			.collect();
		Changed.sort_unstable();
		let mut Expect: Vec<&str> = Part::ALL.iter().map(|P| P.field()).chain(["dock_one_switch"]).collect();
		Expect.sort_unstable();
		assert_eq!(Changed, Expect);
		let mut File = toml::from_str::<toml::Table>(Text).unwrap();
		for K in Changed {
			File.insert(K.to_string(), Mine[K].clone());
		}
		let Again = Settings::parse_migrated(&toml::to_string(&File).unwrap()).unwrap();
		assert_eq!(run_flags(&Again), [false; 6]);
		assert_eq!(held_off(&Again), Part::ALL.to_vec());

	}

	#[test]
	fn the_marker_and_the_transient_list_are_not_confused_with_a_part() {

		assert_eq!(Part::from_field("shell_win_key"), Some(Part::WinKey));
		assert_eq!(Part::from_field("dock_one_switch"), None);
		assert_eq!(Part::from_field("dock_enabled"), None);
		let s = Settings::parse_lenient_pub("dock_enabled = true\n").unwrap();
		assert_eq!(s.parts_unnamed_in_old_file.len(), 6);
		assert!(!toml::to_string(&s).unwrap().contains("parts_unnamed"));

	}

	#[test]
	fn a_file_that_names_a_part_as_true_keeps_it_and_one_that_names_it_false_holds_it_off() {

		let s = Settings::parse_migrated("dock_enabled = true\nshell_hide_taskbar = true\nshell_win_key = false\nshell_own_switcher = false\nshell_tray_host = false\nshell_desktop_cover = false\nshell_volume_keys = false\n").unwrap();
		assert_eq!(run_flags(&s), [false, true, false, false, false, false]);
		assert_eq!(held_off(&s), [Part::Desktop, Part::WinKey, Part::Switcher, Part::TrayHost, Part::VolumeKeys]);

	}

	#[test]
	fn the_file_an_older_build_saved_with_the_old_defaults_holds_every_part_off_and_nobody_is_given_a_hook_by_an_update() {

		let Text = "dock_enabled = true\nshell_desktop_cover = false\nshell_win_key = false\nshell_own_switcher = false\nshell_tray_host = false\nshell_hide_taskbar = false\n";
		let s = Settings::parse_migrated(Text).unwrap();
		assert!(s.dock_enabled, "the dock stays on");
		assert_eq!(run_flags(&s), [false; 6], "no hook, no hidden taskbar, no cover, no tray host for a file that says false");
		assert_eq!(held_off(&s), Part::ALL.to_vec());

	}

	#[test]
	fn a_wrong_value_in_the_file_holds_only_that_part_off_and_the_page_lists_it() {

		let s = Settings::parse_migrated("dock_enabled = true\ndock_one_switch = true\nshell_win_key = \"evet\"\nshell_hide_taskbar = false\nshell_own_switcher = 3\n").unwrap();
		assert_eq!(run_flags(&s), [true, false, false, false, true, true]);
		assert_eq!(held_off(&s), [Part::Taskbar, Part::WinKey, Part::Switcher]);
		assert!(!Settings::parse_lenient_pub("dock_one_switch = 3\n").unwrap().dock_one_switch);
		assert!(Settings::parse_migrated("dock_enabled = true\nshell_tray_host = ture\n").is_err());

	}

	#[test]
	fn a_wrong_dock_value_means_the_dock_is_off_and_with_it_every_part() {

		let s = Settings::parse_lenient_pub("dock_enabled = \"evet\"\nshell_win_key = true\n").unwrap();
		assert!(!s.dock_enabled);
		assert_eq!(run_flags(&s), [false; 6]);

	}

	#[test]
	fn the_switch_is_found_by_the_old_names() {
		while_turkish(|| {
			let Hay = fw_core::entry::fold_case(&format!("{} {}", switch_title(), switch_description()));
			for Word in ["masaüstü", "görev çubuğu", "tepsi", "Windows tuşu", "Alt+Tab", "Başlat", "arama", "denetim merkezi"] {
				assert!(Hay.contains(&fw_core::entry::fold_case(Word)), "the one switch's texts do not contain `{Word}`");
			}
			assert!(switch_description().lines().count() >= 4 && switch_description().lines().all(|l| l.chars().count() < 110), "a few short lines");
		});
	}

	#[test]
	fn the_warnings_of_the_risky_parts_are_kept() {
		while_turkish(|| {
			assert!(keyboard_warning().contains("başka hiçbir tuşu saklamaz, kaydetmez ya da başka yere göndermez"));
			assert!(keyboard_warning().contains("foldwick durursa ya da takılırsa Windows eski davranışına döner"));
			assert!(taskbar_warning().contains("Dock durunca geri gelir"));
			assert!(taskbar_warning().contains("foldwick-shellguard.exe"));
			assert!(taskbar_warning().contains("yardımcı çalışmıyorsa görev çubuğu hiç gizlenmez"));
		});
	}

	#[test]
	fn every_text_has_its_english_pair() {
		while_turkish(|| {
			let En: std::collections::HashSet<&str> = crate::i18n_en::EN.iter().map(|(K, _)| *K).collect();
			for Text in [switch_title(), switch_description(), keyboard_warning(), taskbar_warning(), desktop_comes_with_the_dock()] {
				assert!(En.contains(Text), "no English for {Text}");
			}
			for P in Part::ALL {
				assert!(En.contains(P.label()), "{P:?}");
			}
			for W in [Why::GuardMissing, Why::GuardNotConfirmed, Why::GuardLost, Why::RecordNotSaved, Why::HookRefused, Why::NotStarted] {
				for P in Part::ALL {
					let Line = W.line(P);
					let (First, _) = Line.rsplit_once(". ").unwrap();
					assert!(En.contains(format!("{First}.").as_str()), "no English for {First}");
				}
			}
			assert!(En.contains("Diğer parçalar çalışmaya devam ediyor."));
		});
	}

	#[test]
	fn a_failure_line_names_the_fault_and_says_the_rest_keep_running() {
		while_turkish(|| {
			let Line = Why::GuardMissing.line(Part::Taskbar);
			assert!(Line.contains("foldwick-shellguard.exe") && Line.ends_with("Diğer parçalar çalışmaya devam ediyor."), "{Line}");
			assert!(Why::HookRefused.line(Part::WinKey).contains("klavye kancasını"));
			let Lines = failure_lines(&[(Part::WinKey, Why::HookRefused), (Part::Switcher, Why::HookRefused), (Part::Taskbar, Why::GuardMissing)]);
			assert_eq!(Lines.len(), 2, "{Lines:?}");
			assert!(failure_lines(&[]).is_empty());
		});
	}

	#[test]
	fn the_tokens_round_trip() {

		for P in Part::ALL {
			assert_eq!(Part::from_token(P.token()), Some(P));
		}
		for W in [Why::GuardMissing, Why::GuardNotConfirmed, Why::GuardLost, Why::RecordNotSaved, Why::HookRefused, Why::NotStarted] {
			assert_eq!(Why::from_token(W.token()), Some(W));
		}
		assert_eq!(Part::from_token("nope"), None);
		assert_eq!(Why::from_token(""), None);

	}
}
