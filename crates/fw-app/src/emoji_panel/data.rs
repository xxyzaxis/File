use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use flate2::{Crc, Decompress, FlushDecompress, Status};
use gpui::{App, Task};
use parking_lot::Mutex;

static FILES: &[(&str, &[u8])] = include!("../../assets/emoji/files.rs");

pub(crate) struct Emoji {
	pub sequence: Box<str>,
	pub group: u8,
	pub subgroup: u8,
	pub(super) version: u8,
	pub(super) supported: bool,
	pub family: usize,
}

struct Shared {
	identity: String,
	entries: Vec<Emoji>,
	tones: HashMap<(usize, u8), usize>,
	english: Vec<Box<str>>,
}

pub(crate) struct Index {
	pub code: &'static str,
	shared: &'static Shared,
	local: Option<Vec<Box<str>>>,
	pub(super) search: OnceLock<super::search::Search>,
}

pub(crate) struct Words<'a> {
	pub name: &'a str,
	keywords: &'a str,
}

impl<'a> Words<'a> {
	fn parse(Row: &'a str) -> Self {

		let (Name, Keywords) = Row.split_once('\t').unwrap_or((Row, ""));
		Self { name: Name, keywords: Keywords }

	}

	pub fn keywords(&self) -> impl Iterator<Item = &'a str> {
		self.keywords.split_terminator('\t')
	}
}

impl Index {
	pub fn entries(&self) -> &'static [Emoji] {
		&self.shared.entries
	}

	pub fn toned(&self, Id: usize, Tone: u8) -> usize {

		if Tone == 0 { return Id; }
		self.shared.tones.get(&(Id, Tone)).copied().filter(|&I| self.entries()[I].supported).unwrap_or(Id)

	}

	pub fn words(&self, Id: usize) -> Option<(Words<'_>, Words<'_>)> {

		let English = Words::parse(self.shared.english.get(Id)?);
		let mut Local = Words::parse(self.local.as_ref().map_or("", |Rows| Rows[Id].as_ref()));
		if Local.name.is_empty() {
			Local.name = English.name;
		}
		Some((Local, English))

	}
}

pub(crate) fn load(Cx: &mut App) -> Task<Option<Arc<Index>>> {
	Cx.spawn(async move |Cx| {
		loop {
			let Code = fw_i18n::active().code();
			let Result = Cx.background_executor().spawn(async move { cached(Code) }).await;
			if Code == fw_i18n::active().code() {
				return Result;
			}
		}
	})
}

fn packed(Code: &str) -> Option<&'static [u8]> {
	FILES.iter().find(|(Tag, _)| *Tag == Code).map(|(_, Bytes)| *Bytes)
}

pub(super) fn cached(Code: &'static str) -> Option<Arc<Index>> {

	static SHARED: OnceLock<Option<Shared>> = OnceLock::new();
	static CURRENT: Mutex<Option<Arc<Index>>> = Mutex::new(None);
	let Shared = SHARED.get_or_init(|| {
		let mut Shared = Shared::read(packed("list")?, packed("en")?)?;
		super::coverage::detect(&mut Shared.entries);
		Some(Shared)
	}).as_ref()?;
	let mut Current = CURRENT.lock();
	if let Some(Index) = &*Current && Index.code == Code {
		return Some(Index.clone());
	}
	let Index = Arc::new(Shared.translated(Code, packed(Code)));
	*Current = Some(Index.clone());
	Some(Index)

}

const LIMIT: usize = 2 * 1024 * 1024;

fn inflate(Bytes: &[u8]) -> Option<String> {

	let mut Decoder = Decompress::new(true);
	let mut Out = Vec::with_capacity(LIMIT);
	let status = Decoder.decompress_vec(Bytes, &mut Out, FlushDecompress::Finish).ok()?;
	if status != Status::StreamEnd || Decoder.total_in() != Bytes.len() as u64 || Out.len() > LIMIT {
		return None;
	}
	String::from_utf8(Out).ok()

}

fn unpack<'a>(Text: &'a str, Tag: &str) -> Option<(&'a str, &'a str)> {

	let (Header, Body) = Text.split_once('\n')?;
	let mut Fields = Header.splitn(3, '\t');
	if Fields.next()? != "emoji1" || Fields.next()? != Tag || !Body.ends_with('\n') || Body.contains('\r') {
		return None;
	}
	Some((Fields.next()?, Body))

}

fn language(Bytes: &[u8], Tag: &str, Identity: &str, Count: usize) -> Option<Vec<Box<str>>> {

	let Text = inflate(Bytes)?;
	let (Id, Body) = unpack(&Text, Tag)?;
	if Id != Identity || Body.lines().count() != Count {
		return None;
	}
	let mut Rows = Vec::with_capacity(Count);
	for Row in Body.lines() {
		let mut Fields = Row.split('\t');
		if (Fields.next()?.is_empty() && Tag == "en") || Fields.any(str::is_empty) {
			return None;
		}
		Rows.push(Row.into());
	}
	Some(Rows)

}

impl Shared {
	fn read(List: &[u8], En: &[u8]) -> Option<Self> {

		let Text = inflate(List)?;
		let (Identity, Body) = unpack(&Text, "list")?;
		let mut Fields = Identity.split('\t');
		let Version = Fields.next()?;
		let Count: usize = Fields.next()?.parse().ok()?;
		let mut Crc = Crc::new();
		Crc.update(Body.as_bytes());
		if Version.is_empty() || Count == 0 || Body.lines().count() != Count
			|| Fields.next()? != format!("{:08x}", Crc.sum()) || Fields.next().is_some() {
			return None;
		}
		let mut Entries: Vec<Emoji> = Vec::with_capacity(Count);
		for (Id, Line) in Body.lines().enumerate() {
			let mut Fields = Line.split('\t');
			let Sequence = Fields.next()?;
			let Group = Fields.next()?.parse().ok()?;
			let Subgroup = Fields.next()?.parse().ok()?;
			let Version = Fields.next()?.parse().ok()?;
			let Family = match Fields.next() {
				Some(Link) => {
					let Base: usize = Link.parse().ok()?;
					let Row = Entries.get(Base)?;
					if Row.family != Base || Row.group != Group {
						return None;
					}
					Base
				}
				None => Id,
			};
			if Sequence.is_empty() || Group >= 9 || Version == 0 || Fields.next().is_some()
				|| Entries.last().is_some_and(|Prev| (Prev.group, Prev.subgroup) > (Group, Subgroup)) {
				return None;
			}
			Entries.push(Emoji { sequence: Sequence.into(), group: Group, subgroup: Subgroup, version: Version, supported: true, family: Family });
		}
		let English = language(En, "en", Identity, Count)?;
		let mut Tones = HashMap::new();
		for (Id, Entry) in Entries.iter().enumerate() {
			let mut Modifiers = Entry.sequence.chars().filter(|C| ('🏻'..='🏿').contains(C));
			if let Some(First) = Modifiers.next() && Modifiers.all(|C| C == First) {
				let Tone = (First as u32 - '🏻' as u32 + 1) as u8;
				Tones.insert((Entry.family, Tone), Id);
			}
		}
		Some(Self { identity: Identity.into(), entries: Entries, tones: Tones, english: English })

	}

	fn translated(&'static self, Code: &'static str, Bytes: Option<&[u8]>) -> Index {

		let Local = Bytes.filter(|_| Code != "en")
			.and_then(|Data| language(Data, Code, &self.identity, self.entries.len()));
		Index { code: Code, shared: self, local: Local, search: OnceLock::new() }

	}
}

#[cfg(test)]
pub(super) fn emoji_13() -> Index {

	static DATA: OnceLock<Shared> = OnceLock::new();
	DATA.get_or_init(|| {
		let mut Shared = Shared::read(packed("list").unwrap(), packed("en").unwrap()).unwrap();
		let Mapped = Shared.entries.iter().filter(|E| E.version <= 130).flat_map(|E| E.sequence.chars()).collect();
		super::coverage::filter(&mut Shared.entries, &Mapped);
		Shared
	}).translated("en", None)

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Write;

	fn id(Index: &Index, Sequence: &str) -> usize {
		Index.entries().iter().position(|Row| Row.sequence.as_ref() == Sequence).unwrap()
	}

	#[test]
	fn every_interface_language_matches_the_same_list() {

		let Languages = fw_i18n::Lang::all();
		assert_eq!(FILES.len(), Languages.len() + 1);
		for Lang in Languages {
			let Tag = Lang.code();
			let Index = cached(Tag).unwrap();
			assert_eq!(Index.local.is_some(), Tag != "en", "{Tag}");
			for I in 0..Index.entries().len() {
				let (Display, English) = Index.words(I).unwrap();
				assert!(!Display.name.is_empty() && !English.name.is_empty(), "{Tag} row {I}");
			}
			assert!(Index.words(Index.entries().len()).is_none());
		}

	}

	#[test]
	fn keeps_exact_sequences_and_links_variants_to_their_base() {

		let Index = cached("en").unwrap();
		let Rows = Index.entries();
		assert_eq!(Rows.len(), 3963);
		assert_eq!(Rows.iter().enumerate().filter(|(i, row)| *i == row.family).count(), 1923);
		assert_eq!(Rows[id(&Index, "🇹🇷")].group, 8);
		assert_eq!(Rows[id(&Index, "❤️")].version, 6);
		assert_eq!(Rows[id(&Index, "😵‍💫")].version, 131);
		assert_eq!(Rows[id(&Index, "🫠")].version, 140);
		for (Variant, Base) in [("🫱🏿‍🫲🏼", "🤝"), ("👩🏽‍💻", "👩‍💻"), ("👩🏻‍🤝‍👨🏿", "👫"), ("✌🏽", "✌️")] {
			assert_eq!(Rows[id(&Index, Variant)].family, id(&Index, Base));
		}

	}

	#[test]
	fn preference_uses_only_listed_variants_with_one_uniform_tone() {

		static DATA: OnceLock<Shared> = OnceLock::new();
		let Index = DATA.get_or_init(|| Shared::read(packed("list").unwrap(), packed("en").unwrap()).unwrap())
			.translated("en", None);
		for (Source, Result) in [
			("👋", "👋🏿"), ("✌️", "✌🏿"), ("👩‍💻", "👩🏿‍💻"), ("🤝", "🤝🏿"),
			("🧑‍🤝‍🧑", "🧑🏿‍🤝‍🧑🏿"), ("🇹🇷", "🇹🇷"), ("👨‍👩‍👧", "👨‍👩‍👧"),
			("🫱🏿‍🫲🏼", "🫱🏿‍🫲🏼"), ("👋🏻", "👋🏻"),
		] {
			let Base = id(&Index, Source);
			assert_eq!(Index.toned(Base, 0), Base);
			assert_eq!(Index.toned(Base, 5), id(&Index, Result));
		}

	}

	#[test]
	fn a_saved_tone_cannot_restore_an_unsupported_variant() {

		let Index = emoji_13();
		let Handshake = id(&Index, "🤝");
		assert_eq!(Index.toned(Handshake, 5), Handshake);
		assert_eq!(Index.toned(id(&Index, "👋"), 5), id(&Index, "👋🏿"));

	}

	#[test]
	fn selector_derived_and_parent_annotations_are_bilingual() {

		let Tr = cached("tr").unwrap();
		let Heart = id(&Tr, "❤️");
		let (Local, English) = Tr.words(Heart).unwrap();
		assert_eq!(Local.name, "kırmızı kalp");
		assert!(Local.keywords().any(|k| k == "kalp"));
		assert_eq!(English.name, "red heart");
		assert!(English.keywords().any(|k| k == "heart"));
		let Wave = id(&Tr, "👋🏻");
		assert_eq!(Tr.words(Wave).unwrap().0.name, "el sallama: açık cilt tonu");
		assert_eq!(cached("sr-Cyrl").unwrap().words(Heart).unwrap().0.name, "црвено срце");
		let Gb = cached("en-GB").unwrap();
		assert_eq!(Gb.words(Wave).unwrap().0.name, "waving hand: light skin tone");
		assert_eq!(Gb.words(id(&Gb, "🍬")).unwrap().0.name, "sweet");

	}

	fn compress(Data: &[u8]) -> Vec<u8> {

		let mut Encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
		Encoder.write_all(Data).unwrap();
		Encoder.finish().unwrap()

	}

	#[test]
	fn rejects_bad_streams_and_misaligned_rows() {

		let Bytes = packed("tr").unwrap();
		assert!(inflate(&Bytes[..Bytes.len() - 1]).is_none());
		assert!(inflate(&compress(&[0xff])).is_none());
		assert!(inflate(&compress(&vec![b'x'; LIMIT + 1])).is_none());
		let Rows = compress(b"emoji1\ttr\tid\n\n\tkalp\n");
		assert!(language(&Rows, "tr", "id", 2).is_some());
		assert!(language(&Rows, "tr", "old", 2).is_none());
		assert!(language(&Rows, "tr", "id", 1).is_none());
		assert!(language(&Rows, "de-DE", "id", 2).is_none());
		assert!(language(&compress(b"emoji1\ten\tid\n\n"), "en", "id", 1).is_none());

	}

	#[test]
	fn only_shared_data_failure_disables_emoji() {

		let Shared = cached("en").unwrap().shared;
		let Fallback = Shared.translated("tr", Some(b"broken"));
		assert_eq!(Fallback.words(id(&Fallback, "❤️")).unwrap().0.name, "red heart");
		assert!(Shared::read(b"broken", packed("en").unwrap()).is_none());
		assert!(Shared::read(packed("list").unwrap(), packed("tr").unwrap()).is_none());
		for Row in ["a\t9\t0\t10\n", "a\t0\t0\t10\t7\n", "a\t0\t0\n", "a\t0\t0\t0\n", "a\t0\t0\t256\n"] {
			let mut Crc = Crc::new();
			Crc.update(Row.as_bytes());
			let Identity = format!("18.0\t1\t{:08x}", Crc.sum());
			let List = compress(format!("emoji1\tlist\t{Identity}\n{Row}").as_bytes());
			let En = compress(format!("emoji1\ten\t{Identity}\nname\n").as_bytes());
			assert!(Shared::read(&List, &En).is_none());
		}

	}
}
