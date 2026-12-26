use std::path::PathBuf;

use crate::entry::Entry;
use crate::sortkeys::{SYNC_ALWAYS_HERE, SYNC_AVAILABLE, SYNC_ONLINE_ONLY, sync_rank};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncState {
	OnlineOnly,
	Available,
	AlwaysHere,
	Pending,
	Syncing,
	Error,
	Warning,
	Excluded,
}

impl SyncState {
	pub fn from_windows(Value: u32) -> Option<Self> {
		Some(match Value {
			1 => Self::OnlineOnly,
			2 => Self::Available,
			3 => Self::AlwaysHere,
			4 | 5 | 10 => Self::Pending,
			6 => Self::Syncing,
			7 => Self::Error,
			8 => Self::Warning,
			9 => Self::Excluded,
			_ => return None,
		})
	}

	pub fn of_entry(E: &Entry) -> Option<Self> {
		match sync_rank(E) {
			SYNC_ONLINE_ONLY => Some(Self::OnlineOnly),
			SYNC_AVAILABLE => Some(Self::Available),
			SYNC_ALWAYS_HERE => Some(Self::AlwaysHere),
			_ => None,
		}
	}

	pub fn passing(self) -> bool {
		matches!(self, Self::Pending | Self::Syncing | Self::Error | Self::Warning)
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SyncMark {
	pub label: String,
	pub icon: Option<(PathBuf, i32)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncStatus {
	pub state: Option<SyncState>,
	pub marks: Vec<SyncMark>,
}

pub fn icon_reference(Text: &str) -> Option<(PathBuf, i32)> {

	let Text = Text.trim();
	let (File, Index) = match Text.rsplit_once(',') {
		Some((File, Index)) => match Index.trim().parse::<i32>() {
			Ok(Index) => (File, Index),
			Err(_) => (Text, 0),
		},
		None => (Text, 0),
	};
	let File = File.trim().trim_matches('"');
	(!File.is_empty()).then(|| (PathBuf::from(File), Index))

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::entry::{EntryKind, attrs};
	use crate::sortkeys::ATTR_PINNED;

	#[test]
	fn windows_states_map_to_the_columns_states() {

		let Got: Vec<_> = (0..12).map(SyncState::from_windows).collect();
		use SyncState::*;
		assert_eq!(
			Got,
			[
				None,
				Some(OnlineOnly),
				Some(Available),
				Some(AlwaysHere),
				Some(Pending),
				Some(Pending),
				Some(Syncing),
				Some(Error),
				Some(Warning),
				Some(Excluded),
				Some(Pending),
				None
			]
		);

	}

	#[test]
	fn only_states_that_end_by_themselves_are_asked_again() {

		use SyncState::*;
		assert!([Pending, Syncing, Error, Warning].iter().all(|s| s.passing()));
		assert!([OnlineOnly, Available, AlwaysHere, Excluded].iter().all(|s| !s.passing()));

	}

	#[test]
	fn attributes_stand_in_until_windows_answers() {

		let File = |A: u32, Cloud: bool| {
			let mut E = Entry::new("a", EntryKind::File, 1, 1, 1, A);
			E.cloud = Cloud;
			E
		};
		assert_eq!(SyncState::of_entry(&File(attrs::OFFLINE, true)), Some(SyncState::OnlineOnly));
		assert_eq!(SyncState::of_entry(&File(attrs::ARCHIVE, true)), Some(SyncState::Available));
		assert_eq!(SyncState::of_entry(&File(ATTR_PINNED, true)), Some(SyncState::AlwaysHere));
		assert_eq!(SyncState::of_entry(&File(attrs::ARCHIVE, false)), None);

	}

	#[test]
	fn an_icon_reference_splits_at_its_last_comma() {

		let At = |S: &str| icon_reference(S).map(|(P, I)| (P.to_string_lossy().into_owned(), I));
		assert_eq!(At(r"C:\OneDrive\FileSync.Resources.dll,-582"), Some((r"C:\OneDrive\FileSync.Resources.dll".into(), -582)));
		assert_eq!(At(r"C:\a, b\x.dll, 3"), Some((r"C:\a, b\x.dll".into(), 3)));
		assert_eq!(At(r"C:\a, b\x.ico"), Some((r"C:\a, b\x.ico".into(), 0)));
		assert_eq!(At(r#""C:\a\x.ico""#), Some((r"C:\a\x.ico".into(), 0)));
		assert_eq!(At(" "), None);
		assert_eq!(At(",-5"), None);

	}
}
