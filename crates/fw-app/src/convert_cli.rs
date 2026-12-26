use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{Context, ensure};
use fw_convert::{AudioFormat, AudioOptions, DocFormat, Metadata, PictureFormat, PictureOptions, TableFormat, TableOptions, TextFormat, VideoOptions, VideoQuality, VideoTarget};

pub const ARG: &str = "convert";
pub const HEIF_WORKER_ARG: &str = "--heif-worker";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
	Picture(PictureFormat),
	Text(TextFormat),
	Table(TableFormat),
	Audio(AudioFormat),
	Video(VideoTarget),
	Document(DocFormat),
}

#[derive(Debug, PartialEq)]
pub struct Job {
	pub files: Vec<PathBuf>,
	pub format: Target,
	pub quality: u8,
	pub max_side: Option<u32>,
	pub table: TableOptions,
	pub metadata: Metadata,
	pub first_frame_only: bool,
	pub audio: AudioOptions,
	pub video: VideoOptions,
	pub separate: bool,
	pub dpi: u32,
}

const USAGE: &str = "usage: foldwick convert <files...> --to <png|jpg|webp|avif|jxl|bmp|tif|gif|ico|qoi|md|html|txt|csv|tsv|xlsx|ods|json|mp3|m4a|flac|wav|mp4|hevc|av1|pdf|docx> [--quality 1-100] [--max <pixels>] [--metadata remove|keep|nolocation] [--first-frame] [--semicolon] [--compact] [--separate] [--dpi <n>]
   video: --to <mp4|hevc|av1|m4a|mp3|wav|gif|png|jpg> [--res <1080|720|480>] [--fps <1-30>] [--at <seconds>]
   audio: --to <mp3|m4a|flac|wav> [--bitrate <kbps>] [--rate <Hz>] [--channels 1|2] [--bits 16|24] [--no-tags]";

pub fn parse(Args: &[String]) -> Result<Job, String> {

	let mut Files = Vec::new();
	let (mut Format, mut Quality, mut MaxSide) = (None, 90u8, None);
	let mut Table = TableOptions::default();
	let (mut Metadata, mut FirstFrameOnly) = (Metadata::Remove, false);
	let mut Audio = AudioOptions::default();
	let mut Video = VideoOptions::default();
	let (mut Separate, mut Dpi) = (false, 150u32);
	let mut It = Args.iter();
	while let Some(A) = It.next() {
		let mut Value = |Name: &str| It.next().cloned().ok_or_else(|| format!("{Name} needs a value"));
		match A.as_str() {
			"--to" => {
				let V = Value("--to")?;
				let Ext = V.trim_start_matches('.').to_ascii_lowercase();
				let Target = PictureFormat::of_ext(&Ext)
					.map(Target::Picture)
					.or_else(|| TextFormat::of_ext(&Ext).map(Target::Text))
					.or_else(|| TableFormat::of_ext(&Ext).map(Target::Table))
					.or_else(|| AudioFormat::of_ext(&Ext).map(Target::Audio))
					.or_else(|| VideoTarget::of_key(&Ext).map(Target::Video))
					.or_else(|| (Ext == "pdf").then_some(Target::Document(DocFormat::Pdf)))
					.or_else(|| (Ext == "docx").then_some(Target::Document(DocFormat::Docx)));
				Format = Some(Target.ok_or_else(|| format!("unknown format: {V}"))?);
			}
			"--quality" => {
				let V = Value("--quality")?;
				Quality = V.parse::<u8>().ok().filter(|Q| (1..=100).contains(Q)).ok_or_else(|| format!("--quality takes 1 to 100, not {V}"))?;
			}
			"--max" => {
				let V = Value("--max")?;
				MaxSide = Some(V.parse::<u32>().ok().filter(|M| *M >= 1).ok_or_else(|| format!("--max takes a number of pixels, not {V}"))?);
			}
			"--semicolon" => Table.semicolon = true,
			"--compact" => Table.compact_json = true,
			"--metadata" => {
				let V = Value("--metadata")?;
				Metadata = match V.to_ascii_lowercase().as_str() {
					"remove" | "none" => Metadata::Remove,
					"keep" | "all" => Metadata::Keep,
					"nolocation" | "no-location" => Metadata::KeepWithoutLocation,
					_ => return Err(format!("--metadata takes remove, keep or nolocation, not {V}")),
				};
			}
			"--first-frame" => FirstFrameOnly = true,
			"--bitrate" => {
				let V = Value("--bitrate")?;
				Audio.bitrate_kbps = V.parse::<u32>().ok().filter(|B| (8..=640).contains(B)).ok_or_else(|| format!("--bitrate takes kilobits a second (8 to 640), not {V}"))?;
			}
			"--rate" => {
				let V = Value("--rate")?;
				Audio.sample_rate = Some(V.parse::<u32>().ok().filter(|R| (8_000..=384_000).contains(R)).ok_or_else(|| format!("--rate takes a sample rate in Hz, not {V}"))?);
			}
			"--channels" => {
				let V = Value("--channels")?;
				Audio.channels = Some(V.parse::<u16>().ok().filter(|c| (1..=2).contains(c)).ok_or_else(|| format!("--channels takes 1 or 2, not {V}"))?);
			}
			"--bits" => {
				let V = Value("--bits")?;
				Audio.bits = Some(V.parse::<u8>().ok().filter(|B| matches!(B, 16 | 24)).ok_or_else(|| format!("--bits takes 16 or 24, not {V}"))?);
			}
			"--no-tags" => Audio.keep_tags = false,
			"--separate" => Separate = true,
			"--dpi" => {
				let V = Value("--dpi")?;
				Dpi = V.parse::<u32>().ok().filter(|D| (36..=1200).contains(D)).ok_or_else(|| format!("--dpi takes 36 to 1200, not {V}"))?;
			}
			"--res" => {
				let V = Value("--res")?;
				let Px = V.trim_end_matches(['p', 'P']).parse::<u32>().ok().filter(|R| *R >= 2).ok_or_else(|| format!("--res takes a size like 720, not {V}"))?;
				Video.short_side = Some(Px);
			}
			"--fps" => {
				let V = Value("--fps")?;
				Video.fps = V.parse::<u32>().ok().filter(|F| (1..=30).contains(F)).ok_or_else(|| format!("--fps takes 1 to 30, not {V}"))?;
			}
			"--at" => {
				let V = Value("--at")?;
				Video.at_secs = V.parse::<f64>().ok().filter(|T| *T >= 0.0 && T.is_finite()).ok_or_else(|| format!("--at takes a time in seconds, not {V}"))?;
			}
			S if S.starts_with("--") => return Err(format!("unknown option: {S}")),
			S => Files.push(PathBuf::from(S)),
		}
	}
	let Format = Format.ok_or("--to is missing")?;
	if Files.is_empty() {
		return Err("no files given".into());
	}
	Video.quality = VideoQuality::from_percent(Quality);
	if let Some(M) = MaxSide {
		Video.gif_side = M.clamp(16, 4096);
	}
	Ok(Job { files: Files, format: Format, quality: Quality, max_side: MaxSide, table: Table, metadata: Metadata, first_frame_only: FirstFrameOnly, audio: Audio, video: Video, separate: Separate, dpi: Dpi })

}

pub fn run(Args: &[String]) -> i32 {

	let Job = match parse(Args) {
		Ok(Job) => Job,
		Err(Why) => {
			crate::state_api::write_out(&format!("{Why}\n{USAGE}"));
			return 2;
		}
	};
	let Here = std::env::current_dir().unwrap_or_default();
	let Files: Vec<PathBuf> = Job.files.iter().map(|F| if F.is_absolute() { F.clone() } else { Here.join(F) }).collect();
	let Lines = convert_all(&Job, &Files);
	let Failed = Lines.iter().filter(|(IsOk, _)| !IsOk).count();
	for (_, Line) in &Lines {
		crate::state_api::write_out(Line);
	}
	i32::from(Failed > 0)

}

fn is_heif(path: &Path) -> bool {
	path.extension().is_some_and(|Ext| Ext.eq_ignore_ascii_case("heic") || Ext.eq_ignore_ascii_case("heif"))
}

pub fn menu_picture(Source: &Path, Format: PictureFormat, Options: &PictureOptions) -> anyhow::Result<PathBuf> {

	if !is_heif(Source) {
		return fw_win::convert::picture(Source, Format, Options);
	}

	#[cfg(windows)]
	use std::os::windows::process::CommandExt;
	use std::process::{Command, Stdio};
	#[cfg(windows)]
	use windows::Win32::System::Threading::CREATE_NO_WINDOW;

	let mut Cmd = Command::new(std::env::current_exe()?);
	Cmd.arg(HEIF_WORKER_ARG)
		.arg(Source)
		.arg(Format.ext())
		.arg(serde_json::to_string(Options)?)
		.stdin(Stdio::null());
	#[cfg(windows)]
	Cmd.creation_flags(CREATE_NO_WINDOW.0);
	let Output = Cmd.output().context("starting the HEIF converter")?;
	let Reply = String::from_utf8_lossy(&Output.stdout);
	let Reply = Reply.trim_end_matches(['\r', '\n']);
	if !Output.status.success() {
		ensure!(!Reply.is_empty(), "the HEIF converter stopped ({})", Output.status);
		anyhow::bail!("{Reply}");
	}
	let Name = Path::new(Reply);
	ensure!(Name.file_name() == Some(Name.as_os_str()), "the HEIF converter returned an invalid file name");
	Ok(Source.parent().context("the source has no folder")?.join(Name))

}

fn heif_job(Args: &[OsString]) -> anyhow::Result<(PathBuf, PictureFormat, PictureOptions)> {

	let [Source, Format, Options] = Args else { anyhow::bail!("the HEIF converter was started wrongly") };
	let Source = PathBuf::from(Source);
	ensure!(is_heif(&Source), "the HEIF converter was not given a HEIF file");
	let Format = Format.to_str().and_then(PictureFormat::of_ext).context("unknown picture format")?;
	let Options = serde_json::from_str(Options.to_str().context("invalid picture options")?)?;
	Ok((Source, Format, Options))

}

pub fn run_heif_worker(Args: &[OsString]) -> i32 {

	let Result = heif_job(Args).and_then(|(Source, Format, Options)| {
		fw_win::convert::pictures(&[Source], Format, &Options, &AtomicBool::new(false), &|_, _, _| {})
			.pop()
			.context("the picture conversion did not run")?
			.result
	});
	match Result {
		Ok(path) => {
			crate::state_api::write_out(&path.file_name().unwrap_or_default().to_string_lossy());
			0
		}
		Err(E) => {
			crate::state_api::write_out(&format!("{E:#}"));
			1
		}
	}

}

fn done_line(Source: &Path, New: &[PathBuf], Notes: &[String]) -> (bool, String) {

	let Made = New.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ");
	let Said = if Notes.is_empty() { String::new() } else { format!(" [{}]", Notes.join("; ")) };
	(true, format!("{} -> {Made}{Said}", Source.display()))

}

fn failed_line(Source: &Path, Why: &anyhow::Error) -> (bool, String) {
	(false, format!("{}: {Why:#}", Source.display()))
}

fn outcome_line(O: &fw_win::convert::Outcome) -> (bool, String) {
	match &O.result {
		Ok(New) => done_line(&O.source, std::slice::from_ref(New), &[]),
		Err(E) => failed_line(&O.source, E),
	}
}

fn convert_all(Job: &Job, Files: &[PathBuf]) -> Vec<(bool, String)> {

	let Never = AtomicBool::new(false);
	let Ext = |F: &PathBuf| fw_convert::ext_of(F);
	let mut Lines = Vec::new();
	let (Videos, Files): (Vec<PathBuf>, Vec<PathBuf>) = Files.iter().cloned().partition(|F| fw_convert::is_video(&Ext(F)));
	match video_target(Job.format) {
		Some(Target) => {
			for (Source, Result) in crate::convert_video::convert_all(&Videos, Target, &Job.video, &Never, &|_, _| {}) {
				Lines.push(outcome_line(&fw_win::convert::Outcome { source: Source, result: Result }));
			}
		}
		None => {
			for F in &Videos {
				Lines.push(failed_line(F, &anyhow::anyhow!("a video turns into mp4, hevc, av1, m4a, mp3, wav, gif, png or jpg")));
			}
		}
	}
	let Document = |F: &PathBuf, To: DocFormat, Lines: &mut Vec<(bool, String)>| match fw_convert::convert_document_file(F, To) {
		Ok(Done) => Lines.push(done_line(F, &Done.files, &Done.notes)),
		Err(E) => Lines.push(failed_line(F, &E)),
	};
	let Options = PictureOptions {
		quality: Job.quality,
		max_side: Job.max_side,
		metadata: Job.metadata,
		first_frame_only: Job.first_frame_only,
		..PictureOptions::default()
	};
	match Job.format {
		Target::Video(_) => {
			for F in &Files {
				Lines.push(failed_line(F, &anyhow::anyhow!("not a video the converter takes")));
			}
		}
		Target::Picture(Format) => {
			let Pdfs: Vec<PathBuf> = Files.iter().filter(|F| Ext(F) == "pdf").cloned().collect();
			let Pictures: Vec<PathBuf> = Files.iter().filter(|F| fw_convert::is_picture(&Ext(F))).cloned().collect();
			for F in Files.iter().filter(|F| Ext(F) != "pdf" && !fw_convert::is_picture(&Ext(F))) {
				Lines.push(failed_line(F, &anyhow::anyhow!("not a picture the converter takes")));
			}
			for O in fw_win::convert_documents::pdf_pages(&Pdfs, Format, &Options, Job.dpi, &Never, &|_, _, _| {}) {
				match &O.result {
					Ok(Made) => Lines.push(done_line(&O.source, Made, &[])),
					Err(E) => Lines.push(failed_line(&O.source, E)),
				}
			}
			Lines.extend(fw_win::convert::pictures(&Pictures, Format, &Options, &Never, &|_, _, _| {}).iter().map(outcome_line));
		}
		Target::Audio(Format) => {
			let (Audio, Others): (Vec<PathBuf>, Vec<PathBuf>) = Files.iter().cloned().partition(|F| fw_convert::is_audio(&Ext(F)));
			for F in &Others {
				Lines.push(failed_line(F, &anyhow::anyhow!("not an audio file the converter takes")));
			}
			Lines.extend(crate::convert_audio::convert_files(&Audio, Format, &Job.audio, &Never, &mut |_, _| {}).iter().map(outcome_line));
		}
		Target::Text(Format) => {
			for F in &Files {
				if let Some(Table) = TableFormat::reads(&Ext(F)).then(|| TableFormat::of_target_name(Format.ext())).flatten() {
					Lines.extend(table_outcomes(F, Table, &Job.table).iter().map(outcome_line));
				} else if fw_convert::is_document_source(&Ext(F)) {
					let To = match Format {
						TextFormat::Txt => DocFormat::Txt,
						TextFormat::Md => DocFormat::Md,
						TextFormat::Html => DocFormat::Html,
					};
					Document(F, To, &mut Lines);
				} else {
					Lines.push(outcome_line(&fw_win::convert::Outcome { source: F.clone(), result: fw_convert::convert_text_file(F, Format) }));
				}
			}
		}
		Target::Table(Format) => {
			for F in &Files {
				Lines.extend(table_outcomes(F, Format, &Job.table).iter().map(outcome_line));
			}
		}
		Target::Document(To) => {
			let Pictures: Vec<PathBuf> = if To == DocFormat::Pdf { Files.iter().filter(|F| fw_convert::is_picture(&Ext(F))).cloned().collect() } else { Vec::new() };
			for F in Files.iter().filter(|F| !Pictures.contains(F)) {
				Document(F, To, &mut Lines);
			}
			if !Pictures.is_empty() {
				if Job.separate {
					for O in fw_win::convert_documents::pictures_to_pdfs(&Pictures, &Options, &Never, &|_, _, _| {}) {
						Lines.push(outcome_line(&O));
					}
				} else {
					match fw_win::convert_documents::pictures_to_pdf(&Pictures, &Options, &Never, &|_, _, _| {}) {
						Ok(Some(Made)) => {
							let mut Sorted = Pictures.clone();
							Sorted.sort_by(|A, B| fw_convert::natural_cmp(&A.file_name().unwrap_or_default().to_string_lossy(), &B.file_name().unwrap_or_default().to_string_lossy()));
							for (Src, Why) in &Made.skipped {
								Lines.push((false, format!("{}: {Why}", Src.display())));
							}
							let Used: Vec<String> = Sorted.iter().filter(|p| !Made.skipped.iter().any(|(S, _)| S == *p)).map(|p| p.display().to_string()).collect();
							let Pages = if Made.pages == 1 { "1 page".to_string() } else { format!("{} pages", Made.pages) };
							Lines.push((true, format!("{} -> {} ({Pages})", Used.join(", "), Made.path.display())));
						}
						Ok(None) => {}
						Err(E) => Lines.push((false, format!("{}: {E:#}", Pictures[0].display()))),
					}
				}
			}
		}
	}
	Lines

}

fn video_target(Target: Target) -> Option<VideoTarget> {
	Some(match Target {
		Target::Video(T) => T,
		Target::Audio(AudioFormat::Mp3) => VideoTarget::Mp3,
		Target::Audio(AudioFormat::M4a) => VideoTarget::M4a,
		Target::Audio(AudioFormat::Wav) => VideoTarget::Wav,
		Target::Picture(PictureFormat::Png) => VideoTarget::FramePng,
		Target::Picture(PictureFormat::Jpeg) => VideoTarget::FrameJpeg,
		Target::Picture(PictureFormat::Gif) => VideoTarget::Gif,
		_ => return None,
	})
}

fn table_outcomes(Source: &PathBuf, Format: TableFormat, Options: &TableOptions) -> Vec<fw_win::convert::Outcome> {
	match fw_convert::convert_table_file(Source, Format, Options) {
		Ok(Made) => Made.into_iter().map(|New| fw_win::convert::Outcome { source: Source.clone(), result: Ok(New) }).collect(),
		Err(E) => vec![fw_win::convert::Outcome { source: Source.clone(), result: Err(E) }],
	}
}

#[cfg(test)]
mod tests {
	use super::{Job, Target, parse, video_target};
	use fw_convert::{AudioFormat, AudioOptions, DocFormat, Metadata, PictureFormat, TableFormat, TextFormat, VideoOptions, VideoQuality, VideoTarget};
	use std::path::PathBuf;

	fn words(S: &str) -> Vec<String> {
		S.split_whitespace().map(String::from).collect()
	}

	#[test]
	fn the_heif_worker_keeps_the_source_and_picture_options() {

		let Source = PathBuf::from(r"C:\pictures\photo fête.HEIF");
		let Options = fw_convert::PictureOptions {
			quality: 75,
			max_side: Some(1920),
			background: [45, 28, 12],
			metadata: Metadata::KeepWithoutLocation,
			first_frame_only: true,
		};
		let mut Args = [Source.clone().into_os_string(), "webp".into(), serde_json::to_string(&Options).unwrap().into()];
		assert_eq!(super::heif_job(&Args).unwrap(), (Source, PictureFormat::Webp, Options));
		Args[0] = "photo.png".into();
		assert!(super::heif_job(&Args).is_err());

	}

	#[test]
	fn a_command_line_is_read_and_a_wrong_one_is_said() {

		assert_eq!(
			parse(&words("a.png b.heic --to JPG --quality 80 --max 1920")),
			Ok(Job { files: vec![PathBuf::from("a.png"), PathBuf::from("b.heic")], format: Target::Picture(PictureFormat::Jpeg), quality: 80, max_side: Some(1920), table: Default::default(), metadata: Metadata::Remove, first_frame_only: false, audio: AudioOptions::default(), video: VideoOptions { quality: VideoQuality::Medium, gif_side: 1920, ..VideoOptions::default() }, separate: false, dpi: 150 })
		);
		assert_eq!(parse(&words("x.png --to .webp")).map(|j| (j.format, j.quality, j.max_side)), Ok((Target::Picture(PictureFormat::Webp), 90, None)));
		assert_eq!(parse(&words("notes.md --to HTML")).map(|j| j.format), Ok(Target::Text(TextFormat::Html)));
		assert_eq!(parse(&words("a.xlsx --to csv --semicolon")).map(|j| (j.format, j.table.semicolon)), Ok((Target::Table(TableFormat::Csv), true)));
		assert_eq!(parse(&words("a.csv --to json --compact")).map(|j| (j.format, j.table.compact_json)), Ok((Target::Table(TableFormat::Json), true)));
		let Song = parse(&words("a.flac --to MP3 --bitrate 128 --rate 44100 --channels 1 --no-tags")).unwrap();
		assert_eq!(Song.format, Target::Audio(AudioFormat::Mp3));
		assert_eq!(Song.audio, AudioOptions { bitrate_kbps: 128, sample_rate: Some(44_100), channels: Some(1), bits: None, keep_tags: false });
		assert_eq!(parse(&words("a.wav --to m4a")).map(|j| (j.format, j.audio)), Ok((Target::Audio(AudioFormat::M4a), AudioOptions::default())));
		assert_eq!(parse(&words("a.mp3 --to flac --bits 24")).map(|j| j.audio.bits), Ok(Some(24)));
		assert!(parse(&words("a.wav --to mp3 --bitrate 3")).is_err());
		assert!(parse(&words("a.wav --to wav --bits 20")).is_err());
		assert!(parse(&words("a.wav --to wav --channels 6")).is_err());
		assert!(parse(&words("x.png")).is_err(), "no format");
		assert!(parse(&words("--to png")).is_err(), "no files");
		assert!(parse(&words("x.png --to odt")).is_err());
		assert_eq!(parse(&words("a.md b.html --to PDF")).map(|j| j.format), Ok(Target::Document(DocFormat::Pdf)));
		assert_eq!(parse(&words("a.md --to docx")).map(|j| j.format), Ok(Target::Document(DocFormat::Docx)));
		assert_eq!(parse(&words("a.png b.png --to pdf --separate --dpi 200")).map(|j| (j.separate, j.dpi)), Ok((true, 200)));
		assert!(parse(&words("a.pdf --to png --dpi 5")).is_err());
		assert!(parse(&words("x.png --to png --quality 0")).is_err());
		assert!(parse(&words("x.png --to png --quality")).is_err(), "a value missing at the end");
		assert!(parse(&words("x.png --to png --fast")).is_err());
		let More = parse(&words("a.gif --to avif --metadata nolocation --first-frame")).unwrap();
		assert_eq!((More.format, More.metadata, More.first_frame_only), (Target::Picture(PictureFormat::Avif), Metadata::KeepWithoutLocation, true));
		assert!(parse(&words("a.jpg --to png --metadata maybe")).is_err());
		let V = parse(&words("clip.mkv --to hevc --res 720p --fps 15 --at 2.5 --quality 30")).unwrap();
		assert_eq!(V.format, Target::Video(VideoTarget::Mp4Hevc));
		assert_eq!(parse(&words("clip.mkv --to av1")).unwrap().format, Target::Video(VideoTarget::Mp4Av1));
		assert_eq!((V.video.short_side, V.video.fps, V.video.at_secs, V.video.quality), (Some(720), 15, 2.5, VideoQuality::Low));
		assert!(parse(&words("a.mp4 --to mp4 --fps 99")).is_err());
		assert!(parse(&words("a.mp4 --to mp4 --at -1")).is_err());

	}

	#[test]
	fn an_audio_or_picture_word_means_the_sound_or_a_frame_for_a_video() {

		let Mp3 = parse(&words("clip.mp4 --to MP3")).unwrap().format;
		assert_eq!(Mp3, Target::Audio(AudioFormat::Mp3), "the audio family reads the word");
		assert_eq!(video_target(Mp3), Some(VideoTarget::Mp3), "and a video file gets its sound");
		assert_eq!(video_target(Target::Picture(PictureFormat::Png)), Some(VideoTarget::FramePng));
		assert_eq!(video_target(Target::Picture(PictureFormat::Gif)), Some(VideoTarget::Gif));
		assert_eq!(video_target(Target::Audio(AudioFormat::Flac)), None, "no FLAC from a video");
		assert_eq!(video_target(Target::Table(TableFormat::Csv)), None);

	}
}
