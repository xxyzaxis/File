use std::path::{Path, PathBuf};

pub fn is_network_root(Loc: &fw_core::Location) -> bool {
	matches!(Loc, fw_core::Location::Shell { parsing, .. } if parsing.trim_end_matches('\\').eq_ignore_ascii_case(fw_win::shellfolder::NETWORK))
}

pub fn ftp_address(Target: &Path) -> Option<PathBuf> {

	let S = Target.to_string_lossy().replace('\\', "/");
	let (Scheme, Rest) = S.split_once(':')?;
	let Scheme = Scheme.to_ascii_lowercase();
	if !matches!(Scheme.as_str(), "ftp" | "ftps" | "sftp") {
		return None;
	}
	let Rest = Rest.trim_start_matches('/');
	(!Rest.is_empty()).then(|| PathBuf::from(format!("{Scheme}://{Rest}")))

}

pub fn ftp_connections(Shortcuts: &[(String, PathBuf)], Pins: &[PathBuf]) -> Vec<(String, PathBuf)> {

	let mut Out: Vec<(String, PathBuf)> = Vec::new();
	let mut Add = |Name: String, Url: PathBuf| {
		if !Out.iter().any(|(_, U)| U.to_string_lossy().eq_ignore_ascii_case(&Url.to_string_lossy())) {
			Out.push((Name, Url));
		}
	};
	for (Name, Target) in Shortcuts {
		if let Some(Url) = ftp_address(Target) {
			Add(Name.clone(), Url);
		}
	}
	for Pin in Pins {
		if let Some(Url) = ftp_address(Pin) {
			let Shown = fw_core::history::redact_credentials(&Url.to_string_lossy());
			Add(Shown, Url);
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_ftp_location_is_told_from_a_folder() {

		assert_eq!(ftp_address(Path::new("ftp://host/pub")), Some(PathBuf::from("ftp://host/pub")));
		assert_eq!(ftp_address(Path::new(r"ftp:\\host\pub")), Some(PathBuf::from("ftp://host/pub")));
		assert_eq!(ftp_address(Path::new("FTPS://host")), Some(PathBuf::from("ftps://host")));
		assert_eq!(ftp_address(Path::new("sftp://u@host:22/home")), Some(PathBuf::from("sftp://u@host:22/home")));
		assert_eq!(ftp_address(Path::new(r"\\server\share")), None);
		assert_eq!(ftp_address(Path::new(r"C:\ftp")), None);
		assert_eq!(ftp_address(Path::new("https://host/x")), None);
		assert_eq!(ftp_address(Path::new("ftp://")), None);

	}

	#[test]
	fn connections_are_listed_once_and_without_a_password() {

		let Shortcuts = vec![
			("Site".to_string(), PathBuf::from("ftp://a.example/pub")),
			("Share".to_string(), PathBuf::from(r"\\nas\share")),
		];
		let Pins = vec![PathBuf::from("ftp://a.example/PUB"), PathBuf::from("ftp://me:secret@b.example/x"), PathBuf::from(r"C:\Users")];
		let Got = ftp_connections(&Shortcuts, &Pins);
		assert_eq!(Got.len(), 2, "{Got:?}");
		assert_eq!(Got[0].0, "Site");
		assert_eq!(Got[1].0, "ftp://me@b.example/x");
		assert_eq!(Got[1].1, PathBuf::from("ftp://me:secret@b.example/x"), "the address keeps what opens it");
		assert!(ftp_connections(&[], &[]).is_empty());

	}

	#[test]
	fn the_network_folder_is_told_by_its_parsing_name() {

		let Net = |P: &str| fw_core::Location::Shell { parsing: P.into(), name: String::new() };
		assert!(is_network_root(&Net(fw_win::shellfolder::NETWORK)));
		assert!(is_network_root(&Net("::{f02c1a0d-be21-4350-88b0-7367fc96ef3c}")));
		assert!(!is_network_root(&Net("::{ED7BA470-8E54-465E-825C-99712043E01C}")));

	}
}
