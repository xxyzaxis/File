use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keybindings(BTreeMap<String, Vec<String>>);

fn short(Action: &str) -> &str {
	Action.strip_prefix("foldwick::").unwrap_or(Action)
}

impl Keybindings {
	pub fn record(&mut self, Keys: &str, Action: &str) {

		self.remove(Action);
		self.0.entry(Keys.to_string()).or_default().push(Action.to_string());

	}

	pub fn remove(&mut self, Action: &str) {
		self.0.retain(|_, Holders| {
			Holders.retain(|A| short(A) != short(Action));
			!Holders.is_empty()
		});
	}

	pub fn keys_of(&self, Action: &str) -> Option<&str> {
		self.pairs().find(|(_, A)| short(A) == short(Action)).map(|(K, _)| K)
	}

	pub fn pairs(&self) -> impl Iterator<Item = (&str, &str)> {
		self.0.iter().flat_map(|(Keys, Holders)| Holders.iter().map(move |A| (Keys.as_str(), A.as_str())))
	}
}

impl Serialize for Keybindings {
	fn serialize<S: Serializer>(&self, Serializer: S) -> Result<S::Ok, S::Error> {

		#[derive(Serialize)]
		#[serde(untagged)]
		enum Holders<'a> {
			One(&'a str),
			Many(&'a [String]),
		}
		Serializer.collect_map(self.0.iter().map(|(Keys, Holders)| match Holders.as_slice() {
			[One] => (Keys, Holders::One(One)),
			Many => (Keys, Holders::Many(Many)),
		}))

	}
}

impl<'de> Deserialize<'de> for Keybindings {
	fn deserialize<D: Deserializer<'de>>(Deserializer: D) -> Result<Self, D::Error> {

		let mut Out = BTreeMap::new();
		for (Keys, Value) in BTreeMap::<String, toml::Value>::deserialize(Deserializer)? {
			let Values = match Value {
				toml::Value::Array(List) => List,
				One => vec![One],
			};
			let mut Holders = Vec::new();
			for Value in Values {
				match Value {
					toml::Value::String(Action) => Holders.push(Action),
					Other => log::warn!("keybinding {Keys:?}: ignoring {Other}, not a command's name"),
				}
			}
			if !Holders.is_empty() {
				Out.insert(Keys, Holders);
			}
		}
		Ok(Keybindings(Out))

	}
}

#[cfg(test)]
mod tests {
	use crate::Settings;

	fn read(Text: &str) -> Settings {
		Settings::parse_lenient(Text).unwrap()
	}

	fn pairs(S: &Settings) -> Vec<(&str, &str)> {
		S.keybindings.pairs().collect()
	}

	#[test]
	fn two_commands_recorded_on_the_same_keys_both_keep_them_the_later_one_last() {

		let mut S = Settings::default();
		S.keybindings.record("f8", "CloseOtherTabs");
		S.keybindings.record("f8", "CloseAllTabs");
		assert_eq!(pairs(&S), [("f8", "CloseOtherTabs"), ("f8", "CloseAllTabs")]);
		S.keybindings.record("f8", "CloseOtherTabs");
		assert_eq!(pairs(&S), [("f8", "CloseAllTabs"), ("f8", "CloseOtherTabs")]);

	}

	#[test]
	fn re_recording_clearing_and_resetting_one_holder_leaves_the_other() {

		let mut Both = Settings::default();
		Both.keybindings.record("f8", "CloseOtherTabs");
		Both.keybindings.record("f8", "CloseAllTabs");

		let mut S = Both.clone();
		S.keybindings.record("f9", "CloseAllTabs");
		assert_eq!(pairs(&S), [("f8", "CloseOtherTabs"), ("f9", "CloseAllTabs")]);

		let mut S = Both.clone();
		S.keybindings.record("none:CloseAllTabs", "CloseAllTabs");
		assert_eq!(pairs(&S), [("f8", "CloseOtherTabs"), ("none:CloseAllTabs", "CloseAllTabs")]);

		let mut S = Both.clone();
		S.keybindings.remove("CloseAllTabs");
		assert_eq!(pairs(&S), [("f8", "CloseOtherTabs")]);
		assert!(toml::to_string_pretty(&S).unwrap().contains("[keybindings]\nf8 = \"CloseOtherTabs\"\n"));

	}

	#[test]
	fn recording_replaces_a_hand_written_prefixed_entry() {

		let mut S = read("[keybindings]\nf7 = \"foldwick::CloseAllTabs\"\nf8 = \"CloseOtherTabs\"\n");
		S.keybindings.record("f8", "CloseAllTabs");
		assert_eq!(pairs(&S), [("f8", "CloseOtherTabs"), ("f8", "CloseAllTabs")]);

	}

	#[test]
	fn a_single_holder_stays_a_plain_string_and_shared_keys_survive_a_round_trip() {

		let Single = "[keybindings]\nctrl-k = \"foldwick::NewFolder\"\nf8 = \"CloseOtherTabs\"\n";
		let Text = toml::to_string_pretty(&read(Single)).unwrap();
		assert!(Text.contains(Single), "{Text}");

		let mut S = read(Single);
		S.keybindings.record("f8", "CloseAllTabs");
		let Back = read(&toml::to_string_pretty(&S).unwrap());
		assert_eq!(pairs(&Back), [("ctrl-k", "foldwick::NewFolder"), ("f8", "CloseOtherTabs"), ("f8", "CloseAllTabs")]);
		assert_eq!(Back.keybindings, S.keybindings);

	}

	#[test]
	fn an_invalid_entry_does_not_lose_the_others() {

		let S = read("theme = \"dark\"\n[keybindings]\nf7 = 3\nf8 = [\"CloseOtherTabs\", 4]\nf9 = []\nf10 = \"NewFolder\"\n");
		assert_eq!(pairs(&S), [("f10", "NewFolder"), ("f8", "CloseOtherTabs")]);
		assert_eq!(S.theme, crate::ThemePref::Dark);

	}

	#[test]
	fn a_save_keeps_an_entry_that_could_not_be_read() {

		let File: toml::Table = toml::from_str("[keybindings]\nf7 = 3\nf10 = \"NewFolder\"\n").unwrap();
		let mut S = read(&toml::to_string(&File).unwrap());
		let Base = toml::Table::try_from(&S).unwrap();
		S.keybindings.record("f8", "CloseAllTabs");
		let Mine = toml::Table::try_from(&S).unwrap();
		let Merged = crate::merge::apply(File, &crate::merge::changes(&Base, &Mine));
		let Keys = Merged["keybindings"].as_table().unwrap();
		assert_eq!(Keys["f7"], toml::Value::Integer(3));
		assert_eq!(Keys["f8"].as_str(), Some("CloseAllTabs"));

	}
}
