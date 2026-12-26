use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::rc::Rc;
use std::sync::OnceLock;

unsafe extern "C" {
	fn strxfrm_l(dest: *mut c_char, src: *const c_char, n: usize, locale: libc::locale_t) -> usize;
}

thread_local! {
	static KEYS: RefCell<HashMap<char, Rc<[u8]>>> = RefCell::new(HashMap::new());
}

pub fn compare_chars(A: char, B: char) -> Ordering {

	if A == B {
		return Ordering::Equal;
	}
	let (Ka, Kb) = (key(A), key(B));
	Ka.cmp(&Kb)

}

pub fn compare_strs(A: &str, B: &str) -> Ordering {
	compare_with(A, B, key)
}

fn compare_with(A: &str, B: &str, KeyOf: impl Fn(char) -> Rc<[u8]>) -> Ordering {

	let (mut Ai, mut Bi) = (A.chars(), B.chars());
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
	let key: Rc<[u8]> = sort_key(user_locale(), C).into();
	KEYS.with(|Keys| Keys.borrow_mut().insert(C, Rc::clone(&key)));
	key

}

fn user_locale() -> libc::locale_t {

	static LOCALE: OnceLock<usize> = OnceLock::new();
	*LOCALE.get_or_init(|| locale_named(c"") as usize) as libc::locale_t

}

fn locale_named(Name: &CStr) -> libc::locale_t {
	unsafe { libc::newlocale(libc::LC_COLLATE_MASK, Name.as_ptr(), std::ptr::null_mut()) }
}

fn sort_key(Locale: libc::locale_t, C: char) -> Vec<u8> {

	let mut Utf8 = [0u8; 4];
	let Ok(Src) = CString::new(C.encode_utf8(&mut Utf8).as_bytes()) else {
		return (C as u32).to_be_bytes().to_vec();
	};
	if Locale.is_null() {
		return (C as u32).to_be_bytes().to_vec();
	}
	let Need = unsafe { strxfrm_l(std::ptr::null_mut(), Src.as_ptr(), 0, Locale) };
	if Need == 0 {
		return (C as u32).to_be_bytes().to_vec();
	}
	let mut Buf = vec![0u8; Need + 1];
	let Written = unsafe { strxfrm_l(Buf.as_mut_ptr().cast(), Src.as_ptr(), Buf.len(), Locale) };
	if Written == 0 || Written > Need {
		return (C as u32).to_be_bytes().to_vec();
	}
	Buf.truncate(Written);
	Buf

}

#[cfg(test)]
mod tests {
	use super::*;

	fn named(Name: &CStr) -> Option<libc::locale_t> {

		let Locale = locale_named(Name);
		(!Locale.is_null()).then_some(Locale)

	}

	fn zh_locale() -> Option<libc::locale_t> {

		static LOCALE: OnceLock<usize> = OnceLock::new();
		let Locale = *LOCALE.get_or_init(|| locale_named(c"zh_CN.UTF-8") as usize);
		(Locale != 0).then_some(Locale as libc::locale_t)

	}

	fn zh(A: char, B: char) -> Ordering {
		sort_key(zh_locale().unwrap_or(std::ptr::null_mut()), A)
			.cmp(&sort_key(zh_locale().unwrap_or(std::ptr::null_mut()), B))
	}

	fn cmp(A: &str, B: &str) -> Ordering {
		fw_core::sort::natural_cmp_with(zh, A, B)
	}

	fn cmp_in(Locale: libc::locale_t, A: &str, B: &str) -> Ordering {
		compare_with(A, B, |C| sort_key(Locale, C).into())
	}

	#[test]
	fn group_initials_follow_the_language_not_the_code_point() {

		let Some(Es) = named(c"es_ES.UTF-8") else { return };
		assert_eq!(cmp_in(Es, "É", "Z"), Ordering::Less);
		assert_eq!(cmp_in(Es, "Ñ", "Z"), Ordering::Less);
		assert_eq!(cmp_in(Es, "E", "É"), Ordering::Less);
		assert_eq!(cmp_in(Es, "É", "F"), Ordering::Less);
		assert_eq!(cmp_in(Es, "N", "Ñ"), Ordering::Less);
		assert_eq!(cmp_in(Es, "Ñ", "O"), Ordering::Less);

	}

	#[test]
	fn the_scripts_a_code_point_cannot_order() {

		if zh_locale().is_none() {
			return;
		}
		assert_eq!(cmp("白", "大"), Ordering::Less);
		assert_eq!(cmp("大", "电"), Ordering::Less);
		assert_eq!(cmp("火", "苹"), Ordering::Less);
		assert_eq!(cmp("苹", "白"), Ordering::Greater);
		assert_eq!(cmp("苹", "Z"), Ordering::Greater);
		assert_eq!(cmp("苹", "9"), Ordering::Greater);

	}

	#[test]
	fn a_pair_the_weights_place_is_never_asked_of_the_collation() {

		if zh_locale().is_none() {
			return;
		}
		assert_eq!(cmp("：", "3"), Ordering::Greater);
		assert_eq!(cmp("é", "f"), Ordering::Greater);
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
	fn whole_names_in_the_order_the_locale_gives() {

		if zh_locale().is_none() {
			return;
		}
		let mut Names =
			vec!["苹果.txt", "Zebra.txt", "电脑10.txt", "大米10.txt", "白菜.txt", "火车.txt", "大米9.txt", "电脑2.txt"];
		Names.sort_by(|A, B| fw_core::sort::natural_cmp_with(zh, A, B));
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
