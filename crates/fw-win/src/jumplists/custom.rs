#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CategoryKind {
	Named(String),
	Recent,
	Frequent,
	OtherKnown(u32),
	Tasks,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawCategory {
	pub kind: CategoryKind,
	pub links: Vec<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CustomFile {
	pub categories: Vec<RawCategory>,
	pub complete: bool,
}

pub const FOOTER: [u8; 4] = [0xAB, 0xFB, 0xBF, 0xBA];
pub const LINK_CLSID: [u8; 16] = [0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46];

fn entry_start_at(B: &[u8], At: usize) -> bool {
	B.get(At..At + 36).is_some_and(|W| W[..16] == LINK_CLSID && W[16..20] == [0x4C, 0, 0, 0] && W[20..36] == LINK_CLSID)
}

fn find_boundary(B: &[u8], From: usize, Last: bool) -> Option<usize> {
	(From..B.len().saturating_sub(3)).find(|&I| entry_start_at(B, I) || (Last && B[I..I + 4] == FOOTER && (I + 4 == B.len() || u32_at(B, I + 4).is_some_and(|T| T <= 2))))
}

fn u32_at(B: &[u8], At: usize) -> Option<u32> {
	Some(u32::from_le_bytes(B.get(At..At + 4)?.try_into().ok()?))
}

pub fn parse(B: &[u8]) -> CustomFile {

	let mut Out = CustomFile::default();
	let (Some(Version), Some(Count)) = (u32_at(B, 0), u32_at(B, 4)) else { return Out };
	if Version != 2 || B.len() < 12 {
		return Out;
	}
	let mut At = 12usize;
	for _ in 0..Count.min(256u32) {
		match category(B, At) {
			Some((Cat, Next)) => {
				Out.categories.push(Cat);
				At = Next;
			}
			None => return Out,
		}
	}
	Out.complete = Count <= 256u32;
	Out

}

fn category(B: &[u8], mut At: usize) -> Option<(RawCategory, usize)> {

	let Ty = u32_at(B, At)?;
	At += 4;
	let (Kind, Entries) = match Ty {
		0 => {
			let Chars = u16::from_le_bytes(B.get(At..At + 2)?.try_into().ok()?) as usize;
			At += 2;
			let Raw = B.get(At..At + Chars * 2)?;
			At += Chars * 2;
			let Name = super::destlist::utf16_le(Raw);
			let N = u32_at(B, At)?;
			At += 4;
			(CategoryKind::Named(Name), N)
		}
		1 => {
			let Id = u32_at(B, At)?;
			At += 4;
			(
				match Id {
					1 => CategoryKind::Frequent,
					2 => CategoryKind::Recent,
					Other => CategoryKind::OtherKnown(Other),
				},
				0,
			)
		}
		2 => {
			let N = u32_at(B, At)?;
			At += 4;
			(CategoryKind::Tasks, N)
		}
		_ => return None,
	};
	let mut Links = Vec::new();
	let N = Entries.min(4096);
	for K in 0..N {
		if B.get(At..At + 16)? != LINK_CLSID {
			return None;
		}
		let Start = At + 16;
		let End = find_boundary(B, Start + 0x4C, K + 1 == N)?;
		Links.push(B[Start..End].to_vec());
		At = End;
	}
	if B.get(At..At + 4)? != FOOTER {
		return None;
	}
	Some((RawCategory { kind: Kind, links: Links }, At + 4))

}

#[cfg(test)]
pub fn build(Categories: &[RawCategory]) -> Vec<u8> {

	let mut Out = Vec::new();
	Out.extend_from_slice(&2u32.to_le_bytes());
	Out.extend_from_slice(&(Categories.len() as u32).to_le_bytes());
	Out.extend_from_slice(&0u32.to_le_bytes());
	for C in Categories {
		match &C.kind {
			CategoryKind::Named(N) => {
				Out.extend_from_slice(&0u32.to_le_bytes());
				let U: Vec<u16> = N.encode_utf16().collect();
				Out.extend_from_slice(&(U.len() as u16).to_le_bytes());
				for X in U {
					Out.extend_from_slice(&X.to_le_bytes());
				}
				Out.extend_from_slice(&(C.links.len() as u32).to_le_bytes());
			}
			CategoryKind::Frequent | CategoryKind::Recent | CategoryKind::OtherKnown(_) => {
				Out.extend_from_slice(&1u32.to_le_bytes());
				let Id = match C.kind {
					CategoryKind::Frequent => 1,
					CategoryKind::Recent => 2,
					CategoryKind::OtherKnown(X) => X,
					_ => unreachable!(),
				};
				Out.extend_from_slice(&Id.to_le_bytes());
			}
			CategoryKind::Tasks => {
				Out.extend_from_slice(&2u32.to_le_bytes());
				Out.extend_from_slice(&(C.links.len() as u32).to_le_bytes());
			}
		}
		for L in &C.links {
			Out.extend_from_slice(&LINK_CLSID);
			Out.extend_from_slice(L);
		}
		Out.extend_from_slice(&FOOTER);
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	pub fn fake_link(Body: &[u8]) -> Vec<u8> {

		let mut V = vec![0x4C, 0, 0, 0];
		V.extend_from_slice(&LINK_CLSID);
		V.resize(0x4C, 0);
		V.extend_from_slice(Body);
		V

	}

	fn cats() -> Vec<RawCategory> {
		vec![
			RawCategory { kind: CategoryKind::Recent, links: vec![] },
			RawCategory { kind: CategoryKind::Named("Sık kullanılan klasörler".into()), links: vec![fake_link(b"one"), fake_link(b"two two")] },
			RawCategory { kind: CategoryKind::Frequent, links: vec![] },
			RawCategory { kind: CategoryKind::Tasks, links: vec![fake_link(b"new window"), fake_link(b""), fake_link(b"third")] },
		]
	}

	#[test]
	fn a_file_with_every_kind_of_category_round_trips() {

		let F = parse(&build(&cats()));
		assert!(F.complete);
		assert_eq!(F.categories, cats());

	}

	#[test]
	fn an_empty_tasks_file_and_a_known_only_file_are_whole() {

		let F = parse(&build(&[RawCategory { kind: CategoryKind::Tasks, links: vec![] }]));
		assert!(F.complete);
		assert_eq!(F.categories.len(), 1);
		let F = parse(&build(&[RawCategory { kind: CategoryKind::Recent, links: vec![] }, RawCategory { kind: CategoryKind::OtherKnown(7), links: vec![] }]));
		assert!(F.complete);
		assert_eq!(F.categories[1].kind, CategoryKind::OtherKnown(7));

	}

	#[test]
	fn a_link_does_not_end_where_its_own_size_field_says() {

		let F = parse(&build(&[RawCategory { kind: CategoryKind::Tasks, links: vec![fake_link(&[9; 300]), fake_link(b"x")] }]));
		assert_eq!(F.categories[0].links[0].len(), 0x4C + 300);
		assert_eq!(F.categories[0].links[1].len(), 0x4C + 1);

	}

	#[test]
	fn the_footer_bytes_inside_a_link_do_not_end_its_entry() {

		let mut WithFooter = b"title ".to_vec();
		WithFooter.extend_from_slice(&FOOTER);
		WithFooter.extend_from_slice(b" and more");
		let Cats = vec![
			RawCategory { kind: CategoryKind::Tasks, links: vec![fake_link(&WithFooter), fake_link(b"second"), fake_link(&WithFooter)] },
			RawCategory { kind: CategoryKind::Named("Own".into()), links: vec![fake_link(&WithFooter)] },
			RawCategory { kind: CategoryKind::Recent, links: vec![] },
		];
		let F = parse(&build(&Cats));
		assert!(F.complete);
		assert_eq!(F.categories, Cats);

	}

	#[test]
	fn more_categories_than_are_read_is_not_a_whole_file() {

		let Many: Vec<RawCategory> = (0..300).map(|_| RawCategory { kind: CategoryKind::Recent, links: vec![] }).collect();
		let F = parse(&build(&Many));
		assert_eq!(F.categories.len(), 256);
		assert!(!F.complete, "300 categories declared, 256 read");
		let Exactly: Vec<RawCategory> = (0..256).map(|_| RawCategory { kind: CategoryKind::Recent, links: vec![] }).collect();
		assert!(parse(&build(&Exactly)).complete);

	}

	#[test]
	fn foreign_empty_and_damaged_files_are_not_whole_and_never_panic() {

		assert_eq!(parse(&[]), CustomFile::default());
		assert_eq!(parse(&[0; 24]), CustomFile::default(), "version 0: the 24 zero bytes of an empty file");
		let Good = build(&cats());
		assert!(parse(&Good).complete);
		for N in 0..Good.len() {
			let F = parse(&Good[..N]);
			assert!(!F.complete, "cut at {N}");
		}
		let mut Bad = build(&cats());
		let Second = 12 + 4 + 4 + 4;
		Bad[Second..Second + 4].copy_from_slice(&9u32.to_le_bytes());
		let F = parse(&Bad);
		assert!(!F.complete);
		assert_eq!(F.categories.len(), 1);
		let mut Lie = build(&[RawCategory { kind: CategoryKind::Tasks, links: vec![fake_link(b"a")] }]);
		Lie[16..20].copy_from_slice(&5u32.to_le_bytes());
		assert!(!parse(&Lie).complete);

	}
}
