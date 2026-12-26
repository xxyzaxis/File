use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

use crate::icons::ICONS;

pub struct IconAssets;

impl AssetSource for IconAssets {
	fn load(&self, Path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {

		let Index = ICONS.binary_search_by(|(Key, _)| Key.cmp(&Path));
		Ok(Index.ok().map(|I| Cow::Borrowed(ICONS[I].1)))

	}

	fn list(&self, Prefix: &str) -> gpui::Result<Vec<SharedString>> {

		let First = ICONS.partition_point(|&(Key, _)| Key < Prefix);
		let Rest = &ICONS[First..];
		let Count = Rest.partition_point(|(Key, _)| Key.starts_with(Prefix));
		Ok(Rest[..Count].iter().map(|&(Key, _)| SharedString::new_static(Key)).collect())

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn listing_matches_only_paths_with_the_requested_prefix_in_order() {
		for Prefix in ["", "icons/", "icons/arrow", "icons/arrow-down.", "icons/x.svg", "icons/zoo", "other/"] {
			let Paths = IconAssets.list(Prefix).unwrap();
			let Expected = ICONS.iter().map(|&(Key, _)| Key).filter(|Key| Key.starts_with(Prefix));
			assert!(Paths.iter().map(|path| path.as_str()).eq(Expected), "{Prefix}");
		}
	}

	#[test]
	fn loading_requires_the_exact_path() {
		for Path in ["", "icons/", "icons/x", "icons/X.svg", "x.svg", "icons/../icons/x.svg"] {
			assert!(IconAssets.load(Path).unwrap().is_none(), "{Path}");
		}
	}
}
