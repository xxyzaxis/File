use std::sync::atomic::{AtomicU8, Ordering};

static WANTED: AtomicU8 = AtomicU8::new(0);
static GIVEN: AtomicU8 = AtomicU8::new(u8::MAX);

pub fn set_wanted(Dark: Option<bool>) {
	WANTED.store(
		match Dark {
			None => 0,
			Some(false) => 1,
			Some(true) => 2,
		},
		Ordering::Relaxed,
	);
}

fn mode_for(Wanted: u8, SystemDark: bool) -> u8 {

	let Dark = match Wanted {
		1 => false,
		2 => true,
		_ => SystemDark,
	};
	if Dark { 2u8 } else { 3u8 }

}

pub fn apply() {

	let Mode = mode_for(WANTED.load(Ordering::Relaxed), crate::accent::apps_use_dark());
	if GIVEN.swap(Mode, Ordering::Relaxed) == Mode || crate::osver::build() < 18362 {
		return;
	}
	unsafe {
		use windows::Win32::System::LibraryLoader::GetProcAddress;
		use windows::core::{PCSTR, w};
		let Ok(Ux) = crate::load_system_dll(w!("uxtheme.dll")) else { return };
		let Set = GetProcAddress(Ux, PCSTR(135usize as *const u8));
		let Flush = GetProcAddress(Ux, PCSTR(136usize as *const u8));
		if let (Some(Set), Some(Flush)) = (Set, Flush) {
			let Set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(Set);
			let Flush: unsafe extern "system" fn() = std::mem::transmute(Flush);
			Set(i32::from(Mode));
			Flush();
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_menus_follow_the_apps_theme_and_the_system_only_when_asked() {

		assert_eq!(mode_for(2, false), 2u8);
		assert_eq!(mode_for(1, true), 3u8);
		assert_eq!(mode_for(0, true), 2u8);
		assert_eq!(mode_for(0, false), 3u8);

	}
}
