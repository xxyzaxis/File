pub fn parse_lrc(Text: &str) -> Vec<(f64, String)> {

	let mut Offset = 0.0;
	let mut Out = Vec::new();
	for Raw in Text.lines() {
		let mut Rest = Raw.trim();
		let mut Stamps = Vec::new();
		while let Some(Body) = Rest.strip_prefix('[') {
			let Some(End) = Body.find(']') else { break };
			let Tag = &Body[..End];
			Rest = &Body[End + 1..];
			if let Some(V) = Tag.strip_prefix("offset:") {
				Offset = V.trim().parse::<f64>().unwrap_or(0.0) / 1000.0;
				continue;
			}
			if let Some(T) = stamp(Tag) {
				Stamps.push(T);
			}
		}
		let Line = Rest.trim();
		for T in Stamps {
			Out.push((T, Line.to_string()));
		}
	}
	for L in &mut Out {
		L.0 = (L.0 - Offset).max(0.0);
	}
	Out.sort_by(|A, B| A.0.total_cmp(&B.0));
	Out

}

fn stamp(Tag: &str) -> Option<f64> {

	let (M, S) = Tag.split_once(':')?;
	let M: f64 = M.trim().parse().ok()?;
	let S: f64 = S.trim().parse().ok()?;
	(M >= 0.0 && S >= 0.0).then_some(M * 60.0 + S)

}

pub fn line_at(Lines: &[(f64, String)], T: f64) -> Option<&str> {

	let I = Lines.partition_point(|(S, _)| *S <= T);
	(I > 0).then(|| Lines[I - 1].1.as_str())

}

pub fn sidecar(Audio: &std::path::Path) -> Option<Vec<(f64, String)>> {

	let Bytes = std::fs::read(Audio.with_extension("lrc")).ok()?;
	let (Text, _) = fw_core::textload::detect_and_decode(&Bytes);
	let L = parse_lrc(&Text);
	(!L.is_empty()).then_some(L)

}

#[cfg(test)]
mod tests {
	use super::{line_at, parse_lrc};

	#[test]
	fn parses_lrc() {

		let L = parse_lrc("[00:01.50]bir\n[00:03.00]iki\n[ar:x]");
		assert_eq!(L, vec![(1.5, "bir".into()), (3.0, "iki".into())]);
		assert_eq!(line_at(&L, 2.0), Some("bir"));
		assert_eq!(line_at(&L, 0.5), None);

	}

	#[test]
	fn multiple_stamps_and_offset() {

		let L = parse_lrc("[offset:+500]\n[00:02.00][00:10.00]nakarat\n[00:05]ara");
		assert_eq!(L, vec![(1.5, "nakarat".into()), (4.5, "ara".into()), (9.5, "nakarat".into())]);

	}
}
