use std::io::Write;
use std::path::Path;

use fw_convert::VideoJob;

pub const ARG: &str = "--convert-video-helper";

pub fn is_arg(First: Option<&str>) -> bool {
	First == Some(ARG)
}

struct Lines {
	last: i32,
}

impl Lines {
	fn say(&self, Line: &str) {

		let mut Out = std::io::stdout().lock();
		let _ = writeln!(Out, "{}", Line.replace(['\r', '\n'], " "));
		let _ = Out.flush();

	}
}

impl fw_win::convert_video::Reporter for Lines {
	fn progress(&mut self, Done: f64) -> bool {

		let Permille = (Done * 1000.0) as i32;
		if Permille != self.last {
			self.last = Permille;
			self.say(&format!("P {Permille}"));
		}
		true

	}

	fn note(&mut self, What: &str) {
		self.say(&format!("N {What}"));
	}
}

fn allowed(Job: &VideoJob) -> bool {

	let Plain = |p: &Path| p.is_absolute() && !p.to_string_lossy().starts_with(r"\\.\") && !p.to_string_lossy().starts_with(r"\\?\GLOBALROOT");
	Job.source != Job.dest
		&& Plain(&Job.source)
		&& Plain(&Job.dest)
		&& std::fs::metadata(&Job.source).is_ok_and(|M| M.is_file())
		&& fw_convert::is_video(&fw_convert::ext_of(&Job.source))
		&& fw_convert::ext_of(&Job.dest) == Job.target.ext()
		&& std::fs::metadata(&Job.dest).is_ok_and(|M| M.is_file())

}

pub fn run(Args: &[String]) -> i32 {

	let mut Lines = Lines { last: -1 };
	let Some(Job) = VideoJob::from_args(Args).filter(allowed) else {
		Lines.say("E the converter was not asked for a video it takes");
		return 2;
	};
	lower_priority();
	match fw_win::convert_video::run(&Job, &mut Lines) {
		Ok(()) => {
			Lines.say("OK");
			0
		}
		Err(E) => {
			Lines.say(&format!("E {E:#}"));
			1
		}
	}

}

fn lower_priority() {

	use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass};
	unsafe {
		let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_convert::{VideoOptions, VideoTarget};

	#[test]
	fn the_helper_does_only_what_it_was_made_for() {

		let Dir = std::env::temp_dir().join(format!("fw-convert-video-helper-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let (Src, Dst) = (Dir.join("a.mkv"), Dir.join("a.mp4"));
		std::fs::write(&Src, b"x").unwrap();
		std::fs::write(&Dst, b"").unwrap();
		let Job = |S: &Path, D: &Path, T| VideoJob { source: S.into(), dest: D.into(), target: T, options: VideoOptions::default() };
		assert!(allowed(&Job(&Src, &Dst, VideoTarget::Mp4H264)));
		assert!(!allowed(&Job(&Src, &Dst, VideoTarget::Mp3)), "the new file is not of the target's kind");
		assert!(!allowed(&Job(Path::new("a.mkv"), &Dst, VideoTarget::Mp4H264)), "not a full path");
		assert!(!allowed(&Job(&Dir.join("missing.mkv"), &Dst, VideoTarget::Mp4H264)));
		let Text = Dir.join("a.txt");
		std::fs::write(&Text, b"x").unwrap();
		assert!(!allowed(&Job(&Text, &Dst, VideoTarget::Mp4H264)), "a source that is no video file");
		assert!(!allowed(&Job(&Dst, &Dst, VideoTarget::Mp4H264)), "onto itself");
		std::fs::remove_file(&Dst).unwrap();
		assert!(!allowed(&Job(&Src, &Dst, VideoTarget::Mp4H264)), "the new file must have been made by the caller");
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
