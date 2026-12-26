use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use gpui::RenderImage;
use fw_win::dock::IconSource;

pub const MAX_TRIES: u8 = 4;
pub const RETRY_AFTER: Duration = Duration::from_secs(6);

enum State {
	Loading { tries: u8 },
	Ready(Arc<RenderImage>),
	Stale(Arc<RenderImage>),
	Refreshing { img: Arc<RenderImage>, tries: u8 },
	RefreshFailed { img: Arc<RenderImage>, tries: u8, at: Instant },
	Missing { tries: u8, at: Instant },
}

impl State {
	fn into_image(self) -> Option<Arc<RenderImage>> {
		match self {
			State::Ready(Img) | State::Stale(Img) | State::Refreshing { img: Img, .. } | State::RefreshFailed { img: Img, .. } => Some(Img),
			State::Loading { .. } | State::Missing { .. } => None,
		}
	}
}

#[derive(Default)]
pub struct IconCache {
	map: HashMap<String, State>,
}

impl IconCache {
	pub fn get(&self, Key: &str) -> Option<Arc<RenderImage>> {
		match self.map.get(Key) {
			Some(State::Ready(Img) | State::Stale(Img) | State::Refreshing { img: Img, .. } | State::RefreshFailed { img: Img, .. }) => Some(Img.clone()),
			_ => None,
		}
	}

	pub fn start_loading(&mut self, Key: &str, Now: Instant) -> bool {

		match self.map.get(Key) {
			Some(State::Stale(Img)) => {
				let Img = Img.clone();
				self.map.insert(Key.to_string(), State::Refreshing { img: Img, tries: 1 });
				return true;
			}
			Some(State::RefreshFailed { img: Img, tries: Tries, at: At }) => {
				if *Tries >= MAX_TRIES || Now.saturating_duration_since(*At) < RETRY_AFTER {
					return false;
				}
				let (Img, Tries) = (Img.clone(), *Tries + 1);
				self.map.insert(Key.to_string(), State::Refreshing { img: Img, tries: Tries });
				return true;
			}
			_ => {}
		}
		let Tries = match self.map.get(Key) {
			None => 0,
			Some(State::Missing { tries: Tries, at: At }) if *Tries < MAX_TRIES && Now.saturating_duration_since(*At) >= RETRY_AFTER => *Tries,
			Some(_) => return false,
		};
		self.map.insert(Key.to_string(), State::Loading { tries: Tries + 1 });
		true

	}

	pub fn finish(&mut self, Key: &str, Image: Option<Arc<RenderImage>>, Now: Instant) -> bool {
		match Image {
			Some(Img) => {
				self.map.insert(Key.to_string(), State::Ready(Img));
				false
			}
			None if matches!(self.map.get(Key), Some(State::Refreshing { .. })) => {
				let Some(State::Refreshing { img: Img, tries: Tries }) = self.map.remove(Key) else { return false };
				if Tries < MAX_TRIES {
					self.map.insert(Key.to_string(), State::RefreshFailed { img: Img, tries: Tries, at: Now });
					true
				} else {
					self.map.insert(Key.to_string(), State::Ready(Img));
					false
				}
			}
			None => {
				let Tries = match self.map.get(Key) {
					Some(State::Loading { tries: Tries }) => *Tries,
					_ => 1,
				};
				self.map.insert(Key.to_string(), State::Missing { tries: Tries, at: Now });
				Tries < MAX_TRIES
			}
		}
	}

	#[must_use]
	pub fn clear_returning(&mut self) -> Vec<Arc<RenderImage>> {
		self.map.drain().filter_map(|(_, State)| State.into_image()).collect()
	}

	pub fn mark_stale(&mut self) {

		let Old = std::mem::take(&mut self.map);
		for (Key, State) in Old {
			if let State::Ready(Img) | State::Stale(Img) | State::Refreshing { img: Img, .. } | State::RefreshFailed { img: Img, .. } = State {
				self.map.insert(Key, State::Stale(Img));
			}
		}

	}

	pub fn mark_stale_key(&mut self, Key: &str) -> bool {
		match self.map.remove(Key) {
			Some(State::Ready(Img) | State::Stale(Img) | State::Refreshing { img: Img, .. } | State::RefreshFailed { img: Img, .. }) => {
				self.map.insert(Key.to_string(), State::Stale(Img));
				true
			}
			Some(State::Missing { .. }) => true,
			Some(Other) => {
				self.map.insert(Key.to_string(), Other);
				false
			}
			None => false,
		}
	}

	pub fn retain(&mut self, Keep: impl Fn(&str) -> bool) {
		self.map.retain(|K, _| Keep(K));
	}

	#[must_use]
	pub fn retain_returning(&mut self, Keep: impl Fn(&str) -> bool) -> Vec<Arc<RenderImage>> {

		let mut Evicted = Vec::new();
		let Old = std::mem::take(&mut self.map);
		for (Key, State) in Old {
			if Keep(&Key) {
				self.map.insert(Key, State);
			} else if let Some(Img) = State.into_image() {
				Evicted.push(Img);
			}
		}
		Evicted

	}

	#[must_use]
	pub fn prune_returning(&mut self, Limit: usize, Keep: impl Fn(&str) -> bool) -> Vec<Arc<RenderImage>> {

		let mut Evicted = self.retain_returning(Keep);
		if self.map.len() > Limit {
			let mut DropKeys: Vec<String> = self.map.keys().cloned().collect();
			DropKeys.sort();
			let Excess = self.map.len() - Limit;
			for Key in DropKeys.into_iter().take(Excess) {
				if let Some(Img) = self.map.remove(&Key).and_then(State::into_image) {
					Evicted.push(Img);
				}
			}
		}
		Evicted

	}

	pub fn len(&self) -> usize {
		self.map.len()
	}
}

pub fn load_bgra(Srcs: &[IconSource], Px: u32) -> Option<fw_win::thumbs::Bgra> {
	match fw_win::dock::iconload::load_one(Srcs, Px) {
		Ok(Bgra) => Some(Bgra),
		Err(E) => {
			log::debug!("dock icon {:?}: {E:#}", Srcs.first());
			None
		}
	}
}

pub fn load_levels(Srcs: &[IconSource], Sizes: &[u32]) -> Option<Vec<fw_win::thumbs::Bgra>> {
	match fw_win::dock::iconload::load_levels(Srcs, Sizes) {
		Ok(Got) => Some(Got.levels),
		Err(E) => {
			log::debug!("dock icon {:?}: {E:#}", Srcs.first());
			None
		}
	}
}

pub type SharedLoad = OnceLock<Option<Vec<fw_win::thumbs::Bgra>>>;

pub const SHARE_LINGER: Duration = Duration::from_millis(400);

static LOADS: Mutex<Vec<((String, Vec<u32>), Weak<SharedLoad>)>> = Mutex::new(Vec::new());

pub fn load_levels_shared(Key: &str, Srcs: &[IconSource], Sizes: &[u32], Shared: bool) -> (Option<Vec<fw_win::thumbs::Bgra>>, Option<Arc<SharedLoad>>) {

	if !Shared {
		return (load_levels(Srcs, Sizes), None);
	}
	let Load = {
		let mut Loads = LOADS.lock().unwrap_or_else(|P| P.into_inner());
		Loads.retain(|(_, W)| W.strong_count() > 0);
		match Loads.iter().find(|((K, S), _)| K == Key && S == Sizes).and_then(|(_, W)| W.upgrade()) {
			Some(Load) => Load,
			None => {
				let Load = Arc::new(SharedLoad::new());
				Loads.push(((Key.to_string(), Sizes.to_vec()), Arc::downgrade(&Load)));
				Load
			}
		}
	};
	let Got = Load.get_or_init(|| load_levels(Srcs, Sizes)).clone();
	(Got, Some(Load))

}

pub fn forget_shared(Key: &str) {
	LOADS.lock().unwrap_or_else(|P| P.into_inner()).retain(|((K, _), W)| K != Key && W.strong_count() > 0);
}

pub fn to_levels(Bgra: Vec<fw_win::thumbs::Bgra>) -> Option<super::icon_levels::Levels> {

	let Sizes: Vec<u32> = Bgra.iter().map(|B| B.width).collect();
	let Images: Vec<Arc<RenderImage>> = Bgra.into_iter().filter_map(to_image).collect();
	super::icon_levels::Levels::new(Sizes, Images)

}

pub fn to_image(Bgra: fw_win::thumbs::Bgra) -> Option<Arc<RenderImage>> {

	let Buf = image::RgbaImage::from_raw(Bgra.width, Bgra.height, Bgra.data)?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn docks_that_ask_for_the_same_icon_at_the_same_sizes_share_one_load_while_one_holds_it() {

		let (A, LoadA) = load_levels_shared("test-share-1", &[], &[44, 66], true);
		let (B, LoadB) = load_levels_shared("test-share-1", &[], &[44, 66], true);
		assert!(A.is_none() && B.is_none());
		let (LoadA, LoadB) = (LoadA.expect("held"), LoadB.expect("held"));
		assert!(Arc::ptr_eq(&LoadA, &LoadB), "the second dock took the first one's load");
		let (_, OtherSizes) = load_levels_shared("test-share-1", &[], &[44, 88], true);
		let (_, OtherIcon) = load_levels_shared("test-share-2", &[], &[44, 66], true);
		assert!(!Arc::ptr_eq(&LoadA, &OtherSizes.as_ref().expect("held").clone()));
		assert!(!Arc::ptr_eq(&LoadA, &OtherIcon.as_ref().expect("held").clone()));
		let (_, Alone) = load_levels_shared("test-share-1", &[], &[44, 66], false);
		assert!(Alone.is_none());
		drop((LoadA, LoadB, OtherSizes, OtherIcon));
		let _ = load_levels_shared("test-share-3", &[], &[44], true);
		let Left = LOADS.lock().unwrap().iter().filter(|((K, _), _)| K.starts_with("test-share-1") || K.starts_with("test-share-2")).count();
		assert_eq!(Left, 0, "released loads are forgotten");

	}

	#[test]
	fn a_changed_icon_keeps_its_picture_until_the_new_one_is_there() {

		let mut C = IconCache::default();
		let T = Instant::now();
		assert!(!C.mark_stale_key("bin"), "never asked for: nothing to ask again");
		assert!(C.start_loading("bin", T));
		assert!(!C.mark_stale_key("bin"), "still loading: that load asks the shell anyway");
		let Img = Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))]));
		C.finish("bin", Some(Img), T);
		assert!(C.start_loading("other", T));
		assert!(C.mark_stale_key("bin"));
		assert!(C.get("bin").is_some(), "the old picture is still drawn");
		assert!(C.start_loading("bin", T), "and the new one is asked for");
		assert!(!C.start_loading("other", T), "nothing else is");

	}

	#[test]
	fn a_changed_source_asks_again_for_an_icon_that_never_arrived() {

		let mut C = IconCache::default();
		let mut T = Instant::now();
		for _ in 0..MAX_TRIES {
			assert!(C.start_loading("app:x", T));
			C.finish("app:x", None, T);
			T += RETRY_AFTER;
		}
		assert!(!C.start_loading("app:x", T), "the tries are used up");
		assert!(C.mark_stale_key("app:x"), "the source changed");
		assert!(C.start_loading("app:x", T), "the new source is asked for with fresh tries");

	}

	#[test]
	fn a_forgotten_shared_load_is_not_handed_to_the_next_dock() {

		let (_, Held) = load_levels_shared("test-forget-1", &[], &[44], true);
		let Held = Held.expect("held");
		forget_shared("test-forget-1");
		let (_, Next) = load_levels_shared("test-forget-1", &[], &[44], true);
		assert!(!Arc::ptr_eq(&Held, &Next.expect("held")), "a new load, not the lingering one");

	}

	#[test]
	fn an_icon_is_asked_for_once_at_a_time() {

		let mut C = IconCache::default();
		let T = Instant::now();
		assert!(C.start_loading("a", T));
		assert!(!C.start_loading("a", T), "already loading");
		assert!(C.start_loading("b", T));
		assert_eq!(C.len(), 2);
		assert!(C.get("a").is_none(), "still loading: the placeholder shows");

	}

	#[test]
	fn an_icon_that_failed_is_asked_for_again_a_few_times_and_then_left() {

		let mut C = IconCache::default();
		let mut T = Instant::now();
		let mut Asks = 0;
		for _ in 0..10 {
			if C.start_loading("a", T) {
				Asks += 1;
				let Retry = C.finish("a", None, T);
				assert_eq!(Retry, Asks < MAX_TRIES, "ask {Asks}");
				assert!(!C.start_loading("a", T), "not at once: the shell needs a moment");
			}
			T += RETRY_AFTER;
		}
		assert_eq!(Asks, MAX_TRIES, "a few tries, not for ever");
		assert!(C.get("a").is_none());

	}

	#[test]
	fn a_retry_that_works_ends_the_placeholder() {

		let mut C = IconCache::default();
		let T = Instant::now();
		assert!(C.start_loading("a", T));
		assert!(C.finish("a", None, T));
		let Later = T + RETRY_AFTER;
		assert!(C.start_loading("a", Later));
		let Img = Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))]));
		assert!(!C.finish("a", Some(Img), Later));
		assert!(C.get("a").is_some());
		assert!(!C.start_loading("a", Later + RETRY_AFTER * 10), "a finished icon is not asked for again");

	}

	fn picture() -> Arc<RenderImage> {
		Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))]))
	}

	#[test]
	fn a_size_change_keeps_the_old_pictures_until_the_new_ones_arrive() {

		let mut C = IconCache::default();
		let T = Instant::now();
		let Old = picture();
		assert!(C.start_loading("a", T));
		C.finish("a", Some(Old.clone()), T);
		assert!(C.start_loading("loading", T));
		assert!(C.start_loading("failed", T));
		C.finish("failed", None, T);
		C.mark_stale();
		assert!(Arc::ptr_eq(&C.get("a").unwrap(), &Old));
		assert!(C.get("loading").is_none() && C.start_loading("loading", T));
		assert!(C.start_loading("failed", T));
		assert!(C.start_loading("a", T));
		assert!(!C.start_loading("a", T), "already being loaded");
		assert!(Arc::ptr_eq(&C.get("a").unwrap(), &Old));
		let New = picture();
		assert!(!C.finish("a", Some(New.clone()), T));
		assert!(Arc::ptr_eq(&C.get("a").unwrap(), &New));
		assert!(!C.start_loading("a", T + RETRY_AFTER * 10), "a finished icon is not asked for again");

	}

	#[test]
	fn a_new_size_that_cannot_be_had_leaves_the_old_picture_on_show_and_is_asked_for_again() {

		let mut C = IconCache::default();
		let mut T = Instant::now();
		let Old = picture();
		C.start_loading("a", T);
		C.finish("a", Some(Old.clone()), T);
		C.mark_stale();
		assert!(C.start_loading("a", T));
		assert!(C.finish("a", None, T), "the caller is told to look again");
		assert!(Arc::ptr_eq(&C.get("a").unwrap(), &Old), "the old picture stays on show");
		assert!(!C.start_loading("a", T), "not at once");
		T += RETRY_AFTER;
		assert!(C.start_loading("a", T), "after a while");
		assert!(!C.start_loading("a", T), "one ask at a time");
		let New = picture();
		assert!(!C.finish("a", Some(New.clone()), T));
		assert!(Arc::ptr_eq(&C.get("a").unwrap(), &New));
		assert!(!C.start_loading("a", T + RETRY_AFTER * 10), "a finished icon is not asked for again");

	}

	#[test]
	fn an_icon_whose_new_size_never_comes_is_asked_for_a_few_times_and_then_left_with_the_old_picture() {

		let mut C = IconCache::default();
		let mut T = Instant::now();
		let Old = picture();
		C.start_loading("a", T);
		C.finish("a", Some(Old.clone()), T);
		C.mark_stale();
		let mut Asks = 0;
		for _ in 0..12 {
			if C.start_loading("a", T) {
				Asks += 1;
				assert_eq!(C.finish("a", None, T), Asks < MAX_TRIES, "ask {Asks}");
			}
			T += RETRY_AFTER;
		}
		assert_eq!(Asks, MAX_TRIES, "a few tries, not for ever");
		assert!(Arc::ptr_eq(&C.get("a").unwrap(), &Old));
		C.mark_stale();
		assert!(C.start_loading("a", T));
		assert!(C.finish("a", None, T), "the tries are counted again");
		C.mark_stale();
		C.start_loading("a", T);
		C.mark_stale();
		assert!(C.start_loading("a", T));
		assert!(Arc::ptr_eq(&C.get("a").unwrap(), &Old));

	}

	#[test]
	fn forgetting_makes_everything_new() {

		let mut C = IconCache::default();
		let T = Instant::now();
		C.start_loading("a", T);
		C.mark_stale();
		assert_eq!(C.len(), 0, "a load in flight has no picture to keep");
		assert!(C.start_loading("a", T));

	}

	#[test]
	fn clear_and_retain_returning_hand_back_only_evicted_pictures() {

		let mut C = IconCache::default();
		let T = Instant::now();
		let (A, B) = (picture(), picture());
		C.start_loading("keep", T);
		C.finish("keep", Some(A.clone()), T);
		C.start_loading("drop", T);
		C.finish("drop", Some(B.clone()), T);
		C.start_loading("loading", T);

		let Evicted = C.retain_returning(|K| K == "keep");
		assert_eq!(C.len(), 1);
		assert_eq!(Evicted.len(), 1);
		assert!(Arc::ptr_eq(&Evicted[0], &B));
		assert!(C.get("keep").is_some());

		let Cleared = C.clear_returning();
		assert_eq!(C.len(), 0);
		assert_eq!(Cleared.len(), 1);
		assert!(Arc::ptr_eq(&Cleared[0], &A));

	}

	#[test]
	fn prune_returning_drops_unwanted_and_caps_cache_at_limit() {

		let mut C = IconCache::default();
		let T = Instant::now();
		for I in 0..100 {
			let K = if I < 20 { format!("old:{I}@22") } else { format!("cur:{I}@33") };
			C.start_loading(&K, T);
			C.finish(&K, Some(picture()), T);
		}
		let Evicted = C.prune_returning(64, |K| K.ends_with("@33"));
		assert_eq!(C.len(), 64);
		assert_eq!(Evicted.len(), 36, "20 old-DPI icons + 16 excess current-DPI icons retired");
		for I in 0..20 {
			assert!(C.get(&format!("old:{I}@22")).is_none());
		}

	}
}
