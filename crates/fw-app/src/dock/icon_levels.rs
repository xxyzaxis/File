use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use gpui::{App, RenderImage};
use fw_win::dock::iconpick;

pub const LIMIT: usize = 64;

pub struct Levels {
	sizes: Vec<u32>,
	images: Vec<Arc<RenderImage>>,
	shadows: Vec<OnceLock<Option<Arc<RenderImage>>>>,
}

impl Levels {
	pub fn new(Sizes: Vec<u32>, Images: Vec<Arc<RenderImage>>) -> Option<Self> {

		let Shadows = Images.iter().map(|_| OnceLock::new()).collect();
		(!Sizes.is_empty() && Sizes.len() == Images.len()).then_some(Levels { sizes: Sizes, images: Images, shadows: Shadows })

	}

	fn at(&self, DrawnPx: f32) -> usize {
		iconpick::pick_level(&self.sizes, DrawnPx).min(self.images.len() - 1)
	}

	pub fn pick(&self, DrawnPx: f32) -> &Arc<RenderImage> {
		&self.images[self.at(DrawnPx)]
	}

	pub fn shadow(&self, DrawnPx: f32) -> Option<Arc<RenderImage>> {

		let I = self.at(DrawnPx);
		self.shadows[I].get_or_init(|| super::icon_shadow::of(&self.images[I])).clone()

	}

	pub fn top(&self) -> &Arc<RenderImage> {
		&self.images[self.images.len() - 1]
	}

	#[cfg(test)]
	pub fn bytes(&self) -> usize {
		self.sizes.iter().map(|&S| (S * S * 4) as usize).sum()
	}

	fn into_images(self) -> Vec<Arc<RenderImage>> {

		let Shadows = self.shadows.into_iter().filter_map(|S| S.into_inner().flatten());
		self.images.into_iter().chain(Shadows).collect()

	}
}

#[derive(Default)]
pub struct LevelStore {
	map: HashMap<String, Levels>,
}

impl LevelStore {
	pub fn get(&self, Key: &str) -> Option<&Levels> {
		self.map.get(Key)
	}

	pub fn insert(&mut self, Key: String, Levels: Levels) -> Option<Levels> {
		self.map.insert(Key, Levels)
	}

	pub fn prune(&mut self, Live: &HashSet<String>, Limit: usize) -> Vec<Levels> {
		prune_keys(self.map.keys().map(String::as_str), Live, Limit).into_iter().filter_map(|K| self.map.remove(&K)).collect()
	}

	#[cfg(test)]
	pub fn len(&self) -> usize {
		self.map.len()
	}
}

pub fn prune_keys<'a>(Held: impl Iterator<Item = &'a str>, Live: &HashSet<String>, Limit: usize) -> Vec<String> {

	let Held: Vec<&str> = Held.collect();
	if Held.len() <= Limit {
		return Vec::new();
	}
	let mut Dead: Vec<String> = Held.into_iter().filter(|K| !Live.contains(*K)).map(str::to_string).collect();
	Dead.sort();
	Dead

}

pub fn retire(Sets: Vec<Levels>, Cx: &mut App) {

	let Images: Vec<Arc<RenderImage>> = Sets.into_iter().flat_map(Levels::into_images).collect();
	if Images.is_empty() {
		return;
	}
	Cx.defer(move |Cx| {
		for Img in Images {
			Cx.drop_image(Img, None);
		}
	});

}

#[cfg(test)]
mod tests {
	use super::*;

	fn picture() -> Arc<RenderImage> {
		Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))]))
	}

	fn set(Sizes: &[u32]) -> Levels {
		Levels::new(Sizes.to_vec(), Sizes.iter().map(|_| picture()).collect()).unwrap()
	}

	#[test]
	fn the_picture_drawn_is_the_smallest_that_is_not_smaller_than_the_icon() {

		let L = set(&[44, 55, 69]);
		assert!(Arc::ptr_eq(L.pick(44.0), &L.images[0]), "at rest: the rest picture, one pixel to one");
		assert!(Arc::ptr_eq(L.pick(50.0), &L.images[1]));
		assert!(Arc::ptr_eq(L.pick(68.2), &L.images[2]), "at the peak: the peak picture");
		assert!(Arc::ptr_eq(L.pick(90.0), &L.images[2]), "bigger than all: the biggest");
		assert!(Arc::ptr_eq(L.top(), &L.images[2]));
		assert_eq!(L.bytes(), (44 * 44 + 55 * 55 + 69 * 69) * 4);

	}

	#[test]
	fn a_picture_has_its_shadow_made_once_and_handed_back_with_it() {

		let mut Buf = image::RgbaImage::new(48, 48);
		for P in Buf.pixels_mut().skip(48 * 16).take(48 * 16) {
			*P = image::Rgba([255, 255, 255, 255]);
		}
		let L = Levels::new(vec![48], vec![Arc::new(RenderImage::new(vec![image::Frame::new(Buf)]))]).unwrap();
		let A = L.shadow(48.0).expect("a shadow");
		assert!(Arc::ptr_eq(&A, &L.shadow(40.0).expect("the same picture, the same shadow")));
		let (Layer, Picture) = (A.size(0).width.0 as u32, L.pick(48.0).size(0).width.0 as u32);
		assert_eq!(fw_win::dock::icon_shadow::icon_side_of(Layer), Some(Picture));
		let Px = A.as_bytes(0).unwrap();
		assert!(Px.chunks_exact(4).any(|P| P[3] > 0));
		assert!(Px.chunks_exact(4).all(|P| P[..3] == [0, 0, 0]), "the shadow, not a copy of the white picture");
		assert_eq!(L.into_images().len(), 2, "the picture and its shadow");
		let Bare = set(&[44]);
		assert_eq!(Bare.into_images().len(), 1, "no shadow asked for, none to give back");

	}

	#[test]
	fn a_set_needs_one_picture_per_size() {

		assert!(Levels::new(vec![], vec![]).is_none());
		assert!(Levels::new(vec![44, 55], vec![picture()]).is_none());
		assert!(Levels::new(vec![44], vec![picture()]).is_some());

	}

	#[test]
	fn a_store_lets_go_of_the_dead_only_when_it_holds_too_many() {

		let Live: HashSet<String> = ["a", "b"].iter().map(|S| S.to_string()).collect();
		let Held = ["a", "b", "c", "d"];
		assert!(prune_keys(Held.into_iter(), &Live, 4).is_empty(), "not over the limit: nothing goes, an app that comes back finds its icon");
		assert_eq!(prune_keys(Held.into_iter(), &Live, 3), vec!["c".to_string(), "d".to_string()]);
		assert_eq!(prune_keys(["a", "b", "c"].into_iter(), &Live, 0), vec!["c".to_string()]);

	}

	#[test]
	fn the_store_hands_back_what_it_replaces_and_what_it_drops() {

		let mut S = LevelStore::default();
		assert!(S.insert("a".into(), set(&[44, 69])).is_none());
		assert!(S.insert("b".into(), set(&[44])).is_none());
		assert!(S.insert("c".into(), set(&[44, 55, 69])).is_none());
		let Replaced = S.insert("a".into(), set(&[44])).expect("the old set of a");
		assert_eq!(Replaced.sizes, vec![44, 69]);
		let Live: HashSet<String> = ["a".to_string()].into();
		assert!(S.prune(&Live, 10).is_empty());
		let Dropped = S.prune(&Live, 2);
		assert_eq!(Dropped.len(), 2);
		assert_eq!(S.len(), 1);
		assert!(S.get("a").is_some() && S.get("b").is_none());

	}
}
