use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;

pub const MAX_EDITS: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
	Same,
	Changed,
	Removed,
	Added,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
	pub kind: RowKind,
	pub left: Option<u32>,
	pub right: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineDiff {
	pub rows: Vec<Row>,
	pub hunks: Vec<usize>,
	pub removed: usize,
	pub added: usize,
	pub coarse: bool,
}

impl LineDiff {
	pub fn is_same(&self) -> bool {
		self.hunks.is_empty()
	}
}

pub fn split_lines(Text: &str) -> Vec<&str> {

	let mut Lines: Vec<&str> = Text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
	if Text.ends_with('\n') || Text.is_empty() {
		Lines.pop();
	}
	Lines

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
	Same(usize, usize),
	Removed(usize),
	Added(usize),
}

pub fn diff_lines<S: AsRef<str>>(A: &[S], B: &[S], Cancelled: &dyn Fn() -> bool) -> Option<LineDiff> {
	diff_lines_capped(A, B, MAX_EDITS, Cancelled)
}

fn diff_lines_capped<S: AsRef<str>>(A: &[S], B: &[S], MaxEdits: usize, Cancelled: &dyn Fn() -> bool) -> Option<LineDiff> {

	let mut Ids: HashMap<&str, u32> = HashMap::new();
	let AIds = number(&mut Ids, A.iter().map(AsRef::as_ref));
	let BIds = number(&mut Ids, B.iter().map(AsRef::as_ref));
	let (Edits, Coarse) = edit_script(&AIds, &BIds, MaxEdits, Cancelled)?;
	Some(rows_of(&Edits, Coarse))

}

fn number<'a>(Ids: &mut HashMap<&'a str, u32>, Lines: impl Iterator<Item = &'a str>) -> Vec<u32> {
	Lines
		.map(|l| {
			let Next = Ids.len() as u32;
			*Ids.entry(l).or_insert(Next)
		})
		.collect()
}

fn edit_script(A: &[u32], B: &[u32], MaxEdits: usize, Cancelled: &dyn Fn() -> bool) -> Option<(Vec<Edit>, bool)> {

	let Prefix = A.iter().zip(B).take_while(|(X, Y)| X == Y).count();
	let Suffix = A[Prefix..].iter().rev().zip(B[Prefix..].iter().rev()).take_while(|(X, Y)| X == Y).count();
	let (Ma, Mb) = (&A[Prefix..A.len() - Suffix], &B[Prefix..B.len() - Suffix]);
	let mut Edits: Vec<Edit> = (0..Prefix).map(|I| Edit::Same(I, I)).collect();
	let (Middle, Coarse) = match myers(Ma, Mb, MaxEdits, Cancelled)? {
		Some(M) => (M, false),
		None => ((0..Ma.len()).map(Edit::Removed).chain((0..Mb.len()).map(Edit::Added)).collect(), true),
	};
	Edits.extend(Middle.into_iter().map(|E| match E {
		Edit::Same(X, Y) => Edit::Same(X + Prefix, Y + Prefix),
		Edit::Removed(X) => Edit::Removed(X + Prefix),
		Edit::Added(Y) => Edit::Added(Y + Prefix),
	}));
	Edits.extend((0..Suffix).map(|I| Edit::Same(A.len() - Suffix + I, B.len() - Suffix + I)));
	Some((Edits, Coarse))

}

fn myers(A: &[u32], B: &[u32], MaxEdits: usize, Cancelled: &dyn Fn() -> bool) -> Option<Option<Vec<Edit>>> {

	let (n, M) = (A.len() as isize, B.len() as isize);
	if n == 0 || M == 0 {
		let E = (0..A.len()).map(Edit::Removed).chain((0..B.len()).map(Edit::Added)).collect();
		return Some(Some(E));
	}
	let Max = (n + M) as usize;
	let Limit = Max.min(MaxEdits);
	let Off = Max as isize + 1;
	let mut V = vec![0i32; 2 * Max + 3];
	let mut Trace: Vec<Vec<i32>> = Vec::new();
	for D in 0..=Limit as isize {
		if D % 64 == 0 && Cancelled() {
			return None;
		}
		Trace.push(V[(Off - D - 1) as usize..=(Off + D + 1) as usize].to_vec());
		let mut K = -D;
		while K <= D {
			let Down = K == -D || (K != D && V[(Off + K - 1) as usize] < V[(Off + K + 1) as usize]);
			let mut X = if Down { V[(Off + K + 1) as usize] as isize } else { V[(Off + K - 1) as usize] as isize + 1 };
			let mut Y = X - K;
			while X < n && Y < M && A[X as usize] == B[Y as usize] {
				X += 1;
				Y += 1;
			}
			V[(Off + K) as usize] = X as i32;
			if X >= n && Y >= M {
				return Some(Some(trace_back(&Trace, n, M)));
			}
			K += 2;
		}
	}
	Some(None)

}

fn trace_back(Trace: &[Vec<i32>], n: isize, M: isize) -> Vec<Edit> {

	let mut Out = Vec::new();
	let (mut X, mut Y) = (n, M);
	for (D, Row) in Trace.iter().enumerate().rev() {
		let D = D as isize;
		let At = |K: isize| Row[(K + D + 1) as usize] as isize;
		let K = X - Y;
		let PrevK = if K == -D || (K != D && At(K - 1) < At(K + 1)) { K + 1 } else { K - 1 };
		let PrevX = At(PrevK);
		let PrevY = PrevX - PrevK;
		while X > PrevX && Y > PrevY {
			Out.push(Edit::Same((X - 1) as usize, (Y - 1) as usize));
			X -= 1;
			Y -= 1;
		}
		if D > 0 {
			if X == PrevX {
				Out.push(Edit::Added((Y - 1) as usize));
			} else {
				Out.push(Edit::Removed((X - 1) as usize));
			}
		}
		X = PrevX;
		Y = PrevY;
	}
	Out.reverse();
	Out

}

fn rows_of(Edits: &[Edit], Coarse: bool) -> LineDiff {

	let mut D = LineDiff { coarse: Coarse, ..LineDiff::default() };
	let mut I = 0;
	while I < Edits.len() {
		if let Edit::Same(X, Y) = Edits[I] {
			D.rows.push(Row { kind: RowKind::Same, left: Some(X as u32), right: Some(Y as u32) });
			I += 1;
			continue;
		}
		let (mut Gone, mut Came) = (Vec::new(), Vec::new());
		while I < Edits.len() {
			match Edits[I] {
				Edit::Removed(X) => Gone.push(X as u32),
				Edit::Added(Y) => Came.push(Y as u32),
				Edit::Same(..) => break,
			}
			I += 1;
		}
		D.hunks.push(D.rows.len());
		D.removed += Gone.len();
		D.added += Came.len();
		for J in 0..Gone.len().max(Came.len()) {
			let (l, r) = (Gone.get(J).copied(), Came.get(J).copied());
			let Kind = match (l, r) {
				(Some(_), Some(_)) => RowKind::Changed,
				(Some(_), None) => RowKind::Removed,
				_ => RowKind::Added,
			};
			D.rows.push(Row { kind: Kind, left: l, right: r });
		}
	}
	D

}

pub fn changed_span(A: &str, B: &str) -> (Range<usize>, Range<usize>) {

	let Start: usize = A.chars().zip(B.chars()).take_while(|(X, Y)| X == Y).map(|(C, _)| C.len_utf8()).sum();
	let End: usize = A[Start..].chars().rev().zip(B[Start..].chars().rev()).take_while(|(X, Y)| X == Y).map(|(C, _)| C.len_utf8()).sum();
	(Start..A.len() - End, Start..B.len() - End)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
	Left,
	Right,
}

pub fn copy_block(Left: &str, Right: &str, D: &LineDiff, Block: usize, From: Side) -> Option<String> {

	let Start = *D.hunks.get(Block)?;
	let End = D.rows[Start..].iter().position(|Row| Row.kind == RowKind::Same).map_or(D.rows.len(), |I| Start + I);
	let Span = |Side: fn(&Row) -> Option<u32>, Before: usize| {
		let Lines: Vec<usize> = D.rows[Start..End].iter().filter_map(|Row| Side(Row).map(|X| X as usize)).collect();
		match (Lines.first(), Lines.last()) {
			(Some(A), Some(B)) => *A..*B + 1,
			_ => Before..Before,
		}
	};
	let Before = |Side: fn(&Row) -> Option<u32>| D.rows[..Start].iter().filter(|Row| Side(Row).is_some()).count();
	let (LeftSpan, RightSpan) = (Span(|Row| Row.left, Before(|Row| Row.left)), Span(|Row| Row.right, Before(|Row| Row.right)));
	let (TargetText, SourceText, TargetSpan, SourceSpan) = match From {
		Side::Left => (Right, Left, RightSpan, LeftSpan),
		Side::Right => (Left, Right, LeftSpan, RightSpan),
	};
	let Target = split_lines(TargetText);
	let Source = split_lines(SourceText);
	let mut Lines: Vec<&str> = Vec::with_capacity(Target.len() + SourceSpan.len());
	Lines.extend_from_slice(&Target[..TargetSpan.start]);
	Lines.extend_from_slice(&Source[SourceSpan]);
	Lines.extend_from_slice(&Target[TargetSpan.end..]);
	let Ending = line_ending(TargetText);
	let mut Out = Lines.join(Ending);
	let LastBreak = if TargetText.is_empty() { SourceText.ends_with('\n') } else { TargetText.ends_with('\n') };
	if LastBreak && !Lines.is_empty() {
		Out.push_str(Ending);
	}
	Some(Out)

}

fn line_ending(Text: &str) -> &'static str {
	match Text.find('\n') {
		Some(I) if I > 0 && Text.as_bytes()[I - 1] == b'\r' => "\r\n",
		_ => "\n",
	}
}

const CHUNK: usize = 64 * 1024;

fn cancelled_error() -> io::Error {
	io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

fn fill(r: &mut impl Read, Buf: &mut [u8]) -> io::Result<usize> {

	let mut n = 0;
	while n < Buf.len() {
		match r.read(&mut Buf[n..]) {
			Ok(0) => break,
			Ok(K) => n += K,
			Err(E) if E.kind() == io::ErrorKind::Interrupted => {}
			Err(E) => return Err(E),
		}
	}
	Ok(n)

}

fn scan(A: &mut impl Read, B: &mut impl Read, mut At: u64, mut Skipping: bool, Cancelled: &dyn Fn() -> bool) -> io::Result<Option<u64>> {

	let (mut Ba, mut Bb) = (vec![0u8; CHUNK], vec![0u8; CHUNK]);
	loop {
		if Cancelled() {
			return Err(cancelled_error());
		}
		let (Na, Nb) = (fill(A, &mut Ba)?, fill(B, &mut Bb)?);
		let n = Na.min(Nb);
		for I in 0..n {
			let Differ = Ba[I] != Bb[I];
			if Skipping {
				Skipping = Differ;
			} else if Differ {
				return Ok(Some(At + I as u64));
			}
		}
		if Na != Nb {
			return Ok((!Skipping).then_some(At + n as u64));
		}
		if Na < CHUNK {
			return Ok(None);
		}
		At += n as u64;
	}

}

pub fn first_difference(A: &mut impl Read, B: &mut impl Read, Cancelled: &dyn Fn() -> bool) -> io::Result<Option<u64>> {
	scan(A, B, 0, false, Cancelled)
}

pub fn next_difference(
	A: &mut (impl Read + Seek),
	B: &mut (impl Read + Seek),
	At: u64,
	Cancelled: &dyn Fn() -> bool,
) -> io::Result<Option<u64>> {

	A.seek(SeekFrom::Start(At))?;
	B.seek(SeekFrom::Start(At))?;
	scan(A, B, At, true, Cancelled)

}

#[cfg(test)]
mod tests {
	use std::io::Cursor;

	use super::*;

	fn never() -> bool {
		false
	}

	fn diff(A: &[&str], B: &[&str]) -> LineDiff {
		diff_lines(A, B, &never).unwrap()
	}

	fn check(A: &[&str], B: &[&str], D: &LineDiff) {

		let Left: Vec<u32> = D.rows.iter().filter_map(|r| r.left).collect();
		let Right: Vec<u32> = D.rows.iter().filter_map(|r| r.right).collect();
		assert_eq!(Left, (0..A.len() as u32).collect::<Vec<_>>());
		assert_eq!(Right, (0..B.len() as u32).collect::<Vec<_>>());
		for r in &D.rows {
			match r.kind {
				RowKind::Same => assert_eq!(A[r.left.unwrap() as usize], B[r.right.unwrap() as usize]),
				RowKind::Changed => assert!(r.left.is_some() && r.right.is_some()),
				RowKind::Removed => assert!(r.left.is_some() && r.right.is_none()),
				RowKind::Added => assert!(r.left.is_none() && r.right.is_some()),
			}
		}
		let Same = D.rows.iter().filter(|r| r.kind == RowKind::Same).count();
		assert_eq!(D.removed, A.len() - Same);
		assert_eq!(D.added, B.len() - Same);

	}

	fn kinds(D: &LineDiff) -> Vec<RowKind> {
		D.rows.iter().map(|r| r.kind).collect()
	}

	#[test]
	fn lines_ignore_the_line_ending_and_the_last_break() {

		assert_eq!(split_lines("a\r\nb\r\n"), ["a", "b"]);
		assert_eq!(split_lines("a\nb"), ["a", "b"]);
		assert_eq!(split_lines("a\n\nb\n"), ["a", "", "b"]);
		assert!(split_lines("").is_empty());
		assert_eq!(split_lines("\n"), [""]);

	}

	#[test]
	fn same_texts_have_no_change() {

		let A = ["x", "y", "z"];
		let D = diff(&A, &A);
		assert!(D.is_same());
		assert_eq!(kinds(&D), [RowKind::Same; 3]);
		assert!(diff(&[], &[]).rows.is_empty());

	}

	#[test]
	fn a_changed_line_faces_its_new_version() {

		let (A, B) = (["a", "b", "c"], ["a", "x", "c"]);
		let D = diff(&A, &B);
		check(&A, &B, &D);
		assert_eq!(kinds(&D), [RowKind::Same, RowKind::Changed, RowKind::Same]);
		assert_eq!(D.hunks, [1]);
		assert_eq!((D.removed, D.added), (1, 1));

	}

	#[test]
	fn unequal_blocks_pair_what_they_can() {

		let (A, B) = (["a", "b", "c", "d"], ["a", "x", "d"]);
		let D = diff(&A, &B);
		check(&A, &B, &D);
		assert_eq!(kinds(&D), [RowKind::Same, RowKind::Changed, RowKind::Removed, RowKind::Same]);
		let (A, B) = (["head", "tail"], ["head", "new 1", "new 2", "tail"]);
		let D = diff(&A, &B);
		check(&A, &B, &D);
		assert_eq!(kinds(&D), [RowKind::Same, RowKind::Added, RowKind::Added, RowKind::Same]);
		assert_eq!(D.hunks, [1]);

	}

	#[test]
	fn one_side_empty() {

		let D = diff(&[], &["a", "b"]);
		assert_eq!(kinds(&D), [RowKind::Added, RowKind::Added]);
		let D = diff(&["a"], &[]);
		assert_eq!(kinds(&D), [RowKind::Removed]);
		assert_eq!(D.hunks, [0]);

	}

	#[test]
	fn separate_changes_are_separate_hunks() {

		let A = ["1", "2", "3", "4", "5", "6", "7"];
		let B = ["1", "two", "3", "4", "5", "6", "7", "8"];
		let D = diff(&A, &B);
		check(&A, &B, &D);
		assert_eq!(D.hunks, [1, 7]);
		assert_eq!(D.rows[7].kind, RowKind::Added);

	}

	fn lcs(A: &[&str], B: &[&str]) -> usize {

		let mut T = vec![vec![0usize; B.len() + 1]; A.len() + 1];
		for I in (0..A.len()).rev() {
			for J in (0..B.len()).rev() {
				T[I][J] = if A[I] == B[J] { T[I + 1][J + 1] + 1 } else { T[I + 1][J].max(T[I][J + 1]) };
			}
		}
		T[0][0]

	}

	#[test]
	fn the_script_is_the_shortest_on_random_texts() {

		let mut S = 0x9E37_79B9_7F4A_7C15u64;
		let mut Next = || {
			S ^= S << 13;
			S ^= S >> 7;
			S ^= S << 17;
			S
		};
		let Words = ["a", "b", "c", "d", "e"];
		for _ in 0..300 {
			let La = (Next() % 12) as usize;
			let Lb = (Next() % 12) as usize;
			let A: Vec<&str> = (0..La).map(|_| Words[(Next() % 5) as usize]).collect();
			let B: Vec<&str> = (0..Lb).map(|_| Words[(Next() % 5) as usize]).collect();
			let D = diff(&A, &B);
			check(&A, &B, &D);
			let Same = D.rows.iter().filter(|r| r.kind == RowKind::Same).count();
			assert_eq!(Same, lcs(&A, &B), "{A:?} → {B:?}");
		}

	}

	#[test]
	fn too_many_edits_make_one_block() {

		let A: Vec<String> = (0..50).map(|I| format!("a{I}")).collect();
		let B: Vec<String> = (0..40).map(|I| format!("b{I}")).collect();
		let (mut A, mut B) = (A, B);
		A.insert(0, "same start".into());
		B.insert(0, "same start".into());
		A.push("same end".into());
		B.push("same end".into());
		let D = diff_lines_capped(&A, &B, 10, &never).unwrap();
		assert!(D.coarse);
		let (Ra, Rb): (Vec<&str>, Vec<&str>) = (A.iter().map(String::as_str).collect(), B.iter().map(String::as_str).collect());
		check(&Ra, &Rb, &D);
		assert_eq!(D.hunks, [1]);
		assert_eq!((D.removed, D.added), (50, 40));
		assert!(!diff_lines_capped(&A, &B, 1000, &never).unwrap().coarse);

	}

	#[test]
	fn cancelled_gives_nothing() {

		let A: Vec<String> = (0..100).map(|I| format!("a{I}")).collect();
		let B: Vec<String> = (0..100).map(|I| format!("b{I}")).collect();
		assert!(diff_lines(&A, &B, &|| true).is_none());

	}

	#[test]
	fn the_changed_middle_of_a_line() {

		let Span = |A: &'static str, B: &'static str| {
			let (X, Y) = changed_span(A, B);
			(&A[X], &B[Y])
		};
		assert_eq!(Span("let x = 1;", "let x = 42;"), ("1", "42"));
		assert_eq!(Span("abc", "abbc"), ("", "b"));
		assert_eq!(Span("same", "same"), ("", ""));
		assert_eq!(Span("çalışma ğ", "çalışma ş"), ("ğ", "ş"));
		assert_eq!(Span("", "new"), ("", "new"));
		assert_eq!(Span("aa", "aaa"), ("", "a"));

	}

	fn bytes_first(A: &[u8], B: &[u8]) -> Option<u64> {
		first_difference(&mut Cursor::new(A), &mut Cursor::new(B), &never).unwrap()
	}

	#[test]
	fn the_first_differing_byte() {

		assert_eq!(bytes_first(b"", b""), None);
		assert_eq!(bytes_first(b"abc", b"abc"), None);
		assert_eq!(bytes_first(b"abc", b"abd"), Some(2));
		assert_eq!(bytes_first(b"abc", b"abcdef"), Some(3), "one is the start of the other");
		assert_eq!(bytes_first(b"", b"x"), Some(0));
		let mut A = vec![7u8; CHUNK * 2 + 5];
		let B = A.clone();
		assert_eq!(bytes_first(&A, &B), None);
		A[CHUNK + 3] = 8;
		assert_eq!(bytes_first(&A, &B), Some(CHUNK as u64 + 3));
		assert_eq!(bytes_first(&vec![1u8; CHUNK], &vec![1u8; CHUNK + 1]), Some(CHUNK as u64));

	}

	#[test]
	fn the_next_difference_passes_the_current_run() {

		let A = b"aaXXaaaaYaa".to_vec();
		let B = b"aaYYaaaaZaa".to_vec();
		let Next = |At| next_difference(&mut Cursor::new(&A), &mut Cursor::new(&B), At, &never).unwrap();
		assert_eq!(bytes_first(&A, &B), Some(2));
		assert_eq!(Next(2), Some(8));
		assert_eq!(Next(8), None);
		let (A, B) = (b"abXd".to_vec(), b"abcdEFG".to_vec());
		let Next = |At| next_difference(&mut Cursor::new(&A), &mut Cursor::new(&B), At, &never).unwrap();
		assert_eq!(Next(2), Some(4));
		assert_eq!(Next(4), None);

	}

	#[test]
	fn a_cancelled_scan_says_so() {

		let E = first_difference(&mut Cursor::new(b"a"), &mut Cursor::new(b"b"), &|| true).unwrap_err();
		assert_eq!(E.kind(), io::ErrorKind::Interrupted);

	}

	fn copy(l: &str, r: &str, Block: usize, From: Side) -> Option<String> {
		copy_block(l, r, &diff(&split_lines(l), &split_lines(r)), Block, From)
	}

	#[test]
	fn a_block_copied_from_one_side_replaces_it_on_the_other() {

		assert_eq!(copy("one\ntwo\nthree\nfour\n", "one\n2\nthree\n4\n", 0, Side::Left).unwrap(), "one\ntwo\nthree\n4\n", "only the first block changes");
		assert_eq!(copy("one\ntwo\nthree\nfour\n", "one\n2\nthree\n4\n", 1, Side::Left).unwrap(), "one\n2\nthree\nfour\n");
		assert_eq!(copy("one\ntwo\nthree\nfour\n", "one\n2\nthree\n4\n", 0, Side::Right).unwrap(), "one\n2\nthree\nfour\n");
		assert_eq!(copy("one\ntwo\nthree\nfour\n", "one\n2\nthree\n4\n", 1, Side::Right).unwrap(), "one\ntwo\nthree\n4\n");

	}

	#[test]
	fn a_line_on_one_side_only_is_added_or_taken_away() {

		let (Left, Right) = ("a\nb\n", "a\nx\ny\nb\n");
		assert_eq!(copy(Left, Right, 0, Side::Right).unwrap(), "a\nx\ny\nb\n");
		assert_eq!(copy(Left, Right, 0, Side::Left).unwrap(), "a\nb\n");
		assert_eq!(copy(Right, Left, 0, Side::Left).unwrap(), "a\nx\ny\nb\n");
		assert_eq!(copy(Right, Left, 0, Side::Right).unwrap(), "a\nb\n");

	}

	#[test]
	fn the_changed_texts_own_line_ending_and_last_break_are_kept() {

		let (Left, Right) = ("a\nb\n", "a\r\nB\r\n");
		assert_eq!(copy(Left, Right, 0, Side::Left).unwrap(), "a\r\nb\r\n", "the right file's CRLF stays");
		assert_eq!(copy(Left, Right, 0, Side::Right).unwrap(), "a\nB\n");
		let (Left, Right) = ("a\nb", "a\nB");
		assert_eq!(copy(Left, Right, 0, Side::Left).unwrap(), "a\nb", "no last break in the target, none in the answer");
		assert_eq!(copy("x\n", "", 0, Side::Left).unwrap(), "x\n");

	}

	#[test]
	fn a_block_that_is_not_there_gives_nothing() {

		assert_eq!(copy("a\n", "a\n", 0, Side::Left), None, "the same texts have no block");
		assert_eq!(copy("one\ntwo\nthree\nfour\n", "one\n2\nthree\n4\n", 2, Side::Left), None);

	}

	#[test]
	fn copying_every_block_turns_one_text_into_the_other() {

		let mut Text = "one\n2\nthree\n4\n".to_string();
		for Block in (0..2).rev() {
			Text = copy("one\ntwo\nthree\nfour\n", &Text, Block, Side::Left).unwrap();
		}
		assert_eq!(Text, "one\ntwo\nthree\nfour\n");

	}
}
