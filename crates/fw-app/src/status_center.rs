use crate::t;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::collections::HashSet;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use fw_ui::{Icon, IconName as L, scrollable, tokens::{icon, scroll, space, typography}};
use gpui::*;
use fw_ui::look::Popup;
use fw_core::transfer::{self as xfer, OpStats, Outcome, Pace, Stage};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::fileops::{self, ByteProgress, Tracker, Transfer};

use crate::theme::{self, Palette};
#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;

fn progress_current(Cur: String) -> String {
	if Cur == fw_win::fastcopy::VERIFYING {
		t!("Doğrulanıyor…").to_string()
	} else {
		Cur
	}
}

#[derive(Clone, PartialEq)]
pub enum OpPhase {
	Running,
	Done,
	Cancelled,
	Failed(String),
}

pub type ResultAction = (String, std::rc::Rc<dyn Fn(&mut App)>);

pub struct OpState {
	id: u64,
	title: String,
	total: u32,
	done: u32,
	current: Option<String>,
	phase: OpPhase,
	cancel: Arc<AtomicBool>,
	paused: Arc<AtomicBool>,
	cloud_transfer: bool,
	asking: Arc<AtomicBool>,
	started: Instant,
	action: Option<ResultAction>,
	live: bool,
	ended: Option<Instant>,
	stats: OpStats,
	bytes: Arc<ByteProgress>,
	words: Option<String>,
	names: Vec<String>,
	names_total: usize,
	route: Route,
	dismissed: bool,
	collapsed: bool,
	question: Option<Question>,
	paste_window: Option<AnyWindowHandle>,
	open_dest: Option<std::path::PathBuf>,
	undo_mark: Option<Arc<std::sync::Mutex<Option<std::path::PathBuf>>>>,
}

#[derive(Clone)]
pub struct Question {
	count: usize,
	list: Vec<fw_win::fastcopy::Conflict>,
	reply: std::rc::Rc<std::cell::RefCell<Option<crate::conflict_dialog::Reply>>>,
}

impl Question {
	fn pending(&self) -> bool {
		self.reply.borrow().is_some()
	}
}

impl OpState {
	fn new(Id: u64, Title: String, Cancel: Arc<AtomicBool>, Paused: Arc<AtomicBool>, Bytes: Arc<ByteProgress>) -> Self {
		Self {
			id: Id,
			title: Title,
			total: 0,
			done: 0,
			current: None,
			phase: OpPhase::Running,
			cancel: Cancel,
			paused: Paused,
			cloud_transfer: false,
			asking: Default::default(),
			started: Instant::now(),
			action: None,
			live: false,
			ended: None,
			stats: OpStats::default(),
			bytes: Bytes,
			words: None,
			names: Vec::new(),
			names_total: 0,
			route: Route::default(),
			dismissed: false,
			collapsed: false,
			question: None,
			paste_window: None,
			open_dest: None,
			undo_mark: None,
		}
	}

	fn secs(&self) -> f64 {
		self.started.elapsed().as_secs_f64()
	}
}

pub struct Ops {
	ops: Vec<OpState>,
	next: u64,
	pub open: bool,
	unseen_failure: bool,
	owner: Option<AnyWindowHandle>,
	in_window: bool,
	auto_closed: Option<Instant>,
	busy_since: Option<Instant>,
	pulse: Option<(Instant, u64)>,
	pulse_count: u64,
	all_done: Option<Instant>,
	done_epoch: u64,
	ticking: bool,
	expanded: HashSet<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg(any(windows, test))]
pub struct Glance {
	pub running: Option<(String, Option<u32>)>,
	pub failed: Option<(u64, String)>,
}

#[cfg(any(windows, test))]
fn percent_of(Done: u32, Total: u32, (BytesDone, BytesTotal): (u64, u64)) -> Option<u32> {

	if BytesTotal > 0 {
		return Some((u128::from(BytesDone.min(BytesTotal)) * 100 / u128::from(BytesTotal)) as u32);
	}
	(Total > 0).then(|| (u64::from(Done) * 100 / u64::from(Total)).min(100) as u32)

}

fn fraction_of(Done: u32, Total: u32, (BytesDone, BytesTotal): (u64, u64)) -> Option<f32> {

	if BytesTotal > 0 {
		return Some((BytesDone.min(BytesTotal) as f64 / BytesTotal as f64) as f32);
	}
	(Total > 0).then(|| (Done as f32 / Total as f32).clamp(0.0, 1.0))

}

#[cfg(any(windows, test))]
fn glance_of(Ops: &[OpState]) -> Glance {

	let Running = Ops.iter().rev().find(|O| O.phase == OpPhase::Running).map(|O| (O.title.clone(), percent_of(O.done, O.total, O.bytes.get())));
	let Failed = Ops.iter().rev().find_map(|O| match &O.phase {
		OpPhase::Failed(Why) => Some((O.id, Why.clone())),
		_ => None,
	});
	Glance { running: Running, failed: Failed }

}

pub struct OpsGlobal(pub Entity<Ops>);
impl Global for OpsGlobal {}

enum Ev {
	Progress(u32, u32, Option<String>),
	Ask(Vec<fw_win::fastcopy::Conflict>, crate::conflict_dialog::Reply),
	InUse(Vec<std::path::PathBuf>, fw_win::fileops::Held, std::sync::mpsc::Sender<bool>),
	NoRoom(std::path::PathBuf, u64, u64, std::sync::mpsc::Sender<fw_win::fileops::NoRoom>),
	Title(String),
	Done(Result<bool, String>),
}

impl Ops {
	pub fn new(_: &mut Context<Self>) -> Self {
		Self::blank()
	}

	fn blank() -> Self {
		Self { ops: Vec::new(), next: 1, open: false, unseen_failure: false, owner: None, in_window: false, auto_closed: None, busy_since: None, pulse: None, pulse_count: 0, all_done: None, done_epoch: 0, ticking: false, expanded: HashSet::new() }
	}

	pub(crate) fn toggle_expanded(&mut self, Id: u64) {
		if !self.expanded.remove(&Id) {
			self.expanded.insert(Id);
		}
	}

	pub(crate) fn is_expanded(&self, Id: u64) -> bool {
		self.expanded.contains(&Id)
	}

	pub fn toggle(&mut self, Owner: AnyWindowHandle, Cx: &mut Context<Self>) {

		if !self.open && self.auto_closed.is_some_and(|T| T.elapsed() < Duration::from_millis(350)) {
			self.auto_closed = None;
			return;
		}
		self.owner = Some(Owner);
		self.open = !self.open;
		if self.open {
			self.drop_old(Cx);
			self.unseen_failure = false;
			for O in &mut self.ops {
				if matches!(O.phase, OpPhase::Failed(_)) {
					O.dismissed = true;
				}
			}
		}
		Cx.notify();

	}

	pub fn close(&mut self, Cx: &mut Context<Self>) {
		if self.open {
			self.open = false;
			Cx.notify();
		}
	}

	fn drop_old(&mut self, Cx: &mut Context<Self>) {

		let Hours = Cx.global::<crate::settings::Settings>().status_clear_hours;
		if Hours > 0 {
			let KeepFor = Duration::from_secs(u64::from(Hours) * 3600);
			self.ops.retain(|O| O.phase == OpPhase::Running || O.ended.is_none_or(|T| T.elapsed() < KeepFor));
		}

	}

	fn clear_finished(&mut self, Cx: &mut Context<Self>) {

		self.ops.retain(|O| O.phase == OpPhase::Running);
		self.unseen_failure = false;
		Cx.notify();

	}

	pub fn summary(&self, Id: u64) -> Option<(String, OpPhase, Duration)> {
		self.ops.iter().find(|O| O.id == Id).map(|O| (O.title.clone(), O.phase.clone(), O.started.elapsed()))
	}

	#[cfg(windows)]
	pub fn newest_running(&self) -> Option<(u64, String, Option<u32>)> {
		self.ops.iter().rev().find(|O| O.phase == OpPhase::Running).map(|O| (O.id, O.title.clone(), percent_of(O.done, O.total, O.bytes.get())))
	}

	pub fn running(&self) -> usize {
		self.ops.iter().filter(|O| O.phase == OpPhase::Running).count()
	}

	#[cfg(any(windows, test))]
	pub fn glance(&self) -> Glance {
		glance_of(&self.ops)
	}

	fn taskbar(&self) -> fw_win::taskbar_progress::State {

		use fw_win::taskbar_progress::State;
		let Run: Vec<&OpState> = self.ops.iter().filter(|O| O.phase == OpPhase::Running).collect();
		let Some(v) = self.overall() else { return State::None };
		if Run.iter().all(|O| O.total == 0) {
			State::Busy
		} else if self.unseen_failure {
			State::Error(v)
		} else if Run.iter().all(|O| O.paused.load(Ordering::Relaxed)) {
			State::Paused(v)
		} else {
			State::Normal(v)
		}

	}

	fn overall(&self) -> Option<f32> {

		let Run: Vec<&OpState> = self.ops.iter().filter(|O| O.phase == OpPhase::Running).collect();
		if Run.is_empty() {
			return None;
		}
		let F: f32 = Run.iter().map(|O| fraction_of(O.done, O.total, O.bytes.get()).unwrap_or(0.0)).sum();
		Some(F / Run.len() as f32)

	}

	fn began(&mut self) -> bool {

		self.busy_since.get_or_insert_with(Instant::now);
		self.all_done = None;
		self.pulse_now();
		!std::mem::replace(&mut self.ticking, true)

	}

	fn wants_tick(&self) -> bool {
		self.ops.iter().any(|O| O.phase == OpPhase::Running && !O.paused.load(Ordering::Relaxed))
	}

	fn works(&self) -> bool {
		self.ops.iter().any(|O| O.phase == OpPhase::Running && !O.paused.load(Ordering::Relaxed) && !O.asking.load(Ordering::Relaxed))
	}

	fn ended_one(&mut self) {

		if self.running() > 0 {
			return;
		}
		let Long = self.busy_since.take().is_some_and(|T| T.elapsed() >= Duration::from_millis(xfer::CARD_APPEAR_MS));
		if Long {
			self.all_done = Some(Instant::now());
			self.pulse_now();
			self.done_epoch = self.pulse_count;
		}

	}

	fn pulse_now(&mut self) {

		self.pulse_count += 1;
		self.pulse = Some((Instant::now(), self.pulse_count));

	}

	fn ring_state(&self) -> RingState {

		let Running = self.running() > 0;
		let Known = self.ops.iter().any(|O| O.phase == OpPhase::Running && fraction_of(O.done, O.total, O.bytes.get()).is_some());
		RingState {
			running: Running,
			fraction: if Known { self.overall() } else { None },
			since_end_ms: if Running { None } else { self.all_done.map(|T| T.elapsed().as_millis() as u64) },
			end_epoch: self.done_epoch,
			pulse: self.pulse.map(|(T, n)| (n, T.elapsed().as_millis() as u64)).filter(|&(_, Ms)| Ms < xfer::PULSE_MS),
		}

	}

	fn views(&self, Visible: impl Fn(&OpState) -> bool) -> Vec<OpView> {
		self.ops
			.iter()
			.filter(|Op| Visible(Op))
			.filter(|O| match &O.phase {
				OpPhase::Running => true,
				OpPhase::Failed(_) => !O.dismissed,
				_ => O.ended.is_some_and(|E| E.elapsed() < Duration::from_secs(10)),
			})
			.map(OpState::view)
			.collect()
	}

	pub(crate) fn views_for(&self, Window: AnyWindowHandle, Browsers: &[AnyWindowHandle]) -> Vec<OpView> {
		self.views(|Op| shown_in(Op.paste_window, Window, Browsers))
	}

	fn pause_toggled(&mut self, Id: u64) {
		if let Some(Op) = self.ops.iter_mut().find(|O| O.id == Id && !O.cloud_transfer) {
			let NowPaused = !Op.paused.load(Ordering::Relaxed);
			Op.paused.store(NowPaused, Ordering::Relaxed);
			if NowPaused {
				Op.stats.pause();
			} else {
				let T = Op.secs();
				Op.stats.resume(T);
			}
		}
	}

	fn cancelled(&mut self, Id: u64) -> Option<std::rc::Rc<std::cell::RefCell<Option<crate::conflict_dialog::Reply>>>> {

		let Op = self.ops.iter_mut().find(|O| O.id == Id)?;
		Op.cancel.store(true, Ordering::Relaxed);
		let q = Op.question.take()?;
		let Reply = q.reply.borrow_mut().take()?;
		let _ = Reply.send(None);
		Some(q.reply)

	}

	fn dismissed(&mut self, Id: u64) {

		if let Some(Op) = self.ops.iter_mut().find(|O| O.id == Id) {
			Op.dismissed = true;
		}
		if !self.ops.iter().any(|O| matches!(O.phase, OpPhase::Failed(_)) && !O.dismissed) {
			self.unseen_failure = false;
		}

	}

	fn collapsed_toggled(&mut self, Id: u64) {
		if let Some(Op) = self.ops.iter_mut().find(|O| O.id == Id) {
			Op.collapsed = !Op.collapsed;
		}
	}

	fn answered(&mut self, Id: u64, R: fw_win::fastcopy::Resolve) -> Option<std::rc::Rc<std::cell::RefCell<Option<crate::conflict_dialog::Reply>>>> {

		let q = self.ops.iter_mut().find(|O| O.id == Id)?.question.take()?;
		let Reply = q.reply.borrow_mut().take()?;
		let _ = Reply.send(Some(vec![R; q.count]));
		Some(q.reply)

	}

	pub(crate) fn single_conflict(&self, Id: u64) -> Option<std::path::PathBuf> {

		let q = self.ops.iter().find(|O| O.id == Id)?.question.as_ref().filter(|q| q.pending())?;
		(q.count == 1).then(|| q.list.first().map(|c| c.dst.clone())).flatten()

	}

	fn waiting_question(&self) -> Option<(Question, Option<AnyWindowHandle>)> {
		self.ops.iter().find_map(|O| O.question.clone().filter(Question::pending).map(|q| (q, O.paste_window)))
	}

	pub(crate) fn toggle_pause(&mut self, Id: u64, Cx: &mut Context<Self>) {

		self.pause_toggled(Id);
		Cx.notify();

	}

	pub(crate) fn cancel_op(&mut self, Id: u64, Cx: &mut Context<Self>) {

		if let Some(Reply) = self.cancelled(Id) {
			Cx.defer(move |Cx| crate::conflict_dialog::dismiss_if(&Reply, Cx));
		}
		Cx.notify();

	}

	pub(crate) fn dismiss(&mut self, Id: u64, Cx: &mut Context<Self>) {

		self.dismissed(Id);
		Cx.notify();

	}

	pub(crate) fn toggle_collapsed(&mut self, Id: u64, Cx: &mut Context<Self>) {

		self.collapsed_toggled(Id);
		Cx.notify();

	}

	pub(crate) fn answer(&mut self, Id: u64, R: fw_win::fastcopy::Resolve, Cx: &mut Context<Self>) {

		if let Some(Reply) = self.answered(Id, R) {
			Cx.defer(move |Cx| crate::conflict_dialog::dismiss_if(&Reply, Cx));
		}
		Cx.notify();

	}

	pub(crate) fn choose_each(&mut self, Id: u64, Window: AnyWindowHandle, Cx: &mut Context<Self>) {

		let Some(q) = self.ops.iter().find(|O| O.id == Id).and_then(|O| O.question.clone()).filter(Question::pending) else { return };
		Cx.defer(move |Cx| {
			if Cx.global::<crate::settings::Settings>().conflict_in_dialog && crate::conflict_dialog::bring_forward(Cx) {
				return;
			}
			crate::conflict_dialog::show_shared(q.list, q.reply, Some(Window), Cx)
		});

	}

	pub(crate) fn show_center(&mut self, Owner: AnyWindowHandle, Cx: &mut Context<Self>) {
		if !self.open {
			self.toggle(Owner, Cx);
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RingState {
	pub running: bool,
	pub fraction: Option<f32>,
	pub since_end_ms: Option<u64>,
	pub end_epoch: u64,
	pub pulse: Option<(u64, u64)>,
}

pub(crate) struct OpView {
	pub id: u64,
	pub words: String,
	pub title: String,
	pub current: Option<String>,
	pub phase: OpPhase,
	pub frac: Option<f32>,
	pub bytes: Option<(u64, u64)>,
	pub pace: Pace,
	pub bars: Vec<f32>,
	pub paused: bool,
	pub cloud_transfer: bool,
	pub folder_conflict: bool,
	pub question: Option<usize>,
	pub stage: Stage,
	pub collapsed: bool,
	pub open_dest: Option<std::path::PathBuf>,
	pub can_undo: bool,
	pub action: Option<ResultAction>,
	pub brief: xfer::Brief,
	pub took_ms: Option<u64>,
}

impl OpState {
	fn view(&self) -> OpView {

		let Running = self.phase == OpPhase::Running;
		let Paused = Running && self.paused.load(Ordering::Relaxed);
		let B = self.bytes.get();
		let Outcome = match &self.phase {
			OpPhase::Running => None,
			OpPhase::Done => Some(Outcome::Done),
			OpPhase::Cancelled => Some(Outcome::Cancelled),
			OpPhase::Failed(_) => Some(Outcome::Failed),
		};
		let RanMs = self.ended.unwrap_or_else(Instant::now).duration_since(self.started).as_millis() as u64;
		let SinceEndMs = self.ended.map_or(0, |E| E.elapsed().as_millis() as u64);
		let Question = self.question.as_ref().filter(|q| q.pending()).map(|q| q.count);
		let stage = xfer::card_stage(&xfer::CardIn { outcome: Outcome, ran_ms: RanMs, since_end_ms: SinceEndMs, asking: Question.is_some(), dismissed: self.dismissed });
		let Pace = if Running && !Paused { self.stats.pace(self.secs(), (self.done, self.total), B) } else { Pace::default() };
		let CanUndo = self.undo_mark.as_ref().and_then(|M| M.lock().ok().and_then(|G| G.clone())).is_some_and(|P| crate::undo::last_made(&P));
		OpView {
			id: self.id,
			words: self.words.clone().unwrap_or_else(|| self.title.clone()),
			title: self.title.clone(),
			current: self.current.clone(),
			phase: self.phase.clone(),
			frac: fraction_of(self.done, self.total, B),
			bytes: (B.1 > 0).then_some(B),
			pace: Pace,
			bars: if stage == Stage::Running { self.stats.bars(self.secs()) } else { Vec::new() },
			paused: Paused,
			cloud_transfer: self.cloud_transfer,
			folder_conflict: self.cloud_transfer && self.question.as_ref().is_some_and(|q| q.list.iter().any(crate::conflict_dialog::cloud_folder)),
			question: Question,
			stage,
			collapsed: self.collapsed,
			open_dest: self.open_dest.clone(),
			can_undo: CanUndo,
			action: self.action.clone(),
			brief: xfer::Brief { running: Running, noticed: RanMs >= xfer::CARD_APPEAR_MS, asking: Question.is_some(), failed: matches!(self.phase, OpPhase::Failed(_)), dismissed: self.dismissed },
			took_ms: self.ended.map(|_| RanMs),
		}

	}
}

fn notify_in(Cx: &mut App, Ops: &Entity<Ops>, Ms: u64) {

	let Ops = Ops.clone();
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(Ms)).await;
		Ops.update(Cx, |_, Cx| Cx.notify());
	})
	.detach();

}

fn keep_ticking(Cx: &mut App, Ops: &Entity<Ops>) {

	let Ops = Ops.clone();
	Cx.spawn(async move |Cx| {
		let mut Awake = None;
		loop {
			Cx.background_executor().timer(Duration::from_millis(1000u64)).await;
			let (Go, Works) = Ops.update(Cx, |O, Cx| {
				if O.running() == 0 {
					O.ticking = false;
					return (false, false);
				}
				if O.wants_tick() {
					Cx.notify();
				}
				(true, O.works())
			});
			if !Works {
				Awake = None;
			} else if Awake.is_none() {
				let Held = Cx.update(|Cx| Cx.prevent_idle_sleep("A file operation is running")).await;
				if let Err(E) = &Held {
					log::warn!("the PC is not kept awake: {E:#}");
				}
				Awake = Some(Held);
			}
			if !Go {
				break;
			}
		}
	})
	.detach();

}

pub fn start(
	Cx: &mut App,
	Title: String,
	Work: impl FnOnce(Arc<Tracker>) -> anyhow::Result<bool> + Send + 'static,
) {
	start_with(Cx, Title, Work, None)
}

pub type OnDone = Box<dyn FnOnce(bool, &mut App)>;

pub fn start_with(
	Cx: &mut App,
	Title: String,
	Work: impl FnOnce(Arc<Tracker>) -> anyhow::Result<bool> + Send + 'static,
	OnDone: Option<OnDone>,
) {
	start_with_id(Cx, Title, Work, OnDone);
}

fn shown_in<W: PartialEq>(Owner: Option<W>, Window: W, Open: &[W]) -> bool {
	Owner.is_none_or(|Owner| Owner == Window || !Open.contains(&Owner))
}

pub fn start_with_id(
	Cx: &mut App,
	Title: String,
	Work: impl FnOnce(Arc<Tracker>) -> anyhow::Result<bool> + Send + 'static,
	OnDone: Option<OnDone>,
) -> u64 {
	start_tracked(Cx, Title, Work, OnDone, None)
}

fn start_tracked(
	Cx: &mut App,
	Title: String,
	Work: impl FnOnce(Arc<Tracker>) -> anyhow::Result<bool> + Send + 'static,
	OnDone: Option<OnDone>,
	PasteWindow: Option<AnyWindowHandle>,
) -> u64 {

	let Some(Entity) = Cx.try_global::<OpsGlobal>().map(|G| G.0.clone()) else { return 0 };
	let Cancel = Arc::new(AtomicBool::new(false));
	let Paused = Arc::new(AtomicBool::new(false));
	let Asking = Arc::new(AtomicBool::new(false));
	let Bytes = Arc::new(ByteProgress::default());
	let Origin = Cx.active_window();
	let AskingWindow = move |Cx: &App| match PasteWindow {
		Some(Window) => paste_prompt_window(Window, Cx),
		None => Origin,
	};
	let (Tx, mut Rx) = mpsc::unbounded::<Ev>();
	let (Id, Tick) = Entity.update(Cx, |Ops, Cx| {
		let Id = Ops.next;
		Ops.next += 1;
		Ops.drop_old(Cx);
		let mut Op = OpState::new(Id, Title, Cancel.clone(), Paused.clone(), Bytes.clone());
		Op.asking = Asking.clone();
		Op.paste_window = PasteWindow;
		Ops.ops.push(Op);
		let Tick = Ops.began();
		crate::transfer_view::release_retired(Cx);
		Cx.notify();
		(Id, Tick)
	});
	if Tick {
		keep_ticking(Cx, &Entity);
	}
	notify_in(Cx, &Entity, xfer::CARD_APPEAR_MS + 50);
	notify_in(Cx, &Entity, xfer::PULSE_MS + 50);

	let Ptx = Tx.clone();
	let AskingCancel = Cancel.clone();
	let Last = std::sync::Mutex::new(Instant::now() - Duration::from_secs(1));
	let mut Tracker = Tracker::new(
		Box::new(move |T, D, Cur| {
			let mut L = Last.lock().unwrap();
			if Cur.is_some() || L.elapsed() >= Duration::from_millis(50) || D >= T {
				*L = Instant::now();
				let _ = Ptx.unbounded_send(Ev::Progress(T, D, Cur));
			}
		}),
		Cancel,
	);
	Tracker.paused = Paused;
	Tracker.bytes = Bytes;
	let Atx = Tx.clone();
	let Waits = Asking.clone();
	Tracker.ask = Some(Box::new(move |List| {
		let (Rtx, Rrx) = std::sync::mpsc::channel();
		Atx.unbounded_send(Ev::Ask(List.to_vec(), Rtx)).ok()?;
		Waits.store(true, Ordering::Relaxed);
		let Answer = loop {
			match Rrx.recv_timeout(Duration::from_millis(200)) {
				Ok(Answer) => break Answer,
				Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !AskingCancel.load(Ordering::Relaxed) => {}
				Err(_) => break None,
			}
		};
		Waits.store(false, Ordering::Relaxed);
		Answer
	}));
	let Htx = Tx.clone();
	let HeldCancel = Tracker.cancel.clone();
	Tracker.in_use = Some(Box::new(move |Items, Held| {
		let (Rtx, Rrx) = std::sync::mpsc::channel();
		if Htx.unbounded_send(Ev::InUse(Items.to_vec(), Held, Rtx)).is_err() {
			return false;
		}
		Asking.store(true, Ordering::Relaxed);
		let Again = loop {
			match Rrx.recv_timeout(Duration::from_millis(200)) {
				Ok(Again) => break Again,
				Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !HeldCancel.load(Ordering::Relaxed) => {}
				Err(_) => break false,
			}
		};
		Asking.store(false, Ordering::Relaxed);
		Again
	}));
	let Rtx = Tx.clone();
	let RoomCancel = Tracker.cancel.clone();
	Tracker.no_room = Some(Box::new(move |folder, Need, Free| {
		use fw_win::fileops::NoRoom;
		let (Atx, Arx) = std::sync::mpsc::channel();
		if Rtx.unbounded_send(Ev::NoRoom(folder.to_path_buf(), Need, Free, Atx)).is_err() {
			return NoRoom::Cancel;
		}
		loop {
			match Arx.recv_timeout(Duration::from_millis(200)) {
				Ok(Answer) => return Answer,
				Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !RoomCancel.load(Ordering::Relaxed) => {}
				Err(_) => return NoRoom::Cancel,
			}
		}
	}));
	let Ttx = Tx.clone();
	Tracker.retitle = Some(Box::new(move |Title| {
		let _ = Ttx.unbounded_send(Ev::Title(Title));
	}));
	let Tracker = Arc::new(Tracker);
	std::thread::Builder::new()
		.name("fw-op".into())
		.spawn(move || {
			fw_win::shell::ensure_com();
			let R = Work(Tracker).map_err(|E| crate::shellless::op_failure_text(&E));
			let _ = Tx.unbounded_send(Ev::Done(R));
		})
		.ok();

	Cx.spawn(async move |Cx| {
		let mut Ended = false;
		let mut IsOk = false;
		while let Some(First) = Rx.next().await {
			let mut Evs = vec![First];
			while let Ok(E) = Rx.try_recv() {
				Evs.push(E);
			}
			let mut Finished = false;
			let mut Asks = Vec::new();
			let mut Helds = Vec::new();
			let mut Full = Vec::new();
			let _ = Entity.update(Cx, |Ops, Cx| {
				if let Some(Op) = Ops.ops.iter_mut().find(|O| O.id == Id) {
					for E in Evs {
						match E {
							Ev::Ask(List, Reply) => {
								Op.current = Some(t!("Hedefte aynı adlı öğeler var").to_string());
								let Reply = std::rc::Rc::new(std::cell::RefCell::new(Some(Reply)));
								Op.question = Some(Question { count: List.len(), list: List.clone(), reply: Reply.clone() });
								Asks.push((List, Reply));
							}
							Ev::Title(Title) => Op.title = Title,
							Ev::InUse(Items, Held, Reply) => {
								Op.current = Some(t!("Kullanımda").to_string());
								Helds.push((Items, Held, Reply));
							}
							Ev::NoRoom(folder, Need, Free, Reply) => {
								Op.current = Some(t!("Yeterli yer yok").to_string());
								Full.push((folder, Need, Free, Reply));
							}
							Ev::Progress(T, D, Cur) => {
								if T > 0 {
									Op.total = T;
									Op.done = D;
									Op.stats.update(Op.started.elapsed().as_secs_f64(), (D, T), Op.bytes.get());
									Op.stats.report_speed(Op.bytes.reported_speed().map(|v| v as f64));
								}
								if Cur.is_some() {
									Op.current = Cur.map(progress_current);
								}
							}
							Ev::Done(R) => {
								Finished = true;
								Op.ended = Some(Instant::now());
								Op.question = None;
								IsOk = matches!(R, Ok(true));
								Op.phase = match R {
									Ok(true) => OpPhase::Done,
									Ok(false) => OpPhase::Cancelled,
									Err(E) => OpPhase::Failed(E),
								};
								Op.done = Op.total;
							}
						}
					}
				}
				if Finished {
					Ops.ended_one();
					crate::transfer_view::release_retired(Cx);
					if Ops.ops.iter().any(|O| O.id == Id && matches!(O.phase, OpPhase::Failed(_))) && !Ops.open {
						Ops.unseen_failure = true;
					}
					if Ops.open
						&& let Some(Op) = Ops.ops.iter_mut().find(|O| O.id == Id && matches!(O.phase, OpPhase::Failed(_)))
					{
						Op.dismissed = true;
					}
					while Ops.ops.len() > 30usize {
						let Some(Ix) = Ops.ops.iter().position(|O| O.phase != OpPhase::Running) else { break };
						Ops.ops.remove(Ix);
					}
				}
				Cx.notify();
			});
			for (Items, Held, Reply) in Helds {
				let Some(w) = Cx.update(|Cx| AskingWindow(Cx).or_else(|| Cx.active_window()).or_else(|| Cx.windows().first().copied())) else {
					let _ = Reply.send(false);
					continue;
				};
				let Why = match Held {
					fw_win::fileops::Held::Delete => t!("Başka bir programda açık olduğu için silinemiyor."),
					fw_win::fileops::Held::Move => t!("Başka bir programda açık olduğu için taşınamıyor."),
				};
				Cx.spawn(async move |Cx| {
					let Again = crate::ops::settle_in_use(Items, Why, true, w, Cx).await;
					let _ = Reply.send(Again);
				})
				.detach();
			}
			for (folder, Need, Free, Reply) in Full {
				let Some(w) = Cx.update(|Cx| AskingWindow(Cx).or_else(|| Cx.active_window()).or_else(|| Cx.windows().first().copied())) else { continue };
				Cx.spawn(async move |Cx| {
					let _ = Reply.send(crate::ops::ask_no_room(folder, Need, Free, w, Cx).await);
				})
				.detach();
			}
			for (List, Reply) in Asks {
				Cx.update(|Cx| {
					let S = Cx.global::<crate::settings::Settings>();
					let (Mode, AlwaysDialog) = (S.transfer_progress, S.conflict_in_dialog);
					let Browsers = crate::workspace::browser_windows(Cx);
					let Origin = AskingWindow(Cx);
					let Asking = Origin
						.filter(|O| Browsers.iter().any(|B| B.window_id() == O.window_id()))
						.or_else(|| Origin.is_none().then(|| Browsers.first().copied()).flatten());
					if AlwaysDialog && crate::conflict_dialog::is_open(Cx) {
					} else if crate::transfer_view::question_in_dialog(Mode, AlwaysDialog, Asking.is_some()) {
						crate::conflict_dialog::show_shared(List, Reply, Asking.or_else(|| Browsers.first().copied()).or(Origin), Cx);
					} else if let Some(w) = Asking {
						let _ = w.update(Cx, |_, Window, _| Window.activate_window());
					}
				});
			}
			if Finished {
				Ended = true;
				Cx.update(|Cx| {
					notify_in(Cx, &Entity, xfer::CARD_CANCELLED_MS + 100);
					notify_in(Cx, &Entity, xfer::CARD_DONE_MS + 100);
					notify_in(Cx, &Entity, xfer::RING_FADE_MS + 100);
				});
				break;
			}
		}
		if !Ended {
			let _ = Entity.update(Cx, |Ops, Cx| {
				if let Some(Op) = Ops.ops.iter_mut().find(|O| O.id == Id) {
					Op.phase = OpPhase::Failed(t!("İşlem beklenmedik şekilde sonlandı").into());
					Op.ended = Some(Instant::now());
					Op.question = None;
				}
				Ops.ended_one();
				Ops.unseen_failure |= !Ops.open;
				Cx.notify();
			});
		}
		let _ = Cx.update(|Cx| crate::background::op_finished(&Entity, Id, Cx));
		if let Some(Done) = OnDone {
			let _ = Cx.update(|Cx| Done(IsOk, Cx));
		}
	})
	.detach();
	Id

}

pub fn set_result(Cx: &mut App, Id: u64, Title: Option<String>, Action: Option<ResultAction>) {

	let Some(Entity) = Cx.try_global::<OpsGlobal>().map(|G| G.0.clone()) else { return };
	Entity.update(Cx, |Ops, Cx| {
		if let Some(Op) = Ops.ops.iter_mut().find(|O| O.id == Id) {
			if let Some(T) = Title {
				Op.title = T;
			}
			Op.action = Action;
		}
		Cx.notify();
	});

}

pub fn set_live_action(Cx: &mut App, Id: u64, Action: ResultAction) {

	let Some(Entity) = Cx.try_global::<OpsGlobal>().map(|G| G.0.clone()) else { return };
	Entity.update(Cx, |Ops, Cx| {
		if let Some(Op) = Ops.ops.iter_mut().find(|O| O.id == Id) {
			Op.action = Some(Action);
			Op.live = true;
		}
		Cx.notify();
	});

}

pub fn remove(Cx: &mut App, Id: u64) {

	let Some(Entity) = Cx.try_global::<OpsGlobal>().map(|G| G.0.clone()) else { return };
	Entity.update(Cx, |Ops, Cx| {
		Ops.ops.retain(|O| O.id != Id || O.phase == OpPhase::Running);
		Cx.notify();
	});

}

fn short(P: &Path) -> String {
	fw_core::history::display_name(P)
}

pub fn transfer(Cx: &mut App, kind: Transfer, Sources: Vec<std::path::PathBuf>, Dest: std::path::PathBuf) {
	transfer_inner(Cx, kind, Sources, Dest, None, None, None);
}

pub fn transfer_then(Cx: &mut App, kind: Transfer, Sources: Vec<std::path::PathBuf>, Dest: std::path::PathBuf, After: impl FnOnce(Vec<std::path::PathBuf>, &mut App) + 'static) {
	transfer_inner(Cx, kind, Sources, Dest, None, Some(Box::new(After)), None);
}

pub(crate) fn transfer_paste(
	Cx: &mut App,
	Window: AnyWindowHandle,
	kind: Transfer,
	Sources: Vec<std::path::PathBuf>,
	Dest: std::path::PathBuf,
	After: impl FnOnce(Vec<std::path::PathBuf>, &mut App) + 'static,
) {
	transfer_inner(Cx, kind, Sources, Dest, None, Some(Box::new(After)), Some(Window));
}

pub(crate) fn ask_waiting(Cx: &mut App) {

	if !Cx.global::<crate::settings::Settings>().conflict_in_dialog || crate::conflict_dialog::is_open(Cx) {
		return;
	}
	let Some(Ops) = Cx.try_global::<OpsGlobal>().map(|G| G.0.clone()) else { return };
	let Some((q, Owner)) = Ops.read(Cx).waiting_question() else { return };
	let Window = Owner.and_then(|w| paste_prompt_window(w, Cx));
	crate::conflict_dialog::show_shared(q.list, q.reply, Window, Cx);

}

fn paste_prompt_window(Origin: AnyWindowHandle, Cx: &App) -> Option<AnyWindowHandle> {

	if Cx.windows().iter().any(|w| w.window_id() == Origin.window_id()) {
		return Some(Origin);
	}
	crate::workspace::browser_windows(Cx).first().copied().or_else(|| Cx.active_window()).or_else(|| Cx.windows().first().copied())

}

#[cfg(windows)]
pub fn paste_virtual(Cx: &mut App, Dest: std::path::PathBuf, After: impl FnOnce(Vec<std::path::PathBuf>, &mut App) + 'static) {
	paste_virtual_with_owner(Cx, None, Dest, After);
}

pub(crate) fn paste_virtual_with_owner(
	Cx: &mut App,
	PasteWindow: Option<AnyWindowHandle>,
	Dest: std::path::PathBuf,
	After: impl FnOnce(Vec<std::path::PathBuf>, &mut App) + 'static,
) {

	if crate::archive_view::split(&Dest).is_some() {
		return;
	}
	let (Tx, Rx) = futures::channel::oneshot::channel();
	let LookIn = Dest.clone();
	let _ = std::thread::Builder::new().name("fw-vfiles-clash".into()).spawn(move || {
		let _ = Tx.send(fw_win::vfiles::clipboard_clashes(&LookIn).unwrap_or_default());
	});
	Cx.spawn(async move |Cx| {
		let Clashes = Rx.await.unwrap_or_default();
		let Choice = if Clashes.is_empty() {
			Some(fw_win::vfiles::Clash::KeepBoth)
		} else {
			let Asked = Cx.update(|Cx| {
				let Window = match PasteWindow {
					Some(Origin) => paste_prompt_window(Origin, Cx),
					None => Cx.active_window(),
				}?;
				Window
					.update(Cx, |_, Window, Cx| {
						let Message = if Clashes.len() == 1 {
							format!("{}: {}", t!("Bu ad hedefte zaten var"), Clashes[0])
						} else {
							format!("{} {}", Clashes.len(), t!("öğe hedefte zaten var"))
						};
						let Labels = vec![
							(t!("Değiştir").into(), crate::prompt::Kind::Primary),
							(t!("Atla").into(), crate::prompt::Kind::Normal),
							(t!("İkisini de tut").into(), crate::prompt::Kind::Normal),
							(t!("İptal").into(), crate::prompt::Kind::Normal),
						];
						crate::prompt::pick_rich(t!("Yapıştır"), Message, None, Labels, Window, Cx)
					})
					.ok()
			});
			match Asked {
				Some(Rx) => match Rx.await {
					Ok(0) => Some(fw_win::vfiles::Clash::Replace),
					Ok(1) => Some(fw_win::vfiles::Clash::Skip),
					Ok(2) => Some(fw_win::vfiles::Clash::KeepBoth),
					_ => None,
				},
				None => Some(fw_win::vfiles::Clash::KeepBoth),
			}
		};
		if let Some(Clash) = Choice {
			Cx.update(|Cx| paste_virtual_as(Cx, PasteWindow, Dest, Clash, After));
		}
	})
	.detach();

}

fn paste_virtual_as(
	Cx: &mut App,
	PasteWindow: Option<AnyWindowHandle>,
	Dest: std::path::PathBuf,
	Clash: fw_win::vfiles::Clash,
	After: impl FnOnce(Vec<std::path::PathBuf>, &mut App) + 'static,
) {

	let Title = format!("{}: {}", t!("Yapıştırılıyor"), short(&Dest));
	let Unread = t!("Kaynaktan okunamadı").to_string();
	let Arrived = Arc::new(std::sync::Mutex::new(Vec::new()));
	let Out = Arrived.clone();
	start_tracked(
		Cx,
		Title,
		move |T| {
			let Got = fw_win::vfiles::paste_clipboard_with(
				&Dest,
				Clash,
				&mut |P| {
					let Current = P.current.map(str::to_string);
					if P.bytes.1 > 0 {
						T.bytes.set(P.bytes.0, P.bytes.1);
						(T.on_progress)(1000, (u128::from(P.bytes.0.min(P.bytes.1)) * 1000 / u128::from(P.bytes.1)) as u32, Current);
					} else {
						(T.on_progress)(P.files.1.max(1) as u32, P.files.0 as u32, Current);
					}
				},
				&T.cancel,
			)?;
			*Out.lock().unwrap() = Got.arrived;
			if Got.failed > 0 {
				anyhow::bail!("{Unread} ({}): {}", Got.failed, Got.first_error.unwrap_or_default());
			}
			Ok(!Got.cancelled)
		},
		Some(Box::new(move |_, Cx| {
			let List = std::mem::take(&mut *Arrived.lock().unwrap());
			After(List, Cx)
		})),
		PasteWindow,
	);

}

#[allow(clippy::type_complexity)]
static ARRIVING: std::sync::Mutex<Vec<(u64, std::path::PathBuf, std::time::SystemTime, Vec<String>)>> = std::sync::Mutex::new(Vec::new());
static ARRIVING_NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

struct Arriving(u64);
impl Arriving {
	fn bringing(Dest: &std::path::Path, Sources: &[std::path::PathBuf]) -> Self {

		let Id = ARRIVING_NEXT.fetch_add(1, Ordering::Relaxed);
		let Names = Sources.iter().filter_map(|S| S.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
		ARRIVING.lock().unwrap().push((Id, Dest.to_path_buf(), std::time::SystemTime::now(), Names));
		Arriving(Id)

	}
}
impl Drop for Arriving {
	fn drop(&mut self) {
		ARRIVING.lock().unwrap().retain(|(Id, _, _, _)| *Id != self.0);
	}
}

pub fn arriving_names_in(Dir: &std::path::Path) -> Vec<String> {
	ARRIVING.lock().unwrap().iter().filter(|(_, D, _, _)| D.as_path() == Dir).flat_map(|(_, _, _, n)| n.iter().cloned()).collect()
}

pub fn still_arriving(Item: &std::path::Path) -> bool {

	let Some(Parent) = Item.parent() else { return false };
	let Jobs: Vec<std::time::SystemTime> = ARRIVING.lock().unwrap().iter().filter(|(_, D, _, _)| D.as_path() == Parent).map(|(_, _, T, _)| *T).collect();
	if Jobs.is_empty() {
		return false;
	}
	let Made = std::fs::metadata(Item).and_then(|M| M.created()).ok();
	Made.is_some_and(|M| Jobs.iter().any(|T| M + std::time::Duration::from_secs(1) >= *T))

}

pub fn transfer_replayed(Cx: &mut App, kind: Transfer, Sources: Vec<std::path::PathBuf>, Dest: std::path::PathBuf, Names: fileops::Names) {
	transfer_inner(Cx, kind, Sources, Dest, Some(Names), None, None);
}

#[allow(clippy::type_complexity)]
fn transfer_inner(
	Cx: &mut App,
	kind: Transfer,
	Sources: Vec<std::path::PathBuf>,
	Dest: std::path::PathBuf,
	Replay: Option<fileops::Names>,
	After: Option<Box<dyn FnOnce(Vec<std::path::PathBuf>, &mut App)>>,
	PasteWindow: Option<AnyWindowHandle>,
) {

	if kind == Transfer::Move && !Sources.iter().any(|P| fw_core::hyperdrive::is_cloud(P)) {
		Cx.defer(move |Cx| {
			crate::workspace::release_paths(&Sources, Cx);
			transfer_now(Cx, kind, Sources, Dest, Replay, After, PasteWindow);
		});
		return;
	}
	transfer_now(Cx, kind, Sources, Dest, Replay, After, PasteWindow);

}

fn copy_out_of_archive(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Dest: std::path::PathBuf) {

	let Title = format!("{} {} → {}", t!("Arşivden kopyalanıyor:"), named(&Sources), short(&Dest));
	let Route = route_of(&Sources, &Dest);
	let (Reread, noted) = reread_after();
	let OnDone: OnDone = Box::new(move |_, Cx: &mut App| {
		Reread(Cx);
		Cx.refresh_windows();
	});
	let Id = start_with_id(
		Cx,
		Title,
		move |T| {
			let Cancel = T.cancel.clone();
			let mut Prog = archive_progress(&T);
			let Real = match crate::archive_view::extract_items(&Sources, &|| Cancel.load(Ordering::Relaxed), &mut Prog) {
				Ok(R) => R,
				Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => return Ok(false),
				Err(E) => return Err(E),
			};
			noted.note(Transfer::Copy, &Real, &Dest);
			fileops::transfer_tracked(Transfer::Copy, &Real, &Dest, T.clone())
		},
		Some(OnDone),
	);
	set_route(Cx, Id, Route);

}

fn transfer_now(
	Cx: &mut App,
	kind: Transfer,
	Sources: Vec<std::path::PathBuf>,
	Dest: std::path::PathBuf,
	Replay: Option<fileops::Names>,
	After: Option<Box<dyn FnOnce(Vec<std::path::PathBuf>, &mut App)>>,
	PasteWindow: Option<AnyWindowHandle>,
) {

	if fw_core::hyperdrive::is_cloud(&Dest) || Sources.iter().any(|P| fw_core::hyperdrive::is_cloud(P)) {
		#[cfg(windows)]
		cloud_transfer(Cx, kind, Sources, Dest, After, PasteWindow);
		return;
	}
	let Record = Replay.is_none();
	if let Some((Archive, Inner)) = crate::archive_view::split(&Dest) {
		crate::archive_view::add_into(Cx, Archive, Inner, Sources);
		return;
	}
	if Sources.first().is_some_and(|P| crate::archive_view::is_browsable_path_by_name(P)) && crate::archive_view::needs_extract(&Sources) {
		copy_out_of_archive(Cx, Sources, Dest);
		return;
	}
	if fw_win::ftp::is_remote(&Dest) {
		let Url = Dest.to_string_lossy().replace('\\', "/");
		let Title = format!("{}: {} → {}", t!("Kopyalanıyor"), named(&Sources), short(&Dest));
		let Route = route_of(&Sources, &Dest);
		let (Reread, noted) = reread_after();
		let OnDone: OnDone = Box::new(move |_, Cx: &mut App| {
			if let Some(F) = After {
				F(Vec::new(), Cx);
			}
			Reread(Cx);
		});
		let Id = start_tracked(
			Cx,
			Title,
			move |T| {
				noted.note(kind, &Sources, &Dest);
				let There = fw_win::remote::list(&Url)?;
				let Same = |A: &str, B: &str| fw_win::remote::same_name(&Url, A, B);
				let NoAsk = |List: &[fw_win::fastcopy::Conflict]| Some(vec![fw_win::fastcopy::Resolve::KeepBoth; List.len()]);
				let Ask: &dyn Fn(&[fw_win::fastcopy::Conflict]) -> Option<Vec<fw_win::fastcopy::Resolve>> = match &T.ask {
					Some(Ask) => Ask,
					None => &NoAsk,
				};
				let Some(Plan) = plan_upload(&Sources, &Dest, &There, &Same, Ask) else { return Ok(false) };
				let Some(Sent) = upload_planned(Plan, &T.cancel, |S, Name| fw_win::remote::upload_tree_as(S, &Url, Name))? else { return Ok(false) };
				if kind == Transfer::Move && !Sent.is_empty() {
					fileops::delete(&Sent, false)?;
				}
				Ok(true)
			},
			Some(OnDone),
			PasteWindow,
		);
		set_route(Cx, Id, Route);
		return;
	}
	let Verb = match kind {
		Transfer::Copy => t!("Kopyalanıyor"),
		Transfer::Move => t!("Taşınıyor"),
	};
	let Title = format!("{Verb}: {} → {}", named(&Sources), short(&Dest));
	let S = Cx.global::<crate::settings::Settings>();
	let (Fast, Verify, Limit, QueueOne) = (S.fast_file_ops, S.copy_verify.engine(), u64::from(S.copy_speed_limit) << 20, S.copy_queue_one);
	fw_win::fastcopy::DROP_WSL_ZONE.store(S.wsl_drop_zone, std::sync::atomic::Ordering::Relaxed);
	fw_win::fastcopy::set_disk_overrides(S.copy_disk_kinds.iter().map(|(Drive, kind)| (Drive.clone(), *kind)).collect());
	let Arrived = Arc::new(std::sync::Mutex::new(Vec::<std::path::PathBuf>::new()));
	let Landed = Arrived.clone();
	let Top = Dest.clone();
	let (Reread, noted) = reread_after();
	let Tagged = if kind == Transfer::Move { crate::tags::under(Cx, &Sources) } else { Vec::new() };
	let TagMoves = Arc::new(std::sync::Mutex::new(Vec::<(std::path::PathBuf, std::path::PathBuf)>::new()));
	let TagsWent = TagMoves.clone();
	let OnDone: OnDone = Box::new(move |_, Cx: &mut App| {
		crate::tags::follow(Cx, &std::mem::take(&mut *TagMoves.lock().unwrap()));
		if let Some(F) = After {
			F(std::mem::take(&mut *Arrived.lock().unwrap()), Cx);
		}
		Reread(Cx);
		Cx.refresh_windows();
	});
	let Words = match kind {
		Transfer::Copy => t!("{items} kopyalanıyor: {dest}"),
		Transfer::Move => t!("{items} taşınıyor: {dest}"),
	}
	.replace("{items}", &named(&Sources))
	.replace("{dest}", &short(&Dest));
	let OpenDest = Dest.clone();
	let Mark = Arc::new(std::sync::Mutex::new(None::<std::path::PathBuf>));
	let Marker = Mark.clone();
	let Listed = Sources.clone();
	let Route = route_of(&Sources, &Dest);
	let queue_slot = transfer_queue().reserve();
	let Id = start_tracked(Cx, Title, move |T| {
		let _queue_slot = queue_slot;
		if QueueOne && !_queue_slot.wait_turn(&T.cancel, || {
			(T.on_progress)(0, 0, Some(t!("Sırada bekliyor…").to_string()));
		}) {
			return Ok(false);
		}
		let _arriving = Arriving::bringing(&Dest, &fw_win::wide::long_names(&Sources));
		let mut Touched = fw_win::wide::long_names(&Sources);
		Touched.extend(Sources.iter().filter(|S| S.to_string_lossy().contains('~')).cloned());
		noted.note(kind, &Touched, &Dest);
		T.set_verify(Verify);
		T.limit.store(Limit, Ordering::Relaxed);
		*T.names.lock().unwrap() = Replay.unwrap_or_default();
		let R = if Fast && !is_shell_name(&Dest) && !Sources.iter().any(|S| is_shell_name(S)) && !copy_hook_stand_ins(&Sources, &std::env::temp_dir()) {
			fw_win::fastcopy::transfer(kind, &Sources, &Dest, T.clone())
		} else {
			fileops::transfer_tracked(kind, &Sources, &Dest, T.clone())
		};
		let Pairs = T.results.lock().unwrap().clone();
		*TagsWent.lock().unwrap() = fw_core::tags::moved_to(&Tagged, &Pairs);
		let mut Tops: Vec<std::path::PathBuf> = Vec::new();
		let mut Seen = std::collections::HashSet::new();
		for (_, Dst) in &Pairs {
			if let Some(First) = Dst.strip_prefix(&Top).ok().and_then(|Rel| Rel.components().next()) {
				let P = Top.join(First);
				if Seen.insert(P.clone()) {
					Tops.push(P);
				}
			}
		}
		if comes_from_elsewhere(&Sources, &Top) {
			crate::places::note_arrivals(&Tops);
		}
		*Landed.lock().unwrap() = Tops;
		if Record && !Pairs.is_empty() {
			*Marker.lock().unwrap() = Pairs.first().map(|(_, Made)| Made.clone());
			crate::undo::push(crate::undo::UndoOp::Transferred { kind, pairs: Pairs });
		}
		R
	}, Some(OnDone), PasteWindow);
	set_extras(Cx, Id, Some(Words), Some(OpenDest), Record.then_some(Mark));
	set_names(Cx, Id, &Listed);
	set_route(Cx, Id, Route);

}

#[cfg(windows)]
fn cloud_transfer(
	Cx: &mut App, kind: Transfer, Sources: Vec<std::path::PathBuf>, Dest: std::path::PathBuf,
	After: Option<Box<dyn FnOnce(Vec<std::path::PathBuf>, &mut App)>>, PasteWindow: Option<AnyWindowHandle>,
) {

	use crate::hyperdrive::transfer;
	use fw_core::hyperdrive::{CloudPath, is_cloud};
	let Some(Generation) = transfer::generation() else { return };
	let Verb = if kind == Transfer::Move { t!("Taşınıyor") } else { t!("Kopyalanıyor") };
	let Title = format!("hyperdrive · {Verb}: {} → {}", named(&Sources), short(&Dest));
	let QueueOne = Cx.global::<crate::settings::Settings>().copy_queue_one;
	let slot = transfer_queue().reserve();
	let Listed = Sources.clone();
	let Route = route_of(&Sources, &Dest);
	let Arrived = Arc::new(parking_lot::Mutex::new(Vec::new()));
	let Landed = Arrived.clone();
	let (Reread, noted) = reread_after();
	let mut Folders = HashSet::new();
	if let Some(P) = CloudPath::parse(&Dest) {
		Folders.insert(P.address());
	}
	for P in &Sources {
		if let Some(Parent) = CloudPath::parse(P).and_then(|P| P.parent()) {
			Folders.insert(Parent.address());
		}
	}
	let OnDone: OnDone = Box::new(move |_, Cx| {
		if let Some(F) = After {
			F(std::mem::take(&mut *Arrived.lock()), Cx);
		}
		Reread(Cx);
		crate::workspace::reread_cloud(&Folders, Cx);
	});
	let Id = start_tracked(Cx, Title, move |T| {
		let _slot = slot;
		if QueueOne && !_slot.wait_turn(&T.cancel, || (T.on_progress)(0, 0, Some(t!("Sırada bekliyor…").into()))) {
			return Ok(false);
		}
		if !is_cloud(&Dest) && Dest.is_absolute() {
			noted.note_made(std::slice::from_ref(&Dest));
		} else if kind == Transfer::Move && Sources.iter().all(|S| S.is_absolute() && !is_cloud(S)) {
			noted.note_delete(&Sources);
		}
		transfer::run(Generation, kind, &Sources, &Dest, &T, |P| Landed.lock().push(P))
	}, Some(OnDone), PasteWindow);
	mark_cloud(Cx, Id);
	set_names(Cx, Id, &Listed);
	set_route(Cx, Id, Route);

}

#[cfg(windows)]
pub(crate) fn cloud_cancel(Cx: &App, Id: u64) -> Option<Arc<AtomicBool>> {

	let Ops = Cx.try_global::<OpsGlobal>()?.0.read(Cx);
	Some(Ops.ops.iter().find(|Op| Op.id == Id)?.cancel.clone())

}

#[cfg(windows)]
pub(crate) fn mark_cloud(Cx: &mut App, Id: u64) {
	if let Some(Entity) = Cx.try_global::<OpsGlobal>().map(|G| G.0.clone()) {
		Entity.update(Cx, |Ops, _| {
			if let Some(Op) = Ops.ops.iter_mut().find(|O| O.id == Id) {
				Op.cloud_transfer = true;
			}
		});
	}
}

struct Noted(Arc<std::sync::Mutex<fw_core::touched::Touched>>);
impl Noted {
	fn note(&self, kind: Transfer, Sources: &[std::path::PathBuf], Dest: &Path) {
		*self.0.lock().unwrap() = fw_core::touched::Touched::by_transfer(kind == Transfer::Move, Sources, Dest, mapped_drives(), fw_win::localized::is_network);
	}

	fn note_made(&self, Dirs: &[std::path::PathBuf]) {
		*self.0.lock().unwrap() = within(Dirs);
	}

	fn note_delete(&self, Paths: &[std::path::PathBuf]) {
		*self.0.lock().unwrap() = fw_core::touched::Touched::by_delete(Paths, mapped_drives(), fw_win::localized::is_network);
	}
}

pub(crate) fn within(Dirs: &[std::path::PathBuf]) -> fw_core::touched::Touched {
	fw_core::touched::Touched::within(Dirs, mapped_drives(), fw_win::localized::is_network)
}

fn mapped_drives() -> fw_core::touched::Mapped {
	fw_core::touched::Mapped::new(fw_win::drives::mapped_drives())
}

fn reread_after() -> (impl FnOnce(&mut App) + 'static, Noted) {

	let Touched = Arc::new(std::sync::Mutex::new(fw_core::touched::Touched::default()));
	let noted = Noted(Touched.clone());
	let Reread = move |Cx: &mut App| {
		let Touched = std::mem::take(&mut *Touched.lock().unwrap());
		crate::workspace::reread_touched(&Touched, Cx);
	};
	(Reread, noted)

}

fn comes_from_elsewhere(Sources: &[std::path::PathBuf], Dest: &std::path::Path) -> bool {

	let Root = |P: &std::path::Path| P.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
	Sources.iter().any(|S| is_shell_name(S) || Root(S) != Root(Dest))

}

pub fn set_extras(Cx: &mut App, Id: u64, Words: Option<String>, OpenDest: Option<std::path::PathBuf>, UndoMark: Option<Arc<std::sync::Mutex<Option<std::path::PathBuf>>>>) {

	let Some(Entity) = Cx.try_global::<OpsGlobal>().map(|G| G.0.clone()) else { return };
	Entity.update(Cx, |Ops, Cx| {
		if let Some(Op) = Ops.ops.iter_mut().find(|O| O.id == Id) {
			Op.words = Words;
			Op.open_dest = OpenDest;
			Op.undo_mark = UndoMark;
		}
		Cx.notify();
	});

}

pub fn set_names(Cx: &mut App, Id: u64, Paths: &[std::path::PathBuf]) {

	if Paths.len() < 2 {
		return;
	}
	let Names: Vec<String> = Paths.iter().take(200usize).map(|P| fw_core::history::display_name(P)).collect();
	let Total = Paths.len();
	let Some(Entity) = Cx.try_global::<OpsGlobal>().map(|G| G.0.clone()) else { return };
	Entity.update(Cx, |Ops, _| {
		if let Some(Op) = Ops.ops.iter_mut().find(|O| O.id == Id) {
			Op.names = Names;
			Op.names_total = Total;
		}
	});

}

#[derive(Clone, Debug, Default, PartialEq)]
struct Route {
	from: Option<String>,
	to: Option<String>,
}

fn whole_path(P: &Path) -> Option<String> {

	if let Some(folder) = fw_core::hyperdrive::CloudPath::parse(P) {
		return Some(folder.address().to_string_lossy().into_owned());
	}
	let Text = P.to_string_lossy();
	if fw_win::ftp::is_remote(P) {
		return Some(fw_core::history::redact_credentials(&Text.replace('\\', "/")));
	}
	(!Text.starts_with("::")).then(|| Text.into_owned())

}

fn route_of(Sources: &[std::path::PathBuf], Dest: &Path) -> Route {

	let From = match Sources {
		[] => None,
		[One] => whole_path(One),
		[First, Rest @ ..] => match First.parent() {
			Some(Dir) if Rest.iter().all(|P| P.parent().is_some_and(|D| D.as_os_str() == Dir.as_os_str())) => whole_path(Dir),
			_ => Some(t!("Birden çok klasör").to_string()),
		},
	};
	Route { from: From, to: whole_path(Dest) }

}

fn set_route(Cx: &mut App, Id: u64, Route: Route) {

	let Some(Entity) = Cx.try_global::<OpsGlobal>().map(|G| G.0.clone()) else { return };
	Entity.update(Cx, |Ops, Cx| {
		if let Some(Op) = Ops.ops.iter_mut().find(|O| O.id == Id) {
			Op.route = Route;
		}
		Cx.notify();
	});

}

fn path_lines(path: &str) -> String {
	xfer::middle_truncate(path, 100).replace('\\', "\\\u{200B}").replace('/', "/\u{200B}")
}

fn render_route(Op: &OpState, P: &Palette) -> Vec<AnyElement> {
	[("op-from", t!("Kaynak:"), &Op.route.from), ("op-to", t!("Hedef:"), &Op.route.to)]
		.into_iter()
		.filter_map(|(Key, Label, path)| {
			let path = path.clone()?;
			let Shown = crate::rtl::display_text(&path_lines(&path));
			Some(
				h_flex()
					.id((Key, Op.id as usize))
					.w_full()
					.min_w_0()
					.gap_1()
					.items_start()
					.text_xs()
					.text_color(P.text_secondary)
					.tooltip(move |_, Cx| fw_ui::tooltip::text(&path, Cx))
					.child(div().flex_shrink_0().text_color(P.text_tertiary).child(Label))
					.child(div().flex_1().min_w_0().child(Shown))
					.into_any_element(),
			)
		})
		.collect()
}

fn render_names(Op: &OpState, P: &Palette) -> AnyElement {

	let Names = &Op.names;
	let Total = Op.names_total.max(Names.len());
	let mut List = v_flex().gap(space::XXS).pt(space::XS).text_size(typography::CAPTION.size).text_color(P.text_secondary);

	for n in Names.iter().take(200usize) {
		List = List.child(
			h_flex()
				.w_full()
				.min_w_0()
				.gap(space::BADGE_X)
				.items_center()
				.child(div().flex_shrink_0().child("•"))
				.child(
					div()
						.flex_1()
						.min_w_0()
						.whitespace_nowrap()
						.overflow_hidden()
						.text_ellipsis()
						.child(crate::rtl::display_text(n)),
				),
		);
	}
	let Shown = Names.len().min(200usize);
	if Total > Shown {
		let More = Total - Shown;
		List = List.child(
			div()
				.pt(space::XS)
				.text_color(P.text_tertiary)
				.child(t!("ve {n} öğe daha").replace("{n}", &More.to_string())),
		);
	}

	if Names.len() > 8 {
		scrollable::Vertical {
			id: ("op-names", Op.id).into(),
			max_height: scroll::STATUS_NAMES_MAX,
			content: List,
			mode: crate::folder_view::scrollbar_mode(),
		}.into_any_element()
	} else {
		List.into_any_element()
	}

}

pub fn offer_resume(Cx: &mut App) {

	let Found = Cx.background_spawn(async {
		std::thread::sleep(std::time::Duration::from_millis(700));
		fw_win::fastcopy::interrupted()
	});
	Cx.spawn(async move |Cx| {
		let List = Found.await;
		let Some(Job) = List.into_iter().next() else { return };
		Cx.update(|Cx| {
			let Some(w) = Cx.active_window().or_else(|| Cx.windows().first().copied()) else { return };
			let _ = w.update(Cx, |_, Window, Cx| ask_resume(Job, Window, Cx));
		});
	})
	.detach();

}

fn ask_resume(Job: fw_win::fastcopy::Interrupted, Window: &mut gpui::Window, Cx: &mut App) {

	use crate::prompt::{Button, Kind};
	let Title = match Job.kind {
		Transfer::Copy => t!("Yarıda kalan bir kopyalama var"),
		Transfer::Move => t!("Yarıda kalan bir taşıma var"),
	};
	let What = format!("{} → {}", named(&Job.sources), short(&Job.dest));
	let Msg = format!(
		"{What}\n{} / {} {}\n\n{}",
		Job.done.min(Job.files),
		Job.files,
		t!("dosya tamamlandı"),
		t!("Kaldığı yerden devam edilsin mi? Tamamlanan dosyalar kaynaklarıyla yeniden karşılaştırılır, yarım kalanlar baştan kopyalanır.")
	);
	let (J1, J2) = (Job.clone(), Job.clone());
	crate::prompt::show(
		Title,
		Some(Msg),
		None,
		vec![
			Button::new(t!("Devam et"), Kind::Primary, move |_, _, Cx| {
				resume_job(Cx, J1.clone());
				offer_resume(Cx);
				Ok(())
			}),
			Button::new(t!("Vazgeç"), Kind::Normal, move |_, _, Cx| {
				fw_win::fastcopy::discard(&J2.journal);
				offer_resume(Cx);
				Ok(())
			}),
			Button::new(t!("Sonra"), Kind::Normal, |_, _, _| Ok(())),
		],
		Window,
		Cx,
	);

}

pub fn resume_job(Cx: &mut App, Job: fw_win::fastcopy::Interrupted) {

	let Verb = match Job.kind {
		Transfer::Copy => t!("Kopyalanıyor"),
		Transfer::Move => t!("Taşınıyor"),
	};
	let Title = format!("{Verb}: {} → {}", named(&Job.sources), short(&Job.dest));
	let Limit = u64::from(Cx.global::<crate::settings::Settings>().copy_speed_limit) << 20;
	let (Reread, noted) = reread_after();
	let OnDone: OnDone = Box::new(move |_, Cx: &mut App| Reread(Cx));
	start_with(Cx, Title, move |T| {
		noted.note(Job.kind, &Job.sources, &Job.dest);
		T.limit.store(Limit, Ordering::Relaxed);
		fw_win::fastcopy::resume(&Job.journal, T)
	}, Some(OnDone));

}

pub fn archive_progress_pub(T: &Tracker) -> impl FnMut(fw_archive::Progress) + '_ {
	archive_progress(T)
}

fn wait_while_paused(Paused: &AtomicBool, Cancel: &AtomicBool) {
	while Paused.load(Ordering::Relaxed) && !Cancel.load(Ordering::Relaxed) {
		std::thread::sleep(Duration::from_millis(50));
	}
}

fn archive_progress(T: &Tracker) -> impl FnMut(fw_archive::Progress) + '_ {
	move |P: fw_archive::Progress| {
		wait_while_paused(&T.paused, &T.cancel);
		let Total = P.total_bytes.max(1);
		let Done = (P.done_bytes.min(Total) * 1000 / Total) as u32;
		T.bytes.set(P.done_bytes, P.total_bytes);
		(T.on_progress)(1000, Done, Some(P.current))
	}
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExtractTo {
	Here,
	Named,
	Smart,
	Into(std::path::PathBuf),
	NamedInto(std::path::PathBuf),
	SmartInto(std::path::PathBuf),
}

fn one_per_set(Archives: Vec<std::path::PathBuf>, SetOf: &dyn Fn(&std::path::Path) -> Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {

	let Key = |P: &std::path::Path| P.to_string_lossy().to_lowercase();
	let mut taken = std::collections::HashSet::new();
	let mut Out = Vec::new();
	for A in Archives {
		if taken.contains(&Key(&A)) {
			continue;
		}
		let Set = SetOf(&A);
		let First = Set.first().cloned().unwrap_or_else(|| A.clone());
		let Fresh = taken.insert(Key(&First));
		taken.extend(Set.iter().map(|P| Key(P)));
		taken.insert(Key(&A));
		if Fresh {
			Out.push(if Set.len() > 1 { First } else { A });
		}
	}
	Out

}

pub fn extract_to(Cx: &mut App, Archives: Vec<std::path::PathBuf>, To: ExtractTo) {

	let Probe = Cx.background_spawn(async move {
		let List = one_per_set(Archives, &|P| fw_archive::volume_set(P));
		let Need = List.iter().map(|A| crate::archive_view::needs_password_now(A)).collect::<Vec<bool>>();
		(List, Need)
	});
	Cx.spawn(async move |Cx| {
		let (Archives, Need) = Probe.await;
		Cx.update(|Cx| {
			let mut Ask = Vec::new();
			for (A, Need) in Archives.into_iter().zip(Need) {
				if Need { Ask.push(A) } else { extract_now(Cx, A, To.clone()) }
			}
			Ask.reverse();
			ask_then_extract(Cx, Ask, To);
		});
	})
	.detach();

}

pub fn extract_pick(Cx: &mut App, Archives: Vec<std::path::PathBuf>) {

	if Archives.is_empty() {
		return;
	}
	let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
	let Title = t!("Çıkarılacak klasör").to_string();
	fw_win::sta::run(move |Owner| {
		let _ = Tx.send(fw_win::dialogs::pick(Owner, &Title, fw_win::dialogs::Pick::Folder));
	});
	Cx.spawn(async move |Cx| {
		let Ok(Some(Dir)) = Rx.await else { return };
		Cx.update(|Cx| {
			let To = if Archives.len() == 1 { ExtractTo::Into(Dir) } else { ExtractTo::SmartInto(Dir) };
			extract_to(Cx, Archives, To);
		});
	})
	.detach();

}

pub fn copy_pick(Cx: &mut App, Sources: Vec<std::path::PathBuf>) {

	let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
	let Title = t!("Klasöre kopyala").to_string();
	fw_win::sta::run(move |Owner| {
		let _ = Tx.send(fw_win::dialogs::pick(Owner, &Title, fw_win::dialogs::Pick::Folder));
	});
	Cx.spawn(async move |Cx| {
		let Ok(Some(Dest)) = Rx.await else { return };
		Cx.update(|Cx| transfer(Cx, Transfer::Copy, Sources, Dest));
	})
	.detach();

}

pub fn move_pick(Cx: &mut App, Sources: Vec<std::path::PathBuf>) {

	let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
	let Title = t!("Klasöre taşı").to_string();
	fw_win::sta::run(move |Owner| {
		let _ = Tx.send(fw_win::dialogs::pick(Owner, &Title, fw_win::dialogs::Pick::Folder));
	});
	Cx.spawn(async move |Cx| {
		let Ok(Some(Dest)) = Rx.await else { return };
		Cx.update(|Cx| transfer(Cx, Transfer::Move, Sources, Dest));
	})
	.detach();

}

pub(crate) fn ask_password_in_front(Cx: &mut App, Archive: std::path::PathBuf, Wrong: bool, Then: impl Fn(&mut App) + 'static) -> bool {

	let Main = crate::workspace::main_windows(Cx);
	let Front = Cx.active_window().filter(|A| Main.iter().any(|M| M.window_id() == A.window_id())).or_else(|| Main.first().copied());
	let Some(w) = Front else { return false };
	w.update(Cx, |_, Window, Cx| crate::archive_view::ask_password(Archive, Wrong, Window, Cx, Then)).is_ok()

}

fn ask_then_extract(Cx: &mut App, mut Rest: Vec<std::path::PathBuf>, To: ExtractTo) {

	let Some(Archive) = Rest.pop() else { return };
	let (A, T, R) = (Archive.clone(), To.clone(), Rest.clone());
	let Asked = ask_password_in_front(Cx, Archive.clone(), false, move |Cx| {
		extract_now(Cx, A.clone(), T.clone());
		let (R, T) = (R.clone(), T.clone());
		Cx.defer(move |Cx| ask_then_extract(Cx, R, T));
	});
	if Asked {
		return;
	}
	extract_now(Cx, Archive, To.clone());
	ask_then_extract(Cx, Rest, To);

}

fn extracted_to_recycle(Archive: &std::path::Path, LeftOut: bool, NoBin: &dyn Fn(&[std::path::PathBuf]) -> bool) -> Vec<std::path::PathBuf> {

	if LeftOut {
		return Vec::new();
	}
	let Set = fw_archive::volume_set(Archive);
	if NoBin(&Set) { Vec::new() } else { Set }

}

fn extract_now(Cx: &mut App, Archive: std::path::PathBuf, To: ExtractTo) {

	let Title = match &To {
		ExtractTo::Into(D) | ExtractTo::NamedInto(D) | ExtractTo::SmartInto(D) => format!("{} {} → {}", t!("Çıkarılıyor:"), short(&Archive), short(D)),
		_ => format!("{} {}", t!("Çıkarılıyor:"), short(&Archive)),
	};
	let Made = Arc::new(parking_lot::Mutex::new(None::<std::path::PathBuf>));
	let Made2 = Made.clone();
	let Links = Arc::new(AtomicU64::new(0));
	let LinksWork = Links.clone();
	let LinksDone = Links.clone();
	let (AskTx, mut AskRx) = futures::channel::mpsc::unbounded::<crate::archive_collision::Ask>();
	let Mains = crate::workspace::main_windows(Cx);
	let AskWindow = Cx.active_window().filter(|A| Mains.iter().any(|M| M.window_id() == A.window_id())).or_else(|| Mains.first().copied());
	Cx.spawn(async move |Cx| {
		while let Some(q) = AskRx.next().await {
			let Answer = if let Some(w) = AskWindow {
				match w.update(Cx, |_, Window, Cx| crate::archive_collision::prompt(&q.conflicts, Window, Cx)) {
					Ok(Rx) => Rx.await.ok().and_then(crate::archive_collision::choice),
					Err(_) => crate::archive_collision::choice_when_no_window(),
				}
			} else {
				crate::archive_collision::choice_when_no_window()
			};
			let _ = q.reply.send(Answer);
		}
	})
	.detach();
	let (taken, Recycle) = {
		let S = Cx.global::<crate::settings::Settings>();
		(S.extract_taken, S.recycle_after_extract)
	};
	let Spent = Arc::new(parking_lot::Mutex::new(Vec::<std::path::PathBuf>::new()));
	let Spent2 = Spent.clone();
	let (Reread, noted) = reread_after();
	let Work = move |T: Arc<Tracker>| {
		use fw_archive::Place;
		let mut Archive = Archive;
		let mut Parent = Archive.parent().map(|P| P.to_path_buf()).unwrap_or_default();
		let OwnFile = Archive.exists();
		if !OwnFile {
			if let Some((Outer, _)) = crate::archive_view::split_inside(&Archive) {
				if let Some(Real) = crate::archive_view::member_file_with(&Archive, &|| T.cancel.load(Ordering::Relaxed)) {
					Parent = Outer.parent().map(|P| P.to_path_buf()).unwrap_or_default();
					Archive = Real;
				}
			}
		}
		if T.cancel.load(Ordering::Relaxed) {
			return Ok(false);
		}
		let Opts = crate::archive_view::options(&Archive);
		crate::archive_view::forget_if_not_remembered(&Archive);
		let (Into, place) = match &To {
			ExtractTo::Here => (Parent.clone(), Place::Folder),
			ExtractTo::Named => (Parent.clone(), Place::Named),
			ExtractTo::Into(D) => (D.clone(), Place::Folder),
			ExtractTo::NamedInto(D) => (D.clone(), Place::Named),
			ExtractTo::Smart => (Parent.clone(), Place::Smart),
			ExtractTo::SmartInto(D) => (D.clone(), Place::Smart),
		};
		noted.note_made(std::slice::from_ref(&Into));
		let Cancel = T.cancel.clone();
		let mut Prog = archive_progress(&T);
		let Stop = || Cancel.load(Ordering::Relaxed);
		let Skipped = AtomicBool::new(false);
		let mut Ask = |Found: &[fw_archive::Clash]| {
			let Answers = ask_taken(&T, taken, &Archive, Found);
			Skipped.fetch_or(Answers.iter().flatten().any(|A| *A == fw_archive::Taken::Skip), Ordering::Relaxed);
			Answers
		};
		let ColCancel = T.cancel.clone();
		let mut Resolve = |Found: &[fw_archive::CaseConflict]| -> Option<fw_archive::CollisionChoice> {
			let (Tx, Rx) = std::sync::mpsc::channel();
			if AskTx.unbounded_send(crate::archive_collision::Ask { conflicts: Found.to_vec(), reply: Tx }).is_err() {
				return None;
			}
			loop {
				match Rx.recv_timeout(Duration::from_millis(200)) {
					Ok(Answer) => {
						Skipped.fetch_or(crate::archive_collision::choice_leaves_entries_out(Answer), Ordering::Relaxed);
						break Answer;
					}
					Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !ColCancel.load(Ordering::Relaxed) => {}
					Err(_) => break None,
				}
			}
		};
		match fw_archive::extract_asking_planned(&Archive, &Into, place, &Opts, &mut Ask, &mut Resolve, &mut Prog, &Stop) {
			Ok((Stats, Result)) => {
				LinksWork.store(Stats.skipped, Ordering::Relaxed);
				*Made2.lock() = (Result != Parent).then_some(Result);
				if Recycle && OwnFile {
					*Spent2.lock() = extracted_to_recycle(&Archive, Skipped.load(Ordering::Relaxed) || Stats.skipped > 0, &fw_win::fastrecycle::bin_refuses_any);
				}
				Ok(true)
			}
			Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => Ok(false),
			Err(E) => {
				if crate::archive_view::password_problem(&E) == Some(true) {
					crate::archive_view::set_password(&Archive, None);
				}
				Err(E)
			}
		}
	};
	let Done: OnDone = Box::new(move |IsOk, Cx| {
		Reread(Cx);
		let Dir = Made.lock().take();
		if let (true, Some(Dir), true) = (IsOk, Dir, Cx.global::<crate::settings::Settings>().open_after_extract) {
			if Dir.is_dir() {
				crate::workspace::route_ipc(Dir.to_string_lossy().into_owned(), Cx);
			}
		}
		let Spent = std::mem::take(&mut *Spent.lock());
		if IsOk && !Spent.is_empty() {
			delete(Cx, Spent, false);
		}
		if IsOk {
			crate::archive_collision::notify_skipped_links(LinksDone.load(Ordering::Relaxed), Cx);
		}
	});
	start_with(Cx, Title, Work, Some(Done));

}

fn plan_upload(
	Sources: &[std::path::PathBuf],
	Dest: &std::path::Path,
	There: &[fw_core::Entry],
	Same: &dyn Fn(&str, &str) -> bool,
	Ask: &dyn Fn(&[fw_win::fastcopy::Conflict]) -> Option<Vec<fw_win::fastcopy::Resolve>>,
) -> Option<Vec<(std::path::PathBuf, String)>> {

	use fw_win::fastcopy::{Conflict, Resolve};
	let mut Plan: Vec<(std::path::PathBuf, String)> = Vec::new();
	let mut Clashes: Vec<(Conflict, String)> = Vec::new();
	for S in Sources {
		let Name = S.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
		let Some(E) = There.iter().find(|E| Same(&E.name, &Name)) else {
			Plan.push((S.clone(), Name));
			continue;
		};
		let Meta = std::fs::metadata(S).ok();
		let SrcDir = Meta.as_ref().is_some_and(|M| M.is_dir());
		Clashes.push((
			Conflict {
				src: S.clone(),
				dst: Dest.join(&*E.name),
				src_dir: SrcDir,
				dst_dir: E.is_dir(),
				src_size: if SrcDir { 0 } else { Meta.as_ref().map_or(0, |M| M.len()) },
				dst_size: E.size,
				src_time: Meta.and_then(|M| M.modified().ok()),
				dst_time: u64::try_from(E.modified_ms).ok().filter(|Ms| *Ms > 0).map(|Ms| std::time::UNIX_EPOCH + Duration::from_millis(Ms)),
			},
			Name,
		));
	}
	if Clashes.is_empty() {
		return Some(Plan);
	}
	let Answers = Ask(&Clashes.iter().map(|(c, _)| c.clone()).collect::<Vec<_>>())?;
	for ((c, Name), R) in Clashes.into_iter().zip(Answers) {
		let R = if R == Resolve::Replace && c.mismatched() { Resolve::KeepBoth } else { R };
		let Wanted = match &R {
			Resolve::Skip => continue,
			Resolve::Replace => {
				Plan.push((c.src, Name));
				continue;
			}
			Resolve::As(n) if !n.trim().is_empty() && n.trim() == n && n != "." && n != ".." && !n.contains(['/', '\\']) => n.clone(),
			_ => Name,
		};
		let taken = |n: &str| There.iter().any(|E| Same(&E.name, n)) || Plan.iter().any(|(_, P)| Same(P, n));
		let Name = if taken(&Wanted) { fw_win::remote::kept_name(&Wanted, c.src_dir, &taken) } else { Wanted };
		Plan.push((c.src, Name));
	}
	Some(Plan)

}

fn upload_planned(
	Plan: Vec<(std::path::PathBuf, String)>,
	Cancel: &AtomicBool,
	mut Upload: impl FnMut(&std::path::Path, &str) -> std::io::Result<()>,
) -> std::io::Result<Option<Vec<std::path::PathBuf>>> {

	let mut Sent = Vec::new();
	for (S, Name) in Plan {
		if Cancel.load(Ordering::Relaxed) {
			return Ok(None);
		}
		Upload(&S, &Name)?;
		Sent.push(S);
	}
	Ok((!Cancel.load(Ordering::Relaxed)).then_some(Sent))

}

fn ask_taken(
	T: &Tracker,
	How: crate::settings::ExtractTaken,
	Archive: &std::path::Path,
	Found: &[fw_archive::Clash],
) -> Option<Vec<fw_archive::Taken>> {

	use crate::settings::ExtractTaken as H;
	use fw_archive::Taken;
	use fw_win::fastcopy::{Conflict, Resolve};
	let All = |A: Taken| Some(vec![A; Found.len()]);
	let Ask = match (How, &T.ask) {
		(H::Ask, Some(Ask)) => Ask,
		(H::Replace, _) => return All(Taken::Replace),
		(H::Skip, _) => return All(Taken::Skip),
		(H::KeepBoth | H::Ask, _) => return All(Taken::KeepBoth),
	};
	let List: Vec<Conflict> = Found
		.iter()
		.map(|c| {
			let There = std::fs::metadata(&c.there).ok();
			Conflict {
				src: Archive.join(&c.name),
				dst: c.there.clone(),
				src_dir: false,
				dst_dir: false,
				src_size: c.size,
				dst_size: There.as_ref().map_or(0, |M| M.len()),
				src_time: u64::try_from(c.modified_ms).ok().filter(|Ms| *Ms > 0).map(|Ms| std::time::UNIX_EPOCH + Duration::from_millis(Ms)),
				dst_time: There.and_then(|M| M.modified().ok()),
			}
		})
		.collect();
	let Answers = Ask(&List)?.into_iter().map(|A| match A {
		Resolve::Replace => Taken::Replace,
		Resolve::Skip => Taken::Skip,
		Resolve::KeepBoth => Taken::KeepBoth,
		Resolve::As(Name) => Taken::As(Name),
	});
	Some(Answers.collect())

}

pub fn compress_opts(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Dest: std::path::PathBuf, Format: fw_archive::Format, Level: u32, Opts: fw_archive::CompressOptions) {

	let Title = format!("{} {} → {}", t!("Sıkıştırılıyor:"), named(&Sources), short(&Dest));
	let (Reread, noted) = reread_after();
	start_with(Cx, Title, move |T| {
		noted.note_made(&Dest.parent().map(|P| vec![P.to_path_buf()]).unwrap_or_default());
		let Cancel = T.cancel.clone();
		let mut Prog = archive_progress(&T);
		match fw_archive::compress_with(&Sources, &Dest, Format, Level, &Opts, &mut Prog, &|| Cancel.load(Ordering::Relaxed)) {
			Ok(_) => Ok(true),
			Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => Ok(false),
			Err(E) => Err(E),
		}
	}, Some(Box::new(move |_, Cx: &mut App| Reread(Cx))));

}

pub fn compress_rar(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Dest: std::path::PathBuf, Level: u32, Password: Option<String>) {

	let Title = format!("{} {} → {}", t!("Sıkıştırılıyor:"), named(&Sources), short(&Dest));
	let (Reread, noted) = reread_after();
	start_with(Cx, Title, move |T| {
		noted.note_made(&Dest.parent().map(|P| vec![P.to_path_buf()]).unwrap_or_default());
		let Cancel = T.cancel.clone();
		let mut Prog = archive_progress(&T);
		match fw_archive::compress_rar(&Sources, &Dest, Level, Password.as_deref(), &mut Prog, &|| Cancel.load(Ordering::Relaxed)) {
			Ok(_) => Ok(true),
			Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => Ok(false),
			Err(E) => Err(E),
		}
	}, Some(Box::new(move |_, Cx: &mut App| Reread(Cx))));

}

pub fn compress(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Dest: std::path::PathBuf, Format: fw_archive::Format) {
	compress_level(Cx, Sources, Dest, Format, 5)
}

pub fn compress_level(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Dest: std::path::PathBuf, Format: fw_archive::Format, Level: u32) {

	let Title = format!("{} {} → {}", t!("Sıkıştırılıyor:"), named(&Sources), short(&Dest));
	let (Reread, noted) = reread_after();
	start_with(Cx, Title, move |T| {
		noted.note_made(&Dest.parent().map(|P| vec![P.to_path_buf()]).unwrap_or_default());
		let Cancel = T.cancel.clone();
		let mut Prog = archive_progress(&T);
		match fw_archive::compress(&Sources, &Dest, Format, Level, &mut Prog, &|| Cancel.load(Ordering::Relaxed)) {
			Ok(_) => Ok(true),
			Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => Ok(false),
			Err(E) => Err(E),
		}
	}, Some(Box::new(move |_, Cx: &mut App| Reread(Cx))));

}

pub fn convert_pictures(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Format: fw_convert::PictureFormat, Options: fw_convert::PictureOptions) {

	let Title = format!("{} {} → {}", t!("Dönüştürülüyor:"), named(&Sources), Format.label());
	let (Reread, noted) = reread_after();
	start_with(Cx, Title, move |T| {
		noted.note_made(&Sources.iter().filter_map(|P| P.parent().map(|D| D.to_path_buf())).collect::<Vec<_>>());
		let Progress = |Done: u32, Total: u32, Name: &str| (T.on_progress)(Total, Done, Some(Name.to_string()));
		let Convert = |Source: &std::path::Path| crate::convert_cli::menu_picture(Source, Format, &Options);
		let Outcomes = fw_win::convert::pictures_with(&Sources, &T.cancel, &Progress, &Convert);
		let Failed: Vec<(String, String)> = Outcomes
			.iter()
			.filter_map(|O| O.result.as_ref().err().map(|E| (fw_core::history::display_name(&O.source), format!("{E:#}"))))
			.collect();
		for (Name, Why) in &Failed {
			log::warn!("convert to {}: {Name}: {Why}", Format.label());
		}
		match Failed.first() {
			Some((Name, Why)) => anyhow::bail!(
				"{}",
				t!("{n} dosya dönüştürülemedi. İlki: {name}: {why}").replace("{n}", &Failed.len().to_string()).replace("{name}", Name).replace("{why}", Why)
			),
			None => Ok(Outcomes.len() == Sources.len()),
		}
	}, Some(Box::new(move |_, Cx: &mut App| Reread(Cx))));

}

pub fn convert_archives(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Format: fw_archive::Format) {

	let Title = format!("{} {} → {}", t!("Dönüştürülüyor:"), named(&Sources), Format.extension());
	start(Cx, Title, move |T| {
		let Cancel = T.cancel.clone();
		let mut Failed: Vec<(String, String)> = Vec::new();
		let n = Sources.len() as u64;
		for (I, Source) in Sources.iter().enumerate() {
			if Cancel.load(Ordering::Relaxed) {
				return Ok(false);
			}
			let I = I as u64;
			let mut Prog = |P: fw_archive::Progress| {
				let Total = P.total_bytes.max(1);
				let Done = ((I * 1000 + P.done_bytes.min(Total) * 1000 / Total) / n.max(1)) as u32;
				(T.on_progress)(1000, Done, Some(P.current));
			};
			match fw_archive::convert(Source, Format, 5, &mut Prog, &|| Cancel.load(Ordering::Relaxed)) {
				Ok(_) => {}
				Err(E) if E.downcast_ref::<fw_archive::Cancelled>().is_some() => return Ok(false),
				Err(E) => {
					log::warn!("convert to {}: {}: {E:#}", Format.extension(), Source.display());
					Failed.push((fw_core::history::display_name(Source), format!("{E:#}")));
				}
			}
		}
		match Failed.first() {
			Some((Name, Why)) => anyhow::bail!(
				"{}",
				t!("{n} dosya dönüştürülemedi. İlki: {name}: {why}").replace("{n}", &Failed.len().to_string()).replace("{name}", Name).replace("{why}", Why)
			),
			None => Ok(true),
		}
	});

}

pub fn convert_texts(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Format: fw_convert::TextFormat) {

	let Title = format!("{} {} → {}", t!("Dönüştürülüyor:"), named(&Sources), Format.label());
	start(Cx, Title, move |T| {
		let mut Failed: Vec<(String, String)> = Vec::new();
		let n = Sources.len() as u32;
		for (I, Source) in Sources.iter().enumerate() {
			if T.cancel.load(Ordering::Relaxed) {
				return Ok(false);
			}
			(T.on_progress)(n, I as u32, Some(fw_core::history::display_name(Source)));
			if let Err(E) = fw_convert::convert_text_file(Source, Format) {
				log::warn!("convert to {}: {}: {E:#}", Format.label(), Source.display());
				Failed.push((fw_core::history::display_name(Source), format!("{E:#}")));
			}
		}
		match Failed.first() {
			Some((Name, Why)) => anyhow::bail!(
				"{}",
				t!("{n} dosya dönüştürülemedi. İlki: {name}: {why}").replace("{n}", &Failed.len().to_string()).replace("{name}", Name).replace("{why}", Why)
			),
			None => Ok(true),
		}
	});

}

pub fn convert_audio(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Format: fw_convert::AudioFormat, Options: fw_convert::AudioOptions) {

	let Title = format!("{} {} → {}", t!("Dönüştürülüyor:"), named(&Sources), Format.label());
	let (Reread, noted) = reread_after();
	start_with(Cx, Title, move |T| {
		noted.note_made(&Sources.iter().filter_map(|P| P.parent().map(|D| D.to_path_buf())).collect::<Vec<_>>());
		let mut Progress = |Overall: f32, Name: &str| (T.on_progress)(1000, (Overall.clamp(0.0, 1.0) * 1000.0) as u32, Some(Name.to_string()));
		let Outcomes = crate::convert_audio::convert_files(&Sources, Format, &Options, &T.cancel, &mut Progress);
		let Failed: Vec<(String, String)> = Outcomes
			.iter()
			.filter_map(|O| O.result.as_ref().err().map(|E| (fw_core::history::display_name(&O.source), format!("{E:#}"))))
			.collect();
		for (Name, Why) in &Failed {
			log::warn!("convert to {}: {Name}: {Why}", Format.label());
		}
		match Failed.first() {
			Some((Name, Why)) => anyhow::bail!(
				"{}",
				t!("{n} dosya dönüştürülemedi. İlki: {name}: {why}").replace("{n}", &Failed.len().to_string()).replace("{name}", Name).replace("{why}", Why)
			),
			None => Ok(Outcomes.len() == Sources.len()),
		}
	}, Some(Box::new(move |_, Cx: &mut App| Reread(Cx))));

}

pub fn convert_videos(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Target: fw_convert::VideoTarget, Options: fw_convert::VideoOptions) {

	let Title = format!("{} {} → {}", t!("Dönüştürülüyor:"), named(&Sources), Target.label());
	let (Reread, noted) = reread_after();
	start_with(Cx, Title, move |T| {
		noted.note_made(&Sources.iter().filter_map(|P| P.parent().map(|D| D.to_path_buf())).collect::<Vec<_>>());
		let Progress = |Permille: u32, Name: &str| (T.on_progress)(1000, Permille, Some(Name.to_string()));
		let Outcomes = crate::convert_video::convert_all(&Sources, Target, &Options, &T.cancel, &Progress);
		let Failed: Vec<(String, String)> = Outcomes
			.iter()
			.filter_map(|(Source, R)| R.as_ref().err().map(|E| (fw_core::history::display_name(Source), format!("{E:#}"))))
			.collect();
		for (Name, Why) in &Failed {
			log::warn!("convert to {}: {Name}: {Why}", Target.label());
		}
		match Failed.first() {
			Some((Name, Why)) => anyhow::bail!(
				"{}",
				t!("{n} dosya dönüştürülemedi. İlki: {name}: {why}").replace("{n}", &Failed.len().to_string()).replace("{name}", Name).replace("{why}", Why)
			),
			None => Ok(Outcomes.len() == Sources.len()),
		}
	}, Some(Box::new(move |_, Cx: &mut App| Reread(Cx))));

}

pub fn convert_tables(Cx: &mut App, Sources: Vec<std::path::PathBuf>, Format: fw_convert::TableFormat, Options: fw_convert::TableOptions) {

	let Title = format!("{} {} → {}", t!("Dönüştürülüyor:"), named(&Sources), Format.label());
	let (Reread, noted) = reread_after();
	start_with(Cx, Title, move |T| {
		noted.note_made(&Sources.iter().filter_map(|P| P.parent().map(|D| D.to_path_buf())).collect::<Vec<_>>());
		let mut Failed: Vec<(String, String)> = Vec::new();
		let n = Sources.len() as u32;
		for (I, Source) in Sources.iter().enumerate() {
			if T.cancel.load(Ordering::Relaxed) {
				return Ok(false);
			}
			(T.on_progress)(n, I as u32, Some(fw_core::history::display_name(Source)));
			match crate::convert_table::convert_file(Source, Format, &Options, &T.cancel) {
				Ok(Some(_)) => {}
				Ok(None) => return Ok(false),
				Err(E) => {
					log::warn!("convert to {}: {}: {E:#}", Format.label(), Source.display());
					Failed.push((fw_core::history::display_name(Source), format!("{E:#}")));
				}
			}
		}
		match Failed.first() {
			Some((Name, Why)) => anyhow::bail!(
				"{}",
				t!("{n} dosya dönüştürülemedi. İlki: {name}: {why}").replace("{n}", &Failed.len().to_string()).replace("{name}", Name).replace("{why}", Why)
			),
			None => Ok(true),
		}
	}, Some(Box::new(move |_, Cx: &mut App| Reread(Cx))));

}

pub(crate) fn is_shell_name(P: &std::path::Path) -> bool {
	P.to_string_lossy().starts_with("::") || fw_win::ftp::is_remote(P)
}

pub(crate) fn copy_hook_stand_ins(Sources: &[std::path::PathBuf], Temp: &std::path::Path) -> bool {

	let Temp = Temp.to_string_lossy().trim_end_matches('\\').to_lowercase();
	!Temp.is_empty()
		&& !Sources.is_empty()
		&& Sources.iter().all(|S| {
			let P = S.to_string_lossy().to_lowercase();
			P.strip_prefix(&Temp).is_some_and(|Rest| Rest.starts_with('\\') && Rest.len() > 1)
				&& std::fs::read_dir(S).is_ok_and(|mut Entries| Entries.next().is_none())
		})

}

pub fn delete_in_shell(Cx: &mut App, Paths: Vec<std::path::PathBuf>, After: impl FnOnce(bool, &mut App) + 'static) {
	Cx.defer(move |Cx| {
		crate::workspace::release_paths(&Paths, Cx);
		delete_in_shell_now(Cx, Paths, After);
	});
}

fn delete_in_shell_now(Cx: &mut App, Paths: Vec<std::path::PathBuf>, After: impl FnOnce(bool, &mut App) + 'static) {

	let Title = format!("{} {}", t!("Kalıcı olarak siliniyor:"), named(&Paths));
	start_with_id(Cx, Title, move |T| fileops::delete_tracked(&Paths, true, T), Some(Box::new(move |IsOk, Cx| After(IsOk, Cx))));

}

pub fn delete(Cx: &mut App, Paths: Vec<std::path::PathBuf>, Permanent: bool) {
	delete_ex(Cx, Paths, Permanent, DeleteHistory::Record)
}

fn named(Paths: &[std::path::PathBuf]) -> String {

	let Some(First) = Paths.first() else { return crate::i18n::items(0) };
	let Name = short_name(&fw_core::history::display_name(First), 44);
	match Paths.len() - 1 {
		0 => Name,
		More => t!("{name} ve {n} öğe daha").replace("{name}", &Name).replace("{n}", &More.to_string()),
	}

}

fn short_name(Name: &str, Most: usize) -> String {

	let Chars: Vec<char> = Name.chars().collect();
	if Chars.len() <= Most {
		return Name.to_string();
	}
	let Tail = Most / 3;
	let Head = Most - Tail - 1;
	Chars[..Head].iter().chain(std::iter::once(&'…')).chain(Chars[Chars.len() - Tail..].iter()).collect()

}

pub(crate) enum DeleteHistory {
	Record,
	Ignore,
	Redo(crate::undo::RecycleReplay),
}

pub(crate) fn delete_ex(Cx: &mut App, Paths: Vec<std::path::PathBuf>, Permanent: bool, History: DeleteHistory) {
	Cx.defer(move |Cx| {
		crate::workspace::release_paths(&Paths, Cx);
		delete_now(Cx, Paths, Permanent, History);
	});
}

fn delete_now(Cx: &mut App, Paths: Vec<std::path::PathBuf>, Permanent: bool, History: DeleteHistory) {

	let Record = matches!(History, DeleteHistory::Record);
	for P in &Paths {
		crate::places::pins_follow(Cx, P, None);
	}
	let Title = if Permanent {
		format!("{} {}", t!("Kalıcı olarak siliniyor:"), named(&Paths))
	} else {
		format!("{} {}", t!("Geri dönüşüm kutusuna taşınıyor:"), named(&Paths))
	};
	let Refused = format!("{} {}", t!("Geri dönüşüm kutusu bunu almıyor:"), named(&Paths));
	let Fast = Cx.global::<crate::settings::Settings>().fast_file_ops;
	let FastBin = Cx.global::<crate::settings::Settings>().fast_recycle;
	let Mark = Arc::new(std::sync::Mutex::new(None::<std::path::PathBuf>));
	let Marker = Mark.clone();
	let Listed = Paths.clone();
	let Deleted = Paths.clone();
	let (Reread, noted) = reread_after();
	let OnDone: OnDone = Box::new(move |_, Cx: &mut App| {
		Reread(Cx);
		crate::disk_usage::forget_deleted(Cx, Deleted.clone());
		crate::tags::forget_deleted(Cx, Deleted);
		if !Permanent {
			crate::workspace::reload_bins(Cx);
		}
	});
	let Id = start_with_id(Cx, Title, move |T| {
		noted.note_delete(&Paths);
		fw_win::preview_host::release_paths(&Paths, std::time::Duration::from_secs(2));
		let R = if Permanent && Fast {
			fw_win::fastdelete::delete_permanent(&Paths, T.clone(), fw_win::fastdelete::threads_for(&Paths))
		} else if !Permanent && FastBin {
			let Rest = fw_win::fastrecycle::recycle(&Paths, &T);
			if Rest.is_empty() {
				Ok(true)
			} else {
				retitle_if_refused(&Rest, &T, Refused);
				fileops::delete_tracked(&Rest, false, T.clone())
			}
		} else {
			if !Permanent {
				retitle_if_refused(&Paths, &T, Refused);
			}
			fileops::delete_tracked(&Paths, Permanent, T.clone())
		};
		let Pairs = T.results.lock().unwrap().clone();
		if let DeleteHistory::Redo(mut Replay) = History {
			Replay.moved(Pairs);
		} else if Record && !Permanent && !Pairs.is_empty() {
			*Marker.lock().unwrap() = Pairs.first().map(|(_, Bin)| Bin.clone());
			crate::undo::push(crate::undo::UndoOp::Recycled { pairs: Pairs });
		}
		R
	}, Some(OnDone));
	if Record && !Permanent {
		set_extras(Cx, Id, None, None, Some(Mark));
	}
	set_names(Cx, Id, &Listed);

}

fn retitle_if_refused(Paths: &[std::path::PathBuf], T: &Arc<Tracker>, Title: String) {

	let (Paths, T) = (Paths.to_vec(), T.clone());
	let _ = std::thread::Builder::new().name("fw-bin-check".into()).spawn(move || {
		if fw_win::fastrecycle::bin_refuses_any(&Paths) {
			if let Some(Retitle) = &T.retitle {
				Retitle(Title);
			}
		}
	});

}

pub fn sync_taskbar(Ops: &Entity<Ops>, Cx: &mut App) {

	use fw_win::taskbar_progress::State;
	thread_local! {
		static LAST: std::cell::Cell<(State, usize)> = const { std::cell::Cell::new((State::None, 0)) };
	}
	let state = match Ops.read(Cx).taskbar() {
		State::Normal(v) => State::Normal((v * 1000.0).round() / 1000.0),
		State::Paused(v) => State::Paused((v * 1000.0).round() / 1000.0),
		State::Error(v) => State::Error((v * 1000.0).round() / 1000.0),
		S => S,
	};
	let Windows = crate::workspace::main_windows(Cx);
	if LAST.with(|L| L.get()) == (state, Windows.len()) {
		return;
	}
	LAST.with(|L| L.set((state, Windows.len())));
	for w in Windows {
		let _ = w.update(Cx, |_, Window, _| {
			use raw_window_handle::{HasWindowHandle, RawWindowHandle};
			if let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(Window).map(|h| h.as_raw()) {
				fw_win::taskbar_progress::set(h.hwnd.get(), state);
			}
		});
	}

}

pub fn render_button(Ops: &Entity<Ops>, P: &Palette, Cx: &App) -> AnyElement {

	let O = Ops.read(Cx);
	let Running = O.running();
	let Ring = O.ring_state();
	let (Open, Unseen) = (O.open, O.unseen_failure);
	let Ops = Ops.clone();
	let Color = if Unseen { P.danger } else if Running > 0 { P.accent } else { P.text };
	let Animate = crate::settings::animations();
	let RingColor = if Unseen { P.danger } else { P.accent };
	div()
		.id("status-center")
		.when(!Open, |D| D.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Durum Merkezi"), Cx)))
		.relative()
		.size(px(32.))
		.flex_shrink_0()
		.flex()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.text_color(Color)
		.when(Open, |D| D.bg(P.pressed))
		.when(!Open, |D| D.hover(|S| S.bg(P.hover)))
		.active(|S| S.bg(P.pressed))
		.children(crate::transfer_view::ring_layer(&Ring, RingColor, P.text, Animate))
		.children(crate::transfer_view::pulse_layer(&Ring, P.accent, Animate))
		.child(Icon::new(if Unseen { L::CircleAlert } else { L::ListChecks }).size(icon::MD))
		.when(Running == 0 && matches!(crate::installer::state(), crate::installer::State::Ready(_)), |D| {
			let Dot = div().absolute().top(px(5.)).right(px(5.)).size(px(7.)).rounded_full().bg(P.accent);
			let Fresh = crate::installer::ready_since().is_some_and(|T| T.elapsed() < std::time::Duration::from_secs(8));
			if Fresh {
				let Ring = P.accent;
				D.child(Dot).child(
					div()
						.absolute()
						.inset_0()
						.rounded(theme::RADIUS_SM)
						.border_2()
						.border_color(Ring)
						.with_animation(
							"sc-pulse",
							Animation::new(std::time::Duration::from_millis(1300)).repeat().with_easing(pulsating_between(0.0, 0.9)),
							|El, T| El.opacity(T),
						),
				)
			} else {
				D.child(Dot)
			}
		})
		.when(Running > 1, |D| {
			D.child(
				div()
					.absolute()
					.top(px(2.))
					.right(px(2.))
					.min_w(px(14.))
					.h(px(14.))
					.px(px(3.))
					.rounded_full()
					.bg(P.accent)
					.text_color(P.accent_text)
					.text_size(px(9.))
					.flex()
					.items_center()
					.justify_center()
					.child(Running.to_string()),
			)
		})
		.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
		.on_click(move |_, Window, Cx| {
			let Owner = Window.window_handle();
			Ops.update(Cx, |O, Cx| O.toggle(Owner, Cx))
		})
		.into_any_element()

}

pub fn render_flyout(Ops: &Entity<Ops>, P: &Palette, Top: Pixels, Cx: &App) -> Option<AnyElement> {

	let O = Ops.read(Cx);
	if !O.open || !O.in_window {
		return None;
	}
	let AnyFinished = O.ops.iter().any(|X| X.phase != OpPhase::Running);
	let mut List = v_flex().gap_1();
	for Op in O.ops.iter().rev() {
		List = List.child(render_op(Ops, Op, P, Cx));
	}
	let (CloseE, ClearE) = (Ops.clone(), Ops.clone());
	let Update = update_row(P);
	let Body: AnyElement = if O.ops.is_empty() && Update.is_some() {
		div().into_any_element()
	} else if O.ops.is_empty() {
		div()
			.py_6()
			.flex()
			.justify_center()
			.text_sm()
			.text_color(P.text_secondary)
			.child(t!("Devam eden dosya işlemleri yok"))
			.into_any_element()
	} else {
		div().id("sc-list").max_h(px(460.)).overflow_y_scroll().child(List).into_any_element()
	};
	Some(
		div()
			.absolute()
			.inset_0()
			.child(
				div()
					.id("sc-away")
					.absolute()
					.inset_0()
					.on_mouse_down(MouseButton::Left, move |_, _, Cx| CloseE.update(Cx, |O, Cx| O.close(Cx)))
					.on_mouse_down(MouseButton::Right, {
						let E = Ops.clone();
						move |_, _, Cx| E.update(Cx, |O, Cx| O.close(Cx))
					}),
			)
			.child(
				v_flex()
					.id("sc-flyout")
					.absolute()
					.top(Top)
					.right(px(8.))
					.w(px(400.))
					.p_1()
					.rounded(theme::RADIUS)
					.bg(P.card_bg)
					.border_1()
					.border_color(P.border)
					.shadow_lg()
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.child(
						h_flex()
							.px_3()
							.pt_2()
							.pb_2()
							.items_center()
							.child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(t!("Durum Merkezi")))
							.child(
								div()
									.id("sc-clear")
									.px_2()
									.py_1()
									.rounded(theme::RADIUS_SM)
									.text_xs()
									.border_1()
									.border_color(P.border)
									.when(!AnyFinished, |D| D.text_color(P.text_tertiary))
									.when(AnyFinished, |D| {
										D.hover(|S| S.bg(P.hover))
											.active(|S| S.bg(P.pressed))
											.on_click(move |_, _, Cx| ClearE.update(Cx, |O, Cx| O.clear_finished(Cx)))
									})
									.child(t!("Tamamlananları temizle")),
							),
					)
					.children(Update)
					.child(Body),
			)
			.into_any_element(),
	)

}

fn render_op(Ops: &Entity<Ops>, Op: &OpState, P: &Palette, Cx: &App) -> AnyElement {

	let Frac = fraction_of(Op.done, Op.total, Op.bytes.get());
	let IsPaused = Op.paused.load(Ordering::Relaxed);
	let Running = Op.phase == OpPhase::Running;
	let (OpsE, OpId) = (Ops.clone(), Op.id);
	let (Status, Color, icon) = match &Op.phase {
		OpPhase::Running if IsPaused => (t!("Duraklatıldı").to_string(), P.text_secondary, L::Pause),
		OpPhase::Running => {
			let Elapsed = Op.started.elapsed().as_secs_f32();
			let Pace = Op.stats.pace(Op.secs(), (Op.done, Op.total), Op.bytes.get());
			let Text = match Frac {
				None => format!("{} {}", Elapsed as u64, t!("sn")),
				Some(Frac) => {
					let mut Text = crate::i18n::pct(Frac * 100.0);
					if let Some(v) = Pace.speed.filter(|v| *v >= 1.0) {
						Text = format!("{Text} · {}", crate::transfer_view::speed_text(v));
					}
					match Pace.eta_secs {
						Some(R) => format!("{Text} · {}", time_left(R as f32)),
						None => format!("{Text} · {} {}", Elapsed as u64, t!("sn")),
					}
				}
			};
			(Text, P.text_secondary, L::LoaderCircle)
		}
		OpPhase::Done => (match Op.ended {
			Some(End) => completed_in(End.duration_since(Op.started).as_millis() as u64),
			None => t!("Tamamlandı").to_string(),
		}, P.accent, L::CircleCheck),
		OpPhase::Cancelled => (t!("İptal edildi").to_string(), P.text_secondary, L::CircleSlash),
		OpPhase::Failed(E) => (format!("{} {}", t!("Hata:"), crate::i18n::td(E)), P.danger, L::CircleAlert),
	};
	let IconColor = match &Op.phase {
		OpPhase::Running => P.accent,
		OpPhase::Done => gpui::rgb(0x30D158).into(),
		_ => Color,
	};
	h_flex()
		.id(("op", Op.id as usize))
		.group("op")
		.gap_3()
		.px_3()
		.py_2()
		.items_start()
		.rounded(theme::RADIUS_SM)
		.hover(|S| S.bg(P.hover))
		.child(div().pt(px(2.)).child(Icon::new(icon).size(icon::MD).text_color(IconColor)))
		.child(
			v_flex()
				.flex_1()
				.min_w_0()
				.gap_1()
				.child({
					let HasNames = Op.names.len() >= 2;
					let OpId = Op.id;
					let Ops = Ops.clone();
					let Expanded = Ops.read(Cx).is_expanded(OpId);
					div()
						.id(("op-title", Op.id as usize))
						.text_sm()
						.when(!Expanded, |D| D.line_clamp(2).text_ellipsis())
						.when(HasNames, |D| D.cursor_pointer())
						.on_click(move |_, _, Cx| {
							if HasNames {
								Ops.update(Cx, |Ops, Cx| {
									Ops.toggle_expanded(OpId);
									Cx.notify();
								});
							}
						})
						.child(Op.title.clone())
				})
				.when(Ops.read(Cx).is_expanded(Op.id), |D| {
					D.child(render_names(Op, P))
				})
				.children(render_route(Op, P))
				.when_some(Running.then(|| crate::downloads_view::card_bar(Op.id, &P)).flatten(), |D, Bar| D.child(Bar))
				.when(Running && crate::downloads_view::card_bar(Op.id, &P).is_none(), |D| {
					D.child(
						div()
							.h(px(3.))
							.w_full()
							.rounded_full()
							.bg(P.pressed)
							.child(div().h_full().rounded_full().bg(P.accent).w(relative(Frac.map_or(0.15, |F| F.max(0.02))))),
					)
				})
				.child(
					h_flex()
						.gap_2()
						.text_xs()
						.text_color(P.text_secondary)
						.child(if matches!(Op.phase, OpPhase::Failed(_)) {
							div().flex_1().min_w_0().text_color(Color).child(Status)
						} else {
							div().flex_shrink_0().text_color(Color).child(Status)
						})
						.children(Op.current.clone().filter(|_| Running).map(|c| {
							div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(c)
						}))
						.children(Op.action.as_ref().filter(|_| !Running || Op.live).map(|(Label, Run)| {
							let Run = Run.clone();
							div()
								.id(("op-act", Op.id as usize))
								.flex_shrink_0()
								.h(px(24.))
								.flex()
								.items_center()
								.px_2()
								.rounded(theme::RADIUS_SM)
								.text_color(P.accent)
								.cursor_pointer()
								.hover(|S| S.bg(P.pressed))
								.tab_index(0)
								.child(Label.clone())
								.on_click(move |_, _, Cx| Run(Cx))
						})),
				),
		)
		.when(Running && !Op.cloud_transfer, |D| {
			D.child(
				div()
					.id(("op-pause", Op.id as usize))
					.size(px(24.))
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.rounded(theme::RADIUS_SM)
					.text_color(P.text_secondary)
					.tooltip(move |_, Cx| fw_ui::tooltip::label(if IsPaused { t!("Devam et") } else { t!("Duraklat") }, Cx))
					.hover(|S| S.bg(P.pressed))
					.child(Icon::new(if IsPaused { L::Play } else { L::Pause }).size(icon::XS))
					.on_click({
						let OpsE = Ops.clone();
						move |_, _, Cx| OpsE.update(Cx, |O, Cx| O.toggle_pause(OpId, Cx))
					}),
			)
		})
		.child(
			div()
				.id(("op-x", Op.id as usize))
				.size(px(24.))
				.flex_shrink_0()
				.flex()
				.items_center()
				.justify_center()
				.rounded(theme::RADIUS_SM)
				.text_color(P.text_secondary)
				.tooltip(move |_, Cx| {
					fw_ui::tooltip::label(if Running { t!("İptal") } else { t!("Kapat") }, Cx)
				})
				.hover(|S| S.bg(P.pressed))
				.child(Icon::new(L::X).size(icon::XS))
				.on_click(move |_, _, Cx| {
					if Running {
						OpsE.update(Cx, |O, Cx| O.cancel_op(OpId, Cx));
					} else {
						OpsE.update(Cx, |O, Cx| {
							O.ops.retain(|X| X.id != OpId);
							Cx.notify();
						})
					}
				}),
		)
		.into_any_element()

}

pub(crate) fn fmt_duration(Secs: f32) -> String {
	fmt_duration_with(Secs, (crate::t!("sn"), crate::t!("dk"), crate::t!("sa")))
}

pub(crate) fn completed_in(Ms: u64) -> String {
	crate::t!("{t} içinde tamamlandı").replace("{t}", &took_text_with(Ms, (crate::t!("sn"), crate::t!("dk"), crate::t!("sa")), fw_core::format::decimal_mark()))
}

fn took_text_with(Ms: u64, (Sec, Min, Hour): (&str, &str, &str), Dec: char) -> String {

	if Ms < 1000 {
		return format!("{Ms} ms");
	}
	if Ms < 10_000 {
		let Tenths = (Ms + 50) / 100;
		return format!("{}{Dec}{} {Sec}", Tenths / 10, Tenths % 10);
	}
	let S = (Ms + 500) / 1000;
	match S {
		0..=59 => format!("{S} {Sec}"),
		60..=3599 if S % 60 == 0 => format!("{} {Min}", S / 60),
		60..=3599 => format!("{} {Min} {} {Sec}", S / 60, S % 60),
		_ => {
			let M = (S + 30) / 60;
			if M % 60 == 0 { format!("{} {Hour}", M / 60) } else { format!("{} {Hour} {} {Min}", M / 60, M % 60) }
		}
	}

}

pub(crate) fn time_left(Secs: f32) -> String {
	crate::t!("{t} kaldı").replace("{t}", &fmt_duration(Secs))
}

fn fmt_duration_with(Secs: f32, (Sec, Min, Hour): (&str, &str, &str)) -> String {

	let S = Secs.max(1.0).round() as u64;
	if S < 60 {
		return format!("~{S} {Sec}");
	}
	let TotalMin = (S + 30) / 60;
	if TotalMin < 60 {
		format!("~{TotalMin} {Min}")
	} else {
		format!("~{} {Hour} {} {Min}", TotalMin / 60, TotalMin % 60)
	}

}

#[cfg(test)]
mod tests {
	#[test]
	fn empty_temp_folders_of_a_remote_drag_go_to_windows_engine() {

		let Temp = std::env::temp_dir().join(format!("fw-stand-in-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Temp);
		let (Empty, Full) = (Temp.join("fz3temp-2"), Temp.join("photos"));
		std::fs::create_dir_all(&Empty).unwrap();
		std::fs::create_dir_all(&Full).unwrap();
		std::fs::write(Full.join("a.jpg"), b"x").unwrap();
		assert!(super::copy_hook_stand_ins(&[Empty.clone()], &Temp));
		assert!(super::copy_hook_stand_ins(&[Empty.clone()], std::path::Path::new(&format!("{}\\", Temp.display().to_string().to_uppercase()))), "any case, a closing backslash");
		assert!(!super::copy_hook_stand_ins(&[Full.clone()], &Temp));
		assert!(!super::copy_hook_stand_ins(&[Empty.clone(), Full.join("a.jpg")], &Temp));
		assert!(!super::copy_hook_stand_ins(&[Temp.clone()], &Temp), "the temp folder itself");
		assert!(!super::copy_hook_stand_ins(&[Empty.clone()], &Empty.join("deeper")));
		assert!(!super::copy_hook_stand_ins(&[], &Temp));
		let _ = std::fs::remove_dir_all(&Temp);

	}

	use super::plan_upload;
	use super::{Glance, OpPhase, OpState, Ops, Ordering, Question, fmt_duration_with, glance_of, shown_in};
	use fw_core::transfer::{self as xfer, Stage};
	use fw_win::fastcopy::Resolve;
	use std::time::{Duration, Instant};

	#[test]
	fn a_finished_job_says_how_long_it_took() {

		let t = |Ms| super::took_text_with(Ms, ("s", "min", "h"), '.');
		assert_eq!(t(0), "0 ms");
		assert_eq!(t(200), "200 ms");
		assert_eq!(t(999), "999 ms");
		assert_eq!(t(1000), "1.0 s");
		assert_eq!(t(4249), "4.2 s");
		assert_eq!(t(9_960), "10.0 s");
		assert_eq!(t(10_000), "10 s");
		assert_eq!(t(42_400), "42 s");
		assert_eq!(t(60_000), "1 min");
		assert_eq!(t(185_000), "3 min 5 s");
		assert_eq!(t(3_600_000), "1 h");
		assert_eq!(t(3_720_000), "1 h 2 min");
		assert_eq!(super::took_text_with(4249, ("sn", "dk", "sa"), ','), "4,2 sn");

	}

	#[test]
	fn a_transfer_says_the_whole_paths_it_works_between() {

		use std::path::Path;
		let Dir = Path::new("disk").join("Downloads");
		let To = Path::new("backup").join("2026");
		let Text = |P: &Path| Some(P.to_string_lossy().into_owned());
		let One = super::route_of(&[Dir.join("file.zip")], &To);
		assert_eq!((One.from, One.to), (Text(&Dir.join("file.zip")), Text(&To)), "one item is named itself");
		let Two = super::route_of(&[Dir.join("a.txt"), Dir.join("b.txt")], &To);
		assert_eq!(Two.from, Text(&Dir), "several items: the folder they are in");
		let Apart = super::route_of(&[Dir.join("a.txt"), To.join("b.txt")], &Dir);
		assert_eq!(Apart.from.as_deref(), Some(crate::t!("Birden çok klasör")), "a search's results can come from anywhere");
		assert_eq!(super::route_of(&[], &To).from, None);
		let Ftp = super::route_of(&[Dir.join("a.txt")], Path::new("ftp://me:secret@host/pub"));
		assert_eq!(Ftp.to.as_deref(), Some("ftp://me@host/pub"));
		let Phone = Path::new("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}").join("a.jpg");
		assert_eq!(super::route_of(&[Phone], &To), super::Route { from: None, to: Text(&To) });

	}

	#[test]
	fn a_long_path_keeps_its_drive_and_its_last_folder() {

		assert_eq!(super::path_lines("D:\\Backup"), "D:\\\u{200B}Backup", "it may wrap after a folder only");
		let Deep = format!("C:\\{}Backup", "a long folder name\\".repeat(12));
		let Shown = super::path_lines(&Deep).replace('\u{200B}', "");
		assert!(Shown.chars().count() <= 100 && Shown.starts_with("C:\\") && Shown.ends_with("\\Backup"), "{Shown}");

	}

	#[test]
	fn the_verifying_label_is_translated_and_a_file_name_is_left_alone() {

		assert_eq!(super::progress_current(fw_win::fastcopy::VERIFYING.to_string()), crate::t!("Doğrulanıyor…"));
		assert_eq!(super::progress_current("photo.jpg".to_string()), "photo.jpg");

	}

	#[test]
	fn an_operation_is_named_by_its_item_and_a_long_name_keeps_both_ends() {

		use std::path::PathBuf;
		assert_eq!(super::named(&[PathBuf::from("C:/x/archive.zip")]), "archive.zip");
		let Five: Vec<PathBuf> = (1..=5).map(|I| PathBuf::from(format!("C:/x/photo{I}.jpg"))).collect();
		let Said = super::named(&Five);
		assert!(Said.starts_with("photo1.jpg") && Said.contains('4'), "{Said}");
		let Long = super::short_name("a-very-long-name-that-goes-on-and-on-and-on-for-ever-and-a-day.tar.gz", 44);
		assert_eq!(Long.chars().count(), 44);
		assert!(Long.starts_with("a-very-long-name") && Long.ends_with(".tar.gz") && Long.contains('…'), "{Long}");
		assert_eq!(super::short_name("kısa.txt", 44), "kısa.txt");

	}

	#[test]
	fn an_item_a_running_copy_makes_is_still_arriving_and_older_ones_are_not() {

		let Dir = std::env::temp_dir().join(format!("fw-arriving-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Old = Dir.join("old.txt");
		std::fs::write(&Old, b"x").unwrap();
		std::thread::sleep(Duration::from_millis(1500));
		let Job = super::Arriving::bringing(&Dir, &[]);
		let New = Dir.join("x - Copy");
		std::fs::create_dir(&New).unwrap();
		assert!(super::still_arriving(&New), "made by the running copy");
		assert!(!super::still_arriving(&Old), "there before the copy began");
		assert!(!super::still_arriving(&std::env::temp_dir().join("elsewhere")), "not in the destination");
		drop(Job);
		assert!(!super::still_arriving(&New), "the copy is over");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	fn op(Id: u64, Title: &str, Phase: OpPhase, Done: u32, Total: u32) -> OpState {
		OpState { total: Total, done: Done, phase: Phase, ..OpState::new(Id, Title.into(), Default::default(), Default::default(), Default::default()) }
	}

	#[test]
	fn a_window_without_a_status_button_sees_the_running_operation_and_the_failure() {

		assert_eq!(glance_of(&[]), Glance::default());
		let Ops = [
			op(1, "old", OpPhase::Failed("access denied".into()), 3, 3),
			op(2, "copy", OpPhase::Done, 5, 5),
			op(3, "move", OpPhase::Running, 1, 4),
			op(4, "later", OpPhase::Running, 0, 0),
		];
		let G = glance_of(&Ops);
		assert_eq!(G.running, Some(("later".into(), None)), "the newest running one; no percentage before the first report");
		assert_eq!(G.failed, Some((1, "access denied".into())));
		let G = glance_of(&Ops[..3]);
		assert_eq!(G.running, Some(("move".into(), Some(25))));
		assert_eq!(super::percent_of(0, 1, (170, 309)), Some(55));
		assert_eq!(super::percent_of(1, 4, (0, 0)), Some(25), "no bytes counted: by the items");
		assert_eq!(super::percent_of(0, 0, (0, 0)), None);
		assert_eq!(super::fraction_of(0, 1, (170, 340)), Some(0.5));
		assert_eq!(super::fraction_of(1, 4, (0, 0)), Some(0.25));
		let Ops = [op(1, "a", OpPhase::Failed("x".into()), 0, 1), op(2, "b", OpPhase::Failed("y".into()), 0, 1), op(3, "c", OpPhase::Cancelled, 0, 1)];
		assert_eq!(glance_of(&Ops), Glance { running: None, failed: Some((2, "y".into())) });
		assert_eq!(glance_of(&[op(1, "z", OpPhase::Running, 9, 4)]).running, Some(("z".into(), Some(100))));

	}

	#[test]
	fn durations() {

		let U = ("sn", "dk", "sa");
		assert_eq!(fmt_duration_with(0.2, U), "~1 sn");
		assert_eq!(fmt_duration_with(45.0, U), "~45 sn");
		assert_eq!(fmt_duration_with(150.0, U), "~3 dk");
		assert_eq!(fmt_duration_with(3580.0, U), "~1 sa 0 dk");
		assert_eq!(fmt_duration_with(3900.0, U), "~1 sa 5 dk");

	}

	fn ago(Ms: u64) -> Instant {
		Instant::now().checked_sub(Duration::from_millis(Ms)).expect("the clock is far enough from its start")
	}

	#[test]
	fn a_run_that_was_over_before_anyone_could_see_it_leaves_no_ring_and_no_pulse_at_the_end() {

		let mut O = Ops::blank();
		O.began();
		assert!(O.ring_state().pulse.is_some(), "a start pulses at once");
		O.ops.push(op(1, "a", OpPhase::Done, 1, 1));
		O.ended_one();
		assert_eq!(O.all_done, None);
		assert_eq!(O.ring_state().since_end_ms, None);
		assert_eq!(O.busy_since, None, "the run is over");

	}

	#[test]
	fn a_long_run_closes_its_ring_and_pulses_once_more_when_the_last_operation_ends() {

		let mut O = Ops::blank();
		O.began();
		let First = O.pulse_count;
		O.busy_since = Some(ago(3000));
		O.ops.push(op(1, "a", OpPhase::Running, 1, 2));
		O.began();
		assert_eq!(O.busy_since.map(|t| t.elapsed() >= Duration::from_millis(2900)), Some(true), "a second operation does not restart the run");
		assert!(O.pulse_count > First, "each start pulses");
		O.ops.push(op(2, "b", OpPhase::Running, 0, 0));
		O.ops[0].phase = OpPhase::Done;
		O.ended_one();
		assert_eq!(O.all_done, None);
		assert!(O.ring_state().running);
		O.ops[1].phase = OpPhase::Done;
		let Before = O.pulse_count;
		O.ended_one();
		assert!(O.all_done.is_some() && O.pulse_count == Before + 1 && O.done_epoch == O.pulse_count);
		let R = O.ring_state();
		assert!(!R.running && R.since_end_ms.is_some() && R.end_epoch == O.done_epoch);
		O.began();
		assert_eq!(O.all_done, None);

	}

	#[test]
	fn the_ring_has_no_amount_until_a_total_is_known() {

		let mut O = Ops::blank();
		assert_eq!(O.ring_state().fraction, None);
		O.ops.push(op(1, "git", OpPhase::Running, 0, 0));
		let R = O.ring_state();
		assert!(R.running && R.fraction.is_none(), "an unknown total turns the short arc");
		O.ops.push(op(2, "copy", OpPhase::Running, 1, 4));
		assert_eq!(O.ring_state().fraction, Some(0.125));

	}

	#[test]
	fn the_strip_and_cards_see_what_runs_what_just_ended_and_failures_nobody_looked_at() {

		let mut O = Ops::blank();
		let mut Old = op(1, "old", OpPhase::Done, 1, 1);
		Old.ended = Some(ago(11_000));
		let mut Recent = op(2, "recent", OpPhase::Done, 1, 1);
		Recent.ended = Some(ago(500));
		let Failed = op(3, "failed", OpPhase::Failed("x".into()), 0, 1);
		let mut Seen = op(4, "seen", OpPhase::Failed("y".into()), 0, 1);
		Seen.dismissed = true;
		let Running = op(5, "running", OpPhase::Running, 1, 3);
		O.ops = vec![Old, Recent, Failed, Seen, Running];
		let Ids: Vec<u64> = O.views(|_| true).iter().map(|v| v.id).collect();
		assert_eq!(Ids, [2, 3, 5]);
		O.dismissed(3);
		assert_eq!(O.views(|_| true).iter().map(|v| v.id).collect::<Vec<_>>(), [2, 5]);

	}

	#[test]
	fn a_paste_shows_in_its_own_window_until_that_closes() {

		let Open = [1, 2];
		assert!(shown_in(Some(1), 1, &Open));
		assert!(!shown_in(Some(1), 2, &Open));
		assert!(shown_in(None, 1, &Open));
		assert!(shown_in(None, 2, &Open));
		assert!(shown_in(Some(1), 2, &[2]));

	}

	type Replies = std::sync::mpsc::Receiver<Option<Vec<Resolve>>>;

	fn asking(Id: u64, Count: usize) -> (OpState, Replies) {

		let (Tx, Rx) = std::sync::mpsc::channel();
		let mut O = op(Id, "asking", OpPhase::Running, 0, 1);
		O.question = Some(Question { count: Count, list: Vec::new(), reply: std::rc::Rc::new(std::cell::RefCell::new(Some(Tx))) });
		(O, Rx)

	}

	#[test]
	fn an_answer_goes_to_the_operation_that_asked_and_the_first_answer_wins() {

		let mut O = Ops::blank();
		let ((A, RxA), (B, RxB)) = (asking(1, 2), asking(2, 3));
		O.ops = vec![A, B];
		assert!(O.answered(2, Resolve::Replace).is_some());
		assert_eq!(RxB.try_recv().unwrap(), Some(vec![Resolve::Replace; 3]));
		assert!(RxA.try_recv().is_err(), "the first operation's question is still open");
		assert!(O.ops[0].question.is_some() && O.ops[1].question.is_none());
		assert!(O.answered(2, Resolve::Skip).is_none());
		assert!(RxB.try_recv().is_err());
		let taken = O.ops[0].question.as_ref().unwrap().reply.borrow_mut().take();
		taken.unwrap().send(Some(vec![Resolve::KeepBoth; 2])).unwrap();
		assert!(O.answered(1, Resolve::Skip).is_none());
		assert_eq!(RxA.try_recv().unwrap(), Some(vec![Resolve::KeepBoth; 2]));
		assert!(RxA.try_recv().is_err());
		assert!(O.answered(99, Resolve::Skip).is_none());

	}

	#[test]
	fn the_oldest_question_nobody_answered_is_the_next_one_in_the_dialog() {

		let mut O = Ops::blank();
		assert!(O.waiting_question().is_none());
		let ((A, _rx_a), (B, _rx_b), (c, _rx_c)) = (asking(1, 1), asking(2, 2), asking(3, 3));
		O.ops = vec![op(9, "plain", OpPhase::Running, 1, 4), A, B, c];
		assert_eq!(O.waiting_question().unwrap().0.count, 1);
		O.ops[1].question.as_ref().unwrap().reply.borrow_mut().take();
		assert_eq!(O.waiting_question().unwrap().0.count, 2);
		assert!(O.answered(2, Resolve::Skip).is_some());
		assert_eq!(O.waiting_question().unwrap().0.count, 3);
		assert!(O.cancelled(3).is_some());
		assert!(O.waiting_question().is_none());

	}

	#[test]
	fn cancelling_stops_that_operation_and_answers_its_question_cancel() {

		let mut O = Ops::blank();
		let ((A, RxA), (B, RxB)) = (asking(1, 2), asking(2, 2));
		O.ops = vec![A, B, op(3, "plain", OpPhase::Running, 1, 4)];
		assert!(O.cancelled(1).is_some());
		assert!(O.ops[0].cancel.load(Ordering::Relaxed));
		assert_eq!(RxA.try_recv().unwrap(), None, "a cancelled copy is told to stop");
		assert!(!O.ops[1].cancel.load(Ordering::Relaxed) && O.ops[1].question.is_some());
		assert!(RxB.try_recv().is_err());
		assert!(O.cancelled(3).is_none());
		assert!(O.ops[2].cancel.load(Ordering::Relaxed));
		assert!(O.cancelled(99).is_none());

	}

	#[test]
	fn cancel_breaks_the_archive_pause_hold() {

		use super::wait_while_paused;
		use std::sync::Arc;
		use std::sync::atomic::AtomicBool;
		let Paused = Arc::new(AtomicBool::new(true));
		let Cancel = Arc::new(AtomicBool::new(false));
		let (P, c) = (Paused.clone(), Cancel.clone());
		let Held = std::thread::spawn(move || wait_while_paused(&P, &c));
		std::thread::sleep(Duration::from_millis(120));
		assert!(!Held.is_finished());
		Cancel.store(true, Ordering::Relaxed);
		Held.join().unwrap();

	}

	#[test]
	fn pausing_flips_the_operation_and_hides_its_pace() {

		let mut O = Ops::blank();
		let mut Running = op(1, "copy", OpPhase::Running, 0, 1000);
		let mut T = 0.0;
		while T < 4.0 {
			T += 0.1;
			Running.stats.update(T, (0, 1000), ((T * 1_000_000.0) as u64, 8_000_000));
		}
		O.ops = vec![Running, op(2, "other", OpPhase::Running, 0, 10)];
		assert!(!O.ops[0].paused.load(Ordering::Relaxed));
		O.pause_toggled(1);
		assert!(O.ops[0].paused.load(Ordering::Relaxed));
		assert!(!O.ops[1].paused.load(Ordering::Relaxed), "only the one asked about");
		let Pace = O.ops[0].stats.pace(T, (0, 1000), ((T * 1_000_000.0) as u64, 8_000_000));
		assert_eq!(Pace.speed, None, "no speed while it waits");
		O.pause_toggled(1);
		assert!(!O.ops[0].paused.load(Ordering::Relaxed));
		O.pause_toggled(99);

	}

	#[test]
	fn a_failure_stays_unseen_until_the_last_one_is_sent_away() {

		let mut O = Ops::blank();
		O.ops = vec![op(1, "a", OpPhase::Failed("x".into()), 0, 1), op(2, "b", OpPhase::Failed("y".into()), 0, 1)];
		O.unseen_failure = true;
		O.dismissed(1);
		assert!(O.ops[0].dismissed && !O.ops[1].dismissed);
		assert!(O.unseen_failure, "another failure is still waiting");
		O.dismissed(2);
		assert!(!O.unseen_failure);
		O.collapsed_toggled(1);
		assert!(O.ops[0].collapsed && !O.ops[1].collapsed);
		O.collapsed_toggled(1);
		assert!(!O.ops[0].collapsed);

	}

	#[test]
	fn the_wake_up_runs_once_per_run_and_only_for_work_that_is_not_waiting() {

		let mut O = Ops::blank();
		assert!(!O.wants_tick(), "nothing runs");
		assert!(O.began(), "the first operation starts the wake-up");
		assert!(!O.began(), "a second one does not start another");
		O.ops = vec![op(1, "a", OpPhase::Running, 0, 1)];
		assert!(O.wants_tick());
		O.ops[0].paused.store(true, Ordering::Relaxed);
		assert!(!O.wants_tick(), "a paused operation changes nothing by the clock");
		O.ops[0].paused.store(false, Ordering::Relaxed);
		O.ops[0].phase = OpPhase::Done;
		assert!(!O.wants_tick());

	}

	#[test]
	fn the_pc_is_kept_awake_only_for_work_that_waits_for_nobody() {

		let mut O = Ops::blank();
		assert!(!O.works(), "nothing runs");
		O.ops = vec![op(1, "a", OpPhase::Running, 0, 1), op(2, "b", OpPhase::Done, 1, 1)];
		assert!(O.works());
		O.ops[0].paused.store(true, Ordering::Relaxed);
		assert!(!O.works(), "paused");
		O.ops[0].paused.store(false, Ordering::Relaxed);
		O.ops[0].asking.store(true, Ordering::Relaxed);
		assert!(!O.works(), "a question is open");
		O.ops[1].phase = OpPhase::Running;
		assert!(O.works(), "the other one goes on");
		O.ops[0].asking.store(false, Ordering::Relaxed);
		O.ops[0].phase = OpPhase::Failed("x".into());
		O.ops[1].phase = OpPhase::Cancelled;
		assert!(!O.works());

	}

	#[test]
	fn a_card_waits_for_the_operation_to_have_run_a_moment_and_a_question_does_not() {

		let mut Slow = op(1, "slow", OpPhase::Running, 1, 4);
		Slow.started = ago(2000);
		assert_eq!(Slow.view().stage, Stage::Running);
		let Fresh = op(2, "fresh", OpPhase::Running, 1, 4);
		assert_eq!(Fresh.view().stage, Stage::Hidden);
		let (Tx, _rx) = std::sync::mpsc::channel();
		let mut Asking = op(3, "asking", OpPhase::Running, 0, 1);
		Asking.question = Some(Question { count: 3, list: Vec::new(), reply: std::rc::Rc::new(std::cell::RefCell::new(Some(Tx))) });
		let v = Asking.view();
		assert_eq!((v.stage, v.question), (Stage::Asking, Some(3)));
		assert!(v.brief.asking);
		if let Some(q) = &Asking.question {
			q.reply.borrow_mut().take();
		}
		let v = Asking.view();
		assert_eq!(v.question, None);
		assert!(!v.brief.asking);

	}

	#[test]
	fn a_finished_operations_card_lives_by_how_long_ago_it_ended() {

		let mut Done = op(1, "done", OpPhase::Done, 1, 1);
		Done.started = ago(10_000);
		Done.ended = Some(ago(1000));
		assert_eq!(Done.view().stage, Stage::Result(xfer::Outcome::Done));
		Done.ended = Some(ago(5000));
		assert_eq!(Done.view().stage, Stage::Hidden);
		let mut Bad = op(2, "bad", OpPhase::Failed("disk full".into()), 0, 1);
		Bad.started = ago(3_600_000);
		Bad.ended = Some(ago(3_000_000));
		assert_eq!(Bad.view().stage, Stage::Result(xfer::Outcome::Failed));
		Bad.dismissed = true;
		assert_eq!(Bad.view().stage, Stage::Hidden);

	}

	#[test]
	fn a_cancelled_upload_stops_and_leaves_a_move_nothing_to_delete() {

		use super::{AtomicBool, upload_planned};
		let Plan = || vec![("a".into(), "a".into()), ("b".into(), "b".into())];
		for CancelAt in ["a", "b"] {
			let (Cancel, mut Up) = (AtomicBool::new(false), Vec::new());
			let Sent = upload_planned(Plan(), &Cancel, |_, Name| {
				Up.push(Name.to_string());
				Cancel.store(Name == CancelAt, Ordering::Relaxed);
				Ok(())
			});
			assert_eq!(Sent.unwrap(), None);
			assert_eq!(Up.last().map(String::as_str), Some(CancelAt), "nothing after it is sent");
		}
		assert_eq!(upload_planned(Plan(), &AtomicBool::new(false), |_, _| Ok(())).unwrap().unwrap().len(), 2);

	}

	#[test]
	fn an_upload_asks_about_names_already_on_the_server() {

		use fw_core::{Entry, EntryKind};
		let Dir = std::env::temp_dir().join(format!("fw-plan-upload-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("docs")).unwrap();
		for F in ["a.txt", "new.txt", "b.txt", "c.txt", "d.txt"] {
			std::fs::write(Dir.join(F), b"here").unwrap();
		}
		let Src = |n: &str| Dir.join(n);
		let Dest = std::path::Path::new("sftp://me@h/srv");
		let There = vec![
			Entry::new("a.txt", EntryKind::File, 9, 1_600_000_000_000, 0, 0),
			Entry::new("a (2).txt", EntryKind::File, 1, 0, 0, 0),
			Entry::new("b.txt", EntryKind::File, 9, 0, 0, 0),
			Entry::new("c.txt", EntryKind::Dir, 0, 0, 0, 0),
			Entry::new("d.txt", EntryKind::File, 9, 0, 0, 0),
			Entry::new("docs", EntryKind::Dir, 0, 0, 0, 0),
			Entry::new("NEW.TXT", EntryKind::File, 9, 0, 0, 0),
		];
		let Exact = |A: &str, B: &str| A == B;
		let Sources: Vec<_> = ["a.txt", "new.txt", "b.txt", "c.txt", "d.txt", "docs"].iter().map(|n| Src(n)).collect();
		let Asked = std::cell::RefCell::new(Vec::new());
		let Ask = |List: &[fw_win::fastcopy::Conflict]| {
			Asked.borrow_mut().extend(List.iter().map(|c| (c.dst.file_name().unwrap().to_string_lossy().into_owned(), c.src_dir, c.dst_dir, c.dst_size)));
			Some(vec![Resolve::KeepBoth, Resolve::Skip, Resolve::Replace, Resolve::As("a (2).txt".into()), Resolve::Replace])
		};
		let Plan = plan_upload(&Sources, Dest, &There, &Exact, &Ask).expect("not cancelled");
		assert_eq!(
			*Asked.borrow(),
			[
				("a.txt".to_string(), false, false, 9),
				("b.txt".to_string(), false, false, 9),
				("c.txt".to_string(), false, true, 0),
				("d.txt".to_string(), false, false, 9),
				("docs".to_string(), true, true, 0),
			],
			"only the names already there are asked about; NEW.TXT is another name on SFTP"
		);
		let Got: Vec<(String, String)> =
			Plan.iter().map(|(S, n)| (S.file_name().unwrap().to_string_lossy().into_owned(), n.clone())).collect();
		let Want = [("new.txt", "new.txt"), ("a.txt", "a (3).txt"), ("c.txt", "c (2).txt"), ("d.txt", "a (2) (2).txt"), ("docs", "docs")];
		assert_eq!(Got, Want.map(|(A, B)| (A.to_string(), B.to_string())), "skipped b.txt is not sent; a file cannot replace a folder");
		assert!(plan_upload(&Sources, Dest, &There, &Exact, &|_| None).is_none());
		let AnyCase = |A: &str, B: &str| A.to_lowercase() == B.to_lowercase();
		let n = std::cell::Cell::new(0);
		let Count = |List: &[fw_win::fastcopy::Conflict]| {
			n.set(List.len());
			Some(vec![Resolve::Skip; List.len()])
		};
		assert!(plan_upload(&Sources, Dest, &There, &AnyCase, &Count).unwrap().is_empty());
		assert_eq!(n.get(), 6);
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

struct ScPopup(Option<AnyWindowHandle>);
impl Global for ScPopup {}

pub fn sync_popup(Ops: &Entity<Ops>, Cx: &mut App) {

	let (Open, Owner, InWindow) = {
		let O = Ops.read(Cx);
		(O.open, O.owner, O.in_window)
	};
	let Cur = Cx.try_global::<ScPopup>().and_then(|G| G.0);
	match (Open, Cur) {
		(true, None) if !InWindow => {
			let Some(Owner) = Owner else { return };
			gpui_platform_windows::KEEP_ACTIVE_LOOK.store(true, std::sync::atomic::Ordering::Relaxed);
			let Opened = if crate::fluent_menu::in_window_menus() { None } else { open_popup(Ops, Owner, Cx) };
			match Opened {
				Some(h) => Cx.set_global(ScPopup(Some(h))),
				None => Ops.update(Cx, |O, Cx| {
					gpui_platform_windows::KEEP_ACTIVE_LOOK.store(false, std::sync::atomic::Ordering::Relaxed);
					O.in_window = true;
					Cx.notify();
				}),
			}
		}
		(false, Some(h)) => {
			gpui_platform_windows::KEEP_ACTIVE_LOOK.store(false, std::sync::atomic::Ordering::Relaxed);
			Cx.set_global(ScPopup(None));
			let _ = h.update(Cx, |_, w, _| w.remove_window());
		}
		(false, None) if InWindow => Ops.update(Cx, |O, _| O.in_window = false),
		_ => {}
	}

}

fn open_popup(Ops: &Entity<Ops>, Owner: AnyWindowHandle, Cx: &mut App) -> Option<AnyWindowHandle> {

	let ExplorerStyle = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
	let (Origin, Width, Dark, Display, Surface) = Owner
		.update(Cx, |_, w, Cx| {
			let P = Palette::for_window(w);
			(w.bounds().origin, w.viewport_size().width, P.dark, theme::popup_display(w, Cx), theme::popup(Cx, P.liquid, ExplorerStyle))
		})
		.ok()?;
	let Top = theme::titlebar_h() + px(theme::address_row_h(false) - 4.);
	let X = Origin.x + Width - px(8. + 400.0f32);
	let Bounds = Bounds::new(point(X, Origin.y + Top), size(px(400.0f32), px(120.)));
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds)),
		display_id: Display,
		titlebar: None,
		focus: true,
		show: true,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: Surface.background(true),
		..Default::default()
	};
	let Ops = Ops.clone();
	let R = Cx.open_window_sync(Opts, move |w, Cx| {
		let Hwnd = theme::style_popup(w, Cx, Dark, false);
		crate::glass::keep_out_of_capture(Hwnd);
		Cx.new(|Cx| ScView::new(Ops, Surface, Dark, w, Cx))
	});
	match R {
		Ok(h) => Some(h.into()),
		Err(E) => {
			log::warn!("status center popup: {E:#}");
			None
		}
	}

}

struct ScView {
	ops: Entity<Ops>,
	surface: Popup,
	focus: FocusHandle,
	glass: Option<crate::glass_watch::PopupGlass>,
	_glass_watch: Option<Task<()>>,
	_subs: Vec<Subscription>,
}

impl ScView {
	fn new(Ops: Entity<Ops>, Surface: Popup, Dark: bool, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Subs = vec![
			Cx.observe(&Ops, |_, _, Cx| Cx.notify()),
			crate::fluent_menu::observe_lost(Window, Cx, |This: &mut Self, _, Cx| {
				let Ops = This.ops.clone();
				Cx.defer(move |Cx| {
					Ops.update(Cx, |o, Cx| {
						if o.open {
							o.open = false;
							o.auto_closed = Some(Instant::now());
							Cx.notify();
						}
					})
				});
			}),
		];
		let Focus = Cx.focus_handle();
		Window.focus(&Focus, Cx);
		let Glass = Surface.glass().then(|| crate::glass_watch::PopupGlass::start_panel(crate::look::window::hwnd_of(Window), Dark));
		let GlassWatch = Glass.is_some().then(|| crate::glass_watch::watch(Cx, |This: &mut Self| This.glass.as_mut()));
		Self { ops: Ops, surface: Surface, focus: Focus, glass: Glass, _glass_watch: GlassWatch, _subs: Subs }

	}
}

impl Render for ScView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Ops = self.ops.clone();
		let panel = panel(&Ops, &P, Cx);
		let Vh = Window.viewport_size().height;
		self.surface.panel(v_flex(), P.border)
			.size_full()
			.bg(P.popup_fill(self.surface, self.glass.as_ref()))
			.track_focus(&self.focus)
			.font_family(Cx.global::<fw_ui::Theme>().font_family.clone())
			.text_color(P.text)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
				if Ev.keystroke.key == "escape" {
					This.ops.update(Cx, |O, Cx| O.close(Cx));
				}
			}))
			.child(
				div()
					.relative()
					.w_full()
					.child(panel)
					.child(
						canvas(
							move |B, Window, _| {
								let h = B.size.height.ceil();
								if (f32::from(h) - f32::from(Vh)).abs() > 1. {
									Window.on_next_frame(move |w, _| w.resize(size(px(400.0f32), h)));
								}
							},
							|_, _, _, _| {},
						)
						.absolute()
						.inset_0(),
					),
			)

	}
}

fn panel(Ops: &Entity<Ops>, P: &Palette, Cx: &App) -> Div {

	let O = Ops.read(Cx);
	let AnyFinished = O.ops.iter().any(|X| X.phase != OpPhase::Running);
	let mut List = v_flex().gap_1();
	for Op in O.ops.iter().rev() {
		List = List.child(render_op(Ops, Op, P, Cx));
	}
	let ClearE = Ops.clone();
	let Update = update_row(P);
	let Body: AnyElement = if O.ops.is_empty() && Update.is_some() {
		div().into_any_element()
	} else if O.ops.is_empty() {
		div().py_6().flex().justify_center().text_sm().text_color(P.text_secondary).child(t!("Devam eden dosya işlemleri yok")).into_any_element()
	} else {
		div().id("sc-list").max_h(px(460.)).overflow_y_scroll().child(List).into_any_element()
	};
	v_flex()
		.w_full()
		.p_1()
		.child(
			h_flex()
				.px_3()
				.pt_2()
				.pb_2()
				.items_center()
				.child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(t!("Durum Merkezi")))
				.child(
					div()
						.id("sc-clear")
						.px_2()
						.py_1()
						.rounded(theme::RADIUS_SM)
						.text_xs()
						.border_1()
						.border_color(P.border)
						.when(!AnyFinished, |D| D.text_color(P.text_tertiary))
						.when(AnyFinished, |D| {
							D.hover(|S| S.bg(P.hover)).active(|S| S.bg(P.pressed)).on_click(move |_, _, Cx| ClearE.update(Cx, |O, Cx| O.clear_finished(Cx)))
						})
						.child(t!("Tamamlananları temizle")),
				),
		)
		.children(Update)
		.child(Body)

}

fn update_row(P: &Palette) -> Option<AnyElement> {

	use crate::installer::State;
	let Store = matches!(crate::installer::state(), State::StoreUpdate);
	let (Title, Detail, Pct, Ready) = match crate::installer::state() {
		State::Downloading(v, Pct) => (t!("foldwick {v} indiriliyor").replace("{v}", &v), crate::i18n::pct(Pct as f32), Some(Pct), false),
		State::Preparing(v) => (t!("foldwick {v} hazırlanıyor").replace("{v}", &v), t!("Hazırlanıyor…").to_string(), None, false),
		State::Ready(v) => (t!("foldwick {v} hazır").replace("{v}", &v), t!("Yeniden başlatınca kurulur").to_string(), None, true),
		State::StoreUpdate => (t!("Microsoft Store'da yeni sürüm var.").to_string(), String::new(), None, true),
		_ => return None,
	};
	Some(
		v_flex()
			.mx_1()
			.mb_1()
			.px_3()
			.py_2p5()
			.gap_2()
			.rounded(theme::RADIUS_SM)
			.bg(P.selection)
			.border_1()
			.border_color(P.accent)
			.child(
				h_flex()
					.gap_3()
					.items_center()
					.child(Icon::new(if Ready { L::RefreshCw } else { L::Download }).size(icon::MD).text_color(P.accent))
					.child(
						v_flex()
							.flex_1()
							.min_w_0()
							.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(Title))
							.child(div().text_xs().text_color(P.text_secondary).child(Detail)),
					)
					.when(Ready, |D| {
						D.child(
							div()
								.id("sc-update-restart")
								.px_3()
								.py_1()
								.rounded(theme::RADIUS_SM)
								.bg(P.accent)
								.text_color(P.accent_text)
								.text_xs()
								.font_weight(FontWeight::SEMIBOLD)
								.cursor_pointer()
								.hover(|S| S.opacity(0.9))
								.child(if Store { t!("Microsoft Store'da aç") } else { t!("Yeniden başlat") })
								.on_click(move |_, _, Cx| {
									if Store {
										Cx.open_url(crate::settings_view::STORE_PAGE);
									} else {
										crate::installer::restart_to_update_saving(Cx);
									}
								}),
						)
					}),
			)
			.children(Pct.map(|Pct| {
				div().h(px(3.)).w_full().rounded_full().bg(P.pressed).child(div().h_full().rounded_full().bg(P.accent).w(relative((Pct as f32 / 100.).clamp(0.02, 1.0))))
			}))
			.into_any_element(),
	)

}

static TOAST_CLOSED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn update_toast(P: &Palette, Picker: bool, Dismissed: Option<&str>) -> Option<AnyElement> {

	let crate::installer::State::Ready(v) = crate::installer::state() else { return None };
	if Picker || Dismissed == Some(v.as_str()) || TOAST_CLOSED.lock().unwrap().as_deref() == Some(v.as_str()) {
		return None;
	}
	let Ver = v.clone();
	let Important = crate::installer::is_important(&v);
	let (Edge, Sign) = if Important { (P.danger, L::TriangleAlert) } else { (P.accent, L::RefreshCw) };
	let (Title, Line) = if Important {
		(t!("Önemli güncelleme: foldwick {v}").replace("{v}", &v), t!("Önemli düzeltmeler içeriyor. Şimdi yeniden başlatın.").to_string())
	} else {
		(t!("foldwick {v} hazır").replace("{v}", &v), t!("Yeniden başlatınca kurulur").to_string())
	};
	Some(
		div()
			.absolute()
			.bottom(px(44.))
			.left_0()
			.right_0()
			.flex()
			.justify_center()
			.child(
				h_flex()
					.id("update-toast")
					.gap_3()
					.pl_4()
					.pr_2()
					.py_2()
					.items_center()
					.rounded(theme::RADIUS)
					.bg(P.card_bg)
					.border_1()
					.border_color(Edge)
					.when(Important, |D| D.border_2())
					.shadow_lg()
					.occlude()
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.child(Icon::new(Sign).size(icon::MD).text_color(Edge))
					.child(
						v_flex()
							.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(Title))
							.child(div().text_xs().text_color(P.text_secondary).child(Line)),
					)
					.child(
						div()
							.id("update-toast-restart")
							.ml_2()
							.px_3()
							.py_1p5()
							.rounded(theme::RADIUS_SM)
							.bg(P.accent)
							.text_color(P.accent_text)
							.text_sm()
							.font_weight(FontWeight::SEMIBOLD)
							.cursor_pointer()
							.hover(|S| S.opacity(0.9))
							.child(t!("Yeniden başlat"))
							.on_click(|_, _, Cx| {
								crate::installer::restart_to_update_saving(Cx);
							}),
					)
					.child(
						div()
							.id("update-toast-later")
							.px_3()
							.py_1p5()
							.rounded(theme::RADIUS_SM)
							.text_sm()
							.text_color(P.text_secondary)
							.cursor_pointer()
							.hover(|S| S.bg(P.hover))
							.child(t!("Sonra"))
							.on_click(move |_, Window, Cx| {
								*TOAST_CLOSED.lock().unwrap() = Some(Ver.clone());
								crate::settings::update(Cx, |S| S.dismissed_update = Some(Ver.clone()));
								Window.refresh();
							}),
					)
					.with_animation(("update-toast-in", v.len()), Animation::new(std::time::Duration::from_millis(260)).with_easing(ease_out_quint()), |El, T| {
						El.opacity(T).mb(px(-12. * (1. - T)))
					}),
			)
			.into_any_element(),
	)

}

struct TransferQueue {
	state: std::sync::Mutex<std::collections::VecDeque<u64>>,
	cv: std::sync::Condvar,
	next: std::sync::atomic::AtomicU64,
}

struct TransferSlot<'a> {
	queue: &'a TransferQueue,
	id: u64,
}

impl Drop for TransferSlot<'_> {
	fn drop(&mut self) {

		let mut q = self.queue.state.lock().unwrap_or_else(|P| P.into_inner());
		q.retain(|&X| X != self.id);
		self.queue.cv.notify_all();

	}
}

impl TransferSlot<'_> {
	fn wait_turn(&self, Cancel: &AtomicBool, OnWait: impl FnOnce()) -> bool {

		let q = self.queue.state.lock().unwrap_or_else(|P| P.into_inner());
		if q.front() == Some(&self.id) {
			return true;
		}
		drop(q);
		OnWait();
		let mut q = self.queue.state.lock().unwrap_or_else(|P| P.into_inner());
		loop {
			if Cancel.load(Ordering::Relaxed) {
				q.retain(|&X| X != self.id);
				self.queue.cv.notify_all();
				return false;
			}
			if q.front() == Some(&self.id) {
				return true;
			}
			let (NextQ, _) = self.queue.cv.wait_timeout(q, std::time::Duration::from_millis(100)).unwrap_or_else(|P| P.into_inner());
			q = NextQ;
		}

	}
}

impl TransferQueue {
	fn new() -> Self {
		Self {
			state: std::sync::Mutex::new(std::collections::VecDeque::new()),
			cv: std::sync::Condvar::new(),
			next: std::sync::atomic::AtomicU64::new(1),
		}
	}

	fn reserve(&self) -> TransferSlot<'_> {

		let Id = self.next.fetch_add(1, Ordering::Relaxed);
		let mut q = self.state.lock().unwrap_or_else(|P| P.into_inner());
		q.push_back(Id);
		TransferSlot { queue: self, id: Id }

	}
}

fn transfer_queue() -> &'static TransferQueue {

	static Q: std::sync::OnceLock<TransferQueue> = std::sync::OnceLock::new();
	Q.get_or_init(TransferQueue::new)

}

#[cfg(test)]
mod transfer_queue_tests {
	use super::TransferQueue;
	use std::sync::{Mutex, atomic::{AtomicBool, Ordering}};
	use std::time::Duration;

	#[test]
	fn transfer_queue_serializes_in_fifo_order() {

		let q = TransferQueue::new();
		let Cancel = AtomicBool::new(false);
		let Events = Mutex::new(Vec::<&'static str>::new());
		let CancelRef = &Cancel;
		let EventsRef = &Events;

		std::thread::scope(|S| {
			let Slot1 = q.reserve();
			assert!(Slot1.wait_turn(CancelRef, || panic!("first job must not wait")));
			EventsRef.lock().unwrap().push("1-start");

			let Slot2 = q.reserve();
			let H2 = S.spawn(move || {
				let mut Waited = false;
				assert!(Slot2.wait_turn(CancelRef, || Waited = true));
				assert!(Waited, "second job must wait behind first");
				EventsRef.lock().unwrap().push("2-start");
			});

			std::thread::sleep(Duration::from_millis(60));
			assert_eq!(*EventsRef.lock().unwrap(), vec!["1-start"]);
			EventsRef.lock().unwrap().push("1-end");
			drop(Slot1);
			H2.join().unwrap();
		});
		assert_eq!(*Events.lock().unwrap(), vec!["1-start", "1-end", "2-start"]);

	}

	#[test]
	fn transfer_queue_cancel_unblocks_waiting_job() {

		let q = TransferQueue::new();
		let Never = AtomicBool::new(false);
		let Cancel2 = AtomicBool::new(false);
		let Cancel2Ref = &Cancel2;

		std::thread::scope(|S| {
			let Slot1 = q.reserve();
			assert!(Slot1.wait_turn(&Never, || {}));

			let Slot2 = q.reserve();
			let H2 = S.spawn(move || Slot2.wait_turn(Cancel2Ref, || {}));

			std::thread::sleep(Duration::from_millis(40));
			Cancel2.store(true, Ordering::Relaxed);
			assert!(!H2.join().unwrap(), "cancelled waiter must return false");

			drop(Slot1);
			let Slot3 = q.reserve();
			assert!(Slot3.wait_turn(&Never, || panic!("subsequent job must proceed")));
		});

	}

	#[test]
	fn queued_job_waits_for_already_running_unqueued_job() {

		let q = TransferQueue::new();
		let Cancel = AtomicBool::new(false);
		let Events = Mutex::new(Vec::<&'static str>::new());
		let CancelRef = &Cancel;
		let EventsRef = &Events;

		std::thread::scope(|S| {
			let Unqueued1 = q.reserve();
			let Unqueued2 = q.reserve();
			EventsRef.lock().unwrap().push("u1-start");
			EventsRef.lock().unwrap().push("u2-start");

			let Queued = q.reserve();
			let H3 = S.spawn(move || {
				let mut Waited = false;
				assert!(Queued.wait_turn(CancelRef, || Waited = true));
				assert!(Waited, "queued job must wait for running unqueued jobs");
				EventsRef.lock().unwrap().push("q-start");
			});

			std::thread::sleep(Duration::from_millis(50));
			assert_eq!(*EventsRef.lock().unwrap(), vec!["u1-start", "u2-start"]);
			EventsRef.lock().unwrap().push("u1-end");
			drop(Unqueued1);

			std::thread::sleep(Duration::from_millis(50));
			assert_eq!(*EventsRef.lock().unwrap(), vec!["u1-start", "u2-start", "u1-end"]);
			EventsRef.lock().unwrap().push("u2-end");
			drop(Unqueued2);
			H3.join().unwrap();
		});
		assert_eq!(*Events.lock().unwrap(), vec!["u1-start", "u2-start", "u1-end", "u2-end", "q-start"]);

	}

	#[test]
	fn fifo_order_follows_reserve_order_not_thread_start_order() {

		let q = TransferQueue::new();
		let Cancel = AtomicBool::new(false);
		let Events = Mutex::new(Vec::<&'static str>::new());
		let CancelRef = &Cancel;
		let EventsRef = &Events;

		std::thread::scope(|S| {
			let Slot1 = q.reserve();
			let Slot2 = q.reserve();

			let H2 = S.spawn(move || {
				let mut Waited = false;
				assert!(Slot2.wait_turn(CancelRef, || Waited = true));
				assert!(Waited, "ticket 2 must wait for ticket 1 even if thread 2 starts first");
				EventsRef.lock().unwrap().push("2-start");
			});

			std::thread::sleep(Duration::from_millis(50));
			assert!(EventsRef.lock().unwrap().is_empty());

			let H1 = S.spawn(move || {
				assert!(Slot1.wait_turn(CancelRef, || panic!("ticket 1 must not wait")));
				EventsRef.lock().unwrap().push("1-start");
				std::thread::sleep(Duration::from_millis(30));
				EventsRef.lock().unwrap().push("1-end");
				drop(Slot1);
			});

			H1.join().unwrap();
			H2.join().unwrap();
		});
		assert_eq!(*Events.lock().unwrap(), vec!["1-start", "1-end", "2-start"]);

	}
}

#[cfg(test)]
mod one_per_set_tests {
	#[test]
	fn the_parts_of_one_split_set_are_extracted_once() {

		use std::path::{Path, PathBuf};
		let P = |S: &str| PathBuf::from(S);
		let SetOf = |path: &Path| -> Vec<PathBuf> {
			let Name = path.to_string_lossy().to_lowercase();
			if Name.contains("film.part") {
				vec![P(r"C:\d\Film.part1.rar"), P(r"C:\d\Film.part2.rar"), P(r"C:\d\Film.part3.rar")]
			} else if Name.contains("backup.7z.") {
				vec![P(r"C:\d\backup.7z.001"), P(r"C:\d\backup.7z.002")]
			} else {
				vec![path.to_path_buf()]
			}
		};
		let Picked = vec![P(r"C:\d\Film.part2.rar"), P(r"C:\d\Film.part1.rar"), P(r"C:\d\other.zip"), P(r"C:\d\film.PART3.rar"), P(r"C:\d\backup.7z.002"), P(r"C:\d\other.zip")];
		let Got = super::one_per_set(Picked, &SetOf);
		assert_eq!(Got, vec![P(r"C:\d\Film.part1.rar"), P(r"C:\d\other.zip"), P(r"C:\d\backup.7z.001")]);
		assert_eq!(super::one_per_set(vec![P("b.zip"), P("a.zip")], &SetOf), vec![P("b.zip"), P("a.zip")]);

	}
}

#[cfg(test)]
mod extracted_to_recycle_tests {
	use super::extracted_to_recycle;
	use std::path::PathBuf;

	#[test]
	fn an_extracted_archive_is_recycled_whole_or_not_at_all() {

		let Dir = std::env::temp_dir().join(format!("fw-extracted-to-recycle-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = |n: &str| {
			let P = Dir.join(n);
			std::fs::write(&P, b"x").unwrap();
			P
		};
		let Zip = File("a.zip");
		let Parts = vec![File("film.part1.rar"), File("film.part2.rar"), File("film.part3.rar")];
		File("film.nfo");
		let Bin = |_: &[PathBuf]| false;
		assert_eq!(extracted_to_recycle(&Zip, false, &Bin), vec![Zip.clone()]);
		assert_eq!(extracted_to_recycle(&Parts[0], false, &Bin), Parts);
		assert!(extracted_to_recycle(&Zip, true, &Bin).is_empty(), "something in it was left out");
		assert!(extracted_to_recycle(&Parts[0], false, &|P: &[PathBuf]| P.contains(&Parts[2])).is_empty());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
