pub const DEFAULT_MB: u32 = 64;
pub const MIN_MB: u32 = 16;
pub const MAX_MB: u32 = 2048;
pub const CHOICES_MB: [u32; 7] = [16, 32, 64, 128, 256, 512, 1024];

pub const DISK_DEFAULT_MB: u32 = 512;
pub const DISK_MIN_MB: u32 = 64;
pub const DISK_MAX_MB: u32 = 8192;
pub const DISK_CHOICES_MB: [u32; 6] = [128, 256, 512, 1024, 2048, 4096];

pub fn disk_limit_mb(Setting: Option<u32>) -> u32 {
	Setting.map_or(DISK_DEFAULT_MB, |Mb| Mb.clamp(DISK_MIN_MB, DISK_MAX_MB))
}

pub fn disk_setting_for(Mb: u32) -> Option<u32> {
	(disk_limit_mb(Some(Mb)) != DISK_DEFAULT_MB).then(|| disk_limit_mb(Some(Mb)))
}

pub const NOMINAL: usize = 16 * 1024;

pub fn charge(Bytes: usize) -> usize {
	Bytes.max(NOMINAL)
}

pub fn limit_mb(Setting: Option<u32>) -> u32 {
	Setting.map_or(DEFAULT_MB, |Mb| Mb.clamp(MIN_MB, MAX_MB))
}

pub fn budget_bytes(Setting: Option<u32>) -> usize {
	limit_mb(Setting) as usize * 1024 * 1024
}

pub fn setting_for(Mb: u32) -> Option<u32> {
	(limit_mb(Some(Mb)) != DEFAULT_MB).then(|| limit_mb(Some(Mb)))
}

pub fn eviction_victims(Items: &[(u64, u64, usize)], Total: usize, Budget: usize) -> Vec<u64> {

	if Total <= Budget {
		return Vec::new();
	}
	let Target = Budget / 10 * 9;
	let mut Order: Vec<(u64, u64, usize)> = Items.to_vec();
	Order.sort_unstable_by_key(|&(_, Tick, _)| Tick);
	let mut Left = Total;
	let mut Out = Vec::new();
	for (Key, _, Bytes) in Order {
		if Left <= Target {
			break;
		}
		Left -= charge(Bytes).min(Left);
		Out.push(Key);
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_disk_limit_defaults_to_512_and_stores_nothing_for_the_default() {

		assert_eq!(disk_limit_mb(None), 512);
		assert_eq!(disk_limit_mb(Some(1)), DISK_MIN_MB);
		assert_eq!(disk_limit_mb(Some(1_000_000)), DISK_MAX_MB);
		assert_eq!(disk_setting_for(512), None);
		assert_eq!(disk_setting_for(1024), Some(1024));

	}

	#[test]
	fn the_setting_is_cut_to_the_range_and_nothing_means_the_old_budget() {

		assert_eq!(limit_mb(None), 64);
		assert_eq!(budget_bytes(None), 64 * 1024 * 1024);
		assert_eq!(limit_mb(Some(0)), MIN_MB);
		assert_eq!(limit_mb(Some(1)), MIN_MB);
		assert_eq!(limit_mb(Some(256)), 256);
		assert_eq!(limit_mb(Some(u32::MAX)), MAX_MB);
		assert_eq!(budget_bytes(Some(128)), 128 * 1024 * 1024);
		for C in CHOICES_MB {
			assert_eq!(limit_mb(Some(C)), C, "a choice the menu offers is kept as it is");
		}

	}

	#[test]
	fn the_default_limit_is_not_written_to_the_settings() {

		assert_eq!(setting_for(64), None);
		assert_eq!(setting_for(128), Some(128));
		assert_eq!(setting_for(1), Some(MIN_MB));
		assert_eq!(setting_for(1_000_000), Some(MAX_MB));

	}

	#[test]
	fn a_tracked_picture_is_charged_at_least_the_nominal_amount() {

		assert_eq!(charge(0), NOMINAL);
		assert_eq!(charge(NOMINAL - 1), NOMINAL);
		assert_eq!(charge(300_000), 300_000);

	}

	#[test]
	fn within_the_budget_nothing_goes() {

		let Items = [(1, 1, 100), (2, 2, 100)];
		assert!(eviction_victims(&Items, 1000, 1000).is_empty());
		assert!(eviction_victims(&Items, 10, 1000).is_empty());
		assert!(eviction_victims(&[], 5000, 1000).is_empty());

	}

	#[test]
	fn over_the_budget_the_least_recently_used_go_down_to_ninety_percent() {

		let Items: Vec<(u64, u64, usize)> = (0..10).map(|K| (K, K + 1, 100_000)).collect();
		let Total = 10 * 100_000;
		let Gone = eviction_victims(&Items, Total, 900_000);
		assert_eq!(Gone, vec![0, 1]);
		let mut Shuffled = Items.clone();
		Shuffled.reverse();
		assert_eq!(eviction_victims(&Shuffled, Total, 900_000), vec![0, 1]);

	}

	#[test]
	fn small_pictures_are_dropped_by_what_they_are_charged_not_by_their_size() {

		let Items: Vec<(u64, u64, usize)> = (0..100).map(|K| (K, K, 0)).collect();
		let Total = 100 * NOMINAL;
		let Gone = eviction_victims(&Items, Total, 1_000 * 1024);
		let Left = Total - Gone.len() * NOMINAL;
		assert!(Left <= 1_000 * 1024 / 10 * 9);
		assert!(Left + NOMINAL > 1_000 * 1024 / 10 * 9, "no more than needed goes");
		assert_eq!(Gone[0], 0, "the oldest goes first");

	}

	#[test]
	fn a_smaller_limit_than_the_cache_holds_frees_the_difference() {

		let Items: Vec<(u64, u64, usize)> = (0..64).map(|K| (K, K, 1024 * 1024)).collect();
		let Total = 64 * 1024 * 1024;
		let Gone = eviction_victims(&Items, Total, budget_bytes(Some(16)));
		let Left = Total - Gone.len() * 1024 * 1024;
		assert!(Left <= budget_bytes(Some(16)) / 10 * 9);
		assert_eq!(Gone.len(), 50);

	}
}
