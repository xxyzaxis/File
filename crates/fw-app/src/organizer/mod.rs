use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::*;
use fw_core::organize::safety::norm;
use fw_core::organize::store::{LoadOutcome, RulesFile};
use fw_core::organize::{FileFact, FileKind, Plan, PlanContext, ProtectedPaths, Rule, Step};

use crate::t;

mod auto;
mod editor;
pub mod page;
mod preview;

pub use fw_win::organize::Record;

#[derive(Debug, Clone)]
pub enum Problem {
	Corrupt { moved_to: Option<PathBuf>, reason: String },
	Unreadable(String),
}

pub struct Organizer {
	pub file: RulesFile,
	pub problem: Option<Problem>,
	blocked: bool,
}
impl Global for Organizer {}

fn file_path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("organizer.json"))
}

fn from_outcome(Outcome: Option<LoadOutcome>) -> (RulesFile, Option<Problem>, bool) {
	match Outcome {
		Some(LoadOutcome::Loaded(F)) => (F, None, false),
		Some(LoadOutcome::Corrupt { moved_to: MovedTo, reason: Reason }) => {
			log::warn!("organizer.json is unreadable ({Reason}); kept as {MovedTo:?}");
			let Blocked = MovedTo.is_none();
			(RulesFile::default(), Some(Problem::Corrupt { moved_to: MovedTo, reason: Reason }), Blocked)
		}
		Some(LoadOutcome::Unreadable { reason: Reason }) => {
			log::warn!("organizer.json cannot be read: {Reason}");
			(RulesFile::default(), Some(Problem::Unreadable(Reason)), true)
		}
		Some(LoadOutcome::Missing) | None => (RulesFile::default(), None, false),
	}
}

pub fn ensure(Cx: &mut App) {

	if Cx.has_global::<Organizer>() {
		return;
	}
	let (File, Problem, Blocked) = from_outcome(file_path().map(|P| RulesFile::load(&P)));
	Cx.set_global(Organizer { file: File, problem: Problem, blocked: Blocked });

}

pub fn init(Cx: &mut App) {

	ensure(Cx);
	if let Some(Pr) = Cx.global::<Organizer>().problem.clone() {
		let Msg = problem_text(&Pr);
		crate::status_center::start(Cx, t!("Dosya düzenleyici").to_string(), move |_| anyhow::bail!("{Msg}"));
	}
	auto::sync(Cx);

}

pub fn problem_text(P: &Problem) -> String {
	match P {
		Problem::Corrupt { moved_to: Some(To), reason: Reason } => format!(
			"{} {} ({}) {}",
			t!("Kural dosyası okunamadı; silinmedi, şuraya taşındı:"),
			To.display(),
			Reason,
			t!("Kurallar boş bir listeyle başlıyor.")
		),
		Problem::Corrupt { moved_to: None, reason: Reason } => format!("{} ({Reason})", t!("Kural dosyası okunamadı ve yan yana alınamadı; kurallar kaydedilmeyecek. foldwick'i yeniden başlatın.")),
		Problem::Unreadable(Reason) => format!("{} ({Reason})", t!("Kural dosyası şu an okunamıyor; yazmak onu ezebileceğinden kurallar kaydedilmeyecek. foldwick'i yeniden başlatın.")),
	}
}

pub fn state(Cx: &mut App) -> &Organizer {

	ensure(Cx);
	Cx.global::<Organizer>()

}

pub fn update(Cx: &mut App, F: impl FnOnce(&mut RulesFile)) {

	ensure(Cx);
	Cx.update_global::<Organizer, _>(|O, _| F(&mut O.file));
	save(Cx);
	auto::sync(Cx);
	Cx.refresh_windows();

}

pub fn dismiss_problem(Cx: &mut App) {

	ensure(Cx);
	Cx.update_global::<Organizer, _>(|O, _| {
		if !O.blocked {
			O.problem = None;
		}
	});
	Cx.refresh_windows();

}

fn save(Cx: &mut App) {

	static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	static WRITTEN: Mutex<u64> = Mutex::new(0);
	let O = Cx.global::<Organizer>();
	if O.blocked {
		return;
	}
	let Snapshot = O.file.clone();
	let Mine = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
	std::thread::spawn(move || {
		let mut Last = WRITTEN.lock().unwrap();
		if *Last > Mine {
			return;
		}
		*Last = Mine;
		if let Some(P) = file_path()
			&& let Err(E) = Snapshot.save(&P)
		{
			log::warn!("organizer.json save: {E}");
		}
	});

}

pub fn now_ms() -> i64 {
	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as i64)
}

pub fn classify(Ext: &str) -> FileKind {

	use crate::icons::Category as C;
	match crate::icons::category_for_ext(Ext) {
		C::Image => FileKind::Image,
		C::Video => FileKind::Video,
		C::Audio => FileKind::Audio,
		C::Archive => FileKind::Archive,
		C::Executable => FileKind::Program,
		C::Document | C::Spreadsheet | C::Pdf | C::Text => FileKind::Document,
		C::Folder | C::Code | C::Other => FileKind::Other,
	}

}

pub fn kind_labels() -> [String; 7] {
	[t!("Resimler"), t!("Videolar"), t!("Sesler"), t!("Belgeler"), t!("Arşivler"), t!("Programlar"), t!("Diğer dosyalar")].map(String::from)
}

pub fn protected() -> ProtectedPaths {

	let mut P = ProtectedPaths::from_env();
	for D in [crate::settings::app_dir(), crate::settings::local_data_dir()].into_iter().flatten() {
		if !P.app_dirs.contains(&D) {
			P.app_dirs.push(D);
		}
	}
	if let Ok(Exe) = std::env::current_exe() {
		P.app_files.push(Exe);
	}
	P

}

pub fn refusal(Protected: &ProtectedPaths, folder: &Path, Subfolders: bool) -> Option<fw_core::organize::Refusal> {
	Protected.refuse(folder, Subfolders).or_else(|| {
		let Real = std::fs::canonicalize(folder).ok()?;
		Protected.refuse(&Real, Subfolders).or_else(|| real_places(Protected).refuse(&Real, Subfolders))
	})
}

fn real_places(P: &ProtectedPaths) -> ProtectedPaths {

	let Real = |X: &PathBuf| std::fs::canonicalize(X).unwrap_or_else(|_| X.clone());
	ProtectedPaths {
		windows: P.windows.as_ref().map(Real),
		program_files: P.program_files.iter().map(Real).collect(),
		user_profile: P.user_profile.as_ref().map(Real),
		app_data: P.app_data.iter().map(Real).collect(),
		app_dirs: P.app_dirs.iter().map(Real).collect(),
		app_files: P.app_files.iter().map(Real).collect(),
	}

}

pub fn home() -> Option<PathBuf> {
	dirs::home_dir()
}

pub fn tr(S: &'static str) -> String {
	crate::i18n::t(S).to_string()
}

pub enum Source {
	Scan { root: PathBuf, subfolders: bool },
	Paths(Vec<PathBuf>),
}

pub fn make_plan(Rules: &[Rule], Source: &Source, Skip: &std::collections::HashSet<String>, Protected: &ProtectedPaths, Cancelled: &dyn Fn() -> bool) -> Plan {

	let mut Rules: Vec<Rule> = Rules.to_vec();
	let mut Resolved: Vec<(u32, String, fw_core::organize::Unusable)> = Vec::new();
	for R in Rules.iter_mut().filter(|R| R.enabled) {
		if Protected.refuse(&R.folder, R.subfolders).is_none()
			&& let Some(Why) = refusal(Protected, &R.folder, R.subfolders)
		{
			Resolved.push((R.id, R.name.clone(), fw_core::organize::Unusable::Refused(Why)));
			R.enabled = false;
		}
	}
	let mut Facts: Vec<FileFact> = match Source {
		Source::Scan { root: Root, subfolders: Subfolders } if refusal(Protected, Root, *Subfolders).is_none() => fw_win::organize::scan(Root, *Subfolders, classify, Protected, Cancelled),
		Source::Scan { .. } => Vec::new(),
		Source::Paths(Paths) => fw_win::organize::facts_for_paths(Paths, classify),
	};
	if !Skip.is_empty() {
		Facts.retain(|F| !Skip.contains(&norm(&F.path)));
	}
	let mut plan = plan_facts(&Rules, &Facts, Protected);
	plan.unusable.extend(Resolved);
	plan

}

pub fn plan_facts(Rules: &[Rule], Facts: &[FileFact], Protected: &ProtectedPaths) -> Plan {

	let Exists = |P: &Path| fw_win::organize::exists(P);
	let mut Ctx = PlanContext::new(now_ms(), classify, &Exists, Protected);
	Ctx.kind_labels = kind_labels();
	fw_core::organize::plan(Rules, Facts, &Ctx)

}

pub fn blank_rule(folder: PathBuf) -> Rule {
	Rule { folder, action: fw_core::organize::Action::MoveTo { folder: PathBuf::new() }, ..Rule::default() }
}

pub fn starter_rule() -> Rule {

	use fw_core::organize::{Action, Condition};
	let Pictures = dirs::picture_dir().or_else(|| home().map(|H| H.join("Pictures"))).unwrap_or_default();
	Rule {
		name: t!("İndirilenler: resimler Resimler klasörüne").to_string(),
		folder: dirs::download_dir().or_else(|| home().map(|H| H.join("Downloads"))).unwrap_or_default(),
		conditions: vec![Condition::Kind { kinds: vec![FileKind::Image] }],
		action: Action::MoveToTemplate { template: Pictures.join(r"{year}\{month}").to_string_lossy().into_owned() },
		..Rule::default()
	}

}

pub fn rules_of_folder(File: &RulesFile, Dir: &Path) -> Vec<Rule> {

	let D = norm(Dir);
	File.rules.iter().filter(|R| R.enabled && norm(&R.folder) == D).cloned().collect()

}

pub fn has_rules_for(Dir: &Path, Cx: &mut App) -> bool {
	!rules_of_folder(&state(Cx).file, Dir).is_empty()
}

#[derive(Clone)]
enum Layer {
	Preview(Entity<preview::PreviewView>),
	Editor(Entity<editor::EditorView>),
}

#[derive(Clone)]
struct Host(Option<(AnyWindowHandle, Layer, Option<FocusHandle>)>);
impl Global for Host {}

fn open_layer(Layer: Layer, Restore: Option<FocusHandle>, Window: &mut Window, Cx: &mut App) {

	Cx.set_global(Host(Some((Window.window_handle(), Layer, Restore))));
	Window.refresh();

}

pub fn close(Window: &mut Window, Cx: &mut App) {

	let Some(Some((_, _, Restore))) = Cx.try_global::<Host>().map(|H| H.0.clone()) else { return };
	Cx.set_global(Host(None));
	if let Some(F) = Restore {
		Window.focus(&F, Cx);
	}
	Window.refresh();

}

pub fn overlay(Window: &Window, Cx: &App) -> Option<AnyElement> {

	let (Handle, Layer, _) = Cx.try_global::<Host>()?.0.as_ref()?;
	if *Handle != Window.window_handle() {
		return None;
	}
	Some(match Layer {
		Layer::Preview(E) => E.clone().into_any_element(),
		Layer::Editor(E) => E.clone().into_any_element(),
	})

}

pub fn is_open(Window: &Window, Cx: &App) -> bool {
	Cx.try_global::<Host>().and_then(|H| H.0.as_ref()).is_some_and(|(Handle, _, _)| *Handle == Window.window_handle())
}

pub fn edit_rule(Id: Option<u32>, Start: Option<Rule>, Window: &mut Window, Cx: &mut App) {

	ensure(Cx);
	let Restore = Window.focused(Cx);
	let rule = Id.and_then(|Id| Cx.global::<Organizer>().file.rule(Id).cloned()).or(Start);
	let View = Cx.new(|Cx| editor::EditorView::new(rule, Window, Cx));
	open_layer(Layer::Editor(View), Restore, Window, Cx);

}

pub fn organize_folder(Dir: PathBuf, Window: &mut Window, Cx: &mut App) {

	ensure(Cx);
	let Rules = rules_of_folder(&Cx.global::<Organizer>().file, &Dir);
	if Rules.is_empty() {
		let D = Dir.clone();
		let Key = norm(&Dir);
		let SwitchedOff = Cx.global::<Organizer>().file.rules.iter().any(|R| norm(&R.folder) == Key);
		let (Title, Body) = if SwitchedOff {
			(t!("Bu klasörün açık kuralı yok"), t!("Ayarlar'dan bu klasörün kurallarından birini açın ya da yeni bir kural ekleyin."))
		} else {
			(t!("Bu klasör için kural yok"), t!("Dosyalarını kurallara göre düzenlemek için bu klasöre bir kural ekleyin."))
		};
		crate::prompt::show(
			Title,
			Some(Body.to_string()),
			None,
			vec![
				crate::prompt::Button::new(t!("Kural ekle"), crate::prompt::Kind::Primary, move |_, Window, Cx| {
					let starter = blank_rule(D.clone());
					Window.defer(Cx, move |Window, Cx| edit_rule(None, Some(starter), Window, Cx));
					Ok(())
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);
		return;
	}
	let Subfolders = Rules.iter().any(|R| R.subfolders);
	let Title = fw_core::history::display_name(&Dir);
	open_preview(Title, Rules, Source::Scan { root: Dir, subfolders: Subfolders }, Window, Cx);

}

pub fn run_rule_now(Id: u32, Window: &mut Window, Cx: &mut App) {

	ensure(Cx);
	let Some(mut rule) = Cx.global::<Organizer>().file.rule(Id).cloned() else { return };
	rule.enabled = true;
	let (Root, Sub, Title) = (rule.folder.clone(), rule.subfolders, rule.name.clone());
	open_preview(Title, vec![rule], Source::Scan { root: Root, subfolders: Sub }, Window, Cx);

}

fn open_preview(Title: String, Rules: Vec<Rule>, Source: Source, Window: &mut Window, Cx: &mut App) {

	let Restore = Window.focused(Cx);
	let View = Cx.new(|Cx| preview::PreviewView::new(Title, Rules, Source, Window, Cx));
	open_layer(Layer::Preview(View), Restore, Window, Cx);

}

pub fn not_a_folder(Window: &mut Window, Cx: &mut App) {
	crate::prompt::show(
		t!("Bu konum bir klasör değil"),
		Some(t!("Dosyalarını kurallara göre düzenlemek için bir klasör açın.").to_string()),
		None,
		vec![crate::prompt::Button::new(t!("Tamam"), crate::prompt::Kind::Primary, |_, _, _| Ok(()))],
		Window,
		Cx,
	);
}

pub type Finished = Box<dyn FnOnce(&fw_win::organize::Report, &mut App)>;

pub struct RunSpec {
	pub steps: Vec<Step>,
	pub automatic: bool,
	pub label: String,
	pub on_finished: Option<Finished>,
}

pub fn start_run(Spec: RunSpec, Cx: &mut App) {

	let RunSpec { steps: Steps, automatic: Automatic, label: Label, on_finished: OnFinished } = Spec;
	if Steps.is_empty() {
		return;
	}
	let Result: Arc<Mutex<Option<fw_win::organize::Report>>> = Arc::default();
	let Shared = Result.clone();
	let IdCell = Rc::new(Cell::new(0u64));
	let IdForDone = IdCell.clone();
	let Title = format!("{} {Label}", t!("Dosyalar düzenleniyor:"));
	let Id = crate::status_center::start_with_id(
		Cx,
		Title,
		move |T| {
			let Recycler = fw_win::organize::ShellRecycler { tracker: T.clone() };
			let Opts = if Automatic { fw_win::organize::RunOptions::automatic(now_ms()) } else { fw_win::organize::RunOptions::manual(now_ms()) };
			let Progress = |Done: usize, Total: usize, Name: &str| (T.on_progress)(Total as u32, Done as u32, (!Name.is_empty()).then(|| Name.to_string()));
			let Rep = fw_win::organize::run(&Steps, &Opts, &Recycler, &Progress, &T.cancel);
			if Rep.record.count() > 0 && !Automatic {
				crate::undo::push(crate::undo::UndoOp::Organized { rec: Rep.record.clone() });
			}
			let Cancelled = Rep.cancelled;
			let Failed = Rep.failed.clone();
			*Shared.lock().unwrap() = Some(Rep);
			if let Some(First) = Failed.first() {
				for F in &Failed {
					log::warn!("organizer: {}: {}", F.path.display(), F.message);
				}
				let Count = plural(Failed.len(), t!("1 dosya düzenlenemedi"), t!("{n} dosya düzenlenemedi"));
				anyhow::bail!("{Count} · {}: {}", First.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), First.message);
			}
			Ok(!Cancelled)
		},
		Some(Box::new(move |_ok, Cx| {
			let Some(Rep) = Result.lock().unwrap().take() else { return };
			finish(IdForDone.get(), &Rep, Automatic, Cx);
			if let Some(F) = OnFinished {
				F(&Rep, Cx);
			}
		})),
	);
	IdCell.set(Id);

}

fn result_title(Rep: &fw_win::organize::Report) -> String {

	let N = Rep.record.count();
	let mut Parts = vec![plural(N, t!("1 dosya düzenlendi"), t!("{n} dosya düzenlendi"))];
	let Skipped = Rep.skipped.iter().filter(|S| !S.why.retry_later()).count();
	if Skipped > 0 {
		Parts.push(plural(Skipped, t!("1 dosya atlandı"), t!("{n} dosya atlandı")));
	}
	let Waiting = Rep.deferred_by_cap + Rep.retry_later().len();
	if Waiting > 0 {
		Parts.push(plural(Waiting, t!("1 dosya sonraki çalıştırmada"), t!("{n} dosya sonraki çalıştırmada")));
	}
	Parts.join(" · ")

}

pub fn plural(N: usize, One: impl AsRef<str>, Many: impl AsRef<str>) -> String {
	if N == 1 { One.as_ref().to_string() } else { Many.as_ref().replace("{n}", &N.to_string()) }
}

fn finish(Id: u64, Rep: &fw_win::organize::Report, Automatic: bool, Cx: &mut App) {

	if Automatic && Rep.record.count() == 0 && Rep.failed.is_empty() {
		crate::status_center::remove(Cx, Id);
		return;
	}
	let Title = result_title(Rep);
	let Rec = Rep.record.clone();
	let action: Option<crate::status_center::ResultAction> = (Rec.count() > 0).then(|| -> crate::status_center::ResultAction {
		let Title = Title.clone();
		let Run: Rc<dyn Fn(&mut App)> = Rc::new({
			let Rec = Rec.clone();
			move |Cx: &mut App| undo_from_row(Rec.clone(), Id, Title.clone(), Cx)
		});
		(t!("Geri al").to_string(), Run)
	});
	crate::status_center::set_result(Cx, Id, Some(Title), action);
	if !Automatic && (!Rep.failed.is_empty() || !Rep.skipped.is_empty()) {
		let List: Vec<String> = Rep.failed.iter().take(12).map(|F| format!("{}: {}", F.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), crate::i18n::td(&F.message))).collect();
		let More = Rep.failed.len().saturating_sub(12);
		let mut Text = List.join("\n");
		if More > 0 {
			Text.push_str(&format!("\n+{More}"));
		}
		for Line in skipped_lines(&Rep.skipped) {
			if !Text.is_empty() {
				Text.push('\n');
			}
			Text.push_str(&Line);
		}
		let Title = if Rep.failed.is_empty() { t!("Bazı dosyalar atlandı") } else { t!("Bazı dosyalar düzenlenemedi") };
		if let Some(W) = Cx.active_window() {
			let _ = W.update(Cx, |_, Window, Cx| {
				crate::prompt::show(Title, Some(Text), None, vec![crate::prompt::Button::new(t!("Tamam"), crate::prompt::Kind::Primary, |_, _, _| Ok(()))], Window, Cx);
			});
		}
	}

}

pub fn skipped_lines(Skipped: &[fw_win::organize::Skip]) -> Vec<String> {

	let mut Groups: Vec<(fw_win::organize::Why, Vec<String>)> = Vec::new();
	for S in Skipped {
		let Name = S.path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		match Groups.iter_mut().find(|(W, _)| *W == S.why) {
			Some((_, Names)) => Names.push(Name),
			None => Groups.push((S.why, vec![Name])),
		}
	}
	Groups
		.into_iter()
		.map(|(Why, Names)| {
			let mut Shown = Names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
			if Names.len() > 3 {
				Shown.push_str(&format!(" +{}", Names.len() - 3));
			}
			format!("{}: {Shown}", crate::i18n::td(Why.text()))
		})
		.collect()

}

static UNDONE: Mutex<Vec<u64>> = Mutex::new(Vec::new());

fn was_undone(Token: u64) -> bool {
	UNDONE.lock().unwrap().contains(&Token)
}

fn mark_undone(Token: u64) -> bool {

	let mut U = UNDONE.lock().unwrap();
	if U.contains(&Token) {
		return false;
	}
	if U.len() >= 200 {
		U.remove(0);
	}
	U.push(Token);
	true

}

fn undo_from_row(Rec: Record, Id: u64, Title: String, Cx: &mut App) {

	if was_undone(Rec.token) {
		crate::status_center::set_result(Cx, Id, Some(format!("{Title} ({})", t!("zaten geri alınmıştı"))), None);
		return;
	}
	crate::status_center::set_result(Cx, Id, Some(format!("{Title} ({})", t!("geri alınıyor…"))), None);
	let _ = crate::undo::forget_organized(Rec.token);
	undo_run(
		Rec,
		Some(Box::new(move |IsOk, Cx| {
			let Word = if IsOk { t!("geri alındı") } else { t!("geri alınamadı: ayrıntı Durum Merkezi'nde") };
			crate::status_center::set_result(Cx, Id, Some(format!("{Title} ({Word})")), None);
		})),
		Cx,
	);

}

pub fn undo_run(Rec: Record, OnDone: Option<crate::status_center::OnDone>, Cx: &mut App) {

	if !mark_undone(Rec.token) {
		return;
	}
	crate::status_center::start_with(Cx, t!("Geri alınıyor: dosya düzenleme").to_string(), move |_| {
		let U = fw_win::organize::undo_moves(&Rec);
		let mut Problems = U.failed.len();
		for F in &U.failed {
			log::warn!("organizer undo: {}: {}", F.path.display(), F.message);
		}
		if !Rec.recycled.is_empty() {
			let Wanted: Vec<String> = Rec.recycled.iter().map(|(_, Bin)| Bin.to_string_lossy().into_owned()).collect();
			let Items = fw_win::recycle::items_by_keys(&Wanted)?;
			if Items.is_empty() {
				Problems += Rec.recycled.len();
			} else {
				Problems += Rec.recycled.len().saturating_sub(Items.len());
				fw_win::recycle::restore(&Items)?;
			}
		}
		anyhow::ensure!(Problems == 0, "{}", plural(Problems, t!("1 dosya geri alınamadı"), t!("{n} dosya geri alınamadı")));
		Ok(true)
	}, OnDone);

}

pub fn redo_run(Rec: Record, Cx: &mut App) {

	UNDONE.lock().unwrap().retain(|T| *T != Rec.token);
	crate::status_center::start(Cx, t!("Yineleniyor: dosya düzenleme").to_string(), move |Tracker| {
		let R = fw_win::organize::redo_moves(&Rec);
		let mut Problems = R.failed.len();
		let Present: Vec<PathBuf> = Rec.recycled.iter().map(|(Orig, _)| Orig.clone()).filter(|P| fw_win::organize::exists(P)).collect();
		Problems += Rec.recycled.len() - Present.len();
		if !Present.is_empty() {
			fw_win::fileops::delete_tracked(&Present, false, Tracker)?;
		}
		anyhow::ensure!(Problems == 0, "{}", plural(Problems, t!("1 dosya taşınamadı"), t!("{n} dosya taşınamadı")));
		Ok(true)
	});

}

#[cfg(test)]
mod tests;
