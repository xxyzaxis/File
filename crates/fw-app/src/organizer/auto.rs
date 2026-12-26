use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::*;
use fw_core::organize::safety::norm;
use fw_core::organize::store::RulesFile;
use fw_core::organize::{Dest, ProtectedPaths, Rule};
use fw_win::tree_watch::TreeWatch;
use fw_win::watch::DirWatch;

use super::{RunSpec, Source};
use crate::t;

const SETTLE: Duration = Duration::from_secs(3);
const RETRY_AFTER: Duration = Duration::from_secs(12);

const CONTINUE_AFTER: Duration = Duration::from_secs(2);
const PRODUCED_FOR: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
	pub key: String,
	pub folder: PathBuf,
	pub tree: bool,
}

#[cfg(test)]
pub fn wanted(File: &RulesFile, Protected: &ProtectedPaths, FolderExists: &dyn Fn(&std::path::Path) -> bool) -> Vec<Want> {
	wanted_and_missing(File, Protected, FolderExists).0
}

pub fn wanted_and_missing(File: &RulesFile, Protected: &ProtectedPaths, FolderExists: &dyn Fn(&std::path::Path) -> bool) -> (Vec<Want>, Vec<(u32, String)>) {

	if !File.auto_enabled {
		return (Vec::new(), Vec::new());
	}
	let mut Out: Vec<Want> = Vec::new();
	let mut Missing: Vec<(u32, String)> = Vec::new();
	for R in File.rules.iter().filter(|R| R.enabled && R.auto && !R.needs_manual_run()) {
		if R.validate().is_err() || super::refusal(Protected, &R.folder, R.subfolders).is_some() {
			continue;
		}
		if !FolderExists(&R.folder) {
			Missing.push((R.id, R.name.clone()));
			continue;
		}
		let Key = norm(&R.folder);
		match Out.iter_mut().find(|W| W.key == Key) {
			Some(W) => W.tree |= R.subfolders,
			None => Out.push(Want { key: Key, folder: R.folder.clone(), tree: R.subfolders }),
		}
	}
	Out.sort_by(|A, B| A.key.cmp(&B.key));
	(Out, Missing)

}

struct Msg {
	key: String,
	paths: Vec<PathBuf>,
	rescan: bool,
	attempt: u8,
}

#[derive(Default, Debug)]
struct Pending {
	paths: BTreeSet<PathBuf>,
	rescan: bool,
	attempt: u8,
}

impl Pending {
	fn merge(&mut self, M: Msg) {

		self.rescan |= M.rescan;
		self.paths.extend(M.paths);
		self.attempt = self.attempt.max(M.attempt);

	}
	fn is_empty(&self) -> bool {
		!self.rescan && self.paths.is_empty()
	}
}

struct Watch {
	_dir: Option<DirWatch>,
	_tree: Option<TreeWatch>,
}

#[derive(Default)]
struct Auto {
	wants: Vec<Want>,
	watches: Vec<Watch>,
	pending: HashMap<String, Pending>,
	running: HashSet<String>,
	produced: VecDeque<(Instant, String)>,
	warned: HashSet<u32>,
	tx: Option<UnboundedSender<Msg>>,
}
impl Global for Auto {}

pub fn sync(Cx: &mut App) {

	if crate::background::side_process() || (std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_some() && std::env::var_os("FOLDWICK_CONFIG_DIR").is_none()) {
		return;
	}
	let (Wants, Missing) = wanted_and_missing(&super::state(Cx).file, &super::protected(), &|P| P.is_dir());
	static TOLD: Mutex<Vec<u32>> = Mutex::new(Vec::new());
	for (Id, Name) in Missing {
		if !TOLD.lock().unwrap().contains(&Id) {
			TOLD.lock().unwrap().push(Id);
			let Msg = format!("«{Name}»: {}", t!("Klasör bulunamadı ya da açılamadı; kural kendiliğinden çalışmıyor. Klasör yerine gelince kuralı kaydedin ya da foldwick'i yeniden başlatın."));
			log::warn!("organizer: {Msg}");
			crate::status_center::start(Cx, t!("Dosya düzenleyici").to_string(), move |_| anyhow::bail!("{Msg}"));
		}
	}
	if !Cx.has_global::<Auto>() {
		if Wants.is_empty() {
			return;
		}
		Cx.set_global(Auto::default());
	}
	if Cx.global::<Auto>().wants == Wants {
		return;
	}
	if Cx.global::<Auto>().tx.is_none() && !Wants.is_empty() {
		let (Tx, mut Rx) = unbounded::<Msg>();
		Cx.global_mut::<Auto>().tx = Some(Tx);
		Cx.spawn(async move |Cx| {
			while let Some(Msg) = Rx.next().await {
				Cx.update(|Cx| on_msg(Msg, Cx));
			}
		})
		.detach();
	}
	let Tx = Cx.global::<Auto>().tx.clone();
	let mut Watches = Vec::new();
	for W in &Wants {
		let Some(Tx) = Tx.clone() else { break };
		let Tx = Mutex::new(Tx);
		let (Key, Folder) = (W.key.clone(), W.folder.clone());
		let Send = move |Paths: Vec<PathBuf>, Rescan: bool| {
			let _ = Tx.lock().unwrap().unbounded_send(Msg { key: Key.clone(), paths: Paths, rescan: Rescan, attempt: 0 });
		};
		if W.tree {
			match fw_win::tree_watch::watch_tree(&W.folder, SETTLE, move |c| Send(c.paths, c.rescan)) {
				Ok(T) => Watches.push(Watch { _dir: None, _tree: Some(T) }),
				Err(E) => log::warn!("organizer: cannot watch {}: {E:#}", W.folder.display()),
			}
		} else {
			match fw_win::watch::watch_dir_changes(&W.folder, SETTLE, move |c| Send(c.names.iter().map(|N| Folder.join(N)).collect(), c.rescan)) {
				Ok(D) => Watches.push(Watch { _dir: Some(D), _tree: None }),
				Err(E) => log::warn!("organizer: cannot watch {}: {E:#}", W.folder.display()),
			}
		}
	}
	Cx.update_global::<Auto, _>(|A, _| {
		A.wants = Wants;
		A.watches = Watches;
		A.pending.retain(|K, _| A.wants.iter().any(|W| &W.key == K));
	});

}

fn on_msg(Msg: Msg, Cx: &mut App) {

	if !Cx.has_global::<Auto>() {
		return;
	}
	let Key = Msg.key.clone();
	let A = Cx.global_mut::<Auto>();
	if !A.wants.iter().any(|W| W.key == Key) {
		return;
	}
	A.pending.entry(Key.clone()).or_default().merge(Msg);
	if !A.running.contains(&Key) {
		kick(&Key, Cx);
	}

}

fn kick(Key: &str, Cx: &mut App) {

	let A = Cx.global_mut::<Auto>();
	let Some(Want) = A.wants.iter().find(|W| W.key == Key).cloned() else { return };
	let Some(P) = A.pending.remove(Key).filter(|P| !P.is_empty()) else { return };
	A.running.insert(Key.to_string());
	A.produced.retain(|(At, _)| At.elapsed() < PRODUCED_FOR);
	let Skip: HashSet<String> = A.produced.iter().map(|(_, N)| N.clone()).collect();
	let Rules: Vec<Rule> = super::rules_of_folder(&super::state(Cx).file, &Want.folder);
	let Source = if P.rescan { Source::Scan { root: Want.folder.clone(), subfolders: Want.tree } } else { Source::Paths(P.paths.iter().cloned().collect()) };
	let Attempt = P.attempt;
	let Protected = super::protected();
	let Task = Cx.background_spawn({
		let Rules = Rules.clone();
		async move { super::make_plan(&Rules, &Source, &Skip, &Protected, &|| false) }
	});
	let Key = Key.to_string();
	Cx.spawn(async move |Cx| {
		let Plan = Task.await;
		Cx.update(|Cx| after_plan(Key, Want, Rules, Plan, Attempt, Cx));
	})
	.detach();

}

fn after_plan(Key: String, Want: Want, Rules: Vec<Rule>, Plan: fw_core::organize::Plan, Attempt: u8, Cx: &mut App) {

	let AutoIds: HashSet<u32> = Rules.iter().filter(|R| R.auto && !R.needs_manual_run()).map(|R| R.id).collect();
	let mut Steps = Plan.steps;
	Steps.retain(|S| AutoIds.contains(&S.rule_id));
	let mut Complaints: Vec<(u32, String)> = Vec::new();
	for (Id, Name) in &Plan.loops {
		if AutoIds.contains(Id) {
			Complaints.push((*Id, format!("«{Name}»: {}", t!("kural kendi sonucunu yeniden yakalıyor; çalıştırılmadı. Koşulu daraltın ya da dosyaları başka bir klasöre gönderin."))));
		}
	}
	for (Id, Name, Why) in &Plan.unusable {
		if AutoIds.contains(Id) {
			let Why = match Why {
				fw_core::organize::Unusable::Problem(P) => crate::i18n::td(P.text()),
				fw_core::organize::Unusable::Refused(R) => crate::i18n::td(R.text()),
			};
			Complaints.push((*Id, format!("«{Name}»: {Why}")));
		}
	}
	{
		let A = Cx.global_mut::<Auto>();
		Complaints.retain(|(Id, _)| A.warned.insert(*Id));
		let Now = Instant::now();
		for S in &Steps {
			if let Dest::Move(D) = &S.dest {
				A.produced.push_back((Now, norm(D)));
			}
		}
	}
	for (_, Msg) in Complaints {
		log::warn!("organizer: {Msg}");
		crate::status_center::start(Cx, t!("Dosya düzenleyici").to_string(), move |_| anyhow::bail!("{Msg}"));
	}
	if Steps.is_empty() {
		done(&Key, Cx);
		return;
	}
	let Label = fw_core::history::display_name(&Want.folder);
	let Key2 = Key.clone();
	super::start_run(
		RunSpec {
			steps: Steps,
			automatic: true,
			label: Label,
			on_finished: Some(Box::new(move |Rep, Cx| {
				let Later = Rep.retry_later();
				if !Later.is_empty() && Attempt < 20u8 {
					retry_later(Key2.clone(), Later, false, RETRY_AFTER, Attempt + 1, Cx);
				}
				if Rep.deferred_by_cap > 0 && Rep.record.count() > 0 {
					retry_later(Key2.clone(), Vec::new(), true, CONTINUE_AFTER, 0, Cx);
				}
				done(&Key2, Cx);
			})),
		},
		Cx,
	);

}

fn done(Key: &str, Cx: &mut App) {

	if !Cx.has_global::<Auto>() {
		return;
	}
	let A = Cx.global_mut::<Auto>();
	A.running.remove(Key);
	if A.pending.get(Key).is_some_and(|P| !P.is_empty()) {
		kick(Key, Cx);
	}

}

fn retry_later(Key: String, Paths: Vec<PathBuf>, Rescan: bool, After: Duration, Attempt: u8, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(After).await;
		Cx.update(|Cx| on_msg(Msg { key: Key, paths: Paths, rescan: Rescan, attempt: Attempt }, Cx));
	})
	.detach();
}

#[cfg(test)]
mod tests {
	use super::{Msg, Pending, wanted, wanted_and_missing};
	use fw_core::organize::store::RulesFile;
	use fw_core::organize::{Action, Condition, ProtectedPaths, Rule};
	use std::path::PathBuf;

	fn rule(Id: u32, Folder: &str, Auto: bool, Sub: bool) -> Rule {
		Rule {
			id: Id,
			name: format!("r{Id}"),
			folder: PathBuf::from(Folder),
			subfolders: Sub,
			auto: Auto,
			conditions: vec![Condition::Extension { list: vec!["jpg".into()] }],
			action: Action::MoveTo { folder: PathBuf::from(r"D:\Resimler") },
			..Rule::default()
		}
	}

	fn file(AutoEnabled: bool, Rules: Vec<Rule>) -> RulesFile {

		let mut F = RulesFile { auto_enabled: AutoEnabled, ..RulesFile::default() };
		for R in Rules {
			F.add(R);
		}
		F

	}

	fn prot() -> ProtectedPaths {
		ProtectedPaths { user_profile: Some(PathBuf::from(r"C:\Users\Ali")), windows: Some(PathBuf::from(r"C:\Windows")), ..ProtectedPaths::default() }
	}

	#[test]
	fn nothing_is_wanted_unless_the_master_switch_and_an_automatic_rule_say_so() {

		let Yes = |_: &std::path::Path| true;
		let Rules = vec![rule(1, r"C:\Users\Ali\Downloads", true, false)];
		assert!(wanted(&file(false, Rules.clone()), &prot(), &Yes).is_empty(), "master switch off");
		assert_eq!(wanted(&file(true, Rules), &prot(), &Yes).len(), 1);
		assert!(wanted(&file(true, vec![rule(1, r"C:\Users\Ali\Downloads", false, false)]), &prot(), &Yes).is_empty(), "no rule runs by itself");
		assert!(wanted(&file(true, vec![]), &prot(), &Yes).is_empty());
		let mut Off = rule(1, r"C:\Users\Ali\Downloads", true, false);
		Off.enabled = false;
		assert!(wanted(&file(true, vec![Off]), &prot(), &Yes).is_empty(), "a switched-off rule does not watch");

	}

	#[test]
	fn rules_that_cannot_work_do_not_watch() {

		let Yes = |_: &std::path::Path| true;
		let F = file(
			true,
			vec![rule(1, r"C:\", true, false), rule(2, r"C:\Windows\Temp", true, false), rule(3, r"C:\Users\Ali", true, false), rule(4, "Downloads", true, false), rule(5, r"C:\Users\Ali\Desktop", true, false)],
		);
		let W = wanted(&F, &prot(), &Yes);
		assert_eq!(W.iter().map(|W| W.folder.to_string_lossy().into_owned()).collect::<Vec<_>>(), [r"C:\Users\Ali\Desktop"]);
		let No = |_: &std::path::Path| false;
		assert!(wanted(&F, &prot(), &No).is_empty());
		let mut Bad = rule(1, r"C:\Users\Ali\Downloads", true, false);
		Bad.action = Action::MoveTo { folder: PathBuf::new() };
		assert!(wanted(&file(true, vec![Bad]), &prot(), &Yes).is_empty());

	}

	#[test]
	fn one_watcher_per_folder_and_a_tree_when_any_rule_wants_subfolders() {

		let Yes = |_: &std::path::Path| true;
		let F = file(
			true,
			vec![
				rule(1, r"C:\Users\Ali\Downloads", true, false),
				rule(2, r"c:\users\ali\downloads\", true, true),
				rule(3, r"D:\Gelen", true, false),
				rule(4, r"D:\Gelen", false, true),
			],
		);
		let W = wanted(&F, &prot(), &Yes);
		assert_eq!(W.len(), 2);
		assert_eq!(W.iter().map(|W| (W.key.as_str(), W.tree)).collect::<Vec<_>>(), [(r"c:\users\ali\downloads", true), (r"d:\gelen", false)]);

	}

	#[test]
	fn a_rule_that_looks_back_in_time_never_watches() {

		use fw_core::organize::{Cmp, TimeField};
		let Yes = |_: &std::path::Path| true;
		let Age = |Cmp| Condition::Age { field: TimeField::Modified, cmp: Cmp, days: 30 };
		let mut Old = rule(1, r"C:\Users\Ali\Downloads", true, false);
		Old.conditions = vec![Age(Cmp::Greater)];
		assert!(wanted(&file(true, vec![Old.clone()]), &prot(), &Yes).is_empty());
		let mut Fresh = Old;
		Fresh.conditions = vec![Age(Cmp::Less)];
		assert_eq!(wanted(&file(true, vec![Fresh]), &prot(), &Yes).len(), 1);

	}

	#[test]
	fn a_folder_that_is_gone_is_reported_not_silently_dropped() {

		let No = |_: &std::path::Path| false;
		let F = file(true, vec![rule(7, r"E:\Gelen", true, false), rule(8, r"C:\Windows\Temp", true, false)]);
		let (Wants, Missing) = wanted_and_missing(&F, &prot(), &No);
		assert!(Wants.is_empty());
		assert_eq!(Missing, [(F.rules[0].id, "r7".to_string())]);
		let Off = file(false, vec![rule(7, r"E:\Gelen", true, false)]);
		assert_eq!(wanted_and_missing(&Off, &prot(), &No), (vec![], vec![]));

	}

	#[test]
	fn pending_files_are_merged() {

		let mut P = Pending::default();
		assert!(P.is_empty());
		P.merge(Msg { key: "k".into(), paths: vec![PathBuf::from("a"), PathBuf::from("b")], rescan: false, attempt: 2 });
		P.merge(Msg { key: "k".into(), paths: vec![PathBuf::from("b"), PathBuf::from("c")], rescan: false, attempt: 0 });
		assert_eq!(P.paths.len(), 3);
		assert_eq!(P.attempt, 2);
		assert!(!P.rescan);
		P.merge(Msg { key: "k".into(), paths: vec![], rescan: true, attempt: 0 });
		assert!(P.rescan && !P.is_empty());

	}
}
