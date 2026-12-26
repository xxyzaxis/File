#[derive(Clone, Debug, PartialEq)]
pub enum Json {
	Null,
	Bool(bool),
	Num(String),
	Str(String),
	Arr(Vec<Json>),
	Obj(Vec<(String, Json)>),
}

impl Json {
	pub fn parse(Text: &str) -> Result<Json, String> {

		let mut P = Parser { s: Text.as_bytes(), i: 0 };
		P.ws();
		let V = P.value(0)?;
		P.ws();
		if P.i != P.s.len() {
			return Err(format!("trailing characters at byte {}", P.i));
		}
		Ok(V)

	}

	pub fn num(N: u64) -> Json {
		Json::Num(N.to_string())
	}

	pub fn get(&self, Key: &str) -> Option<&Json> {
		match self {
			Json::Obj(Kv) => Kv.iter().rev().find(|(K, _)| K == Key).map(|(_, V)| V),
			_ => None,
		}
	}

	pub fn set(&mut self, Key: &str, Value: Json) {
		if let Json::Obj(Kv) = self {
			let mut Found = false;
			Kv.retain_mut(|(K, V)| {
				if K != Key {
					return true;
				}
				if Found {
					return false;
				}
				Found = true;
				*V = Value.clone();
				true
			});
			if !Found {
				Kv.push((Key.to_string(), Value));
			}
		}
	}

	pub fn remove(&mut self, Key: &str) {
		if let Json::Obj(Kv) = self {
			Kv.retain(|(K, _)| K != Key);
		}
	}

	pub fn as_str(&self) -> Option<&str> {
		match self {
			Json::Str(S) => Some(S),
			_ => None,
		}
	}

	pub fn as_bool(&self) -> Option<bool> {
		match self {
			Json::Bool(B) => Some(*B),
			_ => None,
		}
	}

	pub fn as_u64(&self) -> Option<u64> {
		match self {
			Json::Num(N) => N.parse().ok(),
			_ => None,
		}
	}

	pub fn as_i64(&self) -> Option<i64> {
		match self {
			Json::Num(N) => N.parse().ok(),
			_ => None,
		}
	}

	pub fn as_arr(&self) -> Option<&[Json]> {
		match self {
			Json::Arr(a) => Some(a),
			_ => None,
		}
	}

	pub fn is_obj(&self) -> bool {
		matches!(self, Json::Obj(_))
	}

	pub fn to_pretty(&self) -> String {

		let mut Out = String::new();
		self.write(&mut Out, 0);
		Out.push('\n');
		Out

	}

	fn write(&self, Out: &mut String, Depth: usize) {
		match self {
			Json::Null => Out.push_str("null"),
			Json::Bool(B) => Out.push_str(if *B { "true" } else { "false" }),
			Json::Num(N) => Out.push_str(N),
			Json::Str(S) => write_str(Out, S),
			Json::Arr(a) if a.is_empty() => Out.push_str("[]"),
			Json::Arr(a) => {
				if a.iter().all(|V| matches!(V, Json::Num(_) | Json::Bool(_) | Json::Null)) && a.len() <= 8 {
					Out.push('[');
					for (I, V) in a.iter().enumerate() {
						if I > 0 {
							Out.push_str(", ");
						}
						V.write(Out, Depth + 1);
					}
					Out.push(']');
					return;
				}
				Out.push_str("[\n");
				for (I, V) in a.iter().enumerate() {
					indent(Out, Depth + 1);
					V.write(Out, Depth + 1);
					if I + 1 < a.len() {
						Out.push(',');
					}
					Out.push('\n');
				}
				indent(Out, Depth);
				Out.push(']');
			}
			Json::Obj(Kv) if Kv.is_empty() => Out.push_str("{}"),
			Json::Obj(Kv) => {
				Out.push_str("{\n");
				for (I, (K, V)) in Kv.iter().enumerate() {
					indent(Out, Depth + 1);
					write_str(Out, K);
					Out.push_str(": ");
					V.write(Out, Depth + 1);
					if I + 1 < Kv.len() {
						Out.push(',');
					}
					Out.push('\n');
				}
				indent(Out, Depth);
				Out.push('}');
			}
		}
	}
}

fn indent(Out: &mut String, Depth: usize) {
	for _ in 0..Depth {
		Out.push_str("  ");
	}
}

fn write_str(Out: &mut String, S: &str) {

	Out.push('"');
	for C in S.chars() {
		match C {
			'"' => Out.push_str("\\\""),
			'\\' => Out.push_str("\\\\"),
			'\n' => Out.push_str("\\n"),
			'\r' => Out.push_str("\\r"),
			'\t' => Out.push_str("\\t"),
			C if (C as u32) < 0x20 => Out.push_str(&format!("\\u{:04x}", C as u32)),
			C => Out.push(C),
		}
	}
	Out.push('"');

}

struct Parser<'a> {
	s: &'a [u8],
	i: usize,
}

impl Parser<'_> {
	fn ws(&mut self) {
		while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
			self.i += 1;
		}
	}

	fn peek(&self) -> Option<u8> {
		self.s.get(self.i).copied()
	}

	fn value(&mut self, Depth: usize) -> Result<Json, String> {

		if Depth > 24usize {
			return Err("nested too deep".into());
		}
		match self.peek() {
			None => Err("unexpected end".into()),
			Some(b'{') => self.object(Depth),
			Some(b'[') => self.array(Depth),
			Some(b'"') => Ok(Json::Str(self.string()?)),
			Some(b't') => self.word("true", Json::Bool(true)),
			Some(b'f') => self.word("false", Json::Bool(false)),
			Some(b'n') => self.word("null", Json::Null),
			Some(C) if C == b'-' || C.is_ascii_digit() => self.number(),
			Some(C) => Err(format!("unexpected byte {C:#04x} at {}", self.i)),
		}

	}

	fn word(&mut self, W: &str, V: Json) -> Result<Json, String> {
		if self.s[self.i..].starts_with(W.as_bytes()) {
			self.i += W.len();
			Ok(V)
		} else {
			Err(format!("bad literal at {}", self.i))
		}
	}

	fn number(&mut self) -> Result<Json, String> {

		let Start = self.i;
		if self.peek() == Some(b'-') {
			self.i += 1;
		}
		let Digits = self.i;
		while self.peek().is_some_and(|C| C.is_ascii_digit()) {
			self.i += 1;
		}
		if self.i == Digits {
			return Err(format!("bad number at {Start}"));
		}
		if self.peek() == Some(b'.') {
			self.i += 1;
			while self.peek().is_some_and(|C| C.is_ascii_digit()) {
				self.i += 1;
			}
		}
		if matches!(self.peek(), Some(b'e' | b'E')) {
			self.i += 1;
			if matches!(self.peek(), Some(b'+' | b'-')) {
				self.i += 1;
			}
			while self.peek().is_some_and(|C| C.is_ascii_digit()) {
				self.i += 1;
			}
		}
		Ok(Json::Num(String::from_utf8_lossy(&self.s[Start..self.i]).into_owned()))

	}

	fn hex4(&mut self) -> Result<u32, String> {

		let mut V = 0u32;
		for _ in 0..4 {
			let C = self.peek().ok_or("short \\u escape")?;
			let D = (C as char).to_digit(16).ok_or("bad \\u escape")?;
			V = V * 16 + D;
			self.i += 1;
		}
		Ok(V)

	}

	fn string(&mut self) -> Result<String, String> {

		self.i += 1;
		let mut Out: Vec<u8> = Vec::new();
		loop {
			let C = self.peek().ok_or("unterminated string")?;
			self.i += 1;
			match C {
				b'"' => break,
				b'\\' => {
					let E = self.peek().ok_or("unterminated escape")?;
					self.i += 1;
					let Ch = match E {
						b'"' => '"',
						b'\\' => '\\',
						b'/' => '/',
						b'b' => '\u{8}',
						b'f' => '\u{c}',
						b'n' => '\n',
						b'r' => '\r',
						b't' => '\t',
						b'u' => {
							let Hi = self.hex4()?;
							if (0xD800..0xDC00).contains(&Hi) {
								if self.s[self.i..].starts_with(b"\\u") {
									self.i += 2;
									let Lo = self.hex4()?;
									if !(0xDC00..0xE000).contains(&Lo) {
										return Err("bad surrogate pair".into());
									}
									char::from_u32(0x10000 + ((Hi - 0xD800) << 10) + (Lo - 0xDC00)).ok_or("bad code point")?
								} else {
									return Err("lone surrogate".into());
								}
							} else {
								char::from_u32(Hi).ok_or("lone surrogate")?
							}
						}
						_ => return Err("bad escape".into()),
					};
					let mut Buf = [0u8; 4];
					Out.extend_from_slice(Ch.encode_utf8(&mut Buf).as_bytes());
				}
				C if C < 0x20 => return Err("control character in string".into()),
				C => Out.push(C),
			}
		}
		String::from_utf8(Out).map_err(|_| "invalid UTF-8 in string".to_string())

	}

	fn array(&mut self, Depth: usize) -> Result<Json, String> {

		self.i += 1;
		let mut Items = Vec::new();
		self.ws();
		if self.peek() == Some(b']') {
			self.i += 1;
			return Ok(Json::Arr(Items));
		}
		loop {
			self.ws();
			Items.push(self.value(Depth + 1)?);
			self.ws();
			match self.peek() {
				Some(b',') => self.i += 1,
				Some(b']') => {
					self.i += 1;
					return Ok(Json::Arr(Items));
				}
				_ => return Err(format!("expected , or ] at {}", self.i)),
			}
		}

	}

	fn object(&mut self, Depth: usize) -> Result<Json, String> {

		self.i += 1;
		let mut Kv: Vec<(String, Json)> = Vec::new();
		self.ws();
		if self.peek() == Some(b'}') {
			self.i += 1;
			return Ok(Json::Obj(Kv));
		}
		loop {
			self.ws();
			if self.peek() != Some(b'"') {
				return Err(format!("expected a key at {}", self.i));
			}
			let K = self.string()?;
			self.ws();
			if self.peek() != Some(b':') {
				return Err(format!("expected : at {}", self.i));
			}
			self.i += 1;
			self.ws();
			let V = self.value(Depth + 1)?;
			Kv.push((K, V));
			self.ws();
			match self.peek() {
				Some(b',') => self.i += 1,
				Some(b'}') => {
					self.i += 1;
					return Ok(Json::Obj(Kv));
				}
				_ => return Err(format!("expected , or }} at {}", self.i)),
			}
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn round_trip_keeps_unknown_keys_and_big_numbers() {

		let Src = r#"{"version": 1, "future": {"a": [1, 2, {"b": null}]}, "big": 18446744073709551615, "s": "a\"b\u00e9\ud83d\ude00"}"#;
		let V = Json::parse(Src).unwrap();
		assert_eq!(V.get("big").unwrap().as_u64(), Some(u64::MAX));
		assert_eq!(V.get("s").unwrap().as_str(), Some("a\"bé😀"));
		let Again = Json::parse(&V.to_pretty()).unwrap();
		assert_eq!(V, Again);

	}

	#[test]
	fn rejects_garbage() {
		for Bad in ["", "{", "{\"a\":}", "[1,]", "{\"a\" 1}", "nul", "\"abc", "{\"a\":1} x", "\u{0}", "[\"\\ud800\"]", "-"] {
			assert!(Json::parse(Bad).is_err(), "{Bad:?}");
		}
	}

	#[test]
	fn deep_nesting_is_refused_not_overflowed() {

		let Deep = "[".repeat(5000) + &"]".repeat(5000);
		assert!(Json::parse(&Deep).is_err());

	}

	#[test]
	fn set_replaces_in_place_and_collapses_repeats() {

		let mut V = Json::parse(r#"{"a":1,"b":2,"a":3}"#).unwrap();
		assert_eq!(V.get("a").unwrap().as_u64(), Some(3));
		V.set("a", Json::num(9));
		assert_eq!(V, Json::parse(r#"{"a":9,"b":2}"#).unwrap());
		V.set("c", Json::Bool(true));
		V.remove("b");
		assert_eq!(V, Json::parse(r#"{"a":9,"c":true}"#).unwrap());

	}
}
