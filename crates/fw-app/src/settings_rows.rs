use std::sync::{Arc, Mutex};

use fw_win::settingscat::{Entry, Launch};

use crate::quick_search::{Item, Section, Target, fold, score_folded};
use crate::t;

pub const MAX_SETTINGS: usize = 4;

struct Folded {
	entry: Entry,
	name: String,
	words: Vec<String>,
}

static FOLDED: Mutex<Option<(usize, Arc<Vec<Folded>>)>> = Mutex::new(None);

fn folded() -> Option<Arc<Vec<Folded>>> {

	let Dir = crate::settings::app_dir()?;
	let Cat = fw_win::settingscat::get_or_start(&Dir)?;
	let mut Held = FOLDED.lock().unwrap_or_else(|p| p.into_inner());
	let Id = Arc::as_ptr(&Cat) as usize;
	if let Some((Was, F)) = Held.as_ref()
		&& *Was == Id
	{
		return Some(F.clone());
	}
	let F = Arc::new(Cat.iter().map(fold_entry).collect::<Vec<_>>());
	*Held = Some((Id, F.clone()));
	Some(F)

}

fn fold_entry(E: &Entry) -> Folded {
	Folded { name: fold(&E.name), words: E.keywords.split(';').map(|W| fold(W.trim())).filter(|W| !W.is_empty()).collect(), entry: E.clone() }
}

fn rank(F: &Folded, Q: &str) -> Option<i32> {

	if let Some(S) = score_folded(&F.name, Q, false) {
		let Page = F.entry.place.is_empty() && !F.entry.launch.is_classic();
		return Some(S + if Page { 45i32 } else { 0 });
	}
	if Q.chars().count() < 3usize {
		return None;
	}
	let mut Best = None;
	for W in &F.words {
		let S = if W == Q {
			Some(350)
		} else if W.starts_with(Q) {
			Some(300)
		} else {
			None
		};
		Best = Best.max(S);
	}
	if Best.is_some() {
		return Best;
	}
	let Tokens: Vec<&str> = Q.split_whitespace().collect();
	if Tokens.len() >= 2 {
		let HasWord = |Hay: &str, Tok: &str| Hay.split(|C: char| !C.is_alphanumeric()).any(|W| W.starts_with(Tok));
		if Tokens.iter().all(|T| HasWord(&F.name, T)) {
			let Page = F.entry.place.is_empty() && !F.entry.launch.is_classic();
			return Some(260 + if Page { 45i32 } else { 0 });
		}
		if Tokens.iter().all(|T| HasWord(&F.name, T) || F.words.iter().any(|W| HasWord(W, T))) {
			return Some(220);
		}
	}
	None

}

fn rows_of(All: &[Folded], Q: &str, Lift: &dyn Fn(&Target) -> i32) -> Vec<Item> {

	let mut Hits: Vec<(i32, &Folded)> = All.iter().filter_map(|F| rank(F, Q).map(|S| (S, F))).collect();
	Hits.sort_by(|A, B| B.0.cmp(&A.0).then(A.1.entry.launch.is_classic().cmp(&B.1.entry.launch.is_classic())).then(A.1.name.len().cmp(&B.1.name.len())).then(A.1.name.cmp(&B.1.name)));
	let mut Out: Vec<Item> = Vec::new();
	for (S, F) in Hits {
		if Out.iter().any(|I| fold(&I.title) == F.name) {
			continue;
		}
		let Target = Target::Setting { launch: F.entry.launch.encode(), name: F.entry.name.clone() };
		let Detail = match where_of(&F.entry) {
			Where::Page(Page) => Page,
			Where::ControlPanel => t!("Denetim Masası").to_string(),
			Where::Settings => t!("Ayarlar").to_string(),
		};
		Out.push(Item { score: S + Lift(&Target), title: F.entry.name.clone(), detail: Detail, section: Section::Settings, target: Target });
		if Out.len() == MAX_SETTINGS {
			break;
		}
	}
	Out.sort_by_key(|I| std::cmp::Reverse(I.score));
	Out

}

#[derive(Debug, PartialEq, Eq)]
enum Where {
	Page(String),
	ControlPanel,
	Settings,
}

fn where_of(E: &Entry) -> Where {
	if !E.place.is_empty() {
		Where::Page(E.place.clone())
	} else if E.launch.is_classic() {
		Where::ControlPanel
	} else {
		Where::Settings
	}
}

pub(crate) fn find(Q: &str, Lift: &dyn Fn(&Target) -> i32) -> Vec<Item> {
	match folded() {
		Some(All) => rows_of(&All, Q, Lift),
		None => Vec::new(),
	}
}

pub(crate) fn warm() {
	if let Some(Dir) = crate::settings::app_dir() {
		let _ = fw_win::settingscat::get_or_start(&Dir);
	}
}

pub(crate) fn open(launch: &str) -> anyhow::Result<()> {

	let launch = Launch::decode(launch).ok_or_else(|| anyhow::anyhow!("not a settings row"))?;
	fw_win::settingscat::open(&launch)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn entry(Name: &str, Place: &str, Words: &str, launch: Launch) -> Folded {
		fold_entry(&Entry { name: Name.into(), place: Place.into(), keywords: Words.into(), launch })
	}

	fn sample() -> Vec<Folded> {
		vec![
			entry("Ses", "", "ses ayarları;hoparlör;mikrofon", Launch::Page("SettingsPageSound".into())),
			entry("Ses düzeyi karıştırıcısı", "Ses", "ses seviyesi", Launch::Page("SettingsPageSound".into())),
			entry("Ses", "", "ses;hoparlör", Launch::Control("Microsoft.Sound".into())),
			entry("Aygıt Yöneticisi", "", "donanım;sürücü;device", Launch::Command("%windir%\\system32\\mmc.exe devmgmt.msc".into())),
			entry("Yüklü uygulamalar", "", "uygulama kaldır;program kaldır", Launch::Page("SettingsPageInstalledApps".into())),
			entry("Windows Update", "", "güncelleştirme;güncelle", Launch::Page("SettingsPageWindowsUpdate".into())),
			entry("Fare", "", "fare ayarları;imleç hızı", Launch::Page("SettingsPageMouse".into())),
			entry("Fare işaretçisi hızı", "Fare", "", Launch::Page("SettingsPageMouse".into())),
			entry("Ekran", "", "çözünürlük", Launch::Page("SettingsPageDisplay".into())),
			entry("Gece ışığı", "Ekran", "mavi ışık", Launch::Page("SettingsPageDisplay".into())),
			entry("Çevrimdışı dosyaları yönetin", "", "ses", Launch::Control("Microsoft.OfflineFiles".into())),
		]
	}

	fn titles(Q: &str) -> Vec<(String, String)> {
		rows_of(&sample(), &fold(Q), &|_| 0)
			.into_iter()
			.map(|I| match I.target {
				Target::Setting { launch, .. } => (I.title, launch),
				_ => (I.title, String::new()),
			})
			.collect()
	}

	#[test]
	fn what_the_user_typed_is_found_by_name_in_any_spelling() {

		assert_eq!(titles("aygıt yöneticisi")[0].0, "Aygıt Yöneticisi");
		assert_eq!(titles("aygit yon")[0].0, "Aygıt Yöneticisi", "without the Turkish letters");
		assert_eq!(titles("windows update")[0].0, "Windows Update");
		assert_eq!(titles("yüklü uygulamalar")[0].0, "Yüklü uygulamalar");
		assert_eq!(titles("fare")[0], ("Fare".to_string(), "page:SettingsPageMouse".to_string()));
		assert_eq!(titles("gece")[0], ("Gece ışığı".to_string(), "page:SettingsPageDisplay".to_string()), "a setting opens its page");
		let S = sample();
		assert_eq!(where_of(&S[9].entry), Where::Page("Ekran".into()), "and says which page it is on");
		assert_eq!(where_of(&S[3].entry), Where::ControlPanel);
		assert_eq!(where_of(&S[0].entry), Where::Settings);

	}

	#[test]
	fn a_name_ranks_above_a_search_word_and_the_same_name_stands_once() {

		let Ses = titles("ses");
		assert_eq!(Ses[0], ("Ses".to_string(), "page:SettingsPageSound".to_string()), "the Settings page before the Control Panel's entry of the same name");
		assert_eq!(Ses.iter().filter(|(t, _)| t == "Ses").count(), 1);
		assert_eq!(Ses[1].0, "Ses düzeyi karıştırıcısı");
		assert!(Ses.iter().any(|(t, _)| t == "Çevrimdışı dosyaları yönetin"), "found by its search word, after the names");
		assert_eq!(Ses.last().unwrap().0, "Çevrimdışı dosyaları yönetin");

	}

	#[test]
	fn search_words_find_what_the_name_does_not_say() {

		assert_eq!(titles("güncelle")[0].0, "Windows Update");
		assert_eq!(titles("sürücü")[0].0, "Aygıt Yöneticisi");
		assert_eq!(titles("device")[0].0, "Aygıt Yöneticisi", "the English word finds it on a Turkish Windows");
		assert_eq!(titles("mavi ışık")[0].0, "Gece ışığı");
		assert_eq!(titles("hop")[0].0, "Ses", "from three letters on a search word's beginning finds its entry");
		assert!(titles("ho").is_empty());
		assert!(titles("zzzz").is_empty());

	}

	#[test]
	fn a_page_comes_before_the_settings_on_pages() {

		let All = vec![
			entry("Fare tuşları", "Erişilebilirlik fare ayarları", "", Launch::Page("SettingsPageAccessMouse".into())),
			entry("Fare ayarları", "", "", Launch::Page("SettingsPageMouse".into())),
			entry("Fare işaretçisi stili", "Fare işaretçisi ve dokunma", "", Launch::Page("SettingsPagePointer".into())),
		];
		let Rows = rows_of(&All, &fold("fare"), &|_| 0);
		assert_eq!(Rows[0].title, "Fare ayarları");
		let Rows = rows_of(&All, &fold("fare tuşları"), &|_| 0);
		assert_eq!(Rows[0].title, "Fare tuşları");

	}

	#[test]
	fn there_are_at_most_four_rows() {

		let Many: Vec<Folded> = (0..30).map(|I| entry(&format!("Ekran ayarı {I}"), "Ekran", "", Launch::Page(format!("P{I}")))).collect();
		assert_eq!(rows_of(&Many, &fold("ekran"), &|_| 0).len(), MAX_SETTINGS);

	}

	#[test]
	fn what_the_user_opens_often_comes_first() {

		let Rows = rows_of(&sample(), &fold("ses"), &|T| if matches!(T, Target::Setting { name, .. } if name == "Ses düzeyi karıştırıcısı") { 500 } else { 0 });
		assert_eq!(Rows[0].title, "Ses düzeyi karıştırıcısı");

	}

	#[test]
	fn multi_word_queries_match_non_adjacent_title_and_keyword_words() {

		let All = vec![
			entry("Add or remove programs", "Apps & features", "uninstall", Launch::Page("SettingsPageAppsSizes".into())),
			entry("Bluetooth and other devices settings", "", "bluetooth;pairing", Launch::Page("SettingsPageDevices".into())),
		];
		assert_eq!(rows_of(&All, &fold("add remove"), &|_| 0)[0].title, "Add or remove programs");
		assert_eq!(rows_of(&All, &fold("bluetooth"), &|_| 0)[0].title, "Bluetooth and other devices settings");
		assert_eq!(rows_of(&All, &fold("bluetooth pairing"), &|_| 0)[0].title, "Bluetooth and other devices settings");

	}
}
