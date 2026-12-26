pub(super) fn label(Minutes: u64) -> String {

	const DAY: u64 = 24 * 60u64;
	const MONTH: u64 = 30 * DAY;
	const YEAR: u64 = 365 * DAY;
	match Minutes {
		0 => "<1 min".into(),
		M if M < 60u64 => format!("{M} min"),
		M if M < DAY => format!("{} h", M / 60u64),
		M if M < 2 * MONTH => format!("{} d", M / DAY),
		M if M < 2 * YEAR => format!("{} mo", M / MONTH),
		M => format!("{} y", M / YEAR),
	}

}

#[cfg(test)]
mod tests {
	use super::label;

	#[test]
	fn the_label_changes_unit_at_the_boundaries() {

		assert_eq!(label(0), "<1 min");
		assert_eq!(label(59), "59 min");
		assert_eq!(label(60), "1 h");
		assert_eq!(label(24 * 60), "1 d");
		assert_eq!(label(59 * 24 * 60), "59 d");
		assert_eq!(label(60 * 24 * 60), "2 mo");
		assert_eq!(label(365 * 24 * 60), "12 mo");
		assert_eq!(label(2 * 365 * 24 * 60), "2 y");

	}
}
