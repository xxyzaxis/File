use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

const MAX_BYTES: u64 = 1 << 20;

pub fn path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("foldwick.log"))
}

pub fn filter_override() -> Option<String> {

	let Text = std::fs::read_to_string(crate::settings::app_dir()?.join("log-filter.txt")).ok()?;
	filter_from(&Text)

}

fn filter_from(Text: &str) -> Option<String> {
	Text.lines().map(str::trim).find(|L| !L.is_empty() && !L.starts_with('#')).filter(|L| L.len() <= 500).map(str::to_string)
}

pub fn set_filter_override(Filter: &str) -> std::io::Result<()> {

	let Dir = crate::settings::app_dir().ok_or_else(|| std::io::Error::other("no settings folder"))?;
	let file = Dir.join("log-filter.txt");
	let Filter = Filter.trim();
	if Filter.is_empty() || Filter == "off" {
		return match std::fs::remove_file(&file) {
			Err(E) if E.kind() != std::io::ErrorKind::NotFound => Err(E),
			_ => Ok(()),
		};
	}
	std::fs::write(file, format!("{Filter}\n"))

}

pub struct Tee {
	file: Option<File>,
	path: Option<PathBuf>,
	written: u64,
	echo: bool,
}

impl Tee {
	pub fn new() -> Tee {

		let path = path();
		let mut T = Tee { file: None, path, written: 0, echo: true };
		T.open();
		T

	}

	fn open(&mut self) {

		let Some(Path) = &self.path else { return };
		if let Some(Dir) = Path.parent() {
			let _ = std::fs::create_dir_all(Dir);
		}
		if std::fs::metadata(Path).is_ok_and(|M| M.len() >= MAX_BYTES) {
			let Old = Path.with_extension("log.old");
			let _ = std::fs::remove_file(&Old);
			let _ = std::fs::rename(Path, &Old);
		}
		self.file = OpenOptions::new().create(true).append(true).open(Path).ok();
		self.written = self.file.as_ref().and_then(|F| F.metadata().ok()).map_or(0, |M| M.len());

	}
}

impl Default for Tee {
	fn default() -> Self {
		Self::new()
	}
}

impl Write for Tee {
	fn write(&mut self, Buf: &[u8]) -> std::io::Result<usize> {

		if self.echo {
			let _ = std::io::stderr().write_all(Buf);
		}
		if let Some(F) = &mut self.file {
			if F.write_all(Buf).is_ok() {
				self.written += Buf.len() as u64;
			}
		}
		if self.written >= MAX_BYTES && Buf.ends_with(b"\n") {
			self.file = None;
			self.open();
		}
		Ok(Buf.len())

	}

	fn flush(&mut self) -> std::io::Result<()> {

		let _ = std::io::stderr().flush();
		if let Some(F) = &mut self.file {
			let _ = F.flush();
		}
		Ok(())

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_filter_file_gives_its_first_real_line() {

		assert_eq!(filter_from("# a comment\n\n  warn,fw_app::dock=debug  \nignored\n").as_deref(), Some("warn,fw_app::dock=debug"));
		assert_eq!(filter_from(""), None);
		assert_eq!(filter_from("# only a comment\n"), None);
		assert_eq!(filter_from(&"x".repeat(501)), None, "a runaway file is not a filter");

	}

	#[test]
	fn a_full_log_is_put_aside() {

		let Dir = std::env::temp_dir().join(format!("fw-log-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Path = Dir.join("foldwick.log");
		let mut T = Tee { file: None, path: Some(Path.clone()), written: 0, echo: false };
		T.open();
		let Line = format!("{}\n", "x".repeat(1023));
		for _ in 0..1024 {
			T.write_all(Line.as_bytes()).unwrap();
		}
		T.write_all(b"after\n").unwrap();
		T.flush().unwrap();
		assert_eq!(std::fs::metadata(Dir.join("foldwick.log.old")).unwrap().len(), MAX_BYTES);
		assert_eq!(std::fs::read_to_string(&Path).unwrap(), "after\n");
		drop(T);
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
