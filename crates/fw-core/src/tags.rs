use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TagDef {
	pub id: u32,
	pub name: String,
	pub color: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tagged {
	pub path: PathBuf,
	pub tags: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TagStore {
	pub defs: Vec<TagDef>,
	pub items: BTreeMap<String, Tagged>,
	pub next_id: u32,
	#[serde(skip)]
	unreadable: bool,
}

impl Default for TagStore {
	fn default() -> Self {

		let Defaults = [
			("Kırmızı", 0xFF453A),
			("Turuncu", 0xFF9F0A),
			("Sarı", 0xFFD60A),
			("Yeşil", 0x30D158),
			("Mavi", 0x0A84FF),
			("Mor", 0xBF5AF2),
			("Gri", 0x8E8E93),
		];
		Self {
			defs: Defaults
				.iter()
				.enumerate()
				.map(|(I, (N, C))| TagDef { id: I as u32 + 1, name: N.to_string(), color: *C })
				.collect(),
			items: BTreeMap::new(),
			next_id: Defaults.len() as u32 + 1,
			unreadable: false,
		}

	}
}

fn key(P: &Path) -> String {
	crate::navtree::norm(P)
}

impl TagStore {
	pub fn def(&self, Id: u32) -> Option<&TagDef> {
		self.defs.iter().find(|D| D.id == Id)
	}

	pub fn add(&mut self, Name: &str, Color: u32) -> u32 {

		let Id = self.next_id.max(self.defs.iter().map(|D| D.id + 1).max().unwrap_or(1));
		self.next_id = Id + 1;
		self.defs.push(TagDef { id: Id, name: Name.trim().to_string(), color: Color });
		Id

	}

	pub fn rename(&mut self, Id: u32, Name: &str) {
		if let Some(D) = self.defs.iter_mut().find(|D| D.id == Id) {
			D.name = Name.trim().to_string();
		}
	}

	pub fn recolor(&mut self, Id: u32, Color: u32) {
		if let Some(D) = self.defs.iter_mut().find(|D| D.id == Id) {
			D.color = Color;
		}
	}

	pub fn remove(&mut self, Id: u32) {

		self.defs.retain(|D| D.id != Id);
		for V in self.items.values_mut() {
			V.tags.retain(|T| *T != Id);
		}
		self.items.retain(|_, V| !V.tags.is_empty());

	}

	pub fn tags_of(&self, P: &Path) -> &[u32] {
		self.items.get(&key(P)).map(|V| V.tags.as_slice()).unwrap_or(&[])
	}

	pub fn has(&self, P: &Path, Id: u32) -> bool {
		self.tags_of(P).contains(&Id)
	}

	pub fn any_tagged(&self, Paths: &[PathBuf]) -> bool {
		!self.items.is_empty() && Paths.iter().any(|P| !self.tags_of(P).is_empty())
	}

	pub fn clear(&mut self, Paths: &[PathBuf]) {
		for P in Paths {
			self.items.remove(&key(P));
		}
	}

	pub fn first_color(&self, P: &Path) -> Option<u32> {

		if self.items.is_empty() {
			return None;
		}
		self.tags_of(P).iter().find_map(|Id| self.def(*Id)).map(|D| D.color)

	}

	pub fn toggle(&mut self, Paths: &[PathBuf], Id: u32) {

		let All = !Paths.is_empty() && Paths.iter().all(|P| self.has(P, Id));
		for P in Paths {
			let K = key(P);
			let V = self.items.entry(K.clone()).or_insert_with(|| Tagged { path: P.clone(), tags: Vec::new() });
			if All {
				V.tags.retain(|T| *T != Id);
			} else if !V.tags.contains(&Id) {
				V.tags.push(Id);
			}
			if V.tags.is_empty() {
				self.items.remove(&K);
			}
		}

	}

	pub fn tagged_in(&self, Dir: &Path) -> impl Iterator<Item = &Tagged> + '_ {

		let mut Prefix = key(Dir);
		if !Prefix.ends_with('\\') {
			Prefix.push('\\');
		}
		let N = Prefix.len();
		self.items.range(Prefix.clone()..).take_while(move |(K, _)| K.starts_with(&Prefix)).filter(move |(K, _)| !K[N..].contains('\\')).map(|(_, V)| V)

	}

	pub fn all_paths(&self) -> Vec<PathBuf> {
		self.items.values().map(|V| V.path.clone()).collect()
	}

	pub fn paths_with(&self, Id: u32) -> Vec<PathBuf> {
		self.items.values().filter(|V| V.tags.contains(&Id)).map(|V| V.path.clone()).collect()
	}

	pub fn holds(&self, P: &Path) -> bool {

		let K = key(P);
		let mut Under = K.clone();
		if !Under.ends_with('\\') {
			Under.push('\\');
		}
		self.items.contains_key(&K) || self.items.range(Under.clone()..).next().is_some_and(|(key, _)| key.starts_with(&Under))

	}

	pub fn forget(&mut self, Paths: &[PathBuf]) {
		for P in Paths {
			let K = key(P);
			let mut Under = K.clone();
			if !Under.ends_with('\\') {
				Under.push('\\');
			}
			self.items.remove(&K);
			let Inside: Vec<String> = self.items.range(Under.clone()..).take_while(|(key, _)| key.starts_with(&Under)).map(|(key, _)| key.clone()).collect();
			for key in Inside {
				self.items.remove(&key);
			}
		}
	}

	fn rekey(&mut self) {

		let Old = std::mem::take(&mut self.items);
		for V in Old.into_values() {
			let E = self.items.entry(key(&V.path)).or_insert_with(|| Tagged { path: V.path.clone(), tags: Vec::new() });
			for T in V.tags {
				if !E.tags.contains(&T) {
					E.tags.push(T);
				}
			}
		}

	}

	pub fn under(&self, Roots: &[PathBuf]) -> Vec<PathBuf> {

		let Roots: Vec<String> = Roots.iter().map(|R| key(R)).collect();
		self.items.iter().filter(|(K, _)| Roots.iter().any(|R| is_at_or_under(K, R))).map(|(_, V)| V.path.clone()).collect()

	}

	pub fn moved(&mut self, From: &Path, To: &Path) {

		let FromKey = key(From);
		let Depth = FromKey.split('\\').filter(|C| !C.is_empty()).count();
		let Keys: Vec<String> = self.items.keys().filter(|K| is_at_or_under(K, &FromKey)).cloned().collect();
		for K in Keys {
			let Some(mut V) = self.items.remove(&K) else { continue };
			let Spelled = V.path.to_string_lossy();
			let Spelled = Spelled.strip_prefix(r"\\?\").filter(|R| !R.starts_with("UNC\\")).unwrap_or(&Spelled).to_string();
			let Inside: Vec<&str> = Spelled.split(['\\', '/']).filter(|C| !C.is_empty()).skip(Depth).collect();
			V.path = if Inside.is_empty() {
				To.to_path_buf()
			} else {
				PathBuf::from(format!("{}\\{}", To.to_string_lossy().trim_end_matches(['\\', '/']), Inside.join("\\")))
			};
			let E = self.items.entry(key(&V.path)).or_insert_with(|| Tagged { path: V.path.clone(), tags: Vec::new() });
			E.path = V.path;
			for T in V.tags {
				if !E.tags.contains(&T) {
					E.tags.push(T);
				}
			}
		}

	}

	pub fn load(path: &Path) -> Self {

		let Text = match crate::read_config(path) {
			Ok(T) => T,
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => return Self::default(),
			Err(E) if E.kind() == std::io::ErrorKind::InvalidData => {
				crate::backup_corrupt(path);
				return Self::default();
			}
			Err(E) => {
				log::warn!("tags load {}: {E}", path.display());
				return Self {
					unreadable: true,
					..Self::default()
				};
			}
		};
		match serde_json::from_str::<TagStore>(Text.trim_start_matches('\u{feff}')) {
			Ok(mut Store) => {
				Store.rekey();
				Store
			}
			Err(_) => {
				crate::backup_corrupt(path);
				Self::default()
			}
		}

	}

	pub fn save(&self, path: &Path) -> std::io::Result<()> {

		if self.unreadable {
			return Err(std::io::Error::new(
				std::io::ErrorKind::PermissionDenied,
				"tags file could not be read; refusing to overwrite",
			));
		}
		static LOCK: parking_lot::Mutex<u64> = parking_lot::Mutex::new(0);
		let mut N = LOCK.lock();
		*N += 1;
		if let Some(D) = path.parent() {
			std::fs::create_dir_all(D)?;
		}
		let Tmp = path.with_extension(format!("json.{}.{}.tmp", std::process::id(), *N));
		let Bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
		std::fs::write(&Tmp, Bytes)?;
		std::fs::rename(Tmp, path)

	}
}

fn is_at_or_under(K: &str, Root: &str) -> bool {
	K == Root || K.strip_prefix(Root).is_some_and(|Rest| Root.ends_with('\\') || Rest.starts_with('\\'))
}

pub fn moved_to(Tagged: &[PathBuf], Pairs: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {

	if Tagged.is_empty() {
		return Vec::new();
	}
	let Keyed: Vec<(String, &PathBuf, &PathBuf)> = Pairs.iter().map(|(Src, Dst)| (key(Src), Src, Dst)).collect();
	let Depth = |P: &Path| P.components().count();
	let mut Out = Vec::new();
	for Item in Tagged {
		let K = key(Item);
		let mut Above: Option<(&PathBuf, &PathBuf)> = None;
		let mut Inside: Option<(&PathBuf, &PathBuf)> = None;
		let mut Exact: Option<&PathBuf> = None;
		for (Sk, Src, Dst) in Keyed.iter().map(|(Sk, Src, Dst)| (Sk, *Src, *Dst)) {
			if *Sk == K {
				Exact = Some(Dst);
				break;
			}
			if is_at_or_under(&K, Sk) {
				if Above.is_none_or(|(S, _)| Depth(Src) > Depth(S)) {
					Above = Some((Src, Dst));
				}
			} else if Inside.is_none() && is_at_or_under(Sk, &K) {
				Inside = Some((Src, Dst));
			}
		}
		let To = if let Some(Dst) = Exact {
			Some(Dst.clone())
		} else if let Some((Src, Dst)) = Above {
			Some(Item.components().skip(Depth(Src)).fold(Dst.clone(), |P, C| P.join(C)))
		} else if let Some((Src, Dst)) = Inside {
			let Down = Depth(Src).saturating_sub(Depth(Item));
			Dst.ancestors().nth(Down).filter(|P| Depth(P) > 1).map(Path::to_path_buf)
		} else {
			None
		};
		if let Some(To) = To
			&& key(&To) != K
		{
			Out.push((Item.clone(), To));
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn tags_follow_a_move_in_each_shape_the_engine_reports_it() {

		let P = |S: &str| PathBuf::from(S);
		let mut T = TagStore::default();
		T.toggle(&[P(r"C:\A\one.txt"), P(r"C:\A\Folder"), P(r"C:\A\Folder\sub\deep.txt"), P(r"C:\A\Split"), P(r"C:\AB\other.txt")], 5);
		let Tagged = T.under(&[P(r"c:\a\ONE.txt"), P(r"C:\A\Folder"), P(r"C:\A\Split")]);
		assert_eq!(Tagged.len(), 4);
		let Pairs = [
			(P(r"C:\A\one.txt"), P(r"D:\Dest\one (2).txt")),
			(P(r"C:\A\Folder"), P(r"D:\Dest\Folder")),
			(P(r"C:\A\Split\x\y.bin"), P(r"D:\Dest\Split\x\y.bin")),
		];
		let mut Went = moved_to(&Tagged, &Pairs);
		Went.sort();
		assert_eq!(
			Went,
			vec![
				(P(r"C:\A\Folder"), P(r"D:\Dest\Folder")),
				(P(r"C:\A\Folder\sub\deep.txt"), P(r"D:\Dest\Folder\sub\deep.txt")),
				(P(r"C:\A\Split"), P(r"D:\Dest\Split")),
				(P(r"C:\A\one.txt"), P(r"D:\Dest\one (2).txt")),
			]
		);
		for (From, To) in &Went {
			T.moved(From, To);
		}
		let mut Now: Vec<String> = T.paths_with(5).iter().map(|P| P.to_string_lossy().into_owned()).collect();
		Now.sort();
		assert_eq!(Now, [r"C:\AB\other.txt", r"D:\Dest\Folder", r"D:\Dest\Folder\sub\deep.txt", r"D:\Dest\Split", r"D:\Dest\one (2).txt"]);
		assert!(moved_to(&[], &Pairs).is_empty());
		assert!(moved_to(&[P(r"C:\Elsewhere\z.txt")], &Pairs).is_empty());

	}

	#[test]
	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_deleted_folder_forgets_its_own_tag_and_those_under_it_only() {

		let mut T = TagStore::default();
		let Paths = [r"C:\A", r"C:\A\b.txt", r"C:\A\sub\c.txt", r"C:\AB\d.txt", r"C:\X\e.txt"].map(PathBuf::from);
		T.toggle(&Paths, 5);
		assert!(T.holds(Path::new(r"c:\a\SUB")) && T.holds(Path::new(r"C:\X")) && !T.holds(Path::new(r"C:\Y")) && !T.holds(Path::new(r"C:\A\sub\c")));
		T.forget(&[PathBuf::from(r"c:\a\")]);
		let mut Left: Vec<String> = T.paths_with(5).iter().map(|P| P.to_string_lossy().into_owned()).collect();
		Left.sort();
		assert_eq!(Left, [r"C:\AB\d.txt", r"C:\X\e.txt"]);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn the_tagged_items_of_one_folder() {

		let mut S = TagStore::default();
		let P = |X: &str| PathBuf::from(X);
		S.toggle(&[P(r"C:\Work\a.txt"), P(r"C:\Work\Sub\deep.txt"), P(r"C:\Workshop\b.txt"), P(r"C:\work\Z.txt"), P(r"D:\Work\a.txt")], 1);
		S.toggle(&[P(r"C:\Work\a.txt")], 3);
		let Names = |Dir: &str| -> Vec<String> { S.tagged_in(Path::new(Dir)).map(|T| T.path.file_name().unwrap().to_string_lossy().into_owned()).collect() };
		assert_eq!(Names(r"C:\Work"), ["a.txt", "Z.txt"], "its own items, not a subfolder's and not a folder's whose name only begins the same");
		assert_eq!(Names(r"c:\WORK\"), ["a.txt", "Z.txt"], "any letter case, a trailing separator");
		assert_eq!(S.tagged_in(Path::new(r"C:\Work")).next().unwrap().tags, [1, 3]);
		assert_eq!(Names(r"C:\Work\Sub"), ["deep.txt"]);
		assert!(Names(r"C:\Nothing").is_empty() && Names(r"E:\").is_empty());

	}

	#[test]
	fn renaming_a_folder_keeps_the_tags_of_what_is_inside_it() {

		let P = |X: &str| PathBuf::from(X);
		let mut S = TagStore::default();
		S.toggle(&[P(r"C:\Work"), P(r"C:\Work\a.txt"), P(r"C:\Work\Sub\deep.txt"), P(r"\\?\C:\Work\long.txt"), P(r"C:\Workshop\b.txt")], 5);
		S.moved(Path::new(r"c:\work"), Path::new(r"C:\Jobs"));
		let mut Now: Vec<String> = S.paths_with(5).iter().map(|P| P.to_string_lossy().into_owned()).collect();
		Now.sort();
		assert_eq!(Now, [r"C:\Jobs", r"C:\Jobs\Sub\deep.txt", r"C:\Jobs\a.txt", r"C:\Jobs\long.txt", r"C:\Workshop\b.txt"]);
		assert!(S.has(Path::new(r"C:\Jobs\a.txt"), 5) && !S.has(Path::new(r"C:\Work\a.txt"), 5));

	}

	#[test]
	fn toggle_and_query() {

		let mut S = TagStore::default();
		let A = PathBuf::from(r"C:\A.txt");
		let b = PathBuf::from(r"C:\b.txt");
		S.toggle(&[A.clone()], 1);
		assert!(S.has(Path::new(r"c:\a.TXT"), 1));
		S.toggle(&[A.clone(), b.clone()], 1);
		assert!(S.has(&b, 1));
		S.toggle(&[A.clone(), b.clone()], 1);
		assert!(!S.has(&A, 1) && !S.has(&b, 1));
		assert!(S.items.is_empty());
		S.toggle(&[A.clone()], 2);
		S.moved(&A, Path::new(r"C:\x.txt"));
		assert_eq!(S.paths_with(2), vec![PathBuf::from(r"C:\x.txt")]);
		let Json = serde_json::to_string(&S).unwrap();
		let Back: TagStore = serde_json::from_str(&Json).unwrap();
		assert_eq!(Back.defs.len(), 7);

	}

	#[test]
	fn folder_first_color_and_trailing_slash() {

		let mut S = TagStore::default();
		let Folder = PathBuf::from(r"C:\Work\Sub");
		assert_eq!(S.first_color(&Folder), None);

		S.toggle(&[Folder.clone()], 3);
		assert_eq!(S.first_color(&Folder), Some(0xFFD60A));
		assert_eq!(S.first_color(Path::new(r"c:\work\sub\")), Some(0xFFD60A));

		S.toggle(&[Folder.clone()], 5);
		assert_eq!(S.first_color(&Folder), Some(0xFFD60A));

		S.toggle(&[Folder.clone()], 3);
		assert_eq!(S.first_color(&Folder), Some(0x0A84FF));

	}

	#[test]
	fn one_file_under_two_spellings_is_one_item_that_a_delete_forgets() {

		let P = |X: &str| PathBuf::from(X);
		let mut S = TagStore::default();
		S.toggle(&[P(r"C:\A\b.txt")], 1);
		S.toggle(&[P("C:/A/b.txt")], 2);
		assert_eq!(S.items.len(), 1, "one file, one item");
		assert_eq!(S.tags_of(Path::new(r"c:\a\B.TXT")).to_vec(), [1, 2]);

		S.toggle(&[P(r"\\?\C:\A\b.txt")], 3);
		assert_eq!(S.items.len(), 1, "a long path names the same file");

		S.forget(&[P("c:/A")]);
		assert!(S.items.is_empty(), "the delete leaves nothing of it");
		assert!(S.paths_with(1).is_empty() && S.paths_with(2).is_empty() && S.paths_with(3).is_empty());

		let mut S = TagStore::default();
		S.toggle(&[P("C:")], 4);
		S.forget(&[P(r"C:\")]);
		assert!(S.items.is_empty());

	}

	#[test]
	fn a_store_written_under_another_spelling_is_read_under_todays_key() {

		let Dir = std::env::temp_dir().join(format!("fw-tags-2187-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("tags.json");
		std::fs::write(
			&File,
			r#"{"defs":[],"items":{"c:/a/b.txt":{"path":"C:/A/b.txt","tags":[1]},"c:\\a\\b.txt":{"path":"C:\\A\\b.txt","tags":[2]},"c:\\a\\":{"path":"C:\\A\\","tags":[3]}},"next_id":4}"#,
		)
		.unwrap();
		let mut S = TagStore::load(&File);
		assert_eq!(S.items.len(), 2, "the file once, the folder once");
		assert_eq!(S.tags_of(Path::new(r"C:\A\b.txt")).to_vec(), [1, 2]);
		assert_eq!(S.tags_of(Path::new(r"C:\A")).to_vec(), [3]);
		S.forget(&[PathBuf::from(r"C:\A")]);
		assert!(S.items.is_empty(), "a delete takes away what it found");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	#[cfg(windows)]
	fn an_unreadable_store_is_not_overwritten_on_save() {

		use std::os::windows::fs::OpenOptionsExt;

		let Dir = std::env::temp_dir().join(format!("fw-tags-locked-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("tags.json");

		let mut Original = TagStore::default();
		let CustomId = Original.add("Client", 0x123456);
		Original.toggle(&[PathBuf::from(r"C:\Work\keep.txt")], CustomId);
		Original.save(&File).unwrap();

		let Lock = std::fs::OpenOptions::new()
			.read(true)
			.write(true)
			.share_mode(0)
			.open(&File)
			.unwrap();
		let mut Loaded = TagStore::load(&File);
		drop(Lock);

		assert!(Loaded.items.is_empty());
		Loaded.toggle(&[PathBuf::from(r"C:\Work\new.txt")], 1);
		let Failure = Loaded.save(&File).unwrap_err();
		assert_eq!(Failure.kind(), std::io::ErrorKind::PermissionDenied);

		let Recovered = TagStore::load(&File);
		assert!(
			Recovered
				.defs
				.iter()
				.any(|d| d.id == CustomId && d.name == "Client")
		);
		assert!(Recovered.has(Path::new(r"C:\Work\keep.txt"), CustomId));
		assert!(!Recovered.has(Path::new(r"C:\Work\new.txt"), 1));
		Recovered.save(&File).unwrap();

		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn clear_removes_every_tag_from_selected_paths_only() {

		let P = |X: &str| PathBuf::from(X);
		let mut S = TagStore::default();
		let A = P(r"C:\Work\a.txt");
		let b = P(r"C:\Work\b.txt");
		let Folder = P(r"C:\Work\Folder");
		let Inside = P(r"C:\Work\Folder\child.txt");
		let Other = P(r"C:\Work\keep.txt");

		assert!(!S.any_tagged(&[]));
		assert!(!S.any_tagged(&[A.clone(), b.clone()]));

		S.toggle(&[A.clone()], 1);
		S.toggle(&[A.clone()], 2);
		S.toggle(&[Folder.clone()], 3);
		S.toggle(&[Inside.clone()], 4);
		S.toggle(&[Other.clone()], 5);

		assert!(S.any_tagged(&[b.clone(), P(r"c:\work\A.TXT")]));
		assert!(!S.any_tagged(&[b.clone()]));

		S.clear(&[P(r"c:\work\A.TXT"), b.clone(), Folder.clone()]);
		assert!(!S.any_tagged(&[A.clone(), b.clone(), Folder.clone()]));
		assert!(S.tags_of(&A).is_empty());
		assert!(S.tags_of(&Folder).is_empty());
		assert_eq!(S.tags_of(&Inside), &[4]);
		assert_eq!(S.tags_of(&Other), &[5]);

	}
}
