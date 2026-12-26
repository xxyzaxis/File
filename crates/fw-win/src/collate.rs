use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Globalization::{LCMapStringEx, LCMAP_SORTKEY};

thread_local! {
	static KEYS: RefCell<HashMap<char, Rc<[u8]>>> = RefCell::new(HashMap::new());
}

pub fn compare_chars(a: char, B: char) -> Ordering {

	if a == B {
		return Ordering::Equal;
	}
	let (Ka, Kb) = (key(a), key(B));
	Ka.cmp(&Kb)

}

pub fn compare_strs(a: &str, B: &str) -> Ordering {
	compare_with(a, B, key)
}

fn compare_with(a: &str, B: &str, KeyOf: impl Fn(char) -> Rc<[u8]>) -> Ordering {

	let (mut Ai, mut Bi) = (a.chars(), B.chars());
	loop {
		match (Ai.next(), Bi.next()) {
			(Some(X), Some(Y)) => {
				let Ord = KeyOf(X).cmp(&KeyOf(Y));
				if Ord != Ordering::Equal {
					return Ord;
				}
			}
			(Some(_), None) => return Ordering::Greater,
			(None, Some(_)) => return Ordering::Less,
			(None, None) => return Ordering::Equal,
		}
	}

}

fn key(C: char) -> Rc<[u8]> {

	if let Some(key) = KEYS.with(|Keys| Keys.borrow().get(&C).cloned()) {
		return key;
	}
	let key: Rc<[u8]> = sort_key(PCWSTR::null(), C).into();
	KEYS.with(|Keys| Keys.borrow_mut().insert(C, Rc::clone(&key)));
	key

}

fn sort_key(Locale: PCWSTR, C: char) -> Vec<u8> {

	let mut Unit = [0u16; 2];
	let Src = C.encode_utf16(&mut Unit);
	let Need = unsafe { LCMapStringEx(Locale, LCMAP_SORTKEY, Src, None, None, None, LPARAM(0)) };
	if Need <= 0 {
		return (C as u32).to_be_bytes().to_vec();
	}
	let mut Buf = vec![0u16; Need as usize];
	let Written = unsafe { LCMapStringEx(Locale, LCMAP_SORTKEY, Src, Some(&mut Buf), None, None, LPARAM(0)) };
	if Written <= 0 || Written > Need {
		return (C as u32).to_be_bytes().to_vec();
	}
	unsafe { std::slice::from_raw_parts(Buf.as_ptr().cast::<u8>(), Written as usize) }.to_vec()

}

#[cfg(test)]
mod tests {
	use super::*;
	use windows::core::w;

	fn zh(a: char, B: char) -> Ordering {
		sort_key(w!("zh-CN"), a).cmp(&sort_key(w!("zh-CN"), B))
	}

	fn cmp(a: &str, B: &str) -> Ordering {
		fw_core::sort::natural_cmp_with(zh, a, B)
	}

	fn cmp_in(Locale: windows::core::PCWSTR, a: &str, B: &str) -> Ordering {
		compare_with(a, B, |C| sort_key(Locale, C).into())
	}

	#[test]
	fn group_initials_follow_the_language_not_the_code_point() {

		let Es = w!("es-ES");
		assert_eq!(cmp_in(Es, "É", "Z"), Ordering::Less);
		assert_eq!(cmp_in(Es, "Ñ", "Z"), Ordering::Less);
		assert_eq!(cmp_in(Es, "E", "É"), Ordering::Less);
		assert_eq!(cmp_in(Es, "É", "F"), Ordering::Less);
		assert_eq!(cmp_in(Es, "N", "Ñ"), Ordering::Less);
		assert_eq!(cmp_in(Es, "Ñ", "O"), Ordering::Less);

	}

	#[test]
	fn the_scripts_a_code_point_cannot_order() {

		assert_eq!(cmp("白", "大"), Ordering::Less);
		assert_eq!(cmp("大", "电"), Ordering::Less);
		assert_eq!(cmp("火", "苹"), Ordering::Less);
		assert_eq!(cmp("苹", "白"), Ordering::Greater);
		assert_eq!(cmp("苹", "Z"), Ordering::Greater);
		assert_eq!(cmp("苹", "9"), Ordering::Greater);

	}

	#[test]
	fn a_pair_the_weights_place_is_never_asked_of_the_collation() {

		assert_eq!(cmp("：", "3"), Ordering::Greater);
		assert_eq!(cmp("é", "f"), Ordering::Less);
		assert_eq!(cmp("é", "e"), Ordering::Greater);

	}

	#[test]
	fn the_order_is_total_over_every_triple_of_a_mixed_alphabet() {

		const ALPHABET: [&str; 22] = [
			"-", "'", "_", "=", ":", "0", "3", "9", "a", "Z", "é", "ö", "白", "大", "苹", "あ", "。", "a1", "a01", "白1",
			"白-", "a-",
		];
		for X in ALPHABET {
			for Y in ALPHABET {
				let Xy = fw_core::sort::natural_cmp_with(compare_chars, X, Y);
				assert_eq!(
					Xy,
					fw_core::sort::natural_cmp_with(compare_chars, Y, X).reverse(),
					"{X} vs {Y} disagrees with {Y} vs {X}"
				);
				for Z in ALPHABET {
					if Xy == Ordering::Greater {
						continue;
					}
					let Yz = fw_core::sort::natural_cmp_with(compare_chars, Y, Z);
					if Yz == Ordering::Greater {
						continue;
					}
					let Xz = fw_core::sort::natural_cmp_with(compare_chars, X, Z);
					assert_ne!(Xz, Ordering::Greater, "{X} <= {Y} <= {Z}, but {X} > {Z}");
				}
			}
		}

	}

	#[test]
	fn whole_names_in_explorer_order() {

		let mut Names =
			vec!["苹果.txt", "Zebra.txt", "电脑10.txt", "大米10.txt", "白菜.txt", "火车.txt", "大米9.txt", "电脑2.txt"];
		Names.sort_by(|a, B| fw_core::sort::natural_cmp_with(zh, a, B));
		assert_eq!(
			Names,
			vec![
				"Zebra.txt",
				"白菜.txt",
				"大米9.txt",
				"大米10.txt",
				"电脑2.txt",
				"电脑10.txt",
				"火车.txt",
				"苹果.txt",
			]
		);

	}
}
