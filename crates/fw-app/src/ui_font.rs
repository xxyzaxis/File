use std::sync::atomic::{AtomicBool, Ordering};

use gpui::App;

pub const INAL_SANS: &str = "Inal Sans";

static FONTS: &[&[u8]] = &[
	include_bytes!("../assets/fonts/InalSans-Regular.ttf"),
	include_bytes!("../assets/fonts/InalSans-Medium.ttf"),
	include_bytes!("../assets/fonts/InalSans-SemiBold.ttf"),
	include_bytes!("../assets/fonts/InalSans-Bold.ttf"),
];

static REGISTERED: AtomicBool = AtomicBool::new(false);

pub fn register(Cx: &App) {

	if REGISTERED.swap(true, Ordering::Relaxed) {
		return;
	}
	let Fonts = FONTS.iter().map(|F| std::borrow::Cow::Borrowed(*F)).collect();
	if let Err(E) = Cx.text_system().add_fonts(Fonts) {
		log::warn!("could not load the built-in font Inal Sans: {E:#}");
		REGISTERED.store(false, Ordering::Relaxed);
	}

}

pub fn prepare(Family: &str, Cx: &App) {
	if Family.trim().eq_ignore_ascii_case(INAL_SANS) {
		register(Cx);
	}
}
