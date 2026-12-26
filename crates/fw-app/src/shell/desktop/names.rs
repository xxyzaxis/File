use fw_core::rename::{has_shortcut_ext, is_shortcut_ext, split_ext};

pub fn display_name(Name: &str, IsDir: bool, ShowExtensions: bool) -> String {

	if IsDir {
		return Name.to_string();
	}
	let (Stem, Ext) = split_ext(Name, false);
	let AlwaysHidden = is_shortcut_ext(Ext);
	if (ShowExtensions && !AlwaysHidden) || Ext.is_empty() || Stem.is_empty() { Name.to_string() } else { Stem.to_string() }

}

pub fn extension_never_shown(Name: &str) -> bool {
	has_shortcut_ext(Name)
}

pub(super) fn arrow(Name: &str, VirtualItem: bool, Directory: bool, Hidden: bool) -> bool {
	!Hidden && !VirtualItem && !Directory && extension_never_shown(Name)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn shortcut_badge_is_independent_of_target_and_name() {

		for Name in ["Editor.lnk", "Report.LNK", "Site.url"] {
			assert!(arrow(Name, false, false, false));
			assert!(!arrow(Name, false, false, true));
			assert!(extension_never_shown(Name));
		}
		assert!(!arrow("Editor.exe", false, false, false));
		assert!(!arrow("Virtual.lnk", true, false, false));
		assert!(!arrow("Folder.lnk", false, true, false));

	}

	#[test]
	fn extensions_follow_the_setting_but_shortcuts_never_show_theirs() {

		assert_eq!(display_name("report.docx", false, true), "report.docx");
		assert_eq!(display_name("report.docx", false, false), "report");
		assert_eq!(display_name("Chrome.lnk", false, true), "Chrome");
		assert_eq!(display_name("Site.URL", false, true), "Site");
		assert_eq!(display_name("Chrome.lnk", false, false), "Chrome");
		assert!(extension_never_shown("a.LNK") && !extension_never_shown("a.txt"));

	}

	#[test]
	fn folders_and_odd_names_are_left_alone() {

		assert_eq!(display_name("Photos.2024", true, false), "Photos.2024", "a folder's dot is not an extension");
		assert_eq!(display_name(".gitignore", false, false), ".gitignore", "nothing would be left of it");
		assert_eq!(display_name("README", false, false), "README");
		assert_eq!(display_name("archive.tar.gz", false, false), "archive.tar", "only the last extension goes");

	}
}
