use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::{Tr, cell, esc, table};

fn u16le(b: &[u8], At: usize) -> Option<u16> {
	Some(u16::from_le_bytes(b.get(At..At + 2)?.try_into().ok()?))
}
fn u32le(b: &[u8], At: usize) -> Option<u32> {
	Some(u32::from_le_bytes(b.get(At..At + 4)?.try_into().ok()?))
}
fn u64le(b: &[u8], At: usize) -> Option<u64> {
	Some(u64::from_le_bytes(b.get(At..At + 8)?.try_into().ok()?))
}

fn filetime_ms(Ft: u64) -> i64 {
	(Ft / 10_000) as i64 - 11_644_473_600_000
}

fn utf16le(b: &[u8]) -> String {

	let Units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
	String::from_utf16_lossy(&Units)

}

#[derive(Debug, Clone, PartialEq)]
enum Value {
	Null,
	Int(i64),
	Real(f64),
	Text(String),
	Blob(usize),
}

impl Value {
	fn show(&self) -> String {
		match self {
			Value::Null => String::new(),
			Value::Int(I) => I.to_string(),
			Value::Real(F) => F.to_string(),
			Value::Text(S) => {
				let Short: String = S.chars().take(80).collect();
				if Short.len() < S.len() { format!("{Short}…") } else { Short }
			}
			Value::Blob(N) => format!("[{N} B]"),
		}
	}
}

struct Db {
	file: File,
	page_size: usize,
	usable: usize,
	encoding: u32,
	pages: u32,
	budget: u32,
}

fn varint(b: &[u8]) -> (u64, usize) {

	let mut V = 0u64;
	for (I, &Byte) in b.iter().take(9).enumerate() {
		if I == 8 {
			return ((V << 8) | Byte as u64, 9);
		}
		V = (V << 7) | (Byte & 0x7f) as u64;
		if Byte & 0x80 == 0 {
			return (V, I + 1);
		}
	}
	(V, b.len().min(9))

}

impl Db {
	fn open(path: &Path) -> Result<Db> {

		let mut file = File::open(path)?;
		let mut H = [0u8; 100];
		file.read_exact(&mut H).context(crate::tr::tr("SQLite veritabanı okunamadı"))?;
		if &H[..16] != b"SQLite format 3\0" {
			bail!(crate::tr::tr("SQLite veritabanı değil"));
		}
		let PageSize = match u16::from_be_bytes([H[16], H[17]]) {
			1 => 65536,
			N => N as usize,
		};
		if PageSize < 512 || !PageSize.is_power_of_two() {
			bail!(crate::tr::tr("SQLite veritabanı okunamadı"));
		}
		let Len = file.metadata()?.len();
		Ok(Db { file, page_size: PageSize, usable: PageSize - H[20] as usize, encoding: u32::from_be_bytes([H[56], H[57], H[58], H[59]]), pages: (Len / PageSize as u64) as u32, budget: 20_000 })

	}

	fn page(&mut self, N: u32) -> Result<Vec<u8>> {

		if N == 0 || N > self.pages || self.budget == 0 {
			bail!(crate::tr::tr("SQLite veritabanı okunamadı"));
		}
		self.budget -= 1;
		let mut Buf = vec![0u8; self.page_size];
		self.file.seek(SeekFrom::Start((N as u64 - 1) * self.page_size as u64))?;
		self.file.read_exact(&mut Buf)?;
		Ok(Buf)

	}

	fn text(&self, b: &[u8]) -> String {
		match self.encoding {
			2 => utf16le(b),
			3 => String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
			_ => String::from_utf8_lossy(b).into_owned(),
		}
	}

	fn payload(&mut self, Page: &[u8], At: usize, Len: usize) -> Result<Vec<u8>> {

		let U = self.usable;
		let X = U - 35;
		let Local = if Len <= X {
			Len
		} else {
			let M = ((U - 12) * 32 / 255) - 23;
			let K = M + (Len - M) % (U - 4);
			if K <= X { K } else { M }
		};
		let mut Out = Page.get(At..At + Local).context(crate::tr::tr("SQLite veritabanı okunamadı"))?.to_vec();
		if Local < Len {
			let mut Next = u32::from_be_bytes(Page.get(At + Local..At + Local + 4).context(crate::tr::tr("SQLite veritabanı okunamadı"))?.try_into()?);
			let Want = Len.min(MAX_PAYLOAD);
			while Next != 0 && Out.len() < Want {
				let P = self.page(Next)?;
				Next = u32::from_be_bytes([P[0], P[1], P[2], P[3]]);
				let Take = (Want - Out.len()).min(U - 4);
				Out.extend_from_slice(&P[4..4 + Take]);
			}
		}
		Ok(Out)

	}

	fn record(&self, Payload: &[u8]) -> Vec<Value> {

		let (Hdr, N) = varint(Payload);
		let Hdr = (Hdr as usize).min(Payload.len());
		let mut Types = Vec::new();
		let mut At = N;
		while At < Hdr {
			let (T, Used) = varint(&Payload[At..]);
			Types.push(T);
			At += Used;
		}
		let mut Body = Hdr;
		let mut Out = Vec::with_capacity(Types.len());
		for T in Types {
			let Int = |Len: usize, Body: usize| -> Value {
				let Some(b) = Payload.get(Body..Body + Len) else { return Value::Null };
				let mut V: i64 = if b.first().is_some_and(|X| X & 0x80 != 0) { -1 } else { 0 };
				for &X in b {
					V = (V << 8) | X as i64;
				}
				Value::Int(V)
			};
			let (Value, Len) = match T {
				0 => (Value::Null, 0),
				1 => (Int(1, Body), 1),
				2 => (Int(2, Body), 2),
				3 => (Int(3, Body), 3),
				4 => (Int(4, Body), 4),
				5 => (Int(6, Body), 6),
				6 => (Int(8, Body), 8),
				7 => (Payload.get(Body..Body + 8).map_or(Value::Null, |b| Value::Real(f64::from_be_bytes(b.try_into().unwrap_or([0; 8])))), 8),
				8 => (Value::Int(0), 0),
				9 => (Value::Int(1), 0),
				T if T >= 12 && T % 2 == 0 => {
					let Len = ((T - 12) / 2) as usize;
					(Value::Blob(Len), Len)
				}
				T if T >= 13 => {
					let Len = ((T - 13) / 2) as usize;
					(Payload.get(Body..Body + Len).map_or(Value::Null, |b| Value::Text(self.text(b))), Len)
				}
				_ => (Value::Null, 0),
			};
			Out.push(Value);
			Body += Len;
		}
		Out

	}

	fn table(&mut self, Root: u32, First: usize, Row: &mut dyn FnMut(i64, Vec<Value>)) -> Result<u64> {

		let mut Count = 0u64;
		let mut Stack = vec![Root];
		while let Some(N) = Stack.pop() {
			let Page = self.page(N)?;
			let H = if N == 1 { 100 } else { 0 };
			let Kind = Page[H];
			let Cells = u16::from_be_bytes([Page[H + 3], Page[H + 4]]) as usize;
			let Ptrs = H + if Kind == 5 { 12 } else { 8 };
			let CellAt = |I: usize| Page.get(Ptrs + I * 2..Ptrs + I * 2 + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize);
			match Kind {
				5 => {
					Stack.push(u32::from_be_bytes([Page[H + 8], Page[H + 9], Page[H + 10], Page[H + 11]]));
					for I in (0..Cells).rev() {
						if let Some(b) = CellAt(I).and_then(|At| Page.get(At..At + 4)) {
							Stack.push(u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
						}
					}
				}
				13 => {
					for I in 0..Cells {
						if (Count as usize) < First {
							if let Some(At) = CellAt(I).filter(|At| *At < Page.len()) {
								let (Len, a) = varint(&Page[At..]);
								let (Rowid, b) = varint(&Page[(At + a).min(Page.len())..]);
								if let Ok(Payload) = self.payload(&Page, At + a + b, Len as usize) {
									let Values = self.record(&Payload);
									Row(Rowid as i64, Values);
								}
							}
						}
						Count += 1;
					}
				}
				_ => {}
			}
		}
		Ok(Count)

	}
}

fn columns(Sql: &str) -> (Vec<String>, Option<usize>) {

	let Some(Open) = Sql.find('(') else { return (Vec::new(), None) };
	let End = Sql.rfind(')').filter(|&E| E > Open).unwrap_or(Sql.len());
	let Body = &Sql[Open + 1..End];
	let mut Parts = Vec::new();
	let (mut Depth, mut Start) = (0i32, 0usize);
	for (I, c) in Body.char_indices() {
		match c {
			'(' => Depth += 1,
			')' => Depth -= 1,
			',' if Depth == 0 => {
				Parts.push(&Body[Start..I]);
				Start = I + 1;
			}
			_ => {}
		}
	}
	Parts.push(&Body[Start..]);
	let mut Names = Vec::new();
	let mut Rowid = None;
	for P in Parts {
		let P = P.trim();
		let First = P.split_whitespace().next().unwrap_or("");
		if matches!(First.to_ascii_uppercase().as_str(), "PRIMARY" | "UNIQUE" | "CHECK" | "FOREIGN" | "CONSTRAINT" | "") {
			continue;
		}
		let Upper = P.to_ascii_uppercase();
		if Upper.contains("INTEGER PRIMARY KEY") {
			Rowid = Some(Names.len());
		}
		Names.push(First.trim_matches(['"', '`', '[', ']', '\'']).to_string());
	}
	(Names, Rowid)

}

const MAX_PAYLOAD: usize = 1 << 20;

pub(super) fn sqlite(path: &Path, tr: Tr) -> Result<String> {

	let mut Db = Db::open(path)?;
	let mut Schema: Vec<Vec<Value>> = Vec::new();
	Db.table(1, 2000, &mut |_, V| Schema.push(V))?;
	let text = |V: Option<&Value>| match V {
		Some(Value::Text(S)) => S.clone(),
		_ => String::new(),
	};
	let Tables: Vec<(String, u32, String)> = Schema
		.iter()
		.filter(|R| text(R.first()) == "table")
		.map(|R| (text(R.get(1)), match R.get(3) { Some(Value::Int(N)) => *N as u32, _ => 0 }, text(R.get(4))))
		.collect();
	let Others = Schema.len() - Tables.len();
	let mut Out = format!("**SQLite** · {} {} · {} {} · {} {}\n\n", Tables.len(), tr("tablo"), Db.pages, tr("sayfa"), Db.page_size, tr("bayt/sayfa"));
	if Others > 0 {
		Out.push_str(&format!("{Others} {}\n\n", tr("dizin, görünüm ve tetikleyici")));
	}
	for (Name, Root, Sql) in Tables.iter().take(40usize) {
		let (Names, RowidCol) = columns(Sql);
		let mut Rows: Vec<Vec<String>> = vec![Names.clone()];
		let Count = if *Root == 0 {
			None
		} else {
			Db.table(*Root, 8usize, &mut |Rowid, Values| {
				let mut R: Vec<String> = Values.iter().map(Value::show).collect();
				if let Some(c) = RowidCol.filter(|c| *c < R.len()) {
					R[c] = Rowid.to_string();
				}
				Rows.push(R);
			})
			.ok()
		};
		Out.push_str(&match Count {
			Some(N) => format!("## {} · {N} {}\n\n", esc(Name), tr("satır")),
			None => format!("## {}\n\n", esc(Name)),
		});
		Out.push_str(&table(&Rows));
		if Count.is_some_and(|N| N as usize > 8usize) {
			Out.push_str("\n*…*\n");
		}
		Out.push('\n');
	}
	if Tables.len() > 40usize {
		Out.push_str("*…*\n");
	}
	Ok(Out)

}

fn exception_name(Code: u32) -> &'static str {
	match Code {
		0xC000_0005 => "Access violation",
		0x8000_0003 => "Breakpoint",
		0xC000_00FD => "Stack overflow",
		0xC000_0409 => "Stack buffer overrun / fail fast",
		0xC000_0374 => "Heap corruption",
		0xC000_0094 => "Integer division by zero",
		0xC000_001D => "Illegal instruction",
		0xC000_0096 => "Privileged instruction",
		0xE06D_7363 => "C++ exception",
		0xE043_4352 => ".NET exception",
		0xC000_0420 => "Assertion failure",
		0xC000_0135 => "DLL not found",
		0x4000_0015 => "Fatal app exit (abort)",
		_ => "",
	}
}

pub(super) fn minidump(path: &Path, tr: Tr) -> Result<String> {

	let mut F = File::open(path)?;
	let Len = F.metadata()?.len();
	let mut Head = vec![0u8; Len.min(8 << 20) as usize];
	F.read_exact(&mut Head)?;
	if !Head.starts_with(b"MDMP") {
		bail!(crate::tr::tr("Bellek dökümü okunamadı"));
	}
	let ReadAt = |F: &mut File, At: u64, N: usize| -> Option<Vec<u8>> {
		if At.checked_add(N as u64)? > Len {
			return None;
		}
		let mut b = vec![0u8; N];
		F.seek(SeekFrom::Start(At)).ok()?;
		F.read_exact(&mut b).ok()?;
		Some(b)
	};
	let StringAt = |F: &mut File, Rva: u32| -> String {
		let N = ReadAt(F, Rva as u64, 4).and_then(|b| u32le(&b, 0)).unwrap_or(0).min(2048) as usize;
		ReadAt(F, Rva as u64 + 4, N).map(|b| utf16le(&b)).unwrap_or_default()
	};
	let Streams = u32le(&Head, 8).unwrap_or(0).min(256) as usize;
	let Dir = u32le(&Head, 12).unwrap_or(0) as usize;
	let Time = u32le(&Head, 20).unwrap_or(0);
	let Stream = |Kind: u32| -> Option<(u32, u32)> {
		(0..Streams).find_map(|I| {
			let At = Dir + I * 12;
			(u32le(&Head, At)? == Kind).then_some((u32le(&Head, At + 4)?, u32le(&Head, At + 8)?))
		})
	};
	let mut Rows: Vec<Vec<String>> = vec![vec![tr("Özellik"), tr("Değer")]];
	let mut Add = |K: String, V: String| {
		if !V.is_empty() {
			Rows.push(vec![K, V]);
		}
	};
	let mut Modules: Vec<(u64, u32, String)> = Vec::new();
	if let Some((Size, Rva)) = Stream(4) {
		if let Some(List) = ReadAt(&mut F, Rva as u64, Size as usize) {
			let N = u32le(&List, 0).unwrap_or(0).min(4096) as usize;
			for I in 0..N {
				let At = 4 + I * 108;
				let (Some(Base), Some(Sz), Some(NameRva)) = (u64le(&List, At), u32le(&List, At + 8), u32le(&List, At + 20)) else { break };
				Modules.push((Base, Sz, StringAt(&mut F, NameRva)));
			}
		}
	}
	let Short = |P: &str| P.rsplit(['\\', '/']).next().unwrap_or(P).to_string();
	if let Some((_, _, Name)) = Modules.first() {
		Add(tr("İşlem"), Short(Name));
	}
	if Time != 0 {
		Add(tr("Zaman"), fw_core::format::datetime_full(Time as i64 * 1000));
	}
	if let Some((_, Rva)) = Stream(7) {
		let At = Rva as usize;
		let Arch = match u16le(&Head, At) {
			Some(9) => "x64",
			Some(0) => "x86",
			Some(12) => "ARM64",
			Some(5) => "ARM",
			_ => "?",
		};
		let Cpus = Head.get(At + 6).copied().unwrap_or(0);
		if let (Some(Major), Some(Minor), Some(Build)) = (u32le(&Head, At + 8), u32le(&Head, At + 12), u32le(&Head, At + 16)) {
			Add(tr("Sistem"), format!("Windows {Major}.{Minor}.{Build} · {Arch} · {Cpus} {}", tr("işlemci")));
		}
	}
	if let Some((_, Rva)) = Stream(6) {
		let At = Rva as usize;
		if let (Some(Code), Some(Addr)) = (u32le(&Head, At + 8), u64le(&Head, At + 24)) {
			let Name = exception_name(Code);
			Add(tr("Hata"), if Name.is_empty() { format!("0x{Code:08X}") } else { format!("0x{Code:08X} ({Name})") });
			let Place = Modules
				.iter()
				.find(|(Base, Size, _)| Addr >= *Base && Addr < *Base + *Size as u64)
				.map_or_else(|| format!("0x{Addr:X}"), |(Base, _, Name)| format!("{} + 0x{:X}", Short(Name), Addr - Base));
			Add(tr("Hatanın yeri"), Place);
		}
	}
	if let Some((_, Rva)) = Stream(3) {
		if let Some(N) = u32le(&Head, Rva as usize) {
			Add(tr("İş parçacıkları"), N.to_string());
		}
	}
	Add(tr("Boyut"), fw_core::format::size(Len));
	let mut Out = table(&Rows);
	if !Modules.is_empty() {
		Out.push_str(&format!("\n## {} · {}\n\n", tr("Modüller"), Modules.len()));
		for (_, _, Name) in Modules.iter().take(200) {
			Out.push_str(&format!("- {}\n", cell(&Short(Name))));
		}
		if Modules.len() > 200 {
			Out.push_str("- …\n");
		}
	}
	Ok(Out)

}

#[cfg(windows)]
#[link(name = "ntdll")]
unsafe extern "system" {
	fn RtlGetCompressionWorkSpaceSize(format: u16, buffer_size: *mut u32, fragment_size: *mut u32) -> i32;
	fn RtlDecompressBufferEx(format: u16, out: *mut u8, out_size: u32, input: *const u8, in_size: u32, final_size: *mut u32, workspace: *mut core::ffi::c_void) -> i32;
}

#[cfg(windows)]
fn prefetch_bytes(Raw: Vec<u8>) -> Result<Vec<u8>> {

	if !Raw.starts_with(b"MAM") {
		return Ok(Raw);
	}

	let Size = u32le(&Raw, 4).context(crate::tr::tr("Prefetch dosyası okunamadı"))?;
	if Size > 64 << 20 {
		bail!(crate::tr::tr("Prefetch dosyası okunamadı"));
	}
	let mut Out = vec![0u8; Size as usize];
	let (mut Ws, mut Frag, mut Done) = (0u32, 0u32, 0u32);
	unsafe {
		if RtlGetCompressionWorkSpaceSize(4u16, &mut Ws, &mut Frag) != 0 {
			bail!(crate::tr::tr("Prefetch dosyası açılamadı"));
		}
		let mut Workspace = vec![0u8; Ws as usize];
		let St = RtlDecompressBufferEx(4u16, Out.as_mut_ptr(), Size, Raw[8..].as_ptr(), (Raw.len() - 8) as u32, &mut Done, Workspace.as_mut_ptr().cast());
		if St != 0 {
			bail!(crate::tr::tr("Prefetch dosyası açılamadı"));
		}
	}
	Out.truncate(Done as usize);
	Ok(Out)

}

#[cfg(not(windows))]
fn prefetch_bytes(Raw: Vec<u8>) -> Result<Vec<u8>> {

	if Raw.starts_with(b"MAM") {
		bail!(crate::tr::tr("Prefetch dosyası açılamadı"));
	}
	Ok(Raw)

}

fn prefetch_parse(b: &[u8]) -> Result<(String, u32, Vec<i64>, Vec<String>)> {

	if b.get(4..8) != Some(b"SCCA") {
		bail!(crate::tr::tr("Prefetch dosyası okunamadı"));
	}
	let Version = u32le(b, 0).unwrap_or(0);
	let Name = utf16le(b.get(16..76).unwrap_or(&[]));
	let Name = Name.split('\0').next().unwrap_or("").to_string();
	let (TimesAt, TimesN, CountAt) = match Version {
		17 => (120, 1, 144),
		23 => (128, 1, 152),
		26 => (128, 8, 208),
		_ => (128, 8, if u32le(b, 84) == Some(296) { 200 } else { 208 }),
	};
	let Times: Vec<i64> = (0..TimesN).filter_map(|I| u64le(b, TimesAt + I * 8)).filter(|T| *T != 0).map(filetime_ms).collect();
	let Count = u32le(b, CountAt).unwrap_or(0);
	let (NamesAt, NamesLen) = (u32le(b, 100).unwrap_or(0) as usize, u32le(b, 104).unwrap_or(0) as usize);
	let Files: Vec<String> = b.get(NamesAt..NamesAt.saturating_add(NamesLen)).map(utf16le).unwrap_or_default().split('\0').filter(|S| !S.is_empty()).map(str::to_string).collect();
	Ok((Name, Count, Times, Files))

}

pub(super) fn prefetch(path: &Path, tr: Tr) -> Result<String> {

	let Raw = super::read_limited(path, 32 << 20)?;
	let (Name, Count, Times, Files) = prefetch_parse(&prefetch_bytes(Raw)?)?;
	let mut Rows: Vec<Vec<String>> = vec![vec![tr("Özellik"), tr("Değer")], vec![tr("Program"), Name], vec![tr("Çalıştırılma sayısı"), Count.to_string()]];
	for (I, T) in Times.iter().enumerate() {
		Rows.push(vec![if I == 0 { tr("Son çalıştırma") } else { String::new() }, fw_core::format::datetime_full(*T)]);
	}
	let mut Out = table(&Rows);
	Out.push_str(&format!("\n## {} · {}\n\n", tr("Yüklediği dosyalar"), Files.len()));
	for F in Files.iter().take(300) {
		Out.push_str(&format!("- {}\n", cell(F)));
	}
	if Files.len() > 300 {
		Out.push_str("- …\n");
	}
	Ok(Out)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn same(S: &'static str) -> String {
		S.to_string()
	}

	#[test]
	fn variable_length_integers_and_columns() {

		assert_eq!(varint(&[0x7f]), (127, 1));
		assert_eq!(varint(&[0x81, 0x00]), (128, 2));
		assert_eq!(varint(&[0xff; 9]), (u64::MAX, 9));
		let (Names, Rowid) = columns("CREATE TABLE \"kişi\" (id INTEGER PRIMARY KEY, \"ad\" TEXT NOT NULL, puan REAL DEFAULT (1.5), PRIMARY KEY (id), CHECK (puan > 0))");
		assert_eq!(Names, vec!["id", "ad", "puan"]);
		assert_eq!(Rowid, Some(0));
		assert_eq!(columns("CREATE TABLE t) (a, b").0, vec!["a", "b"]);
		assert_eq!(columns(")(").0, Vec::<String>::new());

	}

	#[test]
	fn a_looping_overflow_chain_reads_a_bounded_amount() {

		const PAGE: usize = 512;
		let mut file = vec![0u8; PAGE * 2];
		file[PAGE..PAGE + 4].copy_from_slice(&2u32.to_be_bytes());
		let P = std::env::temp_dir().join(format!("fw-sqlite-loop-{}.db", std::process::id()));
		std::fs::write(&P, &file).unwrap();
		let mut Db = Db { file: File::open(&P).unwrap(), page_size: PAGE, usable: PAGE, encoding: 1, pages: 2, budget: 20_000 };
		let Local = ((PAGE - 12) * 32 / 255) - 23;
		let mut Cell = vec![b'x'; Local];
		Cell.extend_from_slice(&2u32.to_be_bytes());
		let Out = Db.payload(&Cell, 0, 1 << 40);
		let _ = std::fs::remove_file(&P);
		let Out = Out.unwrap();
		assert_eq!(Out.len(), MAX_PAYLOAD);
		assert!(20_000 - Db.budget <= (MAX_PAYLOAD / (PAGE - 4)) as u32 + 1, "{} pages read", 20_000 - Db.budget);

	}

	#[test]
	fn sqlite_tables_and_rows() {

		fn vi(N: u64) -> Vec<u8> {
			if N < 128 { vec![N as u8] } else { vec![(N >> 7) as u8 | 0x80, (N & 0x7f) as u8] }
		}
		fn record(Values: &[(u64, Vec<u8>)]) -> Vec<u8> {

			let Types: Vec<u8> = Values.iter().flat_map(|(T, _)| vi(*T)).collect();
			let mut R = vec![Types.len() as u8 + 1];
			R.extend(Types);
			for (_, b) in Values {
				R.extend_from_slice(b);
			}
			R

		}
		fn text(S: &str) -> (u64, Vec<u8>) {
			(13 + 2 * S.len() as u64, S.as_bytes().to_vec())
		}
		fn leaf(Page: &mut [u8], H: usize, Cells: &[(u8, Vec<u8>)]) {

			let Size = Page.len();
			Page[H] = 13;
			Page[H + 3..H + 5].copy_from_slice(&(Cells.len() as u16).to_be_bytes());
			let mut End = Size;
			for (I, (Rowid, Rec)) in Cells.iter().enumerate() {
				let Cell: Vec<u8> = [vec![Rec.len() as u8, *Rowid], Rec.clone()].concat();
				End -= Cell.len();
				Page[End..End + Cell.len()].copy_from_slice(&Cell);
				Page[H + 8 + I * 2..H + 10 + I * 2].copy_from_slice(&(End as u16).to_be_bytes());
			}

		}
		const PAGE: usize = 512;
		let mut Db = vec![0u8; PAGE * 2];
		Db[..16].copy_from_slice(b"SQLite format 3\0");
		Db[16..18].copy_from_slice(&(PAGE as u16).to_be_bytes());
		Db[56..60].copy_from_slice(&1u32.to_be_bytes());
		let Sql = "CREATE TABLE notlar (id INTEGER PRIMARY KEY, ad TEXT, puan INT)";
		let Schema = record(&[text("table"), text("notlar"), text("notlar"), (1, vec![2]), text(Sql)]);
		let (First, Second) = Db.split_at_mut(PAGE);
		leaf(First, 100, &[(1, Schema)]);
		leaf(Second, 0, &[(7, record(&[(0, vec![]), text("Özer"), (1, vec![90])])), (9, record(&[(0, vec![]), text("a|b"), (2, vec![0xff, 0xfe])]))]);
		let P = std::env::temp_dir().join(format!("fw-sqlite-{}.db", std::process::id()));
		std::fs::write(&P, &Db).unwrap();
		let Md = sqlite(&P, &same).unwrap();
		let _ = std::fs::remove_file(&P);
		assert!(Md.starts_with("**SQLite** · 1 tablo · 2 sayfa · 512 bayt/sayfa\n\n## notlar · 2 satır\n\n"), "{Md}");
		assert!(Md.contains("| id | ad | puan |\n| --- | --- | --- |\n| 7 | Özer | 90 |\n| 9 | a\\|b | -2 |\n"), "{Md}");

	}

	#[test]
	fn crash_dump_summary() {

		let mut D = vec![0u8; 0x400];
		D[..4].copy_from_slice(b"MDMP");
		D[8..12].copy_from_slice(&3u32.to_le_bytes());
		D[12..16].copy_from_slice(&0x20u32.to_le_bytes());
		D[20..24].copy_from_slice(&1_794_000_000u32.to_le_bytes());
		let mut Entry = |I: usize, Kind: u32, Size: u32, Rva: u32| {
			let At = 0x20 + I * 12;
			D[At..At + 4].copy_from_slice(&Kind.to_le_bytes());
			D[At + 4..At + 8].copy_from_slice(&Size.to_le_bytes());
			D[At + 8..At + 12].copy_from_slice(&Rva.to_le_bytes());
		};
		Entry(0, 7, 56, 0x80);
		Entry(1, 6, 168, 0x100);
		Entry(2, 4, 4 + 108, 0x200);
		D[0x80..0x82].copy_from_slice(&9u16.to_le_bytes());
		D[0x86] = 16;
		D[0x88..0x8c].copy_from_slice(&10u32.to_le_bytes());
		D[0x90..0x94].copy_from_slice(&26100u32.to_le_bytes());
		D[0x108..0x10c].copy_from_slice(&0xC000_0005u32.to_le_bytes());
		D[0x118..0x120].copy_from_slice(&0x7ff6_0000_1234u64.to_le_bytes());
		D[0x200..0x204].copy_from_slice(&1u32.to_le_bytes());
		D[0x204..0x20c].copy_from_slice(&0x7ff6_0000_0000u64.to_le_bytes());
		D[0x20c..0x210].copy_from_slice(&0x10000u32.to_le_bytes());
		D[0x218..0x21c].copy_from_slice(&0x300u32.to_le_bytes());
		let Name: Vec<u8> = r"C:\Program Files\x\oyun.exe".encode_utf16().flat_map(u16::to_le_bytes).collect();
		D[0x300..0x304].copy_from_slice(&(Name.len() as u32).to_le_bytes());
		D[0x304..0x304 + Name.len()].copy_from_slice(&Name);
		let P = std::env::temp_dir().join(format!("fw-dump-{}.dmp", std::process::id()));
		std::fs::write(&P, &D).unwrap();
		let Md = minidump(&P, &same).unwrap();
		let _ = std::fs::remove_file(&P);
		assert!(Md.contains("| İşlem | oyun.exe |"), "{Md}");
		assert!(Md.contains("| Sistem | Windows 10.0.26100 · x64 · 16 işlemci |"), "{Md}");
		assert!(Md.contains("| Hata | 0xC0000005 (Access violation) |"), "{Md}");
		assert!(Md.contains("| Hatanın yeri | oyun.exe + 0x1234 |"), "{Md}");
		assert!(Md.contains("## Modüller · 1\n\n- oyun.exe\n"), "{Md}");

	}

	#[test]
	fn prefetch_summary() {

		let mut b = vec![0u8; 0x400];
		b[..4].copy_from_slice(&30u32.to_le_bytes());
		b[4..8].copy_from_slice(b"SCCA");
		let Name: Vec<u8> = "NOTEPAD.EXE".encode_utf16().flat_map(u16::to_le_bytes).collect();
		b[16..16 + Name.len()].copy_from_slice(&Name);
		b[84..88].copy_from_slice(&304u32.to_le_bytes());
		let Files: Vec<u8> = "\\VOLUME{1}\\WINDOWS\\NOTEPAD.EXE\0\\VOLUME{1}\\WINDOWS\\SYSTEM32\\NTDLL.DLL\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
		b[100..104].copy_from_slice(&0x300u32.to_le_bytes());
		b[104..108].copy_from_slice(&(Files.len() as u32).to_le_bytes());
		b[0x300..0x300 + Files.len()].copy_from_slice(&Files);
		let Ft = (1_767_225_600_000i64 + 11_644_473_600_000) as u64 * 10_000;
		b[128..136].copy_from_slice(&Ft.to_le_bytes());
		b[208..212].copy_from_slice(&42u32.to_le_bytes());
		let (Name, Count, Times, Files) = prefetch_parse(&b).unwrap();
		assert_eq!((Name.as_str(), Count, Times, Files.len()), ("NOTEPAD.EXE", 42, vec![1_767_225_600_000], 2));
		assert!(Files[1].ends_with("NTDLL.DLL"));
		assert!(prefetch_parse(b"not a prefetch file").is_err());

	}

	#[cfg(not(windows))]
	#[test]
	fn without_windows_a_compressed_prefetch_file_is_refused() {

		let mut Mam = b"MAM\x04".to_vec();
		Mam.extend_from_slice(&0x400u32.to_le_bytes());
		Mam.extend_from_slice(&[0u8; 64]);
		assert!(prefetch_bytes(Mam).is_err());
		assert_eq!(prefetch_bytes(b"\x1e\0\0\0SCCA".to_vec()).unwrap(), b"\x1e\0\0\0SCCA");

	}
}
