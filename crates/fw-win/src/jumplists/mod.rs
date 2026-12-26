pub mod appid;
pub mod custom;
pub mod destlist;
pub mod lnk;

#[cfg(test)]
mod fixture;

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::dock::model::{DockApp, IconSource, Launch, PinnedApp};
use custom::CategoryKind;
use lnk::{AutoList, Disk, LinkFacts, Role};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AppKey {
	pub aumid: Option<String>,
	pub exe: Option<PathBuf>,
}

impl AppKey {
	pub fn from_aumid(Aumid: impl Into<String>) -> Self {
		AppKey { aumid: Some(Aumid.into()), exe: None }
	}

	pub fn from_exe(Exe: impl Into<PathBuf>) -> Self {
		AppKey { aumid: None, exe: Some(Exe.into()) }
	}

	pub fn from_pin(P: &PinnedApp) -> Self {
		AppKey { aumid: P.aumid.clone(), exe: P.exe.as_ref().map(PathBuf::from) }
	}

	pub fn from_dock_app(a: &DockApp) -> Self {

		let mut K = AppKey::default();
		let Key = a.key.trim();
		if Key.starts_with("pid:") || Key.is_empty() {
		} else if Key.contains('\\') || Key.contains('/') {
			K.exe = Some(PathBuf::from(Key));
		} else {
			K.aumid = Some(Key.to_string());
		}
		if let Some(Launch::Exe { path, .. }) = &a.launch
			&& K.exe.as_ref().is_none_or(|E| E.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase())
		{
			K.exe = Some(path.clone());
		}
		K

	}

	pub fn is_empty(&self) -> bool {
		self.aumid.is_none() && self.exe.is_none()
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Which {
	#[default]
	Unknown,
	Neither,
	Recent,
	Frequent,
	Both,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JumpTarget {
	File(PathBuf),
	Link { program: PathBuf, arguments: String, working_dir: Option<PathBuf>, aumid: Option<String> },
	Separator,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpItem {
	pub title: String,
	pub icon: Option<IconSource>,
	pub target: JumpTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpCategory {
	pub name: String,
	pub items: Vec<JumpItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpList {
	pub tasks: Vec<JumpItem>,
	pub custom: Vec<JumpCategory>,
	pub pinned: Vec<JumpItem>,
	pub recent: Vec<JumpItem>,
	pub frequent: Vec<JumpItem>,
	pub which: Which,
}

impl JumpList {
	pub fn is_empty(&self) -> bool {
		self.tasks.is_empty() && self.custom.iter().all(|C| C.items.is_empty()) && self.pinned.is_empty() && self.recent.is_empty() && self.frequent.is_empty()
	}

	pub fn automatic(&self) -> &[JumpItem] {
		match self.which {
			Which::Frequent => &self.frequent,
			Which::Neither => &[],
			Which::Unknown | Which::Recent | Which::Both => &self.recent,
		}
	}
}

pub const BUDGET: Duration = Duration::from_secs(5);

const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_STREAM: u64 = 1024 * 1024;
const MAX_CUSTOM_LINKS: usize = 200;
const TORN_READ_PAUSE: Duration = Duration::from_millis(15);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
	pub candidates: usize,
	pub matched: Option<appid::Form>,
	pub automatic_file: bool,
	pub custom_file: bool,
	pub destlist_version: Option<u32>,
	pub destlist_entries: usize,
	pub custom_complete: Option<bool>,
	pub recent_answered: bool,
	pub frequent_answered: bool,
	pub out_of_time: bool,
	pub elapsed: Duration,
}

pub trait Backend {
	fn file(&self, Extension: &str, Stem: &str) -> Option<Vec<u8>>;
	fn links(&self, Blobs: Vec<Vec<u8>>, Within: Duration) -> Option<Vec<Option<LinkFacts>>>;
	fn documents(&self, AppId: &str, Which: AutoList, Wanted: u32, Within: Duration) -> Option<anyhow::Result<Vec<LinkFacts>>>;
	fn disk(&self) -> &dyn Disk;
	fn known_folders(&self) -> Vec<(String, PathBuf)>;
}

pub struct Real;

impl Backend for Real {
	fn file(&self, Extension: &str, Stem: &str) -> Option<Vec<u8>> {

		let Dir = appid::recent_root()?.join(if Extension == appid::AUTOMATIC_EXT { "AutomaticDestinations" } else { "CustomDestinations" });
		read_shared(&Dir.join(format!("{Stem}.{Extension}")))

	}

	fn links(&self, Blobs: Vec<Vec<u8>>, Within: Duration) -> Option<Vec<Option<LinkFacts>>> {
		crate::sta::call(Within, move || lnk::read_links(&Blobs))
	}

	fn documents(&self, AppId: &str, Which: AutoList, Wanted: u32, Within: Duration) -> Option<anyhow::Result<Vec<LinkFacts>>> {

		let Id = AppId.to_string();
		crate::sta::call(Within, move || lnk::read_documents(&Id, Which, Wanted))

	}

	fn disk(&self) -> &dyn Disk {
		&lnk::RealDisk
	}

	fn known_folders(&self) -> Vec<(String, PathBuf)> {

		static FOLDERS: std::sync::OnceLock<Vec<(String, PathBuf)>> = std::sync::OnceLock::new();
		FOLDERS.get_or_init(appid::known_folders_now).clone()

	}
}

fn read_shared(path: &Path) -> Option<Vec<u8>> {

	let F = std::fs::File::open(path).ok()?;
	if F.metadata().ok()?.len() > MAX_FILE {
		return None;
	}
	let mut V = Vec::new();
	F.take(MAX_FILE).read_to_end(&mut V).ok()?;
	Some(V)

}

pub fn read(App: &AppKey, Limit: usize) -> JumpList {
	read_detailed(&Real, App, Limit, BUDGET).0
}

pub fn read_detailed(Be: &dyn Backend, App: &AppKey, Limit: usize, Budget: Duration) -> (JumpList, Report) {

	let Started = Instant::now();
	let mut Rep = Report::default();
	let mut List = JumpList::default();
	if Limit == 0 || App.is_empty() {
		return (List, Rep);
	}
	let Left = || Budget.saturating_sub(Started.elapsed());

	let Cands = appid::candidates(App.aumid.as_deref(), App.exe.as_deref(), &Be.known_folders());
	Rep.candidates = Cands.len();
	let mut Chosen = None;
	let (mut AutoBytes, mut CustomBytes) = (None, None);
	for C in &Cands {
		let Stem = appid::file_stem(C.id);
		let a = Be.file(appid::AUTOMATIC_EXT, &Stem);
		let U = Be.file(appid::CUSTOM_EXT, &Stem);
		if a.is_some() || U.is_some() {
			Chosen = Some(C);
			(AutoBytes, CustomBytes) = (a, U);
			break;
		}
	}
	let Some(Chosen) = Chosen else { return (List, finish(Rep, Started)) };
	let Stem = appid::file_stem(Chosen.id);
	let ReadAgain = |Ext: &str| {
		std::thread::sleep(TORN_READ_PAUSE);
		Be.file(Ext, &Stem)
	};
	if AutoBytes.as_deref().is_some_and(automatic_file_looks_torn)
		&& let Some(Again) = ReadAgain(appid::AUTOMATIC_EXT)
	{
		AutoBytes = Some(Again);
	}
	if CustomBytes.as_deref().is_some_and(|B| B.len() > 24 && !custom::parse(B).complete)
		&& let Some(Again) = ReadAgain(appid::CUSTOM_EXT)
	{
		CustomBytes = Some(Again);
	}
	Rep.matched = Some(Chosen.form);
	Rep.automatic_file = AutoBytes.is_some();
	Rep.custom_file = CustomBytes.is_some();
	let disk = Be.disk();

	let mut CustomBlobs: Vec<(usize, Vec<u8>)> = Vec::new();
	let mut Cats: Vec<custom::RawCategory> = Vec::new();
	if let Some(B) = &CustomBytes {
		let F = custom::parse(B);
		Rep.custom_complete = Some(F.complete);
		let (R, Q) = (F.categories.iter().any(|C| C.kind == CategoryKind::Recent), F.categories.iter().any(|C| C.kind == CategoryKind::Frequent));
		List.which = match (R, Q) {
			(true, true) => Which::Both,
			(true, false) => Which::Recent,
			(false, true) => Which::Frequent,
			(false, false) if F.complete && !F.categories.is_empty() => Which::Neither,
			(false, false) => Which::Unknown,
		};
		Cats = F.categories;
		for (I, C) in Cats.iter().enumerate() {
			if matches!(C.kind, CategoryKind::Tasks | CategoryKind::Named(_)) {
				let Room = MAX_CUSTOM_LINKS.saturating_sub(CustomBlobs.len());
				for L in C.links.iter().take(Limit.saturating_mul(2).max(Limit).min(Room)) {
					CustomBlobs.push((I, L.clone()));
				}
			}
		}
	}

	let mut PinnedEntries: Vec<destlist::DestEntry> = Vec::new();
	let mut PinnedBlobs: Vec<Vec<u8>> = Vec::new();
	let mut SpareEntries: Vec<destlist::DestEntry> = Vec::new();
	let mut SpareBlobs: Vec<Vec<u8>> = Vec::new();
	if let Some(B) = &AutoBytes
		&& let Some((Dl, mut Streams)) = read_destlist(B)
	{
		Rep.destlist_version = Some(Dl.version);
		Rep.destlist_entries = Dl.entries.len();
		let Pins: Vec<destlist::DestEntry> = Dl.pinned().into_iter().take(Limit).cloned().collect();
		let Recent: Vec<destlist::DestEntry> = Dl.recent().into_iter().take(Limit).cloned().collect();
		for E in Pins {
			PinnedBlobs.push(Streams.get(E.number).unwrap_or_default());
			PinnedEntries.push(E);
		}
		for E in Recent {
			SpareBlobs.push(Streams.get(E.number).unwrap_or_default());
			SpareEntries.push(E);
		}
	}

	let mut Blobs: Vec<Vec<u8>> = CustomBlobs.iter().map(|(_, B)| B.clone()).collect();
	let NCustom = Blobs.len();
	Blobs.extend(PinnedBlobs.iter().cloned());
	let Facts: Vec<Option<LinkFacts>> = if Blobs.is_empty() {
		Vec::new()
	} else {
		match Be.links(Blobs, Left()) {
			Some(F) => F,
			None => {
				Rep.out_of_time = true;
				Vec::new()
			}
		}
	};
	let Fact = |I: usize| Facts.get(I).cloned().flatten();

	let mut SeenCat: Vec<(usize, Vec<JumpItem>)> = Vec::new();
	for (K, (Ci, _)) in CustomBlobs.iter().enumerate() {
		let Role = Role::Task;
		let Some(Item) = Fact(K).and_then(|F| lnk::to_item(&F, Role, disk)) else { continue };
		match SeenCat.iter_mut().find(|(I, _)| I == Ci) {
			Some((_, V)) => V.push(Item),
			None => SeenCat.push((*Ci, vec![Item])),
		}
	}
	for (Ci, Items) in SeenCat {
		let Items = tidy(Items, Limit);
		if Items.is_empty() {
			continue;
		}
		match &Cats[Ci].kind {
			CategoryKind::Tasks => List.tasks = Items,
			CategoryKind::Named(N) => List.custom.push(JumpCategory { name: N.clone(), items: Items }),
			_ => {}
		}
	}

	for (K, E) in PinnedEntries.iter().enumerate() {
		let F = Fact(NCustom + K).or_else(|| path_only(E));
		if let Some(Item) = F.and_then(|F| lnk::to_item(&F, Role::Document, disk)) {
			List.pinned.push(Item);
		}
	}
	List.pinned = tidy(std::mem::take(&mut List.pinned), Limit);

	let AppId = Chosen.text.as_str();
	if Rep.automatic_file && !Rep.out_of_time {
		for Which in [AutoList::Recent, AutoList::Frequent] {
			if Left().is_zero() {
				Rep.out_of_time = true;
				break;
			}
			match Be.documents(AppId, Which, Limit as u32, Left()) {
				None => Rep.out_of_time = true,
				Some(Err(E)) => log::debug!("jumplists: the shell's {Which:?} list could not be had ({E})"),
				Some(Ok(V)) => {
					let Items: Vec<JumpItem> = V.iter().filter_map(|F| lnk::to_item(F, Role::Document, disk)).collect();
					if Which == AutoList::Recent {
						Rep.recent_answered = true;
						List.recent = Items;
					} else {
						Rep.frequent_answered = true;
						List.frequent = Items;
					}
				}
			}
		}
	}
	if !Rep.recent_answered && !SpareEntries.is_empty() && !Left().is_zero() {
		let Loaded = Be.links(SpareBlobs, Left()).unwrap_or_default();
		for (K, E) in SpareEntries.iter().enumerate() {
			let F = Loaded.get(K).cloned().flatten().or_else(|| path_only(E));
			if let Some(Item) = F.and_then(|F| lnk::to_item(&F, Role::Document, disk)) {
				List.recent.push(Item);
			}
		}
	}
	let PinnedKeys: HashSet<String> = List.pinned.iter().map(key_of).collect();
	List.recent.retain(|I| !PinnedKeys.contains(&key_of(I)));
	List.frequent.retain(|I| !PinnedKeys.contains(&key_of(I)));
	List.recent = tidy(std::mem::take(&mut List.recent), Limit);
	List.frequent = tidy(std::mem::take(&mut List.frequent), Limit);
	(List, finish(Rep, Started))

}

fn finish(mut Rep: Report, Started: Instant) -> Report {

	Rep.elapsed = Started.elapsed();
	Rep

}

fn path_only(E: &destlist::DestEntry) -> Option<LinkFacts> {
	(!E.path.is_empty()).then(|| LinkFacts { target: Some(PathBuf::from(&E.path)), ..Default::default() })
}

fn key_of(I: &JumpItem) -> String {
	match &I.target {
		JumpTarget::File(P) => format!("f:{}", P.to_string_lossy().to_lowercase()),
		JumpTarget::Link { program: Program, arguments: Arguments, aumid: Aumid, .. } => format!("l:{}|{}|{}", Program.to_string_lossy().to_lowercase(), Arguments, Aumid.as_deref().unwrap_or("")),
		JumpTarget::Separator => "sep".into(),
	}
}

fn tidy(Items: Vec<JumpItem>, Limit: usize) -> Vec<JumpItem> {

	let mut Seen = HashSet::new();
	let mut Out: Vec<JumpItem> = Vec::new();
	let mut Count = 0;
	for It in Items {
		let Sep = It.target == JumpTarget::Separator;
		if Sep {
			if Out.is_empty() || Out.last().is_some_and(|L| L.target == JumpTarget::Separator) {
				continue;
			}
		} else {
			if Count == Limit || !Seen.insert(key_of(&It)) {
				continue;
			}
			Count += 1;
		}
		Out.push(It);
	}
	while Out.last().is_some_and(|L| L.target == JumpTarget::Separator) {
		Out.pop();
	}
	Out

}

pub struct Streams<'a> {
	cf: cfb::CompoundFile<std::io::Cursor<&'a [u8]>>,
}

impl Streams<'_> {
	pub fn get(&mut self, N: u32) -> Option<Vec<u8>> {

		let mut S = self.cf.open_stream(format!("/{N:x}")).ok()?;
		let mut V = Vec::new();
		(&mut S).take(MAX_STREAM).read_to_end(&mut V).ok()?;
		Some(V)

	}
}

fn automatic_file_looks_torn(Bytes: &[u8]) -> bool {

	if Bytes.is_empty() {
		return false;
	}
	let Ok(mut Cf) = cfb::CompoundFile::open(std::io::Cursor::new(Bytes)) else { return true };
	let Ok(S) = Cf.open_stream("/DestList") else { return false };
	let mut Raw = Vec::new();
	if S.take(MAX_FILE).read_to_end(&mut Raw).is_err() {
		return true;
	}
	!Raw.is_empty() && destlist::parse(&Raw).is_none()

}

pub fn read_destlist(Bytes: &[u8]) -> Option<(destlist::DestList, Streams<'_>)> {

	let mut Cf = cfb::CompoundFile::open(std::io::Cursor::new(Bytes)).ok()?;
	let mut Raw = Vec::new();
	Cf.open_stream("/DestList").ok()?.take(MAX_FILE).read_to_end(&mut Raw).ok()?;
	let Dl = destlist::parse(&Raw)?;
	Some((Dl, Streams { cf: Cf }))

}

pub trait Starter {
	fn start(&self, launch: &Launch) -> anyhow::Result<()>;
	fn start_packaged_with(&self, Aumid: &str, Arguments: &str) -> anyhow::Result<()>;
}

pub struct ShellStarter;

impl Starter for ShellStarter {
	fn start(&self, launch: &Launch) -> anyhow::Result<()> {
		crate::dock::launch::start(launch)
	}

	fn start_packaged_with(&self, Aumid: &str, Arguments: &str) -> anyhow::Result<()> {
		crate::dock::launch::start_packaged_with(Aumid, Arguments)
	}
}

pub fn launch_for(Item: &JumpItem) -> Option<Launch> {
	match &Item.target {
		JumpTarget::File(P) => Some(Launch::Link(P.clone())),
		JumpTarget::Link { program: Program, arguments: Arguments, aumid: Aumid, .. } => {
			if !Program.as_os_str().is_empty() {
				Some(Launch::Exe { path: Program.clone(), args: Arguments.clone() })
			} else {
				Aumid.clone().map(Launch::Packaged)
			}
		}
		JumpTarget::Separator => None,
	}
}

pub fn open_with(Starter: &dyn Starter, Item: &JumpItem) -> anyhow::Result<()> {

	if let JumpTarget::Link { program: Program, arguments: Arguments, aumid: Some(Aumid), .. } = &Item.target
		&& Program.as_os_str().is_empty()
		&& !Arguments.is_empty()
	{
		return Starter.start_packaged_with(Aumid, Arguments);
	}
	match launch_for(Item) {
		Some(L) => Starter.start(&L),
		None => anyhow::bail!("this jump-list entry has nothing to start"),
	}

}

pub fn open(Item: &JumpItem) -> anyhow::Result<()> {
	open_with(&ShellStarter, Item)
}

#[cfg(test)]
mod tests;
