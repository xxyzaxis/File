use std::collections::{HashMap, HashSet};
use std::time::Duration;

use fw_core::syncstate::{SyncState, SyncStatus};

use super::*;
use fw_ui::tokens::icon;

const ASK_AGAIN: Duration = Duration::from_secs(2);
const CHANGE_SETTLES: Duration = Duration::from_millis(300);
const BATCH: usize = 16;
const MISSES: u8 = 5;

#[derive(Default)]
pub(super) struct SyncExt {
	known: HashMap<Arc<str>, SyncStatus>,
	asked: HashSet<Arc<str>>,
	want: Vec<Arc<str>>,
	retry: HashSet<Arc<str>>,
	misses: HashMap<Arc<str>, u8>,
	cancel: Arc<AtomicBool>,
	_task: Option<Task<()>>,
	changed: Option<Task<()>>,
	again: Option<Task<()>>,
	pointed: Option<(usize, usize)>,
}

impl Drop for SyncExt {
	fn drop(&mut self) {
		self.cancel.store(true, Ordering::Relaxed);
	}
}

impl SyncExt {
	fn ask(&mut self, Name: &Arc<str>) -> bool {

		let New = self.asked.insert(Name.clone());
		if New {
			self.want.push(Name.clone());
		}
		New

	}

	fn next_batch(&mut self) -> Vec<Arc<str>> {
		self.want.split_off(self.want.len().saturating_sub(BATCH))
	}

	fn ask_all_anew(&mut self) {

		self.asked.clear();
		self.want.clear();
		self.retry.clear();

	}

	fn take_in(&mut self, Names: &[Arc<str>], Got: Vec<(String, SyncStatus)>) -> bool {

		let mut Got: HashMap<String, SyncStatus> = Got.into_iter().collect();
		let mut Changed = false;
		for Name in Names {
			let Again = match Got.remove(&**Name) {
				Some(Status) => {
					self.misses.remove(Name);
					let Passing = Status.state.is_some_and(SyncState::passing);
					if self.known.get(Name) != Some(&Status) {
						self.known.insert(Name.clone(), Status);
						Changed = true;
					}
					Passing
				}
				None if self.passing(Name) && self.missed(Name) < MISSES => true,
				None => {
					self.misses.remove(Name);
					Changed |= self.known.remove(Name).is_some();
					false
				}
			};
			if Again && self.asked.contains(Name) && !self.want.contains(Name) {
				self.retry.insert(Name.clone());
			}
		}
		Changed

	}

	fn passing(&self, Name: &Arc<str>) -> bool {
		self.known.get(Name).and_then(|S| S.state).is_some_and(SyncState::passing)
	}

	fn missed(&mut self, Name: &Arc<str>) -> u8 {

		let N = self.misses.entry(Name.clone()).or_default();
		*N += 1;
		*N

	}

	fn retry_due(&mut self) {
		for Name in self.retry.drain() {
			self.asked.remove(&Name);
		}
	}
}

fn asks_windows(Parent: Option<&Path>, Shown: Option<&Path>) -> bool {
	Shown.is_some() && Parent == Shown
}

fn icon_id(Name: &str, What: &str) -> SharedString {
	format!("sync-{What}-{Name}").into()
}

impl FolderView {
	pub(super) fn sync_forget(&mut self) {
		self.sync_ext = SyncExt::default();
	}

	pub(super) fn sync_refresh(&mut self, Cx: &mut Context<Self>) {

		self.sync_ext.ask_all_anew();
		Cx.notify();

	}

	pub(super) fn sync_refresh_soon(&mut self, Cx: &mut Context<Self>) {

		if self.sync_ext.changed.is_some() || self.sync_ext.asked.is_empty() {
			return;
		}
		self.sync_ext.changed = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(CHANGE_SETTLES).await;
			let _ = This.update(Cx, |V, Cx| {
				V.sync_ext.changed = None;
				V.sync_refresh(Cx);
			});
		}));

	}

	fn sync_status_of(&mut self, Ei: u32, Cx: &mut Context<Self>) -> Option<SyncStatus> {

		let E = self.entries.get(Ei as usize)?;
		let ByAttributes = SyncState::of_entry(E)?;
		let Name = E.name.clone();
		if !asks_windows(self.parent_of(Ei), self.location().path()) {
			return Some(SyncStatus { state: Some(ByAttributes), marks: Vec::new() });
		}
		if self.sync_ext.ask(&Name) {
			self.ask_sync(Cx);
		}
		let Known = self.sync_ext.known.get(&Name);
		Some(SyncStatus {
			state: Known.and_then(|S| S.state).or(Some(ByAttributes)),
			marks: Known.map(|S| S.marks.clone()).unwrap_or_default(),
		})

	}

	fn ask_sync(&mut self, Cx: &mut Context<Self>) {

		if self.sync_ext._task.is_some() {
			return;
		}
		self.sync_ext._task = Some(Cx.spawn(async move |This, Cx| {
			loop {
				let Ok(Some((Dir, Names, Cancel))) = This.update(Cx, |V, _| {
					let Dir = V.location().path()?.to_path_buf();
					let Names = V.sync_ext.next_batch();
					(!Names.is_empty()).then(|| (Dir, Names, V.sync_ext.cancel.clone()))
				}) else {
					break;
				};
				let Strings: Vec<String> = Names.iter().map(|N| N.to_string()).collect();
				let Stop = Cancel.clone();
				let Got = Cx.background_spawn(async move { fw_win::syncstatus::read(&Dir, Strings, Stop) }).await;
				if Cancel.load(Ordering::Relaxed) {
					return;
				}
				let _ = This.update(Cx, |V, Cx| {
					if V.sync_ext.take_in(&Names, Got) {
						Cx.notify();
					}
					if !V.sync_ext.retry.is_empty() {
						V.ask_passing_again(Cx);
					}
				});
			}
			let _ = This.update(Cx, |V, _| V.sync_ext._task = None);
		}));

	}

	fn ask_passing_again(&mut self, Cx: &mut Context<Self>) {

		if self.sync_ext.again.is_some() {
			return;
		}
		self.sync_ext.again = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(ASK_AGAIN).await;
			let _ = This.update(Cx, |V, Cx| {
				V.sync_ext.again = None;
				V.sync_ext.retry_due();
				Cx.notify();
			});
		}));

	}

	pub(super) fn sync_icon_pointed(&self, Vi: usize) -> bool {
		self.sync_ext.pointed.is_some_and(|(Row, _)| Row == Vi)
	}

	pub(super) fn sync_row_left(&mut self, Vi: usize) {
		if self.sync_icon_pointed(Vi) {
			self.sync_ext.pointed = None;
		}
	}

	fn sync_icon_hover(&mut self, Vi: usize, N: usize, On: bool, Window: &mut Window, Cx: &mut Context<Self>) {
		if On {
			self.sync_ext.pointed = Some((Vi, N));
			crate::hover_tip::hover(None, Cx);
		} else if self.sync_ext.pointed == Some((Vi, N)) {
			self.sync_ext.pointed = None;
			let path = self.visible.get(Vi).and_then(|&Ei| self.path_of(Ei));
			if path.is_some() && self.hover_detail_target.as_ref().map(|(Target, _)| Target) == path.as_ref() {
				self.item_hover(Vi, true, Window, Cx);
			}
		}
	}

	pub(super) fn sync_icons(&mut self, Ei: u32, Vi: usize, Column: bool, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Some(Status) = self.sync_status_of(Ei, Cx) else { return Vec::new() };
		let Name = self.entries[Ei as usize].name.clone();
		let Held = |D: Stateful<Div>, Cx: &Context<Self>| {
			D.when(Column, |D| D.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.text_hit = true)))
		};
		let (Green, Blue): (Hsla, Hsla) = (gpui::rgb(0x2EA043).into(), gpui::rgb(0x0A84FF).into());
		let State = match Status.state {
			Some(SyncState::OnlineOnly) => Some((L::Cloud, Blue, t!("Yalnızca çevrimiçi"))),
			Some(SyncState::AlwaysHere) => Some((L::CircleCheck, Green, t!("Her zaman bu cihazda"))),
			Some(SyncState::Available) if Column => Some((L::CircleCheck, P.text_tertiary, t!("Bu cihazda kullanılabilir"))),
			Some(SyncState::Pending) => Some((L::RefreshCw, Blue, t!("Eşitleme bekliyor"))),
			Some(SyncState::Syncing) => Some((L::RefreshCw, Blue, t!("Eşitleniyor"))),
			Some(SyncState::Error) => Some((L::CircleX, P.danger, t!("Eşitleme hatası"))),
			Some(SyncState::Warning) => Some((L::TriangleAlert, gpui::rgb(0xFF9F0A).into(), t!("Eşitleme uyarısı"))),
			Some(SyncState::Excluded) if Status.marks.is_empty() => Some((L::CircleSlash, P.text_tertiary, t!("Eşitlenmiyor"))),
			_ => None,
		};
		let mut Out: Vec<AnyElement> = Vec::new();
		if let Some((Ic, Color, Tip)) = State {
			Out.push(
				Held(div().id(icon_id(&Name, Tip)), Cx)
					.flex_shrink_0()
					.child(Icon::new(Ic).size(icon::SM).text_color(Color))
					.on_hover(Cx.listener(move |This, On: &bool, Window, Cx| This.sync_icon_hover(Vi, 0, *On, Window, Cx)))
					.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx))
					.into_any_element(),
			);
		}
		if Column {
			for (I, Mark) in Status.marks.into_iter().enumerate() {
				let Some(Picture) = self.images.update(Cx, |C, Cx| C.sync_mark(&Mark, 32, Cx)) else { continue };
				let Tip: SharedString = Mark.label.into();
				Out.push(
					Held(div().id(icon_id(&Name, &format!("mark-{I}-{Tip}"))), Cx)
						.flex_shrink_0()
						.child(img(Picture).size(icon::SM))
						.on_hover(Cx.listener(move |This, On: &bool, Window, Cx| This.sync_icon_hover(Vi, I + 1, *On, Window, Cx)))
						.tooltip(move |_, Cx| fw_ui::tooltip::text(Tip.clone(), Cx))
						.into_any_element(),
				);
			}
		}
		Out

	}
}

#[cfg(test)]
mod tests {
	use std::path::Path;
	use std::sync::Arc;

	use fw_core::syncstate::{SyncState, SyncStatus};

	use super::{BATCH, MISSES, SyncExt, asks_windows, icon_id};

	fn status(State: SyncState) -> SyncStatus {
		SyncStatus { state: Some(State), marks: Vec::new() }
	}

	fn names(N: usize) -> Vec<Arc<str>> {
		(0..N).map(|I| format!("f{I}").into()).collect()
	}

	fn all(Names: &[Arc<str>], State: SyncState) -> Vec<(String, SyncStatus)> {
		Names.iter().map(|N| (N.to_string(), status(State))).collect()
	}

	fn draw(S: &mut SyncExt, Rows: &[Arc<str>]) {
		for N in Rows {
			S.ask(N);
		}
	}

	fn answer(S: &mut SyncExt, Rows: &[Arc<str>], State: SyncState) {

		draw(S, Rows);
		loop {
			let Batch = S.next_batch();
			if Batch.is_empty() {
				break;
			}
			S.take_in(&Batch, all(&Batch, State));
		}

	}

	#[test]
	fn a_pending_item_is_asked_again_until_it_is_up_to_date() {

		let Rows = names(2);
		let mut S = SyncExt::default();
		draw(&mut S, &Rows);
		let Batch = S.next_batch();
		assert!(S.take_in(&Batch, vec![("f0".into(), status(SyncState::Pending)), ("f1".into(), status(SyncState::Available))]));
		S.retry_due();
		draw(&mut S, &Rows);
		let Batch = S.next_batch();
		assert_eq!(Batch, [Rows[0].clone()]);
		assert!(!S.take_in(&Batch, all(&Batch, SyncState::Pending)));
		S.retry_due();
		draw(&mut S, &Rows);
		let Batch = S.next_batch();
		assert!(S.take_in(&Batch, all(&Batch, SyncState::AlwaysHere)));
		S.retry_due();
		draw(&mut S, &Rows);
		assert!(S.next_batch().is_empty());
		assert_eq!(S.known[&Rows[0]], status(SyncState::AlwaysHere));

	}

	#[test]
	fn the_timer_leaves_items_that_still_wait_for_their_answer() {

		let Rows = names(BATCH + 4);
		let mut S = SyncExt::default();
		answer(&mut S, &Rows, SyncState::Pending);
		S.ask_all_anew();
		draw(&mut S, &Rows);
		let First = S.next_batch();
		S.retry_due();
		draw(&mut S, &Rows);
		assert_eq!(S.want.len(), 4);
		S.take_in(&First, all(&First, SyncState::Pending));
		answer(&mut S, &Rows, SyncState::Pending);
		assert!(Rows.iter().all(|n| S.known.get(n) == Some(&status(SyncState::Pending))));
		S.retry_due();
		assert!(S.asked.is_empty());

	}

	#[test]
	fn a_late_answer_does_not_queue_its_item_twice() {

		let Rows = names(1);
		for DrawnBeforeTheAnswer in [true, false] {
			let mut S = SyncExt::default();
			draw(&mut S, &Rows);
			let Late = S.next_batch();
			S.ask_all_anew();
			if DrawnBeforeTheAnswer {
				draw(&mut S, &Rows);
			}
			S.take_in(&Late, all(&Late, SyncState::Pending));
			draw(&mut S, &Rows);
			S.retry_due();
			draw(&mut S, &Rows);
			assert_eq!(S.next_batch(), Rows);
		}

	}

	#[test]
	fn a_pending_item_outlives_a_read_that_failed() {

		let Rows = names(1);
		let mut S = SyncExt::default();
		answer(&mut S, &Rows, SyncState::Syncing);
		for _ in 1..MISSES {
			S.retry_due();
			draw(&mut S, &Rows);
			assert_eq!(S.next_batch(), Rows);
			assert!(!S.take_in(&Rows, Vec::new()));
			assert_eq!(S.known[&Rows[0]], status(SyncState::Syncing));
		}
		S.retry_due();
		answer(&mut S, &Rows, SyncState::Error);
		assert!(S.misses.is_empty());
		assert_eq!(S.known[&Rows[0]], status(SyncState::Error));

	}

	#[test]
	fn an_item_without_an_answer_goes_back_to_its_attributes() {

		let Rows = names(1);
		let mut S = SyncExt::default();
		answer(&mut S, &Rows, SyncState::Available);
		assert!(S.take_in(&Rows, Vec::new()));
		assert!(S.known.is_empty() && S.retry.is_empty());
		S.ask_all_anew();
		answer(&mut S, &Rows, SyncState::Syncing);
		let Tries = (1..=20).find(|_| S.take_in(&Rows, Vec::new()));
		assert_eq!(Tries, Some(MISSES as usize));
		S.retry_due();
		S.ask_all_anew();
		draw(&mut S, &Rows);
		assert!(!S.take_in(&Rows, Vec::new()));
		assert!(S.known.is_empty() && S.retry.is_empty() && S.misses.is_empty());

	}

	#[test]
	fn only_the_shown_folders_own_items_are_asked_of_windows() {

		let (A, B) = (Path::new("a"), Path::new("b"));
		assert!(asks_windows(Some(A), Some(A)));
		assert!(!asks_windows(Some(B), Some(A)));
		assert!(!asks_windows(Some(A), None));
		assert!(!asks_windows(None, Some(A)));
		assert!(!asks_windows(None, None));

	}

	#[test]
	fn an_icons_id_changes_with_its_text_and_its_item() {

		assert_eq!(icon_id("a.txt", "Syncing"), icon_id("a.txt", "Syncing"));
		assert_ne!(icon_id("a.txt", "Syncing"), icon_id("a.txt", "Available"));
		assert_ne!(icon_id("a.txt", "Syncing"), icon_id("b.txt", "Syncing"));

	}
}
