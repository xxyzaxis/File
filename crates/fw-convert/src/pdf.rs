use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Write as _;

use anyhow::{Context, bail, ensure};

use crate::doc::{Block, Document, Image, Span};

#[derive(Default)]
pub struct FontFiles {
	pub regular: Vec<u8>,
	pub bold: Option<Vec<u8>>,
	pub italic: Option<Vec<u8>>,
	pub bold_italic: Option<Vec<u8>>,
	pub mono: Option<Vec<u8>>,
	pub symbols: Option<Vec<u8>>,
	pub cjk: Vec<Vec<u8>>,
}

pub fn system_fonts() -> Option<FontFiles> {

	let mut Dirs: Vec<std::path::PathBuf> = Vec::new();
	for Var in ["WINDIR", "SystemRoot"] {
		if let Some(W) = std::env::var_os(Var) {
			Dirs.push(std::path::Path::new(&W).join("Fonts"));
		}
	}
	Dirs.extend(
		["C:/Windows/Fonts", "/Library/Fonts", "/System/Library/Fonts/Supplemental", "/usr/share/fonts/truetype/dejavu", "/usr/share/fonts/dejavu", "/usr/share/fonts/truetype/droid"].iter().map(std::path::PathBuf::from),
	);
	let Read = |Name: &str| -> Option<Vec<u8>> {
		Dirs.iter().find_map(|D| std::fs::read(D.join(Name)).ok()).filter(|b| is_truetype(b))
	};
	const FAMILIES: [[&str; 4]; 3] = [
		["segoeui.ttf", "segoeuib.ttf", "segoeuii.ttf", "segoeuiz.ttf"],
		["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"],
		["DejaVuSans.ttf", "DejaVuSans-Bold.ttf", "DejaVuSans-Oblique.ttf", "DejaVuSans-BoldOblique.ttf"],
	];
	for Fam in FAMILIES {
		if let Some(Regular) = Read(Fam[0]) {
			return Some(FontFiles {
				regular: Regular,
				bold: Read(Fam[1]),
				italic: Read(Fam[2]),
				bold_italic: Read(Fam[3]),
				mono: ["consola.ttf", "cour.ttf", "DejaVuSansMono.ttf"].iter().find_map(|N| Read(N)),
				symbols: ["seguisym.ttf", "DejaVuSans.ttf"].iter().find_map(|N| Read(N)),
				cjk: [&["msyh.ttc", "simsun.ttc", "msgothic.ttc", "DroidSansFallbackFull.ttf"][..], &["malgun.ttf"][..]]
					.iter()
					.filter_map(|Names| Names.iter().find_map(|N| Read(N)))
					.collect(),
			});
		}
	}
	None

}

fn is_truetype(b: &[u8]) -> bool {
	b.len() > 12 && (b[..4] == [0, 1, 0, 0] || &b[..4] == b"true" || &b[..4] == b"ttcf")
}

fn breaks_anywhere(Ch: char) -> bool {
	matches!(Ch as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFF60 | 0x20000..=0x3FFFF)
}

fn be16(D: &[u8], At: usize) -> Option<u16> {
	Some(u16::from_be_bytes([*D.get(At)?, *D.get(At + 1)?]))
}

fn be32(D: &[u8], At: usize) -> Option<u32> {
	Some(u32::from_be_bytes([*D.get(At)?, *D.get(At + 1)?, *D.get(At + 2)?, *D.get(At + 3)?]))
}

fn table_checksum(Data: &[u8]) -> u32 {

	let mut Sum = 0u32;
	for C in Data.chunks(4) {
		let mut W = [0u8; 4];
		W[..C.len()].copy_from_slice(C);
		Sum = Sum.wrapping_add(u32::from_be_bytes(W));
	}
	Sum

}

fn subset_truetype(Data: &[u8], Keep: &BTreeSet<u16>) -> Option<Vec<u8>> {

	let Dir = if Data.get(..4)? == b"ttcf" { be32(Data, 12)? as usize } else { 0 };
	let NumTables = be16(Data, Dir + 4)? as usize;
	let mut Tables: BTreeMap<[u8; 4], &[u8]> = BTreeMap::new();
	for i in 0..NumTables {
		let Rec = Dir + 12 + i * 16;
		let Tag: [u8; 4] = Data.get(Rec..Rec + 4)?.try_into().ok()?;
		let Off = be32(Data, Rec + 8)? as usize;
		let Len = be32(Data, Rec + 12)? as usize;
		Tables.insert(Tag, Data.get(Off..Off.checked_add(Len)?)?);
	}
	let Head = Tables.get(b"head")?;
	let Loca = Tables.get(b"loca")?;
	let Glyf = Tables.get(b"glyf")?;
	let Maxp = Tables.get(b"maxp")?;
	let NumGlyphs = be16(Maxp, 4)? as usize;
	let Long = be16(Head, 50)? != 0;
	let OffsetOf = |G: usize| -> Option<usize> { if Long { Some(be32(Loca, G * 4)? as usize) } else { Some(be16(Loca, G * 2)? as usize * 2) } };
	let Glyph = |G: usize| -> Option<&[u8]> {
		if G >= NumGlyphs {
			return None;
		}
		Glyf.get(OffsetOf(G)?..OffsetOf(G + 1)?)
	};
	let mut Wanted: BTreeSet<u16> = Keep.iter().copied().filter(|G| (*G as usize) < NumGlyphs).collect();
	Wanted.insert(0);
	let mut Queue: Vec<u16> = Wanted.iter().copied().collect();
	while let Some(G) = Queue.pop() {
		let Some(D) = Glyph(G as usize) else { continue };
		if D.len() < 10 || (be16(D, 0)? as i16) >= 0 {
			continue;
		}
		let mut At = 10;
		loop {
			let Flags = be16(D, At)?;
			let Part = be16(D, At + 2)?;
			if Wanted.insert(Part) {
				Queue.push(Part);
			}
			At += 4 + if Flags & 0x1 != 0 { 4 } else { 2 };
			At += if Flags & 0x8 != 0 {
				2
			} else if Flags & 0x40 != 0 {
				4
			} else if Flags & 0x80 != 0 {
				8
			} else {
				0
			};
			if Flags & 0x20 == 0 {
				break;
			}
		}
	}
	let mut NewGlyf: Vec<u8> = Vec::new();
	let mut NewLoca: Vec<u8> = Vec::with_capacity((NumGlyphs + 1) * 4);
	for G in 0..NumGlyphs {
		NewLoca.extend_from_slice(&(NewGlyf.len() as u32).to_be_bytes());
		if Wanted.contains(&(G as u16)) {
			if let Some(D) = Glyph(G) {
				NewGlyf.extend_from_slice(D);
				while NewGlyf.len() % 4 != 0 {
					NewGlyf.push(0);
				}
			}
		}
	}
	NewLoca.extend_from_slice(&(NewGlyf.len() as u32).to_be_bytes());
	let mut NewHead = Head.to_vec();
	NewHead.get_mut(8..12)?.copy_from_slice(&[0; 4]);
	NewHead.get_mut(50..52)?.copy_from_slice(&1i16.to_be_bytes());
	let mut OutTables: BTreeMap<[u8; 4], Vec<u8>> = BTreeMap::new();
	OutTables.insert(*b"glyf", NewGlyf);
	OutTables.insert(*b"loca", NewLoca);
	OutTables.insert(*b"head", NewHead);
	for Tag in [b"hhea", b"hmtx", b"maxp", b"cvt ", b"fpgm", b"prep"] {
		if let Some(T) = Tables.get(Tag) {
			OutTables.insert(*Tag, T.to_vec());
		}
	}
	let N = OutTables.len();
	let mut Pow = 1usize;
	let mut Log = 0u16;
	while Pow * 2 <= N {
		Pow *= 2;
		Log += 1;
	}
	let mut Out = Vec::new();
	Out.extend_from_slice(&[0, 1, 0, 0]);
	Out.extend_from_slice(&(N as u16).to_be_bytes());
	Out.extend_from_slice(&((Pow * 16) as u16).to_be_bytes());
	Out.extend_from_slice(&Log.to_be_bytes());
	Out.extend_from_slice(&((N * 16 - Pow * 16) as u16).to_be_bytes());
	let mut Offset = 12 + N * 16;
	let mut Body: Vec<u8> = Vec::new();
	let mut HeadAt = 0;
	for (Tag, T) in &OutTables {
		Out.extend_from_slice(Tag);
		Out.extend_from_slice(&table_checksum(T).to_be_bytes());
		Out.extend_from_slice(&(Offset as u32).to_be_bytes());
		Out.extend_from_slice(&(T.len() as u32).to_be_bytes());
		if Tag == b"head" {
			HeadAt = Offset;
		}
		Body.extend_from_slice(T);
		while Body.len() % 4 != 0 {
			Body.push(0);
		}
		Offset = 12 + N * 16 + Body.len();
	}
	Out.extend_from_slice(&Body);
	let Adjust = 0xB1B0_AFBAu32.wrapping_sub(table_checksum(&Out));
	Out.get_mut(HeadAt + 8..HeadAt + 12)?.copy_from_slice(&Adjust.to_be_bytes());
	Some(Out)

}

#[derive(Default)]
struct PdfFile {
	objs: Vec<Vec<u8>>,
}

impl PdfFile {
	fn alloc(&mut self) -> usize {

		self.objs.push(Vec::new());
		self.objs.len()

	}

	fn set(&mut self, Id: usize, Body: Vec<u8>) {
		self.objs[Id - 1] = Body;
	}

	fn add(&mut self, Body: Vec<u8>) -> usize {

		let Id = self.alloc();
		self.set(Id, Body);
		Id

	}

	fn stream(&mut self, Dict: &str, Data: &[u8], Filter: Option<&str>) -> anyhow::Result<usize> {

		let (Payload, F): (Vec<u8>, String) = match Filter {
			Some(F) => (Data.to_vec(), format!(" /Filter /{F}")),
			None => (deflate(Data)?, " /Filter /FlateDecode".to_string()),
		};
		let mut Body = format!("<< /Length {}{F} {Dict} >>\nstream\n", Payload.len()).into_bytes();
		Body.extend_from_slice(&Payload);
		Body.extend_from_slice(b"\nendstream");
		Ok(self.add(Body))

	}

	fn finish(self, Root: usize, Info: usize) -> Vec<u8> {

		let mut Out = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
		let mut Offsets = Vec::with_capacity(self.objs.len());
		for (i, O) in self.objs.iter().enumerate() {
			Offsets.push(Out.len());
			Out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
			Out.extend_from_slice(O);
			Out.extend_from_slice(b"\nendobj\n");
		}
		let Xref = Out.len();
		Out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", self.objs.len() + 1).as_bytes());
		for O in Offsets {
			Out.extend_from_slice(format!("{O:010} 00000 n \n").as_bytes());
		}
		Out.extend_from_slice(format!("trailer\n<< /Size {} /Root {Root} 0 R /Info {Info} 0 R >>\nstartxref\n{Xref}\n%%EOF\n", self.objs.len() + 1).as_bytes());
		Out

	}
}

fn deflate(Data: &[u8]) -> anyhow::Result<Vec<u8>> {

	let mut E = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
	E.write_all(Data)?;
	Ok(E.finish()?)

}

fn pdf_text(S: &str) -> String {

	let mut Out = String::from("<FEFF");
	for U in S.encode_utf16() {
		let _ = write!(Out, "{U:04X}");
	}
	Out.push('>');
	Out

}

fn pdf_ascii(S: &str) -> String {

	let mut Out = String::from("(");
	for b in S.bytes() {
		match b {
			b'(' | b')' | b'\\' => {
				Out.push('\\');
				Out.push(b as char);
			}
			0x21..=0x7E | b' ' => Out.push(b as char),
			_ => {
				let _ = write!(Out, "%{b:02X}");
			}
		}
	}
	Out.push(')');
	Out

}

fn n(V: f32) -> String {

	let S = format!("{V:.2}");
	let S = S.trim_end_matches('0').trim_end_matches('.');
	if S.is_empty() || S == "-" || S == "-0" { "0".to_string() } else { S.to_string() }

}

const MAX_PAGES: usize = 5000;

const R: usize = 0;
const B: usize = 1;
const I: usize = 2;

struct Slot<'a> {
	face: ttf_parser::Face<'a>,
	data: &'a [u8],
	upem: f32,
	asc: f32,
	desc: f32,
	used: BTreeMap<u16, char>,
}

impl Slot<'_> {
	fn adv(&self, Gid: u16) -> f32 {
		self.face.glyph_hor_advance(ttf_parser::GlyphId(Gid)).map_or(self.upem * 0.5, f32::from) / self.upem
	}
}

#[derive(Clone)]
struct Seg {
	slot: usize,
	size: f32,
	gids: Vec<u16>,
	width: f32,
	color: [f32; 3],
	link: Option<usize>,
}

enum Tok {
	Word(Vec<Seg>, f32),
	Space(f32),
	Break(f32),
}

struct Line {
	segs: Vec<(f32, Seg)>,
	max_size: f32,
}

#[derive(Clone, Copy)]
struct Look {
	size: f32,
	bold: bool,
	color: [f32; 3],
	mono: bool,
}

const BLACK: [f32; 3] = [0.08, 0.08, 0.08];
const LINK: [f32; 3] = [0.03, 0.4, 0.75];
const GREY: [f32; 3] = [0.35, 0.35, 0.35];

#[derive(Default)]
struct PageBuf {
	ops: String,
	annots: Vec<([f32; 4], usize)>,
	fonts: BTreeSet<usize>,
	images: BTreeSet<usize>,
}

struct Gen<'a> {
	pw: f32,
	ph: f32,
	slots: Vec<Option<Slot<'a>>>,
	pages: Vec<PageBuf>,
	y: f32,
	links: Vec<String>,
	images: Vec<Image>,
	missing: usize,
	rtl: bool,
	too_long: bool,
}

impl<'a> Gen<'a> {
	fn new(Fonts: &'a FontFiles, Landscape: bool) -> anyhow::Result<Gen<'a>> {

		let Load = |D: &'a [u8]| -> Option<Slot<'a>> {
			let Face = ttf_parser::Face::parse(D, 0).ok()?;
			let Upem = Face.units_per_em() as f32;
			if Upem <= 0.0 || Face.tables().glyf.is_none() {
				return None;
			}
			Some(Slot { upem: Upem, asc: Face.ascender() as f32 / Upem, desc: -(Face.descender() as f32) / Upem, face: Face, data: D, used: BTreeMap::new() })
		};
		let mut Slots = vec![
			Load(&Fonts.regular),
			Fonts.bold.as_deref().and_then(Load),
			Fonts.italic.as_deref().and_then(Load),
			Fonts.bold_italic.as_deref().and_then(Load),
			Fonts.mono.as_deref().and_then(Load),
			Fonts.symbols.as_deref().and_then(Load),
		];
		Slots.extend(Fonts.cjk.iter().map(|D| Load(D)));
		ensure!(Slots[R].is_some(), "the regular font could not be read");
		let (Pw, Ph) = if Landscape { (841.89f32, 595.28f32) } else { (595.28f32, 841.89f32) };
		let mut G = Gen { pw: Pw, ph: Ph, slots: Slots, pages: Vec::new(), y: 62.0f32, links: Vec::new(), images: Vec::new(), missing: 0, rtl: false, too_long: false };
		G.pages.push(PageBuf::default());
		Ok(G)

	}

	fn style_slot(&self, Bold: bool, Italic: bool, Mono: bool) -> usize {

		let Want = if Mono { 4usize } else { [R, B, I, 3usize][usize::from(Bold) + 2 * usize::from(Italic)] };
		if self.slots[Want].is_some() { Want } else { R }

	}

	fn glyph(&mut self, Slot: usize, Ch: char) -> (usize, u16) {

		if (0x590..=0x8FF).contains(&(Ch as u32)) || (0xFB1D..=0xFDFF).contains(&(Ch as u32)) || (0xFE70..=0xFEFF).contains(&(Ch as u32)) {
			self.rtl = true;
		}
		for S in [Slot, R, 5usize, 4usize].into_iter().chain(5usize + 1..self.slots.len()) {
			if let Some(Sl) = &mut self.slots[S] {
				if let Some(G) = Sl.face.glyph_index(Ch) {
					Sl.used.entry(G.0).or_insert(Ch);
					return (S, G.0);
				}
			}
		}
		self.missing += 1;
		(Slot, 0)

	}

	fn space_width(&self, Slot: usize, Size: f32) -> f32 {

		let Sl = self.slots[Slot].as_ref().unwrap();
		Sl.face.glyph_index(' ').map_or(0.3, |G| Sl.adv(G.0)) * Size

	}

	fn tokens(&mut self, Spans: &[Span], Look: Look) -> Vec<Tok> {

		let mut Toks: Vec<Tok> = Vec::new();
		let mut Word: Vec<Seg> = Vec::new();
		let Flush = |G: &Self, Word: &mut Vec<Seg>, Toks: &mut Vec<Tok>| {
			if !Word.is_empty() {
				let W = Word.iter().map(|S| S.width).sum();
				Toks.push(Tok::Word(std::mem::take(Word), W));
			}
			let _ = G;
		};
		for span in Spans {
			if span.text == "\n" {
				Flush(self, &mut Word, &mut Toks);
				Toks.push(Tok::Break(Look.size));
				continue;
			}
			let Mono = Look.mono || span.code;
			let Size = if span.code && !Look.mono { Look.size * 0.92 } else { Look.size };
			let Slot = self.style_slot(Look.bold || span.bold, span.italic, Mono);
			let Color = if span.link.is_some() { LINK } else { Look.color };
			let Link = span.link.as_ref().map(|U| {
				self.links.push(U.clone());
				self.links.len() - 1
			});
			for Ch in span.text.chars() {
				match Ch {
					'\u{ad}' | '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}' | '\r' => continue,
					'\n' => {
						Flush(self, &mut Word, &mut Toks);
						Toks.push(Tok::Break(Size));
						continue;
					}
					C if C.is_whitespace() && C != '\u{a0}' => {
						Flush(self, &mut Word, &mut Toks);
						if !matches!(Toks.last(), Some(Tok::Space(_))) {
							Toks.push(Tok::Space(self.space_width(Slot, Size)));
						}
						continue;
					}
					C if C.is_control() => continue,
					_ => {}
				}
				if breaks_anywhere(Ch) {
					Flush(self, &mut Word, &mut Toks);
				}
				let Ch = if Ch == '\u{a0}' { ' ' } else { Ch };
				let (S, Gid) = self.glyph(Slot, Ch);
				let W = self.slots[S].as_ref().unwrap().adv(Gid) * Size;
				match Word.last_mut() {
					Some(Last) if Last.slot == S && Last.size == Size && Last.link == Link && Last.color == Color => {
						Last.gids.push(Gid);
						Last.width += W;
					}
					_ => Word.push(Seg { slot: S, size: Size, gids: vec![Gid], width: W, color: Color, link: Link }),
				}
				if breaks_anywhere(Ch) {
					Flush(self, &mut Word, &mut Toks);
				}
			}
		}
		Flush(self, &mut Word, &mut Toks);
		Toks

	}

	fn wrap(&self, Toks: &[Tok], Width: f32, BaseSize: f32) -> Vec<Line> {

		let mut Lines: Vec<Line> = Vec::new();
		let mut Cur = Line { segs: Vec::new(), max_size: 0.0 };
		let mut CurW = 0.0f32;
		let mut Space = 0.0f32;
		let Finish = |Cur: &mut Line, Lines: &mut Vec<Line>, CurW: &mut f32, Size: f32| {
			let mut L = std::mem::replace(Cur, Line { segs: Vec::new(), max_size: 0.0 });
			if L.max_size == 0.0 {
				L.max_size = Size;
			}
			Lines.push(L);
			*CurW = 0.0;
		};
		for T in Toks {
			match T {
				Tok::Space(W) => {
					if CurW > 0.0 {
						Space = *W;
					}
				}
				Tok::Break(Size) => {
					Finish(&mut Cur, &mut Lines, &mut CurW, *Size);
					Space = 0.0;
				}
				Tok::Word(Segs, W) => {
					let Fits = CurW + Space + W <= Width + 0.01;
					if !Fits && CurW > 0.0 {
						Finish(&mut Cur, &mut Lines, &mut CurW, BaseSize);
						Space = 0.0;
					}
					let mut X = if CurW > 0.0 { CurW + Space } else { 0.0 };
					if X + W > Width + 0.01 {
						for Seg in Segs {
							let Sl = self.slots[Seg.slot].as_ref().unwrap();
							let mut Part = Seg { gids: Vec::new(), width: 0.0, ..Seg.clone() };
							for &G in &Seg.gids {
								let Gw = Sl.adv(G) * Seg.size;
								if X + Part.width + Gw > Width + 0.01 && (!Part.gids.is_empty() || X > 0.0) {
									if !Part.gids.is_empty() {
										Cur.max_size = Cur.max_size.max(Part.size);
										Cur.segs.push((X, std::mem::replace(&mut Part, Seg { gids: Vec::new(), width: 0.0, ..Seg.clone() })));
									}
									Finish(&mut Cur, &mut Lines, &mut CurW, BaseSize);
									X = 0.0;
								}
								Part.gids.push(G);
								Part.width += Gw;
							}
							if !Part.gids.is_empty() {
								Cur.max_size = Cur.max_size.max(Part.size);
								let Pw = Part.width;
								Cur.segs.push((X, Part));
								X += Pw;
							}
						}
						CurW = X;
					} else {
						for Seg in Segs {
							Cur.max_size = Cur.max_size.max(Seg.size);
							let Sw = Seg.width;
							Cur.segs.push((X, Seg.clone()));
							X += Sw;
						}
						CurW = X;
					}
					Space = 0.0;
				}
			}
		}
		if CurW > 0.0 || !Cur.segs.is_empty() || Lines.is_empty() {
			Finish(&mut Cur, &mut Lines, &mut CurW, BaseSize);
		}
		Lines

	}

	fn new_page(&mut self) {

		if self.pages.len() >= MAX_PAGES {
			self.too_long = true;
			return;
		}
		self.pages.push(PageBuf::default());
		self.y = 62.0f32;

	}

	fn bottom(&self) -> f32 {
		self.ph - 68.0f32
	}

	fn ensure(&mut self, H: f32) {
		if self.y + H > self.bottom() + 0.01 && self.y > 62.0f32 + 0.5 {
			self.new_page();
		}
	}

	fn page(&mut self) -> &mut PageBuf {
		self.pages.last_mut().unwrap()
	}

	fn rect(&mut self, X: f32, Top: f32, W: f32, H: f32, Color: [f32; 3]) {

		let Ops = format!("{} {} {} rg {} {} {} {} re f\n", n(Color[0]), n(Color[1]), n(Color[2]), n(X), n(self.ph - Top - H), n(W), n(H));
		self.page().ops.push_str(&Ops);

	}

	fn bars_rect(&mut self, Top: f32, H: f32, Bars: &[f32]) {
		for &Bx in Bars {
			self.rect(Bx, Top, 2.5, H, [0.75, 0.75, 0.75]);
		}
	}

	fn gap(&mut self, H: f32, Bars: &[f32]) {

		if self.y <= 62.0f32 + 0.5 {
			return;
		}
		if self.y + H > self.bottom() {
			self.y = self.bottom();
			return;
		}
		let Top = self.y;
		self.bars_rect(Top, H, Bars);
		self.y += H;

	}

	fn line_box(&mut self, H: f32, Bars: &[f32]) -> f32 {

		self.ensure(H);
		let Top = self.y;
		self.bars_rect(Top, H, Bars);
		self.y += H;
		Top

	}

	fn baseline(&self, Top: f32, Lh: f32, Size: f32) -> f32 {

		let Sl = self.slots[R].as_ref().unwrap();
		let Content = (Sl.asc + Sl.desc) * Size;
		Top + (Lh - Content) / 2.0 + Sl.asc * Size

	}

	fn draw_line(&mut self, Line: &Line, X: f32, Top: f32, Lh: f32) {

		let Baseline = self.baseline(Top, Lh, Line.max_size);
		for (Dx, Seg) in &Line.segs {
			let Hex: String = Seg.gids.iter().map(|G| format!("{G:04X}")).collect();
			let Sx = X + Dx;
			let Sl = self.slots[Seg.slot].as_ref().unwrap();
			let (Asc, Desc) = (Sl.asc * Seg.size, Sl.desc * Seg.size);
			let Ops = format!("BT /F{} {} Tf {} {} {} rg 1 0 0 1 {} {} Tm <{Hex}> Tj ET\n", Seg.slot, n(Seg.size), n(Seg.color[0]), n(Seg.color[1]), n(Seg.color[2]), n(Sx), n(self.ph - Baseline));
			let Ph = self.ph;
			let Page = self.page();
			Page.ops.push_str(&Ops);
			Page.fonts.insert(Seg.slot);
			if let Some(Link) = Seg.link {
				Page.annots.push(([Sx, Ph - Baseline - Desc, Sx + Seg.width, Ph - Baseline + Asc], Link));
				self.rect(Sx, Baseline + 1.2, Seg.width, 0.6, Seg.color);
			}
		}

	}

	fn place(&mut self, Lines: &[Line], X: f32, Bars: &[f32], LhFactor: f32, BaseSize: f32, Marker: Option<(&Line, f32)>) {

		if Lines.len() >= 2 {
			let Lh = Lines[0].max_size.max(BaseSize) * LhFactor;
			self.ensure(Lh * 2.0);
		}
		for (i, Line) in Lines.iter().enumerate() {
			let Lh = Line.max_size.max(BaseSize) * LhFactor;
			let Top = self.line_box(Lh, Bars);
			if i == 0 {
				if let Some((M, Mx)) = Marker {
					self.draw_line(M, Mx, Top, Lh);
				}
			}
			self.draw_line(Line, X, Top, Lh);
		}

	}

	fn blocks(&mut self, Blocks: &[Block], X: f32, W: f32, Bars: &[f32], Color: [f32; 3], Tight: bool) {
		for (i, b) in Blocks.iter().enumerate() {
			if self.too_long {
				return;
			}
			let Last = i + 1 == Blocks.len();
			self.block(b, X, W, Bars, Color, Tight && Last);
		}
	}

	fn block(&mut self, b: &Block, X: f32, W: f32, Bars: &[f32], Color: [f32; 3], Tight: bool) {

		let GapAfter = if Tight { 2.0 } else { 7.0 };
		match b {
			Block::Heading(Level, Spans) => {
				let Size = [22.0, 18.0, 15.0, 13.0, 12.0, 11.0][(*Level).clamp(1, 6) as usize - 1];
				let Look = Look { size: Size, bold: true, color: BLACK, mono: false };
				let Toks = self.tokens(Spans, Look);
				let Lines = self.wrap(&Toks, W, Size);
				self.gap(Size * 0.8, Bars);
				self.ensure(Size * 1.3 * 3.0);
				self.place(&Lines, X, Bars, 1.3, Size, None);
				self.gap(5.0, Bars);
			}
			Block::Para(Spans) => {
				let Look = Look { size: 11.0, bold: false, color: Color, mono: false };
				let Toks = self.tokens(Spans, Look);
				let Lines = self.wrap(&Toks, W, 11.0);
				self.place(&Lines, X, Bars, 1.38, 11.0, None);
				self.gap(GapAfter, Bars);
			}
			Block::Code(Code) => {
				let Look = Look { size: 9.5, bold: false, color: BLACK, mono: true };
				let Pad = 6.0;
				let Spans: Vec<Span> = Code.split('\n').enumerate().flat_map(|(i, L)| if i == 0 { vec![Span::plain(L)] } else { vec![Span::line_break(), Span::plain(L)] }).collect();
				let Toks = self.code_tokens(&Spans, Look);
				let Lines = self.wrap_code(&Toks, W - 2.0 * Pad);
				let Lh = 9.5 * 1.32;
				self.ensure(Lh * 3.0 + 8.0);
				let Top = self.y;
				self.rect(X, Top, W, 4.0, [0.95, 0.95, 0.95]);
				self.bars_rect(Top, 4.0, Bars);
				self.y += 4.0;
				for Line in &Lines {
					self.ensure(Lh);
					let T = self.y;
					self.rect(X, T, W, Lh, [0.95, 0.95, 0.95]);
					self.bars_rect(T, Lh, Bars);
					self.y += Lh;
					self.draw_line(Line, X + Pad, T, Lh);
				}
				self.ensure(4.0);
				let T = self.y;
				self.rect(X, T, W, 4.0, [0.95, 0.95, 0.95]);
				self.bars_rect(T, 4.0, Bars);
				self.y += 4.0;
				self.gap(GapAfter + 1.0, Bars);
			}
			Block::Quote(Inner) => {
				let mut Nb = Bars.to_vec();
				Nb.push(X + 2.0);
				self.blocks(Inner, X + 14.0, W - 14.0, &Nb, GREY, false);
			}
			Block::Rule => {
				self.gap(4.0, Bars);
				let T = self.line_box(1.0, Bars);
				self.rect(X, T, W, 0.8, [0.7, 0.7, 0.7]);
				self.gap(8.0, Bars);
			}
			Block::Image(Img) => self.image(Img, X, W, Bars),
			Block::Table { rows: Rows, header: Header } => self.table(Rows, *Header, X, W, Bars),
			Block::List { ordered: Ordered, start: Start, items: Items } => {
				for (NItem, Item) in Items.iter().enumerate() {
					let DepthMarker = if *Ordered { format!("{}.", *Start as usize + NItem) } else { ["\u{2022}", "\u{25E6}", "\u{25AA}"][Bars.len() % 3].to_string() };
					let Look = Look { size: 11.0, bold: false, color: Color, mono: false };
					let Mt = self.tokens(&[Span::plain(DepthMarker)], Look);
					let Mlines = self.wrap(&Mt, 200.0, 11.0);
					let Mw = Mlines.first().and_then(|L| L.segs.last().map(|(Dx, S)| Dx + S.width)).unwrap_or(8.0);
					let Indent = (Mw + 7.0).max(19.0);
					let Tx = X + Indent;
					let LastItem = NItem + 1 == Items.len();
					match Item.first() {
						Some(Block::Para(Spans)) => {
							let Toks = self.tokens(Spans, Look);
							let Lines = self.wrap(&Toks, W - Indent, 11.0);
							self.place(&Lines, Tx, Bars, 1.38, 11.0, Mlines.first().map(|M| (M, X + Indent - 6.0 - Mw)));
							self.gap(2.5, Bars);
							self.blocks(&Item[1..], Tx, W - Indent, Bars, Color, true);
						}
						_ => {
							self.place(&[], Tx, Bars, 1.38, 11.0, None);
							let Top = self.line_box(11.0 * 1.38, Bars);
							if let Some(M) = Mlines.first() {
								self.draw_line(M, X + Indent - 6.0 - Mw, Top, 11.0 * 1.38);
							}
							self.blocks(Item, Tx, W - Indent, Bars, Color, true);
						}
					}
					if LastItem {
						self.gap(GapAfter, Bars);
					}
				}
			}
		}

	}

	fn code_tokens(&mut self, Spans: &[Span], Look: Look) -> Vec<Tok> {

		let mut Toks = Vec::new();
		for span in Spans {
			if span.text == "\n" {
				Toks.push(Tok::Break(Look.size));
				continue;
			}
			let Slot = self.style_slot(false, false, true);
			let mut Cur: Vec<Seg> = Vec::new();
			for Ch in span.text.chars() {
				if Ch.is_control() || matches!(Ch, '\u{200b}' | '\u{feff}' | '\u{ad}') {
					continue;
				}
				let (S, Gid) = self.glyph(Slot, Ch);
				let W = self.slots[S].as_ref().unwrap().adv(Gid) * Look.size;
				match Cur.last_mut() {
					Some(L) if L.slot == S => {
						L.gids.push(Gid);
						L.width += W;
					}
					_ => Cur.push(Seg { slot: S, size: Look.size, gids: vec![Gid], width: W, color: Look.color, link: None }),
				}
			}
			if !Cur.is_empty() {
				let W = Cur.iter().map(|S| S.width).sum();
				Toks.push(Tok::Word(Cur, W));
			}
		}
		Toks

	}

	fn wrap_code(&self, Toks: &[Tok], Width: f32) -> Vec<Line> {

		let mut Lines = Vec::new();
		let mut Cur = Line { segs: Vec::new(), max_size: 9.5 };
		let mut X = 0.0f32;
		for T in Toks {
			match T {
				Tok::Break(_) => {
					Lines.push(std::mem::replace(&mut Cur, Line { segs: Vec::new(), max_size: 9.5 }));
					X = 0.0;
				}
				Tok::Word(Segs, _) => {
					for Seg in Segs {
						let Sl = self.slots[Seg.slot].as_ref().unwrap();
						let mut Part = Seg { gids: Vec::new(), width: 0.0, ..Seg.clone() };
						for &G in &Seg.gids {
							let Gw = Sl.adv(G) * Seg.size;
							if X + Part.width + Gw > Width + 0.01 && (X > 0.0 || !Part.gids.is_empty()) {
								if !Part.gids.is_empty() {
									Cur.segs.push((X, std::mem::replace(&mut Part, Seg { gids: Vec::new(), width: 0.0, ..Seg.clone() })));
								}
								Lines.push(std::mem::replace(&mut Cur, Line { segs: Vec::new(), max_size: 9.5 }));
								X = 0.0;
							}
							Part.gids.push(G);
							Part.width += Gw;
						}
						if !Part.gids.is_empty() {
							let Pw = Part.width;
							Cur.segs.push((X, Part));
							X += Pw;
						}
					}
				}
				Tok::Space(_) => {}
			}
		}
		Lines.push(Cur);
		Lines

	}

	fn image(&mut self, Img: &Image, X: f32, W: f32, Bars: &[f32]) {

		let (mut Iw, mut Ih) = (Img.width as f32 * 0.75, Img.height as f32 * 0.75);
		let MaxH = (self.bottom() - 62.0f32) * 0.92;
		let Scale = (W / Iw).min(MaxH / Ih).min(1.0);
		Iw *= Scale;
		Ih *= Scale;
		self.ensure(Ih + 6.0);
		if self.y + Ih > self.bottom() + 0.01 {
			self.new_page();
		}
		let Top = self.y;
		self.bars_rect(Top, Ih, Bars);
		self.images.push(Img.clone());
		let Idx = self.images.len() - 1;
		let Ops = format!("q {} 0 0 {} {} {} cm /Im{Idx} Do Q\n", n(Iw), n(Ih), n(X), n(self.ph - Top - Ih));
		let Page = self.page();
		Page.ops.push_str(&Ops);
		Page.images.insert(Idx);
		self.y += Ih;
		self.gap(8.0, Bars);

	}

	fn table(&mut self, Rows: &[Vec<Vec<Span>>], Header: bool, X: f32, W: f32, Bars: &[f32]) {

		let Cols = Rows.iter().map(Vec::len).max().unwrap_or(0);
		if Cols == 0 {
			return;
		}
		let (Size, Padx, Pady) = (10.0f32, 5.0f32, 3.5f32);
		let Lh = Size * 1.32;
		let mut Cells: Vec<Vec<Vec<Tok>>> = Vec::new();
		let mut Minw = vec![0.0f32; Cols];
		let mut Maxw = vec![0.0f32; Cols];
		for (Ri, Row) in Rows.iter().enumerate() {
			let Look = Look { size: Size, bold: Header && Ri == 0, color: BLACK, mono: false };
			let mut r = Vec::new();
			for Ci in 0..Cols {
				let Toks = Row.get(Ci).map(|C| self.tokens(C, Look)).unwrap_or_default();
				let mut Total = 0.0f32;
				let mut Longest = 0.0f32;
				let mut LineW = 0.0f32;
				let mut Space = 0.0f32;
				for T in &Toks {
					match T {
						Tok::Word(_, Ww) => {
							LineW += Space + Ww;
							Space = 0.0;
							Longest = Longest.max(*Ww);
							Total = Total.max(LineW);
						}
						Tok::Space(Sw) => Space = *Sw,
						Tok::Break(_) => {
							LineW = 0.0;
							Space = 0.0;
						}
					}
				}
				Minw[Ci] = Minw[Ci].max(Longest + 2.0 * Padx);
				Maxw[Ci] = Maxw[Ci].max(Total + 2.0 * Padx);
				r.push(Toks);
			}
			Cells.push(r);
		}
		let SumMax: f32 = Maxw.iter().sum();
		let SumMin: f32 = Minw.iter().sum();
		let Widths: Vec<f32> = if SumMax <= W {
			Maxw.iter().map(|M| M + (W - SumMax) * M / SumMax.max(1.0)).collect()
		} else if SumMin >= W {
			Minw.iter().map(|M| M * W / SumMin).collect()
		} else {
			let Extra = W - SumMin;
			let Room = (SumMax - SumMin).max(0.001);
			Minw.iter().zip(&Maxw).map(|(Mn, Mx)| Mn + Extra * (Mx - Mn) / Room).collect()
		};
		let Border = [0.62, 0.62, 0.62];
		for (Ri, Row) in Cells.iter().enumerate() {
			let Head = Header && Ri == 0;
			let Wrapped: Vec<Vec<Line>> = Row.iter().enumerate().map(|(Ci, Toks)| self.wrap(Toks, (Widths[Ci] - 2.0 * Padx).max(8.0), Size)).collect();
			let TotalLines = Wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);
			let mut Done = 0;
			while Done < TotalLines {
				let First = Done == 0;
				let Room = self.bottom() - self.y - if First { Pady } else { 0.0 };
				let Fit = (Room / Lh).floor() as i64;
				if Fit < 1 && self.y > 62.0f32 + 0.5 {
					self.new_page();
					continue;
				}
				let Take = (Fit.max(1) as usize).min(TotalLines - Done);
				let Last = Done + Take == TotalLines;
				let H = Take as f32 * Lh + if First { Pady } else { 0.0 } + if Last { Pady } else { 0.0 };
				let Top = self.y;
				self.bars_rect(Top, H, Bars);
				let mut Cx = X;
				for (Ci, Lines) in Wrapped.iter().enumerate() {
					let Cw = Widths[Ci];
					if Head {
						self.rect(Cx, Top, Cw, H, [0.9, 0.9, 0.9]);
					}
					let mut Ly = Top + if First { Pady } else { 0.0 };
					for Line in Lines.iter().skip(Done).take(Take) {
						self.draw_line(Line, Cx + Padx, Ly, Lh);
						Ly += Lh;
					}
					Cx += Cw;
				}
				let mut Vx = X;
				for Cw in std::iter::once(&0.0f32).chain(Widths.iter()) {
					Vx += Cw;
					self.rect(Vx - 0.3, Top, 0.6, H, Border);
				}
				if First {
					self.rect(X, Top - 0.3, W, 0.6, Border);
				}
				self.rect(X, Top + H - 0.3, W, 0.6, Border);
				self.y += H;
				Done += Take;
			}
		}
		self.gap(9.0, Bars);

	}

	fn finish(mut self, Title: &str) -> anyhow::Result<Vec<u8>> {

		let Total = self.pages.len();
		if Total > 1 {
			for i in 0..Total {
				let Text = format!("{} / {}", i + 1, Total);
				let Look = Look { size: 8.5, bold: false, color: GREY, mono: false };
				let Toks = self.tokens(&[Span::plain(Text)], Look);
				let Lines = self.wrap(&Toks, 200.0, 8.5);
				if let Some(Line) = Lines.first() {
					let Lw = Line.segs.last().map_or(0.0, |(Dx, S)| Dx + S.width);
					let Page = self.pages.remove(i);
					self.pages.push(Page);
					self.draw_line(Line, (self.pw - Lw) / 2.0, self.ph - 68.0f32 + 26.0, 12.0);
					let Page = self.pages.pop().unwrap();
					self.pages.insert(i, Page);
				}
			}
		}
		let mut Pdf = PdfFile::default();
		let Catalog = Pdf.alloc();
		let PagesId = Pdf.alloc();
		let Info = Pdf.alloc();
		let mut FontIds: BTreeMap<usize, usize> = BTreeMap::new();
		for S in 0..self.slots.len() {
			let Some(Slot) = &self.slots[S] else { continue };
			if Slot.used.is_empty() {
				continue;
			}
			let Keep: BTreeSet<u16> = Slot.used.keys().copied().collect();
			let Subset = subset_truetype(Slot.data, &Keep).context("a font could not be cut down for the PDF")?;
			let Tag: String = (0..6).map(|i| (b'A' + ((S * 7 + i * 3 + Keep.len()) % 26) as u8) as char).collect();
			let Base = Slot
				.face
				.names()
				.into_iter()
				.find(|Nm| Nm.name_id == 6 && Nm.is_unicode())
				.and_then(|Nm| Nm.to_string())
				.map(|St| St.chars().filter(char::is_ascii_alphanumeric).collect::<String>())
				.filter(|St| !St.is_empty())
				.unwrap_or_else(|| format!("Font{S}"));
			let FontName = format!("{Tag}+{Base}");
			let File = Pdf.stream(&format!("/Length1 {}", Subset.len()), &Subset, None)?;
			let Bb = Slot.face.global_bounding_box();
			let K = 1000.0 / Slot.upem;
			let Desc = Pdf.add(
				format!(
					"<< /Type /FontDescriptor /FontName /{FontName} /Flags 4 /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 {File} 0 R >>",
					(Bb.x_min as f32 * K) as i32,
					(Bb.y_min as f32 * K) as i32,
					(Bb.x_max as f32 * K) as i32,
					(Bb.y_max as f32 * K) as i32,
					Slot.face.italic_angle(),
					(Slot.asc * 1000.0) as i32,
					-((Slot.desc * 1000.0) as i32),
					(Slot.face.capital_height().map_or(Slot.asc, |C| C as f32 / Slot.upem) * 1000.0) as i32
				)
				.into_bytes(),
			);
			let mut W = String::from("[");
			for G in &Keep {
				let _ = write!(W, " {G} [{}]", (Slot.adv(*G) * 1000.0).round() as i32);
			}
			W.push_str(" ]");
			let Cid = Pdf.add(
				format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{FontName} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {Desc} 0 R /CIDToGIDMap /Identity /DW 1000 /W {W} >>").into_bytes(),
			);
			let mut Cmap = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
			let Entries: Vec<(&u16, &char)> = Slot.used.iter().collect();
			for Chunk in Entries.chunks(100) {
				let _ = writeln!(Cmap, "{} beginbfchar", Chunk.len());
				for (G, C) in Chunk {
					let mut Buf = [0u16; 2];
					let Hex: String = C.encode_utf16(&mut Buf).iter().map(|U| format!("{U:04X}")).collect();
					let _ = writeln!(Cmap, "<{G:04X}> <{Hex}>");
				}
				Cmap.push_str("endbfchar\n");
			}
			Cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
			let Tounicode = Pdf.stream("", Cmap.as_bytes(), None)?;
			let Font = Pdf.add(format!("<< /Type /Font /Subtype /Type0 /BaseFont /{FontName} /Encoding /Identity-H /DescendantFonts [{Cid} 0 R] /ToUnicode {Tounicode} 0 R >>").into_bytes());
			FontIds.insert(S, Font);
		}
		let mut ImageIds: Vec<Option<usize>> = vec![None; self.images.len()];
		let UsedImages: BTreeSet<usize> = self.pages.iter().flat_map(|P| P.images.iter().copied()).collect();
		for &Idx in &UsedImages {
			ImageIds[Idx] = Some(embed_image(&mut Pdf, &self.images[Idx])?);
		}
		let mut PageIds = Vec::new();
		for Page in &self.pages {
			let Content = Pdf.stream("", Page.ops.as_bytes(), None)?;
			let mut Annots = String::new();
			for (Rect, Link) in &Page.annots {
				let Url = &self.links[*Link];
				let A = Pdf.add(
					format!("<< /Type /Annot /Subtype /Link /Rect [{} {} {} {}] /Border [0 0 0] /A << /S /URI /URI {} >> >>", n(Rect[0]), n(Rect[1]), n(Rect[2]), n(Rect[3]), pdf_ascii(Url)).into_bytes(),
				);
				let _ = write!(Annots, " {A} 0 R");
			}
			let mut Res = String::from("<< /ProcSet [/PDF /Text /ImageB /ImageC] ");
			if !Page.fonts.is_empty() {
				Res.push_str("/Font << ");
				for F in &Page.fonts {
					if let Some(Id) = FontIds.get(F) {
						let _ = write!(Res, "/F{F} {Id} 0 R ");
					}
				}
				Res.push_str(">> ");
			}
			if !Page.images.is_empty() {
				Res.push_str("/XObject << ");
				for i in &Page.images {
					if let Some(Id) = ImageIds[*i] {
						let _ = write!(Res, "/Im{i} {Id} 0 R ");
					}
				}
				Res.push_str(">> ");
			}
			Res.push_str(">>");
			let AnnotEntry = if Annots.is_empty() { String::new() } else { format!("/Annots [{Annots} ]") };
			let Id = Pdf.add(format!("<< /Type /Page /Parent {PagesId} 0 R /MediaBox [0 0 {} {}] /Resources {Res} /Contents {Content} 0 R {AnnotEntry} >>", n(self.pw), n(self.ph)).into_bytes());
			PageIds.push(Id);
		}
		let Kids: String = PageIds.iter().map(|i| format!("{i} 0 R ")).collect();
		Pdf.set(PagesId, format!("<< /Type /Pages /Kids [{Kids}] /Count {} >>", PageIds.len()).into_bytes());
		Pdf.set(Catalog, format!("<< /Type /Catalog /Pages {PagesId} 0 R /PageMode /UseNone >>").into_bytes());
		Pdf.set(Info, format!("<< /Title {} /Producer (foldwick) /Creator (foldwick) >>", pdf_text(Title)).into_bytes());
		Ok(Pdf.finish(Catalog, Info))

	}
}

fn embed_image(Pdf: &mut PdfFile, Img: &Image) -> anyhow::Result<usize> {

	if Img.ext == "jpg" {
		if let Some((W, H, Comps)) = crate::doc_read::jpeg_info(&Img.data) {
			let Cs = if Comps == 1 { "/DeviceGray" } else { "/DeviceRGB" };
			return Pdf.stream(&format!("/Type /XObject /Subtype /Image /Width {W} /Height {H} /ColorSpace {Cs} /BitsPerComponent 8"), &Img.data, Some("DCTDecode"));
		}
	}
	let Rgba = image::load_from_memory(&Img.data).context("a picture of the document could not be read")?.to_rgba8();
	rgba_xobject(Pdf, Rgba.width(), Rgba.height(), Rgba.as_raw())

}

fn rgba_xobject(Pdf: &mut PdfFile, W: u32, H: u32, Rgba: &[u8]) -> anyhow::Result<usize> {

	let mut Rgb = Vec::with_capacity(Rgba.len() / 4 * 3);
	let mut Alpha = Vec::with_capacity(Rgba.len() / 4);
	let mut SeeThrough = false;
	for P in Rgba.chunks_exact(4) {
		Rgb.extend_from_slice(&P[..3]);
		Alpha.push(P[3]);
		SeeThrough |= P[3] != 255;
	}
	let Mask = if SeeThrough { Some(Pdf.stream(&format!("/Type /XObject /Subtype /Image /Width {W} /Height {H} /ColorSpace /DeviceGray /BitsPerComponent 8"), &Alpha, None)?) } else { None };
	let Smask = Mask.map(|M| format!(" /SMask {M} 0 R")).unwrap_or_default();
	Pdf.stream(&format!("/Type /XObject /Subtype /Image /Width {W} /Height {H} /ColorSpace /DeviceRGB /BitsPerComponent 8{Smask}"), &Rgb, None)

}

pub fn document_pdf(Doc: &Document, Fonts: &FontFiles, Notes: &mut Vec<String>) -> anyhow::Result<Vec<u8>> {

	let mut G = Gen::new(Fonts, Doc.landscape)?;
	let ContentW = G.pw - 2.0 * 57.0f32;
	G.blocks(&Doc.blocks, 57.0f32, ContentW, &[], BLACK, false);
	if G.too_long {
		bail!("the document would make more than {MAX_PAGES} pages; split it first");
	}
	if G.missing > 0 {
		Notes.push(format!("{} character(s) have no glyph in the fonts and show as empty boxes", G.missing));
	}
	if G.rtl {
		Notes.push("right-to-left text is not shaped: Arabic and Hebrew letters are not joined or reversed".to_string());
	}
	G.finish(&Doc.title)

}

pub struct PicturePdf {
	pdf: PdfFile,
	catalog: usize,
	pages_id: usize,
	info: usize,
	pages: Vec<usize>,
}

impl Default for PicturePdf {
	fn default() -> Self {
		Self::new()
	}
}

impl PicturePdf {
	pub fn new() -> Self {

		let mut Pdf = PdfFile::default();
		let (Catalog, PagesId, Info) = (Pdf.alloc(), Pdf.alloc(), Pdf.alloc());
		PicturePdf { pdf: Pdf, catalog: Catalog, pages_id: PagesId, info: Info, pages: Vec::new() }

	}

	pub fn len(&self) -> usize {
		self.pages.len()
	}

	pub fn is_empty(&self) -> bool {
		self.pages.is_empty()
	}

	pub fn add(&mut self, Rgba: &[u8], Width: u32, Height: u32, Lossless: bool, Quality: u8) -> anyhow::Result<()> {

		ensure!(Width > 0 && Height > 0 && Rgba.len() as u64 == Width as u64 * Height as u64 * 4, "the picture's data does not fit its size");
		let Xobj = if Lossless {
			rgba_xobject(&mut self.pdf, Width, Height, Rgba)?
		} else {
			let Jpeg = crate::encode_picture(crate::Picture { width: Width, height: Height, rgba: Rgba }, crate::PictureFormat::Jpeg, &crate::PictureOptions { quality: Quality, max_side: None, ..Default::default() })?;
			self.pdf.stream(&format!("/Type /XObject /Subtype /Image /Width {Width} /Height {Height} /ColorSpace /DeviceRGB /BitsPerComponent 8"), &Jpeg, Some("DCTDecode"))?
		};
		let (mut Pw, mut Ph) = (Width as f32 * 0.75, Height as f32 * 0.75);
		let Long = Pw.max(Ph);
		if Long > 841.89 {
			let K = 841.89 / Long;
			Pw *= K;
			Ph *= K;
		}
		let (Pw, Ph) = (Pw.max(8.0), Ph.max(8.0));
		let Content = self.pdf.stream("", format!("q {} 0 0 {} 0 0 cm /Im0 Do Q\n", n(Pw), n(Ph)).as_bytes(), None)?;
		let Page = self.pdf.add(
			format!(
				"<< /Type /Page /Parent {} 0 R /MediaBox [0 0 {} {}] /Resources << /ProcSet [/PDF /ImageC] /XObject << /Im0 {Xobj} 0 R >> >> /Contents {Content} 0 R >>",
				self.pages_id,
				n(Pw),
				n(Ph)
			)
			.into_bytes(),
		);
		self.pages.push(Page);
		Ok(())

	}

	pub fn finish(mut self, Title: &str) -> Vec<u8> {

		let Kids: String = self.pages.iter().map(|i| format!("{i} 0 R ")).collect();
		self.pdf.set(self.pages_id, format!("<< /Type /Pages /Kids [{Kids}] /Count {} >>", self.pages.len()).into_bytes());
		self.pdf.set(self.catalog, format!("<< /Type /Catalog /Pages {} 0 R >>", self.pages_id).into_bytes());
		self.pdf.set(self.info, format!("<< /Title {} /Producer (foldwick) /Creator (foldwick) >>", pdf_text(Title)).into_bytes());
		self.pdf.finish(self.catalog, self.info)

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn check_structure(Pdf: &[u8]) -> usize {

		assert!(Pdf.starts_with(b"%PDF-1.5"));
		assert!(Pdf.ends_with(b"%%EOF\n"));
		let Text = String::from_utf8_lossy(Pdf);
		let XrefAt: usize = Text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
		assert!(Pdf[XrefAt..].starts_with(b"xref\n"));
		let Table = String::from_utf8_lossy(&Pdf[XrefAt..]);
		let mut Lines = Table.lines().skip(1);
		let Count: usize = Lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
		Lines.next();
		for i in 1..Count {
			let Off: usize = Lines.next().unwrap()[..10].parse().unwrap();
			assert!(Pdf[Off..].starts_with(format!("{i} 0 obj").as_bytes()), "object {i} is not at {Off}");
		}
		Count - 1

	}

	fn fonts() -> Option<FontFiles> {
		system_fonts()
	}

	#[test]
	fn a_document_makes_a_well_formed_pdf_with_many_pages() {

		let Some(F) = fonts() else { return };
		let mut Md = String::from("# Rapor ÇŞĞİÖÜ çşğıöü\n\n");
		for i in 0..120 {
			Md.push_str(&format!("Paragraf {i}: Hızlı kahverengi tilki tembel köpeğin üzerinden atladı, **kalın** ve *eğik* ve `kod` ile [bağlantı](https://example.com/{i}). Aynı satırda çok uzun bir sözcük: {}\n\n", "x".repeat(150)));
		}
		Md.push_str("- bir\n- iki\n  - içte\n\n1. a\n2. b\n\n```\nfn main() {\n    println!(\"hi\");\n}\n```\n\n> alıntı\n\n| a | b |\n|---|---|\n| 1 | 2 |\n");
		let Doc = crate::doc_read::markdown(&Md, None);
		let mut Notes = Vec::new();
		let Pdf = document_pdf(&Doc, &F, &mut Notes).unwrap();
		let Objects = check_structure(&Pdf);
		assert!(Objects > 20);
		let Text = String::from_utf8_lossy(&Pdf);
		let Pages = Text.matches("/Type /Page ").count();
		assert!(Pages >= 4, "{Pages} pages");
		assert!(Text.contains(&format!("/Count {Pages}")));
		assert!(Text.contains("/URI (https://example.com/5)"));
		assert!(Notes.is_empty(), "{Notes:?}");

	}

	#[test]
	fn the_cut_down_font_still_has_its_glyphs() {

		let Some(F) = fonts() else { return };
		let Face = ttf_parser::Face::parse(&F.regular, 0).unwrap();
		let Keep: BTreeSet<u16> = "Aİğş".chars().map(|C| Face.glyph_index(C).unwrap().0).collect();
		let Small = subset_truetype(&F.regular, &Keep).unwrap();
		assert!(Small.len() < F.regular.len() / 4, "{} of {}", Small.len(), F.regular.len());
		let Cut = ttf_parser::Face::parse(&Small, 0).unwrap();
		for C in "Aİğş".chars() {
			let G = Face.glyph_index(C).unwrap();
			assert_eq!(Cut.glyph_hor_advance(G), Face.glyph_hor_advance(G));
			assert!(Cut.outline_glyph(G, &mut Counter(0)).is_some(), "{C} has an outline");
		}
		let Other = Face.glyph_index('Z').unwrap();
		assert!(Cut.outline_glyph(Other, &mut Counter(0)).is_none(), "a glyph not kept is empty");

	}

	struct Counter(usize);
	impl ttf_parser::OutlineBuilder for Counter {
		fn move_to(&mut self, _: f32, _: f32) {
			self.0 += 1;
		}
		fn line_to(&mut self, _: f32, _: f32) {}
		fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
		fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
		fn close(&mut self) {}
	}

	#[test]
	fn chinese_text_has_its_glyphs() {

		let Some(F) = fonts() else { return };
		if F.cjk.is_empty() {
			return;
		}
		let Doc = Document { blocks: vec![Block::Para(vec![Span::plain("\u{4E2D}\u{6587}\u{8F6C}\u{6362}\u{6D4B}\u{8BD5} and \u{65E5}\u{672C}\u{8A9E}".repeat(20))])], ..Document::default() };
		let mut Notes = Vec::new();
		let Pdf = document_pdf(&Doc, &F, &mut Notes).unwrap();
		check_structure(&Pdf);
		assert!(Notes.is_empty(), "{Notes:?}");
		let Face = ttf_parser::Face::parse(&F.cjk[0], 0).unwrap();
		let G = Face.glyph_index('\u{4E2D}').unwrap();
		let Small = subset_truetype(&F.cjk[0], &BTreeSet::from([G.0])).unwrap();
		let Cut = ttf_parser::Face::parse(&Small, 0).unwrap();
		assert!(Cut.outline_glyph(G, &mut Counter(0)).is_some());

	}

	#[test]
	fn pictures_make_one_page_each() {

		let mut P = PicturePdf::new();
		let Rgba: Vec<u8> = (0..40 * 20).flat_map(|i| [(i % 255) as u8, 80, 160, if i % 7 == 0 { 0 } else { 255 }]).collect();
		P.add(&Rgba, 40, 20, true, 90).unwrap();
		P.add(&Rgba, 40, 20, false, 90).unwrap();
		let Pdf = P.finish("pictures");
		check_structure(&Pdf);
		let Text = String::from_utf8_lossy(&Pdf);
		assert_eq!(Text.matches("/Type /Page ").count(), 2);
		assert!(Text.contains("/DCTDecode") && Text.contains("/SMask"));
		assert!(Text.contains("/MediaBox [0 0 30 15]"));

	}

	#[test]
	fn a_landscape_document_is_set_on_landscape_pages() {

		let Some(F) = fonts() else { return };
		let Doc = Document { blocks: vec![Block::Para(vec![Span::plain("wide")])], landscape: true, ..Document::default() };
		let mut Notes = Vec::new();
		let Pdf = document_pdf(&Doc, &F, &mut Notes).unwrap();
		let Text = String::from_utf8_lossy(&Pdf);
		assert!(Text.contains("/MediaBox [0 0 841.89 595.28]"), "the page is A4 the wide way round");
		let Doc = Document { blocks: vec![Block::Para(vec![Span::plain("tall")])], ..Document::default() };
		let Pdf = document_pdf(&Doc, &F, &mut Notes).unwrap();
		let Text = String::from_utf8_lossy(&Pdf);
		assert!(Text.contains("/MediaBox [0 0 595.28 841.89]"), "a portrait document stays portrait");

	}

	#[test]
	fn a_missing_glyph_and_right_to_left_text_are_said() {

		let Some(F) = fonts() else { return };
		let Doc = Document { blocks: vec![Block::Para(vec![Span::plain("ok \u{05D0}\u{05D1} \u{4E2D}")])], ..Document::default() };
		let mut Notes = Vec::new();
		document_pdf(&Doc, &F, &mut Notes).unwrap();
		assert!(Notes.iter().any(|n| n.contains("right-to-left")), "{Notes:?}");

	}
}
