use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fw_convert::audio::{AudioFormat, AudioOptions};

pub const ARG: &str = "--audio-helper";

const SILENCE: Duration = Duration::from_secs(120);

pub fn is_arg(First: Option<&str>) -> bool {
	First == Some(ARG)
}

static DEST: Mutex<Option<PathBuf>> = Mutex::new(None);

fn say(Line: &str) {

	let mut Out = std::io::stdout().lock();
	let _ = writeln!(Out, "{}", Line.replace(['\r', '\n'], " "));
	let _ = Out.flush();

}

fn encode_args(Source: &Path, Format: AudioFormat, O: &AudioOptions) -> Vec<String> {
	vec![
		Source.to_string_lossy().into_owned(),
		Format.ext().into(),
		O.bitrate_kbps.to_string(),
		O.sample_rate.unwrap_or(0).to_string(),
		O.channels.unwrap_or(0).to_string(),
		O.bits.unwrap_or(0).to_string(),
		u8::from(O.keep_tags).to_string(),
	]
}

fn decode_args(Args: &[String]) -> Option<(PathBuf, AudioFormat, AudioOptions)> {

	let [Source, Ext, Kbps, Rate, Channels, Bits, Tags] = Args else { return None };
	let Source = PathBuf::from(Source);
	let Format = AudioFormat::of_ext(Ext)?;
	let (Kbps, Rate, Channels, Bits): (u32, u32, u16, u8) = (Kbps.parse().ok()?, Rate.parse().ok()?, Channels.parse().ok()?, Bits.parse().ok()?);
	if !(8..=640).contains(&Kbps) || Rate > 384_000 || Channels > 8 || !matches!(Bits, 0 | 16 | 24) {
		return None;
	}
	let Options = AudioOptions {
		bitrate_kbps: Kbps,
		sample_rate: (Rate != 0).then_some(Rate),
		channels: (Channels != 0).then_some(Channels),
		bits: (Bits != 0).then_some(Bits),
		keep_tags: Tags == "1",
	};
	let Text = Source.to_string_lossy();
	let IsOk = Source.is_absolute()
		&& fw_convert::is_audio(&fw_convert::ext_of(&Source))
		&& !Text.starts_with(r"\\.\")
		&& !Text.starts_with(r"\\?\GLOBALROOT")
		&& std::fs::metadata(&Source).is_ok_and(|M| M.is_file());
	IsOk.then_some((Source, Format, Options))

}

pub fn run(Args: &[String]) -> i32 {

	let Some((Source, Format, Options)) = decode_args(Args) else {
		say("ERR the helper was not asked for a file it takes");
		return 2;
	};
	lower_priority();
	let _ = std::thread::Builder::new().name("fw-audio-helper-in".into()).spawn(|| {
		let mut Sink = [0u8; 64];
		let mut Stdin = std::io::stdin();
		while Stdin.read(&mut Sink).is_ok_and(|N| N > 0) {}
		if let Some(path) = DEST.lock().unwrap_or_else(|E| E.into_inner()).take() {
			let _ = std::fs::remove_file(path);
		}
		std::process::exit(3);
	});
	let mut Last = (Instant::now() - Duration::from_secs(1), -1i32);
	let mut Progress = |p: f32| {
		let Permille = (p.clamp(0.0, 1.0) * 1000.0) as i32;
		if (Permille != Last.1 && (Last.0.elapsed() >= Duration::from_millis(100) || Permille == 1000)) || Last.0.elapsed() >= Duration::from_secs(2) {
			Last = (Instant::now(), Permille);
			say(&format!("P {Permille}"));
		}
	};
	let OnDest = |p: &Path| {
		*DEST.lock().unwrap_or_else(|E| E.into_inner()) = Some(p.to_path_buf());
		say(&format!("DEST {}", p.display()));
	};
	match fw_win::convert_audio::convert_file(&Source, Format, &Options, &OnDest, &mut Progress, &|| false) {
		Ok(Some(path)) => {
			*DEST.lock().unwrap_or_else(|E| E.into_inner()) = None;
			say(&format!("OK {}", path.display()));
			0
		}
		Ok(None) => 1,
		Err(E) => {
			*DEST.lock().unwrap_or_else(|E| E.into_inner()) = None;
			say(&format!("ERR {E:#}"));
			1
		}
	}

}

#[cfg(windows)]
fn lower_priority() {

	use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass};
	unsafe {
		let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
	}

}

#[cfg(not(windows))]
fn lower_priority() {}

static HELPER_EXE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[derive(Debug, PartialEq)]
enum Line {
	Dest(PathBuf),
	Progress(f32),
	Done(PathBuf),
	Failed(String),
}

fn parse_line(Line: &str) -> Option<Line> {

	let (Word, Rest) = Line.split_once(' ').unwrap_or((Line, ""));
	Some(match Word {
		"DEST" => Line::Dest(PathBuf::from(Rest)),
		"P" => Line::Progress(Rest.trim().parse::<f32>().ok()? / 1000.0),
		"OK" => Line::Done(PathBuf::from(Rest)),
		"ERR" => Line::Failed(Rest.to_string()),
		_ => return None,
	})

}

pub fn convert_one(Source: &Path, Format: AudioFormat, Options: &AudioOptions, Cancel: &AtomicBool, Progress: &mut dyn FnMut(f32)) -> anyhow::Result<Option<PathBuf>> {

	#[cfg(windows)]
	use std::os::windows::process::CommandExt;
	use std::process::{Command, Stdio};
	#[cfg(windows)]
	const CREATE_NO_WINDOW: u32 = 0x0800_0000;
	let Exe = match HELPER_EXE.get() {
		Some(p) => p.clone(),
		None => std::env::current_exe()?,
	};
	let mut Cmd = Command::new(Exe);
	Cmd.arg(ARG)
		.args(encode_args(Source, Format, Options))
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::null());
	#[cfg(windows)]
	Cmd.creation_flags(CREATE_NO_WINDOW);
	let mut Child = Cmd.spawn()?;
	let _stdin = Child.stdin.take();
	let Stdout = Child.stdout.take().ok_or_else(|| anyhow::anyhow!("the helper has no output"))?;
	let (Tx, Rx) = std::sync::mpsc::channel();
	std::thread::Builder::new().name("fw-audio-convert-reader".into()).spawn(move || {
		for Line in BufReader::new(Stdout).lines() {
			let Ok(Line) = Line else { break };
			if let Some(L) = parse_line(&Line) {
				if Tx.send(L).is_err() {
					break;
				}
			}
		}
	})?;
	let mut Dest: Option<PathBuf> = None;
	let mut Heard = Instant::now();
	let End = |Child: &mut std::process::Child, Dest: &Option<PathBuf>| {
		let _ = Child.kill();
		let _ = Child.wait();
		if let Some(D) = Dest {
			let _ = std::fs::remove_file(D);
		}
	};
	loop {
		if Cancel.load(Ordering::Relaxed) {
			End(&mut Child, &Dest);
			return Ok(None);
		}
		match Rx.recv_timeout(Duration::from_millis(100)) {
			Ok(Line::Dest(p)) => {
				Dest = Some(p);
				Heard = Instant::now();
			}
			Ok(Line::Progress(p)) => {
				Progress(p);
				Heard = Instant::now();
			}
			Ok(Line::Done(p)) => {
				let _ = Child.wait();
				return Ok(Some(p));
			}
			Ok(Line::Failed(Why)) => {
				let _ = Child.wait();
				if let Some(D) = &Dest {
					let _ = std::fs::remove_file(D);
				}
				anyhow::bail!("{Why}");
			}
			Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
				if Heard.elapsed() > SILENCE {
					End(&mut Child, &Dest);
					anyhow::bail!("the conversion hung and was ended");
				}
			}
			Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
				End(&mut Child, &Dest);
				anyhow::bail!("the file could not be read as audio (the decoder crashed on it)");
			}
		}
	}

}

pub fn convert_files(Sources: &[PathBuf], Format: AudioFormat, Options: &AudioOptions, Cancel: &AtomicBool, Progress: &mut dyn FnMut(f32, &str)) -> Vec<fw_win::convert::Outcome> {

	let mut Outcomes = Vec::new();
	let N = Sources.len().max(1) as f32;
	for (I, Source) in Sources.iter().enumerate() {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		let Name = fw_core::history::display_name(Source);
		Progress(I as f32 / N, &Name);
		let Result = convert_one(Source, Format, Options, Cancel, &mut |p| Progress((I as f32 + p) / N, &Name));
		match Result {
			Ok(Some(path)) => Outcomes.push(fw_win::convert::Outcome { source: Source.clone(), result: Ok(path) }),
			Ok(None) => break,
			Err(E) => Outcomes.push(fw_win::convert::Outcome { source: Source.clone(), result: Err(E) }),
		}
	}
	Outcomes

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_helper_is_told_what_to_do_in_words_and_reads_them_back() {

		let Dir = std::env::temp_dir().join(format!("fw-audio-helper-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("a.flac");
		std::fs::write(&File, b"x").unwrap();
		let O = AudioOptions { bitrate_kbps: 128, sample_rate: Some(44_100), channels: Some(1), bits: Some(24), keep_tags: false };
		let Words = encode_args(&File, AudioFormat::Mp3, &O);
		assert_eq!(decode_args(&Words), Some((File.clone(), AudioFormat::Mp3, O)));
		let Plain = encode_args(&File, AudioFormat::Wav, &AudioOptions::default());
		assert_eq!(decode_args(&Plain).map(|(_, f, O)| (f, O)), Some((AudioFormat::Wav, AudioOptions::default())));
		assert_eq!(decode_args(&encode_args(&Dir, AudioFormat::Mp3, &O)), None);
		assert_eq!(decode_args(&encode_args(&Dir.join("missing.flac"), AudioFormat::Mp3, &O)), None);
		let Txt = Dir.join("a.txt");
		std::fs::write(&Txt, b"x").unwrap();
		assert_eq!(decode_args(&encode_args(&Txt, AudioFormat::Mp3, &O)), None);
		assert_eq!(decode_args(&encode_args(Path::new("a.flac"), AudioFormat::Mp3, &O)), None);
		let mut Bad = Words.clone();
		Bad[2] = "5000".into();
		assert_eq!(decode_args(&Bad), None);
		Bad = Words.clone();
		Bad[5] = "12".into();
		assert_eq!(decode_args(&Bad), None);
		assert_eq!(decode_args(&Words[..6]), None);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	fn built_exe() -> Option<PathBuf> {

		let Exe = std::env::current_exe().ok()?.parent()?.parent()?.join("foldwick.exe");
		Exe.is_file().then_some(Exe)

	}

	#[test]
	fn a_cancel_leaves_no_half_file_and_a_run_makes_the_file() {

		let Some(Exe) = built_exe() else { return };
		let _ = HELPER_EXE.set(Exe);
		let Dir = std::env::temp_dir().join(format!("fw-audio-cancel-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Wav = Dir.join("long.wav");
		let mut Sink = fw_convert::audio::WavSink::new(std::fs::File::create(&Wav).unwrap(), 44_100, 2, 16).unwrap();
		for S in 0..120 {
			let Block: Vec<f32> = (0..44_100)
				.flat_map(|I| {
					let X = (2.0 * std::f32::consts::PI * 330.0 * ((S * 44_100 + I) % 44_100) as f32 / 44_100.0).sin() * 0.3;
					[X, -X]
				})
				.collect();
			fw_convert::audio::PcmSink::write(&mut Sink, &Block).unwrap();
		}
		fw_convert::audio::PcmSink::finish(Box::new(Sink)).unwrap();
		let Cancel = AtomicBool::new(false);
		let mut Seen = false;
		let Out = convert_one(&Wav, AudioFormat::Flac, &AudioOptions::default(), &Cancel, &mut |p| {
			let _ = p;
			Seen = true;
			Cancel.store(true, Ordering::Relaxed);
		});
		assert!(matches!(Out, Ok(None)), "{Out:?}");
		assert!(Seen, "the helper had begun");
		assert_eq!(std::fs::read_dir(&Dir).unwrap().count(), 1, "only the source is left");
		let Never = AtomicBool::new(false);
		let Made = convert_one(&Wav, AudioFormat::Flac, &AudioOptions::default(), &Never, &mut |_| {}).unwrap().unwrap();
		assert_eq!(Made, Dir.join("long.flac"));
		assert!(std::fs::metadata(&Made).unwrap().len() > 100_000);
		let Junk = Dir.join("junk.mp3");
		std::fs::write(&Junk, b"not music").unwrap();
		assert!(convert_one(&Junk, AudioFormat::Wav, &AudioOptions::default(), &Never, &mut |_| {}).is_err());
		assert!(!Dir.join("junk.wav").exists());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn the_helper_lines_are_read() {

		assert_eq!(parse_line("P 250"), Some(Line::Progress(0.25)));
		assert_eq!(parse_line(r"DEST C:\a b\c.mp3"), Some(Line::Dest(PathBuf::from(r"C:\a b\c.mp3"))));
		assert_eq!(parse_line("OK C:\\x.m4a"), Some(Line::Done(PathBuf::from("C:\\x.m4a"))));
		assert_eq!(parse_line("ERR the file is damaged"), Some(Line::Failed("the file is damaged".into())));
		assert_eq!(parse_line("noise"), None);
		assert_eq!(parse_line("P x"), None);

	}
}
