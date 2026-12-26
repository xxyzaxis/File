use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const REQUEST: &str = "\u{1}qs-files";
const REPLY: &str = "\u{1}qs-files-reply";

const MAX_REPLY_BYTES: usize = 64 * 1024 - 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
	pub id: u64,
	pub query: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Index {
	Ready,
	Building,
	Off,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
	pub score: i32,
	pub dir: bool,
	pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
	pub id: u64,
	pub index: Index,
	pub hits: Vec<Hit>,
}

fn escape(S: &str) -> String {

	let mut Out = String::with_capacity(S.len());
	for c in S.chars() {
		match c {
			'\\' => Out.push_str("\\\\"),
			'\t' => Out.push_str("\\t"),
			'\n' => Out.push_str("\\n"),
			'\r' => Out.push_str("\\r"),
			c => Out.push(c),
		}
	}
	Out

}

fn unescape(S: &str) -> Option<String> {

	let mut Out = String::with_capacity(S.len());
	let mut It = S.chars();
	while let Some(c) = It.next() {
		if c != '\\' {
			Out.push(c);
			continue;
		}
		Out.push(match It.next()? {
			'\\' => '\\',
			't' => '\t',
			'n' => '\n',
			'r' => '\r',
			_ => return None,
		});
	}
	Some(Out)

}

#[cfg(any(windows, test))]
pub fn encode_request(R: &Request) -> String {
	format!("{REQUEST}\t{}\t{}", R.id, escape(&R.query))
}

pub fn is_request(Msg: &str) -> bool {
	Msg.strip_prefix(REQUEST).is_some_and(|Rest| Rest.starts_with('\t'))
}

pub fn decode_request(Msg: &str) -> Option<Request> {

	let Rest = Msg.strip_prefix(REQUEST)?.strip_prefix('\t')?;
	let (Id, Query) = Rest.split_once('\t')?;
	Some(Request { id: Id.parse().ok()?, query: unescape(Query)? })

}

pub fn encode_reply(R: &Reply) -> String {

	let State = match R.index {
		Index::Ready => "ok",
		Index::Building => "building",
		Index::Off => "off",
	};
	let Header = format!("{REPLY}\t{}\t{State}\t", R.id);
	let Budget = MAX_REPLY_BYTES - Header.len() - R.hits.len().to_string().len();
	let mut Hits = String::new();
	let mut Count = 0;
	for H in &R.hits {
		let Path = H.path.to_string_lossy();
		if Path.chars().count() > 4_000usize {
			continue;
		}
		let Entry = format!("\t{}\t{}\t{}", H.score, if H.dir { 'd' } else { 'f' }, escape(&Path));
		if Hits.len() + Entry.len() > Budget {
			break;
		}
		Hits.push_str(&Entry);
		Count += 1;
	}
	format!("{Header}{Count}{Hits}")

}

#[cfg(any(windows, test))]
pub fn is_reply(Msg: &str) -> bool {
	Msg.strip_prefix(REPLY).is_some_and(|Rest| Rest.starts_with('\t'))
}

#[cfg(any(windows, test))]
pub fn decode_reply(Msg: &str) -> Option<Reply> {

	let Rest = Msg.strip_prefix(REPLY)?.strip_prefix('\t')?;
	let mut F = Rest.split('\t');
	let Id = F.next()?.parse().ok()?;
	let Index = match F.next()? {
		"ok" => Index::Ready,
		"building" => Index::Building,
		"off" => Index::Off,
		_ => return None,
	};
	let N: usize = F.next()?.parse().ok()?;
	let mut Hits = Vec::with_capacity(N.min(64));
	for _ in 0..N {
		let Score = F.next()?.parse().ok()?;
		let Dir = match F.next()? {
			"d" => true,
			"f" => false,
			_ => return None,
		};
		let Path = PathBuf::from(unescape(F.next()?)?);
		Hits.push(Hit { score: Score, dir: Dir, path: Path });
	}
	Some(Reply { id: Id, index: Index, hits: Hits })

}

#[cfg(any(windows, test))]
pub fn next_id() -> u64 {

	static LAST: AtomicU64 = AtomicU64::new(0);
	let Now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |D| D.as_millis() as u64);
	let mut Prev = LAST.load(Ordering::Relaxed);
	loop {
		let Next = Now.max(Prev + 1);
		match LAST.compare_exchange(Prev, Next, Ordering::Relaxed, Ordering::Relaxed) {
			Ok(_) => return Next,
			Err(P) => Prev = P,
		}
	}

}

pub fn app_name() -> String {
	format!("{}-search", fw_win::single_instance::instance_name())
}

#[cfg(any(windows, test))]
pub fn ask(R: &Request) -> bool {
	fw_win::single_instance::send_to(&app_name(), &encode_request(R))
}

#[cfg(windows)]
pub fn main_is_running() -> bool {
	ask(&Request { id: 0, query: String::new() })
}

pub const START_ARG: &str = "--no-window";
pub const START_MSG: &str = "\u{1}no-window";

pub const QUIT_MSG: &str = "\u{1}quit";

#[cfg(windows)]
pub fn ask_quit() -> bool {
	fw_win::single_instance::send_to(&app_name(), QUIT_MSG)
}

pub fn serve(Tx: futures::channel::mpsc::UnboundedSender<String>) {
	fw_win::single_instance::serve_app(&app_name(), move |M| {
		let _ = Tx.unbounded_send(M);
	});
}

pub const IDLE_QUIT_MS: u64 = 10 * 60 * 1000;
const IDLE_CHECK: std::time::Duration = std::time::Duration::from_secs(60);

static LAST_ACTIVITY: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as u64)
}

pub fn touch() {
	LAST_ACTIVITY.store(now_ms(), Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Idle {
	Waiting,
	Windowed,
	Over,
}

pub fn idle_verdict(HasWindow: bool, IdleMs: u64) -> Idle {
	if HasWindow {
		Idle::Windowed
	} else if IdleMs >= IDLE_QUIT_MS {
		Idle::Over
	} else {
		Idle::Waiting
	}
}

pub fn watch_idle(Cx: &mut gpui::App) {

	touch();
	Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(IDLE_CHECK).await;
			let Idle = now_ms().saturating_sub(LAST_ACTIVITY.load(Ordering::Relaxed));
			let Verdict = Cx.update(|Cx| {
				#[cfg(target_os = "linux")]
				let HasWindow = crate::workspace::any_main_window(Cx) || crate::properties_view::window_open(Cx);
				#[cfg(not(target_os = "linux"))]
				let HasWindow = crate::workspace::any_main_window(Cx);
				idle_verdict(HasWindow, Idle)
			});
			match Verdict {
				Idle::Waiting => {}
				Idle::Windowed => break,
				Idle::Over => {
					Cx.update(crate::quit_when_idle);
					break;
				}
			}
		}
	})
	.detach();

}

static NEWEST: AtomicU64 = AtomicU64::new(0);

pub fn overtaken(Id: u64) -> bool {

	let Newest = NEWEST.fetch_max(Id, Ordering::Relaxed);
	Newest > Id

}

pub fn handle_request(Msg: &str, IndexOn: bool) -> bool {

	if !is_request(Msg) {
		return false;
	}
	let Some(Req) = decode_request(Msg) else { return true };
	if Req.query.trim().is_empty() || overtaken(Req.id) {
		return true;
	}
	touch();
	std::thread::Builder::new()
		.name("fw-dock-files".into())
		.spawn(move || {
			if overtaken(Req.id) {
				return;
			}
			let Found = crate::quick_search::search_files(&Req.query, IndexOn);
			let Index = if Found.index_off {
				Index::Off
			} else if Found.index_building {
				Index::Building
			} else {
				Index::Ready
			};
			let Hits = Found
				.items
				.into_iter()
				.filter_map(|I| match I.target {
					crate::quick_search::Target::Path { path: Path, dir: Dir } => Some(Hit { score: I.score, dir: Dir, path: Path }),
					_ => None,
				})
				.collect();
			let Line = encode_reply(&Reply { id: Req.id, index: Index, hits: Hits });
			if !fw_win::single_instance::send_to(crate::dock::control::APP, &Line) {
				log::debug!("dock search: the dock is gone, the answer for {} is dropped", Req.id);
			}
		})
		.ok();
	true

}

pub fn handle_private(Msg: &str, IndexOn: bool) -> bool {

	if Msg.trim() == START_MSG {
		touch();
		return true;
	}
	handle_request(Msg, IndexOn)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn req(Id: u64, Q: &str) -> Request {
		Request { id: Id, query: Q.into() }
	}

	#[test]
	fn a_request_survives_the_wire_with_tabs_lines_slashes_and_turkish_letters() {
		for Q in ["rapor", "Şirket Çıktıları", "a\tb", "satır\nsonu\r", "C:\\Users\\x\\", "\\t literal", "", "tırnak \"çift\" 'tek'", "*.psd", "emoji 😀"] {
			let R = req(1_700_000_000_123, Q);
			let Line = encode_request(&R);
			assert!(is_request(&Line));
			assert!(!Line.contains('\n') && !Line.contains('\r'), "one line: {Line:?}");
			assert_eq!(decode_request(&Line), Some(R), "{Q:?}");
		}
	}

	#[test]
	fn a_reply_survives_the_wire_with_every_state_and_odd_paths() {

		let Hits = vec![
			Hit { score: 812, dir: false, path: PathBuf::from(r"C:\Users\Özgür\Belgeler\rapor 2026.docx") },
			Hit { score: -3, dir: true, path: PathBuf::from(r"D:\Proje\Çalışma Klasörü") },
			Hit { score: 5, dir: false, path: PathBuf::from("C:\\tab\there\\and\\back\\slash") },
		];
		for Index in [Index::Ready, Index::Building, Index::Off] {
			let R = Reply { id: 42, index: Index, hits: Hits.clone() };
			let Line = encode_reply(&R);
			assert!(is_reply(&Line) && !is_request(&Line));
			assert!(!Line.contains('\n'));
			assert_eq!(decode_reply(&Line), Some(R));
		}
		let Empty = Reply { id: 7, index: Index::Building, hits: vec![] };
		assert_eq!(decode_reply(&encode_reply(&Empty)), Some(Empty));

	}

	#[test]
	fn messages_that_are_not_ours_or_are_damaged_are_not_decoded() {

		assert!(!is_request("C:\\Users\\x"));
		assert!(!is_request("\u{1}select-here:C:\\x"));
		assert!(!is_request("\u{1}qs-files-reply\t1\tok\t0"), "a reply is not a request");
		assert!(!is_reply("\u{1}qs-files\t1\tq"));
		assert_eq!(decode_request("\u{1}qs-files\tx\tq"), None, "id is a number");
		assert_eq!(decode_request("\u{1}qs-files\t5"), None, "no query field");
		assert_eq!(decode_request("\u{1}qs-files\t5\tbad\\q"), None, "unknown escape");
		assert_eq!(decode_reply("\u{1}qs-files-reply\t1\tmaybe\t0"), None);
		assert_eq!(decode_reply("\u{1}qs-files-reply\t1\tok\t2\t5\tf\tC:\\\\a"), None, "two announced, one sent");
		assert_eq!(decode_reply("\u{1}qs-files-reply\t1\tok\t1\t5\tx\tC:\\\\a"), None, "unknown kind");
		assert_eq!(decode_reply("\u{1}qs-files-reply\t1\tok\t1\t5\tf\tC:\\a"), None, "a lone backslash is not an escape");
		assert_eq!(decode_reply("ping"), None);
		let R = decode_reply("\u{1}qs-files-reply\t1\tok\t1\t5\tf\tC:\\\\a\tmore\tstuff").unwrap();
		assert_eq!(R.hits.len(), 1);

	}

	#[test]
	fn a_path_too_long_for_the_pipe_is_left_out_not_sent() {

		let Long = format!("C:\\{}", "x".repeat(4_000usize + 10));
		let R = Reply { id: 1, index: Index::Ready, hits: vec![Hit { score: 1, dir: false, path: Long.into() }, Hit { score: 2, dir: false, path: "C:\\ok".into() }] };
		let Back = decode_reply(&encode_reply(&R)).unwrap();
		assert_eq!(Back.hits.len(), 1);
		assert_eq!(Back.hits[0].path, PathBuf::from("C:\\ok"));
		let Seven = Reply { id: 1, index: Index::Ready, hits: (0..7).map(|I| Hit { score: I, dir: false, path: format!("C:\\{}", "ç".repeat(4_000usize - 10)).into() }).collect() };
		assert!(encode_reply(&Seven).len() < 64 * 1024);

	}

	#[test]
	fn a_full_reply_keeps_the_ranked_hits_that_fit_the_pipe() {

		let mut Reply = Reply {
			id: u64::MAX,
			index: Index::Building,
			hits: (0..60).rev().map(|Score| Hit { score: Score, dir: false, path: format!("C:\\files\\item-{Score}").into() }).collect(),
		};
		assert_eq!(decode_reply(&encode_reply(&Reply)), Some(Reply.clone()));

		let LongParent = "資料\\".repeat(1_000);
		for Hit in &mut Reply.hits {
			Hit.path = format!("C:\\{LongParent}item-{}", Hit.score).into();
		}
		let Encoded = encode_reply(&Reply);
		assert!(Encoded.len() < 64 * 1024, "Dock reply exceeded the pipe limit");
		assert_eq!(decode_reply(&Encoded).unwrap().hits, Reply.hits[..8]);

	}

	#[test]
	fn ids_only_go_up() {

		let A = next_id();
		let B = next_id();
		let c = next_id();
		assert!(A < B && B < c);
		assert!(A > 1_000_000_000_000, "milliseconds since 1970");

	}

	#[test]
	fn an_older_request_is_overtaken_by_a_newer_one_and_a_newer_one_is_not() {

		let Base = u64::MAX / 2;
		assert!(!overtaken(Base + 5));
		assert!(overtaken(Base + 3), "5 has been seen");
		assert!(!overtaken(Base + 5), "the newest itself is not overtaken");
		assert!(!overtaken(Base + 9));

	}

	#[test]
	fn a_main_app_ignores_blank_requests_and_says_it_handled_requests_only() {

		assert!(!handle_request("C:\\a\\b", true), "a launch argument is not ours");
		assert!(handle_request(&encode_request(&req(1, "   ")), true), "ours, nothing to search");
		assert!(handle_request("\u{1}qs-files\tbroken", true), "ours but unreadable: swallowed, not opened as a path");
		assert!(handle_private(START_MSG, true), "the greeting of a second window-less start");
		assert!(!handle_private("shell:RecycleBinFolder", true));

	}

	#[test]
	fn the_search_pipe_is_not_the_instance_pipe_so_an_older_main_app_never_sees_a_request() {

		let Name = app_name();
		assert!(Name.ends_with("-search"));
		assert_ne!(Name, fw_win::single_instance::instance_name());
		assert!(Name.starts_with(&fw_win::single_instance::instance_name()));

	}

	#[test]
	fn a_window_less_search_process_ends_after_ten_idle_minutes_and_only_without_a_window() {

		assert_eq!(idle_verdict(false, 0), Idle::Waiting);
		assert_eq!(idle_verdict(false, IDLE_QUIT_MS - 1), Idle::Waiting);
		assert_eq!(idle_verdict(false, IDLE_QUIT_MS), Idle::Over);
		assert_eq!(idle_verdict(true, IDLE_QUIT_MS * 5), Idle::Windowed);
		touch();
		assert!(now_ms().saturating_sub(LAST_ACTIVITY.load(Ordering::Relaxed)) < 5_000);

	}

	#[test]
	fn a_request_and_its_reply_cross_the_pipes() {

		let MainApp = format!("fw-sp-main-{}", std::process::id());
		let DockApp = format!("fw-sp-dock-{}", std::process::id());
		let (ToMain, MainRx) = std::sync::mpsc::channel::<String>();
		let (ToDock, DockRx) = std::sync::mpsc::channel::<String>();
		let ToMain = std::sync::Mutex::new(ToMain);
		let ToDock = std::sync::Mutex::new(ToDock);
		fw_win::single_instance::serve_app(&MainApp, move |M| {
			let _ = ToMain.lock().unwrap().send(M);
		});
		fw_win::single_instance::serve_app(&DockApp, move |M| {
			let _ = ToDock.lock().unwrap().send(M);
		});
		let T = std::time::Instant::now();
		let R = req(9, "çalışma notları");
		while !fw_win::single_instance::send_to(&MainApp, &encode_request(&R)) {
			assert!(T.elapsed().as_secs() < 5, "the main pipe never came up");
			std::thread::sleep(std::time::Duration::from_millis(5));
		}
		let Got = MainRx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
		assert_eq!(decode_request(&Got), Some(R));
		let Reply = Reply { id: 9, index: Index::Ready, hits: vec![Hit { score: 700, dir: true, path: r"C:\Çalışma".into() }] };
		while !fw_win::single_instance::send_to(&DockApp, &encode_reply(&Reply)) {
			assert!(T.elapsed().as_secs() < 5, "the dock pipe never came up");
			std::thread::sleep(std::time::Duration::from_millis(5));
		}
		let Got = DockRx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
		assert_eq!(decode_reply(&Got), Some(Reply));
		let T2 = std::time::Instant::now();
		assert!(fw_win::single_instance::send_to(&MainApp, &encode_request(&req(10, "x"))));
		MainRx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
		assert!(fw_win::single_instance::send_to(&DockApp, &encode_reply(&Reply { id: 10, index: Index::Off, hits: vec![] })));
		DockRx.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
		eprintln!("request + reply over two pipes, warm: {:?} (first trip incl. server start-up: {:?})", T2.elapsed(), T.elapsed());

	}
}
