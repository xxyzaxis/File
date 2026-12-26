use fw_win::weather::{Condition, condition};

use crate::t;

pub fn condition_label(C: Condition) -> Option<&'static str> {
	Some(match C {
		Condition::Clear => crate::i18n::tx("Açık", "Clear"),
		Condition::MainlyClear => t!("Çoğunlukla açık"),
		Condition::PartlyCloudy => t!("Parçalı bulutlu"),
		Condition::Overcast => t!("Çok bulutlu"),
		Condition::Fog => t!("Sisli"),
		Condition::Drizzle => t!("Çisenti"),
		Condition::Rain => t!("Yağmurlu"),
		Condition::FreezingRain => t!("Buzlu yağmur"),
		Condition::RainShowers => t!("Sağanak"),
		Condition::Snow => t!("Karlı"),
		Condition::SnowGrains => t!("Kar taneleri"),
		Condition::SnowShowers => t!("Kar sağanağı"),
		Condition::Thunderstorm => t!("Gök gürültülü"),
		Condition::ThunderstormHail => t!("Dolulu fırtına"),
		Condition::Unknown => return None,
	})
}

pub fn code_label(Code: u8) -> Option<&'static str> {
	condition_label(condition(Code))
}

#[cfg(test)]
mod tests {
	use super::*;

	const GROUPS: [Condition; 14] = [
		Condition::Clear,
		Condition::MainlyClear,
		Condition::PartlyCloudy,
		Condition::Overcast,
		Condition::Fog,
		Condition::Drizzle,
		Condition::Rain,
		Condition::FreezingRain,
		Condition::RainShowers,
		Condition::Snow,
		Condition::SnowGrains,
		Condition::SnowShowers,
		Condition::Thunderstorm,
		Condition::ThunderstormHail,
	];

	#[test]
	fn every_group_has_its_own_words() {

		let Labels: Vec<&str> = GROUPS.iter().map(|C| condition_label(*C).unwrap_or_else(|| panic!("{C:?} has no text"))).collect();
		assert!(Labels.iter().all(|l| !l.trim().is_empty() && l.chars().count() <= 24), "{Labels:?}");
		let Distinct: std::collections::HashSet<_> = Labels.iter().collect();
		assert_eq!(Distinct.len(), GROUPS.len(), "two groups share a text: {Labels:?}");
		assert_eq!(condition_label(Condition::Unknown), None);

	}

	#[test]
	fn every_documented_code_has_words() {

		for Code in [0u8, 1, 2, 3, 45, 48, 51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81, 82, 85, 86, 95, 96, 99] {
			assert!(code_label(Code).is_some(), "code {Code}");
		}
		for Code in 0..=255u8 {
			assert_eq!(code_label(Code).is_some(), condition(Code) != Condition::Unknown, "code {Code}");
		}
		for Code in [4u8, 10, 44, 100, 255] {
			assert_eq!(code_label(Code), None, "code {Code}");
		}
		assert_eq!(code_label(61), code_label(65));
		assert_eq!(code_label(45), code_label(48));
		assert_ne!(code_label(61), code_label(80), "rain and showers differ");

	}
}
