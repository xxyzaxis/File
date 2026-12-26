use std::path::Path;

use anyhow::{Result, anyhow};

use super::{ArchiveEntry, ExtractStats, Options, PasswordError, Progress};

fn open(path: &Path, Opts: &Options) -> Result<rarchive::Archive> {
	rarchive::Archive::open_with_password(path, Opts.pw()).map_err(crate::own::map_err)
}

fn extractable(path: &Path, Opts: &Options) -> Result<rarchive::Archive> {

	let A = open(path, Opts)?;
	if let Some((E, Why)) = A.unsupported() {
		return Err(anyhow!("{} (\"{}\")", crate::own::describe(&Why), crate::names::Names::of(&A).of_entry(E)));
	}
	Ok(A)

}

pub fn check_password(path: &Path, Opts: &Options) -> Result<()> {
	extractable(path, Opts)?.verify_password().map_err(crate::own::map_err)
}

pub fn list(path: &Path, Opts: &Options) -> Result<Vec<ArchiveEntry>> {

	let A = open(path, Opts)?;
	Ok(super::own_entries(&A)
		.into_iter()
		.map(|E| ArchiveEntry { size: if E.is_dir { 0 } else { E.size }, packed: if E.is_dir { 0 } else { E.packed }, ..E })
		.collect())

}

pub fn needs_password(path: &Path) -> Result<bool> {
	match rarchive::Archive::open(path) {
		Ok(A) => Ok(A.needs_password()),
		Err(rarchive::Error::NeedPassword) => Ok(true),
		Err(E) => Err(crate::own::map_err(E)),
	}
}

pub fn extract(
	path: &Path,
	Dest: &Path,
	Opts: &Options,
	Collision: &crate::collision::CollisionFilter,
	progress: &mut dyn FnMut(Progress),
	Cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {

	let A = extractable(path, Opts)?;
	if A.needs_password() {
		if Opts.pw().is_none() {
			return Err(PasswordError::Required.into());
		}
		A.verify_password().map_err(crate::own::map_err)?;
	}
	crate::own::extract(A, true, Dest, &crate::Only::new(Opts), Collision, progress, Cancelled)

}

#[cfg(test)]
pub(crate) mod fixture {

	fn vint(mut N: u64) -> Vec<u8> {

		let mut O = Vec::new();
		loop {
			let B = (N & 0x7f) as u8;
			N >>= 7;
			if N == 0 {
				O.push(B);
				return O;
			}
			O.push(B | 0x80);
		}

	}

	fn block(Body: Vec<u8>, Data: &[u8]) -> Vec<u8> {

		let mut Sized = vint(Body.len() as u64);
		Sized.extend_from_slice(&Body);
		let mut Out = crc32fast::hash(&Sized).to_le_bytes().to_vec();
		Out.extend_from_slice(&Sized);
		Out.extend_from_slice(Data);
		Out

	}

	pub enum Item<'a> {
		Dir(&'a str),
		File(&'a str, &'a [u8]),
		#[cfg_attr(windows, allow(dead_code))]
		Unix(&'a str, u32, &'a [u8]),
	}

	pub fn volume(Items: &[Item], Number: u64, More: bool) -> Vec<u8> {

		let mut Out = vec![0x52, 0x61, 0x72, 0x21, 0x1A, 0x07, 0x01, 0x00];
		let mut Body = vint(1);
		Body.extend(vint(0));
		if Number == 0 && !More {
			Body.extend(vint(0));
		} else if Number == 0 {
			Body.extend(vint(1));
		} else {
			Body.extend(vint(3));
			Body.extend(vint(Number));
		}
		Out.extend(block(Body, &[]));
		for It in Items {
			let (Name, Data, Dir, Mode) = match It {
				Item::Dir(N) => (*N, &[][..], true, 0),
				Item::File(N, D) => (*N, *D, false, 0),
				Item::Unix(N, Mode, D) => (*N, *D, Mode & 0o170000 == 0o040000, *Mode),
			};
			let mut Body = vint(2);
			Body.extend(vint(if Dir { 0 } else { 2 }));
			if !Dir {
				Body.extend(vint(Data.len() as u64));
			}
			Body.extend(vint(if Dir { 1 } else { 4 }));
			Body.extend(vint(Data.len() as u64));
			Body.extend(vint(Mode.into()));
			if !Dir {
				Body.extend_from_slice(&crc32fast::hash(Data).to_le_bytes());
			}
			Body.extend(vint(0));
			Body.extend(vint((Mode != 0).into()));
			Body.extend(vint(Name.len() as u64));
			Body.extend_from_slice(Name.as_bytes());
			Out.extend(block(Body, Data));
		}
		let mut Body = vint(5);
		Body.extend(vint(0));
		Body.extend(vint(if More { 1 } else { 0 }));
		Out.extend(block(Body, &[]));
		Out

	}

	#[cfg_attr(windows, allow(dead_code))]
	pub fn rar4(Items: &[(&str, u32, &str)]) -> Vec<u8> {

		fn block(Kind: u8, Flags: u16, Rest: &[u8]) -> Vec<u8> {

			let mut B = vec![Kind];
			B.extend_from_slice(&Flags.to_le_bytes());
			B.extend_from_slice(&(7 + Rest.len() as u16).to_le_bytes());
			B.extend_from_slice(Rest);
			let mut Out = (crc32fast::hash(&B) as u16).to_le_bytes().to_vec();
			Out.extend(B);
			Out

		}
		let mut Out = b"Rar!\x1a\x07\x00".to_vec();
		Out.extend(block(0x73, 0, &[0; 6]));
		for (Name, Mode, Data) in Items {
			let Dir = Mode & 0o170000 == 0o040000;
			let Size = (Data.len() as u32).to_le_bytes();
			let mut H = [Size, Size].concat();
			H.push(3);
			H.extend_from_slice(&crc32fast::hash(Data.as_bytes()).to_le_bytes());
			H.extend_from_slice(&0x5000_0000u32.to_le_bytes());
			H.extend_from_slice(&[29, 0x30]);
			H.extend_from_slice(&(Name.len() as u16).to_le_bytes());
			H.extend_from_slice(&Mode.to_le_bytes());
			H.extend_from_slice(Name.as_bytes());
			Out.extend(block(0x74, if Dir { 0x80E0 } else { 0x8000 }, &H));
			Out.extend_from_slice(Data.as_bytes());
		}
		Out.extend(block(0x7b, 0x4000, &[]));
		Out

	}
}
