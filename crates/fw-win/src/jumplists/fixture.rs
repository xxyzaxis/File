use std::io::{Cursor, Write};

use super::custom::{CategoryKind, RawCategory};
use super::destlist::{self, DestEntry};

#[derive(Clone, Default)]
pub struct L {
	pub target: Option<String>,
	pub args: Option<String>,
	pub working_dir: Option<String>,
	pub icon: Option<(String, i32)>,
	pub title: Option<String>,
	pub aumid: Option<String>,
	pub separator: bool,
}

fn utf16(S: &str) -> Vec<u8> {
	S.encode_utf16().flat_map(|U| U.to_le_bytes()).collect()
}

fn counted(S: &str) -> Vec<u8> {

	let mut V = (S.encode_utf16().count() as u16).to_le_bytes().to_vec();
	V.extend(utf16(S));
	V

}

fn property_block(Strings: &[(u128, u32, &str)], Bools: &[(u128, u32, bool)]) -> Vec<u8> {

	let mut Storages: Vec<u8> = Vec::new();
	let mut All: Vec<(u128, Vec<u8>)> = Vec::new();
	for (G, Pid, S) in Strings {
		let mut Val = Vec::new();
		Val.extend_from_slice(&Pid.to_le_bytes());
		Val.push(0);
		Val.extend_from_slice(&0x001Fu16.to_le_bytes());
		Val.extend_from_slice(&0u16.to_le_bytes());
		Val.extend_from_slice(&((S.encode_utf16().count() + 1) as u32).to_le_bytes());
		Val.extend(utf16(S));
		Val.extend_from_slice(&[0, 0]);
		Val.resize(Val.len() + (4 - (S.encode_utf16().count() * 2 + 2) % 4) % 4, 0);
		All.push((*G, Val));
	}
	for (G, Pid, B) in Bools {
		let mut Val = Vec::new();
		Val.extend_from_slice(&Pid.to_le_bytes());
		Val.push(0);
		Val.extend_from_slice(&0x000Bu16.to_le_bytes());
		Val.extend_from_slice(&0u16.to_le_bytes());
		Val.extend_from_slice(&(if *B { 0xFFFFu16 } else { 0 }).to_le_bytes());
		Val.extend_from_slice(&[0, 0]);
		All.push((*G, Val));
	}
	let mut Ids: Vec<u128> = Vec::new();
	for (G, _) in &All {
		if !Ids.contains(G) {
			Ids.push(*G);
		}
	}
	for G in Ids {
		let mut Body = Vec::new();
		for (Gg, V) in &All {
			if *Gg == G {
				Body.extend_from_slice(&((V.len() + 4) as u32).to_le_bytes());
				Body.extend_from_slice(V);
			}
		}
		Body.extend_from_slice(&0u32.to_le_bytes());
		let Total = 4 + 4 + 16 + Body.len();
		Storages.extend_from_slice(&(Total as u32).to_le_bytes());
		Storages.extend_from_slice(&0x5350_5331u32.to_le_bytes());
		Storages.extend_from_slice(&guid_bytes(G));
		Storages.extend(Body);
	}
	Storages.extend_from_slice(&0u32.to_le_bytes());
	let mut Block = Vec::new();
	Block.extend_from_slice(&((8 + Storages.len()) as u32).to_le_bytes());
	Block.extend_from_slice(&0xA000_0009u32.to_le_bytes());
	Block.extend(Storages);
	Block

}

fn guid_bytes(G: u128) -> [u8; 16] {

	let B = G.to_be_bytes();
	let mut O = [0u8; 16];
	O[0..4].copy_from_slice(&u32::from_be_bytes([B[0], B[1], B[2], B[3]]).to_le_bytes());
	O[4..6].copy_from_slice(&u16::from_be_bytes([B[4], B[5]]).to_le_bytes());
	O[6..8].copy_from_slice(&u16::from_be_bytes([B[6], B[7]]).to_le_bytes());
	O[8..16].copy_from_slice(&B[8..16]);
	O

}

fn id_list(Path: &str) -> Vec<u8> {

	let mut Items: Vec<Vec<u8>> = Vec::new();
	let mut Computer = vec![0x1F, 0x50];
	Computer.extend_from_slice(&guid_bytes(0x20D04FE0_3AEA_1069_A2D8_08002B30309D));
	Items.push(Computer);
	let mut Parts = Path.split('\\');
	let Drive = Parts.next().unwrap_or("C:");
	let mut D = vec![0x2F];
	D.extend_from_slice(Drive.as_bytes());
	D.push(b'\\');
	D.resize(1 + 22, 0);
	Items.push(D);
	let Comps: Vec<&str> = Parts.collect();
	for (I, c) in Comps.iter().enumerate() {
		let Last = I + 1 == Comps.len();
		let mut It = vec![if Last && c.contains('.') { 0x32 } else { 0x31 }, 0];
		It.extend_from_slice(&0u32.to_le_bytes());
		It.extend_from_slice(&0x5A21_5A21u32.to_le_bytes());
		It.extend_from_slice(&0x20u16.to_le_bytes());
		It.extend_from_slice(c.as_bytes());
		It.push(0);
		if (It.len() + 2) % 2 != 0 {
			It.push(0);
		}
		Items.push(It);
	}
	let mut Out = Vec::new();
	for It in Items {
		Out.extend_from_slice(&((It.len() + 2) as u16).to_le_bytes());
		Out.extend(It);
	}
	Out.extend_from_slice(&0u16.to_le_bytes());
	Out

}

pub fn lnk(l: &L) -> Vec<u8> {

	let mut Flags = 0u32;
	let mut Body: Vec<u8> = Vec::new();
	if let Some(T) = &l.target {
		Flags |= 1;
		let Ids = id_list(T);
		Body.extend_from_slice(&(Ids.len() as u16).to_le_bytes());
		Body.extend(Ids);
		Flags |= 1 << 1;
		let VolLabel = b"\0";
		let mut Vol = Vec::new();
		Vol.extend_from_slice(&((0x10 + VolLabel.len()) as u32).to_le_bytes());
		Vol.extend_from_slice(&3u32.to_le_bytes());
		Vol.extend_from_slice(&0x1234_5678u32.to_le_bytes());
		Vol.extend_from_slice(&0x10u32.to_le_bytes());
		Vol.extend_from_slice(VolLabel);
		let Path = [T.as_bytes(), &[0]].concat();
		let VolOff = 0x1Cu32;
		let PathOff = VolOff + Vol.len() as u32;
		let SuffixOff = PathOff + Path.len() as u32;
		let Size = SuffixOff + 1;
		let mut Info = Vec::new();
		Info.extend_from_slice(&Size.to_le_bytes());
		Info.extend_from_slice(&0x1Cu32.to_le_bytes());
		Info.extend_from_slice(&1u32.to_le_bytes());
		Info.extend_from_slice(&VolOff.to_le_bytes());
		Info.extend_from_slice(&PathOff.to_le_bytes());
		Info.extend_from_slice(&0u32.to_le_bytes());
		Info.extend_from_slice(&SuffixOff.to_le_bytes());
		Info.extend(Vol);
		Info.extend(Path);
		Info.push(0);
		Body.extend(Info);
	}
	if let Some(W) = &l.working_dir {
		Flags |= 1 << 4;
		Body.extend(counted(W));
	}
	if let Some(a) = &l.args {
		Flags |= 1 << 5;
		Body.extend(counted(a));
	}
	if let Some((F, _)) = &l.icon {
		Flags |= 1 << 6;
		Body.extend(counted(F));
	}
	Flags |= 1 << 7;
	let mut Strings: Vec<(u128, u32, &str)> = Vec::new();
	if let Some(T) = &l.title {
		Strings.push((0xF29F85E0_4FF9_1068_AB91_08002B27B3D9u128, 2, T));
	}
	if let Some(a) = &l.aumid {
		Strings.push((0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3u128, 5, a));
	}
	let Bools: Vec<(u128, u32, bool)> = if l.separator { vec![(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3u128, 6, true)] } else { vec![] };
	if !Strings.is_empty() || !Bools.is_empty() {
		Body.extend(property_block(&Strings, &Bools));
	}
	Body.extend_from_slice(&0u32.to_le_bytes());
	let mut V = Vec::new();
	V.extend_from_slice(&0x4Cu32.to_le_bytes());
	V.extend_from_slice(&super::custom::LINK_CLSID);
	V.extend_from_slice(&Flags.to_le_bytes());
	V.extend_from_slice(&0x20u32.to_le_bytes());
	V.extend_from_slice(&[0u8; 24]);
	V.extend_from_slice(&0u32.to_le_bytes());
	V.extend_from_slice(&l.icon.as_ref().map_or(0, |(_, I)| *I).to_le_bytes());
	V.extend_from_slice(&1u32.to_le_bytes());
	V.extend_from_slice(&[0u8; 12]);
	assert_eq!(V.len(), 0x4C);
	V.extend(Body);
	V

}

pub fn custom_file(Categories: &[(CategoryKind, Vec<L>)]) -> Vec<u8> {

	let Cats: Vec<RawCategory> = Categories.iter().map(|(K, Ls)| RawCategory { kind: K.clone(), links: Ls.iter().map(lnk).collect() }).collect();
	super::custom::build(&Cats)

}

pub fn automatic_file(Version: u32, Entries: &[(DestEntry, Option<L>)]) -> Vec<u8> {

	let mut Cf = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
	let Rows: Vec<DestEntry> = Entries.iter().map(|(E, _)| E.clone()).collect();
	Cf.create_stream("/DestList").unwrap().write_all(&destlist::build(Version, &Rows)).unwrap();
	for (E, l) in Entries {
		if let Some(l) = l {
			Cf.create_stream(format!("/{:x}", E.number)).unwrap().write_all(&lnk(l)).unwrap();
		}
	}
	Cf.flush().unwrap();
	Cf.into_inner().into_inner()

}
