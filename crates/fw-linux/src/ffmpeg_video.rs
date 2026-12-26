use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use fw_convert::{VideoJob, VideoOptions, VideoQuality, VideoTarget};

pub trait Reporter {
	fn progress(&mut self, Done: f64) -> bool;
	fn note(&mut self, _what: &str) {}
}

#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str("the conversion was stopped")
	}
}

impl std::error::Error for Stopped {}

const NO_FFMPEG: &str = "ffmpeg is not installed. Install it (for example `sudo pacman -S ffmpeg` or `sudo apt install ffmpeg`) and try again";

pub fn available() -> bool {
	crate::on_path("ffmpeg")
}

fn crf(Quality: VideoQuality) -> &'static str {
	match Quality {
		VideoQuality::Low => "28",
		VideoQuality::Medium => "23",
		VideoQuality::High => "18",
	}
}

fn aac_kbps(Quality: VideoQuality) -> u32 {
	match Quality {
		VideoQuality::Low => 96,
		VideoQuality::Medium => 128,
		VideoQuality::High => 192,
	}
}

fn jpeg_q(Quality: VideoQuality) -> u32 {
	(31.0 - Quality.jpeg_quality() as f64 / 100.0 * 29.0).round().clamp(2.0, 31.0) as u32
}

fn mp4_filter(ShortSide: Option<u32>) -> String {

	let Even = "scale=w=trunc(iw/2)*2:h=trunc(ih/2)*2";
	match ShortSide {
		Some(N) if N >= 2 => format!("scale=w='if(gt(iw,ih),-2,min(iw,{N}))':h='if(gt(iw,ih),min(ih,{N}),-2)',{Even}"),
		_ => Even.to_string(),
	}

}

fn gif_filter(Fps: f64, Side: u32) -> String {
	format!(
		"fps={Fps:.3},scale=w='if(gt(iw,ih),min(iw,{Side}),-1)':h='if(gt(iw,ih),-1,min(ih,{Side}))':flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse"
	)
}

fn frame_time(Options: &VideoOptions, Duration: Option<f64>) -> f64 {

	let At = Options.at_secs.max(0.0);
	match Duration {
		Some(D) if D > 0.0 && At >= D => (D - 0.1).max(0.0),
		_ => At,
	}

}

pub fn ffmpeg_args(Job: &VideoJob, Duration: Option<f64>) -> Result<Vec<OsString>> {

	let O = &Job.options;
	let mut A: Vec<OsString> = Vec::new();
	let mut Put = |Items: &[&str]| A.extend(Items.iter().map(OsString::from));
	Put(&["-nostdin", "-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-y"]);
	let Seek = (Job.target.is_frame()).then(|| format!("{:.3}", frame_time(O, Duration)));
	if let Some(At) = &Seek {
		Put(&["-ss", At]);
	}
	A.push("-i".into());
	A.push(Job.source.clone().into_os_string());
	let mut Put = |Items: &[&str]| A.extend(Items.iter().map(OsString::from));
	match Job.target {
		VideoTarget::Mp4H264 => {
			let Audio = format!("{}k", aac_kbps(O.quality));
			let Filter = mp4_filter(O.short_side);
			Put(&["-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn", "-vf", &Filter]);
			Put(&["-c:v", "libx264", "-preset", "veryfast", "-crf", crf(O.quality), "-pix_fmt", "yuv420p"]);
			Put(&["-c:a", "aac", "-b:a", &Audio, "-movflags", "+faststart", "-f", "mp4"]);
		}
		VideoTarget::M4a => {
			let Audio = format!("{}k", aac_kbps(O.quality));
			Put(&["-vn", "-sn", "-dn", "-c:a", "aac", "-b:a", &Audio, "-f", "ipod"]);
		}
		VideoTarget::Mp3 => {
			let Audio = format!("{}k", fw_convert::video::mp3_kbps(O.quality));
			Put(&["-vn", "-sn", "-dn", "-c:a", "libmp3lame", "-b:a", &Audio, "-f", "mp3"]);
		}
		VideoTarget::Wav => Put(&["-vn", "-sn", "-dn", "-c:a", "pcm_s16le", "-f", "wav"]),
		VideoTarget::Gif => {
			let Fps = fw_convert::video::gif_fps(O.fps, Duration.unwrap_or(0.0));
			let Filter = gif_filter(Fps, O.gif_side);
			Put(&["-an", "-sn", "-dn", "-vf", &Filter, "-loop", "0", "-f", "gif"]);
		}
		VideoTarget::FramePng => Put(&["-an", "-sn", "-dn", "-frames:v", "1", "-update", "1", "-c:v", "png", "-f", "image2"]),
		VideoTarget::FrameJpeg => {
			let Q = jpeg_q(O.quality).to_string();
			Put(&["-an", "-sn", "-dn", "-frames:v", "1", "-update", "1", "-c:v", "mjpeg", "-q:v", &Q, "-f", "image2"]);
		}
		VideoTarget::Mp4Hevc | VideoTarget::Mp4Av1 => bail!("{} is not offered on Linux yet", Job.target.label()),
	}
	A.push(Job.dest.clone().into_os_string());
	Ok(A)

}

fn parse_progress(Line: &str) -> Option<f64> {

	let Us: i64 = Line.strip_prefix("out_time_us=")?.trim().parse().ok()?;
	(Us >= 0).then_some(Us as f64 / 1e6)

}

fn is_block_end(Line: &str) -> bool {
	Line.starts_with("progress=")
}

fn duration_of(Source: &Path) -> Option<f64> {

	let Out = Command::new("ffprobe")
		.args(["-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1"])
		.arg(Source)
		.stdin(Stdio::null())
		.stderr(Stdio::null())
		.output()
		.ok()?;
	let Secs: f64 = String::from_utf8_lossy(&Out.stdout).trim().parse().ok()?;
	(Secs.is_finite() && Secs > 0.0).then_some(Secs)

}

pub fn run(Job: &VideoJob, Rep: &mut dyn Reporter) -> Result<()> {

	ensure!(Job.source != Job.dest, "a video cannot be converted onto itself");
	ensure!(available(), "{NO_FFMPEG}");
	let Duration = duration_of(&Job.source);
	let mut Job = Job.clone();
	let mut Tries = 0;
	loop {
		match run_once(&Job, Duration, Rep) {
			Err(E) if Job.target.is_frame() && Tries < 8 && E.downcast_ref::<Stopped>().is_none() => {
				Tries += 1;
				let At = frame_time(&Job.options, Duration);
				Job.options.at_secs = if At < 0.05 { 0.0 } else { At / 2.0 };
				if Tries > 1 && At == 0.0 {
					return Err(E);
				}
			}
			Other => return Other,
		}
	}

}

fn run_once(Job: &VideoJob, Duration: Option<f64>, Rep: &mut dyn Reporter) -> Result<()> {

	let Args = ffmpeg_args(Job, Duration)?;
	let mut Cmd = Command::new("ffmpeg");
	Cmd.args(&Args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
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
	let mut stopped = false;
	let mut Done = 0.0f64;
	for Line in BufReader::new(Stdout).lines() {
		let Ok(Line) = Line else { break };
		if let (Some(Secs), Some(Total)) = (parse_progress(&Line), Duration) {
			Done = Done.max((Secs / Total).clamp(0.0, 1.0));
		}
		if is_block_end(&Line) && !Rep.progress(Done) {
			stopped = true;
			break;
		}
	}
	if stopped {
		let _ = Child.kill();
		let _ = Child.wait();
		let _ = Errors.join();
		return Err(Stopped.into());
	}
	let Status = Child.wait()?;
	let Text = Errors.join().unwrap_or_default();
	if !Status.success() {
		let Why = Text.lines().rev().find(|L| !L.trim().is_empty()).unwrap_or("ffmpeg stopped without saying why");
		bail!("{Why}");
	}
	ensure!(std::fs::metadata(&Job.dest).is_ok_and(|m| m.len() > 0), "ffmpeg made an empty file");
	if !Rep.progress(1.0) {
		return Err(Stopped.into());
	}
	Ok(())

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::path::PathBuf;

	fn job(Target: VideoTarget, Options: VideoOptions) -> VideoJob {
		VideoJob { source: PathBuf::from("/tmp/in.mkv"), dest: PathBuf::from("/tmp/out.x"), target: Target, options: Options }
	}

	fn text(Args: &[OsString]) -> Vec<String> {
		Args.iter().map(|A| A.to_string_lossy().into_owned()).collect()
	}

	fn has(Args: &[String], Pair: [&str; 2]) -> bool {
		Args.windows(2).any(|W| W[0] == Pair[0] && W[1] == Pair[1])
	}

	#[test]
	fn the_command_line_of_each_target() {

		let O = VideoOptions { short_side: Some(720), quality: VideoQuality::High, ..VideoOptions::default() };
		let Mp4 = text(&ffmpeg_args(&job(VideoTarget::Mp4H264, O), Some(10.0)).unwrap());
		assert!(has(&Mp4, ["-c:v", "libx264"]) && has(&Mp4, ["-crf", "18"]) && has(&Mp4, ["-b:a", "192k"]));
		assert!(Mp4.iter().any(|a| a.contains("min(ih,720)")), "the short side is limited");
		assert_eq!(Mp4.last().unwrap(), "/tmp/out.x", "the new file comes last");
		assert!(Mp4.contains(&"-y".to_string()) && has(&Mp4, ["-i", "/tmp/in.mkv"]));

		let M4a = text(&ffmpeg_args(&job(VideoTarget::M4a, VideoOptions::default()), None).unwrap());
		assert!(M4a.contains(&"-vn".to_string()) && has(&M4a, ["-f", "ipod"]) && has(&M4a, ["-b:a", "128k"]));
		let Wav = text(&ffmpeg_args(&job(VideoTarget::Wav, VideoOptions::default()), None).unwrap());
		assert!(has(&Wav, ["-c:a", "pcm_s16le"]));
		let Gif = text(&ffmpeg_args(&job(VideoTarget::Gif, VideoOptions::default()), Some(10.0)).unwrap());
		assert!(Gif.iter().any(|a| a.starts_with("fps=10.000,") && a.contains("palettegen")) && has(&Gif, ["-loop", "0"]));
		assert!(ffmpeg_args(&job(VideoTarget::Mp4Av1, VideoOptions::default()), None).is_err());

	}

	#[test]
	fn a_long_video_gets_a_gif_with_fewer_pictures_a_second() {

		let O = VideoOptions { fps: 20, ..VideoOptions::default() };
		let Gif = text(&ffmpeg_args(&job(VideoTarget::Gif, O), Some(300.0)).unwrap());
		assert!(Gif.iter().any(|a| a.starts_with("fps=2.000,")), "600 pictures at most: {Gif:?}");

	}

	#[test]
	fn a_still_picture_is_taken_where_asked_and_never_past_the_end() {

		let At = |Secs: f64, D: Option<f64>| frame_time(&VideoOptions { at_secs: Secs, ..VideoOptions::default() }, D);
		assert_eq!(At(3.0, Some(10.0)), 3.0);
		assert!((At(99.0, Some(10.0)) - 9.9).abs() < 1e-9);
		assert_eq!(At(99.0, None), 99.0);
		assert_eq!(At(5.0, Some(0.05)), 0.0);
		let Png = text(&ffmpeg_args(&job(VideoTarget::FramePng, VideoOptions { at_secs: 2.5, ..VideoOptions::default() }), Some(10.0)).unwrap());
		assert!(has(&Png, ["-ss", "2.500"]) && has(&Png, ["-frames:v", "1"]));
		let Ss = Png.iter().position(|A| A == "-ss").unwrap();
		let I = Png.iter().position(|A| A == "-i").unwrap();
		assert!(Ss < I, "the seek comes before the input, which makes it fast");
		assert!(jpeg_q(VideoQuality::High) < jpeg_q(VideoQuality::Low));

	}

	#[test]
	fn the_progress_lines_of_ffmpeg() {

		assert_eq!(parse_progress("out_time_us=1500000"), Some(1.5));
		assert_eq!(parse_progress("out_time_us=N/A"), None);
		assert_eq!(parse_progress("out_time_us=-9223372036854775807"), None);
		assert_eq!(parse_progress("out_time=00:00:01.500000"), None);
		assert_eq!(parse_progress("progress=end"), None);
		assert!(is_block_end("progress=continue") && is_block_end("progress=end"));
		assert!(!is_block_end("out_time_us=1") && !is_block_end("frame=3"));

	}

	struct Scratch(PathBuf);

	impl Scratch {
		fn new(Name: &str) -> Self {

			let Dir = std::env::temp_dir().join(format!("fw-ffmpeg-{Name}-{}", std::process::id()));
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
		available() && crate::on_path("ffprobe")
	}

	fn has_encoder(Name: &str) -> bool {
		Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).output().is_ok_and(|O| String::from_utf8_lossy(&O.stdout).contains(Name))
	}

	fn sample(Dir: &Path) -> PathBuf {

		let path = Dir.join("sample.mkv");
		let IsOk = Command::new("ffmpeg")
			.args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=10:duration=2", "-f", "lavfi", "-i", "sine=duration=2"])
			.args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-y"])
			.arg(&path)
			.status()
			.is_ok_and(|S| S.success());
		assert!(IsOk, "the sample video could not be made");
		path

	}

	struct Watch {
		seen: Vec<f64>,
		stop_at: Option<f64>,
	}

	impl Reporter for Watch {
		fn progress(&mut self, Done: f64) -> bool {

			self.seen.push(Done);
			self.stop_at.is_none_or(|S| Done < S)

		}
	}

	fn convert(Dir: &Path, Source: &Path, Target: VideoTarget, Options: VideoOptions) -> (Result<()>, PathBuf, Watch) {

		let Dest = fw_convert::video::reserve_new(Dir, &fw_convert::target_name(Source, Target.ext())).unwrap();
		let mut Watch = Watch { seen: Vec::new(), stop_at: None };
		let R = run(&VideoJob { source: Source.to_path_buf(), dest: Dest.clone(), target: Target, options: Options }, &mut Watch);
		(R, Dest, Watch)

	}

	fn probe(File: &Path, Entries: &str) -> String {

		let Out = Command::new("ffprobe").args(["-v", "error", "-show_entries", Entries, "-of", "default=noprint_wrappers=1:nokey=1"]).arg(File).output().unwrap();
		String::from_utf8_lossy(&Out.stdout).trim().replace('\n', " ")

	}

	#[test]
	fn a_video_becomes_an_mp4_of_the_size_asked() {

		if !tools() {
			return;
		}
		let S = Scratch::new("mp4");
		let Src = sample(&S.0);
		let (R, Dest, Watch) = convert(&S.0, &Src, VideoTarget::Mp4H264, VideoOptions { short_side: Some(120), ..VideoOptions::default() });
		R.unwrap();
		assert_eq!(probe(&Dest, "stream=codec_name,width,height"), "h264 160 120 aac");
		assert_eq!(Watch.seen.last(), Some(&1.0));
		assert!(Watch.seen.windows(2).all(|w| w[0] <= w[1]), "the progress only grows: {:?}", Watch.seen);
		let (R, Dest, _) = convert(&S.0, &Src, VideoTarget::Mp4H264, VideoOptions { short_side: Some(1080), ..VideoOptions::default() });
		R.unwrap();
		assert!(probe(&Dest, "stream=width,height").starts_with("320 240"));

	}

	#[test]
	fn the_sound_alone_and_the_animation_and_the_pictures() {

		if !tools() {
			return;
		}
		let S = Scratch::new("others");
		let Src = sample(&S.0);
		let (R, Wav, _) = convert(&S.0, &Src, VideoTarget::Wav, VideoOptions::default());
		R.unwrap();
		assert_eq!(probe(&Wav, "stream=codec_name"), "pcm_s16le");
		let (R, M4a, _) = convert(&S.0, &Src, VideoTarget::M4a, VideoOptions::default());
		R.unwrap();
		assert_eq!(probe(&M4a, "stream=codec_name"), "aac");
		if has_encoder("libmp3lame") {
			let (R, Mp3, _) = convert(&S.0, &Src, VideoTarget::Mp3, VideoOptions::default());
			R.unwrap();
			assert_eq!(probe(&Mp3, "stream=codec_name"), "mp3");
		}
		let (R, Gif, _) = convert(&S.0, &Src, VideoTarget::Gif, VideoOptions { gif_side: 160, fps: 5, ..VideoOptions::default() });
		R.unwrap();
		assert_eq!(probe(&Gif, "stream=codec_name,width,height"), "gif 160 120");
		let (R, Png, _) = convert(&S.0, &Src, VideoTarget::FramePng, VideoOptions { at_secs: 1.0, ..VideoOptions::default() });
		R.unwrap();
		assert_eq!(probe(&Png, "stream=codec_name,width,height"), "png 320 240");
		let (R, Jpg, _) = convert(&S.0, &Src, VideoTarget::FrameJpeg, VideoOptions { at_secs: 60.0, ..VideoOptions::default() });
		R.unwrap();
		assert_eq!(probe(&Jpg, "stream=codec_name,width,height"), "mjpeg 320 240");

	}

	#[test]
	fn a_picture_past_the_last_one_gives_the_last_one_even_when_the_sound_is_longer() {

		if !tools() {
			return;
		}
		let S = Scratch::new("longsound");
		let Src = S.0.join("long.mkv");
		let IsOk = Command::new("ffmpeg")
			.args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=10:duration=2", "-f", "lavfi", "-i", "sine=duration=6"])
			.args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-y"])
			.arg(&Src)
			.status()
			.is_ok_and(|S| S.success());
		assert!(IsOk);
		let (R, Jpg, _) = convert(&S.0, &Src, VideoTarget::FrameJpeg, VideoOptions { at_secs: 5.0, ..VideoOptions::default() });
		R.unwrap();
		assert_eq!(probe(&Jpg, "stream=codec_name,width,height"), "mjpeg 320 240");

	}

	#[test]
	fn the_work_tells_that_it_lives_also_when_it_cannot_tell_how_far_it_is() {

		if !tools() {
			return;
		}
		let S = Scratch::new("alive");
		let Src = sample(&S.0);
		let Dest = fw_convert::video::reserve_new(&S.0, "alive.gif").unwrap();
		let Job = VideoJob { source: Src, dest: Dest, target: VideoTarget::Gif, options: VideoOptions::default() };
		let mut Watch = Watch { seen: Vec::new(), stop_at: None };
		run_once(&Job, None, &mut Watch).unwrap();
		assert!(Watch.seen.len() >= 2, "a sign of life besides the end: {:?}", Watch.seen);
		assert!(Watch.seen.windows(2).all(|w| w[0] <= w[1]));

	}

	#[test]
	fn a_stop_ends_the_work_and_a_broken_file_says_so() {

		if !tools() {
			return;
		}
		let S = Scratch::new("stop");
		let Src = sample(&S.0);
		let Dest = fw_convert::video::reserve_new(&S.0, "stopped.mp4").unwrap();
		let mut Watch = Watch { seen: Vec::new(), stop_at: Some(0.0) };
		let Failure = run(&VideoJob { source: Src.clone(), dest: Dest, target: VideoTarget::Mp4H264, options: VideoOptions::default() }, &mut Watch).unwrap_err();
		assert!(Failure.downcast_ref::<Stopped>().is_some(), "{Failure:#}");

		let Bad = S.0.join("bad.mkv");
		std::fs::write(&Bad, b"this is not a video").unwrap();
		let (R, _, _) = convert(&S.0, &Bad, VideoTarget::Mp4H264, VideoOptions::default());
		let Why = format!("{:#}", R.unwrap_err());
		assert!(!Why.is_empty() && !Why.contains("Stopped"), "{Why}");

	}
}
