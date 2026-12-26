use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

pub struct Writer {
	out: BufWriter<File>,
}

fn line(Fields: &[&str]) -> String {

	let Payload = Fields.join("\t");
	format!("{:08x}\t{Payload}\n", crc32fast::hash(Payload.as_bytes()))

}

impl Writer {
	pub fn create(path: &Path) -> std::io::Result<Self> {

		let f = OpenOptions::new().write(true).create_new(true).share_mode(1u32).open(path)?;
		Ok(Self { out: BufWriter::with_capacity(64 << 10, f) })

	}

	pub fn append(path: &Path) -> std::io::Result<Self> {

		let f = OpenOptions::new().append(true).share_mode(1u32).open(path)?;
		Ok(Self { out: BufWriter::with_capacity(64 << 10, f) })

	}

	pub fn record(&mut self, Fields: &[&str]) -> std::io::Result<()> {
		self.out.write_all(line(Fields).as_bytes())
	}

	pub fn sync(&mut self) -> std::io::Result<()> {

		self.out.flush()?;
		self.out.get_ref().sync_data()

	}
}

pub fn read(path: &Path) -> std::io::Result<Vec<Vec<String>>> {

	let mut Bytes = Vec::new();
	File::open(path)?.read_to_end(&mut Bytes)?;
	let mut Out = Vec::new();
	let mut Rest = &Bytes[..];
	while let Some(Nl) = Rest.iter().position(|&b| b == b'\n') {
		let (Ln, Tail) = Rest.split_at(Nl);
		Rest = &Tail[1..];
		let Ok(S) = std::str::from_utf8(Ln) else { break };
		let Some((Crc, Payload)) = S.split_once('\t') else { break };
		if u32::from_str_radix(Crc, 16).ok() != Some(crc32fast::hash(Payload.as_bytes())) {
			break;
		}
		Out.push(Payload.split('\t').map(str::to_string).collect());
	}
	Ok(Out)

}

pub fn rewrite(path: &Path, Records: &[Vec<String>]) -> std::io::Result<Writer> {

	let Tmp = path.with_extension("jrn-new");
	let _ = std::fs::remove_file(&Tmp);
	{
		let mut W = Writer::create(&Tmp)?;
		for R in Records {
			W.record(&R.iter().map(String::as_str).collect::<Vec<_>>())?;
		}
		W.sync()?;
	}
	std::fs::rename(&Tmp, path)?;
	Writer::append(path)

}

pub fn in_use(path: &Path) -> bool {
	OpenOptions::new().append(true).share_mode(1u32).open(path).is_err() && path.exists()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn tmp(Name: &str) -> std::path::PathBuf {

		let D = std::env::temp_dir().join(format!("fw-journal-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_file(&D);
		D

	}

	#[test]
	fn torn_and_corrupt_tails_are_dropped() {

		let P = tmp("torn");
		{
			let mut W = Writer::create(&P).unwrap();
			W.record(&["B", "c", r"C:\a b\ç.txt"]).unwrap();
			W.record(&["F", "0"]).unwrap();
			W.sync().unwrap();
			assert!(in_use(&P), "an open writer marks the job as running");
		}
		assert!(!in_use(&P));
		let mut f = OpenOptions::new().append(true).open(&P).unwrap();
		f.write_all(line(&["F", "1"]).as_bytes()).unwrap();
		f.write_all(b"deadbeef\tF\t2\n").unwrap();
		f.write_all(line(&["F", "3"]).as_bytes()).unwrap();
		f.write_all(b"0123").unwrap();
		drop(f);
		let R = read(&P).unwrap();
		assert_eq!(R, vec![vec!["B".to_string(), "c".into(), r"C:\a b\ç.txt".into()], vec!["F".into(), "0".into()], vec!["F".into(), "1".into()]]);
		let mut W = Writer::append(&P).unwrap();
		W.record(&["F", "9"]).unwrap();
		W.sync().unwrap();
		drop(W);
		let _ = std::fs::remove_file(&P);

	}
}
