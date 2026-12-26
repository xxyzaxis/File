use std::io::{Read, Seek, SeekFrom};

use anyhow::{Context, Result, bail, ensure};

use crate::tr::tr;

const TEXT_LIMIT: usize = 4 << 20;
const RECORD_LIMIT: usize = 1 << 20;

pub(super) fn has_signature(Head: &[u8]) -> bool {
	Head.get(60..68) == Some(b"BOOKMOBI")
}

fn u16_at(Bytes: &[u8], Offset: usize) -> Result<u16> {

	let Value = Bytes.get(Offset..Offset + 2).with_context(|| tr("Geçersiz Kindle kitabı"))?;
	Ok(u16::from_be_bytes([Value[0], Value[1]]))

}

fn u32_at(Bytes: &[u8], Offset: usize) -> Result<usize> {

	let Value = Bytes.get(Offset..Offset + 4).with_context(|| tr("Geçersiz Kindle kitabı"))?;
	Ok(u32::from_be_bytes([Value[0], Value[1], Value[2], Value[3]]) as usize)

}

struct Records<R> {
	reader: R,
	offsets: Vec<u64>,
}

impl<R: Read + Seek> Records<R> {
	fn open(mut Reader: R) -> Result<Self> {

		let mut Header = [0; 78];
		Reader.read_exact(&mut Header).with_context(|| tr("Geçersiz Kindle kitabı"))?;
		ensure!(has_signature(&Header), tr("Geçersiz Kindle kitabı"));
		let Count = usize::from(u16_at(&Header, 76)?);
		let mut Table = vec![0; Count * 8];
		Reader.read_exact(&mut Table).with_context(|| tr("Geçersiz Kindle kitabı"))?;
		let mut Offsets = Table.chunks_exact(8).map(|Entry| u32_at(Entry, 0).map(|N| N as u64)).collect::<Result<Vec<_>>>()?;
		let End = Reader.seek(SeekFrom::End(0))?;
		Offsets.push(End);
		ensure!(Count > 1 && Offsets[0] >= (Header.len() + Table.len()) as u64, tr("Geçersiz Kindle kitabı"));
		ensure!(Offsets.windows(2).all(|pair| pair[0] <= pair[1]), tr("Geçersiz Kindle kitabı"));
		Ok(Self { reader: Reader, offsets: Offsets })

	}

	fn read(&mut self, Index: usize) -> Result<Vec<u8>> {

		let Range = self.offsets.get(Index..Index + 2).with_context(|| tr("Geçersiz Kindle kitabı"))?;
		let Len = Range[1] - Range[0];
		ensure!(Len <= RECORD_LIMIT as u64, tr("Geçersiz Kindle kitabı"));
		let mut Bytes = vec![0; Len as usize];
		self.reader.seek(SeekFrom::Start(Range[0]))?;
		self.reader.read_exact(&mut Bytes).with_context(|| tr("Geçersiz Kindle kitabı"))?;
		Ok(Bytes)

	}
}

fn payload(mut Record: &[u8], Flags: u16) -> Result<&[u8]> {

	for Bit in 1..16 {
		if Flags & (1 << Bit) == 0 {
			continue;
		}
		let mut Size = 0;
		let mut Terminated = false;
		for (I, &Byte) in Record.iter().rev().take(4).enumerate() {
			Size |= usize::from(Byte & 0x7f) << (I * 7);
			if Byte & 0x80 != 0 {
				ensure!(Size > I && Size <= Record.len(), tr("Geçersiz Kindle kitabı"));
				Terminated = true;
				break;
			}
		}
		ensure!(Terminated, tr("Geçersiz Kindle kitabı"));
		Record = &Record[..Record.len() - Size];
	}
	if Flags & 1 != 0 {
		let Size = usize::from(Record.last().copied().with_context(|| tr("Geçersiz Kindle kitabı"))? & 3) + 1;
		ensure!(Size <= Record.len(), tr("Geçersiz Kindle kitabı"));
		Record = &Record[..Record.len() - Size];
	}
	Ok(Record)

}

fn palmdoc(mut Input: &[u8], Output: &mut Vec<u8>, Limit: usize) -> Result<()> {

	let Start = Output.len();
	while let Some((&Code, Rest)) = Input.split_first() {
		if Output.len() >= Limit {
			break;
		}
		Input = Rest;
		match Code {
			1..=8 => {
				let Len = usize::from(Code);
				let Literal = Input.get(..Len).with_context(|| tr("Geçersiz Kindle kitabı"))?;
				Output.extend_from_slice(Literal);
				Input = &Input[Len..];
			}
			0x80..=0xbf => {
				let (&Low, Rest) = Input.split_first().with_context(|| tr("Geçersiz Kindle kitabı"))?;
				Input = Rest;
				let Pair = usize::from(u16::from_be_bytes([Code, Low]));
				let Distance = (Pair >> 3) & 0x7ff;
				ensure!(Distance > 0 && Distance <= Output.len() - Start, tr("Geçersiz Kindle kitabı"));
				for _ in 0..(Pair & 7) + 3 {
					Output.push(Output[Output.len() - Distance]);
				}
			}
			0xc0..=0xff => Output.extend([b' ', Code ^ 0x80]),
			_ => Output.push(Code),
		}
	}
	Output.truncate(Limit);
	Ok(())

}

pub(super) fn read(Reader: impl Read + Seek) -> Result<(String, bool)> {

	let mut Records = Records::open(Reader)?;
	let Header = Records.read(0)?;
	ensure!(Header.get(16..20) == Some(b"MOBI"), tr("Geçersiz Kindle kitabı"));
	ensure!(u16_at(&Header, 12)? == 0, tr("Bu Kindle kitabı DRM korumalı"));
	let Compression = u16_at(&Header, 0)?;
	ensure!(matches!(Compression, 1 | 2), tr("Kindle kitabının sıkıştırma biçimi desteklenmiyor"));
	let Count = usize::from(u16_at(&Header, 8)?);
	ensure!(Count > 0 && Count < Records.offsets.len() - 1, tr("Geçersiz Kindle kitabı"));
	let HeaderLen = u32_at(&Header, 20)?;
	ensure!((24..=Header.len() - 16).contains(&HeaderLen), tr("Geçersiz Kindle kitabı"));
	let Flags = if HeaderLen >= 0xe4 { u16_at(&Header, 0xf2)? } else { 0 };
	let Encoding = match u32_at(&Header, 28)? {
		1252 => encoding_rs::WINDOWS_1252,
		65001 => encoding_rs::UTF_8,
		_ => bail!(tr("Kindle kitabının metin kodlaması desteklenmiyor")),
	};
	let mut TextLen = u32_at(&Header, 4)?;
	if u32_at(&Header, 36)? == 8 && HeaderLen >= 0xb8 && u32_at(&Header, 0xc4)? > 1 {
		let Index = u32_at(&Header, 0xc0)?;
		ensure!(Index < Records.offsets.len() - 1, tr("Geçersiz Kindle kitabı"));
		let Flow = Records.read(Index)?;
		ensure!(Flow.starts_with(b"FDST") && u32_at(&Flow, 12)? == 0, tr("Geçersiz Kindle kitabı"));
		TextLen = u32_at(&Flow, 16)?.min(TextLen);
	}
	let Limit = TextLen.min(TEXT_LIMIT);
	let mut Text = Vec::new();
	for Index in 1..=Count {
		if Text.len() == Limit {
			break;
		}
		let Raw = Records.read(Index)?;
		let Data = payload(&Raw, Flags)?;
		if Compression == 2 {
			palmdoc(Data, &mut Text, Limit)?;
		} else {
			Text.extend_from_slice(&Data[..Data.len().min(Limit - Text.len())]);
		}
	}
	ensure!(Text.len() == Limit, tr("Geçersiz Kindle kitabı"));
	let (Text, _, _) = Encoding.decode(&Text);
	Ok((Text.into_owned(), TextLen > Limit))

}

#[cfg(test)]
mod tests {
	use std::io::Cursor;

	use super::*;

	fn book(Records: &[&[u8]]) -> Vec<u8> {

		let mut Bytes = vec![0; 78 + 8 * Records.len()];
		Bytes[60..68].copy_from_slice(b"BOOKMOBI");
		Bytes[76..78].copy_from_slice(&(Records.len() as u16).to_be_bytes());
		for (Index, Record) in Records.iter().enumerate() {
			let Offset = (Bytes.len() as u32).to_be_bytes();
			let Entry = 78 + 8 * Index;
			Bytes[Entry..Entry + 4].copy_from_slice(&Offset);
			Bytes.extend_from_slice(Record);
		}
		Bytes

	}

	fn header(Compression: u16, Length: u32, Count: u16, Encoding: u32, Version: u32) -> [u8; 0xf4] {

		let mut Data = [0; 0xf4];
		Data[..2].copy_from_slice(&Compression.to_be_bytes());
		Data[4..8].copy_from_slice(&Length.to_be_bytes());
		Data[8..10].copy_from_slice(&Count.to_be_bytes());
		Data[16..20].copy_from_slice(b"MOBI");
		Data[20..24].copy_from_slice(&0xe4u32.to_be_bytes());
		Data[28..32].copy_from_slice(&Encoding.to_be_bytes());
		Data[36..40].copy_from_slice(&Version.to_be_bytes());
		Data

	}

	#[test]
	fn reads_palmdoc_with_overlaps_and_trailing_entries() {

		let mut Info = header(2, 17, 2, 1252, 6);
		Info[0xf2..0xf4].copy_from_slice(&3u16.to_be_bytes());
		let First = b"<p>a\x80\x0b\0\xff\x82";
		let Second = b"\xc2\x01\xe9</p>\0\xff\x82";
		let Bytes = book(&[&Info, First, Second, b"unused resource"]);
		assert_eq!(read(Cursor::new(Bytes)).unwrap(), ("<p>aaaaaaa Bé</p>".to_owned(), false));

	}

	#[test]
	fn reads_kf8_html_flow_across_record_boundaries() {

		let Html = "<p>Chapter 章节</p>".as_bytes();
		let Css = b"p { color: red; }";
		let End = (Html.len() as u32).to_be_bytes();
		let Length = ((Html.len() + Css.len()) as u32).to_be_bytes();
		let mut Info = header(1, u32::from_be_bytes(Length), 3, 65001, 8);
		Info[0xc0..0xc4].copy_from_slice(&4u32.to_be_bytes());
		Info[0xc4..0xc8].copy_from_slice(&2u32.to_be_bytes());
		let Fdst = [b"FDST\0\0\0\x0c\0\0\0\x02\0\0\0\0".as_slice(), &End, &End, &Length].concat();
		let Bytes = book(&[&Info, &Html[..12], &Html[12..], Css, &Fdst]);
		assert_eq!(read(Cursor::new(Bytes)).unwrap(), ("<p>Chapter 章节</p>".to_owned(), false));

	}

	#[test]
	fn refuses_protection_and_invalid_record_references() {

		let mut Info = header(2, 3, 1, 65001, 6);
		Info[12..14].copy_from_slice(&2u16.to_be_bytes());
		let Protected = book(&[&Info, b"bad"]);
		assert_eq!(read(Cursor::new(Protected)).unwrap_err().to_string(), tr("Bu Kindle kitabı DRM korumalı"));

		Info[12..14].fill(0);
		let BadMatch = book(&[&Info, b"\x80\x08"]);
		assert!(read(Cursor::new(BadMatch)).is_err());
		let mut BadOffset = book(&[&Info, b"abc"]);
		BadOffset[86..90].fill(0xff);
		assert!(read(Cursor::new(BadOffset)).is_err());

	}
}
