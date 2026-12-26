use std::path::{Path, PathBuf};

fn split(Input: &str) -> Option<(PathBuf, String)> {

	let Cut = Input.rfind(['\\', '/'])?;
	let (Dir, Rest) = Input.split_at(Cut + 1);
	Some((PathBuf::from(Dir), Rest.to_string()))

}

pub fn complete_dirs(Input: &str, Limit: usize, IncludeHidden: bool) -> Vec<PathBuf> {

	let Input = Input.trim().trim_matches('"');
	let Owned;
	let Input = if Input.len() == 2 && Input.ends_with(':') {
		Owned = format!("{Input}\\");
		Owned.as_str()
	} else {
		Input
	};
	let Some((Dir, Prefix)) = split(Input) else { return Vec::new() };
	if !Dir.is_absolute() && !Dir.to_string_lossy().starts_with(r"\\") {
		return Vec::new();
	}
	let Prefix = Prefix.to_lowercase();
	let mut Out = Vec::new();
	let Found = std::cell::Cell::new(0usize);
	let _ = crate::list_dir(&Dir, 256, &|| Found.get() >= Limit * 4, &mut |Batch| {
		for E in Batch {
			if !E.is_dir() {
				continue;
			}
			if !IncludeHidden && (E.is_hidden() || E.is_system()) {
				continue;
			}
			if E.name.to_lowercase().starts_with(&Prefix) {
				Out.push(Dir.join(&*E.name));
				Found.set(Found.get() + 1);
			}
		}
	});
	Out.sort_by(|A, B| {
		fw_core::sort::natural_cmp(&A.file_name().unwrap_or_default().to_string_lossy(), &B.file_name().unwrap_or_default().to_string_lossy())
	});
	Out.truncate(Limit);
	Out

}

pub fn completable(P: &str) -> bool {

	let P = P.trim();
	Path::new(P).is_absolute() || P.starts_with(r"\\") || (P.len() == 2 && P.ends_with(':'))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn splits() {

		assert_eq!(split(r"C:\Users\oz"), Some((PathBuf::from(r"C:\Users\"), "oz".into())));
		assert_eq!(split(r"C:\"), Some((PathBuf::from(r"C:\"), "".into())));
		assert_eq!(split("abc"), None);

	}

	#[test]
	fn completes_windows_dirs() {

		let R = complete_dirs(r"C:\Windows\Sys", 10, false);
		assert!(R.iter().any(|p| p.ends_with("System32")), "{R:?}");
		assert!(R.iter().all(|p| p.file_name().unwrap().to_string_lossy().to_lowercase().starts_with("sys")));
		let R = complete_dirs("C:", 50, false);
		assert!(R.iter().any(|p| p.ends_with("Windows")), "{R:?}");
		assert!(complete_dirs("relative\\x", 5, false).is_empty());

	}
}
