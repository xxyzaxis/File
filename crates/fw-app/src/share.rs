use std::path::PathBuf;

use gpui::App;

use crate::t;

pub fn open(Hwnd: isize, Paths: Vec<PathBuf>, Cx: &mut App) {

	if Paths.is_empty() || Hwnd == 0 {
		return;
	}
	let Title = match Paths.as_slice() {
		[One] => One.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default(),
		Many => format!("{} {}", Many.len(), t!("öğe")),
	};
	let Ready = Cx.background_executor().spawn(async move { fw_win::share::prepare(&Paths) });
	Cx.spawn(async move |_| match Ready.await {
		Ok(Items) => {
			if let Err(E) = fw_win::share::show(Hwnd, Items, &Title) {
				log::warn!("share: {E:#}");
			}
		}
		Err(E) => log::warn!("share: {E:#}"),
	})
	.detach();

}
