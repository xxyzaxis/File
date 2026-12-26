use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ElfInfo {
	pub bits: u8,
	pub little_endian: bool,
	pub machine: String,
	pub kind: Kind,
	pub os: Option<&'static str>,
	pub interpreter: Option<String>,
	pub soname: Option<String>,
	pub needed: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
	#[default]
	Unknown,
	Relocatable,
	Executable,
	Shared,
	Core,
}

pub fn is_elf(path: &Path) -> bool {

	let mut M = [0u8; 4];
	std::fs::File::open(path).and_then(|mut F| F.read_exact(&mut M)).is_ok() && M == *b"\x7fELF"

}

const MAX_READ: u64 = 16 << 20;

pub fn info(path: &Path) -> Option<ElfInfo> {

	let mut F = std::fs::File::open(path).ok()?;
	let Len = F.seek(SeekFrom::End(0)).ok()?;
	F.seek(SeekFrom::Start(0)).ok()?;
	let mut B = Vec::new();
	F.take(Len.min(MAX_READ)).read_to_end(&mut B).ok()?;
	parse(&B)

}

pub fn parse(B: &[u8]) -> Option<ElfInfo> {

	if B.get(..4)? != b"\x7fELF" {
		return None;
	}
	let Bits = match B.get(4)? {
		1 => 32,
		2 => 64,
		_ => return None,
	};
	let Le = match B.get(5)? {
		1 => true,
		2 => false,
		_ => return None,
	};
	let U16At = |O: usize| -> Option<u64> {
		let s: [u8; 2] = B.get(O..O + 2)?.try_into().ok()?;
		Some(if Le { u16::from_le_bytes(s) } else { u16::from_be_bytes(s) } as u64)
	};
	let U32At = |O: usize| -> Option<u64> {
		let s: [u8; 4] = B.get(O..O + 4)?.try_into().ok()?;
		Some(if Le { u32::from_le_bytes(s) } else { u32::from_be_bytes(s) } as u64)
	};
	let U64At = |O: usize| -> Option<u64> {
		let s: [u8; 8] = B.get(O..O + 8)?.try_into().ok()?;
		Some(if Le { u64::from_le_bytes(s) } else { u64::from_be_bytes(s) })
	};
	let Word = |O: usize| if Bits == 64 { U64At(O) } else { U32At(O) };
	let Os = match B.get(7)? {
		3 => Some("Linux"),
		6 => Some("Solaris"),
		9 => Some("FreeBSD"),
		12 => Some("OpenBSD"),
		2 => Some("NetBSD"),
		_ => None,
	};
	let Ty = U16At(16)?;
	let Machine = machine_name(U16At(18)?);
	let (Phoff, Phentsize, Phnum) = if Bits == 64 { (U64At(32)?, U16At(54)?, U16At(56)?) } else { (U32At(28)?, U16At(42)?, U16At(44)?) };
	let mut Out = ElfInfo { bits: Bits, little_endian: Le, machine: Machine, os: Os, ..Default::default() };
	let mut Loads: Vec<(u64, u64, u64)> = Vec::new();
	let mut Dynamic: Option<(u64, u64)> = None;
	for K in 0..Phnum.min(512) {
		let H = (Phoff + K * Phentsize) as usize;
		let Ph = || -> Option<(u64, u64, u64, u64)> {
			let PType = U32At(H)?;
			let (Offset, Vaddr, Filesz) = if Bits == 64 { (U64At(H + 8)?, U64At(H + 16)?, U64At(H + 32)?) } else { (U32At(H + 4)?, U32At(H + 8)?, U32At(H + 16)?) };
			Some((PType, Offset, Vaddr, Filesz))
		};
		let Some((PType, Offset, Vaddr, Filesz)) = Ph() else { break };
		match PType {
			1 => Loads.push((Vaddr, Offset, Filesz)),
			2 => Dynamic = Some((Offset, Filesz)),
			3 => {
				if let Some(s) = B.get(Offset as usize..Offset.saturating_add(Filesz) as usize) {
					Out.interpreter = s.split(|&C| C == 0).next().map(|s| String::from_utf8_lossy(s).into_owned());
				}
			}
			_ => {}
		}
	}
	Out.kind = match Ty {
		1 => Kind::Relocatable,
		2 => Kind::Executable,
		3 if Out.interpreter.is_some() => Kind::Executable,
		3 => Kind::Shared,
		4 => Kind::Core,
		_ => Kind::Unknown,
	};
	if let Some((Off, Size)) = Dynamic {
		let Ent = if Bits == 64 { 16 } else { 8 };
		let (mut Strtab, mut Needed, mut Soname) = (None, Vec::new(), None);
		for K in 0..(Size / Ent).min(4096) {
			let E = (Off + K * Ent) as usize;
			let (Some(Tag), Some(Val)) = (Word(E), Word(E + Ent as usize / 2)) else { break };
			match Tag {
				0 => break,
				1 => Needed.push(Val),
				5 => Strtab = Some(Val),
				14 => Soname = Some(Val),
				_ => {}
			}
		}
		if let Some(Addr) = Strtab {
			if let Some(Base) = Loads.iter().find(|(v, _, Sz)| Addr >= *v && Addr < v + Sz).map(|(v, O, _)| Addr - v + O) {
				let s = |I: u64| -> Option<String> {
					let St = B.get((Base + I) as usize..)?;
					Some(String::from_utf8_lossy(St.split(|&C| C == 0).next()?).into_owned())
				};
				Out.needed = Needed.into_iter().filter_map(s).filter(|N| !N.is_empty()).collect();
				Out.soname = Soname.and_then(s);
			}
		}
	}
	Some(Out)

}

fn machine_name(M: u64) -> String {
	match M {
		3 => "x86",
		62 => "x86-64",
		40 => "ARM",
		183 => "AArch64",
		243 => "RISC-V",
		8 => "MIPS",
		20 => "PowerPC",
		21 => "PowerPC 64",
		22 => "S/390",
		2 => "SPARC",
		43 => "SPARC V9",
		50 => "IA-64",
		258 => "LoongArch",
		247 => "BPF",
		94 => "Xtensa",
		83 => "AVR",
		105 => "MSP430",
		_ => return format!("{M}"),
	}
	.to_string()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_a_program() {

		let mut B = vec![0u8; 0x400];
		B[..4].copy_from_slice(b"\x7fELF");
		B[4] = 2;
		B[5] = 1;
		B[7] = 3;
		B[16..18].copy_from_slice(&3u16.to_le_bytes());
		B[18..20].copy_from_slice(&62u16.to_le_bytes());
		B[32..40].copy_from_slice(&64u64.to_le_bytes());
		B[54..56].copy_from_slice(&56u16.to_le_bytes());
		B[56..58].copy_from_slice(&3u16.to_le_bytes());
		let Ph = |B: &mut Vec<u8>, K: usize, Ty: u32, Off: u64, Vaddr: u64, Sz: u64| {
			let H = 64 + K * 56;
			B[H..H + 4].copy_from_slice(&Ty.to_le_bytes());
			B[H + 8..H + 16].copy_from_slice(&Off.to_le_bytes());
			B[H + 16..H + 24].copy_from_slice(&Vaddr.to_le_bytes());
			B[H + 32..H + 40].copy_from_slice(&Sz.to_le_bytes());
		};
		let Interp = b"/lib64/ld-linux-x86-64.so.2\0";
		B[0x200..0x200 + Interp.len()].copy_from_slice(Interp);
		Ph(&mut B, 0, 3, 0x200, 0x200, Interp.len() as u64);
		let Strs = b"\0libc.so.6\0libm.so.6\0libornek.so.1\0";
		B[0x300..0x300 + Strs.len()].copy_from_slice(Strs);
		Ph(&mut B, 1, 1, 0, 0x10000, 0x400);
		let Dy = [(1u64, 1u64), (1, 11), (14, 21), (5, 0x10300), (0, 0)];
		for (K, (T, v)) in Dy.iter().enumerate() {
			B[0x280 + K * 16..0x288 + K * 16].copy_from_slice(&T.to_le_bytes());
			B[0x288 + K * 16..0x290 + K * 16].copy_from_slice(&v.to_le_bytes());
		}
		Ph(&mut B, 2, 2, 0x280, 0x10280, 80);
		let I = parse(&B).unwrap();
		assert_eq!((I.bits, I.little_endian, I.machine.as_str(), I.kind, I.os), (64, true, "x86-64", Kind::Executable, Some("Linux")));
		assert_eq!(I.interpreter.as_deref(), Some("/lib64/ld-linux-x86-64.so.2"));
		assert_eq!(I.needed, ["libc.so.6", "libm.so.6"]);
		assert_eq!(I.soname.as_deref(), Some("libornek.so.1"));
		assert_eq!(parse(&B[..80]).map(|I| I.machine), Some("x86-64".into()));
		assert!(parse(b"MZ\x90\0").is_none());

	}
}
