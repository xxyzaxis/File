use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fw_convert::{TableFormat, TableOptions};

pub const ARG: &str = "--table-helper";

const LIMIT: Duration = Duration::from_secs(15 * 60);

pub fn is_arg(First: Option<&str>) -> bool {
	First == Some(ARG)
}

pub fn run(Args: &[String]) -> i32 {

	let Out = |S: String| {
		use std::io::Write;
		let mut So = std::io::stdout().lock();
		let _ = writeln!(So, "{S}");
		let _ = So.flush();
	};
	let (Some(File), Some(Format)) = (Args.first(), Args.get(1).and_then(|E| TableFormat::of_target_name(E))) else {
		Out("ERR the helper was started wrongly".into());
		return 2;
	};
	let Options = TableOptions { semicolon: Args.iter().any(|A| A == "--semicolon"), compact_json: Args.iter().any(|A| A == "--compact") };
	match fw_convert::convert_table_file(Path::new(File), Format, &Options) {
		Ok(Made) => {
			for P in Made {
				Out(format!("OK {}", P.display()));
			}
			0
		}
		Err(E) => {
			Out(format!("ERR {}", format!("{E:#}").replace(['\r', '\n'], " ")));
			1
		}
	}

}

fn read_reply(Text: &str) -> anyhow::Result<Vec<PathBuf>> {

	let mut Made = Vec::new();
	for Line in Text.lines() {
		if let Some(P) = Line.strip_prefix("OK ") {
			Made.push(PathBuf::from(P));
		} else if let Some(Why) = Line.strip_prefix("ERR ") {
			anyhow::bail!("{Why}");
		}
	}
	anyhow::ensure!(!Made.is_empty(), "the converter stopped on this file (it may be damaged)");
	Ok(Made)

}

pub fn convert_file(Source: &Path, Format: TableFormat, Options: &TableOptions, Cancel: &AtomicBool) -> anyhow::Result<Option<Vec<PathBuf>>> {

	#[cfg(windows)]
	use std::os::windows::process::CommandExt;
	use std::process::{Command, Stdio};
	#[cfg(windows)]
	const CREATE_NO_WINDOW: u32 = 0x0800_0000;
	let mut Cmd = Command::new(std::env::current_exe()?);
	Cmd.arg(ARG).arg(Source).arg(Format.ext());
	if Options.semicolon {
		Cmd.arg("--semicolon");
	}
	if Options.compact_json {
		Cmd.arg("--compact");
	}
	Cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
	#[cfg(windows)]
	Cmd.creation_flags(CREATE_NO_WINDOW);
	let mut Child = Cmd.spawn()?;
	let mut Stdout = Child.stdout.take().ok_or_else(|| anyhow::anyhow!("no pipe"))?;
	let Reader = std::thread::spawn(move || {
		let mut Text = String::new();
		let _ = Stdout.read_to_string(&mut Text);
		Text
	});
	let Started = Instant::now();
	loop {
		if Cancel.load(Ordering::Relaxed) {
			let _ = Child.kill();
			let _ = Child.wait();
			let _ = Reader.join();
			return Ok(None);
		}
		if Started.elapsed() > LIMIT {
			let _ = Child.kill();
			let _ = Child.wait();
			let _ = Reader.join();
			anyhow::bail!("the conversion took too long and was stopped");
		}
		if Child.try_wait()?.is_some() {
			break;
		}
		std::thread::sleep(Duration::from_millis(40));
	}
	let Text = Reader.join().unwrap_or_default();
	read_reply(&Text).map(Some)

}

#[cfg(test)]
mod tests {
	use super::read_reply;

	#[test]
	fn the_helpers_words_are_read() {

		let IsOk = read_reply("OK C:\\a\\b.csv\nOK C:\\a\\b (2).csv\n").unwrap();
		assert_eq!(IsOk.len(), 2);
		assert_eq!(read_reply("ERR not JSON: eof").unwrap_err().to_string(), "not JSON: eof");
		assert!(read_reply("").is_err(), "a helper that said nothing was stopped");

	}
}
