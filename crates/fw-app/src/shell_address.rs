use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fw_core::Location;
use fw_win::shellfolder::{self as sf, ShellChild};

const ROOTS: [&str; 3] = [sf::THIS_PC, sf::NETWORK, "::{031E4825-7B94-4DC3-B131-E946B44C8DD5}"];

pub(crate) fn address(Places: &[(String, String)]) -> Option<String> {

	let (_, Top) = Places.first()?;
	let (_, Open) = Places.last()?;
	let LeadsBack = ROOTS.iter().any(|R| R.eq_ignore_ascii_case(Top)) && Places.iter().all(|(Name, _)| !Name.trim().is_empty() && !Name.contains('\\'));
	if !LeadsBack {
		return Some(Open.clone());
	}
	Some(Places.iter().map(|(Name, _)| Name.as_str()).collect::<Vec<_>>().join("\\"))

}

pub(crate) fn may_be(Typed: &Path) -> bool {

	let Typed = Typed.to_string_lossy();
	let First = Typed.split(['\\', '/']).next().unwrap_or_default();
	cfg!(windows) && !First.is_empty() && !First.contains(':')

}

pub(crate) type Open = (String, Location);

pub(crate) fn find(Text: &str, Open: Option<&Open>, Stop: &AtomicBool) -> Option<Location> {

	let NamesOf = |Root: &str| {
		let Own = match Root {
			sf::THIS_PC => Some(crate::t!("Bu bilgisayar").to_string()),
			sf::NETWORK => Some(crate::t!("Ağ").to_string()),
			_ => None,
		};
		sf::display_name(Root).into_iter().chain(Own).collect()
	};
	find_with(Text, Open, &NamesOf, &|Parsing, Name| child_folder(Parsing, Name, Stop))

}

fn child_folder(Parsing: &str, Name: &str, Stop: &AtomicBool) -> Option<ShellChild> {

	if Stop.load(Ordering::Relaxed) {
		return None;
	}
	let Hit = RefCell::new(None);
	let _ = sf::list(Parsing, &|| Hit.borrow().is_some() || Stop.load(Ordering::Relaxed), &mut |Batch| {
		let mut Hit = Hit.borrow_mut();
		if Hit.is_none() {
			*Hit = Batch.into_iter().find(|c| c.is_folder && same(&c.name, Name));
		}
	});
	Hit.into_inner()

}

fn same(A: &str, B: &str) -> bool {
	A.trim().to_lowercase() == B.trim().to_lowercase()
}

fn find_with(Text: &str, Open: Option<&Open>, NamesOf: &dyn Fn(&str) -> Vec<String>, Child: &dyn Fn(&str, &str) -> Option<ShellChild>) -> Option<Location> {

	let Text = Text.trim().trim_matches('"').trim_end_matches('\\');
	let BelowOpen = Open.and_then(|(Shown, Here)| Some((Here.clone(), Text.strip_prefix(Shown.as_str())?.strip_prefix('\\')?)));
	let (mut At, Rest) = match BelowOpen {
		Some(Below) => Below,
		None => {
			let (First, Rest) = Text.split_once('\\').unwrap_or((Text, ""));
			let Root = ROOTS.into_iter().find(|R| !First.trim().is_empty() && NamesOf(R).iter().any(|N| same(N, First)))?;
			(Location::from_shell_name(Root).unwrap_or_else(|| Location::Shell { parsing: Root.to_string(), name: String::new() }), Rest)
		}
	};
	let mut Names = Rest.split('\\').filter(|N| !N.is_empty());
	while let Some(Name) = Names.next() {
		let Location::Shell { parsing: Parsing, .. } = &At else { return None };
		let Found = Child(Parsing, Name)?;
		let Server = Found.parsing.starts_with(r"\\").then(|| PathBuf::from(&Found.parsing));
		if let Some(Dir) = Found.fs_path.or(Server) {
			return Some(Location::Path(Names.fold(Dir, |Dir: PathBuf, Name| Dir.join(Name))));
		}
		At = Location::Shell { parsing: Found.parsing, name: Found.name };
	}
	Some(At)

}

#[cfg(test)]
mod tests {
	use super::*;

	const PHONE: &str = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8";

	fn folder(Name: &str, Parsing: &str, FsPath: Option<&str>) -> ShellChild {
		ShellChild { name: Name.into(), parsing: Parsing.into(), is_folder: true, fs_path: FsPath.map(PathBuf::from), size: None, modified_ms: None, created_ms: None }
	}

	fn fake_child(Parsing: &str, Name: &str) -> Option<ShellChild> {

		let Storage = format!(r"{PHONE}\SID-{{10001,,242114080768}}");
		let List = if Parsing.eq_ignore_ascii_case(sf::THIS_PC) {
			vec![folder("Data (D:)", r"D:\", Some(r"D:\")), folder("Galaxy S21", PHONE, None)]
		} else if Parsing == PHONE {
			vec![folder("Internal storage", &Storage, None)]
		} else if Parsing == Storage {
			vec![folder("DCIM", &format!(r"{Storage}\{{A1}}"), None)]
		} else if Parsing == r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8#2" {
			vec![folder("Internal storage", "second storage", None)]
		} else if Parsing == sf::NETWORK {
			vec![folder("NAS", r"\\NAS", None)]
		} else {
			Vec::new()
		};
		List.into_iter().find(|c| same(&c.name, Name))

	}

	fn look(Text: &str) -> Option<Location> {
		look_from(Text, None)
	}

	fn look_from(Text: &str, Open: Option<&Open>) -> Option<Location> {

		let NamesOf = |Root: &str| match Root {
			sf::THIS_PC => vec!["Dieser PC".to_string(), "This PC".to_string()],
			sf::NETWORK => vec!["Netzwerk".to_string()],
			_ => Vec::new(),
		};
		find_with(Text, Open, &NamesOf, &fake_child)

	}

	fn place(Name: &str, Parsing: &str) -> (String, String) {
		(Name.into(), Parsing.into())
	}

	#[test]
	fn a_phones_folder_has_the_address_explorer_shows_and_it_leads_back() {

		let Dcim = format!(r"{PHONE}\SID-{{10001,,242114080768}}\{{A1}}");
		let Storage = format!(r"{PHONE}\SID-{{10001,,242114080768}}");
		let Places = [place("This PC", sf::THIS_PC), place("Galaxy S21", PHONE), place("Internal storage", &Storage), place("DCIM", &Dcim)];
		let Shown = address(&Places).unwrap();
		assert_eq!(Shown, r"This PC\Galaxy S21\Internal storage\DCIM");
		assert_eq!(look(&Shown), Some(Location::Shell { parsing: Dcim, name: "DCIM".into() }));
		let Phone = Some(Location::Shell { parsing: PHONE.into(), name: "Galaxy S21".into() });
		for Text in [r"Dieser PC\Galaxy S21", r"this pc\galaxy s21\", "\"This PC\\Galaxy S21\"", r"  This PC\Galaxy S21  "] {
			assert_eq!(look(Text), Phone, "{Text}");
		}

	}

	#[test]
	fn a_folder_whose_names_would_not_lead_back_shows_its_parsing_name() {

		let Other = r"::{11111111-2222-3333-4444-555555555555}";
		assert_eq!(address(&[place("Some cloud", Other), place("Photos", &format!(r"{Other}\p1"))]).unwrap(), format!(r"{Other}\p1"));
		assert_eq!(address(&[place("This PC", sf::THIS_PC), place(r"a\b", PHONE)]).as_deref(), Some(PHONE));
		assert_eq!(address(&[place("This PC", sf::THIS_PC), place(" ", PHONE)]).as_deref(), Some(PHONE));
		assert_eq!(address(&[]), None);

	}

	#[test]
	fn an_address_that_names_nothing_is_left_to_the_rest_of_the_field() {

		for Text in ["", r"\", "cmd", r"docs\note.txt", r"This PC\No such phone", r"This PC\Galaxy S21\No such folder\DCIM", r"Netzwerk\PC2"] {
			assert_eq!(look(Text), None, "{Text}");
		}
		assert!(look("This PC").is_some_and(|l| l.is_this_pc()));
		assert_eq!(look("Netzwerk"), Some(Location::Shell { parsing: sf::NETWORK.into(), name: String::new() }));
		#[cfg(windows)]
		assert_eq!(look(r"This PC\Data (D:)\Photos\2026"), Some(Location::Path(PathBuf::from(r"D:\Photos\2026"))));
		assert_eq!(look(r"Netzwerk\NAS"), Some(Location::Path(PathBuf::from(r"\\NAS"))));
		#[cfg(windows)]
		assert_eq!(look(r"Netzwerk\nas\Photos"), Some(Location::Path(PathBuf::from(r"\\NAS\Photos"))));

	}

	#[test]
	fn names_added_to_the_open_folders_address_go_on_from_there() {

		let Open = (r"This PC\Galaxy S21".to_string(), Location::Shell { parsing: r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8#2".into(), name: "Galaxy S21".into() });
		let Second = Some(Location::Shell { parsing: "second storage".into(), name: "Internal storage".into() });
		assert_eq!(look_from(r"This PC\Galaxy S21\Internal storage", Some(&Open)), Second);
		assert_eq!(look_from("\"This PC\\Galaxy S21\\Internal storage\\\"", Some(&Open)), Second);
		assert_eq!(look_from(r"This PC\Data (D:)", Some(&Open)), Some(Location::Path(PathBuf::from(r"D:\"))));
		assert_eq!(look_from(r"This PC\Galaxy S21 Ultra\DCIM", Some(&Open)), None);

	}

	#[test]
	#[cfg(windows)]
	fn a_server_a_drive_or_a_protocol_is_no_address_by_names() {

		for Text in [r"\\nas", r"\\nas\", r"\\nas\share", "//nas", "ftp://h/x", "sftp://h/x", "https://example.com", r"C:\Users", "C:", r"\Windows", ""] {
			assert!(!may_be(Path::new(Text)), "{Text}");
		}
		for Text in ["This PC", r"This PC\Galaxy S21", r"Libraries\", "docs"] {
			assert!(may_be(Path::new(Text)), "{Text}");
		}

	}

	#[test]
	#[cfg(windows)]
	fn a_look_that_is_stopped_finds_nothing() {

		let Name = sf::display_name(sf::THIS_PC).expect("This PC has a name");
		let Drive = format!(r"{Name}\{}", first_drive_name());
		assert!(matches!(find(&Drive, None, &AtomicBool::new(false)), Some(Location::Path(_))));
		assert_eq!(find(&Drive, None, &AtomicBool::new(true)), None);

	}

	#[cfg(windows)]
	fn first_drive_name() -> String {

		let mut All = Vec::new();
		let _ = sf::list(sf::THIS_PC, &|| false, &mut |B| All.extend(B));
		All.into_iter().find(|c| c.is_folder && c.fs_path.is_some()).expect("a drive in This PC").name

	}

	#[test]
	#[cfg(windows)]
	fn a_librarys_address_leads_back_on_this_windows() {

		let mut Libraries = Vec::new();
		let _ = sf::list("::{031E4825-7B94-4DC3-B131-E946B44C8DD5}", &|| false, &mut |B| Libraries.extend(B));
		let (Some(Root), Some(Library)) = (sf::display_name("::{031E4825-7B94-4DC3-B131-E946B44C8DD5}"), Libraries.into_iter().find(|c| c.is_folder && c.fs_path.is_none())) else {
			eprintln!("no libraries on this Windows: nothing to try");
			return;
		};
		let Shown = address(&[(Root.clone(), "::{031E4825-7B94-4DC3-B131-E946B44C8DD5}".into()), (Library.name.clone(), Library.parsing.clone())]).unwrap();
		assert_eq!(Shown, format!(r"{Root}\{}", Library.name));
		assert_eq!(find(&Shown, None, &AtomicBool::new(false)), Some(Location::Shell { parsing: Library.parsing, name: Library.name }));

	}
}
