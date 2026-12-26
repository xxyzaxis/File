use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use fw_ui::{Icon, IconName as L, tokens::icon};
use fw_ui::input::{InputEvent, InputState};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use serde::{Deserialize, Serialize};

use crate::image_cache::ImageCache;
use crate::settings::{BackdropPref, Settings, WebSearch};
use crate::t;
use crate::theme::{self, Palette};

mod bar_look;
mod result_menu;

pub const CAPTURE_ACTION: &str = "@quick-search";
pub const LAUNCH_ARG: &str = "--quick-search";

const WIDTH: f32 = 680.;
const ROW_H: f32 = 46.;
const LIST_ROWS: f32 = 17.;
const TITLE_H: f32 = 28.;
const FIRST_LIST_WAIT: Duration = Duration::from_millis(30);

pub(crate) use fw_settings::{DEFAULT_FILE_RESULT_LIMIT, MAX_FILE_RESULT_LIMIT};

const APPS_STALE: Duration = Duration::from_secs(300);

static HELD: Mutex<Option<(Option<String>, Option<fw_win::hotkey::HotkeyError>)>> = Mutex::new(None);

static NO_HOTKEY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn disable_hotkey() {
	NO_HOTKEY.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn hotkey_owner() -> bool {

	let TestCopy = std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_some() || std::env::var_os("FOLDWICK_INSTANCE").is_some();
	!crate::background::DIRECTLOOK_PROCESS.load(std::sync::atomic::Ordering::Relaxed)
		&& !NO_HOTKEY.load(std::sync::atomic::Ordering::Relaxed)
		&& (!TestCopy || std::env::var_os("FOLDWICK_QUICK_HOTKEY").is_some())

}

static LAUNCHING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn launching() -> usize {
	LAUNCHING.load(std::sync::atomic::Ordering::Relaxed)
}

struct LaunchGuard;

impl LaunchGuard {
	fn new() -> Self {

		LAUNCHING.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
		Self

	}
}

impl Drop for LaunchGuard {
	fn drop(&mut self) {
		LAUNCHING.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
	}
}

fn launch(F: impl FnOnce() + Send + 'static) {

	let guard = LaunchGuard::new();
	std::thread::spawn(move || {
		let _guard = guard;
		F();
	});

}

pub fn sync(S: &Settings) {

	if !hotkey_owner() {
		return;
	}
	let Want = S.quick_search.then(|| S.quick_search_keys.clone()).filter(|K| !K.trim().is_empty());
	let mut Held = HELD.lock().unwrap();
	if Held.as_ref().is_some_and(|(K, E)| *K == Want && E.is_none()) {
		return;
	}
	let r = fw_win::hotkey::set(Want.as_deref());
	if let Err(E) = &r {
		log::warn!("quick search hotkey {Want:?}: {E:?}");
	}
	*Held = Some((Want, r.err()));

}

pub fn resync(Cx: &App) {

	*HELD.lock().unwrap() = None;
	sync(Cx.global::<Settings>());

}

pub fn release_for_capture() {

	if !hotkey_owner() {
		return;
	}
	let _ = fw_win::hotkey::set(None);
	*HELD.lock().unwrap() = Some((None, None));

}

pub fn problem() -> Option<fw_win::hotkey::HotkeyError> {
	HELD.lock().unwrap().as_ref().and_then(|(_, E)| E.clone())
}

pub fn init(Cx: &mut App) {

	if !hotkey_owner() {
		return;
	}
	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
	fw_win::hotkey::set_handler(move || {
		let _ = Tx.unbounded_send(());
	});
	Cx.spawn(async move |Cx| {
		use futures::StreamExt;
		while Rx.next().await.is_some() {
			log::info!("quick search: the hotkey was pressed");
			Cx.update(toggle);
		}
	})
	.detach();
	if Cx.global::<Settings>().quick_search {
		std::thread::Builder::new()
			.name("quick-search-warm".into())
			.spawn(|| {
				std::thread::sleep(Duration::from_secs(8));
				let _ = apps();
				crate::settings_rows::warm();
			})
			.ok();
	}

}

static APPS: Mutex<Option<(Instant, Arc<Vec<fw_win::apps::App>>)>> = Mutex::new(None);
static LISTING: Mutex<()> = Mutex::new(());
static APPS_DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static APPS_WATCHES: std::sync::OnceLock<Vec<fw_win::watch::DirWatch>> = std::sync::OnceLock::new();

fn start_menu_program_dirs() -> Vec<PathBuf> {

	let mut Dirs = Vec::new();
	if let Some(D) = dirs::data_dir() {
		Dirs.push(D.join(r"Microsoft\Windows\Start Menu\Programs"));
	}
	if let Some(D) = std::env::var_os("ProgramData") {
		Dirs.push(PathBuf::from(D).join(r"Microsoft\Windows\Start Menu\Programs"));
	}
	Dirs

}

fn ensure_apps_watches() {
	APPS_WATCHES.get_or_init(|| {
		let mut Out = Vec::new();
		for Dir in start_menu_program_dirs() {
			if !Dir.is_dir() {
				continue;
			}
			match fw_win::watch::watch_dir_tree(&Dir, Duration::from_millis(500), invalidate_apps) {
				Ok(W) => Out.push(W),
				Err(E) => log::warn!("quick search: Start menu folder {} not watched: {E}", Dir.display()),
			}
		}
		Out
	});
}

fn invalidate_apps() {

	if APPS_DIRTY.swap(true, std::sync::atomic::Ordering::AcqRel) {
		return;
	}
	std::thread::Builder::new()
		.name("quick-search-refresh-apps".into())
		.spawn(|| {
			let Before = apps_if_read();
			if let Some(Now) = refresh_apps_now()
				&& Before.is_none_or(|B| *B != *Now)
			{
				tell_apps_changed();
			}
			for Wait in START_MENU_REREADS {
				std::thread::sleep(Wait);
				read_apps_once_more();
			}
		})
		.ok();

}

const START_MENU_REREADS: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(3), Duration::from_secs(9)];

fn read_apps_once_more() {

	let _one = LISTING.lock().unwrap();
	let Ok(L) = read_apps() else { return };
	if L.is_empty() {
		return;
	}
	if apps_if_read().is_some_and(|Old| *Old == L) {
		return;
	}
	keep_apps(L);
	tell_apps_changed();

}

fn keep_apps(L: Vec<fw_win::apps::App>) -> Arc<Vec<fw_win::apps::App>> {

	let List = Arc::new(L);
	let Before = APPS.lock().unwrap().replace((Instant::now(), List.clone()));
	if !List.is_empty() && Before.is_none_or(|(_, B)| *B != *List) {
		save_apps(&List);
	}
	List

}

fn apps_path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("apps.json"))
}

fn save_apps(List: &[fw_win::apps::App]) {

	let Some(path) = apps_path() else { return };
	static WRITE: Mutex<()> = Mutex::new(());
	let _g = WRITE.lock().unwrap();
	let Tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
	if let Err(E) = std::fs::write(&Tmp, apps_to_json(List)).and_then(|()| std::fs::rename(&Tmp, &path)) {
		log::warn!("quick search: the list of apps was not saved: {E}");
	}

}

fn saved_apps() -> Option<Vec<fw_win::apps::App>> {
	apps_from_json(&std::fs::read(apps_path()?).ok()?)
}

fn apps_to_json(List: &[fw_win::apps::App]) -> Vec<u8> {

	let Pairs: Vec<(&str, &str)> = List.iter().map(|A| (A.name.as_str(), A.id.as_str())).collect();
	serde_json::to_vec(&Pairs).unwrap_or_default()

}

fn apps_from_json(Json: &[u8]) -> Option<Vec<fw_win::apps::App>> {

	let Pairs: Vec<(String, String)> = serde_json::from_slice(Json).ok()?;
	let List: Vec<_> = Pairs.into_iter().map(|(Name, Id)| fw_win::apps::App { name: Name, id: Id }).collect();
	(!List.is_empty()).then_some(List)

}

fn apps_from_last_run() -> Option<Arc<Vec<fw_win::apps::App>>> {

	let Saved = Arc::new(saved_apps()?);
	let mut Held = APPS.lock().unwrap();
	if let Some((_, List)) = Held.as_ref() {
		return Some(List.clone());
	}
	*Held = Some((Instant::now(), Saved.clone()));
	drop(Held);
	std::thread::spawn(read_apps_once_more);
	Some(Saved)

}

static APPS_LISTENERS: Mutex<Vec<futures::channel::mpsc::UnboundedSender<()>>> = Mutex::new(Vec::new());

#[cfg(windows)]
pub(crate) fn apps_changed() -> futures::channel::mpsc::UnboundedReceiver<()> {

	let (Tx, Rx) = futures::channel::mpsc::unbounded();
	APPS_LISTENERS.lock().unwrap().push(Tx);
	Rx

}

fn tell_apps_changed() {

	log::info!("quick search: the Start menu changed, All apps read again ({} apps)", apps_if_read().map_or(0, |l| l.len()));
	APPS_LISTENERS.lock().unwrap().retain(|Tx| Tx.unbounded_send(()).is_ok());

}

fn refresh_apps_now() -> Option<Arc<Vec<fw_win::apps::App>>> {

	let _one = LISTING.lock().unwrap();
	if !APPS_DIRTY.load(std::sync::atomic::Ordering::Acquire)
		&& let Some((At, List)) = APPS.lock().unwrap().clone()
		&& At.elapsed() <= APPS_STALE
	{
		return Some(List);
	}
	match read_apps() {
		Ok(L) if !L.is_empty() => {
			let List = keep_apps(L);
			APPS_DIRTY.store(false, std::sync::atomic::Ordering::Release);
			Some(List)
		}
		_ => None,
	}

}

fn read_apps() -> anyhow::Result<Vec<fw_win::apps::App>> {

	let Asked = Instant::now();
	let Read = ask_shell_for_apps();
	match &Read {
		Ok(L) => log::info!("quick search: All apps read in {} ms ({} apps)", Asked.elapsed().as_millis(), L.len()),
		Err(E) => log::warn!("quick search: All apps not read after {} ms: {E}", Asked.elapsed().as_millis()),
	}
	Read

}

fn ask_shell_for_apps() -> anyhow::Result<Vec<fw_win::apps::App>> {

	if crate::background::DOCK_PROCESS.load(std::sync::atomic::Ordering::Relaxed) {
		let Limit = Duration::from_secs(20);
		return fw_win::sta::call(Limit, fw_win::apps::list).unwrap_or_else(|| anyhow::bail!("the shell did not list the apps in {Limit:?}"));
	}
	fw_win::apps::list()

}

pub(crate) fn apps_if_read() -> Option<Arc<Vec<fw_win::apps::App>>> {
	APPS.lock().ok()?.as_ref().map(|(_, L)| L.clone())
}

pub(crate) fn apps() -> Arc<Vec<fw_win::apps::App>> {

	ensure_apps_watches();
	let Dirty = APPS_DIRTY.load(std::sync::atomic::Ordering::Acquire);
	let Cached = APPS.lock().unwrap().clone();
	match Cached {
		Some((At, List)) if !Dirty => {
			if At.elapsed() > APPS_STALE {
				*APPS.lock().unwrap() = Some((Instant::now(), List.clone()));
				std::thread::spawn(|| {
					if let Ok(L) = read_apps() {
						keep_apps(L);
					}
				});
			}
			List
		}
		Some((_, Fallback)) => refresh_apps_now().unwrap_or(Fallback),
		None => apps_from_last_run().or_else(refresh_apps_now).unwrap_or_else(|| Arc::new(Vec::new())),
	}

}

#[derive(Debug, Clone, PartialEq)]
pub struct Bookmark {
	pub name: String,
	pub url: String,
}

static BOOKMARKS: Mutex<Option<(Vec<(PathBuf, Option<SystemTime>)>, Arc<Vec<Bookmark>>)>> = Mutex::new(None);

fn bookmark_files() -> Vec<PathBuf> {

	static FILES: Mutex<Option<(Instant, Vec<PathBuf>)>> = Mutex::new(None);
	if let Some((At, F)) = FILES.lock().unwrap().as_ref() {
		if At.elapsed() < Duration::from_secs(30) {
			return F.clone();
		}
	}
	let F = find_bookmark_files();
	*FILES.lock().unwrap() = Some((Instant::now(), F.clone()));
	F

}

fn find_bookmark_files() -> Vec<PathBuf> {

	let Some(Local) = dirs::data_local_dir() else { return Vec::new() };
	let mut Out = Vec::new();
	for Browser in ["Google\\Chrome", "Microsoft\\Edge"] {
		let Root = Local.join(Browser).join("User Data");
		let Profiles: Vec<String> = std::fs::read(Root.join("Local State"))
			.ok()
			.and_then(|B| serde_json::from_slice::<serde_json::Value>(&B).ok())
			.and_then(|V| V.pointer("/profile/info_cache").and_then(|c| c.as_object()).map(|O| O.keys().cloned().collect()))
			.unwrap_or_else(|| vec!["Default".to_string()]);
		for P in Profiles {
			let F = Root.join(P).join("Bookmarks");
			if F.is_file() {
				Out.push(F);
			}
		}
	}
	Out

}

fn collect_urls(Node: &serde_json::Value, Out: &mut Vec<Bookmark>) {
	match Node.get("type").and_then(|t| t.as_str()) {
		Some("url") => {
			let Url = Node.get("url").and_then(|U| U.as_str()).unwrap_or("");
			if Url.starts_with("https://") || Url.starts_with("http://") {
				let Name = Node.get("name").and_then(|N| N.as_str()).unwrap_or("").trim();
				Out.push(Bookmark { name: if Name.is_empty() { Url.to_string() } else { Name.to_string() }, url: Url.to_string() });
			}
		}
		_ => {
			if let Some(Children) = Node.get("children").and_then(|c| c.as_array()) {
				for c in Children {
					collect_urls(c, Out);
				}
			}
		}
	}
}

pub fn parse_bookmarks(Json: &[u8]) -> Vec<Bookmark> {

	let mut Out = Vec::new();
	if let Ok(V) = serde_json::from_slice::<serde_json::Value>(Json) {
		if let Some(Roots) = V.get("roots").and_then(|r| r.as_object()) {
			for Root in Roots.values().filter(|r| r.is_object()) {
				collect_urls(Root, &mut Out);
			}
		}
	}
	Out

}

fn bookmarks() -> Arc<Vec<Bookmark>> {

	let Files: Vec<(PathBuf, Option<SystemTime>)> =
		bookmark_files().into_iter().map(|F| { let M = std::fs::metadata(&F).ok().and_then(|M| M.modified().ok()); (F, M) }).collect();
	if let Some((Stamp, List)) = BOOKMARKS.lock().unwrap().as_ref() {
		if *Stamp == Files {
			return List.clone();
		}
	}
	let mut All = Vec::new();
	for (F, _) in &Files {
		if let Ok(B) = std::fs::read(F) {
			All.extend(parse_bookmarks(&B));
		}
	}
	let mut Seen = std::collections::HashSet::new();
	All.retain(|B| Seen.insert(B.url.clone()));
	let List = Arc::new(All);
	*BOOKMARKS.lock().unwrap() = Some((Files, List.clone()));
	List

}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Use {
	count: u32,
	last: u64,
	title: String,
	detail: String,
	target: Target,
}

#[derive(Default)]
struct Usage {
	map: HashMap<String, Use>,
	picks: Picks,
	loaded: bool,
	stamps: [Option<SystemTime>; 2],
}

static USAGE: std::sync::LazyLock<Mutex<Usage>> = std::sync::LazyLock::new(|| Mutex::new(Usage::default()));

fn usage_path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("quicksearch.json"))
}

fn now_secs() -> u64 {
	SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |D| D.as_secs())
}

#[cfg(windows)]
pub(crate) fn reload_usage() {
	USAGE.lock().unwrap().loaded = false;
}

fn file_stamp(path: Option<PathBuf>) -> Option<SystemTime> {
	path.and_then(|P| std::fs::metadata(P).ok()).and_then(|M| M.modified().ok())
}

fn with_store<R>(F: impl FnOnce(&mut Usage) -> R) -> R {

	let mut U = USAGE.lock().unwrap();
	let Stamps = [file_stamp(usage_path()), file_stamp(picks_path())];
	if !U.loaded || U.stamps != Stamps {
		U.loaded = true;
		U.stamps = Stamps;
		U.map.clear();
		if let Some(Text) = usage_path().and_then(|P| std::fs::read(P).ok()) {
			let Raw: HashMap<String, serde_json::Value> = serde_json::from_slice(&Text).unwrap_or_default();
			U.map = Raw.into_iter().filter_map(|(K, V)| serde_json::from_value(V).ok().map(|U| (K, U))).collect();
		}
		U.picks = picks_path().and_then(|P| std::fs::read(P).ok()).map(|Text| parse_picks(&Text)).unwrap_or_default();
	}
	F(&mut U)

}

fn with_usage<R>(F: impl FnOnce(&mut HashMap<String, Use>) -> R) -> R {
	with_store(|U| F(&mut U.map))
}

fn boost(U: &Use) -> i32 {

	let Days = now_secs().saturating_sub(U.last) as f64 / 86_400.0;
	let Recency = 1.0 / (1.0 + Days / 14.0);
	((U.count as f64).ln_1p() * 60.0 * Recency).min(240.0) as i32

}

pub(crate) fn remember_for(Query: &str, item: &Item) {

	if item.section == Section::Web && matches!(item.target, Target::Url { .. }) {
		return;
	}
	remember(item);
	remember_pick(Query, &item.target);

}

pub(crate) fn remember(item: &Item) {

	if matches!(item.target, Target::Web { .. } | Target::Calc { .. }) {
		return;
	}
	let Key = item.target.key();
	let Snapshot = with_usage(|M| {
		let E = M.entry(Key).or_insert_with(|| Use { count: 0, last: 0, title: item.title.clone(), detail: item.detail.clone(), target: item.target.clone() });
		E.count += 1;
		E.last = now_secs();
		E.title = item.title.clone();
		E.detail = item.detail.clone();
		if M.len() > 600 {
			let mut V: Vec<(String, i32, u64)> = M.iter().map(|(K, U)| (K.clone(), boost(U), U.last)).collect();
			V.sort_by_key(|(_, B, Last)| (*B, *Last));
			for (K, _, _) in V.into_iter().take(M.len() - 500) {
				M.remove(&K);
			}
		}
		serde_json::to_vec(M).ok()
	});
	if let (Some(Bytes), Some(path)) = (Snapshot, usage_path()) {
		std::thread::spawn(move || {
			static WRITE: Mutex<()> = Mutex::new(());
			let _g = WRITE.lock().unwrap();
			let Tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
			if std::fs::write(&Tmp, Bytes).is_ok() {
				let _ = std::fs::rename(&Tmp, &path);
			}
		});
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct Pick {
	count: u32,
	last: u64,
}

pub(crate) type Picks = HashMap<String, HashMap<String, Pick>>;

const MAX_PICK_QUERIES: usize = 400;
const MAX_PICKS_PER_QUERY: usize = 6;

const BEST_MIN: f64 = 0.5;

fn picks_path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("quicksearch-picks.json"))
}

pub(crate) fn parse_picks(Json: &[u8]) -> Picks {

	let Raw: HashMap<String, serde_json::Value> = serde_json::from_slice(Json).unwrap_or_default();
	Raw.into_iter().filter_map(|(Q, V)| serde_json::from_value::<HashMap<String, Pick>>(V).ok().map(|M| (Q, M))).filter(|(_, M)| !M.is_empty()).collect()

}

pub(crate) fn pick_query(Query: &str) -> String {
	fold(Query.trim()).chars().take(48usize).collect()
}

pub(crate) fn note_pick(Picks: &mut Picks, Query: &str, Key: &str, Now: u64) -> bool {

	let Q = pick_query(Query);
	if Q.is_empty() {
		return false;
	}
	let Chosen = Picks.entry(Q).or_default();
	let P = Chosen.entry(Key.to_string()).or_insert(Pick { count: 0, last: 0 });
	P.count = P.count.saturating_add(1);
	P.last = Now;
	while Chosen.len() > MAX_PICKS_PER_QUERY {
		let Some(Weakest) = Chosen.iter().filter(|(K, _)| K.as_str() != Key).min_by_key(|(_, P)| (P.count, P.last)).map(|(K, _)| K.clone()) else { break };
		Chosen.remove(&Weakest);
	}
	if Picks.len() > MAX_PICK_QUERIES {
		let mut ByAge: Vec<(u64, String)> = Picks.iter().map(|(Q, M)| (M.values().map(|P| P.last).max().unwrap_or(0), Q.clone())).collect();
		ByAge.sort();
		for (_, Q) in ByAge.into_iter().take(Picks.len() - MAX_PICK_QUERIES * 9 / 10) {
			Picks.remove(&Q);
		}
	}
	true

}

pub(crate) fn pick_weights(Picks: &Picks, Q: &str, Now: u64) -> HashMap<String, f64> {

	let mut Out: HashMap<String, f64> = HashMap::new();
	if Q.is_empty() {
		return Out;
	}
	for (Typed, Chosen) in Picks {
		let Closeness = if Typed == Q {
			1.0
		} else if Typed.starts_with(Q) {
			0.6f64
		} else if Q.starts_with(Typed.as_str()) {
			0.4f64
		} else {
			continue;
		};
		for (Key, P) in Chosen {
			let Days = Now.saturating_sub(P.last) as f64 / 86_400.0;
			*Out.entry(Key.clone()).or_default() += Closeness * P.count as f64 * 0.5f64.powf(Days / 60.0f64);
		}
	}
	Out

}

pub(crate) fn pick_points(Weight: f64) -> i32 {
	(Weight.max(0.0).ln_1p() * 400.0).min(800.0) as i32
}

#[cfg(any(windows, test))]
fn best_key(Weights: &HashMap<String, f64>) -> Option<&String> {
	Weights.iter().filter(|(_, W)| **W >= BEST_MIN).max_by(|A, B| A.1.partial_cmp(B.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| B.0.cmp(A.0))).map(|(K, _)| K)
}

fn weights_for(Query: &str) -> HashMap<String, f64> {

	let Q = pick_query(Query);
	with_store(|U| pick_weights(&U.picks, &Q, now_secs()))

}

#[cfg(windows)]
pub(crate) fn best_is_a_file(Query: &str) -> bool {
	best_key(&weights_for(Query)).is_some_and(|K| K.starts_with("path:"))
}

pub(crate) fn remember_pick(Query: &str, Target: &Target) {

	if matches!(Target, Target::Web { .. } | Target::Calc { .. }) {
		return;
	}
	let Key = Target.key();
	let Snapshot = with_store(|U| note_pick(&mut U.picks, Query, &Key, now_secs()).then(|| serde_json::to_vec(&U.picks).ok()).flatten());
	if let (Some(Bytes), Some(path)) = (Snapshot, picks_path()) {
		std::thread::spawn(move || {
			static WRITE: Mutex<()> = Mutex::new(());
			let _g = WRITE.lock().unwrap();
			let Tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
			if std::fs::write(&Tmp, Bytes).is_ok() {
				let _ = std::fs::rename(&Tmp, &path);
			}
		});
	}

}

pub(crate) fn forget(Key: Option<&str>) {

	let (Usage, Picks) = with_store(|U| {
		forget_in(&mut U.map, &mut U.picks, Key);
		(serde_json::to_vec(&U.map).ok(), serde_json::to_vec(&U.picks).ok())
	});
	for (Bytes, path) in [(Usage, usage_path()), (Picks, picks_path())] {
		if let (Some(Bytes), Some(path)) = (Bytes, path) {
			std::thread::spawn(move || {
				static WRITE: Mutex<()> = Mutex::new(());
				let _g = WRITE.lock().unwrap();
				let Tmp = path.with_extension(format!("json.{}.forget.tmp", std::process::id()));
				if std::fs::write(&Tmp, Bytes).is_ok() {
					let _ = std::fs::rename(&Tmp, &path);
				}
			});
		}
	}

}

fn forget_in(Map: &mut HashMap<String, Use>, Picks: &mut Picks, Key: Option<&str>) {
	match Key {
		Some(K) => {
			Map.remove(K);
			for Choices in Picks.values_mut() {
				Choices.remove(K);
			}
			Picks.retain(|_, Choices| !Choices.is_empty());
		}
		None => {
			Map.clear();
			Picks.clear();
		}
	}
}

pub fn fold(S: &str) -> String {
	fw_core::entry::fold_search(S)
}

pub fn score(Name: &str, Q: &str) -> Option<i32> {
	score_with(Name, Q, false)
}

pub(crate) fn score_with(Name: &str, Q: &str, Initials: bool) -> Option<i32> {
	score_folded(&fold(Name), Q, Initials)
}

pub(crate) fn score_folded(N: &str, Q: &str, Initials: bool) -> Option<i32> {

	if Q.is_empty() {
		return Some(0);
	}
	let Short = (40 - N.chars().count() as i32).max(0);
	if N == Q {
		return Some(1000);
	}
	if N.starts_with(Q) {
		return Some(800 + Short);
	}
	let IsStart = |I: usize| I == 0 || !N[..I].chars().last().is_some_and(char::is_alphanumeric);
	if let Some(I) = N.match_indices(Q).map(|(I, _)| I).find(|&I| IsStart(I)) {
		let _ = I;
		return Some(600 + Short);
	}
	if let Some(I) = N.find(Q) {
		return Some(400 - (I as i32).min(100) + Short / 2);
	}
	if Initials {
		let Starts: Vec<char> = N.char_indices().filter(|(I, _)| IsStart(*I)).map(|(_, c)| c).collect();
		let mut It = Starts.iter();
		if Q.chars().all(|Qc| It.any(|&c| c == Qc)) && Q.chars().count() >= 2 {
			return Some(300 + Short / 2);
		}
	}
	if Q.chars().any(char::is_whitespace) {
		let Want: Vec<char> = Q.chars().filter(|c| !c.is_whitespace()).collect();
		if Want.len() >= 2 {
			let mut Flat: Vec<char> = Vec::new();
			let mut WordStart: Vec<bool> = Vec::new();
			let mut AfterSeparator = true;
			for c in N.chars() {
				if c.is_alphanumeric() {
					Flat.push(c);
					WordStart.push(AfterSeparator);
					AfterSeparator = false;
				} else {
					AfterSeparator = true;
				}
			}
			if Flat.windows(Want.len()).enumerate().any(|(I, W)| WordStart[I] && W == Want.as_slice()) {
				return Some(200 + Short / 2);
			}
		}
	}
	None

}

pub(crate) fn file_score(Name: &str, Q: &str) -> Option<i32> {
	score(Name, Q).or_else(|| {
		let N = fold(Name);
		let mut Words = Q.split_whitespace();
		(Q.contains(char::is_whitespace) && Words.all(|W| N.contains(W))).then(|| 100 + (40 - N.chars().count() as i32).max(0) / 2)
	})
}

fn index_query(Query: &str) -> &str {

	let Query = Query.trim();
	if Query.contains(['*', '?']) || fw_core::namefilter::has_ext_word(Query) {
		return Query;
	}
	Query.split_whitespace().rev().max_by_key(|W| W.chars().count()).unwrap_or(Query)

}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Target {
	App { id: String, name: String },
	Path { path: PathBuf, dir: bool },
	Url { url: String },
	Web { query: String },
	Setting { launch: String, name: String },
	Calc { result: String },
	RecycleBin,
}

impl Target {
	pub(crate) fn key(&self) -> String {
		match self {
			Target::App { id: Id, .. } => format!("app:{Id}"),
			Target::Path { path, .. } => format!("path:{}", path.to_string_lossy().to_lowercase()),
			Target::Url { url: Url } => format!("url:{Url}"),
			Target::Web { query: Query } => format!("web:{Query}"),
			Target::Setting { launch: Launch, name: Name } => format!("setting:{Launch}:{}", Name.to_lowercase()),
			Target::Calc { result: Result } => format!("calc:{Result}"),
			Target::RecycleBin => "recycle-bin".to_string(),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
	Recent,
	Calc,
	Best,
	Apps,
	Settings,
	Files,
	Bookmarks,
	Web,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
	pub target: Target,
	pub title: String,
	pub detail: String,
	pub section: Section,
	pub score: i32,
}

pub struct Found {
	pub items: Vec<Item>,
	pub index_building: bool,
	pub index_off: bool,
}

pub(crate) fn web_url(Engine: WebSearch, Q: &str) -> String {

	let Enc: String = Q
		.bytes()
		.map(|B| match B {
			b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (B as char).to_string(),
			b' ' => "+".to_string(),
			_ => format!("%{B:02X}"),
		})
		.collect();
	match Engine {
		WebSearch::Google => format!("https://www.google.com/search?q={Enc}"),
		WebSearch::Bing => format!("https://www.bing.com/search?q={Enc}"),
		WebSearch::DuckDuckGo => format!("https://duckduckgo.com/?q={Enc}"),
		WebSearch::Brave => format!("https://search.brave.com/search?q={Enc}"),
		WebSearch::Yandex => format!("https://yandex.com/search/?text={Enc}"),
	}

}

pub(crate) fn engine_name(Engine: WebSearch) -> &'static str {
	match Engine {
		WebSearch::Google => "Google",
		WebSearch::Bing => "Bing",
		WebSearch::DuckDuckGo => "DuckDuckGo",
		WebSearch::Brave => "Brave Search",
		WebSearch::Yandex => "Yandex",
	}
}

pub(crate) fn file_name(P: &Path) -> String {
	P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| P.to_string_lossy().into_owned())
}

fn direct_web_url(Query: &str) -> Option<String> {

	let Query = Query.trim();
	if Query.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
		return None;
	}
	let InferredScheme = Query.get(..4).is_some_and(|Prefix| Prefix.eq_ignore_ascii_case("www."));
	let Url = if InferredScheme {
		format!("https://{Query}")
	} else {
		let (Scheme, _) = Query.split_once("://")?;
		if !Scheme.eq_ignore_ascii_case("http") && !Scheme.eq_ignore_ascii_case("https") {
			return None;
		}
		Query.to_string()
	};
	let Uri = Url.parse::<ureq::http::Uri>().ok()?;
	let Authority = Uri.authority()?;
	let host = Authority.host();
	if Authority.as_str().contains('@')
		|| !host.chars().any(|c| c.is_ascii_alphanumeric())
		|| (host.len() < Authority.as_str().len() && Authority.port_u16().is_none())
		|| (InferredScheme && host.eq_ignore_ascii_case("www."))
	{
		return None;
	}
	Some(Url)

}

fn expand_percent_vars(S: &str) -> std::borrow::Cow<'_, str> {

	if !S.contains('%') {
		return std::borrow::Cow::Borrowed(S);
	}
	let mut Out = String::new();
	let mut Rest = S;
	while let Some(Start) = Rest.find('%') {
		Out.push_str(&Rest[..Start]);
		let After = &Rest[Start + 1..];
		match After.find('%').map(|End| (End, std::env::var(&After[..End]))) {
			Some((End, Ok(Value))) if End > 0 => {
				Out.push_str(&Value);
				Rest = &After[End + 1..];
			}
			_ => {
				Out.push('%');
				Rest = After;
			}
		}
	}
	Out.push_str(Rest);
	std::borrow::Cow::Owned(Out)

}

fn direct_file_path(Query: &str) -> Option<Item> {

	let Query = Query.trim();
	let Query = Query.strip_prefix('"').and_then(|path| path.strip_suffix('"'))
		.or_else(|| Query.strip_prefix('\'').and_then(|path| path.strip_suffix('\'')))
		.unwrap_or(Query);
	let Query = expand_percent_vars(Query);
	let path = Path::new(&*Query);
	if !path.is_absolute() || !matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_))) {
		return None;
	}
	let Metadata = std::fs::metadata(path).ok()?;
	if !Metadata.is_file() && !Metadata.is_dir() {
		return None;
	}
	Some(Item {
		title: file_name(path),
		detail: path.parent().map(|Parent| Parent.display().to_string()).unwrap_or_default(),
		target: Target::Path { path: path.to_path_buf(), dir: Metadata.is_dir() },
		section: Section::Files,
		score: 0,
	})

}

fn search(Query: &str, Engine: WebSearch, WithBookmarks: bool, IndexOn: bool, ShowRecent: bool) -> Found {

	if let Some(Url) = direct_web_url(Query) {
		let item = Item { title: Url.clone(), detail: t!("Tarayıcıda aç").to_string(), target: Target::Url { url: Url }, section: Section::Web, score: 0 };
		return Found { items: vec![item], index_building: false, index_off: false };
	}
	if let Some(item) = direct_file_path(Query) {
		return Found { items: vec![item], index_building: false, index_off: false };
	}
	if fold(Query.trim()).is_empty() {
		return Found { items: if ShowRecent { recent() } else { Vec::new() }, index_building: false, index_off: false };
	}
	let Local = search_local(Query, Engine, WithBookmarks);
	let mut Files = search_files(Query, IndexOn);
	let Answer = crate::calc::answer(Query);
	if Answer.is_some() && Query.contains('*') {
		Files.items.clear();
	}
	let mut Items = merge(Query, Local, Files.items);
	if let Some(Result) = Answer {
		Items.insert(0, calc_item(Result));
	}
	Found { items: Items, index_building: Files.index_building, index_off: Files.index_off }

}

pub(crate) fn calc_item(Result: String) -> Item {
	Item { title: Result.clone(), detail: t!("Panoya kopyala").to_string(), target: Target::Calc { result: Result }, section: Section::Calc, score: 0 }
}

fn still_installed(Id: &str, Installed: &[fw_win::apps::App]) -> bool {
	Installed.is_empty() || Installed.iter().any(|A| A.id.eq_ignore_ascii_case(Id))
}

pub(crate) fn recent() -> Vec<Item> {

	let Used: HashMap<String, Use> = with_usage(|M| M.clone());
	let mut V: Vec<&Use> = Used.values().filter(|U| !matches!(U.target, Target::Web { .. })).collect();
	V.sort_by_key(|U| std::cmp::Reverse(boost(U)));
	let Installed = apps();
	V.into_iter()
		.filter(|U| !matches!(&U.target, Target::Path { path, .. } if !path.exists()))
		.filter(|U| match &U.target {
			Target::App { id: Id, .. } => still_installed(Id, &Installed),
			_ => true,
		})
		.take(8)
		.map(|U| Item { target: U.target.clone(), title: U.title.clone(), detail: U.detail.clone(), section: Section::Recent, score: 0 })
		.collect()

}

fn list_within(Limit: Duration, Read: impl FnOnce() -> Vec<Item> + Send + 'static) -> Option<Vec<Item>> {

	let (Tx, Rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let _ = Tx.send(Read());
	});
	Rx.recv_timeout(Limit).ok()

}

fn recycle_bin_item(Q: &str, Lift: &impl Fn(&Target) -> i32) -> Option<Item> {

	let Title = t!("Geri dönüşüm kutusu");
	let S = [Title, "Recycle Bin", "Geri dönüşüm kutusu"].iter().filter_map(|Name| score_with(Name, Q, true)).max()?;
	let Target = Target::RecycleBin;
	Some(Item { score: S + Lift(&Target), title: Title.to_string(), detail: t!("Klasör").to_string(), section: Section::Apps, target: Target })

}

fn app_score(Id: &str, Name: &str, Q: &str) -> Option<i32> {

	let ByFile = crate::run_names::app_file_stem(Id).and_then(|Stem| score(&Stem, Q));
	let ByKnown = crate::run_names::known_names(Id).iter().filter_map(|Known| score(Known, Q)).max();
	score_with(Name, Q, true).max(ByFile.max(ByKnown).map(|S| S - 60i32))

}

pub(crate) fn search_local(Query: &str, Engine: WebSearch, WithBookmarks: bool) -> Vec<Item> {

	let Q = fold(Query.trim());
	let (_, Lift) = lifts(Query);
	let mut Items = Vec::new();
	let Listed = apps();
	let mut A: Vec<Item> = Listed
		.iter()
		.filter_map(|app| {
			let t = Target::App { id: app.id.clone(), name: app.name.clone() };
			let S = app_score(&app.id, &app.name, &Q)?;
			Some(Item { score: S + Lift(&t), title: app.name.clone(), detail: String::new(), section: Section::Apps, target: t })
		})
		.collect();
	if let Some(Exe) = crate::run_names::resolve(Query.trim()) {
		let Wanted = crate::run_names::stem_of(Query.trim());
		let AnAppIsIt = Listed.iter().any(|app| crate::run_names::app_file_stem(&app.id).is_some_and(|S| S == Wanted) || crate::run_names::known_names(&app.id).contains(&Wanted.as_str()));
		if !AnAppIsIt {
			let folder = Exe.parent().map(|D| D.display().to_string()).unwrap_or_default();
			let t = Target::Path { path: Exe.clone(), dir: false };
			A.push(Item { score: 990i32 + Lift(&t), title: file_name(&Exe), detail: format!("{} · {folder}", t!("Komut")), section: Section::Apps, target: t });
		}
	}
	A.sort_by_key(|I| std::cmp::Reverse(I.score));
	Items.extend(A.into_iter().take(4usize));
	if let Some(item) = recycle_bin_item(&Q, &Lift) {
		Items.push(item);
	}
	Items.extend(crate::settings_rows::find(&Q, &Lift));
	if WithBookmarks {
		let mut B: Vec<Item> = bookmarks()
			.iter()
			.filter_map(|Bm| {
				let host = Bm.url.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("").trim_start_matches("www.");
				let S = score(&Bm.name, &Q).or_else(|| score(host, &Q).map(|S| S - 100))?;
				let t = Target::Url { url: Bm.url.clone() };
				Some(Item { score: S + Lift(&t), title: Bm.name.clone(), detail: host.to_string(), section: Section::Bookmarks, target: t })
			})
			.collect();
		B.sort_by_key(|I| std::cmp::Reverse(I.score));
		Items.extend(B.into_iter().take(3usize));
	}
	Items.push(Item {
		target: Target::Web { query: Query.trim().to_string() },
		title: Query.trim().to_string(),
		detail: engine_name(Engine).to_string(),
		section: Section::Web,
		score: 0,
	});
	Items

}

pub(crate) struct FilesFound {
	pub items: Vec<Item>,
	pub index_building: bool,
	pub index_off: bool,
}

static INCLUDE_HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static FILE_RESULT_LIMIT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(DEFAULT_FILE_RESULT_LIMIT);

pub(crate) fn set_file_search_options(IncludeHidden: bool, ResultLimit: usize) {

	INCLUDE_HIDDEN.store(IncludeHidden, std::sync::atomic::Ordering::Relaxed);
	FILE_RESULT_LIMIT.store(ResultLimit, std::sync::atomic::Ordering::Relaxed);

}

pub(crate) fn search_files(Query: &str, IndexOn: bool) -> FilesFound {

	let Limit = FILE_RESULT_LIMIT.load(std::sync::atomic::Ordering::Relaxed);
	let Q = fold(Query.trim());
	let (Used, Lift) = lifts(Query);
	let mut IndexBuilding = false;
	let Status = fw_win::indexer::status();
	let IndexOff = !IndexOn;
	if IndexOn && Status.is_empty() {
		IndexBuilding = true;
	}
	let Glob = Query.contains(['*', '?']);
	let mut Hits: Vec<(i32, PathBuf)> = Vec::new();
	let mut Seen = std::collections::HashSet::new();
	let mut Add = |P: PathBuf, Hits: &mut Vec<(i32, PathBuf)>| {
		if !Seen.insert(P.clone()) {
			return;
		}
		let S = if Glob { Some(500) } else { file_score(&file_name(&P), &Q) };
		if let Some(S) = S {
			let Depth = P.components().count() as i32;
			Hits.push((S - Depth * 4, P));
		}
	};
	for (Root, State, _, _) in Status {
		match State {
			fw_win::indexer::State::Ready => {}
			fw_win::indexer::State::Building => {
				IndexBuilding = true;
				continue;
			}
			_ => continue,
		}
		let Rank = |Name: &str| if Glob { Some(500) } else { file_score(Name, &Q) };
		let Hidden = INCLUDE_HIDDEN.load(std::sync::atomic::Ordering::Relaxed);
		if let Some(Found) = fw_win::indexer::search_ranked(index_query(Query), &Root, Hidden, MAX_FILE_RESULT_LIMIT, &Rank) {
			for (_, P) in Found {
				Add(P, &mut Hits);
			}
		}
	}
	for path in matching_history(&Used, Query) {
		if path.exists() {
			Add(path.clone(), &mut Hits);
		}
	}
	let mut F: Vec<Item> = Hits
		.into_iter()
		.map(|(S, P)| {
			let Target = Target::Path { path: P.clone(), dir: false };
			Item { score: S + Lift(&Target), title: file_name(&P), detail: P.parent().map(|D| D.display().to_string()).unwrap_or_default(), section: Section::Files, target: Target }
		})
		.collect();
	F.sort_by_key(|I| std::cmp::Reverse(I.score));
	F.truncate(Limit);
	for I in &mut F {
		if let Target::Path { path, dir: Dir } = &mut I.target {
			*Dir = std::fs::metadata(&*path).is_ok_and(|M| M.is_dir());
		}
	}
	FilesFound { items: F, index_building: IndexBuilding, index_off: IndexOff }

}

fn matching_history<'a>(Used: &'a HashMap<String, Use>, Query: &str) -> impl Iterator<Item = &'a PathBuf> {

	let Q = fold(Query.trim());
	let Glob = Query.contains(['*', '?']).then(|| fw_win::search::name_matcher(Query));
	Used.values().filter_map(move |U| match &U.target {
		Target::Path { path, .. } => {
			let Name = file_name(path);
			Glob.as_ref().map_or_else(|| file_score(&Name, &Q).is_some(), |Matches| Matches(&Name)).then_some(path)
		}
		_ => None,
	})

}

fn lifts(Query: &str) -> (HashMap<String, Use>, impl Fn(&Target) -> i32) {

	let Q = pick_query(Query);
	let (Used, Weights) = with_store(|U| (U.map.clone(), pick_weights(&U.picks, &Q, now_secs())));
	let Counts = Used.clone();
	(Used, move |t: &Target| {
		let Key = t.key();
		Counts.get(&Key).map_or(0, boost) + Weights.get(&Key).map_or(0, |W| pick_points(*W))
	})

}

pub(crate) fn merge(Query: &str, Local: Vec<Item>, Files: Vec<Item>) -> Vec<Item> {
	merge_with(&weights_for(Query), Local, Files)
}

pub(crate) fn merge_with(Weights: &HashMap<String, f64>, Local: Vec<Item>, Files: Vec<Item>) -> Vec<Item> {

	let mut All = Local;
	All.extend(Files);
	let Best = All
		.iter()
		.enumerate()
		.filter(|(_, I)| !matches!(I.target, Target::Web { .. }))
		.filter_map(|(Ix, I)| Weights.get(&I.target.key()).map(|W| (Ix, *W, I.score)))
		.filter(|(_, W, _)| *W >= BEST_MIN)
		.max_by(|A, B| A.1.partial_cmp(&B.1).unwrap_or(std::cmp::Ordering::Equal).then(A.2.cmp(&B.2)).then(B.0.cmp(&A.0)))
		.map(|(Ix, _, _)| Ix);
	if let Some(Ix) = Best {
		All[Ix].section = Section::Best;
	}
	All.sort_by_key(|I| I.section);
	All

}

struct Host {
	window: Option<WindowHandle<QuickSearch>>,
	images: Option<Entity<ImageCache>>,
}
impl Global for Host {}

fn host(Cx: &mut App) -> &mut Host {

	if !Cx.has_global::<Host>() {
		Cx.set_global(Host { window: None, images: None });
	}
	Cx.global_mut::<Host>()

}

pub(crate) fn window_open(Cx: &App) -> bool {
	Cx.try_global::<Host>().and_then(|H| H.window).is_some_and(|H| Cx.windows().iter().any(|W| W.window_id() == H.window_id()))
}

pub fn close(Cx: &mut App) {
	if let Some(W) = host(Cx).window.take() {
		let Moved = W.update(Cx, |This, Window, Cx| {
			let Moved = This.moved_to(Window, Cx);
			Window.remove_window();
			Moved
		});
		if let Ok(Some(To)) = Moved {
			crate::settings::update(Cx, |S| S.quick_search_bar_moved = Some(To));
		}
	}
}

pub fn preview_closed(Cx: &mut App) {
	if let Some(W) = host(Cx).window {
		let _ = W.update(Cx, |This, _, _| fw_win::look::win::set_topmost(This.hwnd, true));
	}
}

fn search_background(Backdrop: BackdropPref, Glassy: bool, opaque: bool) -> WindowBackgroundAppearance {

	use WindowBackgroundAppearance::*;
	if opaque {
		return Opaque;
	}
	match Backdrop {
		BackdropPref::Acrylic => Blurred,
		BackdropPref::MicaAlt => MicaAltBackdrop,
		BackdropPref::Glass if Glassy => Transparent,
		BackdropPref::Mica | BackdropPref::Solid | BackdropPref::Glass => MicaBackdrop,
	}

}

fn blocked_by_fullscreen(AllowOverFullscreen: bool, ForegroundIsFullscreen: bool) -> bool {
	!AllowOverFullscreen && ForegroundIsFullscreen
}

pub fn toggle(Cx: &mut App) {

	if let Some(W) = host(Cx).window {
		if W.update(Cx, |_, _, _| ()).is_ok() {
			close(Cx);
			return;
		}
		host(Cx).window = None;
	}
	let AllowOverFullscreen = Cx.try_global::<Settings>().is_some_and(|S| S.quick_search_allow_fullscreen);
	if blocked_by_fullscreen(AllowOverFullscreen, fw_win::dock::fullscreen::foreground_is_fullscreen()) {
		log::info!("quick search: a full screen program is in front and the window stays closed");
		return;
	}
	let Images = match host(Cx).images.clone() {
		Some(I) => I,
		None => {
			let I = Cx.new(ImageCache::new);
			host(Cx).images = Some(I.clone());
			I
		}
	};
	let Work = fw_win::look::win::work_area_at_cursor();
	let Bar = Cx.try_global::<Settings>().is_some_and(|S| S.quick_search_bar);
	let (Origin, MaxH) = if Bar {
		let Moved = Cx.global::<Settings>().quick_search_bar_moved.unwrap_or_default();
		let (X, Y, MaxH) = bar_look::place(Work, Moved);
		(point(px(X - bar_look::MARGIN), px(Y - bar_look::MARGIN)), MaxH)
	} else {
		(point(px(Work[0] + (Work[2] - WIDTH) / 2.), px(Work[1] + Work[3] * 0.22)), (Work[3] * 0.78 - 24.).max(200.))
	};
	let ShowRecent = Cx.try_global::<Settings>().is_some_and(|S| S.quick_search_recent);
	let Ready = if Bar || !ShowRecent { None } else { list_within(FIRST_LIST_WAIT, recent) };
	let First = if Bar {
		size(px(bar_look::WIDTH + 2. * bar_look::MARGIN), px(bar_look::FIELD_H + 2. * bar_look::MARGIN))
	} else {
		size(px(WIDTH), px(first_height(MaxH, Ready.as_ref().map_or(0, Vec::len))))
	};
	let DisplayId = Cx
		.displays()
		.into_iter()
		.find(|D| {
			let B = D.visible_bounds();
			(f32::from(B.origin.x) - Work[0]).abs() < 2.0 && (f32::from(B.origin.y) - Work[1]).abs() < 2.0
		})
		.map(|D| D.id());
	let Test = std::env::var_os("FOLDWICK_QUICK_SEARCH_NOACTIVATE").is_some();
	let Backdrop = Cx.try_global::<Settings>().map_or(BackdropPref::Mica, Settings::backdrop_in_use);
	let Black = theme::black_popups();
	let Glassy = Backdrop == BackdropPref::Glass && crate::settings::glass_available() && !Black && !Bar;
	let opaque = (Black || theme::cleartype_solid()) && !Bar;
	let DrawnFirst = cfg!(windows) && !Bar && !Glassy && !Test;
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(Origin, First))),
		display_id: DisplayId,
		titlebar: None,
		focus: !Test,
		show: !DrawnFirst,
		kind: WindowKind::PopUp,
		is_movable: Bar,
		is_resizable: false,
		is_minimizable: false,
		window_background: if Bar { WindowBackgroundAppearance::Transparent } else { theme::window_material(search_background(Backdrop, Glassy, opaque)) },
		..Default::default()
	};
	match Cx.open_window_sync(Opts, move |Window, Cx| {
		let Hwnd = if Bar {
			let Hwnd = crate::look::window::hwnd_of(Window);
			#[cfg(windows)]
			fw_win::window::set_no_system_frame(Hwnd);
			Hwnd
		} else {
			theme::style_popup(Window, Cx, Palette::for_window(Window).dark, false)
		};
		if opaque {
			fw_win::window::set_rounded_no_border(Hwnd);
			if Black {
				fw_win::window::set_border_color(Hwnd, 0x0024_2424);
			}
		}
		crate::glass::keep_out_of_capture(Hwnd);
		#[cfg(windows)]
		fw_win::dock::searchmark::mark(Hwnd);
		if DrawnFirst {
			let Handle = Window.window_handle();
			Cx.spawn(async move |Cx| {
				if Handle.update(Cx, |_, _, _| ()).is_ok() {
					fw_win::window::set_cloaked(Hwnd, true);
					fw_win::window::bring_to_front(Hwnd);
					fw_win::window::set_cloaked(Hwnd, false);
				}
			})
			.detach();
		} else if !Test {
			fw_win::window::bring_to_front(Hwnd);
		}
		Cx.new(|Cx| QuickSearch::new(Images, Ready, MaxH, Glassy, Bar, Origin, Window, Cx))
	}) {
		Ok(W) => host(Cx).window = Some(W),
		Err(E) => log::warn!("quick search window: {E:#}"),
	}

}

struct DragPress {
	ix: usize,
	child: usize,
	item: Item,
	origin: Point<Pixels>,
	button: MouseButton,
}

pub struct QuickSearch {
	input: Entity<InputState>,
	images: Entity<ImageCache>,
	items: Vec<Item>,
	index_building: bool,
	index_off: bool,
	selected: usize,
	generation: u64,
	items_generation: u64,
	pending: Option<How>,
	menu_requested: bool,
	max_h: f32,
	scroll: ScrollHandle,
	reveal: bool,
	drag_press: Option<DragPress>,
	dragging: bool,
	suppress_click: bool,
	glass: Option<crate::glass_watch::PopupGlass>,
	hwnd: isize,
	bar: bool,
	opening: Option<Instant>,
	placed: Point<Pixels>,
	frame: Option<Point<Pixels>>,
	pointer: Option<Point<Pixels>>,
	_glass_watch: Option<Task<()>>,
	_search: Option<Task<()>>,
	_subs: Vec<Subscription>,
}

impl QuickSearch {
	#[allow(clippy::too_many_arguments)]
	fn new(Images: Entity<ImageCache>, Ready: Option<Vec<Item>>, MaxH: f32, Glassy: bool, Bar: bool, Asked: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Input = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Uygulama, dosya ya da web'de ara")));
		let mut Subs = vec![Cx.subscribe_in(&Input, Window, |This: &mut Self, _, ev: &InputEvent, _, Cx| {
			if let InputEvent::Change = ev {
				This.opening = None;
				This.run_search(Cx);
			}
		})];
		Subs.push(Cx.observe_window_activation(Window, |This, Window, Cx| {
			if !Window.is_window_active() {
				if This.dragging || fw_win::dnd::our_drag_running() {
					return;
				}
				let Wid = Window.window_handle().window_id();
				if crate::fluent_menu::is_open_for(Wid, Cx) {
					crate::fluent_menu::on_dismiss_for(Wid, close, Cx);
					return;
				}
				let Me = crate::look::window::hwnd_of(Window);
				Cx.spawn(async move |This, Cx| {
					let mut Front = 0;
					for _ in 0..4 {
						Cx.background_executor().timer(Duration::from_millis(120)).await;
						Front = fw_win::window::foreground();
						if Front != 0 {
							break;
						}
					}
					if fw_win::dnd::our_drag_running() || This.read_with(Cx, |Me, _| Me.dragging).unwrap_or(false) {
						return;
					}
					if stays_open(Me, Front) {
						log::info!("quick search: the foreground went away for a moment and came back: the window stays");
						return;
					}
					log::info!("quick search: the window lost the foreground to {} and closes", window_owner(Front));
					Cx.update(|Cx| {
						if host(Cx).window.is_some_and(|W| W.window_id() == Wid) {
							close(Cx);
						}
					});
				})
				.detach();
			}
		}));
		Subs.push(Cx.observe(&Images, |_, _, Cx| Cx.notify()));
		Input.update(Cx, |S, Cx| S.focus(Window, Cx));
		let Glass = Glassy.then(|| crate::glass_watch::PopupGlass::start_panel(crate::look::window::hwnd_of(Window), Palette::for_window(Window).dark));
		let GlassWatch = Glass.is_some().then(|| crate::glass_watch::watch(Cx, |This: &mut Self| This.glass.as_mut()));
		let mut This = Self {
			input: Input,
			images: Images,
			items: Vec::new(),
			index_building: false,
			index_off: false,
			selected: 0,
			generation: 0,
			items_generation: 0,
			pending: None,
			menu_requested: false,
			max_h: MaxH,
			scroll: ScrollHandle::new(),
			reveal: false,
			drag_press: None,
			dragging: false,
			suppress_click: false,
			glass: Glass,
			hwnd: crate::look::window::hwnd_of(Window),
			bar: Bar,
			opening: (Bar && crate::settings::animations()).then(Instant::now),
			placed: Asked,
			frame: None,
			pointer: None,
			_glass_watch: GlassWatch,
			_search: None,
			_subs: Subs,
		};
		match Ready {
			Some(Items) => This.items = Items,
			None => This.run_search(Cx),
		}
		This

	}

	fn corner(&self, Window: &Window) -> Point<Pixels> {

		#[cfg(windows)]
		if let Some(([L, t, ..], _)) = fw_win::window::rect(self.hwnd) {
			return point(px(L as f32 / Window.scale_factor()), px(t as f32 / Window.scale_factor()));
		}
		Window.bounds().origin

	}

	fn moved_to(&self, Window: &Window, Cx: &App) -> Option<[f32; 2]> {

		let At = self.corner(Window) + self.frame?;
		let Still = |A: Pixels, B: Pixels| (f32::from(A) - f32::from(B)).abs() < 2.;
		if Still(At.x, self.placed.x) && Still(At.y, self.placed.y) {
			return None;
		}
		let B = Window.display(Cx)?.visible_bounds();
		let Work = [B.origin.x, B.origin.y, B.size.width, B.size.height].map(f32::from);
		let (X, Y, _) = bar_look::place(Work, [0., 0.]);
		Some([f32::from(At.x) + bar_look::MARGIN - X, f32::from(At.y) + bar_look::MARGIN - Y].map(f32::round))

	}

	fn move_home(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Display) = Window.display(Cx) else { return };
		let B = Display.visible_bounds();
		let (X, Y, _) = bar_look::place([B.origin.x, B.origin.y, B.size.width, B.size.height].map(f32::from), [0., 0.]);
		let Home = point(px(X - bar_look::MARGIN), px(Y - bar_look::MARGIN));
		#[cfg(windows)]
		if let Some(([L, t, r, B], _)) = fw_win::window::rect(self.hwnd) {
			let By = (Home - self.corner(Window) - self.frame.unwrap_or_default()).map(|D| (f32::from(D) * Window.scale_factor()).round() as i32);
			let Hwnd = self.hwnd;
			Cx.spawn(async move |_, _| fw_win::window::place_quietly(Hwnd, [L + By.x, t + By.y, r + By.x, B + By.y])).detach();
		}
		self.placed = Home;
		#[cfg(not(windows))]
		{
			self.placed = self.corner(Window) + self.frame.unwrap_or_default();
		}
		Cx.defer(|Cx| crate::settings::update(Cx, |S| S.quick_search_bar_moved = None));

	}

	fn run_search(&mut self, Cx: &mut Context<Self>) {

		self.generation += 1;
		self.menu_requested = false;
		self.drag_press = None;
		let Generation = self.generation;
		let Query = self.input.read(Cx).value().to_string();
		let S = Cx.global::<Settings>();
		let (Engine, WithBookmarks, IndexOn, ShowRecent) = (S.web_search, S.quick_search_bookmarks, S.name_index, S.quick_search_recent);
		let Work = Cx.background_spawn(async move { search(&Query, Engine, WithBookmarks, IndexOn, ShowRecent) });
		self._search = Some(Cx.spawn(async move |This, Cx| {
			let Found = Work.await;
			let _ = This.update(Cx, |This, Cx| {
				if This.generation != Generation {
					return;
				}
				This.items = Found.items;
				This.index_building = Found.index_building;
				This.index_off = Found.index_off;
				This.items_generation = Generation;
				This.selected = 0;
				This.reveal = true;
				Cx.notify();
				if let Some(How) = This.pending.take() {
					This.activate(How, Cx);
				}
			});
		}));

	}

	fn forget_recent(&mut self, Row: Option<usize>, Cx: &mut Context<Self>) {

		match Row {
			Some(Ix) => {
				let Some(item) = self.items.get(Ix).filter(|I| I.section == Section::Recent) else { return };
				forget(Some(&item.target.key()));
				self.items.remove(Ix);
			}
			None => {
				forget(None);
				self.items.retain(|I| I.section != Section::Recent);
			}
		}
		self.selected = self.selected.min(self.items.len().saturating_sub(1));
		Cx.notify();

	}

	fn activate(&mut self, How: How, Cx: &mut Context<Self>) {

		if self.items_generation != self.generation {
			self.pending = Some(How);
			return;
		}
		let Some(item) = self.items.get(self.selected).cloned() else { return };
		let Engine = Cx.global::<Settings>().web_search;
		let How = How.for_target(&item.target);
		match (&item.target, How) {
			(Target, How::Admin) => run_as_admin(Target.clone()),
			(Target::App { id: Id, name: Name }, How::ShowInFolder) => {
				let app = fw_win::apps::App { id: Id.clone(), name: Name.clone() };
				Cx.spawn(async move |_, Cx| {
					let Loc = Cx.background_executor().spawn(async move { fw_win::dock::startapps::location(&app) }).await;
					match Loc {
						Some(P) => {
							let Msg = format!("{}{}", crate::workspace::SELECT_HERE_PREFIX, P.display());
							let _ = Cx.update(|Cx| crate::workspace::route_ipc(Msg, Cx));
						}
						None => log::info!("quick search: the app has no program to show in its folder"),
					}
				})
				.detach();
			}
			(Target::App { id: Id, name: Name }, _) => {
				let app = fw_win::apps::App { id: Id.clone(), name: Name.clone() };
				launch(move || {
					if let Err(E) = fw_win::dock::startapps::launch(&app) {
						log::warn!("quick search: start {}: {E:#}", app.name);
					}
				});
			}
			(Target::Path { path, .. }, How::ShowInFolder) => {
				let Msg = format!("{}{}", crate::workspace::SELECT_HERE_PREFIX, path.display());
				Cx.defer(move |Cx| crate::workspace::route_ipc(Msg, Cx));
			}
			(Target::Path { path, .. }, How::Preview) => {
				fw_win::look::win::set_topmost(self.hwnd, false);
				fw_win::look::win::allow_any_foreground();
				crate::look::ipc::send(crate::look::ipc::Msg::Show(path.clone(), crate::look::ShowOpts::default()), true);
			}
			(Target::Path { path, dir: true }, How::Open) => {
				let Msg = path.display().to_string();
				Cx.defer(move |Cx| crate::workspace::route_ipc(Msg, Cx));
			}
			(Target::Path { path, dir: false }, How::Open) => {
				let P = path.clone();
				launch(move || {
					if let Err(E) = fw_win::openrules::open(&P) {
						log::warn!("quick search: open {}: {E:#}", P.display());
					}
				});
			}
			(Target::Url { url: Url }, _) => open_url(Url.clone()),
			(Target::Web { query: Query }, _) => open_url(web_url(Engine, Query)),
			(Target::Setting { launch: What, .. }, _) => {
				let What = What.clone();
				launch(move || {
					if let Err(E) = crate::settings_rows::open(&What) {
						log::warn!("quick search: a settings page could not be opened: {E:#}");
					}
				});
			}
			(Target::Calc { result: Result }, _) => Cx.write_to_clipboard(ClipboardItem::new_string(Result.clone())),
			(Target::RecycleBin, _) => {
				let Msg = "shell:RecycleBinFolder".to_string();
				Cx.defer(move |Cx| crate::workspace::route_ipc(Msg, Cx));
			}
		}
		if !matches!(How, How::Preview) || matches!(item.target, Target::Calc { .. }) {
			let Query = self.input.read(Cx).value().to_string();
			remember_for(&Query, &item);
			close_later(Cx);
		}

	}

	fn drag_down(&mut self, Ev: &MouseDownEvent) {

		if self.dragging {
			return;
		}
		if Ev.button == MouseButton::Left {
			self.suppress_click = false;
		}
		self.drag_press = None;

	}

	fn drag_up(&mut self, Ev: &MouseUpEvent, Window: &mut Window, Cx: &mut Context<Self>) {
		if self.drag_press.as_ref().is_some_and(|P| P.button == Ev.button) {
			let Press = self.drag_press.take().unwrap();
			if Press.button == MouseButton::Right && !self.dragging && !moved_past_drag_threshold(Press.origin, Ev.position)
				&& self.items.get(Press.ix) == Some(&Press.item)
			{
				self.show_result_menu(Press.ix, Press.child, Window, Cx);
			}
		}
	}

	fn drag_move(&mut self, Ev: &MouseMoveEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.dragging {
			return;
		}
		let Some(Press) = self.drag_press.as_ref() else { return };
		if Ev.pressed_button != Some(Press.button) {
			self.drag_press = None;
			return;
		}
		if !moved_past_drag_threshold(Press.origin, Ev.position) {
			return;
		}
		let Press = self.drag_press.take().unwrap();
		if let Some(path) = drag_path(&Press.item.target) {
			self.start_drag(Press, path, Window, Cx);
		}

	}

	fn start_drag(&mut self, Press: DragPress, path: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		self.dragging = true;
		self.suppress_click = true;
		let Wid = Window.window_handle().window_id();
		let MeHwnd = crate::look::window::hwnd_of(Window);
		let Query = self.input.read(Cx).value().to_string();
		#[cfg(windows)]
		let UiThread = unsafe {
			let Tid = windows::Win32::System::Threading::GetCurrentThreadId();
			let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
			Tid
		};
		#[cfg(not(windows))]
		let UiThread = 0u32;
		fw_win::dnd::drag_asked();
		let (Tx, Rx) = futures::channel::oneshot::channel::<Result<u32, String>>();
		fw_win::sta::run_drag(move |Owner| {
			let Done = fw_win::dnd::drag_out(Owner, UiThread, &[path]).map(|Effect| Effect.0).map_err(|E| format!("{E:#}"));
			let _ = Tx.send(Done);
		});
		let item = Press.item;
		Cx.spawn(async move |This, Cx| {
			let Answer = Rx.await;
			let _ = This.update(Cx, |Me, Cx| {
				Me.dragging = false;
				let Effect = match Answer {
					Ok(Ok(Effect)) => Effect,
					Ok(Err(E)) => {
						log::warn!("quick search: drag: {E}");
						0
					}
					Err(_) => {
						log::warn!("quick search: drag: shell thread gave no answer");
						0
					}
				};
				if Effect != 0 {
					remember_for(&Query, &item);
				}
				if should_close_after_drag(Effect, MeHwnd, fw_win::window::foreground()) && host(Cx).window.is_some_and(|W| W.window_id() == Wid) {
					close_later(Cx);
				}
				Cx.notify();
			});
		})
		.detach();

	}
}

#[derive(Clone, Copy, PartialEq)]
enum How {
	Open,
	ShowInFolder,
	Preview,
	Admin,
}

impl How {
	fn from_keys(Ctrl: bool, Shift: bool) -> How {
		match (Ctrl, Shift) {
			(true, true) => How::Admin,
			(true, false) => How::ShowInFolder,
			(false, true) => How::Preview,
			(false, false) => How::Open,
		}
	}

	fn for_target(self, Target: &Target) -> How {
		if self == How::Admin && !runs_as_admin(Target) { How::ShowInFolder } else { self }
	}
}

#[cfg(windows)]
fn runs_as_admin(Target: &Target) -> bool {
	match Target {
		Target::App { .. } => true,
		Target::Path { path, dir: false } => path.extension().and_then(|E| E.to_str()).is_some_and(|E| fw_win::dock::startpane::is_program_ext(&E.to_ascii_lowercase())),
		_ => false,
	}
}

#[cfg(not(windows))]
fn runs_as_admin(_target: &Target) -> bool {
	false
}

#[cfg(windows)]
fn run_as_admin(Target: Target) {

	use fw_win::dock::startapps;
	launch(move || {
		let Started = match Target {
			Target::App { id: Id, name: Name } => startapps::launch_as_admin(&fw_win::apps::App { id: Id, name: Name }),
			Target::Path { path, .. } => startapps::launch_file_as_admin(&path),
			_ => return,
		};
		if let Err(E) = Started
			&& !startapps::is_cancelled(&E)
		{
			log::warn!("quick search: run as administrator: {E:#}");
		}
	});

}

#[cfg(not(windows))]
fn run_as_admin(_target: Target) {}

fn open_url(Url: String) {
	launch(move || {
		if let Err(E) = fw_win::shell::open(Path::new(&Url)) {
			log::warn!("quick search: open url: {E:#}");
		}
	});
}

fn stays_open(Me: isize, Front: isize) -> bool {
	Front == Me && Me != 0
}

fn drag_path(Target: &Target) -> Option<PathBuf> {
	match Target {
		Target::Path { path, .. } if path.parent().is_some() => Some(path.clone()),
		_ => None,
	}
}

#[cfg(target_os = "linux")]
fn result_drag_files(Target: &Target) -> Option<FileDragPaths> {

	let Target::Path { path, dir: Dir } = Target else { return None };
	if !path.is_absolute() || path.parent().is_none() {
		return None;
	}
	Some(FileDragPaths::new([(path.clone(), *Dir)]))

}

fn moved_past_drag_threshold(Origin: Point<Pixels>, Pos: Point<Pixels>) -> bool {
	(Pos.x - Origin.x).abs() + (Pos.y - Origin.y).abs() > px(8.0f32)
}

fn should_close_after_drag(Effect: u32, Me: isize, Front: isize) -> bool {
	Effect != 0 || !stays_open(Me, Front)
}

#[cfg(windows)]
fn window_owner(Hwnd: isize) -> String {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowThreadProcessId};
	if Hwnd == 0 {
		return "no window".into();
	}
	let H = HWND(Hwnd as *mut _);
	let mut Buf = [0u16; 128];
	let N = unsafe { GetClassNameW(H, &mut Buf) }.max(0) as usize;
	let Class = String::from_utf16_lossy(&Buf[..N.min(Buf.len())]);
	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
	let Exe = fw_win::switcher::source::exe_of(Pid).and_then(|P| P.file_name().map(|F| F.to_string_lossy().into_owned())).unwrap_or_else(|| format!("pid {Pid}"));
	format!("{Class} of {Exe}")

}

#[cfg(not(windows))]
fn window_owner(_hwnd: isize) -> String {
	"no window".into()
}

fn close_later<T>(Cx: &mut Context<T>) {
	Cx.defer(close);
}

pub(crate) fn section_title(S: Section) -> &'static str {
	match S {
		Section::Recent => t!("Son kullanılanlar"),
		Section::Best => t!("En iyi eşleşme"),
		Section::Apps => t!("Uygulamalar"),
		Section::Files => t!("Dosyalar ve klasörler"),
		Section::Settings => t!("Ayarlar"),
		Section::Bookmarks => t!("Yer imleri"),
		Section::Web => t!("Web"),
		Section::Calc => "",
	}
}

impl QuickSearch {
	fn icon(&self, item: &Item, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Img = match &item.target {
			Target::App { id: Id, name: Name } => {
				let Parsing = fw_win::apps::App { id: Id.clone(), name: Name.clone() }.parsing();
				self.images.update(Cx, |c, Cx| c.shell_icon(&Parsing, crate::image_cache::ICON_PX, Cx))
			}
			Target::Path { path, dir: Dir } => {
				let Name = file_name(path);
				let E = fw_core::Entry::new(&Name, if *Dir { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File }, 0, 0, 0, 0);
				let Parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
				self.images.update(Cx, |c, Cx| match Dir {
					true => c.found_folder_icon(&Parent, &E, crate::image_cache::ICON_PX, Cx),
					false => c.icon_sized(&Parent, &E, crate::image_cache::ICON_PX, Cx),
				})
			}
			_ => None,
		};
		let Fallback = match &item.target {
			Target::App { .. } => L::AppWindow,
			Target::Path { dir: true, .. } => L::Folder,
			Target::Path { .. } => L::File,
			Target::Url { .. } => L::Globe,
			Target::Web { .. } => L::Search,
			Target::Setting { .. } => L::Settings,
			Target::Calc { .. } => L::Copy,
			Target::RecycleBin => L::Trash,
		};
		let Bar = self.bar;
		div()
			.size(px(if Bar { 30. } else { 28. }))
			.flex_shrink_0()
			.flex()
			.items_center()
			.justify_center()
			.when(Bar && Img.is_none(), |D| D.rounded(px(8.)).bg(bar_look::tile(P)))
			.map(|D| match Img {
				Some(I) => D.child(img_el(I)).into_any_element(),
				None => D.child(Icon::new(Fallback).size(if Bar { icon::MD } else { icon::XL }).text_color(P.text_secondary)).into_any_element(),
			})

	}
}

fn img_el(I: Arc<RenderImage>) -> impl IntoElement {
	gpui::img(I).size(px(28.)).object_fit(ObjectFit::Contain)
}

fn list_has_foot(Bar: bool, N: usize, IndexBuilding: bool) -> bool {
	N > 0 || (IndexBuilding && !Bar)
}

fn list_height(MaxH: f32, Notes: f32, Titles: usize) -> f32 {
	list_height_under(MaxH - 61. - 31., Notes, Titles)
}

fn list_height_under(Room: f32, Notes: f32, Titles: usize) -> f32 {
	(Room - Notes).min(ROW_H * LIST_ROWS + TITLE_H * Titles as f32).max(ROW_H * 2.)
}

fn first_height(MaxH: f32, Rows: usize) -> f32 {

	if Rows == 0 {
		return 60.;
	}
	let Title = 12. * 1.618 + 12.;
	let List = (Title + ROW_H * Rows as f32 + 8.).min(list_height(MaxH, 0., 1));
	(61. + List + 30.).ceil().min(MaxH)

}

fn hypersearch_logo() -> Option<AnyElement> {

	static LOGO: std::sync::OnceLock<Option<Arc<RenderImage>>> = std::sync::OnceLock::new();
	let Img = LOGO.get_or_init(|| crate::brand::small_logo_image(40)).clone()?;
	Some(
		div()
			.id("qs-brand")
			.flex_shrink_0()
			.opacity(0.85)
			.tooltip(|_, Cx| fw_ui::tooltip::label("foldwick HyperSearch", Cx))
			.child(gpui::img(Img).size(px(20.)).object_fit(ObjectFit::Contain))
			.into_any_element(),
	)

}

impl Render for QuickSearch {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Bar = self.bar;
		let Query = self.input.read(Cx).value().to_string();
		let N = self.items.len();
		let mut List = v_flex().px_2().when(list_has_foot(Bar, N, self.index_building), |D| D.pb_2()).when(Bar && self.items.first().is_some_and(|I| I.section == Section::Calc), |D| D.pt_2());
		let mut Last: Option<Section> = None;
		let Items = self.items.clone();
		let mut Child = 0;
		let mut SelectedChild = 0;
		for (Ix, item) in Items.iter().enumerate() {
			if Last != Some(item.section) {
				Last = Some(item.section);
				if item.section == Section::Recent {
					List = List.child(
						h_flex()
							.px_2()
							.pt_2()
							.pb_1()
							.text_xs()
							.text_color(P.text_tertiary)
							.child(div().flex_1().child(section_title(item.section)))
							.child(
								div()
									.id("qs-forget-all")
									.px_1()
									.rounded(theme::RADIUS_SM)
									.cursor_pointer()
									.hover(|S| S.bg(P.hover).text_color(P.text))
									.child(t!("Temizle"))
									.on_click(Cx.listener(|This, _, _, Cx| This.forget_recent(None, Cx))),
							),
					);
					Child += 1;
				} else if item.section != Section::Calc {
					List = List.child(div().px_2().pt_2().pb_1().text_xs().text_color(P.text_tertiary).child(section_title(item.section)));
					Child += 1;
				}
			}
			let Row = Child;
			if Ix == self.selected {
				SelectedChild = Row;
			}
			Child += 1;
			let Sel = Ix == self.selected;
			let Title: SharedString = match &item.target {
				Target::Web { query: Query } => format!("\u{201c}{Query}\u{201d} {}", t!("için webde ara")).into(),
				_ => item.title.clone().into(),
			};
			let Hint = if Sel && Bar {
				"\u{21b5}"
			} else if Sel {
				match &item.target {
					Target::Path { .. } => t!("Ctrl+Enter: klasörde göster"),
					_ => "Enter",
				}
			} else {
				""
			};
			let icon = self.icon(item, &P, Cx);
			let Recent = item.section == Section::Recent;
			List = List.child(
				h_flex()
					.id(("qs", Ix))
					.group("qs-row")
					.relative()
					.h(px(ROW_H))
					.flex_shrink_0()
					.px_2()
					.gap_3()
					.items_center()
					.rounded(if Bar { px(bar_look::ROW_RADIUS) } else { theme::RADIUS_SM })
					.when(Sel && !Bar, |D| D.bg(P.selection).child(theme::selection_pill(&P)))
					.when(Bar, |D| D.border_1().border_color(if Sel { P.accent.opacity(0.45) } else { transparent_black() }))
					.when(Sel && Bar, |D| D.bg(P.accent.opacity(0.14)))
					.when(Bar, |D| {
						D.on_mouse_move(Cx.listener(move |This, Ev: &MouseMoveEvent, _, Cx| {
							let Moved = This.pointer.replace(Ev.position).is_some_and(|At| At != Ev.position);
							if Moved && This.selected != Ix {
								This.selected = Ix;
								Cx.notify();
							}
						}))
					})
					.when(!Sel, |D| D.hover(|S| S.bg(P.hover)))
					.child(icon)
					.child(
						v_flex()
							.flex_1()
							.min_w_0()
							.when(Bar, |D| D.child(bar_look::title(Title.clone(), &Query, &P)))
							.when(!Bar, |D| D.child(div().text_sm().truncate().child(Title)))
							.when(!item.detail.is_empty(), |D| D.child(div().text_xs().text_color(P.text_tertiary).truncate().child(item.detail.clone()))),
					)
					.when(!Hint.is_empty(), |D| D.child(div().flex_shrink_0().map(|D| if Bar { D.text_base() } else { D.text_xs() }).text_color(P.text_tertiary).child(Hint)))
					.when(Recent, |D| {
						D.child(
							div()
								.id(("qs-forget", Ix))
								.flex_shrink_0()
								.p_1()
								.rounded(theme::RADIUS_SM)
								.when(!Sel, |D| D.opacity(0.).group_hover("qs-row", |S| S.opacity(1.)))
								.hover(|S| S.bg(P.hover))
								.child(Icon::new(L::X).size(icon::XS).text_color(P.text_secondary))
								.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Listeden kaldır (Shift+Delete)"), Cx))
								.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
								.on_click(Cx.listener(move |This, _, _, Cx| {
									Cx.stop_propagation();
									This.forget_recent(Some(Ix), Cx);
								})),
						)
					})
					.child(
						div()
							.id(("qs-actions", Ix))
							.flex_shrink_0()
							.p_1()
							.rounded(theme::RADIUS_SM)
							.cursor_pointer()
							.when(!Sel, |D| D.opacity(0.).group_hover("qs-row", |S| S.opacity(1.)))
							.hover(|S| S.bg(P.hover))
							.child(Icon::new(L::ChevronRight).size(px(14.)).text_color(P.text_secondary))
							.tooltip(|_, Cx| fw_ui::tooltip::text(format!("{}  →", t!("Eylemler")), Cx))
							.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
							.on_click(Cx.listener(move |This, _, Window, Cx| {
								Cx.stop_propagation();
								This.show_result_menu(Ix, Row, Window, Cx);
							})),
					)
					.when(drag_path(&item.target).is_some(), |D| {
						#[cfg(target_os = "linux")]
						let D = D.when_some(result_drag_files(&item.target), |Row, Files| {
							Row.on_drag(Files, |_, _, _, Cx| Cx.new(|_| Empty))
								.external_drag_payload(|Files: &FileDragPaths, _, _| Some(ExternalDragPayload::Files(Files.clone())))
						});
						#[cfg(not(target_os = "linux"))]
						let D = D.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, _, _| {
							This.press_result(Ix, Row, Ev);
						}));
						D
					})
					.on_mouse_down(MouseButton::Right, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
						This.press_result(Ix, Row, Ev);
						Cx.notify();
					}))
					.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| {
						if This.dragging || std::mem::take(&mut This.suppress_click) {
							return;
						}
						This.selected = Ix;
						let M = Ev.modifiers();
						This.activate(How::from_keys(M.control, M.shift), Cx);
					})),
			);
		}
		if self.menu_requested && self.generation == self.items_generation {
			self.menu_requested = false;
			let (Me, Ix, Generation) = (Cx.entity().downgrade(), self.selected, self.generation);
			Window.on_next_frame(move |Window, Cx| {
				let _ = Me.update(Cx, |This, Cx| {
					if This.generation == Generation && This.selected == Ix {
						This.show_result_menu(Ix, SelectedChild, Window, Cx);
					}
				});
			});
		}
		let Titles = Child - N;
		let OnAnswer = matches!(self.items.get(self.selected), Some(Item { target: Target::Calc { .. }, .. }));
		let Margin = if Bar { bar_look::MARGIN } else { 0. };
		let Width = if Bar { bar_look::WIDTH + 2. * Margin } else { WIDTH };
		let Vh = Window.viewport_size().height;
		let MaxH = self.max_h;
		let Notes = if self.index_building || self.index_off { 26. } else { 0. };
		let ListMax = if Bar { list_height_under(MaxH - bar_look::FIELD_H - bar_look::FOOTER_H - 3., Notes, Titles).min(bar_look::LIST_MAX) } else { list_height(MaxH, Notes, Titles) };
		if std::mem::take(&mut self.reveal) {
			self.scroll.scroll_to_item(SelectedChild);
		}
		let mut Tint = P.window_bg;
		if !crate::settings::materials_available() || theme::cleartype_solid() || theme::black_popups() {
			Tint.a = 1.;
		}
		let Fill = self.glass.as_ref().map_or(Tint, |G| P.popup_fill(fw_ui::look::Popup::Glass, Some(G)));
		let CardH = f32::from(Vh) - 2. * Margin;
		let Shape = self.opening.and_then(|t| bar_look::opening(t.elapsed().as_secs_f32() * 1000., CardH));
		if Shape.is_some() {
			Window.request_animation_frame();
		} else {
			self.opening = None;
		}
		let Keys = Cx.global::<Settings>().quick_search_keys.clone();
		v_flex()
			.size_full()
			.when(!Bar, |D| D.bg(Fill))
			.when(Bar, |D| {
				D.on_mouse_down(MouseButton::Left, move |Ev, Window, Cx| {
					let All = Window.viewport_size();
					let M = px(Margin);
					if Ev.position.x < M || Ev.position.y < M || Ev.position.x > All.width - M || Ev.position.y > All.height - M {
						Cx.defer(close);
					}
				})
			})
			.text_color(P.text)
			.capture_action(Cx.listener(move |This, Edit: &fw_ui::input::Edit, Window, Cx| {
				let Right = *Edit == fw_ui::input::Edit::Move { key: "right", extend: false };
				if Right && !This.input.read(Cx).right_moves() && !This.dragging && crate::fluent_menu::current(Window, Cx).is_none() && (N > 0 || This.items_generation != This.generation) {
					Cx.stop_propagation();
					This.menu_requested = true;
					Cx.notify();
				}
			}))
			.capture_key_down(Cx.listener(move |This, Ev: &KeyDownEvent, Window, Cx| {
				if This.dragging {
					Cx.stop_propagation();
					return;
				}
				if crate::fluent_menu::current(Window, Cx).is_some() {
					return;
				}
				let M = &Ev.keystroke.modifiers;
				let Key = Ev.keystroke.key.as_str();
				if result_menu::menu_key(Key, M) && (N > 0 || This.items_generation != This.generation) {
					Cx.stop_propagation();
					This.menu_requested = true;
					Cx.notify();
					return;
				}
				match Key {
					"down" if N > 0 => {
						This.selected = (This.selected + 1) % N;
						This.reveal = true;
						This.input.update(Cx, |S, Cx| S.focus(Window, Cx));
						Cx.stop_propagation();
						Cx.notify();
					}
					"up" if N > 0 => {
						This.selected = (This.selected + N - 1) % N;
						This.reveal = true;
						This.input.update(Cx, |S, Cx| S.focus(Window, Cx));
						Cx.stop_propagation();
						Cx.notify();
					}
					"tab" if N > 0 && !M.control && !M.alt && !M.platform => {
						This.selected = (This.selected + if M.shift { N - 1 } else { 1 }) % N;
						This.reveal = true;
						Cx.stop_propagation();
						Cx.notify();
					}
					"delete" if M.shift && This.items.get(This.selected).is_some_and(|I| I.section == Section::Recent) => {
						Cx.stop_propagation();
						let Ix = This.selected;
						This.forget_recent(Some(Ix), Cx);
					}
					"enter" => {
						Cx.stop_propagation();
						This.activate(How::from_keys(M.control, M.shift), Cx);
					}
					"escape" => {
						Cx.stop_propagation();
						close_later(Cx);
					}
					_ => {}
				}
			}))
			.child({
				let Content = div().relative().w_full().child(
					v_flex()
						.w_full()
						.child(
							h_flex()
								.h(px(if Bar { bar_look::FIELD_H } else { 60. }))
								.px_4()
								.gap_3()
								.items_center()
								.relative()
								.when(crate::seasonal::on(Cx), |D| {
									let Corner = if Bar {
										bar_look::RADIUS
									} else if fw_win::osver::build() >= 22000 { f32::from(theme::RADIUS) } else { 0. };
									D.child(crate::seasonal::frost_corners(Corner, 0., P.dark))
								})
								.when(!Bar, |D| D.child(Icon::new(L::Search).size(icon::XL).text_color(P.text_secondary)))
								.when(Bar, |D| {
									D.child(div().id("qs-handle").flex_shrink_0().cursor_grab().children(hypersearch_logo()).on_mouse_down(
										MouseButton::Left,
										Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| {
											Cx.stop_propagation();
											if This.frame.is_none() {
												This.frame = Some(This.placed - This.corner(Window));
											}
											if Ev.click_count >= 2 { This.move_home(Window, Cx) } else { Window.start_window_move() }
										}),
									))
								})
								.child(div().flex_1().map(|D| if Bar { D.ml(px(-10.)).text_size(px(16.)) } else { D.text_lg() }).child(crate::text_menu::input(&self.input).appearance(false)))
								.when(!Bar, |D| D.children(hypersearch_logo()))
								.when(Bar && !Query.is_empty(), |D| {
									D.child(
										div()
											.id("qs-clear")
											.flex_shrink_0()
											.cursor_pointer()
											.opacity(0.7)
											.hover(|S| S.opacity(1.))
											.child(Icon::new(L::CircleX).size(px(15.)).text_color(P.text_tertiary))
											.on_click(Cx.listener(|This, _, Window, Cx| {
												This.input.update(Cx, |S, Cx| {
													S.set_value("", Window, Cx);
													S.focus(Window, Cx);
												});
												This.run_search(Cx);
											})),
									)
								}),
						)
						.when(N > 0 || self.index_building, |D| D.child(div().h(px(1.)).w_full().bg(P.divider)))
						.when(self.index_building, |D| {
							D.child(div().px_4().pt_2().text_xs().text_color(P.text_tertiary).child(t!("Dosya dizini hazırlanıyor: bazı dosyalar henüz çıkmayabilir")))
						})
						.when(self.index_off && N > 0, |D| {
							D.child(div().px_4().pt_2().text_xs().text_color(P.text_tertiary).child(t!("Dosya araması kapalı: Ayarlar'da ad dizinini açın")))
						})
						.child(List.id("qs-list").max_h(px(ListMax)).overflow_y_scroll().track_scroll(&self.scroll))
						.when(N > 0 && Bar, |D| {
							let mut Hints: Vec<SharedString> = Vec::new();
							if OnAnswer {
								Hints.push(format!("\u{21b5} {}", t!("Panoya kopyala")).into());
							} else {
								Hints.push(t!("Ctrl+Enter: klasörde göster").into());
								Hints.push(t!("Shift+Enter: önizle").into());
							}
							Hints.push("\u{2191}\u{2193}  \u{21b5}  Esc".into());
							D.child(bar_look::footer(crate::keymap_editor::pretty(&Keys), Hints, &P))
						})
						.when(N > 0 && !Bar, |D| {
							D.child(
								h_flex()
									.h(px(30.))
									.px_4()
									.gap_4()
									.items_center()
									.border_t_1()
									.border_color(P.divider)
									.text_xs()
									.text_color(P.text_tertiary)
									.when(!OnAnswer, |D| D.child(t!("Enter: aç")).child(t!("Ctrl+Enter: klasörde göster")).child(t!("Shift+Enter: önizle")))
									.when(OnAnswer, |D| D.child(format!("Enter: {}", t!("Panoya kopyala"))))
									.child(t!("Esc: kapat")),
							)
						}),
				)
				.child({
					let Me = Cx.entity().downgrade();
					canvas(
						move |B, Window, _| {
							let Edge = if Bar { 2. } else { 0. };
							let H = (B.size.height + px(Edge)).ceil().min(px(MaxH)) + px(2. * Margin);
							if (f32::from(H) - f32::from(Vh)).abs() > 1. {
								Window.on_next_frame(move |W, _| W.resize(size(px(Width), H)));
							}
						},
						move |_, _, Window, _| {
							let V = Me.clone();
							Window.on_mouse_event(move |Ev: &MouseDownEvent, Phase, _, Cx| {
								if Phase == DispatchPhase::Capture {
									let _ = V.update(Cx, |This, _| This.drag_down(Ev));
								}
							});
							let V = Me.clone();
							Window.on_mouse_event(move |Ev: &MouseMoveEvent, Phase, Window, Cx| {
								if Phase == DispatchPhase::Capture {
									let _ = V.update(Cx, |This, Cx| This.drag_move(Ev, Window, Cx));
								}
							});
							let V = Me.clone();
							Window.on_mouse_event(move |Ev: &MouseUpEvent, Phase, Window, Cx| {
								if Phase == DispatchPhase::Capture {
									let _ = V.update(Cx, |This, Cx| This.drag_up(Ev, Window, Cx));
								}
							});
						},
					)
					.absolute()
					.inset_0()
				});
				if Bar { bar_look::card(Shape, &P, Content.into_any_element()) } else { Content }
			})
			.children(crate::fluent_menu::current(Window, Cx))

	}
}

#[cfg(test)]
mod tests {
	#[cfg(windows)]
	#[test]
	fn ctrl_shift_enter_runs_only_programs_as_administrator() {

		use super::{How, Target};
		assert!(How::from_keys(true, true) == How::Admin && How::from_keys(true, false) == How::ShowInFolder);
		assert!(How::from_keys(false, true) == How::Preview && How::from_keys(false, false) == How::Open);
		let path = |P: &str, Dir| Target::Path { path: P.into(), dir: Dir };
		let app = Target::App { id: "id".into(), name: "Notepad".into() };
		assert!([app, path(r"C:\t\tool.EXE", false), path(r"C:\t\run.cmd", false)].iter().all(|t| How::Admin.for_target(t) == How::Admin));
		let Others = [path(r"C:\t\a.exe.pdf", false), path(r"C:\t\folder.exe", true), Target::Url { url: "https://example.com".into() }];
		assert!(Others.iter().all(|t| How::Admin.for_target(t) == How::ShowInFolder));
		assert!(How::Preview.for_target(&Others[0]) == How::Preview, "the other keys are not touched");

	}

	#[test]
	fn the_section_titles_do_not_take_result_rows_away() {

		use super::{LIST_ROWS, ROW_H, TITLE_H, list_height};
		let Titles = 6;
		let Entries = |H: f32| ((H - TITLE_H * Titles as f32) / ROW_H).floor();
		assert_eq!(Entries(list_height(1600., 0., Titles)), LIST_ROWS, "a raised entry count shows every visible row");
		assert!(list_height(400., 0., Titles) <= 400. - 61. - 31.);
		assert_eq!(list_height(150., 26., Titles), ROW_H * 2.);

	}

	#[test]
	fn the_window_opens_as_tall_as_its_recent_list() {

		use super::first_height;
		assert_eq!(first_height(800., 0), 60.);
		assert!((first_height(800., 8) - 498.).abs() <= 1., "{}", first_height(800., 8));
		let Low = first_height(300., 8);
		assert!(Low > 60. && Low <= 300., "{Low}");

	}

	#[test]
	fn a_slow_recent_list_does_not_hold_the_window_back() {

		use std::time::{Duration, Instant};
		assert_eq!(super::list_within(Duration::from_secs(20), Vec::new).map(|l| l.len()), Some(0));
		let Asked = Instant::now();
		let Slow = super::list_within(Duration::from_millis(20), || {
			std::thread::sleep(Duration::from_secs(5));
			Vec::new()
		});
		assert!(Slow.is_none() && Asked.elapsed() < Duration::from_secs(4));

	}

	#[test]
	fn an_empty_list_takes_no_room_under_the_search_box() {

		use super::list_has_foot;
		for Bar in [false, true] {
			assert!(!list_has_foot(Bar, 0, false), "nothing under the box: the field stands in the middle of the window, bar {Bar}");
			assert!(list_has_foot(Bar, 1, false), "room under the last result, bar {Bar}");
		}
		assert!(list_has_foot(false, 0, true), "the note that the index is being built does not touch the window's edge");

	}

	#[test]
	fn the_search_uses_the_file_managers_backdrop() {

		use super::{BackdropPref, search_background};
		use super::WindowBackgroundAppearance::*;

		assert!(matches!(search_background(BackdropPref::Mica, false, false), MicaBackdrop));
		assert!(matches!(search_background(BackdropPref::MicaAlt, false, false), MicaAltBackdrop));
		assert!(matches!(search_background(BackdropPref::Acrylic, false, false), Blurred));
		assert!(matches!(search_background(BackdropPref::Solid, false, false), MicaBackdrop));
		assert!(matches!(search_background(BackdropPref::Solid, false, true), Opaque));
		assert!(matches!(search_background(BackdropPref::Glass, true, false), Transparent));
		assert!(matches!(search_background(BackdropPref::Glass, false, false), MicaBackdrop));

	}

	use super::{Bookmark, Section, Target, WebSearch, app_score, direct_web_url, drag_path, file_score, fold, index_query, parse_bookmarks, recycle_bin_item, score, score_with, search, web_url};

	#[test]
	fn the_saved_list_of_apps_comes_back_as_it_was_and_a_broken_or_empty_one_is_no_list() {

		use super::{apps_from_json, apps_to_json};
		use fw_win::apps::App;
		let List = vec![
			App { name: "Hesap Makinesi".into(), id: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into() },
			App { name: "Say \"hi\"".into(), id: r"C:\ProgramData\Start Menu\Programs\hi.lnk".into() },
		];
		assert_eq!(apps_from_json(&apps_to_json(&List)), Some(List));
		for Broken in ["", "[]", "{}", r#"[["Paint","#] {
			assert_eq!(apps_from_json(Broken.as_bytes()), None, "{Broken}");
		}

	}

	#[test]
	fn punctuation_in_a_web_query_does_not_bring_back_unrelated_files() {

		use super::{Use, matching_history};
		let Target = Target::Path { path: "Report7.PDF".into(), dir: false };
		let Used = [(Target.key(), Use { count: 50, last: 1, title: String::new(), detail: String::new(), target: Target })].into();
		for Query in ["what is rust?", "why * here", "*.txt", "report??.pdf", "report* ext:txt"] {
			assert_eq!(matching_history(&Used, Query).count(), 0, "{Query}");
		}
		for Query in ["report", "*.pdf", "REPORT?.pdf", "report* ext:pdf", "*"] {
			assert_eq!(matching_history(&Used, Query).count(), 1, "{Query}");
		}
		assert_eq!(web_url(WebSearch::Google, "why? *"), "https://www.google.com/search?q=why%3F+%2A");

	}

	#[test]
	fn forgetting_one_item_takes_its_use_and_its_choices_and_nothing_else() {

		use super::{Pick, Picks, Target, Use, forget_in};
		use std::collections::HashMap;
		let Used = |Id: &str| Use { count: 3, last: 1, title: Id.into(), detail: String::new(), target: Target::App { id: Id.into(), name: Id.into() } };
		let mut Map: HashMap<String, Use> = [("app:a".to_string(), Used("a")), ("app:b".to_string(), Used("b"))].into_iter().collect();
		let pick = Pick { count: 1, last: 1 };
		let mut Picks: Picks = HashMap::new();
		Picks.entry("ph".into()).or_default().insert("app:a".into(), pick);
		Picks.entry("ph".into()).or_default().insert("app:b".into(), pick);
		Picks.entry("x".into()).or_default().insert("app:a".into(), pick);
		forget_in(&mut Map, &mut Picks, Some("app:a"));
		assert!(!Map.contains_key("app:a") && Map.contains_key("app:b"));
		assert!(!Picks.contains_key("x"), "a query left with no choice goes");
		assert_eq!(Picks["ph"].keys().collect::<Vec<_>>(), ["app:b"]);
		forget_in(&mut Map, &mut Picks, None);
		assert!(Map.is_empty() && Picks.is_empty());

	}

	#[test]
	fn folding_and_scores() {

		assert_eq!(fold("Şarkılar İçin"), "sarkilar icin");
		let Whole = score("Chrome", "chrome").unwrap();
		let Start = score("Chrome Remote Desktop", "chrome").unwrap();
		let Word = score("Google Chrome", "chrome").unwrap();
		let Inside = score("Mychromeapp", "chrome").unwrap();
		let Initials = score_with("Visual Studio Code", "vsc", true).unwrap();
		assert_eq!(score("Visual Studio Code", "vsc"), None);
		assert!(Whole > Start && Start > Word && Word > Inside && Inside > Initials, "{Whole} {Start} {Word} {Inside} {Initials}");
		assert_eq!(score("Notepad", "xyz"), None);
		assert!(score("Şarkı listesi", "sarki").is_some());
		assert!(score("أحمد", &fold("احمد")).is_some());
		let Spaced = score_with("OneNote", "one note", true).unwrap();
		assert!(Spaced < Initials);
		assert!(score("OneNote", "one note").is_some());
		assert!(score_with("Windows PowerShell", "power shell", true).is_some());
		assert!(score("Notepad", "note pad").is_some());
		assert_eq!(score("PhoneNotes", "one note"), None);
		assert_eq!(score("Windows11 26H2.iso", "26h2 .iso"), None);
		let Words = file_score("Windows11 26H2.iso", "26h2 .iso").unwrap();
		assert!(file_score("Windows11 26H2.iso", "iso windows").is_some());
		assert!(file_score("Şarkı listesi 2026.txt", &fold("2026 şarkı")).is_some());
		assert_eq!(file_score("Windows11 26H2.iso", "26h2 .zip"), None);
		assert_eq!(file_score("Windows11 26H2.iso", "zip"), None);
		assert!(Words < file_score("one note.txt", "one note").unwrap());
		assert!(Words < score("OneNote", "one note").unwrap());
		assert_eq!(index_query(" 26h2 .iso "), "26h2");
		assert_eq!(index_query("a windows b"), "windows");
		assert_eq!(index_query("report"), "report");
		assert_eq!(index_query("26h2 *.iso"), "26h2 *.iso");
		assert_eq!(index_query("ext:pdf my report"), "ext:pdf my report");

	}

	#[test]
	fn remote_desktop_is_found_by_its_short_names_in_any_language() {

		let Id = "Microsoft.Windows.RemoteDesktop";
		for Name in ["Remote Desktop Connection", "Uzak Masaüstü Bağlantısı"] {
			for Q in ["rdp", "mstsc", "mst"] {
				assert!(app_score(Id, Name, Q).is_some(), "{Name}: {Q}");
			}
		}
		assert_eq!(app_score("Microsoft.Windows.Explorer", "File Explorer", "rdp"), None);
		assert!(app_score(r"{GUID}\cmd.exe", "cmd", "cmd") > app_score(r"{GUID}\cmd.exe", "Command Prompt", "cmd"));

	}

	#[test]
	fn bookmarks_from_browser_json() {

		let Json = br#"{"checksum":"x","roots":{"bookmark_bar":{"type":"folder","name":"Bar","children":[
            {"type":"url","name":"GitHub","url":"https://github.com/"},
            {"type":"folder","name":"Dev","children":[{"type":"url","name":"","url":"https://docs.rs/"}]},
            {"type":"url","name":"Bookmarklet","url":"javascript:alert(1)"}]},
            "other":{"type":"folder","children":[]},"synced":{"type":"folder","children":[]}},"version":1}"#;
		let B = parse_bookmarks(Json);
		assert_eq!(B, vec![Bookmark { name: "GitHub".into(), url: "https://github.com/".into() }, Bookmark { name: "https://docs.rs/".into(), url: "https://docs.rs/".into() }]);

	}

	#[test]
	fn pasted_file_and_folder_paths_find_the_exact_target_without_an_index() {

		let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
		let folder = std::env::temp_dir().join(format!("foldwick path test {} {Stamp}", std::process::id()));
		let File = folder.join("sample image.png");
		std::fs::create_dir(&folder).unwrap();
		std::fs::write(&File, []).unwrap();

		let LookUp = |path: &std::path::Path, Dir| {
			let PathText = path.display();
			[PathText.to_string(), format!("  \"{PathText}\"  "), format!("'{PathText}'")]
				.map(|Query| (search(&Query, WebSearch::Google, false, false, false), path.to_path_buf(), Dir))
		};
		let Results = LookUp(&File, false).into_iter().chain(LookUp(&folder, true));
		let Missing = super::direct_file_path(&folder.join("missing.png").display().to_string());

		std::fs::remove_file(&File).unwrap();
		std::fs::remove_dir(&folder).unwrap();

		for (Found, path, Dir) in Results {
			assert_eq!(Found.items.len(), 1);
			assert_eq!(Found.items[0].section, Section::Files);
			assert_eq!(Found.items[0].target, Target::Path { path, dir: Dir });
			assert!(!Found.index_building && !Found.index_off);
		}
		assert!(Missing.is_none());
		assert!(super::direct_file_path(r"sample image.png").is_none());
		assert!(super::direct_file_path(r"C:sample image.png").is_none());

	}

	#[test]
	fn a_path_written_with_an_environment_variable_is_found() {

		let Root = std::env::var("SystemRoot").unwrap();
		let Found = super::direct_file_path("%systemroot%").unwrap();
		assert_eq!(Found.target, Target::Path { path: std::path::PathBuf::from(&Root), dir: true });
		let Inside = super::direct_file_path(r" %SystemRoot%\System32 ").unwrap();
		assert_eq!(Inside.target, Target::Path { path: std::path::Path::new(&Root).join("System32"), dir: true });
		assert_eq!(super::expand_percent_vars(r"%no such name here%\a"), r"%no such name here%\a");
		assert_eq!(super::expand_percent_vars("100% done"), "100% done");
		assert_eq!(super::expand_percent_vars("%%"), "%%");
		assert!(super::direct_file_path(r"%no such name here%\a").is_none());
		assert!(super::direct_file_path("50% off").is_none());

	}

	#[test]
	fn a_pasted_web_address_is_the_direct_result() {
		for (Query, Url) in [
			(" https://example.com/path?q=a%20b&key=2#part \r\n", "https://example.com/path?q=a%20b&key=2#part"),
			("HTTP://localhost:8080", "HTTP://localhost:8080"),
			("http://[::1]:8080/test", "http://[::1]:8080/test"),
			("www.example.com/path", "https://www.example.com/path"),
		] {
			let Found = search(Query, WebSearch::Google, false, false, false);
			assert_eq!(Found.items.len(), 1);
			let item = &Found.items[0];
			assert_eq!(item.section, Section::Web);
			assert!(matches!(&item.target, Target::Url { url: actual } if actual == Url));
			assert!(!Found.index_building && !Found.index_off);
		}
	}

	#[test]
	fn only_whole_http_and_https_addresses_open_directly() {
		for Query in [
			"release.notes", "search https://example.com", "https://example.com another word",
			"https://example.com\nhttps://example.org", "file:///C:/notes.txt", "javascript:alert(1)",
			"ms-settings://display", "https://", "https:///path", "https://:443",
			"https://example.com:notaport", "https://name@example.com", r"https://example.com\path", "www.",
		] {
			assert_eq!(direct_web_url(Query), None, "{Query}");
		}
	}

	#[test]
	fn the_recycle_bin_is_found_by_its_name_in_any_language() {

		for Q in ["recycle", "recycle bin", "geri", "geri donusum"] {
			let item = recycle_bin_item(&fold(Q), &|_| 0).unwrap_or_else(|| panic!("{Q} finds the Recycle Bin"));
			assert_eq!(item.target, Target::RecycleBin);
			assert_eq!(item.target.key(), "recycle-bin");
		}
		assert!(recycle_bin_item(&fold("notepad"), &|_| 0).is_none());
		assert_eq!(drag_path(&Target::RecycleBin), None);

	}

	#[test]
	fn web_search_urls() {

		assert_eq!(web_url(WebSearch::Google, "rust gpui"), "https://www.google.com/search?q=rust+gpui");
		assert_eq!(web_url(WebSearch::DuckDuckGo, "ç&="), "https://duckduckgo.com/?q=%C3%A7%26%3D");
		assert_eq!(web_url(WebSearch::Brave, "rust gpui ç"), "https://search.brave.com/search?q=rust+gpui+%C3%A7");

	}

	#[test]
	fn start_menu_program_dirs_include_user_and_system_programs() {

		let Dirs = super::start_menu_program_dirs();
		assert!(!Dirs.is_empty());
		assert!(Dirs.iter().all(|d| d.ends_with(r"Microsoft\Windows\Start Menu\Programs")));

	}

	#[test]
	fn brave_is_kept_in_the_settings_file_by_its_name() {

		#[derive(serde::Serialize, serde::Deserialize)]
		struct File {
			web_search: WebSearch,
		}
		assert_eq!(toml::to_string(&File { web_search: WebSearch::Brave }).unwrap().trim(), "web_search = \"brave\"");
		assert_eq!(toml::from_str::<File>("web_search = \"brave\"").unwrap().web_search, WebSearch::Brave);

	}
}

#[cfg(test)]
mod pick_tests {
	use std::collections::HashMap;
	use std::path::PathBuf;

	use super::{BEST_MIN, Item, MAX_PICK_QUERIES, MAX_PICKS_PER_QUERY, Pick, Picks, Section, Target, best_key, merge_with, note_pick, parse_picks, pick_points, pick_query, pick_weights, score_with};

	fn app(Name: &str, Score: i32) -> Item {
		Item { target: Target::App { id: format!("id-{Name}"), name: Name.into() }, title: Name.into(), detail: String::new(), section: Section::Apps, score: Score }
	}
	fn file(path: &str, Score: i32) -> Item {
		Item { target: Target::Path { path: PathBuf::from(path), dir: false }, title: path.into(), detail: String::new(), section: Section::Files, score: Score }
	}
	fn web(Q: &str) -> Item {
		Item { target: Target::Web { query: Q.into() }, title: Q.into(), detail: String::new(), section: Section::Web, score: 0 }
	}

	#[test]
	fn a_choice_is_kept_under_the_letters_it_was_made_with_folded_like_the_matching() {

		let mut P = Picks::new();
		assert!(note_pick(&mut P, "  PH ", "app:photoshop", 1_800_000_000u64));
		assert!(note_pick(&mut P, "ph", "app:photoshop", 1_800_000_000u64 + 5));
		assert!(note_pick(&mut P, "Şarkı", "path:c:\\sarki.mp3", 1_800_000_000u64));
		assert!(!note_pick(&mut P, "   ", "app:x", 1_800_000_000u64), "nothing typed: nothing to learn");
		assert_eq!(P.len(), 2);
		assert_eq!(P["ph"]["app:photoshop"], Pick { count: 2, last: 1_800_000_000u64 + 5 });
		assert!(P.contains_key("sarki"));
		assert_eq!(pick_query(&"x".repeat(200)).chars().count(), 48, "a sentence is not a habit");

	}

	#[test]
	fn one_choice_puts_the_chosen_app_above_a_better_match_by_name() {

		let (Phone, Shop) = (score_with("Phone Link", "ph", true).unwrap(), score_with("Adobe Photoshop 2026", "ph", true).unwrap());
		assert!(Phone > Shop);
		let mut P = Picks::new();
		note_pick(&mut P, "ph", "app:shop", 1_800_000_000u64);
		let W = pick_weights(&P, "ph", 1_800_000_000u64);
		assert!(Shop + pick_points(W["app:shop"]) > Phone, "one choice is enough");
		assert_eq!(pick_points(0.0), 0);
		assert!(pick_points(1.0) >= 270);
		assert_eq!(pick_points(1_000.0), 800, "never more than a whole step of the matching and a half");

	}

	#[test]
	fn a_choice_counts_in_full_for_its_own_letters_less_for_shorter_or_longer_ones_and_not_for_others() {

		let mut P = Picks::new();
		note_pick(&mut P, "pho", "app:shop", 1_800_000_000u64);
		let At = |Q: &str| pick_weights(&P, Q, 1_800_000_000u64).get("app:shop").copied().unwrap_or(0.0);
		assert!((At("pho") - 1.0).abs() < 1e-9);
		assert!((At("ph") - 0.6).abs() < 1e-9, "typed more then, less now");
		assert!((At("p") - 0.6).abs() < 1e-9);
		assert!((At("photo") - 0.4).abs() < 1e-9, "typed less then, more now");
		assert_eq!(At("x"), 0.0);
		assert_eq!(At("hop"), 0.0, "not the same beginning");
		assert!(pick_weights(&P, "", 1_800_000_000u64).is_empty(), "no query: nothing");

	}

	#[test]
	fn choices_add_up_and_fade_without_use() {

		let mut P = Picks::new();
		for I in 0..3 {
			note_pick(&mut P, "ra", "path:c:\\rapor.xlsx", 1_800_000_000u64 + I);
		}
		let W = |Now: u64| pick_weights(&P, "ra", Now)["path:c:\\rapor.xlsx"];
		assert!((W(1_800_000_000u64 + 2) - 3.0).abs() < 1e-3);
		assert!((W(1_800_000_000u64 + 60 * 86_400u64) - 1.5).abs() < 0.01, "half after two months");
		assert!(W(1_800_000_000u64 + 120 * 86_400u64) >= BEST_MIN, "three choices are remembered for a season");
		assert!(W(1_800_000_000u64 + 365 * 86_400u64) < BEST_MIN, "and not for ever");

	}

	#[test]
	fn the_item_the_picks_speak_for_most_becomes_the_first_row_whatever_its_kind() {

		let Local = vec![app("Rapor Aracı", 840), app("Radyo", 830), web("ra")];
		let Files = vec![file("C:\\rapor.xlsx", 700), file("C:\\raf.txt", 650)];
		let Plain = merge_with(&HashMap::new(), Local.clone(), Files.clone());
		assert_eq!(Plain.iter().map(|i| i.section).collect::<Vec<_>>(), [Section::Apps, Section::Apps, Section::Files, Section::Files, Section::Web]);
		let mut P = Picks::new();
		note_pick(&mut P, "ra", "path:c:\\rapor.xlsx", 1_800_000_000u64);
		let Got = merge_with(&pick_weights(&P, "ra", 1_800_000_000u64), Local.clone(), Files.clone());
		assert_eq!((Got[0].title.as_str(), Got[0].section), ("C:\\rapor.xlsx", Section::Best));
		assert_eq!(Got.iter().skip(1).map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Rapor Aracı", "Radyo", "C:\\raf.txt", "ra"]);
		note_pick(&mut P, "ra", "app:id-Radyo", 1_800_000_000u64);
		note_pick(&mut P, "ra", "app:id-Radyo", 1_800_000_000u64);
		let Got = merge_with(&pick_weights(&P, "ra", 1_800_000_000u64), Local.clone(), Files.clone());
		assert_eq!((Got[0].title.as_str(), Got[0].section), ("Radyo", Section::Best));
		assert_eq!(Got.iter().filter(|i| i.section == Section::Best).count(), 1);
		assert_eq!(Got.len(), 5, "nothing is lost and nothing shown twice");
		let mut Weak = Picks::new();
		note_pick(&mut Weak, "r", "app:id-Radyo", 1_800_000_000u64 - 200 * 86_400u64);
		assert!(merge_with(&pick_weights(&Weak, "ra", 1_800_000_000u64), Local.clone(), Files.clone()).iter().all(|i| i.section != Section::Best));
		let mut Gone = Picks::new();
		note_pick(&mut Gone, "ra", "app:id-Silinmiş", 1_800_000_000u64);
		assert!(merge_with(&pick_weights(&Gone, "ra", 1_800_000_000u64), Local, Files).iter().all(|i| i.section != Section::Best));

	}

	#[test]
	fn the_web_search_is_never_the_best_match() {

		let mut W = HashMap::new();
		W.insert("web:ra".to_string(), 9.0);
		let Got = merge_with(&W, vec![app("Radyo", 830), web("ra")], Vec::new());
		assert!(Got.iter().all(|i| i.section != Section::Best));

	}

	#[test]
	fn the_best_key_is_the_heaviest_from_the_threshold_on() {

		let mut W = HashMap::new();
		assert_eq!(best_key(&W), None);
		W.insert("app:a".to_string(), BEST_MIN - 0.01);
		assert_eq!(best_key(&W), None);
		W.insert("path:c:\\x".to_string(), 2.0);
		W.insert("app:b".to_string(), 1.0);
		assert_eq!(best_key(&W).map(String::as_str), Some("path:c:\\x"));

	}

	#[test]
	fn the_list_of_choices_stays_small() {

		let mut P = Picks::new();
		for I in 0..20u64 {
			note_pick(&mut P, "a", &format!("app:{I}"), 1_800_000_000u64 + I);
		}
		assert_eq!(P["a"].len(), MAX_PICKS_PER_QUERY);
		assert!(P["a"].contains_key("app:19"), "the newest choice stays");
		for I in 0..(MAX_PICK_QUERIES as u64 + 50) {
			note_pick(&mut P, &format!("q{I}"), "app:x", 1_800_000_000u64 + 100 + I);
		}
		assert!(P.len() <= MAX_PICK_QUERIES);
		assert!(P.contains_key(&format!("q{}", MAX_PICK_QUERIES + 49)), "the newest query stays");
		assert!(!P.contains_key("a"), "the oldest went");

	}

	#[test]
	fn a_picks_file_is_read_entry_by_entry_and_comes_back_as_it_was_written() {

		let mut P = Picks::new();
		note_pick(&mut P, "ph", "app:shop", 1_800_000_000u64);
		assert_eq!(parse_picks(&serde_json::to_vec(&P).unwrap()), P);
		let Mixed = br#"{"ph":{"app:shop":{"count":2,"last":5}},"x":"not a map","y":{"k":{"count":"many"}}}"#;
		let Got = parse_picks(Mixed);
		assert_eq!(Got.len(), 1);
		assert_eq!(Got["ph"]["app:shop"], Pick { count: 2, last: 5 });
		assert!(parse_picks(b"not json").is_empty());

	}

	#[cfg(target_os = "linux")]
	#[test]
	fn linux_result_drag_preserves_paths_and_folder_flags() {

		use super::{FileDragPaths, Target, result_drag_files};
		use std::path::PathBuf;
		for (Name, Dir) in [("/tmp/звіт 1.txt", false), ("/tmp/photos", true)] {
			let path = PathBuf::from(Name);
			let Target = Target::Path { path: path.clone(), dir: Dir };
			assert_eq!(result_drag_files(&Target), Some(FileDragPaths::new([(path, Dir)])));
		}
		for Name in ["/", "relative.txt"] {
			assert_eq!(result_drag_files(&Target::Path { path: Name.into(), dir: false }), None);
		}
		assert_eq!(result_drag_files(&Target::RecycleBin), None);

	}

	#[test]
	fn only_file_and_folder_targets_can_be_dragged_out() {

		use super::{Target, drag_path};
		use std::path::PathBuf;
		let File = PathBuf::from(r"C:\docs\report.pdf");
		let Dir = PathBuf::from(r"C:\docs");
		assert_eq!(drag_path(&Target::Path { path: File.clone(), dir: false }), Some(File));
		assert_eq!(drag_path(&Target::Path { path: Dir.clone(), dir: true }), Some(Dir));
		assert_eq!(drag_path(&Target::Path { path: PathBuf::from(r"C:\"), dir: true }), None);
		assert_eq!(drag_path(&Target::App { id: "app".into(), name: "App".into() }), None);
		assert_eq!(drag_path(&Target::Url { url: "https://example.com".into() }), None);
		assert_eq!(drag_path(&Target::Web { query: "rust".into() }), None);
		assert_eq!(drag_path(&Target::Setting { launch: "ms-settings:display".into(), name: "Display".into() }), None);
		assert_eq!(drag_path(&Target::Calc { result: "42".into() }), None);

	}

	#[test]
	fn drag_starts_only_past_the_threshold() {

		use super::moved_past_drag_threshold;
		use gpui::{point, px};
		let Origin = point(px(100.), px(200.));
		assert!(!moved_past_drag_threshold(Origin, Origin));
		assert!(!moved_past_drag_threshold(Origin, point(px(108.), px(200.))));
		assert!(!moved_past_drag_threshold(Origin, point(px(104.), px(204.))));
		assert!(moved_past_drag_threshold(Origin, point(px(109.), px(200.))));
		assert!(moved_past_drag_threshold(Origin, point(px(105.), px(204.))));

	}

	#[test]
	fn drag_completion_closes_on_drop_or_lost_focus() {

		use super::should_close_after_drag;
		assert!(should_close_after_drag(1, 42, 42), "dropped onto a target");
		assert!(!should_close_after_drag(0, 42, 42), "cancelled while quick search still has focus");
		assert!(should_close_after_drag(0, 42, 7), "cancelled after another window took focus");
		assert!(should_close_after_drag(0, 0, 0));

	}
}

#[cfg(test)]
mod installed_tests {
	#[test]
	fn the_search_stays_only_when_the_foreground_came_back_to_it() {

		assert!(super::stays_open(42, 42));
		assert!(!super::stays_open(42, 7), "another window took it");
		assert!(!super::stays_open(42, 0), "nobody has it after the wait");
		assert!(!super::stays_open(0, 0));

	}

	use super::still_installed;

	#[test]
	fn an_app_that_is_gone_is_not_offered_again() {

		let app = |Id: &str| fw_win::apps::App { id: Id.into(), name: String::new() };
		let List = vec![app(r"{6D809377-6AF0-444B-8957-A3773F02200E}\Image-Line\FL Studio 2026\FL64.exe")];
		assert!(!still_installed(r"{6D809377-6AF0-444B-8957-A3773F02200E}\Image-Line\FL Studio 2025\FL64.exe", &List));
		assert!(still_installed(r"{6d809377-6af0-444b-8957-a3773f02200e}\Image-Line\FL Studio 2026\FL64.exe", &List), "letters' case does not matter");
		assert!(still_installed("anything", &[]), "no list yet: nothing is taken away");

	}

	#[test]
	fn fullscreen_only_blocks_when_the_setting_is_off() {

		assert!(super::blocked_by_fullscreen(false, true));
		assert!(!super::blocked_by_fullscreen(false, false));
		assert!(!super::blocked_by_fullscreen(true, true));
		assert!(!super::blocked_by_fullscreen(true, false));

	}
}
