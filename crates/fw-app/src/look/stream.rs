use std::path::{Path, PathBuf};

const PREFIX: &str = "hdstream:\\";

pub fn path(Url: &str, Name: &str) -> PathBuf {

	let Hex: String = Url.bytes().map(|B| format!("{B:02x}")).collect();
	let Name = Name.rsplit(['\\', '/']).next().unwrap_or(Name);
	PathBuf::from(format!("{PREFIX}{Hex}\\{Name}"))

}

pub fn parse(path: &Path) -> Option<(String, String)> {

	let S = path.to_str()?.strip_prefix(PREFIX)?;
	let (Hex, Name) = S.split_once('\\')?;
	if Hex.len() % 2 != 0 {
		return None;
	}
	let Bytes: Option<Vec<u8>> = (0..Hex.len()).step_by(2).map(|I| u8::from_str_radix(Hex.get(I..I + 2)?, 16).ok()).collect();
	let Url = String::from_utf8(Bytes?).ok()?;
	Url.starts_with("http://127.0.0.1:").then(|| (Url, Name.to_string()))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_stream_travels_as_a_path_and_comes_back() {

		let Url = "http://127.0.0.1:5123/api/torrents/3/stream/0?token=abc";
		let P = path(Url, "Film (2026)/Film.mkv");
		assert_eq!(P.file_name().unwrap().to_string_lossy(), "Film.mkv");
		assert_eq!(parse(&P), Some((Url.to_string(), "Film.mkv".to_string())));
		assert_eq!(parse(Path::new(r"C:\Videos\a.mkv")), None);
		assert_eq!(parse(&path("http://example.com/a.mkv", "a.mkv")), None);

	}
}
