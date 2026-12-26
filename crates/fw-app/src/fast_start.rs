use std::path::PathBuf;

fn wanted(LastDeviceMs: Option<u32>) -> bool {
	LastDeviceMs.is_some_and(|Ms| Ms >= 60u32)
}

fn parse(Text: &str) -> Option<u32> {
	Text.trim().parse::<u32>().ok().filter(|Ms| (1..=60_000).contains(Ms))
}

fn worth_writing(Remembered: Option<u32>, Now: u32) -> bool {
	Remembered.is_none_or(|Old| Now.abs_diff(Old) * 5 > Old.max(1))
}

fn file() -> Option<PathBuf> {
	Some(crate::settings::local_data_dir()?.join("gpu-device-ms"))
}

fn remembered() -> Option<u32> {
	parse(&std::fs::read_to_string(file()?).ok()?)
}

pub fn before_app(MainWindow: bool) {

	let Asked = match std::env::var("FOLDWICK_FAST_START").ok().as_deref().map(str::trim) {
		Some("1") => true,
		Some("0") => false,
		_ => MainWindow && wanted(remembered()),
	};
	gpui_platform_windows::hybrid::set_fast_start(Asked);

}

pub fn remember(Cx: &mut gpui::App) {
	Cx.spawn(async move |Cx| {
		for Wait in [std::time::Duration::ZERO, std::time::Duration::from_secs(5)] {
			if !Wait.is_zero() {
				Cx.background_executor().timer(Wait).await;
			}
			let Some(Now) = gpui_platform_windows::hybrid::gpu_device_ms() else { continue };
			Cx.background_executor()
				.spawn(async move {
					if worth_writing(remembered(), Now)
						&& let Some(Path) = file()
					{
						if let Some(Dir) = Path.parent() {
							let _ = std::fs::create_dir_all(Dir);
						}
						let _ = std::fs::write(Path, Now.to_string());
					}
				})
				.await;
		}
	})
	.detach();
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_fast_start_is_asked_for_where_the_device_is_slow_to_make() {

		assert!(!wanted(None), "a machine's first start: nothing is known, it opens on the card");
		assert!(!wanted(Some(8)) && !wanted(Some(59)), "a device made in a few ms is waited for");
		assert!(wanted(Some(60)) && wanted(Some(110)) && wanted(Some(400)));

	}

	#[test]
	fn the_file_is_a_number_of_milliseconds_or_nothing() {

		assert_eq!((parse("110"), parse(" 7\r\n"), parse("60000")), (Some(110), Some(7), Some(60_000)));
		for Bad in ["", "0", "abc", "-5", "110 ms", "60001", "1e3"] {
			assert_eq!(parse(Bad), None, "{Bad:?}");
		}

	}

	#[test]
	fn a_measurement_is_written_when_there_was_none_or_it_is_another_one() {

		assert!(worth_writing(None, 110));
		assert!(!worth_writing(Some(110), 110) && !worth_writing(Some(110), 118) && !worth_writing(Some(110), 95));
		assert!(worth_writing(Some(110), 140) && worth_writing(Some(110), 40) && worth_writing(Some(8), 110));
		assert!(!worth_writing(Some(5), 5) && worth_writing(Some(5), 7));

	}
}
