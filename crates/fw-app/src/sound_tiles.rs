use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::*;
use fw_core::Entry;

use crate::sound_helper::{Answer, Playing, READERS};
use crate::sound_waves::{Kept, Known};
use crate::theme::Palette;

const AGAIN_AFTER: Duration = Duration::from_secs(20);
const TRIES: u8 = 3;

const REST: Duration = Duration::from_millis(140);
const TICK: Duration = Duration::from_millis(33);
const SEEK_EVERY: Duration = Duration::from_millis(80);

const GONE_AFTER: Duration = Duration::from_millis(500);

struct Waiting {
	key: u64,
	path: PathBuf,
	view: EntityId,
}

#[derive(Clone, Copy)]
struct NotRead {
	tries: u8,
	at: Instant,
}

#[derive(Clone, Copy)]
struct Drawn {
	left: f32,
	width: f32,
	at: Instant,
}

struct Hovered {
	path: PathBuf,
	view: EntityId,
	serial: u64,
	player: Option<Playing>,
	drawn: Rc<Cell<Drawn>>,
	rested_at: Option<f32>,
	scrubbing: bool,
	wanted: Option<f32>,
	sought: Instant,
}

#[derive(Default)]
struct State {
	known: Option<Known>,
	loading: bool,
	waiting: Vec<Waiting>,
	asked: HashSet<u64>,
	not_read: HashMap<u64, NotRead>,
	reading: usize,
	hovered: Option<Hovered>,
	serial: u64,
}
impl Global for State {}

pub fn is_sound(E: &Entry) -> bool {
	!E.is_dir()
		&& !E.is_cloud_placeholder()
		&& crate::icons::category(E) == crate::icons::Category::Audio
		&& fw_player::can_open(Path::new(&*E.name))
}

pub fn tile(path: PathBuf, E: &Entry, Side: Pixels, P: &Palette, View: EntityId, Cx: &mut App) -> Option<AnyElement> {

	let wave = wave(&path, E, View, Cx)?;
	let Hovered = Cx.default_global::<State>().hovered.as_ref().filter(|H| H.path == path);
	let Place = Hovered.and_then(Hovered::place);
	let Drawn = Hovered.map(|H| H.drawn.clone());
	let WaveSeconds = wave.seconds;
	let (Base, Played) = (P.text_tertiary, P.accent);
	let Picture = canvas(
		|_, _, _| {},
		move |Bounds, _, Window, _| {
			if let Some(Drawn) = &Drawn {
				Drawn.set(Drawn { left: f32::from(Bounds.origin.x), width: f32::from(Bounds.size.width), at: Instant::now() });
			}
			paint(&wave.peaks, Place, Base, Played, Bounds, Window);
		},
	)
	.size_full();
	let Length = (f32::from(Side) >= 72.0f32).then(|| {
		div()
			.absolute()
			.right(px(6.))
			.bottom(px(3.))
			.text_xs()
			.text_color(P.text_tertiary)
			.child(fw_core::format::duration((WaveSeconds.round() as u64).max(1)))
	});
	Some(
		div()
			.relative()
			.size(Side)
			.flex_shrink_0()
			.rounded(px(6.))
			.bg(P.tile_bg)
			.px(Side * 0.08f32)
			.on_mouse_move(move |Ev: &MouseMoveEvent, _, Cx| pointer_moved(&path, f32::from(Ev.position.x), Cx))
			.child(Picture)
			.children(Length)
			.into_any_element(),
	)

}

fn paint(Peaks: &[u8], Place: Option<f32>, Base: Hsla, Played: Hsla, Bounds: Bounds<Pixels>, Window: &mut Window) {

	let (Width, Height) = (f32::from(Bounds.size.width), f32::from(Bounds.size.height));
	let Bars = ((Width / (2.0f32 + 1.0f32)) as usize).clamp(1, Peaks.len());
	let Pitch = Width / Bars as f32;
	let Middle = f32::from(Bounds.origin.y) + Height / 2.0;
	for (I, Value) in bar_heights(Peaks, Bars).into_iter().enumerate() {
		let Tall = (Value * Height * 0.62f32).max(1.0);
		let Left = f32::from(Bounds.origin.x) + I as f32 * Pitch;
		let Color = if Place.is_some_and(|F| (I as f32 + 0.5) / Bars as f32 <= F) { Played } else { Base };
		Window.paint_quad(fill(Bounds::new(point(px(Left), px(Middle - Tall / 2.0)), size(px(Pitch - 1.0f32), px(Tall))), Color));
	}
	if let Some(F) = Place {
		let Tall = Height * (0.62f32 + 0.14);
		let Left = f32::from(Bounds.origin.x) + F * (Width - 2.0f32);
		Window.paint_quad(fill(Bounds::new(point(px(Left), px(Middle - Tall / 2.0)), size(px(2.0f32), px(Tall))), Played));
	}

}

fn bar_heights(Peaks: &[u8], Bars: usize) -> Vec<f32> {
	(0..Bars)
		.map(|I| {
			let From = I * Peaks.len() / Bars;
			let To = ((I + 1) * Peaks.len() / Bars).max(From + 1).min(Peaks.len());
			f32::from(Peaks[From..To].iter().copied().max().unwrap_or(0)) / 255.0
		})
		.collect()
}

fn wave(path: &Path, E: &Entry, View: EntityId, Cx: &mut App) -> Option<Kept> {

	let Key = crate::sound_waves::key(path, E.size, E.modified_ms);
	let St = Cx.default_global::<State>();
	if let Some(Got) = St.known.as_ref().and_then(|known| known.get(&Key)) {
		return Got.clone();
	}
	if St.not_read.get(&Key).is_some_and(|N| !may_ask_again(*N, Instant::now())) {
		return None;
	}
	if St.asked.insert(Key) {
		St.waiting.push(Waiting { key: Key, path: path.to_path_buf(), view: View });
		if St.waiting.len() > 256usize {
			let Oldest = St.waiting.remove(0);
			St.asked.remove(&Oldest.key);
		}
		if St.known.is_some() {
			read_next(Cx);
		} else {
			load_known(Cx);
		}
	}
	None

}

fn may_ask_again(Last: NotRead, Now: Instant) -> bool {
	Last.tries < TRIES && Now.saturating_duration_since(Last.at) >= AGAIN_AFTER
}

fn load_known(Cx: &mut App) {

	let St = Cx.default_global::<State>();
	if std::mem::replace(&mut St.loading, true) {
		return;
	}
	Cx.spawn(async move |Cx| {
		let known = Cx.background_spawn(async { crate::sound_waves::file().map(|F| crate::sound_waves::load(&F)).unwrap_or_default() }).await;
		Cx.update(|Cx| {
			let St = Cx.default_global::<State>();
			let (kept, Rest): (Vec<_>, Vec<_>) = std::mem::take(&mut St.waiting).into_iter().partition(|W| known.contains_key(&W.key));
			St.waiting = Rest;
			St.known = Some(known);
			let Views: HashSet<EntityId> = kept.iter().map(|W| W.view).collect();
			for View in Views {
				Cx.notify(View);
			}
			read_next(Cx);
		});
	})
	.detach();

}

fn read_next(Cx: &mut App) {
	loop {
		let St = Cx.default_global::<State>();
		if St.reading >= READERS {
			return;
		}
		let Some(Waiting { key: Key, path, view: View }) = St.waiting.pop() else { return };
		St.reading += 1;
		Cx.spawn(async move |Cx| {
			let Got = Cx.background_spawn(async move { read(&path, Key) }).await;
			let _ = Cx.update(|Cx| {
				let St = Cx.default_global::<State>();
				St.reading -= 1;
				St.asked.remove(&Key);
				match Got {
					Answer::NotRead => {
						let Tries = St.not_read.get(&Key).map_or(0, |N| N.tries) + 1;
						St.not_read.insert(Key, NotRead { tries: Tries, at: Instant::now() });
					}
					Answer::Nothing => {
						St.known.get_or_insert_default().insert(Key, None);
					}
					Answer::Wave(Wave) => {
						St.known.get_or_insert_default().insert(Key, Some(Wave));
					}
				}
				Cx.notify(View);
				read_next(Cx);
			});
		})
		.detach();
	}
}

fn read(path: &Path, Key: u64) -> Answer {

	let Got = crate::sound_helper::wave(path);
	let Wave = match &Got {
		Answer::Wave(Wave) => Some(Wave),
		Answer::Nothing if std::fs::File::open(path).is_ok() => None,
		Answer::Nothing | Answer::NotRead => return Answer::NotRead,
	};
	if let Some(Err(E)) = crate::sound_waves::file().map(|F| crate::sound_waves::save(&F, Key, Wave)) {
		log::info!("a waveform was not kept: {E}");
	}
	Got

}

pub fn enter(path: PathBuf, View: EntityId, Cx: &mut App) {

	let St = Cx.default_global::<State>();
	if St.hovered.as_ref().is_some_and(|H| H.path == path) {
		return;
	}
	St.serial += 1;
	let Serial = St.serial;
	let Now = Instant::now();
	St.hovered = Some(Hovered {
		path: path.clone(),
		view: View,
		serial: Serial,
		player: None,
		drawn: Rc::new(Cell::new(Drawn { left: 0.0, width: 0.0, at: Now })),
		rested_at: None,
		scrubbing: false,
		wanted: None,
		sought: Now,
	});
	Cx.notify(View);
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(REST).await;
		if !Cx.update(|Cx| is_current(Serial, Cx)) {
			return;
		}
		let Opened = Cx.background_spawn(async move { open_player(&path) }).await;
		let Started = Cx.update(|Cx| {
			let Some(H) = current(Serial, Cx) else { return false };
			H.player = Opened;
			H.drawn.set(Drawn { at: Instant::now(), ..H.drawn.get() });
			Cx.notify(View);
			true
		});
		if !Started {
			return;
		}
		loop {
			Cx.background_executor().timer(TICK).await;
			if !Cx.update(|Cx| tick(Serial, Cx)) {
				return;
			}
		}
	})
	.detach();

}

pub fn leave(path: &Path, Cx: &mut App) {
	if Cx.default_global::<State>().hovered.as_ref().is_some_and(|H| H.path == path) {
		stop(Cx);
	}
}

pub fn stop(Cx: &mut App) {
	if let Some(H) = Cx.default_global::<State>().hovered.take() {
		Cx.notify(H.view);
	}
}

fn is_current(Serial: u64, Cx: &mut App) -> bool {
	current(Serial, Cx).is_some()
}

fn current(Serial: u64, Cx: &mut App) -> Option<&mut Hovered> {
	Cx.default_global::<State>().hovered.as_mut().filter(|H| H.serial == Serial)
}

fn tick(Serial: u64, Cx: &mut App) -> bool {

	let Some(H) = current(Serial, Cx) else { return false };
	if H.drawn.get().at.elapsed() > GONE_AFTER {
		stop(Cx);
		return false;
	}
	H.send_wanted();
	let View = H.view;
	Cx.notify(View);
	true

}

fn pointer_moved(path: &Path, X: f32, Cx: &mut App) {

	let Some(H) = Cx.default_global::<State>().hovered.as_mut().filter(|H| H.path == path) else { return };
	if H.player.is_none() {
		H.rested_at = Some(X);
		return;
	}
	let From = *H.rested_at.get_or_insert(X);
	if (X - From).abs() > 6.0f32 {
		H.scrubbing = true;
	}
	if H.scrubbing {
		H.wanted = place_at(X, H.drawn.get());
	}

}

fn place_at(X: f32, Drawn: Drawn) -> Option<f32> {
	(Drawn.width > 0.0).then(|| ((X - Drawn.left) / Drawn.width).clamp(0.0, 1.0))
}

impl Hovered {
	fn place(&self) -> Option<f32> {

		if self.wanted.is_some() {
			return self.wanted;
		}
		self.player.as_ref()?.place()

	}

	fn send_wanted(&mut self) {

		if self.sought.elapsed() < SEEK_EVERY {
			return;
		}
		let Some(Player) = self.player.as_ref() else { return };
		let Some(Place) = self.wanted.take() else { return };
		self.sought = Instant::now();
		Player.seek(Place);

	}
}

fn open_player(path: &Path) -> Option<Playing> {
	crate::sound_helper::play(path.to_path_buf(), crate::look::config::LookSettings::load().look_volume)
}

#[cfg(test)]
mod tests {
	use super::{AGAIN_AFTER, Drawn, NotRead, TRIES, bar_heights, may_ask_again, place_at};
	use std::time::Instant;

	#[test]
	fn a_sound_that_could_not_be_read_is_asked_for_again_a_few_times() {

		let At = Instant::now();
		assert!(!may_ask_again(NotRead { tries: 1, at: At }, At), "not with the next drawing");
		assert!(may_ask_again(NotRead { tries: 1, at: At }, At + AGAIN_AFTER));
		assert!(!may_ask_again(NotRead { tries: TRIES, at: At }, At + AGAIN_AFTER * 10));

	}

	#[test]
	fn a_bar_is_the_loudest_of_its_values() {

		assert_eq!(bar_heights(&[0, 255, 51, 102], 2), vec![1.0, 0.4]);
		assert_eq!(bar_heights(&[0, 255, 51], 3), vec![0.0, 1.0, 0.2]);
		assert_eq!(bar_heights(&[128; 150], 28).len(), 28);

	}

	#[test]
	fn the_pointer_gives_a_place_inside_the_sound() {

		let Drawn = Drawn { left: 100.0, width: 200.0, at: Instant::now() };
		assert_eq!(place_at(150.0, Drawn), Some(0.25));
		assert_eq!(place_at(20.0, Drawn), Some(0.0));
		assert_eq!(place_at(900.0, Drawn), Some(1.0));
		assert_eq!(place_at(150.0, Drawn { width: 0.0, ..Drawn }), None, "not drawn yet");

	}
}
