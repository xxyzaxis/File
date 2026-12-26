use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use parking_lot::Mutex;
use fw_win::bench::{App as BenchApp, AppKind, Machine, OpenResult};

use crate::bench::{AppRuns, OpenResults, OpenTest, Progress, Results};
use crate::settings::Settings;
use crate::t;
use crate::theme::{self, Palette};

#[derive(Default)]
struct Shared {
	progress: Option<Progress>,
	done: Option<Result<Results, String>>,
}

struct State {
	detected: Vec<BenchApp>,
	machine: Option<Machine>,
	off: HashSet<AppKind>,
	running: Option<(Arc<Mutex<Shared>>, Arc<AtomicBool>)>,
	progress: Option<Progress>,
	results: Option<Results>,
	error: Option<String>,
	race: OpenTest,
	replay: Instant,
	note: Option<(String, Instant)>,
}
impl Global for State {}

fn state(Cx: &mut App) -> &mut State {

	if !Cx.has_global::<State>() {
		let Detected = fw_win::bench::detect();
		Cx.set_global(State {
			detected: Detected,
			machine: None,
			off: HashSet::new(),
			running: None,
			progress: None,
			results: crate::bench::last_results(),
			error: None,
			race: OpenTest::Files100k,
			replay: Instant::now() - Duration::from_secs(600),
			note: None,
		});
		Cx.spawn(async move |Cx| {
			let M = Cx.background_spawn(async { fw_win::bench::machine(&crate::bench::bench_dir()) }).await;
			Cx.update(|Cx| {
				Cx.global_mut::<State>().machine = Some(M);
				Cx.refresh_windows();
			});
		})
		.detach();
	}
	Cx.global_mut::<State>()

}

fn ms(V: f64) -> String {
	if V >= 10_000.0 {
		format!("{:.1} s", V / 1000.0)
	} else if V >= 1000.0 {
		format!("{:.2} s", V / 1000.0)
	} else {
		format!("{V:.0} ms")
	}
}

fn mb(Bytes: u64) -> String {
	format!("{} MB", (Bytes as f64 / 1_048_576.0).round() as u64)
}

pub(crate) fn count(N: u64) -> String {

	let Sep = if crate::i18n::t("1.000 dosya").starts_with("1.000") { '.' } else { ',' };
	let S = N.to_string();
	let mut Out = String::new();
	for (I, C) in S.chars().enumerate() {
		if I > 0 && (S.len() - I) % 3 == 0 {
			Out.push(Sep);
		}
		Out.push(C);
	}
	Out

}

fn times(Slow: f64, Fast: f64) -> String {

	let X = Slow / Fast.max(1.0);
	if X >= 10.0 { format!("{X:.0}×") } else { format!("{X:.1}×") }

}

fn test_label(T: OpenTest) -> &'static str {
	match T {
		OpenTest::Start => t!("Açılış (boş klasör)"),
		OpenTest::Files1k => t!("1.000 dosya"),
		OpenTest::Files10k => t!("10.000 dosya"),
		OpenTest::Files100k => t!("100.000 dosya"),
		OpenTest::Images => t!("2.000 resim"),
	}
}

fn row_label(K: AppKind, Shared: bool) -> String {
	if K == AppKind::Foldwick && Shared { t!("foldwick, arka planda").to_string() } else { app_label(K).to_string() }
}

fn ours_like(O: &OpenResults, Shared: bool) -> Option<f64> {

	let ms = |Want: bool| O.apps.iter().filter(|A| A.app == AppKind::Foldwick).filter_map(|A| A.median()).find(|M| M.shared == Want).map(|M| M.settled_ms);
	ms(Shared).or_else(|| ms(!Shared))

}

fn app_label(K: AppKind) -> &'static str {
	match K {
		AppKind::Foldwick => "foldwick",
		AppKind::Explorer => t!("Dosya Gezgini"),
		AppKind::Files => "Files",
		AppKind::FilePilot => "File Pilot",
		AppKind::Arke => "Arke",
		AppKind::ExplorerPlusPlus => "Explorer++",
		AppKind::DoubleCommander => "Double Commander",
		AppKind::Sigma => "Sigma",
	}
}

fn machine_line(M: &Machine) -> String {

	let mut Parts = vec![M.cpu.clone()];
	if M.ram_gb > 0 {
		Parts.push(format!("{} GB RAM", M.ram_gb));
	}
	if !M.disk.is_empty() {
		Parts.push(M.disk.clone());
	}
	Parts.push(M.windows.clone());
	Parts.join(" · ")

}

fn start(Cx: &mut App) {

	let St = state(Cx);
	if St.running.is_some() {
		return;
	}
	let mut Apps = vec![crate::bench::foldwick_app(), crate::bench::foldwick_warm_app()];
	Apps.extend(St.detected.iter().filter(|A| !St.off.contains(&A.kind)).cloned());
	let Plan = crate::bench::Plan { apps: Apps, open: OpenTest::ALL.to_vec(), copy: true, engines: true };
	let Shared = Arc::new(Mutex::new(Shared::default()));
	let Cancel = Arc::new(AtomicBool::new(false));
	St.running = Some((Shared.clone(), Cancel.clone()));
	St.error = None;
	St.progress = None;
	{
		let Shared = Shared.clone();
		std::thread::Builder::new()
			.name("fw-bench".into())
			.spawn(move || {
				let Report = |P: Progress| Shared.lock().progress = Some(P);
				let R = crate::bench::run(&Plan, &Report, &Cancel).map_err(|E| format!("{E:#}"));
				Shared.lock().done = Some(R);
			})
			.ok();
	}
	Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(Duration::from_millis(200)).await;
			let (P, Done) = {
				let mut S = Shared.lock();
				(S.progress.clone(), S.done.take())
			};
			let Finished = Cx.update(|Cx| {
				let St = Cx.global_mut::<State>();
				St.progress = P;
				if let Some(D) = Done {
					St.running = None;
					match D {
						Ok(R) => {
							St.results = Some(R);
							St.replay = Instant::now();
						}
						Err(E) if E == "cancelled" => {}
						Err(E) => St.error = Some(E),
					}
					Cx.refresh_windows();
					return true;
				}
				Cx.refresh_windows();
				false
			});
			if Finished {
				break;
			}
		}
		replay_frames(Cx).await;
	})
	.detach();

}

async fn replay_frames(Cx: &mut AsyncApp) {
	loop {
		let More = Cx.update(|Cx| {
			let St = Cx.global::<State>();
			let Longest = St.results.as_ref().map_or(0.0, |R| race_longest(R, St.race));
			let Going = St.replay.elapsed().as_secs_f64() * 1000.0 < Longest + 300.0;
			Cx.refresh_windows();
			Going
		});
		if !More {
			break;
		}
		Cx.background_executor().timer(Duration::from_millis(33)).await;
	}
}

fn race_longest(R: &Results, Test: OpenTest) -> f64 {
	R.open
		.iter()
		.find(|O| O.test == Test)
		.map_or(0.0, |O| O.apps.iter().filter_map(|A| A.median()).map(|M| M.settled_ms).fold(0.0, f64::max))
}

fn replay(Test: OpenTest, Cx: &mut App) {

	let St = state(Cx);
	St.race = Test;
	St.replay = Instant::now();
	Cx.spawn(async move |Cx| replay_frames(Cx).await).detach();

}

fn summary_text(R: &Results) -> String {

	let mut Lines = vec![format!("foldwick · {}", machine_line(&R.machine))];
	for O in &R.open {
		if !matches!(O.test, OpenTest::Files100k | OpenTest::Start) {
			continue;
		}
		let Row: Vec<String> = O
			.apps
			.iter()
			.filter_map(|A| A.median().map(|M| format!("{} {}{}", row_label(A.app, M.shared), ms(M.settled_ms), if M.shared { "*" } else { "" })))
			.collect();
		if !Row.is_empty() {
			Lines.push(format!("{}: {}", test_label(O.test), Row.join(", ")));
		}
	}
	let AnyShared = R.open.iter().filter(|O| matches!(O.test, OpenTest::Files100k | OpenTest::Start)).any(|O| O.apps.iter().any(|A| A.median().is_some_and(|M| M.shared)));
	if let Some(V) = &R.engines.copy_small {
		if let (Some(A), Some(B)) = (V.ours_ms, V.windows_ms) {
			Lines.push(format!("{}: foldwick {} · Windows {}", t!("10.000 küçük dosya kopyalama"), ms(A), ms(B)));
		}
	}
	if AnyShared {
		Lines.push(format!("* {}", t!("uygulama zaten çalışıyordu (sıfırdan açılış değil)")));
	}
	Lines.join("\n")

}

fn esc(S: &str) -> String {
	S.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn folder_phrase(T: OpenTest) -> &'static str {
	match T {
		OpenTest::Start => t!("Boş bir klasörü"),
		OpenTest::Files1k => t!("1.000 dosyalık bir klasörü"),
		OpenTest::Files10k => t!("10.000 dosyalık bir klasörü"),
		OpenTest::Files100k => t!("100.000 dosyalık bir klasörü"),
		OpenTest::Images => t!("2.000 resimli bir klasörü"),
	}
}

fn with_accent(Text: &str, X: &str, Accent: &str) -> String {
	match Text.split_once("{x}") {
		Some((A, B)) => format!("{}<tspan fill=\"{Accent}\">{}</tspan>{}", esc(A), esc(X), esc(B)),
		None => esc(Text),
	}
}

fn card_svg(R: &Results) -> String {

	const INK: &str = "#f2f0ec";
	const DIM: &str = "#9d9ba2";
	const FAINT: &str = "#6c6a72";
	const EMBER: &str = "#14b8a6";
	const HEAD: &str = "font-family=\"'Bricolage Grotesque 96pt', 'Bricolage Grotesque 96pt SemiBold', 'Segoe UI'\" font-weight=\"600\"";
	const BODY: &str = "font-family=\"'Bricolage Grotesque', 'Segoe UI'\" font-weight=\"400\"";
	const NUM: &str = "font-family=\"'Doto', 'Doto Black', 'Segoe UI'\" font-weight=\"900\"";
	let (W, H, M): (f64, f64, f64) = (1200.0, 675.0, 64.0);
	let Test = if R.open.iter().any(|O| O.test == OpenTest::Files100k) { OpenTest::Files100k } else { R.open.iter().map(|O| O.test).find(|T| *T != OpenTest::Start).unwrap_or(OpenTest::Files10k) };
	let Row = R.open.iter().find(|O| O.test == Test);
	let mut Rows: Vec<(AppKind, f64, bool)> = Row.map(|O| O.apps.iter().filter_map(|A| A.median().map(|M| (A.app, M.settled_ms, M.shared))).collect()).unwrap_or_default();
	let Version = |K: AppKind| Row.and_then(|O| O.apps.iter().find(|A| A.app == K)).and_then(|A| A.version.clone());
	Rows.sort_by(|A, B| A.1.total_cmp(&B.1));
	if Rows.iter().any(|X| X.0 == AppKind::Foldwick && X.2) {
		Rows.retain(|X| X.0 != AppKind::Foldwick || X.2);
	}
	let mut Keep: Vec<(AppKind, f64, bool)> = Rows.iter().filter(|X| matches!(X.0, AppKind::Foldwick | AppKind::Explorer)).cloned().collect();
	for X in &Rows {
		if Keep.len() >= 4 {
			break;
		}
		if !Keep.iter().any(|K| K.0 == X.0) {
			Keep.push(X.clone());
		}
	}
	Keep.sort_by(|A, B| A.1.total_cmp(&B.1));
	let ExplorerRow = Rows.iter().find(|X| X.0 == AppKind::Explorer);
	let Explorer = ExplorerRow.map(|X| X.1);
	let Ours = Row.and_then(|O| ours_like(O, true));

	let mut S = format!(
		r##"<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}" viewBox="0 0 {W} {H}">
<defs>
<pattern id="dots" width="24" height="24" patternUnits="userSpaceOnUse"><circle cx="12" cy="12" r="1" fill="#ffffff" fill-opacity="0.055"/></pattern>
<radialGradient id="glow" cx="0.86" cy="0.02" r="0.62"><stop offset="0" stop-color="{EMBER}" stop-opacity="0.30"/><stop offset="1" stop-color="{EMBER}" stop-opacity="0"/></radialGradient>
<radialGradient id="glow2" cx="0.02" cy="1.0" r="0.45"><stop offset="0" stop-color="#0f766e" stop-opacity="0.13"/><stop offset="1" stop-color="#0f766e" stop-opacity="0"/></radialGradient>
<linearGradient id="hot" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="{EMBER}"/><stop offset="1" stop-color="#5eead4"/></linearGradient>
</defs>
<rect width="{W}" height="{H}" fill="#050505"/>
<rect width="{W}" height="{H}" fill="url(#dots)"/>
<rect width="{W}" height="{H}" fill="url(#glow)"/>
<rect width="{W}" height="{H}" fill="url(#glow2)"/>
{}
<text x="{}" y="74" {BODY} font-size="21" fill="{DIM}" text-anchor="end">{}</text>
<text x="{}" y="98" {BODY} font-size="15" fill="{FAINT}" text-anchor="end">{}</text>
"##,
		crate::brand::wordmark_nested(M as f32, 46.0, 50.0, INK),
		W - M,
		esc(&format!("{} · {}", t!("Bilgisayarımdaki hız testi"), card_date(R.when))),
		W - M,
		esc(&machine_line(&R.machine)),
	);

	let Second = match (Ours, Explorer) {
		(Some(A), Some(B)) if B > A * 1.05 => with_accent(t!("Dosya Gezgini'nden {x} hızlı açar"), &times(B, A), EMBER),
		(Some(_), Some(_)) => esc(t!("Dosya Gezgini kadar hızlı açar")),
		(Some(A), None) => with_accent(t!("{x} içinde açar"), &ms(A), EMBER),
		_ => String::new(),
	};
	S.push_str(&format!(
		r##"<text x="{M}" y="196" {HEAD} font-size="56" letter-spacing="-1.2" fill="{INK}">{}</text>
<text x="{M}" y="260" {HEAD} font-size="56" letter-spacing="-1.2" fill="{INK}">{Second}</text>
"##,
		esc(folder_phrase(Test)),
	));

	let Longest = Keep.iter().map(|X| X.1).fold(1.0, f64::max);
	let (Lx, Bx, Bw) = (M, M + 200.0, W - 2.0 * M - 200.0 - 110.0);
	S.push_str(&format!(
		r##"<text x="{M}" y="316" {BODY} font-size="16" fill="{FAINT}">{}</text>"##,
		esc(&format!("{} · {} · {}", t!("Klasörün açılması, gerçek hızda"), test_label(Test), t!("kısa olan daha iyi")))
	));
	for (I, (App, V, Shared)) in Keep.iter().enumerate() {
		let Y = 334.0 + I as f64 * 30.0;
		let Len = (V / Longest * Bw).max(8.0);
		let Mine = *App == AppKind::Foldwick;
		S.push_str(&format!(
			r##"<text x="{Lx}" y="{}" {} font-size="18" fill="{}">{}</text><rect x="{Bx}" y="{}" width="{Bw:.0}" height="12" rx="6" fill="#ffffff" fill-opacity="0.04"/><rect x="{Bx}" y="{}" width="{Len:.0}" height="12" rx="6" fill="{}"/><text x="{}" y="{}" {HEAD} font-size="18" fill="{}" text-anchor="end">{}{}</text>"##,
			Y + 15.0,
			if Mine { HEAD } else { BODY },
			if Mine { INK } else { DIM },
			if Mine && *Shared { label_with(app_label(*App), t!("arka planda"), FAINT) } else { label_with_version(app_label(*App), Version(*App).as_deref(), FAINT) },
			Y + 4.0,
			Y + 4.0,
			if Mine { "url(#hot)" } else { "#3a3940" },
			W - M,
			Y + 15.0,
			if Mine { EMBER } else { DIM },
			esc(&ms(*V)),
			if *Shared { " *" } else { "" },
		));
	}

	struct Cell {
		big: String,
		word: &'static str,
		what: String,
		times: String,
	}
	let mut Cells: Vec<Cell> = Vec::new();
	for (V, What) in [(&R.engines.copy_small, t!("10.000 küçük dosya kopyalama")), (&R.engines.unzip, t!("ZIP çıkarma: 10.000 dosya"))] {
		if let Some(V) = V
			&& let (Some(A), Some(B)) = (V.ours_ms, V.windows_ms)
		{
			Cells.push(Cell { big: times(B, A), word: t!("daha hızlı"), what: What.to_string(), times: format!("foldwick {} · Windows {}", ms(A), ms(B)) });
		}
	}
	let Memory = |K: AppKind| Row.and_then(|O| O.apps.iter().find(|A| A.app == K)).and_then(|A| A.median()).filter(|M| M.private_ws > 0).map(|M| M.private_ws);
	if let (Some(A), Some(B)) = (Memory(AppKind::Foldwick), Memory(AppKind::Explorer))
		&& B as f64 > A as f64 * 1.1
	{
		Cells.push(Cell {
			big: mb(A),
			word: "",
			what: t!("bellek, klasör açıkken").to_string(),
			times: format!("{} {}", app_label(AppKind::Explorer), mb(B)),
		});
	}
	let Cells = &Cells[..Cells.len().min(3)];
	let (Cy, Ch) = (500.0, 112.0);
	if !Cells.is_empty() {
		let Cw = (W - 2.0 * M) / Cells.len() as f64;
		S.push_str(&format!(r##"<rect x="{M}" y="{Cy}" width="{}" height="{Ch}" rx="18" fill="#ffffff" fill-opacity="0.035" stroke="#ffffff" stroke-opacity="0.09"/>"##, W - 2.0 * M));
		for (I, C) in Cells.iter().enumerate() {
			let X = M + I as f64 * Cw + 28.0;
			if I > 0 {
				S.push_str(&format!(r##"<line x1="{0}" y1="{1}" x2="{0}" y2="{2}" stroke="#ffffff" stroke-opacity="0.09"/>"##, X - 28.0, Cy + 16.0, Cy + Ch - 16.0));
			}
			let (Num, Sign) = match C.big.strip_suffix('×') {
				Some(N) => (N.to_string(), "×"),
				None => (C.big.clone(), ""),
			};
			let Digits = match Num.split_once('.') {
				Some((A, B)) => format!("{}</tspan><tspan {HEAD} font-size=\"40\">.</tspan><tspan {NUM} font-size=\"46\">{}", esc(A), esc(B)),
				None => esc(&Num),
			};
			S.push_str(&format!(
				r##"<text x="{X}" y="{}" fill="{EMBER}"><tspan {NUM} font-size="46">{}</tspan><tspan {HEAD} font-size="30" dx="3">{Sign}</tspan><tspan {BODY} font-size="19" fill="{DIM}" dx="8">{}</tspan></text><text x="{X}" y="{}" {BODY} font-size="17" fill="{INK}">{}</text><text x="{X}" y="{}" {BODY} font-size="14" fill="{FAINT}">{}</text>"##,
				Cy + 50.0,
				Digits,
				esc(C.word),
				Cy + 76.0,
				esc(&C.what),
				Cy + 97.0,
				esc(&C.times),
			));
		}
	}

	let SharedNote = if Keep.iter().any(|X| X.2) { format!(" · * {}", t!("uygulama zaten çalışıyordu (sıfırdan açılış değil)")) } else { String::new() };
	S.push_str(&format!(
		r##"<text x="{M}" y="{}" {HEAD} font-size="20" fill="{EMBER}">foldwick</text><text x="{}" y="{}" {BODY} font-size="14" fill="{FAINT}" text-anchor="end">{}{}</text></svg>"##,
		H - 34.0,
		W - M,
		H - 34.0,
		esc(t!("Kendi bildirdiği sonuç · ücretsiz ve açık kaynak · Windows")),
		esc(&SharedNote),
	));
	S

}

fn card_date(WhenMs: i64) -> String {
	chrono::DateTime::from_timestamp_millis(WhenMs).map(|D| D.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()).unwrap_or_default()
}

fn label_with(Name: &str, After: &str, Faint: &str) -> String {
	format!("{}<tspan font-size=\"13\" fill=\"{Faint}\" dx=\"6\">{}</tspan>", esc(Name), esc(After))
}

fn label_with_version(Name: &str, Version: Option<&str>, Faint: &str) -> String {
	match Version {
		Some(V) if Name.chars().count() + V.chars().count() <= 22 => format!("{}<tspan font-size=\"13\" fill=\"{Faint}\" dx=\"6\">{}</tspan>", esc(Name), esc(V)),
		_ => esc(Name),
	}
}

fn hwnd(Window: &Window) -> Option<isize> {

	use raw_window_handle::{HasWindowHandle, RawWindowHandle};
	match HasWindowHandle::window_handle(Window).map(|H| H.as_raw()) {
		Ok(RawWindowHandle::Win32(H)) => Some(H.hwnd.get()),
		_ => None,
	}

}

fn note(Msg: &str, Cx: &mut App) {

	state(Cx).note = Some((Msg.to_string(), Instant::now()));
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(2600)).await;
		Cx.update(|Cx| Cx.refresh_windows());
	})
	.detach();

}

fn copy_picture(Window: &Window, Cx: &mut App) {

	let Some(R) = state(Cx).results.clone() else { return };
	let Owner = hwnd(Window);
	let Svg = card_svg(&R);
	Cx.spawn(async move |Cx| {
		let Pic = Cx.background_executor().spawn(async move { fw_win::bench::render_card(&Svg, 1.0, crate::brand::FONTS) }).await;
		let _ = Cx.update(|Cx| match Pic {
			Ok(Pic) => {
				let Path = crate::bench::bench_dir().join("foldwick-speed-test.png");
				let _ = std::fs::write(&Path, &Pic.png);
				#[cfg(windows)]
				let IsOk = Owner.is_some_and(|H| fw_win::clipboard::set_image(windows::Win32::Foundation::HWND(H as *mut _), Pic.width, Pic.height, &Pic.rgba, &Pic.png).is_ok());
				#[cfg(not(windows))]
				let IsOk = fw_win::clipboard::set_image(Owner.unwrap_or(0), Pic.width, Pic.height, &Pic.rgba, &Pic.png).is_ok();
				note(if IsOk { t!("Sonuç kartı panoya kopyalandı") } else { t!("Panoya kopyalanamadı") }, Cx);
			}
			Err(E) => {
				log::warn!("bench card: {E:#}");
				note(t!("Kart çizilemedi"), Cx);
			}
		});
	})
	.detach();

}

fn save_picture(Cx: &mut App) {

	let Some(R) = state(Cx).results.clone() else { return };
	let Svg = card_svg(&R);
	std::thread::spawn(move || {
		let Ok(Pic) = fw_win::bench::render_card(&Svg, 1.0, crate::brand::FONTS) else { return };
		let Dir = fw_win::known::KnownFolder::Downloads.path().unwrap_or_else(std::env::temp_dir);
		let Path = fw_win::fileops::unique_name(&Dir, "foldwick speed test", ".png");
		if std::fs::write(&Path, &Pic.png).is_ok() {
			let _ = fw_win::shell::open(&Path);
		}
	});
	note(t!("Kart İndirilenler klasörüne kaydedildi"), Cx);

}

fn copy_text(Window: &Window, Cx: &mut App) {

	let _ = Window;
	let Some(R) = state(Cx).results.clone() else { return };
	Cx.write_to_clipboard(ClipboardItem::new_string(summary_text(&R)));
	note(t!("Sonuçlar panoya kopyalandı"), Cx);

}

fn button(Id: impl Into<ElementId>, P: &Palette, icon: L, Label: impl Into<SharedString>, Primary: bool, Run: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
	h_flex()
		.id(Id)
		.h(px(32.))
		.px_3()
		.gap_2()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.text_sm()
		.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text).hover(|S| S.opacity(0.9)))
		.when(!Primary, |D| D.bg(P.hover).border_1().border_color(P.border).hover(|S| S.bg(P.pressed)))
		.active(|S| S.opacity(0.8))
		.child(Icon::new(icon).size(icon::SM))
		.child(Label.into())
		.on_click(move |_, Window, Cx| Run(Window, Cx))
		.into_any_element()
}

fn shell(P: &Palette) -> Div {
	v_flex().w_full().rounded(theme::RADIUS).bg(P.hover).border_1().border_color(P.border)
}

pub fn page(P: &Palette, Cx: &mut App) -> Vec<AnyElement> {

	let St = state(Cx);
	let Running = St.running.is_some();
	let mut Out = Vec::new();

	let Machine = St.machine.as_ref().map(machine_line).unwrap_or_default();
	let mut Chips = h_flex().gap_2().flex_wrap().child(chip(P, "bench-app-rf", "foldwick", true, true, |_| {}));
	let Installed: Vec<AppKind> = St.detected.iter().map(|A| A.kind).collect();
	for Kind in [AppKind::Explorer, AppKind::Files, AppKind::FilePilot, AppKind::Arke, AppKind::ExplorerPlusPlus, AppKind::DoubleCommander, AppKind::Sigma] {
		let Here = Installed.contains(&Kind);
		let On = Here && !St.off.contains(&Kind);
		let Label = if Here { app_label(Kind).to_string() } else { format!("{} · {}", app_label(Kind), t!("kurulu değil")) };
		Chips = Chips.child(chip(P, ("bench-app", Kind as usize), &Label, On, !Here || Running, move |Cx| {
			let Off = &mut state(Cx).off;
			if !Off.remove(&Kind) {
				Off.insert(Kind);
			}
		}));
	}
	let Action = if Running {
		button("bench-stop", P, L::X, t!("Durdur"), false, |_, Cx| {
			if let Some((_, C)) = &state(Cx).running {
				C.store(true, Ordering::Relaxed);
			}
		})
	} else {
		button("bench-start", P, L::Play, if St.results.is_some() { t!("Yeniden çalıştır") } else { t!("Testi başlat") }, true, |_, Cx| start(Cx))
	};
	let mut Intro = v_flex()
		.p_4()
		.gap_3()
		.child(
			h_flex()
				.gap_3()
				.items_center()
				.child(Icon::new(L::Gauge).size(px(22.)).text_color(P.accent))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.child(div().font_weight(FontWeight::SEMIBOLD).child(t!("Bu bilgisayarda hız testi")))
						.child(div().text_xs().text_color(P.text_secondary).child(if Machine.is_empty() { t!("Bilgisayar okunuyor…").to_string() } else { Machine })),
				)
				.child(Action),
		)
		.child(Chips)
		.child(div().text_xs().text_color(P.text_secondary).child(t!(
			"Her uygulama aynı klasörleri sırayla açar; süre, işlemci ve bellek ölçülür. Test sırasında diğer uygulamaların pencereleri açılıp kapanır: fareye ve klavyeye dokunmayın. Yaklaşık 5–10 dakika sürer; test dosyaları ilk seferde hazırlanır (~1,3 GB, yerel uygulama verisinde)."
		)));
	if Running {
		let (Frac, Label) = match &St.progress {
			Some(Progress::Step { i: I, n: N, label: Label }) => (*I as f32 / (*N).max(1) as f32, format!("{} {I}/{N} · {Label}", t!("Adım"))),
			Some(Progress::Preparing(What, F)) => (*F * 0.05, format!("{} {What}", t!("Test dosyaları hazırlanıyor:"))),
			None => (0.0, t!("Başlıyor…").to_string()),
		};
		Intro = Intro.child(
			v_flex()
				.gap_1p5()
				.child(div().h(px(4.)).w_full().rounded_full().bg(P.divider).child(div().h_full().w(relative(Frac.clamp(0.01, 1.0))).rounded_full().bg(P.accent)))
				.child(div().text_xs().text_color(P.text_secondary).child(Label)),
		);
	}
	if let Some(E) = &St.error {
		Intro = Intro.child(div().text_sm().text_color(P.danger).child(format!("{} {E}", t!("Test tamamlanamadı:"))));
	}
	Out.push(shell(P).child(Intro).into_any_element());

	let Some(R) = St.results.clone() else { return Out };
	let Race = St.race;
	let Elapsed = St.replay.elapsed().as_secs_f64() * 1000.0;
	let NoteText = St.note.as_ref().filter(|N| N.1.elapsed() < Duration::from_millis(2500)).map(|N| N.0.clone());
	Out.push(race_card(P, &R, Race, Elapsed));
	if !Cx.global::<Settings>().run_in_background {
		Out.push(
			h_flex()
				.gap_3()
				.items_center()
				.px_4()
				.py_3()
				.rounded(theme::RADIUS)
				.border_1()
				.border_color(P.border)
				.bg(P.hover)
				.child(Icon::new(L::Zap).size(icon::MD).text_color(P.accent))
				.child(div().flex_1().min_w_0().text_sm().text_color(P.text).child(t!(
					"Arka planda çalışma sizde kapalı, bu yüzden foldwick'iniz klasörleri bu testteki \"foldwick, arka planda\" satırından yavaş açıyor. Açarsanız o hızda açar."
				)))
				.child(crate::settings_view::button("bench-background-on", P, t!("Aç"), |_, Cx| {
					crate::settings::update(Cx, |S| S.run_in_background = true)
				}))
				.into_any_element(),
		);
	}
	Out.push(table_card(P, &R));
	if let Some(E) = engines_card(P, &R) {
		Out.push(E);
	}
	Out.push(share_card(P, NoteText));
	Out.push(
		h_flex()
			.pt_1()
			.gap_2()
			.text_xs()
			.text_color(P.text_tertiary)
			.child(div().flex_1().min_w_0().child(t!(
				"Ortanca değerler (3 çalıştırma, ısınma turu sayılmaz). Süre: uygulama başlatıldığından pencere içeriği 500 ms boyunca değişmeyene dek. * işaretli değerlerde uygulama zaten çalışıyordu: işlemci pencere açıldıktan sonrasını, bellek tüm süreci gösterir. Bellek, Görev Yöneticisi'nin gösterdiği değerdir."
			)))
			.child(
				div()
					.id("bench-delete")
					.cursor_pointer()
					.text_color(P.accent)
					.hover(|S| S.underline())
					.child(t!("Test dosyalarını sil"))
					.on_click(|_, _, Cx| {
						std::thread::spawn(|| {
							let _ = crate::bench::delete_test_files();
						});
						state(Cx).results = None;
						Cx.refresh_windows();
					}),
			)
			.into_any_element(),
	);
	Out

}

fn chip(P: &Palette, Id: impl Into<ElementId>, Label: &str, On: bool, Locked: bool, Toggle: impl Fn(&mut App) + 'static) -> AnyElement {
	h_flex()
		.id(Id)
		.h(px(28.))
		.px_3()
		.gap_1p5()
		.items_center()
		.rounded_full()
		.border_1()
		.text_sm()
		.when(On, |D| D.bg(P.selection).border_color(P.accent))
		.when(!On, |D| D.border_color(P.border).text_color(P.text_secondary))
		.when(!Locked, |D| D.hover(|S| S.bg(P.pressed)).on_click(move |_, _, Cx| {
			Toggle(Cx);
			Cx.refresh_windows();
		}))
		.when(On, |D| D.child(Icon::new(L::Check).size(icon::XS).text_color(P.accent)))
		.child(Label.to_string())
		.into_any_element()
}

fn race_card(P: &Palette, R: &Results, Race: OpenTest, Elapsed: f64) -> AnyElement {

	let mut Tabs = h_flex().gap_1().flex_wrap();
	for (I, O) in R.open.iter().enumerate() {
		let T = O.test;
		let On = T == Race;
		Tabs = Tabs.child(
			div()
				.id(("bench-tab", I))
				.px_3()
				.h(px(28.))
				.flex()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.text_sm()
				.when(On, |D| D.bg(P.selection).text_color(P.text))
				.when(!On, |D| D.text_color(P.text_secondary).hover(|S| S.bg(P.pressed)))
				.child(test_label(T))
				.on_click(move |_, _, Cx| replay(T, Cx)),
		);
	}
	let O = R.open.iter().find(|O| O.test == Race);
	let Rows: Vec<(AppKind, Option<OpenResult>, Option<String>)> =
		O.map(|O| O.apps.iter().map(|A| (A.app, A.median().cloned(), A.error.clone())).collect()).unwrap_or_default();
	let Longest = Rows.iter().filter_map(|R| R.1.as_ref().map(|M| M.settled_ms)).fold(1.0, f64::max);
	let Best = Rows.iter().filter_map(|R| R.1.as_ref().map(|M| M.settled_ms)).fold(f64::MAX, f64::min);
	let mut Lanes = v_flex().gap_3();
	for (App, M, Failure) in Rows {
		let (Track, Value): (AnyElement, String) = match (&M, Failure) {
			(Some(M), _) => {
				let Shown = Elapsed.min(M.settled_ms);
				let Done = Elapsed >= M.settled_ms;
				let TotalDots = (Longest / 20.0f64).ceil().max(1.0);
				let Lit = (Shown / 20.0f64).ceil();
				let Frac = (Lit / TotalDots).clamp(0.0, 1.0) as f32;
				let Color = if App == AppKind::Foldwick { P.accent } else { P.text_secondary };
				(
					div().h(px(8.)).w_full().rounded_full().bg(P.divider).child(div().h_full().w(relative(Frac.max(0.005))).rounded_full().bg(Color)).into_any_element(),
					if Done { format!("{}{}", ms(M.settled_ms), if M.shared { " *" } else { "" }) } else { t!("Listeleniyor…").to_string() },
				)
			}
			(None, Some(_)) => (div().text_xs().text_color(P.text_tertiary).child(t!("ölçülemedi")).into_any_element(), "—".into()),
			_ => (div().into_any_element(), "—".into()),
		};
		let Winner = M.as_ref().is_some_and(|M| M.settled_ms == Best && Elapsed >= M.settled_ms);
		Lanes = Lanes.child(
			h_flex()
				.gap_3()
				.items_center()
				.child(div().w(px(120.)).flex_shrink_0().text_sm().truncate().child(row_label(App, M.as_ref().is_some_and(|M| M.shared))))
				.child(div().flex_1().min_w_0().child(Track))
				.child(
					div()
						.w(px(96.))
						.flex_shrink_0()
						.text_sm()
						.text_right()
						.font_weight(if Winner { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
						.text_color(if Winner { P.accent } else { P.text })
						.child(Value),
				),
		);
	}
	shell(P)
		.p_4()
		.gap_4()
		.child(
			h_flex()
				.gap_3()
				.items_center()
				.child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(t!("Klasörün açılması, gerçek hızda")))
				.child(button("bench-replay", P, L::RotateCcw, t!("Tekrar oynat"), false, move |_, Cx| replay(Race, Cx))),
		)
		.child(Tabs)
		.child(Lanes)
		.into_any_element()

}

fn table_card(P: &Palette, R: &Results) -> AnyElement {

	let mut List = v_flex();
	for (I, O) in R.open.iter().enumerate() {
		let Best = O.apps.iter().filter_map(|A| A.median().map(|M| M.settled_ms)).fold(f64::MAX, f64::min);
		let mut Block = v_flex().px_4().py_3().gap_1p5().when(I > 0, |D| D.border_t_1().border_color(P.divider)).child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(test_label(O.test)));
		for A in &O.apps {
			let (Time, Cost, Winner) = match (A.median(), &A.error) {
				(Some(M), _) => {
					let Mem = if M.private_ws > 0 { mb(M.private_ws) } else if M.private > 0 { mb(M.private) } else { mb(M.ram) };
					(
						format!("{}{}{}", ms(M.settled_ms), if M.shared { " *" } else { "" }, if M.timed_out { " ⏱" } else { "" }),
						format!("{} {} · {} {}", t!("işlemci"), ms(M.cpu_ms), t!("bellek"), Mem),
						M.settled_ms == Best,
					)
				}
				(None, Some(E)) => ("—".to_string(), format!("{} ({})", t!("ölçülemedi"), E.chars().take(60).collect::<String>()), false),
				_ => ("—".to_string(), String::new(), false),
			};
			Block = Block.child(
				h_flex()
					.gap_3()
					.items_center()
					.child(div().w(px(112.)).flex_shrink_0().text_sm().text_color(P.text_secondary).truncate().child(row_label(A.app, A.median().is_some_and(|M| M.shared))))
					.child(
						div()
							.w(px(84.))
							.flex_shrink_0()
							.text_sm()
							.font_weight(if Winner { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
							.text_color(if Winner { P.accent } else { P.text })
							.child(Time),
					)
					.child(div().flex_1().min_w_0().text_xs().text_color(P.text_tertiary).child(Cost)),
			);
		}
		List = List.child(Block);
	}
	shell(P)
		.child(h_flex().px_4().pt_4().pb_1().child(div().font_weight(FontWeight::SEMIBOLD).child(t!("Ayrıntılar: süre, işlemci ve bellek"))))
		.child(List)
		.into_any_element()

}

fn engines_card(P: &Palette, R: &Results) -> Option<AnyElement> {

	let E = &R.engines;
	let mut Rows: Vec<(String, String, String, String)> = Vec::new();
	let Cost = |Ours: (Option<f64>, Option<f64>), Theirs: Option<(Option<f64>, Option<f64>, &str)>| -> String {
		let mb = |M: f64| format!("+{M:.0} MB");
		let mut Parts = Vec::new();
		if let Some(C) = Ours.0 {
			let mut S = format!("{}: foldwick {}", t!("işlemci süresi"), ms(C));
			if let Some((Some(Tc), _, Name)) = Theirs {
				S.push_str(&format!(" · {Name} {}", ms(Tc)));
			}
			Parts.push(S);
		}
		if let Some(M) = Ours.1 {
			let mut S = format!("{}: {}", t!("bellek"), mb(M));
			if let Some((_, Some(Tm), _)) = Theirs {
				S.push_str(&format!(" · {}", mb(Tm)));
			}
			Parts.push(S);
		}
		Parts.join(" · ")
	};
	let mut Versus = |Label: &str, V: &Option<crate::bench::Versus>, WindowsName: &str| {
		let Some(V) = V else { return };
		let Usage = Cost((V.ours_cpu_ms, V.ours_mb), Some((V.windows_cpu_ms, V.windows_mb, WindowsName)));
		let (Some(A), Some(B)) = (V.ours_ms, V.windows_ms) else {
			if let Some(A) = V.ours_ms {
				Rows.push((Label.to_string(), format!("foldwick {}", ms(A)), String::new(), Usage));
			}
			return;
		};
		let Verdict = if (A - B).abs() <= A.max(B) * 0.1 {
			t!("aynı hızda").to_string()
		} else if B > A {
			t!("{x} daha hızlı").replace("{x}", &times(B, A))
		} else {
			t!("{x} daha yavaş").replace("{x}", &times(A, B))
		};
		Rows.push((Label.to_string(), format!("foldwick {} · {WindowsName} {}", ms(A), ms(B)), Verdict, Usage));
	};
	Versus(t!("Kopyalama: 10.000 küçük dosya"), &E.copy_small, "Windows");
	Versus(t!("Kopyalama: 1 GB'lık tek dosya"), &E.copy_big, "Windows");
	Versus(t!("ZIP çıkarma: 10.000 dosya"), &E.unzip, "Windows");
	Versus(t!("Geri Dönüşüm Kutusu: 10.000 dosyalık klasör"), &E.recycle, "Windows");
	Versus(t!("Kalıcı silme: 10.000 dosyalık klasör"), &E.delete, "Windows");
	Versus(t!("Aynı sürücüde taşıma: 10.000 dosya"), &E.move_files, "Windows");
	if let Some(S) = E.search_ms {
		let Rate = E.search_entries as f64 / (S / 1000.0).max(0.001);
		let Usage = Cost((E.search_cpu_ms, E.search_mb), None);
		Rows.push((t!("Alt klasörlerde arama").to_string(), format!("{} {} · {}", count(E.search_entries), t!("öğe"), ms(S)), t!("saniyede {n} öğe").replace("{n}", &count(Rate as u64)), Usage));
	}
	if Rows.is_empty() {
		return None;
	}
	let mut List = v_flex();
	for (I, (Label, Detail, Verdict, Usage)) in Rows.into_iter().enumerate() {
		List = List.child(
			v_flex()
				.px_4()
				.py_3()
				.gap_1()
				.when(I > 0, |D| D.border_t_1().border_color(P.divider))
				.child(
					h_flex()
						.gap_3()
						.items_center()
						.child(div().flex_1().min_w_0().text_sm().font_weight(FontWeight::MEDIUM).child(Label))
						.when(!Verdict.is_empty(), |D| D.child(div().flex_shrink_0().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(P.accent).child(Verdict))),
				)
				.child(div().text_sm().text_color(P.text_secondary).child(Detail))
				.when(!Usage.is_empty(), |D| D.child(div().text_xs().text_color(P.text_tertiary).child(Usage))),
		);
	}
	Some(
		shell(P)
			.child(h_flex().px_4().pt_4().pb_1().child(div().font_weight(FontWeight::SEMIBOLD).child(t!("foldwick motorları ve Windows"))))
			.child(List)
			.into_any_element(),
	)

}

fn share_card(P: &Palette, NoteText: Option<String>) -> AnyElement {
	shell(P)
		.p_4()
		.gap_3()
		.child(
			h_flex()
				.gap_3()
				.items_center()
				.child(Icon::new(L::Share2).size(icon::XL).text_color(P.accent))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.child(div().font_weight(FontWeight::SEMIBOLD).child(t!("Arkadaşlarına öner")))
						.child(div().text_sm().text_color(P.text_secondary).child(t!("Sonuç kartını paylaş: bilgisayarının özellikleri ve süreler tek bir görselde."))),
				)
				.children(NoteText.map(|N| div().text_sm().text_color(P.accent).child(N))),
		)
		.child(
			h_flex()
				.gap_2()
				.flex_wrap()
				.child(button("bench-copy-card", P, L::Image, t!("Kartı kopyala"), true, |W, Cx| copy_picture(W, Cx)))
				.child(button("bench-save-card", P, L::Download, t!("Kartı kaydet"), false, |_, Cx| save_picture(Cx)))
				.child(button("bench-copy-text", P, L::Copy, t!("Metni kopyala"), false, |W, Cx| copy_text(W, Cx))),
		)
		.into_any_element()
}

#[cfg(test)]
mod tests {
	#[test]
	#[ignore]
	fn background_row() {

		let Last = crate::bench::bench_dir().join("results.json");
		let Kept = std::fs::read(&Last).ok();
		let Warm = crate::bench::foldwick_warm_app();
		let Plan = crate::bench::Plan { apps: vec![crate::bench::foldwick_app(), Warm.clone()], open: vec![crate::bench::OpenTest::Files10k], copy: false, engines: false };
		let R = crate::bench::run(&Plan, &|_| {}, &std::sync::atomic::AtomicBool::new(false)).unwrap();
		match Kept {
			Some(B) => std::fs::write(&Last, B).unwrap(),
			None => {
				let _ = std::fs::remove_file(&Last);
			}
		}
		for A in &R.open[0].apps {
			let Runs: Vec<String> = A.runs.iter().map(|X| format!("{:.0}{}", X.settled_ms, if X.shared { "*" } else { "" })).collect();
			eprintln!("{:?} {:?}: median {:?} ms, runs [{}] {:?}", A.app, A.version, A.median().map(|m| m.settled_ms.round()), Runs.join(", "), A.error);
		}
		let (Cold, Hot) = (&R.open[0].apps[0], &R.open[0].apps[1]);
		assert!(Cold.median().is_some_and(|m| !m.shared), "from scratch");
		assert!(Hot.runs.iter().all(|m| m.shared) && !Hot.runs.is_empty(), "every background run handed over to the copy");
		let Pid = Hot.runs[0].pid;
		std::thread::sleep(std::time::Duration::from_millis(500));
		assert!(std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {Pid}"), "/NH"]).output().map(|o| !String::from_utf8_lossy(&o.stdout).contains("foldwick")).unwrap(), "the background copy was ended");
		let Pic = fw_win::bench::render_card(&super::card_svg(&R), 1.0, crate::brand::FONTS).unwrap();
		std::fs::write(std::env::temp_dir().join("fw-bench-card-background.png"), &Pic.png).unwrap();

	}

	#[test]
	#[ignore]
	fn quick_versus() {

		use fw_win::bench::AppKind;
		let Last = crate::bench::bench_dir().join("results.json");
		let Kept = std::fs::read(&Last).ok();
		let mut Apps = vec![crate::bench::foldwick_app(), crate::bench::foldwick_warm_app()];
		Apps.extend(fw_win::bench::detect().into_iter().filter(|A| matches!(A.kind, AppKind::Explorer | AppKind::Arke)));
		let Plan = crate::bench::Plan { apps: Apps, open: vec![crate::bench::OpenTest::Files100k], copy: false, engines: false };
		let R = crate::bench::run(&Plan, &|_| {}, &std::sync::atomic::AtomicBool::new(false)).unwrap();
		match Kept {
			Some(B) => std::fs::write(&Last, B).unwrap(),
			None => {
				let _ = std::fs::remove_file(&Last);
			}
		}
		for A in &R.open[0].apps {
			let Runs: Vec<String> = A.runs.iter().map(|X| format!("{:.0}{}", X.settled_ms, if X.shared { "*" } else { "" })).collect();
			eprintln!("{:?} {:?}: median {:?} ms, memory {:?} MB, runs [{}] {:?}", A.app, A.version, A.median().map(|m| m.settled_ms.round()), A.median().map(|m| m.private_ws >> 20), Runs.join(", "), A.error);
		}
		let Pic = fw_win::bench::render_card(&super::card_svg(&R), 1.0, crate::brand::FONTS).unwrap();
		std::fs::write(std::env::temp_dir().join("fw-bench-card-quick.png"), &Pic.png).unwrap();

	}

	#[test]
	fn card_renders() {
		for (Name, R) in [("fw-bench-card.png", crate::bench::last_results().filter(|R| !R.open.is_empty())), ("fw-bench-card-sample.png", Some(sample()))] {
			let Some(R) = R else { continue };
			let Pic = fw_win::bench::render_card(&super::card_svg(&R), 1.0, crate::brand::FONTS).unwrap();
			assert_eq!((Pic.width, Pic.height), (1200, 675));
			std::fs::write(std::env::temp_dir().join(Name), &Pic.png).unwrap();
		}
	}

	fn sample() -> crate::bench::Results {

		use crate::bench::{AppRuns, Engines, OpenResults, OpenTest, Results, Versus};
		use fw_win::bench::{AppKind, Machine, OpenResult};
		let Run = |Ms: f64, Mb: u64| OpenResult { settled_ms: Ms, private_ws: Mb << 20, ..Default::default() };
		let Apps = [(AppKind::Foldwick, 211.0, 62), (AppKind::Explorer, 1148.0, 87), (AppKind::DoubleCommander, 1395.0, 140), (AppKind::Arke, 358.0, 64), (AppKind::ExplorerPlusPlus, 14913.0, 226)]
			.into_iter()
			.map(|(App, Ms, Mb)| AppRuns { app: App, runs: vec![Run(Ms, Mb)], error: None, version: None })
			.collect();
		let V = |Ours: f64, Windows: f64| Some(Versus { ours_ms: Some(Ours), windows_ms: Some(Windows), ..Default::default() });
		Results {
			when: 0,
			version: "1.0.7".into(),
			machine: Machine { cpu: "AMD Ryzen 7 9800X3D 8-Core Processor".into(), cores: 16, ram_gb: 32, windows: "Windows 11 Pro (26300)".into(), disk: "SSD".into() },
			open: vec![OpenResults { test: OpenTest::Files100k, apps: Apps }],
			engines: Engines { copy_small: V(1779.0, 19379.0), unzip: V(3231.0, 26216.0), ..Default::default() },
		}

	}

	#[test]
	fn counts_get_separators() {

		let C = super::count(2_330_750);
		assert!(C == "2.330.750" || C == "2,330,750", "{C}");
		assert_eq!(super::count(999), "999");

	}
}
