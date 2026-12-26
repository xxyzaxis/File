use super::model::RunOnceFlags;

pub fn parse_name(Name: &str) -> (RunOnceFlags, &str) {

	let mut Flags = RunOnceFlags::default();
	let mut Rest = Name;
	loop {
		match Rest.as_bytes().first() {
			Some(b'!') => Flags.delete_after = true,
			Some(b'*') => Flags.run_in_safe_mode = true,
			_ => break,
		}
		Rest = &Rest[1..];
	}
	(Flags, Rest)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn plain_names_have_no_flags() {

		assert_eq!(parse_name("msedge_cleanup"), (RunOnceFlags::default(), "msedge_cleanup"));
		assert_eq!(parse_name(""), (RunOnceFlags::default(), ""));

	}

	#[test]
	fn the_documented_prefixes() {

		assert_eq!(parse_name("!job"), (RunOnceFlags { delete_after: true, run_in_safe_mode: false }, "job"));
		assert_eq!(parse_name("*job"), (RunOnceFlags { delete_after: false, run_in_safe_mode: true }, "job"));
		assert_eq!(parse_name("*!job"), (RunOnceFlags { delete_after: true, run_in_safe_mode: true }, "job"));
		assert_eq!(parse_name("!*job"), (RunOnceFlags { delete_after: true, run_in_safe_mode: true }, "job"));
		assert_eq!(parse_name("!!*job").1, "job");

	}

	#[test]
	fn a_prefix_character_inside_the_name_is_part_of_the_name() {

		assert_eq!(parse_name("job!"), (RunOnceFlags::default(), "job!"));
		assert_eq!(parse_name("a*b").1, "a*b");
		assert_eq!(parse_name("!").1, "");
		assert_eq!(parse_name("*İş").1, "İş");

	}
}
