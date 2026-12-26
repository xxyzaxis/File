use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use super::data::Emoji;

const MAX_BYTES: u64 = 64 * 1024;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
	tone: u8,
	recent: Vec<String>,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub(super) struct Preferences {
	pub tone: u8,
	pub recent: Vec<usize>,
}

impl Preferences {
	fn decode(Bytes: &[u8], Entries: &[Emoji]) -> Self {

		let File: File = serde_json::from_slice(Bytes).unwrap_or_default();
		let mut Recent = Vec::new();
		let mut Families = std::collections::HashSet::new();
		for Sequence in File.recent {
			if let Some(Id) = Entries.iter().position(|E| E.sequence.as_ref() == Sequence.as_str())
				&& Families.insert(Entries[Id].family) {
				Recent.push(Id);
				if Recent.len() == 24usize { break; }
			}
		}
		Self { tone: if File.tone <= 5 { File.tone } else { 0 }, recent: Recent }

	}

	fn read(path: &Path, Entries: &[Emoji]) -> io::Result<Self> {

		let mut Bytes = Vec::new();
		std::fs::File::open(path)?.take(MAX_BYTES + 1).read_to_end(&mut Bytes)?;
		if Bytes.len() as u64 > MAX_BYTES { return Ok(Self::default()); }
		Ok(Self::decode(&Bytes, Entries))

	}

	fn save(&self, path: &Path, Entries: &[Emoji]) -> io::Result<()> {

		let Recent = self.recent.iter().map(|&Id| Entries[Id].sequence.to_string()).collect();
		let Bytes = serde_json::to_vec(&File { tone: self.tone, recent: Recent })?;
		if let Some(Dir) = path.parent() {
			std::fs::create_dir_all(Dir)?;
		}
		let Tmp = path.with_extension(format!("{}.tmp", std::process::id()));
		let Result = std::fs::write(&Tmp, Bytes).and_then(|_| std::fs::rename(&Tmp, path));
		if Result.is_err() {
			let _ = std::fs::remove_file(Tmp);
		}
		Result

	}

	fn record(&mut self, Id: usize, Entries: &[Emoji]) {

		self.recent.retain(|&Old| Entries[Old].family != Entries[Id].family);
		self.recent.insert(0, Id);
		self.recent.truncate(24usize);

	}
}

#[cfg(windows)]
pub(super) mod worker {
	use futures::{StreamExt, channel::{mpsc, oneshot}};
	use gpui::{App, Global};
	use super::{Emoji, Preferences};

	enum Request {
		Open(&'static [Emoji], oneshot::Sender<Preferences>),
		Pick(usize),
		Tone(u8),
		Clear,
	}

	#[derive(Clone)]
	pub(in crate::emoji_panel) struct History(mpsc::UnboundedSender<Request>);
	impl Global for History {}

	impl History {
		pub fn start(Cx: &mut App) -> Self {

			if let Some(history) = Cx.try_global::<Self>() {
				return history.clone();
			}
			let (Tx, mut Rx) = mpsc::unbounded::<Request>();
			let Pool = Cx.background_executor().clone();
			Cx.background_executor().spawn(async move {
				let path = Pool.spawn_blocking(|| crate::settings::local_data_dir().map(|Dir| Dir.join("emoji.json"))).await;
				let mut Prefs = Preferences::default();
				let mut Entries: &'static [Emoji] = &[];
				let mut Unsaved = false;
				while let Some(Request) = Rx.next().await {
					match Request {
						Request::Open(Rows, Reply) => {
							Entries = Rows;
							if !Unsaved && let Some(path) = path.clone() {
								match Pool.spawn_blocking(move || Preferences::read(&path, Rows)).await {
									Ok(Saved) => Prefs = Saved,
									Err(E) if E.kind() == std::io::ErrorKind::NotFound => Prefs = Preferences::default(),
									Err(_) => {}
								}
							}
							let _ = Reply.send(Prefs.clone());
							continue;
						}
						Request::Pick(Id) if Id < Entries.len() => Prefs.record(Id, Entries),
						Request::Pick(_) => continue,
						Request::Tone(Tone) => Prefs.tone = Tone,
						Request::Clear => Prefs.recent.clear(),
					}
					if let Some(path) = path.clone() {
						let Snapshot = Prefs.clone();
						Unsaved = Pool.spawn_blocking(move || Snapshot.save(&path, Entries).is_err()).await;
					}
				}
			}).detach();
			Cx.set_global(Self(Tx.clone()));
			Self(Tx)

		}

		pub async fn open(&self, Entries: &'static [Emoji]) -> Preferences {

			let (Tx, Rx) = oneshot::channel();
			let _ = self.0.unbounded_send(Request::Open(Entries, Tx));
			Rx.await.unwrap_or_default()

		}

		pub fn pick(&self, Id: usize) {
			let _ = self.0.unbounded_send(Request::Pick(Id));
		}

		pub fn tone(&self, Tone: u8) {
			let _ = self.0.unbounded_send(Request::Tone(Tone));
		}

		pub fn clear(&self) {
			let _ = self.0.unbounded_send(Request::Clear);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::emoji_panel::data::cached;

	#[test]
	fn recent_keeps_the_latest_exact_spelling_per_family() {

		let Rows = cached("en").unwrap().entries();
		let Id = |S: &str| Rows.iter().position(|E| E.sequence.as_ref() == S).unwrap();
		let mut P = Preferences::default();
		for S in ["👋🏻", "🤝", "👋", "🫱🏿‍🫲🏼"] {
			P.record(Id(S), Rows);
		}
		assert_eq!(P.recent, [Id("🫱🏿‍🫲🏼"), Id("👋")]);
		for I in 0..30 { P.record(I, Rows); }
		assert_eq!(P.recent, (6..30).rev().collect::<Vec<_>>());

	}

	#[test]
	fn loading_filters_unknown_sequences_duplicates_and_invalid_tones() {

		let Rows = cached("en").unwrap().entries();
		for Broken in [b"{".as_slice(), b"null", b"[]", b"{}"] {
			assert_eq!(Preferences::decode(Broken, Rows), Preferences::default());
		}
		let Raw = r#"{"tone":9,"recent":["missing","👋🏽","👋","🇹🇷"]}"#;
		let P = Preferences::decode(Raw.as_bytes(), Rows);
		assert_eq!(P.tone, 0);
		assert_eq!(P.recent.iter().map(|&i| Rows[i].sequence.as_ref()).collect::<Vec<_>>(), ["👋🏽", "🇹🇷"]);

	}

	#[test]
	fn replacing_the_file_preserves_tone_when_recent_is_cleared() {

		let Rows = cached("en").unwrap().entries();
		let path = std::env::temp_dir().join(format!("fw-emoji-{}.json", std::process::id()));
		let mut P = Preferences { tone: 4, recent: (0..40).collect() };
		P.save(&path, Rows).unwrap();
		assert_eq!(Preferences::read(&path, Rows).unwrap().recent, (0..24usize).collect::<Vec<_>>());
		P.recent.clear();
		P.save(&path, Rows).unwrap();
		assert_eq!(Preferences::read(&path, Rows).unwrap(), P);
		std::fs::remove_file(path).unwrap();

	}
}
