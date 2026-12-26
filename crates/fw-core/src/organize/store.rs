use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::rule::Rule;

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulesFile {
	pub version: u32,
	pub auto_enabled: bool,
	pub next_id: u32,
	pub rules: Vec<Rule>,
}

impl Default for RulesFile {
	fn default() -> Self {
		Self { version: VERSION, auto_enabled: false, next_id: 1, rules: Vec::new() }
	}
}

#[derive(Debug, Clone, PartialEq)]
pub enum LoadOutcome {
	Missing,
	Loaded(RulesFile),
	Corrupt { moved_to: Option<PathBuf>, reason: String },
	Unreadable { reason: String },
}

impl RulesFile {
	pub fn load(path: &Path) -> LoadOutcome {

		let Text = match crate::read_config(path) {
			Ok(T) => T,
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => return LoadOutcome::Missing,
			Err(E) if E.kind() == std::io::ErrorKind::InvalidData => return corrupt(path, E.to_string()),
			Err(E) => return LoadOutcome::Unreadable { reason: E.to_string() },
		};
		let Text = Text.trim_start_matches('\u{feff}');
		let Value: serde_json::Value = match serde_json::from_str(Text) {
			Ok(V) => V,
			Err(E) => return corrupt(path, E.to_string()),
		};
		if !Value.is_object() {
			return corrupt(path, "the file is not a JSON object".into());
		}
		let Version = Value.get("version").and_then(serde_json::Value::as_u64).unwrap_or(1);
		if Version > VERSION as u64 {
			return corrupt(path, format!("version {Version}, this build reads up to {VERSION}"));
		}
		match serde_json::from_value::<RulesFile>(Value) {
			Ok(mut F) => {
				F.version = VERSION;
				let mut Seen = std::collections::HashSet::new();
				let mut Next = F.next_id.max(1);
				for R in &mut F.rules {
					if R.id == 0 || !Seen.insert(R.id) {
						R.id = Next;
						Next += 1;
						Seen.insert(R.id);
					}
					Next = Next.max(R.id + 1);
				}
				F.next_id = Next;
				LoadOutcome::Loaded(F)
			}
			Err(E) => corrupt(path, E.to_string()),
		}

	}

	pub fn save(&self, path: &Path) -> std::io::Result<()> {

		static LOCK: parking_lot::Mutex<u64> = parking_lot::Mutex::new(0);
		let mut N = LOCK.lock();
		*N += 1;
		if let Some(D) = path.parent() {
			std::fs::create_dir_all(D)?;
		}
		let Tmp = path.with_extension(format!("json.{}.{}.tmp", std::process::id(), *N));
		let Bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
		std::fs::write(&Tmp, Bytes)?;
		std::fs::rename(&Tmp, path).inspect_err(|_| {
			let _ = std::fs::remove_file(&Tmp);
		})

	}

	pub fn rule(&self, Id: u32) -> Option<&Rule> {
		self.rules.iter().find(|R| R.id == Id)
	}

	pub fn add(&mut self, mut rule: Rule) -> u32 {

		let Id = self.next_id.max(self.rules.iter().map(|R| R.id + 1).max().unwrap_or(1));
		self.next_id = Id + 1;
		rule.id = Id;
		self.rules.push(rule);
		Id

	}

	pub fn put(&mut self, rule: Rule) -> u32 {

		if rule.id != 0
			&& let Some(Slot) = self.rules.iter_mut().find(|R| R.id == rule.id)
		{
			let Id = rule.id;
			*Slot = rule;
			return Id;
		}
		self.add(rule)

	}

	pub fn remove(&mut self, Id: u32) {
		self.rules.retain(|R| R.id != Id);
	}

	pub fn shift(&mut self, Id: u32, By: i32) {

		let Some(I) = self.rules.iter().position(|R| R.id == Id) else { return };
		let J = I as i64 + By as i64;
		if J >= 0 && (J as usize) < self.rules.len() {
			self.rules.swap(I, J as usize);
		}

	}

	pub fn has_auto(&self) -> bool {
		self.auto_enabled && self.rules.iter().any(|R| R.enabled && R.auto)
	}
}

fn corrupt(path: &Path, Reason: String) -> LoadOutcome {

	let Ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_millis()).unwrap_or(0);
	let mut Name = path.file_name().map(|N| N.to_os_string()).unwrap_or_default();
	Name.push(format!(".bozuk-{Ms}"));
	let Aside = path.with_file_name(Name);
	let MovedTo = std::fs::rename(path, &Aside).ok().map(|_| Aside);
	LoadOutcome::Corrupt { moved_to: MovedTo, reason: Reason }

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::organize::rule::{Action, Cmp, Condition, FileKind, Join, NameOp, TimeField};

	fn temp(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-organize-store-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn sample() -> Rule {
		Rule {
			name: "İndirilenler: resimler".into(),
			folder: PathBuf::from(r"C:\Users\Ali\Downloads"),
			subfolders: true,
			join: Join::Any,
			conditions: vec![
				Condition::Name { op: NameOp::Wildcard, text: "IMG_*.jp?".into() },
				Condition::Extension { list: vec!["jpg".into(), "png".into()] },
				Condition::Kind { kinds: vec![FileKind::Image, FileKind::Video] },
				Condition::Size { cmp: Cmp::Greater, bytes: 5 << 20 },
				Condition::Age { field: TimeField::Created, cmp: Cmp::Less, days: 14 },
			],
			action: Action::MoveToTemplate { template: r"C:\Users\Ali\Pictures\{year}\{month}".into() },
			auto: true,
			..Rule::default()
		}
	}

	#[test]
	fn a_file_round_trips() {

		let Dir = temp("round");
		let path = Dir.join("organizer.json");
		assert_eq!(RulesFile::load(&path), LoadOutcome::Missing);
		let mut F = RulesFile { auto_enabled: true, ..RulesFile::default() };
		let A = F.add(sample());
		let mut Second = sample();
		Second.name = "ikinci".into();
		Second.action = Action::Recycle;
		let b = F.add(Second);
		let mut Third = sample();
		Third.action = Action::Rename { template: "{year}-{name}.{ext}".into() };
		Third.enabled = false;
		F.add(Third);
		let mut Fourth = sample();
		Fourth.action = Action::MoveTo { folder: PathBuf::from(r"D:\Arşiv") };
		F.add(Fourth);
		assert_eq!((A, b), (1, 2));
		F.save(&path).unwrap();
		let LoadOutcome::Loaded(Back) = RulesFile::load(&path) else { panic!("not loaded") };
		assert_eq!(Back, F);
		let Text = std::fs::read_to_string(&path).unwrap();
		assert!(Text.contains("\"version\": 1") && Text.contains("\"auto_enabled\": true"), "{Text}");
		let Names: Vec<String> = std::fs::read_dir(&Dir).unwrap().flatten().map(|E| E.file_name().to_string_lossy().into_owned()).collect();
		assert_eq!(Names, ["organizer.json"]);
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_broken_file_is_moved_aside_and_reported() {

		let Dir = temp("corrupt");
		let path = Dir.join("organizer.json");
		std::fs::write(&path, "{ \"rules\": [ {oops").unwrap();
		let LoadOutcome::Corrupt { moved_to: MovedTo, reason: Reason } = RulesFile::load(&path) else { panic!("not corrupt") };
		assert!(!Reason.is_empty());
		let Aside = MovedTo.expect("renamed");
		assert!(Aside.file_name().unwrap().to_string_lossy().starts_with("organizer.json.bozuk-"));
		assert!(!path.exists());
		assert_eq!(std::fs::read_to_string(&Aside).unwrap(), "{ \"rules\": [ {oops");
		assert_eq!(RulesFile::load(&path), LoadOutcome::Missing);
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn wrong_shapes_are_corrupt_too() {

		let Dir = temp("shape");
		for (I, Text) in ["[]", "42", "{\"rules\": 5}", "{\"rules\": [{\"action\": {\"type\": \"explode\"}}]}", "\u{0}\u{1}"].iter().enumerate() {
			let path = Dir.join(format!("o{I}.json"));
			std::fs::write(&path, Text).unwrap();
			assert!(matches!(RulesFile::load(&path), LoadOutcome::Corrupt { moved_to: Some(_), .. }), "{Text}");
			assert!(!path.exists(), "{Text}");
		}
		let path = Dir.join("bin.json");
		std::fs::write(&path, [0xff, 0xfe, 0xfd, 0x80]).unwrap();
		assert!(matches!(RulesFile::load(&path), LoadOutcome::Corrupt { .. }));
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_newer_version_is_kept_aside_not_dropped() {

		let Dir = temp("newer");
		let path = Dir.join("organizer.json");
		std::fs::write(&path, "{\"version\": 99, \"rules\": []}").unwrap();
		let LoadOutcome::Corrupt { moved_to: MovedTo, reason: Reason } = RulesFile::load(&path) else { panic!() };
		assert!(Reason.contains("99"));
		assert!(MovedTo.unwrap().exists());
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn missing_fields_take_their_defaults_and_ids_are_repaired() {

		let Dir = temp("defaults");
		let path = Dir.join("organizer.json");
		std::fs::write(
			&path,
			"\u{feff}{\"version\": 1, \"rules\": [{\"id\": 5, \"name\": \"a\", \"folder\": \"C:\\\\x\"}, {\"id\": 5, \"name\": \"b\"}, {\"name\": \"c\"}]}",
		)
		.unwrap();
		let LoadOutcome::Loaded(F) = RulesFile::load(&path) else { panic!() };
		assert!(!F.auto_enabled, "off unless the file says so");
		let Ids: Vec<u32> = F.rules.iter().map(|R| R.id).collect();
		assert_eq!(Ids, [5, 6, 7]);
		assert_eq!(F.next_id, 8);
		assert!(F.rules.iter().all(|R| R.enabled && !R.auto && !R.subfolders));
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn editing_the_list() {

		let mut F = RulesFile::default();
		let A = F.add(Rule { name: "a".into(), ..Rule::default() });
		let b = F.add(Rule { name: "b".into(), ..Rule::default() });
		let C = F.put(Rule { name: "c".into(), ..Rule::default() });
		assert_eq!([A, b, C], [1, 2, 3]);
		assert_eq!(F.put(Rule { id: b, name: "B".into(), ..Rule::default() }), b);
		assert_eq!(F.rule(b).unwrap().name, "B");
		F.shift(C, -1);
		assert_eq!(F.rules.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 3, 2]);
		F.shift(1, -1);
		F.shift(2, 1);
		assert_eq!(F.rules.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 3, 2]);
		F.remove(3);
		let D = F.add(Rule::default());
		assert_eq!(D, 4);
		assert!(!F.has_auto());
		F.auto_enabled = true;
		assert!(!F.has_auto());
		F.rules[0].auto = true;
		assert!(F.has_auto());
		F.rules[0].enabled = false;
		assert!(!F.has_auto());

	}
}
