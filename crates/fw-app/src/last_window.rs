use gpui::App;

pub(crate) fn start_gpu_log() {

	if std::env::var_os("FOLDWICK_GPU_LOG").is_none() {
		return;
	}
	let _ = std::thread::Builder::new().name("gpu-log".into()).spawn(|| {
		let Started = std::time::Instant::now();
		loop {
			log_gpu(&format!("gpu: +{}s", Started.elapsed().as_secs()));
			std::thread::sleep(std::time::Duration::from_secs(5));
		}
	});

}

fn log_gpu(When: &str) {

	if std::env::var_os("FOLDWICK_GPU_LOG").is_none() {
		return;
	}
	match fw_win::memory::gpu_memory() {
		Some(G) => log::info!("{When}: dedicated {} MB, shared {} MB", mb(G.dedicated), mb(G.shared)),
		None => log::info!("{When}: DXGI would not say"),
	}

}

fn mb(Bytes: u64) -> u64 {
	Bytes / (1024 * 1024)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
	Nothing,
	StayInBackground,
	Quit,
}

pub(crate) fn next(MainWindowOpen: bool, DesktopPreviewOpen: bool, RunInBackground: bool, Quitting: bool, SwitcherPreview: bool) -> Next {
	if MainWindowOpen || DesktopPreviewOpen {
		Next::Nothing
	} else if RunInBackground && !Quitting && !SwitcherPreview {
		Next::StayInBackground
	} else {
		Next::Quit
	}
}

pub(crate) fn settle(Cx: &mut App, SwitcherPreview: bool) {

	#[cfg(target_os = "linux")]
	let Properties = crate::properties_view::window_open(Cx);
	#[cfg(not(target_os = "linux"))]
	let Properties = false;
	let Own = crate::quick_search::window_open(Cx) || crate::snip::going_on(Cx) || Properties;
	let Main = crate::workspace::any_main_window(Cx) || (!crate::background::quitting() && Own);
	let Desktop = crate::shell::desktop::window_open(Cx);
	let Background = Cx.global::<crate::settings::Settings>().run_in_background;
	let What = next(Main, Desktop, Background, crate::background::quitting(), SwitcherPreview || crate::background::one_shot());
	if What == Next::Nothing {
		return;
	}
	if let Some(Took) = crate::workspace::close_took().filter(|T| T.as_millis() >= 300) {
		log::warn!("close: the last window was gone {} ms after it was asked to close", Took.as_millis());
	}
	crate::hover_tip::shutdown(Cx);
	for W in Cx.windows() {
		let _ = W.update(Cx, |_, Window, _| Window.remove_window());
	}
	match What {
		Next::StayInBackground => {
			log_gpu("gpu: last window closed, staying in the tray");
			crate::activate_main_services(Cx);
			let S = Cx.global::<crate::settings::Settings>().clone();
			std::thread::spawn(move || S.save());
			Cx.spawn(async move |Cx| {
				Cx.background_executor().timer(std::time::Duration::from_secs(20)).await;
				let StillIdle = Cx.update(|Cx| !crate::workspace::any_main_window(Cx) && !crate::shell::desktop::window_open(Cx));
				if StillIdle {
					log_gpu("gpu: 20 s in the tray, before the working set trim");
					Cx.background_executor().spawn(async { fw_win::memory::trim_working_set() }).await;
					log_gpu("gpu: 20 s in the tray, after the working set trim");
				}
			})
			.detach();
		}
		_ => crate::quit_when_idle(Cx),
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn gpu_bytes_read_as_whole_megabytes() {

		assert_eq!(mb(0), 0);
		assert_eq!(mb(590 * 1024 * 1024 + 999), 590);

	}

	#[test]
	fn an_open_window_keeps_the_app_whatever_else_is_set() {
		for Background in [false, true] {
			for Quitting in [false, true] {
				assert_eq!(next(true, false, Background, Quitting, false), Next::Nothing);
				assert_eq!(next(false, true, Background, Quitting, false), Next::Nothing);
			}
		}
	}

	#[test]
	fn no_window_ends_the_app_unless_it_is_to_stay_in_the_notification_area() {

		assert_eq!(next(false, false, false, false, false), Next::Quit);
		assert_eq!(next(false, false, true, false, false), Next::StayInBackground);
		assert_eq!(next(false, false, true, true, false), Next::Quit);
		assert_eq!(next(false, false, true, false, true), Next::Quit);

	}
}
