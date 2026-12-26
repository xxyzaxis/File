use crate::settings::SettingsExt as _;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{h_flex, v_flex};

use fw_ui::input::InputState;

use crate::addons::{self, AddonInfo, Manifest};
use crate::themes_market::{self, ThemeInfo, ThemeList};
use crate::settings_view::{button, card};
use crate::t;
use crate::theme::Palette;

struct Busy {
	done: Arc<AtomicU64>,
	total: u64,
	cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
	hyperdrive_seen: Option<u64>,
	hyperdrive_installed: Option<addons::Installed>,
	hyperdrive_checking: bool,
	manifest: Option<Result<Manifest, String>>,
	loading: bool,
	busy: HashMap<String, Busy>,
	errors: HashMap<String, String>,
	themes: Option<Result<ThemeList, String>>,
	themes_loading: bool,
	refreshing: bool,
	refresh_error: Option<String>,
	addon_search: Option<Entity<InputState>>,
	theme_search: Option<Entity<InputState>>,
	theme_query: String,
	theme_filter: ThemeFilter,
	theme_shown: usize,
	theme_hay: Vec<String>,
	theme_installed: std::collections::HashSet<String>,
	theme_first: (std::collections::HashSet<String>, String),
	logos: HashMap<String, Option<Arc<RenderImage>>>,
	logo_loading: std::collections::HashSet<String>,
	fresh_logos: std::collections::HashSet<String>,
	open: Option<String>,
	shots: HashMap<String, Option<(Arc<RenderImage>, f32)>>,
	shot_loading: std::collections::HashSet<String>,
	checking: std::collections::HashSet<String>,
	up_to_date: std::collections::HashSet<String>,
	hypersnip_tools: Option<bool>,
	hypersnip_tools_reading: bool,
	stats: HashMap<String, addons::Stats>,
	stats_asked: bool,
	fresh_stats: bool,
	addon_sort: AddonSort,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AddonSort {
	#[default]
	List,
	Downloads,
	Stars,
	Name,
}

fn sorted_addons(list: &[AddonInfo], mut Shown: Vec<usize>, Sort: AddonSort, stats: &HashMap<String, addons::Stats>) -> Vec<usize> {

	let Number = |I: &usize, Pick: fn(&addons::Stats) -> u64| std::cmp::Reverse(stats.get(&list[*I].id).map(Pick));
	match Sort {
		AddonSort::List => {}
		AddonSort::Downloads => Shown.sort_by_key(|I| Number(I, |s| s.downloads)),
		AddonSort::Stars => Shown.sort_by_key(|I| Number(I, |s| s.stars)),
		AddonSort::Name => Shown.sort_by_key(|&I| fw_core::entry::fold_case(&list[I].name)),
	}
	Shown

}

fn short_count(N: u64) -> String {

	let Scaled = |V: f64, Unit: &str| if V < 10. { format!("{V:.1}{Unit}").replace(".0", "") } else { format!("{V:.0}{Unit}") };
	match N {
		0..=999 => N.to_string(),
		1_000..=999_499 => Scaled(N as f64 / 1e3, "K"),
		_ => Scaled(N as f64 / 1e6, "M"),
	}

}

fn full_count(N: u64) -> String {

	let Digits = N.to_string();
	let mut Out = String::new();
	for (K, c) in Digits.chars().enumerate() {
		if K > 0 && (Digits.len() - K) % 3 == 0 {
			Out.push(',');
		}
		Out.push(c);
	}
	Out

}

const STATS_KEEP: std::time::Duration = std::time::Duration::from_secs(12 * 3600);
const STATS_KEEP_ON_REFRESH: std::time::Duration = std::time::Duration::from_secs(10 * 60);

fn load_stats(list: &[AddonInfo], Cx: &mut App) {

	let St = state(Cx);
	if St.stats_asked {
		return;
	}
	St.stats_asked = true;
	let Keep = if std::mem::take(&mut St.fresh_stats) { STATS_KEEP_ON_REFRESH } else { STATS_KEEP };
	let Wanted: Vec<(String, String)> = list.iter().filter(|A| addons::github_repo(&A.source).is_some()).map(|A| (A.id.clone(), A.source.clone())).collect();
	if Wanted.is_empty() {
		return;
	}
	Cx.spawn(async move |Cx| {
		let (Kept, Age) = Cx.background_spawn(async { addons::kept_stats() }).await;
		let Enough = kept_is_enough(Age, Some(Keep)) && Wanted.iter().all(|(Id, _)| Kept.contains_key(Id));
		let Shown = Kept.clone();
		Cx.update(|Cx| {
			state(Cx).stats = Shown;
			Cx.refresh_windows();
		});
		if Enough {
			return;
		}
		let Got = Cx
			.background_spawn(async move {
				let mut All = Kept;
				let mut Any = false;
				for (Id, Source) in Wanted {
					if let Ok(s) = addons::fetch_stats(&Source) {
						All.insert(Id, s);
						Any = true;
					}
				}
				if Any {
					addons::keep_stats(&All);
				}
				All
			})
			.await;
		Cx.update(|Cx| {
			state(Cx).stats = Got;
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn stats_marks(P: &Palette, s: addons::Stats, Full: bool) -> AnyElement {

	let Text = |N: u64| if Full { full_count(N) } else { short_count(N) };
	let Mark = |icon: L, N: u64| h_flex().gap_0p5().items_center().child(Icon::new(icon).size(px(11.)).text_color(P.text_tertiary)).child(Text(N));
	h_flex()
		.flex_shrink_0()
		.gap_2()
		.items_center()
		.text_xs()
		.text_color(P.text_tertiary)
		.child(Mark(L::Star, s.stars))
		.child(Mark(L::Download, s.downloads))
		.into_any_element()

}

fn chip(P: &Palette, Id: &'static str, Label: &str, On: bool) -> Stateful<Div> {

	let Over = if On { P.accent.opacity(0.2) } else { P.pressed };
	div()
		.id(Id)
		.h(px(28.))
		.px_3()
		.flex()
		.items_center()
		.rounded_full()
		.border_1()
		.border_color(if On { P.accent.opacity(0.0) } else { P.border })
		.bg(if On { P.accent.opacity(0.14) } else { P.hover })
		.text_xs()
		.text_color(if On { P.accent } else { P.text_secondary })
		.font_weight(if On { FontWeight::MEDIUM } else { FontWeight::NORMAL })
		.cursor_pointer()
		.tab_index(0)
		.hover(move |s| s.bg(Over))
		.child(Label.to_string())

}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
enum ThemeFilter {
	#[default]
	All,
	Dark,
	Light,
}

impl ThemeFilter {
	fn admits(self, Appearance: Option<&str>) -> bool {
		match (self, Appearance.map(str::trim)) {
			(ThemeFilter::All, _) | (_, None) | (_, Some("")) => true,
			(ThemeFilter::Dark, Some(A)) => A.eq_ignore_ascii_case("dark"),
			(ThemeFilter::Light, Some(A)) => A.eq_ignore_ascii_case("light"),
		}
	}
}

fn matching_themes(list: &[ThemeInfo], Hay: &[String], Query: &str, Filter: ThemeFilter) -> Vec<usize> {

	let Words: Vec<String> = Query.split_whitespace().map(fw_core::entry::fold_case).collect();
	(0..list.len())
		.filter(|&I| Filter.admits(list[I].appearance.as_deref()) && Hay.get(I).is_some_and(|H| Words.iter().all(|W| H.contains(W.as_str()))))
		.collect()

}

fn installed_first(list: &[ThemeInfo], mut Hits: Vec<usize>, Installed: &std::collections::HashSet<String>, Applied: &str) -> Vec<usize> {

	Hits.sort_by_key(|&I| {
		let Id = list[I].id.as_str();
		match (Installed.contains(Id), Id == Applied) {
			(true, true) => 0,
			(true, false) => 1,
			(false, _) => 2,
		}
	});
	Hits

}

fn start_theme_order(Cx: &mut App) {

	let Applied = Cx.global::<crate::settings::Settings>().theme_folder.clone();
	let St = state(Cx);
	St.theme_first = (St.theme_installed.clone(), Applied);

}

fn matching_addons(list: &[AddonInfo], Query: &str, WordsOf: impl Fn(&AddonInfo) -> String) -> Vec<usize> {

	let Words: Vec<String> = Query.split_whitespace().map(fw_core::entry::fold_case).collect();
	if Words.is_empty() {
		return (0..list.len()).collect();
	}
	(0..list.len())
		.filter(|&I| {
			let Hay = fw_core::entry::fold_case(&WordsOf(&list[I]));
			Words.iter().all(|W| Hay.contains(W.as_str()))
		})
		.collect()

}

fn addon_words(Info: &AddonInfo) -> String {

	let mut Text = format!("{} {} {}", Info.name, Info.id, Info.author.as_deref().unwrap_or(""));
	for Part in [Some(summary(Info)), details(Info), Info.summary.clone(), Info.description.clone()].into_iter().flatten() {
		Text.push(' ');
		Text.push_str(&Part);
	}
	Text

}

pub fn ensure_search(Window: &mut Window, Cx: &mut App) {

	if state(Cx).addon_search.is_none() {
		let E = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Eklenti ara")));
		Cx.observe(&E, |_, Cx| Cx.refresh_windows()).detach();
		state(Cx).addon_search = Some(E);
	}
	if state(Cx).theme_search.is_some() {
		return;
	}
	let E = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Tema ara")));
	Cx.observe(&E, |_, Cx| Cx.refresh_windows()).detach();
	state(Cx).theme_search = Some(E);

}

impl Global for State {}

#[cfg(windows)]
pub(crate) fn show_cloud_settings(Installed: bool, Window: &mut Window, Cx: &mut App) {

	crate::settings_view::open_addons(Window, Cx);
	if Installed {
		open_addon_page(crate::hyperdrive::ID, Cx);
		return;
	}
	ensure_search(Window, Cx);
	let Id = crate::hyperdrive::ID;
	state(Cx).open = Installed.then(|| Id.to_string());
	if let Some(Search) = state(Cx).addon_search.clone() {
		Search.update(Cx, |s, Cx| s.set_value(if Installed { Id } else { "" }, Window, Cx));
	}

}

fn state(Cx: &mut App) -> &mut State {

	if !Cx.has_global::<State>() {
		Cx.set_global(State::default());
	}
	Cx.global_mut::<State>()

}

fn installed_on_page(Id: &str, Cx: &mut App) -> Option<addons::Installed> {

	if Id != "hyperdrive" {
		return addons::installed(Id);
	}
	let Seen = addons::CHANGES.load(Ordering::Relaxed);
	let St = state(Cx);
	if St.hyperdrive_seen == Some(Seen) {
		return St.hyperdrive_installed.clone();
	}
	if !St.hyperdrive_checking {
		St.hyperdrive_checking = true;
		Cx.spawn(async move |Cx| {
			let Installed = Cx.background_spawn(async { addons::installed("hyperdrive") }).await;
			Cx.update(|Cx| {
				let St = state(Cx);
				St.hyperdrive_installed = Installed;
				St.hyperdrive_seen = Some(Seen);
				St.hyperdrive_checking = false;
				Cx.refresh_windows();
			});
		}).detach();
	}
	None

}

fn load(Cx: &mut App) {

	let St = state(Cx);
	if St.loading {
		return;
	}
	St.loading = true;
	Cx.spawn(async move |Cx| {
		let Got = Cx.background_spawn(async { addons::fetch_manifest() }).await;
		Cx.update(|Cx| {
			let St = Cx.global_mut::<State>();
			St.loading = false;
			St.manifest = Some(Got);
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn refresh_list(Cx: &mut App) {

	let St = state(Cx);
	if St.refreshing {
		return;
	}
	St.refreshing = true;
	St.refresh_error = None;
	St.hyperdrive_seen = None;
	St.up_to_date.clear();
	Cx.refresh_windows();
	Cx.spawn(async move |Cx| {
		let Got = Cx.background_spawn(async { addons::fetch_manifest().map(|M| (updates_in(&M, addons::installed), M)) }).await;
		Cx.update(|Cx| {
			let St = state(Cx);
			St.refreshing = false;
			match Got {
				Ok((Ups, M)) => {
					*WAITING.lock().unwrap() = Ups;
					St.fresh_logos = M.addons.iter().map(|A| A.id.clone()).collect();
					St.logos.clear();
					St.manifest = Some(Ok(M));
					St.stats_asked = false;
					St.fresh_stats = true;
					St.themes = None;
				}
				Err(E) => St.refresh_error = Some(E),
			}
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn description(Id: &str) -> Option<&'static str> {
	match Id {
		"hyperdrive" => Some(t!("Google Drive, OneDrive, Dropbox ve diğer bulut hesaplarınızdaki klasörlere göz atın ve dosya aktarın.")),
		"hyperdownload" => Some(t!("İndirme yöneticisi: bir dosyayı birçok bağlantıyla birden indirir, duraklatılıp kaldığı yerden sürdürülür; torrent ve magnet bağlantılarını da indirir")),
		"hypertask" => Some(t!("Görev yöneticisi: çalışan işlemler, hizmetler ve işlemci, bellek, disk, ağ ve ekran kartı kullanımı")),
		"inalterm" => Some(t!("Terminal: bölünmüş paneller, dosya ağacı, HyperGlass ve Zed temaları")),
		_ => None,
	}
}

fn details(Info: &AddonInfo) -> Option<String> {

	let Own = match Info.id.as_str() {
		"hyperdrive" => Some(t!("hyperdrive, rclone kullanır. Bulut klasörlerini sekmelerde açabilir, aktarımları Durum Merkezi'nde izleyebilirsiniz. hyperdrive'ı kaldırsanız da hesaplarınız rclone yapılandırmasında kalır.")),
		"hyperdownload" => Some(t!("Tarayıcının indirmelerini devralan indirme yöneticisi. Bir dosyayı birçok bağlantıya bölerek indirir; duraklatılan ya da kesilen indirme kaldığı yerden sürer. Torrent dosyalarını ve magnet bağlantılarını da indirir. İndirilenler foldwick'in içinde, kendi sayfasında listelenir.")),
		"hypertask" => Some(t!("Windows Görev Yöneticisi'nin yerine geçebilen görev yöneticisi: çalışan işlemleri ve hizmetleri listeler; işlemci, bellek, disk, ağ ve ekran kartı kullanımını gösterir.")),
		"inalterm" => Some(t!("Bir terminal: panelleri bölünebilir, yanında bir dosya ağacı vardır; HyperGlass zeminini ve Zed temalarını kullanır.")),
		_ => None,
	};
	Own.map(str::to_string).or_else(|| Info.description.clone()).or_else(|| Info.summary.clone()).filter(|T| !T.trim().is_empty())

}

fn usage(Info: &AddonInfo) -> Option<String> {

	let Own = match Info.id.as_str() {
		"hyperdrive" => Some(t!("Kurulumdan sonra aşağıdaki “hyperdrive hesaplarını göster” seçeneğini açın. Bir hesap ekleyip kenar çubuğundan seçin.")),
		"hyperdownload" => Some(t!("Kurulunca kenar çubuğuna hyperdownload satırı gelir; indirmeler orada görünür. Tarayıcıdan indirme alması için aşağıdaki tarayıcı uzantısını tarayıcınıza yükleyin. İndirme klasörünü ve sayfanın sekmede mi ayrı pencerede mi açılacağını aşağıdaki ayarlardan seçersiniz.")),
		"hypertask" => Some(t!("Aç düğmesiyle ya da Başlat menüsünden başlatılır; isterseniz masaüstüne kısayolu konur. Aşağıdaki ayar açıkken Dock'un sağ tık menüsündeki ve Başlat'taki Görev Yöneticisi de HyperTask'ı açar.")),
		"inalterm" => Some(t!("Aç düğmesiyle ya da Başlat menüsünden başlatılır. Kuruluyken foldwick'in terminal seçiminde de yer alır: \"Terminalde aç\" komutu klasörü inalterm'de açabilir.")),
		_ => None,
	};
	Own.map(str::to_string).or_else(|| Info.usage.clone()).filter(|T| !T.trim().is_empty())

}

fn summary(Info: &AddonInfo) -> String {
	description(&Info.id).map(str::to_string).or_else(|| Info.summary.clone()).unwrap_or_default()
}

fn shot(Url: &str, Cx: &mut App) -> Option<(Arc<RenderImage>, f32)> {

	let St = state(Cx);
	if let Some(Got) = St.shots.get(Url) {
		return Got.clone();
	}
	if !(Url.starts_with("https://") || Url.starts_with("thumbnail:")) || !St.shot_loading.insert(Url.to_string()) {
		return None;
	}
	let Url = Url.to_string();
	Cx.spawn(async move |Cx| {
		let From = Url.clone();
		let Got = Cx.background_spawn(async move { read_shot(&From) }).await;
		Cx.update(|Cx| {
			let St = state(Cx);
			St.shot_loading.remove(&Url);
			St.shots.insert(Url, Got);
			Cx.refresh_windows();
		});
	})
	.detach();
	None

}

fn shot_path(Url: &str) -> Option<std::path::PathBuf> {

	use sha2::{Digest, Sha256};
	let name: String = Sha256::digest(Url.as_bytes()).iter().take(12).map(|B| format!("{B:02x}")).collect();
	Some(addons::root()?.join("shots").join(name))

}

fn kept_is_enough(Age: Option<std::time::Duration>, MaxAge: Option<std::time::Duration>) -> bool {
	Age.is_some_and(|A| MaxAge.is_none_or(|M| A <= M))
}

fn file_age(Path: &std::path::Path) -> Option<std::time::Duration> {
	Some(std::fs::metadata(Path).ok()?.modified().ok()?.elapsed().unwrap_or_default())
}

const LOGO_KEEP: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

fn read_shot(Url: &str) -> Option<(Arc<RenderImage>, f32)> {

	if let Some(Hex) = Url.strip_prefix("thumbnail:") {
		if Hex.len() > 128 * 1024 || !Hex.is_ascii() || Hex.len() % 2 != 0 {
			return None;
		}
		let Bytes = (0..Hex.len()).step_by(2).map(|I| u8::from_str_radix(&Hex[I..I+2], 16)).collect::<Result<Vec<_>, _>>().ok()?;
		return decode_shot(&Bytes);
	}
	let Path = shot_path(Url);
	if let Some(Kept) = Path.as_ref().and_then(|P| std::fs::read(P).ok()).and_then(|B| decode_shot(&B)) {
		return Some(Kept);
	}
	let Fresh = addons::read_source_max(Url, 8 << 20).ok().filter(|B| decode_shot(B).is_some());
	if let (Some(Bytes), Some(Path)) = (&Fresh, &Path) {
		if let Some(Dir) = Path.parent() {
			let _ = std::fs::create_dir_all(Dir);
		}
		let _ = std::fs::write(Path, Bytes);
	}
	let Bytes = Fresh.or_else(|| Path.and_then(|P| std::fs::read(P).ok()))?;
	decode_shot(&Bytes)

}

fn decode_shot(Bytes: &[u8]) -> Option<(Arc<RenderImage>, f32)> {

	let mut Reader = image::ImageReader::new(std::io::Cursor::new(Bytes)).with_guessed_format().ok()?;
	let mut Limits = image::Limits::default();
	Limits.max_image_width = Some(8192);
	Limits.max_image_height = Some(8192);
	Reader.limits(Limits);
	let Img = Reader.decode().ok()?;
	if Img.width() == 0 || Img.height() == 0 {
		return None;
	}
	let Ratio = Img.width() as f32 / Img.height() as f32;
	let H = (180.0f32 as u32 * 2).min(Img.height());
	let W = ((H as f32 * Ratio).round() as u32).max(1);
	let mut Buf = Img.resize_exact(W, H, image::imageops::FilterType::Lanczos3).to_rgba8();
	crate::icon_theme::to_bgra(Buf.as_mut());
	Some((Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])), Ratio))

}

pub(crate) fn install_blocking(Info: &AddonInfo, UpdateOnly: bool, Progress: &dyn Fn(u64, u64), Cancelled: &dyn Fn() -> bool) -> Result<(), String> {

	#[cfg(not(windows))]
	let _ = UpdateOnly;
	#[cfg(windows)]
	if Info.id == crate::hyperdrive::ID {
		return crate::hyperdrive::change_files(|| {
			if UpdateOnly && !newer_than_installed(Info, addons::installed(&Info.id).as_ref()) {
				return Ok(());
			}
			addons::install(Info, Progress, Cancelled).map(|_| ())
		}, false);
	}
	let Hd = Info.id == crate::hyperdownload::ID;
	let WasRunning = Hd
		&& addons::installed(&Info.id).is_some()
		&& crate::hyperdownload::running().is_some_and(|Rpc| {
			let _ = Rpc.call("aria2.shutdown", vec![]);
			true
		});
	if WasRunning {
		let Until = std::time::Instant::now() + std::time::Duration::from_secs(8);
		while std::time::Instant::now() < Until && crate::hyperdownload::running().is_some() {
			std::thread::sleep(std::time::Duration::from_millis(150));
		}
	}
	let R = addons::install(Info, Progress, Cancelled).map(|_| ());
	if R.is_ok() && Hd {
		crate::hyperdownload::register_host();
	}
	if WasRunning {
		let _ = crate::hyperdownload::connect();
	}
	if R.is_ok()
		&& Info.id == "hypersnip"
		&& let Some(Exe) = addons::program(&Info.id)
		&& let Err(E) = std::process::Command::new(&Exe).arg("--resident").spawn()
	{
		log::warn!("add-on: the updated hypersnip did not start: {E}");
	}
	R

}

fn downloading(Active: &[serde_json::Value]) -> bool {

	let Num = |V: &serde_json::Value| V.as_str().and_then(|s| s.parse::<u64>().ok()).or_else(|| V.as_u64()).unwrap_or(0);
	Active.iter().any(|D| {
		let Total = Num(&D["totalLength"]);
		Total == 0 || Num(&D["completedLength"]) < Total
	})

}

fn hd_busy() -> bool {
	crate::hyperdownload::running()
		.and_then(|Rpc| Rpc.call("aria2.tellActive", vec![]).ok())
		.and_then(|V| V.as_array().cloned())
		.is_some_and(|list| downloading(&list))
}

fn newer_than_installed(Info: &AddonInfo, Have: Option<&addons::Installed>) -> bool {
	Have.is_some_and(|H| addons::newer(&Info.version, &H.version))
}

fn updates_in(M: &Manifest, mut Installed: impl FnMut(&str) -> Option<addons::Installed>) -> Vec<AddonInfo> {
	M.addons
		.iter()
		.filter(|I| I.file().is_some() && newer_than_installed(I, Installed(&I.id).as_ref()))
		.cloned()
		.collect()
}

static WAITING: std::sync::Mutex<Vec<AddonInfo>> = std::sync::Mutex::new(Vec::new());

pub fn update_waiting() -> Option<String> {
	WAITING.lock().ok()?.first().map(|I| format!("{} {}", I.name, I.version))
}

pub fn start_checks(Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(std::time::Duration::from_secs(30)).await;
		loop {
			if Cx.background_spawn(async { addons::any_installed() }).await {
				if let Ok((Ups, M)) = Cx.background_spawn(async { addons::fetch_manifest().map(|M| (updates_in(&M, addons::installed), M)) }).await {
					let Auto = Cx.update(|Cx| {
						state(Cx).manifest = Some(Ok(M));
						Cx.global::<crate::settings::Settings>().addons_auto_update
					});
					*WAITING.lock().unwrap() = Ups.clone();
					Cx.update(|Cx| Cx.refresh_windows());
					if Auto {
						for Info in Ups {
							if !Cx.background_spawn(async { hd_busy() }).await {
								let _ = Cx.update(|Cx| update_now(Info, Cx));
							}
						}
					}
				}
			}
			Cx.background_executor().timer(std::time::Duration::from_secs(6 * 60 * 60)).await;
		}
	})
	.detach();
}

pub fn update_waiting_now(Cx: &mut App) {

	let list = WAITING.lock().map(|W| W.clone()).unwrap_or_default();
	for Info in list {
		update_now(Info, Cx);
	}

}

fn update_now(Info: AddonInfo, Cx: &mut App) {

	if state(Cx).busy.contains_key(&Info.id) {
		return;
	}
	let Title = format!("{} {} {}", t!("Eklenti güncelleniyor:"), Info.name, Info.version);
	let Id = Info.id.clone();
	let OnDone: crate::status_center::OnDone = Box::new(move |IsOk, Cx: &mut App| {
		if IsOk {
			if let Ok(mut W) = WAITING.lock() {
				W.retain(|I| I.id != Id);
			}
		}
		Cx.refresh_windows();
	});
	crate::status_center::start_with_id(
		Cx,
		Title,
		move |T| {
			let Progress = |Done: u64, Total: u64| (T.on_progress)((Total / 1024) as u32, (Done / 1024) as u32, None);
			install_blocking(&Info, true, &Progress, &|| T.cancel.load(Ordering::Relaxed)).map(|_| true).map_err(|E| anyhow::anyhow!(E))
		},
		Some(OnDone),
	);

}

fn install(Info: AddonInfo, UpdateOnly: bool, Cx: &mut App) {

	let Id = Info.id.clone();
	let Done = Arc::new(AtomicU64::new(0));
	let Cancel = Arc::new(AtomicBool::new(false));
	let Total = Info.file().map_or(0, |F| F.size);
	let St = state(Cx);
	St.errors.remove(&Id);
	St.busy.insert(Id.clone(), Busy { done: Done.clone(), total: Total, cancel: Cancel.clone() });
	Cx.spawn({
		let Id = Id.clone();
		async move |Cx| {
			loop {
				Cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
				let Going = Cx.update(|Cx| {
					Cx.refresh_windows();
					Cx.try_global::<State>().is_some_and(|s| s.busy.contains_key(&Id))
				});
				if !Going {
					break;
				}
			}
		}
	})
	.detach();
	Cx.spawn(async move |Cx| {
		let (D, c) = (Done.clone(), Cancel.clone());
		let InstalledId = Info.id.clone();
		let Got = Cx
			.background_spawn(async move { install_blocking(&Info, UpdateOnly, &|N, _| D.store(N, Ordering::Relaxed), &|| c.load(Ordering::Relaxed)) })
			.await;
		Cx.update(|Cx| {
			if Got.is_ok() {
				if let Ok(mut W) = WAITING.lock() {
					W.retain(|I| I.id != InstalledId);
				}
				let Current = Cx.global::<crate::settings::Settings>().terminal_path.clone();
				if let Some(To) = terminal_after_install(&InstalledId, &Current) {
					crate::settings::update(Cx, |s| s.choose_terminal(To));
				}
			}
			let St = Cx.global_mut::<State>();
			St.busy.remove(&Id);
			if let Err(E) = Got {
				St.errors.insert(Id, E);
			}
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn remove(Id: String, Cx: &mut App) {

	let Undo = state(Cx)
		.manifest
		.as_ref()
		.and_then(|M| M.as_ref().ok())
		.and_then(|M| M.addons.iter().find(|A| A.id == Id))
		.and_then(|A| A.uninstall.clone())
		.filter(|A| A.starts_with("--") && !A.contains(char::is_whitespace));
	let Task = Cx.background_spawn({
		let Id = Id.clone();
		async move {
			#[cfg(windows)]
			if Id == crate::hyperdrive::ID {
				return crate::hyperdrive::change_files(|| addons::remove(&Id), true);
			}
			if let (Some(Arg), Some(Exe)) = (&Undo, addons::program(&Id))
				&& let Ok(mut Child) = std::process::Command::new(&Exe).arg(Arg).spawn()
			{
				let Until = std::time::Instant::now() + std::time::Duration::from_secs(120);
				while std::time::Instant::now() < Until && matches!(Child.try_wait(), Ok(None)) {
					std::thread::sleep(std::time::Duration::from_millis(100));
				}
			}
			if Id == crate::hyperdownload::ID {
				crate::hyperdownload::unregister_host();
				if let Some(Rpc) = crate::hyperdownload::running() {
					let _ = Rpc.call("aria2.shutdown", vec![]);
				}
			}
			if let Some(Dir) = addons::dir_of(&Id) {
				let Until = std::time::Instant::now() + std::time::Duration::from_secs(3);
				while std::time::Instant::now() < Until && !fw_win::folder_procs::running_in(&Dir).is_empty() {
					std::thread::sleep(std::time::Duration::from_millis(100));
				}
				fw_win::folder_procs::end_in(&Dir, std::time::Duration::from_secs(3));
			}
			addons::remove(&Id)
		}
	});
	Cx.spawn(async move |Cx| {
		let Got = Task.await;
		let _ = Cx.update(|Cx| {
			#[cfg(windows)]
			if Got.is_ok() && Id == crate::hyperdrive::ID {
				if let Ok(mut Waiting) = WAITING.lock() {
					Waiting.retain(|I| I.id != Id);
				}
				crate::settings::update(Cx, |s| s.hyperdrive_enabled = false);
			}
			let St = state(Cx);
			let Gone = Got.is_ok() && Id == crate::ctx_menu::INALTERM;
			match Got {
				Ok(()) => {
					St.errors.remove(&Id);
				}
				Err(E) => {
					St.errors.insert(Id, format!("{}: {E}", t!("Kaldırılamadı (program açık olabilir)")));
				}
			}
			if Gone && fw_win::shell::is_inalterm(&Cx.global::<crate::settings::Settings>().terminal_path) {
				crate::settings::update(Cx, |s| s.choose_terminal(String::new()));
			}
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn start_program(Exe: std::path::PathBuf, Extra: Option<&'static str>, Cx: &mut App) {
	start_program_with(Exe, Extra.map(str::to_string).into_iter().collect(), Cx)
}

pub(crate) fn start_program_with(Exe: std::path::PathBuf, Extra: Vec<String>, Cx: &mut App) {

	let s = Cx.global::<crate::settings::Settings>();
	let Theme = match s.theme {
		crate::settings::ThemePref::System => "system",
		crate::settings::ThemePref::Light => "light",
		crate::settings::ThemePref::Dark => "dark",
		crate::settings::ThemePref::Black => "black",
	};
	let mut Args = vec!["--theme".to_string(), Theme.to_string(), "--lang".to_string(), s.language.code().to_string()];
	Args.extend(Extra);
	crate::addon_look::refresh(Cx);
	let Look = crate::addon_look::path();
	std::thread::spawn(move || {
		let mut Cmd = std::process::Command::new(&Exe);
		Cmd.args(&Args);
		if let Some(Look) = Look {
			Cmd.env("FOLDWICK_LOOK", Look);
		}
		if let Err(E) = Cmd.spawn() {
			log::warn!("add-on: could not start {}: {E}", Exe.display());
		}
	});

}

fn open_url(Url: String) {
	std::thread::spawn(move || {
		let _ = fw_win::shell::open(std::path::Path::new(&Url));
	});
}

fn download_folder_card(P: &Palette, Cx: &mut App) -> AnyElement {

	let s = Cx.global::<crate::settings::Settings>();
	let Custom = !s.hd_downloads.trim().is_empty();
	let Shown = crate::hyperdownload::download_folder(s).map(|D| D.display().to_string()).unwrap_or_default();
	card(
		P,
		L::FolderDown,
		t!("İndirme klasörü"),
		Some(Shown.as_str()),
		h_flex()
			.gap_2()
			.children(Custom.then(|| {
				button("hd-downloads-reset", P, t!("Varsayılan"), |_, Cx| {
					crate::settings::update(Cx, |s| s.hd_downloads.clear());
					let Now = Cx.global::<crate::settings::Settings>().clone();
					Cx.background_spawn(async move { crate::hyperdownload::register_host_with(&Now) }).detach();
				})
			}))
			.child(button("hd-downloads", P, t!("Değiştir…"), |_, Cx| {
				let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
				let Title = t!("İndirmelerin klasörünü seçin");
				fw_win::sta::run(move |Owner| {
					let _ = Tx.send(fw_win::dialogs::pick(Owner, Title, fw_win::dialogs::Pick::Folder));
				});
				Cx.spawn(async move |Cx| {
					if let Ok(Some(Path)) = Rx.await {
						let _ = Cx.update(|Cx| {
							crate::settings::update(Cx, |s| s.hd_downloads = Path.to_string_lossy().into_owned());
							let Now = Cx.global::<crate::settings::Settings>().clone();
							Cx.background_spawn(async move { crate::hyperdownload::register_host_with(&Now) }).detach();
						});
					}
				})
				.detach();
			}))
			.into_any_element(),
	)

}

fn extension_key(Id: &str) -> String {
	format!("{Id}-extension")
}

fn extension_card(Info: &AddonInfo, P: &Palette, Cx: &mut App) -> Option<AnyElement> {

	Info.extension.as_ref()?;
	let Key = extension_key(&Info.id);
	let Busy = state(Cx).busy.contains_key(&Key);
	let Error = state(Cx).errors.get(&Key).cloned();
	let mut Desc = t!("Tarayıcının indirmelerini hyperdownload'a verir. Henüz mağazalarda değil, elle yüklenir: tarayıcınızın düğmesine basın (klasör hazırlanır, yolu panoya kopyalanır, tarayıcı açılır). Tarayıcıda adres çubuğuna chrome://extensions yazın (Edge: edge://extensions, Brave: brave://extensions), Geliştirici modunu açın, \"Paketlenmemiş öğe yükle\"ye basın ve klasör kutusuna yolu yapıştırın.").to_string();
	if let (Some(V), Some(Dir)) = (addons::extension_version(&Info.id), addons::extension_dir(&Info.id)) {
		Desc.push('\n');
		Desc.push_str(&format!("{} {V} · {}", t!("Hazır olan sürüm:"), Dir.display()));
	}
	if let Some(E) = &Error {
		Desc.push('\n');
		Desc.push_str(E);
	}
	let Browsers = crate::hyperdownload::browsers();
	if Browsers.is_empty() {
		Desc.push('\n');
		Desc.push_str(t!("Chrome, Edge, Brave, Yandex Browser, Vivaldi ya da Opera bulunamadı."));
	}
	let Control: AnyElement = if Busy {
		div().text_sm().text_color(P.text_secondary).child(t!("Hazırlanıyor…")).into_any_element()
	} else {
		let mut Row = h_flex().gap_2();
		for B in Browsers {
			let (Info, Exe) = (Info.clone(), B.exe);
			Row = Row.child(button(SharedString::from(format!("hd-extension-{}", B.name)), P, B.name, move |_, Cx| load_extension(Info.clone(), Exe.clone(), Cx)));
		}
		Row.into_any_element()
	};
	Some(card(P, L::Puzzle, t!("Tarayıcı uzantısı"), Some(&Desc), Control))

}

fn load_extension(Info: AddonInfo, Exe: std::path::PathBuf, Cx: &mut App) {

	let Key = extension_key(&Info.id);
	let St = state(Cx);
	St.errors.remove(&Key);
	St.busy.insert(Key.clone(), Busy { done: Arc::new(AtomicU64::new(0)), total: 0, cancel: Arc::new(AtomicBool::new(false)) });
	Cx.refresh_windows();
	Cx.spawn(async move |Cx| {
		let Got = Cx
			.background_spawn(async move {
				match (addons::extension_version(&Info.id), addons::extension_dir(&Info.id)) {
					(Some(V), Some(Dir)) if V == Info.version => Ok(Dir),
					_ => addons::install_extension(&Info, &|| false),
				}
			})
			.await;
		Cx.update(|Cx| {
			let Failed = match Got {
				Ok(Dir) => {
					Cx.write_to_clipboard(ClipboardItem::new_string(Dir.to_string_lossy().into_owned()));
					std::process::Command::new(&Exe).spawn().err().map(|E| format!("{}: {E}", Exe.display()))
				}
				Err(E) => Some(E),
			};
			let St = Cx.global_mut::<State>();
			St.busy.remove(&Key);
			if let Some(E) = Failed {
				St.errors.insert(Key, E);
			}
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn logo(Info: &AddonInfo, Cx: &mut App) -> Option<Arc<RenderImage>> {

	let St = state(Cx);
	if let Some(L) = St.logos.get(&Info.id) {
		return L.clone();
	}
	let Url = Info.icon.clone().filter(|U| U.starts_with("https://"))?;
	if !St.logo_loading.insert(Info.id.clone()) {
		return None;
	}
	let Id = Info.id.clone();
	let Fresh = St.fresh_logos.remove(&Info.id);
	Cx.spawn(async move |Cx| {
		let Key = Id.clone();
		let Got = Cx.background_spawn(async move { read_logo(&Key, &Url, Fresh) }).await;
		Cx.update(|Cx| {
			let St = state(Cx);
			St.logo_loading.remove(&Id);
			St.logos.insert(Id, Got);
			Cx.refresh_windows();
		});
	})
	.detach();
	None

}

fn logo_path(Id: &str, Url: &str) -> Option<std::path::PathBuf> {

	if Id.is_empty() || !Id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) || Id.starts_with('.') {
		return None;
	}
	let Ext = Url.rsplit('.').next().filter(|E| matches!(E.to_ascii_lowercase().as_str(), "png" | "ico" | "svg")).unwrap_or("png");
	Some(addons::root()?.join("logos").join(format!("{Id}.{}", Ext.to_ascii_lowercase())))

}

fn read_logo(Id: &str, Url: &str, FreshWanted: bool) -> Option<Arc<RenderImage>> {

	let Path = logo_path(Id, Url);
	if !FreshWanted
		&& kept_is_enough(Path.as_deref().and_then(file_age), Some(LOGO_KEEP))
		&& let Some(Kept) = Path.as_ref().and_then(|P| std::fs::read(P).ok()).and_then(|B| decode_logo(&B, Url))
	{
		return Some(Kept);
	}
	let Fresh = addons::read_source_max(Url, 2 << 20).ok().filter(|B| decode_logo(B, Url).is_some());
	if let (Some(Bytes), Some(Path)) = (&Fresh, &Path) {
		if let Some(Dir) = Path.parent() {
			let _ = std::fs::create_dir_all(Dir);
		}
		let _ = std::fs::write(Path, Bytes);
	}
	let Bytes = Fresh.or_else(|| Path.and_then(|P| std::fs::read(P).ok()))?;
	decode_logo(&Bytes, Url)

}

fn decode_logo(Bytes: &[u8], Url: &str) -> Option<Arc<RenderImage>> {

	if Url.to_ascii_lowercase().ends_with(".svg") {
		return crate::icon_theme::raster_svg_bytes(Bytes, 88);
	}
	let Img = image::load_from_memory(Bytes).ok()?;
	let mut Buf = Img.resize(88, 88, image::imageops::FilterType::Lanczos3).to_rgba8();
	crate::icon_theme::to_bgra(Buf.as_mut());
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

const PAGES: [(&str, crate::settings_nav::Sub); 5] = {
	use crate::settings_nav::Sub;
	[
		(crate::hyperdownload::ID, Sub::AddonHyperDownload),
		("hypertask", Sub::AddonHyperTask),
		(crate::ctx_menu::INALTERM, Sub::AddonInalterm),
		("hypersnip", Sub::AddonHypersnip),
		("hyperdrive", Sub::AddonHyperdrive),
	]
};

static PAGES_INSTALLED: AtomicU8 = AtomicU8::new(0);
static PAGES_READ_AT: AtomicU64 = AtomicU64::new(u64::MAX);
static PAGES_KNOWN: AtomicBool = AtomicBool::new(false);

pub(crate) fn pages_known() -> bool {
	PAGES_KNOWN.load(Ordering::Relaxed)
}

pub(crate) fn id_of_page(sub: crate::settings_nav::Sub) -> Option<&'static str> {
	PAGES.iter().find(|X| X.1 == sub).map(|X| X.0)
}

fn page_of(Id: &str) -> Option<crate::settings_nav::Sub> {
	PAGES.iter().find(|X| X.0 == Id && has_settings(Id)).map(|X| X.1)
}

pub(crate) fn has_page(sub: crate::settings_nav::Sub) -> bool {
	PAGES.iter().position(|X| X.1 == sub).is_some_and(|I| has_settings(PAGES[I].0) && PAGES_INSTALLED.load(Ordering::Relaxed) & (1 << I) != 0)
}

fn note_installed(Id: &str) {
	if let Some(I) = PAGES.iter().position(|X| X.0 == Id) {
		PAGES_INSTALLED.fetch_or(1 << I, Ordering::Relaxed);
	}
}

pub(crate) fn watch_pages(Cx: &mut App) {

	let Now = addons::CHANGES.load(Ordering::Relaxed);
	if PAGES_READ_AT.swap(Now, Ordering::Relaxed) == Now {
		return;
	}
	Cx.spawn(async move |Cx| {
		let Mask = Cx
			.background_spawn(async { PAGES.iter().enumerate().filter(|(_, (Id, _))| addons::installed(Id).is_some()).fold(0u8, |M, (I, _)| M | (1 << I)) })
			.await;
		let Changed = PAGES_INSTALLED.swap(Mask, Ordering::Relaxed) != Mask;
		let First = !PAGES_KNOWN.swap(true, Ordering::Relaxed);
		if Changed || First {
			Cx.update(|Cx| Cx.refresh_windows());
		}
	})
	.detach();

}

fn open_addon_page(Id: &str, Cx: &mut App) {
	if let Some(sub) = page_of(Id) {
		note_installed(Id);
		crate::settings_view::open_place(crate::settings_nav::Place::sub(sub), Cx);
		Cx.refresh_windows();
	}
}

fn has_settings(Id: &str) -> bool {
	Id == crate::hyperdownload::ID || Id == "hypertask" || Id == crate::ctx_menu::INALTERM || Id == "hypersnip" || (cfg!(windows) && Id == "hyperdrive")
}

fn hypersnip_tools(Cx: &mut App) -> bool {

	let St = state(Cx);
	if St.hypersnip_tools.is_none() && !St.hypersnip_tools_reading {
		St.hypersnip_tools_reading = true;
		Cx.spawn(async move |Cx| {
			let On = Cx.background_spawn(async { addons::hypersnip_tools() }).await;
			Cx.update(|Cx| {
				let St = state(Cx);
				St.hypersnip_tools = Some(On);
				St.hypersnip_tools_reading = false;
				Cx.refresh_windows();
			});
		})
		.detach();
	}
	state(Cx).hypersnip_tools.unwrap_or(true)

}

fn set_hypersnip_tools(On: bool, Cx: &mut App) {

	state(Cx).hypersnip_tools = Some(On);
	Cx.refresh_windows();
	Cx.spawn(async move |Cx| {
		let R = Cx.background_spawn(async move { addons::set_hypersnip_tools(On) }).await;
		Cx.update(|Cx| {
			let St = state(Cx);
			match R {
				Ok(()) => {
					St.errors.remove("hypersnip");
				}
				Err(E) => {
					log::warn!("add-on: hypersnip's setting was not written: {E}");
					St.errors.insert("hypersnip".into(), E);
					St.hypersnip_tools = None;
				}
			}
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn terminal_after_install(Id: &str, Current: &str) -> Option<String> {
	(Id == crate::ctx_menu::INALTERM && Current.trim().is_empty()).then(|| crate::ctx_menu::INALTERM.to_string())
}

fn check_one(Id: String, Cx: &mut App) {

	let St = state(Cx);
	if !St.checking.insert(Id.clone()) {
		return;
	}
	St.up_to_date.remove(&Id);
	Cx.refresh_windows();
	Cx.spawn(async move |Cx| {
		let Got = Cx.background_spawn(async { addons::fetch_manifest() }).await;
		Cx.update(|Cx| {
			let Installed = installed_on_page(&Id, Cx);
			let St = state(Cx);
			St.checking.remove(&Id);
			match Got {
				Ok(M) => {
					let Newer = M.addons.iter().find(|I| I.id == Id).is_some_and(|I| {
						I.file().is_some() && newer_than_installed(I, Installed.as_ref())
					});
					if !Newer {
						St.up_to_date.insert(Id.clone());
					}
					St.errors.remove(&Id);
					St.manifest = Some(Ok(M));
				}
				Err(E) => {
					St.errors.insert(Id, E);
				}
			}
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn addon_settings(Id: &str, Info: Option<&AddonInfo>, P: &Palette, Cx: &mut App) -> Vec<AnyElement> {

	let mut Out = Vec::new();
	match Id {
		#[cfg(windows)]
		crate::hyperdrive::ID => {
			let On = Cx.global::<crate::settings::Settings>().hyperdrive_enabled;
			let Error = (On && crate::hyperdrive::failed()).then(|| t!("hyperdrive yanıt vermedi. Yeniden denemek için kapatıp açın."));
			Out.push(card(
				P,
				L::Cloud,
				t!("hyperdrive hesaplarını göster"),
				Error.or(Some(t!("hyperdrive, rclone kullanır. Hesap bilgileri rclone yapılandırmasında saklanır."))),
				crate::settings_view::switch("hyperdrive-enabled", P, On, move |_, Cx| crate::settings::update(Cx, |s| s.hyperdrive_enabled = !On)),
			));
			if On && matches!(crate::hyperdrive::accounts(Cx), crate::hyperdrive::Accounts::Ready(_)) {
				Out.push(card(P, L::Plus, t!("hyperdrive hesabı ekle"), None,
					button("hyperdrive-add", P, t!("Ekle"), crate::hyperdrive::account::show)));
			}
		}
		crate::hyperdownload::ID => {
			if crate::hyperdownload::window_exe().is_some() {
				Out.push(card(P, L::Settings, t!("hyperdownload'ın kendi ayarları"), Some(t!("Hız sınırı, sıra ve torrent ayarları hyperdownload'ın penceresinde")),
					button("hd-window-settings", P, t!("Aç"), |_, Cx| { crate::hyperdownload::open_window(vec!["--settings".into()], Cx); })));
			}
			Out.push(download_folder_card(P, Cx));
			let Own = Cx.global::<crate::settings::Settings>().hd_own_window;
			Out.push(card(
				P,
				L::PictureInPicture2,
				t!("İndirilenler ayrı pencerede açılsın"),
				Some(t!("Kenar çubuğundaki hyperdownload satırı, sayfayı sekme yerine kendi penceresinde açar")),
				crate::settings_view::switch("hd-own-window", P, Own, move |_, Cx| crate::settings::update(Cx, |s| s.hd_own_window = !Own)),
			));
			if crate::hyperdownload::window_exe().is_some() {
				let InTab = Cx.global::<crate::settings::Settings>().hd_downloads_in_tab;
				Out.push(card(
					P,
					L::PanelTop,
					t!("İndirilenler foldwick sekmesinde açılsın"),
					Some(t!("Kenar çubuğundaki hyperdownload satırı, hyperdownload'ın kendi penceresi yerine foldwick'in sayfasını açar")),
					crate::settings_view::switch("hd-in-tab", P, InTab, move |_, Cx| crate::settings::update(Cx, |s| s.hd_downloads_in_tab = !InTab)),
				));
			}
			let Notices = Cx.global::<crate::settings::Settings>().hd_torrent_notices;
			Out.push(card(
				P,
				L::Bell,
				t!("Torrent başlayınca ve bitince bildir"),
				Some(t!("Windows bildirimi gösterir: videoysa İzle düğmesiyle, bitince Klasörde göster ile")),
				crate::settings_view::switch("hd-torrent-notices", P, Notices, move |_, Cx| crate::settings::update(Cx, |s| s.hd_torrent_notices = !Notices)),
			));
			if let Some(Info) = Info {
				Out.extend(extension_card(Info, P, Cx));
			}
		}
		crate::ctx_menu::INALTERM => {
			let On = fw_win::shell::is_inalterm(&Cx.global::<crate::settings::Settings>().terminal_path);
			Out.push(card(
				P,
				L::SquareTerminal,
				t!("foldwick'in terminali inalterm olsun"),
				Some(t!("Sağ tık menüsündeki \"Terminalde aç\" ve \"Terminalde yönetici olarak aç\" satırları, araç çubuğundaki terminal düğmesi ve kısayolu inalterm'i açar. Kapalıyken terminal kendiliğinden seçilir; başka bir terminali Ayarlar'daki terminal seçiminden belirleyebilirsiniz.")),
				crate::settings_view::switch("addon-inalterm-default", P, On, move |_, Cx| {
					crate::settings::update(Cx, |s| s.choose_terminal(if On { String::new() } else { crate::ctx_menu::INALTERM.to_string() }))
				}),
			));
		}
		"hypersnip" => {
			let Snip = Cx.global::<crate::settings::Settings>().hypersnip_snip;
			Out.push(card(
				P,
				L::Scissors,
				t!("Ekran alıntısını hypersnip alsın"),
				Some(t!("Win+Shift+S, kontrol merkezindeki Ekran alıntısı düğmesi ve foldwick --snip, foldwick'in kendi alıntısı yerine hypersnip'i açar. hypersnip açılamazsa foldwick'in kendi alıntısı çalışır.")),
				crate::settings_view::switch("addon-hypersnip-snip", P, Snip, move |_, Cx| crate::settings::update(Cx, |s| s.hypersnip_snip = !Snip)),
			));
			let On = hypersnip_tools(Cx);
			Out.push(card(
				P,
				L::PenTool,
				t!("Bölge seçilince çizim araçları açılsın"),
				Some(t!("Seçilen bölgenin yanında oklar, şekiller, yazı, bulanıklaştırma gibi araçlar çıkar; Enter ya da Ctrl+C ile kopyalanır. Kapalıyken bölge çizilir çizilmez panoya kopyalanır. Aynı düğme hypersnip'in araç çubuğunda da var.")),
				crate::settings_view::switch("addon-hypersnip-tools", P, On, move |_, Cx| set_hypersnip_tools(!On, Cx)),
			));
			Out.push(card(
				P,
				L::Settings,
				t!("hypersnip'in kendi ayarları"),
				Some(t!("hypersnip'in diğer ayarları kendi penceresindedir.")),
				button("addon-hypersnip-own-settings", P, t!("Aç"), |_, Cx| {
					if let Some(Exe) = addons::program("hypersnip") {
						start_program(Exe, Some("--settings"), Cx);
					}
				}),
			));
		}
		"hypertask" => {
			#[cfg(windows)]
			Out.extend(crate::dock_page::rows_of(P, Cx.global::<crate::settings::Settings>(), crate::dock_page::Section::HyperTask));
			#[cfg(not(windows))]
			{
				let On = Cx.global::<crate::settings::Settings>().dock_hypertask;
				Out.push(card(
					P,
					L::Activity,
					t!("Windows Görev Yöneticisi yerine HyperTask'ı aç"),
					Some(t!("Dock'un sağ tık menüsündeki ve Başlat'taki Görev Yöneticisi, HyperTask kuruluysa onu açar (Ayarlar › Eklentiler). Kurulu değilse Windows'un Görev Yöneticisi eskisi gibi açılır.")),
					crate::settings_view::switch("addon-hypertask-dock", P, On, move |_, Cx| crate::settings::update(Cx, |s| s.dock_hypertask = !On)),
				));
			}
			let KeyOn = Cx.global::<crate::settings::Settings>().hypertask_key;
			Out.push(card(
				P,
				L::Keyboard,
				t!("Ctrl+Shift+Esc HyperTask'i açsın"),
				Some(t!("Ctrl+Shift+Esc tuşlarına basınca Windows'un Görev Yöneticisi yerine HyperTask açılır. Yönetici izni ya da kayıt defteri değişikliği gerekmez; foldwick çalışırken geçerlidir. HyperTask kurulu değilse ya da açılamazsa Windows'un Görev Yöneticisi açılır.")),
				crate::settings_view::switch("addon-hypertask-key", P, KeyOn, move |_, Cx| crate::settings::update(Cx, |s| s.hypertask_key = !KeyOn)),
			));
		}
		_ => {}
	}
	Out

}

fn symbol(Id: &str) -> L {
	match Id {
		"hyperdrive" => L::Cloud,
		"hyperdownload" => L::CloudDownload,
		"hypertask" => L::Activity,
		"inalterm" => L::SquareTerminal,
		"hypersnip" => L::Scissors,
		_ => L::Package,
	}
}

fn action(Id: impl Into<ElementId>, P: &Palette, Label: impl Into<SharedString>, Primary: bool, Run: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {

	let Ring = P.text;
	let Base = div()
		.id(Id)
		.h(px(32.))
		.px_4()
		.flex()
		.items_center()
		.justify_center()
		.whitespace_nowrap()
		.rounded(crate::theme::RADIUS_SM)
		.border_1()
		.text_sm()
		.cursor_pointer()
		.tab_index(0)
		.focus_visible(move |s| s.border_color(Ring))
		.active(|s| s.opacity(0.8));
	let Base = if Primary {
		let Accent = P.accent;
		Base.bg(Accent).border_color(Accent).text_color(P.accent_text).font_weight(FontWeight::MEDIUM).hover(|s| s.opacity(0.9))
	} else {
		Base.bg(P.hover).border_color(P.border).hover(|s| s.bg(P.pressed))
	};
	Base.child(Label.into()).on_click(move |_, Window, Cx| Run(Window, Cx)).into_any_element()

}

pub(crate) fn pill(P: &Palette, icon: Option<L>, Text: impl Into<SharedString>, Tint: bool) -> AnyElement {

	let (Fg, Bg, Line) = if Tint { (P.accent, P.accent.opacity(0.14), P.accent.opacity(0.0)) } else { (P.text_secondary, P.hover, P.border) };
	h_flex()
		.flex_shrink_0()
		.h(px(20.))
		.px(px(7.))
		.gap_1()
		.items_center()
		.rounded_full()
		.border_1()
		.border_color(Line)
		.bg(Bg)
		.text_size(px(11.))
		.text_color(Fg)
		.whitespace_nowrap()
		.children(icon.map(|I| Icon::new(I).size(px(11.)).text_color(Fg)))
		.child(Text.into())
		.into_any_element()

}

pub(crate) fn maker_badge(P: &Palette, Maker: addons::Maker, Author: Option<&str>) -> AnyElement {
	match Maker {
		addons::Maker::Foldwick => pill(P, Some(L::BadgeCheck), "foldwick", true),
		addons::Maker::Community => {
			let Who = Author.map(str::trim).filter(|A| !A.is_empty());
			let Text = match Who {
				Some(A) => format!("{} · {A}", t!("Topluluk")),
				None => t!("Topluluk").to_string(),
			};
			pill(P, Some(L::Users), Text, false)
		}
	}
}

pub(crate) fn tile(P: &Palette) -> Div {
	v_flex().flex_1().min_w_0().gap_3().p_4().rounded(crate::theme::RADIUS).bg(P.hover).border_1().border_color(P.border)
}

pub(crate) fn grid(Cards: Vec<AnyElement>, Cols: usize) -> AnyElement {

	let Cols = Cols.max(1);
	let mut Rows = v_flex().w_full().gap_3();
	let mut It = Cards.into_iter().peekable();
	while It.peek().is_some() {
		let mut Row = h_flex().w_full().gap_3().items_stretch();
		for N in 0..Cols {
			Row = Row.child(match It.next() {
				Some(c) => v_flex().flex_1().min_w_0().child(c).into_any_element(),
				None => div().id(SharedString::from(format!("grid-gap-{N}"))).flex_1().min_w_0().into_any_element(),
			});
		}
		Rows = Rows.child(Row);
	}
	Rows.into_any_element()

}

pub(crate) fn columns(Cx: &mut App) -> usize {
	match crate::settings_view::content_width(Cx) {
		W if W <= 0.0 => 2,
		W if W >= 900.0 => 3,
		W if W >= 560.0 => 2,
		_ => 1,
	}
}

pub(crate) fn heading(P: &Palette, Title: &str, Note: Option<String>) -> AnyElement {
	h_flex()
		.pt_5()
		.pb_1()
		.gap_2()
		.items_baseline()
		.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(P.text).child(Title.to_string()))
		.children(Note.map(|N| div().text_xs().text_color(P.text_secondary).child(N)))
		.into_any_element()
}

pub(crate) fn notice(P: &Palette, icon: L, Title: &str, Body: Option<&str>, Control: Option<AnyElement>) -> AnyElement {
	v_flex()
		.w_full()
		.items_center()
		.gap_2()
		.px_4()
		.py_6()
		.rounded(crate::theme::RADIUS)
		.border_1()
		.border_color(P.border)
		.child(Icon::new(icon).size(px(24.)).text_color(P.text_tertiary))
		.child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(P.text).child(Title.to_string()))
		.children(Body.map(|B| div().max_w(px(460.)).text_xs().text_center().text_color(P.text_secondary).child(B.to_string())))
		.children(Control.map(|c| div().pt_1().child(c)))
		.into_any_element()
}

pub(crate) fn progress_bar(P: &Palette, Fraction: Option<f32>) -> AnyElement {

	let Track = div().w_full().h(px(4.)).rounded_full().bg(P.border).overflow_hidden();
	match Fraction {
		Some(F) => Track.child(div().h_full().rounded_full().bg(P.accent).w(relative(F.clamp(0.02, 1.0)))).into_any_element(),
		None => Track.child(div().h_full().rounded_full().bg(P.accent).w(relative(0.3))).into_any_element(),
	}

}

fn addon_row(Info: &AddonInfo, P: &Palette, Cx: &mut App) -> AnyElement {

	let Id = Info.id.clone();
	let Have = installed_on_page(&Id, Cx);
	if Id == "hyperdrive" && state(Cx).hyperdrive_checking {
		return div().into_any_element();
	}
	let Busy = state(Cx).busy.get(&Id).map(|B| (B.done.load(Ordering::Relaxed), B.total, B.cancel.clone()));
	let Error = state(Cx).errors.get(&Id).cloned();
	let Available = Info.file().is_some();
	let Update = Available && newer_than_installed(Info, Have.as_ref());
	let Open = state(Cx).open.as_deref() == Some(Id.as_str());
	let stats = state(Cx).stats.get(&Id).copied();

	let mut Badges = h_flex().gap_1p5().flex_shrink_0().items_center().child(maker_badge(P, Info.maker(), Info.author.as_deref()));
	if Info.experimental {
		Badges = Badges.child(crate::settings_view::experimental_pill(P));
	}
	for Sys in Info.systems() {
		Badges = Badges.child(pill(P, Some(L::Monitor), Sys.name(), false));
	}
	let Mark: AnyElement = match logo(Info, Cx) {
		Some(L) => img(L).flex_shrink_0().size(px(36.)).rounded(crate::theme::RADIUS_SM).into_any_element(),
		None => div()
			.flex_shrink_0()
			.size(px(36.))
			.flex()
			.items_center()
			.justify_center()
			.rounded(crate::theme::RADIUS_SM)
			.bg(P.accent.opacity(0.14))
			.child(Icon::new(symbol(&Id)).size(icon::LG).text_color(P.accent))
			.into_any_element(),
	};
	let Toggle = {
		let Id = Id.clone();
		move |_: &ClickEvent, _: &mut Window, Cx: &mut App| {
			let St = state(Cx);
			St.open = if St.open.as_deref() == Some(Id.as_str()) { None } else { Some(Id.clone()) };
			Cx.refresh_windows();
		}
	};
	let Ring = P.text;
	let Head = h_flex()
		.id(SharedString::from(format!("addon-row-{Id}")))
		.flex_1()
		.min_w_0()
		.gap_3()
		.items_center()
		.cursor_pointer()
		.tab_index(0)
		.rounded(crate::theme::RADIUS_SM)
		.border_1()
		.border_color(gpui::transparent_black())
		.focus_visible(move |s| s.border_color(Ring))
		.child(Icon::new(if Open { L::ChevronDown } else { L::ChevronRight }).size(icon::SM).text_color(P.text_tertiary))
		.child(Mark)
		.child(
			v_flex()
				.flex_1()
				.min_w_0()
				.gap_1()
				.child(
					h_flex()
						.gap_2()
						.items_center()
						.overflow_hidden()
						.child(div().flex_shrink_0().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(P.text).child(Info.name.clone()))
						.children(stats.filter(|_| !Open).map(|s| stats_marks(P, s, false))),
				)
				.child(Badges.flex_wrap())
				.child({
					let Line = div().text_xs().text_color(P.text_secondary);
					if Open { Line } else { Line.line_clamp(2).text_ellipsis() }.child(summary(Info))
				}),
		)
		.on_click(Toggle);

	let mut Stand = h_flex().flex_shrink_0().gap_2().items_center();
	if Update {
		Stand = Stand.child(pill(P, Some(L::ArrowUp), format!("{} {}", t!("Yeni sürüm:"), Info.version), true));
	} else if let Some(H) = &Have {
		Stand = Stand.child(pill(P, Some(L::CircleCheck), format!("{} {}", t!("Kurulu"), H.version), false));
	}
	if Busy.is_none() && !Open {
		if Have.is_some() && has_settings(&Id) {
			let Sid = Id.clone();
			Stand = Stand.child(action(SharedString::from(format!("addon-quick-settings-{Id}")), P, t!("Ayarlar"), false, move |_, Cx| {
				open_addon_page(&Sid, Cx);
			}));
		}
		if Update {
			let I = Info.clone();
			Stand = Stand.child(action(SharedString::from(format!("addon-quick-update-{Id}")), P, t!("Güncelle"), true, move |_, Cx| install(I.clone(), true, Cx)));
		} else if Have.is_some() {
			let Checking = state(Cx).checking.contains(&Id);
			let UpToDate = state(Cx).up_to_date.contains(&Id);
			let Cid = Id.clone();
			Stand = Stand.child(crate::settings_view::icon_button(
				SharedString::from(format!("addon-quick-check-{Id}")),
				P,
				if UpToDate && !Checking { L::Check } else { L::RefreshCw },
				if Checking { t!("Denetleniyor…") } else if UpToDate { t!("Güncel") } else { t!("Güncellemeleri denetle") },
				move |_, Cx| check_one(Cid.clone(), Cx),
			));
		} else if Available {
			let I = Info.clone();
			Stand = Stand.child(action(SharedString::from(format!("addon-quick-install-{Id}")), P, t!("Kur"), true, move |_, Cx| install(I.clone(), false, Cx)));
		}
	}

	let mut Frame = v_flex()
		.w_full()
		.rounded(crate::theme::RADIUS)
		.bg(P.hover)
		.border_1()
		.border_color(if Open { P.accent.opacity(0.5) } else { P.border })
		.child(h_flex().w_full().gap_3().p_3().items_center().child(Head).child(Stand));
	if let Some((Done, Total, _)) = &Busy {
		let Fraction = (*Total > 0).then(|| *Done as f32 / *Total as f32);
		Frame = Frame.child(div().px_3().pb_3().child(progress_bar(P, Fraction)));
	}
	if let Some(E) = &Error {
		Frame = Frame.child(div().px_3().pb_3().text_xs().text_color(P.danger).child(E.clone()));
	}
	if !Open {
		return Frame.into_any_element();
	}

	let mut Meta = h_flex().gap_x_3().gap_y_1().flex_wrap().items_center().text_xs().text_color(P.text_tertiary);
	Meta = Meta.child(format!("v{}", Info.version)).child(Info.license.clone());
	if let Some(F) = Info.file().filter(|F| F.size > 0) {
		Meta = Meta.child(format!("{:.1} MB", F.size as f64 / 1e6));
	}
	if let Some(s) = stats {
		Meta = Meta.child(stats_marks(P, s, true));
	}
	if Info.source.starts_with("https://") {
		let Source = Info.source.clone();
		Meta = Meta.child(
			h_flex()
				.id(SharedString::from(format!("addon-source-{Id}")))
				.gap_1()
				.items_center()
				.text_color(P.accent)
				.cursor_pointer()
				.tab_index(0)
				.hover(|s| s.underline())
				.child(Icon::new(L::ExternalLink).size(px(11.)).text_color(P.accent))
				.child(t!("Kaynak kodu"))
				.on_click(move |_, _, _| open_url(Source.clone())),
		);
	}
	if Have.is_some() && !Update && state(Cx).up_to_date.contains(&Id) {
		Meta = Meta.child(pill(P, Some(L::Check), t!("Güncel"), false));
	}

	let Footer: AnyElement = match (&Busy, &Have) {
		(Some((Done, Total, Cancel)), _) => {
			let (Done, Total, Cancel) = (*Done, *Total, Cancel.clone());
			let Text = if Total > 0 { format!("{} {}%", t!("İndiriliyor"), (Done * 100 / Total.max(1)).min(100)) } else { format!("{} {:.1} MB", t!("İndiriliyor"), Done as f64 / 1e6) };
			let Fraction = (Total > 0).then(|| Done as f32 / Total as f32);
			v_flex()
				.gap_2()
				.child(progress_bar(P, Fraction))
				.child(
					h_flex().gap_2().items_center().justify_between().child(div().text_sm().text_color(P.text_secondary).child(Text)).child(action(
						SharedString::from(format!("addon-cancel-{Id}")),
						P,
						t!("İptal"),
						false,
						move |_, _| Cancel.store(true, Ordering::Relaxed),
					)),
				)
				.into_any_element()
		}
		(None, Some(H)) => {
			let mut Row = h_flex().gap_2().flex_wrap().items_center();
			let Program = (Id != crate::hyperdownload::ID && Id != "hyperdrive").then(|| addons::program(&Id)).flatten();
			let CanOpen = Program.is_some();
			if let Some(Exe) = Program {
				let Snip = Id == "hypersnip";
				let (Label, Extra) = if Snip { (t!("Ekran alıntısı al"), Some("--snip")) } else { (t!("Aç"), None) };
				let OpenExe = Exe.clone();
				Row = Row.child(action(SharedString::from(format!("addon-open-{Id}")), P, Label, !Update, move |_, Cx| {
					start_program(OpenExe.clone(), Extra, Cx)
				}));
				if Snip {
					Row = Row.child(action(SharedString::from(format!("addon-settings-{Id}")), P, t!("Ayarlar"), false, move |_, Cx| {
						start_program(Exe.clone(), Some("--settings"), Cx)
					}));
				}
			}
			if Id != "hypersnip" && has_settings(&Id) {
				let Sid = Id.clone();
				Row = Row.child(action(SharedString::from(format!("addon-page-{Id}")), P, t!("Ayarlar"), false, move |_, Cx| open_addon_page(&Sid, Cx)));
			}
			if Update {
				let I = Info.clone();
				Row = Row.child(action(SharedString::from(format!("addon-update-{Id}")), P, t!("Güncelle"), true, move |_, Cx| install(I.clone(), true, Cx)));
			} else {
				let Checking = state(Cx).checking.contains(&Id);
				let Cid = Id.clone();
				Row = Row.child(action(
					SharedString::from(format!("addon-check-{Id}")),
					P,
					if Checking { t!("Denetleniyor…") } else { t!("Güncellemeleri denetle") },
					false,
					move |_, Cx| check_one(Cid.clone(), Cx),
				));
			}
			if Id != "hyperdrive" && addons::can_add_desktop_link(&Id) {
				let Did = Id.clone();
				Row = Row.child(action(SharedString::from(format!("addon-desktop-{Id}")), P, t!("Masaüstüne kısayol"), false, move |_, Cx| {
					let Did = Did.clone();
					Cx.spawn(async move |Cx| {
						let R = Cx.background_spawn(async move { addons::add_desktop_link(&Did) }).await;
						if let Err(E) = R {
							log::warn!("add-on: the desktop shortcut was not made: {E}");
						}
						Cx.update(|Cx| Cx.refresh_windows());
					})
					.detach();
				}));
			}
			let _ = (H, CanOpen);
			let Rid = Id.clone();
			Row.child(action(SharedString::from(format!("addon-remove-{Id}")), P, t!("Kaldır"), false, move |_, Cx| remove(Rid.clone(), Cx))).into_any_element()
		}
		(None, None) if Available => {
			let I = Info.clone();
			h_flex().child(action(SharedString::from(format!("addon-install-{Id}")), P, t!("Kur"), true, move |_, Cx| install(I.clone(), false, Cx))).into_any_element()
		}
		(None, None) => div().text_xs().text_color(P.text_secondary).child(t!("Bu işlemci için henüz bir sürümü yok.")).into_any_element(),
	};

	let Part = |Title: &str| div().pt_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(P.text).child(Title.to_string());
	let mut Body = v_flex().w_full().gap_2().px_4().pb_4().pt_3().border_t_1().border_color(P.border);
	if let Some(Text) = details(Info) {
		Body = Body.child(div().max_w(px(720.)).text_sm().text_color(P.text_secondary).child(Text));
	}
	if let Some(Text) = usage(Info) {
		Body = Body.child(Part(t!("Nasıl kullanılır"))).child(div().max_w(px(720.)).text_sm().text_color(P.text_secondary).child(Text));
	}
	let Shots: Vec<AnyElement> = Info
		.screenshots
		.iter()
		.filter(|U| U.starts_with("https://"))
		.enumerate()
		.filter_map(|(N, Url)| {
			let Known = state(Cx).shots.contains_key(Url);
			let Frame = div().flex_shrink_0().h(px(180.0f32)).rounded(crate::theme::RADIUS_SM).border_1().border_color(P.border).overflow_hidden();
			match shot(Url, Cx) {
				Some((Picture, Ratio)) => {
					let Url = Url.clone();
					Some(
						Frame
							.id(SharedString::from(format!("addon-shot-{Id}-{N}")))
							.w(px(180.0f32 * Ratio))
							.cursor_pointer()
							.child(img(Picture).size_full())
							.on_click(move |_, _, _| open_url(Url.clone()))
							.into_any_element(),
					)
				}
				None if Known => None,
				None => Some(Frame.w(px(180.0f32 * 16. / 9.)).bg(P.pressed).into_any_element()),
			}
		})
		.collect();
	if !Shots.is_empty() {
		Body = Body
			.child(Part(t!("Ekran görüntüleri")))
			.child(h_flex().id(SharedString::from(format!("addon-shots-{Id}"))).w_full().gap_2().pb_1().overflow_x_scroll().children(Shots));
	}
	if Info.maker() == addons::Maker::Community {
		Body = Body.child(
			h_flex()
				.w_full()
				.gap_2()
				.items_start()
				.text_xs()
				.text_color(P.text_secondary)
				.child(Icon::new(L::ShieldAlert).size(px(13.)).text_color(P.text_tertiary))
				.child(div().flex_1().min_w_0().child(t!("Bu eklentiyi foldwick değil, yazarı yapıyor. İndirilen dosya listedeki sürümle karşılaştırılır; ama eklenti her program gibi sizin yetkilerinizle çalışır. Yalnızca yazarına güveniyorsanız kurun."))),
		);
	}
	Body = Body.child(Meta).child(div().pt_1().child(Footer));
	Frame.child(Body).into_any_element()

}

fn theme_card(Info: &ThemeInfo, P: &Palette, Cx: &mut App) -> AnyElement {

	let Key = theme_key(&Info.id);
	let Have = themes_market::installed(&Info.id);
	let Applied = Have && Cx.global::<crate::settings::Settings>().theme_folder == Info.id;
	let Busy = state(Cx).busy.contains_key(&Key);
	let Error = state(Cx).errors.get(&Key).cloned();

	let Colors: Vec<gpui::Hsla> = Info.colors.iter().filter_map(|c| crate::themes::parse_hex(c)).collect();
	let Strip = h_flex()
		.w_full()
		.h(px(52.))
		.rounded(crate::theme::RADIUS_SM)
		.border_1()
		.border_color(P.border)
		.overflow_hidden()
		.children(Colors.into_iter().enumerate().map(|(N, c)| {
			if N == 0 { div().h_full().flex_shrink_0().w(relative(0.5)).bg(c) } else { div().h_full().flex_1().bg(c) }
		}));

	let Strip = match Info.preview.as_deref().filter(|s| s.starts_with("thumbnail:")).and_then(|s| shot(s, Cx)) {
		Some((Picture, _)) => img(Picture).w_full().h(px(106.)).object_fit(ObjectFit::Cover).rounded(crate::theme::RADIUS_SM).into_any_element(),
		None => Strip.into_any_element(),
	};
	let mut Pills = h_flex().gap_1p5().flex_wrap().items_center().child(maker_badge(P, Info.maker(), short_author(Info.author.as_deref()).as_deref()));
	if Applied {
		Pills = Pills.child(pill(P, Some(L::Check), t!("Uygulanıyor"), true));
	} else if Have {
		Pills = Pills.child(pill(P, Some(L::CircleCheck), t!("Kurulu"), false));
	}

	let Id = Info.id.clone();
	let Footer: AnyElement = if Busy {
		div().text_sm().text_color(P.text_secondary).child(t!("Hazırlanıyor…")).into_any_element()
	} else if Have {
		let (ApplyId, RemoveId) = (Id.clone(), Id.clone());
		let mut Row = h_flex().gap_2().flex_wrap().items_center();
		if !Applied {
			Row = Row.child(action(SharedString::from(format!("theme-apply-{Id}")), P, t!("Uygula"), true, move |_, Cx| {
				let N = ApplyId.clone();
				crate::theme_bundle::select(N, Cx)
			}));
		}
		Row.child(action(SharedString::from(format!("theme-remove-{Id}")), P, t!("Kaldır"), false, move |_, Cx| remove_theme(RemoveId.clone(), Cx))).into_any_element()
	} else {
		let I = Info.clone();
		h_flex().child(action(SharedString::from(format!("theme-install-{Id}")), P, t!("Kur"), true, move |_, Cx| install_theme(I.clone(), Cx))).into_any_element()
	};

	tile(P)
		.child(Strip)
		.child(
			v_flex()
				.gap_1()
				.child(div().text_base().font_weight(FontWeight::SEMIBOLD).text_color(P.text).child(Info.name.clone()))
				.child(Pills),
		)
		.child(div().flex_1().text_xs().text_color(P.text_secondary).child(Info.description.clone()))
		.child(div().text_xs().text_color(P.text_tertiary).child(format!("v{}", Info.version)))
		.children(Error.map(|E| div().text_xs().text_color(P.danger).child(E)))
		.child(Footer)
		.into_any_element()

}

fn short_author(A: Option<&str>) -> Option<String> {

	let A = A?.trim();
	Some(if A.chars().count() > 26 { format!("{}…", A.chars().take(25).collect::<String>().trim_end()) } else { A.to_string() })

}

fn theme_key(Id: &str) -> String {
	format!("theme:{Id}")
}

fn load_themes(Cx: &mut App) {

	let St = state(Cx);
	if St.themes_loading {
		return;
	}
	St.themes_loading = true;
	Cx.spawn(async move |Cx| {
		let Got = Cx
			.background_spawn(async {
				themes_market::fetch_list().map(|L| {
					let Root = crate::themes::dir();
					let Have: std::collections::HashSet<String> =
						L.themes.iter().filter(|T| Root.as_deref().is_some_and(|R| themes_market::installed_in(R, &T.id))).map(|T| T.id.clone()).collect();
					(L, Have)
				})
			})
			.await;
		Cx.update(|Cx| {
			let (Got, Have) = match Got {
				Ok((L, Have)) => (Ok(L), Have),
				Err(E) => (Err(E), Default::default()),
			};
			let St = Cx.global_mut::<State>();
			St.themes_loading = false;
			St.theme_hay = match &Got {
				Ok(L) => L.themes.iter().map(|T| fw_core::entry::fold_case(&format!("{} {}", T.name, T.author.as_deref().unwrap_or("")))).collect(),
				Err(_) => Vec::new(),
			};
			St.themes = Some(Got);
			St.theme_installed = Have;
			start_theme_order(Cx);
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn install_theme(Info: ThemeInfo, Cx: &mut App) {

	let Key = theme_key(&Info.id);
	let St = state(Cx);
	St.errors.remove(&Key);
	St.busy.insert(Key.clone(), Busy { done: Arc::new(AtomicU64::new(0)), total: 0, cancel: Arc::new(AtomicBool::new(false)) });
	Cx.refresh_windows();
	Cx.spawn(async move |Cx| {
		let Id = Info.id.clone();
		let Got = Cx
			.background_spawn(async move {
				let Root = crate::themes::dir().ok_or("no folder for themes")?;
				themes_market::install_in(&Root, &Info, &|| false)
			})
			.await;
		Cx.update(|Cx| {
			if Got.is_ok() && Cx.global::<crate::settings::Settings>().theme_folder == Id {
				crate::themes::set("");
				crate::themes::set(&Id);
				Cx.global::<crate::settings::Settings>().apply_text_size();
				crate::settings::apply_window_theme(Cx);
			}
			let St = Cx.global_mut::<State>();
			St.busy.remove(&Key);
			match Got {
				Ok(_) => {
					St.theme_installed.insert(Id);
				}
				Err(E) => {
					St.errors.insert(Key, E);
				}
			}
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn remove_theme(Id: String, Cx: &mut App) {

	if Cx.global::<crate::settings::Settings>().theme_folder == Id {
		crate::settings::update(Cx, |s| crate::theme_bundle::switch(s, String::new(), None));
	}
	let Key = theme_key(&Id);
	let Gone = Id.clone();
	let Task = Cx.background_spawn(async move {
		let Root = crate::themes::dir().ok_or("no folder for themes")?;
		themes_market::remove_in(&Root, &Id)
	});
	Cx.spawn(async move |Cx| {
		let Got = Task.await;
		let _ = Cx.update(|Cx| {
			let St = state(Cx);
			match Got {
				Ok(()) => {
					St.errors.remove(&Key);
					St.theme_installed.remove(&Gone);
				}
				Err(E) => {
					St.errors.insert(Key, E);
				}
			}
			Cx.refresh_windows();
		});
	})
	.detach();

}

fn theme_toolbar(P: &Palette, Search: Option<&Entity<InputState>>, Filter: ThemeFilter) -> AnyElement {

	let chip = |Id: &'static str, Label: &str, Me: ThemeFilter| {
		chip(P, Id, Label, Filter == Me).on_click(move |_, _, Cx| {
			let St = state(Cx);
			St.theme_filter = Me;
			St.theme_shown = 12usize;
			start_theme_order(Cx);
			Cx.refresh_windows();
		})
	};
	h_flex()
		.w_full()
		.flex_wrap()
		.gap_3()
		.items_center()
		.children(Search.map(|E| {
			crate::text_menu::search(E, P).w(px(280.)).max_w_full()
		}))
		.child(
			h_flex()
				.gap_1p5()
				.child(chip("themes-all", t!("Tümü"), ThemeFilter::All))
				.child(chip("themes-dark", t!("Koyu"), ThemeFilter::Dark))
				.child(chip("themes-light", t!("Aydınlık"), ThemeFilter::Light)),
		)
		.into_any_element()

}

fn themes_section(P: &Palette, Cols: usize, Cx: &mut App) -> Vec<AnyElement> {

	if state(Cx).themes.is_none() {
		load_themes(Cx);
	}
	let list = state(Cx).themes.clone();
	let mut Out = Vec::new();
	match list {
		None => {
			Out.push(heading(P, t!("Temalar"), None));
			Out.push(notice(P, L::LoaderCircle, t!("Tema listesi okunuyor…"), None, None));
		}
		Some(Err(E)) => {
			Out.push(heading(P, t!("Temalar"), None));
			Out.push(notice(
				P,
				L::CircleAlert,
				t!("Tema listesi okunamadı"),
				Some(&E),
				Some(action("themes-retry", P, t!("Yeniden dene"), true, |_, Cx| {
					state(Cx).themes = None;
					load_themes(Cx);
				})),
			));
		}
		Some(Ok(list)) => {
			let Total = list.themes.len();
			let Search = state(Cx).theme_search.clone();
			let Query = Search.as_ref().map(|E| E.read(Cx).value().trim().to_string()).unwrap_or_default();
			let (Filter, Shown, Restarted) = {
				let St = state(Cx);
				let Restarted = Query != St.theme_query;
				if Restarted {
					St.theme_query = Query.clone();
					St.theme_shown = 12usize;
				}
				(St.theme_filter, St.theme_shown.max(12usize), Restarted)
			};
			if Restarted {
				start_theme_order(Cx);
			}
			let Hits = matching_themes(&list.themes, &state(Cx).theme_hay, &Query, Filter);
			let Hits = {
				let (Installed, Applied) = &state(Cx).theme_first;
				installed_first(&list.themes, Hits, Installed, Applied)
			};
			let Note = match Total {
				0 => None,
				N if Hits.len() == N => Some(N.to_string()),
				N => Some(format!("{} / {N}", Hits.len())),
			};
			Out.push(heading(P, t!("Temalar"), Note));
			if list.themes.is_empty() {
				Out.push(notice(P, L::Palette, t!("Şu an kurulabilecek bir tema yok."), Some(t!("Kendi temanızı Ayarlar › Görünüm › Tema klasörü'nden de kullanabilirsiniz.")), None));
			} else {
				Out.push(theme_toolbar(P, Search.as_ref(), Filter));
				if Hits.is_empty() {
					Out.push(notice(P, L::SearchX, t!("Eşleşen tema yok"), Some(t!("Başka bir ad ya da yapımcı yazın, ya da süzgeci Tümü yapın.")), None));
				} else {
					let Cards: Vec<AnyElement> = Hits.iter().take(Shown).map(|&I| theme_card(&list.themes[I], P, Cx)).collect();
					Out.push(grid(Cards, Cols));
					if Hits.len() > Shown {
						let More = Hits.len() - Shown;
						Out.push(
							h_flex()
								.w_full()
								.justify_center()
								.items_center()
								.gap_3()
								.pt_1()
								.child(action("themes-more", P, t!("Daha fazla göster"), false, |_, Cx| {
									let St = state(Cx);
									St.theme_shown = St.theme_shown.max(12usize) + 12usize;
									Cx.refresh_windows();
								}))
								.child(div().text_xs().text_color(P.text_secondary).child(format!("{Shown} / {}", Shown + More)))
								.into_any_element(),
						);
					}
				}
			}
		}
	}
	Out

}

fn auto_update_card(P: &Palette, Cx: &mut App) -> AnyElement {

	let Auto = Cx.global::<crate::settings::Settings>().addons_auto_update;
	card(
		P,
		L::RefreshCw,
		t!("Eklentileri kendiliğinden güncelle"),
		Some(t!("Yeni sürüm çıkınca kendiliğinden kurulur; hyperdownload bir şey indiriyorsa indirme bitene kadar bekler. Kapalıyken yeni sürüm durum çubuğunda haber verilir.")),
		crate::settings_view::switch("addons-auto-update", P, Auto, move |_, Cx| crate::settings::update(Cx, |s| s.addons_auto_update = !Auto)),
	)

}

fn start_menu_card(P: &Palette, Cx: &mut App) -> AnyElement {

	let On = Cx.global::<crate::settings::Settings>().addons_in_start;
	card(
		P,
		L::Menu,
		t!("Eklentiler Başlat menüsünde"),
		Some(t!("Kendi penceresi olan eklentilerin Başlat menüsünde bir kısayolu olur ve güncellemeden sonra yeni sürümü açar. Kapatınca foldwick'in oraya koyduğu kısayollar kaldırılır; kendi yaptıkların kalır.")),
		crate::settings_view::switch("addons-in-start", P, On, move |_, Cx| {
			crate::settings::update(Cx, |s| s.addons_in_start = !On);
			Cx.background_spawn(async move { addons::sync_start_entries_with(!On) }).detach();
		}),
	)

}

pub fn page(P: &Palette, Cx: &mut App) -> Vec<AnyElement> {

	let Collecting = crate::settings_view::collecting();
	let mut Out = if Collecting { vec![auto_update_card(P, Cx), start_menu_card(P, Cx)] } else { store(P, Cx) };
	let Manifest = state(Cx).manifest.clone().and_then(Result::ok);
	for (Id, sub) in PAGES {
		if !has_page(sub) || (Collecting && Id == "hypersnip") {
			continue;
		}
		crate::settings_view::part_at(Out.len(), sub);
		let Info = Manifest.as_ref().and_then(|M| M.addons.iter().find(|I| I.id == Id).cloned());
		Out.extend(addon_settings(Id, Info.as_ref(), P, Cx));
	}
	Out

}

fn store(P: &Palette, Cx: &mut App) -> Vec<AnyElement> {

	if state(Cx).manifest.is_none() {
		load(Cx);
	}
	let mut Out: Vec<AnyElement> = vec![
		v_flex()
			.pb_1()
			.child(div().max_w(px(640.)).text_sm().text_color(P.text_secondary).child(t!("Eklentiler foldwick'e ayrı programlar olarak eklenir: yalnızca siz kurunca indirilir, foldwick'in listesindeki parmak iziyle (SHA-256) denetlenir ve istediğiniz zaman kaldırılır.")))
			.into_any_element(),
		auto_update_card(P, Cx),
		start_menu_card(P, Cx),
	];
	let St = state(Cx);
	let Manifest = match &St.manifest {
		None => {
			Out.push(notice(P, L::LoaderCircle, t!("Eklenti listesi okunuyor…"), None, None));
			return Out;
		}
		Some(Err(E)) => {
			let E = E.clone();
			Out.push(notice(
				P,
				L::CircleAlert,
				t!("Eklenti listesi okunamadı"),
				Some(&E),
				Some(action("addons-retry", P, t!("Yeniden dene"), true, |_, Cx| {
					state(Cx).manifest = None;
					load(Cx);
				})),
			));
			return Out;
		}
		Some(Ok(M)) => M.clone(),
	};
	let (Refreshing, RefreshError) = {
		let St = state(Cx);
		(St.refreshing, St.refresh_error.clone())
	};
	let Waiting = updates_in(&Manifest, |Id| installed_on_page(Id, Cx));
	let mut Buttons = h_flex().gap_2().items_center();
	if !Waiting.is_empty() {
		let All = Waiting.clone();
		Buttons = Buttons.child(action("addons-update-all", P, format!("{} ({})", t!("Tümünü güncelle"), Waiting.len()), true, move |_, Cx| {
			for Info in All.clone() {
				install(Info, true, Cx);
			}
		}));
	}
	Buttons = Buttons.child(action("addons-refresh", P, if Refreshing { t!("Okunuyor…") } else { t!("Yenile") }, false, |_, Cx| refresh_list(Cx)));
	Out.push(card(
		P,
		L::Package,
		t!("Eklenti listesi"),
		Some(t!("Liste açılıştan yarım dakika sonra, sonra altı saatte bir kendiliğinden okunur. Yenile onu şimdi okur: yeni eklentiler ve kurulu eklentilerin yeni sürümleri hemen görünür.")),
		Buttons.into_any_element(),
	));
	if let Some(E) = RefreshError {
		Out.push(notice(P, L::CircleAlert, t!("Eklenti listesi okunamadı"), Some(&E), None));
	}
	Out.push(heading(P, t!("Eklentiler"), (!Manifest.addons.is_empty()).then(|| Manifest.addons.len().to_string())));
	if Manifest.addons.is_empty() {
		Out.push(notice(P, L::Package, t!("Şu an kurulabilecek bir eklenti yok."), Some(t!("Yeni eklentiler çıkınca burada görünür.")), None));
	}
	let Search = state(Cx).addon_search.clone();
	let Query = Search.as_ref().map(|E| E.read(Cx).value().trim().to_string()).unwrap_or_default();
	if !Manifest.addons.is_empty() {
		let Sort = state(Cx).addon_sort;
		let Order = |Id: &'static str, Label: &str, Me: AddonSort| {
			chip(P, Id, Label, Sort == Me).on_click(move |_, _, Cx| {
				state(Cx).addon_sort = Me;
				Cx.refresh_windows();
			})
		};
		Out.push(
			h_flex()
				.w_full()
				.flex_wrap()
				.gap_3()
				.items_center()
				.children(Search.as_ref().map(|E| {
					crate::text_menu::search(E, P).w(px(280.)).max_w_full()
				}))
				.child(
					h_flex()
						.gap_1p5()
						.child(Order("addons-sort-list", t!("Varsayılan"), AddonSort::List))
						.child(Order("addons-sort-downloads", t!("En çok indirilen"), AddonSort::Downloads))
						.child(Order("addons-sort-stars", t!("En çok yıldız"), AddonSort::Stars))
						.child(Order("addons-sort-name", t!("Ada göre"), AddonSort::Name)),
				)
				.into_any_element(),
		);
	}
	load_stats(&Manifest.addons, Cx);
	let (Sort, stats) = {
		let St = state(Cx);
		(St.addon_sort, St.stats.clone())
	};
	let Shown = sorted_addons(&Manifest.addons, matching_addons(&Manifest.addons, &Query, addon_words), Sort, &stats);
	if Shown.is_empty() && !Manifest.addons.is_empty() {
		Out.push(notice(P, L::SearchX, t!("Eşleşen eklenti yok"), Some(t!("Başka bir ad ya da başka bir sözcük yazın.")), None));
	}
	let Rows: Vec<AnyElement> = Shown.iter().map(|&I| addon_row(&Manifest.addons[I], P, Cx)).collect();
	if !Rows.is_empty() {
		Out.push(v_flex().w_full().gap_2().children(Rows).into_any_element());
	}
	let Cols = columns(Cx);
	Out.extend(themes_section(P, Cols, Cx));
	Out

}

#[cfg(test)]
mod tests {
	use super::{ThemeFilter, ThemeInfo, decode_logo, downloading, has_settings, installed_first, matching_addons, matching_themes};
	use serde_json::json;

	#[test]
	fn add_ons_sort_by_downloads_stars_and_name_and_keep_the_lists_order_otherwise() {

		use super::AddonSort::*;
		use crate::addons::Stats;
		let list: crate::addons::Manifest = serde_json::from_value(json!({"addons": [
			{"id": "hd", "name": "hyperdownload", "version": "1", "license": "MIT", "source": ""},
			{"id": "ht", "name": "hypertask", "version": "1", "license": "MIT", "source": ""},
			{"id": "new", "name": "Brand new", "version": "1", "license": "MIT", "source": ""},
			{"id": "bt", "name": "Battray", "version": "1", "license": "MIT", "source": ""},
		]}))
		.unwrap();
		let stats: std::collections::HashMap<String, Stats> = [("hd", (77, 32_115)), ("ht", (90, 23_884)), ("bt", (27, 9_620))]
			.into_iter()
			.map(|(Id, (stars, downloads))| (Id.to_string(), Stats { stars, downloads }))
			.collect();
		let Ids = |Sort, Shown: Vec<usize>| super::sorted_addons(&list.addons, Shown, Sort, &stats).into_iter().map(|I| list.addons[I].id.as_str()).collect::<Vec<_>>();
		let All = || vec![0, 1, 2, 3];
		assert_eq!(Ids(List, All()), ["hd", "ht", "new", "bt"]);
		assert_eq!(Ids(Downloads, All()), ["hd", "ht", "bt", "new"], "the one with no numbers yet comes last");
		assert_eq!(Ids(Stars, All()), ["ht", "hd", "bt", "new"]);
		assert_eq!(Ids(Name, All()), ["bt", "new", "hd", "ht"], "capitals do not decide the order");
		assert_eq!(Ids(Downloads, vec![3, 1]), ["ht", "bt"], "only what the search left");
		assert_eq!(Ids(Stars, All()), Ids(Stars, All()));
		let none = std::collections::HashMap::new();
		assert_eq!(super::sorted_addons(&list.addons, All(), Downloads, &none), All(), "before any number has come: the list's order");

	}

	#[test]
	fn a_count_is_short_on_the_row_and_whole_in_the_opened_one() {

		let Short = |N| super::short_count(N);
		assert_eq!([Short(0), Short(830), Short(999)], ["0", "830", "999"]);
		assert_eq!([Short(1_000), Short(9_620), Short(13_066), Short(32_115)], ["1K", "9.6K", "13K", "32K"]);
		assert_eq!([Short(999_499), Short(999_500), Short(1_234_567), Short(25_000_000)], ["999K", "1M", "1.2M", "25M"]);
		let Full = |N| super::full_count(N);
		assert_eq!([Full(0), Full(999), Full(1_000), Full(32_115), Full(1_234_567)], ["0", "999", "1,000", "32,115", "1,234,567"]);

	}

	#[test]
	fn a_logo_is_read_from_an_svg_and_a_broken_file_keeps_the_symbol() {

		let Svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="red"/></svg>"#;
		assert!(decode_logo(Svg, "https://x/icon.svg").is_some());
		assert!(decode_logo(b"not a picture", "https://x/icon.png").is_none(), "a broken download falls back to the symbol");

	}

	#[test]
	fn hyperdrive_has_a_pinned_windows_package_for_each_processor() {

		let list: crate::addons::Manifest = serde_json::from_slice(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../addons.json")).unwrap()).unwrap();
		let Info = list.addons.iter().find(|I| I.id == "hyperdrive").unwrap();
		assert_eq!(Info.name, "hyperdrive");
		assert_eq!(Info.license, "MIT");
		assert_eq!(Info.maker(), crate::addons::Maker::Foldwick);
		assert!(Info.file().is_some());
		for (Arch, Cpu) in [("x64", "amd64"), ("arm64", "arm64")] {
			let File = &Info.files[Arch];
			let V = &Info.version;
			assert_eq!(File.url, format!("https://downloads.rclone.org/v{V}/rclone-v{V}-windows-{Cpu}.zip"));
			assert!(File.size > 0);
			assert!(File.sha256.len() == 64 && File.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
		}
		assert_ne!(Info.files["x64"].sha256, Info.files["arm64"].sha256);
		let mut Have = crate::addons::Installed { version: "0.0.1".into(), exe: "rclone.exe".into() };
		assert!(super::newer_than_installed(Info, Some(&Have)));
		Have.version = Info.version.clone();
		assert!(!super::newer_than_installed(Info, Some(&Have)));
		assert!(!super::newer_than_installed(Info, None), "an update cannot reinstall a removed helper");

	}

	#[test]
	fn every_listed_add_on_names_a_logo_and_the_ones_with_settings_have_the_button() {

		let list: crate::addons::Manifest = serde_json::from_slice(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../addons.json")).unwrap()).unwrap();
		for A in &list.addons {
			assert!(A.icon.as_deref().is_some_and(|u| u.starts_with("https://")), "{} has no logo", A.id);
		}
		assert!(has_settings("hyperdownload") && has_settings("hypertask") && has_settings("inalterm") && !has_settings("battray"));
		assert_eq!(has_settings("hyperdrive"), cfg!(windows));
		assert_eq!(super::terminal_after_install("inalterm", ""), Some("inalterm".to_string()));
		assert_eq!(super::terminal_after_install("inalterm", "  "), Some("inalterm".to_string()));
		assert_eq!(super::terminal_after_install("inalterm", r"C:\tools\wezterm.exe"), None);
		assert_eq!(super::terminal_after_install("hypertask", ""), None);

	}

	fn theme(name: &str, Author: &str, Appearance: Option<&str>) -> ThemeInfo {
		serde_json::from_value(json!({"id": name, "name": name, "author": Author, "version": "1", "appearance": Appearance,
									   "file": {"url": "u", "sha256": "s"}}))
		.unwrap()
	}

	#[test]
	fn the_theme_search_and_filter_pick_the_right_cards() {

		let list = vec![theme("Nord Ice", "Ann Lee", Some("dark")), theme("Paper", "Bo", Some("light")), theme("Plain", "Cy", None)];
		let Hay: Vec<String> = list.iter().map(|T| fw_core::entry::fold_case(&format!("{} {}", T.name, T.author.as_deref().unwrap_or("")))).collect();
		assert_eq!(matching_themes(&list, &Hay, "", ThemeFilter::All), vec![0, 1, 2]);
		assert_eq!(matching_themes(&list, &Hay, "", ThemeFilter::Dark), vec![0, 2]);
		assert_eq!(matching_themes(&list, &Hay, "", ThemeFilter::Light), vec![1, 2]);
		assert_eq!(matching_themes(&list, &Hay, "NORD lee", ThemeFilter::All), vec![0]);
		assert!(matching_themes(&list, &Hay, "nord", ThemeFilter::Light).is_empty());

	}

	#[test]
	fn installed_themes_come_first_and_the_applied_one_before_them() {

		let list: Vec<ThemeInfo> = ["a", "b", "c", "d", "e", "f"].iter().map(|N| theme(N, "x", None)).collect();
		let Set = |Ids: &[&str]| Ids.iter().map(|s| s.to_string()).collect::<std::collections::HashSet<String>>();
		let All: Vec<usize> = (0..list.len()).collect();
		assert_eq!(installed_first(&list, All.clone(), &Set(&[]), ""), [0, 1, 2, 3, 4, 5], "nothing installed: the list's order");
		assert_eq!(installed_first(&list, All.clone(), &Set(&["e", "b"]), ""), [1, 4, 0, 2, 3, 5]);
		assert_eq!(installed_first(&list, All.clone(), &Set(&["e", "b"]), "e"), [4, 1, 0, 2, 3, 5]);
		assert_eq!(installed_first(&list, All.clone(), &Set(&["e"]), "mine"), [4, 0, 1, 2, 3, 5]);
		assert_eq!(installed_first(&list, All, &Set(&["b"]), "c"), [1, 0, 2, 3, 4, 5], "applied but not installed stays in place");
		assert_eq!(installed_first(&list, vec![0, 2, 5], &Set(&["f", "b"]), "f"), [5, 0, 2], "among a search's matches");

	}

	#[test]
	fn the_add_on_search_finds_by_name_maker_and_what_it_does() {

		let list: crate::addons::Manifest = serde_json::from_slice(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../addons.json")).unwrap()).unwrap();
		let Words = |A: &crate::addons::AddonInfo| format!("{} {} {} {}", A.name, A.id, A.author.as_deref().unwrap_or(""), A.summary.as_deref().unwrap_or(""));
		let Ids = |Q: &str| matching_addons(&list.addons, Q, Words).into_iter().map(|I| list.addons[I].id.clone()).collect::<Vec<_>>();
		assert_eq!(Ids("").len(), list.addons.len());
		assert_eq!(Ids("   ").len(), list.addons.len());
		assert_eq!(Ids("HYPERTASK"), ["hypertask"]);
		assert_eq!(Ids("rclone"), ["hyperdrive"]);
		assert_eq!(Ids("Dropbox"), ["hyperdrive"]);
		assert_eq!(Ids("hyper"), ["hyperdownload", "hyperdrive", "hypertask", "hypersnip"]);
		assert!(Ids("hyper task download").is_empty(), "every word has to match");
		assert_eq!(Ids("task hyper"), ["hypertask"], "in any order");
		assert!(Ids("no such add-on anywhere").is_empty());

	}

	#[test]
	fn a_kept_picture_is_used_until_it_is_old() {

		use std::time::Duration;
		let Week = Some(Duration::from_secs(7 * 24 * 3600));
		assert!(!super::kept_is_enough(None, Week), "nothing kept: the web");
		assert!(super::kept_is_enough(Some(Duration::from_secs(60)), Week));
		assert!(super::kept_is_enough(Some(Duration::from_secs(7 * 24 * 3600)), Week));
		assert!(!super::kept_is_enough(Some(Duration::from_secs(8 * 24 * 3600)), Week), "older than a week: asked again");
		assert!(super::kept_is_enough(Some(Duration::from_secs(400 * 24 * 3600)), None), "a screenshot's copy never ages");

	}

	#[test]
	fn only_unfinished_downloads_hold_an_update() {

		assert!(!downloading(&[]));
		assert!(!downloading(&[json!({"totalLength": "100", "completedLength": "100"})]));
		assert!(downloading(&[json!({"totalLength": "100", "completedLength": "40"})]));
		assert!(downloading(&[json!({"totalLength": "0", "completedLength": "0"})]));
		assert!(downloading(&[json!({"totalLength": 100, "completedLength": 99})]));

	}

	#[test]
	fn every_addon_with_settings_has_a_page_of_its_own() {

		use crate::settings_nav::{Cat, arg_of, cat_of, on_this_system};
		for (Id, sub) in super::PAGES {
			assert_eq!(super::page_of(Id), has_settings(Id).then_some(sub), "{Id}");
			assert_eq!(super::id_of_page(sub), Some(Id));
			assert_eq!(cat_of(sub), Cat::Addons, "{Id}");
			assert_eq!(arg_of(sub), Id, "its address is addons/{Id}");
		}
		for Id in ["hyperdownload", "hypertask", "inalterm", "hypersnip", "hyperdrive", "battray", "rustyeq"] {
			assert_eq!(has_settings(Id), super::PAGES.iter().any(|x| x.0 == Id) && (Id != "hyperdrive" || cfg!(windows)), "{Id}");
		}
		for (_, sub) in super::PAGES {
			assert!(!on_this_system(sub));
		}
		assert!(on_this_system(crate::settings_nav::Sub::Addons));

	}
}
