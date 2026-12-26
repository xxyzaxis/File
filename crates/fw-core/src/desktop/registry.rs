use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hive {
	CurrentUser,
	LocalMachine,
}

pub trait RegRead {
	fn string(&self, Hive: Hive, Key: &str, Name: &str) -> Option<String>;
	fn dword(&self, Hive: Hive, Key: &str, Name: &str) -> Option<u32>;
	fn binary(&self, Hive: Hive, Key: &str, Name: &str) -> Option<Vec<u8>>;
	fn subkeys(&self, Hive: Hive, Key: &str) -> Vec<String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Val {
	Str(String),
	Dword(u32),
	Bin(Vec<u8>),
}

#[derive(Debug, Default, Clone)]
pub struct MemRegistry {
	values: BTreeMap<(u8, String, String), Val>,
	keys: BTreeMap<(u8, String), String>,
}

fn h(Hive: Hive) -> u8 {
	match Hive {
		Hive::CurrentUser => 0,
		Hive::LocalMachine => 1,
	}
}

impl MemRegistry {
	pub fn new() -> Self {
		Self::default()
	}
	fn touch_key(&mut self, Hive: Hive, Key: &str) {

		let mut Path = String::new();
		for Part in Key.split('\\').filter(|P| !P.is_empty()) {
			if !Path.is_empty() {
				Path.push('\\');
			}
			Path.push_str(Part);
			self.keys.entry((h(Hive), Path.to_lowercase())).or_insert_with(|| Path.clone());
		}

	}
	pub fn with_key(mut self, Hive: Hive, Key: &str) -> Self {

		self.touch_key(Hive, Key);
		self

	}
	pub fn with_string(mut self, Hive: Hive, Key: &str, Name: &str, V: &str) -> Self {

		self.touch_key(Hive, Key);
		self.values.insert((h(Hive), Key.to_lowercase(), Name.to_lowercase()), Val::Str(V.to_string()));
		self

	}
	pub fn with_dword(mut self, Hive: Hive, Key: &str, Name: &str, V: u32) -> Self {

		self.touch_key(Hive, Key);
		self.values.insert((h(Hive), Key.to_lowercase(), Name.to_lowercase()), Val::Dword(V));
		self

	}
	pub fn with_binary(mut self, Hive: Hive, Key: &str, Name: &str, V: &[u8]) -> Self {

		self.touch_key(Hive, Key);
		self.values.insert((h(Hive), Key.to_lowercase(), Name.to_lowercase()), Val::Bin(V.to_vec()));
		self

	}
	pub fn cu_string(self, Key: &str, Name: &str, V: &str) -> Self {
		self.with_string(Hive::CurrentUser, Key, Name, V)
	}
	pub fn cu_dword(self, Key: &str, Name: &str, V: u32) -> Self {
		self.with_dword(Hive::CurrentUser, Key, Name, V)
	}
	pub fn cu_binary(self, Key: &str, Name: &str, V: &[u8]) -> Self {
		self.with_binary(Hive::CurrentUser, Key, Name, V)
	}
	fn get(&self, Hive: Hive, Key: &str, Name: &str) -> Option<&Val> {
		self.values.get(&(h(Hive), Key.trim_matches('\\').to_lowercase(), Name.to_lowercase()))
	}
}

impl RegRead for MemRegistry {
	fn string(&self, Hive: Hive, Key: &str, Name: &str) -> Option<String> {
		match self.get(Hive, Key, Name)? {
			Val::Str(S) => Some(S.clone()),
			_ => None,
		}
	}
	fn dword(&self, Hive: Hive, Key: &str, Name: &str) -> Option<u32> {
		match self.get(Hive, Key, Name)? {
			Val::Dword(D) => Some(*D),
			_ => None,
		}
	}
	fn binary(&self, Hive: Hive, Key: &str, Name: &str) -> Option<Vec<u8>> {
		match self.get(Hive, Key, Name)? {
			Val::Bin(b) => Some(b.clone()),
			_ => None,
		}
	}
	fn subkeys(&self, Hive: Hive, Key: &str) -> Vec<String> {

		let Prefix = format!("{}\\", Key.trim_matches('\\').to_lowercase());
		let mut Out = Vec::new();
		for ((Hv, Lower), Original) in &self.keys {
			if *Hv != h(Hive) {
				continue;
			}
			if let Some(Rest) = Lower.strip_prefix(&Prefix)
				&& !Rest.contains('\\')
			{
				Out.push(Original.rsplit('\\').next().unwrap_or(Original).to_string());
			}
		}
		Out

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_fake_is_case_insensitive_and_typed() {

		let R = MemRegistry::new()
			.cu_string(r"Control Panel\Desktop", "WallPaper", "x")
			.cu_dword(r"Control Panel\Desktop", "TranscodedImageCount", 2)
			.cu_binary(r"Software\A\B", "Blob", &[1, 2, 3])
			.with_dword(Hive::LocalMachine, r"Software\Policies", "NoDesktop", 1);
		let Cu = Hive::CurrentUser;
		assert_eq!(R.string(Cu, r"control panel\DESKTOP", "wallpaper").as_deref(), Some("x"));
		assert_eq!(R.dword(Cu, r"Control Panel\Desktop", "TranscodedImageCount"), Some(2));
		assert_eq!(R.string(Cu, r"Control Panel\Desktop", "TranscodedImageCount"), None, "a dword is not a string");
		assert_eq!(R.binary(Cu, r"Software\A\B", "blob"), Some(vec![1, 2, 3]));
		assert_eq!(R.dword(Cu, r"Software\Policies", "NoDesktop"), None, "other hive");
		assert_eq!(R.dword(Hive::LocalMachine, r"Software\Policies", "NoDesktop"), Some(1));
		assert_eq!(R.subkeys(Cu, "Software"), vec!["A".to_string()]);
		assert_eq!(R.subkeys(Cu, r"Software\A"), vec!["B".to_string()]);
		assert!(R.subkeys(Cu, r"Nope").is_empty());

	}
}
