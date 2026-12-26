use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use fw_ui::IconName as L;
use gpui::*;
use fw_core::thumbcache;

use crate::image_cache::ImageCache;
use crate::select_box::{Choice, select_box};
use crate::settings::Settings;
use crate::settings_view::{button, card, switch};
use crate::t;
use crate::theme::Palette;

#[derive(Default)]
pub struct CacheStats {
	bytes: AtomicUsize,
	images: AtomicUsize,
}

impl CacheStats {
	pub fn set(&self, Bytes: usize, Images: usize) {

		self.bytes.store(Bytes, Ordering::Relaxed);
		self.images.store(Images, Ordering::Relaxed);

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleared {
	pub images: usize,
	pub bytes: usize,
}

#[derive(Default)]
struct Registry {
	caches: Vec<(WeakEntity<ImageCache>, Arc<CacheStats>)>,
	last_clear: Option<Cleared>,
}
impl Global for Registry {}

pub fn register(Cache: WeakEntity<ImageCache>, Stats: Arc<CacheStats>, Cx: &mut App) {

	let R = Cx.default_global::<Registry>();
	R.caches.retain(|(W, _)| W.upgrade().is_some());
	R.caches.push((Cache, Stats));

}

pub fn budget(Cx: &App) -> usize {
	thumbcache::budget_bytes(Cx.try_global::<Settings>().and_then(|S| S.thumb_cache_mb))
}

pub fn totals(Cx: &App) -> (usize, usize, usize) {

	let Some(R) = Cx.try_global::<Registry>() else { return (0, 0, 0) };
	R.caches.iter().filter(|(W, _)| W.upgrade().is_some()).fold((0, 0, 0), |(B, I, N), (_, S)| {
		(B + S.bytes.load(Ordering::Relaxed), I + S.images.load(Ordering::Relaxed), N + 1)
	})

}

pub fn clear_memory(Cx: &mut App) -> Cleared {

	let Live: Vec<Entity<ImageCache>> = match Cx.try_global::<Registry>() {
		Some(R) => R.caches.iter().filter_map(|(W, _)| W.upgrade()).collect(),
		None => Vec::new(),
	};
	let mut Total = Cleared { images: 0, bytes: 0 };
	for C in Live {
		let (Images, Bytes) = C.update(Cx, |C, Cx| C.clear_all(Cx));
		Total.images += Images;
		Total.bytes += Bytes;
	}
	Total

}

pub fn clear_all(Cx: &mut App) -> Cleared {

	let Total = clear_memory(Cx);
	Cx.default_global::<Registry>().last_clear = Some(Total);
	fw_win::thumb_disk::clear_async(crate::settings::local_data_dir().map(|D| D.join("thumbcache")));
	Total

}

pub fn cards(P: &Palette, S: &Settings, Cx: &App) -> Vec<AnyElement> {

	let Current = thumbcache::limit_mb(S.thumb_cache_mb);
	let (Bytes, Images, Caches) = totals(Cx);
	let mut Now = format!("{} {} · {}", Images, t!("görsel"), fw_core::format::size(Bytes as u64));
	if Caches > 1 {
		Now = format!("{Now} · {Caches} {}", t!("önbellek toplamı"));
	}
	if let Some((Files, DiskBytes)) = fw_win::thumb_disk::usage().filter(|_| S.thumb_disk_cache) {
		Now = format!("{Now}. {}: {} {} · {}", t!("Diskte"), Files, t!("dosya"), fw_core::format::size(DiskBytes));
	}
	if let Some(C) = Cx.try_global::<Registry>().and_then(|R| R.last_clear) {
		Now = format!("{Now}. {}: {} {} · {}", t!("Son temizlik"), C.images, t!("görsel"), fw_core::format::size(C.bytes as u64));
	}
	let mut Choices: Vec<u32> = thumbcache::CHOICES_MB.to_vec();
	if !Choices.contains(&Current) {
		Choices.push(Current);
		Choices.sort_unstable();
	}
	let DiskOn = S.thumb_disk_cache;
	let DiskCurrent = thumbcache::disk_limit_mb(S.thumb_disk_mb);
	let mut DiskChoices: Vec<u32> = thumbcache::DISK_CHOICES_MB.to_vec();
	if !DiskChoices.contains(&DiskCurrent) {
		DiskChoices.push(DiskCurrent);
		DiskChoices.sort_unstable();
	}
	vec![
		card(
			P,
			L::Image,
			t!("Küçük resim önbelleği"),
			Some(t!("Küçük resimler ve simgeler bellekte tutulur; sınır her pencerenin kendi önbelleği içindir ve aşılınca en eskiden kullanılanlar atılır. Windows'un kendi küçük resim önbelleğine dokunulmaz.")),
			select_box("thumb-limit", P, format!("{Current} MB"), move |_| {
				Choices
					.iter()
					.map(|&mb| {
						Choice::new(format!("{mb} MB"), mb == Current, move |_, Cx| {
							crate::settings::update(Cx, |S| S.thumb_cache_mb = thumbcache::setting_for(mb));
						})
					})
					.collect()
			}),
		),
		card(
			P,
			L::HardDrive,
			t!("Küçük resimleri diske de kaydet"),
			Some(t!("Hazırlanan küçük resimler foldwick'in kendi klasörüne de yazılır; bir klasör ikinci kez açılınca ya da program yeniden başlayınca diskten okunur. Dosya değişince yeniden hazırlanır. Yalnızca hız farkı yaratır.")),
			switch("thumb-disk", P, DiskOn, move |_, Cx| {
				crate::settings::update(Cx, |S| S.thumb_disk_cache = !DiskOn);
			}),
		),
		card(
			P,
			L::HardDrive,
			t!("Diskteki küçük resim sınırı"),
			Some(t!("Aşılınca en eskiden kullanılan dosyalar silinir.")),
			select_box("thumb-disk-limit", P, format!("{DiskCurrent} MB"), move |_| {
				DiskChoices
					.iter()
					.map(|&mb| {
						Choice::new(format!("{mb} MB"), mb == DiskCurrent, move |_, Cx| {
							crate::settings::update(Cx, |S| S.thumb_disk_mb = thumbcache::disk_setting_for(mb));
						})
					})
					.collect()
			}),
		),
		card(
			P,
			L::Eraser,
			t!("Önbellekte şu an"),
			Some(Now.as_str()),
			button("thumb-clear", P, t!("Önbelleği temizle"), |window, Cx| {
				clear_all(Cx);
				window.refresh();
			}),
		),
	]

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_cache_code_touches_no_file() {

		let Needles = [
			["remove", "_file"].concat(),
			["remove", "_dir"].concat(),
			["std::", "fs"].concat(),
			["fs", "::"].concat(),
			["File::", "create"].concat(),
			["File::", "open"].concat(),
			["Open", "Options"].concat(),
			["read", "_dir"].concat(),
			["Create", "File"].concat(),
			["Delete", "File"].concat(),
			["SHFile", "Operation"].concat(),
			["thumb", "cache_"].concat(),
			["Windows", "\\\\", "Explorer"].concat(),
			["Windows", "/", "Explorer"].concat(),
		];
		for (Name, Src) in [("thumb_cache.rs", include_str!("thumb_cache.rs")), ("image_cache.rs", include_str!("image_cache.rs"))] {
			let Code = Src.split("#[cfg(test)]").next().unwrap_or(Src);
			for N in &Needles {
				assert!(!Code.contains(N.as_str()), "{Name} contains {N}");
			}
		}

	}
}
