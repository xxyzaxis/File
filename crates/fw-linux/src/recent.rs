use std::path::{Path, PathBuf};

pub fn dir() -> Option<PathBuf> {
	std::env::var_os("XDG_DATA_HOME")
		.filter(|V| !V.is_empty())
		.map(PathBuf::from)
		.filter(|P| P.is_absolute())
		.or_else(|| std::env::var_os("HOME").map(|H| PathBuf::from(H).join(".local/share")))
}

pub fn items(Limit: usize) -> Vec<(PathBuf, i64)> {

	let Some(File) = dir().map(|D| D.join("recently-used.xbel")) else { return Vec::new() };
	let Ok(Text) = std::fs::read_to_string(File) else { return Vec::new() };
	let mut Out = parse(&Text);
	Out.sort_by(|A, B| B.1.cmp(&A.1));
	let mut Seen: Vec<PathBuf> = Vec::new();
	Out.retain(|(P, _)| {
		let New = !Seen.contains(P);
		if New {
			Seen.push(P.clone());
		}
		New
	});
	Out.truncate(Limit);
	Out

}

pub(crate) fn parse(Text: &str) -> Vec<(PathBuf, i64)> {

	let mut Out = Vec::new();
	let mut Rest = Text;
	while let Some(At) = Rest.find("<bookmark ") {
		Rest = &Rest[At + "<bookmark ".len()..];
		let Some(End) = Rest.find('>') else { break };
		let Tag = &Rest[..End];
		let Some(path) = attr(Tag, "href").and_then(|H| file_uri_path(&unescape(H))) else { continue };
		let Used = ["modified", "visited", "added"].iter().filter_map(|K| attr(Tag, K).and_then(parse_time)).max();
		if let Some(Ms) = Used {
			Out.push((path, Ms));
		}
	}
	Out

}

fn attr<'a>(Tag: &'a str, Name: &str) -> Option<&'a str> {

	let mut From = 0;
	while let Some(I) = Tag[From..].find(Name) {
		let Start = From + I;
		let BeforeOk = Start == 0 || Tag[..Start].ends_with(char::is_whitespace);
		let After = &Tag[Start + Name.len()..];
		if BeforeOk && let Some(V) = After.strip_prefix("=\"") {
			return V.find('"').map(|E| &V[..E]);
		}
		From = Start + Name.len();
	}
	None

}

fn unescape(S: &str) -> String {

	let mut Out = String::with_capacity(S.len());
	let mut Rest = S;
	while let Some(I) = Rest.find('&') {
		Out.push_str(&Rest[..I]);
		let Tail = &Rest[I..];
		let Some(Semi) = Tail.find(';') else {
			Out.push_str(Tail);
			return Out;
		};
		let Name = &Tail[1..Semi];
		let Ch = match Name {
			"amp" => Some('&'),
			"lt" => Some('<'),
			"gt" => Some('>'),
			"quot" => Some('"'),
			"apos" => Some('\''),
			N if N.starts_with("#x") => u32::from_str_radix(&N[2..], 16).ok().and_then(char::from_u32),
			N if N.starts_with('#') => N[1..].parse().ok().and_then(char::from_u32),
			_ => None,
		};
		match Ch {
			Some(C) => Out.push(C),
			None => Out.push_str(&Tail[..=Semi]),
		}
		Rest = &Tail[Semi + 1..];
	}
	Out.push_str(Rest);
	Out

}

pub(crate) fn file_uri_path(Uri: &str) -> Option<PathBuf> {

	let Rest = Uri.strip_prefix("file://")?;
	let Rest = Rest.strip_prefix("localhost").unwrap_or(Rest);
	if !Rest.starts_with('/') {
		return None;
	}
	let Bytes = Rest.as_bytes();
	let mut Raw = Vec::with_capacity(Bytes.len());
	let mut I = 0;
	while I < Bytes.len() {
		if Bytes[I] == b'%'
			&& I + 2 < Bytes.len()
			&& let Some(B) = std::str::from_utf8(&Bytes[I + 1..I + 3]).ok().and_then(|H| u8::from_str_radix(H, 16).ok())
		{
			Raw.push(B);
			I += 3;
			continue;
		}
		Raw.push(Bytes[I]);
		I += 1;
	}
	use std::os::unix::ffi::OsStringExt as _;
	let path = PathBuf::from(std::ffi::OsString::from_vec(Raw));
	Path::new(&path).is_absolute().then_some(path)

}

fn parse_time(S: &str) -> Option<i64> {

	let S = S.strip_suffix('Z')?;
	let (Date, Time) = S.split_once('T')?;
	let mut D = Date.splitn(3, '-').map(|P| P.parse::<i64>().ok());
	let (Y, M, Day) = (D.next()??, D.next()??, D.next()??);
	let (Hms, Frac) = Time.split_once('.').unwrap_or((Time, ""));
	let mut t = Hms.splitn(3, ':').map(|P| P.parse::<i64>().ok());
	let (Hh, Mm, Ss) = (t.next()??, t.next()??, t.next()??);
	if !(1..=12).contains(&M) || !(1..=31).contains(&Day) || Hh > 23 || Mm > 59 || Ss > 60 {
		return None;
	}
	let Ms: i64 = format!("{:0<3}", Frac.chars().take(3).collect::<String>()).parse().ok()?;
	Some(((days_from_civil(Y, M, Day) * 24 + Hh) * 60 + Mm) * 60_000 + Ss * 1000 + Ms)

}

fn days_from_civil(Y: i64, M: i64, D: i64) -> i64 {

	let Y = if M <= 2 { Y - 1 } else { Y };
	let Era = Y.div_euclid(400);
	let Yoe = Y - Era * 400;
	let Mp = (M + 9) % 12;
	let Doy = (153 * Mp + 2) / 5 + D - 1;
	let Doe = Yoe * 365 + Yoe / 4 - Yoe / 100 + Doy;
	Era * 146_097 + Doe - 719_468

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn local_bookmarks_are_read_with_their_latest_time() {

		let Text = r#"<?xml version="1.0"?>
<xbel version="1.0">
  <bookmark href="file:///home/u/Documents" added="2025-10-08T12:26:42.635183Z" modified="2025-10-08T12:38:09.638324Z" visited="2025-10-08T12:26:42.635184Z">
  </bookmark>
  <bookmark href="file:///home/u/a%20b%26c/%D1%84.txt" added="1970-01-01T00:00:01Z" modified="1970-01-01T00:00:02.5Z" visited="1970-01-01T00:00:00Z"/>
  <bookmark href="sftp://host/x.txt" added="2025-01-01T00:00:00Z" modified="2025-01-01T00:00:00Z" visited="2025-01-01T00:00:00Z"/>
  <bookmark href="file:///home/u/it&apos;s&amp;more.txt" modified="2000-02-29T23:59:59Z"/>
</xbel>"#;
		let Items = parse(Text);
		assert_eq!(Items.len(), 3, "the sftp one is not a local file");
		assert_eq!(Items[0], (PathBuf::from("/home/u/Documents"), 1_759_927_089_638));
		assert_eq!(Items[1], (PathBuf::from("/home/u/a b&c/ф.txt"), 2_500));
		assert_eq!(Items[2], (PathBuf::from("/home/u/it's&more.txt"), 951_868_799_000));

	}

	#[test]
	fn odd_uris_and_times_are_left_out() {

		assert_eq!(file_uri_path("file://localhost/tmp/x"), Some(PathBuf::from("/tmp/x")));
		assert_eq!(file_uri_path("file://otherhost/tmp/x"), None);
		assert_eq!(file_uri_path("trash:///x"), None);
		assert_eq!(file_uri_path("file:///bad%2"), Some(PathBuf::from("/bad%2")));
		assert_eq!(parse_time("2025-13-01T00:00:00Z"), None);
		assert_eq!(parse_time("2025-01-01T00:00:00+02:00"), None);
		assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
		assert!(parse(r#"<bookmark href="file:///a" />"#).is_empty(), "no time: not listed");

	}
}
