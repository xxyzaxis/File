use crate::settings::SettingsExt as _;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use velopack::sources::{GithubSource, UpdateSource};
use velopack::{VelopackAsset, VelopackAssetFeed};
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, VelopackApp};

pub const REPO: &str = "";

pub const APP_ID: &str = "velopack.foldwick";

pub fn window_app_id() -> &'static str {
	if fw_win::portable::data_dir().is_some() { "velopack.foldwick.portable" } else { APP_ID }
}

pub fn applies_update_at_start(FirstArg: Option<&str>, Packaged: bool, Pending: Option<&str>, Dismissed: Option<&str>) -> bool {

	if Packaged {
		return false;
	}
	if Pending.is_some() && Pending == Dismissed {
		return false;
	}
	match FirstArg {
		None => true,
		Some(A) if A.starts_with("--settings=") => true,
		Some(A) if fw_win::default_fm::is_shell_place(A) => false,
		Some(A) => !A.starts_with("--"),
	}

}

pub fn startup() {

	let First = std::env::args().nth(1);
	let Dismissed = crate::settings::Settings::dismissed_update_only();
	let Pending = Dismissed.as_ref().and_then(|_| manager()).and_then(|Um| Um.get_update_pending_restart()).map(|Asset| Asset.Version);
	VelopackApp::build()
		.set_auto_apply_on_startup(applies_update_at_start(First.as_deref(), fw_win::package::is_packaged(), Pending.as_deref(), Dismissed.as_deref()))
		.on_after_install_fast_callback(|_| after_install_or_update())
		.on_after_update_fast_callback(|_| {
			after_install_or_update();
			remember_dialogs_turned_off();
		})
		.on_before_uninstall_fast_callback(|_| before_uninstall())
		.run();

}

fn after_install_or_update() {

	let Ok(Me) = std::env::current_exe().map(|E| fw_win::package::launch_path(&E)) else { return };
	if fw_win::default_fm::is_enabled(fw_win::default_fm::CLASSES) {
		let _ = fw_win::default_fm::enable(&Me.display().to_string(), fw_win::default_fm::CLASSES);
	}
	if fw_win::dialogs::starts_with_windows() {
		let _ = fw_win::dialogs::set_start_with_windows(&Me, true);
	}
	if fw_win::dialogs::starts_with_windows_as("DirectLook") {
		let _ = fw_win::dialogs::set_start_with_windows_as("DirectLook", &Me.with_file_name("directlook.exe"), &["--background"], true);
	}
	let _ = crate::dialog_registration(crate::DialogReg::Follow);
	if let Some(Icon) = crate::settings::Settings::load().app_icon {
		fw_win::shell::ensure_com();
		fw_win::app_icon::apply(Some(&Icon));
	}

}

fn ticks_dialogs(AlreadyOn: bool, TurnedOffByHand: bool) -> bool {
	!AlreadyOn && !TurnedOffByHand
}

fn remember_dialogs_turned_off() {
	if !fw_win::dialog_reg::is_enabled(fw_win::dialog_reg::CLASSES) {
		crate::mark_file_dialogs_off(true);
	}
}

fn before_uninstall() {

	let Classes = fw_win::default_fm::CLASSES;
	if fw_win::default_fm::is_enabled(Classes) {
		let _ = fw_win::default_fm::disable(Classes);
	}
	let _ = fw_win::dialog_reg::disable(fw_win::dialog_reg::CLASSES);
	if fw_win::shell_switch::undo_for_uninstall() {
		log::info!("uninstall: the Windows shell was given back to Explorer");
	}
	let none = Path::new("");
	let _ = fw_win::dialogs::set_start_with_windows_as("DirectLook", none, &[], false);
	let _ = fw_win::dialogs::set_start_with_windows(none, false);
	if let Some(Dir) = crate::settings::path().and_then(|P| P.parent().map(Path::to_path_buf)) {
		fw_win::taskbar_autohide::release(&Dir);
	}
	fw_win::single_instance::send_to(&crate::look::ipc::app_name(), &crate::look::ipc::Msg::Quit.encode());
	std::thread::sleep(Duration::from_millis(500));
	crate::dock::control::stop_for_update();
	crate::hyperdownload::unregister_host();
	if let Some(Root) = crate::addons::root().filter(|R| !R.starts_with(crate::settings::local_data_dir().unwrap_or_default())) {
		let _ = std::fs::remove_dir_all(Root);
	}

}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
	NotInstalled,
	Store,
	StoreUpdate,
	Idle,
	Checking,
	UpToDate,
	Available(String),
	Downloading(String, u8),
	Preparing(String),
	Ready(String),
	Failed(String),
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

static IMPORTANT: Mutex<Option<String>> = Mutex::new(None);

pub const IMPORTANT_MARK: &str = "<!-- foldwick: important -->";

pub fn is_important(Version: &str) -> bool {
	IMPORTANT.lock().unwrap_or_else(|P| P.into_inner()).as_deref() == Some(Version)
}

fn version_parts(S: &str) -> Option<(u64, u64, u64)> {

	let Core = S.trim().trim_start_matches('v').split(['-', '+']).next()?;
	let mut It = Core.split('.').map(|X| X.parse::<u64>().ok());
	Some((It.next()??, It.next()??, It.next()??))

}

fn any_important(Releases: &[(String, String)], Current: &str, Target: &str) -> bool {

	let (Some(Cur), Some(Tgt)) = (version_parts(Current), version_parts(Target)) else { return false };
	Releases.iter().any(|(Tag, Notes)| version_parts(Tag).is_some_and(|v| v > Cur && v <= Tgt) && Notes.contains(IMPORTANT_MARK))

}

static IMPORTANCE_LEARNED: Mutex<Option<String>> = Mutex::new(None);

fn learn_importance(Target: &str) {

	if REPO.is_empty() || IMPORTANCE_LEARNED.lock().unwrap_or_else(|P| P.into_inner()).as_deref() == Some(Target) {
		return;
	}
	let Agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(8))).http_status_as_error(false).build().into();
	let Api = REPO.replace("https://github.com/", "https://api.github.com/repos/") + "/releases?per_page=15";
	let Answer = Agent
		.get(Api)
		.header("User-Agent", format!("foldwick/{}", version()))
		.header("Accept", "application/vnd.github+json")
		.call()
		.ok()
		.filter(|R| R.status() == 200)
		.and_then(|mut R| R.body_mut().read_to_string().ok())
		.and_then(|Text| serde_json::from_str::<serde_json::Value>(&Text).ok())
		.and_then(|v| v.as_array().cloned());
	let Learned = Answer.is_some();
	let Releases: Vec<(String, String)> = Answer
		.unwrap_or_default()
		.into_iter()
		.filter(|R| !R["draft"].as_bool().unwrap_or(false))
		.filter_map(|R| Some((R["tag_name"].as_str()?.to_string(), R["body"].as_str().unwrap_or("").to_string())))
		.collect();
	let Important = any_important(&Releases, &version(), Target);
	if Important {
		log::info!("update: {Target} is an important update");
	}
	*IMPORTANT.lock().unwrap_or_else(|P| P.into_inner()) = Important.then(|| Target.to_string());
	if Learned {
		*IMPORTANCE_LEARNED.lock().unwrap_or_else(|P| P.into_inner()) = Some(Target.to_string());
	}

}
static PENDING: Mutex<Option<UpdateInfo>> = Mutex::new(None);
static AVAILABLE: Mutex<Option<UpdateInfo>> = Mutex::new(None);

pub fn state() -> State {
	STATE.lock().unwrap().clone().unwrap_or(State::Idle)
}

fn set(S: State) {

	if matches!(S, State::Ready(_)) && !matches!(state(), State::Ready(_)) {
		*READY_SINCE.lock().unwrap() = Some(std::time::Instant::now());
	}
	*STATE.lock().unwrap() = Some(S);

}

static READY_SINCE: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

pub fn ready_since() -> Option<std::time::Instant> {
	*READY_SINCE.lock().unwrap()
}

pub fn busy() -> bool {
	matches!(state(), State::Checking | State::Downloading(..) | State::Preparing(_))
}

fn fake_check(Download: bool) {

	use std::thread::sleep;
	set(State::Checking);
	sleep(Duration::from_millis(1500));
	if !Download {
		set(State::Available("9.9.9".into()));
		return;
	}
	fake_download();

}

fn fake_download() {

	use std::thread::sleep;
	for Pct in (0..=100).step_by(4) {
		set(State::Downloading("9.9.9".into(), Pct));
		sleep(Duration::from_millis(120));
	}
	set(State::Preparing("9.9.9".into()));
	sleep(Duration::from_millis(1500));
	if std::env::var("FOLDWICK_FAKE_UPDATE").is_ok_and(|v| v.trim() == "important") {
		*IMPORTANT.lock().unwrap_or_else(|P| P.into_inner()) = Some("9.9.9".into());
	}
	set(State::Ready("9.9.9".into()));

}

static CHANNEL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_update_channel(Channel: crate::settings::UpdateChannel) {

	use crate::settings::UpdateChannel;
	let n = match Channel { UpdateChannel::Stable => 0, UpdateChannel::Canary => 1, UpdateChannel::Nightly => 2 };
	CHANNEL.store(n, std::sync::atomic::Ordering::Relaxed);

}

fn update_channel() -> crate::settings::UpdateChannel {

	use crate::settings::UpdateChannel;
	match CHANNEL.load(std::sync::atomic::Ordering::Relaxed) {
		1 => UpdateChannel::Canary,
		2 => UpdateChannel::Nightly,
		_ => UpdateChannel::Stable,
	}

}

struct ChannelSource {
	inner: GithubSource,
	nightly: Option<GithubSource>,
	channel: crate::settings::UpdateChannel,
}

fn is_nightly(Version: &str) -> bool {
	Version.split_once('-').is_some_and(|(_, Pre)| Pre.starts_with("nightly"))
}

fn nightly_feed<E: std::fmt::Display>(Releases: Result<VelopackAssetFeed, E>, Nightlies: Result<VelopackAssetFeed, E>) -> Result<VelopackAssetFeed, E> {

	let mut Feed = match (Releases, Nightlies) {
		(Ok(mut All), Ok(More)) => {
			All.Assets.extend(More.Assets);
			All
		}
		(Ok(One), Err(E)) | (Err(E), Ok(One)) => {
			log::warn!("update: one of the two feeds of the Nightly channel could not be read: {E}");
			One
		}
		(Err(E), Err(_)) => return Err(E),
	};
	Feed.Assets.retain(|A| A.Type.eq_ignore_ascii_case("Full"));
	Ok(Feed)

}

impl UpdateSource for ChannelSource {
	fn get_release_feed(&self, Channel: &str, App: &velopack::bundle::Manifest, StagedUserId: &str) -> Result<VelopackAssetFeed, velopack::Error> {

		let Releases = self.inner.get_release_feed(Channel, App, StagedUserId);
		let mut Feed = match &self.nightly {
			Some(nightly) => nightly_feed(Releases, nightly.get_release_feed(Channel, App, StagedUserId))?,
			None => Releases?,
		};
		Feed.Assets.retain(|A| self.channel.accepts(&A.Version));
		Ok(Feed)

	}
	fn download_release_entry(&self, Asset: &VelopackAsset, LocalFile: &Path, ProgressSender: Option<std::sync::mpsc::Sender<i16>>) -> Result<(), velopack::Error> {

		let From = self.nightly.as_ref().filter(|_| is_nightly(&Asset.Version)).unwrap_or(&self.inner);
		From.download_release_entry(Asset, LocalFile, ProgressSender)

	}
}

pub fn is_beta(Version: &str) -> bool {
	Version.split('+').next().unwrap_or("").contains('-')
}

fn manager() -> Option<UpdateManager> {

	if REPO.is_empty() {
		return None;
	}
	let Channel = update_channel().effective(env!("CARGO_PKG_VERSION"));
	let Prereleases = Channel != crate::settings::UpdateChannel::Stable;
	let nightly = (Channel == crate::settings::UpdateChannel::Nightly).then(|| GithubSource::new("", None, true));
	UpdateManager::new(ChannelSource { inner: GithubSource::new(REPO, None, Prereleases), nightly, channel: Channel }, None, None).ok()

}

pub fn version_full() -> String {

	let Built = env!("FOLDWICK_BUILT").parse::<i64>().ok().and_then(|S| chrono::DateTime::from_timestamp(S, 0));
	let When = Built.map(|t| build_stamp(&t.with_timezone(&chrono::Local))).unwrap_or_default();
	format!("{} · {} · {When}", version(), env!("FOLDWICK_COMMIT"))

}

fn build_stamp<Tz: chrono::TimeZone>(When: &chrono::DateTime<Tz>) -> String
where
	Tz::Offset: std::fmt::Display,
{
	When.format("%Y.%m.%d %H:%M").to_string()
}

pub fn version() -> String {

	static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
	V.get_or_init(|| manager().map(|M| M.get_current_version_as_string()).unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())).clone()

}

pub fn deltas_are_the_smaller_download(Deltas: &[u64], Full: u64) -> bool {

	let Sum = Deltas.iter().fold(0u64, |All, One| All.saturating_add(*One));
	!Deltas.is_empty() && Sum < Full

}

const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

fn within<T: Send + 'static>(Timeout: std::time::Duration, F: impl FnOnce() -> T + Send + 'static) -> Option<T> {

	let (Tx, Rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let _ = Tx.send(F());
	});
	Rx.recv_timeout(Timeout).ok()

}

pub fn check(Download: bool) {
	check_with(Download, false)
}

pub fn check_quietly(Download: bool) {
	check_with(Download, true)
}

pub fn newer_than_waiting(Target: &str, Waiting: &str) -> bool {

	use std::cmp::Ordering;

	fn split(v: &str) -> Option<([&str; 3], Option<&str>)> {

		let v = v.trim().trim_start_matches('v');
		let v = v.split_once('+').map_or(v, |(Version, _)| Version);
		let (Core, Prerelease) = v
			.split_once('-')
			.map_or((v, None), |(Core, Prerelease)| (Core, Some(Prerelease)));
		if Prerelease.is_some_and(|P| P.is_empty() || P.split('.').any(str::is_empty)) {
			return None;
		}
		let mut Parts = Core.split('.');
		let mut Core = ["0"; 3];
		for Part in &mut Core {
			let Some(Value) = Parts.next() else { break };
			if Value.is_empty() || !Value.bytes().all(|B| B.is_ascii_digit()) {
				return None;
			}
			*Part = Value;
		}
		if Parts.next().is_some() {
			return None;
		}
		Some((Core, Prerelease))

	}

	fn number_cmp(A: &str, B: &str) -> Ordering {

		let A = A.trim_start_matches('0');
		let B = B.trim_start_matches('0');
		let A = if A.is_empty() { "0" } else { A };
		let B = if B.is_empty() { "0" } else { B };
		A.len().cmp(&B.len()).then_with(|| A.cmp(B))

	}

	fn prerelease_cmp(A: &str, B: &str) -> Ordering {

		let A: Vec<_> = A.split('.').collect();
		let B: Vec<_> = B.split('.').collect();
		for (A, B) in A.iter().zip(&B) {
			let ANum = A.bytes().all(|c| c.is_ascii_digit());
			let BNum = B.bytes().all(|c| c.is_ascii_digit());
			let Order = match (ANum, BNum) {
				(true, true) => number_cmp(A, B),
				(true, false) => Ordering::Less,
				(false, true) => Ordering::Greater,
				(false, false) => A.cmp(B),
			};
			if Order != Ordering::Equal {
				return Order;
			}
		}
		A.len().cmp(&B.len())

	}

	let Some((TargetCore, TargetPre)) = split(Target) else {
		return false;
	};
	let Some((WaitingCore, WaitingPre)) = split(Waiting) else {
		return false;
	};
	for (Target, Waiting) in TargetCore.iter().zip(WaitingCore) {
		let Order = number_cmp(Target, Waiting);
		if Order != Ordering::Equal {
			return Order == Ordering::Greater;
		}
	}
	match (TargetPre, WaitingPre) {
		(None, Some(_)) => true,
		(Some(Target), Some(Waiting)) => prerelease_cmp(Target, Waiting) == Ordering::Greater,
		_ => false,
	}

}

const RATE_LIMIT_WAIT: Duration = Duration::from_secs(15 * 60);
static RATE_LIMITED_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn is_rate_limit(Error: &str) -> bool {
	Error.to_ascii_lowercase().contains("rate limit")
}

fn rate_limit_left(LimitedAt: Option<std::time::Instant>, Now: std::time::Instant) -> Option<Duration> {

	let Left = RATE_LIMIT_WAIT.checked_sub(Now.duration_since(LimitedAt?))?;
	(!Left.is_zero()).then_some(Left)

}

fn check_with(Download: bool, Quiet: bool) {

	if std::env::var_os("FOLDWICK_FAKE_UPDATE").is_some() {
		return fake_check(Download);
	}
	if fw_win::package::is_packaged() {
		if !Quiet {
			set(State::Checking);
		}
		match fw_win::package::store_update_available() {
			Ok(true) => set(State::StoreUpdate),
			Ok(false) => set(State::Store),
			Err(E) => {
				log::info!("store edition: the Store could not be asked for an update: {E}");
				set(State::Store);
			}
		}
		return;
	}
	let Some(Um) = manager() else {
		set(State::NotInstalled);
		return;
	};
	let Waiting = Um.get_update_pending_restart();
	let KeepWaiting = |Why: &str| match &Waiting {
		Some(Ready) => {
			log::info!("update: {Why}; {} still waits for the restart", Ready.Version);
			set(State::Ready(Ready.Version.clone()));
			true
		}
		None => false,
	};
	if let Some(Left) = rate_limit_left(*RATE_LIMITED_AT.lock().unwrap_or_else(|P| P.into_inner()), std::time::Instant::now()) {
		let Minutes = Left.as_secs().div_ceil(60);
		if !KeepWaiting("the GitHub rate limit wait is still running") {
			set(State::Failed(format!("GitHub rate limit reached. Try again in about {Minutes} minutes.")));
		}
		return;
	}
	if let Some(Ready) = &Waiting {
		learn_importance(&Ready.Version);
	}
	if !(Quiet && Waiting.is_some()) {
		set(State::Checking);
	}
	let Asking = Um.clone();
	match within(CHECK_TIMEOUT, move || Asking.check_for_updates()) {
		Some(Ok(UpdateCheck::UpdateAvailable(Info)))
			if Waiting.as_ref().is_some_and(|Ready| !newer_than_waiting(&Info.TargetFullRelease.Version, &Ready.Version)) =>
		{
			KeepWaiting("nothing newer in the feed");
		}
		Some(Ok(UpdateCheck::UpdateAvailable(mut Info))) => {
			*RATE_LIMITED_AT.lock().unwrap_or_else(|P| P.into_inner()) = None;
			let Deltas: Vec<u64> = Info.DeltasToTarget.iter().map(|A| A.Size).collect();
			if !Deltas.is_empty() && !deltas_are_the_smaller_download(&Deltas, Info.TargetFullRelease.Size) {
				log::info!("update: {} deltas ({:?} bytes) against a full package of {} bytes: taking the full one", Deltas.len(), Deltas, Info.TargetFullRelease.Size);
				Info.DeltasToTarget.clear();
				Info.BaseRelease = None;
			}
			if !Download {
				let v = Info.TargetFullRelease.Version.clone();
				*AVAILABLE.lock().unwrap_or_else(|P| P.into_inner()) = Some(*Info);
				set(State::Available(v));
				return;
			}
			fetch(&Um, *Info);
		}
		Some(Ok(_)) => {
			*RATE_LIMITED_AT.lock().unwrap_or_else(|P| P.into_inner()) = None;
			if !KeepWaiting("up to date") {
				set(State::UpToDate)
			}
		}
		Some(Err(E)) => {
			if is_rate_limit(&E.to_string()) {
				*RATE_LIMITED_AT.lock().unwrap_or_else(|P| P.into_inner()) = Some(std::time::Instant::now());
			}
			if !KeepWaiting(&format!("the check failed ({E})")) {
				set(State::Failed(E.to_string()))
			}
		}
		None => {
			if !KeepWaiting("GitHub did not answer") {
				set(State::Failed("GitHub did not answer within 20 seconds; check the connection".into()))
			}
		}
	}

}

pub fn download_available() {

	if std::env::var_os("FOLDWICK_FAKE_UPDATE").is_some() {
		return fake_download();
	}
	let Kept = AVAILABLE.lock().unwrap_or_else(|P| P.into_inner()).take();
	match (Kept, manager()) {
		(Some(Info), Some(Um)) => fetch(&Um, Info),
		_ => check(true),
	}

}

fn progress_state(Version: &str, Pct: i16) -> State {
	if Pct == velopack::PROGRESS_PREPARING {
		State::Preparing(Version.to_string())
	} else {
		State::Downloading(Version.to_string(), Pct.clamp(0, 100) as u8)
	}
}

fn fetch(Um: &UpdateManager, Info: UpdateInfo) {

	let v = Info.TargetFullRelease.Version.clone();
	set(State::Downloading(v.clone(), 0));
	let (Tx, Rx) = std::sync::mpsc::channel::<i16>();
	let Pv = v.clone();
	let Progress = std::thread::spawn(move || {
		for Pct in Rx {
			set(progress_state(&Pv, Pct));
		}
	});
	let Result = Um.download_updates(&Info, Some(Tx));
	let _ = Progress.join();
	match Result {
		Ok(()) => {
			*PENDING.lock().unwrap() = Some(Info);
			set(State::Ready(v.clone()));
			learn_importance(&v);
		}
		Err(E) => set(State::Failed(E.to_string())),
	}

}

pub fn spawn_checks(Cx: &mut gpui::App, Changed: impl Fn(&mut gpui::App) + 'static) {

	let Fake = std::env::var_os("FOLDWICK_FAKE_UPDATE").is_some();
	if fw_win::package::is_packaged() && !Fake {
		log::info!("store edition: package {}", fw_win::package::full_name().unwrap_or_default());
		set(State::Store);
	}
	if std::env::var_os("FOLDWICK_CONFIG_DIR").is_some() && !Fake {
		return;
	}
	Cx.spawn(async move |Cx| {
		let mut Wait = Duration::from_secs(if Fake { 2 } else { 30 });
		loop {
			Cx.background_executor().timer(Wait).await;
			Wait = Duration::from_secs(2 * 3600);
			let (Auto, Channel) = Cx.update(|Cx| {
				let S = Cx.global::<crate::settings::Settings>();
				(S.auto_update, S.beta_updates)
			});
			set_update_channel(Channel);
			if !Auto {
				continue;
			}
			let Run = Cx.background_executor().spawn(async { check_quietly(true) });
			redraw_while_busy(Cx).await;
			Run.await;
			Cx.update(|Cx| Changed(Cx));
		}
	})
	.detach();

}

pub async fn redraw_while_busy(Cx: &mut gpui::AsyncApp) {

	Cx.background_executor().timer(Duration::from_millis(50)).await;
	while busy() {
		Cx.update(|Cx| Cx.refresh_windows());
		Cx.background_executor().timer(Duration::from_millis(150)).await;
	}
	Cx.update(|Cx| Cx.refresh_windows());

}

pub fn restart_to_update_saving(Cx: &mut gpui::App) {
	Cx.defer(|Cx| {
		crate::workspace::save_all_sessions(Cx);
		crate::restart_windows::remember(Cx);
		std::thread::spawn(|| {
			restart_to_update();
			crate::restart_windows::forget();
		});
	});
}

pub fn restart_to_update() {

	if let Some(Package) = fw_win::package::full_name() {
		log::warn!("update: not applied, this process runs inside the package {Package}");
		return;
	}
	let Some(Um) = manager() else { return };
	let Pending = PENDING.lock().unwrap().clone();
	fw_win::single_instance::send_to(&crate::look::ipc::app_name(), &crate::look::ipc::Msg::Quit.encode());
	std::thread::sleep(Duration::from_millis(300));
	crate::dock::control::stop_for_update();
	let Asset = match Pending {
		Some(Info) => Info.TargetFullRelease.clone(),
		None => match Um.get_update_pending_restart() {
			Some(Asset) => Asset,
			None => return,
		},
	};
	let Splash = crate::update_splash::launch();
	match Um.wait_exit_then_apply_updates(&Asset, Splash.is_some(), true, Vec::<String>::new()) {
		Ok(()) => {
			fw_win::handover::GATE.leave_now();
			crate::end_after_pdf(0);
			std::process::exit(0)
		}
		Err(E) => {
			if let Some(mut S) = Splash {
				let _ = S.kill();
			}
			set(State::Failed(E.to_string()));
		}
	}

}

pub fn star_due(S: &crate::settings::Settings) -> bool {
	!REPO.is_empty() && star_ready(S)
}

fn star_ready(S: &crate::settings::Settings) -> bool {

	let Now = chrono::Utc::now().timestamp_millis();
	!S.star_asked && S.first_start_ms > 0 && S.starts >= 30 && Now - S.first_start_ms >= 7 * 24 * 3600 * 1000

}

pub fn count_start(Cx: &mut gpui::App) {

	if std::env::var_os("FOLDWICK_CONFIG_DIR").is_some() {
		return;
	}
	START_COUNTED.store(true, std::sync::atomic::Ordering::Relaxed);
	let Now = chrono::Utc::now().timestamp_millis();
	let First = Cx.global::<crate::settings::Settings>().first_start_ms == 0;
	crate::settings::update(Cx, |S| {
		if S.first_start_ms == 0 {
			S.first_start_ms = Now;
		}
		S.starts = S.starts.saturating_add(1);
	});
	if First {
		FIRST_START_ASK.store(true, std::sync::atomic::Ordering::Relaxed);
	}

}

static START_COUNTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn window_counts_as_a_start(TestCopy: bool, StartJustCounted: bool) -> bool {
	!TestCopy && !StartJustCounted
}

pub fn count_window_from_none(Cx: &mut gpui::App) {

	let TestCopy = std::env::var_os("FOLDWICK_CONFIG_DIR").is_some();
	if !window_counts_as_a_start(TestCopy, START_COUNTED.swap(false, std::sync::atomic::Ordering::Relaxed)) {
		return;
	}
	crate::settings::update(Cx, |S| S.starts = S.starts.saturating_add(1));

}

fn asks_at_first_start(Portable: bool, OtherHandler: bool, Packaged: bool) -> bool {
	!Portable && !OtherHandler && !Packaged
}

static FIRST_START_ASK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn ask_first_start(Cx: &mut gpui::App) {

	if !FIRST_START_ASK.swap(false, std::sync::atomic::Ordering::Relaxed) {
		return;
	}
	let Portable = fw_win::portable::data_dir().is_some();
	let Asks = Cx.background_executor().spawn(async move {
		std::thread::sleep(Duration::from_millis(700));
		let Classes = fw_win::default_fm::CLASSES;
		let Other = fw_win::default_fm::other_folder_handler(Classes).is_some_and(|O| O.program_exists);
		if !asks_at_first_start(Portable, Other, fw_win::package::is_packaged()) || fw_win::default_fm::is_enabled(Classes) {
			return None;
		}
		Some(ticks_dialogs(fw_win::dialog_reg::is_enabled(fw_win::dialog_reg::CLASSES), crate::file_dialogs_turned_off_by_hand()))
	});
	Cx.spawn(async move |Cx| {
		let Some(Dialogs) = Asks.await else { return };
		let _ = Cx.update(|Cx| {
			let Some(W) = Cx.active_window().or_else(|| Cx.windows().first().copied()) else { return };
			let _ = W.update(Cx, |_, Window, Cx| first_start_question(Dialogs, Window, Cx));
		});
	})
	.detach();

}

fn first_start_message() -> String {

	let Base = crate::t!("Evet derseniz foldwick varsayılan dosya yöneticiniz olur: masaüstündeki klasörler, Win+E, Geri Dönüşüm Kutusu ve başka programların \"Klasörde göster\" komutu foldwick'te açılır. İstediğiniz zaman Ayarlar'dan ya da Ana Sayfa'daki Hızlı kurulum'dan değiştirebilirsiniz.").to_string();
	if fw_win::smart_app_control::is_on() {
		format!("{Base}\n\n{}", crate::t!("Akıllı Uygulama Denetimi açık: \"Aç / Kaydet pencerelerinde foldwick\" işaretliyken tarayıcılarda indirmeler engellenebilir (foldwick imzalanana kadar)."))
	} else {
		Base
	}

}
fn first_start_question(Dialogs: bool, Window: &mut gpui::Window, Cx: &mut gpui::App) {

	use crate::prompt::{Button, Check, Kind};
	let Tick = std::rc::Rc::new(std::cell::Cell::new(Dialogs));
	let Picked = Tick.clone();
	let Yes = Button::new(crate::t!("Evet"), Kind::Primary, move |_, Window, Cx| {
		log::warn!("first start: the user chose foldwick as the file manager (Open / Save dialogs: {})", Picked.get());
		crate::suggest::open_folders_in_foldwick(Picked.get(), Window, Cx);
		Ok(())
	});
	let Later = Button::new(crate::t!("Şimdi değil"), Kind::Normal, |_, _, _| Ok(()));
	let check = Check { label: crate::t!("Aç / Kaydet pencerelerinde foldwick").into(), note: "".into(), on: Tick };
	crate::prompt::show_with_checks(
		crate::t!("Klasörler foldwick'te açılsın mı?"),
		Some(first_start_message()),
		Vec::new(),
		vec![check],
		vec![Yes, Later],
		None,
		Window,
		Cx,
	);

}

#[cfg(test)]
mod tests {
	#[test]
	fn every_restart_button_saves_the_open_tabs_first() {
		for (Name, Src) in [
			("settings_view.rs", include_str!("settings_view.rs")),
			("status_center.rs", include_str!("status_center.rs")),
			("workspace.rs", include_str!("workspace.rs")),
		] {
			assert!(!Src.contains("spawn(crate::installer::restart_to_update)"), "{Name} restarts without saving the session");
			assert!(Src.contains("restart_to_update_saving(Cx)"), "{Name}");
		}
	}

	use super::{RATE_LIMIT_WAIT, State, progress_state, build_stamp, is_beta, is_rate_limit, rate_limit_left, star_ready, newer_than_waiting, asks_at_first_start, ticks_dialogs, window_counts_as_a_start, within};

	#[test]
	fn the_first_question_ticks_the_open_save_dialogs_unless_the_user_turned_them_off() {

		assert!(ticks_dialogs(false, false), "a first install");
		assert!(!ticks_dialogs(false, true), "someone who turned them off (issue 3007)");
		assert!(!ticks_dialogs(true, false));
		assert!(!ticks_dialogs(true, true));

	}

	#[test]
	fn an_install_and_a_first_start_register_nothing_by_themselves() {

		let Src = include_str!("installer.rs");
		let Part = |From: &str, To: &str| {
			let A = Src.find(From).unwrap_or_else(|| panic!("{From}"));
			&Src[A..A + Src[A..].find(To).unwrap_or_else(|| panic!("{To}"))]
		};
		let Hooks = Part("pub fn startup()", "fn after_install_or_update()");
		assert!(!Hooks.contains("DialogReg::Enable") && !Hooks.contains("default_fm::enable"), "the install hook");
		let First = Part("pub fn count_start(", "fn first_start_question(");
		assert!(!First.contains("default_fm::enable") && !First.contains("set_file_dialogs") && !First.contains("DialogReg::Enable"), "the first start");

	}

	#[test]
	fn the_build_stamp_reads_year_first() {

		let When = chrono::DateTime::from_timestamp(1_793_000_000, 0).unwrap();
		assert_eq!(build_stamp(&When), "2026.10.26 07:33");

	}

	#[test]
	fn a_window_from_nothing_is_one_more_start() {

		assert!(window_counts_as_a_start(false, false), "the tray copy shows its window again");
		assert!(!window_counts_as_a_start(false, true), "the window of the start count_start counted");
		assert!(!window_counts_as_a_start(true, false), "a test copy counts nothing");

	}

	#[test]
	fn the_first_start_asks_about_folders_only_when_nothing_else_opens_them() {

		assert!(asks_at_first_start(false, false, false));
		assert!(!asks_at_first_start(true, false, false), "a portable copy leaves the registry alone");
		assert!(!asks_at_first_start(false, true, false), "another file manager is kept");
		assert!(!asks_at_first_start(false, false, true), "the Store edition: Settings or Quick setup");

	}
	use std::time::Duration;

	#[test]
	fn the_patch_step_is_preparing_and_not_a_stuck_percent() {

		assert_eq!(progress_state("1.3.0", velopack::PROGRESS_PREPARING), State::Preparing("1.3.0".into()));
		assert_eq!(progress_state("1.3.0", 70), State::Downloading("1.3.0".into(), 70));
		assert_eq!(progress_state("1.3.0", 100), State::Downloading("1.3.0".into(), 100));
		assert_eq!(progress_state("1.3.0", 140), State::Downloading("1.3.0".into(), 100));

	}

	#[test]
	fn a_beta_is_a_version_with_a_pre_release_part() {

		assert!(is_beta("0.7.0-beta.1"));
		assert!(is_beta("1.0.0-rc.2+build.5"));
		assert!(!is_beta("0.6.5"));
		assert!(!is_beta("0.7.0"));
		assert!(!is_beta("0.7.0+with-a-hyphen-in-the-build-part"));
		assert!(!is_beta(""));

	}

	#[test]
	fn a_rate_limit_answer_starts_a_wait_and_a_network_failure_does_not() {

		assert!(is_rate_limit("http status: 403: API rate limit exceeded"));
		assert!(is_rate_limit("Rate Limit reached"));
		assert!(!is_rate_limit("connection reset by peer"));
		let At = std::time::Instant::now();
		assert_eq!(rate_limit_left(None, At), None);
		assert_eq!(rate_limit_left(Some(At), At), Some(RATE_LIMIT_WAIT));
		assert_eq!(rate_limit_left(Some(At), At + Duration::from_secs(60)), Some(RATE_LIMIT_WAIT - Duration::from_secs(60)));
		assert_eq!(rate_limit_left(Some(At), At + RATE_LIMIT_WAIT), None);
		assert_eq!(rate_limit_left(Some(At), At + RATE_LIMIT_WAIT + Duration::from_secs(60)), None);

	}

	#[test]
	fn a_check_that_does_not_come_back_is_given_up_on() {

		assert_eq!(
			within(Duration::from_millis(30), || {
				std::thread::sleep(Duration::from_millis(400));
				7
			}),
			None
		);
		assert_eq!(within(Duration::from_secs(5), || 7), Some(7));

	}

	#[test]
	fn channels_take_only_their_own_releases_and_a_test_build_keeps_its_channel() {

		use crate::settings::UpdateChannel::{Canary, Nightly, Stable};
		assert!(Stable.accepts("1.3.0") && !Stable.accepts("1.3.0-beta.2") && !Stable.accepts("1.4.0-nightly.20261218.abc1234"));
		assert!(Canary.accepts("1.3.0") && Canary.accepts("1.3.0-beta.2") && !Canary.accepts("1.4.0-nightly.20261218.abc1234"));
		assert!(Nightly.accepts("1.3.0") && Nightly.accepts("1.3.0-beta.2") && Nightly.accepts("1.4.0-nightly.20261218.abc1234"));
		assert_eq!(Stable.effective("1.3.0"), Stable);
		assert_eq!(Stable.effective("1.3.0-beta.2"), Canary, "installed by hand: the next betas and then the release");
		assert_eq!(Stable.effective("1.4.0-nightly.20261218.abc1234"), Nightly);
		assert_eq!(Canary.effective("1.3.0"), Canary);
		assert_eq!(Nightly.effective("1.3.0"), Nightly);
		let Old: crate::settings::UpdateChannel = toml::Value::Boolean(true).try_into().unwrap();
		assert_eq!(Old, Canary);
		let Old: crate::settings::UpdateChannel = toml::Value::Boolean(false).try_into().unwrap();
		assert_eq!(Old, Stable);
		assert_eq!(toml::Value::try_from(Canary).unwrap(), toml::Value::Boolean(true));
		assert_eq!(toml::Value::try_from(Stable).unwrap(), toml::Value::Boolean(false));
		assert_eq!(toml::Value::try_from(Nightly).unwrap().as_str(), Some("nightly"));
		assert_eq!(crate::settings::Settings::default().beta_updates, Stable);
		assert!(newer_than_waiting("1.4.0-nightly.20261218.abc1234", "1.3.0"));
		assert!(newer_than_waiting("1.3.0", "1.3.0-beta.2"));
		assert!(!newer_than_waiting("1.3.0", "1.4.0-nightly.20261218.abc1234"));

	}

	#[test]
	fn star_strip_waits_a_week_and_30_starts() {

		let Now = chrono::Utc::now().timestamp_millis();
		let Week = 7 * 24 * 3600 * 1000;
		let mut S = crate::settings::Settings::default();
		assert!(!star_ready(&S));
		S.first_start_ms = Now - Week - 1;
		S.starts = 29;
		assert!(!star_ready(&S));
		S.starts = 30;
		assert!(star_ready(&S));
		S.first_start_ms = Now - Week + 60_000;
		assert!(!star_ready(&S));
		S.first_start_ms = Now - Week - 1;
		S.star_asked = true;
		assert!(!star_ready(&S));

	}
}

#[cfg(test)]
mod delta_tests {
	use super::deltas_are_the_smaller_download;

	const MB: u64 = 1024 * 1024;

	#[test]
	fn deltas_are_taken_only_while_they_are_less_to_download() {

		let Full = 388 * MB / 10;
		let Chain = [115 * MB / 10, 100 * MB / 10, 97 * MB / 10, 96 * MB / 10, 100 * MB / 10];
		assert!(deltas_are_the_smaller_download(&Chain[..1], Full), "one release behind: 11.5 MB");
		assert!(deltas_are_the_smaller_download(&Chain[..2], Full), "two behind: 21.5 MB");
		assert!(deltas_are_the_smaller_download(&Chain[..3], Full), "three behind: 31.2 MB");
		assert!(!deltas_are_the_smaller_download(&Chain[..4], Full), "four behind: 40.8 MB is more than the full package");
		assert!(!deltas_are_the_smaller_download(&Chain, Full));

	}

	#[test]
	fn nothing_to_chain_or_an_unknown_size_means_the_full_package() {

		assert!(!deltas_are_the_smaller_download(&[], 40 * MB));
		assert!(!deltas_are_the_smaller_download(&[5 * MB], 0), "a feed that does not tell the full package's size");
		assert!(deltas_are_the_smaller_download(&[0], 40 * MB), "a delta of unknown size is still tried: Velopack falls back by itself");
		assert!(!deltas_are_the_smaller_download(&[u64::MAX, 1], u64::MAX), "no overflow");
		assert!(!deltas_are_the_smaller_download(&[40 * MB], 40 * MB), "the same size: the full package, which needs no patching");

	}
}

#[cfg(test)]
mod start_apply_tests {
	use super::applies_update_at_start;

	#[test]
	fn only_a_start_the_user_means_applies_a_waiting_update() {

		for Open in [None, Some(r"C:\Users\x\Documents"), Some("D:\\"), Some("report.pdf"), Some("--settings=dock/dock"), Some("--settings=system/diagnostics#action:speed_test")] {
			assert!(applies_update_at_start(Open, false, Some("1.2.2"), None), "{Open:?}");
			assert!(!applies_update_at_start(Open, true, Some("1.2.2"), None), "{Open:?} inside a package: the new version would land in its private folder");
			assert!(!applies_update_at_start(Open, false, Some("1.2.2"), Some("1.2.2")), "{Open:?} put off with Later");
			assert!(applies_update_at_start(Open, false, Some("1.2.3"), Some("1.2.2")), "{Open:?} newer than the dismissed one");
		}
		for Side in ["--pick", "--dock", "--shell", "--quick-search", "--no-window", "--update-splash", "--bar-preview", "--shell-probe", "--veloapp-updated", "--veloapp-obsolete", "--open-with-folder"] {
			assert!(!applies_update_at_start(Some(Side), false, Some("1.2.2"), None), "{Side}");
		}
		for Place in [
			r"::{26EE0668-A00A-44D7-9371-BEB064C98683}\1\Fonts",
			"::{26EE0668-A00A-44D7-9371-BEB064C98683}",
			"shell:Fonts",
			"Shell:ControlPanelFolder",
		] {
			assert!(!applies_update_at_start(Some(Place), false, Some("1.2.2"), None), "{Place}");
		}

	}
}

#[cfg(test)]
mod important_tests {
	use super::{IMPORTANT_MARK, any_important, version_parts};

	#[test]
	fn versions_are_read_as_numbers() {

		assert_eq!(version_parts("v0.8.7"), Some((0, 8, 7)));
		assert_eq!(version_parts("0.10.0-beta.2"), Some((0, 10, 0)));
		assert_eq!(version_parts("0.8"), None);
		assert!(version_parts("0.10.0") > version_parts("0.9.12"), "numbers, not text");

	}

	#[test]
	fn an_update_is_important_when_a_release_on_the_way_is_marked() {

		let Notes = |Important: bool| if Important { format!("## Fixed\n{IMPORTANT_MARK}\n- the dock") } else { "## Fixed\n- a typo".to_string() };
		let Rel = |Tag: &str, Imp: bool| (Tag.to_string(), Notes(Imp));
		let List = vec![Rel("v0.8.9", false), Rel("v0.8.8", false), Rel("v0.8.7", true), Rel("v0.8.6", false)];
		assert!(any_important(&List, "0.8.6", "0.8.9"), "0.8.7 is on the way from 0.8.6 to 0.8.9");
		assert!(any_important(&List, "0.8.6", "0.8.7"));
		assert!(!any_important(&List, "0.8.7", "0.8.9"), "already past the important one");
		assert!(!any_important(&List, "0.8.5", "0.8.6"), "the important one is after the target");
		assert!(!any_important(&[Rel("v0.8.7", false)], "0.8.6", "0.8.7"));
		assert!(!any_important(&List, "x", "0.8.9"), "an unreadable version: ordinary");

	}
}

#[cfg(test)]
mod waiting_tests {
	use super::newer_than_waiting;

	#[test]
	fn a_newer_release_replaces_the_update_that_waits_for_the_restart() {

		assert!(newer_than_waiting("1.1.6", "1.1.5"));
		assert!(newer_than_waiting("1.2.0", "1.1.9"));
		assert!(newer_than_waiting("2.0.0", "1.10.3"));
		assert!(!newer_than_waiting("1.1.5", "1.1.5"));
		assert!(!newer_than_waiting("1.1.4", "1.1.5"));
		assert!(newer_than_waiting("1.1.5", "1.1.5-beta.1"));
		assert!(!newer_than_waiting("1.1.5-beta.1", "1.1.5"));
		assert!(newer_than_waiting("1.1.5-beta.2", "1.1.5-beta.1"));
		assert!(newer_than_waiting("1.1.6-beta.1", "1.1.5"));
		assert!(newer_than_waiting("v1.1.6", "1.1.5-local.4"));
		assert!(!newer_than_waiting("1.1.5-local.3", "1.1.5-local.4"));

	}

	#[test]
	fn prerelease_identifiers_follow_semver_order() {

		assert!(newer_than_waiting("1.4.0-rc.1", "1.4.0-beta.10"));
		assert!(newer_than_waiting("1.4.0-beta.1", "1.4.0-alpha.1"));
		assert!(newer_than_waiting("1.4.0-beta.alpha", "1.4.0-beta.2"));
		assert!(newer_than_waiting("1.4.0-beta.10", "1.4.0-beta.2"));
		assert!(!newer_than_waiting("1.4.0-beta.2", "1.4.0-beta.10"));
		assert!(newer_than_waiting("1.4.0-alpha.1", "1.4.0-alpha"));

	}

	#[test]
	fn build_metadata_does_not_change_precedence() {

		assert!(!newer_than_waiting("1.4.0+newer", "1.4.0+older"));
		assert!(!newer_than_waiting(
			"1.4.0-beta.2+newer",
			"1.4.0-beta.2+older"
		));

	}

	#[test]
	fn invalid_version_strings_are_not_considered_newer() {

		assert!(!newer_than_waiting("garbage", "1.4.0"));
		assert!(!newer_than_waiting("1.4.0", "garbage"));
		assert!(!newer_than_waiting("1.4.0-", "1.4.0-beta.1"));

	}

	#[test]
	fn the_nightly_channel_reads_both_feeds_and_takes_full_packages_only() {

		use super::{VelopackAsset, VelopackAssetFeed, is_nightly, nightly_feed};
		let Feed = |v: &[(&str, &str)]| {
			let Assets = v.iter().map(|(Version, kind)| VelopackAsset { Version: Version.to_string(), Type: kind.to_string(), ..Default::default() }).collect();
			Ok::<_, String>(VelopackAssetFeed { Assets: Assets })
		};
		let Versions = |F: Result<VelopackAssetFeed, String>| F.unwrap().Assets.into_iter().map(|A| A.Version).collect::<Vec<_>>();
		let Releases = || Feed(&[("1.3.5-beta.1", "Full"), ("1.3.5-beta.1", "Delta"), ("1.3.4", "Full")]);
		let Nightlies = || Feed(&[("1.3.5-nightly.20261227.gabc1234", "Full")]);
		assert_eq!(Versions(nightly_feed(Releases(), Nightlies())), ["1.3.5-beta.1", "1.3.4", "1.3.5-nightly.20261227.gabc1234"]);
		assert_eq!(Versions(nightly_feed(Releases(), Err("offline".into()))), ["1.3.5-beta.1", "1.3.4"]);
		assert_eq!(Versions(nightly_feed(Err("offline".into()), Nightlies())), ["1.3.5-nightly.20261227.gabc1234"]);
		assert!(nightly_feed(Err("a".to_string()), Err("b".to_string())).is_err());
		assert!(newer_than_waiting("1.3.5-nightly.20261227.gabc1234", "1.3.5-beta.2"));
		assert!(newer_than_waiting("1.3.5", "1.3.5-nightly.20261227.gabc1234"));
		assert!(is_nightly("1.3.5-nightly.20261227.gabc1234") && !is_nightly("1.3.5-beta.2") && !is_nightly("1.3.5"));

	}

	#[test]
	fn nightly_labels_keep_date_and_hash_ordering() {

		assert!(newer_than_waiting(
			"1.4.0-nightly.20261219.abc1234",
			"1.4.0-nightly.20261218.def5678"
		));
		assert!(newer_than_waiting(
			"1.4.0-nightly.20261218.def5678",
			"1.4.0-nightly.20261218.abc1234"
		));
		assert!(newer_than_waiting(
			"1.4.0-nightly.20261218.f123",
			"1.4.0-nightly.20261218.e999"
		));

	}
}
