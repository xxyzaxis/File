pub fn folder_tags(Ini: &str) -> Vec<String> {

	let mut Inside = false;
	for Line in Ini.lines() {
		let Line = Line.trim();
		if Line.starts_with('[') {
			Inside = Line.eq_ignore_ascii_case("[{F29F85E0-4FF9-1068-AB91-08002B27B3D9}]");
			continue;
		}
		if !Inside {
			continue;
		}
		let Some((Key, Value)) = Line.split_once('=') else { continue };
		if !Key.trim().eq_ignore_ascii_case("Prop5") {
			continue;
		}
		let Text = Value.split_once(',').map_or(Value, |(_, T)| T);
		let mut Out: Vec<String> = Vec::new();
		for T in Text.split(';').map(str::trim).filter(|T| !T.is_empty()) {
			if !Out.iter().any(|O| O.eq_ignore_ascii_case(T)) {
				Out.push(T.to_string());
			}
		}
		return Out;
	}
	Vec::new()

}

pub fn folder_note(Ini: &str) -> Option<String> {

	let mut Inside = false;
	for Line in Ini.lines() {
		let Line = Line.trim();
		if Line.starts_with('[') {
			Inside = Line.eq_ignore_ascii_case("[.ShellClassInfo]");
			continue;
		}
		if !Inside {
			continue;
		}
		let Some((Key, Value)) = Line.split_once('=') else { continue };
		if !Key.trim().eq_ignore_ascii_case("InfoTip") {
			continue;
		}
		let Value = Value.trim();
		let Value = Value.strip_prefix('"').and_then(|V| V.strip_suffix('"')).unwrap_or(Value).trim();
		return (!Value.is_empty()).then(|| Value.to_string());
	}
	None

}

pub fn folder_rating(Ini: &str) -> Option<u32> {

	let mut Inside = false;
	for Line in Ini.lines() {
		let Line = Line.trim();
		if Line.starts_with('[') {
			Inside = Line.eq_ignore_ascii_case("[{64440492-4C8B-11D1-8B70-080036B11A03}]");
			continue;
		}
		if !Inside {
			continue;
		}
		let Some((Key, Value)) = Line.split_once('=') else { continue };
		if !Key.trim().eq_ignore_ascii_case("Prop9") {
			continue;
		}
		let Text = Value.split_once(',').map_or(Value, |(_, T)| T).trim();
		let Rating = Text.parse::<u32>().ok()?;
		return (Rating > 0).then_some(Rating.min(99));
	}
	None

}

pub fn ini_text(Bytes: &[u8]) -> String {

	if let Some(Rest) = Bytes.strip_prefix(&[0xFF, 0xFE]) {
		let Units: Vec<u16> = Rest.chunks_exact(2).map(|C| u16::from_le_bytes([C[0], C[1]])).collect();
		return String::from_utf16_lossy(&Units);
	}
	String::from_utf8_lossy(Bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(Bytes)).into_owned()

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_folders_windows_tags_are_read() {

		let Ini = "[.ShellClassInfo]\r\nIconResource=x.ico,0\r\n[{F29F85E0-4FF9-1068-AB91-08002B27B3D9}]\r\nProp5=31,Games; Work ;games\r\n";
		assert_eq!(folder_tags(Ini), ["Games", "Work"]);
		assert!(folder_tags("[.ShellClassInfo]\nProp5=31,NotHere\n").is_empty(), "only in the property set's section");
		assert!(folder_tags("").is_empty());

	}

	#[test]
	fn a_folders_note_is_read_from_the_shell_class_section() {

		let Ini = "[.ShellClassInfo]\r\nIconResource=x.ico,0\r\nInfoTip=Games = fun\r\n[Other]\r\nInfoTip=No\r\n";
		assert_eq!(folder_note(Ini).as_deref(), Some("Games = fun"));
		assert_eq!(folder_note("[.ShellClassInfo]\nInfoTip=  \n"), None);
		assert_eq!(folder_note("[Other]\nInfoTip=No\n"), None);

	}

	#[test]
	fn a_folders_rating_is_read_from_the_rating_property_set() {

		let Ini = "[.ShellClassInfo]\r\nProp9=19,99\r\n[{64440492-4C8B-11D1-8B70-080036B11A03}]\r\nProp9=19,75\r\n";
		assert_eq!(folder_rating(Ini), Some(75));
		assert_eq!(folder_rating("[{64440492-4C8B-11D1-8B70-080036B11A03}]\nProp9=19,0\n"), None);
		assert_eq!(folder_rating("[{64440492-4C8B-11D1-8B70-080036B11A03}]\nProp9=50\n"), Some(50));
		assert_eq!(folder_rating("[.ShellClassInfo]\nProp9=19,99\n"), None);

	}

	#[test]
	fn utf16_and_utf8_files_read_the_same() {

		let Text = "[{F29F85E0-4FF9-1068-AB91-08002B27B3D9}]\r\nProp5=31,Oyunlar\r\n";
		let mut Utf16 = vec![0xFF, 0xFE];
		Utf16.extend(Text.encode_utf16().flat_map(|U| U.to_le_bytes()));
		assert_eq!(folder_tags(&ini_text(&Utf16)), ["Oyunlar"]);
		assert_eq!(folder_tags(&ini_text(Text.as_bytes())), ["Oyunlar"]);

	}
}
