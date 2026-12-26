use std::collections::HashSet;
use std::sync::Arc;

use gpui::*;
use fw_core::format;
use fw_ui::tokens::icon;

use super::FolderView;
use crate::icons;
use crate::t;

pub(super) const STOCK_W: [f32; 7] = [150., 150., 150., 100., 130., 120., 150.];
const EXPLORER_MIN: [f32; 4] = [168., 168., 132., 90.];

const PAD: f32 = 16.;
const AIR: f32 = 14.;
const ARROW: f32 = 16.;
const NARROWEST: f32 = 56.;
const WIDEST: f32 = 300.;

const KINDS: usize = 48;

pub(super) fn fit(Content: f32, Heading: f32, Air: f32) -> f32 {
	((Content + Air).max(Heading + ARROW) + PAD).ceil().clamp(NARROWEST, WIDEST)
}

fn fit_sync(Heading: f32, Number: f32, Rem: f32) -> f32 {

	let Icons = 3.0f32 * f32::from(icon::SM) + (3.0f32 - 1.) * Rem * 0.375;
	let Sorted = Heading + Rem * 0.25 + f32::from(icon::XS) + Number;
	((Icons + AIR).max(Sorted) + Rem).ceil().clamp(NARROWEST, WIDEST)

}

pub(super) fn automatic(Ix: usize, Stored: f32) -> bool {
	Ix < STOCK_W.len() && Stored == STOCK_W[Ix]
}

pub(super) fn kept(Ix: usize, Width: f32) -> u16 {

	let W = Width.round();
	(if automatic(Ix, W) { W + 1. } else { W }) as u16

}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct AutoCols {
	pub w: [Option<f32>; 7],
	pub tags_any: bool,
}

impl AutoCols {
	pub(super) fn apply(&self, mut Stored: [f32; 13]) -> [f32; 13] {

		for Ix in 0..STOCK_W.len() {
			if let (true, Some(W)) = (automatic(Ix, Stored[Ix]), self.w[Ix]) {
				Stored[Ix] = W;
			}
		}
		Stored

	}
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Kinds {
	pub dir: bool,
	pub exts: Vec<Arc<str>>,
	pub longest_more: Option<Arc<str>>,
}

pub(super) fn kinds<'a>(Entries: impl Iterator<Item = (bool, &'a Arc<str>)>) -> Kinds {

	let mut K = Kinds::default();
	let mut Seen: HashSet<&str> = HashSet::new();
	for (Dir, Ext) in Entries {
		if Dir {
			K.dir = true;
		} else if Seen.contains(&**Ext) {
		} else if Seen.len() < KINDS {
			Seen.insert(Ext);
			K.exts.push(Ext.clone());
		} else if K.longest_more.as_ref().is_none_or(|L| Ext.chars().count() > L.chars().count()) {
			K.longest_more = Some(Ext.clone());
		}
	}
	K

}

const PROBE_TIME_MS: i64 = 1_735_426_680_000;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Key {
	listing: u64,
	probes: [String; 2],
	date_format: crate::settings::DatePref,
	language: usize,
	explorer_look: bool,
	size_step: Option<usize>,
	calc_link: bool,
	git: usize,
	font: SharedString,
	rem: u32,
	tags: (usize, u64),
}

fn probes() -> [String; 2] {
	[format::datetime(PROBE_TIME_MS), format::size(1023)]
}

fn folder_tagged<'a>(Store: &'a fw_core::tags::TagStore, Dir: Option<&std::path::Path>, TagsCol: bool) -> Vec<&'a fw_core::tags::Tagged> {

	if !TagsCol || Store.items.is_empty() {
		return Vec::new();
	}
	match Dir {
		Some(D) => Store.tagged_in(D).collect(),
		None => Vec::new(),
	}

}

impl FolderView {
	pub(super) fn refresh_auto_cols(&mut self, Window: &Window, Cx: &App) {

		let Prefs = Cx.global::<crate::settings::Settings>();
		let ExplorerLook = Prefs.windows_file_explorer_theme;
		let DateFormat = Prefs.date_format;
		let Style = Window.text_style();
		let Rem = f32::from(Window.rem_size());
		let Dir = if self.is_search() { None } else { self.location().path() };
		let Store = &Cx.global::<crate::tags::Tags>().0;
		let Tagged = folder_tagged(Store, Dir, self.col_prefs(Cx).tags);
		let TagsSig = Tagged.iter().fold(0u64, |H, T| T.tags.iter().fold(H.rotate_left(7) ^ 0x9E37, |H, Id| H.wrapping_mul(31).wrapping_add(u64::from(*Id))));
		let key = Key {
			listing: self.entries_gen,
			probes: probes(),
			date_format: DateFormat,
			language: t!("Boyut").as_ptr() as usize,
			explorer_look: ExplorerLook,
			size_step: Prefs.size_column_unit.step(),
			calc_link: !self.folder_sizes_here(Cx),
			git: self.git.as_ref().map_or(0, |G| Arc::as_ptr(G) as usize),
			font: Style.font_family.clone(),
			rem: Rem.to_bits(),
			tags: (Tagged.len(), TagsSig),
		};
		if self.auto_key.as_ref() == Some(&key) {
			return;
		}
		let (Sm, Xs) = (px(Rem * 0.875), px(Rem * 0.75));
		let Font = Style.font();
		let Ts = Window.text_system();
		let Width = |S: &str, Size: Pixels| -> f32 {
			if S.is_empty() {
				return 0.;
			}
			let Run = TextRun { len: S.len(), font: Font.clone(), color: Hsla::default(), background_color: None, underline: None, strikethrough: None };
			f32::from(Ts.layout_line(S, Size, &[Run], None).width)
		};
		let Widest = |Texts: &[String], Size: Pixels| Texts.iter().map(|S| Width(S, Size)).fold(0., f32::max);
		let Heading = |Label: &str| Width(Label, Xs);

		let Now = chrono::Utc::now().timestamp_millis();
		let Dates: Vec<String> = [PROBE_TIME_MS, Now - 59 * 60_000, Now - 23 * 3_600_000, Now - 6 * 86_400_000i64].into_iter().map(format::datetime).collect();
		let DateW = Widest(&Dates, Sm);
		let Sizes: Vec<String> = match key.size_step {
			None => [1023, 1023 << 10, 104_752_742, 10_726_932_152, 1023 << 30].iter().map(|B| format::size(*B)).collect(),
			Some(_) => {
				let Most = self.entries.iter().map(|E| if E.is_dir() { 100 << 30 } else { E.size }).max().unwrap_or(0);
				vec![format::size_in_step(Most, key.size_step)]
			}
		};
		let SizeW = Widest(&Sizes, Sm).max(if key.calc_link { Width(t!("Boyutu hesapla"), Xs) } else { 0. });
		let K = kinds(self.entries.iter().take(20_000usize).map(|E| (E.is_dir(), &E.ext)));
		let mut Types: Vec<String> = K.exts.iter().chain(K.longest_more.iter()).map(|Ext| icons::type_label_of(false, Ext)).collect();
		if K.dir {
			Types.push(icons::type_label_of(true, ""));
		}
		let Parts: std::collections::BTreeSet<&str> = self.entries.iter().take(20_000usize).filter_map(|E| icons::part_of_archive(E)).collect();
		Types.extend(Parts.into_iter().map(icons::part_label));
		let TypeW = Widest(&Types, Sm);
		let TagW = Tagged
			.iter()
			.map(|T| {
				let Name = T.tags.first().and_then(|Id| Store.def(*Id)).map(|D| Width(&crate::i18n::td(&D.name), Sm)).unwrap_or(0.);
				T.tags.len() as f32 * 12. + Name
			})
			.fold(0., f32::max);
		let GitW = match (&self.git, Dir) {
			(Some(G), Some(D)) => fw_win::git::states_in(G, D).into_iter().map(|S| Width(super::git_label(S), Sm)).fold(0., f32::max),
			_ => 0.,
		};
		let SortNumber = ["1", "2", "3"].iter().map(|N| Width(N, px(10.))).fold(0., f32::max);
		let TagsAny = Dir.is_none() || !Tagged.is_empty();

		let FitExplorer = |Width: f32, Minimum: f32| if ExplorerLook { Width.max(Minimum) } else { Width };
		self.auto_cols = AutoCols {
			w: [
				Some(FitExplorer(fit(DateW, Heading(t!("Değiştirme tarihi")), AIR), EXPLORER_MIN[0])),
				Some(FitExplorer(fit(DateW, Heading(t!("Oluşturma tarihi")), AIR), EXPLORER_MIN[1])),
				(!Types.is_empty()).then(|| FitExplorer(fit(TypeW, Heading(t!("Tür")), AIR), EXPLORER_MIN[2])),
				Some(FitExplorer(fit(SizeW, Heading(t!("Boyut")), 0.), EXPLORER_MIN[3])),
				(!Tagged.is_empty()).then(|| fit(TagW, Heading(t!("Dosya etiketi")), AIR)),
				(key.git != 0).then(|| fit(GitW, Heading(t!("Git durumu")), AIR)),
				Some(fit_sync(Heading(t!("Eşitleme durumu")), SortNumber, Rem)),
			],
			tags_any: TagsAny,
		};
		self.auto_key = Some(key);

	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use super::{AIR, ARROW, AutoCols, KINDS, Key, Kinds, NARROWEST, PAD, PROBE_TIME_MS, STOCK_W, WIDEST, automatic, fit, fit_sync, folder_tagged, kept, kinds, probes};

	fn sample_key(DateFormat: crate::settings::DatePref) -> Key {
		Key {
			listing: 1,
			probes: probes(),
			date_format: DateFormat,
			language: 0,
			explorer_look: false,
			size_step: None,
			calc_link: false,
			git: 0,
			font: gpui::SharedString::from("Segoe UI"),
			rem: 16.0f32.to_bits(),
			tags: (0, 0),
		}
	}

	#[test]
	fn the_stock_widths_are_the_settings_defaults() {

		let D = crate::settings::ColumnPrefs::default();
		let Stored: Vec<f32> = D.widths.iter().chain(D.extra_widths.iter()).map(|W| f32::from(*W)).collect();
		assert_eq!(Stored, STOCK_W, "a column is automatic while its stored width is the default one: the two lists must agree");

	}

	#[test]
	fn a_column_is_as_wide_as_its_text_or_its_heading() {

		assert_eq!(fit(105., 96., AIR), 105. + AIR + PAD);
		assert_eq!(fit(40., 90., AIR), 90. + ARROW + PAD);
		assert_eq!(fit(62., 34., 0.), 62. + PAD);
		assert_eq!(fit(0., 0., AIR), NARROWEST);
		assert_eq!(fit(900., 40., AIR), WIDEST);
		assert_eq!(fit(100.2, 0., AIR), (100.2f32 + AIR + PAD).ceil(), "whole pixels");

	}

	#[test]
	fn the_sync_column_has_room_for_its_icons_and_its_sorted_heading() {

		assert_eq!(fit_sync(20., 6., 16.), 54. + AIR + 16.);
		assert_eq!(fit_sync(60., 6., 16.), 60. + 4. + 12. + 6. + 16.);
		assert_eq!(fit_sync(75., 6., 20.), 75. + 5. + 12. + 6. + 20.);
		assert_eq!(fit_sync(900., 6., 16.), WIDEST);

	}

	#[test]
	fn a_dragged_column_keeps_its_width_and_only_the_stock_width_is_automatic() {

		let Auto = AutoCols { w: [Some(135.), Some(135.), Some(112.), Some(98.), Some(90.), Some(110.), Some(77.)], tags_any: true };
		let mut Stored = [150., 150., 150., 100., 130., 120., 150., 240., 130., 140., 90., 106., 90.];
		assert_eq!(Auto.apply(Stored), [135., 135., 112., 98., 90., 110., 77., 240., 130., 140., 90., 106., 90.], "commit, file age and duration columns keep their stored widths");
		Stored[2] = 220.;
		assert_eq!(Auto.apply(Stored)[2], 220.);
		assert_eq!(Auto.apply(Stored)[0], 135., "the others stay automatic");
		assert_eq!(AutoCols::default().apply(Stored), Stored);

	}

	#[test]
	fn a_drag_that_ends_on_the_stock_width_is_still_a_width_of_the_users() {

		assert_eq!(kept(0, 150.), 151);
		assert_eq!(kept(3, 99.6), 101, "rounded first: 100 is the size column's stock width");
		assert_eq!(kept(0, 180.4), 180);
		assert_eq!(kept(6, 150.), 151);
		assert_eq!(kept(7, 240.), 240, "the commit columns are never automatic");
		assert!(automatic(2, 150.) && !automatic(2, 151.) && automatic(6, 150.) && !automatic(9, 140.));

	}

	#[test]
	fn the_kinds_of_a_listing() {

		let E = |S: &str| -> Arc<str> { Arc::from(S) };
		let Items = [(true, E("")), (false, E("rs")), (false, E("rs")), (false, E("")), (false, E("toml")), (true, E("d"))];
		let K = kinds(Items.iter().map(|(D, X)| (*D, X)));
		assert!(K.dir);
		assert_eq!(K.exts.iter().map(|X| &**X).collect::<Vec<_>>(), ["rs", "", "toml"], "each once, a folder's own extension not counted");
		assert_eq!(K.longest_more, None);
		assert_eq!(kinds(std::iter::empty()), Kinds::default());

	}

	#[test]
	fn past_the_measured_extensions_the_longest_is_kept() {

		let Many: Vec<(bool, Arc<str>)> = (0..KINDS + 3).map(|I| (false, Arc::from(format!("e{I}{}", if I == KINDS + 1 { "-long-one" } else { "" })))).collect();
		let K = kinds(Many.iter().map(|(D, X)| (*D, X)));
		assert_eq!(K.exts.len(), KINDS);
		assert_eq!(K.longest_more.as_deref(), Some(&*format!("e{}-long-one", KINDS + 1)));
		assert!(!K.dir);

	}

	static DATE_STYLE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

	#[test]
	fn the_date_probe_is_fixed_and_key_stays_stable() {

		let _guard = DATE_STYLE_LOCK.lock().unwrap();
		let P1 = probes();
		let P2 = probes();
		assert!(!P1[0].is_empty(), "the fixed probe formats as a real date, never blank");
		assert_eq!(P1, P2);
		let K1 = sample_key(crate::settings::DatePref::Application);
		let K2 = sample_key(crate::settings::DatePref::Application);
		assert_eq!(K1, K2);
		assert!(PROBE_TIME_MS > 0 && PROBE_TIME_MS < 1_750_000_000_000);

	}

	#[test]
	fn switching_between_relative_and_system_date_styles_invalidates_the_key() {

		use crate::settings::DatePref;
		use fw_core::format::{self, DateStyle};

		let _guard = DATE_STYLE_LOCK.lock().unwrap();
		format::set_date_style(DateStyle::Local);
		let KLocal = sample_key(DatePref::System);
		format::set_date_style(DateStyle::Relative);
		let KRelative = sample_key(DatePref::Application);
		assert_eq!(KLocal.probes[0], KRelative.probes[0]);
		assert_ne!(KLocal, KRelative);

		format::set_date_style(DateStyle::Universal);
		let KUniversal = sample_key(DatePref::Universal);
		assert_ne!(KLocal, KUniversal);
		assert_ne!(KRelative, KUniversal);

		format::set_date_style(DateStyle::Relative);

	}

	#[test]
	fn empty_tag_store_skips_lookup_and_populated_store_returns_folder_items() {

		use std::path::{Path, PathBuf};
		use fw_core::tags::TagStore;

		let mut Store = TagStore::default();
		assert!(Store.items.is_empty());
		assert!(folder_tagged(&Store, Some(Path::new("work")), true).is_empty());
		assert!(folder_tagged(&Store, None, true).is_empty());

		Store.toggle(&[PathBuf::from("work/a.txt"), PathBuf::from("work/sub/b.txt"), PathBuf::from("workshop/c.txt")], 1);
		let InWork = folder_tagged(&Store, Some(Path::new("work")), true);
		assert_eq!(InWork.len(), 1);
		assert_eq!(InWork[0].path, PathBuf::from("work/a.txt"));
		assert!(folder_tagged(&Store, Some(Path::new("work")), false).is_empty(), "hidden tag column skips lookup");
		assert!(folder_tagged(&Store, None, true).is_empty());

	}
}
