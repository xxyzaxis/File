use gpui::*;

use crate::t;

pub fn pick(Window: &mut Window, Cx: &mut App) {

	let _ = Window;
	let (Send, Receive) = futures::channel::oneshot::channel();
	let (Title, Files) = (t!("Simge seçin"), t!("Simge dosyaları"));
	fw_win::sta::run(move |Owner| {
		let _ = Send.send(fw_win::dialogs::pick(Owner, Title, fw_win::dialogs::Pick::File { filters: &[(Files, "*.ico;*.exe;*.dll")] }));
	});
	Cx.spawn(async move |Cx| {
		if let Ok(Some(Path)) = Receive.await {
			let _ = Cx.update(|Cx| set(Some(Path.to_string_lossy().into_owned()), Cx));
		}
	})
	.detach();

}

pub fn set(Icon: Option<String>, Cx: &mut App) {

	let Wanted = Icon.clone();
	crate::settings::update(Cx, move |S| S.app_icon = Wanted);
	write(Icon);

}

pub fn reapply(Icon: Option<String>) {
	if Icon.is_some() {
		write(Icon);
	}
}

pub fn on_window_opened(Cx: &App) {

	static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
	let Some(Icon) = Cx.global::<crate::settings::Settings>().app_icon.clone() else { return };
	if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
		return;
	}
	std::thread::spawn(move || {
		let W = fw_win::app_icon::apply_to_windows(Some(&Icon));
		log::info!("app icon: {W} window(s) got it as one opened");
	});

}

fn write(Icon: Option<String>) {
	std::thread::spawn(move || {
		fw_win::shell::ensure_com();
		let N = fw_win::app_icon::apply(Icon.as_deref());
		if N > 0 {
			log::info!("app icon: {N} shortcut(s) changed");
		}
		let W = fw_win::app_icon::apply_to_windows(Icon.as_deref());
		log::info!("app icon: {W} window(s) got it");
	});
}
