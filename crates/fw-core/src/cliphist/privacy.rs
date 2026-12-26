pub const FORMAT_EXCLUDE: &str = "ExcludeClipboardContentFromMonitorProcessing";
pub const FORMAT_CAN_INCLUDE: &str = "CanIncludeInClipboardHistory";
pub const FORMAT_CAN_UPLOAD: &str = "CanUploadToCloudClipboard";
pub const FORMAT_VIEWER_IGNORE: &str = "Clipboard Viewer Ignore";

pub struct Present<'a> {
	pub names: &'a [&'a str],
	pub can_include_dword: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
	ExcludedByProgram,
	HistoryForbidden,
	ViewerIgnore,
	OurOwnWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
	Record,
	Skip(SkipReason),
}

fn has(P: &Present, Wanted: &str) -> bool {
	P.names.iter().any(|N| N.eq_ignore_ascii_case(Wanted))
}

pub fn decide(P: &Present, OwnWrite: bool) -> Verdict {

	if OwnWrite {
		return Verdict::Skip(SkipReason::OurOwnWrite);
	}
	if has(P, FORMAT_EXCLUDE) {
		return Verdict::Skip(SkipReason::ExcludedByProgram);
	}
	if has(P, FORMAT_CAN_INCLUDE) && P.can_include_dword.is_none_or(|V| V == 0) {
		return Verdict::Skip(SkipReason::HistoryForbidden);
	}
	if has(P, FORMAT_VIEWER_IGNORE) {
		return Verdict::Skip(SkipReason::ViewerIgnore);
	}
	Verdict::Record

}

#[cfg(test)]
mod tests {
	use super::*;

	fn p<'a>(Names: &'a [&'a str], D: Option<u32>) -> Present<'a> {
		Present { names: Names, can_include_dword: D }
	}

	#[test]
	fn exclude_format_means_skip() {

		assert_eq!(decide(&p(&["ExcludeClipboardContentFromMonitorProcessing"], None), false), Verdict::Skip(SkipReason::ExcludedByProgram));
		assert_eq!(decide(&p(&["excludeclipboardcontentfrommonitorprocessing"], None), false), Verdict::Skip(SkipReason::ExcludedByProgram));

	}

	#[test]
	fn can_include_zero_means_skip() {
		assert_eq!(decide(&p(&[FORMAT_CAN_INCLUDE], Some(0)), false), Verdict::Skip(SkipReason::HistoryForbidden));
	}

	#[test]
	fn can_include_one_records_unless_excluded() {

		assert_eq!(decide(&p(&[FORMAT_CAN_INCLUDE], Some(1)), false), Verdict::Record);
		assert_eq!(decide(&p(&[FORMAT_CAN_INCLUDE, FORMAT_EXCLUDE], Some(1)), false), Verdict::Skip(SkipReason::ExcludedByProgram));
		assert_eq!(decide(&p(&[FORMAT_CAN_INCLUDE], None), false), Verdict::Skip(SkipReason::HistoryForbidden));

	}

	#[test]
	fn viewer_ignore_means_skip() {
		assert_eq!(decide(&p(&[FORMAT_VIEWER_IGNORE], None), false), Verdict::Skip(SkipReason::ViewerIgnore));
	}

	#[test]
	fn cloud_upload_zero_alone_still_records() {
		assert_eq!(decide(&p(&[FORMAT_CAN_UPLOAD], Some(0)), false), Verdict::Record);
	}

	#[test]
	fn own_write_is_skipped() {
		assert_eq!(decide(&p(&[], None), true), Verdict::Skip(SkipReason::OurOwnWrite));
	}

	#[test]
	fn no_special_formats_records() {

		assert_eq!(decide(&p(&[], None), false), Verdict::Record);
		assert_eq!(decide(&p(&["PNG", "Preferred DropEffect"], None), false), Verdict::Record);

	}

	#[test]
	fn names_compare_without_case() {

		assert_eq!(decide(&p(&["CLIPBOARD VIEWER IGNORE"], None), false), Verdict::Skip(SkipReason::ViewerIgnore));
		assert_eq!(decide(&p(&["canincludeinclipboardhistory"], Some(0)), false), Verdict::Skip(SkipReason::HistoryForbidden));

	}
}
