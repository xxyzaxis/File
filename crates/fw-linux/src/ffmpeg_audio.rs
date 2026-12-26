use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use fw_convert::{AudioFormat, AudioOptions};

const NO_FFMPEG: &str = "ffmpeg is not installed. Install it (for example `sudo pacman -S ffmpeg` or `sudo apt install ffmpeg`) and try again";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Probe {
	duration: Option<f64>,
	channels: Option<u32>,
	bits: u32,
}

fn args(Source: &Path, Dest: &Path, Format: AudioFormat, O: &AudioOptions, Probe: Probe) -> Vec<OsString> {

	let mut A: Vec<OsString> = ["-nostdin", "-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-y", "-i"].iter().map(OsString::from).collect();
	A.push(Source.as_os_str().to_owned());
	let mut Put = |Items: &[&str]| A.extend(Items.iter().map(OsString::from));
	Put(&["-map", "0:a:0", "-vn", "-sn", "-dn", "-map_metadata", "-1"]);
	if let Some(Rate) = O.sample_rate {
		Put(&["-ar", &Rate.to_string()]);
	}
	match O.channels {
		Some(N) => Put(&["-ac", &N.to_string()]),
		None if Probe.channels.is_some_and(|C| C > 2) => Put(&["-ac", "2"]),
		None => {}
	}
	let Bits = O.bits.map(u32::from).unwrap_or(if Probe.bits > 16 { 24 } else { 16 });
	let Kbps = format!("{}k", O.bitrate_kbps);
	match Format {
		AudioFormat::Mp3 => Put(&["-c:a", "libmp3lame", "-b:a", &Kbps, "-f", "mp3"]),
		AudioFormat::M4a => Put(&["-c:a", "aac", "-b:a", &Kbps, "-f", "ipod"]),
		AudioFormat::Flac if Bits > 16 => Put(&["-c:a", "flac", "-sample_fmt", "s32", "-bits_per_raw_sample", "24", "-f", "flac"]),
		AudioFormat::Flac => Put(&["-c:a", "flac", "-sample_fmt", "s16", "-f", "flac"]),
		AudioFormat::Wav if Bits > 16 => Put(&["-c:a", "pcm_s24le", "-f", "wav"]),
		AudioFormat::Wav => Put(&["-c:a", "pcm_s16le", "-f", "wav"]),
	}
	A.push(Dest.as_os_str().to_owned());
	A

}

fn parse_progress(Line: &str) -> Option<f64> {

	let Us: i64 = Line.strip_prefix("out_time_us=")?.trim().parse().ok()?;
	(Us >= 0).then_some(Us as f64 / 1e6)

}

fn probe(Source: &Path) -> Probe {

	let Ask = |Entries: &str, Select: Option<&str>| -> String {
		let mut Cmd = Command::new("ffprobe");
		Cmd.args(["-v", "error"]);
		if let Some(S) = Select {
			Cmd.args(["-select_streams", S]);
		}
		let Out = Cmd.args(["-show_entries", Entries, "-of", "default=noprint_wrappers=1:nokey=0"]).arg(Source).stdin(Stdio::null()).stderr(Stdio::null()).output();
		Out.map(|O| String::from_utf8_lossy(&O.stdout).into_owned()).unwrap_or_default()
	};
	let Value = |Text: &str, Key: &str| -> Option<String> {
		Text.lines().find_map(|L| L.strip_prefix(Key).and_then(|R| R.strip_prefix('=')).map(|V| V.trim().to_string()))
	};
	let Format = Ask("format=duration", None);
	let Stream = Ask("stream=channels,bits_per_raw_sample,bits_per_sample", Some("a:0"));
	let Number = |Key: &str| Value(&Stream, Key).and_then(|V| V.parse::<u32>().ok());
	Probe {
		duration: Value(&Format, "duration").and_then(|V| V.parse::<f64>().ok()).filter(|D| D.is_finite() && *D > 0.0),
		channels: Number("channels"),
		bits: Number("bits_per_raw_sample").filter(|B| *B > 0).or_else(|| Number("bits_per_sample")).unwrap_or(0),
	}

}

pub fn convert_file(
	Source: &Path,
	Format: AudioFormat,
	Options: &AudioOptions,
	OnDest: &dyn Fn(&Path),
	Progress: &mut dyn FnMut(f32),
	Cancel: &dyn Fn() -> bool,
) -> Result<Option<PathBuf>> {

	ensure!(crate::on_path("ffmpeg"), "{NO_FFMPEG}");
	let Dir = Source.parent().with_context(|| format!("{} has no folder", Source.display()))?;
	let Info = probe(Source);
	let Dest = fw_convert::video::reserve_new(Dir, &fw_convert::target_name(Source, Format.ext()))?;
	OnDest(&Dest);
	match run(Source, &Dest, Format, Options, Info, Progress, Cancel) {
		Ok(true) => {
			if Options.keep_tags {
				if let Err(E) = fw_convert::audio::copy_tags(Source, &Dest, Format) {
					log::warn!("convert audio: {}: {E:#}", Source.display());
				}
			}
			Ok(Some(Dest))
		}
		Ok(false) => {
			let _ = std::fs::remove_file(&Dest);
			Ok(None)
		}
		Err(E) => {
			let _ = std::fs::remove_file(&Dest);
			Err(E)
		}
	}

}

fn run(Source: &Path, Dest: &Path, Format: AudioFormat, Options: &AudioOptions, Info: Probe, Progress: &mut dyn FnMut(f32), Cancel: &dyn Fn() -> bool) -> Result<bool> {

	let mut Cmd = Command::new("ffmpeg");
	Cmd.args(args(Source, Dest, Format, Options, Info)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
	unsafe {
		Cmd.pre_exec(|| {
			libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
			libc::nice(5);
			Ok(())
		});
	}
	let mut Child = Cmd.spawn().context("ffmpeg could not be started")?;
	let Stdout = Child.stdout.take().context("no pipe to ffmpeg")?;
	let mut Stderr = Child.stderr.take().context("no pipe to ffmpeg")?;
	let Errors = std::thread::spawn(move || {
		let mut Text = String::new();
		let _ = (&mut Stderr).take(64 * 1024).read_to_string(&mut Text);
		Text
	});
	let mut Stopped = Cancel();
	let mut Done = 0.0f64;
	if !Stopped {
		for Line in BufReader::new(Stdout).lines() {
			let Ok(Line) = Line else { break };
			if let (Some(Secs), Some(Total)) = (parse_progress(&Line), Info.duration) {
				Done = Done.max((Secs / Total).clamp(0.0, 1.0));
			}
			if Line.starts_with("progress=") {
				Progress(Done as f32);
			}
			if Cancel() {
				Stopped = true;
				break;
			}
		}
	}
	if Stopped {
		let _ = Child.kill();
		let _ = Child.wait();
		let _ = Errors.join();
		return Ok(false);
	}
	let Status = Child.wait()?;
	let Text = Errors.join().unwrap_or_default();
	if !Status.success() {
		let Why = Text.lines().rev().find(|L| !L.trim().is_empty()).unwrap_or("ffmpeg stopped without saying why");
		bail!("{Why}");
	}
	ensure!(std::fs::metadata(Dest).is_ok_and(|m| m.len() > 0), "ffmpeg made an empty file");
	Progress(1.0);
	Ok(true)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn text(A: &[OsString]) -> Vec<String> {
		A.iter().map(|X| X.to_string_lossy().into_owned()).collect()
	}

	fn has(A: &[String], Pair: [&str; 2]) -> bool {
		A.windows(2).any(|W| W[0] == Pair[0] && W[1] == Pair[1])
	}

	fn build(Format: AudioFormat, O: AudioOptions, Probe: Probe) -> Vec<String> {
		text(&args(Path::new("/tmp/in.ogg"), Path::new("/tmp/out.x"), Format, &O, Probe))
	}

	#[test]
	fn the_command_line_of_each_format() {

		let O = AudioOptions { bitrate_kbps: 256, ..AudioOptions::default() };
		let Mp3 = build(AudioFormat::Mp3, O, Probe::default());
		assert!(has(&Mp3, ["-c:a", "libmp3lame"]) && has(&Mp3, ["-b:a", "256k"]) && Mp3.contains(&"-vn".to_string()));
		assert_eq!(Mp3.last().unwrap(), "/tmp/out.x", "the new file comes last");
		assert!(has(&Mp3, ["-i", "/tmp/in.ogg"]) && Mp3.contains(&"-y".to_string()));
		let M4a = build(AudioFormat::M4a, O, Probe::default());
		assert!(has(&M4a, ["-c:a", "aac"]) && has(&M4a, ["-f", "ipod"]));
		let Wav = build(AudioFormat::Wav, O, Probe::default());
		assert!(has(&Wav, ["-c:a", "pcm_s16le"]) && !Wav.contains(&"-b:a".to_string()), "a lossless format has no bit rate");

	}

	#[test]
	fn the_bit_depth_follows_the_options_then_the_source() {

		let O = AudioOptions::default();
		let Deep = Probe { bits: 24, ..Probe::default() };
		assert!(has(&build(AudioFormat::Wav, O, Deep), ["-c:a", "pcm_s24le"]));
		assert!(has(&build(AudioFormat::Flac, O, Deep), ["-sample_fmt", "s32"]));
		assert!(has(&build(AudioFormat::Wav, O, Probe::default()), ["-c:a", "pcm_s16le"]), "a source with no depth gets 16");
		let Sixteen = AudioOptions { bits: Some(16), ..O };
		assert!(has(&build(AudioFormat::Wav, Sixteen, Deep), ["-c:a", "pcm_s16le"]), "what was asked wins");
		let TwentyFour = AudioOptions { bits: Some(24), ..O };
		assert!(has(&build(AudioFormat::Flac, TwentyFour, Probe::default()), ["-bits_per_raw_sample", "24"]));

	}

	#[test]
	fn rate_and_channels() {

		let O = AudioOptions { sample_rate: Some(44_100), channels: Some(1), ..AudioOptions::default() };
		let A = build(AudioFormat::Mp3, O, Probe::default());
		assert!(has(&A, ["-ar", "44100"]) && has(&A, ["-ac", "1"]));
		let Surround = Probe { channels: Some(6), ..Probe::default() };
		assert!(has(&build(AudioFormat::Mp3, AudioOptions::default(), Surround), ["-ac", "2"]), "a surround mix comes down to two");
		let Stereo = Probe { channels: Some(2), ..Probe::default() };
		assert!(!build(AudioFormat::Mp3, AudioOptions::default(), Stereo).contains(&"-ac".to_string()));

	}

	#[test]
	fn the_progress_lines_of_ffmpeg() {

		assert_eq!(parse_progress("out_time_us=1500000"), Some(1.5));
		assert_eq!(parse_progress("out_time_us=N/A"), None);
		assert_eq!(parse_progress("progress=end"), None);

	}

	struct Scratch(PathBuf);

	impl Scratch {
		fn new(Name: &str) -> Self {

			let Dir = std::env::temp_dir().join(format!("fw-ffmpeg-audio-{Name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&Dir);
			std::fs::create_dir_all(&Dir).unwrap();
			Self(Dir)

		}
	}

	impl Drop for Scratch {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	fn tools() -> bool {
		crate::on_path("ffmpeg") && crate::on_path("ffprobe")
	}

	fn has_encoder(Name: &str) -> bool {
		Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).output().is_ok_and(|O| String::from_utf8_lossy(&O.stdout).contains(Name))
	}

	fn sample(Dir: &Path, File: &str, Extra: &[&str]) -> PathBuf {

		let path = Dir.join(File);
		let IsOk = Command::new("ffmpeg")
			.args(["-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=2"])
			.args(Extra)
			.args(["-metadata", "title=Test Song", "-metadata", "artist=Test Artist", "-y"])
			.arg(&path)
			.status()
			.is_ok_and(|S| S.success());
		assert!(IsOk, "the sample {File} could not be made");
		path

	}

	fn ff(File: &Path, Entries: &str) -> String {

		let Out = Command::new("ffprobe").args(["-v", "error", "-show_entries", Entries, "-of", "default=noprint_wrappers=1:nokey=1"]).arg(File).output().unwrap();
		String::from_utf8_lossy(&Out.stdout).trim().replace('\n', " ")

	}

	fn convert(Source: &Path, Format: AudioFormat, O: &AudioOptions) -> (Result<Option<PathBuf>>, Vec<f32>, Vec<PathBuf>) {

		let Seen = std::cell::RefCell::new(Vec::new());
		let Dests = std::cell::RefCell::new(Vec::new());
		let R = convert_file(Source, Format, O, &|P| Dests.borrow_mut().push(P.to_path_buf()), &mut |P| Seen.borrow_mut().push(P), &|| false);
		(R, Seen.into_inner(), Dests.into_inner())

	}

	#[test]
	fn a_wav_and_an_mp3_become_each_other_and_the_others() {

		if !tools() || !has_encoder("libmp3lame") {
			return;
		}
		let S = Scratch::new("formats");
		let O = AudioOptions::default();
		let Mp3 = sample(&S.0, "song.mp3", &[]);
		let (R, Seen, Dests) = convert(&Mp3, AudioFormat::Wav, &O);
		let Wav = R.unwrap().unwrap();
		assert_eq!(Wav, S.0.join("song.wav"));
		assert_eq!(Dests, vec![Wav.clone()], "the caller is told the new file");
		assert_eq!(ff(&Wav, "stream=codec_name"), "pcm_s16le");
		assert_eq!(Seen.last(), Some(&1.0));
		assert!(Seen.windows(2).all(|w| w[0] <= w[1]), "the progress only grows: {Seen:?}");
		let (R, _, _) = convert(&Mp3, AudioFormat::Wav, &O);
		assert_eq!(R.unwrap().unwrap(), S.0.join("song (2).wav"));
		let (R, _, _) = convert(&Wav, AudioFormat::Mp3, &AudioOptions { bitrate_kbps: 128, ..O });
		let Back = R.unwrap().unwrap();
		assert_eq!(ff(&Back, "stream=codec_name"), "mp3");
		let (R, _, _) = convert(&Wav, AudioFormat::Flac, &O);
		assert_eq!(ff(&R.unwrap().unwrap(), "stream=codec_name"), "flac");
		let (R, _, _) = convert(&Wav, AudioFormat::M4a, &O);
		assert_eq!(ff(&R.unwrap().unwrap(), "stream=codec_name"), "aac");

	}

	#[test]
	fn the_options_are_kept() {

		if !tools() {
			return;
		}
		let S = Scratch::new("options");
		let Wav = sample(&S.0, "tone.wav", &[]);
		let O = AudioOptions { sample_rate: Some(22_050), channels: Some(2), bits: Some(24), ..AudioOptions::default() };
		let (R, _, _) = convert(&Wav, AudioFormat::Flac, &O);
		let Flac = R.unwrap().unwrap();
		assert_eq!(ff(&Flac, "stream=sample_rate,channels"), "22050 2");
		assert_eq!(ff(&Flac, "stream=bits_per_raw_sample"), "24");

	}

	#[test]
	fn the_tags_are_carried_over_and_can_be_left() {

		if !tools() {
			return;
		}
		let S = Scratch::new("tags");
		let Flac = sample(&S.0, "tagged.flac", &[]);
		let (R, _, _) = convert(&Flac, AudioFormat::M4a, &AudioOptions::default());
		let M4a = R.unwrap().unwrap();
		let Tags = ff(&M4a, "format_tags=title,artist");
		assert!(Tags.contains("Test Song") && Tags.contains("Test Artist"), "{Tags}");
		let (R, _, _) = convert(&Flac, AudioFormat::Wav, &AudioOptions { keep_tags: false, ..AudioOptions::default() });
		let Bare = R.unwrap().unwrap();
		assert!(!ff(&Bare, "format_tags=title").contains("Test Song"));

	}

	#[test]
	fn a_surround_sound_comes_down_to_two() {

		if !tools() || !has_encoder("libmp3lame") {
			return;
		}
		let S = Scratch::new("surround");
		let Src = S.0.join("six.flac");
		let IsOk = Command::new("ffmpeg")
			.args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=1", "-ac", "6", "-y"])
			.arg(&Src)
			.status()
			.is_ok_and(|S| S.success());
		assert!(IsOk);
		let (R, _, _) = convert(&Src, AudioFormat::Mp3, &AudioOptions::default());
		assert_eq!(ff(&R.unwrap().unwrap(), "stream=channels"), "2");

	}

	#[test]
	fn the_work_tells_that_it_lives_also_when_it_cannot_tell_how_far_it_is() {

		if !tools() {
			return;
		}
		let S = Scratch::new("alive");
		let Wav = sample(&S.0, "a.wav", &[]);
		let Dest = S.0.join("a.flac");
		std::fs::write(&Dest, b"").unwrap();
		let mut Seen = Vec::new();
		let Made = run(&Wav, &Dest, AudioFormat::Flac, &AudioOptions::default(), Probe::default(), &mut |P| Seen.push(P), &|| false).unwrap();
		assert!(Made);
		assert!(Seen.len() >= 2, "a sign of life besides the end: {Seen:?}");
		assert!(Seen.windows(2).all(|w| w[0] <= w[1]));

	}

	#[test]
	fn a_cancel_leaves_nothing_and_a_broken_file_says_so() {

		if !tools() {
			return;
		}
		let S = Scratch::new("cancel");
		let Wav = sample(&S.0, "a.wav", &[]);
		let R = convert_file(&Wav, AudioFormat::Flac, &AudioOptions::default(), &|_| {}, &mut |_| {}, &|| true).unwrap();
		assert!(R.is_none());
		assert!(!S.0.join("a.flac").exists(), "the half file is removed");

		let Bad = S.0.join("bad.mp3");
		std::fs::write(&Bad, b"this is not a sound").unwrap();
		let Failure = convert_file(&Bad, AudioFormat::Wav, &AudioOptions::default(), &|_| {}, &mut |_| {}, &|| false).unwrap_err();
		assert!(!format!("{Failure:#}").is_empty());
		assert!(!S.0.join("bad.wav").exists(), "a failed file leaves nothing");

	}
}
