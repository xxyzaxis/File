#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Boot {
	pub bytes_per_sector: u32,
	pub bytes_per_cluster: u32,
	pub mft_lcn: u64,
	pub record_size: u32,
}

impl Boot {
	pub fn parse(B: &[u8]) -> Option<Boot> {

		if B.len() < 512 || &B[3..11] != b"NTFS    " {
			return None;
		}
		let BytesPerSector = u16::from_le_bytes([B[0x0B], B[0x0C]]) as u32;
		let Spc = B[0x0D];
		let SectorsPerCluster = if Spc > 0x80 {
			1u32.checked_shl(256 - Spc as u32)?
		} else {
			Spc as u32
		};
		let BytesPerCluster = BytesPerSector.checked_mul(SectorsPerCluster)?;
		let MftLcn = u64::from_le_bytes(B[0x30..0x38].try_into().ok()?);
		let Cpr = B[0x40] as i8;
		let RecordSize = if Cpr < 0 {
			1u32.checked_shl((-(Cpr as i32)) as u32)?
		} else {
			BytesPerCluster.checked_mul(Cpr as u32)?
		};
		if BytesPerSector < 256
			|| BytesPerCluster == 0
			|| RecordSize < BytesPerSector
			|| RecordSize > 65536
		{
			return None;
		}
		Some(Boot {
			bytes_per_sector: BytesPerSector,
			bytes_per_cluster: BytesPerCluster,
			mft_lcn: MftLcn,
			record_size: RecordSize,
		})

	}
}

pub fn fixup(Rec: &mut [u8], BytesPerSector: usize) -> bool {

	if Rec.len() < 48 || BytesPerSector < 2 {
		return false;
	}
	let UsaOff = u16::from_le_bytes([Rec[4], Rec[5]]) as usize;
	let UsaCount = u16::from_le_bytes([Rec[6], Rec[7]]) as usize;
	if UsaCount == 0
		|| UsaOff + UsaCount * 2 > Rec.len()
		|| (UsaCount - 1) * BytesPerSector > Rec.len()
	{
		return false;
	}
	let Check = [Rec[UsaOff], Rec[UsaOff + 1]];
	for I in 1..UsaCount {
		let End = I * BytesPerSector;
		if Rec[End - 2..End] != Check {
			return false;
		}
		let Real = [Rec[UsaOff + I * 2], Rec[UsaOff + I * 2 + 1]];
		Rec[End - 2] = Real[0];
		Rec[End - 1] = Real[1];
	}
	true

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
	pub parent: u64,
	pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Record {
	pub number: u64,
	pub seq: u16,
	pub base: Option<u64>,
	pub dir: bool,
	pub names: Vec<Name>,
	pub size: u64,
	pub alloc: u64,
	pub modified: u64,
	pub created: u64,
	pub attrs: u32,
	pub has_size: bool,
	pub security_id: u32,
}

pub(crate) const ATTR_STANDARD_INFORMATION: u32 = 0x10;
pub(crate) const ATTR_FILE_NAME: u32 = 0x30;

pub(crate) const ATTR_DATA: u32 = 0x80;

pub(crate) const FLAG_IN_USE: u16 = 0x01;
pub(crate) const FLAG_DIRECTORY: u16 = 0x02;

pub const REF_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;

fn u16_at(B: &[u8], O: usize) -> Option<u16> {
	Some(u16::from_le_bytes(B.get(O..O + 2)?.try_into().ok()?))
}
fn u32_at(B: &[u8], O: usize) -> Option<u32> {
	Some(u32::from_le_bytes(B.get(O..O + 4)?.try_into().ok()?))
}
fn u64_at(B: &[u8], O: usize) -> Option<u64> {
	Some(u64::from_le_bytes(B.get(O..O + 8)?.try_into().ok()?))
}

pub fn parse_record(Rec: &[u8], Number: u64) -> Option<Record> {

	if Rec.get(0..4)? != b"FILE" {
		return None;
	}
	let Flags = u16_at(Rec, 0x16)?;
	if Flags & FLAG_IN_USE == 0 {
		return None;
	}
	let Used = (u32_at(Rec, 0x18)? as usize).min(Rec.len());
	let Base = u64_at(Rec, 0x20)? & REF_MASK;
	let Seq = u16_at(Rec, 0x10)?;
	let mut R = Record {
		number: Number,
		seq: Seq,
		base: (Base != 0).then_some(Base),
		dir: Flags & FLAG_DIRECTORY != 0,
		..Default::default()
	};
	let mut Dos: Vec<Name> = Vec::new();
	let mut At = u16_at(Rec, 0x14)? as usize;
	while At + 16 <= Used {
		let Kind = u32_at(Rec, At)?;
		if Kind == 0xFFFF_FFFFu32 {
			break;
		}
		let Len = u32_at(Rec, At + 4)? as usize;
		if Len < 16 || At + Len > Used {
			break;
		}
		let a = &Rec[At..At + Len];
		let NonResident = a[8] != 0;
		let NameLen = a[9];
		match Kind {
			ATTR_STANDARD_INFORMATION if !NonResident => {
				if let Some(V) = resident_value(a) {
					R.created = u64_at(V, 0).unwrap_or(0);
					R.modified = u64_at(V, 8).unwrap_or(0);
					R.attrs = u32_at(V, 0x20).unwrap_or(0);
					if V.len() >= 0x38 {
						R.security_id = u32_at(V, 0x34).unwrap_or(0);
					}
				}
			}
			ATTR_FILE_NAME if !NonResident => {
				if let Some((N, Ns)) = resident_value(a).and_then(file_name) {
					if Ns == 2u8 {
						Dos.push(N)
					} else {
						R.names.push(N)
					}
				}
			}
			ATTR_DATA if NameLen == 0 => {
				R.has_size = true;
				if NonResident {
					if u64_at(a, 0x10).unwrap_or(1) == 0 {
						R.size = u64_at(a, 0x30).unwrap_or(0);
						let Packed = u16_at(a, 0x0C).unwrap_or(0) & (0x0001u16 | 0x8000u16) != 0;
						let LongHeader = u16_at(a, 0x20).is_some_and(|Runs| Runs >= 0x48);
						R.alloc = u64_at(a, if Packed && LongHeader { 0x40 } else { 0x28 }).unwrap_or(0);
					}
				} else {
					R.size = u32_at(a, 0x10).unwrap_or(0) as u64;
					R.alloc = R.size.next_multiple_of(8);
				}
			}
			_ => {}
		}
		At += Len;
	}
	if R.names.is_empty() {
		R.names = Dos;
	}
	Some(R)

}

fn resident_value(a: &[u8]) -> Option<&[u8]> {

	let Len = u32_at(a, 0x10)? as usize;
	let Off = u16_at(a, 0x14)? as usize;
	a.get(Off..Off + Len)

}

fn file_name(V: &[u8]) -> Option<(Name, u8)> {

	let Parent = u64_at(V, 0)? & REF_MASK;
	let Chars = *V.get(0x40)? as usize;
	let Ns = *V.get(0x41)?;
	let Raw = V.get(0x42..0x42 + Chars * 2)?;
	let Units: Vec<u16> = Raw
		.as_chunks::<2>()
		.0
		.iter()
		.map(|c| u16::from_le_bytes(*c))
		.collect();
	Some((
		Name {
			parent: Parent,
			name: String::from_utf16_lossy(&Units),
		},
		Ns,
	))

}

pub fn runs(List: &[u8]) -> Option<Vec<(Option<u64>, u64)>> {

	let mut Out = Vec::new();
	let (mut I, mut Lcn) = (0usize, 0i64);
	while let Some(&Head) = List.get(I) {
		if Head == 0 {
			return Some(Out);
		}
		let (LenSize, OffSize) = ((Head & 0x0F) as usize, (Head >> 4) as usize);
		if LenSize == 0 || LenSize > 8 || OffSize > 8 {
			return None;
		}
		let LenBytes = List.get(I + 1..I + 1 + LenSize)?;
		let Count = LenBytes
			.iter()
			.rev()
			.fold(0u64, |V, B| (V << 8) | *B as u64);
		let Start = if OffSize == 0 {
			None
		} else {
			let OffBytes = List.get(I + 1 + LenSize..I + 1 + LenSize + OffSize)?;
			let mut Delta = OffBytes
				.iter()
				.rev()
				.fold(0i64, |V, B| (V << 8) | *B as i64);
			if OffBytes.last().is_some_and(|B| B & 0x80 != 0) {
				Delta -= 1i64 << (8 * OffSize);
			}
			Lcn = Lcn.checked_add(Delta)?;
			Some(u64::try_from(Lcn).ok()?)
		};
		Out.push((Start, Count));
		I += 1 + LenSize + OffSize;
	}
	None

}

pub fn data_runs(Rec: &[u8]) -> Option<Vec<(Option<u64>, u64)>> {

	let Used = (u32_at(Rec, 0x18)? as usize).min(Rec.len());
	let mut At = u16_at(Rec, 0x14)? as usize;
	while At + 16 <= Used {
		let Kind = u32_at(Rec, At)?;
		let Len = u32_at(Rec, At + 4)? as usize;
		if Kind == 0xFFFF_FFFFu32 || Len < 16 || At + Len > Used {
			return None;
		}
		let a = &Rec[At..At + Len];
		if Kind == ATTR_DATA && a[9] == 0 && a[8] != 0 {
			let Off = u16_at(a, 0x20)? as usize;
			return runs(a.get(Off..)?);
		}
		At += Len;
	}
	None

}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Entry {
	pub seq: u16,
	pub flags: u8,
	pub attrs: u32,
	pub size: u64,
	pub alloc: u64,
	pub modified: u64,
}

impl Entry {
	pub const USED: u8 = 1;
	pub const DIR: u8 = 2;
	const SIZED: u8 = 4;

	pub fn used(&self) -> bool {
		self.flags & Self::USED != 0
	}

	pub fn dir(&self) -> bool {
		self.flags & Self::DIR != 0
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
	pub record: u32,
	pub parent: u32,
	off: u32,
	len: u32,
}

#[derive(Default)]
pub struct Table {
	pub entries: Vec<Entry>,
	pub links: Vec<Link>,
	pool: String,
	pub dir_security: Vec<(u32, u32)>,
}

impl Table {
	pub fn add(&mut self, R: Record) {

		let Ok(Number) = u32::try_from(R.base.unwrap_or(R.number)) else {
			return;
		};
		let N = Number as usize;
		if self.entries.len() <= N {
			self.entries.resize(N + 1, Entry::default());
		}
		let E = &mut self.entries[N];
		if R.base.is_none() {
			E.seq = R.seq;
			E.flags |= Entry::USED | if R.dir { Entry::DIR } else { 0 };
			E.attrs = R.attrs;
			E.modified = R.modified;
			if R.has_size {
				E.size = R.size;
				E.alloc = R.alloc;
				E.flags |= Entry::SIZED;
			}
			if R.dir && R.security_id != 0 {
				self.dir_security.push((Number, R.security_id));
			}
		} else if R.has_size && E.flags & Entry::SIZED == 0 && E.size == 0 {
			E.size = R.size;
			E.alloc = R.alloc;
		}
		for Name in R.names {
			let Ok(Parent) = u32::try_from(Name.parent) else {
				continue;
			};
			let Off = self.pool.len() as u32;
			self.pool.push_str(&Name.name);
			self.links.push(Link {
				record: Number,
				parent: Parent,
				off: Off,
				len: Name.name.len() as u32,
			});
		}

	}

	pub fn name(&self, L: &Link) -> &str {
		&self.pool[L.off as usize..(L.off + L.len) as usize]
	}

	pub fn file_id(&self, Number: u32) -> u64 {
		Number as u64 | ((self.entries.get(Number as usize).map_or(0, |E| E.seq) as u64) << 48)
	}

	pub fn children(&self) -> (Vec<u32>, Vec<u32>) {

		let N = self.entries.len();
		let mut Starts = vec![0u32; N + 2];
		for L in &self.links {
			if (L.parent as usize) < N {
				Starts[L.parent as usize + 2] += 1;
			}
		}
		for I in 2..Starts.len() {
			Starts[I] += Starts[I - 1];
		}
		let mut Order = vec![0u32; Starts[N + 1] as usize];
		for (K, L) in self.links.iter().enumerate() {
			if (L.parent as usize) < N {
				let At = &mut Starts[L.parent as usize + 1];
				Order[*At as usize] = K as u32;
				*At += 1;
			}
		}
		Starts.pop();
		(Starts, Order)

	}

	pub fn memory(&self) -> usize {
		self.entries.capacity() * std::mem::size_of::<Entry>()
			+ self.links.capacity() * std::mem::size_of::<Link>()
			+ self.pool.capacity()
	}
}

pub fn read_volume(Volume: &str, Cancel: &std::sync::atomic::AtomicBool) -> std::io::Result<Table> {

	use std::io::{Error, ErrorKind};
	use std::os::windows::fs::{FileExt, OpenOptionsExt};
	let File = std::fs::OpenOptions::new()
		.read(true)
		.share_mode(7)
		.open(format!(r"\\.\{Volume}"))?;
	let mut Boot = Aligned::new(4096);
	File.seek_read(Boot.slice(4096), 0)?;
	let B = Boot::parse(Boot.slice(4096))
		.ok_or_else(|| Error::new(ErrorKind::InvalidData, "not an NTFS volume"))?;
	let Rs = B.record_size as usize;
	let FirstLen = Rs.div_ceil(B.bytes_per_sector as usize) * B.bytes_per_sector as usize;
	let mut First = Aligned::new(FirstLen.max(4096));
	File.seek_read(
		First.slice(FirstLen),
		B.mft_lcn * B.bytes_per_cluster as u64,
	)?;
	let Rec0 = &mut First.slice(FirstLen)[..Rs];
	if !fixup(Rec0, B.bytes_per_sector as usize) {
		return Err(Error::new(
			ErrorKind::InvalidData,
			"the MFT's first record is damaged",
		));
	}
	let Mft = parse_record(Rec0, 0).ok_or_else(|| {
		Error::new(
			ErrorKind::InvalidData,
			"the MFT's first record is not in use",
		)
	})?;
	let Pieces = data_runs(Rec0).ok_or_else(|| {
		Error::new(
			ErrorKind::InvalidData,
			"the MFT's data runs could not be read",
		)
	})?;
	let Cluster = B.bytes_per_cluster as u64;
	let Total = (Mft.size / Rs as u64) as usize;
	let mut T = Table { entries: vec![Entry::default(); Total], links: Vec::with_capacity(Total + Total / 8), pool: String::with_capacity(Total * 12), dir_security: Vec::new() };
	const CHUNK: usize = 16 << 20;
	let Sector = B.bytes_per_sector as usize;
	let (Tx, Rx) = std::sync::mpsc::sync_channel::<std::io::Result<(usize, Aligned, usize)>>(3);
	let ReadAll = move || -> std::io::Result<()> {
		let mut Number = 0usize;
		for (Start, Count) in Pieces {
			let mut Left = Count * Cluster;
			let mut At = Start.map(|S| S * Cluster);
			while Left > 0 && Number < Total {
				if Cancel.load(std::sync::atomic::Ordering::Relaxed) {
					return Err(Error::new(ErrorKind::Interrupted, "cancelled"));
				}
				let Len = (Left as usize).min(CHUNK);
				let Some(Pos) = At else {
					Number += Len / Rs;
					Left -= Len as u64;
					continue;
				};
				let mut Buf = Aligned::new(Len);
				let Got = File.seek_read(Buf.slice(Len), Pos)?;
				if Got == 0 {
					return Ok(());
				}
				let First = Number;
				Number += Got / Rs;
				if Tx.send(Ok((First, Buf, Got))).is_err() {
					return Ok(());
				}
				Left -= Got as u64;
				At = Some(Pos + Got as u64);
			}
		}
		Ok(())
	};
	std::thread::scope(|Sc| -> std::io::Result<()> {
		let Reader = Sc.spawn(ReadAll);
		for Piece in Rx {
			let (First, mut Buf, Got) = Piece?;
			use rayon::prelude::*;
			let Records: Vec<Record> = Buf
				.slice(Got)
				.par_chunks_exact_mut(Rs)
				.enumerate()
				.filter_map(|(I, Rec)| {
					let N = First + I;
					(N < Total && fixup(Rec, Sector)).then(|| parse_record(Rec, N as u64)).flatten()
				})
				.collect();
			for R in Records {
				T.add(R);
			}
		}
		Reader.join().unwrap_or_else(|E| std::panic::resume_unwind(E))
	})?;
	Ok(T)

}

struct Aligned {
	mem: Vec<u8>,
	start: usize,
}

impl Aligned {
	fn new(Len: usize) -> Aligned {

		let Mem = vec![0u8; Len + 4096];
		let Start = Mem.as_ptr().align_offset(4096);
		Aligned { mem: Mem, start: Start }

	}

	fn slice(&mut self, Len: usize) -> &mut [u8] {
		&mut self.mem[self.start..self.start + Len]
	}
}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	pub const ROOT: u64 = 5;

	pub fn make_record(Flags: u16, Base: u64, Attrs: &[(u32, Vec<u8>)]) -> Vec<u8> {

		let mut R = vec![0u8; 1024];
		R[0..4].copy_from_slice(b"FILE");
		R[4..6].copy_from_slice(&0x30u16.to_le_bytes());
		R[6..8].copy_from_slice(&3u16.to_le_bytes());
		R[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
		R[0x16..0x18].copy_from_slice(&Flags.to_le_bytes());
		R[0x20..0x28].copy_from_slice(&Base.to_le_bytes());
		let mut At = 0x38usize;
		for (Kind, a) in Attrs {
			R[At..At + a.len()].copy_from_slice(a);
			R[At..At + 4].copy_from_slice(&Kind.to_le_bytes());
			At += a.len();
		}
		R[At..At + 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
		R[0x18..0x1C].copy_from_slice(&((At + 8) as u32).to_le_bytes());
		R[0x30..0x32].copy_from_slice(&[0x0B, 0x0A]);
		for I in 1..=2 {
			let End = I * 512;
			let Real = [R[End - 2], R[End - 1]];
			R[0x30 + I * 2] = Real[0];
			R[0x30 + I * 2 + 1] = Real[1];
			R[End - 2] = 0x0B;
			R[End - 1] = 0x0A;
		}
		R

	}

	pub fn resident(Value: &[u8], NameLen: u8) -> Vec<u8> {

		let Len = (0x18 + Value.len()).div_ceil(8) * 8;
		let mut a = vec![0u8; Len];
		a[4..8].copy_from_slice(&(Len as u32).to_le_bytes());
		a[9] = NameLen;
		a[0x10..0x14].copy_from_slice(&(Value.len() as u32).to_le_bytes());
		a[0x14..0x16].copy_from_slice(&0x18u16.to_le_bytes());
		a[0x18..0x18 + Value.len()].copy_from_slice(Value);
		a

	}

	pub fn std_info(Created: u64, Modified: u64, Attrs: u32) -> Vec<u8> {

		let mut V = vec![0u8; 0x30];
		V[0..8].copy_from_slice(&Created.to_le_bytes());
		V[8..16].copy_from_slice(&Modified.to_le_bytes());
		V[0x20..0x24].copy_from_slice(&Attrs.to_le_bytes());
		resident(&V, 0)

	}

	pub fn file_name_attr(Parent: u64, Name: &str, Ns: u8) -> Vec<u8> {

		let Units: Vec<u16> = Name.encode_utf16().collect();
		let mut V = vec![0u8; 0x42 + Units.len() * 2];
		V[0..8].copy_from_slice(&(Parent | (7u64 << 48)).to_le_bytes());
		V[0x40] = Units.len() as u8;
		V[0x41] = Ns;
		for (I, U) in Units.iter().enumerate() {
			V[0x42 + I * 2..0x44 + I * 2].copy_from_slice(&U.to_le_bytes());
		}
		resident(&V, 0)

	}

	pub fn non_resident_data(Size: u64, StartVcn: u64, RunList: &[u8]) -> Vec<u8> {

		let Len = (0x40 + RunList.len()).div_ceil(8) * 8;
		let mut a = vec![0u8; Len];
		a[4..8].copy_from_slice(&(Len as u32).to_le_bytes());
		a[8] = 1;
		a[0x10..0x18].copy_from_slice(&StartVcn.to_le_bytes());
		a[0x20..0x22].copy_from_slice(&0x40u16.to_le_bytes());
		a[0x30..0x38].copy_from_slice(&Size.to_le_bytes());
		a[0x40..0x40 + RunList.len()].copy_from_slice(RunList);
		a

	}

	fn parse(mut Rec: Vec<u8>, Number: u64) -> Option<Record> {

		assert!(fixup(&mut Rec, 512), "the update sequence checks");
		parse_record(&Rec, Number)

	}

	#[test]
	fn a_boot_sector_tells_the_layout() {

		let mut B = vec![0u8; 512];
		B[3..11].copy_from_slice(b"NTFS    ");
		B[0x0B..0x0D].copy_from_slice(&512u16.to_le_bytes());
		B[0x0D] = 8;
		B[0x30..0x38].copy_from_slice(&786_432u64.to_le_bytes());
		B[0x40] = (-10i8) as u8;
		assert_eq!(
			Boot::parse(&B),
			Some(Boot {
				bytes_per_sector: 512,
				bytes_per_cluster: 4096,
				mft_lcn: 786_432,
				record_size: 1024
			})
		);
		B[0x0D] = 0xF4;
		assert_eq!(
			Boot::parse(&B).map(|x| x.bytes_per_cluster),
			Some(2 * 1024 * 1024)
		);
		B[3] = b'F';
		assert_eq!(Boot::parse(&B), None, "another file system");

	}

	#[test]
	fn a_damaged_sector_is_refused() {

		let mut Rec = make_record(FLAG_IN_USE, 0, &[]);
		Rec[1023] ^= 0xFF;
		assert!(!fixup(&mut Rec, 512));

	}

	#[test]
	fn a_file_gives_its_name_folder_size_and_dates() {

		let Rec = make_record(
			FLAG_IN_USE,
			0,
			&[
				(ATTR_STANDARD_INFORMATION, std_info(111, 222, 0x20)),
				(
					ATTR_FILE_NAME,
					file_name_attr(ROOT, "RAPOR~1.TXT", 2u8),
				),
				(ATTR_FILE_NAME, file_name_attr(ROOT, "rapor 2026.txt", 1)),
				(ATTR_DATA, resident(b"hello", 0)),
			],
		);
		let R = parse(Rec, 40).unwrap();
		assert_eq!(
			R.names,
			vec![Name {
				parent: ROOT,
				name: "rapor 2026.txt".into()
			}],
			"the short name is left out"
		);
		assert_eq!(
			(R.size, R.created, R.modified, R.attrs, R.dir),
			(5, 111, 222, 0x20, false)
		);

	}

	#[test]
	fn hard_links_and_folders_and_streams() {

		let Rec = make_record(
			FLAG_IN_USE | FLAG_DIRECTORY,
			0,
			&[
				(ATTR_FILE_NAME, file_name_attr(ROOT, "Belgeler", 1)),
				(ATTR_FILE_NAME, file_name_attr(9, "Docs", 0)),
			],
		);
		let R = parse(Rec, 41).unwrap();
		assert!(R.dir);
		assert_eq!(R.names.len(), 2, "both links");
		let Rec = make_record(
			FLAG_IN_USE,
			0,
			&[
				(ATTR_FILE_NAME, file_name_attr(ROOT, "film.mkv", 1)),
				(ATTR_DATA, resident(b"ZoneId=3", 15)),
				(
					ATTR_DATA,
					non_resident_data(4_000_000_000, 0, &[0x11, 0x10, 0x20, 0x00]),
				),
			],
		);
		assert_eq!(parse(Rec, 42).unwrap().size, 4_000_000_000);

	}

	#[test]
	fn the_size_on_disk_is_the_clusters_given_or_in_use() {

		let File = |Data: Vec<u8>| {
			let Rec = make_record(FLAG_IN_USE, 0, &[(ATTR_FILE_NAME, file_name_attr(ROOT, "a.bin", 1)), (ATTR_DATA, Data)]);
			let R = parse(Rec, 41).unwrap();
			(R.size, R.alloc)
		};
		assert_eq!(File(resident(&[7u8; 100], 0)), (100, 104));
		let mut Plain = non_resident_data(5000, 0, &[0x11, 0x02, 0x10, 0x00]);
		Plain[0x28..0x30].copy_from_slice(&8192u64.to_le_bytes());
		assert_eq!(File(Plain), (5000, 8192));
		let mut Packed = vec![0u8; 0x50];
		Packed[4..8].copy_from_slice(&0x50u32.to_le_bytes());
		Packed[8] = 1;
		Packed[0x0C..0x0E].copy_from_slice(&0x0001u16.to_le_bytes());
		Packed[0x20..0x22].copy_from_slice(&0x48u16.to_le_bytes());
		Packed[0x28..0x30].copy_from_slice(&65536u64.to_le_bytes());
		Packed[0x30..0x38].copy_from_slice(&60000u64.to_le_bytes());
		Packed[0x40..0x48].copy_from_slice(&12288u64.to_le_bytes());
		assert_eq!(File(Packed), (60000, 12288));

	}

	#[test]
	fn a_free_record_is_nothing() {
		assert_eq!(
			parse(
				make_record(
					0,
					0,
					&[(ATTR_FILE_NAME, file_name_attr(ROOT, "gone.txt", 1))]
				),
				43
			),
			None
		);
	}

	#[test]
	fn extension_records_are_merged_into_their_base() {

		let mut T = Table::default();
		T.add(
			parse(
				make_record(
					FLAG_IN_USE,
					50,
					&[
						(
							ATTR_DATA,
							non_resident_data(9_999, 0, &[0x11, 0x01, 0x05, 0x00]),
						),
						(ATTR_FILE_NAME, file_name_attr(9, "link.bin", 1)),
					],
				),
				49,
			)
			.unwrap(),
		);
		T.add(
			parse(
				make_record(
					FLAG_IN_USE,
					0,
					&[
						(ATTR_STANDARD_INFORMATION, std_info(1, 2, 0x20)),
						(ATTR_FILE_NAME, file_name_attr(ROOT, "big.bin", 1)),
					],
				),
				50,
			)
			.unwrap(),
		);
		assert_eq!(
			T.entries[50],
			Entry {
				seq: 0,
				flags: Entry::USED,
				attrs: 0x20,
				size: 9_999,
				alloc: 0,
				modified: 2
			}
		);
		assert!(
			!T.entries[49].used(),
			"the extension is no entry of its own"
		);
		let Names: Vec<_> = T
			.links
			.iter()
			.map(|L| (L.record, L.parent, T.name(L)))
			.collect();
		assert_eq!(
			Names,
			vec![(50, 9, "link.bin"), (50, ROOT as u32, "big.bin")]
		);
		let (Starts, Order) = T.children();
		let RootChildren: Vec<_> = Order
			[Starts[ROOT as usize] as usize..Starts[ROOT as usize + 1] as usize]
			.iter()
			.map(|&K| T.name(&T.links[K as usize]))
			.collect();
		assert_eq!(RootChildren, vec!["big.bin"]);

	}

	#[test]
	fn data_runs_decode_relative_and_sparse_pieces() {

		assert_eq!(
			runs(&[0x11, 0x10, 0x20, 0x11, 0x08, 0xF0, 0x01, 0x04, 0x00]),
			Some(vec![(Some(0x20), 0x10), (Some(0x10), 0x08), (None, 4)])
		);
		assert_eq!(runs(&[0x11, 0x10]), None, "cut short");
		let Rec = make_record(
			FLAG_IN_USE,
			0,
			&[(
				ATTR_DATA,
				non_resident_data(1 << 20, 0, &[0x21, 0x40, 0x00, 0x01, 0x00]),
			)],
		);
		let mut Rec = Rec;
		assert!(fixup(&mut Rec, 512));
		assert_eq!(data_runs(&Rec), Some(vec![(Some(0x100), 0x40)]));

	}
}
