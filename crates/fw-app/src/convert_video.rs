use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use gpui::{App, SharedString, Window};
use fw_ui::IconName as L;
use fw_convert::video::{self, VideoJob, VideoOptions, VideoQuality, VideoTarget};

use crate::fluent_menu::{Item, MenuIcon};
use crate::t;

const SILENCE: Duration = Duration::from_secs(180);

#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str("cancelled")
	}
}

impl std::error::Error for Cancelled {}

#[derive(Debug, PartialEq)]
enum Line {
	Progress(u32),
	Note(String),
	Done,
	Failed(String),
}

fn parse_line(Line: &str) -> Option<Line> {

	let Line = Line.trim_end();
	if Line == "OK" {
		return Some(Line::Done);
	}
	let (kind, Rest) = Line.split_once(' ')?;
	match kind {
		"P" => Some(Line::Progress(Rest.trim().parse::<u32>().ok()?.min(1000))),
		"N" => Some(Line::Note(Rest.to_string())),
		"E" => Some(Line::Failed(Rest.to_string())),
		_ => None,
	}

}

pub fn convert_one(Source: &Path, Target: VideoTarget, Options: &VideoOptions, Cancel: &AtomicBool, Progress: &dyn Fn(u32)) -> anyhow::Result<PathBuf> {

	let Dir = Source.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", Source.display()))?;
	let Dest = fw_convert::video::reserve_new(Dir, &fw_convert::target_name(Source, Target.ext()))?;
	let Result = run_helper(&VideoJob { source: Source.to_path_buf(), dest: Dest.clone(), target: Target, options: *Options }, Cancel, Progress);
	match Result {
		Ok(()) => Ok(Dest),
		Err(E) => {
			let _ = std::fs::remove_file(&Dest);
			Err(E)
		}
	}

}

fn run_helper(Job: &VideoJob, Cancel: &AtomicBool, Progress: &dyn Fn(u32)) -> anyhow::Result<()> {

	#[cfg(windows)]
	use std::os::windows::process::CommandExt;
	#[cfg(windows)]
	const CREATE_NO_WINDOW: u32 = 0x0800_0000;
	let Exe = std::env::current_exe()?;
	let mut Cmd = Command::new(Exe);
	Cmd.arg(crate::convert_video_helper::ARG)
		.args(Job.to_args())
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null());
	#[cfg(windows)]
	Cmd.creation_flags(CREATE_NO_WINDOW);
	let mut Child = Cmd.spawn()?;
	let Stdout = Child.stdout.take().ok_or_else(|| anyhow::anyhow!("no pipe to the converter"))?;
	let (Tx, Rx) = std::sync::mpsc::channel::<Line>();
	std::thread::Builder::new().name("fw-convert-video-reader".into()).spawn(move || {
		for Line in BufReader::new(Stdout).lines() {
			let Ok(Line) = Line else { break };
			if let Some(L) = parse_line(&Line) {
				if Tx.send(L).is_err() {
					break;
				}
			}
		}
	})?;
	let mut LastHeard = Instant::now();
	let Outcome: anyhow::Result<()> = loop {
		if Cancel.load(Ordering::Relaxed) {
			break Err(Cancelled.into());
		}
		match Rx.recv_timeout(Duration::from_millis(100)) {
			Ok(Line::Progress(p)) => {
				LastHeard = Instant::now();
				Progress(p);
			}
			Ok(Line::Note(n)) => {
				LastHeard = Instant::now();
				log::warn!("convert {}: {n}", Job.source.display());
			}
			Ok(Line::Done) => break Ok(()),
			Ok(Line::Failed(Why)) => break Err(anyhow::anyhow!("{Why}")),
			Err(RecvTimeoutError::Timeout) => {
				if LastHeard.elapsed() > SILENCE {
					break Err(anyhow::anyhow!("{}", t!("Dönüştürücü yanıt vermedi ve sonlandırıldı")));
				}
			}
			Err(RecvTimeoutError::Disconnected) => break Err(anyhow::anyhow!("{}", t!("Dönüştürücü beklenmedik biçimde kapandı"))),
		}
	};
	if Outcome.is_err() {
		let _ = Child.kill();
	}
	let _ = Child.wait();
	Outcome

}

pub fn convert_all(
	Sources: &[PathBuf],
	Target: VideoTarget,
	Options: &VideoOptions,
	Cancel: &AtomicBool,
	Progress: &dyn Fn(u32, &str),
) -> Vec<(PathBuf, anyhow::Result<PathBuf>)> {

	let n = Sources.len().max(1) as u32;
	let mut Out = Vec::new();
	for (I, Source) in Sources.iter().enumerate() {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		let Name = fw_core::history::display_name(Source);
		let I = I as u32;
		Progress(I * 1000 / n, &Name);
		let R = if fw_convert::is_video(&fw_convert::ext_of(Source)) {
			convert_one(Source, Target, Options, Cancel, &|p| Progress((I * 1000 + p) / n, &Name))
		} else {
			Err(anyhow::anyhow!("not a video the converter takes"))
		};
		let Stopped = R.as_ref().err().is_some_and(|E| E.downcast_ref::<Cancelled>().is_some());
		if Stopped {
			break;
		}
		Out.push((Source.clone(), R));
	}
	Out

}

pub fn targets(Items: &[PathBuf]) -> Vec<VideoTarget> {

	let Exts: Vec<String> = Items.iter().map(|p| fw_convert::ext_of(p)).collect();
	if !Exts.is_empty() && Exts.iter().all(|E| fw_convert::is_video(E)) {
		video::video_targets(Exts.iter().map(String::as_str), fw_win::convert_video::encoders_cached())
	} else {
		Vec::new()
	}

}

fn label(Target: VideoTarget) -> String {
	match Target {
		VideoTarget::FramePng => t!("PNG (bir kare)").to_string(),
		VideoTarget::FrameJpeg => t!("JPEG (bir kare)").to_string(),
		VideoTarget::Gif => t!("GIF (animasyon)").to_string(),
		Other => Other.label().to_string(),
	}
}

fn target_icon(Target: VideoTarget) -> MenuIcon {
	MenuIcon::Lucide(match Target {
		VideoTarget::Mp4H264 | VideoTarget::Mp4Hevc | VideoTarget::Mp4Av1 => L::FileVideoCamera,
		VideoTarget::M4a | VideoTarget::Mp3 | VideoTarget::Wav => L::FileMusic,
		VideoTarget::Gif | VideoTarget::FramePng | VideoTarget::FrameJpeg => L::FileImage,
	})
}

pub fn menu(Items: &[PathBuf], Targets: &[VideoTarget]) -> Vec<Item> {

	let mut Rows: Vec<Item> = Targets
		.iter()
		.map(|&Target| {
			let Items = Items.to_vec();
			Item::action(label(Target), target_icon(Target), move |window, Cx| {
				if crate::ctx_menu::shift_down() {
					options_dialog(Items.clone(), Target, window, Cx);
				} else {
					let Options = crate::convert_defaults::rows(Cx, &format!("video:{}", label(Target)), 5)
						.map(|V| options_from_rows(V[0], V[1], V[2], V[3], V[4]))
						.unwrap_or_default();
					crate::status_center::convert_videos(Cx, Items.clone(), Target, Options);
				}
			})
		})
		.collect();
	Rows.push(Item::Separator);
	Rows.push(Item::action(t!("Shift+tık: seçenekler"), MenuIcon::None, |_, _| {}).enabled(false));
	Rows

}

const RESOLUTIONS: [u32; 4] = [0, 1080, 720, 480];
const GIF_FPS: [u32; 4] = [5, 10, 15, 20];
const GIF_SIDES: [u32; 4] = [320, 480, 640, 800];
const FRAME_TIMES: [f64; 5] = [0.0, 1.0, 5.0, 10.0, 30.0];

pub fn options_from_rows(Res: usize, Quality: usize, Fps: usize, Side: usize, Time: usize) -> VideoOptions {

	let D = VideoOptions::default();
	VideoOptions {
		short_side: RESOLUTIONS.get(Res).copied().filter(|R| *R > 0),
		quality: VideoQuality::from_row(Quality),
		fps: GIF_FPS.get(Fps).copied().unwrap_or(D.fps),
		gif_side: GIF_SIDES.get(Side).copied().unwrap_or(D.gif_side),
		at_secs: FRAME_TIMES.get(Time).copied().unwrap_or(D.at_secs),
	}

}

fn options_dialog(Items: Vec<PathBuf>, Target: VideoTarget, window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Choice, Kind};
	use std::cell::Cell;
	use std::rc::Rc;
	let Res = Rc::new(Cell::new(0usize));
	let Quality = Rc::new(Cell::new(1usize));
	let Fps = Rc::new(Cell::new(1usize));
	let Side = Rc::new(Cell::new(1usize));
	let Time = Rc::new(Cell::new(0usize));
	let Key = format!("video:{}", label(Target));
	let (Check, Keep, Reset) = crate::convert_defaults::prepare(Cx, &Key, &[&Res, &Quality, &Fps, &Side, &Time]);
	let Row = |label: &str, Options: Vec<SharedString>, Selected: &Rc<Cell<usize>>| Choice { label: label.to_string().into(), options: Options, selected: Selected.clone() };
	let mut Choices = Vec::new();
	if matches!(Target, VideoTarget::Mp4H264 | VideoTarget::Mp4Hevc | VideoTarget::Mp4Av1 | VideoTarget::FramePng | VideoTarget::FrameJpeg) {
		let Options = std::iter::once(SharedString::from(t!("Asıl boyut"))).chain(RESOLUTIONS[1..].iter().map(|R| SharedString::from(format!("{R}p")))).collect();
		Choices.push(Row(&t!("Çözünürlük"), Options, &Res));
	}
	if matches!(Target, VideoTarget::Mp4H264 | VideoTarget::Mp4Hevc | VideoTarget::Mp4Av1 | VideoTarget::M4a | VideoTarget::Mp3 | VideoTarget::FrameJpeg) {
		Choices.push(Row(&t!("Kalite"), vec![t!("Düşük").into(), t!("Normal").into(), t!("Yüksek").into()], &Quality));
	}
	if Target == VideoTarget::Gif {
		Choices.push(Row(&t!("Saniyedeki kare"), GIF_FPS.iter().map(|F| SharedString::from(F.to_string())).collect(), &Fps));
		Choices.push(Row(&t!("En uzun kenar"), GIF_SIDES.iter().map(|S| SharedString::from(format!("{S} px"))).collect(), &Side));
	}
	if Target.is_frame() {
		let Options = FRAME_TIMES.iter().map(|S| SharedString::from(if *S == 0.0 { t!("İlk kare").to_string() } else { format!("{S} s") })).collect();
		Choices.push(Row(&t!("Zaman"), Options, &Time));
	}
	let Title = t!("{format} biçimine dönüştür").replace("{format}", &label(Target));
	let Message = format!("{}: {}", t!("Seçili"), crate::i18n::items(Items.len()));
	let Go = Button::new(t!("Dönüştür"), Kind::Primary, move |_, _, Cx| {
		if Keep.get() {
			crate::convert_defaults::save(Cx, &Key, &[&Res, &Quality, &Fps, &Side, &Time]);
		}
		crate::status_center::convert_videos(Cx, Items.clone(), Target, options_from_rows(Res.get(), Quality.get(), Fps.get(), Side.get(), Time.get()));
		Ok(())
	});
	let Cancel = Button::new(t!("İptal"), Kind::Normal, |_, _, _| Ok(()));
	crate::prompt::show_with_checks(Title, Some(Message), Choices, vec![Check], vec![Go, Cancel], Reset, window, Cx);

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_helpers_lines_are_read() {

		assert_eq!(parse_line("P 250\r\n"), Some(Line::Progress(250)));
		assert_eq!(parse_line("P 99999"), Some(Line::Progress(1000)), "never past the end");
		assert_eq!(parse_line("OK\n"), Some(Line::Done));
		assert_eq!(parse_line("E the file is broken"), Some(Line::Failed("the file is broken".into())));
		assert_eq!(parse_line("N no sound"), Some(Line::Note("no sound".into())));
		assert_eq!(parse_line("hello"), None);
		assert_eq!(parse_line("P x"), None);

	}

	#[test]
	fn the_options_rows_stand_for_the_video_options() {

		let Plain = options_from_rows(0, 1, 1, 1, 0);
		assert_eq!(Plain, VideoOptions::default(), "the rows as the dialog opens: what a plain click does");
		let Small = options_from_rows(3, 0, 3, 0, 2);
		assert_eq!((Small.short_side, Small.quality, Small.fps, Small.gif_side, Small.at_secs), (Some(480), VideoQuality::Low, 20, 320, 5.0));
		assert_eq!(options_from_rows(1, 2, 0, 3, 4).short_side, Some(1080));
		assert_eq!(options_from_rows(99, 99, 99, 99, 99), VideoOptions::default(), "rows out of range: the usual");

	}

	#[test]
	fn only_a_selection_of_videos_gets_the_menu() {

		let p = |S: &str| PathBuf::from(S);
		assert!(!targets(&[p("a.mp4"), p("b.MKV")]).is_empty());
		assert!(targets(&[p("a.mp4"), p("notes.txt")]).is_empty());
		assert!(targets(&[]).is_empty());
		assert!(targets(&[p("a.png")]).is_empty());

	}
}
