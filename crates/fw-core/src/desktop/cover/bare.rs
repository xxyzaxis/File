use std::path::{Path, PathBuf};

use super::Hwnd;
use super::zorder::{self, Desktop, HWND_BOTTOM};
use crate::desktop::geom::Rgb;
use crate::desktop::placement::Position;
use crate::desktop::wallpaper::{BackgroundKind, Wallpaper};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
	Beside,
	Bare,
}

pub fn state_of(ShellWindow: Option<Hwnd>) -> State {
	if ShellWindow.is_some() { State::Beside } else { State::Bare }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
	AboveDesktop,
	Bottom,
}

pub fn place_for(State: State) -> Place {
	match State {
		State::Beside => Place::AboveDesktop,
		State::Bare => Place::Bottom,
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
	Nothing,
	PlaceAgain,
}

pub fn fix_after(Before: State, Now: State, InPlace: bool) -> Fix {
	if Before != Now || !InPlace { Fix::PlaceAgain } else { Fix::Nothing }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
	ComThenRegistry,
	RegistryOnly,
}

pub fn route_for(State: State) -> Route {
	match State {
		State::Beside => Route::ComThenRegistry,
		State::Bare => Route::RegistryOnly,
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backdrop {
	Picture { path: PathBuf, position: Position },
	Colour(Rgb),
}

pub fn backdrop_for(Wp: &Wallpaper, Index: usize, Readable: &dyn Fn(&Path) -> bool) -> Backdrop {

	let Picture = Wp.pictures_with(Readable).into_iter().nth(Index).flatten();
	match Picture {
		Some(path) if Wp.kind != BackgroundKind::SolidColor && Readable(&path) => Backdrop::Picture { path, position: Wp.position },
		_ => Backdrop::Colour(Wp.background),
	}

}

pub fn agrees_with_zorder(State: State) -> bool {

	let desktop = match State {
		State::Beside => Desktop { window: Some(7), above: None },
		State::Bare => Desktop { window: None, above: None },
	};
	let T = zorder::target(100, false, &desktop, false);
	match place_for(State) {
		Place::Bottom => T == Some(HWND_BOTTOM),
		Place::AboveDesktop => T == Some(zorder::HWND_TOP),
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::desktop::geom::Rect;
	use crate::desktop::wallpaper::{MonitorWallpaper, Source};

	fn wp(Kind: BackgroundKind, Pictures: &[Option<&str>]) -> Wallpaper {
		Wallpaper {
			source: Source::Registry,
			monitors: Pictures
				.iter()
				.enumerate()
				.map(|(I, P)| MonitorWallpaper { device: format!("M{I}"), rect: Rect::new(I as i32 * 1920, 0, I as i32 * 1920 + 1920, 1080), picture: P.map(PathBuf::from) })
				.collect(),
			position: Position::Fit,
			position_assumed: false,
			background: Rgb(10, 20, 30),
			kind: Kind,
			slideshow: None,
			per_desktop: Vec::new(),
		}
	}

	#[test]
	fn a_shell_window_means_beside_and_none_means_bare() {

		assert_eq!(state_of(Some(0x1234)), State::Beside);
		assert_eq!(state_of(None), State::Bare);

	}

	#[test]
	fn the_windows_go_above_the_desktop_when_there_is_one_and_to_the_bottom_when_there_is_not() {

		assert_eq!(place_for(State::Beside), Place::AboveDesktop);
		assert_eq!(place_for(State::Bare), Place::Bottom);
		assert!(agrees_with_zorder(State::Beside));
		assert!(agrees_with_zorder(State::Bare));

	}

	#[test]
	fn explorers_desktop_coming_or_going_places_the_windows_again_at_once() {

		assert_eq!(fix_after(State::Beside, State::Bare, true), Fix::PlaceAgain, "Explorer left: down to the bottom");
		assert_eq!(fix_after(State::Bare, State::Beside, true), Fix::PlaceAgain, "Explorer is back: up from under its desktop");
		assert_eq!(fix_after(State::Bare, State::Bare, true), Fix::Nothing);
		assert_eq!(fix_after(State::Beside, State::Beside, true), Fix::Nothing);
		assert_eq!(fix_after(State::Bare, State::Bare, false), Fix::PlaceAgain, "the order was disturbed: put back");

	}

	#[test]
	fn a_bare_desktop_reads_the_wallpaper_from_the_registry_alone() {

		assert_eq!(route_for(State::Bare), Route::RegistryOnly);
		assert_eq!(route_for(State::Beside), Route::ComThenRegistry);

	}

	#[test]
	fn a_picture_with_its_fit_mode_is_drawn_when_it_can_be_read() {

		let W = wp(BackgroundKind::Picture, &[Some(r"D:\a.jpg"), Some(r"D:\b.jpg")]);
		assert_eq!(backdrop_for(&W, 0, &|_| true), Backdrop::Picture { path: PathBuf::from(r"D:\a.jpg"), position: Position::Fit });
		assert_eq!(backdrop_for(&W, 1, &|_| true), Backdrop::Picture { path: PathBuf::from(r"D:\b.jpg"), position: Position::Fit });
		let mut Filled = W.clone();
		Filled.position = Position::Fill;
		assert!(matches!(backdrop_for(&Filled, 0, &|_| true), Backdrop::Picture { position: Position::Fill, .. }));

	}

	#[test]
	fn the_colour_is_drawn_for_a_solid_background_no_picture_or_a_picture_that_cannot_be_read() {

		let Solid = wp(BackgroundKind::SolidColor, &[Some(r"D:\a.jpg")]);
		assert_eq!(backdrop_for(&Solid, 0, &|_| true), Backdrop::Colour(Rgb(10, 20, 30)), "a solid background ignores a picture left in the setting");
		let none = wp(BackgroundKind::Picture, &[None]);
		assert_eq!(backdrop_for(&none, 0, &|_| true), Backdrop::Colour(Rgb(10, 20, 30)));
		let Gone = wp(BackgroundKind::Picture, &[Some(r"D:\gone.jpg")]);
		assert_eq!(backdrop_for(&Gone, 0, &|_| false), Backdrop::Colour(Rgb(10, 20, 30)), "never a black window");
		assert_eq!(backdrop_for(&Gone, 5, &|_| true), Backdrop::Colour(Rgb(10, 20, 30)));

	}

	#[test]
	fn a_slideshow_or_spotlight_shows_the_picture_windows_reports() {
		for Kind in [BackgroundKind::Slideshow, BackgroundKind::Spotlight] {
			let W = wp(Kind, &[Some(r"C:\Users\x\Wallpaper.jpg")]);
			assert!(matches!(backdrop_for(&W, 0, &|_| true), Backdrop::Picture { .. }), "{Kind:?}");
		}
	}
}
