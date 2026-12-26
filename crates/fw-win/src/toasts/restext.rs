use std::collections::HashMap;
use std::sync::Mutex;

static ANSWERS: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);

pub(super) fn is_reference(Text: &str) -> bool {

	let T = Text.trim_start();
	T.starts_with("@{") || T.get(..12).is_some_and(|P| P.eq_ignore_ascii_case("ms-resource:"))

}

pub(super) fn specs(Text: &str, PackageFull: &str) -> Vec<String> {

	let T = Text.trim();
	if T.starts_with("@{") {
		return vec![T.to_string()];
	}
	let Some(Rest) = T.get(12..).filter(|_| is_reference(T)) else { return Vec::new() };
	if PackageFull.is_empty() || Rest.is_empty() {
		return Vec::new();
	}
	let mut Out = Vec::new();
	if !Rest.starts_with("//")
		&& let Some(Name) = PackageFull.split('_').next().filter(|N| !N.is_empty())
	{
		Out.push(format!("@{{{PackageFull}?ms-resource://{Name}/Resources/{}}}", Rest.trim_start_matches('/')));
	}
	Out.push(format!("@{{{PackageFull}?ms-resource:{Rest}}}"));
	Out

}

pub(super) fn real(Text: String, PackageFull: &str) -> Option<String> {

	if !is_reference(&Text) {
		return Some(Text);
	}
	let Key = format!("{PackageFull}|{}", Text.trim());
	if let Ok(Guard) = ANSWERS.lock()
		&& let Some(Hit) = Guard.as_ref().and_then(|M| M.get(&Key))
	{
		return Hit.clone();
	}
	let Answer = specs(&Text, PackageFull).iter().filter_map(|S| crate::pkgverbs::load_indirect_string(S)).find(|S| !S.trim().is_empty() && !is_reference(S));
	if let Ok(mut Guard) = ANSWERS.lock() {
		let Map = Guard.get_or_insert_with(HashMap::new);
		if Map.len() >= 256usize {
			Map.clear();
		}
		Map.insert(Key, Answer.clone());
	}
	Answer

}

#[cfg(test)]
mod tests {
	use super::{is_reference, real, specs};

	#[test]
	fn words_are_not_a_reference() {

		assert!(!is_reference("Timer done"));
		assert!(!is_reference("10m"));
		assert!(!is_reference(""));
		assert!(!is_reference("see ms-resource:Foo"));
		assert!(is_reference("ms-resource:TimerDoneText"));
		assert!(is_reference("MS-Resource:AppName"));
		assert!(is_reference("@{Microsoft.Foo_1.0.0.0_x64__abc?ms-resource://Microsoft.Foo/Resources/Name}"));

	}

	#[test]
	fn the_long_form_is_asked_first() {

		let Full = "Microsoft.WindowsAlarms_1.1.197.0_x64__8wekyb3d8bbwe";
		assert_eq!(
			specs("ms-resource:TimerDoneText", Full),
			[
				"@{Microsoft.WindowsAlarms_1.1.197.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.WindowsAlarms/Resources/TimerDoneText}",
				"@{Microsoft.WindowsAlarms_1.1.197.0_x64__8wekyb3d8bbwe?ms-resource:TimerDoneText}",
			]
		);
		assert_eq!(specs("ms-resource://Microsoft.Foo/Bar/Name", "Microsoft.Foo_1_x64__a"), ["@{Microsoft.Foo_1_x64__a?ms-resource://Microsoft.Foo/Bar/Name}"]);
		assert_eq!(specs("@{a?b}", ""), ["@{a?b}"]);
		assert!(specs("ms-resource:TimerDoneText", "").is_empty());
		assert!(specs("ms-resource:", Full).is_empty());
		assert!(specs("Timer done", Full).is_empty());

	}

	#[test]
	fn words_come_back_as_they_are_and_a_reference_without_a_package_is_left_out() {

		assert_eq!(real("Timer done".to_string(), ""), Some("Timer done".to_string()));
		assert_eq!(real("ms-resource:TimerDoneText".to_string(), ""), None);

	}

	#[test]
	#[ignore = "asks this PC's packages"]
	fn calculator_says_its_name() {

		let Ok(Full) = std::env::var("FW_TEST_PACKAGE_FULL") else { return };
		let Name = real("ms-resource:AppName".to_string(), &Full);
		println!("{Full} -> {Name:?}");
		assert!(Name.is_some_and(|n| !n.is_empty() && !is_reference(&n)));

	}
}
