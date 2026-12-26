use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, unbounded};
use fw_win::thumbs::{Kind, Request, Response, ThumbPool};

static KEY: AtomicU64 = AtomicU64::new(1);
static ANSWERED: AtomicBool = AtomicBool::new(false);

fn urgent_on() -> bool {
	std::env::var_os("FW_URGENT").is_some()
}

fn req(path: &Path, Size: u32, Pane: bool) -> Request {

	let Key = KEY.fetch_add(1, Ordering::Relaxed);
	let mut R = Request::new(Key, path.to_path_buf(), Size, Kind::Thumbnail);
	if Pane && urgent_on() {
		R.urgent = true;
	}
	R

}

struct Done {
	key: u64,
	at: Instant,
	dropped: bool,
	ok: bool,
	waited: Duration,
	took: Duration,
}

struct Harness {
	pool: ThumbPool,
	rx: Receiver<Done>,
}

impl Harness {
	fn new() -> Self {

		let (Tx, Rx) = unbounded();
		let Workers = std::thread::available_parallelism().map(|n| (n.get() / 4).clamp(2, 4)).unwrap_or(2);
		let Pool = ThumbPool::new(Workers, move |R: Response| {
			let _ = Tx.send(Done { key: R.key, at: Instant::now(), dropped: R.dropped, ok: R.image.is_some(), waited: R.waited, took: R.took });
		});
		Self { pool: Pool, rx: Rx }

	}

	fn ask_wait(&self, R: Request, Others: &mut Vec<Done>) -> (Duration, Done) {

		let Key = R.key;
		let T0 = Instant::now();
		self.pool.request(R);
		if std::env::var_os("FW_STACKS").is_some() {
			std::thread::spawn(move || {
				std::thread::sleep(Duration::from_millis(1500));
				if !ANSWERED.load(Ordering::SeqCst) {
					dump_waiting_threads("a pane picture has been waited for 1.5 s");
				}
			});
			ANSWERED.store(false, Ordering::SeqCst);
		}
		loop {
			let Ok(D) = self.rx.recv_timeout(Duration::from_secs(30)) else {
				let At = Instant::now();
				return (At - T0, Done { key: Key, at: At, dropped: false, ok: false, waited: At - T0, took: Duration::ZERO });
			};
			if D.key == Key {
				ANSWERED.store(true, Ordering::SeqCst);
				return (D.at - T0, D);
			}
			Others.push(D);
		}

	}

	fn drain(&self, n: usize, Others: &mut Vec<Done>) {
		while Others.len() < n {
			match self.rx.recv_timeout(Duration::from_secs(120)) {
				Ok(D) => Others.push(D),
				Err(_) => break,
			}
		}
	}
}

fn ms(D: Duration) -> f64 {
	D.as_secs_f64() * 1000.0
}

fn make_jpeg(path: &Path, W: u32, H: u32, Phase: u32) {

	use image::codecs::jpeg::JpegEncoder;
	let Img = image::RgbImage::from_fn(W, H, |X, Y| {
		let (Fx, Fy) = (X as f32 / W as f32, Y as f32 / H as f32);
		let Hash = (X.wrapping_mul(73856093) ^ Y.wrapping_mul(19349663) ^ Phase.wrapping_mul(83492791)) % 29;
		let Wave = ((Fx * 9.0 + Phase as f32).sin() * (Fy * 7.0).cos() * 40.0) as i32;
		let R = (60.0 + 150.0 * Fx) as i32 + Wave + Hash as i32 - 14;
		let G = (40.0 + 160.0 * Fy) as i32 - Wave + Hash as i32 - 14;
		let B = (200.0 - 120.0 * Fx * Fy) as i32 + Wave / 2 + Hash as i32 - 14;
		image::Rgb([R.clamp(0, 255) as u8, G.clamp(0, 255) as u8, B.clamp(0, 255) as u8])
	});
	let F = std::fs::File::create(path).unwrap();
	let mut Enc = JpegEncoder::new_with_quality(std::io::BufWriter::new(F), 88);
	Enc.encode_image(&Img).unwrap();

}

struct Files {
	dir: PathBuf,
	list: Vec<PathBuf>,
	pane: Vec<PathBuf>,
	big: PathBuf,
}

fn make_files(ListN: usize, PaneN: usize, WithBig: bool) -> Files {

	let Dir = std::env::temp_dir().join(format!("fw-prevlat-{}", std::process::id()));
	std::fs::create_dir_all(&Dir).unwrap();
	let Base = Dir.join("base.jpg");
	make_jpeg(&Base, 1920, 1080, 3);
	let Size = std::fs::metadata(&Base).map(|M| M.len()).unwrap_or(0);
	println!("test picture: 1920 x 1080 JPEG, {} KB", Size / 1024);
	let mut List = Vec::new();
	for I in 0..ListN {
		let P = Dir.join(format!("list{I:03}.jpg"));
		std::fs::copy(&Base, &P).unwrap();
		List.push(P);
	}
	let mut Pane = Vec::new();
	for I in 0..PaneN {
		let P = Dir.join(format!("pane{I:03}.jpg"));
		std::fs::copy(&Base, &P).unwrap();
		Pane.push(P);
	}
	let Big = Dir.join("big.jpg");
	if WithBig {
		make_jpeg(&Big, 8000, 6000, 5);
		println!("big picture: 8000 x 6000 JPEG, {} KB", std::fs::metadata(&Big).map(|M| M.len()).unwrap_or(0) / 1024);
	}
	let _ = std::fs::remove_file(&Base);
	Files { dir: Dir, list: List, pane: Pane, big: Big }

}

struct Load(Arc<AtomicBool>);
impl Load {
	fn start(n: usize) -> Self {

		let Stop = Arc::new(AtomicBool::new(false));
		for _ in 0..n {
			let S = Stop.clone();
			std::thread::spawn(move || {
				let mut X = 1u64;
				while !S.load(Ordering::Relaxed) {
					for _ in 0..10_000 {
						X = X.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
					}
					std::hint::black_box(X);
				}
			});
		}
		Self(Stop)

	}
}
impl Drop for Load {
	fn drop(&mut self) {
		self.0.store(true, Ordering::Relaxed);
	}
}

fn line(Name: &str, Vals: &[f64]) {

	let mut V = Vals.to_vec();
	V.sort_by(|a, B| a.partial_cmp(B).unwrap());
	let Med = V.get(V.len() / 2).copied().unwrap_or(0.0);
	let All: Vec<String> = Vals.iter().map(|X| format!("{X:.0}")).collect();
	println!("{Name:<58} median {Med:>6.0} ms   max {:>6.0} ms   [{}]", V.last().copied().unwrap_or(0.0), All.join(" "));

}

fn main() {

	let Mode = std::env::args().nth(1).unwrap_or_else(|| "warm".into());
	let load = std::env::args().find_map(|a| match a.as_str() {
		"load" => Some(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)),
		_ => a.strip_prefix("load=").and_then(|n| n.parse().ok()),
	});
	println!("mode {Mode}, load {load:?} busy threads, urgent {}, {} logical processors", urgent_on(), std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0));
	if let Some(c) = std::env::args().find_map(|a| a.strip_prefix("class=").map(str::to_string)) {
		use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, IDLE_PRIORITY_CLASS, SetPriorityClass};
		let Class = if c == "idle" { IDLE_PRIORITY_CLASS } else { BELOW_NORMAL_PRIORITY_CLASS };
		unsafe { SetPriorityClass(GetCurrentProcess(), Class).ok() };
		println!("process priority class: {c}");
	}
	match Mode.as_str() {
		"spin" => {
			let n: usize = std::env::args().nth(2).and_then(|a| a.parse().ok()).unwrap_or(16);
			let Secs: u64 = std::env::args().nth(3).and_then(|a| a.parse().ok()).unwrap_or(30);
			let _l = Load::start(n);
			std::thread::sleep(Duration::from_secs(Secs));
		}
		"cold" => cold(load),
		"walk" => walk(),
		"prio" => prio(load),
		"busy" => busy(load),
		"iso" => iso(load),
		"coldlist" => coldlist(load),
		"busy2" => busy2(load),
		_ => warm(load),
	}

}

fn cold(load: Option<usize>) {

	let F = make_files(0, 2, false);
	let _l = load.map(Load::start);
	let H = Harness::new();
	let mut Others = Vec::new();
	let (T, D) = H.ask_wait(req(&F.pane[0], 384u32, true), &mut Others);
	println!("cold: first pane picture {:.0} ms (waited {:.0}, made in {:.0}, ok {})", ms(T), ms(D.waited), ms(D.took), D.ok);
	let (T, D) = H.ask_wait(req(&F.pane[1], 384u32, true), &mut Others);
	println!("cold: second pane picture {:.0} ms (waited {:.0}, made in {:.0}, ok {})", ms(T), ms(D.waited), ms(D.took), D.ok);
	let _ = std::fs::remove_dir_all(&F.dir);

}

fn warm(load: Option<usize>) {

	let F = make_files(300, 40, true);
	let H = Harness::new();
	let mut Others = Vec::new();
	let _l = load.map(Load::start);
	let _ = H.ask_wait(req(&F.pane[0], 384u32, true), &mut Others);
	let mut Pane = F.pane[1..].iter();

	let mut V = Vec::new();
	for _ in 0..6 {
		let (T, _) = H.ask_wait(req(Pane.next().unwrap(), 384u32, true), &mut Others);
		V.push(ms(T));
	}
	line("1. idle pool, 1920x1080 at 384 px", &V);

	for (Name, n) in [("2. 60 list tiles queued (a window of tiles)", 60usize), ("3. 300 list tiles queued (scrolled a lot)", 300)] {
		let mut V = Vec::new();
		let mut ListTotal = Vec::new();
		for Round in 0..3 {
			Others.clear();
			let T0 = Instant::now();
			let mut Asked = 0usize;
			for P in F.list.iter().skip(Round * 7).take(n) {
				H.pool.request(req(P, 128u32, false));
				Asked += 1;
			}
			std::thread::sleep(Duration::from_millis(150));
			let (T, D) = H.ask_wait(req(Pane.next().unwrap(), 384u32, true), &mut Others);
			V.push(ms(T));
			let _ = D;
			H.drain(Asked, &mut Others);
			ListTotal.push(ms(T0.elapsed()));
			std::thread::sleep(Duration::from_millis(100));
		}
		line(&format!("{Name}: picture in pane"), &V);
		line(&format!("{Name}: whole list batch done"), &ListTotal);
	}

	Others.clear();
	let (T, D) = H.ask_wait(req(&F.big, 384u32, true), &mut Others);
	println!("4. big 8000x6000 picture alone, 384 px: {:.0} ms (made in {:.0})", ms(T), ms(D.took));
	Others.clear();
	for P in F.list.iter().take(60) {
		H.pool.request(req(P, 128u32 + 8, false));
	}
	std::thread::sleep(Duration::from_millis(150));
	let Big2 = F.dir.join("big2.jpg");
	std::fs::copy(&F.big, &Big2).unwrap();
	let (T, D) = H.ask_wait(req(&Big2, 384u32, true), &mut Others);
	println!("5. big picture with 60 list tiles queued: {:.0} ms (waited {:.0}, made in {:.0})", ms(T), ms(D.waited), ms(D.took));
	H.drain(60, &mut Others);

	let mut V = Vec::new();
	for Px in [256u32, 384, 768, 1280] {
		let P = Pane.next().unwrap();
		let (T, _) = H.ask_wait(req(P, Px, true), &mut Others);
		V.push(ms(T));
	}
	line("6. idle pool, pane at 256 / 384 / 768 / 1280 px", &V);
	drop(_l);
	let _ = std::fs::remove_dir_all(&F.dir);

}

fn busy(load: Option<usize>) {

	let Rounds: usize = std::env::args().find_map(|a| a.strip_prefix("rounds=").and_then(|n| n.parse().ok())).unwrap_or(4);
	let F = make_files(240, Rounds + 4, false);
	if let Some(Secs) = std::env::args().find_map(|a| a.strip_prefix("age=").and_then(|n| n.parse::<u64>().ok())) {
		std::thread::sleep(Duration::from_secs(Secs));
	}
	let H = Harness::new();
	let mut Others = Vec::new();
	let _ = H.ask_wait(req(&F.pane[0], 384u32, true), &mut Others);
	let _l = load.map(Load::start);
	let mut V = Vec::new();
	for Round in 0..Rounds {
		for P in F.list.iter().cycle().skip(Round * 60 % 240).take(60) {
			H.pool.request(req(P, 128u32, false));
		}
		std::thread::sleep(Duration::from_millis(150));
		let (T, D) = H.ask_wait(req(&F.pane[1 + Round], 384u32, true), &mut Others);
		if ms(T) > 1000.0 || Rounds <= 4 {
			println!("  round {Round}: pane picture {:.0} ms (waited {:.0}, made in {:.0}, ok {})", ms(T), ms(D.waited), ms(D.took), D.ok);
		}
		V.push(ms(T));
	}
	line("busy machine, 60 list tiles queued: picture in pane", &V);
	drop(_l);
	let _ = std::fs::remove_dir_all(&F.dir);

}

fn prio(load: Option<usize>) {

	use fw_win::thumbs::get_image;
	use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_PRIORITY_BELOW_NORMAL};
	let F = make_files(0, 24, true);
	let _l = load.map(Load::start);
	let Run = |path: PathBuf, Size: u32, Background: bool| -> f64 {
		let (Tx, Rx) = std::sync::mpsc::channel();
		std::thread::spawn(move || {
			if Background {
				unsafe {
					let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
					let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
				}
			}
			let T = Instant::now();
			let IsOk = get_image(&path, Size, Kind::Thumbnail).is_ok();
			assert!(IsOk);
			let _ = Tx.send(ms(T.elapsed()));
		});
		Rx.recv_timeout(Duration::from_secs(30)).unwrap_or(30000.0)
	};
	let _ = Run(F.pane[0].clone(), 384u32, false);
	let (mut Normal, mut Background) = (Vec::new(), Vec::new());
	let Pairs = if load.is_some() { 3 } else { 10 };
	for I in 0..Pairs {
		Normal.push(Run(F.pane[1 + 2 * I].clone(), 384u32, false));
		Background.push(Run(F.pane[2 + 2 * I].clone(), 384u32, true));
	}
	line("1920x1080 at 384 px, normal-priority thread", &Normal);
	line("1920x1080 at 384 px, background-mode thread (pool worker)", &Background);
	let (mut Normal, mut Background) = (Vec::new(), Vec::new());
	for I in 0..if load.is_some() { 1 } else { 3 } {
		let a = F.dir.join(format!("bigA{I}.jpg"));
		let B = F.dir.join(format!("bigB{I}.jpg"));
		std::fs::copy(&F.big, &a).unwrap();
		std::fs::copy(&F.big, &B).unwrap();
		Normal.push(Run(a, 384u32, false));
		Background.push(Run(B, 384u32, true));
	}
	line("8000x6000 at 384 px, normal-priority thread", &Normal);
	line("8000x6000 at 384 px, background-mode thread (pool worker)", &Background);
	drop(_l);
	let _ = std::fs::remove_dir_all(&F.dir);

}

fn walk() {

	let Gap: u64 = std::env::args().find_map(|a| a.strip_prefix("gap=").and_then(|n| n.parse().ok())).unwrap_or(30);
	let F = make_files(0, 40, false);
	let H = Harness::new();
	let mut Others = Vec::new();
	let _ = H.ask_wait(req(&F.pane[0], 384u32, true), &mut Others);
	Others.clear();
	let T0 = Instant::now();
	let mut Keys = Vec::new();
	for P in F.pane.iter().skip(1).take(30) {
		let R = req(P, 384u32, true);
		Keys.push(R.key);
		H.pool.request(R);
		std::thread::sleep(Duration::from_millis(Gap));
	}
	let Last = *Keys.last().unwrap();
	let mut LastAt = None;
	let mut Seen = 0usize;
	let mut Made = 0usize;
	let mut Dropped = 0usize;
	let Deadline = Instant::now() + Duration::from_secs(20);
	while Instant::now() < Deadline {
		match H.rx.recv_timeout(Duration::from_millis(500)) {
			Ok(D) => {
				Seen += 1;
				if D.dropped {
					Dropped += 1;
				} else if D.ok {
					Made += 1;
				}
				if D.key == Last {
					LastAt = Some(D.at - T0);
				}
			}
			Err(_) => {
				if Seen >= Keys.len() {
					break;
				}
			}
		}
	}
	println!(
		"walk: 30 files asked {Gap} ms apart; answers {Seen}, pictures made {Made}, dropped {Dropped}; the last file's picture {}",
		LastAt.map_or("never".to_string(), |D| format!("{:.0} ms after the first ask", ms(D)))
	);
	let _ = std::fs::remove_dir_all(&F.dir);

}

fn make_one(kind: &str, path: &Path, Size: u32) -> bool {
	match kind {
		"shell" => fw_win::thumbs::get_image(path, Size, Kind::Thumbnail).is_ok(),
		"wic" => fw_win::pane_picture::decode(path, Size).is_ok(),
		_ => image::open(path).map(|I| I.thumbnail(Size, Size)).is_ok(),
	}
}

fn iso(load: Option<usize>) {

	let Arg = |K: &str, D: &str| std::env::args().find_map(|a| a.strip_prefix(K).map(str::to_string)).unwrap_or_else(|| D.to_string());
	let (Bg, Fg) = (Arg("bg=", "shell"), Arg("fg=", "shell"));
	let Rounds: usize = Arg("rounds=", "20").parse().unwrap_or(20);
	let F = make_files(120, Rounds + 2, false);
	let _ = make_one(&Fg, &F.pane[0], 384u32);
	let Stop = Arc::new(AtomicBool::new(false));
	let List = F.list.clone();
	let Bgn: usize = Arg("bgn=", "1").parse().unwrap_or(1);
	let Late = std::env::args().any(|a| a == "late");
	let SpawnBg = |List: Vec<PathBuf>, Stop: Arc<AtomicBool>, Bg: String, From: usize| {
		std::thread::spawn(move || {
			use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_PRIORITY_BELOW_NORMAL};
			unsafe {
				let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
				let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
			}
			for P in List.iter().cycle().skip(From) {
				if Stop.load(Ordering::Relaxed) {
					break;
				}
				let _ = make_one(&Bg, P, 128u32);
			}
		})
	};
	let mut BgThreads = Vec::new();
	if Bg != "none" && !Late {
		for K in 0..Bgn {
			BgThreads.push(SpawnBg(List.clone(), Stop.clone(), Bg.clone(), K * 20));
		}
	}
	let _l = load.map(Load::start);
	if Bg != "none" && Late {
		for K in 0..Bgn {
			BgThreads.push(SpawnBg(List.clone(), Stop.clone(), Bg.clone(), K * 20));
		}
	}
	if !Late {
		std::thread::sleep(Duration::from_millis(300));
	}
	let mut V = Vec::new();
	for I in 0..Rounds {
		let T = Instant::now();
		let IsOk = make_one(&Fg, &F.pane[1 + I], 384u32);
		assert!(IsOk);
		V.push(ms(T.elapsed()));
	}
	line(&format!("iso: {Bgn} background thread(s) make {Bg}{}, normal thread makes {Fg}", if Late { " (started after the load)" } else { "" }), &V);
	Stop.store(true, Ordering::Relaxed);
	drop(_l);
	for T in BgThreads {
		let _ = T.join();
	}
	let _ = std::fs::remove_dir_all(&F.dir);

}

mod stacks {
	use windows::Win32::Foundation::{CloseHandle, HANDLE};
	use windows::Win32::System::Diagnostics::Debug::{CONTEXT, CONTEXT_FULL_AMD64, RtlLookupFunctionEntry};
	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next};
	use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW};
	use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME, GetThreadDescription};
	use windows::core::PCWSTR;

	#[link(name = "kernel32")]
	unsafe extern "system" {
		fn GetThreadContext(thread: HANDLE, context: *mut CONTEXT) -> i32;
		fn RtlVirtualUnwind(
			handler_type: u32,
			image_base: u64,
			control_pc: u64,
			function_entry: *const std::ffi::c_void,
			context: *mut CONTEXT,
			handler_data: *mut *mut std::ffi::c_void,
			establisher_frame: *mut u64,
			context_pointers: *mut std::ffi::c_void,
		) -> *mut std::ffi::c_void;
	}

	#[repr(C, align(16))]
	struct Ctx(CONTEXT);

	pub struct Snap {
		pub tid: u32,
		pub name: String,
		pub frames: Vec<usize>,
	}

	pub fn capture(MaxFrames: usize) -> Vec<Snap> {

		let (Pid, Me) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
		let mut Tids = Vec::new();
		unsafe {
			let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else { return Vec::new() };
			let mut E = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
			if Thread32First(Snap, &mut E).is_ok() {
				loop {
					if E.th32OwnerProcessID == Pid && E.th32ThreadID != Me {
						Tids.push(E.th32ThreadID);
					}
					if Thread32Next(Snap, &mut E).is_err() {
						break;
					}
				}
			}
			let _ = CloseHandle(Snap);
		}
		let Handles: Vec<(u32, HANDLE)> = Tids.iter().filter_map(|&T| unsafe { OpenThread(THREAD_GET_CONTEXT | THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION, false, T).ok().map(|H| (T, H)) }).collect();
		let mut Out: Vec<Snap> = Handles
			.iter()
			.map(|&(Tid, H)| Snap {
				tid: Tid,
				name: unsafe { GetThreadDescription(H).ok().map(|P| P.to_string().unwrap_or_default()).unwrap_or_default() },
				frames: Vec::with_capacity(MaxFrames),
			})
			.collect();
		unsafe {
			for &(_, H) in &Handles {
				SuspendThread(H);
			}
			for (I, &(_, H)) in Handles.iter().enumerate() {
				let mut c = Ctx(CONTEXT::default());
				c.0.ContextFlags = CONTEXT_FULL_AMD64;
				if GetThreadContext(H, &mut c.0) == 0 {
					continue;
				}
				for _ in 0..MaxFrames {
					let Rip = c.0.Rip as usize;
					if Rip == 0 {
						break;
					}
					Out[I].frames.push(Rip);
					let mut Base = 0u64;
					let Rf = RtlLookupFunctionEntry(c.0.Rip, &mut Base, None);
					if Rf.is_null() {
						let Sp = c.0.Rsp as *const u64;
						c.0.Rip = *Sp;
						c.0.Rsp += 8;
						continue;
					}
					let (mut Handler, mut Frame) = (std::ptr::null_mut(), 0u64);
					RtlVirtualUnwind(0u32, Base, c.0.Rip, Rf as *const _, &mut c.0, &mut Handler, &mut Frame, std::ptr::null_mut());
				}
			}
			for &(_, H) in &Handles {
				ResumeThread(H);
			}
			for &(_, H) in &Handles {
				let _ = CloseHandle(H);
			}
		}
		Out

	}

	pub fn name(Addr: usize) -> String {

		use windows::Win32::System::Diagnostics::Debug::{SYMBOL_INFO, SYMOPT_DEFERRED_LOADS, SYMOPT_EXACT_SYMBOLS, SymFromAddr, SymInitialize, SymSetOptions};
		static INIT: std::sync::Once = std::sync::Once::new();
		INIT.call_once(|| unsafe {
			SymSetOptions(SYMOPT_DEFERRED_LOADS | SYMOPT_EXACT_SYMBOLS);
			let _ = SymInitialize(windows::Win32::System::Threading::GetCurrentProcess(), windows::core::PCSTR::null(), true);
		});
		unsafe {
			let mut Buf = [0u8; std::mem::size_of::<SYMBOL_INFO>() + 256];
			let Info = Buf.as_mut_ptr() as *mut SYMBOL_INFO;
			(*Info).SizeOfStruct = std::mem::size_of::<SYMBOL_INFO>() as u32;
			(*Info).MaxNameLen = 255;
			let mut Disp = 0u64;
			if SymFromAddr(windows::Win32::System::Threading::GetCurrentProcess(), Addr as u64, Some(&mut Disp), Info).is_ok() {
				let n = std::slice::from_raw_parts((*Info).Name.as_ptr() as *const u8, (*Info).NameLen as usize);
				let mut M = Default::default();
				let Module = if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR(Addr as *const u16), &mut M).is_ok() {
					let mut B = [0u16; 260];
					let K = GetModuleFileNameW(Some(M), &mut B) as usize;
					String::from_utf16_lossy(&B[..K]).rsplit(std::path::MAIN_SEPARATOR).next().unwrap_or("?").to_string()
				} else {
					"?".to_string()
				};
				return format!("{Module}!{}+{Disp:x}", String::from_utf8_lossy(n));
			}
		}
		name_by_module(Addr)

	}

	fn name_by_module(Addr: usize) -> String {
		unsafe {
			let mut M = Default::default();
			if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR(Addr as *const u16), &mut M).is_err() {
				return format!("?{Addr:x}");
			}
			let mut Buf = [0u16; 260];
			let n = GetModuleFileNameW(Some(M), &mut Buf) as usize;
			let path = String::from_utf16_lossy(&Buf[..n]);
			let File = path.rsplit(std::path::MAIN_SEPARATOR).next().unwrap_or("?").to_string();
			format!("{File}+{:x}", Addr - M.0 as usize)
		}
	}
}

fn dump_waiting_threads(Why: &str) {

	let Exe = stacks::name(dump_waiting_threads as *const () as usize);
	let ExeModule = Exe.split('+').next().unwrap_or("").to_string();
	println!("--- stacks ({Why})");
	for S in stacks::capture(40) {
		let Names: Vec<String> = S.frames.iter().map(|&a| stacks::name(a)).collect();
		if Names.first().is_some_and(|n| n.starts_with(&ExeModule)) {
			continue;
		}
		println!("thread {} [{}]: {}", S.tid, S.name, Names.join(" < "));
	}

}

fn coldlist(load: Option<usize>) {

	let Delay: u64 = std::env::args().find_map(|a| a.strip_prefix("delay=").and_then(|n| n.parse().ok())).unwrap_or(150);
	let F = make_files(60, 3, false);
	let _l = load.map(Load::start);
	let H = Harness::new();
	let mut Others = Vec::new();
	for P in F.list.iter() {
		H.pool.request(req(P, 128u32, false));
	}
	std::thread::sleep(Duration::from_millis(Delay));
	let (T, D) = H.ask_wait(req(&F.pane[0], 384u32, true), &mut Others);
	println!("coldlist: pane picture {:.0} ms (waited {:.0}, made in {:.0}, ok {})", ms(T), ms(D.waited), ms(D.took), D.ok);
	let (T, D) = H.ask_wait(req(&F.pane[1], 384u32, true), &mut Others);
	println!("coldlist: second pane picture {:.0} ms (waited {:.0}, made in {:.0}, ok {})", ms(T), ms(D.waited), ms(D.took), D.ok);
	drop(_l);
	let _ = std::fs::remove_dir_all(&F.dir);

}

fn busy2(load: Option<usize>) {

	let Arg = |K: &str, D: &str| std::env::args().find_map(|a| a.strip_prefix(K).map(str::to_string)).unwrap_or_else(|| D.to_string());
	let kind = Arg("pane=", "shell");
	let Rounds: usize = Arg("rounds=", "3").parse().unwrap_or(3);
	let Cold = std::env::args().any(|a| a == "cold");
	let F = make_files(240, Rounds + 4, false);
	let H = Harness::new();
	let (JobTx, JobRx) = std::sync::mpsc::channel::<(PathBuf, std::sync::mpsc::Sender<(f64, bool)>)>();
	let K2 = kind.clone();
	std::thread::spawn(move || {
		while let Ok((P, Back)) = JobRx.recv() {
			let T = Instant::now();
			let IsOk = make_one(&K2, &P, 384u32);
			let _ = Back.send((ms(T.elapsed()), IsOk));
		}
	});
	let Ask = |P: &Path| -> (f64, bool) {
		let (Tx, Rx) = std::sync::mpsc::channel();
		let T = Instant::now();
		JobTx.send((P.to_path_buf(), Tx)).unwrap();
		let R = Rx.recv_timeout(Duration::from_secs(60)).unwrap_or((60000.0, false));
		(ms(T.elapsed()).max(R.0), R.1)
	};
	if !Cold {
		let _ = Ask(&F.pane[0]);
	}
	let _l = load.map(Load::start);
	let mut V = Vec::new();
	for Round in 0..Rounds {
		for P in F.list.iter().cycle().skip(Round * 60 % 240).take(60) {
			H.pool.request(req(P, 128u32, false));
		}
		std::thread::sleep(Duration::from_millis(150));
		let (T, IsOk) = Ask(&F.pane[1 + Round]);
		assert!(IsOk, "the {kind} call failed");
		V.push(T);
	}
	line(&format!("busy2: pane by {kind}{}", if Cold { " (cold)" } else { "" }), &V);
	drop(_l);
	let _ = std::fs::remove_dir_all(&F.dir);

}
