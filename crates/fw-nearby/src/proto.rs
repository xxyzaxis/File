use serde::{Deserialize, Serialize};

pub const PROTOCOL: u32 = 1;
pub const MAX_FRAME: usize = 64 << 20;
pub const MAX_STRANGER_HELLO: usize = 8 << 20;

const READ_STEP: usize = 64 << 10;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hello {
	pub proto: u32,
	pub id: String,
	pub name: String,
	pub os: String,
	pub purpose: Purpose,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Purpose {
	Send { items: Vec<Item> },
	Pair,
	Speed,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Item {
	pub path: String,
	pub size: u64,
	#[serde(default)]
	pub dir: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mode: Option<u32>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub mtime: Option<i64>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub link: Option<String>,
}

impl Item {
	pub fn is_file(&self) -> bool {
		!self.dir && self.link.is_none()
	}
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Answer {
	pub accept: bool,
	#[serde(default)]
	pub reason: Option<String>,
	#[serde(default)]
	pub resume: Vec<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileHeader {
	pub index: u32,
	pub offset: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Done {
	pub hashes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Outcome {
	pub ok: bool,
	#[serde(default)]
	pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpeedReport {
	pub bytes: u64,
	pub micros: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairConfirm {
	pub ok: bool,
}

pub async fn write_frame<T: Serialize>(Send: &mut quinn::SendStream, Value: &T) -> anyhow::Result<()> {

	let Bytes = serde_json::to_vec(Value)?;
	Send.write_all(&(Bytes.len() as u32).to_be_bytes()).await?;
	Send.write_all(&Bytes).await?;
	Ok(())

}

pub fn device_name(Name: &str) -> String {
	Name.chars().take(128usize).collect()
}

pub async fn read_frame<T: for<'de> Deserialize<'de>>(Recv: &mut quinn::RecvStream) -> anyhow::Result<T> {
	read_frame_within(Recv, MAX_FRAME).await
}

pub async fn read_frame_within<T: for<'de> Deserialize<'de>>(Recv: &mut quinn::RecvStream, Max: usize) -> anyhow::Result<T> {

	let mut Len = [0u8; 4];
	Recv.read_exact(&mut Len).await?;
	let Len = u32::from_be_bytes(Len) as usize;
	anyhow::ensure!(Len <= Max, "a frame of {Len} bytes is too large");
	let mut Buf = Vec::with_capacity(Len.min(READ_STEP));
	while Buf.len() < Len {
		let Want = (Len - Buf.len()).min(READ_STEP);
		match Recv.read_chunk(Want, true).await? {
			Some(Chunk) => Buf.extend_from_slice(&Chunk.bytes),
			None => anyhow::bail!("the stream ended inside a frame"),
		}
	}
	Ok(serde_json::from_slice(&Buf)?)

}

pub fn safe_parts(Path: &str) -> Option<Vec<&str>> {

	if Path.is_empty() || Path.starts_with('/') {
		return None;
	}
	let Parts: Vec<&str> = Path.split('/').collect();
	let Bad = |P: &&str| P.is_empty() || *P == "." || *P == ".." || P.chars().any(char::is_control);
	if Parts.iter().any(Bad) { None } else { Some(Parts) }

}

pub fn local_name(Part: &str) -> String {
	if cfg!(windows) {
		let mut S: String = Part.chars().map(|C| if "<>:\"|?*\\".contains(C) { '_' } else { C }).collect();
		while S.ends_with('.') || S.ends_with(' ') {
			S.pop();
		}
		if S.is_empty() {
			S.push('_');
		}
		let Base = S.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
		let Port = Base.strip_prefix("COM").or_else(|| Base.strip_prefix("LPT")).map(|N| N.chars().collect::<Vec<_>>());
		let Reserved = matches!(Base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
			|| Port.is_some_and(|N| matches!(N[..], ['0'..='9' | '¹' | '²' | '³']));
		if Reserved { format!("_{S}") } else { S }
	} else {
		Part.to_string()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn paths_that_could_leave_the_folder_are_refused() {

		assert_eq!(safe_parts("a/b.txt"), Some(vec!["a", "b.txt"]));
		for Bad in ["", "/etc/passwd", "../x", "a/../../x", "a/./b", "a//b", "a\u{0}b"] {
			assert_eq!(safe_parts(Bad), None, "{Bad:?}");
		}

	}

	#[test]
	#[cfg(windows)]
	fn names_windows_cannot_store_are_fixed() {

		assert_eq!(local_name("a:b?.txt"), "a_b_.txt");
		assert_eq!(local_name("back\\slash"), "back_slash");
		assert_eq!(local_name("trailing. . "), "trailing");
		assert_eq!(local_name("CON"), "_CON");
		for Name in ["CON .txt", "CONIN$", "conout$.log", "COM¹", "lpt³.txt"] {
			assert_eq!(local_name(Name), format!("_{Name}"));
		}
		assert_eq!(local_name("COM12"), "COM12");
		assert_eq!(local_name("nul.txt"), "_nul.txt");
		assert_eq!(local_name("COM1.log"), "_COM1.log");
		assert_eq!(local_name("COMPUTER.txt"), "COMPUTER.txt");
		assert_eq!(local_name("..."), "_");

	}

	#[test]
	fn messages_keep_their_shape_on_the_wire() {

		let H = Hello { proto: 1, id: "x".into(), name: "n".into(), os: "windows".into(), purpose: Purpose::Send { items: vec![Item { path: "a".into(), size: 3, ..Default::default() }] } };
		let Json = serde_json::to_string(&H).unwrap();
		assert!(Json.contains("\"kind\":\"send\""), "{Json}");
		assert_eq!(serde_json::from_str::<Hello>(&Json).unwrap(), H);

	}
}
