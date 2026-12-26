use std::path::PathBuf;

pub const ARG: &str = "--desktop-preview";
pub const ENV_DIR: &str = "FOLDWICK_DESKTOP_DIR";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreviewArgs {
	pub folder: Option<PathBuf>,
	pub writable: bool,
	pub monitor: Option<usize>,
	pub ignored: Vec<String>,
}

impl PreviewArgs {
	pub fn scratch(&self) -> bool {
		self.folder.is_some()
	}
	pub fn read_only(&self) -> bool {
		!self.scratch() && !self.writable
	}
}

pub fn parse(Args: &[String], EnvDir: Option<&str>) -> PreviewArgs {

	let mut Out = PreviewArgs::default();
	let mut It = Args.iter().peekable();
	while let Some(A) = It.next() {
		let Low = A.to_ascii_lowercase();
		if Low == ARG {
			continue;
		}
		if let Some(V) = Low.strip_prefix("--folder=").map(|_| A["--folder=".len()..].to_string()) {
			Out.folder = Some(clean(&V)).filter(|P| !P.as_os_str().is_empty());
		} else if Low == "--folder" {
			match It.next_if(|N| !N.starts_with("--")) {
				Some(V) => Out.folder = Some(clean(V)).filter(|P| !P.as_os_str().is_empty()),
				None => Out.ignored.push(A.clone()),
			}
		} else if Low == "--writable" {
			Out.writable = true;
		} else if let Some(V) = Low.strip_prefix("--monitor=").map(|_| A["--monitor=".len()..].to_string()) {
			Out.monitor = V.trim().parse().ok().filter(|N| *N >= 1);
		} else if Low == "--monitor" {
			Out.monitor = It.next_if(|N| !N.starts_with("--")).and_then(|V| V.trim().parse().ok()).filter(|N| *N >= 1);
		} else {
			Out.ignored.push(A.clone());
		}
	}
	if Out.folder.is_none() {
		Out.folder = EnvDir.map(clean).filter(|P| !P.as_os_str().is_empty());
	}
	Out

}

fn clean(S: &str) -> PathBuf {
	PathBuf::from(S.trim().trim_matches('"'))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn p(Args: &[&str], Env: Option<&str>) -> PreviewArgs {
		parse(&Args.iter().map(|S| S.to_string()).collect::<Vec<_>>(), Env)
	}

	#[test]
	fn by_default_it_is_the_real_desktop_and_read_only() {

		let A = p(&["--desktop-preview"], None);
		assert_eq!(A, PreviewArgs::default());
		assert!(!A.scratch() && A.read_only());

	}

	#[test]
	fn writable_opens_the_real_desktop_for_changes() {

		let A = p(&["--desktop-preview", "--writable"], None);
		assert!(!A.scratch() && !A.read_only());
		let A = p(&["--desktop-preview", "--WRITABLE"], None);
		assert!(A.writable);

	}

	#[test]
	fn a_folder_makes_it_a_scratch_desktop_that_is_writable() {
		for Args in [
			vec!["--desktop-preview", "--folder", r"C:\Temp\fake desktop"],
			vec!["--desktop-preview", r"--folder=C:\Temp\fake desktop"],
			vec!["--desktop-preview", "--folder", r#""C:\Temp\fake desktop""#],
		] {
			let A = p(&Args, None);
			assert_eq!(A.folder, Some(PathBuf::from(r"C:\Temp\fake desktop")), "{Args:?}");
			assert!(A.scratch() && !A.read_only());
		}
	}

	#[test]
	fn the_environment_variable_does_the_same_and_the_argument_wins() {

		let A = p(&["--desktop-preview"], Some(r"C:\Temp\env desktop"));
		assert_eq!(A.folder, Some(PathBuf::from(r"C:\Temp\env desktop")));
		assert!(!A.read_only());
		let A = p(&["--desktop-preview", "--folder", r"C:\arg"], Some(r"C:\env"));
		assert_eq!(A.folder, Some(PathBuf::from(r"C:\arg")));
		assert_eq!(p(&["--desktop-preview"], Some("  ")).folder, None);
		assert!(p(&["--desktop-preview"], Some("")).read_only());

	}

	#[test]
	fn a_missing_value_is_ignored_not_swallowing_the_next_option() {

		let A = p(&["--desktop-preview", "--folder", "--writable"], None);
		assert_eq!(A.folder, None);
		assert!(A.writable, "--writable was not taken as the folder");
		assert_eq!(A.ignored, ["--folder"]);

	}

	#[test]
	fn monitors_count_from_one() {

		assert_eq!(p(&["--desktop-preview", "--monitor", "2"], None).monitor, Some(2));
		assert_eq!(p(&["--desktop-preview", "--monitor=3"], None).monitor, Some(3));
		assert_eq!(p(&["--desktop-preview", "--monitor", "0"], None).monitor, None);
		assert_eq!(p(&["--desktop-preview", "--monitor", "x"], None).monitor, None);

	}

	#[test]
	fn unknown_words_are_kept_for_the_log() {

		let A = p(&["--desktop-preview", "--frobnicate", "x"], None);
		assert_eq!(A.ignored, ["--frobnicate", "x"]);

	}
}
