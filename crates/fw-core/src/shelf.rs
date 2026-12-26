use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct Shelf {
	items: Vec<PathBuf>,
}

fn key(P: &Path) -> String {
	P.to_string_lossy().to_lowercase()
}

impl Shelf {
	pub fn items(&self) -> &[PathBuf] {
		&self.items
	}
	pub fn is_empty(&self) -> bool {
		self.items.is_empty()
	}
	pub fn len(&self) -> usize {
		self.items.len()
	}
	pub fn contains(&self, P: &Path) -> bool {

		let K = key(P);
		self.items.iter().any(|I| key(I) == K)

	}
	pub fn add(&mut self, Paths: impl IntoIterator<Item = PathBuf>) -> usize {

		let Before = self.items.len();
		for P in Paths {
			if !self.contains(&P) {
				self.items.push(P);
			}
		}
		self.items.len() - Before

	}
	pub fn remove(&mut self, P: &Path) {

		let K = key(P);
		self.items.retain(|I| key(I) != K);

	}
	pub fn prune_missing(&mut self) {
		self.items.retain(|P| P.exists());
	}
	pub fn clear(&mut self) {
		self.items.clear();
	}
	pub fn relocate(&mut self, From: &Path, To: &Path) {

		let K = key(From);
		for I in &mut self.items {
			if key(I) == K {
				*I = To.to_path_buf();
			}
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn unique_ordered() {

		let mut S = Shelf::default();
		assert_eq!(S.add([PathBuf::from(r"C:\a.txt"), PathBuf::from(r"C:\B")]), 2);
		assert_eq!(S.add([PathBuf::from(r"c:\A.TXT"), PathBuf::from(r"C:\c")]), 1);
		assert_eq!(S.items(), &[PathBuf::from(r"C:\a.txt"), PathBuf::from(r"C:\B"), PathBuf::from(r"C:\c")]);
		S.remove(Path::new(r"c:\b"));
		assert_eq!(S.len(), 2);
		S.relocate(Path::new(r"C:\c"), Path::new(r"D:\c"));
		assert!(S.contains(Path::new(r"d:\C")));

	}
}
