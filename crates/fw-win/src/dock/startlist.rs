use std::cmp::Ordering;

use crate::apps::App;

#[path = "start_pinyin.rs"]
mod pinyin;

fn rank(c: char, Turkish: bool) -> u32 {

	let Lower = fold_case(c, Turkish);
	if let Some(I) = if Turkish { "abcçdefgğhıijklmnoöpqrsştuüvwxyz".chars().position(|a| a == Lower) } else { None } {
		return 1_000 + I as u32;
	}
	if Lower.is_ascii_digit() {
		return 500 + Lower as u32 - '0' as u32;
	}
	if Lower.is_alphabetic() {
		let Base = strip_accent(Lower);
		if Base.is_ascii_lowercase() {
			let I = if Turkish { "abcçdefgğhıijklmnoöpqrsştuüvwxyz".chars().position(|a| a == Base).unwrap_or(0) } else { Base as usize - 'a' as usize };
			return 1_000 + I as u32;
		}
		return 2_000 + Lower as u32;
	}
	(Lower as u32).min(499)

}

fn fold_case(c: char, Turkish: bool) -> char {
	match (c, Turkish) {
		('I', true) => 'ı',
		('İ', _) => 'i',
		_ => c.to_lowercase().next().unwrap_or(c),
	}
}

fn strip_accent(c: char) -> char {
	match c {
		'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
		'ç' => 'c',
		'è' | 'é' | 'ê' | 'ë' => 'e',
		'ì' | 'í' | 'î' | 'ï' | 'ı' => 'i',
		'ñ' => 'n',
		'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
		'ù' | 'ú' | 'û' | 'ü' => 'u',
		'ý' | 'ÿ' => 'y',
		'ş' => 's',
		'ğ' => 'g',
		Other => Other,
	}
}

pub fn key(Name: &str, Turkish: bool) -> Vec<u32> {
	Name.trim().chars().map(|c| rank(c, Turkish)).collect()
}

pub fn compare(a: &str, b: &str, Turkish: bool) -> Ordering {
	key(a, Turkish)
		.cmp(&key(b, Turkish))
		.then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
		.then_with(|| a.cmp(b))
}

pub fn sort_apps(Apps: &mut [App], Turkish: bool) {
	Apps.sort_by_cached_key(|a| (key(&a.name, Turkish), a.name.to_lowercase(), a.name.clone()));
}

pub fn header_of(Name: &str, Turkish: bool) -> String {

	let Some(c) = Name.trim().chars().next() else { return "&".into() };
	let R = rank(c, Turkish);
	if (1_000..2_000).contains(&R) {
		let Letter = if Turkish { "abcçdefgğhıijklmnoöpqrsştuüvwxyz".chars().nth((R - 1_000) as usize).unwrap_or(c) } else { char::from_u32('a' as u32 + R - 1_000).unwrap_or(c) };
		return upper(Letter, Turkish).to_string();
	}
	if R >= 2_000 {
		return c.to_uppercase().next().unwrap_or(c).to_string();
	}
	if (500..510).contains(&R) { "#".into() } else { "&".into() }

}

fn upper(c: char, Turkish: bool) -> char {
	match (c, Turkish) {
		('i', true) => 'İ',
		('ı', _) => 'I',
		_ => c.to_uppercase().next().unwrap_or(c),
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
	Header(String),
	App(usize),
}

pub fn sort_and_rows(mut Apps: Vec<App>, Turkish: bool) -> (Vec<App>, Vec<Row>) {

	let Some(Pinyin) = pinyin::Pinyin::new() else {
		sort_apps(&mut Apps, Turkish);
		let rows = rows(&Apps, Turkish);
		return (Apps, rows);
	};
	let mut Named: Vec<_> = Apps.into_iter().map(|app| {
		let SortName = Pinyin.name(&app.name);
		(app, SortName)
	}).collect();
	Named.sort_by_cached_key(|(app, SortName)| {
		(key(SortName.as_deref().unwrap_or(&app.name), Turkish), app.name.to_lowercase(), app.name.clone())
	});
	let rows = rows_for(Named.iter().map(|(app, SortName)| SortName.as_deref().unwrap_or(&app.name)), Turkish);
	(Named.into_iter().map(|(app, _)| app).collect(), rows)

}

pub fn rows(Sorted: &[App], Turkish: bool) -> Vec<Row> {
	rows_for(Sorted.iter().map(|a| a.name.as_str()), Turkish)
}

fn rows_for<'a>(Names: impl Iterator<Item = &'a str>, Turkish: bool) -> Vec<Row> {

	let mut Out = Vec::with_capacity(Names.size_hint().0 + 32);
	let mut Last: Option<String> = None;
	for (I, Name) in Names.enumerate() {
		let h = header_of(Name, Turkish);
		if Last.as_ref() != Some(&h) {
			Out.push(Row::Header(h.clone()));
			Last = Some(h);
		}
		Out.push(Row::App(I));
	}
	Out

}

pub fn jump_index(Rows: &[Row], Turkish: bool) -> Vec<(char, Option<usize>)> {

	let Letters = if Turkish { "ABCÇDEFGĞHIİJKLMNOÖPQRSŞTUÜVWXYZ" } else { "ABCDEFGHIJKLMNOPQRSTUVWXYZ" };
	let mut Cells: Vec<_> = "&#".chars().chain(Letters.chars()).chain(['🌐']).map(|c| (c, None)).collect();
	let Other = Cells.len() - 1;
	for (I, Row) in Rows.iter().enumerate() {
		if let Row::Header(Header) = Row {
			let Slot = Cells[..Other].iter().position(|(c, _)| Header.starts_with(*c)).unwrap_or(Other);
			Cells[Slot].1.get_or_insert(I);
		}
	}
	Cells

}

pub fn row_of_app(Rows: &[Row], app: usize) -> Option<usize> {
	Rows.iter().position(|R| *R == Row::App(app))
}

pub fn last_visible_app(Rows: &[Row], TopPx: f32, ViewportPx: f32, RowPx: f32) -> Option<usize> {

	if !(RowPx > 0.0 && ViewportPx >= RowPx && TopPx.is_finite() && ViewportPx.is_finite()) || Rows.is_empty() {
		return None;
	}
	let N = (((TopPx.max(0.0) + ViewportPx) / RowPx + 1e-3).floor() as usize).min(Rows.len());
	Rows[..N].iter().rev().find_map(|R| match R {
		Row::App(J) => Some(*J),
		Row::Header(_) => None,
	})

}

pub const GRID_COLS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
	Pin(usize),
	App(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
	Left,
	Right,
	Up,
	Down,
	PageUp,
	PageDown,
}

pub const PAGE: usize = 8;

pub fn step(Cur: Option<Cursor>, Mv: Move, Pins: usize, Apps: usize) -> Option<Cursor> {

	let First = || if Pins > 0 { Some(Cursor::Pin(0)) } else if Apps > 0 { Some(Cursor::App(0)) } else { None };
	let Some(Cur) = Cur else {
		return match Mv {
			Move::Down | Move::Right | Move::PageDown => First(),
			_ => None,
		};
	};
	match Cur {
		Cursor::Pin(I) => {
			let I = I.min(Pins.saturating_sub(1));
			Some(match Mv {
				Move::Left => Cursor::Pin(I.saturating_sub(1)),
				Move::Right => Cursor::Pin((I + 1).min(Pins.saturating_sub(1))),
				Move::Up | Move::PageUp => Cursor::Pin(if I >= GRID_COLS { I - GRID_COLS } else { I }),
				Move::Down | Move::PageDown => {
					if (I / GRID_COLS + 1) * GRID_COLS < Pins {
						Cursor::Pin((I + GRID_COLS).min(Pins - 1))
					} else if Apps > 0 {
						Cursor::App(0)
					} else {
						Cursor::Pin(I)
					}
				}
			})
		}
		Cursor::App(J) => {
			let J = J.min(Apps.saturating_sub(1));
			Some(match Mv {
				Move::Left | Move::Right => Cursor::App(J),
				Move::Up => {
					if J > 0 {
						Cursor::App(J - 1)
					} else if Pins > 0 {
						Cursor::Pin(Pins - 1)
					} else {
						Cursor::App(0)
					}
				}
				Move::Down => Cursor::App((J + 1).min(Apps.saturating_sub(1))),
				Move::PageUp => Cursor::App(J.saturating_sub(PAGE)),
				Move::PageDown => Cursor::App((J + PAGE).min(Apps.saturating_sub(1))),
			})
		}
	}

}

pub fn step_results(Selected: usize, Up: bool, N: usize) -> usize {
	if N == 0 {
		0
	} else if Up {
		(Selected + N - 1) % N
	} else {
		(Selected + 1) % N
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn jump_index_uses_existing_headers_and_disables_empty_letters() {

		use super::*;
		let Rows = vec![Row::Header("#".into()), Row::App(0), Row::Header("C".into()), Row::App(1),
			Row::Header("安".into()), Row::App(2), Row::Header("微".into()), Row::App(3)];
		let Cells = jump_index(&Rows, false);
		let Cell = |Letter| Cells.iter().find(|(c, _)| *c == Letter).unwrap().1;
		assert_eq!(Cell('#'), Some(0));
		assert_eq!(Cell('C'), Some(2));
		assert_eq!(Cell('A'), None);
		assert_eq!(Cell('🌐'), Some(4));
		let Cells = jump_index(&[Row::Header("I".into()), Row::App(0), Row::Header("İ".into()), Row::App(1)], true);
		assert!(Cells.contains(&('I', Some(0))) && Cells.contains(&('İ', Some(2))));

	}
	use super::*;

	fn apps(Names: &[&str]) -> Vec<App> {
		Names.iter().enumerate().map(|(I, N)| App { name: (*N).into(), id: format!("id{I}") }).collect()
	}

	fn sorted_names(Names: &[&str], Turkish: bool) -> Vec<String> {

		let mut a = apps(Names);
		sort_apps(&mut a, Turkish);
		a.into_iter().map(|X| X.name).collect()

	}

	#[test]
	fn chinese_names_share_the_latin_index_and_keep_their_display_names() {

		let Sample = ["Zoom", "  小米互联服务", "微信", "XBox", "阿里云", "7-Zip", "Яндекс"];
		for Turkish in [false, true] {
			let (Sorted, Rows) = sort_and_rows(apps(&Sample), Turkish);
			if pinyin::Pinyin::new().is_none() {
				let mut Fallback = apps(&Sample);
				sort_apps(&mut Fallback, Turkish);
				assert_eq!(Rows, super::rows(&Fallback, Turkish));
				assert_eq!(Sorted.iter().map(|a| &a.id).collect::<Vec<_>>(), Fallback.iter().map(|a| &a.id).collect::<Vec<_>>());
				continue;
			}
			let Jump = jump_index(&Rows, Turkish);
			let At = Jump.iter().find(|&&(c, _)| c == 'X').unwrap().1.unwrap();
			assert_eq!(Rows[At], Row::Header("X".into()));
			assert_eq!(Rows[At + 1..At + 3], [Row::App(3), Row::App(4)]);
			assert_eq!(Sorted[3].name, "XBox");
			assert_eq!(Sorted[4].name, Sample[1]);
			assert_eq!(Sorted[4].id, "id1");
			assert_eq!(Rows.iter().filter(|r| **r == Row::Header("X".into())).count(), 1);
			assert!(Jump.contains(&('W', Some(At - 2))));
			assert!(Jump.contains(&('A', Some(2))));
			assert!(Jump.iter().any(|&(c, row)| c == '🌐' && row.is_some()));
		}

	}

	#[test]
	fn turkish_letters_sort_where_the_turkish_alphabet_puts_them() {

		let Got = sorted_names(&["Zip", "Şifre", "Sayaç", "Ürün", "Uygulama", "Çalış", "Cep", "Dosya", "Öğren", "Orman", "Ilık", "İzle", "Hesap", "Gül", "Ğ", "Pano"], true);
		assert_eq!(Got, ["Cep", "Çalış", "Dosya", "Gül", "Ğ", "Hesap", "Ilık", "İzle", "Orman", "Öğren", "Pano", "Sayaç", "Şifre", "Uygulama", "Ürün", "Zip"]);

	}

	#[test]
	fn dotted_and_dotless_i_are_different_letters_in_turkish() {

		assert_eq!(compare("Işık", "İzle", true), Ordering::Less);
		assert_eq!(compare("ılık", "ilik", true), Ordering::Less);
		assert_eq!(compare("Isı", "İsim", true), Ordering::Less);
		assert_eq!(key("I", false), key("i", false));
		assert_ne!(key("I", true), key("i", true));
		assert_eq!(key("İ", true), key("i", true));

	}

	#[test]
	fn symbols_come_first_then_digits_then_letters_and_case_does_not_matter() {

		let Got = sorted_names(&["zeta", "7-Zip", "Alpha", "(Beta)", "alpha2", "3D Builder", "Ábaküs"], true);
		assert_eq!(Got, ["(Beta)", "3D Builder", "7-Zip", "Ábaküs", "Alpha", "alpha2", "zeta"]);
		assert_eq!(compare("alpha", "ALPHA", true), "alpha".cmp("ALPHA"), "only a tie-break by the exact text");

	}

	#[test]
	fn without_the_turkish_alphabet_accents_are_ignored_for_the_order() {

		let Got = sorted_names(&["Zebra", "Çay", "Cep", "Écran", "Eda", "Öl", "Olu"], false);
		assert_eq!(Got, ["Çay", "Cep", "Écran", "Eda", "Öl", "Olu", "Zebra"]);

	}

	#[test]
	fn headers_are_the_first_letter_in_capitals_with_the_turkish_ones_kept_apart() {

		assert_eq!(header_of("çalış", true), "Ç");
		assert_eq!(header_of("ışık", true), "I");
		assert_eq!(header_of("izle", true), "İ");
		assert_eq!(header_of("İzle", true), "İ");
		assert_eq!(header_of("şifre", true), "Ş");
		assert_eq!(header_of("ğ", true), "Ğ");
		assert_eq!(header_of("öğren", true), "Ö");
		assert_eq!(header_of("ürün", true), "Ü");
		assert_eq!(header_of("Chrome", true), "C");
		assert_eq!(header_of("7-Zip", true), "#");
		assert_eq!(header_of("(Beta)", true), "&");
		assert_eq!(header_of("  ", true), "&");
		assert_eq!(header_of("çay", false), "C");
		assert_eq!(header_of("izle", false), "I");
		assert_eq!(header_of("Éclair", false), "E");
		assert_eq!(header_of("Яндекс", false), "Я");

	}

	#[test]
	fn a_header_comes_before_the_first_app_of_each_letter_and_each_letter_has_one_header() {

		let mut a = apps(&["Ayarlar", "Arşiv", "Çizim", "Cep", "Hesap Makinesi", "Işık", "İzle", "7-Zip"]);
		sort_apps(&mut a, true);
		let R = rows(&a, true);
		let Headers: Vec<&str> = R.iter().filter_map(|X| if let Row::Header(h) = X { Some(h.as_str()) } else { None }).collect();
		assert_eq!(Headers, ["#", "A", "C", "Ç", "H", "I", "İ"]);
		let Idx: Vec<usize> = R.iter().filter_map(|X| if let Row::App(I) = X { Some(*I) } else { None }).collect();
		assert_eq!(Idx, (0..a.len()).collect::<Vec<_>>());
		assert!(matches!(R[0], Row::Header(_)));
		assert!(matches!(R[1], Row::App(0)));
		assert_eq!(row_of_app(&R, 0), Some(1));
		assert_eq!(row_of_app(&R, 99), None);
		assert!(R.windows(2).all(|w| !(matches!(w[0], Row::Header(_)) && matches!(w[1], Row::Header(_)))));
		assert!(rows(&[], true).is_empty());

	}

	#[test]
	fn three_hundred_apps_sort_into_contiguous_letters() {

		let Letters: Vec<char> = "abcçdefgğhıijklmnoöpqrsştuüvwxyz".chars().collect();
		let mut Names = Vec::new();
		for I in 0..300 {
			let a = Letters[(I * 7) % Letters.len()];
			let b = Letters[(I * 13 + 5) % Letters.len()];
			Names.push(format!("{}{}{}", a.to_uppercase(), b, I));
		}
		let mut a = apps(&Names.iter().map(String::as_str).collect::<Vec<_>>());
		sort_apps(&mut a, true);
		let R = rows(&a, true);
		let mut Seen = std::collections::HashSet::new();
		for Row in &R {
			if let Row::Header(h) = Row {
				assert!(Seen.insert(h.clone()), "header {h} twice");
			}
		}
		assert!(a.windows(2).all(|w| compare(&w[0].name, &w[1].name, true) != Ordering::Greater));

	}

	#[test]
	fn down_from_nothing_lands_on_the_first_pin_or_the_first_app() {

		assert_eq!(step(None, Move::Down, 5, 10), Some(Cursor::Pin(0)));
		assert_eq!(step(None, Move::Down, 0, 10), Some(Cursor::App(0)));
		assert_eq!(step(None, Move::Down, 0, 0), None);
		assert_eq!(step(None, Move::Up, 5, 10), None);

	}

	#[test]
	fn the_grid_moves_by_cells_and_rows_and_falls_through_to_the_list() {

		assert_eq!(step(Some(Cursor::Pin(0)), Move::Right, 8, 10), Some(Cursor::Pin(1)));
		assert_eq!(step(Some(Cursor::Pin(7)), Move::Right, 8, 10), Some(Cursor::Pin(7)), "no wrap");
		assert_eq!(step(Some(Cursor::Pin(0)), Move::Left, 8, 10), Some(Cursor::Pin(0)));
		assert_eq!(step(Some(Cursor::Pin(2)), Move::Down, 8, 10), Some(Cursor::Pin(7)), "the partial row's last cell");
		assert_eq!(step(Some(Cursor::Pin(7)), Move::Up, 8, 10), Some(Cursor::Pin(1)));
		assert_eq!(step(Some(Cursor::Pin(7)), Move::Down, 8, 10), Some(Cursor::App(0)));
		assert_eq!(step(Some(Cursor::Pin(7)), Move::Down, 8, 0), Some(Cursor::Pin(7)), "no list to fall into");
		assert_eq!(step(Some(Cursor::Pin(3)), Move::Up, 8, 10), Some(Cursor::Pin(3)), "top row");

	}

	#[test]
	fn the_list_moves_by_apps_and_pages_and_climbs_back_into_the_grid() {

		assert_eq!(step(Some(Cursor::App(3)), Move::Down, 5, 10), Some(Cursor::App(4)));
		assert_eq!(step(Some(Cursor::App(9)), Move::Down, 5, 10), Some(Cursor::App(9)));
		assert_eq!(step(Some(Cursor::App(0)), Move::Up, 5, 10), Some(Cursor::Pin(4)));
		assert_eq!(step(Some(Cursor::App(0)), Move::Up, 0, 10), Some(Cursor::App(0)));
		assert_eq!(step(Some(Cursor::App(3)), Move::PageDown, 5, 100), Some(Cursor::App(3 + PAGE)));
		assert_eq!(step(Some(Cursor::App(3)), Move::PageUp, 5, 100), Some(Cursor::App(0)));
		assert_eq!(step(Some(Cursor::App(95)), Move::PageDown, 5, 100), Some(Cursor::App(99)));
		assert_eq!(step(Some(Cursor::App(3)), Move::Left, 5, 10), Some(Cursor::App(3)));

	}

	#[test]
	fn a_cursor_beyond_a_list_that_shrank_is_pulled_back() {

		assert_eq!(step(Some(Cursor::App(50)), Move::Up, 0, 10), Some(Cursor::App(8)));
		assert_eq!(step(Some(Cursor::Pin(50)), Move::Left, 3, 10), Some(Cursor::Pin(1)));

	}

	#[test]
	fn results_wrap_at_both_ends() {

		assert_eq!(step_results(0, true, 5), 4);
		assert_eq!(step_results(4, false, 5), 0);
		assert_eq!(step_results(2, false, 5), 3);
		assert_eq!(step_results(0, true, 0), 0);

	}

	#[test]
	fn the_app_nearest_to_a_field_below_is_the_last_app_fully_in_view() {

		let Rows = vec![Row::Header("A".into()), Row::App(0), Row::App(1), Row::Header("B".into()), Row::App(2), Row::App(3)];
		assert_eq!(last_visible_app(&Rows, 0.0, 120.0, 40.0), Some(1), "rows 0..3 are in view: the last app among them");
		assert_eq!(last_visible_app(&Rows, 40.0, 120.0, 40.0), Some(1));
		assert_eq!(last_visible_app(&Rows, 20.0, 120.0, 40.0), Some(1));
		assert_eq!(last_visible_app(&Rows, 120.0, 120.0, 40.0), Some(3));
		assert_eq!(last_visible_app(&Rows, 0.0, 1000.0, 40.0), Some(3));
		assert_eq!(last_visible_app(&Rows, 0.0, 0.0, 40.0), None);
		assert_eq!(last_visible_app(&Rows, 0.0, 120.0, 0.0), None);
		assert_eq!(last_visible_app(&Rows, 0.0, 39.0, 40.0), None, "not even one whole row");
		assert_eq!(last_visible_app(&Rows, 0.0, 40.0, 40.0), None, "only the first header fits");
		assert_eq!(last_visible_app(&[], 0.0, 120.0, 40.0), None);
		assert_eq!(last_visible_app(&Rows, f32::NAN, 120.0, 40.0), None);

	}
}
