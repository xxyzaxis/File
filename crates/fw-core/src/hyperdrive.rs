use std::path::{Path, PathBuf};

const PREFIX: &str = "rclone:";

pub fn is_cloud(path: &Path) -> bool {
	path.as_os_str().as_encoded_bytes().get(..PREFIX.len()).is_some_and(|S| S.eq_ignore_ascii_case(PREFIX.as_bytes()))
}

pub fn drive_letter(Name: &str) -> bool {
	Name.len() == 1 && Name.as_bytes()[0].is_ascii_alphabetic()
}

pub fn remote_usable(Name: &str) -> bool {
	!Name.is_empty() && !drive_letter(Name)
		&& !Name.starts_with(['-', ' ']) && !Name.ends_with(' ')
		&& Name.chars().all(|C| C.is_alphanumeric() || "_-.+@ ".contains(C))
}

pub fn valid_leaf(Name: &str) -> bool {
	!matches!(Name, "" | "." | "..") && !Name.contains(['/', '\\']) && !Name.chars().any(char::is_control)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloudPath {
	remote: String,
	path: String,
}

impl CloudPath {
	pub fn root(Name: &str) -> Option<Self> {
		remote_usable(Name).then(|| Self { remote: Name.into(), path: String::new() })
	}

	pub fn parse(Address: &Path) -> Option<Self> {

		if !is_cloud(Address) {
			return None;
		}
		let (Name, Rest) = Address.to_str()?[PREFIX.len()..].split_once(':')?;
		let mut Folder = Self::root(Name)?;
		for Part in Rest.split(['/', '\\']).filter(|S| !S.is_empty()) {
			Folder.push(Part)?;
		}
		Some(Folder)

	}

	pub fn address(&self) -> PathBuf {
		format!("{PREFIX}{}:{}", self.remote, self.path).into()
	}

	pub fn remote(&self) -> &str { &self.remote }
	pub fn path(&self) -> &str { &self.path }

	pub fn name(&self) -> &str {
		if self.path.is_empty() { &self.remote } else { self.path.rsplit('/').next().unwrap() }
	}

	pub fn parent(&self) -> Option<Self> {

		if self.path.is_empty() {
			return None;
		}
		let path = self.path.rsplit_once('/').map_or("", |(P, _)| P);
		Some(Self { remote: self.remote.clone(), path: path.into() })

	}

	fn push(&mut self, Name: &str) -> Option<()> {

		if !valid_leaf(Name) {
			return None;
		}
		if !self.path.is_empty() {
			self.path.push('/');
		}
		self.path.push_str(Name);
		Some(())

	}

	pub fn child(&self, Name: &str) -> Option<Self> {

		let mut Child = self.clone();
		Child.push(Name)?;
		Some(Child)

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn drive_letters_are_never_accounts() {

		for Name in ["a", "Z", "", "-bad", " bad", "bad ", "a,b=1", "a/b", "a:b", "a\nb"] {
			assert!(!remote_usable(Name));
			assert!(CloudPath::root(Name).is_none());
		}
		for Name in ["ab", "1", "İ", "Work @ A+1.2_3-4"] {
			assert!(remote_usable(Name));
		}

	}

	#[test]
	fn round_trip_and_up_keep_the_account() {

		let path = CloudPath::parse(Path::new(r"RCLONE:Work:\Photos//İzmir\")).unwrap();
		assert_eq!(path.address(), PathBuf::from("rclone:Work:Photos/İzmir"));
		let Photos = path.parent().unwrap();
		assert_eq!(Photos.child("İzmir"), Some(path));
		let Root = Photos.parent().unwrap();
		assert_eq!(Root.address(), PathBuf::from("rclone:Work:"));
		assert_eq!(Root.name(), "Work");
		assert_eq!(Root.child("Photos"), Some(Photos));
		assert_eq!(Root.parent(), None);
		for Bad in ["", ".", "..", "a/b", "a\\b", "\0"] {
			assert!(Root.child(Bad).is_none());
		}

	}

	#[test]
	fn malformed_addresses_are_reserved_but_never_opened() {

		for Bad in ["rclone:", "rclone:work", "rclone::local:C:/", "Rclone:C:foo", "rclone:work,foo=x:",
			"rclone:work:a/../b", "rclone:work:./x", "rclone:work:a\nb"] {
			assert!(is_cloud(Path::new(Bad)));
			assert!(CloudPath::parse(Path::new(Bad)).is_none());
		}
		assert!(!is_cloud(Path::new("C:/rclone:work:")));

	}
}
