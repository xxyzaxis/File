use proptest::prelude::*;
use fw_core::format::duration;
use fw_core::rename::tidy_name;
use fw_core::sort::natural_cmp;
use fw_core::sortkeys::path_cmp;
use std::cmp::Ordering;

fn namey() -> impl Strategy<Value = String> {
	proptest::string::string_regex("[ab01 9.:/\\\\|*?<>\"\\-_Zİ\\x01]{0,24}").unwrap()
}

proptest! {
	#[test]
	fn tidy_name_gives_a_name_windows_accepts(s in namey()) {
		let t = tidy_name(&s);
		prop_assert!(!t.chars().any(|c| "\\/:*?\"<>|".contains(c) || (c as u32) < 0x20), "{t:?}");
		prop_assert!(!t.ends_with(' ') && !t.ends_with('.') && !t.starts_with(' '), "{t:?}");
		prop_assert!(!t.contains("  "), "{t:?}");
	}

	#[test]
	fn tidy_name_is_idempotent(s in namey()) {
		let once = tidy_name(&s);
		prop_assert_eq!(tidy_name(&once), once);
	}

	#[test]
	fn natural_cmp_is_a_total_order(a in namey(), b in namey(), c in namey()) {
		prop_assert_eq!(natural_cmp(&a, &a), Ordering::Equal);
		prop_assert_eq!(natural_cmp(&a, &b), natural_cmp(&b, &a).reverse());
		if natural_cmp(&a, &b) != Ordering::Greater && natural_cmp(&b, &c) != Ordering::Greater {
			prop_assert!(natural_cmp(&a, &c) != Ordering::Greater, "{a:?} {b:?} {c:?}");
		}
	}

	#[test]
	fn path_cmp_is_a_total_order(a in namey(), b in namey(), c in namey()) {
		prop_assert_eq!(path_cmp(&a, &b), path_cmp(&b, &a).reverse());
		if path_cmp(&a, &b) != Ordering::Greater && path_cmp(&b, &c) != Ordering::Greater {
			prop_assert!(path_cmp(&a, &c) != Ordering::Greater, "{a:?} {b:?} {c:?}");
		}
	}

	#[test]
	fn duration_reads_back_as_its_seconds(secs in any::<u64>()) {
		let s = duration(secs);
		let parts: Vec<u64> = s.split(':').map(|p| p.parse().unwrap()).collect();
		let back = parts.iter().fold(0u64, |acc, p| acc * 60 + p);
		prop_assert_eq!(back, secs, "{}", s);
	}
}
