use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fw_win::bench::{App, AppKind, Machine, OpenResult};

pub const RUNS: usize = 3;
const OPEN_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum OpenTest {
	Start,
	Files1k,
	Files10k,
	Files100k,
	Images,
}

impl OpenTest {
	pub const ALL: [OpenTest; 5] = [OpenTest::Start, OpenTest::Files1k, OpenTest::Files10k, OpenTest::Files100k, OpenTest::Images];

	pub fn folder(self) -> &'static str {
		match self {
			OpenTest::Start => "fw-bench empty",
			OpenTest::Files1k => "fw-bench 1000",
			OpenTest::Files10k => "fw-bench 10000",
			OpenTest::Files100k => "fw-bench 100000",
			OpenTest::Images => "fw-bench images",
		}
	}
}

#[derive(Debug, Clone)]
pub struct Plan {
	pub apps: Vec<App>,
	pub open: Vec<OpenTest>,
	pub copy: bool,
	pub engines: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AppRuns {
	pub app: AppKind,
	pub runs: Vec<OpenResult>,
	pub error: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub version: Option<String>,
}

impl AppRuns {
	pub fn median(&self) -> Option<&OpenResult> {

		let mut V: Vec<&OpenResult> = self.runs.iter().collect();
		V.sort_by(|A, B| A.settled_ms.total_cmp(&B.settled_ms));
		V.get(V.len() / 2).copied()

	}
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OpenResults {
	pub test: OpenTest,
	pub apps: Vec<AppRuns>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Versus {
	pub ours_ms: Option<f64>,
	pub windows_ms: Option<f64>,
	pub bytes: u64,
	pub files: u64,
	#[serde(default)]
	pub ours_cpu_ms: Option<f64>,
	#[serde(default)]
	pub windows_cpu_ms: Option<f64>,
	#[serde(default)]
	pub ours_mb: Option<f64>,
	#[serde(default)]
	pub windows_mb: Option<f64>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Engines {
	pub copy_small: Option<Versus>,
	pub copy_big: Option<Versus>,
	pub unzip: Option<Versus>,
	#[serde(default)]
	pub recycle: Option<Versus>,
	#[serde(default)]
	pub delete: Option<Versus>,
	#[serde(default)]
	pub move_files: Option<Versus>,
	pub search_ms: Option<f64>,
	pub search_entries: u64,
	#[serde(default)]
	pub search_cpu_ms: Option<f64>,
	#[serde(default)]
	pub search_mb: Option<f64>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Results {
	pub when: i64,
	pub version: String,
	pub machine: Machine,
	pub open: Vec<OpenResults>,
	pub engines: Engines,
}

#[derive(Debug, Clone)]
pub enum Progress {
	Preparing(String, f32),
	Step { i: usize, n: usize, label: String },
}

pub fn bench_dir() -> PathBuf {
	std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("foldwick").join("bench")
}

pub fn foldwick_warm_app() -> App {

	let Exe = std::env::current_exe().map(|P| P.with_file_name("foldwick.exe")).unwrap_or_default();
	let Cfg = bench_dir().join("foldwick-warm");
	App {
		kind: AppKind::Foldwick,
		exe: Exe,
		env: vec![
			("FOLDWICK_INSTANCE".into(), format!("speedtest{}", std::process::id())),
			("FOLDWICK_CONFIG_DIR".into(), Cfg.to_string_lossy().into_owned()),
			("FOLDWICK_MUTE".into(), "1".into()),
		],
	}

}

pub fn is_warm_copy(app: &App) -> bool {
	app.kind == AppKind::Foldwick && app.env.iter().any(|(K, _)| K == "FOLDWICK_INSTANCE")
}

struct WarmCopy {
	pid: u32,
	exe: PathBuf,
}

impl Drop for WarmCopy {
	fn drop(&mut self) {
		if fw_win::bench::end_process(self.pid, &self.exe) {
			std::thread::sleep(Duration::from_millis(300));
		}
	}
}

pub fn foldwick_app() -> App {

	let Exe = std::env::current_exe().map(|P| P.with_file_name("foldwick.exe")).unwrap_or_default();
	let Cfg = bench_dir().join("foldwick-settings");
	App {
		kind: AppKind::Foldwick,
		exe: Exe,
		env: vec![
			("FOLDWICK_MULTI_INSTANCE".into(), "1".into()),
			("FOLDWICK_CONFIG_DIR".into(), Cfg.to_string_lossy().into_owned()),
			("FOLDWICK_MUTE".into(), "1".into()),
		],
	}

}

const EXTS: [&str; 10] = ["txt", "pdf", "docx", "zip", "mp3", "rs", "md", "json", "csv", "log"];

fn make_files(Dir: &Path, N: usize, Report: &dyn Fn(f32)) -> std::io::Result<()> {

	let Done = Dir.join(".fw-bench-done");
	if Done.exists() {
		return Ok(());
	}
	let _ = std::fs::remove_dir_all(Dir);
	std::fs::create_dir_all(Dir)?;
	let Body = vec![b'x'; 600];
	for I in 0..N {
		let Len = (I * 37) % 600;
		std::fs::write(Dir.join(format!("file {I:06}.{}", EXTS[I % EXTS.len()])), &Body[..Len])?;
		if I % 2000 == 0 {
			Report(I as f32 / N as f32);
		}
	}
	hide(&Done)?;
	Ok(())

}

fn hide(P: &Path) -> std::io::Result<()> {

	std::fs::write(P, b"")?;
	#[cfg(windows)]
	{
		use std::os::windows::ffi::OsStrExt;
		let W: Vec<u16> = P.as_os_str().encode_wide().chain([0]).collect();
		unsafe {
			let _ = windows::Win32::Storage::FileSystem::SetFileAttributesW(
				windows::core::PCWSTR(W.as_ptr()),
				windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN,
			);
		}
	}
	Ok(())

}

fn make_images(Dir: &Path, N: usize, Report: &dyn Fn(f32)) -> anyhow::Result<()> {

	let Done = Dir.join(".fw-bench-done");
	if Done.exists() {
		return Ok(());
	}
	let _ = std::fs::remove_dir_all(Dir);
	std::fs::create_dir_all(Dir)?;
	for I in 0..N {
		let (W, H) = (320u32, 240u32);
		let Hue = (I * 47 % 360) as f32;
		let Img = image::RgbImage::from_fn(W, H, |X, Y| {
			let T = (X + Y) as f32 / (W + H) as f32;
			let c = |O: f32| (((Hue + O) / 360.0 * std::f32::consts::TAU).sin() * 0.5 + 0.5) * 200.0 * (0.5 + T * 0.5) + 30.0;
			image::Rgb([c(0.0) as u8, c(120.0) as u8, c(240.0) as u8])
		});
		Img.save(Dir.join(format!("picture {I:04}.png")))?;
		if I % 50 == 0 {
			Report(I as f32 / N as f32);
		}
	}
	hide(&Done)?;
	Ok(())

}

fn make_copy_sources(Root: &Path, Report: &dyn Fn(f32)) -> std::io::Result<(PathBuf, PathBuf)> {

	let Small = Root.join("copy small");
	let Big = Root.join("copy big.bin");
	let Done = Root.join(".fw-bench-copy-done");
	if Done.exists() && Big.exists() {
		return Ok((Small, Big));
	}
	let _ = std::fs::remove_dir_all(&Small);
	for D in 0..100 {
		let Dir = Small.join(format!("folder {D:03}"));
		std::fs::create_dir_all(&Dir)?;
		for F in 0..100u32 {
			let Body: Vec<u8> = (0..4096u32).map(|I| ((I + F * 7 + D) % 251) as u8).collect();
			std::fs::write(Dir.join(format!("file {F:03}.dat")), Body)?;
		}
		Report(D as f32 / 200.0);
	}
	use std::io::Write;
	let Chunk: Vec<u8> = (0..(4u32 << 20)).map(|I| (I.wrapping_mul(2654435761) >> 24) as u8).collect();
	let mut F = std::io::BufWriter::new(std::fs::File::create(&Big)?);
	for K in 0..256 {
		F.write_all(&Chunk)?;
		if K % 16 == 0 {
			Report(0.5 + K as f32 / 512.0);
		}
	}
	F.flush()?;
	hide(&Done)?;
	Ok((Small, Big))

}

fn make_open_folder(Dir: &Path, T: OpenTest, Report: &dyn Fn(f32)) -> anyhow::Result<()> {

	match T {
		OpenTest::Start => std::fs::create_dir_all(Dir)?,
		OpenTest::Files1k => make_files(Dir, 1_000, Report)?,
		OpenTest::Files10k => make_files(Dir, 10_000, Report)?,
		OpenTest::Files100k => make_files(Dir, 100_000, Report)?,
		OpenTest::Images => make_images(Dir, 2_000, Report)?,
	}
	Ok(())

}

fn prepare_foldwick_settings() -> std::io::Result<()> {

	let Cfg = bench_dir().join("foldwick-settings");
	std::fs::create_dir_all(&Cfg)?;
	std::fs::write(
		Cfg.join("settings.toml"),
		"restore_session = false\nrun_in_background = false\nauto_update = false\nstar_asked = true\nstarts = 1\n",
	)?;
	let Warm = bench_dir().join("foldwick-warm");
	std::fs::create_dir_all(&Warm)?;
	std::fs::write(
		Warm.join("settings.toml"),
		"restore_session = false\nrun_in_background = true\nauto_update = false\nstar_asked = true\nstarts = 1\nsearch_index = false\nname_index = false\ndirectlook_enabled = false\ntips_off = true\n",
	)

}

pub fn delete_test_files() -> std::io::Result<()> {

	let D = bench_dir();
	if D.exists() { std::fs::remove_dir_all(D) } else { Ok(()) }

}

#[cfg(windows)]
fn free_space(P: &Path) -> u64 {

	use std::os::windows::ffi::OsStrExt;
	let W: Vec<u16> = P.as_os_str().encode_wide().chain([0]).collect();
	let mut Free = 0u64;
	unsafe {
		let _ = windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows::core::PCWSTR(W.as_ptr()), Some(&mut Free), None, None);
	}
	Free

}

#[cfg(not(windows))]
fn free_space(_p: &Path) -> u64 {
	0
}

fn median(mut V: Vec<f64>) -> Option<f64> {

	if V.is_empty() {
		return None;
	}
	V.sort_by(f64::total_cmp);
	let N = V.len();
	Some(if N % 2 == 0 { (V[N / 2 - 1] + V[N / 2]) / 2.0 } else { V[N / 2] })

}

fn our_copy(Sources: &[PathBuf], Dest: &Path) -> anyhow::Result<()> {

	let Tracker = Arc::new(fw_win::fileops::Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
	anyhow::ensure!(fw_win::fastcopy::transfer(fw_win::fileops::Transfer::Copy, Sources, Dest, Tracker)?, "the copy stopped");
	Ok(())

}

fn quiet_tracker() -> Arc<fw_win::fileops::Tracker> {
	Arc::new(fw_win::fileops::Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))))
}

fn bin_leftovers(Pairs: &[(PathBuf, PathBuf)]) -> Vec<PathBuf> {

	let mut Out = Vec::new();
	for (_, r) in Pairs {
		Out.push(r.clone());
		if let (Some(Dir), Some(Name)) = (r.parent(), r.file_name().and_then(|N| N.to_str())) {
			if let Some(Rest) = Name.strip_prefix("$R") {
				Out.push(Dir.join(format!("$I{Rest}")));
			}
		}
	}
	Out

}

fn our_recycle(Items: &[PathBuf]) -> anyhow::Result<Vec<PathBuf>> {

	let T = quiet_tracker();
	let Rest = fw_win::fastrecycle::recycle(Items, &T);
	let Left = bin_leftovers(&T.results.lock().unwrap());
	anyhow::ensure!(Rest.is_empty(), "our Recycle Bin left {} item(s) to Windows (not a fixed NTFS drive?)", Rest.len());
	Ok(Left)

}

fn our_delete(Items: &[PathBuf]) -> anyhow::Result<Vec<PathBuf>> {

	anyhow::ensure!(fw_win::fastdelete::delete_permanent(Items, quiet_tracker(), fw_win::fastdelete::threads_for(Items))?, "the delete stopped");
	Ok(Vec::new())

}

fn our_move(Items: &[PathBuf], Dest: &Path) -> anyhow::Result<Vec<PathBuf>> {

	anyhow::ensure!(fw_win::fastcopy::transfer(fw_win::fileops::Transfer::Move, Items, Dest, quiet_tracker())?, "the move stopped");
	Ok(Vec::new())

}

fn versus_prepared(
	Runs: usize,
	Scratch: &Path,
	Prepare: &dyn Fn(&Path) -> anyhow::Result<Vec<PathBuf>>,
	Ours: &dyn Fn(&[PathBuf], &Path) -> anyhow::Result<Vec<PathBuf>>,
	Windows: &dyn Fn(&[PathBuf], &Path) -> anyhow::Result<Vec<PathBuf>>,
	Cancel: &AtomicBool,
) -> Versus {

	let (mut A, mut B) = (Vec::new(), Vec::new());
	let (mut Ac, mut Bc, mut Am, mut Bm) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
	for r in 0..Runs {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		for (Which, F) in [(0, Ours), (1, Windows)] {
			let Dir = Scratch.join(format!("run {r} {Which}"));
			let _ = std::fs::remove_dir_all(&Dir);
			let Items = match std::fs::create_dir_all(&Dir).map_err(anyhow::Error::from).and_then(|_| Prepare(&Dir)) {
				Ok(Items) => Items,
				Err(E) => {
					log::warn!("bench: preparing a run failed: {E:#}");
					continue;
				}
			};
			match fw_win::bench::measure_in_process(|| F(&Items, &Dir)) {
				(Ok(Left), Cost) => {
					[&mut A, &mut B][Which].push(Cost.ms);
					[&mut Ac, &mut Bc][Which].push(Cost.cpu_ms);
					[&mut Am, &mut Bm][Which].push(Cost.extra_mb);
					for P in Left {
						let _ = if P.is_dir() { std::fs::remove_dir_all(&P) } else { std::fs::remove_file(&P) };
					}
				}
				(Err(E), _) => log::warn!("bench: {} failed: {E:#}", if Which == 0 { "ours" } else { "windows" }),
			}
			let _ = std::fs::remove_dir_all(&Dir);
		}
		if A.iter().chain(&B).any(|&Ms| Ms > 8000.0) {
			break;
		}
	}
	Versus { ours_ms: median(A), windows_ms: median(B), ours_cpu_ms: median(Ac), windows_cpu_ms: median(Bc), ours_mb: median(Am), windows_mb: median(Bm), ..Default::default() }

}

fn versus(Runs: usize, Scratch: &Path, Ours: &dyn Fn(&Path) -> anyhow::Result<()>, Windows: &dyn Fn(&Path) -> anyhow::Result<()>, Cancel: &AtomicBool) -> Versus {

	let (mut A, mut B) = (Vec::new(), Vec::new());
	let (mut Ac, mut Bc, mut Am, mut Bm) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
	for r in 0..Runs {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		for (Which, F) in [(0, Ours), (1, Windows)] {
			let Dest = Scratch.join(format!("run {r} {Which}"));
			let _ = std::fs::remove_dir_all(&Dest);
			if std::fs::create_dir_all(&Dest).is_err() {
				continue;
			}
			match fw_win::bench::measure_in_process(|| F(&Dest)) {
				(Ok(()), Cost) => {
					[&mut A, &mut B][Which].push(Cost.ms);
					[&mut Ac, &mut Bc][Which].push(Cost.cpu_ms);
					[&mut Am, &mut Bm][Which].push(Cost.extra_mb);
				}
				(Err(E), _) => log::warn!("bench: {} failed: {E:#}", if Which == 0 { "ours" } else { "windows" }),
			}
			let _ = std::fs::remove_dir_all(&Dest);
		}
		if A.iter().chain(&B).any(|&Ms| Ms > 8000.0) {
			break;
		}
	}
	Versus { ours_ms: median(A), windows_ms: median(B), ours_cpu_ms: median(Ac), windows_cpu_ms: median(Bc), ours_mb: median(Am), windows_mb: median(Bm), ..Default::default() }

}

struct FilesSession {
	path: PathBuf,
	saved: Vec<(&'static str, Option<serde_json::Value>)>,
}

const FILES_SESSION_KEYS: [&str; 3] = ["ContinueLastSessionOnStartUp", "LastSessionTabList", "LastSessionSelectedTabIndex"];

impl FilesSession {
	fn settings_path() -> Option<PathBuf> {

		let Base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Packages");
		std::fs::read_dir(&Base)
			.ok()?
			.flatten()
			.map(|E| E.path())
			.filter(|P| P.file_name().and_then(|N| N.to_str()).is_some_and(|N| N.starts_with("Files")))
			.map(|P| P.join("LocalState").join("settings").join("user_settings.json"))
			.find(|P| P.is_file())

	}

	fn read(path: &Path) -> Option<serde_json::Map<String, serde_json::Value>> {

		let Text = std::fs::read_to_string(path).ok()?;
		match serde_json::from_str(Text.trim_start_matches('\u{feff}')).ok()? {
			serde_json::Value::Object(M) => Some(M),
			_ => None,
		}

	}

	fn write(path: &Path, M: &serde_json::Map<String, serde_json::Value>) -> std::io::Result<()> {

		let Text = serde_json::to_string_pretty(M).map_err(std::io::Error::other)?.replace('\n', "\r\n");
		let Tmp = path.with_extension("json.fw-bench");
		std::fs::write(&Tmp, Text)?;
		std::fs::rename(&Tmp, path)

	}

	fn begin() -> Option<Self> {

		let path = Self::settings_path()?;
		let mut M = Self::read(&path)?;
		let Saved = FILES_SESSION_KEYS.iter().map(|&K| (K, M.get(K).cloned())).collect();
		M.insert("ContinueLastSessionOnStartUp".into(), serde_json::Value::Bool(false));
		if let Err(E) = Self::write(&path, &M) {
			log::warn!("bench: Files settings not changed: {E}");
			return None;
		}
		log::info!("bench: Files starts without its last session during the test");
		Some(Self { path, saved: Saved })

	}

	fn restore(path: &Path, Saved: &[(&'static str, Option<serde_json::Value>)]) -> bool {

		let Some(mut M) = Self::read(path) else { return false };
		if Saved.iter().all(|(K, V)| M.get(*K) == V.as_ref()) {
			return true;
		}
		for (K, V) in Saved {
			match V {
				Some(V) => M.insert((*K).into(), V.clone()),
				None => M.remove(*K),
			};
		}
		Self::write(path, &M).is_ok()

	}
}

impl Drop for FilesSession {
	fn drop(&mut self) {

		if !Self::restore(&self.path, &self.saved) {
			log::warn!("bench: Files settings could not be put back");
		}
		let (path, Saved) = (self.path.clone(), std::mem::take(&mut self.saved));
		std::thread::spawn(move || {
			for _ in 0..3 {
				std::thread::sleep(Duration::from_secs(5));
				Self::restore(&path, &Saved);
			}
		});

	}
}

pub fn run(Plan: &Plan, Progress: &dyn Fn(Progress), Cancel: &AtomicBool) -> anyhow::Result<Results> {

	let _files_session = if Plan.apps.iter().any(|A| A.kind == AppKind::Files) { FilesSession::begin() } else { None };
	let Root = bench_dir();
	std::fs::create_dir_all(&Root)?;
	prepare_foldwick_settings()?;
	let Machine = fw_win::bench::machine(&Root);

	for T in &Plan.open {
		let Dir = Root.join(T.folder());
		let Label = T.folder().to_string();
		let Report = |F: f32| Progress(Progress::Preparing(Label.clone(), F));
		make_open_folder(&Dir, *T, &Report)?;
		if Cancel.load(Ordering::Relaxed) {
			anyhow::bail!("cancelled");
		}
	}
	let CopyOk = Plan.copy && free_space(&Root) > 4 << 30;
	let CopySrc = if CopyOk || Plan.engines {
		Some(make_copy_sources(&Root, &|F| Progress(Progress::Preparing("copy".into(), F)))?)
	} else {
		None
	};

	let NOpen = Plan.open.len() * Plan.apps.len() * (RUNS + 1);
	let N = NOpen + if CopyOk { 2 } else { 0 } + if Plan.engines { 5 } else { 0 };
	let mut I = 0usize;
	let mut Step = |Label: String| {
		I += 1;
		Progress(Progress::Step { i: I, n: N, label: Label });
	};

	let mut Open = Vec::new();
	let mut Warm: Option<WarmCopy> = None;
	for &T in &Plan.open {
		let Dir = Root.join(T.folder());
		let mut PerApp: Vec<AppRuns> = Plan.apps.iter().map(|A| AppRuns { app: A.kind, runs: Vec::new(), error: None, version: app_version(A) }).collect();
		for r in 0..=RUNS {
			for (K, app) in Plan.apps.iter().enumerate() {
				if Cancel.load(Ordering::Relaxed) {
					anyhow::bail!("cancelled");
				}
				Step(format!("{} · {}", app.kind.name(), T.folder()));
				if PerApp[K].error.is_some() {
					continue;
				}
				if !app.kind.opens_a_folder() && T != OpenTest::Start {
					PerApp[K].error = Some("opens no folder given on the command line".into());
					continue;
				}
				match fw_win::bench::measure_open(app, &Dir, OPEN_TIMEOUT, Cancel) {
					Ok(Res) => {
						if is_warm_copy(app) && Warm.as_ref().is_none_or(|W| W.pid != Res.pid) {
							Warm = Some(WarmCopy { pid: Res.pid, exe: app.exe.clone() });
						}
						if r > 0 {
							PerApp[K].runs.push(Res);
						}
					}
					Err(E) => {
						log::warn!("bench: {} on {}: {E:#}", app.kind.name(), T.folder());
						PerApp[K].error = Some(format!("{E:#}"));
					}
				}
				std::thread::sleep(Duration::from_millis(400));
			}
		}
		Open.push(OpenResults { test: T, apps: PerApp });
	}
	drop(Warm);
	if !Plan.open.is_empty() {
		let Left = fw_win::bench::close_test_windows();
		if Left > 0 {
			log::info!("bench: closed {Left} test window(s) left open");
		}
	}

	let mut Engines = Engines::default();
	let Scratch = Root.join("scratch");
	let _ = std::fs::remove_dir_all(&Scratch);
	std::fs::create_dir_all(&Scratch)?;
	if let (true, Some((Small, Big))) = (CopyOk, &CopySrc) {
		Step("copy: 10 000 small files".into());
		let s = [Small.clone()];
		let mut V = versus(2, &Scratch, &|D| our_copy(&s, D), &|D| fw_win::bench::shell_copy_quiet(&s, D), Cancel);
		V.files = 10_000;
		V.bytes = 10_000 * 4096;
		Engines.copy_small = Some(V);
		Step("copy: one 1 GB file".into());
		let B = [Big.clone()];
		let mut V = versus(2, &Scratch, &|D| our_copy(&B, D), &|D| fw_win::bench::shell_copy_quiet(&B, D), Cancel);
		V.files = 1;
		V.bytes = 1 << 30;
		Engines.copy_big = Some(V);
	}
	if Plan.engines && !Cancel.load(Ordering::Relaxed) {
		Step("ZIP".into());
		let Src = Root.join(OpenTest::Files10k.folder());
		let Zip = Root.join("fw-bench 10000.zip");
		if !Zip.exists() && Src.exists() {
			let _ = fw_archive::compress(&[Src.clone()], &Zip, fw_archive::Format::Zip, 5, &mut |_| {}, &|| false);
		}
		if Zip.exists() {
			let Inner = Zip.join(OpenTest::Files10k.folder());
			let mut V = versus(
				2,
				&Scratch,
				&|D| fw_archive::extract(&Zip, D, &mut |_| {}, &|| false).map(|_| ()).map_err(|E| anyhow::anyhow!("{E}")),
				&|D| fw_win::bench::shell_copy_quiet(std::slice::from_ref(&Inner), D),
				Cancel,
			);
			V.files = 10_000;
			Engines.unzip = Some(V);
		}
		Step("search".into());
		let Q = fw_win::search::SearchQuery { root: Root.clone(), pattern: "file 0999".into(), include_hidden: false, max_results: 50_000 };
		if let (Ok(s), Cost) = fw_win::bench::measure_in_process(|| fw_win::search::search(&Q, &|| false, &mut |_| {})) {
			Engines.search_ms = Some(Cost.ms);
			Engines.search_cpu_ms = Some(Cost.cpu_ms);
			Engines.search_mb = Some(Cost.extra_mb);
			Engines.search_entries = s.entries_scanned as u64;
		}
	}
	if let (true, false, Some((Small, _))) = (Plan.engines, Cancel.load(Ordering::Relaxed), &CopySrc) {
		let Folder = |D: &Path| -> anyhow::Result<Vec<PathBuf>> {
			our_copy(std::slice::from_ref(Small), D)?;
			Ok(vec![D.join(Small.file_name().unwrap_or_default())])
		};
		Step("Recycle Bin: a folder of 10 000 files".into());
		let mut V = versus_prepared(2, &Scratch, &Folder, &|Items, _| our_recycle(Items), &|Items, _| {
			fw_win::bench::shell_delete_quiet(Items, true).map(|Pairs| bin_leftovers(&Pairs))
		}, Cancel);
		V.files = 10_000;
		Engines.recycle = Some(V);
		Step("delete for good: a folder of 10 000 files".into());
		let mut V = versus_prepared(2, &Scratch, &Folder, &|Items, _| our_delete(Items), &|Items, _| {
			fw_win::bench::shell_delete_quiet(Items, false).map(|_| Vec::new())
		}, Cancel);
		V.files = 10_000;
		Engines.delete = Some(V);
		Step("move: 10 000 files on the same drive".into());
		let Files = |D: &Path| -> anyhow::Result<Vec<PathBuf>> {
			let From = D.join("from");
			std::fs::create_dir_all(&From)?;
			let mut V = Vec::with_capacity(10_000);
			for I in 0..10_000u32 {
				let F = From.join(format!("file {I:05}.txt"));
				std::fs::File::create(&F)?;
				V.push(F);
			}
			std::fs::create_dir_all(D.join("to"))?;
			Ok(V)
		};
		let mut V = versus_prepared(2, &Scratch, &Files, &|Items, D| our_move(Items, &D.join("to")), &|Items, D| {
			fw_win::bench::shell_move_quiet(Items, &D.join("to")).map(|_| Vec::new())
		}, Cancel);
		V.files = 10_000;
		Engines.move_files = Some(V);
	}
	let _ = std::fs::remove_dir_all(&Scratch);

	let When = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as i64);
	let r = Results { when: When, version: crate::installer::version(), machine: Machine, open: Open, engines: Engines };
	let _ = std::fs::write(Root.join("results.json"), serde_json::to_vec_pretty(&r).unwrap_or_default());
	if let Ok(Rd) = std::fs::read_dir(&Root) {
		for E in Rd.flatten().filter(|E| E.file_name() != "results.json") {
			let P = E.path();
			let _ = if P.is_dir() { std::fs::remove_dir_all(&P) } else { std::fs::remove_file(&P) };
		}
	}
	Ok(r)

}

fn app_version(app: &App) -> Option<String> {
	match app.kind {
		AppKind::Foldwick => Some(crate::installer::version()),
		AppKind::Explorer => None,
		_ => fw_win::bench::exe_version(&app.exe),
	}
}

pub fn last_results() -> Option<Results> {
	serde_json::from_slice(&std::fs::read(bench_dir().join("results.json")).ok()?).ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn bin_leftovers_are_the_r_entry_and_its_i_record() {

		use std::path::PathBuf;
		let Bin = PathBuf::from(r"C:\$Recycle.Bin\S-1-5-21-1");
		let Pairs = vec![(PathBuf::from(r"C:\x\copy small"), Bin.join("$RAB12CD"))];
		assert_eq!(super::bin_leftovers(&Pairs), vec![Bin.join("$RAB12CD"), Bin.join("$IAB12CD")]);
		assert!(super::bin_leftovers(&[]).is_empty());

	}

	#[test]
	fn engine_comparison_reports_cpu_and_memory() {

		if fw_win::engine_guard::not_run_without_shell("engine_comparison_reports_cpu_and_memory") {
			return;
		}
		let Root = std::env::temp_dir().join(format!("fw-bench-cost-{}", std::process::id()));
		let Src = Root.join("src");
		std::fs::create_dir_all(&Src).unwrap();
		for I in 0..300 {
			std::fs::write(Src.join(format!("f{I}.bin")), vec![7u8; 8192]).unwrap();
		}
		let Scratch = Root.join("scratch");
		std::fs::create_dir_all(&Scratch).unwrap();
		let s = [Src.clone()];
		let V = versus(1, &Scratch, &|D| our_copy(&s, D), &|D| fw_win::bench::shell_copy_quiet(&s, D), &AtomicBool::new(false));
		assert!(V.ours_ms.is_some() && V.windows_ms.is_some(), "{V:?}");
		assert!(V.ours_cpu_ms.is_some_and(|c| c >= 0.0) && V.windows_cpu_ms.is_some_and(|c| c > 0.0), "{V:?}");
		assert!(V.ours_mb.is_some_and(|m| m >= 0.0) && V.windows_mb.is_some_and(|m| m >= 0.0), "{V:?}");
		eprintln!("{V:?}");
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn files_session_is_put_back() {

		let Dir = std::env::temp_dir().join(format!("fw-files-session-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join("user_settings.json");
		std::fs::write(&path, "{\r\n  \"ShowShelfPane\": false,\r\n  \"ContinueLastSessionOnStartUp\": true,\r\n  \"LastSessionTabList\": [\r\n    \"C:\\\\Users\"\r\n  ]\r\n}").unwrap();
		let mut M = FilesSession::read(&path).unwrap();
		let Saved: Vec<_> = FILES_SESSION_KEYS.iter().map(|&K| (K, M.get(K).cloned())).collect();
		M.insert("ContinueLastSessionOnStartUp".into(), false.into());
		M.insert("LastSessionTabList".into(), serde_json::json!(["C:\\fw-bench 1000"]));
		M.insert("LastSessionSelectedTabIndex".into(), 0.into());
		M.insert("ShowShelfPane".into(), true.into());
		FilesSession::write(&path, &M).unwrap();
		assert!(FilesSession::restore(&path, &Saved));
		let Back = FilesSession::read(&path).unwrap();
		assert_eq!(Back["ContinueLastSessionOnStartUp"], true);
		assert_eq!(Back["LastSessionTabList"], serde_json::json!(["C:\\Users"]));
		assert!(!Back.contains_key("LastSessionSelectedTabIndex"));
		assert_eq!(Back["ShowShelfPane"], true);
		assert!(std::fs::read_to_string(&path).unwrap().contains("\r\n  \"ShowShelfPane\""));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn older_results_still_load() {

		let Old = r#"{"ours_ms":1.0,"windows_ms":2.0,"bytes":0,"files":0}"#;
		let V: Versus = serde_json::from_str(Old).unwrap();
		assert_eq!(V.ours_cpu_ms, None);

	}
}

#[cfg(test)]
mod files_live {
	#[test]
	#[ignore]
	fn files_session_survives_a_real_test() {

		let Some(Files) = fw_win::bench::detect().into_iter().find(|A| A.kind == fw_win::bench::AppKind::Files) else { return };
		let path = super::FilesSession::settings_path().unwrap();
		let Before = super::FilesSession::read(&path).unwrap();
		let Plan = super::Plan { apps: vec![Files], open: vec![super::OpenTest::Files1k], copy: false, engines: false };
		let r = super::run(&Plan, &|_| {}, &std::sync::atomic::AtomicBool::new(false)).unwrap();
		eprintln!("{:?}", r.open[0].apps[0].median().map(|m| (m.settled_ms, m.shared)));
		std::thread::sleep(std::time::Duration::from_secs(17));
		let After = super::FilesSession::read(&path).unwrap();
		for K in super::FILES_SESSION_KEYS {
			assert_eq!(Before.get(K), After.get(K), "{K}");
		}

	}
}

#[cfg(test)]
mod live_100k {
	#[test]
	#[ignore]
	fn open_100k() {

		use fw_win::bench::{App, AppKind};
		let Fresh = super::foldwick_app();
		let Others = std::process::Command::new("tasklist").args(["/FI", "IMAGENAME eq foldwick.exe", "/NH"]).output().map(|O| String::from_utf8_lossy(&O.stdout).contains("foldwick.exe")).unwrap_or(true);
		assert!(!Others, "a foldwick is running: the warm runs would go to it");
		let Cfg = super::bench_dir().join("foldwick-warm");
		std::fs::create_dir_all(&Cfg).unwrap();
		std::fs::write(Cfg.join("settings.toml"), "restore_session = false
run_in_background = true
auto_update = false
star_asked = true
starts = 1
search_index = false
name_index = false
directlook_enabled = false
").unwrap();
		let Warm = App {
			kind: AppKind::Foldwick,
			exe: Fresh.exe.clone(),
			env: vec![("FOLDWICK_CONFIG_DIR".into(), Cfg.to_string_lossy().into_owned()), ("FOLDWICK_MUTE".into(), "1".into())],
		};
		let mut Apps = vec![Fresh, Warm];
		Apps.extend(fw_win::bench::detect().into_iter().filter(|A| matches!(A.kind, AppKind::Explorer | AppKind::Files)));
		let Names = ["foldwick, from scratch", "foldwick, already running", "File Explorer", "Files"];
		let Plan = super::Plan { apps: Apps, open: vec![super::OpenTest::Files100k], copy: false, engines: false };
		let r = super::run(&Plan, &|_| {}, &std::sync::atomic::AtomicBool::new(false)).unwrap();
		for (Name, A) in Names.iter().zip(&r.open[0].apps) {
			let Runs: Vec<String> = A.runs.iter().map(|X| format!("{:.0}{}{}", X.settled_ms, if X.shared { "*" } else { "" }, if X.timed_out { "!" } else { "" })).collect();
			eprintln!("{Name}: median {:?} ms; window {:?} ms; runs [{}] {:?}", A.median().map(|m| m.settled_ms.round()), A.median().map(|m| m.window_ms.round()), Runs.join(", "), A.error);
		}

	}
}

#[cfg(test)]
mod live_arke {
	#[test]
	#[ignore]
	fn against_arke() {

		use fw_win::bench::{App, AppKind, measure_open};
		use std::path::PathBuf;
		use std::time::Duration;
		let Cancel = std::sync::atomic::AtomicBool::new(false);
		let mut Ours = super::foldwick_app();
		if let Some(Exe) = std::env::var_os("FW_BENCH_FOLDWICK") {
			Ours.exe = PathBuf::from(Exe);
		}
		let ArkeExe = std::env::var_os("FW_BENCH_ARKE")
			.map(PathBuf::from)
			.or_else(|| fw_win::bench::detect().into_iter().find(|A| A.kind == AppKind::Arke).map(|A| A.exe))
			.expect("no Arke: set FW_BENCH_ARKE");
		let Arke = App { kind: AppKind::Arke, exe: ArkeExe.clone(), env: Vec::new() };
		let Explorer = fw_win::bench::detect().into_iter().find(|A| A.kind == AppKind::Explorer).unwrap();
		super::prepare_foldwick_settings().unwrap();
		let Cfg = super::bench_dir().join("foldwick-warm");
		std::fs::create_dir_all(&Cfg).unwrap();
		std::fs::write(Cfg.join("settings.toml"), "restore_session = false
run_in_background = true
auto_update = false
star_asked = true
starts = 1
search_index = false
name_index = false
directlook_enabled = false
").unwrap();
		let Warm = App {
			kind: AppKind::Foldwick,
			exe: Ours.exe.clone(),
			env: vec![("FOLDWICK_CONFIG_DIR".into(), Cfg.to_string_lossy().into_owned()), ("FOLDWICK_MUTE".into(), "1".into())],
		};
		let EndAll = |Exe: &std::path::Path| {
			let Image = Exe.to_string_lossy().replace('/', "\\").to_lowercase();
			let List = std::process::Command::new("powershell")
				.args(["-NoProfile", "-Command", "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId)|$($_.ExecutablePath)\" }"])
				.output()
				.map(|O| String::from_utf8_lossy(&O.stdout).into_owned())
				.unwrap_or_default();
			for Line in List.lines() {
				if let Some((Pid, path)) = Line.trim().split_once('|')
					&& path.replace('/', "\\").to_lowercase() == Image
				{
					let _ = std::process::Command::new("taskkill").args(["/PID", Pid, "/F"]).output();
				}
			}
			std::thread::sleep(Duration::from_millis(500));
		};
		let Folders = [super::OpenTest::Start, super::OpenTest::Files1k, super::OpenTest::Files10k, super::OpenTest::Files100k, super::OpenTest::Images];
		let EndArke = || EndAll(&ArkeExe);
		let Names = ["foldwick, from scratch", "foldwick, already running", "File Explorer", "Arke, from scratch", "Arke, already running"];
		for T in Folders {
			let Dir = super::bench_dir().join(T.folder());
			if !Dir.is_dir() {
				super::make_open_folder(&Dir, T, &|_| {}).unwrap();
			}
			let mut Runs: Vec<Vec<fw_win::bench::OpenResult>> = vec![Vec::new(); Names.len()];
			for Round in 0..=super::RUNS {
				for (K, app) in [&Ours, &Warm, &Explorer, &Arke, &Arke].into_iter().enumerate() {
					if K == 3 {
						EndArke();
					}
					match measure_open(app, &Dir, super::OPEN_TIMEOUT, &Cancel) {
						Ok(r) if Round > 0 => Runs[K].push(r),
						Ok(_) => {}
						Err(E) => eprintln!("{}: {E:#}", Names[K]),
					}
				}
			}
			eprintln!("\n{}", T.folder());
			for (Name, Rs) in Names.iter().zip(&Runs) {
				let mut Ms: Vec<f64> = Rs.iter().map(|r| r.settled_ms).collect();
				Ms.sort_by(f64::total_cmp);
				let Mid = Rs.iter().min_by(|A, B| (A.settled_ms - Ms[Ms.len() / 2]).abs().total_cmp(&(B.settled_ms - Ms[Ms.len() / 2]).abs()));
				let Shown: Vec<String> = Rs.iter().map(|r| format!("{:.0}{}{}", r.settled_ms, if r.shared { "*" } else { "" }, if r.timed_out { "!" } else { "" })).collect();
				eprintln!(
					"  {Name}: median {:?} ms, memory {:?} MB; runs [{}] in {:?}",
					Mid.map(|m| m.settled_ms.round()),
					Mid.map(|m| (m.private_ws as f64 / 1048576.0).round()),
					Shown.join(", "),
					Mid.map(|m| m.process.clone())
				);
			}
		}
		EndArke();
		EndAll(&Ours.exe);

	}
}

#[cfg(all(test, windows))]
mod live_all {
	#[test]
	#[ignore]
	fn against_everyone() {

		use fw_win::bench::{App, AppKind, OpenResult, measure_open};
		use std::path::{Path, PathBuf};
		use std::time::Duration;
		let Cancel = std::sync::atomic::AtomicBool::new(false);
		let mut Ours = super::foldwick_app();
		if let Some(Exe) = std::env::var_os("FW_BENCH_FOLDWICK") {
			Ours.exe = PathBuf::from(Exe);
		}
		super::prepare_foldwick_settings().unwrap();
		let Cfg = super::bench_dir().join("foldwick-warm");
		std::fs::create_dir_all(&Cfg).unwrap();
		std::fs::write(
			Cfg.join("settings.toml"),
			"restore_session = false\nrun_in_background = true\nauto_update = false\nstar_asked = true\nstarts = 1\nsearch_index = false\nname_index = false\ndirectlook_enabled = false\n",
		)
		.unwrap();
		let Warm = App {
			kind: AppKind::Foldwick,
			exe: Ours.exe.clone(),
			env: vec![("FOLDWICK_CONFIG_DIR".into(), Cfg.to_string_lossy().into_owned()), ("FOLDWICK_MUTE".into(), "1".into())],
		};
		let mut Found = fw_win::bench::detect();
		if let Some(Exe) = std::env::var_os("FW_BENCH_ARKE").map(PathBuf::from)
			&& !Found.iter().any(|A| A.kind == AppKind::Arke)
		{
			Found.push(App { kind: AppKind::Arke, exe: Exe, env: Vec::new() });
		}
		let Get = |K: AppKind| Found.iter().find(|A| A.kind == K).cloned();

		let EndAll = |Exe: &Path| {
			let Image = Exe.to_string_lossy().replace('/', "\\").to_lowercase();
			let List = std::process::Command::new("powershell")
				.args(["-NoProfile", "-Command", "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId)|$($_.ExecutablePath)\" }"])
				.output()
				.map(|O| String::from_utf8_lossy(&O.stdout).into_owned())
				.unwrap_or_default();
			for Line in List.lines() {
				if let Some((Pid, path)) = Line.trim().split_once('|')
					&& path.replace('/', "\\").to_lowercase() == Image
				{
					let _ = std::process::Command::new("taskkill").args(["/PID", Pid, "/F"]).output();
				}
			}
			std::thread::sleep(Duration::from_millis(700));
		};

		let mut Entries: Vec<(&str, App, bool, bool)> = vec![("foldwick, from scratch", Ours.clone(), false, false), ("foldwick, already running", Warm.clone(), false, false)];
		if let Some(A) = Get(AppKind::Explorer) {
			Entries.push(("File Explorer", A, false, false));
		}
		if let Some(A) = Get(AppKind::Files) {
			Entries.push(("Files, already running", A, false, false));
		}
		if let Some(A) = Get(AppKind::FilePilot) {
			Entries.push(("File Pilot, from scratch", A, true, false));
		}
		for (K, Cold, Running) in [
			(AppKind::Arke, "Arke, from scratch", Some("Arke, already running")),
			(AppKind::ExplorerPlusPlus, "Explorer++, from scratch", None),
			(AppKind::DoubleCommander, "Double Commander, from scratch", None),
			(AppKind::Sigma, "Sigma, from scratch", Some("Sigma, already running")),
		] {
			if let Some(A) = Get(K) {
				let StartOnly = !K.opens_a_folder();
				Entries.push((Cold, A.clone(), true, StartOnly));
				if let Some(Name) = Running {
					Entries.push((Name, A, false, StartOnly));
				}
			}
		}
		eprintln!("apps: {}", Entries.iter().map(|E| E.0).collect::<Vec<_>>().join(", "));
		let _files = if Entries.iter().any(|E| E.1.kind == AppKind::Files) { super::FilesSession::begin() } else { None };

		let mut Out = serde_json::Map::new();
		for T in super::OpenTest::ALL {
			let Dir = super::bench_dir().join(T.folder());
			if !Dir.is_dir() {
				super::make_open_folder(&Dir, T, &|_| {}).unwrap();
			}
			let mut Runs: Vec<Vec<OpenResult>> = vec![Vec::new(); Entries.len()];
			let mut Errors: Vec<Option<String>> = vec![None; Entries.len()];
			for Round in 0..=super::RUNS {
				for (K, (Name, app, Cold, StartOnly)) in Entries.iter().enumerate() {
					if *StartOnly && T != super::OpenTest::Start {
						continue;
					}
					if *Cold {
						EndAll(&app.exe);
					}
					match measure_open(app, &Dir, super::OPEN_TIMEOUT, &Cancel) {
						Ok(r) if Round > 0 => Runs[K].push(r),
						Ok(_) => {}
						Err(E) => {
							eprintln!("{Name}: {E:#}");
							Errors[K] = Some(format!("{E:#}"));
						}
					}
				}
			}
			eprintln!("\n== {}", T.folder());
			let mut Row = serde_json::Map::new();
			for (K, (Name, ..)) in Entries.iter().enumerate() {
				let mut Ms: Vec<f64> = Runs[K].iter().map(|r| r.settled_ms).collect();
				Ms.sort_by(f64::total_cmp);
				let Some(&Mid) = Ms.get(Ms.len() / 2) else {
					if let Some(E) = &Errors[K] {
						eprintln!("  {Name:32} -  ({E})");
					}
					continue;
				};
				let M = Runs[K].iter().min_by(|A, B| (A.settled_ms - Mid).abs().total_cmp(&(B.settled_ms - Mid).abs())).unwrap();
				eprintln!(
					"  {Name:32} {:>7.0} ms  window {:>6.0} ms  cpu {:>6.0} ms  memory {:>4} MB  processes {}  runs {:?}{}",
					M.settled_ms,
					M.window_ms,
					M.cpu_ms,
					M.private_ws >> 20,
					M.processes,
					Ms.iter().map(|v| v.round()).collect::<Vec<_>>(),
					if Runs[K].iter().any(|r| r.timed_out) { "  (timed out)" } else { "" }
				);
				Row.insert(Name.to_string(), serde_json::json!({ "ms": M.settled_ms, "window_ms": M.window_ms, "cpu_ms": M.cpu_ms, "memory_mb": M.private_ws >> 20, "processes": M.processes, "runs": Ms, "shared": M.shared }));
			}
			Out.insert(T.folder().to_string(), serde_json::Value::Object(Row));
		}
		let Left = fw_win::bench::close_test_windows();
		if Left > 0 {
			eprintln!("closed {Left} test window(s) left open");
		}
		for (_, app, ..) in &Entries {
			if app.kind != AppKind::Explorer && app.kind != AppKind::Files {
				EndAll(&app.exe);
			}
		}

		let Last = super::bench_dir().join("results.json");
		let Kept = std::fs::read(&Last).ok();
		let Plan = super::Plan { apps: vec![Ours], open: Vec::new(), copy: true, engines: true };
		let r = super::run(&Plan, &|_| {}, &Cancel).unwrap();
		match Kept {
			Some(B) => {
				let _ = std::fs::write(&Last, B);
			}
			None => {
				let _ = std::fs::remove_file(&Last);
			}
		}
		eprintln!("\nengines: {}", serde_json::to_string(&r.engines).unwrap_or_default());
		Out.insert("engines".into(), serde_json::to_value(&r.engines).unwrap_or_default());
		Out.insert("machine".into(), serde_json::to_value(&r.machine).unwrap_or_default());
		let path = std::env::temp_dir().join("fw-bench-everyone.json");
		std::fs::write(&path, serde_json::to_vec_pretty(&serde_json::Value::Object(Out)).unwrap()).unwrap();
		eprintln!("written: {}", path.display());

	}
}
