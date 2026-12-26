use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::entry::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum SortKey {
	#[default]
	Name,
	Modified,
	Created,
	Size,
	Type,
	Tag,
	Path,
	Sync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum SortDir {
	#[default]
	Asc,
	Desc,
}

impl SortDir {
	pub fn flip(self) -> Self {
		match self {
			SortDir::Asc => SortDir::Desc,
			SortDir::Desc => SortDir::Asc,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SortSpec {
	pub key: SortKey,
	pub dir: SortDir,
	pub dirs_first: bool,
	pub files_first: bool,
}

impl Default for SortSpec {
	fn default() -> Self {
		Self { key: SortKey::Name, dir: SortDir::Asc, dirs_first: true, files_first: false }
	}
}

impl SortSpec {
	pub fn toggled(self, Key: SortKey) -> Self {
		if self.key == Key {
			Self { dir: self.dir.flip(), ..self }
		} else {
			self.with_key(Key)
		}
	}

	pub fn with_key(self, Key: SortKey) -> Self {

		if self.key == Key {
			return self;
		}
		let Dir = match Key {
			SortKey::Modified | SortKey::Created | SortKey::Size => SortDir::Desc,
			_ => SortDir::Asc,
		};
		Self { key: Key, dir: Dir, ..self }

	}

	fn folder_order(&self, A: &Entry, b: &Entry) -> Option<Ordering> {
		self.folder_order_when(folders_first_by_name_only(), A, b)
	}

	fn folder_order_when(&self, ByNameOnly: bool, A: &Entry, b: &Entry) -> Option<Ordering> {

		if ByNameOnly && !matches!(self.key, SortKey::Name | SortKey::Path) {
			return None;
		}
		if self.dirs_first && A.is_dir() != b.is_dir() {
			return Some(if A.is_dir() { Ordering::Less } else { Ordering::Greater });
		}
		if self.files_first && A.is_dir() != b.is_dir() {
			return Some(if A.is_dir() { Ordering::Greater } else { Ordering::Less });
		}
		None

	}

	fn sync_none_order(&self, A: &Entry, b: &Entry) -> Option<Ordering> {

		if self.key != SortKey::Sync {
			return None;
		}
		use crate::sortkeys::SYNC_NONE;
		match (crate::sortkeys::sync_rank(A) == SYNC_NONE, crate::sortkeys::sync_rank(b) == SYNC_NONE) {
			(true, false) => Some(Ordering::Greater),
			(false, true) => Some(Ordering::Less),
			_ => None,
		}

	}

	fn directed(&self, Ord: Ordering) -> Ordering {
		match self.dir {
			SortDir::Asc => Ord,
			SortDir::Desc => Ord.reverse(),
		}
	}

	pub fn compare(&self, A: &Entry, b: &Entry) -> Ordering {
		self.compare_with(A, b, || natural_cmp(A.shown(), b.shown()))
	}

	fn compare_with(&self, A: &Entry, b: &Entry, Names: impl FnOnce() -> Ordering) -> Ordering {

		if let Some(O) = self.folder_order(A, b) {
			return O;
		}
		if let Some(O) = self.sync_none_order(A, b) {
			return O;
		}
		let Primary = match self.key {
			SortKey::Name | SortKey::Tag | SortKey::Path => Ordering::Equal,
			SortKey::Modified => A.modified_ms.cmp(&b.modified_ms),
			SortKey::Created => A.created_ms.cmp(&b.created_ms),
			SortKey::Size => A.size.cmp(&b.size),
			SortKey::Type => A.ext.cmp(&b.ext),
			SortKey::Sync => crate::sortkeys::sync_rank(A).cmp(&crate::sortkeys::sync_rank(b)),
		};
		self.directed(Primary.then_with(Names))

	}

	pub fn compare_key(&self, A: &Entry, b: &Entry) -> Ordering {
		self.compare_key_with(A, b, || natural_cmp(A.shown(), b.shown()))
	}

	fn compare_key_with(&self, A: &Entry, b: &Entry, Names: impl FnOnce() -> Ordering) -> Ordering {

		if let Some(O) = self.folder_order(A, b) {
			return O;
		}
		if let Some(O) = self.sync_none_order(A, b) {
			return O;
		}
		let Primary = match self.key {
			SortKey::Name | SortKey::Tag | SortKey::Path => Names(),
			SortKey::Modified => A.modified_ms.cmp(&b.modified_ms),
			SortKey::Created => A.created_ms.cmp(&b.created_ms),
			SortKey::Size => A.size.cmp(&b.size),
			SortKey::Type => A.ext.cmp(&b.ext),
			SortKey::Sync => crate::sortkeys::sync_rank(A).cmp(&crate::sortkeys::sync_rank(b)),
		};
		self.directed(Primary)

	}

	pub fn compare_ranked(&self, A: &Entry, Ra: u32, b: &Entry, Rb: u32) -> Ordering {
		self.compare_ranked_with(A, Ra, b, Rb, || natural_cmp(A.shown(), b.shown()))
	}

	fn compare_ranked_with(&self, A: &Entry, Ra: u32, b: &Entry, Rb: u32, Names: impl FnOnce() -> Ordering) -> Ordering {

		if !self.key.needs_ranks() {
			return self.compare_with(A, b, Names);
		}
		if self.key == SortKey::Path {
			let ByFolder = self.directed(Ra.cmp(&Rb));
			if ByFolder != Ordering::Equal {
				return ByFolder;
			}
			return self.folder_order(A, b).unwrap_or_else(|| self.directed(Names()));
		}
		if let Some(O) = self.folder_order(A, b) {
			return O;
		}
		if self.key == SortKey::Tag {
			use crate::sortkeys::NO_RANK;
			match (Ra == NO_RANK, Rb == NO_RANK) {
				(true, false) => return Ordering::Greater,
				(false, true) => return Ordering::Less,
				_ => {}
			}
		}
		self.directed(Ra.cmp(&Rb).then_with(Names))

	}

	fn names_decide(&self) -> bool {
		matches!(self.key, SortKey::Name | SortKey::Type | SortKey::Tag | SortKey::Path | SortKey::Sync)
	}

	pub fn sort_indices(&self, Entries: &[Entry], Idx: &mut [u32]) {

		if self.key == SortKey::Name
			&& Idx.len() >= 20_000
			&& self.compare(&Entries[Idx[Idx.len() - 2] as usize], &Entries[Idx[Idx.len() - 1] as usize]) != Ordering::Greater
			&& Idx.windows(2).all(|W| self.compare(&Entries[W[0] as usize], &Entries[W[1] as usize]) != Ordering::Greater)
		{
			return;
		}
		if !self.names_decide() {
			sort_big(Idx, |&X, &Y| self.compare(&Entries[X as usize], &Entries[Y as usize]));
			return;
		}
		let Keys = NameKeys::new(Entries, Idx, COLLATOR.get().copied());
		sort_big(Idx, |&X, &Y| {
			let (A, b) = (&Entries[X as usize], &Entries[Y as usize]);
			self.compare_with(A, b, || Keys.compare(X, Y, A, b))
		});

	}

	pub fn sort_indices_ranked(&self, Entries: &[Entry], Ranks: &[u32], Idx: &mut [u32]) {

		if !self.key.needs_ranks() {
			return self.sort_indices(Entries, Idx);
		}
		let rank = |I: u32| Ranks.get(I as usize).copied().unwrap_or(crate::sortkeys::NO_RANK);
		let Keys = NameKeys::new(Entries, Idx, COLLATOR.get().copied());
		sort_big(Idx, |&X, &Y| {
			let (A, b) = (&Entries[X as usize], &Entries[Y as usize]);
			self.compare_ranked_with(A, rank(X), b, rank(Y), || Keys.compare(X, Y, A, b))
		});

	}
}

fn spread(Len: usize) -> bool {
	Len >= 10_000usize && rayon::current_num_threads() > 1
}

fn sort_big(Idx: &mut [u32], Cmp: impl Fn(&u32, &u32) -> Ordering + Sync) {

	let Cmp = |X: &u32, Y: &u32| Cmp(X, Y).then_with(|| X.cmp(Y));
	if spread(Idx.len()) {
		use rayon::slice::ParallelSliceMut;
		Idx.par_sort_unstable_by(Cmp);
	} else {
		Idx.sort_unstable_by(Cmp);
	}

}

const DIGIT_RUN: u32 = 0x100 + b'0' as u32;

struct NameKeys {
	weights: Vec<u32>,
	spans: Vec<(u32, u32)>,
	others: Vec<char>,
	collate: Option<fn(char, char) -> Ordering>,
}

const NO_KEY: (u32, u32) = (u32::MAX, 0);

impl NameKeys {
	fn new(Entries: &[Entry], Idx: &[u32], Collate: Option<fn(char, char) -> Ordering>) -> Self {

		let mut Keys = NameKeys { weights: Vec::new(), spans: vec![NO_KEY; Entries.len()], others: Vec::new(), collate: Collate };
		if !spread(Idx.len()) {
			for &I in Idx {
				if let Some(E) = Entries.get(I as usize) {
					let Start = Keys.weights.len();
					Keys.push_key(E.shown());
					Keys.spans[I as usize] = (Start as u32, (Keys.weights.len() - Start) as u32);
				}
			}
			return Keys;
		}
		use rayon::prelude::*;
		let Pieces: Vec<(NameKeys, Vec<(u32, u32, u32)>)> = Idx
			.par_chunks(4_096usize)
			.map(|Chunk| {
				let mut Piece = NameKeys { weights: Vec::new(), spans: Vec::new(), others: Vec::new(), collate: Collate };
				let mut Spans = Vec::with_capacity(Chunk.len());
				for &I in Chunk {
					if let Some(E) = Entries.get(I as usize) {
						let Start = Piece.weights.len();
						Piece.push_key(E.shown());
						Spans.push((I, Start as u32, (Piece.weights.len() - Start) as u32));
					}
				}
				(Piece, Spans)
			})
			.collect();
		Keys.weights.reserve(Pieces.iter().map(|(P, _)| P.weights.len()).sum());
		for (Piece, Spans) in Pieces {
			let Base = Keys.weights.len();
			if !Piece.others.is_empty() {
				Keys.others.resize(Base, '\0');
				Keys.others.extend_from_slice(&Piece.others);
			}
			Keys.weights.extend_from_slice(&Piece.weights);
			for (I, Start, Len) in Spans {
				Keys.spans[I as usize] = (Base as u32 + Start, Len);
			}
		}
		Keys

	}

	fn push_key(&mut self, Name: &str) {

		let Bytes = Name.as_bytes();
		let mut Chars = Name.char_indices().peekable();
		while let Some((I, C)) = Chars.next() {
			if C.is_ascii_digit() {
				let End = digit_end(Bytes, I);
				let Run = &Bytes[I..End];
				let Zeros = Run.iter().take_while(|&&D| D == b'0').count();
				self.weights.push(DIGIT_RUN);
				self.weights.push((Run.len() - Zeros) as u32 + 1);
				self.weights.extend(Run[Zeros..].iter().map(|&D| u32::from(D - b'0') + 1));
				self.weights.push(Run.len() as u32 + 1);
				while Chars.peek().is_some_and(|&(K, _)| K < End) {
					Chars.next();
				}
			} else {
				let W = rank(C);
				self.weights.push(W);
				if W >= 0x10000u32 {
					self.others.resize(self.weights.len(), '\0');
					self.others[self.weights.len() - 1] = C;
				}
			}
		}

	}

	fn key(&self, I: u32) -> Option<(usize, &[u32])> {

		let &(Start, Len) = self.spans.get(I as usize)?;
		let Start = Start as usize;
		Some((Start, self.weights.get(Start..Start + Len as usize)?))

	}

	fn compare(&self, X: u32, Y: u32, A: &Entry, b: &Entry) -> Ordering {

		let (Some((Sa, Ka)), Some((Sb, Kb))) = (self.key(X), self.key(Y)) else {
			return natural_cmp_inner(self.collate, A.shown(), b.shown());
		};
		let ByWeights = match Ka.iter().zip(Kb).position(|(P, Q)| P != Q) {
			Some(I) => {
				let (P, Q) = (Ka[I], Kb[I]);
				let Asked = if P >= 0x10000u32 && Q >= 0x10000u32 { self.collated(Sa + I, Sb + I) } else { None };
				Asked.unwrap_or(P.cmp(&Q))
			}
			None => Ka.len().cmp(&Kb.len()),
		};
		ByWeights.then_with(|| A.shown().cmp(b.shown()))

	}

	fn collated(&self, AtA: usize, AtB: usize) -> Option<Ordering> {

		let (Ca, Cb) = (*self.others.get(AtA)?, *self.others.get(AtB)?);
		locale_order(self.collate, Ca, Cb)

	}
}

pub const MAX_THEN: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct SortThen {
	keys: [Option<(SortKey, SortDir)>; MAX_THEN],
}

impl SortThen {
	pub const NONE: SortThen = SortThen { keys: [None; MAX_THEN] };

	pub fn from_list(First: SortKey, List: &[(SortKey, SortDir)]) -> SortThen {

		let mut Out = SortThen::NONE;
		let mut N = 0;
		for &(K, D) in List {
			if K.needs_ranks() || K == First || Out.position(K).is_some() || N == MAX_THEN {
				continue;
			}
			Out.keys[N] = Some((K, D));
			N += 1;
		}
		Out

	}

	pub fn is_empty(&self) -> bool {
		self.keys[0].is_none()
	}

	pub fn len(&self) -> usize {
		self.keys.iter().flatten().count()
	}

	pub fn to_list(&self) -> Vec<(SortKey, SortDir)> {
		self.keys.iter().flatten().copied().collect()
	}

	fn position(&self, Key: SortKey) -> Option<usize> {
		self.keys.iter().position(|K| K.is_some_and(|(X, _)| X == Key))
	}
}

impl SortSpec {
	pub fn place_of(&self, Then: &SortThen, Key: SortKey) -> Option<(usize, SortDir)> {

		if self.key == Key {
			return Some((0, self.dir));
		}
		Then.position(Key).map(|I| (I + 1, Then.keys[I].map_or(SortDir::Asc, |(_, D)| D)))

	}

	pub fn shift_toggled(self, Then: SortThen, Key: SortKey) -> (SortSpec, SortThen) {

		if Key.needs_ranks() || self.key.needs_ranks() {
			return (self.toggled(Key), SortThen::NONE);
		}
		if Key == self.key {
			return (Self { dir: self.dir.flip(), ..self }, Then);
		}
		let mut Then = Then;
		if let Some(I) = Then.position(Key) {
			Then.keys[I] = Then.keys[I].map(|(K, D)| (K, D.flip()));
			return (self, Then);
		}
		let Dir = self.toggled(Key).dir;
		let Slot = Then.keys.iter().position(|K| K.is_none()).unwrap_or(MAX_THEN - 1);
		Then.keys[Slot] = Some((Key, Dir));
		(self, Then)

	}

	pub fn compare_then(&self, Then: &SortThen, A: &Entry, b: &Entry) -> Ordering {
		self.compare_then_with(Then, A, b, || natural_cmp(A.shown(), b.shown()))
	}

	fn compare_then_with(&self, Then: &SortThen, A: &Entry, b: &Entry, Names: impl Fn() -> Ordering) -> Ordering {

		if Then.is_empty() {
			return self.compare_with(A, b, &Names);
		}
		let mut O = self.compare_key_with(A, b, &Names);
		for (Key, Dir) in Then.keys.iter().flatten() {
			if O != Ordering::Equal {
				return O;
			}
			let Next = SortSpec { key: *Key, dir: *Dir, dirs_first: false, files_first: false };
			O = Next.compare_key_with(A, b, &Names);
		}
		O.then_with(|| Names())

	}

	pub fn sort_indices_then(&self, Then: &SortThen, Entries: &[Entry], Idx: &mut [u32]) {

		if Then.is_empty() || self.key.needs_ranks() {
			return self.sort_indices(Entries, Idx);
		}
		let ByName = self.names_decide() || Then.position(SortKey::Name).is_some();
		if !ByName {
			sort_big(Idx, |&X, &Y| self.compare_then(Then, &Entries[X as usize], &Entries[Y as usize]));
			return;
		}
		let Keys = NameKeys::new(Entries, Idx, COLLATOR.get().copied());
		sort_big(Idx, |&X, &Y| {
			let (A, b) = (&Entries[X as usize], &Entries[Y as usize]);
			self.compare_then_with(Then, A, b, || Keys.compare(X, Y, A, b))
		});

	}
}

static COLLATOR: OnceLock<fn(char, char) -> Ordering> = OnceLock::new();

pub fn set_char_collator(Collate: fn(char, char) -> Ordering) {
	let _ = COLLATOR.set(Collate);
}

pub fn natural_cmp(A: &str, b: &str) -> Ordering {
	natural_cmp_inner(COLLATOR.get().copied(), A, b)
}

pub fn natural_cmp_with(Collate: fn(char, char) -> Ordering, A: &str, b: &str) -> Ordering {
	natural_cmp_inner(Some(Collate), A, b)
}

fn natural_cmp_inner(Collate: Option<fn(char, char) -> Ordering>, A: &str, b: &str) -> Ordering {

	if A.is_ascii() && b.is_ascii() {
		return natural_ascii(A.as_bytes(), b.as_bytes()).then_with(|| A.cmp(b));
	}
	let mut Ai = A.char_indices().peekable();
	let mut Bi = b.char_indices().peekable();
	loop {
		match (Ai.peek().copied(), Bi.peek().copied()) {
			(None, None) => return A.cmp(b),
			(None, Some(_)) => return Ordering::Less,
			(Some(_), None) => return Ordering::Greater,
			(Some((Ia, Ca)), Some((Ib, Cb))) => {
				if Ca.is_ascii_digit() && Cb.is_ascii_digit() {
					let Ea = digit_end(A.as_bytes(), Ia);
					let Eb = digit_end(b.as_bytes(), Ib);
					let O = cmp_digits(&A.as_bytes()[Ia..Ea], &b.as_bytes()[Ib..Eb]);
					if O != Ordering::Equal {
						return O;
					}
					while Ai.peek().is_some_and(|(I, _)| *I < Ea) {
						Ai.next();
					}
					while Bi.peek().is_some_and(|(I, _)| *I < Eb) {
						Bi.next();
					}
				} else {
					let (La, Lb) = (rank(Ca), rank(Cb));
					if La != Lb {
						if La >= 0x10000u32 && Lb >= 0x10000u32 {
							if let Some(Order) = locale_order(Collate, Ca, Cb) {
								return Order;
							}
						}
						return La.cmp(&Lb);
					}
					Ai.next();
					Bi.next();
				}
			}
		}
	}

}

fn locale_order(Collate: Option<fn(char, char) -> Ordering>, A: char, b: char) -> Option<Ordering> {

	let Order = Collate?(A, b);
	(Order != Ordering::Equal).then_some(Order)

}

fn digit_end(S: &[u8], mut I: usize) -> usize {

	while I < S.len() && S[I].is_ascii_digit() {
		I += 1;
	}
	I

}

fn cmp_digits(X: &[u8], Y: &[u8]) -> Ordering {

	let Tx = &X[X.iter().take_while(|&&C| C == b'0').count()..];
	let Ty = &Y[Y.iter().take_while(|&&C| C == b'0').count()..];
	Tx.len().cmp(&Ty.len()).then_with(|| Tx.cmp(Ty)).then_with(|| X.len().cmp(&Y.len()))

}

fn natural_ascii(A: &[u8], b: &[u8]) -> Ordering {

	let (mut I, mut J) = (0, 0);
	while I < A.len() && J < b.len() {
		let (Ca, Cb) = (A[I], b[J]);
		if Ca.is_ascii_digit() && Cb.is_ascii_digit() {
			let (Ea, Eb) = (digit_end(A, I), digit_end(b, J));
			let O = cmp_digits(&A[I..Ea], &b[J..Eb]);
			if O != Ordering::Equal {
				return O;
			}
			I = Ea;
			J = Eb;
		} else {
			let (La, Lb) = (rank(Ca as char), rank(Cb as char));
			if La != Lb {
				return La.cmp(&Lb);
			}
			I += 1;
			J += 1;
		}
	}
	(A.len() - I).cmp(&(b.len() - J))

}

static FOLDERS_FIRST_BY_NAME_ONLY: AtomicBool = AtomicBool::new(false);

pub fn set_folders_first_by_name_only(On: bool) {
	FOLDERS_FIRST_BY_NAME_ONLY.store(On, AtomicOrdering::Relaxed);
}

pub(crate) fn folders_first_by_name_only() -> bool {
	FOLDERS_FIRST_BY_NAME_ONLY.load(AtomicOrdering::Relaxed)
}

static TURKISH: AtomicBool = AtomicBool::new(false);

pub fn set_turkish_collation(On: bool) {
	TURKISH.store(On, AtomicOrdering::Relaxed);
}

pub(crate) fn turkish() -> bool {
	TURKISH.load(AtomicOrdering::Relaxed)
}

pub fn upper(S: &str) -> String {
	upper_with(S, turkish())
}

pub fn lower(S: &str) -> String {
	lower_with(S, turkish())
}

fn is_turkish_word(W: &str) -> bool {
	W.chars().any(|C| matches!(C, 'ç' | 'ğ' | 'ı' | 'ö' | 'ş' | 'ü' | 'Ç' | 'Ğ' | 'İ' | 'Ö' | 'Ş' | 'Ü'))
}

fn map_words(S: &str, Turkish: bool, F: impl Fn(&str, bool) -> String) -> String {

	let mut Out = String::with_capacity(S.len());
	let mut Word = String::new();
	let Flush = |Word: &mut String, Out: &mut String| {
		if !Word.is_empty() {
			Out.push_str(&F(Word, Turkish && is_turkish_word(Word)));
			Word.clear();
		}
	};
	for C in S.chars() {
		if C.is_alphanumeric() {
			Word.push(C);
		} else {
			Flush(&mut Word, &mut Out);
			Out.push(C);
		}
	}
	Flush(&mut Word, &mut Out);
	Out

}

fn upper_char(C: char, Tr: bool) -> String {
	match C {
		'i' if Tr => "İ".into(),
		'ı' => "I".into(),
		_ => C.to_uppercase().collect(),
	}
}

fn lower_char(C: char, Tr: bool) -> String {
	match C {
		'I' if Tr => "ı".into(),
		'İ' => "i".into(),
		_ => C.to_lowercase().collect(),
	}
}

fn upper_with(S: &str, Turkish: bool) -> String {
	map_words(S, Turkish, |W, Tr| W.chars().map(|C| upper_char(C, Tr)).collect())
}

fn lower_with(S: &str, Turkish: bool) -> String {
	map_words(S, Turkish, |W, Tr| W.chars().map(|C| lower_char(C, Tr)).collect())
}

pub fn title(S: &str) -> String {
	title_with(S, turkish())
}

fn is_apostrophe(C: char) -> bool {
	matches!(C, '\'' | '\u{2019}')
}

fn title_word(W: &str, Tr: bool) -> String {

	const JOINED: [&str; 10] = ["s", "t", "d", "m", "re", "ve", "ll", "am", "i", "n"];
	let mut Out = String::with_capacity(W.len());
	let mut Rest = W;
	let mut First = true;
	loop {
		let (Part, Tail) = match Rest.find(is_apostrophe) {
			Some(I) => (&Rest[..I], &Rest[I..]),
			None => (Rest, ""),
		};
		let Joined = !First && JOINED.iter().any(|E| Part.eq_ignore_ascii_case(E));
		let mut Cs = Part.chars();
		if Joined {
			Out.extend(Cs.map(|C| lower_char(C, Tr)));
		} else if let Some(F) = Cs.next() {
			Out.push_str(&upper_char(F, Tr));
			Out.extend(Cs.map(|C| lower_char(C, Tr)));
		}
		let Some(Apos) = Tail.chars().next() else { break };
		Out.push(Apos);
		Rest = &Tail[Apos.len_utf8()..];
		First = false;
	}
	Out

}

fn title_with(S: &str, Turkish: bool) -> String {

	let mut Out = String::with_capacity(S.len());
	let mut Word = String::new();
	let Flush = |Word: &mut String, Out: &mut String| {
		if !Word.is_empty() {
			Out.push_str(&title_word(Word, Turkish && is_turkish_word(Word)));
			Word.clear();
		}
	};
	let mut Chars = S.chars().peekable();
	while let Some(C) = Chars.next() {
		if C.is_alphanumeric() {
			Word.push(C);
		} else if is_apostrophe(C) && !Word.is_empty() && Chars.peek().is_some_and(|N| N.is_alphanumeric()) {
			Word.push(C);
		} else {
			Flush(&mut Word, &mut Out);
			Out.push(C);
		}
	}
	Flush(&mut Word, &mut Out);
	Out

}

#[inline]
fn rank(C: char) -> u32 {

	let R = |b: char| 0x1000u32 + (b as u32 - 'a' as u32) * 4;
	let C = match C {
		'I' if TURKISH.load(AtomicOrdering::Relaxed) => 'ı',
		'İ' => 'i',
		_ => C,
	};
	let l = if C.is_ascii() { C.to_ascii_lowercase() } else { C.to_lowercase().next().unwrap_or(C) };
	match l {
		'a'..='z' => R(l),
		'0'..='9' => 0x100u32 + l as u32,
		'ç' => R('c') + 2,
		'ğ' => R('g') + 2,
		'ı' => R('i') - 2,
		'ö' => R('o') + 2,
		'ş' => R('s') + 2,
		'ü' => R('u') + 2,
		_ if l.is_ascii() => l as u32,
		_ => match latin_base(l) {
			Some(b) => R(b),
			None => 0x10000u32 + l as u32,
		},
	}

}

fn latin_base(l: char) -> Option<char> {
	match l as u32 {
		0x1EA0..=0x1EB7 => Some('a'),
		0x1EB8..=0x1EC7 => Some('e'),
		0x1EC8..=0x1ECB => Some('i'),
		0x1ECC..=0x1EE3 => Some('o'),
		0x1EE4..=0x1EF1 => Some('u'),
		0x1EF2..=0x1EF9 => Some('y'),
		0x00E0..=0x00E5 | 0x0101 | 0x0103 | 0x0105 => Some('a'),
		0x0107 | 0x0109 | 0x010B | 0x010D => Some('c'),
		0x00F0 | 0x010F | 0x0111 => Some('d'),
		0x00E8..=0x00EB | 0x0113 | 0x0115 | 0x0117 | 0x0119 | 0x011B => Some('e'),
		0x011D | 0x0121 | 0x0123 => Some('g'),
		0x0125 | 0x0127 => Some('h'),
		0x00EC..=0x00EF | 0x0129 | 0x012B | 0x012D | 0x012F => Some('i'),
		0x0135 => Some('j'),
		0x0137 => Some('k'),
		0x013A | 0x013C | 0x013E | 0x0140 | 0x0142 => Some('l'),
		0x00F1 | 0x0144 | 0x0146 | 0x0148..=0x0149 => Some('n'),
		0x00F2..=0x00F5 | 0x00F8 | 0x014D | 0x014F | 0x0151 | 0x01A1 => Some('o'),
		0x0155 | 0x0157 | 0x0159 => Some('r'),
		0x015B | 0x015D | 0x0161 => Some('s'),
		0x0163 | 0x0165 | 0x0167 => Some('t'),
		0x00F9..=0x00FB | 0x0169 | 0x016B | 0x016D | 0x016F | 0x0171 | 0x0173 | 0x01B0 => Some('u'),
		0x0175 => Some('w'),
		0x00FD | 0x00FF | 0x0177 => Some('y'),
		0x017A | 0x017C | 0x017E => Some('z'),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::entry::EntryKind;

	#[test]
	fn an_accented_latin_letter_sorts_by_its_letter_not_after_z() {

		for (Letters, Base) in [
			("àáâãäåāăą", 'a'),
			("ćĉċč", 'c'),
			("ðďđ", 'd'),
			("èéêëēĕėęě", 'e'),
			("ĝġģ", 'g'),
			("ĥħ", 'h'),
			("ìíîïĩīĭį", 'i'),
			("ĵ", 'j'),
			("ķ", 'k'),
			("ĺļľŀł", 'l'),
			("ñńņňŉ", 'n'),
			("òóôõøōŏőơ", 'o'),
			("ŕŗř", 'r'),
			("śŝš", 's'),
			("ţťŧ", 't'),
			("ùúûũūŭůűųư", 'u'),
			("ŵ", 'w'),
			("ýÿŷ", 'y'),
			("źżž", 'z'),
		] {
			for C in Letters.chars() {
				assert_eq!(latin_base(C), Some(Base), "{C:?}");
			}
		}
		for (Range, Base) in [
			(0x1EA0..=0x1EB7u32, 'a'),
			(0x1EB8..=0x1EC7, 'e'),
			(0x1EC8..=0x1ECB, 'i'),
			(0x1ECC..=0x1EE3, 'o'),
			(0x1EE4..=0x1EF1, 'u'),
			(0x1EF2..=0x1EF9, 'y'),
		] {
			for Cp in Range {
				let C = char::from_u32(Cp).unwrap();
				assert_eq!(latin_base(C), Some(Base), "{C:?}");
			}
		}
		assert_eq!(latin_base('Ω'), None);
		assert_eq!(latin_base('ß'), None);
		let mut V = vec!["Zoo", "bình", "ăn", "an", "đá", "dê", "ước", "uống", "ơi", "ở", "éclair", "em"];
		V.sort_by(|A, b| natural_cmp(A, b));
		assert_eq!(V, vec!["an", "ăn", "bình", "đá", "dê", "éclair", "em", "ở", "ơi", "ước", "uống", "Zoo"]);
		assert_eq!(natural_cmp("Ạn", "b"), Ordering::Less);
		assert_eq!(natural_cmp("Đà Nẵng", "Dz"), Ordering::Less);
		assert_eq!(natural_cmp("Ỹ", "z"), Ordering::Less);
		assert_eq!(natural_cmp("çay", "cz"), Ordering::Greater);
		let All: Vec<String> = (0x1EA0u32..=0x1EF9).filter_map(char::from_u32).map(|C| format!("{C}x")).chain(["ax".into(), "zx".into()]).collect();
		let mut Fwd = All.clone();
		Fwd.sort_by(|A, b| natural_cmp(A, b));
		let mut Back: Vec<String> = All.into_iter().rev().collect();
		Back.sort_by(|A, b| natural_cmp(A, b));
		assert_eq!(Fwd, Back);
		assert_eq!(Fwd.last().map(String::as_str), Some("zx"));

	}

	#[test]
	fn natural_order() {

		let mut V = vec!["file10", "File2", "file1", "a", "B", "file02"];
		V.sort_by(|A, b| natural_cmp(A, b));
		assert_eq!(V, vec!["a", "B", "file1", "File2", "file02", "file10"]);
		let mut T = vec!["dosya10", "Çalışma2", "dosya2", "çalışma10", "Dosya1"];
		T.sort_by(|A, b| natural_cmp(A, b));
		assert_eq!(T, vec!["Çalışma2", "çalışma10", "Dosya1", "dosya2", "dosya10"]);
		assert_eq!(natural_cmp("x99999999999999999999999", "x100000000000000000000000"), Ordering::Less);
		let mut Tr = vec!["Zebra", "Çanta", "Dosya", "Ceket", "Şeker", "Su", "Tuz", "Ödev", "Ov", "Üzüm", "Uçak", "Vazo", "ılık", "iki", "hava", "ğ", "h"];
		Tr.sort_by(|A, b| natural_cmp(A, b));
		assert_eq!(Tr, vec!["Ceket", "Çanta", "Dosya", "ğ", "h", "hava", "ılık", "iki", "Ov", "Ödev", "Su", "Şeker", "Tuz", "Uçak", "Üzüm", "Vazo", "Zebra"]);
		assert_eq!(upper_with("işlem ılık windows", true), "İŞLEM ILIK WINDOWS");
		assert_eq!(lower_with("İZMİR WINDOWS README", true), "izmir windows readme");
		assert_eq!(upper_with("istanbul", false), "ISTANBUL");
		assert_eq!(title_with("şİMDİ readME", true), "Şimdi Readme");
		let Words = ["a", "B", "_x", "ç", "c", "I", "ı", "i", "İ", "z", "10", "9", "~", "é", "e"];
		for X in Words {
			for Y in Words {
				assert_eq!(natural_cmp(X, Y), natural_cmp(Y, X).reverse(), "{X} {Y}");
			}
		}

	}

	#[test]
	fn the_collation_orders_the_scripts_the_weights_only_know_by_code_point() {

		fn pinyin(A: char, b: char) -> Ordering {

			let Weight = |C| match C {
				'白' => 0,
				'大' => 1,
				'电' => 2,
				'苹' => 3,
				_ => 4,
			};
			Weight(A).cmp(&Weight(b))

		}
		let mut V = vec!["苹果", "白菜", "大米", "电脑"];
		V.sort_by(|A, b| natural_cmp_with(pinyin, A, b));
		assert_eq!(V, vec!["白菜", "大米", "电脑", "苹果"]);
		let mut W = vec!["苹果", "白菜", "大米", "电脑"];
		W.sort_by(|A, b| natural_cmp_inner(None, A, b));
		assert_eq!(W, vec!["大米", "电脑", "白菜", "苹果"]);
		fn never(_: char, _: char) -> Ordering {
			panic!("an ASCII name must not ask the collation")
		}
		assert_eq!(natural_cmp_with(never, "file2", "file10"), Ordering::Less);
		assert_eq!(natural_cmp_with(never, "_test.txt", "1_test.txt"), Ordering::Less);
		fn placed(_: char, _: char) -> Ordering {
			panic!("a character the weights place must not ask the collation")
		}
		assert_eq!(natural_cmp_with(placed, "苹.txt", "a.txt"), Ordering::Greater);
		assert_eq!(natural_cmp_with(placed, "苹.txt", "1.txt"), Ordering::Greater);

	}

	fn mixed_names(Count: usize, Seed: u64) -> Vec<String> {

		const PARTS: [&str; 30] = [
			"a", "A", "b", "z", "Z", "file", "File", "_", "-", " ", ".", "~", "(", "0", "00", "007", "1", "9", "10", "42",
			"ç", "Ç", "ı", "I", "i", "İ", "é", "ö", "白", "苹",
		];
		const MORE: [&str; 10] = ["大", "あ", "ア", "電", "Ö", "e", "É", "Ñ", "ñ", "à"];
		let mut S = Seed;
		let mut Next = move |N: usize| {
			S ^= S << 13;
			S ^= S >> 7;
			S ^= S << 17;
			(S % N as u64) as usize
		};
		(0..Count)
			.map(|_| {
				let Len = 1 + Next(6);
				(0..Len).map(|_| if Next(5) == 0 { MORE[Next(MORE.len())] } else { PARTS[Next(PARTS.len())] }).collect()
			})
			.collect()

	}

	#[test]
	fn name_keys_give_natural_cmps_order() {

		fn pinyin(A: char, b: char) -> Ordering {

			let W = |C| match C {
				'白' => 0,
				'大' => 1,
				'电' | '電' => 2,
				'苹' => 3,
				_ => 9,
			};
			W(A).cmp(&W(b))

		}
		fn reversed(A: char, b: char) -> Ordering {

			let Low = |C: char| C.to_lowercase().next().unwrap_or(C);
			Low(b).cmp(&Low(A))

		}
		let Names = mixed_names(4000, 0x5eed);
		let Entries: Vec<Entry> = Names.iter().map(|N| e(N, EntryKind::File, 0, 0)).collect();
		let All: Vec<u32> = (0..Entries.len() as u32).collect();
		for Collate in [None, Some(pinyin as fn(char, char) -> Ordering), Some(reversed as fn(char, char) -> Ordering)] {
			let Keys = NameKeys::new(&Entries, &All, Collate);
			let mut ByKeys = All.clone();
			ByKeys.sort_by(|&X, &Y| Keys.compare(X, Y, &Entries[X as usize], &Entries[Y as usize]));
			let mut ByCmp = All.clone();
			ByCmp.sort_by(|&X, &Y| natural_cmp_inner(Collate, Entries[X as usize].shown(), Entries[Y as usize].shown()));
			let Shown = |V: &[u32]| V.iter().map(|&I| Entries[I as usize].name.to_string()).collect::<Vec<_>>();
			assert_eq!(Shown(&ByKeys), Shown(&ByCmp));
			for X in (0..Entries.len() as u32).step_by(7) {
				for Y in (0..Entries.len() as u32).step_by(13) {
					let (A, b) = (&Entries[X as usize], &Entries[Y as usize]);
					assert_eq!(Keys.compare(X, Y, A, b), natural_cmp_inner(Collate, A.shown(), b.shown()), "{:?} vs {:?}", A.name, b.name);
				}
			}
		}

	}

	#[test]
	fn name_keys_ask_the_collation_with_the_names_own_characters() {

		fn capital_omega_first(A: char, b: char) -> Ordering {
			match (A, b) {
				('Ω', _) => Ordering::Less,
				(_, 'Ω') => Ordering::Greater,
				_ => Ordering::Equal,
			}
		}
		let Entries = [e("Ω1", EntryKind::File, 0, 0), e("α1", EntryKind::File, 0, 0)];
		let Keys = NameKeys::new(&Entries, &[0, 1], Some(capital_omega_first));
		assert_eq!(Keys.compare(0, 1, &Entries[0], &Entries[1]), natural_cmp_inner(Some(capital_omega_first), "Ω1", "α1"));
		assert_eq!(Keys.compare(0, 1, &Entries[0], &Entries[1]), Ordering::Less);

	}

	#[test]
	fn a_big_folder_sorts_on_all_cores_in_the_same_order() {

		fn pinyin(A: char, b: char) -> Ordering {

			let W = |C| match C {
				'白' => 0,
				'大' => 1,
				'電' => 2,
				'苹' => 3,
				_ => 9,
			};
			W(A).cmp(&W(b))

		}
		let Names = mixed_names(10_000usize + 3 * 4_096usize + 17, 0xb16);
		let Entries: Vec<Entry> = Names.iter().map(|N| e(N, EntryKind::File, 0, 0)).collect();
		let All: Vec<u32> = (0..Entries.len() as u32).collect();
		assert!(All.len() >= 10_000usize);
		assert!(Names.iter().collect::<std::collections::HashSet<_>>().len() < Names.len(), "some names come twice");
		for Collate in [None, Some(pinyin as fn(char, char) -> Ordering)] {
			let Keys = NameKeys::new(&Entries, &All, Collate);
			let mut Fast = All.clone();
			sort_big(&mut Fast, |&X, &Y| Keys.compare(X, Y, &Entries[X as usize], &Entries[Y as usize]));
			let mut Plain = All.clone();
			Plain.sort_by(|&X, &Y| natural_cmp_inner(Collate, Entries[X as usize].shown(), Entries[Y as usize].shown()));
			assert_eq!(Fast, Plain);
			for X in (0..Entries.len() as u32).step_by(97) {
				for Y in (0..Entries.len() as u32).step_by(89) {
					let (A, b) = (&Entries[X as usize], &Entries[Y as usize]);
					assert_eq!(Keys.compare(X, Y, A, b), natural_cmp_inner(Collate, A.shown(), b.shown()), "{:?} vs {:?}", A.name, b.name);
				}
			}
		}
		let Sizes: Vec<Entry> = Names
			.iter()
			.enumerate()
			.map(|(I, N)| e(N, if I % 7 == 0 { EntryKind::Dir } else { EntryKind::File }, (I % 50) as u64, (I % 90) as i64))
			.collect();
		let Ranks: Vec<u32> = (0..Sizes.len() as u32).map(|I| I % 40).collect();
		for Key in [SortKey::Name, SortKey::Type, SortKey::Size, SortKey::Modified, SortKey::Path] {
			for Dir in [SortDir::Asc, SortDir::Desc] {
				let Spec = SortSpec { key: Key, dir: Dir, ..SortSpec::default() };
				let mut Fast = All.clone();
				Spec.sort_indices_ranked(&Sizes, &Ranks, &mut Fast);
				let mut Plain = All.clone();
				Plain.sort_by(|&X, &Y| {
					let (A, b) = (X as usize, Y as usize);
					Spec.compare_ranked(&Sizes[A], Ranks[A], &Sizes[b], Ranks[b])
				});
				assert_eq!(Fast, Plain, "{Key:?} {Dir:?}");
			}
		}

	}

	#[test]
	fn sort_indices_keeps_the_order_of_compare() {

		let Names = mixed_names(3000, 0xf01d);
		let mut Entries: Vec<Entry> = Names
			.iter()
			.enumerate()
			.map(|(I, N)| e(N, if I % 9 == 0 { EntryKind::Dir } else { EntryKind::File }, (I % 5) as u64, (I % 3) as i64))
			.collect();
		Entries[4].label = Some("İndirilenler".into());
		for Key in [SortKey::Name, SortKey::Type, SortKey::Size, SortKey::Modified, SortKey::Sync] {
			for Dir in [SortDir::Asc, SortDir::Desc] {
				let Spec = SortSpec { key: Key, dir: Dir, ..SortSpec::default() };
				let mut Fast: Vec<u32> = (0..Entries.len() as u32).collect();
				Spec.sort_indices(&Entries, &mut Fast);
				let mut Plain = Fast.clone();
				Plain.sort_by(|&X, &Y| Spec.compare(&Entries[X as usize], &Entries[Y as usize]));
				assert!(Fast.windows(2).all(|w| Spec.compare(&Entries[w[0] as usize], &Entries[w[1] as usize]) != Ordering::Greater), "{Key:?} {Dir:?}");
				let Shown = |V: &[u32]| V.iter().map(|&I| Entries[I as usize].shown().to_string()).collect::<Vec<_>>();
				assert_eq!(Shown(&Fast), Shown(&Plain), "{Key:?} {Dir:?}");
			}
		}

	}

	#[test]
	fn large_name_sorts_keep_the_requested_order() {

		let Entries: Vec<Entry> = (0..25_000)
			.map(|I| e(&format!("item {I}"), if I < 100 { EntryKind::Dir } else { EntryKind::File }, 0, 0))
			.collect();
		for Dir in [SortDir::Asc, SortDir::Desc] {
			let Spec = SortSpec { dir: Dir, ..SortSpec::default() };
			let mut Indices: Vec<u32> = (0..Entries.len() as u32).collect();
			Spec.sort_indices(&Entries, &mut Indices);
			let Sorted = Indices.clone();
			Spec.sort_indices(&Entries, &mut Indices);
			assert_eq!(Indices, Sorted);
			Indices.reverse();
			Spec.sort_indices(&Entries, &mut Indices);
			assert!(Indices.windows(2).all(|w| Spec.compare(&Entries[w[0] as usize], &Entries[w[1] as usize]) != Ordering::Greater));
			assert_eq!(Indices, Sorted);
		}

	}

	#[test]
	fn signs_stand_before_digits_and_digits_before_letters() {

		let mut V = vec!["2_test.txt", "a.txt", "1_test.txt", "_test.txt", "~x", "[x]", "9"];
		V.sort_by(|A, b| natural_cmp(A, b));
		assert_eq!(V, vec!["[x]", "_test.txt", "~x", "1_test.txt", "2_test.txt", "9", "a.txt"]);
		let mut T = vec!["1_ç", "_ç", "ç"];
		T.sort_by(|A, b| natural_cmp(A, b));
		assert_eq!(T, vec!["_ç", "1_ç", "ç"]);
		assert_eq!(natural_cmp("a_1", "a1"), Ordering::Less);

	}

	fn e(Name: &str, Kind: EntryKind, Size: u64, Modified: i64) -> Entry {
		Entry::new(Name, Kind, Size, Modified, 0, 0)
	}

	fn order(Spec: &SortSpec, Then: &SortThen, Es: &[Entry]) -> Vec<String> {

		let mut Idx: Vec<u32> = (0..Es.len() as u32).collect();
		Spec.sort_indices_then(Then, Es, &mut Idx);
		Idx.iter().map(|&I| Es[I as usize].name.to_string()).collect()

	}

	fn then_of(List: &[(SortKey, SortDir)]) -> SortThen {
		SortThen::from_list(SortKey::Size, List)
	}

	#[test]
	fn two_keys_the_second_breaks_a_tie_of_the_first() {

		let Es = vec![
			e("c.txt", EntryKind::File, 5, 1),
			e("a.txt", EntryKind::File, 9, 1),
			e("b.txt", EntryKind::File, 5, 1),
			e("d.txt", EntryKind::File, 1, 1),
		];
		let Spec = SortSpec { key: SortKey::Size, ..SortSpec::default() };
		assert_eq!(order(&Spec, &then_of(&[(SortKey::Name, SortDir::Asc)]), &Es), ["d.txt", "b.txt", "c.txt", "a.txt"]);
		assert_eq!(order(&Spec, &then_of(&[(SortKey::Name, SortDir::Desc)]), &Es), ["d.txt", "c.txt", "b.txt", "a.txt"]);
		let Desc = SortSpec { dir: SortDir::Desc, ..Spec };
		assert_eq!(order(&Desc, &then_of(&[(SortKey::Name, SortDir::Asc)]), &Es), ["a.txt", "b.txt", "c.txt", "d.txt"]);

	}

	#[test]
	fn three_keys_go_in_order() {

		let mut Es = vec![
			e("a.png", EntryKind::File, 10, 5),
			e("b.png", EntryKind::File, 10, 2),
			e("c.png", EntryKind::File, 30, 9),
			e("d.doc", EntryKind::File, 1, 1),
		];
		let Spec = SortSpec { key: SortKey::Type, ..SortSpec::default() };
		let Then = SortThen::from_list(SortKey::Type, &[(SortKey::Size, SortDir::Desc), (SortKey::Modified, SortDir::Asc)]);
		assert_eq!(Then.len(), 2);
		assert_eq!(order(&Spec, &Then, &Es), ["d.doc", "c.png", "b.png", "a.png"]);
		let Then = SortThen::from_list(SortKey::Type, &[(SortKey::Size, SortDir::Desc), (SortKey::Modified, SortDir::Desc)]);
		assert_eq!(order(&Spec, &Then, &Es), ["d.doc", "c.png", "a.png", "b.png"]);
		Es.reverse();
		assert_eq!(order(&Spec, &Then, &Es), ["d.doc", "c.png", "a.png", "b.png"], "the input order does not matter");

	}

	#[test]
	fn entries_equal_in_every_key_are_ordered_by_name_each_time() {

		let Es = vec![e("b", EntryKind::File, 1, 1), e("a", EntryKind::File, 1, 1), e("c", EntryKind::File, 1, 1)];
		let Spec = SortSpec { key: SortKey::Size, dir: SortDir::Desc, ..SortSpec::default() };
		let Then = then_of(&[(SortKey::Modified, SortDir::Desc)]);
		assert_eq!(order(&Spec, &Then, &Es), ["a", "b", "c"]);
		let mut Rev = Es.clone();
		Rev.reverse();
		assert_eq!(order(&Spec, &Then, &Rev), ["a", "b", "c"]);

	}

	#[test]
	fn folders_stay_above_every_key() {

		let Es = vec![
			e("big.bin", EntryKind::File, 100, 1),
			e("zdir", EntryKind::Dir, 0, 1),
			e("adir", EntryKind::Dir, 0, 2),
			e("small.bin", EntryKind::File, 100, 1),
		];
		let Spec = SortSpec { key: SortKey::Size, dir: SortDir::Desc, ..SortSpec::default() };
		let Then = then_of(&[(SortKey::Modified, SortDir::Desc), (SortKey::Name, SortDir::Desc)]);
		assert_eq!(order(&Spec, &Then, &Es), ["adir", "zdir", "small.bin", "big.bin"]);
		let Files = SortSpec { dirs_first: false, files_first: true, ..Spec };
		assert_eq!(order(&Files, &Then, &Es), ["small.bin", "big.bin", "adir", "zdir"]);
		let Mixed = SortSpec { dirs_first: false, ..Spec };
		assert_eq!(order(&Mixed, &Then, &Es), ["small.bin", "big.bin", "adir", "zdir"]);

	}

	#[test]
	fn an_empty_chain_sorts_as_the_single_key_does() {

		let Es = vec![e("z", EntryKind::File, 3, 1), e("a", EntryKind::File, 3, 1), e("m", EntryKind::File, 1, 1)];
		let Spec = SortSpec { key: SortKey::Size, dir: SortDir::Desc, ..SortSpec::default() };
		let mut One: Vec<u32> = (0..3).collect();
		Spec.sort_indices(&Es, &mut One);
		let mut Chain: Vec<u32> = (0..3).collect();
		Spec.sort_indices_then(&SortThen::NONE, &Es, &mut Chain);
		assert_eq!(One, Chain);

	}

	#[test]
	fn a_big_folder_sorts_by_several_keys_in_the_same_order() {

		let Names = mixed_names(10_000usize + 4_096usize + 17, 0xc0ffee);
		let mut Entries: Vec<Entry> = Names
			.iter()
			.enumerate()
			.map(|(I, N)| {
				let Kind = if I % 11 == 0 { EntryKind::Dir } else { EntryKind::File };
				e(N, Kind, (I % 7) as u64, (I % 13) as i64)
			})
			.collect();
		Entries[4].label = Some("İndirilenler".into());
		let All: Vec<u32> = (0..Entries.len() as u32).collect();
		for (Key, Dir, List) in [
			(SortKey::Size, SortDir::Desc, &[(SortKey::Name, SortDir::Asc)][..]),
			(SortKey::Size, SortDir::Desc, &[(SortKey::Name, SortDir::Desc)][..]),
			(SortKey::Type, SortDir::Asc, &[(SortKey::Modified, SortDir::Desc), (SortKey::Name, SortDir::Desc)][..]),
			(SortKey::Modified, SortDir::Desc, &[(SortKey::Name, SortDir::Asc), (SortKey::Size, SortDir::Desc)][..]),
			(SortKey::Name, SortDir::Asc, &[(SortKey::Type, SortDir::Asc), (SortKey::Size, SortDir::Desc)][..]),
			(SortKey::Created, SortDir::Asc, &[(SortKey::Size, SortDir::Desc), (SortKey::Modified, SortDir::Desc)][..]),
			(SortKey::Sync, SortDir::Asc, &[(SortKey::Name, SortDir::Desc)][..]),
		] {
			let Spec = SortSpec { key: Key, dir: Dir, ..SortSpec::default() };
			let Then = SortThen::from_list(Key, List);
			assert_eq!(Then.len(), List.len(), "{Key:?} {List:?}");
			let mut Fast = All.clone();
			Spec.sort_indices_then(&Then, &Entries, &mut Fast);
			let mut Expected = All.clone();
			Expected.sort_by(|&X, &Y| {
				Spec.compare_then(&Then, &Entries[X as usize], &Entries[Y as usize])
					.then_with(|| X.cmp(&Y))
			});
			assert_eq!(Fast, Expected, "{Key:?} {Dir:?} {List:?}");
			assert!(
				Fast.windows(2).all(|w| Spec.compare_then(
					&Then,
					&Entries[w[0] as usize],
					&Entries[w[1] as usize]
				) != Ordering::Greater),
				"{Key:?} {Dir:?} {List:?}"
			);
		}

	}

	#[test]
	#[ignore]
	fn view_cost_multi_column_sort_of_100000_entries() {

		let Names = mixed_names(100_000, 0x5eed);
		let Entries: Vec<Entry> = Names
			.iter()
			.enumerate()
			.map(|(I, N)| {
				let Kind = if I % 19 == 0 { EntryKind::Dir } else { EntryKind::File };
				e(N, Kind, (I % 997) as u64, (I % 90_000) as i64)
			})
			.collect();
		let All: Vec<u32> = (0..Entries.len() as u32).collect();
		for (Label, Key, Dir, List) in [
			("size then name asc", SortKey::Size, SortDir::Desc, &[(SortKey::Name, SortDir::Asc)][..]),
			("size then name desc", SortKey::Size, SortDir::Desc, &[(SortKey::Name, SortDir::Desc)][..]),
			("type then modified then name", SortKey::Type, SortDir::Asc, &[(SortKey::Modified, SortDir::Desc), (SortKey::Name, SortDir::Desc)][..]),
			("modified then name then size", SortKey::Modified, SortDir::Desc, &[(SortKey::Name, SortDir::Asc), (SortKey::Size, SortDir::Desc)][..]),
		] {
			let Spec = SortSpec { key: Key, dir: Dir, ..SortSpec::default() };
			let Then = SortThen::from_list(Key, List);
			let mut Idx = All.clone();
			let T = std::time::Instant::now();
			Spec.sort_indices_then(&Then, &Entries, &mut Idx);
			println!("{Label}: {:?}", T.elapsed());
		}

	}

	#[test]
	fn shift_click_adds_flips_and_a_plain_click_goes_back_to_one() {

		let Spec = SortSpec::default();
		let (S, T) = Spec.shift_toggled(SortThen::NONE, SortKey::Size);
		assert_eq!(S, Spec);
		assert_eq!(T.to_list(), vec![(SortKey::Size, SortDir::Desc)]);
		assert_eq!(S.place_of(&T, SortKey::Name), Some((0, SortDir::Asc)));
		assert_eq!(S.place_of(&T, SortKey::Size), Some((1, SortDir::Desc)));
		assert_eq!(S.place_of(&T, SortKey::Type), None);
		let (S, T) = S.shift_toggled(T, SortKey::Type);
		assert_eq!(T.to_list(), vec![(SortKey::Size, SortDir::Desc), (SortKey::Type, SortDir::Asc)]);
		assert_eq!(S.place_of(&T, SortKey::Type), Some((2, SortDir::Asc)));
		let (S, T) = S.shift_toggled(T, SortKey::Size);
		assert_eq!(T.to_list(), vec![(SortKey::Size, SortDir::Asc), (SortKey::Type, SortDir::Asc)]);
		let (S, T) = S.shift_toggled(T, SortKey::Name);
		assert_eq!(S.dir, SortDir::Desc);
		assert_eq!(T.len(), 2);
		let (S, T) = S.shift_toggled(T, SortKey::Modified);
		assert_eq!(T.len(), 3);
		let (S, T) = S.shift_toggled(T, SortKey::Created);
		assert_eq!(T.len(), MAX_THEN);
		assert_eq!(T.to_list().last(), Some(&(SortKey::Created, SortDir::Desc)));
		assert_eq!(S.toggled(SortKey::Modified).key, SortKey::Modified);
		let (S, T) = SortSpec::default().shift_toggled(SortThen::NONE, SortKey::Tag);
		assert_eq!(S.key, SortKey::Tag);
		assert!(T.is_empty());

	}

	#[test]
	fn a_saved_chain_is_cleaned_when_read() {

		let List = [
			(SortKey::Name, SortDir::Desc),
			(SortKey::Tag, SortDir::Asc),
			(SortKey::Size, SortDir::Desc),
			(SortKey::Size, SortDir::Asc),
			(SortKey::Type, SortDir::Asc),
			(SortKey::Modified, SortDir::Asc),
			(SortKey::Created, SortDir::Asc),
		];
		let T = SortThen::from_list(SortKey::Name, &List);
		assert_eq!(T.to_list(), vec![(SortKey::Size, SortDir::Desc), (SortKey::Type, SortDir::Asc), (SortKey::Modified, SortDir::Asc)]);
		assert!(SortThen::default().is_empty());

	}

	#[test]
	fn folders_can_be_first_in_a_sort_by_name_only() {

		let (Dir, File) = (Entry::new("d", EntryKind::Dir, 0, 1, 1, 0), Entry::new("f", EntryKind::File, 5, 2, 2, 0));
		for Key in [SortKey::Name, SortKey::Path, SortKey::Modified, SortKey::Created, SortKey::Size, SortKey::Type, SortKey::Tag, SortKey::Sync] {
			let Spec = SortSpec { key: Key, ..SortSpec::default() };
			assert_eq!(Spec.folder_order_when(false, &Dir, &File), Some(Ordering::Less), "{Key:?}: off, as before");
			let Apart = matches!(Key, SortKey::Name | SortKey::Path);
			assert_eq!(Spec.folder_order_when(true, &Dir, &File), Apart.then_some(Ordering::Less), "{Key:?}: on");
		}

	}

	#[test]
	fn dirs_first_and_toggle() {

		let Es = vec![
			Entry::new("z.txt", EntryKind::File, 10, 5, 0, 0),
			Entry::new("adir", EntryKind::Dir, 0, 1, 0, 0),
			Entry::new("b.txt", EntryKind::File, 99, 9, 0, 0),
		];
		let mut Idx: Vec<u32> = (0..3).collect();
		SortSpec::default().sort_indices(&Es, &mut Idx);
		assert_eq!(Idx, vec![1, 2, 0]);
		let S = SortSpec::default().toggled(SortKey::Size);
		assert_eq!(S.dir, SortDir::Desc);
		S.sort_indices(&Es, &mut Idx);
		assert_eq!(Idx, vec![1, 2, 0]);
		let S = S.toggled(SortKey::Size);
		assert_eq!(S.dir, SortDir::Asc);

	}

	#[test]
	fn the_sort_menu_starts_a_date_newest_first() {

		let ByName = SortSpec::default();
		assert_eq!(ByName.with_key(SortKey::Modified).dir, SortDir::Desc);
		assert_eq!(ByName.with_key(SortKey::Created).dir, SortDir::Desc);
		assert_eq!(ByName.with_key(SortKey::Size).dir, SortDir::Desc);
		let Newest = ByName.with_key(SortKey::Modified);
		assert_eq!(Newest.with_key(SortKey::Type).dir, SortDir::Asc);
		let Oldest = SortSpec { dir: SortDir::Asc, ..Newest };
		assert_eq!(Oldest.with_key(SortKey::Modified), Oldest, "the same key: as it is");

	}

	#[test]
	fn an_apostrophe_keeps_its_word_together_in_title_case() {

		assert_eq!(title_with("Life's", true), "Life's");
		assert_eq!(title_with("Life’s", true), "Life’s", "the curly apostrophe too");
		assert_eq!(title_with("don't we're I'll they've he'd I'm", true), "Don't We're I'll They've He'd I'm");
		assert_eq!(title_with("O'Brien D'Angelo", true), "O'Brien D'Angelo");

	}

	#[test]
	fn a_short_ending_after_an_apostrophe_stays_lowercase() {

		assert_eq!(title_with("ma'am hawai'i rock'n'roll", true), "Ma'am Hawai'i Rock'n'Roll");
		assert_eq!(title_with("MA'AM HAWAI'I", true), "Ma'am Hawai'i", "any case of the source");
		assert_eq!(title_with("d'angelo o'brien l'oreal", true), "D'Angelo O'Brien L'Oreal");

	}
}
